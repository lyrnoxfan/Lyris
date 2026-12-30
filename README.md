# Lyris

[English](README_EN.md) · [下载](https://github.com/lyrnoxfan/Lyris/releases/tag/android-latest) · [使用手册](client/android/README.md)

Lyris 是一套自建代理。把服务端装在自己的 Linux 服务器上，手机用一次性邀请连接。Android 客户端内置内核，可以用 VPN，也可以用 Root 透明代理。

<p>
  <img src="docs/screens/main/nodes.png" width="30%" alt="选择节点">
  <img src="docs/screens/main/chain-editor.png" width="30%" alt="用已有节点串联">
  <img src="docs/screens/main/routing-zh.png" width="30%" alt="大陆直连与自定义规则">
</p>

## 手机怎么连

1. 下载 [Android ARM64 测试版](https://github.com/lyrnoxfan/Lyris/releases/download/android-latest/Lyris-latest-arm64-v8a.apk)，支持 Android 10 及以上。已有正式版的用户请看[升级说明](#升级前先看这里)。
2. 复制服务器生成的 `lyris://enroll/` 邀请，在「节点」点「从剪贴板导入」。核对服务器地址后确认。还没有邀请？先按下方步骤搭建服务器。
3. 在「设置 → 接管方式」选择 **VPN**，回到「节点」点右下角电源键，允许系统连接。默认的「本地代理」只给手动设置代理的应用使用。
4. 想让中国大陆流量直连、其他流量走代理，在「路由」选 **大陆直连** 即可。

## 一键搭建服务器

准备一台运行 systemd 的 Debian 或 Ubuntu 服务器。**已经克隆仓库并登录 GitHub CLI** 的用户，在仓库根目录运行 `bash lyris.sh` 即可自动下载对应架构的安装包。已有本地编译产物时使用 `sudo bash lyris.sh`。

**离线安装**　运行 `uname -m`，按结果下载对应的两个文件，再上传到服务器的同一个目录。安装包内已有程序和[安装脚本](lyris.sh)，服务器无需编译，也无需登录 GitHub。

| 架构 | 安装包 | 校验文件 |
| --- | --- | --- |
| `x86_64` | [AMD64](https://github.com/lyrnoxfan/Lyris/releases/download/android-latest/Lyris-linux-amd64.tar.gz) | [SHA-256](https://github.com/lyrnoxfan/Lyris/releases/download/android-latest/Lyris-linux-amd64.tar.gz.sha256) |
| `aarch64` | [ARM64](https://github.com/lyrnoxfan/Lyris/releases/download/android-latest/Lyris-linux-arm64.tar.gz) | [SHA-256](https://github.com/lyrnoxfan/Lyris/releases/download/android-latest/Lyris-linux-arm64.tar.gz.sha256) |

在文件所在目录执行以下命令。ARM64 服务器把第一行改成 `arch=arm64`。

```bash
arch=amd64
sha256sum -c "Lyris-linux-$arch.tar.gz.sha256" &&
tar -xzf "Lyris-linux-$arch.tar.gz" &&
sudo bash lyris/lyris.sh
```

按提示输入手机能访问的域名或公网 IP。脚本会创建证书、启动服务、设置开机自启，并在终端显示第一台设备 `phone` 的邀请。**邀请只能用一次，10 分钟内有效。** 请只发给要接入的设备。

默认端口为 **4433**。请在云安全组和防火墙中允许必要来源访问该端口的 TCP 和 UDP。脚本不会改动防火墙。想换端口，首次安装时将最后一行改成 `sudo bash lyris/lyris.sh install 你的域名 8443`。

### 常用命令

```bash
sudo bash lyris/lyris.sh invite tablet   # 给另一台设备发邀请，过期后也可换个新名字再签发
sudo bash lyris/lyris.sh list            # 查看设备名
sudo bash lyris/lyris.sh revoke tablet   # 撤销该设备
sudo bash lyris/lyris.sh status          # 查看运行状态
sudo bash lyris/lyris.sh update          # 下载并解压新包后，从新目录运行
sudo bash lyris/lyris.sh uninstall       # 停止并卸载，保留证书和配置
```

重复安装会保留设备授权。请妥善备份服务器上的 `/var/lib/lyris/authority` 和 `/etc/lyris`，不要发到手机。需要把签发私钥留在离线管理机上，请用[手动部署](docs/deploy.md)。

## 日常使用

- **串联节点**　长按入口节点，按顺序选到出口，再点链路图标。支持 2 到 4 跳，保存前可以调整顺序。
- **添加分流例外**　在「路由 → 自定义规则」里添加。大陆直连会先匹配这些规则，两种全局模式会暂停它们。
- **使用 Root**　先保存[紧急恢复脚本](client/android/scripts/recover-android.sh)，停掉 VPN 后再切到 Root。TPROXY 守护进程可在退出应用后继续运行。停止后若网络异常，打开「设置 → 紧急恢复」。

## 升级前先看这里

上面的下载链接跟随 `main` 更新。测试 APK 与[正式版](https://github.com/lyrnoxfan/Lyris/releases/latest)的签名不同，不能互相覆盖安装。切换前请先停止代理、确认网络恢复并导出加密备份。当前界面图来自 Android 17 宿主渲染，KernelSU 后台运行和休眠恢复仍需真机验证。

[服务端与 Docker](docs/deploy.md) · [路由](docs/routing.md) · [DNS](docs/dns.md) · [常见问题与运维](docs/operations.md) · [开发与编译](docs/development.md) · [协议](docs/protocol.md) · [测试报告](TEST_REPORT.md) · [安全](SECURITY.md) · [许可](LICENSE)
