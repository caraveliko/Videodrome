// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Subcomando `mule-cli update` para consultar, comprobar, subir y revertir versiones vía HTTP/RPC.

use crate::client::{run_async, DaemonHttpClient};
pub use crate::client::{resolve_token, DEFAULT_DAEMON_URL};
use clap::Subcommand;
use mule_daemon::services::updater::{
    compute_sha256_hex, HEADER_UPDATE_AUTO_RESTART, HEADER_UPDATE_FILENAME, HEADER_UPDATE_SHA256,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Tiempo máximo de espera para la transferencia de subida de un binario compilado.
const HTTP_UPLOAD_TIMEOUT: Duration = Duration::from_secs(180);

/// Retraso inicial antes de consultar `/health` mientras el demonio inicia el apagado ordenado.
const HEALTH_INITIAL_DELAY: Duration = Duration::from_millis(1200);

/// Intervalo de sondeo entre intentos a `/health` tras reiniciar el demonio.
const HEALTH_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Número máximo de intentos al esperar que Videodrome vuelva a responder en `/health`.
const HEALTH_MAX_ATTEMPTS: usize = 30;

/// Ruta REST para subir una actualización binaria al demonio.
const UPLOAD_UPDATE_ROUTE: &str = "/api/system/upload-update";

/// Acciones disponibles bajo `mule-cli update`.
#[derive(Debug, Clone, Subcommand)]
pub enum UpdateAction {
    /// Muestra la versión instalada, plataforma, modo systemd y estado de actualización
    Status,
    /// Fuerza la consulta al canal oficial configurado
    Check,
    /// Sube e instala atómicamente un binario compilado local en el servidor
    Upload {
        /// Ruta al binario compilado (`mule-daemon`)
        file: PathBuf,
        /// No reiniciar automáticamente el demonio tras sustituir el ejecutable
        #[arg(long)]
        no_restart: bool,
        /// No esperar a que `/health` confirme el arranque tras reiniciar
        #[arg(long)]
        no_wait: bool,
    },
    /// Revierte al binario anterior conservado en `.old`
    Rollback {
        /// No reiniciar automáticamente tras restaurar la copia previa
        #[arg(long)]
        no_restart: bool,
        /// No esperar a que `/health` confirme el arranque tras reiniciar
        #[arg(long)]
        no_wait: bool,
    },
}

/// Ejecuta de forma síncrona el subcomando `update` levantando un runtime Tokio ligero.
pub fn run_update(
    base_url: &str,
    explicit_token: Option<&str>,
    data_dir: &Path,
    action: UpdateAction,
) -> Result<(), Box<dyn std::error::Error>> {
    run_async(execute_update(base_url, explicit_token, data_dir, action))
}

/// Ejecuta de forma asíncrona la acción solicitada de `mule-cli update` (reutilizable en pruebas).
pub async fn execute_update(
    base_url: &str,
    explicit_token: Option<&str>,
    data_dir: &Path,
    action: UpdateAction,
) -> Result<(), Box<dyn std::error::Error>> {
    let token = resolve_token(explicit_token, data_dir);
    let client = DaemonHttpClient::new(base_url, token)?;

    match action {
        UpdateAction::Status => {
            let res = client.call_rpc("system.getUpdateStatus", json!({})).await?;
            print_update_status(&res);
        }
        UpdateAction::Check => {
            let res = client
                .call_rpc("system.checkUpdate", json!({ "force": true }))
                .await?;
            print_update_status(&res);
        }
        UpdateAction::Upload {
            file,
            no_restart,
            no_wait,
        } => {
            let auto_restart = !no_restart;
            let resp = upload_local_binary(&client, &file, auto_restart).await?;
            let msg = resp
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("Actualización aplicada");
            let sha = resp.get("sha256").and_then(|v| v.as_str()).unwrap_or("—");
            println!("Actualización completada: {msg}");
            println!("  SHA-256 : {sha}");
            if auto_restart && !no_wait {
                wait_for_health(&client).await?;
            }
        }
        UpdateAction::Rollback {
            no_restart,
            no_wait,
        } => {
            let auto_restart = !no_restart;
            let resp = client
                .call_rpc(
                    "system.rollbackUpdate",
                    json!({ "autoRestart": auto_restart }),
                )
                .await?;
            let msg = resp
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("Reversión completada");
            println!("{msg}");
            if auto_restart && !no_wait {
                wait_for_health(&client).await?;
            }
        }
    }

    Ok(())
}

/// Sube un binario local compilado mediante `POST /api/system/upload-update`.
async fn upload_local_binary(
    client: &DaemonHttpClient,
    file_path: &Path,
    auto_restart: bool,
) -> Result<Value, Box<dyn std::error::Error>> {
    let bytes = std::fs::read(file_path)?;
    let sha256 = compute_sha256_hex(&bytes);
    let filename = file_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("mule-daemon");
    let restart_flag = if auto_restart { "true" } else { "false" };

    let headers = [
        (HEADER_UPDATE_SHA256, sha256.as_str()),
        (HEADER_UPDATE_FILENAME, filename),
        (HEADER_UPDATE_AUTO_RESTART, restart_flag),
    ];

    let (status, text) = client
        .post_binary(UPLOAD_UPDATE_ROUTE, &headers, bytes, HTTP_UPLOAD_TIMEOUT)
        .await?;

    let parsed: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "error": text }));
    if !status.is_success() || parsed.get("ok") != Some(&Value::Bool(true)) {
        let err_msg = parsed
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("Fallo al subir actualización");
        return Err(format!("HTTP {status}: {err_msg}").into());
    }

    Ok(parsed)
}

