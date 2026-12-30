# Linux 部署与运维

[HTTPS 入口、注册开关、证书续期与 h2、h3、https 配置](https.md)

[English](deploy.en.md) · [DNS](dns.md) · [路由](routing.md)

以下步骤适用于自主管理的 Linux 服务器。系统服务和容器二选一，同一地址上的 TCP 与 UDP 端口不能重复占用。示例使用非特权端口 4433。仅向授权网络开放必要端口，保留默认的私网与元数据地址限制。用实际可达地址和证书名称替换 `proxy.example.org`。

## 一键安装

在有 Bash、curl 和 systemd 的 Linux 服务器上运行。可以用 root，也可以用有 sudo 权限的普通账号。脚本支持 AMD64 和 ARM64。执行前可[查看脚本](../lyris.sh)。

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh)
```

首次安装会通过 HTTPS 向 ipify 查询本机公网地址，先尝试 IPv4，再尝试 IPv6。查询失败会提示输入地址。在 NAT 后面或有多个公网地址时，请在首次安装就指定手机可访问的域名或 IP 和端口，这会跳过外部查址。IPv6 地址不用方括号。端口范围为 1024 到 65535，默认 4433。为这个端口开放 TCP 和 UDP，脚本不会改防火墙。

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) install proxy.example.org 8443
```

首次安装核对安装包和包内文件的 SHA-256。复制终端中的 `lyris://s/` 短链接，在 0.3.1 或更高版本客户端确认服务器地址并导入。请关闭终端录制。链接包含一次性令牌，10 分钟后过期。默认使用 TCP 与 TLS 1.3，导入后可单独改用 QUIC 或自动。输出重定向时不打印链接。在服务器上重新运行安装命令可刷新同一设备的短链接，未使用的上一个链接随即失效。已导入设备的密钥不变。

0.3.0 用户可以先升级手机，直接编辑现有节点的传输方式。生成短链接需要升级服务端。对旧客户端仍可在可信终端运行 `sudo /usr/local/bin/lyris node /var/lib/lyris/authority/nodes/phone.json`，输出的是含长期私钥的完整链接，请妥善保护。

### 管理设备

以下命令可在同一个 Bash 会话中使用。已有离线包的用户可以将第一行换成 `manage() { sudo bash lyris/lyris.sh "$@"; }`。

```bash
manage() { bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) "$@"; }
manage status            # 检查服务
manage node tablet       # 给平板签发或刷新短链接
manage invite laptop     # 签发一次性邀请，10 分钟内使用
manage list              # 查看授权设备
```

授权不再需要时运行 `manage revoke tablet`，撤销后旧凭据无法再次连接。来自邀请的授权无法复显长期节点。旧版已授权的设备继续有效，升级不会自动替换凭据。用 `manage update` 安装新版本，用 `manage uninstall` 停止并卸载，配置和凭据会保留。

一键模式将签发密钥和设备配置放在仅 root 可访问的 `/var/lib/lyris/authority`，运行配置在 `/etc/lyris`。请加密备份，避免把整个目录传给客户端。需要离线保管签发密钥时，选择下方手动初始化流程，勿混用两种安装方式。

### 私有仓库下载

如果访问 GitHub 下载链接返回 404，先确认仓库可见性。仓库为私有时，需要在有读取权限、已登录 GitHub CLI 的环境运行，或将离线包复制到服务器。请勿在命令或 URL 中附加凭据。

```bash
bash <(gh release download -R lyrnoxfan/Lyris -p lyris-offline.sh -O -)
```

### 离线安装

下载 [lyris-offline.sh](https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris-offline.sh) 并传到服务器，运行 `bash lyris-offline.sh` 即可。它自带两种架构的安装包。要完全离线，请运行 `bash lyris-offline.sh install proxy.example.org 4433`，把域名替换为你的地址。可以用发布页的 `SHA256SUMS` 核对脚本。所有管理命令也可用，如 `bash lyris-offline.sh node tablet`。

