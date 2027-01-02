use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Instant,
};
#[derive(Default)]
pub struct Stats {
    pub network_epoch: AtomicU64,
    pub tx: AtomicU64,
    pub rx: AtomicU64,
    pub rtt_ms: AtomicU64,
    pub quic_fallbacks: AtomicU64,
    pub web_session_timeouts: AtomicU64,
    pub web_header_timeouts: AtomicU64,
    pub web_reply_timeouts: AtomicU64,
    pub h3_fallbacks: AtomicU64,
    pub fec_sent: AtomicU64,
    pub fec_skipped: AtomicU64,
    pub send_drops: AtomicU64,
    pub queue_drops: AtomicU64,
    pub flow_refusals: AtomicU64,
    pub tun_in_packets: AtomicU64,
    pub tun_out_packets: AtomicU64,
    pub tun_rejected: AtomicU64,
    pub bridge: Mutex<Option<BridgeStatus>>,
    pub lost_packets: AtomicU64,
    pub quic_sent: AtomicU64,
    pub quic_cwnd: AtomicU64,
    pub quic_mtu: AtomicU64,
    pub quic_min_rtt: AtomicU64,
    pub recovered: AtomicU64,
    pub root_dns_sent: AtomicU64,
    pub root_tcp_opened: AtomicU64,
    pub root_tcp_slow_direct: AtomicU64,
    pub root_tcp_slow_proxy: AtomicU64,
    pub root_tcp_failures: AtomicU64,
    pub root_tcp_refused: AtomicU64,
    pub root_tcp_timeout: AtomicU64,
    pub root_tcp_exit_timeout: AtomicU64,
    pub root_tcp_local_timeout: AtomicU64,
    pub root_tcp_other: AtomicU64,
    pub root_tcp_dns: AtomicU64,
    pub root_tcp_blocked: AtomicU64,
    pub root_udp_opened: AtomicU64,
    pub root_udp_failures: AtomicU64,
    pub root_udp_refused: AtomicU64,
    pub root_udp_timeout: AtomicU64,
    pub root_udp_exit_timeout: AtomicU64,
    pub root_udp_local_timeout: AtomicU64,
    pub root_udp_dns: AtomicU64,
    pub root_udp_blocked: AtomicU64,
    pub root_udp_other: AtomicU64,
    pub root_uid_rejected: AtomicU64,
    pub fakeip_misses: AtomicU64,
    pub root_sessions: AtomicU64,
    pub root_dns_queries: AtomicU64,
    pub root_dns_failures: AtomicU64,
    pub transparent: std::sync::atomic::AtomicBool,
    seq: AtomicU64,
    flows: Mutex<BTreeMap<u64, Arc<Flow>>>,
    start: std::sync::OnceLock<Instant>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BridgeStatus {
    pub ipv6: bool,
    pub queue_drops: u64,
    pub flow_refusals: u64,
    pub loop_rejections: u64,
    pub dns_sent: Option<u64>,
}
struct Flow {
    id: u64,
    start: Instant,
    target: String,
    network: String,
    outbound: String,
    rule: Option<usize>,
    inbound: String,
    uid: Option<u32>,
    peer: std::sync::OnceLock<String>,
    tx: AtomicU64,
    rx: AtomicU64,
}
impl Flow {
    fn snapshot(&self) -> Value {
        json!({
            "id":self.id, "target":self.target, "network":self.network, "outbound":self.outbound,
            "peer":self.peer.get(), "rule":self.rule, "uid":self.uid, "inbound":self.inbound,
            "tx":self.tx.load(Relaxed), "rx":self.rx.load(Relaxed), "age_ms":self.start.elapsed().as_millis()
        })
    }
}
pub struct Live(Arc<Stats>, Arc<Flow>);
impl Live {
    pub fn root_tcp_connected(&self, elapsed: std::time::Duration) {
        self.0.root_tcp_opened.fetch_add(1, Relaxed);
        if elapsed >= std::time::Duration::from_millis(500) {
            let slow = if self.1.outbound == "direct" {
                &self.0.root_tcp_slow_direct
            } else {
                &self.0.root_tcp_slow_proxy
            };
            slow.fetch_add(1, Relaxed);
        }
    }

