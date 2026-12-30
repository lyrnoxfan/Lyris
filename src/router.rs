//! Routes are compiled as one immutable generation. No file reads, DNS lookups or
//! pattern compilation occur in the decision path.
use anyhow::{Context, Result, bail, ensure};
use ipnet::IpNet;
use maxminddb::{Reader, geoip2};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    net::IpAddr,
    path::Path,
    sync::Arc,
};

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Rule {
    pub name: Option<String>,
    pub domain: Option<String>,
    pub suffix: Option<String>,
    pub keyword: Option<String>,
    pub ip: Option<IpAddr>,
    pub cidr: Option<IpNet>,
    pub lan: Option<bool>,
    pub geoip: Option<String>,
    pub geosite: Option<String>,
    pub port: Option<Port>,
    pub network: Option<String>,
    pub protocol: Option<String>,
    pub uid: Option<u32>,
    pub package: Option<String>,
    pub inbound: Option<String>,
    pub via: Option<String>,
    pub rule_set: Option<String>,
    pub all: Vec<Rule>,
    pub any: Vec<Rule>,
    pub not: Option<Box<Rule>>,
    pub outbound: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum Port {
    Single(u16),
    Range([u16; 2]),
}

impl Port {
    fn bounds(&self) -> (u16, u16) {
        match self {
            Self::Single(n) => (*n, *n),
            Self::Range([lo, hi]) => (*lo, *hi),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Flow<'a> {
    pub host: &'a str,
    pub port: u16,
    pub network: &'a str,
    pub inbound: &'a str,
    pub uid: Option<u32>,
    pub package: Option<&'a str>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Decision {
    pub outbound: String,
    /// Zero-based index. None denotes a global mode or the default route.
    pub rule_index: Option<usize>,
    pub reason: String,
}

pub struct Router {
    requires_uid: bool,
    requires_package: bool,
    forced: Option<&'static str>,
    mainland: Option<Arc<crate::mainland::Rules>>,
    rules: Vec<Predicate>,
}

struct Predicate {
    rule: Rule,
    all: Vec<Self>,
    any: Vec<Self>,
    not: Option<Box<Self>>,
    set: Option<Arc<Vec<Self>>>,
    sites: Option<Arc<Sites>>,
    countries: Option<Arc<Reader<Vec<u8>>>>,
}

#[derive(Default)]
struct Sites {
    exact: HashSet<String>,
    suffix: HashSet<String>,
    keywords: Vec<String>,
}

impl Sites {
    fn parse(text: &str) -> Result<Self> {
        let mut sites = Sites::default();
        for line in text
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
        {
            let (kind, value) = line.split_once(':').unwrap_or(("domain", line));
            let value = value.trim().trim_end_matches('.').to_ascii_lowercase();
            ensure!(
                !value.is_empty() && value.len() <= 253,
                "invalid geosite entry"
            );
            match kind {
                "full" => {
                    sites.exact.insert(value);
                }
                "domain" => {
                    sites.suffix.insert(value);
                }
                "keyword" => sites.keywords.push(value),
                _ => bail!("unsupported geosite entry"),
            }
        }
        ensure!(sites.keywords.len() <= 2048, "too many geosite keywords");
        Ok(sites)
    }

    fn matches(&self, host: &str) -> bool {
        if self.exact.contains(host) || self.keywords.iter().any(|x| host.contains(x)) {
            return true;
        }
        let mut part = host;
        loop {
            if self.suffix.contains(part) {
                return true;
            }
            let Some((_, tail)) = part.split_once('.') else {
                return false;
            };
            part = tail;
        }
    }
}

struct Compiler<'a> {
    requires_uid: bool,
    requires_package: bool,
    dir: &'a Path,
    count: usize,
    byte_budget: u64,
    stack: HashSet<String>,
    sets: HashMap<String, Arc<Vec<Predicate>>>,
    sites: HashMap<String, Arc<Sites>>,
    countries: Option<Arc<Reader<Vec<u8>>>>,
}

impl Compiler<'_> {
    fn read(&mut self, tag: &str, ext: &str, limit: u64) -> Result<Vec<u8>> {
        ensure!(
            !tag.is_empty()
                && tag.len() <= 100
                && tag
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "invalid rule file tag"
        );
        let path = self.dir.join(format!("{tag}.{ext}"));
        let meta =
            fs::symlink_metadata(&path).with_context(|| format!("cannot read {tag}.{ext}"))?;
        ensure!(
            meta.is_file() && meta.len() <= limit && meta.len() <= self.byte_budget,
            "invalid rule file or size limit exceeded"
        );
        self.byte_budget -= meta.len();
        Ok(fs::read(path)?)
    }

    fn compile(&mut self, mut rule: Rule, depth: usize) -> Result<Predicate> {
        // This path is shared by every nested predicate, including predicates
        // loaded from rule files. Compute the policy requirement once per load.
        self.requires_package |= rule.package.is_some();
        self.requires_uid |= rule.uid.is_some() || rule.package.is_some();
        self.count += 1;
        ensure!(depth <= 12 && self.count <= 32768, "routing tree too large");
        ensure!(
            (depth == 0) != rule.outbound.is_empty(),
            "only top-level rules must have an outbound"
        );
        if let Some(port) = &rule.port {
            let (lo, hi) = port.bounds();
            ensure!(lo != 0 && lo <= hi, "invalid port range");
        }
        if let Some(IpNet::V6(net)) = rule.cidr
            && net.prefix_len() >= 96
            && let Some(v4) = net.addr().to_ipv4_mapped()
        {
            rule.cidr = Some(IpNet::new(IpAddr::V4(v4), net.prefix_len() - 96)?);
        }
        if let Some(network) = &rule.network {
            ensure!(matches!(network.as_str(), "tcp" | "udp"), "invalid network");
        }
        for text in [&mut rule.domain, &mut rule.suffix, &mut rule.keyword]
            .into_iter()
            .flatten()
        {
            *text = text.trim_matches('.').to_ascii_lowercase();
            ensure!(
                !text.is_empty()
                    && text.len() <= 253
                    && text.is_ascii()
                    && !text.contains(char::is_whitespace),
                "use ASCII or IDNA A-labels in domain rules"
            );
        }
        let countries = if let Some(code) = &rule.geoip {
            ensure!(
                code.len() == 2 && code.bytes().all(|c| c.is_ascii_alphabetic()),
                "expected 2-letter country code"
            );
            if self.countries.is_none() {
                self.countries = Some(Arc::new(Reader::from_source(self.read(
                    "GeoIP",
                    "mmdb",
                    64 << 20,
                )?)?));
            }
            self.countries.clone()
        } else {
            None
        };
        let sites = if let Some(tag) = &rule.geosite {
            if !self.sites.contains_key(tag) {
                let bytes = self.read(tag, "txt", 8 << 20)?;
                self.sites.insert(
                    tag.clone(),
                    Arc::new(Sites::parse(std::str::from_utf8(&bytes)?)?),
                );
            }
            self.sites.get(tag).cloned()
        } else {
            None
        };
        let set = if let Some(tag) = &rule.rule_set {
            // Logical nesting is supported inside a file. Disallow file graphs
            // that repeat a shared subtree exponentially at match time.
            ensure!(
                self.stack.is_empty(),
                "rule files may not include other rule files"
            );
            if !self.sets.contains_key(tag) {
                ensure!(self.stack.insert(tag.clone()), "recursive rule set");
                let sub: Vec<Rule> = serde_json::from_slice(&self.read(tag, "json", 4 << 20)?)?;
                let set = self.group(sub, depth + 1)?;
                self.sets.insert(tag.clone(), Arc::new(set));
                self.stack.remove(tag);
            }
            self.sets.get(tag).cloned()
        } else {
            None
        };
        let all = self.group(std::mem::take(&mut rule.all), depth + 1)?;
        let any = self.group(std::mem::take(&mut rule.any), depth + 1)?;
        let not = rule
            .not
            .take()
            .map(|child| self.compile(*child, depth + 1).map(Box::new))
            .transpose()?;
        Ok(Predicate {
            rule,
            all,
            any,
            not,
            set,
            sites,
            countries,
        })
    }

    fn group(&mut self, rules: Vec<Rule>, depth: usize) -> Result<Vec<Predicate>> {
        rules
            .into_iter()
            .map(|rule| self.compile(rule, depth))
            .collect()
    }
}

fn local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_unique_local() || v6.is_loopback() || v6.is_unicast_link_local(),
    }
}

