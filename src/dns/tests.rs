use super::*;
use hickory_proto::rr::rdata::{CNAME, SOA};
use serde_json::{Value, json};
use std::net::{Ipv4Addr, Ipv6Addr};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, UdpSocket},
};

fn query(host: &str, kind: RecordType) -> Message {
    let mut request = Message::new(11, MessageType::Query, OpCode::Query);
    request.metadata.recursion_desired = true;
    request.add_query(Query::query(Name::from_ascii(host).unwrap(), kind));
    request
}
fn address(host: Name, kind: RecordType) -> Record {
    let data = match kind {
        RecordType::A => RData::A(A(Ipv4Addr::new(192, 0, 2, 1))),
        RecordType::AAAA => RData::AAAA(AAAA("2001:db8::1".parse::<Ipv6Addr>().unwrap())),
        _ => panic!("expected A/AAAA"),
    };
    Record::from_rdata(host, 30, data)
}
fn response(wire: &[u8]) -> Message {
    let request = Message::from_vec(wire).unwrap();
    let q = &request.queries[0];
    let mut response = reply(&request);
    response.add_answer(address(q.name.clone(), q.query_type));
    response
}
fn config(value: Value) -> DnsConfig {
    serde_json::from_value(value).unwrap()
}
async fn ask(dns: &Dns, host: &str, kind: RecordType) -> Message {
    let q = query(host, kind).to_vec().unwrap();
    Message::from_vec(&dns.query(&q).await.unwrap()).unwrap()
}
struct Relay;
#[async_trait::async_trait]
impl DnsRelay for Relay {
    async fn exchange(&self, via: &str, wire: &[u8]) -> Result<Vec<u8>> {
        tokio::task::yield_now().await;
        let mut answer = response(wire);
        match via {
            "broken" => answer.metadata.id ^= 1,
            "wrong" => answer.queries[0].name = Name::from_ascii("other.test.")?,
            "proxy" => {}
            "large" => answer.answers = vec![answer.answers[0].clone(); 70],
            "many" => {
                let q = &answer.queries[0];
                if q.query_type == RecordType::A {
                    answer.answers = (1..=16)
                        .flat_map(|n| {
                            std::iter::repeat_n(
                                Record::from_rdata(
                                    q.name.clone(),
                                    30,
                                    RData::A(A(Ipv4Addr::new(192, 0, 2, n))),
                                ),
                                2,
                            )
                        })
                        .collect();
                }
            }
            "empty" => {
                answer.answers.clear();
                answer.metadata.response_code = ResponseCode::NXDomain;
            }
            "cname" => {
                let q = &answer.queries[0];
                let alias = Name::from_ascii("target.test.")?;
                answer.answers = vec![
                    Record::from_rdata(q.name.clone(), 30, RData::CNAME(CNAME(alias.clone()))),
                    Record::from_rdata(
                        Name::from_ascii("unrelated.test.")?,
                        30,
                        RData::A(A(Ipv4Addr::LOCALHOST)),
                    ),
                    address(alias, q.query_type),
                ];
            }
            "cycle" => {
                let name = answer.queries[0].name.clone();
                answer.answers = vec![Record::from_rdata(
                    name.clone(),
                    30,
                    RData::CNAME(CNAME(name)),
                )];
            }
            _ => bail!("unexpected relay"),
        }
        Ok(answer.to_vec()?)
    }
}
#[test]
fn explicit_bootstrap_and_relay_validation() {
    for bad in [
        json!({"servers":[{"tag":"x","address":"http://127.0.0.1"}]}),
        json!({"servers":[{"tag":"x","address":"https://dns.test/dns-query"}]}),
        json!({"servers":[{"tag":"x","address":"tls://dns.test"}]}),
        json!({"servers":[{"tag":"x","address":"udp://198.18.1.2"}]}),
        json!({"servers":[{"tag":"x","address":"lyris://direct"}]}),
        json!({"servers":[{"tag":"x","address":"system"},{"tag":"x","address":"system"}]}),
        json!({"rules":[{"suffix":"example.test","servers":["missing"]}]}),
        json!({"fake_ip":{"ttl":0}}),
        json!({"cache_capacity":65536}),
    ] {
        assert!(Dns::new(config(bad)).is_err());
    }
    let dns = Dns::new(config(
        json!({"servers":[{"tag":"local","address":"udp://127.0.0.1:1053"}]}),
    ))
    .unwrap();
    assert!(
        dns.check_listener("127.0.0.1:1053".parse().unwrap())
            .is_err()
    );
    assert!(
        dns.check_listener("127.0.0.1:1054".parse().unwrap())
            .is_ok()
    );
}

