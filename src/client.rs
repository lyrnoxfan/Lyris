use crate::{
    config::{self, Client},
    guard, inbound,
    stats::{Live, Stats},
    tunnel::{IDLE, Packet, Peer, SETUP},
    wire::{Stream, Target},
};
use anyhow::{Context, Result, bail, ensure};
use lyris::{
    dns::{Dns, DnsConfig, DnsRelay},
    router::{Flow, Router},
};
use std::{
    fs,
    net::SocketAddr,
    os::unix::fs::{FileTypeExt, PermissionsExt},
    path::Path,
    sync::{Arc, atomic::Ordering::Relaxed},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, UdpSocket, UnixListener, UnixStream},
    sync::{Semaphore, watch},
    time::timeout,
};

// A saturated data plane must still resolve names. Keep the first DNS
// flows off ordinary slots so idle TCP resolvers cannot block application traffic.
pub const DNS_RESERVE: usize = 16;
pub static CORE_DNS: std::sync::LazyLock<Arc<Semaphore>> =
    std::sync::LazyLock::new(|| Arc::new(Semaphore::new(DNS_RESERVE)));

pub fn flow_slot(
    limit: &Arc<Semaphore>,
    reserve: &Arc<Semaphore>,
    port: u16,
) -> Result<tokio::sync::OwnedSemaphorePermit, tokio::sync::TryAcquireError> {
    if port == 53
        && let Ok(slot) = reserve.clone().try_acquire_owned()
    {
        return Ok(slot);
    }
    limit.clone().try_acquire_owned()
}

struct Pool {
    nodes: Vec<Arc<Peer>>,
    chain: Option<crate::tunnel::Chain>,
}
impl Pool {
    fn candidates<'a>(&'a self, via: &'a str) -> impl Iterator<Item = &'a Peer> {
        self.nodes
            .iter()
            .map(Arc::as_ref)
            .filter(move |p| via == "proxy" || via == p.node.name)
    }
}
// Web flows have a 12s outer deadline including the exit reply. Native
// auto mode may spend up to three seconds proving the QUIC path unresponsive
// before dialing TCP. Leave room for the TCP handshake and HELLO instead of
// letting the caller's timeout cancel the fallback mid-flight.
fn peer_budget(node: &config::Node) -> Duration {
    if node.transport == "auto" || crate::web::selected(node) {
        SETUP + Duration::from_secs(3)
    } else {
        SETUP
    }
}
#[async_trait::async_trait]
impl DnsRelay for Pool {
    async fn exchange(&self, via: &str, wire: &[u8]) -> Result<Vec<u8>> {
        if via == "proxy"
            && let Some(chain) = &self.chain
        {
            return timeout(SETUP * 2, chain.dns(wire)).await?;
        }
        for n in self.candidates(via) {
            if let Ok(Ok(res)) = timeout(peer_budget(&n.node), n.dns(wire, 0)).await {
                return Ok(res);
            }
        }
        bail!("no DNS route")
    }
    async fn dial_tcp(&self, via: &str, peer: SocketAddr) -> Result<lyris::dns::BoxDnsStream> {
        let target = Target::new(peer.ip().to_string(), peer.port())?;
        if via == "proxy"
            && let Some(chain) = &self.chain
        {
            return Ok(Box::new(timeout(SETUP * 2, chain.tcp(target)).await??));
        }
        for n in self.candidates(via) {
            if let Ok(Ok(stream)) = timeout(peer_budget(&n.node), n.tcp(target.clone(), 0)).await {
                return Ok(Box::new(stream));
            }
        }
        bail!("no DNS route")
    }
}
// A connected UDP socket or stream tunnel cannot migrate to a new
// interface. Reopen lazily, keeping the application socket and first packet.
pub struct UdpFlow {
    pub packet: Packet,
    pub live: Live,
    epoch: u64,
    target: Target,
    inbound: &'static str,
    uid: Option<u32>,
    stats: Arc<Stats>,
}

