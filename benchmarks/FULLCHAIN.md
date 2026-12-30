# 全链路 TCP 基准 · Full-path TCP benchmark

[中文实测报告](fullchain-debug/report.md) · [English report](fullchain-debug/report.en.md) · [Raw JSON](fullchain-debug/results.json)

## 复现

在仓库根目录使用 Python 3.11 或更高版本和已构建的 Linux 可执行文件。默认使用 `target/debug/lyris`。先确认系统允许绑定 IPv4 回环端口并读取自身子进程的 `/proc` 记录。测试无需 Root，也不会修改路由或防火墙。若系统不允许设置子进程的处理器亲和性，使用 `--no-pin` 并在报告中注明。

```bash
python3 benchmarks/fullchain.py --out target/benchmarks/debug-run
LYRIS_BIN=/absolute/path/to/lyris python3 benchmarks/fullchain.py --out target/benchmarks/release-run
```

每次指定新的输出目录以保留之前的数据。脚本会复制当前二进制快照，记录版本与文件 SHA-256，再按顺序运行 TCP 直连、单跳 QUIC、单跳 TLS/TCP、双跳 QUIC、双跳 TLS/TCP。每个代理路径都会重新生成凭据，在回环地址启动真实客户端和服务端。双跳使用独立中继身份并要求中继与出口分别上报精确的字节数。只有测试出口会显式允许访问回环目标。临时密钥和配置不进入输出。

默认每个方向传输 3 轮，每轮 8 MiB，持久连接测量 128 个回显往返。用 `--rounds`、`--mib`、`--pings` 调整。每个测试服务端固定在单个逻辑处理器，中继和出口在条件允许时使用不同逻辑处理器。客户端与 Python 负载程序沿用可用处理器集合。没有强制内存或带宽上限。首次记录时主机还在并行编译其他构建目标，运行数据受调度与竞争影响。调试构建结果只能说明该二进制在所记录条件下的表现。

## Reproduction

Use Python 3.11 or later and a built Linux executable. Run the commands above from the repository root. The default executable is `target/debug/lyris`. The test requires IPv4 loopback sockets and access to the child processes' own Linux `/proc` records. It changes no firewall or route and needs no root privileges. If processor affinity is unavailable, pass `--no-pin` and label the resulting measurements accordingly.

Select a new output directory each time. The script snapshots the executable and records its version and SHA-256. It runs direct TCP, single-hop QUIC, single-hop TLS/TCP, two-hop QUIC and two-hop TLS/TCP in that order. Each proxied path starts a new real client and servers with fresh credentials. Two-hop paths authenticate independently at each server and check the exact byte counts from each account. Only the local exit is provisioned to permit the loopback target. The output excludes keys and runtime configuration.

Defaults are three 8 MiB transfers per direction and 128 persistent echo probes. Override them with `--rounds`, `--mib` and `--pings`. Each server uses one logical CPU, with separate CPUs for relay and exit where possible. The client and Python workload retain inherited CPU affinity. There is no memory or bandwidth cap. Concurrent builds on the shared host can affect scheduling and the first recorded samples. The debug results describe the specific binary and conditions in the report.

## 首轮观测 · Initial observation

调试构建首轮共验证 240 MiB 的有效负载和 640 次持久连接回显。直连冷连接单次测得 135.759 ms，后续五次连接的中位数为 0.211 ms。此冷样本同时包含 Python 首次调用连接 API 的开销和共享主机的调度等待。请勿用这一差值估算代理协议成本，也不要将本轮吞吐率作为 100 Mb/s VPS 的验收结论。

The debug run verified 240 MiB of bulk payload and 640 persistent-connection echoes. The first direct connection measured 135.759 ms, compared with a 0.211 ms median for five subsequent connections. That single cold sample includes first use of Python's connection API and shared-host scheduling time. It cannot isolate protocol overhead or establish capacity on a 100 Mb/s VPS.

## 交付二进制 · Distribution binary

[完整结果](fullchain-release/report.md) · [English results](fullchain-release/report.en.md) · [JSON](fullchain-release/results.json)

使用 Linux AMD64 交付文件，release 配置的优化等级为 1，实际 SHA-256 记录于报告。工作环境同时执行其他构建与 QEMU 测试。服务进程固定单个逻辑 CPU，未给进程独占硬件，未限制到 100 Mbps 或 512 MiB。此实验不比较第三方代理，也不支持根据单次回环结果调整公网默认协议。

This run used the exact AMD64 distribution binary, release profile with opt-level 1. Other build and emulation jobs were active. CPU affinity does not reserve hardware. No 100 Mbps network or 512 MiB limit was applied. The loopback experiment alone cannot establish which transport is best on a user's network.
