// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

use futures_util::future::join_all;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::Duration;
use tracing::{info, warn};
use uuid::Uuid;

use crate::services::downloads::now_ms;
use crate::services::events::DaemonEvent;
use crate::services::indexer_aggregator::IndexerAggregator;
use crate::services::media_probe::probe_video_file;
use crate::services::organizer::detect_quality_tag;
use crate::services::scorer::{
    apply_strict_castilian_filter, castilian_confidence_level, evaluate_release,
    extract_tv_episode_numbers, is_language_only_rejection, is_vo_profile,
    matches_release_with_alts, matches_release_with_options, spanish_title_search_variants,
    strip_trailing_year_suffix, to_vo_profile, ScoredRelease,
};
use crate::state::AppState;
use mule_core::model::{EpisodeItem, MediaItem};
use mule_core::storage::AllocationPolicy;

const AUTOGRABBER_STATE_KEY: &str = "autograbber_state_v1";

/// Bloqueo global para evitar que dos pasadas de AutoGrabber (planificador en segundo plano y RPC manual)
/// se ejecuten simultáneamente y sobrescriban `autograbber_state_v1`.
static AUTOGRAB_PASS_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

fn autograb_pass_mutex() -> &'static tokio::sync::Mutex<()> {
    AUTOGRAB_PASS_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// Contador de peticiones manuales de AutoGrab esperando turno frente a la ronda en segundo plano.
static MANUAL_AUTOGRAB_WAITERS: AtomicUsize = AtomicUsize::new(0);

struct ManualWaiterGuard;

impl ManualWaiterGuard {
    fn new() -> Self {
        MANUAL_AUTOGRAB_WAITERS.fetch_add(1, Ordering::Release);
        Self
    }
}

impl Drop for ManualWaiterGuard {
    fn drop(&mut self) {
        MANUAL_AUTOGRAB_WAITERS.fetch_sub(1, Ordering::Release);
    }
}

/// Plazos de detección de bloqueo (detección de estancamiento / Stall Detection) por protocolo.
/// Ventana sin fuentes ni bytes en eD2K antes de considerar la descarga estancada (45 min).
pub(super) const STALL_ED2K_ZERO_SOURCES_MS: i64 = 45 * 60 * 1000;
/// Ventana máxima a 0 bytes en eD2K sin cola remota (`QR`) activa antes de cambiar de versión (4 h).
pub(super) const STALL_ED2K_ZERO_BYTES_MAX_MS: i64 = 4 * 3600 * 1000;
/// Ventana sin pares ni bytes en BitTorrent antes de considerar la descarga estancada (15 min).
pub(super) const STALL_BT_ZERO_SOURCES_MS: i64 = 15 * 60 * 1000;
/// Ventana máxima a 0 bytes en BitTorrent antes de cambiar de versión (45 min).
pub(super) const STALL_BT_ZERO_BYTES_MAX_MS: i64 = 45 * 60 * 1000;
/// Ventana sin avance ni fuentes para una descarga parcial antes de descartarla (12 h).
pub(super) const STALL_PARTIAL_NO_PROGRESS_MS: i64 = 12 * 3600 * 1000;
/// Tiempo de vida de las entradas temporales en lista negra por estancamiento/falta de fuentes (24 h).
pub(super) const STALL_BLACKLIST_TTL_MS: i64 = 24 * 3600 * 1000;

/// Intervalo entre dos comprobaciones de mejora de calidad/idioma (12 h).
pub(super) const UPGRADE_CHECK_INTERVAL_MS: i64 = 12 * 3600 * 1000;
/// Ganancia mínima de puntuación requerida para activar una mejora automática.
pub(super) const MIN_UPGRADE_SCORE_DELTA: i32 = 35;
/// Número mínimo de fuentes confirmadas requerido para iniciar una mejora automática de calidad.
pub(super) const MIN_UPGRADE_CONFIRMED_SOURCES: u64 = 1;
/// Motivo normalizado registrado en lista negra cuando el audio no está en Castellano de España.
pub const WRONG_LANGUAGE_REASON: &str = "wrong_language_not_castilian";
/// Prefijo para entradas de lista negra basadas en título normalizado sin hash conocido.
pub(super) const TITLE_BLACKLIST_PREFIX: &str = "title:";
/// Puntuación mínima exigida para seleccionar automáticamente un reemplazo en Castellano estricto.
pub(super) const MIN_STRICT_REPLACEMENT_SCORE: i32 = 15;

