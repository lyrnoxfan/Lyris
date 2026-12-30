#!/usr/bin/env bash
# One-host installer. Use docs/deploy.md for an offline, separate signing host.
set +x
set -euo pipefail
umask 077
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
base=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
root=${DESTDIR:-}
action=${1:-install}
fail() { printf 'Lyris · %s\n' "$*" >&2; exit 1; }
usage() {
    cat <<'HELP'
sudo bash lyris.sh                     安装，按提示输入地址
sudo bash lyris.sh install HOST [PORT] 安装，默认 TCP + UDP 4433
sudo bash lyris.sh invite NAME         给新设备签发一次性邀请
sudo bash lyris.sh list                查看已授权的设备名
sudo bash lyris.sh revoke NAME         撤销设备授权
sudo bash lyris.sh status              查看服务状态
sudo bash lyris.sh update              使用新安装包更新程序
sudo bash lyris.sh uninstall           停用并卸载程序，保留配置与证书
HELP
}
case "$action" in
    help|-h|--help) usage; exit 0;;
    install) (( $# <= 3 )) || fail '用法见 bash lyris.sh help';;
    invite|revoke)
        [[ $# == 2 && $2 =~ ^[a-zA-Z0-9_][a-zA-Z0-9_-]{0,63}$ ]] || fail '请输入设备名，可用字母、数字、下划线和短横线'
        ;;
    status|list|uninstall|update) (( $# == 1 )) || fail '此命令不接受额外参数';;
    *) usage >&2; exit 2;;
esac

[[ $(uname -s) == Linux ]] || fail '请在 Linux 上运行'
case "$(uname -m)" in
    x86_64) arch=amd64;;
    aarch64|arm64) arch=arm64;;
    *) fail '仅支持 Linux AMD64 或 ARM64';;
esac
# A source checkout can fetch its own private prebuilt kit using the caller's
# GitHub CLI session. Fetch and verify before asking sudo for local installation.
if [[ -z $root && ( $action == install || $action == update ) && -z ${LYRIS_BIN:-} &&
      ! -e $base/kit.sha256 && ! -e $base/lyris-linux-$arch && ! -e $base/target/release/lyris ]]; then
    command -v gh >/dev/null || fail '请下载完整 Linux 安装包，或在源码目录执行 cargo build --release --locked'
    work=$(mktemp -d /tmp/lyris-kit.XXXXXXXX)
    trap 'rm -rf -- "$work"' EXIT
    asset=Lyris-linux-$arch.tar.gz
    gh release download android-latest -R github.com/lyrnoxfan/Lyris -D "$work" -p "$asset" -p "$asset.sha256"
    cd "$work"
    read -r expected name < "$asset.sha256"
    [[ $name == "$asset" && $expected =~ ^[a-f0-9]{64}$ ]] || fail '校验文件无效'
    printf '%s  %s\n' "$expected" "$asset" | sha256sum -c -
    tar -xzf "$asset" --no-same-owner
    [[ -f lyris/kit.sha256 && -f lyris/lyris-linux-$arch ]] || fail '缺少安装文件'
    if (( EUID == 0 )); then bash lyris/lyris.sh "$@"; else sudo bash lyris/lyris.sh "$@"; fi
    exit 0
