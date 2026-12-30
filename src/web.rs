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
use bytes::{Buf, Bytes};
use rustls::pki_types::{CertificateDer, ServerName, pem::PemObject};
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::Mutex,
    time::timeout,
};

pub const EXPORT: &[u8] = b"EXPORTER-Channel-Binding";
pub fn selected(node: &Node) -> bool {
    matches!(node.transport.as_str(), "h2" | "h3" | "https")
}

// Dropping the application side cancels pending reads even if the peer
// never sends FIN. Give pending writes a bounded opportunity to drain.
struct Body {
    io: tokio::io::DuplexStream,
    _cancel: tokio::sync::oneshot::Sender<()>,
}
use std::{
    io,
    pin::Pin,
    task::{Context as Cx, Poll},
};
impl tokio::io::AsyncRead for Body {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Cx<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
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
async fn pump(
    input: impl Future<Output = Result<()>>,
    output: impl Future<Output = Result<()>>,
    cancel: tokio::sync::oneshot::Receiver<()>,
) {
    tokio::pin!(output, input, cancel);
    tokio::select! {
        _=&mut cancel=>{let _=timeout(SETUP,output).await;}
        result=&mut input=>{if result.is_ok(){tokio::select!{_=&mut output=>{},_=cancel=>{let _=timeout(SETUP,output).await;}}}}
        result=&mut output=>{if result.is_ok(){tokio::select!{_=input=>{},_=cancel=>{}}}}
    }
}

// Don't release receive credit until the pipe has actually accepted the bytes.
pub fn h2_pipe(mut tx: h2::SendStream<Bytes>, mut rx: h2::RecvStream) -> Stream {
    let (app, io) = tokio::io::duplex(256 * 1024);
    let (drop_tx, cancel) = tokio::sync::oneshot::channel();
    let (mut r, mut w) = tokio::io::split(io);
    tokio::spawn(async move {
        let input = async {
            while let Some(data) = rx.data().await {
                let data = data?;
                w.write_all(&data).await?;
                rx.flow_control().release_capacity(data.len())?;
            }
            w.shutdown().await?;
            Ok::<_, anyhow::Error>(())
        };
        let output = async {
            let mut buf = vec![0; 65536];
            loop {
                let n = r.read(&mut buf).await?;
                if n == 0 {
                    tx.send_data(Bytes::new(), true)?;
                    break;
                }
                let mut data = Bytes::copy_from_slice(&buf[..n]);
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
        pump(input, output, cancel).await;
    });
    Box::new(Body {
        io: app,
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
            let (app, io) = tokio::io::duplex(256 * 1024);
            let (drop_tx, cancel) = tokio::sync::oneshot::channel();
            let (mut r, mut w) = tokio::io::split(io);
            tokio::spawn(async move {
                let input = async {
                    while let Some(mut data) = rx.recv_data().await? {
                        while data.has_remaining() {
                            let len = data.chunk().len();
                            w.write_all(data.chunk()).await?;
                            data.advance(len);
                        }
                    }
                    w.shutdown().await?;
                    Ok::<_, anyhow::Error>(())
                };
                let output = async {
                    let mut buf = vec![0; 65536];
                    loop {
                        let n = r.read(&mut buf).await?;
                        if n == 0 {
                            tx.finish().await?;
                            break;
                        }
                        tx.send_data(Bytes::copy_from_slice(&buf[..n])).await?;
                    }
                    Ok::<_, anyhow::Error>(())
                };
                pump(input, output, cancel).await;
            });
            Box::new(Body {
                io: app,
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
    let tcp = TcpStream::connect(addrs.as_slice()).await?;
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
        .initial_window_size(8 << 20)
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
    let addr = tunnel::resolve_endpoint(&node.addr)
        .await?
        .into_iter()
        .next()
        .context("no address")?;
    let mut ep = tunnel::endpoint(
        if addr.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        }
        .parse()?,
        None,
    )?;
    let mut qc = quinn::ClientConfig::new(Arc::new(
        quinn::crypto::rustls::QuicClientConfig::try_from(public_tls(true)?)?,
    ));
    let mut transport = quinn::TransportConfig::default();
    settings.apply(&mut transport);
    qc.transport_config(Arc::new(transport));
    ep.set_default_client_config(qc);
    let conn = timeout(Duration::from_secs(3), ep.connect(addr, &node.server_name)?)
        .await
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::TimedOut))??;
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
pub struct Pool(Mutex<Option<Arc<Session>>>);
impl Pool {
    pub async fn clear(&self) {
        self.0.lock().await.take();
    }
    async fn session(
        &self,
        node: &Node,
        settings: &lyris::fec::Settings,
        tls: Arc<rustls::ClientConfig>,
    ) -> Result<Arc<Session>> {
        let mut cache = self.0.lock().await;
        if let Some(s) = cache.as_ref().filter(|s| !s.task.is_finished()) {
            return Ok(s.clone());
        }
        let session = if node.transport == "h2" {
            h2_connect(&node.addr, &node.server_name).await?
        } else {
            match h3_connect(node, settings).await {
                Ok(s) => s,
                Err(e)
                    if node.transport == "https"
                        && e.downcast_ref::<std::io::Error>()
                            .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut) =>
                {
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
        *cache = Some(s.clone());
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
            self.clear().await;
        }
        result
    }
}
