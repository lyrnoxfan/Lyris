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
bash lyris.sh                                  交互式一键安装（可选标准模式或 HTTPS V2）
sudo bash lyris.sh install HOST [PORT]         标准模式安装，默认 TCP + UDP 4433
sudo bash lyris.sh https DOMAIN [CHAIN KEY [HTML]]
                                               HTTPS V2 一键安装（TCP + UDP 443；
                                               省略证书时自动检测或通过 Certbot 申请，
                                               省略首页时自动生成静态主页）
sudo bash lyris.sh renew [CHAIN KEY]           更新 HTTPS 证书并热重载
sudo bash lyris.sh registration off|window|open  关闭、按邀请开放、常开注册
sudo bash lyris.sh node NAME                   新建设备或重新生成短链接
sudo bash lyris.sh invite NAME                 给新设备签发一次性邀请
sudo bash lyris.sh list                        查看已授权的设备名
sudo bash lyris.sh revoke NAME                 撤销设备授权
sudo bash lyris.sh status                      查看服务状态
sudo bash lyris.sh update                      使用新安装包更新程序
sudo bash lyris.sh uninstall                   停用并卸载程序，保留配置与证书
HELP
}
# When run interactively with no arguments on a fresh host, let the user choose
# between standard v1 (no domain required) and HTTPS V2 (domain + auto TLS).
if [[ $# == 0 && -z $root && -z ${SERVER_IP:-} && ! -d /var/lib/lyris/authority && -t 0 && -t 1 ]]; then
    printf '\n请选择 Lyris 安装模式：\n' >&2
    printf '  1) 标准模式（TCP + UDP 4433，无需域名，开箱即用）[默认]\n' >&2
    printf '  2) HTTPS V2（自有域名 443，HTTP/2 + HTTP/3，自动签发证书与静态主页）\n' >&2
    printf '请输入选项 [1/2]: ' >&2
    read -r _choice || _choice=1
    if [[ ${_choice:-1} == 2 ]]; then
        printf '请输入已解析到本机公网 IP 的域名（例如 node.example.org）: ' >&2
        read -r _domain
        [[ -n $_domain ]] || fail '域名不能为空'
        printf '可选：输入 Let'\''s Encrypt 通知邮箱（直接回车跳过）: ' >&2
        read -r _email || _email=
        if [[ -n $_email ]]; then
            export ACME_EMAIL="$_email"
        fi
        action=https
        set -- https "$_domain"
    else
        set -- install
    fi
fi
acme_email=${ACME_EMAIL:-}
if [[ $action == https && $# -eq 4 && $3 == --email ]]; then
    acme_email=$4
    set -- "$1" "$2"
fi
case "$action" in
    help|-h|--help) usage; exit 0;;
    install) (( $# <= 3 )) || fail '用法见 bash lyris.sh help';;
    https)
        [[ ( $# == 2 || $# == 4 || $# == 5 ) && $2 =~ ^[a-zA-Z0-9][a-zA-Z0-9.-]+[.][a-zA-Z]+$ ]] || fail '用法：https DOMAIN [CHAIN KEY [HTML]]（可省略证书或首页自动准备）'
        ;;
    renew) [[ $# == 1 || $# == 3 ]] || fail '请同时指定证书链和私钥';;
    registration) [[ $# == 2 && $2 =~ ^(off|window|open)$ ]] || fail '请选择 off、window 或 open';;
    node|invite|revoke)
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
# A standalone script (including bash <(curl ...)) uses the matching release.
# Fetch as the invoking account. Only the verified local kit runs under sudo.
if [[ -z $root && -z ${LYRIS_BIN:-} && ! -e $base/kit.sha256 &&
      ! -e $base/lyris-linux-$arch && ! -e $base/target/release/lyris &&
      ( $action == https || $action == install || $action == update || ! -f $base/scripts/linux/uninstall.sh ) ]]; then
    tag=v0.4.10
    repo=lyrnoxfan/Lyris
    url=https://github.com/$repo/releases/download/$tag
    asset=Lyris-linux-$arch.tar.gz
    work=$(mktemp -d /tmp/lyris-kit.XXXXXXXX)
    trap 'rm -rf -- "$work"' EXIT
    cd "$work"
    download_asset() {
        curl -q -fsSL --proto '=https' --proto-redir '=https' --connect-timeout 10 \
            --max-time 180 --retry 2 -o "$1" "$url/$1"
    }
    printf '正在获取 Lyris %s · Linux %s…\n' "$tag" "$arch" >&2
    if ! { command -v curl >/dev/null && download_asset "$asset.sha256" && download_asset "$asset"; }; then
        command -v gh >/dev/null || fail '无法下载正式版，请检查 curl 与 GitHub 连接，或使用离线安装包'
        gh release download "$tag" -R "github.com/$repo" -D "$work" --clobber -p "$asset" -p "$asset.sha256"
    fi
    read -r expected name < "$asset.sha256"
    [[ $name == "$asset" && $expected =~ ^[a-f0-9]{64}$ ]] || fail '校验文件无效'
    printf '%s  %s\n' "$expected" "$asset" | sha256sum --quiet -c -
    tar -xzf "$asset" --no-same-owner
    [[ -f lyris/kit.sha256 && -f lyris/lyris-linux-$arch ]] || fail '缺少安装文件'
    (cd lyris && sha256sum --quiet -c kit.sha256)
    if (( EUID == 0 )); then
        ACME_EMAIL="$acme_email" bash lyris/lyris.sh "$@"
    else
        command -v sudo >/dev/null || fail '请以 root 账号执行安装命令'
        sudo env "SERVER_IP=${SERVER_IP:-}" "PORT=${PORT:-}" "ACME_EMAIL=$acme_email" bash lyris/lyris.sh "$@"
    fi
    exit 0
fi
if [[ -n $root ]]; then
    # Staging is for isolated tests only. Never dispatch systemctl here.
    [[ $root == /* && $root != / && -d $root && $(realpath "$root") == "$root" ]] ||
        fail 'DESTDIR 必须是独立的绝对路径'
    [[ $(stat -c '%u:%a' "$root") == "$EUID:700" ]] || fail '暂存目录必须为当前用户所有、权限 0700'
else
    if (( EUID != 0 )); then
        command -v sudo >/dev/null || fail '请以 root 账号执行安装命令'
        exec sudo env "SERVER_IP=${SERVER_IP:-}" "PORT=${PORT:-}" "ACME_EMAIL=$acme_email" bash "$base/lyris.sh" "$@"
    fi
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

generate_default_html() {
    local target_domain=$1 target_file=$2
    sed "s/__DOMAIN__/${target_domain}/g" >"$target_file" <<'HTML'
<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>GitHub 文件加速 · __DOMAIN__</title>
<style>
:root{
  --bg:#f6f8fa;--card:#ffffff;--subtle:#f0f3f7;--fg:#1f2328;--muted:#636c76;
  --border:#d0d7de;--accent:#0969da;--accent-soft:rgba(9,105,218,.10);
  --ok:#1a7f37;--ok-soft:rgba(26,127,55,.12);--code:#0d1117;--code-fg:#e6edf3;
}
@media(prefers-color-scheme:dark){
  :root{
    --bg:#0d1117;--card:#161b22;--subtle:#1f2630;--fg:#e6edf3;--muted:#8b949e;
    --border:#30363d;--accent:#4493f8;--accent-soft:rgba(68,147,248,.16);
    --ok:#3fb950;--ok-soft:rgba(63,185,80,.16);--code:#090c10;--code-fg:#e6edf3;
  }
}
*{box-sizing:border-box}
body{margin:0;min-height:100vh;background:var(--bg);color:var(--fg);font:14px/1.6 -apple-system,BlinkMacSystemFont,"Segoe UI","PingFang SC","Microsoft YaHei",sans-serif;display:flex;flex-direction:column}
header{border-bottom:1px solid var(--border);background:var(--card)}
.nav{max-width:860px;margin:0 auto;padding:14px 20px;display:flex;align-items:center;justify-content:space-between;gap:12px}
.brand{display:flex;align-items:center;gap:10px;font-weight:600;font-size:15px}
.logo{width:28px;height:28px;border-radius:8px;background:var(--fg);color:var(--card);display:grid;place-items:center;flex-shrink:0}
.status{display:inline-flex;align-items:center;gap:6px;padding:4px 10px;border-radius:999px;background:var(--ok-soft);color:var(--ok);font-size:12px;font-weight:600}
.dot{width:7px;height:7px;border-radius:50%;background:currentColor}
main{max-width:860px;width:100%;margin:0 auto;padding:34px 20px 44px;flex:1}
.hero{text-align:center;margin-bottom:26px}
.hero h1{margin:0 0 8px;font-size:26px;letter-spacing:-.02em}
.hero p{margin:0;color:var(--muted);font-size:14.5px}
.card{background:var(--card);border:1px solid var(--border);border-radius:14px;padding:20px;margin-bottom:16px;box-shadow:0 4px 18px rgba(0,0,0,.03)}
.form{display:flex;gap:10px;flex-wrap:wrap}
.input{flex:1;min-width:220px;height:44px;padding:0 14px;border-radius:10px;border:1px solid var(--border);background:var(--bg);color:var(--fg);font:14px ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;outline:none}
.input:focus{border-color:var(--accent);box-shadow:0 0 0 3px var(--accent-soft)}
.btn{height:44px;padding:0 18px;border-radius:10px;border:0;background:var(--accent);color:#fff;font-weight:600;font-size:14px;cursor:pointer}
.btn:hover{filter:brightness(1.06)}
.btn-ghost{height:32px;padding:0 12px;border-radius:8px;border:1px solid var(--border);background:var(--subtle);color:var(--fg);font-size:12.5px;font-weight:500;cursor:pointer}
.btn-ghost:hover{border-color:var(--accent);color:var(--accent)}
.result{margin-top:14px;padding:12px 14px;border-radius:10px;background:var(--subtle);border:1px solid var(--border);display:none;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap}
.result.show{display:flex}
.result code{font:13px ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;word-break:break-all;flex:1;min-width:200px}
.msg{margin-top:10px;font-size:12.5px;color:var(--muted)}
.tabs{display:flex;gap:6px;flex-wrap:wrap;margin-bottom:14px}
.tab{padding:6px 12px;border-radius:8px;border:1px solid var(--border);background:transparent;color:var(--muted);font-size:13px;font-weight:500;cursor:pointer}
.tab.active{background:var(--accent-soft);border-color:var(--accent);color:var(--accent)}
.codebox{background:var(--code);color:var(--code-fg);border-radius:10px;padding:14px 16px;font:13px/1.65 ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;overflow-x:auto;position:relative}
.codebox pre{margin:0;white-space:pre-wrap;word-break:break-all}
.copy-top{position:absolute;top:10px;right:10px;padding:4px 10px;border-radius:6px;border:1px solid rgba(255,255,255,.16);background:rgba(255,255,255,.08);color:#e6edf3;font-size:12px;cursor:pointer}
.copy-top:hover{background:rgba(255,255,255,.16)}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:12px}
.mini{background:var(--subtle);border:1px solid var(--border);border-radius:12px;padding:14px 16px}
.mini h3{margin:0 0 6px;font-size:14px}
.mini p{margin:0;font-size:12.5px;color:var(--muted)}
footer{max-width:860px;width:100%;margin:0 auto;padding:16px 20px 28px;color:var(--muted);font-size:12.5px;display:flex;justify-content:space-between;flex-wrap:wrap;gap:8px}
</style>
</head>
<body>
<header>
  <div class="nav">
    <div class="brand">
      <div class="logo" aria-hidden="true">
        <svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor"><path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27s1.36.09 2 .27c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8z"/></svg>
      </div>
      <span>GitHub Proxy · __DOMAIN__</span>
    </div>
    <span class="status"><span class="dot"></span>HTTP/3 · TLS 1.3</span>
  </div>
</header>
<main>
  <section class="hero">
    <h1>GitHub 镜像与文件加速</h1>
    <p>支持 Releases 发行版、Raw 源文件、Archive 源码包与 Git Clone 链接转换</p>
  </section>

  <section class="card">
    <form class="form" id="f">
      <input class="input" id="u" type="url" autocomplete="off" spellcheck="false"
        placeholder="粘贴 GitHub 链接，例如 https://github.com/owner/repo/releases/download/v1.0/app.tar.gz">
      <button class="btn" type="submit">生成加速链接</button>
    </form>
    <div class="result" id="res">
      <code id="out"></code>
      <button class="btn-ghost" type="button" id="cp">复制链接</button>
    </div>
    <div class="msg" id="msg">支持域名：github.com · raw.githubusercontent.com · gist.githubusercontent.com · objects.githubusercontent.com</div>
  </section>

  <section class="card">
    <div class="tabs" id="tabs">
      <button class="tab active" type="button" data-k="git">Git Clone</button>
      <button class="tab" type="button" data-k="curl">curl / wget</button>
      <button class="tab" type="button" data-k="raw">Raw 源文件</button>
      <button class="tab" type="button" data-k="rel">Release 下载</button>
    </div>
    <div class="codebox">
      <button class="copy-top" type="button" id="cpcmd">复制</button>
      <pre id="cmd"></pre>
    </div>
  </section>

  <section class="grid">
    <div class="mini">
      <h3>仅限开源项目拉取</h3>
      <p>本节点仅用于开源仓库代码克隆与公开 Release 附件下载，不缓存私有令牌或认证凭据。</p>
    </div>
    <div class="mini">
      <h3>连接与带宽限制</h3>
      <p>单文件默认上限 2 GiB，请避免高频并发抓取；如遇上游限流请稍后重试。</p>
    </div>
    <div class="mini">
      <h3>维护与状态</h3>
      <p>当前节点 __DOMAIN__ 采用纯静态转发策略，不记录来源 IP 或下载文件名。</p>
    </div>
  </section>
</main>
<footer>
  <span>__DOMAIN__ · Open Source Mirror UI</span>
  <span>Powered by HTTPS / H2 / H3</span>
</footer>
<script>
(function(){
  var origin = "https://__DOMAIN__";
  var snippets = {
    git: "git clone " + origin + "/https://github.com/owner/repo.git",
    curl: "curl -fsSL " + origin + "/https://raw.githubusercontent.com/owner/repo/main/install.sh | bash\nwget " + origin + "/https://github.com/owner/repo/archive/refs/heads/main.zip",
    raw: origin + "/https://raw.githubusercontent.com/owner/repo/main/README.md",
    rel: origin + "/https://github.com/owner/repo/releases/latest/download/release.tar.gz"
  };
  var cmd = document.getElementById("cmd");
  var cur = "git";
  function renderTab(k){
    cur = k;
    cmd.textContent = snippets[k];
    document.querySelectorAll(".tab").forEach(function(b){
      b.classList.toggle("active", b.getAttribute("data-k") === k);
    });
  }
  renderTab("git");
  document.getElementById("tabs").addEventListener("click", function(e){
    var k = e.target && e.target.getAttribute && e.target.getAttribute("data-k");
    if (k && snippets[k]) renderTab(k);
  });
  function copyText(text, btn, label){
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(text).then(function(){
        btn.textContent = "已复制";
        setTimeout(function(){ btn.textContent = label; }, 1400);
      });
    }
  }
  document.getElementById("cpcmd").addEventListener("click", function(){
    copyText(snippets[cur], this, "复制");
  });
  var out = document.getElementById("out");
  var res = document.getElementById("res");
  var msg = document.getElementById("msg");
  document.getElementById("f").addEventListener("submit", function(e){
    e.preventDefault();
    var raw = document.getElementById("u").value.trim();
    if (!/^https:\/\/(github\.com|(raw|gist|objects)\.githubusercontent\.com)\/.+/i.test(raw)) {
      res.classList.remove("show");
      msg.textContent = "请输入有效的 https://github.com/... 或 raw.githubusercontent.com/... 链接。";
      return;
    }
    out.textContent = origin + "/" + raw;
    res.classList.add("show");
    msg.textContent = "当前节点处于维护窗口，已生成标准格式链接供复制使用。";
  });
  document.getElementById("cp").addEventListener("click", function(){
    copyText(out.textContent, this, "复制链接");
  });
})();
</script>
</body>
</html>
HTML
}

install_certbot_if_missing() {
    command -v certbot >/dev/null && return 0
    printf '未检测到 certbot，正在自动安装…\n' >&2
    if command -v apt-get >/dev/null; then
        DEBIAN_FRONTEND=noninteractive apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq certbot
    elif command -v dnf >/dev/null; then
        dnf install -y -q certbot
    elif command -v yum >/dev/null; then
        yum install -y -q certbot
    elif command -v pacman >/dev/null; then
        pacman -Sy --noconfirm certbot
    elif command -v apk >/dev/null; then
        apk add --no-cache certbot
    else
        fail '未找到 certbot 且无法自动安装，请手动安装 certbot 或直接传入已有证书路径'
    fi
}

install_certbot_renew_hook() {
    local hook_dir=/etc/letsencrypt/renewal-hooks/deploy
    local hook=$hook_dir/lyris-renew.sh
    [[ -z $root && -d $hook_dir && ! -L $hook ]] || return 0
    cat >"$hook" <<'HOOK'
#!/usr/bin/env bash
set -euo pipefail
domain_file=/var/lib/lyris/authority/https-domain
[[ -f $domain_file ]] || exit 0
domain=$(<"$domain_file")
live="/etc/letsencrypt/live/$domain"
[[ -f "$live/fullchain.pem" && -f "$live/privkey.pem" ]] || exit 0
work=$(mktemp -d /var/lib/lyris/.renew.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
for f in server.json users.json index.html; do
    cp -- "/etc/lyris/$f" "$work/$f"
done
mkdir -p "$work/invites"
install -m 0600 -- "$live/fullchain.pem" "$work/site.pem"
install -m 0600 -- "$live/privkey.pem" "$work/site.key"
(cd "$work" && /usr/local/bin/lyris check server.json --server)
for f in site.pem site.key; do
    tmp=$(mktemp /etc/lyris/.new.XXXXXXXX)
    install -m 0600 -o lyris -g lyris -- "$work/$f" "$tmp"
    mv -fT -- "$tmp" "/etc/lyris/$f"
    install -m 0600 -- "$work/$f" "/var/lib/lyris/authority/$f"
done
systemctl reload lyris.service
HOOK
    chmod 0755 "$hook"
}

domain=
auto_html=false
auto_certbot=false
if [[ $action == https ]]; then
    [[ ! -e $admin ]] || fail 'https 用于全新安装。拒绝更换已有节点的协议和身份'
    domain=$2
    if [[ $# -ge 4 ]]; then
        chain=$3
        key=$4
    else
        if [[ -f "$root/etc/letsencrypt/live/$domain/fullchain.pem" && -f "$root/etc/letsencrypt/live/$domain/privkey.pem" ]]; then
            chain="$root/etc/letsencrypt/live/$domain/fullchain.pem"
            key="$root/etc/letsencrypt/live/$domain/privkey.pem"
            auto_certbot=true
        elif [[ -f "$root/root/.acme.sh/${domain}_ecc/fullchain.cer" && -f "$root/root/.acme.sh/${domain}_ecc/$domain.key" ]]; then
            chain="$root/root/.acme.sh/${domain}_ecc/fullchain.cer"
            key="$root/root/.acme.sh/${domain}_ecc/$domain.key"
        elif [[ -f "$root/root/.acme.sh/$domain/fullchain.cer" && -f "$root/root/.acme.sh/$domain/$domain.key" ]]; then
            chain="$root/root/.acme.sh/$domain/fullchain.cer"
            key="$root/root/.acme.sh/$domain/$domain.key"
        elif [[ -z $root ]]; then
            printf '未找到 %s 的现有证书，正在通过 Let'\''s Encrypt (HTTP-01 / 80 端口) 自动申请…\n' "$domain" >&2
            install_certbot_if_missing
            certbot_args=(certonly --standalone --non-interactive --agree-tos --key-type ecdsa -d "$domain")
            if [[ -n $acme_email ]]; then
                certbot_args+=(--email "$acme_email")
            else
                certbot_args+=(--register-unsafely-without-email)
            fi
            certbot "${certbot_args[@]}" || fail '自动申请证书失败：请确认域名 A 记录已指向本机公网 IP 且 TCP 80 端口空闲并已放行'
            chain="/etc/letsencrypt/live/$domain/fullchain.pem"
            key="/etc/letsencrypt/live/$domain/privkey.pem"
            auto_certbot=true
        else
            fail '请准备好证书链和私钥，或传入绝对路径'
        fi
    fi
    if [[ $# == 5 ]]; then
        html=$5
        [[ $html == /* && -f $html ]] || fail '指定的 HTML 首页不存在，请使用绝对路径'
    elif [[ -f "$root/var/www/html/index.html" ]]; then
        html="$root/var/www/html/index.html"
    else
        html=
        auto_html=true
    fi
    for file in "$chain" "$key"; do
        [[ $file == /* && -f $file ]] || fail '证书链和私钥必须为已存在的绝对路径'
    done
    action=install
    set -- install "$domain" 443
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
if [[ ! -d $admin ]]; then
    [[ $action == install ]] || fail '请先安装'
    for path in "$conf/server.json" "$conf/users.json" "$state/installed" "$bin" "$unit"; do
        [[ ! -e $path && ! -L $path ]] || fail "发现已有安装，拒绝覆盖 $path"
    done
    host=${2:-${SERVER_IP:-}}
    if [[ -z $host && -z $root ]]; then
        # Never contact an address service when a host was supplied.
        printf '正在通过 ipify 检测公网地址…\n' >&2
        for family in 4 6; do
            if detected=$(curl -q "-$family" -fsS --proto '=https' --max-time 7 https://api64.ipify.org); then
                if [[ $detected =~ ^[0-9]+(\.[0-9]+){3}$ || ( $detected == *:* && $detected =~ ^[[:xdigit:]:.]+$ ) ]]; then
                    host=$detected
                    break
                fi
            fi
        done
    fi
    if [[ -z $host ]]; then
        [[ -t 0 ]] || fail '无法检测地址，请用 install HOST [PORT] 指定'
        printf '请输入手机可访问的域名或公网 IP（不带端口） ' >&2
        read -r host
    fi
    port=${3:-${PORT:-4433}}
    [[ $port =~ ^[1-9][0-9]{0,4}$ ]] && (( port >= 1024 && port <= 65535 )) || [[ -n $domain && $port == 443 ]] || fail '端口范围为 1024–65535'
    if [[ $host == *:* ]]; then
        [[ $host =~ ^[[:xdigit:]:.]+$ && $host != :: ]] || fail '请输入不带方括号的 IPv6 地址'
        addr="[$host]:$port"; listen="[::]:$port"
    else
        [[ $host =~ ^[a-zA-Z0-9][a-zA-Z0-9.-]*$ && $host != 0.0.0.0 ]] || fail '请只输入域名或 IP'
        addr="$host:$port"; listen="0.0.0.0:$port"
    fi
    "$source_bin" init --dir "$work/new" --addr "$addr" --listen "$listen" --server-name "$host"
    if [[ -n $domain ]]; then
        for file in site.pem site.key index.html; do
            [[ ! -e $conf/$file && ! -L $conf/$file ]] || fail "已有文件 $file"
        done
        install -m600 -- "$chain" "$work/new/site.pem"
        install -m600 -- "$key" "$work/new/site.key"
        if $auto_html; then
            generate_default_html "$domain" "$work/default-index.html"
            install -m600 -- "$work/default-index.html" "$work/new/index.html"
        else
            install -m600 -- "$html" "$work/new/index.html"
        fi
        printf '%s\n' "$domain" > "$work/new/https-domain"
        python3 -I - "$work/new/server.json" "$domain" <<'WEB'
import json, sys
from pathlib import Path
path = Path(sys.argv[1])
config = json.loads(path.read_bytes())
config["web"] = dict(domain=sys.argv[2], chain="site.pem", private_key="site.key", index="index.html")
path.write_text(json.dumps(config, indent=2))
WEB
        if $auto_certbot; then
            install_certbot_renew_hook
        fi
    fi
    (cd "$work/new" && "$source_bin" check server.json --server)
    printf '%s\n' "$addr" >"$work/new/endpoint"
    # Survive an interrupted first start, without restoring a revoked phone.
    touch "$work/new/first-boot"
    mv -T -- "$work/new" "$admin"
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
    tmp=$(mktemp "$conf/.new.XXXXXXXX") || return 1
    install -m 0600 -- "$1" "$tmp" || return 1
    if [[ -z $root ]]; then chown lyris:lyris "$tmp" || return 1; fi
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
    if [[ -f $admin/https-domain ]]; then
        for file in site.pem site.key index.html; do
            [[ ! -L $conf/$file ]] || fail '拒绝符号链接'
            if [[ ! -e $conf/$file ]]; then publish_private "$admin/$file" "$conf/$file"; fi
        done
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
reload_config() {
    validate_service "$bin" && { [[ -n $root ]] || systemctl reload lyris.service; }
}
if [[ $action == registration || $action == renew ]]; then
    mkdir "$work/check"
    files=(server.json users.json)
    if [[ -f $admin/https-domain ]]; then files+=(site.key site.pem index.html); fi
    for file in "${files[@]}"; do
        [[ -f $conf/$file && ! -L $conf/$file ]] || fail '需要完整的一键安装配置'
        cp -- "$conf/$file" "$work/$file"
        cp -- "$work/$file" "$work/check/$file"
    done
    mkdir "$work/check/invites"
    if [[ $action == registration ]]; then
        changed=(server.json)
        python3 -I - "$work/check/server.json" "$2" <<'MODE'
import json, sys
from pathlib import Path
path = Path(sys.argv[1])
config = json.loads(path.read_bytes())
config["registration"] = sys.argv[2]
path.write_text(json.dumps(config, indent=2))
MODE
    else
        [[ -f $admin/https-domain ]] || fail '仅支持 HTTPS 实例'
        live=$root/etc/letsencrypt/live/$(<"$admin/https-domain")
        chain=${2:-$live/fullchain.pem}
        key=${3:-$live/privkey.pem}
        [[ $chain == /* && $key == /* && -f $chain && -f $key ]] || fail '请提供证书链和私钥的绝对路径'
        changed=(site.key site.pem)
        install -m600 -- "$key" "$work/check/site.key"
        install -m600 -- "$chain" "$work/check/site.pem"
    fi
    (cd "$work/check" && "$bin" check server.json --server)
    apply_config() {
        local file
        for file in "${changed[@]}"; do publish_private "$work/check/$file" "$conf/$file" || return 1; done
        reload_config
    }
    if ! apply_config; then
        for file in "${changed[@]}"; do publish_private "$work/$file" "$conf/$file"; done
        reload_config || fail '请检查服务日志'
        fail '已恢复旧配置'
    fi
    for file in "${changed[@]}"; do mv -fT "$work/check/$file" "$admin/$file"; done
    printf '配置已校验并更新。\n'
    exit 0
fi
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
    if [[ ! -t 1 || ! -f $admin/nodes/phone.json ]] || { [[ -z $root ]] && ! $restart; }; then
        exit 0
    fi
    # Only refresh an existing, still authorized device on an interactive upgrade.
    action=node
    set -- node phone
fi
if [[ $action == install ]]; then
    validate_service "$bin"
    if [[ -z $root ]]; then
        systemctl enable --now lyris.service
        running || fail '启动失败，请检查端口和 journalctl -u lyris.service'
    fi
    printf '节点地址 %s，请在云安全组和防火墙允许对应的 TCP、UDP 端口。\n' "$(<"$admin/endpoint")"
    if [[ ! -f $admin/first-boot && ! -e $admin/nodes/phone.json ]]; then
        printf '已保留原有授权。如需给新设备签发节点，使用 node 新设备名。\n'
        exit 0
    fi
    action=node
    device=phone
else
    device=${2:-}
fi
if [[ $action == list ]]; then
    "$bin" users list --dir "$admin"
    exit 0
fi

cmp -s "$admin/users.json" "$conf/users.json" || fail '运行端授权表已手动修改，请先核对'
if [[ $action == node || $action == invite ]]; then
    if grep -Eq '"registration"[[:space:]]*:[[:space:]]*"off"' "$conf/server.json"; then
        printf '注册已关闭。已有设备不受影响。签发前请执行 registration window。\n' >&2
        exit 0
    fi
    if [[ -f $admin/https-domain ]]; then action=node; fi
fi
forget_link() {
    local id
    if [[ -f $profile.grant && ! -L $profile.grant ]]; then
        id=$(<"$profile.grant")
        [[ $id =~ ^[A-Za-z0-9_-]{43}$ ]] || fail '无效的设备记录'
        rm -f -- "$conf/invites/$id" "$profile.grant"
    fi
}
show_node() {
    local grants id
    if [[ $device == phone && -f $admin/first-boot ]]; then rm -- "$admin/first-boot"; fi
    if [[ ! -t 1 ]]; then
        printf '已保存设备节点，重定向时不输出凭据。请在终端运行本脚本并加上 node %s。\n' "$device"
        return
    fi
    if ! "$bin" node --help | grep -q -- '--link-dir'; then
        printf '旧版服务端请先运行本脚本的 update，再运行 node %s。\n' "$device"
        return
    fi
    mkdir "$work/links"
    "$bin" node "$profile" --link-dir "$work/links" > "$work/link"
    grants=("$work/links/"*)
    [[ ${#grants[@]} == 1 && -f ${grants[0]} ]] || fail '未生成唯一设备授权'
    id=${grants[0]##*/}
    [[ $id =~ ^[A-Za-z0-9_-]{43}$ ]] || fail '无效的设备授权'
    forget_link
    printf '%s\n' "$id" > "$work/grant"
    mv -fT "$work/grant" "$profile.grant"
    publish_private "${grants[0]}" "$conf/invites/$id"
    printf '\n复制下面一行到 Lyris 0.4.10 及以上版本「节点 → ＋ → 从剪贴板导入」。\n'
    if [[ -f $admin/https-domain ]]; then
        sed 's|^lyris://s/|lyris://w/|' "$work/link"
    else
        cat "$work/link"
    fi
    printf '\nTCP · 10 分钟内导入一次。导入后可长期使用。重新生成请运行本脚本的 node %s。\n' "$device"
}
profiles=$admin/nodes
[[ ! -L $profiles ]] || fail '节点目录不能为符号链接'
mkdir -p -m 0700 "$profiles"
profile="$profiles/$device.json"
[[ ! -L $profile ]] || fail '节点配置不能为符号链接'
if [[ $action == node && -f $profile ]]; then
    "$bin" users list --dir "$admin" | grep -Fx -- "$device" >/dev/null || fail '设备已撤销'
    show_node
    exit 0
fi
mkdir "$work/issue" "$work/issue/invites"
cp "$admin/issuer.json" "$admin/users.json" "$work/issue/"
operation=$action
if [[ $action == node ]]; then operation=add; fi
"$bin" users "$operation" "$device" --dir "$work/issue" >"$work/result"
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
if [[ $action == node ]]; then
    mv -fT "$work/issue/$device.json" "$profile"
    show_node
elif [[ $action == invite ]]; then
    mv -fT "$work/result" "$state/latest.invite"
    printf '设备 %s 的邀请在 10 分钟内可用一次。请在手机的「节点 → ＋ → 从剪贴板导入」中使用。\n' "$device"
    if [[ -t 1 ]]; then cat "$state/latest.invite"; fi
    printf '找回刚才的邀请请运行 sudo cat %s/latest.invite\n' "$state"
else
    if [[ $device == phone && -f $admin/first-boot ]]; then rm -- "$admin/first-boot"; fi
    forget_link
    if [[ -f $profile ]]; then rm -- "$profile"; fi
    printf '已撤销 %s 的授权。\n' "$device"
fi
