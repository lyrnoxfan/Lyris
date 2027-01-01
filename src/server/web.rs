//! Direct HTTPS termination. Authorization belongs to a physical TLS connection,
//! never an IP address, client-supplied session ID, or shared upstream pool.
use super::*;
use crate::web::{EXPORT, H3_INITIAL_MTU, h2_pipe, h3_server};
use bytes::{Buf, Bytes};
use rustls::{
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
};
use std::{fs, os::unix::fs::PermissionsExt, sync::OnceLock};

type State = watch::Receiver<Arc<Service>>;
type Tls = Arc<rustls::ServerConfig>;

/// Serve the site certificate only when the TLS ClientHello SNI matches the
/// configured domain. Bare-IP scans and wrong-SNI active probes fail the
/// handshake without learning the domain or certificate.
#[derive(Debug)]
struct StrictSni {
    domain: String,
    cert: Arc<CertifiedKey>,
}

impl ResolvesServerCert for StrictSni {
    fn resolve(&self, client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let sni = client_hello.server_name()?;
        if sni.eq_ignore_ascii_case(&self.domain) {
            Some(self.cert.clone())
        } else {
            None
        }
    }
}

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

pub(super) fn configs(
    web: &config::Web,
    settings: &Settings,
    max_connections: usize,
) -> Result<(quinn::ServerConfig, Tls, Tls)> {
    ensure!(
        matches!(
            rustls::pki_types::ServerName::try_from(web.domain.as_str())?,
            rustls::pki_types::ServerName::DnsName(_)
        ),
        "site needs DNS name"
    );
    ensure!(
        fs::metadata(&web.private_key)?.permissions().mode() & 0o077 == 0,
        "web key permissions"
    );
    let certs =
        CertificateDer::pem_file_iter(&web.chain)?.collect::<std::result::Result<Vec<_>, _>>()?;
    rustls::client::verify_server_name(
        &rustls::server::ParsedCertificate::try_from(certs.first().context("empty chain")?)?,
        &rustls::pki_types::ServerName::try_from(web.domain.as_str())?,
    )?;
    let key = PrivateKeyDer::from_pem_file(&web.private_key)?;
    let provider = lyris::crypto_provider();
    let signing_key = provider.key_provider.load_private_key(key)?;
    let certified = CertifiedKey::new(certs, signing_key);
    certified.keys_match()?;
    let resolver = Arc::new(StrictSni {
        domain: web.domain.clone(),
        cert: Arc::new(certified),
    });
    let mut tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_cert_resolver(resolver);
    tls.max_early_data_size = 0;
    tls.alpn_protocols = vec![b"h3".to_vec()];
    let mut qc = quinn::ServerConfig::with_crypto(Arc::new(
        quinn::crypto::rustls::QuicServerConfig::try_from(tls.clone())?,
    ));
    let mut t = quinn::TransportConfig::default();
    settings.apply(&mut t);
    t.initial_mtu(H3_INITIAL_MTU).mtu_discovery_config(None);
    t.max_concurrent_bidi_streams((max_connections.clamp(1, 65536) as u32).into());
    qc.transport_config(Arc::new(t));
    tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let tls = Arc::new(tls);
    Ok((qc, tls.clone(), tls))
}
pub(super) fn index(web: &config::Web) -> Result<Bytes> {
    let md = fs::metadata(&web.index)?;
    ensure!(
        md.is_file() && (1..=32768).contains(&md.len()),
        "expected 1..32768 byte index"
    );
    let html = fs::read(&web.index)?;
    ensure!(
        std::str::from_utf8(&html)?.trim_start().starts_with('<'),
        "expected HTML"
    );
    Ok(Bytes::from(html))
}

const ROBOTS_TXT: &[u8] = b"User-agent: *\nDisallow:\n";

