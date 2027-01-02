//! Authenticated transports and per-connection DATAGRAM demultiplexing.
use crate::{
    config::Node,
    identity,
    stats::Stats,
    wire::{self, Request, Stream, Target},
};
use anyhow::{Context, Result, bail, ensure};
use bytes::Bytes;
use lyris::fec::{Decoder, Encoder, Settings};
use quinn::{Connection, Endpoint};
use rustls::pki_types::ServerName;
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex as StdMutex, atomic::Ordering::Relaxed},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    sync::{Mutex, mpsc},
    time::timeout,
};
pub const SETUP: Duration = Duration::from_secs(10);
pub const IDLE: Duration = Duration::from_secs(120);

// The receive queue of one UDP socket serves every stream. Ask for headroom
// on both ends, without changing global limits or requiring elevated privileges.
fn socket(addr: SocketAddr) -> std::io::Result<std::net::UdpSocket> {
    let sock = std::net::UdpSocket::bind(addr)?;
    sock.set_nonblocking(true)?;
    let fd = socket2::SockRef::from(&sock);
    const GOAL: usize = 8 * 1024 * 1024;
    if fd.recv_buffer_size().is_ok_and(|n| n < GOAL) {
        let _ = fd.set_recv_buffer_size(GOAL);
    }
    if fd.send_buffer_size().is_ok_and(|n| n < GOAL) {
        let _ = fd.set_send_buffer_size(GOAL);
    }
    Ok(sock)
}
pub fn endpoint(
    addr: SocketAddr,
    config: Option<quinn::ServerConfig>,
) -> std::io::Result<Endpoint> {
    Endpoint::new(
        Default::default(),
        config,
        socket(addr)?,
        Arc::new(quinn::TokioRuntime),
    )
}

type NodeAnswer = (std::time::Instant, Vec<std::net::IpAddr>);
type DnsCache = HashMap<String, Arc<tokio::sync::OnceCell<NodeAnswer>>>;

fn direct_dns_cache() -> &'static StdMutex<DnsCache> {
    static CACHE: std::sync::OnceLock<StdMutex<DnsCache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

pub(crate) fn clear_endpoint_cache() {
    direct_dns_cache().lock().unwrap().clear();
}

// Concurrent TCP flows share one lookup. Clearing the map on handoff
// detaches in-flight cells, so a late reply never repopulates the new cache.
async fn cached_node(
    host: &str,
    lookup: impl Future<Output = Option<(Vec<std::net::IpAddr>, u32)>>,
) -> Option<Vec<std::net::IpAddr>> {
    let cell = {
        let mut cache = direct_dns_cache().lock().unwrap();
        let entry = cache.entry(host.to_owned()).or_default();
        if entry
            .get()
            .is_some_and(|(until, _)| *until <= std::time::Instant::now())
        {
            *entry = Arc::default();
        }
        entry.clone()
    };
    let (until, ips) = cell
        .get_or_init(|| async {
            let (ips, ttl) = lookup.await.unwrap_or_default();
            (
                std::time::Instant::now() + Duration::from_secs(u64::from(ttl)),
                ips,
            )
        })
        .await;
    if *until <= std::time::Instant::now() {
        let mut cache = direct_dns_cache().lock().unwrap();
        if cache
            .get(host)
            .is_some_and(|entry| Arc::ptr_eq(entry, &cell))
        {
            cache.remove(host);
        }
    }
    (!ips.is_empty()).then(|| ips.clone())
}

/// Resolves a proxy node address without deadlocking on Android netd when
/// transparent DNS interception (bpf2socks) is active.
pub(crate) async fn resolve_endpoint(addr: &str) -> Result<Vec<SocketAddr>> {
    if let Ok(sa) = addr.parse::<SocketAddr>() {
        return Ok(vec![sa]);
    }
    let target = Target::parse(addr)?;
    let host_lower = target.host.trim_end_matches('.').to_ascii_lowercase();
    let is_local = host_lower == "localhost"
        || host_lower.ends_with(".localhost")
        || host_lower.ends_with(".local")
        || host_lower.ends_with(".invalid")
        || host_lower.ends_with(".example")
        || host_lower.ends_with(".test");
    if !is_local {
        let lookup = async {
            // Run direct bootstrap queries from our own process (bypassed by bpf2socks
            // self_bypass_gid and VPN disallowed-application).
            let resolvers: [SocketAddr; 4] = [
                "223.5.5.5:53".parse().expect("static IP"),
                "119.29.29.29:53".parse().expect("static IP"),
                "1.1.1.1:53".parse().expect("static IP"),
                "[2606:4700:4700::1111]:53".parse().expect("static IP"),
            ];
            let mut set = tokio::task::JoinSet::new();
            for server in resolvers {
                let h = host_lower.clone();
                set.spawn(async move {
                    if server.is_ipv6() {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                    lyris::dns::bootstrap_node(server, &h).await.ok()
                });
            }
            while let Some(res) = set.join_next().await {
                if let Ok(Some(answer)) = res {
                    return Some(answer);
                }
            }
            None
        };
        if let Some(ips) = cached_node(&host_lower, lookup).await {
            return real_endpoints(ips, target.port);
        }
    }
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host(addr)
        .await?
        .take(4)
        .filter(|a| !lyris::dns::synthetic(a.ip()))
        .collect();
    ensure!(!addrs.is_empty(), "no address");
    Ok(addrs)
}

/// Never dial a node through this process's own synthetic pool. Root mode
/// intercepts those destinations and rejects them as a self-loop, so a
/// poisoned answer would black-hole every flow instead of failing loudly.
fn real_endpoints(ips: Vec<std::net::IpAddr>, port: u16) -> Result<Vec<SocketAddr>> {
    let addrs: Vec<SocketAddr> = ips
        .into_iter()
        .filter(|ip| !lyris::dns::synthetic(*ip))
        .map(|ip| SocketAddr::new(ip, port))
        .collect();
    ensure!(
        !addrs.is_empty(),
        "node address resolved to a synthetic lease"
    );
    Ok(addrs)
}

// Only socket setup may race. Never duplicate an application write, UDP
// payload or authentication, and check every batch before dialing any of it.
// Per-flow failure causes that an exit can report back without breaking the
// shared transport session.
#[derive(Debug)]
pub struct ResolveFailed;
impl std::fmt::Display for ResolveFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DNS resolution failed")
    }
}
impl std::error::Error for ResolveFailed {}

