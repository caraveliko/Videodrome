// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Endpoints HTTP autenticados para reproducción local de vídeo, metadatos de pista,
//! conversión de subtítulos a WebVTT, progreso persistente y respaldo al vuelo con `ffmpeg`.

pub mod ffmpeg_installer;
pub mod ffmpeg_locator;
pub mod range;
pub mod resolver;
pub mod subtitles;
pub mod transcode;

#[cfg(test)]
mod tests;

use crate::rpc::server::{is_http_request_authorized, ClientIp};
use crate::services::downloads::now_ms;
use crate::state::AppState;

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use self::range::{serve_video_with_range, video_mime_for_path};
use self::resolver::{resolve_media_file, MediaSourceKind, ResolveMediaError, ResolvedMediaFile};
use self::subtitles::{discover_companion_subtitles, load_subtitle_as_vtt};
use self::transcode::{probe_media_file, stream_with_ffmpeg, TranscodeOptions};

/// Umbral porcentual a partir del cual una reproducción se considera completada (92 %).
const COMPLETION_THRESHOLD_RATIO: f64 = 0.92;

/// Duración de la caché en memoria para las preferencias del reproductor.
const PLAYER_SETTINGS_CACHE_TTL: Duration = Duration::from_secs(15);

/// Duración de la caché en memoria para la resolución de rutas de vídeo en peticiones `Range`.
const RESOLVED_MEDIA_CACHE_TTL: Duration = Duration::from_secs(30);

/// Número máximo de entradas en la caché de rutas resueltas del reproductor.
const MAX_RESOLVED_MEDIA_CACHE_ENTRIES: usize = 128;

/// Caché de preferencias del reproductor para no bloquear el mutex de descargas en cada `Range`.
static PLAYER_SETTINGS_CACHE: OnceLock<Mutex<Option<(Instant, PlayerSettingsSnapshot)>>> =
    OnceLock::new();

/// Mapa cacheado de rutas multimedia resueltas `(source_kind, id) -> (instante, archivo)`.
type ResolvedMediaCacheMap = HashMap<(String, String), (Instant, ResolvedMediaFile)>;

/// Caché de rutas multimedia resueltas para evitar bloqueos del mutex en cada petición `Range`.
static RESOLVED_MEDIA_CACHE: OnceLock<Mutex<ResolvedMediaCacheMap>> = OnceLock::new();

/// Parámetros de consulta compartidos por los endpoints de reproducción multimedia.
#[derive(Debug, Deserialize, Default)]
pub struct StreamQueryParams {
    /// Token de sesión opcional para elementos `<video>` y `<track>` que no envían cabecera `Authorization`.
    pub token: Option<String>,
    /// Fuerza el remuxado o transcodificación mediante `ffmpeg` aunque el contenedor sea nativo.
    pub transcode: Option<u8>,
    /// Posición inicial en segundos para búsqueda temporal (*seek*) en flujos transcodificados.
    pub start: Option<f64>,
    /// Índice relativo de pista de audio (`0`, `1`, ...) para selección multi-audio.
    pub audio: Option<usize>,
    /// Calidad máxima solicitada por el reproductor (`original`, `1080p`, `720p`, `480p`).
    pub quality: Option<String>,
    /// Indica si el navegador del cliente admite decodificación HEVC/H.265 (`1` = sí).
    pub hevc: Option<u8>,
}

/// Resuelve la calidad efectiva priorizando la consulta HTTP frente a la preferencia global.
fn resolve_effective_quality(query_quality: Option<&str>, pref_quality: &str) -> String {
    match query_quality
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some(q @ ("original" | "1080p" | "720p" | "480p")) => q.to_string(),
        _ => pref_quality.to_string(),
    }
}

/// Carga útil JSON para guardar el estado de reproducción de un vídeo.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavePlaybackProgressPayload {
    pub position_seconds: f64,
    #[serde(default)]
    pub duration_seconds: f64,
    pub audio_track_index: Option<i64>,
    pub subtitle_track_id: Option<String>,
    #[serde(default)]
    pub subtitle_offset_ms: i64,
    pub completed: Option<bool>,
}

