# Android Root 独立守护

[English](daemon.en.md) · [客户端](../client/android/README.md) · [配置](config.md) · [设备验收](operations.md)

## 启动、接管与停止

在有授权的测试机上，先保存 [紧急恢复脚本](../client/android/scripts/recover-android.sh)，保持独立 USB 控制通道。停止其他 VPN，使用本地模式验证节点。随后在应用内选择 Root 模式，启动并允许 KernelSU 授权。Android 必须同时具备 IPv4 和 IPv6 接管能力。启动时会检查透明套接字、系统工具、现有 mangle 表、路由、监督锁与可能冲突的隧道接口。无法满足条件时会拒绝启动或回滚。

接管默认覆盖本机应用的 TCP、UDP，排除 Root、Lyris 自身、回环与已知特殊地址。可选择绕过局域网普通流量，传统 DNS 仍按端口 53 处理。Android 界面没有按应用选择代理的开关。热点转发流量不经过本机 OUTPUT 链。Private DNS、应用自带 DoH 和系统解析器可能使普通 DNS 接管无法看到原始查询。

应用发起 `lyris daemon ABSOLUTE_GUARD_SOCKET APP_UID`，需要局域网绕行时附加 `--lan`。进程以标准输入接收至多 1 MiB 的完整 UTF-8 客户端 JSON。不要将秘密写入参数、环境、临时文件、终端历史或日志。命令成功仅表示已递交。必须等到与应用同 UID 的 0600 套接字 `control.sock` 返回 `transparent=true` 才表示规则已就绪。该标志不证明节点可达，需另测授权的目标。

关闭界面后，守护进程的生命周期独立于启动命令与界面进程。重开应用通过本地控制套接字查看状态。点击停止或以该应用 UID 发送单行 `stop` 请求。停止动作会收尾连接并撤销规则，控制套接字可能先于撤销结束消失。再次启动会为旧守护进程的回滚预留 15 秒。配置经管道传入，切换配置需要停止后重启。

## 权限与故障边界

- 启动器用独立管道转交配置。新会话使用 `setsid`，不依赖应用的输入输出管道。Root 监护进程只负责子进程、透明套接字、策略规则及回滚。子进程在读取配置前设置应用 UID 和 GID，清除继承的组和 capabilities，Android 仅保留网络组 AID_INET，启用 `no_new_privs` 并关闭 core dump。Root 不解析用户配置，也不把配置写入磁盘。
- 应用目录必须为安装包的 `noBackupFilesDir` 且权限 0700。子进程以此为工作目录读取离线规则。只允许同目录的 `guard.sock` 和 `control.sock`。双方检查 Unix 对端身份，守护进程还核对首次健康连接的子进程 PID。透明模式关闭额外的 HTTP、SOCKS5 和 DNS 本地端口。
- 安装前记录引导代次、随机链名、保留标记位、策略优先级、路由表及端口。系统范围的锁串行化安装与清理。先建链和策略，最后挂接 OUTPUT。撤销只按登记的具体规则删除，使用协议号 242 标识本地路由。若其他软件向链中新增条目，将保留条目与恢复记录并报告清理不完整。跨重启不会使用旧表号删除新规则。
- 内核退出后，健康连接关闭并触发回滚。守护进程突然退出时，独立观察进程通过管道 EOF 请求回滚，子进程接收父进程退出信号。观察进程未覆盖内核、监护进程和观察进程同时被杀的场景。网络异常时使用应用紧急恢复或在可信 Root shell 中执行恢复脚本。恢复完成前不要卸载 APK、清空数据、重置系统防火墙或关闭 SELinux。
- 在内核允许时，守护进程被动订阅路由、地址与链路通知。合并 450 毫秒内的事件后，通知内核重查路径并清理 DNS 缓存。检测到名称以 tun 或 wg 开头的隧道接口时停止接管。该检查是启发式的，无法识别全部 VPN。系统禁止 netlink 时仍可由应用发送 `network`。切网可能中断已有流量。

## 验证范围

Debian 13 开发机先构建本机 Linux 版本，预装 iproute2、iptables、OpenSSL、Python 3 与容器运行时，确保本地已有可信的 `debian:13-slim` 镜像。下面的隔离测试不装载宿主机目录到容器，不对宿主网络增删规则。镜像不会自动拉取。

```sh
cargo build --locked --bin lyris
scripts/test-tproxy.sh
python3 tests/recovery.py
python3 tests/daemon.py
```

命名空间脚本验证 IPv4 接管、首包、源端口复用、套接字与撤销。若内核缺少 IPv6 mangle 表，IPv6 测试只验证透明套接字、原始目标和策略路由。恢复测试使用隔离文件树覆盖损坏记录与外部规则保留。独立守护测试在无外网的容器内使用独立应用 UID 和成对虚拟网卡。测试所需 NET_ADMIN 只授予测试容器。脚本在容器内生成一次性 localhost 证书。独立应用 UID 向受接管的 53 端口查询 A 记录，首次连接合成地址时保留 TLS 1.3 证书链与主机名校验，随后验证 HTTP 请求和完整响应。UDP 回显使用相同合成地址和独立端口，逐字节核对 1、1200、4096 字节数据包及回包来源。该用例使用客户端直连出站，覆盖透明接管和 FakeIP，不包含公网或远端 QUIC。可用 `LYRIS_BIN` 覆盖两个 Python 脚本使用的本机二进制路径。

Linux 验证无法确认 Android 的 SELinux 进程域、厂商进程组策略、KernelSU 行为、双卡、Doze 或电池表现。改变 UID 不保证切换到 Android 应用 SELinux 域。不要通过降低安全策略解决兼容性问题。真机需确认正常关闭界面、进程回收、系统强制停止与升级 APK 时的表现，逐次验证独立恢复。升级前应先停止代理。

### 应用退出验收

仅在已授权且能通过 USB 紧急恢复的设备上，显式指定 ANDROID_SERIAL。停止接管后执行 `scripts/device-check.sh before`，启动 Root 后执行 `scripts/device-check.sh running`。关闭控制器界面并确认其进程退出，再执行 `scripts/device-check.sh detached`。该命令只检查进程与双栈规则，不能证明转发仍可用。还需从另一个应用对受控 HTTPS 和 UDP 端点实际发包，并由自己的服务端核对出口。重新打开 Lyris，确认可直接查看并停止会话，最后运行 `scripts/device-check.sh after`。若厂商系统保留缓存进程，请记录为未验证。脚本不会强行停止应用。
