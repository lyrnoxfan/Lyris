# 0.1.0 · 未发布 / Unreleased

- 独立的 Rust 内核与 Lyris Protocol 1，支持 TLS 1.3 双向认证、QUIC 多路复用、数据报、TCP 兼容传输和逐跳中继。
- 自适应与固定 Reed–Solomon 数据报恢复、拥塞控制预设、离线纠删矩阵和回环测试。
- DNS、FakeIP、规则、混合代理入口、受保护的控制通道和可恢复的透明接管。
- Kotlin 原生 Android 客户端，Linux 安装、容器、服务、配置、签发、撤销与证书轮换。
- 修复首个 UDP 数据报在响应前未登记、重载重置并发和限速、旧租约遗失、透明模式本机旁路、跨代恢复记录和未知应用身份的策略问题。

Initial independent implementation of Lyris Protocol 1, an authenticated QUIC and TLS data plane, erasure coding, DNS, routing, Android client and Linux distribution tooling. Regression work covers UDP registration order, original-destination replies, fail-closed identity rules, reload limits, lease retention and generation-aware cleanup. See [validation](TEST_REPORT.md) before use.
