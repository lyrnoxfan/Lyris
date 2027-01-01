use std::{
    collections::VecDeque,
    net::IpAddr,
    pin::Pin,
    task::{ready, Context, Poll},
};

use futures::{stream, Sink, Stream, StreamExt};
use smoltcp::wire::IpProtocol;
use tokio::sync::mpsc::{channel, error::TrySendError, Receiver, Sender};
use tokio_util::sync::PollSender;
use tracing::{debug, trace};

use crate::{
    filter::{IpFilter, IpFilters},
    packet::{AnyIpPktFrame, IpPacket},
    runner::Runner,
    tcp::TcpListener,
    udp::UdpSocket,
};

pub struct StackBuilder {
    enable_udp: bool,
    enable_tcp: bool,
    enable_icmp: bool,
    stack_buffer_size: usize,
    ingress_batch_size: usize,
    udp_buffer_size: usize,
    tcp_buffer_size: usize,
    // Per-socket TCP receive/send window (bytes). Bounds single-flow throughput
    // via window ÷ RTT. Defaults to the historical ~320 KiB; configurable so
    // high-BDP hosts can raise it without recompiling.
    tcp_recv_buffer_size: u32,
    tcp_send_buffer_size: u32,
    tcp_socket_limit: Option<usize>,
    mtu: usize,
    ip_filters: IpFilters<'static>,
}

impl Default for StackBuilder {
    fn default() -> Self {
        Self {
            enable_udp: false,
            enable_tcp: false,
            enable_icmp: false,
            stack_buffer_size: 1024,
            ingress_batch_size: 1,
            udp_buffer_size: 512,
            tcp_buffer_size: 512,
            // Historical per-socket TCP window, `0x3FFF * 20` (~320 KiB, i.e.
            // 20 AEAD packets). This is the smoltcp send/recv `SocketBuffer`
            // capacity; steady single-flow throughput is bounded by window ÷ RTT
            // (the TCP bandwidth-delay product). Keeping this as the default
            // leaves behavior unchanged unless the caller raises it via
            // `tcp_{recv,send}_buffer_size` for a high-BDP path.
            tcp_recv_buffer_size: 0x3FFF * 20,
            tcp_send_buffer_size: 0x3FFF * 20,
            tcp_socket_limit: None,
            mtu: 1504, // 1500 for Ethernet + 4 for VLAN
            ip_filters: IpFilters::with_non_broadcast(),
        }
    }
}

#[allow(unused)]
impl StackBuilder {
    pub fn enable_udp(mut self, enable: bool) -> Self {
        self.enable_udp = enable;
        self
    }

    pub fn enable_tcp(mut self, enable: bool) -> Self {
        self.enable_tcp = enable;
        self
    }

    pub fn enable_icmp(mut self, enable: bool) -> Self {
        self.enable_icmp = enable;
        self
    }

    pub fn stack_buffer_size(mut self, size: usize) -> Self {
        self.stack_buffer_size = size;
        self
    }

    /// Total number of frames the sink can stage across both protocols before
    /// applying backpressure. Call flush at the end of each read burst.
    pub fn ingress_batch_size(mut self, size: usize) -> Self {
        self.ingress_batch_size = size.max(1);
        self
    }

    pub fn udp_buffer_size(mut self, size: usize) -> Self {
        self.udp_buffer_size = size;
        self
    }

    pub fn tcp_buffer_size(mut self, size: usize) -> Self {
        self.tcp_buffer_size = size;
        self
    }

    /// Set the per-socket TCP **receive** window in bytes (the smoltcp rx
    /// `SocketBuffer` capacity). Steady single-flow throughput is bounded by
    /// `window ÷ RTT`, so raising this helps high-BDP (high bandwidth × RTT)
    /// paths. Note this is distinct from [`Self::tcp_buffer_size`], which sizes
    /// the internal mpsc channel (item count), not the TCP window.
    pub fn tcp_recv_buffer_size(mut self, size: u32) -> Self {
        self.tcp_recv_buffer_size = size;
        self
    }

    /// Set the per-socket TCP **send** window in bytes (the smoltcp tx
    /// `SocketBuffer` capacity). See [`Self::tcp_recv_buffer_size`].
    pub fn tcp_send_buffer_size(mut self, size: u32) -> Self {
        self.tcp_send_buffer_size = size;
        self
    }

    /// Limit sockets before allocating their TCP and relay buffers. Includes
    /// half-open sockets and sockets still closing after a stream is dropped.
    pub fn tcp_socket_limit(mut self, limit: usize) -> Self {
        self.tcp_socket_limit = Some(limit);
        self
    }

