// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

use serde_json::{json, Value};
use uuid::Uuid;

use crate::error::JsonRpcError;
use crate::services::downloads::now_ms;
use crate::state::AppState;

/// Lista todos los indexadores Torznab externos configurados (enmascarando la clave API)
pub async fn handle_indexer_list(state: &AppState) -> Result<Value, JsonRpcError> {
    let dl_svc = state.downloads.lock().await;
    let mut list = dl_svc
        .db()
        .list_external_indexers()
        .map_err(|e| JsonRpcError::business(e.to_string()))?;
    for idx in &mut list {
        if !idx.api_key.is_empty() {
            idx.api_key = crate::rpc::handlers::settings::MASKED_SECRET_SENTINEL.to_string();
        }
    }
    serde_json::to_value(list)
        .map_err(|e| JsonRpcError::business(format!("Serialization error: {e}")))
}

/// Añade un indexador Torznab externo (ej.: feed de Jackett / Prowlarr)
pub async fn handle_indexer_add(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let params = params.ok_or_else(|| JsonRpcError::invalid_params("Missing params object"))?;
    let name = params["name"]
        .as_str()
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'name' parameter"))?;
    let base_url = params["baseUrl"]
        .as_str()
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'baseUrl' parameter"))?
        .trim();
    mule_network_policy::parse_service_url(base_url)
        .map_err(|e| JsonRpcError::invalid_params(&format!("Invalid 'baseUrl': {e}")))?;
    let api_key = params["apiKey"].as_str().unwrap_or("");
    let enabled = params["enabled"].as_bool().unwrap_or(true);

    let mut indexer = mule_core::model::ExternalIndexer {
        id: Uuid::new_v4().to_string(),
        name: name.to_string(),
        base_url: base_url.to_string(),
        api_key: api_key.to_string(),
        enabled,
        created_at: now_ms(),
    };

    let dl_svc = state.downloads.lock().await;
    dl_svc
        .db()
        .insert_external_indexer(&indexer)
        .map_err(|e| JsonRpcError::business(e.to_string()))?;

    if !indexer.api_key.is_empty() {
        indexer.api_key = crate::rpc::handlers::settings::MASKED_SECRET_SENTINEL.to_string();
    }
    serde_json::to_value(&indexer)
        .map_err(|e| JsonRpcError::business(format!("Serialization error: {e}")))
}

/// Elimina un indexador externo
pub async fn handle_indexer_delete(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let params = params.ok_or_else(|| JsonRpcError::invalid_params("Missing params object"))?;
    let id = params["id"]
        .as_str()
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'id' parameter"))?;

    let dl_svc = state.downloads.lock().await;
    let ok = dl_svc
        .db()
        .delete_external_indexer(id)
        .map_err(|e| JsonRpcError::business(e.to_string()))?;

    Ok(json!({ "success": ok }))
}
