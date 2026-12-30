# Working state / 开发状态

Local main, repository-local identity `lyrnoxfan <114891841+lyrnoxfan@users.noreply.github.com>`. GitHub rejected private repository creation for the current integration. No remote changes or publication. All credential-bearing fixtures are temporary.

Verified on Linux x86-64 with Rust 1.101.0. The current core passed 41 regular Rust tests, isolated IPv4 TPROXY, the complete process suite, encrypted DNS, transparent-only listener and IPC checks, schema comparisons, connection churn and a simulated two-sided UDP rebind. The separate FEC and weak-network experiments are in benchmarks. Extreme loss results are a release risk. See TEST_REPORT.md for the final per-artifact verification matrix.

Linux AMD64 release ran in three isolated distribution images. The Linux ARM64 ELF passed end-to-end tests via QEMU. Both Linux artifacts passed independent Python TLS and QUIC interoperability tests. Android ARM64 PIE, a debug-signed APK and two rounds of native host renders were produced. Gradle recorded 8 passing tests. No hardware was used.

Resume with git status, PLAN.md and TEST_REPORT.md. Re-run scripts/verify.sh with Python validation dependencies, then scripts/test-tproxy.sh on a capable Linux host. Run client/android/scripts/build.sh with the specified SDK and verify the embedded binary. Privileged device work requires an authorized target and recovery path. ADB reported no attached device during development. No KVM.

当前状态和剩余工作见测试报告与验收计划。保留现有分支和提交，不在仓库内存放签发密钥或测试凭据，不向外部发布。
