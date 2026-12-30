# Lyris

[English](README_EN.md) · [验证结果](TEST_REPORT.md) · [Android](client/android/README.md) · [部署](docs/deploy.md) · [配置与管理](docs/config.md) · [安全说明](SECURITY.md)

Lyris 是一套独立实现的网络代理。一个 Rust 可执行文件可运行客户端、Linux 出口或中继，也负责身份管理。Android 客户端用 Kotlin 和 Jetpack Compose 编写，APK 内置 ARM64 内核。转发协议使用相互认证的 TLS 1.3、原生 QUIC 双向流和 DATAGRAM。没有对其他代理程序的运行依赖。

[0.2 使用指南](docs/0.2.md) · [中国大陆规则来源](rules/mainland/README.md) · [独立 Root 会话](docs/daemon.md)

从「节点」搜索或导入设备配置。选取已有节点即可按入口到出口保存一条链路。路由可选择中国大陆直连，未识别的目标默认走代理。Android 已移除应用分流。

<p>
  <img src="docs/screens/main/nodes.png" width="23%" alt="节点列表">
  <img src="docs/screens/main/chain-picker.png" width="23%" alt="选择中继">
  <img src="docs/screens/main/chain-editor.png" width="23%" alt="链路顺序">
  <img src="docs/screens/main/nodes-amoled.png" width="23%" alt="AMOLED 节点列表">
</p>

当前 main 的 Android 17 宿主渲染。示例节点仅用于界面测试。
节点页长按选 2 至 4 个节点即可按顺序建立链路。在路由页展开自定义规则，保存例外会保留当前模式。流量、日志与内核诊断集中在状态页。

[节点列表](docs/screens/main/nodes.png) · [链路编辑](docs/screens/main/chain-editor.png) · [路由选择](docs/screens/main/routing.png) · [规则示例](docs/screens/main/routing-zh.png) · [状态](docs/screens/main/overview.png)

**0.2.0 仍需真机验收。** 请先在授权的本地环境验证。Android 17、KernelSU、双栈 TPROXY、休眠恢复和长期耗电尚未在目标设备上验收。弱网实验中，极端丢包时数据报交付率很低。请勿把调试签名的 APK 当作日常唯一网络入口。

## 从本机开始

Linux 需要稳定版 Rust、C 编译器、Python 3.10+ 和 OpenSSL。锁文件与测试使用 Rust 1.101.0。解压源码并进入项目根目录，执行以下命令即可跑一条完整、无需公网节点的链路。

```sh
cargo build --locked
python3 tests/e2e.py
python3 tests/client_chain.py
```

测试使用临时目录和独立 CA，启动本地客户端、中继、出口、受限出口、HTTPS、DNS 与回显服务。它验证数据内容、错误凭据、策略重载、故障和重连。测试中的内网放行参数仅用于回环环境。若已有本机可执行文件，设置 `LYRIS_BIN` 指向它可跳过编译。只需检查本机规则时，也可使用[无凭据的回环示例](configs/README.md)。

## 连接自己的节点

1. 按 CPU 选择 `lyris-linux-amd64` 或 `lyris-linux-arm64`。核对 `SHA256SUMS` 后赋予执行权限。将路径放入 `bin`，把下方示例域名换成实际可达的节点地址和证书名。管理目录必须是新目录。
2. 只在受信任的管理机上签发。运行目录只放服务端配置、用户表和需要的邀请。安全保存签发目录，勿向客户端发送 `issuer.json` 或 `server.json`。

```sh
umask 077
bin="$PWD/lyris-linux-amd64"
chmod 755 "$bin"
admin="$HOME/lyris-authority"
"$bin" init --dir "$admin" --addr proxy.example.org:4433 --server-name proxy.example.org
"$bin" users add phone --dir "$admin"
"$bin" node "$admin/phone.json" --qr "$admin/phone.svg"
```

3. 按 [Linux 教程](docs/deploy.md) 启动前台进程、systemd 或 Docker Compose 服务。按需允许获授权客户端访问 UDP 和 TCP 4433。默认拒绝本机、私网和常见云元数据目标。请先核对出口防火墙。
4. 安装 `Lyris-v0.2.0-arm64-v8a.apk`。从可信渠道导入设备专属的 `phone.json`，或使用[一次性邀请](docs/config.md)。上面的 SVG 是含设备私钥的敏感导出，宜在可信离线设备上展示或转为位图。先验证本地代理，再按 [Android 指南](client/android/README.md) 准备恢复脚本和开启 Root。Root 接管无需 Termux 或额外模块。免 Root 设备可选择 VPN 并允许系统授权。
5. Linux 客户端将个人配置放入独立 0700 目录并设置为 0600。进入该目录运行 `lyris client phone.json`。默认混合代理为 `127.0.0.1:1080`，DNS 为 `127.0.0.1:1053`。用 `lyris status control.sock` 查看真实连接、`lyris stop control.sock` 停止。透明模式会关闭上述两个独立端口。

## 设计和使用

| 文档 | 内容 |
| --- | --- |
| [架构](ARCHITECTURE.md) · [技术调研](docs/research.md) · [决策](DECISIONS.md) | 进程边界、开源项目具体版本和许可证、设计依据 |
| [Lyris Protocol 1](docs/protocol.md) · [纠删码](docs/fec.md) | 握手、帧格式、兼容性、FEC、拥塞控制和预设 |
| [配置](docs/config.md) · [JSON Schema](configs/README.md) | 完整的本地启动示例、凭据轮换、CLI 与 Unix 控制接口 |
| [路由](docs/routing.md) · [DNS](docs/dns.md) | 规则组合、GeoIP、域名集合、FakeIP、解析路径和故障切换 |
| [部署](docs/deploy.md) · [操作手册](docs/operations.md) | 服务部署、链式代理、故障排查和回归验证 |
| [Android](client/android/README.md) · [应急恢复](client/android/scripts/recover-android.sh) | 原生客户端构建、使用、权限、透明代理和恢复 |
| [开发](docs/development.md) · [安全](SECURITY.md) · [测试报告](TEST_REPORT.md) | 编译、复现、已知边界和审查结果 |
| [网络实验](benchmarks/README.md) · [全链路实测](benchmarks/FULLCHAIN.md) | 回环传输、丢包模拟、原始数据及测量限制 |
| [进度](PROGRESS.md) · [路线](PLAN.md) · [变更](CHANGELOG.md) | 当前状态和后续验收 |

原始代码权利保留见 [LICENSE](LICENSE)。第三方组件遵循各自许可，详见[依赖说明](docs/development.md)。默认无分析遥测、广告或自动订阅刷新。
