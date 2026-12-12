// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

//! Puente híbrido `Magnet → Kad/eD2K`.
//!
//! Cuando el usuario añade un enlace `magnet:` (o `.torrent`), este servicio:
//! 1. Inspecciona los archivos de vídeo resueltos en `TorrentEngine` (nombre y tamaño exacto).
//! 2. Lanza una búsqueda cruzada paralela en Kad DHT y en el servidor eD2K conectado.
//! 3. Si existe coincidencia **exacta de tamaño en bytes** y el torrent se estanca sin pares,
//!    ejecuta un *failover* automático hacia la descarga eD2K/Kad y retira el torrent muerto.
//! 4. Si solo existen alternativas aproximadas (distinto tamaño), las expone en modo asistido
//!    para que el usuario decida desde la WebUI/RPC.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mule_core::AllocationPolicy;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::services::downloads::now_ms;
use crate::services::IndexerAggregator;
use crate::state::AppState;

/// Segundos de estancamiento (0 pares y 0 B/s) antes de activar el *failover* automático.
pub const HYBRID_STALL_THRESHOLD_SECS: u64 = 90;

/// Intervalo entre comprobaciones del vigilante de estancamiento (segundos).
const HYBRID_WATCHER_POLL_SECS: u64 = 10;

/// Número máximo de ciclos de vigilancia (~6 minutos) tras añadir un torrent.
const HYBRID_MAX_WATCH_TICKS: usize = 36;

/// Longitud mínima de palabra clave considerada para la búsqueda cruzada.
const HYBRID_MIN_TOKEN_LEN: usize = 3;

/// Número máximo de palabras clave incluidas en la consulta Kad/eD2K.
const HYBRID_MAX_QUERY_TOKENS: usize = 5;

/// Similitud mínima de tokens para aceptar una alternativa sin coincidencia exacta de bytes.
const HYBRID_MIN_FUZZY_SCORE: f64 = 0.50;

/// Número máximo de alternativas eD2K/Kad conservadas por torrent.
const HYBRID_MAX_ALTERNATIVES_PER_TORRENT: usize = 5;

/// Número máximo de informes híbridos conservados en memoria para evitar crecimiento sin límite.
const HYBRID_MAX_CACHED_REPORTS: usize = 200;

/// Ventana de enfriamiento para notificaciones repetidas del puente híbrido (segundos).
const HYBRID_NOTIFY_COOLDOWN_SECS: u64 = 300;

/// Candidato eD2K/Kad encontrado como alternativa para un archivo de un torrent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HybridAlternative {
    pub ed2k_link: String,
    pub file_hash: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub source_count: u64,
    pub origin: String,
    pub exact_size_match: bool,
    pub similarity_score: f64,
}

/// Estado del puente híbrido asociado a un `info_hash` de BitTorrent.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HybridBridgeReport {
    pub info_hash: String,
    pub target_file_name: String,
    pub target_size_bytes: u64,
    pub alternatives: Vec<HybridAlternative>,
    pub auto_failover_triggered: bool,
    pub promoted_download_id: Option<String>,
    pub updated_at_unix_ms: i64,
}

/// Servicio en memoria que coordina el descubrimiento cruzado y el *failover* hacia eD2K/Kad.
#[derive(Clone, Default)]
pub struct HybridBridgeService {
    reports: Arc<RwLock<HashMap<String, HybridBridgeReport>>>,
}

impl HybridBridgeService {
    pub fn new() -> Self {
        Self::default()
    }

    /// Devuelve el informe híbrido para un `info_hash` concreto, si existe.
    pub async fn get_report(&self, info_hash: &str) -> Option<HybridBridgeReport> {
        let key = info_hash.trim().to_lowercase();
        self.reports.read().await.get(&key).cloned()
    }

    /// Lista todos los informes híbridos activos o recientes.
    pub async fn list_reports(&self) -> Vec<HybridBridgeReport> {
        self.reports.read().await.values().cloned().collect()
    }

