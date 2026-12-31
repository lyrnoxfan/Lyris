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
    // TCP and UDP do not share an ephemeral port allocator. Retry a TCP choice
    // occupied by a UDP service instead of taking over its port or failing startup.
    for _ in 0..8 {
        match listen_pair(v6) {
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => continue,
            result => return Ok(result?),
        }
    }
    Err(io::Error::from(io::ErrorKind::AddrInUse).into())
}

// One shared ingress socket carries DNS and every application's UDP
// bursts. Respect the OS cap and leave larger existing queues untouched.
pub(super) fn tune_ingress(socket: &Socket) {
    const SIZE: usize = 4 * 1024 * 1024;
    if socket.recv_buffer_size().is_ok_and(|n| n < SIZE) {
        let _ = socket.set_recv_buffer_size(SIZE);
    }
}

fn listen_pair(v6: bool) -> io::Result<(TcpListener, UdpSocket)> {
    let tcp = socket(v6, Type::STREAM)?;
    let addr = if v6 {
        SocketAddr::new(Ipv6Addr::LOCALHOST.into(), 0)
    } else {
        SocketAddr::new(Ipv4Addr::LOCALHOST.into(), 0)
    };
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
        return Err(io::Error::last_os_error());
    }
    tune_ingress(&udp);
    udp.set_reuse_address(false)?;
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
    let mut bytes = [0u8; 16];
    if !matches!(hex.len(), 8 | 32) {
        return None;
    }
    for (chunk, dst) in hex
        .as_bytes()
        .as_chunks::<8>()
        .0
        .iter()
        .zip(bytes.as_chunks_mut::<4>().0.iter_mut())
    {
        *dst = u32::from_str_radix(std::str::from_utf8(chunk).ok()?, 16)
            .ok()?
            .to_ne_bytes();
    }
    let ip = if hex.len() == 8 {
        if addr.is_ipv6() {
            return Some(false);
        }
        IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(&bytes[..4]).ok()?))
    } else {
        IpAddr::V6(Ipv6Addr::from(bytes))
    };
    Some(ip.to_canonical() == addr.ip().to_canonical() || (wild && ip.is_unspecified()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Owner {
    pub(super) uid: u32,
    // Two sockets can belong to the same app and reuse the source port.
    inode: u64,
}

fn scan(
    mut input: impl BufRead,
    src: SocketAddr,
    dest: SocketAddr,
    udp: bool,
    found: &mut Option<Owner>,
) -> Option<()> {
    let mut line = String::new();
    input.read_line(&mut line).ok()?;
    for _ in 0..32768 {
        line.clear();
        if input.read_line(&mut line).ok()? == 0 {
            return Some(());
        }
        let mut parts = line.split_ascii_whitespace();
        if !proc_matches(parts.nth(1)?, src, udp)? {
            continue;
        }
        let peer = parts.next()?;
        if !(proc_matches(peer, dest, false)? || (udp && peer.ends_with(":0000"))) {
            continue;
        }
        let uid = parts.nth(4)?.parse().ok()?;
        let inode = parts.nth(1)?.parse().ok()?;
        if inode == 0 {
            continue;
        } // e.g. a TIME_WAIT record
        let value = Owner { uid, inode };
        if found.is_some_and(|old| old != value) {
            return None;
        }
        *found = Some(value);
    }
    // Never return a partial result when the scan limit is exceeded.
    None
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn diag_query(
    family: u8,
    proto: u8,
    src: [u8; 16],
    sport: u16,
    dst: [u8; 16],
    dport: u16,
) -> Option<Owner> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    const NETLINK_SOCK_DIAG: libc::c_int = 4;
    const SOCK_DIAG_BY_FAMILY: u16 = 20;
    const NLM_F_REQUEST: u16 = 0x01;
    const NLMSG_ERROR: u16 = 2;

    // SAFETY: standard Linux NETLINK_SOCK_DIAG request/response using fixed-size stack buffers.
    let fd = unsafe {
        let raw = libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_DGRAM | libc::SOCK_CLOEXEC,
            NETLINK_SOCK_DIAG,
        );
        if raw < 0 {
            return None;
        }
        OwnedFd::from_raw_fd(raw)
    };
    let tv = libc::timeval {
        tv_sec: 1,
        tv_usec: 0,
    };
    // SAFETY: tv is a live libc::timeval owned on the stack.
    unsafe {
        let _ = libc::setsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            std::ptr::from_ref(&tv).cast(),
            size_of::<libc::timeval>() as libc::socklen_t,
        );
    }

    let mut req = [0u8; 16 + 56];
    let req_len = req.len() as u32;
    req[0..4].copy_from_slice(&req_len.to_ne_bytes());
    req[4..6].copy_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
    req[6..8].copy_from_slice(&NLM_F_REQUEST.to_ne_bytes());
    req[8..12].copy_from_slice(&1u32.to_ne_bytes());
    let body = &mut req[16..];
    body[0] = family;
    body[1] = proto;
    body[4..8].copy_from_slice(&u32::MAX.to_ne_bytes());
    body[8..10].copy_from_slice(&sport.to_be_bytes());
    body[10..12].copy_from_slice(&dport.to_be_bytes());
    body[12..28].copy_from_slice(&src);
    body[28..44].copy_from_slice(&dst);
    body[48..56].copy_from_slice(&[0xffu8; 8]); // INET_DIAG_NOCOOKIE

    let mut kernel: libc::sockaddr_nl = unsafe { zeroed() };
    kernel.nl_family = libc::AF_NETLINK as _;
    // SAFETY: buffers and kernel sockaddr are valid for the duration of sendto/recvfrom.
    let sent = unsafe {
        libc::sendto(
            fd.as_raw_fd(),
            req.as_ptr().cast(),
            req.len(),
            0,
            std::ptr::from_ref(&kernel).cast(),
            size_of::<libc::sockaddr_nl>() as libc::socklen_t,
        )
    };
    if sent != req.len() as isize {
        return None;
    }

    let mut resp = [0u8; 512];
    let mut peer: libc::sockaddr_nl = unsafe { zeroed() };
    let mut peer_len = size_of::<libc::sockaddr_nl>() as libc::socklen_t;
    let n = unsafe {
        libc::recvfrom(
            fd.as_raw_fd(),
            resp.as_mut_ptr().cast(),
            resp.len(),
            0,
            std::ptr::from_mut(&mut peer).cast(),
            &mut peer_len,
        )
    };
    if n < (16 + 72) as isize || peer.nl_pid != 0 {
        return None;
    }
    let msg_len = u32::from_ne_bytes(resp[0..4].try_into().ok()?) as usize;
    let msg_type = u16::from_ne_bytes(resp[4..6].try_into().ok()?);
    if msg_type == NLMSG_ERROR
        || msg_type != SOCK_DIAG_BY_FAMILY
        || msg_len < 16 + 72
        || msg_len > n as usize
    {
        return None;
    }
    let payload = &resp[16..16 + 72];
    let uid = u32::from_ne_bytes(payload[64..68].try_into().ok()?);
    let inode = u64::from(u32::from_ne_bytes(payload[68..72].try_into().ok()?));
    if inode == 0 {
        return None;
    }
    Some(Owner { uid, inode })
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn diag_owner(src: SocketAddr, dest: SocketAddr, udp: bool) -> Option<Owner> {
    let proto = if udp {
        libc::IPPROTO_UDP as u8
    } else {
        libc::IPPROTO_TCP as u8
    };
    match (src.ip().to_canonical(), dest.ip().to_canonical()) {
        (IpAddr::V4(s), IpAddr::V4(d)) => {
            let mut sb = [0u8; 16];
            let mut db = [0u8; 16];
            sb[..4].copy_from_slice(&s.octets());
            db[..4].copy_from_slice(&d.octets());
            diag_query(libc::AF_INET as u8, proto, sb, src.port(), db, dest.port()).or_else(|| {
                let s6 = s.to_ipv6_mapped().octets();
                let d6 = d.to_ipv6_mapped().octets();
                diag_query(libc::AF_INET6 as u8, proto, s6, src.port(), d6, dest.port())
            })
        }
        (IpAddr::V6(s), IpAddr::V6(d)) => diag_query(
            libc::AF_INET6 as u8,
            proto,
            s.octets(),
            src.port(),
            d.octets(),
            dest.port(),
        ),
        _ => None,
    }
}

// /proc scans and SOCK_DIAG reads can block for seconds on busy devices.
// Keep them off the runtime workers, without weakening UID enforcement.
pub(super) async fn lookup_owner(
    src: SocketAddr,
    dest: SocketAddr,
    udp: bool,
) -> Result<Option<Owner>> {
    static LOOKUPS: Semaphore = Semaphore::const_new(8);
    let permit = LOOKUPS.acquire().await?;
    Ok(tokio::task::spawn_blocking(move || {
        let _permit = permit;
        owner(src, dest, udp)
    })
    .await?)
}

pub(super) fn owner(src: SocketAddr, dest: SocketAddr, udp: bool) -> Option<Owner> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if let Some(found) = diag_owner(src, dest, udp) {
        return Some(found);
    }
    let mut found = None;
    for suffix in ["", "6"] {
        if src.is_ipv6() && suffix.is_empty() {
            continue;
        }
        let name = if udp { "udp" } else { "tcp" };
        let file = match std::fs::File::open(format!("/proc/net/{name}{suffix}")) {
            Ok(f) => f,
            Err(e)
                if suffix == "6"
                    && matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
                    ) =>
            {
                continue;
            }
            Err(_) => return None,
        };
        scan(io::BufReader::new(file), src, dest, udp, &mut found)?;
    }
    found
}

