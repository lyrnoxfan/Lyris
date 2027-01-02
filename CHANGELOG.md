# 0.4.19

- Host DNS 支持一个域名填写多个 IP（逗号分隔，最多 8 个），面板中合并为一列显示；域名解析说明补充 Host DNS 优先。
- 节点页状态胶囊不再出现已移除的「本地代理」字样。
- 界面细节与测试补充。

# 0.4.18

- 修复 Root 模式被误判“检测到其他 VPN”而停止接管：从 VPN 模式切到 Root 时，系统会短暂保留 Lyris 自己的 VPN 网络；启动前检查与运行中的 VPN 冲突回调现在会忽略会话名为 `Lyris` 的自有 VPN 网络。
- 「全局分流」更名为「全局代理」（仅名称）。
- Host DNS 改为域名到 IP 的静态映射（如 `a.com → 1.1.1.1`）：核心在 FakeIP 与上游解析之前直接应答 A/AAAA，直连拨号也优先使用该表；路由页新增「Host DNS」入口用于增删记录，旧的「Host DNS」解析器选项移除。域名解析选项只剩「自动（谷歌 DNS，经代理）」与「自定义 DNS（IP 或 DoT 域名）」。

# 0.4.17

- 域名解析：默认「自动」改为谷歌 DNS（8.8.8.8，经当前代理查询）；新增「自定义 DNS」（填写 IP 使用普通 DNS，填写域名使用 DoT 并经代理连接）；新增「Host DNS」（系统解析）；删除原来的「系统」与「自定义 JSON」选项，旧的自定义 JSON 配置仍原样保留在自定义输入框里。
- 接管模式下无论选择自动、自定义 DNS 还是旧 JSON，都继续启用 FakeIP 按域名分流；Host DNS 不启用 FakeIP（避免与系统解析递归），按 IP 分流。
- 节点卡片测速后只显示延迟徽标，删除「建连 / HTTPS ×n / 最小–最大」详情行。
- 节点页「＋」菜单始终显示「添加链式代理」，不再受节点数量限制；节点不足两个时在编辑器内提示先导入两个不同节点。

# 0.4.16

- 删除设置页：底部只保留「节点」「路由」两个标签；主题固定跟随系统（靛蓝强调色）、语言固定简体中文；接管方式只保留 VPN 与 Root，并移入路由页；本地代理模式移除，旧配置与旧备份自动归入 VPN。
- 路由页精简：删除连接诊断；域名解析只保留「自动 / 系统 / 自定义 JSON」三种；删除导入面板的「我信任此来源」确认。
- 链式代理编辑器改为别名 + 代理链成员列表（添加成员 / 移除 / 顶部复制与保存）。
- Root 模式稳定性：bpf2socks 会话上限提高到 TCP 4096、UDP 4096、UDP 绑定 8192；桥接 UDP 流上限提高到 4096 并为 DNS 保留 1024 个名额，DNS 查询按（DNS 服务器、UID）复用同一桥接流、空闲 10 秒即回收，避免大量短命 DNS 源端口在一两分钟内填满流表后断网；FakeIP 池容量提升到 32768，租约 TTL 5 秒、宽限 60 秒。
- Root 模式默认开启代理共享：守护进程为 Wi-Fi 热点、USB、蓝牙与以太网共享接口挂载 bpf2socks 的 TC 重定向程序（自动跳过默认上行接口，每 2 秒对账，停止时恢复）。

# 0.4.15

- 分流规则统一：只保留「全局分流」与「规则分流」。自定义规则内置在规则分流中（优先匹配），未命中时按 Loyalsoldier/v2ray-rules-dat 的中国大陆域名与 IP 表直连，其余走代理；删除「自定义分流」和「全局直连」模式，旧配置中的 `rules`/`direct` 加载时自动归入规则分流。
- 修复 VPN 与 Root 接管下的分流：两种模式都启用 FakeIP 临时地址（TTL 5 秒），连接时反查原始域名再交给路由器，因此国内域名可直连、国外域名走代理，不再只按解析后的 IP 判断。自定义 DNS 配置保持不变；本地代理监听仍返回真实地址。
- 更新离线分流数据到 Loyalsoldier/v2ray-rules-dat 202612312203（CN 域名 108656、GEOLOCATION-!CN 27259、IPv4 4102、IPv6 1305）。
- 精简界面：删除「状态」页（含实时连接、事件日志、内核与诊断导出），底部仅保留节点 / 路由 / 设置；删除高级设置中的「其他出站」与「离线规则与许可证」入口；节点页状态胶囊不再跳转状态页。

# 0.4.14

- 修复 Root/HTTPS v2 大量本地建流超时的一个来源：单次 TLS/会话握手原本可能占满整个 9 秒开流预算，等待连接池锁的所有并发流会一起超时。现在会话建立每次尝试最多 4 秒，失败或超时后立即用全新 TCP 连接重试一次；开流阶段在预算内也会重试失败的会话建立。已发送的应用数据不重放。
- H2 连接池按预设扩容：`performance` 最多 64 条、`balanced` 8 条、`power` 仍为 1 条；`performance` 首条会话建立后后台预热 8 条连接，并发开流时继续按需增长。高 RTT 长肥管线上单条 TCP 连接受服务端拥塞窗口限制，多连接可把多流吞吐拉到接近线路带宽。H3 连接池维持 3 条。
- 真机（Android 17、Wi‑Fi 6 2161 Mbps 链路、1000 Mbps 宽带、H2 节点、手机本地代理模式）实测：0.4.13 在 8/16 流下约 474/501 Mbps；0.4.14 在 8/16/32 流下约 640/795/939 Mbps。单流仍受单条 TCP 连接拥塞窗口限制（约 50 Mbps）。同一节点 H3 单流约 202 Mbps、16 流约 674 Mbps。
- 新增 `tests/web_session_retry.py`：首个 TCP 连接接受但不转发时，0.4.14 在约 4.1 秒用新连接成功；全部握手停滞时约 8 秒按本地会话超时计数失败。

# 0.4.13

