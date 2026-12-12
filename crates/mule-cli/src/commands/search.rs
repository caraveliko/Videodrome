// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Subcomando `mule-cli search` para buscar archivos en Kad DHT y servidores eD2K en vivo.

use crate::client::{run_async, ConnectionConfig, DaemonHttpClient, DaemonWsClient};
use crate::output::{emit_result, format_bytes, truncate};
use clap::Args;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::time::Duration;

/// Tiempo de espera por defecto para recopilar resultados de búsqueda en servidor.
const DEFAULT_WAIT_SECONDS: u64 = 5;

/// Factor de conversión de MiB a bytes para los filtros de tamaño.
const MIB_BYTES: u64 = 1024 * 1024;

/// Ancho máximo del nombre de archivo en la tabla de resultados.
const RESULT_NAME_MAX_CHARS: usize = 46;

/// Opciones de búsqueda P2P en consola.
#[derive(Debug, Clone, Args)]
pub struct SearchArgs {
    /// Término de búsqueda
    pub query: String,

    /// Red de búsqueda (`kad`, `server` o `both`)
    #[arg(long, short, default_value = "both")]
    pub network: String,

    /// Tamaño mínimo en MiB
    #[arg(long)]
    pub min_size_mb: Option<u64>,

    /// Tamaño máximo en MiB
    #[arg(long)]
    pub max_size_mb: Option<u64>,

    /// Filtrar por extensión sin punto (ej. `mkv`, `mp4`)
    #[arg(long, short = 'e')]
    pub ext: Option<String>,

    /// Segundos de espera recopilando resultados del servidor vía WebSocket
    #[arg(long, short = 'w', default_value_t = DEFAULT_WAIT_SECONDS)]
    pub wait: u64,

    /// Añadir automáticamente el resultado número N (índice base 1) a la cola de descargas
    #[arg(long)]
    pub grab: Option<usize>,
}

/// Ejecuta de forma síncrona la búsqueda P2P.
pub fn run_search(
    conn: &ConnectionConfig,
    args: SearchArgs,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    run_async(execute_search(conn, args, json_mode))
}

/// Ejecuta la búsqueda en Kad y/o servidores recopilando resultados en vivo por WebSocket.
pub async fn execute_search(
    conn: &ConnectionConfig,
    args: SearchArgs,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let net = args.network.to_lowercase();
    let search_kad = matches!(net.as_str(), "kad" | "both" | "all");
    let search_server = matches!(net.as_str(), "server" | "both" | "all");
    if !search_kad && !search_server {
        return Err(format!(
            "Red de búsqueda no válida: «{}» (usa kad, server o both)",
            args.network
        )
        .into());
    }

    let min_bytes = args.min_size_mb.map(|m| m * MIB_BYTES);
    let max_bytes = args.max_size_mb.map(|m| m * MIB_BYTES);

    let mut ws = DaemonWsClient::connect(&conn.base_url, conn.token.as_deref()).await?;
    let mut results: Vec<Value> = Vec::new();
    let mut seen_hashes: HashSet<String> = HashSet::new();

    if search_kad {
        let mut params = json!({ "term": args.query });
        if let Some(min) = min_bytes {
            params["minSize"] = json!(min);
        }
        if let Some(max) = max_bytes {
            params["maxSize"] = json!(max);
        }
        if let Ok(kad_res) = ws.call_rpc("kad.searchKeywords", params).await {
            if let Some(arr) = kad_res.get("results").and_then(|v| v.as_array()) {
                for item in arr {
                    collect_result(
                        item,
                        "kad",
                        args.ext.as_deref(),
                        &mut seen_hashes,
                        &mut results,
                    );
                }
            }
        }
    }

    if search_server {
        let _ = ws.subscribe_events(&["search"]).await;
        let mut params = json!({ "term": args.query });
        if let Some(min) = min_bytes {
            params["minSize"] = json!(min);
        }
        if let Some(max) = max_bytes {
            params["maxSize"] = json!(max);
        }
        if let Some(ext) = &args.ext {
            params["extension"] = json!(ext.trim_start_matches('.'));
        }
        let _ = ws.call_rpc("servers.search", params).await;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(args.wait);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, ws.next_event()).await {
                Ok(Ok(Some(evt))) => {
                    if let Some(items) = evt
                        .get("params")
                        .and_then(|p| p.get("results"))
                        .and_then(|r| r.as_array())
                    {
                        for item in items {
                            collect_result(
                                item,
                                "server",
                                args.ext.as_deref(),
                                &mut seen_hashes,
                                &mut results,
                            );
                        }
                    }
                }
                _ => break,
            }
        }
    }

    let payload = json!({ "query": args.query, "count": results.len(), "results": results });
    emit_result(&payload, json_mode, print_search_results)?;

    if let Some(idx) = args.grab {
        let pos = idx
            .checked_sub(1)
            .ok_or("El índice `--grab` debe ser mayor o igual a 1")?;
        let chosen = results
            .get(pos)
            .ok_or_else(|| format!("No existe el resultado #{idx}"))?;
        let link = chosen
            .get("ed2kLink")
            .and_then(|v| v.as_str())
            .ok_or("El resultado seleccionado no contiene enlace ed2k://")?;
        let http = DaemonHttpClient::new(&conn.base_url, conn.token.clone())?;
        let added = http
            .call_rpc("downloads.addEd2kLink", json!({ "link": link }))
            .await?;
        if !json_mode {
            let id = added.get("id").and_then(|v| v.as_str()).unwrap_or("—");
            println!("Resultado #{idx} añadido a descargas [{id}].");
        }
    }

    Ok(())
}

