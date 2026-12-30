"""Independent TLS 1.3 Lyris/1 client. No Rust code or network dependency."""

import base64
import json
import os
import socket
import ssl
import struct


def der(field):
    return base64.urlsafe_b64decode(field + "=" * (-len(field) % 4))


def write_packet(conn, data):
    conn.sendall(struct.pack(">I", len(data)) + data)


def write_json(conn, body):
    write_packet(conn, json.dumps(body, separators=(",", ":")).encode())


def exact(conn, count):
    data = bytearray()
    while len(data) < count:
        chunk = conn.recv(count - len(data))
        if not chunk:
            raise EOFError
        data.extend(chunk)
    return bytes(data)


def packet(conn):
    (length,) = struct.unpack(">I", exact(conn, 4))
    assert length <= 65535
    return exact(conn, length)


def verify(tmp, node, tcp, udp):
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    ctx.minimum_version = ssl.TLSVersion.TLSv1_3
    ctx.load_verify_locations(cadata=der(node["ca"]))
    bundle = tmp / "client.pem"
    with open(
        bundle, "xb", opener=lambda file, flags: os.open(file, flags, 0o600)
    ) as f:
        f.write(ssl.DER_cert_to_PEM_cert(der(node["cert"])).encode())
        f.write(b"-----BEGIN PRIVATE KEY-----\n")
        f.write(base64.encodebytes(der(node["key"])))
        f.write(b"-----END PRIVATE KEY-----\n")
    ctx.load_cert_chain(bundle)
    ctx.set_alpn_protocols(["lyris/1"])
    host, port = node["addr"].rsplit(":", 1)

    def connect():
        conn = ctx.wrap_socket(
            socket.create_connection((host, int(port)), 10),
            server_hostname=node["server_name"],
        )
        assert conn.selected_alpn_protocol() == "lyris/1"
        write_json(conn, dict(op="hello", version=1, datagram=False))
        assert json.loads(packet(conn))["code"] == 0
        return conn

    for op, dest in [("tcp", tcp), ("udp", udp)]:
        with connect() as conn:
            body = dict(op=op, target=dict(host="127.0.0.1", port=dest), hops=0)
            if op == "udp":
                body.update(id=42)
            write_json(conn, body)
            assert json.loads(packet(conn))["code"] == 0
            data = os.urandom(1024)
            if op == "tcp":
                conn.sendall(data)
                assert exact(conn, len(data)) == data
            else:
                write_packet(conn, data)
                assert packet(conn) == data
    with connect() as conn:
        write_json(conn, dict(op="dns", hops=8))
        assert json.loads(packet(conn))["code"] == 2
    for malformed in [b"\xff" * 4, b"\0\0\0\x01{", b"\0\0\0\x02{}"]:
        with connect() as conn:
            conn.sendall(malformed)
            try:
                assert not conn.recv(1)
            except (ssl.SSLError, ConnectionResetError):
                pass
