//! Each upstream owns an explicit path. No implicit proxy environment,
//! redirection or host lookup is used to bootstrap encrypted resolvers.
use super::{DnsRelay, DnsServer, lock, reply};
use anyhow::{Context, Result, bail, ensure};
use hickory_proto::{
    op::Message,
    rr::{
        RData, Record, RecordType,
        rdata::{A, AAAA},
    },
};
use reqwest::{
    Client, Url,
    header::{ACCEPT, CONTENT_TYPE},
};
use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, ServerName, pem::PemObject},
};
use std::{
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpStream, UdpSocket, lookup_host},
};
use tokio_rustls::TlsConnector;

pub enum Endpoint {
    System,
    Relay(String),
    Udp {
        peer: SocketAddr,
        via: Option<String>,
    },
    Tcp {
        peer: SocketAddr,
        via: Option<String>,
    },
    Tls {
        peer: SocketAddr,
        name: ServerName<'static>,
        config: Arc<ClientConfig>,
        via: Option<String>,
    },
    Https(Box<Http>),
}

pub struct Http {
    url: Url,
    peer: SocketAddr,
    config: ClientConfig,
    client: Mutex<Option<Client>>,
    via: Option<String>,
}

fn validate_via(via: &str) -> Result<()> {
    ensure!(
        !via.is_empty()
            && via.len() <= 128
            && !via.contains(['/', '?', '#', '@'])
            && !matches!(via, "direct" | "block"),
        "invalid DNS relay name"
    );
    Ok(())
}

fn tls_config(pem: Option<&str>) -> Result<ClientConfig> {
    let roots = if let Some(pem) = pem {
        ensure!(pem.len() <= 16384, "oversized DNS trust anchor");
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from_pem_slice(pem.as_bytes())?)?;
        roots
    } else {
        RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned())
    };
    Ok(
        ClientConfig::builder_with_provider(crate::crypto_provider())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_root_certificates(roots)
            .with_no_client_auth(),
    )
}

impl Endpoint {
    pub fn new(server: &DnsServer) -> Result<Self> {
        let addr = server.address.as_str();
        let via = server.via.as_deref();
        if let Some(via) = via {
            validate_via(via)?;
        }
        if !addr.starts_with("tls://") && !addr.starts_with("https://") {
            ensure!(
                server.bootstrap.is_none() && server.ca_pem.is_none(),
                "bootstrap and ca_pem require TLS"
            );
        }
        if addr == "system" {
            ensure!(via.is_none(), "system DNS cannot use via");
            return Ok(Self::System);
        }
        if let Some(relay_via) = addr.strip_prefix("lyris://") {
            ensure!(via.is_none(), "lyris:// DNS cannot combine with via");
            validate_via(relay_via)?;
            return Ok(Self::Relay(relay_via.to_owned()));
        }
        let url = Url::parse(addr)?;
        ensure!(
            url.username().is_empty() && url.password().is_none() && url.fragment().is_none(),
            "invalid resolver URL"
        );
        if url.scheme() != "https" {
            ensure!(
                matches!(url.path(), "" | "/") && url.query().is_none(),
                "unexpected DNS URL path"
            );
        }
        let host = url
            .host_str()
            .context("missing DNS host")?
            .trim_start_matches('[')
            .trim_end_matches(']');
        let ip = match (host.parse::<IpAddr>().ok(), server.bootstrap) {
            (Some(ip), None) => ip,
            (Some(ip), Some(b)) if ip == b => ip,
            (Some(_), Some(_)) => bail!("conflicting numeric DNS endpoint and bootstrap"),
            (None, Some(ip)) => ip,
            (None, None) => bail!("resolver host needs a numeric bootstrap"),
        };
        let port = url.port().unwrap_or(match url.scheme() {
            "https" => 443,
            "tls" => 853,
            _ => 53,
        });
        ensure!(
            port != 0 && !ip.is_unspecified() && !ip.is_multicast() && !super::fake::in_pool(ip),
            "invalid resolver peer"
        );
        let peer = SocketAddr::new(ip, port);
        let via = via.map(str::to_owned);
        match url.scheme() {
            "udp" => Ok(Self::Udp { peer, via }),
            "tcp" => Ok(Self::Tcp { peer, via }),
            "tls" => Ok(Self::Tls {
                peer,
                name: ServerName::try_from(host.to_owned())?,
                config: Arc::new(tls_config(server.ca_pem.as_deref())?),
                via,
            }),
            "https" => Ok(Self::Https(Box::new(Http {
                url,
                peer,
                config: tls_config(server.ca_pem.as_deref())?,
                client: Mutex::new(None),
                via,
            }))),
            _ => bail!("unknown DNS transport"),
        }
    }

