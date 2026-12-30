# 0.1.0 验证记录 · Verification record

**结论 / Decision**　当前适合隔离试用。没有获得 RMX8899、Android 17、KernelSU 的日用验收证据。极端丢包、长期后台功耗和双栈恢复仍是主要风险。Use in an isolated test environment. Daily use on the target device has not been validated.

## 环境与证据 / Test conditions

Linux x86-64 共享构建环境，Rust 1.101.0、Quinn 0.11.12、rustls 0.23、OpenSSL 3、JDK 21、Android SDK 37、NDK r29。所有业务流量均在本机回环或隔离命名空间中测试。没有改动宿主网络。ADB 没有设备，未提供 KVM。没有使用外部客户流量或真实长期凭据。调研见[提交与许可表](docs/research.md)。

The shared host provided four logical CPU equivalents. Workloads ran alongside compilation unless stated otherwise. Local cross-builds use release profile with opt-level 1. CI uses the default release optimization level. Host tests, QEMU user-mode tests and Android device tests are different forms of evidence. Measurements must not be read as guaranteed VPS or mobile performance.

## 交付文件核验 / Distribution checks

| 产物 / Artifact | 已核实范围 / Verified scope |
| --- | --- |
| Linux AMD64 | 交付文件通过多进程端到端、两种独立互通客户端、DNS、配置、生命周期、迁移与周转。Debian 12 / 13 slim 和 Ubuntu 22.04 容器在只读、断外网、无 capabilities 下分别完成一次性注册、探测、重载与停止。Staged systemd validation and private container runs passed. |
| Linux ARM64 | QEMU 用户态配合 ARM64 glibc，执行真实 ELF 文件。Executable passed the same process suite, independent TLS and QUIC clients, encrypted DNS, schema, lifecycle and both-port rebinding. No ARM hardware or native distribution install. |
| Android ARM64 | NDK r29 链接 API 29，PIE。两个原生库的 LOAD 均为 16 KiB 对齐，无可写且可执行段。Packaged liblyris.so matches the standalone core byte for byte. No Android loader execution on a device. |
| APK | Gradle 9.4.1 / AGP 9.2.1 成功构建并通过 8 项宿主测试，零跳过。Android Build Tools 37 校验 v2 调试签名、ZIP 对齐、入口、唯一 ABI、最低 29、目标 37。Package org.lyris.client, 65,606,169 bytes. Debug signer certificate SHA-256 `38befdc5679d07b570b7b34f53785800c77d9059f07776e301c3cc355e7b2269`. Owner release key never used. |
| UI | [两轮宿主渲染](client/android/README.md)，每轮七张图。复查五个主页面和中文 AMOLED 首页、设置，修正标题、设置摘要和流量图图例。Seven profile tests and one actual Compose Activity test with navigation, cancellation, recreation and language and theme changes passed. Robolectric reported two invalid ID warnings. Device layout, real sensor data, animations and accessibility require hardware checks. |

完整包的 `SHA256SUMS` 覆盖源码、二进制、历史与核验证据。校验只能检查与可信摘要的一致性。The local bundle contains main history. No GitHub Actions run, external publication or production signing is implied.

## 已实现且在本地验证 / Implemented and locally exercised

