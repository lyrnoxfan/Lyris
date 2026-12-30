use crate::{
    dns::DnsConfig,
    fec::{Custom, Settings},
    router::{Router, Rule},
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fs, io::Read, os::unix::fs::PermissionsExt, path::Path};

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub name: String,
    pub addr: String,
    pub server_name: String,
    pub ca: String,
    pub cert: String,
    pub key: String,
    #[serde(default = "quic")]
    pub transport: String,
}
fn quic() -> String {
    "quic".into()
}
fn auto() -> String {
    "auto".into()
}
fn proxy() -> String {
    "proxy".into()
}
fn limit() -> usize {
    256
}
fn addr() -> String {
    "127.0.0.1:1080".into()
}
fn sock() -> String {
    "control.sock".into()
}
#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Client {
    #[serde(default = "addr")]
    pub listen: String,
    #[serde(default)]
    pub dns_listen: Option<String>,
    #[serde(default = "sock")]
    pub control: String,
    #[serde(default)]
    pub nodes: Vec<Node>,
    #[serde(default = "proxy")]
    pub mode: String,
    #[serde(default = "auto")]
    pub preset: String,
    #[serde(default)]
    pub custom: Option<Custom>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub dns: Option<DnsConfig>,
    #[serde(default = "limit")]
    pub max_connections: usize,
    #[serde(default)]
    pub transparent: bool,
    #[serde(default)]
    pub guard: Option<String>,
    #[serde(default)]
    pub packages: std::collections::HashMap<u32, String>,
    #[serde(default)]
    pub upstreams: std::collections::HashMap<String, String>,
}
impl Client {
    pub fn validate(&self) -> Result<(Router, Settings)> {
        ensure!(
            (1..=65536).contains(&self.max_connections),
            "connection limit"
        );
        for address in std::iter::once(&self.listen).chain(self.dns_listen.iter()) {
            ensure!(
                address.parse::<std::net::SocketAddr>()?.ip().is_loopback(),
                "local listeners must use loopback"
            );
        }
        ensure!(
            self.mode == "direct" || !self.nodes.is_empty(),
            "missing proxy node"
        );
        ensure!(
            !self.transparent || self.guard.is_some(),
            "missing guard path"
        );
        let mut names = std::collections::HashSet::new();
        for n in &self.nodes {
            ensure!(
                !n.name.is_empty()
                    && !matches!(n.name.as_str(), "proxy" | "direct" | "block")
                    && names.insert(&n.name),
                "bad or duplicate node name"
            );
        }
        for (name, url) in &self.upstreams {
            ensure!(
                !names.contains(name) && !matches!(name.as_str(), "proxy" | "direct" | "block"),
                "duplicate outbound"
            );
            let (_, addr) = url
                .strip_prefix("socks5://")
                .map(|x| ("socks", x))
                .or_else(|| url.strip_prefix("http://").map(|x| ("http", x)))
                .ok_or_else(|| anyhow::anyhow!("invalid upstream scheme"))?;
            addr.parse::<std::net::SocketAddr>()?;
        }
        Ok((
            Router::new(&self.mode, self.rules.clone())?,
            Settings::new(&self.preset, self.custom.clone())?,
        ))
    }
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Server {
    pub listen: String,
    pub ca: String,
    pub cert: String,
    pub key: String,
    pub users: String,
    #[serde(default)]
    pub invites: Option<String>,
    #[serde(default)]
    pub next: Option<Node>,
    #[serde(default)]
    pub allow_private: bool,
    #[serde(default)]
    pub dns: DnsConfig,
    #[serde(default = "limit")]
    pub max_connections: usize,
    #[serde(default = "auto")]
    pub preset: String,
    #[serde(default)]
    pub custom: Option<Custom>,
    #[serde(default)]
    pub bytes_per_second: u64,
}
pub fn read<T: serde::de::DeserializeOwned>(path: &str) -> Result<T> {
    let mut v = Vec::new();
    if path == "-" {
        std::io::stdin().take(1048577).read_to_end(&mut v)?;
    } else {
        let f = fs::File::open(Path::new(path))?;
        let m = f.metadata()?;
        ensure!(
            m.is_file() && m.permissions().mode() & 0o077 == 0,
            "expected private regular file (chmod 600)"
        );
        f.take(1048577).read_to_end(&mut v)?;
    }
    ensure!(v.len() <= 1048576, "config too large");
    serde_json::from_slice(&v)
        .map_err(|e| anyhow::anyhow!("invalid configuration at {}:{}", e.line(), e.column()))
}
