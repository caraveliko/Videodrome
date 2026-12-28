#!/usr/bin/env python3
"""Prueba de resistencia (soak test) sin conexión para mule-daemon.

Arranca mule-daemon en un directorio temporal aislado en loopback, consulta
periódicamente /health, /readyz y /api/rpc, y supervisa la estabilidad de
memoria RSS, descriptores de archivo y latencia p95.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path


def free_tcp_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def read_proc_rss_kib(pid: int) -> int | None:
    status_path = Path(f"/proc/{pid}/status")
    if not status_path.is_file():
        return None
    for line in status_path.read_text(encoding="utf-8", errors="ignore").splitlines():
        if line.startswith("VmRSS:"):
            parts = line.split()
            if len(parts) >= 2 and parts[1].isdigit():
                return int(parts[1])
    return None


def count_proc_fds(pid: int) -> int | None:
    fd_dir = Path(f"/proc/{pid}/fd")
    if not fd_dir.is_dir():
        return None
    try:
        return len(list(fd_dir.iterdir()))
    except OSError:
        return None


def http_get_json(url: str, timeout: float = 3.0) -> tuple[int, dict]:
    req = urllib.request.Request(url, method="GET")
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return resp.status, json.loads(resp.read().decode("utf-8"))


def http_post_rpc(url: str, token: str, method: str, req_id: int) -> tuple[float, dict]:
    body = json.dumps({"jsonrpc": "2.0", "id": req_id, "method": method, "params": {}}).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=body,
        method="POST",
        headers={
            "Content-Type": "application/json",
            "Authorization": f"Bearer {token}",
        },
    )
    t0 = time.monotonic()
    with urllib.request.urlopen(req, timeout=5.0) as resp:
        elapsed_ms = (time.monotonic() - t0) * 1000.0
        return elapsed_ms, json.loads(resp.read().decode("utf-8"))


def main() -> int:
    parser = argparse.ArgumentParser(description="Soak test sin conexión para mule-daemon")
    parser.add_argument("--binary", default="target/debug/mule-daemon", help="Ruta al binario mule-daemon")
    parser.add_argument("--duration-secs", type=int, default=20, help="Duración de la prueba en segundos")
    parser.add_argument("--interval-secs", type=float, default=1.0, help="Intervalo de sondeo en segundos")
    parser.add_argument("--max-rss-growth-kib", type=int, default=65536, help="Crecimiento máximo tolerado de RSS (KiB)")
    parser.add_argument("--max-p95-ms", type=float, default=250.0, help="Latencia p95 máxima tolerada en RPC (ms)")
    args = parser.parse_args()

    binary = Path(args.binary)
    if not binary.is_file():
        print(f"[soak] Compilando {binary}...", flush=True)
        subprocess.run(["cargo", "build", "-p", "mule-daemon"], check=True)

    workdir = Path(tempfile.mkdtemp(prefix="videodrome-soak-"))
    downloads_dir = workdir / "downloads"
    downloads_dir.mkdir(parents=True, exist_ok=True)
    port = free_tcp_port()
    ed2k_port = free_tcp_port()
    kad_port = free_tcp_port()
    token = "0123456789abcdef" * 4

    env = os.environ.copy()
    env["MULE_NO_TRAY"] = "1"
    env["RUST_LOG"] = "warn"

    cmd = [
        str(binary),
        "--workdir", str(workdir),
        "--downloads-dir", str(downloads_dir),
        "--bind", f"127.0.0.1:{port}",
        "--ed2k-port", str(ed2k_port),
        "--kad-port", str(kad_port),
        "--auth-token", token,
    ]
    proc = subprocess.Popen(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    latencies: list[float] = []
    rss_samples: list[int] = []
    fd_samples: list[int] = []

    try:
        base_url = f"http://127.0.0.1:{port}"
        deadline_ready = time.monotonic() + 15.0
        ready = False
        while time.monotonic() < deadline_ready:
            if proc.poll() is not None:
                raise RuntimeError(f"mule-daemon salió prematuramente con código {proc.returncode}")
            try:
                status, payload = http_get_json(f"{base_url}/readyz", timeout=1.0)
                if status == 200 and payload.get("status") == "ready":
                    ready = True
                    break
            except (urllib.error.URLError, TimeoutError):
                time.sleep(0.25)

        if not ready:
            raise RuntimeError("Timeout esperando a /readyz")

        end_time = time.monotonic() + args.duration_secs
        req_id = 1
        while time.monotonic() < end_time:
            if proc.poll() is not None:
                raise RuntimeError(f"mule-daemon cayó durante el soak test (código {proc.returncode})")

            status_h, _ = http_get_json(f"{base_url}/health")
            status_r, _ = http_get_json(f"{base_url}/readyz")
            if status_h != 200 or status_r != 200:
                raise RuntimeError(f"Estado HTTP inesperado: /health={status_h}, /readyz={status_r}")

            metrics_req = urllib.request.Request(
                f"{base_url}/metrics",
                method="GET",
                headers={"Authorization": f"Bearer {token}"},
            )
            with urllib.request.urlopen(metrics_req, timeout=3.0) as m_resp:
                if m_resp.status != 200:
                    raise RuntimeError(f"Estado inesperado en /metrics: {m_resp.status}")
                metrics_text = m_resp.read().decode("utf-8")
                if "videodrome_info" not in metrics_text:
                    raise RuntimeError("Falta la métrica videodrome_info en /metrics")

            for method in ("system.status", "downloads.list"):
                lat_ms, rpc_resp = http_post_rpc(f"{base_url}/api/rpc", token, method, req_id)
                req_id += 1
                if "error" in rpc_resp:
                    raise RuntimeError(f"Error RPC en {method}: {rpc_resp['error']}")
                latencies.append(lat_ms)

            rss = read_proc_rss_kib(proc.pid)
            if rss is not None:
                rss_samples.append(rss)
            fds = count_proc_fds(proc.pid)
            if fds is not None:
                fd_samples.append(fds)

            time.sleep(args.interval_secs)

        latencies.sort()
        p95 = latencies[int(0.95 * (len(latencies) - 1))] if latencies else 0.0
        rss_growth = (max(rss_samples) - rss_samples[0]) if len(rss_samples) >= 2 else 0
        max_fds = max(fd_samples) if fd_samples else 0

        print(
            f"[soak] OK: {len(latencies)} RPCs, p95={p95:.2f} ms, "
            f"RSS_growth={rss_growth} KiB, max_FDs={max_fds}"
        )
        if rss_growth > args.max_rss_growth_kib:
            raise RuntimeError(f"Crecimiento de RSS excesivo: {rss_growth} > {args.max_rss_growth_kib} KiB")
        if p95 > args.max_p95_ms:
            raise RuntimeError(f"Latencia p95 excesiva: {p95:.2f} > {args.max_p95_ms:.2f} ms")
        return 0
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=5)
        shutil.rmtree(workdir, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
