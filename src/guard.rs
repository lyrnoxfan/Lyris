//! Root owns only the bpf2socks bridge, policy routes and recovery.
//! Routing, credentials, TLS and parsing of remote data stay in the unprivileged app.
mod bridge;
mod daemon;
mod health;
mod hotspot;
mod rules;
use crate::{
    client::{Local, State},
    server,
    tunnel::{IDLE, Packet, SETUP},
    wire::{self, Target},
};
use anyhow::{Result, bail, ensure};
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
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    sync::Semaphore,
    time::timeout,
};

static GUARD_DNS: std::sync::LazyLock<Arc<Semaphore>> =
    std::sync::LazyLock::new(|| Arc::new(Semaphore::new(crate::client::DNS_RESERVE)));

#[derive(clap::Args)]
pub struct Options {
    pub path: PathBuf,
    pub uid: u32,
    /// Let LAN and private destinations bypass the bridge.
    #[arg(long)]
    pub lan: bool,
}
#[derive(Serialize, Deserialize)]
struct Origin {
    dest: SocketAddr,
    uid: Option<u32>,
    udp: bool,
}
impl Options {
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
    let session = opt.connect().await?;
    run_connected(opt, session, false).await
}
async fn run_connected(opt: Options, mut session: UnixStream, managed: bool) -> Result<()> {
    let opt = Arc::new(opt);
    // Only the daemon starts a matching core from the same executable.
    // Standalone guards retain the original handshake for older peers.
    session
        .write_u8(if managed { health::EXTENDED } else { 1 })
        .await?;
    let response = timeout(SETUP, session.read_u8()).await??;
    ensure!((1..=2).contains(&response), "guard handshake failed");
    daemon::stage(b'S')?;
    let token = bridge::generate_token();
    let ipv6 = bridge::ipv6_listeners_supported()?;
    let (tcp4, udp) = bridge::bind_loopback_pair()?;
    let port4 = tcp4.local_addr()?.port();
    daemon::stage(b'P')?;
    let lock = rules::prepare(&opt, port4, ipv6)?;
    let mut watchdog = Command::new(std::env::current_exe()?)
        .args(["watch", &opt.uid.to_string(), &lock.tag().to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let result = async {
        daemon::stage(b'A')?;
        rules::apply_bpf(&lock)?;
        let child = bridge::start(&opt, lock.tag(), port4, &token, ipv6).await?;
        let hotspot = Arc::new(hotspot::Hotspot::new(bridge::pins(opt.uid, lock.tag())));
        session.write_u8(3).await?;
        daemon::stage(b'R')?;
        let (mut health, network) = session.into_split();
        let limit = Arc::new(Semaphore::new(8192));
        let metrics = Arc::new(health::Metrics::default());
        let changed = tokio::sync::Notify::new();
        let bridge = async {
            bridge::serve(
                tcp4,
                udp,
                opt.clone(),
                limit.clone(),
                token,
                child,
                metrics.clone(),
            )
            .await
        };
        let supervision = async {
            while matches!(watchdog.try_wait(), Ok(None)) && !rules::stopping(opt.uid) {
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        };
        let sharing = {
            let hotspot = hotspot.clone();
            async move {
                loop {
                    let current = hotspot.clone();
                    let _ = tokio::task::spawn_blocking(move || current.reconcile()).await;
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        };
        let inner = async {
            tokio::select! {
                _=crate::shutdown()=>Ok(()),
                _=health.read_u8()=>Ok(()),
                r=daemon::network_events(&changed,&lock)=>r,
                r=health::publish(network,&changed,&metrics,ipv6), if managed=>r,
                r=bridge=>r,
                _=sharing=>Ok(()),
                _=supervision=>bail!("supervisor stopped"),
            }
        }
        .await;
        let closing = hotspot.clone();
        let _ = tokio::task::spawn_blocking(move || closing.cleanup()).await;
        inner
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
                let cap=app.cfg.max_connections.saturating_mul(4).saturating_add(64);
                if workers.len()>cap {app.stats.flow_refusals.fetch_add(1, Relaxed);continue}
                workers.spawn(handle(local,app,state.clone()));
            },
            Some(result) = workers.join_next() => {
                if !matches!(result,Ok(Ok(()))) {tracing::debug!("guard channel closed");}
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FailureKind {
    Refused,
    Timeout,
    Dns,
    Blocked,
    Other,
}

fn failure_kind(err: &anyhow::Error) -> FailureKind {
    // Codes 4..7 are specific exit dial outcomes; codes 2/3 from older
    // servers stay in the historical refusal bucket.
    if let Some(r) = err.downcast_ref::<wire::Refused>() {
        return match r.0 {
            4 => FailureKind::Dns,
            5 => FailureKind::Blocked,
            6 => FailureKind::Timeout,
            _ => FailureKind::Refused,
        };
    }
    if err.is::<crate::tunnel::ResolveFailed>() {
        return FailureKind::Dns;
    }
    if err.is::<crate::tunnel::RestrictedDestination>() {
        return FailureKind::Blocked;
    }
    if err.is::<tokio::time::error::Elapsed>()
        || err
            .downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut)
    {
        return FailureKind::Timeout;
    }
    if err
        .downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::ConnectionRefused)
    {
        return FailureKind::Refused;
    }
    FailureKind::Other
}

fn tcp_failure(stats: &crate::stats::Stats, err: &anyhow::Error) {
    stats.root_tcp_failures.fetch_add(1, Relaxed);
    let kind = failure_kind(err);
    match kind {
        FailureKind::Refused => &stats.root_tcp_refused,
        FailureKind::Timeout => &stats.root_tcp_timeout,
        FailureKind::Dns => &stats.root_tcp_dns,
        FailureKind::Blocked => &stats.root_tcp_blocked,
        FailureKind::Other => &stats.root_tcp_other,
    }
    .fetch_add(1, Relaxed);
    if kind == FailureKind::Timeout {
        if err
            .downcast_ref::<wire::Refused>()
            .is_some_and(|r| r.0 == 6)
        {
            stats.root_tcp_exit_timeout.fetch_add(1, Relaxed);
        } else {
            stats.root_tcp_local_timeout.fetch_add(1, Relaxed);
        }
    }
}

fn udp_failure(stats: &crate::stats::Stats, err: &anyhow::Error) {
    stats.root_udp_failures.fetch_add(1, Relaxed);
    let kind = failure_kind(err);
    match kind {
        FailureKind::Refused => &stats.root_udp_refused,
        FailureKind::Timeout => &stats.root_udp_timeout,
        FailureKind::Dns => &stats.root_udp_dns,
        FailureKind::Blocked => &stats.root_udp_blocked,
        FailureKind::Other => &stats.root_udp_other,
    }
    .fetch_add(1, Relaxed);
    if kind == FailureKind::Timeout {
        if err
            .downcast_ref::<wire::Refused>()
            .is_some_and(|r| r.0 == 6)
        {
            stats.root_udp_exit_timeout.fetch_add(1, Relaxed);
        } else {
            stats.root_udp_local_timeout.fetch_add(1, Relaxed);
        }
    }
}

#[tokio::test]
async fn root_tcp_classifies_nested_timeouts_and_peer_refusals() {
    let stats = crate::stats::Stats::new();
    let elapsed = timeout(Duration::ZERO, std::future::pending::<()>())
        .await
        .unwrap_err();
    tcp_failure(
        &stats,
        &anyhow::Error::new(elapsed).context("TCP setup timed out"),
    );
    tcp_failure(
        &stats,
        &std::io::Error::from(std::io::ErrorKind::TimedOut).into(),
    );
    tcp_failure(&stats, &wire::Refused(3).into());
    tcp_failure(
        &stats,
        &std::io::Error::from(std::io::ErrorKind::ConnectionReset).into(),
    );
    tcp_failure(
        &stats,
        &std::io::Error::from(std::io::ErrorKind::ConnectionRefused).into(),
    );
    tcp_failure(&stats, &wire::Refused(7).into());
    tcp_failure(
        &stats,
        &anyhow::Error::from(crate::tunnel::ResolveFailed).context("dial"),
    );
    tcp_failure(&stats, &wire::Refused(4).into());
    tcp_failure(&stats, &wire::Refused(5).into());
    tcp_failure(&stats, &wire::Refused(6).into());
    tcp_failure(
        &stats,
        &std::io::Error::from(std::io::ErrorKind::TimedOut).into(),
    );
    udp_failure(&stats, &wire::Refused(6).into());
    udp_failure(
        &stats,
        &std::io::Error::from(std::io::ErrorKind::TimedOut).into(),
    );
    udp_failure(&stats, &crate::tunnel::ResolveFailed.into());
    udp_failure(&stats, &crate::tunnel::RestrictedDestination.into());
    udp_failure(
        &stats,
        &std::io::Error::from(std::io::ErrorKind::ConnectionReset).into(),
    );
    assert_eq!(stats.root_tcp_failures.load(Relaxed), 11);
    assert_eq!(stats.root_tcp_timeout.load(Relaxed), 4);
    assert_eq!(stats.root_tcp_refused.load(Relaxed), 3);
    assert_eq!(stats.root_tcp_dns.load(Relaxed), 2);
    assert_eq!(stats.root_tcp_blocked.load(Relaxed), 1);
    assert_eq!(stats.root_tcp_exit_timeout.load(Relaxed), 1);
    assert_eq!(stats.root_tcp_local_timeout.load(Relaxed), 3);
    assert_eq!(stats.root_tcp_other.load(Relaxed), 1);
    udp_failure(&stats, &wire::Refused(7).into());
    udp_failure(&stats, &wire::Refused(6).into());
    udp_failure(&stats, &wire::Refused(4).into());
    assert_eq!(stats.root_udp_failures.load(Relaxed), 8);
    assert_eq!(stats.root_udp_refused.load(Relaxed), 1);
    assert_eq!(stats.root_udp_timeout.load(Relaxed), 3);
    assert_eq!(stats.root_udp_exit_timeout.load(Relaxed), 2);
    assert_eq!(stats.root_udp_local_timeout.load(Relaxed), 1);
    assert_eq!(stats.root_udp_dns.load(Relaxed), 2);
    assert_eq!(stats.root_udp_blocked.load(Relaxed), 1);
    assert_eq!(stats.root_udp_other.load(Relaxed), 1);
}

async fn handle(mut local: UnixStream, app: Arc<crate::client::App>, state: State) -> Result<()> {
    match timeout(SETUP, local.read_u8()).await?? {
        kind @ (1 | health::EXTENDED) => {
            local
                .write_u8(if app.router.requires_uid() { 2 } else { 1 })
                .await?;
            ensure!(local.read_u8().await? == 3, "missing guard readiness");
            ensure!(
                !app.stats.transparent.swap(true, Relaxed),
                "duplicate guard"
            );
            let stats = app.stats.clone();
            drop(app);
            let changes = tokio::sync::Notify::new();
            let incoming = async {
                // Guard totals restart on reconnect. Keep the public counter
                // on the same core lifetime as root_dns_queries.
                let mut reported = 0;
                while let Ok(event) = local.read_u8().await {
                    match event {
                        4 => {
                            state.borrow().invalidate_network();
                            changes.notify_one();
                        }
                        health::REPORT | health::REPORT_DNS if kind == health::EXTENDED => {
                            let Ok(Ok(report)) =
                                timeout(SETUP, health::read_report(&mut local, event)).await
                            else {
                                break;
                            };
                            if let Some(sent) = report.dns_sent
                                && sent > reported
                            {
                                stats.root_dns_sent.fetch_add(sent - reported, Relaxed);
                                reported = sent;
                            }
                            *stats.bridge.lock().unwrap() = Some(report);
                        }
                        _ => break,
                    }
                }
            };
            let refresh = async {
                loop {
                    changes.notified().await;
                    let current = state.borrow().clone();
                    current.refresh_peers().await;
                }
            };
            tokio::select! { _=incoming=>{}, _=refresh=>{} }
            *stats.bridge.lock().unwrap() = None;
            stats.transparent.store(false, Relaxed);
            return Ok(());
        }
        2 => {}
        _ => bail!("guard protocol"),
    }
    let origin: Origin = timeout(SETUP, wire::get(&mut local)).await??;
    let _slot = app.admit(origin.dest.port())?;
    let t = Target::new(origin.dest.ip().to_string(), origin.dest.port())?;
    if origin.uid.is_none() && app.router.requires_uid() {
        app.stats.root_uid_rejected.fetch_add(1, Relaxed);
        bail!("unknown app identity");
    }
    app.stats.root_sessions.fetch_add(1, Relaxed);
    match (origin.udp, t.port) {
        (false, 53) => app.dns_tcp(Box::new(local)).await,
        (true, 53) => dns_datagrams(local, &app.dns, &app.stats).await,
        (false, _) => {
            let (up, live) = timeout(SETUP * 2, app.tcp(t, "tproxy", origin.uid))
                .await
                .unwrap_or_else(|err| Err(err.into()))
                .inspect_err(|err| tcp_failure(&app.stats, err))?;
            app.stats.root_tcp_opened.fetch_add(1, Relaxed);
            server::transfer(Box::new(local), up, &live).await
        }
        (true, _) => {
            let mut flow = match crate::client::UdpFlow::open(&app, t, "tproxy", origin.uid).await {
                Ok(flow) => {
                    app.stats.root_udp_opened.fetch_add(1, Relaxed);
                    flow
                }
                Err(err) => {
                    udp_failure(&app.stats, &err);
                    return Err(err);
                }
            };
            let mut down = Packet::framed(Box::new(local));
            let (mut a, mut b) = (vec![0; 65535], vec![0; 65535]);
            let mut last_active = tokio::time::Instant::now();
            let mut sweep = tokio::time::interval(Duration::from_secs(10));
            sweep.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    n=flow.packet.recv(&mut a) => {
                        let n=n?;
                        down.send(&a[..n]).await?;
                        flow.live.received(n);
                        last_active=tokio::time::Instant::now();
                    },
                    n=down.recv(&mut b) => {
                        let n=n?;
                        flow.send(&state, &b[..n]).await?;
                        last_active=tokio::time::Instant::now();
                    },
                    _=sweep.tick()=>if last_active.elapsed()>=IDLE{return Ok(())},
                }
            }
        }
    }
}

fn dns_servfail(query: &[u8]) -> Vec<u8> {
    use hickory_proto::op::{Message, MessageType, OpCode, ResponseCode};
    if let Ok(req) = Message::from_vec(query) {
        let mut resp = Message::new(req.metadata.id, MessageType::Response, OpCode::Query);
        resp.metadata.recursion_available = true;
        resp.metadata.response_code = ResponseCode::ServFail;
        resp.queries = req.queries;
        if let Ok(data) = resp.to_vec() {
            return data;
        }
    }
    vec![0, 0, 0x81, 0x82, 0, 0, 0, 0, 0, 0, 0, 0]
}

// One socket can carry unrelated A, AAAA and HTTPS questions. Read frames
// in a separate task so a completed answer never cancels a partial read.
async fn dns_datagrams(
    local: UnixStream,
    dns: &lyris::dns::Dns,
    stats: &crate::stats::Stats,
) -> Result<()> {
    use futures::{StreamExt, stream::FuturesUnordered};
    let mut channel = Packet::framed_dns(Box::new(local));
    let mut scratch = Vec::new();
    let mut pending = FuturesUnordered::new();
    loop {
        tokio::select! {
            q = channel.recv_owned(&mut scratch, 4096), if pending.len() < 8 => {
                let q = q?;
                if !(12..=4096).contains(&q.len()) { continue; }
                stats.root_dns_queries.fetch_add(1, Relaxed);
                // bpf2socks reuses its DNS UDP channel across idle periods.
                // Answer SERVFAIL on timeout instead of dropping silently.
                pending.push(async move {
                    // Match the tunnel DNS budget and the other DNS entry points:
                    // the configured upstream timeout can be 15s, so a 10s cap
                    // here aborted queries that could still succeed.
                    Ok::<Vec<u8>, anyhow::Error>(match timeout(SETUP * 2, dns.query_udp(&q)).await {
                        Ok(Ok(answer)) => answer,
                        _ => dns_servfail(&q),
                    })
                });
            }
            Some(result) = pending.next(), if !pending.is_empty() => {
                if let Ok(answer) = result {
                    if !matches!(answer[3] & 15, 0 | 3) {
                        stats.root_dns_failures.fetch_add(1, Relaxed);
                    }
                    channel.send(&answer).await?;
                }
            }
            _ = tokio::time::sleep(IDLE), if pending.is_empty() => return Ok(()),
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
        // Short client datagrams are neither delivery receipts nor EOF.
        wire::write(&mut client, &[1]).await?;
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
#[ignore = "waits 10.5s to cover the old ten-second Root DNS cap"]
async fn root_dns_waits_for_configured_timeout_past_ten_seconds() -> Result<()> {
    let upstream = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    let config = serde_json::json!({
        "servers":[{"tag":"local","address":format!("udp://{}",upstream.local_addr()?)}],
        "timeout_ms": 15000,
    });
    let dns = lyris::dns::Dns::new(serde_json::from_value(config)?)?;
    let (mut client, guard) = UnixStream::pair()?;
    let stats = crate::stats::Stats::new();
    let task = tokio::spawn(async move { dns_datagrams(guard, &dns, &stats).await });
    let req =
        b"\x00\x01\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x04slow\x04test\x00\x00\x01\x00\x01";
    let check = async {
        wire::write(&mut client, req).await?;
        let mut packet = [0u8; 512];
        let (n, src) = timeout(Duration::from_secs(2), upstream.recv_from(&mut packet)).await??;
        tokio::time::sleep(Duration::from_millis(10_500)).await;
        packet[2] |= 0x80;
        packet[3] = 0;
        upstream.send_to(&packet[..n], src).await?;
        let answer = timeout(Duration::from_secs(3), wire::read(&mut client, 4096)).await??;
        assert_eq!(&answer[..2], &[0, 1]);
        assert_eq!(
            answer[3] & 15,
            0,
            "slow valid answer must not become SERVFAIL"
        );
        Ok::<(), anyhow::Error>(())
    };
    let result = timeout(Duration::from_secs(15), check).await;
    task.abort();
    result??;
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

#[tokio::test]
async fn dns_channel_survives_over_one_second_idle_and_answers_servfail_on_timeout() -> Result<()> {
    let upstream = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    let config = serde_json::json!({
        "servers":[{"tag":"local","address":format!("udp://{}",upstream.local_addr()?)}],
        "timeout_ms": 400,
    });
    let dns = lyris::dns::Dns::new(serde_json::from_value(config)?)?;
    let (mut client, guard) = UnixStream::pair()?;
    let stats = crate::stats::Stats::new();
    let task = tokio::spawn({
        let stats = stats.clone();
        async move { dns_datagrams(guard, &dns, &stats).await }
    });
    let req =
        b"\x00\x01\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x04slow\x04test\x00\x00\x01\x00\x01";
    let check = async {
        wire::write(&mut client, req).await?;
        let mut packet = [0u8; 512];
        let (n, src) = timeout(Duration::from_secs(2), upstream.recv_from(&mut packet)).await??;
        packet[2] |= 0x80;
        packet[3] = 0;
        upstream.send_to(&packet[..n], src).await?;
        let first = wire::read(&mut client, 4096).await?;
        assert_eq!(first[3] & 15, 0);
        tokio::time::sleep(Duration::from_millis(1200)).await;
        wire::write(&mut client, req).await?;
        let second = timeout(Duration::from_secs(3), wire::read(&mut client, 4096)).await??;
        assert_eq!(&second[..2], &[0, 1]);
        assert_eq!(
            second[3] & 15,
            2,
            "expected SERVFAIL for timed-out upstream"
        );
        Ok::<(), anyhow::Error>(())
    };
    let result = timeout(Duration::from_secs(6), check).await;
    task.abort();
    result??;
    Ok(())
}
