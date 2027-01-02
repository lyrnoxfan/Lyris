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

- **节点**：导入节点/订阅、搜索与分组筛选、多选测试或删除、测速（只显示延迟）、链式代理（最多 4 跳）。
- **路由**
  - 分流方式：`全局代理`（所有接管流量都走节点）或 `规则分流`（自定义规则优先，未命中时国内直连、国外走代理）。
  - 接管方式：`VPN` 或 `Root`。Root 模式需要 KernelSU 等 Root 权限，使用 bpf2socks 接管，并默认共享给 Wi-Fi 热点、USB、蓝牙与以太网共享。
  - 域名解析：`自动`（谷歌 DNS 8.8.8.8，经代理查询）或 `自定义 DNS`（填写 IP 用普通 DNS，或填写域名/解析器 URL 使用 DoT/DoH 并经代理连接）。接管模式下启用 FakeIP 按域名分流。
  - Host DNS：为指定域名固定 IP（如 `a.com → 1.1.1.1`，支持逗号分隔多个 IP），优先于自动解析与 FakeIP。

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
