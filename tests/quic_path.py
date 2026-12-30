"""Real mTLS QUIC through a loopback UDP delay/loss relay. No host changes."""
import argparse
import collections
import os
import random
import select
import socket
import tempfile
import threading
import time
from contextlib import ExitStack
from pathlib import Path

from e2e import IP, cli, launch, load, port, save, socks, stop, thread, wait


def relay(sock, target, args, done, count):
    rng = random.Random(481)
    queue = collections.deque()
    client = None
    while not done.is_set():
        now = time.monotonic()
        while queue and queue[0][0] <= now:
            _, payload, dst = queue.popleft()
            sock.sendto(payload, dst)
        wait_for = max(0, queue[0][0] - now) if queue else 0.1
        if not select.select([sock], [], [], wait_for)[0]:
            continue
        data, peer = sock.recvfrom(65535)
        if peer != target:
            if client and client != peer:
                continue
            client = peer
        elif not client:
            continue
        count[0] += 1
        if count[0] > 24 and rng.random() < args.loss / 100:
            count[1] += 1
            continue
        assert len(queue) < 32768
        queue.append((time.monotonic() + args.rtt / 2000, data, client if peer == target else target))


def run(args, tmp, stack):
    server = tmp / "server"
    sp, cp = port(), port()
    addr = f"{IP}:{sp}"
    cli("init", "--dir", server, "--listen", addr, "--addr", addr,
        "--server-name", "bench.test", "--allow-private")
    cli("users", "add", "bench", "--dir", server)
    settings = {"preset": "auto"} if args.cc == "auto" else {
        "preset": "custom", "custom": {"cc": args.cc, "window_mib": 32}}
    conf = server / "server.json"
    save(conf, {**load(conf), **settings})
    service = launch(server, "server", "server.json")
    stack.callback(stop, service)
    wait(service, sp)
    sock = stack.enter_context(socket.socket(socket.AF_INET, socket.SOCK_DGRAM))
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4194304)
    sock.bind((IP, 0))
    done, count = threading.Event(), [0, 0]
    worker = threading.Thread(target=relay, args=(sock, (IP, sp), args, done, count), daemon=True)
    worker.start()
    stack.callback(worker.join, 1)
    stack.callback(done.set)
    node = load(server / "bench.json")["nodes"][0]
    node.update(transport="quic", addr=f"{IP}:{sock.getsockname()[1]}")
    save(tmp / "local.json", {**settings, "nodes": [node], "listen": f"{IP}:{cp}"})
    client = launch(tmp, "client", "local.json")
    stack.callback(stop, client)
    wait(client, cp)
    listener = stack.enter_context(socket.socket())
    listener.bind((IP, 0))
    listener.listen()
    data = os.urandom(args.kib * 1024)

    def send():
        with listener.accept()[0] as conn:
            assert conn.recv(1) == b"x"
            conn.sendall(data)
            conn.shutdown(socket.SHUT_WR)
            conn.recv(1)

    thread(send)
    begin = time.monotonic()
    with socks(cp, listener.getsockname()[1])[0] as proxy:
        connected = time.monotonic()
        proxy.sendall(b"x")
        first = proxy.recv(1)
        start = time.monotonic()
        assert first + proxy.makefile("rb").read(len(data) - 1) == data
        elapsed = time.monotonic() - start
    assert worker.is_alive()
    print(args, "connect_ms", round(1000 * (connected - begin)), "first_ms", round(1000 * (start - begin)),
          "bulk_mbps", round(len(data) * 8 / elapsed / 1e6, 2), "packets/dropped", *count)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--cc", choices=["auto", "cubic", "bbr", "new_reno"], default="auto")
    parser.add_argument("--kib", type=int, default=1024)
    parser.add_argument("--rtt", type=int, default=280)
    parser.add_argument("--loss", type=float, default=1)
    args = parser.parse_args()
    assert 0 <= args.loss <= 10 and 0 <= args.rtt <= 500 and 32 <= args.kib <= 32768
    with tempfile.TemporaryDirectory() as base, ExitStack() as stack:
        run(args, Path(base), stack)
