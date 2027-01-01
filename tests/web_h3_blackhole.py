"""HTTP/3 session/flow black holes must fall back to HTTP/2 instead of hanging.

A loopback UDP relay passes QUIC packets up to a limit while TCP forwards
normally to the same server port. Five cases are covered:
  * cold H3 session stalls after the QUIC handshake -> H2 serves the first flow
  * an established H3 session loses app packets -> the same flow recovers via H2
  * short stalls must not cause connection churn or duplicate opens
  * a concurrent H2 burst survives the same pause in performance mode
  * silent TCP sessions are replaced on demand before the open deadline
"""
import json
import os
import select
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


class Relay:
    def __init__(self, stack, target_port, allow_c2s=10**9, allow_s2c=10**9):
        self.target = (IP, target_port)
        self.allow_c2s = allow_c2s
        self.allow_s2c = allow_s2c
        self.drop_udp = False
        self.udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.udp.bind((IP, 0))
        self.rp = self.udp.getsockname()[1]
        self.tcp = socket.socket()
        self.tcp.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.tcp.bind((IP, self.rp))
        self.tcp.listen(64)
        stack.callback(self.udp.close)
        stack.callback(self.tcp.close)
        self.stop = threading.Event()
        stack.callback(self.stop.set)
        self.c2s = 0
        self.s2c = 0
        self.tcp_accepts = 0
        self.drop_through = 0
        self.pause_until = 0
        threading.Thread(target=self._udp, daemon=True).start()
        threading.Thread(target=self._tcp, daemon=True).start()

    def _udp(self):
        # A pre-warmed QUIC connection can send while the first flow is
        # waiting for its echo. Preserve each client's return path.
        routes = {}
        clients = {}
        with ExitStack() as stack:
            while not self.stop.is_set():
                try:
                    ready, _, _ = select.select([self.udp, *clients], [], [], 0.1)
                    for src in ready:
                        data, peer = src.recvfrom(65535)
                        if self.drop_udp:
                            continue
                        if src is self.udp and self.c2s < self.allow_c2s:
                            if peer not in routes:
                                upstream = stack.enter_context(socket.socket(socket.AF_INET, socket.SOCK_DGRAM))
                                upstream.connect(self.target)
                                routes[peer] = upstream
                                clients[upstream] = peer
                            self.c2s += 1
                            routes[peer].send(data)
                        elif src is not self.udp and self.s2c < self.allow_s2c:
                            self.s2c += 1
                            self.udp.sendto(data, clients[src])
                except (OSError, ValueError):
                    if not self.stop.is_set():
                        raise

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
            try:
                upstream = socket.create_connection(self.target, timeout=3)
                upstream.settimeout(None)  # connect timeout must not terminate an idle relay
            except OSError:
                client.close()
                continue
            for source, dest in ((client, upstream), (upstream, client)):
                threading.Thread(target=self._forward, args=(source, dest, self.tcp_accepts), daemon=True).start()

    def _forward(self, source, dest, number):
        try:
            while data := source.recv(65536):
                delay = self.pause_until - time.monotonic()
                if delay > 0:
                    time.sleep(delay)
                if number > self.drop_through:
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

    def make_client(folder, relay, transport="https", preset="auto"):
        folder.mkdir()
        cp = port()
        save(folder / "client.json", {
            "listen": f"{IP}:{cp}", "mode": "proxy", "preset": preset,
            "nodes": [{**base_node, "transport": transport, "addr": f"{IP}:{relay.rp}"}],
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

    def root_tcp(guard, payload=b"hello", limit=12):
        with socket.socket(socket.AF_UNIX) as sock:
            sock.settimeout(limit)
            sock.connect(str(guard))
            origin = json.dumps(dict(dest=f"{IP}:{echo_port}", uid=10001, udp=False)).encode()
            sock.sendall(bytes([2]) + struct.pack("!I", len(origin)) + origin)
            sock.sendall(payload)
            try:
                return "ok", read(sock, len(payload)), None
            except (OSError, EOFError) as exc:
                return type(exc).__name__, None, exc

    def summary(guard):
        with socket.socket(socket.AF_UNIX) as control:
            control.settimeout(3)
            control.connect(str(guard.with_name("control.sock")))
            control.sendall(b"summary\n")
            return json.loads(control.makefile("rb").readline())

    # 1) QUIC handshake completes, but the H3 control/auth packets are cut off.
    #    The cold pool must retire H3 and complete this flow over H2.
    relay = Relay(stack, sp, allow_c2s=8, allow_s2c=16)
    guard = make_client(tmp / "cold", relay)
    started = time.monotonic()
    status, data, _ = root_tcp(guard)
    elapsed = time.monotonic() - started
    assert status == "ok" and data == b"hello", (status, data)
    assert relay.tcp_accepts > 0, "H3 session failure did not fall back to H2"
    cold = summary(guard)["h3_fallbacks"]
    assert cold == 1, ("cold fallback count", cold)
    assert elapsed < 7, f"cold H3 fallback took {elapsed:.2f}s"
    print(f"PASS H3 session blackhole falls back to stream over H2 ({elapsed:.2f}s)", flush=True)

    # 2) A healthy H3 session is warmed up, then all UDP packets are dropped.
    #    Both the interrupted open and subsequent opens must succeed.
    relay = Relay(stack, sp)
    guard = make_client(tmp / "stream", relay)
    status, data, _ = root_tcp(guard)
    assert status == "ok" and data == b"hello" and relay.tcp_accepts == 0, (status, data, relay.tcp_accepts)
    relay.drop_udp = True
    started = time.monotonic()
    status, data, _ = root_tcp(guard)
    elapsed = time.monotonic() - started
    assert status == "ok" and data == b"hello", (status, data, elapsed)
    assert elapsed < 5, elapsed
    hot = summary(guard)
    assert hot["root_tcp_timeout"] == 0 and hot["root_tcp_refused"] == 0
    assert hot["h3_fallbacks"] == 1, ("stream fallback count", hot["h3_fallbacks"])
    started = time.monotonic()
    status, data, _ = root_tcp(guard)
    elapsed2 = time.monotonic() - started
    assert status == "ok" and data == b"hello", (status, data)
    assert relay.tcp_accepts > 0, "H3 stream timeout did not switch the pool to H2"
    assert elapsed2 < 2, f"H2 fallback flow took {elapsed2:.2f}s"
    assert summary(guard)["h3_fallbacks"] == 1
    print(f"PASS H3 stream blackhole retires H3 in {elapsed:.2f}s and switches to H2 ({elapsed2:.2f}s)", flush=True)

    # Use a one-session preset to distinguish retries from prewarming.
    relay = Relay(stack, sp)
    guard = make_client(tmp / "slow", relay, "h2", "power")
    assert root_tcp(guard)[:2] == ("ok", b"hello")
    relay.pause_until = time.monotonic() + 2.7
    assert root_tcp(guard, b"slow")[:2] == ("ok", b"slow")
    assert relay.tcp_accepts == 1, ("healthy H2 connection discarded", relay.tcp_accepts)
    assert summary(guard)["web_header_timeouts"] == 0
    print("PASS HTTP/2 survives 2.7s pause without reconnect", flush=True)

    # The performance pool warms eight connections and grows under burst up to 64.
    from concurrent.futures import ThreadPoolExecutor

    relay = Relay(stack, sp)
    guard = make_client(tmp / "burst", relay, "h2", "performance")
    assert root_tcp(guard)[:2] == ("ok", b"hello")
    time.sleep(0.5)
    relay.pause_until = time.monotonic() + 2.7
    with ThreadPoolExecutor(34) as pool:
        payloads = [f"flow-{i}".encode() for i in range(34)]
        jobs = [pool.submit(root_tcp, guard, payload) for payload in payloads]
        for job, payload in zip(jobs, payloads):
            assert job.result()[:2] == ("ok", payload), (job.result()[0], payload)
    report = summary(guard)
    assert report["root_tcp_opened"] == 35 and report["root_tcp_failures"] == 0
    assert relay.tcp_accepts <= 64 and report["web_header_timeouts"] == 0
    print("PASS 34 concurrent Root H2 opens after a 2.7s pause", flush=True)

    # 5) Freeze all existing TCP connections without a FIN or RST.
    relay = Relay(stack, sp)
    guard = make_client(tmp / "tcp", relay, "h2")
    assert root_tcp(guard)[:2] == ("ok", b"hello")
    time.sleep(0.5)
    relay.drop_through = relay.tcp_accepts
    started = time.monotonic()
    assert root_tcp(guard, b"recover")[:2] == ("ok", b"recover")
    elapsed = time.monotonic() - started
    assert elapsed < 8 and relay.tcp_accepts > relay.drop_through, elapsed
    assert summary(guard)["web_header_timeouts"] == 1
    assert summary(guard)["root_tcp_timeout"] == 0
    assert root_tcp(guard, b"next", 2)[:2] == ("ok", b"next")
    print(f"PASS silent HTTP/2 pool replaced in {elapsed:.2f}s", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as d, ExitStack() as stack:
        run(Path(d), stack)
