"""TCP DNS pipelining, fragmented input and outstanding replies after FIN."""
import json
import socket
import tempfile
import time
from pathlib import Path

from e2e import IP, launch, port, read, save, stop, wait


def question(label, ident):
    q = bytes.fromhex("00000100000100000000000004") + label + bytes.fromhex("04746573740000010001")
    return len(q).to_bytes(2, "big") + ident.to_bytes(2, "big") + q[2:]


def answer(conn):
    return read(conn, int.from_bytes(read(conn, 2), "big"))


def check_pipeline(host, local, upstream):
    with socket.create_connection((host, local), timeout=1) as conn:
        conn.sendall(question(b"slow", 1))
        packet, src = upstream.recvfrom(4096)
        third = question(b"more", 3)
        conn.sendall(question(b"fast", 2) + third[:5])
        fast = answer(conn)
        assert fast[:2] == bytes([0, 2]) and fast[7] == 1
        conn.sendall(third[5:])
        conn.shutdown(socket.SHUT_WR)
        assert answer(conn)[:2] == bytes([0, 3])
        upstream.sendto(packet[:2] + bytes([0x81, 0x80]) + packet[4:], src)
        assert answer(conn)[:2] == bytes([0, 1])
        print("PASS TCP DNS pipeline, fragmented query and half-close")


def pressure(folder, mixed, local, upstream):
    def control(cmd="summary"):
        with socket.socket(socket.AF_UNIX) as sock:
            sock.settimeout(3)
            sock.connect(str(Path(folder) / "control.sock"))
            sock.sendall((cmd + "\n").encode())
            with sock.makefile("rb") as f:
                return json.loads(f.readline())

    with socket.create_connection((IP, mixed), timeout=3) as busy:
        busy.sendall(b"\x05\x01\x00")
        assert read(busy, 2) == b"\x05\x00"
        for attempt in (1, 2):
            if attempt == 2:
                assert control("reload")["ok"]
            with socket.create_connection((IP, mixed), timeout=3) as extra:
                assert extra.recv(1) == b""
            before = control()
            assert before["flow_used"] == before["flow_limit"] == 1
            assert before["flow_refusals"] == attempt
            assert "tun_in_packets" not in before and "bridge_ipv6" not in before
            check_pipeline(IP, local, upstream)
            with socket.socket(type=socket.SOCK_DGRAM) as client:
                client.settimeout(2)
                client.connect((IP, local))
                client.send(question(b"fast", 4)[2:])
                reply = client.recv(4096)
                assert reply[:2] == b"\x00\x04" and reply[7] == 1
            after = control("status")
            assert after["dns_upstream_attempts"] > before["dns_upstream_attempts"]
            assert after["dns_failures"] == 0 and after["flow_refusals"] == attempt
    deadline = time.monotonic() + 3
    while control()["flow_used"]:
        assert time.monotonic() < deadline, "mixed slot not released"
        time.sleep(0.01)
    print("PASS TCP/UDP DNS at full mixed capacity, reload and permit release")


def run():
    with tempfile.TemporaryDirectory() as d, socket.socket(type=socket.SOCK_DGRAM) as upstream:
        upstream.bind((IP, 0))
        upstream.settimeout(3)
        local, mixed = port(), port()
        while mixed == local:
            mixed = port()
        save(Path(d) / "client.json", {
            "listen": f"{IP}:{mixed}", "mode": "direct", "dns_listen": f"{IP}:{local}",
            "max_connections": 1,
            "dns": {"fake_ip": {}, "rules": [{"suffix": "slow.test", "fake_ip": False}],
                    "servers": [{"tag": "up", "address": f"udp://{IP}:{upstream.getsockname()[1]}"}]},
        })
        proc = launch(d, "client", "client.json")
        try:
            wait(proc, local)
            pressure(d, mixed, local, upstream)
        finally:
            stop(proc)


if __name__ == "__main__":
    run()
