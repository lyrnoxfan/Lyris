"""Local control and listener lifecycle. No privileges or network changes."""

import contextlib
import json
import os
from pathlib import Path
import socket
import tempfile
import time

from e2e import IP, cli, launch, port, save, stop


def run(folder):
    tcp, resolver = port(), port()
    config = folder / "client.json"
    opts = dict(
        mode="direct",
        listen=f"{IP}:{tcp}",
        dns_listen=f"{IP}:{resolver}",
        transparent=True,
        guard="guard.sock",
    )
    save(config, opts)
    for _ in range(3):
        client = launch(folder, "client", "client.json")
        try:
            limit = time.monotonic() + 12
            while not (folder / "guard.sock").is_socket():
                assert client.poll() is None and time.monotonic() < limit
                time.sleep(0.02)
            assert not json.loads(cli("status", "control.sock", cwd=folder))[
                "transparent"
            ]
            with contextlib.ExitStack() as stack:
                for p, t in [
                    (tcp, socket.SOCK_STREAM),
                    (resolver, socket.SOCK_DGRAM),
                    (resolver, socket.SOCK_STREAM),
                ]:
                    # Transparent mode never creates an alternate local data path.
                    handle = stack.enter_context(socket.socket(socket.AF_INET, t))
                    handle.bind((IP, p))
                for name in ("guard.sock", "control.sock"):
                    assert (folder / name).stat().st_mode & 0o777 == 0o600
                save(config, {**opts, "transparent": False})
                cli("reload", "control.sock", cwd=folder, ok=False)
                save(config, opts)
            cli("stop", "control.sock", cwd=folder)
            assert client.wait(8) == 0
            for name in ("guard.sock", "control.sock"):
                assert not (folder / name).exists()
        finally:
            stop(client)
    # An unrelated file at the control path is never overwritten.
    reserved = folder / "control.sock"
    reserved.write_bytes(b"keep")
    cli("client", "client.json", cwd=folder, ok=False)
    assert reserved.read_bytes() == b"keep"
    config.chmod(0o644)
    cli("check", config, ok=False)
    config.chmod(0o600)
    missing = {"not": {"package": "org.example"}, "outbound": "direct"}
    save(
        config,
        {
            **opts,
            "mode": "rules",
            "rules": [missing, {"outbound": "block"}],
            "packages": {"10012": "org.other"},
        },
    )
    for user, expected in [("10010", "block"), ("10012", "direct")]:
        decision = cli(
            "route",
            config,
            "example.test",
            "443",
            "tcp",
            "--inbound",
            "tproxy",
            "--uid",
            user,
        )
        assert json.loads(decision)["outbound"] == expected
    print(
        "PASS transparent-only listeners, IPC lifecycle ×3, permission rejection, package fail-closed"
    )


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(
        prefix="lyris-control-", dir=os.getenv("LYRIS_TMP")
    ) as folder:
        run(Path(folder))
