# Decisions
* Independent Rust data plane with Quinn and rustls. Keep authenticated 1-RTT streams separate from lossy data.
* Apply erasure coding to datagrams only. Test BBR separately from stable controllers.
* Keep privileged network ownership separate from unprivileged packet parsing. Refuse ambiguous firewall state.
* No public redistribution of original work until the owner chooses an open license.

- 0.3.2 adds a separate, optional real website endpoint. Keep v1 installations intact and authenticate each HTTP connection with a channel-bound device identity. Keep static pages bounded, without external forwarding. No replayable zero-RTT data.
- Keep UDP framing explicit for HTTP, use native QUIC for unreliable DATAGRAM and FEC. Auto and performance use experimental Quinn BBR based on the isolated high-delay test. Keep balanced on CUBIC for comparison.
- Run pinned GPLv3 bpf2socks as an independent process speaking SOCKS5. Include the corresponding source with the APK. No Root driver auto-fallback.
