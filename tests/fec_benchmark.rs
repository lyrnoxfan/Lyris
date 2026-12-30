//! Opt-in loopback measurements. See benchmarks/README.md.
#![cfg(target_os = "linux")]

use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use lyris::fec::{Congestion, Custom, Decoder, Encoder, Mode, Settings};
use quinn::{ClientConfig, Connection, Endpoint, ServerConfig, TransportConfig};
use rand::{Rng, SeedableRng, rngs::StdRng};
use rustls::{
    RootCertStore,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
};
use serde_json::{Value, json};
use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::UdpSocket,
    task::JoinHandle,
    time::{Instant, sleep_until, timeout},
};

const SAMPLES: usize = 1000;
const PAYLOAD: usize = 1000;
const PROBE_INTERVAL: Duration = Duration::from_millis(2);
const BLACKOUT: usize = 100;
const PROBES: usize = 300;
const LOOPBACK: &str = "127.0.0.1:0";

#[derive(Clone, Copy)]
struct Link {
    id: char,
    rtt: u64,
    loss: f64,
}

#[derive(Default)]
struct Counter {
    // Counts only measured sender-to-receiver UDP traffic, including QUIC control.
    measure: bool,
    suspended: bool,
    datagrams: usize,
    bytes: usize,
    dropped: usize,
    blackout_drops: usize,
}

struct Relay {
    addr: SocketAddr,
    counter: Arc<Mutex<Counter>>,
    run: JoinHandle<Result<()>>,
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.run.abort();
    }
}

impl Relay {
    async fn start(
        sender: SocketAddr,
        receiver: SocketAddr,
        link: Link,
        seed: u64,
    ) -> Result<Self> {
        let socket = UdpSocket::bind(LOOPBACK).await?;
        let addr = socket.local_addr()?;
        let counter = Arc::new(Mutex::new(Counter::default()));
        let state = counter.clone();
        let run = tokio::spawn(async move {
            let mut random = [
                StdRng::seed_from_u64(seed),
                StdRng::seed_from_u64(seed.wrapping_add(1)),
            ];
            let mut turn = [10usize; 2];
            let mut q: BinaryHeap<Reverse<(Instant, SocketAddr, Vec<u8>)>> = BinaryHeap::new();
            let mut packet = vec![0u8; 65536];
            loop {
                while q.peek().is_some_and(|item| (item.0).0 <= Instant::now()) {
                    let Reverse((_, peer, data)) = q.pop().unwrap();
                    socket.send_to(&data, peer).await?;
                }
                let next = q.peek().map_or_else(
                    || Instant::now() + Duration::from_secs(5),
                    |item| (item.0).0,
                );
                tokio::select! {
                    _ = sleep_until(next) => {},
                    incoming = socket.recv_from(&mut packet) => {
                        let (n, from) = incoming?;
                        let (lane, to) = if from == sender {
                            (0, receiver)
                        } else if from == receiver {
                            (1, sender)
                        } else {
                            continue;
                        };
                        let mut stats = state.lock().unwrap();
                        if stats.suspended {
                            stats.blackout_drops += 1;
                            continue;
                        }
                        let track = lane == 0 && stats.measure;
                        if track {
                            stats.datagrams += 1;
                            stats.bytes += n;
                        }
                        let rng = &mut random[lane];
                        turn[lane] += 1;
                        let burst = link.id == 'F';
                        let drop = if burst {
                            turn[lane] % 30 < 3
                        } else {
                            rng.random_bool(link.loss)
                        };
                        if drop {
                            if track {
                                stats.dropped += 1;
                            }
                            continue;
                        }
                        let jitter = if burst {
                            rng.random_range(-25_000_i64..=25_000)
                        } else {
                            0
                        };
                        let delay = Duration::from_micros((link.rtt as i64 * 500 + jitter) as u64);
                        ensure!(q.len() < 4096, "relay queue overflow");
                        q.push(Reverse((Instant::now() + delay, to, packet[..n].to_vec())));
                    }
                }
            }
        });
        Ok(Self { addr, counter, run })
    }
}

enum Path {
    Udp {
        client: UdpSocket,
        server: UdpSocket,
    },
    Quic {
        _endpoints: (Endpoint, Endpoint),
        client: Connection,
        server: Connection,
        encoder: Box<Encoder>,
        last_sample: (u64, u64, u64, Instant),
    },
}

