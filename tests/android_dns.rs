use anyhow::Result;
use hickory_proto::{
    op::{Message, MessageType, OpCode, Query},
    rr::{Name, RData, Record, RecordType, rdata::A},
};
use lyris::dns::{BoxDnsStream, Dns, DnsConfig, DnsRelay, FakeIpConfig, Strategy};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn android_preset(name: &str) -> DnsConfig {
    // Exercise the actual preset emitted by Android, including its timeout.
    let profile = include_str!("../client/android/app/src/main/java/org/lyris/client/Profile.kt");
    let preset = profile
        .split_once(format!("const val {name} = \"\"\"").as_str())
        .unwrap()
        .1
        .split_once("\"\"\"")
        .unwrap()
        .0;
    let mut cfg: DnsConfig = serde_json::from_str(preset).unwrap();
    cfg.strategy = Strategy::Ipv4Only;
    cfg.fake_ip = Some(FakeIpConfig::default());
    cfg
}

#[tokio::test]
async fn split_dns_works_without_a_proxy() -> Result<()> {
    let mut cfg = android_preset("SPLIT_DNS");
    assert_eq!(cfg.servers.len(), 1);
    assert_eq!(cfg.servers[0].address, "udp://223.5.5.5");
    assert!(cfg.servers[0].via.is_none());
    assert_eq!(cfg.timeout_ms, 3000);
    // Substitute a loopback resolver so this test sends no external DNS.
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    cfg.servers[0].address = format!("udp://{}", socket.local_addr()?);
    let dns = Dns::new(cfg)?;
    let respond = async {
        let mut buf = [0; 4096];
        let (n, from) = socket.recv_from(&mut buf).await?;
        let mut reply = Message::from_vec(&buf[..n])?;
        reply.metadata.message_type = MessageType::Response;
        let name = reply.queries[0].name.clone();
        reply.add_answer(Record::from_rdata(name, 60, RData::A(A::new(192, 0, 2, 2))));
        socket.send_to(&reply.to_vec()?, from).await?;
        Ok::<_, anyhow::Error>(())
    };
    let (ips, ()) = tokio::try_join!(dns.resolve("example.org"), respond)?;
    assert_eq!(ips[0].to_string(), "192.0.2.2");
    Ok(())
}

struct ColdRelay;

#[async_trait::async_trait]
impl DnsRelay for ColdRelay {
    async fn exchange(&self, _: &str, _: &[u8]) -> Result<Vec<u8>> {
        panic!("automatic DNS must use the configured proxy destination")
    }

    async fn dial_tcp(&self, via: &str, peer: SocketAddr) -> Result<BoxDnsStream> {
        assert_eq!(via, "proxy");
        assert_eq!(peer, "223.5.5.5:53".parse::<SocketAddr>()?);
        // Simulate H3 setup timing out before H2 becomes usable.
        tokio::time::sleep(Duration::from_millis(4200)).await;
        Ok(answer_stream())
    }
}

fn answer_stream() -> BoxDnsStream {
    let (client, mut server) = tokio::io::duplex(4096);
    tokio::spawn(async move {
        let mut buf = vec![0; server.read_u16().await.unwrap() as usize];
        server.read_exact(&mut buf).await.unwrap();
        let mut reply = Message::from_vec(&buf).unwrap();
        reply.metadata.message_type = MessageType::Response;
        let name = reply.queries[0].name.clone();
        reply.add_answer(Record::from_rdata(name, 60, RData::A(A::new(192, 0, 2, 1))));
        let data = reply.to_vec().unwrap();
        server.write_u16(data.len() as u16).await.unwrap();
        server.write_all(&data).await.unwrap();
    });
    Box::new(client)
}

#[tokio::test]
async fn cold_proxy_resolves_once_for_concurrent_dials() -> Result<()> {
    let dns = Dns::new(android_preset("PROXY_DNS"))?.with_relay(Arc::new(ColdRelay));
    let (a, b) = tokio::join!(dns.resolve("example.org"), dns.resolve("example.org"));
    assert_eq!(a?[0].to_string(), "192.0.2.1");
    assert_eq!(b?[0].to_string(), "192.0.2.1");
    assert_eq!(dns.stats().upstream_attempts, 1);
    assert_eq!(dns.stats().failures, 0);
    Ok(())
}

