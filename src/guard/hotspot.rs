//! Tethering sharing for Root mode: bpf2socks publishes its original
//! destination for traffic arriving on hotspot links, and this supervisor
//! attaches the helper's pinned TC programs to those links. Tethering clients
//! then use the same bridge, router and rules as local applications.
use anyhow::{Result, bail};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    process::Command,
    sync::Mutex,
};

/// Interface selectors for the tethering links used by Android devices.
/// Wi-Fi hotspots may be named wlan0/wlan1/swlan0/ap0/softap0, USB links
/// rndis0/usb0/ncm0, Bluetooth bnep0/bt-pan, Ethernet eth0/eth1.
const PREFIXES: &[&str] = &[
    "ap", "softap", "swlan", "wlan", "rndis", "usb", "ncm", "bnep", "bt-pan", "eth",
];

fn matches(name: &str) -> bool {
    PREFIXES.iter().any(|p| name.starts_with(p))
}

fn interfaces() -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    if let Ok(entries) = fs::read_dir("/sys/class/net") {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name == "lo" || !matches(&name) {
                continue;
            }
            let up = fs::read_to_string(format!("/sys/class/net/{name}/flags"))
                .ok()
                .and_then(|flags| u32::from_str_radix(flags.trim(), 16).ok())
                .is_some_and(|flags| flags & 1 != 0);
            if up {
                names.insert(name);
            }
        }
    }
    names
}

fn default_egress_names() -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    if let Ok(table) = fs::read_to_string("/proc/net/route") {
        for line in table.lines().skip(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() >= 8 && fields[1] == "00000000" && fields[7] == "00000000" {
                names.insert(fields[0].to_owned());
            }
        }
    }
    if let Ok(table) = fs::read_to_string("/proc/net/ipv6_route") {
        for line in table.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() >= 10
                && fields[0] == "00000000000000000000000000000000"
                && fields[1] == "00"
            {
                names.insert(fields[9].to_owned());
            }
        }
    }
    names
}

fn tc(args: &[&str]) -> Result<String> {
    let output = Command::new(super::rules::program_path("tc"))
        .args(args)
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("tc {}: {} {}", args.join(" "), output.status, stderr.trim());
    }
    Ok(stdout)
}

fn route_localnet(name: &str) -> Option<std::path::PathBuf> {
    let path = std::path::PathBuf::from(format!("/proc/sys/net/ipv4/conf/{name}/route_localnet"));
    path.exists().then_some(path)
}

pub(super) struct Hotspot {
    pins: std::path::PathBuf,
    active: Mutex<BTreeMap<String, u8>>,
}

impl Hotspot {
    pub(super) fn new(pins: std::path::PathBuf) -> Self {
        Self {
            pins,
            active: Mutex::new(BTreeMap::new()),
        }
    }

    fn ingress(&self) -> std::path::PathBuf {
        self.pins.join("tc_ingress")
    }

    fn egress(&self) -> std::path::PathBuf {
        self.pins.join("tc_egress")
    }

    fn attach(&self, name: &str) -> Option<u8> {
        let localnet = route_localnet(name);
        let previous = localnet
            .as_ref()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|v| v.trim().parse::<u8>().ok())
            .unwrap_or(0);
        if let Some(path) = &localnet {
            let _ = fs::write(path, b"1");
        }
        let add = || -> Result<()> {
            let existing = tc(&["qdisc", "show", "dev", name]).unwrap_or_default();
            if !existing.contains("clsact") {
                tc(&["qdisc", "add", "dev", name, "clsact"])?;
            }
            let ingress = self.ingress();
            let egress = self.egress();
            let ingress = ingress
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("pins path"))?;
            let egress = egress
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("pins path"))?;
            tc(&[
                "filter",
                "add",
                "dev",
                name,
                "ingress",
                "bpf",
                "da",
                "object-pinned",
                ingress,
            ])?;
            tc(&[
                "filter",
                "add",
                "dev",
                name,
                "egress",
                "bpf",
                "da",
                "object-pinned",
                egress,
            ])?;
            Ok(())
        };
        if let Err(err) = add() {
            tracing::debug!(%err, interface = name, "hotspot TC attach failed");
            self.detach(name);
            if let Some(path) = &localnet {
                let _ = fs::write(path, previous.to_string());
            }
            return None;
        }
        Some(previous)
    }

    fn detach(&self, name: &str) {
        let _ = tc(&["qdisc", "del", "dev", name, "clsact"]);
    }

    /// Attach to tethering links that are up and are not the default uplink.
    pub(super) fn reconcile(&self) {
        let mut active = self.active.lock().unwrap();
        let egress = default_egress_names();
        let desired: BTreeSet<String> = interfaces()
            .into_iter()
            .filter(|name| !egress.contains(name))
            .collect();
        let stale: Vec<String> = active
            .keys()
            .filter(|name| !desired.contains(*name))
            .cloned()
            .collect();
        for name in stale {
            self.detach(&name);
            if let Some(previous) = active.remove(&name)
                && let Some(path) = route_localnet(&name)
            {
                let _ = fs::write(path, previous.to_string());
            }
        }
        for name in desired {
            if active.contains_key(&name) {
                continue;
            }
            if !self.ingress().exists() || !self.egress().exists() {
                break;
            }
            if let Some(previous) = self.attach(&name) {
                tracing::debug!(interface = %name, "hotspot TC attached");
                active.insert(name, previous);
            }
        }
    }

    pub(super) fn cleanup(&self) {
        let mut active = self.active.lock().unwrap();
        for (name, previous) in active.iter() {
            self.detach(name);
            if let Some(path) = route_localnet(name) {
                let _ = fs::write(path, previous.to_string());
            }
        }
        active.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotspot_selectors_cover_tethering_links_only() {
        for name in [
            "wlan0", "wlan2", "swlan0", "ap0", "softap0", "rndis0", "usb0", "ncm0", "bnep0",
            "bt-pan", "eth0",
        ] {
            assert!(matches(name), "{name}");
        }
        for name in ["lo", "rmnet_data0", "dummy0", "tun0", "ccmni0"] {
            assert!(!matches(name), "{name}");
        }
    }
}
