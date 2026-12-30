use super::{IDLE, Options, Origin, Packet, SETUP, wire};
use crate::tunnel::Queued;
use anyhow::Result;
use socket2::{Domain, Socket, Type};
use std::{
    collections::HashMap,
    io::{self, BufRead},
    mem::{size_of, zeroed},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    os::fd::AsRawFd,
    sync::Arc,
};
use tokio::{
    io::{AsyncWriteExt, Interest},
    net::{TcpListener, UdpSocket},
    sync::{Semaphore, mpsc},
    time::timeout,
};

pub(super) fn socket(v6: bool, kind: Type) -> io::Result<Socket> {
    let s = Socket::new(if v6 { Domain::IPV6 } else { Domain::IPV4 }, kind, None)?;
    s.set_nonblocking(true)?;
    s.set_reuse_address(true)?;
    if v6 {
        s.set_only_v6(true)?;
        s.set_ip_transparent_v6(true)?;
    } else {
        s.set_ip_transparent_v4(true)?;
    }
    Ok(s)
}
const ORIG4: i32 = 20;
const ORIG6: i32 = 74;
pub(super) fn listen(v6: bool) -> Result<(TcpListener, UdpSocket)> {
    let tcp = socket(v6, Type::STREAM)?;
    let addr = if v6 { "[::1]:0" } else { "127.0.0.1:0" }.parse::<SocketAddr>()?;
    tcp.bind(&addr.into())?;
    tcp.listen(128)?;
    let udp = socket(v6, Type::DGRAM)?;
    let (level, opt) = if v6 {
        (libc::IPPROTO_IPV6, ORIG6)
    } else {
        (libc::IPPROTO_IP, ORIG4)
    };
    let on = 1i32;
    // SAFETY: setsockopt copies one integer during the call. The descriptor is owned here.
    if unsafe {
        libc::setsockopt(
            udp.as_raw_fd(),
            level,
            opt,
            (&on as *const i32).cast(),
            size_of::<i32>() as _,
        )
    } != 0
    {
        return Err(io::Error::last_os_error().into());
    }
    udp.bind(&tcp.local_addr()?)?;
    Ok((
        TcpListener::from_std(tcp.into())?,
        UdpSocket::from_std(udp.into())?,
    ))
}
fn addr(raw: &libc::sockaddr_storage) -> io::Result<SocketAddr> {
    // SAFETY: sockaddr_storage has sufficient size and alignment for both families.
    unsafe {
        match raw.ss_family as i32 {
            libc::AF_INET => {
                let a = &*std::ptr::from_ref(raw).cast::<libc::sockaddr_in>();
                Ok(SocketAddr::new(
                    Ipv4Addr::from(a.sin_addr.s_addr.to_ne_bytes()).into(),
                    u16::from_be(a.sin_port),
                ))
            }
            libc::AF_INET6 => {
                let a = &*std::ptr::from_ref(raw).cast::<libc::sockaddr_in6>();
                Ok(SocketAddr::new(
                    Ipv6Addr::from(a.sin6_addr.s6_addr).into(),
                    u16::from_be(a.sin6_port),
                ))
            }
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }
}
pub(super) fn receive(
    sock: &UdpSocket,
    buf: &mut [u8],
) -> io::Result<(SocketAddr, SocketAddr, usize)> {
    // SAFETY: kernel writes to live, aligned buffers. Validate ancillary lengths before copying.
    unsafe {
        let mut src: libc::sockaddr_storage = zeroed();
        let mut control = [0usize; 32];
        let mut iov = libc::iovec {
            iov_base: buf.as_mut_ptr().cast(),
            iov_len: buf.len(),
        };
        let mut msg: libc::msghdr = zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_name = std::ptr::from_mut(&mut src).cast();
        msg.msg_namelen = size_of::<libc::sockaddr_storage>() as _;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = size_of::<[usize; 32]>() as _;
        let n = libc::recvmsg(sock.as_raw_fd(), &mut msg, libc::MSG_DONTWAIT);
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        if msg.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut c = libc::CMSG_FIRSTHDR(&msg);
        while !c.is_null() {
            let len = match ((*c).cmsg_level, (*c).cmsg_type) {
                (libc::IPPROTO_IP, ORIG4) => size_of::<libc::sockaddr_in>(),
                (libc::IPPROTO_IPV6, ORIG6) => size_of::<libc::sockaddr_in6>(),
                _ => 0,
            };
            if len > 0 && (*c).cmsg_len as usize >= libc::CMSG_LEN(len as _) as usize {
                let mut dest: libc::sockaddr_storage = zeroed();
                std::ptr::copy_nonoverlapping(
                    libc::CMSG_DATA(c),
                    std::ptr::from_mut(&mut dest).cast(),
                    len,
                );
                return Ok((addr(&src)?, addr(&dest)?, n as usize));
            }
            c = libc::CMSG_NXTHDR(&msg, c);
        }
        Err(io::ErrorKind::InvalidData.into())
    }
}
fn proc_matches(s: &str, addr: SocketAddr, wild: bool) -> Option<bool> {
    let (hex, port) = s.split_once(':')?;
    if u16::from_str_radix(port, 16).ok()? != addr.port() {
        return Some(false);
    }
    let bytes: Vec<u8> = hex
        .as_bytes()
        .as_chunks::<8>()
        .0
        .iter()
        .map(|p| {
            u32::from_str_radix(std::str::from_utf8(p).ok()?, 16)
                .ok()
                .map(u32::to_ne_bytes)
        })
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    let ip = match bytes.len() {
        4 => IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(bytes).ok()?)),
        16 => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(bytes).ok()?)),
        _ => return None,
    };
    Some(ip.to_canonical() == addr.ip().to_canonical() || (wild && ip.is_unspecified()))
}
pub(super) fn owner(src: SocketAddr, dest: SocketAddr, udp: bool) -> Option<u32> {
    let mut uid = None;
    for suffix in ["", "6"] {
        let name = if udp { "udp" } else { "tcp" };
        let Ok(f) = std::fs::File::open(format!("/proc/net/{name}{suffix}")) else {
            continue;
        };
        for line in io::BufReader::new(f).lines().skip(1).take(32768) {
            let s = line.ok()?;
            let parts: Vec<_> = s.split_whitespace().take(8).collect();
            if parts.len() != 8 || !proc_matches(parts[1], src, udp)? {
                continue;
            }
            if !proc_matches(parts[2], dest, false)? && !(udp && parts[2].ends_with(":0000")) {
                continue;
            }
            let value = parts[7].parse().ok()?;
            if uid.is_some_and(|old| old != value) {
                return None;
            }
            uid = Some(value);
        }
    }
    uid
}
pub(super) async fn udp_loop(
    sock: UdpSocket,
    opt: Arc<Options>,
    limit: Arc<Semaphore>,
    verify_uid: bool,
) -> Result<()> {
    let mut map: HashMap<(SocketAddr, SocketAddr), mpsc::Sender<Queued>> = HashMap::new();
    let mut tasks = tokio::task::JoinSet::new();
    let mut buf = vec![0u8; 65535];
    loop {
        tokio::select! {
        Some(_)=tasks.join_next()=>map.retain(|_,s|!s.is_closed()),
        data=sock.async_io(Interest::READABLE,||receive(&sock,&mut buf))=>{
        let (src,dest,n)=match data{Ok(v)=>v,Err(e) if e.kind()==io::ErrorKind::InvalidData=>continue,Err(e)=>return Err(e.into())};
        if dest.ip().is_loopback()||dest.ip().is_multicast()||dest.port()==0{continue}
        let key=(src,dest);
        if let std::collections::hash_map::Entry::Vacant(slot)=map.entry(key){
        let Ok(permit)=limit.clone().try_acquire_owned()else{continue};
        let(tx,mut rx)=mpsc::channel::<Queued>(16);slot.insert(tx);let opt=opt.clone();
        tasks.spawn(async move{
        let _permit=permit;let mut stream=timeout(SETUP,opt.connect()).await??;
        stream.write_u8(2).await?;
        let uid=owner(src,dest,true);
        if verify_uid && uid.is_none(){return Ok(());}
        wire::send(&mut stream,&Origin{dest,uid,udp:true}).await?;
        let mut app=Packet::framed(Box::new(stream));
        let reply=socket(dest.is_ipv6(),Type::DGRAM)?;
        reply.bind(&dest.into())?;
        let reply=UdpSocket::from_std(reply.into())?;
        // Do not connect this transparent reply socket. A connected socket can
        // intercept the next request before the marked listener sees it.
        let mut data=vec![0;65535];
        loop{tokio::select!{
        d=rx.recv()=>{
            let Some(d)=d else{break};
            // Drop old associations on source-port reuse. Never reassign a reply.
            if verify_uid && owner(src,dest,true)!=uid{break}
            app.send(&d).await?;
        },
        n=app.recv(&mut data)=>{
            let len=n?;
            if verify_uid && owner(src,dest,true)!=uid{break}
            reply.send_to(&data[..len],src).await?;
        },
        _=tokio::time::sleep(IDLE)=>break,
        }}
        Ok::<_,anyhow::Error>(())
        });
        }
        if let Some(tx)=map.get(&key){Queued::offer(tx,bytes::Bytes::copy_from_slice(&buf[..n]));}
        }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn proc_order() {
        assert_eq!(
            proc_matches("0100007F:01BB", "127.0.0.1:443".parse().unwrap(), false),
            Some(true)
        );
        assert_eq!(
            proc_matches(
                "00000000000000000000000001000000:0035",
                "[::1]:53".parse().unwrap(),
                false
            ),
            Some(true)
        );
    }
}
