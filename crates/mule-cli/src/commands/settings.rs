// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Subcomando `mule-cli settings` (`cfg`) para ajustes, historial y notificaciones.

use crate::client::{run_async, ConnectionConfig, DaemonHttpClient};
use crate::output::{emit_result, simple_rpc};
use clap::Subcommand;
use serde_json::{json, Value};

/// Acciones disponibles bajo `mule-cli settings`.
#[derive(Debug, Clone, Subcommand)]
pub enum SettingsAction {
    /// Muestra todos los ajustes o una clave concreta
    Get {
        /// Clave opcional de ajuste (ej. `nickname`, `ed2kPort`)
        key: Option<String>,
    },
    /// Modifica un ajuste en caliente (acepta JSON, booleanos, números o cadenas)
    Set {
        /// Clave del ajuste (ej. `minUploadKbs`, `logLevel`, `ussEnabled`)
        key: String,
        /// Nuevo valor
        value: String,
    },
    /// Lista directorios en el servidor para seleccionar rutas
    ListDirs {
        /// Ruta base opcional
        path: Option<String>,
    },
    /// Lista el historial de transferencias completadas
    History,
    /// Muestra estadísticas acumuladas del historial
    HistoryStats,
    /// Limpia el historial de transferencias
    HistoryClear,
    /// Lista las notificaciones recientes
    Notifications,
    /// Marca todas las notificaciones como leídas
    NotificationsRead,
    /// Envía una notificación de prueba al canal configurado
    NotificationsTest,
}

/// Ejecuta de forma síncrona el subcomando `settings`.
pub fn run_settings(
    conn: &ConnectionConfig,
    action: SettingsAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    run_async(execute_settings(conn, action, json_mode))
}

/// Ejecuta de forma asíncrona la acción solicitada de `settings`.
async fn execute_settings(
    conn: &ConnectionConfig,
    action: SettingsAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let client = DaemonHttpClient::new(&conn.base_url, conn.token.clone())?;
    match action {
        SettingsAction::Get { key } => {
            let res = client.call_rpc("settings.get", json!({})).await?;
            if let Some(k) = key {
                let val = res.get(&k).cloned().unwrap_or(Value::Null);
                emit_result(&val, json_mode, |v| {
                    println!(
                        "{k} = {}",
                        serde_json::to_string_pretty(v).unwrap_or_default()
                    );
                })?;
            } else {
                emit_result(&res, json_mode, |v| {
                    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
                })?;
            }
        }
        SettingsAction::Set { key, value } => {
            let parsed_val: Value = serde_json::from_str(&value).unwrap_or(Value::String(value));
            let mut params = serde_json::Map::new();
            params.insert(key.clone(), parsed_val);
            let res = client
                .call_rpc("settings.set", Value::Object(params))
                .await?;
            emit_result(&res, json_mode, |_| {
                println!("Ajuste «{key}» actualizado.");
            })?;
        }
        SettingsAction::ListDirs { path } => {
            let params = match path {
                Some(p) => json!({ "path": p }),
                None => json!({}),
            };
            let res = client.call_rpc("settings.listDirs", params).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        SettingsAction::History => {
            let res = client.call_rpc("history.list", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        SettingsAction::HistoryStats => {
            let res = client.call_rpc("history.stats", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        SettingsAction::HistoryClear => {
            simple_rpc(
                &client,
                "history.clear",
                json!({}),
                json_mode,
                "Historial limpiado",
            )
            .await?;
        }
        SettingsAction::Notifications => {
            let res = client.call_rpc("notifications.list", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        SettingsAction::NotificationsRead => {
            simple_rpc(
                &client,
                "notifications.markRead",
                json!({ "all": true }),
                json_mode,
                "Notificaciones marcadas como leídas",
            )
            .await?;
        }
        SettingsAction::NotificationsTest => {
            simple_rpc(
                &client,
                "notifications.test",
                json!({}),
                json_mode,
                "Notificación de prueba enviada",
            )
            .await?;
        }
    }
    Ok(())
}