struct ContextFlow<'a> {
    flow: &'a Flow<'a>,
    host: String,
    ip: Option<IpAddr>,
    protocol: &'a str,
    via: Option<&'a str>,
}

impl Predicate {
    fn matches(&self, cx: &ContextFlow<'_>) -> bool {
        let f = cx.flow;
        let r = &self.rule;
        let host = &cx.host;
        let ip = cx.ip;
        r.port.as_ref().is_none_or(|p| {
            let (lo, hi) = p.bounds();
            (lo..=hi).contains(&f.port)
        }) && r.network.as_deref().is_none_or(|s| s == f.network)
            && r.uid.is_none_or(|id| Some(id) == f.uid)
            && r.package.as_deref().is_none_or(|s| Some(s) == f.package)
            && r.inbound.as_deref().is_none_or(|s| s == f.inbound)
            && r.protocol.as_deref().is_none_or(|s| s == cx.protocol)
            && r.via.as_deref().is_none_or(|s| Some(s) == cx.via)
            && r.ip.is_none_or(|wanted| Some(wanted.to_canonical()) == ip)
            && r.cidr
                .is_none_or(|net| ip.is_some_and(|ip| net.contains(&ip)))
            && r.lan
                .is_none_or(|wanted| ip.is_some_and(|ip| local(ip) == wanted))
            && r.domain.as_ref().is_none_or(|s| host == s)
            && r.suffix.as_ref().is_none_or(|s| {
                host == s || host.strip_suffix(s).is_some_and(|head| head.ends_with('.'))
            })
            && r.keyword.as_ref().is_none_or(|s| host.contains(s))
            && self.sites.as_ref().is_none_or(|sites| sites.matches(host))
            && self.countries.as_ref().is_none_or(|db| {
                ip.and_then(|ip| db.lookup(ip).ok())
                    .and_then(|lookup| lookup.decode::<geoip2::Country<'_>>().ok().flatten())
                    .and_then(|country| country.country.iso_code)
                    .is_some_and(|code| {
                        code.eq_ignore_ascii_case(r.geoip.as_deref().unwrap_or_default())
                    })
            })
            && self
                .set
                .as_ref()
                .is_none_or(|set| set.iter().any(|x| x.matches(cx)))
            && self.all.iter().all(|x| x.matches(cx))
            && (self.any.is_empty() || self.any.iter().any(|x| x.matches(cx)))
            && self.not.as_ref().is_none_or(|x| !x.matches(cx))
    }
}

impl Router {
    pub fn new(mode: &str, rules: Vec<Rule>) -> Result<Self> {
        Self::with_rule_dir(mode, rules, Path::new("rules"))
    }

