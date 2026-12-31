# Lyris

面向中国大陆网络环境优化的自托管代理。服务端单二进制运行，支持 TLS 1.3 双向认证与 HTTPS V2（443 同端口真实网页伪装），Android 端一个 APK 即可连接，支持免 Root 的 VPN 及 Root 下的 TUN / TPROXY / bpf2socks。

[下载 Android 正式版](https://github.com/lyrnoxfan/Lyris/releases/download/v0.3.20/Lyris-v0.3.20-arm64-v8a.apk) · [离线安装脚本](https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris-offline.sh) · [新版变化](https://github.com/lyrnoxfan/Lyris/releases/latest) · [English](README_EN.md)

---

## 核心特性

- **强加密与抗主动探测**：全链路 TLS 1.3；HTTPS V2 在 443 端口同时提供真实静态网页与 HTTP/2 / HTTP/3 代理，开启严格 SNI 校验（裸 IP 与错误域名探测直接终止握手、不暴露域名证书）、严格 `Host` 校验及 RFC 9266 通道绑定，默认零明文凭据日志。
- **双协议与多跳链路**：支持经典模式（TCP / QUIC）与 HTTPS V2（HTTP/2 / HTTP/3），自动超时回退；客户端原生支持 2–4 跳多节点链式代理。
- **大陆分流与防污染 DNS**：内置离线 **大陆直连** 规则库，支持 DoH / DoT 与代理 DNS，尽量减少跨境误代理和 DNS 泄露。
- **灵活的 Android 接管**：Android 10+ 免 Root 开箱即用 VPN；Root 设备支持 Root TUN、双栈 TPROXY 及独立 `bpf2socks` 接管，退出 App 后仍可保持后台运行。

<p align="center">
  <img src="docs/screens/main/nodes.png" width="31%" alt="节点列表与连接开关">
  <img src="docs/screens/main/chain-editor.png" width="31%" alt="链式代理编辑">
  <img src="docs/screens/main/routing-zh.png" width="31%" alt="大陆直连与规则分流">
</p>

---

## 快速开始

> 已有 `lyris://` 导入链接？直接跳到 [第二步：在手机上连接](#第二步在手机上连接)。

### 第一步：部署服务端（二选一）

需要一台运行 `systemd` 的 Linux 服务器（推荐 Debian / Ubuntu，自动识别 AMD64 / ARM64），使用 `root` 或 `sudo` 执行。

#### 方案 A：HTTPS V2（推荐，适合有域名）

在 **443 端口**同时提供真实 HTTPS 网页与 HTTP/2 / HTTP/3 代理，抗主动探测能力更强。脚本会自动复用或通过 Let's Encrypt 自动申请证书、配置自动续签，并在未指定首页时自动生成静态伪装页：

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) https your.domain.com
```

- **前置条件**：将 `your.domain.com` 解析到服务器公网 IP，安全组 / 防火墙放行 **TCP 443**、**UDP 443**（自动申请证书时需临时放行 **TCP 80**）。
- **自定义选项**：支持追加 `--email you@example.com`，或直接传入已有证书与自定义首页 `lyris.sh https your.domain.com fullchain.pem privkey.pem [index.html]`。详见 [HTTPS V2 部署文档](docs/https.md)。

#### 方案 B：经典模式（无域名 / 纯 IP 快速部署）

不依赖域名与公网证书，自动检测公网 IP 并启动服务：

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh)
```

- 在交互式终端中首次运行该命令时，可直接按提示选择 **1) 经典模式** 或 **2) HTTPS V2**。
- **防火墙端口**：经典模式放行 **TCP 4433**；使用 QUIC 再放行 **UDP 4433**。
- **离线安装**：服务器无法直连 GitHub 时，下载 [离线安装脚本](https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris-offline.sh) 上传后运行 `bash lyris-offline.sh`。

> 安装完成后，复制终端输出的整行短链接（`lyris://w/...` 或 `lyris://s/...`）。短链接仅在 **10 分钟内有效且只能导入一次**，导入成功后可长期使用；请勿泄露给他人。

---

### 第二步：在手机上连接