    /// Registra o actualiza un informe híbrido en memoria respetando el límite máximo de entradas.
    async fn upsert_report(&self, report: HybridBridgeReport) {
        let key = report.info_hash.trim().to_lowercase();
        let mut guard = self.reports.write().await;
        if !guard.contains_key(&key) && guard.len() >= HYBRID_MAX_CACHED_REPORTS {
            if let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, r)| r.updated_at_unix_ms)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest_key);
            }
        }
        guard.insert(key, report);
    }

    /// Inicia en segundo plano la búsqueda cruzada Kad/eD2K y la vigilancia de estancamiento
    /// para un torrent recién añadido.
    pub fn spawn_for_torrent(
        state: AppState,
        info_hash: String,
        output_dir: PathBuf,
        category_id: Option<String>,
    ) {
        tokio::spawn(async move {
            if state.network_policy.state() == mule_network_policy::NetworkState::Disabled {
                return;
            }

            let engine = match state.torrent_engine().await {
                Ok(e) => e,
                Err(_) => return,
            };

            let video_files = engine.video_files_by_hash(&info_hash);
            let Some(primary) = video_files.into_iter().max_by_key(|f| f.size_bytes) else {
                return;
            };

            let query = build_clean_search_query(&primary.file_name);
            if query.is_empty() {
                return;
            }

            tracing::info!(
                info_hash = %info_hash,
                file = %primary.file_name,
                size = primary.size_bytes,
                query = %query,
                "Iniciando búsqueda cruzada híbrida en Kad/eD2K"
            );

            // 1. Búsqueda paralela con filtro de tamaño exacto en Kad + servidor eD2K.
            let target_size = (primary.size_bytes > 0).then_some(primary.size_bytes);
            let (kad_exact, server_raw) = tokio::join!(
                state.kad.search_keywords(&query, target_size, target_size),
                IndexerAggregator::search_ed2k_server(&state, &query)
            );

            let mut raw_items: Vec<(serde_json::Value, &'static str)> = Vec::new();
            if let Ok(items) = kad_exact {
                for item in items {
                    raw_items.push((item, "kad"));
                }
            }
            for item in server_raw {
                raw_items.push((item, "server"));
            }

            let mut alternatives =
                rank_hybrid_candidates(&primary.file_name, primary.size_bytes, raw_items.clone());

            // 2. Si no hubo coincidencia exacta de bytes, lanzar búsqueda flexible en Kad para modo asistido.
            let has_exact = alternatives.iter().any(|a| a.exact_size_match);
            if !has_exact {
                if let Ok(kad_flex) = state.kad.search_keywords(&query, None, None).await {
                    for item in kad_flex {
                        raw_items.push((item, "kad"));
                    }
                    alternatives =
                        rank_hybrid_candidates(&primary.file_name, primary.size_bytes, raw_items);
                }
            }

            let report = HybridBridgeReport {
                info_hash: info_hash.to_lowercase(),
                target_file_name: primary.file_name.clone(),
                target_size_bytes: primary.size_bytes,
                alternatives: alternatives.clone(),
                auto_failover_triggered: false,
                promoted_download_id: None,
                updated_at_unix_ms: now_ms(),
            };
            state.hybrid_bridge.upsert_report(report).await;

            // Si no hay ningún candidato exacto, ya hemos dejado publicadas las alternativas asistidas.
            let Some(exact_alt) = alternatives.into_iter().find(|a| a.exact_size_match) else {
                return;
            };

            // 3. Vigilante de estancamiento: si el torrent no consigue pares ni descarga, saltar a eD2K.
            let mut stalled_since: Option<Instant> = None;
            let shutdown_notify = state.shutdown_notify.clone();
            let mut interval = tokio::time::interval(Duration::from_secs(HYBRID_WATCHER_POLL_SECS));
            interval.tick().await;

            for _ in 0..HYBRID_MAX_WATCH_TICKS {
                tokio::select! {
                    _ = shutdown_notify.notified() => return,
                    _ = interval.tick() => {}
                }

                if state.network_policy.state() == mule_network_policy::NetworkState::Disabled {
                    return;
                }

                let snap_opt = engine
                    .list()
                    .into_iter()
                    .find(|t| t.info_hash.eq_ignore_ascii_case(&info_hash));
                let Some(snap) = snap_opt else {
                    // El torrent fue eliminado manualmente.
                    return;
                };

                if snap.status == "completed" || snap.progress >= 0.999 {
                    return;
                }

                if snap.peer_count > 0 || snap.download_rate_bps > 0 {
                    stalled_since = None;
                    continue;
                }

                let started = stalled_since.get_or_insert_with(Instant::now);
                if started.elapsed() >= Duration::from_secs(HYBRID_STALL_THRESHOLD_SECS) {
                    tracing::warn!(
                        info_hash = %info_hash,
                        ed2k_hash = %exact_alt.file_hash,
                        sources = exact_alt.source_count,
                        "Torrent estancado sin pares; activando failover automático a eD2K/Kad"
                    );
                    let _ = promote_to_ed2k(
                        &state,
                        &info_hash,
                        &exact_alt.ed2k_link,
                        &output_dir,
                        category_id,
                        true,
                    )
                    .await;
                    return;
                }
            }
        });
    }
}