/// Preferencias efectivas del reproductor leídas desde los ajustes persistidos.
#[derive(Clone)]
struct PlayerSettingsSnapshot {
    accel_mode: String,
    max_quality: String,
    resume_enabled: bool,
    default_aspect: String,
    subtitle_size: String,
    auto_play_next: bool,
}

async fn load_player_settings_cached(state: &AppState) -> PlayerSettingsSnapshot {
    let cache = PLAYER_SETTINGS_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some((stored_at, snap)) = guard.as_ref() {
            if stored_at.elapsed() < PLAYER_SETTINGS_CACHE_TTL {
                return snap.clone();
            }
        }
    }
    let snap = load_player_settings(state).await;
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((Instant::now(), snap.clone()));
    }
    snap
}

async fn resolve_media_file_cached(
    state: &AppState,
    kind: MediaSourceKind,
    id: &str,
) -> Result<ResolvedMediaFile, ResolveMediaError> {
    let key = (source_kind_key(kind).to_string(), id.trim().to_string());
    let cache = RESOLVED_MEDIA_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some((stored_at, resolved)) = guard.get(&key) {
            if stored_at.elapsed() < RESOLVED_MEDIA_CACHE_TTL {
                return Ok(resolved.clone());
            }
        }
    }
    let resolved = resolve_media_file(state, kind, id).await?;
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= MAX_RESOLVED_MEDIA_CACHE_ENTRIES && !guard.contains_key(&key) {
            if let Some(oldest_key) = guard.keys().next().cloned() {
                guard.remove(&oldest_key);
            }
        }
        guard.insert(key, (Instant::now(), resolved.clone()));
    }
    Ok(resolved)
}

async fn load_player_settings(state: &AppState) -> PlayerSettingsSnapshot {
    let dl_svc = state.downloads.lock().await;
    let get_str = |k: &str, default: &str| -> String {
        dl_svc
            .get_setting(k)
            .ok()
            .flatten()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| default.to_string())
    };
    let get_bool = |k: &str, default: bool| -> bool {
        dl_svc
            .get_setting(k)
            .ok()
            .flatten()
            .map(|v| matches!(v.trim(), "1" | "true" | "yes"))
            .unwrap_or(default)
    };
    PlayerSettingsSnapshot {
        accel_mode: get_str("player_accel_mode", "auto"),
        max_quality: get_str("player_max_quality", "original"),
        resume_enabled: get_bool("player_resume_enabled", true),
        default_aspect: get_str("player_default_aspect", "contain"),
        subtitle_size: get_str("player_subtitle_size", "medium"),
        auto_play_next: get_bool("player_auto_play_next", true),
    }
}

use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use mule_core::persistence::sqlite::media::PlaybackState;
use serde::Deserialize;
use serde_json::json;

fn map_resolve_error(err: ResolveMediaError) -> Response {
    let status = match err {
        ResolveMediaError::InvalidSource | ResolveMediaError::InvalidId => StatusCode::BAD_REQUEST,
        ResolveMediaError::NotFound => StatusCode::NOT_FOUND,
        ResolveMediaError::NotCompleted => StatusCode::CONFLICT,
        ResolveMediaError::Forbidden => StatusCode::FORBIDDEN,
        ResolveMediaError::UnsupportedMedia => StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ResolveMediaError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(json!({ "error": err.to_string() }))).into_response()
}

fn source_kind_key(kind: MediaSourceKind) -> &'static str {
    match kind {
        MediaSourceKind::Download => "download",
        MediaSourceKind::Movie => "movie",
        MediaSourceKind::Episode => "episode",
    }
}