#[derive(Debug)]
pub struct RestrictedDestination;
impl std::fmt::Display for RestrictedDestination {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("restricted destination")
    }
}
impl std::error::Error for RestrictedDestination {}

pub(crate) async fn dial_target<T, F: Future<Output = Result<T>>>(
    dns: &lyris::dns::Dns,
    target: &Target,
    allowed: impl Fn(std::net::IpAddr) -> bool,
    open: impl Fn(Vec<SocketAddr>) -> F,
) -> Result<T> {
    let (ips, pending) = match target.host.parse() {
        Ok(ip) => (vec![ip], None),
        Err(_) => dns
            .resolve_for_dial(&target.host)
            .await
            .map_err(|err| err.context(ResolveFailed))?,
    };
    dial_families(ips, pending, target.port, allowed, open).await
}

async fn dial_families<T, F: Future<Output = Result<T>>>(
    ips: Vec<std::net::IpAddr>,
    pending: Option<lyris::dns::PendingFamily<'_>>,
    port: u16,
    allowed: impl Fn(std::net::IpAddr) -> bool,
    open: impl Fn(Vec<SocketAddr>) -> F,
) -> Result<T> {
    let addresses = |ips: Vec<_>, limit| -> Result<Vec<_>> {
        if ips.is_empty() {
            return Err(ResolveFailed.into());
        }
        if !ips.iter().copied().all(&allowed) {
            return Err(RestrictedDestination.into());
        }
        Ok(ips
            .into_iter()
            .take(limit)
            .map(|ip| SocketAddr::new(ip, port))
            .collect())
    };
    let Some(mut pending) = pending else {
        return open(addresses(ips, 8)?).await;
    };
    let mut first = addresses(ips, 8)?;
    let spare = (first.len() == 8).then(|| first.pop().unwrap());
    let remaining = 8 - first.len();
    let primary = open(first);
    tokio::pin!(primary);
    let late_addresses = |late: Result<Vec<_>>| match late {
        Ok(ips) => addresses(ips, remaining).map(Some),
        Err(_) => Ok(spare.map(|addr| vec![addr])),
    };
    tokio::select! {
        biased;
        result = &mut primary => match result {
            Ok(socket) => Ok(socket),
            Err(err) => match late_addresses(pending.await)? {
                Some(addrs) => open(addrs).await,
                None => Err(err),
            },
        },
        late = &mut pending => {
            let Some(addrs) = late_addresses(late)? else { return primary.await };
            let fallback = open(addrs);
            tokio::pin!(fallback);
            tokio::select! {
                result = &mut primary => match result { Ok(socket) => Ok(socket), Err(_) => fallback.await },
                result = &mut fallback => match result { Ok(socket) => Ok(socket), Err(_) => primary.await },
            }
        }
    }
}

// Race only TCP handshakes, never authentication or application bytes.
// The caller has already applied address policy and owns the overall timeout.
// Stay ahead of OPEN_BUDGET (9s) and SETUP (10s) so exit/caller futures are not
// cancelled mid-connect while a stalled target retransmits SYN packets.
pub const DIAL_BUDGET: Duration = Duration::from_secs(8);

pub(crate) async fn connect_tcp(addrs: &[SocketAddr]) -> Result<TcpStream> {
    let stream = bounded_connect(connect_tcp_inner(addrs), DIAL_BUDGET).await?;
    tune_tcp_stream(&stream)?;
    Ok(stream)
}

async fn connect_tcp_inner(addrs: &[SocketAddr]) -> Result<TcpStream> {
    let stream = if let [only] = addrs {
        TcpStream::connect(*only).await?
    } else {
        staggered(addrs, TcpStream::connect).await?
    };
    Ok(stream)
}

async fn bounded_connect<F, T>(fut: F, budget: Duration) -> Result<T>
where
    F: Future<Output = Result<T>>,
{
    tokio::time::timeout(budget, fut)
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "TCP connect timed out"))?
}

async fn staggered<T, F: Future<Output = std::io::Result<T>>>(
    addrs: &[SocketAddr],
    dial: impl Fn(SocketAddr) -> F,
) -> Result<T> {
    use futures::{StreamExt, stream::FuturesUnordered};
    let mut candidates = addrs.iter().copied().take(8);
    let mut pending = FuturesUnordered::new();
    pending.push(dial(candidates.next().context("no TCP destination")?));
    loop {
        let next = tokio::select! {
            biased;
            result = pending.next() => match result.context("no TCP attempt")? {
                Ok(stream) => return Ok(stream),
                Err(err) => match candidates.next() {
                    Some(addr) => addr,
                    None if pending.is_empty() => return Err(err.into()),
                    None => continue,
                }
            },
            _ = tokio::time::sleep(Duration::from_millis(250)), if candidates.len() > 0 => {
                candidates.next().expect("remaining address")
            }
        };
        pending.push(dial(next));
    }
}

// Overlap only handshakes. The winning connection alone receives HELLO
// and the application request. Protocol and authentication errors are fatal.
pub(crate) async fn race_quic<T, F: Future<Output = Result<Option<T>>>>(
    addrs: Vec<SocketAddr>,
    dial: impl Fn(SocketAddr) -> F,
) -> Result<Option<T>> {
    use futures::{StreamExt, stream::FuturesUnordered};
    let mut pending = FuturesUnordered::new();
    let mut candidates = addrs.into_iter().take(4);
    if let Some(first) = candidates.next() {
        pending.push(dial(first));
    }
    while !pending.is_empty() {
        tokio::select! {
            biased;
            result = pending.next() => {
                if let Some(winner) = result.expect("pending handshake")? {
                    return Ok(Some(winner));
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(250)), if candidates.len() > 0 => {}
        }
        if let Some(addr) = candidates.next() {
            pending.push(dial(addr));
        }
    }
    Ok(None)
}

pub fn check_protocol(c: &Connection) -> Result<()> {
    let handshake = c
        .handshake_data()
        .context("missing QUIC handshake")?
        .downcast::<quinn::crypto::rustls::HandshakeData>()
        .map_err(|_| anyhow::anyhow!("unsupported TLS provider"))?;
    ensure!(
        handshake.protocol.as_deref() == Some(identity::ALPN),
        "ALPN"
    );
    Ok(())
}

// Cap the aggregate payload retained in UDP queues, including simultaneous
// associations. Datagrams don't wait for permits. TCP-framed input backpressures.
static QUEUE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(32 * 1024 * 1024);
// Root's UDP bridge may need to accept a DNS question while an unrelated
// datagram burst holds the shared payload budget. Never wait in recv_from.
static BRIDGE_DNS_QUEUE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(256 * 1024);
pub struct Queued {
    bytes: Bytes,
    _permit: tokio::sync::SemaphorePermit<'static>,
}
impl std::ops::Deref for Queued {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.bytes
    }
}
impl Queued {
    pub fn bridge(payload: &[u8], dns: bool) -> Option<Self> {
        Self::with_budget(payload, dns, &QUEUE, &BRIDGE_DNS_QUEUE)
    }