- 修正 HTTPS v2 的 H2 短暂停顿触发重连。H2 响应头等待上限从 2 秒调整至 5 秒，H3 仍为 2 秒。替换无响应连接时保留其他活跃会话。真正失去响应的 H2 需要更久才能切换。
- 为收到响应头后的出口拨号应答单独留出时间，单节点开流最多 12 秒，已有应用数据不重发。Android 诊断导出区分 HTTPS 会话、响应头和出口应答三个阶段的超时次数。
- H2 大块写入恢复 0.4.11 的发送额度预留，小于 8 KiB 的写入仍按需申请，减少重复获取连接锁。客户端和服务端共用。协议与 0.4.12 兼容。

# 0.4.12

- 修复 HTTPS v2 在旧连接静默丢包时耗尽开流时间的问题。已认证的 H3 收不到开流响应头时，同一请求可回退 H2。H2 清理无响应的连接，保留同期成功响应的其他连接及已打开的数据流。总预算仍为 9 秒。
- H2 发送按本次实际写入量预留共享窗口，防止多个空闲小流长期占用大块额度。客户端和服务端共用此修复。
- 新增 H2 静默断流和相邻流窗口测试。断流恢复仅限建立新流，已中断的业务连接仍需应用重连。建议两端同步更新。

# 0.4.11

- **保守回退 0.4.9 与 0.4.10 的传输层实验，恢复 0.4.8 已验证的传输代码**。用户 0.4.10 真机 H2 诊断记录 26 次 TCP 建流成功、18 次失败（13 次归类为 timeout），45 秒接收约 97 KB；这些计数不足以证明 H2 窗口改动是根因，也不能区分出口目标拨号超时和客户端建流超时。H3 诊断另记录 67 秒接收约 1.05 GB、一次 fallback 和 8 次 DNS SERVFAIL 类失败。`quic`/`auto` 池化改动针对原生 QUIC，与这两份诊断里的 `h2`/`h3` 传输无关，故撤回该实验。此版本是恢复已知基线，不宣称已定位或解决公网故障。
- 保留 0.4.6–0.4.8 的双栈迟到 DNS 拨号、8 秒拨号预算、Root 失败分类统计与 H3 回退计数修复，以及诊断与基准工具。
- Root 诊断新增 TCP/UDP 出口拨号超时、本地建流超时、DNS、策略拦截及其他 I/O 错误细分，并在 Android 状态页和导出报告显示；既有失败总计及 refused/timeout 字段保持兼容。
- 说明：上述计数不证明吞吐瓶颈或断流根因。Root 计数只覆盖流打开阶段，`root_tcp_timeout` 同时可能来自服务端目标拨号拒绝码和客户端建流超时；H2 另有 3 次未被现有子计数归类，UDP 另有 3 次未被拒绝/超时子计数归类。`queue_drops=0` 不能排除目标拨号失败。后续以同一节点/网络/目标的差分诊断及阶段化错误证据为准。

# 0.4.10

- 原生 `quic` 与 `auto`（走 QUIC 时）的 TCP 流改用小型 QUIC 连接池分担：quinn 每条 `Connection` 只有一个 `ConnectionDriver` 持锁处理状态机和加解密，旧版所有 TCP 流共用单条连接导致多流并发锁死在单核。现在 `window_mib >= 16`（如 `performance`/`auto` 预设）最多 4 条连接、`window_mib` 4–15 最多 2 条、`power` 预设（`window_mib <= 2`）仍为 1 条保持原行为。池按断连自动剔除重建，网络切换时清空；UDP 关联、DNS 与多跳主连接路径不变；`auto` 在 QUIC 超时仍按原逻辑回退 TCP。请同步升级出口服务端以获得服务端多连接接收带来的扩展收益（单端升级也兼容）。
- 本地绑核预热基准（`performance` 预设）：`quic` 单流吞吐不变（约 2.2 Gbps），4 流中位数从 2267 Mbps 提升到 **4540 Mbps**（2.0 倍），8 流从 2148 Mbps 提升到 **4294 Mbps**（2.0 倍）。新增 `tests/quic_tcp_pool.py` 黑盒回归（旧版因单连接导致多流同端口而失败，新版通过）。

# 0.4.9

- 提升 HTTPS V2（`h2` / `https` 回退到 H2）高 RTT 吞吐：HTTP/2 流窗口从 16 MiB 提到 64 MiB、连接窗口从 32 MiB 提到 128 MiB（客户端与服务端同步）。h2 按半窗口阈值释放流量控制信用，旧 16 MiB 流窗口实际可用窗口只有约 8–10 MiB，把单流速度锁在 `窗口/RTT`（高 RTT 下只有几百 Mbps）。新窗口只改变流控上限，不预分配内存。
- 本地同机绑核预热基准（原生 TCP 延迟中继模拟 RTT，H2 `performance` 预设）：单流下载 RTT 40/80/120 ms 从 1729/987/678 Mbps 提升到 4410/3527/2462 Mbps（2.5–3.6 倍）；单流上传从 1686/1007/671 Mbps 提升到 3753/3266/2319 Mbps（2.2–3.5 倍）；4 流下载在 RTT 80 ms 从 3.70 Gbps 提升到 6.46 Gbps。真机公网速率请按实际链路复测。

# 0.4.8

- 修正拨号超时预算倒挂：`connect_tcp` 此前没有内部超时，目标丢 SYN 包时要等内核重传；客户端 HTTPS 流预算为 9 秒，而服务端出口拨号外层超时为 10 秒，导致出口在第 9～10 秒的结果被客户端提前取消并当成流损坏处理。现在 `connect_tcp` 和出口 TCP/UDP 目标拨号统一在 **8 秒**结束，超时也映射为 `io TimedOut` 并由出口回单流 `code 6`，客户端记 `root_tcp_timeout` 且不淘汰共享会话。请在真机测试 0.4.8 时同步升级出口服务端。

# 0.4.7

- 出口拨号失败按原因回不同单流拒绝码：DNS 解析失败（4）、地址策略拒绝（5）、连接超时（6）、目标端口拒绝（7），配额和跳数仍是 2。所有非 0 码仍是逐流拒绝，不拆共享会话；兼容旧客户端，旧服务端回 3 时客户端按原口径统计。
- Root 诊断新增 `root_tcp_dns`、`root_tcp_blocked`、`root_udp_refused`、`root_udp_timeout`，并计入客户端直连的目标拒绝、路由拦截和解析失败，Android 导出诊断同步带上这些字段。直连或服务端把目标拒绝和 DNS/策略失败混在一个「refused」里的歧义减少。
- Android 插件与依赖解析统一支持 `LYRIS_MAVEN_REPO` 镜像，CI 指向 Google 的 Maven Central 镜像，避开 Maven Central 对共享 runner IP 的限流。`build.sh` 错误注解现在也覆盖配置阶段失败原因。

