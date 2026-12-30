// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

pub mod client;
pub mod types;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::services::downloads::now_ms;
use crate::state::AppState;
use client::{DevicePollOutcome, TraktClient};
use mule_core::model::{EpisodeItem, MediaItem};
use types::{
    ScrobbleAction, TokenResponse, TraktEpisodeScrobbleBody, TraktEpisodeSpec, TraktIds,
    TraktMovieRef, TraktMovieScrobbleBody, TraktShowRef,
};

/// Margen de seguridad antes de la expiración del token para renovarlo (5 min).
const TRAKT_TOKEN_REFRESH_MARGIN_MS: i64 = 5 * 60 * 1000;
/// Porcentaje de progreso a partir del cual Trakt marca la obra como vista al detenerla.
const TRAKT_SCROBBLE_WATCHED_THRESHOLD_PCT: f64 = 80.0;
/// Intervalo mínimo entre envíos repetidos de la misma acción `Start` (5 min).
const TRAKT_SAME_START_THROTTLE_MS: i64 = 5 * 60 * 1000;
/// Perfil de calidad por defecto al importar títulos desde la Watchlist de Trakt.
const TRAKT_IMPORT_DEFAULT_PROFILE: &str = "1080p-es";

static LAST_SCROBBLE_CACHE: OnceLock<Mutex<HashMap<String, (ScrobbleAction, i64)>>> =
    OnceLock::new();

fn last_scrobble_cache() -> &'static Mutex<HashMap<String, (ScrobbleAction, i64)>> {
    LAST_SCROBBLE_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Servicio de integración con Trakt.tv (autenticación Device Flow, scrobbling y sincronización).
pub struct TraktService;

impl TraktService {
    /// Verifica que la política de red permita conexiones salientes antes de llamar a `api.trakt.tv`.
    fn ensure_network_allowed(state: &AppState) -> Result<(), String> {
        if matches!(
            state.network_policy.state(),
            mule_network_policy::NetworkState::Disabled
                | mule_network_policy::NetworkState::ShuttingDown
        ) || state.network_policy.profile().is_loopback_only()
        {
            return Err("Red deshabilitada o en modo loopback".to_string());
        }
        Ok(())
    }

    /// Lee `client_id` y `client_secret` configurados en SQLite.
    async fn load_app_credentials(state: &AppState) -> Result<(String, String), String> {
        let dl_svc = state.downloads.lock().await;
        let cid = dl_svc
            .get_setting("trakt_client_id")
            .ok()
            .flatten()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Falta configurar el Client ID de Trakt.tv".to_string())?;
        let csec = dl_svc
            .get_setting("trakt_client_secret")
            .ok()
            .flatten()
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        Ok((cid, csec))
    }

    /// Guarda los tokens OAuth en SQLite tras autorización o renovación.
    async fn persist_tokens(
        state: &AppState,
        tok: &TokenResponse,
        username: Option<&str>,
    ) -> Result<(), String> {
        let expires_at_ms = now_ms() + (tok.expires_in as i64) * 1000;
        let mut dl_svc = state.downloads.lock().await;
        dl_svc
            .set_setting("trakt_access_token", &tok.access_token)
            .map_err(|e| e.to_string())?;
        dl_svc
            .set_setting("trakt_refresh_token", &tok.refresh_token)
            .map_err(|e| e.to_string())?;
        dl_svc
            .set_setting("trakt_expires_at_ms", &expires_at_ms.to_string())
            .map_err(|e| e.to_string())?;
        dl_svc
            .set_setting("trakt_enabled", "1")
            .map_err(|e| e.to_string())?;
        if let Some(u) = username {
            dl_svc
                .set_setting("trakt_username", u)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Devuelve `(client_id, access_token)` válidos, renovando el token si está próximo a caducar.
    async fn ensure_valid_session(state: &AppState) -> Result<(String, String), String> {
        Self::ensure_network_allowed(state)?;
        let (cid, csec) = Self::load_app_credentials(state).await?;
        let (access, refresh, expires_at_ms) = {
            let dl_svc = state.downloads.lock().await;
            let access = dl_svc
                .get_setting("trakt_access_token")
                .ok()
                .flatten()
                .unwrap_or_default();
            let refresh = dl_svc
                .get_setting("trakt_refresh_token")
                .ok()
                .flatten()
                .unwrap_or_default();
            let exp = dl_svc
                .get_setting("trakt_expires_at_ms")
                .ok()
                .flatten()
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0);
            (access, refresh, exp)
        };

        if access.is_empty() {
            return Err("Cuenta de Trakt.tv no vinculada".to_string());
        }

        if expires_at_ms > 0 && now_ms() + TRAKT_TOKEN_REFRESH_MARGIN_MS >= expires_at_ms {
            if refresh.is_empty() || csec.is_empty() {
                return Err("Token de Trakt caducado; vuelve a vincular la cuenta".to_string());
            }
            let client = TraktClient::new()?;
            let new_tok = client.refresh_access_token(&cid, &csec, &refresh).await?;
            Self::persist_tokens(state, &new_tok, None).await?;
            return Ok((cid, new_tok.access_token));
        }

        Ok((cid, access))
    }

    /// Devuelve el estado actual de conexión de Trakt.tv para la WebUI.
    pub async fn get_status(state: &AppState) -> Value {
        let dl_svc = state.downloads.lock().await;
        let enabled = dl_svc
            .get_setting("trakt_enabled")
            .ok()
            .flatten()
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let has_client_id = dl_svc
            .get_setting("trakt_client_id")
            .ok()
            .flatten()
            .is_some_and(|s| !s.trim().is_empty());
        let has_token = dl_svc
            .get_setting("trakt_access_token")
            .ok()
            .flatten()
            .is_some_and(|s| !s.trim().is_empty());
        let username = dl_svc
            .get_setting("trakt_username")
            .ok()
            .flatten()
            .filter(|s| !s.is_empty());
        let scrobble_enabled = dl_svc
            .get_setting("trakt_scrobble_enabled")
            .ok()
            .flatten()
            .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
            .unwrap_or(true);
        let sync_watchlist = dl_svc
            .get_setting("trakt_sync_watchlist")
            .ok()
            .flatten()
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);

        json!({
            "enabled": enabled,
            "connected": has_token,
            "hasClientId": has_client_id,
            "username": username,
            "scrobbleEnabled": scrobble_enabled,
            "syncWatchlist": sync_watchlist,
        })
    }

