# 0.2.0 数据报测试 · Datagram experiments

[最终矩阵 / Final](results.md) · [原始数据 / Raw](results.jsonl) · [首次试验 / First trial](trial/results.md) · [测试口径 / Definitions](../README.md)

使用 Linux x86-64 的回环 UDP、Quinn QUIC 和真实编解码器。临时证书，本地隔离流量，每种条件发送 1000 条 1000 字节消息，间隔 2 ms，种子 41001。按 A–F 测试直发 UDP 和 CUBIC、NewReno、BBR 各自的关闭、固定、自适应 FEC，共 60 组。两轮都和编译任务共享四核配额。计时器调度、握手和 QUIC 丢失判断会变化。单次结果不能证明参数调整带来的因果效果。各模式先后运行，不能用于判断多流公平性。

| 默认 CUBIC + 自适应 | 初轮交付 | 最终交付 | 最终发送端主动跳过 | 最终已交付 P95 (ms) |
| --- | ---: | ---: | ---: | ---: |
| A | 995 | 1000 | 0 | 29.09 |
| B | 990 | 986 | 14 | 40.11 |
| C | 522 | 483 | 513 | 133.04 |
| D | 111 | 102 | 894 | 293.78 |
| E | 77 | 82 | 910 | 315.37 |
| F | 38 | 38 | 954 | 475.45 |

- 初轮最低队列预算 4 KiB。在零丢包路径观察到调度突发引起的本地跳过后，最终版本在 RTT ≤ 60 ms 时允许最低 64 KiB 突发空间，同时不超过配置上限。最终 A 组仍有 1 种 QUIC 组合发生本地跳过。远未达到稳定弱网交付。
- 原始记录的 source_queue_drops 统计被发送端预算拒绝的整条消息，skipped_repairs 为生成后未排队的修复片。physical_sources_missing 含本地拒绝、链路损失和观察窗结束时尚未收到的消息。P95 只统计到达消息。F 组 38 条的延迟不能代表其余 962 条。发送端已跳过的源数据不参与纠删组，不能由 FEC 恢复。
- 例如 D 组 BBR 自适应送达 879 条，其中 19 条靠恢复，P95 为 132.4 ms。BBR 在 Quinn 中仍为实验选项，仅自定义模式显式启用。未测链路公平性、移动功耗和真实带宽上限，不根据本轮单次结果切换默认值。

## English

Each of two runs covered six link profiles with one bare UDP baseline and nine Quinn congestion and FEC combinations per profile. This is a loopback transport test with 1000 messages of 1000 bytes each every 2 ms, seed 41001. Compilations shared the four-CPU quota. The first trial had a 4 KiB queue floor. The final implementation allows 64 KiB within the configured cap on paths up to 60 ms RTT. Timing variation prevents causal claims. One QUIC combination still shed messages in profile A.

The table reports trial and final delivery counts, final source queue drops and final P95 of delivered packets only. Server-side missing originals include local admission drops, simulated loss and late packets. Never interpret them as a measured path loss rate. Skipped sources do not enter an FEC group. At the highest impairment, default adaptive CUBIC delivered only 38 of 1000 messages. Experimental BBR with adaptive repairs delivered 879 messages in D, including 19 saved originals. No fairness or mobile-energy conclusion is supported.

## 复现 · Reproduction

```sh
LYRIS_PROFILES=ABCDEF LYRIS_SEED=41001 LYRIS_INTERVAL_MS=2 bash benchmarks/run.sh
cargo test --locked --release --test codec_perf -- --ignored --nocapture
```

Build tests/codec_perf.rs against both the historical 0.1.0 FEC module and the current one. Pass the two trusted test binary paths to `python3 benchmarks/compare_codecs.py BEFORE AFTER`. The script alternates order for 10 paired executions, pins both to one permitted core, drops each warm-up and records 50 measurements per case. Each measured round verifies all 4096 messages and expected recovered source counts. These are wall-clock nanoseconds per message with a fixed erasure position, including contention and validation. [CSV](codecs.csv).

| 丢失 / Loss per 8 | 原版中位数 / Before (ns) | 新版中位数 / After (ns) |
|---|---:|---:|
| Off | 740 | 1335.5 |
| Fixed 0 | 15568.5 | 5011 |
| Fixed 1 | 22083 | 5516 |
| Fixed 2 | 29859.5 | 5398 |

固定模式的中位时间下降，关闭模式这次测得更慢。数据包含争用，不能将比例外推到整机。Fixed-mode median times fell in this comparison. The off case was slower. Wall-clock changes do not imply proportional whole-device savings.

## 降低负载复测 · Lower offered rate

[20 组结果 / 20 cases](paced/results.md) · [原始数据 / Raw](paced/results.jsonl)

同一代码、种子和消息大小，将间隔从 2 ms 改为 10 ms，复测 D 和 F。在 CUBIC 自适应下分别交付 493 与 125 条，BBR 自适应分别为 993 与 955 条。降低注入率延长了测试时段。结果只能说明这些实验条件下的表现，不等同于真实移动网络。复现用 `LYRIS_PROFILES=DF LYRIS_SEED=41001 LYRIS_INTERVAL_MS=10 bash benchmarks/run.sh target/benchmarks-paced`。

With 10 ms between messages, adaptive CUBIC delivered 493/1000 in D and 125/1000 in F. Adaptive BBR delivered 993/1000 and 955/1000 respectively. Lower injection rates extend the observation interval. These outcomes do not establish real carrier performance.
