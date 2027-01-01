//! HTTP/2 and HTTP/3 transport. A pool owns exactly one origin and device.
//! TLS exporter binding prevents a TLS-terminating intermediary from carrying
//! an authenticated control stream onto a different HTTP connection.
use crate::{
    config::Node,
    identity,
    tunnel::{self, SETUP},
    wire::{self, Request, Stream},
};
use anyhow::{Result, bail, ensure};
use bytes::{Buf, Bytes, BytesMut};
use rustls::pki_types::{CertificateDer, ServerName, pem::PemObject};
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::Mutex,
    time::{Instant, timeout, timeout_at},
};

pub const EXPORT: &[u8] = b"EXPORTER-Channel-Binding";
// Callers bound one connection setup with `SETUP`. Keep the whole web flow
// attempt inside that budget so an H3 stream timeout can be classified and
// the pool can switch to H2 before the caller cancels this future.
pub(crate) const OPEN_BUDGET: Duration = Duration::from_secs(9);
// Both servers acknowledge POST headers before resolving or dialing the
// destination. Bound that exchange separately, leaving time for one recovery.
const H3_HEADER_BUDGET: Duration = Duration::from_secs(2);
const H2_HEADER_BUDGET: Duration = Duration::from_secs(5);
const FLOW_BUDGET: Duration = Duration::from_secs(12);
const H3_ESTABLISH_BUDGET: Duration = Duration::from_secs(4);
// One TCP/TLS/session attempt. A lost SYN or a stalled handshake on a long
// path must not consume the whole flow budget; retry on a fresh socket.
const ESTABLISH_ATTEMPT_BUDGET: Duration = Duration::from_secs(4);
#[derive(Debug)]
struct HttpRefused(u16);
impl std::fmt::Display for HttpRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HTTP request refused ({})", self.0)
    }
}
impl std::error::Error for HttpRefused {}
// Keep the outer HTTP/3 path at the QUIC minimum. Paths that fragment or drop
// larger UDP datagrams can complete the 1200-byte handshake and then black-hole
// application streams at a larger initial MTU.
pub(crate) const H3_INITIAL_MTU: u16 = 1200;
pub fn selected(node: &Node) -> bool {
    matches!(node.transport.as_str(), "h2" | "h3" | "https")
}

// Poll the HTTP response directly from the consuming application. Keep
// only a partially consumed frame. The write side still drains on close.
use std::{
    io,
    pin::Pin,
    task::{Context as Cx, Poll},
};
type Receive =
    Box<dyn FnMut(&mut Cx<'_>, &mut tokio::io::ReadBuf<'_>) -> Poll<io::Result<()>> + Send>;
struct ActiveGuard(Arc<std::sync::atomic::AtomicUsize>);
impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

// Shared by active streams and the pool. Removing a session from the pool must
// not cut streams already in flight, but once the last stream finishes (or a
// failed flow drops the last reference) the driver and transport must close
// immediately instead of sending keepalives forever as an orphan.
struct SessionKeepalive {
    task: tokio::task::JoinHandle<()>,
    conn: Option<quinn::Connection>,
}
impl Drop for SessionKeepalive {
    fn drop(&mut self) {
        self.task.abort();
        if let Some(conn) = &self.conn {
            conn.close(0u32.into(), b"session closed");
        }
    }
}

struct Body {
    io: tokio::io::DuplexStream,
    read: Receive,
    _cancel: tokio::sync::oneshot::Sender<()>,
    _active: Option<ActiveGuard>,
    _keepalive: Option<Arc<SessionKeepalive>>,
}

impl tokio::io::AsyncRead for Body {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Cx<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        (self.read)(cx, buf)
    }
}

fn consume(bytes: &mut Bytes, buf: &mut tokio::io::ReadBuf<'_>) -> usize {
    let n = bytes.len().min(buf.remaining());
    buf.put_slice(&bytes[..n]);
    bytes.advance(n);
    n
}

impl tokio::io::AsyncWrite for Body {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Cx<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Cx<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Cx<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}
async fn drain(
    output: impl Future<Output = Result<()>>,
    cancel: tokio::sync::oneshot::Receiver<()>,
) {
    tokio::pin!(output);
    tokio::select! {
        _=cancel=>{let _=timeout(SETUP,output).await;}
        _=&mut output=>{}
    }
}

// Read directly into the allocation passed to H2/H3. Keep tiny writes
// separate so a queued control frame cannot pin an entire 128 KiB slab.
async fn next_chunk(
    r: &mut (impl tokio::io::AsyncRead + Unpin),
    buf: &mut BytesMut,
) -> Result<Bytes> {
    if buf.capacity() < 8192 {
        *buf = BytesMut::with_capacity(131072);
    }
    let n = r.read_buf(buf).await?;
    if n < 1024 {
        let chunk = Bytes::copy_from_slice(buf);
        buf.clear();
        return Ok(chunk);
    }
    Ok(buf.split().freeze())
}

