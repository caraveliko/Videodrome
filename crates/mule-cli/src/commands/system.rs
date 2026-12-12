// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Subcomando `mule-cli system` (`sys`) para diagnóstico, logs, mantenimiento y control del demonio.

use crate::client::{run_async, ConnectionConfig, DaemonHttpClient};
use crate::output::{emit_result, format_bytes, simple_rpc};
use clap::Subcommand;
use serde_json::{json, Value};
use std::path::PathBuf;

/// Número de líneas de registro por defecto al consultar `system.logs`.
const DEFAULT_LOG_LIMIT: usize = 50;

/// Duración por defecto del impulso temporal de ancho de banda (en segundos).
const DEFAULT_BOOST_SECS: u64 = 300;

/// Intervalo de sondeo para `system logs --follow`.
const LOG_FOLLOW_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

/// Acciones disponibles bajo `mule-cli system`.
#[derive(Debug, Clone, Subcommand)]
pub enum SystemAction {
    /// Muestra el estado general del demonio, red, almacenamiento y descargas
    Status,
    /// Muestra las últimas entradas del registro del demonio
    Logs {
        /// Número máximo de líneas a mostrar
        #[arg(long, short = 'n', default_value_t = DEFAULT_LOG_LIMIT)]
        limit: usize,
        /// Nivel mínimo de registro (`error`, `warn`, `info`, `debug`, `trace`)
        #[arg(long)]
        level: Option<String>,
        /// Seguir el registro en tiempo real hasta pulsar Ctrl+C
        #[arg(long, short = 'f')]
        follow: bool,
    },
    /// Consulta el espacio en disco disponible
    DiskSpace,
    /// Muestra información del montaje NAS multimedia
    NasInfo,
    /// Ejecuta una autoverificación integral del demonio
    SelfCheck,
    /// Genera un paquete de diagnóstico del sistema
    DiagnosticBundle,
    /// Optimiza y compacta las bases de datos SQLite del demonio
    OptimizeDb,
    /// Limpia fuentes estancadas y vuelve a consultarlas
    FlushSources,
    /// Fuerza la reconexión P2P (servidores + Kad)
    ReconnectP2p,
    /// Activa un impulso temporal de ancho de banda
    BandwidthBoost {
        /// Duración en segundos
        #[arg(long, default_value_t = DEFAULT_BOOST_SECS)]
        seconds: u64,
    },
    /// Exporta una copia de seguridad de configuración a un archivo JSON local
    BackupExport {
        /// Ruta de destino del archivo JSON
        output: PathBuf,
    },
    /// Restaura la configuración desde un archivo JSON de respaldo
    BackupRestore {
        /// Ruta al archivo JSON de respaldo
        input: PathBuf,
    },
    /// Reinicia el demonio Videodrome
    Restart,
    /// Detiene ordenadamente el demonio Videodrome
    Stop,
}

/// Ejecuta de forma síncrona el subcomando `system`.
pub fn run_system(
    conn: &ConnectionConfig,
    action: SystemAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    run_async(execute_system(conn, action, json_mode))
}

