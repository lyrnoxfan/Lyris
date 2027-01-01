"""Per-flow refusals over HTTPS V2 never break shared sessions or force H3->H2 churn."""
import json
import os
import socket
import subprocess
import struct
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path

from e2e import IP, cli, launch, load, port, read, save, stop, thread, wait
from client_chain import bind


def split_dns(sock):
    # Only the IPv4 loopback address has a listener. Release A well after
    # the resolver's 75 ms grace period, on the original query socket.
    try:
        while True:
            pair = {}
            while len(pair) < 2:
                request, src = sock.recvfrom(4096)
                end = request.index(b"\0", 12) + 5
                kind = request[end-4:end-2]
                pair[kind] = (request[:2] + bytes.fromhex("81800001000100000000")
                              + request[12:end] + b"\xc0\x0c" + kind
                              + bytes.fromhex("00010000001e"), src)
            for kind, ip in ((28, bytes(15) + b"\1"), (1, socket.inet_aton(IP))):
                header, src = pair[struct.pack("!H", kind)]
                if kind == 1:
                    time.sleep(0.2)
                sock.sendto(header + struct.pack("!H", len(ip)) + ip, src)
    except OSError:
        pass


def run(tmp, stack):
    service = tmp / "site"
    sp = port()
    cli("init", "--dir", service, "--listen", f"[::]:{sp}", "--addr",
        f"localhost:{sp}", "--server-name", "localhost", "--allow-private")
    cli("users", "add", "test", "--dir", service)
    ca = service / "site.pem"
    subprocess.run(["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt",
                    "ec_paramgen_curve:prime256v1", "-nodes", "-keyout", "site.key",
                    "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost",
                    "-addext", "basicConstraints=critical,CA:FALSE", "-days", "1",
                    "-out", ca], cwd=service, check=True, capture_output=True)
    os.chmod(service / "site.key", 0o600)
    (service / "index.html").write_bytes(b"<!doctype html><title>Example</title>")
    conf = service / "server.json"
    config = load(conf)
    resolver, rp = bind(stack)
    thread(split_dns, resolver)
    config["dns"] = {"servers": [{"tag": "split", "address": f"udp://{IP}:{rp}"}]}
    config["web"] = dict(domain="localhost", chain="site.pem", private_key="site.key", index="index.html")
    save(conf, config)
    proc = launch(service, "server", "server.json")
    stack.callback(stop, proc)
    wait(proc, sp)

    uri = cli("node", service / "test.json", "--link-dir", service / "invites").strip()
    uri = uri.replace("lyris://s/", "lyris://w/")
    os.environ["LYRIS_WEB_CA"] = str(ca)
    base_node = json.loads(cli("enroll", "-", data=uri))

    # Reserve a closed local TCP port (bound socket held in a separate namespace is
    # not needed: closing the listener leaves the port refusing connections).
    closed = socket.socket()
    closed.bind((IP, 0))
    closed_port = closed.getsockname()[1]
    closed.close()

    _, stream_port = bind(stack, socket.SOCK_STREAM)

    for transport in ("h2", "h3", "https"):
        cp = port()
        folder = tmp / f"c-{transport}"
        folder.mkdir()
        save(folder / "client.json", {
            "listen": f"{IP}:{cp}", "mode": "proxy", "nodes": [{**base_node, "transport": transport}],
            "transparent": True, "guard": str(folder / "guard.sock"),
            "dns": {"strategy": "ipv4_only", "fake_ip": {"ttl": 5}},
        })
        client = launch(folder, "client", "client.json")
        stack.callback(stop, client)
        guard = folder / "guard.sock"
        deadline = time.monotonic() + 5
        while not guard.is_socket():
            assert client.poll() is None and time.monotonic() < deadline
            time.sleep(0.02)

        def control(cmd="summary"):
            with socket.socket(socket.AF_UNIX) as s:
                s.settimeout(3)
                s.connect(str(folder / "control.sock"))
                s.sendall((cmd + "\n").encode())
                return json.loads(s.makefile("rb").readline())

        def root_tcp(port_target, payload=b"x", ip=IP):
            with socket.socket(socket.AF_UNIX) as s:
                s.settimeout(6)
                s.connect(str(guard))
                origin = json.dumps(dict(dest=f"{ip}:{port_target}", uid=10001, udp=False)).encode()
                # A fast refusal can close the bridge between two writes.
                s.sendall(bytes([2]) + struct.pack("!I", len(origin)) + origin + payload)
                if port_target == closed_port:
                    try:
                        assert s.recv(64) == b"", "closed target must not return payload"
                    except ConnectionResetError:
                        pass
                    return None
                return read(s, len(payload))

        # Warm a session with a healthy flow, then close it so it returns to the pool.
        assert root_tcp(stream_port, b"warmup") == b"warmup"
        if transport == "h2":
            with socket.socket(socket.AF_UNIX) as s:
                s.settimeout(3)
                s.connect(str(guard))
                origin = json.dumps(dict(dest=f"{IP}:53", uid=10001, udp=True)).encode()
                q = bytes.fromhex("010201000001000000000000") + b"\4echo\4test\0\0\1\0\1"
                s.sendall(b"\2" + struct.pack("!I", len(origin)) + origin + struct.pack("!I", len(q)) + q)
                answer = read(s, int.from_bytes(read(s, 4), "big"))
                assert answer[:2] == q[:2] and answer[7] == 1
                fake = socket.inet_ntoa(answer[-4:])
            assert fake.startswith("198.18.") or fake.startswith("198.19.")
            assert root_tcp(stream_port, b"late-a", fake) == b"late-a"
            print("PASS H2 Root FakeIP with IPv6 refused and A delayed 200 ms", flush=True)
        before = control()
        for _ in range(12):
            started = time.monotonic()
            root_tcp(closed_port)
            assert time.monotonic() - started < 3, "refusal must not wait for a setup timeout"
        after = control()
        refused = after["root_tcp_refused"] - before["root_tcp_refused"]
        timed_out = after["root_tcp_timeout"] - before["root_tcp_timeout"]
        assert after.get("root_tcp_dns", 0) == before.get("root_tcp_dns", 0), (transport, after, before)
        assert after.get("root_tcp_blocked", 0) == before.get("root_tcp_blocked", 0)
        h3_fell_back = after.get("h3_fallbacks", 0) - before.get("h3_fallbacks", 0)
        assert refused == 12 and timed_out == 0, (transport, refused, timed_out)
        assert h3_fell_back == 0, (transport, "refusals triggered H3->H2 fallback", h3_fell_back)
        assert root_tcp(stream_port, b"still-alive") == b"still-alive"
        stop(client)
        print(f"PASS {transport}: 12 refused targets stay per-flow (Refused), session reused and h3 stays h3", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as d, ExitStack() as stack:
        run(Path(d), stack)
