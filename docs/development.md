# 构建和验证 · Development

## 主机环境 / Host

Linux x86-64，Rust 1.101.0、Cargo、系统 C 工具链、Git、Python 3.10 以上、OpenSSL 3、Bash、unzip。自动化依赖固定在 Cargo.lock 和 Android 构建配置中。仅在需要时从官方源获取工具，核验发行方校验值。GitHub Actions 的 Linux 构建分别在对应架构的运行器编译。请勿在 Linux 中使用 Android 可执行文件。

Use a native Linux host of the intended architecture for each Linux artifact. The commands below assume a working stable Rust installation, C build tools, Git, OpenSSL 3, Bash, Python 3.10+ and unzip. Dependencies are locked in Cargo.lock. Verify downloaded tools against upstream checksums. The ARM64 Linux and Android binaries use different C libraries and loaders.

```sh
rustup toolchain install 1.101.0 --profile minimal --component clippy,rustfmt
rustup override set 1.101.0
python3 -m venv target/validation-env
. target/validation-env/bin/activate
python3 -m pip install --only-binary=:all: jsonschema==4.26.0 referencing==0.37.0
scripts/verify.sh
cargo build --release --locked
LYRIS_BIN=target/release/lyris python3 tests/e2e.py
```

可在配有目标 C 编译器的 Linux 上交叉编译 ARM64。glibc 的最低版本取决于链接时的系统库和 Rust 标准库。用目标发行版或更老的受支持环境编译并在目标系统验证。

For an ARM64 cross-build install the corresponding GNU C cross-toolchain and sysroot. Check the binary's required glibc version with `readelf -V` and verify it in the intended distribution.

```sh
rustup target add aarch64-unknown-linux-gnu
CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
cargo build --locked --release --target aarch64-unknown-linux-gnu
```

Android 使用 JDK 21、Android SDK 37、构建工具 37.0.0、NDK r29、Gradle 9.4.1 与 AGP 9.2.1。先设置 ANDROID_HOME 和 JAVA_HOME。脚本编译 Rust、运行单元测试、组装和检查测试包。使用者拥有的正式签名私钥必须在仓库之外管理。详见 [Android 构建说明](../client/android/README.md)。

For Android configure JAVA_HOME for JDK 21 and ANDROID_HOME for SDK 37, build tools 37.0.0 and NDK 29.0.14206865. Use the checked-in Gradle wrapper. The test build uses a debug certificate. Keep production signing entirely under the owner's control outside this repository.

```sh
rustup target add aarch64-linux-android
client/android/scripts/build.sh
```

本次测试包的两个 Linux 可执行文件用 Zig 的 glibc 链接桩和 rust-lld 交叉链接，AMD64 目标版本 2.35、ARM64 目标版本 2.36。两个文件实际引用的最高 glibc 符号版本均为 2.34。Android 使用 NDK API 29 并设置最大页大小 16384。三个本地构建均为 `--locked --release` 和 `CARGO_PROFILE_RELEASE_OPT_LEVEL=1`。常规构建不承诺与此测试包逐字节相同。

Local packages use opt-level 1 with the locked release profile. Linux linking used rust-lld and Zig glibc import stubs for x86-64 2.35 and aarch64 2.36. Both require symbols up through GLIBC_2.34. The Android target uses API 29 and 16 KiB page alignment. The build instructions describe native builds with normal optimizations.

## 独立验证 / Separate checks

- `scripts/test-containers.sh target/release/lyris` checks the local debian:12-slim, debian:13-slim and ubuntu:22.04 images without network access. Pull trusted images separately. 脚本要求三种镜像已存在，运行时使用只读文件系统和临时配置，未映射端口。
- `scripts/test-tproxy.sh` 需要允许用户及网络命名空间，具备 iproute2、iptables-legacy、TPROXY 和策略路由。它创建回环隔离网络，拒绝直接在宿主命名空间运行。Never remove the namespace boundary to work around a missing kernel feature.
- `benchmarks/run.sh` runs the separate erasure experiment and QUIC datagram suite. `LYRIS_BIN=target/release/lyris python3 benchmarks/fullchain.py --out target/fullchain` measures full TCP paths. Output directories for the full benchmark must be new. 计时结果取决于负载和 CPU，不可跨机器直接比较。
- `tests/e2e.py` 真实启动多进程。临时密钥只在测试目录内，禁止持久化或公开。The TLS interoperability client in `tests/interop.py` uses Python's standard library and OpenSSL without sharing Rust framing code.
- `tests/encrypted_dns.py` starts local TLS resolvers. `tests/lifecycle.py` exercises protected socket handling without Root. `tests/config_schema.py` compares schemas and real CLI behavior. 模糊测试使用固定种子，每次生成畸形输入。未运行覆盖率引导的长期模糊测试。
- `scripts/package.sh` 读取已验证的三个标准二进制路径和调试包，在干净的 main 上归档。脚本检查 APK 内核一致性，输出源码、Git 历史、清单和 SHA256SUMS。It requires all three locally staged binaries and a debug APK. It creates an unpublished folder and refuses an existing output path. The second optional argument is a separately reviewed evidence archive. Hashes detect corruption only when checked against a trusted copy.
- [CI](../.github/workflows/verify.yml) builds branches, pull requests and version tags. Only an explicit manual dispatch on a tag with the draft input enabled creates a draft. Signed APK publication on version tags requires owner configuration as described in the Android guide. GitHub 托管运行器、权限及远端工作流仍需实际运行验证。

## 依赖和许可 / Third parties

