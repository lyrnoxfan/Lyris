#!/usr/bin/env bash
# The test runs without privileged host sockets or access to an external interface.
set -euo pipefail
cd "$(dirname "$0")/.."
exe=$(cargo test --locked --bin lyris --no-run --message-format=json | python3 -c 'import sys,json; print([i["executable"] for i in map(json.loads,sys.stdin) if i.get("executable") and i["target"]["name"]=="lyris"][0])')
work=$(mktemp -d "$PWD/target/netns.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
export LYRIS_TEST_STATE="$work/state" XTABLES_LOCKFILE="$work/xtables.lock"
LYRIS_PARENT_NET=$(readlink /proc/self/ns/net)
export LYRIS_PARENT_NET
unshare --user --map-root-user --net sh -eu -c '
 test "$(readlink /proc/self/ns/net)" != "$LYRIS_PARENT_NET"
 test "$(id -u)" = 0
 ip link set lo up
 ip addr add 192.0.2.1/32 dev lo
 ip route add 192.0.2.0/24 dev lo src 192.0.2.1
 ip -6 addr add 2001:db8::1/128 dev lo nodad
 ip -6 route add 2001:db8::/64 dev lo src 2001:db8::1
 exec "$1" --ignored --exact guard::rules::tests::namespace_interception --nocapture
' sh "$exe"