/// Intervalos de retroceso exponencial (en ms) cuando no se encuentra ninguna versión válida.
pub(super) const BACKOFF_STEPS_MS: &[i64] = &[
    20 * 60 * 1000,  // 1.er fallo: 20 min
    60 * 60 * 1000,  // 2.º fallo: 1 h
    2 * 3600 * 1000, // 3.er fallo: 2 h
    4 * 3600 * 1000, // 4.º+ fallo: 4 h
];
/// Intervalos de retroceso rápido (en ms) durante las primeras 48 h tras el estreno de un título.
pub(super) const FRESH_RELEASE_BACKOFF_STEPS_MS: &[i64] = &[
    15 * 60 * 1000,  // 1.er fallo: 15 min
    30 * 60 * 1000,  // 2.º fallo: 30 min
    60 * 60 * 1000,  // 3.er fallo: 1 h
    2 * 3600 * 1000, // 4.º+ fallo: 2 h
];
/// Ventana en días desde el estreno durante la cual se aplica retroceso rápido (48 h).
pub(super) const FRESH_RELEASE_BACKOFF_WINDOW_DAYS: i64 = 2;
/// Ventana en días desde el estreno para priorizar títulos recién lanzados frente a antiguos (7 días).
const RECENT_RELEASE_PRIORITY_DAYS: i64 = 7;
/// Número mínimo de rondas sin versión en español antes de activar el respaldo automático a VO.
pub(super) const VO_FALLBACK_MIN_EMPTY_SEARCHES: u32 = 3;
/// Días por defecto tras el estreno digital antes de considerar que un título no tendrá doblaje al español.
pub(super) const DEFAULT_VO_FALLBACK_AFTER_DAYS: i64 = 90;
/// Factor multiplicador de espera cuando el título sí posee traducción española oficial (p. ej. distribuidora asignada).
const VO_TRANSLATED_TITLE_WAIT_FACTOR: i64 = 2;
/// Presupuesto máximo de títulos con búsqueda activa por ronda automática para no saturar indexadores.
const MAX_AUTOGRAB_SEARCHES_PER_ROUND: usize = 12;
/// Tiempo mínimo entre pasadas reactivas de rellenado de series tras completar o eliminar descargas (90 s).
const REACTIVE_REFILL_DEBOUNCE_MS: i64 = 90 * 1000;
/// Tiempo mínimo entre intentos reactivos de rellenado sobre una misma serie (5 min).
const SERIES_REFILL_COOLDOWN_MS: i64 = 5 * 60 * 1000;
/// Número máximo de series procesadas en una pasada reactiva ligera.
const MAX_REACTIVE_SERIES_PER_PASS: usize = 3;

static LAST_REACTIVE_REFILL_MS: AtomicI64 = AtomicI64::new(0);
static SERIES_REFILL_COOLDOWNS: OnceLock<tokio::sync::Mutex<HashMap<String, i64>>> =
    OnceLock::new();

fn series_refill_cooldowns() -> &'static tokio::sync::Mutex<HashMap<String, i64>> {
    SERIES_REFILL_COOLDOWNS.get_or_init(|| tokio::sync::Mutex::new(HashMap::new()))
}

mod dispatch;
mod failover;
mod movies;
mod series;
mod state;
#[cfg(test)]
mod tests;

pub use state::{ActiveGrabTracker, AutoGrabberState, BlacklistedEntry, GrabDiagnostic};

/// Motor de captura automática y recuperación de descargas multimedia.
pub struct AutoGrabber;

/// Tiempo máximo de espera para cargar metadatos extendidos de una película/serie durante el Auto-Grab (6 s).
pub(super) const AUTOGRAB_METADATA_TIMEOUT: Duration = Duration::from_secs(6);

/// Carga `MediaExtendedDetails` acotado por `AUTOGRAB_METADATA_TIMEOUT` para evitar bloqueos por APIs externas.
pub(super) async fn load_extended_details_bounded(
    state: &AppState,
    item: &MediaItem,
) -> crate::services::media_metadata::MediaExtendedDetails {
    match tokio::time::timeout(
        AUTOGRAB_METADATA_TIMEOUT,
        state.media_metadata.get_extended_details(item),
    )
    .await
    {
        Ok(details) => details,
        Err(_) => {
            tracing::debug!(
                media_id = %item.id,
                title = %item.title,
                "Tiempo agotado cargando metadatos extendidos en AutoGrabber; usando metadatos locales"
            );
            crate::services::media_metadata::MediaExtendedDetails::default()
        }
    }
}