    fn with_budget(
        payload: &[u8],
        dns: bool,
        shared: &'static tokio::sync::Semaphore,
        reserve: &'static tokio::sync::Semaphore,
    ) -> Option<Self> {
        let n = payload.len().max(64) as u32;
        let permit = match shared.try_acquire_many(n) {
            Ok(permit) => permit,
            Err(_) if dns => reserve.try_acquire_many(n).ok()?,
            Err(_) => return None,
        };
        Some(Self {
            bytes: Bytes::copy_from_slice(payload),
            _permit: permit,
        })
    }

    pub fn packet(bytes: Bytes, dns: bool) -> Option<Self> {
        Self::packet_with_budget(bytes, dns, &QUEUE, &BRIDGE_DNS_QUEUE)
    }

    fn packet_with_budget(
        bytes: Bytes,
        dns: bool,
        shared: &'static tokio::sync::Semaphore,
        reserve: &'static tokio::sync::Semaphore,
    ) -> Option<Self> {
        let permit = Self::packet_budget(&bytes, dns, shared, reserve)?;
        Some(Self {
            bytes,
            _permit: permit,
        })
    }

    fn packet_budget(
        bytes: &[u8],
        dns: bool,
        shared: &'static tokio::sync::Semaphore,
        reserve: &'static tokio::sync::Semaphore,
    ) -> Option<tokio::sync::SemaphorePermit<'static>> {
        let n = bytes.len().max(64) as u32;
        match shared.try_acquire_many(n) {
            Ok(permit) => Some(permit),
            Err(_) if dns => reserve.try_acquire_many(n).ok(),
            Err(_) => None,
        }
    }

    pub fn offer(tx: &mpsc::Sender<Self>, bytes: Bytes) -> bool {
        Self::offer_dns(tx, bytes, false)
    }

    pub fn offer_dns(tx: &mpsc::Sender<Self>, bytes: Bytes, dns: bool) -> bool {
        let Some(item) = Self::packet(bytes, dns) else {
            return false;
        };
        tx.try_send(item).is_ok()
    }
}
pub(crate) fn tune_udp_socket(socket: &UdpSocket) {
    let fd = socket2::SockRef::from(socket);
    const GOAL: usize = 4 * 1024 * 1024;
    if fd.recv_buffer_size().is_ok_and(|n| n < GOAL) {
        let _ = fd.set_recv_buffer_size(GOAL);
    }
    if fd.send_buffer_size().is_ok_and(|n| n < GOAL) {
        let _ = fd.set_send_buffer_size(GOAL);
    }
}

pub(crate) fn tune_tcp_stream(stream: &TcpStream) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    let sock = socket2::SockRef::from(stream);
    sock.set_keepalive(true)?;
    let keepalive = socket2::TcpKeepalive::new()
        .with_time(Duration::from_secs(15))
        .with_interval(Duration::from_secs(5));
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let keepalive = keepalive.with_retries(3);
    sock.set_tcp_keepalive(&keepalive)?;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::os::fd::AsRawFd;
        let ms: libc::c_int = 30_000;
        // SAFETY: setsockopt copies one live integer from this stack frame.
        unsafe {
            libc::setsockopt(
                stream.as_raw_fd(),
                libc::IPPROTO_TCP,
                libc::TCP_USER_TIMEOUT,
                (&ms as *const libc::c_int).cast(),
                size_of::<libc::c_int>() as libc::socklen_t,
            );
        }
    }
    Ok(())
}
// Enlarge outer HTTP/2 TCP socket buffers so one high-RTT connection is not
// limited by the kernel's modest autotuned window. Best effort only.
pub(crate) fn tune_tcp_buffers(stream: &TcpStream) {
    const GOAL: usize = 4 * 1024 * 1024;
    let sock = socket2::SockRef::from(stream);
    if sock.recv_buffer_size().is_ok_and(|n| n < GOAL) {
        let _ = sock.set_recv_buffer_size(GOAL);
    }
    if sock.send_buffer_size().is_ok_and(|n| n < GOAL) {
        let _ = sock.set_send_buffer_size(GOAL);
    }
}
struct DatagramWriter {
    encoder: Encoder,
    scratch: Vec<u8>,
}

