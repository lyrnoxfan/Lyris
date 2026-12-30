# 本机示例与 JSON Schema / Local profile and JSON schemas

[配置参考](../docs/config.md) · [Configuration reference](../docs/config.en.md) · [客户端 / Client](client.schema.json) · [服务端 / Server](server.schema.json) · [共用字段 / Shared fields](common.schema.json)

## 本机试用 / Local use

[loopback.json](loopback.json) 无需节点、凭据、Root 或服务端，仅供本机测试。从仓库根目录使用 PATH 中的 `lyris` 运行。以下命令将示例复制到独立私有目录，检查规则并在前台启动客户端。

Run from the repository root with `lyris` on PATH. This local test uses no node, credential, root access or server. It copies the profile into a private directory, checks two routing decisions and starts a foreground client.

```sh
set -eu
umask 077
work=$(mktemp -d)
install -m 0600 configs/loopback.json "$work/client.json"
cd "$work"
lyris check client.json
lyris route client.json 127.0.0.1 8000 tcp
lyris route client.json example.org 443 tcp
lyris client client.json
```

预期先输出 `direct`，再输出 `block`。SOCKS5 与 HTTP 代理共用 `127.0.0.1:18080`，仅允许目标字面 IP 为 `127.0.0.1` 或 `::1`，拒绝端口 18080、域名和其他地址。没有 DNS 监听器。若调整端口，请同步修改第一条规则。仅在可信单用户环境运行，本机其他进程能通过该端口访问回环服务。按 Ctrl+C 退出。

Expect `direct` then `block`. SOCKS5 and HTTP share `127.0.0.1:18080`. Only the literal destinations `127.0.0.1` and `::1` are allowed. Port 18080, hostnames and other addresses are blocked. There is no DNS listener. If changing the port, update the first rule too. Use a trusted single-user host since other local processes can reach loopback services through this port. Stop with Ctrl+C.

## 离线验证 / Offline validation

三个文件使用 JSON Schema Draft 2020-12。将它们按各自的 `$id` 注册到本地验证器并启用 IP 格式检查。保留域名 `lyris.invalid` 只用作标识。配置中不要添加 `$schema` 字段，内核拒绝未知字段。请勿把真实配置交给在线验证器。

Register all three Draft 2020-12 schemas under their `$id` locally and enable IP format checks. The reserved `lyris.invalid` names are identifiers only. Keep `$schema` out of profiles because the core rejects unknown fields. Keep credentials away from online validators.

Schema 检查常用规范写法、类型、范围、嵌套条件和部分字段依赖。部署前在实际工作目录中运行 `lyris check client.json` 或 `lyris check server.json --server`。内核继续检查文件权限、证书解析、出站引用、规则顺序、DNS 循环和纠错预算。服务端和客户端凭据请用 [CLI](../docs/config.md) 单独生成。

The schemas check canonical spellings, types, ranges, nested predicates and selected field dependencies. Before deployment, run `lyris check client.json` or `lyris check server.json --server` in the intended working directory. The core also checks file permissions, certificate parsing, outbound references, rule order, DNS loops and FEC budget. Generate fresh credentials with the [CLI](../docs/config.en.md).

## 自动化验证 / Automated checks

在仓库根目录使用 Linux、Python 3.10+ 及其 venv 模块，先构建二进制并安装测试依赖。已有二进制可通过 `LYRIS_BIN` 指定路径。

Run from the repository root on Linux with Python 3.10+ and venv. Set `LYRIS_BIN` to test a prebuilt executable.

```sh
cargo build --locked --bin lyris
python3 -m venv "$HOME/.venvs/lyris-schema"
"$HOME/.venvs/lyris-schema/bin/python" -m pip install jsonschema==4.26.0 referencing==0.37.0
LYRIS_BIN=target/debug/lyris "$HOME/.venvs/lyris-schema/bin/python" tests/config_schema.py
```

脚本在临时目录中执行 `init` 和 `users add`，对照 CLI 与 Schema 验证生成文件、嵌套规则、DNS、错误输入和本机示例。最后用临时回环端口检查 SOCKS5 双向传输、自环拒绝、停止与套接字清理。

The test generates temporary credentials with `init` and `users add`. It compares CLI and schema results for the generated profiles, nested rules, DNS, invalid inputs and the local example. It then tests bidirectional SOCKS5 forwarding, rejection of self-targeting, shutdown and socket cleanup using ephemeral loopback ports.

脚本也会预占本机代理与 DNS 端口，确认透明客户端仍能启动，且拒绝需要重启的变更。该项不启动特权守护进程，也不修改系统网络。它只验证客户端监听器隔离和重载限制。另可使用下列命令检查本机加密 DNS，需 OpenSSL 3 和 Python 标准库的 TLS 1.3 支持。

The test also reserves both local ports, checks transparent client startup and verifies that changes requiring a restart are refused. This checks client listener isolation and reload restrictions only. It launches no privileged guard and changes no system network settings. For local encrypted DNS tests use OpenSSL 3 and a Python standard library with TLS 1.3 support.

```sh
LYRIS_BIN=target/debug/lyris python3 tests/encrypted_dns.py
```
