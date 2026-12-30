#!/bin/sh
# Install only a locally supplied binary and unit. Credentials belong to the
# administrator and are never generated, copied, or replaced by this script.
set -eu
umask 077
root=${DESTDIR:-}
base=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd -P)
src=${1:-"$base/target/release/lyris"}
unit="$base/deploy/lyris.service"
bin="$root/usr/local/bin/lyris"
service="$root/etc/systemd/system/lyris.service"
state="$root/var/lib/lyris"
conf="$root/etc/lyris"

lyris_fail() { printf '%s\n' "$1" >&2; exit 1; }
lyris_hash() { sha256sum < "$1" | cut -d' ' -f1; }
[ "$#" -le 1 ] || lyris_fail "Usage: install.sh [local-binary]"
[ -f "$src" ] && [ -f "$unit" ] || lyris_fail "Missing local binary or service file"
if [ -n "$root" ]; then
    case "$root" in /*) ;; *) lyris_fail "DESTDIR must be absolute";; esac
    [ -d "$root" ] && [ "$(realpath -- "$root")" != / ] || lyris_fail "Use a dedicated staging directory"
else
    [ "$(id -u)" -eq 0 ] || lyris_fail "Run as root or set DESTDIR to an empty staging directory"
fi
for path in "$bin" "$service" "$state" "$state/installed" "$conf" "$conf/invites"; do
    [ ! -L "$path" ] || lyris_fail "Refusing symbolic link at $path"
done
digest=$(lyris_hash "$src")
if [ -n "${LYRIS_SHA256:-}" ]; then
    [ "$LYRIS_SHA256" = "$digest" ] || lyris_fail "Binary SHA-256 mismatch"
fi
mkdir -p -- "$state"
exec 9<"$state"
flock -x 9
# Only the HTTPS installer requests a privileged port. Track the rendered
# service by its own digest so update and uninstall still protect local edits.
rendered=
if [ -f "$state/authority/https-domain" ]; then
    rendered=$(mktemp "$state/unit.XXXXXXXX")
    trap 'rm -f -- "$rendered"' EXIT
    sed -e 's/^AmbientCapabilities=$/AmbientCapabilities=CAP_NET_BIND_SERVICE/' \
        -e 's/^CapabilityBoundingSet=$/CapabilityBoundingSet=CAP_NET_BIND_SERVICE/' "$unit" > "$rendered"
    unit=$rendered
fi
unit_digest=$(lyris_hash "$unit")
old_bin=
old_unit=
if [ -f "$state/installed" ]; then
    read -r old_bin old_unit < "$state/installed"
fi
lyris_managed() {
    if [ -e "$1" ]; then
        [ -f "$1" ] || lyris_fail "Expected regular file at $1"
        actual=$(lyris_hash "$1")
        [ "$actual" = "$2" ] || [ "$actual" = "$3" ] || lyris_fail "Refusing to replace locally modified $1"
    fi
}
lyris_managed "$bin" "$old_bin" "$digest"
lyris_managed "$service" "$old_unit" "$unit_digest"
if [ -z "$root" ]; then
    if ! getent passwd lyris >/dev/null; then
        useradd --system --no-create-home --user-group --home-dir /nonexistent --shell /usr/sbin/nologin lyris
    fi
    [ "$(id -u lyris)" != 0 ] && [ "$(id -gn lyris)" = lyris ] || lyris_fail "Unexpected lyris account"
    case "$(getent passwd lyris | cut -d: -f7)" in */nologin|*/false) ;; *) lyris_fail "Expected a dedicated non-login lyris account";; esac
    if [ ! -d "$conf" ]; then install -d -m 0750 -o root -g lyris "$conf"; fi
    if [ ! -d "$conf/invites" ]; then install -d -m 0700 -o lyris -g lyris "$conf/invites"; fi
else
    mkdir -p -- "$conf/invites"
fi
for d in "$root/usr/local/bin" "$root/etc/systemd/system"; do
    if [ ! -d "$d" ]; then install -d -m 0755 "$d"; fi
done
tmp=
lyris_cleanup() { if [ -n "$rendered" ]; then rm -f -- "$rendered"; fi; if [ -n "$tmp" ]; then rm -f -- "$tmp"; fi; }
trap lyris_cleanup EXIT
trap 'exit 1' HUP INT TERM
lyris_publish() {
    tmp=$(mktemp "$2.tmp.XXXXXXXX")
    install -m "$3" -- "$1" "$tmp"
    [ "$(lyris_hash "$tmp")" = "$4" ] || lyris_fail "Source changed during install"
    mv -fT -- "$tmp" "$2"
    tmp=
}
lyris_publish "$src" "$bin" 0755 "$digest"
lyris_publish "$unit" "$service" 0644 "$unit_digest"
tmp=$(mktemp "$state/installed.XXXXXXXX")
printf '%s %s\n' "$digest" "$unit_digest" >"$tmp"
mv -fT -- "$tmp" "$state/installed"
tmp=
if [ -z "$root" ] && [ -d /run/systemd/system ]; then
    systemctl daemon-reload
fi
printf '%s\n' "Installed $bin. Configuration and credentials preserved."
