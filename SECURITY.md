# 安全设计与复核 · Security review

本版用于授权环境测试。这里记录项目内部的代码复核、边界和复现方法。未进行第三方安全审计。不要用调试 APK 管理长期凭据。发现问题时请经所有者的私有渠道联系，提供版本、脱敏步骤和期望结果。请勿公开密钥、节点、QR、邀请、用户列表、原始连接表或抓包。

## 信任与凭据

- 本机客户端受信任，Root 进程也必须受信任。服务端 next 中继可见目标及未做应用层加密的载荷。客户端编排链路中，前一跳看到下一跳地址及 TLS 握手元数据，最终出口可见目标。需要端到端内容机密性时仍要在应用内使用 TLS。上游 SOCKS5 与 HTTP CONNECT 本身不提供链路加密，仅应用于受信任的本地网络。
- TLS 1.3 由 rustls 和 ring 实现。转发要求双方证书、ALPN、有效期、用途、服务端名称及账户中的客户端证书指纹匹配。不开启早期数据。邀请是另一条只提供注册功能的 TLS 服务。一次性随机 token 的本地领取记录通过原子重命名消费，受有效期和账户表约束。禁止从备份恢复已消费的记录。
- `issuer.json` 包含签发私钥，隔离保存。代理运行仅需服务端配置、用户表和启用邀请时的私有目录。客户端证书和服务器证书默认有效 365 天。在过期前轮换，签发更换用的服务器配置时使用 `renew-server`，核对源配置是否仍与线上一致。账户撤销、CA 或限速变化会断开现有会话。监控 HUP 后的日志。重载失败时仍沿用旧授权表。
- 无填充 base64url 仅是编码。节点 URI 和二维码包含设备私钥。优先使用单次邀请。服务端生成设备密钥，邀请领取前有一份明文私钥留在授权目录，过期未领取的记录也需管理。Android Keystore 保护本地配置加密密钥，运行时配置和证书仍会进入应用与内核内存。无法抵御已控制 Root、调试进程或可读取同 UID 私有数据的对手。
- 配置文件须为 0600 等私有权限，目录 0700，限制 1 MiB。仅从可信位置加载。不要把临时生成的 JSON、邀请或 QR 放在源码目录。控制 API 限同 UID，守护通道核验 Root 和应用 UID。活动连接列表含目的地。默认日志避免输出有效载荷和私钥。提高第三方库日志级别可能暴露网络信息。

## 运行边界

- 透明模式关闭另设的本地代理与 DNS 端口，避免绕过 UID 策略。本地模式的 127.0.0.1 入口无用户认证，同一设备上其他进程也能访问。多用户服务器建议只运行服务端。
- 规则按第一匹配生效。显式直连、本地解析器、主机名形式的节点引导、系统 Private DNS 和客户端自带 DoH 都会改变可见的解析路径。默认出口拒绝回环、私网、常见元数据地址和其他保留目标。这无法涵盖所有云平台自定义网段、可路由的内部公网地址或自定义 NAT64。部署时仍需使用出口防火墙。切勿在公网打开测试用的 `--allow-private`。
- 仅接管本机产生的部分 TCP/UDP，不承诺全设备防泄漏。Root 和应用自身流量、部分特殊网段、加密的应用 DNS、热点转发存在例外。默认故障策略是撤销接管并恢复系统联网。没有持久断网保护。应用策略下对 UDP 归属重复核对，读取连接表会有额外开销，存在竞态。Android 兼容性和真实耗电尚需验证。
- 规则使用随机链名、策略路由标记、专用表、全局互斥锁、启动标识和日志。恢复只按记录操作。其他工具同时调整策略、系统终止两个守护进程或 Root 权限丢失时可能需要[手动恢复](client/android/README.md)。未经验证不应在唯一可联网设备上开启接管。
- 输入有帧长、队列及连接限制，排队的 UDP 载荷共享进程内 16 MiB 配额。该配额不覆盖活动缓冲区、QUIC 窗口、各连接 FEC 状态及内核套接字。512 MiB 服务器先从较低的并发上限开始，再根据进程 RSS 和队列丢包调整。该规格尚未完成压力验收。

## 依赖与复查

