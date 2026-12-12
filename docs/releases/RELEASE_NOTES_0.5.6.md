# Videodrome v0.5.6

## Novedades principales

- **Plano de control completo en `mule-cli`**:
  - Control integral del daemon en local o remoto mediante perfiles guardados (`mule-cli profile`), salida estructurada `--json` y autocompletado (`completions`) para `bash`, `zsh`, `fish` y `powershell`.
  - Nuevos grupos de comandos: `system` (`sys`), `downloads` (`dl`), `search`, `media`, `subtitles` (`sub`), `indexer` (`idx`), `servers` (`srv`), `kad`, `network` (`net`), `shares`, `settings` (`cfg`), `play`, `identity` (`id`), `credits`, `friends`, `update` y llamadas directas `rpc` (HTTP y WebSocket).
- **Cockpit TUI interactivo (`mule-cli ui` / `mule-cli top`)**:
  - Nuevo panel en terminal en tiempo real con gráficas de tráfico, cola de descargas, mapa de partes, estado de red eD2K/Kad y renderizado de carátulas de la Filmoteca en terminales compatibles.
- **Resiliencia en NAS / NFS (`mule-daemon`)**:
  - Tiempo de espera acotado en la inspección de almacenamiento NAS para evitar bloqueos de telemetría cuando un montaje remoto no responde.
  - Verificación previa del montaje NFS/red al eliminar archivos o carpetas multimedia, devolviendo errores explícitos si el almacenamiento no está disponible.
- **Actualización de dependencias y documentación**:
  - Actualización de `tokio` (`1.54.1`), `clap` (`4.6.10`), `blake3` (`1.8.9`), `rust-embed` (`8.14.0`) y `rand` (`0.10.2`).
  - Manual completo de la CLI actualizado en `wiki/10-Manual-de-la-CLI.md` y nueva sección dedicada en `README.md`.
