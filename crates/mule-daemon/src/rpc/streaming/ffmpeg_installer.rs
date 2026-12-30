// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Instalador automático de `ffmpeg` / `ffprobe` para Windows.
//! Intenta primero la instalación mediante `winget` y, si falla o no está disponible,
//! descarga automáticamente el paquete oficial GPL estático en el directorio gestionado.

#[cfg(windows)]
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::process::Stdio;
#[cfg(windows)]
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(windows)]
use tokio::process::Command;

#[cfg(windows)]
use super::ffmpeg_locator::{
    invalidate_ffmpeg_cache, managed_ffmpeg_dir, resolve_media_binary,
};

/// URL del paquete oficial estático GPL de `ffmpeg` para Windows x64.
#[cfg(windows)]
const FFMPEG_WIN_ZIP_URL: &str =
    "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip";

/// Tiempo máximo de espera para la descarga del archivo ZIP de `ffmpeg` (segundos).
#[cfg(windows)]
const FFMPEG_DOWNLOAD_TIMEOUT_SECS: u64 = 300;

/// Límite máximo de tamaño aceptado para el archivo ZIP descargado (256 MiB).
#[cfg(windows)]
const FFMPEG_MAX_ARCHIVE_BYTES: usize = 256 * 1024 * 1024;

/// Tiempo máximo de espera para descomprimir el archivo ZIP con PowerShell (segundos).
#[cfg(windows)]
const FFMPEG_EXTRACT_TIMEOUT_SECS: u64 = 120;

/// Profundidad máxima de búsqueda de `ffmpeg.exe` dentro del archivo extraído.
#[cfg(windows)]
const MAX_EXTRACT_SEARCH_DEPTH: usize = 4;

/// Resultado de la instalación automática de `ffmpeg` en Windows.
#[cfg(windows)]
pub struct InstallFfmpegOutcome {
    /// Ruta final resuelta de `ffmpeg.exe`.
    pub path: PathBuf,
    /// Método que completó la instalación (`"winget"` o `"direct_download"`).
    pub method: &'static str,
}

/// Busca recursivamente un archivo por nombre dentro de un directorio con profundidad acotada.
#[cfg(windows)]
fn find_file_bounded(root: &Path, target_name: &str, depth: usize) -> Option<PathBuf> {
    if depth > MAX_EXTRACT_SEARCH_DEPTH {
        return None;
    }
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(target_name))
        {
            return Some(path);
        }
        if path.is_dir() {
            if let Some(found) = find_file_bounded(&path, target_name, depth + 1) {
                return Some(found);
            }
        }
    }
    None
}