impl UdpFlow {
    pub async fn open(
        app: &App,
        target: Target,
        inbound: &'static str,
        uid: Option<u32>,
    ) -> Result<Self> {
        let epoch = app.stats.network_epoch.load(Relaxed);
        let (packet, live) = timeout(SETUP * 2, app.udp(target.clone(), inbound, uid)).await??;
        Ok(Self {
            packet,
            live,
            epoch,
            target,
            inbound,
            uid,
            stats: app.stats.clone(),
        })
    }

    pub async fn send(&mut self, state: &State, bytes: &[u8]) -> Result<()> {
        let epoch = self.stats.network_epoch.load(Relaxed);
        if self.epoch != epoch {
            if matches!(self.packet, Packet::Quic(_)) {
                // Peer::changed rebinds and verifies the existing QUIC path.
                self.epoch = epoch;
            } else if matches!(self.packet, Packet::Direct { .. }) {
                // Unconnected direct sockets keep their local port across link
                // flaps so NAT mappings and pending replies stay valid.
                self.epoch = epoch;
            } else {
                let app = state.borrow().clone();
                *self = Self::open(&app, self.target.clone(), self.inbound, self.uid).await?;
            }
        }
        self.packet.send(bytes).await?;
        self.live.sent(bytes.len());
        Ok(())
    }
}