#[tokio::test]
async fn leases_exist_before_first_connection_and_survive_network_change() {
    let mut c = DnsConfig::tunnel();
    c.fake_ip = Some(Default::default());
    let dns = Dns::new(c.clone()).unwrap().with_relay(Arc::new(Relay));
    let (a, b, aaaa) = tokio::join!(
        ask(&dns, "Portal.Test.", RecordType::A),
        ask(&dns, "portal.test", RecordType::A),
        ask(&dns, "portal.test", RecordType::AAAA)
    );
    let v4 = a.answers[0].data.ip_addr().unwrap();
    let v6 = aaaa.answers[0].data.ip_addr().unwrap();
    assert_eq!(b.answers[0].data.ip_addr(), Some(v4));
    assert!(v4.is_ipv4() && v6.is_ipv6());
    assert!(fake::in_pool(v4) && fake::in_pool(v6));
    assert_eq!(dns.reverse(v4).unwrap().as_deref(), Some("portal.test"));
    assert_eq!(dns.stats().upstream_attempts, 0);
    dns.network_changed();
    assert_eq!(dns.reverse(v6).unwrap().as_deref(), Some("portal.test"));
    assert!(dns.reverse("198.18.0.0".parse().unwrap()).is_err());
    assert_eq!(dns.reverse("192.0.2.1".parse().unwrap()).unwrap(), None);
    let real = dns.resolve(&v4.to_string()).await.unwrap();
    assert!(!real.is_empty() && real.iter().all(|addr| !fake::in_pool(*addr)));
    let mut next = Dns::new(c).unwrap();
    next.inherit_leases(&dns);
    assert_eq!(next.reverse(v4).unwrap().unwrap(), "portal.test");
    for kind in [RecordType::HTTPS, RecordType::SVCB] {
        assert!(ask(&next, "portal.test", kind).await.answers.is_empty());
    }
}

#[test]
fn expiry_is_bounded_and_active_leases_are_not_evicted() {
    let mut pool = Leases::new(FakeIpConfig {
        capacity: 1,
        ttl: 2,
        grace: 30,
    })
    .unwrap();
    let start = Instant::now();
    let ip = pool.allocate("alpha.test".into(), false, start).unwrap();
    assert!(pool.allocate("beta.test".into(), false, start).is_err());
    assert_eq!(
        pool.reverse(ip, start + Duration::from_secs(29)).unwrap(),
        "alpha.test"
    );
    assert!(pool.reverse(ip, start + Duration::from_secs(65)).is_err());
    assert_ne!(
        pool.allocate("beta.test".into(), false, start + Duration::from_secs(66))
            .unwrap(),
        ip
    );
}

#[tokio::test]
async fn split_dns_fails_over_without_falling_back_on_nxdomain() {
    let c = config(json!({
        "servers":[{"tag":"bad_id","address":"lyris://broken"},{"tag":"bad_name","address":"lyris://wrong"},{"tag":"exit","address":"lyris://proxy"},{"tag":"negative","address":"lyris://empty"}],
        "default":["bad_id","bad_name","exit"],
        "rules":[{"suffix":"example.test","servers":["negative","exit"]}]
    }));
    let dns = Dns::new(c).unwrap().with_relay(Arc::new(Relay));
    assert_eq!(dns.explain("x.example.TEST.").suffix, Some("example.test"));
    assert_eq!(
        ask(&dns, "x.example.test", RecordType::A)
            .await
            .metadata
            .response_code,
        ResponseCode::NXDomain
    );
    assert_eq!(dns.stats().upstream_attempts, 1);
    assert_eq!(
        ask(&dns, "notexample.test", RecordType::A)
            .await
            .answers
            .len(),
        1
    );
    assert_eq!(dns.stats().upstream_attempts, 4);
    assert_eq!(dns.stats().failures, 2);
}

#[tokio::test]
async fn cache_coalesces_and_restores_transaction_ids() {
    let dns = Arc::new(
        Dns::new(DnsConfig::tunnel())
            .unwrap()
            .with_relay(Arc::new(Relay)),
    );
    let mut jobs = tokio::task::JoinSet::new();
    for id in 1..=40 {
        let dns = dns.clone();
        jobs.spawn(async move {
            let mut q = query("www.test.", RecordType::A);
            q.metadata.id = id;
            let bytes = dns.query(&q.to_vec().unwrap()).await.unwrap();
            let msg = Message::from_vec(&bytes).unwrap();
            assert_eq!(msg.metadata.id, id);
            assert_eq!(msg.answers.len(), 1);
        });
    }
    while let Some(res) = jobs.join_next().await {
        res.unwrap();
    }
    assert_eq!(dns.stats().upstream_attempts, 1);
    assert_eq!(dns.stats().hits, 39);
    assert_eq!(dns.associations("192.0.2.1".parse().unwrap()), ["www.test"]);
    dns.network_changed();
    ask(&dns, "www.test.", RecordType::A).await;
    assert_eq!(dns.stats().upstream_attempts, 2);
}

