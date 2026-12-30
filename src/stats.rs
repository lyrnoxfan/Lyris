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
    pub tx: AtomicU64,
    pub rx: AtomicU64,
    pub rtt_ms: AtomicU64,
    pub lost_packets: AtomicU64,
    pub recovered: AtomicU64,
    pub transparent: std::sync::atomic::AtomicBool,
    seq: AtomicU64,
    flows: Mutex<BTreeMap<u64, Value>>,
    start: std::sync::OnceLock<Instant>,
}
pub struct Live(Arc<Stats>, u64);
impl Drop for Live {
    fn drop(&mut self) {
        self.0.flows.lock().unwrap().remove(&self.1);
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
    ) -> Live {
        let id = self.seq.fetch_add(1, Relaxed);
        self.flows.lock().unwrap().insert(
            id,
            json!({"id":id,"target":target,"network":network,"outbound":outbound,"rule":rule}),
        );
        Live(self.clone(), id)
    }
    pub fn snapshot(&self) -> Value {
        let flows = self.flows.lock().unwrap();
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
        json!({"version":env!("CARGO_PKG_VERSION"),"rss_kib":rss,"cpu_ms":cpu,"uptime":self.start.get_or_init(Instant::now).elapsed().as_secs(),"tx":self.tx.load(Relaxed),"rx":self.rx.load(Relaxed),"active":flows.len(),"rtt_ms":self.rtt_ms.load(Relaxed),"lost_packets":self.lost_packets.load(Relaxed),"recovered":self.recovered.load(Relaxed),"transparent":self.transparent.load(Relaxed),"connections":flows.values().take(512).collect::<Vec<_>>()})
    }
}
