//! Root owns only marked loopback interception, sockets and the reversible rule set.
//! Routing, credentials, TLS and parsing of remote data stay in the unprivileged app.
mod bridge;
mod daemon;
mod rules;
mod sockets;
use crate::{
    client::{Local, State},
    server,
    tunnel::{IDLE, Packet, SETUP},
    wire::{self, Target},
};
use anyhow::{Context, Result, bail, ensure};
pub use daemon::{daemon, validate_daemon_client};
pub use rules::{recover, watch};
use serde::{Deserialize, Serialize};
use std::{
    net::SocketAddr,
    os::unix::fs::MetadataExt,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, atomic::Ordering::Relaxed},
    time::Duration,
};
use tokio::{
    io::{self, AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UnixStream},
    sync::Semaphore,
    time::timeout,
};

static GUARD_DNS: std::sync::LazyLock<Arc<Semaphore>> =
    std::sync::LazyLock::new(|| Arc::new(Semaphore::new(crate::client::DNS_RESERVE)));

#[derive(clap::Args)]
pub struct Options {
    pub path: PathBuf,
    pub uid: u32,
    #[arg(long, value_delimiter = ',', conflicts_with = "exclude")]
    pub include: Vec<u32>,
    #[arg(long, value_delimiter = ',')]
    pub exclude: Vec<u32>,
    #[arg(long)]
    pub lan: bool,
    /// Only explicitly selected Android tethered downstreams. Never an uplink wildcard.
    #[arg(long, value_delimiter=',',value_parser=["wifi","usb","bluetooth","ethernet"], conflicts_with_all=["include","exclude","bpf2socks"])]
    pub share: Vec<String>,
    #[arg(long, conflicts_with_all=["include","exclude","ipv4_only"])]
    pub bpf2socks: bool,
    /// Root-owned TUN, no VpnService or transparent sockets.
    #[arg(long, conflicts_with_all=["include","exclude","share","bpf2socks"])]
    pub root_tun: bool,
    /// Explicitly for isolated IPv4-only test networks.
    #[arg(long)]
    pub ipv4_only: bool,
}
#[derive(Serialize, Deserialize)]
struct Origin {
    dest: SocketAddr,
    uid: Option<u32>,
    udp: bool,
}
impl Options {
    fn accepts(&self, uid: Option<u32>, port: u16) -> bool {
        if uid == Some(0)
            && matches!(port, 53 | 853)
            && self.include.is_empty()
            && self.exclude.is_empty()
        {
            return true;
        }
        match uid {
            Some(id) => {
                ((cfg!(test) && self.uid == 0) || (id != self.uid && id != 0))
                    && !self.exclude.contains(&id)
                    && (self.include.is_empty() || self.include.contains(&id))
            }
            None => self.include.is_empty() && self.exclude.is_empty(),
        }
    }
    async fn connect(&self) -> Result<UnixStream> {
        let s = UnixStream::connect(&self.path).await?;
        ensure!(s.peer_cred()?.uid() == self.uid, "unexpected app identity");
        Ok(s)
    }
}
pub async fn run(opt: Options) -> Result<()> {
    ensure!(unsafe { libc::geteuid() } == 0, "Root required");
    ensure!(
        opt.uid >= 10000
            && opt.path.is_absolute()
            && std::fs::symlink_metadata(&opt.path)?.uid() == opt.uid,
        "invalid app socket"
    );
    ensure!(
        !cfg!(target_os = "android") || !opt.ipv4_only,
        "dual stack required"
    );
    let session = opt.connect().await?;
    run_connected(opt, session).await
}
async fn run_connected(opt: Options, mut session: UnixStream) -> Result<()> {
    let opt = Arc::new(opt);
    session.write_u8(if opt.root_tun { 5 } else { 1 }).await?;
    let response = timeout(SETUP, session.read_u8()).await??;
    ensure!((1..=2).contains(&response), "guard handshake failed");
    let verify_uid = response == 2 || !opt.include.is_empty() || !opt.exclude.is_empty();
    daemon::stage(b'S')?;
    let (four, bpf_token) = if opt.root_tun {
        ensure!(
            !verify_uid && opt.share.is_empty() && !opt.bpf2socks,
            "Root TUN requires device-wide capture"
        );
        (None, None)
    } else if opt.bpf2socks {
        ensure!(!verify_uid, "BPF driver has no user routing metadata");
        (
            Some(bridge::bind_loopback_pair()?),
            Some(bridge::generate_token()),
        )
    } else {
        (Some(sockets::listen(false)?), None)
    };
    let port4 = four
        .as_ref()
        .map(|(t, _)| t.local_addr().map(|a| a.port()))
        .transpose()?
        .unwrap_or(0);
    let six = if opt.ipv4_only || opt.bpf2socks || opt.root_tun {
        None
    } else {
        Some(sockets::listen(true)?)
    };
    let port6 = if opt.root_tun && !opt.ipv4_only {
        Some(0)
    } else {
        six.as_ref()
            .map(|(t, _)| t.local_addr().map(|a| a.port()))
            .transpose()?
    };
    daemon::stage(b'P')?;
    let lock = rules::prepare(&opt, port4, port6)?;
    let mut watchdog = Command::new(std::env::current_exe()?)
        .args(["watch", &opt.uid.to_string(), &lock.tag().to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let result = async {
        daemon::stage(b'A')?;
        if opt.root_tun {
            daemon::stage(b'U')?;
            timeout(SETUP, lock.attach_tun(&mut session)).await??;
            daemon::stage(b'A')?;
        }
        let helper = if opt.bpf2socks {
            let token = bpf_token.as_deref().context("missing bridge token")?;
            rules::apply_bpf(&lock)?;
            Some(bridge::start(&opt, lock.tag(), port4, token).await?)
        } else {
            rules::apply(&lock)?;
            None
        };
        session.write_u8(3).await?;
        daemon::stage(b'R')?;
        let (mut health, network) = session.into_split();
        let limit = Arc::new(Semaphore::new(256));
        let v4 = async {
            let Some((tcp4, udp)) = four else {
                return std::future::pending::<Result<()>>().await;
            };
            if let Some(child) = helper {
                let token = bpf_token.context("missing bridge token")?;
                return bridge::serve(tcp4, udp, opt.clone(), limit.clone(), token, child).await;
            }
            tokio::select! {
                r=tcp_loop(tcp4,opt.clone(),limit.clone())=>r,
                r=sockets::udp_loop(udp,opt.clone(),limit.clone(),verify_uid)=>r,
            }
        };
        let v6 = async {
            let Some((tcp, udp)) = six else {
                return std::future::pending::<Result<()>>().await;
            };
            tokio::select! {
                r=tcp_loop(tcp,opt.clone(),limit.clone()) => r,
                r=sockets::udp_loop(udp,opt.clone(),limit.clone(),verify_uid) => r,
            }
        };
        let supervision = async {
            while matches!(watchdog.try_wait(), Ok(None)) && !rules::stopping(opt.uid) {
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        };
        tokio::select! {
            _=crate::shutdown()=>Ok(()),
            _=health.read_u8()=>Ok(()),
            r=daemon::network_events(network,&lock)=>r,
            r=v4=>r,
            r=v6=>r,
            _=supervision=>bail!("supervisor stopped"),
        }
    }
    .await;
    let cleanup = rules::cleanup(&lock);
    if cleanup.is_ok()
        && let Some(channel) = watchdog.stdin.as_mut()
    {
        let _ = std::io::Write::write_all(channel, &[1]);
    }
    drop(lock);
    drop(watchdog.stdin.take());
    let _ = watchdog.wait();
    if cleanup.is_err() {
        let _ = daemon::stage(b'F');
    }
    cleanup?;
    result
}
async fn tcp_loop(
    listener: tokio::net::TcpListener,
    opt: Arc<Options>,
    limit: Arc<Semaphore>,
) -> Result<()> {
    loop {
        let (sock, src) = listener.accept().await?;
        let Ok(dest) = sockets::tcp_destination(&sock) else {
            continue;
        };
        if dest.ip().is_loopback()
            || dest.ip().is_unspecified()
            || dest.ip().is_multicast()
            || dest.port() == 0
        {
            continue;
        }
        let Ok(permit) = crate::client::flow_slot(&limit, &GUARD_DNS, dest.port()) else {
            continue;
        };
        let opt = opt.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let _ = forward_tcp(sock, opt, src, dest).await;
        });
    }
}
async fn forward_tcp(
    mut sock: TcpStream,
    opt: Arc<Options>,
    src: SocketAddr,
    dest: SocketAddr,
) -> Result<()> {
    sock.set_nodelay(true)?;
    let mut local = opt.connect().await?;
    let uid = sockets::lookup_owner(src, dest, false)
        .await?
        .map(|owner| owner.uid);
    ensure!(
        opt.accepts(uid, dest.port()),
        "unexpected TCP application identity"
    );
    local.write_u8(2).await?;
    wire::send(
        &mut local,
        &Origin {
            dest,
            uid,
            udp: false,
        },
    )
    .await?;
    io::copy_bidirectional_with_sizes(&mut sock, &mut local, 131072, 131072).await?;
    Ok(())
}
pub async fn serve(path: &str, state: State) -> Result<()> {
    let listener = Local::bind(path).await?;
    let mut workers = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            incoming = listener.0.accept() => {
                let (local,_) = incoming?;
                if local.peer_cred()?.uid()!=0 {continue}
                let app=state.borrow().clone();
                // One long-lived health channel in addition to the data streams.
                if workers.len()>app.cfg.max_connections + crate::client::DNS_RESERVE {continue}
                workers.spawn(handle(local,app,state.clone()));
            },
            Some(result) = workers.join_next() => {
                if !matches!(result,Ok(Ok(()))) {tracing::debug!("guard channel closed");}
            }
        }
    }
}

