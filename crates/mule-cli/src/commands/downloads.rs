// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Subcomando `mule-cli downloads` (`dl`) para gestionar descargas eD2K y BitTorrent.

use crate::client::{run_async, ConnectionConfig, DaemonHttpClient};
use crate::output::{
    emit_result, format_bytes, format_eta, format_speed, progress_bar, resolve_download_id,
    simple_rpc, truncate,
};
use clap::Subcommand;
use serde_json::{json, Value};

/// Ancho en caracteres de la barra de progreso Unicode en `downloads list`.
const PROGRESS_BAR_WIDTH: usize = 12;

/// Ancho máximo del nombre de archivo mostrado en la tabla de descargas.
const FILENAME_MAX_CHARS: usize = 36;

/// Longitud abreviada del identificador mostrado en listados tabulares.
const SHORT_ID_LEN: usize = 8;

/// Intervalo de refresco para `downloads list --watch`.
const DOWNLOADS_WATCH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

/// Acciones disponibles bajo `mule-cli downloads`.
#[derive(Debug, Clone, Subcommand)]
pub enum DownloadsAction {
    /// Lista todas las descargas con barra de progreso, velocidad y fuentes
    List {
        /// Refresca la tabla en vivo cada segundo hasta pulsar Ctrl+C
        #[arg(long, short = 'w')]
        watch: bool,
    },
    /// Muestra el detalle completo de una descarga (acepta prefijo único de ID)
    Get {
        /// ID o prefijo único de la descarga
        id: String,
    },
    /// Añade un enlace `ed2k://` o `magnet:` a la cola de descargas
    Add {
        /// Enlace `ed2k://` o `magnet:`
        link: String,
        /// Directorio de destino personalizado
        #[arg(long)]
        dest: Option<String>,
        /// Identificador de categoría
        #[arg(long)]
        category: Option<String>,
    },
    /// Pausa una descarga
    Pause {
        /// ID o prefijo único de la descarga
        id: String,
    },
    /// Reanuda una descarga pausada
    Resume {
        /// ID o prefijo único de la descarga
        id: String,
    },
    /// Elimina una descarga de la cola
    Remove {
        /// ID o prefijo único de la descarga
        id: String,
        /// Borrar también los archivos en disco
        #[arg(long)]
        delete_files: bool,
    },
    /// Renombra una descarga
    Rename {
        /// ID o prefijo único de la descarga
        id: String,
        /// Nuevo nombre de archivo
        new_name: String,
    },
    /// Cambia el directorio de destino de una descarga
    SetDest {
        /// ID o prefijo único de la descarga
        id: String,
        /// Nueva ruta de destino
        target_dir: String,
    },
    /// Ajusta la prioridad (`low`, `normal`, `high`, `auto`)
    SetPriority {
        /// ID o prefijo único de la descarga
        id: String,
        /// Prioridad deseada
        priority: String,
    },
    /// Configura el máximo de fuentes simultáneas de una descarga
    SetMaxSources {
        /// ID o prefijo único de la descarga
        id: String,
        /// Límite de fuentes
        max_sources: u32,
    },
    /// Asigna una categoría a una descarga
    SetCategory {
        /// ID o prefijo único de la descarga
        id: String,
        /// Identificador de categoría (vacío para quitar)
        category_id: Option<String>,
    },
    /// Reintenta la conexión con las fuentes de la descarga
    Retry {
        /// ID o prefijo único de la descarga
        id: String,
    },
    /// Vuelve a solicitar fuentes al servidor y Kad
    Reask {
        /// ID o prefijo único de la descarga
        id: String,
    },
    /// Lista las fuentes conocidas de una descarga
    Sources {
        /// ID o prefijo único de la descarga
        id: String,
    },
    /// Busca alternativas híbridas eD2K/Torrent para una descarga
    Hybrid {
        /// ID o prefijo único de la descarga
        id: String,
    },
    /// Promueve un torrent a descarga híbrida eD2K
    Promote {
        /// InfoHash del torrent
        info_hash: String,
        /// Enlace eD2K equivalente
        ed2k_link: String,
        /// Mantener el torrent original en lugar de eliminarlo
        #[arg(long)]
        keep_torrent: bool,
    },
}