#[test]
fn ttl_and_negative_soa_expire_on_monotonic_time() {
    let mut cache = Cache::new(2);
    let host = Name::from_ascii("example.test.").unwrap();
    let key = Key {
        name: "example.test".into(),
        kind: 1,
        dnssec: false,
        rd: true,
        cd: false,
        route: None,
        generation: 0,
    };
    let mut answer = response(&query("example.test.", RecordType::A).to_vec().unwrap());
    let start = Instant::now();
    cache.insert(key.clone(), &answer, start);
    assert_eq!(
        cache
            .get(&key, start + Duration::from_secs(20))
            .unwrap()
            .answers[0]
            .ttl,
        10
    );
    assert!(cache.get(&key, start + Duration::from_secs(30)).is_none());
    answer.answers.clear();
    answer.metadata.response_code = ResponseCode::NXDomain;
    answer.add_authority(Record::from_rdata(
        host.clone(),
        40,
        RData::SOA(SOA::new(host.clone(), host, 1, 1, 1, 1, 3)),
    ));
    cache.insert(key.clone(), &answer, start);
    assert!(cache.get(&key, start + Duration::from_secs(2)).is_some());
    assert!(cache.get(&key, start + Duration::from_secs(3)).is_none());
    cache.invalidate();
    cache.insert(key.clone(), &answer, start);
    assert!(cache.get(&key, start).is_none());
}

