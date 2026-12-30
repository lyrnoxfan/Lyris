#!/usr/bin/env python3
"""Linux loopback TCP benchmark through real Lyris clients and servers.

Run from the repository root. Set LYRIS_BIN to select an existing executable.
The harness only uses the Python standard library and never builds the project.
"""
import argparse
from contextlib import ExitStack, contextmanager
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import secrets
import shutil
import signal
import socket
import socketserver
import statistics
import struct
import subprocess
import sys
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
IP = "127.0.0.1"
TIMEOUT = 40
MIB = 1024 * 1024
CLOCK = time.perf_counter_ns
WARM = 5
CASES = (("direct", 0), ("quic", 1), ("tcp", 1), ("quic", 2), ("tcp", 2))


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def elapsed(start):
    return (CLOCK() - start) / 1_000_000


def pct(values, percentile):
    return sorted(values)[math.ceil(len(values) * percentile / 100) - 1]


def read_exact(sock, n):
    result = bytearray()
    while len(result) < n:
        chunk = sock.recv(n - len(result))
        if not chunk:
            raise EOFError("short TCP message")
        result.extend(chunk)
    return bytes(result)


def receive_hash(sock, size):
    digest = hashlib.sha256()
    buf = memoryview(bytearray(128 * 1024))
    while size:
        n = sock.recv_into(buf[:size])
        if not n:
            raise EOFError("short bulk payload")
        digest.update(buf[:n])
        size -= n
    return digest.digest()


class Target(socketserver.BaseRequestHandler):
    def handle(self):
        sock = self.request
        sock.settimeout(TIMEOUT)
        sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        while command := sock.recv(1):
            if command == b"P":
                sock.sendall(command + read_exact(sock, 63))
            elif command == b"U":
                sock.sendall(b"Y")
                sock.sendall(receive_hash(sock, len(self.server.payload)))
            elif command == b"D":
                sock.sendall(self.server.payload)
            else:
                raise ValueError("invalid TCP fixture command")


class Fixture(socketserver.ThreadingTCPServer):
    daemon_threads = True

    def __init__(self, payload):
        self.failed = threading.Event()
        self.payload = payload
        super().__init__((IP, 0), Target)

    def handle_error(self, request, client_address):
        self.failed.set()


def port():
    # QUIC and TLS share the server's numeric port.
    for _ in range(32):
        with socket.socket() as tcp, socket.socket(type=socket.SOCK_DGRAM) as udp:
            tcp.bind((IP, 0))
            try:
                udp.bind(tcp.getsockname())
            except OSError:
                continue
            return tcp.getsockname()[1]
    raise RuntimeError("no local TCP/UDP port available")


def cli(binary, cwd, *args):
    p = subprocess.run([binary, *args], cwd=cwd, text=True, capture_output=True,
                       timeout=TIMEOUT, stdin=subprocess.DEVNULL)
    require(p.returncode == 0, f"Lyris command {args[0]} failed with {p.returncode}")
    return p.stdout.strip()


def private_json(path, data):
    path.write_text(json.dumps(data), encoding="utf-8")
    path.chmod(0o600)


def wait_ready(p, listen_port):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        require(p.poll() is None, "Lyris process exited during startup")
        try:
            socket.create_connection((IP, listen_port), timeout=1).close()
            return
        except OSError:
            time.sleep(0.04)
    raise TimeoutError("Lyris did not start listening")


@contextmanager
def daemon(binary, folder, role, listen_port, cpu):
    args = [str(binary), role, role + ".json"]
    if cpu is not None:
        # Affinity is inherited by all threads. Avoid preexec_fn in a process
        # with a live TCP fixture thread.
        wrapper = ("import os,sys; os.sched_setaffinity(0,{int(sys.argv[1])}); "
                   "os.execv(sys.argv[2],sys.argv[2:])")
        args = [sys.executable, "-I", "-c", wrapper, str(cpu), *args]
    with (folder / "runtime.log").open("xb") as log:
        p = subprocess.Popen(args, cwd=folder, stdin=subprocess.DEVNULL,
                             stdout=subprocess.DEVNULL, stderr=log,
                             env={**os.environ, "RUST_LOG": "lyris=info"})
        try:
            wait_ready(p, listen_port)
            if cpu is not None:
                for task in Path(f"/proc/{p.pid}/task").iterdir():
                    require(os.sched_getaffinity(int(task.name)) == {cpu}, "affinity mismatch")
            yield p
            require(p.poll() is None, "Lyris exited during measurement")
        finally:
            if p.poll() is None:
                p.terminate()
                try:
                    p.wait(8)
                except subprocess.TimeoutExpired:
                    p.kill()
                    p.wait()
                    raise