async fn find_next_completed_episode(
    state: &AppState,
    episode_id: &str,
) -> Option<serde_json::Value> {
    let dl_svc = state.downloads.lock().await;
    let current = dl_svc.db().get_episode_by_id(episode_id).ok().flatten()?;
    let episodes = dl_svc.db().get_episodes_for_media(&current.media_id).ok()?;
    let series_title = dl_svc
        .db()
        .get_media_item(&current.media_id)
        .ok()
        .flatten()
        .map(|m| m.title)
        .unwrap_or_else(|| "Serie".to_string());

    let next = episodes.into_iter().find(|ep| {
        ep.status == "completed"
            && ep
                .file_path
                .as_deref()
                .map(|p| !p.trim().is_empty())
                .unwrap_or(false)
            && (ep.season_number > current.season_number
                || (ep.season_number == current.season_number
                    && ep.episode_number > current.episode_number))
    })?;

    let ep_code = format!("S{:02}E{:02}", next.season_number, next.episode_number);
    let subtitle = if next.title.trim().is_empty() {
        ep_code
    } else {
        format!("{ep_code} · {}", next.title.trim())
    };
    Some(json!({
        "source": "episode",
        "id": next.id,
        "title": series_title,
        "subtitle": subtitle,
    }))
}

async fn list_series_episodes_for_player(
    state: &AppState,
    episode_id: &str,
) -> Vec<serde_json::Value> {
    let dl_svc = state.downloads.lock().await;
    let Ok(Some(current)) = dl_svc.db().get_episode_by_id(episode_id) else {
        return Vec::new();
    };
    let Ok(mut episodes) = dl_svc.db().get_episodes_for_media(&current.media_id) else {
        return Vec::new();
    };
    let series_title = dl_svc
        .db()
        .get_media_item(&current.media_id)
        .ok()
        .flatten()
        .map(|m| m.title)
        .unwrap_or_else(|| "Serie".to_string());

    episodes.sort_by_key(|ep| (ep.season_number, ep.episode_number));
    episodes
        .into_iter()
        .map(|ep| {
            let ep_code = format!("S{:02}E{:02}", ep.season_number, ep.episode_number);
            let ep_title = ep.title.trim().to_string();
            let subtitle = if ep_title.is_empty() {
                ep_code.clone()
            } else {
                format!("{ep_code} · {ep_title}")
            };
            let playable = ep.status == "completed"
                && ep
                    .file_path
                    .as_deref()
                    .map(|p| !p.trim().is_empty())
                    .unwrap_or(false);
            json!({
                "id": ep.id,
                "seasonNumber": ep.season_number,
                "episodeNumber": ep.episode_number,
                "title": series_title,
                "episodeTitle": ep_title,
                "subtitle": subtitle,
                "playable": playable,
                "isCurrent": ep.id == current.id,
            })
        })
        .collect()
}

