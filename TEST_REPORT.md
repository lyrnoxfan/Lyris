# 0.4.18 验证记录

- Rust：新增 `dns::tests::host_overrides_answer_before_fakeip_and_feed_dialing`（Host DNS 优先于 FakeIP、A/AAAA/HTTPS 处理、直连解析、非法条目拒绝）；全套 lib/bin 与端到端脚本通过。
- Android 单元测试 35 项通过：Host DNS 条目往返与校验、DNS 选项（自动/自定义）、全局代理文案、Host DNS 面板。

# 0.4.17 验证记录

- Android 单元测试 34 项全部通过：DNS 选项识别与往返（自动/自定义 IP/DoT/Host DNS/旧 JSON）、接管模式下 FakeIP 与 Host DNS 的取舍、节点卡片测速显示、链式代理菜单与编辑器。

# 0.4.16 验证记录

- Android 单元测试 34 项全部通过（Robolectric SDK 37 + JDK 26，Gradle 9.7.1 离线，aapt2 包装器）：两页导航与固定中文界面、路由页 VPN/Root 接管方式、DNS 三选项与自定义 JSON 往返、导入无信任确认、链式代理别名+成员编辑器、旧模式迁移（rules/direct → mainland、本地 → VPN）。
- Rust：cargo fmt / clippy -D warnings / cargo test 通过；guard 26 项通过，含热点接口选择器（wlan/swlan/ap/softap/rndis/usb/ncm/bnep/bt-pan/eth，排除 lo/rmnet/dummy/tun）与桥接 UDP 限额测试。
- 真机复测待发布 APK 安装后进行：Root 模式持续连接（>5 分钟）不掉线、Root 分流与全局分流正常、热点共享客户端可上网。

# 0.4.15 验证记录

- 规则数据更新到 Loyalsoldier/v2ray-rules-dat 202612312203，`rules/mainland/update.py --verify` 通过；`cargo test --locked --lib mainland` 4 项通过。
- Android 单元测试 34 项全部通过（Robolectric SDK 37 + JDK 26，Gradle 9.7.1 离线，aapt2 包装器）。覆盖：VPN/Root（含规则分流）均生成 FakeIP DNS 配置、本地监听不启用 FakeIP、旧 `rules`/`direct` 归入 `mainland`、仅剩 proxy/mainland 两种模式、三页导航与精简后的路由界面。
- 真机复测待发布 APK 安装后进行：VPN 与 Root 下国内域名直连、国外域名走代理及自定义规则优先级。

# 0.4.14 验证记录

- 真机：Android 17（SDK 37）、RMX8899、Wi‑Fi 6 链路 2161 Mbps、宽带 1000 Mbps、VPS 172.245.11.87:9443（加拿大，RTT 约 250–300 ms）。用 0.4.14 核心在手机本地代理模式（不经 VPN/root 接管）连接同一 H2 节点，Cloudflare 测速文件 10 秒采样：0.4.13（池 6）8/16 流 474/501 Mbps；0.4.14（池 64、预热 8）8/16/32 流 640/795/939 Mbps。单流约 50 Mbps，受单条 TCP 连接的拥塞窗口限制；同一节点 H3 池 3 时单流 202、16 流 674 Mbps。手机 CPU 非瓶颈（liblyris 约 10%）。
- 回环测试：新增 `tests/web_session_retry.py`。首个 TCP 连接接受但不转发时，0.4.14 约 4.1 秒在第二条连接成功（0.4.13 会耗尽 9 秒预算后失败）；全部握手停滞时约 8.0 秒按 `root_tcp_local_timeout` 计数失败。`tests/web.py`、`web_refusal.py`、`web_h3_blackhole.py` 通过；后者并发 Root 测试的上限断言更新为 64。
- 待办：部署正式签名 APK 后在真机复测 Root 模式与 VPN 模式的连通性和吞吐。

# 0.4.13 验证记录

- 0.4.12 真机摘要为 Android API 37、bpf2socks、H2、performance。32 秒内 TCP 118 次成功、57 次失败，其中客户端超时 34、出口超时 0、拒绝 21、DNS 1、策略 1。595 次 DNS 查询均发出回包，21 次错误应答。不能据此确定每次超时的阶段或推断 VPN 吞吐。
- 在独立网络命名空间运行 tests/web_h3_blackhole.py。H2 暂停 2.7 秒时，0.4.12 在单会话预设下重新建立了第二条连接，0.4.13 复用原连接。performance 预设下 34 条并发 Root 请求均回显正确，未产生响应头超时。断开所有已有 H2 连接的双向转发后，新版约 5 秒换连接，代价是彻底失联时比旧版多等约 3 秒。Root 测试从 guard.sock 注入，不包含手机 eBPF 挂载。
- scripts/verify.sh 使用最终 release 可执行程序通过，Rust 117 项通过、5 项忽略。早期一次原生 QUIC HELLO 测试未触发预期回退，后续完整复跑通过，未修改该测试。未采用更改系统 TCP 自动调节和在 flush 时取消预留的试验。

Linux x86_64 同机独立网络命名空间，tests/vpn.py 真实 TUN，域名入口、performance、HTTP/2、64 MiB TCP，客户端 CPU 0–1，服务端 CPU 2，Python CPU 3。每组交替先后 6 轮，每轮 5 次，表为轮中位数的中位数（Mbps）。两组分开运行。固定服务端组的基线与两端更新组的基线差异反映环境波动。

| 场景 | 0.4.12 | 0.4.13 |
|---|---:|---:|
| 固定旧服务端，回显 | 739.45 | 770.94 |
| 固定旧服务端，下载 | 2161.61 | 1684.68 |
| 两端同时更新，回显 | 844.50 | 948.37 |
| 两端同时更新，下载 | 2209.88 | 2488.92 |

仅更新客户端时下载中位数下降约 22%，两端一起更新时两项均有改善。未验证手机公网速率和 Root 实际联网情况。

# 0.4.12 验证记录

- 基线 ea1917a（0.4.11）。在独立网络命名空间用 tests/web_h3_blackhole.py 中继模拟已认证 H3 突然失去 UDP，旧版当前请求 9.00 秒后重置。新版 release 同一请求 2.14 秒经 H2 成功回显，下一请求 0.02 秒。已建立 H2 全部静默且无 FIN/RST 时，2.09 秒换连接成功。冷 H3 回退 4.15 秒。只验证新流建立，不能恢复已断开的字节流。
- scripts/verify.sh 通过，Rust 117 项通过、5 项忽略。新增 H2 空闲流共享额度单测。tests/web_refusal.py 将元数据与首包合并写入，避免快速拒绝时两次写入间连接被关闭，仍验证逐流拒绝次数及后续可用性。Root guard.sock 模拟入口、FakeIP、出口 DNS、TCP/UDP 回显在 h2、h3、https 下通过。
- Linux x86_64 同机隔离 VPN TUN，客户端与服务端同时切换。tests/vpn.py 设 LYRIS_VPN_DOMAIN=1、LYRIS_VPN_PRESET=performance、LYRIS_VPN_BENCH=1、LYRIS_VPN_BENCH_MIB=16、LYRIS_TEST_DOWNLOAD=1。前三轮旧版先测，后三轮新版先测。每轮 5 次取中位数，表内为 6 轮中位数和范围（Mbps）。未加入公网延迟或丢包。

| 项目 | 0.4.11 | 0.4.12 |
|---|---:|---:|
| h2 echo | 1026.28 (744–1590) | 801.84 (531–1785) |
| h2 download | 2473.86 (1537–5649) | 2894.18 (1000–5027) |
| h3 echo | 454.91 (235–661) | 436.24 (244–617) |
| h3 download | 1166.53 (604–1462) | 1140.24 (711–1393) |

H2 下载中位数提高但回显下降，H3 两项略降。轮间波动大，不能据此认定实际速率提升。未连接 Android 实机，未验证公网吞吐与手机内核实际接管。

# 0.4.11 验证记录

- 回退后传输层代码与 0.4.8（提交 7b403fc）完全一致：H2 `initial_window_size=16 MiB`、`initial_connection_window_size=32 MiB`，原生 QUIC 单连接；删除 `tests/quic_tcp_pool.py` 并恢复 `scripts/verify.sh` 与 CI 步骤。
- 本轮补充计数后重新完整跑完：`scripts/verify.sh` 返回 0（Rust 39+65+11+1 项通过、3 项 ignored；严格 Clippy、全部 Python 回环与 Linux install 测试通过）。ARM64 Android 核心交叉编译成功；Gradle `:app:testDebugUnitTest :app:assembleDebug :app:assembleRelease :app:lintDebug` BUILD SUCCESSFUL；`verify-apk.sh` 通过 Debug APK 的包名/版本/离线资源/ARM64 ELF/16 KiB 对齐检查。Gradle 本地 Release 输出为 unsigned APK，正式签名与发布哈希需由 CI publisher 核验，尚未推送/发布。
- 新增 Root TCP/UDP 诊断子计数：把出口回传 code 6（`root_*_exit_timeout`）、Root core 本地建流 deadline timeout（`root_*_local_timeout`）、UDP DNS/策略失败及此前未细分 I/O/协议错误（`root_*_other`）分开，同时保留旧总计数；源码单测覆盖各类。Android 状态与导出同步展示，实际验证待运行。
- 真机证据（用户附件）：`lyris-diagnostic_19.json`（0.4.10 h2 Root）45 秒，`root_tcp_opened=26`、`root_tcp_failures=18`（13 timeout/1 refused/1 DNS/3 未归类），rx 97,639 B、`fakeip_misses=6`；另有 `root_udp_failures=7`（4 timeout/3 未归类）与 DNS failures=0。`lyris-diagnostic_18.json`（0.4.10 h3 Root）67 秒，TCP opened=148、failures=15（11 refused/2 timeout/1 DNS/1 blocked），rx 1,050,441,060 B，`h3_fallbacks=1`、DNS failures=8。现有统计不能区分 H2 客户端建流超时与出口目标拨号 timeout，不足以确认传输层根因。

# 0.4.10 验证记录

- 新增 `tunnel::mux_pool_limits_follow_preset_window` 和 `tests/quic_tcp_pool.py`：后者通过多客户端 UDP NAT 统计客户端源端口数，4 条并发 `quic` TCP 流在旧单连接代码上只产生 1 个源端口而失败（红），在新池化代码上精确使用 4 条 QUIC 连接，随后 8 条顺序流全部复用 4 条连接不增长（绿）。
- 严格 Clippy 全过；本地绑核预热（固定 2361 MHz）回环 A/B（`performance` 预设，`quic` 原生）：1 流 2265→2207 Mbps（不变），4 流中位 2267→4540 Mbps（2.0x），8 流中位 2148→4294 Mbps（2.0x）。
- `scripts/verify.sh` 完整通过（含新增 `quic_tcp_pool.py`、网络切换 rebind 迁移 `migration.py`、`quic_hello_stall.py` 与全部既有回环测试）。额外 `quic_path.py` 两组弱网中继配置通过（默认 280ms RTT/1% 丢包及 cubic 120ms RTT/2% 丢包）。0.4.10（versionCode 44）ARM64 release 核心、Android 40 项单测、Lint 与 Debug APK 校验通过。

