"""Short, paced Linux load with enforced server affinity and address space limits."""

import concurrent.futures
import contextlib
import hashlib
import json
import os
from pathlib import Path
import resource
import socket
import subprocess
import tempfile
import threading
import time

from e2e import (
    BIN,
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
    thread,
    wait,
)

STREAMS = 8
BLOCK = 16384
AS_LIMIT = 512 * 1024**2
RATE = 100_000_000  # Combined application payload bits/s, both directions.


def sample(server):
    assert server.poll() is None
    fields = Path(f"/proc/{server.pid}/stat").read_text().split()
    status = Path(f"/proc/{server.pid}/status").read_text().splitlines()
    metrics = {
        k: int(v.split()[0])
        for k, v in (line.split(":", 1) for line in status)
        if k in ("VmHWM", "VmPeak", "VmRSS", "Threads")
    }
    metrics["cpu"] = (int(fields[13]) + int(fields[14])) / os.sysconf("SC_CLK_TCK")
    metrics["fd"] = len(list(Path(f"/proc/{server.pid}/fd").iterdir()))
    return metrics


def run(tmp, stack, duration):
    target = stack.enter_context(socket.socket())
    target.bind((IP, 0))
    target.listen(32)
    thread(fixture, target)
    upstream, local = tmp / "upstream", tmp / "local"
    local.mkdir()
    sp, cp = port(), port()
    addr = f"{IP}:{sp}"
    cli(
        "init",
        "--dir",
        upstream,
        "--listen",
        addr,
        "--addr",
        addr,
        "--server-name",
        "load.test",
        "--allow-private",
    )
    cli("users", "add", "load", "--dir", upstream)
    profile = load(upstream / "load.json")
    profile.update(listen=f"{IP}:{cp}", dns_listen=None)
    save(local / "client.json", profile)
    cpu = min(os.sched_getaffinity(0))
    server = subprocess.Popen(
        [
            "taskset",
            "-c",
            str(cpu),
            "prlimit",
            f"--as={AS_LIMIT}:{AS_LIMIT}",
            "--nofile=256:256",
            "--",
            BIN,
            "server",
            "server.json",
        ],
        cwd=upstream,
    )
    stack.callback(stop, server)
    wait(server, sp)
    assert os.sched_getaffinity(server.pid) == {cpu}
    assert resource.prlimit(server.pid, resource.RLIMIT_AS) == (AS_LIMIT, AS_LIMIT)
    assert resource.prlimit(server.pid, resource.RLIMIT_NOFILE) == (256, 256)
    client = launch(local, "client", "client.json")
    stack.callback(stop, client)
    wait(client, cp)
    channels = [
        stack.enter_context(socks(cp, target.getsockname()[1])[0])
        for _ in range(STREAMS)
    ]
    interval = BLOCK * STREAMS * 2 * 8 / RATE
    rounds = int(duration / interval)
    barrier = threading.Barrier(STREAMS + 1)

    def worker(sock):
        prefix = os.urandom(BLOCK - 8)
        barrier.wait(10)
        for i in range(rounds):
            delay = start + i * interval - time.monotonic()
            if delay > 0:
                time.sleep(delay)
            msg = i.to_bytes(8, "big") + prefix
            sock.sendall(msg)
            assert read(sock, BLOCK) == msg
        sock.shutdown(socket.SHUT_WR)
        assert sock.recv(1) == b""

    with concurrent.futures.ThreadPoolExecutor(max_workers=STREAMS) as pool:
        tasks = [pool.submit(worker, s) for s in channels]
        before = sample(server)
        snapshots = [before]
        start = time.monotonic()
        barrier.wait(10)
        while True:
            pending = concurrent.futures.wait(tasks, timeout=0.5).not_done
            snapshots.append(sample(server))
            if not pending:
                break
            assert time.monotonic() - start < duration * 3 + 10
        elapsed = time.monotonic() - start
        for task in tasks:
            task.result()
    size = rounds * BLOCK * STREAMS
    for _ in range(100):
        status = json.loads(cli("status", "control.sock", cwd=local))
        if status["active"] == 0:
            break
        time.sleep(0.05)
    assert status["active"] == 0
    assert status["rx"] == status["tx"] == size
    assert snapshots[-1]["VmPeak"] * 1024 <= AS_LIMIT
    print(
        json.dumps(
            dict(
                binary_sha256=hashlib.sha256(Path(BIN).read_bytes()).hexdigest(),
                transport=profile["nodes"][0].get("transport", "quic"),
                cpu_affinity_count=1,
                rlimit_as_bytes=AS_LIMIT,
                rlimit_nofile=256,
                offered_combined_mbps=RATE / 1e6,
                streams=STREAMS,
                block_size=BLOCK,
                duration_s=elapsed,
                bytes_each_way=size,
                echoes=rounds * STREAMS,
                delivered_combined_mbps=size * 16 / elapsed / 1e6,
                server_cpu_percent=100
                * (snapshots[-1]["cpu"] - before["cpu"])
                / elapsed,
                server_peak_rss_kib=snapshots[-1]["VmHWM"],
                server_peak_vm_kib=snapshots[-1]["VmPeak"],
                server_max_sampled_fd=max(s["fd"] for s in snapshots),
                server_max_sampled_threads=max(s["Threads"] for s in snapshots),
                server_samples=len(snapshots),
                active_after=status["active"],
            ),
            indent=2,
        )
    )


if __name__ == "__main__":
    duration = int(os.environ.get("LYRIS_SECONDS", "90"))
    assert 1 <= duration <= 86400 and __debug__
    with (
        tempfile.TemporaryDirectory(prefix="lyris-load-") as path,
        contextlib.ExitStack() as cleanup,
    ):
        run(Path(path), cleanup, duration)
