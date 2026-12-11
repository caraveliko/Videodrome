// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Subcomandos `mule-cli identity`, `credits` y `friends` para identidad criptográfica, créditos y amigos.

use crate::client::{run_async, ConnectionConfig, DaemonHttpClient};
use crate::output::{emit_result, simple_rpc};
use clap::Subcommand;
use serde_json::json;

/// Acciones disponibles bajo `mule-cli identity`.
#[derive(Debug, Clone, Subcommand)]
pub enum IdentityAction {
    /// Muestra el estado de la identidad criptográfica (RSA/Ed25519/hash de usuario)
    Status,
    /// Rota la identidad del nodo
    Rotate,
    /// Importa una identidad clásica de eMule (`cryptkey.dat` / `preferences.dat`)
    Import {
        /// Ruta al archivo o directorio de identidad
        path: String,
    },
}

/// Acciones disponibles bajo `mule-cli credits`.
#[derive(Debug, Clone, Subcommand)]
pub enum CreditsAction {
    /// Lista los pares con créditos registrados
    List,
    /// Muestra estadísticas agregadas del sistema de créditos
    Stats,
    /// Importa un archivo `clients.met`
    Import {
        /// Ruta al archivo `clients.met`
        path: String,
    },
}

/// Acciones disponibles bajo `mule-cli friends`.
#[derive(Debug, Clone, Subcommand)]
pub enum FriendsAction {
    /// Lista los amigos registrados
    List,
    /// Añade un amigo por hash de usuario y nombre opcional
    Add {
        /// Hash hexadecimal de usuario (32 caracteres)
        user_hash: String,
        /// Nombre descriptivo opcional
        #[arg(long)]
        name: Option<String>,
    },
    /// Elimina un amigo por hash o identificador
    Remove {
        /// Hash o identificador del amigo
        id: String,
    },
    /// Importa un archivo `emfriends.met`
    Import {
        /// Ruta al archivo `emfriends.met`
        path: String,
    },
}

/// Ejecuta de forma síncrona `identity`.
pub fn run_identity(
    conn: &ConnectionConfig,
    action: IdentityAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    run_async(execute_identity(conn, action, json_mode))
}

/// Ejecuta de forma asíncrona `identity`.
pub async fn execute_identity(
    conn: &ConnectionConfig,
    action: IdentityAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let client = DaemonHttpClient::new(&conn.base_url, conn.token.clone())?;
    match action {
        IdentityAction::Status => {
            let res = client.call_rpc("identity.status", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        IdentityAction::Rotate => {
            simple_rpc(
                &client,
                "identity.rotate",
                json!({}),
                json_mode,
                "Identidad rotada",
            )
            .await?;
        }
        IdentityAction::Import { path } => {
            simple_rpc(
                &client,
                "identity.importEmuleIdentity",
                json!({ "path": path }),
                json_mode,
                "Identidad eMule importada",
            )
            .await?;
        }
    }
    Ok(())
}

/// Ejecuta de forma síncrona `credits`.
pub fn run_credits(
    conn: &ConnectionConfig,
    action: CreditsAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    run_async(execute_credits(conn, action, json_mode))
}

/// Ejecuta de forma asíncrona `credits`.
pub async fn execute_credits(
    conn: &ConnectionConfig,
    action: CreditsAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let client = DaemonHttpClient::new(&conn.base_url, conn.token.clone())?;
    match action {
        CreditsAction::List => {
            let res = client.call_rpc("credits.list", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        CreditsAction::Stats => {
            let res = client.call_rpc("credits.stats", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        CreditsAction::Import { path } => {
            simple_rpc(
                &client,
                "credits.importClientsMet",
                json!({ "path": path }),
                json_mode,
                "Archivo clients.met importado",
            )
            .await?;
        }
    }
    Ok(())
}

/// Ejecuta de forma síncrona `friends`.
pub fn run_friends(
    conn: &ConnectionConfig,
    action: FriendsAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    run_async(execute_friends(conn, action, json_mode))
}

/// Ejecuta de forma asíncrona `friends`.
pub async fn execute_friends(
    conn: &ConnectionConfig,
    action: FriendsAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let client = DaemonHttpClient::new(&conn.base_url, conn.token.clone())?;
    match action {
        FriendsAction::List => {
            let res = client.call_rpc("friends.list", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        FriendsAction::Add { user_hash, name } => {
            let mut params = json!({ "userHash": user_hash });
            if let Some(n) = name {
                params["name"] = json!(n);
            }
            simple_rpc(&client, "friends.add", params, json_mode, "Amigo añadido").await?;
        }
        FriendsAction::Remove { id } => {
            simple_rpc(
                &client,
                "friends.remove",
                json!({ "id": id, "userHash": id }),
                json_mode,
                "Amigo eliminado",
            )
            .await?;
        }
        FriendsAction::Import { path } => {
            simple_rpc(
                &client,
                "friends.importEmfriendsMet",
                json!({ "path": path }),
                json_mode,
                "Archivo emfriends.met importado",
            )
            .await?;
        }
    }
    Ok(())
}
