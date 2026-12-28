# Videodrome v0.6.5

## Novedades principales

- **Endurecimiento de seguridad del plano de control y permisos (`mule-daemon`, `web`, `scripts`)**:
  - Autenticación obligatoria (`Bearer` / `?token=` o contraseña WebUI) para cualquier cliente fuera de loopback: `/session-config.js` y `POST /api/auth/login` dejan de entregar `auth_token` en LAN cuando no hay contraseña configurada (`requiresToken: true`).
  - Flujo completo de autenticación por token en la WebUI (`01_client_and_telemetry.js`, `09_spotlight_and_mcp.js`) y eliminación de bloques `catch` silenciosos en `03_inspector_servers_kad.js`.
  - Soporte configurable de dominios tras proxy inverso mediante `MULE_ALLOWED_HOSTS` en `DaemonConfig` (`allowed_hosts`).
  - Creación atómica con permisos `0o600` en Unix para `session.json.tmp` y `auth.token.tmp`, y `UMask=0077` en `scripts/mule-daemon.service`.
- **Observabilidad y resiliencia SQLite (`mule-core`, `mule-daemon`, `Dockerfile`)**:
  - Nuevos endpoints `/readyz` (integrado en el `HEALTHCHECK` de `Dockerfile`) y `/metrics` en formato Prometheus/OpenMetrics (protegido con `Bearer` fuera de loopback).
  - Comprobación automática `PRAGMA quick_check(1)` al abrir bases de datos existentes, versionado de esquema con `PRAGMA user_version` (`CURRENT_SCHEMA_VERSION = 1`) y respaldo automático `.pre-v1.bak` antes de migrar `mule.db`.
  - Volcado explícito de búferes de `PartFile` al sistema operativo antes de registrar rangos recibidos en SQLite.
- **Descargas completadas, compartidos y resiliencia RPC (desde `v0.6.1`, `mule-core`, `mule-daemon`, `web`)**:
  - Las descargas completadas permanecen visibles en **Descargas** tras organizarse hasta que el usuario las limpia manualmente.
  - Sincronización automática de `shared_files.file_path` al organizar archivos, comprobaciones de disco desacopladas mediante `spawn_blocking` y re-escaneo de `Movies/` y `Series/` en `shares.rescan`.
  - Tiempo de espera por defecto (`15000 ms`) en `MuleClient.call` y botón **Reintentar** en el Calendario de estrenos.
- **Cadena de suministro, CI/CD y automatización de pruebas (`.github/workflows`, `deny.toml`, `fuzz/`, `scripts/`)**:
  - `cargo deny check` bloqueante y compilación `--locked` en `ci.yml`, `docker.yml` y `Dockerfile`; análisis `javascript-typescript` en `codeql.yml` y escaneo Trivy (`aquasecurity/trivy-action@v0.36.0`) en `docker.yml`.
  - Actualización de `deny.toml` al esquema v2 y parcheo de dependencias en `Cargo.lock` (`url 2.5.9`, `quinn-proto 0.11.19`, `quinn-udp 0.5.16`, `rustls-webpki 0.103.17`, `webpki-roots 1.0.12`, `serde 1.0.230`, `serde_json 1.0.157`).
  - Nuevos objetivos `cargo-fuzz` (`fuzz_ed2k_frame`, `fuzz_kad_packet`, `fuzz_part_met`, `fuzz_ed2k_link`, `fuzz_nodes_dat`), *soak test* sin conexión (`scripts/soak_test.py`), prueba E2E Playwright (`scripts/test_webui_auth.py`) y puerta unificada (`scripts/verify_production.py`).
