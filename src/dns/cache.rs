//! Per-engine, bounded TTL cache. Entries carry no caller ID. Expiration is
//! based on monotonic time and negative caching follows the RFC 2308 SOA limit.
use hickory_proto::{
    op::{Message, ResponseCode},
    rr::RData,
};
use std::sync::Arc;
use std::{
    collections::{BTreeSet, HashMap},
    net::IpAddr,
    sync::Weak,
    time::{Duration, Instant},
};
use tokio::sync::OnceCell;

// The cell exists only while a batch of callers awaits the same reply. A
// failure or zero-TTL answer may be shared, but must never become a cache hit.
type Flight = OnceCell<Option<Message>>;

#[derive(Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct Key {
    pub name: String,
    pub kind: u16,
    pub dnssec: bool,
    pub cd: bool,
    pub rd: bool,
    pub route: Option<usize>,
    pub generation: u64,
}

struct Entry {
    wire: Vec<u8>,
    addresses: Vec<IpAddr>,
    received: Instant,
    expiry: Instant,
}

pub struct Cache {
    capacity: usize,
    entries: HashMap<Key, Entry>,
    deadlines: BTreeSet<(Instant, Key)>,
    pending: HashMap<Key, Weak<Flight>>,
    pub generation: u64,
}

impl Cache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            entries: HashMap::new(),
            deadlines: BTreeSet::new(),
            pending: HashMap::new(),
            generation: 0,
        }
    }

    pub fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.entries.clear();
        self.deadlines.clear();
        self.pending.clear();
    }

    pub fn coalesce(&mut self, key: &Key) -> Arc<Flight> {
        if let Some(existing) = self.pending.get(key).and_then(Weak::upgrade) {
            return existing;
        }
        if self.pending.len() >= 256 {
            self.pending.retain(|_, weak| weak.strong_count() > 0);
        }
        let gate = Arc::new(Flight::new());
        self.pending.insert(key.clone(), Arc::downgrade(&gate));
        gate
    }

    pub fn finish(&mut self, key: &Key) {
        self.pending.remove(key);
    }

    pub fn names_for(&self, ip: IpAddr, now: Instant) -> Vec<String> {
        self.entries
            .iter()
            .filter(|(_, entry)| entry.expiry > now && entry.addresses.contains(&ip))
            .map(|(key, _)| key.name.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub fn get(&mut self, key: &Key, now: Instant) -> Option<Message> {
        let entry = self.entries.get(key)?;
        if now >= entry.expiry {
            self.deadlines.remove(&(entry.expiry, key.clone()));
            self.entries.remove(key);
            return None;
        }
        let age = now.saturating_duration_since(entry.received).as_secs() as u32;
        let mut response = Message::from_vec(&entry.wire).ok()?;
        for rr in response
            .answers
            .iter_mut()
            .chain(response.authorities.iter_mut())
            .chain(response.additionals.iter_mut())
        {
            rr.decrement_ttl(age);
        }
        Some(response)
    }

    pub fn insert(&mut self, key: Key, response: &Message, now: Instant) {
        if self.capacity == 0
            || key.generation != self.generation
            || response.metadata.truncation
            || !matches!(
                response.metadata.response_code,
                ResponseCode::NoError | ResponseCode::NXDomain
            )
        {
            return;
        }
        let mut ttl = response
            .all_sections()
            .map(|rr| rr.ttl)
            .min()
            .unwrap_or(0)
            .min(86400);
        if response.answers.is_empty() || response.metadata.response_code == ResponseCode::NXDomain
        {
            let Some(minimum) = response.authorities.iter().find_map(|rr| match &rr.data {
                RData::SOA(soa) => Some(soa.minimum),
                _ => None,
            }) else {
                return;
            };
            ttl = ttl.min(minimum).min(3600);
        }
        if ttl == 0 {
            return;
        }
        let Ok(wire) = response.to_vec() else {
            return;
        };
        if wire.len() > 8192 {
            return;
        }
        if let Some(old) = self.entries.remove(&key) {
            self.deadlines.remove(&(old.expiry, key.clone()));
        }
        while self.entries.len() >= self.capacity {
            let Some((_, expired)) = self.deadlines.pop_first() else {
                break;
            };
            self.entries.remove(&expired);
        }
        let expiry = now + Duration::from_secs(u64::from(ttl));
        self.deadlines.insert((expiry, key.clone()));
        let addresses = response
            .answers
            .iter()
            .filter(|rr| {
                response
                    .queries
                    .first()
                    .is_some_and(|q| rr.name == q.name && rr.record_type() == q.query_type)
            })
            .filter_map(|rr| rr.data.ip_addr())
            .take(64)
            .collect();
        self.entries.insert(
            key,
            Entry {
                wire,
                addresses,
                received: now,
                expiry,
            },
        );
    }
}