/// Sondea `GET /health` hasta confirmar que Videodrome vuelve a estar en línea tras el reinicio.
async fn wait_for_health(client: &DaemonHttpClient) -> Result<(), Box<dyn std::error::Error>> {
    println!("Esperando reinicio de Videodrome...");
    tokio::time::sleep(HEALTH_INITIAL_DELAY).await;

    for _ in 0..HEALTH_MAX_ATTEMPTS {
        if let Ok(val) = client.health().await {
            let ver = val
                .get("daemonVersion")
                .and_then(|v| v.as_str())
                .unwrap_or("desconocida");
            println!("Videodrome en línea de nuevo (v{ver}).");
            return Ok(());
        }
        tokio::time::sleep(HEALTH_POLL_INTERVAL).await;
    }

    Err(format!(
        "Tiempo de espera agotado ({HEALTH_MAX_ATTEMPTS}s) esperando a {}/health",
        client.base_url()
    )
    .into())
}

/// Imprime en consola de forma legible el estado de actualización y entorno del servidor.
fn print_update_status(val: &Value) {
    let status = val
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("desconocido");
    println!("Estado de actualización : {status}");

    if let Some(ver) = val.get("version").and_then(|v| v.as_str()) {
        println!("Versión candidata       : v{ver}");
    }
    if let Some(msg) = val.get("message").and_then(|v| v.as_str()) {
        println!("Detalle                 : {msg}");
    }

    if let Some(env) = val.get("environment").and_then(|v| v.as_object()) {
        let cur = env
            .get("currentVersion")
            .and_then(|v| v.as_str())
            .unwrap_or("—");
        let triple = env
            .get("platformTriple")
            .and_then(|v| v.as_str())
            .unwrap_or("—");
        let systemd = env
            .get("managedBySystemd")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let writable = env
            .get("canSelfUpdate")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let backup = env
            .get("hasRollbackBackup")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        println!("Versión instalada       : v{cur}");
        println!("Plataforma del servidor : {triple}");
        println!(
            "Supervisión systemd     : {}",
            if systemd {
                "sí"
            } else {
                "no (proceso independiente)"
            }
        );
        println!(
            "Directorio escribible   : {}",
            if writable { "sí" } else { "no (solo lectura)" }
        );
        println!(
            "Respaldo rollback (.old): {}",
            if backup { "disponible" } else { "no" }
        );
    }
}
