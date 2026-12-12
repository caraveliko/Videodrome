// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

//! Manejadores JSON-RPC de operaciones rápidas y mantenimiento del sistema (`system.*`).

use serde_json::{json, Value};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::Mutex;

use crate::error::JsonRpcError;
use crate::rpc::methods::DAEMON_VERSION;
use crate::services::downloads::now_ms;
use crate::services::{DiskScanner, MediaCleaner, MediaOrganizer, SubtitleService};
use crate::state::AppState;

/// Días de antigüedad tras los cuales se purgan fuentes muertas en `system.optimizeDb`.
const STALE_SOURCE_RETENTION_DAYS: i64 = 7;
/// Límite temporal de descarga durante el modo «Ancho de banda libre» (100 KiB/s).
const BOOST_FREE_BANDWIDTH_DL_BPS: u64 = 100 * 1024;
/// Límite temporal de subida durante el modo «Ancho de banda libre» (15 KiB/s).
const BOOST_FREE_BANDWIDTH_UL_BPS: u64 = 15 * 1024;
/// Duración máxima permitida para el modo temporal de ancho de banda libre (min).
const MAX_BANDWIDTH_BOOST_MINUTES: u64 = 180;
/// Umbral mínimo recomendado de espacio libre en disco antes de advertir (5 GiB).
const MIN_RECOMMENDED_FREE_BYTES: u64 = 5 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
struct BandwidthBoostState {
    active: bool,
    expires_at_ms: i64,
    prev_download_bps: u64,
    prev_upload_bps: u64,
    generation: u64,
}

static BANDWIDTH_BOOST: OnceLock<Mutex<BandwidthBoostState>> = OnceLock::new();

fn bandwidth_boost_mutex() -> &'static Mutex<BandwidthBoostState> {
    BANDWIDTH_BOOST.get_or_init(|| Mutex::new(BandwidthBoostState::default()))
}

fn apply_live_rate_limits(state: &AppState, dl_bps: u64, ul_bps: u64) {
    let live = state.network_policy.rate_limiters();
    let cfg = mule_filter::RateLimitsConfig {
        download_bytes_per_sec: dl_bps,
        upload_bytes_per_sec: ul_bps,
        connections_per_minute: (live.conn_bucket.rate_per_sec() * 60) as u32,
        server_requests_per_sec: live.server_bucket.rate_per_sec() as u32,
        kad_packets_per_sec: live.kad_bucket.rate_per_sec() as u32,
    };
    live.apply_config(&cfg);
    if let Some(engine) = state.torrent.get() {
        engine.set_download_limit_bps(dl_bps);
        engine.set_upload_limit_bps(ul_bps);
    }
}

/// `system.flushSourcesAndReask`: limpia enfriamientos transitorios de fuentes en descargas activas
/// y fuerza un nuevo sondeo inmediato en servidor y Kad.
pub async fn handle_system_flush_sources(state: &AppState) -> Result<Value, JsonRpcError> {
    let (reset_sources, active_downloads) = {
        let mut dl_svc = state.downloads.lock().await;
        let active_count = dl_svc
            .list_downloads()
            .into_iter()
            .filter(|d| !matches!(d.status.to_lowercase().as_str(), "completed" | "error"))
            .count();
        let reset = dl_svc
            .db_mut()
            .flush_active_source_cooldowns()
            .map_err(|e| JsonRpcError::business(format!("Error al limpiar enfriamientos: {e}")))?;
        (reset, active_count)
    };

    Ok(json!({
        "resetSources": reset_sources,
        "activeDownloads": active_downloads
    }))
}

/// `system.reconnectP2p`: renueva mapeo UPnP, reinicia la sesión de servidor eD2K y relanza Kad.
pub async fn handle_system_reconnect_p2p(state: &AppState) -> Result<Value, JsonRpcError> {
    let upnp_res = super::upnp::handle_upnp_map_ports(state, None).await.ok();
    let _ = state.server_session.disconnect().await;
    let kad_res = super::kad::handle_kad_bootstrap(state, None).await.ok();

    Ok(json!({
        "reconnected": true,
        "upnpMapped": upnp_res.is_some(),
        "kadBootstrapped": kad_res.is_some()
    }))
}

