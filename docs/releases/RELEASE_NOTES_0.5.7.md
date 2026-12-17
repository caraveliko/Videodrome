# Videodrome v0.5.7

## Novedades principales

- **Soporte integral de Anime y Auto-Grab ultrarrápido (`mule-daemon`)**:
  - Enriquecimiento automático de títulos alternativos mediante Skyhook y AniList GraphQL (priorizando sinónimo en español y Romaji).
  - Reconocimiento en `scorer` de numeración híbrida (`S02E47`), ordinales de temporada y *cour* (`3rd Season`, `2nd Cour`), revisiones (`14v2`), etiquetas `[MultiSub]`/`Spa-Jap`, perfil `1080p-vose` y códecs eficientes (`HEVC`, `AV1`, `10bit`).
  - Búsqueda de episodios en 2 rondas con parada temprana ante coincidencia fuerte y exclusión automática de episodios sin fecha (`air_date`) en temporadas en curso o futuras.
- **Reproductor Web modular y subtítulos ASS→WebVTT sincronizados (`mule-daemon`, `web`)**:
  - Reproductor reorganizado en `web/assets/js/player/` (`store.js`, `engine.js`, `input.js`, `ui.js`) con selección de calidad, pistas de audio y subtítulos embebidos.
  - Sincronización exacta tras *seek* en transcodificación al vuelo, conversor nativo `ass_to_webvtt` que descarta avisos ocultos de fansubs (`\fscx0`, `\clip(0,0,0,0)`, `\alpha&HFF&`) y dibujos vectoriales (`\p1`..`\p9`), omisión de OpenSubtitles si el MKV ya trae español embebido y selector de subtítulos con insignias de confianza y botón **Fijar**.
- **Barra lateral, Opciones y Compartidos rediseñados (`mule-core`, `mule-daemon`, `web`)**:
  - Nueva barra lateral de «Consola Cinematográfica» con cápsulas coloreadas por sección, *tooltips* instantáneos en modo *rail*, cápsula unificada de telemetría (discos + estado/velocidad P2P) y utilidades compactas.
  - Menú de **Opciones** reestructurado en 5 secciones con búsqueda transversal, diagnósticos en vivo de disco/red y perfiles inteligentes de velocidad 2×2.
  - Vista **Compartidos** en tarjetas con portadas de la Filmoteca, importación idempotente de `known.met`, cálculo autoritativo de `p2pRatio`, portadas en descargas activas y protección `user-select: none`.