/// Promueve un candidato eD2K/Kad a descarga activa en `DownloadService` y opcionalmente
/// elimina el torrent estancado de `TorrentEngine`.
pub async fn promote_to_ed2k(
    state: &AppState,
    info_hash: &str,
    ed2k_link: &str,
    output_dir: &Path,
    category_id: Option<String>,
    remove_stalled_torrent: bool,
) -> Result<String, String> {
    let snapshot = state
        .downloads
        .lock()
        .await
        .add_ed2k_link(
            ed2k_link,
            output_dir,
            AllocationPolicy::SparseIfSupported,
            category_id,
        )
        .map_err(|e| e.to_string())?;

    let download_id_str = snapshot.id.to_string();
    state.broadcast_download_update(snapshot.clone());

    // Lanzar búsqueda inmediata de fuentes en servidor eD2K y Kad para la nueva descarga.
    let file_info = state
        .downloads
        .lock()
        .await
        .get_download_file_info(&snapshot.id);
    if let Some((_, _, hash, file_size)) = file_info {
        let hash_hex = hex::encode(hash.0);
        if state.network_policy.state() != mule_network_policy::NetworkState::Disabled {
            if state.server_session.snapshot().await.status
                == crate::services::server_session::ServerConnectionStatus::Connected
            {
                let req = mule_protocol::ed2k::GetSourcesRequest::with_obfuscation(
                    hash.0,
                    file_size,
                    state.effective_obfuscation().await.0,
                );
                let _ = state.server_session.get_sources(req).await;
            }
            if state.network_policy.profile().allows_udp_kad() {
                let kad = state.kad.clone();
                tokio::spawn(async move {
                    let _ = kad.search_sources(&hash_hex, file_size).await;
                });
            }
        }
    }

    if remove_stalled_torrent {
        if let Ok(engine) = state.torrent_engine().await {
            if let Some(tor) = engine
                .list()
                .into_iter()
                .find(|t| t.info_hash.eq_ignore_ascii_case(info_hash))
            {
                let _ = engine.delete(tor.id, true).await;
            }
        }
    }

    if let Some(mut report) = state.hybrid_bridge.get_report(info_hash).await {
        report.auto_failover_triggered = remove_stalled_torrent;
        report.promoted_download_id = Some(download_id_str.clone());
        report.updated_at_unix_ms = now_ms();
        state.hybrid_bridge.upsert_report(report).await;
    }

    if remove_stalled_torrent {
        let _ = state
            .notifications
            .notify(
                state,
                crate::services::notifications::NotificationEventInput {
                    kind: crate::services::notifications::NotificationKind::MediaGrabbed,
                    severity: crate::services::notifications::NotificationSeverity::Info,
                    category: crate::services::notifications::NotificationCategory::Downloads,
                    title: "Failover híbrido a eD2K/Kad".to_string(),
                    body: format!(
                        "Torrent sin pares ({}); migrado automáticamente a eD2K/Kad ({}).",
                        &info_hash[..8.min(info_hash.len())],
                        snapshot.file_name
                    ),
                    metadata: Some(serde_json::json!({
                        "infoHash": info_hash,
                        "downloadId": download_id_str,
                        "fileName": snapshot.file_name,
                    })),
                    dedupe_key: Some(format!("hybrid_failover:{info_hash}")),
                    cooldown_secs: HYBRID_NOTIFY_COOLDOWN_SECS,
                },
            )
            .await;
    }

    Ok(download_id_str)
}

/// Normaliza un nombre de archivo de vídeo para generar una consulta limpia en Kad/eD2K.
pub fn build_clean_search_query(file_name: &str) -> String {
    let stem = file_name
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(file_name);

    let tokens: Vec<String> = stem
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.len() >= HYBRID_MIN_TOKEN_LEN)
        .filter(|t| !is_noise_token(t))
        .take(HYBRID_MAX_QUERY_TOKENS)
        .map(|t| t.to_lowercase())
        .collect();

    tokens.join(" ")
}

/// Filtra etiquetas técnicas comunes de *release* que reducen el acierto en búsquedas Kad/eD2K.
fn is_noise_token(token: &str) -> bool {
    matches!(
        token.to_ascii_lowercase().as_str(),
        "mkv"
            | "mp4"
            | "avi"
            | "x264"
            | "x265"
            | "h264"
            | "h265"
            | "hevc"
            | "aac"
            | "ac3"
            | "dts"
            | "web"
            | "webrip"
            | "webdl"
            | "bluray"
            | "bdrip"
            | "dvdrip"
            | "hdrip"
    )
}

/// Calcula la similitud de Jaccard sobre los tokens alfanuméricos de dos nombres de archivo.
pub fn token_similarity(a: &str, b: &str) -> f64 {
    let tokens_a: HashSet<String> = a
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.len() >= HYBRID_MIN_TOKEN_LEN)
        .map(|t| t.to_lowercase())
        .collect();
    let tokens_b: HashSet<String> = b
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.len() >= HYBRID_MIN_TOKEN_LEN)
        .map(|t| t.to_lowercase())
        .collect();

    if tokens_a.is_empty() || tokens_b.is_empty() {
        return 0.0;
    }

    let intersection = tokens_a.intersection(&tokens_b).count() as f64;
    let union = tokens_a.union(&tokens_b).count() as f64;
    intersection / union
}