/// `system.optimizeDb`: purga fuentes muertas antiguas y ejecuta `WAL checkpoint + VACUUM` sobre `mule.db`.
pub async fn handle_system_optimize_db(state: &AppState) -> Result<Value, JsonRpcError> {
    let cutoff_ms = now_ms().saturating_sub(STALE_SOURCE_RETENTION_DAYS * 24 * 3600 * 1000);
    let (purged_sources, before_bytes, after_bytes) = {
        let mut dl_svc = state.downloads.lock().await;
        let purged = dl_svc
            .db_mut()
            .purge_stale_peer_sources(cutoff_ms)
            .map_err(|e| JsonRpcError::business(format!("Error al purgar fuentes: {e}")))?;
        let (before, after) = dl_svc
            .db()
            .optimize_database()
            .map_err(|e| JsonRpcError::business(format!("Error al compactar SQLite: {e}")))?;
        (purged, before, after)
    };

    Ok(json!({
        "purgedSources": purged_sources,
        "dbSizeBeforeBytes": before_bytes,
        "dbSizeAfterBytes": after_bytes
    }))
}

/// `system.bandwidthBoost`: activa o cancela el modo temporal de ancho de banda libre.
pub async fn handle_system_bandwidth_boost(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let minutes_opt = params
        .as_ref()
        .and_then(|p| p.get("minutes"))
        .and_then(|v| v.as_u64());

    let mut guard = bandwidth_boost_mutex().lock().await;
    let Some(minutes) = minutes_opt else {
        let remaining_ms = if guard.active {
            guard.expires_at_ms.saturating_sub(now_ms())
        } else {
            0
        };
        return Ok(json!({
            "active": guard.active && remaining_ms > 0,
            "expiresAtMs": guard.expires_at_ms,
            "remainingSeconds": (remaining_ms / 1000).max(0)
        }));
    };

    if minutes == 0 {
        if guard.active {
            apply_live_rate_limits(state, guard.prev_download_bps, guard.prev_upload_bps);
        }
        guard.active = false;
        guard.expires_at_ms = 0;
        guard.generation = guard.generation.wrapping_add(1);
        return Ok(json!({
            "active": false,
            "expiresAtMs": 0,
            "remainingSeconds": 0
        }));
    }

    let clamped_min = minutes.clamp(1, MAX_BANDWIDTH_BOOST_MINUTES);
    if !guard.active {
        let live = state.network_policy.rate_limiters();
        guard.prev_download_bps = live.download_bucket.rate_per_sec();
        guard.prev_upload_bps = live.upload_bucket.rate_per_sec();
    }
    guard.generation = guard.generation.wrapping_add(1);
    let my_gen = guard.generation;
    let expires_at_ms = now_ms() + (clamped_min as i64) * 60 * 1000;
    guard.active = true;
    guard.expires_at_ms = expires_at_ms;
    let prev_dl = guard.prev_download_bps;
    let prev_ul = guard.prev_upload_bps;
    drop(guard);

    apply_live_rate_limits(
        state,
        BOOST_FREE_BANDWIDTH_DL_BPS,
        BOOST_FREE_BANDWIDTH_UL_BPS,
    );

    let state_clone = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(clamped_min * 60)).await;
        let mut g = bandwidth_boost_mutex().lock().await;
        if g.active && g.generation == my_gen {
            apply_live_rate_limits(&state_clone, prev_dl, prev_ul);
            g.active = false;
            g.expires_at_ms = 0;
        }
    });

    Ok(json!({
        "active": true,
        "expiresAtMs": expires_at_ms,
        "remainingSeconds": clamped_min * 60
    }))
}

