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
