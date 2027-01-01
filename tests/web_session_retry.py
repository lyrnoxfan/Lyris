"""A stalled HTTPS session handshake must be retried on a fresh connection.

A loopback TCP relay accepts the first connection without forwarding it,
simulating a lost SYN/TLS stall on a long path. The client's 9 s flow budget
must not be consumed by the first attempt: a second fresh connection carries
the session and the flow succeeds.
"""
import json
import os
import socket
import struct
import subprocess
import tempfile
import threading
import time
from contextlib import ExitStack
from pathlib import Path

from e2e import IP, cli, launch, load, port, read, save, stop, wait
from client_chain import bind


class StallRelay:
    def __init__(self, stack, target_port, stall_first):
        self.target = (IP, target_port)
        self.stall_first = stall_first
        self.tcp = socket.socket()
        self.tcp.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.tcp.bind((IP, 0))
        self.tcp.listen(64)
        self.rp = self.tcp.getsockname()[1]
        stack.callback(self.tcp.close)
        self.stop = threading.Event()
        stack.callback(self.stop.set)
        self.tcp_accepts = 0
        self.stalled = []
        threading.Thread(target=self._tcp, daemon=True).start()

    def _tcp(self):
        self.tcp.settimeout(0.1)
        while not self.stop.is_set():
            try:
                client, _ = self.tcp.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            self.tcp_accepts += 1
            if self.tcp_accepts <= self.stall_first:
                # Accept the TCP handshake but never forward a byte. The client
                # must abandon this attempt and open a fresh connection.
                self.stalled.append(client)
                continue
            try:
                upstream = socket.create_connection(self.target, timeout=3)
                upstream.settimeout(None)
            except OSError:
                client.close()
                continue
            for source, dest in ((client, upstream), (upstream, client)):
                threading.Thread(target=self._forward, args=(source, dest), daemon=True).start()

    def _forward(self, source, dest):
        try:
            while data := source.recv(65536):
                dest.sendall(data)
        except OSError:
            pass
        finally:
            try:
                dest.shutdown(socket.SHUT_WR)
            except OSError:
                pass


def run(tmp, stack):
    service = tmp / "site"
    sp = port()
    cli("init", "--dir", str(service), "--listen", f"[::]:{sp}", "--addr",
        f"localhost:{sp}", "--server-name", "localhost", "--allow-private")
    cli("users", "add", "test", "--dir", str(service))
    ca = service / "site.pem"
    subprocess.run([
        "openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt",
        "ec_paramgen_curve:prime256v1", "-nodes", "-keyout", "site.key",
        "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost",
        "-addext", "basicConstraints=critical,CA:FALSE", "-days", "1",
        "-out", str(ca),
    ], cwd=service, check=True, capture_output=True)
    os.chmod(service / "site.key", 0o600)
    (service / "index.html").write_bytes(b"<!doctype html>")
    conf = service / "server.json"
    config = load(conf)
    config["web"] = dict(domain="localhost", chain="site.pem", private_key="site.key", index="index.html")
    save(conf, config)
    server = launch(service, "server", "server.json")
    stack.callback(stop, server)
    wait(server, sp)

    uri = cli("node", str(service / "test.json"), "--link-dir", str(service / "invites")).strip()
    uri = uri.replace("lyris://s/", "lyris://w/")
    os.environ["LYRIS_WEB_CA"] = str(ca)
    base_node = json.loads(cli("enroll", "-", data=uri))
    _, echo_port = bind(stack, socket.SOCK_STREAM)

    def make_client(folder, relay):
        folder.mkdir()
        cp = port()
        save(folder / "client.json", {
            "listen": f"{IP}:{cp}", "mode": "proxy", "preset": "power",
            "nodes": [{**base_node, "transport": "h2", "addr": f"{IP}:{relay.rp}"}],
            "transparent": True, "guard": str(folder / "guard.sock"),
        })
        client = launch(folder, "client", "client.json")
        stack.callback(stop, client)
        guard = folder / "guard.sock"
        deadline = time.monotonic() + 5
        while not guard.is_socket():
            assert client.poll() is None and time.monotonic() < deadline
            time.sleep(0.02)
        return guard

    def root_tcp(guard, payload=b"hello", limit=15):
        with socket.socket(socket.AF_UNIX) as sock:
            sock.settimeout(limit)
            sock.connect(str(guard))
            origin = json.dumps(dict(dest=f"{IP}:{echo_port}", uid=10001, udp=False)).encode()
            sock.sendall(bytes([2]) + struct.pack("!I", len(origin)) + origin)
            sock.sendall(payload)
            try:
                return "ok", read(sock, len(payload))
            except (OSError, EOFError) as exc:
                return type(exc).__name__, None

    def summary(guard):
        with socket.socket(socket.AF_UNIX) as control:
            control.settimeout(3)
            control.connect(str(guard.with_name("control.sock")))
            control.sendall(b"summary\n")
            return json.loads(control.makefile("rb").readline())

    # 1) First handshake stalls; the retry on a fresh connection must succeed
    #    inside the 9 s flow budget.
    relay = StallRelay(stack, sp, stall_first=1)
    guard = make_client(tmp / "retry", relay)
    started = time.monotonic()
    status, data = root_tcp(guard)
    elapsed = time.monotonic() - started
    assert status == "ok" and data == b"hello", (status, data, elapsed)
    assert relay.tcp_accepts >= 2, relay.tcp_accepts
    assert elapsed < 8.5, elapsed
    report = summary(guard)
    assert report["web_session_timeouts"] == 0, report
    print(f"PASS stalled HTTPS handshake retried on a fresh connection ({elapsed:.2f}s)", flush=True)

    # 2) Every attempt stalls: the flow fails inside the budget and is counted
    #    as a local session timeout rather than hanging the caller.
    relay = StallRelay(stack, sp, stall_first=100)
    guard = make_client(tmp / "stall", relay)
    started = time.monotonic()
    status, _ = root_tcp(guard, limit=20)
    elapsed = time.monotonic() - started
    assert status != "ok" and elapsed < 12, (status, elapsed)
    report = summary(guard)
    assert report["web_session_timeouts"] >= 1, report
    assert report["root_tcp_failures"] == 1 and report["root_tcp_local_timeout"] == 1, report
    print(f"PASS all-stalled handshakes fail as a counted local timeout ({elapsed:.2f}s)", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as d, ExitStack() as stack:
        run(Path(d), stack)
