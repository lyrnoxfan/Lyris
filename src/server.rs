use bytes::Bytes;
mod web;
use crate::{
    config::{self, Server},
    identity::{self, Users},
    stats::Stats,
    tunnel::{IDLE, Mux, Packet, Peer, SETUP},
    wire::{self, Reply, Request, Stream, Target},
};
use anyhow::{Context, Result, bail, ensure};
use lyris::{dns::Dns, fec::Settings};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, atomic::Ordering::Relaxed},
    time::Duration,
};
use tokio::sync::watch;
use tokio::{
    io::{self, AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{Mutex, Semaphore, SemaphorePermit},
    time::{Instant, timeout},
};

// Exit dial outcomes reported as per-flow Reply codes. Non-zero codes other
// than 2/3 remain ordinary per-flow refusals for older clients and preserve
// shared sessions; code 3 stays the generic fallback for old clients.
fn refusal_code(err: &anyhow::Error, timed_out: bool) -> u16 {
    if let Some(r) = err.downcast_ref::<wire::Refused>()
        && (2..=7).contains(&r.0)
    {
        return r.0;
    }
    if err.is::<crate::tunnel::RestrictedDestination>() {
        return 5;
    }
    if err.is::<crate::tunnel::ResolveFailed>() {
        return 4;
    }
    if timed_out
        || err.is::<tokio::time::error::Elapsed>()
        || err
            .downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut)
    {
        return 6;
    }
    if err
        .downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::ConnectionRefused)
    {
        return 7;
    }
    3
}

fn public(a: IpAddr) -> bool {
    match a.to_canonical() {
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            !(a == 0
                || a == 10
                || a == 127
                || a >= 224
                || (a == 100 && (64..128).contains(&b))
                || (a == 169 && b == 254)
                || (a == 172 && (16..32).contains(&b))
                || (a == 192 && (b == 168 || b == 0 || (b == 88 && c == 99)))
                || (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100)))
                || (a == 203 && b == 0 && c == 113)
                || v.octets() == [168, 63, 129, 16])
        }
        IpAddr::V6(v) => {
            let s = v.segments();
            (s[0] & 0xe000) == 0x2000
                && s[0] != 0x2002
                && !(s[0] == 0x2001 && (s[1] < 0x200 || s[1] == 0xdb8))
        }
    }
}
struct Budget {
    rate: u64,
    next: Mutex<Instant>,
}
impl Budget {
    async fn take(&self, n: usize) {
        if self.rate == 0 {
            return;
        }
        let start = {
            let mut next = self.next.lock().await;
            let start = (*next).max(Instant::now());
            *next = start + Duration::from_secs_f64(n as f64 / self.rate as f64);
            start
        };
        tokio::time::sleep_until(start).await
    }
}
async fn pump(
    mut src: impl io::AsyncRead + Unpin,
    mut dst: impl io::AsyncWrite + Unpin,
    count: impl Fn(usize),
    budget: Option<&Budget>,
) -> Result<()> {
    use std::pin::Pin;
    use std::task::Poll;
    let mut buf = vec![0; 131072];
    let mut dirty = false;
    loop {
        let n = if dirty {
            // Only flush when src has no immediately buffered bytes. This drains
            // nested TLS ciphertext before waiting on a request/response peer
            // without forcing a flush stall after every bulk streaming chunk.
            let mut read_buf = io::ReadBuf::new(&mut buf);
            let mut polled = None;
            futures::future::poll_fn(|cx| match Pin::new(&mut src).poll_read(cx, &mut read_buf) {
                Poll::Ready(res) => {
                    polled = Some(res.map(|()| read_buf.filled().len()));
                    Poll::Ready(())
                }
                Poll::Pending => Poll::Ready(()),
            })
            .await;
            match polled {
                Some(res) => res?,
                None => {
                    dst.flush().await?;
                    dirty = false;
                    src.read(&mut buf).await?
                }
            }
        } else {
            src.read(&mut buf).await?
        };
        if n == 0 {
            if dirty {
                dst.flush().await?;
            }
            dst.shutdown().await?;
            return Ok(());
        }
        if let Some(b) = budget {
            b.take(n).await;
        }
        dst.write_all(&buf[..n]).await?;
        dirty = true;
        count(n);
    }
}
async fn copy(a: Stream, b: Stream, stats: &Stats, budget: Option<&Budget>) -> Result<()> {
    let (ar, aw) = io::split(a);
    let (br, bw) = io::split(b);
    tokio::try_join!(
        pump(
            ar,
            bw,
            |n| {
                stats.tx.fetch_add(n as u64, Relaxed);
            },
            budget
        ),
        pump(
            br,
            aw,
            |n| {
                stats.rx.fetch_add(n as u64, Relaxed);
            },
            budget
        )
    )?;
    Ok(())
}
pub async fn transfer(a: Stream, b: Stream, live: &crate::stats::Live) -> Result<()> {
    let (ar, aw) = io::split(a);
    let (br, bw) = io::split(b);
    tokio::try_join!(
        pump(ar, bw, |n| live.sent(n), None),
        pump(br, aw, |n| live.received(n), None)
    )?;
    Ok(())
}

