# 💻 10. Manual de la CLI (`mule-cli`)

**`mule-cli`** es el plano de control completo en línea de comandos para **Videodrome (`mule-daemon`)**. Permite administrar descargas, buscar en Kad y servidores eD2K en vivo, gestionar la biblioteca multimedia (Radarr/Sonarr/Bazarr/Prowlarr nativos), ajustar la red, reproducir medios por streaming, actualizar el demonio e inspeccionar archivos locales **sin necesidad de abrir la WebUI**.

---

## 1. Compilación e Instalación

```bash
# Compilar en el equipo local
cargo build --release -p mule-cli

# Compilación cruzada para Raspberry Pi (aarch64)
cargo build --release -p mule-cli --target aarch64-unknown-linux-gnu
```

El binario se genera en `target/release/mule-cli` (o `mule-cli.exe` en Windows).

### Autocompletado de shell (`completions`)
```bash
# Bash / Zsh / Fish / PowerShell
mule-cli completions bash > ~/.local/share/bash-completion/completions/mule-cli
mule-cli completions zsh  > ~/.zsh/completions/_mule-cli
mule-cli completions fish > ~/.config/fish/completions/mule-cli.fish
mule-cli completions powershell > mule-cli.ps1
```

---

## 2. Conexión, Perfiles y Flags Globales

Todos los subcomandos online aceptan los siguientes modificadores globales (antes o después del subcomando):

| Flag | Variable de entorno | Descripción |
| :--- | :--- | :--- |
| `--url <URL>` | `MULE_URL` | URL base HTTP del demonio (por defecto `http://127.0.0.1:4660`) |
| `--token <TOKEN>` | `MULE_AUTH_TOKEN` | Token Bearer de autenticación (si se omite, lee el perfil o `auth.token`) |
| `--data-dir <DIR>` | — | Directorio de datos donde residen `auth.token` y `cli_profiles.json` (por defecto `~/.mule`) |
| `--profile <NOMBRE>` (`-P`) | `MULE_PROFILE` | Perfil guardado para conectarse a un demonio remoto sin repetir URL ni token |
| `--json` | — | Emite la salida en JSON estructurado (ideal para scripts y `jq`) |

### Perfiles de conexión (`profile`)
```bash
# Guardar un demonio remoto (p. ej. Raspberry Pi en la LAN)
mule-cli profile set rpi --url http://192.168.1.50:4660 --token TU_TOKEN

# Listar perfiles y usarlos en cualquier comando
mule-cli profile list
mule-cli -P rpi sys status
mule-cli -P rpi dl list

# Eliminar un perfil
mule-cli profile remove rpi
```

---

## 3. Cockpit TUI en vivo (`ui` / `top`)

Para operar Videodrome en tiempo real sin navegador, lanza el panel interactivo de terminal:

```bash
mule-cli ui          # Alias: mule-cli top
mule-cli -P rpi ui   # Conectado directamente a tu Raspberry Pi remota
```

Características visuales:
- **Gráficas en vivo (`Sparkline`)** de velocidad de descarga/subida e historial de ancho de banda, más indicador de disco.
- **Mapa de partes eD2K en color** en la pestaña de descargas (`█` completado, `▓` en curso, `░` pendiente).
- **Pósters reales incrustados en consola** en la pestaña `3:Biblioteca` mediante autodetección de protocolo gráfico (**Kitty**, **Sixel** en Windows Terminal/Foot/Konsole, **iTerm2** o **TrueColor Half-Blocks** por SSH).
- **Control total por teclado y ratón**:
  - `1`–`6` / `Tab` / clic en cabecera: cambiar de pestaña (`Panel`, `Descargas`, `Biblioteca`, `Buscar`, `Red/P2P`, `Registros`).
  - `↑`/`↓` o `j`/`k` (y rueda del ratón): navegar filas.
  - `/` (desde cualquier pestaña): abrir búsqueda en vivo en Kad DHT y servidores eD2K; `Enter` sobre un resultado para añadirlo a descargas.
  - `?`: abrir/cerrar la ventana flotante de ayuda.
  - En **Descargas**: `p` pausar, `r` reanudar, `d` eliminar, `a` añadir enlace `ed2k://` o `magnet:`.
  - En **Biblioteca**: `g` auto-grab, `s` escanear disco, `o` organizar, `Enter` reproducir con `mpv`.
  - En **Red/P2P**: `k` *kill-switch*, `e` habilitar red.
  - `R`: refresco manual; `q` / `Esc`: salir.

---

## 4. Control Completo del Demonio (Online)

### Sistema y mantenimiento (`system` / `sys`)
```bash
mule-cli sys status                   # Estado general, red, almacenamiento y descargas
mule-cli sys logs -n 100              # Últimas 100 líneas de registro (añadir -f/--follow para seguir en vivo)
mule-cli sys disk-space               # Espacio libre en disco
mule-cli sys nas-info                 # Estado del montaje NAS
mule-cli sys self-check               # Autoverificación del demonio
mule-cli sys optimize-db              # Compacta bases de datos SQLite
mule-cli sys flush-sources            # Limpia fuentes estancadas y reconsulta
mule-cli sys reconnect-p2p            # Fuerza reconexión eD2K + Kad
mule-cli sys bandwidth-boost          # Impulso temporal de ancho de banda
mule-cli sys backup-export copia.json # Exporta copia de seguridad
mule-cli sys backup-restore copia.json
mule-cli sys restart                  # Reinicia mule-daemon
mule-cli sys stop                     # Detiene mule-daemon ordenadamente
```

