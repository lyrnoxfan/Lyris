//! User-mode TUN adapter. Android owns consent, FD creation and UID exclusion.
//! The same App routes both TCP and UDP. There is no bypass listener.
use crate::{
    client::{App, Local, State},
    server,
    tunnel::{IDLE, Queued, SETUP},
    wire::Target,
};
use anyhow::{Context, Result, bail, ensure};
use futures::{Sink, SinkExt, StreamExt};
use netstack_smoltcp::{StackBuilder, udp::UdpMsg};
use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, recvmsg};
use std::{
    collections::HashMap,
    io::{self, IoSliceMut},
    mem::MaybeUninit,
    net::SocketAddr,
    os::fd::OwnedFd,
    path::Path,
    sync::{Arc, atomic::Ordering::Relaxed},
};
use tokio::{
    io::{AsyncWriteExt, Interest, unix::AsyncFd},
    net::UnixStream,
    sync::mpsc,
    task::JoinSet,
    time::timeout,
};

// The TUN terminates TCP locally. Larger internal segments amortize TUN
// syscalls. The outbound TCP and QUIC stacks still enforce path MTU.
pub(crate) const MTU: usize = 16384;
const BURST: usize = 64;
type Pair = (SocketAddr, SocketAddr);

async fn udp_writer(
    mut rx: mpsc::Receiver<UdpMsg>,
    mut out: impl Sink<UdpMsg, Error = io::Error> + Unpin,
) -> Result<(usize, usize)> {
    let mut sent = 0;
    let mut flushes = 0;
    loop {
        let Some(first) = rx.recv().await else {
            return Ok((sent, flushes));
        };
        let before = sent;
        out.feed(first).await?;
        sent += 1;
        // A single receive wakes this task; drain a bounded already-queued
        // burst and flush once. Sparse datagrams still take the immediate path.
        for _ in 1..BURST {
            match rx.try_recv() {
                Ok(next) => {
                    out.feed(next).await?;
                    sent += 1;
                }
                Err(_) => break,
            }
        }
        out.flush().await?;
        flushes += 1;
        if sent - before == BURST {
            tokio::task::yield_now().await;
        }
    }
}

pub(crate) fn receive(socket: &UnixStream) -> io::Result<OwnedFd> {
    let mut tag = [0u8; 1];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let msg = recvmsg(
        socket,
        &mut [IoSliceMut::new(&mut tag)],
        &mut control,
        RecvFlags::CMSG_CLOEXEC,
    )?;
    let mut fds = Vec::new();
    for cmsg in control.drain() {
        if let RecvAncillaryMessage::ScmRights(received) = cmsg {
            fds.extend(received)
        }
    }
    if msg.bytes != 1 || tag[0] != 1 || msg.flags.contains(ReturnFlags::CTRUNC) || fds.len() != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected one TUN descriptor",
        ));
    }
    Ok(fds.pop().expect("single FD"))
}

pub async fn serve(state: State) -> Result<()> {
    let path = Path::new(&state.borrow().cfg.control).with_file_name("tun.sock");
    let listener = Local::bind(path.to_str().context("TUN path")?).await?;
    let (mut socket, fd) = timeout(SETUP * 2, async {
        let (s, _) = listener.0.accept().await?;
        ensure!(
            s.peer_cred()?.uid() == rustix::process::geteuid().as_raw(),
            "foreign VPN controller"
        );
        let tun = s.async_io(Interest::READABLE, || receive(&s)).await?;
        Ok::<_, anyhow::Error>((s, tun))
    })
    .await??;
    drop(listener);
    let mut workers = start(state, fd)?;
    socket.write_u8(1).await?;
    drop(socket);
    workers.join_next().await.context("missing VPN worker")??
}

