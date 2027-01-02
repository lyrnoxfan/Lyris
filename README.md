# Lyris

Lyris 是一个自托管的代理工具：服务端运行在 Linux，客户端为 Android 应用（支持 VPN 与 Root 接管）。流量经 TLS 通道转发，按规则区分国内外目的地。

## 组成

- **服务端**（`src/`，Rust）：`lyris` 单文件程序，提供节点监听、设备授权与流量转发，可用 systemd 或 Docker 运行。
- **Android 客户端**（`client/android/`）：Compose 界面，内嵌同一套 Rust 核心，支持 `VPN` 与 `Root`（bpf2socks）两种接管方式。
- **离线分流数据**（`rules/mainland/`）：来自 Loyalsoldier/v2ray-rules-dat 的中国域名/国外域名与 CN IP 列表，随客户端打包，离线匹配。

## 安装

### 一键脚本（Linux 服务端）

```bash
sudo bash lyris.sh install <服务器地址> [端口]
```

脚本会下载对应版本的二进制并安装为 systemd 服务。需要 HTTPS 时使用 `sudo bash lyris.sh https <域名>`。其余命令（`node`、`invite`、`list`、`revoke`、`status`、`update`、`uninstall`）见 `bash lyris.sh help`。

也可以从 Releases 下载 `Lyris-linux-amd64.tar.gz` / `Lyris-linux-arm64.tar.gz` 手动安装，或用 `deploy/compose.yaml` 以 Docker 运行。

### Android 客户端

从 Releases 下载 `Lyris-v*-arm64-v8a.apk` 安装（arm64 设备，Android 10 及以上）。

首次使用：
1. 在「节点」页点右上角「＋」，粘贴邀请链接或节点链接导入。
2. 在「路由」页选择分流方式与接管方式（VPN 或 Root）。
3. 回到「节点」页点「启动」。

## 界面说明

- **节点**：导入节点/订阅、搜索与分组筛选、多选建链或删除、当前连接测试、链式代理（最多 4 跳）。
- **路由**
  - 分流方式：`全局代理`（所有接管流量都走节点）或 `规则分流`（自定义规则优先，未命中时国内直连、国外走代理）。
  - 接管方式：`VPN` 或 `Root`。Root 模式需要 KernelSU 等 Root 权限，使用 bpf2socks 接管，并默认共享给 Wi-Fi 热点、USB、蓝牙与以太网共享。
  - 域名解析：`自动`（阿里 DNS 223.5.5.5，规则分流时直连，全局代理时经代理查询）或 `自定义 DNS`（填写 IP、UDP 或 TCP 地址会直接查询，DoT/DoH 经代理查询，解析器域名先由系统解析）。接管模式下启用 FakeIP 按域名分流。
  - Host DNS：为指定域名固定 IP（如 `a.com → 1.1.1.1`，支持逗号分隔多个 IP），优先于自动解析与 FakeIP。

### 链式代理

在节点页点「＋ → 添加链式代理」，或按转发顺序多选 2 至 4 个不同端点。点按节点可以替换，右侧菜单支持上移、下移和移除。插入中继会保留原出口。选择「保存并启用」后，发往默认代理的请求按所选顺序转发。规则中明确指定的直连、阻止或单节点仍按规则执行。

首页顶部显示当前节点或链路、运行状态和连接开关。只有代理运行时才显示测试按钮。单节点测试显示当前选中节点访问 Cloudflare 的延迟。链路测试显示从入口到出口认证完成的总耗时，不访问外部测速网站。搜索、分组和多选不会改变测试目标。

入口使用节点原有传输设置。后续 HTTPS V2 节点通过前一跳提供的 TCP 流建立 HTTP/2 连接，即使节点偏好 HTTP/3，也需要服务器支持 HTTP/2。标准节点作为后续跳时使用 TLS over TCP。每一跳均独立验证设备身份，链路失败时不会改走直连。

本地回归测试可在 Linux 上运行 `cargo build --locked && python3 tests/chain_local.py`，需要 OpenSSL。所有测试节点只监听本机，临时证书和配置会在退出时清理。

### 排查间歇性断流

运行时打开「路由 → 域名解析」，对比断流前后计数的变化。自动 DNS 使用 223.5.5.5。规则分流下，直连域名和其他需要客户端上游解析的记录使用本地明文 DNS，默认超时 3 秒。全局代理下，客户端上游查询经代理发送，超时不会改走直连。两种模式下，按域名转发的代理连接均由出口解析目标域名。Host DNS 仍优先。

- Root UDP DNS 的回传数由桥接进程定期上报，可能短暂落后。失败响应也计入回传数。网络重置计数可用于判断断流是否伴随切网。
- 全局代理下，自动 DNS 查询遇到网络重置时，最多在新网络上重试一次，仍受原有 15 秒上限约束。
- 上游 DNS 失败数包括超时。FakeIP 在本地回答的查询不计入上游请求。
- FakeIP 未命中表示应用使用的合成地址没有对应域名，可能与缓存过期或核心重启有关。
- HTTPS 会话超时增加时，检查节点和网络连接。仅 H3 回退增加时，HTTP/2 仍可能正常工作。

## 构建

服务端需要 Rust 1.91 及以上：

```bash
cargo build --locked --release
```

Android 客户端需要 Android SDK（platform 37、build-tools 37.0.0）、NDK 29、JDK 17+ 与 Rust 的 `aarch64-linux-android` 目标：

```bash
export ANDROID_HOME=/path/to/android-sdk
client/android/scripts/build.sh
```

脚本会准备 bpf2socks 桥接程序、交叉编译核心并构建调试 APK；正式 APK 的签名与发布由 GitHub Actions 完成。

## 数据与许可

- `rules/mainland/` 的域名与 IP 数据来自 Loyalsoldier/v2ray-rules-dat 与 Loyalsoldier/geoip，各自许可证见该目录下的 `LICENSE-*` 文件；`update.py` 为数据转换脚本，`pins.json` 记录数据摘要。
- bpf2socks 为独立 GPLv3 程序，随 APK 以源码包形式分发，修改说明见 `client/android/scripts/build-bridge.sh`。
- 其余原创代码的许可见 `LICENSE`。
