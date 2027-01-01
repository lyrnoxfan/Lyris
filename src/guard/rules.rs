//! The journal is a typed plan, never a shell script. The same plan generates
//! install and exact removal commands; its owner lock survives partial installs.
//!
//! Root mode uses bpf2socks exclusively. The privileged supervisor only keeps
//! the policy-route token for the IPv6 loopback prefix plus the bridge process;
//! there is no TPROXY mangle table or virtual TUN in this path.
use super::Options;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::PathBuf,
    process::Command,
    time::Duration,
};
#[derive(Serialize, Deserialize)]
#[cfg_attr(test, derive(Clone))]
struct Plan {
    uid: u32,
    tag: u32,
    boot: String,
    mark: u32,
    table: u32,
    priority: u32,
    v4: u16,
    // 0.3.25 and earlier always installed IPv6 token routing. Old journals
    // omit this field and therefore retain that cleanup behavior.
    #[serde(default = "ipv6_enabled")]
    ipv6: bool,
    // Old journals may omit `bpf` (legacy TPROXY/TUN plans). They remain
    // readable for diagnostics, but this version only applies bpf2socks plans.
    #[serde(default)]
    bpf: bool,
}

fn ipv6_enabled() -> bool {
    true
}
pub(super) struct Lease {
    _lock: File,
    plan: Plan,
}
impl Lease {
    pub(super) fn tag(&self) -> u32 {
        self.plan.tag
    }
    pub(super) fn table(&self) -> u32 {
        self.plan.table
    }
}
pub(super) fn root() -> PathBuf {
    #[cfg(test)]
    if let Some(dir) = std::env::var_os("LYRIS_TEST_STATE") {
        return PathBuf::from(dir);
    }
    #[cfg(target_os = "android")]
    {
        PathBuf::from("/data/adb/lyris")
    }
    #[cfg(not(target_os = "android"))]
    {
        PathBuf::from("/run/lyris")
    }
}
fn path(uid: u32) -> PathBuf {
    root().join(format!("{uid}.json"))
}
fn stop(uid: u32) -> PathBuf {
    root().join(format!("{uid}.stop"))
}
pub(super) fn stopping(uid: u32) -> bool {
    stop(uid).exists()
}
fn boot_id() -> Result<String> {
    let id = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let id = id.trim();
    ensure!(
        id.len() == 36 && id.bytes().all(|x| x.is_ascii_hexdigit() || x == b'-'),
        "missing boot identifier"
    );
    Ok(id.to_owned())
}
fn lock(uid: u32) -> Result<File> {
    ensure!(
        unsafe { libc::geteuid() } == 0 && uid >= 10000,
        "Root and application UID required"
    );
    if !root().exists() {
        DirBuilder::new().mode(0o700).create(root())?
    }
    let md = fs::symlink_metadata(root())?;
    ensure!(
        md.is_dir() && md.uid() == 0 && md.mode() & 0o077 == 0,
        "unsafe supervisor directory"
    );
    Ok(OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(root().join("guard.lock"))?)
}
pub(super) async fn wait_until_free(uid: u32) -> Result<()> {
    let file = lock(uid)?;
    tokio::time::timeout(Duration::from_secs(15), async {
        while file.try_lock().is_err() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .context("another guard is running")?;
    Ok(())
}
pub(super) fn program_path(program: &str) -> String {
    #[cfg(test)]
    if let Some(dir) = std::env::var_os("LYRIS_TEST_BIN") {
        return PathBuf::from(dir)
            .join(program)
            .to_string_lossy()
            .into_owned();
    }
    let dir = if cfg!(target_os = "android") {
        "/system/bin"
    } else {
        "/usr/sbin"
    };
    format!("{dir}/{program}")
}
fn tool(program: &str, args: &str) -> Result<String> {
    // Some Android iproute2 builds omit -N. Only retry read-only inventory
    // queries. The same exact ownership checks still gate every deletion.
    match invoke(program, args) {
        Err(_) if program == "ip" && args.contains(" -N ") && args.contains(" show") => {
            invoke(program, &args.replace(" -N ", " "))
        }
        r => r,
    }
}
fn invoke(program: &str, args: &str) -> Result<String> {
    let output = Command::new(program_path(program))
        .args(args.split_ascii_whitespace())
        .output()?;
    if !output.status.success() {
        bail!(
            "{program} {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(180)
                .collect::<String>()
        );
    }
    Ok(String::from_utf8(output.stdout)?)
}
fn tunnel_conflict(line: &str) -> bool {
    let Some((_, device)) = line.split_once(": ") else {
        return false;
    };
    let Some((name, flags)) = device.split_once(": ") else {
        return false;
    };
    let name = name.split('@').next().unwrap_or_default();
    // Android kernels may report dormant tunl0 or fallback devices as
    // UNKNOWN instead of DOWN. The administrative IFF_UP flag is authoritative.
    let up = flags
        .split_once('>')
        .is_none_or(|(set, _)| set.trim_start_matches('<').split(',').any(|f| f == "UP"));
    up && (name.starts_with("tun") || name.starts_with("wg"))
}

pub(super) fn check_tunnel() -> Result<()> {
    ensure!(
        !tool("ip", "link show")?.lines().any(tunnel_conflict),
        "VPN or tunnel interface active"
    );
    Ok(())
}

fn mark_value(v: &str) -> Option<u32> {
    if let Some(hex) = v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).ok()
    } else {
        v.parse().ok()
    }
}
const MARK_CANDIDATES: [u32; 10] = [29, 30, 28, 27, 26, 25, 24, 23, 22, 21];

