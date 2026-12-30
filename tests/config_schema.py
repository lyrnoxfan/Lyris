#!/usr/bin/env python3
"""Validate checked-in schemas and CLI behavior with temporary private identities."""

from contextlib import contextmanager
import json
import os
import socket
import subprocess
import tempfile
import time
from pathlib import Path

from jsonschema import Draft202012Validator, FormatChecker
from referencing import Registry, Resource


ROOT = Path(__file__).resolve().parents[1]
CONFIGS = ROOT / "configs"
BIN = Path(os.getenv("LYRIS_BIN", ROOT / "target/debug/lyris")).resolve()


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def validators():
    # Explicit local registry. No retrieval callback can make a network request.
    docs = {name: read(CONFIGS / f"{name}.schema.json")
            for name in ("client", "server", "common")}
    registry = Registry()
    for schema in docs.values():
        Draft202012Validator.check_schema(schema)
        registry = registry.with_resource(schema["$id"], Resource.from_contents(schema))
    return {name: Draft202012Validator(schema, registry=registry,
                                      format_checker=FormatChecker())
            for name, schema in docs.items() if name != "common"}


def cli(cwd, *args, data=None, ok=True, case=None):
    result = subprocess.run([BIN, *args], cwd=cwd, input=data, text=True,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=15)
    if result.returncode != (0 if ok else 1):
        # Never print a profile, credential, or the arguments of a failing command.
        raise RuntimeError(f"{case or args[0]} returned unexpected exit code {result.returncode}")
    return result.stdout


def check_schema(validator, value, label, expected):
    error = next(validator.iter_errors(value), None)
    if expected and error is not None:
        path = "/".join(map(str, error.absolute_path))
        raise AssertionError(f"{label} failed {error.validator} at /{path}")
    if not expected and error is None:
        raise AssertionError(f"{label} was accepted")


