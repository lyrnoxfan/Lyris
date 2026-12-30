# 开发状态 · Working state

- 私有仓库 `lyrnoxfan/Lyris` 的 `main` 保留 0.1.0 历史和发布标签。签发目录、签名密钥与备份均不得放进仓库。提交身份仅用本仓库的 `lyrnoxfan <114891841+lyrnoxfan@users.noreply.github.com>`。
- 0.2.0 增加节点首屏、已有节点链、离线大陆路由、独立 Root 会话和免 Root VPN。Android 应用分流已按要求移除，旧配置检测到范围限制时禁止自动接管，CLI 仍兼容已有配置。原用户截图仅作交互参考。
- Android 客户端代码与窄屏回归用例见 [2a3815b](https://github.com/lyrnoxfan/Lyris/commit/2a3815b)。19 项宿主测试均通过。主屏使用节点列表、分组筛选和浮动工具栏。应用分流不再是 Android 的验收项目。
- 先读 [验收与限制](TEST_REPORT.md) 和 [计划](PLAN.md)，核对工作树及提交记录。执行 `scripts/verify.sh`，在支持用户命名空间的 Linux 上补跑 `scripts/test-tproxy.sh` 与 `python3 tests/vpn.py`，再用一次性隔离容器执行 `python3 tests/daemon.py`。禁止把网络接管测试直接运行在宿主网络。
- The private main branch preserves the 0.1.0 release history. 0.2.0 adds saved chains, offline mainland routing, a detached Root supervisor and an Android VPN adapter. The Android app no longer lists or routes individual packages. Keep credentials and signing material outside the checkout.
- Recheck [device acceptance](PLAN.md) before a 1.0 decision. Linux namespace and container tests exercise real forwarding, but cannot establish Android 17 compatibility, background survival or battery impact.