#[tokio::test]
async fn auto_preference_and_cname_chain_filtering() {
    for (strategy, v4, len) in [
        (Strategy::Ipv4Only, true, 1),
        (Strategy::Ipv6Only, false, 1),
        (Strategy::Ipv4First, true, 2),
        (Strategy::Ipv6First, false, 2),
    ] {
        let mut c = DnsConfig::tunnel();
        c.servers[0].address = "lyris://cname".into();
        c.strategy = strategy;
        let dns = Dns::new(c).unwrap().with_relay(Arc::new(Relay));
        let addrs = dns.resolve("alias.test").await.unwrap();
        assert_eq!(addrs.len(), len);
        assert_eq!(addrs[0].is_ipv4(), v4);
        assert!(addrs.iter().all(|ip| !ip.is_loopback()));
    }
    let mut c = DnsConfig::tunnel();
    c.servers[0].address = "lyris://cycle".into();
    assert!(
        Dns::new(c)
            .unwrap()
            .with_relay(Arc::new(Relay))
            .resolve("alias.test")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn udp_truncation_preserves_full_message_for_tcp() {
    let mut c = DnsConfig::tunnel();
    c.servers[0].address = "lyris://large".into();
    let dns = Dns::new(c).unwrap().with_relay(Arc::new(Relay));
    let wire = query("large.test", RecordType::A).to_vec().unwrap();
    let truncated = dns.query_udp(&wire).await.unwrap();
    assert!(truncated.len() <= 512);
    assert!(Message::from_vec(&truncated).unwrap().metadata.truncation);
    assert_eq!(
        Message::from_vec(&dns.query(&wire).await.unwrap())
            .unwrap()
            .answers
            .len(),
        70
    );
    assert_eq!(dns.stats().upstream_attempts, 1);
}

#[tokio::test]
async fn malformed_packets_never_reach_an_upstream() {
    let dns = Dns::new(DnsConfig::tunnel()).unwrap();
    let q = query("alpha.test.", RecordType::A).to_vec().unwrap();
    for i in 0..q.len() {
        assert!(dns.query(&q[..i]).await.is_err());
    }
    assert!(dns.query(&vec![0; 4097]).await.is_err());
    assert!(
        dns.query(&[0, 1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0xc0, 12, 0, 1, 0, 1])
            .await
            .is_err()
    );
    for kind in [RecordType::ANY, RecordType::AXFR, RecordType::IXFR] {
        assert!(
            dns.query(&query("alpha.test", kind).to_vec().unwrap())
                .await
                .is_err()
        );
    }
    assert_eq!(dns.stats().upstream_attempts, 0);
    assert_eq!(
        ask(&dns, "alpha.test", RecordType::A)
            .await
            .metadata
            .response_code,
        ResponseCode::ServFail
    );
}

async fn serve_frame(mut stream: impl AsyncRead + AsyncWrite + Unpin) {
    let mut query = vec![0; stream.read_u16().await.unwrap() as usize];
    stream.read_exact(&mut query).await.unwrap();
    let data = response(&query).to_vec().unwrap();
    stream.write_u16(data.len() as u16).await.unwrap();
    stream.write_all(&data).await.unwrap();
    stream.shutdown().await.unwrap();
}

#[tokio::test]
async fn udp_retries_tc_on_the_same_upstream_over_tcp() {
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = tcp.local_addr().unwrap();
    let udp = UdpSocket::bind(addr).await.unwrap();
    let task = tokio::spawn(async move {
        let mut buf = [0; 4096];
        let (n, peer) = udp.recv_from(&mut buf).await.unwrap();
        let msg = response(&buf[..n]).truncate();
        udp.send_to(&msg.to_vec().unwrap(), peer).await.unwrap();
        serve_frame(tcp.accept().await.unwrap().0).await;
        serve_frame(tcp.accept().await.unwrap().0).await;
    });
    for scheme in ["udp", "tcp"] {
        let dns = Dns::new(config(
            json!({"servers":[{"tag":"up","address":format!("{scheme}://{addr}")}]}),
        ))
        .unwrap();
        let answer = ask(&dns, "local.test", RecordType::A).await;
        assert_eq!(answer.answers.len(), 1);
        assert!(!answer.metadata.truncation);
    }
    task.await.unwrap();
}

async fn serve_http(mut stream: impl AsyncRead + AsyncWrite + Unpin) {
    let mut header = vec![];
    while !header.ends_with(b"\r\n\r\n") {
        assert!(header.len() < 4096);
        header.push(stream.read_u8().await.unwrap());
    }
    let header = String::from_utf8(header).unwrap().to_ascii_lowercase();
    assert!(header.starts_with("post /dns-query http/1.1"));
    assert!(header.contains("content-type: application/dns-message"));
    let len: usize = header
        .lines()
        .find_map(|h| h.strip_prefix("content-length: "))
        .unwrap()
        .parse()
        .unwrap();
    let mut wire = vec![0; len];
    stream.read_exact(&mut wire).await.unwrap();
    let response = response(&wire).to_vec().unwrap();
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/dns-message\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        response.len()
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(&response).await.unwrap();
    stream.shutdown().await.unwrap();
}

#[tokio::test]
async fn dot_and_doh_verify_identity_against_local_ca() {
    use rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer};
    let key = rcgen::generate_simple_self_signed(vec!["resolver.test".to_owned()]).unwrap();
    let tls = ServerConfig::builder_with_provider(crate::crypto_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![key.cert.der().clone()],
            PrivatePkcs8KeyDer::from(key.signing_key.serialize_der()).into(),
        )
        .unwrap();
    let accept = tokio_rustls::TlsAcceptor::from(Arc::new(tls));
    for https in [false, true] {
        let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = tcp.local_addr().unwrap().port();
        let accept = accept.clone();
        let task = tokio::spawn(async move {
            let socket = tcp.accept().await.unwrap().0;
            let session = accept.accept(socket).await.unwrap();
            if https {
                serve_http(session).await;
            } else {
                serve_frame(session).await;
            }
            let socket = tcp.accept().await.unwrap().0;
            assert!(accept.accept(socket).await.is_err());
        });
        for host in ["resolver.test", "wrong.test"] {
            let addr = if https {
                format!("https://{host}:{port}/dns-query")
            } else {
                format!("tls://{host}:{port}")
            };
            let cfg = config(
                json!({"servers":[{"tag":"up","address":addr,"ca_pem":key.cert.pem(),"bootstrap":"127.0.0.1"}]}),
            );
            let dns = Dns::new(cfg).unwrap();
            let result = ask(&dns, "local.test", RecordType::A).await;
            if host == "resolver.test" {
                assert_eq!(result.answers.len(), 1);
            } else {
                assert_eq!(result.metadata.response_code, ResponseCode::ServFail);
            }
        }
        task.await.unwrap();
    }
}

#[tokio::test]
async fn system_resolves_loopback_without_a_remote_fixture() {
    let dns = Dns::new(DnsConfig::default()).unwrap();
    let ips = dns.resolve("localhost").await.unwrap();
    assert!(ips.iter().all(|ip| ip.is_loopback()));
}

#[tokio::test]
async fn in_flight_results_are_shared_without_caching_or_storing_failures() {
    for (via, code) in [
        ("proxy", ResponseCode::NoError),
        ("empty", ResponseCode::NXDomain),
        ("broken", ResponseCode::ServFail),
    ] {
        let mut cfg = DnsConfig::tunnel();
        cfg.cache_capacity = 0;
        cfg.servers[0].address = format!("lyris://{via}");
        let dns = Dns::new(cfg).unwrap().with_relay(Arc::new(Relay));
        let (first, second, third) = tokio::join!(
            ask(&dns, "dup.test.", RecordType::A),
            ask(&dns, "dup.test.", RecordType::A),
            ask(&dns, "dup.test.", RecordType::A)
        );
        for msg in [first, second, third] {
            assert_eq!(msg.metadata.response_code, code);
        }
        assert_eq!(dns.stats().upstream_attempts, 1);
        assert_eq!(
            ask(&dns, "dup.test.", RecordType::A)
                .await
                .metadata
                .response_code,
            code
        );
        assert_eq!(dns.stats().upstream_attempts, 2);
    }
}

#[derive(Default)]
struct Suspended {
    first_started: Notify,
    count: AtomicU64,
}
#[async_trait::async_trait]
impl DnsRelay for Suspended {
    async fn exchange(&self, via: &str, wire: &[u8]) -> Result<Vec<u8>> {
        assert_eq!(via, "private", "old query reached fallback");
        if self.count.fetch_add(1, Ordering::Relaxed) == 0 {
            self.first_started.notify_one();
            std::future::pending::<()>().await;
        }
        Ok(response(wire).to_vec()?)
    }
}

#[tokio::test]
async fn network_change_cancels_stale_query_and_leader_cancellation_allows_takeover() {
    for change in [false, true] {
        let relay = Arc::new(Suspended::default());
        let dns = Arc::new(
            Dns::new(config(json!({
                "servers": [{"tag":"p","address":"lyris://private"},
                            {"tag":"f","address":"lyris://other"}],
                "default":["p","f"],"timeout_ms":15000
            })))
            .unwrap()
            .with_relay(relay.clone()),
        );
        let engine = dns.clone();
        let leader = tokio::spawn(async move { ask(&engine, "wait.test", RecordType::A).await });
        relay.first_started.notified().await;
        let waiter = ask(&dns, "wait.test", RecordType::A);
        tokio::pin!(waiter);
        tokio::select! {
            biased;
            _ = &mut waiter => panic!("duplicate query did not join"),
            _ = tokio::task::yield_now() => (),
        }
        if change {
            dns.network_changed();
            let first = timeout(Duration::from_secs(2), leader)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(first.metadata.response_code, ResponseCode::ServFail);
            let second = timeout(Duration::from_secs(2), waiter).await.unwrap();
            assert_eq!(second.metadata.response_code, ResponseCode::ServFail);
            assert_eq!(dns.stats().upstream_attempts, 1);
            assert_eq!(ask(&dns, "wait.test", RecordType::A).await.answers.len(), 1);
        } else {
            leader.abort();
            assert!(leader.await.unwrap_err().is_cancelled());
            let second = timeout(Duration::from_secs(2), waiter).await.unwrap();
            assert_eq!(second.answers.len(), 1);
        }
        assert_eq!(dns.stats().upstream_attempts, 2);
        assert_eq!(dns.permits.available_permits(), 256);
    }
}

struct SplitAlias;
#[async_trait::async_trait]
impl DnsRelay for SplitAlias {
    async fn exchange(&self, via: &str, wire: &[u8]) -> Result<Vec<u8>> {
        let mut msg = response(wire);
        let q = &msg.queries[0];
        msg.answers = vec![match (via, canonical(&q.name).as_str()) {
            ("private", "alias.corp") => Record::from_rdata(
                q.name.clone(),
                30,
                RData::CNAME(CNAME(Name::from_ascii("target.other.")?)),
            ),
            ("private", "target.other") => address(q.name.clone(), q.query_type),
            ("public", "target.other") => Record::from_rdata(
                q.name.clone(),
                30,
                RData::A(A(Ipv4Addr::new(192, 0, 2, 55))),
            ),
            _ => bail!("unexpected resolver"),
        }];
        Ok(msg.to_vec()?)
    }
}

#[tokio::test]
async fn cname_continuations_stay_on_the_originating_path_and_cache_partition() {
    let dns = Dns::new(config(json!({
        "servers": [{"tag":"ordinary","address":"lyris://public"},
                    {"tag":"restricted","address":"lyris://private"}],
        "rules":[{"suffix":"corp","servers":["restricted"]}],
        "strategy":"ipv4_only"
    })))
    .unwrap()
    .with_relay(Arc::new(SplitAlias));
    for _ in 0..2 {
        assert_eq!(
            dns.resolve("target.other").await.unwrap(),
            [Ipv4Addr::new(192, 0, 2, 55)]
        );
        assert_eq!(
            dns.resolve("alias.corp").await.unwrap(),
            [Ipv4Addr::new(192, 0, 2, 1)]
        );
    }
    assert_eq!(dns.stats().upstream_attempts, 3);
}

#[tokio::test]
async fn synthetic_reverse_names_never_leave_and_real_answers_cannot_alias_leases() {
    let dns = Dns::new(DnsConfig::tunnel()).unwrap();
    for ip in ["198.18.9.7", "2001:2::af", "::ffff:198.19.3.4"] {
        let address: IpAddr = ip.parse().unwrap();
        let reverse = Name::from(address).to_ascii().to_ascii_uppercase();
        let msg = ask(&dns, &reverse, RecordType::PTR).await;
        assert_eq!(msg.metadata.response_code, ResponseCode::NoError);
        assert!(msg.answers.is_empty());
        let q = query(
            "other.test.",
            if address.is_ipv4() {
                RecordType::A
            } else {
                RecordType::AAAA
            },
        );
        let mut answer = reply(&q);
        let data = match address {
            IpAddr::V4(ip) => RData::A(A(ip)),
            IpAddr::V6(ip) => RData::AAAA(AAAA(ip)),
        };
        answer.add_answer(Record::from_rdata(q.queries[0].name.clone(), 30, data));
        assert!(check_response(&q, &answer.to_vec().unwrap()).is_err());
    }
    assert_eq!(dns.stats().upstream_attempts, 0);
}

#[tokio::test]
async fn both_families_survive_the_dial_candidate_limit() {
    for strategy in [Strategy::Auto, Strategy::Ipv4First, Strategy::Ipv6First] {
        let mut cfg = DnsConfig::tunnel();
        cfg.servers[0].address = "lyris://many".into();
        cfg.strategy = strategy;
        let dns = Dns::new(cfg).unwrap().with_relay(Arc::new(Relay));
        let ips = dns.resolve("many.test").await.unwrap();
        assert_eq!(ips.len(), 17);
        assert!(ips.iter().take(8).any(IpAddr::is_ipv4));
        assert!(ips.iter().take(8).any(IpAddr::is_ipv6));
    }
}

#[tokio::test]
async fn node_bootstrap_falls_back_to_tcp_and_rejects_unrelated_addresses() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let peer = listener.local_addr()?;
    let _silent_udp = UdpSocket::bind(peer).await?;
    let server = async {
        let (mut stream, _) = listener.accept().await?;
        let mut req = vec![0; stream.read_u16().await? as usize];
        stream.read_exact(&mut req).await?;
        let mut msg = response(&req);
        msg.add_answer(Record::from_rdata(
            Name::from_ascii("other.test.")?,
            1,
            RData::A(A(Ipv4Addr::LOCALHOST)),
        ));
        let data = msg.to_vec()?;
        stream.write_u16(data.len() as u16).await?;
        stream.write_all(&data).await?;
        Ok::<_, anyhow::Error>(())
    };
    let ((ips, ttl), ()) = tokio::try_join!(bootstrap_node(peer, "node.test"), server)?;
    assert_eq!(ips, vec!["192.0.2.1".parse::<IpAddr>()?]);
    assert_eq!(ttl, 30);
    Ok(())
}

