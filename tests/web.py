"""HTTPS site + certificate-bound H2/H3 proxy using an isolated test CA."""
import concurrent.futures
import json
import os
import signal
import socket
import ssl
import subprocess
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path

from e2e import IP, cli, launch, load, port, save, stop, tcp, thread, udp, udp_fixture, wait
from client_chain import bind


def run(tmp, stack):
    service = tmp / "site"
    sp = port()
    cli("init", "--dir", service, "--listen", f"[::]:{sp}", "--addr",
        f"localhost:{sp}", "--server-name", "localhost", "--allow-private")
    cli("users", "add", "test", "--dir", service)
    cli("users", "add", "removed", "--dir", service)
    cli("users", "revoke", "removed", "--dir", service)
    ca = service / "site.pem"
    subprocess.run(["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt",
                    "ec_paramgen_curve:prime256v1", "-nodes", "-keyout", "site.key",
                    "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost",
                    "-addext", "basicConstraints=critical,CA:FALSE", "-days", "1",
                    "-out", ca], cwd=service, check=True, capture_output=True)
    os.chmod(service / "site.key", 0o600)
    page = b"<!doctype html><title>Example</title>"
    (service / "index.html").write_bytes(page)
    conf = service / "server.json"
    config = load(conf)
    config["web"] = dict(domain="localhost", chain="site.pem", private_key="site.key", index="index.html")
    save(conf, config)
    proc = launch(service, "server", "server.json")
    stack.callback(stop, proc)
    wait(proc, sp)
    context = ssl.create_default_context(cafile=str(ca))
    context.set_alpn_protocols(["http/1.1"])
    for path in ("/", "/stream", "/session", "/enroll"):
        with context.wrap_socket(socket.create_connection((IP, sp), timeout=8), server_hostname="localhost") as c:
            c.sendall(f"GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n".encode())
            response = c.makefile("rb").read()
            assert (response.endswith(page) if path == "/" else b"404 Not Found" in response)
    # Cross-check ordinary site behavior using an independent HTTP stack.
    features = subprocess.check_output(["curl", "-q", "--version"]).split()
    for flag, version in (("--http2", "2"), ("--http3-only", "3")):
        if b"HTTP" + version.encode() not in features:
            continue
        for path in ("/", "/session", "/enroll", "/stream"):
            cmd = ["curl", "-q", "--noproxy", "*", "-sS", "--max-time", "8",
                   "--cacert", str(ca), flag, "--ipv4", "-w", " %{http_version} %{http_code}"]
            if path != "/":
                cmd.extend(["-H", "Authorization: Bearer invalid", "--data", "invalid"])
            output = subprocess.check_output([*cmd, f"https://localhost:{sp}{path}"])
            assert output == (page + f" {version} 200".encode() if path == "/" else
                              f"Not Found\n {version} 404".encode()), (version, path)
        print(f"PASS independent HTTP/{version} website and unauthenticated POST", flush=True)
    profile = service / "test.json"
    grants = service / "invites"

    def link():
        return cli("node", profile, "--link-dir", grants).strip().replace("lyris://s/", "lyris://w/")
    uri = link()
    cli("enroll", "-", data=uri, ok=False)
    os.environ["LYRIS_WEB_CA"] = str(ca)
    node = json.loads(cli("enroll", "-", data=uri))
    assert node["transport"] == "h2"
    cli("enroll", "-", data=uri, ok=False)
    uri = link()
    save(conf, {**config, "registration": "off"})
    proc.send_signal(signal.SIGHUP)
    time.sleep(0.45)
    cli("enroll", "-", data=uri, ok=False)
    save(conf, config)
    proc.send_signal(signal.SIGHUP)
    time.sleep(0.45)
    cli("enroll", "-", data=uri)
    print("PASS HTTPS site, untrusted origin rejection, one-time import, registration off and reload", flush=True)
    _, stream = bind(stack, socket.SOCK_STREAM)
    packets, packet = bind(stack)
    thread(udp_fixture, packets, [], False)
    for transport in ("h2", "h3", "https"):
        cp = port()
        node.update(transport=transport)
        save(tmp / "node.json", node)
        save(tmp / "client.json", dict(listen=f"{IP}:{cp}", nodes=[node]))
        cli("probe", tmp / "node.json")
        client = launch(tmp, "client", "client.json")
        stack.callback(stop, client)
        wait(client, cp)
        with concurrent.futures.ThreadPoolExecutor(4) as pool:
            list(pool.map(lambda _: tcp(cp, stream, size=262144), range(8)))
        udp(cp, packet)
        tcp(cp, stream)
        if transport == "https":
            cli("users", "revoke", "test", "--dir", service)
            proc.send_signal(signal.SIGHUP)
            time.sleep(0.5)
            cli("probe", tmp / "node.json", ok=False)
        stop(client)
        print("PASS", transport, "authenticated session, concurrent TCP streams and UDP framing", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder, ExitStack() as resources:
        run(Path(folder), resources)