#[tokio::test]
async fn fake_ip_survives_network_change_without_upstream() -> Result<()> {
    let dns = Dns::new(android_preset("PROXY_DNS"))?;
    let mut query = Message::new(1, MessageType::Query, OpCode::Query);
    query.add_query(Query::query(
        Name::from_ascii("example.org.")?,
        RecordType::A,
    ));
    let result = Message::from_vec(&dns.query_udp(&query.to_vec()?).await?)?;
    let ip = result.answers[0].data.ip_addr().unwrap();
    dns.network_changed();
    assert_eq!(dns.reverse(ip)?.as_deref(), Some("example.org"));
    assert_eq!(dns.stats().upstream_attempts, 0);
    Ok(())
}

#[tokio::test]
async fn short_deadline_reports_timeout_without_direct_retry() -> Result<()> {
    let mut cfg = android_preset("PROXY_DNS");
    cfg.timeout_ms = 50;
    let dns = Dns::new(cfg)?.with_relay(Arc::new(ColdRelay));
    assert!(dns.resolve("example.org").await.is_err());
    let stats = dns.stats();
    assert_eq!(stats.upstream_attempts, 1);
    assert_eq!(stats.failures, 1);
    assert_eq!(stats.timeouts, 1);
    Ok(())
}

// Stall the first tunnel until the test explicitly switches networks.
struct HandoffRelay(std::sync::atomic::AtomicUsize);

#[async_trait::async_trait]
impl DnsRelay for HandoffRelay {
    async fn exchange(&self, _: &str, _: &[u8]) -> Result<Vec<u8>> {
        panic!("unexpected DNS route")
    }

    async fn dial_tcp(&self, via: &str, peer: SocketAddr) -> Result<BoxDnsStream> {
        assert_eq!(via, "proxy");
        assert_eq!(peer, "223.5.5.5:53".parse::<SocketAddr>()?);
        if self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 {
            return std::future::pending().await;
        }
        Ok(answer_stream())
    }
}

#[tokio::test]
async fn handoff_restarts_shared_lookup_on_new_network() -> Result<()> {
    let dns = Dns::new(android_preset("PROXY_DNS"))?
        .with_relay(Arc::new(HandoffRelay(Default::default())));
    let mut first = Box::pin(dns.resolve("example.org"));
    let mut second = Box::pin(dns.resolve("example.org"));
    assert!(futures::poll!(&mut first).is_pending());
    assert!(futures::poll!(&mut second).is_pending());
    assert_eq!(dns.stats().upstream_attempts, 1);
    dns.network_changed();
    let (a, b) = tokio::join!(first, second);
    assert_eq!(a?[0].to_string(), "192.0.2.1");
    assert_eq!(b?[0].to_string(), "192.0.2.1");
    assert_eq!(dns.stats().upstream_attempts, 2);
    assert_eq!(dns.stats().failures, 0);
    Ok(())
}

#[tokio::test]
async fn repeated_handoffs_stop_after_one_retry() -> Result<()> {
    let dns = Dns::new(android_preset("PROXY_DNS"))?.with_relay(Arc::new(ColdRelay));
    let mut query = Box::pin(dns.resolve("example.org"));
    for _ in 0..2 {
        assert!(futures::poll!(&mut query).is_pending());
        dns.network_changed();
    }
    assert!(matches!(
        futures::poll!(&mut query),
        std::task::Poll::Ready(Err(_))
    ));
    assert_eq!(dns.stats().upstream_attempts, 2);
    Ok(())
}

#[tokio::test]
async fn handoff_timeout_counts_one_failed_upstream() -> Result<()> {
    let mut cfg = android_preset("PROXY_DNS");
    cfg.timeout_ms = 100;
    let dns = Dns::new(cfg)?.with_relay(Arc::new(ColdRelay));
    let mut query = Box::pin(dns.resolve("example.org"));
    assert!(futures::poll!(&mut query).is_pending());
    dns.network_changed();
    assert!(query.await.is_err());
    let stats = dns.stats();
    assert_eq!(stats.upstream_attempts, 2);
    assert_eq!(stats.failures, 1);
    assert_eq!(stats.timeouts, 1);
    Ok(())
}