/// Fusiona y ordena candidatos brutos procedentes de Kad y del servidor eD2K.
pub fn rank_hybrid_candidates(
    target_name: &str,
    target_size: u64,
    raw_items: Vec<(serde_json::Value, &'static str)>,
) -> Vec<HybridAlternative> {
    struct MergedCandidate {
        file_name: String,
        size_bytes: u64,
        source_count: u64,
        from_kad: bool,
        from_server: bool,
    }

    let mut merged: HashMap<String, MergedCandidate> = HashMap::new();
    for (item, origin) in raw_items {
        let hash = item["fileHash"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let name = item["fileName"].as_str().unwrap_or("").trim();
        let size = item["fileSize"].as_u64().unwrap_or(0);
        let sources = item["sourceCount"].as_u64().unwrap_or(1);
        if hash.len() != 32 || name.is_empty() || size == 0 {
            continue;
        }
        let is_server = origin == "server";
        merged
            .entry(hash)
            .and_modify(|e| {
                if sources > e.source_count {
                    e.source_count = sources;
                }
                if is_server {
                    e.from_server = true;
                } else {
                    e.from_kad = true;
                }
            })
            .or_insert_with(|| MergedCandidate {
                file_name: name.to_string(),
                size_bytes: size,
                source_count: sources,
                from_kad: !is_server,
                from_server: is_server,
            });
    }

    let mut ranked: Vec<HybridAlternative> = merged
        .into_iter()
        .filter_map(|(hash, cand)| {
            let exact_size_match = target_size > 0 && cand.size_bytes == target_size;
            let similarity = token_similarity(target_name, &cand.file_name);
            if !exact_size_match && similarity < HYBRID_MIN_FUZZY_SCORE {
                return None;
            }
            let origin = match (cand.from_server, cand.from_kad) {
                (true, true) => "eD2k/Server+Kad",
                (true, false) => "eD2k/Server",
                _ => "eD2k/Kad",
            }
            .to_string();
            let ed2k_link = format!(
                "ed2k://|file|{}|{}|{}|/",
                cand.file_name, cand.size_bytes, hash
            );
            Some(HybridAlternative {
                ed2k_link,
                file_hash: hash,
                file_name: cand.file_name,
                size_bytes: cand.size_bytes,
                source_count: cand.source_count,
                origin,
                exact_size_match,
                similarity_score: similarity,
            })
        })
        .collect();

    ranked.sort_by(|a, b| {
        b.exact_size_match
            .cmp(&a.exact_size_match)
            .then_with(|| {
                b.similarity_score
                    .partial_cmp(&a.similarity_score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| b.source_count.cmp(&a.source_count))
    });
    ranked.truncate(HYBRID_MAX_ALTERNATIVES_PER_TORRENT);
    ranked
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn build_clean_search_query_strips_noise_and_extension() {
        let q = build_clean_search_query("The.Matrix.1999.1080p.BluRay.x264.mkv");
        assert_eq!(q, "the matrix 1999 1080p");
    }

    #[test]
    fn rank_hybrid_candidates_prioritizes_exact_size_match() {
        let exact_hash = "0123456789abcdef0123456789abcdef";
        let fuzzy_hash = "fedcba9876543210fedcba9876543210";
        let unrelated_hash = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

        let raw = vec![
            (
                json!({
                    "fileHash": fuzzy_hash,
                    "fileName": "The Matrix 1999 1080p Spanish.mkv",
                    "fileSize": 1_900_000_000u64,
                    "sourceCount": 25
                }),
                "kad",
            ),
            (
                json!({
                    "fileHash": exact_hash,
                    "fileName": "The.Matrix.1999.1080p.BluRay.mkv",
                    "fileSize": 2_147_483_648u64,
                    "sourceCount": 4
                }),
                "server",
            ),
            (
                json!({
                    "fileHash": unrelated_hash,
                    "fileName": "Documental Naturaleza 2024.mp4",
                    "fileSize": 800_000_000u64,
                    "sourceCount": 50
                }),
                "kad",
            ),
        ];

        let ranked =
            rank_hybrid_candidates("The.Matrix.1999.1080p.BluRay.x264.mkv", 2_147_483_648, raw);
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].file_hash, exact_hash);
        assert!(ranked[0].exact_size_match);
        assert_eq!(ranked[1].file_hash, fuzzy_hash);
        assert!(!ranked[1].exact_size_match);
    }
}
