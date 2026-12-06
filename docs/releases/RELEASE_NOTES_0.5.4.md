# Videodrome v0.5.4

## Novedades principales

- **Puente híbrido `Magnet → Kad/eD2K`**:
  - Al añadir un enlace `magnet:`, Videodrome inspecciona los archivos de vídeo resueltos y busca automáticamente alternativas en **Kad DHT** y en el **servidor eD2K**.
  - Si existe una coincidencia exacta de tamaño en bytes y el torrent se queda sin pares ni descarga durante 90 s, activa un *failover* automático hacia eD2K/Kad con notificación integrada.
  - Si hay alternativas aproximadas, las muestra en la WebUI con el botón **`⚡ eD2K (N)`** para migrar con un clic.
- **Instalación en Windows vía Scoop y manifiestos Winget**:
  - Añadido bucket Scoop (`bucket/videodrome.json`) y generación automática de manifiestos `winget` (`caraveliko.Videodrome.*.yaml`) en cada lanzamiento para instalar en Windows sin pasar por la marca de navegador de SmartScreen:
    ```powershell
    scoop bucket add videodrome https://github.com/caraveliko/Videodrome
    scoop install videodrome
    ```