| 组件 / Components | 作用 / Role | 上游声明 / Declared licensing |
| --- | --- | --- |
| Tokio, serde, serde_json, clap, socket2, tracing | 异步运行时、配置与 CLI / Runtime, configuration, CLI | MIT or dual MIT/Apache-2.0 by crate |
| Quinn, quinn-proto, rustls, tokio-rustls, rcgen | 传输和证书 / Transport and PKI | MIT or Apache-2.0 options, see inventory |
| ring, webpki-roots | 密码学和受信根 / Crypto and trust anchors | Component-specific licenses and CDLA-Permissive-2.0 |
| hickory-proto, reqwest, maxminddb | 解析、HTTPS 和地理库 / DNS, HTTPS, geography | See exact expressions in Cargo inventory |
| reed-solomon-turbo, qrcode | 纠删码和 SVG / Erasure coding and QR | See Cargo inventory |
| AndroidX Activity, Core, Compose, Material 3, Lifecycle, Kotlin | 原生界面和生命周期 / Native UI and lifecycle | Apache-2.0 |
| ZXing core | 二维码 / QR | Apache-2.0 |
| Gradle wrapper, Android Gradle Plugin | 构建 / Build | Apache-2.0 |
| aioquic 1.10.0, cryptography | 独立 QUIC 测试 / Test only | BSD-3-Clause, Apache-2.0 or BSD-3-Clause respectively |
| netstack-smoltcp, smoltcp | TUN 用户态栈 / TUN stack | MIT OR Apache-2.0, 0BSD |
| JUnit 4, Robolectric, AndroidX Test | 宿主测试 / Host testing | EPL-1.0, MIT, Apache-2.0 respectively |

`python3 scripts/sbom.py` generates CycloneDX from the Cargo graph, including target-specific dependencies. `python3 scripts/notices.py` collects crate-root license files and identifies entries without a bundled standalone text. The Android direct dependency versions are in [app/build.gradle.kts](../client/android/app/build.gradle.kts). Run `./gradlew :app:dependencies --configuration debugRuntimeClasspath` from client/android for the resolved Android tree. The Cargo inventory does not include this JVM graph. Check transitive license obligations before redistribution, including any separately obtained GeoIP or site data. No geography database ships here.

Cargo 依赖清单和许可文本收集工具不覆盖 Android 依赖。公开分发前应核对缺失的授权文本、传递依赖和用户另行获取的数据库授权。参考项目仅用于调研，具体版本和许可证见[调研表](research.md)。

### 恢复与资源测试 / Recovery and resources

`LYRIS_BIN=target/release/lyris python3 tests/recovery.py` exercises EOF-based cleanup, replay of emergency recovery, unrelated rule retention and a stale boot identifier. It uses the trusted local Debian/Ubuntu binaries and an ephemeral chroot in a private user and network namespace. Never run its internal worker directly. 该脚本使用预先写入的归属计划验证恢复命令，配合实际安装规则的命名空间测试。它不模拟 Android 杀后台的全部机制。

`LYRIS_ROUNDS=64 LYRIS_BIN=target/release/lyris python3 tests/churn.py` creates 4096 short-lived operations and checks byte counters and file descriptors after each group. `python3 tests/migration.py` uses an isolated loopback UDP forwarder and changes both endpoint ports while a stream is live. 可用 LYRIS_BIN 指定对应内核。连接轮换与短时路径测试不能替代跨日稳定性测试。

### 互通、MTU 与限额 / Interoperability, MTU and limits

```sh
python3 -m venv target/interop
target/interop/bin/pip install --only-binary=:all: aioquic==1.10.0
export LYRIS_BIN=target/release/lyris
target/interop/bin/python tests/quic_interop.py
scripts/test-mtu.sh
LYRIS_SECONDS=90 python3 tests/constrained.py
```

- 独立 QUIC 客户端按协议文档自行编码，测试三个并发 TCP 操作、半关闭、带高位的关联号、丢失首片、修复片先到及重复数据。The Python peer implements framing and the two-source parity vector independently. The Rust executable only provides credentials and runs the server.
- MTU 实验要求 Linux 用户和网络命名空间。分别在三个独立回环环境设置 1280、1400 和 1500 并完整运行端到端测试。It does not emulate an ICMP black hole, a carrier NAT or a mid-flow PMTU change.
- 限额实验需 util-linux 的 taskset、prlimit。服务端限制单个逻辑 CPU、512 MiB 虚拟地址空间和 256 个文件描述符。8 条 TCP 流各自通过同一 QUIC 连接，定时投入 16 KiB 回显。发送加接收目标共 100 Mbps，逐字节验证数据并比对计数器。The server affinity and both hard limits are read back before starting. The client and echo fixture share the host outside the server limits. This short loopback check has no traffic shaper or dedicated CPU and cannot establish VPS capacity.


## 0.2 隔离测试 · Additional isolated tests

- `python3 tests/client_chain.py` 在回环上启动四个独立签发的服务端，核对重排、出口解析与错误认证。Four independently issued servers exercise client-managed chains and fail-closed authentication.
- `python3 tests/vpn.py` 需要 Linux 用户命名空间、iproute2、/dev/net/tun 与 OpenSSL。脚本验证新命名空间后才配置测试网卡，检查 SCM_RIGHTS、双栈 DNS、首次 TLS、TCP 和 UDP。No system VPN grant is exercised.
- `python3 tests/daemon.py` uses an isolated local container for the supervisor and cleanup checks. See [daemon](daemon.en.md) for prerequisites. 这些测试不代表 Android 真机验证。
