use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    pin::Pin,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll, Waker},
};

use futures::Stream;
use smoltcp::{
    iface::{Config as InterfaceConfig, Interface, SocketSet},
    phy::Device,
    socket::tcp::{Socket as TcpSocket, SocketBuffer as TcpSocketBuffer, State as TcpState},
    storage::RingBuffer,
    time::{Duration, Instant},
    wire::{HardwareAddress, IpAddress, IpCidr, IpProtocol, Ipv4Address, Ipv6Address, TcpPacket},
};
use spin::Mutex as SpinMutex;
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    sync::{
        mpsc::{unbounded_channel, Receiver, Sender, UnboundedReceiver, UnboundedSender},
        Notify, OwnedSemaphorePermit, Semaphore,
    },
};
use tracing::{error, trace};

use crate::{
    device::VirtualDevice,
    packet::{AnyIpPktFrame, IpPacket},
    Runner,
};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum TcpSocketState {
    Normal,
    Close,
    Closing,
    Closed,
}

struct TcpSocketControl {
    send_buffer: RingBuffer<'static, u8>,
    send_waker: Option<Waker>,
    recv_buffer: RingBuffer<'static, u8>,
    recv_waker: Option<Waker>,
    recv_state: TcpSocketState,
    send_state: TcpSocketState,
    // Both the protocol socket and the application stream hold this control.
    _slot: Option<OwnedSemaphorePermit>,
}

impl TcpSocketControl {
    /// Lyris patch: cap the extra userspace relay RingBuffer between the
    /// configured smoltcp buffer size and 64 KiB..=256 KiB. smoltcp's own
    /// rx/tx SocketBuffer keeps the configured size (so the advertised TCP
    /// window stays large), while per-SYN duplicate allocations and resident
    /// memory drop by up to 4x and naturally cap per-poll copying at 256 KiB.
    fn ring_capacity(configured: u32) -> usize {
        // Cap the extra userspace relay ring between the smoltcp socket
        // buffers and the application. Larger rings only add per-connection
        // memory and zero-fill cost on a ~0 RTT local TUN link.
        (configured as usize).min(256 * 1024).max(64 * 1024)
    }
}

struct TcpSocketCreation {
    control: SharedControl,
    socket: TcpSocket<'static>,
    endpoints: Endpoints,
}

type SharedNotify = Arc<Notify>;
type SharedControl = Arc<SpinMutex<TcpSocketControl>>;
type Endpoints = (SocketAddr, SocketAddr);

struct TcpListenerRunner;