| 检查 / Check | 实际结果 / Observation |
| --- | --- |
| Rust | `cargo test --locked` 通过 41 项，零失败。库 23、二进制 7、FEC 10、纠删矩阵 1。另有两个显式运行的项目，分别为命名空间和网络基准。41 regular tests passed, with separate opt-in runs for network interception and benchmarking. |
| 协议与凭据 | [进程测试](tests/e2e.py) 启动三个独立授权域与客户端。证书续期、私密 QR、一次性注册、重用拒绝、错误 CA 和主机名、撤销均通过。The independent [Python client](tests/interop.py) exchanged stream and UDP payloads using TLS/TCP, checked hop exhaustion and malformed frames. The [independent aioquic client](tests/quic_interop.py) negotiated mTLS, multiplexed three simultaneous streams, verified FIN, and obtained two exact UDP echoes after withholding one source and sending parity first. A repeated shard and a late source produced no extra echo during the observation window. |
| 转发 / Forwarding | QUIC 与 TLS/TCP 路径、SOCKS5 TCP 和 UDP、HTTP CONNECT 和绝对地址、入口预读、IPv6 目标和双跳通过。Verified byte equality, 6,000-byte UDP messages, concurrency, SOCKS5 and HTTP outbounds, protected egress and early CONNECT bytes. |
| DNS | [15 个加密 DNS 用例](tests/encrypted_dns.py) 通过。TLS 1.3、SNI、显式 bootstrap、错名、不受信 CA、重定向、响应 ID、MIME 与 DoT/DoH 故障切换。UDP/TCP DNS, truncation, TTL, cache, system resolution, FakeIP first connection and lease retention also exercised. |
| 路由与配置 | [Schema 对照](tests/config_schema.py) 通过 10 个有效、34 个无效配置与 45 组 FEC 边界。Includes loopback allow/deny, nested identity dependencies, conditional reload rejection and rule-set recursion. No live GeoIP data distribution was tested. |
| 中断与迁移 | 中继退出后拒绝，重启恢复。静默 UDP 超时后候选切换、TLS 兼容路径及实际节点统计均通过。[换网模拟](tests/migration.py) 丢弃双向流量 250 ms，再切换两侧 UDP 端口。An existing TCP stream and fresh TCP/UDP requests succeeded on the new path. This does not establish Wi-Fi or cellular handoff behavior. |
| 配额与清理 | [生命周期](tests/lifecycle.py) 三轮启停、权限检查、套接字移除、透明模式关闭独立本地入口和缺少包名时拒绝通过。[短时轮换](tests/resource.py) 4096 次，客户端、服务端 FD 基线分别为 12 和 11，64 轮均回到基线，含预热两个方向各 51,951,100 字节。This is a short regression check, not a long-running soak. |
| Linux TPROXY | [独立网络命名空间](scripts/test-tproxy.sh) 中 IPv4 真实 TPROXY、TCP 和连续 UDP 原始地址及回包、Unix 守护通道、TCP 和 UDP 53 的相同 FakeIP、安装失败回退、重复清理通过。Only UID 0 was mapped. SO_MARK drove the successful interception test. An unmapped UID exercised rollback. Android owner matching and IPv6 interception remain unverified. |
| 恢复与 MTU | [真实恢复命令](tests/recovery.py) 验证管道 EOF、重复撤销、旧代号与跨开机隔离、保留无关链。[MTU 回归](scripts/test-mtu.sh) 在三个隔离回环环境各执行一轮完整端到端。MTU 1280, 1400 and 1500 passed, including cold HTTPS and UDP fragmentation. The host kernel lacked legacy IPv6 mangle in the test namespace. |
| 部署 | 安装、哈希拒绝、更新、卸载、保留配置及 systemd-analyze 暂存验证通过。Docker 回环服务、HUP、TERM 和隔离 Compose 已运行。No host systemd installation or external port exposure. |
| 静态与输入 | Rustfmt、Clippy 全目标 `-D warnings`、actionlint 1.7.12 通过。控制帧与地址固定种子变异 8192 轮，另有 FEC 随机输入、截断、重放和乱序测试。No long-running coverage-guided campaign. See [security](SECURITY.md) for the unresolved dependency warning. |

## 网络结果 / Network evidence

[首轮](benchmarks/results.md) · [复测](benchmarks/repeat/results.md) · [纠删矩阵](benchmarks/erasure.csv) · [全链路脚本](benchmarks/FULLCHAIN.md)

- 两轮共 120 个本机试验，六种 RTT 和丢包组合，包含裸 UDP、CUBIC、NewReno、实验性 BBR 和三种 FEC 模式。每组以 2 ms 间隔投入 1000 条 1000 字节消息。Quinn DATAGRAM 试验使用用户态定时转发器，没有使用真实运营商网络。两轮时序数据采自关闭纠删库默认功能前，随后重跑 18 组纠删矩阵结果一致。
- 理想环境全部交付。首轮 150 ms、3% 丢包条件下，CUBIC 自适应交付 129/1000。300 ms、10% 和突发丢包时两轮同一组合分别交付 42/1000、43/1000。单独的极端纠删实验丢失 411 片，自适应恢复 90 片。前者包含发送积压和截止时间，后者只测编码。不能据此主张自适应普遍优于关闭 FEC。
- Two seeded runs cover 120 cases. The full-delivery ideal profile contrasts with 42/1000 and 43/1000 delivery for adaptive CUBIC under profile F. The erasure-only matrix isolates recovery from saturation. DATAGRAM is unreliable and its transport loss counter is not a retransmission rate. These results do not compare against third-party proxy products.
- [Debug TCP](benchmarks/fullchain-debug/report.md) 和 [English report](benchmarks/fullchain-debug/report.en.md) 包括直连、QUIC 和 TLS 各一跳与两跳。240 MiB 有效载荷、30 次 SHA-256、640 次回显和 10 组进程计数一致。Each proxy server was pinned to one logical CPU. The run used an earlier debug binary, with byte-level verification repeated during final acceptance.

### AMD64 交付文件 / Distribution binary

[完整结果](benchmarks/fullchain-release/report.md) · [English results](benchmarks/fullchain-release/report.en.md) · [原始数据](benchmarks/fullchain-release/results.json)

