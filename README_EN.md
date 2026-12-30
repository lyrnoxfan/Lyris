# Lyris

Run a proxy on your own Linux server and connect from Android. The APK includes the core and works without Root.

**[Download Android · v0.3.0](https://github.com/lyrnoxfan/Lyris/releases/download/v0.3.0/Lyris-v0.3.0-arm64-v8a.apk)**　[Release notes](CHANGELOG.md)　[中文](README.md)

## Run this on your server

If your server can download public GitHub releases, run this in Bash.

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh)
```

If your server cannot reach GitHub or gets a 404, sign in with a browser, download [lyris-offline.sh](https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris-offline.sh), copy it to the server and run `bash lyris-offline.sh`. It includes both Linux builds.

Use a root or sudo account on Debian or Ubuntu with systemd, on AMD64 or ARM64. Allow **TCP and UDP on port 4433** in the cloud security group and host firewall.

The installer detects the public IP, downloads and verifies the package, starts Lyris and enables it at boot. Copy the entire line starting with **`lyris://v1/`**. It contains your device’s private key. Keep it to yourself.

[Custom host or port](docs/deploy.en.md#quick-install) · [Inspect the script](lyris.sh)

## Connect your phone

1. Install the APK above on an ARM64 phone running Android 10 or later.
2. Copy the link and choose **Nodes → ＋ → Import from clipboard**. Confirm the server address.
3. Choose **Settings → Network mode → VPN**. Return to **Nodes**, select your node, tap the power button and approve the Android VPN prompt.

For direct access to mainland China and a proxy everywhere else, choose **Mainland China** in Routing. To chain two to four saved nodes, long-press the first, select the rest in order, tap the chain icon and save.

<p>
  <img src="docs/screens/main/nodes.png" width="32%" alt="Select a node and connect">
  <img src="docs/screens/main/chain-editor.png" width="32%" alt="Reorder saved nodes in a chain">
  <img src="docs/screens/main/routing.png" width="32%" alt="Routing options">
</p>

## Common questions

**Lost the link?** Run the same command again to see your original phone link. [Create a separate node](docs/deploy.en.md#manage-devices) for each additional device.

**Switching from the test build?** The `android-latest` signing certificate differs from the release certificate. Stop the proxy and export an encrypted backup before uninstalling the test build. Install the release and restore your backup. Previous official builds can upgrade in place.

**Want to close the app while staying connected?** Rooted phones can use the [TPROXY daemon](client/android/README.md). Save the [recovery script](client/android/scripts/recover-android.sh) first. KernelSU and sleep recovery still need Android 17 device tests.

[Server and Docker](docs/deploy.en.md) · [Troubleshooting](docs/operations.md) · [Build](docs/development.md) · [Protocol](docs/protocol.en.md) · [Tests](TEST_REPORT.md) · [Security](SECURITY.md) · [License](LICENSE)
