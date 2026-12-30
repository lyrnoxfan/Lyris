//! Local CA operations. Only the offline management CLI reads the issuer key.
use crate::config::{self, Node, Server};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose as Eku, IsCa, Issuer,
    KeyPair,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};
use time::{Duration, OffsetDateTime};

pub const ALPN: &[u8] = b"lyris/1";
pub const ENROLL: &[u8] = b"lyris-enroll/1";
pub fn encode(v: impl AsRef<[u8]>) -> String {
    B64.encode(v)
}
pub fn decode(v: &str) -> Result<Vec<u8>> {
    Ok(B64.decode(v)?)
}
pub fn digest(v: impl AsRef<[u8]>) -> String {
    encode(Sha256::digest(v))
}
pub fn private(path: &Path, value: &impl Serialize) -> Result<()> {
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
        .context("cannot create private file")?;
    f.write_all(&serde_json::to_vec_pretty(value)?)?;
    f.sync_all()?;
    Ok(())
}
#[derive(Serialize, Deserialize)]
struct Authority {
    key: String,
    ca: String,
    addr: String,
    server_name: String,
}
pub type Users = BTreeMap<String, String>;
fn leaf(issuer: &Issuer<'_, KeyPair>, name: &str, server: bool) -> Result<(String, String)> {
    let key = KeyPair::generate()?;
    let mut p = CertificateParams::new(if server { vec![name.into()] } else { vec![] })?;
    p.distinguished_name.push(DnType::CommonName, name);
    p.not_before = OffsetDateTime::now_utc() - Duration::minutes(5);
    p.not_after = OffsetDateTime::now_utc() + Duration::days(365);
    p.extended_key_usages.push(if server {
        Eku::ServerAuth
    } else {
        Eku::ClientAuth
    });
    let cert = p.signed_by(&key, issuer)?;
    Ok((encode(cert.der()), encode(key.serialize_der())))
}
pub fn init(
    dir: &Path,
    listen: String,
    addr: String,
    server_name: String,
    allow_private: bool,
) -> Result<()> {
    ensure!(
        listen.parse::<std::net::SocketAddr>()?.port() != 0,
        "missing listen port"
    );
    crate::wire::Target::parse(&addr)?;
    rustls::pki_types::ServerName::try_from(server_name.as_str())?;
    let mut p = CertificateParams::new(Vec::<String>::new())?;
    p.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    p.distinguished_name
        .push(DnType::CommonName, encode(rand::random::<[u8; 16]>()));
    let k = KeyPair::generate()?;
    let ca = encode(p.self_signed(&k)?.der());
    let authority = Authority {
        key: encode(k.serialize_der()),
        ca: ca.clone(),
        addr,
        server_name: server_name.clone(),
    };
    let (cert, key) = leaf(&Issuer::new(p, k), &server_name, true)?;
    let cfg = Server {
        web: None,
        registration: config::Registration::Window,
        listen,
        ca,
        cert,
        key,
        allow_private,
        users: "users.json".into(),
        invites: Some("invites".into()),
        next: None,
        dns: Default::default(),
        max_connections: 256,
        preset: "auto".into(),
        custom: None,
        bytes_per_second: 0,
    };
    fs::DirBuilder::new().mode(0o700).create(dir)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(dir.join("invites"))?;
    private(&dir.join("issuer.json"), &authority)?;
    private(&dir.join("server.json"), &cfg)?;
    private(&dir.join("users.json"), &Users::new())?;
    Ok(())
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invite {
    pub name: String,
    pub addr: String,
    pub server_name: String,
    pub ca: String,
    pub token: String,
}
#[derive(Serialize, Deserialize)]
struct Grant {
    expires: i64,
    node: Node,
}
/// Stage a replacement without modifying the running server or the source files.
pub fn renew(dir: &Path, out: &Path) -> Result<()> {
    let ca: Authority = config::read(dir.join("issuer.json").to_str().context("issuer path")?)?;
    let mut server: Server =
        config::read(dir.join("server.json").to_str().context("server path")?)?;
    ensure!(server.ca == ca.ca, "authority mismatch");
    let issuer = Issuer::from_ca_cert_der(
        &CertificateDer::from(decode(&ca.ca)?),
        KeyPair::try_from(decode(&ca.key)?)?,
    )?;
    (server.cert, server.key) = leaf(&issuer, &ca.server_name, true)?;
    server_tls(&server, false)?;
    private(out, &server)
}
pub fn qr(uri: &str, out: &Path) -> Result<()> {
    let svg = qrcode::QrCode::with_error_correction_level(uri, qrcode::EcLevel::L)?
        .render::<qrcode::render::svg::Color>()
        .build();
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(out)?;
    file.write_all(svg.as_bytes())?;
    file.sync_all()?;
    Ok(())
}

pub fn manage(action: &str, user: &str, dir: &Path, qr_path: Option<&Path>) -> Result<()> {
    ensure!(
        !user.is_empty()
            && user.len() <= 64
            && user
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            && !matches!(user, "direct" | "proxy" | "block"),
        "invalid user"
    );
    let lock = fs::File::open(dir)?;
    lock.try_lock()?;
    let path = dir.join("users.json");
    let mut users: Users = config::read(path.to_str().context("invalid path")?)?;
    if action == "revoke" {
        ensure!(users.remove(user).is_some(), "unknown user");
    } else {
        if action == "rotate" {
            ensure!(users.contains_key(user), "unknown user");
        } else {
            ensure!(!users.contains_key(user), "existing user");
        }
        let ca: Authority =
            config::read(dir.join("issuer.json").to_str().context("invalid path")?)?;
        let issuer = Issuer::from_ca_cert_der(
            &CertificateDer::from(decode(&ca.ca)?),
            KeyPair::try_from(decode(&ca.key)?)?,
        )?;
        let (cert, key) = leaf(&issuer, user, false)?;
        let node = Node {
            name: user.into(),
            addr: ca.addr,
            server_name: ca.server_name,
            ca: ca.ca,
            cert,
            key,
            transport: "quic".into(),
        };
        users.insert(user.into(), digest(decode(&node.cert)?));
        if action == "invite" {
            let token = encode(rand::random::<[u8; 32]>());
            let invite = Invite {
                name: user.into(),
                addr: node.addr.clone(),
                server_name: node.server_name.clone(),
                ca: node.ca.clone(),
                token: token.clone(),
            };
            private(
                &dir.join("invites").join(digest(token)),
                &Grant {
                    expires: OffsetDateTime::now_utc().unix_timestamp() + 600,
                    node,
                },
            )?;
            let uri = format!("lyris://enroll/{}", encode(serde_json::to_vec(&invite)?));
            if let Some(output) = qr_path {
                if let Err(e) = qr(&uri, output) {
                    let _ = fs::remove_file(dir.join("invites").join(digest(invite.token)));
                    return Err(e);
                }
            } else {
                println!("{uri}");
            }
        } else {
            let cfg = serde_json::json!({"listen":"127.0.0.1:1080","dns_listen":"127.0.0.1:1053","nodes":[node]});
            let out = if action == "rotate" {
                format!("{user}-{}.json", encode(rand::random::<[u8; 6]>()))
            } else {
                format!("{user}.json")
            };
            private(&dir.join(&out), &cfg)?;
            println!("Created {out}");
        }
    }
    let tmp = dir.join(format!(".users-{}", encode(rand::random::<[u8; 8]>())));
    private(&tmp, &users)?;
    fs::rename(&tmp, path)?;
    lock.sync_all()?;
    Ok(())
}
pub fn compact_link(dir: &Path, node: &Node) -> Result<String> {
    let token = encode(rand::random::<[u8; 32]>());
    let uri = crate::compact::encode(node, &token)?;
    let mut node = node.clone();
    node.transport = "tcp".into();
    private(
        &dir.join(digest(token)),
        &Grant {
            expires: OffsetDateTime::now_utc().unix_timestamp() + 600,
            node,
        },
    )?;
    Ok(uri)
}

pub fn active_grant(dir: &str, id: &str) -> bool {
    if id.len() != 43 || decode(id).is_err() {
        return false;
    }
    let path = Path::new(dir).join(id);
    if !path
        .symlink_metadata()
        .is_ok_and(|md| md.is_file() && md.len() <= 16384)
    {
        return false;
    }
    path.to_str()
        .and_then(|path| config::read::<Grant>(path).ok())
        .is_some_and(|g| g.expires > OffsetDateTime::now_utc().unix_timestamp())
}
pub fn registration(c: &Server) -> Option<&str> {
    let dir = c.invites.as_deref()?;
    match c.registration {
        config::Registration::Off => None,
        config::Registration::Open => Some(dir),
        config::Registration::Window => fs::read_dir(dir)
            .ok()?
            .flatten()
            .any(|f| {
                f.file_name()
                    .to_str()
                    .is_some_and(|id| active_grant(dir, id))
            })
            .then_some(dir),
    }
}
pub fn redeem(dir: &str, token: &str) -> Result<Node> {
    ensure!(token.len() == 43, "invalid token");
    let file = Path::new(dir).join(digest(token));
    let take = Path::new(dir).join(format!(".used-{}", encode(rand::random::<[u8; 16]>())));
    fs::rename(file, &take)?;
    let grant = config::read::<Grant>(take.to_str().context("invalid path")?);
    fs::remove_file(take)?;
    let grant = grant?;
    ensure!(
        grant.expires > OffsetDateTime::now_utc().unix_timestamp(),
        "expired"
    );
    Ok(grant.node)
}
fn identity(
    cert: &str,
    key: &str,
) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    Ok((
        vec![CertificateDer::from(decode(cert)?)],
        PrivatePkcs8KeyDer::from(decode(key)?).into(),
    ))
}
fn roots(ca: &str) -> Result<rustls::RootCertStore> {
    let mut r = rustls::RootCertStore::empty();
    r.add(CertificateDer::from(decode(ca)?))?;
    Ok(r)
}
pub fn server_tls(c: &Server, enroll: bool) -> Result<rustls::ServerConfig> {
    let (mut chain, key) = identity(&c.cert, &c.key)?;
    if enroll {
        chain.push(CertificateDer::from(decode(&c.ca)?));
    }
    let b = rustls::ServerConfig::builder_with_provider(lyris::crypto_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?;
    let mut tls = if enroll {
        b.with_no_client_auth()
    } else {
        b.with_client_cert_verifier(
            rustls::server::WebPkiClientVerifier::builder_with_provider(
                roots(&c.ca)?.into(),
                lyris::crypto_provider(),
            )
            .build()?,
        )
    }
    .with_single_cert(chain, key)?;
    tls.alpn_protocols = vec![if enroll { ENROLL } else { ALPN }.to_vec()];
    tls.send_tls13_tickets = 0;
    Ok(tls)
}
pub fn client_tls(ca: &str, node: Option<&Node>) -> Result<rustls::ClientConfig> {
    let b = rustls::ClientConfig::builder_with_provider(lyris::crypto_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(roots(ca)?);
    let mut tls = if let Some(n) = node {
        let (chain, key) = identity(&n.cert, &n.key)?;
        b.with_client_auth_cert(chain, key)?
    } else {
        b.with_no_client_auth()
    };
    tls.alpn_protocols = vec![if node.is_some() { ALPN } else { ENROLL }.to_vec()];
    Ok(tls)
}