fn endpoints(settings: &Settings) -> Result<(Endpoint, Endpoint)> {
    let mut transport = TransportConfig::default();
    settings.apply(&mut transport);
    let transport = Arc::new(transport);
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])?;
    let der = CertificateDer::from(cert.cert);
    let mut store = RootCertStore::empty();
    store.add(der.clone())?;
    let mut client_cfg = ClientConfig::with_root_certificates(Arc::new(store))?;
    client_cfg.transport_config(transport.clone());
    let mut server_cfg = ServerConfig::with_single_cert(
        vec![der],
        PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der()).into(),
    )?;
    server_cfg.transport_config(transport);
    let mut client = Endpoint::client(LOOPBACK.parse()?)?;
    client.set_default_client_config(client_cfg);
    let server = Endpoint::server(server_cfg, LOOPBACK.parse()?)?;
    Ok((client, server))
}

impl Path {
    async fn open(
        link: Link,
        seed: u64,
        settings: Option<Settings>,
    ) -> Result<(Self, Relay, Option<f64>)> {
        if let Some(s) = settings {
            let (client, server) = endpoints(&s)?;
            let relay =
                Relay::start(client.local_addr()?, server.local_addr()?, link, seed).await?;
            let start = Instant::now();
            let (tx, rx) = tokio::try_join!(
                async { Ok::<_, anyhow::Error>(client.connect(relay.addr, "localhost")?.await?) },
                async { Ok::<_, anyhow::Error>(server.accept().await.context("listener")?.await?) },
            )?;
            let handshake = ms(start.elapsed());
            let path = tx.stats().path;
            Ok((
                Self::Quic {
                    _endpoints: (client, server),
                    client: tx,
                    server: rx,
                    encoder: Box::new(Encoder::new(s)),
                    last_sample: (
                        path.sent_packets,
                        path.lost_packets,
                        path.congestion_events,
                        Instant::now(),
                    ),
                },
                relay,
                Some(handshake),
            ))
        } else {
            let client = UdpSocket::bind(LOOPBACK).await?;
            let server = UdpSocket::bind(LOOPBACK).await?;
            let relay =
                Relay::start(client.local_addr()?, server.local_addr()?, link, seed).await?;
            client.connect(relay.addr).await?;
            server.connect(relay.addr).await?;
            Ok((Self::Udp { client, server }, relay, None))
        }
    }

    async fn send(&mut self, seq: usize) -> Result<()> {
        let payload = sample(seq);
        match self {
            Self::Udp { client, .. } => {
                client.send(&payload).await?;
            }
            Self::Quic {
                client,
                encoder,
                last_sample,
                ..
            } => {
                if last_sample.3.elapsed() >= Duration::from_secs(1) {
                    let stats = client.stats().path;
                    let sent = stats.sent_packets.saturating_sub(last_sample.0);
                    let lost = stats.lost_packets.saturating_sub(last_sample.1);
                    if sent != 0 {
                        let pressure = stats.rtt > stats.min_rtt.saturating_mul(2)
                            && stats.congestion_events > last_sample.2;
                        encoder.feedback(
                            lost as f64 / sent as f64,
                            stats.rtt.as_millis() as u64,
                            pressure,
                        );
                        *last_sample = (
                            stats.sent_packets,
                            stats.lost_packets,
                            stats.congestion_events,
                            Instant::now(),
                        );
                    }
                }
                for frame in encoder.encode_for(client, &payload)? {
                    if frame[0] == 2 && !encoder.admit_repair(client, frame.len()) {
                        continue;
                    }
                    // Preserve the fixed offered load even if a sender queue fills.
                    client.send_datagram(frame)?;
                }
            }
        }
        Ok(())
    }

    async fn receive(&self) -> Result<Bytes> {
        Ok(match self {
            Self::Udp { server, .. } => {
                let mut buf = [0u8; PAYLOAD + 1];
                let n = server.recv(&mut buf).await?;
                Bytes::copy_from_slice(&buf[..n])
            }
            Self::Quic { server, .. } => server.read_datagram().await?,
        })
    }
}

fn sample(i: usize) -> [u8; PAYLOAD] {
    let mut x = [(i % 251) as u8; PAYLOAD];
    x[..4].copy_from_slice(&(i as u32).to_be_bytes());
    x
}

#[derive(Default)]
struct Observed {
    decoder: Decoder,
    delivered: Vec<Option<Instant>>,
    physical: Vec<bool>,
}

