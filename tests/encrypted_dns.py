#!/usr/bin/env python3
"""Offline process-level DoH/DoT tests. Requires Python 3.10+, OpenSSL and lyris."""

import concurrent.futures
import contextlib
import http.client
import json
import os
from pathlib import Path
import select
import socket
import ssl
import struct
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[1]
BINARY = Path(os.environ.get("LYRIS_BIN", ROOT / "target/debug/lyris")).resolve()
IP = "127.0.0.1"
NAME = "resolver.invalid"
BAD_NAME = "wrong.invalid"
MIME = "application/dns-message"
QUESTION = b"\x01q\x04test\x00\x00\x01\x00\x01"


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def issue(path):
    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=path, check=True, timeout=12,
                       stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)

    generate = ("-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes")
    openssl("req", "-new", "-x509", *generate, "-subj", "/CN=Lyris test DNS CA",
            "-addext", "basicConstraints=critical,CA:TRUE,pathlen:0",
            "-addext", "keyUsage=critical,keyCertSign,cRLSign",
            "-keyout", "ca.key", "-out", "ca.pem", "-days", "1")
    openssl("req", "-new", *generate, "-subj", f"/CN={NAME}", "-keyout",
            "server.key", "-out", "server.csr")
    (path / "leaf.cnf").write_text(
        f"subjectAltName=DNS:{NAME}\nbasicConstraints=critical,CA:FALSE\n"
        "keyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\n",
        encoding="ascii")
    openssl("x509", "-req", "-in", "server.csr", "-CA", "ca.pem", "-CAkey",
            "ca.key", "-CAcreateserial", "-extfile", "leaf.cnf", "-out",
            "server.pem", "-days", "1")


def invoke(path, command, servers, ok):
    names = [s["tag"] for s in servers]
    cfg = {"mode": "direct", "dns": {"strategy": "ipv4_only", "timeout_ms": 3000,
           "servers": servers, "default": names}}
    args = [BINARY, command, "-"]
    if command == "dns":
        args.append("q.test")
    # If the HTTPS transport starts inheriting environment proxy settings, the
    # successful cases will fail even on a machine without proxy configuration.
    env = os.environ.copy()
    with socket.socket() as proxy:
        proxy.bind((IP, 0))
        proxy.listen(2)
        proxy_url = f"http://{IP}:{proxy.getsockname()[1]}"
        for key in ("https_proxy", "all_proxy", "http_proxy", "no_proxy"):
            value = "" if key == "no_proxy" else proxy_url
            env[key.upper()] = env[key] = value
        result = subprocess.run(args, input=json.dumps(cfg), text=True, cwd=path,
                                capture_output=True, env=env, timeout=12)
        require(not select.select([proxy], [], [], 0)[0], "used environment proxy")
    require(result.returncode == (0 if ok else 1),
            f"unexpected {command} exit code {result.returncode}")
    if command == "dns" and ok:
        output = json.loads(result.stdout)
        require(output["route"]["servers"] == names, "wrong DNS path in diagnostics")
        return output["answers"]
    return None


def answer(request, addr, fault):
    require(len(request) >= 12 and request[4:6] == b"\0\1", "expected one question")
    require(request[12:12 + len(QUESTION)] == QUESTION, "unexpected DNS question")
    ident = int.from_bytes(request[:2], "big") ^ int(fault == "bad_id")
    return (struct.pack("!6H", ident, 0x8180, 1, 1, 0, 0) + QUESTION
            + struct.pack("!HHHIH", 0xC00C, 1, 1, 60, 4) + socket.inet_aton(addr))