impl TcpListenerRunner {
    #[allow(clippy::too_many_arguments)]
    fn create(
        device: VirtualDevice,
        iface: Interface,
        iface_ingress_tx: UnboundedSender<Vec<u8>>,
        iface_ingress_tx_avail: Arc<AtomicBool>,
        iface_ingress_len: Arc<AtomicUsize>,
        tcp_rx: Receiver<AnyIpPktFrame>,
        stream_tx: UnboundedSender<TcpStream>,
        tcp_recv_buffer_size: u32,
        tcp_send_buffer_size: u32,
        slots: Option<Arc<Semaphore>>,
    ) -> Runner {
        Runner::new(async move {
            let notify = Arc::new(Notify::new());
            // Both arms are polled by this runner. The index covers sockets
            // already queued for insertion as well as those in the SocketSet.
            let endpoints = SpinMutex::new(HashSet::new());
            let (socket_tx, socket_rx) = unbounded_channel::<TcpSocketCreation>();
            let res = tokio::select! {
                v = Self::handle_packet(notify.clone(), iface_ingress_tx, iface_ingress_tx_avail.clone(), iface_ingress_len, tcp_rx, stream_tx, socket_tx, tcp_recv_buffer_size, tcp_send_buffer_size, slots, &endpoints) => v,
                v = Self::handle_socket(notify, device, iface, iface_ingress_tx_avail, socket_rx, &endpoints) => v,
            };
            res?;
            trace!("VirtDevice::poll thread exited");
            Ok(())
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_packet(
        notify: SharedNotify,
        iface_ingress_tx: UnboundedSender<Vec<u8>>,
        iface_ingress_tx_avail: Arc<AtomicBool>,
        iface_ingress_len: Arc<AtomicUsize>,
        mut tcp_rx: Receiver<AnyIpPktFrame>,
        stream_tx: UnboundedSender<TcpStream>,
        socket_tx: UnboundedSender<TcpSocketCreation>,
        tcp_recv_buffer_size: u32,
        tcp_send_buffer_size: u32,
        slots: Option<Arc<Semaphore>>,
        endpoints: &SpinMutex<HashSet<Endpoints>>,
    ) -> std::io::Result<()> {
        // Lyris patch: bound how much this arm runs without yielding so the
        // sibling `handle_socket` arm in the outer `tokio::select!` cannot be
        // starved by a continuously non-empty `tcp_rx`.
        const YIELD_INTERVAL: u32 = 32;
        // Lyris patch: high-water mark (in queued frames) for the unbounded
        // `iface_ingress_tx` channel feeding `VirtualDevice::in_buf`.
        const INGRESS_HIGH_WATER: usize = 256;
        let mut frames_since_yield = 0u32;

        while let Some(frame) = tcp_rx.recv().await {
            // Lyris patch: apply real backpressure to the unbounded ingress
            // queue when VirtualDevice cannot drain it (e.g. bounded egress
            // `stack_tx` is full). Yield/sleep returns Poll::Pending from this
            // select! arm, letting `handle_socket` run `iface.poll` and drain
            // `in_buf`. Wake semantics are unchanged: `in_buf_avail` is still
            // only cleared by `VirtualDevice::receive` when `in_buf` is empty.
            if iface_ingress_len.load(Ordering::Acquire) >= INGRESS_HIGH_WATER {
                tokio::task::yield_now().await;
                while iface_ingress_len.load(Ordering::Acquire) >= INGRESS_HIGH_WATER {
                    tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                }
            }

            frames_since_yield += 1;
            if frames_since_yield >= YIELD_INTERVAL {
                frames_since_yield = 0;
                tokio::task::yield_now().await;
            }

            let packet = match IpPacket::new_checked(frame.as_slice()) {
                Ok(p) => p,
                Err(err) => {
                    error!("invalid TCP IP packet: {:?}", err,);
                    continue;
                }
            };

            // Specially handle icmp packet by TCP interface.
            if matches!(packet.protocol(), IpProtocol::Icmp | IpProtocol::Icmpv6) {
                iface_ingress_tx
                    .send(frame)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::BrokenPipe, e))?;
                iface_ingress_len.fetch_add(1, Ordering::Relaxed);
                iface_ingress_tx_avail.store(true, Ordering::Release);
                notify.notify_one();
                continue;
            }

            let src_ip = packet.src_addr();
            let dst_ip = packet.dst_addr();
            let payload = packet.payload();

            let packet = match TcpPacket::new_checked(payload) {
                Ok(p) => p,
                Err(err) => {
                    error!("invalid TCP err: {err}, src_ip: {src_ip}, dst_ip: {dst_ip}, payload: {payload:?}");
                    continue;
                }
            };
            let src_port = packet.src_port();
            let dst_port = packet.dst_port();

            let src_addr = SocketAddr::new(src_ip, src_port);
            let dst_addr = SocketAddr::new(dst_ip, dst_port);

            // Retransmissions still reach smoltcp, but must not allocate a
            // second listener or deliver a second connection to the caller.
            let flow = (src_addr, dst_addr);
            let admission = if packet.syn() && !packet.ack() && !endpoints.lock().contains(&flow) {
                match slots.as_ref() {
                    Some(limit) => limit.clone().try_acquire_owned().ok().map(Some),
                    None => Some(None),
                }
            } else {
                None
            };
            if let Some(slot) = admission {
                let mut socket = TcpSocket::new(
                    TcpSocketBuffer::new(vec![0u8; tcp_recv_buffer_size as usize]),
                    TcpSocketBuffer::new(vec![0u8; tcp_send_buffer_size as usize]),
                );
                socket.set_keep_alive(Some(Duration::from_secs(28)));
                // FIXME: It should follow system's setting. 7200 is Linux's default.
                socket.set_timeout(Some(Duration::from_secs(7200)));
                // Lyris patch: TUN-local termination must not use Nagle or the
                // 10ms delayed-ACK timer — on a local TUN path the peer is on
                // this device and their interaction collapses throughput.
                socket.set_ack_delay(None);
                socket.set_nagle_enabled(false);

                if let Err(err) = socket.listen(dst_addr) {
                    error!("listen error: {:?}", err);
                    continue;
                }
                endpoints.lock().insert(flow);

                trace!("created TCP connection for {} <-> {}", src_addr, dst_addr);

                let control = Arc::new(SpinMutex::new(TcpSocketControl {
                    _slot: slot,
                    // Lyris patch: cap duplicate relay rings at 256 KiB (min
                    // 64 KiB) instead of duplicating full tcp_*_buffer_size.
                    send_buffer: RingBuffer::new(vec![
                        0u8;
                        TcpSocketControl::ring_capacity(
                            tcp_send_buffer_size
                        )
                    ]),
                    send_waker: None,
                    recv_buffer: RingBuffer::new(vec![
                        0u8;
                        TcpSocketControl::ring_capacity(
                            tcp_recv_buffer_size
                        )
                    ]),
                    recv_waker: None,
                    recv_state: TcpSocketState::Normal,
                    send_state: TcpSocketState::Normal,
                }));

                stream_tx
                    .send(TcpStream {
                        src_addr,
                        dst_addr,
                        notify: notify.clone(),
                        control: control.clone(),
                    })
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::BrokenPipe, e))?;
                socket_tx
                    .send(TcpSocketCreation {
                        control,
                        socket,
                        endpoints: flow,
                    })
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::BrokenPipe, e))?;
            }

            // Pipeline tcp stream packet
            iface_ingress_tx
                .send(frame)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::BrokenPipe, e))?;
            iface_ingress_len.fetch_add(1, Ordering::Relaxed);
            iface_ingress_tx_avail.store(true, Ordering::Release);
            notify.notify_one();
        }
        Ok(())
    }

    async fn handle_socket(
        notify: SharedNotify,
        mut device: VirtualDevice,
        mut iface: Interface,
        iface_ingress_tx_avail: Arc<AtomicBool>,
        mut socket_rx: UnboundedReceiver<TcpSocketCreation>,
        endpoints: &SpinMutex<HashSet<Endpoints>>,
    ) -> std::io::Result<()> {
        let mut socket_set = SocketSet::new(vec![]);
        let mut sockets = HashMap::new();
        loop {
            while let Ok(TcpSocketCreation {
                control,
                socket,
                endpoints: flow,
            }) = socket_rx.try_recv()
            {
                let handle = socket_set.add(socket);
                sockets.insert(handle, (control, flow));
            }

            let before_poll = Instant::now();
            let updated_sockets = iface.poll(before_poll, &mut device, &mut socket_set);
            if matches!(
                updated_sockets,
                smoltcp::iface::PollResult::SocketStateChanged
            ) {
                trace!("VirtDevice::poll costed {}", Instant::now() - before_poll);
            }

            // Check all the sockets' status
            let mut sockets_to_remove = Vec::new();

            for (socket_handle, (control, _)) in sockets.iter() {
                let socket_handle = *socket_handle;
                let socket = socket_set.get_mut::<TcpSocket>(socket_handle);
                let mut control = control.lock();

                // SHUT_WR — only close once the send_buffer has been fully
                // drained into the smoltcp socket.  Closing earlier transitions
                // the socket to FIN_WAIT_1, making can_send() return false, so
                // the send loop below never runs and the remaining data is lost.
                if matches!(control.send_state, TcpSocketState::Close)
                    && control.send_buffer.is_empty()
                    && socket.state() != TcpState::Closed
                {
                    trace!("closing TCP Write Half, {:?}", socket.state());

                    socket.close();
                    control.send_state = TcpSocketState::Closing;
                    // Lyris patch: wake poll_shutdown (and/or send_waker owner)
                    // now that buffered data has been handed to smoltcp and FIN
                    // is queued; poll_shutdown returns Ready on Closing without
                    // waiting for smoltcp's CLOSE_DELAY / TIME_WAIT.
                    if let Some(waker) = control.send_waker.take() {
                        waker.wake();
                    }
                }

                // Closing a reset half-open listener can transition directly
                // to Closed. Release its slot in this pass, before parking.
                if socket.state() == TcpState::Closed {
                    sockets_to_remove.push(socket_handle);

                    control.send_state = TcpSocketState::Closed;
                    control.recv_state = TcpSocketState::Closed;

                    if let Some(waker) = control.send_waker.take() {
                        waker.wake();
                    }
                    if let Some(waker) = control.recv_waker.take() {
                        waker.wake();
                    }

                    trace!("closed TCP connection");
                    continue;
                }

                // Check if readable
                // Lyris patch: recv loop is bounded by control.recv_buffer
                // capacity (<= 256 KiB), send loop below by control.send_buffer
                // occupancy (<= 256 KiB), so each socket moves at most 256 KiB
                // per handle_socket pass. When control ring is full the loop
                // stops pulling from smoltcp, shrinking its advertised window
                // (natural TCP backpressure); poll_read's notify_one() wakes
                // this runner to resume once the app drains bytes.
                let mut wake_receiver = false;
                while socket.can_recv() && !control.recv_buffer.is_full() {
                    let result = socket.recv(|buffer| {
                        let n = control.recv_buffer.enqueue_slice(buffer);
                        (n, ())
                    });

                    match result {
                        Ok(..) => wake_receiver = true,
                        Err(err) => {
                            error!("socket recv error: {:?}, {:?}", err, socket.state());

                            // Don't know why. Abort the connection.
                            socket.abort();

                            if matches!(control.recv_state, TcpSocketState::Normal) {
                                control.recv_state = TcpSocketState::Closed;
                            }
                            wake_receiver = true;

                            // The socket will be recycled in the next poll.
                            break;
                        }
                    }
                }

                // If socket is not in ESTABLISH, FIN-WAIT-1, FIN-WAIT-2,
                // the local client have closed our receiver.
                let states = [
                    TcpState::Listen,
                    TcpState::SynReceived,
                    TcpState::Established,
                    TcpState::FinWait1,
                    TcpState::FinWait2,
                ];
                if matches!(control.recv_state, TcpSocketState::Normal)
                    && !socket.may_recv()
                    && !states.contains(&socket.state())
                {
                    trace!("closed TCP Read Half, {:?}", socket.state());

                    // Let TcpStream::poll_read returns EOF.
                    control.recv_state = TcpSocketState::Closed;
                    wake_receiver = true;
                }

                if wake_receiver && control.recv_waker.is_some() {
                    if let Some(waker) = control.recv_waker.take() {
                        waker.wake();
                    }
                }

                // Check if writable
                let mut wake_sender = false;
                while socket.can_send() && !control.send_buffer.is_empty() {
                    let result = socket.send(|buffer| {
                        let n = control.send_buffer.dequeue_slice(buffer);
                        (n, ())
                    });

                    match result {
                        Ok(..) => wake_sender = true,
                        Err(err) => {
                            error!("socket send error: {:?}, {:?}", err, socket.state());

                            // Don't know why. Abort the connection.
                            socket.abort();

                            if matches!(control.send_state, TcpSocketState::Normal) {
                                control.send_state = TcpSocketState::Closed;
                            }
                            wake_sender = true;

                            // The socket will be recycled in the next poll.
                            break;
                        }
                    }
                }

                if wake_sender && control.send_waker.is_some() {
                    if let Some(waker) = control.send_waker.take() {
                        waker.wake();
                    }
                }
            }

            for socket_handle in sockets_to_remove {
                socket_set.remove(socket_handle);
                if let Some((_, flow)) = sockets.remove(&socket_handle) {
                    endpoints.lock().remove(&flow);
                }
            }

            // Ensure every loop iteration yields to the runtime. When egress
            // capacity is available OR when `poll_delay` returns ZERO ("re-poll
            // now"), this loop otherwise takes no `.await`, so under an active
            // flow it busy-spins. Because `handle_socket` and `handle_packet`
            // are arms of one `tokio::select!` future, a never-yielding
            // `handle_socket` never returns control to the sibling SYN-accept
            // arm: one core pins flat at 100% and new inbound connections are
            // starved (observed as connect timeouts with no SYN-ACK). A
            // cooperative `yield_now()` keeps the re-poll just as prompt while
            // letting `handle_packet` make progress. The timed-park path and the
            // 5 ms idle fallback are unchanged, so there is no missed-wake risk.
            if device.egress_full() {
                device.wait_for_egress().await?;
                tokio::task::yield_now().await;
            } else if iface_ingress_tx_avail.load(Ordering::Acquire) {
                tokio::task::yield_now().await;
            } else {
                let next_duration = iface
                    .poll_delay(before_poll, &socket_set)
                    .unwrap_or(Duration::from_millis(5));
                if next_duration != Duration::ZERO {
                    let _ = tokio::time::timeout(
                        tokio::time::Duration::from(next_duration),
                        notify.notified(),
                    )
                    .await;
                } else {
                    tokio::task::yield_now().await;
                }
            }
        }
    }
}