# 0.4.6

- 包含 0.4.5 的双栈拨号和 Root 诊断修复。0.4.5 构建未发布，使用代理时请将 Android 客户端和负责解析域名的出口服务端一起升级到 0.4.6。
- `h3_fallbacks` 在连接池切换到 H2 时计数。冷启动 H3 建连失败、已建流超时耗尽重试时间都会计入。旧会话的迟到错误不再让新连接池重复回退。
- Linux CI 将 Root 回环测试放入独立用户命名空间，保留 guard 的 UID 检查。Android CI 使用 Google 的 Maven Central 镜像获取 Robolectric 大型测试依赖。

# 0.4.5（未发布）

- 修复 `auto` 下首个地址族不可用、另一族晚到时的连接重置。服务端出口和客户端直连在首个结果到达 75 ms 后即可开始拨号，同时保留另一族的原查询。两族合计最多尝试八个地址，只竞争套接字建立，不重复发送应用数据。使用代理时请同步更新实际解析域名的出口服务端。
- 修正 Root 诊断。`root_dns_sent` 按桥接进程成功交给本机 UDP 套接字的 DNS 回包数累计。旧版依赖从未发送的确认字节，读数可能一直为零。`root_tcp_timeout` 现在也统计节点和 HTTPS 流建立阶段返回的超时。`root_tcp_refused` 仍包含出口解析、策略、配额或连接失败等多种原因。
- 回环复现了 H2 + Root FakeIP 下 IPv6 拒连、IPv4 晚到 200 ms 的问题。真机 eBPF 接管和公网表现待复测。

# 0.4.4

- 修复 HTTPS V2/HTTP3→HTTP2 回退与超时竞态：此前 `Pool::open` 自身的 10 秒流超时晚于调用方的 10 秒外层超时，外层取消导致超时分支永远不执行——H3 流黑洞时不退役会话、不设置 `retry_h3`，每个流都重复卡死；H3 握手成功但 `/session` 或设备 TLS 认证失败时直接报错、完全不回退 H2；后台上一次预热握手也可能在冷却期重新塞入 H3 会话。现在整次 Web 流尝试使用 9 秒内部截止（H3 建连+认证最多 4 秒），失败立即写入 `retry_h3`（15 秒）并取消在途预热、过滤完成结果；冷启动 H3 会话失败回退 H2，流超时优先于外层预算分类。新增 `tests/web_h3_blackhole.py`：H3 会话黑洞 4.1 秒内经 H2 成功，已建立 H3 流黑洞在 9 秒被分类并退休、下一流 0.15 秒经 H2 成功；0.4.3 基线首流 10 秒失败且流黑洞后第二流仍失败。
- 修复 `auto` 模式 QUIC 握手成功后 HELLO 黑洞：此前 HELLO 无超时，外层 10 秒超时直接取消 `Peer::connect`，既不设置 15 秒 `retry_after` 也不回退 TCP，后续每流重复卡同一条黑洞 QUIC 路径。现在 HELLO 有 3 秒独立超时，超时后记录 QUIC 冷却并返回可识别的 `TimedOut`，由 `auto` 回退 TCP；auto 节点单次外层预算放宽到 13 秒给回退留出余量。新增 `tests/quic_hello_stall.py`（UDP 中继放行握手后丢 HELLO，TCP 正常转发）：0.4.3 基线 10 秒超时失败，0.4.4 3.1 秒回退 TCP 成功，重复三次一致。
- Root DNS 单次查询等待上限从 10 秒提高到 20 秒，与默认 15 秒隧道 DNS 上游预算及其它 DNS 入口一致，避免慢上游本可在 10–15 秒内成功却被提前 SERVFAIL；新增 10.5 秒延迟响应回归（默认忽略，按需运行）。
- 桥接 C 补丁的 DNS 回包在 `EAGAIN`/`EWOULDBLOCK`/`ENOBUFS`/`EINTR` 时不再一次性丢弃：`state=NULL` 的 batch flush 无法进入普通 UDP 重试队列，现对本地监听 socket 做最多 4 次短 `poll(POLLOUT, 2ms)` 重试。注入两次 `EAGAIN` 的测试下，0.4.3 补丁返回 -1，0.4.4 重试后回包送达。
- 更正 0.4.3 的说明：固定上游 `e95363c` 的 connected UDP DNS 分支本来就走 listener + `IP_PKTINFO`，真实 socket 测试可通过；真正的问题是 unconnected UDP DNS 的 raw socket 伪造源地址路径。0.4.3 的 shell 测试把 `CONN=` 传入 `getenv()` 后仍视为非空，导致把 connected 路径也误判为丢失。补丁统一两类都走 listener + `IP_PKTINFO` 仍然必要，但不存在“connected 固定传 fd=-1”的上游缺陷。

# 0.4.3

- 修复 Root 下非 connected UDP DNS 回包：上游 `bridge/udp/dns/relay.c` 的该分支使用 `IP_HDRINCL` raw socket 伪造公网 DNS 源 IP 发往本机回环客户端，易被 `rp_filter`/martian 规则丢弃；connected 分支上游本来已使用 listener + `IP_PKTINFO`。`build-bridge.sh` 源码补丁将两类统一为从本地监听 socket 以 `IP_PKTINFO`（token 源 IP、`bridgePort` 源端口）回包。真实 socket 测试确认 unconnected 原版失败、补丁后发送成功。
- 修复 HTTPS V2 拒绝应答被 H2 丢弃引发整会话重连风暴：服务端在配额满（`code: 2`）、目标连接失败或超时（`code: 3`）发送 `Reply` 后未 `shutdown` 就 drop 流，h2 会发出 `RST_STREAM(CANCEL)` 并清空排队的 DATA（h2 驱动未 flush，`H2Body::poll_flush` 为空实现），客户端收不到拒绝帧而当成传输损坏剔除共享会话（H3 还整体切到 H2）。现在所有拒绝路径（含目标解析/连接失败与超时）都发送对应 code 并干净关闭写半流；`Pool::open` 对逐流拒绝（`Refused`）与 HTTP 503 不淘汰健康会话，H2 会话仅在驱动任务已结束时才从池中移除。A/B 对照：0.4.2 二进制 12 次拒绝收到 0 次拒绝应答；0.4.3 在 `h2`/`h3`/`https` 下均精确返回 12 次 `Refused` 且 `h3_fallbacks` 为 0。
- Root DNS 通道稳定性：核心 `dns_datagrams` 空闲超时由 1 秒改为与桥接一致的 120 秒（消除 C 端永久 DNS 通道与核心短命 Unix 流的重建竞态），上游超时时回 SERVFAIL 而非静默丢弃；桥接 DNS 上游断开后自动重连一次并补发当前查询（有界重开次数防风暴）。
- 状态接口、诊断页与导出报告新增 `h3_fallbacks`（HTTP/3 回退 HTTP/2 次数），`scripts/verify.sh` 新增 `tests/web_refusal.py` 端到端回归。