同一套完整 TCP 基准在交付二进制上重跑，30 个数据摘要和 10 组流量计数全部匹配。表内为回环应用层有效吞吐和已建立连接的回显往返时间。其他构建和模拟任务同时运行。实际 VPS 和移动设备需另行测量。

| 路径 / Path | 上传 / Up Mbps | 下载 / Down Mbps | RTT P50 ms | P95 ms | P99 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Direct | 1925.599 | 1362.413 | 0.037 | 1.846 | 5.125 |
| QUIC × 1 | 171.777 | 260.737 | 3.598 | 16.253 | 40.925 |
| QUIC × 2 | 108.903 | 147.716 | 9.466 | 32.432 | 57.870 |
| TLS/TCP × 1 | 482.778 | 445.060 | 4.486 | 14.098 | 22.040 |
| TLS/TCP × 2 | 492.956 | 473.745 | 7.352 | 27.150 | 46.761 |

All application payload hashes and process counters matched on the distribution binary. Server CPU pinning is per process. The one-hop QUIC exit peaked at 15.75 MiB RSS in this short run. These measurements cover loopback under a shared CPU load and do not promise the same throughput, latency or memory consumption under sustained multi-user traffic.

### 限额与发包速率 / Constrained load and pacing

- [限额测试](tests/constrained.py) 和 [实测数据](benchmarks/constrained.json) 使用 AMD64 交付版。Docker 没有执行请求的 cgroup 上限，改以 taskset 和 prlimit 强制约束服务进程，再从内核读回限制值。1 个逻辑 CPU、512 MiB 虚拟地址空间和 256 个 FD。8 条流双向合计目标 100 Mbps，约 90 秒内共核对 34,328 次回显，两个方向各 562,429,952 字节，服务端峰值 RSS 10,668 KiB。结束时活动连接为零。
- The server delivered 100.01 Mbps combined application payload on loopback, about 50 Mbps each way. Its measured CPU time was 9.76% of one CPU. The client and echo fixture ran outside the limits. This is a paced short test without a rate-limiting network device. Resource limits apply to the server process only.
- [额外 10 组极端丢包实验](benchmarks/spacing-10ms/results.md) 将发包间隔调至 10 ms。CUBIC 自适应交付 118/1000，实验性 BBR 自适应交付 984/1000，后者实际挽回 36 条。[三轮对比与计数说明](benchmarks/README.md)。The large gap includes pressure at the sender. Changing rates also changes trial duration and packet grouping. Default CUBIC was retained. The experimental BBR implementation remains opt-in pending fairness and real path tests.

## 已修复 / Corrections

- 先登记 UDP 关联再应答，透明回包套接字保持未连接，避免吞掉下一条请求。Register before acknowledging and preserve the original reply source.
- 同配置重载保留 FakeIP 租约、并发信号量与账户预算。账户、CA 和限速变化有明确的会话失效语义。New streams observe updated exit policy. Failed reloads retain the previous generation.
- 透明模式关闭额外回环入口，缺少必要应用身份时拒绝，启停增加跨用户锁、启动标识和代号。Limit UDP queue memory, report local drops separately and isolate cleanup ownership.
- 更新 GeoIP 解码依赖和 Android UI 测试依赖。Initial test failures were retained as diagnostic evidence during development. No certificate bypass or disabled functional checks were used.

## 部分实现、未实现和环境限制 / Gaps

| 状态 / Status | 范围 / Scope |
| --- | --- |
| 已实现，尚未真机验证 / Device validation pending | Android 前台服务、通知、磁贴、Keystore、开机处理、换网、Root 透传、UID、IPv6 规则、监护与应急恢复。KernelSU permissions, background lifecycle, recovery and dual-stack interception require hardware. |
| 部分实现 / Partial | 限定的 HTTP 正向代理、应用归属、实时诊断、订阅、拥塞自适应、重载、进程退出和多跳。Absolute-form HTTP excludes upgraded or chunked traffic. Use CONNECT. Protocol context is explicit. No arbitrary TLS sniffing. Relay order is provisioned by administrators. Runtime UDP counters do not measure delivery. |
| 未实现 / Absent | 没有 eBPF 接管、原始 L3 隧道、持久断网保护、硬件不可导出的 mTLS 设备私钥、云端控制面或现有连接的断点重放。No persistent kill switch, raw L3 tunnel, hardware-bound client TLS key or application replay. |
| 受环境限制 / Environment | 未验收 RMX8899、真实双卡和 Private DNS、热点、120 Hz、Doze、跨日功耗、长时间低配 VPS、Ubuntu 实机及同条件第三方对照。没有复现用户既往的浏览器报错，不能断言其原因。Real hardware, sustained resource limits, independent audit and remote CI are outstanding. GitHub rejected private repository creation. No external release. |

[设备验证清单与应急恢复 / Device checks and recovery](docs/operations.md) · [复现 / Reproduction](docs/development.md)
