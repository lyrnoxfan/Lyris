"""Bounded Linux churn test, all network fixtures run on loopback."""

import concurrent.futures
import contextlib
import json
import os
from pathlib import Path
import socket
import tempfile
import time

from e2e import (
    IP,
    cli,
    fixture,
    launch,
    load,
    port,
    save,
    stop,
    tcp,
    thread,
    udp,
    udp_fixture,
    wait,
)


def handles(process):
    assert process.poll() is None
    return len(list(Path(f"/proc/{process.pid}/fd").iterdir()))


def run(path, stack):
    server, client = path / "server", path / "client"
    client.mkdir()
    dst = stack.enter_context(socket.socket())
    dst.bind((IP, 0))
    dst.listen(48)
    stream_port = dst.getsockname()[1]
    datagrams = stack.enter_context(socket.socket(socket.AF_INET, socket.SOCK_DGRAM))
    datagrams.bind((IP, 0))
    udp_port = datagrams.getsockname()[1]
    thread(fixture, dst)
    thread(udp_fixture, datagrams, [], False)
    sp, cp = port(), port()
    endpoint = f"{IP}:{sp}"
    cli(
        "init",
        "--dir",
        server,
        "--addr",
        endpoint,
        "--listen",
        endpoint,
        "--server-name",
        "stress.test",
        "--allow-private",
    )
    cli("users", "add", "stress", "--dir", server)
    upstream = launch(server, "server", "server.json")
    stack.callback(stop, upstream)
    wait(upstream, sp)
    profile = load(server / "stress.json")
    profile.update(listen=f"{IP}:{cp}", dns_listen=None, max_connections=48)
    save(client / "client.json", profile)
    local = launch(client, "client", "client.json")
    stack.callback(stop, local)
    wait(local, cp)

    def exercise(i):
        if i % 4 == 0:
            udp(cp, udp_port, sizes=(32, 1500))
        else:
            tcp(cp, stream_port, size=16384)

    def drained():
        status = json.loads(cli("status", "control.sock", cwd=client))
        return status["active"] == 0 and not status["connections"]

    for i in range(4):
        exercise(i)
    time.sleep(0.35)
    base = (handles(local), handles(upstream))
    observations = []
    rounds = int(os.environ.get("LYRIS_ROUNDS", "4"))
    assert rounds >= 1
    with concurrent.futures.ThreadPoolExecutor(max_workers=8) as workers:
        for cycle in range(rounds):
            list(workers.map(exercise, range(64)))
            deadline = time.monotonic() + 12
            while True:
                current = (handles(local), handles(upstream))
                if drained() and all(x <= b + 3 for x, b in zip(current, base)):
                    break
                if time.monotonic() > deadline:
                    raise AssertionError((cycle, base, current))
                time.sleep(0.1)
            observations.append(current)
    counters = json.loads(cli("status", "control.sock", cwd=client))
    assert (
        counters["tx"] == counters["rx"] == (3 * 16384 + 32 + 1500) * (rounds * 16 + 1)
    )
    cli("stop", "control.sock", cwd=client)
    assert local.wait(8) == 0
    stop(upstream)
    print(
        f"PASS {64 * rounds} churn operations, no tracked flows left, fd baseline {base}, drained {observations}, bytes per direction {counters['tx']}"
    )


if __name__ == "__main__":
    with (
        tempfile.TemporaryDirectory(
            prefix="lyris-resource-", dir=os.getenv("LYRIS_TMP")
        ) as tmp,
        contextlib.ExitStack() as stack,
    ):
        run(Path(tmp), stack)
