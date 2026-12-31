# DNS 配置与排查

[English](dns.en.md) · [路由](routing.md)

普通客户端可用 `dns_listen` 设置回环地址，同时提供 UDP 和 TCP，例如 `127.0.0.1:1053`。透明模式关闭独立监听，通过 Root 辅助进程将普通 53 端口查询送到同一引擎。省略整个 `dns` 字段时，代理客户端通过已认证的 Lyris 流送往出口，直连、无节点规则模式与出口服务器用系统解析。`mainland` 模式默认通过隧道解析，包括需要直连的域名。中继继续传递查询。以下配置片段放进已有节点的客户端 JSON。

```json
{
  "dns_listen": "127.0.0.1:1053",
  "dns": {
    "servers": [
      {"tag":"exit","address":"lyris://proxy"},
      {"tag":"lan","address":"system"}
    ],
    "default":["exit"],
    "strategy":"auto",
    "cache_capacity":512,
    "timeout_ms":15000,
    "fake_ip":{"capacity":8192,"ttl":60,"grace":300},
    "rules":[
      {"suffix":"home.arpa","servers":["lan"],"fake_ip":false}
    ]
  }
}
```

这样仅 `home.arpa` 及其子域名使用本地解析。这里的局域网例外会向本地 DNS 公开对应查询，应用连接是否直连仍取决于路由规则。希望所有查询都走出口时，移除例外。自定义配置建议明确写出服务器及默认路径。

## 上游与路径

| address 示例 | 行为 |
| --- | --- |
| `lyris://proxy` | 沿客户端的候选节点顺序发请求。指定特定节点可改成 `lyris://节点名称`。 |
| `system` | Linux 读取 `/etc/resolv.conf` 中最多三个数字地址，逐个用 UDP 查询，遇到 TC 重试 TCP。localhost、无有效服务器或 Android 走系统 getaddrinfo，只提供 A 和 AAAA，合成 TTL 为 0。 |
| `udp://192.0.2.1:53` | 本机直连 UDP，截断或发送失败时在原地址和端口重试 TCP。等待超时预算的三分之一（最多 500 毫秒）仍未收到应答时，并行尝试同一服务器的 TCP，保留迟到的有效 UDP 应答，总时限不变。 |
| `tcp://[2001:db8::1]:53` | 本机直连，采用两字节长度前缀。 |
| `tls://resolver.example:853` | 本机直连 DoT，验证 TLS 1.3 和 URL 中的主机身份。 |
| `https://resolver.example/dns-query` | 本机直连 DoH POST，禁用重定向与系统 HTTP 代理，检查状态、媒体类型和长度。 |

表中的文档地址和域名要替换成实际授权的解析器。明文 DNS 使用数字地址。DoT、DoH 若用域名，必须同时在同一对象中设置数字 `bootstrap`，例如 `{"tag":"office","address":"tls://resolver.example","bootstrap":"192.0.2.1"}`。TLS 默认使用 WebPKI 根库。可用 `ca_pem` 替换为单个私有根的 PEM 文本，仍验证主机名。希望让出口使用 DoH 时，在出口配置 HTTPS 解析器并让客户端选 `lyris://proxy`。

按书写顺序匹配第一个域名后缀，忽略 ASCII 大小写和末尾根点，以标签边界匹配。国际化域名用 ASCII A-label。规则省略 `servers` 时继承默认组，省略 `default` 时仅使用第一台服务器。组内最多八台，超时、证书拒绝、SERVFAIL、问题或事务 ID 不符时按顺序切换。有效 NXDOMAIN 与空成功响应结束查询。所有候选失败返回 SERVFAIL。跨信任域的备用服务器会看到对应查询。

