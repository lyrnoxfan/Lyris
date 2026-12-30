"""Independent Lyris/1 client using aioquic. All traffic stays on loopback."""

import asyncio
import contextlib
import json
import os
import secrets
import socket
import ssl
import struct
import tempfile
from pathlib import Path

from aioquic.asyncio import QuicConnectionProtocol, connect
from aioquic.quic.configuration import QuicConfiguration
from aioquic.quic.events import DatagramFrameReceived, ProtocolNegotiated
from cryptography import x509
from cryptography.hazmat.primitives.serialization import load_der_private_key

from e2e import (
    IP,
    cli,
    fixture,
    launch,
    load,
    port,
    save,
    stop,
    thread,
    udp_fixture,
    wait,
)
from interop import der


class Peer(QuicConnectionProtocol):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.inbox = asyncio.Queue(64)
        self.alpn = None

    def quic_event_received(self, event):
        if isinstance(event, DatagramFrameReceived):
            self.inbox.put_nowait(event.data)
        if isinstance(event, ProtocolNegotiated):
            self.alpn = event.alpn_protocol
        super().quic_event_received(event)

    def send(self, data):
        self._quic.send_datagram_frame(data)
        self.transmit()

    async def request(self, op, **fields):
        reader, writer = await self.create_stream()
        data = json.dumps({"op": op, **fields}).encode()
        writer.write(struct.pack("!I", len(data)) + data)
        size = int.from_bytes(await reader.readexactly(4), "big")
        assert 0 < size <= 4096
        reply = json.loads(await reader.readexactly(size))
        assert reply["code"] == 0 and reply["datagram"] is True
        return reader, writer


def double(x):
    return (x << 1) ^ (0x11D if x & 128 else 0)


async def validate(node, tcp, udp):
    host, port_number = node["addr"].rsplit(":", 1)
    cfg = QuicConfiguration(
        is_client=True,
        alpn_protocols=["lyris/1"],
        server_name=node["server_name"],
        verify_mode=ssl.CERT_REQUIRED,
        cadata=ssl.DER_cert_to_PEM_cert(der(node["ca"])).encode(),
        max_datagram_frame_size=65535,
    )
    cfg.certificate = x509.load_der_x509_certificate(der(node["cert"]))
    cfg.private_key = load_der_private_key(der(node["key"]), None)
    async with connect(
        host, int(port_number), configuration=cfg, create_protocol=Peer
    ) as peer:
        assert peer.alpn == "lyris/1"
        _, hello = await peer.request("hello", version=1, datagram=True)
        hello.write_eof()
        streams = await asyncio.gather(
            *(
                peer.request("tcp", target=dict(host=IP, port=tcp), hops=0)
                for _ in range(3)
            )
        )
        channel = secrets.randbits(63) | (1 << 63)
        _, lifetime = await peer.request(
            "udp", target=dict(host=IP, port=udp), hops=0, id=channel
        )
        payloads = [os.urandom(65537) for _ in streams]
        for (_, writer), payload in zip(streams, payloads):
            writer.write(payload)
            writer.write_eof()

        # Deliberately withhold source slot 0. Send parity before slot 1,
        # then a duplicate and the late source. Only two echoes are valid.
        messages = [struct.pack("!Q", channel) + os.urandom(320) for _ in range(2)]
        bodies = [
            struct.pack("!QBBH", i, 0, 1, len(m)) + m for i, m in enumerate(messages, 1)
        ]
        # k=2, p=1. The published repair row is [3, 2] over GF(256).
        parity = bytes(a ^ double(a ^ b) for a, b in zip(*bodies))
        prefix = struct.pack("!QBB", 1, 2, 1)
        repair = b"\x02" + prefix + b"\x02" + parity
        second = b"\x01" + prefix + b"\x01" + bodies[1]
        peer.send(repair)
        peer.send(second)
        received = []
        for _ in messages:
            frame = await peer.inbox.get()
            # Test server explicitly uses the power-saving (plain) encoder.
            kind, seq, index, count, size = struct.unpack("!BQBBH", frame[:13])
            assert (
                kind == index == 0
                and seq > 0
                and count == 1
                and len(frame) == size + 13
            )
            received.append(frame[13:])
        assert sorted(received) == sorted(messages)
        peer.send(second)
        peer.send(b"\x01" + prefix + b"\x00" + bodies[0])
        for (reader, _), payload in zip(streams, payloads):
            assert await reader.readexactly(len(payload)) == payload
            assert await reader.read(1) == b""
        _, check = await peer.request("hello", version=1, datagram=True)
        check.write_eof()
        await asyncio.sleep(0.25)
        assert peer.inbox.empty()
        lifetime.write_eof()


def run():
    with contextlib.ExitStack() as stack:
        root = Path(
            stack.enter_context(tempfile.TemporaryDirectory(prefix="lyris-quic-"))
        )
        tcp = stack.enter_context(socket.socket())
        tcp.bind((IP, 0))
        tcp.listen()
        udp = stack.enter_context(socket.socket(socket.AF_INET, socket.SOCK_DGRAM))
        udp.bind((IP, 0))
        thread(fixture, tcp)
        thread(udp_fixture, udp, [], False)
        directory = root / "authority"
        listener = port()
        address = f"{IP}:{listener}"
        cli(
            "init",
            "--dir",
            directory,
            "--listen",
            address,
            "--addr",
            address,
            "--server-name",
            "quic.test",
            "--allow-private",
        )
        cli("users", "add", "peer", "--dir", directory)
        profile = load(directory / "peer.json")
        server = load(directory / "server.json")
        server["preset"] = "power_saving"
        save(directory / "server.json", server)
        proc = launch(directory, "server", "server.json")
        stack.callback(stop, proc)
        wait(proc, listener)
        asyncio.run(
            asyncio.wait_for(
                validate(
                    profile["nodes"][0], tcp.getsockname()[1], udp.getsockname()[1]
                ),
                20,
            )
        )
    print(
        "PASS independent QUIC mTLS, three streams, FIN, UDP, erasure repair and late duplicates"
    )


if __name__ == "__main__":
    run()
