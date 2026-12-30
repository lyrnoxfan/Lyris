"""Exercise detached Lyris with a separate app UID and no external interfaces.

Requires a local Debian 13 slim image and a Debian 13 host. Copies only a trusted
build and required test tools into a disposable container. No host mounts.
"""

import json
import os
import socket
import struct
import subprocess
import sys
import time
from pathlib import Path

APP = 10123
OTHER = 10124
DIR = Path("/test/app")
GUARD = DIR / "guard.sock"
CONTROL = DIR / "control.sock"
JOURNAL = Path(f"/run/lyris/{APP}.json")


def run(*args, uid=0, ok=True, data=None):
    if uid:
        args = (
            "setpriv",
            "--reuid",
            str(uid),
            "--regid",
            str(uid),
            "--clear-groups",
            *args,
        )
    result = subprocess.run(args, capture_output=True, input=data, timeout=12)
    if not (result.returncode == 0) == ok:
        raise RuntimeError(
            f"{args[0]} unexpected exit {result.returncode}: {result.stderr[:250]!r}"
        )
    return result.stdout


def wait(fn):
    until = time.monotonic() + 12
    while time.monotonic() < until:
        if fn():
            return
        time.sleep(0.08)
    raise TimeoutError("session lifecycle did not complete")


def peer(path):
    with socket.socket(socket.AF_UNIX) as sock:
        sock.connect(str(path))
        return struct.unpack(
            "3i", sock.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12)
        )


def status():
    try:
        v = json.loads(run("/lyris", "status", CONTROL, uid=APP))
        return v["transparent"]
    except (OSError, RuntimeError, ValueError):
        return False


def credentials(pid):
    fields = {}
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        key, _, value = line.partition(":")
        fields[key] = value.split()
    return fields