    pub(super) fn is_proxied(&self) -> bool {
        match self {
            Self::System => false,
            Self::Relay(_) => true,
            Self::Udp { via, .. } | Self::Tcp { via, .. } | Self::Tls { via, .. } => via.is_some(),
            Self::Https(http) => http.via.is_some(),
        }
    }

    pub fn invalidate(&self) {
        if let Self::Https(http) = self {
            lock(&http.client).take();
        }
    }

    pub fn check_listener(&self, listener: SocketAddr) -> Result<()> {
        let same = |peer: &SocketAddr| {
            peer.port() == listener.port()
                && peer.ip().to_canonical() == listener.ip().to_canonical()
        };
        let conflict = match self {
            Self::System => system_peers().iter().any(same),
            Self::Relay(_) => false,
            Self::Udp { peer, via: None }
            | Self::Tcp { peer, via: None }
            | Self::Tls {
                peer, via: None, ..
            } => same(peer),
            Self::Https(http) if http.via.is_none() => same(&http.peer),
            _ => false,
        };
        ensure!(!conflict, "DNS server points at its listener");
        Ok(())
    }

    pub async fn exchange(
        &self,
        request: &Message,
        wire: &[u8],
        relay: Option<&dyn DnsRelay>,
    ) -> Result<Vec<u8>> {
        match self {
            Self::System => system(request, wire).await,
            Self::Relay(via) => {
                relay
                    .context("missing DNS relay")?
                    .exchange(via, wire)
                    .await
            }
            Self::Udp { peer, via: None } => udp(*peer, wire).await,
            Self::Udp {
                peer,
                via: Some(via),
            }
            | Self::Tcp {
                peer,
                via: Some(via),
            } => {
                let stream = relay
                    .context("missing DNS relay")?
                    .dial_tcp(via, *peer)
                    .await?;
                framed(stream, wire).await
            }
            Self::Tcp { peer, via: None } => framed(TcpStream::connect(peer).await?, wire).await,
            Self::Tls {
                peer,
                name,
                config,
                via,
            } => match via.as_deref() {
                Some(via) => {
                    let stream = relay
                        .context("missing DNS relay")?
                        .dial_tcp(via, *peer)
                        .await?;
                    let tls = TlsConnector::from(config.clone())
                        .connect(name.clone(), stream)
                        .await?;
                    framed(tls, wire).await
                }
                None => {
                    let stream = TcpStream::connect(peer).await?;
                    let tls = TlsConnector::from(config.clone())
                        .connect(name.clone(), stream)
                        .await?;
                    framed(tls, wire).await
                }
            },
            Self::Https(http) => http.exchange(wire, relay).await,
        }
    }
}

impl Http {
    fn client(&self) -> Result<Client> {
        let mut cache = lock(&self.client);
        if let Some(client) = cache.as_ref() {
            return Ok(client.clone());
        }
        let host = self.url.host_str().context("missing DNS host")?;
        let client = Client::builder()
            .no_proxy()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .use_preconfigured_tls(self.config.clone())
            .resolve(host, self.peer)
            .pool_max_idle_per_host(2)
            .build()?;
        *cache = Some(client.clone());
        Ok(client)
    }