async fn handle(mut local: UnixStream, app: Arc<crate::client::App>, state: State) -> Result<()> {
    match timeout(SETUP, local.read_u8()).await?? {
        kind @ (1 | 5) => {
            local
                .write_u8(if app.router.requires_uid() { 2 } else { 1 })
                .await?;
            let mut tun = if kind == 5 {
                ensure!(!app.router.requires_uid(), "TUN lacks UID metadata");
                let fd = timeout(
                    SETUP * 2,
                    local.async_io(tokio::io::Interest::READABLE, || {
                        crate::vpn::receive(&local)
                    }),
                )
                .await??;
                let tasks = crate::vpn::start(state.clone(), fd, true)?;
                local.write_u8(1).await?;
                tasks
            } else {
                tokio::task::JoinSet::new()
            };
            ensure!(local.read_u8().await? == 3, "missing guard readiness");
            ensure!(
                !app.stats.transparent.swap(true, Relaxed),
                "duplicate guard"
            );
            let stats = app.stats.clone();
            drop(app);
            let changes = tokio::sync::Notify::new();
            let incoming = async {
                while matches!(local.read_u8().await, Ok(4)) {
                    state.borrow().invalidate_network();
                    changes.notify_one();
                }
            };
            let refresh = async {
                loop {
                    changes.notified().await;
                    let current = state.borrow().clone();
                    current.refresh_peers().await;
                }
            };
            tokio::select! { _=incoming=>{}, _=refresh=>{}, _=tun.join_next(), if !tun.is_empty()=>{} }

            stats.transparent.store(false, Relaxed);
            return Ok(());
        }
        2 => {}
        _ => bail!("guard protocol"),
    }
    let origin: Origin = timeout(SETUP, wire::get(&mut local)).await??;
    let _slot = crate::client::flow_slot(&app.limit, &crate::client::CORE_DNS, origin.dest.port())?;
    let t = Target::new(origin.dest.ip().to_string(), origin.dest.port())?;
    ensure!(
        origin.uid.is_some() || !app.router.requires_uid(),
        "unknown app identity"
    );
    app.stats.root_sessions.fetch_add(1, Relaxed);
    match (origin.udp, t.port) {
        (false, 53) => app.dns_tcp(Box::new(local)).await,
        (true, 53) => dns_datagrams(local, &app.dns, &app.stats).await,
        (false, _) => {
            let result = timeout(SETUP * 2, app.tcp(t, "tproxy", origin.uid)).await;
            if !matches!(result, Ok(Ok(_))) {
                app.stats.root_tcp_failures.fetch_add(1, Relaxed);
            }
            let (up, live) = result??;
            app.stats.root_tcp_opened.fetch_add(1, Relaxed);
            server::transfer(Box::new(local), up, &live).await
        }
        (true, _) => {
            let mut flow = crate::client::UdpFlow::open(&app, t, "tproxy", origin.uid).await?;
            let mut down = Packet::framed(Box::new(local));
            let (mut a, mut b) = (vec![0; 65535], vec![0; 65535]);
            loop {
                tokio::select! {
                    n=flow.packet.recv(&mut a) => {
                        let n=n?;
                        down.send(&a[..n]).await?;
                        flow.live.received(n);
                    },
                    n=down.recv(&mut b) => {
                        let n=n?;
                        flow.send(&state, &b[..n]).await?;
                    },
                    _=tokio::time::sleep(IDLE) => return Ok(()),
                }
            }
        }
    }
}