# 0.4.2

- HTTPS V2 共享会话不再因单个流被对端拒绝而整体重建：只有握手/流本身损坏或超时才淘汰会话，目的地不可达、容量拒绝等逐流应答保持会话可用，避免 Root 模式下大量并发流互相拖累成重连风暴。
- 帧式 UDP 接收在共享字节预算耗尽时改为等待背压，不再直接结束读取任务（0.4.0 回归）；DNS 仍优先使用独立预留预算。
- 节点地址解析拒绝本进程合成地址池（198.18.0.0/15、2001:2::/48）内的结果。Root 模式下这类目的地会被拦截并按自环拒绝，改为明确报错而不是让所有流静默失败。
- Root 诊断新增计数：TCP 被对端拒绝 / 超时、UDP 出站成功 / 失败、身份缺失、桥接自环拦截；健康 IPC 报告帧增加自环计数。DNS 预留名额 8 → 16。
- 客户端保留最后一个节点失败原因（不再统一返回 "no TCP route"），便于定位。

# 0.4.1

- Root/bpf2socks：IPv6 DNS 拦截开启时向 `--probe`、`--start` 传递 `--dns-enhancement`，让所有未标记的首选 DNS 真正经过核心而不是绕过私有 CIDR 策略。
- Root 默认 DNS（未设置自定义 DNS 的代理/大陆/规则模式）固定使用 IPv4 解析与 IPv4 FakeIP；应用连接不再依赖手机侧 IPv6 token 路由，出口仍按域名双栈解析。
- HTTPS V2 的 HTTP/3 初始 MTU 降到 1200 字节，避免能完成握手但后续 UDP 被路径 MTU 丢弃；手动选 `h3` 或 `https` 时，HTTP/3 建连或流建立失败都会回退 HTTP/2，并重试当前失败的流一次。

# 0.4.0

- VPN TUN 入站、TCP/UDP 出站队列按协议隔离并共享 2048 帧硬上限；批量读写让出 Tokio，背压时等待消费而非忙轮询。UDP 新会话先验证首包预算，预算耗尽时释放流名额，不建立空队列/任务。Root 继续只使用 bpf2socks。
- DNS 不再与普通连接争抢同一容量：客户端核心、服务端及 Root bridge 分别保留有界 DNS 名额，热重载沿用已有池。普通 UDP 接收队列满时，DNS 可使用专属字节预算；普通 UDP 不借用该预算。
- Root 托管健康 IPC 增加兼容扩展：独立握手 opcode `5`，bridge 只向核心发送 opcode `6` + IPv6 标志 + 两个大端 `u64`（bridge 队列丢包、流拒绝）；既有握手仍保留原行为。网络变更事件 `4` 继续独立传递。聚合报告限频，不包含地址、UID 或流量明细。
- 增加状态页、连接和节点页的近期质量提示及按白名单导出的脱敏诊断快照；涵盖普通容量、DNS、TUN 和 Root bridge 计数。
- 压测通过本机 TCP/UDP DNS 满载、热重载与释放测试；socketpair VPN 基准只衡量本机协议栈/CPU，不代表 Android 或公网链路。Android 真机 KernelSU、内核 IPv4-only 与公网吞吐仍待设备实测。

# 0.3.30

- IPv6 `IPV6_TRANSPARENT` / `IPV6_RECVPKTINFO` probe errors now surface the dedicated Root startup diagnostic `guard_ipv6`; they do not downgrade to IPv4-only. Only absent IPv6 family/protocol/address errors select IPv4 fallback. Android stage parsing and localized message have a regression test.

# 0.3.29

- Only IPv6 family-absence errors select the IPv4-only bridge. Missing/denied `IPV6_TRANSPARENT` or `IPV6_RECVPKTINFO` now surfaces an explicit startup diagnostic instead of silently disabling IPv6 capture while an IPv6 network may still be active.

# 0.3.28

- IPv6 fallback preflight probes exact IPv6 transparent/PktInfo socket options used by the bpf2socks UDP listener, as well as socket creation and bind.
- IPv4-only mode leaves port 53 under the regular UID/LAN policy (IPv4 DNS interception works; with LAN bypass enabled, private resolver destinations may be direct). IPv4-only journal cleanup continues to skip IPv6 token-route removal.

# 0.3.27

- Root/bpf2socks 在 Android 没有可用 IPv6 listener/路由族时，退到纯 IPv4 bridge 配置；同时跳过 IPv6-only token policy route，仍由全局 UID policy 接管 IPv4/DNS。恢复 journal 也记住是否安装了 IPv6 route，避免 IPv4-only 设备在恢复时尝试删除 IPv6 资源。IPv4+IPv6 两种配置均有回归覆盖。
- 保持 Root 唯一 bpf2socks 数据面、token bridge 地址、端口预留、legacy cleanup、netlink egress flap恢复；VPN TUN UDP 保持 0.3.26 的每批最多 64 datagram 合并 flush。
- 本轮针对 IPv4-only 环境的失败条件补测；Android IPv4-only 真机仍需设备验证。

# 0.3.26

