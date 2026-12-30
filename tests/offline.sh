#!/usr/bin/env bash
# Exercise the single-file release installer with network and systemd bypassed.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
bundle=$(realpath "${1:?offline installer path}")
export DESTDIR="$work/stage"
mkdir -m 0700 "$DESTDIR"
cd "$work"
bash "$bundle" install 127.0.0.1 > result
if grep -q 'lyris://' result; then exit 1; fi
test -s "$DESTDIR/var/lib/lyris/authority/nodes/phone.json"
test "$(bash "$bundle" list)" = phone
bash "$bundle" uninstall >/dev/null
test ! -e "$DESTDIR/usr/local/bin/lyris"
# An edited archive must fail before executing anything from the package.
sed '/^base64 -d/{n;s/^./!/;}' "$bundle" > broken.sh
if bash broken.sh install 127.0.0.1 >/dev/null 2>&1; then exit 1; fi
test ! -e "$DESTDIR/usr/local/bin/lyris"
echo 'PASS single-file installer, list, uninstall and corrupt payload rejection'
