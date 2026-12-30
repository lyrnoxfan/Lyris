# Lyris 架构 · Architecture

[中文协议](docs/protocol.md) · [Protocol](docs/protocol.en.md) · [Security](SECURITY.md) · [Configuration](docs/config.en.md)

```mermaid
flowchart LR
  A[Device apps] -->|SOCKS5 / HTTP| C
  A -->|system VPN| V[Android TUN]
  V -->|SCM_RIGHTS + userspace TCP and UDP| C
  A -->|OUTPUT + policy routing| G[Root guard]
  G -->|TPROXY, original address, Unix socket| C[Client core]
  G -->|detached supervision| C
  UI[Android UI / CLI] -->|same-UID control socket| C
  C --> D[DNS and FakeIP leases]
  C --> R[Ordered rules]
  R -->|mainland| M[Offline data]
  M -->|CN| O
  M -->|other or unknown| P
  R --> B[Block]
  R --> O[Direct / HTTP / SOCKS5]
  R --> P[Peer pool]
  D -->|lyris resolver| P
  P -->|mTLS, QUIC or TCP| S[Relay or exit]
  S -->|optional separate mTLS identity| X[Exit]
  X --> Z[Destination]
  S -->|exit policy| Z
  O --> Z
```

## 数据路径

内核是一个 Rust 二进制，子命令分别承担签发、代理、透明接管与恢复。Linux 与 Android 共用传输、身份、DNS、路由和策略实现。Kotlin 客户端只负责配置、操作系统回调与呈现。构建无需其他代理程序。参考项目与库的取舍见[调研记录](docs/research.md)。

| 职责 | 代码和约束 |
| --- | --- |
| 入站 | `src/inbound.rs` 在回环端口识别 SOCKS5 和 HTTP。CONNECT 只读取头部，保留后续 TLS 字节。UDP ASSOCIATE 绑定控制连接、来源及有限数量的目标。 |
| 配置和诊断 | `src/config.rs` 严格解析 JSON，`src/client.rs` 在替换配置前构造路由、DNS 和节点。管理命令使用 Unix 流套接字。统计记录规则、逻辑出站、实际节点、UID、方向字节数及连接时长。 |
| 解析和路由 | `src/dns.rs` 及其子模块维护 TTL、上游校验和地址租约。FakeIP 必须先恢复为域名，未知租约拒绝。路由按顺序匹配，规则缺省走代理，DNS 另选路径。规则编译在配置加载时完成。 |
| 传输 | `src/wire.rs` 限定消息格式，`src/tunnel.rs` 为每个节点维护一个复用的 QUIC 连接和有界数据报队列。可靠流交给 QUIC，只有数据报进入 `src/fec` 编解码器。TCP 兼容传输为每次操作单独建立 TLS。 |
| 服务 | `src/server.rs` 按证书摘要授权。限制连接、并发操作和每用户载荷速率。出口先查地址再校验，再按已经检查的数值地址连接。中继使用管理员指定的 next，无任意下一跳指令。 |
| 生命周期 | 每次重载先完整校验，新连接使用新代，旧操作可继续。客户端保留相同配置的 FakeIP 租约和并发信号量。服务端的新 QUIC 流按当前权限和出口处理。移除账户、调整限速或更换 CA 会中止所有当前会话。改变监听地址或连接上限需重启。 |
| 系统接管 | `src/guard.rs` 与 `src/guard/` 管理套接字、规则及监护。普通内核做业务解析，Root 不接收客户端传来的 shell 命令。Android 在应用 UID 下从只读原生库路径运行内核，通过标准输入送入运行配置。 |

节点优先按数组顺序尝试，指定节点的规则只尝试该节点。连接异常时允许后续操作重新建立，已发送的 TCP 负载不重放。客户端收到换网事件后清除解析缓存，尝试重新绑定 QUIC 端点并用 HELLO 校验路径，失败后丢弃原连接。连接跨 Wi-Fi 与蜂窝网络的存活率仍需真机测量。

## Transparent interception and recovery / 透明接管与恢复

