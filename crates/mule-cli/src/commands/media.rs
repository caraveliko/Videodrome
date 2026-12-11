// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Subcomando `mule-cli media` para gestionar el catálogo multimedia (Radarr/Sonarr nativo).

use crate::client::{run_async, ConnectionConfig, DaemonHttpClient};
use crate::output::{emit_result, simple_rpc, truncate};
use clap::Subcommand;
use serde_json::{json, Value};

/// Ancho máximo del título en la tabla de biblioteca multimedia.
const MEDIA_TITLE_MAX_CHARS: usize = 38;

/// Ancho máximo del título de lanzamiento Torznab.
const RELEASE_TITLE_MAX_CHARS: usize = 52;

/// Acciones disponibles bajo `mule-cli media`.
#[derive(Debug, Clone, Subcommand)]
pub enum MediaAction {
    /// Lista la biblioteca multimedia (películas y/o series)
    List {
        /// Filtrar por tipo (`movie` o `series`)
        #[arg(long, short = 't')]
        media_type: Option<String>,
    },
    /// Muestra el detalle completo de un elemento de la biblioteca
    Get {
        /// Identificador del elemento multimedia
        id: String,
    },
    /// Busca títulos en metadatos externos (TMDB/TVDB)
    Search {
        /// Consulta de búsqueda
        query: String,
        /// Tipo (`movie` o `series`)
        #[arg(long, short = 't', default_value = "movie")]
        media_type: String,
    },
    /// Añade una película o serie a la biblioteca
    Add {
        /// Título de la obra
        title: String,
        /// Tipo (`movie` o `series`)
        #[arg(long, short = 't', default_value = "movie")]
        media_type: String,
        /// Año de estreno
        #[arg(long)]
        year: Option<u32>,
        /// Identificador TMDB
        #[arg(long)]
        tmdb_id: Option<u64>,
        /// Identificador TVDB
        #[arg(long)]
        tvdb_id: Option<u64>,
        /// Identificador IMDb
        #[arg(long)]
        imdb_id: Option<String>,
        /// No monitorizar automáticamente
        #[arg(long)]
        unmonitored: bool,
    },
    /// Elimina un elemento de la biblioteca
    Delete {
        /// Identificador del elemento
        id: String,
        /// Borrar también archivos en disco
        #[arg(long)]
        delete_files: bool,
    },
    /// Muestra estadísticas de la biblioteca multimedia
    Stats,
    /// Muestra el calendario de próximos estrenos/episodios
    Calendar,
    /// Busca lanzamientos disponibles en indexadores Torznab para un elemento
    SearchReleases {
        /// Identificador del elemento
        media_id: String,
        /// Identificador de episodio (para series)
        #[arg(long)]
        episode_id: Option<String>,
        /// Filtrar estrictamente por castellano
        #[arg(long)]
        strict_castilian: bool,
    },
    /// Lanza la búsqueda y descarga automática (`autoGrab`) de un elemento
    AutoGrab {
        /// Identificador del elemento
        media_id: String,
        /// Identificador de episodio opcional
        #[arg(long)]
        episode_id: Option<String>,
        /// Número de temporada opcional
        #[arg(long)]
        season: Option<u32>,
    },
    /// Escanea el disco en busca de archivos multimedia existentes
    ScanDisk,
    /// Organiza y enlaza en duro los archivos completados para Plex/Jellyfin
    Organize,
    /// Limpia entradas huérfanas o archivos temporales de medios
    Clean,
    /// Refresca metadatos de toda la biblioteca
    Refresh,
    /// Cambia la monitorización de una temporada de serie
    SeasonMonitor {
        /// Identificador de la serie
        media_id: String,
        /// Número de temporada
        season: u32,
        /// `true` para monitorizar, `false` para desactivar
        monitored: bool,
    },
    /// Reemplaza un lanzamiento en idioma incorrecto
    ReplaceWrongLang {
        /// Identificador del elemento
        media_id: String,
    },
}

/// Ejecuta de forma síncrona el subcomando `media`.
pub fn run_media(
    conn: &ConnectionConfig,
    action: MediaAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    run_async(execute_media(conn, action, json_mode))
}

