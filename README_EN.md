# Lyris

[中文](README.md) · [Test report](TEST_REPORT.md) · [Android](client/android/README.md) · [Deployment](docs/deploy.en.md) · [Configuration](docs/config.en.md) · [Security](SECURITY.md)

Lyris is an independent proxy implementation. One Rust executable provides the client, Linux relay or exit, credential administration and privileged interception helper. The Kotlin and Jetpack Compose client bundles an ARM64 executable. Lyris Protocol 1 runs over mutually authenticated TLS 1.3, native QUIC streams and DATAGRAM. No third-party proxy executable is required.

[0.2 usage](docs/0.2.md) · [Mainland data](rules/mainland/README.md) · [Detached Root sessions](docs/daemon.en.md)

Search or import profiles on the Nodes page, then choose existing nodes in entry-to-exit order. Mainland mode proxies unknown destinations. Per-app routing has been removed from Android.

<p>
  <img src="docs/screens/main/nodes.png" width="23%" alt="Node list">
  <img src="docs/screens/main/chain-picker.png" width="23%" alt="Select relay">
  <img src="docs/screens/main/chain-editor.png" width="23%" alt="Chain editor">
  <img src="docs/screens/main/nodes-amoled.png" width="23%" alt="AMOLED node list">
</p>

Android 17 host renders of main with temporary test profiles.
Long-press and select two to four nodes to build a chain in order. Expand Custom rules in Routing to edit exceptions while keeping the active mode. Find traffic, logs and core diagnostics in Status.

[Node list](docs/screens/main/nodes.png) · [Chain editor](docs/screens/main/chain-editor.png) · [Routing](docs/screens/main/routing.png) · [Custom rules](docs/screens/main/routing-zh.png) · [Status](docs/screens/main/overview.png)

**0.2.0 needs device validation.** Android 17, KernelSU, dual-stack TPROXY, suspend recovery and sustained energy consumption still require device testing. The extreme-loss experiments show poor datagram delivery. Do not rely on the debug APK as your sole network path.

## Run a local test

Use Linux with stable Rust, a C compiler, Python 3.10+ and OpenSSL. This build used Rust 1.101.0. From the source directory run the following.

```sh
cargo build --locked
python3 tests/e2e.py
python3 tests/client_chain.py
```

The process suite creates temporary CAs, a client, relay, exit, restricted exit, TLS echo service and DNS authority on loopback. It checks payloads, invalid identities, policy changes, failures and reconnects. Private destinations are enabled only in scoped test fixtures. Set `LYRIS_BIN` to a prebuilt executable to skip compilation. A [credential-free loopback example](configs/README.md) is available for local policy checks.

## Provision a node

Select the matching Linux binary and check SHA256SUMS against a trusted copy. On a trusted administration machine replace the documentation hostname with your reachable node and certificate identity. Use a fresh directory.

```sh
umask 077
bin="$PWD/lyris-linux-amd64"
chmod 755 "$bin"
admin="$HOME/lyris-authority"
"$bin" init --dir "$admin" --addr proxy.example.org:4433 --server-name proxy.example.org
"$bin" users add phone --dir "$admin"
"$bin" node "$admin/phone.json" --qr "$admin/phone.svg"
```

1. Follow [deployment](docs/deploy.en.md) for systemd, containers and runtime files. Allow authorized clients to reach TCP and UDP 4433. Review egress restrictions. Keep the issuing directory offline. Never share issuer.json or server.json with clients.
2. Install `Lyris-v0.2.0-arm64-v8a.apk`. Import the private phone.json or redeem a [single-use invitation](docs/config.en.md) from a trusted source. The optional SVG contains a device key. Render it privately if needed. Verify local mode and prepare emergency recovery before enabling Root. Root requires no Termux or external module. For non-root devices, select VPN and grant system consent.
3. For a Linux client, copy phone.json into a private directory, set permissions to 0600 and run `lyris client phone.json` from there. Local mixed proxy and DNS default to 127.0.0.1 ports 1080 and 1053. Use `lyris status control.sock` and `lyris stop control.sock`. Transparent mode disables both separate local ports.

## Reference

- [Architecture](ARCHITECTURE.md), [research and pinned source revisions](docs/research.md), [decisions](DECISIONS.md)
- [Protocol](docs/protocol.en.md), [FEC, congestion control and presets](docs/fec.en.md)
- [CLI, credentials and management API](docs/config.en.md), [schema](configs/README.md)
- [Routing](docs/routing.en.md), [DNS](docs/dns.en.md), [chaining and troubleshooting](docs/operations.md)
- [Android build and recovery](client/android/README.md), [development and dependencies](docs/development.md)
- [Datagram experiments](benchmarks/README.md), [full-path measurements](benchmarks/FULLCHAIN.md)
- [Status](PROGRESS.md), [roadmap](PLAN.md), [changes](CHANGELOG.md), [license](LICENSE)

No analytics, advertising or automatic subscription refresh is enabled. Third-party components retain their own licenses.
