// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Subcomando `mule-cli shares` para gestionar archivos compartidos, subidas y categorías.

use crate::client::{run_async, ConnectionConfig, DaemonHttpClient};
use crate::output::{emit_result, simple_rpc};
use clap::Subcommand;
use serde_json::json;

/// Acciones disponibles bajo `mule-cli shares`.
#[derive(Debug, Clone, Subcommand)]
pub enum SharesAction {
    /// Lista los archivos y directorios compartidos
    List,
    /// Añade un archivo o carpeta a compartidos
    Add {
        /// Ruta en el servidor
        path: String,
    },
    /// Elimina un recurso de compartidos
    Remove {
        /// Identificador del recurso compartido
        id: String,
    },
    /// Reescanea todos los archivos compartidos
    Rescan,
    /// Habilita o deshabilita un recurso compartido
    SetEnabled {
        /// Identificador del recurso compartido
        id: String,
        /// `true` para habilitar, `false` para deshabilitar
        enabled: bool,
    },
    /// Lista las subidas activas hacia pares
    Uploads,
    /// Lista las categorías configuradas
    Categories,
    /// Crea una nueva categoría
    CategoryCreate {
        /// Nombre de la categoría
        name: String,
        /// Directorio de destino opcional
        #[arg(long)]
        dir: Option<String>,
    },
    /// Elimina una categoría
    CategoryDelete {
        /// Identificador de la categoría
        id: String,
    },
}

/// Ejecuta de forma síncrona el subcomando `shares`.
pub fn run_shares(
    conn: &ConnectionConfig,
    action: SharesAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    run_async(execute_shares(conn, action, json_mode))
}

/// Ejecuta de forma asíncrona la acción solicitada de `shares`.
async fn execute_shares(
    conn: &ConnectionConfig,
    action: SharesAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let client = DaemonHttpClient::new(&conn.base_url, conn.token.clone())?;
    match action {
        SharesAction::List => {
            let res = client.call_rpc("shares.list", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        SharesAction::Add { path } => {
            simple_rpc(
                &client,
                "shares.add",
                json!({ "path": path }),
                json_mode,
                "Recurso añadido a compartidos",
            )
            .await?;
        }
        SharesAction::Remove { id } => {
            simple_rpc(
                &client,
                "shares.remove",
                json!({ "id": id }),
                json_mode,
                "Recurso eliminado de compartidos",
            )
            .await?;
        }
        SharesAction::Rescan => {
            simple_rpc(
                &client,
                "shares.rescan",
                json!({}),
                json_mode,
                "Reescaneo de compartidos iniciado",
            )
            .await?;
        }
        SharesAction::SetEnabled { id, enabled } => {
            simple_rpc(
                &client,
                "shares.setEnabled",
                json!({ "id": id, "enabled": enabled }),
                json_mode,
                "Estado de compartido actualizado",
            )
            .await?;
        }
        SharesAction::Uploads => {
            let res = client.call_rpc("uploads.list", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        SharesAction::Categories => {
            let res = client.call_rpc("categories.list", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        SharesAction::CategoryCreate { name, dir } => {
            let mut params = json!({ "name": name });
            if let Some(d) = dir {
                params["directory"] = json!(d);
            }
            let res = client.call_rpc("categories.create", params).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        SharesAction::CategoryDelete { id } => {
            simple_rpc(
                &client,
                "categories.delete",
                json!({ "id": id }),
                json_mode,
                "Categoría eliminada",
            )
            .await?;
        }
    }
    Ok(())
}
