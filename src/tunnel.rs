//! Authenticated transports and per-connection DATAGRAM demultiplexing.
use crate::{
    config::Node,
    identity,
    stats::Stats,
    wire::{self, Request, Stream, Target},
};
use anyhow::{Context, Result, bail, ensure};
use bytes::Bytes;
use lyris::fec::{Decoder, Encoder, Settings};
use quinn::{Connection, Endpoint};
use rustls::pki_types::ServerName;
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex as StdMutex, atomic::Ordering::Relaxed},
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    net::{TcpStream, UdpSocket},
    sync::{Mutex, mpsc},
    time::timeout,
};
pub const SETUP: Duration = Duration::from_secs(10);
pub const IDLE: Duration = Duration::from_secs(120);

pub fn check_protocol(c: &Connection) -> Result<()> {
    let handshake = c
        .handshake_data()
        .context("missing QUIC handshake")?
        .downcast::<quinn::crypto::rustls::HandshakeData>()
        .map_err(|_| anyhow::anyhow!("unsupported TLS provider"))?;
    ensure!(
        handshake.protocol.as_deref() == Some(identity::ALPN),
        "ALPN"
    );
    Ok(())
}

// Cap the aggregate payload retained in UDP queues, including simultaneous
// associations. Datagrams don't wait for permits. TCP-framed input backpressures.
static QUEUE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(16 * 1024 * 1024);
pub struct Queued {
    bytes: Bytes,
    _permit: tokio::sync::SemaphorePermit<'static>,
}
impl std::ops::Deref for Queued {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.bytes
    }
}
impl Queued {
    pub fn offer(tx: &mpsc::Sender<Self>, bytes: Bytes) -> bool {
        let Ok(permit) = QUEUE.try_acquire_many(bytes.len().max(64) as u32) else {
            return false;
        };
        tx.try_send(Self {
            bytes,
            _permit: permit,
        })
        .is_ok()
    }
}
pub struct Mux {
    stats: Arc<Stats>,
    pub conn: Connection,
    channels: StdMutex<HashMap<u64, mpsc::Sender<Queued>>>,
    tx: Mutex<Encoder>,
    _endpoint: Option<Endpoint>,
}
impl Drop for Mux {
    fn drop(&mut self) {
        self.conn.close(0u32.into(), b"drain");
    }
}
impl Mux {
    pub fn new(
        conn: Connection,
        settings: Settings,
        stats: Arc<Stats>,
        ep: Option<Endpoint>,
    ) -> Arc<Self> {
        let m = Arc::new(Self {
            conn: conn.clone(),
            stats: stats.clone(),
            channels: Default::default(),
            tx: Mutex::new(Encoder::new(settings)),
            _endpoint: ep,
        });
        let weak = Arc::downgrade(&m);
        tokio::spawn(async move {
            let mut decoder = Decoder::new();
            let mut sample = tokio::time::interval(Duration::from_secs(1));
            sample.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut last = conn.stats().path;
            loop {
                tokio::select! {
                    p = conn.read_datagram() => {
                        let Ok(packet) = p else { break };
                        let before = decoder.recovered();
                        let Ok(payloads) = decoder.decode(&packet) else { continue };
                        stats.recovered.fetch_add(decoder.recovered()-before, Relaxed);
                        let Some(m) = weak.upgrade() else { break };
                        let map = m.channels.lock().unwrap();
                        for data in payloads {
                            if data.len()<8 { continue }
                            let id=u64::from_be_bytes(data[..8].try_into().unwrap());
                            if let Some(tx)=map.get(&id) && !Queued::offer(tx,data.slice(8..)) {
                                stats.queue_drops.fetch_add(1, Relaxed);
                            }
                        }
                    }
                    _ = sample.tick() => {
                        let now=conn.stats().path;
                        let total=now.sent_packets.saturating_sub(last.sent_packets);
                        let lost=now.lost_packets.saturating_sub(last.lost_packets);
                        stats.lost_packets.fetch_add(lost,Relaxed);
                        let ms=now.rtt.as_millis() as u64;
                        stats.rtt_ms.store(ms,Relaxed);
                        if total>0 {
                            let Some(m)=weak.upgrade() else {break};
                            let congested=now.rtt>now.min_rtt.saturating_mul(2)
                                && now.congestion_events>last.congestion_events;
                            m.tx.lock().await.feedback((lost as f64/total as f64).min(1.),ms,congested);
                        }
                        last=now;
                    }
                }
            }
            if let Some(m) = weak.upgrade() {
                m.channels.lock().unwrap().clear();
            }
        });
        m
    }
    async fn stream(&self) -> Result<Stream> {
        let (send, recv) = self.conn.open_bi().await?;
        Ok(Box::new(tokio::io::join(recv, send)))
    }
    // Register before acknowledging. The first source can arrive immediately.
    pub async fn accept(
        self: &Arc<Self>,
        id: u64,
        stream: Stream,
        reply: &wire::Reply,
    ) -> Result<Packet> {
        let mut packet = self.associate(id, stream)?;
        if let Packet::Quic(a) = &mut packet {
            wire::send(&mut a.stream, reply).await?;
        }
        Ok(packet)
    }
    pub fn associate(self: &Arc<Self>, id: u64, stream: Stream) -> Result<Packet> {
        let (tx, rx) = mpsc::channel(32);
        {
            let mut map = self.channels.lock().unwrap();
            ensure!(
                map.len() < 512 && !map.contains_key(&id),
                "invalid association"
            );
            map.insert(id, tx);
        }
        Ok(Packet::Quic(Association {
            mux: self.clone(),
            stream,
            id,
            rx,
        }))
    }
    async fn send(&self, id: u64, data: &[u8]) -> Result<()> {
        let mtu = self
            .conn
            .max_datagram_size()
            .context("datagrams unavailable")?
            .min(2048);
        let mut buf = Vec::with_capacity(8 + data.len());
        buf.extend(id.to_be_bytes());
        buf.extend(data);
        let packets = self.tx.lock().await.encode(&buf, mtu)?;
        for packet in packets {
            if packet.first() == Some(&2) && self.conn.datagram_send_buffer_space() < packet.len() {
                continue;
            }
            if let Ok(result) = timeout(
                Duration::from_millis(100),
                self.conn.send_datagram_wait(packet),
            )
            .await
            {
                result?
            } else {
                self.stats.send_drops.fetch_add(1, Relaxed);
                break;
            }
        }
        Ok(())
    }
}
pub struct Association {
    mux: Arc<Mux>,
    stream: Stream,
    id: u64,
    rx: mpsc::Receiver<Queued>,
}
impl Drop for Association {
    fn drop(&mut self) {
        self.mux.channels.lock().unwrap().remove(&self.id);
    }
}
pub enum Packet {
    Quic(Association),
    Direct(UdpSocket),
    Framed {
        out: tokio::io::WriteHalf<Stream>,
        rx: mpsc::Receiver<Queued>,
        reader: tokio::task::JoinHandle<()>,
    },
    Socks {
        socket: UdpSocket,
        prefix: Vec<u8>,
        control: TcpStream,
    },
}
impl Drop for Packet {
    fn drop(&mut self) {
        if let Self::Framed { reader, .. } = self {
            reader.abort()
        }
    }
}
impl Packet {
    pub fn framed(s: Stream) -> Self {
        let (mut r, out) = tokio::io::split(s);
        let (tx, rx) = mpsc::channel(16);
        let reader = tokio::spawn(async move {
            while let Ok(data) = wire::read(&mut r, 65507).await {
                let Ok(permit) = QUEUE.acquire_many(data.len().max(64) as u32).await else {
                    break;
                };
                if tx
                    .send(Queued {
                        bytes: data.into(),
                        _permit: permit,
                    })
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        Self::Framed { out, rx, reader }
    }
    pub async fn direct(addr: SocketAddr) -> Result<Self> {
        let socket = UdpSocket::bind(if addr.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        })
        .await?;
        socket.connect(addr).await?;
        Ok(Self::Direct(socket))
    }
    pub async fn send(&mut self, b: &[u8]) -> Result<()> {
        ensure!(b.len() <= 65507, "UDP payload too large");
        match self {
            Self::Direct(s) => {
                s.send(b).await?;
            }
            Self::Quic(a) => a.mux.send(a.id, b).await?,
            Self::Framed { out, .. } => wire::write(out, b).await?,
            Self::Socks { socket, prefix, .. } => {
                let mut d = prefix.clone();
                d.extend(b);
                socket.send(&d).await?;
            }
        }
        Ok(())
    }
    pub async fn recv(&mut self, buf: &mut [u8]) -> Result<usize> {
        let msg=match self{
 Self::Quic(a)=>tokio::select!{v=a.rx.recv()=>v,_=a.stream.read_u8()=>bail!("association ended")},
 Self::Framed{rx,..}=>rx.recv().await,
 Self::Direct(s)=>return Ok(s.recv(buf).await?),
 Self::Socks{socket,control,..}=>{
 let n=tokio::select!{n=socket.recv(buf)=>n?,_=control.read_u8()=>bail!("SOCKS closed")};
 ensure!(n>=4&&buf[..3]==[0,0,0],"invalid SOCKS datagram");
 let mut slice=&buf[3..n];let _=Target::read(&mut slice).await?;let size=slice.len();buf.copy_within(n-size..n,0);return Ok(size);
 }
 }.context("association closed")?;
        ensure!(msg.len() <= buf.len(), "UDP overflow");
        buf[..msg.len()].copy_from_slice(&msg);
        Ok(msg.len())
    }
}

pub struct Peer {
    pub node: Node,
    settings: Settings,
    stats: Arc<Stats>,
    conn: Mutex<Option<Arc<Mux>>>,
    tls: Arc<rustls::ClientConfig>,
}
impl Peer {
    pub fn new(node: Node, settings: Settings, stats: Arc<Stats>) -> Result<Self> {
        ensure!(
            matches!(node.transport.as_str(), "tcp" | "quic" | "auto"),
            "unsupported transport"
        );
        ServerName::try_from(node.server_name.clone())?;
        let tls = identity::client_tls(&node.ca, Some(&node))?;
        Ok(Self {
            node,
            settings,
            stats,
            conn: Mutex::new(None),
            tls: Arc::new(tls),
        })
    }
    async fn connect(&self) -> Result<Arc<Mux>> {
        let mut lock = self.conn.lock().await;
        if let Some(c) = lock.as_ref().filter(|m| m.conn.close_reason().is_none()) {
            return Ok(c.clone());
        }
        let addrs = tokio::net::lookup_host(&self.node.addr)
            .await?
            .take(4)
            .collect::<Vec<_>>();
        for addr in addrs {
            let Ok(mut ep) = Endpoint::client(
                if addr.is_ipv4() {
                    "0.0.0.0:0"
                } else {
                    "[::]:0"
                }
                .parse()?,
            ) else {
                continue;
            };
            let config = quinn::crypto::rustls::QuicClientConfig::try_from(self.tls.clone())?;
            let mut qc = quinn::ClientConfig::new(Arc::new(config));
            let mut t = quinn::TransportConfig::default();
            self.settings.apply(&mut t);
            qc.transport_config(Arc::new(t));
            ep.set_default_client_config(qc);
            let result = timeout(
                Duration::from_secs(2),
                ep.connect(addr, &self.node.server_name)?,
            )
            .await;
            let conn = match result {
                Ok(Ok(c)) => c,
                Ok(Err(quinn::ConnectionError::TimedOut)) | Err(_) => continue,
                Ok(Err(e)) => return Err(e.into()),
            };
            check_protocol(&conn)?;
            let mux = Mux::new(conn, self.settings.clone(), self.stats.clone(), Some(ep));
            let mut h = mux.stream().await?;
            let hello = wire::request(
                &mut h,
                Request::Hello {
                    version: 1,
                    datagram: true,
                },
            )
            .await?;
            ensure!(hello.datagram, "missing datagram support");
            self.stats
                .rtt_ms
                .store(mux.conn.rtt().as_millis() as u64, Relaxed);
            *lock = Some(mux.clone());
            return Ok(mux);
        }
        Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "QUIC path unavailable").into())
    }
    pub async fn changed(&self) {
        let mut lock = self.conn.lock().await;
        if let Some(c) = lock.as_ref() {
            let addr = if c.conn.remote_address().is_ipv4() {
                "0.0.0.0:0"
            } else {
                "[::]:0"
            };
            if let Some(ep) = &c._endpoint
                && let Ok(socket) = std::net::UdpSocket::bind(addr)
                && socket.set_nonblocking(true).is_ok()
                && ep.rebind(socket).is_ok()
                && matches!(
                    timeout(Duration::from_secs(3), async {
                        let mut s = c.stream().await?;
                        wire::request(
                            &mut s,
                            Request::Hello {
                                version: 1,
                                datagram: true,
                            },
                        )
                        .await
                    })
                    .await,
                    Ok(Ok(wire::Reply { datagram: true, .. }))
                )
            {
                return;
            }
            c.conn.close(0u32.into(), b"network change");
            *lock = None;
        }
    }
    async fn open(&self) -> Result<(Stream, Option<Arc<Mux>>)> {
        if self.node.transport != "tcp" {
            match self.connect().await {
                Ok(m) => return Ok((m.stream().await?, Some(m))),
                Err(e)
                    if self.node.transport == "auto"
                        && e.downcast_ref::<std::io::Error>()
                            .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut) => {}
                Err(e) => return Err(e),
            }
        }
        let tcp = TcpStream::connect(&self.node.addr).await?;
        tcp.set_nodelay(true)?;
        let tls = tokio_rustls::TlsConnector::from(self.tls.clone())
            .connect(ServerName::try_from(self.node.server_name.clone())?, tcp)
            .await?;
        ensure!(
            tls.get_ref().1.alpn_protocol() == Some(identity::ALPN),
            "ALPN"
        );
        let mut s: Stream = Box::new(tls);
        let hello = wire::request(
            &mut s,
            Request::Hello {
                version: 1,
                datagram: false,
            },
        )
        .await?;
        ensure!(!hello.datagram, "bad TCP HELLO");
        Ok((s, None))
    }
    pub async fn probe(&self) -> Result<()> {
        let _ = self.open().await?;
        Ok(())
    }
    pub async fn tcp(&self, target: Target, hops: u8) -> Result<Stream> {
        let (mut s, _) = self.open().await?;
        wire::request(&mut s, Request::Tcp { target, hops }).await?;
        Ok(s)
    }
    pub async fn udp(&self, target: Target, hops: u8) -> Result<Packet> {
        let (mut s, mux) = self.open().await?;
        let id = rand::random();
        wire::request(&mut s, Request::Udp { target, id, hops }).await?;
        if let Some(m) = mux {
            m.associate(id, s)
        } else {
            Ok(Packet::framed(s))
        }
    }
    pub async fn dns(&self, data: &[u8], hops: u8) -> Result<Vec<u8>> {
        let (mut s, _) = self.open().await?;
        wire::request(&mut s, Request::Dns { hops }).await?;
        wire::write(&mut s, data).await?;
        wire::read(&mut s, 65535).await
    }
}
pub async fn enroll(uri: &str) -> Result<Node> {
    let invite: identity::Invite = serde_json::from_slice(&identity::decode(
        uri.strip_prefix("lyris://enroll/")
            .context("invalid invite")?,
    )?)?;
    let tcp = TcpStream::connect(&invite.addr).await?;
    let tls = identity::client_tls(&invite.ca, None)?;
    let mut conn = tokio_rustls::TlsConnector::from(Arc::new(tls))
        .connect(ServerName::try_from(invite.server_name.clone())?, tcp)
        .await?;
    ensure!(
        conn.get_ref().1.alpn_protocol() == Some(identity::ENROLL),
        "ALPN"
    );
    wire::write(&mut conn, invite.token.as_bytes()).await?;
    let n: Node = serde_json::from_slice(&wire::read(&mut conn, 8192).await?)?;
    ensure!(
        n.ca == invite.ca
            && n.addr == invite.addr
            && n.server_name == invite.server_name
            && n.name == invite.name,
        "enrollment mismatch"
    );
    identity::client_tls(&n.ca, Some(&n))?;
    Ok(n)
}