fn occupied_marks(inventory: &str) -> u32 {
    let mut occupied = 0u32;
    // Android netd and OEM rules commonly emit broad masks such as
    // CONNMARK --nfmask 0xffffffff, MARK --set-xmark <val>/0xffffffff,
    // --set-xmark 0x0/0xffe00000, or --and-mark 0x0. Broad catch-all masks
    // (>=8 bits) must not claim the entire mark space, while narrow explicit
    // masks (e.g. netd 0x10000/0x20000) are still respected.
    for line in inventory.lines() {
        let mut words = line.split_ascii_whitespace();
        while let Some(op) = words.next() {
            if op == "--comment" {
                if let Some(first) = words.next()
                    && first.starts_with('"')
                    && !(first.len() > 1 && first.ends_with('"'))
                {
                    for next in words.by_ref() {
                        if next.ends_with('"') {
                            break;
                        }
                    }
                }
                continue;
            }
            if !matches!(
                op,
                "fwmark"
                    | "--mark"
                    | "--set-mark"
                    | "--set-xmark"
                    | "--tproxy-mark"
                    | "--and-mark"
                    | "--or-mark"
                    | "--xor-mark"
                    | "--nfmask"
            ) {
                continue;
            }
            let Some(spec) = words.next() else {
                continue;
            };
            let (raw_val, raw_mask) = spec
                .split_once('/')
                .map_or((spec, None), |(v, m)| (v, Some(m)));
            let Some(value) = mark_value(raw_val) else {
                continue;
            };
            let mask = match raw_mask {
                Some(m) => {
                    let Some(parsed) = mark_value(m) else {
                        continue;
                    };
                    Some(parsed)
                }
                None => None,
            };
            occupied |= match (op, mask) {
                ("--and-mark", None) => {
                    if value == 0 || (!value).count_ones() >= 8 {
                        0
                    } else {
                        !value
                    }
                }
                ("--nfmask", None) => {
                    if value.count_ones() >= 8 {
                        0
                    } else {
                        value
                    }
                }
                (_, Some(mask)) if mask == u32::MAX || mask.count_ones() >= 8 => value,
                (_, Some(mask)) => value | mask,
                _ => value,
            };
        }
    }
    occupied
}

fn used_tables(inventory: &str) -> std::collections::HashSet<u32> {
    let mut out = std::collections::HashSet::new();
    for line in inventory.lines() {
        let words: Vec<_> = line.split_ascii_whitespace().collect();
        for pair in words.windows(2) {
            if matches!(pair[0], "lookup" | "table")
                && let Ok(n) = pair[1].parse::<u32>()
            {
                out.insert(n);
            }
        }
    }
    out
}

fn used_priorities(inventory: &str) -> std::collections::HashSet<u32> {
    let mut out = std::collections::HashSet::new();
    for line in inventory.lines() {
        if let Some(first) = line.split_ascii_whitespace().next()
            && let Some(num) = first.strip_suffix(':')
            && let Ok(n) = num.parse::<u32>()
        {
            out.insert(n);
        }
    }
    out
}

