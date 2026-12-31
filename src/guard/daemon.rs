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
            b'U' => "guard_tun",
            b'P' => "guard_policy",
            b'A' => "guard_rules",
            b'F' => "recover",
            b'4' => "guard_mangle4",
            b'6' => "guard_mangle6",
            b'I' => "guard_ip_rule",
            b'T' => "guard_table",
            b'M' => "guard_mark",
            b'X' => "guard_conflict",
            b'V' => "guard_tunnel",
            b'J' => "guard_journal",
            b'H' => "guard_share",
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
    ensure!(
        !cfg!(target_os = "android") || !opt.ipv4_only,
        "dual stack required"
    );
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

// Passive kernel multicast only. No network polling timer and no profile data
// on this channel. Some ROMs restrict netlink; the control network command
// remains usable without this optional source of handoff notifications.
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
        // RTMGRP_LINK, IPv4 and IPv6 local addresses and routes.
        addr.nl_groups = 0x1 | 0x10 | 0x40 | 0x100 | 0x400;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NetworkEvent {
    check_link: bool,
    reset: bool,
}

fn classify(header: &[u8; 32], n: usize) -> NetworkEvent {
    // Linux rtnetlink: nlmsghdr followed by ifinfomsg. A NEWLINK
    // notification also covers metadata (e.g. wireless stats). Always
    // recheck conflicts, but don't tear down sessions for those updates.
    let kind = u16::from_ne_bytes([header[4], header[5]]);
    let changed = u32::from_ne_bytes(header[28..32].try_into().unwrap());
    const UP_OR_RUNNING: u32 = 0x1 | 0x40 | 0x10000; // UP, RUNNING, LOWER_UP
    NetworkEvent {
        check_link: matches!(kind, 16 | 17),
        reset: kind != 16 || n < 32 || changed & UP_OR_RUNNING != 0,
    }
}

fn event(fd: &std::os::fd::OwnedFd) -> io::Result<Option<NetworkEvent>> {
    use std::os::fd::AsRawFd;
    let mut header = [0u8; 32];
    let n;
    // SAFETY: both buffers are live and their sizes are explicitly supplied.
    // Inspect only the sender and fixed headers. Ignore all attributes.
    unsafe {
        let mut src: libc::sockaddr_nl = std::mem::zeroed();
        let mut len = std::mem::size_of_val(&src) as libc::socklen_t;
        n = libc::recvfrom(
            fd.as_raw_fd(),
            header.as_mut_ptr().cast(),
            header.len(),
            libc::MSG_DONTWAIT,
            std::ptr::from_mut(&mut src).cast(),
            &mut len,
        );
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::ENOBUFS) {
                return Ok(Some(NetworkEvent {
                    check_link: true,
                    reset: true,
                }));
            }
            return Err(e);
        }
        if n < 16 || len as usize != std::mem::size_of_val(&src) || src.nl_pid != 0 {
            return Ok(None);
        }
    }
    Ok(Some(classify(&header, n as usize)))
}

pub(super) async fn network_events(
    mut health: tokio::net::unix::OwnedWriteHalf,
    lease: &super::rules::Lease,
) -> Result<()> {
    use tokio::io::{AsyncWriteExt, Interest};
    if env::var_os(SESSION).is_none() {
        return std::future::pending().await;
    }
    let Ok(events) = route_events() else {
        ensure!(!lease.sharing(), "cannot supervise sharing");
        return std::future::pending().await;
    };
    loop {
        let mut batch = match events.async_io(Interest::READABLE, event).await {
            Ok(Some(event)) => event,
            Ok(None) => continue,
            Err(_) if !lease.sharing() => return std::future::pending().await,
            Err(e) => return Err(e.into()),
        };
        // Coalesce the address/route burst of a single network switch.
        tokio::time::sleep(Duration::from_millis(450)).await;
        for _ in 0..255 {
            match event(events.get_ref()) {
                Ok(Some(v)) => {
                    batch.check_link |= v.check_link;
                    batch.reset |= v.reset;
                }
                Ok(None) => continue,
                Err(_) => break,
            }
        }
        if batch.check_link {
            super::rules::check_tunnel()?;
        }
        lease.check_sharing()?;
        if batch.reset {
            health.write_u8(4).await?;
        }
    }
}

#[test]
fn metadata_checks_conflicts_without_flushing_tunnels() {
    let mut header = [0; 32];
    header[4..6].copy_from_slice(&16u16.to_ne_bytes());
    assert_eq!(
        classify(&header, 32),
        NetworkEvent {
            check_link: true,
            reset: false
        }
    );
    assert!(classify(&header, 16).reset);
    for change in [1u32, 0x40, 0x10000, u32::MAX] {
        header[28..].copy_from_slice(&change.to_ne_bytes());
        assert!(classify(&header, 32).reset);
    }
    for kind in [17u16, 20, 21, 24, 25] {
        header[4..6].copy_from_slice(&kind.to_ne_bytes());
        header[28..].fill(0);
        assert!(classify(&header, 32).reset);
    }
}