#[tokio::test]
async fn node_bootstrap_retries_aaaa_after_empty_a() -> Result<()> {
    let socket = UdpSocket::bind("127.0.0.1:0").await?;
    let peer = socket.local_addr()?;
    let server = async {
        let mut buf = [0; 512];
        for kind in [RecordType::A, RecordType::AAAA] {
            let (n, from) = socket.recv_from(&mut buf).await?;
            let msg = Message::from_vec(&buf[..n])?;
            assert_eq!(msg.queries[0].query_type, kind);
            let answer = if kind == RecordType::A {
                reply(&msg)
            } else {
                response(&buf[..n])
            };
            socket.send_to(&answer.to_vec()?, from).await?;
        }
        Ok::<_, anyhow::Error>(())
    };
    let ((ips, ttl), ()) = tokio::try_join!(bootstrap_node(peer, "node.test"), server)?;
    assert_eq!(ips, vec!["2001:db8::1".parse::<IpAddr>()?]);
    assert_eq!(ttl, 30);
    Ok(())
}

#[tokio::test]
async fn silent_configured_udp_can_use_tcp_on_same_port() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let udp = UdpSocket::bind(addr).await?;
    let dns = Dns::new(config(
        json!({"timeout_ms":1200,"servers":[{"tag":"up","address":format!("udp://{addr}")}]}),
    ))?;
    let server = async {
        let mut buf = [0; 512];
        udp.recv_from(&mut buf).await?;
        serve_frame(listener.accept().await?.0).await;
        Ok::<_, anyhow::Error>(())
    };
    let check = async {
        let msg = ask(&dns, "local.test", RecordType::A).await;
        assert_eq!(msg.answers.len(), 1);
        Ok::<_, anyhow::Error>(())
    };
    timeout(Duration::from_secs(2), async {
        tokio::try_join!(server, check)
    })
    .await??;
    Ok(())
}

