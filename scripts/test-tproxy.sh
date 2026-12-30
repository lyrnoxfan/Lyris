#!/usr/bin/env bash
# The test runs without privileged host sockets or access to an external interface.
set -euo pipefail
cd "$(dirname "$0")/.."
exe=$(cargo test --locked --bin lyris --no-run --message-format=json | python3 -c 'import sys,json; print(next(i["executable"] for i in map(json.loads,sys.stdin) if i.get("executable") and i["target"]["name"]=="lyris"))')
work=$(mktemp -d "$PWD/target/netns.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
export LYRIS_TEST_STATE="$work/state" XTABLES_LOCKFILE="$work/xtables.lock"
unshare --user --map-root-user --net sh -eu -c '
 ip link set lo up
 ip addr add 192.0.2.1/32 dev lo
 exec "$1" --ignored --exact guard::rules::tests::namespace_interception --nocapture
' sh "$exe"
