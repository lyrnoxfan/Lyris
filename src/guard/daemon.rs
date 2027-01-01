//! A detached supervisor for an explicitly requested transparent session.
//! Only the unprivileged core parses the profile. No pidfile or profile is
//! written to the app directory, and the root side never accepts control RPCs.
use super::Options;
use crate::config::Client;
use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

const SESSION: &str = "LYRIS_DETACHED_SUPERVISOR";
const CLIENT: &str = "LYRIS_MANAGED_UID";
const MAX_PROFILE: u64 = 1024 * 1024;
const PATH: &str = if cfg!(target_os = "android") {
    "/system/bin"
} else {
    "/usr/sbin:/usr/bin:/sbin:/bin"
};

fn private_dir(guard: &Path, uid: u32) -> Result<PathBuf> {
    ensure!(uid >= 10000 && uid != u32::MAX, "invalid application UID");
    let parent = guard.parent().context("missing private directory")?;
    ensure!(
        parent.is_absolute() && guard == parent.join("guard.sock"),
        "invalid guard path"
    );
    let canonical = parent.canonicalize()?;
    #[cfg(not(target_os = "android"))]
    ensure!(canonical == parent, "indirect app directory");
    #[cfg(target_os = "android")]
    {
        // Some devices expose /data/user/0 as an alias of /data/data.
        let expected = PathBuf::from(format!(
            "/data/user/{}/org.lyris.client/no_backup",
            uid / 100000
        ));
        let allowed = |p: &Path| {
            p == expected
                || (uid < 100000 && p == Path::new("/data/data/org.lyris.client/no_backup"))
        };
        ensure!(
            (10000..20000).contains(&(uid % 100000)) && allowed(parent) && allowed(&canonical),
            "unexpected Android app directory"
        );
    }
    let md = fs::symlink_metadata(parent)?;
    ensure!(
        md.is_dir() && md.uid() == uid && md.mode() & 0o777 == 0o700,
        "expected private application directory"
    );
    Ok(canonical)
}

/// Called by client::run before opening *any* paths in the supplied profile.
pub fn validate_daemon_client(cfg: &Client) -> Result<()> {
    let Some(uid) = env::var_os(CLIENT) else {
        return Ok(());
    };
    let uid: u32 = uid.to_str().context("invalid uid")?.parse()?;
    // SAFETY: read-only credential queries, no pointers.
    ensure!(
        unsafe {
            libc::getuid() == uid
                && libc::geteuid() == uid
                && libc::getgid() == uid
                && libc::getegid() == uid
                && libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) == 1
        },
        "incorrect managed client identity"
    );
    validate_profile(cfg, &env::current_dir()?, uid)
}

fn validate_profile(cfg: &Client, dir: &Path, uid: u32) -> Result<()> {
    ensure!(cfg.transparent, "managed sessions require transparent mode");
    let guard = Path::new(cfg.guard.as_deref().context("missing guard socket")?);
    ensure!(
        private_dir(guard, uid)? == dir
            && Path::new(&cfg.control) == guard.with_file_name("control.sock"),
        "managed sockets must stay in the application directory"
    );
    Ok(())
}