/// Ejecuta de forma asíncrona la acción solicitada de `media`.
pub async fn execute_media(
    conn: &ConnectionConfig,
    action: MediaAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let client = DaemonHttpClient::new(&conn.base_url, conn.token.clone())?;

    match action {
        MediaAction::List { media_type } => {
            let mut params = json!({});
            if let Some(t) = media_type {
                params["type"] = json!(t);
            }
            let res = client.call_rpc("media.list", params).await?;
            emit_result(&res, json_mode, print_media_table)?;
        }
        MediaAction::Get { id } => {
            let res = client.call_rpc("media.get", json!({ "id": id })).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        MediaAction::Search { query, media_type } => {
            let res = client
                .call_rpc("media.search", json!({ "query": query, "type": media_type }))
                .await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        MediaAction::Add {
            title,
            media_type,
            year,
            tmdb_id,
            tvdb_id,
            imdb_id,
            unmonitored,
        } => {
            let mut params = json!({
                "title": title,
                "mediaType": media_type,
                "monitored": !unmonitored,
            });
            if let Some(y) = year {
                params["year"] = json!(y);
            }
            if let Some(id) = tmdb_id {
                params["tmdbId"] = json!(id);
            }
            if let Some(id) = tvdb_id {
                params["tvdbId"] = json!(id);
            }
            if let Some(id) = imdb_id {
                params["imdbId"] = json!(id);
            }
            let res = client.call_rpc("media.add", params).await?;
            emit_result(&res, json_mode, |v| {
                let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("—");
                println!("Elemento añadido a la biblioteca [{id}].");
            })?;
        }
        MediaAction::Delete { id, delete_files } => {
            simple_rpc(
                &client,
                "media.delete",
                json!({ "id": id, "deleteFiles": delete_files }),
                json_mode,
                "Elemento eliminado de la biblioteca",
            )
            .await?;
        }
        MediaAction::Stats => {
            let res = client.call_rpc("media.stats", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        MediaAction::Calendar => {
            let res = client.call_rpc("media.calendar", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        MediaAction::SearchReleases {
            media_id,
            episode_id,
            strict_castilian,
        } => {
            let mut params = json!({
                "mediaId": media_id,
                "strictCastilian": strict_castilian,
            });
            if let Some(ep) = episode_id {
                params["episodeId"] = json!(ep);
            }
            let res = client.call_rpc("media.searchReleases", params).await?;
            emit_result(&res, json_mode, print_releases_table)?;
        }
        MediaAction::AutoGrab {
            media_id,
            episode_id,
            season,
        } => {
            let mut params = json!({ "mediaId": media_id });
            if let Some(ep) = episode_id {
                params["episodeId"] = json!(ep);
            }
            if let Some(s) = season {
                params["seasonNumber"] = json!(s);
            }
            let res = client.call_rpc("media.autoGrab", params).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        MediaAction::ScanDisk => {
            simple_rpc(
                &client,
                "media.scanDisk",
                json!({}),
                json_mode,
                "Escaneo de disco completado",
            )
            .await?;
        }
        MediaAction::Organize => {
            simple_rpc(
                &client,
                "media.organize",
                json!({}),
                json_mode,
                "Organización de biblioteca completada",
            )
            .await?;
        }
        MediaAction::Clean => {
            simple_rpc(
                &client,
                "media.clean",
                json!({}),
                json_mode,
                "Limpieza multimedia completada",
            )
            .await?;
        }
        MediaAction::Refresh => {
            simple_rpc(
                &client,
                "media.refreshMetadata",
                json!({}),
                json_mode,
                "Metadatos actualizados",
            )
            .await?;
        }
        MediaAction::SeasonMonitor {
            media_id,
            season,
            monitored,
        } => {
            simple_rpc(
                &client,
                "media.setSeasonMonitored",
                json!({
                    "mediaId": media_id,
                    "seasonNumber": season,
                    "monitored": monitored,
                }),
                json_mode,
                "Monitorización de temporada actualizada",
            )
            .await?;
        }
        MediaAction::ReplaceWrongLang { media_id } => {
            simple_rpc(
                &client,
                "media.replaceWrongLanguage",
                json!({ "mediaId": media_id }),
                json_mode,
                "Búsqueda de reemplazo por idioma iniciada",
            )
            .await?;
        }
    }

    Ok(())
}

/// Imprime la tabla de elementos de la biblioteca multimedia.
fn print_media_table(v: &Value) {
    let items = v
        .get("items")
        .and_then(|x| x.as_array())
        .or_else(|| v.as_array());
    let Some(arr) = items else {
        println!("Biblioteca multimedia vacía.");
        return;
    };
    if arr.is_empty() {
        println!("No hay elementos en la biblioteca.");
        return;
    }

    println!(
        "{:<10}  {:<38}  {:>4}  {:<7}  ESTADO",
        "ID", "TÍTULO", "AÑO", "TIPO"
    );
    for item in arr {
        let id = item.get("id").and_then(|x| x.as_str()).unwrap_or("—");
        let title = item.get("title").and_then(|x| x.as_str()).unwrap_or("—");
        let year = item
            .get("year")
            .and_then(|x| x.as_u64())
            .map(|y| y.to_string())
            .unwrap_or_else(|| "—".to_string());
        let kind = item
            .get("mediaType")
            .and_then(|x| x.as_str())
            .unwrap_or("—");
        let status = item
            .get("status")
            .and_then(|x| x.as_str())
            .unwrap_or("—");
        println!(
            "{:<10}  {:<38}  {:>4}  {:<7}  {}",
            truncate(id, 10),
            truncate(title, MEDIA_TITLE_MAX_CHARS),
            year,
            kind,
            status
        );
    }
}

/// Imprime la tabla de lanzamientos puntuados de Torznab.
fn print_releases_table(v: &Value) {
    let items = v
        .get("releases")
        .and_then(|x| x.as_array())
        .or_else(|| v.as_array());
    let Some(arr) = items else {
        println!("Sin lanzamientos.");
        return;
    };
    println!("{:>5}  {:<52}  INDEXADOR", "SCORE", "LANZAMIENTO");
    for rel in arr {
        let score = rel.get("score").and_then(|x| x.as_i64()).unwrap_or(0);
        let title = rel.get("title").and_then(|x| x.as_str()).unwrap_or("—");
        let idx = rel
            .get("indexer")
            .and_then(|x| x.as_str())
            .unwrap_or("—");
        println!(
            "{:>5}  {:<52}  {}",
            score,
            truncate(title, RELEASE_TITLE_MAX_CHARS),
            idx
        );
    }
}
