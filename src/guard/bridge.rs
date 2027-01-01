//! Standalone bpf2socks adapter. Only loopback TCP streams and UDP datagrams
//! carrying the per-session 128-bit flow metadata token reach the private guard
//! channel. There is no configurable exec path.
use super::{IDLE, Options, Origin, Packet, SETUP, daemon, health::Metrics, rules, wire};
use crate::tunnel::Queued;
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashMap,
    fs,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::{Semaphore, mpsc},
    time::timeout,
};

const PROXY_V2_SIG: [u8; 12] = *b"\r\n\r\n\0\r\nQUIT\n";
const FLOW_META_TLV_TYPE: u8 = 0xe0;
const FLOW_META_TLV_LEN: u16 = 37;
const FLOW_META_VERSION: u8 = 1;
const FLOW_META_MAX_HEADER: usize = 92;

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub(super) fn generate_token() -> String {
    let raw: [u8; 16] = rand::random();
    let mut out = String::with_capacity(32);
    for b in raw {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub(super) fn bind_loopback_pair() -> Result<(TcpListener, UdpSocket)> {
    for _ in 0..16 {
        let tcp = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        tcp.set_nonblocking(true)?;
        let port = tcp.local_addr()?.port();
        if let Ok(udp) = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, port)) {
            let sock = socket2::SockRef::from(&udp);
            const SIZE: usize = 8 * 1024 * 1024;
            if sock.recv_buffer_size().is_ok_and(|n| n < SIZE) {
                let _ = sock.set_recv_buffer_size(SIZE);
            }
            if sock.send_buffer_size().is_ok_and(|n| n < SIZE) {
                let _ = sock.set_send_buffer_size(SIZE);
            }
            udp.set_nonblocking(true)?;
            return Ok((TcpListener::from_std(tcp)?, UdpSocket::from_std(udp)?));
        }
    }
    bail!("no free loopback TCP/UDP port pair")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FlowHeader {
    src: SocketAddr,
    dst: SocketAddr,
    udp: bool,
    uid: Option<u32>,
}

fn flow_uid_allowed(uid: Option<u32>, app_uid: u32, port: u16) -> bool {
    // Android netd/root DNS is intentionally accepted for 53/853. The app UID
    // itself is the only identity that would create a self-loop; real Android
    // application UIDs are never zero. Tests run the bridge as UID 0, so keep
    // that legacy DNS exception here as well.
    uid != Some(app_uid) || (app_uid == 0 && matches!(port, 53 | 853))
}

fn decode_flow_header(
    data: &[u8],
    expected_udp: bool,
    token: &[u8],
) -> Result<(FlowHeader, usize)> {
    ensure!(data.len() >= 16, "truncated flow header");
    ensure!(
        data[..12] == PROXY_V2_SIG && data[12] == 0x21 && data[14] == 0,
        "invalid PROXY v2 header"
    );
    let (v6, udp) = match data[13] {
        0x11 => (false, false),
        0x12 => (false, true),
        0x21 => (true, false),
        0x22 => (true, true),
        _ => bail!("unsupported PROXY v2 family/protocol"),
    };
    ensure!(udp == expected_udp, "unexpected PROXY v2 protocol");
    let width = if v6 { 16usize } else { 4usize };
    let addr_len = width * 2 + 4;
    let payload_len = addr_len + 40;
    ensure!(
        data[15] as usize == payload_len,
        "unexpected PROXY v2 length"
    );
    let total = 16 + payload_len;
    ensure!(data.len() >= total, "incomplete PROXY v2 header");

    let tlv = 16 + addr_len;
    ensure!(
        data[tlv] == FLOW_META_TLV_TYPE
            && u16::from_be_bytes([data[tlv + 1], data[tlv + 2]]) == FLOW_META_TLV_LEN
            && data[tlv + 3] == FLOW_META_VERSION,
        "invalid flow metadata TLV"
    );
    ensure!(
        ct_eq(&data[tlv + 4..tlv + 36], token),
        "invalid flow metadata token"
    );

    let (src_ip, dst_ip, sp_off) = if v6 {
        let s = Ipv6Addr::from(<[u8; 16]>::try_from(&data[16..32])?);
        let d = Ipv6Addr::from(<[u8; 16]>::try_from(&data[32..48])?);
        (
            IpAddr::V6(s).to_canonical(),
            IpAddr::V6(d).to_canonical(),
            48,
        )
    } else {
        let s = Ipv4Addr::from(<[u8; 4]>::try_from(&data[16..20])?);
        let d = Ipv4Addr::from(<[u8; 4]>::try_from(&data[20..24])?);
        (IpAddr::V4(s), IpAddr::V4(d), 24)
    };
    let sport = u16::from_be_bytes([data[sp_off], data[sp_off + 1]]);
    let dport = u16::from_be_bytes([data[sp_off + 2], data[sp_off + 3]]);
    let uid = u32::from_be_bytes(data[tlv + 36..tlv + 40].try_into()?);
    Ok((
        FlowHeader {
            src: SocketAddr::new(src_ip, sport),
            dst: SocketAddr::new(dst_ip, dport),
            udp,
            uid: (uid != u32::MAX).then_some(uid),
        },
        total,
    ))
}

fn encode_udp_reply_header(
    out: &mut [u8],
    remote_peer: SocketAddr,
    client_addr: SocketAddr,
    token: &[u8],
) -> Result<usize> {
    ensure!(token.len() == 32, "invalid token length");
    match (
        remote_peer.ip().to_canonical(),
        client_addr.ip().to_canonical(),
    ) {
        (IpAddr::V4(s), IpAddr::V4(d)) => {
            let (sb, db) = (s.octets(), d.octets());
            let total = 16 + 12 + 40;
            ensure!(out.len() >= total, "reply buffer too small");
            out[..12].copy_from_slice(&PROXY_V2_SIG);
            out[12] = 0x21;
            out[13] = 0x12;
            out[14] = 0;
            out[15] = (12 + 40) as u8;
            out[16..20].copy_from_slice(&sb);
            out[20..24].copy_from_slice(&db);
            out[24..26].copy_from_slice(&remote_peer.port().to_be_bytes());
            out[26..28].copy_from_slice(&client_addr.port().to_be_bytes());
            out[28] = FLOW_META_TLV_TYPE;
            out[29..31].copy_from_slice(&FLOW_META_TLV_LEN.to_be_bytes());
            out[31] = FLOW_META_VERSION;
            out[32..64].copy_from_slice(token);
            out[64..68].fill(0);
            Ok(total)
        }
        (IpAddr::V6(s), IpAddr::V6(d)) => {
            let (sb, db) = (s.octets(), d.octets());
            let total = 16 + 36 + 40;
            ensure!(out.len() >= total, "reply buffer too small");
            out[..12].copy_from_slice(&PROXY_V2_SIG);
            out[12] = 0x21;
            out[13] = 0x22;
            out[14] = 0;
            out[15] = (36 + 40) as u8;
            out[16..32].copy_from_slice(&sb);
            out[32..48].copy_from_slice(&db);
            out[48..50].copy_from_slice(&remote_peer.port().to_be_bytes());
            out[50..52].copy_from_slice(&client_addr.port().to_be_bytes());
            out[52] = FLOW_META_TLV_TYPE;
            out[53..55].copy_from_slice(&FLOW_META_TLV_LEN.to_be_bytes());
            out[55] = FLOW_META_VERSION;
            out[56..88].copy_from_slice(token);
            out[88..92].fill(0);
            Ok(total)
        }
        _ => bail!("mismatched address families"),
    }
}

struct Files {
    config: PathBuf,
    pid: PathBuf,
    pins: PathBuf,
}
impl Files {
    fn new(uid: u32, tag: u32) -> Self {
        let root = rules::root();
        Self {
            config: root.join(format!("bridge-{uid}-{tag}.json")),
            pid: root.join(format!("bridge-{uid}-{tag}.pid")),
            pins: PathBuf::from(format!("/sys/fs/bpf/lyris_{uid}_{tag}")),
        }
    }
    fn command(&self, mode: &str, gid: Option<u32>, dns_enhancement: bool) -> Result<Command> {
        ensure!(cfg!(target_os = "android"), "Android bridge only");
        let exe = std::env::current_exe()?;
        ensure!(
            exe.starts_with("/data/app") && exe.ends_with("liblyris.so"),
            "APK installation required"
        );
        let helper = exe.with_file_name("libbpf2socks.so");
        for path in [&helper, helper.parent().context("install directory")?] {
            let md = fs::symlink_metadata(path)?;
            ensure!(
                matches!(md.uid(), 0 | 1000) && md.mode() & 0o022 == 0 && !md.is_symlink(),
                "untrusted install"
            );
        }
        let mut cmd = Command::new(helper);
        cmd.env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .args([mode, "--config"])
            .arg(&self.config);
        add_dns_enhancement(&mut cmd, dns_enhancement);
        if mode != "--probe" {
            cmd.arg("--pid").arg(&self.pid);
        }
        // bpf2socks uses getegid() as self_bypass_gid. Running the helper with
        // euid=0 and egid=app_uid keeps full root/BPF privileges while ensuring:
        // 1) Lyris's own client (gid=app_uid) bypasses ALL hooks including UDP:53, and
        // 2) Android netd (uid=0, gid=0) is NOT matched by self_bypass_gid, so
        //    system DNS queries on UDP:53 are intercepted and routed via Lyris.
        if let Some(g) = gid {
            use std::os::unix::process::CommandExt;
            // SAFETY: setgroups and setresgid are async-signal-safe in pre_exec.
            unsafe {
                cmd.pre_exec(move || {
                    if libc::setgroups(0, std::ptr::null()) < 0 || libc::setresgid(g, g, g) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        Ok(cmd)
    }
}
fn add_dns_enhancement(cmd: &mut Command, enabled: bool) {
    if enabled {
        cmd.arg("--dns-enhancement");
    }
}
pub(super) fn pins(uid: u32, tag: u32) -> PathBuf {
    Files::new(uid, tag).pins
}

pub(super) fn cleanup(uid: u32, tag: u32) -> Result<()> {
    let files = Files::new(uid, tag);
    let armed = files.pid.with_extension("armed");
    if armed.exists() {
        ensure!(
            files.command("--stop", None, false)?.status()?.success(),
            "bridge cleanup failed"
        );
        fs::remove_file(armed)?;
    }
    if files.config.exists() {
        fs::remove_file(&files.config)?;
    }
    if files.pins.exists() {
        fs::remove_dir(files.pins)?
    }
    for path in [files.pid.with_extension("pid.lock"), files.pid] {
        if path.exists() {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn config(
    uid: u32,
    lan: bool,
    ipv6: bool,
    port: u16,
    bridge: u16,
    token: &str,
    files: &Files,
) -> serde_json::Value {
    let mut bypass_v4 = vec![
        "0.0.0.0/8",
        "127.0.0.0/8",
        "169.254.0.0/16",
        "224.0.0.0/4",
        "240.0.0.0/4",
        "255.255.255.255/32",
    ];
    let mut bypass_v6 = vec!["::/128", "::1/128", "fe80::/10", "ff00::/8"];
    if lan {
        bypass_v4.extend([
            "10.0.0.0/8",
            "100.64.0.0/10",
            "172.16.0.0/12",
            "192.168.0.0/16",
        ]);
        bypass_v6.push("fc00::/7");
    }
    serde_json::json!({
        "version": 1,
        "socksHost": "127.0.0.1",
        "socksPort": port,
        "flowMetadataToken": token,
        // App traffic is rewritten into tokenIpv4Prefix (127.128.0.0/9).
        // Binding only 127.0.0.1 would reject every token-addressed socket.
        "bridgeListenAddress": "0.0.0.0",
        "bridgePort": bridge,
        "tokenIpv4Prefix": "127.128.0.0/9",
        "tokenIpv6Prefix": "fd7a:7374:6572:6973::/64",
        "pinnedObjectDir": files.pins,
        "cgroupPath": "/sys/fs/cgroup",
        "enableIpv6": ipv6,
        // DNS hijack requires the helper's IPv6 listeners too. On an IPv4-only
        // kernel, ordinary DNS still follows the same UID proxy policy.
        "enableDnsHijack": ipv6,
        "maxTcpSessions": 4096,
        "maxUdpSessions": 4096,
        "maxUdpBindings": 8192,
        "maxUdpPendingBytes": 33554432,
        "bypassPrivateCidrsV4": bypass_v4,
        "bypassPrivateCidrsV6": bypass_v6,
        "hotspotInterfaces": [
            "ap+", "softap+", "swlan+", "wlan+", "rndis+", "usb+", "ncm+", "bnep+",
            "bt-pan+", "eth+"
        ],
        "policy": {"mode": 2, "bypassUids": [uid]}
    })
}

struct BridgePortReservation {
    port: u16,
    ipv6: bool,
    _tcp4: std::net::TcpListener,
    _udp4: std::net::UdpSocket,
    _tcp6: Option<socket2::Socket>,
    _udp6: Option<socket2::Socket>,
}

fn pick_bridge_port(socks_port: u16, ipv6: bool) -> Result<BridgePortReservation> {
    use socket2::{Domain, Socket, Type};
    for _ in 0..16 {
        let tcp4 = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        let port = tcp4.local_addr()?.port();
        if port == socks_port {
            continue;
        }
        let Ok(_udp4) = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)) else {
            continue;
        };
        let (tcp6, udp6) = if ipv6 {
            let Ok(tcp6) = Socket::new(Domain::IPV6, Type::STREAM, None) else {
                continue;
            };
            if tcp6.set_only_v6(true).is_err()
                || tcp6
                    .bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)).into())
                    .is_err()
            {
                continue;
            }
            let Ok(udp6) = Socket::new(Domain::IPV6, Type::DGRAM, None) else {
                continue;
            };
            if udp6.set_only_v6(true).is_err()
                || udp6
                    .bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)).into())
                    .is_err()
            {
                continue;
            }
            (Some(tcp6), Some(udp6))
        } else {
            (None, None)
        };
        return Ok(BridgePortReservation {
            port,
            ipv6,
            _tcp4: tcp4,
            _udp4,
            _tcp6: tcp6,
            _udp6: udp6,
        });
    }
    bail!("no free bridge port")
}

