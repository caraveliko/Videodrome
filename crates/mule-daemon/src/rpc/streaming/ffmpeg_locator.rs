// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Localizador multi-ruta de los binarios externos `ffmpeg` y `ffprobe`.
//! Busca binarios instalados en el sistema, en rutas estándar de Windows y Linux,
//! en el directorio gestionado por Videodrome o en el `PATH` actualizado del registro,
//! actualizando la caché al detectarlos.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::OnceLock;

use tokio::process::Command;
use tokio::sync::RwLock;

/// Nombre del subdirectorio gestionado para binarios `ffmpeg` descargados por Videodrome.
const MANAGED_FFMPEG_SUBDIR: &str = "ffmpeg";

/// Nombre del archivo bandera de modo portable junto al ejecutable.
const PORTABLE_FLAG_FILE: &str = "portable.flag";

/// Caché en memoria de la ruta resuelta para `ffmpeg` (se rellena cuando existe).
static FFMPEG_PATH_CACHE: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();

/// Caché en memoria de la ruta resuelta para `ffprobe` (se rellena cuando existe).
static FFPROBE_PATH_CACHE: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();

fn cache_for(name: &str) -> &'static RwLock<Option<PathBuf>> {
    if name.eq_ignore_ascii_case("ffprobe") {
        FFPROBE_PATH_CACHE.get_or_init(|| RwLock::new(None))
    } else {
        FFMPEG_PATH_CACHE.get_or_init(|| RwLock::new(None))
    }
}

/// Limpia la caché de rutas resueltas (útil tras instalar `ffmpeg` en caliente).
pub async fn invalidate_ffmpeg_cache() {
    *cache_for("ffmpeg").write().await = None;
    *cache_for("ffprobe").write().await = None;
}

/// Devuelve el directorio gestionado donde Videodrome instala `ffmpeg` cuando lo descarga.
pub fn managed_ffmpeg_dir() -> Option<PathBuf> {
    if let Ok(current_exe) = std::env::current_exe() {
        if let Some(dir) = current_exe.parent() {
            if dir.join(PORTABLE_FLAG_FILE).exists() {
                return Some(dir.join("tools").join(MANAGED_FFMPEG_SUBDIR));
            }
        }
    }

    #[cfg(windows)]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let trimmed = local_app_data.trim();
            if !trimmed.is_empty() {
                return Some(
                    PathBuf::from(trimmed)
                        .join("eMuleRust")
                        .join("tools")
                        .join(MANAGED_FFMPEG_SUBDIR),
                );
            }
        }
    }

    #[cfg(not(windows))]
    {
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                return Some(
                    PathBuf::from(trimmed)
                        .join(".emulerust")
                        .join("tools")
                        .join(MANAGED_FFMPEG_SUBDIR),
                );
            }
        }
    }

    None
}

/// Explora `%LOCALAPPDATA%\Microsoft\WinGet\Packages` en busca de paquetes `Gyan.FFmpeg*`
/// que a menudo no crean enlace en `WinGet\Links`.
#[cfg(windows)]
fn winget_package_binary_candidates(local_app_data: &str, exe_name: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let packages_dir = PathBuf::from(local_app_data)
        .join("Microsoft")
        .join("WinGet")
        .join("Packages");

    let Ok(entries) = std::fs::read_dir(&packages_dir) else {
        return found;
    };

    for entry in entries.flatten() {
        let pkg_name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !pkg_name.contains("ffmpeg") {
            continue;
        }
        let pkg_path = entry.path();
        found.push(pkg_path.join(exe_name));
        found.push(pkg_path.join("bin").join(exe_name));

        if let Ok(sub_entries) = std::fs::read_dir(&pkg_path) {
            for sub in sub_entries.flatten() {
                let sub_path = sub.path();
                if sub_path.is_dir() {
                    found.push(sub_path.join("bin").join(exe_name));
                    found.push(sub_path.join(exe_name));
                }
            }
        }
    }

    found
}

