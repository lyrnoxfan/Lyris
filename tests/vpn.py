"""Real TUN + SCM_RIGHTS in a private network namespace. No host route changes."""

import array
import fcntl
import json
import os
import secrets
import socket
import struct
import subprocess
import sys
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path

from client_chain import bind, node_fixture
from dns_pipeline import check_pipeline
from e2e import (
    IP,
    fixture,
    local_tls_contexts,
    cli,
    launch,
    load,
    wait,
    port,
    read,
    save,
    stop,
    thread,
    udp_fixture,
)


def ip(*args):
    subprocess.run(["ip", *args], check=True)


def delayed_link(stack, server_port, rtt_ms):
    """Delay TCP payloads in each direction. SYN and congestion control stay local."""
    import queue

    delay = rtt_ms / 2000
    assert 0 < delay <= 0.25
    listener = stack.enter_context(socket.socket())
    listener.bind((IP, 0))
    listener.listen()

    def forward(src, dst):
        pending = queue.Queue(64)

        def consume():
            while True:
                deadline, data = pending.get()
                time.sleep(max(0, deadline - time.monotonic()))
                try:
                    if not data:
                        dst.shutdown(socket.SHUT_WR)
                    else:
                        dst.sendall(data)
                except OSError:
                    pass
                if not data:
                    return

        thread(consume)
        try:
            while data := src.recv(65536):
                pending.put((time.monotonic() + delay, data))
        except OSError:
            pass
        finally:
            pending.put((time.monotonic() + delay, b""))

    def serve():
        while True:
            try:
                client, _ = listener.accept()
                upstream = socket.create_connection((IP, server_port))
            except OSError:
                return
            for source, dest in ((client, upstream), (upstream, client)):
                dest.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                thread(forward, source, dest)

    thread(serve)
    return listener.getsockname()[1]


def attach(tmp, proc, fd):
    path = tmp / "tun.sock"
    deadline = time.monotonic() + 10
    while not path.exists():
        assert proc.poll() is None and time.monotonic() < deadline
        time.sleep(0.02)
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(5)
        sock.connect(str(path))
        if fd is None:
            sock.sendall(b"\x01")
            assert sock.recv(1) == b""
        else:
            sock.sendmsg(
                [b"\x01"],
                [(socket.SOL_SOCKET, socket.SCM_RIGHTS, array.array("i", [fd]))],
            )
            assert sock.recv(1) == b"\x01"


def resolve(host, tcp, mark=None):
    query = (
        secrets.token_bytes(2)
        + bytes.fromhex("01000001000000000000")
        + b"\4echo\4test\0"
        + struct.pack("!HH", 28 if ":" in host else 1, 1)
    )
    if tcp:
        with socket.create_connection((host, 53), timeout=10) as s:
            s.sendall(struct.pack("!H", len(query)) + query)
            answer = read(s, int.from_bytes(read(s, 2), "big"))
    else:
        with socket.socket(
            socket.AF_INET6 if ":" in host else socket.AF_INET, socket.SOCK_DGRAM
        ) as s:
            s.settimeout(8)
            if mark is not None:
                s.setsockopt(socket.SOL_SOCKET, socket.SO_MARK, mark)
            s.sendto(query, (host, 53))
            answer, source = s.recvfrom(4096)
            assert source[:2] == (host, 53)
    assert answer[:2] == query[:2] and answer[7] == 1
    if ":" in host:
        return socket.inet_ntop(socket.AF_INET6, answer[-16:])
    return socket.inet_ntoa(answer[-4:])