- VPN TUN UDP writer 从逐包 `send+flush` 改为直接写首包、排空最多 63 个已排队数据报后合并 flush；空闲/sparse traffic 不等待额外批次。128 包回归测试验证顺序、完整 payload 且最多两次 flush。
- 继续使用 0.3.25 已加的 TCP socket admission（先取得容量再分配 smoltcp buffers，重复 SYN tuple 复用原 socket，RST/Closed 后回收 permit），以及 Root bridge port reservation、默认网卡 flap 监测和独立 TCP/UDP 配额。
- 本轮已跑 Rust strict Clippy 与 UDP batching 回归测试；完整 Rust/e2e/Android build 正在复跑。UDP 公网吞吐增益需用设备实测，不从回环测试外推。

# 0.3.25

- 服务端分别限制 TCP 与 UDP/DNS 数据流，UDP 关联用尽全局配额时仍能建立 TCP 流。每类均以 `max_connections` 为上限，底层传输连接仍使用原有合计上限。
- Root 仍只使用 bpf2socks。在 BPF probe 期间保留桥接端口，缩短预检与绑定之间的竞争窗口；netlink 监听遇到错误后退避重建，并按默认出口接口识别 link flap。
- VPN 在分配 TCP 缓冲前限制本地协议栈的驻留 socket 数量。半开、关闭中的连接也计入 128 条上限；超额 SYN 由 smoltcp 按无监听 socket 的规则处理。这个本机并发上限与公网连接速率不是同一个指标。

# 0.3.24

- Root/bpf2socks 可靠性热修复：补回旧版 TPROXY/Root TUN journal 的精确清理路径，升级时先清理残留链、策略路由、REDIRECT 规则和旧 TUN 接口，再启动 bpf2socks；紧急恢复在没有 journal 时也会扫描并清理带有 Lyris 标记的孤儿链/规则。
- 修复桥接 UID 策略：Root/netd 的 DNS（UID 0、53/853）不再被自环保护误丢弃；bpf2socks IPv4 token 监听回归测试固定 `0.0.0.0` 与 `127.128.0.0/9` 的匹配关系。
- VPN/HTTPS：保留经过本机基准验证更快的 512 KiB TUN 窗口与 256 KiB relay ring；外层 H2 TCP socket 保持 4 MiB 缓冲和发送容量预留，避免高 RTT 下过大的用户态窗口反而增加内存与抖动。

# 0.3.23

- 修复 0.3.22 Root 完全不可用：bpf2socks 的 IPv4 监听地址恢复为 `0.0.0.0`（0.3.22 误绑 `127.0.0.1`，导致 eBPF 改写后的 `127.128.0.0/9` token 流量全部无法到达桥接进程）。新增回归测试锁定监听地址与 token 前缀匹配。
- VPN/HTTPS 吞吐：`netstack-smoltcp` 本地 TUN 窗口提升至 4 MiB，内部转发环提升至 1 MiB；外层 HTTP/2 TCP 连接申请 4 MiB socket 缓冲并恢复 H2 发送容量预留逻辑，降低高 RTT 下 150 Mbps 级别的窗口瓶颈。
- 请同时升级手机端与 VPS 服务端：0.3.21 及更早服务端仍是 2 个 Tokio worker / 旧 H2 实现，只升级客户端时服务端 CPU 仍会限制在约 150–300 Mbps。

# 0.3.22

- VPN/代理吞吐：移除客户端与服务端 Tokio 固定 2 worker 的限制；本地 vendor `netstack-smoltcp` 关闭 Nagle/延迟 ACK、限制内部控制环大小、按 64 KiB 初始化读取缓冲、缩短半关闭等待并避免收包任务饿死；QUIC/UDP 扩大发送与队列预算，解除 `Mux::send` 跨 `await` 持锁，批量合并可靠流上的 UDP 帧，补全出口/直连 UDP 缓冲，修正非 BBR 预设的下行流窗口减半；H2/H3 会话增加建立超时、失败连接剔除与关闭清理，保留活跃流引用，避免切网孤儿连接。
- 服务端资源隔离：TCP 与 UDP 使用独立账号配额，避免空闲 UDP 关联占满 TCP 名额；连接或 HTTP 流超限时显式拒绝，不再静默丢流不响应；H2/H3 最大流数跟随 `max_connections`。
- Root：只保留 `bpf2socks` 接管，删除 TPROXY、Root TUN、自动回退、兼容模式、网络共享与对应 UI/测试脚本。Root 守护只检查隧道冲突、分配标记/路由表、安装 IPv6 token 策略路由，并启动/监督独立 bpf2socks 子进程；应用数据面只经 `guard.sock` 进入 Rust 核心。bpf2socks 从 flow-metadata TLV 读取内核 UID，网络事件只比较默认出口变化，核心侧合并重置并串行化 peer 刷新；心跳 6 次阈值并先有界清理再报错。升级检测到旧版 TPROXY/Root TUN 守护会话时先停止，再启动 bpf2socks。
- Android：移除 Root 接管方式、网络共享与 IPv6 DNS 的额外面板；Root 固定显示并运行 `Root · bpf2socks`。停止代理后直接从连接模式选择 Root 启动。
- 验证：Rust fmt/clippy/全部单元测试与 `scripts/verify.sh` 通过；Android 34 项单元测试、Debug/Release 构建、Lint 与 `verify-apk.sh` 通过；本机本地 64 MiB TUN socketpair 基准中 2 worker 下载由 HEAD 约 2730 Mbps 提升到约 4753 Mbps（仅作本机指示，真机公网千兆与 KernelSU 仍待实测）。

# 0.3.21

- HTTPS v2 在已认证的 HTTP/2 和 HTTP/3 会话上随请求头发送开流控制帧，少等一次往返。仍校验 HTTP 状态与隧道应答，兼容 0.3.20 服务端。
- Root 保留隧道冲突检查，链路属性更新不再一律清空连接池。诊断新增网络重置次数。
- 全局 TPROXY 将新 UDP 流的归属查询移到独立任务，避免阻塞整个收包循环。TPROXY 与 bpf2socks 增加 UDP 突发接收余量，保留队列总字节限制。
- UDP 直连和服务端出口遇到本机绑定或路由失败时，尝试已通过目的地址检查的其余地址。发送后不重试。
- Android Root 自动 DNS 可关闭合成 IPv6 应答，默认保持双栈。升级保留原驱动。

# 0.3.20

