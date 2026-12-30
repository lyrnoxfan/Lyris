//! Standalone bpf2socks adapter. Only Root-owned loopback SOCKS sessions
//! reach the existing private guard channel. There is no configurable exec path.
use super::{IDLE, Options, Origin, Packet, SETUP, daemon, rules, sockets, wire};
use crate::tunnel::Queued;
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashMap,
    fs,
    net::SocketAddr,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::{Semaphore, mpsc},
    time::timeout,
};

struct Files {
    config: PathBuf,
    pid: PathBuf,
    pins: PathBuf,
}
impl Files {
    fn new(uid: u32, tag: u32) -> Self {
        let root = rules::root();
        Self {
            config: root.join(format!("bridge-{uid}-{tag}.json")),
            pid: root.join(format!("bridge-{uid}-{tag}.pid")),
            pins: PathBuf::from(format!("/sys/fs/bpf/lyris_{uid}_{tag}")),
        }
    }
    fn command(&self, mode: &str, gid: Option<u32>) -> Result<Command> {
        ensure!(cfg!(target_os = "android"), "Android bridge only");
        let exe = std::env::current_exe()?;
        ensure!(
            exe.starts_with("/data/app") && exe.ends_with("liblyris.so"),
            "APK installation required"
        );
        let helper = exe.with_file_name("libbpf2socks.so");
        for path in [&helper, helper.parent().context("install directory")?] {
            let md = fs::symlink_metadata(path)?;
            ensure!(
                matches!(md.uid(), 0 | 1000) && md.mode() & 0o022 == 0 && !md.is_symlink(),
                "untrusted install"
            );
        }
        let mut cmd = Command::new(helper);
        cmd.env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .args([mode, "--config"])
            .arg(&self.config);
        if mode != "--probe" {
            cmd.arg("--pid").arg(&self.pid);
        }
        // bpf2socks uses getegid() as self_bypass_gid. Running the helper with
        // euid=0 and egid=app_uid keeps full root/BPF privileges while ensuring:
        // 1) Lyris's own client (gid=app_uid) bypasses ALL hooks including UDP:53
        //    (preventing DNS loops), and
        // 2) Android netd (uid=0, gid=0) is NOT matched by self_bypass_gid, so
        //    system DNS queries on UDP:53 are intercepted and routed via Lyris.
        if let Some(g) = gid {
            use std::os::unix::process::CommandExt;
            // SAFETY: setresgid is async-signal-safe and called in the child before exec.
            unsafe {
                cmd.pre_exec(move || {
                    if libc::setresgid(g, g, g) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        Ok(cmd)
    }
}
pub(super) fn cleanup(uid: u32, tag: u32) -> Result<()> {
    let files = Files::new(uid, tag);
    let armed = files.pid.with_extension("armed");
    if armed.exists() {
        ensure!(
            files.command("--stop", None)?.status()?.success(),
            "bridge cleanup failed"
        );
        fs::remove_file(armed)?;
    }
    if files.config.exists() {
        fs::remove_file(&files.config)?;
    }
    if files.pins.exists() {
        fs::remove_dir(files.pins)?
    }
    for path in [files.pid.with_extension("pid.lock"), files.pid] {
        if path.exists() {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}
fn config(uid: u32, lan: bool, port: u16, bridge: u16, files: &Files) -> serde_json::Value {
    let mut value = serde_json::json!({
        "socksHost":"127.0.0.1","socksPort":port,"bridgeListenAddress":"0.0.0.0","bridgePort":bridge,
        "pinnedObjectDir":files.pins,"enableIpv6":true,"enableDnsHijack":true,
        "maxTcpSessions":256,"maxUdpSessions":256,"maxUdpBindings":1024,"maxUdpPendingBytes":4194304,
        "policy":{"mode":2,"bypassUids":[0,uid]}
    });
    if lan {
        value["bypassPrivateCidrsV4"] =
            serde_json::json!(["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"]);
        value["bypassPrivateCidrsV6"] = serde_json::json!(["fc00::/7"]);
    }
    value
}

fn pick_bridge_port(socks_port: u16) -> Result<u16> {
    use socket2::{Domain, Socket, Type};
    use std::net::{Ipv4Addr, Ipv6Addr};
    for _ in 0..16 {
        let tcp4 = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        let port = tcp4.local_addr()?.port();
        if port == socks_port {
            continue;
        }
        let Ok(_udp4) = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)) else {
            continue;
        };
        let Ok(tcp6) = Socket::new(Domain::IPV6, Type::STREAM, None) else {
            continue;
        };
        if tcp6.set_only_v6(true).is_err()
            || tcp6
                .bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)).into())
                .is_err()
        {
            continue;
        }
        let Ok(udp6) = Socket::new(Domain::IPV6, Type::DGRAM, None) else {
            continue;
        };
        if udp6.set_only_v6(true).is_err()
            || udp6
                .bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)).into())
                .is_err()
        {
            continue;
        }
        return Ok(port);
    }
    bail!("no free bridge port")
}

