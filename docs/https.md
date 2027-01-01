# 自有域名 HTTPS 入口 · Lyris 0.4.12

[English](https.en.md) · [基础协议](protocol.md) · [安装脚本](../lyris.sh)

## 选哪条路径

- 已有 v1 节点继续使用 TCP 或 QUIC。直接升级软件保留设备密钥、地址和传输设置。服务端也升级后，原生 QUIC 下载才能用到新的发送端参数。
- 希望同一个域名提供真实网页和代理时，单独安装 HTTPS 入口。它使用 HTTP/2 或 HTTP/3 的长连接，每条请求流独立授权检查。同一个监听地址只运行一个入口。新入口不能直接接收旧链接。
- v1 的 TCP 模式仍然每次操作独立建立 TLS。HTTPS 的 H2 复用一个 TCP 连接，丢包会影响同一连接的其他请求。H3 使用 QUIC 流，UDP 负载也经可靠流分帧。目前只有原生 QUIC 支持 Lyris DATAGRAM 和 FEC。

## 一键安装（推荐）

准备一台空闲的 Linux 服务器和自己的域名：
1. 将域名的 A 记录指向服务器公网 IP（默认监听 IPv4，未配置 IPv6 时请勿添加 AAAA 记录）。
2. 在防火墙 / 安全组放行 **TCP 443**、**UDP 443**（用于 HTTP/3），以及首次自动申请证书所需的 **TCP 80**。

只需一条命令即可自动完成证书检测/申请（Let's Encrypt ECDSA）、自动续期钩子安装、静态主页生成与服务启动：

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) https node.example.org
```

也可以直接运行无参数的一键脚本，按提示选择 `2) HTTPS V2`：

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh)
```

若你已有自己的证书或定制主页，也可直接指定路径（HTML 仍可省略，省略时自动生成无外链静态页）：

```bash
# 指定已有证书，自动生成静态主页
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) https node.example.org /etc/ssl/site/fullchain.pem /etc/ssl/site/privkey.pem

# 同时指定已有证书和自定义静态主页（UTF-8、以 < 开头、1–32768 字节、样式内联）
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) https node.example.org /etc/ssl/site/fullchain.pem /etc/ssl/site/privkey.pem /var/www/html/index.html
```

脚本会优先自动识别 `/etc/letsencrypt/live/域名/` 与 `/root/.acme.sh/` 下的已有证书；若不存在则自动安装 `certbot` 通过 80 端口签发 ECDSA 证书，并写入 `/etc/letsencrypt/renewal-hooks/deploy/lyris-renew.sh` 自动续期重载。已有一键实例会拒绝协议转换。仅 HTTPS 安装方式给专用非登录服务账号授予 `CAP_NET_BIND_SERVICE` 能力。安装前校验密钥匹配与证书域名，客户端连接时校验完整信任链、域名、有效期和握手签名。

1. 用浏览器打开自己的 HTTPS 首页，确认解析、证书链完整性和有效期正常。
2. 复制终端中的 `lyris://w/` 整行到新版 Android，10 分钟内导入一次。导入后默认使用 H2。在编辑节点时可切换至 H3 或自动（仅在 H3 建连超时时尝试 H2，证书错误绝不回退）。
3. 保留原节点，先测试新节点的 DNS、TCP 和 UDP。链式代理仅第一跳支持 HTTPS，其余跳使用独立的 v1 设备身份。确认迁移后再撤销旧授权。

## 运维

下载与已装版本匹配的脚本，以有 sudo 权限的账号运行。

```bash
curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/download/v0.4.12/lyris.sh -o lyris.sh
sudo bash lyris.sh registration off
sudo bash lyris.sh registration window
sudo bash lyris.sh node tablet
sudo bash lyris.sh renew /etc/ssl/site/fullchain.pem /etc/ssl/site/privkey.pem
```

默认 `window` 仅在有未过期授权时开放注册。关闭 `off` 不撤销设备或销毁未过期邀请，重新开放后它们可能仍有效。`open` 允许 v1 注册握手常开，仍需一次性令牌。HTTPS 始终要求有效授权提示。变更注册策略或撤销设备会中断已有连接，新连接须重新认证。使用 Certbot 自动签发时已配置 deploy hook 自动重载；手动替换证书时使用 `renew`。执行后检查日志和实际对外证书。

## 线格式与威胁边界

服务端在 server.json 中增加以下字段。文件相对服务工作目录。网站私钥与设备签发 CA、内部服务身份独立，均不得写入链接。

```json
{
  "registration": "window",
  "web": {
    "domain": "node.example.org",
    "chain": "site.pem",
    "private_key": "site.key",
    "index": "index.html"
  }
}
```

外层强制 TLS 1.3 并严格校验 ClientHello SNI：仅当 SNI 与配置域名匹配时才返回网站证书；裸 IP 扫描或错误 SNI 探测在 TLS 握手阶段直接拒绝，不泄露域名和证书。TCP 提供 h2 和 http/1.1，UDP 使用 h3。禁止 0-RTT。GET 或 HEAD `/` 提供静态主页，`/robots.txt` 返回标准文本，`/favicon.ico` 返回 204，HTTP/1.1 与 H2/H3 均校验主机名一致。HTTP/1.1 只提供静态内容。下列 POST 请求使用全双工二进制正文，先等待 200 响应头，再交换数据。未知路由、主机名不匹配及缺乏有效授权提示的请求统一返回 404。

1. POST /session 的 Authorization 为 Bearer 加一个空格和设备叶证书 DER 的 SHA-256 摘要，无填充 base64url。该值仅用于选择身份。正文内建立与 v1 相同的 TLS 1.3 双向认证，检查私有 CA、名称、设备证书、签名与授权表。随后客户端发送外层 TLS 的 32 字节 RFC 9266 导出值，标签为 `EXPORTER-Channel-Binding`，上下文为空。服务端以常时间比对本连接值，绑定唯一账户并回单字节 0x02。连接断开后必须重新认证。前置 CDN、TLS 终止代理和跨用户共用上游连接均不兼容。
2. POST /stream 每次传一个 v1 操作头，省略 HELLO。0.4.12 在已认证的连接上直接跟随 HTTP 请求头发送操作头，收到 HTTP 200 和操作成功应答后才按 v1 TCP 方式交换 TCP、UDP 或 DNS 数据。拒绝后不得重放请求。撤销身份时终止会话。 0.4.12 对已认证会话的开流响应头单独设置 2 秒上限。服务端在目标拨号前发送响应头。若收不到响应头，客户端可在原有 9 秒总预算内重试一次开流控制帧，H3 回退 H2，H2 更换连接。目标拨号可能已开始，应用数据不会重发。此机制无法续传已经中断的 TCP 字节流。
3. 导入链接格式与 v1 相同，前缀改为 `lyris://w/`。POST /enroll 使用 H2，Bearer 后是令牌 ASCII 文本的 SHA-256 摘要，编码同上。在正文中按 v1 短链接流程验证固定的 CA 后才发送原始令牌。成功返回的节点在本地设置为 h2。

网络观察者仍可看见目的 IP、端口、未加密的域名、ALPN 提议、握手特征、流量长度与时序。主动访问者若已知域名可读到证书、页面和 HTTP 行为；域名也可能出现在证书透明度日志。未伪造浏览器 TLS 指纹或做额外流量整形，不对特定运营商网络作出抗封锁承诺。