# 0.4.9 验证记录

- 新增 `web::h2_windows_cover_multi_gigabit_bdp_with_margin`：验证半窗口（32 MiB）下 50ms RTT 支持 ≥5 Gbps（实测理论 5.37 Gbps，为千兆 5 倍余量）、连接窗口 ≥2 倍流窗口。
- 同机严格 A/B（只改 H2 `initial_window_size` 与 `initial_connection_window_size`，其余参数完全不动；原生 Rust 多线程 TCP 延迟中继模拟 RTT，服务端绑核 0,1、客户端 2,3、负载 4，每次前预热至核频率稳定 2361 MHz）：
  - 单流下载：RTT 40ms 1729→4410 Mbps，80ms 987→3527 Mbps，120ms 678→2462 Mbps。
  - 单流上传：RTT 40ms 1686→3753 Mbps，80ms 1007→3266 Mbps，120ms 671→2319 Mbps。
  - 4 流下载 RTT 80ms：3704→6464 Mbps；4 流上传 RTT 120ms：2938→6175 Mbps。
- 试验后未采纳的改动已还原：`tune_tcp_buffers` 4MB→32MB（无收益，固定窗口不在 socket 层）、H3 MTU 探测开启与池上限 3→6（略降）。H3 单流本地回环基线约 2.2 Gbps。

### 基准更正（后续轮次补充）

- 上文 1729/987/678 → 4410/3527/2462 Mbps 等对比来自带 `thread::sleep` 节拍的 TCP 延迟中继；后续用零睡眠忙轮询中继（RTT 实测标定误差 <0.7ms，客户端/服务端/Python/中继绑核完全不重叠）复测时，原始 16/32 MiB 窗口在 RTT 0/40/80/120 ms 的单流吞吐中位数为 3265/2861/2328/2015 Mbps，64/128 MiB 窗口为 2904/2680/2075/1883 Mbps。即旧窗口本身在干净链路下并不构成 450 Mbps 级限制，先前倍数不可作为公网提速依据；0.4.9 保留的窗口改动仅作为流控上限放宽，不改变协议兼容性，真机效果以用户实测为准。
- 新增可选基准 `vpn::tun_throughput_bench::socketpair_tun_h2_proxy_speed`（`--ignored` 手动运行，自起服务端与 TCP 目标、带子进程/临时目录自动清理，支持 `LYRIS_BENCH_BIN`、`LYRIS_BENCH_SERVER_PORT`、`LYRIS_BENCH_NODE_ADDR` 环境变量接入外部中继）。严格 Clippy 通过。
- GSO/GRO 保留且支持多客户端 NAT 映射的 UDP 中继逐段独立丢包测试（H3 TCP 流）：RTT 20ms 丢包 0% 单流约 2.02 Gbps；RTT 60ms 丢包 1% 下 BBR 单流中位 1034 Mbps、Cubic 803 Mbps、NewReno 1004 Mbps，因此未更改 QUIC 拥塞算法与 MTU/池参数。

# 0.4.8 验证记录

- 新增 `tunnel::dial_budget_replies_before_flow_budget_and_maps_elapsed_to_timeout`：断言 `DIAL_BUDGET(8s)+1s <= OPEN_BUDGET(9s)` 且 `DIAL_BUDGET < SETUP(10s)`，并验证超时预算耗尽返回 `io::ErrorKind::TimedOut` 而非 `Refused`。
- 完整 `scripts/verify.sh` 退出码 0（Rust 39+65+11+1=116 项通过、4 项忽略；严格 Clippy 与全部 Python 回环脚本通过）。H3 冷启动回退仍为 4.15s，热流超时仍为 9.00s、下一流 0.15s 走 H2，时序回归未受 8s 拨号预算影响。
- 真机 0.4.6 诊断（`lyris-diagnostic_13.json`）确认：Root DNS `root_dns_sent` 146 等于 `root_dns_queries` 146，`root_dns_failures`/`fakeip_misses` 均为 0，桥接零丢包零自环拒绝；TCP 61 次失败=29 refused+32 timeout 全部归类，证实桥接 DNS 回包链路恢复。

# 0.4.7 验证记录

- 新增 `server::tests::refusal_code_separates_dns_policy_timeout_and_refused_targets` 并扩展 `guard::root_tcp_classifies_nested_timeouts_and_peer_refusals`：覆盖 code 2–7 映射、嵌套 context、本地 `ConnectionRefused`/`ConnectionReset`、DNS/策略标记和 UDP 分类。严格 Clippy 和 `tests/web_refusal.py`（含 `root_tcp_dns`/`root_tcp_blocked` 不随端口拒绝增长）通过。
- 诊断导出在原有字段基础上追加 4 个可选计数，旧核心 JSON 缺这些键时导出为 `null`。插件镜像与 Robolectric 镜像均用 `LYRIS_MAVEN_REPO`，已验证 Google 镜像上的插件标记 POM 返回 200 且 SHA-1/SHA-512 校验文件齐全。

# 0.4.6 验证记录

- 完整 `scripts/verify.sh`（含严格 Clippy 和全部 Python 回环脚本）退出码 0。`web_h3_blackhole.py` 新增 `h3_fallbacks` 计数断言：修复前核心冷启动切到 H2 但计数为 0 触发断言失败，修复后冷启动计数为 1，热超时下一流走 H2 后仍为 1。
- Linux CI 将 `web_refusal.py` 改在 `unshare --user --map-root-user` 中运行，不改动宿主机 UID 映射或 guard 检查。Android CI 仅为 `nativeruntime-dist-compat` 与 Robolectric 运行时资源指定 Google Maven Central 镜像，已核对 HTTP 200、SHA-1 与 SHA-512 校验文件。
- 0.4.6（versionCode 40）ARM64 release 核心、Android Debug/Release 构建、40 项单测（0 失败、0 跳过）、Lint 与 Debug APK 签名校验、原生一致性、16 KiB 对齐均通过。

# 0.4.5（未发布）验证记录

- `scripts/verify.sh` 全部通过，默认 Rust 测试 114 项通过、4 项忽略。补充的第八候选回补用例和严格 Clippy 通过。ARM64 交叉编译、Android Debug / Release 构建、40 项单测、Lint 和 Debug APK 的签名、原生文件一致性与 16 KiB 对齐检查通过。
- `tests/web_refusal.py` 在本地通过 Root IPC 查询 FakeIP，再经 H2 请求该地址。出口 DNS 先答 `::1`，200 ms 后在原请求上答 `127.0.0.1`，仅后者有监听。0.4.4 返回 `ConnectionResetError`，0.4.5 完成回显。H2、H3、HTTPS 各连续拒绝 12 条流后仍能复用会话。Linux 双架构发布流程执行此回归。
- 桥接测试检查 32 次 1100 字节 UDP DNS 回显与发送计数。健康通道测试检查新旧帧、截断、重复和重连，累计值从 4 增至 6。独立执行 10.5 秒 DNS 延迟测试通过。
- H3 回环中继按客户端源地址分离上游 UDP 套接字，避免预热连接改变主连接的回程。冷启动丢包后经 H2 成功，已建会话丢包约 9 秒后记录一次 TCP 超时、零次对端拒绝，下一流经 H2 成功。
- 以上覆盖本机套接字、桥接与出口。未验证目标手机上的 eBPF 挂载、C 中继至应用的最后一段回程、运营商链路或公网吞吐。

# 0.4.4 验证记录

- H3 回退端到端（UDP 中继在指定包数后丢包、TCP 同端口转发到真实 HTTPS V2 服务）：0.4.3 基线 `tests/web_h3_blackhole.py` 冷启动首流在 10 秒失败；0.4.4 冷启动 `/session` 阶段黑洞 4.1 秒内经 H2 成功，已建立 H3 会话后全部 UDP 丢弃时首个流 9.0 秒分类并退休 H3，下一流 0.15 秒经 H2 成功。
- QUIC HELLO 黑洞：0.4.3 基线 probe 10 秒超时且没有 TCP 连接；0.4.4 3 次重复均 3.1 秒回退 TCP 成功（中继计数允许 4 个客户端 UDP 包后丢弃，TCP 接受 1 条）。
- C DNS 回包重试：注入连续两次 `EAGAIN`，旧补丁返回 -1 丢包，新补丁最多 4 次短 poll 重试后回包送达（connected/unconnected 均通过）；IPv6 回环 token 实 socket 测试仍通过。桥接 `build-bridge.sh` 以 NDK shim 完整 `-Wall -Wextra -Werror` 重编译通过。
- Root DNS 预算：`root_dns_waits_for_configured_timeout_past_ten_seconds`（10.5 秒后回包）ignored 专项运行通过；默认 `cargo test`、strict Clippy、`scripts/verify.sh` 退出码 0。
- 更正 0.4.3 的 C DNS 说明：固定上游 connected 分支本来已使用 listener + `IP_PKTINFO`，真实问题是 unconnected raw 源地址伪造；0.4.3 shell 测试的 `CONN=` 被 `getenv()` 视为非空，误把 connected 路径计为失败。
- Android：AArch64 Release core 交叉构建，Gradle `:app:testDebugUnitTest :app:assembleDebug :app:assembleRelease :app:lintDebug` 成功；`verify-apk.sh` 确认核心与本轮产物逐字节一致、桥接库为含重试补丁的 AArch64 16 KiB 对齐产物、无 WX LOAD。本机核心 SHA-256 `1b94d4d888619d7b43bd7ac13a3043050b0208743573b6ee385ad0c78ff97d8c`，Debug APK SHA-256 `7f564c214891b0c7be000ea1999ed74511e12299281466119a4ca8484597faf7`。
- 限制：仍无 Android 真机内核 eBPF/KernelSU 环境，Root 真机需安装 0.4.4 复测；本轮所有回退/超时数据均来自本机回环真实进程与 socket。

# 0.4.3 验证记录