/// Emite un evento WebSocket `autograb.progress` en tiempo real para el banner visual de Cine y Series.
pub(super) fn emit_autograb_progress(
    state: &AppState,
    stage: &str,
    title: &str,
    detail: &str,
    percent: u8,
    metrics: Option<Value>,
) {
    let title_owned = title.to_string();
    let detail_owned = detail.to_string();
    let stage_owned = stage.to_string();
    DaemonEvent::Custom {
        method: "autograb.progress".to_string(),
        payload: json!({
            "stage": stage_owned,
            "title": title_owned,
            "detail": detail_owned,
            "percent": percent.min(100),
            "metrics": metrics,
            "timestampMs": now_ms(),
        }),
    }
    .send(&state.event_tx);
}

/// Resume cuántos lanzamientos provienen de cada red (eD2K Servidor, Kad, BT Público, DHT Local, Torznab).
pub(super) fn summarize_release_sources(releases: &[ScoredRelease]) -> Value {
    let mut ed2k_server = 0usize;
    let mut ed2k_kad = 0usize;
    let mut bt_public = 0usize;
    let mut bt_dht_local = 0usize;
    let mut torznab = 0usize;

    for r in releases {
        let src = r.indexer_name.as_str();
        if src.contains("Server") {
            ed2k_server += 1;
        } else if src.contains("Kad") {
            ed2k_kad += 1;
        } else if src.starts_with("BT/apibay") || src.starts_with("BT/yts") {
            bt_public += 1;
        } else if src == "BT/DHT-Local" {
            bt_dht_local += 1;
        } else if r.protocol == "torrent" {
            torznab += 1;
        }
    }

    json!({
        "ed2kServer": ed2k_server,
        "ed2kKad": ed2k_kad,
        "btPublic": bt_public,
        "btDhtLocal": bt_dht_local,
        "torznab": torznab,
    })
}

impl AutoGrabber {
    pub async fn load_state(state: &AppState) -> AutoGrabberState {
        let mut ag_state = {
            let mut dl_svc = state.downloads.lock().await;
            let loaded = dl_svc
                .db()
                .load_autograb_tables()
                .map(|(d, b, g)| {
                    let empty = d.is_empty() && b.is_empty() && g.is_empty();
                    (empty, AutoGrabberState::from_sqlite_rows(d, b, g))
                })
                .ok();

            match loaded {
                Some((false, st)) => st,
                Some((true, empty_st)) => {
                    // Migración automática única desde el blob JSON heredado en `settings`.
                    let legacy_raw = dl_svc
                        .get_setting(AUTOGRABBER_STATE_KEY)
                        .ok()
                        .flatten()
                        .filter(|s| !s.trim().is_empty());
                    if let Some(raw) = legacy_raw {
                        if let Ok(mut migrated) = serde_json::from_str::<AutoGrabberState>(&raw) {
                            migrated.prune_expired_blacklists(now_ms(), STALL_BLACKLIST_TTL_MS);
                            let (diag_rows, bl_rows, grab_rows) = migrated.to_sqlite_rows();
                            if dl_svc
                                .db_mut()
                                .save_autograb_tables(&diag_rows, &bl_rows, &grab_rows)
                                .is_ok()
                            {
                                let orphans =
                                    dl_svc.db_mut().prune_autograb_orphans().unwrap_or(0);
                                let _ = dl_svc.set_setting(AUTOGRABBER_STATE_KEY, "");
                                tracing::info!(
                                    diagnostics = diag_rows.len(),
                                    blacklists = bl_rows.len(),
                                    active_grabs = grab_rows.len(),
                                    orphans_pruned = orphans,
                                    "AutoGrabber: migrado autograbber_state_v1 a tablas SQLite dedicadas"
                                );
                                // Recargar tras la poda SQL para que memoria y disco coincidan.
                                dl_svc
                                    .db()
                                    .load_autograb_tables()
                                    .map(|(d, b, g)| AutoGrabberState::from_sqlite_rows(d, b, g))
                                    .unwrap_or(migrated)
                            } else {
                                migrated
                            }
                        } else {
                            empty_st
                        }
                    } else {
                        empty_st
                    }
                }
                None => AutoGrabberState::default(),
            }
        };
        ag_state.prune_expired_blacklists(now_ms(), STALL_BLACKLIST_TTL_MS);
        ag_state
    }

