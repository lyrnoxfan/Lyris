#!/usr/bin/env bash
# Usage: LYRIS_PROFILES=AF LYRIS_SEED=41001 ./benchmarks/run.sh [output-directory]
# Runs only loopback traffic. Does not need or request elevated privileges.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
out="${1:-target/benchmarks}"
mkdir -p -- "$out"
cargo test --locked --release --test fec_erasure -- --nocapture \
  | tee "$out/erasure.log"
sed -n 's/^.*LYRIS_ERASURE //p' "$out/erasure.log" > "$out/erasure.csv"
test "$(wc -l < "$out/erasure.csv")" -eq 19
cargo test --locked --release --test fec_benchmark -- --ignored --nocapture --test-threads=1 \
  | tee "$out/loopback.log"
python3 benchmarks/report.py "$out/loopback.log" "$out"