def root_web(tmp, stack, node, stream, packet, logs):
    """Feed the Root Unix bridge from UID 0 inside the isolated namespace."""
    save(tmp / "root.json", dict(mode="proxy", nodes=[node], transparent=True,
         guard="guard.sock", preset=os.getenv("LYRIS_VPN_PRESET", "auto"), dns={"fake_ip": {"ttl": 5}}))
    proc = launch(tmp, "client", "root.json")
    stack.callback(stop, proc)
    guard = tmp / "guard.sock"
    deadline = time.monotonic() + 5
    while not guard.is_socket():
        assert proc.poll() is None and time.monotonic() < deadline
        time.sleep(0.02)

    def frame(data):
        return struct.pack("!I", len(data)) + data

    def receive(sock):
        return read(sock, int.from_bytes(read(sock, 4), "big"))

    def channel(addr, udp):
        sock = stack.enter_context(socket.socket(socket.AF_UNIX))
        sock.settimeout(8)
        sock.connect(str(guard))
        origin = json.dumps(dict(dest=addr, uid=10001, udp=udp)).encode()
        sock.sendall(bytes([2]) + frame(origin))
        return sock

    dns = channel("192.0.2.53:53", True)
    question = bytes.fromhex("123401000001000000000000046563686f04746573740000010001")
    dns.sendall(frame(question))
    answer = receive(dns)
    assert answer[:2] == question[:2] and answer[7] == 1 and not logs
    fake = socket.inet_ntoa(answer[-4:])
    assert fake.startswith(("198.18.", "198.19."))
    tcp = channel(f"{fake}:{stream}", False)
    tcp.sendall(b"hello")
    assert read(tcp, 5) == b"hello" and logs
    udp = channel(f"{fake}:{packet}", True)
    udp.sendall(frame(b"world"))
    assert receive(udp) == b"world"
    print("PASS Root bridge, local FakeIP, exit DNS, TCP and UDP", node["transport"])


def benchmark(label, fake, stream, node, delay):
    # Each sample uses the real TUN and an authenticated tunnel. Exclude
    # DNS and connection setup from bulk throughput. Never touch host links.
    import statistics

    if os.getenv("LYRIS_VPN_OVERLAP") == "1":
        # Time a second flow with the first flow still in use.
        with socket.create_connection((fake, stream), timeout=15) as busy:
            busy.sendall(b"a")
            assert busy.recv(1) == b"a"
            started = time.perf_counter()
            with socket.create_connection((fake, stream), timeout=15) as second:
                second.sendall(b"b")
                assert second.recv(1) == b"b"
                print("Overlap ms", round((time.perf_counter() - started) * 1000, 2), flush=True)
            busy.sendall(b"c")
            assert busy.recv(1) == b"c"
    first, rates, segments = [], [], []
    mib = int(os.getenv("LYRIS_VPN_BENCH_MIB", "2"))
    assert 1 <= mib <= 64
    body = secrets.token_bytes(mib * 1024 * 1024)
    for _ in range(5):
        started = time.perf_counter()
        with socket.create_connection((fake, stream), timeout=15) as s:
            s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            s.sendall(b"x")
            assert s.recv(1) == b"x"
            first.append((time.perf_counter() - started) * 1000)
            started = time.perf_counter()
            if mib > 2:
                # Drain replies concurrently to avoid filling both windows.
                import concurrent.futures

                with concurrent.futures.ThreadPoolExecutor(1) as sender:
                    sent = sender.submit(s.sendall, body)
                    with s.makefile("rb") as reader:
                        assert reader.read(len(body)) == body
                    sent.result()
            else:
                s.sendall(body)
                with s.makefile("rb") as reader:
                    assert reader.read(len(body)) == body
            rates.append(len(body) * 8 / (time.perf_counter() - started) / 1e6)
            info = s.getsockopt(socket.IPPROTO_TCP, socket.TCP_INFO, 24)
            segments.append(struct.unpack_from("=I", info, 20)[0])  # tcpi_rcv_mss
    print(label, node["transport"], "added payload RTT ms", delay, "first byte ms", round(statistics.median(first), 2),
          "echo Mbit/s", round(statistics.median(rates), 2), "receive MSS", statistics.median(segments), flush=True)
    if os.getenv("LYRIS_TEST_DOWNLOAD") == "1":
        import concurrent.futures

        def download(listener):
            with listener.accept()[0] as peer:
                assert peer.recv(1) == b"d"
                peer.sendall(body)

        rates = []
        with socket.socket() as listener, concurrent.futures.ThreadPoolExecutor(1) as sender:
            listener.bind((IP, 0))
            listener.listen()
            listener.settimeout(15)
            for _ in range(5):
                sent = sender.submit(download, listener)
                with socket.create_connection((fake, listener.getsockname()[1]), timeout=15) as s:
                    s.sendall(b"d")
                    with s.makefile("rb") as reader:
                        assert reader.read(1) == body[:1]
                        started = time.perf_counter()
                        rest = reader.read(len(body) - 1)
                        elapsed = time.perf_counter() - started
                        assert rest == body[1:]
                    sent.result()
                    rates.append(len(rest) * 8 / elapsed / 1e6)
        print(label, node["transport"], "download Mbit/s", round(statistics.median(rates), 2), flush=True)