pub struct App {
    pub cfg: Client,
    pub dns: Dns,
    pub router: Router,
    pool: Arc<Pool>,
    pub stats: Arc<Stats>,
    pub limit: Arc<Semaphore>,
    network_reset_at: std::sync::Mutex<Option<std::time::Instant>>,
    refreshed_epoch: tokio::sync::Mutex<u64>,
}
impl App {
    pub fn new(cfg: Client, stats: Arc<Stats>) -> Result<Arc<Self>> {
        let (router, settings) = cfg.validate()?;
        let mut peers = vec![];
        for n in &cfg.nodes {
            peers.push(Arc::new(Peer::new(
                n.clone(),
                settings.clone(),
                stats.clone(),
            )?));
        }
        for r in &cfg.rules {
            ensure!(
                matches!(r.outbound.as_str(), "block" | "proxy" | "direct")
                    || cfg.upstreams.contains_key(&r.outbound)
                    || cfg.nodes.iter().any(|n| n.name == r.outbound),
                "unknown outbound"
            );
        }
        let chain = if cfg.chain.is_empty() {
            None
        } else {
            Some(crate::tunnel::Chain::new(&peers, &cfg.chain)?)
        };
        let pool = Arc::new(Pool {
            nodes: peers,
            chain,
        });
        let mut dns_cfg = cfg.dns.clone().unwrap_or_else(|| {
            if cfg.mode == "direct" || cfg.nodes.is_empty() {
                DnsConfig::default()
            } else {
                DnsConfig::tunnel()
            }
        });
        if cfg.mode != "direct" && !cfg.nodes.is_empty() && dns_cfg.servers.is_empty() {
            let via = DnsConfig::tunnel();
            dns_cfg.servers = via.servers;
            if dns_cfg.timeout_ms == DnsConfig::default().timeout_ms {
                dns_cfg.timeout_ms = via.timeout_ms;
            }
        }
        for upstream in &dns_cfg.servers {
            if let Some(via) = upstream
                .address
                .strip_prefix("lyris://")
                .or(upstream.via.as_deref())
            {
                ensure!(
                    (via == "proxy" && !cfg.nodes.is_empty())
                        || cfg.nodes.iter().any(|n| n.name == via),
                    "unknown DNS outbound"
                );
            }
        }
        let dns = Dns::new(dns_cfg)?.with_relay(pool.clone());
        if let Some(addr) = &cfg.dns_listen {
            dns.check_listener(addr.parse()?)?;
        }
        let limit = Arc::new(Semaphore::new(cfg.max_connections));
        Ok(Arc::new(Self {
            cfg,
            dns,
            router,
            pool,
            refreshed_epoch: tokio::sync::Mutex::new(stats.network_epoch.load(Relaxed)),
            stats,
            limit,
            network_reset_at: std::sync::Mutex::new(None),
        }))
    }
    pub async fn probe_chain(&self) -> Result<serde_json::Value> {
        let chain = self.pool.chain.as_ref().context("no chain selected")?;
        Ok(chain.probe().await)
    }
    pub fn invalidate_network(&self) {
        // Kotlin ConnectivityManager and the Root rtnetlink watcher both
        // observe a handoff. Coalesce bursts so one event cannot cancel DNS
        // several times or rebuild every peer concurrently.
        {
            let mut last = self.network_reset_at.lock().unwrap();
            if last.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
                return;
            }
            *last = Some(std::time::Instant::now());
        }
        // Publish the new path before waking DNS waiters.
        crate::tunnel::clear_endpoint_cache();
        self.stats
            .network_epoch
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        self.dns.network_changed();
    }

    pub async fn refresh_peers(&self) {
        // Don't discard a later handoff while a previous rebind is pending.
        // Queued notifications for the same epoch share the completed refresh.
        let mut refreshed = self.refreshed_epoch.lock().await;
        let epoch = self
            .stats
            .network_epoch
            .load(std::sync::atomic::Ordering::Acquire);
        if *refreshed == epoch {
            return;
        }
        futures::future::join_all(self.pool.nodes.iter().map(|p| p.changed())).await;
        *refreshed = epoch;
    }
    fn route(
        &self,
        mut t: Target,
        network: &str,
        inbound: &str,
        uid: Option<u32>,
    ) -> Result<(Target, String, Live)> {
        if let Ok(ip) = t.host.parse()
            && let Some(domain) = self.dns.reverse(ip).inspect_err(|_| {
                // A stale synthetic answer from an earlier session cannot be
                // mapped back to its name. Count it: the flow fails fast and
                // the application has to resolve again.
                self.stats.fakeip_misses.fetch_add(1, Relaxed);
            })?
        {
            t = Target::new(domain, t.port)?;
        }
        let decision = self.router.explain(&Flow {
            host: &t.host,
            port: t.port,
            network,
            inbound,
            uid,
            package: uid.and_then(|id| self.cfg.packages.get(&id).map(String::as_str)),
        });
        let out = decision.outbound;
        if out == "block" {
            return Err(crate::wire::Refused(5).into());
        }
        let live = self.stats.track(
            t.authority(),
            network,
            &out,
            decision.rule_index,
            inbound,
            uid,
        );
        Ok((t, out, live))
    }
    pub async fn tcp(&self, t: Target, inbound: &str, uid: Option<u32>) -> Result<(Stream, Live)> {
        let (t, via, live) = self.route(t, "tcp", inbound, uid)?;
        if via == "direct" {
            let sock = crate::tunnel::dial_target(
                &self.dns,
                &t,
                |_| true,
                |addrs| async move { crate::tunnel::connect_tcp(&addrs).await },
            )
            .await?;
            sock.set_nodelay(true)?;
            return Ok((Box::new(sock), live));
        }
        if let Some(up) = self.cfg.upstreams.get(&via) {
            return Ok((inbound::upstream_tcp(up, &t).await?, live));
        }
        if via == "proxy"
            && let Some(chain) = &self.pool.chain
        {
            let result = timeout(SETUP * 2, chain.tcp(t)).await??;
            live.peer(&chain.label);
            return Ok((result, live));
        }
        // Keep the last failure: a bare "no TCP route" hides whether the node
        // refused this destination, timed out or never answered.
        let mut last = None;
        for p in self.pool.candidates(&via) {
            match timeout(peer_budget(&p.node), p.tcp(t.clone(), 0)).await {
                Ok(Ok(stream)) => {
                    live.peer(&p.node.name);
                    return Ok((stream, live));
                }
                Ok(Err(err)) => last = Some(err),
                Err(err) => last = Some(anyhow::Error::new(err).context("TCP setup timed out")),
            }
        }
        Err(last.unwrap_or_else(|| anyhow::anyhow!("no TCP route")))
    }
    pub async fn udp(&self, t: Target, inbound: &str, uid: Option<u32>) -> Result<(Packet, Live)> {
        let (t, via, live) = self.route(t, "udp", inbound, uid)?;
        if via == "direct" {
            let packet = crate::tunnel::dial_target(
                &self.dns,
                &t,
                |_| true,
                |addrs| async move { Packet::direct(&addrs).await },
            )
            .await?;
            return Ok((packet, live));
        }
        if let Some(up) = self.cfg.upstreams.get(&via) {
            return Ok((inbound::upstream_udp(up, &t).await?, live));
        }
        if via == "proxy"
            && let Some(chain) = &self.pool.chain
        {
            let result = timeout(SETUP * 2, chain.udp(t)).await??;
            live.peer(&chain.label);
            return Ok((result, live));
        }
        let mut last = None;
        for p in self.pool.candidates(&via) {
            match timeout(peer_budget(&p.node), p.udp(t.clone(), 0)).await {
                Ok(Ok(sock)) => {
                    live.peer(&p.node.name);
                    return Ok((sock, live));
                }
                Ok(Err(err)) => last = Some(err),
                Err(err) => last = Some(anyhow::Error::new(err).context("UDP setup timed out")),
            }
        }
        Err(last.unwrap_or_else(|| anyhow::anyhow!("no UDP route")))
    }
    pub async fn dns_tcp(&self, conn: Stream) -> Result<()> {
        use futures::{StreamExt, stream::FuturesUnordered};
        async fn read_question(
            reader: &mut tokio::io::ReadHalf<Stream>,
        ) -> Result<Option<Vec<u8>>> {
            let mut len = [0u8; 2];
            if timeout(IDLE, reader.read(&mut len[..1])).await?? == 0 {
                return Ok(None);
            }
            timeout(SETUP, async {
                len[1] = reader.read_u8().await?;
                let n = u16::from_be_bytes(len);
                ensure!((12..=4096).contains(&n), "invalid DNS query size");
                let mut packet = vec![0; usize::from(n)];
                reader.read_exact(&mut packet).await?;
                Ok(Some(packet))
            })
            .await?
        }
        async fn send_answer(
            writer: &mut tokio::io::WriteHalf<Stream>,
            answer: Vec<u8>,
        ) -> Result<()> {
            let mut frame = Vec::with_capacity(2 + answer.len());
            frame.extend_from_slice(&u16::try_from(answer.len())?.to_be_bytes());
            frame.extend_from_slice(&answer);
            timeout(SETUP, writer.write_all(&frame)).await??;
            Ok(())
        }
        let (mut reader, mut writer) = tokio::io::split(conn);
        // RFC 7766 identifies out-of-order responses by transaction ID.
        // Never cancel a partial read when another query finishes.
        let mut pending = FuturesUnordered::new();
        loop {
            let read = read_question(&mut reader);
            tokio::pin!(read);
            let packet = loop {
                tokio::select! {
                    question = &mut read, if pending.len() < 8 => break question?,
                    Some(answer) = pending.next(), if !pending.is_empty() => {
                        send_answer(&mut writer,answer?).await?;
                    }
                }
            };
            let Some(packet) = packet else { break };
            pending.push(async move { timeout(SETUP * 2, self.dns.query(&packet)).await? });
        }
        while let Some(answer) = pending.next().await {
            send_answer(&mut writer, answer?).await?;
        }
        Ok(())
    }
}
pub type State = watch::Receiver<Arc<App>>;
impl App {
    pub(crate) fn status(&self, detail: bool, vpn: bool) -> serde_json::Value {
        let s = &self.stats;
        let mut data = if detail { s.snapshot() } else { s.summary() };
        let dns = self.dns.stats();
        data["dns_hits"] = dns.hits.into();
        data["dns_upstream_attempts"] = dns.upstream_attempts.into();
        data["dns_failures"] = dns.failures.into();
        data["dns_timeouts"] = dns.timeouts.into();
        data["dns_slow_successes"] = dns.slow_successes.into();
        data["flow_limit"] = self.cfg.max_connections.into();
        data["flow_used"] = self
            .cfg
            .max_connections
            .saturating_sub(self.limit.available_permits())
            .into();
        data["flow_refusals"] = s.flow_refusals.load(Relaxed).into();
        data["web_session_timeouts"] = s.web_session_timeouts.load(Relaxed).into();
        data["web_header_timeouts"] = s.web_header_timeouts.load(Relaxed).into();
        data["web_reply_timeouts"] = s.web_reply_timeouts.load(Relaxed).into();
        data["h3_fallbacks"] = s.h3_fallbacks.load(Relaxed).into();
        data["root_tcp_refused"] = s.root_tcp_refused.load(Relaxed).into();
        data["root_tcp_timeout"] = s.root_tcp_timeout.load(Relaxed).into();
        data["root_tcp_exit_timeout"] = s.root_tcp_exit_timeout.load(Relaxed).into();
        data["root_tcp_local_timeout"] = s.root_tcp_local_timeout.load(Relaxed).into();
        data["root_tcp_other"] = s.root_tcp_other.load(Relaxed).into();
        data["root_tcp_dns"] = s.root_tcp_dns.load(Relaxed).into();
        data["root_tcp_blocked"] = s.root_tcp_blocked.load(Relaxed).into();
        data["root_udp_opened"] = s.root_udp_opened.load(Relaxed).into();
        data["root_udp_failures"] = s.root_udp_failures.load(Relaxed).into();
        data["root_udp_refused"] = s.root_udp_refused.load(Relaxed).into();
        data["root_udp_timeout"] = s.root_udp_timeout.load(Relaxed).into();
        data["root_udp_exit_timeout"] = s.root_udp_exit_timeout.load(Relaxed).into();
        data["root_udp_local_timeout"] = s.root_udp_local_timeout.load(Relaxed).into();
        data["root_udp_dns"] = s.root_udp_dns.load(Relaxed).into();
        data["root_udp_blocked"] = s.root_udp_blocked.load(Relaxed).into();
        data["root_udp_other"] = s.root_udp_other.load(Relaxed).into();
        data["root_uid_rejected"] = s.root_uid_rejected.load(Relaxed).into();
        data["fakeip_misses"] = s.fakeip_misses.load(Relaxed).into();
        if vpn {
            data["tun_in_packets"] = s.tun_in_packets.load(Relaxed).into();
            data["tun_out_packets"] = s.tun_out_packets.load(Relaxed).into();
            data["tun_rejected"] = s.tun_rejected.load(Relaxed).into();
        }
        if let Some(bridge) = *s.bridge.lock().unwrap() {
            data["bridge_ipv6"] = bridge.ipv6.into();
            data["bridge_queue_drops"] = bridge.queue_drops.into();
            data["bridge_flow_refusals"] = bridge.flow_refusals.into();
            data["bridge_loop_rejections"] = bridge.loop_rejections.into();
        }
        data
    }