#[tokio::test]
async fn chunks_preserve_short_and_bulk_writes() -> Result<()> {
    let mut buf = BytesMut::new();
    let mut input = &[42u8; 65536][..];
    let bulk = next_chunk(&mut input, &mut buf).await?;
    assert_eq!(next_chunk(&mut &b"abc"[..], &mut buf).await?, &b"abc"[..]);
    assert_eq!(next_chunk(&mut &b"next"[..], &mut buf).await?, &b"next"[..]);
    assert!(next_chunk(&mut input, &mut buf).await?.is_empty());
    assert_eq!(bulk.as_ref(), &[42; 65536]);
    Ok(())
}

struct H2Body {
    tx: h2::SendStream<Bytes>,
    rx: h2::RecvStream,
    pending: Bytes,
    eof: bool,
    closed: bool,
    deferred: Option<io::Error>,
    _active: Option<ActiveGuard>,
    _keepalive: Option<Arc<SessionKeepalive>>,
}

impl tokio::io::AsyncRead for H2Body {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Cx<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        if let Some(err) = self.deferred.take() {
            return Poll::Ready(Err(err));
        }
        if self.eof {
            return Poll::Ready(Ok(()));
        }
        let start = buf.filled().len();
        let mut consumed = consume(&mut self.pending, buf);
        // Drain immediately queued HTTP/2 DATA frames into a single read and
        // batch the flow-control credit release once per application read.
        for _ in 0..64 {
            if buf.remaining() == 0 {
                break;
            }
            let result = match self.rx.poll_data(cx) {
                Poll::Pending if consumed > 0 => break,
                Poll::Pending => return Poll::Pending,
                Poll::Ready(result) => result,
            };
            match result {
                Some(Ok(data)) => {
                    if data.is_empty() {
                        continue;
                    }
                    self.pending = data;
                    consumed += consume(&mut self.pending, buf);
                }
                Some(Err(e)) if consumed > 0 => {
                    self.deferred = Some(io::Error::other(e));
                    break;
                }
                Some(Err(e)) => return Poll::Ready(Err(io::Error::other(e))),
                None => {
                    self.eof = true;
                    break;
                }
            }
        }
        if consumed > 0 {
            self.rx
                .flow_control()
                .release_capacity(consumed)
                .map_err(io::Error::other)?;
            return Poll::Ready(Ok(()));
        }
        if self.eof || buf.filled().len() > start {
            Poll::Ready(Ok(()))
        } else {
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }
}

impl tokio::io::AsyncWrite for H2Body {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Cx<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        if self.closed {
            return Poll::Ready(Err(io::Error::from(io::ErrorKind::BrokenPipe)));
        }
        let want = buf.len().min(256 * 1024);
        // A reservation belongs to this stream until used or released.
        // Idle small writers must not pin 256 KiB each of connection credit.
        // Keep 0.4.11 lookahead for bulk writes across short input gaps.
        let reserve = if want >= 8192 { 256 * 1024 } else { want };
        // capacity() locks the whole h2 connection. Re-read only after
        // changing our reservation, never three times for one ready write.
        let mut cap = self.tx.capacity();
        if cap < want {
            self.tx.reserve_capacity(reserve);
            cap = self.tx.capacity();
        }
        if cap == 0 {
            cap = match std::task::ready!(self.tx.poll_capacity(cx)) {
                Some(Ok(n)) if n > 0 => n,
                Some(Ok(_)) => {
                    self.tx.reserve_capacity(reserve);
                    cx.waker().wake_by_ref();
                    return Poll::Pending;
                }
                Some(Err(e)) => return Poll::Ready(Err(io::Error::other(e))),
                None => return Poll::Ready(Err(io::Error::from(io::ErrorKind::BrokenPipe))),
            };
        }
        let n = want.min(cap);
        self.tx
            .send_data(Bytes::copy_from_slice(&buf[..n]), false)
            .map_err(io::Error::other)?;
        Poll::Ready(Ok(n))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Cx<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, _cx: &mut Cx<'_>) -> Poll<io::Result<()>> {
        if !self.closed {
            self.closed = true;
            let _ = self.tx.send_data(Bytes::new(), true);
        }
        Poll::Ready(Ok(()))
    }
}

fn h2_body(tx: h2::SendStream<Bytes>, rx: h2::RecvStream, active: Option<ActiveGuard>) -> Stream {
    h2_body_with(tx, rx, active, None)
}

fn h2_body_with(
    tx: h2::SendStream<Bytes>,
    rx: h2::RecvStream,
    active: Option<ActiveGuard>,
    keepalive: Option<Arc<SessionKeepalive>>,
) -> Stream {
    Box::new(H2Body {
        tx,
        rx,
        pending: Bytes::new(),
        eof: false,
        closed: false,
        deferred: None,
        _active: active,
        _keepalive: keepalive,
    })
}

// Grant credit only for bytes actually consumed by the application.
pub fn h2_pipe(tx: h2::SendStream<Bytes>, rx: h2::RecvStream) -> Stream {
    h2_body(tx, rx, None)
}

