use super::{
    Codec, FRAGMENT_HEADER, GROUP_HEADER, MAX_MESSAGE, MAX_PACKET, Mode, RAW, REPAIR, SOURCE,
    Settings,
};
use anyhow::{Result, ensure};
use bytes::{BufMut, Bytes, BytesMut};
use std::time::{Duration, Instant};

const GROUP_SPAN: Duration = Duration::from_millis(200);

struct Group {
    opened: Instant,
    limit: usize,
    sources: Vec<Vec<u8>>,
    p: u8,
}

pub struct Encoder {
    settings: Settings,
    message: u64,
    group: u64,
    pending: Option<Group>,
    codec: Codec,
    loss: f64,
    parity: u8,
    repairs: u64,
    repair_bytes: u64,
    queue_target: usize,
    sampled: Option<Instant>,
    source_drops: u64,
    skipped_repairs: u64,
}

impl Encoder {
    pub fn new(settings: Settings) -> Self {
        let parity = if settings.mode == Mode::Fixed {
            settings.parity_shards
        } else {
            0
        };
        Self {
            settings,
            message: 0,
            group: 0,
            pending: None,
            codec: Codec::default(),
            loss: 0.0,
            parity,
            repairs: 0,
            repair_bytes: 0,
            queue_target: 0,
            sampled: None,
            source_drops: 0,
            skipped_repairs: 0,
        }
    }

    /// Supply interval loss (pre-recovery, fraction), RTT, and queue pressure.
    /// A new path should start with fresh samples, never replay old application data.
    pub fn feedback(&mut self, loss: f64, rtt_ms: u64, congested: bool) {
        if self.settings.mode != Mode::Adaptive {
            return;
        }
        if congested || !loss.is_finite() {
            self.loss = 0.0;
            self.parity = 0;
            self.pending = None;
            return;
        }
        // React faster to a deteriorating path. Hysteresis prevents repeated
        // transitions around the activation threshold.
        let sample = loss.clamp(0.0, 1.0);
        let alpha = if sample > self.loss { 0.65 } else { 0.25 };
        self.loss += alpha * (sample - self.loss);
        let threshold = if self.parity == 0 { 0.005 } else { 0.0025 };
        let new_parity = if self.loss < threshold {
            0
        } else {
            let rtt_weight = 1.5 + (rtt_ms.min(300) as f64 / 300.0);
            let needed = (self.loss * rtt_weight * f64::from(self.settings.data_shards)).ceil();
            (needed as u8).clamp(1, self.settings.parity_shards)
        };
        if new_parity == 0 {
            self.pending = None;
        }
        self.parity = new_parity;
    }

    pub fn repairs_sent(&self) -> u64 {
        self.repairs
    }

    pub fn repair_bytes(&self) -> u64 {
        self.repair_bytes
    }

    // Keep queued unreliable data near 60 ms of the current congestion window.
    // The floor permits short bursts. Quinn remains the only packet scheduler.
    fn target(window: u64, rtt: Duration, capacity: usize) -> usize {
        let estimated = u128::from(window) * 60_000 / rtt.as_micros().max(1_000);
        // On short paths the first flight and scheduler bursts can exceed
        // the bandwidth estimate even with zero loss. Allow a bounded burst.
        let floor = if rtt <= Duration::from_millis(60) {
            capacity.min(64 * 1024)
        } else {
            4096
        };
        estimated.clamp(floor as u128, capacity as u128) as usize
    }

    pub fn queue_drops(&self) -> (u64, u64) {
        (self.source_drops, self.skipped_repairs)
    }