1. 客户端创建私有 Unix 套接字。Root 守护进程检查 UID、对端凭据和地址族能力，先绑定透明 TCP 与 UDP 套接字，再检查 mangle 表、策略规则、路由和常见隧道接口。Android 要求双栈。无空闲标记或已发现 TPROXY 冲突时拒绝启动。
2. 只在 Root 拥有的目录写入类型化计划。Android 用 `/data/adb/lyris`，Linux 用 `/run/lyris`。每次会话有随机链名与代号，先落盘再启动监护。只在所有地址族完成 PREROUTING 和策略路由后，为本地 OUTPUT 挂接规则。Root 与应用 UID、回环和部分特殊地址绕开接管。热点转发不在范围内。
3. TCP 从已接收套接字获取原始目的，UDP 读取原始目的辅助消息并使用绑定该源地址的透明套接字回包。守护进程将目的、可能取得的 UID 和数据通过 Unix 流交给客户端。53 端口进入 DNS。依赖应用身份的透明规则无法识别 UID 时拒绝。应用 UID 核对依赖内核可见的连接表，存在共享 UID、受限访问及竞态。
4. 正常停止、控制连接断开或安装失败触发精确回退。监护进程通过管道 EOF 识别主进程退出，使用锁和代号核对残留计划。清理失败时保留记录。紧急恢复参见 [Android 指南](client/android/README.md)。守护与监护同时被系统终止时，可能仍需手动恢复。不会改写 SELinux，也不会清空系统防火墙。

## English implementation notes

The Rust executable provides independent client, relay, exit, credential, diagnostics and privileged recovery commands. The Kotlin client runs the same executable under the application UID with a private stdin configuration. The native process owns the network connections. The UI communicates over authenticated local Unix sockets. A separate Root process handles only privileged sockets, rule ownership, recovery and forwarding to that socket.

1. `inbound.rs` reads only the CONNECT header before handing off the stream. SOCKS UDP is tied to its control connection and source. `client.rs` resolves FakeIP leases before evaluating the immutable ordered router. The DNS path is independent. Unknown leases and exhausted proxy candidates fail closed. Policy and actual peer are reported separately.
2. `tunnel.rs` multiplexes operations over one QUIC connection per peer. Each UDP flow has a bounded queue and a lifetime stream. FEC only protects DATAGRAM. TCP compatibility uses one TLS connection per operation. A network event clears resolver caches and tries a QUIC rebind and HELLO before invalidating a failed connection. Interrupted application bytes are never replayed.
3. `server.rs` enforces identity, session, flow and payload limits. The exit resolves and checks numeric destinations before dialing. Relays authenticate independently at the configured next server. New QUIC streams use the current generation. Removing an identity, changing the rate limit or replacing the CA disconnects all sessions. Reload preserves client concurrency limits and compatible FakeIP leases. Changing listeners or connection limits requires a restart.
4. The guard checks both peer UIDs, binds sockets, looks for conflicting routes and mangle rules, and records a typed plan before installation. Android requires IPv4 and IPv6. A marked local packet is policy-routed to loopback and intercepted in PREROUTING. Root, core UID, loopback and selected special ranges are excluded. TCP uses the accepted socket address. UDP uses original-destination ancillary data and a transparent reply socket. Application attribution uses kernel connection tables on a best-effort basis. UID-dependent transparent policy rejects unknown identities. Port 53 uses the local resolver. Forwarded hotspot clients are outside this path.
5. The guard rolls back on setup errors, exit or control disconnect. A pipe watcher uses a generation check and lock to recover after unexpected exit. A failed cleanup keeps the journal. Emergency recovery may be required if both privileged processes die. No global firewall flush or SELinux modification is needed.


## 0.2 进程与链路 · Processes and paths

[独立守护](docs/daemon.md)启动后不要求主界面或 Android 前台服务持续存活。非特权子进程使用应用 UID，Root 侧负责规则、套接字、网络通知与回收。自有进程豁免与 Unix 身份验证始终保留。VPN 使用单独的 VpnService 生命周期，FD 只通过同 UID 套接字交付。Android 不再请求已安装应用列表。

The [detached supervisor](docs/daemon.en.md) and Android VPN have distinct lifetimes. Both transfer connections to the same Rust routing, DNS and proxy layer. UDP queues share a process-wide budget. Offline mainland classification is optional, and unknown destinations use the proxy. A [client-managed chain](docs/protocol.en.md) nests mutually authenticated TLS streams. Default proxied DNS follows the selected chain and named paths remain explicit.
