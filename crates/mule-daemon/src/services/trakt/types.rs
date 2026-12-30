// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

use serde::{Deserialize, Serialize};

/// Identificadores externos reconocidos por la API v2 de Trakt.tv.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TraktIds {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trakt: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imdb: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tmdb: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tvdb: Option<u64>,
}

/// Respuesta de `POST /oauth/device/code` para vincular la cuenta sin contraseña.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceCodeResponse {
    pub device_code: String,
    pub user_code: String,
    pub verification_url: String,
    pub expires_in: u64,
    pub interval: u64,
}

/// Respuesta de `POST /oauth/device/token` o `POST /oauth/token`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    pub token_type: String,
    pub expires_in: u64,
    pub refresh_token: String,
    pub scope: String,
    pub created_at: u64,
}

/// Metadatos mínimos de película en respuestas de Trakt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraktMovie {
    pub title: String,
    pub year: Option<u32>,
    pub ids: TraktIds,
}

/// Metadatos mínimos de serie en respuestas de Trakt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraktShow {
    pub title: String,
    pub year: Option<u32>,
    pub ids: TraktIds,
}

/// Elemento de episodio para solicitudes de scrobble en Trakt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraktEpisodeSpec {
    pub season: u32,
    pub number: u32,
}

/// Cuerpo de `POST /scrobble/{start|pause|stop}` para película.
#[derive(Debug, Clone, Serialize)]
pub struct TraktMovieScrobbleBody {
    pub movie: TraktMovieRef,
    pub progress: f64,
}

/// Referencia ligera de película para scrobble.
#[derive(Debug, Clone, Serialize)]
pub struct TraktMovieRef {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<u32>,
    pub ids: TraktIds,
}

/// Cuerpo de `POST /scrobble/{start|pause|stop}` para episodio de serie.
#[derive(Debug, Clone, Serialize)]
pub struct TraktEpisodeScrobbleBody {
    pub show: TraktShowRef,
    pub episode: TraktEpisodeSpec,
    pub progress: f64,
}

/// Referencia ligera de serie para scrobble.
#[derive(Debug, Clone, Serialize)]
pub struct TraktShowRef {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<u32>,
    pub ids: TraktIds,
}

/// Elemento devuelto por `/sync/watchlist/movies` o `/sync/watchlist/shows`.
#[derive(Debug, Clone, Deserialize)]
pub struct TraktWatchlistEntry {
    pub rank: Option<u64>,
    #[serde(rename = "type")]
    pub entry_type: String,
    pub movie: Option<TraktMovie>,
    pub show: Option<TraktShow>,
}

/// Elemento devuelto por `/sync/watched/movies`.
#[derive(Debug, Clone, Deserialize)]
pub struct TraktWatchedMovieEntry {
    pub plays: Option<u64>,
    pub movie: TraktMovie,
}

/// Elemento devuelto por `/sync/watched/shows`.
#[derive(Debug, Clone, Deserialize)]
pub struct TraktWatchedShowEntry {
    pub plays: Option<u64>,
    pub show: TraktShow,
}

/// Acción canónica de scrobble en la API de Trakt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrobbleAction {
    Start,
    Pause,
    Stop,
}

impl ScrobbleAction {
    /// Segmento de ruta en la API `/scrobble/{action}`.
    pub fn as_path_segment(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Pause => "pause",
            Self::Stop => "stop",
        }
    }
}