    async fn exchange(&self, wire: &[u8], relay: Option<&dyn DnsRelay>) -> Result<Vec<u8>> {
        if let Some(via) = self.via.as_deref() {
            return self
                .exchange_via(wire, via, relay.context("missing DNS relay")?)
                .await;
        }
        const DNS: &str = "application/dns-message";
        let mut response = self
            .client()?
            .post(self.url.clone())
            .header(ACCEPT, DNS)
            .header(CONTENT_TYPE, DNS)
            .body(wire.to_vec())
            .send()
            .await?;
        ensure!(response.status() == 200, "DNS HTTP status");
        let content = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        ensure!(
            content
                .split(';')
                .next()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case(DNS)),
            "DNS HTTP MIME type"
        );
        ensure!(
            response.content_length().is_none_or(|n| n <= 65535),
            "DNS HTTP body too long"
        );
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(body.len() + chunk.len() <= 65535, "DNS HTTP body too long");
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    async fn exchange_via(&self, wire: &[u8], via: &str, relay: &dyn DnsRelay) -> Result<Vec<u8>> {
        use tokio::io::{AsyncBufReadExt, BufReader};
        const DNS: &str = "application/dns-message";
        let host = self
            .url
            .host_str()
            .context("missing DNS host")?
            .trim_start_matches('[')
            .trim_end_matches(']');
        let mut config = self.config.clone();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let stream = relay.dial_tcp(via, self.peer).await?;
        let mut tls = TlsConnector::from(Arc::new(config))
            .connect(ServerName::try_from(host.to_owned())?, stream)
            .await?;
        let authority = match self.url.port() {
            Some(port) => format!("{}:{port}", self.url.host_str().unwrap_or(host)),
            None => self.url.host_str().unwrap_or(host).to_owned(),
        };
        let target = match self.url.query() {
            Some(q) => format!("{}?{q}", self.url.path()),
            None => self.url.path().to_owned(),
        };
        let request = format!(
            "POST {target} HTTP/1.1\r\nHost: {authority}\r\nAccept: {DNS}\r\nContent-Type: {DNS}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            wire.len()
        );
        tls.write_all(request.as_bytes()).await?;
        tls.write_all(wire).await?;
        tls.flush().await?;

        let mut reader = BufReader::new(tls);
        let mut status = String::new();
        ensure!(
            (&mut reader).take(4096).read_line(&mut status).await? > 0,
            "empty DNS HTTP response"
        );
        ensure!(
            status.starts_with("HTTP/1.1 200 ") || status.starts_with("HTTP/1.0 200 "),
            "DNS HTTP status"
        );
        let mut content_type = String::new();
        let mut content_length: Option<usize> = None;
        let mut chunked = false;
        let mut header_bytes = status.len();
        loop {
            let mut line = String::new();
            let n = (&mut reader).take(4096).read_line(&mut line).await?;
            ensure!(n > 0, "truncated DNS HTTP headers");
            header_bytes += n;
            ensure!(header_bytes <= 16384, "DNS HTTP headers too long");
            if line == "\r\n" || line == "\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                let value = value.trim();
                if name.eq_ignore_ascii_case("content-type") {
                    content_type = value.to_owned();
                } else if name.eq_ignore_ascii_case("content-length") {
                    content_length = Some(value.parse()?);
                } else if name.eq_ignore_ascii_case("transfer-encoding")
                    && value
                        .split(',')
                        .any(|part| part.trim().eq_ignore_ascii_case("chunked"))
                {
                    chunked = true;
                }
            }
        }
        ensure!(
            content_type
                .split(';')
                .next()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case(DNS)),
            "DNS HTTP MIME type"
        );
        if chunked {
            let mut body = Vec::new();
            loop {
                let mut size_line = String::new();
                ensure!(
                    (&mut reader).take(128).read_line(&mut size_line).await? > 0,
                    "truncated DNS HTTP chunk"
                );
                let size_str = size_line.split(';').next().unwrap_or("").trim();
                let size = usize::from_str_radix(size_str, 16)?;
                if size == 0 {
                    break;
                }
                ensure!(body.len() + size <= 65535, "DNS HTTP body too long");
                let start = body.len();
                body.resize(start + size, 0);
                reader.read_exact(&mut body[start..]).await?;
                let mut crlf = [0u8; 2];
                reader.read_exact(&mut crlf).await?;
                ensure!(&crlf == b"\r\n", "malformed DNS HTTP chunk");
            }
            return Ok(body);
        }
        if let Some(len) = content_length {
            ensure!(len <= 65535, "DNS HTTP body too long");
            let mut body = vec![0u8; len];
            reader.read_exact(&mut body).await?;
            return Ok(body);
        }
        let mut body = Vec::new();
        let n = (&mut reader).take(65536).read_to_end(&mut body).await?;
        ensure!(n <= 65535, "DNS HTTP body too long");
        Ok(body)
    }
}

async fn framed(mut stream: impl AsyncRead + AsyncWrite + Unpin, wire: &[u8]) -> Result<Vec<u8>> {
    stream.write_u16(wire.len().try_into()?).await?;
    stream.write_all(wire).await?;
    stream.flush().await?;
    let len = usize::from(stream.read_u16().await?);
    ensure!(len >= 12, "short DNS frame");
    let mut data = vec![0; len];
    stream.read_exact(&mut data).await?;
    Ok(data)
}

const UDP_RETRY: std::time::Duration = std::time::Duration::from_millis(200);

async fn udp(peer: SocketAddr, wire: &[u8]) -> Result<Vec<u8>> {
    match datagram(peer, wire, Some(UDP_RETRY)).await? {
        Some(data) => Ok(data),
        None => framed(TcpStream::connect(peer).await?, wire).await,
    }
}

