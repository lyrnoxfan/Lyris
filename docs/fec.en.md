# Lyris v1 DATAGRAM, erasure coding and congestion control

[中文规范](fec.md) · [Experiment and measurements](../benchmarks/README.md)

Maintain a separate encoder and decoder for each authenticated QUIC connection and direction. After DATAGRAM negotiation, both peers must decode all three frame types below. The local FEC profile controls outgoing repairs. Reliable streams, control traffic and the TCP compatibility transport use their native retransmission mechanisms.

## Wire format

Each QUIC DATAGRAM carries exactly one frame. All integers are unsigned, fixed width and big endian. Cap each application datagram at the lesser of the currently usable QUIC payload size and 2048 bytes. Fragment larger messages before encoding.

| Type | Fields in wire order |
|---|---|
| Plain fragment | `0:u8, body` |
| Systematic source | `1:u8, group:u64, k:u8, p:u8, slot:u8, body` |
| Repair | `2:u8, group:u64, k:u8, p:u8, slot:u8, parity` |
| body | `message:u64, index:u8, count:u8, length:u16, data[length]` |

- A complete message is the established UDP association ID as a u64 followed by the UDP payload. Maximum total length is 65,535 bytes. Interpret the association ID only after reassembly. Message and group IDs independently increase from 1 without wrapping within a direction. Use zero-based indices and counts of 1 through 255. Each part of a multi-fragment message must be nonempty. Check lengths and consistency of count, concatenate by index and deliver each message once.
- Each group contains k sources and at most p repair symbols. Require 2 ≤ k ≤ 16 and 1 ≤ p ≤ ⌊k/2⌋. Source slots range from 0 through k−1, repair slots from k through k+p−1. The pair (k,p) and the length of every repair must be consistent within each group. Sources and repairs share a single authenticated and congestion-controlled QUIC path.
- Process an original immediately as it arrives. Losing a fragment affects its own message, and messages can arrive in any order. Any k distinct slots suffice for reconstruction. Suppress duplicates, including late originals of already reconstructed messages. Reject conflicting fragments, invalid dimensions, nonzero padding and oversized frames.

## Reed–Solomon interoperability

Let L be the longest body in a group. Temporarily right-pad all bodies with zero bytes to L. Transmit each source without padding and each repair with all L bytes. Code each byte column independently.

Use GF(256) in polynomial basis with reduction polynomial `0x11d`. A field element's byte gives its polynomial coefficient bitmap. Construct `V[r,c] = r^c` with 0 ≤ r < k+p and 0 ≤ c < k, setting 0⁰=1. Use the systematic matrix `G = V × inverse(V[0:k, :])`. The coded body for slot r is the product of row r of G with the k padded source bodies. On reconstruction, use length to remove padding and require all trailing bytes to be zero. The code supplies erasure recovery. QUIC/TLS supplies authentication, confidentiality and integrity.

The following hex interoperability vector uses one-byte codec inputs without application association IDs. For k=2, p=1 the repair row is [3, 2].

```text
01 0000000000000001 02 01 00 0000000000000001 00 01 0001 aa
01 0000000000000001 02 01 01 0000000000000002 00 01 0001 11
02 0000000000000001 02 01 02 0000000000000007 00 01 0001 c1
```

## Profiles and configuration

Window is the connection-wide stream send and receive budget in MiB. Each stream's receive limit is half that. The per-direction datagram buffer size is in KiB. Keepalive is in seconds. A zero interval disables proactive QUIC keepalive. The requested idle timeout is three times the interval with a 60-second floor, subject to QUIC negotiation.

| preset | CC | FEC | k / max p | repair cap | window | buffer | keepalive |
|---|---|---|---|---|---|---|---|
| auto | BBR | adaptive | 8 / 2 | 30% | 24 | 256 | 20 |
| balanced | CUBIC | adaptive | 12 / 2 | 20% | 8 | 256 | 20 |
| performance | BBR | adaptive | 8 / 2 | 30% | 32 | 512 | 20 |
| low_latency | CUBIC | adaptive | 4 / 1 | 35% | 4 | 64 | 20 |
| weak_network | CUBIC | adaptive | 8 / 4 | 50% | 8 | 256 | 20 |
| power_saving | CUBIC | off | — | 0% | 2 | 64 | 0 |

