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
