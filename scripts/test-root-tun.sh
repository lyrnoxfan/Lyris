#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --locked
LYRIS_TEST_PEER=$(cargo test --locked --bin lyris --no-run --message-format=json | python3 -c 'import sys,json; print(next(i["executable"] for i in map(json.loads,sys.stdin) if i.get("executable") and i["target"]["name"]=="lyris"))')
export LYRIS_TEST_PEER LYRIS_VPN_DOMAIN=1
for transport in h2 h3 https; do
    LYRIS_VPN_TRANSPORT="$transport" python3 tests/vpn.py
done