pub struct Mux {
    stats: Arc<Stats>,
    pub conn: Connection,
    channels: StdMutex<HashMap<u64, mpsc::Sender<Queued>>>,
    tx: Mutex<DatagramWriter>,
    _endpoint: Option<Endpoint>,
}
impl Drop for Mux {
    fn drop(&mut self) {
        self.conn.close(0u32.into(), b"drain");
    }
}
impl Mux {
    pub fn new(
        conn: Connection,
        settings: Settings,
        stats: Arc<Stats>,
        ep: Option<Endpoint>,
    ) -> Arc<Self> {
        let m = Arc::new(Self {
            conn: conn.clone(),
            stats: stats.clone(),
            channels: Default::default(),
            tx: Mutex::new(DatagramWriter {
                encoder: Encoder::new(settings),
                scratch: Vec::new(),
            }),
            _endpoint: ep,
        });
        let weak = Arc::downgrade(&m);
        tokio::spawn(async move {
            // A stream-only connection never needs a DATAGRAM decoder.
            let mut decoder = None;
            let mut interval = 1u64;
            let sample = tokio::time::sleep(Duration::from_secs(interval));
            tokio::pin!(sample);
            let mut last = conn.stats().path;
            loop {
                tokio::select! {
                    p = conn.read_datagram() => {
                        let Ok(packet) = p else { break };
                        let decoder = decoder.get_or_insert_with(Decoder::new);
                        let before = decoder.recovered();
                        let Ok(payloads) = decoder.decode(&packet) else { continue };
                        stats.recovered.fetch_add(decoder.recovered()-before, Relaxed);
                        let Some(m) = weak.upgrade() else { break };
                        let map = m.channels.lock().unwrap();
                        for data in payloads {
                            if data.len()<8 { continue }
                            let id=u64::from_be_bytes(data[..8].try_into().unwrap());
                            if let Some(tx)=map.get(&id) && !Queued::offer(tx,data.slice(8..)) {
                                stats.queue_drops.fetch_add(1, Relaxed);
                            }
                        }
                    }
                    _ = &mut sample => {
                        let now=conn.stats().path;
                        let total=now.sent_packets.saturating_sub(last.sent_packets);
                        let lost=now.lost_packets.saturating_sub(last.lost_packets);
                        stats.lost_packets.fetch_add(lost,Relaxed);
                        stats.quic_sent.fetch_add(total,Relaxed);
                        stats.quic_cwnd.store(now.cwnd,Relaxed);
                        stats.quic_mtu.store(u64::from(now.current_mtu),Relaxed);
                        stats.quic_min_rtt.store(now.min_rtt.as_millis() as u64,Relaxed);
                        let ms=now.rtt.as_millis() as u64;
                        stats.rtt_ms.store(ms,Relaxed);
                        if total>0 {
                            let Some(m)=weak.upgrade() else {break};
                            let congested=now.rtt>now.min_rtt.saturating_mul(2)
                                && now.congestion_events>last.congestion_events;
                            m.tx.lock().await.encoder.feedback((lost as f64/total as f64).min(1.),ms,congested);
                        }
                        interval=if total==0 { (interval*2).min(15) } else { 1 };
                        sample.as_mut().reset(tokio::time::Instant::now()+Duration::from_secs(interval));
                        last=now;
                    }
                }
            }
            if let Some(m) = weak.upgrade() {
                m.channels.lock().unwrap().clear();
            }
        });
        m
    }
    async fn stream(&self) -> Result<Stream> {
        let (send, recv) = self.conn.open_bi().await?;
        Ok(Box::new(tokio::io::join(recv, send)))
    }
    // Register before acknowledging. The first source can arrive immediately.
    pub async fn accept(
        self: &Arc<Self>,
        id: u64,
        stream: Stream,
        reply: &wire::Reply,
    ) -> Result<Packet> {
        let mut packet = self.associate(id, stream)?;
        if let Packet::Quic(a) = &mut packet {
            wire::send(&mut a.stream, reply).await?;
        }
        Ok(packet)
    }
    pub fn associate(self: &Arc<Self>, id: u64, stream: Stream) -> Result<Packet> {
        let (tx, rx) = mpsc::channel(128);
        {
            let mut map = self.channels.lock().unwrap();
            ensure!(
                map.len() < 512 && !map.contains_key(&id),
                "invalid association"
            );
            map.insert(id, tx);
        }
        Ok(Packet::Quic(Association {
            mux: self.clone(),
            stream,
            id,
            rx,
        }))
    }
    async fn send(&self, id: u64, data: &[u8]) -> Result<()> {
        // Encode and reserve FEC budget under a short lock, then release it
        // before waiting on QUIC capacity so one flow cannot block every UDP
        // association sharing this connection.
        let encoded = {
            let mut tx = self.tx.lock().await;
            let DatagramWriter {
                encoder,
                scratch: buf,
            } = &mut *tx;
            buf.clear();
            buf.extend(id.to_be_bytes());
            buf.extend(data);
            let packets = encoder.encode_for(&self.conn, buf)?;
            let mut approved = Vec::with_capacity(packets.len());
            for packet in packets {
                if packet[0] == 2 {
                    if !encoder.admit_repair(&self.conn, packet.len()) {
                        self.stats.fec_skipped.fetch_add(1, Relaxed);
                        continue;
                    }
                    self.stats.fec_sent.fetch_add(1, Relaxed);
                }
                approved.push(packet);
            }
            approved
        };
        if encoded.is_empty() {
            self.stats.send_drops.fetch_add(1, Relaxed);
        }
        let deadline = tokio::time::Instant::now() + Duration::from_millis(100);
        let total = encoded.len();
        for (index, packet) in encoded.into_iter().enumerate() {
            if packet[0] == 2 {
                if self.conn.send_datagram(packet).is_err() {
                    self.stats.send_drops.fetch_add(1, Relaxed);
                }
            } else {
                match tokio::time::timeout_at(deadline, self.conn.send_datagram_wait(packet)).await
                {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => return Err(e.into()),
                    Err(_) => {
                        // One 100 ms budget bounds lock-free congestion waits
                        // for the complete message, not per fragment.
                        let remaining = total.saturating_sub(index) as u64;
                        self.stats.send_drops.fetch_add(remaining, Relaxed);
                        break;
                    }
                }
            }
        }
        Ok(())
    }
}
pub struct Association {
    mux: Arc<Mux>,
    stream: Stream,
    id: u64,
    rx: mpsc::Receiver<Queued>,
}
impl Drop for Association {
    fn drop(&mut self) {
        self.mux.channels.lock().unwrap().remove(&self.id);
    }
}
pub enum Packet {
    Quic(Association),
    Direct {
        socket: UdpSocket,
        peer: SocketAddr,
    },
    Framed {
        tx_out: mpsc::Sender<Bytes>,
        rx: mpsc::Receiver<Queued>,
        reader: tokio::task::JoinHandle<()>,
        writer: tokio::task::JoinHandle<()>,
    },
    Socks {
        socket: UdpSocket,
        prefix: Vec<u8>,
        scratch: Vec<u8>,
        control: TcpStream,
    },
}
impl Drop for Packet {
    fn drop(&mut self) {
        if let Self::Framed { reader, writer, .. } = self {
            reader.abort();
            writer.abort();
        }
    }
}
impl Packet {
    pub fn framed(s: Stream) -> Self {
        Self::framed_with_dns_reserve(s, false)
    }