`strategy` 支持 `auto`、`ipv4_first`、`ipv6_first`、`ipv4_only`、`ipv6_only`。自动模式并行请求 A 和 AAAA，首个成功结果优先，另一个地址族最多再等 75 ms。优先策略并行查询后排序。直接拨号会去除同族重复地址，首选族结果较多时保留另一族候选，避免八个拨号位置全部被同一族占用。单栈策略对另一地址族的 DNS 查询返回空成功响应。直接传入的数字地址不经过地址族偏好。单次上游超时范围 50 至 30000 ms。代理客户端省略上游列表时使用隧道，默认超时或恰好为 3000 ms 时使用 15000 ms。显式服务器列表、直连和系统解析的默认值为 3000 ms。调用方还可能有更短的总超时。

## 缓存、地址与隐私

- 缓存上限 8192 条，0 表示关闭。超过 8192 字节的响应不入缓存。条目按查询名、类型、RD、CD、DO、原始 DNS 路由和网络代次隔离，复用时恢复调用方 ID 并减去经过的 TTL。正缓存服从最短记录 TTL，最长一天。否定缓存取 SOA TTL、SOA MINIMUM 和一小时的较小值。切网丢弃旧缓存与 DoH 连接池，并通知旧代次的在途 DNS 请求停止等待。诊断接口 `Dns::associations` 可返回缓存中与 IP 直接关联的域名，多个域名可共用一个地址。
- 相同查询合并一次完整的上游尝试序列，包括禁用缓存、TTL 为零或查询失败时。没有后续缓存资格的应答只在同时等待的请求间共享。引擎限制同时等待的请求为 256 个，缓存命中不占用这个配额。
- 内核拨号遇到需要额外查询的 CNAME 链时，沿用最初域名的 DNS 组，避免别名意外切到系统解析。应用自己发起的独立别名请求会单独匹配规则。切网前已发出的包无法撤回，系统解析器自身可能继续其内部工作。
- 省略 `fake_ip` 即使用真实地址。仅在接管 DNS 和对应用连接使用同一客户端时启用 FakeIP。A、AAAA 的映射在应答前写入同一把锁保护的双向表，HTTPS 与 SVCB 返回空应答，防止地址提示绕开映射。其他记录走配置的服务器。保留 `198.18.0.0/15` 与 `2001:2::/48`，拒绝未知、过期的池内地址。保留池的反向地址查询在本机返回空成功，外部真实应答中的池内 A 或 AAAA 地址会使该应答无效，以免地址碰撞。反查后再按域名路由，直连拨号另取真实地址。
- 容量 1 至 65536，TTL 1 至 3600 秒，宽限期 30 至 86400 秒。相同查询或反查延长租约，容量满时返回 SERVFAIL。网络变化与池参数相同的热重载保留映射。进程重启后映射丢失，客户端或浏览器可能仍持有旧地址。恢复时先停用合成解析，刷新应用 DNS 缓存并重新建立连接，勿清空系统防火墙。
- 每个上游请求只含一个 IN 问题，剥离 ECS、Cookie 等附加选项，仅保留 DO 意图。引擎没有本地 DNSSEC 验证，清除 AD 标志。FakeIP 合成应答与严格 DNSSEC 验证不兼容。
- 不要把系统解析器或 bootstrap 指回接管端口。启动校验可阻止显式指回监听器的配置，外部 DNS 转发器、策略路由和 Android netd 中的间接自环仍需检查。Android Private DNS 和应用内置 DoH 会使用加密通道，普通 53 端口接管看不到其中的域名。保持系统的证书与隐私设置。

## 验证

```sh
lyris check client.json
lyris route client.json www.example.org 443 tcp
lyris dns client.json www.example.org
dig @127.0.0.1 -p 1053 www.example.org A
dig @127.0.0.1 -p 1053 www.example.org AAAA +tcp
```

`route` 输出静态候选路径，`dns` 测试真实地址解析。最后两条需要正在运行的监听器。遇到首次 HTTPS 失败时，比较冷缓存与热缓存、A 与 AAAA、TCP 与 UDP 53 端口、FakeIP 开关及网络切换前后的结果。记录响应码、TTL、映射、出站和连接时序。单一错误码不足以确定根因。