impl Observed {
    fn record(&mut self, frame: Bytes, protected: bool) -> Result<()> {
        let packets = if protected {
            if frame[0] != 2 {
                let offset = if frame[0] == 0 { 1 } else { 12 };
                let id = u64::from_be_bytes(frame[offset..offset + 8].try_into()?) as usize;
                if (1..=SAMPLES).contains(&id) {
                    self.physical[id - 1] = true;
                }
            }
            self.decoder.decode(&frame)?
        } else {
            vec![frame]
        };
        for pkt in packets {
            ensure!(pkt.len() == PAYLOAD, "invalid payload size");
            let seq = u32::from_be_bytes(pkt[..4].try_into()?) as usize;
            ensure!(
                seq < self.delivered.len() && pkt.as_ref() == sample(seq),
                "corrupt payload"
            );
            ensure!(
                self.delivered[seq].replace(Instant::now()).is_none(),
                "duplicate application delivery"
            );
            if !protected && seq < SAMPLES {
                self.physical[seq] = true;
            }
        }
        Ok(())
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn resources() -> Result<(f64, u64)> {
    // Current-thread Tokio runtime. Linux schedstat counts this thread's CPU ns.
    let cpu = std::fs::read_to_string("/proc/thread-self/schedstat")?;
    let ns = cpu
        .split_whitespace()
        .next()
        .context("CPU time")?
        .parse::<u64>()?;
    let status = std::fs::read_to_string("/proc/self/status")?;
    let rss = status
        .lines()
        .find(|line| line.starts_with("VmRSS:"))
        .and_then(|line| line.split_whitespace().nth(1))
        .context("RSS")?
        .parse::<u64>()?;
    Ok((ns as f64 / 1e6, rss))
}

async fn run(
    link: Link,
    seed: u64,
    interval: Duration,
    settings: Option<Settings>,
) -> Result<Value> {
    let protected = settings.is_some();
    let (mut path, relay, handshake) = Path::open(link, seed, settings.clone()).await?;
    let mut seen = Observed {
        delivered: vec![None; SAMPLES + BLACKOUT + PROBES],
        physical: vec![false; SAMPLES],
        ..Default::default()
    };
    let mut injected = vec![];
    relay.counter.lock().unwrap().measure = true;
    let (cpu_start, _) = resources()?;
    let start = Instant::now();
    let end = start + interval * SAMPLES as u32;
    let drain = end + Duration::from_millis(600);
    let mut i = 0;
    loop {
        let next = if i < SAMPLES {
            start + interval * i as u32
        } else {
            drain
        };
        tokio::select! {
            _ = sleep_until(next) => {
                if i == SAMPLES { break; }
                injected.push(Instant::now());
                path.send(i).await?;
                i += 1;
            },
            recv = path.receive() => seen.record(recv?, protected)?,
        }
    }
    let (cpu_end, rss) = resources()?;
    let elapsed = ms(start.elapsed());
    let mut delays = vec![];
    let mut first = f64::INFINITY;
    let mut last = end;
    let mut saved = 0;
    let missing = seen.physical.iter().filter(|&&v| !v).count();
    for (i, t) in seen.delivered[..SAMPLES].iter().enumerate() {
        if let Some(arrived) = t {
            delays.push(ms(*arrived - injected[i]));
            first = first.min(ms(*arrived - start));
            last = last.max(*arrived);
            if !seen.physical[i] {
                saved += 1;
            }
        }
    }
    ensure!(!delays.is_empty(), "no application delivery");
    delays.sort_by(f64::total_cmp);
    let percentile = |p: usize| delays[(delays.len() * p).div_ceil(100) - 1];
    let (repair_bytes, repair_packets, rtt, quinn_lost) = match &path {
        Path::Udp { .. } => (0, 0, None, None),
        Path::Quic {
            client, encoder, ..
        } => {
            let stats = client.stats().path;
            (
                encoder.repair_bytes(),
                encoder.repairs_sent(),
                Some(ms(stats.rtt)),
                Some(stats.lost_packets),
            )
        }
    };
    let (source_drops, skipped_repairs) = match &path {
        Path::Udp { .. } => (0, 0),
        Path::Quic { encoder, .. } => encoder.queue_drops(),
    };
    let rebuilt = seen.decoder.recovered();
    let limited = seen.decoder.limited();
    {
        let mut counter = relay.counter.lock().unwrap();
        counter.measure = false;
        counter.suspended = true;
    }
    let outage = Instant::now();
    let mut resumed = None;
    let mut i = 0;
    let deadline = outage + Duration::from_secs(2);
    loop {
        let next = if i < BLACKOUT + PROBES {
            outage + PROBE_INTERVAL * i as u32
        } else {
            deadline
        };
        tokio::select! {
            _ = sleep_until(next) => {
                if i == BLACKOUT + PROBES { break; }
                if i == BLACKOUT {
                    relay.counter.lock().unwrap().suspended = false;
                    resumed = Some(Instant::now());
                }
                path.send(SAMPLES + i).await?;
                i += 1;
            },
            recv = path.receive() => {
                seen.record(recv?, protected)?;
                if seen.delivered[SAMPLES + BLACKOUT..].iter().any(Option::is_some) { break; }
            },
        }
    }
    let resumed = resumed.context("failed to end outage")?;
    let recovery = seen.delivered[SAMPLES + BLACKOUT..]
        .iter()
        .flatten()
        .min()
        .map(|&t| ms(t - resumed));
    ensure!(!relay.run.is_finished(), "relay exited early");
    let counter = relay.counter.lock().unwrap();
    let goodput = delays.len() as f64 * PAYLOAD as f64 * 8.0 / (last - start).as_secs_f64() / 1e6;
    Ok(json!({
        "interval_ms":interval.as_millis(),"profile":link.id,"target_rtt_ms":link.rtt,"target_loss":link.loss,"seed":seed,
        "config":settings,"sent":SAMPLES,"received":delays.len(),"handshake_ms":handshake,
        "first_ms":first,"p50_ms":percentile(50),"p95_ms":percentile(95),"p99_ms":percentile(99),
        "goodput_mbps":goodput,"forward_datagrams":counter.datagrams,"forward_bytes":counter.bytes,
        "forward_dropped":counter.dropped,"physical_sources_missing":missing,"repaired_missing":saved,
        "reconstructed_symbols":rebuilt,"limited":limited,"repair_bytes_generated":repair_bytes,
        "source_queue_drops":source_drops,"skipped_repairs":skipped_repairs,"repair_packets_generated":repair_packets,"quinn_lost_packets":quinn_lost,"quinn_rtt_ms":rtt,
        "cpu_ms":cpu_end-cpu_start,"cpu_wall_ms":elapsed,"rss_kib":rss,"recovery_ms":recovery,
        "suspended_ms":ms(resumed-outage),"outage_drops":counter.blackout_drops
    }))
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "opt-in Linux loopback network experiment, approximately four minutes"]
async fn loopback_matrix() -> Result<()> {
    let spacing: u64 = std::env::var("LYRIS_INTERVAL_MS")
        .unwrap_or_else(|_| "2".into())
        .parse()?;
    ensure!((1..=50).contains(&spacing), "interval must be 1 to 50 ms");
    let interval = Duration::from_millis(spacing);
    let filter = std::env::var("LYRIS_PROFILES").unwrap_or_else(|_| "ABCDEF".into());
    let seed: u64 = std::env::var("LYRIS_SEED")
        .unwrap_or_else(|_| "41001".into())
        .parse()?;
    ensure!(
        !filter.is_empty() && filter.chars().all(|id| "ABCDEF".contains(id)),
        "profiles must be a subset of ABCDEF"
    );
    for (id, rtt, loss) in [
        ('A', 5, 0.),
        ('B', 30, 0.001),
        ('C', 80, 0.01),
        ('D', 150, 0.03),
        ('E', 200, 0.05),
        ('F', 300, 0.1),
    ] {
        if !filter.contains(id) {
            continue;
        }
        let link = Link { id, rtt, loss };
        let mut matrix = vec![None];
        for cc in [Congestion::Cubic, Congestion::NewReno, Congestion::Bbr] {
            for mode in [Mode::Off, Mode::Fixed, Mode::Adaptive] {
                matrix.push(Some(Settings::new(
                    "custom",
                    Some(Custom {
                        mode,
                        cc,
                        ..Default::default()
                    }),
                )?));
            }
        }
        for s in matrix {
            let row = timeout(
                Duration::from_secs(25) + interval * SAMPLES as u32,
                run(link, seed, interval, s),
            )
            .await??;
            println!("LYRIS_METRIC {row}");
        }
    }
    Ok(())
}