RustSec 记录库快照 `55fbfd28e673c42dbf029e5ad0271f8b8c68d22f`。首次发现 RUSTSEC-2026-0712 后，已把 maxminddb 从 0.27 系列升级到 0.31.0 并修改解码逻辑。0.2.0 将纠删库改为 reed-solomon-turbo 0.1.2，去除引入 [RUSTSEC-2026-0253](https://rustsec.org/advisories/RUSTSEC-2026-0253.html) 的 lru 0.7.8。离线复查覆盖 261 个依赖，已知漏洞和警告均为 0，未设置忽略项。使用完整 k、p 范围的兼容向量和独立解码测试核对线路格式。该库会缓存恢复矩阵，Lyris 限制每实例的擦除模式数，矩阵运算单线程执行。

VPN 模式由系统发放授权，使用同 UID、0600 的 Unix 套接字传递一个非阻塞 TUN 文件描述符，关闭混合代理与独立 DNS 监听，排除自身 UID。应用授权失效、内核退出或断开连接会结束 VPN。Root 会话独立于界面进程，升级和卸载前务必先停止服务。恢复方式见 [守护进程说明](docs/daemon.md)。离线规则仅在校验编译期固定的 SHA-256 后参与决策。RustSec 检查不涵盖 Android 依赖、系统工具或未知缺陷。

```sh
cargo tree --locked -i reed-solomon-turbo
cargo audit
python3 scripts/sbom.py > dependencies.cdx.json
```

## English summary

This is an internal review of a test build. No independent audit or production sign-off has taken place. Report issues privately to the owner with a redacted reproducer. Never include real credentials, URI exports, destination lists or packet captures in public reports.

Forwarding requires TLS 1.3 mutual authentication, the expected ALPN and authorization by leaf fingerprint. No early data is accepted. The separate enrollment service uses a 256-bit single-use token and an atomic claim. The server creates each device key. Treat the pending grant and every device export as a private key. Never restore consumed grants. Keep the issuer offline, restrict file access and rotate leaves before the default 365-day expiry. A failed reload retains old permissions. Removing an account, changing the CA or changing the rate limit terminates sessions. Android Keystore protects configuration at rest. Runtime keys are accessible to the app, core and sufficiently privileged software.

Trust each relay and protect end-to-end application content independently. Local SOCKS/HTTP and resolver ports are unauthenticated in local mode. Transparent mode disables these ports. Local control checks peer UID. Status responses include live destinations. System resolver use, local bootstrap, explicit bypass rules and encrypted DNS can change query visibility. Restrict the server's egress at the network layer as well. The default address guard cannot classify every internally routed public address or custom NAT64 prefix.

The guard installs owned chains and policy routes under a machine-wide lock, records the boot generation and verifies peer identity. Its failure policy restores normal connectivity. It provides no persistent kill switch. Simultaneous supervisor loss, revoked Root or competing rule managers may require manual cleanup. UID checks based on connection tables are subject to races. Real Android compatibility and energy use remain open. The 16 MiB application queue budget excludes live buffers, FEC states, QUIC windows and kernel memory.

The pinned RustSec rescan found zero known vulnerabilities and zero warnings for 261 dependencies. No ignores were configured. Version 0.2 replaces the erasure backend and removes the affected transitive lru 0.7.8. Decoder work and recovery-plan diversity are bounded. This check does not cover unknown defects, Android libraries, system components or build tools.

The VPN hands a single nonblocking descriptor to a same-UID peer through a private Unix socket. The VPN excludes the core itself and disables local proxy listeners. Root supervision can outlive the app. Stop it before updating or uninstalling. The offline data package must match two digests pinned at build time. See [recovery](docs/daemon.en.md).

## HTTPS and Android Root in 0.3.2

An HTTPS listener needs its own domain and a trusted TLS certificate. Do not put a TLS terminator, shared connection pool or CDN in front. Device authorization is bound to one outer connection using an exporter and an inner authenticated handshake. Website operators should limit access to private keys and renewal tooling. Recheck externally served certificates after every rotation. The protocol provides no guarantee against classification. See [wire details](docs/https.en.md).

Tethering extends proxy use to other devices. Enable only on trusted downstream networks. BPF attachment and cleanup depend on vendor kernel and SELinux policy. The optional standalone GPLv3 helper runs privileged. Its pinned source, build instructions and license are bundled with the APK. Verify the release signature before granting Root. Use VPN until your device has passed recovery testing.