    pub fn set_ip_filters(mut self, filters: IpFilters<'static>) -> Self {
        self.ip_filters = filters;
        self
    }

    pub fn add_ip_filter(mut self, filter: IpFilter<'static>) -> Self {
        self.ip_filters.add(filter);
        self
    }

    pub fn add_ip_filter_fn<F>(mut self, filter: F) -> Self
    where
        F: Fn(&IpAddr, &IpAddr) -> bool + Send + Sync + 'static,
    {
        self.ip_filters.add_fn(filter);
        self
    }

    pub fn mtu(mut self, mtu: usize) -> Self {
        self.mtu = mtu;
        self
    }

    #[allow(clippy::type_complexity)]
    pub fn build(
        self,
    ) -> std::io::Result<(
        Stack,
        Option<Runner>,
        Option<UdpSocket>,
        Option<TcpListener>,
    )> {
        // A waiting UDP sender otherwise claims every freed permit before
        // smoltcp's synchronous try_reserve can run. Keep the total bound,
        // including the single-slot case where splitting is impossible.
        let udp_slots = if self.enable_tcp && self.enable_udp {
            self.stack_buffer_size / 2
        } else {
            0
        };
        let (stack_tx, stack_rx) = channel(self.stack_buffer_size - udp_slots);
        let (udp_stack_tx, udp_stack_rx) = if udp_slots > 0 {
            let (tx, rx) = channel(udp_slots);
            (tx, Some(rx))
        } else {
            (stack_tx.clone(), None)
        };

        let (udp_tx, udp_rx) = if self.enable_udp {
            let (udp_tx, udp_rx) = channel(self.udp_buffer_size);
            (Some(Ingress::new(udp_tx)), Some(udp_rx))
        } else {
            (None, None)
        };

        let (tcp_tx, tcp_rx) = if self.enable_tcp {
            let (tcp_tx, tcp_rx) = channel(self.tcp_buffer_size);
            (Some(Ingress::new(tcp_tx)), Some(tcp_rx))
        } else {
            (None, None)
        };

        // ICMP is handled by TCP's Interface.
        // smoltcp's interface will always send replies to EchoRequest
        if self.enable_icmp && !self.enable_tcp {
            use std::io::{Error, ErrorKind::InvalidInput};
            return Err(Error::new(InvalidInput, "ICMP requires TCP"));
        }
        let udp_socket = udp_rx.map(|udp_rx| UdpSocket::new(udp_rx, udp_stack_tx));

        let (tcp_runner, tcp_listener) = if let Some(tcp_rx) = tcp_rx {
            let (tcp_runner, tcp_listener) = TcpListener::new(
                tcp_rx,
                stack_tx,
                self.mtu,
                self.tcp_recv_buffer_size,
                self.tcp_send_buffer_size,
                self.tcp_socket_limit,
            )?;
            (Some(tcp_runner), Some(tcp_listener))
        } else {
            (None, None)
        };

        let stack = Stack {
            ip_filters: self.ip_filters,
            stack_rx: stream::select(Egress(Some(stack_rx)), Egress(udp_stack_rx)),
            ingress_batch_size: self.ingress_batch_size,
            udp_tx,
            tcp_tx,
            enable_icmp: self.enable_icmp,
        };

        Ok((stack, tcp_runner, udp_socket, tcp_listener))
    }
}

pub struct Stack {
    ip_filters: IpFilters<'static>,
    ingress_batch_size: usize,
    udp_tx: Option<Ingress>,
    tcp_tx: Option<Ingress>,
    enable_icmp: bool,
    stack_rx: stream::Select<Egress, Egress>,
}

struct Ingress {
    tx: PollSender<AnyIpPktFrame>,
    pending: VecDeque<AnyIpPktFrame>,
}

impl Ingress {
    fn new(tx: Sender<AnyIpPktFrame>) -> Self {
        Self {
            tx: PollSender::new(tx),
            pending: VecDeque::new(),
        }
    }

    fn push(&mut self, packet: AnyIpPktFrame) -> std::io::Result<()> {
        // Never bypass an earlier frame, even if a permit just became free.
        if self.pending.is_empty() {
            let tx = self
                .tx
                .get_ref()
                .ok_or_else(|| channel_closed_err("channel is closed"))?;
            match tx.try_send(packet) {
                Ok(()) => return Ok(()),
                Err(TrySendError::Closed(_)) => {
                    return Err(channel_closed_err("channel is closed"))
                }
                Err(TrySendError::Full(packet)) => self.pending.push_back(packet),
            }
        } else {
            self.pending.push_back(packet);
        }
        Ok(())
    }