- C 桥接对照实验（编译上游 `core/flow_metadata.h` 与 `dns/relay.c` 在真实 Linux UDP socket 上测试；0.4.4 更正）：上游 `e95363c` connected 分支实际走 listener+`IP_PKTINFO`，可通过；非 connected 分支走 raw 伪造源地址路径失败。0.4.3 测试环境变量 `CONN=` 被 `getenv()` 当作非空，曾把 connected 误判为丢失。补丁统一走 listener+`IP_PKTINFO` 后两类送达且源为 `token_addr:bridgePort`；`build-bridge.sh` 本地完整 `-Wall -Wextra -Werror` 编译通过。
- H2 拒绝帧 A/B：用未修改的 0.4.2（commit `f7803fd`）编译的二进制运行 `tests/web_refusal.py` 立即失败（`refused=0`）；0.4.3 二进制在 `h2`、`h3`、`https` 下连续 12 次不可达目标全部返回 `Refused`（`root_tcp_timeout=0`、`h3_fallbacks` 增量为 0），后续正常流量通过。h2 crate 源码与独立探针验证：`drop without shutdown` 丢 DATA 发 CANCEL，`drop with shutdown` 干净送达完整 JSON + EOF。
- DNS 回归：生产 `dns_datagrams` 在 >1 秒空闲后同一通道继续应答，上游超时时返回带原查询 ID 的 SERVFAIL；`cargo test`、`clippy -D warnings`、完整 `scripts/verify.sh` 均退出码 0。
- 限制：仍没有 Android 真机内核 eBPF/KernelSU 环境可直接在此执行；Root 真机行为需用户在设备安装 0.4.3 后实测。

# 0.4.2 验证记录

- 单元：`web::` 共享会话只在流损坏/超时时淘汰；`wire::` 拒绝应答为类型化错误；`tunnel::` 节点地址过滤合成地址池且预算耗尽改为等待；`guard::` 桥接自环与健康报告帧（含自环计数）通过。Rust 二进制 58 项通过。
- 限制：Root 真机（bpf2socks 内核拦截、自环是否发生、UDP 出站失败原因）仍需设备诊断确认；本轮新增计数用于下一次导出定位。

# 0.4.1 验证记录

- Root：bpf2socks 配置与启动参数统一在 IPv6 DNS 拦截可用时传 `--dns-enhancement`；回归测试校验配置开关和命令行参数。Android Profile 测试覆盖 Root 代理/大陆/规则默认 DNS 强制 `ipv4_only`，自定义 DNS 不受覆盖。
- 传输：HTTPS V2 客户端与服务端 H3 显式使用 `initial_mtu(1200)`；Pool 冷却测试覆盖 `h3` 与 `https` 切换到 H2，流建立失败会清理 H3 会话并重试一次。`tests/web.py` 的 H2/H3/https 与两跳用例通过。
- 限制：以上为本机回环与单元验证；Root 真机 bpf2socks 内核拦截、DNS 策略、H3 丢包路径仍需手机复测。

# 0.4.0 开发验证记录

- Root 内部健康 IPC 扩展为独立握手（opcode 5）和定长聚合报告（opcode 6、IPv6 标志、两个大端 64 位计数）；兼容旧 opcode 1 会话。网络变更 opcode 4 不被报告覆盖，断开时清除 Root 状态。单元测试覆盖握手、报告解析/截断与会话清理。
- DNS 配额和重载：独立 Rust 满载测试验证普通 UDP 饱和时 DNS 使用保留容量、服务端用户级与全局上限及仅合格 QUIC HELLO 探测名额；`tests/dns_pipeline.py` 三轮验证满载下 TCP/UDP DNS、前后重载、上游尝试/失败计数与普通流关闭后的名额回收。
- Root bridge UDP 首包预算成功后才创建映射和 worker；重载/丢包计数按固定 IPC 扩展限频报告。DNS framed 接收仍受总字节预算约束，在普通队列饱和时可借用独立且有限的 DNS 字节预算。回归覆盖 FIFO、满队列丢弃、结束队列重开和预留释放。
- VPN TUN 及 bridge 变更保持单一 Root bpf2socks 数据面。socketpair 下载基准收听 `127.0.0.1` 且只接受一条测试连接；单次 64 MiB 数据验证字节内容。该数字是本机协议栈/CPU 指标，不能代表真机或公网吞吐。
- Rust：`cargo fmt --all -- --check`、离线 locked strict Clippy 和完整 `cargo test --locked --offline` 通过（39 library + 55 binary + 11 FEC + 1 erasure tests；另 3 个 opt-in cases ignored）。`scripts/verify.sh` 退出码 0；其 e2e、web、DNS、chain、churn、schema、安装/卸载等回环集成组全部通过。最后一次 `offer_dns` 队列路由调整后，`tests/dns_pipeline.py` 再连续三轮通过。
- Android：AArch64 Release core 交叉构建，Gradle `:app:testDebugUnitTest :app:assembleDebug :app:assembleRelease :app:lintDebug` 成功，另以 `--rerun-tasks` 强制重跑单元测试成功；APK 检查确认 ARM64 核心/bridge 与本轮产物逐字节一致、离线资源完整、16 KiB 对齐、无 WX LOAD。正式发布 APK 经 CI 正式签名；下载后核验 Release SHA256SUMS、签名指纹 `0e9647591dca8ea8c1c1af866435f2aacb1a486758feaabed7b70d0154db1dda` 与 16 KiB 对齐。发布 APK SHA-256：`1e46d22258befe7b585c3434adc8cead586536eea9adc9c6b55d62219d0d8c39`。本机 Debug APK SHA-256：`40dbccd037e89eba8da33043678629df8055dc379021b6dba5b85a1855618597`；Debug 测试证书与正式版不同。本机构建的 Release APK 未签名。
- 同机 Release socketpair TUN，2 workers、64 MiB，每次校验接收全部内容均为预设字节，三轮 **5373.6 / 5573.0 / 5274.4 Mbps**。这是本地环回协议栈与 CPU 指示，和 Android/ISP/公网速度无直接推断关系。

# main（0.3.21 之后，VPN 限速与 Root 数据面修复）验证记录

- 0.3.30 startup diagnostic: IPv6 option failures emit a dedicated stage; Android `rootFailure` retains it, ProfileTest verifies the whitelist, and Design.kt provides a localized message. Non-family errno are excluded from IPv4 downgrade.

- 0.3.28 IPv6 preflight: probe binds TCP6/UDP6 and sets the exact `IPV6_TRANSPARENT`/`IPV6_RECVPKTINFO` options requested by the pinned helper; family-absence errno selects IPv4-only; option denial (EPERM/EACCES/ENOPROTOOPT/EINVAL) surfaces an error rather than silently bypassing IPv6 traffic. Compile and host tests cover configuration/rule paths; Android kernel-specific option behavior remains device validation.

- 0.3.27 IPv4-only Root: config disables IPv6/DNS-hijack v6 listeners when family capability is absent; rule plan skips IPv6 token route add/verify/remove. Journal test confirms upgrade recovery preserves this choice. Host-independent tests exercise selection/config; device-level bpf2socks/Android socket capability remains pending.

- 0.3.26 UDP batching: `udp_writer` 首包立即进入 sink，再排空最多 63 个现有队列项后 flush；128 个已排队 UDP 数据报顺序/字节内容逐个对账；计数型 Sink 直接统计 `poll_flush`，确认实际恰为 2 次 flush。该模型仅证实本地无损及 flush amortization，不等于 Android 公网吞吐数值。

- 本机 socketpair 的窗口调整实验没有测出稳定收益。TUN TCP 和 VPS 隧道是两段不同的连接，计算 TUN 的带宽时延积时使用 VPS 的 RTT 并不能解释手机约 150 Mbps 的现象。保留原默认窗口，后续分别测 TUN、外层传输与真实端到端吞吐。
- 回归覆盖全局 UDP 配额耗尽时的 TCP 数据转发、bridge 预留期间的双栈 TCP/UDP 绑定，以及默认出口短暂断开时的事件合并。TUN 容量用本地栈验证：单槽位下，第一条尚未完成握手的连接占用名额，第二条不再分配协议栈 TCP socket；同 tuple SYN 重传不会创建第二个 stream，RST/Closed 后新 tuple 可以复用名额；32 次连续短连接 churn 也全部回收。设备 Root/eBPF 数据面未在本机验证。

- 0.3.24 热修复验证：`cargo clippy --all-targets -- -D warnings`、`cargo test --locked`（39 库 + 29 二进制测试，1 个专项默认忽略）、`bash scripts/verify.sh` 退出码 0；Android `:app:testDebugUnitTest :app:lintDebug` 成功。重点覆盖旧 Root journal 迁移清理、无 journal 孤儿规则扫描、UID 0 DNS 放行和 bpf2socks token 监听地址。

- 对照与修改概要：
  - VPN/代理：取消 Tokio 2 worker 限制；vendor（MIT/Apache-2.0）`netstack-smoltcp 0.2.5` 修补 Nagle/延迟 ACK、内部控制环容量上限、读取缓冲按块初始化、`poll_shutdown` 提前返回以及收包/协议栈协同调度；`vpn.rs` 收发窗口设为 512 KiB；QUIC/UDP 调整数据报缓冲区、队列与发送超时；可靠流上的 UDP 改为批量写入；HTTPS H2/H3 会话增加 keepalive、失败会话剔除与 `clear` 关闭清理；服务端分离 TCP/UDP 配额并对超限流显式拒绝。
  - Root：只保留 bpf2socks。删除 TPROXY、Root TUN、自动回退、兼容模式、网络共享、旧 UI 与对应脚本/测试；`guard.rs`、`rules.rs`、`bridge.rs` 收敛为 bpf2socks 路径，Root 只安装 IPv6 token 策略路由、拉起并监督独立 `libbpf2socks.so`，数据通过 `guard.sock` 交给 Rust 核心。bpf2socks 从 flow-metadata TLV 取 UID；Root 心跳保持 6 次阈值并先有界清理再报错。升级时检测到旧 TPROXY/Root TUN 守护会话会先停止再启动 bpf2socks。
- 本机可运行验证：
  - `cargo fmt --all -- --check`、`cargo clippy --all-targets --locked -- -D warnings` 通过；`cargo test --locked` 通过（39 个库测试 + 27 个二进制测试，其余专项/基准测试默认忽略）。
  - `bash scripts/verify.sh` 退出码 0，覆盖 e2e、web、client_chain、device_check、lifecycle、migration、churn、encrypted_dns、config_schema 与安装包测试（本机额外使用临时解压的 `curl` 与 Python 测试依赖）。
  - Android：`:app:testDebugUnitTest :app:assembleDebug :app:assembleRelease :app:lintDebug` 成功，34 项单元测试通过；使用调试密钥签名的 Release 测试包与 Debug 包均通过 `client/android/scripts/verify-apk.sh`（AArch64 ELF、16 KiB 页对齐、非 WX LOAD、内嵌 liblyris.so/libbpf2socks.so 与当前构建逐字节一致）。
