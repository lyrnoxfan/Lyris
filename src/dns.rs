//! Independent DNS routing, record cache and optional synthetic address leases.
//! Real address resolution for an outbound never consults a synthetic answer.
mod cache;
mod fake;
mod upstream;

use anyhow::{Context, Result, bail, ensure};
use cache::{Cache, Key};
use fake::Leases;
use hickory_proto::{
    op::{Edns, Message, MessageType, OpCode, Query, ResponseCode},
    rr::{
        DNSClass, Name, RData, Record, RecordType,
        rdata::{A, AAAA},
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, SocketAddr},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{sync::Semaphore, time::timeout};
use upstream::Endpoint;

#[async_trait::async_trait]
pub trait DnsRelay: Send + Sync {
    async fn exchange(&self, via: &str, wire: &[u8]) -> Result<Vec<u8>>;
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Strategy {
    #[default]
    Auto,
    Ipv4First,
    Ipv6First,
    Ipv4Only,
    Ipv6Only,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DnsConfig {
    pub servers: Vec<DnsServer>,
    pub default: Vec<String>,
    pub rules: Vec<DnsRule>,
    pub strategy: Strategy,
    pub cache_capacity: usize,
    pub timeout_ms: u64,
    pub fake_ip: Option<FakeIpConfig>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DnsServer {
    pub tag: String,
    pub address: String,
    pub bootstrap: Option<IpAddr>,
    pub ca_pem: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DnsRule {
    pub suffix: String,
    #[serde(default)]
    pub servers: Vec<String>,
    pub fake_ip: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct FakeIpConfig {
    pub capacity: usize,
    pub ttl: u32,
    pub grace: u32,
}

impl Default for FakeIpConfig {
    fn default() -> Self {
        Self {
            capacity: 8192,
            ttl: 60,
            grace: 300,
        }
    }
}

impl Default for DnsConfig {
    fn default() -> Self {
        Self {
            servers: vec![],
            default: vec![],
            rules: vec![],
            strategy: Strategy::Auto,
            cache_capacity: 512,
            timeout_ms: 3000,
            fake_ip: None,
        }
    }
}

impl DnsConfig {
    pub fn tunnel() -> Self {
        Self {
            // A cold QUIC path may need to time out before trying another
            // node or the configured TCP transport.
            timeout_ms: 15_000,
            servers: vec![DnsServer {
                tag: "exit".into(),
                address: "lyris://proxy".into(),
                bootstrap: None,
                ca_pem: None,
            }],
            ..Self::default()
        }
    }
}

#[derive(Debug, Serialize)]
pub struct DnsDecision<'a> {
    pub suffix: Option<&'a str>,
    pub servers: &'a [String],
    pub fake_ip: bool,
    pub strategy: &'a Strategy,
}

#[derive(Debug, Serialize)]
pub struct DnsStats {
    pub hits: u64,
    pub upstream_attempts: u64,
    pub failures: u64,
    pub generation: u64,
}

pub struct Dns {
    config: DnsConfig,
    servers: HashMap<String, Endpoint>,
    relay: Option<Arc<dyn DnsRelay>>,
    cache: Mutex<Cache>,
    fake: Option<Arc<Mutex<Leases>>>,
    permits: Semaphore,
    hits: AtomicU64,
    attempts: AtomicU64,
    failures: AtomicU64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn canonical(name: &Name) -> String {
    name.to_ascii().trim_end_matches('.').to_ascii_lowercase()
}

fn reply(request: &Message) -> Message {
    let mut answer = Message::response(request.metadata.id, OpCode::Query);
    answer.metadata.recursion_available = true;
    answer.metadata.recursion_desired = request.metadata.recursion_desired;
    answer.metadata.checking_disabled = request.metadata.checking_disabled;
    answer.queries = request.queries.clone();
    answer
}

fn edns(request: &Message) -> Option<Edns> {
    // Never forward a caller's cookie, padding or EDNS client subnet.
    request.edns.as_ref().map(|incoming| {
        let mut edns = Edns::new();
        edns.set_max_payload(1232)
            .set_dnssec_ok(incoming.flags().dnssec_ok);
        edns
    })
}

fn check_query(request: &Message) -> Result<()> {
    ensure!(
        request.metadata.message_type == MessageType::Query
            && request.metadata.op_code == OpCode::Query
            && !request.metadata.truncation
            && request.metadata.response_code == ResponseCode::NoError
            && request.queries.len() == 1
            && request.answers.is_empty()
            && request.authorities.is_empty()
            && request.additionals.is_empty()
            && request.signature.is_none()
            && request.version() == 0,
        "unsupported DNS message"
    );
    let q = &request.queries[0];
    ensure!(
        q.query_class == DNSClass::IN
            && !matches!(
                q.query_type,
                RecordType::AXFR
                    | RecordType::IXFR
                    | RecordType::TSIG
                    | RecordType::OPT
                    | RecordType::ANY
            ),
        "unsupported DNS question"
    );
    Ok(())
}

fn check_response(request: &Message, wire: &[u8]) -> Result<Message> {
    ensure!(
        (12..=65535).contains(&wire.len()),
        "invalid DNS answer size"
    );
    let mut response = Message::from_vec(wire)?;
    ensure!(
        response.metadata.message_type == MessageType::Response
            && response.metadata.op_code == OpCode::Query
            && response.metadata.id == request.metadata.id
            && response.queries == request.queries
            && !response.metadata.truncation
            && response.signature.is_none()
            && response.version() == 0
            && matches!(
                response.metadata.response_code,
                ResponseCode::NoError | ResponseCode::NXDomain
            ),
        "unusable DNS response"
    );
    response.edns = edns(request);
    // No DNSSEC validation is performed locally. Never assert authenticated data.
    response.metadata.authentic_data = false;
    Ok(response)
}

impl Dns {
    pub fn new(mut config: DnsConfig) -> Result<Self> {
        ensure!(
            config.cache_capacity <= 8192 && (50..=30000).contains(&config.timeout_ms),
            "invalid DNS cache or timeout"
        );
        ensure!(
            config.servers.len() <= 32 && config.rules.len() <= 4096,
            "DNS configuration too large"
        );
        if config.servers.is_empty() {
            config.servers.push(DnsServer {
                tag: "system".into(),
                address: "system".into(),
                bootstrap: None,
                ca_pem: None,
            });
        }
        let mut servers = HashMap::new();
        for server in &config.servers {
            ensure!(
                !server.tag.is_empty()
                    && server.tag.len() <= 128
                    && !servers.contains_key(&server.tag),
                "invalid or duplicate DNS tag"
            );
            servers.insert(server.tag.clone(), Endpoint::new(server)?);
        }
        if config.default.is_empty() {
            config.default.push(config.servers[0].tag.clone());
        }
        for rule in &mut config.rules {
            rule.suffix = rule.suffix.trim_matches('.').to_ascii_lowercase();
            ensure!(
                !rule.suffix.is_empty() && rule.suffix.len() <= 253 && rule.suffix.is_ascii(),
                "invalid DNS rule suffix"
            );
            ensure!(
                rule.fake_ip != Some(true) || config.fake_ip.is_some(),
                "DNS rule needs a FakeIP pool"
            );
        }
        for group in std::iter::once(&config.default).chain(config.rules.iter().map(|r| &r.servers))
        {
            let mut seen = HashSet::new();
            ensure!(
                group.len() <= 8
                    && group
                        .iter()
                        .all(|s| servers.contains_key(s) && seen.insert(s)),
                "invalid DNS server group"
            );
        }
        let fake = config
            .fake_ip
            .clone()
            .map(Leases::new)
            .transpose()?
            .map(|l| Arc::new(Mutex::new(l)));
        Ok(Self {
            cache: Mutex::new(Cache::new(config.cache_capacity)),
            config,
            servers,
            relay: None,
            fake,
            permits: Semaphore::new(256),
            hits: AtomicU64::new(0),
            attempts: AtomicU64::new(0),
            failures: AtomicU64::new(0),
        })
    }

    pub fn with_relay(mut self, relay: Arc<dyn DnsRelay>) -> Self {
        self.relay = Some(relay);
        self
    }

    pub fn check_listener(&self, addr: SocketAddr) -> Result<()> {
        for endpoint in self.servers.values() {
            endpoint.check_listener(addr)?;
        }
        Ok(())
    }

    /// Preserve leases during a reload with an unchanged pool configuration.
    pub fn inherit_leases(&mut self, previous: &Self) {
        if previous.config.fake_ip == self.config.fake_ip {
            self.fake = previous.fake.clone();
        }
    }

    pub fn network_changed(&self) {
        lock(&self.cache).invalidate();
        for endpoint in self.servers.values() {
            endpoint.invalidate();
        }
    }

    pub fn stats(&self) -> DnsStats {
        DnsStats {
            hits: self.hits.load(Ordering::Relaxed),
            upstream_attempts: self.attempts.load(Ordering::Relaxed),
            failures: self.failures.load(Ordering::Relaxed),
            generation: lock(&self.cache).generation,
        }
    }

    pub fn reverse(&self, ip: IpAddr) -> Result<Option<String>> {
        if !fake::in_pool(ip) {
            return Ok(None);
        }
        let pool = self
            .fake
            .as_ref()
            .context("FakeIP range with no active pool")?;
        Ok(Some(lock(pool).reverse(ip.to_canonical(), Instant::now())?))
    }

    /// Diagnostic hints only. Multiple names can share one address, so real-IP
    /// observations never become authority to replace a socket destination.
    pub fn associations(&self, ip: IpAddr) -> Vec<String> {
        lock(&self.cache).names_for(ip, Instant::now())
    }

    pub fn explain(&self, host: &str) -> DnsDecision<'_> {
        let name = host.trim_end_matches('.').to_ascii_lowercase();
        let matched = self.config.rules.iter().find(|r| {
            name == r.suffix
                || name
                    .strip_suffix(&r.suffix)
                    .is_some_and(|p| p.ends_with('.'))
        });
        DnsDecision {
            suffix: matched.map(|r| r.suffix.as_str()),
            servers: matched
                .map(|r| &r.servers)
                .filter(|s| !s.is_empty())
                .unwrap_or(&self.config.default),
            fake_ip: matched
                .and_then(|r| r.fake_ip)
                .unwrap_or(self.fake.is_some()),
            strategy: &self.config.strategy,
        }
    }

    pub async fn query(&self, wire: &[u8]) -> Result<Vec<u8>> {
        self.handle(wire, false).await
    }

    /// Truncate only at the final UDP boundary. The TCP and tunnel paths use
    /// full DNS messages, so a client retrying a TC response can make progress.
    pub async fn query_udp(&self, wire: &[u8]) -> Result<Vec<u8>> {
        self.handle(wire, true).await
    }

    async fn handle(&self, wire: &[u8], udp: bool) -> Result<Vec<u8>> {
        ensure!((12..=4096).contains(&wire.len()), "invalid DNS query size");
        let request = Message::from_vec(wire)?;
        check_query(&request)?;
        let mut response = self.answer(&request).await.unwrap_or_else(|_| {
            let mut failure = reply(&request);
            failure.metadata.response_code = ResponseCode::ServFail;
            failure
        });
        response.metadata.id = request.metadata.id;
        response.queries = request.queries.clone();
        response.edns = edns(&request);
        let data = response.to_vec()?;
        let limit = if udp {
            usize::from(request.max_payload().clamp(512, 1232))
        } else {
            65535
        };
        if data.len() > limit {
            return Ok(response.truncate().to_vec()?);
        }
        Ok(data)
    }

    async fn answer(&self, request: &Message) -> Result<Message> {
        let q = &request.queries[0];
        let host = canonical(&q.name);
        let path = self.explain(&host);
        let qtype = q.query_type;
        if matches!(
            (path.strategy, qtype),
            (Strategy::Ipv4Only, RecordType::AAAA) | (Strategy::Ipv6Only, RecordType::A)
        ) {
            return Ok(reply(request));
        }
        if path.fake_ip {
            match qtype {
                RecordType::A | RecordType::AAAA => {
                    ensure!(
                        !host.is_empty()
                            && host.len() <= 253
                            && host
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)),
                        "invalid synthetic hostname"
                    );
                    let mut pool = lock(self.fake.as_ref().context("no FakeIP pool")?);
                    let ip = pool.allocate(host, qtype == RecordType::AAAA, Instant::now())?;
                    let data = match ip {
                        IpAddr::V4(ip) => RData::A(A(ip)),
                        IpAddr::V6(ip) => RData::AAAA(AAAA(ip)),
                    };
                    let mut response = reply(request);
                    response.add_answer(Record::from_rdata(q.name.clone(), pool.config.ttl, data));
                    return Ok(response);
                }
                // HTTPS/SVCB address hints could bypass the synthetic map.
                RecordType::HTTPS | RecordType::SVCB => return Ok(reply(request)),
                _ => {}
            }
        }
        self.real(request).await
    }

    async fn real(&self, request: &Message) -> Result<Message> {
        let _permit = self.permits.try_acquire().context("DNS busy")?;
        let q = &request.queries[0];
        let key = Key {
            name: canonical(&q.name),
            kind: u16::from(q.query_type),
            dnssec: request.edns.as_ref().is_some_and(|e| e.flags().dnssec_ok),
            cd: request.metadata.checking_disabled,
            rd: request.metadata.recursion_desired,
            generation: lock(&self.cache).generation,
        };
        let gate = lock(&self.cache).coalesce(&key);
        let _guard = timeout(Duration::from_millis(self.config.timeout_ms), gate.lock()).await?;
        {
            let mut cache = lock(&self.cache);
            ensure!(cache.generation == key.generation, "DNS network changed");
            if let Some(response) = cache.get(&key, Instant::now()) {
                self.hits.fetch_add(1, Ordering::Relaxed);
                return Ok(response);
            }
        }
        let path = self.explain(&key.name);
        for tag in path.servers {
            let endpoint = &self.servers[tag];
            let mut outgoing = Message::new(rand::random(), MessageType::Query, OpCode::Query);
            outgoing.metadata.recursion_desired = key.rd;
            outgoing.metadata.checking_disabled = key.cd;
            outgoing.queries = request.queries.clone();
            outgoing.edns = edns(request);
            let wire = outgoing.to_vec()?;
            self.attempts.fetch_add(1, Ordering::Relaxed);
            let result = timeout(
                Duration::from_millis(self.config.timeout_ms),
                endpoint.exchange(&outgoing, &wire, self.relay.as_deref()),
            )
            .await;
            if let Ok(Ok(bytes)) = result
                && let Ok(response) = check_response(&outgoing, &bytes)
            {
                let mut cache = lock(&self.cache);
                ensure!(cache.generation == key.generation, "DNS network changed");
                cache.insert(key, &response, Instant::now());
                return Ok(response);
            }
            self.failures.fetch_add(1, Ordering::Relaxed);
        }
        bail!("DNS path failed")
    }

    /// Resolve a dial target without consulting FakeIP. Only records on the
    /// requested name's CNAME chain may become socket destinations.
    async fn family(&self, mut name: Name, kind: RecordType) -> Result<Vec<IpAddr>> {
        let mut visited = HashSet::new();
        loop {
            ensure!(
                visited.len() < 9 && visited.insert(name.clone()),
                "CNAME loop"
            );
            let mut query = Message::new(rand::random(), MessageType::Query, OpCode::Query);
            query.metadata.recursion_desired = true;
            query.add_query(Query::query(name.clone(), kind));
            let response = self.real(&query).await?;
            ensure!(
                response.metadata.response_code == ResponseCode::NoError,
                "name does not exist"
            );
            let mut current = name.clone();
            loop {
                let matching = || {
                    response
                        .answers
                        .iter()
                        .filter(|rr| rr.name == current && rr.dns_class == DNSClass::IN)
                };
                let ips: Vec<_> = matching()
                    .filter(|rr| rr.record_type() == kind)
                    .filter_map(|rr| rr.data.ip_addr())
                    .filter(|ip| !fake::in_pool(*ip))
                    .take(64)
                    .collect();
                if !ips.is_empty() {
                    return Ok(ips);
                }
                let Some(alias) = matching().find_map(|rr| match &rr.data {
                    RData::CNAME(alias) => Some(alias.0.clone()),
                    _ => None,
                }) else {
                    ensure!(current != name, "no matching address");
                    name = current;
                    break;
                };
                ensure!(!visited.contains(&alias) && visited.len() < 9, "CNAME loop");
                visited.insert(current);
                current = alias;
            }
        }
    }

    pub async fn resolve(&self, host: &str) -> Result<Vec<IpAddr>> {
        let synthetic;
        let host = if let Ok(ip) = host.parse::<IpAddr>() {
            match self.reverse(ip)? {
                None => return Ok(vec![ip]),
                Some(name) => {
                    synthetic = name;
                    &synthetic
                }
            }
        } else {
            host
        };
        let mut name = Name::from_utf8(host)?;
        name.set_fqdn(true);
        let ipv4 = self.family(name.clone(), RecordType::A);
        let ipv6 = self.family(name, RecordType::AAAA);
        let (first, second) = match self.config.strategy {
            Strategy::Ipv4Only => return ipv4.await,
            Strategy::Ipv6Only => return ipv6.await,
            Strategy::Ipv4First => tokio::join!(ipv4, ipv6),
            Strategy::Ipv6First => tokio::join!(ipv6, ipv4),
            Strategy::Auto => {
                tokio::pin!(ipv4, ipv6);
                tokio::select! {
                    result=&mut ipv4=>if result.is_ok(){(result,timeout(Duration::from_millis(75),ipv6).await.unwrap_or_else(|e|Err(e.into())))}else{return ipv6.await},
                    result=&mut ipv6=>if result.is_ok(){(result,timeout(Duration::from_millis(75),ipv4).await.unwrap_or_else(|e|Err(e.into())))}else{return ipv4.await},
                }
            }
        };
        let mut ips = first.unwrap_or_default();
        ips.extend(second.unwrap_or_default());
        ensure!(!ips.is_empty(), "no available DNS addresses");
        Ok(ips)
    }
}

#[cfg(test)]
mod tests;
