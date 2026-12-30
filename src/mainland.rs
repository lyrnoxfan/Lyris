//! Optional, separately licensed routing data. Only the SHA-256 pins are
//! compiled in. The editable tables are loaded once, on demand, without DNS.
use anyhow::{Context, Result, ensure};
use ipnet::IpNet;
use regex_automata::{
    Input,
    dfa::{Automaton, StartKind, dense},
    util::syntax,
};
use sha2::{Digest, Sha256};
use std::{
    fs::OpenOptions,
    io::Read,
    net::IpAddr,
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::{Arc, OnceLock},
};

const PINS: &str = include_str!("../rules/mainland/pins.json");
type Matcher = dense::DFA<Vec<u32>>;
static BUNDLED: OnceLock<Arc<Rules>> = OnceLock::new();

pub(crate) struct Rules(Option<Tables>);

struct Tables {
    // Keep names in one UTF-8 buffer, with four bytes of offsets per row.
    domains: String,
    offsets: Vec<u32>,
    direct: Vec<Matcher>,
    excluded: Vec<Matcher>,
    ipv4: Vec<(u32, u32)>,
    ipv6: Vec<(u128, u128)>,
}

/// Test the installed data without issuing a query or consulting the OS resolver.
/// Missing or corrupt data, invalid names and unknown destinations return false.
pub fn matches(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    Rules::shared(Path::new("rules")).matches(&host, host.parse().ok())
}

impl Rules {
    pub(crate) fn shared(dir: &Path) -> Arc<Self> {
        let load = || {
            let tables = Tables::load(dir).map_err(|_| {
                tracing::warn!("mainland tables missing or invalid, unmatched traffic uses proxy");
            });
            Arc::new(Self(tables.ok()))
        };
        if dir == Path::new("rules") {
            BUNDLED.get_or_init(load).clone()
        } else {
            load()
        }
    }

    pub(crate) fn ready(&self) -> bool {
        self.0.is_some()
    }

    pub(crate) fn matches(&self, host: &str, ip: Option<IpAddr>) -> bool {
        let Some(tables) = self.0.as_ref() else {
            return false;
        };
        match ip.map(|ip| ip.to_canonical()) {
            Some(IpAddr::V4(v4)) => covers(&tables.ipv4, u32::from(v4)),
            Some(IpAddr::V6(v6)) => covers(&tables.ipv6, u128::from(v6)),
            None => tables.domain(host),
        }
    }
}

fn covers<N: Ord + Copy>(ranges: &[(N, N)], address: N) -> bool {
    let upper = ranges.partition_point(|(lo, _)| *lo <= address);
    upper > 0 && address <= ranges[upper - 1].1
}

fn checked(dir: &Path, name: &str, limit: u64, expected: &str) -> Result<String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(name))?;
    let info = file.metadata()?;
    ensure!(info.is_file() && info.len() <= limit, "invalid rule table");
    let mut text = String::with_capacity(info.len() as usize);
    file.take(limit + 1).read_to_string(&mut text)?;
    ensure!(
        text.len() as u64 == info.len()
            && format!("{:x}", Sha256::digest(text.as_bytes())) == expected,
        "rule table integrity check failed"
    );
    Ok(text)
}

fn patterns(rules: &[&str]) -> Result<Vec<Matcher>> {
    ensure!(rules.len() <= 512, "too many domain patterns");
    // Combining all exclusions into a single DFA can multiply unrelated
    // wildcard states. Bound compilation and the retained tables separately.
    let mut builder = dense::Builder::new();
    builder
        .syntax(syntax::Config::new().unicode(false).utf8(false))
        .configure(
            dense::Config::new()
                .start_kind(StartKind::Unanchored)
                .dfa_size_limit(Some(512 << 10))
                .determinize_size_limit(Some(1 << 20)),
        );
    let mut patterns = Vec::new();
    let mut retained = 0;
    for group in rules.chunks(4) {
        let matcher = builder.build_many(group)?;
        retained += matcher.memory_usage();
        ensure!(retained <= 2 << 20, "domain matcher budget exhausted");
        patterns.push(matcher);
    }
    Ok(patterns)
}

impl Tables {
    fn load(root: &Path) -> Result<Self> {
        let dir = root.join("mainland");
        ensure!(
            root.symlink_metadata()?.is_dir() && dir.symlink_metadata()?.is_dir(),
            "invalid rule directory"
        );
        let manifest: serde_json::Value = serde_json::from_str(PINS)?;
        let digest = |key: &str| manifest["outputs"][key].as_str().context("missing pin");
        let domains = checked(&dir, "domains.idx", 6 << 20, digest("domains.idx")?)?;
        let networks = checked(&dir, "networks.idx", 1 << 20, digest("networks.idx")?)?;
        let (mut ipv4, mut ipv6) = (Vec::new(), Vec::new());
        for line in networks.lines() {
            match line.parse::<IpNet>()? {
                IpNet::V4(net) => ipv4.push((u32::from(net.network()), u32::from(net.broadcast()))),
                IpNet::V6(net) => {
                    ipv6.push((u128::from(net.network()), u128::from(net.broadcast())))
                }
            }
        }
        ensure!(
            !ipv4.is_empty()
                && !ipv6.is_empty()
                && ipv4.windows(2).all(|x| x[0].1 < x[1].0)
                && ipv6.windows(2).all(|x| x[0].1 < x[1].0),
            "invalid address ranges"
        );
        let mut offset = 0;
        let mut last = "";
        let mut offsets = Vec::with_capacity(domains.len() / 14);
        let (mut direct, mut excluded) = (Vec::new(), Vec::new());
        for row in domains.split_inclusive('\n') {
            let line = row.strip_suffix('\n').context("unterminated rule")?;
            if let Some((domain, flags)) = line.split_once('\t') {
                ensure!(
                    domain > last
                        && !flags.is_empty()
                        && flags.bytes().all(|b| b"DdPp".contains(&b)),
                    "invalid domain index"
                );
                offsets.push(offset);
                last = domain;
            } else {
                ensure!(
                    offsets.is_empty(),
                    "domain patterns must precede sorted records"
                );
                if let Some(re) = line.strip_prefix('+') {
                    direct.push(re);
                } else {
                    excluded.push(line.strip_prefix('-').context("missing rule prefix")?);
                }
            }
            offset += row.len() as u32;
        }
        offsets.push(offset);
        let direct = patterns(&direct)?;
        let excluded = patterns(&excluded)?;
        Ok(Self {
            domains,
            offsets,
            direct,
            excluded,
            ipv4,
            ipv6,
        })
    }