// h3 has separate request-stream types on the two sides.
macro_rules! pipe {
    ($func:ident,$side:ident) => {
        fn $func(
            stream: h3::$side::RequestStream<h3_quinn::BidiStream<Bytes>, Bytes>,
            active: Option<ActiveGuard>,
            keepalive: Option<Arc<SessionKeepalive>>,
        ) -> Stream {
            let (mut tx, mut rx) = stream.split();
            let (mut r, app) = tokio::io::duplex(1024 * 1024);
            let (drop_tx, cancel) = tokio::sync::oneshot::channel();
            let mut pending = Bytes::new();
            let mut eof = false;
            let mut deferred = None;
            let read: Receive = Box::new(move |cx, buf| {
                if let Some(err) = deferred.take() {
                    return Poll::Ready(Err(err));
                }
                if eof {
                    return Poll::Ready(Ok(()));
                }
                // QUIC commonly delivers MTU-sized pieces. Drain immediately
                // available pieces into a single application read, never wait
                // for a batch and never mask an error after a partial read.
                let start = buf.filled().len();
                consume(&mut pending, buf);
                for _ in 0..64 {
                    if buf.remaining() == 0 {
                        return Poll::Ready(Ok(()));
                    }
                    let result = match rx.poll_recv_data(cx) {
                        Poll::Pending if buf.filled().len() > start => return Poll::Ready(Ok(())),
                        Poll::Pending => return Poll::Pending,
                        Poll::Ready(result) => result,
                    };
                    match result {
                        Ok(Some(mut data)) => {
                            if !data.has_remaining() {
                                continue;
                            }
                            let n = data.remaining().min(buf.remaining());
                            let mut part = (&mut data).take(n);
                            while part.has_remaining() {
                                let chunk = part.chunk();
                                let len = chunk.len();
                                buf.put_slice(chunk);
                                part.advance(len);
                            }
                            if data.has_remaining() {
                                pending = data.copy_to_bytes(data.remaining());
                            }
                        }
                        Ok(None) => {
                            eof = true;
                            return Poll::Ready(Ok(()));
                        }
                        Err(e) if buf.filled().len() > start => {
                            deferred = Some(io::Error::other(e));
                            return Poll::Ready(Ok(()));
                        }
                        Err(e) => return Poll::Ready(Err(io::Error::other(e))),
                    }
                }
                if buf.filled().len() > start {
                    Poll::Ready(Ok(()))
                } else {
                    cx.waker().wake_by_ref();
                    Poll::Pending
                }
            });
            tokio::spawn(async move {
                let output = async {
                    let mut buf = BytesMut::new();
                    loop {
                        let data = next_chunk(&mut r, &mut buf).await?;
                        if data.is_empty() {
                            tx.finish().await?;
                            break;
                        }
                        tx.send_data(data).await?;
                    }
                    Ok::<_, anyhow::Error>(())
                };
                drain(output, cancel).await;
            });
            Box::new(Body {
                io: app,
                read,
                _cancel: drop_tx,
                _active: active,
                _keepalive: keepalive,
            })
        }
    };
}
pipe!(h3_client_body, client);
pipe!(h3_server_body, server);

pub fn h3_server(stream: h3::server::RequestStream<h3_quinn::BidiStream<Bytes>, Bytes>) -> Stream {
    h3_server_body(stream, None, None)
}