也可以在[正式版下载页](https://github.com/lyrnoxfan/Lyris/releases/latest)取对应架构的安装包与同名 `.sha256` 文件。将两者放到服务器的同一目录。以下示例为 x86_64，aarch64 机器请改用 `arch=arm64`。显式指定地址后无需外部查址。

```bash
arch=amd64
sha256sum -c "Lyris-linux-$arch.tar.gz.sha256" &&
tar -xzf "Lyris-linux-$arch.tar.gz" &&
sudo bash lyris/lyris.sh install proxy.example.org 4433
```

## 手动部署

### 一次性初始化

在可信管理机上使用本地编译或已从可信来源核对 SHA-256 的可执行文件。命令在仓库根目录执行。源码构建使用 `cargo build --release --locked --bin lyris`，目标文件为 `target/release/lyris`。跨平台部署要选目标 Linux 的 CPU 架构，并检查 libc 兼容性。

```sh
umask 077
bin="$PWD/target/release/lyris"
admin="$HOME/lyris-authority"
"$bin" init --dir "$admin" --listen 0.0.0.0:4433 \
  --addr proxy.example.org:4433 --server-name proxy.example.org
"$bin" users add alice --dir "$admin"
"$bin" users list --dir "$admin"
(cd "$admin" && "$bin" check server.json --server)
```

`init` 要求目录不存在。保管并离线备份 `issuer.json`。运行端仅需 `server.json`、`users.json` 和受保护的 `invites/`。前者含服务端私钥。客户端仅接收专属的 `alice.json`，用安全渠道交付。所有凭据文件权限为 0600。不要把这些文件放进仓库、普通日志、容器镜像或公共共享目录。管理机与服务端分离时，仅安全传输部署所需文件，并按实际传输位置替换下文的源路径。

临时运行可在非特权账号拥有的独立目录中放好运行文件，切换到该目录并执行 `lyris server server.json`。配置中的用户文件与邀请目录相对于进程工作目录。日志输出到标准错误。

## systemd

安装脚本使用本地二进制和同一源码树内的服务单元。它创建无登录权限的 `lyris` 系统用户，跳过已有配置，拒绝替换经过本地修改的程序或单元。可通过 `sudo env LYRIS_SHA256=已核实的小写摘要 ...` 传入额外校验。以下文件复制步骤仅用于新的部署。

```sh
sudo scripts/linux/install.sh "$bin"
sudo install -m 0600 -o lyris -g lyris "$admin/server.json" /etc/lyris/server.json
sudo install -m 0600 -o lyris -g lyris "$admin/users.json" /etc/lyris/users.json
sudo systemctl enable --now lyris.service
sudo systemctl status lyris.service
sudo journalctl -u lyris.service -n 50
```

服务以 `/etc/lyris` 为工作目录，先校验配置，再以非特权身份启动。除邀请目录和隔离临时目录外，系统文件系统只读。发生失败时自动重启。通过 systemd drop-in 覆盖本地参数，避免直接修改托管单元。

## 容器与 Compose

从仓库根目录构建。Dockerfile 使用固定摘要的 Debian 13 slim 基础镜像，只复制已核实的本地 Linux 二进制。默认镜像路径为 `target/release/lyris`。也接受 `LYRIS_BINARY=dist/lyris-linux-amd64`、`dist/lyris-linux-arm64` 或本地测试用的 `target/debug/lyris`。镜像架构应与程序一致。容器内固定监听 4433 时可通过 `LYRIS_PORT` 切换宿主机端口，并在初始化时把客户端地址改成该外部端口。

```sh
export LYRIS_CONFIG_DIR="$HOME/lyris-runtime"
mkdir -m 0700 "$LYRIS_CONFIG_DIR"
mkdir -m 0700 "$LYRIS_CONFIG_DIR/invites"
install -m 0600 "$admin/server.json" "$admin/users.json" "$LYRIS_CONFIG_DIR/"
docker compose -f deploy/compose.yaml build
docker run --rm --network none --user 0:0 \
  --mount "type=bind,source=$LYRIS_CONFIG_DIR,target=/data" \
  --entrypoint /bin/chown lyris:local 65532:65532 \
  /data/server.json /data/users.json /data/invites
docker compose -f deploy/compose.yaml config --quiet
docker compose -f deploy/compose.yaml up -d --no-build
docker compose -f deploy/compose.yaml logs --tail 50
```

单次权限调整在容器命名空间中完成，兼容 rootless Docker 的 UID 映射。服务自身以 65532 运行，根文件系统只读，移除全部 Linux capabilities。也可用 `LYRIS_UID` 和 `LYRIS_GID` 设为与私有挂载文件对应的非零 ID。仅挂载两个只读文件及可写的邀请目录。替换宿主机文件后的原子重命名会让单文件挂载仍指向旧 inode。重新检查属主后执行 `docker compose -f deploy/compose.yaml up -d --force-recreate --no-build`。

## 用户、更新与恢复

- 用 `lyris users rotate alice --dir "$admin"` 换发带随机后缀的新配置，用 `lyris users revoke alice --dir "$admin"` 吊销凭据。每次都要安全同步新版 `users.json` 并重载。systemd 下先将文件按原属主、0600 权限写入同目录临时文件，再原子替换并运行 `sudo systemctl reload lyris.service`。检查日志中的重载结果。移除旧凭据会断开现有会话。
- 用 `lyris users invite bob --dir "$admin"` 创建十分钟内有效的一次性 URI。输出含秘密，避免终端录制。同步用户表并将对应的新授权文件单次转移到运行端 `invites/`，保持 0600 及服务属主。禁止从备份重新导入已消费的邀请。通过受保护渠道将 URI 交给本人。命令行接收端可用 `lyris enroll -` 从标准输入读取授权，将标准输出重定向到权限为 0600 的专属节点文件。
- `sudo systemctl kill -s USR1 lyris.service` 记录统计快照。HUP 重载失败会保留旧配置。修改监听地址或最大连接数需要重启。先备份旧二进制，再用 `sudo scripts/linux/update.sh /path/to/new/lyris` 更新并重启已运行的实例。失败时用旧版本对应的脚本和已核实二进制回退。容器更新则重新构建并重建实例。
- `sudo scripts/linux/uninstall.sh` 停用服务并移除校验一致的程序和单元，保留账号与私有配置。容器使用 `docker compose -f deploy/compose.yaml down`，保留挂载文件。避免在命令行或日志中泄露密钥和分享 URI。
- `scripts/linux/test-install.sh target/debug/lyris` 在临时 DESTDIR 重复安装、更新和卸载，校验摘要拒绝、配置保留及文件权限。可用时会通过 systemd-analyze 的用户模式检查指向临时程序的单元副本。该测试没有启动宿主机 systemd 服务。
