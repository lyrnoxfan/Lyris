# Lyris DATAGRAM 回环实验 · Loopback experiment

[结果表 / Results](results.md) · [原始测量 / Measurements](results.jsonl) · [编码规范 / Codec](../docs/fec.md)

## 复现

在 Linux 安装项目锁定依赖后执行。所有端点只监听 IPv4 回环地址和系统分配的端口。测试无需 Root，不修改宿主机网络。测试时请尽量避免并发编译和其他负载。

```bash
cargo test --locked --lib --test fec
./benchmarks/run.sh
LYRIS_SEED=82003 ./benchmarks/run.sh target/second-run
```

默认输出 `target/benchmarks/{loopback.log,results.jsonl,results.md}`。脚本在测试失败、行不完整、重复条件或收包计数不守恒时失败。默认种子 41001。可用环境变量 LYRIS_PROFILES=AF 只运行 A 和 F 两组回环测试。固定种子复用丢弃与抖动生成器的初始状态，操作系统调度、QUIC 拥塞控制及握手发包数仍可改变结果。

## 测量边界

每个网络条件测试直发 UDP，再测 Quinn 标准 QUIC DATAGRAM 上三种拥塞控制和三种纠错模式的九种组合。QUIC 使用临时密钥、显式根信任和 localhost 主机名校验。数据经过实际 Lyris 编解码器，未执行完整代理鉴权与转发流程。数据面只测客户端向服务端单向发送。此实验只比较数据报传输层，未测 TCP、其他代理程序、手机功耗、真实网络切换或多流公平性。

| 条件 / Profile | 目标 RTT / ms | 目标丢包 / loss | 模型 / model |
|---|---:|---:|---|
| A | 5 | 0% | 无丢包 / no loss |
| B | 30 | 0.1% | 独立随机 / independent |
| C | 80 | 1% | 独立随机 / independent |
| D | 150 | 3% | 独立随机 / independent |
| E | 200 | 5% | 独立随机 / independent |
| F | 300 | 10% | 每 30 包连续丢 3 包，单程随机抖动 ±25 ms / 3 consecutive drops per 30, uniform one-way jitter ±25 ms |

用户态中继对两个方向独立施加目标 RTT 的一半延迟，并在接收时执行丢弃，涵盖握手和确认包。未设置链路带宽上限。计时器分辨率和调度延迟会增加实测 RTT。A 至 E 的短样本实际丢包率会有偏差。F 是周期性压力场景，不代表蜂窝网络实测分布。

每行发送 1000 条 1000 字节消息，目标间隔 2 毫秒，目标负载 4 Mb/s。每次交付检查序号、全部字节和重复交付。接收窗口在计划发送结束后继续 600 毫秒。固定模式目标为 8 个源片加 2 个修复片。自适应模式每约 1 秒采样 Quinn 路径丢包，RTT 超过最低值两倍且有新增拥堵事件时抑制修复。修复额度为源片 30%。为保持同一输入负载，发送队列满时测试优先跳过修复片，随后允许 Quinn 丢弃最旧的未发数据。生产代理对源片还会等待队列空间。高丢包下，本实验的源消息缺失包含这些排队损失。

### 读表

- Handshake 为发起 QUIC 到两端握手均完成。First、P50、P95、P99 为实际交付的单程毫秒数，First 从负载阶段开始计时，其余从消息注入时间计时。Mb/s 使用交付字节除以两秒与最后一次有效交付所用时间中的较大者。
- Missing 为接收窗口内未见的原始源消息数。Saved 为这些消息中被纠删码恢复的数量。恢复率为 Saved / Missing，分母为零时无定义。原始数据中的 reconstructed_symbols 还包含原片稍后到达的提前恢复。QUIC DATAGRAM 不执行传输层重传。quinn_lost_packets 为握手起累计 QUIC 路径丢包计数，不可解释为 TCP 重传率。
- Sent KiB 为负载阶段用户态中继收到的前向 UDP 负载，包括 QUIC 头、加密和控制流量，排除 IP/UDP 头与反向流量。Repair KiB 是编码器产生的修复报文总量，队列压力可能使部分报文未上网。可用 `forward_bytes / (received × 1000) − 1` 比较每交付字节的前向额外开销。
- CPU 为负载阶段与排空期间测试线程的 Linux schedstat CPU 时间除以墙钟时间，含收发双方和中继，不含其他进程。RSS 为同一进程在阶段结束时的常驻内存快照，会受之前测试和内存分配器影响。
- Recovery 单独测量。负载结束后双向暂停约 200 毫秒，再恢复，记录首条暂停结束后注入并成功交付的消息所需时间。空值表示截止时间内未恢复。该值衡量现有会话上的短时数据黑洞恢复。

## English reproduction and interpretation

Run the commands above on Linux. The first command runs correctness tests. The second builds the release-mode experiment and writes the log and reports to `target/benchmarks`. The third repeats the full experiment with another seed. Set LYRIS_PROFILES=AF to select only A and F loopback cases. No privileges or host network changes are required. The script checks each profile for ten distinct rows and reconciles source, repair and delivery counts. Seed 41001 is the default. Scheduling and QUIC's packet choices can still change results.

