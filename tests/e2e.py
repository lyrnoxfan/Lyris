"""Process-level tests. All DNS and traffic terminate on loopback, secrets die with the tempdir."""
import base64
import concurrent.futures
import contextlib
import json
import os
from pathlib import Path
import secrets
import signal
import socket
import ssl
import struct
import subprocess
import tempfile
import threading
import time

BIN = str(Path(os.getenv("LYRIS_BIN", "target/debug/lyris")).resolve())
IP = "127.0.0.1"
HOST = "echo.test"
PROCS = []


def cli(*args, cwd=None, data=None, ok=True):
    p = subprocess.run([BIN, *args], cwd=cwd, input=data, text=True,
                       capture_output=True, timeout=25)
    if ok != (p.returncode == 0):
        raise RuntimeError(f"{args[0]} code {p.returncode} {p.stderr}")
    return p.stdout


def launch(folder, *args):
    p = subprocess.Popen([BIN, *args], cwd=folder, stdout=subprocess.DEVNULL)
    PROCS.append(p)
    return p


def stop(p):
    if p.poll() is None:
        p.terminate()
        try:
            p.wait(6)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()
            raise


def port():
    with socket.socket() as s:
        s.bind((IP, 0))
        return s.getsockname()[1]


def wait(p, address):
    end = time.monotonic() + 15
    while time.monotonic() < end:
        assert p.poll() is None, f"process exited: {p.returncode}"
        try:
            socket.create_connection((IP, address), timeout=1).close()
            return
        except OSError:
            time.sleep(0.06)
    raise TimeoutError("listen")


def save(path, obj):
    path.write_text(json.dumps(obj), encoding="utf-8")
    os.chmod(path, 0o600)


def load(path):
    return json.loads(path.read_text())


def read(s, n):
    result = b""
    while len(result) < n:
        chunk = s.recv(n-len(result))
        if not chunk:
            raise EOFError("connection closed before expected response")
        result += chunk
    return result


def addr(target, dest):
    try:
        ip = socket.inet_pton(socket.AF_INET, target)
        raw = b"\1"+ip
    except OSError:
        raw = (b"\4"+socket.inet_pton(socket.AF_INET6, target) if ":" in target
               else b"\3"+bytes([len(target)])+target.encode("ascii"))
    return raw + struct.pack("!H", dest)


def socks(proxy, dest, host=IP, cmd=1, denied=False):
    s = socket.create_connection((IP, proxy), timeout=26)
    s.sendall(b"\5\1\0")
    assert read(s, 2) == b"\5\0"
    s.sendall(bytes([5, cmd, 0])+addr(host, dest))
    status = read(s, 10)
    assert (status[1] != 0) == denied, (status, host, dest)
    return s, int.from_bytes(status[8:], "big")


def tcp(proxy, dest, host=IP, size=8193):
    with socks(proxy, dest, host)[0] as s:
        data = secrets.token_bytes(size)
        s.sendall(data)
        assert read(s, size) == data
        s.shutdown(socket.SHUT_WR)
        assert s.recv(1) == b""


def udp(proxy, dest, sizes=(24, 1024, 4096, 6000)):
    control, relay = socks(proxy, 0, cmd=3)
    with control, socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        s.settimeout(4)
        for size in sizes:
            body = b"\0\0\0"+addr(IP, dest)+secrets.token_bytes(size)
            s.sendto(body, (IP, relay))
            assert s.recv(65535) == body


def dns(proxy, tcp_mode=False):
    query = (secrets.token_bytes(2)+bytes.fromhex("01000001000000000000")
             + b"\4echo\4test\0\0\1\0\1")
    if tcp_mode:
        with socket.create_connection((IP, proxy), timeout=12) as s:
            s.sendall(struct.pack("!H", len(query))+query)
            data = read(s, int.from_bytes(read(s, 2), "big"))
    else:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
            s.settimeout(12)
            s.sendto(query, (IP, proxy))
            data = s.recv(4096)
    assert data[:2] == query[:2] and data[3] & 15 == 0 and data[7] == 1, data[:12]
    return socket.inet_ntoa(data[-4:])