- 新增 Root TUN。停止代理后在「设置 → Root 接管方式」选择并保存。升级保留当前驱动。
- 由独立守护进程创建非持久网卡、交接文件描述符并管理标记和路由。复用现有用户态核心，无需系统 VPN 授权，不经 TPROXY 或 bpf2socks。
- 接入 DNS 和 TCP 统计，驱动切换要求先停止。Root TUN 面向本机，不支持共享和 UID 分流。手机端可用性仍需实测。

# 0.3.19

- Android Root 的 TPROXY 驱动为已标记的本机 IPv4 TCP 增加 REDIRECT 兼容路径。保留共享和 UID 过滤原有策略，规则按本次会话标签精确撤销。
- TPROXY 的 UDP DNS 请求改为独立、限并发的短连接，避免发送到刚关闭的空闲通道。诊断增加 DNS 发包、TCP 出站成功和失败、收发字节和 CPU 时间。
- App 重建时只接回现有守护进程，去掉重复的网络监听。前台服务继续提供停止入口。
- VPN 与 Root 的 HTTPS v2 连接共用改进后的 HTTP/2 连接池。冷启动合并重复握手，已有连接时立即复用，后台按需扩容，切网取消旧连接池尚未完成的握手。保留 0.3.18 的 TUN 缓冲和批量发送。

# 0.3.18

- 修复 Android 14–17 Root 模式下切换至其他应用后断网：`ProxyService` 在 Root 模式下保持前台服务常驻、后台监听网络变化与套接字存活，并在进程重建后自动重连，避免 `app_uid` 在后台被系统 `BpfNetMaps`/应用冻结阻断。
- 修复 Root TPROXY 与 bpf2socks 兼容问题：TPROXY `OUTPUT` 钩子改为 `-A OUTPUT` 追加（防止 Android/OEM `CONNMARK` 清除 fwmark），Android 启用 `NETLINK_SOCK_DIAG` 属主查询，放行 IPsec UDP `500`/`4500`，全局接管支持 `netd` Private DNS DoT `tcp:853`；修复 `bpf2socks` UDP 桥接在 1 秒空闲 DNS 通道关闭瞬间的丢包竞态。
- 支持自定义 DNS（`udp://`、`tcp://`、`tls://`、`https://`）通过代理隧道转发（新增可选字段 `via: "proxy"`，服务端禁用）；Android DNS 设置为 DoH/DoT 新增“通过代理连接”开关且在非直连模式默认开启，解决大陆填写 Google/Cloudflare DNS 直连被阻断问题；隧道 DNS 写完后干净半关闭流避免 HTTP/2 `RST_STREAM` 竞态。
- 优化 VPN 与 HTTPS v2 吞吐：`vpn.rs` 将 `smoltcp` runner、TUN 读写与分发拆为独立并发任务并将 TCP 收发缓冲提升至 2 MiB；HTTP/2 帧上限提升至 256 KiB、连接窗口至 32 MiB、管道缓冲至 1 MiB、接收方向批量排空多帧并引入按需 4 连接 HTTP/2 连接池（消除单 TCP 跨境瓶颈与队头阻塞）；Release 启用 `lto = "thin"`。建议客户端与服务端同步升级。

# 0.3.17

- HTTPS v2 客户端与服务端直接读取 HTTP/2、HTTP/3 响应体，移除接收方向的一次中转复制。HTTP/3 合并已经就绪的分片，HTTP/2 单流接收窗口调整为 16 MiB，最大帧为 64 KiB。建议两端一起升级。
- Android Root 全局代理未共享且 DNS 为自动时，使用短期 FakeIP，将原域名交给出口解析。保留自定义 DNS、分流、VPN 和共享模式原有行为。需要真实地址时选代理 DNS 并关闭 FakeIP。
- 路由页增加每种模式的用途说明，默认折叠高级配置。连接诊断预填 cp.cloudflare.com，查询后先展示解析地址或路由去向，按需展开技术详情。

# 0.3.14

- 显式配置的 udp:// DNS 上游无响应时，等待超时预算的三分之一（最多 500 毫秒）后并行向同一 IP 和端口发起 TCP 查询。保留迟到的有效 UDP 回包，共用原有超时。系统、隧道和加密 DNS 的上游选择不变。
- HTTP/3 节点与 HTTPS 自动模式最多尝试 4 个解析地址，首地址无响应时每隔 250 毫秒发起下一次握手。测速和实际转发共用此逻辑，认证失败仍会终止连接。

# 0.3.13

- Root 和 VPN 收到网络变更通知后，在下一次发送时重新建立直连、SOCKS5 和流式隧道承载的 UDP 会话，保留应用套接字。原生 QUIC 沿用路径迁移机制。
- 网络变更时统一清除节点地址缓存，减少重复清理。SOCKS5 UDP 发送复用封包缓冲区。
- Android 在默认网络编号不变但接口、IP、DNS 或 MTU 改变时清除旧延迟。修改预设后忽略旧批次的未完成结果。

# 0.3.12

- Root、VPN 和本地 TCP DNS 监听在同一连接内并行处理最多 8 条查询。先完成的查询先回包，按 DNS 事务 ID 对应请求。支持分段输入及客户端停止发送后继续接收待处理的应答。
- TCP DNS 在分配内存前校验长度，合并长度和响应为一次写入，并限制慢客户端阻塞写入的时间。
- Cloudflare 204 测速在 Android 节点卡片展示有效样本数和多次测量的最小至最大耗时。命令行增加 samples、min_ms 和 max_ms 字段，保留原有建连耗时和中位数。

# 0.3.11

- Root 和 VPN 优先使用 8 个专用 DNS 名额，减少空闲 DNS 长连接抢占普通连接的情况。专用名额耗尽后仍可使用普通名额。
- 原生 QUIC 最多尝试 4 个节点地址，首个地址无响应时每隔 250 毫秒启动下一次握手。仅向获选连接发送业务请求，认证错误仍会终止连接。
- Android 节点卡片分列建连耗时与 Cloudflare HTTPS 204 请求延迟。命令行 probe --cloudflare 增加 setup_ms，保留 rtt_ms。

# 0.3.10

- Root 与 VPN 在普通连接满载时仍可处理 DNS。核心和 TPROXY 接管层各有 8 个 DNS 备用名额，bpf2socks 的 UDP 入口也使用此机制。非 DNS 流量仍遵守原有连接上限。
- Android 默认网络变化时清除旧的 Cloudflare 测速结果，忽略切网前尚未完成的测量，停止旧批次继续领取节点。