def server(binary, root, stack, name, transport, cpu, next_node=None):
    listen_port = port()
    address = f"{IP}:{listen_port}"
    # Only the ephemeral exit may reach the local test target. The relay has
    # its own CA and rejects private destinations if forwarding is bypassed.
    cli(binary, root, "init", "--dir", name, "--listen", address, "--addr", address,
        "--server-name", name + ".test", *(["--allow-private"] if next_node is None else []))
    folder = root / name
    cli(binary, folder, "users", "add", "bench")
    if next_node is not None:
        config = folder / "server.json"
        private_json(config, {**json.loads(config.read_text()), "next": next_node})
    node = json.loads((folder / "bench.json").read_text())["nodes"][0]
    node["transport"] = transport
    child = stack.enter_context(daemon(binary, folder, "server", listen_port, cpu))
    return child, node


def start_path(binary, root, stack, transport, hops, cpus):
    if not hops:
        return None, {}
    procs = {}
    procs["exit"], node = server(binary, root, stack, "exit", transport, cpus["exit"])
    if hops == 2:
        procs["relay"], node = server(binary, root, stack, "relay", transport, cpus["relay"], node)
    listen_port = port()
    private_json(root / "client.json", {
        "listen": f"{IP}:{listen_port}", "mode": "proxy", "nodes": [node], "preset": "auto"
    })
    cli(binary, root, "check", "client.json")
    procs["client"] = stack.enter_context(daemon(binary, root, "client", listen_port, cpus["client"]))
    return listen_port, procs


def connect(proxy, dest):
    sock = socket.create_connection((IP, proxy or dest), timeout=TIMEOUT)
    try:
        sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        if proxy:
            sock.sendall(b"\x05\x01\x00")
            require(read_exact(sock, 2) == b"\x05\x00", "SOCKS greeting rejected")
            sock.sendall(b"\x05\x01\x00\x01" + socket.inet_aton(IP) + struct.pack("!H", dest))
            require(read_exact(sock, 10)[:4] == b"\x05\x00\x00\x01", "SOCKS CONNECT failed")
        return sock
    except BaseException:
        sock.close()
        raise


def close_write(sock):
    sock.shutdown(socket.SHUT_WR)
    require(sock.recv(1) == b"", "unexpected trailing TCP data")


def startup(proxy, dest):
    data = b"P" + secrets.token_bytes(63)
    start = CLOCK()
    with connect(proxy, dest) as sock:
        connected = elapsed(start)
        sock.sendall(data)
        first = read_exact(sock, 1)
        first_ms = elapsed(start)
        require(first + read_exact(sock, 63) == data, "first payload mismatch")
        close_write(sock)
    return {"connect_ms": connected, "first_ms": first_ms}


def ticks(pid):
    # stat fields 14 and 15 are process-wide user and kernel CPU ticks.
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return int(fields[11]) + int(fields[12])


def memory(pid):
    fields = {line.split(":")[0]: int(line.split()[1])
              for line in Path(f"/proc/{pid}/status").read_text().splitlines()
              if line.startswith(("VmRSS:", "VmHWM:"))}
    return fields["VmRSS"], fields["VmHWM"]


def transfer(sock, payload, digest, rounds, procs, cpus):
    start_ticks = {k: ticks(p.pid) for k, p in procs.items()}
    local_cpu = time.process_time_ns()
    start = CLOCK()
    up, down = [], []
    for _ in range(rounds):
        sock.sendall(b"U")
        require(read_exact(sock, 1) == b"Y", "upload handshake failed")
        begin = CLOCK()
        sock.sendall(payload)
        require(read_exact(sock, 32) == digest, "upload digest mismatch")
        up.append(elapsed(begin))
        begin = CLOCK()
        sock.sendall(b"D")
        require(receive_hash(sock, len(payload)) == digest, "download digest mismatch")
        down.append(elapsed(begin))
    duration = elapsed(start)
    driver_ms = (time.process_time_ns() - local_cpu) / 1e6
    processes = {}
    for role, p in procs.items():
        cpu_ms = 1000 * (ticks(p.pid) - start_ticks[role]) / os.sysconf("SC_CLK_TCK")
        rss, peak = memory(p.pid)
        processes[role] = {
            "affinity_cpu": cpus[role], "cpu_ms": cpu_ms, "cpu_percent": 100 * cpu_ms / duration,
            "rss_kib": rss, "peak_rss_kib": peak,
        }
    return {
        "bulk_ms": duration, "driver_cpu_ms": driver_ms, "processes": processes,
        "upload_ms": up, "download_ms": down,
        "upload_mbps": len(payload) * rounds * 8 / sum(up) / 1000,
        "download_mbps": len(payload) * rounds * 8 / sum(down) / 1000,
    }