#[derive(Clone)]
enum Sender {
    H2(h2::client::SendRequest<Bytes>),
    H3(h3::client::SendRequest<h3_quinn::OpenStreams, Bytes>),
}
struct Session {
    origin: String,
    sender: Sender,
    binding: [u8; 32],
    keepalive: Arc<SessionKeepalive>,
    last_headers: std::sync::Mutex<Instant>,
    active: Arc<std::sync::atomic::AtomicUsize>,
}
impl Session {
    fn new(
        sender: Sender,
        origin: String,
        binding: [u8; 32],
        task: tokio::task::JoinHandle<()>,
        conn: Option<quinn::Connection>,
    ) -> Self {
        Self {
            origin,
            sender,
            binding,
            keepalive: Arc::new(SessionKeepalive { task, conn }),
            last_headers: std::sync::Mutex::new(Instant::now()),
            active: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }
    async fn request(
        &self,
        path: &str,
        key: Option<&str>,
        opening: Option<&Request>,
    ) -> Result<Stream> {
        let mut builder = http::Request::post(format!("https://{}{path}", self.origin))
            .header(http::header::CONTENT_TYPE, "application/octet-stream")
            .header(http::header::ACCEPT, "*/*");
        if let Some(key) = key {
            let mut value = http::HeaderValue::from_str(&format!("Bearer {key}"))?;
            value.set_sensitive(true);
            builder = builder.header(http::header::AUTHORIZATION, value);
        }
        // Only an authenticated, exporter-bound session opens flows. Queue
        // the existing length-prefixed control frame behind the POST headers
        // without a separate RTT. No early data, application bytes or replay.
        let initial = if let Some(req) = opening {
            ensure!(path == "/stream" && key.is_none(), "invalid stream path");
            let mut frame = Vec::new();
            wire::send(&mut frame, req).await?;
            ensure!(frame.len() <= 4100, "oversized request");
            Some(Bytes::from(frame))
        } else {
            None
        };
        let guard = if initial.is_some() {
            self.active
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Some(ActiveGuard(self.active.clone()))
        } else {
            None
        };
        match self.sender.clone() {
            Sender::H2(s) => {
                let mut sender = s.ready().await?;
                let (resp, mut tx) =
                    sender.send_request(builder.version(http::Version::HTTP_2).body(())?, false)?;
                if let Some(frame) = initial {
                    tx.send_data(frame, false)?;
                }
                let resp = resp.await?;
                *self.last_headers.lock().unwrap() = Instant::now();
                if resp.status() != http::StatusCode::OK {
                    return Err(HttpRefused(resp.status().as_u16()).into());
                }
                Ok(h2_body_with(
                    tx,
                    resp.into_body(),
                    guard,
                    Some(self.keepalive.clone()),
                ))
            }
            Sender::H3(mut sender) => {
                let mut stream = sender
                    .send_request(builder.version(http::Version::HTTP_3).body(())?)
                    .await?;
                if let Some(frame) = initial {
                    stream.send_data(frame).await?;
                }
                let status = stream.recv_response().await?.status();
                if status != http::StatusCode::OK {
                    return Err(HttpRefused(status.as_u16()).into());
                }
                Ok(h3_client_body(stream, guard, Some(self.keepalive.clone())))
            }
        }
    }
}
fn public_tls(h3: bool) -> Result<rustls::ClientConfig> {
    let mut roots =
        rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // Optional operator-provisioned CA bundle for privately managed origins.
    // An imported node cannot set this process environment variable.
    if let Some(path) = std::env::var_os("LYRIS_WEB_CA") {
        for cert in CertificateDer::pem_file_iter(path)? {
            roots.add(cert?)?;
        }
    }
    let mut tls = rustls::ClientConfig::builder_with_provider(lyris::crypto_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.enable_early_data = false;
    tls.alpn_protocols = vec![if h3 { b"h3".to_vec() } else { b"h2".to_vec() }];
    Ok(tls)
}
async fn h2_connect(addr: &str, host: &str) -> Result<Session> {
    let addrs = tunnel::resolve_endpoint(addr).await?;
    let tcp = crate::tunnel::connect_tcp(&addrs).await?;
    tcp.set_nodelay(true)?;
    crate::tunnel::tune_tcp_buffers(&tcp);
    let tls = tokio_rustls::TlsConnector::from(Arc::new(public_tls(false)?))
        .connect(ServerName::try_from(host.to_owned())?, tcp)
        .await?;
    ensure!(
        tls.get_ref().1.alpn_protocol() == Some(b"h2"),
        "HTTP/2 required"
    );
    let binding = tls
        .get_ref()
        .1
        .export_keying_material([0; 32], EXPORT, Some(&[]))?;
    let (sender, driver) = h2::client::Builder::new()
        .initial_window_size(16 << 20)
        .max_frame_size(256 * 1024)
        .initial_connection_window_size(32 << 20)
        .max_send_buffer_size(4 * 1024 * 1024)
        .max_header_list_size(16384)
        .handshake(tls)
        .await?;
    let task = tokio::spawn(async move {
        let _ = driver.await;
    });
    Ok(Session::new(
        Sender::H2(sender),
        authority(addr, host)?,
        binding,
        task,
        None,
    ))
}
fn authority(addr: &str, host: &str) -> Result<String> {
    ensure!(
        matches!(ServerName::try_from(host)?, ServerName::DnsName(_)),
        "website DNS name required"
    );
    Ok(format!("{}:{}", host, wire::Target::parse(addr)?.port))
}
async fn h3_connect(node: &Node, settings: &lyris::fec::Settings) -> Result<Session> {
    let addrs = tunnel::resolve_endpoint(&node.addr).await?;
    let mut qc = quinn::ClientConfig::new(Arc::new(
        quinn::crypto::rustls::QuicClientConfig::try_from(public_tls(true)?)?,
    ));
    let mut transport = quinn::TransportConfig::default();
    settings.apply(&mut transport);
    // Pin the MTU for this HTTP transport; path black holes after a larger
    // probe are worse than the small framing overhead at the QUIC minimum.
    transport
        .initial_mtu(H3_INITIAL_MTU)
        .mtu_discovery_config(None);
    qc.transport_config(Arc::new(transport));
    let (conn, ep) = tunnel::race_quic(addrs, |addr| {
        let config = qc.clone();
        async move {
            let bind = if addr.is_ipv4() {
                "0.0.0.0:0"
            } else {
                "[::]:0"
            };
            let Ok(ep) = tunnel::endpoint(bind.parse()?, None) else {
                return Ok(None);
            };
            let pending = ep.connect_with(config, addr, &node.server_name)?;
            match timeout(Duration::from_secs(3), pending).await {
                Ok(Ok(conn)) => Ok(Some((conn, ep))),
                Ok(Err(quinn::ConnectionError::TimedOut)) | Err(_) => Ok(None),
                Ok(Err(err)) => Err(err.into()),
            }
        }
    })
    .await?
    .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::TimedOut))?;
    let mut binding = [0; 32];
    conn.export_keying_material(&mut binding, EXPORT, b"")
        .map_err(|_| anyhow::anyhow!("channel binding"))?;
    let close_conn = conn.clone();
    let (mut driver, sender) = h3::client::new(h3_quinn::Connection::new(conn)).await?;
    let task = tokio::spawn(async move {
        let _ep = ep;
        let _ = futures::future::poll_fn(|cx| driver.poll_close(cx)).await;
    });
    Ok(Session::new(
        Sender::H3(sender),
        authority(&node.addr, &node.server_name)?,
        binding,
        task,
        Some(close_conn),
    ))
}
pub async fn registration(addr: &str, host: &str, token: &str) -> Result<Stream> {
    h2_connect(addr, host)
        .await?
        .request("/enroll", Some(&identity::digest(token)), None)
        .await
}

