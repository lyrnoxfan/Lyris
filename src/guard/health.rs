//! Single writer for network events and bounded, aggregate bridge reports.
use crate::stats::BridgeStatus;
use anyhow::{Result, ensure};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::Notify,
    time::{Duration, Instant},
};

pub(super) const EXTENDED: u8 = 5;
pub(super) const REPORT: u8 = 6;
pub(super) const REPORT_DNS: u8 = 7;

#[derive(Default)]
pub(super) struct Metrics {
    drops: AtomicU64,
    refusals: AtomicU64,
    loops: AtomicU64,
    dns_sent: AtomicU64,
    dirty: Notify,
}

impl Metrics {
    pub(super) fn drops(&self) -> u64 {
        self.drops.load(Relaxed)
    }

    pub(super) fn dropped(&self) {
        self.drops.fetch_add(1, Relaxed);
        self.dirty.notify_one();
    }
    pub(super) fn refused(&self) {
        self.refusals.fetch_add(1, Relaxed);
        self.dirty.notify_one();
    }
    pub(super) fn looped(&self) {
        self.loops.fetch_add(1, Relaxed);
        self.dirty.notify_one();
    }
    pub(super) fn sent_dns(&self) {
        self.dns_sent.fetch_add(1, Relaxed);
        self.dirty.notify_one();
    }
    pub(super) fn dns_sent(&self) -> u64 {
        self.dns_sent.load(Relaxed)
    }
}

pub(super) async fn publish(
    mut out: impl AsyncWrite + Unpin,
    network: &Notify,
    metrics: &Metrics,
    ipv6: bool,
) -> Result<()> {
    let mut frame = [0; 34];
    frame[0] = REPORT_DNS;
    frame[1] = u8::from(ipv6);
    loop {
        frame[2..10].copy_from_slice(&metrics.drops().to_be_bytes());
        frame[10..18].copy_from_slice(&metrics.refusals.load(Relaxed).to_be_bytes());
        frame[18..26].copy_from_slice(&metrics.loops.load(Relaxed).to_be_bytes());
        frame[26..].copy_from_slice(&metrics.dns_sent().to_be_bytes());
        out.write_all(&frame).await?;
        // An idle session has no timer wakeups. A burst produces at most one
        // report per second, without delaying or splitting a network event.
        let next = Instant::now() + Duration::from_secs(1);
        let report = async {
            metrics.dirty.notified().await;
            tokio::time::sleep_until(next).await;
        };
        tokio::pin!(report);
        loop {
            tokio::select! {
                _ = network.notified() => out.write_u8(4).await?,
                _ = &mut report => break,
            }
        }
    }
}

pub(super) async fn read_report(
    input: &mut (impl AsyncRead + Unpin),
    event: u8,
) -> Result<BridgeStatus> {
    let family = input.read_u8().await?;
    ensure!(family <= 1, "invalid bridge family");
    Ok(BridgeStatus {
        ipv6: family == 1,
        queue_drops: input.read_u64().await?,
        flow_refusals: input.read_u64().await?,
        loop_rejections: input.read_u64().await?,
        dns_sent: if event == REPORT_DNS {
            Some(input.read_u64().await?)
        } else {
            None
        },
    })
}
