use super::{
    Codec, FRAGMENT_HEADER, GROUP_HEADER, MAX_DATA, MAX_MESSAGE, MAX_PACKET, RAW, REPAIR, SOURCE,
};
use anyhow::{Result, bail, ensure};
use bytes::{Buf, Bytes, BytesMut};
use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};

const MAX_GROUPS: usize = 32;
const MAX_REASSEMBLIES: usize = 16;
const GROUP_TTL: Duration = Duration::from_secs(1);
const MESSAGE_TTL: Duration = Duration::from_secs(2);
const REPLAY: usize = 4096;

// Bound the amount of matrix work a peer can cause. One unit is one byte
// multiplied by one coefficient. Inversion cost is included for tiny packets.
const REFILL: u64 = 128 * 1024 * 1024;
const BURST: u64 = REFILL / 8;

struct Table<T> {
    active: HashMap<u64, T>,
    expiry: VecDeque<(Instant, u64)>,
    closed: Box<[u64]>,
    high: u64,
}

impl<T> Default for Table<T> {
    fn default() -> Self {
        Self {
            active: HashMap::new(),
            expiry: VecDeque::new(),
            closed: vec![0; REPLAY / 64].into_boxed_slice(),
            high: 0,
        }
    }
}

impl<T> Table<T> {
    fn closed(&self, id: u64) -> bool {
        self.high.saturating_sub(id) >= REPLAY as u64
            || (id <= self.high && self.closed[id as usize % REPLAY / 64] & (1 << (id % 64)) != 0)
    }

    // Advance a circular bitmap. Clear only slots newly entering the window,
    // including at word boundaries. A very large jump costs at most one fill.
    fn advance(&mut self, id: u64) {
        if id <= self.high {
            return;
        }
        let mut delta = (id - self.high) as usize;
        if id - self.high >= REPLAY as u64 {
            self.closed.fill(0);
        } else {
            let mut slot = self.high.wrapping_add(1) as usize % REPLAY;
            while delta > 0 {
                let bit = slot % 64;
                let n = delta.min(64 - bit);
                self.closed[slot / 64] &= !((u64::MAX >> (64 - n)) << bit);
                slot = (slot + n) % REPLAY;
                delta -= n;
            }
        }
        self.high = id;
    }

    fn close(&mut self, id: u64) -> Option<T> {
        self.advance(id);
        if self.high - id < REPLAY as u64 {
            self.closed[id as usize % REPLAY / 64] |= 1 << (id % 64);
        }
        self.active.remove(&id)
    }

    fn expire(&mut self, now: Instant) {
        while let Some(&(expires, id)) = self.expiry.front() {
            if now < expires && self.active.contains_key(&id) {
                break;
            }
            self.expiry.pop_front();
            self.close(id);
        }
    }

    fn open(&mut self, id: u64, deadline: Instant, max: usize, init: impl FnOnce() -> T) -> &mut T {
        self.advance(id);
        if !self.active.contains_key(&id) {
            // The queue includes tombstones behind an older, incomplete group.
            // Limit queue size as well as map size, even under continual churn.
            if self.expiry.len() == max
                && let Some((_, oldest)) = self.expiry.pop_front()
            {
                self.close(oldest);
            }
            self.expiry.push_back((deadline, id));
        }
        self.active.entry(id).or_insert_with(init)
    }
}

struct Group {
    k: usize,
    slots: Vec<Option<Vec<u8>>>,
    present: usize,
    sources: usize,
    width: Option<usize>,
}

struct Message {
    parts: Vec<Option<Bytes>>,
    received: usize,
    size: usize,
}

struct Fragment<'a> {
    id: u64,
    index: usize,
    count: usize,
    data: &'a [u8],
}

impl<'a> Fragment<'a> {
    fn parse(mut body: &'a [u8], padded: bool) -> Result<Self> {
        ensure!(body.len() >= FRAGMENT_HEADER, "short fragment");
        let id = body.get_u64();
        let index = body.get_u8() as usize;
        let count = body.get_u8() as usize;
        let length = body.get_u16() as usize;
        ensure!(id != 0 && index < count, "invalid fragment ID or position");
        ensure!(
            length <= body.len() && (count == 1 || length != 0),
            "invalid fragment length"
        );
        ensure!(
            length == body.len() || (padded && body[length..].iter().all(|&b| b == 0)),
            "invalid fragment padding"
        );
        Ok(Self {
            id,
            index,
            count,
            data: &body[..length],
        })
    }
}

