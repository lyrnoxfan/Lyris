# 配置文件、CLI 与本地控制

[HTTPS 入口、注册开关、证书续期与 h2、h3、https 配置](https.md)

[English](config.en.md) · [部署](deploy.md) · [DNS](dns.md) · [路由](routing.md) · [传输预设](fec.md) · [JSON Schema 与无凭据示例](../configs/README.md)

Lyris 使用 UTF-8 JSON。服务端、客户端、独立节点和用户表是不同类型。核心配置拒绝未知字段，单个配置文件最多 1 MiB。使用普通文件并设置为 0600，读取器会拒绝组或其他用户有权限的文件。路径相对于**进程工作目录**解析。命令使用 `-` 读取标准输入时，文件权限由输入提供者负责，客户端不能从标准输入热重载。日志写入标准错误，默认过滤器为 `lyris=info`，可用 `RUST_LOG=lyris=warn` 调整。

## 本机验证与目录隔离

以下示例使用 PATH 中的 `lyris` 和一个全新的私有目录，无需 Root。在同一个 shell 中依次执行。所有监听器仅绑定回环，示例保留对私网目标的默认限制。已有同端口服务时，先选用其他未占用端口。

```sh
set -eu
umask 077
work=$(mktemp -d "$HOME/lyris-local.XXXXXXXX")
cd "$work"
mkdir -m 0700 runtime runtime/invites device
lyris init --dir authority --listen 127.0.0.1:4433 \
  --addr 127.0.0.1:4433 --server-name localhost
lyris users add phone --dir authority
install -m 0600 authority/server.json authority/users.json runtime/
install -m 0600 authority/phone.json device/client.json
(cd runtime && lyris check server.json --server)
(cd device && lyris check client.json)
(cd runtime && exec lyris server server.json) &
server_pid=$!
```

看到 `server ready` 后启动客户端。等待 `client ready`，再查询控制套接字。

```sh
(cd device && exec lyris client client.json) &
client_pid=$!
for attempt in 1 2 3 4 5; do
  if [ -S device/control.sock ]; then break; fi
  kill -0 "$client_pid"
  sleep 1
done
lyris status device/control.sock
lyris route device/client.json example.org 443 tcp --inbound socks5
lyris dns device/client.json localhost
```

| 目录 | 管理权限及内容 |
| --- | --- |
| `authority/` | 仅签发管理员可读。包含离线 CA 私钥 `issuer.json`、用户表、配置原件和新生成的客户端凭据。备份时加密。 |
| `runtime/` | 服务账号仅需读取 `server.json` 与 `users.json`，邀请启用时对 `invites/` 有读写权限。不要复制签发私钥或其他用户的配置。 |
| `device/` | 仅对应设备用户可访问。保存客户端配置、控制套接字与可选的规则文件。状态输出会包含活动目标，按私密数据处理。 |

在生产环境使用不同账号或机器隔离这些职责。示例中的文件权限防止其他系统用户读取，同一账号仍可访问全部目录。回环 SOCKS/HTTP 入口不做用户认证，多用户机器应限制本地访问。使用不同客户端实例时为每个实例分配不同端口和控制路径。

## 字段参考

### 客户端

| 字段 | 默认值 | 约束与作用 |
| --- | --- | --- |
| `listen` | `127.0.0.1:1080` | 数字回环地址。混合入口接受 SOCKS5 CONNECT、UDP ASSOCIATE、HTTP/1.x CONNECT 和绝对 HTTP URL。明文 HTTP 升级或分块请求需要使用 CONNECT。 |
| `dns_listen` | 关闭 | 可选数字回环地址，同时监听 TCP 和 UDP。生成的用户配置写入 `127.0.0.1:1053`。 |
| `control` | `control.sock` | 本地 Unix 流套接字路径，父目录必须存在。 |
| `nodes` | 空数组 | 全局代理和中国大陆直连模式需要至少一个节点。直连或下述本地规则可留空。数组顺序决定候选顺序，名称非空且唯一。 |
| `mode`、`rules` | `proxy`、空数组 | 支持 `direct`、`proxy`（别名 `global`）、`rule`（别名 `rules`）和 `mainland`。后两者按自定义规则首条命中，`mainland` 再按离线大陆表判断。详见[路由](routing.md)。 |
| `upstreams` | 空对象 | 名称到 `socks5://127.0.0.1:1081` 或 `http://127.0.0.1:8080` 形式地址的映射。使用数字地址和端口，不含认证信息。HTTP 上游限 TCP。 |
| `dns` | 直连或无节点用系统，其余经出口 | 见 [DNS](dns.md)。默认系统路径超时为 3000 ms。使用隐式出口路径时默认超时为 15000 ms。节点自身地址的引导解析使用操作系统，使用数字地址可避免引导依赖。 |
| `max_connections` | 256 | 1 至 65536 的并发上限。更改后需要重启。低内存设备先保持默认值并观察资源。 |
| `preset`、`custom` | `auto`、未设置 | 与服务端共用的 QUIC 参数，见下文。 |
| `transparent`、`guard` | false、未设置 | 启用时需要独立的守护进程套接字路径。客户端只通过 guard 接收流量，关闭独立 mixed 和 DNS 监听器，避免本机应用绕过透明接管。仅设置布尔值不会安装转发规则。 |
| `packages` | 空对象 | 字符串形式 UID 到包名的映射，例如 `{"10234":"org.example.app"}`。 |