# 0.3.9

- Root 与 VPN 的节点域名引导解析支持 AAAA。IPv4 解析器返回空地址时补查 IPv6，250 毫秒仍无结果时并发尝试 Cloudflare IPv6 解析器，减少依赖系统 DNS 的情况。
- Android 状态页与诊断导出新增 Root 累计接管会话、UDP DNS 查询及失败次数。NXDOMAIN 不计为失败。
- QUIC 数据报复用发送缓冲区，减少 VPN 等入口转发 UDP 时的临时分配。
- Cloudflare HTTPS 测速为建连和首个 204 响应保留 13 秒，后两次采样各自限时 2 秒。避免后续请求超时丢掉已有有效样本。

# 0.3.8

- Root：TPROXY 和 bpf2socks 同一 UDP 通道最多并行处理 8 个 DNS 查询，避免慢查询阻塞后续请求。修复 bpf2socks 与 VPN 已关闭 UDP 会话的复用问题。
- VPN：减少 UDP 会话表重复查找，HTTP/2 和 HTTP/3 大块发送减少复制。HTTPS 自动模式在 HTTP/3 超时后 15 秒内重连优先用 HTTP/2，切网清除退避。
- Android 测速：Cloudflare 请求使用当前性能预设及自定义参数，参数改变后清除过期结果。

# 0.3.7

- Root：将 TPROXY 应用归属查询移出异步转发线程，两种驱动扩大本地 TCP 转发缓冲。
- 网络：同一节点并发连接复用 DNS 查询，切网隔离旧查询结果。多地址 TCP 首选地址无响应时，250 毫秒后尝试下一地址。
- VPN：减少 UDP 回包复制，复用分帧缓冲，新增双栈 UDP 回显与持续传输测试。
- 测速：三个并行任务动态领取节点，清除本轮旧结果，后续 Cloudflare 请求遇到异常 HTTP 状态时显示失败。

# 0.3.6

- Root 两种驱动的 UDP DNS 空闲连接在 1 秒后回收，查询处理时间独立。节点域名解析新增 TCP DNS 回退及应答校验。
- VPN 批量处理 TUN 写就绪事件，增大内部 MTU 并限制单批读取次数。
- Cloudflare 测速复用 TLS 连接，最多采样三次取中位数，拒绝不完整的响应头。

# 0.3.5

- Root 全局 TPROXY 接管 UID 0 的 TCP/UDP 53 请求，保留旧版规则清理兼容性。
- VPN 独立调度 TCP 协议栈，扩大 UDP 突发队列。
- Android 单节点测速改为通过节点请求 Cloudflare，计时从 TLS 建连后开始，到收到 HTTP 204 状态行为止。

# 0.3.4

- 彻底修复 Android Root TPROXY 误报“路由标记被占用”：忽略 Android `netd` 与厂商规则中的宽掩码（`>=8` 位，如 `0xffe00000`、`0xfff00000`、`0x3fffffff`、`0xffffffff`）并跳过 `--comment` 注释，将标记候选池扩展到 `21..30` 位并参考 `AsteriskNG` 优先使用高安全位 29/30（`0x20000000` / `0x40000000`）。
- 重构 Android Root `bpf2socks` 桥接协议与节点解析：参考 `AsteriskNG` / `bpf2socks` 原生协议，从 SOCKS5 + `/proc/net` 属主扫描切换为带每会话 128 位随机 `flowMetadataToken` 校验的 PROXY v2 + TLV `0xe0` 直通桥接（同端口回环 TCP/UDP、完整私有与保留网段绕过、清空附加组）；新增节点域名直连 UDP:53 解析与缓存，消除透明接管下系统 `netd` DNS 死锁导致的测速超高延迟与全网断连。
- 修复 VPN 模式吞吐上限（从约 300 Mbps 恢复千兆潜力）：将 `netstack-smoltcp` 收发缓冲由 64 KiB 提升至 512 KiB 并批量喂入 TUN 报文；将 `pump()` 改为源端无立即可读数据时才执行 `flush()`（兼顾嵌套 TLS 排空与大流满速）；将 HTTP/2、HTTP/3 内部管道与缓冲提升至 256 KiB / 64 KiB。
- `lyris.sh` HTTPS V2 默认伪装页升级为纯前端 GitHub 镜像 / 文件加速站界面（响应式亮/暗主题、链接转换、多命令标签页与一键复制，零外部依赖）。
- 移除 Android 设置页切换至 Root 模式时的确认弹窗，点击后直接切换。
- Fixed Android Root TPROXY false-positive `guard_mark` errors (ignoring broad >=8-bit Android/OEM masks and prioritizing bits 29–30), migrated Root `bpf2socks` to authenticated native `flowMetadataToken` (PROXY v2 + TLV `0xe0`) with direct UDP:53 endpoint resolution to eliminate Android `netd` DNS deadlocks, restored VPN high-throughput streaming (512 KiB smoltcp buffers, batched TUN reads, demand-driven `pump()` flush, larger H2/H3 pipes), upgraded the default `lyris.sh` HTTPS V2 landing page to a realistic pure-frontend GitHub mirror UI, and removed the Android Root mode confirmation dialog.

# 0.3.3

