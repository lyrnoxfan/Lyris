"""Install the exact offline kit in a temporary root and enroll on loopback."""
import errno
import json
import os
from pathlib import Path
import platform
import pty
import signal
import socket
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
ARCH = {"x86_64": "amd64", "aarch64": "arm64"}[platform.machine()]


def test_kit(tmp, binary):
    name = f"Lyris-linux-{ARCH}.tar.gz"
    subprocess.run([ROOT / "scripts/linux/package-kit.sh", ARCH, binary, tmp], check=True)
    subprocess.run(["sha256sum", "--quiet", "-c", name + ".sha256"], cwd=tmp, check=True)
    subprocess.run(["tar", "-xzf", name], cwd=tmp, check=True)
    kit = tmp / "lyris"
    stage = tmp / "stage"
    stage.mkdir(mode=0o700)
    cmd = kit / "lyris.sh"
    env = {"DESTDIR": str(stage), "PATH": os.defpath}

    def run(*args, ok=True):
        result = subprocess.run([cmd, *args], cwd=tmp, env=env, capture_output=True, timeout=30)
        assert (result.returncode == 0) == ok, (args, result.returncode)
        assert b"lyris://" not in result.stdout + result.stderr
        return result.stdout

    def terminal_node(*args):
        # Read what a user actually copies, keeping the credential out of CI logs.
        master, slave = pty.openpty()
        with os.fdopen(master, "rb", buffering=0) as output, os.fdopen(slave, "wb") as tty:
            result = subprocess.run([cmd, *args], cwd=tmp, env=env, stdin=subprocess.DEVNULL,
                                    stdout=tty, stderr=subprocess.PIPE, timeout=30)
            tty.close()
            assert result.returncode == 0 and b"lyris://" not in result.stderr
            buf = bytearray()
            try:
                while chunk := output.read(4096):
                    buf.extend(chunk)
            except OSError as e:
                if e.errno != errno.EIO:
                    raise
            links = [line for line in bytes(buf).splitlines() if line.startswith(b"lyris://")]
            assert len(links) == 1 and links[0].startswith(b"lyris://s/")
            assert len(links[0]) <= 120
            return links[0]

    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = str(s.getsockname()[1])
    program = stage / "usr/local/bin/lyris"
    state = stage / "var/lib/lyris"
    config = stage / "etc/lyris"
    authority = state / "authority"
    for address, bad_port in [("x;whoami", port), ("127.0.0.1", "443"), ("bad/path", port)]:
        run("install", address, bad_port, ok=False)
        assert not program.exists()
    old = terminal_node("install", "127.0.0.1", port)
    assert run("list").strip() == b"phone"
    assert not (config / "issuer.json").exists()
    assert not json.loads((config / "server.json").read_bytes())["allow_private"]
    tracked = [config / "server.json", config / "users.json", authority / "issuer.json",
               authority / "nodes/phone.json"]
    initial = [path.read_bytes() for path in tracked]
    assert all(path.stat().st_mode & 0o777 == 0o600 for path in tracked)
    node = json.loads(initial[-1])["nodes"][0]
    assert node["key"] not in {json.loads(initial[i])["key"] for i in (0, 2)}
    assert old != terminal_node("install")
    assert old != terminal_node("node", "phone")
    short = terminal_node("update")
    assert len(list((config / "invites").iterdir())) == 1
    run("node", "phone")
    run("node", "../bad", ok=False)
    run("install")
    run("install", "another.example", port, ok=False)
    run("invite", "../bad", ok=False)
    run("invite", "phone", ok=False)
    run("update")
    assert initial == [path.read_bytes() for path in tracked]
    exe = kit / f"lyris-linux-{ARCH}"
    with exe.open("ab") as stream:
        stream.write(b"corruption")
    run("update", ok=False)
    assert program.read_bytes() == binary.read_bytes()
    exe.write_bytes(binary.read_bytes())

    def cli(*args, data=None, ok=True):
        result = subprocess.run([program, *args], cwd=config, input=data, capture_output=True, timeout=30)
        assert (result.returncode == 0) == ok, (args, result.returncode)
        return result.stdout

    log = tmp / "server.log"

    def wait_log(event):
        for _ in range(200):
            if event in log.read_bytes():
                return
            time.sleep(0.05)
        raise AssertionError(f"missing server event {event!r}")

    with log.open("wb") as output:
        service = subprocess.Popen([program, "server", "server.json"], cwd=config,
                                   env=env | {"RUST_LOG": "info"}, stdout=output, stderr=output)
        try:
            wait_log(b"server ready")
            full = cli("node", tracked[-1])
            assert full.startswith(b"lyris://v1/") and len(short) * 10 < len(full)
            cli("enroll", "-", data=old, ok=False)
            addr, pin, token = short.rsplit(b"/", 2)
            cli("enroll", "-", data=b"/".join((addr, b"A"*43, token)), ok=False)
            cli("enroll", "-", data=short.replace(b"127.0.0.1", b"localhost"), ok=False)
            cli("enroll", "-", data=short + b"/extra", ok=False)
            received = cli("enroll", "-", data=short)
            assert json.loads(received) == {**node, "transport": "tcp"}
            node = received
            cli("enroll", "-", data=short, ok=False)
            print(f"PASS {len(short)}-byte TCP import vs {len(full.strip())}-byte profile, CA pin and replay checks")
            cli("probe", "-", data=node)
            run("invite", "tablet")
            run("revoke", "phone")
            service.send_signal(signal.SIGHUP)
            wait_log(b"configuration replaced")
            cli("probe", "-", data=node, ok=False)
            assert not tracked[-1].exists()
            invite = (state / "latest.invite").read_bytes()
            assert invite.startswith(b"lyris://enroll/")
            other = cli("enroll", "-", data=invite)
            cli("enroll", "-", data=invite, ok=False)
            cli("probe", "-", data=other)
        finally:
            service.terminate()
            service.wait(timeout=10)

    run("uninstall")
    assert not program.exists() and tracked[0].read_bytes() == initial[0]
    run("install")
    assert run("list").strip() == b"tablet"
    assert tracked[2].read_bytes() == initial[2]
    print("PASS terminal node, redirected output, offline kit, integrity, private files, enrollment, replay, revocation and reinstall")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="lyris-quick-") as directory:
        test_kit(Path(directory), Path(sys.argv[1]).resolve())