// One socket can carry unrelated A, AAAA and HTTPS questions. Read frames
// in a separate task so a completed answer never cancels a partial read.
async fn dns_datagrams(
    local: UnixStream,
    dns: &lyris::dns::Dns,
    stats: &crate::stats::Stats,
) -> Result<()> {
    use futures::{StreamExt, stream::FuturesUnordered};
    let mut channel = Packet::framed(Box::new(local));
    let mut scratch = Vec::new();
    let mut pending = FuturesUnordered::new();
    loop {
        tokio::select! {
            q = channel.recv_owned(&mut scratch, 4096), if pending.len() < 8 => {
                let q = q?;
                if q == [1] {
                    stats.root_dns_sent.fetch_add(1, Relaxed);
                    return Ok(());
                }
                if !(12..=4096).contains(&q.len()) { continue; }
                stats.root_dns_queries.fetch_add(1, Relaxed);
                pending.push(async move { timeout(SETUP * 2, dns.query_udp(&q)).await });
            }
            Some(result) = pending.next(), if !pending.is_empty() => {
                if let Ok(Ok(answer)) = result {
                    // Count resolver errors, but NXDOMAIN is a valid negative reply.
                    if !matches!(answer[3] & 15, 0 | 3) {
                        stats.root_dns_failures.fetch_add(1, Relaxed);
                    }
                    channel.send(&answer).await?;
                } else {
                    stats.root_dns_failures.fetch_add(1, Relaxed);
                }
            }
            _ = tokio::time::sleep(Duration::from_secs(1)), if pending.is_empty() => return Ok(()),
        }
    }
}