// Share the pools as a unit across configuration generations.
struct FlowLimits {
    tcp: Semaphore,
    udp: Semaphore,
    dns: Semaphore,
    probe: Semaphore,
}
impl FlowLimits {
    fn new(max: usize) -> Arc<Self> {
        Arc::new(Self {
            tcp: Semaphore::new(max),
            udp: Semaphore::new(max),
            dns: Semaphore::new(crate::client::DNS_RESERVE),
            probe: Semaphore::new(1),
        })
    }

    fn acquire(&self, req: &Request, datagram: bool) -> Option<SemaphorePermit<'_>> {
        match req {
            Request::Tcp { .. } => self.tcp.try_acquire().ok(),
            Request::Udp { .. } => self.udp.try_acquire().ok(),
            // Leave ordinary UDP capacity available to associations. DNS bursts
            // can still use the entire former shared pool beyond the reserve.
            Request::Dns { .. } => self
                .dns
                .try_acquire()
                .or_else(|_| self.udp.try_acquire())
                .ok(),
            // A rebind probe must not mistake UDP saturation for a dead path.
            Request::Hello {
                version: 1,
                datagram: true,
            } if datagram => self
                .udp
                .try_acquire()
                .or_else(|_| self.probe.try_acquire())
                .ok(),
            Request::Hello { .. } => None,
        }
    }
}

struct Account {
    name: String,
    stats: Arc<Stats>,
    budget: Arc<Budget>,
    flows: Arc<FlowLimits>,
}
struct Service {
    index: Bytes,
    cfg: Server,
    settings: Settings,
    next: Option<Peer>,
    dns: Dns,
    accounts: HashMap<String, Arc<Account>>,
    flows: Arc<FlowLimits>,
}

#[cfg(test)]
fn test_service(dns: serde_json::Value) -> Result<Service> {
    let cfg: Server = serde_json::from_value(serde_json::json!({
        "listen": "127.0.0.1:4433", "ca": "", "cert": "", "key": "",
        "users": "", "max_connections": 1, "allow_private": true, "dns": dns,
    }))?;
    let users = ["first", "second"].map(|name| (name.to_owned(), identity::digest(name)));
    Service::from_users(cfg, Users::from(users))
}

#[cfg(test)]
async fn expect_busy(service: &Service, account: &Arc<Account>, req: Request) -> Result<()> {
    let (mut client, stream) = io::duplex(4096);
    wire::send(&mut client, &req).await?;
    timeout(SETUP, async {
        tokio::try_join!(
            service.process(Box::new(stream), None, account.clone()),
            async {
                assert_eq!(wire::get::<Reply>(&mut client).await?.code, 2);
                Result::<()>::Ok(())
            }
        )
    })
    .await??;
    Ok(())
}

