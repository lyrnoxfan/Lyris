# Lyris

A self-hosted proxy tuned for mainland China network conditions. The server runs as a single binary with TLS 1.3 mutual authentication and HTTPS V2 (443 co-hosted static site + HTTP/2 & HTTP/3), paired with a single Android APK supporting rootless VPN as well as Root TUN, TPROXY and bpf2socks.

[Download Android APK](https://github.com/lyrnoxfan/Lyris/releases/download/v0.3.21/Lyris-v0.3.21-arm64-v8a.apk) · [Offline Linux Installer](https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris-offline.sh) · [Release Notes](https://github.com/lyrnoxfan/Lyris/releases/latest) · [中文](README.md)

---

## Highlights

- **Strong Encryption & Probe Resistance**: End-to-end TLS 1.3. HTTPS V2 serves a real static site alongside HTTP/2 and HTTP/3 proxy traffic on port 443, enforcing strict SNI verification (bare-IP and mismatched-SNI probes fail handshake without exposing the server certificate), strict `Host` validation, constant-time RFC 9266 channel binding, and zero credential logging.
- **Flexible Transports & Multi-Hop Chains**: Classic mode (TCP / QUIC) and HTTPS V2 (HTTP/2 / HTTP/3) with automatic fallback, plus native 2–4 hop proxy chains in the Android client.
- **Mainland China Routing & Encrypted DNS**: Built-in offline **Mainland China** direct ruleset with DoH, DoT, and proxied DNS support to prevent DNS leaks and unnecessary proxying.
- **Versatile Android Interception**: Rootless Android 10+ VPN out of the box, or Root TUN, dual-stack TPROXY and standalone `bpf2socks` for persistent background interception.

<p align="center">
  <img src="docs/screens/main/nodes.png" width="31%" alt="Node list and connection switch">
  <img src="docs/screens/main/chain-editor.png" width="31%" alt="Multi-hop chain editor">
  <img src="docs/screens/main/routing.png" width="31%" alt="Mainland China routing and rules">
</p>

---

## Quick Start

> Already have a `lyris://` import link? Jump straight to [Step 2: Connect from Android](#step-2-connect-from-android).

### Step 1: Deploy the Server (Choose One)

Requires a Linux server with `systemd` (Debian or Ubuntu recommended; AMD64 and ARM64 detected automatically), run as `root` or via `sudo`.

#### Option A: HTTPS V2 (Recommended — with a Domain)

Shares **port 443** with a real HTTPS static page plus HTTP/2 and HTTP/3 proxy support. The script reuses existing Certbot/`acme.sh` certificates or obtains a Let's Encrypt certificate automatically with a renewal hook, and generates a clean default landing page when no HTML file is specified:

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) https your.domain.com
```

- **Requirements**: Point `your.domain.com` to your server's public IP and allow **TCP 443** and **UDP 443** in your firewall / security group (plus **TCP 80** temporarily for automatic certificate issuance).
- **Custom options**: Pass `--email you@example.com`, or supply existing certificates and a custom page with `lyris.sh https your.domain.com fullchain.pem privkey.pem [index.html]`. See [HTTPS V2 Guide](docs/https.en.md).

#### Option B: Classic Mode (Quick IP Deployment — No Domain Needed)

Auto-detects your public IP and configures TLS 1.3 mTLS without requiring a domain or public CA certificate:

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh)
```

- When run interactively on a fresh host, the bare command also prompts you to choose between **1) Classic mode** and **2) HTTPS V2**.
- **Firewall ports**: Allow **TCP 4433** (and **UDP 4433** if using QUIC).
- **Offline install**: If the server cannot reach GitHub directly, upload the [single-file offline installer](https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris-offline.sh) and run `bash lyris-offline.sh`.

> Copy the full short link printed at the end (`lyris://w/...` or `lyris://s/...`). It is valid for **10 minutes and one redemption**; once imported, the node stays usable long-term. Keep the link private.

---

### Step 2: Connect from Android