    fn poll_drain(&mut self, cx: &mut Context<'_>) -> std::io::Result<usize> {
        while !self.pending.is_empty() {
            match self.tx.poll_reserve(cx) {
                Poll::Pending => break,
                Poll::Ready(Err(_)) => return Err(channel_closed_err("channel is closed")),
                Poll::Ready(Ok(())) => self
                    .tx
                    .send_item(self.pending.pop_front().unwrap())
                    .map_err(|_| channel_closed_err("channel is closed"))?,
            }
        }
        Ok(self.pending.len())
    }
}

impl Stack {
    fn poll_pending(&mut self, cx: &mut Context<'_>) -> std::io::Result<usize> {
        // Register both wakers, even if the first channel is blocked.
        let mut remaining = 0;
        for queue in [&mut self.tcp_tx, &mut self.udp_tx].into_iter().flatten() {
            remaining += queue.poll_drain(cx)?;
        }
        Ok(remaining)
    }
}

// stream::select polls both protocols round-robin and drains either survivor.
struct Egress(Option<Receiver<AnyIpPktFrame>>);

impl Stream for Egress {
    type Item = AnyIpPktFrame;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match &mut self.0 {
            Some(rx) => rx.poll_recv(cx),
            None => Poll::Ready(None),
        }
    }
}

impl Stream for Stack {
    type Item = std::io::Result<AnyIpPktFrame>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.stack_rx
            .poll_next_unpin(cx)
            .map(|packet| packet.map(Ok))
    }
}

// Send to stack.
impl Sink<AnyIpPktFrame> for Stack {
    type Error = std::io::Error;

    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        if self.poll_pending(cx)? >= self.ingress_batch_size {
            return Poll::Pending;
        }
        Poll::Ready(Ok(()))
    }

    fn start_send(mut self: Pin<&mut Self>, item: AnyIpPktFrame) -> Result<(), Self::Error> {
        if item.is_empty() {
            return Ok(());
        }

        use std::io::{Error, ErrorKind::InvalidInput};
        let packet = IpPacket::new_checked(item.as_slice())
            .map_err(|err| Error::new(InvalidInput, format!("invalid IP packet: {err}")))?;

        let src_ip = packet.src_addr();
        let dst_ip = packet.dst_addr();

        let addr_allowed = self.ip_filters.is_allowed(&src_ip, &dst_ip);
        if !addr_allowed {
            trace!("IP packet {src_ip} -> {dst_ip} (allowed? {addr_allowed}) throwing away",);
            return Ok(());
        }

        let protocol = packet.protocol();
        let queue = match protocol {
            IpProtocol::Tcp => self.tcp_tx.as_mut(),
            IpProtocol::Udp => self.udp_tx.as_mut(),
            IpProtocol::Icmp | IpProtocol::Icmpv6 if self.enable_icmp => self.tcp_tx.as_mut(),
            _ => None,
        };
        if let Some(queue) = queue {
            return queue.push(item);
        }
        debug!("tun IP packet ignored (protocol: {:?})", protocol);
        Ok(())
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        if self.poll_pending(cx)? == 0 {
            Poll::Ready(Ok(()))
        } else {
            Poll::Pending
        }
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        ready!(self.as_mut().poll_flush(cx))?;
        let (first, second) = self.stack_rx.get_mut();
        for rx in [&mut first.0, &mut second.0].into_iter().flatten() {
            rx.close();
        }
        Poll::Ready(Ok(()))
    }
}

fn channel_closed_err<E>(err: E) -> std::io::Error
where
    E: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    std::io::Error::new(std::io::ErrorKind::BrokenPipe, err)
}

#[cfg(test)]
mod tcp_window_tests {
    use super::*;

    // The configurable TCP window must (a) default to the historical ~320 KiB so
    // existing callers are behavior-identical, and (b) carry an override verbatim
    // into the builder fields that the socket-creation path
    // (`TcpListener::new` → `create` → `handle_packet`) reads. Those fields are
    // the only input to the per-socket `SocketBuffer` sizing, so asserting them
    // is asserting the window smoltcp will allocate.
    #[test]
    fn tcp_window_defaults_to_historical_and_threads_overrides() {
        let d = StackBuilder::default();
        assert_eq!(d.tcp_recv_buffer_size, 0x3FFF * 20);
        assert_eq!(d.tcp_send_buffer_size, 0x3FFF * 20);

        let b = StackBuilder::default()
            .tcp_recv_buffer_size(1 << 20)
            .tcp_send_buffer_size(2 << 20);
        assert_eq!(b.tcp_recv_buffer_size, 1 << 20);
        assert_eq!(b.tcp_send_buffer_size, 2 << 20);
        // The mpsc-depth knob is independent and must not be conflated.
        assert_eq!(b.tcp_buffer_size, 512);
    }
}
