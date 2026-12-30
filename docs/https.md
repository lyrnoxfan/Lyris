# 自有域名 HTTPS 入口 · Lyris 0.3.2

[English](https.en.md) · [基础协议](protocol.md) · [安装脚本](../lyris.sh)

## 选哪条路径

- 已有 v1 节点继续使用 TCP 或 QUIC。直接升级软件保留设备密钥、地址和传输设置。服务端也升级后，原生 QUIC 下载才能用到新的发送端参数。
- 希望同一个域名提供真实网页和代理时，单独安装 HTTPS 入口。它使用 HTTP/2 或 HTTP/3 的长连接，每条请求流独立授权检查。同一个监听地址只运行一个入口。新入口不能直接接收旧链接。
- v1 的 TCP 模式仍然每次操作独立建立 TLS。HTTPS 的 H2 复用一个 TCP 连接，丢包会影响同一连接的其他请求。H3 使用 QUIC 流，UDP 负载也经可靠流分帧。目前只有原生 QUIC 支持 Lyris DATAGRAM 和 FEC。

## 全新安装

准备一台空闲的 Linux 服务器和自己的域名。将域名的 A 记录指向服务器，脚本默认监听 IPv4，未配置 IPv6 时不要添加 AAAA 记录。确认公网 TCP 443 可用，使用 H3 还需 UDP 443。安装脚本需要 systemd 和 Python 3。不要把已有的 Nginx 或其他站点停掉来腾端口。

准备受公开信任的 PEM 完整证书链、配对的无口令 PEM 私钥和一份独立 UTF-8 HTML 首页。文件开头第一个非空白字符应为 `<`，总大小 1–32768 字节。只提供首页，样式请内联。私钥应仅限管理员读取。将以下域名和文件路径换成自己的值。

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) https node.example.org /etc/ssl/site/fullchain.pem /etc/ssl/site/privkey.pem /var/www/html/index.html
```

已有 Certbot 文件时可只传域名。脚本读取 `/etc/letsencrypt/live/域名/{fullchain,privkey}.pem` 和 `/var/www/html/index.html`，不代签证书、不接受外部条款。已有一键实例会拒绝协议转换。仅此安装方式给专用非登录服务账号增加绑定低端口的能力。安装前检查密钥匹配和证书名称，设备连接时再验证完整信任链、名称、有效期和握手签名。

1. 用浏览器打开自己的 HTTPS 首页。检查解析、链完整性和有效期。
2. 复制终端中的 `lyris://w/` 整行到新版 Android，10 分钟内导入一次。导入后默认使用 H2。在编辑节点时可切换至 H3 或自动。自动仅在 H3 建连超时时尝试 H2。证书错误不会回退。
3. 保留原节点，先测试新节点的 DNS、TCP 和 UDP。链式代理仅第一跳支持 HTTPS，其余跳使用独立的 v1 设备身份。确认迁移后再撤销旧授权。

## 运维

下载与已装版本匹配的脚本，以有 sudo 权限的账号运行。

```bash
curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/download/v0.3.2/lyris.sh -o lyris.sh
sudo bash lyris.sh registration off
sudo bash lyris.sh registration window
sudo bash lyris.sh node tablet
sudo bash lyris.sh renew /etc/ssl/site/fullchain.pem /etc/ssl/site/privkey.pem
```

默认 `window` 仅在有未过期授权时开放注册。关闭 `off` 不撤销设备或销毁未过期邀请，重新开放后它们可能仍有效。`open` 允许 v1 注册握手常开，仍需一次性令牌。HTTPS 始终要求有效授权提示。变更注册策略或撤销设备会中断已有连接，新连接须重新认证。`renew` 不加参数使用上述 Certbot 路径，在证书续期后执行。证书文件是副本，不会自动跟随原始文件更新。执行后检查日志和实际对外证书。恢复原证书时使用同一命令指定之前的文件。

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

外层使用 TLS 1.3，SNI 使用证书实际域名。TCP 提供 h2 和 http/1.1，UDP 使用 h3。禁止 0-RTT。GET 或 HEAD / 提供网站。HTTP/1.1 只提供静态内容。H2/H3 要求请求 authority 的主机与配置一致。下列 POST 请求使用全双工二进制正文，先等待 200 响应头，再交换数据。未知路由及缺乏匹配授权提示的请求返回 404。

1. POST /session 的 Authorization 为 Bearer 加一个空格和设备叶证书 DER 的 SHA-256 摘要，无填充 base64url。该值仅用于选择身份。正文内建立与 v1 相同的 TLS 1.3 双向认证，检查私有 CA、名称、设备证书、签名与授权表。随后客户端发送外层 TLS 的 32 字节 RFC 9266 导出值，标签为 `EXPORTER-Channel-Binding`，上下文为空。服务端比对本连接值，绑定唯一账户并回单字节 0x02。连接断开后必须重新认证。前置 CDN、TLS 终止代理和跨用户共用上游连接均不兼容。
2. POST /stream 每次传一个 v1 操作头，省略 HELLO。等待成功回复后按 v1 TCP 方式交换 TCP、UDP 或 DNS 数据。拒绝后不得重放请求。撤销身份时终止会话。
3. 导入链接格式与 v1 相同，前缀改为 `lyris://w/`。POST /enroll 使用 H2，Bearer 后是令牌 ASCII 文本的 SHA-256 摘要，编码同上。在正文中按 v1 短链接流程验证固定的 CA 后才发送原始令牌。成功返回的节点在本地设置为 h2。

网络观察者仍可看见目的 IP、端口、未加密的域名、ALPN 提议、握手特征、流量长度与时序。主动访问者可读到证书、页面和 HTTP 行为。域名也可能出现在证书透明度日志。未模拟其他站点、未伪造浏览器指纹、未做流量整形。没有在运营商网络上验证可识别程度，不承诺抗封锁效果。
