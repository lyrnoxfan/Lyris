"""A QUIC handshake that completes but never answers HELLO must fall back to TCP.

A loopback relay on one port forwards TCP normally and drops UDP datagrams
after the first few packets. In auto mode the QUIC handshake still completes,
then the HELLO stream stalls. The client must time out HELLO, remember the
QUIC path failure and complete the probe over TCP instead of hanging for the
full outer setup timeout and retrying the broken QUIC path forever.
"""
import json
import socket
import tempfile
import threading
import time
from contextlib import ExitStack
from pathlib import Path

from e2e import IP, cli, launch, load, port, save, stop, wait


def run(tmp, stack, allow_c2s=4, allow_s2c=8):
    server = tmp / "server"
    sp = port()
    addr = f"{IP}:{sp}"
    cli("init", "--dir", str(server), "--listen", addr, "--addr", addr,
        "--server-name", "bench.test", "--allow-private")
    cli("users", "add", "bench", "--dir", str(server))
    proc = launch(server, "server", "server.json")
    stack.callback(stop, proc)
    wait(proc, sp)
    node = load(server / "bench.json")["nodes"][0]

    udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    udp.bind((IP, 0))
    relay_port = udp.getsockname()[1]
    tcp = socket.socket()
    tcp.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    tcp.bind((IP, relay_port))
    tcp.listen(16)
    stack.callback(udp.close)
    stack.callback(tcp.close)
    done = threading.Event()
    stack.callback(done.set)
    counts = {"c2s": 0, "s2c": 0, "tcp": 0}
    client_peer = [None]

    def udp_relay():
        udp.settimeout(0.2)
        while not done.is_set():
            try:
                data, peer = udp.recvfrom(65535)
            except socket.timeout:
                continue
            except OSError:
                break
            if peer == (IP, sp):
                if client_peer[0] is not None and counts["s2c"] < allow_s2c:
                    counts["s2c"] += 1
                    udp.sendto(data, client_peer[0])
            else:
                client_peer[0] = peer
                if counts["c2s"] < allow_c2s:
                    counts["c2s"] += 1
                    udp.sendto(data, (IP, sp))

    def tcp_relay():
        tcp.settimeout(0.2)
        while not done.is_set():
            try:
                client, _ = tcp.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            counts["tcp"] += 1
            try:
                upstream = socket.create_connection((IP, sp), timeout=3)
            except OSError:
                client.close()
                continue
            for source, dest in ((client, upstream), (upstream, client)):
                threading.Thread(target=forward, args=(source, dest), daemon=True).start()

    def forward(source, dest):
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

    threading.Thread(target=udp_relay, daemon=True).start()
    threading.Thread(target=tcp_relay, daemon=True).start()
    node.update(transport="auto", addr=f"{IP}:{relay_port}")
    started = time.monotonic()
    result = json.loads(cli("probe", "-", data=json.dumps(node)))
    elapsed = time.monotonic() - started
    assert counts["tcp"] > 0, "auto mode never tried TCP after the QUIC HELLO stall"
    assert elapsed < 8, f"auto TCP fallback took {elapsed:.2f}s"
    assert result["rtt_ms"] >= 0
    print(f"PASS QUIC HELLO stall fell back to TCP in {elapsed:.2f}s ({counts})", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as d, ExitStack() as stack:
        run(Path(d), stack)