    pub fn framed_dns(s: Stream) -> Self {
        Self::framed_with_dns_reserve(s, true)
    }

    fn framed_with_dns_reserve(s: Stream, dns: bool) -> Self {
        let (mut r, mut out) = tokio::io::split(s);
        let (tx, rx) = mpsc::channel(128);
        let (tx_out, mut out_rx) = mpsc::channel::<Bytes>(128);
        let reader = tokio::spawn(async move {
            while let Ok(data) = wire::read(&mut r, 65507).await {
                // Prefer the bounded fast path (shared budget, then the DNS
                // reserve). Waiting for shared budget keeps backpressure
                // without silently killing a live association.
                let bytes = Bytes::from(data);
                let queued = match Queued::packet(bytes.clone(), dns) {
                    Some(queued) => queued,
                    None => {
                        let Ok(permit) = QUEUE.acquire_many(bytes.len().max(64) as u32).await
                        else {
                            break;
                        };
                        Queued {
                            bytes,
                            _permit: permit,
                        }
                    }
                };
                if tx.send(queued).await.is_err() {
                    break;
                }
            }
        });
        // Coalesce immediately queued datagrams into one stream write and TLS
        // flush. The first packet never waits for a timer, while bursts stop
        // producing one TLS record / TCP segment per datagram.
        let writer = tokio::spawn(async move {
            let mut pending: Option<Bytes> = None;
            let mut scratch = Vec::with_capacity(131072);
            'writer: loop {
                let first = match pending.take() {
                    Some(data) => data,
                    None => match out_rx.recv().await {
                        Some(data) => data,
                        None => break,
                    },
                };
                scratch.clear();
                scratch.extend_from_slice(&(first.len() as u32).to_be_bytes());
                scratch.extend_from_slice(&first);
                let mut size = 4 + first.len();
                let mut channel_closed = false;
                while size < 131072 {
                    match out_rx.try_recv() {
                        Ok(next) => {
                            if size + 4 + next.len() > 131072 {
                                pending = Some(next);
                                break;
                            }
                            size += 4 + next.len();
                            scratch.extend_from_slice(&(next.len() as u32).to_be_bytes());
                            scratch.extend_from_slice(&next);
                        }
                        Err(mpsc::error::TryRecvError::Empty) => break,
                        Err(mpsc::error::TryRecvError::Disconnected) => {
                            channel_closed = true;
                            break;
                        }
                    }
                }
                if out.write_all(&scratch).await.is_err() || out.flush().await.is_err() {
                    break;
                }
                if channel_closed {
                    break 'writer;
                }
            }
            let _ = out.flush().await;
            let _ = out.shutdown().await;
        });
        Self::Framed {
            tx_out,
            rx,
            reader,
            writer,
        }
    }
    // The caller has already checked the complete answer against its
    // destination policy. Retry local bind/route failures only, before
    // sending anything. Never replay a datagram on a second address.
    pub async fn direct(addrs: &[SocketAddr]) -> Result<Self> {
        let peer = *addrs.first().context("no UDP destination")?;
        // An unconnected socket ignores ICMP port-unreachable errors on recv
        // instead of failing the whole UDP association mid-stream.
        let socket = UdpSocket::bind(if peer.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        })
        .await?;
        tune_udp_socket(&socket);
        Ok(Self::Direct { socket, peer })
    }
    pub async fn send(&mut self, b: &[u8]) -> Result<()> {
        ensure!(b.len() <= 65507, "UDP payload too large");
        match self {
            Self::Direct { socket, peer } => {
                socket.send_to(b, *peer).await?;
            }
            Self::Quic(a) => a.mux.send(a.id, b).await?,
            Self::Framed { tx_out, .. } => tx_out
                .send(Bytes::copy_from_slice(b))
                .await
                .map_err(|_| anyhow::anyhow!("association closed"))?,
            Self::Socks {
                socket,
                prefix,
                scratch,
                ..
            } => {
                scratch.clear();
                scratch.reserve(prefix.len() + b.len());
                scratch.extend_from_slice(prefix);
                scratch.extend_from_slice(b);
                socket.send(scratch).await?;
            }
        }
        Ok(())
    }
    async fn queued(&mut self) -> Result<Queued> {
        match self {
            Self::Quic(a) => tokio::select! {
                v = a.rx.recv() => v,
                _ = a.stream.read_u8() => bail!("association ended"),
            },
            Self::Framed { rx, .. } => rx.recv().await,
            _ => bail!("expected queued transport"),
        }
        .context("association closed")
    }
    // The TUN writer consumes an owned vector. Reuse framed payloads and
    // avoid a second copy for shared QUIC datagrams.
    pub async fn recv_owned(&mut self, scratch: &mut Vec<u8>, limit: usize) -> Result<Vec<u8>> {
        match self {
            Self::Quic(_) | Self::Framed { .. } => Ok(self.queued().await?.bytes.into()),
            _ => {
                scratch.resize(limit + 1, 0);
                let n = self.recv(scratch).await?;
                Ok(scratch[..n].to_vec())
            }
        }
    }
    pub async fn recv(&mut self, buf: &mut [u8]) -> Result<usize> {
        let msg = match self {
            Self::Direct { socket, peer } => loop {
                let (n, from) = socket.recv_from(buf).await?;
                let same = from.port() == peer.port()
                    && from.ip().to_canonical() == peer.ip().to_canonical();
                if same {
                    return Ok(n);
                }
            },
            Self::Socks {
                socket, control, ..
            } => {
                let n = tokio::select! {n=socket.recv(buf)=>n?,_=control.read_u8()=>bail!("SOCKS closed")};
                ensure!(n >= 4 && buf[..3] == [0, 0, 0], "invalid SOCKS datagram");
                let mut slice = &buf[3..n];
                let _ = Target::read(&mut slice).await?;
                let size = slice.len();
                buf.copy_within(n - size..n, 0);
                return Ok(size);
            }
            _ => self.queued().await?,
        };
        ensure!(msg.len() <= buf.len(), "UDP overflow");
        buf[..msg.len()].copy_from_slice(&msg);
        Ok(msg.len())
    }
}