    pub fn encode_for(&mut self, conn: &quinn::Connection, data: &[u8]) -> Result<Vec<Bytes>> {
        let mtu = conn
            .max_datagram_size()
            .ok_or_else(|| anyhow::anyhow!("datagrams unavailable"))?;
        let capacity = usize::from(self.settings.datagram_buffer_kib) << 10;
        if self
            .sampled
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(50))
        {
            let stats = conn.stats().path;
            self.queue_target = Self::target(stats.cwnd, stats.rtt, capacity);
            self.sampled = Some(Instant::now());
        }
        if capacity.saturating_sub(conn.datagram_send_buffer_space()) >= self.queue_target {
            // Never create source shards for a rejected message. Advance the ID
            // so local skips can be distinguished from erasures in diagnostics.
            self.message = self
                .message
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("message ID exhausted"))?;
            self.source_drops = self.source_drops.saturating_add(1);
            self.feedback(0., 0, true);
            return Ok(Vec::new());
        }
        self.encode(data, mtu)
    }

    pub fn admit_repair(&mut self, conn: &quinn::Connection, bytes: usize) -> bool {
        let capacity = usize::from(self.settings.datagram_buffer_kib) << 10;
        let space = conn.datagram_send_buffer_space();
        if bytes > space || capacity.saturating_sub(space) + bytes > self.queue_target / 2 {
            self.skipped_repairs = self.skipped_repairs.saturating_add(1);
            return false;
        }
        true
    }

    /// max_size is QUIC's *application* datagram limit, after transport overhead.
    /// All returned packets, including parity, must use the same QUIC connection.
    pub fn encode(&mut self, data: &[u8], max_size: usize) -> Result<Vec<Bytes>> {
        self.encode_at(data, max_size, Instant::now())
    }

    fn encode_at(&mut self, data: &[u8], max_size: usize, now: Instant) -> Result<Vec<Bytes>> {
        ensure!(data.len() <= MAX_MESSAGE, "UDP message exceeds 65535 bytes");
        let limit = max_size.min(MAX_PACKET);
        let header = if self.parity == 0 { 1 } else { GROUP_HEADER };
        ensure!(
            limit > header + FRAGMENT_HEADER,
            "QUIC datagram budget too small"
        );
        let capacity = limit - header - FRAGMENT_HEADER;
        let count = data.len().div_ceil(capacity).max(1);
        ensure!(count <= 255, "too many datagram fragments");
        self.message = self
            .message
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("message ID exhausted"))?;
        if self
            .pending
            .as_ref()
            .is_some_and(|g| now.duration_since(g.opened) > GROUP_SPAN || limit < g.limit)
        {
            self.pending = None;
        }
        let mut out = Vec::with_capacity(count);
        for index in 0..count {
            let offset = index * capacity;
            let part = &data[offset..data.len().min(offset + capacity)];
            let mut frame = BytesMut::with_capacity(header + FRAGMENT_HEADER + part.len());
            if self.parity == 0 {
                frame.put_u8(RAW);
            } else {
                if self.pending.is_none() {
                    self.group = self
                        .group
                        .checked_add(1)
                        .ok_or_else(|| anyhow::anyhow!("group ID exhausted"))?;
                    self.pending = Some(Group {
                        opened: now,
                        limit,
                        sources: Vec::with_capacity(usize::from(self.settings.data_shards)),
                        p: self.parity,
                    });
                }
                let g = self.pending.as_mut().expect("opened FEC group");
                g.limit = limit;
                frame.put_u8(SOURCE);
                frame.put_u64(self.group);
                frame.put_u8(self.settings.data_shards);
                frame.put_u8(g.p);
                frame.put_u8(g.sources.len() as u8);
            }
            frame.put_u64(self.message);
            frame.put_u8(index as u8);
            frame.put_u8(count as u8);
            frame.put_u16(part.len() as u16);
            frame.put_slice(part);
            let frame = frame.freeze();
            if let Some(g) = self.pending.as_mut() {
                g.sources.push(frame[GROUP_HEADER..].to_vec());
            }
            out.push(frame);
            if self
                .pending
                .as_ref()
                .is_some_and(|g| g.sources.len() == usize::from(self.settings.data_shards))
            {
                self.seal(&mut out)?;
            }
        }
        Ok(out)
    }

    fn seal(&mut self, out: &mut Vec<Bytes>) -> Result<()> {
        let Some(mut g) = self.pending.take() else {
            return Ok(());
        };
        let k = g.sources.len();
        let width = g.sources.iter().map(Vec::len).max().unwrap_or_default();
        let source_bytes: usize = g.sources.iter().map(|s| s.len() + GROUP_HEADER).sum();
        // Charge the actual wire length of padded repairs. Never round a partial
        // allowance up to one packet. A very uneven group may send no parity.
        let budget = source_bytes * usize::from(self.settings.max_extra_percent) / 100;
        let allowed = (budget / (width + GROUP_HEADER)).min(usize::from(g.p));
        if allowed == 0 {
            return Ok(());
        }
        for shard in &mut g.sources {
            shard.resize(width, 0);
        }
        // Systematic Vandermonde generator rows are independent of the
        // number of trailing repair rows, so only compute the funded prefix.
        let mut repairs = vec![vec![0; width]; allowed];
        let sources: Vec<_> = g.sources.iter().map(Vec::as_slice).collect();
        let mut parity: Vec<_> = repairs.iter_mut().map(Vec::as_mut_slice).collect();
        self.codec
            .get(k, allowed, 0)?
            .encode_sep(&sources, &mut parity)
            .map_err(anyhow::Error::msg)?;
        for (i, body) in repairs.into_iter().enumerate() {
            let mut frame = BytesMut::with_capacity(GROUP_HEADER + width);
            frame.put_u8(REPAIR);
            frame.put_u64(self.group);
            frame.put_u8(k as u8);
            frame.put_u8(g.p);
            frame.put_u8((k + i) as u8);
            frame.put_slice(&body);
            self.repairs = self.repairs.saturating_add(1);
            self.repair_bytes = self.repair_bytes.saturating_add(frame.len() as u64);
            out.push(frame.freeze());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fec::Custom;

    #[test]
    fn queue_budget_follows_path_and_is_bounded() {
        assert_eq!(
            Encoder::target(12000, Duration::from_millis(30), 262144),
            65536
        );
        assert_eq!(
            Encoder::target(12000, Duration::from_millis(30), 16384),
            16384
        );
        assert_eq!(
            Encoder::target(12000, Duration::from_millis(120), 65536),
            6000
        );
        assert_eq!(
            Encoder::target(1000, Duration::from_millis(300), 65536),
            4096
        );
        assert_eq!(Encoder::target(u64::MAX, Duration::ZERO, 65536), 65536);
    }

    #[test]
    fn mtu_shrink_or_old_group_abandons_parity_not_sources() {
        let now = Instant::now();
        let settings = Settings::new(
            "custom",
            Some(Custom {
                mode: Mode::Fixed,
                data_shards: 2,
                parity_shards: 1,
                max_extra_percent: 50,
                ..Default::default()
            }),
        )
        .unwrap();
        let mut enc = Encoder::new(settings);
        assert_eq!(enc.encode_at(&[0; 1100], 1200, now).unwrap().len(), 1);
        assert_eq!(enc.encode_at(&[0; 100], 300, now).unwrap().len(), 1);
        assert_eq!(
            enc.encode_at(&[0; 100], 300, now + GROUP_SPAN * 2)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            enc.encode_at(&[0; 100], 300, now + GROUP_SPAN * 2)
                .unwrap()
                .len(),
            2
        );
        assert_eq!(enc.repairs_sent(), 1);
    }
}