def server_totals(p, folder):
    p.send_signal(signal.SIGUSR1)
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        for line in reversed((folder / "runtime.log").read_text().splitlines()):
            if "account totals" in line and "stats=" in line:
                try:
                    return json.JSONDecoder().raw_decode(line.split("stats=", 1)[1])[0]
                except json.JSONDecodeError:
                    break
        time.sleep(0.03)
    raise TimeoutError("no server account counters available")


def measure(binary, root, target, digest, transport, hops, cpus, rounds, pings):
    root.mkdir(mode=0o700)
    dest = target.server_address[1]
    payload = target.payload
    with ExitStack() as stack:
        proxy, procs = start_path(binary, root, stack, transport, hops, cpus)
        cold = startup(proxy, dest)
        warm = [startup(proxy, dest) for _ in range(WARM)]
        rtts = []
        with connect(proxy, dest) as sock:
            for _ in range(pings):
                probe = b"P" + secrets.token_bytes(63)
                begin = CLOCK()
                sock.sendall(probe)
                require(read_exact(sock, 64) == probe, "latency probe mismatch")
                rtts.append(elapsed(begin))
            bulk = transfer(sock, payload, digest, rounds, procs, cpus)
            close_write(sock)
        require(not target.failed.is_set(), "target observed a protocol error")
        echo = 64 * (pings + 1 + WARM)
        expected = (echo + (len(payload) + 2) * rounds, echo + (len(payload) + 33) * rounds)
        counters = {}
        for name, p in procs.items():
            stats = (json.loads(cli(binary, root, "status", "control.sock"))
                     if name == "client" else server_totals(p, root / name))
            require((stats["tx"], stats["rx"]) == expected, f"{name} traffic counters disagree")
            counters[name] = {"tx": stats["tx"], "rx": stats["rx"]}
        row = {
            "path": transport + str(hops) if hops else "direct",
            "cold": cold, "warm": warm, "rtt_ms": rtts,
            "p50_ms": pct(rtts, 50), "p95_ms": pct(rtts, 95), "p99_ms": pct(rtts, 99),
            "warm_connect_ms": statistics.median(x["connect_ms"] for x in warm),
            "warm_first_ms": statistics.median(x["first_ms"] for x in warm),
            "sha256_checked": rounds * 2, "counter_checks": counters, **bulk,
        }
    require(not (root / "control.sock").exists(), "client IPC socket survived shutdown")
    return row