/// Ejecuta de forma síncrona el subcomando `downloads`.
pub fn run_downloads(
    conn: &ConnectionConfig,
    action: DownloadsAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    run_async(execute_downloads(conn, action, json_mode))
}

/// Ejecuta de forma asíncrona la acción solicitada de `downloads`.
pub async fn execute_downloads(
    conn: &ConnectionConfig,
    action: DownloadsAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let client = DaemonHttpClient::new(&conn.base_url, conn.token.clone())?;

    match action {
        DownloadsAction::List { watch } => {
            if !watch {
                let res = client.call_rpc("downloads.list", json!({})).await?;
                emit_result(&res, json_mode, print_downloads_table)?;
            } else {
                loop {
                    let res = client.call_rpc("downloads.list", json!({})).await?;
                    if !json_mode {
                        print!("\x1B[2J\x1B[1;1H");
                    }
                    emit_result(&res, json_mode, print_downloads_table)?;
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => break,
                        _ = tokio::time::sleep(DOWNLOADS_WATCH_INTERVAL) => {}
                    }
                }
            }
        }
        DownloadsAction::Get { id } => {
            let resolved = resolve_download_id(&client, &id).await?;
            let res = client
                .call_rpc("downloads.get", json!({ "id": resolved }))
                .await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        DownloadsAction::Add {
            link,
            dest,
            category,
        } => {
            let mut params = json!({ "link": link });
            if let Some(d) = dest {
                params["targetDirectory"] = json!(d);
            }
            if let Some(c) = category {
                params["categoryId"] = json!(c);
            }
            let res = client.call_rpc("downloads.addEd2kLink", params).await?;
            emit_result(&res, json_mode, |v| {
                let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("—");
                let name = v
                    .get("fileName")
                    .or_else(|| v.get("name"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("descarga");
                println!("Descarga añadida [{id}]: {name}");
            })?;
        }
        DownloadsAction::Pause { id } => {
            let resolved = resolve_download_id(&client, &id).await?;
            simple_rpc(
                &client,
                "downloads.pause",
                json!({ "id": resolved }),
                json_mode,
                "Descarga pausada",
            )
            .await?;
        }
        DownloadsAction::Resume { id } => {
            let resolved = resolve_download_id(&client, &id).await?;
            simple_rpc(
                &client,
                "downloads.resume",
                json!({ "id": resolved }),
                json_mode,
                "Descarga reanudada",
            )
            .await?;
        }
        DownloadsAction::Remove { id, delete_files } => {
            let resolved = resolve_download_id(&client, &id).await?;
            simple_rpc(
                &client,
                "downloads.remove",
                json!({ "id": resolved, "deleteFiles": delete_files }),
                json_mode,
                "Descarga eliminada",
            )
            .await?;
        }
        DownloadsAction::Rename { id, new_name } => {
            let resolved = resolve_download_id(&client, &id).await?;
            simple_rpc(
                &client,
                "downloads.rename",
                json!({ "id": resolved, "newName": new_name }),
                json_mode,
                "Descarga renombrada",
            )
            .await?;
        }
        DownloadsAction::SetDest { id, target_dir } => {
            let resolved = resolve_download_id(&client, &id).await?;
            simple_rpc(
                &client,
                "downloads.setDestination",
                json!({ "id": resolved, "targetDirectory": target_dir }),
                json_mode,
                "Destino actualizado",
            )
            .await?;
        }
        DownloadsAction::SetPriority { id, priority } => {
            let resolved = resolve_download_id(&client, &id).await?;
            simple_rpc(
                &client,
                "downloads.setPriority",
                json!({ "id": resolved, "priority": priority }),
                json_mode,
                "Prioridad actualizada",
            )
            .await?;
        }
        DownloadsAction::SetMaxSources { id, max_sources } => {
            let resolved = resolve_download_id(&client, &id).await?;
            simple_rpc(
                &client,
                "downloads.setMaxSources",
                json!({ "id": resolved, "maxSources": max_sources }),
                json_mode,
                "Límite de fuentes actualizado",
            )
            .await?;
        }
        DownloadsAction::SetCategory { id, category_id } => {
            let resolved = resolve_download_id(&client, &id).await?;
            simple_rpc(
                &client,
                "downloads.setCategory",
                json!({ "id": resolved, "categoryId": category_id }),
                json_mode,
                "Categoría actualizada",
            )
            .await?;
        }
        DownloadsAction::Retry { id } => {
            let resolved = resolve_download_id(&client, &id).await?;
            simple_rpc(
                &client,
                "downloads.retry",
                json!({ "id": resolved }),
                json_mode,
                "Reintento de conexión lanzado",
            )
            .await?;
        }
        DownloadsAction::Reask { id } => {
            let resolved = resolve_download_id(&client, &id).await?;
            simple_rpc(
                &client,
                "downloads.reaskSources",
                json!({ "id": resolved }),
                json_mode,
                "Consulta de fuentes enviada",
            )
            .await?;
        }
        DownloadsAction::Sources { id } => {
            let resolved = resolve_download_id(&client, &id).await?;
            let res = client
                .call_rpc("sources.list", json!({ "id": resolved }))
                .await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        DownloadsAction::Hybrid { id } => {
            let resolved = resolve_download_id(&client, &id).await?;
            let res = client
                .call_rpc("downloads.hybridAlternatives", json!({ "id": resolved }))
                .await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        DownloadsAction::Promote {
            info_hash,
            ed2k_link,
            keep_torrent,
        } => {
            simple_rpc(
                &client,
                "downloads.promoteHybrid",
                json!({
                    "infoHash": info_hash,
                    "ed2kLink": ed2k_link,
                    "removeTorrent": !keep_torrent,
                }),
                json_mode,
                "Descarga promovida a híbrida",
            )
            .await?;
        }
    }

    Ok(())
}

/// Imprime la tabla de descargas con barra de progreso Unicode, tamaño, velocidad y ETA.
fn print_downloads_table(v: &Value) {
    let items = v
        .get("downloads")
        .and_then(|x| x.as_array())
        .or_else(|| v.as_array());

    let Some(arr) = items else {
        println!("No hay descargas.");
        return;
    };

    if arr.is_empty() {
        println!("No hay descargas activas ni en cola.");
        return;
    }

    println!(
        "{:<8}  {:<36}  {:<12}  {:>6}  {:>10}  {:>10}  {:>6}  ESTADO",
        "ID", "ARCHIVO", "PROGRESO", "%", "TAMAÑO", "VELOCIDAD", "ETA"
    );

    for d in arr {
        let id = d.get("id").and_then(|x| x.as_str()).unwrap_or("—");
        let short_id = truncate(id, SHORT_ID_LEN);
        let name = d
            .get("fileName")
            .or_else(|| d.get("name"))
            .and_then(|x| x.as_str())
            .unwrap_or("—");
        let total = d.get("totalBytes").and_then(|x| x.as_u64()).unwrap_or(0);
        let done = d
            .get("downloadedBytes")
            .or_else(|| d.get("completedBytes"))
            .and_then(|x| x.as_u64())
            .unwrap_or(0);
        let pct = d
            .get("progressPercent")
            .and_then(|x| x.as_f64())
            .unwrap_or_else(|| {
                if total > 0 {
                    (done as f64 / total as f64) * 100.0
                } else {
                    0.0
                }
            });
        let speed = d
            .get("downloadSpeedBytesPerSec")
            .or_else(|| d.get("speedBytesPerSec"))
            .and_then(|x| x.as_u64())
            .unwrap_or(0);
        let eta = d.get("etaSeconds").and_then(|x| x.as_u64());
        let state = d
            .get("state")
            .or_else(|| d.get("status"))
            .and_then(|x| x.as_str())
            .unwrap_or("—");

        let bar = progress_bar(pct, PROGRESS_BAR_WIDTH);
        println!(
            "{:<8}  {:<36}  {}  {:>5.1}%  {:>10}  {:>10}  {:>6}  {}",
            short_id,
            truncate(name, FILENAME_MAX_CHARS),
            bar,
            pct,
            format_bytes(total),
            format_speed(speed),
            format_eta(eta),
            state
        );
    }
}