// VpnService owns the packet stack and the lifetime of the returned workers.
pub(crate) fn start(state: State, tun: OwnedFd) -> Result<JoinSet<Result<()>>> {
    let flags = rustix::fs::fcntl_getfl(&tun)?;
    ensure!(flags.contains(rustix::fs::OFlags::NONBLOCK), "blocking TUN");
    // SAFETY: the exclusively owned, nonblocking TUN FD lives until AsyncFd drops.
    let fd = Arc::new(unsafe { AsyncFd::register(tun) }?);
    let inbound = "vpn";
    let (stack, runner, udp, tcp) = StackBuilder::default()
        .enable_tcp(true)
        .enable_udp(true)
        .mtu(MTU)
        // Local TUN RTT is ~0, so window/RTT is never the limit here. Measured
        // with the socketpair benchmark: 512 KiB + 256 KiB relay rings beat
        // 4 MiB windows (4753 vs 4620 Mbps at 2 workers) at a third of the
        // per-connection memory (1.5 MiB instead of 10 MiB).
        .tcp_recv_buffer_size(512 * 1024)
        .tcp_send_buffer_size(512 * 1024)
        // Bound TUN TCP buffers independently of application flow permits,
        // which are acquired after socket creation and released before close.
        .tcp_socket_limit(128)
        .stack_buffer_size(2048)
        // Share one read burst as overflow across both ingress queues. Keep
        // the total ingress budget at 2048 frames, including staged frames.
        .ingress_batch_size(BURST)
        .tcp_buffer_size(1024 - BURST / 2)
        .udp_buffer_size(1024 - BURST / 2)
        .build()?;
    let (mut stack_in, mut stack_out) = stack.split();
    let mut tcp = tcp.context("missing TCP stack")?;
    let (mut udp_in, udp_out) = udp.context("missing UDP stack")?.split();
    let (tx, rx) = mpsc::channel::<UdpMsg>(2048);
    // Run smoltcp, TUN reader, TUN writer, UDP writer, and flow dispatch in
    // parallel tasks so bulk upload/download packets never serialize each other.
    let mut workers: JoinSet<Result<()>> = JoinSet::new();
    let runner = runner.context("TCP runner")?;
    workers.spawn(async move {
        runner.await.context("VPN stack")?;
        bail!("VPN stack stopped")
    });
    let fd_in = fd.clone();
    let stats = state.borrow().stats.clone();
    workers.spawn(async move {
        let mut buf = vec![0u8; MTU + 1];
        loop {
            let mut guard = fd_in.readable().await?;
            let mut fed = 0usize;
            let mut rejected = 0usize;
            // Bound work even for a burst of discarded packets.
            for _ in 0..BURST {
                match guard.try_io(|s| rustix::io::read(s, &mut buf[..]).map_err(Into::into)) {
                    Ok(Ok(0)) => bail!("TUN closed"),
                    Ok(Ok(n)) => {
                        if n <= MTU && valid_packet(&buf[..n]) {
                            stack_in.feed(buf[..n].to_vec()).await?;
                            fed += 1;
                        } else {
                            rejected += 1;
                        }
                    }
                    Ok(Err(e)) => return Err(e.into()),
                    Err(_would_block) => break,
                }
            }
            if rejected > 0 {
                stats.tun_rejected.fetch_add(rejected as u64, Relaxed);
            }
            if fed > 0 {
                stack_in.flush().await?;
                stats.tun_in_packets.fetch_add(fed as u64, Relaxed);
            }
            if fed + rejected == BURST {
                tokio::task::yield_now().await;
            }
        }
    });
    let fd_out = fd.clone();
    let stats = state.borrow().stats.clone();
    workers.spawn(async move {
        while let Some(packet) = stack_out.next().await {
            let mut packet = packet?;
            let mut written = 0;
            for index in 0..BURST {
                loop {
                    match rustix::io::write(fd_out.get_ref(), &packet) {
                        Ok(n) => {
                            ensure!(n == packet.len(), "short TUN write");
                            break;
                        }
                        Err(rustix::io::Errno::AGAIN) => {
                            let mut ready = fd_out.writable().await?;
                            match ready
                                .try_io(|s| rustix::io::write(s, &packet).map_err(Into::into))
                            {
                                Ok(Ok(n)) => {
                                    ensure!(n == packet.len(), "short TUN write");
                                    break;
                                }
                                Ok(Err(e)) => return Err(e.into()),
                                Err(_would_block) => continue,
                            }
                        }
                        Err(e) => return Err(io::Error::from(e).into()),
                    }
                }
                written += 1;
                if index + 1 == BURST {
                    break;
                }
                use futures::FutureExt;
                let Some(Some(next)) = stack_out.next().now_or_never() else {
                    break;
                };
                packet = next?;
            }
            stats.tun_out_packets.fetch_add(written, Relaxed);
            if written == BURST as u64 {
                tokio::task::yield_now().await;
            }
        }
        bail!("TUN output stopped")
    });
    workers.spawn(async move {
        udp_writer(rx, udp_out).await?;
        bail!("VPN UDP writer closed")
    });
    workers.spawn(async move {
        let mut tasks = JoinSet::new();
        let mut sessions = HashMap::<Pair, mpsc::Sender<Queued>>::new();
        loop {
            tokio::select! {
                Some(done)=tasks.join_next()=>{
                    if let Some(pair) = done?
                        && sessions.get(&pair).is_some_and(mpsc::Sender::is_closed)
                    {
                        sessions.remove(&pair);
                    }
                }
                next=tcp.next()=>{
                    let (stream,_,dest)=next.context("VPN TCP stopped")?;
                    let app=state.borrow().clone();
                    let Ok(slot)=app.admit(dest.port()) else{continue};
                    tasks.spawn(async move{
                        let _slot=slot;
                        let forward=async{
                            if dest.port()==53{return app.dns_tcp(Box::new(stream)).await}
                            let t=Target::new(dest.ip().to_string(),dest.port())?;
                            let (up,live)=timeout(SETUP*2,app.tcp(t,inbound,None)).await??;
                            server::transfer(Box::new(stream),up,&live).await
                        };
                        if forward.await.is_err(){tracing::debug!("VPN TCP ended");}
                        None
                    });
                }
                next=udp_in.next()=>{
                    let (data,source,dest)=next.context("VPN UDP stopped")?;
                    let app=state.borrow().clone();
                    let pair=(source,dest);
                    if dest.port()==53{
                        let Ok(slot)=app.admit(dest.port()) else {continue};
                        let tx=tx.clone();
                        tasks.spawn(async move{
                            let _slot=slot;
                            if let Ok(Ok(body))=timeout(SETUP*2,app.dns.query_udp(&data)).await
                                && body.len()<=payload_limit(dest) {
                                let _ = tx.send((body,dest,source)).await;
                            }
                            None
                        });
                        continue
                    }
                    // One map lookup on the hot path. An expired receiver
                    // may still be in the map until its join result is polled.
                    use std::collections::hash_map::Entry;
                    match sessions.entry(pair) {
                        Entry::Occupied(entry) if !entry.get().is_closed() => {
                            if !Queued::offer_dns(entry.get(),data.into(),dest.port()==53) {
                                app.stats.queue_drops.fetch_add(1,Relaxed);
                            }
                        }
                        entry => {
                            let Ok(slot)=app.admit(dest.port()) else {continue};
                            // Reserve and enqueue the first datagram before opening an upstream.
                            let Some(first)=Queued::packet(data.into(), dest.port()==53) else {
                                app.stats.queue_drops.fetch_add(1,Relaxed);
                                continue
                            };
                            let (sender,receiver)=mpsc::channel(128);
                            sender.try_send(first).expect("new UDP session has an empty queue");
                            entry.insert_entry(sender);
                            let (tx,state)=(tx.clone(),state.clone());
                            tasks.spawn(async move{
                                let _slot=slot;
                                if forward_udp(app,state,pair,receiver,tx,inbound).await.is_err(){tracing::debug!("VPN UDP ended");}
                                Some(pair)
                            });
                        }
                    }
                }
            }
        }
    });
    Ok(workers)
}

