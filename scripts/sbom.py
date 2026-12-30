#!/usr/bin/env python3
"""Emit CycloneDX without serializing local build paths or registry credentials."""

import json
import subprocess


def main():
    meta = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--locked", "--format-version", "1"]
        )
    )
    refs = {p["id"]: f"pkg:cargo/{p['name']}@{p['version']}" for p in meta["packages"]}
    root = meta["resolve"]["root"]
    components = []
    for pkg in meta["packages"]:
        ref = refs[pkg["id"]]
        item = {
            "type": "application" if pkg["id"] == root else "library",
            "bom-ref": ref,
            "purl": ref,
            "name": pkg["name"],
            "version": pkg["version"],
        }
        if pkg.get("license"):
            item["licenses"] = [{"expression": pkg["license"].replace("/", " OR ")}]
        if pkg["id"] == root:
            app = item
        else:
            components.append(item)
    edges = [
        {
            "ref": refs[n["id"]],
            "dependsOn": sorted({refs[v] for v in n["dependencies"]}),
        }
        for n in meta["resolve"]["nodes"]
    ]
    print(
        json.dumps(
            {
                "bomFormat": "CycloneDX",
                "specVersion": "1.5",
                "version": 1,
                "metadata": {"component": app},
                "components": components,
                "dependencies": edges,
            },
            indent=2,
            sort_keys=True,
        )
    )


if __name__ == "__main__":
    main()
