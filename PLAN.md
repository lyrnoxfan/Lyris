# 验收路线 · Acceptance plan

1. [x] 环境、Git 身份、来源与许可证 / Workspace, identity and source review.
2. [x] 线格式、证书、独立客户端互通 / Framing, credentials and independent TLS interoperability.
3. [x] 真实 TCP、UDP、DNS、链式转发与故障恢复 / Real TCP, UDP, DNS, relay and recovery tests.
4. [x] 六个回环弱网剖面和可重复 FEC 矩阵 / Six loopback profiles and reproducible erasure matrix.
5. [x] 规则、FakeIP、配置、热重载和管理 / Routing, FakeIP, configuration, reload and administration.
6. [x] IPv4 隔离命名空间接管与清理 / IPv4 namespace interception and cleanup.
7. [x] Linux 部署和守护脚本的隔离验证 / Staged Linux deployment and service script verification.
8. [x] Linux 双架构、APK、两轮宿主界面与 CI 文件静态检查 / Linux artifacts, APK, two host UI rounds and workflow lint.
9. [ ] 真机双栈、UID、私有 DNS、权限与崩溃恢复 / Device dual-stack, ownership, Private DNS, permission loss and crash recovery.
10. [ ] Android 17 设备端 UI、无障碍、120 Hz 与电池 / Android 17 UI, accessibility, frame pacing and battery measurement.
11. [ ] 低配 VPS 持续压力、真实网络切换与拥塞公平性 / Sustained VPS load, carrier handoff and congestion fairness.
12. [x] 首次专用签名与私有发布 / Dedicated signer and first private release.
13. [x] 既有节点串联、出口 DNS 和离线大陆分流 / Saved node chains, exit DNS and mainland policy.
14. [x] 隔离测试独立 Root 守护、双栈 TUN 及旧配置保护 / Detached Root and dual-stack TUN in isolation, migration protections.
15. [ ] 独立安全审查、证书续签与长期发布演练 / Independent audit, renewal and release continuity drill.

## 后续工程 · Follow-up work

- 在可控带宽下改变应用发送速率和突发长度，分别测量编码、发送队列和线上丢包。自适应策略应以实际到达率和尾延迟验收。Vary offered rate and burst length independently. Measure application drops separately from loss on the wire. Evaluate adaptation by delivery and tail latency.
- 在 RMX8899 上先验证紧急恢复，再核对 netd 标记、双卡、后台限制、自身 UID 防环、VPN 授权撤销和热点。Verify recovery first, then test netd marks, dual SIM, background limits, loop prevention, VPN revocation and tethering.
- 增加非导出设备证书签发流程，持续跟踪依赖风险，开展长时间覆盖率引导的模糊测试。Design device-owned keys, monitor dependency advisories and run sustained coverage-guided fuzzing.
- 在公开分发前解决许可清单、远端权限和签名密钥管理。Resolve license notices, repository access and owner-managed signing before public distribution.

## 0.3.2

- [x] Verify real website requests, connection binding implementation, H2/H3 forwarding, registration controls and staged installer.
- [x] Test active versus inactive tunnel handling, Linux TPROXY recovery and TUN ingress.
- [ ] Confirm KernelSU on RMX8899, bpf2socks recovery, downstream sharing and Doze on hardware.
- [ ] Compare mobile QUIC with repeat measurements across real networks and check BBR fairness. Evaluate HTTP Datagrams separately.