    pub async fn save_state(state: &AppState, ag_state: &AutoGrabberState) {
        let (diag_rows, bl_rows, grab_rows) = ag_state.to_sqlite_rows();
        let mut dl_svc = state.downloads.lock().await;
        if let Err(e) = dl_svc
            .db_mut()
            .save_autograb_tables(&diag_rows, &bl_rows, &grab_rows)
        {
            warn!("AutoGrabber: error guardando estado en SQLite: {e}");
        }
    }

    /// Devuelve el último `last_status` registrado por el AutoGrabber para cada `media_id`.
    pub async fn get_last_statuses_map(state: &AppState) -> HashMap<String, String> {
        let dl_svc = state.downloads.lock().await;
        dl_svc
            .db()
            .load_autograb_last_statuses()
            .unwrap_or_default()
    }

    /// Devuelve el informe de diagnóstico completo para una ficha multimedia (película o serie).
    pub async fn get_diagnostics_for_media(
        state: &AppState,
        media_id: &str,
        episodes: &[EpisodeItem],
    ) -> Value {
        let ag_state = Self::load_state(state).await;
        let item_diag = ag_state.diagnostics.get(media_id).cloned();
        let item_blacklist = ag_state
            .blacklisted_hashes
            .get(media_id)
            .cloned()
            .unwrap_or_default();

        let mut ep_diagnostics = HashMap::new();
        let mut total_ep_blacklisted = 0usize;
        for ep in episodes {
            if let Some(d) = ag_state.diagnostics.get(&ep.id) {
                ep_diagnostics.insert(ep.id.clone(), d.clone());
            }
            if let Some(bl) = ag_state.blacklisted_hashes.get(&ep.id) {
                total_ep_blacklisted += bl.len();
            }
        }

        json!({
            "diagnostic": item_diag,
            "blacklisted": item_blacklist,
            "totalBlacklisted": item_blacklist.len() + total_ep_blacklisted,
            "episodeDiagnostics": ep_diagnostics,
        })
    }

    /// Borra la lista negra y reinicia el retroceso para un medio (incluidos todos sus episodios si es serie) o un episodio concreto.
    pub async fn clear_blacklist(state: &AppState, target_id: &str) -> Value {
        let mut ag_state = Self::load_state(state).await;
        let episode_ids: Vec<String> = {
            let dl_svc = state.downloads.lock().await;
            dl_svc
                .db()
                .get_episodes_for_media(target_id)
                .unwrap_or_default()
                .into_iter()
                .map(|ep| ep.id)
                .collect()
        };

        let mut removed = ag_state
            .blacklisted_hashes
            .remove(target_id)
            .map(|v| v.len())
            .unwrap_or(0);
        let mut reset_diagnostics = 0usize;
        if let Some(diag) = ag_state.diagnostics.get_mut(target_id) {
            diag.consecutive_empty_searches = 0;
            diag.next_eligible_search_ms = 0;
            reset_diagnostics += 1;
        }
        for ep_id in episode_ids {
            removed += ag_state
                .blacklisted_hashes
                .remove(&ep_id)
                .map(|v| v.len())
                .unwrap_or(0);
            if let Some(diag) = ag_state.diagnostics.get_mut(&ep_id) {
                diag.consecutive_empty_searches = 0;
                diag.next_eligible_search_ms = 0;
                reset_diagnostics += 1;
            }
        }
        Self::save_state(state, &ag_state).await;
        json!({
            "success": true,
            "clearedCount": removed,
            "resetDiagnosticsCount": reset_diagnostics
        })
    }