- 基准（本机 aarch64 proot，仅作为 CPU/用户态协议栈指示）：`vpn::tun_throughput_bench::socketpair_tun_download_speed --release --ignored --nocapture`，64 MiB 本地下载，HEAD 固定 2 worker 约 2730.5 Mbps，修复后 2 worker 约 4752.8 Mbps，8 worker 约 4913.7 Mbps。
- 限制：当前 proot 环境禁止 `unshare`/`/dev/net/tun`，未运行 `tests/vpn.py`；旧 TPROXY/Root TUN 专项脚本已删除。没有 ADB 真机。Android 真机的 KernelSU/SELinux、Wi-Fi↔蜂窝切换、后台冻结和公网千兆 VPN TCP/UDP 仍须真机复测；测试 APK 使用调试签名，与正式版/CI 签名不兼容，安装前应备份配置。

# main（0.3.21 之后）验证记录

- 针对实机 HTTPS V2（HTTP/2 100–200 Mbps、HTTP/3 ~300 Mbps）速率瓶颈与 Android Root 三驱动设置繁杂问题完成优化：
  1. `src/web.rs` 与 `src/server/web.rs`：客户端与服务端 `h2` 显式配置 `.max_send_buffer_size(4 * 1024 * 1024)`（突破 `h2` 0.4 默认 400 KiB 单流发送缓冲瓶颈，服务端同步提升 `max_concurrent_streams` / QUIC 双向流至 256）；将 `h2_body` 的 `1 MiB duplex` + 写协程双拷贝改为 `H2Body` 直接驱动 `h2::SendStream::reserve_capacity`/`poll_capacity`/`send_data`；为 H2 与 H3 统一加入活跃流计数并按性能预设扩展连接池（`window_mib >= 16` 时 H2 最多 6 条、H3 最多 3 条 QUIC 连接），在首次真实流量建立后后台预热备用连接，避免测速并发建流全部落入首条连接。
  2. `src/fec/settings.rs`、`src/tunnel.rs`、`src/vpn.rs`：QUIC 提升 `initial_mtu(1350)`、拥塞控制初始窗口（BBR `256 KiB` / CUBIC & NewReno `128 KiB`）与 UDP 套接字缓冲（`8 MiB`）；`netstack-smoltcp` 收发缓冲设为 `1 MiB` 减少每条 TCP SYN 零填充开销。
  3. Android（`Settings.kt`、`Client.kt`、`Profile.kt`、`DetachedRoot.kt`）：主设置页移除「Root 接管方式」三选一入口，状态与通知在默认模式简洁显示「Root」，底层兼容模式与 IPv6 DNS 开关保留在「紧急恢复」弹窗内；默认 TPROXY 模式遇到内核/iptables 兼容性错误且回滚干净时，自动回退一次至 Root TUN。
- 验证结果：`cargo fmt && bash scripts/verify.sh`（Clippy `-D warnings`、全部 Rust 单元测试与全部 Python 端到端/Web/DNS/Schema 测试）、独立命名空间真实 TUN 回归 `tests/vpn.py`（默认/H2/H3）及 Android `./gradlew :app:testDebugUnitTest --rerun-tasks`（含精简后 Root UI 与 `shouldFallbackToRootTun` 单测）全部通过。
- Linux x86_64 同机隔离真实 TUN（Release 构建，`performance` 预设，`LYRIS_VPN_BENCH_MIB=16`，150 ms 项另测 `64 MiB` 稳态）：

| 隧道 | 额外 RTT (ms) | 首字节 (ms) | TCP 回显 (Mbps) | TCP 下载 (Mbps) | UDP IPv4 / IPv6 (Mbps) |
|---|---:|---:|---:|---:|---:|
| VPN h2 | 0 | 1.37 | 3785.20 | 8499.58 | — |
| VPN h2 | 40 | 84.44 | 772.62 | 1558.53 | — |
| VPN h2 | 100 | 204.30 | 423.41 | 650.19 | — |
| VPN h2（64 MiB 稳态） | 150 | 303.74 | 379.92 | 466.69 | — |
| VPN h3 | 0 | 2.37 | 2219.20 | 4306.99 | 219.61 / 218.39 |
| VPN quic | 0 | 1.44 | 1495.95 | 4639.14 | 217.50 / 225.74 |

- 限制说明：当前容器内核缺少 `iptable_mangle` 模块，未运行 `scripts/test-tproxy.sh` 与 `scripts/test-root-tun.sh`；Linux 同机隔离压测不替代 Android 实机公网千兆带宽与 KernelSU/SELinux 验证（实测 H2 满速时请确保服务端 `lyris` 也同步升级以生效服务端 4 MiB H2 发送缓冲）。

# 0.3.21 验证记录

- 格式、Clippy、78 项常规 Rust 测试通过，另有 4 项默认跳过。单独运行 scripts/test-root-tun.sh、scripts/test-tproxy.sh（含纯 TPROXY）、tests/web.py、tests/vpn.py（域名 h2、h3、https）通过。覆盖无 IPv6 路由时的 UDP 地址回退、开流拒绝、网卡属性通知和清理。
- Linux x86_64 同机隔离网络，0.3.20 服务端，分别运行 0.3.20 与 0.3.21 release 客户端，performance 预设，localhost 入口与测试证书。每项 3 轮，每轮 5 次取中位数，再取轮中位数。TCP 首字节包括应用连接和首次回显，下载从首字节后计时。吞吐单位 Mbps。
- tests/vpn.py 使用 LYRIS_VPN_BENCH=1 LYRIS_VPN_BENCH_MIB=12 LYRIS_TEST_DOWNLOAD=1 LYRIS_VPN_PRESET=performance LYRIS_VPN_DOMAIN=1，指定 LYRIS_VPN_TRANSPORT、LYRIS_BIN 和 LYRIS_VPN_CLIENT_BIN，Root TUN 另设 LYRIS_TEST_PEER，延迟链路设 LYRIS_TEST_RTT=40。

| 入口 | 额外 RTT (ms) | 首字节 (ms) | TCP 回显 | TCP 下载 |
|---|---:|---:|---:|---:|
| Root TUN h2 | 0 | 3.24 → 2.57 | 1009.24 → 1123.91 | 3282.84 → 3194.53 |
| Root TUN h2 | 40 | 124.24 → 84.26 | 651.23 → 648.04 | 1606.14 → 1586.05 |
| VPN h2 | 0 | 2.98 → 3.9 | 2538.38 → 2122.63 | 6096.01 → 6610.01 |
| Root TUN h3 | 0 | 4.3 → 3.63 | 644.05 → 840.83 | 2426.36 → 2185.17 |
| VPN h3 | 0 | 2.66 → 3.45 | 1072.22 → 1555.39 | 3531.62 → 3679.8 |

模拟 40 ms 链路首字节缩短约一次往返。吞吐没有一致提升，尤其 VPN h2 回显和 Root TUN h3 下载下降。未保留实验性的本地 MSS 改写。未测 Android 真机、公网带宽、实际 eBPF 挂载或 IPv6 mangle 自动打标。

# 0.3.20 验证记录

- 新增 `bash scripts/test-root-tun.sh`。通过独立用户及网络命名空间内的 veth、TUN、HTTP/2、HTTP/3 和自动模式，验证普通 IPv4 应用套接字、mangle OUTPUT、独立路由表、TCP/UDP DNS、FakeIP、域名节点、出口解析及 TCP/UDP 回包。客户端和服务端只连接隔离环境，测试域名使用本地证书。测试内仅映射 UID 0，在测试命名空间临时移除两个针对该 UID 的豁免，靠回环豁免保护上游，不能验证手机多 UID 行为。
- IPv6 使用 SO_MARK 验证策略路由、AAAA、真实 TUN 和 TCP/UDP 回包。环境缺少 IPv6 mangle 表，未验证 IPv6 自动打标。Android 仍要求双栈接管。测试中在 TCP 连接活跃时退出状态命令，原连接可以继续通信。验证正常停止和核心被杀后网卡、IPv4 规则与策略清理。
- 原 TPROXY、REDIRECT、普通 VPN 的 HTTP/2 和 HTTP/3 隔离回归通过。Rust 常规测试通过 76 项，跳过 4 项，另单独运行上述命名空间测试。格式与 Clippy 通过。
- 未连接 Android 实机。未验证目标手机的 KernelSU、SELinux、系统 UID 防火墙、后台冻结或实际公网吞吐。升级不会自动切换原驱动。

# 0.3.19 验证记录

- 以 GitHub main 的 0.3.18 为基线。在独立网络命名空间分别运行 `bash scripts/test-tproxy.sh` 和 `LYRIS_TEST_TPROXY_ONLY=1 bash scripts/test-tproxy.sh`，验证 IPv4 REDIRECT 与纯 TPROXY、原始目标恢复、UDP DNS 发包确认、同一连接跨一秒空闲期、端口重用、清理和重复清理。测试用 SO_MARK 模拟被选中的应用。环境无 IPv6 mangle 表，仅测 IPv6 套接字、策略路由和原始目标。
- 0.3.19 客户端配 0.3.18 服务端，通过独立 guard.sock 桥接测试 HTTP/2、HTTP/3、自动模式的 FakeIP、出口解析、TCP 与 UDP 回包。此测试单独验证桥接与核心，不模拟手机固件。
- 性能测试在 Linux x86_64 同机隔离 TUN 中，使用 release、performance 预设、localhost 解析和本地测试证书。客户端与服务端同时切换，三轮交替。表内吞吐为五个样本的轮中位数再取三轮中位数，单位 Mbps。每轮另测一次连接重叠时的首字节。

| 项目 | 0.3.18 | 0.3.19 |
|---|---:|---:|
| HTTP/2 已有活跃流，第二条连接首字节，模拟 40 ms RTT | 308.29 ms | 130.97 ms |
| HTTP/2 TCP 8 MiB 回显，模拟 40 ms RTT | 395.19 | 496.65 |
| HTTP/2 TCP 16 MiB 回显 | 1612.06 | 2180.14 |
| HTTP/3 TCP 16 MiB 回显 | 1069.54 | 957.32 |
| HTTP/2 IPv4 / IPv6 UDP 1100 B | 226.96 / 240.27 | 265.99 / 237.38 |
| HTTP/3 IPv4 / IPv6 UDP 1100 B | 161.13 / 169.78 | 182.18 / 170.52 |