    fn row(&self, index: usize) -> (&str, &str) {
        let start = self.offsets[index] as usize;
        let end = self.offsets[index + 1] as usize - 1;
        // Every row and offset was validated before the table was published.
        self.domains[start..end]
            .split_once('\t')
            .expect("validated row")
    }

    fn domain(&self, host: &str) -> bool {
        if host.len() > 253
            || !host.split('.').all(|label| {
                (1..=63).contains(&label.len())
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
        {
            return false;
        }
        let mut direct = false;
        let mut suffix = host;
        loop {
            let mut lo = 0;
            let mut hi = self.offsets.len() - 1;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if self.row(mid).0 < suffix {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            let position = lo;
            if position + 1 < self.offsets.len() {
                let (key, flags) = self.row(position);
                if key == suffix {
                    let exact = suffix == host;
                    if flags.contains('P') || (exact && flags.contains('p')) {
                        return false;
                    }
                    direct |= flags.contains('D') || (exact && flags.contains('d'));
                }
            }
            let Some((_, rest)) = suffix.split_once('.') else {
                break;
            };
            suffix = rest;
        }
        let input = Input::new(host).earliest(true);
        (direct
            || self
                .direct
                .iter()
                .any(|dfa| matches!(dfa.try_search_fwd(&input), Ok(Some(_)))))
            && self
                .excluded
                .iter()
                .all(|dfa| matches!(dfa.try_search_fwd(&input), Ok(None)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Instant};

    #[test]
    fn table_integrity_and_all_ip_boundaries() {
        let start = Instant::now();
        let tables = Tables::load(Path::new("rules")).expect("valid offline routing data");
        let capacity = tables.domains.capacity()
            + tables.offsets.capacity() * size_of::<u32>()
            + tables.ipv4.capacity() * size_of::<(u32, u32)>()
            + tables.ipv6.capacity() * size_of::<(u128, u128)>()
            + tables
                .excluded
                .iter()
                .chain(&tables.direct)
                .map(Matcher::memory_usage)
                .sum::<usize>();
        eprintln!(
            "Mainland table load {:?}, retained buffer capacity {} bytes",
            start.elapsed(),
            capacity
        );
        for &(lo, hi) in &tables.ipv4 {
            assert!(covers(&tables.ipv4, lo) && covers(&tables.ipv4, hi));
        }
        for &(lo, hi) in &tables.ipv6 {
            assert!(covers(&tables.ipv6, lo) && covers(&tables.ipv6, hi));
        }
        assert!(capacity < 10 << 20);
    }

    #[test]
    fn domain_classes_conflicts_and_outside_addresses() {
        for host in [
            "223.5.5.5",
            "2400:3200::1",
            "::ffff:223.5.5.5",
            "WWW.BAIDU.COM.",
            "bilibili.com",
            "foo.example.cn",
            "api.blipsandchitz.me",
            "a.awsdns-cn-01.biz",
            "mi.com",
        ] {
            assert!(matches(host), "expected mainland match for {host}");
        }
        for host in [
            "8.8.8.8",
            "1.1.1.1",
            "::1",
            "::ffff:8.8.8.8",
            "2001:4860:4860::8888",
            "unknown.invalid",
            "github.com",
            "bad.baidu.com.example",
            "x.api.blipsandchitz.me",
            "alibabacloud.com",
            "c.mi.com",
            "foo.airbnb.cn",
            "google.cn",
            "fiftymvapi.baidu.com",
            "abc..cn",
        ] {
            assert!(!matches(host), "expected default proxy for {host}");
        }
    }

    #[test]
    fn missing_or_modified_tables_do_not_enable_direct_routing() {
        let root = std::env::temp_dir().join(format!("lyris-rules-{:016x}", rand::random::<u64>()));
        let dir = root.join("mainland");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&dir).unwrap();
        assert!(!Rules::shared(&root).ready());
        fs::write(dir.join("domains.idx"), b"invalid\tD\n").unwrap();
        fs::copy("rules/mainland/networks.idx", dir.join("networks.idx")).unwrap();
        let rules = Rules::shared(&root);
        assert!(!rules.ready());
        assert!(!rules.matches("example.invalid", None));
        assert!(!rules.matches("223.5.5.5", "223.5.5.5".parse().ok()));
        fs::remove_dir_all(root).unwrap();
    }
}