def main():
    # This worker is only allowed in the private PID and network namespace
    # created by the outer Docker command. Never change host networking.
    if (
        os.getpid() != 1
        or os.getuid() != 0
        or socket.if_nameindex() != [(1, "lo")]
        or not Path("/.dockerenv").exists()
    ):
        raise RuntimeError("isolated container required")
    DIR.mkdir(mode=0o700, parents=True)
    os.chown(DIR, APP, APP)
    run("ip", "link", "set", "lo", "up")
    run("ip", "link", "add", "test0", "type", "veth", "peer", "name", "test1")
    run("ip", "addr", "add", "192.0.2.1/24", "dev", "test0")
    for interface in ("test0", "test1"):
        run("ip", "link", "set", interface, "up")
    run("ip", "route", "add", "198.18.0.0/15", "dev", "test0", "src", "192.0.2.1")
    # Wait for Linux to install each link-local route after IPv6 DAD. Otherwise
    # the baseline itself changes while testing rollback of both families.
    wait(lambda: b"tentative" not in run("ip", "-6", "addr", "show"))
    xt = ("iptables-legacy", "-t", "mangle")
    run(*xt, "-N", "KEEP_UNRELATED")
    baseline = run(*xt, "-S")
    rules = run("ip", "rule", "show")
    routes = run("ip", "route", "show", "table", "all")
    launch = [
        "/lyris",
        "daemon",
        GUARD,
        str(APP),
        "--ipv4-only",
    ]
    config = dict(
        mode="direct",
        transparent=True,
        guard=str(GUARD),
        control=str(CONTROL),
        dns={"fake_ip": {}, "strategy": "ipv4_only"},
    )
    body = json.dumps(config).encode()

    def cleanup():
        wait(lambda: not JOURNAL.exists())
        assert run(*xt, "-S") == baseline
        assert run("ip", "rule", "show") == rules
        assert run("ip", "route", "show", "table", "all") == routes

    def start(*extra):
        # A profile larger than a typical pipe also exercises the EOF handoff.
        run(*launch, *extra, data=body + b" " * 131072)
        wait(status)
        pid, uid, gid = peer(CONTROL)
        assert (uid, gid) == (APP, APP)
        assert peer(GUARD) == (pid, uid, gid)
        proc = credentials(pid)
        assert proc["Uid"] == proc["Gid"] == [str(APP)] * 4
        assert proc["Groups"] == [] and proc["NoNewPrivs"] == ["1"]
        assert all(
            int(proc[key][0], 16) == 0
            for key in ("CapEff", "CapInh", "CapPrm", "CapAmb")
        )
        parent = int(proc["PPid"][0])
        assert os.getsid(pid) == parent and parent != 1
        assert credentials(parent)["Uid"] == ["0"] * 4
        assert JOURNAL.exists() and b"TPROXY" in run(*xt, "-S")
        assert not (set(DIR.iterdir()) - {GUARD, CONTROL})
        run("/lyris", "status", CONTROL, ok=False)
        run("/lyris", "status", CONTROL, uid=OTHER, ok=False)
        return pid, parent

    run(*launch, data=body, uid=APP, ok=False)
    DIR.chmod(0o755)
    run(*launch, data=body, ok=False)
    DIR.chmod(0o700)
    run(*launch, data=b" " * (1048576 + 1), ok=False)
    # An unprivileged child must reject attempts to select other control paths.
    failed = run(*launch, data=json.dumps({**config, "control": "/tmp/other.sock"}).encode(), ok=False)
    assert failed.strip() == b"guard_core", "missing child exit report"
    assert not JOURNAL.exists() and not Path("/tmp/other.sock").exists()
    pid, parent = start()
    run(*launch, data=body, ok=False)
    assert status()
    before = JOURNAL.read_bytes()
    for delta, expected in [({"control":"/tmp/other.sock"},False), ({"max_connections":7},False), ({"preset":"power"},True)]:
        reply = run(sys.executable, "-B", __file__, "--apply", uid=APP,
                    data=json.dumps({**config, **delta}).encode())
        assert (json.loads(reply).get("ok") is True) == expected
        assert status() and peer(CONTROL)[0] == pid and JOURNAL.read_bytes() == before
    print("PASS same-UID Root profile change, rejection and stable daemon/rules",flush=True)
    cold_origin()
    # A genuine OUTPUT path without SO_MARK. Default capture includes ordinary
    # apps and exempts Lyris. The veth has no external network or DNS server.
    for uid in (OTHER, APP, OTHER + 1):
        run(
            sys.executable,
            "-B",
            __file__,
            "--bypass" if uid == APP else "--dns",
            uid=uid,
        )
    assert status()
    run("/lyris", "stop", CONTROL, uid=APP)
    wait(lambda: not CONTROL.exists())
    cleanup()
    # Older CLI configurations can still select a UID. The APK uses defaults.
    pid, parent = start("--include", str(OTHER))
    run(sys.executable, "-B", __file__, "--dns", uid=OTHER)
    run(sys.executable, "-B", __file__, "--bypass", uid=OTHER + 1)
    os.kill(pid, 9)
    cleanup()
    pid, parent = start()
    os.kill(parent, 9)
    cleanup()
    wait(lambda: not CONTROL.exists())
    pid, parent = start()
    run("/lyris", "recover", str(APP))
    cleanup()
    wait(lambda: not CONTROL.exists())
    # A link event that resembles a conflicting tunnel must trigger safe
    # shutdown even after the APK process is gone.
    pid, parent = start()
    run("ip", "link", "add", "tun-test", "type", "veth", "peer", "name", "test3")
    time.sleep(0.5)
    assert CONTROL.exists(), "dormant tunnel should be harmless"
    run("ip", "link", "set", "tun-test", "up")
    wait(lambda: not CONTROL.exists())
    run("ip", "link", "del", "tun-test")
    cleanup()
    print(
        "PASS isolated detached supervisor, app UID, UDS, first verified HTTPS, UDP echo, TCP/UDP DNS, UID filtering, "
        "stop, core crash, guard crash, recovery and netlink VPN conflict",
        flush=True,
    )


