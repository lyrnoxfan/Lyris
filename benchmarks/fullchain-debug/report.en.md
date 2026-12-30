# TCP through the complete Lyris path

`lyris 0.1.0` · debug · Linux 6.18.64 · x86_64

SHA-256 `1dd073202f6fecd91dc14962196f581c544fbcb0d173e49255c447706b020f0d`

All 30 payload digests and 10 process traffic-counter pairs matched. Every connection returned the expected payload and EOF. [Raw observations](results.json)

| Path | Upload Mb/s | Download Mb/s | Cold connect ms | Cold first byte ms | Warm connect ms | Warm first byte ms | RTT P50 ms | RTT P95 ms | RTT P99 ms |
|:--|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| Direct | 734.420 | 478.896 | 135.759 | 139.867 | 0.211 | 9.924 | 0.082 | 7.994 | 24.061 |
| QUIC × 1 | 23.860 | 43.821 | 501.094 | 515.257 | 28.457 | 69.924 | 16.719 | 58.075 | 77.224 |
| TLS/TCP × 1 | 457.334 | 397.975 | 322.022 | 339.706 | 285.078 | 377.211 | 0.100 | 1.282 | 10.436 |
| QUIC × 2 | 19.896 | 26.418 | 926.785 | 965.874 | 46.507 | 97.079 | 32.951 | 78.126 | 155.065 |
| TLS/TCP × 2 | 140.243 | 126.312 | 657.726 | 707.399 | 632.761 | 675.154 | 11.749 | 52.613 | 198.036 |

## Lyris process resources

| Path | Process | Pinned CPU | CPU ms | CPU % | RSS MiB | Peak RSS MiB |
|:--|:--|--:|--:|--:|--:|--:|
| QUIC × 1 | exit | 4 | 1660.0 | 12.68 | 20.00 | 24.58 |
| QUIC × 1 | client | — | 3250.0 | 24.82 | 21.58 | 24.39 |
| TLS/TCP × 1 | exit | 4 | 100.0 | 10.56 | 18.33 | 18.33 |
| TLS/TCP × 1 | client | — | 220.0 | 23.22 | 17.86 | 17.86 |
| QUIC × 2 | exit | 4 | 1600.0 | 8.87 | 23.04 | 24.40 |
| QUIC × 2 | relay | 3 | 6350.0 | 35.19 | 21.58 | 22.38 |
| QUIC × 2 | client | — | 3230.0 | 17.90 | 22.38 | 25.82 |
| TLS/TCP × 2 | exit | 4 | 200.0 | 6.56 | 18.25 | 18.25 |
| TLS/TCP × 2 | relay | 3 | 680.0 | 22.31 | 18.29 | 18.29 |
| TLS/TCP × 2 | client | — | 190.0 | 6.23 | 17.82 | 17.82 |

## Method and limits

The direct case connects to a loopback TCP fixture. Other cases use the real SOCKS5 client, optional relay and exit server. Every hop authenticates independently. Each case starts new processes with ephemeral credentials. The transport is fixed on every hop. Only the exit can connect to private destinations in this isolated run.

Cold connect covers the first TCP connect through the proxy's success response. Cold first byte runs from the same start to the first echo byte. Warm values are medians of 5 later connections. A persistent application socket then carries 128 sequential 64-byte echoes. Round-trip percentiles use nearest rank. The cold sample excludes process startup.

On that same socket, 3 rounds each upload and download 8 MiB. Throughput divides total verified application bits by total direction-specific time. Upload includes the target's SHA-256 acknowledgment. Download includes the request and receiver hashing. Client status and each server's account report must match all traffic including test headers.

CPU uses Linux process ticks (10.00 ms per tick) over the bulk phase relative to one logical CPU. RSS is sampled after bulk transfer. Peak RSS covers process lifetime so far. The direct case has no Lyris process. CPU pinning does not reserve hardware or cap memory. The host may be shared with concurrent builds. These loopback samples do not establish WAN, VPS, Android, packet-loss or long-run performance. See results.json for per-round observations.
