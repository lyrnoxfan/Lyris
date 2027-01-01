# Lyris 架构 · Architecture

[中文协议](docs/protocol.md) · [Protocol](docs/protocol.en.md) · [Security](SECURITY.md) · [Configuration](docs/config.en.md)

```mermaid
flowchart LR
  A[Device apps] -->|SOCKS5 / HTTP| C
  A -->|system VPN| V[Android TUN]
  V -->|SCM_RIGHTS + userspace TCP and UDP| C
  A -->|OUTPUT + policy routing| G[Root guard]
  G -->|bpf2socks cgroup hook, token route, Unix socket| C[Client core]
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

1. 客户端创建私有 Unix 套接字。Root 守护进程检查 UID、对端凭据和隧道接口冲突，选择空闲路由标记并写入 IPv6 token 策略路由，随后启动独立的 bpf2socks 子进程。Root 模式只保留 bpf2socks，不支持 TPROXY、Root TUN 或网络共享。
2. 只在 Root 拥有的目录写入类型化计划。Android 用 `/data/adb/lyris`，Linux 用 `/run/lyris`。每次会话有随机链名与代号，先落盘再启动监护。只在所有地址族完成 PREROUTING 和策略路由后，为本地 OUTPUT 挂接规则。Root 与应用 UID、回环和部分特殊地址绕开接管。热点转发不在范围内。
3. bpf2socks 通过 cgroup/socket eBPF 在回环 token 地址上保留原目的和内核 UID，桥接进程以 PROXY v2 + TLV `0xe0` 认证并交给核心。`guard.sock` 接受 kind 1（旧健康通道）、2（原目的、UID 与数据流）和 5（扩展健康通道）。53 端口进入 DNS。UID 来自 eBPF，不扫描 `/proc`。内核不支持 cgroup/BPF 时启动失败并回滚，不切换其他实现。
   - 扩展健康通道的就绪字节为 3，网络变更为 4。0.4.5 起的报告为 34 字节，依次为事件 7、IPv6 标志、四个大端 `u64`（队列丢包、流拒绝、自环拦截、UDP DNS 回包发送）。核心仍接受缺少最后一项的 26 字节事件 6。请一起升级本机守护与核心。
    - 单流 `Reply.code`：0 成功、2 配额/跳数限制、3 通用目标失败（旧版本唯一目标失败码）、4 出口 DNS 解析失败、5 出口地址策略拒绝、6 出口连接超时、7 目标端口主动拒绝。所有非 0 值都只拒绝当前流并关闭该流写半部，不淘汰 H2/HTTPS 会话；旧客户端把 4–7 当作普通逐流拒绝，新客户端收到旧服务端的 3 仍归入 `root_tcp_refused`。跨跳时透传下一跳的 2–7。TCP/UDP 请求结构未变，无需同步升级协议帧。
   - TCP `connect_tcp` 与出口 TCP/UDP 目标拨号共用 8 秒内部预算（`DIAL_BUDGET`），先于客户端 HTTPS 流 9 秒预算和 `SETUP` 10 秒到期，保证出口先返回明确单流结果而不被上层取消半截连接。
   - 核心按会话累计 `root_dns_sent` 增量，桥接有变更时每秒最多上报一次。旧守护或首次上报前读数可能为零，断开前未上报部分可能漏计。此计数只确认内核接受了发往本机 C 中继的完整数据报，应用收包仍需另行验证。
4. 正常停止、控制连接断开或安装失败触发精确回退。监护进程通过管道 EOF 识别主进程退出，使用锁和代号核对残留计划。清理失败时保留记录。紧急恢复参见 [Android 指南](client/android/README.md)。守护与监护同时被系统终止时，可能仍需手动恢复。不会改写 SELinux，也不会清空系统防火墙。

## English implementation notes

The Rust executable provides independent client, relay, exit, credential, diagnostics and privileged recovery commands. The Kotlin client runs the same executable under the application UID with a private stdin configuration. The native process owns the network connections. The UI communicates over authenticated local Unix sockets. A separate Root process handles only privileged sockets, rule ownership, recovery and forwarding to that socket.

1. `inbound.rs` reads only the CONNECT header before handing off the stream. SOCKS UDP is tied to its control connection and source. `client.rs` resolves FakeIP leases before evaluating the immutable ordered router. The DNS path is independent. Unknown leases and exhausted proxy candidates fail closed. Policy and actual peer are reported separately.
2. `tunnel.rs` multiplexes operations over one QUIC connection per peer. Each UDP flow has a bounded queue and a lifetime stream. FEC only protects DATAGRAM. TCP compatibility uses one TLS connection per operation. A network event clears resolver caches and tries a QUIC rebind and HELLO before invalidating a failed connection. Interrupted application bytes are never replayed.
3. `server.rs` enforces identity, session, flow and payload limits. The exit resolves and checks numeric destinations before dialing. Relays authenticate independently at the configured next server. New QUIC streams use the current generation. Removing an identity, changing the rate limit or replacing the CA disconnects all sessions. Reload preserves client concurrency limits and compatible FakeIP leases. Changing listeners or connection limits requires a restart.
4. The guard verifies peer UIDs, checks tunnel conflicts, allocates a mark/table, records a typed plan, installs the IPv6 token policy route and launches the standalone bpf2socks helper. Application traffic is rewritten by cgroup/socket eBPF to the token range. The helper authenticates flow metadata (destination + kernel UID) and hands it to the core over `guard.sock`; port 53 enters DNS. Unsupported cgroup/BPF setups fail closed with no alternative driver.
5. The guard rolls back on setup errors, exit or control disconnect. A pipe watcher uses a generation check and lock to recover after unexpected exit. A failed cleanup keeps the journal. Emergency recovery may be required if both privileged processes die. No global firewall flush or SELinux modification is needed.


## 0.2 进程与链路 · Processes and paths

[独立守护](docs/daemon.md)启动后不要求主界面或 Android 前台服务持续存活。非特权子进程使用应用 UID，Root 侧负责规则、套接字、网络通知与回收。自有进程豁免与 Unix 身份验证始终保留。VPN 使用单独的 VpnService 生命周期，FD 只通过同 UID 套接字交付。Android 不再请求已安装应用列表。

The [detached supervisor](docs/daemon.en.md) and Android VPN have distinct lifetimes. Both transfer connections to the same Rust routing, DNS and proxy layer. UDP queues share a process-wide budget. Offline mainland classification is optional, and unknown destinations use the proxy. A [client-managed chain](docs/protocol.en.md) nests mutually authenticated TLS streams. Default proxied DNS follows the selected chain and named paths remain explicit.
