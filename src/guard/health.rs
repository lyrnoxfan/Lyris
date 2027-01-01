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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{net::UnixStream, time::timeout};

    #[tokio::test]
    async fn bridge_reports_do_not_reset_network_or_outlive_guard() -> Result<()> {
        let stats = crate::stats::Stats::new();
        let app =
            crate::client::App::new(serde_json::from_str(r#"{"mode":"direct"}"#)?, stats.clone())?;
        let (_sender, state) = tokio::sync::watch::channel(app.clone());
        let (mut sender, receiver) = UnixStream::pair()?;
        let core = tokio::spawn(super::super::handle(receiver, app.clone(), state));
        let network = Notify::new();
        let metrics = Metrics::default();
        timeout(Duration::from_secs(5), async {
            sender.write_u8(EXTENDED).await?;
            assert_eq!(sender.read_u8().await?, 1);
            sender.write_u8(3).await?;
            let check = async {
                while stats.bridge.lock().unwrap().is_none() { tokio::task::yield_now().await; }
                assert_eq!(stats.network_epoch.load(Relaxed), 0);
                assert_eq!(app.status(false, false)["bridge_ipv6"], false);
                metrics.dropped();
                metrics.refused();
                metrics.looped();
                metrics.sent_dns();
                metrics.dropped();
                network.notify_one();
                while stats.network_epoch.load(Relaxed) == 0 { tokio::task::yield_now().await; }
                while stats.bridge.lock().unwrap().is_none_or(|v| v.queue_drops < 2) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                assert_eq!(stats.network_epoch.load(Relaxed), 1);
                let data = app.status(true, false);
                assert_eq!(data["bridge_queue_drops"], 2);
                assert_eq!(data["bridge_flow_refusals"], 1);
                assert_eq!(data["bridge_loop_rejections"], 1);
                assert_eq!(data["root_dns_sent"], 1);
                assert!(data.get("tun_in_packets").is_none());
            };
            tokio::select! {
                _ = check => (),
                r = publish(&mut sender, &network, &metrics, false) => panic!("publisher exited: {r:?}"),
            }
            sender.write_all(&[REPORT, 1, 0]).await?;
            sender.shutdown().await?;
            core.await??;
            assert!(!stats.transparent.load(Relaxed));
            assert!(app.status(false, false).get("bridge_ipv6").is_none());
            Result::<()>::Ok(())
        }).await?
    }

    #[tokio::test]
    async fn duplicate_and_reconnected_reports_preserve_core_totals() -> Result<()> {
        let stats = crate::stats::Stats::new();
        let app = crate::client::App::new(serde_json::from_str(r#"{"mode":"direct"}"#)?, stats)?;
        let (_sender, state) = tokio::sync::watch::channel(app.clone());
        for (reports, expected) in [([2u64, 2, 4], 4), ([1, 1, 2], 6)] {
            let (mut sender, receiver) = UnixStream::pair()?;
            sender.write_all(&[EXTENDED, 3]).await?;
            for total in reports {
                let mut frame = [0; 34];
                frame[0] = REPORT_DNS;
                frame[26..].copy_from_slice(&total.to_be_bytes());
                sender.write_all(&frame).await?;
            }
            sender.shutdown().await?;
            super::super::handle(receiver, app.clone(), state.clone()).await?;
            assert_eq!(app.status(false, false)["root_dns_sent"], expected);
        }
        Ok(())
    }

    #[tokio::test]
    async fn legacy_ready_never_invents_bridge_data() -> Result<()> {
        let stats = crate::stats::Stats::new();
        let app =
            crate::client::App::new(serde_json::from_str(r#"{"mode":"direct"}"#)?, stats.clone())?;
        let (_sender, state) = tokio::sync::watch::channel(app.clone());
        let (mut sender, receiver) = UnixStream::pair()?;
        sender.write_all(&[1, 3, 4]).await?;
        sender.shutdown().await?;
        super::super::handle(receiver, app.clone(), state).await?;
        assert_eq!(stats.network_epoch.load(Relaxed), 1);
        assert!(app.status(false, false).get("bridge_queue_drops").is_none());
        assert!(read_report(&mut &[2u8; 17][..], REPORT).await.is_err());
        assert_eq!(
            read_report(&mut &[0u8; 25][..], REPORT).await?.dns_sent,
            None
        );
        assert!(read_report(&mut &[0u8; 25][..], REPORT_DNS).await.is_err());
        Ok(())
    }
}
