# Lyris Android

## 0.3.21

使用 Root 全局代理、自动 DNS 且未共享网络时，「设置 → Root 接管方式 → 返回 IPv6 地址」默认开启。若网页长时间等待，停止代理后可关闭此项、保存并重启。此时自动 DNS 只返回 IPv4 合成地址。IPv6 流量仍会被接管，出口服务器独立解析域名。自定义 DNS、私人 DNS 和应用内 DoH 不受该开关控制。诊断页可查看网络重置次数。

For device-wide Root proxy mode with automatic DNS and no tethering, Settings → Root driver → Return IPv6 addresses controls synthetic AAAA replies. Turning it off keeps IPv6 interception and exit-side resolution intact. The switch does not affect custom resolvers, Private DNS or in-app DoH. Diagnostics show the network reset count.

旧配置保留原驱动。若节点测速正常但应用不通，停止代理，选择「设置 → Root → Root 接管方式 → Root TUN」，保存后启动。首次使用请保留恢复脚本。Root TUN 不使用 Android VPN 授权、透明套接字或 eBPF，不支持共享和按应用规则。要共享热点请改回 TPROXY。Root 权限或内核不支持时会报告失败，不会悄悄改用其他模式。

Existing profiles keep their driver. Stop the proxy and choose Settings → Root → Root driver → Root TUN, save, then start. Root TUN requires a working kernel TUN device and dual-stack policy routing. Use TPROXY for tethering or per-UID rules.

[查看 Root 设置](../../docs/screens/main/settings-root.png)。首次安装默认 VPN，升级沿用已保存的模式。HTTPS 入口使用 [专用链接与 H2/H3 选择](../../docs/https.md)。Root 模式在设置里选择驱动。TPROXY 可单独开启 Wi-Fi、USB、蓝牙或以太网共享，默认全部关闭。先在系统里开启共享，再启动 Lyris。只接受系统报告为正在共享的下游，选择后若没有可用接口则启动失败。共享设备可能使用你的节点，请仅限可信网络。下游变化后检查状态，必要时重新启动。手机本地服务、DHCP 和链路本地地址不接管。

bpf2socks 为实验性独立子进程，要求内核、cgroup、bpffs、SELinux 和 Root 策略均允许。它不支持共享，不会因探测失败自动改用另一个驱动。尚未验证 Realme / KernelSU。请先保留恢复脚本。独立构建前运行 `scripts/build-bridge.sh`，完整构建已包含此步。

Fresh installs default to VPN. TPROXY can opt into already active and trusted tethering interfaces. Start tethering first, then start the daemon. Recheck after downstream changes. Experimental bpf2socks requires cgroups, BPF filesystem access and compatible device policy. It excludes tethering and fails closed on unsupported setup. The APK ships the standalone GPLv3 binary and source in `assets/bpf2socks-source.tar`.