pub struct Decoder {
    groups: Table<Group>,
    messages: Table<Message>,
    codec: Codec,
    recovered: u64,
    limited: u64,
    invalid_repairs: u64,
    budget: u64,
    refill: Instant,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    pub fn new() -> Self {
        Self {
            groups: Table::default(),
            messages: Table::default(),
            codec: Codec::default(),
            recovered: 0,
            limited: 0,
            invalid_repairs: 0,
            budget: BURST,
            refill: Instant::now(),
        }
    }

    /// Reconstructed source symbols, not complete UDP messages.
    pub fn recovered(&self) -> u64 {
        self.recovered
    }

    /// Groups skipped because decoding would exceed the work budget.
    pub fn limited(&self) -> u64 {
        self.limited
    }

    /// Invalid reconstructed groups. A malformed repair cannot cancel a valid
    /// original that completed the same group.
    pub fn invalid_repairs(&self) -> u64 {
        self.invalid_repairs
    }

    pub fn decode(&mut self, packet: &[u8]) -> Result<Vec<Bytes>> {
        self.decode_at(packet, Instant::now())
    }

    fn decode_at(&mut self, mut packet: &[u8], now: Instant) -> Result<Vec<Bytes>> {
        ensure!(
            !packet.is_empty() && packet.len() <= MAX_PACKET,
            "invalid DATAGRAM size"
        );
        self.groups.expire(now);
        self.messages.expire(now);
        let kind = packet.get_u8();
        let mut out = Vec::new();
        if kind == RAW {
            self.deliver(Fragment::parse(packet, false)?, now, &mut out)?;
            return Ok(out);
        }
        ensure!(matches!(kind, SOURCE | REPAIR), "unknown DATAGRAM type");
        ensure!(
            packet.len() >= GROUP_HEADER - 1 + FRAGMENT_HEADER,
            "short FEC packet"
        );
        let id = packet.get_u64();
        let k = packet.get_u8() as usize;
        let p = packet.get_u8() as usize;
        let i = packet.get_u8() as usize;
        ensure!(
            id != 0 && (2..=MAX_DATA as usize).contains(&k) && (1..=k / 2).contains(&p),
            "invalid FEC dimensions"
        );
        ensure!(
            i < k + p && (i < k) == (kind == SOURCE),
            "invalid shard index"
        );
        let source = (kind == SOURCE)
            .then(|| Fragment::parse(packet, false))
            .transpose()?;
        // Late original data can still be useful after a coding group was evicted.
        // The independent message history suppresses reconstructed duplicates.
        if self.groups.closed(id) {
            if let Some(f) = source {
                self.deliver(f, now, &mut out)?;
            }
            return Ok(out);
        }
        let g = self.groups.open(id, now + GROUP_TTL, MAX_GROUPS, || Group {
            k,
            slots: vec![None; k + p],
            present: 0,
            sources: 0,
            width: None,
        });
        ensure!(
            g.k == k && g.slots.len() == k + p,
            "inconsistent FEC dimensions"
        );
        if let Some(existing) = &g.slots[i] {
            ensure!(existing == packet, "conflicting duplicate shard");
            return Ok(out);
        }
        if kind == REPAIR {
            ensure!(
                g.width.is_none_or(|w| w == packet.len())
                    && g.slots[..k]
                        .iter()
                        .flatten()
                        .all(|s| s.len() <= packet.len()),
                "invalid repair width"
            );
            g.width = Some(packet.len());
        } else {
            ensure!(
                g.width.is_none_or(|w| packet.len() <= w),
                "oversized source"
            );
            g.sources += 1;
        }
        g.slots[i] = Some(packet.to_vec());
        g.present += 1;
        let complete = if g.present == k {
            self.groups.close(id)
        } else {
            None
        };
        if let Some(f) = source {
            self.deliver(f, now, &mut out)?;
        }
        if let Some(g) = complete
            && g.sources < k
            && let Err(error) = self.recover(g, now, &mut out)
        {
            self.invalid_repairs = self.invalid_repairs.saturating_add(1);
            if out.is_empty() {
                return Err(error);
            }
        }
        Ok(out)
    }

