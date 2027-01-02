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
    collections::{BTreeMap, HashMap, HashSet},
    net::{IpAddr, SocketAddr},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    sync::{Notify, Semaphore},
    time::timeout,
};
use upstream::Endpoint;

pub trait DnsStream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> DnsStream for T {}
pub type BoxDnsStream = Box<dyn DnsStream>;
pub type PendingFamily<'a> =
    std::pin::Pin<Box<dyn Future<Output = Result<Vec<IpAddr>>> + Send + 'a>>;

/// True for an address this process hands out as a synthetic lease. A proxy
/// node endpoint must never resolve into this pool: in Root mode such a
/// destination is intercepted and rejected by loop prevention.
pub fn synthetic(addr: IpAddr) -> bool {
    fake::in_pool(addr)
}

#[async_trait::async_trait]
pub trait DnsRelay: Send + Sync {
    async fn exchange(&self, via: &str, wire: &[u8]) -> Result<Vec<u8>>;
    async fn dial_tcp(&self, _via: &str, _peer: SocketAddr) -> Result<BoxDnsStream> {
        bail!("proxied DNS transport unavailable")
    }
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
    /// Opt in only for a direct UDP resolver trusted across networks.
    pub retry_direct_on_handoff: bool,
    pub fake_ip: Option<FakeIpConfig>,
    /// Static host overrides: canonical hostname -> addresses. Answered before
    /// FakeIP and never forwarded upstream.
    pub hosts: BTreeMap<String, Vec<IpAddr>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DnsServer {
    pub tag: String,
    pub address: String,
    pub bootstrap: Option<IpAddr>,
    pub ca_pem: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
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
            retry_direct_on_handoff: false,
            fake_ip: None,
            hosts: BTreeMap::new(),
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
                via: None,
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
    pub timeouts: u64,
    pub slow_successes: u64,
    pub generation: u64,
}

pub struct Dns {
    config: DnsConfig,
    servers: HashMap<String, Endpoint>,
    relay: Option<Arc<dyn DnsRelay>>,
    cache: Mutex<Cache>,
    fake: Option<Arc<Mutex<Leases>>>,
    permits: Semaphore,
    changed: Notify,
    hits: AtomicU64,
    attempts: AtomicU64,
    failures: AtomicU64,
    timeouts: AtomicU64,
    slow_successes: AtomicU64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn canonical(name: &Name) -> String {
    name.to_ascii().trim_end_matches('.').to_ascii_lowercase()
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && !host.starts_with('.')
        && !host.contains("..")
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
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
    // A real response must never point a different name at an active synthetic
    // lease. This includes IPv4-mapped AAAA answers.
    ensure!(
        !response
            .all_sections()
            .any(|rr| rr.data.ip_addr().is_some_and(fake::in_pool)),
        "reserved address in real DNS response"
    );
    response.edns = edns(request);
    // No DNSSEC validation is performed locally. Never assert authenticated data.
    response.metadata.authentic_data = false;
    Ok(response)
}

/// Resolve the tunnel endpoint without recursively invoking Android netd.
/// Keep the UDP fast path, with a TCP retry to the same resolver when UDP
/// is filtered. The caller races resolvers and cancels outstanding requests.
pub async fn bootstrap_node(peer: SocketAddr, host: &str) -> Result<(Vec<IpAddr>, u32)> {
    let (first, second) = if peer.is_ipv6() {
        (RecordType::AAAA, RecordType::A)
    } else {
        (RecordType::A, RecordType::AAAA)
    };
    match bootstrap_query(peer, host, first).await? {
        Some(answer) => Ok(answer),
        None => bootstrap_query(peer, host, second)
            .await?
            .context("no matching node address"),
    }
}

async fn bootstrap_query(
    peer: SocketAddr,
    host: &str,
    kind: RecordType,
) -> Result<Option<(Vec<IpAddr>, u32)>> {
    let mut name = Name::from_ascii(host)?;
    name.set_fqdn(true);
    let mut query = Message::new(rand::random(), MessageType::Query, OpCode::Query);
    query.metadata.recursion_desired = true;
    query.add_query(Query::query(name.clone(), kind));
    let wire = query.to_vec()?;
    let exchange = |endpoint: Endpoint| {
        let (query, wire) = (&query, &wire);
        async move {
            let data = endpoint.exchange(query, wire, None).await?;
            let response = check_response(query, &data)?;
            ensure!(
                response.metadata.response_code == ResponseCode::NoError,
                "node lookup failed"
            );
            Ok::<_, anyhow::Error>(response)
        }
    };
    let response = match timeout(
        Duration::from_millis(500),
        exchange(Endpoint::Udp { peer, via: None }),
    )
    .await
    {
        Ok(Ok(response)) => response,
        _ => {
            timeout(
                Duration::from_millis(700),
                exchange(Endpoint::Tcp { peer, via: None }),
            )
            .await??
        }
    };
    let mut current = name;
    let mut ttl = 300;
    for _ in 0..9 {
        let mut ips = Vec::new();
        let mut alias = None;
        for rr in &response.answers {
            if rr.name != current || rr.dns_class != DNSClass::IN {
                continue;
            }
            match &rr.data {
                RData::AAAA(a) if kind == RecordType::AAAA => ips.push(IpAddr::V6(a.0)),
                RData::A(a) if kind == RecordType::A => ips.push(IpAddr::V4(a.0)),
                RData::CNAME(c) => alias = Some(c.0.clone()),
                _ => continue,
            }
            ttl = ttl.min(rr.ttl);
        }
        if !ips.is_empty() {
            return Ok(Some((ips, ttl)));
        }
        let Some(next) = alias else { return Ok(None) };
        current = next;
    }
    bail!("node CNAME chain too long")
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
        ensure!(config.hosts.len() <= 4096, "too many host entries");
        let mut hosts = BTreeMap::new();
        for (name, ips) in std::mem::take(&mut config.hosts) {
            let host = name.trim_end_matches('.').to_ascii_lowercase();
            ensure!(valid_host(&host), "invalid host entry name");
            ensure!(
                !ips.is_empty() && ips.len() <= 8,
                "invalid host entry addresses"
            );
            for ip in &ips {
                ensure!(
                    !fake::in_pool(*ip) && !ip.is_unspecified() && !ip.is_multicast(),
                    "invalid host entry address"
                );
            }
            hosts.insert(host, ips);
        }
        config.hosts = hosts;
        if config.servers.is_empty() {
            config.servers.push(DnsServer {
                tag: "system".into(),
                address: "system".into(),
                bootstrap: None,
                ca_pem: None,
                via: None,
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
            changed: Notify::new(),
            hits: AtomicU64::new(0),
            attempts: AtomicU64::new(0),
            failures: AtomicU64::new(0),
            timeouts: AtomicU64::new(0),
            slow_successes: AtomicU64::new(0),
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

    pub fn export_leases_json(&self, max: usize) -> Option<Vec<u8>> {
        let pool = self.fake.as_ref()?;
        let records = lock(pool).export(Instant::now(), max.min(4096));
        serde_json::to_vec(&records).ok()
    }

    pub fn import_leases_json(&self, data: &[u8]) -> usize {
        let Some(pool) = self.fake.as_ref() else {
            return 0;
        };
        if data.len() > 2 * 1024 * 1024 {
            return 0;
        }
        let Ok(records) = serde_json::from_slice::<Vec<fake::LeaseRecord>>(data) else {
            return 0;
        };
        let count = records.len();
        lock(pool).restore(records, Instant::now());
        count
    }

    pub fn network_changed(&self) {
        // Registering a request and advancing the generation are serialized,
        // so no old fallback can participate in the new generation.
        let mut cache = lock(&self.cache);
        cache.invalidate();
        self.changed.notify_waiters();
        for endpoint in self.servers.values() {
            endpoint.invalidate();
        }
    }

    pub fn stats(&self) -> DnsStats {
        DnsStats {
            hits: self.hits.load(Ordering::Relaxed),
            upstream_attempts: self.attempts.load(Ordering::Relaxed),
            failures: self.failures.load(Ordering::Relaxed),
            timeouts: self.timeouts.load(Ordering::Relaxed),
            slow_successes: self.slow_successes.load(Ordering::Relaxed),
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
        self.decision(self.route(&name))
    }

    fn route(&self, name: &str) -> Option<usize> {
        self.config.rules.iter().position(|r| {
            name == r.suffix
                || name
                    .strip_suffix(&r.suffix)
                    .is_some_and(|p| p.ends_with('.'))
        })
    }

    fn decision(&self, route: Option<usize>) -> DnsDecision<'_> {
        let matched = route.map(|i| &self.config.rules[i]);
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
        let route = self.route(&host);
        let path = self.decision(route);
        let qtype = q.query_type;
        // Synthetic reverse zones are private even after a lease expires.
        if host.ends_with(".arpa")
            && q.name
                .parse_arpa_name()
                .is_ok_and(|net| fake::in_pool(net.addr()))
        {
            return Ok(reply(request));
        }
        if matches!(
            (path.strategy, qtype),
            (Strategy::Ipv4Only, RecordType::AAAA) | (Strategy::Ipv6Only, RecordType::A)
        ) {
            return Ok(reply(request));
        }
        if let Some(ips) = self.config.hosts.get(&host) {
            let mut answer = reply(request);
            if matches!(qtype, RecordType::A | RecordType::AAAA) {
                for ip in ips {
                    match (qtype, ip) {
                        (RecordType::A, IpAddr::V4(v4)) => {
                            answer.add_answer(Record::from_rdata(
                                q.name.clone(),
                                60,
                                RData::A(A(*v4)),
                            ));
                        }
                        (RecordType::AAAA, IpAddr::V6(v6)) => {
                            answer.add_answer(Record::from_rdata(
                                q.name.clone(),
                                60,
                                RData::AAAA(AAAA(*v6)),
                            ));
                        }
                        _ => {}
                    }
                }
            }
            return Ok(answer);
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
        self.real(request, route).await
    }

    async fn real(&self, request: &Message, route: Option<usize>) -> Result<Message> {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(self.config.timeout_ms);
        if let Some(answer) = self.real_once(request, route, None).await? {
            return Ok(answer);
        }
        // Never replay through system DNS, a different resolver, or a group.
        // Private direct resolvers are network-specific unless explicitly opted in.
        let path = self.decision(route);
        let [tag] = path.servers else {
            bail!("DNS network changed");
        };
        let endpoint = &self.servers[tag];
        ensure!(
            endpoint.is_proxied()
                || (self.config.retry_direct_on_handoff
                    && matches!(endpoint, Endpoint::Udp { via: None, .. })),
            "DNS network changed"
        );
        ensure!(
            tokio::time::Instant::now() < deadline,
            "DNS deadline elapsed"
        );
        tokio::time::timeout_at(deadline, self.real_once(request, route, Some(deadline)))
            .await??
            .context("DNS network changed twice")
    }

    // None means a handoff invalidated this generation, never an upstream failure.
    async fn real_once(
        &self,
        request: &Message,
        route: Option<usize>,
        retry_deadline: Option<tokio::time::Instant>,
    ) -> Result<Option<Message>> {
        let q = &request.queries[0];
        let mut key = Key {
            name: canonical(&q.name),
            kind: u16::from(q.query_type),
            dnssec: request.edns.as_ref().is_some_and(|e| e.flags().dnssec_ok),
            cd: request.metadata.checking_disabled,
            rd: request.metadata.recursion_desired,
            route,
            generation: 0,
        };
        let (flight, changed, _permit) = {
            let mut cache = lock(&self.cache);
            key.generation = cache.generation;
            if let Some(response) = cache.get(&key, Instant::now()) {
                self.hits.fetch_add(1, Ordering::Relaxed);
                return Ok(Some(response));
            }
            let permit = self.permits.try_acquire().context("DNS busy")?;
            (cache.coalesce(&key), self.changed.notified(), permit)
        };
        // OnceCell transfers leadership if the initiator is cancelled (for
        // instance the slower half of an automatic A/AAAA race). Followers
        // share the complete failover path, even with caching disabled.
        let mut leader = false;
        let shared = flight
            .get_or_init(|| async {
                leader = true;
                let answer = tokio::select! {
                    biased;
                    _ = changed => None,
                    result = self.exchange(request, &key, retry_deadline) => result.ok(),
                };
                let mut cache = lock(&self.cache);
                if cache.generation != key.generation {
                    return None;
                }
                cache.finish(&key);
                if let Some(answer) = &answer {
                    cache.insert(key.clone(), answer, Instant::now());
                }
                answer
            })
            .await;
        if lock(&self.cache).generation != key.generation {
            return Ok(None);
        }
        if !leader && shared.is_some() {
            self.hits.fetch_add(1, Ordering::Relaxed);
        }
        // Move a single caller's response out of the cell without cloning.
        match Arc::try_unwrap(flight) {
            Ok(cell) => cell.into_inner().flatten(),
            Err(cell) => cell.get().cloned().flatten(),
        }
        .map(Some)
        .context("DNS path failed")
    }

    async fn exchange(
        &self,
        request: &Message,
        key: &Key,
        retry_deadline: Option<tokio::time::Instant>,
    ) -> Result<Message> {
        let path = self.decision(key.route);
        for tag in path.servers {
            ensure!(
                lock(&self.cache).generation == key.generation,
                "DNS network changed"
            );
            let endpoint = &self.servers[tag];
            let mut outgoing = Message::new(rand::random(), MessageType::Query, OpCode::Query);
            outgoing.metadata.recursion_desired = key.rd;
            outgoing.metadata.checking_disabled = key.cd;
            outgoing.queries = request.queries.clone();
            outgoing.edns = edns(request);
            let wire = outgoing.to_vec()?;
            self.attempts.fetch_add(1, Ordering::Relaxed);
            let budget = Duration::from_millis(self.config.timeout_ms);
            // Charge the retry to the original deadline at the upstream
            // boundary, so one shared timeout is counted only once.
            let deadline = retry_deadline.unwrap_or_else(|| tokio::time::Instant::now() + budget);
            let started = tokio::time::Instant::now();
            let result = tokio::time::timeout_at(deadline, async {
                if let Endpoint::Udp { peer, via: None } = endpoint {
                    upstream::configured_udp(*peer, &outgoing, &wire, budget).await
                } else {
                    let bytes = endpoint
                        .exchange(&outgoing, &wire, self.relay.as_deref())
                        .await?;
                    check_response(&outgoing, &bytes)
                }
            })
            .await;
            if result.is_err() {
                self.timeouts.fetch_add(1, Ordering::Relaxed);
            }
            if let Ok(Ok(response)) = result {
                if started.elapsed() >= Duration::from_millis(200) {
                    self.slow_successes.fetch_add(1, Ordering::Relaxed);
                }
                return Ok(response);
            }
            self.failures.fetch_add(1, Ordering::Relaxed);
        }
        bail!("DNS path failed")
    }

    /// Resolve a dial target without consulting FakeIP. Only records on the
    /// requested name's CNAME chain may become socket destinations.
    async fn family(&self, mut name: Name, kind: RecordType) -> Result<Vec<IpAddr>> {
        if let Some(ips) = self.config.hosts.get(&canonical(&name)) {
            let mut out = Vec::new();
            for ip in ips {
                let family = (kind == RecordType::A && ip.is_ipv4())
                    || (kind == RecordType::AAAA && ip.is_ipv6());
                if family
                    && !(self.config.strategy == Strategy::Ipv6Only && ip.to_canonical().is_ipv4())
                    && !out.contains(ip)
                {
                    out.push(*ip);
                }
            }
            return Ok(out);
        }
        // A CNAME chain is a continuation of the original request. Changing
        // resolver groups mid-chain can leak a private alias to the OS resolver.
        let route = self.route(&canonical(&name));
        let mut visited = HashSet::new();
        loop {
            ensure!(
                visited.len() < 9 && visited.insert(name.clone()),
                "CNAME loop"
            );
            let mut query = Message::new(rand::random(), MessageType::Query, OpCode::Query);
            query.metadata.recursion_desired = true;
            query.add_query(Query::query(name.clone(), kind));
            let response = self.real(&query, route).await?;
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
                let mut ips = Vec::new();
                for ip in matching()
                    .filter(|rr| rr.record_type() == kind)
                    .filter_map(|rr| rr.data.ip_addr())
                {
                    if !fake::in_pool(ip)
                        && !(self.config.strategy == Strategy::Ipv6Only
                            && ip.to_canonical().is_ipv4())
                        && !ips.contains(&ip)
                    {
                        ips.push(ip);
                        if ips.len() == 64 {
                            break;
                        }
                    }
                }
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
        Ok(self.resolve_for_dial(host).await?.0)
    }

    /// Keep the slower Auto lookup alive for socket setup. Dropping the
    /// returned future cancels it without spawning detached resolver work.
    pub async fn resolve_for_dial(
        &self,
        host: &str,
    ) -> Result<(Vec<IpAddr>, Option<PendingFamily<'_>>)> {
        let synthetic;
        let host = if let Ok(ip) = host.parse::<IpAddr>() {
            match self.reverse(ip)? {
                None => return Ok((vec![ip], None)),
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
            Strategy::Ipv4Only => return Ok((ipv4.await?, None)),
            Strategy::Ipv6Only => return Ok((ipv6.await?, None)),
            Strategy::Ipv4First => tokio::join!(ipv4, ipv6),
            Strategy::Ipv6First => tokio::join!(ipv6, ipv4),
            Strategy::Auto => {
                let (mut ipv4, mut ipv6) = (Box::pin(ipv4), Box::pin(ipv6));
                let (first, mut other) = tokio::select! {
                    result = &mut ipv4 => (result, ipv6),
                    result = &mut ipv6 => (result, ipv4),
                };
                let Ok(ips) = first else {
                    return Ok((other.await?, None));
                };
                match timeout(Duration::from_millis(75), &mut other).await {
                    Ok(second) => (Ok(ips), second),
                    Err(_) => return Ok((ips, Some(other))),
                }
            }
        };
        let mut ips = first.unwrap_or_default();
        let mut rest = second.unwrap_or_default().into_iter();
        // Dialers cap the candidate list at eight. Preserve another family
        // even if the primary family alone fills every available slot.
        if let Some(other) = rest.next() {
            let primary = if self.config.strategy == Strategy::Auto {
                1
            } else {
                7
            };
            ips.insert(primary.min(ips.len()), other);
        }
        ips.extend(rest);
        ensure!(!ips.is_empty(), "no available DNS addresses");
        Ok((ips, None))
    }
}