    pub fn with_rule_dir(mode: &str, rules: Vec<Rule>, dir: &Path) -> Result<Self> {
        let forced = match mode {
            "global" | "proxy" => Some("proxy"),
            "direct" => Some("direct"),
            "rule" | "rules" | "mainland" => None,
            _ => bail!("invalid routing mode"),
        };
        let mut compiler = Compiler {
            requires_uid: false,
            requires_package: false,
            dir,
            count: 0,
            byte_budget: 96 << 20,
            stack: HashSet::new(),
            sets: HashMap::new(),
            sites: HashMap::new(),
            countries: None,
        };
        Ok(Self {
            forced,
            mainland: (mode == "mainland").then(|| crate::mainland::Rules::shared(dir)),
            rules: compiler.group(rules, 0)?,
            requires_package: forced.is_none() && compiler.requires_package,
            requires_uid: forced.is_none() && compiler.requires_uid,
        })
    }

    /// Transparent flows must have an owner when active policy depends on an
    /// application identity. Global modes bypass the rule tree entirely.
    pub fn requires_uid(&self) -> bool {
        self.requires_uid
    }

    pub fn decide(&self, flow: &Flow<'_>) -> String {
        self.explain(flow).outbound
    }

    pub fn explain(&self, flow: &Flow<'_>) -> Decision {
        self.explain_with(flow, flow.inbound, None)
    }