/// Descarga el paquete oficial GPL de `ffmpeg` y extrae `ffmpeg.exe` y `ffprobe.exe`
/// en el directorio gestionado por Videodrome.
#[cfg(windows)]
async fn download_and_extract_ffmpeg_windows() -> Result<InstallFfmpegOutcome, String> {
    let target_dir = managed_ffmpeg_dir()
        .ok_or_else(|| "No se pudo determinar el directorio de herramientas local".to_string())?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let tmp_dir = std::env::temp_dir().join(format!("videodrome-ffmpeg-{stamp}"));
    let extract_dir = tmp_dir.join("extracted");
    let archive_path = tmp_dir.join("ffmpeg.zip");

    tokio::fs::create_dir_all(&extract_dir)
        .await
        .map_err(|e| format!("No se pudo crear el directorio temporal: {e}"))?;

    let result = async {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(FFMPEG_DOWNLOAD_TIMEOUT_SECS))
            .build()
            .map_err(|e| format!("No se pudo inicializar el cliente HTTP: {e}"))?;

        let response = client
            .get(FFMPEG_WIN_ZIP_URL)
            .send()
            .await
            .map_err(|e| format!("Error descargando ffmpeg: {e}"))?;

        if !response.status().is_success() {
            return Err(format!(
                "El servidor de descarga devolvió estado HTTP {}",
                response.status()
            ));
        }

        if let Some(len) = response.content_length() {
            if len as usize > FFMPEG_MAX_ARCHIVE_BYTES {
                return Err("El paquete de ffmpeg excede el tamaño máximo permitido".to_string());
            }
        }

        let bytes = response
            .bytes()
            .await
            .map_err(|e| format!("Error leyendo el paquete de ffmpeg: {e}"))?;
        if bytes.len() > FFMPEG_MAX_ARCHIVE_BYTES {
            return Err("El paquete descargado excede el tamaño máximo permitido".to_string());
        }

        tokio::fs::write(&archive_path, &bytes)
            .await
            .map_err(|e| format!("No se pudo guardar el paquete temporal: {e}"))?;

        let archive_esc = archive_path.to_string_lossy().replace('\'', "''");
        let extract_esc = extract_dir.to_string_lossy().replace('\'', "''");
        let ps_cmd = format!(
            "Expand-Archive -LiteralPath '{archive_esc}' -DestinationPath '{extract_esc}' -Force"
        );

        let extract_fut = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps_cmd])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output();

        let output = tokio::time::timeout(
            Duration::from_secs(FFMPEG_EXTRACT_TIMEOUT_SECS),
            extract_fut,
        )
        .await
        .map_err(|_| "Tiempo de espera agotado al descomprimir ffmpeg".to_string())?
        .map_err(|e| format!("No se pudo ejecutar PowerShell para descomprimir: {e}"))?;

        if !output.status.success() {
            let err_msg = String::from_utf8_lossy(&output.stderr);
            return Err(format!("Error al descomprimir ffmpeg: {}", err_msg.trim()));
        }

        let src_ffmpeg = find_file_bounded(&extract_dir, "ffmpeg.exe", 0)
            .ok_or_else(|| "El paquete descargado no contiene ffmpeg.exe".to_string())?;
        let src_ffprobe = find_file_bounded(&extract_dir, "ffprobe.exe", 0);

        tokio::fs::create_dir_all(&target_dir)
            .await
            .map_err(|e| format!("No se pudo crear {}: {e}", target_dir.display()))?;

        let dst_ffmpeg = target_dir.join("ffmpeg.exe");
        tokio::fs::copy(&src_ffmpeg, &dst_ffmpeg)
            .await
            .map_err(|e| format!("No se pudo copiar ffmpeg.exe: {e}"))?;

        if let Some(probe) = src_ffprobe {
            let dst_ffprobe = target_dir.join("ffprobe.exe");
            let _ = tokio::fs::copy(&probe, &dst_ffprobe).await;
        }

        invalidate_ffmpeg_cache().await;
        let resolved = resolve_media_binary("ffmpeg")
            .await
            .ok_or_else(|| "ffmpeg se copió pero no respondió a -version".to_string())?;

        Ok(InstallFfmpegOutcome {
            path: resolved,
            method: "direct_download",
        })
    }
    .await;

    let _ = tokio::fs::remove_dir_all(&tmp_dir).await;
    result
}

/// Instala `ffmpeg` en Windows intentando primero `winget` y recurriendo a la descarga
/// directa automática si `winget` no está disponible o falla.
#[cfg(windows)]
pub async fn install_ffmpeg_windows() -> Result<InstallFfmpegOutcome, String> {
    let winget_ok = Command::new("winget")
        .args([
            "install",
            "-e",
            "--id",
            "Gyan.FFmpeg",
            "--accept-source-agreements",
            "--accept-package-agreements",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false);

    invalidate_ffmpeg_cache().await;
    if winget_ok {
        if let Some(path) = resolve_media_binary("ffmpeg").await {
            return Ok(InstallFfmpegOutcome {
                path,
                method: "winget",
            });
        }
    }

    tracing::info!("winget no instaló ffmpeg o no está disponible; iniciando descarga directa");
    download_and_extract_ffmpeg_windows().await
}