pub(super) fn prepare(opt: &Options, v4: u16, ipv6: bool) -> Result<Lease> {
    use super::daemon::stage;
    stage(b'L')?;
    let file = lock(opt.uid)?;
    file.try_lock().context("active supervisor")?;
    if let Err(error) = remove(opt.uid) {
        // A leftover 0.3.21 TPROXY/Root TUN journal that could not be rolled
        // back must not be silently ignored: starting bpf2socks next to live
        // mangle rules would black-hole every marked packet.
        super::daemon::stage(b'X')?;
        return Err(error);
    }
    let _ = fs::remove_file(stop(opt.uid));
    stage(b'N')?;
    let links = tool("ip", "link show")?;
    stage(b'V')?;
    ensure!(!links.lines().any(tunnel_conflict), "active VPN or tunnel");
    stage(b'I')?;
    let primary_family = if ipv6 { "-6" } else { "-4" };
    let secondary_family = if ipv6 { "-4" } else { "-6" };
    let ip_rules = tool("ip", &format!("{primary_family} -N rule show"))?;
    stage(b'T')?;
    let route_rules = tool("ip", &format!("{primary_family} -N route show table all"))?;
    stage(b'M')?;
    let mut mark_inventory = ip_rules;
    // Existing IPv6 policy rules may carry unrelated marks. Keep both views
    // so picking a mark/table never collides with another proxy or OEM rule.
    if let Ok(extra) = tool("ip", &format!("{secondary_family} -N rule show")) {
        mark_inventory.push_str(&extra);
    }
    let occupied = occupied_marks(&mark_inventory);
    let mark = MARK_CANDIDATES
        .into_iter()
        .map(|bit| 1u32 << bit)
        .find(|m| m & occupied == 0)
        .context("no unclaimed fwmark bit")?;
    stage(b'T')?;
    let mut route_inventory = route_rules;
    if let Ok(extra) = tool("ip", &format!("{secondary_family} -N route show table all")) {
        route_inventory.push_str(&extra);
    }
    let tables = used_tables(&route_inventory);
    let table = (28000..29000)
        .find(|i| !tables.contains(i))
        .context("routing tables in use")?;
    let priorities = used_priorities(&route_inventory);
    let priority = (9050..9100)
        .find(|i| !priorities.contains(i))
        .context("routing priority in use")?;
    stage(b'J')?;
    let p = Plan {
        uid: opt.uid,
        tag: rand::random(),
        boot: boot_id()?,
        mark,
        table,
        priority,
        v4,
        ipv6,
        bpf: true,
    };
    let temp = root().join(format!("{}.tmp", p.tag));
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    f.write_all(&serde_json::to_vec(&p)?)?;
    f.sync_all()?;
    fs::rename(temp, path(p.uid))?;
    File::open(root())?.sync_all()?;
    Ok(Lease {
        _lock: file,
        plan: p,
    })
}
impl Plan {
    fn valid(&self) -> bool {
        self.bpf
            && (28000..29000).contains(&self.table)
            && (9050..9100).contains(&self.priority)
            && self.mark.is_power_of_two()
            && (21..31).contains(&self.mark.trailing_zeros())
            && self.v4 > 0
    }

    // bpf2socks rewrites IPv6 traffic to its /64 ULA token prefix. Unlike
    // 127.128.0.0/9, Linux does not have a built-in local route for it.
    const BPF_TOKEN_V6: &str = "fd7a:7374:6572:6973::/64";

    fn bpf_policy_present(&self, rules: &str) -> bool {
        if !self.ipv6 {
            return true;
        }
        let priority = format!("{}:", self.priority);
        let table = self.table.to_string();
        rules.lines().any(|line| {
            line.split_ascii_whitespace().eq([
                &*priority,
                "from",
                "all",
                "to",
                Self::BPF_TOKEN_V6,
                "lookup",
                &*table,
            ])
        })
    }

    fn bpf_route_present(&self, routes: &str) -> bool {
        if !self.ipv6 {
            return true;
        }
        let table = self.table.to_string();
        routes.lines().any(|line| {
            let fields: Vec<_> = line.split_ascii_whitespace().collect();
            matches!(
                &*fields,
                ["2" | "local", Self::BPF_TOKEN_V6, "dev", "lo", ..]
            ) && fields.windows(2).any(|v| v == ["table", &*table])
                && fields.windows(2).any(|v| v == ["proto", "242"])
        })
    }

