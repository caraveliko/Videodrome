// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

//! Importación única de ajustes iniciales generados por el instalador de Windows (`installer_seed.json`).

use serde::Deserialize;
use std::path::Path;
use tracing::{info, warn};

use crate::services::DownloadService;

/// Nombre del archivo semilla generado opcionalmente por el instalador en `data_dir`.
pub const INSTALLER_SEED_FILENAME: &str = "installer_seed.json";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstallerSeed {
    #[serde(alias = "default_download_directory")]
    default_download_directory: Option<String>,
    #[serde(alias = "nas_require_nfs")]
    nas_require_nfs: Option<bool>,
    #[serde(alias = "nas_root_dir")]
    nas_root_dir: Option<String>,
}

/// Si existe `installer_seed.json` en `data_dir`, aplica sus ajustes en SQLite y elimina el archivo.
pub fn apply_if_present(data_dir: &Path, downloads: &mut DownloadService) {
    let seed_path = data_dir.join(INSTALLER_SEED_FILENAME);
    if !seed_path.is_file() {
        return;
    }

    let raw = match std::fs::read_to_string(&seed_path) {
        Ok(content) => content,
        Err(e) => {
            warn!(
                "[INSTALLER] No se pudo leer '{}': {e}",
                seed_path.display()
            );
            return;
        }
    };

    let clean = raw.trim_start_matches('\u{feff}').trim();
    match serde_json::from_str::<InstallerSeed>(clean) {
        Ok(seed) => {
            if let Some(ref dir) = seed.default_download_directory {
                let trimmed = dir.trim();
                if !trimmed.is_empty() {
                    if let Err(e) = std::fs::create_dir_all(trimmed) {
                        warn!(
                            "[INSTALLER] No se pudo crear la carpeta de descargas '{}': {e}",
                            trimmed
                        );
                    }
                    if let Err(e) = downloads.set_setting("default_download_directory", trimmed) {
                        warn!("[INSTALLER] Error guardando 'default_download_directory': {e}");
                    } else {
                        info!("[INSTALLER] Carpeta de descargas inicial configurada: '{trimmed}'");
                    }
                }
            }

            if let Some(req_nfs) = seed.nas_require_nfs {
                let val = if req_nfs { "1" } else { "0" };
                if let Err(e) = downloads.set_setting("nas_require_nfs", val) {
                    warn!("[INSTALLER] Error guardando 'nas_require_nfs': {e}");
                }
            }

            if let Some(ref nas_dir) = seed.nas_root_dir {
                let trimmed = nas_dir.trim();
                if let Err(e) = downloads.set_setting("nas_root_dir", trimmed) {
                    warn!("[INSTALLER] Error guardando 'nas_root_dir': {e}");
                } else if !trimmed.is_empty() {
                    info!("[INSTALLER] Ruta de red/NAS inicial configurada: '{trimmed}'");
                }
            }
        }
        Err(e) => {
            warn!(
                "[INSTALLER] JSON inválido en '{}': {e}",
                seed_path.display()
            );
        }
    }

    if let Err(e) = std::fs::remove_file(&seed_path) {
        warn!(
            "[INSTALLER] No se pudo eliminar '{}' tras aplicarlo: {e}",
            seed_path.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_installer_seed_with_bom_and_deletes_file() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db_path = tmp.path().join("mule.db");
        let temp_dir = tmp.path().join("temp");
        let dl_dir = tmp.path().join("descargas");
        std::fs::create_dir_all(&temp_dir).expect("temp_dir");

        let seed_path = tmp.path().join(INSTALLER_SEED_FILENAME);
        let json_payload = format!(
            "\u{feff}{{\"defaultDownloadDirectory\":\"{}\",\"nasRequireNfs\":true,\"nasRootDir\":\"\\\\\\\\nas\\\\video\"}}",
            dl_dir.to_string_lossy().replace('\\', "\\\\")
        );
        std::fs::write(&seed_path, json_payload).expect("write seed");

        let mut downloads = DownloadService::new(&db_path, temp_dir).expect("DownloadService");
        apply_if_present(tmp.path(), &mut downloads);

        assert!(!seed_path.exists());
        assert!(dl_dir.is_dir());
        assert_eq!(
            downloads
                .get_setting("default_download_directory")
                .expect("get dl")
                .as_deref(),
            Some(dl_dir.to_string_lossy().as_ref())
        );
        assert_eq!(
            downloads
                .get_setting("nas_require_nfs")
                .expect("get nfs")
                .as_deref(),
            Some("1")
        );
        assert_eq!(
            downloads
                .get_setting("nas_root_dir")
                .expect("get nas")
                .as_deref(),
            Some("\\\\nas\\video")
        );
    }
}
