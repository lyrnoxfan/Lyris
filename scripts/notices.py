"""Collect the license texts of locked Cargo dependencies from local crate sources."""

import json
from pathlib import Path
import subprocess


def main():
    meta = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--format-version", "1", "--locked"]
        )
    )
    for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
        if p["id"] == meta["resolve"]["root"]:
            continue
        root = Path(p["manifest_path"]).parent
        print(
            f"\n===== {p['name']} {p['version']} | {p['license'] or 'see license file'} ====="
        )
        print(f"https://crates.io/crates/{p['name']}/{p['version']}")
        files = []
        for f in sorted(root.iterdir()):
            if f.name.upper().startswith(
                ("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT")
            ):
                if f.is_dir():
                    files.extend(sorted(f.glob("*")))
                else:
                    files.append(f)
        if p.get("license_file"):
            files.append(root / p["license_file"])
        found = False
        for file in dict.fromkeys(files):
            if (
                not file.is_file()
                or file.is_symlink()
                or not file.resolve().is_relative_to(root.resolve())
            ):
                continue
            if file.stat().st_size > 1_048_576:
                raise ValueError("unexpectedly large legal notice")
            print(f"\n--- {file.relative_to(root)} ---")
            print(file.read_text("utf-8", errors="replace"))
            found = True
        if not found:
            print(
                "No standalone license text in the crate root. See the upstream distribution."
            )


if __name__ == "__main__":
    main()
