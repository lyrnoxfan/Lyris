"""Native QUIC TCP flows fan out across a bounded pool of connections. Loopback only."""
import select
import socket
import struct
import tempfile
import threading
import time
from contextlib import ExitStack
from pathlib import Path

from e2e import IP, cli, launch, load, port, save, socks, stop, wait


class NatForwarder:
    """Loopback UDP NAT mapping each client source port to its own upstream socket."""

    def __init__(self, upstream_port):
        self.in_sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.in_sock.bind((IP, 0))
        self.in_sock.setblocking(False)
        self.upstream = (IP, upstream_port)
        self.by_caddr = {}
        self.by_u = {}
        self.client_ports = set()
        self.lock = threading.Lock()
        self.done = threading.Event()
        self.thread = threading.Thread(target=self.run, daemon=True)
        self.thread.start()

    @property
    def port(self):
        return self.in_sock.getsockname()[1]

    def run(self):
        while not self.done.is_set():
            with self.lock:
                fds = [self.in_sock] + list(self.by_u.keys())
            ready, _, _ = select.select(fds, [], [], 0.05)
            for fd in ready:
                try:
                    data, src = fd.recvfrom(65535)
                except OSError:
                    continue
                if fd is self.in_sock:
                    with self.lock:
                        self.client_ports.add(src[1])
                        u = self.by_caddr.get(src)
                        if u is None:
                            u = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
                            u.setblocking(False)
                            self.by_caddr[src] = u
                            self.by_u[u] = src
                    u.sendto(data, self.upstream)
                else:
                    with self.lock:
                        dst = self.by_u.get(fd)
                    if dst is not None:
                        self.in_sock.sendto(data, dst)

    def close(self):
        self.done.set()
        self.thread.join(timeout=2)
        with self.lock:
            for u in self.by_caddr.values():
                u.close()
        self.in_sock.close()


def run(tmp, stack):
    server = tmp / "server"
    sp, cp = port(), port()
    addr = f"{IP}:{sp}"
    cli("init", "--dir", str(server), "--listen", addr, "--addr", addr,
        "--server-name", "pool.test", "--allow-private")
    cli("users", "add", "bench", "--dir", str(server))
    proc = launch(server, "server", "server.json")
    stack.callback(stop, proc)
    wait(proc, sp)

    nat = NatForwarder(sp)
    stack.callback(nat.close)
    node = load(server / "bench.json")["nodes"][0]
    node.update(transport="quic", addr=f"{IP}:{nat.port}")
    save(tmp / "client.json", {
        "listen": f"{IP}:{cp}", "mode": "proxy", "preset": "performance", "nodes": [node],
    })
    client = launch(tmp, "client", "client.json")
    stack.callback(stop, client)
    wait(client, cp)

    size = 2 * 1024 * 1024
    listener = socket.socket()
    listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    listener.bind((IP, 0))
    listener.listen(64)
    stack.callback(listener.close)
    tport = listener.getsockname()[1]
    block = b"\x7c" * 262144

    lock = threading.Lock()
    arrived = 0
    release_first = threading.Event()
    stop_target = threading.Event()
    stack.callback(stop_target.set)

    def handle(conn):
        nonlocal arrived
        try:
            if conn.recv(1) != b"x":
                return
            with lock:
                arrived += 1
                index = arrived
            if index <= 4:
                release_first.wait(8)
            conn.sendall(block * 8)
        except OSError:
            pass
        finally:
            conn.close()

    def accept_loop():
        listener.settimeout(1.0)
        while not stop_target.is_set():
            try:
                c, _ = listener.accept()
            except socket.timeout:
                continue
            except OSError:
                return
            threading.Thread(target=handle, args=(c,), daemon=True).start()

    threading.Thread(target=accept_loop, daemon=True).start()

    def fetch():
        s, _ = socks(cp, tport)
        with s:
            s.settimeout(12)
            s.sendall(b"x")
            got = 0
            total = 8 * len(block)
            while got < total:
                chunk = s.recv(min(262144, total - got))
                if not chunk:
                    break
                got += len(chunk)
            assert got == total, got

    # 1) Four concurrent flows must use four distinct QUIC connections.
    threads = [threading.Thread(target=fetch) for _ in range(4)]
    for t in threads:
        t.start()
    deadline = time.monotonic() + 8
    while time.monotonic() < deadline:
        with lock:
            ready_n = arrived
        if ready_n >= 4:
            break
        time.sleep(0.02)
    assert ready_n >= 4, f"flows did not reach target ({ready_n})"
    time.sleep(0.15)
    with nat.lock:
        ports_first = set(nat.client_ports)
    release_first.set()
    for t in threads:
        t.join(15)
        assert not t.is_alive()
    assert len(ports_first) == 4, ("expected 4 pooled QUIC sockets", ports_first)

    # 2) Subsequent sequential flows reuse the pool instead of opening new sockets.
    for _ in range(8):
        fetch()
    time.sleep(0.2)
    with nat.lock:
        ports_after = set(nat.client_ports)
    assert ports_after == ports_first, ("pool grew past limit on sequential flows", ports_after, ports_first)
    print(f"PASS native quic TCP pool: 4 concurrent flows over 4 QUIC connections, 8 sequential reused ({len(ports_after)})", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as d, ExitStack() as stack:
        run(Path(d), stack)
