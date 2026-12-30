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
    io::AsyncReadExt,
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
    const GOAL: usize = 4 * 1024 * 1024;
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

type DnsCache = HashMap<String, (std::time::Instant, Vec<std::net::IpAddr>)>;

fn direct_dns_cache() -> &'static StdMutex<DnsCache> {
    static CACHE: std::sync::OnceLock<StdMutex<DnsCache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

pub(crate) fn clear_endpoint_cache() {
    direct_dns_cache().lock().unwrap().clear();
}

/// Resolves a proxy node address without deadlocking on Android netd when
/// transparent DNS interception (bpf2socks / TPROXY) is active.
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
        if let Some((expires, ips)) = direct_dns_cache().lock().unwrap().get(&host_lower).cloned()
            && expires > std::time::Instant::now()
        {
            return Ok(ips
                .into_iter()
                .map(|ip| SocketAddr::new(ip, target.port))
                .collect());
        }
        // Run direct bootstrap queries from our own process (bypassed by bpf2socks
        // self_bypass_gid, TPROXY uid-owner, and VPN disallowed-application).
        let resolvers: [SocketAddr; 3] = [
            "223.5.5.5:53".parse().expect("static IP"),
            "119.29.29.29:53".parse().expect("static IP"),
            "1.1.1.1:53".parse().expect("static IP"),
        ];
        let mut set = tokio::task::JoinSet::new();
        for server in resolvers {
            let h = host_lower.clone();
            set.spawn(async move { lyris::dns::bootstrap_node(server, &h).await.ok() });
        }
        while let Some(res) = set.join_next().await {
            if let Ok(Some((ips, ttl))) = res {
                direct_dns_cache().lock().unwrap().insert(
                    host_lower,
                    (
                        std::time::Instant::now() + Duration::from_secs(u64::from(ttl)),
                        ips.clone(),
                    ),
                );
                return Ok(ips
                    .into_iter()
                    .map(|ip| SocketAddr::new(ip, target.port))
                    .collect());
            }
        }
    }
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host(addr).await?.take(4).collect();
    ensure!(!addrs.is_empty(), "no address");
    Ok(addrs)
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
static QUEUE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(16 * 1024 * 1024);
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
    pub fn offer(tx: &mpsc::Sender<Self>, bytes: Bytes) -> bool {
        let Ok(permit) = QUEUE.try_acquire_many(bytes.len().max(64) as u32) else {
            return false;
        };
        tx.try_send(Self {
            bytes,
            _permit: permit,
        })
        .is_ok()
    }
}
pub struct Mux {
    stats: Arc<Stats>,
    pub conn: Connection,
    channels: StdMutex<HashMap<u64, mpsc::Sender<Queued>>>,
    tx: Mutex<Encoder>,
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
            tx: Mutex::new(Encoder::new(settings)),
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
                            m.tx.lock().await.feedback((lost as f64/total as f64).min(1.),ms,congested);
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
        let (tx, rx) = mpsc::channel(32);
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
        // Serialize writers so queue checks remain valid until enqueue. One
        // deadline bounds lock contention and all fragments of this message.
        let send = async {
            let mut tx = self.tx.lock().await;
            let mut buf = Vec::with_capacity(8 + data.len());
            buf.extend(id.to_be_bytes());
            buf.extend(data);
            let packets = tx.encode_for(&self.conn, &buf)?;
            if packets.is_empty() {
                self.stats.send_drops.fetch_add(1, Relaxed);
            }
            for packet in packets {
                if packet[0] == 2 {
                    if !tx.admit_repair(&self.conn, packet.len()) {
                        self.stats.fec_skipped.fetch_add(1, Relaxed);
                        continue;
                    }
                    self.conn.send_datagram(packet)?;
                    self.stats.fec_sent.fetch_add(1, Relaxed);
                } else {
                    self.conn.send_datagram_wait(packet).await?;
                }
            }
            Ok::<_, anyhow::Error>(())
        };
        match timeout(Duration::from_millis(100), send).await {
            Ok(result) => result?,
            Err(_) => {
                self.stats.send_drops.fetch_add(1, Relaxed);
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
    Direct(UdpSocket),
    Framed {
        out: tokio::io::WriteHalf<Stream>,
        rx: mpsc::Receiver<Queued>,
        reader: tokio::task::JoinHandle<()>,
    },
    Socks {
        socket: UdpSocket,
        prefix: Vec<u8>,
        control: TcpStream,
    },
}
impl Drop for Packet {
    fn drop(&mut self) {
        if let Self::Framed { reader, .. } = self {
            reader.abort()
        }
    }
}
impl Packet {
    pub fn framed(s: Stream) -> Self {
        let (mut r, out) = tokio::io::split(s);
        let (tx, rx) = mpsc::channel(16);
        let reader = tokio::spawn(async move {
            while let Ok(data) = wire::read(&mut r, 65507).await {
                let Ok(permit) = QUEUE.acquire_many(data.len().max(64) as u32).await else {
                    break;
                };
                if tx
                    .send(Queued {
                        bytes: data.into(),
                        _permit: permit,
                    })
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        Self::Framed { out, rx, reader }
    }
    pub async fn direct(addr: SocketAddr) -> Result<Self> {
        let socket = UdpSocket::bind(if addr.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        })
        .await?;
        socket.connect(addr).await?;
        Ok(Self::Direct(socket))
    }
    pub async fn send(&mut self, b: &[u8]) -> Result<()> {
        ensure!(b.len() <= 65507, "UDP payload too large");
        match self {
            Self::Direct(s) => {
                s.send(b).await?;
            }
            Self::Quic(a) => a.mux.send(a.id, b).await?,
            Self::Framed { out, .. } => wire::write(out, b).await?,
            Self::Socks { socket, prefix, .. } => {
                let mut d = prefix.clone();
                d.extend(b);
                socket.send(&d).await?;
            }
        }
        Ok(())
    }
    pub async fn recv(&mut self, buf: &mut [u8]) -> Result<usize> {
        let msg=match self{
 Self::Quic(a)=>tokio::select!{v=a.rx.recv()=>v,_=a.stream.read_u8()=>bail!("association ended")},
 Self::Framed{rx,..}=>rx.recv().await,
 Self::Direct(s)=>return Ok(s.recv(buf).await?),
 Self::Socks{socket,control,..}=>{
 let n=tokio::select!{n=socket.recv(buf)=>n?,_=control.read_u8()=>bail!("SOCKS closed")};
 ensure!(n>=4&&buf[..3]==[0,0,0],"invalid SOCKS datagram");
 let mut slice=&buf[3..n];let _=Target::read(&mut slice).await?;let size=slice.len();buf.copy_within(n-size..n,0);return Ok(size);
 }
 }.context("association closed")?;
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
            web: Default::default(),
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
        for addr in addrs {
            let Ok(mut ep) = endpoint(
                if addr.is_ipv4() {
                    "0.0.0.0:0"
                } else {
                    "[::]:0"
                }
                .parse()?,
                None,
            ) else {
                continue;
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
                Ok(Err(quinn::ConnectionError::TimedOut)) | Err(_) => continue,
                Ok(Err(e)) => return Err(e.into()),
            };
            check_protocol(&conn)?;
            let mux = Mux::new(conn, self.settings.clone(), self.stats.clone(), Some(ep));
            let mut h = mux.stream().await?;
            // Stream zero is always HELLO. After 1-RTT TLS authentication,
            // enqueue the first operation on stream four before waiting for
            // HELLO. The server validates HELLO before accepting stream four.
            // No application bytes or 0-RTT credentials are sent here.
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
        clear_endpoint_cache();
        self.web.clear().await;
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
            return Ok((
                self.web
                    .open(
                        &self.node,
                        &self.settings,
                        self.tls.clone(),
                        request.context("web flow")?,
                    )
                    .await?,
                None,
            ));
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
        let tcp = TcpStream::connect(addrs.as_slice()).await?;
        tcp.set_nodelay(true)?;
        Ok((self.wrap(Box::new(tcp), request).await?, None))
    }
    async fn wrap(&self, tcp: Stream, request: Option<Request>) -> Result<Stream> {
        ensure!(
            !crate::web::selected(&self.node),
            "web transport supported only as chain entry"
        );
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
    pub async fn cloudflare_probe(&self) -> Result<Duration> {
        const HOST: &str = "cp.cloudflare.com";
        let stream = self.tcp(Target::new(HOST.into(), 443)?, 0).await?;
        let roots =
            rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = rustls::ClientConfig::builder_with_provider(lyris::crypto_provider())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let tls = tokio_rustls::TlsConnector::from(Arc::new(config))
            .connect(ServerName::try_from(HOST)?, stream)
            .await?;
        measure_204(tls, HOST).await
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
        let (mut s, _) = self.open(Some(Request::Dns { hops })).await?;
        wire::write(&mut s, data).await?;
        wire::read(&mut s, 65535).await
    }
}
async fn measure_204(
    mut stream: impl tokio::io::AsyncWrite + tokio::io::AsyncRead + Unpin,
    host: &str,
) -> Result<Duration> {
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
            headers.read_line(&mut line).await?;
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
            sample.await?
        } else {
            match timeout(Duration::from_secs(1), sample).await {
                Ok(Ok(result)) => result,
                _ => break,
            }
        };
        samples.push(elapsed);
        if close {
            break;
        }
    }
    samples.sort_unstable();
    Ok(if samples.len() == 2 {
        (samples[0] + samples[1]) / 2
    } else {
        samples[samples.len() / 2]
    })
}

#[tokio::test]
async fn probe_reuses_connection_and_rejects_truncation() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let (client, server) = tokio::io::duplex(512);
    let response = async move {
        let mut server = BufReader::new(server);
        for _ in 0..3 {
            let mut line = String::new();
            loop {
                line.clear();
                assert_ne!(server.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
            }
            server
                .write_all(b"HTTP/1.1 204 No Content\r\nX-Test: ok\r\n\r\n")
                .await
                .unwrap();
        }
    };
    let (result, ()) = tokio::join!(measure_204(client, "test"), response);
    result.unwrap();
    let (client, mut server) = tokio::io::duplex(512);
    server
        .write_all(b"HTTP/1.1 204 No Content\r\n")
        .await
        .unwrap();
    server.shutdown().await.unwrap();
    assert!(measure_204(client, "test").await.is_err());
}

#[tokio::test]
async fn probe_requires_204() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    for status in [204, 200, 302] {
        let (client, server) = tokio::io::duplex(256);
        let response = async move {
            let mut server = BufReader::new(server);
            let mut line = String::new();
            server.read_line(&mut line).await.unwrap();
            assert_eq!(line, "GET /generate_204 HTTP/1.1\r\n");
            server
                .write_all(format!("HTTP/1.1 {status} Response\r\n\r\n").as_bytes())
                .await
                .unwrap();
        };
        let (result, ()) = tokio::join!(measure_204(client, "test"), response);
        assert_eq!(result.is_ok(), status == 204);
    }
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
        ensure!(
            !hops.iter().skip(1).any(|p| crate::web::selected(&p.node)),
            "web requires chain entry"
        );
        Ok(Self {
            hops,
            label: names.join(" → "),
        })
    }
    async fn open(&self, op: Request) -> Result<Stream> {
        let mut stream = None;
        let mut exit = Some(op);
        for (i, hop) in self.hops.iter().enumerate() {
            let req = if let Some(next) = self.hops.get(i + 1) {
                Request::Tcp {
                    target: Target::parse(&next.node.addr)?,
                    hops: i as u8,
                }
            } else {
                exit.take().context("missing chain exit")?
            };
            stream = Some(match stream {
                None => hop.open(Some(req)).await.context("chain entry")?.0,
                Some(s) => hop
                    .wrap(s, Some(req))
                    .await
                    .with_context(|| format!("hop {} authentication or forwarding", i + 1))?,
            });
        }
        let s = stream.context("empty chain")?;
        Ok(s)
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
        let tcp = TcpStream::connect(addrs.as_slice()).await?;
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
