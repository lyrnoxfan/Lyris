# Lyris

Host a proxy on your Linux server and connect from Android with a single APK. Use VPN without Root or TPROXY on a rooted phone.

**[Download Android](https://github.com/lyrnoxfan/Lyris/releases/download/v0.3.1/Lyris-v0.3.1-arm64-v8a.apk)** · **[Download the Linux installer](https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris-offline.sh)** · [Release notes](https://github.com/lyrnoxfan/Lyris/releases/latest) · [中文](README.md)

Already have a `lyris://` link? Skip to [Connect your phone](#connect-your-phone).

## Run this on the server

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh)
```

Use root or sudo on Debian or Ubuntu with systemd. The installer selects the AMD64 or ARM64 build, detects your public IP and starts the service at boot.

**Copy the entire line starting with `lyris://s/`** and redeem it once within ten minutes. Your imported node remains usable afterwards. Keep the link private.

Allow **TCP 4433** in the cloud security group and host firewall. For QUIC, also allow **UDP 4433**. To install without downloading the binaries on the server, copy the single-file installer above to it and run `bash lyris-offline.sh`.

[Custom host or port](docs/deploy.en.md#quick-install) · [Manage devices](docs/deploy.en.md#manage-devices) · [Inspect the script](lyris.sh)

## Connect your phone

1. Install the APK above on an ARM64 phone running Android 10 or later.
2. Copy the link and choose **Nodes → ＋ → Import from clipboard**. Confirm the server address.
3. Choose **Settings → Network mode → VPN**. Return to **Nodes**, select your node, tap the power button and approve the Android VPN prompt.

**Choose the transport per node.** Edit the node and select **TCP**, **UDP · QUIC** or **Auto**. New short links default to TCP. Saved nodes keep their selection. Auto tries QUIC first and falls back to TCP on a connection timeout.

For direct access to mainland China and a proxy everywhere else, choose **Mainland China** in Routing. To chain two to four saved nodes, long-press the first, select the rest in order, tap the chain icon and save.

<p>
  <img src="docs/screens/main/nodes.png" width="32%" alt="Select a node and connect">
  <img src="docs/screens/main/chain-editor.png" width="32%" alt="Reorder saved nodes in a chain">
  <img src="docs/screens/main/routing.png" width="32%" alt="Routing options">
</p>

## Common questions

**Expired link?** Repeat the installer command for a fresh link. Existing imports stay authorized. [Create a separate node](docs/deploy.en.md#manage-devices) for each additional device.

**Already running 0.3.0?** Existing nodes can switch to TCP directly. For short links, update the APK and run the following command on the server. The service briefly restarts and keeps existing credentials.

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) update
```

**Switching from the test build?** The `android-latest` signing certificate differs from the release certificate. Stop the proxy and export an encrypted backup before uninstalling the test build. Install the release and restore your backup. Previous official builds can upgrade in place.

**Want to close the app while staying connected?** Rooted phones can use the [TPROXY daemon](client/android/README.md). Save the [recovery script](client/android/scripts/recover-android.sh) first. KernelSU and sleep recovery still need Android 17 device tests.

[Server and Docker](docs/deploy.en.md) · [Troubleshooting](docs/operations.md) · [Build](docs/development.md) · [Protocol](docs/protocol.en.md) · [Tests](TEST_REPORT.md) · [Security](SECURITY.md) · [License](LICENSE)