pub(super) async fn start(opt: &Options, tag: u32, port: u16) -> Result<tokio::process::Child> {
    daemon::stage(b'B')?;
    let files = Files::new(opt.uid, tag);
    let probe = files.command("--probe", Some(opt.uid))?;
    let bridge = pick_bridge_port(port)?;
    fs::DirBuilder::new().mode(0o700).create(&files.pins)?;
    crate::identity::private(
        &files.config,
        &config(opt.uid, opt.lan, port, bridge, &files),
    )?;
    ensure!(
        timeout(
            Duration::from_secs(6),
            tokio::process::Command::from(probe)
                .kill_on_drop(true)
                .status()
        )
        .await??
        .success(),
        "unsupported BPF"
    );
    daemon::stage(b'D')?;
    // Probe is read-only. Only a launch attempt requires a matching --stop.
    crate::identity::private(&files.pid.with_extension("armed"), &tag)?;
    let mut child =
        tokio::process::Command::from(files.command("--start", Some(opt.uid))?).spawn()?;
    let pid = child.id().context("no bridge pid")?.to_string();
    timeout(Duration::from_secs(5), async {
        loop {
            ensure!(child.try_wait()?.is_none(), "bridge exited");
            if fs::read_to_string(&files.pid).is_ok_and(|s| s.trim() == pid) {
                return Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await??;
    Ok(child)
}

async fn channel(opt: &Options, addr: &wire::Target, udp: bool) -> Result<tokio::net::UnixStream> {
    let parsed: std::net::IpAddr = addr.host.parse()?;
    let dest = SocketAddr::new(parsed.to_canonical(), addr.port);
    ensure!(
        !dest.ip().is_multicast()
            && !dest.ip().is_unspecified()
            && (!dest.ip().is_loopback() || dest.port() == 53),
        "invalid target"
    );
    let mut s = opt.connect().await?;
    s.write_u8(2).await?;
    wire::send(
        &mut s,
        &Origin {
            dest,
            uid: None,
            udp,
        },
    )
    .await?;
    Ok(s)
}

fn expected_bridge_uid() -> u32 {
    #[cfg(test)]
    {
        // SAFETY: read-only credential query.
        unsafe { libc::geteuid() }
    }
    #[cfg(not(test))]
    {
        0
    }
}

async fn session(mut tcp: TcpStream, opt: Arc<Options>, limit: Arc<Semaphore>) -> Result<()> {
    let src = tcp.peer_addr()?;
    let expected = expected_bridge_uid();
    ensure!(
        src.ip().is_loopback()
            && sockets::owner(src, tcp.local_addr()?, false).is_some_and(|x| x.uid == expected),
        "bridge uid"
    );
    tcp.set_nodelay(true)?;
    let cmd = timeout(SETUP, async {
        let mut header = [0; 3];
        tcp.read_exact(&mut header).await?;
        ensure!(header == [5, 1, 0], "SOCKS greeting");
        tcp.write_all(&[5, 0]).await?;
        tcp.read_exact(&mut header).await?;
        ensure!(header[0] == 5 && header[2] == 0, "SOCKS command");
        match header[1] {
            1 => Ok(Some(wire::Target::read(&mut tcp).await?)),
            3 => {
                let mut addr = [0; 7];
                tcp.read_exact(&mut addr).await?;
                ensure!(addr == [1, 0, 0, 0, 0, 0, 0], "UDP association");
                Ok(None)
            }
            _ => bail!("unsupported command"),
        }
    })
    .await??;
    if let Some(t) = cmd {
        let mut remote = timeout(SETUP, channel(&opt, &t, false)).await??;
        tcp.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        tokio::io::copy_bidirectional(&mut tcp, &mut remote).await?;
        return Ok(());
    }
    let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
    let local = socket.local_addr()?;
    tcp.write_all(&[5, 0, 0, 1, 127, 0, 0, 1]).await?;
    tcp.write_u16(local.port()).await?;
    let mut tasks = tokio::task::JoinSet::new();
    let mut senders: HashMap<wire::Target, mpsc::Sender<Queued>> = HashMap::new();
    let mut source = None;
    let mut buf = vec![0; 65535];
    loop {
        tokio::select! {
            _=tcp.read_u8()=>break,
            _=tokio::time::sleep(IDLE)=>break,
            Some(_)=tasks.join_next()=>senders.retain(|_,s|!s.is_closed()),
            msg=socket.recv_from(&mut buf)=>{
                let(n,from)=msg?;
                if from.ip()!=src.ip()||n<4||buf[..3]!=[0;3]||source.is_some_and(|v|v!=from){continue}
                if source.is_none(){
                    if !sockets::owner(from,local,true).is_some_and(|o|o.uid==expected){continue}
                    socket.connect(from).await?;source=Some(from);
                }
                let mut body=&buf[3..n];
                let Ok(t)=wire::Target::read(&mut body).await else{continue};
                if !senders.contains_key(&t){
                    if senders.len()>=64{continue}
                    let Ok(permit)=limit.clone().try_acquire_owned() else{continue};
                    let(tx,mut rx)=mpsc::channel::<Queued>(16);
                    senders.insert(t.clone(),tx);
                    let(t,socket,opt)=(t.clone(),socket.clone(),opt.clone());
                    tasks.spawn(async move{
                        let _permit=permit;
                        let mut upstream=Packet::framed(Box::new(channel(&opt,&t,true).await?));
                        let mut data=vec![0;65535];let prefix=t.binary();let start=3+prefix.len();
                        data[3..start].copy_from_slice(&prefix);
                        loop{tokio::select!{
                            Some(bytes)=rx.recv()=>upstream.send(&bytes).await?,
                            n=upstream.recv(&mut data[start..])=>{socket.send(&data[..start+n?]).await?;},
                            _=tokio::time::sleep(IDLE)=>break,
                        }}
                        Ok::<_,anyhow::Error>(())
                    });
                }
                Queued::offer(&senders[&t],bytes::Bytes::copy_from_slice(body));
            }
        }
    }
    Ok(())
}
pub(super) async fn serve(
    listener: TcpListener,
    opt: Arc<Options>,
    limit: Arc<Semaphore>,
    mut child: tokio::process::Child,
) -> Result<()> {
    let mut tasks = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            _=child.wait()=>bail!("bridge exited"),
            Some(done)=tasks.join_next()=>{
                if let Ok(Err(err)) = done {
                    tracing::debug!(%err, "bridge session closed");
                }
            },
            result=listener.accept()=>{
                let(sock,_)=result?;
                let Ok(permit)=limit.clone().try_acquire_owned() else{continue};
                let(opt,limit)=(opt.clone(),limit.clone());
                tasks.spawn(async move{let _permit=permit;session(sock,opt,limit).await});
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::UnixListener;

    #[tokio::test]
    async fn pipelined_socks5_tcp_and_udp_bridge() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lyris-bridge-test-{}", rand::random::<u64>()));
        fs::create_dir_all(&dir)?;
        let sock_path = dir.join("guard.sock");
        let ipc = UnixListener::bind(&sock_path)?;
        let uid = expected_bridge_uid();

        // Mock app-side guard handler echoing TCP and framed UDP payloads.
        let ipc_task = tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = ipc.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let cmd = s.read_u8().await?;
                    ensure!(cmd == 2);
                    let origin: Origin = wire::get(&mut s).await?;
                    if origin.udp {
                        let mut p = Packet::framed(Box::new(s));
                        let mut buf = vec![0u8; 2048];
                        let n = p.recv(&mut buf).await?;
                        p.send(&buf[..n]).await?;
                    } else {
                        let mut buf = [0u8; 5];
                        s.read_exact(&mut buf).await?;
                        s.write_all(&buf).await?;
                    }
                    Ok::<_, anyhow::Error>(())
                });
            }
        });

        let opt = Arc::new(Options {
            path: sock_path,
            uid,
            include: vec![],
            exclude: vec![],
            lan: true,
            share: vec![],
            bpf2socks: true,
            ipv4_only: false,
        });
        let limit = Arc::new(Semaphore::new(32));
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let socks_addr = listener.local_addr()?;

        // 1. Pipelined SOCKS5 TCP CONNECT (exact bpf2socks handshake format)
        let srv_tcp = {
            let (opt, limit) = (opt.clone(), limit.clone());
            tokio::spawn(async move {
                let (sock, _) = listener.accept().await?;
                session(sock, opt, limit).await
            })
        };
        let mut client = TcpStream::connect(socks_addr).await?;
        // Pipelined: HELLO [5,1,0] + CONNECT 198.51.100.10:443
        client
            .write_all(&[5, 1, 0, 5, 1, 0, 1, 198, 51, 100, 10, 0x01, 0xbb])
            .await?;
        let mut reply = [0u8; 12];
        client.read_exact(&mut reply).await?;
        assert_eq!(&reply[..2], &[5, 0]);
        assert_eq!(&reply[2..6], &[5, 0, 0, 1]);
        client.write_all(b"hello").await?;
        let mut echoed = [0u8; 5];
        client.read_exact(&mut echoed).await?;
        assert_eq!(&echoed, b"hello");
        drop(client);
        let _ = srv_tcp.await;

        // 2. Pipelined SOCKS5 UDP ASSOCIATE + datagram echo (exact bpf2socks format)
        let listener2 = TcpListener::bind("127.0.0.1:0").await?;
        let socks_addr2 = listener2.local_addr()?;
        let srv_udp = {
            let (opt, limit) = (opt.clone(), limit.clone());
            tokio::spawn(async move {
                let (sock, _) = listener2.accept().await?;
                session(sock, opt, limit).await
            })
        };
        let mut ctrl = TcpStream::connect(socks_addr2).await?;
        ctrl.write_all(&[5, 1, 0, 5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
            .await?;
        let mut ureply = [0u8; 12];
        ctrl.read_exact(&mut ureply).await?;
        assert_eq!(&ureply[..6], &[5, 0, 5, 0, 0, 1]);
        let relay_port = u16::from_be_bytes([ureply[10], ureply[11]]);
        let relay = SocketAddr::from(([127, 0, 0, 1], relay_port));

        let udp = UdpSocket::bind("127.0.0.1:0").await?;
        udp.connect(relay).await?;
        // SOCKS5 UDP packet to 198.51.100.10:53 with payload b"ping"
        let pkt = [0, 0, 0, 1, 198, 51, 100, 10, 0, 53, b'p', b'i', b'n', b'g'];
        udp.send(&pkt).await?;
        let mut out = [0u8; 64];
        let n = timeout(Duration::from_secs(2), udp.recv(&mut out)).await??;
        assert_eq!(&out[..n], &pkt);

        drop(ctrl);
        let _ = srv_udp.await;
        ipc_task.abort();
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