如果 `rule` 或 `rules` 模式不配置节点，所有规则的出站必须为 `direct` 或 `block`，末条必须为无条件的 `{"outbound":"block"}`，可附 `name`。[本机示例](../configs/loopback.json)只放行目标地址为 `127.0.0.1` 或 `::1` 的请求，并优先拒绝代理自身端口。没有节点时，DNS 不能引用 `lyris://` 出站。

### 节点和服务端

`nodes[]`、服务端的 `next`、`probe` 输入和 `enroll` 输出采用同一节点对象。必需字段为 `name`、`addr`、`server_name`、`ca`、`cert`、`key`。地址使用 `host:port`，IPv6 加方括号。TLS 始终验证 `server_name`。凭据是无填充 URL-safe Base64 编码的 DER 根证书、设备证书和设备 PKCS#8 私钥。不要手填密钥。节点及上游名称不能与 `proxy`、`direct`、`block` 或彼此重名。可选 `transport` 默认为 `quic`，也可选 `tcp` 或 `auto`。自动模式在 QUIC 路径超时时尝试 TLS/TCP，证书验证失败会拒绝连接。

| 服务端字段 | 说明 |
| --- | --- |
| `listen` | 必填，TCP 和 UDP 共用同一数字地址和端口。初始化命令的默认值为 `0.0.0.0:4433`。 |
| `ca`、`cert`、`key` | 必填。服务器使用自己的证书和私钥，CA 用来验证客户端身份。 |
| `users` | 必填。指向用户名到客户端证书 SHA-256 摘要的 JSON 对象，初始化为 `users.json`。空表不接受任何用户。 |
| `invites` | 可选，初始化时为 `invites`。省略或设 null 可关闭邀请兑换。 |
| `next` | 可选，配置完整的下一跳节点。中继使用出口为其单独签发的客户端凭据。TCP、UDP 与 DNS 一起转至下一跳。避免重复节点和闭环，请求跳数受限。 |
| `allow_private` | 默认 false。限制本地、私网、文档保留和云元数据地址。仅在隔离实验中有明确需求时使用初始化参数 `--allow-private`。 |
| `dns` | 默认系统解析。出口使用真实地址，不接受 FakeIP 或 `lyris://` DNS 上游。 |
| `max_connections` | 默认 256，范围 1 至 65536。改变监听端点或该限制需要重启。 |
| `bytes_per_second` | 默认 0 表示不限制。非零值按账号、双向共享，控制代理有效载荷的节奏。线路实际使用量还包括传输头、重传和冗余。 |
| `preset`、`custom` | 与客户端字段相同，分别控制本端发送和窗口参数。 |

预设可用 `auto`、`balanced`、`performance`、`low_latency`、`weak_network`、`power_saving` 和 `custom`。仅最后一种要求 `custom` 对象，其余预设禁止同时提供。以下是可合入任一端配置的片段，范围、冗余预算和边界详见 [FEC](fec.md)。

```json
{
  "preset":"custom",
  "custom":{
    "mode":"adaptive","cc":"cubic",
    "data_shards":8,"parity_shards":2,"max_extra_percent":30,
    "window_mib":8,"keepalive_secs":20,"datagram_buffer_kib":256
  }
}
```

## 邀请、导出和管理

以下流程沿用上面的**全新本地目录**。在没有其他待处理邀请的前提下创建一个新用户。用户名长度 1 至 64，允许 ASCII 字母、数字、下划线和短横线。避免保留出站名及与现有管理文件冲突的名称。

```sh
lyris users list --dir authority
lyris users invite tablet --dir authority > device/tablet.invite
set -- authority/invites/*
test "$#" -eq 1
test -f "$1"
mv -- "$1" runtime/invites/
install -m 0600 authority/users.json runtime/users.new
mv runtime/users.new runtime/users.json
kill -HUP "$server_pid"
```

确认日志显示配置已接受，在签发后十分钟内单次兑换。部署到其他设备时通过安全渠道传送 URI。不要把 URI 放进命令行、历史记录或公共日志。无法重复使用已兑换授权。

```sh
lyris enroll - < device/tablet.invite > device/tablet.node.json
lyris probe device/tablet.node.json
lyris node device/client.json --qr device/phone.svg
```

