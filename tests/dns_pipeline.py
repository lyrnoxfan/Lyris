"""TCP DNS pipelining, fragmented input and outstanding replies after FIN."""
import socket
import tempfile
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


def run():
    with tempfile.TemporaryDirectory() as d, socket.socket(type=socket.SOCK_DGRAM) as upstream:
        upstream.bind((IP, 0))
        upstream.settimeout(3)
        local = port()
        save(Path(d) / "client.json", {
            "listen": f"{IP}:{port()}", "mode": "direct", "dns_listen": f"{IP}:{local}",
            "dns": {"fake_ip": {}, "rules": [{"suffix": "slow.test", "fake_ip": False}],
                    "servers": [{"tag": "up", "address": f"udp://{IP}:{upstream.getsockname()[1]}"}]},
        })
        proc = launch(d, "client", "client.json")
        try:
            wait(proc, local)
            check_pipeline(IP, local, upstream)
        finally:
            stop(proc)


if __name__ == "__main__":
    run()