    pub fn peer(&self, name: &str) {
        let _ = self.1.peer.set(name.to_owned());
    }
    pub fn sent(&self, n: usize) {
        self.0.tx.fetch_add(n as u64, Relaxed);
        self.1.tx.fetch_add(n as u64, Relaxed);
    }
    pub fn received(&self, n: usize) {
        self.0.rx.fetch_add(n as u64, Relaxed);
        self.1.rx.fetch_add(n as u64, Relaxed);
    }
}
impl Drop for Live {
    fn drop(&mut self) {
        self.0.flows.lock().unwrap().remove(&self.1.id);
    }
}
impl Stats {
    pub fn new() -> Arc<Self> {
        let s = Arc::new(Self::default());
        s.start.set(Instant::now()).unwrap();
        s
    }
    pub fn track(
        self: &Arc<Self>,
        target: String,
        network: &str,
        outbound: &str,
        rule: Option<usize>,
        inbound: &str,
        uid: Option<u32>,
    ) -> Live {
        let id = self.seq.fetch_add(1, Relaxed);
        let flow = Arc::new(Flow {
            id,
            start: Instant::now(),
            target,
            network: network.into(),
            outbound: outbound.into(),
            rule,
            inbound: inbound.into(),
            uid,
            peer: Default::default(),
            tx: Default::default(),
            rx: Default::default(),
        });
        self.flows.lock().unwrap().insert(id, flow.clone());
        Live(self.clone(), flow)
    }
    pub fn snapshot(&self) -> Value {
        self.report(512)
    }
    pub fn summary(&self) -> Value {
        self.report(0)
    }
    fn report(&self, limit: usize) -> Value {
        let (active, flows) = {
            let flows = self.flows.lock().unwrap();
            (
                flows.len(),
                flows.values().take(limit).cloned().collect::<Vec<_>>(),
            )
        };
        let rss = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("VmRSS:"))
                    .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
            });
        // SAFETY: getrusage initializes a valid rusage on success.
        let cpu = unsafe {
            let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
            if libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) == 0 {
                let u = usage.assume_init();
                Some(
                    (u.ru_utime.tv_sec + u.ru_stime.tv_sec) * 1000
                        + (u.ru_utime.tv_usec + u.ru_stime.tv_usec) / 1000,
                )
            } else {
                None
            }
        };
        json!({"version":env!("CARGO_PKG_VERSION"),"root_driver":"bpf2socks","rss_kib":rss,"cpu_ms":cpu,"uptime":self.start.get_or_init(Instant::now).elapsed().as_secs(),"tx":self.tx.load(Relaxed),"rx":self.rx.load(Relaxed),"active":active,"rtt_ms":self.rtt_ms.load(Relaxed),"quic_fallbacks":self.quic_fallbacks.load(Relaxed),
        "quic_sent":self.quic_sent.load(Relaxed),"quic_cwnd":self.quic_cwnd.load(Relaxed),
        "quic_mtu":self.quic_mtu.load(Relaxed),"quic_min_rtt":self.quic_min_rtt.load(Relaxed),
        "fec_sent":self.fec_sent.load(Relaxed),"fec_skipped":self.fec_skipped.load(Relaxed),
        "send_drops":self.send_drops.load(Relaxed),"queue_drops":self.queue_drops.load(Relaxed),"lost_packets":self.lost_packets.load(Relaxed),"recovered":self.recovered.load(Relaxed),"root_sessions":self.root_sessions.load(Relaxed),
        "network_resets":self.network_epoch.load(Relaxed),
        "root_dns_sent":self.root_dns_sent.load(Relaxed),
        "root_tcp_opened":self.root_tcp_opened.load(Relaxed),
        "root_tcp_slow_direct":self.root_tcp_slow_direct.load(Relaxed),
        "root_tcp_slow_proxy":self.root_tcp_slow_proxy.load(Relaxed),
        "root_tcp_failures":self.root_tcp_failures.load(Relaxed),
        "root_dns_queries":self.root_dns_queries.load(Relaxed),
        "root_dns_failures":self.root_dns_failures.load(Relaxed),
        "transparent":self.transparent.load(Relaxed),"connections":flows.iter().map(|f|f.snapshot()).collect::<Vec<_>>()})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn root_setup_counts_only_slow_connections_by_route() {
        let stats = Stats::new();
        for (route, ms) in [
            ("direct", 499),
            ("direct", 500),
            ("proxy", 700),
            ("proxy", 800),
        ] {
            let live = stats.track("example.org:443".into(), "tcp", route, None, "tproxy", None);
            live.root_tcp_connected(std::time::Duration::from_millis(ms));
        }
        assert_eq!(stats.root_tcp_opened.load(Relaxed), 4);
        assert_eq!(stats.root_tcp_slow_direct.load(Relaxed), 1);
        assert_eq!(stats.root_tcp_slow_proxy.load(Relaxed), 2);
    }
}