    /// Inicia el flujo OAuth Device Flow devolviendo el código para `trakt.tv/activate`.
    pub async fn start_device_auth(state: &AppState) -> Result<Value, String> {
        Self::ensure_network_allowed(state)?;
        let (cid, csec) = Self::load_app_credentials(state).await?;
        if csec.is_empty() {
            return Err("Falta configurar el Client Secret de Trakt.tv".to_string());
        }
        let client = TraktClient::new()?;
        let dev = client.request_device_code(&cid).await?;
        {
            let mut dl_svc = state.downloads.lock().await;
            dl_svc
                .set_setting("trakt_pending_device_code", &dev.device_code)
                .map_err(|e| e.to_string())?;
        }
        Ok(json!({
            "userCode": dev.user_code,
            "verificationUrl": dev.verification_url,
            "expiresIn": dev.expires_in,
            "interval": dev.interval,
        }))
    }

    /// Sondea si el usuario ha completado la autorización en Trakt.
    pub async fn poll_device_auth(state: &AppState) -> Result<Value, String> {
        Self::ensure_network_allowed(state)?;
        let (cid, csec) = Self::load_app_credentials(state).await?;
        if csec.is_empty() {
            return Err("Falta configurar el Client Secret de Trakt.tv".to_string());
        }
        let device_code = {
            let dl_svc = state.downloads.lock().await;
            dl_svc
                .get_setting("trakt_pending_device_code")
                .ok()
                .flatten()
                .unwrap_or_default()
        };
        if device_code.is_empty() {
            return Err("No hay ningún código de dispositivo pendiente".to_string());
        }

        let client = TraktClient::new()?;
        match client.poll_device_token(&cid, &csec, &device_code).await? {
            DevicePollOutcome::Authorized(tok) => {
                let username = client
                    .fetch_username(&cid, &tok.access_token)
                    .await
                    .unwrap_or_else(|_| "usuario".to_string());
                Self::persist_tokens(state, &tok, Some(&username)).await?;
                {
                    let mut dl_svc = state.downloads.lock().await;
                    let _ = dl_svc.set_setting("trakt_pending_device_code", "");
                }
                info!(username = %username, "Cuenta de Trakt.tv vinculada correctamente");
                Ok(json!({
                    "status": "authorized",
                    "username": username,
                }))
            }
            DevicePollOutcome::Pending => Ok(json!({ "status": "pending" })),
            DevicePollOutcome::SlowDown => Ok(json!({ "status": "slow_down" })),
            DevicePollOutcome::ExpiredOrDenied(msg) => Ok(json!({
                "status": "expired",
                "error": msg,
            })),
        }
    }