For each profile the test runs direct UDP followed by nine combinations of CUBIC, NewReno or BBR and off, fixed or adaptive FEC. The QUIC test uses temporary keys, explicit certificate trust, hostname verification and actual Lyris frame processing. It isolates client-to-server datagrams. Full proxy authentication, relaying, TCP retransmissions, other proxies, device energy, radio handoff and cross-flow fairness lie outside this experiment.

A loopback UDP relay adds half the configured RTT per direction. Each direction uses its own random sequence, including handshake and ACK traffic. Profile F uses periodic bursts plus jitter. No bandwidth limiter is applied. Timer resolution and host scheduling can increase observed delays. Actual losses in finite samples can differ from configured probabilities.

Each row offers 1000 messages of 1000 bytes at two-millisecond intervals, targeting 4 Mb/s. Check every delivered byte, sequence and duplicate. Allow 600 ms to drain after the scheduled two seconds. Fixed mode requests two parity packets per eight sources. Adaptive mode samples Quinn loss about once per second and suppresses repairs when RTT exceeds twice the path minimum alongside a new congestion event. Cap repair bytes at 30% of source bytes. Under queue pressure skip repairs first, then let Quinn discard its oldest pending datagrams to maintain load. The production sender also waits for source queue space.

- Handshake ends when both QUIC endpoints connect. First measures the delay from load start. Percentiles measure injection-to-delivery latency of successful messages. Goodput divides delivered bits by the longer of the two-second offer and time to last delivery.
- Missing counts original sources absent by the deadline, including sender queue losses. Saved counts delivered messages with no physical source. Divide Saved by Missing for recovery fraction when defined. Reconstructed symbols can include early recovery before late originals. QUIC DATAGRAM does not retransmit. The cumulative QUIC path loss counter includes handshake traffic.
- Sent KiB includes forward UDP payload observed at the relay, including QUIC overhead and control. It excludes IP/UDP headers and reverse traffic. Repair KiB counts generated repair frames, including any later shed by the sender. Forward overhead per delivered byte is `forward_bytes / (received × 1000) − 1`.
- CPU divides the Linux runtime thread's scheduled CPU time by wall time over load and drain. It includes both endpoints and the relay. RSS is a same-process resident memory snapshot at the end of this interval. Earlier cases and allocator behavior can influence it.
- Recovery measures the first newly sent delivery after a separate approximately 200 ms bidirectional blackout on the existing connection. A null value indicates no such delivery before the deadline.

## 本次观测 · Observations

环境为 Linux x86_64、Debian 13、Rust 1.101.0、Quinn 0.11.12、quinn-proto 0.11.19、reed-solomon-erasure 6.0.0。云主机配额为 4 个 CPU 和 16 GiB 内存。为使实验可独立运行，使用单独 Cargo 工程链接本仓库的 FEC 模块和相同测试源文件，依赖版本与锁文件一致。测试期间存在并行构建，调度延迟显著。此环境没有内核 netem，所有延迟、丢包和断网均来自测试进程中的中继。未按单核 512 MiB VPS 限额进行此组测试。

- 种子 41001 的首轮实验完成 60 项条件，全部在短时断网后收到新消息。条件 A 所有组合交付 1000/1000，固定模式额外产生 250 KiB 修复报文，自适应模式没有产生修复报文。
- 条件 F 下 CUBIC 加自适应只交付 42/1000。前向中继仅看到 52 个 UDP 数据报，丢弃其中 6 个。瓶颈不止是模拟丢包，发送队列与观测截止时间同样限制了交付。BBR 加自适应在同一行负载下交付 857/1000，单个短样本不足以证明控制器优劣。不能据此宣称已解决高丢包场景。
- 首轮所有组合共重建 258 个源片，其中 163 个原始片直到观测截止仍未到达。乱序条件下只统计重建数量会高估修复收益。
- [单独的纠删码实验](erasure.csv) 让每种模式处理相同的 4096 个源片，按固定种子 119 产生源片丢失，修复片按种子 937 独立丢失。F 在每 30 个源片开始处连丢 3 个。每 256 个源片用该段实际丢失比例和目标 RTT 更新反馈。实验直接调用编解码器，不模拟队列、真实 RTT 或抖动。在 D 条件下 114 个源片缺失，固定和自适应分别救回 108 与 74 个。在 F 条件下 411 个缺失，分别救回 80 与 90 个。两个修复片无法保证救回同组连续三个丢失。可用 `cargo test --locked --release --test fec_erasure -- --nocapture` 单独复现，运行脚本也会写出 `erasure.csv`。

This shared Debian 13 x86_64 host had a four-CPU quota and 16 GiB memory. The isolated Cargo harness linked the same Lyris FEC module and test files under Rust 1.101.0, Quinn 0.11.12, quinn-proto 0.11.19 and reed-solomon-erasure 6.0.0. Concurrent builds introduced scheduling noise. The host lacked kernel netem, so the test process performed all network impairment. This run did not enforce a one-core, 512 MiB VPS budget.