#[tokio::test]
async fn full_udp_budget_does_not_block_tcp() -> Result<()> {
    let service = test_service(serde_json::json!({}))?;
    let account = service.accounts[&identity::digest("first")].clone();
    // Model an association held by a different account: only the global UDP
    // pool is exhausted for the requesting account, even for port 53.
    let _busy = service.flows.udp.try_acquire()?;
    expect_busy(
        &service,
        &account,
        Request::Udp {
            target: Target::parse("127.0.0.1:53")?,
            hops: 0,
            id: 1,
        },
    )
    .await?;
    assert_eq!(account.flows.udp.available_permits(), 1);

    let target = TcpListener::bind("127.0.0.1:0").await?;
    let dst = Target::parse(&target.local_addr()?.to_string())?;
    let (mut client, stream) = io::duplex(4096);
    wire::send(
        &mut client,
        &Request::Tcp {
            target: dst,
            hops: 0,
        },
    )
    .await?;
    let echo = async {
        let (mut sock, _) = target.accept().await?;
        sock.write_all(b"ok").await?;
        sock.shutdown().await?;
        Result::<()>::Ok(())
    };
    let check = async {
        assert_eq!(wire::get::<Reply>(&mut client).await?.code, 0);
        client.shutdown().await?;
        let mut bytes = [0; 2];
        client.read_exact(&mut bytes).await?;
        assert_eq!(&bytes, b"ok");
        Result::<()>::Ok(())
    };
    timeout(SETUP, async {
        tokio::try_join!(
            service.process(Box::new(stream), None, account),
            echo,
            check
        )
    })
    .await??;
    Ok(())
}

