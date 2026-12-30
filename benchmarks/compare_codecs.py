#!/usr/bin/env python3
"""Compare two trusted builds of tests/codec_perf.rs on the same Linux CPU."""

import argparse
import csv
import os
import statistics
import subprocess
import sys
from collections import defaultdict
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    args = parser.parse_args()
    cpu = min(os.sched_getaffinity(0))
    runs = [("before", args.before), ("after", args.after)]
    samples = defaultdict(list)
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(
        ["build", "pair", "mode", "lost_per_eight", "repeat", "ns_per_message"]
    )
    for pair in range(10):
        for label, binary in runs[:: 1 if pair % 2 == 0 else -1]:
            trial = subprocess.check_output(
                [
                    "taskset",
                    "-c",
                    str(cpu),
                    str(binary.resolve()),
                    "--ignored",
                    "--nocapture",
                ],
                text=True,
                timeout=120,
            )
            count = 0
            for line in trial.splitlines():
                if "LYRIS_CODEC " not in line:
                    continue
                mode, loss, repeat, elapsed = line.split("LYRIS_CODEC ")[1].split(",")
                if int(repeat) == 0:
                    continue
                count += 1
                samples[label, mode, loss].append(int(elapsed))
                writer.writerow([label, pair, mode, loss, repeat, elapsed])
            if count != 20:
                raise RuntimeError(f"{label} produced {count} measured rounds")
    for key, values in sorted(samples.items()):
        if len(values) != 50:
            raise RuntimeError("incomplete measurement")
        print(*key, statistics.median(values), file=sys.stderr)


if __name__ == "__main__":
    main()
