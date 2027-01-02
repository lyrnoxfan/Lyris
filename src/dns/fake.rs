//! A lease remains valid beyond the DNS TTL so an application holding an old
//! positive answer can still connect. An in-use lease is never evicted for space.
use super::FakeIpConfig;
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap},
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    time::{Duration, Instant},
};

const V4: u32 = u32::from_be_bytes([198, 18, 0, 0]);
const V6: u128 = (0x2001_0002_0000u128) << 80;
const SIZE: u32 = (1 << 17) - 2;

pub fn in_pool(addr: IpAddr) -> bool {
    match addr.to_canonical() {
        IpAddr::V4(ip) => (u32::from(ip) >> 17) == (V4 >> 17),
        IpAddr::V6(ip) => (u128::from(ip) >> 80) == (V6 >> 80),
    }
}

pub struct Leases {
    pub config: FakeIpConfig,
    by_name: HashMap<(String, bool), IpAddr>,
    by_ip: HashMap<IpAddr, (String, Instant)>,
    expiry: BTreeSet<(Instant, IpAddr)>,
    cursor4: u32,
    cursor6: u64,
}

impl Leases {
    pub fn new(config: FakeIpConfig) -> Result<Self> {
        ensure!(
            (1..=65536).contains(&config.capacity),
            "invalid FakeIP capacity"
        );
        ensure!(
            (1..=3600).contains(&config.ttl) && (30..=86400).contains(&config.grace),
            "invalid FakeIP lease duration"
        );
        Ok(Self {
            config,
            by_name: HashMap::new(),
            by_ip: HashMap::new(),
            expiry: BTreeSet::new(),
            cursor4: rand::random_range(0..SIZE),
            cursor6: rand::random(),
        })
    }

    fn expire(&mut self, now: Instant) {
        while let Some(&(deadline, ip)) = self.expiry.first() {
            if deadline > now {
                break;
            }
            self.expiry.pop_first();
            if let Some((host, _)) = self.by_ip.remove(&ip) {
                self.by_name.remove(&(host, ip.is_ipv6()));
            }
        }
    }

    fn deadline(&self, now: Instant) -> Instant {
        now + Duration::from_secs(u64::from(self.config.ttl + self.config.grace))
    }

    pub fn reverse(&mut self, ip: IpAddr, now: Instant) -> Result<String> {
        self.expire(now);
        let deadline = self.deadline(now);
        let Some((host, old)) = self.by_ip.get_mut(&ip) else {
            bail!("unknown or expired FakeIP")
        };
        self.expiry.remove(&(*old, ip));
        *old = deadline;
        self.expiry.insert((deadline, ip));
        Ok(host.clone())
    }

    pub fn allocate(&mut self, host: String, v6: bool, now: Instant) -> Result<IpAddr> {
        self.expire(now);
        let key = (host, v6);
        if let Some(&ip) = self.by_name.get(&key) {
            self.reverse(ip, now)?;
            return Ok(ip);
        }
        ensure!(self.by_ip.len() < self.config.capacity, "FakeIP pool busy");
        let ip = loop {
            let next = if v6 {
                self.cursor6 = self.cursor6.wrapping_add(1);
                IpAddr::V6(Ipv6Addr::from(V6 | u128::from(self.cursor6)))
            } else {
                self.cursor4 = (self.cursor4 + 1) % SIZE;
                IpAddr::V4(Ipv4Addr::from(V4 + self.cursor4 + 1))
            };
            if !self.by_ip.contains_key(&next) {
                break next;
            }
        };
        let deadline = self.deadline(now);
        self.expiry.insert((deadline, ip));
        self.by_ip.insert(ip, (key.0.clone(), deadline));
        self.by_name.insert(key, ip);
        Ok(ip)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LeaseRecord {
    pub name: String,
    pub ip: IpAddr,
    pub remaining: u64,
}

impl Leases {
    pub fn export(&mut self, now: Instant, max: usize) -> Vec<LeaseRecord> {
        self.expire(now);
        let mut out: Vec<LeaseRecord> = self
            .by_ip
            .iter()
            .filter_map(|(ip, (name, deadline))| {
                let remaining = deadline.saturating_duration_since(now).as_secs();
                (remaining >= 60).then(|| LeaseRecord {
                    name: name.clone(),
                    ip: *ip,
                    remaining,
                })
            })
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.remaining));
        out.truncate(max.min(self.config.capacity));
        out
    }

    pub fn restore(&mut self, records: Vec<LeaseRecord>, now: Instant) {
        self.expire(now);
        for record in records {
            if record.remaining < 30 || self.by_ip.len() >= self.config.capacity {
                continue;
            }
            if record.name.is_empty() || !in_pool(record.ip) {
                continue;
            }
            let key = (record.name.clone(), record.ip.is_ipv6());
            if self.by_name.contains_key(&key) || self.by_ip.contains_key(&record.ip) {
                continue;
            }
            let deadline = now + Duration::from_secs(record.remaining.min(86400));
            self.expiry.insert((deadline, record.ip));
            self.by_ip.insert(record.ip, (record.name, deadline));
            self.by_name.insert(key, record.ip);
        }
    }
}
