//! HTTP/2 and HTTP/3 transport. A pool owns exactly one origin and device.
//! TLS exporter binding prevents a TLS-terminating intermediary from carrying
//! an authenticated control stream onto a different HTTP connection.
use crate::{
    config::Node,
    identity,
    tunnel::{self, SETUP},
    wire::{self, Request, Stream},
};
use anyhow::{Context, Result, bail, ensure};
use bytes::{Buf, Bytes, BytesMut};
use rustls::pki_types::{CertificateDer, ServerName, pem::PemObject};
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::Mutex,
    time::timeout,
};

pub const EXPORT: &[u8] = b"EXPORTER-Channel-Binding";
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
struct Body {
    io: tokio::io::DuplexStream,
    read: Receive,
    _cancel: tokio::sync::oneshot::Sender<()>,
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
// separate so a queued control frame cannot pin an entire 64 KiB slab.
async fn next_chunk(
    r: &mut (impl tokio::io::AsyncRead + Unpin),
    buf: &mut BytesMut,
) -> Result<Bytes> {
    if buf.capacity() < 8192 {
        *buf = BytesMut::with_capacity(65536);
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

// Grant credit only for bytes actually consumed by the application.
pub fn h2_pipe(mut tx: h2::SendStream<Bytes>, mut rx: h2::RecvStream) -> Stream {
    let (mut r, app) = tokio::io::duplex(256 * 1024);
    let (drop_tx, cancel) = tokio::sync::oneshot::channel();
    let mut pending = Bytes::new();
    let read: Receive = Box::new(move |cx, buf| {
        while pending.is_empty() {
            match std::task::ready!(rx.poll_data(cx)) {
                Some(Ok(data)) => pending = data,
                Some(Err(e)) => return Poll::Ready(Err(io::Error::other(e))),
                None => return Poll::Ready(Ok(())),
            }
        }
        let n = consume(&mut pending, buf);
        rx.flow_control()
            .release_capacity(n)
            .map_err(io::Error::other)?;
        Poll::Ready(Ok(()))
    });
    tokio::spawn(async move {
        let output = async {
            let mut buf = BytesMut::new();
            loop {
                let mut data = next_chunk(&mut r, &mut buf).await?;
                if data.is_empty() {
                    tx.send_data(Bytes::new(), true)?;
                    break;
                }
                while !data.is_empty() {
                    tx.reserve_capacity(data.len());
                    let n = futures::future::poll_fn(|cx| tx.poll_capacity(cx))
                        .await
                        .context("HTTP stream ended")??;
                    if n > 0 {
                        tx.send_data(data.split_to(data.len().min(n)), false)?
                    }
                }
            }
            Ok::<_, anyhow::Error>(())
        };
        drain(output, cancel).await;
    });
    Box::new(Body {
        io: app,
        read,
        _cancel: drop_tx,
    })
}

// h3 has separate request-stream types on the two sides.
macro_rules! pipe {
    ($func:ident,$side:ident) => {
        pub fn $func(
            stream: h3::$side::RequestStream<h3_quinn::BidiStream<Bytes>, Bytes>,
        ) -> Stream {
            let (mut tx, mut rx) = stream.split();
            let (mut r, app) = tokio::io::duplex(256 * 1024);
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
            })
        }
    };
}
pipe!(h3_client, client);
pipe!(h3_server, server);

#[derive(Clone)]
enum Sender {
    H2(h2::client::SendRequest<Bytes>),
    H3(h3::client::SendRequest<h3_quinn::OpenStreams, Bytes>),
}
struct Session {
    origin: String,
    sender: Sender,
    binding: [u8; 32],
    task: tokio::task::JoinHandle<()>,
}
impl Session {
    async fn request(&self, path: &str, key: Option<&str>) -> Result<Stream> {
        let mut builder = http::Request::post(format!("https://{}{path}", self.origin))
            .header(http::header::CONTENT_TYPE, "application/octet-stream")
            .header(http::header::ACCEPT, "*/*");
        if let Some(key) = key {
            let mut value = http::HeaderValue::from_str(&format!("Bearer {key}"))?;
            value.set_sensitive(true);
            builder = builder.header(http::header::AUTHORIZATION, value);
        }
        match self.sender.clone() {
            Sender::H2(s) => {
                let mut sender = s.ready().await?;
                let (resp, tx) =
                    sender.send_request(builder.version(http::Version::HTTP_2).body(())?, false)?;
                let resp = resp.await?;
                ensure!(resp.status() == 200, "HTTP request refused");
                Ok(h2_pipe(tx, resp.into_body()))
            }
            Sender::H3(mut sender) => {
                let mut stream = sender
                    .send_request(builder.version(http::Version::HTTP_3).body(())?)
                    .await?;
                ensure!(
                    stream.recv_response().await?.status() == 200,
                    "HTTP/3 request refused"
                );
                Ok(h3_client(stream))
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
        .max_frame_size(65536)
        .initial_connection_window_size(24 << 20)
        .max_header_list_size(16384)
        .handshake(tls)
        .await?;
    let task = tokio::spawn(async move {
        let _ = driver.await;
    });
    Ok(Session {
        sender: Sender::H2(sender),
        origin: authority(addr, host)?,
        binding,
        task,
    })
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
    let (mut driver, sender) = h3::client::new(h3_quinn::Connection::new(conn)).await?;
    let task = tokio::spawn(async move {
        let _ep = ep;
        let _ = futures::future::poll_fn(|cx| driver.poll_close(cx)).await;
    });
    Ok(Session {
        origin: authority(&node.addr, &node.server_name)?,
        sender: Sender::H3(sender),
        binding,
        task,
    })
}
pub async fn registration(addr: &str, host: &str, token: &str) -> Result<Stream> {
    h2_connect(addr, host)
        .await?
        .request("/enroll", Some(&identity::digest(token)))
        .await
}
#[derive(Default)]
pub struct Pool(Mutex<PoolState>);

#[derive(Default)]
struct PoolState {
    session: Option<Arc<Session>>,
    retry_h3: Option<tokio::time::Instant>,
}
impl PoolState {
    fn use_h2(&self, transport: &str) -> bool {
        transport == "h2"
            || (transport == "https"
                && self
                    .retry_h3
                    .is_some_and(|until| until > tokio::time::Instant::now()))
    }
}
#[tokio::test]
async fn cooldown_only_affects_auto_transport_until_network_change() {
    let pool = Pool::default();
    {
        let mut state = pool.0.lock().await;
        state.retry_h3 = Some(tokio::time::Instant::now() + Duration::from_secs(15));
        assert!(state.use_h2("https"));
        assert!(!state.use_h2("h3"));
        state.retry_h3 = Some(tokio::time::Instant::now());
        assert!(!state.use_h2("https"));
        state.retry_h3 = Some(tokio::time::Instant::now() + Duration::from_secs(15));
    }
    pool.clear().await;
    assert!(!pool.0.lock().await.use_h2("https"));
}
impl Pool {
    pub async fn clear(&self) {
        *self.0.lock().await = PoolState::default();
    }
    async fn session(
        &self,
        node: &Node,
        settings: &lyris::fec::Settings,
        tls: Arc<rustls::ClientConfig>,
    ) -> Result<Arc<Session>> {
        let mut cache = self.0.lock().await;
        if let Some(s) = cache.session.as_ref().filter(|s| !s.task.is_finished()) {
            return Ok(s.clone());
        }
        let session = if cache.use_h2(&node.transport) {
            h2_connect(&node.addr, &node.server_name).await?
        } else {
            match h3_connect(node, settings).await {
                Ok(s) => s,
                Err(e)
                    if node.transport == "https"
                        && e.downcast_ref::<std::io::Error>()
                            .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut) =>
                {
                    cache.retry_h3 = Some(tokio::time::Instant::now() + Duration::from_secs(15));
                    h2_connect(&node.addr, &node.server_name).await?
                }
                Err(e) => return Err(e),
            }
        };
        let key = identity::digest(identity::decode(&node.cert)?);
        let stream = session.request("/session", Some(&key)).await?;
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
        auth.shutdown().await?;
        let s = Arc::new(session);
        cache.session = Some(s.clone());
        Ok(s)
    }
    pub async fn probe(
        &self,
        node: &Node,
        settings: &lyris::fec::Settings,
        tls: Arc<rustls::ClientConfig>,
    ) -> Result<()> {
        timeout(SETUP, self.session(node, settings, tls)).await??;
        Ok(())
    }
    pub async fn open(
        &self,
        node: &Node,
        settings: &lyris::fec::Settings,
        tls: Arc<rustls::ClientConfig>,
        req: Request,
    ) -> Result<Stream> {
        let session = timeout(SETUP, self.session(node, settings, tls)).await??;

        let result = async {
            let mut stream = session.request("/stream", None).await?;
            wire::request(&mut stream, req).await?;
            Ok(stream)
        }
        .await;
        if result.is_err() && session.task.is_finished() {
            let mut cache = self.0.lock().await;
            if cache
                .session
                .as_ref()
                .is_some_and(|s| Arc::ptr_eq(s, &session))
            {
                cache.session = None;
            }
        }
        result
    }
}
