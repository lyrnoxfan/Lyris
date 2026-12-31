# Android Root 独立守护（bpf2socks）

[English](daemon.en.md) · [客户端](../client/android/README.md) · [配置](config.md) · [设备验收](operations.md)

Root 模式只保留 `bpf2socks` 一个实现。没有 TPROXY、Root TUN、自动回退、兼容模式或网络共享。

## 数据路径

应用流量 → bpf2socks 的 cgroup/socket eBPF 钩子 → 回环 token 地址 → 独立 `libbpf2socks.so` 桥接进程 → 同 UID 的 `guard.sock` → Rust 核心 DNS/TCP/UDP 转发 → 所选节点。

- Root 守护进程只在启动阶段检查 VPN/隧道冲突、选择路由标记和路由表、写入 IPv6 token 策略路由（`fd7a:7374:6572:6973::/64`），随后拉起并监督独立 bpf2socks 子进程；它不解析用户配置、不保存配置，也不处理应用数据面。
- 桥接进程通过 `flowMetadataToken` 认证每个 TCP/UDP 流，并把内核 eBPF 取得的 UID 与原始目的写入 TLV `0xe0`。核心用该 UID 做路由与统计，不依赖 `/proc` 扫描。
- SSH/应用 TCP 与 UDP、端口 53 DNS 均走同一条本地桥。核心持有 `max_connections` 预算；DNS 有独立备用名额。
- bpf2socks 配置开启私有/保留地址绕过；`--lan` 打开局域网旁路。Root 模式不支持热点共享或按应用规则。

## 启动、接管与停止

在有授权的测试机上，先保存 [紧急恢复脚本](../client/android/scripts/recover-android.sh)，保持独立 USB 控制通道。停止其他 VPN，使用本地模式验证节点。随后在应用内选择 Root 模式，启动并允许 KernelSU 授权。启动时检查 bpf2socks 的 cgroup/BPF 文件系统/Root 权限、策略路由、监督锁与可能的隧道接口冲突。无法满足条件时拒绝启动或回滚，不会改用其他接管方式。

应用发起 `lyris daemon ABSOLUTE_GUARD_SOCKET APP_UID`，需要局域网绕行时附加 `--lan`。进程以标准输入接收至多 1 MiB 的完整 UTF-8 客户端 JSON。不要将秘密写入参数、环境、临时文件、终端历史或日志。启动器通过独立管道等待 bpf2socks 探测、策略路由安装与桥接进程启动结果。某一步失败时直接返回对应的阶段。必须等到与应用同 UID 的 0600 套接字 `control.sock` 返回 `transparent=true` 才表示接管已就绪。该标志不证明节点可达，需另测授权目标。

关闭界面后，守护进程的生命周期独立于启动命令与界面进程。重开应用通过本地控制套接字查看状态。点击停止或以该应用 UID 发送单行 `stop` 请求会终止桥接进程、清理策略路由和控制套接字。再次启动会等待旧守护进程释放锁最多 15 秒。兼容的设置经同 UID 的私有套接字热更新；切换局域网策略、监听端口或连接上限仍需重新启动。

## 权限与故障边界

- 启动器用独立管道转交配置。新会话使用 `setsid`，不依赖应用的输入输出管道。Root 监护进程只负责子进程、bpf2socks 桥、策略路由及回滚。子进程在读取配置前设置应用 UID 和 GID，清除继承的组和 capabilities，Android 仅保留网络组 AID_INET，启用 `no_new_privs` 并关闭 core dump。Root 不解析用户配置，也不把配置写入磁盘。
- 应用目录必须为安装包的 `noBackupFilesDir` 且权限 0700。只允许同目录的 `guard.sock` 和 `control.sock`。双方检查 Unix 对端身份，守护进程还核对首次健康连接的子进程 PID。透明模式关闭额外的 HTTP、SOCKS5 和 DNS 本地端口。
- 安装前记录引导代次、随机链名、保留标记位、策略优先级与路由表。系统范围的锁串行化安装与清理。撤销只按登记的 IPv6 token 路由和规则删除；bpf2socks 子进程使用独立锁与 pin 目录清理。跨重启不会使用旧表号删除新规则。
- bpf2socks 进程、核心或守护退出时触发清理；守护突然退出时，独立观察进程通过管道 EOF 请求回滚。观察进程未覆盖内核、监护进程和观察进程同时被杀的场景。网络异常时使用应用紧急恢复或在可信 Root shell 中执行恢复脚本。恢复完成前不要卸载 APK、清空数据、重置系统防火墙或关闭 SELinux。
- 守护进程被动订阅路由与链路通知，合并 450 毫秒内的事件；只有默认出口（源地址、IPv4/IPv6 默认路由接口与网关）变化时才通知核心刷新路径与 DNS 缓存。检测到名称以 `tun` 或 `wg` 开头的活动隧道接口时停止接管；该检查是启发式的，无法识别全部 VPN。

## 验证范围

当前仓库的常规回归通过 `scripts/verify.sh` 运行。`tests/device_check.sh` 只验证只读 ADB 解析器；真机检查使用 `scripts/device-check.sh before|running|detached|after`，它核对 bpf2socks 的 IPv6 token 规则/路由与控制器进程状态。该命令只能证明规则存在，不能证明实际转发。

Linux 验证无法确认 Android 的 SELinux 进程域、厂商进程组策略、KernelSU 行为、双卡、Doze 或电池表现。改变 UID 不保证切换到 Android 应用 SELinux 域。真机需确认正常关闭界面、进程回收、系统强制停止与升级 APK 时的表现，逐次验证独立恢复。升级前应先停止代理；升级前若仍在运行旧版 TPROXY/Root TUN 会话，先停止并执行紧急恢复。