#[tokio::test]
async fn slow_dns_does_not_block_next_question() -> Result<()> {
    let upstream = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    let config = serde_json::json!({
        "servers":[{"tag":"local","address":format!("udp://{}",upstream.local_addr()?)}],
        "fake_ip":{}, "rules":[{"suffix":"slow.test","fake_ip":false}]
    });
    let dns = lyris::dns::Dns::new(serde_json::from_value(config)?)?;
    let (mut client, guard) = UnixStream::pair()?;
    let stats = crate::stats::Stats::new();
    let shared = stats.clone();
    let task = tokio::spawn(async move { dns_datagrams(guard, &dns, &shared).await });
    let check = async {
        let mut req = *b"\x00\x01\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x04slow\x04test\x00\x00\x01\x00\x01";
        wire::write(&mut client, &req).await?;
        let mut packet = [0; 512];
        let (n, src) = upstream.recv_from(&mut packet).await?;
        req[1] = 2;
        req[13..17].copy_from_slice(b"fast");
        wire::write(&mut client, &req).await?;
        let first = wire::read(&mut client, 4096).await?;
        assert_eq!(&first[..2], &[0, 2]);
        assert_eq!(first[7], 1);
        packet[2] |= 0x80;
        packet[3] = 2;
        upstream.send_to(&packet[..n], src).await?;
        assert_eq!(&wire::read(&mut client, 4096).await?[..2], &[0, 1]);
        Ok::<_, anyhow::Error>(())
    };
    let result = timeout(Duration::from_secs(2), check).await;
    task.abort();
    result??;
    assert_eq!(stats.root_dns_queries.load(Relaxed), 2);
    assert_eq!(stats.root_dns_failures.load(Relaxed), 1);
    Ok(())
}

#[tokio::test]
async fn udp_handoff_reopens_path_without_losing_first_packet() -> Result<()> {
    let echo = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    let app = crate::client::App::new(
        serde_json::from_str(r#"{"mode":"direct"}"#)?,
        crate::stats::Stats::new(),
    )?;
    let (_tx, state) = tokio::sync::watch::channel(app.clone());
    let (mut client, guard) = UnixStream::pair()?;
    let task = tokio::spawn(handle(guard, app.clone(), state));
    let result = timeout(Duration::from_secs(3), async {
        client.write_u8(2).await?;
        wire::send(
            &mut client,
            &Origin {
                dest: echo.local_addr()?,
                uid: Some(10001),
                udp: true,
            },
        )
        .await?;
        let mut sources = vec![];
        for n in 0..3u8 {
            if n == 2 {
                app.invalidate_network();
            }
            wire::write(&mut client, &[n]).await?;
            let mut buf = [0; 8];
            let (size, src) = echo.recv_from(&mut buf).await?;
            assert_eq!(&buf[..size], &[n]);
            sources.push(src);
            echo.send_to(&[n], src).await?;
            assert_eq!(wire::read(&mut client, 8).await?, vec![n]);
        }
        assert_eq!(sources[0], sources[1]);
        assert_ne!(sources[1], sources[2]);
        Ok::<_, anyhow::Error>(())
    })
    .await;
    task.abort();
    result?
}
