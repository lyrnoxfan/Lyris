"""Authenticated client-selected hops, each with its own CA and resolver."""

import json
import socket
import tempfile
from contextlib import ExitStack
from pathlib import Path

from e2e import (
    IP,
    cli,
    dns,
    fixture,
    launch,
    load,
    port,
    save,
    socks,
    stop,
    tcp,
    thread,
    udp,
    udp_fixture,
    wait,
)


def bind(stack, proto=socket.SOCK_DGRAM):
    s = stack.enter_context(socket.socket(socket.AF_INET, proto))
    s.bind((IP, 0))
    if proto == socket.SOCK_STREAM:
        s.listen()
        thread(fixture, s)
    return s, s.getsockname()[1]


def node_fixture(tmp, stack, name):
    resolver, dns_port = bind(stack)
    queries = []
    thread(udp_fixture, resolver, queries, True)
    folder = tmp / name
    p = port()
    addr = f"{IP}:{p}"
    cli(
        "init",
        "--dir",
        folder,
        "--listen",
        addr,
        "--addr",
        addr,
        "--server-name",
        name + ".test",
        "--allow-private",
    )
    cli("users", "add", "test", "--dir", folder)
    config = folder / "server.json"
    save(
        config,
        {
            **load(config),
            "dns": {"servers": [{"tag": "auth", "address": f"udp://{IP}:{dns_port}"}]},
        },
    )
    proc = launch(folder, "server", "server.json")
    stack.callback(stop, proc)
    wait(proc, p)
    return {**load(folder / "test.json")["nodes"][0], "name": name}, queries, proc


def run(tmp, stack):
    _, stream = bind(stack, socket.SOCK_STREAM)
    packets, packet = bind(stack)
    thread(udp_fixture, packets, [], False)
    nodes, logs, processes = zip(
        *(node_fixture(tmp, stack, n) for n in ("a", "b", "c", "d"))
    )
    proxy, local = port(), port()
    cfg = {
        "listen": f"{IP}:{proxy}",
        "dns_listen": f"{IP}:{local}",
        "mode": "rules",
        "nodes": list(reversed(nodes)),
        "chain": ["a", "c", "b"],
        "rules": [{"suffix": "blocked.test", "outbound": "block"}],
    }
    path = tmp / "client.json"
    for invalid in [
        ["a"],
        ["a", "b", "a"],
        ["b", "unknown"],
        ["a", "b", "c", "d", "a"],
    ]:
        save(path, {**cfg, "chain": invalid})
        cli("check", path, ok=False)
    save(
        path,
        {
            **cfg,
            "nodes": [*nodes, {**nodes[0], "name": "alias"}],
            "chain": ["a", "alias"],
        },
    )
    cli("check", path, ok=False)
    save(path, cfg)
    cli("check", path)
    client = launch(tmp, "client", path)
    stack.callback(stop, client)
    wait(client, proxy)

    def reload(changes, ok=True):
        save(path, {**cfg, **changes})
        cli("reload", "control.sock", cwd=tmp, ok=ok)

    tcp(proxy, stream, size=262144)
    udp(proxy, packet)
    assert dns(local) == IP
    assert [bool(c) for c in logs] == [False, True, False, False]
    socks(proxy, stream, "blocked.test", denied=True)[0].close()
    with socks(proxy, stream)[0]:
        status = json.loads(cli("status", "control.sock", cwd=tmp))
        assert any(c["peer"] == "a → c → b" for c in status["connections"])
        summary = json.loads(cli("summary", "control.sock", cwd=tmp))
        assert summary["active"] >= 1 and not summary["connections"]
    reload({"chain": ["a", "d", "b", "c"]})
    assert dns(local, True) == IP and logs[2] and not logs[3]
    udp(proxy, packet)
    reload({"chain": ["a", "a"]}, ok=False)
    tcp(proxy, stream)
    reload(
        {
            "nodes": [
                nodes[0],
                nodes[1],
                {**nodes[2], "server_name": "bad.test"},
                nodes[3],
            ]
        }
    )
    socks(proxy, stream, denied=True)[0].close()
    reload(
        {"chain": ["d", "a"], "nodes": [*nodes[:3], {**nodes[3], "transport": "tcp"}]}
    )
    tcp(proxy, stream)
    stop(processes[0])
    socks(proxy, stream, denied=True)[0].close()
    stop(client)
    assert not (tmp / "control.sock").exists()
    print(
        "PASS 2–4 client-selected hops, TCP/UDP, exit DNS, routing, summary, reload, TLS failure and no bypass"
    )


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
        run(Path(tmp), stack)