def thread(fn, *args):
    threading.Thread(target=fn, args=args, daemon=True).start()


def fixture(sock, ctx=None):
    def handler(c):
        try:
            with (ctx.wrap_socket(c, server_side=True) if ctx else c) as conn:
                while data := conn.recv(32768):
                    conn.sendall(data)
        except OSError:
            c.close()

    while True:
        try:
            c, _ = sock.accept()
            thread(handler, c)
        except OSError:
            return


def udp_fixture(sock, counts, is_dns):
    while True:
        try:
            data, address = sock.recvfrom(65535)
            if is_dns:
                counts.append(1)
                end = data.index(b"\0",12)+5
                # Authoritative A record for the reserved .test zone.
                is_a = data[end-4:end-2] == b"\0\1"
                data = (data[:2]+bytes.fromhex("81800001")+struct.pack("!HHH",int(is_a),0,0)
                        + data[12:end]+(bytes.fromhex("c00c000100010000001e00047f000001") if is_a else b""))
            sock.sendto(data, address)
        except OSError:
            return


def run(tmp, stack):
    def bind(kind, host=IP):
        s = stack.enter_context(socket.socket(socket.AF_INET6 if ":" in host else socket.AF_INET, kind))
        s.bind((host, 0))
        if kind == socket.SOCK_STREAM:
            s.listen()
        return s, s.getsockname()[1]
    echoed, tcp_port = bind(socket.SOCK_STREAM)
    echoed6, v6port = bind(socket.SOCK_STREAM,"::1")
    thread(fixture, echoed)
    thread(fixture, echoed6)
    counts = []
    udp_echo, udp_port = bind(socket.SOCK_DGRAM)
    resolver, dns_port = bind(socket.SOCK_DGRAM)
    thread(udp_fixture, udp_echo, counts, False)
    thread(udp_fixture, resolver, counts, True)
    subprocess.run(["openssl","req","-x509","-newkey","ec","-pkeyopt","ec_paramgen_curve:P-256",
                    "-nodes","-days","1","-subj","/CN=echo.test","-addext","subjectAltName=DNS:echo.test",
                    "-keyout","test.key","-out","test.crt"],cwd=tmp,check=True,stderr=subprocess.DEVNULL)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(tmp/"test.crt",tmp/"test.key")
    secure, tls_port = bind(socket.SOCK_STREAM)
    thread(fixture, secure, context)
    trust = ssl.create_default_context(cafile=tmp/"test.crt")
    def create(name, next_node=None, private=True):
        folder = tmp/name
        p = port()
        endpoint = f"{IP}:{p}"
        cli("init","--dir",folder,"--listen",endpoint,"--addr",endpoint,
            "--server-name",name+".test",*(["--allow-private"] if private else []))
        cli("users","add","test","--dir",folder)
        c = load(folder/"server.json")
        c["dns"] = {"servers":[{"tag":"auth","address":f"udp://{IP}:{dns_port}"}]}
        if next_node:
            c["next"] = next_node
        save(folder/"server.json",c)
        return folder,p,load(folder/"test.json")["nodes"][0]
    leaf,lp,exit_node=create("exit")
    relay,rp,node=create("relay",exit_node)
    protected,sp,safe=create("safe",private=False)
    invite=cli("users","invite","guest","--dir",leaf).strip()
    end=launch(leaf,"server","server.json")
    mid=launch(relay,"server","server.json")
    closed=launch(protected,"server","server.json")
    for p,pt in [(end,lp),(mid,rp),(closed,sp)]:
        wait(p,pt)
    registered=json.loads(cli("enroll","-",data=invite))
    assert registered["name"]=="guest"
    cli("enroll","-",data=invite,ok=False)
    cli("probe","-",data=json.dumps(registered))
    bad={**node,"cert":exit_node["cert"],"key":exit_node["key"]}
    cli("probe","-",data=json.dumps(bad),ok=False)
    cli("probe","-",data=json.dumps({**node,"server_name":"wrong.test"}),ok=False)
    print("PASS enrollment, replay rejection, mTLS wrong issuer & name",flush=True)
    client_port, local_dns = port(),port()
    cfg={"listen":f"{IP}:{client_port}","dns_listen":f"{IP}:{local_dns}",
         "mode":"rules","nodes":[node],"rules":[{"suffix":"blocked.test","outbound":"block"}]}
    profile=tmp/"client.json"
    save(profile,cfg)
    cli("check",profile)
    client=launch(tmp,"client",profile)
    wait(client,client_port)
    def reload_cfg(o):
        save(profile,o)
        cli("reload","control.sock",cwd=tmp)
    tcp(client_port,tcp_port,size=262144)
    tcp(client_port,v6port,"::1")
    udp(client_port,udp_port)
    assert dns(local_dns)==IP
    assert dns(local_dns,True)==IP and counts
    tcp(client_port,tcp_port,HOST)
    socks(client_port,tcp_port,"x.blocked.test",denied=True)[0].close()
    assert json.loads(cli("route",profile,"a.blocked.test","443","tcp"))["outbound"]=="block"
    print("PASS two-hop TCP, UDP fragmentation, IPv6, DNS over both listeners, routing",flush=True)
    with socket.create_connection((IP,client_port),timeout=10) as c:
        early=secrets.token_bytes(300)
        c.sendall(f"CONNECT {IP}:{tcp_port} HTTP/1.1\r\nHost: test\r\n\r\n".encode()+early)
        line=b""
        while not line.endswith(b"\r\n\r\n"):
            line+=read(c,1)
        assert line.startswith(b"HTTP/1.1 200") and read(c,len(early))==early
    fake_cfg={**cfg,"dns":{"servers":[{"tag":"exit","address":"lyris://proxy"}],"fake_ip":{}}}
    reload_cfg(fake_cfg)
    fake=dns(local_dns)
    assert fake.startswith(("198.18.","198.19.")),fake
    for _ in range(3):
        with trust.wrap_socket(socks(client_port,tls_port,fake)[0],server_hostname=HOST) as s:
            s.sendall(b"tls")
            assert read(s,3)==b"tls"
    cli("network","control.sock",cwd=tmp)
    tcp(client_port,tcp_port,fake)
    reload_cfg(fake_cfg)
    tcp(client_port,tcp_port,fake)
    socks(client_port,tcp_port,"198.19.255.248",denied=True)[0].close()
    print("PASS HTTP CONNECT early data, FakeIP cold HTTPS, lease retention across rebind/reload",flush=True)
    reload_cfg({**cfg,"nodes":[safe]})
    socks(client_port,tcp_port,denied=True)[0].close()
    reload_cfg({**cfg,"nodes":[{**node,"transport":"tcp"}]})
    tcp(client_port,tcp_port)
    udp(client_port,udp_port)
    print("PASS protected egress, TLS/TCP transport for streams and UDP",flush=True)
    reload_cfg(cfg)
    save(profile,{**cfg,"nodes":[]})
    cli("reload","control.sock",cwd=tmp,ok=False)
    with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
        list(pool.map(lambda _:tcp(client_port,tcp_port),range(16)))
    stop(mid)
    socks(client_port,tcp_port,denied=True)[0].close()
    mid=launch(relay,"server","server.json")
    wait(mid,rp)
    tcp(client_port,tcp_port)
    cli("users","revoke","guest","--dir",leaf)
    end.send_signal(signal.SIGHUP)
    time.sleep(.4)
    cli("probe","-",data=json.dumps(registered),ok=False)
    totals=json.loads(cli("status","control.sock",cwd=tmp))
    assert totals["tx"] and totals["rx"]
    cli("stop","control.sock",cwd=tmp)
    assert client.wait(6)==0
    assert not (tmp/"control.sock").exists()
    with socket.socket() as s:
        s.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1)
        s.bind((IP,client_port))
    print("PASS concurrent flows, failed reload preservation, interrupted relay, recovery, revocation, cleanup",flush=True)


if __name__=="__main__":
    with tempfile.TemporaryDirectory(prefix="lyris-",dir=os.getenv("LYRIS_TMP")) as folder, contextlib.ExitStack() as stack:
        try:
            run(Path(folder),stack)
        finally:
            for proc in reversed(PROCS):
                stop(proc)