pub struct Peer {
    web: crate::web::Pool,
    pub node: Node,
    settings: Settings,
    stats: Arc<Stats>,
    conn: Mutex<Option<Arc<Mux>>>,
    retry_after: StdMutex<Option<tokio::time::Instant>>,
    tls: Arc<rustls::ClientConfig>,
}
impl Peer {
    pub fn new(node: Node, settings: Settings, stats: Arc<Stats>) -> Result<Self> {
        ensure!(
            crate::web::selected(&node)
                || matches!(node.transport.as_str(), "tcp" | "quic" | "auto"),
            "unsupported transport"
        );
        ServerName::try_from(node.server_name.clone())?;
        let tls = identity::client_tls(&node.ca, Some(&node))?;
        Ok(Self {
            web: crate::web::Pool::new(stats.clone()),
            node,
            settings,
            stats,
            conn: Mutex::new(None),
            retry_after: StdMutex::new(None),
            tls: Arc::new(tls),
        })
    }
    async fn connect(&self, request: Option<&Request>) -> Result<(Arc<Mux>, Option<Stream>)> {
        let mut lock = self.conn.lock().await;
        if let Some(c) = lock.as_ref().filter(|m| m.conn.close_reason().is_none()) {
            return Ok((c.clone(), None));
        }
        // Coalesce concurrent UDP black-hole probes. Authentication and
        // protocol errors never select the compatibility transport.
        if self.node.transport == "auto"
            && self
                .retry_after
                .lock()
                .unwrap()
                .is_some_and(|deadline| deadline > tokio::time::Instant::now())
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "recent QUIC path timeout",
            )
            .into());
        }
        let addrs = resolve_endpoint(&self.node.addr)
            .await?
            .into_iter()
            .take(4)
            .collect::<Vec<_>>();
        let established = race_quic(addrs, |addr| async move {
            let Ok(mut ep) = endpoint(
                if addr.is_ipv4() {
                    "0.0.0.0:0"
                } else {
                    "[::]:0"
                }
                .parse()?,
                None,
            ) else {
                return Ok(None);
            };
            let config = quinn::crypto::rustls::QuicClientConfig::try_from(self.tls.clone())?;
            let mut qc = quinn::ClientConfig::new(Arc::new(config));
            let mut t = quinn::TransportConfig::default();
            self.settings.apply(&mut t);
            qc.transport_config(Arc::new(t));
            ep.set_default_client_config(qc);
            let result = timeout(
                Duration::from_secs(2),
                ep.connect(addr, &self.node.server_name)?,
            )
            .await;
            let conn = match result {
                Ok(Ok(c)) => c,
                Ok(Err(quinn::ConnectionError::TimedOut)) | Err(_) => return Ok(None),
                Ok(Err(e)) => return Err(e.into()),
            };
            check_protocol(&conn)?;
            Ok(Some((conn, ep)))
        })
        .await?;
        if let Some((conn, ep)) = established {
            let mux = Mux::new(conn, self.settings.clone(), self.stats.clone(), Some(ep));
            // Stream zero is always HELLO. After 1-RTT TLS authentication,
            // enqueue the first operation on stream four before waiting for
            // HELLO. The server validates HELLO before accepting stream four.
            // No application bytes or 0-RTT credentials are sent here.
            let hello = timeout(Duration::from_secs(3), async {
                let mut h = mux.stream().await?;
                wire::send(
                    &mut h,
                    &Request::Hello {
                        version: 1,
                        datagram: true,
                    },
                )
                .await?;
                let pending = if let Some(req) = request {
                    let mut first = mux.stream().await?;
                    wire::send(&mut first, req).await?;
                    Some(first)
                } else {
                    None
                };
                ensure!(
                    wire::reply(&mut h).await?.datagram,
                    "missing datagram support"
                );
                Ok::<_, anyhow::Error>(pending)
            })
            .await;
            let pending = match hello {
                Ok(Ok(pending)) => pending,
                Ok(Err(err)) => return Err(err),
                Err(_) => {
                    if self.node.transport == "auto" {
                        *self.retry_after.lock().unwrap() =
                            Some(tokio::time::Instant::now() + Duration::from_secs(15));
                    }
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "QUIC HELLO timed out",
                    )
                    .into());
                }
            };
            self.stats
                .rtt_ms
                .store(mux.conn.rtt().as_millis() as u64, Relaxed);
            *lock = Some(mux.clone());
            return Ok((mux, pending));
        }
        if self.node.transport == "auto" {
            *self.retry_after.lock().unwrap() =
                Some(tokio::time::Instant::now() + Duration::from_secs(15));
        }
        Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "QUIC path unavailable").into())
    }
    pub async fn changed(&self) {
        self.web.network_changed().await;
        let mut lock = self.conn.lock().await;
        *self.retry_after.lock().unwrap() = None;
        if let Some(c) = lock.as_ref() {
            let addr = if c.conn.remote_address().is_ipv4() {
                "0.0.0.0:0"
            } else {
                "[::]:0"
            };
            if let Some(ep) = &c._endpoint
                && let Ok(socket) = socket(addr.parse().expect("static wildcard"))
                && ep.rebind(socket).is_ok()
                && matches!(
                    timeout(Duration::from_secs(3), async {
                        let mut s = c.stream().await?;
                        wire::request(
                            &mut s,
                            Request::Hello {
                                version: 1,
                                datagram: true,
                            },
                        )
                        .await
                    })
                    .await,
                    Ok(Ok(wire::Reply { datagram: true, .. }))
                )
            {
                return;
            }
            c.conn.close(0u32.into(), b"network change");
            *lock = None;
        }
    }
    async fn open(&self, request: Option<Request>) -> Result<(Stream, Option<Arc<Mux>>)> {
        if crate::web::selected(&self.node) {
            let stream = self
                .web
                .open(
                    &self.node,
                    &self.settings,
                    self.tls.clone(),
                    request.context("web flow")?,
                )
                .await?;
            return Ok((stream, None));
        }
        if self.node.transport != "tcp" {
            match self.connect(request.as_ref()).await {
                Ok((m, Some(mut first))) => {
                    wire::reply(&mut first).await?;
                    return Ok((first, Some(m)));
                }
                Ok((m, None)) => {
                    let mut stream = m.stream().await?;
                    if let Some(req) = request {
                        wire::request(&mut stream, req).await?;
                    }
                    return Ok((stream, Some(m)));
                }
                Err(e)
                    if self.node.transport == "auto"
                        && e.downcast_ref::<std::io::Error>()
                            .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut) => {}
                Err(e) => return Err(e),
            }
        }
        if self.node.transport == "auto" {
            self.stats.quic_fallbacks.fetch_add(1, Relaxed);
        }
        let addrs = resolve_endpoint(&self.node.addr).await?;
        let tcp = crate::tunnel::connect_tcp(&addrs).await?;
        tcp.set_nodelay(true)?;
        Ok((self.wrap(Box::new(tcp), request).await?, None))
    }
    async fn wrap(&self, tcp: Stream, request: Option<Request>) -> Result<Stream> {
        if crate::web::selected(&self.node) {
            return crate::web::Pool::open_hop(
                tcp,
                &self.node,
                self.tls.clone(),
                request.context("missing web hop request")?,
            )
            .await;
        }
        let tls = tokio_rustls::TlsConnector::from(self.tls.clone())
            .connect(ServerName::try_from(self.node.server_name.clone())?, tcp)
            .await?;
        ensure!(
            tls.get_ref().1.alpn_protocol() == Some(identity::ALPN),
            "ALPN"
        );
        let mut s: Stream = Box::new(tls);
        // Only after authenticated TLS. Pipeline the two v1 frames, but
        // release no application bytes until both replies are successful.
        wire::send(
            &mut s,
            &Request::Hello {
                version: 1,
                datagram: false,
            },
        )
        .await?;
        if let Some(ref op) = request {
            wire::send(&mut s, op).await?;
        }
        ensure!(!wire::reply(&mut s).await?.datagram, "bad TCP HELLO");
        if request.is_some() {
            ensure!(!wire::reply(&mut s).await?.datagram, "bad TCP reply");
        }
        Ok(s)
    }
    pub async fn cloudflare_probe(&self) -> Result<(ProbeSamples, Duration)> {
        let started = std::time::Instant::now();
        const HOST: &str = "cp.cloudflare.com";
        let deadline = tokio::time::Instant::now() + SETUP + Duration::from_secs(3);
        let stream = tokio::time::timeout_at(deadline, self.tcp(Target::new(HOST.into(), 443)?, 0))
            .await??;
        let roots =
            rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = rustls::ClientConfig::builder_with_provider(lyris::crypto_provider())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let tls = tokio::time::timeout_at(
            deadline,
            tokio_rustls::TlsConnector::from(Arc::new(config))
                .connect(ServerName::try_from(HOST)?, stream),
        )
        .await??;
        let setup = started.elapsed();
        Ok((measure_204(tls, HOST, deadline).await?, setup))
    }
    pub async fn probe(&self) -> Result<()> {
        if crate::web::selected(&self.node) {
            return self
                .web
                .probe(&self.node, &self.settings, self.tls.clone())
                .await;
        }
        let _ = self.open(None).await?;
        Ok(())
    }
    pub async fn tcp(&self, target: Target, hops: u8) -> Result<Stream> {
        let (s, _) = self.open(Some(Request::Tcp { target, hops })).await?;
        Ok(s)
    }
    pub async fn udp(&self, target: Target, hops: u8) -> Result<Packet> {
        let id = rand::random();
        let (s, mux) = self.open(Some(Request::Udp { target, id, hops })).await?;
        if let Some(m) = mux {
            m.associate(id, s)
        } else {
            Ok(Packet::framed(s))
        }
    }
    pub async fn dns(&self, data: &[u8], hops: u8) -> Result<Vec<u8>> {
        use tokio::io::AsyncWriteExt;
        let (mut s, _) = self.open(Some(Request::Dns { hops })).await?;
        wire::write(&mut s, data).await?;
        let _ = s.shutdown().await;
        wire::read(&mut s, 65535).await
    }
}
pub struct ProbeSamples {
    pub median: Duration,
    pub count: usize,
    pub min: Duration,
    pub max: Duration,
}

