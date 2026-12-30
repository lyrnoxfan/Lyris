# 开发状态 · Working state

- 0.3.9：增加 IPv6 节点引导解析和 Root 接管、DNS 诊断，复用 QUIC 数据报发送缓冲区，分开 Cloudflare 首样本与追加采样时限。手机公网吞吐与 Root 兼容性仍需实机验证。
- 0.3.8：处理 Root 同端口 DNS 阻塞、过期 UDP 会话与 HTTP/3 超时重试，测速跟随当前性能预设。
- 0.3.7：处理 Root 归属查询阻塞、切网 DNS 缓存和多地址 TCP 连接，优化 VPN UDP 转发及 Android 批量测速。
- 0.3.6：修正 Root DNS 连接占用并添加端口轮换回归测试，优化 TUN 读写和节点延迟采样。
- 0.3.5：调整全局 TPROXY DNS、VPN 调度和 Cloudflare 测速。手机实际连通性与吞吐待复测。
- 0.3.4：参考 `AsteriskNG` / `asteriskd` 与 `bpf2socks` 源码重写 Root 双驱动——TPROXY 将 `occupied_marks` 改为忽略 Android/OEM 宽掩码（`>=8` 位，如 `0xffe00000`/`0xfff00000`/`0x3fffffff`）并剥离 `--comment`，候选位扩展至 `21..30` 且优先位 29/30（`0x20000000`/`0x40000000`）；`bpf2socks` 改用原生认证 `flowMetadataToken`（PROXY v2 + TLV `0xe0`、同端口回环 TCP/UDP、完整私有/保留网段 `bypassPrivateCidrsV4/V6` 与清零附加组），同时在 `tunnel.rs` 增加 `resolve_endpoint()` 直连 UDP:53 节点解析，根治 Android `netd` DNS 死锁；恢复 VPN 满速吞吐（`vpn.rs` 提高 `netstack-smoltcp` 收发缓冲至 512 KiB 并批量读取 TUN、`server.rs` `pump()` 改为按需刷新避免每块 flush 停顿、`web.rs` 加大 H2/H3 管道缓冲至 256 KiB）；`lyris.sh` 默认静态页升级为纯前端 GitHub 镜像/文件加速站 UI；移除 Android 设置切换 Root 时的确认弹窗。`scripts/verify.sh`（59 项常规 Rust 测试 + 全部 Python 端到端测试）与 33 项 Android 单元测试全量通过；真机实测仍待设备验证。
- 0.3.3 之前改动：修复 Android Root TPROXY 误报 `guard_mark`（排除 iptables 全字默认掩码及精确解析策略路由表/优先级）、修复 Root `bpf2socks` 断网（`setresgid` 避免自身回环与系统 DNS 绕过冲突、补齐 IPv6 `fd7a:7374:6572:6973::/64` 局部路由与 `NETLINK_SOCK_DIAG` 属主查询、非致命 UDP 信号量）；强化 HTTPS V2 抗主动探测（严格 SNI 证书解析拒绝裸 IP/错域名握手、HTTP/1.1 严格 `Host` 校验、恒定时间通道绑定比对、禁用 TLS 0-RTT、补充 `/robots.txt` 与 `/favicon.ico`）；`lyris.sh` 支持 HTTPS V2 真正一键部署（交互模式选择、自动复用或 Certbot 申请 Let's Encrypt 证书与续签钩子、自动生成静态首页）；美化 Android 节点页 `+` 下拉菜单以统一圆角卡片与图标徽章风格，重写中英文 README。真机（KernelSU / TPROXY / bpf2socks）验证仍待设备实测。
- 0.3.2 支持可选自有域名 HTTPS、HTTP/2 和 HTTP/3、VPN 首选、Root 错误细分、实验性 bpf2socks 与 TPROXY 共享。参见 docs/https.md 和 TEST_REPORT.md。真机验证尚未完成。
- 0.3.1 增加短链接与 TCP 默认值，保留每节点传输选择。Root 启动有明确就绪反馈，兼容配置走私有套接字热更新。设备实测仍需 RMX8899 与 KernelSU，请勿将隔离容器或 Linux TUN 成绩视为手机实测。
- v0.3.0 将正式 APK、对应的 Android 内核、双架构 Linux 安装包、在线与单文件安装器一起发布。首次安装默认在终端显示 phone 节点，支持 node、invite、revoke。下次发版同步调整 Cargo 版本、Android 版本、lyris.sh 的固定标签与 README 的 APK 链接。
- 仓库 `lyrnoxfan/Lyris` 的 `main` 保留 0.1.0 历史和发布标签。签发目录、签名密钥与备份均不得放进仓库。提交身份仅用本仓库的 `lyrnoxfan <114891841+lyrnoxfan@users.noreply.github.com>`。
- 0.2.0 增加节点首屏、已有节点链、离线大陆路由、独立 Root 会话和免 Root VPN。Android 应用分流已按要求移除，旧配置检测到范围限制时禁止自动接管，CLI 仍兼容已有配置。原用户截图仅作交互参考。
- Android 客户端完成卡片化视觉美化与交互完善：统一亮色、深色与 AMOLED 表面层级、平滑渐变流量图、路由规则排序、节点测速保留、表单实时校验与剪贴板提示。20 项宿主测试（含窄屏边界与表单校验）及 `scripts/verify.sh` 全量通过。应用分流不再是 Android 的验收项目。
- 当前 main 从 db7925c 继续。Android 导航收为节点、路由、状态、设置。长按可按选择顺序建链，路由例外保留模式并支持单条件原位编辑，分组和未使用的链路调整不触发会话重启。Android 10 的 VPN 冲突请求已兼容旧版 API。28 项宿主测试和 scripts/verify.sh 通过，Lint 0 错误、4 警告。[当前渲染图](docs/screens/main/) 单独保存，0.2.0 截图保留。无已连接的 ADB 设备。
- Linux 一键入口为 `lyris.sh`。安装包从通过 CI 校验的架构二进制生成。测试覆盖隔离目录、权限、安装包篡改、回环邀请兑换、重复兑换拒绝、撤销、更新和保留凭据的卸载重装。发布前检查 android-latest 中的两个 Linux 安装包及各自校验文件。
- 先读 [验收与限制](TEST_REPORT.md) 和 [计划](PLAN.md)，核对工作树及提交记录。执行 `scripts/verify.sh`，在支持用户命名空间的 Linux 上补跑 `scripts/test-tproxy.sh` 与 `python3 tests/vpn.py`，再用一次性隔离容器执行 `python3 tests/daemon.py`。禁止把网络接管测试直接运行在宿主网络。
- The main branch preserves the 0.1.0 release history. 0.2.0 adds saved chains, offline mainland routing, a detached Root supervisor and an Android VPN adapter. The Android app no longer lists or routes individual packages. Keep credentials and signing material outside the checkout.
- Recheck [device acceptance](PLAN.md) before a 1.0 decision. Linux namespace and container tests exercise real forwarding, but cannot establish Android 17 compatibility, background survival or battery impact.