[bpf2socks e95363c](https://github.com/Asterisk4Magisk/bpf2socks/tree/e95363ca969deee058742dfcd9bda5a88d2031c8) · [Pinned build and changes](scripts/build-bridge.sh)

原生 Kotlin、Jetpack Compose 与 Material 3 客户端。最低 Android 10，目标 Android 17（API 37），仅 ARM64。使用独立的 Lyris Rust 可执行文件。系统安装器将它提取到只读原生库目录，普通代理进程使用应用 UID，Root 守护进程仅在明确开启透明接管后启动。单 APK 无需其他模块或 Termux。

## 传输选择与升级

首次导入 `lyris://s/` 短链接时，在 10 分钟内确认服务器地址并兑换。安装脚本签发的短链接默认选 TCP。旧节点可直接编辑，无需重装。

打开「节点 → 编辑 → 传输方式」，选 TCP、UDP · QUIC 或自动，保存到该节点。自动模式先尝试 QUIC，路径超时才回退 TCP。TCP 模式也能转发应用的 UDP 数据报。通过链路连接时，第一跳使用入口节点选择，后续每一跳使用 TLS/TCP。TLS 验证名称要与证书匹配，不能随意填第三方站点。

节点卡片的「建连」包含节点解析、隧道建立、出口连接及 Cloudflare TLS 握手。「HTTPS」为同一 TLS 连接上的 204 请求延迟中位数。两项分开计时。HTTPS ×N 表示成功的 204 请求次数，多次成功时显示最小到最大耗时。

Root TPROXY 在未启用共享和 UID 过滤且内核支持时，用 IPv4 REDIRECT 接收已标记的 TCP 连接。其他流量继续使用原来的 TPROXY 策略。UDP DNS 的“已发出”表示守护进程成功调用系统发包接口，无法证明请求应用已接收。TCP 出站计数不包括 53 端口。强行停止、系统冻结、更新或重启手机仍可能中断代理。

Root 全局代理在未开启共享、DNS 设为自动时，先为应用分配短期临时地址（FakeIP，TTL 5 秒），连接时由出口节点解析原域名。域名节点本身仍需能被引导解析。若应用不接受临时地址或使用严格 DNSSEC，进入「路由 → 域名解析」选择「代理」，关闭 FakeIP 并保存。切换后部分应用可能仍缓存旧地址，需要重新建立连接。

Root 能测延迟但网页打不开时，在「状态」查看累计接管会话和 UDP DNS 查询 / 失败。打开几个新网页后，若会话一直为零，检查应用范围和接管驱动。若查询和失败同步增加，检查上游 DNS 与节点连通性。私人 DNS、应用加密 DNS 和缓存命中都可能使 UDP DNS 查询数保持为零。节点测速独立发起，不验证系统流量接管。

Root 模式切换节点、规则、DNS 和性能预设时优先热更新，已有连接可能沿用旧节点。要马上断开旧连接，手动停止后重连。若启动失败，请查看「状态 → 事件日志」中的阶段，分享时请勿附带节点链接或私钥。

## 当前 main 的操作入口

| 页面 | 常用操作 |
| --- | --- |
| 节点 | 右上角加号导入，点节点选择，右下角启动。长按后依次选择节点可以创建链路。 |
| 路由 | 选择流量模式，修改域名解析，打开连接诊断。其他出站在高级设置中。 |
| 状态 | 查看本次运行、流量和延迟。点实时连接查看明细，事件日志和内核诊断也在这里。 |
| 设置 | 切换本地、Root、VPN，调整性能和外观，管理权限、备份与紧急恢复。 |

## 安装与使用

1. 在可信电脑核对 APK 的 SHA256 和签名。调试版与正式版使用不同证书。升级前先停止代理，确认网络恢复，导出加密备份。
2. 首页右上角点加号，粘贴服务端生成的 `lyris://enroll/` 一次性邀请、单个或多行 `lyris://v1/` 私密节点链接，或打开客户端 JSON、节点文本或二维码图片。空列表可直接从剪贴板导入。核对预览后确认。邀请会发起一次联网注册。客户端 JSON 只导入节点，忽略监听、路由及提权设置。
3. 有节点后可按名称、分组或地址搜索。分组标签仅筛选列表。点击节点名称选择节点。全局直连时先确认是否切换到全局代理。右侧三个按钮依次为分享或复制、编辑、删除。长按进入多选，可批量测速或删除。节点编辑可修改地址、端口和 TLS 验证名称。以证书中的服务名作为 TLS 验证名称，变更连接地址无需更改验证名称。右下角秒表通过各个单节点访问 https://cp.cloudflare.com/generate_204，在同一 TLS 连接上最多采样三次并显示中位数。单次计时为 TLS 建连后从发送请求到收到 HTTP 204 状态行的耗时（不含建连，不能验证其他应用的 Root 接管）。节点出口无法访问该地址也会显示失败，电源键启动或停止。多选模式下只测试选中的节点。测速使用当前性能预设，参数变更会清空旧结果。重测会清空目标节点的旧结果，最多同时测三个节点，任一完成就开始下一个。状态页 RTT 是实际内核统计。手动更新 HTTPS 订阅可读取每行一个节点或含 nodes 的客户端 JSON，不跟随跳转。同名节点会被替换，未填分组时沿用旧分组，缺失的旧节点保留。分享单节点链接或二维码会包含客户端私钥，优先分配新邀请。
4. 长按首个节点，按顺序再选 1 至 3 个，点链路图标。也可在加号菜单点“新建链路”或“链式代理”。草稿确认前不会切换出站。点击路径上的名称选择已有节点。用“添加中继”和上下箭头将 2 至 4 个不同节点按入口、中继、出口排序，保存并激活。首跳采用节点自身传输，后续每跳 TLS/TCP。中间服务器必须可达下一跳且没有配置服务端 `next`。激活后 `proxy` 出站和默认代理 DNS 经链路转发，指定名称的出站仍按规则单独选择。链断开时不降级到单节点或直连。需停用后再删除活动链，先移除引用再删除成员。复制链路只复制名称与顺序。
5. 在“路由”选择全局代理、规则、大陆直连或全局直连。大陆直连使用 APK 随附的独立离线规则，默认 DNS 经代理。分流模式下展开“自定义规则”可添加例外。全局模式下从“高级设置”进入规则列表。大陆直连优先应用这些例外，规则分流按顺序匹配，两种全局模式均暂停例外。点按常用的单条件规则可编辑，也可上下排序，删除前会要求确认。组合条件和端口范围保留在 JSON 中。编辑规则保留当前模式。高级 JSON 可配置 SOCKS5、HTTP CONNECT 出站及自定义 DNS 分流。选择系统、代理、DoH 或 DoT 时注意检查解析路径，使用加密 DNS 时按界面填写引导 IP。自定义 DNS 覆盖默认选择。路由诊断可离线匹配或显式发起解析。
6. 默认本地代理模式在 `127.0.0.1:1080` 提供 HTTP、SOCKS5 混合入口，DNS 在 `127.0.0.1:1053`。设备上的其他应用也可能访问这些端口。本地模式不会修改系统代理。Android 17 连接局域网节点可能需要在设置中授权。先在本地模式确认节点正常。
7. 停止会话后可以在“设置 → 接管方式”切换。VPN 首次启动时通过系统授权，使用双栈 TUN，系统撤销授权会停止会话。VPN 和本地模式使用 Android 前台服务，支持从通知停止。VPN 与 Root 互斥，均关闭额外的本地代理和 DNS 端口。私人 DNS 或应用自带 DoH 可能绕过普通端口 53 解析。
8. 启用 Root 前保存下方恢复脚本，关闭其他 VPN，确认 KernelSU 允许授权。Root 经 TPROXY 接管本机流量，可按需绕过局域网。内核按规则接管，独立 Root 守护进程管理规则和套接字，使用应用 UID 的 Rust 核心处理 DNS、加密与转发。前台服务保留通知和网络监听。退出界面不会主动停止代理。再次打开应用或快捷设置磁贴可通过私有控制套接字发现会话并停止。Root 接管不依赖 VpnService。厂商对进程的限制仍可能终止守护进程。
9. 网络配置保存前会执行原生校验。运行中的网络配置变更会重启会话并中断已有连接。只调整分组、保存备用链、重命名链路、在全局模式编辑暂停的规则、切换主题、语言和开机选项都不会重启会话。开机启动默认关闭，取决于系统是否允许解锁后启动服务，无法代替 VPN 或 Root 授权。受限旧配置须手动确认迁移到本地模式，关闭系统接管和开机启动，含已停用条件的旧规则列表会清空。

## 安全与恢复

- 本地配置使用 Android Keystore AES-256-GCM，存储在应用私有非备份目录。通过标准输入传入内核。控制 UDS 校验对端 UID。事件仅保留 100 条状态码，诊断导出不包含目标、节点或凭据。
- 备份采用独立的随机盐、PBKDF2-HMAC-SHA256（600000 次）和 AES-GCM。请保存独立的高强度密码，恢复会覆盖现有配置，关闭 Root、VPN 与开机启动。
- 停止后网络异常，使用“设置 → 紧急恢复”。若界面不可用，保留 APK，从可信电脑将 `scripts/recover-android.sh` 传入设备并在已授权的 Root shell 中用 `sh` 运行。脚本仅定位当前用户安装的 Lyris 并调用 `recover UID`，要求安装来源可信且未被替换。成功恢复前不要卸载或清除数据。无需清空防火墙或关闭 SELinux。

## Build and test

Use Linux x86-64 with JDK 21, Rust and its `aarch64-linux-android` target. Install official Android SDK platform 37.0, Build Tools 37.0.0, Platform Tools and NDK 29.0.14206865. Set `ANDROID_HOME` and optionally `LYRIS_NDK_HOME`. Run from this directory.

```sh
./scripts/build.sh
# If the ARM64 Rust core already exists
./gradlew :app:testDebugUnitTest :app:assembleDebug
./scripts/verify-apk.sh
# Device smoke test, opt in on a dedicated handset
ANDROID_SERIAL=serial ./scripts/device-smoke.sh
```

The build packages `../../target/aarch64-linux-android/release/lyris` as `lib/arm64-v8a/liblyris.so`. Override with `-PlyrisCore=/absolute/path/to/lyris` then pass the same absolute path to the verifier. The debug APK is under `app/build/outputs/apk/debug/`. The verifier checks APK signing, ZIP alignment, exact embedded bytes and AArch64 PIE LOAD segments. Use a separate owner-controlled production signing process. Never check in private signing keys.

The build runs Android Lint against the minimum Android 10 API. The Robolectric VPN conflict checks run on API 29 and API 37. The JVM suite exercises input boundaries, URI and backup round trips, chain invariants, restricted profile migration, DNS presets, offline rule integrity, sampling, network transitions, throughput calculations and Robolectric API 37 UI navigation. Images generated by the host renderer go in `app/build/reports/lyris-ui/`. The test handset script installs and launches the debug app without requesting root or activating interception. Test a clean install with no secrets on an authorized handset before relying on this build.

## First use

On main, the four tabs are Nodes, Routing, Status and Settings. Open Status for live connections, logs and diagnostics. Use the plus button in Proxy nodes to import from the clipboard, files, QR images, text or HTTPS subscriptions. Check the preview before enrolling. An invitation will contact its issuer. Paste one or more private links, load a QR image or open a client JSON file to import just its nodes. HTTPS subscription refresh is manual, follows no redirects and merges by name. Old nodes absent from the update stay in place. Leaving the group blank preserves local groups. Sharing a node includes the client's private key. Prefer a fresh invitation. Filter by group, search, edit host and port, or set the TLS server name to match the certificate. Probes use the current transport preset and custom parameters. Changing them clears previous timings. Retesting clears the targeted results and runs up to three probes concurrently. The speed button requests https://cp.cloudflare.com/generate_204 through each listed node. Setup includes dialing the node, opening the tunnel and completing Cloudflare TLS. HTTPS reports the median of up to three requests on one TLS connection. The card also shows the number of valid responses and the range for multiple samples. Timing starts after TLS setup and ends at the HTTP 204 status line. An unreachable endpoint fails the test. This does not check Root interception of other apps.

Long-press the entry node, select the next nodes in order and tap the chain icon. The plus menu also offers New chain or Proxy chains. Pick two to four different existing nodes in order from entry through any relays to exit and activate the saved chain. The entry uses its configured transport. Later hops use TLS/TCP. Each intermediate server must reach the next one and have no server-side `next`. The `proxy` outbound and default proxied DNS follow the active chain. Explicitly named routes keep their own destination. A failed chain does not fall back to a single node or to direct access. Disable the active chain before deleting it and remove references to any member before deleting a node. Copying a chain copies only the ordered names.

Routing has global proxy, rule, mainland direct and global direct modes. Mainland direct uses the separately licensed offline rules bundled with the app, with proxy DNS by default. Expand Custom rules to add exceptions. They take precedence over mainland classification and are paused in both global modes. Tap a simple condition to edit it in place. Use JSON for compound conditions and port ranges. Removal needs confirmation. Saving preserves the selected mode. DNS Auto follows the mode. Root global proxy without sharing uses temporary addresses (FakeIP, TTL 5 seconds) and resolves the original hostname at the exit. Select Proxy DNS with FakeIP off for real addresses. Advanced contains other outbounds and the inactive rule list in global modes. You can also set a system resolver, proxy DNS, DoH, DoT or a custom resolver rule set. Custom DNS overrides automatic selection. Supply bootstrap addresses for encrypted DNS as prompted. The diagnostics page can test a route offline or explicitly send a query. Applications with built-in DoH and Android Private DNS may bypass ordinary port 53 resolution.

Try local mode first. It listens on loopback port 1080 for HTTP and SOCKS5 and port 1053 for DNS by default. Other apps on this device can reach those ports. Grant local network access if an Android 17 LAN node requires it. Stop before switching modes. The two device-wide modes close the local listeners. VPN needs explicit Android consent and a running foreground service. Android can revoke its dual-stack tunnel. Local mode also uses a foreground service. For Root, keep a recovery script handy, disconnect other VPNs and enable KernelSU access. A separate Root daemon owns the rules and sockets. The app-UID Rust process handles DNS, encryption and forwarding. The foreground service monitors network changes and exposes the Stop action. Closing the UI leaves the daemon running. Reopen the app or the Quick Settings tile to rediscover the session through its private socket and stop it. OEM restrictions may still kill it. Root interception does not rely on VpnService.

Changing the active network configuration restarts the session and closes existing connections. Group changes, inactive chain edits, chain renames and paused rule edits leave the session running. Boot startup is opt-in, subject to Android restrictions and existing grants. Profiles with retired interception restrictions require explicit migration to local mode. The migration leaves interception and boot startup off and removes any rule list containing retired conditions.

The app uses Android Keystore, private atomic profile storage, stdin for sensitive config and UID-checked Unix sockets. Password backups use PBKDF2-HMAC-SHA256 with 600000 iterations and AES-GCM. Restoring overwrites the local profile and disables automatic startup, VPN and Root. Session events stay in a bounded in-memory log. Diagnostic exports omit destinations, node names and client secrets.

If networking fails after stop, open Settings and run Emergency recovery. If the UI is unavailable, keep the trusted APK installed, transfer `scripts/recover-android.sh` from a trusted computer, and execute it with `sh` in an authorized root shell. It resolves the current user's installed APK and UID and invokes only its native recovery command. Do not flush system firewall rules, disable SELinux or uninstall before cleanup.

## Real-device verification

Use an isolated test profile and a separate management connection. Save the recovery script before enabling interception. Record the kernel version, Android build, SELinux state, Private DNS mode, app UID, IPv4/IPv6 policy rules and firewall before startup. Do not export unrelated rules or real destination details in public reports.

- Compare local, VPN and transparent modes on controlled dual-stack HTTPS and UDP endpoints. Repeat cold first access, with RealIP and FakeIP, then compare browser errors and DNS, route and endpoint traces without assuming a cause.
- Exercise VPN grant denial and revocation, detached daemon reattachment, native DNS, Private DNS, LAN access, dual SIM, tethering, Wi-Fi/cellular transitions, standby, wake, startup and stop. Verify DNS and traffic independently. Verify recovery using a fresh connection and measure it separately from any surviving connection.
- Repeat start and stop and test interrupted startup, revoked root and killed processes. Confirm the baseline firewall and policy routing after each cleanup and check unaffected applications. Recover using the independent script if necessary.
- Inspect both display themes, AMOLED, dynamic and custom colors, larger text, screen rotation, TalkBack, predictive back, battery use and frame timing. Host screenshots cannot establish physical device compatibility or refresh rate.

## 界面与生命周期回归

`ScreenTest` 在宿主机以 Robolectric 的 Android 17 框架和原生图形渲染器启动实际 `MainActivity`。窗口为 411 × 890 dp 和 340 × 740 dp，均为 xhdpi，保留 `FLAG_SECURE`。覆盖导入与取消、四页导航与连接明细返回、Root 确认与取消、性能预设、Activity 重建、中文、AMOLED、链路选择和排序、DNS 编辑、分组与搜索、多选、列表滚动后操作按钮可达性。链路截图使用仅存在于测试进程内的保留示例域名。不会生成虚假流量、建立代理或启动系统接管。

```sh
./gradlew :app:testDebugUnitTest --tests 'org.lyris.client.ScreenTest'
ls app/build/reports/lyris-ui/
```

构建脚本会运行 Android Lint。VPN 冲突监听器分别在 API 29、37 的宿主框架下检查请求过滤条件，覆盖 Android 10 的兼容分支。

统计仅在需要的可见界面轮询。状态和诊断使用摘要，进入实时连接后读取列表，省电预设将采样间隔从一秒调整为两秒。其他界面重新获得焦点时可确认守护进程状态，此后通过文件事件观察控制套接字移除。宿主渲染无法验证真机系统栏、OEM 权限弹窗、120 Hz、Keystore、KernelSU、网络切换或耗电。

## Node controls

Tap a row to select a node. In Direct mode, confirm the switch to Proxy first. Group filters and text search leave the active route unchanged. The three inline actions open sharing, editing and removal. Use the stopwatch for individual authentication timings and the power control to start or stop. Long-press to test or remove multiple selected nodes. From the plus menu choose Proxy chains, tap a name to replace a hop and use the arrows to change its position. Add relay inserts a hop before the exit. The chain list shows the saved order.

## Host rendering scope

The Robolectric Android 17 native renderer captures the actual Compose activity at 411 × 890 and 340 × 740 dp (xhdpi), with secure-window protection enabled. The screen test covers navigation, import cancellation, root confirmation, performance options, activity recreation, Chinese, AMOLED, chain selection and ordering, DNS editing, group filtering, search and batch selection. Narrow layout checks compare the list and control bounds before and after scrolling. Reserved example domains are in-memory UI fixtures only. The test does not generate traffic statistics or operate the network. Only visible statistics screens poll the core, every second or every two seconds with the power profile. Status and diagnostics request summaries. Only Live connections requests connection details. Other visible screens revalidate a daemon on resume and watch socket removal events. Device behavior and battery consumption require separate measurements.

## 正式签名与发布 / Release signing

从仓库根目录构建 ARM64 内核并在 client/android 执行 `./gradlew :app:assembleRelease`。签名目录位于仓库外，包含别名 lyris 的 PKCS12 文件 lyris.p12 及权限 0600 的 password。设置 LYRIS_SIGNING_DIR 为绝对路径后，运行 `client/android/scripts/sign-release.sh v0.2.0`。它验证版本、签名指纹、非调试标志、原生库和哈希。调试版签名不同，切换前先备份配置，停止代理并确认恢复系统网络。

For tag automation, protect version tags and restrict repository write access. Configure Actions secrets LYRIS_KEYSTORE_BASE64 (base64 of the existing PKCS12 file) and LYRIS_KEYSTORE_PASSWORD. Set repository variable LYRIS_AUTO_RELEASE to true. Increment versionCode and versionName before pushing a matching vMAJOR.MINOR.PATCH tag. After verification, the workflow signs and publishes only the release APK and SHA256SUMS. Keep a separate offline key backup. Never commit the key or password.
