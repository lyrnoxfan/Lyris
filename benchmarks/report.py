#!/usr/bin/env python3
"""Validate loopback experiment rows and render a compact bilingual report."""
import json
import os
from pathlib import Path
import sys

source, out = (Path(x) for x in sys.argv[1:])
rows = [
    json.loads(line.split('LYRIS_METRIC ', 1)[1])
    for line in source.read_text().splitlines() if 'LYRIS_METRIC ' in line
]
if not rows:
    raise SystemExit("No measurements found")
seeds = {row["seed"] for row in rows}
if len(seeds) != 1:
    raise SystemExit("Mixed seeds in experiment log")
intervals = {row.get("interval_ms", 2) for row in rows}
if len(intervals) != 1:
    raise SystemExit("Mixed injection rates")
profiles = {row["profile"] for row in rows}
if profiles != set(os.environ.get("LYRIS_PROFILES", "ABCDEF")):
    raise SystemExit("Missing or unexpected network profiles")
expected = {("UDP", "raw")} | {
    (cc, mode) for cc in ("cubic", "new_reno", "bbr")
    for mode in ("off", "fixed", "adaptive")
}
seen = set()
lines = [
    "# Loopback results · 回环测试结果",
    "",
    f"Seed / 种子 `{rows[0]['seed']}` · Interval / 间隔 {next(iter(intervals))} ms",
    "",
    "See benchmarks/README.md for workload, measurement definitions and limitations.",
    "测试条件、统计口径与局限性见 benchmarks/README.md。",
    "",
    "All times in milliseconds. Loss before repair is the missing source count.",
    "时间单位为毫秒。修复前缺失为接收端未见的源消息数。浮点值四舍五入。",
    "",
    "| Link | CC | FEC | Rx/Tx | Missing | Saved | Mb/s | Handshake | First | P50 | P95 | P99 | Recovery | Sent KiB | Repair KiB | CPU % | RSS MiB |",
    "|:--|:--|:--|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|",
]
for row in rows:
    config = row["config"] or {}
    key = row["profile"], config.get("cc", "UDP"), config.get("mode", "raw")
    if key in seen:
        raise SystemExit(f"Duplicate row {key}")
    seen.add(key)
    if row["received"] != row["sent"] - row["physical_sources_missing"] + row["repaired_missing"]:
        raise SystemExit(f"Unbalanced source counts {key}")
    if row["repaired_missing"] > row["reconstructed_symbols"]:
        raise SystemExit(f"Invalid recovery counts {key}")
    record = [
        *key, f'{row["received"]}/{row["sent"]}', row["physical_sources_missing"], row["repaired_missing"],
        row["goodput_mbps"], row["handshake_ms"], row["first_ms"], row["p50_ms"], row["p95_ms"], row["p99_ms"],
        row["recovery_ms"], row["forward_bytes"] / 1024, row["repair_bytes_generated"] / 1024,
        100 * row["cpu_ms"] / row["cpu_wall_ms"], row["rss_kib"] / 1024
    ]
    lines.append("| " + " | ".join(
        "—" if x is None else f"{x:.2f}" if isinstance(x, float) else str(x)
        for x in record
    ) + " |")

for profile in profiles:
    if {key[1:] for key in seen if key[0] == profile} != expected:
        raise SystemExit(f"Incomplete matrix for {profile}")
out.mkdir(parents=True, exist_ok=True)
(out / "results.jsonl").write_text("".join(json.dumps(x, sort_keys=True) + "\n" for x in rows))
(out / "results.md").write_text("\n".join(lines) + "\n")
print(f"{len(rows)} rows validated in {out}")
