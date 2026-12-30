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
