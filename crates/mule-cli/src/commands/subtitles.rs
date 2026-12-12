// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Subcomandos `mule-cli subtitles` (`sub`), `indexer` (`idx`) y `play` para Servarr y streaming.

use crate::client::{run_async, ConnectionConfig, DaemonHttpClient};
use crate::output::{emit_result, simple_rpc};
use clap::Subcommand;
use serde_json::json;
use std::process::Command;

/// Idioma ISO 639-2 por defecto para búsqueda de subtítulos en OpenSubtitles.
const DEFAULT_SUBTITLE_LANG: &str = "spa";

/// Acciones disponibles bajo `mule-cli subtitles`.
#[derive(Debug, Clone, Subcommand)]
pub enum SubtitlesAction {
    /// Busca subtítulos para un elemento de la biblioteca o archivo
    Search {
        /// Identificador del elemento multimedia
        media_id: String,
        /// Código de idioma (`spa`, `eng`, etc.)
        #[arg(long, default_value = DEFAULT_SUBTITLE_LANG)]
        lang: String,
        /// Temporada (para series)
        #[arg(long)]
        season: Option<u32>,
        /// Episodio (para series)
        #[arg(long)]
        episode: Option<u32>,
    },
    /// Descarga automáticamente el mejor subtítulo para un elemento
    AutoFetch {
        /// Identificador del elemento multimedia
        media_id: String,
        /// Código de idioma (`es`, `en`, etc.)
        #[arg(long, default_value = "es")]
        lang: String,
    },
    /// Comprueba qué elementos de la biblioteca carecen de subtítulos
    Check,
    /// Sincroniza subtítulos contra las pistas de audio locales
    Sync {
        /// Identificador del elemento multimedia
        media_id: String,
    },
    /// Marca el subtítulo actual en lista negra y reintenta otro candidato
    BlacklistRetry {
        /// Identificador del elemento multimedia
        media_id: String,
    },
}

/// Acciones disponibles bajo `mule-cli indexer`.
#[derive(Debug, Clone, Subcommand)]
pub enum IndexerAction {
    /// Lista los indexadores Torznab configurados
    List,
    /// Añade un indexador Torznab (Prowlarr/Jackett)
    Add {
        /// Nombre descriptivo
        name: String,
        /// URL base del endpoint Torznab
        base_url: String,
        /// Clave API opcional
        #[arg(long, default_value = "")]
        api_key: String,
    },
    /// Elimina un indexador por su identificador
    Delete {
        /// Identificador del indexador
        id: String,
    },
}

/// Ejecuta de forma síncrona `subtitles`.
pub fn run_subtitles(
    conn: &ConnectionConfig,
    action: SubtitlesAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    run_async(execute_subtitles(conn, action, json_mode))
}

/// Ejecuta de forma asíncrona `subtitles`.
async fn execute_subtitles(
    conn: &ConnectionConfig,
    action: SubtitlesAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let client = DaemonHttpClient::new(&conn.base_url, conn.token.clone())?;
    match action {
        SubtitlesAction::Search {
            media_id,
            lang,
            season,
            episode,
        } => {
            let mut params = json!({ "mediaId": media_id, "lang": lang });
            if let Some(s) = season {
                params["season"] = json!(s);
            }
            if let Some(e) = episode {
                params["episode"] = json!(e);
            }
            let res = client.call_rpc("subtitles.search", params).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        SubtitlesAction::AutoFetch { media_id, lang } => {
            simple_rpc(
                &client,
                "subtitles.autoFetch",
                json!({ "mediaId": media_id, "lang": lang }),
                json_mode,
                "Descarga automática de subtítulos completada",
            )
            .await?;
        }
        SubtitlesAction::Check => {
            let res = client.call_rpc("subtitles.check", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        SubtitlesAction::Sync { media_id } => {
            simple_rpc(
                &client,
                "subtitles.sync",
                json!({ "mediaId": media_id }),
                json_mode,
                "Subtítulos sincronizados",
            )
            .await?;
        }
        SubtitlesAction::BlacklistRetry { media_id } => {
            simple_rpc(
                &client,
                "subtitles.blacklistAndRetry",
                json!({ "mediaId": media_id }),
                json_mode,
                "Subtítulo descartado y reintento lanzado",
            )
            .await?;
        }
    }
    Ok(())
}

/// Ejecuta de forma síncrona `indexer`.
pub fn run_indexer(
    conn: &ConnectionConfig,
    action: IndexerAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    run_async(execute_indexer(conn, action, json_mode))
}

/// Ejecuta de forma asíncrona `indexer`.
async fn execute_indexer(
    conn: &ConnectionConfig,
    action: IndexerAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let client = DaemonHttpClient::new(&conn.base_url, conn.token.clone())?;
    match action {
        IndexerAction::List => {
            let res = client.call_rpc("indexer.list", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        IndexerAction::Add {
            name,
            base_url,
            api_key,
        } => {
            let res = client
                .call_rpc(
                    "indexer.add",
                    json!({ "name": name, "baseUrl": base_url, "apiKey": api_key, "enabled": true }),
                )
                .await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        IndexerAction::Delete { id } => {
            simple_rpc(
                &client,
                "indexer.delete",
                json!({ "id": id }),
                json_mode,
                "Indexador eliminado",
            )
            .await?;
        }
    }
    Ok(())
}

/// Imprime la URL de reproducción de `/api/media/stream/{source}/{id}` o lanza un reproductor externo.
pub fn run_play(
    conn: &ConnectionConfig,
    source: &str,
    id: &str,
    player: Option<&str>,
    url_only: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let stream_url = match conn.token.as_deref().filter(|t| !t.is_empty()) {
        Some(tok) => format!(
            "{}/api/media/stream/{source}/{id}?token={tok}",
            conn.base_url
        ),
        None => format!("{}/api/media/stream/{source}/{id}", conn.base_url),
    };

    if url_only {
        println!("{stream_url}");
        return Ok(());
    }

    let chosen = player.unwrap_or("mpv");
    let status = Command::new(chosen).arg(&stream_url).status();
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("El reproductor «{chosen}» salió con código {s}").into()),
        Err(e) => Err(format!(
            "No se pudo iniciar «{chosen}» ({e}). Usa `--url-only` para obtener la URL:\n{stream_url}"
        )
        .into()),
    }
}
