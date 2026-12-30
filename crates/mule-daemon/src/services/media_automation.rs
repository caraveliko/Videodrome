// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

use std::path::Path;
use std::time::Duration;
use tokio::task::JoinHandle;
use tracing::info;

use crate::services::notifications::{
    NotificationCategory, NotificationEventInput, NotificationKind, NotificationSeverity,
};
use crate::services::{
    AutoGrabber, IndexerAggregator, MediaCleaner, MediaOrganizer, SubtitleService,
};
use crate::state::AppState;

/// Número máximo de títulos incluidos de forma explícita en el resumen de biblioteca lista.
const MAX_MEDIA_SUMMARY_TITLES: usize = 3;
/// Cadencia de comprobación periódica de AutoGrabber (autocuración + rellenado de cola): 20 minutos.
const AUTO_GRAB_TICK_SECS: u64 = 1200;

fn extract_organized_titles(org_res: &serde_json::Value) -> Vec<String> {
    org_res["organized"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|entry| entry.get("target").and_then(|v| v.as_str()))
                .filter_map(|target| Path::new(target).file_stem().and_then(|s| s.to_str()))
                .map(mule_format::fix_mojibake)
                .collect()
        })
        .unwrap_or_default()
}

async fn emit_media_ready_notification(
    state: &AppState,
    org_res: &serde_json::Value,
    sub_res: &serde_json::Value,
) {
    let titles = extract_organized_titles(org_res);
    if titles.is_empty() {
        return;
    }

    let sub_count = sub_res["downloaded"]
        .as_array()
        .map(|arr| arr.len())
        .unwrap_or(0);
    let sub_suffix = if sub_count > 0 {
        format!(" · {sub_count} subtítulo(s) ES descargado(s)")
    } else {
        " · Biblioteca actualizada".to_string()
    };

    let (title, body) = if titles.len() == 1 {
        (
            "Listo para ver".to_string(),
            format!("{}{sub_suffix}", titles[0]),
        )
    } else {
        let preview: Vec<&str> = titles
            .iter()
            .take(MAX_MEDIA_SUMMARY_TITLES)
            .map(String::as_str)
            .collect();
        let extra = titles.len().saturating_sub(MAX_MEDIA_SUMMARY_TITLES);
        let list_text = if extra > 0 {
            format!("{} y {extra} más", preview.join(", "))
        } else {
            preview.join(", ")
        };
        (
            format!("{} títulos listos en tu biblioteca", titles.len()),
            format!("{list_text}{sub_suffix}"),
        )
    };

    let first_dl_id = org_res["organized"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|entry| entry.get("downloadId"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let resolved_media_id = if let Some(ref dl_id) = first_dl_id {
        let dl_svc = state.downloads.lock().await;
        let db = dl_svc.db();
        if let Ok(Some(m)) = db.find_media_by_download_id(dl_id) {
            Some(m.id)
        } else if let Ok(Some(ep)) = db.find_episode_by_download_id(dl_id) {
            Some(ep.media_id)
        } else {
            None
        }
    } else {
        None
    };

    let mut metadata = serde_json::json!({
        "organizedCount": titles.len(),
        "subtitlesCount": sub_count,
    });
    if let Some(mid) = resolved_media_id {
        metadata["mediaId"] = serde_json::json!(mid);
    }
    if let Some(dl_id) = first_dl_id {
        metadata["downloadId"] = serde_json::json!(dl_id);
    }

    let _ = state
        .notifications
        .notify(
            state,
            NotificationEventInput {
                kind: NotificationKind::MediaReady,
                severity: NotificationSeverity::Success,
                category: NotificationCategory::Media,
                title,
                body,
                metadata: Some(metadata),
                dedupe_key: None,
                cooldown_secs: 0,
            },
        )
        .await;
}

/// Construye una etiqueta legible de origen a partir del indexador o protocolo de captura.
fn format_grab_source_label(item: &serde_json::Value) -> Option<String> {
    let indexer = item["indexerName"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let protocol = item["protocol"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (indexer, protocol) {
        (Some(idx), Some(proto)) if !idx.eq_ignore_ascii_case(proto) => {
            Some(format!("vía {idx} ({proto})"))
        }
        (Some(idx), _) => Some(format!("vía {idx}")),
        (None, Some(proto)) => Some(format!("vía {}", proto.to_uppercase())),
        (None, None) => None,
    }
}

/// Formatea los detalles técnicos de un lanzamiento capturado (nombre, calidad, idioma, origen).
fn format_grab_details_body(item: &serde_json::Value) -> String {
    let mut parts = Vec::new();
    if let Some(rel) = item["release"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(rel.to_string());
    }
    if let Some(q) = item["quality"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("unknown"))
    {
        parts.push(q.to_string());
    }
    if let Some(lang) = item["language"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("unknown"))
    {
        parts.push(lang.to_string());
    }
    if let Some(src) = format_grab_source_label(item) {
        parts.push(src);
    }
    if parts.is_empty() {
        "Descarga iniciada automáticamente.".to_string()
    } else {
        parts.join(" · ")
    }
}

async fn emit_media_grabbed_notification(state: &AppState, grab_res: &serde_json::Value) {
    let empty_vec = Vec::new();
    let movies = grab_res["grabbedMovies"].as_array().unwrap_or(&empty_vec);
    let eps = grab_res["grabbedEpisodes"].as_array().unwrap_or(&empty_vec);
    let total = movies.len() + eps.len();
    if total == 0 {
        return;
    }

    let (title, body, primary_item) = if movies.len() == 1 && eps.is_empty() {
        let m = &movies[0];
        let media_title = m["title"].as_str().unwrap_or("Película");
        let is_upgrade = m["isUpgrade"].as_bool().unwrap_or(false);
        let prefix = if is_upgrade {
            "Mejora capturada"
        } else {
            "Película capturada"
        };
        (
            format!("{prefix}: {media_title}"),
            format_grab_details_body(m),
            Some(m),
        )
    } else if eps.len() == 1 && movies.is_empty() {
        let e = &eps[0];
        let series = e["series"].as_str().unwrap_or("Serie");
        let season = e["season"].as_u64().unwrap_or(0);
        let ep_num = e["episode"].as_u64().unwrap_or(0);
        (
            format!("Episodio capturado: {series} S{season:02}E{ep_num:02}"),
            format_grab_details_body(e),
            Some(e),
        )
    } else {
        let mut summaries = Vec::new();
        for m in movies.iter().take(3) {
            let t = m["title"].as_str().unwrap_or("Película");
            let q = m["quality"].as_str().filter(|s| !s.is_empty());
            summaries.push(match q {
                Some(qual) => format!("{t} ({qual})"),
                None => t.to_string(),
            });
        }
        for e in eps.iter().take(3usize.saturating_sub(summaries.len())) {
            let s = e["series"].as_str().unwrap_or("Serie");
            let sn = e["season"].as_u64().unwrap_or(0);
            let en = e["episode"].as_u64().unwrap_or(0);
            summaries.push(format!("{s} S{sn:02}E{en:02}"));
        }
        let suffix = if total > summaries.len() {
            format!(" (+{} más)", total - summaries.len())
        } else {
            String::new()
        };
        let first = movies.first().or_else(|| eps.first());
        (
            format!("Auto-captura: {total} título(s) en marcha"),
            format!("{}{suffix}", summaries.join(", ")),
            first,
        )
    };

    let mut metadata = serde_json::json!({
        "movies": movies.len(),
        "episodes": eps.len(),
    });
    if let Some(item) = primary_item {
        if let Some(mid) = item["mediaId"].as_str().filter(|s| !s.is_empty()) {
            metadata["mediaId"] = serde_json::json!(mid);
        }
        if let Some(dl_id) = item["downloadId"].as_str().filter(|s| !s.is_empty()) {
            metadata["downloadId"] = serde_json::json!(dl_id);
        }
        if let Some(q) = item["quality"].as_str().filter(|s| !s.is_empty()) {
            metadata["quality"] = serde_json::json!(q);
        }
        if let Some(idx) = item["indexerName"].as_str().filter(|s| !s.is_empty()) {
            metadata["indexerName"] = serde_json::json!(idx);
        }
    }

    let _ = state
        .notifications
        .notify(
            state,
            NotificationEventInput {
                kind: NotificationKind::MediaGrabbed,
                severity: NotificationSeverity::Info,
                category: NotificationCategory::Media,
                title,
                body,
                metadata: Some(metadata),
                dedupe_key: None,
                cooldown_secs: 0,
            },
        )
        .await;
}

/// Reclasifica localmente al arranque los títulos en 'wanted' o 'unreleased' (películas y series)
/// según sus fechas, estado de lanzamiento y episodios guardados, sin tráfico de red.
async fn reconcile_unreleased_library_statuses(state: &AppState) {
    let today = time::OffsetDateTime::now_utc().date();
    let today_str = format!("{today}");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);

    let dl_svc = state.downloads.lock().await;
    let Ok(items) = dl_svc.db().list_media_items(None, None) else {
        return;
    };

    let mut updated_count = 0usize;
    for item in items {
        if item.status != "wanted" && item.status != "unreleased" {
            continue;
        }
        let avail = if item.media_type == "movie" {
            crate::services::media_metadata::evaluate_movie_availability(
                item.year,
                item.release_date.as_deref(),
                item.digital_release_date.as_deref(),
                item.release_status.as_deref(),
                &today_str,
            )
        } else if item.media_type == "tv" {
            let episodes = dl_svc
                .db()
                .get_episodes_for_media(&item.id)
                .unwrap_or_default();
            let ep_dates: Vec<Option<&str>> =
                episodes.iter().map(|e| e.air_date.as_deref()).collect();
            crate::services::media_metadata::evaluate_series_availability(
                item.year,
                item.release_date.as_deref(),
                item.release_status.as_deref(),
                &ep_dates,
                &today_str,
            )
        } else {
            continue;
        };

        if avail.recommended_status != item.status {
            let _ = dl_svc.db().update_media_release_info(
                &item.id,
                item.year,
                item.release_date.as_deref(),
                item.digital_release_date.as_deref(),
                item.release_status.as_deref(),
                Some(avail.recommended_status),
                now,
            );
            updated_count += 1;
        }
    }

    if updated_count > 0 {
        info!(
            "[MEDIA_AUTOMATION] Reclasificados {} título(s) entre 'wanted' y 'unreleased' al arrancar",
            updated_count
        );
    }
}

pub struct MediaAutomation;

impl MediaAutomation {
    /// Inicia el bucle autónomo en segundo plano para la gestión multimedia
    pub fn start(state: AppState) -> JoinHandle<()> {
        tokio::spawn(async move {
            info!("[MEDIA_AUTOMATION] Autonomous background media service started (cadence: 1 hour + reactive on download completion)");

            reconcile_unreleased_library_statuses(&state).await;

            let mut event_rx = state.event_tx.subscribe();

            // Retardo inicial de 45 segundos tras el arranque para permitir que el enjambre, las descargas y el RPC se estabilicen
            tokio::time::sleep(Duration::from_secs(45)).await;

            let mut ticker = tokio::time::interval(Duration::from_secs(3600));
            let mut autograb_ticker =
                tokio::time::interval(Duration::from_secs(AUTO_GRAB_TICK_SECS));
            autograb_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut cycle_counter: u32 = 0;

            loop {
                tokio::select! {
                    _ = autograb_ticker.tick() => {
                        let aggregator = IndexerAggregator::new();
                        let grab_res = AutoGrabber::run_auto_grab_round(&state, &aggregator, false).await;
                        let healed = grab_res["healedDownloads"].as_array().map(|a| a.len()).unwrap_or(0);
                        let movies = grab_res["grabbedMovies"].as_array().map(|a| a.len()).unwrap_or(0);
                        let eps = grab_res["grabbedEpisodes"].as_array().map(|a| a.len()).unwrap_or(0);
                        if healed > 0 || movies > 0 || eps > 0 {
                            info!(
                                "[MEDIA_AUTOMATION] AutoGrab tick: healed={}, grabbedMovies={}, grabbedEpisodes={}",
                                healed, movies, eps
                            );
                            if movies > 0 || eps > 0 {
                                emit_media_grabbed_notification(&state, &grab_res).await;
                            }
                        }
                    }
                    _ = ticker.tick() => {
                        let is_deep_scan_cycle = cycle_counter.is_multiple_of(6);
                        cycle_counter = cycle_counter.wrapping_add(1);

                        info!(
                            "[MEDIA_AUTOMATION] Running autonomous media maintenance cycle (deep_scan={})...",
                            is_deep_scan_cycle
                        );

                        // 1. Organizar descargas completadas en la biblioteca (si no está en Modo Simple)
                        let org_res = if crate::services::organizer::is_organize_enabled(&state).await {
                            MediaOrganizer::sweep_and_organize(&state).await
                        } else {
                            serde_json::json!({ "organized": [], "skipped": "simple_mode" })
                        };
                        let organized_count = org_res["organized"].as_array().map(|a| a.len()).unwrap_or(0);
                        if organized_count > 0 {
                            info!("[MEDIA_AUTOMATION] Organized {} completed items", organized_count);
                        }

                        // 2. Escaneo profundo y limpieza del NAS solo cada 6 horas o al arrancar (ahorra E/S de red y RAM del NAS)
                        if is_deep_scan_cycle {
                            let scan_res = crate::services::DiskScanner::scan_all(&state).await;
                            info!("[MEDIA_AUTOMATION] Deep NAS disk scan pass completed: {}", scan_res);

                            let clean_res = MediaCleaner::clean_all(&state, false).await;
                            if let Some(summary) = clean_res["summary"].as_str() {
                                info!("[MEDIA_AUTOMATION] Deep cleanup cycle: {}", summary);
                            }
                        }

                        // 3. Obtener subtítulos faltantes mediante el motor nativo de OpenSubtitles si está habilitado
                        let sub_cfg = SubtitleService::load_runtime_config(&state).await;
                        let sub_res = if sub_cfg.enabled {
                            SubtitleService::auto_fetch_all_missing(&state, &sub_cfg.language).await
                        } else {
                            serde_json::json!({ "downloaded": [], "skipped": "disabled" })
                        };
                        if let Some(arr) = sub_res["downloaded"].as_array() {
                            if !arr.is_empty() {
                                info!("[MEDIA_AUTOMATION] Downloaded {} missing subtitles", arr.len());
                            }
                        }

                        if organized_count > 0 {
                            emit_media_ready_notification(&state, &org_res, &sub_res).await;
                        }

                        // 4. Capturar automáticamente películas deseadas y episodios emitidos
                        let aggregator = IndexerAggregator::new();
                        let grab_res = AutoGrabber::run_auto_grab_round(&state, &aggregator, false).await;
                        let movies = grab_res["grabbedMovies"].as_array().map(|a| a.len()).unwrap_or(0);
                        let eps = grab_res["grabbedEpisodes"].as_array().map(|a| a.len()).unwrap_or(0);
                        if movies > 0 || eps > 0 {
                            info!("[MEDIA_AUTOMATION] Auto-grabbed {} movies and {} episodes", movies, eps);
                            emit_media_grabbed_notification(&state, &grab_res).await;
                        }
                    }
                    Ok(event_str) = event_rx.recv() => {
                        // Comprobar si el evento corresponde a una descarga completada
                        if event_str.contains("\"DownloadCompleted\"") || event_str.contains("\"downloadCompleted\"") {
                            info!("[MEDIA_AUTOMATION] Reactive trigger: download completed, linking to library immediately...");
                            tokio::time::sleep(Duration::from_millis(500)).await;
                            let org_res = MediaOrganizer::sweep_and_organize(&state).await;
                            if let Some(arr) = org_res["organized"].as_array() {
                                if !arr.is_empty() {
                                    info!("[MEDIA_AUTOMATION] Reactively organized {} completed items into library", arr.len());
                                }
                            }
                            // Limpiar duplicados y residuos de forma reactiva
                            let _ = MediaCleaner::clean_all(&state, false).await;
                            // Obtener automáticamente subtítulos faltantes para medios recién vinculados
                            let sub_cfg = SubtitleService::load_runtime_config(&state).await;
                            let sub_res = if sub_cfg.enabled {
                                SubtitleService::auto_fetch_all_missing(&state, &sub_cfg.language).await
                            } else {
                                serde_json::json!({ "downloaded": [], "skipped": "disabled" })
                            };
                            emit_media_ready_notification(&state, &org_res, &sub_res).await;

                            // Rellenar de forma ligera únicamente las series con cola baja que tengan capítulos emitidos pendientes.
                            let state_grab = state.clone();
                            tokio::spawn(async move {
                                let aggregator = IndexerAggregator::new();
                                let grab_res =
                                    AutoGrabber::refill_low_series_queues(&state_grab, &aggregator)
                                        .await;
                                let eps = grab_res["grabbedEpisodes"]
                                    .as_array()
                                    .map(|a| a.len())
                                    .unwrap_or(0);
                                if eps > 0 {
                                    info!(
                                        "[MEDIA_AUTOMATION] Reactive refill auto-grabbed {} episodes after completion",
                                        eps
                                    );
                                    emit_media_grabbed_notification(&state_grab, &grab_res).await;
                                }
                            });
                        } else if event_str.contains("\"DownloadRemoved\"")
                            || event_str.contains("\"downloadRemoved\"")
                        {
                            // Si se elimina/cancela una descarga de serie dejando la cola baja, evaluar rellenado ligero.
                            let state_grab = state.clone();
                            tokio::spawn(async move {
                                let aggregator = IndexerAggregator::new();
                                let grab_res =
                                    AutoGrabber::refill_low_series_queues(&state_grab, &aggregator)
                                        .await;
                                let eps = grab_res["grabbedEpisodes"]
                                    .as_array()
                                    .map(|a| a.len())
                                    .unwrap_or(0);
                                if eps > 0 {
                                    info!(
                                        "[MEDIA_AUTOMATION] Reactive refill auto-grabbed {} episodes after removal",
                                        eps
                                    );
                                    emit_media_grabbed_notification(&state_grab, &grab_res).await;
                                }
                            });
                        }
                    }
                }
            }
        })
    }
}