    /// Protocol and previously selected outbound are explicit context. Inferring
    /// application protocols from a port can misroute encrypted traffic.
    pub fn explain_with(&self, flow: &Flow<'_>, protocol: &str, via: Option<&str>) -> Decision {
        if flow.inbound == "tproxy"
            && ((self.requires_uid && flow.uid.is_none())
                || (self.requires_package && flow.package.is_none()))
        {
            return Decision {
                outbound: "block".into(),
                rule_index: None,
                reason: "missing application identity".into(),
            };
        }
        if let Some(outbound) = self.forced {
            return Decision {
                outbound: outbound.into(),
                rule_index: None,
                reason: "global".into(),
            };
        }
        let host = flow.host.trim_end_matches('.').to_ascii_lowercase();
        let ip = host.parse::<IpAddr>().ok().map(|ip| ip.to_canonical());
        let cx = ContextFlow {
            flow,
            host,
            ip,
            protocol,
            via,
        };
        for (index, rule) in self.rules.iter().enumerate() {
            if rule.matches(&cx) {
                return Decision {
                    outbound: rule.rule.outbound.clone(),
                    rule_index: Some(index),
                    reason: rule
                        .rule
                        .name
                        .clone()
                        .unwrap_or_else(|| format!("rule[{index}]")),
                };
            }
        }
        if let Some(rules) = &self.mainland {
            let direct = rules.matches(&cx.host, cx.ip);
            let reason = match (rules.ready(), direct, cx.ip) {
                (false, _, _) => "mainland: data unavailable",
                (_, true, Some(_)) => "mainland: CN address",
                (_, true, None) => "mainland: CN domain",
                _ => "mainland: unknown or excluded",
            };
            return Decision {
                outbound: if direct { "direct" } else { "proxy" }.into(),
                rule_index: None,
                reason: reason.into(),
            };
        }
        Decision {
            outbound: "proxy".into(),
            rule_index: None,
            reason: "default".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn rules(value: Value) -> Vec<Rule> {
        serde_json::from_value(value).unwrap()
    }
    fn flow(host: &str) -> Flow<'_> {
        Flow {
            host,
            port: 443,
            network: "tcp",
            inbound: "tproxy",
            uid: Some(10234),
            package: Some("org.example.app"),
        }
    }

    #[test]
    fn suffix_is_label_bounded_and_first_hit_wins() {
        let r = Router::new(
            "rule",
            rules(json!([
                {"name":"local","domain":"intra.example.test","outbound":"direct"},
                {"suffix":"Example.Test.","outbound":"block"},
                {"keyword":"example","outbound":"relay"}
            ])),
        )
        .unwrap();
        assert_eq!(r.explain(&flow("INTRA.EXAMPLE.TEST.")).reason, "local");
        assert_eq!(r.explain(&flow("a.example.test")).rule_index, Some(1));
        assert_eq!(r.decide(&flow("example.test")), "block");
        assert_eq!(r.decide(&flow("fakeexample.test")), "relay");
        assert_eq!(r.decide(&flow("other.test")), "proxy");
    }

    #[test]
    fn ip_and_lan_rules_have_no_implicit_lookups() {
        let r = Router::new(
            "rules",
            rules(json!([
                {"ip":"10.0.0.1","outbound":"block"},
                {"cidr":"2001:db8::/40","outbound":"sink"},
                {"cidr":"::ffff:192.0.2.0/120","outbound":"mapped"},
                {"lan":true,"outbound":"direct"}
            ])),
        )
        .unwrap();
        assert_eq!(r.decide(&flow("::ffff:10.0.0.1")), "block");
        assert_eq!(r.decide(&flow("2001:db8::1")), "sink");
        assert_eq!(r.decide(&flow("::ffff:192.0.2.1")), "mapped");
        assert_eq!(r.decide(&flow("192.0.2.1")), "mapped");
        assert_eq!(r.decide(&flow("192.0.3.1")), "proxy");
        for host in ["fd00::1", "fe80::a", "127.0.0.1", "192.168.10.20"] {
            assert_eq!(r.decide(&flow(host)), "direct");
        }
        assert_eq!(r.decide(&flow("localhost")), "proxy");
    }

    #[test]
    fn mainland_respects_custom_policy_and_has_a_proxy_default() {
        let r = Router::new(
            "mainland",
            rules(json!([
                {"domain":"deny.baidu.com","outbound":"block"},
                {"domain":"intranet.test","outbound":"direct"},
                {"uid":12345,"outbound":"other"}
            ])),
        )
        .unwrap();
        assert!(r.requires_uid());
        assert_eq!(r.decide(&flow("deny.baidu.com")), "block");
        assert_eq!(r.decide(&flow("intranet.test")), "direct");
        assert_eq!(r.decide(&flow("www.baidu.com")), "direct");
        assert_eq!(r.decide(&flow("223.5.5.5")), "direct");
        assert_eq!(r.decide(&flow("2400:3200::1")), "direct");
        assert_eq!(r.decide(&flow("unknown.invalid")), "proxy");
        assert_eq!(r.decide(&flow("google.cn")), "proxy");
        assert_eq!(r.decide(&flow("8.8.8.8")), "proxy");
        let mut f = flow("www.baidu.com");
        f.uid = Some(12345);
        assert_eq!(r.decide(&f), "other");
        f.uid = None;
        assert_eq!(r.decide(&f), "block");
    }

    #[test]
    fn groups_use_real_uid_package_and_previous_hop_context() {
        let r=Router::new("rule",rules(json!([
            {"all":[{"uid":10234},{"package":"org.example.app"}],
              "any":[{"port":[441,443]},{"port":8443}],
              "not":{"network":"udp"},"via":"relay","protocol":"tls","inbound":"tproxy","outbound":"exit"}
        ]))).unwrap();
        let mut f = flow("www.example.test");
        assert_eq!(r.decide(&f), "proxy");
        assert_eq!(r.explain_with(&f, "tls", Some("relay")).outbound, "exit");
        f.network = "udp";
        assert_eq!(r.explain_with(&f, "tls", Some("relay")).outbound, "proxy");
        f.network = "tcp";
        // A missing application identity is denied before a negated predicate
        // or the default proxy route can accidentally authorize it.
        f.package = None;
        assert_eq!(r.explain(&f).reason, "missing application identity");
        assert_eq!(r.explain_with(&f, "tls", Some("relay")).outbound, "block");
        f.package = Some("org.example.app");
        f.uid = None;
        assert_eq!(r.explain_with(&f, "tls", Some("relay")).outbound, "block");
    }

    #[test]
    fn global_modes_and_input_validation() {
        for (mode, want) in [
            ("global", "proxy"),
            ("proxy", "proxy"),
            ("direct", "direct"),
        ] {
            let r = Router::new(mode, rules(json!([{"outbound":"block"}]))).unwrap();
            assert_eq!(r.decide(&flow("example.test")), want);
        }
        assert!(Router::new("invalid", vec![]).is_err());
        for value in [
            json!([{}]),
            json!([{"port":[100,9],"outbound":"proxy"}]),
            json!([{"outbound":"direct","network":"typo"}]),
            json!([{"outbound":"block","any":[{"outbound":"direct"}]}]),
            json!([{"rule_set":"../escape","outbound":"direct"}]),
        ] {
            assert!(Router::new("rule", rules(value)).is_err());
        }
        assert!(
            serde_json::from_value::<Rule>(json!({"sufix":"typo.test","outbound":"direct"}))
                .is_err()
        );
    }

    #[test]
    fn detects_uid_dependencies_in_all_predicate_sources() {
        let dir = std::env::temp_dir().join(format!("lyris-uid-{:016x}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("app.json"),
            r#"[{"not":{"package":"example.app"}}]"#,
        )
        .unwrap();
        for predicate in [
            json!({"uid":10001}),
            json!({"any":[{"all":[{"not":{"uid":10001}}]}]}),
            json!({"not":{"package":"example.app"}}),
            json!({"rule_set":"app"}),
        ] {
            let config =
                rules(json!([{"all":[predicate],"outbound":"block"},{"outbound":"direct"}]));
            assert!(
                Router::with_rule_dir("rule", config.clone(), &dir)
                    .unwrap()
                    .requires_uid()
            );
            assert!(
                !Router::with_rule_dir("proxy", config, &dir)
                    .unwrap()
                    .requires_uid()
            );
        }
        assert!(
            !Router::new("rule", rules(json!([{"network":"udp","outbound":"proxy"}])))
                .unwrap()
                .requires_uid()
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn compiles_rule_files_once_and_rejects_cycles() {
        let dir = std::env::temp_dir().join(format!("lyris-route-{:016x}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("demo.txt"),
            "full:example.test\ndomain:svc.test\nkeyword:hidden\n",
        )
        .unwrap();
        fs::write(
            dir.join("trusted.json"),
            r#"[{"geosite":"demo"},{"cidr":"192.0.2.0/24"}]"#,
        )
        .unwrap();
        let config = rules(json!([{"rule_set":"trusted","outbound":"direct"}]));
        let r = Router::with_rule_dir("rule", config.clone(), &dir).unwrap();
        fs::write(dir.join("trusted.json"), r#"[{"rule_set":"trusted"}]"#).unwrap();
        assert!(Router::with_rule_dir("rule", config, &dir).is_err());
        assert!(
            Router::with_rule_dir(
                "rule",
                rules(json!([{"geoip":"US","outbound":"direct"}])),
                &dir
            )
            .is_err()
        );
        fs::remove_dir_all(&dir).unwrap();
        for host in [
            "example.test",
            "x.svc.test",
            "hidden123.test",
            "192.0.2.123",
        ] {
            assert_eq!(r.decide(&flow(host)), "direct");
        }
        assert_eq!(r.decide(&flow("sub.example.test")), "proxy");
    }
}
