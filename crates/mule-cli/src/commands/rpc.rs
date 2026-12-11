// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Subcomando genérico `mule-cli rpc` para invocar cualquier método JSON-RPC de `mule-daemon`.

use crate::client::{run_async, ConnectionConfig, DaemonHttpClient, DaemonWsClient};
use serde_json::{json, Value};

/// Ejecuta de forma síncrona una llamada JSON-RPC genérica contra el demonio.
pub fn run_rpc(
    conn: &ConnectionConfig,
    method: &str,
    params_raw: Option<&str>,
    use_ws: bool,
    compact_json: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let params = parse_params(params_raw)?;
    let result = run_async(execute_rpc(conn, method, params, use_ws))?;

    if compact_json {
        println!("{}", serde_json::to_string(&result)?);
    } else {
        println!("{}", serde_json::to_string_pretty(&result)?);
    }

    Ok(())
}

/// Ejecuta de forma asíncrona una llamada JSON-RPC por HTTP o WebSocket (reutilizable en pruebas).
pub async fn execute_rpc(
    conn: &ConnectionConfig,
    method: &str,
    params: Value,
    use_ws: bool,
) -> Result<Value, Box<dyn std::error::Error>> {
    if use_ws {
        let mut ws = DaemonWsClient::connect(&conn.base_url, conn.token.as_deref()).await?;
        let res = ws.call_rpc(method, params).await?;
        Ok(res)
    } else {
        let http = DaemonHttpClient::new(&conn.base_url, conn.token.clone())?;
        let res = http.call_rpc(method, params).await?;
        Ok(res)
    }
}

/// Analiza los parámetros JSON opcionales, devolviendo `{}` si se omiten.
fn parse_params(params_raw: Option<&str>) -> Result<Value, Box<dyn std::error::Error>> {
    match params_raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Ok(serde_json::from_str(raw)?),
        None => Ok(json!({})),
    }
}