#[tokio::test]
async fn late_udp_survives_mismatched_tcp_reply() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let udp = UdpSocket::bind(addr).await?;
    let dns = Dns::new(config(
        json!({"timeout_ms":1500,"servers":[{"tag":"up","address":format!("udp://{addr}")}]}),
    ))?;
    let server = async {
        let mut buf = [0; 512];
        let (size, peer) = udp.recv_from(&mut buf).await?;
        let (mut stream, _) = listener.accept().await?;
        let mut query = vec![0; stream.read_u16().await? as usize];
        stream.read_exact(&mut query).await?;
        assert_eq!(query, buf[..size]);
        let mut wrong = response(&query).to_vec()?;
        wrong[0] ^= 1;
        stream.write_u16(wrong.len() as u16).await?;
        stream.write_all(&wrong).await?;
        stream.shutdown().await?;
        tokio::time::sleep(Duration::from_millis(30)).await;
        udp.send_to(&response(&query).to_vec()?, peer).await?;
        Ok::<_, anyhow::Error>(())
    };
    let check = async {
        let msg = ask(&dns, "local.test", RecordType::A).await;
        assert_eq!(msg.answers.len(), 1);
        Ok::<_, anyhow::Error>(())
    };
    timeout(Duration::from_secs(3), async {
        tokio::try_join!(server, check)
    })
    .await??;
    Ok(())
}

