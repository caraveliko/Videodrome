// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue, CONTENT_TYPE};
use serde::de::DeserializeOwned;
use serde::Serialize;

use super::types::{
    DeviceCodeResponse, ScrobbleAction, TokenResponse, TraktWatchedMovieEntry,
    TraktWatchedShowEntry, TraktWatchlistEntry,
};

/// URL base oficial de la API v2 de Trakt.tv.
const TRAKT_API_BASE_URL: &str = "https://api.trakt.tv";
/// Versión de la API de Trakt exigida en la cabecera `trakt-api-version`.
const TRAKT_API_VERSION: &str = "2";
/// Tiempo máximo de espera por petición HTTP a Trakt (segundos).
const TRAKT_HTTP_TIMEOUT_SECS: u64 = 15;
/// Agente de usuario enviado a la API de Trakt.
const TRAKT_USER_AGENT: &str = concat!("Videodrome/", env!("CARGO_PKG_VERSION"));

/// Resultado del sondeo de autorización por dispositivo (`POST /oauth/device/token`).
#[derive(Debug)]
pub enum DevicePollOutcome {
    Authorized(TokenResponse),
    Pending,
    SlowDown,
    ExpiredOrDenied(String),
}

/// Cliente HTTP ligero para la API v2 de Trakt.tv.
#[derive(Clone)]
pub struct TraktClient {
    http: reqwest::Client,
}

