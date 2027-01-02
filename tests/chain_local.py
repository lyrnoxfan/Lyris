"""Run after cargo build. Only loopback listeners and disposable test identities."""
import json
import os
from pathlib import Path
import socket
import struct
import subprocess as sp
import tempfile
import time
from contextlib import ExitStack
from concurrent.futures import ThreadPoolExecutor

BIN = Path(__file__).resolve().parents[1] / "target/debug/lyris"
HOST = "127.0.0.1"


def port():
    with socket.socket() as s:
        s.bind((HOST, 0))
        return s.getsockname()[1]


def stop(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=2)
        except sp.TimeoutExpired:
            process.kill()
            process.wait()


def start(stack, folder, action, number):
    proc = sp.Popen([BIN, action, action + ".json"], cwd=folder,
                    env=dict(os.environ, LYRIS_WEB_CA=str(folder.parent / "site.pem")))
    stack.callback(stop, proc)
    for _ in range(150):
        if proc.poll() is not None:
            raise RuntimeError(f"{action} stopped during startup")
        try:
            socket.create_connection((HOST, number), timeout=0.1).close()
            return proc
        except OSError:
            time.sleep(0.02)
    raise TimeoutError(action)


def read(s, n):
    data = bytearray()
    while len(data) < n:
        chunk = s.recv(n - len(data))
        assert chunk, "unexpected EOF"
        data.extend(chunk)
    return bytes(data)


def socks(proxy, cmd, target):
    s = socket.create_connection((HOST, proxy), timeout=15)
    s.sendall(bytes([5, 1, 0]))
    assert read(s, 2) == bytes([5, 0])
    s.sendall(bytes([5, cmd, 0, 1]) + socket.inet_aton(HOST) + struct.pack("!H", target))
    return s, read(s, 10)


def check(proxy, dns, last, sample=0):
    with socket.socket() as echo:
        echo.bind((HOST, 0))
        echo.listen()
        echo.settimeout(10)
        s, reply = socks(proxy, 1, echo.getsockname()[1])
        with s:
            assert reply[1] == 0, reply
            with echo.accept()[0] as remote:
                remote.settimeout(10)
                body = os.urandom(65536)
                s.sendall(body)
                assert read(remote, len(body)) == body
                remote.sendall(body)
                assert read(s, len(body)) == body
    ctrl, reply = socks(proxy, 3, 0)
    with ctrl, socket.socket(type=socket.SOCK_DGRAM) as udp, socket.socket(type=socket.SOCK_DGRAM) as echo:
        assert reply[1] == 0
        udp.settimeout(12)
        echo.settimeout(12)
        echo.bind((HOST, 0))
        frame = bytes([0, 0, 0, 1]) + socket.inet_aton(HOST) + struct.pack("!H", echo.getsockname()[1])
        udp.sendto(frame + b"test", (HOST, int.from_bytes(reply[-2:], "big")))
        data, source = echo.recvfrom(128)
        assert data == b"test"
        echo.sendto(b"ok", source)
        assert udp.recv(128) == frame + b"ok"
        # Unique names ensure concurrent checks cannot pass from an earlier cached answer.
        label = f"test{sample}".encode()
        query = struct.pack("!6HB", 42, 256, 1, 0, 0, 0, len(label)) + label + b"\x07invalid\x00\x00\x01\x00\x01"
        udp.sendto(query, (HOST, dns))
        assert udp.recv(512).endswith(bytes([192, 0, 2, last])), "wrong DNS exit"


def expect_refusal(proxy):
    with socket.socket() as target:
        target.bind((HOST, 0))
        target.listen()
        s, reply = socks(proxy, 1, target.getsockname()[1])
        s.close()
        assert reply[1] != 0, "bypassed missing or unauthenticated hop"


