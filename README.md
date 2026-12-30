# Lyris

在自己的 Linux 服务器上搭一个节点，用 Android 手机连接。手机无需 Root，装一个 APK 就够了。

**[下载 Android 正式版 · v0.3.0](https://github.com/lyrnoxfan/Lyris/releases/download/v0.3.0/Lyris-v0.3.0-arm64-v8a.apk)**　[更新记录](CHANGELOG.md)　[English](README_EN.md)

## 搭建自己的节点

在服务器的 Bash 终端运行下面这一行。

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh)
```

**仓库为私有或下载返回 404 时**，登录 GitHub 下载 [lyris-offline.sh](https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris-offline.sh)，传到服务器，运行 `bash lyris-offline.sh`。它已包含两个架构的服务端。

服务器需要运行 systemd，支持 Debian / Ubuntu 的 AMD64 和 ARM64 版本。请用 root 或有 sudo 权限的账号运行。请在云安全组和防火墙放行 **4433 的 TCP 和 UDP**。

脚本会检测公网 IP，下载并校验安装包，启动服务并设置开机自启。看到 **`lyris://v1/`** 开头的链接就装好了。复制完整的一行，别把它发给别人，里面有这台设备的私钥。

[改用域名或其他端口](docs/deploy.md#一键安装) · [查看安装脚本](lyris.sh)

## 在手机上连接

1. 安装上面的 APK，支持 Android 10 及以上的 ARM64 手机。
2. 复制节点链接，在 **节点 → ＋ → 从剪贴板导入** 中确认地址。
3. 打开 **设置 → 接管方式**，选择 **VPN**。回到 **节点**，选中刚导入的节点，点右下角电源键，允许系统建立 VPN。

想让国内网站直连、其他流量走代理，在 **路由** 里选 **大陆直连**。想串联几个节点，长按第一个节点，按顺序选到出口，点链路图标保存。每条链可选 2 到 4 个节点。

<p>
  <img src="docs/screens/main/nodes.png" width="32%" alt="节点列表和连接开关">
  <img src="docs/screens/main/chain-editor.png" width="32%" alt="选择已有节点并调整链路顺序">
  <img src="docs/screens/main/routing-zh.png" width="32%" alt="大陆直连与自定义例外">
</p>

## 常见问题

**关掉终端后，去哪里找节点？** 在服务器上再运行一次安装命令，就能看到原来的手机节点。给第二台设备用时，请[单独创建节点](docs/deploy.md#管理设备)。

**已经装了测试版？** `android-latest` 和正式版的签名不同。先停掉代理并导出加密备份，再卸载测试版、安装正式版并恢复备份。已有正式版可直接升级。

**想退出应用后继续代理？** 已 Root 的手机可用 [TPROXY 守护进程](client/android/README.md)。先保存[紧急恢复脚本](client/android/scripts/recover-android.sh)。Android 17 上的 KernelSU 和休眠恢复仍需真机验证。

[手机使用手册](client/android/README.md) · [服务端与 Docker](docs/deploy.md) · [故障排查](docs/operations.md) · [编译](docs/development.md) · [协议](docs/protocol.md) · [测试](TEST_REPORT.md) · [安全](SECURITY.md) · [许可](LICENSE)