    /// Despacha la descarga al motor eMule o BitTorrent según el protocolo (película o episodio).
    pub async fn grab_for_media_id(
        state: &AppState,
        aggregator: &IndexerAggregator,
        media_id: &str,
        episode_id: Option<&str>,
        season_number: Option<u32>,
    ) -> Result<Value, String> {
        info!(
            "[AUTO_GRAB] Solicitud manual recibida para media_id={} (temporada={:?}, episodio={:?})",
            media_id, season_number, episode_id
        );
        let waiter = ManualWaiterGuard::new();
        let _pass_guard = match autograb_pass_mutex().try_lock() {
            Ok(guard) => guard,
            Err(_) => {
                emit_autograb_progress(
                    state,
                    "queued",
                    "Auto-Grab manual",
                    "Esperando turno del planificador...",
                    5,
                    None,
                );
                autograb_pass_mutex().lock().await
            }
        };
        drop(waiter);

        aggregator.invalidate_cache().await;
        let mut ag_state = Self::load_state(state).await;
        let healed = Self::inspect_and_heal_stalled_downloads(state, &mut ag_state).await;

        let item = {
            let dl_svc = state.downloads.lock().await;
            dl_svc
                .db()
                .get_media_item(media_id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("Media item '{media_id}' not found"))?
        };

        info!(
            "[AUTO_GRAB] Iniciando búsqueda manual para '{}' (tipo={}, perfil={})",
            item.title, item.media_type, item.quality_profile
        );

        let mut grabbed_movies = Vec::new();
        let mut grabbed_episodes = Vec::new();

        if item.media_type == "movie" {
            // Si la película está en 'wanted' o es elegible para una mejora (o forzada), iniciar la búsqueda
            if let Some(m) =
                Self::process_movie_item(state, aggregator, &item, &mut ag_state, true, true).await
            {
                grabbed_movies.push(m);
            }
        } else {
            grabbed_episodes = Self::process_series_item(
                state,
                aggregator,
                &item,
                episode_id,
                season_number,
                &mut ag_state,
                true,
            )
            .await;
        }

        info!(
            "[AUTO_GRAB] Búsqueda manual finalizada para '{}': {} película(s), {} episodio(s)/pack(s), {} reparada(s)",
            item.title,
            grabbed_movies.len(),
            grabbed_episodes.len(),
            healed.len()
        );
        emit_autograb_progress(
            state,
            "finished",
            &item.title,
            &format!(
                "{} película(s) y {} episodio(s)/pack(s) capturados",
                grabbed_movies.len(),
                grabbed_episodes.len()
            ),
            100,
            Some(json!({
                "grabbedMovies": grabbed_movies.len(),
                "grabbedEpisodes": grabbed_episodes.len(),
                "healedDownloads": healed.len(),
            })),
        );

        let diag = ag_state.diagnostics.get(media_id).cloned();
        Ok(json!({
            "grabbedMovies": grabbed_movies,
            "grabbedEpisodes": grabbed_episodes,
            "healedDownloads": healed,
            "diagnostic": diag
        }))
    }

    /// Emite una notificación de biblioteca cuando un título recibe fecha de estreno o pasa a 'wanted'.
    pub(crate) async fn notify_release_milestone(
        state: &AppState,
        media_id: &str,
        title: &str,
        body: String,
        kind_tag: &str,
    ) {
        use crate::services::notifications::{
            NotificationCategory, NotificationEventInput, NotificationKind, NotificationSeverity,
        };
        let notif_title = if kind_tag == "promoted" {
            format!("¡Estreno disponible! {title}")
        } else {
            format!("Fecha confirmada: {title}")
        };
        let _ = state
            .notifications
            .notify(
                state,
                NotificationEventInput {
                    kind: NotificationKind::MediaReady,
                    severity: NotificationSeverity::Info,
                    category: NotificationCategory::Media,
                    title: notif_title,
                    body,
                    metadata: Some(json!({
                        "mediaId": media_id,
                        "event": kind_tag,
                    })),
                    dedupe_key: Some(format!("media_{kind_tag}:{media_id}")),
                    cooldown_secs: 3600,
                },
            )
            .await;
    }

    /// Pasada única sobre todos los elementos deseados/mejorables para reparar descargas estancadas, buscar y capturar automáticamente los mejores candidatos
    pub async fn run_auto_grab_round(
        state: &AppState,
        aggregator: &IndexerAggregator,
        force: bool,
    ) -> Value {
        Self::run_auto_grab_round_with_options(state, aggregator, force, !force).await
    }