def run(args):
    binary = Path(os.getenv("LYRIS_BIN", ROOT / "target/debug/lyris")).resolve(strict=True)
    allowed = sorted(os.sched_getaffinity(0))
    cpus = {"exit": allowed[-1], "relay": allowed[-2] if len(allowed) > 1 else allowed[-1], "client": None}
    if args.no_pin:
        cpus = dict.fromkeys(cpus)
    out = args.out.resolve()
    files = ("results.json", "report.md", "report.en.md")
    require(not any((out / f).exists() for f in files), "choose a new --out to retain existing results")
    payload = secrets.token_bytes(args.mib * MIB)
    digest = hashlib.sha256(payload).digest()
    temp = ROOT / "target/benchmarks"
    temp.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=temp) as work, Fixture(payload) as target:
        tmp = Path(work)
        # Pin one binary image even if a different build completes mid-run.
        exe = tmp / "lyris"
        shutil.copyfile(binary, exe)
        exe.chmod(0o700)
        with exe.open("rb") as f:
            binary_hash = hashlib.file_digest(f, "sha256").hexdigest()
        meta = {
            "binary_sha256": binary_hash, "lyris": cli(exe, tmp, "--version"),
            "binary_directory": binary.parent.name if binary.parent.name in {"debug", "release"} else "custom", "platform": platform.system(),
            "kernel": platform.release(), "arch": platform.machine(),
            "affinity": allowed, "server_pinning": not args.no_pin, "hz": os.sysconf("SC_CLK_TCK"),
            "mib": args.mib, "rounds": args.rounds, "pings": args.pings,
            "cpu_max": Path("/sys/fs/cgroup/cpu.max").read_text().strip() if Path("/sys/fs/cgroup/cpu.max").exists() else None,
        }
        thread = threading.Thread(target=target.serve_forever, args=(0.05,), daemon=True)
        thread.start()
        rows = []
        try:
            for transport, hops in CASES:
                case = tmp / (transport + str(hops))
                row = measure(exe, case, target, digest, transport, hops, cpus, args.rounds, args.pings)
                print(f"{row['path']:8} up {row['upload_mbps']:.2f} down {row['download_mbps']:.2f} Mb/s, "
                      f"{row['sha256_checked']} digests, {len(row['counter_checks'])} counter pairs", flush=True)
                rows.append(row)
        finally:
            target.shutdown()
            thread.join()
    out.mkdir(parents=True, exist_ok=True)
    (out / files[0]).write_text(json.dumps({"meta": meta, "rows": rows}, indent=2) + "\n")
    for english, filename in enumerate(files[1:]):
        (out / filename).write_text(report(meta, rows, bool(english)), encoding="utf-8")
    print(f"Verified all paths. Results in {out}", flush=True)


