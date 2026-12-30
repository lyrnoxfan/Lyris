"""Verify a live QUIC path change behind a loopback UDP relay with temporary loss."""

import contextlib
import os
from pathlib import Path
import secrets
import select
import socket
import tempfile
import threading
import time

from e2e import (
    IP,
    cli,
    fixture,
    launch,
    load,
    port,
    read,
    save,
    socks,
    stop,
    tcp,
    thread,
    udp,
    udp_fixture,
    wait,
)


class Relay:
    def __init__(self, stack, target):
        self.front = stack.enter_context(
            socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        )
        self.front.bind((IP, 0))
        self.up = []
        for _ in range(2):
            sock = stack.enter_context(socket.socket(socket.AF_INET, socket.SOCK_DGRAM))
            sock.connect((IP, target))
            self.up.append(sock)
        self.client = None
        self.previous = None
        self.loss = threading.Event()
        self.dropped = threading.Event()
        self.rebound = threading.Event()
        self.halt = threading.Event()
        worker = threading.Thread(target=self.run, daemon=True)
        worker.start()
        stack.callback(worker.join, 2)
        stack.callback(self.halt.set)

    def run(self):
        while not self.halt.is_set():
            for sock in select.select([self.front, *self.up], [], [], 0.1)[0]:
                data, peer = sock.recvfrom(65535)
                if self.loss.is_set():
                    self.dropped.set()
                    continue
                if sock is self.front:
                    if peer == self.previous:
                        continue
                    if self.client is not None and self.client != peer:
                        self.previous = self.client
                        self.rebound.set()
                    self.client = peer
                    self.up[int(self.rebound.is_set())].send(data)
                elif self.client and sock is self.up[int(self.rebound.is_set())]:
                    self.front.sendto(data, self.client)


def run(folder, stack):
    echo = stack.enter_context(socket.socket())
    echo.bind((IP, 0))
    echo.listen()
    thread(fixture, echo)
    dest = echo.getsockname()[1]
    dgram = stack.enter_context(socket.socket(socket.AF_INET, socket.SOCK_DGRAM))
    dgram.bind((IP, 0))
    thread(udp_fixture, dgram, [], False)
    server = folder / "server"
    sp, cp = port(), port()
    relay = Relay(stack, sp)
    cli(
        "init",
        "--dir",
        server,
        "--addr",
        f"{IP}:{relay.front.getsockname()[1]}",
        "--listen",
        f"{IP}:{sp}",
        "--server-name",
        "test.local",
        "--allow-private",
    )
    cli("users", "add", "mobile", "--dir", server)
    srv = launch(server, "server", "server.json")
    stack.callback(stop, srv)
    wait(srv, sp)
    cfg = load(server / "mobile.json")
    cfg.update(listen=f"{IP}:{cp}", dns_listen=None)
    save(folder / "client.json", cfg)
    app = launch(folder, "client", "client.json")
    stack.callback(stop, app)
    wait(app, cp)
    with socks(cp, dest)[0] as conn:
        conn.sendall(b"ready")
        assert read(conn, 5) == b"ready"
        # Lose data in both directions, including the first reliable stream bytes.
        relay.loss.set()
        payload = secrets.token_bytes(8192)
        conn.sendall(payload)
        assert relay.dropped.wait(4)
        time.sleep(0.25)
        relay.loss.clear()
        assert read(conn, len(payload)) == payload
        previous = relay.client
        cli("network", "control.sock", cwd=folder)
        assert relay.rebound.wait(6) and relay.client != previous
        # Both UDP ports have changed, and the relay drops late traffic on the old path.
        conn.sendall(b"survived")
        assert read(conn, 8) == b"survived"
        tcp(cp, dest)
        udp(cp, dgram.getsockname()[1])
    print(
        "PASS reliable content after 250 ms loss, two-sided UDP rebinding, existing stream and new TCP/UDP"
    )


if __name__ == "__main__":
    with (
        tempfile.TemporaryDirectory(
            prefix="lyris-switch-", dir=os.getenv("LYRIS_TMP")
        ) as tmp,
        contextlib.ExitStack() as stack,
    ):
        run(Path(tmp), stack)