    fn bpf_route(&self, op: &str) -> Vec<String> {
        if !self.ipv6 {
            return Vec::new();
        }
        vec![
            format!(
                "-6 route {op} local {} dev lo proto 242 table {}",
                Self::BPF_TOKEN_V6,
                self.table
            ),
            format!(
                "-6 rule {op} priority {} to {} lookup {}",
                self.priority,
                Self::BPF_TOKEN_V6,
                self.table
            ),
        ]
    }
}

pub(super) fn apply_bpf(l: &Lease) -> Result<()> {
    let p = &l.plan;
    ensure!(p.valid(), "invalid bridge plan");
    for route in p.bpf_route("add") {
        tool("ip", &route)?;
    }
    super::daemon::stage(b'Y')?;
    if p.ipv6 {
        ensure!(
            p.bpf_policy_present(&tool("ip", "-6 -N rule show")?)
                && p.bpf_route_present(&tool("ip", "-6 -N route show table all")?),
            "bpf IPv6 token routing verification failed"
        );
    }
    super::daemon::stage(b'A')?;
    Ok(())
}

// ---- Upgrade path: journals written by 0.3.21 and earlier -----------------
//
// 0.3.22 dropped the TPROXY/Root TUN installer but also its rollback, so an
// unclean 0.3.21 exit left a journal that made every later bpf2socks start
// fail. The removal path below is kept (and unit-tested) purely so upgrades
// and `lyris recover` can still retire an old session's exact rules.
#[derive(Deserialize)]
struct Journal {
    uid: u32,
    tag: u32,
    boot: String,
    mark: u32,
    table: u32,
    priority: u32,
    v4: u16,
    #[serde(default = "ipv6_enabled")]
    ipv6: bool,
    #[serde(default)]
    v6: Option<u16>,
    #[serde(default)]
    downstream: Vec<String>,
    #[serde(default)]
    bpf: bool,
    #[serde(default)]
    redirect_tcp: bool,
    #[serde(default)]
    root_tun: bool,
}
fn valid_dev(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 15
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}
impl Journal {
    fn sane(&self) -> bool {
        self.uid >= 10000
            && self.mark.is_power_of_two()
            && (21..31).contains(&self.mark.trailing_zeros())
            && (28000..29000).contains(&self.table)
            && (9050..9100).contains(&self.priority)
            && self.downstream.len() <= 16
            && self.downstream.iter().all(|d| valid_dev(d))
    }
    fn plan(&self) -> Plan {
        Plan {
            uid: self.uid,
            tag: self.tag,
            boot: self.boot.clone(),
            mark: self.mark,
            table: self.table,
            priority: self.priority,
            v4: self.v4,
            ipv6: self.ipv6,
            bpf: self.bpf,
        }
    }
    fn out_chain(&self) -> String {
        format!("LYR_O{:08x}", self.tag)
    }
    fn pre_chain(&self) -> String {
        format!("LYR_P{:08x}", self.tag)
    }
    fn share_chain(&self) -> String {
        format!("LYR_S{:08x}", self.tag)
    }
    fn tun_name(&self) -> String {
        format!("lyr{:08x}", self.tag)
    }
    fn hooks(&self) -> Vec<String> {
        let out = self.out_chain();
        if self.root_tun {
            return vec![format!("OUTPUT -j {out}")];
        }
        let pre = self.pre_chain();
        let share = self.share_chain();
        let mut hooks = vec![format!("PREROUTING -i lo -j {pre}")];
        for dev in &self.downstream {
            hooks.push(format!("PREROUTING -i {dev} -j {share}"));
        }
        hooks.push(format!("OUTPUT -j {out}"));
        hooks
    }
    fn route(&self, six: bool, op: &str) -> [String; 2] {
        let family = if six { "-6" } else { "-4" };
        let via = if self.root_tun {
            format!("default dev {}", self.tun_name())
        } else {
            "local default dev lo".to_owned()
        };
        [
            format!("{family} route {op} {via} proto 242 table {}", self.table),
            format!(
                "{family} rule {op} priority {} fwmark {:#x}/{:#x} lookup {}",
                self.priority, self.mark, self.mark, self.table
            ),
        ]
    }
    fn policy_present(&self, rules: &str) -> bool {
        let priority = format!("{}:", self.priority);
        let mark = format!("{0:#x}/{0:#x}", self.mark);
        let table = self.table.to_string();
        rules.lines().any(|line| {
            line.split_ascii_whitespace().eq([
                &*priority, "from", "all", "fwmark", &*mark, "lookup", &*table,
            ])
        })
    }
    fn route_present(&self, routes: &str) -> bool {
        let table = self.table.to_string();
        routes.lines().any(|line| {
            let fields: Vec<_> = line.split_ascii_whitespace().collect();
            if self.root_tun {
                let dest = match fields.first() {
                    Some(&"1" | &"unicast") => 1,
                    _ => 0,
                };
                return matches!(fields.get(dest), Some(&"default" | &"0.0.0.0/0" | &"::/0"))
                    && fields.windows(2).any(|v| v == ["dev", &*self.tun_name()])
                    && fields.windows(2).any(|v| v == ["table", &*table])
                    && fields.windows(2).any(|v| v == ["proto", "242"]);
            }
            matches!(
                &*fields,
                [
                    "2" | "local",
                    "default" | "0.0.0.0/0" | "::/0",
                    "dev",
                    "lo",
                    ..
                ]
            ) && fields.windows(2).any(|v| v == ["table", &*table])
                && fields.windows(2).any(|v| v == ["proto", "242"])
        })
    }
    fn redirect(&self, op: &str) -> String {
        format!(
            "-w 2 -t nat {op} OUTPUT -p tcp -m mark --mark {:#x}/{:#x} -m comment --comment LYR_R{:08x} -j REDIRECT --to-ports {}",
            self.mark, self.mark, self.tag, self.v4
        )
    }
}
fn xt(six: bool) -> &'static str {
    match (cfg!(target_os = "android"), six) {
        (true, false) => "iptables",
        (true, true) => "ip6tables",
        (false, false) => "iptables-legacy",
        (false, true) => "ip6tables-legacy",
    }
}
fn families(v6: Option<u16>) -> impl Iterator<Item = bool> {
    [false, true]
        .into_iter()
        .filter(move |six| !*six || v6.is_some())
}
fn owned_chain(line: &str) -> Option<String> {
    line.split_ascii_whitespace().find_map(|word| {
        let rest = word.strip_prefix("LYR_")?;
        let (kind, hex) = rest.split_at(1);
        (matches!(kind, "O" | "P" | "S")
            && hex.len() == 8
            && hex.bytes().all(|c| c.is_ascii_hexdigit()))
        .then(|| word.to_owned())
    })
}

