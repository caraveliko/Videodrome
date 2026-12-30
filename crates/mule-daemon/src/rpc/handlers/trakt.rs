// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

use serde_json::{json, Value};

use crate::error::JsonRpcError;
use crate::services::trakt::TraktService;
use crate::state::AppState;

/// Devuelve el estado de vinculación y preferencias de Trakt.tv (`trakt.status`).
pub async fn handle_trakt_status(state: &AppState) -> Result<Value, JsonRpcError> {
    Ok(TraktService::get_status(state).await)
}

/// Inicia el flujo OAuth Device Flow para vincular la cuenta de Trakt.tv (`trakt.startAuth`).
pub async fn handle_trakt_start_auth(state: &AppState) -> Result<Value, JsonRpcError> {
    TraktService::start_device_auth(state)
        .await
        .map_err(JsonRpcError::business)
}

/// Comprueba si el usuario ha autorizado la aplicación en `trakt.tv/activate` (`trakt.pollAuth`).
pub async fn handle_trakt_poll_auth(state: &AppState) -> Result<Value, JsonRpcError> {
    TraktService::poll_device_auth(state)
        .await
        .map_err(JsonRpcError::business)
}

/// Desvincula la cuenta de Trakt.tv eliminando los tokens almacenados (`trakt.disconnect`).
pub async fn handle_trakt_disconnect(state: &AppState) -> Result<Value, JsonRpcError> {
    TraktService::disconnect(state)
        .await
        .map_err(JsonRpcError::business)?;
    Ok(json!({ "ok": true }))
}

/// Importa películas y series desde la Watchlist de Trakt a la biblioteca (`trakt.syncWatchlist`).
pub async fn handle_trakt_sync_watchlist(state: &AppState) -> Result<Value, JsonRpcError> {
    TraktService::sync_watchlist_to_library(state)
        .await
        .map_err(JsonRpcError::business)
}

/// Devuelve el mapa de identificadores vistos en Trakt (`trakt.watchedMap`).
pub async fn handle_trakt_watched_map(state: &AppState) -> Result<Value, JsonRpcError> {
    TraktService::get_watched_ids(state)
        .await
        .map_err(JsonRpcError::business)
}