### Descargas (`downloads` / `dl`)
Aceptan el ID completo o cualquier **prefijo único** del ID:
```bash
mule-cli dl list                      # Tabla con barra de progreso, %, tamaño, velocidad y ETA (añadir -w/--watch)
mule-cli dl get 4a9f                  # Detalle completo de una descarga
mule-cli dl add "ed2k://|file|..."    # Añade enlace ed2k:// o magnet: (--dest, --category)
mule-cli dl pause 4a9f
mule-cli dl resume 4a9f
mule-cli dl remove 4a9f               # Añadir --delete-files para borrar también en disco
mule-cli dl rename 4a9f "nuevo.mkv"
mule-cli dl set-priority 4a9f high    # low | normal | high | auto
mule-cli dl set-max-sources 4a9f 200
mule-cli dl set-category 4a9f cine
mule-cli dl retry 4a9f
mule-cli dl reask 4a9f
mule-cli dl sources 4a9f              # Lista de fuentes conocidas
mule-cli dl hybrid 4a9f               # Alternativas híbridas eD2K/Torrent
```

### Búsqueda en vivo (`search`)
Consulta Kad DHT y/o servidores eD2K en streaming por WebSocket:
```bash
mule-cli search "pelicula 1080p" --network both --ext mkv --wait 6
mule-cli search "documental" --min-size-mb 500 --grab 1   # Añade el resultado #1 automáticamente
```

### Biblioteca Multimedia Servarr (`media`, `subtitles`/`sub`, `indexer`/`idx`, `play`)
```bash
# Catálogo (Radarr/Sonarr nativo)
mule-cli media list --media-type movie
mule-cli media search "Inception" --media-type movie
mule-cli media add "Inception" --year 2010 --tmdb-id 27205
mule-cli media search-releases <id> --strict-castilian
mule-cli media auto-grab <id>
mule-cli media scan-disk
mule-cli media organize
mule-cli media calendar
mule-cli media stats

# Subtítulos (OpenSubtitles / Bazarr nativo)
mule-cli sub search <media_id> --lang spa
mule-cli sub auto-fetch <media_id> --lang es
mule-cli sub check
mule-cli sub sync <media_id>
mule-cli sub blacklist-retry <media_id>

# Indexadores Torznab (Prowlarr/Jackett)
mule-cli idx list
mule-cli idx add "Prowlarr" "http://127.0.0.1:9696/1/api" --api-key CLAVE

# Reproducción directa desde terminal (o URL autenticada)
mule-cli play media <id>                  # Lanza mpv por defecto (--player vlc / ffplay)
mule-cli play download <id> --url-only    # Imprime la URL de /api/media/stream/...
```

### Servidores eD2K (`servers`/`srv`), Kad (`kad`) y Red (`network`/`net`)
```bash
mule-cli srv list
mule-cli srv status
mule-cli srv connect [ip:puerto]
mule-cli srv update-url "https://..."

mule-cli kad status
mule-cli kad bootstrap <ip> <puerto>
mule-cli kad contacts

mule-cli net policy
mule-cli net kill-switch                  # Interruptor de corte: cierra todas las sesiones P2P
mule-cli net enable                       # Reactiva el tráfico de red
mule-cli net limits
mule-cli net set-limits --down-kbs 0 --up-kbs 500
mule-cli net filter-status
mule-cli net upnp-status
mule-cli net upnp-map
```

### Compartidos (`shares`), Ajustes (`settings`/`cfg`) y Actualizaciones (`update`)
```bash
mule-cli shares list
mule-cli shares rescan
mule-cli shares uploads
mule-cli shares categories

mule-cli cfg get [clave]
mule-cli cfg set minUploadKbs 20
mule-cli cfg history
mule-cli cfg notifications

mule-cli identity status
mule-cli credits stats
mule-cli friends list

mule-cli update status
mule-cli update check
mule-cli update upload ./target/aarch64-unknown-linux-gnu/release/mule-daemon
mule-cli update rollback
```

### Escape genérico JSON-RPC (`rpc`)
Permite invocar **cualquier método RPC** expuesto por `mule-daemon` por HTTP (`POST /api/rpc`) o WebSocket (`WS /rpc`):
```bash
mule-cli rpc system.status
mule-cli rpc media.list '{"type":"series"}'
mule-cli rpc downloads.list --ws
```

---

## 4. Herramientas Offline (Inspección y Migración)

```bash
# Generar enlace ed2k:// con raíz AICH
mule-cli make-link /ruta/a/video.mkv --detailed

# Calcular hashes MD4 eD2K y raíz AICH
mule-cli hash /ruta/a/video.mkv

# Validar un enlace ed2k://
mule-cli inspect-link "ed2k://|file|..."

# Inspeccionar archivos .part.met y known.met
mule-cli inspect-part-met ~/.mule/temp/002.part.met
mule-cli inspect-known-met ~/.mule/known.met

# Migrar desde aMule (con simulación previa y hardlinks opcionales)
mule-cli import-amule --amule-dir ~/.aMule --data-dir ~/.mule --dry-run
```