/// Normaliza y deduplica un resultado de búsqueda añadiendo el enlace `ed2k://` sintetizado.
fn collect_result(
    item: &Value,
    network: &str,
    ext_filter: Option<&str>,
    seen: &mut HashSet<String>,
    out: &mut Vec<Value>,
) {
    let name = item.get("fileName").and_then(|v| v.as_str());
    let size = item.get("fileSize").and_then(|v| v.as_u64());
    let hash = item.get("fileHash").and_then(|v| v.as_str());

    let (Some(name), Some(size), Some(hash)) = (name, size, hash) else {
        return;
    };

    if let Some(ext) = ext_filter {
        let suffix = format!(".{}", ext.trim_start_matches('.').to_lowercase());
        if !name.to_lowercase().ends_with(&suffix) {
            return;
        }
    }

    if !seen.insert(hash.to_lowercase()) {
        return;
    }

    let mut obj = item.clone();
    obj["network"] = json!(network);
    obj["ed2kLink"] = json!(format!("ed2k://|file|{name}|{size}|{hash}|/"));
    out.push(obj);
}

/// Imprime la tabla de resultados de búsqueda numerados para `--grab`.
fn print_search_results(v: &Value) {
    let Some(arr) = v.get("results").and_then(|x| x.as_array()) else {
        println!("Sin resultados.");
        return;
    };

    if arr.is_empty() {
        println!("No se encontraron resultados.");
        return;
    }

    println!(
        "{:>3}  {:<46}  {:>10}  {:>7}  RED",
        "#", "ARCHIVO", "TAMAÑO", "FUENTES"
    );
    for (idx, item) in arr.iter().enumerate() {
        let name = item.get("fileName").and_then(|x| x.as_str()).unwrap_or("—");
        let size = item.get("fileSize").and_then(|x| x.as_u64()).unwrap_or(0);
        let sources = item
            .get("sources")
            .or_else(|| item.get("availability"))
            .and_then(|x| x.as_u64())
            .unwrap_or(0);
        let net = item.get("network").and_then(|x| x.as_str()).unwrap_or("—");
        println!(
            "{:>3}  {:<46}  {:>10}  {:>7}  {}",
            idx + 1,
            truncate(name, RESULT_NAME_MAX_CHARS),
            format_bytes(size),
            sources,
            net
        );
    }
}