def root_tun(tmp, stack, node, stream, packet, logs, delay):
    # An isolated veth provides a real initial egress route. Neither end
    # connects to a network. IPv4 exercises the full OUTPUT path without SO_MARK.
    ip("link", "add", "up0", "type", "veth", "peer", "name", "up1")
    ip("addr", "add", "192.0.2.10/24", "dev", "up0")
    for dev in ("up0", "up1"):
        ip("link", "set", dev, "up")
    ip("route", "add", "default", "dev", "up0")
    ip("-6", "addr", "add", "2001:db8::10/64", "dev", "up0", "nodad")
    ip("-6", "route", "add", "default", "dev", "up0")
    save(tmp / "root.json", dict(mode="proxy", nodes=[node], transparent=True,
         guard="guard.sock", preset=os.getenv("LYRIS_VPN_PRESET", "auto"), dns={"fake_ip": {"ttl": 5}}))
    client = launch(tmp, "client", "root.json")
    stack.callback(stop, client)

    def await_file(name, proc):
        until = time.monotonic() + 12
        while not (tmp / name).exists():
            assert proc.poll() is None and time.monotonic() < until, name
            time.sleep(0.02)

    await_file("guard.sock", client)
    guard = subprocess.Popen([os.environ["LYRIS_TEST_PEER"], "--ignored", "--exact",
        "guard::rules::tests::root_tun_peer", "--nocapture"], cwd=tmp,
        env={**os.environ, "LYRIS_TEST_STATE": str(tmp / "supervisor"),
             "XTABLES_LOCKFILE": str(tmp / "xtables.lock")})
    stack.callback(stop, guard)
    await_file("attached", guard)
    fake = resolve("192.0.2.53", False)
    assert fake.startswith(("198.18.", "198.19.")) and not logs
    assert resolve("192.0.2.53", True) == fake
    with socket.create_connection((fake, stream), timeout=8) as sock:
        sock.sendall(b"hello")
        assert read(sock, 5) == b"hello" and logs
        # A short-lived status command exiting must not stop forwarding.
        cli("status", "control.sock", cwd=tmp)
        sock.sendall(b"again")
        assert read(sock, 5) == b"again"
    with socket.socket(type=socket.SOCK_DGRAM) as udp:
        udp.settimeout(8)
        udp.sendto(b"world", (fake, packet))
        assert udp.recvfrom(64) == (b"world", (fake, packet))
    if os.getenv("LYRIS_VPN_BENCH") == "1":
        benchmark("Root TUN", fake, stream, node, delay)
    mark = int((tmp / "attached").read_text())
    fake6 = resolve("2001:db8::53", False, mark)
    assert fake6.startswith("2001:2:")
    with socket.socket(socket.AF_INET6) as tcp6:
        tcp6.settimeout(8)
        tcp6.setsockopt(socket.SOL_SOCKET, socket.SO_MARK, mark)
        tcp6.connect((fake6, stream))
        tcp6.sendall(b"hello")
        assert read(tcp6, 5) == b"hello"
    with socket.socket(socket.AF_INET6, socket.SOCK_DGRAM) as udp6:
        udp6.settimeout(8)
        udp6.setsockopt(socket.SOL_SOCKET, socket.SO_MARK, mark)
        udp6.sendto(b"world", (fake6, packet))
        payload, remote = udp6.recvfrom(64)
        assert payload == b"world" and remote[:2] == (fake6, packet)
    report = json.loads(cli("status", "control.sock", cwd=tmp))
    assert report["root_dns_sent"] >= 2 and report["root_tcp_opened"] >= 2
    if node["transport"] == "https":
        client.kill()
        assert client.wait(8) < 0
    else:
        cli("stop", "control.sock", cwd=tmp)
        assert client.wait(8) == 0
    assert guard.wait(8) == 0
    print("PASS Root TUN, unmarked IPv4 OUTPUT and marked IPv6, TCP/UDP DNS, exit DNS, TCP/UDP echo and cleanup", node["transport"])