#[tokio::test]
async fn via_proxy_tunnels_udp_and_doh() -> Result<()> {
    for bad in [
        json!({"servers":[{"tag":"x","address":"system","via":"proxy"}]}),
        json!({"servers":[{"tag":"x","address":"lyris://proxy","via":"proxy"}]}),
        json!({"servers":[{"tag":"x","address":"udp://8.8.8.8","via":"direct"}]}),
    ] {
        assert!(Dns::new(config(bad)).is_err());
    }
    struct TcpRelay(SocketAddr);
    #[async_trait::async_trait]
    impl DnsRelay for TcpRelay {
        async fn exchange(&self, _via: &str, _wire: &[u8]) -> Result<Vec<u8>> {
            bail!("unexpected direct relay")
        }
        async fn dial_tcp(&self, via: &str, peer: SocketAddr) -> Result<BoxDnsStream> {
            assert_eq!(via, "proxy");
            assert_eq!(peer.ip(), IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)));
            Ok(Box::new(tokio::net::TcpStream::connect(self.0).await?))
        }
    }
    // 1. UDP server configured with via="proxy" tunnels over TCP through the relay.
    let tcp_dns = TcpListener::bind("127.0.0.1:0").await?;
    let tcp_addr = tcp_dns.local_addr()?;
    let dns = Dns::new(config(json!({
        "servers":[{"tag":"g","address":"udp://8.8.8.8:53","via":"proxy"}]
    })))?
    .with_relay(Arc::new(TcpRelay(tcp_addr)));
    let server = async {
        let (stream, _) = tcp_dns.accept().await?;
        serve_frame(stream).await;
        Ok::<_, anyhow::Error>(())
    };
    let check = async {
        let msg = ask(&dns, "proxied.test", RecordType::A).await;
        assert_eq!(msg.answers.len(), 1);
        Ok::<_, anyhow::Error>(())
    };
    timeout(Duration::from_secs(2), async {
        tokio::try_join!(server, check)
    })
    .await??;

    // 2. DoH server configured with via="proxy" runs TLS 1.3 + HTTP/1.1 POST over relay.dial_tcp.
    let cert = rcgen::generate_simple_self_signed(vec!["dns.google".to_owned()])?;
    let pem = cert.cert.pem();
    let key = rustls::pki_types::PrivateKeyDer::try_from(cert.signing_key.serialize_der())
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut tls_cfg = rustls::ServerConfig::builder_with_provider(crate::crypto_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(vec![cert.cert.der().clone()], key)?;
    tls_cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls_cfg));
    let doh_srv = TcpListener::bind("127.0.0.1:0").await?;
    let doh_addr = doh_srv.local_addr()?;
    let doh_dns = Dns::new(config(json!({
        "servers":[{
            "tag":"g",
            "address":"https://dns.google/dns-query",
            "bootstrap":"8.8.8.8",
            "ca_pem": pem,
            "via":"proxy"
        }]
    })))?
    .with_relay(Arc::new(TcpRelay(doh_addr)));
    let doh_server = async {
        let (sock, _) = doh_srv.accept().await?;
        let mut tls = acceptor.accept(sock).await?;
        let mut req = Vec::new();
        let mut b = [0u8; 256];
        let hdr_end = loop {
            let n = tls.read(&mut b).await?;
            req.extend_from_slice(&b[..n]);
            if let Some(pos) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let hdrs = std::str::from_utf8(&req[..hdr_end])?;
        assert!(hdrs.starts_with("POST /dns-query HTTP/1.1\r\n"));
        let len: usize = hdrs
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.eq_ignore_ascii_case("content-length")
                    .then(|| v.trim().parse().ok())?
            })
            .unwrap();
        let mut body = req[hdr_end..].to_vec();
        while body.len() < len {
            let n = tls.read(&mut b).await?;
            body.extend_from_slice(&b[..n]);
        }
        let ans = response(&body[..len]).to_vec()?;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/dns-message\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            ans.len()
        );
        tls.write_all(resp.as_bytes()).await?;
        tls.write_all(&ans).await?;
        tls.shutdown().await?;
        Ok::<_, anyhow::Error>(())
    };
    let doh_check = async {
        let msg = ask(&doh_dns, "doh.test", RecordType::A).await;
        assert_eq!(msg.answers.len(), 1);
        Ok::<_, anyhow::Error>(())
    };
    timeout(Duration::from_secs(3), async {
        tokio::try_join!(doh_server, doh_check)
    })
    .await??;
    Ok(())
}