async fn measure_204(
    mut stream: impl tokio::io::AsyncWrite + tokio::io::AsyncRead + Unpin,
    host: &str,
    deadline: tokio::time::Instant,
) -> Result<ProbeSamples> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let request =
        format!("GET /generate_204 HTTP/1.1\r\nHost: {host}\r\nCache-Control: no-cache\r\n\r\n");
    let mut io = BufReader::new(&mut stream);
    let mut samples = Vec::with_capacity(3);
    for _ in 0..3 {
        let sample = async {
            let start = std::time::Instant::now();
            io.write_all(request.as_bytes()).await?;
            io.flush().await?;
            let mut line = String::new();
            let mut headers = (&mut io).take(16384);
            if headers.read_line(&mut line).await? == 0 {
                return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
            }
            let elapsed = start.elapsed();
            ensure!(
                line.starts_with("HTTP/1.1 204 ") && line.ends_with("\r\n"),
                "expected Cloudflare HTTP 204"
            );
            let mut close = false;
            loop {
                line.clear();
                headers.read_line(&mut line).await?;
                ensure!(line.ends_with("\r\n"), "truncated Cloudflare response");
                if line == "\r\n" {
                    break;
                }
                let (name, value) = line.split_once(':').context("invalid HTTP header")?;
                if name.eq_ignore_ascii_case("connection")
                    && value.trim().eq_ignore_ascii_case("close")
                {
                    close = true;
                }
            }
            Ok::<_, anyhow::Error>((elapsed, close))
        };
        // A server may close a persistent connection after a valid response.
        // Bound optional samples independently of cold connection setup.
        let (elapsed, close) = if samples.is_empty() {
            tokio::time::timeout_at(deadline, sample).await??
        } else {
            match timeout(Duration::from_secs(2), sample).await {
                Ok(Ok(result)) => result,
                Err(_) => break,
                Ok(Err(err))
                    if err.downcast_ref::<std::io::Error>().is_some_and(|e| {
                        matches!(
                            e.kind(),
                            std::io::ErrorKind::UnexpectedEof
                                | std::io::ErrorKind::BrokenPipe
                                | std::io::ErrorKind::ConnectionReset
                        )
                    }) =>
                {
                    break;
                }
                Ok(Err(err)) => return Err(err),
            }
        };
        samples.push(elapsed);
        if close {
            break;
        }
    }
    samples.sort_unstable();
    let median = if samples.len() == 2 {
        (samples[0] + samples[1]) / 2
    } else {
        samples[samples.len() / 2]
    };
    Ok(ProbeSamples {
        median,
        count: samples.len(),
        min: samples[0],
        max: samples[samples.len() - 1],
    })
}