REQUEST = b"GET /first HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
RESPONSE = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nlyris"


def cold_origin():
    import ssl
    from concurrent.futures import ThreadPoolExecutor

    # Create a unique trust anchor inside the disposable container only.
    run(
        "openssl",
        "req",
        "-x509",
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:P-256",
        "-nodes",
        "-keyout",
        "/test/secret.pem",
        "-out",
        "/test/cert.pem",
        "-days",
        "1",
        "-subj",
        "/CN=localhost",
        "-addext",
        "subjectAltName=DNS:localhost",
        "-config",
        "/dev/null",
    )
    Path("/test/cert.pem").chmod(0o644)
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.minimum_version = ssl.TLSVersion.TLSv1_3
    ctx.load_cert_chain("/test/cert.pem", "/test/secret.pem")
    with (
        socket.socket() as server,
        socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as echo,
    ):
        server.bind(("127.0.0.1", 0))
        server.listen(1)
        server.settimeout(12)
        echo.bind(("127.0.0.1", 0))
        echo.settimeout(12)

        def origin():
            conn, _ = server.accept()
            conn.settimeout(6)
            with ctx.wrap_socket(conn, server_side=True) as tls:
                assert tls.makefile("rb").read(len(REQUEST)) == REQUEST
                tls.sendall(RESPONSE)
            for expected in (1, 1200, 4096):
                packet, sender = echo.recvfrom(8192)
                assert len(packet) == expected
                echo.sendto(packet, sender)

        with ThreadPoolExecutor(max_workers=1) as pool:
            check = pool.submit(origin)
            run(
                sys.executable,
                "-B",
                __file__,
                "--first",
                str(server.getsockname()[1]),
                str(echo.getsockname()[1]),
                uid=OTHER,
            )
            check.result()
    Path("/test/secret.pem").unlink()


def first_request():
    import ssl

    if os.getuid() != OTHER or not Path("/.dockerenv").exists():
        raise RuntimeError("isolated test identity required")
    # One A query, one verified HTTPS connection and no retry. The synthetic
    # address has no listener. Only transparent interception can reach loopback.
    question = (
        bytes.fromhex("b00101000001000000000000") + b"\x09localhost\x00\x00\x01\x00\x01"
    )
    target = ("192.0.2.53", 53)
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as dns_socket:
        dns_socket.settimeout(4)
        dns_socket.sendto(question, target)
        answer, peer = dns_socket.recvfrom(512)
        assert (
            peer == target
            and answer[:2] == question[:2]
            and answer[-4:-2] in (b"\xc6\x12", b"\xc6\x13")
        )
        fake = socket.inet_ntoa(answer[-4:])
    context = ssl.create_default_context(cafile="/test/cert.pem")
    assert context.check_hostname and context.verify_mode == ssl.CERT_REQUIRED
    with socket.create_connection((fake, int(sys.argv[2])), 4) as raw:
        with context.wrap_socket(raw, server_hostname="localhost") as tls:
            assert tls.version() == "TLSv1.3"
            tls.sendall(REQUEST)
            assert tls.makefile("rb").read(len(RESPONSE)) == RESPONSE
    dest = (fake, int(sys.argv[3]))
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as udp:
        udp.settimeout(4)
        for size in (1, 1200, 4096):
            payload = os.urandom(size)
            udp.sendto(payload, dest)
            assert udp.recvfrom(8192) == (payload, dest)


