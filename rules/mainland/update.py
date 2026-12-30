#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Build editable domain and network tables from pinned upstream releases.

No external programs, protobuf plugins or generated bindings are needed.
The only online mode fetches the two specified files from a tagged release.
"""
import argparse
import hashlib
import ipaddress
import json
from pathlib import Path
import re
import tempfile
import urllib.parse
import urllib.request


ROOT = Path(__file__).resolve().parent
RELEASE = "https://github.com/Loyalsoldier/v2ray-rules-dat/releases/download/"
MAX_SIZE = 32 << 20


def check(ok, detail):
    if not ok:
        raise ValueError(detail)


def digest(data):
    return hashlib.sha256(data).hexdigest()


class ReleaseRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        url = urllib.parse.urlsplit(newurl)
        check(url.scheme == "https" and url.hostname in {
            "github.com", "release-assets.githubusercontent.com",
            "objects.githubusercontent.com"}, "unexpected release redirect")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def source(folder, tag, filename, sha):
    if folder is None:
        opener = urllib.request.build_opener(ReleaseRedirect)
        with opener.open(f"{RELEASE}{tag}/{filename}", timeout=60) as response:
            data = response.read(MAX_SIZE + 1)
    else:
        with (folder / filename).open("rb") as stream:
            data = stream.read(MAX_SIZE + 1)
    check(len(data) <= MAX_SIZE and digest(data) == sha, f"invalid {filename} digest or size")
    return memoryview(data)


def integer(data, pos):
    value = 0
    for shift in range(0, 70, 7):
        check(pos < len(data), "truncated protobuf varint")
        b = data[pos]
        pos += 1
        value |= (b & 127) << shift
        if b < 128:
            check(value < 1 << 64, "overlong integer")
            return value, pos
    raise ValueError("overlong protobuf varint")


def fields(data):
    check(isinstance(data, memoryview), "expected protobuf bytes")
    pos = 0
    while pos < len(data):
        key, pos = integer(data, pos)
        check(key >> 3 > 0, "empty protobuf field")
        value, pos = integer(data, pos)
        if key & 7 == 0:
            yield key >> 3, value
        else:
            check(key & 7 == 2 and value <= len(data) - pos, "invalid protobuf field")
            yield key >> 3, data[pos:pos + value]
            pos += value


def groups(data, wanted):
    # GeoSiteList/GeoIPList.entry=1. Each entry has country_code=1 and items=2.
    seen = set()
    for num, group in fields(data):
        check(num == 1, "unexpected group field")
        code = next(v for n, v in fields(group) if n == 1)
        check(isinstance(code, memoryview) and len(code) <= 256, "invalid group name")
        code = code.tobytes().decode("utf-8").upper()
        if code in wanted:
            check(code not in seen, "duplicate group")
            seen.add(code)
            yield code, fields(group)
    check(seen == wanted, "missing rule category")


def domains(data):
    rules, regexes, totals = {}, set(), {}
    for category, rows in groups(data, {"CN", "GEOLOCATION-!CN"}):
        count = 0
        for num, entry in rows:
            if num == 1:
                continue
            check(num == 2, "unknown geosite field")
            row = list(fields(entry))
            kind = dict(row).get(1, 0)
            raw = dict(row)[2]
            check(isinstance(raw, memoryview) and 0 < len(raw) <= 1024, "invalid domain length")
            value = raw.tobytes().decode("ascii")
            attrs = {dict(fields(v))[1].tobytes().decode("ascii") for n, v in row if n == 3}
            direct = category == "CN" and "!cn" not in attrs
            count += 1
            check(count <= 300000, "rule category too large")
            if kind == 1:
                check(value.isprintable() and len(regexes) < 512, "invalid regular expression")
                regexes.add(("+" if direct else "-") + value)
            else:
                check(kind in (2, 3), "unsupported rule type, review before updating")
                value = value.rstrip(".").lower()
                check(len(value) <= 253 and all(re.fullmatch("[a-z0-9_-]{1,63}", part)
                     for part in value.split(".")), "invalid domain")
                flag = "D" if direct else "P"
                rules.setdefault(value, set()).add(flag if kind == 2 else flag.lower())
        totals[category] = count
    check(totals["CN"] >= 10000 and totals["GEOLOCATION-!CN"] >= 1000,
          "unexpectedly small domain list")
    lines = sorted(regexes)
    lines.extend(domain + "\t" + "".join(sorted(rules[domain])) for domain in sorted(rules))
    return ("\n".join(lines) + "\n").encode("ascii"), totals


def networks(data):
    result = []
    for _, rows in groups(data, {"CN"}):
        for num, entry in rows:
            if num == 1 or (num == 3 and entry == 0):
                continue
            check(num == 2, "unexpected or inverse network group")
            row = dict(fields(entry))
            ip = ipaddress.ip_address(row[1].tobytes())
            network = ipaddress.ip_network((ip, row[2]), strict=True)
            check(network.prefixlen > 0 and len(result) < 40000, "invalid CN prefix")
            result.append(network)
    result.sort(key=lambda net: (net.version, int(net.network_address)))
    for a, b in zip(result, result[1:]):
        check(a.version != b.version or not a.overlaps(b), "overlapping networks")
    counts = {f"ipv{v}": sum(item.version == v for item in result) for v in [4, 6]}
    check(min(counts.values()) >= 100, "unexpectedly small network list")
    return "".join(f"{net}\n" for net in result).encode("ascii"), counts


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-dir", type=Path, help="local copies of both DAT files")
    parser.add_argument("--verify", action="store_true", help="offline verification of packaged tables")
    parser.add_argument("--tag")
    parser.add_argument("--geosite-sha256")
    parser.add_argument("--geoip-sha256")
    args = parser.parse_args()
    replace_pins = any([args.tag, args.geosite_sha256, args.geoip_sha256])
    if replace_pins:
        check(not args.verify and all([args.tag, args.geosite_sha256, args.geoip_sha256]),
              "a new tag requires both independently reviewed source hashes")
        tag = args.tag
        inputs = {"geosite.dat": args.geosite_sha256, "geoip.dat": args.geoip_sha256}
    else:
        old = json.loads((ROOT / "pins.json").read_text())
        tag, inputs = old["tag"], old["inputs"]
        if args.verify:
            for name in ("domains.idx", "networks.idx"):
                check(digest((ROOT / name).read_bytes()) == old["outputs"][name],
                      f"invalid {name} digest")
            print(f"Verified {tag} offline")
            return
    check(re.fullmatch("[0-9]{12}", tag), "invalid release tag")
    for sha in inputs.values():
        check(re.fullmatch("[a-f0-9]{64}", sha), "invalid pinned hash")
    files, counts = {}, {}
    for name, output, transform in [("geosite.dat", "domains.idx", domains),
                                     ("geoip.dat", "networks.idx", networks)]:
        content, metadata = transform(source(args.source_dir, tag, name, inputs[name]))
        files[output] = content
        counts.update(metadata)
    pins = {"tag": tag, "inputs": inputs, "outputs": {k: digest(v) for k, v in files.items()},
            "counts": counts}
    if not replace_pins:
        check(pins == old, "index drift for pinned sources")
    files["pins.json"] = (json.dumps(pins, indent=2, sort_keys=True) + "\n").encode()
    with tempfile.TemporaryDirectory(dir=ROOT) as tmp:
        for name, data in files.items():
            (Path(tmp) / name).write_bytes(data)
        for name in files:
            (Path(tmp) / name).replace(ROOT / name)
    print(f"Built {tag} with {counts}. Rebuild the core to pin these tables.")


if __name__ == "__main__":
    main()