def serve(listener, context, protocol, fault, addr):
    conn, _ = listener.accept()
    with conn:
        conn.settimeout(6)
        try:
            session = context.wrap_socket(conn, server_side=True)
        except ssl.SSLError:
            if fault in ("bad_name", "unknown_ca"):
                return
            raise
        with session, session.makefile("rb") as stream:
            require(session.version() == "TLSv1.3", "expected TLS 1.3")
            require(fault not in ("bad_name", "unknown_ca"), "unverified peer accepted")
            if protocol == "tls":
                size = int.from_bytes(stream.read(2), "big")
                payload = answer(stream.read(size), addr, fault)
                session.sendall(len(payload).to_bytes(2, "big") + payload)
                return
            require(stream.readline(256) == b"POST /dns-query HTTP/1.1\r\n",
                    "unexpected DoH method or path")
            headers = http.client.parse_headers(stream)
            require(headers["Host"] == f"{NAME}:{listener.getsockname()[1]}",
                    "bootstrap IP replaced the hostname")
            require(headers["Content-Type"] == headers["Accept"] == MIME, "DoH headers")
            length = int(headers["Content-Length"])
            require(12 <= length <= 65535, "bad DoH request length")
            payload = answer(stream.read(length), addr, fault)
            response = ("307 Temporary Redirect\r\nLocation: /trap"
                        if fault == "redirect" else "200 OK")
            content = "text/plain" if fault == "bad_mime" else MIME
            header = (f"HTTP/1.1 {response}\r\nContent-Type: {content}\r\n"
                      f"Content-Length: {len(payload)}\r\nConnection: close\r\n\r\n")
            session.sendall(header.encode("ascii") + payload)


def exercise(path, endpoints):
    attempts, expected, servers, listeners, jobs = [], [], [], [], []
    success = None
    with contextlib.ExitStack() as stack:
        pool = stack.enter_context(concurrent.futures.ThreadPoolExecutor(max_workers=2))
        for index, (protocol, fault) in enumerate(endpoints):
            require(success is None, "invalid fixture order")
            listener = stack.enter_context(socket.socket())
            listener.bind((IP, 0))
            listener.listen(4)
            listener.settimeout(8)
            listeners.append(listener)
            context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            context.minimum_version = ssl.TLSVersion.TLSv1_3
            context.load_cert_chain(path / "server.pem", path / "server.key")
            # A TLS 1.3 HelloRetryRequest may cause another ClientHello on
            # the same socket. The SNI must remain unchanged on every flight.
            def record_sni(sock, name, ctx, i=index):
                event = (i, name)
                if not attempts or attempts[-1] != event:
                    attempts.append(event)

            context.set_servername_callback(record_sni)
            host = BAD_NAME if fault == "bad_name" else NAME
            expected.append((index, host))
            resource = "/dns-query" if protocol == "https" else ""
            url = f"{protocol}://{host}:{listener.getsockname()[1]}{resource}"
            cfg = {"tag": f"up{index}", "address": url, "bootstrap": IP}
            if fault != "unknown_ca":
                cfg["ca_pem"] = (path / "ca.pem").read_text(encoding="ascii")
            servers.append(cfg)
            addr = f"192.0.2.{index + 1}"
            if not fault:
                success = [addr]
            jobs.append(pool.submit(serve, listener, context, protocol, fault, addr))
        actual = invoke(path, "dns", servers, success is not None)
        for job in jobs:
            job.result(timeout=9)
        require(actual == success, "incorrect address selected after failover")
        require(attempts == expected, f"unexpected SNI or retry order {attempts} != {expected}")
        require(not select.select(listeners, [], [], 0)[0], "unexpected retry or redirect")


def run(path):
    issue(path)
    cases = 0
    for protocol in ("tls", "https"):
        suffix = "/dns-query" if protocol == "https" else ""
        invoke(path, "check", [{"tag": "x", "address": f"{protocol}://{NAME}{suffix}"}],
               False)
        invoke(path, "check", [{"tag": "x", "address": f"{protocol}://{IP}{suffix}",
                               "bootstrap": "127.0.0.2"}], False)
        cases += 2
        for fault in ("", "bad_name", "unknown_ca"):
            exercise(path, [(protocol, fault)])
            cases += 1
    for endpoints in [
        [("https", "redirect")],
        [("tls", "bad_id"), ("https", "")],
        [("https", "bad_mime"), ("tls", "")],
        [("https", "bad_name"), ("tls", "")],
        [("tls", "unknown_ca"), ("https", "bad_name")],
    ]:
        exercise(path, endpoints)
        cases += 1
    print(f"PASS {cases} CLI DNS cases covering TLS 1.3, bootstrap, SNI, CA, "
          "hostname, redirect, MIME, response ID and ordered DoT/DoH failover")


if __name__ == "__main__":
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="lyris-dns-") as directory:
        run(Path(directory))