def check_fec_ranges(validator):
    # Cover both sides of each threshold in the shared schema's lookup tables.
    for data in range(2, 17):
        budget = (100 + data - 1) // data
        for parity, extra, expected in [
            (data // 2, budget, True),
            (data // 2 + 1, budget, False),
            (data // 2, budget - 1, False),
        ]:
            cfg = {"mode": "direct", "preset": "custom", "custom": {
                "data_shards": data, "parity_shards": parity, "max_extra_percent": extra}}
            check_schema(validator, cfg, f"FEC k={data}, m={parity}, budget={extra}", expected)
    print("Schema FEC boundaries passed for all 15 source shard counts")


def check_profiles(root, schemas):
    cli(root, "init", "--dir", "authority", "--listen", "127.0.0.1:4433",
        "--addr", "127.0.0.1:4433", "--server-name", "localhost")
    auth = root / "authority"
    cli(root, "users", "add", "phone", "--dir", "authority")
    server = read(auth / "server.json")
    client = read(auth / "phone.json")
    sample = read(CONFIGS / "loopback.json")
    cli(auth, "check", "server.json", "--server")
    cli(auth, "check", "phone.json")
    for name in ("issuer.json", "users.json", "server.json", "phone.json"):
        if (auth / name).stat().st_mode & 0o077:
            raise AssertionError("generated credentials must be private")

    settings = {"preset": "custom", "custom": {
        "mode": "adaptive", "cc": "new_reno", "data_shards": 8,
        "parity_shards": 2, "max_extra_percent": 30,
    }}
    dns = {"servers": [
        {"tag": "one", "address": "tls://resolver.example", "bootstrap": "127.0.0.1"},
        {"tag": "two", "address": "https://[::1]/dns-query"},
        {"tag": "three", "address": "udp://127.0.0.1:5353"},
        {"tag": "four", "address": "tcp://[::1]:5353"},
    ], "default": ["one", "two"], "strategy": "ipv6_first",
        "rules": [{"suffix": "home.arpa", "servers": ["four"], "fake_ip": False}]}
    complex_client = client | settings | {
        "mode": "rule", "listen": "[::1]:1081", "packages": {"10234": "org.example.app"},
        "upstreams": {"local": "socks5://127.0.0.1:2080"},
        "dns": dns | {"fake_ip": {}, "servers":
                      dns["servers"] + [{"tag": "exit", "address": "lyris://proxy"}]},
        "rules": [{"all": [{"uid": 10234}, {"not": {"network": "udp"}}],
                   "any": [{"suffix": "office.example"}, {"cidr": "2001:db8::/48"}],
                   "port": [443, 445], "outbound": "local"}],
    }
    positives = [
        ("client", "generated client", client),
        ("client", "mainland mode", client | {"mode": "mainland"}),
        ("client", "nested rules and split DNS", complex_client),
        ("client", "direct mode", {"mode": "direct"}),
        ("client", "minimal FEC", client | {"preset": "custom", "custom": {
            "data_shards": 2, "parity_shards": 1, "max_extra_percent": 50}}),
        ("client", "FEC disabled", client | {"preset": "custom", "custom": {
            "data_shards": 2, "parity_shards": 1, "max_extra_percent": 1, "mode": "off"}}),
        ("client", "transparent mode", client | {"transparent": True,
                                                  "guard": str(root / "guard.sock")}),
        ("client", "no-credential loopback", sample),
        ("server", "generated server", server),
        ("server", "real DNS and transport settings", server | settings | {"dns": dns}),
        ("server", "relay", server | {"listen": "127.0.0.1:4434", "next": client["nodes"][0]}),
    ]
    bad_clients = {
        "unbound listener": {"listen": "0.0.0.0:1080"},
        "public DNS": {"dns_listen": "[::]:53"},
        "missing guard": {"transparent": True},
        "zero limit": {"max_connections": 0},
        "oversized limit": {"max_connections": 65537},
        "unknown field": {"exec": "ignored"},
        "reserved name": {"nodes": [client["nodes"][0] | {"name": "direct"}]},
        "invalid transport": {"nodes": [client["nodes"][0] | {"transport": "unknown"}]},
        "missing nodes": {"nodes": []},
        "mainland needs a node": {"mode": "mainland", "nodes": []},
        "missing local deny": {"mode": "rule", "nodes": [], "rules": [{"outbound": "direct"}]},
        "missing DNS node": {"mode": "direct", "nodes": [], "dns": {"servers": [
            {"tag": "exit", "address": "lyris://proxy"}]}},
        "bad local route": {"mode": "rules", "nodes": [],
                            "rules": [{"outbound": "proxy"}, {"outbound": "block"}]},
        "nested outbound": {"rules": [{"outbound": "direct", "any": [{"outbound": "block"}]}]},
        "invalid nested key": {"rules": [{"outbound": "direct", "not": {"sufix": "test"}}]},
        "invalid CIDR": {"rules": [{"cidr": "192.0.2.0/33", "outbound": "block"}]},
        "invalid range": {"rules": [{"port": [0, 20], "outbound": "block"}]},
        "unsafe set": {"rules": [{"rule_set": "../escape", "outbound": "direct"}]},
        "missing settings": {"preset": "custom"},
        "ignored settings": {"preset": "auto", "custom": {}},
        "insufficient repair budget": {"preset": "custom", "custom": {"max_extra_percent": 12}},
        "implicit parity too large": {"preset": "custom", "custom": {"data_shards": 3,
                                                                     "max_extra_percent": 34}},
        "explicit parity too large": {"preset": "custom", "custom": {"parity_shards": 5}},
        "excess repair budget": {"preset": "custom", "custom": {"max_extra_percent": 51}},
        "bad DNS transport": {"dns": {"servers": [{"tag": "x", "address": "http://dns.test"}]}},
        "missing bootstrap": {"dns": {"servers": [{"tag": "x", "address": "tls://dns.test"}]}},
        "bad resolver group": {"dns": {"default": ["one", "one"]}},
        "unsafe lease": {"dns": {"fake_ip": {"ttl": 0}}},
        "missing pool": {"dns": {"rules": [{"suffix": "example.org", "fake_ip": True}]}},
    }
    bad_servers = {
        "missing secret": {k: v for k, v in server.items() if k != "key"},
        "unknown server field": server | {"command": "ignored"},
        "server FakeIP": server | {"dns": {"fake_ip": {}}},
        "recursive relay DNS": server | {"dns": {"servers": [
            {"tag": "exit", "address": "lyris://proxy"}]}},
        "invalid bandwidth": server | {"bytes_per_second": -1},
        "multihop missing credentials": server | {"next": {"addr": "127.0.0.1:4443"}},
    }
    negatives = [
        *(("client", label, client | changes) for label, changes in bad_clients.items()),
        *(("server", label, value) for label, value in bad_servers.items()),
    ]
    for expected, cases in ((True, positives), (False, negatives)):
        for role, label, profile in cases:
            check_schema(schemas[role], profile, label, expected)
    for expected, cases in ((True, positives), (False, negatives)):
        for role, label, profile in cases:
            cli(auth, "check", "-", *(["--server"] if role == "server" else []),
                data=json.dumps(profile), ok=expected, case=label)

    # Compare the absent-data fallback with the offline tables in the checkout.
    local = json.dumps(client | {"mode": "mainland"})
    for base, expected in [(root, "proxy"), (ROOT, "direct")]:
        answer = json.loads(cli(base, "route", "-", "www.baidu.com", "443", "tcp", data=local))
        if answer["outbound"] != expected or answer["dns"]["servers"] != ["exit"]:
            raise AssertionError("offline mainland decision or DNS path is incorrect")
    # Android can save exceptions in any mode. Explicit rules precede
    # mainland classification, but both global modes bypass them entirely.
    for mode, port, expected in [
        ("mainland", "853", "block"), ("mainland", "443", "direct"),
        ("rules", "853", "block"), ("rules", "443", "proxy"),
        ("proxy", "853", "proxy"), ("direct", "853", "direct"),
    ]:
        config = client | {"mode": mode, "rules": [{"port": 853, "outbound": "block"}]}
        verdict = json.loads(cli(ROOT, "route", "-", "www.baidu.com", port, "tcp", data=json.dumps(config)))
        if verdict["outbound"] != expected:
            raise AssertionError(f"custom rule precedence changed for {mode} on port {port}")
    print("Route exceptions and fallbacks passed in all four Android modes")
    # Ordering, resource cross-references and file permissions are core checks.
    misplaced = sample | {"rules": list(reversed(sample["rules"]))}
    cli(root, "check", "-", data=json.dumps(misplaced), ok=False)
    cli(root, "check", "-", data=json.dumps({"mode": "direct",
        "upstreams": {"loop": "socks5://127.0.0.1:1080"}}), ok=False)
    path = root / "loopback.json"
    path.write_text(json.dumps(sample), encoding="utf-8")
    path.chmod(0o644)
    cli(root, "check", path.name, ok=False)
    path.chmod(0o600)
    cli(root, "check", path.name)
    for host, port, expected in [
        ("127.0.0.1", "12345", "direct"), ("::1", "12345", "direct"),
        ("127.0.0.1", "18080", "block"), ("192.0.2.3", "443", "block"),
        ("example.org", "443", "block"),
    ]:
        answer = json.loads(cli(root, "route", path.name, host, port, "tcp"))
        if answer["outbound"] != expected:
            raise AssertionError("loopback example routed a target incorrectly")
    print(f"Schema and CLI agree on {len(positives)} valid and "
          f"{len(negatives)} invalid profiles")
    return sample


def exact(sock, length):
    with sock.makefile("rb", buffering=0) as reader:
        result = bytearray()
        while len(result) < length:
            part = reader.read(length - len(result))
            if not part:
                raise EOFError("proxy closed before the SOCKS reply")
            result.extend(part)
        return bytes(result)


@contextmanager
def running_client(root, profile):
    path = root / "ephemeral.json"
    path.write_text(json.dumps(profile), encoding="utf-8")
    path.chmod(0o600)
    sockets = [root / profile["control"]]
    if profile.get("transparent"):
        sockets.append(root / profile["guard"])
    proc = subprocess.Popen([BIN, "client", path.name], cwd=root,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        end = time.monotonic() + 10
        while not all(s.is_socket() for s in sockets):
            if proc.poll() is not None or time.monotonic() >= end:
                raise RuntimeError("local profile failed to start")
            time.sleep(0.025)
        cli(root, "status", profile["control"])
        if any(s.stat().st_mode & 0o077 for s in sockets):
            raise AssertionError("IPC must be private")
        yield path
        cli(root, "stop", profile["control"])
        if proc.wait(timeout=6) != 0 or any(s.exists() for s in sockets):
            raise RuntimeError("client cleanup failed")
    finally:
        if proc.poll() is None:
            proc.terminate()
            proc.wait(timeout=6)


def check_guard_only(root):
    # Keep the local ports occupied. A transparent client must still start
    # without exposing a second data path. No privileged guard is launched.
    with socket.socket() as mixed, socket.socket() as dns:
        for listener in (mixed, dns):
            listener.bind(("127.0.0.1", 0))
            listener.listen(1)
        profile = {"mode": "rule", "transparent": True, "guard": "guard.sock",
                   "listen": f"127.0.0.1:{mixed.getsockname()[1]}",
                   "dns_listen": f"127.0.0.1:{dns.getsockname()[1]}",
                   "control": "control.sock", "rules": [{"outbound": "block"}]}
        with running_client(root, profile) as path:
            for diff in ({"max_connections": 8}, {"transparent": False},
                         {"rules": [{"uid": 10234, "outbound": "direct"}, *profile["rules"]]}):
                path.write_text(json.dumps(profile | diff), encoding="utf-8")
                cli(root, "check", path.name)
                cli(root, "reload", profile["control"], ok=False)
            path.write_text(json.dumps(profile), encoding="utf-8")
            cli(root, "reload", profile["control"])
    print("Transparent listener isolation and protected reload checks passed")


def check_loopback(root, sample):
    # Use ephemeral ports for the live smoke test to coexist with actual users.
    with socket.socket() as reserve, socket.socket() as target:
        reserve.bind(("127.0.0.1", 0))
        proxy = reserve.getsockname()
        target.bind(("127.0.0.1", 0))
        target.listen(1)
        target.settimeout(5)
        port = target.getsockname()[1]
        sample["listen"] = f"127.0.0.1:{proxy[1]}"
        sample["rules"][0]["port"] = proxy[1]
        reserve.close()
        with running_client(root, sample):
            with socket.create_connection(proxy, timeout=5) as stream:
                stream.sendall(bytes.fromhex("050100"))
                if exact(stream, 2) != bytes.fromhex("0500"):
                    raise AssertionError("SOCKS negotiation")
                stream.sendall(bytes.fromhex("050100017f000001") + port.to_bytes(2, "big"))
                if exact(stream, 10)[:2] != bytes.fromhex("0500"):
                    raise AssertionError("loopback connection")
                conn, _ = target.accept()
                with conn:
                    conn.settimeout(5)
                    stream.sendall(b"local")
                    if exact(conn, 5) != b"local":
                        raise AssertionError("forwarded bytes")
                    conn.sendall(b"reply")
                    if exact(stream, 5) != b"reply":
                        raise AssertionError("reply bytes")
            with socket.create_connection(proxy, timeout=5) as stream:
                stream.sendall(bytes.fromhex("050100"))
                exact(stream, 2)
                stream.sendall(bytes.fromhex("050100017f000001") + proxy[1].to_bytes(2, "big"))
                if exact(stream, 10)[:2] != bytes.fromhex("0502"):
                    raise AssertionError("self-target must be blocked")
    print("Loopback forwarding, blocking and cleanup passed")


if __name__ == "__main__":
    os.umask(0o077)
    if not BIN.is_file():
        raise SystemExit("Build lyris first or set LYRIS_BIN")
    with tempfile.TemporaryDirectory(prefix="lyris-schema-") as directory:
        root = Path(directory)
        schemas = validators()
        check_fec_ranges(schemas["client"])
        check_loopback(root, check_profiles(root, schemas))
        check_guard_only(root)