    /// Desvincula la cuenta de Trakt.tv eliminando los tokens almacenados.
    pub async fn disconnect(state: &AppState) -> Result<(), String> {
        let mut dl_svc = state.downloads.lock().await;
        for key in [
            "trakt_access_token",
            "trakt_refresh_token",
            "trakt_expires_at_ms",
            "trakt_username",
            "trakt_pending_device_code",
        ] {
            let _ = dl_svc.set_setting(key, "");
        }
        let _ = dl_svc.set_setting("trakt_enabled", "0");
        Ok(())
    }

    /// Determina la acción de scrobble según el porcentaje reproducido y el estado de pausa/fin.
    pub fn resolve_scrobble_action(
        progress_pct: f64,
        is_paused: bool,
        is_ended: bool,
    ) -> ScrobbleAction {
        if is_ended || progress_pct >= TRAKT_SCROBBLE_WATCHED_THRESHOLD_PCT {
            ScrobbleAction::Stop
        } else if is_paused {
            ScrobbleAction::Pause
        } else {
            ScrobbleAction::Start
        }
    }

    /// Lanza un scrobble asíncrono en segundo plano cuando el reproductor actualiza el progreso.
    pub fn spawn_scrobble_from_playback(
        state: &AppState,
        source_kind: &str,
        item_id: &str,
        position_secs: f64,
        duration_secs: Option<f64>,
        is_ended: bool,
    ) {
        let Some(dur) = duration_secs.filter(|&d| d > 0.0) else {
            return;
        };
        let progress_pct = ((position_secs / dur) * 100.0).clamp(0.0, 100.0);
        let action = Self::resolve_scrobble_action(progress_pct, false, is_ended);

        let cache_key = format!("{source_kind}:{item_id}");
        let now = now_ms();
        {
            let mut guard = last_scrobble_cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(&(prev_action, prev_ms)) = guard.get(&cache_key) {
                if prev_action == action
                    && action == ScrobbleAction::Start
                    && now - prev_ms < TRAKT_SAME_START_THROTTLE_MS
                {
                    return;
                }
                if prev_action == action && action == ScrobbleAction::Stop {
                    return;
                }
            }
            guard.insert(cache_key, (action, now));
        }

        let state_cloned = state.clone();
        let kind_owned = source_kind.to_string();
        let id_owned = item_id.to_string();

        tokio::spawn(async move {
            let scrobble_ok = {
                let dl_svc = state_cloned.downloads.lock().await;
                let has_tok = dl_svc
                    .get_setting("trakt_access_token")
                    .ok()
                    .flatten()
                    .is_some_and(|s| !s.is_empty());
                let enabled = dl_svc
                    .get_setting("trakt_scrobble_enabled")
                    .ok()
                    .flatten()
                    .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
                    .unwrap_or(true);
                has_tok && enabled
            };
            if !scrobble_ok {
                return;
            }
            if let Err(e) = Self::send_playback_scrobble(
                &state_cloned,
                &kind_owned,
                &id_owned,
                progress_pct,
                action,
            )
            .await
            {
                debug!(error = %e, "Scrobble a Trakt omitido");
            }
        });
    }

    /// Resuelve los IDs multimedia en SQLite y envía el scrobble a `api.trakt.tv`.
    async fn send_playback_scrobble(
        state: &AppState,
        source_kind: &str,
        item_id: &str,
        progress_pct: f64,
        action: ScrobbleAction,
    ) -> Result<(), String> {
        let (cid, access) = Self::ensure_valid_session(state).await?;
        let client = TraktClient::new()?;

        match source_kind {
            "movie" => {
                let item = {
                    let dl_svc = state.downloads.lock().await;
                    dl_svc
                        .db()
                        .get_media_item(item_id)
                        .map_err(|e| e.to_string())?
                        .ok_or_else(|| "Película no encontrada".to_string())?
                };
                let body = TraktMovieScrobbleBody {
                    movie: TraktMovieRef {
                        title: Some(item.title),
                        year: item.year,
                        ids: TraktIds {
                            tmdb: item.tmdb_id,
                            imdb: item.imdb_id,
                            ..Default::default()
                        },
                    },
                    progress: progress_pct,
                };
                client.send_scrobble(&cid, &access, action, &body).await?;
            }
            "episode" => {
                let (ep, show) = {
                    let dl_svc = state.downloads.lock().await;
                    let ep = dl_svc
                        .db()
                        .get_episode_by_id(item_id)
                        .map_err(|e| e.to_string())?
                        .ok_or_else(|| "Episodio no encontrado".to_string())?;
                    let show = dl_svc
                        .db()
                        .get_media_item(&ep.media_id)
                        .map_err(|e| e.to_string())?
                        .ok_or_else(|| "Serie no encontrada".to_string())?;
                    (ep, show)
                };
                let body = TraktEpisodeScrobbleBody {
                    show: TraktShowRef {
                        title: Some(show.title),
                        year: show.year,
                        ids: TraktIds {
                            tmdb: show.tmdb_id,
                            imdb: show.imdb_id,
                            tvdb: show.tvdb_id,
                            ..Default::default()
                        },
                    },
                    episode: TraktEpisodeSpec {
                        season: ep.season_number,
                        number: ep.episode_number,
                    },
                    progress: progress_pct,
                };
                client.send_scrobble(&cid, &access, action, &body).await?;
            }
            _ => return Ok(()),
        }

        debug!(
            kind = source_kind,
            id = item_id,
            action = action.as_path_segment(),
            progress = progress_pct,
            "Scrobble enviado a Trakt.tv"
        );
        Ok(())
    }