    /// Variante de `run_auto_grab_round` que permite controlar explícitamente si se evalúan
    /// mejoras de calidad sobre películas ya completadas (`include_upgrades`).
    pub async fn run_auto_grab_round_with_options(
        state: &AppState,
        aggregator: &IndexerAggregator,
        force: bool,
        include_upgrades: bool,
    ) -> Value {
        let round_start_ms = now_ms();
        let today = time::OffsetDateTime::now_utc().date();
        let (healed_downloads, media_items) = {
            let _pass_guard = autograb_pass_mutex().lock().await;
            let mut ag_state = Self::load_state(state).await;

            // 1. Autorreparación de descargas bloqueadas (detección de estancamiento + lista negra + conmutación por error)
            let healed = Self::inspect_and_heal_stalled_downloads(state, &mut ag_state).await;
            if !healed.is_empty() {
                Self::save_state(state, &ag_state).await;
            }

            let mut items = {
                let dl_svc = state.downloads.lock().await;
                dl_svc.db().list_media_items(None, None).unwrap_or_default()
            };

            // Purgar diagnósticos y listas negras huérfanos de medios/episodios eliminados
            // para evitar que `autograbber_state_v1` crezca sin límite en SQLite.
            {
                let mut valid_ids: HashSet<String> = HashSet::with_capacity(items.len());
                let dl_svc = state.downloads.lock().await;
                for item in &items {
                    valid_ids.insert(item.id.clone());
                    if item.media_type == "tv" {
                        if let Ok(eps) = dl_svc.db().get_episodes_for_media(&item.id) {
                            for ep in eps {
                                valid_ids.insert(ep.id);
                            }
                        }
                    }
                }
                drop(dl_svc);
                let orphans_pruned = ag_state.prune_orphans(&valid_ids);
                if orphans_pruned > 0 {
                    tracing::info!(
                        orphans_pruned,
                        diagnostics_remaining = ag_state.diagnostics.len(),
                        blacklists_remaining = ag_state.blacklisted_hashes.len(),
                        "AutoGrabber: entradas huérfanas purgadas de autograbber_state_v1"
                    );
                    Self::save_state(state, &ag_state).await;
                }
            }

            // 2. Cola de prioridad: primero 'wanted', luego estrenos recientes (últimos 7 días) y menor número de fallos
            items.sort_by_key(|item| {
                let empty_count = ag_state
                    .diagnostics
                    .get(&item.id)
                    .map(|d| d.consecutive_empty_searches)
                    .unwrap_or(0);
                let is_wanted_priority = match item.status.as_str() {
                    "wanted" => 0,
                    "downloading" => 1,
                    "unreleased" => 2,
                    _ => 3,
                };
                let is_recent_release = [
                    item.digital_release_date.as_deref(),
                    item.release_date.as_deref(),
                ]
                .into_iter()
                .flatten()
                .any(|d| {
                    crate::services::media_metadata::days_since_iso_date(Some(d), today)
                        .is_some_and(|days| (0..=RECENT_RELEASE_PRIORITY_DAYS).contains(&days))
                });
                let recent_rank = if is_recent_release { 0 } else { 1 };
                (
                    is_wanted_priority,
                    recent_rank,
                    empty_count,
                    std::cmp::Reverse(item.updated_at),
                )
            });

            (healed, items)
        };

        let mut grabbed_movies = Vec::new();
        let mut grabbed_episodes = Vec::new();
        let mut active_searches_in_round: usize = 0;
        let mut cached_ag_state = Self::load_state(state).await;

        for item in media_items {
            if !item.monitored {
                continue;
            }
            if !force
                && item.status != "unreleased"
                && active_searches_in_round >= MAX_AUTOGRAB_SEARCHES_PER_ROUND
            {
                tracing::debug!(
                    limit = MAX_AUTOGRAB_SEARCHES_PER_ROUND,
                    "AutoGrabber alcanzó el presupuesto máximo de búsquedas por ronda automática"
                );
                break;
            }

            // Ceder prioridad inmediata si hay una solicitud manual de Auto-Grab esperando turno.
            if !force && MANUAL_AUTOGRAB_WAITERS.load(Ordering::Acquire) > 0 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }

            let _pass_guard = autograb_pass_mutex().lock().await;
            let prev_search_ms = cached_ag_state
                .diagnostics
                .get(&item.id)
                .map(|d| d.last_search_ms)
                .unwrap_or(0);

            let mut did_grab = false;
            if item.media_type == "movie" {
                if let Some(grabbed) = Self::process_movie_item(
                    state,
                    aggregator,
                    &item,
                    &mut cached_ag_state,
                    force,
                    include_upgrades,
                )
                .await
                {
                    grabbed_movies.push(grabbed);
                    did_grab = true;
                }
            } else if item.media_type == "tv" {
                let mut eps = Self::process_series_item(
                    state,
                    aggregator,
                    &item,
                    None,
                    None,
                    &mut cached_ag_state,
                    force,
                )
                .await;
                if !eps.is_empty() {
                    did_grab = true;
                }
                grabbed_episodes.append(&mut eps);
            }
            if did_grab {
                // Resincronizar tras una captura porque `grab_release_for_target` persiste `active_grabs`.
                cached_ag_state = Self::load_state(state).await;
            }

            let updated_diag = cached_ag_state.diagnostics.get(&item.id);
            let did_active_search = updated_diag.is_some_and(|d| {
                d.last_search_ms >= round_start_ms
                    && d.last_search_ms > prev_search_ms
                    && d.last_status != "unreleased"
            });
            if did_active_search {
                active_searches_in_round += 1;
            }
        }

