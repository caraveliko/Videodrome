// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Subcomando `mule-cli kad` para gestionar la red DHT Kademlia.

use crate::client::{run_async, ConnectionConfig, DaemonHttpClient};
use crate::output::{emit_result, simple_rpc};
use clap::Subcommand;
use serde_json::{json, Value};

/// Acciones disponibles bajo `mule-cli kad`.
#[derive(Debug, Clone, Subcommand)]
pub enum KadAction {
    /// Muestra el estado de Kad DHT (puerto UDP, contactos, Firewalled/Open)
    Status,
    /// Inicia el listener UDP de Kad
    Start {
        /// Puerto UDP opcional
        #[arg(long)]
        port: Option<u16>,
    },
    /// Detiene el listener UDP de Kad
    Stop,
    /// Lanza el bootstrap de Kad contra una IP y puerto conocidos
    Bootstrap {
        /// Dirección IP del nodo semilla
        ip: String,
        /// Puerto UDP del nodo semilla
        port: u16,
    },
    /// Descarga e importa `nodes.dat` desde una URL para hacer bootstrap
    BootstrapUrl {
        /// URL del archivo `nodes.dat`
        url: String,
    },
    /// Envía un ping Kad a un contacto
    Ping {
        /// Dirección IP
        ip: String,
        /// Puerto UDP
        port: u16,
    },
    /// Lista los contactos actuales en la tabla de enrutamiento Kad
    Contacts,
    /// Limpia todos los contactos Kad
    ClearContacts,
    /// Importa un archivo `nodes.dat` local
    ImportNodes {
        /// Ruta al archivo `nodes.dat`
        path: String,
    },
}

/// Ejecuta de forma síncrona el subcomando `kad`.
pub fn run_kad(
    conn: &ConnectionConfig,
    action: KadAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    run_async(execute_kad(conn, action, json_mode))
}

/// Ejecuta de forma asíncrona la acción solicitada de `kad`.
pub async fn execute_kad(
    conn: &ConnectionConfig,
    action: KadAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let client = DaemonHttpClient::new(&conn.base_url, conn.token.clone())?;

    match action {
        KadAction::Status => {
            let res = client.call_rpc("kad.status", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        KadAction::Start { port } => {
            let params = match port {
                Some(p) => json!({ "udpPort": p }),
                None => json!({}),
            };
            simple_rpc(
                &client,
                "kad.startUdp",
                params,
                json_mode,
                "Kad UDP iniciado",
            )
            .await?;
        }
        KadAction::Stop => {
            simple_rpc(
                &client,
                "kad.stopUdp",
                json!({}),
                json_mode,
                "Kad UDP detenido",
            )
            .await?;
        }
        KadAction::Bootstrap { ip, port } => {
            simple_rpc(
                &client,
                "kad.bootstrap",
                json!({ "ip": ip, "port": port }),
                json_mode,
                "Bootstrap Kad enviado",
            )
            .await?;
        }
        KadAction::BootstrapUrl { url } => {
            simple_rpc(
                &client,
                "kad.bootstrapFromUrl",
                json!({ "url": url }),
                json_mode,
                "Bootstrap Kad desde URL completado",
            )
            .await?;
        }
        KadAction::Ping { ip, port } => {
            let res = client
                .call_rpc("kad.ping", json!({ "ip": ip, "port": port }))
                .await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        KadAction::Contacts => {
            let res = client.call_rpc("kad.listContacts", json!({})).await?;
            emit_result(&res, json_mode, print_kad_contacts)?;
        }
        KadAction::ClearContacts => {
            simple_rpc(
                &client,
                "kad.clearContacts",
                json!({}),
                json_mode,
                "Contactos Kad vaciados",
            )
            .await?;
        }
        KadAction::ImportNodes { path } => {
            simple_rpc(
                &client,
                "kad.importNodesDat",
                json!({ "path": path }),
                json_mode,
                "Archivo nodes.dat importado",
            )
            .await?;
        }
    }

    Ok(())
}

/// Imprime un resumen de contactos Kad.
fn print_kad_contacts(v: &Value) {
    let items = v
        .get("contacts")
        .and_then(|x| x.as_array())
        .or_else(|| v.as_array());
    let Some(arr) = items else {
        println!("Sin contactos Kad.");
        return;
    };
    println!("Contactos Kad: {}", arr.len());
    for c in arr {
        let ip = c.get("ip").and_then(|x| x.as_str()).unwrap_or("—");
        let udp = c.get("udpPort").and_then(|x| x.as_u64()).unwrap_or(0);
        let ver = c.get("version").and_then(|x| x.as_u64()).unwrap_or(0);
        println!("  {ip}:{udp} (v{ver})");
    }
}
