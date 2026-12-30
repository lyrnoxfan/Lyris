#!/bin/sh
# Uninstall only verified, managed files. Keep the account and private state.
set -eu
root=${DESTDIR:-}
if [ -n "$root" ]; then
    case "$root" in /*) ;; *) exit 1;; esac
    [ -d "$root" ] && [ "$(realpath -- "$root")" != / ] || exit 1
else
    [ "$(id -u)" -eq 0 ] || exit 1
fi
state="$root/var/lib/lyris"
bin="$root/usr/local/bin/lyris"
unit="$root/etc/systemd/system/lyris.service"
[ -d "$state" ] || exit 0
[ ! -L "$state" ] && [ ! -L "$state/installed" ] || exit 1
exec 9<"$state"
flock -x 9
[ -f "$state/installed" ] || exit 0
read -r digest unit_digest < "$state/installed"
lyris_check() {
    [ ! -L "$1" ] || exit 1
    if [ -e "$1" ]; then
        if [ ! -f "$1" ] || [ "$(sha256sum < "$1" | cut -d' ' -f1)" != "$2" ]; then
            printf 'Refusing to remove locally modified %s\n' "$1" >&2
            exit 1
        fi
    fi
}
lyris_check "$bin" "$digest"
lyris_check "$unit" "$unit_digest"
if [ -z "$root" ] && [ -d /run/systemd/system ] && [ -f "$unit" ]; then
    systemctl disable --now lyris.service
fi
rm -f -- "$bin" "$unit" "$state/installed"
if [ -z "$root" ] && [ -d /run/systemd/system ]; then
    systemctl daemon-reload
fi
printf '%s\n' "Removed managed files. Preserved /etc/lyris and the service account."