        emit_autograb_progress(
            state,
            "finished",
            "Auto-Grab finalizado",
            &format!(
                "{} película(s) y {} episodio(s) capturados",
                grabbed_movies.len(),
                grabbed_episodes.len()
            ),
            100,
            Some(json!({
                "grabbedMovies": grabbed_movies.len(),
                "grabbedEpisodes": grabbed_episodes.len(),
                "healedDownloads": healed_downloads.len(),
            })),
        );

        json!({
            "grabbedMovies": grabbed_movies,
            "grabbedEpisodes": grabbed_episodes,
            "healedDownloads": healed_downloads
        })
    }

    /// Pasada reactiva ligera: rellena únicamente series monitorizadas con pocos capítulos activos en cola
    /// (`1..=SERIES_QUEUE_LOW_WATERMARK`) que tengan episodios ya emitidos y fuera de *cooldown*.
    /// Evita confundir el final de serie o última temporada y cede de inmediato si hay otra ronda activa.
    pub async fn refill_low_series_queues(
        state: &AppState,
        aggregator: &IndexerAggregator,
    ) -> Value {
        let now = now_ms();
        let prev = LAST_REACTIVE_REFILL_MS.load(Ordering::Acquire);
        if now.saturating_sub(prev) < REACTIVE_REFILL_DEBOUNCE_MS {
            return json!({ "grabbedMovies": [], "grabbedEpisodes": [], "skipped": "debounce" });
        }

        let _pass_guard = match autograb_pass_mutex().try_lock() {
            Ok(guard) => guard,
            Err(_) => {
                return json!({ "grabbedMovies": [], "grabbedEpisodes": [], "skipped": "busy" });
            }
        };
        LAST_REACTIVE_REFILL_MS.store(now, Ordering::Release);

        let ag_state = Self::load_state(state).await;
        let today = time::OffsetDateTime::now_utc().date();
        let today_str = format!(
            "{:04}-{:02}-{:02}",
            today.year(),
            u8::from(today.month()),
            today.day()
        );
        let current_year = today.year().max(0) as u32;

        let candidates: Vec<(usize, MediaItem)> = {
            let dl_svc = state.downloads.lock().await;
            let items = dl_svc
                .db()
                .list_media_items(Some("tv"), None)
                .unwrap_or_default();
            let mut out = Vec::new();
            for item in items {
                if !item.monitored || item.status == "unreleased" || item.status == "completed" {
                    continue;
                }
                let episodes = dl_svc
                    .db()
                    .get_episodes_for_media(&item.id)
                    .unwrap_or_default();
                let (active_downloading, has_eligible_wanted) = series::summarize_series_queue_need(
                    &item,
                    &episodes,
                    &ag_state,
                    &today_str,
                    current_year,
                    now,
                );
                if active_downloading > 0
                    && active_downloading <= series::SERIES_QUEUE_LOW_WATERMARK
                    && has_eligible_wanted
                {
                    out.push((active_downloading, item));
                }
            }
            out
        };

        if candidates.is_empty() {
            return json!({ "grabbedMovies": [], "grabbedEpisodes": [], "skipped": "none_needed" });
        }

        let mut sorted = candidates;
        sorted.sort_by_key(|(active, item)| (*active, std::cmp::Reverse(item.updated_at)));

        let mut cooldowns = series_refill_cooldowns().lock().await;
        cooldowns.retain(|_, ts| now.saturating_sub(*ts) < SERIES_REFILL_COOLDOWN_MS);
        let mut selected = Vec::new();
        for (active, item) in sorted {
            if let Some(&last_ts) = cooldowns.get(&item.id) {
                if now.saturating_sub(last_ts) < SERIES_REFILL_COOLDOWN_MS {
                    continue;
                }
            }
            cooldowns.insert(item.id.clone(), now);
            selected.push((active, item));
            if selected.len() >= MAX_REACTIVE_SERIES_PER_PASS {
                break;
            }
        }
        drop(cooldowns);

        if selected.is_empty() {
            return json!({ "grabbedMovies": [], "grabbedEpisodes": [], "skipped": "cooldown" });
        }

        let mut ag_state = ag_state;
        let mut grabbed_episodes = Vec::new();
        for (active, item) in selected {
            if MANUAL_AUTOGRAB_WAITERS.load(Ordering::Acquire) > 0 {
                break;
            }
            tracing::debug!(
                title = %item.title,
                active_downloading = active,
                "AutoGrabber rellenando cola baja de serie"
            );
            let mut eps = Self::process_series_item(
                state,
                aggregator,
                &item,
                None,
                None,
                &mut ag_state,
                false,
            )
            .await;
            grabbed_episodes.append(&mut eps);
        }

        json!({
            "grabbedMovies": [],
            "grabbedEpisodes": grabbed_episodes,
            "healedDownloads": []
        })
    }

    /// Lee la configuración de respaldo automático a Versión Original + Subtítulos desde SQLite.
    pub(super) async fn load_vo_fallback_config(state: &AppState) -> (bool, i64) {
        let dl_svc = state.downloads.lock().await;
        let enabled = dl_svc
            .get_setting("vo_fallback_enabled")
            .ok()
            .flatten()
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let after_days = dl_svc
            .get_setting("vo_fallback_after_days")
            .ok()
            .flatten()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .filter(|&d| d >= 0)
            .unwrap_or(DEFAULT_VO_FALLBACK_AFTER_DAYS);
        (enabled, after_days)
    }

    /// Clasifica si un título sin resultados en español probablemente **nunca** tuvo/tendrá traducción
    /// frente a uno que simplemente **todavía** no ha salido doblado en España.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn classify_untranslated_status(
        title: &str,
        original_title: Option<&str>,
        year: Option<u32>,
        release_date: Option<&str>,
        digital_release_date: Option<&str>,
        consecutive_empty: u32,
        after_days: i64,
    ) -> (bool, &'static str) {
        let has_spanish_title_translation = original_title
            .map(str::trim)
            .filter(|o| !o.is_empty())
            .is_some_and(|o| !o.eq_ignore_ascii_case(title.trim()));

        let today = time::OffsetDateTime::now_utc().date();
        let current_year = today.year() as u32;
        let ref_date = digital_release_date.or(release_date);
        let days_since = ref_date
            .and_then(|d| crate::services::media_metadata::days_since_iso_date(Some(d), today));

        let required_days = if has_spanish_title_translation {
            after_days.saturating_mul(VO_TRANSLATED_TITLE_WAIT_FACTOR)
        } else {
            after_days
        };

        let is_old_enough = match days_since {
            Some(days) => days >= required_days,
            None => year.is_some_and(|y| y < current_year) && !has_spanish_title_translation,
        };

        let likely_untranslated =
            is_old_enough && consecutive_empty >= VO_FALLBACK_MIN_EMPTY_SEARCHES;
        let reason = if likely_untranslated {
            "Sin lanzamiento en español tras el periodo de espera; probable título solo en Versión Original"
        } else if has_spanish_title_translation {
            "Título traducido al español pero aún sin ripeo en castellano (estreno o distribución reciente)"
        } else {
            "Todavía dentro del margen de espera para posible lanzamiento en español"
        };
        (likely_untranslated, reason)
    }

    /// Determina si procede activar el respaldo automático a Versión Original para un título sin español.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn should_trigger_vo_fallback(
        vo_enabled: bool,
        after_days: i64,
        consecutive_empty: u32,
        vo_candidates: usize,
        title: &str,
        original_title: Option<&str>,
        year: Option<u32>,
        release_date: Option<&str>,
        digital_release_date: Option<&str>,
        quality_profile: &str,
    ) -> bool {
        if !vo_enabled || vo_candidates == 0 || is_vo_profile(quality_profile) {
            return false;
        }
        let (likely_untranslated, _) = Self::classify_untranslated_status(
            title,
            original_title,
            year,
            release_date,
            digital_release_date,
            consecutive_empty,
            after_days,
        );
        likely_untranslated
    }
}