1. **安装应用**：下载并安装 [Android 正式版 APK](https://github.com/lyrnoxfan/Lyris/releases/download/v0.3.20/Lyris-v0.3.20-arm64-v8a.apk)（支持 Android 10+ ARM64 设备）。
2. **导入节点**：复制服务端短链接，打开 App → **节点** → 右上角 **＋** → **从剪贴板导入**，核对服务器地址后确认。
3. **启动连接**：选中刚导入的节点，点击右下角电源键并同意系统 VPN 授权（首次安装默认启用免 Root **VPN** 模式）。
4. **常用调节**：
   - **大陆分流**：在 **路由** 页面选择 **大陆直连**，国内站点直连、境外流量走代理。
   - **切换传输**：点击节点右侧编辑按钮，可在 **HTTP/2 / HTTP/3 / 自动**（HTTPS V2）或 **TCP / QUIC / 自动**（经典模式）间切换。
   - **链式代理**：长按入口节点进入多选，按顺序点选 2–4 个节点后点击顶部链路图标即可保存。

---

## Android 接管模式

可在 **设置 → 网络接管方式** 中按需切换：

| 模式 | 权限要求 | 后台持久 | 说明 |
| :--- | :--- | :---: | :--- |
| **VPN**（默认） | 免 Root | 前台服务 | 兼容性最好，无需系统修改，适合绝大多数设备 |
| **Root TUN** | Root | 支持守护进程 | 本机 TCP、UDP 和 DNS 经临时虚拟网卡接管，无需 VPN 授权 |
| **Root · TPROXY** | Root | 支持守护进程 | 双栈透明代理，支持共享热点与退出 App 后继续运行 |
| **Root · bpf2socks** | Root（eBPF） | 支持守护进程 | 通过独立 GPLv3 `bpf2socks` 程序按 cgroup 接管（实验性） |
| **本地代理** | 无 | 前台服务 | 仅开放本机 SOCKS5 / HTTP 端口，不改动系统路由 |

> 使用 Root 接管前，建议先保存 [Android 紧急恢复脚本](client/android/scripts/recover-android.sh)。Android 17 上的 KernelSU 与休眠恢复仍需更多真机验证。

---

## 常用服务端命令

| 场景 | 命令 |
| :--- | :--- |
| 一键部署 / 重发短链接 | `bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh)` |
| 一键部署 HTTPS V2 | `bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) https your.domain.com` |
| 原地升级服务端（保留凭据） | `bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) update` |
| 多设备管理 / 吊销 / 续签 | 见 [服务端与 Docker 指南](docs/deploy.md#管理设备) 与 [HTTPS V2 文档](docs/https.md) |

---

## 常见问题

<details>
<summary><b>短链接过期了，或需要给第二台设备用？</b></summary>

- 短链接过期：重新运行一次安装命令即可为当前节点签发新的 10 分钟短链接，已导入的设备不受影响。
- 新增设备：请为每台设备[单独创建节点凭据](docs/deploy.md#管理设备)，便于日后独立吊销。
</details>

<details>
<summary><b>服务端升级后需要重新导入节点吗？</b></summary>

不需要。运行 `lyris.sh update` 会短暂重启服务并保留原有凭据和协议配置（不会自动将经典模式改为 HTTPS V2）。
</details>

<details>
<summary><b>从 android-latest 测试版切换到正式版？</b></summary>

正式版之间可直接覆盖升级；`android-latest` 测试版使用不同签名，切换前请先停止代理并导出加密备份，卸载测试版后安装正式版再恢复备份。
</details>

---

## 文档导航

| 文档 | 内容 |
| :--- | :--- |
| [HTTPS V2 指南](docs/https.md) | 443 伪装部署、自动/手动证书续签、严格 SNI 与抗探测说明 |
| [服务端与 Docker](docs/deploy.md) | 自定义端口与域名、多设备管理、Docker 与 systemd 配置 |
| [Android 使用手册](client/android/README.md) | VPN / Root TUN / Root TPROXY / bpf2socks、共享热点与恢复说明 |
| [协议设计](docs/protocol.md) | Lyris 协议规范、认证机制与安全边界 |
| [运维与排查](docs/operations.md) | 常见故障定位、日志与网络诊断 |
| [开发与编译](docs/development.md) | Rust 内核与 Android APK 本地构建方式 |
| [测试报告](TEST_REPORT.md) · [安全策略](SECURITY.md) | 已验证的测试范围与漏洞披露说明 |

---

源码公开，Lyris 原创部分保留全部权利（见 [LICENSE](LICENSE)）。Android APK 内附独立的 GPLv3 `bpf2socks` 可执行程序及对应源码，核心代理逻辑与任何完整代理程序保持独立。
