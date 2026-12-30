use crate::{
    dns::DnsConfig,
    fec::{Custom, Settings},
    router::{Router, Rule},
};
use anyhow::{Context, Result, ensure};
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
    /// Explicit entry-to-exit order. A configured chain is never a failover list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chain: Vec<String>,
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
        // A rule-only configuration without a proxy must deny all unmatched flows.
        let local_only = matches!(self.mode.as_str(), "rule" | "rules")
            && self
                .rules
                .iter()
                .all(|r| matches!(r.outbound.as_str(), "direct" | "block"))
            && self.rules.last().is_some_and(|last| {
                *last
                    == Rule {
                        name: last.name.clone(),
                        outbound: "block".into(),
                        ..Rule::default()
                    }
            });
        ensure!(
            self.mode == "direct" || !self.nodes.is_empty() || local_only,
            "missing proxy node"
        );
        ensure!(
            !self.transparent || self.guard.is_some(),
            "missing guard path"
        );
        let listen = self.listen.parse::<std::net::SocketAddr>()?;
        ensure!(
            listen.port() != 0 && self.dns_listen.as_deref() != Some(self.listen.as_str()),
            "conflicting listener"
        );
        ensure!(
            !self.control.is_empty() && self.guard.as_ref() != Some(&self.control),
            "conflicting IPC paths"
        );
        ensure!(
            self.nodes.len() <= 512 && self.upstreams.len() <= 512,
            "too many outbounds"
        );
        let mut names = std::collections::HashSet::new();
        for n in &self.nodes {
            let target = crate::wire::Target::parse(&n.addr)?;
            ensure!(!loops(&target, listen), "node points at local proxy");
            ensure!(
                !n.name.is_empty()
                    && n.name.len() <= 256
                    && !n.name.chars().any(char::is_control)
                    && !matches!(n.name.as_str(), "proxy" | "direct" | "block")
                    && names.insert(&n.name),
                "bad or duplicate node name"
            );
        }
        if !self.chain.is_empty() {
            ensure!(
                (2..=4).contains(&self.chain.len()),
                "chain requires two to four nodes"
            );
            let mut endpoints = std::collections::HashSet::new();
            let mut identities = std::collections::HashSet::new();
            for name in &self.chain {
                let node = self
                    .nodes
                    .iter()
                    .find(|n| &n.name == name)
                    .context("unknown chain node")?;
                let target = crate::wire::Target::parse(&node.addr)?;
                let host = target
                    .host
                    .parse::<std::net::IpAddr>()
                    .map(|ip| ip.to_canonical().to_string())
                    .unwrap_or_else(|_| target.host.trim_end_matches('.').to_ascii_lowercase());
                ensure!(
                    endpoints.insert((host, target.port))
                        && identities.insert((
                            &node.ca,
                            node.server_name.trim_end_matches('.').to_ascii_lowercase(),
                            target.port
                        )),
                    "repeated chain endpoint"
                );
            }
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
            let proxy = addr.parse::<std::net::SocketAddr>()?;
            ensure!(
                proxy.port() != 0 && !loops(&crate::wire::Target::parse(addr)?, listen),
                "upstream points at local listener"
            );
        }
        Ok((
            Router::new(&self.mode, self.rules.clone())?,
            Settings::new(&self.preset, self.custom.clone())?,
        ))
    }
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Web {
    pub domain: String,
    pub chain: String,
    pub private_key: String,
    pub index: String,
}
#[derive(Serialize, Deserialize, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Registration {
    Off,
    #[default]
    Window,
    Open,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Server {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<Web>,
    #[serde(default)]
    pub registration: Registration,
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

fn loops(target: &crate::wire::Target, listen: std::net::SocketAddr) -> bool {
    target.port == listen.port()
        && (target
            .host
            .trim_end_matches('.')
            .eq_ignore_ascii_case("localhost")
            || target.host.parse::<std::net::IpAddr>().is_ok_and(|ip| {
                ip.to_canonical() == listen.ip().to_canonical() || ip.is_unspecified()
            }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closed_configuration() {
        let local: Client = serde_json::from_str(
            r#"{"mode":"rules","rules":[{"ip":"::1","outbound":"direct"},{"outbound":"block"}]}"#,
        )
        .unwrap();
        assert!(local.validate().is_ok());
        for text in [
            r#"{"mode":"proxy","nodes":[]}"#,
            r#"{"mode":"rules","rules":[{"outbound":"block","port":443}]}"#,
            r#"{"mode":"rule","rules":[{"outbound":"proxy"},{"outbound":"block"}]}"#,
            r#"{"mode":"direct","listen":"0.0.0.0:1080"}"#,
            r#"{"mode":"direct","upstreams":{"recursive":"http://127.0.0.1:1080"}}"#,
            r#"{"mode":"direct","upstreams":{"recursive":"socks5://[::ffff:127.0.0.1]:1080"}}"#,
            r#"{"mode":"direct","upstreams":{"malformed":"http://x:1080/path"}}"#,
            r#"{"mode":"direct","guard":"control.sock"}"#,
        ] {
            let c: Client = serde_json::from_str(text).unwrap();
            assert!(c.validate().is_err());
        }
        assert!(
            serde_json::from_str::<Client>(r#"{"mode":"direct","command":"ignored"}"#).is_err()
        );
    }
}