    fn recover(&mut self, g: Group, now: Instant, out: &mut Vec<Bytes>) -> Result<()> {
        let k = g.k;
        let width = g.width.ok_or_else(|| anyhow::anyhow!("missing repair"))?;
        let charge = (width * (k - g.sources) * k + 2 * k.pow(3)) as u64;
        let elapsed = now
            .saturating_duration_since(self.refill)
            .as_micros()
            .min(1_000_000) as u64;
        self.refill = now;
        self.budget = (self.budget + elapsed * REFILL / 1_000_000).min(BURST);
        if self.budget < charge {
            self.limited = self.limited.saturating_add(1);
            return Ok(());
        }
        self.budget -= charge;
        let mut missing = 0u32;
        let mut shards: Vec<_> = g
            .slots
            .into_iter()
            .enumerate()
            .map(|(i, slot)| {
                let present = slot.is_some();
                if !present {
                    missing |= 1 << i;
                }
                let mut data = slot.unwrap_or_default();
                data.resize(width, 0);
                (data, present)
            })
            .collect();
        self.codec
            .get(k, shards.len() - k, missing)?
            .reconstruct_data(&mut shards)?;
        for (i, (body, present)) in shards.iter().take(k).enumerate() {
            if missing & (1 << i) == 0 {
                continue;
            }
            ensure!(*present, "unrecovered symbol");
            let f = Fragment::parse(body, true)?;
            self.deliver(f, now, out)?;
            self.recovered = self.recovered.saturating_add(1);
        }
        Ok(())
    }