// Reject truncated headers, fragmentation and unsupported extensions before
// dispatch. This prevents malformed UDP lengths from closing the whole adapter.
fn valid_packet(b: &[u8]) -> bool {
    let (offset, proto) = match b.first().map(|v| v >> 4) {
        Some(4)
            if b.len() >= 20
                && b[0] & 15 >= 5
                && u16::from_be_bytes([b[2], b[3]]) as usize == b.len()
                && u16::from_be_bytes([b[6], b[7]]) & 0x3fff == 0 =>
        {
            ((b[0] & 15) as usize * 4, b[9])
        }
        Some(6) if b.len() >= 40 && u16::from_be_bytes([b[4], b[5]]) as usize + 40 == b.len() => {
            (40, b[6])
        }
        _ => return false,
    };
    let Some(payload) = b.get(offset..) else {
        return false;
    };
    match proto {
        6 if payload.len() >= 20 => {
            (5..=payload.len() / 4).contains(&((payload[12] >> 4) as usize))
        }
        17 if payload.len() >= 8 => {
            u16::from_be_bytes([payload[4], payload[5]]) as usize == payload.len()
        }
        _ => false,
    }
}
fn payload_limit(dest: SocketAddr) -> usize {
    MTU - if dest.is_ipv4() { 28 } else { 48 }
}
async fn forward_udp(
    app: Arc<App>,
    state: State,
    (source, dest): Pair,
    mut rx: mpsc::Receiver<Queued>,
    tx: mpsc::Sender<UdpMsg>,
    inbound: &'static str,
) -> Result<()> {
    let target = Target::new(dest.ip().to_string(), dest.port())?;
    let mut flow = crate::client::UdpFlow::open(&app, target, inbound, None).await?;
    let mut buf = Vec::new();
    let mut last_active = std::time::Instant::now();
    let mut sweep = tokio::time::interval(std::time::Duration::from_secs(10));
    sweep.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            Some(bytes)=rx.recv()=>{
                last_active=std::time::Instant::now();
                flow.send(&state,&bytes).await?;
            }
            body=flow.packet.recv_owned(&mut buf,MTU)=>{
                let body=body?;
                let n=body.len();
                if n>payload_limit(dest){app.stats.queue_drops.fetch_add(1,Relaxed);continue}
                tx.send((body,dest,source)).await?;
                last_active=std::time::Instant::now();
                flow.live.received(n);
            }
            _=sweep.tick()=>if last_active.elapsed()>=IDLE{return Ok(())}
        }
    }
}

#[cfg(test)]
mod tun_throughput_bench {
    use super::*;
    use std::{os::fd::FromRawFd, pin::Pin};
    use tokio::io::AsyncWriteExt;

