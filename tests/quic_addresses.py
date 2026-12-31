"""Exercise real QUIC fallback from a silent IPv6 socket to authenticated IPv4."""

import json
import socket
import tempfile
from contextlib import ExitStack
from pathlib import Path

from client_chain import node_fixture
from e2e import cli


def run():
    with ExitStack() as stack:
        tmp = Path(stack.enter_context(tempfile.TemporaryDirectory()))
        node, _, _ = node_fixture(tmp, stack, "race")
        port = int(node["addr"].rsplit(":", 1)[1])
        addresses = socket.getaddrinfo("localhost", port, type=socket.SOCK_STREAM)
        if addresses[0][4][0] != "::1" or not any(a[4][0] == "127.0.0.1" for a in addresses):
            print("SKIP needs IPv6-first dual-stack localhost")
            return
        silent = stack.enter_context(socket.socket(socket.AF_INET6, socket.SOCK_DGRAM))
        silent.bind(("::1", port))
        silent.settimeout(1)
        node.update(addr=f"localhost:{port}", transport="quic")
        result = json.loads(cli("probe", "-", data=json.dumps(node)))
        assert silent.recv(2048)
        print("QUIC setup ms", result["rtt_ms"])
        assert result["rtt_ms"] < 1800, "waited for the first address to time out"


if __name__ == "__main__":
    run()
