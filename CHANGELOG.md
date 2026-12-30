# Unreleased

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