impl Service {
    fn load(cfg: Server) -> Result<Self> {
        ensure!((1..=65536).contains(&cfg.max_connections), "invalid limit");
        let listen = cfg.listen.parse::<SocketAddr>()?;
        ensure!(listen.port() != 0, "invalid server port");
        if let Some(next) = &cfg.next {
            let target = Target::parse(&next.addr)?;
            ensure!(
                next.addr != cfg.listen
                    && !(listen.ip().is_unspecified()
                        && target.port == listen.port()
                        && (target
                            .host
                            .parse::<IpAddr>()
                            .is_ok_and(|ip| ip.to_canonical().is_loopback())
                            || target.host == "localhost")),
                "relay loop"
            );
        }
        let users = config::read(&cfg.users)?;
        Self::from_users(cfg, users)
    }
    fn from_users(cfg: Server, users: Users) -> Result<Self> {
        let settings = Settings::new(&cfg.preset, cfg.custom.clone())?;
        let next = cfg
            .next
            .clone()
            .map(|n| Peer::new(n, settings.clone(), Stats::new()))
            .transpose()?;
        let mut accounts = HashMap::new();
        for (name, fingerprint) in users {
            ensure!(
                identity::decode(&fingerprint)?.len() == 32,
                "invalid fingerprint"
            );
            accounts.insert(
                fingerprint,
                Arc::new(Account {
                    name,
                    stats: Stats::new(),
                    budget: Arc::new(Budget {
                        rate: cfg.bytes_per_second,
                        next: Mutex::new(Instant::now()),
                    }),
                    flows: FlowLimits::new(cfg.max_connections),
                }),
            );
        }
        ensure!(
            cfg.dns.fake_ip.is_none()
                && cfg
                    .dns
                    .servers
                    .iter()
                    .all(|up| !up.address.starts_with("lyris://") && up.via.is_none()),
            "server requires real resolution"
        );
        let dns = Dns::new(cfg.dns.clone())?;
        Ok(Self {
            flows: FlowLimits::new(cfg.max_connections),
            index: cfg
                .web
                .as_ref()
                .map(web::index)
                .transpose()?
                .unwrap_or_default(),
            cfg,
            settings,
            next,
            dns,
            accounts,
        })
    }
    fn inherit(&mut self, previous: &Self) -> Result<()> {
        ensure!(
            self.cfg.web.is_some() == previous.cfg.web.is_some()
                && self.cfg.listen == previous.cfg.listen
                && self.cfg.max_connections == previous.cfg.max_connections,
            "restart required"
        );
        self.flows = previous.flows.clone();
        for (key, user) in &mut self.accounts {
            if let Some(old) = previous.accounts.get(key) {
                let fresh = Arc::get_mut(user).context("account already shared")?;
                if old.budget.rate == fresh.budget.rate {
                    fresh.budget = old.budget.clone();
                }
                fresh.flows = old.flows.clone();
                fresh.stats = old.stats.clone();
            }
        }
        Ok(())
    }
    fn auth(&self, certs: &[rustls::pki_types::CertificateDer<'_>]) -> Result<Arc<Account>> {
        self.accounts
            .get(&identity::digest(
                certs.first().context("missing certificate")?,
            ))
            .cloned()
            .context("unauthorized")
    }
    fn allowed(&self, ip: IpAddr) -> bool {
        self.cfg.allow_private || public(ip)
    }
    async fn tcp(&self, t: Target, hops: u8) -> Result<Stream> {
        let t = Target::new(t.host, t.port)?;
        if let Some(n) = &self.next {
            return n.tcp(t, hops + 1).await;
        }
        let s = crate::tunnel::dial_target(
            &self.dns,
            &t,
            |ip| self.allowed(ip),
            |addrs| async move { crate::tunnel::connect_tcp(&addrs).await },
        )
        .await?;
        s.set_nodelay(true)?;
        Ok(Box::new(s))
    }
    async fn udp(&self, t: Target, hops: u8) -> Result<Packet> {
        let t = Target::new(t.host, t.port)?;
        if let Some(n) = &self.next {
            return n.udp(t, hops + 1).await;
        }
        crate::tunnel::dial_target(
            &self.dns,
            &t,
            |ip| self.allowed(ip),
            |addrs| async move { Packet::direct(&addrs).await },
        )
        .await
    }
    async fn process(
        &self,
        mut s: Stream,
        mux: Option<Arc<Mux>>,
        account: Arc<Account>,
    ) -> Result<()> {
        let req = timeout(SETUP, wire::get::<Request>(&mut s)).await??;
        let ok = Reply {
            code: 0,
            datagram: mux.is_some(),
        };
        async fn refuse(s: &mut Stream, code: u16) -> Result<()> {
            wire::send(
                s,
                &Reply {
                    code,
                    datagram: false,
                },
            )
            .await?;
            // On H2, wire::send only buffers DATA; dropping without END_STREAM
            // schedules RST_STREAM(CANCEL) and discards the reply frame.
            let _ = s.shutdown().await;
            Ok(())
        }
        let Some(_permits) = account.flows.acquire(&req, ok.datagram).and_then(|user| {
            self.flows
                .acquire(&req, ok.datagram)
                .map(|global| (user, global))
        }) else {
            return refuse(&mut s, 2).await;
        };
        match req {
            Request::Hello { .. } => timeout(SETUP, wire::send(&mut s, &ok)).await?,
            Request::Tcp { target, hops } if hops < 8 => {
                // Target resolution/connect failures and timeouts are per-flow
                // refusals, never a broken outer session.
                let remote = match timeout(crate::tunnel::DIAL_BUDGET, self.tcp(target, hops)).await
                {
                    Ok(Ok(remote)) => remote,
                    Ok(Err(err)) => return refuse(&mut s, refusal_code(&err, false)).await,
                    Err(_) => return refuse(&mut s, 6).await,
                };
                wire::send(&mut s, &ok).await?;
                copy(s, remote, &account.stats, Some(&account.budget)).await
            }
            Request::Dns { hops } if hops < 8 => {
                wire::send(&mut s, &ok).await?;
                let data = timeout(SETUP, wire::read(&mut s, 4096)).await??;
                let response = timeout(SETUP, async {
                    if let Some(n) = &self.next {
                        n.dns(&data, hops + 1).await
                    } else {
                        self.dns.query(&data).await
                    }
                })
                .await??;
                wire::write(&mut s, &response).await?;
                let _ = s.shutdown().await;
                Ok(())
            }
            Request::Udp { target, hops, id } if hops < 8 => {
                let mut upstream =
                    match timeout(crate::tunnel::DIAL_BUDGET, self.udp(target, hops)).await {
                        Ok(Ok(upstream)) => upstream,
                        Ok(Err(err)) => return refuse(&mut s, refusal_code(&err, false)).await,
                        Err(_) => return refuse(&mut s, 6).await,
                    };
                let mut client = if let Some(m) = mux {
                    m.accept(id, s, &ok).await?
                } else {
                    wire::send(&mut s, &ok).await?;
                    Packet::framed(s)
                };
                let (mut a, mut b) = (vec![0; 65535], vec![0; 65535]);
                let mut last_active = Instant::now();
                let mut sweep = tokio::time::interval(Duration::from_secs(10));
                sweep.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tokio::select! {
                    n=client.recv(&mut a)=>{let n=n?;last_active=Instant::now();account.budget.take(n).await;upstream.send(&a[..n]).await?;account.stats.tx.fetch_add(n as u64,Relaxed);},
                    n=upstream.recv(&mut b)=>{let n=n?;last_active=Instant::now();account.budget.take(n).await;client.send(&b[..n]).await?;account.stats.rx.fetch_add(n as u64,Relaxed);},
                    _=sweep.tick()=>if last_active.elapsed()>=IDLE{break},
                    }
                }
                Ok(())
            }
            _ => refuse(&mut s, 2).await,
        }
    }
}
async fn handshake(s: &mut Stream, dg: bool) -> Result<()> {
    let req: Request = wire::get(s).await?;
    ensure!(
        matches!(req,Request::Hello{version:1,datagram} if datagram==dg),
        "bad HELLO"
    );
    wire::send(
        s,
        &Reply {
            code: 0,
            datagram: dg,
        },
    )
    .await
}
async fn quic_session(
    inc: quinn::Incoming,
    generations: watch::Receiver<Arc<Service>>,
) -> Result<()> {
    let svc = generations.borrow().clone();
    let (c, acct, fingerprint) = timeout(SETUP, async {
        let c = inc.await?;
        crate::tunnel::check_protocol(&c)?;
        let certs = c
            .peer_identity()
            .context("identity")?
            .downcast::<Vec<rustls::pki_types::CertificateDer<'static>>>()
            .map_err(|_| anyhow::anyhow!("identity"))?;
        let acct = svc.auth(&certs)?;
        ensure!(c.max_datagram_size().is_some(), "DATAGRAM unavailable");
        let (w, r) = c.accept_bi().await?;
        let mut s: Stream = Box::new(io::join(r, w));
        handshake(&mut s, true).await?;
        Ok::<_, anyhow::Error>((c, acct, identity::digest(&certs[0])))
    })
    .await??;
    let mux = Mux::new(c.clone(), svc.settings.clone(), acct.stats.clone(), None);
    drop(svc);
    // A revoked connection cancels its streams too, including idle associations.
    let mut streams = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            Some(_)=streams.join_next()=>{},
            incoming=c.accept_bi()=>{
                let Ok((w,r))=incoming else{break};
                let svc=generations.borrow().clone();
                let Some(acct)=svc.accounts.get(&fingerprint).cloned() else {break};
                let mux=mux.clone();
                streams.spawn(async move{
                    if svc.process(Box::new(io::join(r,w)),Some(mux),acct).await.is_err(){
                        tracing::debug!("stream closed");
                    }
                });
            }
        }
    }
    Ok(())
}
async fn tls_session(
    sock: TcpStream,
    svc: Arc<Service>,
    main: Arc<rustls::ServerConfig>,
    enroll: Arc<rustls::ServerConfig>,
) -> Result<()> {
    crate::tunnel::tune_tcp_stream(&sock)?;
    let (s, acct) = timeout(SETUP, async {
        let inc = tokio_rustls::LazyConfigAcceptor::new(Default::default(), sock).await?;
        let registering = inc
            .client_hello()
            .alpn()
            .is_some_and(|mut a| a.any(|p| p == identity::ENROLL));
        if registering {
            identity::registration(&svc.cfg).context("registration closed")?;
        }
        let mut tls = inc
            .into_stream(if registering { enroll } else { main })
            .await?;
        if registering {
            let dir = identity::registration(&svc.cfg).context("enrollment off")?;
            let token = wire::read(&mut tls, 64).await?;
            let node = identity::redeem(dir, std::str::from_utf8(&token)?)?;
            ensure!(
                svc.accounts
                    .contains_key(&identity::digest(identity::decode(&node.cert)?)),
                "inactive grant"
            );
            wire::send(&mut tls, &node).await?;
            tls.shutdown().await?;
            return Ok::<_, anyhow::Error>((None, None));
        }
        ensure!(
            tls.get_ref().1.alpn_protocol() == Some(identity::ALPN),
            "ALPN"
        );
        let acct = svc.auth(
            tls.get_ref()
                .1
                .peer_certificates()
                .context("missing identity")?,
        )?;
        let mut s: Stream = Box::new(tls);
        handshake(&mut s, false).await?;
        Ok((Some(s), Some(acct)))
    })
    .await??;
    if let (Some(s), Some(acct)) = (s, acct) {
        svc.process(s, None, acct).await?;
    }
    Ok(())
}
fn tls_configs(
    s: &Service,
) -> Result<(
    quinn::ServerConfig,
    Arc<rustls::ServerConfig>,
    Arc<rustls::ServerConfig>,
)> {
    let main = Arc::new(identity::server_tls(&s.cfg, false)?);
    let enroll = Arc::new(identity::server_tls(&s.cfg, true)?);
    if let Some(web) = &s.cfg.web {
        return self::web::configs(web, &s.settings, s.cfg.max_connections);
    }
    let mut qc = quinn::ServerConfig::with_crypto(Arc::new(
        quinn::crypto::rustls::QuicServerConfig::try_from(main.clone())?,
    ));
    let mut t = quinn::TransportConfig::default();
    s.settings.apply(&mut t);
    t.max_concurrent_uni_streams(0u8.into());
    qc.transport_config(Arc::new(t));
    Ok((qc, main, enroll))
}
pub fn check(c: Server) -> Result<()> {
    let s = Service::load(c)?;
    tls_configs(&s)?;
    Ok(())
}
pub async fn run(file: &str) -> Result<()> {
    let mut svc = Arc::new(Service::load(config::read(file)?)?);
    let (qc, mut main, mut enroll) = tls_configs(&svc)?;
    let addr = svc.cfg.listen.parse()?;
    let listener = TcpListener::bind(addr).await?;
    let ep = crate::tunnel::endpoint(addr, Some(qc))?;
    let limits = Arc::new(Semaphore::new(svc.cfg.max_connections));
    let (generations, current) = watch::channel(svc.clone());
    let mut reload = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())?;
    let mut report = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined1())?;
    let mut tasks = tokio::task::JoinSet::new();
    tracing::info!(%addr,"server ready");
    let stop = crate::shutdown();
    tokio::pin!(stop);
    loop {
        tokio::select! {
        _=&mut stop=>break,
        Some(_)=tasks.join_next()=>{},
        _=report.recv()=>{for a in svc.accounts.values(){tracing::info!(user=%a.name,stats=%a.stats.snapshot(),"account totals");}},
        _=reload.recv()=>{
            let next=(|| -> Result<_> {
                let mut s=Service::load(config::read(file)?)?;
                s.inherit(&svc)?;
                let tls=tls_configs(&s)?;
                Ok((s,tls))
            })();
            match next {
                Ok((s,(q,m,e)))=>{
                    let revoked=svc.cfg.registration!=s.cfg.registration || svc.cfg.invites!=s.cfg.invites || svc.cfg.bytes_per_second!=s.cfg.bytes_per_second || svc.cfg.ca!=s.cfg.ca || svc.accounts.keys().any(|k|!s.accounts.contains_key(k));
                    ep.set_server_config(Some(q));
                    main=m;
                    enroll=e;
                    svc=Arc::new(s);
                    generations.send_replace(svc.clone());
                    if revoked{tasks.abort_all();}
                    tracing::info!("configuration replaced");
                }
                Err(_)=>tracing::warn!("reload rejected")
            }
        },
        incoming=ep.accept()=>{
        let Some(inc)=incoming else{bail!("listener closed")};let Ok(slot)=limits.clone().try_acquire_owned() else{inc.refuse();continue};
        let service=current.clone();tasks.spawn(async move{let _slot=slot;let web=service.borrow().cfg.web.is_some();let result=if web {web::quic(inc,service).await}else{quic_session(inc,service).await};if result.is_err(){tracing::debug!("QUIC session ended");}});
        },
        accepted=listener.accept()=>{
        let (sock,_)=accepted?;let Ok(slot)=limits.clone().try_acquire_owned()else{continue};
        let (s,m,e,rx)=(svc.clone(),main.clone(),enroll.clone(),current.clone());tasks.spawn(async move{let _slot=slot;let result=if s.cfg.web.is_some(){web::tcp(sock,m,rx).await}else{tls_session(sock,s,m,e).await};if result.is_err(){tracing::debug!("TCP session ended");}});
        }
        }
    }
    ep.close(0u32.into(), b"shutdown");
    let _ = timeout(Duration::from_secs(3), async {
        while tasks.join_next().await.is_some() {}
        ep.wait_idle().await;
    })
    .await;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::DNS_RESERVE;

    #[tokio::test]
    async fn refusal_code_separates_dns_policy_timeout_and_refused_targets() {
        let dns = anyhow::Error::from(crate::tunnel::ResolveFailed).context("dial target");
        assert_eq!(refusal_code(&dns, false), 4);
        assert_eq!(
            refusal_code(&crate::tunnel::RestrictedDestination.into(), false),
            5
        );
        let elapsed = timeout(Duration::ZERO, std::future::pending::<()>())
            .await
            .unwrap_err();
        let timeout = anyhow::Error::from(elapsed);
        assert_eq!(refusal_code(&timeout, false), 6);
        assert_eq!(refusal_code(&anyhow::anyhow!("other"), true), 6);
        let refused =
            anyhow::Error::from(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))
                .context("connect");
        assert_eq!(refusal_code(&refused, false), 7);
        assert_eq!(refusal_code(&wire::Refused(2).into(), false), 2);
        assert_eq!(refusal_code(&wire::Refused(7).into(), false), 7);
        assert_eq!(refusal_code(&wire::Refused(99).into(), false), 3);
        assert_eq!(refusal_code(&anyhow::anyhow!("reset"), false), 3);
    }

    #[tokio::test]
    async fn dns_survives_udp_saturation_and_reload() -> Result<()> {
        let upstream = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
        let dns = serde_json::json!({
            "servers": [{"tag":"local", "address":format!("udp://{}", upstream.local_addr()?)}]
        });
        let service = test_service(dns.clone())?;
        let key = identity::digest("first");
        let account = &service.accounts[&key];
        let _user = account.flows.udp.try_acquire()?;
        let _global = service.flows.udp.try_acquire()?;
        let busy = (DNS_RESERVE - 1) as u32;
        let _user_dns = account.flows.dns.try_acquire_many(busy)?;
        let _global_dns = service.flows.dns.try_acquire_many(busy)?;

        let (mut client, stream) = io::duplex(4096);
        wire::send(&mut client, &Request::Dns { hops: 0 }).await?;
        let check = async {
            assert_eq!(wire::get::<Reply>(&mut client).await?.code, 0);
            // The last reserve slot is held until the framed response is sent.
            let mut next = test_service(dns)?;
            next.inherit(&service)?;
            assert_eq!(next.accounts[&key].flows.dns.available_permits(), 0);
            let other = &next.accounts[&identity::digest("second")];
            expect_busy(&next, other, Request::Dns { hops: 0 }).await?;
            assert_eq!(other.flows.dns.available_permits(), DNS_RESERVE);

            let query = b"\x12\x34\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x03dns\x04test\x00\x00\x01\x00\x01";
            wire::write(&mut client, query).await?;
            let mut packet = [0; 512];
            let (n, peer) = upstream.recv_from(&mut packet).await?;
            assert_eq!(&packet[12..n], &query[12..]);
            packet[2] |= 0x80;
            packet[7] = 1;
            let a = b"\xc0\x0c\x00\x01\x00\x01\x00\x00\x00\x1e\x00\x04\xc0\x00\x02\x01";
            packet[n..n + a.len()].copy_from_slice(a);
            upstream.send_to(&packet[..n + a.len()], peer).await?;
            let answer = wire::read(&mut client, 4096).await?;
            assert_eq!(&answer[..2], &query[..2]);
            assert_eq!(answer[7], 1);
            assert!(answer.ends_with(&[192, 0, 2, 1]));
            Result::<_>::Ok(next)
        };
        let (_, next) = timeout(SETUP, async {
            tokio::try_join!(
                service.process(Box::new(stream), None, account.clone()),
                check
            )
        })
        .await??;
        assert_eq!(next.flows.dns.available_permits(), 1);
        assert_eq!(next.accounts[&key].flows.dns.available_permits(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn dns_bursts_use_regular_slots_and_stop_at_each_limit() -> Result<()> {
        let service = test_service(serde_json::json!({}))?;
        let account = &service.accounts[&identity::digest("first")];
        let _user_dns = account.flows.dns.try_acquire_many(DNS_RESERVE as u32)?;
        let _global_dns = service.flows.dns.try_acquire_many(DNS_RESERVE as u32)?;
        let user_udp = account.flows.udp.try_acquire()?;
        expect_busy(&service, account, Request::Dns { hops: 0 }).await?;
        assert_eq!(service.flows.udp.available_permits(), 1);
        drop(user_udp);

        let (mut client, stream) = io::duplex(4096);
        wire::send(&mut client, &Request::Dns { hops: 0 }).await?;
        let check = async {
            assert_eq!(wire::get::<Reply>(&mut client).await?.code, 0);
            assert_eq!(account.flows.udp.available_permits(), 0);
            assert_eq!(service.flows.udp.available_permits(), 0);
            client.shutdown().await?;
            Result::<()>::Ok(())
        };
        let (result, closed) = timeout(SETUP, async {
            tokio::join!(
                service.process(Box::new(stream), None, account.clone()),
                check
            )
        })
        .await?;
        closed?;
        assert!(result.is_err());
        assert_eq!(account.flows.udp.available_permits(), 1);
        assert_eq!(service.flows.udp.available_permits(), 1);
        Ok(())
    }

    #[test]
    fn only_valid_quic_rebinds_can_use_the_bounded_probe_slot() -> Result<()> {
        let flows = FlowLimits::new(1);
        let hello = Request::Hello {
            version: 1,
            datagram: true,
        };
        let _busy = flows.udp.try_acquire()?;
        assert!(flows.acquire(&hello, false).is_none());
        for (version, datagram) in [(2, true), (1, false)] {
            let invalid = Request::Hello { version, datagram };
            assert!(flows.acquire(&invalid, true).is_none());
        }
        let _probe = flows.acquire(&hello, true).unwrap();
        assert!(flows.acquire(&hello, true).is_none());
        assert_eq!(flows.dns.available_permits(), DNS_RESERVE);
        Ok(())
    }

    #[test]
    fn restrict() {
        for ip in [
            "127.0.0.1",
            "169.254.169.254",
            "::ffff:192.168.0.2",
            "::1",
            "fd00::1",
            "fe80::1",
            "100.100.100.200",
            "168.63.129.16",
            "64:ff9b::a00:1",
        ] {
            assert!(!public(ip.parse().unwrap()));
        }
        assert!(public("1.1.1.1".parse().unwrap()));
        assert!(public("2606:4700:4700::1111".parse().unwrap()));
    }
}