// Spread concurrent HTTP/2 and HTTP/3 flows across multiple independent
// connections so a single TCP/UDP flow or single mobile CPU core cannot cap
// aggregate throughput on high-RTT links.
fn pool_limit(use_h2: bool, settings: &lyris::fec::Settings) -> usize {
    if settings.window_mib <= 2 {
        return 1;
    }
    if use_h2 {
        if settings.window_mib >= 16 {
            64
        } else if settings.window_mib >= 4 {
            8
        } else {
            1
        }
    } else if settings.window_mib >= 16 {
        3
    } else {
        2
    }
}

pub struct Pool {
    state: Mutex<PoolState>,
    stats: Arc<crate::stats::Stats>,
}

#[derive(Default)]
struct PoolState {
    expanding: tokio::task::JoinSet<Result<Arc<Session>>>,
    sessions: Vec<Arc<Session>>,
    next: usize,
    retry_h3: Option<tokio::time::Instant>,
}
impl PoolState {
    fn use_h2(&self, transport: &str) -> bool {
        transport == "h2"
            || (matches!(transport, "https" | "h3")
                && self
                    .retry_h3
                    .is_some_and(|until| until > tokio::time::Instant::now()))
    }
    fn fallback_h3(&mut self, stats: &crate::stats::Stats) {
        // Count the switch even if the triggering flow has no time to retry.
        stats
            .h3_fallbacks
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.retry_h3 = Some(tokio::time::Instant::now() + Duration::from_secs(15));
        self.sessions.retain(|s| matches!(s.sender, Sender::H2(_)));
        // In-flight pre-warm handshakes were started for H3. Never let one
        // publish an H3 session into the pool after the fallback was chosen.
        self.expanding = tokio::task::JoinSet::new();
    }
}
#[tokio::test]
async fn cooldown_switches_https_and_h3_to_h2_until_network_change() {
    let pool = Pool::new(crate::stats::Stats::new());
    {
        let mut state = pool.state.lock().await;
        state.fallback_h3(&pool.stats);
        assert!(state.use_h2("https"));
        assert!(state.use_h2("h3"));
        assert!(state.use_h2("h2"));
        state.retry_h3 = Some(tokio::time::Instant::now());
        assert!(!state.use_h2("https"));
        assert!(!state.use_h2("h3"));
        state.retry_h3 = Some(tokio::time::Instant::now() + Duration::from_secs(15));
    }
    pool.clear().await;
    assert!(!pool.state.lock().await.use_h2("https"));
}
#[test]
fn web_open_deadline_precedes_caller_setup_timeout() {
    assert!(OPEN_BUDGET < SETUP);
    assert!(H3_ESTABLISH_BUDGET < OPEN_BUDGET);
}
impl Pool {
    pub fn new(stats: Arc<crate::stats::Stats>) -> Self {
        Self {
            state: Mutex::default(),
            stats,
        }
    }
    pub async fn clear(&self) {
        *self.state.lock().await = PoolState::default();
    }
    async fn establish(
        node: &Node,
        settings: &lyris::fec::Settings,
        tls: Arc<rustls::ClientConfig>,
        use_h2: bool,
        deadline: Instant,
    ) -> Result<Arc<Session>> {
        let mut last: Option<anyhow::Error> = None;
        for attempt in 0..2 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let budget = remaining.min(ESTABLISH_ATTEMPT_BUDGET);
            match timeout(
                budget,
                Self::establish_once(node, settings, tls.clone(), use_h2),
            )
            .await
            {
                Ok(Ok(session)) => return Ok(session),
                Ok(Err(err)) => last = Some(err),
                Err(_) => {
                    last = Some(anyhow::Error::new(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "HTTPS session attempt timed out",
                    )))
                }
            }
            if attempt == 0 {
                tracing::debug!("HTTPS session setup failed; retrying on a fresh connection");
            }
        }
        Err(last.unwrap_or_else(|| {
            anyhow::Error::new(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "HTTPS session setup timed out",
            ))
        }))
    }
    async fn establish_once(
        node: &Node,
        settings: &lyris::fec::Settings,
        tls: Arc<rustls::ClientConfig>,
        use_h2: bool,
    ) -> Result<Arc<Session>> {
        let session = if use_h2 {
            h2_connect(&node.addr, &node.server_name).await?
        } else if matches!(node.transport.as_str(), "https" | "h3") {
            h3_connect(node, settings).await?
        } else {
            bail!("unsupported web transport")
        };
        let key = identity::digest(identity::decode(&node.cert)?);
        let stream = session.request("/session", Some(&key), None).await?;
        let mut auth = tokio_rustls::TlsConnector::from(tls)
            .connect(ServerName::try_from(node.server_name.clone())?, stream)
            .await?;
        ensure!(
            auth.get_ref().1.alpn_protocol() == Some(identity::ALPN),
            "device TLS"
        );
        auth.write_all(&session.binding).await?;
        if auth.read_u8().await? != 2 {
            bail!("device denied")
        }
        // The authenticated acknowledgement is final. The peer may already
        // have closed this control stream before our TLS close_notify.
        let _ = auth.shutdown().await;
        Ok(Arc::new(session))
    }
    fn pick(cache: &mut PoolState) -> Arc<Session> {
        let len = cache.sessions.len();
        let start = cache.next % len;
        cache.next = cache.next.wrapping_add(1);
        let best = (0..len)
            .map(|offset| (start + offset) % len)
            .min_by_key(|&i| {
                cache.sessions[i]
                    .active
                    .load(std::sync::atomic::Ordering::Relaxed)
            })
            .unwrap_or(0);
        cache.sessions[best].clone()
    }
    fn spawn_extra(
        cache: &mut PoolState,
        node: &Node,
        settings: &lyris::fec::Settings,
        tls: &Arc<rustls::ClientConfig>,
        use_h2: bool,
        count: usize,
    ) {
        for _ in 0..count {
            let node = node.clone();
            let settings = settings.clone();
            let tls = tls.clone();
            cache.expanding.spawn(async move {
                let deadline = Instant::now() + OPEN_BUDGET;
                let session = timeout_at(
                    deadline,
                    Self::establish(&node, &settings, tls, use_h2, deadline),
                )
                .await??;
                Ok(session)
            });
        }
    }
    async fn session(
        &self,
        node: &Node,
        settings: &lyris::fec::Settings,
        tls: Arc<rustls::ClientConfig>,
        scale: bool,
        deadline: Instant,
    ) -> Result<Arc<Session>> {
        use std::sync::atomic::Ordering::Relaxed;
        let mut cache = self.state.lock().await;
        let want_h2 = cache.use_h2(&node.transport);
        // Only this generation owns these handshakes. Clearing the pool
        // cancels unfinished jobs and drops their unpublished sessions.
        while let Some(done) = cache.expanding.try_join_next() {
            if let Ok(Ok(session)) = done {
                if want_h2 && matches!(session.sender, Sender::H3(_)) {
                    continue;
                }
                cache.sessions.push(session);
            }
        }
        cache.sessions.retain(|s| !s.keepalive.task.is_finished());
        if want_h2 {
            cache.sessions.retain(|s| matches!(s.sender, Sender::H2(_)));
        }
        if cache.sessions.is_empty() {
            cache.expanding = tokio::task::JoinSet::new();
            // Serialize the first handshake. No active connection means a
            // burst of cold flows must not all bypass the pool size limit.
            let session = if want_h2 {
                timeout_at(
                    deadline,
                    Self::establish(node, settings, tls.clone(), true, deadline),
                )
                .await??
            } else if matches!(node.transport.as_str(), "https" | "h3") {
                let h3_deadline = deadline.min(Instant::now() + H3_ESTABLISH_BUDGET);
                let attempt = timeout_at(
                    h3_deadline,
                    Self::establish_once(node, settings, tls.clone(), false),
                )
                .await;
                match attempt {
                    Ok(Ok(session)) => {
                        cache.retry_h3 = None;
                        session
                    }
                    Ok(Err(err)) => {
                        tracing::debug!(%err, "H3 session failed; retrying H2");
                        cache.fallback_h3(&self.stats);
                        timeout_at(
                            deadline,
                            Self::establish(node, settings, tls.clone(), true, deadline),
                        )
                        .await??
                    }
                    Err(_) => {
                        tracing::debug!("H3 session setup timed out; retrying H2");
                        cache.fallback_h3(&self.stats);
                        timeout_at(
                            deadline,
                            Self::establish(node, settings, tls.clone(), true, deadline),
                        )
                        .await??
                    }
                }
            } else {
                timeout_at(
                    deadline,
                    Self::establish(node, settings, tls.clone(), false, deadline),
                )
                .await??
            };
            let is_h2 = matches!(session.sender, Sender::H2(_));
            cache.sessions.push(session.clone());
            // Pre-warm companion connections on real traffic so multi-stream
            // bursts (e.g. speedtests and downloads) immediately fan out across
            // independent TCP/QUIC connections instead of pinning onto one flow.
            if scale {
                let limit = pool_limit(is_h2, settings);
                let warm = (limit - 1).min(if is_h2 {
                    if limit >= 16 { 8 } else { 3 }
                } else {
                    1
                });
                Self::spawn_extra(&mut cache, node, settings, &tls, is_h2, warm);
            }
            return Ok(session);
        }
        let is_h2 = matches!(cache.sessions[0].sender, Sender::H2(_));
        let limit = pool_limit(is_h2, settings);
        // Grow the pool asynchronously up to `limit` under concurrent load.
        if scale
            && cache.sessions.len() + cache.expanding.len() < limit
            && cache.sessions.iter().all(|s| s.active.load(Relaxed) > 0)
        {
            Self::spawn_extra(&mut cache, node, settings, &tls, is_h2, 1);
        }
        Ok(Self::pick(&mut cache))
    }
    pub async fn probe(
        &self,
        node: &Node,
        settings: &lyris::fec::Settings,
        tls: Arc<rustls::ClientConfig>,
    ) -> Result<()> {
        let deadline = Instant::now() + OPEN_BUDGET;
        timeout(SETUP, self.session(node, settings, tls, false, deadline)).await??;
        Ok(())
    }
    pub async fn open(
        &self,
        node: &Node,
        settings: &lyris::fec::Settings,
        tls: Arc<rustls::ClientConfig>,
        req: Request,
    ) -> Result<Stream> {
        enum Flow {
            Opened(Stream),
            Refused(u16),
            Broken(anyhow::Error),
        }
        let start = Instant::now();
        let deadline = start + OPEN_BUDGET;
        let hard_limit = start + FLOW_BUDGET;
        for attempt in 0..2 {
            let session = match timeout_at(
                deadline,
                self.session(node, settings, tls.clone(), true, deadline),
            )
            .await
            {
                Ok(Ok(session)) => session,
                Ok(Err(err)) => {
                    let timed_out = err.is::<tokio::time::error::Elapsed>()
                        || err
                            .downcast_ref::<std::io::Error>()
                            .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut);
                    if timed_out {
                        self.stats
                            .web_session_timeouts
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                    if attempt == 0 && Instant::now() + Duration::from_millis(1500) < deadline {
                        continue;
                    }
                    return Err(err);
                }
                Err(err) => {
                    self.stats
                        .web_session_timeouts
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if attempt == 0 && Instant::now() + Duration::from_millis(1500) < deadline {
                        continue;
                    }
                    return Err(anyhow::Error::from(err));
                }
            };
            // A refusal answers this one request: the destination or the peer's
            // own capacity is the problem, not the shared session. Only a
            // broken or timed-out stream may retire the session, otherwise one
            // unreachable destination forces every concurrent flow to
            // re-handshake behind the pool lock.
            let started = Instant::now();
            let mut waiting_headers = true;
            let header_budget = match session.sender {
                Sender::H2(_) => H2_HEADER_BUDGET,
                Sender::H3(_) => H3_HEADER_BUDGET,
            };
            // Queueing for authentication or recovering a stale connection
            // must not consume the exit's entire eight-second dial budget.
            let flow = match timeout_at(hard_limit, async {
                let mut stream = timeout_at(
                    deadline.min(started + header_budget),
                    session.request("/stream", None, Some(&req)),
                )
                .await??;
                waiting_headers = false;
                let reply: wire::Reply = timeout(OPEN_BUDGET, wire::get(&mut stream)).await??;
                Ok::<(Stream, u16), anyhow::Error>((stream, reply.code))
            })
            .await
            {
                Ok(Ok((stream, 0))) => Flow::Opened(stream),
                Ok(Ok((_, code))) => Flow::Refused(code),
                Ok(Err(err))
                    if err
                        .downcast_ref::<HttpRefused>()
                        .is_some_and(|e| e.0 == 503) =>
                {
                    // Server-side stream capacity is full. The H2/H3 session
                    // itself is healthy; refusing this flow must not retire it.
                    Flow::Refused(503)
                }
                Ok(Err(err)) => Flow::Broken(err),
                Err(err) => {
                    Flow::Broken(anyhow::Error::new(err).context("HTTPS flow setup timed out"))
                }
            };
            match flow {
                Flow::Opened(stream) => return Ok(stream),
                Flow::Refused(code) => return Err(wire::Refused(code).into()),
                Flow::Broken(err) => {
                    if err.is::<tokio::time::error::Elapsed>() {
                        let count = if waiting_headers {
                            &self.stats.web_header_timeouts
                        } else {
                            &self.stats.web_reply_timeouts
                        };
                        count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                    // Retire a dead session. A still-running H2 driver whose
                    // single stream failed keeps serving other flows.
                    let alive = !session.keepalive.task.is_finished();
                    let is_h3 = matches!(session.sender, Sender::H3(_));
                    if is_h3 && matches!(node.transport.as_str(), "https" | "h3") {
                        // A reachable QUIC handshake can still deliver unusable
                        // DNS or application streams. Retire H3 for this
                        // generation and retry over a clean H2 session.
                        if attempt == 0 {
                            let mut cache = self.state.lock().await;
                            // A concurrent error or network change may already
                            // have retired this session and started a new pool.
                            if cache.sessions.iter().any(|s| Arc::ptr_eq(s, &session)) {
                                cache.fallback_h3(&self.stats);
                            }
                            drop(cache);
                            if Instant::now() < deadline {
                                continue;
                            }
                        }
                    }
                    // TCP can stay ESTABLISHED for minutes after a silent
                    // path failure. Discard unresponsive pooled H2 connections
                    // from selection, preserving concurrent successes and live
                    // streams. Never retry a destination failure or payload.
                    let silent = waiting_headers && err.is::<tokio::time::error::Elapsed>();
                    if !is_h3 && waiting_headers && (silent || !alive) && !err.is::<HttpRefused>() {
                        let mut cache = self.state.lock().await;
                        if cache.sessions.iter().any(|s| Arc::ptr_eq(s, &session)) {
                            cache.sessions.retain(|s| {
                                !Arc::ptr_eq(s, &session)
                                    && (!silent
                                        || s.active.load(std::sync::atomic::Ordering::Relaxed) != 0
                                        || *s.last_headers.lock().unwrap() >= started)
                            });
                            if silent {
                                cache.expanding = tokio::task::JoinSet::new();
                            }
                        }
                        drop(cache);
                        if attempt == 0 && Instant::now() < deadline {
                            continue;
                        }
                    }
                    if !alive {
                        let mut cache = self.state.lock().await;
                        cache.sessions.retain(|s| !Arc::ptr_eq(s, &session));
                    }
                    return Err(err);
                }
            }
        }
        unreachable!()
    }
}

