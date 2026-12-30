# Lyris

[中文](README.md) · [Downloads](https://github.com/lyrnoxfan/Lyris/releases/tag/android-latest) · [Android guide](client/android/README.md)

Run a private proxy on your own Linux server and connect an Android phone with a one-time invitation. The app includes the Lyris core and supports Android VPN and Root interception.

<p>
  <img src="docs/screens/main/home.png" width="30%" alt="Import your first node">
  <img src="docs/screens/main/routing.png" width="30%" alt="Choose how traffic is routed">
  <img src="docs/screens/main/settings.png" width="30%" alt="Choose a network mode">
</p>

## Connect your phone

1. Install the [ARM64 test APK](https://github.com/lyrnoxfan/Lyris/releases/download/android-latest/Lyris-latest-arm64-v8a.apk) on Android 10 or later. If you already have a stable release, read [Upgrades](#upgrades) first.
2. Copy the `lyris://enroll/` invitation and tap **Import from clipboard** in Nodes. Check the server address before accepting. If you need an invitation, set up a server below.
3. In Settings, select **VPN** under Network mode. Go back to Nodes, tap the power button and approve Android's request. Local mode only serves apps configured to use its proxy ports.
4. For direct access to mainland China with other traffic proxied, select **Mainland China** in Routing.

## Set up a Linux server

Use Debian or Ubuntu with systemd. **From a fresh checkout with GitHub CLI signed in**, run `bash lyris.sh` to fetch the kit for this server. If a local release binary is already built, use `sudo bash lyris.sh`.

**Offline installation**  Run `uname -m` on the server. Download both files for its architecture and transfer them to the same directory. The archive includes the binary and [installer](lyris.sh). You can keep your GitHub credentials off the server.

| Architecture | Archive | Checksum |
| --- | --- | --- |
| `x86_64` | [AMD64](https://github.com/lyrnoxfan/Lyris/releases/download/android-latest/Lyris-linux-amd64.tar.gz) | [SHA-256](https://github.com/lyrnoxfan/Lyris/releases/download/android-latest/Lyris-linux-amd64.tar.gz.sha256) |
| `aarch64` | [ARM64](https://github.com/lyrnoxfan/Lyris/releases/download/android-latest/Lyris-linux-arm64.tar.gz) | [SHA-256](https://github.com/lyrnoxfan/Lyris/releases/download/android-latest/Lyris-linux-arm64.tar.gz.sha256) |

Run the following in that directory. On ARM64, set `arch=arm64` on the first line.

```bash
arch=amd64
sha256sum -c "Lyris-linux-$arch.tar.gz.sha256" &&
tar -xzf "Lyris-linux-$arch.tar.gz" &&
sudo bash lyris/lyris.sh
```

Enter a domain or public IP reachable from your phone. The installer creates certificates, starts the service, enables it at boot and displays an invitation for the first device, `phone`. **Each invitation works once and expires in ten minutes.** Share it only with the intended device.

Allow the clients you need through the cloud security group and server firewall on **TCP and UDP 4433**. The installer leaves firewall rules unchanged. To use a different port, replace the last line on first install with `sudo bash lyris/lyris.sh install your-domain.example 8443` and substitute your own domain.

### Manage the server

```bash
sudo bash lyris/lyris.sh invite tablet   # Use a fresh name for each invitation
sudo bash lyris/lyris.sh list            # List device names
sudo bash lyris/lyris.sh revoke tablet   # Remove access
sudo bash lyris/lyris.sh status          # Show service status
sudo bash lyris/lyris.sh update          # Run from a newly downloaded and extracted kit
sudo bash lyris/lyris.sh uninstall       # Stop and remove, keeping credentials and settings
```

Reinstalling keeps authorized devices. Back up `/var/lib/lyris/authority` and `/etc/lyris` securely. Never send either to a phone. For an offline signing authority, follow the [manual deployment guide](docs/deploy.en.md).

## Everyday use

- **Chain nodes** by long-pressing the entry and selecting the remaining nodes in order. Tap the link icon to review or reorder two to four hops.
- **Add exceptions** under Routing → Custom rules. They take priority over mainland classification. Both global modes pause them.
- **Use Root** after saving the [emergency recovery script](client/android/scripts/recover-android.sh) and stopping VPN. The TPROXY daemon can keep running after you close the app. If networking fails after stopping, open Settings → Emergency recovery.

## Upgrades

The links above follow `main`. Test APKs and [stable builds](https://github.com/lyrnoxfan/Lyris/releases/latest) have different signing certificates. Before switching channels, stop the proxy, confirm connectivity and export an encrypted backup. The screenshots are Android 17 host renders. KernelSU background operation and wake recovery still need hardware testing.

[Deployment and Docker](docs/deploy.en.md) · [Routing](docs/routing.en.md) · [DNS](docs/dns.en.md) · [Operations](docs/operations.md) · [Development](docs/development.md) · [Protocol](docs/protocol.en.md) · [Test report](TEST_REPORT.md) · [Security](SECURITY.md) · [License](LICENSE)