// Keep the configured resolver and the original deadline. A filtered
// UDP path need not stall DNS if the same server accepts TCP.
pub(super) async fn configured_udp(
    peer: SocketAddr,
    request: &Message,
    wire: &[u8],
    budget: std::time::Duration,
) -> Result<Message> {
    // Keep the TCP fallback and overall deadline independent of the retry.
    let delay = (budget / 3).min(std::time::Duration::from_millis(500));
    let retry = UDP_RETRY;
    let udp = async {
        let bytes = datagram(peer, wire, (retry < delay).then_some(retry))
            .await?
            .context("no complete UDP reply")?;
        super::check_response(request, &bytes)
    };
    let tcp = async {
        let bytes = framed(TcpStream::connect(peer).await?, wire).await?;
        super::check_response(request, &bytes)
    };
    tokio::pin!(udp);
    match tokio::time::timeout(delay, &mut udp).await {
        Ok(Ok(answer)) => return Ok(answer),
        Ok(Err(_)) => return tcp.await,
        Err(_) => {}
    }
    tokio::pin!(tcp);
    tokio::select! {
        result = &mut udp => match result {
            Ok(answer) => Ok(answer),
            Err(_) => tcp.await,
        },
        result = &mut tcp => match result {
            Ok(answer) => Ok(answer),
            Err(_) => udp.await,
        }
    }
}

async fn datagram(
    peer: SocketAddr,
    wire: &[u8],
    retry: Option<std::time::Duration>,
) -> Result<Option<Vec<u8>>> {
    let bind = if peer.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let socket = UdpSocket::bind(bind).await?;
    socket.connect(peer).await?;
    socket.send(wire).await?;
    let response = receive_datagram(&socket, wire);
    tokio::pin!(response);
    if let Some(delay) = retry {
        match tokio::time::timeout(delay, &mut response).await {
            Ok(result) => return result,
            Err(_) => {
                socket.send(wire).await?;
            }
        }
    }
    response.await
}

async fn receive_datagram(socket: &UdpSocket, wire: &[u8]) -> Result<Option<Vec<u8>>> {
    let mut data = vec![0u8; 4097];
    loop {
        let len = socket.recv(&mut data).await?;
        if len < 12 || data[..2] != wire[..2] || data[2] & 0x80 == 0 {
            continue;
        }
        if data[2] & 0x02 != 0 || len > 4096 {
            return Ok(None);
        }
        data.truncate(len);
        return Ok(Some(data));
    }
}

#[cfg(not(target_os = "android"))]
fn system_peers() -> Vec<SocketAddr> {
    std::fs::read_to_string("/etc/resolv.conf")
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            if fields.next()? != "nameserver" {
                return None;
            }
            fields
                .next()?
                .parse::<IpAddr>()
                .ok()
                .map(|ip| SocketAddr::new(ip, 53))
        })
        .take(3)
        .collect()
}
#[cfg(target_os = "android")]
fn system_peers() -> Vec<SocketAddr> {
    Vec::new()
}

async fn system(request: &Message, wire: &[u8]) -> Result<Vec<u8>> {
    let q = &request.queries[0];
    let name = q.name.to_ascii();
    // Android's resolver is exposed via libc, not a conventional resolv.conf.
    // Use the same path for localhost so the machine's hosts file is respected.
    if !name.eq_ignore_ascii_case("localhost.") {
        let peers = tokio::task::spawn_blocking(system_peers).await?;
        if !peers.is_empty() {
            for peer in peers {
                if let Ok(Ok(data)) =
                    tokio::time::timeout(std::time::Duration::from_millis(900), udp(peer, wire))
                        .await
                {
                    return Ok(data);
                }
            }
            bail!("system nameservers unreachable");
        }
    }
    ensure!(
        matches!(q.query_type, RecordType::A | RecordType::AAAA),
        "system resolver only provides address queries"
    );
    let mut response = reply(request);
    let mut seen = std::collections::HashSet::new();
    // NSS may send "localhost." to a recursive resolver even when
    // "localhost" is present in /etc/hosts. Keep all other names absolute.
    let lookup_name = if name.eq_ignore_ascii_case("localhost.") {
        "localhost"
    } else {
        name.as_str()
    };
    for addr in lookup_host((lookup_name, 0)).await?.take(64) {
        if !seen.insert(addr.ip()) {
            continue;
        }
        let data = match (q.query_type, addr.ip()) {
            (RecordType::A, IpAddr::V4(v4)) => RData::A(A(v4)),
            (RecordType::AAAA, IpAddr::V6(v6)) => RData::AAAA(AAAA(v6)),
            _ => continue,
        };
        // getaddrinfo does not report TTL. Let the platform own its cache.
        response.add_answer(Record::from_rdata(q.name.clone(), 0, data));
    }
    Ok(response.to_vec()?)
}
