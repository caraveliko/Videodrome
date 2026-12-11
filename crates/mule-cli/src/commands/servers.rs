// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Subcomando `mule-cli servers` (`srv`) para gestionar servidores eD2K.

use crate::client::{run_async, ConnectionConfig, DaemonHttpClient};
use crate::output::{emit_result, simple_rpc, truncate};
use clap::Subcommand;
use serde_json::{json, Value};

/// Ancho máximo del nombre del servidor en la tabla.
const SERVER_NAME_MAX_CHARS: usize = 28;

/// Acciones disponibles bajo `mule-cli servers`.
#[derive(Debug, Clone, Subcommand)]
pub enum ServersAction {
    /// Lista los servidores eD2K registrados
    List,
    /// Muestra el estado de la conexión actual al servidor eD2K
    Status,
    /// Conecta con un servidor por dirección (`ip:puerto`) o automático si se omite
    Connect {
        /// Dirección `ip:puerto` opcional
        address: Option<String>,
    },
    /// Desconecta del servidor eD2K actual
    Disconnect,
    /// Habilita un servidor eD2K
    Enable {
        /// Dirección `ip:puerto`
        address: String,
    },
    /// Deshabilita un servidor eD2K
    Disable {
        /// Dirección `ip:puerto`
        address: String,
    },
    /// Elimina un servidor de la lista
    Delete {
        /// Dirección `ip:puerto`
        address: String,
    },
    /// Vacía toda la lista de servidores
    Clear,
    /// Actualiza la lista de servidores desde una URL `server.met`
    UpdateUrl {
        /// URL del archivo `server.met`
        url: String,
    },
    /// Importa un archivo local `server.met`
    ImportMet {
        /// Ruta al archivo `server.met`
        path: String,
    },
}

/// Ejecuta de forma síncrona el subcomando `servers`.
pub fn run_servers(
    conn: &ConnectionConfig,
    action: ServersAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    run_async(execute_servers(conn, action, json_mode))
}

/// Ejecuta de forma asíncrona la acción solicitada de `servers`.
pub async fn execute_servers(
    conn: &ConnectionConfig,
    action: ServersAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let client = DaemonHttpClient::new(&conn.base_url, conn.token.clone())?;

    match action {
        ServersAction::List => {
            let res = client.call_rpc("servers.list", json!({})).await?;
            emit_result(&res, json_mode, print_servers_table)?;
        }
        ServersAction::Status => {
            let res = client.call_rpc("servers.status", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        ServersAction::Connect { address } => {
            let params = match address {
                Some(addr) => json!({ "address": addr }),
                None => json!({}),
            };
            simple_rpc(
                &client,
                "servers.connect",
                params,
                json_mode,
                "Conexión a servidor solicitada",
            )
            .await?;
        }
        ServersAction::Disconnect => {
            simple_rpc(
                &client,
                "servers.disconnect",
                json!({}),
                json_mode,
                "Desconectado del servidor eD2K",
            )
            .await?;
        }
        ServersAction::Enable { address } => {
            simple_rpc(
                &client,
                "servers.setEnabled",
                json!({ "address": address, "enabled": true }),
                json_mode,
                "Servidor habilitado",
            )
            .await?;
        }
        ServersAction::Disable { address } => {
            simple_rpc(
                &client,
                "servers.setEnabled",
                json!({ "address": address, "enabled": false }),
                json_mode,
                "Servidor deshabilitado",
            )
            .await?;
        }
        ServersAction::Delete { address } => {
            simple_rpc(
                &client,
                "servers.delete",
                json!({ "address": address }),
                json_mode,
                "Servidor eliminado",
            )
            .await?;
        }
        ServersAction::Clear => {
            simple_rpc(
                &client,
                "servers.clear",
                json!({}),
                json_mode,
                "Lista de servidores vaciada",
            )
            .await?;
        }
        ServersAction::UpdateUrl { url } => {
            simple_rpc(
                &client,
                "servers.updateFromUrl",
                json!({ "url": url }),
                json_mode,
                "Servidores actualizados desde URL",
            )
            .await?;
        }
        ServersAction::ImportMet { path } => {
            simple_rpc(
                &client,
                "servers.importMet",
                json!({ "filePath": path }),
                json_mode,
                "Archivo server.met importado",
            )
            .await?;
        }
    }

    Ok(())
}

/// Imprime la tabla de servidores eD2K.
fn print_servers_table(v: &Value) {
    let items = v
        .get("servers")
        .and_then(|x| x.as_array())
        .or_else(|| v.as_array());

    let Some(arr) = items else {
        println!("No hay servidores.");
        return;
    };
    if arr.is_empty() {
        println!("Lista de servidores vacía.");
        return;
    }

    println!(
        "{:<22}  {:<28}  {:>8}  {:>8}  ACTIVO",
        "DIRECCIÓN", "NOMBRE", "USUARIOS", "ARCHIVOS"
    );
    for s in arr {
        let addr = s.get("address").and_then(|x| x.as_str()).unwrap_or("—");
        let name = s.get("name").and_then(|x| x.as_str()).unwrap_or("—");
        let users = s.get("users").and_then(|x| x.as_u64()).unwrap_or(0);
        let files = s.get("files").and_then(|x| x.as_u64()).unwrap_or(0);
        let enabled = s.get("enabled").and_then(|x| x.as_bool()).unwrap_or(true);
        println!(
            "{:<22}  {:<28}  {:>8}  {:>8}  {}",
            addr,
            truncate(name, SERVER_NAME_MAX_CHARS),
            users,
            files,
            if enabled { "sí" } else { "no" }
        );
    }
}