def report(meta, rows, english):
    names = {
        "direct": "Direct" if english else "直连",
        "quic1": "QUIC × 1", "quic2": "QUIC × 2",
        "tcp1": "TLS/TCP × 1", "tcp2": "TLS/TCP × 2",
    }
    role_names = {"client": "客户端", "relay": "中继", "exit": "出口"}
    count = sum(r["sha256_checked"] for r in rows)
    pairs = sum(len(r["counter_checks"]) for r in rows)
    title = "TCP through the complete Lyris path" if english else "Lyris 全链路 TCP 实测"
    lines = [
        f"# {title}", "",
        f"`{meta['lyris']}` · {meta['binary_directory']} · {meta['platform']} "
        f"{meta['kernel']} · {meta['arch']}",
        "", f"SHA-256 `{meta['binary_sha256']}`", "",
        (f"All {count} payload digests and {pairs} process traffic-counter pairs matched. "
         "Every connection returned the expected payload and EOF. [Raw observations](results.json)"
         if english else
         f"共校验 {count} 次负载摘要和 {pairs} 对进程流量计数，全部吻合。"
         "所有连接均收到预期负载并正常读到 EOF。[原始测量记录](results.json)"),
        "",
        ("| Path | Upload Mb/s | Download Mb/s | Cold connect ms | Cold first byte ms | Warm connect ms | Warm first byte ms | RTT P50 ms | RTT P95 ms | RTT P99 ms |"
         if english else
         "| 路径 | 上传 Mb/s | 下载 Mb/s | 冷连接 ms | 冷首字节 ms | 热连接 ms | 热首字节 ms | 往返 P50 ms | 往返 P95 ms | 往返 P99 ms |"),
        "|:--|--:|--:|--:|--:|--:|--:|--:|--:|--:|",
    ]
    for row in rows:
        values = [row["upload_mbps"], row["download_mbps"], row["cold"]["connect_ms"],
                  row["cold"]["first_ms"], row["warm_connect_ms"], row["warm_first_ms"],
                  row["p50_ms"], row["p95_ms"], row["p99_ms"]]
        lines.append("| " + names[row["path"]] + " | " + " | ".join(f"{v:.3f}" for v in values) + " |")
    lines.extend([
        "", "## Lyris process resources" if english else "## Lyris 进程资源", "",
        ("| Path | Process | Pinned CPU | CPU ms | CPU % | RSS MiB | Peak RSS MiB |"
         if english else "| 路径 | 进程 | 绑定逻辑核 | CPU ms | CPU % | 常驻 MiB | 峰值 MiB |"),
        "|:--|:--|--:|--:|--:|--:|--:|",
    ])
    for row in rows:
        for name, sample in row["processes"].items():
            cpu = sample["affinity_cpu"]
            lines.append(f"| {names[row['path']]} | {name if english else role_names[name]} | "
                         f"{cpu if cpu is not None else '—'} | {sample['cpu_ms']:.1f} | "
                         f"{sample['cpu_percent']:.2f} | {sample['rss_kib']/1024:.2f} | "
                         f"{sample['peak_rss_kib']/1024:.2f} |")
    size, rounds, n = meta["mib"], meta["rounds"], meta["pings"]
    tick = 1000 / meta["hz"]
    lines += ["", "## Method and limits" if english else "## 方法与限制", ""]
    if english:
        lines += [
            "The direct case connects to a loopback TCP fixture. Other cases use the real SOCKS5 "
            "client, optional relay and exit server. Every hop authenticates independently. Each "
            "case starts new processes with ephemeral credentials. The transport is fixed on every "
            "hop. Only the exit can connect to private destinations in this isolated run.",
            "",
            f"Cold connect covers the first TCP connect through the proxy's success response. "
            f"Cold first byte runs from the same start to the first echo byte. Warm values are medians "
            f"of {WARM} later connections. A persistent application socket then carries {n} sequential "
            "64-byte echoes. Round-trip percentiles use nearest rank. The cold sample excludes process startup.",
            "",
            f"On that same socket, {rounds} rounds each upload and download {size} MiB. Throughput divides "
            "total verified application bits by total direction-specific time. Upload includes the target's "
            "SHA-256 acknowledgment. Download includes the request and receiver hashing. Client status and "
            "each server's account report must match all traffic including test headers.",
            "",
            f"CPU uses Linux process ticks ({tick:.2f} ms per tick) over the bulk phase relative to one "
            "logical CPU. RSS is sampled after bulk transfer. Peak RSS covers process lifetime so far. "
            "The direct case has no Lyris process. CPU pinning does not reserve hardware or cap memory. "
            "The host may be shared with concurrent builds. These loopback samples do not establish WAN, "
            "VPS, Android, packet-loss or long-run performance. See results.json for per-round observations.",
        ]
    else:
        lines += [
            "直连组直接访问回环 TCP 测试服务。其余路径经过真实 SOCKS5 客户端、可选中继和出口。"
            "每组重新启动进程并生成临时凭据，每跳独立认证并显式指定相同传输协议。"
            "在本隔离测试中仅出口允许访问私有目标。",
            "",
            f"冷连接从第一次 TCP 连接开始计到代理确认成功，冷首字节从同一起点计到首个回显字节。"
            f"热连接取后续 {WARM} 次独立连接的中位数。随后在一个持久连接上顺序回显 {n} 次 64 字节消息，"
            "往返延迟取最邻近秩分位数。冷连接没有计入进程启动时间。",
            "",
            f"同一连接完成 {rounds} 轮双向传输，每轮各上传、下载 {size} MiB。"
            "吞吐量按该方向校验成功的负载总比特数除以对应传输总耗时计算。"
            "上传计入目标端的 SHA-256 确认，下载计入请求发送和接收端摘要计算。"
            "客户端状态与各跳服务端账户流量都必须精确匹配实际字节数，含测试控制头。",
            "",
            f"CPU 按大流量阶段 Linux 进程计时差值估算，每个时钟节拍 {tick:.2f} 毫秒，"
            "以一个逻辑 CPU 为 100%。常驻内存在大流量阶段结束后采样，峰值覆盖该进程已运行的时间。"
            "直连组没有 Lyris 进程。绑定逻辑核未独占硬件或限制内存。"
            "共享主机可能有并行编译干扰。回环短测不能推断广域网、VPS、手机、丢包链路或长期运行表现。"
            "逐轮数据见 results.json。",
        ]
    return "\n".join(lines) + "\n"


def terminate(_signum, _frame):
    raise SystemExit("benchmark interrupted")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=ROOT / "target/benchmarks/fullchain")
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--mib", type=int, default=8)
    parser.add_argument("--pings", type=int, default=128)
    parser.add_argument("--no-pin", action="store_true", help="Disable Linux server CPU affinity")
    options = parser.parse_args()
    if not (1 <= options.rounds <= 50 and 1 <= options.mib <= 128 and 1 <= options.pings <= 5000):
        parser.error("use 1..50 rounds, 1..128 MiB and 1..5000 pings")
    os.umask(0o077)
    signal.signal(signal.SIGTERM, terminate)
    run(options)