pub(super) fn tcp_destination(sock: &tokio::net::TcpStream) -> io::Result<SocketAddr> {
    let local = sock.local_addr()?;
    if local.is_ipv4() && local.ip().is_loopback() {
        return socket2::SockRef::from(sock)
            .original_dst_v4()?
            .as_socket()
            .ok_or(io::ErrorKind::InvalidData.into());
    }
    Ok(local)
}

// The DNS core retires idle channels after one second. Never enqueue a
// fresh query on a potentially retired channel. Each bounded request owns
// its reply socket until the answer has been sent or the deadline expires.
async fn dns_request(
    opt: Arc<Options>,
    src: SocketAddr,
    dest: SocketAddr,
    expected: Option<Owner>,
    verify_uid: bool,
    query: Vec<u8>,
) -> Result<()> {
    let mut stream = opt.connect().await?;
    stream.write_u8(2).await?;
    wire::send(
        &mut stream,
        &Origin {
            dest,
            uid: expected.map(|o| o.uid),
            udp: true,
        },
    )
    .await?;
    wire::write(&mut stream, &query).await?;
    let data = wire::read(&mut stream, 65507).await?;
    if data.len() < 12
        || data[..2] != query[..2]
        || (verify_uid && lookup_owner(src, dest, true).await? != expected)
    {
        return Ok(());
    }
    let reply = socket(dest.is_ipv6(), Type::DGRAM)?;
    reply.bind(&dest.into())?;
    UdpSocket::from_std(reply.into())?
        .send_to(&data, src)
        .await?;
    // A one-byte guard acknowledgement cannot be confused with a DNS query.
    wire::write(&mut stream, &[1]).await
}