fn command() -> Result<Command> {
    // Re-exec exactly this executable, even while a package is being replaced.
    let mut cmd = Command::new("/proc/self/exe");
    cmd.env_clear()
        .env("PATH", PATH)
        .stdin(Stdio::inherit())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // An su implementation may pass extra descriptors. Enumerate before fork;
    // use only async-signal-safe calls between fork and exec.
    let mut inherited = Vec::new();
    for entry in fs::read_dir("/proc/self/fd")? {
        let fd: i32 = entry?
            .file_name()
            .to_str()
            .context("bad descriptor")?
            .parse()?;
        if fd > 2 {
            inherited.push(fd)
        }
    }
    // SAFETY: pre_exec uses a preallocated list and libc calls only. Marking
    // descriptors CLOEXEC preserves the child setup error pipe until exec.
    unsafe {
        cmd.pre_exec(move || {
            libc::umask(0o077);
            for fd in &inherited {
                if libc::fcntl(*fd, libc::F_SETFD, libc::FD_CLOEXEC) < 0 {
                    let err = io::Error::last_os_error();
                    if err.raw_os_error() != Some(libc::EBADF) {
                        return Err(err);
                    }
                }
            }
            let limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            if libc::setrlimit(libc::RLIMIT_CORE, &limit) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(cmd)
}

// Only the short-lived launcher reads this pipe. No diagnostics, credentials
// or untrusted profile bytes cross it. A vanished reader cancels setup.
pub(super) fn stage(code: u8) -> Result<()> {
    if env::var_os(SESSION).is_some() {
        let mut out = io::stdout().lock();
        out.write_all(&[code])?;
        out.flush()?;
    }
    Ok(())
}

fn spawn_session() -> Result<()> {
    let mut cmd = command()?;
    cmd.args(env::args_os().skip(1))
        .env(SESSION, "1")
        .current_dir("/")
        .stdout(Stdio::piped())
        .stdin(Stdio::piped());
    // SAFETY: setsid has no arguments and runs only in the new child process.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    // Bound and stream opaque bytes through a *new* pipe. The client sees EOF
    // independent of the APK's process lifetime. One extra byte forces rejection
    // by the config reader if an oversized document has a valid prefix.
    let mut pipe = child.stdin.take().context("missing session pipe")?;
    let n = io::copy(&mut io::stdin().lock().take(MAX_PROFILE + 1), &mut pipe)?;
    drop(pipe);
    ensure!(
        (1..=MAX_PROFILE).contains(&n),
        "missing or oversized profile"
    );
    let mut state = "guard_core";
    let mut status = child.stdout.take().context("no setup channel")?;
    let mut byte = [0];
    while status.read_exact(&mut byte).is_ok() {
        state = match byte[0] {
            b'R' => return Ok(()),
            b'L' => "guard_lock",
            b'C' => "guard_core",
            b'S' => "guard_socket",
            b'P' => "guard_policy",
            b'A' => "guard_rules",
            b'F' => "recover",
            b'I' => "guard_ip_rule",
            b'T' => "guard_table",
            b'M' => "guard_mark",
            b'V' => "guard_tunnel",
            b'X' => "guard_conflict",
            b'6' => "guard_ipv6",
            b'J' => "guard_journal",
            b'B' => "guard_bpf",
            b'D' => "guard_bridge",
            b'N' => "guard_link",
            b'Y' => "guard_check",
            _ => break,
        };
    }
    println!("{state}");
    anyhow::bail!("transparent handover failed")
}

fn core(dir: &Path, uid: u32) -> Result<tokio::process::Child> {
    let mut cmd = command()?;
    cmd.args(["client", "-"])
        .current_dir(dir)
        .env(CLIENT, uid.to_string());
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: only syscall-based credential and process operations in the
    // single-threaded pre-exec child. Fail closed on any incomplete transition.
    unsafe {
        cmd.pre_exec(move || {
            #[cfg(target_os = "android")]
            let groups = [3003 as libc::gid_t]; // Android AID_INET only
            #[cfg(not(target_os = "android"))]
            let groups: [libc::gid_t; 0] = [];
            // Linux capability ABI v3: two u32 words per capability set.
            let header = [0x20080522u32, 0u32];
            let empty = [0u32; 6];
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0
                || libc::prctl(libc::PR_SET_KEEPCAPS, 0, 0, 0, 0) < 0
                || libc::setgroups(groups.len(), groups.as_ptr()) < 0
                || libc::setresgid(uid, uid, uid) < 0
                || libc::setresuid(uid, uid, uid) < 0
                || libc::syscall(libc::SYS_capset, header.as_ptr(), empty.as_ptr()) < 0
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM, 0, 0, 0) < 0
            {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
    Ok(tokio::process::Command::from(cmd)
        .kill_on_drop(true)
        .spawn()?)
}

async fn supervise(opt: Options, dir: PathBuf) -> Result<()> {
    // A previous client can disappear before its guard has finished cleanup.
    stage(b'L')?;
    super::rules::wait_until_free(opt.uid).await?;
    stage(b'C')?;
    let mut child = core(&dir, opt.uid)?;
    let pid = child.id().context("managed child missing")?;
    let null = fs::File::open("/dev/null")?;
    // SAFETY: the core has inherited the dedicated pipe and is its only reader.
    // The supervisor's stdin is no longer needed.
    unsafe {
        if libc::dup2(std::os::fd::AsRawFd::as_raw_fd(&null), libc::STDIN_FILENO) < 0 {
            return Err(io::Error::last_os_error().into());
        }
    }
    let readiness = async {
        loop {
            if let Some(status) = child.try_wait()? {
                anyhow::bail!("managed core exited before readiness: {status}");
            }
            match opt.connect().await {
                Ok(conn) => {
                    ensure!(
                        conn.peer_cred()?.pid() == Some(pid as i32),
                        "unexpected guard peer"
                    );
                    return Ok(conn);
                }
                Err(e)
                    if e.downcast_ref::<io::Error>().is_some_and(|e| {
                        matches!(
                            e.kind(),
                            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                        )
                    }) =>
                {
                    tokio::time::sleep(Duration::from_millis(40)).await;
                }
                Err(e) => return Err(e),
            }
        }
    };
    let session = tokio::time::timeout(super::SETUP, readiness).await??;
    // Never cancel run_connected on client exit. EOF on the health channel
    // triggers its normal rollback path and the watcher covers supervisor death.
    let result = super::run_connected(opt, session).await;
    if child.try_wait()?.is_none() {
        // SAFETY: our own unreaped child is the sole target. No PID file is read.
        unsafe {
            libc::kill(pid as i32, libc::SIGTERM);
        }
        if tokio::time::timeout(Duration::from_secs(3), child.wait())
            .await
            .is_err()
        {
            child.kill().await?;
        }
    }
    result
}

pub async fn daemon(opt: Options) -> Result<()> {
    // SAFETY: read-only process identity queries.
    ensure!(unsafe { libc::geteuid() } == 0, "root required");
    let dir = private_dir(&opt.path, opt.uid)?;
    if env::var_os(SESSION).is_some() {
        // SAFETY: verify the new process is session leader before taking ownership.
        ensure!(
            unsafe { libc::getsid(0) == libc::getpid() },
            "missing private session"
        );
        supervise(opt, dir).await
    } else {
        // Do not queue a second start behind a live session. A stale socket
        // after process death can be reclaimed only by the app-UID client.
        match tokio::time::timeout(Duration::from_secs(2), opt.connect()).await? {
            Ok(_) => anyhow::bail!("guard already running"),
            Err(e)
                if e.downcast_ref::<io::Error>().is_some_and(|e| {
                    matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                    )
                }) => {}
            Err(e) => return Err(e),
        }
        spawn_session()
    }
}

// Passive kernel multicast during normal operation. Some ROMs restrict
// netlink; the control network command remains available independently.
fn route_events() -> io::Result<tokio::io::unix::AsyncFd<std::os::fd::OwnedFd>> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    // SAFETY: a successful socket is owned immediately, sockaddr_nl is
    // zero-initialized (including padding), and bind only borrows it.
    unsafe {
        let fd = libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            libc::NETLINK_ROUTE,
        );
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = OwnedFd::from_raw_fd(fd);
        let mut addr: libc::sockaddr_nl = std::mem::zeroed();
        addr.nl_family = libc::AF_NETLINK as _;
        // RTMGRP_LINK plus IPv4/IPv6 routes. Address-lifetime churn (DHCP,
        // IPv6 privacy addresses) is observed through route/default-egress
        // changes only and must not reset healthy sessions.
        addr.nl_groups = 0x1 | 0x40 | 0x400;
        if libc::bind(
            fd.as_raw_fd(),
            std::ptr::from_ref(&addr).cast(),
            std::mem::size_of_val(&addr) as _,
        ) < 0
        {
            return Err(io::Error::last_os_error());
        }
        // OwnedFd keeps the same live socket until the registration is dropped.
        tokio::io::unix::AsyncFd::register_with_interest(fd, tokio::io::Interest::READABLE)
            .map_err(io::Error::from)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct NetworkEvent {
    check_link: bool,
    link_reset: bool,
    link_indices: Vec<u32>,
    uncertain: bool,
    touched: bool,
}

fn parse_message(buf: &[u8], ignore_table: u32) -> NetworkEvent {
    if buf.len() < 16 {
        return NetworkEvent::default();
    }
    let kind = u16::from_ne_bytes([buf[4], buf[5]]);
    let body = &buf[16..];
    match kind {
        16 | 17 if body.len() >= 16 => {
            let change = u32::from_ne_bytes(body[12..16].try_into().unwrap());
            const UP_OR_RUNNING: u32 = 0x1 | 0x40 | 0x10000;
            let link_reset = kind == 17 || change & UP_OR_RUNNING != 0;
            NetworkEvent {
                check_link: true,
                link_reset,
                link_indices: if link_reset {
                    vec![u32::from_ne_bytes(body[4..8].try_into().unwrap())]
                } else {
                    Vec::new()
                },
                uncertain: false,
                touched: true,
            }
        }
        24 | 25 if body.len() >= 12 => {
            let mut table = u32::from(body[4]);
            // rtattr header is nlmsghdr-aligned after the 16-byte rtmsg body.
            let mut pos = 12;
            while pos + 4 <= body.len() {
                let len = u16::from_ne_bytes([body[pos], body[pos + 1]]) as usize;
                let rta_type = u16::from_ne_bytes([body[pos + 2], body[pos + 3]]);
                if len < 4 || pos + len > body.len() {
                    break;
                }
                if rta_type == 15 && len >= 8 {
                    table = u32::from_ne_bytes(body[pos + 4..pos + 8].try_into().unwrap());
                }
                pos += (len + 3) & !3;
            }
            if table == ignore_table {
                return NetworkEvent::default();
            }
            NetworkEvent {
                touched: true,
                ..Default::default()
            }
        }
        _ => NetworkEvent::default(),
    }
}

fn merge_events(buf: &[u8], ignore_table: u32) -> Option<NetworkEvent> {
    let mut out = NetworkEvent::default();
    let mut pos = 0usize;
    while pos + 16 <= buf.len() {
        let len = u32::from_ne_bytes(buf[pos..pos + 4].try_into().unwrap()) as usize;
        if len < 16 || pos + len > buf.len() {
            break;
        }
        merge_network_event(&mut out, parse_message(&buf[pos..pos + len], ignore_table));
        pos += (len + 3) & !3;
    }
    out.touched.then_some(out)
}

// UDP connect() performs a pure kernel route lookup without sending packets.
// Comparing the chosen source address and interface flags ignores unrelated
// route-table churn and catches real default-egress interface/failover changes.
fn default_egress_signature() -> String {
    let mut parts = Vec::new();
    for target in ["192.0.2.1:80", "[2606:4700:4700::1111]:80"] {
        let bind = if target.contains('[') {
            "[::]:0"
        } else {
            "0.0.0.0:0"
        };
        if let Ok(s) = std::net::UdpSocket::bind(bind)
            && s.connect(target).is_ok()
            && let Ok(local) = s.local_addr()
        {
            parts.push(format!("src:{}", local.ip()));
        }
    }
    // Default routes carry interface and gateway identity even when a new
    // network assigns the same private source address.
    if let Ok(table) = std::fs::read_to_string("/proc/net/route") {
        for line in table.lines().skip(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() >= 8 && fields[1] == "00000000" && fields[7] == "00000000" {
                parts.push(format!("v4:{}:{}:{}", fields[0], fields[2], fields[3]));
            }
        }
    }
    if let Ok(table) = std::fs::read_to_string("/proc/net/ipv6_route") {
        for line in table.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() >= 10
                && fields[0] == "00000000000000000000000000000000"
                && fields[1] == "00"
            {
                parts.push(format!("v6:{}:{}:{}", fields[9], fields[4], fields[3]));
            }
        }
    }
    parts.join("|")
}

fn default_egress_ifindices() -> std::collections::HashSet<u32> {
    let mut names = std::collections::HashSet::<String>::new();
    if let Ok(table) = std::fs::read_to_string("/proc/net/route") {
        for line in table.lines().skip(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() >= 8 && fields[1] == "00000000" && fields[7] == "00000000" {
                names.insert(fields[0].to_owned());
            }
        }
    }
    if let Ok(table) = std::fs::read_to_string("/proc/net/ipv6_route") {
        for line in table.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() >= 10
                && fields[0] == "00000000000000000000000000000000"
                && fields[1] == "00"
            {
                names.insert(fields[9].to_owned());
            }
        }
    }
    names
        .into_iter()
        .filter_map(|name| {
            let name = std::ffi::CString::new(name).ok()?;
            // SAFETY: the interface name is NUL-terminated and borrowed for
            // this call only; if_nametoindex does not retain the pointer.
            let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
            (index != 0).then_some(index)
        })
        .collect()
}

fn touches_default_egress(
    batch: &NetworkEvent,
    default_links: &std::collections::HashSet<u32>,
) -> bool {
    batch
        .link_indices
        .iter()
        .any(|index| default_links.contains(index))
}

fn merge_network_event(batch: &mut NetworkEvent, next: NetworkEvent) {
    batch.check_link |= next.check_link;
    batch.link_reset |= next.link_reset;
    batch.link_indices.extend(next.link_indices);
    batch.uncertain |= next.uncertain;
    batch.touched |= next.touched;
}

fn event(
    fd: &std::os::fd::OwnedFd,
    buf: &mut [u8],
    ignore_table: u32,
) -> io::Result<Option<NetworkEvent>> {
    use std::os::fd::AsRawFd;
    // SAFETY: both buffers are live and their sizes are explicitly supplied.
    unsafe {
        let mut src: libc::sockaddr_nl = std::mem::zeroed();
        let mut len = std::mem::size_of_val(&src) as libc::socklen_t;
        let n = libc::recvfrom(
            fd.as_raw_fd(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            libc::MSG_DONTWAIT | libc::MSG_TRUNC,
            std::ptr::from_mut(&mut src).cast(),
            &mut len,
        );
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::ENOBUFS) {
                return Ok(Some(NetworkEvent {
                    check_link: true,
                    link_reset: true,
                    link_indices: vec![],
                    uncertain: true,
                    touched: true,
                }));
            }
            return Err(e);
        }
        if n as usize > buf.len() {
            // Oversized skb: drop incomplete netlink sequence and re-check.
            return Ok(Some(NetworkEvent {
                check_link: true,
                link_reset: false,
                link_indices: vec![],
                uncertain: true,
                touched: true,
            }));
        }
        if n < 16 || len as usize != std::mem::size_of_val(&src) || src.nl_pid != 0 {
            return Ok(None);
        }
        Ok(merge_events(&buf[..n as usize], ignore_table))
    }
}

pub(super) async fn network_events(
    mut health: tokio::net::unix::OwnedWriteHalf,
    lease: &super::rules::Lease,
) -> Result<()> {
    use tokio::io::{AsyncWriteExt, Interest};
    if env::var_os(SESSION).is_none() {
        return std::future::pending().await;
    }
    let mut scratch = vec![0u8; 65536];
    let mut last_signature = default_egress_signature();
    let mut retry = Duration::from_secs(1);
    let mut recovering = false;
    'subscribe: loop {
        let events = match route_events() {
            Ok(events) => events,
            Err(error) => {
                if !recovering {
                    tracing::debug!(%error, "Root route-event monitor unavailable");
                }
                recovering = true;
                tokio::time::sleep(retry).await;
                retry = (retry * 2).min(Duration::from_secs(15));
                let signature = default_egress_signature();
                if signature != last_signature {
                    health.write_u8(4).await?;
                    last_signature = signature;
                }
                continue;
            }
        };
        if recovering {
            // Sample after subscribing too; changes during bind/reopen have
            // no event on the old descriptor and must not be missed.
            super::rules::check_tunnel()?;
        }
        let signature = default_egress_signature();
        if signature != last_signature {
            health.write_u8(4).await?;
            last_signature = signature;
        }
        loop {
            let mut batch = match events
                .async_io(Interest::READABLE, |fd| {
                    event(fd, &mut scratch, lease.table())
                })
                .await
            {
                Ok(Some(event)) => event,
                Ok(None) => continue,
                Err(error) => {
                    if !recovering {
                        tracing::debug!(%error, "Root route-event monitor failed; reopening");
                    }
                    recovering = true;
                    drop(events);
                    tokio::time::sleep(retry).await;
                    retry = (retry * 2).min(Duration::from_secs(15));
                    continue 'subscribe;
                }
            };
            recovering = false;
            retry = Duration::from_secs(1);
            // Coalesce the address/route burst of a single network switch.
            tokio::time::sleep(Duration::from_millis(450)).await;
            for _ in 0..64 {
                match event(events.get_ref(), &mut scratch, lease.table()) {
                    Ok(Some(v)) => merge_network_event(&mut batch, v),
                    Ok(None) => break,
                    Err(_) => break,
                }
            }
            if batch.check_link {
                super::rules::check_tunnel()?;
            }
            let signature = default_egress_signature();
            let egress_changed = signature != last_signature;
            let signature_empty = signature.is_empty();
            let default_links = default_egress_ifindices();
            let default_link_reset = touches_default_egress(&batch, &default_links);
            last_signature = signature;
            if batch.touched
                && (egress_changed
                    || batch.uncertain
                    || default_link_reset
                    || (batch.link_reset && signature_empty && default_links.is_empty()))
            {
                health.write_u8(4).await?;
            }
        }
    }
}

#[test]
fn netlink_batches_parse_all_messages_and_ignore_own_routes() {
    let mut link = vec![0u8; 32];
    link[0..4].copy_from_slice(&32u32.to_ne_bytes());
    link[4..6].copy_from_slice(&16u16.to_ne_bytes());
    link[28..32].copy_from_slice(&1u32.to_ne_bytes());
    link[20..24].copy_from_slice(&7u32.to_ne_bytes());
    assert_eq!(
        merge_events(&link, 1234),
        Some(NetworkEvent {
            check_link: true,
            link_reset: true,
            link_indices: vec![7],
            uncertain: false,
            touched: true,
        })
    );

    // Two concatenated messages in one recvmsg datagram must both be read.
    let mut route = vec![0u8; 36];
    route[0..4].copy_from_slice(&36u32.to_ne_bytes());
    route[4..6].copy_from_slice(&24u16.to_ne_bytes());
    route[17] = 0; // rtmsg dst_len at 16 + 1
    route[20] = 254; // rtmsg table at 16 + 4
    let mut own = route.clone();
    own[20] = 234; // Lyris private routing table
    let mut joined = link.clone();
    joined.extend_from_slice(&route);
    joined.extend_from_slice(&own);
    assert_eq!(
        merge_events(&joined, 234),
        Some(NetworkEvent {
            check_link: true,
            link_reset: true,
            link_indices: vec![7],
            uncertain: false,
            touched: true,
        })
    );
    assert_eq!(merge_events(&own, 234), None);
    assert_eq!(
        merge_events(&route, 234),
        Some(NetworkEvent {
            check_link: false,
            link_reset: false,
            link_indices: vec![],
            uncertain: false,
            touched: true,
        })
    );
    // Larger RTA_TABLE attribute overrides rtm_table byte.
    // A route in a >255 table carries RTA_TABLE as the first attribute right
    // after the 12-byte rtmsg (nlmsghdr is 16 bytes, so offset 28 overall).
    let mut big_table = vec![0u8; 48];
    big_table[0..4].copy_from_slice(&48u32.to_ne_bytes());
    big_table[4..6].copy_from_slice(&24u16.to_ne_bytes());
    big_table[20] = 252;
    big_table[28..32].copy_from_slice(&[8, 0, 15, 0]);
    big_table[32..36].copy_from_slice(&777u32.to_ne_bytes());
    assert_eq!(merge_events(&big_table, 777), None);
}

#[test]
fn link_flaps_reset_only_the_current_default_egress() {
    let batch = NetworkEvent {
        check_link: true,
        link_reset: true,
        link_indices: vec![7],
        uncertain: false,
        touched: true,
    };
    let defaults = [7, 9].into_iter().collect();
    assert!(touches_default_egress(&batch, &defaults));
    let unrelated = [3, 9].into_iter().collect();
    assert!(!touches_default_egress(&batch, &unrelated));
    let no_index = NetworkEvent {
        link_reset: true,
        touched: true,
        ..Default::default()
    };
    assert!(!touches_default_egress(&no_index, &defaults));
}

#[test]
fn drain_coalescing_preserves_default_link_flap() {
    let mut first = NetworkEvent {
        check_link: true,
        touched: true,
        ..Default::default()
    };
    let drained = NetworkEvent {
        check_link: true,
        link_reset: true,
        link_indices: vec![7],
        touched: true,
        ..Default::default()
    };
    merge_network_event(&mut first, drained);
    assert!(touches_default_egress(
        &first,
        &[7, 9].into_iter().collect()
    ));
}
