# Videodrome v0.5.5

## Novedades principales

- **Centro de Sistema integrado**:
  - Nuevo panel de control operativo (`system_ops`) para supervisar el estado del daemon, métricas y acciones de mantenimiento desde la WebUI.
- **Filmoteca y Calendario renovados**:
  - Vista mensual del calendario en cuadrícula de 7 columnas con **mini-portadas** y estado de cada episodio.
  - Barra superior con emblema contextual por sección que se oculta suavemente al desplazarse hacia abajo.
  - Tarjetas con estado (**En emisión**, **Por estrenar**), buscador sin texto y carriles de temporadas y descargas activas con desplazamiento fluido.
- **Auto-Grab y gestión de descargas más seguros**:
  - Registro operativo en vivo dentro de la píldora y cajón de actividad de Auto-Grab.
  - Las mejoras de calidad conservan la descarga previa hasta confirmar fuentes válidas, y las descargas completadas permanecen en la lista hasta que el usuario pulsa **Limpiar**.
- **Servidores eD2K y motor P2P**:
  - Logos locales para servidores eD2K, recomendación automática basada en archivos compartidos y usuarios, limpieza de servidores inactivos al actualizar desde URL, búsqueda Kad expansiva y mejoras de coordinación en `swarm_coordinator`.