pub struct TcpListener {
    stream_rx: UnboundedReceiver<TcpStream>,
}

impl TcpListener {
    pub(super) fn new(
        tcp_rx: Receiver<AnyIpPktFrame>,
        stack_tx: Sender<AnyIpPktFrame>,
        mtu: usize,
        tcp_recv_buffer_size: u32,
        tcp_send_buffer_size: u32,
        socket_limit: Option<usize>,
    ) -> std::io::Result<(Runner, Self)> {
        if socket_limit.is_some_and(|limit| limit == 0 || limit > Semaphore::MAX_PERMITS) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid TCP socket limit",
            ));
        }
        let (mut device, iface_ingress_tx, iface_ingress_tx_avail, iface_ingress_len) =
            VirtualDevice::new(stack_tx, mtu);
        let iface = Self::create_interface(&mut device)?;

        let (stream_tx, stream_rx) = unbounded_channel();

        let runner = TcpListenerRunner::create(
            device,
            iface,
            iface_ingress_tx,
            iface_ingress_tx_avail,
            iface_ingress_len,
            tcp_rx,
            stream_tx,
            tcp_recv_buffer_size,
            tcp_send_buffer_size,
            socket_limit.map(|limit| Arc::new(Semaphore::new(limit))),
        );

        Ok((runner, Self { stream_rx }))
    }

    fn create_interface<D>(device: &mut D) -> std::io::Result<Interface>
    where
        D: Device + ?Sized,
    {
        let mut iface_config = InterfaceConfig::new(HardwareAddress::Ip);
        iface_config.random_seed = rand::random();
        let mut iface = Interface::new(iface_config, device, Instant::now());
        iface.update_ip_addrs(|ip_addrs| {
            ip_addrs
                .push(IpCidr::new(IpAddress::v4(0, 0, 0, 1), 0))
                .expect("iface IPv4");
            ip_addrs
                .push(IpCidr::new(IpAddress::v6(0, 0, 0, 0, 0, 0, 0, 1), 0))
                .expect("iface IPv6");
        });
        iface
            .routes_mut()
            .add_default_ipv4_route(Ipv4Address::new(0, 0, 0, 1))
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::AddrNotAvailable, e))?;
        iface
            .routes_mut()
            .add_default_ipv6_route(Ipv6Address::new(0, 0, 0, 0, 0, 0, 0, 1))
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::AddrNotAvailable, e))?;
        iface.set_any_ip(true);
        Ok(iface)
    }
}