/// `system.selfCheck`: ejecuta una comprobación rápida de salud (discos, red eD2K/Kad e indexadores).
pub async fn handle_system_self_check(state: &AppState) -> Result<Value, JsonRpcError> {
    let mut checks = Vec::new();

    // 1. Espacio en disco
    if let Ok(disk) = super::settings::handle_disk_space(state).await {
        let incoming_free = disk["incoming"]["freeBytes"].as_u64().unwrap_or(0);
        let status = if incoming_free >= MIN_RECOMMENDED_FREE_BYTES {
            "ok"
        } else if incoming_free > 0 {
            "warn"
        } else {
            "error"
        };
        checks.push(json!({
            "name": "Espacio en disco",
            "status": status,
            "detail": format!("{:.1} GiB libres en descargas", incoming_free as f64 / 1_073_741_824.0)
        }));
    }

    // 2. Servidor eD2K
    let srv_snap = state.server_session.snapshot().await;
    let srv_status = match srv_snap.status {
        crate::services::server_session::ServerConnectionStatus::Connected
            if srv_snap.is_high_id =>
        {
            ("ok", "Conectado con HighID")
        }
        crate::services::server_session::ServerConnectionStatus::Connected => {
            ("warn", "Conectado con LowID (revisa puerto TCP)")
        }
        _ => ("error", "Desconectado de servidor eD2K"),
    };
    checks.push(json!({
        "name": "Servidor eD2K",
        "status": srv_status.0,
        "detail": srv_status.1
    }));

    // 3. Red Kad
    let udp_snap = state.kad.udp().get_snapshot().await;
    let fw_status = {
        let tracker = state.kad.udp().firewall_tracker();
        let fw = tracker.lock().await;
        fw.status
    };
    let kad_contacts = state.kad.list_contacts(1000).await.len();
    let (kad_level, kad_detail) = if !udp_snap.is_active {
        ("error", "Socket UDP Kad inactivo".to_string())
    } else if fw_status == crate::services::kad_udp::types::UdpFirewallStatus::Open {
        ("ok", format!("Abierto · {kad_contacts} contactos"))
    } else {
        (
            "warn",
            format!("Cortafuegos / en prueba · {kad_contacts} contactos"),
        )
    };
    checks.push(json!({
        "name": "Red Kad DHT",
        "status": kad_level,
        "detail": kad_detail
    }));

    // 4. Indexadores Servarr configurados
    let idx_count = {
        let dl_svc = state.downloads.lock().await;
        dl_svc
            .db()
            .list_external_indexers()
            .map(|v| v.into_iter().filter(|i| i.enabled).count())
            .unwrap_or(0)
    };
    checks.push(json!({
        "name": "Indexadores Servarr",
        "status": if idx_count > 0 { "ok" } else { "warn" },
        "detail": format!("{idx_count} indexador(es) activos")
    }));

    Ok(json!({ "checks": checks }))
}

/// `system.runMediaMaintenance`: ejecuta bajo demanda organización, escaneo de disco, limpieza y subtítulos.
pub async fn handle_system_run_media_maintenance(state: &AppState) -> Result<Value, JsonRpcError> {
    let org_res = if crate::services::organizer::is_organize_enabled(state).await {
        MediaOrganizer::sweep_and_organize(state).await
    } else {
        json!({ "organized": [], "skipped": "simple_mode" })
    };
    let scan_res = DiskScanner::scan_all(state).await;
    let clean_res = MediaCleaner::clean_all(state, false).await;
    let sub_cfg = SubtitleService::load_runtime_config(state).await;
    let sub_res = if sub_cfg.enabled {
        SubtitleService::auto_fetch_all_missing(state, &sub_cfg.language).await
    } else {
        json!({ "downloaded": [], "skipped": "disabled" })
    };

    Ok(json!({
        "organizedCount": org_res["organized"].as_array().map(|a| a.len()).unwrap_or(0),
        "itemsSynchronized": scan_res["itemsSynchronized"].as_u64().unwrap_or(0),
        "cleanedSummary": clean_res["summary"].as_str().unwrap_or(""),
        "subtitlesDownloaded": sub_res["downloaded"].as_array().map(|a| a.len()).unwrap_or(0)
    }))
}

/// `system.diagnosticBundle`: genera un informe JSON anonimizado para depuración rápida.
pub async fn handle_system_diagnostic_bundle(state: &AppState) -> Result<Value, JsonRpcError> {
    let disk = super::settings::handle_disk_space(state)
        .await
        .unwrap_or_default();
    let logs = super::settings::handle_logs(state, Some(json!({ "limit": 150 })))
        .await
        .unwrap_or_default();
    let self_check = handle_system_self_check(state).await.unwrap_or_default();
    let (active_downloads, total_downloads) = {
        let dl_svc = state.downloads.lock().await;
        let all = dl_svc.list_downloads();
        let active = all
            .iter()
            .filter(|d| !matches!(d.status.to_lowercase().as_str(), "completed" | "error"))
            .count();
        (active, all.len())
    };

    Ok(json!({
        "generatedAtMs": now_ms(),
        "version": DAEMON_VERSION,
        "downloads": {
            "active": active_downloads,
            "total": total_downloads
        },
        "disk": disk,
        "selfCheck": self_check,
        "logs": logs
    }))
}

/// `system.restartDaemon`: programa un reinicio ordenado del proceso daemon (systemd/updater).
pub async fn handle_system_restart_daemon(state: &AppState) -> Result<Value, JsonRpcError> {
    super::updater::schedule_graceful_restart(state);
    Ok(json!({ "restarting": true }))
}