fn ipv6_option_unavailable(error: &std::io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::EAFNOSUPPORT | libc::EPROTONOSUPPORT | libc::EADDRNOTAVAIL)
    )
}

pub(super) fn ipv6_listeners_supported() -> Result<bool> {
    use socket2::{Domain, Socket, Type};
    for ty in [Type::STREAM, Type::DGRAM] {
        let socket = match Socket::new(Domain::IPV6, ty, None) {
            Ok(socket) => socket,
            Err(error) if ipv6_option_unavailable(&error) => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        if let Err(error) = socket.set_only_v6(true) {
            if ipv6_option_unavailable(&error) {
                return Ok(false);
            }
            return Err(error.into());
        }
        if ty == Type::DGRAM {
            use std::os::fd::AsRawFd;
            let fd = socket.as_raw_fd();
            for option in [libc::IPV6_TRANSPARENT, libc::IPV6_RECVPKTINFO] {
                let enabled: libc::c_int = 1;
                // SAFETY: the option buffer is a live, correctly sized integer
                // and the socket remains owned for this probe.
                let result = unsafe {
                    libc::setsockopt(
                        fd,
                        libc::IPPROTO_IPV6,
                        option,
                        (&enabled as *const libc::c_int).cast(),
                        std::mem::size_of_val(&enabled) as libc::socklen_t,
                    )
                };
                if result < 0 {
                    let error = std::io::Error::last_os_error();
                    daemon::stage(b'6')?;
                    return Err(error).context("bpf2socks IPv6 UDP listener option unavailable");
                }
            }
        }
        if let Err(error) = socket.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)).into()) {
            if ipv6_option_unavailable(&error) {
                return Ok(false);
            }
            return Err(error.into());
        }
    }
    Ok(true)
}

