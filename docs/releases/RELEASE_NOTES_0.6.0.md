# Videodrome v0.6.0

## Novedades principales

- **Fichas de películas resilientes con respaldo múltiple y retratos (`mule-daemon`, `web`)**:
  - Respaldo automático con **Cinemeta** cuando `api.radarr.video` no responde o agota el tiempo de espera (3 s), ampliando el presupuesto RPC a 10 s y evitando cachear fichas vacías en `details_cache`.
  - Resolución de retratos de dirección y reparto mediante **IMDb Suggestions** (`nm*`) con respaldo mejorado en **Wikipedia** (resolución de desambiguaciones con MediaWiki Search), priorizando dirección principal y protagonistas y sin cachear fallos temporales.
  - Nueva clave opcional **`tmdbApiKey`** en Ajustes de Filmoteca para obtener dirección, guion, música, fotografía, productora, certificación, reparto con personaje y fotos `w185` directamente desde TMDB v3 en una sola petición.
- **Auto-Grab persistente en SQLite y búsquedas más rápidas (`mule-core`, `mule-daemon`)**:
  - Persistencia relacional del estado del Auto-Grabber en SQLite (`autograb_diagnostics`, `autograb_blacklist`, `autograb_active_grabs`) con nuevo módulo `crates/mule-core/src/persistence/sqlite/autograb.rs` y purga automática de entradas huérfanas.
  - Búsqueda de películas en dos fases con parada temprana (`STRONG_MOVIE_HIT_SCORE = 80`) y deduplicación de consultas normalizadas; búsqueda de series optimizada evitando pool base con 1–2 episodios pendientes y filtrando alias ruidosos.
  - Control explícito de mejoras de calidad (*upgrades*) en películas completadas (`run_auto_grab_round_with_options`) y mejoras de precisión en `scorer`.
- **Reproductor Web, transcodificación fluida y streaming (`mule-daemon`, `web`)**:
  - Caché en memoria de preferencias del reproductor, rutas resueltas y resultados de `ffprobe` para evitar bloqueos del mutex en peticiones `Range`.
  - Streaming `Range` optimizado con bloques de 512 KiB, `ETag` débil, soporte `If-Range`/`If-None-Match` y `Cache-Control: private, max-age=3600`.
  - Transcodificación en tiempo real más fluida (también en ARM Cortex-A76): `ultrafast`, `CRF 26`, GOP 48, `probesize` 1 M, búfer de prelectura (32 × 256 KiB), caché de aceleradores hardware fallidos por sesión y detección HEVC/H.265.
  - En `web/assets/js/player/`: carga diferida de subtítulos embebidos vía `fetch`/`Blob`, *debounce* en saltos rápidos, reintento único ante micro-cortes de red y posición vertical de subtítulos persistida.
- **Interfaz Web coherente con el tema activo (`web`)**:
  - Barra lateral izquierda sincronizada con `--primary` y las superficies del tema activo (eliminados los `--item-accent` fijos, el override de `--sidebar-accent` y los fondos azules hardcodeados).
  - Barra de desplazamiento global adaptada al tema con `color-mix()` tanto en WebKit/Chromium como en Firefox y modo claro (`daylight`).
  - Mascota oficial (`assets/max-renn-cinema.png`) en el spinner de carga de las fichas multimedia.
- **Protocolo P2P, mantenimiento de memoria y workspace (`mule-protocol`, `mule-daemon`, `Cargo.toml`)**:
  - Reintento único de compatibilidad en texto plano en `peer_session::handshake` cuando un par reinicia la conexión durante el saludo con etiquetas `pc26_*`.
  - Mejoras en el códec eD2K/Kad (`encode_glob_get_sources2` para archivos > 4 GiB, `OP_SERVER_DESC_RES`) y normalización de comentarios/descripciones en español de España.
  - Purga periódica y `shrink_to_fit()` de mapas de seguimiento y enfriamientos caducados en `swarm_coordinator::strategy::maintenance`.
  - Centralización de dependencias compartidas en `[workspace.dependencies]` (`tower`, `fs4`, `windows`, `tikv-jemallocator`).