Aliases are latency, weak and power. These names identify tuning goals. Device-specific latency, throughput and energy effects require measurement.

The following JSON excerpt applies to the server or client. Supply a custom object only for the custom preset. Omitted custom fields default to CUBIC, an 8 MiB window and the other auto values. Modes are off, fixed and adaptive. CC choices are cubic, new_reno and bbr. Window range is 1–32 MiB, datagram buffer 16–2048 KiB, keepalive 0–120 seconds, repair cap 1–50%. With FEC enabled, the budget must cover at least one equal-length repair per group.

Quinn 0.11.12 exposes BBR, which maintainers describe as experimental in [#2317](https://github.com/quinn-rs/quinn/issues/2317) and [#2627](https://github.com/quinn-rs/quinn/issues/2627). Auto and performance enable it. Balanced keeps CUBIC. BBR uses the entire configured receive window per stream, other controllers half. The connection limit still applies.

```json
{
  "preset": "custom",
  "custom": {
    "mode": "fixed",
    "cc": "new_reno",
    "data_shards": 8,
    "parity_shards": 2,
    "max_extra_percent": 30,
    "window_mib": 8,
    "datagram_buffer_kib": 256,
    "keepalive_secs": 20
  }
}
```

## Budgets, feedback and limitations

1. Fixed mode targets p repairs per k sources. Cap total repair bytes per group at the configured percentage of source bytes. Count Lyris headers on both sides of the ratio and exclude QUIC, UDP and IP headers. Round down. Uneven sizes, queue pressure or falling MTU can reduce or eliminate parity.
2. Adaptive mode starts without repairs. For each new QUIC interval loss fraction x, update the smoothed estimate e to `e + a × (x−e)`, where a=0.65 when loss rises and 0.25 otherwise. Enable at 0.5%, disable below 0.25%. While active, target `ceil(k × e × (1.5 + min(RTT_ms,300)/300))` capped at configured p. Congestion or invalid samples clear pending repairs and the smoothed estimate. QUIC path loss includes other traffic and may differ from application datagram loss.
3. On the next encode after 200 ms or a decrease in usable MTU, abandon the unfinished group. Sparse traffic may have no parity. Bursts larger than the available repairs can exceed recovery capacity. Originals are always passed to the transport immediately.
4. Per direction, retain up to 32 coding groups and 16 partial messages. Expire groups after one second and messages after two seconds on the next input. Both replay histories span 4096 IDs. The decode work budget refills by 128 × 2²⁰ units per second and holds up to 16 × 2²⁰ units. Charge `L × missing source count × k + 2 × k³` per reconstruction. Skip excess work and allow late original data.
5. Recovery counters count reconstructed symbols. Reordering can make this number larger than actual saved losses. The experiment separately tracks physically received originals and messages delivered to the application.

### Queue and memory policy in 0.2

At most once per 50 ms, estimate a 60 ms queue at the current QUIC congestion window and RTT, clamped between 4096 bytes and the configured send buffer. For RTTs up to 60 ms raise the floor to 64 KiB within that capacity. At that threshold skip a complete new UDP message before encoding, increment `send_drops` and cancel adaptive redundancy. Only admit generated repairs within the first half of the queue budget. `fec_sent` counts repairs handed to QUIC and `fec_skipped` counts generated repairs rejected at enqueue. One 100 ms deadline covers sender lock contention and all fragments, with timeouts also counted as `send_drops`. Some fragments may already have been queued. Neither budget guarantees delivery latency.

Decoder allocation waits for the first incoming datagram. Each 4096-entry duplicate history uses a 512-byte ring bitmap. Each codec holds at most 32 cached erasure patterns per matrix. Reliable streams use the underlying QUIC or TCP retransmission only.