fn remove_legacy(j: &Journal) -> Result<()> {
    let mut failed = false;
    for six in families(j.v6) {
        let call = |text: &str| tool(xt(six), &format!("-w 2 -t mangle {text}"));
        for hook in j.hooks().into_iter().rev() {
            if call(&format!("-C {hook}")).is_ok() && call(&format!("-D {hook}")).is_err() {
                failed = true;
            }
        }
        let family = if six { "-6" } else { "-4" };
        let rules = || tool("ip", &format!("{family} -N rule show"));
        let routes = || tool("ip", &format!("{family} -N route show table all"));
        let [route, rule] = j.route(six, "del");
        if rules().is_ok_and(|s| j.policy_present(&s)) {
            let _ = tool("ip", &rule);
        }
        if routes().is_ok_and(|s| j.route_present(&s)) {
            let _ = tool("ip", &route);
        }
        // Delete this session's chain entries in reverse order, then the
        // chains. Never flush a table or another tool's chain.
        for chain in [j.out_chain(), j.pre_chain(), j.share_chain()] {
            let Ok(listing) = call(&format!("-S {chain}")) else {
                continue;
            };
            for line in listing.lines().rev() {
                if let Some(spec) = line.strip_prefix("-A ")
                    && call(&format!("-D {spec}")).is_err()
                {
                    failed = true;
                }
            }
            if call(&format!("-X {chain}")).is_err() {
                failed = true;
            }
        }
        let (out, pre, share) = (j.out_chain(), j.pre_chain(), j.share_chain());
        failed |= call("-S").map_or(true, |s| {
            s.contains(&out) || s.contains(&pre) || s.contains(&share)
        });
        failed |= rules().map_or(true, |s| j.policy_present(&s));
        failed |= routes().map_or(true, |s| j.route_present(&s));
    }
    if j.redirect_tcp {
        let tag = format!("LYR_R{:08x}", j.tag);
        let inventory = || tool(xt(false), "-w 2 -t nat -S OUTPUT");
        if inventory().is_ok_and(|s| s.contains(&tag)) {
            let _ = tool(xt(false), &j.redirect("-D"));
        }
        failed |= inventory().map_or(true, |s| s.contains(&tag));
    }
    if j.root_tun {
        let tun = j.tun_name();
        if tool("ip", &format!("link show dev {tun}")).is_ok() {
            let _ = tool("ip", &format!("link del dev {tun}"));
        }
    }
    ensure!(!failed, "legacy cleanup incomplete, journal retained");
    Ok(())
}
// No journal, but unmistakable leftovers of an earlier Lyris TPROXY session.
// Only our own `LYR_[OPS]` chains and `LYR_R` nat comments are touched.
fn sweep_orphans() -> Result<()> {
    for six in [false, true] {
        let call = |text: &str| tool(xt(six), &format!("-w 2 -t mangle {text}"));
        let Ok(all) = call("-S") else {
            continue;
        };
        let owned: Vec<String> = all.lines().filter_map(owned_chain).collect();
        if owned.is_empty() {
            continue;
        }
        for line in all.lines().rev() {
            let Some(spec) = line.strip_prefix("-A ") else {
                continue;
            };
            if spec.starts_with("LYR_") {
                continue;
            }
            if spec
                .split_ascii_whitespace()
                .any(|word| owned.iter().any(|chain| chain == word))
                && call(&format!("-D {spec}")).is_err()
            {
                bail!("orphan hook removal failed");
            }
        }
        for chain in &owned {
            if let Ok(listing) = call(&format!("-S {chain}")) {
                for line in listing.lines().rev() {
                    if let Some(spec) = line.strip_prefix("-A ") {
                        let _ = call(&format!("-D {spec}"));
                    }
                }
            }
            let _ = call(&format!("-X {chain}"));
        }
        if call("-S").is_ok_and(|s| s.lines().any(|l| owned_chain(l).is_some())) {
            bail!("orphan chain cleanup incomplete");
        }
    }
    let nat = || tool(xt(false), "-w 2 -t nat -S OUTPUT");
    if let Ok(listing) = nat() {
        for line in listing.lines().rev() {
            let Some(spec) = line.strip_prefix("-A ") else {
                continue;
            };
            if spec
                .split_ascii_whitespace()
                .any(|w| w.starts_with("LYR_R"))
            {
                let _ = tool(xt(false), &format!("-w 2 -t nat -D {spec}"));
            }
        }
        if nat().is_ok_and(|s| s.contains("LYR_R")) {
            bail!("orphan nat cleanup incomplete");
        }
    }
    Ok(())
}
fn remove_bpf(p: &Plan) -> Result<()> {
    ensure!(p.valid(), "invalid bridge plan");
    super::bridge::cleanup(p.uid, p.tag)?;
    if p.ipv6 {
        let rules = || tool("ip", "-6 -N rule show");
        let routes = || tool("ip", "-6 -N route show table all");
        let route = p.bpf_route("del");
        for command in route.into_iter().rev() {
            if command.contains(" rule del ") && rules().is_ok_and(|s| p.bpf_policy_present(&s))
                || command.contains(" route del ")
                    && routes().is_ok_and(|s| p.bpf_route_present(&s))
            {
                let _ = tool("ip", &command);
            }
        }
        let failed = rules().map_or(true, |s| p.bpf_policy_present(&s))
            || routes().map_or(true, |s| p.bpf_route_present(&s));
        ensure!(!failed, "bpf route cleanup incomplete, journal retained");
    }
    Ok(())
}
fn remove(uid: u32) -> Result<()> {
    if !path(uid).exists() {
        return sweep_orphans();
    }
    let j: Journal = serde_json::from_reader(File::open(path(uid))?)?;
    ensure!(j.uid == uid && j.sane(), "invalid recovery plan");
    if j.boot != boot_id()? {
        // iptables and policy routes are ephemeral. Never target new-boot resources.
        fs::remove_file(path(uid))?;
        File::open(root())?.sync_all()?;
        return Ok(());
    }
    if j.bpf {
        remove_bpf(&j.plan())?;
    } else {
        remove_legacy(&j)?;
    }
    fs::remove_file(path(uid))?;
    File::open(root())?.sync_all()?;
    Ok(())
}
pub(super) fn cleanup(l: &Lease) -> Result<()> {
    remove(l.plan.uid)
}
pub fn recover(uid: u32) -> Result<()> {
    let f = lock(uid)?;
    if f.try_lock().is_err() {
        File::create(stop(uid))?;
        for _ in 0..60 {
            std::thread::sleep(Duration::from_millis(100));
            if f.try_lock().is_ok() {
                return remove(uid);
            }
        }
        bail!("guard still holds recovery lock");
    }
    remove(uid)
}
pub fn watch(uid: u32, tag: u32) -> Result<()> {
    let mut input = [0];
    if std::io::stdin().read_exact(&mut input).is_ok() && input[0] == 1 {
        return Ok(());
    }
    let f = lock(uid)?;
    for _ in 0..40 {
        if f.try_lock().is_ok() {
            if path(uid).exists() {
                let journal: Journal = serde_json::from_reader(File::open(path(uid))?)?;
                if journal.tag == tag {
                    return remove(uid);
                }
            }
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // The owner still holds the lock. It may already be a new generation.
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_inventory() {
        assert_eq!(
            occupied_marks(
                "-A OUTPUT -j MARK --and-mark 0xffefffff\n-A o -m connmark --mark 0x0/0x200000\nfwmark 0x10000/0x1ffff\n--uid-owner 0xffffffff"
            ),
            0x310000
        );
        assert_eq!(occupied_marks("fwmark bad"), 0);
        assert!(!tunnel_conflict("3: tun0: <NOARP> mtu 1440 state UNKNOWN"));
    }

    #[test]
    fn kernel_fallback_is_not_an_active_vpn() {
        assert!(!tunnel_conflict(
            "2: tunl0@NONE: <NOARP> mtu 1480 state DOWN mode DEFAULT"
        ));
        assert!(tunnel_conflict(
            "2: tunl0@NONE: <UP,NOARP> mtu 1480 state UNKNOWN"
        ));
        assert!(tunnel_conflict(
            "3: tun0: <UP,POINTOPOINT> mtu 1500 state UNKNOWN"
        ));
        assert!(tunnel_conflict("4: wg0: <UP> mtu 1400 state UNKNOWN"));
        assert!(!tunnel_conflict("5: wlan0: <UP> mtu 1500 state UP"));
    }

    #[test]
    fn bpf_plan_only_owns_token_routes() {
        let plan = Plan {
            uid: 10101,
            tag: 5,
            boot: "test".into(),
            priority: 9060,
            mark: 1 << 29,
            table: 28400,
            v4: 8088,
            ipv6: true,
            bpf: true,
        };
        assert!(plan.valid());
        assert!(
            plan.bpf_policy_present("9060:\tfrom all to fd7a:7374:6572:6973::/64 lookup 28400")
        );
        assert!(
            !plan.bpf_policy_present("9060:\tfrom all to fd7a:7374:6572:6973::/64 lookup 284001")
        );
        assert!(plan.bpf_route_present(
            "2 fd7a:7374:6572:6973::/64 dev lo table 28400 proto 242 metric 1024 pref medium"
        ));
        assert!(!plan.bpf_route_present(
            "2 fd7a:7374:6572:6973::/64 dev lo table 28400 proto 241 metric 1024 pref medium"
        ));
        assert_eq!(
            plan.bpf_route("add")
                .iter()
                .map(|a| a.replace(" add ", " del "))
                .collect::<Vec<_>>(),
            plan.bpf_route("del")
        );
        let mut v4_only = plan.clone();
        v4_only.ipv6 = false;
        assert!(v4_only.bpf_route("add").is_empty());
        assert!(v4_only.bpf_policy_present(""));
        assert!(v4_only.bpf_route_present(""));
        // Legacy TPROXY/TUN journals remain parseable but are never applied.
        let legacy: Plan = serde_json::from_str(
            r#"{"uid":10101,"tag":5,"boot":"test","mark":33554432,"table":28400,"priority":9060,"v4":8088,"v6":9099,"include":[],"exclude":[],"lan":true,"bpf":false,"root_tun":true,"redirect_tcp":false,"capture_root_dns":false}"#,
        )
        .unwrap();
        assert!(legacy.ipv6);
        assert!(!legacy.valid());
    }

    #[test]
    fn pre_0322_journals_are_read_for_cleanup_but_not_reused() {
        let legacy_tproxy: Journal = serde_json::from_str(
            r#"{"uid":10101,"tag":5,"boot":"test","mark":536870912,"table":28400,"priority":9060,"v4":8088,"v6":9099,"include":[],"exclude":[],"lan":true,"downstream":[],"bpf":false,"capture_root_dns":false,"redirect_tcp":true,"root_tun":false}"#,
        )
        .unwrap();
        assert!(legacy_tproxy.sane());
        assert!(!legacy_tproxy.plan().valid());
        assert_eq!(legacy_tproxy.out_chain(), "LYR_O00000005");
        assert!(legacy_tproxy.redirect_tcp);

        let legacy_tun: Journal = serde_json::from_str(
            r#"{"uid":10101,"tag":9,"boot":"test","mark":536870912,"table":28401,"priority":9061,"v4":0,"v6":0,"include":[],"exclude":[],"lan":false,"downstream":[],"bpf":false,"capture_root_dns":false,"redirect_tcp":false,"root_tun":true}"#,
        )
        .unwrap();
        assert!(legacy_tun.sane());
        assert_eq!(legacy_tun.tun_name(), "lyr00000009");
        assert!(legacy_tun.root_tun);
    }

    #[test]
    fn ipv4_only_bpf_journal_does_not_restore_ipv6_cleanup() {
        let journal: Journal = serde_json::from_str(
            r#"{"uid":10101,"tag":11,"boot":"test","mark":536870912,"table":28402,"priority":9062,"v4":8088,"ipv6":false,"bpf":true}"#,
        )
        .unwrap();
        assert!(journal.sane());
        assert!(!journal.plan().ipv6);
        assert!(journal.plan().bpf_route("del").is_empty());
        let legacy_bpf: Journal = serde_json::from_str(
            r#"{"uid":10101,"tag":12,"boot":"test","mark":536870912,"table":28403,"priority":9063,"v4":8088,"bpf":true}"#,
        )
        .unwrap();
        assert!(legacy_bpf.sane());
        assert!(legacy_bpf.plan().ipv6);
        assert_eq!(legacy_bpf.plan().bpf_route("del").len(), 2);
    }

    #[test]
    fn android_mangle_full_masks_do_not_exhaust_pool() {
        let inventory = "\
-A oem_mangle_out -j CONNMARK --restore-mark --nfmask 0xffffffff --ctmask 0xffffffff
-A oem_mangle_post -j CONNMARK --save-mark --nfmask 0xffe00000 --ctmask 0xffe00000
-A qcom_qos -m comment --comment \"oem fwmark qos\" -j MARK --set-xmark 0x100/0xffffffff
-A qcom_clear -j MARK --set-xmark 0x0/0xfff00000
-A oplus_sla -j MARK --set-xmark 0x0/0x3fffffff
-A legacy_clear -j MARK --and-mark 0x0
-A partial_connmark -j CONNMARK --restore-mark --nfmask 0x00400000 --ctmask 0x00400000
10500: from all fwmark 0x0/0xffff lookup 100
13000: from all fwmark 0x10064/0x1ffff lookup 1024
14000: from all fwmark 0xc0000/0xd0000 lookup 1025
15000: from all fwmark 0x0/0x20000 lookup 1026
16000: from all fwmark 0x0/0x100000 lookup 1027";
        let occupied = occupied_marks(inventory);
        assert_eq!(occupied & (1 << 22), 1 << 22);
        assert_eq!(occupied & (1 << 29), 0);
        let mark = MARK_CANDIDATES
            .into_iter()
            .map(|bit| 1u32 << bit)
            .find(|m| m & occupied == 0);
        assert_eq!(mark, Some(1 << 29));

        let tables = used_tables(
            "100: from all lookup 28000\nlocal 10.0.0.1 dev lo table 28001\n# comment 28002",
        );
        assert!(tables.contains(&28000));
        assert!(tables.contains(&28001));
        assert!(!tables.contains(&28002));

        let prios = used_priorities(
            "9050: from all lookup 100\n32766: from all to 2001:db8:9051::/48 lookup main",
        );
        assert!(prios.contains(&9050));
        assert!(!prios.contains(&9051));
    }

    #[test]
    fn legacy_unknown_plan_fields_are_tolerated_but_not_valid() {
        let parsed: Plan = serde_json::from_str(
            r#"{"uid":1,"tag":2,"boot":"b","mark":1,"table":28000,"priority":9050,"v4":1,"bpf":false,"future":1}"#,
        )
        .unwrap();
        assert!(!parsed.valid());
    }
}