/// Lee las entradas de `Path` directamente desde el registro de Windows (`HKCU` y `HKLM`)
/// para detectar instalaciones recientes sin necesidad de reiniciar `mule-daemon`.
#[cfg(windows)]
fn windows_registry_path_entries(exe_name: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let keys = [
        r"HKCU\Environment",
        r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
    ];

    for key in keys {
        let Ok(output) = std::process::Command::new("reg")
            .args(["query", key, "/v", "Path"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in stdout.lines() {
            let trimmed = line.trim();
            if !trimmed.to_ascii_lowercase().starts_with("path") {
                continue;
            }
            if let Some((_, raw_val)) = trimmed.split_once("REG_") {
                if let Some((_, path_list)) = raw_val.split_once(char::is_whitespace) {
                    for dir in path_list.trim().split(';') {
                        let clean = dir.trim();
                        if !clean.is_empty() {
                            found.push(PathBuf::from(clean).join(exe_name));
                        }
                    }
                }
            }
        }
    }

    found
}

/// Devuelve la lista ordenada de rutas candidatas donde puede residir `ffmpeg` o `ffprobe`.
pub fn candidate_binary_paths(binary_name: &str) -> Vec<PathBuf> {
    let exe_name = if cfg!(windows) {
        format!("{binary_name}.exe")
    } else {
        binary_name.to_string()
    };

    let mut candidates = vec![PathBuf::from(&exe_name)];

    if let Ok(current_exe) = std::env::current_exe() {
        if let Some(dir) = current_exe.parent() {
            candidates.push(dir.join(&exe_name));
            candidates.push(dir.join("bin").join(&exe_name));
            candidates.push(dir.join("tools").join(MANAGED_FFMPEG_SUBDIR).join(&exe_name));
        }
    }

    if let Some(managed) = managed_ffmpeg_dir() {
        candidates.push(managed.join(&exe_name));
    }

    #[cfg(windows)]
    {
        candidates.push(PathBuf::from("C:\\ffmpeg\\bin").join(&exe_name));
        candidates.push(PathBuf::from("C:\\ProgramData\\chocolatey\\bin").join(&exe_name));
        if let Ok(user_profile) = std::env::var("USERPROFILE") {
            candidates.push(
                PathBuf::from(user_profile)
                    .join("scoop")
                    .join("shims")
                    .join(&exe_name),
            );
        }
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            candidates.push(
                PathBuf::from(&local_app_data)
                    .join("Microsoft")
                    .join("WinGet")
                    .join("Links")
                    .join(&exe_name),
            );
            candidates.extend(winget_package_binary_candidates(&local_app_data, &exe_name));
        }
        candidates.extend(windows_registry_path_entries(&exe_name));
    }

    #[cfg(not(windows))]
    {
        candidates.push(PathBuf::from("/usr/bin").join(&exe_name));
        candidates.push(PathBuf::from("/usr/local/bin").join(&exe_name));
        candidates.push(PathBuf::from("/opt/homebrew/bin").join(&exe_name));
    }

    candidates
}

/// Resuelve la ruta ejecutable de `ffmpeg` o `ffprobe`, comprobando primero la caché
/// y buscando después en `PATH` y ubicaciones estándar del sistema.
pub async fn resolve_media_binary(binary_name: &str) -> Option<PathBuf> {
    let lock = cache_for(binary_name);
    {
        let guard = lock.read().await;
        if let Some(ref cached) = *guard {
            return Some(cached.clone());
        }
    }

    for candidate in candidate_binary_paths(binary_name) {
        let ok = Command::new(&candidate)
            .arg("-version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .map(|s| s.success())
            .unwrap_or(false);

        if ok {
            let mut guard = lock.write().await;
            *guard = Some(candidate.clone());
            return Some(candidate);
        }
    }

    None
}

/// Devuelve el comando recomendado para instalar `ffmpeg` según el sistema operativo.
pub fn recommended_ffmpeg_install_info() -> serde_json::Value {
    #[cfg(windows)]
    {
        serde_json::json!({
            "autoInstallSupported": true,
            "method": "winget",
            "command": "winget install -e --id Gyan.FFmpeg --accept-source-agreements --accept-package-agreements",
        })
    }
    #[cfg(not(windows))]
    {
        let os_release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let lower = os_release.to_ascii_lowercase();
        let cmd = if lower.contains("arch") || lower.contains("manjaro") {
            "sudo pacman -S --noconfirm ffmpeg"
        } else if lower.contains("fedora") || lower.contains("rhel") || lower.contains("centos") {
            "sudo dnf install -y ffmpeg"
        } else {
            "sudo apt update && sudo apt install -y ffmpeg"
        };
        serde_json::json!({
            "autoInstallSupported": false,
            "method": "package_manager",
            "command": cmd,
        })
    }
}