/// Ejecuta de forma asíncrona la acción solicitada de `system`.
pub async fn execute_system(
    conn: &ConnectionConfig,
    action: SystemAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let client = DaemonHttpClient::new(&conn.base_url, conn.token.clone())?;

    match action {
        SystemAction::Status => {
            let res = client.call_rpc("system.status", json!({})).await?;
            emit_result(&res, json_mode, print_status)?;
        }
        SystemAction::Logs {
            limit,
            level,
            follow,
        } => {
            let mut params = json!({ "limit": limit });
            if let Some(lvl) = level {
                params["level"] = json!(lvl);
            }
            if !follow {
                let res = client.call_rpc("system.logs", params).await?;
                emit_result(&res, json_mode, print_logs)?;
            } else {
                let mut seen = std::collections::HashSet::<String>::new();
                loop {
                    let res = client.call_rpc("system.logs", params.clone()).await?;
                    if let Some(arr) = extract_log_entries(&res) {
                        for line in arr {
                            if seen.insert(line.clone()) {
                                println!("{line}");
                            }
                        }
                    }
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => break,
                        _ = tokio::time::sleep(LOG_FOLLOW_INTERVAL) => {}
                    }
                }
            }
        }
        SystemAction::DiskSpace => {
            let res = client.call_rpc("system.diskSpace", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        SystemAction::NasInfo => {
            let res = client.call_rpc("system.nasInfo", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        SystemAction::SelfCheck => {
            let res = client.call_rpc("system.selfCheck", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        SystemAction::DiagnosticBundle => {
            let res = client
                .call_rpc("system.diagnosticBundle", json!({}))
                .await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        SystemAction::OptimizeDb => {
            simple_rpc(
                &client,
                "system.optimizeDb",
                json!({}),
                json_mode,
                "Base de datos optimizada",
            )
            .await?;
        }
        SystemAction::FlushSources => {
            simple_rpc(
                &client,
                "system.flushSourcesAndReask",
                json!({}),
                json_mode,
                "Fuentes renovadas",
            )
            .await?;
        }
        SystemAction::ReconnectP2p => {
            simple_rpc(
                &client,
                "system.reconnectP2p",
                json!({}),
                json_mode,
                "Reconexión P2P iniciada",
            )
            .await?;
        }
        SystemAction::BandwidthBoost { seconds } => {
            simple_rpc(
                &client,
                "system.bandwidthBoost",
                json!({ "durationSeconds": seconds }),
                json_mode,
                "Impulso de ancho de banda activado",
            )
            .await?;
        }
        SystemAction::BackupExport { output } => {
            let res = client.call_rpc("settings.exportBackup", json!({})).await?;
            let content = serde_json::to_string_pretty(&res)?;
            std::fs::write(&output, content)?;
            if json_mode {
                println!("{}", json!({ "ok": true, "path": output }));
            } else {
                println!("Copia de seguridad exportada en {}", output.display());
            }
        }
        SystemAction::BackupRestore { input } => {
            let raw = std::fs::read_to_string(&input)?;
            let payload: Value = serde_json::from_str(&raw)?;
            simple_rpc(
                &client,
                "settings.restoreBackup",
                payload,
                json_mode,
                "Copia de seguridad restaurada",
            )
            .await?;
        }
        SystemAction::Restart => {
            simple_rpc(
                &client,
                "system.restartDaemon",
                json!({}),
                json_mode,
                "Reinicio del demonio solicitado",
            )
            .await?;
        }
        SystemAction::Stop => {
            simple_rpc(
                &client,
                "system.stop",
                json!({}),
                json_mode,
                "Apagado del demonio solicitado",
            )
            .await?;
        }
    }

    Ok(())
}

/// Muestra en consola el resumen de `system.status`.
fn print_status(v: &Value) {
    let ver = v.get("version").and_then(|x| x.as_str()).unwrap_or("—");
    let status = v.get("status").and_then(|x| x.as_str()).unwrap_or("—");
    let profile = v
        .get("networkProfile")
        .and_then(|x| x.as_str())
        .unwrap_or("—");
    let net_state = v
        .get("networkState")
        .and_then(|x| x.as_str())
        .unwrap_or("—");
    let dl_count = v
        .get("downloadsCount")
        .and_then(|x| x.as_u64())
        .unwrap_or(0);
    let log_level = v.get("logLevel").and_then(|x| x.as_str()).unwrap_or("—");

    println!("Videodrome v{ver} [{status}]");
    println!("  Red         : {profile} ({net_state})");
    println!("  Descargas   : {dl_count} activas/en cola");
    println!("  Nivel log   : {log_level}");

    if let Some(storage) = v.get("storage").and_then(|s| s.as_object()) {
        if let Some(inc) = storage.get("incoming") {
            let path = inc.get("path").and_then(|p| p.as_str()).unwrap_or("—");
            let free = inc
                .get("freeBytes")
                .and_then(|f| f.as_u64())
                .map(format_bytes)
                .unwrap_or_else(|| "—".to_string());
            println!("  Entrantes   : {path} (libre: {free})");
        }
    }
}

/// Extrae líneas de registro normalizadas para `print_logs` y `--follow`.
fn extract_log_entries(v: &Value) -> Option<Vec<String>> {
    let lines = v
        .get("lines")
        .and_then(|x| x.as_array())
        .or_else(|| v.get("logs").and_then(|x| x.as_array()))
        .or_else(|| v.as_array())?;
    Some(
        lines
            .iter()
            .map(|entry| {
                if let Some(s) = entry.as_str() {
                    s.to_string()
                } else {
                    let ts = entry
                        .get("timestamp")
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    let lvl = entry
                        .get("level")
                        .and_then(|x| x.as_str())
                        .unwrap_or("INFO");
                    let msg = entry.get("message").and_then(|x| x.as_str()).unwrap_or("");
                    format!("{ts} [{lvl}] {msg}")
                }
            })
            .collect(),
    )
}

/// Muestra las líneas de registro devueltas por `system.logs`.
fn print_logs(v: &Value) {
    let Some(lines) = extract_log_entries(v) else {
        println!("Sin entradas de registro.");
        return;
    };

    for line in lines {
        println!("{line}");
    }
}