#[tokio::test]
async fn handoff_does_not_replay_a_resolver_group() -> Result<()> {
    let mut cfg = android_preset("PROXY_DNS");
    let mut backup = cfg.servers[0].clone();
    backup.tag = "backup".into();
    cfg.default = vec![cfg.servers[0].tag.clone(), backup.tag.clone()];
    cfg.servers.push(backup);
    let dns = Dns::new(cfg)?.with_relay(Arc::new(ColdRelay));
    let mut query = Box::pin(dns.resolve("example.org"));
    assert!(futures::poll!(&mut query).is_pending());
    dns.network_changed();
    assert!(matches!(
        futures::poll!(&mut query),
        std::task::Poll::Ready(Err(_))
    ));
    assert_eq!(dns.stats().upstream_attempts, 1);
    Ok(())
}

#[tokio::test]
async fn split_dns_recovers_lost_datagram_without_tcp() -> Result<()> {
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    let mut cfg = android_preset("SPLIT_DNS");
    cfg.servers[0].address = format!("udp://{}", socket.local_addr()?);
    let dns = Dns::new(cfg)?;
    let host = "p3.douyinpic.com";
    let respond = async {
        let mut buf = [0; 4096];
        let (n, from) = socket.recv_from(&mut buf).await?;
        let first = buf[..n].to_vec();
        // Drop the initial packet. The retry must use the same socket and ID.
        let (n, retry) = socket.recv_from(&mut buf).await?;
        assert_eq!(from, retry);
        assert_eq!(&buf[..n], first);
        let mut reply = Message::from_vec(&first)?;
        reply.metadata.message_type = MessageType::Response;
        let name = reply.queries[0].name.clone();
        reply.add_answer(Record::from_rdata(name, 60, RData::A(A::new(192, 0, 2, 3))));
        socket.send_to(&reply.to_vec()?, from).await?;
        Ok::<_, anyhow::Error>(())
    };
    let (a, b, ()) = tokio::time::timeout(Duration::from_secs(1), async {
        tokio::try_join!(dns.resolve(host), dns.resolve(host), respond)
    })
    .await??;
    assert_eq!(a, b);
    assert_eq!(a[0].to_string(), "192.0.2.3");
    assert_eq!(dns.resolve(host).await?, a);
    assert_eq!(dns.stats().upstream_attempts, 1);
    assert_eq!(dns.stats().failures, 0);
    assert_eq!(dns.stats().slow_successes, 1);
    Ok(())
}

#[tokio::test]
async fn split_dns_rejects_wrong_question_and_uses_same_server_tcp() -> Result<()> {
    let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let udp = tokio::net::UdpSocket::bind(tcp.local_addr()?).await?;
    let mut cfg = android_preset("SPLIT_DNS");
    cfg.servers[0].address = format!("udp://{}", udp.local_addr()?);
    let dns = Dns::new(cfg)?;
    let respond = async {
        let mut buf = [0; 4096];
        let (n, from) = udp.recv_from(&mut buf).await?;
        let mut wrong = Message::from_vec(&buf[..n])?;
        wrong.metadata.message_type = MessageType::Response;
        wrong.queries[0].name = Name::from_ascii("wrong.example")?;
        udp.send_to(&wrong.to_vec()?, from).await?;
        let (mut stream, _) = tcp.accept().await?;
        let mut frame = vec![0; stream.read_u16().await? as usize];
        stream.read_exact(&mut frame).await?;
        assert_eq!(frame, &buf[..n]);
        let mut reply = Message::from_vec(&frame)?;
        reply.metadata.message_type = MessageType::Response;
        let name = reply.queries[0].name.clone();
        reply.add_answer(Record::from_rdata(name, 60, RData::A(A::new(192, 0, 2, 4))));
        let bytes = reply.to_vec()?;
        stream.write_u16(bytes.len() as u16).await?;
        stream.write_all(&bytes).await?;
        Ok::<_, anyhow::Error>(())
    };
    let (ips, ()) = tokio::try_join!(dns.resolve("example.org"), respond)?;
    assert_eq!(ips[0].to_string(), "192.0.2.4");
    Ok(())
}

