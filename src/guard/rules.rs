//! The journal is a typed plan, never a shell script. The same plan generates
//! install and exact removal commands; its owner lock survives partial installs.
use super::Options;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(Clone))]
struct Plan {
    uid: u32,
    tag: u32,
    boot: String,
    mark: u32,
    table: u32,
    priority: u32,
    v4: u16,
    v6: Option<u16>,
    include: Vec<u32>,
    exclude: Vec<u32>,
    lan: bool,
    #[serde(default)]
    downstream: Vec<String>,
    #[serde(default)]
    bpf: bool,
    // Old journals must regenerate the original unconditional UID 0 exemption.
    #[serde(default)]
    capture_root_dns: bool,
    // Only new journals may own an IPv4 nat OUTPUT rule.
    #[serde(default)]
    redirect_tcp: bool,
    #[serde(default)]
    root_tun: bool,
}
pub(super) struct Lease {
    _lock: File,
    plan: Plan,
}
impl Lease {
    // Only the privileged supervisor creates the interface. The unprivileged
    // core receives a single non-persistent FD on its private health channel.
    pub(super) async fn attach_tun(&self, session: &mut tokio::net::UnixStream) -> Result<()> {
        use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags, sendmsg};
        use std::{
            io::IoSlice,
            mem::MaybeUninit,
            os::fd::{AsFd, AsRawFd},
        };
        use tokio::io::{AsyncReadExt, Interest};
        ensure!(self.plan.root_tun && self.plan.valid(), "invalid TUN plan");
        let name = self.plan.tun_name();
        let path = if cfg!(target_os = "android") {
            "/dev/tun"
        } else {
            "/dev/net/tun"
        };
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(path)?;
        // SAFETY: ifreq is zero-valid. The fixed-length ASCII name leaves a
        // trailing NUL, and TUN_EXCL forbids attaching to a preexisting device.
        unsafe {
            let mut req: libc::ifreq = std::mem::zeroed();
            for (out, b) in req.ifr_name.iter_mut().zip(name.bytes()) {
                *out = b as libc::c_char;
            }
            req.ifr_ifru.ifru_flags =
                (libc::IFF_TUN | libc::IFF_NO_PI | libc::IFF_TUN_EXCL) as libc::c_short;
            if libc::ioctl(file.as_raw_fd(), libc::TUNSETIFF, &mut req) < 0 {
                return Err(std::io::Error::last_os_error().into());
            }
        }
        tool(
            "ip",
            &format!("link set dev {name} mtu {} up", crate::vpn::MTU),
        )?;
        // Strict reverse-path filtering would discard replies whose source
        // normally routes over the uplink. Only change this temporary device.
        let rp = format!("/proc/sys/net/ipv4/conf/{name}/rp_filter");
        if [&rp[..], "/proc/sys/net/ipv4/conf/all/rp_filter"]
            .into_iter()
            .any(|path| fs::read_to_string(path).is_ok_and(|v| v.trim() == "1"))
        {
            fs::write(&rp, "2")?;
        }
        let n = session
            .async_io(Interest::WRITABLE, || {
                let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
                let fds = [file.as_fd()];
                let mut control = SendAncillaryBuffer::new(&mut space);
                if !control.push(SendAncillaryMessage::ScmRights(&fds)) {
                    return Err(std::io::ErrorKind::InvalidData.into());
                }
                sendmsg(
                    &*session,
                    &[IoSlice::new(&[1])],
                    &mut control,
                    SendFlags::NOSIGNAL,
                )
                .map_err(Into::into)
            })
            .await?;
        ensure!(
            n == 1 && session.read_u8().await? == 1,
            "TUN handoff failed"
        );
        Ok(())
    }
    pub(super) fn sharing(&self) -> bool {
        !self.plan.downstream.is_empty()
    }
    pub(super) fn check_sharing(&self) -> Result<()> {
        if self.sharing() {
            let state = tethering()?;
            ensure!(
                self.plan.downstream.iter().all(|dev| state.contains(dev)),
                "sharing stopped"
            );
        }
        Ok(())
    }
    pub(super) fn tag(&self) -> u32 {
        self.plan.tag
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
// Different Android users share the mangle table and policy routing space.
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
fn program_path(program: &str) -> String {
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
fn xt(v6: bool) -> &'static str {
    match (cfg!(target_os = "android"), v6) {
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
// Never flush mangle or a whole chain. Apply one COMMIT containing only
// exact tagged operations. Fallback to individual commands on older ROMs.
fn transaction(six: bool, entries: &[String]) -> Result<()> {
    let path = program_path(&format!("{}-restore", xt(six)));
    let mut child = Command::new(path)
        .args(["-w", "2", "--noflush"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let batch = format!("*mangle\n{}\nCOMMIT\n", entries.join("\n"));
    let written = child
        .stdin
        .take()
        .context("no restore input")?
        .write_all(batch.as_bytes());
    let status = child.wait()?;
    written?;
    ensure!(status.success(), "mangle transaction failed");
    Ok(())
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

fn kind(dev: &str) -> Option<&'static str> {
    if dev.is_empty()
        || dev.len() > 15
        || !dev
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    [
        ("wifi", &["wlan", "ap", "softap"][..]),
        ("usb", &["rndis", "usb", "ncm"]),
        ("bluetooth", &["bnep", "bt-pan"]),
        ("ethernet", &["eth"]),
    ]
    .into_iter()
    .find(|(_, prefixes)| prefixes.iter().any(|prefix| dev.starts_with(prefix)))
    .map(|(kind, _)| kind)
}

// Only the current-state block is authoritative. Ignore historical state
// transitions, upstream Wi-Fi and local-only hotspots. Never pass dump text to a shell.
fn tethered(snapshot: &str) -> Vec<String> {
    let mut devices = Vec::new();
    let mut current = false;
    for line in snapshot.lines().map(str::trim) {
        if line == "Tether state:" {
            current = true;
            continue;
        }
        if !current || line.is_empty() {
            continue;
        }
        let Some((name, status)) = line.split_once(" - ") else {
            break;
        };
        if kind(name).is_some()
            && status == "TetheredState - lastError = 0"
            && !devices.iter().any(|n| n == name)
        {
            devices.push(name.to_owned());
        }
    }
    devices
}
fn tethering() -> Result<Vec<String>> {
    ensure!(cfg!(target_os = "android"), "Android tethering required");
    Ok(tethered(&tool("dumpsys", "-t 2 tethering")?))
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
    // Android netd and OEM mangle/rule chains commonly emit broad masks such as
    // CONNMARK --nfmask 0xffffffff, MARK --set-xmark <val>/0xffffffff (canonical
    // iptables -S format for --set-mark), --set-xmark 0x0/0xffe00000, or
    // --and-mark 0x0. Broad catch-all masks (>=8 bits) must not claim the
    // entire mark space, while narrow explicit masks (e.g. netd 0x10000/0x20000
    // or another proxy's mark bits) are still respected.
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

pub(super) fn prepare(opt: &Options, v4: u16, v6: Option<u16>) -> Result<Lease> {
    use super::daemon::stage;
    stage(b'L')?;
    let file = lock(opt.uid)?;
    file.try_lock().context("active supervisor")?;
    if path(opt.uid).exists() {
        remove(opt.uid)?;
    }
    let _ = fs::remove_file(stop(opt.uid));
    ensure!(
        opt.include.len() + opt.exclude.len() <= 512,
        "UID list too long"
    );
    stage(b'N')?;
    let links = tool("ip", "link show")?;
    stage(b'V')?;
    ensure!(!links.lines().any(tunnel_conflict), "active VPN or tunnel");
    let mut downstream = Vec::new();
    if !opt.share.is_empty() {
        stage(b'H')?;
        downstream = tethering()?
            .into_iter()
            .filter(|d| kind(d).is_some_and(|k| opt.share.iter().any(|v| v == k)))
            .collect();
        ensure!(
            !downstream.is_empty() && downstream.len() <= 16,
            "no selected downstream"
        );
    }
    let mut mark_used = String::new();
    let mut route_used = String::new();
    if opt.bpf2socks {
        stage(b'I')?;
        let ip_rules = tool("ip", "-6 -N rule show")?;
        mark_used.push_str(&ip_rules);
        route_used.push_str(&ip_rules);
        stage(b'T')?;
        route_used.push_str(&tool("ip", "-6 -N route show table all")?);
    } else {
        for six in families(v6) {
            let family = if six { "-6" } else { "-4" };
            stage(if six { b'6' } else { b'4' })?;
            let rules = tool(xt(six), "-w 2 -t mangle -S")?;
            stage(b'X')?;
            ensure!(
                !rules.contains("-j TPROXY") && !rules.contains("LYR_"),
                "another transparent proxy is active"
            );
            mark_used.push_str(&rules);
            stage(b'I')?;
            let ip_rules = tool("ip", &format!("{family} -N rule show"))?;
            mark_used.push_str(&ip_rules);
            route_used.push_str(&ip_rules);
            stage(b'T')?;
            route_used.push_str(&tool("ip", &format!("{family} -N route show table all"))?);
        }
    }
    stage(b'M')?;
    let occupied = occupied_marks(&mark_used);
    let mark = MARK_CANDIDATES
        .into_iter()
        .map(|bit| 1u32 << bit)
        .find(|m| m & occupied == 0)
        .context("no unclaimed fwmark bit")?;
    stage(b'T')?;
    let tables = used_tables(&route_used);
    let table = (28000..29000)
        .find(|i| !tables.contains(i))
        .context("routing tables in use")?;
    let priorities = used_priorities(&route_used);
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
        v6,
        include: opt.include.clone(),
        exclude: opt.exclude.clone(),
        lan: opt.lan,
        bpf: opt.bpf2socks,
        root_tun: opt.root_tun,
        redirect_tcp: !opt.root_tun
            && !opt.bpf2socks
            && downstream.is_empty()
            && opt.include.is_empty()
            && opt.exclude.is_empty()
            && tool(xt(false), "-w 2 -t nat -S OUTPUT").is_ok(),
        downstream,
        capture_root_dns: !opt.bpf2socks && opt.include.is_empty() && opt.exclude.is_empty(),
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
        (28000..29000).contains(&self.table)
            && (9050..9100).contains(&self.priority)
            && self.mark.is_power_of_two()
            && (21..31).contains(&self.mark.trailing_zeros())
            && self.downstream.len() <= 16
            && self.downstream.iter().all(|d| kind(d).is_some())
            && (self.downstream.is_empty()
                || (!self.bpf && self.include.is_empty() && self.exclude.is_empty()))
            && (if self.root_tun {
                !self.bpf
                    && !self.redirect_tcp
                    && self.downstream.is_empty()
                    && self.include.is_empty()
                    && self.exclude.is_empty()
                    && self.v4 == 0
                    && self.v6.unwrap_or_default() == 0
            } else {
                self.v4 > 0 && self.v6 != Some(0)
            })
            && self.include.len() + self.exclude.len() <= 512
            && (self.include.is_empty() || self.exclude.is_empty())
    }

    // Numeric iproute2 output avoids aliases supplied by a local rt_tables
    // or rt_protos file. A table number alone does not establish ownership.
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

    fn tun_name(&self) -> String {
        format!("lyr{:08x}", self.tag)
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
                    && fields.windows(2).any(|v| v == ["dev", &self.tun_name()])
                    && fields.windows(2).any(|v| v == ["table", &table])
                    && fields.windows(2).any(|v| v == ["proto", "242"]);
            }
            // RTN_LOCAL is printed as 2 with ip -N. Some builds still print "local".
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

    // bpf2socks rewrites IPv6 traffic to its /64 ULA token prefix. Unlike
    // 127.128.0.0/9, Linux does not have a built-in local route for it.
    const BPF_TOKEN_V6: &str = "fd7a:7374:6572:6973::/64";

    fn bpf_policy_present(&self, rules: &str) -> bool {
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

    fn bpf_route(&self, op: &str) -> [String; 2] {
        [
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

    fn chains(&self) -> (String, String) {
        (
            format!("LYR_O{:08x}", self.tag),
            format!("LYR_P{:08x}", self.tag),
        )
    }
    fn route(&self, six: bool, op: &str) -> [String; 2] {
        let family = if six { "-6" } else { "-4" };
        let mark = self.mark;
        let via = if self.root_tun {
            format!("default dev {}", self.tun_name())
        } else {
            "local default dev lo".to_owned()
        };
        [
            format!("{family} route {op} {via} proto 242 table {}", self.table),
            format!(
                "{family} rule {op} priority {} fwmark {mark:#x}/{mark:#x} lookup {}",
                self.priority, self.table
            ),
        ]
    }
    // Match only packets already selected by our mangle OUTPUT policy.
    // REDIRECT uses conntrack for the reverse path, avoiding transparent
    // TCP replies with a non-local source on Android. Leave UDP untouched.
    fn redirect(&self, op: &str) -> String {
        let mark = self.mark;
        format!(
            "-w 2 -t nat {op} OUTPUT -p tcp -m mark --mark {mark:#x}/{mark:#x} -m comment --comment LYR_R{:08x} -j REDIRECT --to-ports {}",
            self.tag, self.v4
        )
    }
    fn hooks(&self) -> Vec<String> {
        let (out, pre) = self.chains();
        if self.root_tun {
            return vec![format!("OUTPUT -j {out}")];
        }
        let mut hooks = vec![format!("PREROUTING -i lo -j {pre}")];
        for dev in &self.downstream {
            hooks.push(format!("PREROUTING -i {dev} -j LYR_S{:08x}", self.tag));
        }
        hooks.push(format!("OUTPUT -j {out}"));
        hooks
    }
    fn entries(&self, six: bool, port: u16) -> Vec<String> {
        let (out, pre) = self.chains();
        let m = self.mark;
        // The original egress device is known before MARK reroutes a packet.
        // Exempt all local destinations, including the phone's own Wi-Fi/
        // cellular addresses, without depending on an extra xt_addrtype module.
        let mut rules = vec![format!("-N {out}")];
        if !self.root_tun {
            rules.push(format!("-N {pre}"));
        }
        rules.push(format!("-A {out} -o lo -j RETURN"));
        let skip: &[&str] = if six {
            &["::/128", "::1/128", "fe80::/10", "ff00::/8"]
        } else {
            &[
                "0.0.0.0/8",
                "127.0.0.0/8",
                "169.254.0.0/16",
                "224.0.0.0/4",
                "255.255.255.255/32",
            ]
        };
        for cidr in skip {
            rules.push(format!("-A {out} -d {cidr} -j RETURN"));
        }
        // Exempt IPsec IKE / NAT-T used by carrier VoWiFi and system tunnels.
        for port in [500u16, 4500u16] {
            rules.push(format!("-A {out} -p udp --dport {port} -j RETURN"));
        }
        for uid in [self.uid].into_iter().chain(self.exclude.iter().copied()) {
            rules.push(format!("-A {out} -m owner --uid-owner {uid} -j RETURN"));
        }
        // Android netd can send DNS (53) and Private DNS DoT (853) as root.
        // Only global capture may intercept these shared queries. Keep all
        // other root traffic exempt.
        if self.capture_root_dns && self.include.is_empty() && self.exclude.is_empty() {
            let set = format!("-j MARK --set-xmark {m:#x}/{m:#x}");
            rules.push(format!(
                "-A {out} -m owner --uid-owner 0 -p udp --dport 53 {set}"
            ));
            rules.push(format!(
                "-A {out} -m owner --uid-owner 0 -p tcp --dport 53 {set}"
            ));
            rules.push(format!(
                "-A {out} -m owner --uid-owner 0 -p tcp --dport 853 {set}"
            ));
        }
        rules.push(format!("-A {out} -m owner --uid-owner 0 -j RETURN"));
        let mut destinations = vec![];
        if self.lan {
            let lan: &[&str] = if six {
                &["fc00::/7"]
            } else {
                &["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"]
            };
            for cidr in lan {
                for proto in ["tcp", "udp"] {
                    destinations.push(format!(
                        "-A {out} -p {proto} ! --dport 53 -d {cidr} -j RETURN"
                    ));
                }
            }
        }
        rules.extend(destinations);
        let address = if six { "::1" } else { "127.0.0.1" };
        for proto in ["tcp", "udp"] {
            let set = format!("-j MARK --set-xmark {m:#x}/{m:#x}");
            if self.include.is_empty() {
                rules.push(format!("-A {out} -p {proto} {set}"));
            } else {
                for uid in &self.include {
                    rules.push(format!(
                        "-A {out} -p {proto} -m owner --uid-owner {uid} {set}"
                    ));
                }
            }
            if self.root_tun {
                continue;
            }
            rules.push(format!("-A {pre} -p {proto} -m mark --mark {m:#x}/{m:#x} -j TPROXY --on-ip {address} --on-port {port} --tproxy-mark {m:#x}/{m:#x}"));
        }
        if !self.downstream.is_empty() {
            let share = format!("LYR_S{:08x}", self.tag);
            rules.push(format!("-N {share}"));
            // Never redirect access to the handset itself (including Android
            // DHCP/DNS services), multicast, discovery, or link-local traffic.
            rules.push(format!("-A {share} -m addrtype --dst-type LOCAL -j RETURN"));
            for cidr in skip {
                rules.push(format!("-A {share} -d {cidr} -j RETURN"));
            }
            if !six {
                rules.push(format!("-A {share} -p udp --dport 67:68 -j RETURN"));
            }
            if self.lan {
                let private: &[&str] = if six {
                    &["fc00::/7"]
                } else {
                    &["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"]
                };
                for net in private {
                    rules.push(format!("-A {share} -d {net} -j RETURN"));
                }
            }
            for proto in ["tcp", "udp"] {
                rules.push(format!("-A {share} -p {proto} -j TPROXY --on-ip {address} --on-port {port} --tproxy-mark {m:#x}/{m:#x}"));
            }
        }
        rules
    }
}
pub(super) fn apply_bpf(l: &Lease) -> Result<()> {
    let p = &l.plan;
    ensure!(p.bpf, "expected bridge");
    for route in p.bpf_route("add") {
        tool("ip", &route)?;
    }
    super::daemon::stage(b'Y')?;
    ensure!(
        p.bpf_policy_present(&tool("ip", "-6 -N rule show")?)
            && p.bpf_route_present(&tool("ip", "-6 -N route show table all")?),
        "bpf IPv6 token routing verification failed"
    );
    super::daemon::stage(b'A')?;
    Ok(())
}
pub(super) fn apply(l: &Lease) -> Result<()> {
    let p = &l.plan;
    ensure!(!p.bpf, "unexpected bridge");
    let hooks = p.hooks();
    for six in families(p.v6) {
        let entries = p.entries(six, if six { p.v6.unwrap() } else { p.v4 });
        if transaction(six, &entries).is_err() {
            for entry in entries {
                tool(xt(six), &format!("-w 2 -t mangle {entry}"))?;
            }
        }
        for route in p.route(six, "add") {
            tool("ip", &route)?;
        }
        let family = if six { "-6" } else { "-4" };
        super::daemon::stage(b'Y')?;
        ensure!(
            p.policy_present(&tool("ip", &format!("{family} -N rule show"))?)
                && p.route_present(&tool("ip", &format!("{family} -N route show table all"))?),
            "policy routing verification failed"
        );
        super::daemon::stage(b'A')?;
    }
    if p.redirect_tcp {
        // Some kernels have nat but lack xt_REDIRECT or xt_comment.
        // The original TPROXY listener remains active for those devices.
        let _ = tool(xt(false), &p.redirect("-A"));
    }
    // Insert PREROUTING at head so redirected loopback traffic enters TPROXY
    // immediately, but append OUTPUT at tail so Android/OEM CONNMARK or QoS
    // rules in mangle OUTPUT cannot overwrite Lyris's fwmark bit afterward.
    for hook in hooks {
        let (chain, action) = hook.split_once(' ').context("hook")?;
        let attach = if chain == "OUTPUT" {
            format!("-w 2 -t mangle -A {chain} {action}")
        } else {
            format!("-w 2 -t mangle -I {chain} 1 {action}")
        };
        for six in families(p.v6) {
            tool(xt(six), &attach)?;
        }
    }
    Ok(())
}
fn remove(uid: u32) -> Result<()> {
    if !path(uid).exists() {
        return Ok(());
    }
    let p: Plan = serde_json::from_reader(File::open(path(uid))?)?;
    ensure!(p.uid == uid && p.valid(), "invalid recovery plan");
    if p.boot != boot_id()? {
        // iptables and policy routes are ephemeral. Never target new-boot resources.
        fs::remove_file(path(uid))?;
        File::open(root())?.sync_all()?;
        return Ok(());
    }
    if p.bpf {
        let bridge_res = super::bridge::cleanup(uid, p.tag);
        let rules = || tool("ip", "-6 -N rule show");
        let routes = || tool("ip", "-6 -N route show table all");
        let [route, rule] = p.bpf_route("del");
        if rules().is_ok_and(|s| p.bpf_policy_present(&s)) {
            let _ = tool("ip", &rule);
        }
        if routes().is_ok_and(|s| p.bpf_route_present(&s)) {
            let _ = tool("ip", &route);
        }
        let failed = rules().map_or(true, |s| p.bpf_policy_present(&s))
            || routes().map_or(true, |s| p.bpf_route_present(&s));
        bridge_res?;
        ensure!(!failed, "bpf route cleanup incomplete, journal retained");
        fs::remove_file(path(uid))?;
        File::open(root())?.sync_all()?;
        return Ok(());
    }
    let (out, pre) = p.chains();
    let mut failed = false;
    for six in families(p.v6) {
        let call = |text: &str| tool(xt(six), &format!("-w 2 -t mangle {text}"));
        for hook in p.hooks().into_iter().rev() {
            if call(&format!("-C {hook}")).is_ok() && call(&format!("-D {hook}")).is_err() {
                failed = true;
            }
        }
        let family = if six { "-6" } else { "-4" };
        let rules = || tool("ip", &format!("{family} -N rule show"));
        let routes = || tool("ip", &format!("{family} -N route show table all"));
        let [route, rule] = p.route(six, "del");
        if rules().is_ok_and(|s| p.policy_present(&s)) {
            let _ = tool("ip", &rule);
        }
        if routes().is_ok_and(|s| p.route_present(&s)) {
            let _ = tool("ip", &route);
        }
        // Do not flush even a tagged chain. Another tool may have inserted
        // entries during the lease. Delete our exact entries in reverse order.
        // -X only succeeds for an empty, unreferenced chain.
        let port = if six { p.v6.unwrap() } else { p.v4 };
        let entries: Vec<_> = p
            .entries(six, port)
            .into_iter()
            .rev()
            .map(|entry| entry.replacen("-A ", "-D ", 1).replacen("-N ", "-X ", 1))
            .collect();
        if transaction(six, &entries).is_err() {
            // A partial install can leave just a subset of the expected rules.
            for entry in entries {
                let _ = call(&entry);
            }
        }
        failed |= call("-S").map_or(true, |s| {
            s.contains(&out) || s.contains(&pre) || s.contains(&format!("LYR_S{:08x}", p.tag))
        });
        failed |= rules().map_or(true, |s| p.policy_present(&s));
        failed |= routes().map_or(true, |s| p.route_present(&s));
    }
    if p.redirect_tcp {
        let tag = format!("LYR_R{:08x}", p.tag);
        let inventory = || tool(xt(false), "-w 2 -t nat -S OUTPUT");
        if inventory().is_ok_and(|s| s.contains(&tag)) {
            let _ = tool(xt(false), &p.redirect("-D"));
        }
        failed |= inventory().map_or(true, |s| s.contains(&tag));
    }
    ensure!(!failed, "cleanup incomplete, journal retained");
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
                let plan: Plan = serde_json::from_reader(File::open(path(uid))?)?;
                if plan.tag == tag {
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

    // Single-UID, offline namespace fixture driven by tests/vpn.py. The
    // only routable non-loopback interface is the disconnected veth pair.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "requires isolated namespace; run scripts/test-root-tun.sh"]
    async fn root_tun_peer() -> Result<()> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        ensure!(
            std::env::var_os("LYRIS_TEST_STATE").is_some()
                && std::path::Path::new(&std::env::var("LYRIS_PARENT_NET")?)
                    != fs::read_link("/proc/self/ns/net")?
                && fs::read_to_string("/proc/self/uid_map")?
                    .split_whitespace()
                    .last()
                    == Some("1"),
            "private single-UID namespace required"
        );
        let opts = Options {
            uid: 10123,
            path: root(),
            include: vec![],
            exclude: vec![],
            lan: true,
            share: vec![],
            bpf2socks: false,
            root_tun: true,
            ipv4_only: true,
        };
        let initial = tool(xt(false), "-w 2 -t mangle -S")?;
        let mut lease = prepare(&opts, 0, None)?;
        // The namespace maps only uid 0, so use it for both roles. All
        // upstreams are loopback, which is exempt before owner checks.
        lease.plan.uid = 0;
        crate::identity::private(&path(0), &lease.plan)?;
        let mut health = tokio::net::UnixStream::connect("guard.sock").await?;
        health.write_u8(5).await?;
        assert_eq!(health.read_u8().await?, 1);
        lease.attach_tun(&mut health).await?;
        apply(&lease)?;
        let bypass = format!("{} -m owner --uid-owner 0 -j RETURN", lease.plan.chains().0);
        for _ in 0..2 {
            tool(xt(false), &format!("-w 2 -t mangle -D {bypass}"))?;
        }
        // The test kernel can lack ip6table_mangle. Exercise IPv6 policy
        // and actual packet I/O separately using only premarked IPv6 sockets.
        for route in lease.plan.route(true, "add") {
            tool("ip", &route)?;
        }
        assert!(
            lease
                .plan
                .route_present(&tool("ip", "-6 -N route show table all")?)
        );
        health.write_u8(3).await?;
        fs::write("attached", lease.plan.mark.to_string())?;
        let _ = tokio::time::timeout(Duration::from_secs(30), health.read_u8()).await?;
        for _ in 0..2 {
            tool(xt(false), &format!("-w 2 -t mangle -A {bypass}"))?;
        }
        tool("ip", &lease.plan.route(true, "del")[1])?;
        cleanup(&lease)?;
        assert_eq!(initial, tool(xt(false), "-w 2 -t mangle -S")?);
        assert!(!lease.plan.policy_present(&tool("ip", "-4 -N rule show")?));
        tokio::time::timeout(Duration::from_secs(2), async {
            while tool("ip", "link show")?.contains(&lease.plan.tun_name()) {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        Ok(())
    }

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
        let sample = "Tether state:\n wlan0 - AvailableState - lastError = 0\n ap0 - TetheredState - lastError = 0\n usb0 - TetheredState - lastError = 0\n rmnet0 - TetheredState - lastError = 0\n eth+ - TetheredState - lastError = 0\nUpstream:\n wlan1 - TetheredState - lastError = 0";
        assert_eq!(tethered(sample), ["ap0", "usb0"]);
        assert_eq!(kind("bt-pan0"), Some("bluetooth"));
        assert_eq!(kind("eth0"), Some("ethernet"));
        assert!(kind("wlan0 -j DROP").is_none());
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
    #[cfg(target_os = "linux")]
    async fn check_ipv6(
        p: &Plan,
        listener: tokio::net::TcpListener,
        udp: tokio::net::UdpSocket,
    ) -> Result<()> {
        use crate::guard::sockets;
        use tokio::{
            io::Interest,
            net::{TcpSocket, UdpSocket},
        };
        let intercepted = p.v6.is_some();
        if !intercepted {
            // Exercise the IPv6 policy and socket APIs separately when this
            // kernel lacks ip6table_mangle. Do not report a TPROXY pass.
            for route in p.route(true, "add") {
                tool("ip", &route)?;
            }
            eprintln!(
                "IPv6 mangle unavailable: testing IPv6 policy, sockets and original destination only"
            );
        }
        assert!(p.policy_present(&tool("ip", "-6 -N rule show")?));
        assert!(p.route_present(&tool("ip", "-6 -N route show table all")?));
        let to = if intercepted {
            "[2001:db8::42]:24443".parse()?
        } else {
            listener.local_addr()?
        };
        let src = if intercepted {
            "[2001:db8::1]:0".parse()?
        } else {
            "[::1]:0".parse()?
        };
        let tcp = TcpSocket::new_v6()?;
        tcp.bind(src)?;
        let out = UdpSocket::bind(src).await?;
        if intercepted {
            socket2::SockRef::from(&tcp).set_mark(p.mark)?;
            socket2::SockRef::from(&out).set_mark(p.mark)?;
        }
        let stream = tcp.connect(to).await?;
        let (accepted, source) = listener.accept().await?;
        assert_eq!(accepted.local_addr()?, to);
        assert_eq!(source, stream.local_addr()?);
        out.send_to(b"v6", to).await?;
        let mut buf = [0u8; 32];
        let (source, original, n) = udp
            .async_io(Interest::READABLE, || sockets::receive(&udp, &mut buf))
            .await?;
        assert_eq!(source, out.local_addr()?);
        assert_eq!(original, to);
        assert_eq!(&buf[..n], b"v6");
        assert_eq!(sockets::owner(source, original, true).unwrap().uid, 0);
        if intercepted {
            let reply = sockets::socket(true, socket2::Type::DGRAM)?;
            reply.bind(&to.into())?;
            UdpSocket::from_std(reply.into())?
                .send_to(b"reply", source)
                .await?;
            let (n, remote) = out.recv_from(&mut buf).await?;
            assert_eq!(remote, to);
            assert_eq!(&buf[..n], b"reply");
            eprintln!("IPv6 TPROXY TCP and UDP passed");
        } else {
            for route in p.route(true, "del").iter().rev() {
                tool("ip", route)?;
            }
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "requires a new user and network namespace; run scripts/test-tproxy.sh"]
    async fn namespace_interception() -> Result<()> {
        use crate::guard::sockets;
        use std::net::SocketAddr;
        use std::time::Duration;
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt, Interest},
            net::TcpSocket,
            time::timeout,
        };
        ensure!(
            std::env::var_os("LYRIS_TEST_STATE").is_some(),
            "isolated script required"
        );
        ensure!(
            std::path::Path::new(&std::env::var("LYRIS_PARENT_NET")?)
                != fs::read_link("/proc/self/ns/net")?,
            "refuse host network namespace"
        );
        // No IPv6 default route. A dual-stack answer must still reach the
        // second address, and send the first datagram exactly once.
        let unreachable = "[2001:db8:ffff::1]:53".parse()?;
        let listener = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
        assert!(crate::tunnel::Packet::direct(&[unreachable]).await.is_err());
        let mut packet =
            crate::tunnel::Packet::direct(&[unreachable, listener.local_addr()?]).await?;
        packet.send(b"once").await?;
        let mut data = [0u8; 16];
        let n = timeout(Duration::from_secs(1), listener.recv(&mut data)).await??;
        assert_eq!(&data[..n], b"once");
        drop(packet);
        drop(listener);

        let nat = tool(xt(false), "-w 2 -t nat -S OUTPUT").ok();
        let snapshot = tool(xt(false), "-w 2 -t mangle -S")?;
        let opts = Options {
            uid: 10123,
            path: root(),
            include: vec![],
            exclude: vec![],
            lan: false,
            ipv4_only: true,
            share: vec![],
            bpf2socks: false,
            root_tun: false,
        };
        let (listener, udp) = sockets::listen(false)?;
        let port = listener.local_addr()?.port();
        let mut lease = prepare(&opts, port, None)?;
        assert!(lock(10124)?.try_lock().is_err());
        // A rootless namespace maps only uid 0. The unmapped UID must fail closed.
        if fs::read_to_string("/proc/self/uid_map")?
            .split_whitespace()
            .last()
            == Some("1")
        {
            assert!(apply(&lease).is_err());
            cleanup(&lease)?;
            assert_eq!(snapshot, tool(xt(false), "-w 2 -t mangle -S")?);
        } else {
            cleanup(&lease)?;
        }
        // Use the sole mapped UID and SO_MARK to exercise the PREROUTING path.
        let (tcp6, udp6) = sockets::listen(true)?;
        let snapshot6 = tool(xt(true), "-w 2 -t mangle -S").ok();
        if snapshot6.is_some() {
            lease.plan.v6 = Some(tcp6.local_addr()?.port());
        }
        lease.plan.uid = 0;
        if std::env::var_os("LYRIS_TEST_TPROXY_ONLY").is_some() {
            lease.plan.redirect_tcp = false;
        }
        crate::identity::private(&path(0), &lease.plan)?;
        apply(&lease)?;
        let mark = lease.plan.mark;
        let to: SocketAddr = "192.0.2.42:24443".parse()?;
        let src = TcpSocket::new_v4()?;
        src.bind("192.0.2.1:0".parse()?)?;
        socket2::SockRef::from(&src).set_mark(mark)?;
        let transfer = async {
            check_ipv6(&lease.plan, tcp6, udp6).await?;
            let mut c = src.connect(to).await?;
            c.write_all(b"TCP").await?;
            let (mut accepted, _) = listener.accept().await?;
            if lease.plan.redirect_tcp && tool(xt(false), &lease.plan.redirect("-C")).is_ok() {
                assert!(accepted.local_addr()?.ip().is_loopback());
                eprintln!("IPv4 TCP REDIRECT matched");
            }
            assert_eq!(sockets::tcp_destination(&accepted)?, to);
            let mut data = [0; 3];
            accepted.read_exact(&mut data).await?;
            assert_eq!(&data, b"TCP");
            let out = tokio::net::UdpSocket::bind("192.0.2.1:0").await?;
            socket2::SockRef::from(&out).set_mark(mark)?;
            let mut bytes = [0; 8];
            let reply = sockets::socket(false, socket2::Type::DGRAM)?;
            reply.bind(&to.into())?;
            let reply = tokio::net::UdpSocket::from_std(reply.into())?;
            for round in 0..3 {
                out.send_to(&[round], to).await?;
                let (source, original, len) = udp
                    .async_io(Interest::READABLE, || sockets::receive(&udp, &mut bytes))
                    .await?;
                assert_eq!(original, to);
                assert_eq!(&bytes[..len], &[round]);
                reply.send_to(&[round], source).await?;
                let (len, remote) = out.recv_from(&mut bytes).await?;
                assert_eq!(remote, to);
                assert_eq!(&bytes[..len], &[round]);
            }
            // Now exercise the actual guard TCP, UDP and Unix socket bridge end to end.
            // FakeIP answers are synthesized entirely in this isolated namespace.
            use std::sync::Arc;
            use tokio::sync::Semaphore;
            let ipc = root().join("bridge.sock");
            let resolver = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
            let cfg: crate::config::Client = serde_json::from_value(serde_json::json!({
                "mode":"direct","dns":{"fake_ip":{},
                "servers":[{"tag":"up","address":format!("udp://{}", resolver.local_addr()?)}],
                "rules":[{"suffix":"slow.test","fake_ip":false}]}
            }))?;
            let app = crate::client::App::new(cfg, crate::stats::Stats::new())?;
            let (_sender, state) = tokio::sync::watch::channel(app.clone());
            let path_str = ipc.to_str().unwrap().to_owned();
            let service = tokio::spawn(async move { crate::guard::serve(&path_str, state).await });
            while !ipc.exists() {
                ensure!(!service.is_finished(), "guard socket failed to start");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let bridge = Arc::new(Options {
                path: ipc,
                uid: 0,
                ..opts
            });
            let mut health = bridge.connect().await?;
            health.write_u8(1).await?;
            assert_eq!(health.read_u8().await?, 1);
            health.write_u8(3).await?;
            let limit = Arc::new(Semaphore::new(16));
            let tcp_task = tokio::spawn(crate::guard::tcp_loop(
                listener,
                bridge.clone(),
                limit.clone(),
            ));
            let udp_task = tokio::spawn(sockets::udp_loop(udp, bridge, limit.clone(), true));
            let dns: SocketAddr = "192.0.2.53:53".parse()?;
            let query=b"\x51\x32\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x04echo\x04test\x00\x00\x01\x00\x01";
            let tcp = TcpSocket::new_v4()?;
            tcp.bind("192.0.2.1:0".parse()?)?;
            socket2::SockRef::from(&tcp).set_mark(mark)?;
            let mut stream = tcp.connect(dns).await?;
            // A slow upstream must not stall a local answer on the same socket.
            let mut slow = *query;
            slow[1] = 9;
            slow[13..17].copy_from_slice(b"slow");
            stream.write_u16(slow.len() as u16).await?;
            stream.write_all(&slow).await?;
            let mut upstream = [0; 512];
            let (size, source) = resolver.recv_from(&mut upstream).await?;
            stream.write_u16(query.len() as u16).await?;
            stream.write_all(query).await?;
            let mut answer = vec![0; stream.read_u16().await? as usize];
            stream.read_exact(&mut answer).await?;
            assert_eq!(&answer[..2], &query[..2]);
            assert_eq!(answer[7], 1);
            assert_eq!(answer[answer.len() - 4], 198);
            upstream[2] |= 0x80;
            resolver.send_to(&upstream[..size], source).await?;
            let mut last = vec![0; stream.read_u16().await? as usize];
            stream.read_exact(&mut last).await?;
            assert_eq!(&last[..2], &slow[..2]);
            let mut buffer = [0; 512];
            out.send_to(b"bad DNS question", dns).await?;
            for _ in 0..3 {
                out.send_to(query, dns).await?;
                let (n, remote) = out.recv_from(&mut buffer).await?;
                assert_eq!(remote, dns);
                assert_eq!(&buffer[..2], &query[..2]);
                assert_eq!(buffer[7], 1);
                assert_eq!(&buffer[n - 4..n], &answer[answer.len() - 4..]);
            }
            // A connected resolver can keep using a single source port
            // across the old one-second retirement boundary.
            let connected = tokio::net::UdpSocket::bind("192.0.2.1:0").await?;
            socket2::SockRef::from(&connected).set_mark(mark)?;
            connected.connect(dns).await?;
            for id in 10..12 {
                let mut question = *query;
                question[1] = id;
                connected.send(&question).await?;
                let size = connected.recv(&mut buffer).await?;
                assert_eq!(&buffer[..2], &question[..2]);
                assert_eq!(&buffer[2..size], &answer[2..]);
                if id == 10 {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
            timeout(Duration::from_secs(1), async {
                while app.stats.snapshot()["root_dns_sent"].as_u64().unwrap() < 5 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await?;
            // Reusing the same source port with a new socket (even the same
            // UID) must create a fresh binding before the very first query.
            let source = out.local_addr()?;
            let first = sockets::owner(source, dns, true).unwrap();
            drop(out);
            let rebound = tokio::net::UdpSocket::bind(source).await?;
            socket2::SockRef::from(&rebound).set_mark(mark)?;
            assert_ne!(sockets::owner(source, dns, true).unwrap(), first);
            rebound.send_to(query, dns).await?;
            let (n, remote) = rebound.recv_from(&mut buffer).await?;
            assert_eq!(remote, dns);
            assert_eq!(&buffer[..n], &answer);
            assert!(app.stats.snapshot()["transparent"].as_bool().unwrap());
            // More distinct DNS source ports than the shared guard limit.
            // The still-open TCP connection must survive both idle periods.
            for _ in 0..2 {
                let mut sockets = Vec::new();
                for _ in 0..10 {
                    let client = tokio::net::UdpSocket::bind("192.0.2.1:0").await?;
                    socket2::SockRef::from(&client).set_mark(mark)?;
                    client.send_to(query, dns).await?;
                    let (n, remote) = client.recv_from(&mut buffer).await?;
                    assert_eq!(remote, dns);
                    assert_eq!(&buffer[..n], &answer);
                    sockets.push(client);
                }
                timeout(Duration::from_secs(3), async {
                    while limit.available_permits() < 15 {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                })
                .await?;
            }
            stream.write_u16(query.len() as u16).await?;
            stream.write_all(query).await?;
            assert_eq!(stream.read_u16().await? as usize, answer.len());
            stream.read_exact(&mut buffer[..answer.len()]).await?;
            assert_eq!(&buffer[..answer.len()], &answer);
            let generation = app.dns.stats().generation;
            health.write_u8(4).await?;
            while app.dns.stats().generation == generation {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            // A path handoff invalidates DNS caches, not issued FakeIP leases.
            rebound.send_to(query, dns).await?;
            let (n, remote) = rebound.recv_from(&mut buffer).await?;
            assert_eq!(remote, dns);
            assert_eq!(&buffer[..n], &answer);
            drop(health);
            while app.stats.snapshot()["transparent"].as_bool().unwrap() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            for worker in [tcp_task, udp_task, service] {
                worker.abort();
                let _ = worker.await;
            }
            Ok::<_, anyhow::Error>(())
        };
        let result = timeout(Duration::from_secs(10), transfer).await;
        cleanup(&lease)?;
        cleanup(&lease)?;
        assert_eq!(snapshot, tool(xt(false), "-w 2 -t mangle -S")?);
        if let Some(original) = nat {
            assert_eq!(original, tool(xt(false), "-w 2 -t nat -S OUTPUT")?);
        }
        if let Some(initial) = snapshot6 {
            assert_eq!(initial, tool(xt(true), "-w 2 -t mangle -S")?);
        }
        assert!(!lease.plan.policy_present(&tool("ip", "-6 -N rule show")?));
        assert!(
            !lease
                .plan
                .route_present(&tool("ip", "-6 -N route show table all")?)
        );
        result??;
        Ok(())
    }
    #[test]
    fn isolated_hooks() {
        let plan = Plan {
            uid: 10101,
            tag: 5,
            boot: "test".into(),
            priority: 9060,
            mark: 1 << 25,
            table: 28400,
            v4: 8088,
            v6: Some(9099),
            include: vec![10441],
            exclude: vec![],
            lan: true,
            downstream: vec![],
            bpf: false,
            capture_root_dns: false,
            redirect_tcp: false,
            root_tun: false,
        };
        assert!(plan.valid());
        assert!(plan.policy_present("9060: from all fwmark 0x2000000/0x2000000 lookup 28400"));
        assert!(!plan.policy_present("9060: from all fwmark 0x2000000/0x2000000 lookup 284001"));
        assert!(
            !plan.policy_present("9060: from all fwmark 0x2000000/0x2000000 iif lo lookup 28400")
        );
        assert!(plan.route_present("2 default dev lo table 28400 proto 242 scope 254"));
        assert!(!plan.route_present("2 default dev lo table 28400 proto 241 scope 254"));
        for v6 in [true, false] {
            let rules = plan.entries(v6, 5011).join("\n");
            assert!(rules.contains("-o lo -j RETURN"));
            assert!(rules.contains("--uid-owner 10101 -j RETURN"));
            assert!(rules.contains("--uid-owner 10441 -j MARK"));
            assert!(rules.contains("--uid-owner 0 -j RETURN"));
            let mut global = plan.clone();
            global.include.clear();
            assert!(
                global
                    .entries(v6, 5011)
                    .join("\n")
                    .contains("--uid-owner 0 -j RETURN")
            );
            global.capture_root_dns = true;
            let all = global.entries(v6, 5011).join("\n");
            assert!(all.contains("--uid-owner 0 -p udp --dport 53 -j MARK"));
            assert!(all.contains("--uid-owner 0 -p tcp --dport 53 -j MARK"));
            assert!(all.contains("--uid-owner 0 -p tcp --dport 853 -j MARK"));
            assert!(all.contains("--uid-owner 0 -j RETURN"));
            assert!(all.contains("-p udp --dport 500 -j RETURN"));
            assert!(all.contains("-p udp --dport 4500 -j RETURN"));
            assert_eq!(rules.matches("-j TPROXY").count(), 2);
            assert!(!rules.contains(" -F "));
            assert_eq!(
                plan.route(v6, "add").map(|a| a.replace(" add ", " del ")),
                plan.route(v6, "del")
            );
        }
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
            plan.bpf_route("add").map(|a| a.replace(" add ", " del ")),
            plan.bpf_route("del")
        );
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
}