    /// Importa películas y series desde la Watchlist de Trakt.tv a la biblioteca local.
    pub async fn sync_watchlist_to_library(state: &AppState) -> Result<Value, String> {
        let (cid, access) = Self::ensure_valid_session(state).await?;
        let client = TraktClient::new()?;

        let movies = client.fetch_watchlist(&cid, &access, "movies").await?;
        let shows = client.fetch_watchlist(&cid, &access, "shows").await?;

        let root_movies = state
            .effective_movies_dir()
            .await
            .to_string_lossy()
            .to_string();
        let root_series = state
            .effective_series_dir()
            .await
            .to_string_lossy()
            .to_string();
        let existing_items = {
            let dl_svc = state.downloads.lock().await;
            dl_svc.db().list_media_items(None, None).unwrap_or_default()
        };

        let mut known_tmdb: HashSet<u64> =
            existing_items.iter().filter_map(|m| m.tmdb_id).collect();
        let mut known_tvdb: HashSet<u64> =
            existing_items.iter().filter_map(|m| m.tvdb_id).collect();
        let mut known_imdb: HashSet<String> = existing_items
            .iter()
            .filter_map(|m| m.imdb_id.clone())
            .collect();

        let mut added_movies = 0usize;
        let mut added_shows = 0usize;
        let now = now_ms();

        for entry in movies {
            let Some(m) = entry.movie else { continue };
            if m.ids.tmdb.is_some_and(|id| known_tmdb.contains(&id))
                || m.ids.imdb.as_ref().is_some_and(|id| known_imdb.contains(id))
            {
                continue;
            }
            let meta = if let Some(tid) = m.ids.tmdb {
                state.media_metadata.get_movie(tid).await.ok()
            } else {
                None
            };
            let title = meta.as_ref().map_or(m.title.clone(), |x| x.title.clone());
            let new_item = MediaItem {
                id: Uuid::new_v4().to_string(),
                tmdb_id: m.ids.tmdb,
                tvdb_id: None,
                imdb_id: m.ids.imdb.clone(),
                media_type: "movie".to_string(),
                title,
                original_title: meta
                    .as_ref()
                    .and_then(|x| x.original_title.clone())
                    .or(Some(m.title)),
                year: meta.as_ref().and_then(|x| x.year).or(m.year),
                overview: meta.as_ref().and_then(|x| x.overview.clone()),
                poster_path: meta.as_ref().and_then(|x| x.poster_url.clone()),
                backdrop_path: meta.as_ref().and_then(|x| x.backdrop_url.clone()),
                status: "wanted".to_string(),
                monitored: true,
                quality_profile: TRAKT_IMPORT_DEFAULT_PROFILE.to_string(),
                root_folder: root_movies.clone(),
                file_path: None,
                download_id: None,
                original_release_name: None,
                release_date: meta.as_ref().and_then(|x| x.release_date.clone()),
                digital_release_date: meta.as_ref().and_then(|x| x.digital_release_date.clone()),
                release_status: meta.as_ref().and_then(|x| x.release_status.clone()),
                created_at: now,
                updated_at: now,
            };
            let dl_svc = state.downloads.lock().await;
            if dl_svc.db().insert_media_item(&new_item).is_ok() {
                if let Some(tid) = m.ids.tmdb {
                    known_tmdb.insert(tid);
                }
                if let Some(ref iid) = m.ids.imdb {
                    known_imdb.insert(iid.clone());
                }
                added_movies += 1;
            }
        }

        for entry in shows {
            let Some(s) = entry.show else { continue };
            if s.ids.tvdb.is_some_and(|id| known_tvdb.contains(&id))
                || s.ids.tmdb.is_some_and(|id| known_tmdb.contains(&id))
                || s.ids.imdb.as_ref().is_some_and(|id| known_imdb.contains(id))
            {
                continue;
            }
            let show_data = if let Some(tvdb_id) = s.ids.tvdb {
                state.media_metadata.get_show_with_episodes(tvdb_id).await.ok()
            } else {
                None
            };
            let meta = show_data.as_ref().map(|(m, _)| m);
            let show_id = Uuid::new_v4().to_string();
            let title = meta.map_or(s.title.clone(), |x| x.title.clone());
            let new_item = MediaItem {
                id: show_id.clone(),
                tmdb_id: s.ids.tmdb,
                tvdb_id: s.ids.tvdb,
                imdb_id: s.ids.imdb.clone(),
                media_type: "tv".to_string(),
                title,
                original_title: meta
                    .and_then(|x| x.original_title.clone())
                    .or(Some(s.title)),
                year: meta.and_then(|x| x.year).or(s.year),
                overview: meta.and_then(|x| x.overview.clone()),
                poster_path: meta.and_then(|x| x.poster_url.clone()),
                backdrop_path: meta.and_then(|x| x.backdrop_url.clone()),
                status: "wanted".to_string(),
                monitored: true,
                quality_profile: TRAKT_IMPORT_DEFAULT_PROFILE.to_string(),
                root_folder: root_series.clone(),
                file_path: None,
                download_id: None,
                original_release_name: None,
                release_date: meta.and_then(|x| x.release_date.clone()),
                digital_release_date: None,
                release_status: meta.and_then(|x| x.release_status.clone()),
                created_at: now,
                updated_at: now,
            };
            let dl_svc = state.downloads.lock().await;
            if dl_svc.db().insert_media_item(&new_item).is_ok() {
                if let Some((_, eps)) = show_data {
                    for (season_number, episode_number, ep_title, air_date) in eps {
                        let ep_item = EpisodeItem {
                            id: Uuid::new_v4().to_string(),
                            media_id: show_id.clone(),
                            season_number,
                            episode_number,
                            title: ep_title,
                            air_date,
                            status: "wanted".to_string(),
                            monitored: season_number > 0,
                            file_path: None,
                            download_id: None,
                            original_release_name: None,
                            created_at: now,
                            updated_at: now,
                        };
                        let _ = dl_svc.db().insert_episode(&ep_item);
                    }
                }
                if let Some(tid) = s.ids.tmdb {
                    known_tmdb.insert(tid);
                }
                if let Some(vid) = s.ids.tvdb {
                    known_tvdb.insert(vid);
                }
                if let Some(ref iid) = s.ids.imdb {
                    known_imdb.insert(iid.clone());
                }
                added_shows += 1;
            }
        }

        if added_movies > 0 || added_shows > 0 {
            info!(
                added_movies,
                added_shows, "Watchlist de Trakt.tv sincronizada con la biblioteca"
            );
        }

        Ok(json!({
            "addedMovies": added_movies,
            "addedShows": added_shows,
        }))
    }