复测重叠连接用 `LYRIS_BIN=target/release/lyris LYRIS_VPN_TRANSPORT=h2 LYRIS_VPN_DOMAIN=1 LYRIS_VPN_PRESET=performance LYRIS_VPN_BENCH=1 LYRIS_VPN_BENCH_MIB=8 LYRIS_VPN_OVERLAP=1 LYRIS_TEST_RTT=40 python3 tests/vpn.py`。延迟仅施加于 TCP 负载。回环吞吐波动大，HTTP/3 TCP 轮中位数为旧版 1068–1561、新版 738–1397。未改 HTTP/3 数据转发，不据此推断公网速度。未采用实验中的 HTTP/2 直接写入或缩小 TUN 缓冲方案。没有实机验证 Android 17、KernelSU、划掉任务或手机千兆。

# 0.3.18 验证记录

- 针对 Android 17（API 37）真机诊断日志（`root_dns_queries: 112`、`root_dns_failures: 110`、`transport: h2`）定位并修复三类根因：
  1. Root 模式下 `ProxyService` 保持前台服务（`Root · bpf2socks` / `Root · TPROXY`）与网络监听，防止 `app_uid` 切后台被 Android `BpfNetMaps` 阻断；TPROXY `OUTPUT` 改为 `-A OUTPUT` 追加、Android 目标启用 `NETLINK_SOCK_DIAG`、放行 IPsec UDP `500`/`4500`、放开 `netd`（`uid=0`）Private DNS DoT `tcp:853` 接管；修复 `bpf2socks` UDP 桥接在 1 秒空闲 DNS 通道关闭瞬间的丢包竞态。
  2. 为 `DnsServer` 新增可选 `via` 字段（支持 `udp://`、`tcp://`、`tls://`、`https://` 经代理隧道转发，服务端禁用 `via`），并在 Android DNS 配置面板对 DoH/DoT 提供“通过代理连接”开关（非直连模式默认开启），同时在 `Peer::dns` 与服务端 `Request::Dns` 写完后干净半关闭流避免 HTTP/2 `RST_STREAM` 竞态。新增 Rust 单元测试 `via_proxy_tunnels_udp_and_doh` 覆盖 TCP 隧道 UDP 与 TLS 1.3 DoH，新增 Android 单元测试验证 `dnsForm(..., viaProxy = true)`。
  3. VPN 路径将 `smoltcp` runner、TUN 读、TUN 写（快路径直写）、UDP 写与流分发拆分为独立并发任务并增大 TCP 收发缓冲至 2 MiB；HTTP/2 帧上限提升至 256 KiB、连接窗口至 32 MiB、单次读批量消费多帧并按需扩展最多 4 条独立已认证 HTTP/2 连接池（消除单 TCP 跨境 BDP 与队头阻塞），`Cargo.toml` 启用 `lto = "thin"`。
- 验证结果：`cargo fmt && bash scripts/verify.sh`（全部 Rust 单元测试 + 全部 Python 端到端与 Web/加密 DNS/Schema 测试）、独立命名空间真实 TUN 测试 `python3 tests/vpn.py`（默认、`LYRIS_VPN_TRANSPORT=h2`、`LYRIS_VPN_TRANSPORT=h3`）、以及 Android `./gradlew :app:testDebugUnitTest --rerun-tasks` 全部通过。当前环境内核缺少 `iptable_mangle` 模块，未运行 `scripts/test-tproxy.sh`，真机 Android 17 Root 连通性与公网吞吐仍待实机复测。

# 0.3.17 验证记录

0.3.15 和 0.3.16 的 Android 构建失败，未发布。0.3.17 更新路由页面测试，以下性能数据使用相同网络核心。

Linux x86_64 隔离真实 TUN，HTTPS v2 客户端和服务端同时切换版本。使用 localhost 地址解析、vpn.test 的本地测试证书与完整校验。0.3.14 → 0.3.15，交替三轮，每轮五个样本，取轮中位数的中位数，单位 Mbit/s。表中 TCP、UDP 为隧道内回显流量。

| 隧道 | TCP 16 MiB | IPv4 UDP 1100 B | IPv6 UDP 1100 B |
|---|---|---|---|
| HTTP/2 | 809.86 → 836.22 | 109.12 → 85.15 | 91.56 → 103.18 |
| HTTP/3 | 514.25 → 681.98 | 85.09 → 72.78 | 62.97 → 91.37 |

另用本地 TCP 中继在 HTTP/2 两个方向各延迟 20 ms，8 MiB TCP 回显 435.45 → 475.76。此模型不模拟公网拥塞和握手 RTT。IPv4 UDP 指标下降，回环波动明显，未验证手机千兆或真实服务器性能。

LYRIS_ROOT_WEB=1 与 LYRIS_VPN_DOMAIN=1 测试使用隔离命名空间中的 UID 0 通过 guard.sock 接入核心。HTTP/2、HTTP/3、自动模式均验证本地应答不访问上游、首个连接在出口解析原始域名、TCP 和 UDP 正确回包。另测 IPv4 TPROXY 通过，IPv6 无 mangle 表，仅验证套接字、策略路由和原目标。不能替代 Android 实机接管测试。

Rust 75 项测试、Clippy、Web 端到端、常规端到端、模拟设备检查通过。

# 0.3.14 验证记录

- v0.3.13 在配置的 UDP DNS 上游静默、同端口 TCP 可用时无答案。新版通过相同测试及 TCP 事务 ID 错误后接收迟到 UDP 的测试。隔离 TUN 上 LYRIS_VPN_SILENT_DNS=1 连续三次验证配置的同一服务端收到了内容一致的 TCP 查询，应用收到正确答案。
- LYRIS_VPN_H3_FALLBACK=1 使用本地双栈节点、静默 IPv6 套接字和已认证 IPv4 服务。旧版强制 HTTP/3 探测超时。新版三次建连 267、267、279 ms，HTTPS 自动模式 263 ms。均通过双栈 TUN 转发。未测公网 Cloudflare。
- Linux x86_64 零附加 RTT，HTTPS 自动模式单轮 TUN TCP 回显 869.78 Mbit/s，IPv4、IPv6 UDP 回显 132.73、117.60 Mbit/s。未证明手机公网吞吐提升。
- Rust 75 项测试、Clippy、端到端、Web、15 项加密 DNS 用例、模拟设备检查及隔离 IPv4 TPROXY 测试通过。IPv6 缺少 mangle 表，仅验证套接字、原始目标和策略路由。未在 Android 实机复现 Root 故障。

# 0.3.13 验证记录

- 隔离 TUN 上启用 LYRIS_VPN_HANDOFF=1 和 LYRIS_VPN_TRANSPORT=tcp，保持应用 UDP 地址和目标不变。向核心发送切网通知后，0.3.12 仍使用旧的出口会话。0.3.13 发布构建连续三次验证切网前复用、切网后首包使用新会话并收到正确回包。模拟网络变更通知，未实际切换手机无线网络。
- Root Unix 套接字转发测试验证直连 UDP 切网后的首包。独立 IPv4 TPROXY 接管、DNS、FakeIP 测试通过。IPv6 缺少 mangle 表，仅覆盖套接字、策略路由和原始目标。QUIC 双向端口变化及 250 ms 丢包迁移测试通过。
- Linux x86_64 零附加 RTT 的真实 TUN 单轮测试，TCP 隧道 TCP 回显 875.50 Mbit/s，IPv4、IPv6 UDP 分别 163.45、103.72 Mbit/s。QUIC 隧道依次为 741.29、70.07、104.96 Mbit/s。回环速度不能推断 Android 公网吞吐。
- Rust 73 项测试、Clippy、端到端、Web、设备模拟检查和多地址 QUIC 回归通过。未验证手机 Root 联网和公网 Cloudflare 时延。

# 0.3.12 验证记录

- v0.3.11 在本地 TCP DNS 监听和隔离 TUN 上均复现首条上游请求挂起后，第二条本地请求等待 1 秒超时。v0.3.12 发布构建通过 tests/dns_pipeline.py 和三轮 LYRIS_VPN_DNS_PIPELINE=1 真实 TUN 测试。校验按事务 ID 回包、分段读取和半关闭后应答。空闲 DNS 占用连接名额的回归测试通过。
- IPv4 TPROXY 经真实接管、Unix 套接字和 DNS 处理，第二条查询先完成，第一条随后返回。内核缺少 IPv6 mangle 表，IPv6 仅验证套接字、路由策略及原始目标。
- Linux x86_64 隔离 TUN，零附加 RTT，单轮 TCP 隧道的 TCP 回显为 566.00 Mbit/s，IPv4 和 IPv6 UDP 分别为 68.17、60.36 Mbit/s。QUIC 隧道依次为 342.38、43.11、49.70 Mbit/s。没有证据表明持续吞吐提升。
- Rust 72 项测试、Clippy、端到端、Web 隧道、模拟设备检查通过。Cloudflare 采样逻辑以本地模拟 204 应答覆盖 1 至 3 个样本。未验证公网 Cloudflare 或 Android 实机。

# 0.3.11 验证记录

- 真实 TUN，LYRIS_VPN_DNS_PRESSURE=1 和 LYRIS_VPN_IDLE_DNS=1。连接上限为 1 时保持已收到应答的 DNS TCP 会话。0.3.10 业务回显超时，0.3.11 发布构建连续三次通过业务回显和并发期间的 TCP、UDP DNS 验证。
- tests/quic_addresses.py 使用双栈 localhost、静默 IPv6 UDP 和经认证的 IPv4 QUIC 服务。0.3.10 发布构建建连 2016 ms，0.3.11 三次分别 277、261、267 ms。仅针对首地址无响应的场景，不是公网 Cloudflare 延迟。
- Linux 独立命名空间 TUN，零附加 RTT，单轮 TCP 隧道的 TCP 回显为 623.26 Mbit/s，IPv4 和 IPv6 UDP 为 45.24、29.21 Mbit/s。QUIC 隧道依次为 355.2、21.18、47.79 Mbit/s。未证实持续吞吐提升。
- Rust 测试通过 72 项，Clippy、端到端、Web 隧道和设备模拟检查通过。IPv4 TPROXY 另测通过，IPv6 缺少 mangle 表，仅覆盖策略路由、套接字与原始目标。未验证 Android 实机及公网 Cloudflare。

# 0.3.10 验证记录

隔离命名空间真实 TUN，LYRIS_VPN_DNS_PRESSURE=1 将普通连接数限制为 1。v0.3.9 保持 TCP 回显连接时 UDP DNS 8 秒超时。最终版连续四次通过 UDP 和 TCP DNS 查询及原连接回显。压力用例先建立业务流，避免前序 TCP DNS 尚未关闭时占用唯一普通名额。备用容量仅供 DNS 使用。

Linux x86_64 发布构建，零附加 RTT。0.3.9 → 0.3.10，交替四轮，轮中位数的中位数，单位 Mbit/s。