impl Stream for TcpListener {
    type Item = (TcpStream, SocketAddr, SocketAddr);

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.stream_rx.poll_recv(cx).map(|stream| {
            stream.map(|stream| {
                let local_addr = *stream.local_addr();
                let remote_addr: SocketAddr = *stream.remote_addr();
                (stream, local_addr, remote_addr)
            })
        })
    }
}

pub struct TcpStream {
    src_addr: SocketAddr,
    dst_addr: SocketAddr,
    notify: SharedNotify,
    control: SharedControl,
}

impl Drop for TcpStream {
    fn drop(&mut self) {
        let mut control = self.control.lock();

        if matches!(control.recv_state, TcpSocketState::Normal) {
            control.recv_state = TcpSocketState::Close;
        }

        if matches!(control.send_state, TcpSocketState::Normal) {
            control.send_state = TcpSocketState::Close;
        }

        self.notify.notify_one();
    }
}

impl TcpStream {
    pub fn local_addr(&self) -> &SocketAddr {
        &self.src_addr
    }

    pub fn remote_addr(&self) -> &SocketAddr {
        &self.dst_addr
    }
}

impl AsyncRead for TcpStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let mut control = self.control.lock();

        // Read from buffer
        if control.recv_buffer.is_empty() {
            // If socket is already closed / half closed, just return EOF directly.
            if matches!(control.recv_state, TcpSocketState::Closed) {
                return Ok(()).into();
            }

            // Nothing could be read. Wait for notify.
            if let Some(old_waker) = control.recv_waker.replace(cx.waker().clone()) {
                if !old_waker.will_wake(cx.waker()) {
                    old_waker.wake();
                }
            }

            return Poll::Pending;
        }

        // Lyris patch: cap per-read initialization to 64 KiB so a large caller
        // ReadBuf (e.g. 128 KiB+) is not fully memset on every small read.
        if buf.remaining() == 0 {
            return Ok(()).into();
        }
        let max = buf.remaining().min(64 * 1024).max(1);
        let slice = buf.initialize_unfilled_to(max);
        let n = control.recv_buffer.dequeue_slice(&mut slice[..]);
        buf.advance(n);

        if n > 0 {
            self.notify.notify_one();
        }

        Ok(()).into()
    }
}