    /// Devuelve un mapa de IDs vistos en Trakt (`tmdbMovies`, `imdbMovies`, `tvdbShows`, `tmdbShows`).
    pub async fn get_watched_ids(state: &AppState) -> Result<Value, String> {
        let (cid, access) = Self::ensure_valid_session(state).await?;
        let client = TraktClient::new()?;
        let (movies_res, shows_res) = tokio::join!(
            client.fetch_watched_movies(&cid, &access),
            client.fetch_watched_shows(&cid, &access)
        );
        let movies = movies_res.unwrap_or_else(|e| {
            warn!(error = %e, "Error obteniendo películas vistas de Trakt");
            Vec::new()
        });
        let shows = shows_res.unwrap_or_else(|e| {
            warn!(error = %e, "Error obteniendo series vistas de Trakt");
            Vec::new()
        });

        let tmdb_movies: Vec<u64> = movies.iter().filter_map(|m| m.movie.ids.tmdb).collect();
        let imdb_movies: Vec<String> = movies
            .iter()
            .filter_map(|m| m.movie.ids.imdb.clone())
            .collect();
        let tvdb_shows: Vec<u64> = shows.iter().filter_map(|s| s.show.ids.tvdb).collect();
        let tmdb_shows: Vec<u64> = shows.iter().filter_map(|s| s.show.ids.tmdb).collect();

        Ok(json!({
            "tmdbMovies": tmdb_movies,
            "imdbMovies": imdb_movies,
            "tvdbShows": tvdb_shows,
            "tmdbShows": tmdb_shows,
        }))
    }
}