impl TraktClient {
    /// Crea un cliente HTTP configurado con tiempos de espera acotados.
    pub fn new() -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(TRAKT_HTTP_TIMEOUT_SECS))
            .user_agent(TRAKT_USER_AGENT)
            .build()
            .map_err(|e| format!("Error inicializando cliente HTTP de Trakt: {e}"))?;
        Ok(Self { http })
    }

    fn build_headers(client_id: &str, access_token: Option<&str>) -> Result<HeaderMap, String> {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(
            "trakt-api-version",
            HeaderValue::from_static(TRAKT_API_VERSION),
        );
        let cid_val = HeaderValue::from_str(client_id.trim())
            .map_err(|_| "Client ID de Trakt contiene caracteres inválidos".to_string())?;
        headers.insert("trakt-api-key", cid_val);
        if let Some(tok) = access_token {
            let auth = format!("Bearer {}", tok.trim());
            let auth_val = HeaderValue::from_str(&auth)
                .map_err(|_| "Token de acceso de Trakt inválido".to_string())?;
            headers.insert(reqwest::header::AUTHORIZATION, auth_val);
        }
        Ok(headers)
    }

    async fn decode_json<T: DeserializeOwned>(resp: reqwest::Response, ctx: &str) -> Result<T, String> {
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("Error leyendo cuerpo HTTP de {ctx}: {e}"))?;
        serde_json::from_slice::<T>(&bytes)
            .map_err(|e| format!("Error decodificando JSON de {ctx}: {e}"))
    }

    /// Solicita un código de dispositivo para iniciar el flujo OAuth Device Flow.
    pub async fn request_device_code(&self, client_id: &str) -> Result<DeviceCodeResponse, String> {
        let url = format!("{TRAKT_API_BASE_URL}/oauth/device/code");
        let headers = Self::build_headers(client_id, None)?;
        let payload = serde_json::to_vec(&serde_json::json!({ "client_id": client_id.trim() }))
            .map_err(|e| e.to_string())?;
        let resp = self
            .http
            .post(&url)
            .headers(headers)
            .body(payload)
            .send()
            .await
            .map_err(|e| format!("Error conectando con Trakt: {e}"))?;
        if !resp.status().is_success() {
            let code = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(format!("Trakt rechazó device/code ({code}): {body}"));
        }
        Self::decode_json(resp, "Trakt device/code").await
    }

    /// Comprueba si el usuario ya autorizó el código de dispositivo en `trakt.tv/activate`.
    pub async fn poll_device_token(
        &self,
        client_id: &str,
        client_secret: &str,
        device_code: &str,
    ) -> Result<DevicePollOutcome, String> {
        let url = format!("{TRAKT_API_BASE_URL}/oauth/device/token");
        let headers = Self::build_headers(client_id, None)?;
        let payload = serde_json::to_vec(&serde_json::json!({
            "code": device_code.trim(),
            "client_id": client_id.trim(),
            "client_secret": client_secret.trim(),
        }))
        .map_err(|e| e.to_string())?;
        let resp = self
            .http
            .post(&url)
            .headers(headers)
            .body(payload)
            .send()
            .await
            .map_err(|e| format!("Error consultando token de Trakt: {e}"))?;

        match resp.status().as_u16() {
            200 => {
                let tok = Self::decode_json(resp, "Trakt device/token").await?;
                Ok(DevicePollOutcome::Authorized(tok))
            }
            400 => Ok(DevicePollOutcome::Pending),
            429 => Ok(DevicePollOutcome::SlowDown),
            404 | 410 | 418 => Ok(DevicePollOutcome::ExpiredOrDenied(
                "Código caducado o autorización denegada en Trakt".to_string(),
            )),
            other => {
                let body = resp.text().await.unwrap_or_default();
                Err(format!("Error HTTP {other} en Trakt device/token: {body}"))
            }
        }
    }

    /// Renueva un `access_token` caducado mediante `refresh_token`.
    pub async fn refresh_access_token(
        &self,
        client_id: &str,
        client_secret: &str,
        refresh_token: &str,
    ) -> Result<TokenResponse, String> {
        let url = format!("{TRAKT_API_BASE_URL}/oauth/token");
        let headers = Self::build_headers(client_id, None)?;
        let payload = serde_json::to_vec(&serde_json::json!({
            "refresh_token": refresh_token.trim(),
            "client_id": client_id.trim(),
            "client_secret": client_secret.trim(),
            "redirect_uri": "urn:ietf:wg:oauth:2.0:oob",
            "grant_type": "refresh_token",
        }))
        .map_err(|e| e.to_string())?;
        let resp = self
            .http
            .post(&url)
            .headers(headers)
            .body(payload)
            .send()
            .await
            .map_err(|e| format!("Error renovando token de Trakt: {e}"))?;
        if !resp.status().is_success() {
            let code = resp.status();
            return Err(format!("No se pudo renovar el token de Trakt ({code})"));
        }
        Self::decode_json(resp, "Trakt oauth/token").await
    }

    /// Obtiene el nombre de usuario de la cuenta conectada en Trakt.
    pub async fn fetch_username(
        &self,
        client_id: &str,
        access_token: &str,
    ) -> Result<String, String> {
        let url = format!("{TRAKT_API_BASE_URL}/users/settings");
        let headers = Self::build_headers(client_id, Some(access_token))?;
        let resp = self
            .http
            .get(&url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| format!("Error obteniendo perfil de Trakt: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Error HTTP {} leyendo perfil Trakt", resp.status()));
        }
        let val: serde_json::Value = Self::decode_json(resp, "Trakt /users/settings").await?;
        let username = val["user"]["username"]
            .as_str()
            .or_else(|| val["user"]["ids"]["slug"].as_str())
            .unwrap_or("usuario")
            .to_string();
        Ok(username)
    }

    /// Envía un evento de scrobble (`start`, `pause`, `stop`) a Trakt.
    pub async fn send_scrobble<T: Serialize>(
        &self,
        client_id: &str,
        access_token: &str,
        action: ScrobbleAction,
        body: &T,
    ) -> Result<(), String> {
        let url = format!("{TRAKT_API_BASE_URL}/scrobble/{}", action.as_path_segment());
        let headers = Self::build_headers(client_id, Some(access_token))?;
        let payload = serde_json::to_vec(body).map_err(|e| e.to_string())?;
        let resp = self
            .http
            .post(&url)
            .headers(headers)
            .body(payload)
            .send()
            .await
            .map_err(|e| format!("Error enviando scrobble a Trakt: {e}"))?;
        if !resp.status().is_success() && resp.status().as_u16() != 409 {
            let code = resp.status();
            let txt = resp.text().await.unwrap_or_default();
            return Err(format!("Trakt scrobble ({code}): {txt}"));
        }
        Ok(())
    }

    /// Descarga la Watchlist de películas (`movies`) o series (`shows`) del usuario.
    pub async fn fetch_watchlist(
        &self,
        client_id: &str,
        access_token: &str,
        media_kind: &str,
    ) -> Result<Vec<TraktWatchlistEntry>, String> {
        let url = format!("{TRAKT_API_BASE_URL}/sync/watchlist/{media_kind}");
        let headers = Self::build_headers(client_id, Some(access_token))?;
        let resp = self
            .http
            .get(&url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| format!("Error consultando Watchlist de Trakt: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "Error HTTP {} leyendo Watchlist de Trakt",
                resp.status()
            ));
        }
        Self::decode_json(resp, "Trakt watchlist").await
    }

    /// Descarga los títulos ya marcados como vistos en Trakt (`movies`).
    pub async fn fetch_watched_movies(
        &self,
        client_id: &str,
        access_token: &str,
    ) -> Result<Vec<TraktWatchedMovieEntry>, String> {
        let url = format!("{TRAKT_API_BASE_URL}/sync/watched/movies");
        let headers = Self::build_headers(client_id, Some(access_token))?;
        let resp = self
            .http
            .get(&url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| format!("Error consultando películas vistas en Trakt: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "Error HTTP {} leyendo películas vistas en Trakt",
                resp.status()
            ));
        }
        Self::decode_json(resp, "Trakt watched/movies").await
    }

    /// Descarga las series marcadas como vistas en Trakt.
    pub async fn fetch_watched_shows(
        &self,
        client_id: &str,
        access_token: &str,
    ) -> Result<Vec<TraktWatchedShowEntry>, String> {
        let url = format!("{TRAKT_API_BASE_URL}/sync/watched/shows");
        let headers = Self::build_headers(client_id, Some(access_token))?;
        let resp = self
            .http
            .get(&url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| format!("Error consultando series vistas en Trakt: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "Error HTTP {} leyendo series vistas en Trakt",
                resp.status()
            ));
        }
        Self::decode_json(resp, "Trakt watched/shows").await
    }
}
