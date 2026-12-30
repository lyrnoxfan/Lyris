//! Root owns only marked loopback interception, sockets and the reversible rule set.
//! Routing, credentials, TLS and parsing of remote data stay in the unprivileged app.
mod rules;
mod sockets;
use crate::{
    client::{Local, State},
    server,
    tunnel::{IDLE, Packet, SETUP},
    wire::{self, Target},
};
use anyhow::{Result, bail, ensure};
pub use rules::{recover, watch};
use serde::{Deserialize, Serialize};
use std::{
    net::SocketAddr,
    os::unix::fs::MetadataExt,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, atomic::Ordering::Relaxed},
    time::Duration,
};
use tokio::{
    io::{self, AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UnixStream},
    sync::Semaphore,
    time::timeout,
};

#[derive(clap::Args)]
pub struct Options {
    pub path: PathBuf,
    pub uid: u32,
    #[arg(long, value_delimiter = ',', conflicts_with = "exclude")]
    pub include: Vec<u32>,
    #[arg(long, value_delimiter = ',')]
    pub exclude: Vec<u32>,
    #[arg(long)]
    pub lan: bool,
    /// Explicitly for isolated IPv4-only test networks.
    #[arg(long)]
    pub ipv4_only: bool,
}
#[derive(Serialize, Deserialize)]
struct Origin {
    dest: SocketAddr,
    uid: Option<u32>,
    udp: bool,
}
impl Options {
    async fn connect(&self) -> Result<UnixStream> {
        let s = UnixStream::connect(&self.path).await?;
        ensure!(s.peer_cred()?.uid() == self.uid, "unexpected app identity");
        Ok(s)
    }
}
pub async fn run(opt: Options) -> Result<()> {
    ensure!(unsafe { libc::geteuid() } == 0, "Root required");
    ensure!(
        opt.uid >= 10000
            && opt.path.is_absolute()
            && std::fs::symlink_metadata(&opt.path)?.uid() == opt.uid,
        "invalid app socket"
    );
    ensure!(
        !cfg!(target_os = "android") || !opt.ipv4_only,
        "dual stack required"
    );
    let opt = Arc::new(opt);
    let mut session = opt.connect().await?;
    let (tcp4, udp4) = sockets::listen(false)?;
    let port4 = tcp4.local_addr()?.port();
    let six = if opt.ipv4_only {
        None
    } else {
        Some(sockets::listen(true)?)
    };
    let port6 = six
        .as_ref()
        .map(|p| p.0.local_addr().map(|a| a.port()))
        .transpose()?;
    let lock = rules::prepare(&opt, port4, port6)?;
    let mut watchdog = Command::new(std::env::current_exe()?)
        .args(["watch", &opt.uid.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let result=async{
 rules::apply(&lock)?;
 session.write_u8(1).await?;
 let limit=Arc::new(Semaphore::new(256));
 let v6=async{
 if let Some((t,u))=six{tokio::select!{r=tcp_loop(t,opt.clone(),limit.clone())=>r,r=sockets::udp_loop(u,opt.clone(),limit.clone())=>r}}
 else{std::future::pending::<Result<()>>().await}
 };
 tokio::select!{
 _=crate::shutdown()=>Ok(()),
 _=session.read_u8()=>Ok(()),
 r=tcp_loop(tcp4,opt.clone(),limit.clone())=>r,
 r=sockets::udp_loop(udp4,opt.clone(),limit.clone())=>r,
 r=v6=>r,
 _=async{while watchdog.try_wait().ok().flatten().is_none()&&!rules::stopping(opt.uid){tokio::time::sleep(Duration::from_secs(2)).await;}}=>bail!("supervisor stopped")
 }
 }.await;
    let cleanup = rules::cleanup(&lock);
    drop(lock);
    drop(watchdog.stdin.take());
    let _ = watchdog.wait();
    cleanup?;
    result
}
async fn tcp_loop(
    listener: tokio::net::TcpListener,
    opt: Arc<Options>,
    limit: Arc<Semaphore>,
) -> Result<()> {
    loop {
        let (sock, src) = listener.accept().await?;
        let dest = sock.local_addr()?;
        if dest.ip().is_loopback() {
            continue;
        }
        let Ok(permit) = limit.clone().try_acquire_owned() else {
            continue;
        };
        let opt = opt.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let _ = forward_tcp(sock, opt, src, dest).await;
        });
    }
}
async fn forward_tcp(
    mut sock: TcpStream,
    opt: Arc<Options>,
    src: SocketAddr,
    dest: SocketAddr,
) -> Result<()> {
    let mut local = opt.connect().await?;
    let uid = sockets::owner(src, dest, false);
    local.write_u8(2).await?;
    wire::send(
        &mut local,
        &Origin {
            dest,
            uid,
            udp: false,
        },
    )
    .await?;
    io::copy_bidirectional(&mut sock, &mut local).await?;
    Ok(())
}
pub async fn serve(path: &str, state: State) -> Result<()> {
    let listener = Local::bind(path).await?;
    let mut workers = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
        incoming=listener.0.accept()=>{
        let (mut local,_)=incoming?;
        if local.peer_cred()?.uid()!=0{continue}
        let app=state.borrow().clone();
        let Ok(slot)=app.limit.clone().try_acquire_owned()else{continue};
        workers.spawn(async move{
        let _slot=slot;
        match timeout(SETUP,local.read_u8()).await??{
        1=>{
        if app.stats.transparent.swap(true,Relaxed){bail!("duplicate guard");}
        let _=local.read_u8().await;
        app.stats.transparent.store(false,Relaxed);
        },
        2=>{
        let origin:Origin=timeout(SETUP,wire::get(&mut local)).await??;
        let t=Target::new(origin.dest.ip().to_string(),origin.dest.port())?;
        if origin.uid.is_none()&&app.cfg.rules.iter().any(|r|r.uid.is_some()||r.package.is_some()){bail!("UID unknown for application-specific policy");}
        match (origin.udp,t.port){
        (false,53)=>app.dns_tcp(Box::new(local)).await?,
        (true,53)=>loop{
        let q=timeout(IDLE,wire::read(&mut local,65535)).await??;
        let answer=timeout(SETUP,app.dns.query_udp(&q)).await??;
        wire::write(&mut local,&answer).await?;
        },
        (false,_)=>{
        let (up,_live)=timeout(SETUP*2,app.tcp(t,"tproxy",origin.uid)).await??;
        server::transfer(Box::new(local),up,&app.stats).await?;
        },
        (true,_)=>{
        let (mut up,_live)=timeout(SETUP*2,app.udp(t,"tproxy",origin.uid)).await??;
        let mut down=Packet::framed(Box::new(local));
        let(mut a,mut b)=(vec![0;65535],vec![0;65535]);
        loop{tokio::select!{
        n=up.recv(&mut a)=>{let n=n?;down.send(&a[..n]).await?;app.stats.rx.fetch_add(n as u64,Relaxed);},
        n=down.recv(&mut b)=>{let n=n?;up.send(&b[..n]).await?;app.stats.tx.fetch_add(n as u64,Relaxed);},
        _=tokio::time::sleep(IDLE)=>break
        }}
        }
        }
        },
        _=>bail!("guard protocol"),
        }
        Ok::<(),anyhow::Error>(())
        });
        },
        Some(_)=workers.join_next()=>{}
        }
    }
}