struct Session {
    state: State,
    binding: [u8; 32],
    account: OnceLock<String>,
}
enum Action {
    Page(u16, &'static str, Bytes),
    Enroll(String),
    Auth(String),
    Flow(String),
}
impl Session {
    fn route<T>(&self, req: &http::Request<T>) -> Action {
        let svc = self.state.borrow();
        let missing = || Action::Page(404, "text/plain", Bytes::from_static(b"Not Found\n"));
        let web = svc.cfg.web.as_ref().unwrap();
        if !req
            .uri()
            .host()
            .is_some_and(|host| host.eq_ignore_ascii_case(&web.domain))
        {
            return missing();
        }
        if matches!(req.method(), &http::Method::GET | &http::Method::HEAD) {
            let head = req.method() == http::Method::HEAD;
            return match req.uri().path() {
                "/" => Action::Page(
                    200,
                    "text/html; charset=utf-8",
                    if head {
                        Bytes::new()
                    } else {
                        svc.index.clone()
                    },
                ),
                "/robots.txt" => Action::Page(
                    200,
                    "text/plain; charset=utf-8",
                    if head {
                        Bytes::new()
                    } else {
                        Bytes::from_static(ROBOTS_TXT)
                    },
                ),
                "/favicon.ico" => Action::Page(204, "image/x-icon", Bytes::new()),
                _ => missing(),
            };
        }
        if req.method() != http::Method::POST {
            return missing();
        }
        let id = req
            .headers()
            .get(http::header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("");
        match req.uri().path() {
            "/session" if self.account.get().is_none() && svc.accounts.contains_key(id) => {
                Action::Auth(id.into())
            }
            "/stream" => match self.account.get() {
                Some(id) => Action::Flow(id.clone()),
                None => missing(),
            },
            "/enroll"
                if svc.cfg.registration != config::Registration::Off
                    && svc
                        .cfg
                        .invites
                        .as_ref()
                        .is_some_and(|dir| identity::active_grant(dir, id)) =>
            {
                Action::Enroll(id.into())
            }
            _ => missing(),
        }
    }
    async fn dispatch(&self, action: Action, io: Stream) -> Result<()> {
        let svc = self.state.borrow().clone();
        if let Action::Flow(id) = action {
            let acct = svc.accounts.get(&id).context("device revoked")?.clone();
            return svc.process(io, None, acct).await;
        }
        timeout(SETUP, async {
            let enroll = matches!(action, Action::Enroll(_));
            let tls = identity::server_tls(&svc.cfg, enroll)?;
            let mut inner = tokio_rustls::TlsAcceptor::from(Arc::new(tls))
                .accept(io)
                .await?;
            match action {
                Action::Auth(id) => {
                    ensure!(
                        inner.get_ref().1.alpn_protocol() == Some(identity::ALPN),
                        "device TLS protocol"
                    );
                    let certs = inner.get_ref().1.peer_certificates().context("identity")?;
                    svc.auth(certs)?;
                    ensure!(
                        ct_eq(identity::digest(&certs[0]).as_bytes(), id.as_bytes()),
                        "wrong identity"
                    );
                    let mut binding = [0; 32];
                    inner.read_exact(&mut binding).await?;
                    ensure!(ct_eq(&binding, &self.binding), "channel mismatch");
                    self.account
                        .set(id)
                        .map_err(|_| anyhow::anyhow!("duplicate auth"))?;
                    inner.write_u8(2).await?;
                }
                Action::Enroll(hint) => {
                    ensure!(
                        inner.get_ref().1.alpn_protocol() == Some(identity::ENROLL),
                        "enrollment protocol"
                    );
                    let token = wire::read(&mut inner, 64).await?;
                    ensure!(
                        ct_eq(identity::digest(&token).as_bytes(), hint.as_bytes()),
                        "wrong grant"
                    );
                    let dir = identity::registration(&svc.cfg).context("closed")?;
                    let node = identity::redeem(dir, std::str::from_utf8(&token)?)?;
                    ensure!(
                        svc.accounts
                            .contains_key(&identity::digest(identity::decode(&node.cert)?)),
                        "inactive grant"
                    );
                    wire::send(&mut inner, &node).await?;
                }
                _ => bail!("invalid route"),
            }
            inner.shutdown().await?;
            Ok(())
        })
        .await?
    }
}
impl Action {
    fn response(&self) -> Result<http::Response<()>> {
        let (code, mime, cache) = match self {
            Action::Page(200, mime, _) => (200, *mime, "public, max-age=300"),
            Action::Page(code, mime, _) => (*code, *mime, "no-store"),
            _ => (200, "application/octet-stream", "no-store"),
        };
        let mut builder = http::Response::builder()
            .status(code)
            .header("cache-control", cache)
            .header("x-content-type-options", "nosniff")
            .header("referrer-policy", "no-referrer");
        if code != 204 {
            builder = builder.header("content-type", mime);
        }
        Ok(builder.body(())?)
    }
}

fn http1_host_matches(raw_headers: &[u8], domain: &str) -> bool {
    let Ok(text) = std::str::from_utf8(raw_headers) else {
        return false;
    };
    for line in text.split("\r\n").skip(1) {
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("host")
        {
            let host = value.trim();
            let host = host.split_once(':').map_or(host, |(h, _)| h);
            return host.eq_ignore_ascii_case(domain);
        }
    }
    false
}

pub(super) async fn tcp(sock: TcpStream, tls: Tls, state: State) -> Result<()> {
    let max_tasks = state.borrow().cfg.max_connections.clamp(1, 65536) as u32;
    crate::tunnel::tune_tcp_stream(&sock)?;
    crate::tunnel::tune_tcp_buffers(&sock);
    let mut io = timeout(SETUP, tokio_rustls::TlsAcceptor::from(tls).accept(sock)).await??;
    if io.get_ref().1.alpn_protocol() != Some(b"h2") {
        // Small static HTTP/1.1 site. No proxy operations on this path.
        return timeout(SETUP, async {
            let mut req = Vec::new();
            let mut buf = [0; 1024];
            while !req.windows(4).any(|x| x == b"\r\n\r\n") {
                let n = io.read(&mut buf).await?;
                ensure!(n > 0 && req.len() + n <= 16384, "request length");
                req.extend(&buf[..n]);
            }
            let line = req.split(|b| *b == 13).next().unwrap_or_default();
            let svc = state.borrow().clone();
            let domain = &svc.cfg.web.as_ref().unwrap().domain;
            let valid_host = http1_host_matches(&req, domain);
            let head = line.starts_with(b"HEAD ");
            let (status, mime, cache, body) = if valid_host
                && matches!(line, b"GET / HTTP/1.1" | b"HEAD / HTTP/1.1")
            {
                (
                    "200 OK",
                    "text/html; charset=utf-8",
                    "public, max-age=300",
                    svc.index.clone(),
                )
            } else if valid_host
                && matches!(
                    line,
                    b"GET /robots.txt HTTP/1.1" | b"HEAD /robots.txt HTTP/1.1"
                )
            {
                (
                    "200 OK",
                    "text/plain; charset=utf-8",
                    "public, max-age=300",
                    Bytes::from_static(ROBOTS_TXT),
                )
            } else if valid_host
                && matches!(
                    line,
                    b"GET /favicon.ico HTTP/1.1" | b"HEAD /favicon.ico HTTP/1.1"
                )
            {
                ("204 No Content", "", "public, max-age=300", Bytes::new())
            } else {
                (
                    "404 Not Found",
                    "text/plain",
                    "no-store",
                    Bytes::from_static(b"Not Found\n"),
                )
            };
            let mut hdr = format!(
                "HTTP/1.1 {status}\r\nConnection: close\r\nCache-Control: {cache}\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n"
            );
            if !mime.is_empty() {
                hdr.push_str(&format!(
                    "Content-Type: {mime}\r\nContent-Length: {}\r\n",
                    body.len()
                ));
            }
            hdr.push_str("\r\n");
            io.write_all(hdr.as_bytes()).await?;
            if !head && !body.is_empty() {
                io.write_all(&body).await?;
            }
            io.shutdown().await?;
            Ok(())
        })
        .await?;
    }
    let binding = io
        .get_ref()
        .1
        .export_keying_material([0; 32], EXPORT, Some(&[]))?;
    let session = Arc::new(Session {
        state,
        binding,
        account: OnceLock::new(),
    });
    let mut h2 = timeout(
        SETUP,
        h2::server::Builder::new()
            .max_concurrent_streams(max_tasks)
            .max_header_list_size(16384)
            .initial_window_size(crate::web::H2_STREAM_WINDOW)
            .max_frame_size(256 * 1024)
            .initial_connection_window_size(crate::web::H2_CONNECTION_WINDOW)
            .max_send_buffer_size(4 * 1024 * 1024)
            .handshake(io),
    )
    .await??;
    let mut tasks = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            Some(done)=tasks.join_next()=>{
                if let Ok(Err(err)) = done {
                    tracing::debug!(%err, "HTTP/2 web task ended");
                }
            },
            incoming=h2.accept()=>{
                let Some((req,mut respond))=incoming.transpose()? else{break};
                if tasks.len()>=max_tasks as usize{
                    if let Ok(resp)=http::Response::builder().status(http::StatusCode::SERVICE_UNAVAILABLE).body(()){
                        let _=respond.send_response(resp,true);
                    }
                    continue
                }
                let s=session.clone();
                tasks.spawn(async move{
                    let action=s.route(&req);
                    let response=action.response()?;
                    if let Action::Page(_,_,body)=action{
                        if body.is_empty(){
                            respond.send_response(response,true)?;
                        }else{
                            let mut tx=respond.send_response(response,false)?;
                            tx.send_data(body,true)?;
                        }
                        return Ok(())
                    }
                    let tx=respond.send_response(response,false)?;
                    s.dispatch(action,h2_pipe(tx,req.into_body())).await
                });
            }
            _=tokio::time::sleep(IDLE), if tasks.is_empty()=>break,
        }
    }
    Ok(())
}
pub(super) async fn quic(inc: quinn::Incoming, state: State) -> Result<()> {
    let c = timeout(SETUP, inc).await??;
    let mut binding = [0; 32];
    c.export_keying_material(&mut binding, EXPORT, b"")
        .map_err(|_| anyhow::anyhow!("channel binding"))?;
    let session = Arc::new(Session {
        state,
        binding,
        account: OnceLock::new(),
    });
    let mut conn = h3::server::builder()
        .max_field_section_size(16384)
        .build(h3_quinn::Connection::new(c))
        .await?;
    let mut tasks = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            Some(done)=tasks.join_next()=>{
                if let Ok(Err(err)) = done {
                    tracing::debug!(%err, "HTTP/3 web task ended");
                }
            },
            incoming=conn.accept()=>{
                let Some(resolver)=incoming? else{break};
                let s=session.clone();
                tasks.spawn(async move{
                    let(req,mut stream)=timeout(SETUP,resolver.resolve_request()).await??;
                    let action=s.route(&req);
                    stream.send_response(action.response()?).await?;
                    if let Action::Page(_,_,body)=action{
                        if !body.is_empty(){
                            stream.send_data(body).await?;
                        }
                        stream.finish().await?;
                        // Dropping QUIC's receive half immediately can race a
                        // small POST body and cause an early STOP_SENDING.
                        // Never buffer uploads or hold a stream indefinitely.
                        let _ = timeout(Duration::from_secs(2), async {
                            let mut left = 16384;
                            while let Ok(Some(chunk)) = stream.recv_data().await {
                                if chunk.remaining() >= left { break; }
                                left -= chunk.remaining();
                            }
                        }).await;
                        return Ok(())
                    }
                    s.dispatch(action,h3_server(stream)).await
                });
            }
        }
    }
    Ok(())
}
