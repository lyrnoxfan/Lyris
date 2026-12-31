use anyhow::{Result, bail, ensure};
use quinn::{TransportConfig, VarInt, congestion};
use serde::{Deserialize, Serialize};
use std::{ops::Deref, sync::Arc, time::Duration};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Off,
    Fixed,
    Adaptive,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Congestion {
    Cubic,
    #[serde(alias = "newreno")]
    NewReno,
    Bbr,
}

/// User input. Only validated Settings can be turned into a live transport.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Custom {
    pub mode: Mode,
    pub cc: Congestion,
    pub data_shards: u8,
    pub parity_shards: u8,
    pub max_extra_percent: u8,
    pub window_mib: u8,
    pub keepalive_secs: u16,
    pub datagram_buffer_kib: u16,
}

impl Default for Custom {
    fn default() -> Self {
        Self {
            mode: Mode::Adaptive,
            cc: Congestion::Cubic,
            data_shards: 8,
            parity_shards: 2,
            max_extra_percent: 30,
            window_mib: 8,
            keepalive_secs: 20,
            datagram_buffer_kib: 256,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(try_from = "Custom")]
pub struct Settings(Custom);

impl Deref for Settings {
    type Target = Custom;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl TryFrom<Custom> for Settings {
    type Error = anyhow::Error;

    fn try_from(c: Custom) -> Result<Self> {
        ensure!(
            (2..=super::MAX_DATA).contains(&c.data_shards),
            "FEC needs 2..16 source shards"
        );
        ensure!(
            (1..=c.data_shards / 2).contains(&c.parity_shards),
            "FEC needs 1..k/2 repair shards"
        );
        ensure!(
            (1..=50).contains(&c.max_extra_percent),
            "repair budget outside 1..50 percent"
        );
        ensure!(
            c.mode == Mode::Off || u16::from(c.max_extra_percent) * u16::from(c.data_shards) >= 100,
            "repair budget cannot fund even one repair per group"
        );
        ensure!((1..=32).contains(&c.window_mib), "window outside 1..32 MiB");
        ensure!(c.keepalive_secs <= 120, "keepalive outside 0..120 s");
        ensure!(
            (16..=2048).contains(&c.datagram_buffer_kib),
            "datagram buffer outside 16..2048 KiB"
        );
        Ok(Self(c))
    }
}

impl Settings {
    pub fn new(preset: &str, custom: Option<Custom>) -> Result<Self> {
        let name = preset
            .trim()
            .to_ascii_lowercase()
            .replace([' ', '-', '_'], "");
        ensure!(
            name == "custom" || custom.is_none(),
            "custom parameters require the custom preset"
        );
        let c = match name.as_str() {
            "auto" => Custom {
                cc: Congestion::Bbr,
                window_mib: 24,
                ..Default::default()
            },
            "balanced" => Custom {
                data_shards: 12,
                max_extra_percent: 20,
                ..Default::default()
            },
            "performance" => Custom {
                cc: Congestion::Bbr,
                window_mib: 32,
                datagram_buffer_kib: 512,
                ..Default::default()
            },
            "lowlatency" | "latency" => Custom {
                data_shards: 4,
                parity_shards: 1,
                max_extra_percent: 35,
                window_mib: 4,
                datagram_buffer_kib: 64,
                ..Default::default()
            },
            "weaknetwork" | "weak" => Custom {
                parity_shards: 4,
                max_extra_percent: 50,
                ..Default::default()
            },
            "powersaving" | "power" => Custom {
                mode: Mode::Off,
                window_mib: 2,
                datagram_buffer_kib: 64,
                keepalive_secs: 0,
                ..Default::default()
            },
            "custom" => custom.ok_or_else(|| anyhow::anyhow!("missing custom parameters"))?,
            _ => bail!("unknown transport preset"),
        };
        c.try_into()
    }

    pub fn apply(&self, t: &mut TransportConfig) {
        let window = u32::from(self.window_mib) << 20;
        let buffer = usize::from(self.datagram_buffer_kib) << 10;
        let interval = u64::from(self.keepalive_secs);
        t.receive_window(VarInt::from_u32(window))
            .stream_receive_window(VarInt::from_u32(if self.cc == Congestion::Bbr {
                window
            } else {
                window / 2
            }))
            .send_window(u64::from(window))
            .initial_mtu(1350)
            .max_idle_timeout(Some(
                VarInt::from_u32((interval.max(20) * 3000) as u32).into(),
            ))
            .keep_alive_interval((interval != 0).then_some(Duration::from_secs(interval)))
            .datagram_receive_buffer_size(Some(buffer))
            .datagram_send_buffer_size(buffer);
        match self.cc {
            Congestion::Cubic => {
                let mut cfg = congestion::CubicConfig::default();
                if self.window_mib >= 8 {
                    cfg.initial_window(128 * 1024);
                }
                t.congestion_controller_factory(Arc::new(cfg))
            }
            Congestion::NewReno => {
                let mut cfg = congestion::NewRenoConfig::default();
                if self.window_mib >= 8 {
                    cfg.initial_window(128 * 1024);
                }
                t.congestion_controller_factory(Arc::new(cfg))
            }
            Congestion::Bbr => {
                let mut cfg = congestion::BbrConfig::default();
                if self.window_mib >= 16 {
                    cfg.initial_window(256 * 1024);
                }
                t.congestion_controller_factory(Arc::new(cfg))
            }
        };
    }
}