- The first seed, 41001, completed 60 cases with post-blackout delivery in every case. All A cases delivered 1000/1000. Fixed mode generated 250 KiB of repair frames, adaptive mode zero.
- On F, CUBIC with adaptive repair delivered only 42/1000. The forward relay observed just 52 UDP datagrams and dropped six. Sender queueing and the measurement deadline constrained delivery in addition to simulated loss. Experimental BBR with adaptive repair delivered 857/1000 in this sample. Short runs alone cannot establish superiority or high-loss readiness.
- Across that run, reconstruction counters totaled 258 but only 163 reconstructed originals remained missing at the deadline. Reordering makes this distinction important.
- The [codec-only experiment](erasure.csv) feeds the same 4096-source erasure trace to each mode. Source and repair loss seeds are 119 and 937. F drops the first three of every 30 sources. Every 256 sources, the measured interval loss and configured RTT feed the encoder. There is no queueing, real delay or jitter in this experiment. Of 114 missing D sources, fixed and adaptive recovered 108 and 74. Of 411 missing F sources they recovered 80 and 90. Two parity symbols cannot guarantee recovery of a three-symbol burst in one group.

## 第二轮与版本说明 · Repeat run and build details

[种子 82003 结果表 / Results](repeat/results.md) · [原始测量 / Measurements](repeat/results.jsonl)

下表列出 CUBIC 加自适应 FEC 两轮实测的交付数，每项注入 1000 条消息。第二轮也完成了 60 个组合的黑洞恢复验证。两轮在 C、D、E 条件下差距较大，不能将其中较好的样本当作稳定能力。

CUBIC with adaptive FEC delivered the following message counts out of 1000 per case. All 60 cases in the second run also delivered a new message after the outage. Variation across runs in C, D and E limits the conclusions that can be drawn from either run alone.

| 条件 / Profile | 41001 | 82003 |
|---|---:|---:|
| A | 1000 | 1000 |
| B | 1000 | 1000 |
| C | 625 | 944 |
| D | 129 | 293 |
| E | 81 | 233 |
| F | 42 | 43 |

两轮回环测量均使用启用默认 std 功能的 reed-solomon-erasure 6.0.0。随后项目关闭该依赖的默认功能并调整错误转换。变更后在独立 release 测试工程重新执行 16 项 FEC 单元、集成及纠删码测试，全部通过。18 行 erasure.csv 与变更前逐字节一致。变更后未重跑完整 QUIC 性能矩阵。

Both loopback runs used reed-solomon-erasure 6.0.0 with its default std feature. The project later disabled that feature and adapted error conversion. All 16 FEC unit, integration and codec tests passed again in the isolated release harness, with identical bytes for the 18 erasure.csv rows. The full QUIC timing matrices predate that dependency feature change.

## 发送速率与极端丢包 / Offered rate and burst loss

```sh
LYRIS_PROFILES=F LYRIS_INTERVAL_MS=10 ./benchmarks/run.sh target/spacing-10ms
```

`LYRIS_INTERVAL_MS` 控制 1000 条 1000 字节应用消息的间隔，允许 1 至 50 毫秒，默认 2。独立的断流恢复探测保持 2 毫秒间隔。下表为 F 条件下每 1000 条消息实际交付数量，采用相同配置的 CUBIC 与实验性 BBR。三个实验的负载时间分别约为 2、2 和 10 秒，最后一轮与限额回环负载部分重叠。每轮发送后留 600 毫秒排空，超过截止时间的报文未计入。所有轮次都不代表公网可承载速率。

| Seed · interval | CUBIC off | fixed | adaptive | BBR off | fixed | adaptive |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [41001 · 2 ms](results.md) | 48 | 36 | 42 | 664 | 732 | 857 |
| [82003 · 2 ms](repeat/results.md) | 39 | 36 | 43 | 899 | 741 | 717 |
| [41001 · 10 ms](spacing-10ms/results.md) | 134 | 132 | 118 | 900 | 989 | 984 |

10 毫秒实验的 CUBIC 自适应组只向中继送出约 152 KiB 前向流量。1000 条原始消息超过 976 KiB，接收端没有收到足够的片用于挽回缺失。把应用层的 882 条缺失全部归因于模拟的 10% 线路损失会误导调参。BBR 自适应在本轮实际挽回 36 条，P99 单向延迟 228.63 毫秒，关闭时为 181.49 毫秒。不能据此推断 BBR 的公平性、在其他网络的安全性或省电收益。

A third experiment varied the application interval to 10 ms or 0.8 Mbps, leaving the recovery probe unchanged. It ran on the same shared host with concurrent work, used the current codec, and extended the active send period from 2 to 10 seconds. Loss in these tables includes messages still queued, evicted or outside the measurement window. Adaptive CUBIC forwarded only about 152 KiB at the relay and recovered no missing source. Experimental BBR with adaptive FEC delivered 984 messages, including 36 recovered, but had a higher P99 than BBR with FEC off. The two faster runs show variable behavior across seeds. No fairness comparison on a shared bottleneck was made. BBR remains an explicit custom choice.
