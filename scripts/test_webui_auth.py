#!/usr/bin/env python3
"""Prueba E2E headless (Playwright) del flujo de autenticación WebUI (requiresToken).

Arranca mule-daemon en loopback en un directorio temporal, simula una sesión LAN
sin contraseña (requiresToken: true) interceptando /session-config.js en Playwright,
comprueba que un token inválido muestra error y que el auth.token válido conecta el WebSocket.
"""

from __future__ import annotations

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


def find_playwright_node_path() -> str | None:
    candidates = [
        Path.home() / ".local/share/mise/installs/npm-playwright",
    ]
    for base in candidates:
        if base.is_dir():
            for ver in sorted(base.iterdir(), reverse=True):
                nm = ver / "node_modules"
                if (nm / "playwright").is_dir():
                    return str(nm)
    return None


NODE_SCRIPT = r"""
const { chromium } = require('playwright');

(async () => {
  const baseUrl = process.env.TEST_BASE_URL;
  const validToken = process.env.TEST_VALID_TOKEN;
  const browser = await chromium.launch({ headless: true });
  const page = await browser.newPage();

  try {
    await page.route('**/session-config.js', async (route) => {
      const resp = await route.fetch();
      const body = await resp.text();
      // Simular acceso LAN sin contraseña WebUI (requiresToken: true, sin token embebido)
      const patched = body.replace(
        /window\.MULE_SESSION=.*;/,
        `window.MULE_SESSION=${JSON.stringify({
          endpoint: '/rpc',
          token: '',
          instanceId: 'test-instance',
          requiresPassword: false,
          requiresToken: true,
        })};`
      );
      await route.fulfill({
        status: 200,
        contentType: 'application/javascript; charset=utf-8',
        body: patched,
      });
    });

    await page.goto(baseUrl, { waitUntil: 'domcontentloaded' });
    await page.waitForSelector('#webui-login-modal.active, #webui-login-modal[style*="flex"], #webui-login-password', { timeout: 8000 });

    const placeholder = await page.getAttribute('#webui-login-password', 'placeholder');
    if (!placeholder || !placeholder.includes('Token de sesión')) {
      throw new Error(`Placeholder inesperado: ${placeholder}`);
    }

    // 1. Probar token inválido
    await page.fill('#webui-login-password', 'token-invalido-0000');
    await page.click('#webui-login-submit-btn');
    await page.waitForFunction(() => {
      const el = document.getElementById('webui-login-error');
      return el && el.style.display !== 'none' && el.textContent.includes('Token inválido');
    }, { timeout: 5000 });

    // 2. Probar token válido
    await page.fill('#webui-login-password', validToken);
    await page.click('#webui-login-submit-btn');
    await page.waitForFunction(() => {
      const label = document.getElementById('ws-label');
      return label && !label.textContent.includes('Requiere') && !label.textContent.includes('Conectando');
    }, { timeout: 8000 });

    const wsText = await page.textContent('#ws-label');
    console.log(`[webui-auth] OK: WebSocket autenticado (${wsText.trim()})`);
  } finally {
    await browser.close();
  }
})().catch((err) => {
  console.error('[webui-auth] ERROR:', err);
  process.exit(1);
});
"""


def main() -> int:
    node_path = find_playwright_node_path()
    if not node_path:
        print("[webui-auth] Playwright no encontrado en mise; omitido.", file=sys.stderr)
        return 1

    binary = Path("target/debug/mule-daemon")
    if not binary.is_file():
        subprocess.run(["cargo", "build", "-p", "mule-daemon"], check=True)

    workdir = Path(tempfile.mkdtemp(prefix="videodrome-webui-auth-"))
    downloads_dir = workdir / "downloads"
    downloads_dir.mkdir(parents=True, exist_ok=True)
    port = free_tcp_port()
    ed2k_port = free_tcp_port()
    kad_port = free_tcp_port()
    token = "0123456789abcdef" * 4

    env = os.environ.copy()
    env["MULE_NO_TRAY"] = "1"
    env["RUST_LOG"] = "warn"

    proc = subprocess.Popen(
        [
            str(binary),
            "--workdir", str(workdir),
            "--downloads-dir", str(downloads_dir),
            "--bind", f"127.0.0.1:{port}",
            "--ed2k-port", str(ed2k_port),
            "--kad-port", str(kad_port),
            "--auth-token", token,
        ],
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )

    try:
        base_url = f"http://127.0.0.1:{port}"
        deadline = time.monotonic() + 15.0
        ready = False
        while time.monotonic() < deadline:
            if proc.poll() is not None:
                raise RuntimeError(f"mule-daemon salió prematuramente ({proc.returncode})")
            try:
                with urllib.request.urlopen(f"{base_url}/readyz", timeout=1.0) as resp:
                    if resp.status == 200:
                        ready = True
                        break
            except (urllib.error.URLError, TimeoutError):
                time.sleep(0.25)

        if not ready:
            raise RuntimeError("Timeout esperando a /readyz")

        node_env = os.environ.copy()
        node_env["NODE_PATH"] = node_path
        node_env["TEST_BASE_URL"] = base_url
        node_env["TEST_VALID_TOKEN"] = token

        res = subprocess.run(["node", "-e", NODE_SCRIPT], env=node_env)
        return res.returncode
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
