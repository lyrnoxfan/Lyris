#!/usr/bin/env bash
# Local validation. All traffic terminates on loopback. Opt-in namespace tests
# are kept separate as some CI runners prohibit unprivileged network namespaces.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
if [[ -z "${LYRIS_BIN:-}" ]]; then
    cargo build --locked
    export LYRIS_BIN="$PWD/target/debug/lyris"
fi
python3 tests/e2e.py
python3 tests/web.py
python3 tests/web_refusal.py
python3 tests/web_h3_blackhole.py
python3 tests/web_session_retry.py
python3 tests/quic_hello_stall.py
python3 tests/client_chain.py
bash tests/device_check.sh
python3 tests/lifecycle.py
python3 tests/migration.py
python3 tests/churn.py
python3 tests/encrypted_dns.py
python3 tests/dns_pipeline.py
python3 tests/config_schema.py
scripts/linux/test-install.sh "$LYRIS_BIN"
