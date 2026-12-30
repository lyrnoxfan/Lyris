# Lyris

用自己的 Linux 服务器搭一个代理节点，手机装一个 APK 就能连接。Android 支持免 Root 的 VPN，Root 用户可以选 TPROXY 或实验性的 bpf2socks。

**[下载 Android 正式版](https://github.com/lyrnoxfan/Lyris/releases/download/v0.3.2/Lyris-v0.3.2-arm64-v8a.apk)**　·　**[下载 Linux 安装脚本](https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris-offline.sh)**　·　[新版变化](https://github.com/lyrnoxfan/Lyris/releases/latest)　·　[English](README_EN.md)

**已有正式版可直接升级。** `android-latest` 是另一套签名的测试版。[切换版本前先备份](#常见问题)。

已有 `lyris://` 节点？直接看[手机连接步骤](#在手机上连接)。

## 在服务器上运行这一行

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh)
```

准备一台运行 systemd 的 Debian 或 Ubuntu 服务器，用 root 或有 sudo 权限的账号执行。脚本自动识别 AMD64 或 ARM64、检测公网 IP、安装服务并设置开机自启。

**复制终端里 `lyris://s/` 开头的整行**，在 10 分钟内导入一次。导入后的节点可以长期使用。不要把链接发给别人。

云安全组和防火墙需要放行 **TCP 4433**。要使用 QUIC，再放行 **UDP 4433**。无法在线安装时，把上面的单文件脚本传到服务器，执行 `bash lyris-offline.sh`。

**手上有域名和证书？** [在 443 上新装 HTTPS 入口](docs/https.md)，可在同一端口提供网页、HTTP/2 和 HTTP/3。使用 `lyris://w/` 导入，默认 HTTP/2。升级旧服务器不会改变协议。

[改用域名或其他端口](docs/deploy.md#一键安装) · [管理设备](docs/deploy.md#管理设备) · [查看安装脚本](lyris.sh)

## 在手机上连接

1. 安装上面的 APK，支持 Android 10 及以上的 ARM64 手机。
2. 复制节点链接，在 **节点 → ＋ → 从剪贴板导入** 中确认地址。
3. 首次安装默认选中 **VPN**。升级会保留你的选择，可在 **设置 → 接管方式** 切换。回到 **节点**，选中刚导入的节点，点右下角电源键，允许系统建立 VPN。

**切换 TCP 或 UDP**　点节点旁的编辑按钮，在「传输方式」选 **TCP**、**UDP · QUIC** 或 **自动**，保存即可。新短链接默认 TCP。旧节点保留原设置。自动模式先试 QUIC，连接超时后改用 TCP。

想让国内网站直连、其他流量走代理，在 **路由** 里选 **大陆直连**。想串联几个节点，长按第一个节点，按顺序选到出口，点链路图标保存。每条链可选 2 到 4 个节点。

<p>
  <img src="docs/screens/main/nodes.png" width="32%" alt="节点列表和连接开关">
  <img src="docs/screens/main/chain-editor.png" width="32%" alt="选择已有节点并调整链路顺序">
  <img src="docs/screens/main/routing-zh.png" width="32%" alt="大陆直连与自定义例外">
</p>

## 常见问题

**短链接过期了？** 再运行一次安装命令，会给原节点签发新的短链接。已导入的设备不受影响。给第二台设备用时，请[单独创建节点](docs/deploy.md#管理设备)。

**升级已有服务器？** 节点不用重新导入。要同时更新 QUIC 发送端，先更新手机 APK，再在服务器运行下面这行。升级会短暂重启服务，保留原有凭据。

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) update
```

**已经装了测试版？** `android-latest` 和正式版的签名不同。先停掉代理并导出加密备份，再卸载测试版、安装正式版并恢复备份。已有正式版可直接升级。

**想退出应用后继续代理？** 已 Root 的手机可用 [TPROXY 守护进程](client/android/README.md)。先保存[紧急恢复脚本](client/android/scripts/recover-android.sh)。Android 17 上的 KernelSU 和休眠恢复仍需真机验证。

源码公开，Lyris 原创部分保留全部权利。APK 内附独立的 GPLv3 bpf2socks 程序及对应源码。

[手机使用手册](client/android/README.md) · [服务端与 Docker](docs/deploy.md) · [故障排查](docs/operations.md) · [编译](docs/development.md) · [协议](docs/protocol.md) · [测试](TEST_REPORT.md) · [安全](SECURITY.md) · [许可](LICENSE)