| 隧道 | TCP 16 MiB | IPv4 UDP 1100 B | IPv6 UDP 1100 B |
|---|---|---|---|
| TCP | 1238.28 → 814.06 | 134.10 → 116.53 | 186.05 → 123.12 |
| QUIC | 764.91 → 797.79 | 133.63 → 72.16 | 98.35 → 101.30 |

已撤回八轮实验中收益不稳定的 UDP 队列改动。最终版未改变批量数据传输逻辑，但部分回环吞吐低于旧版，未证实提速。手机公网速度、默认网络切换和 Root 兼容性仍需实机验证。

Rust 测试 71 项通过，Clippy、端到端、Web 隧道及模拟设备检查通过。单独运行 IPv4 TPROXY 接管测试通过，IPv6 缺少 mangle 表，仅验证策略路由、套接字和原始目标。

# 0.3.9 验证记录

Linux x86_64 发布构建，隔离网络命名空间真实 TUN，零附加 RTT。0.3.8 → 0.3.9，交替三轮，取轮中位数的中位数，单位 Mbit/s。

| 隧道 | TCP 16 MiB | IPv4 UDP 1100 B | IPv6 UDP 1100 B |
|---|---|---|---|
| TCP | 780.91 → 821.59 | 64.78 → 73.69 | 66.53 → 65.11 |
| QUIC | 534.91 → 548.55 | 53.94 → 53.71 | 51.27 → 50.96 |

QUIC 发送复用缓冲区减少分配，未观察到稳定的 UDP 吞吐提升。回环波动大，不能推断 Android 公网速度。

Rust 测试通过 70 项。另跑 IPv4 TPROXY 接管测试通过，IPv6 缺少 mangle 表，仅覆盖策略路由、套接字与原始目标。Clippy、端到端、Web 隧道及设备检查脚本模拟测试通过。新增覆盖 A 空应答后补查 AAAA、Root DNS 错误计数与首个采样截止时间后的有效追加响应。未验证手机实网或公网 Cloudflare 时延。

# 0.3.8 验证记录

Linux x86_64 发布构建，独立网络命名空间真实 TUN，零附加 RTT。新旧版交替三轮，每轮五个样本，表中为轮中位数的中位数，单位 Mbit/s，左侧 0.3.7，右侧 0.3.8。回环波动大，不能推断手机公网速度。初版 UDP 批处理未显示稳定收益，已撤回。

| 隧道 | TCP 16 MiB | IPv4 UDP 1100 B | IPv6 UDP 1100 B |
|---|---:|---:|---:|
| TCP | 648.67 → 854.69 | 63.42 → 61.66 | 66.28 → 64.80 |
| QUIC | 553.38 → 508.01 | 48.95 → 38.66 | 46.43 → 49.96 |
| HTTP/2 | 715.32 → 719.04 | 66.51 → 72.33 | 79.05 → 61.16 |
| HTTP/3 | 496.77 → 540.11 | 49.48 → 45.40 | 44.26 → 43.28 |

沿用下方 0.3.7 的环境变量，LYRIS_VPN_TRANSPORT 可选 tcp、quic、h2、h3。HTTP 测试使用隔离的临时证书。68 项 Rust 测试通过，另外通过 TPROXY 隔离测试、11 组端到端与 8 组 HTTPS 检查。IPv6 mangle 不可用，未验证 Android 真机或 Cloudflare 公网访问。

# 0.3.7 验证记录

Linux x86_64 本地发布构建，真实 TUN、零附加 RTT，v0.3.6 与 v0.3.7 交替测三轮，每轮五个样本，取轮中位数的中位数（Mbit/s）。

| 回显 | 隧道 | 0.3.6 | 0.3.7 |
|---|---|---:|---:|
| TCP 16 MiB | TCP | 661.98 | 695.63 |
| TCP 16 MiB | QUIC | 537.65 | 528.67 |
| IPv4 UDP 1100 B | TCP | 63.25 | 70.43 |
| IPv6 UDP 1100 B | TCP | 53.92 | 62.66 |
| IPv4 UDP 1100 B | QUIC | 55.40 | 56.22 |
| IPv6 UDP 1100 B | QUIC | 45.83 | 46.30 |

运行 tests/vpn.py 时设置 LYRIS_VPN_BENCH=1、LYRIS_VPN_BENCH_MIB=16、LYRIS_VPN_UDP_BENCH=1、LYRIS_VPN_TRANSPORT=tcp 或 quic，LYRIS_BIN 指向发布构建。波动明显，不能推断手机公网速度。TPROXY 命名空间测试通过，IPv6 mangle 不可用。未验证 Android 真机或公网 Cloudflare。

# 0.3.6 验证记录

本地隔离命名空间验证了 TPROXY 两轮共 20 个 UDP DNS 来源端口在 16 个名额下的回收与 TCP 连接复用。IPv6 mangle 不可用。单元测试覆盖节点 UDP DNS 无响应时的 TCP 回退和 Cloudflare 模拟响应。Android 真机网络及公网测速未验证。
Linux x86_64 发布构建，独立网络命名空间、零附加 RTT、每轮 5 次 2 MiB 回显。每版每传输先跑 3 轮，再交替跑 5 轮。8 个轮中位数的中位数（Mbit/s）从 0.3.5 到 0.3.6 分别为 TCP 295.72 → 390.78、QUIC 199.64 → 224.22。波动大，首批三轮 QUIC 中位数从 246.59 降到 236.38。测量的是经两种传输的 TCP 回显，非原始 UDP 或手机公网速度。


# 0.3.5 验证记录

Linux 本地通过 Rust 测试、Clippy、端到端测试、独立命名空间 TUN 和 TPROXY 测试。IPv6 mangle 不可用，IPv6 透明接管仅检查策略、套接字和原目的地址。Cloudflare 公网请求受环境限制，仅验证本地 HTTP 状态处理。未做 Android 真机测速。

# 0.3.4 验证记录 · Verification record

- `scripts/verify.sh` 全量通过：`cargo fmt --check`、`cargo clippy --all-targets --locked -- -D warnings`、59 项常规 Rust 测试（3 项 opt-in 测试维持忽略）以及全部 Python 集成套件（`e2e`、`web`、`client_chain`、`dns`、`schema`、`quick_install` 与 `scripts/linux/test-install.sh`）均通过。
- 新增及更新覆盖：Android OEM 宽掩码（`0xffe00000`/`0xfff00000`/`0x3fffffff`/`0xffffffff`）与 `--comment` 规则不误报 `guard_mark` 且优先命中位 29（`0x20000000`）；`bpf2socks` 原生 `flowMetadataToken`（PROXY v2 + TLV `0xe0`）非法令牌拒绝及真实回环 TCP/UDP 转发（`flow_metadata_tcp_and_udp_bridge`）；`pump()` 按需刷新在嵌套 TLS、双跳 1 MiB 回显及 256 次高频 churn 中无阻塞无句柄泄漏；`lyris.sh` 生成的 GitHub 镜像站静态伪装页（9,799 字节，低于 32 KiB 限制）通过 `lyris check` 与 `tests/quick_install.py`。
- Android `:app:testDebugUnitTest` 33/33 通过，验证设置页点击 Root 不再弹出确认框。本机 VM 内核无 `iptable_mangle` 且无真实手机连接，Android 真机 KernelSU / TPROXY / `bpf2socks` 与千兆无线带宽实测仍待设备验收。
- Full `scripts/verify.sh` (59 regular Rust tests + fmt + strict clippy + all Python integration suites) and 33/33 Android unit/UI tests passed. On-device Android Root (TPROXY, `bpf2socks`) and gigabit VPN throughput verification remain pending physical handset testing.

# 0.3.2 后续验证记录 · Post-0.3.2 checks

- `scripts/verify.sh` 全量通过：`cargo fmt --check`、`cargo clippy --all-targets --locked -- -D warnings` 与 59 项常规 Rust 测试通过（3 项 opt-in 测试维持忽略）。新增测试覆盖：Android `iptables -t mangle -S` 全字掩码不误耗路由标记池（`android_mangle_full_masks_do_not_exhaust_pool`）、`NETLINK_SOCK_DIAG` 真实回环 TCP/UDP 属主查询（`loopback_owner_lookup`）、`bpf2socks` 流水线 SOCKS5 TCP + UDP 桥接端到端转发（`pipelined_socks5_tcp_and_udp_bridge`）以及 `bpf2socks` IPv6 局部策略路由钩子校验。
- `tests/web.py` 新增实流探测断言并通过：裸 IP（无 SNI）与错域名 SNI（`wrong.invalid`）在 TLS 1.3 握手阶段即被 `StrictSni` 拒绝且不返回网站证书；HTTP/1.1 错 `Host` 返回 404；`/robots.txt` 返回 200；`/favicon.ico` 返回 204；HTTP/2、HTTP/3 与自动模式均完成真实并发 TCP 与 UDP 转发。
- `tests/quick_install.py` 通过：覆盖经典短链接、离线安装包、HTTPS V2 省略首页自动生成静态 HTML、证书域名/私钥不匹配拒绝、注册开关、续签重载与保留凭据重装。
- Android `:app:testDebugUnitTest` 33/33 通过，新增[节点添加菜单渲染图](docs/screens/main/nodes-menu.png)（通过 `WindowInspector` 合成弹窗与页面图层校验）。本机内核未加载 `iptable_mangle` 模块，未能在当前 VM 复跑 `scripts/test-tproxy.sh`；真实 Android 设备的 KernelSU、TPROXY、bpf2socks 与移动运营商网络仍需真机验收。
- Full `scripts/verify.sh` (59 regular Rust tests + fmt + strict clippy + Python e2e/web/chain/dns/schema/quick_install) and 33/33 Android JVM/Robolectric tests passed. On-device Android Root (KernelSU, TPROXY, bpf2socks) and carrier-network tests remain pending physical handset validation.

# 0.3.2 验证记录 · Verification record

- `cargo test --locked` 常规套件 56 项通过，3 项隔离或专项测试默认跳过。另用 `scripts/test-tproxy.sh` 在独立网络命名空间通过透明接管测试。Rustfmt、Clippy 严格检查通过。Cargo audit 本次锁文件无已知漏洞报告，不覆盖 Android 平台与独立 C 程序。
- `tests/web.py` 使用临时证书和本机服务。curl 独立验证 HTTP/2、HTTP/3 首页 200 及三种未授权 POST 的 404。验证不受信任的证书、一次性导入、注册关闭与重载、设备撤销，三种传输选择均通过并发 TCP 数据校验和 UDP 报文回显。`tests/quick_install.py` 测试真实安装包、伪终端、域名错配、密钥错配、续期、卸载和重装，未改宿主服务。
- `tests/daemon.py` 在无外网的隔离容器中验证守护进程、原地更新、崩溃清理、休眠隧道和活跃隧道冲突。`tests/vpn.py` 分别用 TCP 和 QUIC 验证 TUN、双栈 DNS、首次 TLS、重置和清理。独立 Python QUIC 客户端完成双向认证、并行流、UDP 及纠删恢复。
- `tests/quic_path.py --rtt 280 --loss 3 --kib 768` 使用可复现的延迟和随机丢包中继，记录建连、首字节、首字节后吞吐及实际丢包数。在 v0.3.1 本地对照中，默认配置一次为 0.34 Mbps，同版手动 BBR 加大窗口一次为 3.14 Mbps。该实验同时改变拥塞控制和窗口，短传输包含慢启动，不能单独归因，也不能预测真实线路。
- No handset, mobile carrier, public CA deployment or DPI resistance assessment. Tethering and bpf2socks remain experimental. Local tests cover isolated Linux interception, enrollment, real H2/H3 streams, DNS, TUN, key mismatches, revocation and recovery. Host UI rendering cannot validate a specific device.

