#!/bin/sh
# All file operations are staged in a private scratch directory.
set -eu
umask 077
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
binary=${1:-"$here/../../target/debug/lyris"}
stage=$(mktemp -d "${TMPDIR:-/tmp}/lyris-stage.XXXXXXXX")
lyris_test_cleanup() { rm -rf -- "$stage"; }
trap lyris_test_cleanup EXIT
trap 'exit 1' HUP INT TERM
export DESTDIR="$stage"
export LYRIS_SHA256
LYRIS_SHA256=$(sha256sum <"$binary" | cut -d' ' -f1)
"$here/install.sh" "$binary"
program="$stage/usr/local/bin/lyris"
config="$stage/etc/lyris"
unit="$stage/etc/systemd/system/lyris.service"
test -x "$program" && test -f "$unit"
test "$(stat -c %a "$program")" = 755
test "$(stat -c %a "$unit")" = 644
"$program" init --dir "$stage/authority" --listen 127.0.0.1:4433 --addr 127.0.0.1:4433 --server-name example.test
"$program" users add alpha --dir "$stage/authority"
for file in server.json users.json; do
    install -m 0600 "$stage/authority/$file" "$config/$file"
done
"$here/install.sh" "$binary"
"$here/update.sh" "$binary"
if LYRIS_SHA256=incorrect "$here/update.sh" "$binary" 2>/dev/null; then exit 1; fi
(
    cd "$config"
    "$program" check server.json --server
)
if command -v systemd-analyze >/dev/null; then
    # Verify the unit with a private runtime and the staged executable path.
    # This does not start a service or write to the host's /run/systemd.
    mkdir -p "$stage/runtime"
    awk -v prog="$program" '{gsub("/usr/local/bin/lyris",prog);print}' "$unit" > "$stage/lyris.service"
    XDG_RUNTIME_DIR="$stage/runtime" systemd-analyze --user --generators=no --man=no verify "$stage/lyris.service"
fi
cp "$unit" "$stage/original"
printf '# Local change\n' >>"$unit"
if "$here/uninstall.sh" 2>/dev/null; then exit 1; fi
if "$here/update.sh" "$binary" 2>/dev/null; then exit 1; fi
mv "$stage/original" "$unit"
"$here/uninstall.sh"
"$here/uninstall.sh"
test ! -e "$program" && test ! -e "$unit"
for file in server.json users.json; do
    cmp "$stage/authority/$file" "$config/$file"
    test "$(stat -c %a "$config/$file")" = 600
done
printf '%s\n' "Staged installation and removal checks passed"

python3 "$here/../../tests/quick_install.py" "$binary"