struct Binding {
    owner: Option<Owner>,
    tx: mpsc::Sender<Queued>,
    worker: tokio::task::AbortHandle,
}

async fn udp_association(
    opt: Arc<Options>,
    src: SocketAddr,
    dest: SocketAddr,
    mut rx: mpsc::Receiver<Queued>,
    expected: Option<Owner>,
    verify_uid: bool,
) -> Result<()> {
    let mut stream = timeout(SETUP, opt.connect()).await??;
    let uid = expected.map(|o| o.uid);
    stream.write_u8(2).await?;
    wire::send(
        &mut stream,
        &Origin {
            dest,
            uid,
            udp: true,
        },
    )
    .await?;
    let mut app = Packet::framed(Box::new(stream));
    let reply = socket(dest.is_ipv6(), Type::DGRAM)?;
    reply.bind(&dest.into())?;
    let reply = UdpSocket::from_std(reply.into())?;
    // Connecting this transparent reply socket would cause the kernel to
    // intercept subsequent requests before they reach the marked listener.
    let mut data = vec![0; 65535];
    loop {
        tokio::select! {
            msg = rx.recv() => {
                let Some(msg) = msg else {break};
                app.send(&msg).await?;
            },
            n = app.recv(&mut data) => {
                let len = n?;
                if verify_uid && lookup_owner(src, dest, true).await? != expected {break}
                reply.send_to(&data[..len], src).await?;
            },
            _ = tokio::time::sleep(IDLE) => break,
        }
    }
    Ok(())
}