#[tokio::test]
async fn authenticated_flow_sends_control_before_headers_and_checks_status() -> Result<()> {
    use anyhow::Context;
    let (client, server) = tokio::io::duplex(8192);
    let (sender, driver) = h2::client::handshake(client).await?;
    let session = Session::new(
        Sender::H2(sender),
        "vpn.test".into(),
        [0; 32],
        tokio::spawn(async move {
            let _ = driver.await;
        }),
        None,
    );
    let server = tokio::spawn(async move {
        let mut h2 = h2::server::handshake(server).await?;
        let (req, mut respond) = h2.accept().await.context("missing POST")??;
        assert_eq!(req.uri().path(), "/stream");
        let mut body = req.into_body();
        let response = async {
            let frame = body.data().await.context("missing DATA")??;
            let req: Request = wire::get(&mut frame.as_ref()).await?;
            assert!(matches!(req, Request::Dns { hops: 0 }));
            respond.send_response(http::Response::builder().status(403).body(())?, true)?;
            Ok::<_, anyhow::Error>(())
        };
        tokio::select! {
            _=h2.accept()=>bail!("connection closed early"),
            result=response=>result?,
        }
        let _ = h2.accept().await;
        Ok::<_, anyhow::Error>(())
    });
    let request = Request::Dns { hops: 0 };
    let open = session.request("/stream", None, Some(&request));
    let err = timeout(Duration::from_secs(2), open)
        .await?
        .err()
        .context("accepted refusal")?;
    assert_eq!(err.downcast_ref::<HttpRefused>().map(|e| e.0), Some(403));
    assert_eq!(session.active.load(std::sync::atomic::Ordering::Relaxed), 0);
    drop(session);
    server.await??;
    Ok(())
}

