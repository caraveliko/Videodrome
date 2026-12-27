// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

use std::sync::atomic::Ordering;

use serde::Serialize;
use serde_json::{json, Value};

use crate::error::JsonRpcError;
use crate::state::AppState;

/// Ratio P2P mínimo considerado saludable en la red (subido >= descargado).
const P2P_RATIO_HEALTHY_MIN: f64 = 1.0;

/// Ratio P2P mínimo de advertencia antes de marcar nivel bajo.
const P2P_RATIO_WARN_MIN: f64 = 0.5;

/// Umbral de subida de eMule por debajo del cual se aplica el límite anti-leech (20 KiB/s).
const EMULE_UD_RATIO_THRESHOLD_BPS: u64 = 20 * 1024;

/// Resumen autoritativo del ratio P2P y de biblioteca devuelto por `shares.list`.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct P2pRatioSummary {
    pub p2p_ratio: Option<f64>,
    pub library_ratio: f64,
    pub uploaded_bytes: u64,
    pub downloaded_bytes: u64,
    pub library_uploaded_bytes: u64,
    pub library_size_bytes: u64,
    pub health: &'static str,
    pub ud_ratio_limit_active: bool,
    pub upload_cap_bps: u64,
    pub effective_download_cap_bps: u64,
}

/// Calcula el resumen de ratio P2P a partir de los totales acumulados y compartidos.
pub fn compute_p2p_ratio_summary(
    shared_files: &[mule_core::model::SharedFile],
    lifetime_uploaded_bytes: u64,
    lifetime_downloaded_bytes: u64,
    upload_cap_bps: u64,
    effective_download_cap_bps: u64,
) -> P2pRatioSummary {
    let mut library_uploaded_bytes = 0u64;
    let mut library_size_bytes = 0u64;
    for f in shared_files {
        library_uploaded_bytes = library_uploaded_bytes.saturating_add(f.uploaded_bytes);
        library_size_bytes = library_size_bytes.saturating_add(f.file_size);
    }

    let library_ratio = if library_size_bytes > 0 {
        library_uploaded_bytes as f64 / library_size_bytes as f64
    } else {
        0.0
    };

    let uploaded_bytes = lifetime_uploaded_bytes.max(library_uploaded_bytes);
    let downloaded_bytes = lifetime_downloaded_bytes;
    let p2p_ratio = if downloaded_bytes > 0 {
        Some(uploaded_bytes as f64 / downloaded_bytes as f64)
    } else {
        None
    };

    let effective_ratio = p2p_ratio.unwrap_or(library_ratio);
    let health = if effective_ratio >= P2P_RATIO_HEALTHY_MIN {
        "healthy"
    } else if effective_ratio >= P2P_RATIO_WARN_MIN {
        "warning"
    } else {
        "low"
    };

    let ud_ratio_limit_active = upload_cap_bps > 0 && upload_cap_bps < EMULE_UD_RATIO_THRESHOLD_BPS;

    P2pRatioSummary {
        p2p_ratio,
        library_ratio,
        uploaded_bytes,
        downloaded_bytes,
        library_uploaded_bytes,
        library_size_bytes,
        health,
        ud_ratio_limit_active,
        upload_cap_bps,
        effective_download_cap_bps,
    }
}

/// Notificación `shares.changed` — los clientes vuelven a consultar `shares.list` (incluida
/// la insignia de la barra lateral) tras cada mutación, incluidas las iniciadas fuera
/// de la UI (MCP, CLI).
fn emit_shares_changed(state: &AppState) {
    state.emit_event(|sequence| crate::services::DaemonEvent::Custom {
        method: "shares.changed".to_string(),
        payload: json!({ "sequence": sequence }),
    });
}