def probe(root, cfg, failed_stage=None):
    # Android sends only the ordered chain identities and transport settings.
    selected = {n["name"]: n for n in cfg["nodes"]}
    payload = dict(chain=cfg["chain"], nodes=[selected[n] for n in cfg["chain"]],
                   preset="auto", listen=cfg["listen"])
    result = sp.run([BIN, "probe-chain", "-"], input=json.dumps(payload), text=True,
                    env=dict(os.environ, LYRIS_WEB_CA=str(root / "site.pem")),
                    capture_output=True, check=True, timeout=25)
    data = json.loads(result.stdout)
    assert set(data) == {"status", "stage", "setup_ms"}, data
    assert data["stage"] == (failed_stage or len(cfg["chain"])), data
    assert (data["status"] == "ok") == (failed_stage is None), data
    print("probe", data, flush=True)


def main(root, stack):
    sp.run(["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
            "-nodes", "-days", "1", "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost",
            "-addext", "basicConstraints=critical,CA:FALSE", "-keyout", "key.pem", "-out", "site.pem"],
           cwd=root, check=True)
    (root / "index.html").write_text("<html>test</html>")
    servers, nodes = [], []
    for i in range(1, 6):
        name = f"node{i}"
        folder = root / name
        number = port()
        addr = f"{HOST}:{number}"
        sp.run([BIN, "init", "--dir", folder, "--addr", addr, "--listen", addr,
                "--server-name", "localhost", "--allow-private"], check=True)
        sp.run([BIN, "users", "add", name, "--dir", folder], check=True)
        node = json.loads((folder / f"{name}.json").read_text())["nodes"][0]
        node.update(name=name, transport="https" if i < 5 else "tcp")
        nodes.append(node)
        path = folder / "server.json"
        cfg = json.loads(path.read_text())
        cfg["dns"]["hosts"] = {f"test{j}.invalid": [f"192.0.2.{i}"] for j in range(9)}
        if i < 5:
            cfg["web"] = dict(domain="localhost", chain="../site.pem", private_key="../key.pem", index="../index.html")
        path.write_text(json.dumps(cfg))
        servers.append(start(stack, folder, "server", number))
    for order in ([1, 2], [2, 1], [5, 1, 2], [1, 5], [1, 2, 3, 4]):
        nodes[1]["transport"] = "h2" if order[0] == 2 else "h3"
        folder = root / "client"
        folder.mkdir(exist_ok=True)
        proxy, dns = port(), port()
        cfg = dict(nodes=nodes, chain=[f"node{i}" for i in order],
                   listen=f"{HOST}:{proxy}", dns_listen=f"{HOST}:{dns}")
        if order == [1, 2]:
            # A valid device from another authority cannot open exit streams.
            wrong = dict(nodes[1], cert=nodes[2]["cert"], key=nodes[2]["key"])
            bad = dict(cfg, nodes=[nodes[0], wrong])
            probe(root, bad, failed_stage=2)
            (folder / "client.json").write_text(json.dumps(bad))
            with ExitStack() as client:
                start(client, folder, "client", proxy)
                expect_refusal(proxy)
                print("invalid exit credentials rejected")
        probe(root, cfg)
        (folder / "client.json").write_text(json.dumps(cfg))
        with ExitStack() as client:
            start(client, folder, "client", proxy)
            check(proxy, dns, order[-1])
            print(order, "TCP UDP DNS passed", flush=True)
            if len(order) == 4:
                with ThreadPoolExecutor(max_workers=6) as workers:
                    batch = [workers.submit(check, proxy, dns, order[-1], j) for j in range(1, 7)]
                    for job in batch:
                        job.result()
                print("parallel flows passed", flush=True)
                sp.run([BIN, "network", "control.sock"], cwd=folder, check=True, timeout=5)
                check(proxy, dns, order[-1], 7)
                print("network reset passed", flush=True)
                stop(servers[1])
                probe(root, cfg, failed_stage=1)
                expect_refusal(proxy)
                print("offline relay rejected")
                relay_port = int(nodes[1]["addr"].split(":")[-1])
                start(stack, root / "node2", "server", relay_port)
                check(proxy, dns, order[-1], 8)
                print("relay restart passed")


if __name__ == "__main__":
    os.umask(0o077)
    with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
        main(Path(tmp), stack)