/// `GET /api/media/info/{source}/{id}` — Metadatos, pistas de audio/subtítulos, progreso y preferencias.
pub(crate) async fn handle_media_info(
    State(state): State<AppState>,
    Path((source, id)): Path<(String, String)>,
    Query(query): Query<StreamQueryParams>,
    headers: HeaderMap,
    ext_ip: Option<axum::Extension<ClientIp>>,
) -> Response {
    if !is_http_request_authorized(&state, &headers, ext_ip.as_ref(), query.token.as_deref()) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "No autorizado" })),
        )
            .into_response();
    }

    let Some(kind) = MediaSourceKind::parse(&source) else {
        return map_resolve_error(ResolveMediaError::InvalidSource);
    };

    let resolved = match resolve_media_file(&state, kind, &id).await {
        Ok(r) => r,
        Err(err) => return map_resolve_error(err),
    };

    let probe = probe_media_file(&resolved.path).await;
    let external_subs = discover_companion_subtitles(&resolved.path).await;
    let mut all_subs: Vec<serde_json::Value> = external_subs
        .into_iter()
        .map(|s| {
            json!({
                "id": s.id,
                "label": s.label,
                "lang": s.lang,
                "embedded": false,
            })
        })
        .collect();
    for es in &probe.embedded_subtitles {
        all_subs.push(json!({
            "id": format!("embedded:{}", es.index),
            "label": format!("{} (integrado)", es.label),
            "lang": es.lang,
            "embedded": true,
        }));
    }
    let mime = video_mime_for_path(&resolved.path);
    let prefs = load_player_settings(&state).await;
    let effective_accel_mode = transcode::resolve_effective_accel_mode(&prefs.accel_mode).await;

    let playback_state = if prefs.resume_enabled {
        let dl_svc = state.downloads.lock().await;
        dl_svc
            .db()
            .get_playback_state(source_kind_key(kind), id.trim())
            .ok()
            .flatten()
    } else {
        None
    };

    let next_episode = if kind == MediaSourceKind::Episode && prefs.auto_play_next {
        find_next_completed_episode(&state, id.trim()).await
    } else {
        None
    };
    let (series_episodes, media_id_meta, season_num_meta, episode_num_meta) =
        if kind == MediaSourceKind::Episode {
            let eps = list_series_episodes_for_player(&state, id.trim()).await;
            let ep_meta = {
                let dl_svc = state.downloads.lock().await;
                dl_svc.db().get_episode_by_id(id.trim()).ok().flatten()
            };
            let (m_id, s_num, e_num) = match ep_meta {
                Some(ep) => (
                    Some(ep.media_id),
                    Some(ep.season_number),
                    Some(ep.episode_number),
                ),
                None => (None, None, None),
            };
            (eps, m_id, s_num, e_num)
        } else if kind == MediaSourceKind::Movie {
            (Vec::new(), Some(id.trim().to_string()), None, None)
        } else {
            (Vec::new(), None, None, None)
        };

    Json(json!({
        "mediaId": media_id_meta,
        "seasonNumber": season_num_meta,
        "episodeNumber": episode_num_meta,
        "filePath": resolved.path.to_string_lossy(),
        "title": resolved.title,
        "subtitle": resolved.subtitle,
        "fileName": resolved.file_name,
        "sizeBytes": resolved.size_bytes,
        "mimeType": mime,
        "nativePlayable": probe.native_playable && prefs.max_quality == "original",
        "ffmpegAvailable": probe.ffmpeg_available,
        "durationSeconds": probe.duration_seconds,
        "videoCodec": probe.video_codec,
        "audioCodec": probe.audio_codec,
        "videoPixFmt": probe.video_pix_fmt,
        "videoWidth": probe.video_width,
        "videoHeight": probe.video_height,
        "audioTracks": probe.audio_tracks,
        "subtitles": all_subs,
        "chapters": probe.chapters,
        "seriesEpisodes": series_episodes,
        "playbackState": playback_state,
        "nextEpisode": next_episode,
        "effectiveAccelMode": effective_accel_mode,
        "playerPrefs": {
            "accelMode": prefs.accel_mode,
            "maxQuality": prefs.max_quality,
            "resumeEnabled": prefs.resume_enabled,
            "defaultAspect": prefs.default_aspect,
            "subtitleSize": prefs.subtitle_size,
            "autoPlayNext": prefs.auto_play_next,
        },
    }))
    .into_response()
}