pub async fn handle_shares_list(state: &AppState) -> Result<Value, JsonRpcError> {
    let raw_list = {
        let dl_svc = state.downloads.lock().await;
        dl_svc.list_all_shared_files_raw()?
    };
    let mut list = tokio::task::spawn_blocking(move || {
        raw_list
            .into_iter()
            .filter(|f| {
                f.is_partial
                    || f.file_path.is_empty()
                    || std::path::Path::new(&f.file_path).is_file()
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| JsonRpcError::business(format!("Share list check failed: {e}")))?;
    // Estadísticas de subida por archivo (unión sobre el hash en
    // minúsculas): tasa medida instantánea agregada en las ranuras activas +
    // total acumulado persistido (columnas «Upload speed» /
    // «Transferred» de eMule en la lista de archivos compartidos).
    let um = state.inbound_listener.upload_manager();
    let rates = um.per_file_rates_bps().await;
    let totals = um.per_file_uploaded_bytes();
    for f in &mut list {
        let key = f.file_hash.to_lowercase();
        f.upload_rate_bps = rates.get(&key).copied().unwrap_or(0);
        f.uploaded_bytes = totals.get(&key).copied().unwrap_or(0);
    }

    let limiters = state.network_policy.rate_limiters();
    let upload_cap_bps = limiters.upload_bucket.rate_per_sec();
    let effective_download_cap_bps = limiters.download_bucket.rate_per_sec();
    let lifetime_ul = state.lifetime_uploaded_bytes.load(Ordering::SeqCst);
    let lifetime_dl = state.lifetime_downloaded_bytes.load(Ordering::SeqCst);
    let p2p_ratio = compute_p2p_ratio_summary(
        &list,
        lifetime_ul,
        lifetime_dl,
        upload_cap_bps,
        effective_download_cap_bps,
    );

    Ok(json!({
        "sharedFiles": list,
        "p2pRatio": p2p_ratio,
    }))
}

pub async fn handle_shares_add(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let params = params.ok_or_else(|| JsonRpcError::invalid_params("Missing params object"))?;
    let file_hash = params["fileHash"]
        .as_str()
        .or_else(|| params["hash"].as_str())
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'fileHash'"))?;
    let file_name = params["fileName"]
        .as_str()
        .or_else(|| params["name"].as_str())
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'fileName'"))?;
    let file_size = params["fileSize"]
        .as_u64()
        .or_else(|| params["size"].as_u64())
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'fileSize'"))?;
    let file_path = params["filePath"]
        .as_str()
        .or_else(|| params["path"].as_str())
        .unwrap_or("");

    mule_network_policy::content_policy::validate_video_filename(file_name)
        .map_err(|e| JsonRpcError::invalid_params(&e.to_string()))?;

    let mut shared = mule_core::model::SharedFile::new(file_hash, file_name, file_size, file_path);
    {
        let mut dl_svc = state.downloads.lock().await;
        // eMule `UAPPref`: un nuevo recurso compartido inicia con prioridad «auto».
        if dl_svc.auto_up_priority_enabled() {
            shared.up_priority = "auto".to_string();
        }
        dl_svc.add_shared_file(&shared)?;
    }
    emit_shares_changed(state);
    Ok(crate::rpc::handlers::json_value(&shared))
}

pub async fn handle_shares_remove(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let params = params.ok_or_else(|| JsonRpcError::invalid_params("Missing params object"))?;
    let file_hash = params["fileHash"]
        .as_str()
        .or_else(|| params["hash"].as_str())
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'fileHash'"))?;
    let delete_file = params["deleteFile"]
        .as_bool()
        .or_else(|| params["delete_file"].as_bool())
        .unwrap_or(false);

    let removed = state
        .downloads
        .lock()
        .await
        .remove_shared_file(file_hash, delete_file)?;
    if removed {
        emit_shares_changed(state);
    }
    Ok(json!({ "removed": removed }))
}

/// `shares.rename` — renombra un archivo compartido completo (`{fileHash,
/// newName}`): archivo en disco + entrada en `shared_files` (y la descarga
/// completada asociada si existe).
pub async fn handle_shares_rename(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let params = params.ok_or_else(|| JsonRpcError::invalid_params("Missing params object"))?;
    let file_hash = params["fileHash"]
        .as_str()
        .or_else(|| params["hash"].as_str())
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'fileHash'"))?;
    let new_name = params["newName"]
        .as_str()
        .or_else(|| params["new_name"].as_str())
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'newName'"))?;

    state
        .downloads
        .lock()
        .await
        .rename_shared_file(file_hash, new_name)?;
    emit_shares_changed(state);
    Ok(json!({ "renamed": true }))
}

/// `shares.rescan` — vuelve a escanear el directorio de descargas configurado (Incoming),
/// registra los archivos nuevos encontrados como compartidos y elimina los compartidos cuyo archivo
/// haya sido borrado del disco, al igual que la recarga manual de la lista de archivos compartidos de eMule.
/// Respeta la exclusión voluntaria de `share_download_dir`.
pub async fn handle_shares_rescan(state: &AppState) -> Result<Value, JsonRpcError> {
    let dir = {
        let dl = state.downloads.lock().await;
        dl.get_setting("default_download_directory")?
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| state.config.default_download_dir.clone())
    };
    let mut report =
        crate::services::incoming_share::scan_download_dir_shares(&state.downloads, dir.clone())
            .await;

    // Re-compartir también los vídeos organizados de la biblioteca (Movies y Series)
    // que no estén aún registrados en `shared_files`.
    let movies_dir = state.effective_movies_dir().await;
    let series_dir = state.effective_series_dir().await;
    for lib_dir in [movies_dir, series_dir] {
        if lib_dir != dir && lib_dir.is_dir() {
            let lib_report = crate::services::incoming_share::scan_library_dir_shares(
                &state.downloads,
                lib_dir,
            )
            .await;
            report.added += lib_report.added;
        }
    }

    if report.added + report.removed > 0 {
        emit_shares_changed(state);
    }
    Ok(json!({
        "added": report.added,
        "removed": report.removed,
        "dir": dir.to_string_lossy(),
    }))
}

/// `shares.importKnownMet` — asistente de migración que importa el índice
/// `known.met` de eMule (`CKnownFileList::LoadKnownFiles`).
///
/// `{metPath, directory?, verify?}`: para cada archivo compartible encontrado
/// bajo `directory` (por defecto = directorio de descargas configurado), se aplica
/// el registro que coincide en `(fileName, fileSize)` — el archivo se comparte
/// bajo el hash de eMule sin recalcular el hash (`verify=false`, la ruta rápida
/// de migración) o tras una comparación real recalculando el hash (`verify=true`).
/// Los archivos ya compartidos que coinciden por hash solo se *enriquecen*
/// (`aich_root`, estadísticas de bytes subidos) — los ajustes de usuario se conservan.
/// Los hashes de partes, la raíz AICH, la prioridad de subida y las estadísticas de transferencia
/// se importan al igual que `LoadTagsFromFile` de eMule.
pub async fn handle_shares_import_known_met(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let params = params.ok_or_else(|| JsonRpcError::invalid_params("Missing params object"))?;
    let met_path = params["metPath"]
        .as_str()
        .or_else(|| params["path"].as_str())
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'metPath' parameter"))?;
    let verify = params["verify"].as_bool().unwrap_or(false);

    let dir = match params["directory"].as_str() {
        Some(d) => std::path::PathBuf::from(d),
        None => {
            let dl = state.downloads.lock().await;
            dl.get_setting("default_download_directory")?
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| state.config.default_download_dir.clone())
        }
    };

    let report = crate::services::known_met_import::import_known_met(
        &state.downloads,
        std::path::PathBuf::from(met_path),
        dir,
        verify,
    )
    .await?;
    if report.imported + report.enriched > 0 {
        let totals = {
            let dl = state.downloads.lock().await;
            dl.list_share_uploaded_bytes().unwrap_or_default()
        };
        state
            .inbound_listener
            .upload_manager()
            .set_file_upload_totals(totals);
        emit_shares_changed(state);
    }
    Ok(crate::rpc::handlers::json_value(&report))
}

pub async fn handle_shares_set_enabled(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let params = params.ok_or_else(|| JsonRpcError::invalid_params("Missing params object"))?;
    let file_hash = params["fileHash"]
        .as_str()
        .or_else(|| params["hash"].as_str())
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'fileHash'"))?;
    let enabled = params["enabled"].as_bool().unwrap_or(true);

    let mut dl_svc = state.downloads.lock().await;
    let mut file_opt = dl_svc.get_shared_file(file_hash)?;
    match file_opt {
        Some(ref mut sf) if sf.is_partial => {
            // Persistir un recurso compartido parcial transitorio congelaría su ruta
            // `.part` en `shared_files` y lo serviría más tarde como un archivo completo.
            // eMule no permite dejar de compartir un archivo de parte en curso.
            Err(JsonRpcError::business(
                "Cannot enable/disable a partial share (download in progress)",
            ))
        }
        Some(ref mut sf) => {
            sf.enabled = enabled;
            dl_svc.add_shared_file(sf)?;
            drop(dl_svc);
            emit_shares_changed(state);
            Ok(crate::rpc::handlers::json_value(&sf))
        }
        None => Err(JsonRpcError::business("Shared file not found")),
    }
}

/// `shares.setUploadPriority` — prioridad de subida de eMule para un archivo compartido:
/// "verylow" | "low" | "normal" | "high" | "veryhigh" | "powershare" |
/// "auto". "auto" es `m_bAutoUpPriority` de eMule: la prioridad efectiva
/// se recalcula según el número de clientes que descargan el archivo
/// (`UpdateAutoUpPriority`: >20 → low, >1 → normal, en caso contrario → high).
/// Ponderado en la puntuación de la cola de subida (semántica `GetFilePrioAsNumber`).
pub async fn handle_shares_set_upload_priority(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let params = params.ok_or_else(|| JsonRpcError::invalid_params("Missing params object"))?;
    let file_hash = params["fileHash"]
        .as_str()
        .or_else(|| params["hash"].as_str())
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'fileHash'"))?;
    let priority = params["priority"]
        .as_str()
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'priority'"))?
        .to_lowercase();
    match priority.as_str() {
        "verylow" | "low" | "normal" | "high" | "veryhigh" | "powershare" | "auto" => {}
        _ => return Err(JsonRpcError::invalid_params("Invalid priority")),
    }
    let mut dl_svc = state.downloads.lock().await;
    let mut file_opt = dl_svc.get_shared_file(file_hash)?;
    match file_opt {
        Some(ref mut sf) if sf.is_partial => Err(JsonRpcError::business(
            "Cannot set upload priority on a partial share (download in progress)",
        )),
        Some(ref mut sf) => {
            // Resolver y luego insertar/actualizar como setEnabled: también funciona en descargas
            // completadas que nunca fueron persistidas en `shared_files`.
            sf.up_priority = priority.clone();
            dl_svc.add_shared_file(sf)?;
            drop(dl_svc);
            emit_shares_changed(state);
            Ok(json!({ "ok": true, "fileHash": file_hash, "upPriority": priority }))
        }
        None => Err(JsonRpcError::business("Shared file not found")),
    }
}

/// `shares.setCategory` — asocia (o retira con `categoryId: null`) una
/// categoría a un archivo compartido. También funciona en compartidos
/// sintetizados desde una descarga (parcial o completada): la categoría de la
/// descarga es la que manda y se actualiza.
pub async fn handle_shares_set_category(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let params = params.ok_or_else(|| JsonRpcError::invalid_params("Missing params object"))?;
    let file_hash = params["fileHash"]
        .as_str()
        .or_else(|| params["hash"].as_str())
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'fileHash'"))?;
    let category_id = params["categoryId"].as_str().map(String::from);

    state
        .downloads
        .lock()
        .await
        .set_shared_file_category(file_hash, category_id)?;
    emit_shares_changed(state);
    Ok(json!({ "ok": true, "fileHash": file_hash }))
}

pub async fn handle_listener_start(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let port = params
        .as_ref()
        .and_then(|p| p["port"].as_u64())
        .unwrap_or(39735) as u16;

    let bind_ip = params
        .as_ref()
        .and_then(|p| p["bindIp"].as_str())
        .unwrap_or("127.0.0.1");

    let bind_addr: std::net::SocketAddr = format!("{bind_ip}:{port}")
        .parse()
        .map_err(|e| JsonRpcError::invalid_params(&format!("Invalid bind address: {e}")))?;

    let actual_addr = state
        .inbound_listener
        .start(bind_addr)
        .await
        .map_err(JsonRpcError::business)?;

    Ok(json!({
        "started": true,
        "listenAddress": actual_addr.to_string(),
    }))
}

pub async fn handle_listener_stop(state: &AppState) -> Result<Value, JsonRpcError> {
    state.inbound_listener.stop().await;
    Ok(json!({ "stopped": true }))
}

pub async fn handle_listener_status(state: &AppState) -> Result<Value, JsonRpcError> {
    let snap = state.inbound_listener.snapshot().await;
    Ok(crate::rpc::handlers::json_value(&snap))
}

pub async fn handle_uploads_list(state: &AppState) -> Result<Value, JsonRpcError> {
    let active_list = state
        .inbound_listener
        .upload_manager()
        .active_snapshots()
        .await;
    let queue = state.inbound_listener.upload_manager().list_queue().await;
    Ok(json!({
        "active": active_list,
        "queued": queue,
    }))
}

pub async fn handle_uploads_status(state: &AppState) -> Result<Value, JsonRpcError> {
    let active = state
        .inbound_listener
        .upload_manager()
        .active_snapshot()
        .await;
    Ok(serde_json::to_value(active).unwrap_or(Value::Null))
}

pub async fn handle_uploads_cancel(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let params = params.ok_or_else(|| JsonRpcError::invalid_params("Missing params object"))?;
    let client_address = params["clientAddress"]
        .as_str()
        .or_else(|| params["address"].as_str())
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'clientAddress'"))?;

    state
        .inbound_listener
        .upload_manager()
        .release_slot(client_address)
        .await;

    Ok(json!({ "cancelled": true }))
}

pub async fn handle_identity_status(state: &AppState) -> Result<Value, JsonRpcError> {
    let id_guard = state.identity.lock().await;
    let status = crate::rpc::handlers::json_value(&id_guard.status());
    let sui = crate::rpc::handlers::json_value(&state.sui_stats.snapshot());
    match status {
        Value::Object(mut m) => {
            m.insert("sui".to_string(), sui);
            Ok(Value::Object(m))
        }
        other => Ok(json!({ "identity": other, "sui": sui })),
    }
}

pub async fn handle_identity_rotate(state: &AppState) -> Result<Value, JsonRpcError> {
    let status = state
        .rotate_identity()
        .await
        .map_err(JsonRpcError::business)?;
    Ok(crate::rpc::handlers::json_value(&status))
}

/// `identity.importEmuleIdentity` — importa una identidad de eMule para que los
/// créditos otorgados por los pares se mantengan (`CPreferences::Init` +
/// clave criptográfica `CEncryption`):
/// - `cryptkeyPath` — `cryptkey.dat` de eMule (clave privada RSA-384 en Base64).
/// - `preferencesDatPath` — `preferences.dat` de eMule; solo se lee el prefijo
///   del hash de usuario `Preferences_Ext_Struct`
///   (`Preferences.h:78-86`).
/// - `replace` — requerido cuando los archivos de destino ya existen;
///   sobrescribir una identidad descarta los créditos asociados a ella.
///
/// La nueva identidad se propaga en vivo (userhash de saludo, clave SUI, KadID).
pub async fn handle_identity_import_emule(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let params = params.as_ref();
    let cryptkey = params
        .and_then(|p| p["cryptkeyPath"].as_str())
        .map(std::path::PathBuf::from);
    let preferences = params
        .and_then(|p| p["preferencesDatPath"].as_str())
        .map(std::path::PathBuf::from);
    if cryptkey.is_none() && preferences.is_none() {
        return Err(JsonRpcError::invalid_params(
            "Provide 'cryptkeyPath' and/or 'preferencesDatPath'",
        ));
    }
    let replace = params.and_then(|p| p["replace"].as_bool()).unwrap_or(false);
    let report = state
        .import_emule_identity(cryptkey.as_deref(), preferences.as_deref(), replace)
        .await
        .map_err(JsonRpcError::business)?;
    Ok(crate::rpc::handlers::json_value(&report))
}

pub async fn handle_credits_list(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let limit = params
        .as_ref()
        .and_then(|p| p["limit"].as_u64())
        .unwrap_or(50) as usize;
    let limit = limit.clamp(1, 500);

    let credits = state.downloads.lock().await.list_peer_credits(limit)?;
    let credit_list: Vec<Value> = credits
        .into_iter()
        .map(|c| {
            json!({
                "pubkeyHash": c.pubkey_hash,
                "pubkeyHex": c.pubkey_hex,
                "uploadedBytes": c.uploaded_bytes,
                "downloadedBytes": c.downloaded_bytes,
                "creditMultiplier": c.credit_multiplier(),
                "firstSeenUnixMs": c.first_seen_unix_ms,
                "lastSeenUnixMs": c.last_seen_unix_ms,
            })
        })
        .collect();

    Ok(json!({
        "credits": credit_list,
        "total": credit_list.len(),
    }))
}

pub async fn handle_credits_stats(state: &AppState) -> Result<Value, JsonRpcError> {
    let credits = state.downloads.lock().await.list_peer_credits(1000)?;
    let total_peers = credits.len();
    let mut total_uploaded_bytes = 0u64;
    let mut total_downloaded_bytes = 0u64;
    let mut active_credited_peers = 0;

    for c in &credits {
        total_uploaded_bytes = total_uploaded_bytes.saturating_add(c.uploaded_bytes);
        total_downloaded_bytes = total_downloaded_bytes.saturating_add(c.downloaded_bytes);
        if c.uploaded_bytes > 0 || c.downloaded_bytes > 0 {
            active_credited_peers += 1;
        }
    }

    Ok(json!({
        "totalPeers": total_peers,
        "totalUploadedBytes": total_uploaded_bytes,
        "totalDownloadedBytes": total_downloaded_bytes,
        "activeCreditedPeers": active_credited_peers,
    }))
}

/// `credits.importClientsMet` — `CClientCreditsList::LoadList`: importa
/// un archivo de créditos `clients.met` de eMule. Las entradas contienen la clave
/// pública RSA del par (`abySecureIdent`) — los créditos se indexan por `MD4(pubkey)` en nuestro
/// modelo, reclamables bajo identificación segura; las entradas sin una
/// clave pública guardada o con más de 150 días de antigüedad se omiten, al igual
/// que en eMule (`ClientCredits.cpp:207-213`).
/// Parámetros: `metPath` (requerido).
pub async fn handle_credits_import_clients_met(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let met_path = params
        .as_ref()
        .and_then(|p| p["metPath"].as_str())
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'metPath'"))?;
    let report = state
        .downloads
        .lock()
        .await
        .import_clients_met(std::path::Path::new(met_path))?;
    Ok(crate::rpc::handlers::json_value(&report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mule_core::model::SharedFile;

    #[test]
    fn compute_p2p_ratio_healthy_and_ud_limit() {
        let mut sf = SharedFile::new("hash1", "pelicula.mkv", 2_000, "/tmp/pelicula.mkv");
        sf.uploaded_bytes = 3_000;
        let summary = compute_p2p_ratio_summary(&[sf], 4_000, 2_000, 10 * 1024, 40 * 1024);
        assert_eq!(summary.p2p_ratio, Some(2.0));
        assert!((summary.library_ratio - 1.5).abs() < f64::EPSILON);
        assert_eq!(summary.health, "healthy");
        assert!(summary.ud_ratio_limit_active);
    }

    #[test]
    fn compute_p2p_ratio_warning_and_low_tiers() {
        let mut sf = SharedFile::new("hash2", "serie.mkv", 2_000, "/tmp/serie.mkv");
        sf.uploaded_bytes = 1_200;

        let warn = compute_p2p_ratio_summary(&[sf.clone()], 1_200, 2_000, 25 * 1024, 0);
        assert_eq!(warn.health, "warning");
        assert!(!warn.ud_ratio_limit_active);

        sf.uploaded_bytes = 400;
        let low = compute_p2p_ratio_summary(&[sf], 400, 2_000, 0, 0);
        assert_eq!(low.health, "low");
        assert!(!low.ud_ratio_limit_active);
    }

    #[test]
    fn compute_p2p_ratio_falls_back_to_library_when_no_downloads() {
        let mut sf = SharedFile::new("hash3", "doc.mkv", 1_000, "/tmp/doc.mkv");
        sf.uploaded_bytes = 1_270;
        let summary = compute_p2p_ratio_summary(&[sf], 0, 0, 0, 0);
        assert_eq!(summary.p2p_ratio, None);
        assert_eq!(summary.uploaded_bytes, 1_270);
        assert!((summary.library_ratio - 1.27).abs() < 1e-6);
        assert_eq!(summary.health, "healthy");
    }
}