#[tokio::test]
async fn idle_h2_writer_leaves_connection_credit_for_its_neighbor() -> Result<()> {
    use anyhow::Context;
    // Default 65535-byte connection window, no WINDOW_UPDATE. A single
    // one-byte write used to reserve the entire remaining window.
    let (client, server) = tokio::io::duplex(8192);
    let (sender, driver) = h2::client::handshake(client).await?;
    let client_task = tokio::spawn(driver);
    let server_task = tokio::spawn(async move {
        let mut h2 = h2::server::handshake(server).await?;
        let mut streams = Vec::new();
        while let Some(next) = h2.accept().await {
            let (req, mut respond) = next?;
            let tx = respond.send_response(http::Response::new(()), false)?;
            streams.push((req, tx));
        }
        Ok::<_, anyhow::Error>(())
    });
    timeout(Duration::from_secs(2), async {
        let mut held = Vec::new();
        for _ in 0..2 {
            let mut s = sender.clone().ready().await?;
            let req = http::Request::post("https://vpn.test/stream").body(())?;
            let (response, tx) = s.send_request(req, false)?;
            let mut pipe = h2_pipe(tx, response.await?.into_body());
            pipe.write_all(b"x").await?;
            held.push(pipe);
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("idle stream starved adjacent writer")??;
    client_task.abort();
    server_task.abort();
    Ok(())
}
