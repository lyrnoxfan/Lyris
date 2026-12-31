//! Loopback-only mixed proxy. Never consume TLS application bytes while parsing CONNECT.
use crate::tunnel::Queued;
use crate::{
    client::App,
    server,
    tunnel::{IDLE, Packet, SETUP},
    wire::{Stream, Target},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::Arc,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    sync::mpsc,
    time::timeout,
};

async fn header(sock: &mut TcpStream) -> Result<String> {
    let mut data = Vec::with_capacity(512);
    let mut buf = [0; 2048];
    loop {
        let n = sock.peek(&mut buf).await?;
        ensure!(n > 0, "header EOF");
        let start = data.len().saturating_sub(3);
        data.extend(&buf[..n]);
        ensure!(data.len() <= 32768, "header too long");
        if let Some(i) = data[start..].windows(4).position(|w| w == b"\r\n\r\n") {
            let end = start + i + 4;
            let consumed = end - (data.len() - n);
            sock.read_exact(&mut buf[..consumed]).await?;
            data.truncate(end - 4);
            return Ok(String::from_utf8(data)?);
        }
        sock.read_exact(&mut buf[..n]).await?;
    }
}
enum Incoming {
    Tcp(Target, Vec<u8>, &'static str),
    Udp(u16),
}
async fn parse(sock: &mut TcpStream) -> Result<Incoming> {
    let mut first = [0];
    ensure!(sock.peek(&mut first).await? == 1, "empty");
    if first[0] == 5 {
        sock.read_u8().await?;
        let mut methods = vec![0; sock.read_u8().await? as usize];
        sock.read_exact(&mut methods).await?;
        if !methods.contains(&0) {
            sock.write_all(&[5, 255]).await?;
            bail!("method");
        }
        sock.write_all(&[5, 0]).await?;
        ensure!(sock.read_u8().await? == 5, "SOCKS version");
        let cmd = sock.read_u8().await?;
        ensure!(sock.read_u8().await? == 0, "RSV");
        if cmd == 3 {
            let n = match sock.read_u8().await? {
                1 => 4,
                4 => 16,
                3 => sock.read_u8().await? as usize,
                _ => bail!("address"),
            };
            let mut bytes = vec![0; n];
            sock.read_exact(&mut bytes).await?;
            return Ok(Incoming::Udp(sock.read_u16().await?));
        }
        ensure!(cmd == 1, "SOCKS command");
        return Ok(Incoming::Tcp(Target::read(sock).await?, vec![], "socks5"));
    }
    let raw = header(sock).await?;
    let mut lines = raw.split("\r\n");
    let mut parts = lines.next().context("request line")?.split(' ');
    let (method, uri, version) = (
        parts.next().context("method")?,
        parts.next().context("URI")?,
        parts.next().context("version")?,
    );
    ensure!(
        matches!(version, "HTTP/1.1" | "HTTP/1.0")
            && parts.next().is_none()
            && method.bytes().all(|c| c.is_ascii_uppercase()),
        "malformed request"
    );
    if method == "CONNECT" {
        return Ok(Incoming::Tcp(Target::parse(uri)?, vec![], "http"));
    }
    let abs = uri
        .strip_prefix("http://")
        .context("absolute URL required")?;
    let (authority, path) = abs.split_at(abs.find(['/', '?']).unwrap_or(abs.len()));
    let dest = if authority.contains(':') && !authority.ends_with(']') {
        Target::parse(authority)?
    } else {
        Target::new(authority.trim_matches(['[', ']']).to_string(), 80)?
    };
    let path = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    let mut new =
        format!("{method} {path} {version}\r\nHost: {authority}\r\nConnection: close\r\n");
    let mut length = false;
    for l in lines {
        let (key, val) = l.split_once(':').context("field")?;
        ensure!(
            !key.is_empty()
                && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                && !val.contains(['\r', '\n', '\0']),
            "invalid header"
        );
        match key.to_ascii_lowercase().as_str() {
            "proxy-authorization" | "proxy-connection" | "connection" | "host" | "keep-alive" => {
                continue;
            }
            "transfer-encoding" | "upgrade" => {
                bail!("use CONNECT for upgraded or chunked requests")
            }
            "content-length" => {
                ensure!(
                    !length && val.trim().parse::<u64>().is_ok(),
                    "invalid length"
                );
                length = true;
            }
            _ => {}
        }
        new.push_str(l);
        new.push_str("\r\n");
    }
    new.push_str("\r\n");
    Ok(Incoming::Tcp(dest, new.into_bytes(), "http"))
}
pub async fn mixed(mut sock: TcpStream, app: Arc<App>) -> Result<()> {
    sock.set_nodelay(true)?;
    let incoming = timeout(SETUP, parse(&mut sock)).await??;
    match incoming {
        Incoming::Udp(port) => udp_associate(sock, app, port).await,
        Incoming::Tcp(t, header, kind) => {
            let Ok(Ok((mut upstream, live))) = timeout(SETUP * 2, app.tcp(t, kind, None)).await
            else {
                if kind == "socks5" {
                    sock.write_all(&[5, 2, 0, 1, 0, 0, 0, 0, 0, 0]).await?
                } else {
                    sock.write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\nContent-Length: 0\r\n\r\n").await?
                }
                return Ok(());
            };
            if kind == "socks5" {
                sock.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?
            } else if header.is_empty() {
                sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                    .await?
            } else {
                upstream.write_all(&header).await?;
                live.sent(header.len());
            }
            server::transfer(Box::new(sock), upstream, &live).await
        }
    }
}
async fn udp_associate(mut control: TcpStream, app: Arc<App>, port: u16) -> Result<()> {
    let peer = control.peer_addr()?.ip();
    let socket = Arc::new(UdpSocket::bind(SocketAddr::new(control.local_addr()?.ip(), 0)).await?);
    crate::tunnel::tune_udp_socket(&socket);
    let reply = Target::parse(&socket.local_addr()?.to_string())?.binary();
    control.write_all(&[5, 0, 0]).await?;
    control.write_all(&reply).await?;
    let mut buf = vec![0; 65535];
    let mut targets: HashMap<Target, mpsc::Sender<Queued>> = HashMap::new();
    let mut addr = if port == 0 {
        None
    } else {
        Some(SocketAddr::new(peer, port))
    };
    let mut tasks = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
        _=control.read_u8()=>return Ok(()),
        _=tokio::time::sleep(IDLE)=>return Ok(()),
        Some(_)=tasks.join_next()=>targets.retain(|_,s|!s.is_closed()),
        recv=socket.recv_from(&mut buf)=>{
        let (n,from)=recv?;
        if from.ip()!=peer||addr.is_some_and(|x|x!=from)||n<4||buf[..3]!=[0;3]{continue}
        let mut data=&buf[3..n];let Ok(dest)=Target::read(&mut data).await else{continue};addr=Some(from);
        if !targets.contains_key(&dest){
        if targets.len()>=64{continue}
        let Ok(slot)=app.limit.clone().try_acquire_owned()else{continue};
        let (tx,mut rx)=mpsc::channel::<Queued>(16);
        targets.insert(dest.clone(),tx);
        let (a,s,t)=(app.clone(),socket.clone(),dest.clone());
        tasks.spawn(async move{
        let _slot=slot;let(mut up,live)=timeout(SETUP*2,a.udp(t.clone(),"socks5",None)).await??;
        let mut prefix=vec![0;3];prefix.extend(t.binary());
        let mut msg=vec![0;65535];msg[..prefix.len()].copy_from_slice(&prefix);
        loop{tokio::select!{
        data=rx.recv()=>{let Some(data)=data else{break};up.send(&data).await?;live.sent(data.len());},
        recv=up.recv(&mut msg[prefix.len()..])=>{let len=recv?;s.send_to(&msg[..prefix.len()+len],from).await?;live.received(len);},
        _=tokio::time::sleep(IDLE)=>break
        }}Ok::<_,anyhow::Error>(())
        });
        }
        if let Some(sender)=targets.get(&dest) && !Queued::offer(sender,bytes::Bytes::copy_from_slice(data)) {
            app.stats.queue_drops.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
        }
        }
        }
    }
}
async fn socks(addr: &str, cmd: u8, target: &[u8]) -> Result<(TcpStream, SocketAddr)> {
    let mut sock = TcpStream::connect(addr).await?;
    sock.write_all(&[5, 1, 0]).await?;
    ensure!(sock.read_u16().await? == 0x500, "unsupported SOCKS auth");
    sock.write_all(&[5, cmd, 0]).await?;
    sock.write_all(target).await?;
    let mut res = [0; 3];
    sock.read_exact(&mut res).await?;
    ensure!(res == [5, 0, 0], "SOCKS refused");
    let ip = match sock.read_u8().await? {
        1 => IpAddr::V4(sock.read_u32().await?.into()),
        4 => IpAddr::V6(sock.read_u128().await?.into()),
        3 => {
            let mut name = vec![0; sock.read_u8().await? as usize];
            sock.read_exact(&mut name).await?;
            ensure!(cmd == 1, "relay must return IP");
            sock.peer_addr()?.ip()
        }
        _ => bail!("invalid SOCKS address"),
    };
    let ip = if ip.is_unspecified() {
        sock.peer_addr()?.ip()
    } else {
        ip
    };
    let port = sock.read_u16().await?;
    Ok((sock, SocketAddr::new(ip, port)))
}
pub async fn upstream_tcp(up: &str, t: &Target) -> Result<Stream> {
    if let Some(addr) = up.strip_prefix("socks5://") {
        return Ok(Box::new(socks(addr, 1, &t.binary()).await?.0));
    }
    let addr = up.strip_prefix("http://").context("unsupported proxy")?;
    let mut sock = TcpStream::connect(addr).await?;
    let dst = t.authority();
    sock.write_all(format!("CONNECT {dst} HTTP/1.1\r\nHost: {dst}\r\n\r\n").as_bytes())
        .await?;
    let head = header(&mut sock).await?;
    ensure!(
        head.split_ascii_whitespace().nth(1) == Some("200"),
        "HTTP refused"
    );
    Ok(Box::new(sock))
}
pub async fn upstream_udp(up: &str, t: &Target) -> Result<Packet> {
    let addr = up.strip_prefix("socks5://").context("proxy lacks UDP")?;
    let (control, relay) = socks(addr, 3, &[1, 0, 0, 0, 0, 0, 0]).await?;
    let socket = UdpSocket::bind(if relay.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    })
    .await?;
    socket.connect(relay).await?;
    let mut prefix = vec![0; 3];
    prefix.extend(t.binary());
    Ok(Packet::Socks {
        socket,
        prefix,
        scratch: Vec::new(),
        control,
    })
}