    fn checksum(mut data: &[u8]) -> u16 {
        let mut sum = 0u32;
        while data.len() >= 2 {
            sum += u16::from_be_bytes([data[0], data[1]]) as u32;
            data = &data[2..];
        }
        if let Some(&b) = data.first() {
            sum += (b as u32) << 8;
        }
        while sum >> 16 != 0 {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        !(sum as u16)
    }

    #[allow(clippy::too_many_arguments)]
    fn segment(
        src_ip: [u8; 4],
        dst_ip: [u8; 4],
        sport: u16,
        dport: u16,
        seq: u32,
        ack: u32,
        flags: u8,
        win: u16,
        syn: bool,
        payload: &[u8],
    ) -> Vec<u8> {
        let mut tcp = vec![0u8; if syn { 32 } else { 20 }];
        tcp[0..2].copy_from_slice(&sport.to_be_bytes());
        tcp[2..4].copy_from_slice(&dport.to_be_bytes());
        tcp[4..8].copy_from_slice(&seq.to_be_bytes());
        tcp[8..12].copy_from_slice(&ack.to_be_bytes());
        tcp[12] = (tcp.len() as u8 / 4) << 4;
        tcp[13] = flags;
        tcp[14..16].copy_from_slice(&win.to_be_bytes());
        if syn {
            // MSS = MTU(16384) - IPv4(20) - TCP(20); NOP, WS=8, NOP, EOL, pad.
            tcp[20..32].copy_from_slice(&[2, 4, 0x3f, 0xd8, 1, 3, 3, 8, 1, 0, 0, 0]);
        }
        tcp.extend_from_slice(payload);
        let mut pseudo = Vec::with_capacity(12 + tcp.len());
        pseudo.extend_from_slice(&src_ip);
        pseudo.extend_from_slice(&dst_ip);
        pseudo.extend_from_slice(&[0, 6]);
        pseudo.extend_from_slice(&(tcp.len() as u16).to_be_bytes());
        pseudo.extend_from_slice(&tcp);
        let tcp_sum = checksum(&pseudo);
        tcp[16..18].copy_from_slice(&tcp_sum.to_be_bytes());

        let mut out = vec![0u8; 20 + tcp.len()];
        out[0] = 0x45;
        let total = out.len() as u16;
        out[2..4].copy_from_slice(&total.to_be_bytes());
        out[6] = 0x40; // DF
        out[8] = 64;
        out[9] = 6;
        out[12..16].copy_from_slice(&src_ip);
        out[16..20].copy_from_slice(&dst_ip);
        let ip_sum = checksum(&out[..20]);
        out[10..12].copy_from_slice(&ip_sum.to_be_bytes());
        out[20..].copy_from_slice(&tcp);
        out
    }

    fn syn(port: u16) -> Vec<u8> {
        segment(
            [10, 77, 0, 2],
            [192, 0, 2, 1],
            port,
            443,
            1000,
            0,
            0x02,
            65535,
            true,
            &[],
        )
    }

    fn datagram(index: u8) -> Vec<u8> {
        let mut packet = vec![
            0x45, 0, 0, 29, 0, 0, 0x40, 0, 64, 17, 0, 0, 10, 77, 0, 2, 192, 0, 2, 1, 0x9c, 0x40, 1,
            0xbb, 0, 9, 0, 0, index,
        ];
        let sum = checksum(&packet[..20]);
        packet[10..12].copy_from_slice(&sum.to_be_bytes());
        packet
    }

    #[tokio::test]
    async fn tun_ingress_stages_both_protocols_with_one_shared_bound() -> Result<()> {
        use futures::{FutureExt, poll};
        let (mut stack, runner, udp, listener) = StackBuilder::default()
            .enable_udp(true)
            .enable_tcp(true)
            .udp_buffer_size(1)
            .tcp_buffer_size(1)
            .ingress_batch_size(2)
            .build()?;
        let mut listener = listener.unwrap();
        let (mut rx, _out) = udp.unwrap().split();
        // Hold the runner idle. A full TCP queue must not prevent UDP delivery.
        stack.feed(syn(40000)).await?;
        stack.feed(syn(40001)).await?;
        stack
            .feed(datagram(0))
            .now_or_never()
            .context("TCP stalled UDP")??;
        stack
            .feed(datagram(1))
            .now_or_never()
            .context("second staging slot lost")??;
        assert!(poll!(stack.feed(datagram(2))).is_pending());
        assert_eq!(rx.next().now_or_never().flatten().unwrap().0, [0]);
        stack
            .feed(datagram(2))
            .now_or_never()
            .context("UDP capacity was not reused")??;
        assert_eq!(rx.next().now_or_never().flatten().unwrap().0, [1]);
        // Keep UDP congested while the runner drains TCP and admits both SYNs.
        stack
            .feed(datagram(3))
            .now_or_never()
            .context("UDP queue failed to drain")??;
        let mut tasks = JoinSet::new();
        tasks.spawn(runner.unwrap());
        timeout(std::time::Duration::from_secs(2), async {
            assert_eq!(listener.next().await.unwrap().1.port(), 40000);
            assert!(poll!(stack.flush()).is_pending());
            assert_eq!(listener.next().await.unwrap().1.port(), 40001);
            assert_eq!(rx.next().await.unwrap().0, [2]);
            stack.flush().await?;
            assert_eq!(rx.next().await.unwrap().0, [3]);
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        Ok(())
    }

    #[tokio::test]
    async fn tun_egress_reserves_tcp_capacity_and_drains_after_close() -> Result<()> {
        use futures::{FutureExt, poll};
        let (mut stack, runner, udp, listener) = StackBuilder::default()
            .enable_udp(true)
            .enable_tcp(true)
            .stack_buffer_size(4)
            .build()?;
        let mut runner = runner.unwrap();
        let mut listener = listener.unwrap();
        let (_rx, mut out) = udp.unwrap().split();
        let msg = |n| {
            (
                vec![n],
                "10.77.0.2:40000".parse().unwrap(),
                "192.0.2.1:443".parse().unwrap(),
            )
        };
        out.send(msg(0)).await?;
        out.send(msg(1)).await?;
        let mut queued = std::pin::pin!(out.send(msg(2)));
        assert!(poll!(&mut queued).is_pending());
        for port in [40000, 40001, 40002] {
            stack.send(syn(port)).await?;
        }
        // Drive both arms of the runner without freeing any egress slots.
        for _ in 0..3 {
            assert!(poll!(&mut runner).is_pending());
        }
        let _streams: Vec<_> = (0..3)
            .map(|_| listener.next().now_or_never().flatten().unwrap())
            .collect();
        for i in 0..2 {
            let tcp = stack
                .next()
                .now_or_never()
                .flatten()
                .context("TCP starved")??;
            assert_eq!(tcp[9], 6);
            assert_eq!(u16::from_be_bytes([tcp[22], tcp[23]]), 40000 + i as u16);
            let udp = stack
                .next()
                .now_or_never()
                .flatten()
                .context("UDP starved")??;
            assert_eq!((udp[9], udp[28]), (17, i));
            if i == 0 {
                queued.as_mut().await?;
            }
        }
        for _ in 0..3 {
            assert!(poll!(&mut runner).is_pending());
        }
        let tcp = stack
            .next()
            .now_or_never()
            .flatten()
            .context("TCP did not resume")??;
        assert_eq!(u16::from_be_bytes([tcp[22], tcp[23]]), 40002);
        drop(runner);
        stack.close().await?;
        assert_eq!(stack.next().await.unwrap()?[28], 2);
        assert!(stack.next().await.is_none());
        Ok(())
    }

    #[tokio::test]
    async fn tun_socketpair_counts_packets_and_exhausted_flows() -> Result<()> {
        let stats = crate::stats::Stats::new();
        let app = App::new(serde_json::from_str(r#"{"mode":"direct"}"#)?, stats.clone())?;
        // No real sockets are opened by the forwarding paths.
        app.limit.close();
        let (_tx, state) = tokio::sync::watch::channel(app);
        let (tun, peer) = std::os::unix::net::UnixDatagram::pair()?;
        tun.set_nonblocking(true)?;
        peer.set_nonblocking(true)?;
        let peer = tokio::net::UnixDatagram::from_std(peer)?;
        let _workers = start(state, tun.into())?;
        timeout(std::time::Duration::from_secs(3), async {
            for i in 0..BURST + 1 {
                peer.send(&datagram(i as u8)).await?;
            }
            peer.send(&[0xff]).await?;
            peer.send(&syn(40001)).await?;
            let mut reply = [0; MTU];
            let len = peer.recv(&mut reply).await?;
            assert!(valid_packet(&reply[..len]));
            let expected = BURST as u64 + 2;
            while stats.flow_refusals.load(Relaxed) < expected {
                tokio::task::yield_now().await;
            }
            assert_eq!(stats.tun_in_packets.load(Relaxed), expected);
            assert_eq!(stats.tun_out_packets.load(Relaxed), 1);
            assert_eq!(stats.tun_rejected.load(Relaxed), 1);
            assert_eq!(stats.flow_refusals.load(Relaxed), expected);
            Ok::<_, anyhow::Error>(())
        })
        .await?
    }

    #[tokio::test]
    async fn tun_tcp_admission_limits_half_open_sockets() -> Result<()> {
        use std::time::Duration;

        let (mut stack, runner, _, listener) = StackBuilder::default()
            .enable_tcp(true)
            .tcp_socket_limit(1)
            .mtu(MTU)
            .build()?;
        let mut listener = listener.context("missing TCP listener")?;
        let mut tasks = JoinSet::new();
        tasks.spawn(runner.context("missing TCP runner")?);
        let packet = |port| {
            segment(
                [10, 77, 0, 2],
                [192, 0, 2, 1],
                port,
                443,
                1000,
                0,
                0x02,
                65535,
                true,
                &[],
            )
        };
        stack.send(packet(45678)).await?;
        let (stream, src, _) = timeout(Duration::from_secs(3), listener.next())
            .await?
            .context("first SYN was not admitted")?;
        assert_eq!(src.port(), 45678);
        let syn_ack = timeout(Duration::from_secs(3), stack.next())
            .await?
            .context("missing SYN-ACK")??;
        let ihl = usize::from(syn_ack[0] & 0x0f) * 4;
        let server_seq = u32::from_be_bytes(syn_ack[ihl + 4..ihl + 8].try_into()?);
        // A protocol socket counts even before the peer completes its handshake.
        stack.send(packet(45679)).await?;
        assert!(
            timeout(Duration::from_millis(100), listener.next())
                .await
                .is_err()
        );
        // Reset the first half-open socket; its slot stays occupied until
        // smoltcp publishes Closed and removes its SocketSet entry.
        stack
            .send(segment(
                [10, 77, 0, 2],
                [192, 0, 2, 1],
                45678,
                443,
                1001,
                server_seq.wrapping_add(1),
                0x14,
                65535,
                false,
                &[],
            ))
            .await?;
        drop(stream);
        tokio::time::sleep(Duration::from_millis(20)).await;
        stack.send(packet(45679)).await?;
        let (reused, reused_src, _) = timeout(Duration::from_secs(3), listener.next())
            .await?
            .context("closed socket did not return admission slot")?;
        assert_eq!(reused_src.port(), 45679);
        drop(reused);
        Ok(())
    }

    #[tokio::test]
    async fn tun_tcp_admission_preserves_slot_on_retransmission() -> Result<()> {
        use std::time::Duration;

        let (mut stack, runner, _, listener) = StackBuilder::default()
            .enable_tcp(true)
            .tcp_socket_limit(2)
            .mtu(MTU)
            .build()?;
        let mut listener = listener.context("missing TCP listener")?;
        let mut tasks = JoinSet::new();
        tasks.spawn(runner.context("missing TCP runner")?);
        // A retransmitted handshake and one independent connection use two
        // slots, and the listener must yield each flow exactly once.
        for port in [45680, 45680, 45681] {
            stack
                .send(segment(
                    [10, 77, 0, 2],
                    [192, 0, 2, 1],
                    port,
                    443,
                    1000,
                    0,
                    0x02,
                    65535,
                    true,
                    &[],
                ))
                .await?;
        }
        let first = timeout(Duration::from_secs(3), listener.next())
            .await?
            .context("first connection")?;
        let second = timeout(Duration::from_secs(3), listener.next())
            .await?
            .context("independent connection")?;
        assert_eq!([first.1.port(), second.1.port()], [45680, 45681]);
        Ok(())
    }

    #[tokio::test]
    async fn tun_tcp_admission_recycles_during_short_connection_churn() -> Result<()> {
        use std::time::Duration;
        use tokio::io::AsyncReadExt;

        let (mut stack, runner, _, listener) = StackBuilder::default()
            .enable_tcp(true)
            .tcp_socket_limit(1)
            .mtu(MTU)
            .build()?;
        let mut listener = listener.context("missing TCP listener")?;
        let mut tasks = JoinSet::new();
        tasks.spawn(runner.context("missing TCP runner")?);
        for index in 0..32u16 {
            let port = 45700 + index;
            stack
                .send(segment(
                    [10, 77, 0, 2],
                    [192, 0, 2, 1],
                    port,
                    443,
                    1000,
                    0,
                    0x02,
                    65535,
                    true,
                    &[],
                ))
                .await?;
            let (mut stream, src, _) = timeout(Duration::from_secs(2), listener.next())
                .await?
                .context("churn SYN lost its admission slot")?;
            assert_eq!(src.port(), port);
            let syn_ack = timeout(Duration::from_secs(2), stack.next())
                .await?
                .context("churn SYN-ACK missing")??;
            let ihl = usize::from(syn_ack[0] & 0x0f) * 4;
            let server_seq = u32::from_be_bytes(syn_ack[ihl + 4..ihl + 8].try_into()?);
            stack
                .send(segment(
                    [10, 77, 0, 2],
                    [192, 0, 2, 1],
                    port,
                    443,
                    1001,
                    server_seq.wrapping_add(1),
                    0x14,
                    65535,
                    false,
                    &[],
                ))
                .await?;
            // Wait for the runner to publish the close, not a timer tick.
            timeout(Duration::from_secs(2), stream.shutdown()).await??;
            assert_eq!(
                timeout(Duration::from_secs(2), stream.read(&mut [0])).await??,
                0
            );
            drop(stream);
        }
        Ok(())
    }

    #[tokio::test]
    async fn tun_tcp_admission_keeps_builder_unlimited_by_default() -> Result<()> {
        use std::time::Duration;

        let (mut stack, runner, _, listener) =
            StackBuilder::default().enable_tcp(true).mtu(MTU).build()?;
        let mut listener = listener.context("missing TCP listener")?;
        let mut tasks = JoinSet::new();
        tasks.spawn(runner.context("missing TCP runner")?);
        for port in [45680, 45681] {
            stack
                .send(segment(
                    [10, 77, 0, 2],
                    [192, 0, 2, 1],
                    port,
                    443,
                    1000,
                    0,
                    0x02,
                    65535,
                    true,
                    &[],
                ))
                .await?;
        }
        let first = timeout(Duration::from_secs(3), listener.next()).await?;
        let second = timeout(Duration::from_secs(3), listener.next()).await?;
        assert!(first.is_some() && second.is_some());
        Ok(())
    }

    #[tokio::test]
    async fn vpn_udp_writer_batches_queued_datagrams_without_loss() -> Result<()> {
        let (mut stack, _, udp, _) = StackBuilder::default()
            .enable_udp(true)
            .udp_buffer_size(256)
            .build()?;
        let (_, out) = udp.context("missing UDP stack")?.split();
        let (tx, rx) = mpsc::channel(256);
        let writer = tokio::spawn(udp_writer(rx, out));
        let src: SocketAddr = "10.77.0.2:40000".parse()?;
        let dst: SocketAddr = "198.51.100.1:443".parse()?;
        for index in 0..128u32 {
            tx.try_send((index.to_be_bytes().to_vec(), src, dst))?;
        }
        drop(tx);
        let (sent, flushes) = writer.await??;
        assert_eq!(sent, 128);
        assert!(flushes <= 2, "128 queued datagrams should use <=2 flushes");
        for index in 0..128u32 {
            let packet = timeout(std::time::Duration::from_secs(1), stack.next())
                .await?
                .context("UDP output closed before batch drained")??;
            assert_eq!(packet.len(), 32);
            assert_eq!(&packet[28..32], &index.to_be_bytes());
        }
        assert!(stack.next().await.is_none());
        Ok(())
    }

    struct CountingSink {
        packets: Arc<std::sync::atomic::AtomicUsize>,
        flushes: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Sink<UdpMsg> for CountingSink {
        type Error = io::Error;

        fn poll_ready(
            self: Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Result<(), Self::Error>> {
            std::task::Poll::Ready(Ok(()))
        }

        fn start_send(self: Pin<&mut Self>, _item: UdpMsg) -> Result<(), Self::Error> {
            self.packets
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }

        fn poll_flush(
            self: Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Result<(), Self::Error>> {
            self.flushes
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            std::task::Poll::Ready(Ok(()))
        }

        fn poll_close(
            self: Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Result<(), Self::Error>> {
            std::task::Poll::Ready(Ok(()))
        }
    }

    #[tokio::test]
    async fn vpn_udp_writer_amortizes_sink_flush_calls() -> Result<()> {
        use std::sync::atomic::AtomicUsize;

        let packets = Arc::new(AtomicUsize::new(0));
        let flushes = Arc::new(AtomicUsize::new(0));
        let sink = CountingSink {
            packets: packets.clone(),
            flushes: flushes.clone(),
        };
        let (tx, rx) = mpsc::channel(256);
        let mut writer = std::pin::pin!(udp_writer(rx, sink));
        let src: SocketAddr = "10.77.0.2:40000".parse()?;
        let dst: SocketAddr = "198.51.100.1:443".parse()?;
        for index in 0..128u32 {
            tx.try_send((index.to_be_bytes().to_vec(), src, dst))?;
        }
        drop(tx);
        assert!(futures::poll!(&mut writer).is_pending());
        assert_eq!(
            packets.load(Relaxed),
            BURST,
            "must yield after a full burst"
        );
        let (sent, outer_flushes) = writer.await?;
        assert_eq!(sent, 128);
        assert_eq!(packets.load(std::sync::atomic::Ordering::Relaxed), 128);
        assert_eq!(
            flushes.load(std::sync::atomic::Ordering::Relaxed),
            outer_flushes
        );
        assert_eq!(flushes.load(std::sync::atomic::Ordering::Relaxed), 2);
        Ok(())
    }

    async fn run_download(workers_threads_label: &str) -> Result<f64> {
        let host_ip = std::net::Ipv4Addr::LOCALHOST.octets();
        let listener =
            tokio::net::TcpListener::bind((std::net::Ipv4Addr::from(host_ip), 0)).await?;
        let target_port = listener.local_addr()?.port();
        let body = vec![0x42u8; 64 * 1024 * 1024];
        let sender = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await?;
            drop(listener);
            s.write_all(&body).await
        });
        let app = App::new(
            serde_json::from_str(r#"{"mode":"direct"}"#)?,
            crate::stats::Stats::new(),
        )?;
        let (_tx, state) = tokio::sync::watch::channel(app);
        let mut fds = [0i32; 2];
        unsafe {
            assert_eq!(
                libc::socketpair(
                    libc::AF_UNIX,
                    libc::SOCK_DGRAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                    0,
                    fds.as_mut_ptr(),
                ),
                0
            );
        }
        let tun_fd = unsafe { OwnedFd::from_raw_fd(fds[0]) };
        let peer = unsafe { OwnedFd::from_raw_fd(fds[1]) };
        let peer_async = unsafe { tokio::io::unix::AsyncFd::register(peer)? };
        let workers = start(state, tun_fd)?;

        let src_ip = [10, 77, 0, 2];
        let sport = 45678u16;
        let syn = segment(
            src_ip,
            host_ip,
            sport,
            target_port,
            1000,
            0,
            0x02,
            65535,
            true,
            &[],
        );
        rustix::io::write(peer_async.get_ref(), &syn)?;

        let mut buf = vec![0u8; MTU + 64];
        let mut expected = 0u32;
        let client_next = 1001u32;
        let mut established = false;
        let mut received = Vec::with_capacity(64 * 1024 * 1024);
        let start = std::time::Instant::now();
        while received.len() < 64 * 1024 * 1024 {
            let mut ready =
                timeout(std::time::Duration::from_secs(15), peer_async.readable()).await??;
            let mut got_any = false;
            for _ in 0..64 {
                let read =
                    ready.try_io(|s| rustix::io::read(s.get_ref(), &mut buf).map_err(Into::into));
                let n = match read {
                    Ok(Ok(n)) => n,
                    Ok(Err(e)) => return Err(e.into()),
                    Err(_) => break,
                };
                got_any = true;
                if n < 40 {
                    continue;
                }
                let ihl = (buf[0] & 15) as usize * 4;
                let thl = (buf[ihl + 12] >> 4) as usize * 4;
                let flags = buf[ihl + 13];
                let seq = u32::from_be_bytes(buf[ihl + 4..ihl + 8].try_into().unwrap());
                if !established {
                    if flags & 0x12 == 0x12 {
                        expected = seq.wrapping_add(1);
                        established = true;
                        let ack = segment(
                            src_ip,
                            host_ip,
                            sport,
                            target_port,
                            client_next,
                            expected,
                            0x10,
                            65535,
                            false,
                            &[],
                        );
                        rustix::io::write(peer_async.get_ref(), &ack)?;
                    }
                    continue;
                }
                let payload = &buf[ihl + thl..n];
                if !payload.is_empty() {
                    assert_eq!(seq, expected, "in-order socketpair delivery expected");
                    received.extend_from_slice(payload);
                    expected = expected.wrapping_add(payload.len() as u32);
                }
            }
            if got_any && established {
                let ack = segment(
                    src_ip,
                    host_ip,
                    sport,
                    target_port,
                    client_next,
                    expected,
                    0x10,
                    65535,
                    false,
                    &[],
                );
                rustix::io::write(peer_async.get_ref(), &ack)?;
            }
        }
        let secs = start.elapsed().as_secs_f64();
        sender.await??;
        assert_eq!(received.len(), 64 * 1024 * 1024);
        assert!(received.iter().all(|&b| b == 0x42));
        let mbps = received.len() as f64 * 8.0 / secs / 1e6;
        println!(
            "{workers_threads_label}: {} MiB in {secs:.3}s = {mbps:.1} Mbps",
            received.len() / 1024 / 1024
        );
        drop(workers);
        Ok(mbps)
    }

    #[test]
    #[ignore = "opt-in TUN stack throughput benchmark; no kernel TUN needed"]
    fn socketpair_tun_download_speed() -> Result<()> {
        let workers: usize = std::env::var("LYRIS_BENCH_WORKERS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(8);
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            .enable_all()
            .build()?;
        rt.block_on(run_download("VPN socketpair download"))?;
        Ok(())
    }

    struct ChildGuard(std::process::Child);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    // End-to-end VPN stack through a real H2 exit. Run after `cargo build --release`:
    // cargo test --offline --release socketpair_tun_h2_proxy_speed -- --ignored --nocapture --test-threads=1
    #[test]
    #[ignore = "opt-in VPN-over-H2 proxy throughput benchmark; no kernel TUN needed"]
    fn socketpair_tun_h2_proxy_speed() -> Result<()> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(8)
            .enable_all()
            .build()?;
        rt.block_on(run_vpn_h2_proxy())
    }

    async fn run_vpn_h2_proxy() -> Result<()> {
        let bin = std::env::var("LYRIS_BENCH_BIN")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| std::path::PathBuf::from("target/release/lyris"));
        let bin = std::fs::canonicalize(&bin).with_context(|| {
            format!(
                "server binary {} missing; run cargo build --release first",
                bin.display()
            )
        })?;
        let dir = std::env::temp_dir().join(format!(
            "lyris-vpn-h2-bench-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir)?;
        struct DirGuard(std::path::PathBuf);
        impl Drop for DirGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _dir_guard = DirGuard(dir.clone());
        let service = dir.join("service");
        let fixed_sp = std::env::var("LYRIS_BENCH_SERVER_PORT")
            .ok()
            .and_then(|s| s.parse::<u16>().ok());
        let sp = tokio::net::TcpListener::bind(("127.0.0.1", fixed_sp.unwrap_or(0))).await?;
        let sp_port = sp.local_addr()?.port();
        drop(sp);
        let addr = format!("127.0.0.1:{sp_port}");
        let status = std::process::Command::new(&bin)
            .args([
                "init",
                "--dir",
                service.to_str().unwrap(),
                "--listen",
                &addr,
                "--addr",
                &format!("localhost:{sp_port}"),
                "--server-name",
                "localhost",
                "--allow-private",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        ensure!(status.success(), "lyris init failed");
        let status = std::process::Command::new(&bin)
            .args(["users", "add", "bench", "--dir", service.to_str().unwrap()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        ensure!(status.success(), "users add failed");
        let ca = service.join("site.pem");
        let ok = std::process::Command::new("openssl")
            .current_dir(&service)
            .args([
                "req",
                "-x509",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:prime256v1",
                "-nodes",
                "-keyout",
                "site.key",
                "-subj",
                "/CN=localhost",
                "-addext",
                "subjectAltName=DNS:localhost",
                "-addext",
                "basicConstraints=critical,CA:FALSE",
                "-days",
                "1",
                "-out",
                "site.pem",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        ensure!(ok.success(), "openssl site cert failed");
        std::fs::write(
            service.join("index.html"),
            b"<!doctype html><title>B</title>",
        )?;
        let server_conf = service.join("server.json");
        let mut scfg: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&server_conf)?)?;
        scfg["max_connections"] = serde_json::json!(1024);
        scfg["web"] = serde_json::json!({
            "domain": "localhost", "chain": "site.pem", "private_key": "site.key", "index": "index.html"
        });
        std::fs::write(&server_conf, serde_json::to_vec(&scfg)?)?;
        let server_proc = ChildGuard(
            std::process::Command::new(&bin)
                .current_dir(&service)
                .args(["server", "server.json"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()?,
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if tokio::net::TcpStream::connect(("127.0.0.1", sp_port))
                .await
                .is_ok()
            {
                break;
            }
            ensure!(
                std::time::Instant::now() < deadline,
                "server did not listen"
            );
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        }
        // Safe before App opens TLS connections; this ignored test runs alone.
        unsafe { std::env::set_var("LYRIS_WEB_CA", &ca) };

        // Local download blast target.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let target_port = listener.local_addr()?.port();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let block = vec![0x5au8; 262144];
                    loop {
                        if s.write_all(&block).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });

        let node_json: serde_json::Value = {
            let profile: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(service.join("bench.json"))?)?;
            let mut n = profile["nodes"][0].clone();
            n["transport"] = serde_json::json!("h2");
            if let Ok(addr) = std::env::var("LYRIS_BENCH_NODE_ADDR") {
                n["addr"] = serde_json::json!(addr);
            }
            n
        };
        let free_tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let listen_addr = free_tcp.local_addr()?.to_string();
        drop(free_tcp);
        let app_cfg = serde_json::json!({
            "listen": listen_addr, "mode": "proxy", "preset": "performance",
            "transparent": false, "max_connections": 1024, "nodes": [node_json],
        });
        let app = App::new(serde_json::from_value(app_cfg)?, crate::stats::Stats::new())?;
        let (_tx, state) = tokio::sync::watch::channel(app);
        let mut fds = [0i32; 2];
        unsafe {
            ensure!(
                libc::socketpair(
                    libc::AF_UNIX,
                    libc::SOCK_DGRAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                    0,
                    fds.as_mut_ptr()
                ) == 0,
                "socketpair"
            );
        }
        let tun_fd = unsafe { OwnedFd::from_raw_fd(fds[0]) };
        let peer = unsafe { OwnedFd::from_raw_fd(fds[1]) };
        let peer_async = unsafe { tokio::io::unix::AsyncFd::register(peer)? };
        let workers = start(state, tun_fd)?;

        let src_ip = [10, 77, 0, 2];
        let host_ip = [127, 0, 0, 1];
        let sport = 45679u16;
        let syn = segment(
            src_ip,
            host_ip,
            sport,
            target_port,
            1000,
            0,
            0x02,
            65535,
            true,
            &[],
        );
        rustix::io::write(peer_async.get_ref(), &syn)?;
        let mut buf = vec![0u8; MTU + 64];
        let client_next = 1001u32;
        let mut expected = 0u32;
        let mut established = false;
        let mut total_bytes = 0u64;
        let mut measured_from = None::<std::time::Instant>;
        let mut measured_bytes = 0u64;
        let mut window_end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < window_end {
            let mut ready =
                timeout(std::time::Duration::from_secs(10), peer_async.readable()).await??;
            let mut got_any = false;
            for _ in 0..64 {
                let read =
                    ready.try_io(|s| rustix::io::read(s.get_ref(), &mut buf).map_err(Into::into));
                let n = match read {
                    Ok(Ok(n)) => n,
                    Ok(Err(e)) => return Err(e.into()),
                    Err(_) => break,
                };
                if n < 40 {
                    continue;
                }
                got_any = true;
                let ihl = (buf[0] & 15) as usize * 4;
                let thl = (buf[ihl + 12] >> 4) as usize * 4;
                let flags = buf[ihl + 13];
                let seq = u32::from_be_bytes(buf[ihl + 4..ihl + 8].try_into().unwrap());
                if !established {
                    if flags & 0x12 == 0x12 {
                        expected = seq.wrapping_add(1);
                        established = true;
                        let ack = segment(
                            src_ip,
                            host_ip,
                            sport,
                            target_port,
                            client_next,
                            expected,
                            0x10,
                            65535,
                            false,
                            &[],
                        );
                        rustix::io::write(peer_async.get_ref(), &ack)?;
                    }
                    continue;
                }
                if flags & 0x04 != 0 || flags & 0x01 != 0 {
                    continue;
                }
                let payload_len = n.saturating_sub(ihl + thl);
                if payload_len > 0 && seq == expected {
                    expected = expected.wrapping_add(payload_len as u32);
                    total_bytes += payload_len as u64;
                    if let Some(t0) = measured_from {
                        measured_bytes += payload_len as u64;
                        if t0.elapsed() >= std::time::Duration::from_secs(4) {
                            break;
                        }
                    } else if total_bytes >= 32 * 1024 * 1024 {
                        measured_from = Some(std::time::Instant::now());
                        window_end = std::time::Instant::now() + std::time::Duration::from_secs(8);
                    }
                }
            }
            if got_any && established {
                let ack = segment(
                    src_ip,
                    host_ip,
                    sport,
                    target_port,
                    client_next,
                    expected,
                    0x10,
                    65535,
                    false,
                    &[],
                );
                rustix::io::write(peer_async.get_ref(), &ack)?;
            }
            if let Some(t0) = measured_from
                && t0.elapsed() >= std::time::Duration::from_secs(4)
            {
                break;
            }
        }
        let t0 = measured_from.context("flow never warmed up")?;
        let secs = t0.elapsed().as_secs_f64();
        let mbps = measured_bytes as f64 * 8.0 / secs / 1e6;
        println!(
            "VPN TUN over H2 proxy single-flow: {measured_bytes} bytes in {secs:.3}s = {mbps:.1} Mbps"
        );
        drop(workers);
        drop(server_proc);
        Ok(())
    }
}