`probe` 使用独立节点文件建立认证连接，`rtt_ms` 是本次连接与握手的总耗时。`enroll` 的输出可作为客户端 `nodes` 数组的一项。对只有一个节点的完整客户端文件，`lyris node FILE` 输出 `lyris://v1/` URI，`--qr` 改为生成新的私有 SVG。URI 和二维码均包含设备私钥，与一次性 `lyris://enroll/` 授权分开保管。

`lyris users rotate phone --dir authority` 生成带随机后缀的新配置，`lyris users revoke phone --dir authority` 删除授权。每次变更后同步用户表并重载运行端。服务端 HUP 请求重载，USR1 输出统计，TERM 或 Ctrl+C 退出。用 `lyris --help` 和 `lyris COMMAND --help` 查看当前版本语法。

需要扫码时，可改用 `lyris users invite alice --dir authority --qr invite.svg` 创建新的私密 SVG，标准输出不含邀请令牌。该命令创建新授权，仍需同步对应的邀请文件与用户表。二维码只供目标设备使用，兑换或过期后妥善销毁。

### 续签服务端证书

在签发端的私有工作目录中运行。保持 `authority/server.json` 的配置与生产一致，尤其注意中继、带宽和私网限制。以下检查在签发目录中执行，以便找到相对路径 `users.json`。

```sh
lyris renew-server --dir authority --out server-new.json
(cd authority && lyris check ../server-new.json --server)
```

命令使用原 CA 为原服务名签发新证书和私钥，证书在签发后 365 天到期。其他配置继承自 `authority/server.json`。若输出已存在则失败。核对后安全传输至运行目录，以私有权限原子替换配置并发送 HUP，确认新握手成功。仅在运行目录做过的更改不会自动并入。签发私钥留在签发端。

## 本地控制 API

客户端使用 0600 的 Unix 流套接字，双方检查对端 UID。每次连接只发送一个以换行结束的命令，读取单个 JSON 响应至 EOF。请求上限 64 字节。错误响应包含 `error`。CLI 的 `lyris COMMAND device/control.sock` 封装相同协议。

| 命令 | 响应和限制 |
| --- | --- |
| `status` | 返回 `version`、`rss_kib`、累计 `cpu_ms`、运行秒数 `uptime`、字节计数 `tx` 与 `rx`、`active`、`rtt_ms`、`lost_packets`、`recovered`、`transparent` 和最多 512 条 `connections`。尚无传输样本时不要把 0 当作测得延迟。 |
| `network` | 触发网络代次更新及连接检查。接受请求不表示迁移成功。 |
| `reload` | 从原配置路径重新加载。监听器、控制路径、接管方式或并发上限变化需要重启。透明模式下，新增首条依赖 UID 的匹配条件或删除最后一条时也需要重启。旧连接可能继续使用原配置。 |
| `stop` | 请求客户端退出。成功返回 `{"ok":true}`。 |

`status` 中的 `active` 是已跟踪流量会话总数，`connections` 展示至多 512 条。每项包含 `id`、`target`、`network`、`outbound`、`peer`、`rule`、`uid`、`inbound`、`tx`、`rx` 和 `age_ms`。未选定具体节点或没有规则与 UID 时对应值可为 null。`target` 含实际目的地址，不要直接发布状态输出。

`send_drops` 统计 QUIC 数据报发送等待超时，`queue_drops` 统计本地有界队列拒收的数据报。`lost_packets` 由 QUIC 路径统计采样，`recovered` 统计 FEC 解码恢复的源分片。单位不同，不能用两者直接相除作为恢复率。

在有授权和独立恢复方式的设备上，Android 使用 [独立守护](daemon.md) 启动 `lyris daemon ABSOLUTE_GUARD_SOCKET APP_UID`，通过标准输入接收配置。默认接管本机应用，排除 Root 与 Lyris 自身。`--lan` 允许局域网绕行。已有 CLI 集成可继续使用 `lyris guard ABSOLUTE_SOCKET APP_UID` 对接单独启动的内核，兼容原有 UID 参数。Android 要求双栈。紧急恢复使用同一二进制的 `lyris recover APP_UID`，以 Root 身份执行，只清理对应 UID 的托管规则。测试机以外不要手工试装系统规则。

结束本机示例时在原 shell 中停止两端，保管或销毁本次生成的私密目录。

```sh
lyris stop device/control.sock
wait "$client_pid"
kill -TERM "$server_pid"
wait "$server_pid"
```

`status` 的 `queue_drops` 是内核在 QUIC 接收或本地 SOCKS 入队时因队列限制而丢弃的数据报数，`send_drops` 是等待 QUIC 发送缓冲超时的计数。它们都与路径丢包不同。Root 进程内部队列不计入客户端计数。字节数表示在该端接受转交的载荷，不能证明对方已收到每一个 UDP 数据报。改变服务端 `bytes_per_second` 会重置当前连接，防止新旧流同时占用两份账户预算。
