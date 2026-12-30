# TCP through the complete Lyris path

`lyris 0.1.0` · release · Linux 6.18.64 · x86_64

SHA-256 `a7331cddc6e3ec3baf9c5fb7b9a8e0509eefde8791018abf34dc426124b66c11`

All 30 payload digests and 10 process traffic-counter pairs matched. Every connection returned the expected payload and EOF. [Raw observations](results.json)

| Path | Upload Mb/s | Download Mb/s | Cold connect ms | Cold first byte ms | Warm connect ms | Warm first byte ms | RTT P50 ms | RTT P95 ms | RTT P99 ms |
|:--|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| Direct | 1925.599 | 1362.413 | 8.209 | 9.832 | 0.162 | 1.350 | 0.037 | 1.846 | 5.125 |
| QUIC × 1 | 171.777 | 260.737 | 71.825 | 73.911 | 7.718 | 12.925 | 3.598 | 16.253 | 40.925 |
| TLS/TCP × 1 | 482.778 | 445.060 | 149.541 | 160.238 | 159.171 | 166.187 | 4.486 | 14.098 | 22.040 |
| QUIC × 2 | 108.903 | 147.716 | 104.275 | 112.328 | 11.777 | 20.542 | 9.466 | 32.432 | 57.870 |
| TLS/TCP × 2 | 492.956 | 473.745 | 343.404 | 355.225 | 297.739 | 335.156 | 7.352 | 27.150 | 46.761 |

## Lyris process resources

| Path | Process | Pinned CPU | CPU ms | CPU % | RSS MiB | Peak RSS MiB |
|:--|:--|--:|--:|--:|--:|--:|
| QUIC × 1 | exit | 4 | 310.0 | 15.81 | 15.75 | 15.75 |
| QUIC × 1 | client | — | 670.0 | 34.17 | 15.38 | 15.86 |
| TLS/TCP × 1 | exit | 4 | 130.0 | 14.68 | 9.10 | 9.10 |
| TLS/TCP × 1 | client | — | 150.0 | 16.94 | 8.87 | 8.87 |
| QUIC × 2 | exit | 4 | 340.0 | 10.39 | 13.24 | 15.92 |
| QUIC × 2 | relay | 3 | 910.0 | 27.81 | 12.95 | 14.82 |
| QUIC × 2 | client | — | 680.0 | 20.78 | 10.43 | 16.21 |
| TLS/TCP × 2 | exit | 4 | 80.0 | 8.99 | 9.00 | 9.00 |
| TLS/TCP × 2 | relay | 3 | 270.0 | 30.34 | 9.37 | 9.37 |
| TLS/TCP × 2 | client | — | 140.0 | 15.73 | 8.85 | 8.85 |

## Method and limits

The direct case connects to a loopback TCP fixture. Other cases use the real SOCKS5 client, optional relay and exit server. Every hop authenticates independently. Each case starts new processes with ephemeral credentials. The transport is fixed on every hop. Only the exit can connect to private destinations in this isolated run.

Cold connect covers the first TCP connect through the proxy's success response. Cold first byte runs from the same start to the first echo byte. Warm values are medians of 5 later connections. A persistent application socket then carries 128 sequential 64-byte echoes. Round-trip percentiles use nearest rank. The cold sample excludes process startup.

On that same socket, 3 rounds each upload and download 8 MiB. Throughput divides total verified application bits by total direction-specific time. Upload includes the target's SHA-256 acknowledgment. Download includes the request and receiver hashing. Client status and each server's account report must match all traffic including test headers.

CPU uses Linux process ticks (10.00 ms per tick) over the bulk phase relative to one logical CPU. RSS is sampled after bulk transfer. Peak RSS covers process lifetime so far. The direct case has no Lyris process. CPU pinning does not reserve hardware or cap memory. The host may be shared with concurrent builds. These loopback samples do not establish WAN, VPS, Android, packet-loss or long-run performance. See results.json for per-round observations.
