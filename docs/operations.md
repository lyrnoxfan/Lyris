# 运行、排障与验证 · Operations and troubleshooting

[配置](config.md) · [Configuration](config.en.md) · [Android](../client/android/README.md) · [独立守护](daemon.md) · [Supervisor](daemon.en.md) · [Security](../SECURITY.md)

## 链式代理 · Relay setup

在出口的签发机为中继单独签发身份。把生成的设备配置经受保护渠道送到中继管理机。中继另为终端签发独立身份。在中继管理目录运行以下命令。第一步的路径代表出口为中继签发的配置文件。不会把出口签发私钥或服务端私钥传给中继。

At the exit's authority, run `lyris users add relay01 --dir authority`. Synchronize the new exit user registry and reload it. Deliver only relay01.json privately to the relay administrator. Provision the end device from the relay's own authority. In a protected copy of the relay's configuration directory, assemble the next-hop configuration using the following commands. Apply the same procedure to additional authorized hops. Do not form a cycle.

```sh
umask 077
python3 - /secure/path/relay01.json <<'PY'
import json, os, sys
from pathlib import Path
cfg = json.loads(Path("server.json").read_text())
profile = json.loads(Path(sys.argv[1]).read_text())
if len(profile["nodes"]) != 1 or cfg.get("next") is not None:
    raise SystemExit("Expected a single exit node and no existing next hop")
cfg["next"] = profile["nodes"][0]
with open("relay-new.json", "x") as f:
    json.dump(cfg, f)
    f.flush()
    os.fsync(f.fileno())
PY
lyris check relay-new.json --server
```

检查后以服务用户的 0600 权限原子更新中继运行配置，发送 HUP 并检查日志。Docker 单文件挂载需要重建容器使其看到新 inode。TCP、UDP 和通过节点发出的 DNS 同走 next，终端不需要知道出口私钥。next 不可用时返回失败。代理客户端的多节点数组表示按顺序尝试，不会自动组成多跳。

Deploy the checked file atomically as the relay runtime server.json with mode 0600 and correct ownership. Signal HUP and check the log. Recreate containers that use individual file bind mounts after atomic replacements. The relay forwards stream, datagram and tunneled DNS operations to next. An unavailable next hop fails the operation. Client node arrays represent failover order. The last server applies target-address policy.

## 诊断顺序 · Diagnostic sequence

| 现象 | 验证方法和范围 / Checks and scope |
| --- | --- |
| HTTPS 首次失败 | 对同一测试站点分别用本地 SOCKS、CONNECT、透明模式做冷启动。记录 DNS 答案、规则编号、目标端口与时间，分开测试 HTTP/2 和 HTTP/3，保留证书验证。Compare cold HTTPS using SOCKS, CONNECT and interception. Separate HTTP/2 from HTTP/3. The test suite checks early bytes and cold FakeIP TLS. It cannot establish the cause of an earlier browser error. |
| FakeIP 首次连接 | `lyris route` 解释域名规则，运行时状态检查实际节点。检查 DNS 缓存、租约过期和 Private DNS，陈旧虚拟地址必须拒绝。Compare the answer with current leases. The offline route command does not share live leases. |
| TCP 与 UDP 差异 | 分别核对策略、DNS 53、UDP ASSOCIATE 源地址和端口。Check both address families, QUIC DATAGRAM availability and local queue drops separately from path loss. HTTP upstreams do not transport UDP. |
| 切换网络 | 记录系统网络回调前后的事件和新连接耗时。CLI 可用 `lyris network control.sock` 请求路径复核。Test Wi-Fi to mobile and reverse, both SIMs, locked and unlocked. Recreate failed application sessions. |
| 停止后断网 | 检查残留，不要重置防火墙。先停止服务再用安装时同一受信二进制执行恢复，最后检查双栈。Stop normally, use the matching recovery utility and verify cleanup before uninstalling. |
| 耗电和唤醒 | 用相同负载比较关闭、自动和省电预设。区分有无流量、前台和熄屏，记录夜间电量变化、唤醒和 RTT。Compare off, auto and power saving under the same load. Record overnight wakeups and first requests after natural Doze. |
| 多跳顺序 | 每个服务端发送 USR1，核对独立账户流量；停掉中继验证没有静默直连。Check each account's counters, test a relay outage and compare DNS authority observations. |
| MTU 与 IPv6 | 分别核对 A、AAAA、IPv4 映射 IPv6 和双栈规则。使用隔离链路改变 MTU，比较按尺寸递增的 UDP 载荷、TLS 和 HTTP/3。Inspect ICMP packet-too-big delivery and address selection. Application fragmentation alone does not validate every path MTU. |

## RMX8899 设备验收 · Device acceptance

1. 只连接已授权的测试机，确认独立的 USB ADB 恢复通道、受信 APK、可用 KernelSU 授权和紧急脚本。保留设备原网络设置。禁止关闭 SELinux。Set `ANDROID_SERIAL` to an authorized device. Keep USB access and [recovery instructions](../client/android/README.md) available even when offline.
2. `client/android/scripts/device-smoke.sh` 安装测试包并启动界面，`scripts/device-check.sh before` 检查测试前状态，后者需要 ADB shell 的 Root 读取权限。先在本地模式验证授权节点，再从应用启用接管。The observer reads firewall state without modifying it. It requires shell Root in addition to the app's own grant.
3. `scripts/device-check.sh running` 验证两个地址族的 TCP 与 UDP 挂钩。用两个普通应用访问授权端点，核对默认接管与内核自身防环。关闭界面后复测连通性与系统 Private DNS，测试唤醒、切网及重开界面后的状态同步。Test two regular apps and verify that the core’s own traffic is exempt. Close the UI, exercise handoff and wake, then reopen the UI to check the same session. Observe the exit and device together. An installed hook alone proves no traffic behavior.
4. 正常停止后执行 `scripts/device-check.sh after`，核对本地与外部连接。重复启停，再在可恢复的测试设备上检查进程退出、授权失效及重启。Stop normally and verify cleanup, connectivity and repeatability. Test abrupt exit and permission loss only with independent recovery ready. Do not uninstall before cleanup succeeds.

以上为设备验收步骤。本地测试覆盖情况见 [测试报告](../TEST_REPORT.md)。Device results must be recorded separately from namespace or host-side UI tests.