def dns():
    if os.getuid() not in (OTHER, APP, OTHER + 1) or not Path("/.dockerenv").exists():
        raise RuntimeError("isolated test identity required")
    target = ("192.0.2.53", 53)
    query = bytes.fromhex("abcd01000001000000000000046563686f04746573740000010001")
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as udp:
        udp.settimeout(3 if sys.argv[1] == "--dns" else 0.4)
        udp.sendto(query, target)
        if sys.argv[1] == "--bypass":
            try:
                udp.recvfrom(512)
            except TimeoutError:
                return
            raise AssertionError("unexpected response for unselected UID")
        answer, source = udp.recvfrom(512)
        assert (
            source == target
            and answer[:2] == query[:2]
            and answer[-4:-2] in (b"\xc6\x12", b"\xc6\x13")
        )
    with socket.create_connection(target, 3) as tcp:
        tcp.sendall(struct.pack(">H", len(query)) + query)
        size = struct.unpack(">H", tcp.recv(2, socket.MSG_WAITALL))[0]
        assert tcp.recv(size, socket.MSG_WAITALL) == answer


def container():
    import re
    import tarfile
    import tempfile

    # Only built-in Python modules and the standard library source are needed.
    python = Path("/usr/bin/python3").resolve()
    image = "debian:13-slim"
    binary = Path(os.getenv("LYRIS_BIN", "target/debug/lyris")).resolve()
    with tempfile.TemporaryFile() as bundle:
        with tarfile.open(
            fileobj=bundle, mode="w:gz", compresslevel=1, dereference=True
        ) as tar:
            libs = set()

            def stage(path, dest):
                tar.add(path, arcname=dest)
                listing = subprocess.check_output(["ldd", path], text=True)
                for f in re.findall(r"=> (/[^ ]+) ", listing):
                    p = Path(f)
                    if p.name not in (
                        "libc.so.6",
                        "libm.so.6",
                        "libpthread.so.0",
                        "libdl.so.2",
                    ):
                        libs.add(p)

            stage(binary, "lyris")
            stage(python, "usr/bin/" + python.name)
            stage("/usr/bin/openssl", "usr/bin/openssl")
            ssl_ext = next(
                (Path("/usr/lib") / python.name / "lib-dynload").glob("_ssl.*.so")
            )
            stage(ssl_ext, str(ssl_ext).lstrip("/"))
            for tool in ("ip", "iptables-legacy", "iptables-legacy-restore"):
                stage("/usr/sbin/" + tool, "usr/sbin/" + tool)
            for p in libs:
                tar.add(p, arcname="usr/lib/" + p.parent.name + "/" + p.name)
            for name in ("owner", "standard", "tcp", "udp", "mark", "MARK", "TPROXY"):
                lib = next(Path("/usr/lib").glob(f"*/xtables/libxt_{name}.so"))
                tar.add(lib, arcname=str(lib).lstrip("/"))
            for p in (Path("/usr/lib") / python.name).rglob("*.py"):
                tar.add(p, arcname=str(p).lstrip("/"))
            tar.add(__file__, arcname="worker.py")
        bundle.seek(0)
        subprocess.run(
            [
                "docker",
                "run",
                "--rm",
                "--pull",
                "never",
                "--network",
                "none",
                "--security-opt",
                "no-new-privileges",
                "--cap-add",
                "NET_ADMIN",
                "--cap-add",
                "NET_RAW",
                "-i",
                image,
                "/bin/sh",
                "-ec",
                "tar --no-same-owner -xzf - -C /; chmod 755 /lyris; chmod 644 /worker.py; "
                "mkdir -p /usr/lib/"
                + python.name
                + "/lib-dynload; exec /usr/bin/"
                + python.name
                + " -B /worker.py --worker",
            ],
            stdin=bundle,
            check=True,
            timeout=210,
        )


if __name__ == "__main__":
    if sys.argv[1:] == ["--worker"]:
        main()
    elif sys.argv[1:] == ["--apply"]:
        body = sys.stdin.buffer.read()
        with socket.socket(socket.AF_UNIX) as conn:
            conn.connect(str(CONTROL))
            conn.sendall(b"apply\n" + struct.pack("!I",len(body)) + body)
            print(conn.makefile("rb").readline().decode().strip())
    elif sys.argv[1:2] == ["--first"]:
        first_request()
    elif sys.argv[1:] in (["--dns"], ["--bypass"]):
        dns()
    else:
        container()