def run(tmp, stack):
    if (
        os.geteuid() != 0
        or os.readlink("/proc/self/ns/net") == os.environ["LYRIS_PARENT_NET"]
    ):
        raise RuntimeError("private test network required")
    ip("link", "set", "lo", "up")
    if not os.getenv("LYRIS_TEST_PEER"):
        fd = os.open("/dev/net/tun", os.O_RDWR | os.O_NONBLOCK)
        stack.callback(os.close, fd)
        fcntl.ioctl(fd, 0x400454CA, struct.pack("16sH", b"lvpn", 0x1001))
        ip("addr", "add", "10.77.0.2/24", "dev", "lvpn")
        ip("-6", "addr", "add", "fd77:1975::2/64", "dev", "lvpn", "nodad")
        ip("link", "set", "dev", "lvpn", "mtu", os.getenv("LYRIS_TEST_MTU", "16384"), "up")
        ip("route", "add", "198.18.0.0/15", "dev", "lvpn")
        ip("-6", "route", "add", "2001:2::/48", "dev", "lvpn")
    _, stream = bind(stack, socket.SOCK_STREAM)
    context, trust = local_tls_contexts(tmp)
    https = stack.enter_context(socket.socket())
    https.bind((IP, 0))
    https.listen()
    thread(fixture, https, context)
    packets, packet = bind(stack)
    handoff = os.getenv("LYRIS_VPN_HANDOFF") == "1"
    if not handoff:
        thread(udp_fixture, packets, [], False)
    node, logs, server = node_fixture(tmp, stack, "vpn")
    if mode := os.environ.get("LYRIS_VPN_TRANSPORT"):
        assert mode in ("tcp", "quic", "auto", "h2", "h3", "https")
        node["transport"] = mode
        if mode in ("h2", "h3", "https"):
            stop(server)
            folder = tmp / "vpn"
            ca = folder / "site.pem"
            subprocess.run([
                "openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt",
                "ec_paramgen_curve:prime256v1", "-nodes", "-keyout", "site.key",
                "-subj", "/CN=vpn.test", "-addext", "subjectAltName=DNS:vpn.test",
                "-addext", "basicConstraints=critical,CA:FALSE", "-days", "1", "-out", ca,
            ], cwd=folder, check=True, capture_output=True)
            os.chmod(folder / "site.key", 0o600)
            (folder / "index.html").write_text("<!doctype html><title>Test</title>")
            config = folder / "server.json"
            web = dict(domain="vpn.test", chain="site.pem", private_key="site.key", index="index.html")
            save(config, {**load(config), "web": web})
            os.environ["LYRIS_WEB_CA"] = str(ca)
            server = launch(folder, "server", "server.json")
            stack.callback(stop, server)
            wait(server, int(node["addr"].split(":")[-1]))
    if client_binary := os.getenv("LYRIS_VPN_CLIENT_BIN"):
        # Keep the running server at LYRIS_BIN for mixed-version tests.
        import e2e
        e2e.BIN = str(Path(client_binary).resolve())
    if os.getenv("LYRIS_VPN_H3_FALLBACK") == "1":
        assert node["transport"] in ("h3", "https")
        sp = int(node["addr"].rsplit(":", 1)[1])
        assert socket.getaddrinfo("localhost", sp, type=socket.SOCK_STREAM)[0][4][0] == "::1"
        silent = stack.enter_context(socket.socket(socket.AF_INET6, socket.SOCK_DGRAM))
        silent.bind(("::1", sp))
        silent.settimeout(1)
        node["addr"] = f"localhost:{sp}"
        result = json.loads(cli("probe", "-", data=json.dumps(node)))
        assert silent.recv(2048)
        print("H3 setup ms", result["rtt_ms"])
        assert result["rtt_ms"] < 2500
    if delay := int(os.environ.get("LYRIS_TEST_RTT", 0)):
        assert node["transport"] in ("tcp", "h2")
        front = delayed_link(stack, int(node["addr"].split(":")[-1]), delay)
        node["addr"] = f"{IP}:{front}"
    if os.getenv("LYRIS_VPN_DOMAIN") == "1":
        node["addr"] = "localhost:" + node["addr"].rsplit(":", 1)[1]
    if os.getenv("LYRIS_TEST_PEER"):
        return root_tun(tmp, stack, node, stream, packet, logs, delay)
    if os.getenv("LYRIS_ROOT_WEB") == "1":
        return root_web(tmp, stack, node, stream, packet, logs)
    pressure = os.getenv("LYRIS_VPN_DNS_PRESSURE") == "1"
    dns_config = {"fake_ip": {}}
    silent_dns = os.getenv("LYRIS_VPN_SILENT_DNS") == "1"
    if silent_dns:
        silent_udp, dns_port = bind(stack)
        tcp_dns = stack.enter_context(socket.socket())
        tcp_dns.bind((IP, dns_port))
        tcp_dns.listen()
        tcp_dns.settimeout(3)
        silent_udp.settimeout(2)
        dns_config = {"servers": [{"tag": "up", "address": f"udp://{IP}:{dns_port}"}]}
    pipeline = os.getenv("LYRIS_VPN_DNS_PIPELINE") == "1"
    if pipeline:
        resolver, dns_port = bind(stack)
        resolver.settimeout(3)
        dns_config.update(rules=[{"suffix": "slow.test", "fake_ip": False}],
                          servers=[{"tag": "up", "address": f"udp://{IP}:{dns_port}"}])
    mixed = port()
    save(
        tmp / "client.json",
        {
            "listen": f"{IP}:{mixed}",
            "nodes": [node],
            **({"max_connections": 1} if pressure else {}),
            "mode": "rules",
            "preset": os.getenv("LYRIS_VPN_PRESET", "auto"),
            "dns": dns_config,
        },
    )
    bad = launch(tmp, "vpn", "client.json")
    stack.callback(stop, bad)
    attach(tmp, bad, None)
    assert bad.wait(6) != 0
    proc = launch(tmp, "vpn", "client.json")
    stack.callback(stop, proc)
    attach(tmp, proc, fd)
    with socket.socket() as check:
        assert check.connect_ex((IP, mixed)) != 0
    if silent_dns:
        query = bytes.fromhex("123401000001000000000000046563686f04746573740000010001")
        with socket.socket(type=socket.SOCK_DGRAM) as app:
            app.settimeout(3)
            app.sendto(query, ("10.77.0.1", 53))
            original = silent_udp.recv(4096)
            with tcp_dns.accept()[0] as conn:
                conn.settimeout(2)
                q = read(conn, int.from_bytes(read(conn, 2), "big"))
                assert q == original
                reply = q[:2] + bytes.fromhex("81800001000100000000") + q[12:]
                reply += bytes.fromhex("c00c000100010000001e0004c0000201")
                conn.sendall(len(reply).to_bytes(2, "big") + reply)
            data, src = app.recvfrom(4096)
            assert src == ("10.77.0.1", 53) and data[:2] == query[:2]
            assert data[7] == 1 and data[-4:] == socket.inet_aton("192.0.2.1")
        print("PASS same-resolver TCP recovery from silent UDP")
        return
    if handoff:
        # Keep the application socket and target fixed. Only the exit's
        # external association should change when a TCP tunnel is reset.
        assert node["transport"] == "tcp"
        fake = resolve("10.77.0.1", False)
        packets.settimeout(5)
        with socket.socket(type=socket.SOCK_DGRAM) as app:
            app.settimeout(5)
            sources = []
            for payload in (b"before", b"steady", b"after"):
                if payload == b"after":
                    cli("network", "control.sock", cwd=tmp)
                app.sendto(payload, (fake, packet))
                body, src = packets.recvfrom(2048)
                assert body == payload
                sources.append(src)
                packets.sendto(body, src)
                assert app.recvfrom(2048) == (payload, (fake, packet))
            assert sources[0] == sources[1]
            assert sources[2] != sources[1], "reused the old TCP-backed UDP association"
            print("PASS refresh on first datagram after handoff")
        return
    if pipeline:
        check_pipeline("10.77.0.1", 53, resolver)
        return
    for host in ("10.77.0.1", "fd77:1975::1"):
        fake = resolve(host, False)
        assert fake.startswith("2001:2:" if ":" in host else ("198.18.", "198.19."))
        if pressure:
            # Keep a verified TCP DNS session open before admitting the data flow.
            if os.getenv("LYRIS_VPN_IDLE_DNS") == "1":
                idle = stack.enter_context(socket.create_connection((host, 53), timeout=5))
                query = bytes.fromhex("123401000001000000000000046563686f04746573740000010001")
                idle.sendall(struct.pack("!H", len(query)) + query)
                answer = read(idle, int.from_bytes(read(idle, 2), "big"))
                assert answer[:2] == query[:2] and answer[7] == 1
            # Hold the only data slot while resolving over both transports.
            with socket.create_connection((fake, stream), timeout=10) as busy:
                busy.sendall(b"busy")
                assert read(busy, 4) == b"busy"
                assert resolve(host, False) == fake
                assert resolve(host, True) == fake
                busy.sendall(b"live")
                assert read(busy, 4) == b"live"
            print("PASS DNS under single-slot saturation")
            return
        assert fake == resolve(host, True)
        # The first application flow after DNS must carry the TLS handshake.
        with trust.wrap_socket(
            socket.create_connection((fake, https.getsockname()[1]), timeout=10),
            server_hostname="echo.test",
        ) as s:
            s.sendall(b"cold TLS")
            assert read(s, 8) == b"cold TLS"
        with socket.create_connection((fake, stream), timeout=10) as s:
            data = secrets.token_bytes(131072)
            s.sendall(data)
            assert read(s, len(data)) == data
        with socket.socket(
            socket.AF_INET6 if ":" in fake else socket.AF_INET, socket.SOCK_DGRAM
        ) as s:
            s.settimeout(8)
            for n in (8, 1100, 1452):
                data = secrets.token_bytes(n)
                s.sendto(data, (fake, packet))
                response, remote = s.recvfrom(2048)
                assert response == data and remote[:2] == (fake, packet)
            if os.getenv("LYRIS_VPN_UDP_BENCH") == "1":
                # Small bursts keep the offered window bounded. Validate bytes,
                # origin and sequence, allowing reordering but no duplicates.
                import statistics

                rates = []
                payload = secrets.token_bytes(1096)
                for trial in range(5):
                    started = time.perf_counter()
                    for batch in range(64):
                        ids = set(range((trial * 64 + batch) * 16, (trial * 64 + batch + 1) * 16))
                        for seq in ids:
                            s.sendto(struct.pack("!I", seq) + payload, (fake, packet))
                        while ids:
                            data, remote = s.recvfrom(2048)
                            assert remote[:2] == (fake, packet) and data[4:] == payload
                            ids.remove(struct.unpack("!I", data[:4])[0])
                    rates.append(1100 * 1024 * 8 / (time.perf_counter() - started) / 1e6)
                print("UDP echo", node["transport"], host, "Mbit/s", round(statistics.median(rates), 2))
        cli("network", "control.sock", cwd=tmp)
    if os.getenv("LYRIS_VPN_BENCH") == "1":
        benchmark("VPN", resolve("10.77.0.1", False), stream, node, delay)
    assert logs
    cli("stop", "control.sock", cwd=tmp)
    assert proc.wait(7) == 0
    assert not (tmp / "tun.sock").exists() and not (tmp / "control.sock").exists()
    print(
        "PASS TUN descriptor, mixed-port isolation, dual-stack DNS and cold TLS, FakeIP TCP/UDP, network reset, cleanup"
    )


if __name__ == "__main__":
    if sys.argv[1:] == ["--worker"]:
        with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
            run(Path(tmp), stack)
    else:
        subprocess.run(
            [
                "unshare",
                "--user",
                "--map-root-user",
                "--net",
                sys.executable,
                __file__,
                "--worker",
            ],
            env={**os.environ, "LYRIS_PARENT_NET": os.readlink("/proc/self/ns/net")},
            check=True,
            timeout=180,
        )