1. **Install the app**: Download and install the [Android APK](https://github.com/lyrnoxfan/Lyris/releases/download/v0.3.21/Lyris-v0.3.21-arm64-v8a.apk) (Android 10+, ARM64).
2. **Import the node**: Copy the link, open **Nodes → ＋ → Import from clipboard**, and confirm the server address.
3. **Connect**: Select the node, tap the power button, and approve the Android VPN prompt (fresh installs default to rootless **VPN** mode).
4. **Customize**:
   - **Split routing**: Choose **Mainland China** under **Routing** to bypass domestic traffic while proxying everything else.
   - **Switch transport**: Tap edit on any node to choose **HTTP/2 / HTTP/3 / Auto** (HTTPS V2) or **TCP / QUIC / Auto** (Classic).
   - **Proxy chains**: Long-press the entry node, select 2–4 nodes in order, and tap the chain icon to save.

---

## Android Interception Modes

Switch modes anytime in **Settings → Network mode**:

| Mode | Requirement | Persistent Daemon | Notes |
| :--- | :--- | :---: | :--- |
| **VPN** (default) | Rootless | Foreground service | Best compatibility; requires no system changes |
| **Root TUN** | Root | Yes | Device TCP, UDP and DNS via a temporary virtual interface without VPN consent |
| **Root · TPROXY** | Root | Yes | Dual-stack transparent proxy with tethering support |
| **Root · bpf2socks** | Root (eBPF) | Yes | Standalone GPLv3 `bpf2socks` cgroup bridge (experimental) |
| **Local** | None | Foreground service | Exposes local SOCKS5 / HTTP ports without altering system routing |

> Before using Root interception, save the [Android recovery script](client/android/scripts/recover-android.sh). KernelSU and sleep recovery on Android 17 still need additional on-device verification.

---

## Common Server Commands

| Task | Command |
| :--- | :--- |
| Install / reissue short link | `bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh)` |
| One-click HTTPS V2 deploy | `bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) https your.domain.com` |
| Upgrade in place (keeps credentials) | `bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) update` |
| Manage devices / revoke / renew | See [Server & Docker Guide](docs/deploy.en.md#manage-devices) and [HTTPS V2 Guide](docs/https.en.md) |

---

## FAQ

<details>
<summary><b>Short link expired, or adding a second device?</b></summary>

- **Expired link**: Re-run the installer command to mint a fresh 10-minute link; existing imported devices remain authorized.
- **Additional devices**: [Create a dedicated node credential](docs/deploy.en.md#manage-devices) per device so each one can be revoked independently.
</details>

<details>
<summary><b>Do I need to re-import nodes after upgrading the server?</b></summary>

No. Running `lyris.sh update` briefly restarts the service while preserving existing credentials and protocol configuration (upgrades never switch Classic v1 to HTTPS V2 automatically).
</details>

<details>
<summary><b>Switching between the android-latest test build and official releases?</b></summary>

Official releases upgrade in place. Because `android-latest` uses a different signing key, stop the proxy, export an encrypted backup, uninstall the test build, install the official APK, and restore your backup.
</details>

---

## Documentation

| Guide | Topics |
| :--- | :--- |
| [HTTPS V2 Guide](docs/https.en.md) | Port 443 deployment, auto/manual renewal, strict SNI & probe resistance |
| [Server & Docker](docs/deploy.en.md) | Custom hosts/ports, device management, Docker & systemd |
| [Android Manual](client/android/README.md) | VPN / Root TUN / Root TPROXY / bpf2socks, tethering & recovery |
| [Protocol](docs/protocol.en.md) | Lyris wire protocol, authentication & security boundaries |
| [Operations](docs/operations.md) | Troubleshooting, diagnostics & logs |
| [Development](docs/development.md) | Building the Rust core and Android APK locally |
| [Test Report](TEST_REPORT.md) · [Security](SECURITY.md) | Verified test scope & vulnerability disclosure |

---

Lyris source is public with all rights reserved for original work (see [LICENSE](LICENSE)). The Android APK bundles a separate GPLv3 `bpf2socks` executable and its corresponding source; the Lyris core remains independent of full proxy programs.