[60 组 FEC 与拥塞控制实验](benchmarks/0.3.2/results.md) · [QUIC 交替测试原始记录](benchmarks/0.3.2/quic-pairs.txt)

独立回环实验覆盖 A–F 六种链路，含直连基线和三种拥塞控制与三种 FEC 模式的组合。已校验 60 行结果，另跑过纠删矩阵和编解码 CPU 测试。测试期间有并行构建，存在调度干扰。双跳回归测试还复现了 1 MiB 回显阻塞，修复转发时未排空嵌套 TLS 的问题。

## Android 0.3.2

33 项 JVM / Robolectric 测试通过，含 5 项界面测试。Release 构建、Lint、正式签名指纹、ARM64 ELF 与 16 KiB 对齐校验通过。Android 打包工具会把 gzip 资产还原为 tar。解出 APK 中的 `assets/bpf2socks-source.tar`，与构建输入解压后的内容逐字节匹配。真实 KernelSU 和 Android 网络共享还未验收。Both directions of the v0.3.1 / v0.3.2 compatibility check passed for TCP and UDP over both v1 transports.

## QUIC 本地对照

Linux AMD64 两端同时升级，原生 QUIC 自动预设，回环中继模拟 RTT 280 ms，前 24 个包后按固定随机种子丢包，传输 768 KiB 随机内容并校验。按版本交替测试，每格为三次中位数。建连计时包括本地 SOCKS 请求，吞吐从首字节起计。

| 丢包 | 0.3.1 建连 ms | 0.3.2 建连 ms | 0.3.1 首字节 ms | 0.3.2 首字节 ms | 0.3.1 Mbps | 0.3.2 Mbps |
|---|---:|---:|---:|---:|---:|---:|
| 0% | 930 | 645 | 1218 | 938 | 3.38 | 5.03 |
| 1% | 934 | 645 | 1227 | 942 | 2.63 | 4.48 |
| 3% | 932 | 603 | 1236 | 900 | 0.33 | 5.05 |