    fn deliver(&mut self, f: Fragment<'_>, now: Instant, out: &mut Vec<Bytes>) -> Result<()> {
        if self.messages.closed(f.id) {
            return Ok(());
        }
        if f.count == 1 {
            ensure!(
                !self.messages.active.contains_key(&f.id),
                "inconsistent fragment count"
            );
            self.messages.close(f.id);
            out.push(Bytes::copy_from_slice(f.data));
            return Ok(());
        }
        let message = self
            .messages
            .open(f.id, now + MESSAGE_TTL, MAX_REASSEMBLIES, || Message {
                parts: vec![None; f.count],
                received: 0,
                size: 0,
            });
        ensure!(
            message.parts.len() == f.count,
            "inconsistent fragment count"
        );
        if let Some(prev) = &message.parts[f.index] {
            ensure!(prev.as_ref() == f.data, "conflicting duplicate fragment");
            return Ok(());
        }
        message.size += f.data.len();
        if message.size > MAX_MESSAGE {
            self.messages.close(f.id);
            bail!("reassembled message too large");
        }
        message.parts[f.index] = Some(Bytes::copy_from_slice(f.data));
        message.received += 1;
        if message.received == f.count {
            let mut payload = BytesMut::with_capacity(message.size);
            for part in message.parts.iter().flatten() {
                payload.extend_from_slice(part);
            }
            self.messages.close(f.id);
            out.push(payload.freeze());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fec::{Custom, Encoder, Mode, Settings};

    fn fixed() -> Encoder {
        Encoder::new(
            Settings::new(
                "custom",
                Some(Custom {
                    mode: Mode::Fixed,
                    data_shards: 2,
                    parity_shards: 1,
                    max_extra_percent: 50,
                    ..Default::default()
                }),
            )
            .unwrap(),
        )
    }

    #[test]
    fn fragmented_message_expiry_cannot_be_refreshed_by_duplicates() {
        let now = Instant::now();
        let mut dec = Decoder::new();
        let mut enc = Encoder::new(Settings::new("power", None).unwrap());
        let packets = enc.encode(&[1; 1500], 1200).unwrap();
        assert_eq!(packets.len(), 2);
        dec.decode_at(&packets[0], now).unwrap();
        dec.decode_at(&packets[0], now + MESSAGE_TTL / 2).unwrap();
        assert!(
            dec.decode_at(&packets[1], now + MESSAGE_TTL)
                .unwrap()
                .is_empty()
        );
        assert!(dec.messages.active.is_empty());
        assert!(dec.messages.expiry.is_empty());
        assert!(
            dec.decode_at(&packets[0], now + MESSAGE_TTL)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn incomplete_tables_stay_bounded_and_late_originals_are_delivered() {
        let now = Instant::now();
        let mut dec = Decoder::new();
        let mut enc = fixed();
        let a = enc.encode(&[1; 10], 1200).unwrap();
        let b = enc.encode(&[2; 10], 1200).unwrap();
        dec.decode_at(&a[0], now).unwrap();
        assert!(dec.decode_at(&b[1], now + GROUP_TTL).unwrap().is_empty());
        assert_eq!(
            dec.decode_at(&b[0], now + GROUP_TTL).unwrap()[0],
            vec![2; 10]
        );
        for _ in 0..1000 {
            let frames = enc.encode(&[7; 1480], 1200).unwrap();
            dec.decode_at(&frames[0], now + GROUP_TTL).unwrap();
        }
        assert_eq!(dec.groups.expiry.len(), MAX_GROUPS);
        assert_eq!(dec.groups.active.len(), MAX_GROUPS);
        assert_eq!(dec.messages.expiry.len(), MAX_REASSEMBLIES);
        assert_eq!(dec.messages.active.len(), MAX_REASSEMBLIES);
    }

    #[test]
    fn overload_discards_coding_work_without_dropping_originals() {
        let now = Instant::now();
        let mut dec = Decoder::new();
        dec.budget = 0;
        let mut enc = fixed();
        let a = enc.encode(&[1; 10], 1200).unwrap();
        let b = enc.encode(&[2; 10], 1200).unwrap();
        assert_eq!(dec.decode_at(&a[0], now).unwrap()[0], vec![1; 10]);
        assert!(dec.decode_at(&b[1], now).unwrap().is_empty());
        assert_eq!(dec.limited(), 1);
        assert_eq!(dec.recovered(), 0);
        assert_eq!(dec.decode_at(&b[0], now).unwrap()[0], vec![2; 10]);
        let c = enc.encode(&[3; 10], 1200).unwrap();
        let d = enc.encode(&[4; 10], 1200).unwrap();
        dec.decode_at(&c[0], now + GROUP_TTL).unwrap();
        assert_eq!(
            dec.decode_at(&d[1], now + GROUP_TTL).unwrap()[0],
            vec![4; 10]
        );
        assert_eq!(dec.recovered(), 1);
    }

    #[test]
    fn oversized_fragment_series_is_retired() {
        let now = Instant::now();
        let mut dec = Decoder::new();
        let mut out = Vec::new();
        for index in 0..33 {
            let ok = dec
                .deliver(
                    Fragment {
                        id: 1,
                        index,
                        count: 34,
                        data: &[0; 2000],
                    },
                    now,
                    &mut out,
                )
                .is_ok();
            assert_eq!(ok, index < 32);
        }
        assert!(out.is_empty());
        assert!(dec.messages.active.is_empty());
        assert!(dec.messages.closed(1));
    }
}

#[test]
fn bitmap_matches_window_across_rollover_reorder_and_large_gaps() {
    let mut table = Table::<()>::default();
    for id in 1..=8200 {
        if id % 3 != 0 {
            table.close(id);
        } else {
            table.advance(id);
        }
        for check in [
            id,
            id.saturating_sub(1),
            id.saturating_sub(4095),
            id.saturating_sub(4096),
            id + 1,
        ] {
            if check != 0 {
                assert_eq!(
                    table.closed(check),
                    check <= id && (id - check >= 4096 || check % 3 != 0)
                );
            }
        }
    }
    table.close(u64::MAX);
    table.close(u64::MAX - 4096);
    assert!(table.closed(u64::MAX));
    assert!(!table.closed(u64::MAX - 1));
    assert!(table.closed(u64::MAX - 4096));
}
