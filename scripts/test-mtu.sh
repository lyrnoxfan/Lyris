#!/usr/bin/env bash
# Repeat cold HTTPS, relaying and UDP fragmentation through the real client.
# Every interface change is confined to a fresh user and network namespace.
set -euo pipefail
cd "$(dirname "$0")/.."
export LYRIS_BIN="${LYRIS_BIN:-$PWD/target/debug/lyris}"
test -x "$LYRIS_BIN"
export LYRIS_PARENT_NET
LYRIS_PARENT_NET=$(readlink /proc/self/ns/net)
for mtu in 1280 1400 1500; do
    unshare --user --map-root-user --net sh -eu -c '
        here=$(readlink /proc/self/ns/net)
        test -n "$here" && test -n "$LYRIS_PARENT_NET" && test "$here" != "$LYRIS_PARENT_NET" || exit 1
        ip link set dev lo mtu "$1" up
        ip -o link show dev lo | grep -F "mtu $1 "
        printf "Isolated loopback MTU %s\n" "$1"
        exec python3 -u tests/e2e.py
    ' sh "$mtu"
done