这是短传输模拟实验，受并发构建负载、调度、包数与丢包位置影响。新版同时调整了请求流水线、窗口、套接字缓冲区和拥塞控制。不能推断手机测速结果或判定运营商限速。复现脚本见 [tests/quic_path.py](https://github.com/lyrnoxfan/Lyris/blob/v0.3.2/tests/quic_path.py)。

# 0.3.1 验证记录 · Verification record

- 安装脚本在伪终端的本地 IPv4 样例中输出 113 字节的短链接。旧完整配置约 1950 字节。脚本支持刷新、更新和保留原凭据。验证错误签发者指纹、错误主机、重复兑换和撤销后认证失败。
- 在 Debian 13 独立 PID 和网络命名空间运行 `python3 tests/daemon.py`。非法子进程配置由启动器立即报告。相同应用 UID 可在进程、规则日志不变的情况下更换预设，非法控制路径与连接上限修改被拒。首次 HTTPS、UDP、DNS、停止、崩溃恢复及 VPN 冲突验证通过。当前测试内核缺少 IPv6 mangle，IPv6 只验证策略路由、透明套接字和原始目标。
- 用 `LYRIS_VPN_TRANSPORT=tcp LYRIS_VPN_BENCH=1 python3 tests/vpn.py` 在隔离网络中创建真实 TUN。设为 `quic` 可切换到 UDP。对基于 1500 MTU 的旧版额外设置 `LYRIS_TEST_MTU=1500`。TCP 可附加 `LYRIS_TEST_RTT=250`，在每个方向将 TLS 字节流延迟 125 ms。TCP SYN、内核 ACK 与拥塞控制仍在本地。这是应用层延迟实验，不能复现运营商 QoS。每组为五次新连接的首字节和 2 MiB 回显有效速率中位数。
- Verified compact enrollment and revocation, a detached Root supervisor in a network-isolated container and Linux TUN forwarding. The optional TCP relay delays application bytes only. There is no physical RMX8899, Android KernelSU or carrier performance result in these tests.

# 0.3.0 验证记录 · Verification record

- 在隔离目录中用伪终端读取实际的 `lyris://v1/` 节点，核对设备配置、服务端与签发私钥隔离、重复安装、重定向隐藏链接，并用节点执行回环认证。撤销后旧节点认证失败，新邀请仅可兑换一次。常规 Rust 测试 54 项通过，另 3 项为独立任务。
- Debian 12 隔离容器中以非特权服务账号运行实际服务端，模拟 systemctl 与下载和查址响应。自动检测、安装、权限、热重载、撤销、注入重启失败后的回滚、更新、卸载和保留授权的重装通过。单文件安装脚本的独立暂存测试还覆盖损坏数据拒绝。
- The installer tests exercise a real terminal link and loopback auth, credential retention and revocation. A disposable container used local download fixtures and a service manager shim. These tests do not establish public GitHub access, a real systemd boot or Android device compatibility.

### [v0.3.0 正式版](https://github.com/lyrnoxfan/Lyris/releases/tag/v0.3.0)

- [主分支构建](https://github.com/lyrnoxfan/Lyris/actions/runs/52739629115)通过。Linux AMD64 和 ARM64 由对应架构的运行器构建并测试。本地 Android 宿主测试 28 项通过，14 张渲染图与文档一致。Lint 没有错误，4 条警告涉及属性兼容、ChromeOS ABI、备份规则与单色启动图标。正式 APK 通过 v3 签名、内核比对与 16 KiB 对齐检查，签名证书与 v0.2.0 一致。
- 复测 Debian 12 和 13 隔离容器中的安装、探测、撤销、更新回滚和重装。下载正式版全部 11 个附件，核对 SHA256SUMS 和清单中的 10 项摘要。在独立暂存目录中以回环地址验证已登录 GitHub CLI 的单行安装与节点输出。私有仓库的匿名下载返回 404。
- Release build `d3d6b40` passed the main workflow and 28 Android host tests. The signed APK matches the previous release certificate. All 11 release files were downloaded and checked. Both Debian 12 and 13 containers used a service manager shim. Android 17 on-device verification is still outstanding.

## 0.2.0 及后续开发验证 · Earlier checks

[使用说明 / Usage](docs/0.2.md) · [网络数据 / Network data](benchmarks/v020/README.md) · [上版记录 / Previous version](TEST_REPORT_0.1.md)

## 当前 main · Android workflow checks

- 基于 db7925c，执行 Gradle 9.4.1 离线构建和 Robolectric API 37 原生渲染。首轮 23/23。检查首轮图像后恢复窄屏底栏文字，断开时隐藏实时连接入口。第二轮 26/26 通过，包含 15 项配置、7 项会话策略、4 项界面测试。保留 0.2.0 原图，新增[当前 14 张渲染图](docs/screens/main/)，其中有[大陆直连例外](docs/screens/main/routing-zh.png)和[窄屏节点](docs/screens/main/nodes-narrow.png)。
- 验证四个主入口、加号导入、选择顺序建链、返回与取消、从直连切换的确认、保留分组、凭据替换时测速失效、规则模式保留、编辑顺序、复杂规则保护、删除确认、DNS 自动模式和 VPN 下隐藏本地端口。测试注入运行阶段以检查入口显隐，未伪造流量或启动 Android 接管。会话重启判断通过配置对照验证，尚未实测运行中 Root 会话的连续性。
- `scripts/verify.sh` 通过，常规 Rust 测试 54 项通过，3 项独立任务维持忽略。新增 6 次离线 CLI 判定，分别检查四个模式下的端口拦截、全局绕过与大陆规则回退。回环 TCP、UDP、DNS、客户端多跳、切网恢复和安装卸载通过。构建 `:app:assembleDebug` 并执行 `client/android/scripts/verify-apk.sh`，测试签名、内核比对、离线资源、64 位 ARM 与 16 KiB 对齐均通过。
- The second host run passed 26 of 26 Android tests. Two rounds covered 340 and 411 dp layouts, direct-mode confirmation, ordered chain drafts, editing an exception in place and preserving local groups. The lifecycle signal in one test is injected. Screenshots use no generated traffic. The local verification suite passed 54 Rust tests, six additional offline route decisions and the loopback and deployment checks. APK checks used a debug signature. No attached Android device was available for KernelSU, VPN or live-session continuity testing.

### 兼容性复测 · Compatibility follow-up

- 首次显式执行 `:app:lintDebug` 发现 1 项错误和 10 条警告。Android 10 未公开 `NetworkRequest.Builder.clearCapabilities()`。API 29 改用逐项移除 NOT_VPN、TRUSTED、NOT_RESTRICTED 的方式构建 VPN 冲突监听请求，API 30 及以上保持原有路径。构建脚本已纳入 Lint。
- 复跑 `:app:testDebugUnitTest :app:assembleDebug :app:lintDebug` 和 `scripts/verify-apk.sh`，28/28 项 Android 测试通过，含 API 29、37 两项监听请求检查。14 张宿主截图与第二轮逐字节一致。Lint 0 错误，剩余 4 条警告涉及预测性返回的最低版本、ChromeOS x86_64、备份规则和单色图标。
- All 28 Android host tests passed after fixing the API 29 VPN request. Lint now runs in the Android build with zero errors and four warnings covering the predictive back attribute, the ARM64-only target, backup declarations and monochrome launcher icon. No physical VPN was started.

### Linux 一键安装 · Offline Linux kit

- `scripts/linux/test-install.sh target/release/lyris` 在临时目录内验证打包、SHA-256、错误地址和端口、权限、重复安装、程序篡改拒绝、更新与卸载重装。使用新签发的临时凭据在回环启动真实服务，兑换邀请并完成认证，验证重复兑换失败、HUP 撤销后旧设备被拒绝且新设备可用。
- The offline installer was tested with a temporary filesystem root and real loopback enrollment. The staged test skips live systemd commands. Unit verification does not establish boot behavior, public reachability or automatic rollback on a target VPS.

## 结论 · Decision

本版可在授权环境内测试。RMX8899、Android 17、KernelSU 设备兼容性、长期耗电和极端弱网交付尚未达到 1.0 验收要求。没有使用客户凭据或修改宿主机网络。真实 Linux 转发测试与 Android 设备验证分开记录。

This is a pre-1.0 build for evaluation. Target-device compatibility, sustained power use and extreme loss remain open. Linux packet processing and Android hardware acceptance are separate. Network changes were limited to private namespaces and disposable containers.

## 已验证 · Verified

| 项目 / Area | 方法与结果 / Checks |
|---|---|
| Rust | `scripts/verify.sh` 通过。54 项常规测试、fmt、全目标 Clippy 拒绝警告。独立运行命名空间、编解码计时及传输矩阵。54 regular tests passed, with separate opt-in experiments. |
| 链路 / Chains | 4 个独立 CA，2–4 跳、TCP 256 KiB、UDP、出口 DNS、重排、重载和认证失败阻断。0.2 客户端对 0.1.0 服务端也通过。No single-node or direct fallback on failure. |
| 协议 / Protocol | 独立 Python TLS 与 aioquic 客户端校验 mTLS、3 流、UDP、奇偶校验与重复包。Linux AMD64 与 QEMU ARM64 产物均通过。Independent TLS and QUIC implementations passed on both Linux builds. |
| 负面测试 / Rejection | 未知及别名节点、自环、错误证书、错误主机名、邀请重放、错误帧、私有目标、无效重载、错误 TUN FD。The expected missing-descriptor test exits with an error before a valid TUN session. |
| DNS 与配置 / DNS and config | 15 项加密 DNS 用例、11 份有效和 35 份无效配置、15 种源分片数量边界。冷启动 FakeIP TLS、切网缓存、CNAME 隔离、规则摘要损坏回退、离线大陆数据重建一致。Encrypted resolver, schema, alias isolation, table integrity and rebuild checks passed. |
| 恢复 / Recovery | 250 ms 断流、双向 UDP 端口重绑定、旧流和新流传输、QUIC 不可达后的超时合并与切网重试。256 次连接压力后无活动流残留。Rebinding, timeout cooldown, migration and connection churn passed. |
| TUN | `tests/vpn.py` 在新网络命名空间创建真实 TUN。SCM_RIGHTS、独立端口关闭、IPv4/IPv6 DNS 与 FakeIP、首次验证 TLS、128 KiB TCP 和 UDP 回显、网络重置与清理通过。This does not exercise Android system VPN consent. |
| Root | `tests/daemon.py` 独立容器内验证了启动进程退出、降权、异 UID 拒绝、普通应用 TCP/UDP、首次 HTTPS、非 DNS UDP、自身防环、进程崩溃、网卡冲突及恢复。The detached supervisor, traffic capture, UID isolation and rollback passed on Linux. |
| TPROXY | `scripts/test-tproxy.sh` 通过 IPv4 端到端接管。IPv6 验证透明套接字、原始目标及策略路由，环境缺少 IPv6 legacy mangle 表，完整接管未验证。Full IPv6 interception remains unverified. |
| 部署 / Deployment | Debian 12、Debian 13、Ubuntu 22.04 本地只读容器、凭据签发、探测、重载、暂存安装、重复安装、卸载后保留配置。Disposable container and staged deployment checks passed. |

## 构建与资源 · Builds and resources

- 源码基线 [de81ad3](https://github.com/lyrnoxfan/Lyris/commit/de81ad3fbcaaa4a850788d2ace6d6f87603cab60)。Linux 文件来自对应 [Actions](https://github.com/lyrnoxfan/Lyris/actions/runs/52692642940) 的两个成功平台作业。下载存档都与 GitHub 的摘要一致。该次 Android UI 作业在旧测试定位器处失败，未将整次运行记为成功。
- Linux AMD64 `2ecded44e2dfef766bca93fc91ff3dc41370955b4acb63a459d0bc2777a588ba`。ARM64 `31a4c8a42960dd5b79820e74c809bf18a7e5d3502a30e9156c79ff507331d407`。Each archive was checked against the GitHub artifact digest before local tests. The first Android job failed on duplicate Routing selectors and was corrected in [919eb37](https://github.com/lyrnoxfan/Lyris/commit/919eb37).
- [单核测试](benchmarks/v020/constrained.json) 使用 AMD64 发布内核。单 CPU 亲和性、512 MiB 虚拟地址上限、256 个文件描述符。8 流 QUIC 双向回显，共 11440 次，每方向 187432960 字节，30.96 秒，合计 96.87 Mbit/s，服务端 CPU 20.61%，峰值 RSS 10368 KiB，最多采样到 19 个文件描述符，结束后活动数为 0。This is a short loopback test with process limits. Sustained VPS testing remains open.
- 测试机为共享 Linux x86-64，配额相当于 4 核，Rust 1.101.0、OpenSSL 3、JDK 21、SDK 37、NDK 29。两轮各 60 组，补测 20 组，结果见[网络记录](benchmarks/v020/README.md)。测试包含拥塞期间主动丢弃的数据报。该轮极端弱网下默认 CUBIC 自适应 FEC 只交付 38/1000 条。High loss remains a release risk. The 140 transport measurements include application drops.
- RustSec 离线复查 261 个依赖，0 项已知漏洞，0 项警告。GitHub 的 Rust 检查作业也已通过。No independent security audit. See [security review](SECURITY.md).

## Android 界面复查 · Android UI review

- [新版界面](https://github.com/lyrnoxfan/Lyris/commit/b8399c2)整合了原生线条图标、节点分组、链路路径和独立的测速与开关区域。宿主机初次重绘时，旧资源编号与并行构建的新资源包不匹配。重新生成一致的资源后，K2 测试和 Gradle 测试各通过 18 项。两轮界面不同，未将结果当成同一次构建。
- 340 × 740 dp 下，长地址换行使悬浮操作栏覆盖部分行按钮。[修复](https://github.com/lyrnoxfan/Lyris/commit/2a3815b)缩小滚动区域，并在列表顶部和底部检查两者边界，同时检查最后一个节点的删除入口。长按多选、取消、分组切换和地址过滤均不改变当前链路。另测了 411 × 890 dp，保留了中英文、亮色和 AMOLED 界面截图。
- 进一步美化全部五页、链路与弹窗视觉层级（卡片描边、柔和图标徽章、渐变面积流量图、分段接管切换与 AMOLED 表面对比），并完善路由规则排序、选节点保留测速、表单实时校验与保存完成后关闭弹窗。本地 Gradle 宿主测试通过 20/20 项（配置与校验 11 项、会话 7 项、界面 2 项，0 失败，0 跳过），已同步更新 13 张宿主渲染截图。
- [窄屏](docs/screens/0.2/nodes-narrow.png) · [AMOLED 节点](docs/screens/0.2/nodes-amoled.png) · [选择中继](docs/screens/0.2/chain-picker.png) · [全部 13 张](docs/screens/0.2/)
- The first redraw mixed a stale resource ID table with a rebuilt resource archive. Rebuilding both resolved the failure. A long address exposed overlapping controls on the 340 dp layout. A follow-up pass unified card surfaces, hairline borders, tinted icon badges, area-filled throughput graphs, segmented mode switching, rule reordering, probe retention across node selection and inline form validation. All 20 Gradle tests passed with no skips, and all 13 host renders were refreshed. These are host renders, without phone or emulator validation.

## Android 与设备边界 · Android and device boundaries

- 已编译 Android API 29 起的 ARM64 PIE。Robolectric API 37、原生图形、411 × 890 dp、xhdpi。首轮 17/18 通过，概览页与底栏的 Routing 同名导致定位不唯一。改为按文字及 Tab 角色定位。独立 Kotlin K2 编译后，JUnit 4.13.2 与 Robolectric 重测 18/18 通过，覆盖首次启动、页面导航、活动重建、链路选择与重排、DNS 配置入口和旧配置阻断。Release lint 初次发现规则文件准备顺序未声明，已给 lint 任务添加显式依赖。
- [空列表](docs/screens/0.2/home.png) · [中文节点](docs/screens/0.2/nodes.png) · [链路编辑](docs/screens/0.2/chain-editor.png) · [链路管理](docs/screens/0.2/chains.png) · [概览](docs/screens/0.2/overview.png) · [路由](docs/screens/0.2/routing.png) · [连接](docs/screens/0.2/activity.png) · [设置](docs/screens/0.2/settings.png) · [黑色首页](docs/screens/0.2/home-zh-black.png) · [黑色设置](docs/screens/0.2/settings-zh-black.png)。
- 截图仅包含测试专用保留示例域名，无真实私钥、节点或模拟流量。ADB 未发现连接设备，主机无 KVM。没有在目标手机验证 KernelSU、SELinux、Android VPN 授权、休眠、双卡、120 Hz、辅助功能、设备重启及真实耗电。设备检查器的脚本分支使用固定测试输入校验。
- Two rounds of host UI work found and fixed a duplicate text selector. All 18 tests passed in the standalone K2 and Robolectric rerun. The API 37 images above are host renders with ephemeral example profiles. No physical phone or emulator was available. App-level VPN consent, device suspend and Root persistence on the requested phone remain open.
- AMD64 发布文件通过 MTU 1280、1400、1500 三轮隔离端到端测试。The three isolated MTU runs do not simulate path MTU black holes.

## Android 构建复查 · Android build checks

- 改版前，Gradle `:app:testDebugUnitTest` 在选择器修复后也通过 18/18 项，无跳过。独立 K2 和 Gradle 两次渲染的 10 张 PNG 内容逐字节一致。Gradle 和直接 K2 均为宿主测试。The independent host pipelines produced byte-identical PNGs and passed all 18 checks.
- ARM64 通过 NDK 29 交叉编译，目标 API 29，本地 release 内核使用 opt-level=1。SHA-256 为 `123557b415d9142a4e82ebfe8dea17b704295092b8c1107c182753b2cda3a0f2`。调试 APK 已核对 ABI、提取标志、清单、签名、16 KiB 对齐、非 WX 段、内置内核一致性和全部规则资源。The debug package was verified against the standalone binary and the rule sources.
- GitHub 首次打包校验误要求 Android 包含 Git 的 .gitattributes 文件。修正后仅排除这个 Git 元数据文件，逐字节核对全部 12 项资源，同时拒绝重复或意外文件。在 Gradle 实际资源目录上生成完整、缺失许可、索引篡改、额外文件和重复文件五组测试归档，结果均符合预期。All 12 Android assets are compared byte-for-byte. The packaging check rejects missing, modified, extra and duplicate assets.