fi
if [[ -n $root ]]; then
    # Staging is for isolated tests only. Never dispatch systemctl here.
    [[ $root == /* && $root != / && -d $root && $(realpath "$root") == "$root" ]] ||
        fail 'DESTDIR 必须是独立的绝对路径'
    [[ $(stat -c '%u:%a' "$root") == "$EUID:700" ]] || fail '暂存目录必须为当前用户所有、权限 0700'
else
    (( EUID == 0 )) || fail '请用 sudo bash lyris.sh 运行'
    [[ -d /run/systemd/system ]] && command -v systemctl >/dev/null || fail '需要正在运行的 systemd'
fi

state=$root/var/lib/lyris
admin=$state/authority
conf=$root/etc/lyris
bin=$root/usr/local/bin/lyris
unit=$root/etc/systemd/system/lyris.service
helpers=$base/scripts/linux
for path in "$state" "$state/installed" "$admin" "$conf" "$conf/invites" "$bin" "$unit"; do
    [[ ! -L $path ]] || fail "拒绝符号链接 $path"
done
if [[ $action == status ]]; then
    [[ -z $root ]] || fail '暂存模式不操作系统服务'
    exec systemctl --no-pager status lyris.service
fi
if [[ $action == uninstall ]]; then
    [[ -d $admin ]] || fail '没有一键脚本管理的实例'
    exec bash "$helpers/uninstall.sh"
fi
if [[ $action == install || $action == update ]]; then
    source_bin=${LYRIS_BIN:-"$base/lyris-linux-$arch"}
    if [[ -z ${LYRIS_BIN:-} && ! -f $source_bin ]]; then
        source_bin=$base/target/release/lyris
    fi
    [[ -f $source_bin && ! -L $source_bin ]] || fail '请下载对应架构的完整 Linux 安装包，或先在源码目录执行 cargo build --locked --release'
    if [[ -f $base/kit.sha256 ]]; then
        (cd "$base" && sha256sum --quiet -c kit.sha256) || fail '安装包校验失败'
        [[ $source_bin == "$base/lyris-linux-$arch" ]] || fail '安装包架构不匹配'
    fi
    source_bin=$(realpath "$source_bin")
    digest=$(sha256sum <"$source_bin" | cut -d' ' -f1)
    [[ ${LYRIS_SHA256:-$digest} == "$digest" ]] || fail '程序 SHA-256 不匹配'
    export LYRIS_SHA256=$digest
    [[ $("$source_bin" --version) == 'lyris '* ]] || fail '程序无法执行，请核对系统与架构'
fi

if [[ ! -d $state && $action == install ]]; then mkdir -p -- "$state"; fi
[[ -d $state && $(stat -c '%u:%a' "$state") == "$EUID:700" && ! -L $state/setup.lock ]] || fail '缺少私有管理目录或其权限不安全'
exec 8>>"$state/setup.lock"
flock -n 8 || fail '已有安装或管理任务正在运行'
work=$(mktemp -d "$state/.setup.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
trap 'exit 1' INT TERM HUP
fresh=false
if [[ ! -d $admin ]]; then
    [[ $action == install ]] || fail '请先安装'
    for path in "$conf/server.json" "$conf/users.json" "$state/installed" "$bin" "$unit"; do
        [[ ! -e $path && ! -L $path ]] || fail "发现已有安装，拒绝覆盖 $path"
    done
    host=${2:-${SERVER_IP:-}}
    if [[ -z $host ]]; then
        printf '手机可访问的域名或公网 IP（不带端口）: ' >&2
        read -r host || fail '也可以使用 install HOST [PORT]'
    fi
    port=${3:-${PORT:-4433}}
    [[ $port =~ ^[1-9][0-9]{0,4}$ ]] && (( port >= 1024 && port <= 65535 )) || fail '端口范围为 1024–65535'
    if [[ $host == *:* ]]; then
        [[ $host =~ ^[[:xdigit:]:.]+$ && $host != :: ]] || fail '请输入不带方括号的 IPv6 地址'
        addr="[$host]:$port"; listen="[::]:$port"
    else
        [[ $host =~ ^[a-zA-Z0-9][a-zA-Z0-9.-]*$ && $host != 0.0.0.0 ]] || fail '请只输入域名或 IP'
        addr="$host:$port"; listen="0.0.0.0:$port"
    fi
    "$source_bin" init --dir "$work/new" --addr "$addr" --listen "$listen" --server-name "$host"
    (cd "$work/new" && "$source_bin" check server.json --server)
    printf '%s\n' "$addr" >"$work/new/endpoint"
    mv -T -- "$work/new" "$admin"
    fresh=true
else
    [[ $(stat -c '%u:%a' "$admin") == "$EUID:700" ]] || fail '签发目录权限不安全'
    if [[ $action == install && ( $# -ge 2 || -n ${SERVER_IP:-} || -n ${PORT:-} ) ]]; then
        host=${2:-${SERVER_IP:-}}
        [[ $host != *:* ]] || host="[$host]"
        [[ "$host:${3:-${PORT:-4433}}" == "$(<"$admin/endpoint")" ]] ||
            fail '已有节点的地址或端口不同，已保留原配置'
    fi
fi

# Stage files outside the daemon-writable invites directory. Rename on the
# destination filesystem so a concurrent reader never sees partial JSON.
publish_private() {
    local tmp
    tmp=$(mktemp "$conf/.new.XXXXXXXX")
    install -m 0600 -- "$1" "$tmp"
    if [[ -z $root ]]; then chown lyris:lyris "$tmp"; fi
    mv -fT -- "$tmp" "$2"
}
validate_service() {
    (cd "$conf" && "$1" check server.json --server)
}
running() {
    sleep 1
    systemctl is-active --quiet lyris.service
}
if [[ $action == install ]]; then
    if [[ ! -f $state/installed || ! -x $bin || ! -f $unit ]]; then
        bash "$helpers/install.sh" "$source_bin"
    fi
    for file in server.json users.json; do
        [[ ! -L $conf/$file ]] || fail '配置不能为符号链接'
        if [[ ! -e $conf/$file ]]; then publish_private "$admin/$file" "$conf/$file"; fi
    done
fi
[[ -f $state/installed && -x $bin && -f $unit ]] || fail '请先运行 install'
for file in server.json users.json; do
    [[ -f $conf/$file && ! -L $conf/$file ]] || fail "缺少安全的 $file"
done
if [[ $action == update ]]; then
    validate_service "$source_bin"
    cp -- "$bin" "$work/previous"
    cp -- "$unit" "$work/lyris.service"
    cp -- "$state/installed" "$work/installed"
    restart=false
    if [[ -z $root ]] && systemctl is-active --quiet lyris.service; then restart=true; fi
    # install.sh refuses locally modified files. Only roll back after the
    # managed files have been successfully replaced.
    bash "$helpers/install.sh" "$source_bin"
    if $restart && ! { systemctl restart lyris.service && running; }; then
        restored=$(mktemp "$bin.restore.XXXXXXXX")
        install -m 0755 "$work/previous" "$restored"
        mv -fT "$restored" "$bin"
        install -m 0644 "$work/lyris.service" "$unit"
        install -m 0600 "$work/installed" "$state/installed"
        systemctl daemon-reload
        systemctl restart lyris.service && running || fail '已还原程序，服务未恢复，请检查日志'
        fail '更新失败，已恢复旧版本'
    fi
    "$bin" --version
    exit 0
fi
if [[ $action == install ]]; then
    validate_service "$bin"
    if [[ -z $root ]]; then
        systemctl enable --now lyris.service
        running || fail '启动失败，请检查端口和 journalctl -u lyris.service'
    fi
    printf '节点地址 %s，请在云安全组和防火墙允许对应的 TCP、UDP 端口。\n' "$(<"$admin/endpoint")"
    if ! $fresh; then
        printf '已保留原配置和授权。新设备请运行 sudo bash lyris.sh invite 设备名\n'
        exit 0
    fi
    action=invite
    device=phone
else
    device=${2:-}
fi
if [[ $action == list ]]; then
    "$bin" users list --dir "$admin"
    exit 0
fi

cmp -s "$admin/users.json" "$conf/users.json" || fail '运行端授权表已手动修改，请先核对'
mkdir "$work/issue" "$work/issue/invites"
cp "$admin/issuer.json" "$admin/users.json" "$work/issue/"
"$bin" users "$action" "$device" --dir "$work/issue" >"$work/result"
if [[ $action == invite ]]; then
    grants=("$work/issue/invites/"*)
    [[ ${#grants[@]} == 1 && -f ${grants[0]} ]] || fail '未生成唯一邀请'
    grant="$conf/invites/${grants[0]##*/}"
    publish_private "${grants[0]}" "$grant"
fi
publish_private "$work/issue/users.json" "$conf/users.json"
if ! validate_service "$bin" || { [[ -z $root ]] && ! systemctl reload lyris.service; }; then
    publish_private "$admin/users.json" "$conf/users.json"
    if [[ $action == invite ]]; then rm -f -- "$grant"; fi
    fail '服务未接受新配置，已恢复用户表'
fi
mv -fT "$work/issue/users.json" "$admin/users.json"
if [[ $action == invite ]]; then
    mv -fT "$work/result" "$state/latest.invite"
    printf '设备 %s 的邀请在 10 分钟内可用一次。请在手机的「节点 → ＋ → 从剪贴板导入」中使用。\n' "$device"
    if [[ -t 1 ]]; then cat "$state/latest.invite"; fi
    printf '找回刚才的邀请请运行 sudo cat %s/latest.invite\n' "$state"
else
    printf '已撤销 %s 的授权。\n' "$device"
fi
