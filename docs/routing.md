# 路由与连接诊断

[English](routing.en.md) · [DNS](dns.md)

`mode` 默认 `proxy`，也接受 `global`，两种值均强制代理。`direct` 强制直连。`rule` 或 `rules` 按配置数组的顺序首条命中生效，无匹配默认代理。以下片段应合并到已有节点的客户端配置中。

```json
{
  "mode":"rule",
  "packages":{"10234":"org.example.app"},
  "rules":[
    {"name":"deny","suffix":"invalid.test","outbound":"block"},
    {"name":"private addresses","lan":true,"outbound":"direct"},
    {"name":"local DNS zone","suffix":"home.arpa","outbound":"direct"},
    {"name":"work app","inbound":"tproxy","package":"org.example.app",
     "any":[{"port":[443,445]},{"port":8443}],"outbound":"proxy"}
  ]
}
```

- 每条顶层规则要求 `outbound`。可选 `proxy`、`direct`、`block`、已有 Lyris 节点名或 `upstreams` 名。代理连接失败时不会自动改用直连。普通 HTTP 上游只承载 TCP。用 `proxy` 时按已配置节点顺序尝试，指定节点名会固定候选。
- 条件之间为逻辑与，`all` 要求全部命中，非空 `any` 要求至少一项命中，`not` 对一条嵌套条件取反。嵌套条件没有出站。没有条件的顶层规则是兜底规则，应放在最后。使用应用白名单时可先按 UID 选代理，再用显式兜底直连。普通入站缺少 UID 时也会命中该兜底。若生效规则树包含 UID 或包名条件，Root 透明入站会拒绝无法识别属主的流量。需要防泄漏时用 `block` 兜底。
- 域名条件为 `domain`、`suffix`、`keyword`。使用 ASCII 或 IDNA A-label，忽略大小写与末尾根点，后缀按域名标签边界匹配。地址条件为 `ip`、`cidr`、`lan` 与 `geoip`。IPv4 映射地址及前缀长度至少 96 的 IPv4 映射 CIDR 会规范为 IPv4。`lan` 包括 RFC 1918、ULA、链路本地与回环。路由不会为匹配 IP 规则额外解析域名。FakeIP 还原域名后才开始匹配。
- `port` 为 1 至 65535 的数字或闭区间，`network` 为 `tcp` 或 `udp`。`inbound` 为 `socks5`、`http` 或 `tproxy`。普通调用中的 `protocol` 使用实际入站协议，不根据端口猜测 TLS。扩展接口 `Router::explain_with` 可另外提供已识别协议和前一跳出站标签 `via`。普通客户端首次路由没有前一跳，`via` 不会匹配。
- `uid` 使用实际 Android 用户号，`package` 使用客户端 `packages` 映射。替换示例 UID，安装、卸载、工作资料切换后重新核对。若无法识别 UID，正向应用条件不会命中。多个包共用 UID 时无法凭 UID 唯一识别应用。

## 中国大陆直连

在有节点的客户端配置中设置 `"mode":"mainland"`。自定义规则仍按数组顺序先匹配，显式阻断和分流优先。末尾若有无条件规则会覆盖内置分类。没有命中自定义规则时，域名匹配 `geosite:cn` 才直连，`geolocation-!cn` 的后缀、精确名称或正则排除项优先。字面 IP 用 `geoip:cn` 的大陆 BGP IPv4 和 IPv6 前缀判断。其余目标走代理。域名分类不发起本机 DNS 查询，不按解析后地址二次改道。代理模式的隐式 DNS 路径保持经出口，主机名形式的节点引导仍依赖系统解析。需要局域网直连时保留单独的 `lan` 规则。

离线文件位于进程工作目录下的 [rules/mainland/](../rules/mainland/README.md)。启用时读取 `domains.idx` 和 `networks.idx`，按编译期固定的 SHA-256 核验。任意文件缺失、损坏或版本不匹配时，未命中自定义规则的流量走代理，路由诊断显示 `mainland: data unavailable`。默认目录的表在一个进程中只加载一次。更新后需同时部署匹配的内核和数据，并重启进程。上游分类会随时间变化，也可能与网站实际部署位置不符。

使用现有节点配置执行 `lyris route client.json www.baidu.com 443 tcp`、`lyris route client.json google.cn 443 tcp` 和 `lyris route client.json 2400:3200::1 443 udp`。当前数据在没有自定义规则干预时依次命中直连、代理、直连。

## 本地数据文件

相对工作目录的 `rules/` 下可放已授权的数据文件。标签仅含字母、数字、下划线及短横线。配置加载时读取文件，拒绝符号链接、越界路径与未知字段。规则树深度上限 12，谓词总量上限 32768。资源文件需自行核实来源、校验值和分发许可。

| 条件 | 文件与格式 |
| --- | --- |
| `"geoip":"US"` | `rules/GeoIP.mmdb`，最多 64 MiB。比较 Country 或 City 库的 country.iso_code。 |
| `"geosite":"office"` | `rules/office.txt`，最多 8 MiB。一行一个域名后缀，可写 `domain:example.org`、`full:host.example` 或 `keyword:internal`，井号开头为注释。 |
| `"rule_set":"work"` | `rules/work.json`，最多 4 MiB。条件数组，任一命中，允许逻辑组合，禁止再包含规则集。 |

自有文本格式不读取二进制 geosite.dat。通过 `lyris check client.json` 校验更改，然后调用 `lyris reload control.sock`，保持监听地址和控制套接字不变。

```sh
lyris route client.json www.example.org 443 tcp --inbound tproxy --uid 10234 --package org.example.app
lyris route client.json 2001:db8::1 443 udp --inbound socks5
```

检查从零开始的 `rule_index`、`reason`、`outbound` 和 `dns` 路径。诊断命令根据显式参数预测规则，不会自动查询真机 UID、测量延迟或证明实际拨号已成功。

透明接管时，若活动规则树任一处依赖包名，无法唯一映射到包名的连接会在匹配前阻断，取反条件也不会放行。仅启用 UID 条件时，只要求能取得 UID。设备上无法枚举所有应用时优先采用数值 UID。