#[tokio::test]
async fn host_overrides_answer_before_fakeip_and_feed_dialing() -> Result<()> {
    let dns = Dns::new(config(json!({
        "servers": [{"tag": "default", "address": "udp://192.0.2.53"}],
        "hosts": {"a.com": ["1.1.1.1"], "V6.Test.": ["2001:db8::5"]},
        "fake_ip": {"ttl": 5}
    })))?;
    let a = ask(&dns, "a.com", RecordType::A).await;
    assert_eq!(a.answers.len(), 1);
    assert_eq!(
        a.answers[0].data.ip_addr(),
        Some("1.1.1.1".parse().unwrap())
    );
    let aaaa = ask(&dns, "a.com", RecordType::AAAA).await;
    assert!(aaaa.answers.is_empty());
    let v6 = ask(&dns, "v6.test", RecordType::AAAA).await;
    assert_eq!(
        v6.answers[0].data.ip_addr(),
        Some("2001:db8::5".parse().unwrap())
    );
    let https = ask(&dns, "a.com", RecordType::HTTPS).await;
    assert!(https.answers.is_empty());
    // Other names still receive synthetic answers.
    let other = ask(&dns, "other.test", RecordType::A).await;
    assert!(other.answers[0].data.ip_addr().is_some_and(fake::in_pool));
    // Direct dials resolve overridden names from the table.
    assert_eq!(
        dns.resolve("a.com").await?,
        vec!["1.1.1.1".parse::<IpAddr>()?]
    );
    assert_eq!(
        dns.resolve("v6.test").await?,
        vec!["2001:db8::5".parse::<IpAddr>()?]
    );
    for bad in [
        json!({"hosts": {"": ["1.1.1.1"]}}),
        json!({"hosts": {"..": ["1.1.1.1"]}}),
        json!({"hosts": {"a.com": []}}),
        json!({"hosts": {"a.com": ["198.18.0.1"]}}),
        json!({"hosts": {"a.com": ["224.0.0.1"]}}),
    ] {
        let mut value = bad;
        value["servers"] = json!([{"tag": "default", "address": "udp://192.0.2.53"}]);
        assert!(Dns::new(config(value)).is_err());
    }
    Ok(())
}