pub(super) async fn start(
    opt: &Options,
    tag: u32,
    port: u16,
    token: &str,
    ipv6: bool,
) -> Result<tokio::process::Child> {
    daemon::stage(b'B')?;
    let files = Files::new(opt.uid, tag);
    // Reserve one port for both families and protocols while config files are
    // staged and the helper performs its BPF probe. The previous code dropped
    // these sockets before a multi-second --probe, allowing another local
    // service to steal the candidate and make Root startup fail nondeterministically.
    let bridge = pick_bridge_port(port, ipv6)?;
    let probe = files.command("--probe", Some(opt.uid), bridge.ipv6)?;
    fs::DirBuilder::new().mode(0o700).create(&files.pins)?;
    crate::identity::private(
        &files.config,
        &config(
            opt.uid,
            opt.lan,
            bridge.ipv6,
            port,
            bridge.port,
            token,
            &files,
        ),
    )?;
    ensure!(
        timeout(
            Duration::from_secs(6),
            tokio::process::Command::from(probe)
                .kill_on_drop(true)
                .status()
        )
        .await??
        .success(),
        "unsupported BPF"
    );
    daemon::stage(b'D')?;
    // Probe is read-only. Only a launch attempt requires a matching --stop.
    crate::identity::private(&files.pid.with_extension("armed"), &tag)?;
    let mut start =
        tokio::process::Command::from(files.command("--start", Some(opt.uid), bridge.ipv6)?);
    // bpf2socks owns bind/listen and does not accept inherited descriptors;
    // prepare the command while reserved, then release immediately before exec.
    drop(bridge);
    let mut child = start.spawn()?;
    let pid = child.id().context("no bridge pid")?.to_string();
    timeout(Duration::from_secs(5), async {
        loop {
            ensure!(child.try_wait()?.is_none(), "bridge exited");
            if fs::read_to_string(&files.pid).is_ok_and(|s| s.trim() == pid) {
                return Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await??;
    Ok(child)
}

async fn channel(
    opt: &Options,
    dest: SocketAddr,
    udp: bool,
    uid: Option<u32>,
) -> Result<tokio::net::UnixStream> {
    let dest = SocketAddr::new(dest.ip().to_canonical(), dest.port());
    ensure!(
        dest.port() != 0
            && !dest.ip().is_multicast()
            && !dest.ip().is_unspecified()
            && (!dest.ip().is_loopback() || dest.port() == 53),
        "invalid target"
    );
    let mut s = opt.connect().await?;
    s.write_u8(2).await?;
    wire::send(&mut s, &Origin { dest, uid, udp }).await?;
    Ok(s)
}

async fn open_bridge_upstream(opt: &Options, dest: SocketAddr, uid: Option<u32>) -> Result<Packet> {
    let stream: crate::wire::Stream =
        Box::new(timeout(SETUP, channel(opt, dest, true, uid)).await??);
    Ok(if dest.port() == 53 {
        Packet::framed_dns(stream)
    } else {
        Packet::framed(stream)
    })
}

async fn read_tcp_header(tcp: &mut TcpStream, token: &[u8]) -> Result<FlowHeader> {
    let mut head = [0u8; 16];
    tcp.read_exact(&mut head).await?;
    ensure!(
        head[..12] == PROXY_V2_SIG && head[12] == 0x21 && head[14] == 0,
        "invalid TCP flow header"
    );
    let rem = head[15] as usize;
    ensure!(rem == 52 || rem == 76, "invalid TCP flow header length");
    let mut full = [0u8; FLOW_META_MAX_HEADER];
    full[..16].copy_from_slice(&head);
    tcp.read_exact(&mut full[16..16 + rem]).await?;
    let (hdr, _) = decode_flow_header(&full[..16 + rem], false, token)?;
    Ok(hdr)
}

async fn tcp_session(
    mut tcp: TcpStream,
    opt: Arc<Options>,
    token: Arc<[u8; 32]>,
    metrics: Arc<Metrics>,
) -> Result<()> {
    ensure!(
        tcp.peer_addr()?.ip().is_loopback(),
        "non-loopback bridge TCP"
    );
    crate::tunnel::tune_tcp_stream(&tcp)?;
    let hdr = timeout(SETUP, read_tcp_header(&mut tcp, &token[..])).await??;
    // Only the core's own UID must never be proxied (loop prevention). Root
    // (uid 0) and unknown owners were forwarded by 0.3.21 as well; Android no
    // longer has UID-based routing, so rejecting them would only break system
    // traffic that bpf2socks legitimately hands to the core.
    if !flow_uid_allowed(hdr.uid, opt.uid, hdr.dst.port()) {
        metrics.looped();
        bail!("bridge UID policy rejected flow");
    }
    let mut remote = timeout(SETUP, channel(&opt, hdr.dst, false, hdr.uid)).await??;
    tokio::io::copy_bidirectional_with_sizes(&mut tcp, &mut remote, 131072, 131072).await?;
    Ok(())
}

type UdpKey = (SocketAddr, SocketAddr, SocketAddr, Option<u32>);

fn below_udp_limit(count: usize, dns: bool) -> bool {
    // DNS queries arrive from short-lived client sockets; give them a
    // dedicated headroom so a busy UDP table can never starve name lookup.
    const FLOWS: usize = 4096;
    const DNS: usize = 1024;
    count < FLOWS || (dns && count < FLOWS + DNS)
}

fn start_queue(
    first: Option<Queued>,
    metrics: &Metrics,
) -> Option<(mpsc::Sender<Queued>, mpsc::Receiver<Queued>)> {
    let Some(first) = first else {
        metrics.dropped();
        return None;
    };
    let (tx, rx) = mpsc::channel(128);
    tx.try_send(first).expect("fresh bridge queue");
    Some((tx, rx))
}

// A closed channel is the only case that needs another worker. Reserve the
// channel and byte budget before copying. Never block other flows on a full one.
fn deliver(tx: &mpsc::Sender<Queued>, payload: &[u8], dns: bool, metrics: &Metrics) -> bool {
    match tx.try_reserve() {
        Ok(slot) => {
            if let Some(packet) = Queued::bridge(payload, dns) {
                slot.send(packet);
            } else {
                metrics.dropped();
            }
        }
        Err(mpsc::error::TrySendError::Closed(_)) => return false,
        Err(mpsc::error::TrySendError::Full(_)) => metrics.dropped(),
    }
    true
}

async fn udp_loop(
    udp: Arc<UdpSocket>,
    opt: Arc<Options>,
    limit: Arc<Semaphore>,
    token: Arc<[u8; 32]>,
    metrics: Arc<Metrics>,
) -> Result<()> {
    let mut tasks = tokio::task::JoinSet::new();
    let mut senders: HashMap<UdpKey, mpsc::Sender<Queued>> = HashMap::new();
    let mut buf = vec![0u8; 65535];
    loop {
        tokio::select! {
            Some(done) = tasks.join_next() => {
                if let Ok(key) = done
                    && senders.get(&key).is_some_and(mpsc::Sender::is_closed)
                {
                    senders.remove(&key);
                }
            }
            msg = udp.recv_from(&mut buf) => {
                let (n, from) = msg?;
                if !from.ip().is_loopback() {
                    continue;
                }
                let Ok((hdr, hdr_len)) = decode_flow_header(&buf[..n], true, &token[..]) else {
                    continue;
                };
                if !flow_uid_allowed(hdr.uid, opt.uid, hdr.dst.port()) {
                    metrics.looped();
                    continue;
                }
                let payload = &buf[hdr_len..n];
                let dns = hdr.dst.port() == 53;
                // DNS transactions are matched by the rewritten DNS id in
                // bpf2socks. Keying by client port would create a fresh flow,
                // guard channel and task for every query source port and fill
                // the UDP table within a minute of browsing.
                let key = if dns {
                    (from, SocketAddr::new(hdr.src.ip(), 0), hdr.dst, hdr.uid)
                } else {
                    (from, hdr.src, hdr.dst, hdr.uid)
                };
                if let Some(tx) = senders.get(&key) {
                    if deliver(tx, payload, dns, &metrics) { continue; }
                    senders.remove(&key);
                }
                if !below_udp_limit(senders.len(), dns) {
                    metrics.refused();
                    continue;
                }
                let Ok(permit) = crate::client::flow_slot(&limit, &super::GUARD_DNS, hdr.dst.port()) else {
                    metrics.refused();
                    continue;
                };
                let Some((tx, mut rx)) = start_queue(Queued::bridge(payload, dns), &metrics) else {
                    continue;
                };
                senders.insert(key, tx);
                let (udp, opt, token) = (udp.clone(), opt.clone(), token.clone());
                let metrics = metrics.clone();
                tasks.spawn(async move {
                    let _permit = permit;
                    let run = async {
                        let mut upstream = open_bridge_upstream(&opt, hdr.dst, hdr.uid).await?;
                        let mut reply_buf = vec![0u8; FLOW_META_MAX_HEADER + 65535];
                        let prefix_len = encode_udp_reply_header(
                            &mut reply_buf,
                            hdr.dst,
                            hdr.src,
                            &token[..],
                        )?;
                        let mut last_active = tokio::time::Instant::now();
                        let mut sweep = tokio::time::interval(Duration::from_secs(10));
                        sweep.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                        let mut reopen_streak = 0u8;
                        loop {
                            tokio::select! {
                                Some(bytes) = rx.recv() => {
                                    last_active = tokio::time::Instant::now();
                                    if let Err(err) = upstream.send(&bytes).await {
                                        if !dns { return Err(err); }
                                        ensure!(reopen_streak < 3, "too many DNS upstream reopens");
                                        reopen_streak += 1;
                                        upstream = open_bridge_upstream(&opt, hdr.dst, hdr.uid).await?;
                                        upstream.send(&bytes).await?;
                                    }
                                },
                                n = upstream.recv(&mut reply_buf[prefix_len..]) => {
                                    let n = match n {
                                        Ok(n) => n,
                                        Err(err) if !dns => return Err(err),
                                        Err(_) => {
                                            ensure!(reopen_streak < 3, "too many DNS upstream reopens");
                                            reopen_streak += 1;
                                            upstream = open_bridge_upstream(&opt, hdr.dst, hdr.uid).await?;
                                            continue;
                                        }
                                    };
                                    reopen_streak = 0;
                                    let sent = udp.send_to(&reply_buf[..prefix_len + n], from).await?;
                                    if dns && sent == prefix_len + n {
                                        // Kernel accepted the reply for the local C relay.
                                        metrics.sent_dns();
                                    }
                                    last_active = tokio::time::Instant::now();
                                }
                                _ = sweep.tick() => {
                                    let idle = if dns { Duration::from_secs(10) } else { IDLE };
                                    if last_active.elapsed() >= idle { break }
                                },
                            }
                        }
                        Ok::<_, anyhow::Error>(())
                    };
                    if let Err(err) = run.await {
                        tracing::debug!(%err, "bridge UDP flow closed");
                    }
                    key
                });
            }
        }
    }
}

pub(super) async fn serve(
    listener: TcpListener,
    udp: UdpSocket,
    opt: Arc<Options>,
    limit: Arc<Semaphore>,
    token: String,
    mut child: tokio::process::Child,
    metrics: Arc<Metrics>,
) -> Result<()> {
    let token_bytes: [u8; 32] = token
        .as_bytes()
        .try_into()
        .map_err(|_| anyhow::anyhow!("invalid flow metadata token length"))?;
    let token = Arc::new(token_bytes);
    let udp_task = udp_loop(
        Arc::new(udp),
        opt.clone(),
        limit.clone(),
        token.clone(),
        metrics.clone(),
    );
    let tcp_task = async {
        let mut tasks = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                Some(done) = tasks.join_next() => {
                    if let Ok(Err(err)) = done {
                        tracing::debug!(%err, "bridge TCP session closed");
                    }
                }
                result = listener.accept() => {
                    let (sock, _) = result?;
                    let Ok(permit) = limit.clone().try_acquire_owned() else { metrics.refused(); continue };
                    let (opt, token, metrics) = (opt.clone(), token.clone(), metrics.clone());
                    tasks.spawn(async move {
                        let _permit = permit;
                        tcp_session(sock, opt, token, metrics).await
                    });
                }
            }
        }
    };
    tokio::select! {
        _ = child.wait() => bail!("bridge exited"),
        r = udp_task => r,
        r = tcp_task => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::UnixListener;

    #[test]
    fn udp_pressure_preserves_fifo_and_reopens_only_closed_queues() {
        let metrics = Metrics::default();
        assert!(start_queue(None, &metrics).is_none());
        assert!(below_udp_limit(4095, false));
        assert!(!below_udp_limit(4096, false));
        assert!(below_udp_limit(4096, true));
        assert!(!below_udp_limit(4096 + 1024, true));
        let (tx, mut rx) = start_queue(Queued::bridge(&[0], false), &metrics).unwrap();
        for i in 1..=128 {
            assert!(deliver(&tx, &[i], false, &metrics));
        }
        for i in 0..128 {
            assert_eq!(&*rx.try_recv().unwrap(), &[i]);
        }
        assert!(rx.try_recv().is_err());
        drop(rx);
        assert!(!deliver(&tx, &[129], false, &metrics));
        let (_, mut replacement) = start_queue(Queued::bridge(&[129], false), &metrics).unwrap();
        assert_eq!(&*replacement.try_recv().unwrap(), &[129]);
        assert_eq!(metrics.drops(), 2);
    }

    fn encode_test_header(
        src: SocketAddr,
        dst: SocketAddr,
        udp: bool,
        uid: u32,
        token: &[u8],
    ) -> Vec<u8> {
        let mut buf = vec![0u8; FLOW_META_MAX_HEADER];
        let n = encode_udp_reply_header(&mut buf, src, dst, token).unwrap();
        if !udp {
            buf[13] = if src.is_ipv6() { 0x21 } else { 0x11 };
        }
        buf[n - 4..n].copy_from_slice(&uid.to_be_bytes());
        buf.truncate(n);
        buf
    }

    #[tokio::test]
    async fn flow_metadata_tcp_and_udp_bridge() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lyris-bridge-test-{}", rand::random::<u64>()));
        fs::create_dir_all(&dir)?;
        let sock_path = dir.join("guard.sock");
        let ipc = UnixListener::bind(&sock_path)?;
        let uid = unsafe { libc::geteuid() };
        let token = generate_token();
        let token_arr: Arc<[u8; 32]> = Arc::new(token.as_bytes().try_into()?);

        let opt = Arc::new(Options {
            path: sock_path.clone(),
            uid,
            lan: true,
        });

        let (tcp_listener, udp_listener) = bind_loopback_pair()?;
        let port = tcp_listener.local_addr()?.port();
        let limit = Arc::new(Semaphore::new(32));

        let ipc_task = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut s, _) = ipc.accept().await?;
                assert_eq!(s.read_u8().await?, 2);
                let origin: Origin = wire::get(&mut s).await?;
                if origin.udp {
                    assert_eq!(origin.dest, "8.8.8.8:53".parse::<SocketAddr>()?);
                    for i in 0..32u8 {
                        let q = wire::read(&mut s, 65507).await?;
                        assert_eq!(q, vec![i; 1100]);
                        wire::write(&mut s, &q).await?;
                    }
                } else {
                    assert_eq!(origin.dest, "198.51.100.7:443".parse::<SocketAddr>()?);
                    let mut buf = vec![0u8; 2 * 1024 * 1024];
                    s.read_exact(&mut buf).await?;
                    ensure!(buf.iter().all(|b| *b == 0x5a), "TCP payload corruption");
                    s.write_all(&buf).await?;
                }
            }
            Ok::<_, anyhow::Error>(())
        });

        let metrics = Arc::new(Metrics::default());
        let udp_srv = tokio::spawn(udp_loop(
            Arc::new(udp_listener),
            opt.clone(),
            limit.clone(),
            token_arr.clone(),
            metrics.clone(),
        ));

        // 1) Invalid token must be rejected on TCP.
        let bad_token = "0".repeat(32);
        let bad_stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await?;
        let (srv_bad, _) = tcp_listener.accept().await?;
        let bad_task = tokio::spawn(tcp_session(
            srv_bad,
            opt.clone(),
            token_arr.clone(),
            Arc::new(Metrics::default()),
        ));
        let mut bad_stream = bad_stream;
        bad_stream
            .write_all(&encode_test_header(
                "127.0.0.1:40000".parse()?,
                "198.51.100.7:443".parse()?,
                false,
                10200,
                bad_token.as_bytes(),
            ))
            .await?;
        assert!(bad_task.await?.is_err());

        // 2) Valid flowMetadataToken TCP forwarding.
        let mut client_tcp = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await?;
        let (srv_tcp, _) = tcp_listener.accept().await?;
        let tcp_task = tokio::spawn(tcp_session(
            srv_tcp,
            opt.clone(),
            token_arr.clone(),
            Arc::new(Metrics::default()),
        ));
        let req = encode_test_header(
            "127.0.0.1:40001".parse()?,
            "198.51.100.7:443".parse()?,
            false,
            10200,
            token.as_bytes(),
        );
        client_tcp.write_all(&req).await?;
        let body = vec![0x5a; 2 * 1024 * 1024];
        client_tcp.write_all(&body).await?;
        let mut resp = vec![0u8; body.len()];
        timeout(Duration::from_secs(5), client_tcp.read_exact(&mut resp)).await??;
        assert_eq!(resp, body);
        drop(client_tcp);
        tcp_task.await??;

        // 3) Valid flowMetadataToken UDP (DNS) forwarding & PROXY v2 reply header.
        let udp_cli = UdpSocket::bind("127.0.0.1:0").await?;
        let client_src: SocketAddr = "127.0.0.1:51234".parse()?;
        let dns_dst: SocketAddr = "8.8.8.8:53".parse()?;
        let mut reply = [0u8; 2048];
        for i in 0..32u8 {
            let mut pkt = encode_test_header(client_src, dns_dst, true, 0, token.as_bytes());
            pkt.extend_from_slice(&vec![i; 1100]);
            udp_cli.send_to(&pkt, (Ipv4Addr::LOCALHOST, port)).await?;
            let n = timeout(Duration::from_secs(3), udp_cli.recv(&mut reply)).await??;
            let (rhdr, rlen) = decode_flow_header(&reply[..n], true, token.as_bytes())?;
            assert_eq!(rhdr.src, dns_dst);
            assert_eq!(rhdr.dst, client_src);
            assert_eq!(&reply[rlen..n], vec![i; 1100]);
        }

        assert_eq!(metrics.dns_sent(), 32);
        udp_srv.abort();
        ipc_task.await??;
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn bpf_listener_must_accept_token_addresses() {
        let files = Files::new(10101, 1);
        let config = config(
            10101,
            true,
            true,
            8088,
            12345,
            "00112233445566778899aabbccddeeff",
            &files,
        );
        assert_eq!(config["tokenIpv4Prefix"], "127.128.0.0/9");
        // Binding 127.0.0.1 alone would silently drop every token-addressed
        // TCP/UDP connection because 127.128/9 is not 127.0.0.1.
        assert_eq!(config["bridgeListenAddress"], "0.0.0.0");
        assert_eq!(config["socksHost"], "127.0.0.1");
    }

    #[test]
    fn reserved_bridge_port_stays_owned_across_probe_staging() -> Result<()> {
        let reservation = pick_bridge_port(0, true)?;
        let port = reservation.port;
        assert!(std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, reservation.port)).is_err());
        assert!(std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, reservation.port)).is_err());
        let tcp6 = socket2::Socket::new(socket2::Domain::IPV6, socket2::Type::STREAM, None)?;
        tcp6.set_only_v6(true)?;
        assert!(
            tcp6.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, reservation.port)).into())
                .is_err()
        );
        let udp6 = socket2::Socket::new(socket2::Domain::IPV6, socket2::Type::DGRAM, None)?;
        udp6.set_only_v6(true)?;
        assert!(
            udp6.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, reservation.port)).into())
                .is_err()
        );
        drop(reservation);
        let tcp4 = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))?;
        let udp4 = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port))?;
        drop((tcp4, udp4));
        Ok(())
    }

    #[test]
    fn ipv4_only_bridge_does_not_require_ipv6_sockets() -> Result<()> {
        let files = Files::new(10101, 2);
        let config = config(
            10101,
            false,
            false,
            8088,
            12345,
            "00112233445566778899aabbccddeeff",
            &files,
        );
        assert_eq!(config["enableIpv6"], false);
        assert_eq!(config["enableDnsHijack"], false);
        let reservation = pick_bridge_port(0, false)?;
        assert!(!reservation.ipv6);
        assert!(reservation._tcp6.is_none() && reservation._udp6.is_none());
        assert!(std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, reservation.port)).is_err());
        Ok(())
    }

    #[test]
    fn bridge_config_requires_dns_enhancement_for_ipv6_dns_hijack() {
        let files = Files::new(10101, 3);
        let token = "00112233445566778899aabbccddeeff";
        let v6 = config(10101, true, true, 8088, 12345, token, &files);
        assert_eq!(v6["enableDnsHijack"], true);
        let v4 = config(10101, true, false, 8088, 12345, token, &files);
        assert_eq!(v4["enableDnsHijack"], false);
        let mut args = Command::new("bpf2socks");
        add_dns_enhancement(&mut args, true);
        assert!(args.get_args().any(|arg| arg == "--dns-enhancement"));
        let mut no_args = Command::new("bpf2socks");
        add_dns_enhancement(&mut no_args, false);
        assert_eq!(no_args.get_args().count(), 0);
    }

    #[test]
    fn root_dns_is_not_rejected_by_loop_prevention() {
        assert!(flow_uid_allowed(Some(0), 0, 53));
        assert!(flow_uid_allowed(Some(0), 0, 853));
        assert!(!flow_uid_allowed(Some(0), 0, 443));
        assert!(!flow_uid_allowed(Some(10101), 10101, 443));
        assert!(flow_uid_allowed(Some(10102), 10101, 443));
    }

    #[test]
    fn ipv4_fallback_requires_missing_ipv6_family() {
        for errno in [
            libc::EAFNOSUPPORT,
            libc::EPROTONOSUPPORT,
            libc::EADDRNOTAVAIL,
        ] {
            assert!(ipv6_option_unavailable(&std::io::Error::from_raw_os_error(
                errno
            )));
        }
        for errno in [
            libc::ENOPROTOOPT,
            libc::EINVAL,
            libc::EPERM,
            libc::EACCES,
            libc::ECONNREFUSED,
        ] {
            assert!(!ipv6_option_unavailable(
                &std::io::Error::from_raw_os_error(errno)
            ));
        }
    }
}