#[tokio::test]
async fn split_burst_routes_and_recovers_across_network_change() -> Result<()> {
    use lyris::router::{Flow, Router};
    let router = Router::new("mainland", vec![])?;
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    let mut cfg = android_preset("SPLIT_DNS");
    cfg.servers[0].address = format!("udp://{}", socket.local_addr()?);
    let dns = Dns::new(cfg)?;
    let hosts = [
        "aweme.snssdk.com",
        "api.amemv.com",
        "p3.douyinpic.com",
        "p9.douyinpic.com",
        "p3.byteimg.com",
        "p9.pstatp.com",
    ];
    for host in hosts {
        let mut q = Message::new(1, MessageType::Query, OpCode::Query);
        q.add_query(Query::query(Name::from_ascii(host)?, RecordType::A));
        let reply = Message::from_vec(&dns.query_udp(&q.to_vec()?).await?)?;
        let name = dns
            .reverse(reply.answers[0].data.ip_addr().unwrap())?
            .unwrap();
        assert_eq!(name, host);
        for network in ["tcp", "udp"] {
            let decision = router.explain(&Flow {
                host: &name,
                port: 443,
                network,
                inbound: "tproxy",
                uid: Some(10123),
                package: Some("com.ss.android.ugc.aweme"),
            });
            assert_eq!(decision.outbound, "direct", "{host}: {}", decision.reason);
        }
    }
    assert_eq!(dns.stats().upstream_attempts, 0);
    let burst = || {
        futures::future::try_join_all(hosts.iter().cycle().take(48).map(|host| dns.resolve(host)))
    };
    let respond = async {
        let mut buf = [0; 4096];
        // Invalidate all outstanding requests, then answer on the new network.
        for _ in hosts {
            socket.recv_from(&mut buf).await?;
        }
        dns.network_changed();
        for _ in hosts {
            let (n, from) = socket.recv_from(&mut buf).await?;
            let mut reply = Message::from_vec(&buf[..n])?;
            reply.metadata.message_type = MessageType::Response;
            let name = reply.queries[0].name.clone();
            reply.add_answer(Record::from_rdata(name, 60, RData::A(A::new(192, 0, 2, 4))));
            socket.send_to(&reply.to_vec()?, from).await?;
        }
        Ok::<_, anyhow::Error>(())
    };
    let (cold, ()) = tokio::time::timeout(Duration::from_secs(2), async {
        tokio::try_join!(burst(), respond)
    })
    .await??;
    assert_eq!(cold.len(), 48);
    assert_eq!(cold, burst().await?);
    assert_eq!(dns.stats().upstream_attempts, 2 * hosts.len() as u64);
    Ok(())
}

#[tokio::test]
async fn private_direct_dns_is_not_replayed_on_handoff() -> Result<()> {
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    let mut cfg = android_preset("SPLIT_DNS");
    cfg.servers[0].address = format!("udp://{}", socket.local_addr()?);
    cfg.retry_direct_on_handoff = DnsConfig::default().retry_direct_on_handoff;
    let dns = Dns::new(cfg)?;
    let mut query = Box::pin(dns.resolve("private.example"));
    assert!(futures::poll!(&mut query).is_pending());
    dns.network_changed();
    assert!(query.await.is_err());
    assert_eq!(dns.stats().upstream_attempts, 1);
    Ok(())
}

#[tokio::test]
async fn fakeip_leases_survive_a_process_restart_snapshot() -> Result<()> {
    let mut config = android_preset("SPLIT_DNS");
    config.fake_ip = Some(FakeIpConfig {
        capacity: 1024,
        ttl: 5,
        grace: 3600,
    });
    let dns = Dns::new(config.clone())?;
    let q = |host: &str| {
        let mut m = Message::new(7, MessageType::Query, OpCode::Query);
        m.add_query(Query::query(Name::from_ascii(host).unwrap(), RecordType::A));
        m.to_vec().unwrap()
    };
    let r1 = dns.query(&q("avatar1.douyinpic.com")).await?;
    let msg1 = Message::from_vec(&r1).unwrap();
    let ip1 = msg1
        .answers
        .iter()
        .find_map(|rr| rr.data.ip_addr())
        .unwrap();
    assert!(lyris::dns::synthetic(ip1));

    // A brand-new pool starts empty (misses fail), then loads the snapshot.
    let saved = dns.export_leases_json(4096).unwrap();
    let restarted = Dns::new(config)?;
    assert!(restarted.reverse(ip1).is_err());
    assert_eq!(restarted.import_leases_json(&saved), 1);
    assert_eq!(
        restarted.reverse(ip1)?,
        Some("avatar1.douyinpic.com".into())
    );
    // A fresh query for the same name returns the same FakeIP, not a new one.
    let r2 = restarted.query(&q("avatar1.douyinpic.com")).await?;
    let msg2 = Message::from_vec(&r2).unwrap();
    let ip2 = msg2
        .answers
        .iter()
        .find_map(|rr| rr.data.ip_addr())
        .unwrap();
    assert_eq!(ip1, ip2);
    Ok(())
}
