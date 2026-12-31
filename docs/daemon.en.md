# Android Root supervisor

[中文](daemon.md) · [Android](../client/android/README.md) · [Configuration](config.en.md) · [Device checks](operations.md)

## Root TUN

Select Root TUN explicitly. The daemon option `--root-tun` requires dual-stack OUTPUT marking, policy routing and /dev/tun. It excludes tethering, per-UID rules and bpf2socks. The supervisor creates an exclusive, nonpersistent TUN. If strict IPv4 reverse-path filtering is active, only this new device uses loose filtering.

The authenticated guard socket uses opcode 5. The core replies with 1 for device-wide capture or 2 if UID metadata is required. The supervisor passes one nonblocking descriptor with SCM_RIGHTS and byte 1. The app-UID core starts the packet stack and acknowledges with 1. The supervisor then installs policy routes and OUTPUT rules and sends byte 3. Byte 4 still signals network changes. Closing the UI leaves this channel intact. A packet worker failure or channel loss ends the session. The last descriptor close removes the device. This path needs no Android VPN consent. System force-stop or reboot can still end the proxy.

## Start and stop

Before testing on an authorized device, save the [recovery script](../client/android/scripts/recover-android.sh) and keep a USB recovery channel available. Stop other VPNs, verify the node locally, choose Root in the app and grant KernelSU access. Android requires interception for both address families. Startup checks the sockets, tools, mangle tables, policy routing, supervisor lock and likely tunnel conflicts. A failed setup is rejected or rolled back.

The default captures TCP and UDP from local apps. Root, Lyris itself, loopback and special destinations are exempt. Optional LAN bypass leaves port 53 eligible for DNS interception. The Android UI has no per-app selection. Forwarded hotspot packets do not traverse the local OUTPUT chain. Private DNS, application DoH and system resolver behavior can hide queries from port 53 interception.

The APK invokes `lyris daemon ABSOLUTE_GUARD_SOCKET APP_UID`, optionally with `--lan`. Stdin takes up to 1 MiB of UTF-8 client JSON. Keep secrets out of command arguments, environment variables, temporary files, shell history and logs. The launcher waits for the supervisor to confirm policy setup or return a bounded failure stage. Wait for `transparent=true` on the app-owned mode 0600 `control.sock`. Check the peer UID before trusting a response. Verify node connectivity separately.

The session can outlive the launch command and UI process. Reopen the app to inspect it through its control socket. Stop in the app or send a single line containing `stop` as the app UID. The control socket can disappear before rollback completes. A subsequent session waits up to 15 seconds for the earlier guard to release the lock. A same-UID controller can send `apply` followed by LF, a four-byte big-endian length and at most 1 MiB of UTF-8 JSON. This is limited to transparent clients started on stdin. Invalid changes preserve the previous configuration. New connections use the replacement, existing flows can finish. Changes to interception, LAN bypass, local ports or connection limits still require a restart.

## Privilege and failure boundaries

- The launcher streams opaque bytes through a new pipe into a separate session created with `setsid`. The supervisor uses no app-owned stdio after handoff. The core switches to the application's UID and GID, resets supplementary groups and capabilities, enables `no_new_privs` and disables core dumps before parsing the profile. Android retains only the AID_INET supplementary group. The root supervisor handles child lifetime, interception and cleanup without parsing or persisting the profile.
- The app owns its mode 0700 `noBackupFilesDir`. The core loads offline rules relative to that directory. Managed profiles must use `guard.sock` and `control.sock` directly inside it. Both sides check peer credentials. The supervisor verifies the core PID on the initial health connection. Transparent mode disables separate local HTTP, SOCKS5 and DNS listeners.
- A system-wide lock serializes installation and cleanup. A journal records the boot ID, random chain names, mark bit, routing priority, table and ports. OUTPUT hooks are enabled last. Teardown deletes individual registered rules and verifies the policy selector and local route protocol 242. Unrelated entries added to a tagged chain remain intact, leaving a journal and an incomplete cleanup error. Stale journals cannot delete reused table numbers after reboot.
- Core exit closes the health channel and triggers rollback. A separate watcher responds to pipe EOF if the supervisor dies. The client receives a parent-death signal. If all three processes die together, use Emergency recovery or the recovery script in a trusted root shell. Keep the APK and app data intact until cleanup succeeds. Do not flush the firewall or disable SELinux.
- Where permitted, the supervisor subscribes to route, address and link events, combines bursts over 450 ms and notifies the core to refresh its paths and DNS cache. A link name starting with tun or wg triggers shutdown. This heuristic cannot identify every VPN. The app can still send `network` when the kernel denies netlink access. Existing flows may break during handoff.

## Local verification

Use a Debian 13 build host with iproute2, iptables, OpenSSL, Python 3, Docker and a trusted local `debian:13-slim` image. Tests do not pull an image, mount host directories into the container or change host networking.

```sh
cargo build --locked --bin lyris
scripts/test-tproxy.sh
python3 tests/recovery.py
python3 tests/daemon.py
```

The namespace script covers IPv4 interception, first datagrams, port reuse and cleanup. On kernels without IPv6 mangle it exercises IPv6 transparent sockets, original destination and policy routing separately. Recovery tests use a private filesystem and verify invalid plans and unrelated entries. The detached test uses multiple app UIDs and a virtual Ethernet pair in a container without external interfaces. NET_ADMIN applies only to the disposable test container. The harness generates a fresh localhost certificate there. A separate app UID obtains a synthetic A record through intercepted port 53, opens a single cold HTTPS connection with TLS 1.3 certificate and hostname checks, then verifies the request and full response. A separate UDP port echoes 1, 1200 and 4096 random bytes through the same synthetic address, checking content and reply source. These checks use direct egress to isolate TPROXY and FakeIP behavior from remote QUIC or public network conditions. Set `LYRIS_BIN` to choose a trusted native Linux build for either Python script.

Linux tests cannot establish Android SELinux domains, vendor process-group policies, KernelSU behavior, dual SIM, Doze or battery impact. Changing UID does not guarantee a transition into the regular Android app SELinux domain. Preserve system protections. Verify normal UI exit, process reclamation and force-stop independently on an authorized phone, with recovery available at each step. Stop the session before upgrading the APK.

### Controller-exit acceptance

On an authorized device with USB recovery available, set ANDROID_SERIAL explicitly. Run `scripts/device-check.sh before` while stopped and `scripts/device-check.sh running` after starting Root mode. Close the controller and wait until its process exits. Run `scripts/device-check.sh detached` to check process absence and dual-stack hooks. Also send real HTTPS and UDP traffic from another application to controlled endpoints and verify the exit at your server. Reopen Lyris, confirm the live session and stop it, then run `scripts/device-check.sh after`. A cached app process leaves independent survival unverified. This probe never force-stops the app.
