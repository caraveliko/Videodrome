#!/usr/bin/env python3
"""Puerta automatizada de validación para clasificación de Producción (v1.0.0).

Ejecuta comprobaciones estáticas, compilación bloqueada (--locked), Clippy estricto,
pruebas unitarias y de integración sin conexión, auditoría de dependencias (cargo-deny),
detector de duplicados, higiene de código (cero unwrap/expect fuera de tests y cero
bloques catch vacíos en WebUI) y prueba opcional de resistencia (soak_test.py).
"""

from __future__ import annotations

import argparse
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

EMPTY_CATCH_RE = re.compile(r"catch\s*(?:\([^)]*\))?\s*\{\s*\}")


def run_step(title: str, cmd: list[str]) -> None:
    print(f"\n==> {title}", flush=True)
    proc = subprocess.run(cmd, cwd=ROOT)
    if proc.returncode != 0:
        raise RuntimeError(f"Falló '{title}' (código {proc.returncode})")


def check_js_hygiene() -> None:
    print("\n==> Comprobando higiene de JavaScript en web/assets/js/", flush=True)
    js_dir = ROOT / "web" / "assets" / "js"
    issues: list[str] = []
    for path in sorted(js_dir.rglob("*.js")):
        content = path.read_text(encoding="utf-8", errors="ignore")
        for match in EMPTY_CATCH_RE.finditer(content):
            line_no = content[: match.start()].count("\n") + 1
            issues.append(f"{path.relative_to(ROOT)}:{line_no}: bloque catch vacío")
    if issues:
        raise RuntimeError("Se detectaron bloques catch vacíos:\n  " + "\n  ".join(issues))
    print("OK: 0 bloques catch vacíos.", flush=True)


def check_rust_duplicates() -> None:
    print("\n==> Comprobando duplicados exactos (scripts/find_duplicates.py)", flush=True)
    proc = subprocess.run(
        [sys.executable, "scripts/find_duplicates.py"],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"find_duplicates.py falló:\n{proc.stderr}")
    print("OK: detector de duplicados ejecutado.", flush=True)


def main() -> int:
    parser = argparse.ArgumentParser(description="Puerta de producción de Videodrome")
    parser.add_argument(
        "--ci",
        action="store_true",
        help="Modo rápido para CI (omite compilación/tests ya ejecutados por pasos previos del workflow)",
    )
    parser.add_argument(
        "--with-soak",
        action="store_true",
        help="Ejecuta también scripts/soak_test.py tras compilar mule-daemon",
    )
    parser.add_argument(
        "--strict-deny",
        action="store_true",
        help="Falla si cargo-deny no está instalado localmente",
    )
    args = parser.parse_args()

    try:
        check_js_hygiene()
        check_rust_duplicates()

        if not args.ci:
            run_step(
                "cargo check (--locked --workspace --all-targets --all-features)",
                ["cargo", "check", "--locked", "--workspace", "--all-targets", "--all-features"],
            )
            run_step(
                "cargo clippy (--locked -D warnings)",
                [
                    "cargo",
                    "clippy",
                    "--locked",
                    "--workspace",
                    "--all-targets",
                    "--all-features",
                    "--",
                    "-D",
                    "warnings",
                ],
            )
            run_step(
                "cargo test (--locked --workspace --all-features --lib --tests)",
                ["cargo", "test", "--locked", "--workspace", "--all-features", "--lib", "--tests"],
            )

            if shutil.which("cargo-deny"):
                run_step("cargo deny check", ["cargo", "deny", "check"])
            elif args.strict_deny:
                raise RuntimeError("cargo-deny no está instalado y se especificó --strict-deny")
            else:
                print("\n[AVISO] cargo-deny no instalado en este entorno; omitido en local.", flush=True)

        if args.with_soak:
            run_step(
                "Soak test sin conexión (scripts/soak_test.py)",
                [sys.executable, "scripts/soak_test.py", "--duration-secs", "15"],
            )
            if (ROOT / "scripts" / "test_webui_auth.py").is_file() and (
                Path.home() / ".local/share/mise/installs/npm-playwright"
            ).is_dir():
                run_step(
                    "Prueba E2E WebUI requiresToken (scripts/test_webui_auth.py)",
                    [sys.executable, "scripts/test_webui_auth.py"],
                )

        print("\n✅ Puerta de producción superada.", flush=True)
        return 0
    except Exception as exc:
        print(f"\n❌ Puerta de producción fallida: {exc}", file=sys.stderr, flush=True)
        return 1


if __name__ == "__main__":
    sys.exit(main())