/// Each following server is authenticated by the client through the preceding
/// stream. Only the entry address is ever dialed or resolved by the client.
pub struct Chain {
    hops: Vec<Arc<Peer>>,
    pub label: String,
}
impl Chain {
    pub fn new(nodes: &[Arc<Peer>], names: &[String]) -> Result<Self> {
        let hops = names
            .iter()
            .map(|name| {
                nodes
                    .iter()
                    .find(|p| &p.node.name == name)
                    .cloned()
                    .context("missing chain hop")
            })
            .collect::<Result<Vec<_>>>()?;
        ensure!((2..=4).contains(&hops.len()), "invalid chain length");
        Ok(Self {
            hops,
            label: names.join(" → "),
        })
    }
    // Both the diagnostic and application paths reach the exit over the
    // same authenticated relays. A stage includes dialing the next hop.
    async fn connect_exit(&self, stage: &mut usize) -> Result<(Stream, &Peer)> {
        let mut stream = None;
        for (i, pair) in self.hops.windows(2).enumerate() {
            *stage = i + 1;
            let req = Request::Tcp {
                target: Target::parse(&pair[1].node.addr)?,
                hops: i as u8,
            };
            stream = Some(match stream {
                None => pair[0].open(Some(req)).await.context("chain entry")?.0,
                Some(s) => pair[0]
                    .wrap(s, Some(req))
                    .await
                    .with_context(|| format!("hop {} authentication or forwarding", i + 1))?,
            });
        }
        *stage = self.hops.len();
        Ok((
            stream.context("empty chain")?,
            self.hops.last().context("missing exit")?,
        ))
    }

    async fn open(&self, op: Request) -> Result<Stream> {
        let (stream, exit) = self.connect_exit(&mut 0).await?;
        exit.wrap(stream, Some(op)).await.context("chain exit")
    }

    // Stop after exit authentication. No application data or external
    // connectivity check is required, and no credentials appear in stdout.
    pub async fn probe(&self) -> serde_json::Value {
        let start = std::time::Instant::now();
        let mut stage = 1;
        let result = timeout(SETUP * 2, async {
            let (stream, exit) = self.connect_exit(&mut stage).await?;
            if crate::web::selected(&exit.node) {
                crate::web::Pool::probe_hop(stream, &exit.node, exit.tls.clone()).await
            } else {
                exit.wrap(stream, None).await.map(drop)
            }
        })
        .await;
        let status = match result {
            Ok(Ok(())) => "ok",
            Err(_) => "timeout",
            Ok(Err(e)) if e.is::<tokio::time::error::Elapsed>() => "timeout",
            Ok(Err(e)) if e.is::<wire::Refused>() => "refused",
            Ok(Err(_)) => "failed",
        };
        serde_json::json!({"status":status, "stage":stage, "setup_ms":start.elapsed().as_millis()})
    }
    fn depth(&self) -> u8 {
        (self.hops.len() - 1) as u8
    }
    pub async fn tcp(&self, target: Target) -> Result<Stream> {
        self.open(Request::Tcp {
            target,
            hops: self.depth(),
        })
        .await
    }
    pub async fn udp(&self, target: Target) -> Result<Packet> {
        Ok(Packet::framed(
            self.open(Request::Udp {
                target,
                id: rand::random(),
                hops: self.depth(),
            })
            .await?,
        ))
    }
    pub async fn dns(&self, query: &[u8]) -> Result<Vec<u8>> {
        let mut s = self.open(Request::Dns { hops: self.depth() }).await?;
        wire::write(&mut s, query).await?;
        wire::read(&mut s, 65535).await
    }
}
pub async fn enroll(uri: &str) -> Result<Node> {
    let (addr, host, token, tls, pin, expected_name) =
        if uri.starts_with(crate::compact::PREFIX) || uri.starts_with("lyris://w/") {
            let link = crate::compact::Link::parse(uri)?;
            let tls = link.tls()?;
            (
                link.address.to_owned(),
                link.host,
                link.token.to_owned(),
                tls,
                link.pin.to_owned(),
                None,
            )
        } else {
            let invite: identity::Invite = serde_json::from_slice(&identity::decode(
                uri.strip_prefix("lyris://enroll/")
                    .context("invalid invite")?,
            )?)?;
            let tls = identity::client_tls(&invite.ca, None)?;
            let pin = identity::digest(identity::decode(&invite.ca)?);
            (
                invite.addr,
                invite.server_name,
                invite.token,
                tls,
                pin,
                Some(invite.name),
            )
        };
    let socket: Stream = if uri.starts_with("lyris://w/") {
        crate::web::registration(&addr, &host, &token).await?
    } else {
        let addrs = resolve_endpoint(&addr).await?;
        let tcp = crate::tunnel::connect_tcp(&addrs).await?;
        tcp.set_nodelay(true)?;
        Box::new(tcp)
    };
    let mut conn = tokio_rustls::TlsConnector::from(Arc::new(tls))
        .connect(ServerName::try_from(host.clone())?, socket)
        .await?;
    ensure!(
        conn.get_ref().1.alpn_protocol() == Some(identity::ENROLL),
        "ALPN"
    );
    wire::write(&mut conn, token.as_bytes()).await?;
    let n: Node = serde_json::from_slice(&wire::read(&mut conn, 8192).await?)?;
    ensure!(
        identity::digest(identity::decode(&n.ca)?) == pin
            && n.addr == addr
            && n.server_name == host
            && expected_name.as_ref().is_none_or(|name| n.name == *name),
        "enrollment mismatch"
    );
    identity::client_tls(&n.ca, Some(&n))?;
    let mut n = n;
    if uri.starts_with("lyris://w/") {
        n.transport = "h2".into();
    }
    Ok(n)
}
