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
    process::Command,
    time::Duration,
};
#[derive(Serialize, Deserialize)]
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
}
pub(super) struct Lease {
    _lock: File,
    plan: Plan,
}
impl Lease {
    pub(super) fn tag(&self) -> u32 {
        self.plan.tag
    }
}
fn root() -> PathBuf {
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
fn tool(program: &str, args: &str) -> Result<String> {
    let dir = if cfg!(target_os = "android") {
        "/system/bin"
    } else {
        "/usr/sbin"
    };
    let output = Command::new(format!("{dir}/{program}"))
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
pub(super) fn prepare(opt: &Options, v4: u16, v6: Option<u16>) -> Result<Lease> {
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
    let mut used = String::new();
    for six in families(v6) {
        let family = if six { "-6" } else { "-4" };
        let rules = tool(xt(six), "-w 2 -t mangle -S")?;
        ensure!(
            !rules.contains("TPROXY") && !rules.contains("LYR_"),
            "another transparent proxy is active"
        );
        used.push_str(&rules);
        used.push_str(&tool("ip", &format!("{family} rule show"))?);
        used.push_str(&tool("ip", &format!("{family} route show table all"))?);
    }
    ensure!(
        !tool("ip", "link show")?
            .lines()
            .any(|l| l.contains(": tun") || l.contains(": wg")),
        "VPN or tunnel interface active"
    );
    // Reject any bit used by another explicit selector, including masked zero tests.
    let mut occupied = 0u32;
    for word in used.split_ascii_whitespace() {
        for n in word.split('/') {
            if let Some(n) = n.strip_prefix("0x")
                && let Ok(mask) = u32::from_str_radix(n, 16)
            {
                occupied |= mask;
            }
        }
    }
    let mark = (21..29)
        .rev()
        .map(|bit| 1u32 << bit)
        .find(|m| m & occupied == 0)
        .context("no unclaimed fwmark bit")?;
    let table = (28000..29000)
        .find(|i| !used.contains(&i.to_string()))
        .context("routing tables in use")?;
    let priority = (9050..9100)
        .find(|i| !used.contains(&format!("{i}:")))
        .context("routing priority in use")?;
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
    fn chains(&self) -> (String, String) {
        (
            format!("LYR_O{:08x}", self.tag),
            format!("LYR_P{:08x}", self.tag),
        )
    }
    fn route(&self, six: bool, op: &str) -> [String; 2] {
        let family = if six { "-6" } else { "-4" };
        let mark = self.mark;
        [
            format!(
                "{family} route {op} local default dev lo proto 242 table {}",
                self.table
            ),
            format!(
                "{family} rule {op} priority {} fwmark {mark:#x}/{mark:#x} lookup {}",
                self.priority, self.table
            ),
        ]
    }
    fn entries(&self, six: bool, port: u16) -> Vec<String> {
        let (out, pre) = self.chains();
        let m = self.mark;
        let mut rules = vec![format!("-N {out}"), format!("-N {pre}")];
        for uid in [0, self.uid]
            .into_iter()
            .chain(self.exclude.iter().copied())
        {
            rules.push(format!("-A {out} -m owner --uid-owner {uid} -j RETURN"));
        }
        let skip: &[&str] = if six {
            &["::1/128", "fe80::/10", "ff00::/8"]
        } else {
            &[
                "127.0.0.0/8",
                "169.254.0.0/16",
                "224.0.0.0/4",
                "255.255.255.255/32",
            ]
        };
        for cidr in skip {
            rules.push(format!("-A {out} -d {cidr} -j RETURN"));
        }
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
            rules.push(format!("-A {pre} -p {proto} -m mark --mark {m:#x}/{m:#x} -j TPROXY --on-ip {address} --on-port {port} --tproxy-mark {m:#x}/{m:#x}"));
        }
        rules
    }
}
pub(super) fn apply(l: &Lease) -> Result<()> {
    let p = &l.plan;
    let (out, pre) = p.chains();
    for six in families(p.v6) {
        for entry in p.entries(six, if six { p.v6.unwrap() } else { p.v4 }) {
            tool(xt(six), &format!("-w 2 -t mangle {entry}"))?;
        }
        for route in p.route(six, "add") {
            tool("ip", &route)?;
        }
        tool(
            xt(six),
            &format!("-w 2 -t mangle -I PREROUTING 1 -i lo -j {pre}"),
        )?;
    }
    for six in families(p.v6) {
        tool(xt(six), &format!("-w 2 -t mangle -I OUTPUT 1 -j {out}"))?;
    }
    Ok(())
}
fn remove(uid: u32) -> Result<()> {
    if !path(uid).exists() {
        return Ok(());
    }
    let p: Plan = serde_json::from_reader(File::open(path(uid))?)?;
    ensure!(p.uid == uid, "ownership mismatch");
    if p.boot != boot_id()? {
        // iptables and policy routes are ephemeral. Never target new-boot resources.
        fs::remove_file(path(uid))?;
        File::open(root())?.sync_all()?;
        return Ok(());
    }
    let (out, pre) = p.chains();
    let mut failed = false;
    for six in families(p.v6) {
        let call = |text: &str| tool(xt(six), &format!("-w 2 -t mangle {text}"));
        for hook in [
            format!("OUTPUT -j {out}"),
            format!("PREROUTING -i lo -j {pre}"),
        ] {
            if call(&format!("-C {hook}")).is_ok() && call(&format!("-D {hook}")).is_err() {
                failed = true;
            }
        }
        for op in p.route(six, "del").iter().rev() {
            let _ = tool("ip", op);
        }
        for chain in [&out, &pre] {
            if call(&format!("-S {chain}")).is_ok()
                && (call(&format!("-F {chain}")).is_err() || call(&format!("-X {chain}")).is_err())
            {
                failed = true;
            }
        }
        let family = if six { "-6" } else { "-4" };
        failed |= call("-S").map_or(true, |s| s.contains(&out) || s.contains(&pre));
        failed |= tool("ip", &format!("{family} rule show")).map_or(true, |s| {
            s.lines().any(|l| {
                l.starts_with(&format!("{}:", p.priority)) && l.contains(&p.table.to_string())
            })
        });
        failed |= tool("ip", &format!("{family} route show table all"))
            .map_or(true, |s| s.contains(&format!("table {} ", p.table)));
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
        let snapshot = tool(xt(false), "-w 2 -t mangle -S")?;
        let opts = Options {
            uid: 10123,
            path: root(),
            include: vec![],
            exclude: vec![],
            lan: false,
            ipv4_only: true,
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
        lease.plan.uid = 0;
        crate::identity::private(&path(0), &lease.plan)?;
        apply(&lease)?;
        let mark = lease.plan.mark;
        let to: SocketAddr = "192.0.2.42:24443".parse()?;
        let src = TcpSocket::new_v4()?;
        src.bind("192.0.2.1:0".parse()?)?;
        socket2::SockRef::from(&src).set_mark(mark)?;
        let transfer = async {
            let mut c = src.connect(to).await?;
            c.write_all(b"TCP").await?;
            let (mut accepted, _) = listener.accept().await?;
            assert_eq!(accepted.local_addr()?, to);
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
            let cfg: crate::config::Client =
                serde_json::from_str(r#"{"mode":"direct","dns":{"fake_ip":{}}}"#)?;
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
            let udp_task = tokio::spawn(sockets::udp_loop(udp, bridge, limit, true));
            let dns: SocketAddr = "192.0.2.53:53".parse()?;
            let query=b"\x51\x32\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x04echo\x04test\x00\x00\x01\x00\x01";
            let tcp = TcpSocket::new_v4()?;
            tcp.bind("192.0.2.1:0".parse()?)?;
            socket2::SockRef::from(&tcp).set_mark(mark)?;
            let mut stream = tcp.connect(dns).await?;
            stream.write_u16(query.len() as u16).await?;
            stream.write_all(query).await?;
            let mut answer = vec![0; stream.read_u16().await? as usize];
            stream.read_exact(&mut answer).await?;
            assert_eq!(&answer[..2], &query[..2]);
            assert_eq!(answer[7], 1);
            assert_eq!(answer[answer.len() - 4], 198);
            let mut buffer = [0; 512];
            for _ in 0..3 {
                out.send_to(query, dns).await?;
                let (n, remote) = out.recv_from(&mut buffer).await?;
                assert_eq!(remote, dns);
                assert_eq!(&buffer[..2], &query[..2]);
                assert_eq!(buffer[7], 1);
                assert_eq!(&buffer[n - 4..n], &answer[answer.len() - 4..]);
            }
            assert!(app.stats.snapshot()["transparent"].as_bool().unwrap());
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
        let result = timeout(Duration::from_secs(5), transfer).await;
        cleanup(&lease)?;
        cleanup(&lease)?;
        assert_eq!(snapshot, tool(xt(false), "-w 2 -t mangle -S")?);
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
        };
        for v6 in [true, false] {
            let rules = plan.entries(v6, 5011).join("\n");
            assert!(rules.contains("--uid-owner 10101 -j RETURN"));
            assert!(rules.contains("--uid-owner 10441 -j MARK"));
            assert_eq!(rules.matches("-j TPROXY").count(), 2);
            assert!(!rules.contains(" -F "));
            assert_eq!(
                plan.route(v6, "add").map(|a| a.replace(" add ", " del ")),
                plan.route(v6, "del")
            );
        }
    }
}