pub(super) async fn udp_loop(
    sock: UdpSocket,
    opt: Arc<Options>,
    limit: Arc<Semaphore>,
    verify_uid: bool,
) -> Result<()> {
    let mut map: HashMap<(SocketAddr, SocketAddr), Binding> = HashMap::new();
    let mut tasks = tokio::task::JoinSet::new();
    let mut buf = vec![0u8; 65535];
    loop {
        let data = tokio::select! {
            Some(_) = tasks.join_next() => {
                map.retain(|_,b|!b.tx.is_closed());
                continue;
            },
            result = sock.async_io(Interest::READABLE,||receive(&sock,&mut buf)) => result,
        };
        let (src, dest, n) = match data {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::InvalidData => continue,
            Err(e) => return Err(e.into()),
        };
        if dest.ip().is_loopback() || dest.ip().is_multicast() || dest.port() == 0 || n > 65507 {
            continue;
        }
        let key = (src, dest);
        let current = if verify_uid {
            lookup_owner(src, dest, true).await?
        } else {
            None
        };
        if dest.port() == 53 {
            if !(12..=4096).contains(&n)
                || (verify_uid && current.is_none())
                || !opt.accepts(current.map(|o| o.uid), 53)
            {
                continue;
            }
            let Ok(permit) = crate::client::flow_slot(&limit, &super::GUARD_DNS, 53) else {
                continue;
            };
            let query = buf[..n].to_vec();
            let opt = opt.clone();
            tasks.spawn(async move {
                let _permit = permit;
                timeout(
                    SETUP * 2,
                    dns_request(opt, src, dest, current, verify_uid, query),
                )
                .await?
            });
            continue;
        }
        // Revalidate before dispatch. On socket reuse the first request belongs
        // to the new socket, never to an old worker that will silently drop it.
        if map
            .get(&key)
            .is_some_and(|b| b.tx.is_closed() || (verify_uid && b.owner != current))
            && let Some(old) = map.remove(&key)
        {
            old.worker.abort();
        }
        if let std::collections::hash_map::Entry::Vacant(slot) = map.entry(key) {
            let Ok(permit) = crate::client::flow_slot(&limit, &super::GUARD_DNS, dest.port())
            else {
                continue;
            };
            if verify_uid
                && (current.is_none() || !opt.accepts(current.map(|o| o.uid), dest.port()))
            {
                continue;
            }
            // In device-wide mode /proc fallback for a new association can
            // take seconds. Let other flows and DNS drain the shared socket
            // while this worker verifies its first packet. UID policies still
            // revalidate every packet and reply before dispatch.
            let (tx, rx) = mpsc::channel::<Queued>(128);
            let opt = opt.clone();
            let worker = tasks.spawn(async move {
                let _permit = permit;
                let expected = if verify_uid {
                    current
                } else {
                    let owner = lookup_owner(src, dest, true).await?;
                    if !opt.accepts(owner.map(|o| o.uid), dest.port()) {
                        return Ok(());
                    }
                    owner
                };
                udp_association(opt, src, dest, rx, expected, verify_uid).await
            });
            slot.insert(Binding {
                tx,
                owner: current,
                worker,
            });
        }
        if let Some(b) = map.get(&key) {
            Queued::offer(&b.tx, bytes::Bytes::copy_from_slice(&buf[..n]));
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
        assert_eq!(
            proc_matches("00000000:0035", "[::1]:53".parse().unwrap(), true),
            Some(false)
        );
        assert_eq!(
            proc_matches(
                "0000000000000000FFFF00000100007F:0035",
                "127.0.0.1:53".parse().unwrap(),
                true
            ),
            Some(true)
        );
    }
    #[test]
    fn reject_ambiguous_and_stale_socket_owners() {
        let src = "127.0.0.1:443".parse().unwrap();
        let dst = "192.0.2.42:53".parse().unwrap();
        let row = |uid: u32, inode: u64| {
            format!("header\n3: 0100007F:01BB 00000000:0000 07 0:0 00:0 0 {uid} 0 {inode} 2\n")
        };
        let mut found = None;
        scan(row(10123, 0).as_bytes(), src, dst, true, &mut found).unwrap();
        assert!(found.is_none());
        scan(row(10123, 4).as_bytes(), src, dst, true, &mut found).unwrap();
        assert_eq!(
            found,
            Some(Owner {
                uid: 10123,
                inode: 4
            })
        );
        assert!(scan(row(10124, 5).as_bytes(), src, dst, true, &mut found).is_none());
        assert!(scan(row(10123, 5).as_bytes(), src, dst, true, &mut found).is_none());
    }

    #[tokio::test]
    async fn loopback_owner_lookup() {
        let me = unsafe { libc::geteuid() };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client = tokio::net::TcpStream::connect(addr).await.unwrap();
        let (server, peer) = listener.accept().await.unwrap();
        assert_eq!(peer, client.local_addr().unwrap());
        let tcp_owner = owner(peer, server.local_addr().unwrap(), false).unwrap();
        assert_eq!(tcp_owner.uid, me);
        assert!(tcp_owner.inode > 0);

        let udp_srv = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let udp_cli = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        udp_cli
            .connect(udp_srv.local_addr().unwrap())
            .await
            .unwrap();
        let udp_owner = owner(
            udp_cli.local_addr().unwrap(),
            udp_srv.local_addr().unwrap(),
            true,
        )
        .unwrap();
        assert_eq!(udp_owner.uid, me);
        assert!(udp_owner.inode > 0);
    }
}