/// `GET /api/media/stream/{source}/{id}` — Sirve el flujo de vídeo con `Range` o respaldo `ffmpeg`.
pub(crate) async fn handle_media_stream(
    State(state): State<AppState>,
    Path((source, id)): Path<(String, String)>,
    Query(query): Query<StreamQueryParams>,
    headers: HeaderMap,
    ext_ip: Option<axum::Extension<ClientIp>>,
) -> Response {
    if !is_http_request_authorized(&state, &headers, ext_ip.as_ref(), query.token.as_deref()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    let Some(kind) = MediaSourceKind::parse(&source) else {
        return map_resolve_error(ResolveMediaError::InvalidSource);
    };

    let resolved = match resolve_media_file_cached(&state, kind, &id).await {
        Ok(r) => r,
        Err(err) => return map_resolve_error(err),
    };

    let prefs = load_player_settings_cached(&state).await;
    let probe = probe_media_file(&resolved.path).await;
    let effective_quality = resolve_effective_quality(query.quality.as_deref(), &prefs.max_quality);
    let needs_ffmpeg = query.transcode.unwrap_or(0) == 1
        || query.start.is_some()
        || query.audio.is_some_and(|idx| idx > 0)
        || effective_quality != "original"
        || !probe.native_playable;

    if !needs_ffmpeg {
        return serve_video_with_range(&resolved.path, resolved.size_bytes, &headers).await;
    }

    let opts = TranscodeOptions {
        start_seconds: query.start,
        audio_track_index: query.audio,
        accel_mode: prefs.accel_mode,
        max_quality: effective_quality,
        allow_hevc_copy: query.hevc.unwrap_or(0) == 1,
    };
    stream_with_ffmpeg(&resolved.path, &probe, &opts).await
}

/// `GET /api/media/subtitles/{source}/{id}/{track}` — Sirve una pista de subtítulos en formato WebVTT.
pub(crate) async fn handle_media_subtitles(
    State(state): State<AppState>,
    Path((source, id, track)): Path<(String, String, String)>,
    Query(query): Query<StreamQueryParams>,
    headers: HeaderMap,
    ext_ip: Option<axum::Extension<ClientIp>>,
) -> Response {
    if !is_http_request_authorized(&state, &headers, ext_ip.as_ref(), query.token.as_deref()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    let Some(kind) = MediaSourceKind::parse(&source) else {
        return map_resolve_error(ResolveMediaError::InvalidSource);
    };

    let resolved = match resolve_media_file(&state, kind, &id).await {
        Ok(r) => r,
        Err(err) => return map_resolve_error(err),
    };

    let vtt = if let Some(raw_idx) = track.strip_prefix("embedded:") {
        let Ok(sub_idx) = raw_idx.parse::<usize>() else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        transcode::extract_embedded_subtitle_as_vtt(&resolved.path, sub_idx).await
    } else {
        load_subtitle_as_vtt(&resolved.path, &track).await
    };

    let Some(vtt) = vtt else {
        return StatusCode::NOT_FOUND.into_response();
    };

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/vtt; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        vtt,
    )
        .into_response()
}

/// `POST /api/media/progress/{source}/{id}` — Guarda el progreso de reproducción y pistas preferidas.
pub(crate) async fn handle_media_progress(
    State(state): State<AppState>,
    Path((source, id)): Path<(String, String)>,
    Query(query): Query<StreamQueryParams>,
    headers: HeaderMap,
    ext_ip: Option<axum::Extension<ClientIp>>,
    Json(payload): Json<SavePlaybackProgressPayload>,
) -> Response {
    if !is_http_request_authorized(&state, &headers, ext_ip.as_ref(), query.token.as_deref()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    let Some(kind) = MediaSourceKind::parse(&source) else {
        return map_resolve_error(ResolveMediaError::InvalidSource);
    };
    let clean_id = id.trim();
    if clean_id.is_empty() {
        return map_resolve_error(ResolveMediaError::InvalidId);
    }

    let pos = if payload.position_seconds.is_finite() && payload.position_seconds >= 0.0 {
        payload.position_seconds
    } else {
        0.0
    };
    let dur = if payload.duration_seconds.is_finite() && payload.duration_seconds >= 0.0 {
        payload.duration_seconds
    } else {
        0.0
    };
    let auto_completed = dur > 0.0 && (pos / dur) >= COMPLETION_THRESHOLD_RATIO;
    let completed = payload.completed.unwrap_or(auto_completed);

    let record = PlaybackState {
        source_kind: source_kind_key(kind).to_string(),
        item_id: clean_id.to_string(),
        position_seconds: pos,
        duration_seconds: dur,
        audio_track_index: payload.audio_track_index,
        subtitle_track_id: payload.subtitle_track_id,
        subtitle_offset_ms: payload.subtitle_offset_ms.clamp(-60_000, 60_000),
        completed,
        updated_at: now_ms(),
    };

    let dl_svc = state.downloads.lock().await;
    match dl_svc.db().upsert_playback_state(&record) {
        Ok(()) => {
            drop(dl_svc);
            crate::services::trakt::TraktService::spawn_scrobble_from_playback(
                &state,
                source_kind_key(kind),
                clean_id,
                pos,
                if dur > 0.0 { Some(dur) } else { None },
                completed,
            );
            Json(json!({ "ok": true, "completed": completed })).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}