impl AsyncWrite for TcpStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let mut control = self.control.lock();

        // If state == Close | Closing | Closed, the TCP stream WR half is closed.
        if !matches!(control.send_state, TcpSocketState::Normal) {
            return Err(std::io::ErrorKind::BrokenPipe.into()).into();
        }

        // Write to buffer

        if control.send_buffer.is_full() {
            if let Some(old_waker) = control.send_waker.replace(cx.waker().clone()) {
                if !old_waker.will_wake(cx.waker()) {
                    old_waker.wake();
                }
            }

            return Poll::Pending;
        }

        let n = control.send_buffer.enqueue_slice(buf);

        if n > 0 {
            self.notify.notify_one();
        }

        Ok(n).into()
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Ok(()).into()
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let mut control = self.control.lock();

        // Lyris patch: return Ready once shutdown has been handed off to
        // smoltcp (Closing) or finished (Closed) instead of blocking until
        // smoltcp leaves CLOSE_DELAY/TIME_WAIT (~10s).
        if matches!(
            control.send_state,
            TcpSocketState::Closing | TcpSocketState::Closed
        ) {
            return Ok(()).into();
        }

        // Lyris patch: SHUT_WR — mark Close and wake the runner; handle_socket
        // drains send_buffer into smoltcp, calls socket.close(), switches to
        // Closing and wakes send_waker. Meanwhile poll_write rejects further
        // writes with BrokenPipe. Drop only converts Normal -> Close, so after
        // shutdown returns Ready and the stream is dropped, Closing is kept and
        // smoltcp continues FIN/TIME_WAIT with all buffered data preserved.
        if matches!(control.send_state, TcpSocketState::Normal) {
            control.send_state = TcpSocketState::Close;
        }

        if let Some(old_waker) = control.send_waker.replace(cx.waker().clone()) {
            if !old_waker.will_wake(cx.waker()) {
                old_waker.wake();
            }
        }

        self.notify.notify_one();

        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::task::{Wake, Waker};
    use tokio::io::{AsyncRead, AsyncWrite};

    struct CountingWake(AtomicUsize);

    impl Wake for CountingWake {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn test_stream(send_cap: u32, recv_cap: u32) -> (TcpStream, SharedControl, SharedNotify) {
        let notify = Arc::new(Notify::new());
        let control = Arc::new(SpinMutex::new(TcpSocketControl {
            send_buffer: RingBuffer::new(vec![0u8; TcpSocketControl::ring_capacity(send_cap)]),
            send_waker: None,
            recv_buffer: RingBuffer::new(vec![0u8; TcpSocketControl::ring_capacity(recv_cap)]),
            recv_waker: None,
            recv_state: TcpSocketState::Normal,
            send_state: TcpSocketState::Normal,
            _slot: None,
        }));
        let stream = TcpStream {
            src_addr: "127.0.0.1:1234".parse().unwrap(),
            dst_addr: "127.0.0.1:443".parse().unwrap(),
            notify: notify.clone(),
            control: control.clone(),
        };
        (stream, control, notify)
    }

    fn test_waker(counter: &Arc<CountingWake>) -> Waker {
        Waker::from(counter.clone())
    }

    #[test]
    fn ring_capacity_is_clamped_between_64k_and_256k() {
        assert_eq!(TcpSocketControl::ring_capacity(1), 64 * 1024);
        assert_eq!(TcpSocketControl::ring_capacity(32 * 1024), 64 * 1024);
        assert_eq!(TcpSocketControl::ring_capacity(128 * 1024), 128 * 1024);
        assert_eq!(TcpSocketControl::ring_capacity(1 << 20), 256 * 1024);
        assert_eq!(TcpSocketControl::ring_capacity(u32::MAX), 256 * 1024);
    }

    #[test]
    fn poll_read_initializes_at_most_64k_and_drains_ring() {
        let (mut stream, control, _notify) = test_stream(1 << 20, 1 << 20);
        let total = 150 * 1024;
        {
            let mut c = control.lock();
            for i in 0..total {
                assert_eq!(c.recv_buffer.enqueue_slice(&[(i % 251) as u8]), 1);
            }
        }

        let counter = Arc::new(CountingWake(AtomicUsize::new(0)));
        let waker = test_waker(&counter);
        let mut cx = Context::from_waker(&waker);

        let mut big_buf = vec![0u8; 512 * 1024];
        let mut read_buf = ReadBuf::new(&mut big_buf);
        assert!(matches!(
            Pin::new(&mut stream).poll_read(&mut cx, &mut read_buf),
            Poll::Ready(Ok(()))
        ));
        assert_eq!(read_buf.filled().len(), 64 * 1024);

        // Remaining bytes come out on subsequent reads, preserving stream data.
        let mut out = read_buf.filled().to_vec();
        read_buf.clear();
        while !control.lock().recv_buffer.is_empty() {
            assert!(matches!(
                Pin::new(&mut stream).poll_read(&mut cx, &mut read_buf),
                Poll::Ready(Ok(()))
            ));
        }
        out.extend_from_slice(read_buf.filled());
        assert_eq!(out.len(), 150 * 1024);
        assert!(out.iter().enumerate().all(|(i, &b)| b == (i % 251) as u8));
        assert!(control.lock().recv_buffer.is_empty());
    }

    #[test]
    fn poll_shutdown_returns_ready_on_closing_and_drop_preserves_state() {
        let (mut stream, control, _notify) = test_stream(256 * 1024, 256 * 1024);
        let counter = Arc::new(CountingWake(AtomicUsize::new(0)));
        let waker = test_waker(&counter);
        let mut cx = Context::from_waker(&waker);

        // Buffer some unsent bytes, then call shutdown.
        {
            let mut c = control.lock();
            assert_eq!(c.send_buffer.enqueue_slice(&[1u8, 2, 3, 4]), 4);
        }
        assert!(Pin::new(&mut stream).poll_shutdown(&mut cx).is_pending());
        assert_eq!(control.lock().send_state, TcpSocketState::Close);
        // Further writes are rejected after shutdown begins.
        match Pin::new(&mut stream).poll_write(&mut cx, b"more") {
            Poll::Ready(Err(e)) => assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe),
            other => panic!("expected BrokenPipe, got {other:?}"),
        }

        // Simulate handle_socket draining the buffer, closing the smoltcp
        // socket, setting Closing, and waking send_waker.
        {
            let mut c = control.lock();
            while !c.send_buffer.is_empty() {
                let mut tmp = [0u8; 16];
                let _ = c.send_buffer.dequeue_slice(&mut tmp);
            }
            assert!(c.send_buffer.is_empty());
            c.send_state = TcpSocketState::Closing;
            if let Some(w) = c.send_waker.take() {
                w.wake();
            }
        }
        assert!(
            counter.0.load(Ordering::SeqCst) >= 1,
            "send_waker must be woken"
        );
        assert!(matches!(
            Pin::new(&mut stream).poll_shutdown(&mut cx),
            Poll::Ready(Ok(()))
        ));

        // Dropping the stream after shutdown completes must NOT overwrite
        // Closing with Close or Closed.
        drop(stream);
        assert_eq!(control.lock().send_state, TcpSocketState::Closing);
        assert_eq!(control.lock().recv_state, TcpSocketState::Close);
    }
}
