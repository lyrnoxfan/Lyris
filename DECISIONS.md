# Decisions
* Independent Rust data plane with Quinn and rustls. Keep authenticated 1-RTT streams separate from lossy data.
* Apply erasure coding to datagrams only. Test BBR separately from stable controllers.
* Keep privileged network ownership separate from unprivileged packet parsing. Refuse ambiguous firewall state.
* No public redistribution of original work until the owner chooses an open license.