    pub(crate) fn admit(
        &self,
        port: u16,
    ) -> Result<tokio::sync::OwnedSemaphorePermit, tokio::sync::TryAcquireError> {
        flow_slot(&self.limit, &CORE_DNS, port).inspect_err(|_| {
            self.stats.flow_refusals.fetch_add(1, Relaxed);
        })
    }
}
async fn dns_loop(addr: SocketAddr, state: State) -> Result<()> {
    let tcp = TcpListener::bind(addr).await?;
    let udp = Arc::new(UdpSocket::bind(addr).await?);
    let mut buf = vec![0; 65535];
    loop {
        tokio::select! {
        req=tcp.accept()=>{let (s,_)=req?;let app=state.borrow().clone();let Ok(slot)=app.admit(53)else{continue};
        tokio::spawn(async move{let _slot=slot;let _=app.dns_tcp(Box::new(s)).await;});},
        data=udp.recv_from(&mut buf)=>{let (n,src)=data?;
        let app=state.borrow().clone();let Ok(slot)=app.admit(53)else{continue};
        let(s,q)=(udp.clone(),buf[..n].to_vec());tokio::spawn(async move{let _slot=slot;if let Ok(Ok(res))=timeout(SETUP*2,app.dns.query_udp(&q)).await{let _=s.send_to(&res,src).await;}});
        }
        }
    }
}
pub struct Local(pub UnixListener, String);
impl Local {
    pub async fn bind(path: &str) -> Result<Self> {
        if let Ok(md) = fs::symlink_metadata(path) {
            ensure!(md.file_type().is_socket(), "control path occupied");
            let e = UnixStream::connect(path)
                .await
                .err()
                .context("instance already running")?;
            ensure!(
                e.kind() == std::io::ErrorKind::ConnectionRefused,
                "cannot verify control socket"
            );
            fs::remove_file(path)?;
        }
        let socket = UnixListener::bind(Path::new(path))?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        Ok(Self(socket, path.to_string()))
    }
}
impl Drop for Local {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.1);
    }
}
pub async fn control(path: &str, cmd: &str) -> Result<()> {
    let mut s = UnixStream::connect(path).await?;
    ensure!(
        s.peer_cred()?.uid() == unsafe { libc::geteuid() },
        "foreign socket"
    );
    s.write_all(format!("{cmd}\n").as_bytes()).await?;
    let mut body = String::new();
    s.take(1048576).read_to_string(&mut body).await?;
    let v: serde_json::Value = serde_json::from_str(&body)?;
    ensure!(v.get("error").is_none(), "operation rejected");
    println!("{body}");
    Ok(())
}
pub async fn run(file: &str, vpn: bool) -> Result<()> {
    let stats = Stats::new();
    let cfg: Client = config::read(file)?;
    guard::validate_daemon_client(&cfg)?;
    let initial = App::new(cfg, stats.clone())?;
    // Root restarts otherwise orphan FakeIP answers cached by apps for minutes,
    // failing every reconnect to them. Persist leases across daemon restarts.
    let lease_path = if initial.dns.export_leases_json(1).is_some() {
        Path::new(&initial.cfg.control)
            .parent()
            .map(|d| d.join("fakeip-leases.json"))
    } else {
        None
    };
    if let Some(path) = &lease_path
        && let Ok(bytes) = std::fs::read(path)
    {
        initial.dns.import_leases_json(&bytes);
    }
    fn flush_fake_leases(dns: &lyris::dns::Dns, path: &Option<std::path::PathBuf>) {
        if let Some(path) = path
            && let Some(bytes) = dns.export_leases_json(4096)
        {
            let tmp = path.with_extension("tmp");
            if std::fs::write(&tmp, &bytes).is_ok() {
                let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
                let _ = std::fs::rename(&tmp, path);
            }
        }
    }
    ensure!(
        !vpn || (!initial.cfg.transparent && !initial.router.requires_uid()),
        "VPN mode requires transparent=false and no UID rules"
    );
    // In transparent mode the only data path is the authenticated guard socket.
    let listener = if initial.cfg.transparent || vpn {
        None
    } else {
        Some(TcpListener::bind(&initial.cfg.listen).await?)
    };
    let accept = || async {
        match listener.as_ref() {
            Some(l) => l.accept().await,
            None => std::future::pending().await,
        }
    };
    let local = Local::bind(&initial.cfg.control).await?;
    let dns_addr = initial
        .cfg
        .dns_listen
        .clone()
        .filter(|_| !initial.cfg.transparent && !vpn);
    let guard_path = initial
        .cfg
        .guard
        .clone()
        .filter(|_| initial.cfg.transparent);
    let (sender, state) = watch::channel(initial);
    let dns = async {
        if let Some(a) = dns_addr {
            dns_loop(a.parse()?, state.clone()).await
        } else {
            std::future::pending().await
        }
    };
    let root = async {
        if vpn {
            crate::vpn::serve(state.clone()).await
        } else if let Some(a) = guard_path {
            guard::serve(&a, state.clone()).await
        } else {
            std::future::pending().await
        }
    };
    let stop = async {
        #[cfg(target_os = "android")]
        if file == "-" {
            // Watch the parent process rather than the short-lived thread spawning it.
            let parent = unsafe { libc::getppid() };
            let orphan = async {
                while parent > 1 && unsafe { libc::getppid() } == parent {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            };
            tokio::select! {_=orphan=>{},_=crate::shutdown()=>{}}
            return;
        }
        crate::shutdown().await;
    };
    tokio::pin!(dns, root, stop);
    let mut workers = tokio::task::JoinSet::new();
    let replace = |cfg: Client| -> Result<()> {
        guard::validate_daemon_client(&cfg)?;
        let mut app = App::new(cfg, stats.clone())?;
        {
            let current = state.borrow();
            let new = Arc::get_mut(&mut app).unwrap();
            ensure!(
                !vpn || !new.router.requires_uid(),
                "VPN cannot resolve connection UID"
            );
            new.dns.inherit_leases(&current.dns);
            new.limit = current.limit.clone();
            ensure!(
                app.cfg.listen == current.cfg.listen
                    && app.cfg.control == current.cfg.control
                    && app.cfg.dns_listen == current.cfg.dns_listen
                    && app.cfg.guard == current.cfg.guard
                    && app.cfg.transparent == current.cfg.transparent
                    && (!app.cfg.transparent
                        || app.router.requires_uid() == current.router.requires_uid())
                    && app.cfg.max_connections == current.cfg.max_connections,
                "restart required"
            );
        }
        sender.send_replace(app);
        Ok(())
    };
    let reload = || -> Result<()> {
        ensure!(file != "-", "stdin configuration");
        replace(config::read(file)?)
    };
    let mut hup = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())?;
    tracing::info!("client ready");
    let mut persist_tick = tokio::time::interval(Duration::from_secs(15));
    persist_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
        _=&mut stop=>{flush_fake_leases(&state.borrow().dns, &lease_path);break},
        _=persist_tick.tick()=>{flush_fake_leases(&state.borrow().dns, &lease_path);},
        res=&mut root=>return res,
        res=&mut dns=>return res,
        _=hup.recv()=>if reload().is_err(){tracing::warn!("reload rejected")},
        Some(_)=workers.join_next()=>{},
        request=local.0.accept()=>{
        let (s,_)=request?;if s.peer_cred()?.uid()!=unsafe{libc::geteuid()}{continue}
        let mut buf=String::new();
        let mut reader=BufReader::new(s);
        if !matches!(timeout(Duration::from_millis(500),(&mut reader).take(64).read_line(&mut buf)).await,Ok(Ok(_))){continue;}
        // The unprivileged same-UID controller can replace a running Root
        // profile without invoking su or changing interception rules. The
        // frame stays on the private socket. Never log parser errors or bytes.
        let applied = if buf == "apply\n" && file == "-" && state.borrow().cfg.transparent {
            let body = timeout(Duration::from_secs(2), crate::wire::read(&mut reader, 1048576)).await;
            match body {
                Ok(Ok(bytes)) => serde_json::from_slice(&bytes).is_ok_and(|cfg|replace(cfg).is_ok()),
                _ => false
            }
        } else { false };
        let mut sock=reader.into_inner();
        let response=match buf.trim(){
        "status"=>state.borrow().status(true,vpn),
        "summary"=>state.borrow().status(false,vpn),
        "stop"=>serde_json::json!({"ok":true}),
        "apply" if applied=>serde_json::json!({"ok":true}),
        "reload" if reload().is_ok()=>serde_json::json!({"ok":true}),
        "network"=>{let a=state.borrow().clone();a.invalidate_network();tokio::spawn(async move{a.refresh_peers().await;});serde_json::json!({"ok":true})},
        _=>serde_json::json!({"error":"rejected"})
        };
        let _=timeout(Duration::from_millis(500),sock.write_all(format!("{response}\n").as_bytes())).await;
        if buf.trim()=="stop"{flush_fake_leases(&state.borrow().dns, &lease_path);break;}
        },
        req=accept()=>{
        let (s,_)=req?;let app=state.borrow().clone();let Ok(slot)=app.admit(0)else{continue};
        workers.spawn(async move{let _slot=slot;if inbound::mixed(s,app).await.is_err(){tracing::debug!("inbound ended");}});
        }
        }
    }
    stats.transparent.store(false, Relaxed);
    let _ = timeout(Duration::from_secs(1), async {
        while workers.join_next().await.is_some() {}
    })
    .await;
    Ok(())
}

#[cfg(test)]
mod handoff_tests {
    use super::*;

    #[tokio::test]
    async fn concurrent_refresh_waits_for_previous_rebind() -> Result<()> {
        let cfg = serde_json::from_str(r#"{"mode":"direct"}"#)?;
        let app = App::new(cfg, Stats::new())?;
        let previous = app.refreshed_epoch.lock().await;
        app.invalidate_network();
        app.invalidate_network();
        let mut pending = Box::pin(app.refresh_peers());
        assert!(futures::poll!(&mut pending).is_pending());
        drop(previous);
        pending.await;
        assert_eq!(*app.refreshed_epoch.lock().await, 1);
        assert_eq!(app.dns.stats().generation, 1);
        Ok(())
    }
}
