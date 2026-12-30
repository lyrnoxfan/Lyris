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
    fn command(&self, mode: &str) -> Result<Command> {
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
        Ok(cmd)
    }
}
pub(super) fn cleanup(uid: u32, tag: u32) -> Result<()> {
    let files = Files::new(uid, tag);
    let armed = files.pid.with_extension("armed");
    if armed.exists() {
        ensure!(
            files.command("--stop")?.status()?.success(),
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
pub(super) async fn start(opt: &Options, tag: u32, port: u16) -> Result<tokio::process::Child> {
    daemon::stage(b'B')?;
    let files = Files::new(opt.uid, tag);
    let probe = files.command("--probe")?;
    let bridge = std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port();
    ensure!(bridge != port, "port conflict");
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
    let mut child = tokio::process::Command::from(files.command("--start")?).spawn()?;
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
    let dest = SocketAddr::new(addr.host.parse()?, addr.port);
    ensure!(
        !dest.ip().is_multicast()
            && !dest.ip().is_unspecified()
            && (!dest.ip().to_canonical().is_loopback() || dest.port() == 53),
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
async fn session(mut tcp: TcpStream, opt: Arc<Options>, limit: Arc<Semaphore>) -> Result<()> {
    let src = tcp.peer_addr()?;
    ensure!(
        src.ip().is_loopback()
            && sockets::owner(src, tcp.local_addr()?, false).is_some_and(|x| x.uid == 0),
        "bridge uid"
    );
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
        tcp.set_nodelay(true)?;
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
                    if !sockets::owner(from,local,true).is_some_and(|o|o.uid==0){continue}
                    socket.connect(from).await?;source=Some(from);
                }
                let mut body=&buf[3..n];
                let Ok(t)=wire::Target::read(&mut body).await else{continue};
                if !senders.contains_key(&t){
                    if senders.len()>=64{continue}
                    let permit=limit.clone().try_acquire_owned()?;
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
            Some(_)=tasks.join_next()=>{},
            result=listener.accept()=>{
                let(sock,_)=result?;
                let Ok(permit)=limit.clone().try_acquire_owned() else{continue};
                let(opt,limit)=(opt.clone(),limit.clone());
                tasks.spawn(async move{let _permit=permit;session(sock,opt,limit).await});
            }
        }
    }
}