- 修复 Root TPROXY 在 Android `iptables -t mangle -S` 下因全字默认掩码误报 `guard_mark` 的问题，改为精确词元解析策略路由表与优先级。
- 修复 Root `bpf2socks` 启动后无网络的问题：子进程保持 `euid=0` 同时 `setresgid(app_uid)` 防止自身循环和系统 `netd` DNS 误绕过；新增 `fd7a:7374:6572:6973::/64` IPv6 局部策略路由与回滚清理；接入 `NETLINK_SOCK_DIAG` O(1) 套接字属主查询并保留 `/proc/net/*` 回退；修正双栈端口预检与 UDP ASSOCIATE 非致命并发处理。
- 强化 HTTPS V2 隐私与抗主动探测：新增严格 SNI 证书解析器（裸 IP 与错误域名探测直接拒绝 TLS 握手、不暴露域名证书）、HTTP/1.1 严格 `Host` 校验、恒定时间 RFC 9266 通道绑定与凭据摘要比对、显式关闭 TLS early data，并补充常见静态路径 `/robots.txt` 与 `/favicon.ico`。
- `lyris.sh` 完善 HTTPS V2 一键搭建：无参交互运行可选经典模式或 HTTPS V2，支持 `lyris.sh https <域名>` 自动发现既有证书或通过 Certbot 申请 Let's Encrypt 证书并安装自动续签钩子，未提供首页时自动生成静态伪装页。
- 美化 Android 节点页 `+` 下拉菜单（`LyrisMenu` / `LyrisMenuItem`），统一 `22.dp` 圆角卡片、细边框、柔和图标徽章与分组分隔线，重写中英文 README。
- Fixed Android Root TPROXY false-positive `guard_mark` conflicts and Root `bpf2socks` zero-network issues (GID self-bypass isolation, IPv6 local token route, `NETLINK_SOCK_DIAG` owner lookup, dual-stack bridge port probe). Hardened HTTPS V2 with strict SNI enforcement, HTTP/1.1 `Host` checks, constant-time channel binding, disabled TLS 0-RTT, and one-click `lyris.sh https` provisioning. Harmonized the Android add-node dropdown menu and reorganized both READMEs.

# 0.3.2

- 增加自有域名的 HTTPS 入口、网页、HTTP/2 和 HTTP/3 复用、独立的网站和设备验证、注册策略及证书更新。旧节点沿用 v1。
- 首装默认 VPN。Root 新增分阶段诊断、实验性 bpf2socks 和可选的 TPROXY 网络共享。保留原用户的接管方式。
- 原生 QUIC 减少首次请求等待，增加路径统计。自动和性能预设改用实验性 BBR，均衡仍使用 CUBIC。
- Optional operator-hosted HTTPS, connection-bound device identity, multiplexing, staged Root diagnostics, VPN on first install and QUIC tuning. See [limits](docs/https.en.md).

# 0.3.1

- 安装脚本输出短链接，导入后默认使用 TCP。每个节点可以单独选择 TCP、UDP · QUIC 或自动，保留旧链接兼容性。
- Root 启动直接返回失败阶段。支持同 UID 热更新，减少重复请求 su 和逐条安装规则的开销。常规保存不再弹提示，其余应用内消息可以点击关闭。
- 合并小帧写入，在认证后连续发送 TCP 握手和请求头。提高本地 VPN 虚拟接口的 MTU，外层网络仍独立执行路径 MTU 处理。
- Short enrollment links, per-node TCP or QUIC selection, Root readiness reporting, live profile updates and fewer TCP setup round trips.

# 0.3.0

- 在服务器运行 `lyris.sh`，自动检测地址、校验安装包并启动服务。终端直接显示手机能导入的节点。再次运行保留原授权。另提供含 AMD64 和 ARM64 程序的单文件 `lyris-offline.sh`。
- The installer now provisions a reusable phone link on first run. Links stay out of redirected installer output. An all-in-one Linux installer works without downloading server binaries during setup.

- 修复 Android 10 的 VPN 冲突监听兼容性，构建流程加入 Lint。VPN conflict monitoring now uses public Android 10 APIs. Android builds also run Lint.

- 将概览和连接集中到状态页，按需读取连接明细。设置保留接管方式和紧急恢复，端口仅在本地模式展示。
- 加号统一导入和订阅。长按后按顺序选 2 至 4 个节点可直接创建链路草稿。更新订阅时留空分组保留本地分组，替换认证材料会清除相应测速结果。
- 新增例外保留大陆直连等当前模式。自定义规则按需展开，常用单条件支持原位编辑，组合规则和端口范围保留 JSON。删除前确认。自动 DNS 跟随路由模式。
- 仅修改节点分组、未使用的链路、链路名称或全局模式下暂停的规则时，保留当前会话。
- Nodes now groups imports and supports building a chain in selection order. Status contains live connections, logs and diagnostics. Routing keeps the selected policy when saving an exception. Local organization edits and paused rule changes avoid unnecessary session restarts.

# 0.2.0

- 美化 Android 全界面视觉层次：统一卡片、描边与图标徽章、渐变面积流量图、分段接管切换与高对比 AMOLED 面板。补充路由规则上下排序、切换节点保留测速、编辑器实时校验及剪贴板反馈，消除 Gradle 弃用警告。
- 重绘节点列表、底部导航和启动图标。长按可选择多个节点测速。链路编辑器沿线路排列入口、中继与出口。

- 节点列表作为启动页。支持搜索、分组、剪贴板导入、修改节点地址与 TLS 名称、调整 DNS、按顺序选择已有节点建立多条链路。
- 增加独立 Root TPROXY 会话与 Android VpnService 接管。移除 Android 按应用分流，旧白名单、黑名单或身份规则触发迁移保护。
- 加入离线大陆规则、解析合并、切网失效和 CNAME 隔离。增加同一 UID 可读的轻量 summary 命令。
- 调整 UDP 队列预算与空闲采样，替换纠删库，压缩重放表，合并短时间内重复的 QUIC 超时探测。
- Profile-first Android navigation, ordered chains, offline mainland policy, manual networking controls, detached Root sessions and VPN. App selection has been retired with migration safeguards. The wire version remains 1. See [usage and limitations](docs/0.2.md).

# 0.1.0

- 独立的 Rust 内核与 Lyris Protocol 1，支持 TLS 1.3 双向认证、QUIC 多路复用、数据报、TCP 兼容传输和逐跳中继。
- 自适应与固定 Reed–Solomon 数据报恢复、拥塞控制预设、离线纠删矩阵和回环测试。
- DNS、FakeIP、规则、混合代理入口、受保护的控制通道和可恢复的透明接管。
- Kotlin 原生 Android 客户端，Linux 安装、容器、服务、配置、签发、撤销与证书轮换。
- 修复首个 UDP 数据报在响应前未登记、重载重置并发和限速、旧租约遗失、透明模式本机旁路、跨代恢复记录和未知应用身份的策略问题。

Initial independent implementation of Lyris Protocol 1, an authenticated QUIC and TLS data plane, erasure coding, DNS, routing, Android client and Linux distribution tooling. Regression work covers UDP registration order, original-destination replies, fail-closed identity rules, reload limits, lease retention and generation-aware cleanup. See [validation](TEST_REPORT.md) before use.
