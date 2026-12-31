# Android Root supervisor (bpf2socks)

[中文](daemon.md) · [Android](../client/android/README.md) · [Configuration](config.en.md) · [Device checks](operations.md)

Root mode keeps exactly one backend: `bpf2socks`. TPROXY, Root TUN, automatic fallback, compatibility mode and tethering are removed.

## Data path

Application traffic → bpf2socks cgroup/socket eBPF hooks → loopback token address → standalone `libbpf2socks.so` bridge → same-UID `guard.sock` → Rust core DNS/TCP/UDP forwarding → selected node.

- The Root supervisor only checks VPN/tunnel conflicts, allocates a mark and routing table, installs the IPv6 token policy route (`fd7a:7374:6572:6973::/64`), and starts/supervises the standalone bpf2socks helper. It never parses or persists the user profile and does not handle application data.
- The bridge authenticates every TCP/UDP flow with `flowMetadataToken` and carries the kernel eBPF UID plus original destination in TLV `0xe0`. The core uses that UID for routing/statistics without `/proc` scanning.
- Application TCP, UDP and port 53 DNS use the same local bridge. The core enforces `max_connections`; DNS has its own reserve.
- bpf2socks bypasses private/reserved ranges; `--lan` enables LAN bypass. Root mode has no tethering or per-app routing.

## Start, interception and stop

Before testing on an authorized device, save the [recovery script](../client/android/scripts/recover-android.sh) and keep a USB recovery channel available. Stop other VPNs, verify the node locally, choose Root in the app and grant KernelSU access. Startup checks bpf2socks cgroup/BPF filesystem/Root policy, the policy route, supervisor lock and likely tunnel conflicts. A failed setup is rejected or rolled back; it never switches to another implementation.

The APK invokes `lyris daemon ABSOLUTE_GUARD_SOCKET APP_UID`, optionally with `--lan`. Stdin takes up to 1 MiB of UTF-8 client JSON. Keep secrets out of command arguments, environment variables, temporary files, shell history and logs. The launcher waits for the supervisor to confirm the bpf2socks probe, policy route and bridge start, or return a bounded failure stage. Wait for `transparent=true` on the app-owned mode 0600 `control.sock`. That flag does not prove node connectivity; verify an authorized target separately.

The session can outlive the launch command and UI process. Reopen the app to inspect it through its control socket. Stop in the app or send a single line containing `stop` as the app UID; this terminates the bridge, removes the token route and closes the control socket. A subsequent session waits up to 15 seconds for the earlier guard to release the lock. Compatible settings can be hot-applied through the same-UID private socket. Changes to LAN bypass, local ports or connection limits still require a restart.

## Privilege and failure boundaries

- The launcher streams opaque bytes through a new pipe into a separate session created with `setsid`. The supervisor uses no app-owned stdio after handoff. The core switches to the application's UID and GID, resets supplementary groups and capabilities, enables `no_new_privs` and disables core dumps before parsing the profile. Android retains only the AID_INET supplementary group. The root supervisor handles child lifetime, bpf2socks, policy routing and cleanup without parsing or persisting the profile.
- The app owns its mode 0700 `noBackupFilesDir`. Managed profiles must use `guard.sock` and `control.sock` directly inside it. Both sides check peer credentials. The supervisor verifies the core PID on the initial health connection. Transparent mode disables separate local HTTP, SOCKS5 and DNS listeners.
- A system-wide lock serializes installation and cleanup. A journal records the boot ID, random tag, mark bit, routing priority and table. Teardown deletes the registered IPv6 token route/rule and verifies protocol 242; the bpf2socks helper cleans its own pinned objects and lock. Stale journals cannot delete reused table numbers after reboot.
- Exiting bpf2socks, the core or the supervisor triggers cleanup. A separate watcher responds to pipe EOF if the supervisor dies. If all privileged processes die together, use Emergency recovery or the recovery script in a trusted root shell. Keep the APK and app data intact until cleanup succeeds. Do not flush the firewall or disable SELinux.
- Where permitted, the supervisor subscribes to route and link events and combines bursts over 450 ms. It notifies the core to refresh paths and DNS only when the default egress (source address, IPv4/IPv6 default route interface and gateway) changes. An active tunnel named `tun*` or `wg*` stops interception. The heuristic cannot identify every VPN.

## Local verification

Run the regular regression with `scripts/verify.sh`. `tests/device_check.sh` verifies only the read-only ADB parser. On a device use `scripts/device-check.sh before|running|detached|after`; it checks the bpf2socks IPv6 token rule/route and controller process state. Presence of the route does not prove real forwarding.

Linux tests cannot establish Android SELinux domains, vendor process-group policies, KernelSU behavior, dual SIM, Doze or battery impact. Changing UID does not guarantee a transition into the regular Android app SELinux domain. Verify normal UI exit, process reclamation and force-stop independently on an authorized phone, with recovery available at each step. Stop the session before upgrading the APK. If an old TPROXY or Root TUN session is still running before the upgrade, stop it and run emergency recovery first.
