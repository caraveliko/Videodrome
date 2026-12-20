// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

use mule_core::model::MediaItem;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;

/// Número máximo de miembros del equipo creativo (directores/creadores/guionistas) devueltos.
const MAX_CREATIVE_CREDITS: usize = 6;
/// Número máximo de actores principales devueltos en la ficha multimedia.
const MAX_CAST_CREDITS: usize = 16;
/// Número máximo de personas para las cuales se intenta una foto de respaldo por llamada.
const MAX_PHOTO_FALLBACK_LOOKUPS: usize = 10;
/// Tiempo máximo de espera (en segundos) para una petición de foto de Wikipedia de respaldo.
const PHOTO_FALLBACK_TIMEOUT_SECS: u64 = 3;
/// Tiempo máximo de espera (en segundos) para buscar la foto de una persona en IMDb Suggestions.
const PERSON_PHOTO_IMDB_TIMEOUT_SECS: u64 = 3;
/// Tiempo máximo de espera (en segundos) para la búsqueda de desambiguación en Wikipedia.
const WIKIPEDIA_SEARCH_TIMEOUT_SECS: u64 = 3;
/// Tiempo máximo total dedicado al enriquecimiento paralelo de fotos de reparto y equipo.
const PHOTO_ENRICH_TOTAL_TIMEOUT: Duration = Duration::from_secs(4);
/// Tiempo máximo de espera (en segundos) para la traducción automática de sinopsis al español.
const TRANSLATION_FALLBACK_TIMEOUT_SECS: u64 = 4;
/// Tiempo máximo total dedicado a traducir la sinopsis principal de una ficha.
const OVERVIEW_TRANSLATION_TOTAL_TIMEOUT: Duration = Duration::from_secs(3);
/// Tiempo máximo total dedicado a traducir sinopsis de episodios en paralelo.
const EPISODE_TRANSLATION_TOTAL_TIMEOUT: Duration = Duration::from_secs(3);
/// Longitud máxima de cada fragmento enviado al traductor de respaldo.
const MAX_TRANSLATION_CHUNK_CHARS: usize = 450;
/// Longitud máxima de cada lote enviado a Google Translate para sinopsis de episodios.
const MAX_GOOGLE_TRANSLATE_BATCH_CHARS: usize = 1600;
/// Número máximo de lotes de traducción de episodios por ficha de serie.
const MAX_EPISODE_TRANSLATION_BATCHES: usize = 8;
/// Separador usado para agrupar múltiples sinopsis de episodios en una sola petición.
const EPISODE_BATCH_SEPARATOR: &str = "\n[[[999]]]\n";
/// Marcador numérico tras el recorte para dividir lotes traducidos de episodios.
const EPISODE_BATCH_SPLIT_TOKEN: &str = "[[[999]]]";
/// Número máximo de intentos ante errores transitorios al consultar proveedores de metadatos.
const METADATA_SEARCH_MAX_ATTEMPTS: usize = 2;
/// Pausa (en milisegundos) entre reintentos de búsqueda de metadatos.
const METADATA_RETRY_BACKOFF_MS: u64 = 350;
/// Tiempo máximo de espera (en segundos) para el proveedor de respaldo de IMDb.
const IMDB_FALLBACK_TIMEOUT_SECS: u64 = 8;
/// Tiempo máximo de espera (en segundos) para consultar detalles de película en api.radarr.video.
const RADARR_MOVIE_DETAILS_TIMEOUT_SECS: u64 = 3;
/// Tiempo máximo de espera (en segundos) para consultar el respaldo de detalles en Cinemeta.
const CINEMETA_MOVIE_DETAILS_TIMEOUT_SECS: u64 = 4;
/// Punto de acceso público de Cinemeta (Stremio) para obtener ficha de película por IMDb ID.
const CINEMETA_MOVIE_META_BASE_URL: &str = "https://v3-cinemeta.strem.io/meta/movie";
/// Punto de acceso base de la API v3 de TMDB (requiere API key opcional).
const TMDB_API_BASE_URL: &str = "https://api.themoviedb.org/3";
/// Punto de acceso base para imágenes oficiales de TMDB.
const TMDB_IMAGE_BASE_URL: &str = "https://image.tmdb.org/t/p";
/// Tiempo máximo de espera (en segundos) para consultar detalles de película en TMDB v3.
const TMDB_MOVIE_DETAILS_TIMEOUT_SECS: u64 = 5;
/// Punto de acceso GraphQL público de AniList para obtener títulos Romaji y sinónimos de anime.
const ANILIST_GRAPHQL_URL: &str = "https://graphql.anilist.co";

/// Filtra entradas de títulos alternativos / traducciones para conservar solo español o inglés
/// (o entradas sin metadatos de idioma/país), evitando ruido de otros idiomas en las búsquedas.
fn is_allowed_alt_title_locale(entry: &serde_json::Value) -> bool {
    let lang = entry["Language"]
        .as_str()
        .or_else(|| entry["language"].as_str())
        .map(|s| s.trim().to_ascii_lowercase());
    if let Some(l) = lang.filter(|s| !s.is_empty()) {
        return l == "es"
            || l == "spa"
            || l == "spanish"
            || l.starts_with("es-")
            || l.starts_with("es_")
            || l == "en"
            || l == "eng"
            || l == "english"
            || l.starts_with("en-")
            || l.starts_with("en_");
    }
    let country = entry["Country"]
        .as_str()
        .or_else(|| entry["country"].as_str())
        .map(|s| s.trim().to_ascii_uppercase());
    if let Some(c) = country.filter(|s| !s.is_empty()) {
        return matches!(c.as_str(), "ES" | "US" | "GB" | "MX");
    }
    true
}
/// Tiempo máximo de espera (en segundos) para la consulta de títulos alternativos en AniList.
const ANILIST_TIMEOUT_SECS: u64 = 3;
/// Número máximo de sinónimos en español extraídos de AniList por serie.
const MAX_SPANISH_SYNONYMS_FROM_ANILIST: usize = 2;
/// Ventana estimada (en días) desde el estreno en cines hasta la disponibilidad digital/física cuando no hay fecha digital confirmada.
pub const DEFAULT_CINEMA_TO_DIGITAL_WINDOW_DAYS: i64 = 45;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreditPerson {
    pub name: String,
    pub role: String,
    pub department: String,
    pub photo_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaRatings {
    pub tmdb: Option<f64>,
    pub imdb: Option<f64>,
    pub rotten_tomatoes: Option<f64>,
    pub metacritic: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EpisodeRichMeta {
    pub season_number: u32,
    pub episode_number: u32,
    pub title: Option<String>,
    pub overview: Option<String>,
    pub image_url: Option<String>,
    pub runtime_mins: Option<u32>,
    pub air_date: Option<String>,
    #[serde(default)]
    pub absolute_episode_number: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaExtendedDetails {
    pub tmdb_id: Option<u64>,
    pub tvdb_id: Option<u64>,
    pub imdb_id: Option<String>,
    pub directors: Vec<CreditPerson>,
    pub cast: Vec<CreditPerson>,
    pub genres: Vec<String>,
    pub runtime_mins: Option<u32>,
    pub studio_or_network: Option<String>,
    pub certification: Option<String>,
    pub show_status: Option<String>,
    pub trailer_youtube_id: Option<String>,
    pub backdrop_url: Option<String>,
    pub poster_url: Option<String>,
    /// Mapa de número de temporada -> URL del póster de esa temporada (series).
    #[serde(default)]
    pub season_posters: HashMap<u32, String>,
    pub original_language: Option<String>,
    pub ratings: MediaRatings,
    pub episode_meta: HashMap<String, EpisodeRichMeta>,
    #[serde(default)]
    pub alternative_titles: Vec<String>,
    #[serde(default)]
    pub spanish_title: Option<String>,
    #[serde(default)]
    pub spanish_overview: Option<String>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub digital_release_date: Option<String>,
    #[serde(default)]
    pub release_status: Option<String>,
    #[serde(default)]
    pub is_anime: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchMediaResult {
    pub id: String,
    pub tmdb_id: Option<u64>,
    pub tvdb_id: Option<u64>,
    pub imdb_id: Option<String>,
    pub media_type: String, // "movie" | "tv"
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<u32>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub rating: Option<f64>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub digital_release_date: Option<String>,
    #[serde(default)]
    pub release_status: Option<String>,
}

/// Resultado de la evaluación inteligente de disponibilidad de una película.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MovieAvailability {
    /// `true` cuando la película ya es elegible para búsqueda automática (`wanted`).
    pub is_released: bool,
    /// `true` cuando ya se estrenó en cines pero aún espera lanzamiento digital/físico.
    pub is_in_cinemas_only: bool,
    /// Estado inicial recomendado en biblioteca (`"wanted"` o `"unreleased"`).
    pub recommended_status: &'static str,
    /// Fecha confirmada o estimada (`YYYY-MM-DD`) en la que estará disponible para descargar.
    pub available_from: Option<String>,
    /// Motivo legible en español de la decisión.
    pub reason: String,
}

/// Normaliza una fecha ISO-8601 (p. ej. `"2026-12-18T00:00:00Z"`) a `"YYYY-MM-DD"`.
pub fn normalize_iso_date(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.len() < 10 {
        return None;
    }
    let date_part = &s[..10];
    let bytes = date_part.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: u32 = date_part[..4].parse().ok()?;
    let month: u32 = date_part[5..7].parse().ok()?;
    let day: u32 = date_part[8..10].parse().ok()?;
    if year < 1900 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(date_part.to_string())
}

/// Intervalo de refresco remoto cuando el estreno está a más de 30 días o sin fecha confirmada (15 días).
pub const UNRELEASED_REFRESH_FAR_MS: i64 = 15 * 24 * 60 * 60 * 1000;
/// Intervalo de refresco remoto durante el último mes previo al estreno (3 días).
pub const UNRELEASED_REFRESH_MONTH_MS: i64 = 3 * 24 * 60 * 60 * 1000;
/// Intervalo de refresco remoto durante los últimos 7 días previos al estreno (6 horas).
pub const UNRELEASED_REFRESH_WEEK_MS: i64 = 6 * 60 * 60 * 1000;

fn parse_iso_date(date_str: &str) -> Option<time::Date> {
    let norm = normalize_iso_date(Some(date_str))?;
    let year: i32 = norm[..4].parse().ok()?;
    let month_u8: u8 = norm[5..7].parse().ok()?;
    let day: u8 = norm[8..10].parse().ok()?;
    let month = time::Month::try_from(month_u8).ok()?;
    time::Date::from_calendar_date(year, month, day).ok()
}

/// Suma `days` días a una fecha `"YYYY-MM-DD"`.
pub fn add_days_to_iso_date(date_str: &str, days: i64) -> Option<String> {
    let parsed = parse_iso_date(date_str)?;
    let shifted = parsed.checked_add(time::Duration::days(days))?;
    Some(format!(
        "{:04}-{:02}-{:02}",
        shifted.year(),
        u8::from(shifted.month()),
        shifted.day()
    ))
}

/// Devuelve los días transcurridos desde `date_str` hasta `today` (negativo si aún es futura).
pub fn days_since_iso_date(date_str: Option<&str>, today: time::Date) -> Option<i64> {
    let parsed = date_str.and_then(parse_iso_date)?;
    Some((today - parsed).whole_days())
}

/// Calcula el intervalo adaptativo de refresco remoto según la cercanía del estreno.
pub fn compute_unreleased_refresh_interval_ms(
    release_date: Option<&str>,
    digital_release_date: Option<&str>,
    today: time::Date,
) -> i64 {
    let target =
        normalize_iso_date(digital_release_date).or_else(|| normalize_iso_date(release_date));
    let Some(days_until) = target
        .as_deref()
        .and_then(|d| days_since_iso_date(Some(d), today))
        .map(|since| -since)
    else {
        return UNRELEASED_REFRESH_FAR_MS;
    };

    if days_until <= 0 {
        0
    } else if days_until <= 7 {
        UNRELEASED_REFRESH_WEEK_MS
    } else if days_until <= 30 {
        UNRELEASED_REFRESH_MONTH_MS
    } else {
        UNRELEASED_REFRESH_FAR_MS
    }
}

/// Indica si el estado de una serie corresponde a una emisión continua susceptible de anunciar nuevas temporadas.
pub fn is_continuing_show_status(status: Option<&str>) -> bool {
    matches!(
        status.unwrap_or("").trim().to_ascii_lowercase().as_str(),
        "continuing" | "running" | "returning series" | "returning_series"
    )
}

/// Extrae `(release_date_cinemas, digital_release_date, release_status)` de un JSON de Radarr/TMDB.
pub fn extract_radarr_release_info(
    item: &serde_json::Value,
) -> (Option<String>, Option<String>, Option<String>) {
    let in_cinemas = normalize_iso_date(item["InCinemas"].as_str());
    let digital = normalize_iso_date(item["DigitalRelease"].as_str());
    let physical = normalize_iso_date(item["PhysicalRelease"].as_str());
    let digital_release_date = match (digital, physical) {
        (Some(d), Some(p)) => Some(if d <= p { d } else { p }),
        (Some(d), None) => Some(d),
        (None, Some(p)) => Some(p),
        (None, None) => None,
    };
    let release_status = item["Status"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    (in_cinemas, digital_release_date, release_status)
}

/// Evalúa de forma inteligente si una película ya está estrenada y disponible para descarga automática.
pub fn evaluate_movie_availability(
    year: Option<u32>,
    release_date: Option<&str>,
    digital_release_date: Option<&str>,
    release_status: Option<&str>,
    today_str: &str,
) -> MovieAvailability {
    let current_year = today_str.get(..4).and_then(|y| y.parse::<u32>().ok());
    let status_lower = release_status.unwrap_or("").trim().to_ascii_lowercase();
    let norm_cinema = normalize_iso_date(release_date);
    let norm_digital = normalize_iso_date(digital_release_date);

    // 1. Si aún no se ha estrenado en cines (fecha de cine futura)
    if let Some(ref cinema_date) = norm_cinema {
        if cinema_date.as_str() > today_str {
            let est_avail = norm_digital.clone().or_else(|| {
                add_days_to_iso_date(cinema_date, DEFAULT_CINEMA_TO_DIGITAL_WINDOW_DAYS)
            });
            return MovieAvailability {
                is_released: false,
                is_in_cinemas_only: false,
                recommended_status: "unreleased",
                available_from: est_avail,
                reason: format!("Pendiente de estreno en cines ({cinema_date})"),
            };
        }
    }

    // 2. Si hay fecha digital/física confirmada y todavía es futura
    if let Some(ref dig_date) = norm_digital {
        if dig_date.as_str() > today_str {
            let in_cinemas_now = norm_cinema.as_deref().is_some_and(|c| c <= today_str);
            return MovieAvailability {
                is_released: false,
                is_in_cinemas_only: in_cinemas_now,
                recommended_status: "unreleased",
                available_from: Some(dig_date.clone()),
                reason: if in_cinemas_now {
                    format!("En cines; lanzamiento digital/físico previsto el {dig_date}")
                } else {
                    format!("Lanzamiento digital/físico previsto el {dig_date}")
                },
            };
        }
    }

    // 3. Sin fechas concretas: comprobar estado oficial de TMDB/Radarr y año futuro
    if norm_cinema.is_none() && norm_digital.is_none() {
        if matches!(
            status_lower.as_str(),
            "announced"
                | "rumored"
                | "planned"
                | "inproduction"
                | "in_production"
                | "postproduction"
                | "post_production"
                | "upcoming"
        ) {
            return MovieAvailability {
                is_released: false,
                is_in_cinemas_only: false,
                recommended_status: "unreleased",
                available_from: None,
                reason: format!("Título en fase '{status_lower}' sin fecha de estreno confirmada"),
            };
        }
        if let (Some(y), Some(cy)) = (year, current_year) {
            if y > cy {
                return MovieAvailability {
                    is_released: false,
                    is_in_cinemas_only: false,
                    recommended_status: "unreleased",
                    available_from: None,
                    reason: format!("Año de estreno futuro ({y})"),
                };
            }
        }
    }

    let avail = norm_digital.or(norm_cinema);
    MovieAvailability {
        is_released: true,
        is_in_cinemas_only: false,
        recommended_status: "wanted",
        available_from: avail,
        reason: "Película estrenada y elegible para descarga".to_string(),
    }
}

/// Atajo para evaluar la disponibilidad de un `MediaItem` respecto a la fecha actual UTC.
pub fn evaluate_media_item_availability(item: &MediaItem) -> MovieAvailability {
    let today = time::OffsetDateTime::now_utc().date();
    let today_str = format!("{today}");
    evaluate_movie_availability(
        item.year,
        item.release_date.as_deref(),
        item.digital_release_date.as_deref(),
        item.release_status.as_deref(),
        &today_str,
    )
}

/// Evalúa de forma inteligente si una serie de TV ya ha comenzado a emitirse y es elegible para descarga automática.
pub fn evaluate_series_availability(
    year: Option<u32>,
    release_date: Option<&str>,
    release_status: Option<&str>,
    episodes_air_dates: &[Option<&str>],
    today_str: &str,
) -> MovieAvailability {
    let current_year = today_str.get(..4).and_then(|y| y.parse::<u32>().ok());
    let status_lower = release_status.unwrap_or("").trim().to_ascii_lowercase();
    let norm_first_aired = normalize_iso_date(release_date);

    let mut earliest_ep_date: Option<String> = None;
    let mut has_aired_episode = false;
    for raw_ep_date in episodes_air_dates {
        if let Some(ep_date) = normalize_iso_date(*raw_ep_date) {
            if ep_date.as_str() <= today_str {
                has_aired_episode = true;
            }
            if earliest_ep_date.as_ref().is_none_or(|prev| ep_date < *prev) {
                earliest_ep_date = Some(ep_date);
            }
        }
    }

    // 1. Si ya existe al menos un episodio emitido hasta hoy, la serie está estrenada.
    if has_aired_episode {
        let avail = norm_first_aired.or(earliest_ep_date);
        return MovieAvailability {
            is_released: true,
            is_in_cinemas_only: false,
            recommended_status: "wanted",
            available_from: avail,
            reason: "Serie en emisión o estrenada con episodios disponibles".to_string(),
        };
    }

    // 2. Si hay fecha de estreno oficial (firstAired o primer episodio) y es futura.
    let effective_premiere = norm_first_aired.clone().or(earliest_ep_date);
    if let Some(ref premiere_date) = effective_premiere {
        if premiere_date.as_str() > today_str {
            return MovieAvailability {
                is_released: false,
                is_in_cinemas_only: false,
                recommended_status: "unreleased",
                available_from: Some(premiere_date.clone()),
                reason: format!("Pendiente de estreno ({premiere_date})"),
            };
        }
    }

    // 3. Sin episodios emitidos: comprobar estado oficial (upcoming / to be determined / etc.) o año futuro.
    if matches!(
        status_lower.as_str(),
        "upcoming"
            | "announced"
            | "rumored"
            | "planned"
            | "inproduction"
            | "in_production"
            | "in development"
            | "in_development"
            | "to be determined"
            | "to_be_determined"
            | "tbd"
    ) {
        return MovieAvailability {
            is_released: false,
            is_in_cinemas_only: false,
            recommended_status: "unreleased",
            available_from: effective_premiere,
            reason: format!("Serie en fase '{status_lower}' sin emisión confirmada"),
        };
    }

    if let (Some(y), Some(cy)) = (year, current_year) {
        if y > cy {
            return MovieAvailability {
                is_released: false,
                is_in_cinemas_only: false,
                recommended_status: "unreleased",
                available_from: effective_premiere,
                reason: format!("Año de estreno futuro ({y})"),
            };
        }
    }

    // 4. Sin fecha de estreno ni episodios con fecha conocida (salvo series históricas anteriores al año actual).
    if effective_premiere.is_none() && year.is_none_or(|y| Some(y) >= current_year) {
        return MovieAvailability {
            is_released: false,
            is_in_cinemas_only: false,
            recommended_status: "unreleased",
            available_from: None,
            reason: "Serie con fecha de estreno por determinar".to_string(),
        };
    }

    MovieAvailability {
        is_released: true,
        is_in_cinemas_only: false,
        recommended_status: "wanted",
        available_from: effective_premiere,
        reason: "Serie estrenada y elegible para descarga".to_string(),
    }
}

/// Tope máximo de entradas por caché en memoria para evitar crecimiento ilimitado en 24/7.
const MAX_METADATA_CACHE_ENTRIES: usize = 256;

fn bounded_cache_insert<V>(map: &mut HashMap<String, V>, key: String, value: V) {
    if map.len() >= MAX_METADATA_CACHE_ENTRIES && !map.contains_key(&key) {
        if let Some(evict_key) = map.keys().next().cloned() {
            map.remove(&evict_key);
        }
    }
    map.insert(key, value);
}

#[derive(Debug, Clone, Default)]
pub struct MediaMetadataService {
    client: Client,
    details_cache: Arc<RwLock<HashMap<String, MediaExtendedDetails>>>,
    person_photo_cache: Arc<RwLock<HashMap<String, Option<String>>>>,
    es_overview_cache: Arc<RwLock<HashMap<String, String>>>,
    tmdb_api_key: Arc<RwLock<Option<String>>>,
}

/// Detecta de forma heurística si una sinopsis está redactada en inglés.
pub fn is_likely_english_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.len() < 16 {
        return false;
    }
    let padded = format!(" {} ", trimmed.to_lowercase());
    let en_markers = [
        " the ",
        " and ",
        " of ",
        " to ",
        " in ",
        " with ",
        " when ",
        " after ",
        " before ",
        " their ",
        " from ",
        " into ",
        " while ",
        " where ",
        " who ",
        " his ",
        " her ",
        " they ",
        " she ",
        " he ",
        " that ",
        " this ",
        " have ",
        " has ",
        " had ",
        " been ",
        " was ",
        " were ",
        " be ",
        " by ",
        " at ",
        " but ",
        " not ",
        " about ",
        " out ",
        " over ",
        " between ",
        " will ",
        " can ",
        " could ",
        " would ",
        " finds ",
        " discovers ",
        " wakes ",
        " must ",
        " world ",
        " life ",
        " family ",
        " young ",
        " two ",
        " one ",
        " for ",
        " are ",
        " is ",
    ];
    let es_markers = [
        " el ",
        " la ",
        " los ",
        " las ",
        " una ",
        " con ",
        " para ",
        " por ",
        " del ",
        " que ",
        " cuando ",
        " pero ",
        " como ",
        " sus ",
        " tras ",
        " hacia ",
        " donde ",
        " mientras ",
        " entre ",
        " sobre ",
        " hasta ",
        " desde ",
        " todo ",
        " vida ",
        " años ",
        " es ",
        " son ",
        " un ",
        " en ",
        " su ",
        " se ",
        " al ",
    ];
    let en_hits = en_markers.iter().filter(|m| padded.contains(*m)).count();
    let es_hits = es_markers.iter().filter(|m| padded.contains(*m)).count();
    en_hits > es_hits && en_hits >= 2
}

/// Traduce nombres de géneros cinematográficos/televisivos de TMDB/TVDB al español de España.
pub fn translate_genre_to_spanish(genre: &str) -> String {
    match genre.trim().to_lowercase().as_str() {
        "action" => "Acción",
        "action & adventure" => "Acción y aventura",
        "adventure" => "Aventura",
        "animation" => "Animación",
        "biography" => "Biografía",
        "children" => "Infantil",
        "comedy" => "Comedia",
        "crime" => "Crimen",
        "documentary" => "Documental",
        "drama" => "Drama",
        "family" => "Familia",
        "fantasy" => "Fantasía",
        "history" => "Historia",
        "horror" => "Terror",
        "mini-series" | "miniseries" => "Miniserie",
        "music" => "Música",
        "musical" => "Musical",
        "mystery" => "Misterio",
        "reality" | "reality tv" => "Telerrealidad",
        "romance" => "Romance",
        "science fiction" | "sci-fi" | "sci-fi & fantasy" => "Ciencia ficción",
        "soap" => "Telenovela",
        "sport" | "sports" => "Deporte",
        "suspense" | "thriller" => "Suspense",
        "talk" => "Entrevistas",
        "tv movie" => "Película de TV",
        "war" | "war & politics" => "Bélica",
        "western" => "Western",
        other => return other.to_string(),
    }
    .to_string()
}

/// Indica si la ficha contiene metadatos enriquecidos reales más allá de los campos básicos
/// copiados de la base de datos local (evita cachear respuestas vacías por fallo o timeout).
fn has_extended_details_metadata(details: &MediaExtendedDetails) -> bool {
    !details.genres.is_empty()
        || !details.directors.is_empty()
        || !details.cast.is_empty()
        || details.runtime_mins.is_some()
        || details.ratings.imdb.is_some()
        || details.ratings.tmdb.is_some()
        || !details.episode_meta.is_empty()
}

/// Extrae una duración en minutos desde cadenas como `"109 min"` o números JSON.
fn parse_runtime_minutes(value: &serde_json::Value) -> Option<u32> {
    if let Some(n) = value.as_u64() {
        return (n > 0).then_some(n as u32);
    }
    let text = value.as_str()?.trim();
    let digits: String = text.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u32>().ok().filter(|&m| m > 0)
}

/// Rellena los campos faltantes de `MediaExtendedDetails` a partir de la respuesta de Cinemeta
/// para una película. Devuelve la sinopsis original para que el llamador pueda traducirla.
fn parse_cinemeta_movie_details(
    val: &serde_json::Value,
    details: &mut MediaExtendedDetails,
) -> Option<String> {
    let meta = val.get("meta")?;
    if !meta.is_object() {
        return None;
    }

    if details.imdb_id.is_none() {
        details.imdb_id = meta["imdb_id"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
    }
    if details.tmdb_id.is_none() {
        details.tmdb_id = meta["moviedb_id"].as_u64();
    }
    if details.runtime_mins.is_none() {
        details.runtime_mins = parse_runtime_minutes(&meta["runtime"]);
    }
    if details.release_date.is_none() {
        details.release_date = meta["released"]
            .as_str()
            .map(str::trim)
            .and_then(|s| s.get(..10))
            .filter(|s| s.len() == 10 && s.as_bytes().get(4) == Some(&b'-'))
            .map(String::from);
    }
    if details.poster_url.is_none() {
        details.poster_url = meta["poster"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
    }
    if details.backdrop_url.is_none() {
        details.backdrop_url = meta["background"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
    }
    if details.trailer_youtube_id.is_none() {
        details.trailer_youtube_id = meta["trailers"]
            .as_array()
            .and_then(|arr| arr.iter().find_map(|t| t["source"].as_str()))
            .or_else(|| {
                meta["trailerStreams"]
                    .as_array()
                    .and_then(|arr| arr.iter().find_map(|t| t["ytId"].as_str()))
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
    }
    if details.ratings.imdb.is_none() {
        details.ratings.imdb = meta["imdbRating"]
            .as_str()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .or_else(|| meta["imdbRating"].as_f64())
            .filter(|&r| r > 0.0);
    }
    if details.genres.is_empty() {
        if let Some(genres) = meta["genres"]
            .as_array()
            .or_else(|| meta["genre"].as_array())
        {
            details.genres = genres
                .iter()
                .filter_map(|g| g.as_str().map(translate_genre_to_spanish))
                .collect();
        }
    }
    if details.directors.is_empty() {
        let mut seen = Vec::new();
        for (key, role_label, dept) in [
            ("director", "Director", "directing"),
            ("writer", "Guion", "writing"),
        ] {
            if let Some(names) = meta[key].as_array() {
                for entry in names {
                    if details.directors.len() >= MAX_CREATIVE_CREDITS {
                        break;
                    }
                    let Some(name) = entry.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                        continue;
                    };
                    if seen
                        .iter()
                        .any(|(existing_name, existing_dept): &(String, &'static str)| {
                            existing_name == name && *existing_dept == dept
                        })
                    {
                        continue;
                    }
                    seen.push((name.to_string(), dept));
                    details.directors.push(CreditPerson {
                        name: name.to_string(),
                        role: role_label.to_string(),
                        department: dept.to_string(),
                        photo_url: None,
                    });
                }
            }
        }
    }
    if details.cast.is_empty() {
        if let Some(cast) = meta["cast"].as_array() {
            for entry in cast.iter().take(MAX_CAST_CREDITS) {
                let Some(name) = entry.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                    continue;
                };
                details.cast.push(CreditPerson {
                    name: name.to_string(),
                    role: String::new(),
                    department: "acting".to_string(),
                    photo_url: None,
                });
            }
        }
    }

    meta["description"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// Extrae la URL del retrato de una persona desde la respuesta de `v3.sg.media-imdb.com/suggestion`.
/// Solo acepta entradas de persona (`id` que empieza por `"nm"`) con imagen válida y nombre coincidente.
fn extract_imdb_person_photo_url(val: &serde_json::Value, target_name: &str) -> Option<String> {
    let entries = val.get("d")?.as_array()?;
    let target_lower = target_name.trim().to_ascii_lowercase();
    if target_lower.is_empty() {
        return None;
    }

    let mut fallback_url: Option<String> = None;
    for entry in entries {
        let Some(id) = entry["id"].as_str() else {
            continue;
        };
        if !id.starts_with("nm") {
            continue;
        }
        let Some(img_url) = entry["i"]["imageUrl"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let label_lower = entry["l"].as_str().unwrap_or("").trim().to_ascii_lowercase();
        if label_lower == target_lower {
            return Some(img_url.to_string());
        }
        if fallback_url.is_none() && label_lower.contains(&target_lower) {
            fallback_url = Some(img_url.to_string());
        }
    }
    fallback_url
}

/// Rellena los campos de `MediaExtendedDetails` a partir de la respuesta de la API v3 de TMDB
/// (`append_to_response=credits,videos,release_dates`).
fn parse_tmdb_movie_details(
    val: &serde_json::Value,
    details: &mut MediaExtendedDetails,
) -> Option<String> {
    let id = val.get("id").and_then(|v| v.as_u64())?;
    details.tmdb_id = Some(id);
    if details.imdb_id.is_none() {
        details.imdb_id = val["imdb_id"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
    }
    details.runtime_mins = val["runtime"]
        .as_u64()
        .filter(|&r| r > 0)
        .map(|v| v as u32)
        .or(details.runtime_mins);
    details.original_language = val["original_language"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| details.original_language.clone());
    details.release_date = val["release_date"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| details.release_date.clone());
    details.studio_or_network = val["production_companies"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|c| c["name"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| details.studio_or_network.clone());

    if let Some(title) = val["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        details.spanish_title = Some(title.to_string());
    }
    if let Some(ov) = val["overview"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        details.spanish_overview = Some(ov.to_string());
    }
    if let Some(poster) = val["poster_path"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        details.poster_url = Some(format!("{TMDB_IMAGE_BASE_URL}/w500{poster}"));
    }
    if let Some(backdrop) = val["backdrop_path"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        details.backdrop_url = Some(format!("{TMDB_IMAGE_BASE_URL}/w1280{backdrop}"));
    }
    if let Some(vote) = val["vote_average"].as_f64().filter(|&v| v > 0.0) {
        details.ratings.tmdb = Some(vote);
    }
    if let Some(genres) = val["genres"].as_array() {
        let parsed: Vec<String> = genres
            .iter()
            .filter_map(|g| g["name"].as_str().map(translate_genre_to_spanish))
            .collect();
        if !parsed.is_empty() {
            details.genres = parsed;
        }
    }

    if let Some(results) = val["release_dates"]["results"].as_array() {
        for country in ["ES", "US", "GB", "FR", "MX"] {
            if let Some(cert) = results.iter().find_map(|entry| {
                if entry["iso_3166_1"].as_str() != Some(country) {
                    return None;
                }
                entry["release_dates"].as_array().and_then(|dates| {
                    dates.iter().find_map(|d| {
                        d["certification"]
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(String::from)
                    })
                })
            }) {
                details.certification = Some(cert);
                break;
            }
        }
    }

    if details.trailer_youtube_id.is_none() {
        if let Some(videos) = val["videos"]["results"].as_array() {
            details.trailer_youtube_id = videos
                .iter()
                .find(|v| {
                    v["site"].as_str() == Some("YouTube") && v["type"].as_str() == Some("Trailer")
                })
                .and_then(|v| v["key"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
        }
    }

    if let Some(crew) = val["credits"]["crew"].as_array() {
        let mut seen: Vec<(String, &'static str)> = Vec::new();
        let role_priority = [
            ("Director", "Director", "directing"),
            ("Screenplay", "Guion", "writing"),
            ("Writer", "Guion", "writing"),
            ("Original Music Composer", "Música", "music"),
            ("Director of Photography", "Fotografía", "camera"),
        ];
        details.directors.clear();
        for (job_key, role_label, dept) in role_priority {
            for member in crew {
                if details.directors.len() >= MAX_CREATIVE_CREDITS {
                    break;
                }
                if member["job"].as_str() != Some(job_key) {
                    continue;
                }
                let name = member["name"].as_str().unwrap_or("").trim().to_string();
                if name.is_empty()
                    || seen
                        .iter()
                        .any(|(existing, existing_dept)| existing == &name && *existing_dept == dept)
                {
                    continue;
                }
                seen.push((name.clone(), dept));
                let photo_url = member["profile_path"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|p| format!("{TMDB_IMAGE_BASE_URL}/w185{p}"));
                details.directors.push(CreditPerson {
                    name,
                    role: role_label.to_string(),
                    department: dept.to_string(),
                    photo_url,
                });
            }
        }
    }

    if let Some(cast) = val["credits"]["cast"].as_array() {
        details.cast.clear();
        for actor in cast.iter().take(MAX_CAST_CREDITS) {
            let name = actor["name"].as_str().unwrap_or("").trim().to_string();
            if name.is_empty() {
                continue;
            }
            let character = actor["character"].as_str().unwrap_or("").trim().to_string();
            let photo_url = actor["profile_path"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|p| format!("{TMDB_IMAGE_BASE_URL}/w185{p}"));
            details.cast.push(CreditPerson {
                name,
                role: character,
                department: "acting".to_string(),
                photo_url,
            });
        }
    }

    details.spanish_overview.clone()
}

impl MediaMetadataService {
    pub fn new() -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(15))
            .connect_timeout(Duration::from_secs(5))
            .local_address(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36")
            .build()
            .unwrap_or_default();
        Self {
            client,
            details_cache: Arc::new(RwLock::new(HashMap::new())),
            person_photo_cache: Arc::new(RwLock::new(HashMap::new())),
            es_overview_cache: Arc::new(RwLock::new(HashMap::new())),
            tmdb_api_key: Arc::new(RwLock::new(None)),
        }
    }

    /// Configura o limpia en caliente la clave API opcional de TMDB v3 e invalida
    /// la caché de fichas para que las siguientes consultas aprovechen la clave.
    pub async fn set_tmdb_api_key(&self, key: Option<String>) {
        let normalized = key
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty());
        let mut guard = self.tmdb_api_key.write().await;
        if *guard != normalized {
            *guard = normalized;
            drop(guard);
            self.details_cache.write().await.clear();
        }
    }

    /// Devuelve la clave API opcional de TMDB v3 actualmente configurada.
    pub async fn get_tmdb_api_key(&self) -> Option<String> {
        self.tmdb_api_key.read().await.clone()
    }

    /// Extrae el título y la sinopsis traducidos al español (prioridad `es-ES`, luego `es-MX` / `es`)
    /// desde la tabla `Translations` de la API Radarr/TMDB buscando ambos campos de forma independiente.
    fn extract_spanish_translation(item: &serde_json::Value) -> (Option<String>, Option<String>) {
        let Some(translations) = item["Translations"].as_array() else {
            return (None, None);
        };
        let preferred_langs = ["es-ES", "es-MX", "es", "spa"];
        let mut best_title: Option<String> = None;
        let mut best_overview: Option<String> = None;
        for pref in preferred_langs {
            for t in translations {
                let lang = t["Language"].as_str().unwrap_or("");
                if lang.eq_ignore_ascii_case(pref) {
                    if best_title.is_none() {
                        best_title = t["Title"]
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(String::from);
                    }
                    if best_overview.is_none() {
                        best_overview = t["Overview"]
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty() && !is_likely_english_text(s))
                            .map(String::from);
                    }
                    if best_title.is_some() && best_overview.is_some() {
                        return (best_title, best_overview);
                    }
                }
            }
        }
        (best_title, best_overview)
    }

    /// Garantiza una sinopsis en español de España: si el texto origen está en inglés,
    /// aplica traducción automática con caché en memoria.
    pub async fn ensure_spanish_overview(
        &self,
        cache_key: &str,
        raw_overview: Option<String>,
    ) -> Option<String> {
        let trimmed = raw_overview
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?
            .to_string();
        if !is_likely_english_text(&trimmed) {
            return Some(trimmed);
        }
        if let Some(cached) = self.es_overview_cache.read().await.get(cache_key).cloned() {
            return Some(cached);
        }
        if let Ok(Some(translated)) = tokio::time::timeout(
            OVERVIEW_TRANSLATION_TOTAL_TIMEOUT,
            self.translate_en_to_es(&trimmed),
        )
        .await
        {
            let mut cache = self.es_overview_cache.write().await;
            bounded_cache_insert(&mut cache, cache_key.to_string(), translated.clone());
            return Some(translated);
        }
        Some(trimmed)
    }

    /// Traduce texto del inglés al español intentando primero Google Translate y MyMemory como respaldo.
    async fn translate_en_to_es(&self, text: &str) -> Option<String> {
        if let Some(google) = self.translate_en_to_es_google(text).await {
            return Some(google);
        }
        self.translate_en_to_es_mymemory(text).await
    }

    /// Traduce texto del inglés al español mediante el endpoint público `gtx` de Google Translate.
    async fn translate_en_to_es_google(&self, text: &str) -> Option<String> {
        let encoded: String = url::form_urlencoded::byte_serialize(text.as_bytes()).collect();
        let url = format!(
            "https://translate.googleapis.com/translate_a/single?client=gtx&sl=en&tl=es&dt=t&q={encoded}"
        );
        let Ok(Ok(resp)) = tokio::time::timeout(
            Duration::from_secs(TRANSLATION_FALLBACK_TIMEOUT_SECS),
            self.client.get(&url).send(),
        )
        .await
        else {
            return None;
        };
        if !resp.status().is_success() {
            return None;
        }
        let Ok(bytes) = resp.bytes().await else {
            return None;
        };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return None;
        };
        let segments = val.get(0)?.as_array()?;
        let mut out = String::new();
        for seg in segments {
            if let Some(part) = seg.get(0).and_then(|v| v.as_str()) {
                out.push_str(part);
            }
        }
        let trimmed = out.trim().to_string();
        if trimmed.is_empty() || is_likely_english_text(&trimmed) {
            None
        } else {
            Some(trimmed)
        }
    }

    /// Traduce por lotes las sinopsis de episodios que vengan en inglés desde Skyhook/TVDB.
    async fn translate_episode_overviews_in_place(
        &self,
        tvid: u64,
        episode_meta: &mut HashMap<String, EpisodeRichMeta>,
    ) {
        let mut keys_to_translate: Vec<(String, String)> = Vec::new();
        {
            let cache = self.es_overview_cache.read().await;
            for (key, meta) in episode_meta.iter_mut() {
                let Some(ov) = meta.overview.as_deref().map(str::trim) else {
                    continue;
                };
                if !is_likely_english_text(ov) {
                    continue;
                }
                let cache_key = format!("ep:{tvid}:{key}");
                if let Some(cached) = cache.get(&cache_key) {
                    meta.overview = Some(cached.clone());
                } else {
                    keys_to_translate.push((key.clone(), ov.to_string()));
                }
            }
        }
        keys_to_translate.sort_by(|a, b| a.0.cmp(&b.0));

        let mut batches: Vec<Vec<(String, String)>> = Vec::new();
        let mut current_batch: Vec<(String, String)> = Vec::new();
        let mut current_len = 0usize;
        for item in keys_to_translate {
            let add_len = item.1.len() + EPISODE_BATCH_SEPARATOR.len();
            if !current_batch.is_empty() && current_len + add_len > MAX_GOOGLE_TRANSLATE_BATCH_CHARS
            {
                batches.push(std::mem::take(&mut current_batch));
                current_len = 0;
            }
            current_len += add_len;
            current_batch.push(item);
        }
        if !current_batch.is_empty() {
            batches.push(current_batch);
        }

        let selected_batches: Vec<Vec<(String, String)>> = batches
            .into_iter()
            .take(MAX_EPISODE_TRANSLATION_BATCHES)
            .collect();
        if selected_batches.is_empty() {
            return;
        }
        let batch_futs = selected_batches.into_iter().map(|batch| async move {
            let joined = batch
                .iter()
                .map(|(_, ov)| ov.as_str())
                .collect::<Vec<_>>()
                .join(EPISODE_BATCH_SEPARATOR);
            let translated = self.translate_en_to_es_google(&joined).await?;
            let parts: Vec<&str> = translated.split(EPISODE_BATCH_SPLIT_TOKEN).collect();
            if parts.len() != batch.len() {
                return None;
            }
            let pairs: Vec<(String, String)> = batch
                .into_iter()
                .zip(parts)
                .filter_map(|((ep_key, _), part)| {
                    let clean = part.trim().to_string();
                    if clean.is_empty() || is_likely_english_text(&clean) {
                        None
                    } else {
                        Some((ep_key, clean))
                    }
                })
                .collect();
            Some(pairs)
        });
        let Ok(results) = tokio::time::timeout(
            EPISODE_TRANSLATION_TOTAL_TIMEOUT,
            futures_util::future::join_all(batch_futs),
        )
        .await
        else {
            return;
        };
        let mut cache = self.es_overview_cache.write().await;
        for pairs in results.into_iter().flatten() {
            for (ep_key, clean) in pairs {
                if let Some(meta) = episode_meta.get_mut(&ep_key) {
                    meta.overview = Some(clean.clone());
                }
                bounded_cache_insert(&mut cache, format!("ep:{tvid}:{ep_key}"), clean);
            }
        }
    }

    async fn translate_en_to_es_mymemory(&self, text: &str) -> Option<String> {
        let mut chunks: Vec<String> = Vec::new();
        let mut current = String::new();
        for sentence in text.split_inclusive(['.', '!', '?']) {
            if !current.is_empty() && current.len() + sentence.len() > MAX_TRANSLATION_CHUNK_CHARS {
                chunks.push(current.trim().to_string());
                current.clear();
            }
            current.push_str(sentence);
        }
        if !current.trim().is_empty() {
            chunks.push(current.trim().to_string());
        }
        if chunks.is_empty() {
            return None;
        }

        let mut translated_parts = Vec::with_capacity(chunks.len());
        for chunk in chunks.into_iter().take(4) {
            let encoded: String = url::form_urlencoded::byte_serialize(chunk.as_bytes()).collect();
            let url = format!("https://api.mymemory.translated.net/get?q={encoded}&langpair=en|es");
            let Ok(Ok(resp)) = tokio::time::timeout(
                Duration::from_secs(TRANSLATION_FALLBACK_TIMEOUT_SECS),
                self.client.get(&url).send(),
            )
            .await
            else {
                return None;
            };
            if !resp.status().is_success() {
                return None;
            }
            let Ok(bytes) = resp.bytes().await else {
                return None;
            };
            let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
                return None;
            };
            let part = val["responseData"]["translatedText"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())?;
            if part.to_uppercase().contains("MYMEMORY WARNING") {
                return None;
            }
            translated_parts.push(part.to_string());
        }

        let joined = translated_parts.join(" ").trim().to_string();
        if joined.is_empty() || is_likely_english_text(&joined) {
            None
        } else {
            Some(joined)
        }
    }

    /// Ejecuta una petición GET devolviendo el cuerpo en bytes con reintento breve ante errores
    /// transitorios de red o respuestas HTTP `429`/`5xx`.
    async fn get_bytes_with_retry(&self, url: &str) -> Result<Vec<u8>, String> {
        let mut last_err = String::new();
        for attempt in 1..=METADATA_SEARCH_MAX_ATTEMPTS {
            match self.client.get(url).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_success() {
                        return resp
                            .bytes()
                            .await
                            .map(|b| b.to_vec())
                            .map_err(|e| e.to_string());
                    }
                    last_err = format!("HTTP {status}");
                    let retryable = status == reqwest::StatusCode::TOO_MANY_REQUESTS
                        || status.is_server_error();
                    if !retryable || attempt == METADATA_SEARCH_MAX_ATTEMPTS {
                        return Err(last_err);
                    }
                }
                Err(e) => {
                    last_err = e.to_string();
                    if attempt == METADATA_SEARCH_MAX_ATTEMPTS {
                        return Err(last_err);
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(METADATA_RETRY_BACKOFF_MS)).await;
        }
        Err(last_err)
    }

    /// Convierte un objeto JSON de película de la API de Radarr/TMDB en `SearchMediaResult`.
    fn parse_radarr_movie_item(item: &serde_json::Value) -> Option<SearchMediaResult> {
        let tmdb_id = item["TmdbId"].as_u64();
        let imdb_id = item["ImdbId"].as_str().map(String::from);
        let (es_title, es_overview) = Self::extract_spanish_translation(item);
        let default_title = item["Title"].as_str().unwrap_or("").to_string();
        let title = es_title.unwrap_or_else(|| default_title.clone());
        if title.is_empty() {
            return None;
        }

        let original_title = item["OriginalTitle"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| {
                if !default_title.is_empty() && !default_title.eq_ignore_ascii_case(&title) {
                    Some(default_title)
                } else {
                    None
                }
            });
        let year = item["Year"].as_u64().filter(|&y| y > 0).map(|y| y as u32);
        let (release_date, digital_release_date, release_status) =
            extract_radarr_release_info(item);
        let overview = es_overview.or_else(|| item["Overview"].as_str().map(String::from));
        let mut poster_url = None;
        let mut backdrop_url = None;

        if let Some(images) = item["Images"].as_array() {
            for img in images {
                let ctype = img["CoverType"].as_str().unwrap_or("");
                let u = img["Url"].as_str().map(String::from);
                if ctype == "Poster" && poster_url.is_none() {
                    poster_url = u;
                } else if (ctype == "Fanart" || ctype == "Backdrop") && backdrop_url.is_none() {
                    backdrop_url = u;
                }
            }
        }

        let rating = item["Ratings"]
            .as_array()
            .and_then(|rats| rats.first().and_then(|r| r["Value"].as_f64()));

        Some(SearchMediaResult {
            id: tmdb_id
                .map(|n| n.to_string())
                .unwrap_or_else(|| title.clone()),
            tmdb_id,
            tvdb_id: None,
            imdb_id,
            media_type: "movie".to_string(),
            title,
            original_title,
            year,
            overview,
            poster_url,
            backdrop_url,
            rating,
            release_date,
            digital_release_date,
            release_status,
        })
    }

    /// Obtiene una película por su ID de IMDb (`tt...`) a través del proxy de Radarr.
    async fn get_movie_by_imdb(&self, imdb_id: &str) -> Result<Option<SearchMediaResult>, String> {
        let encoded_id: String = url::form_urlencoded::byte_serialize(imdb_id.as_bytes()).collect();
        let url = format!("https://api.radarr.video/v1/movie/imdb/{encoded_id}");
        let bytes = self.get_bytes_with_retry(&url).await?;
        let json_val: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if let Some(arr) = json_val.as_array() {
            Ok(arr.iter().find_map(Self::parse_radarr_movie_item))
        } else {
            Ok(Self::parse_radarr_movie_item(&json_val))
        }
    }

    /// Proveedor de respaldo independiente de Cloudflare mediante la API pública de sugerencias de IMDb.
    async fn search_imdb_suggestions(
        &self,
        query: &str,
        want_movie: bool,
        year_hint: Option<u32>,
    ) -> Result<Vec<SearchMediaResult>, String> {
        let encoded_q: String = url::form_urlencoded::byte_serialize(query.trim().as_bytes())
            .collect::<String>()
            .replace('+', "%20");
        let url = format!("https://v3.sg.media-imdb.com/suggestion/x/{encoded_q}.json");
        let resp = tokio::time::timeout(
            Duration::from_secs(IMDB_FALLBACK_TIMEOUT_SECS),
            self.client.get(&url).send(),
        )
        .await
        .map_err(|_| "Timeout consultando el respaldo de IMDb".to_string())?
        .map_err(|e| e.to_string())?;

        if !resp.status().is_success() {
            return Err(format!(
                "IMDb fallback failed with status: {}",
                resp.status()
            ));
        }
        let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
        let val: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        Ok(crate::services::media_search_query::parse_imdb_suggestions(
            &val, want_movie, year_hint,
        ))
    }

    /// Busca películas a través del proxy de Radarr/TMDB con soporte para IDs/URLs y respaldo IMDb.
    pub async fn search_movies(&self, query: &str) -> Result<Vec<SearchMediaResult>, String> {
        use crate::services::media_search_query::{
            parse_media_query, sort_results_by_year_hint, ParsedMediaQuery,
        };

        let (clean_q, year_hint) = match parse_media_query(query) {
            ParsedMediaQuery::TmdbMovie(tid) => return self.get_movie(tid).await.map(|m| vec![m]),
            ParsedMediaQuery::ImdbId(imdb) => match self.get_movie_by_imdb(&imdb).await {
                Ok(Some(movie)) => return Ok(vec![movie]),
                Ok(None) => {
                    tracing::warn!(
                        imdb_id = %imdb,
                        "api.radarr.video no devolvió resultados para el IMDb ID; usando respaldo IMDb"
                    );
                    return self.search_imdb_suggestions(&imdb, true, None).await;
                }
                Err(radarr_err) => {
                    tracing::warn!(
                        imdb_id = %imdb,
                        error = %radarr_err,
                        "Fallo consultando api.radarr.video por IMDb ID; usando respaldo IMDb"
                    );
                    return self
                        .search_imdb_suggestions(&imdb, true, None)
                        .await
                        .map_err(|fb_err| format!("{radarr_err} (respaldo IMDb: {fb_err})"));
                }
            },
            ParsedMediaQuery::Text {
                query, year_hint, ..
            } => (query, year_hint),
        };

        let encoded_q: String = url::form_urlencoded::byte_serialize(clean_q.as_bytes()).collect();
        let url = format!("https://api.radarr.video/v1/search?q={encoded_q}");
        let radarr_res = match self.get_bytes_with_retry(&url).await {
            Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
                Ok(json_val) => {
                    let mut results: Vec<SearchMediaResult> = json_val
                        .as_array()
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Self::parse_radarr_movie_item)
                                .collect()
                        })
                        .unwrap_or_default();
                    sort_results_by_year_hint(&mut results, year_hint);
                    Ok(results)
                }
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(e),
        };

        match radarr_res {
            Ok(results) if !results.is_empty() => Ok(results),
            Ok(_) => {
                tracing::warn!(
                    query = %clean_q,
                    "api.radarr.video devolvió 0 resultados; consultando respaldo IMDb"
                );
                self.search_imdb_suggestions(&clean_q, true, year_hint)
                    .await
                    .or_else(|fb_err| {
                        tracing::warn!(
                            query = %clean_q,
                            error = %fb_err,
                            "Fallo en el respaldo IMDb tras búsqueda vacía en Radarr"
                        );
                        Ok(Vec::new())
                    })
            }
            Err(radarr_err) => {
                tracing::warn!(
                    query = %clean_q,
                    error = %radarr_err,
                    "Fallo consultando api.radarr.video; intentando respaldo IMDb"
                );
                match self
                    .search_imdb_suggestions(&clean_q, true, year_hint)
                    .await
                {
                    Ok(fb_results) if !fb_results.is_empty() => Ok(fb_results),
                    Ok(_) => Err(format!("api.radarr.video: {radarr_err}")),
                    Err(fb_err) => Err(format!(
                        "api.radarr.video: {radarr_err}; respaldo IMDb: {fb_err}"
                    )),
                }
            }
        }
    }

    /// Busca series de TV mediante Skyhook de Sonarr con soporte para URLs y respaldo IMDb.
    pub async fn search_shows(&self, query: &str) -> Result<Vec<SearchMediaResult>, String> {
        use crate::services::media_search_query::{
            parse_media_query, sort_results_by_year_hint, ParsedMediaQuery,
        };

        let (clean_q, year_hint) = match parse_media_query(query) {
            ParsedMediaQuery::ImdbId(imdb) => (imdb, None),
            ParsedMediaQuery::TmdbMovie(tid) => (tid.to_string(), None),
            ParsedMediaQuery::Text {
                query, year_hint, ..
            } => (query, year_hint),
        };

        let encoded_q: String = url::form_urlencoded::byte_serialize(clean_q.as_bytes()).collect();
        let url = format!("https://skyhook.sonarr.tv/v1/tvdb/search/en/?term={encoded_q}");
        let skyhook_res = match self.get_bytes_with_retry(&url).await {
            Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
                Ok(json_val) => {
                    let mut results = Vec::new();
                    if let Some(arr) = json_val.as_array() {
                        for item in arr {
                            let tvdb_id = item["tvdbId"].as_u64();
                            let tmdb_id = item["tmdbId"].as_u64();
                            let imdb_id = item["imdbId"].as_str().map(String::from);
                            let raw_title = item["title"].as_str().unwrap_or("");
                            let title =
                                crate::services::scorer::strip_trailing_year_suffix(raw_title)
                                    .to_string();
                            let release_date = normalize_iso_date(item["firstAired"].as_str());
                            let release_status = item["status"]
                                .as_str()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(String::from);
                            let year = release_date
                                .as_deref()
                                .and_then(|d| d.get(0..4))
                                .and_then(|y| y.parse::<u32>().ok());
                            let overview = item["overview"].as_str().map(String::from);
                            let mut poster_url = None;
                            let mut backdrop_url = None;

                            if let Some(images) = item["images"].as_array() {
                                for img in images {
                                    let ctype = img["coverType"].as_str().unwrap_or("");
                                    let u = img["url"].as_str().map(String::from);
                                    if ctype == "Poster" && poster_url.is_none() {
                                        poster_url = u;
                                    } else if ctype == "Fanart" && backdrop_url.is_none() {
                                        backdrop_url = u;
                                    }
                                }
                            }

                            let rating = item["rating"]["value"]
                                .as_str()
                                .and_then(|v| v.parse::<f64>().ok());

                            if !title.is_empty() {
                                results.push(SearchMediaResult {
                                    id: tvdb_id
                                        .map(|n| n.to_string())
                                        .unwrap_or_else(|| title.clone()),
                                    tmdb_id,
                                    tvdb_id,
                                    imdb_id,
                                    media_type: "tv".to_string(),
                                    title,
                                    original_title: None,
                                    year,
                                    overview,
                                    poster_url,
                                    backdrop_url,
                                    rating,
                                    release_date,
                                    digital_release_date: None,
                                    release_status,
                                });
                            }
                        }
                    }
                    sort_results_by_year_hint(&mut results, year_hint);
                    Ok(results)
                }
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(e),
        };

        match skyhook_res {
            Ok(results) if !results.is_empty() => Ok(results),
            Ok(_) => {
                tracing::warn!(
                    query = %clean_q,
                    "skyhook.sonarr.tv devolvió 0 resultados; consultando respaldo IMDb"
                );
                self.search_imdb_suggestions(&clean_q, false, year_hint)
                    .await
                    .or_else(|fb_err| {
                        tracing::warn!(
                            query = %clean_q,
                            error = %fb_err,
                            "Fallo en el respaldo IMDb tras búsqueda vacía en Skyhook"
                        );
                        Ok(Vec::new())
                    })
            }
            Err(skyhook_err) => {
                tracing::warn!(
                    query = %clean_q,
                    error = %skyhook_err,
                    "Fallo consultando skyhook.sonarr.tv; intentando respaldo IMDb"
                );
                match self
                    .search_imdb_suggestions(&clean_q, false, year_hint)
                    .await
                {
                    Ok(fb_results) if !fb_results.is_empty() => Ok(fb_results),
                    Ok(_) => Err(format!("skyhook.sonarr.tv: {skyhook_err}")),
                    Err(fb_err) => Err(format!(
                        "skyhook.sonarr.tv: {skyhook_err}; respaldo IMDb: {fb_err}"
                    )),
                }
            }
        }
    }

    /// Obtiene metadatos e imágenes completas de películas por ID de TMDB a través del proxy de la API de Radarr
    pub async fn get_movie(&self, tmdb_id: u64) -> Result<SearchMediaResult, String> {
        let url = format!("https://api.radarr.video/v1/movie/{tmdb_id}");
        let resp = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("Get movie failed with status: {}", resp.status()));
        }
        let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
        let item: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;

        let (es_title, es_overview) = Self::extract_spanish_translation(&item);
        let default_title = item["Title"].as_str().unwrap_or("").to_string();
        let title = es_title.unwrap_or_else(|| default_title.clone());
        let original_title = item["OriginalTitle"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| {
                if !default_title.is_empty() && !default_title.eq_ignore_ascii_case(&title) {
                    Some(default_title)
                } else {
                    None
                }
            });
        let year = item["Year"].as_u64().filter(|&y| y > 0).map(|y| y as u32);
        let (release_date, digital_release_date, release_status) =
            extract_radarr_release_info(&item);
        let raw_overview = es_overview.or_else(|| item["Overview"].as_str().map(String::from));
        let overview = self
            .ensure_spanish_overview(&format!("movie:{tmdb_id}"), raw_overview)
            .await;
        let imdb_id = item["ImdbId"].as_str().map(String::from);
        let mut poster_url = None;
        let mut backdrop_url = None;

        if let Some(images) = item["Images"].as_array() {
            for img in images {
                let ctype = img["CoverType"].as_str().unwrap_or("");
                let u = img["Url"].as_str().map(String::from);
                if ctype == "Poster" && poster_url.is_none() {
                    poster_url = u;
                } else if (ctype == "Fanart" || ctype == "Backdrop") && backdrop_url.is_none() {
                    backdrop_url = u;
                }
            }
        }
        let rating = item["MovieRatings"]["Tmdb"]["Value"].as_f64();

        Ok(SearchMediaResult {
            id: tmdb_id.to_string(),
            tmdb_id: Some(tmdb_id),
            tvdb_id: None,
            imdb_id,
            media_type: "movie".to_string(),
            title,
            original_title,
            year,
            overview,
            poster_url,
            backdrop_url,
            rating,
            release_date,
            digital_release_date,
            release_status,
        })
    }

    /// Consulta TVMaze como respaldo cuando Skyhook/TVDB no aporta fecha de estreno o estado de emisión.
    async fn get_show_release_from_tvmaze(&self, tvdb_id: u64) -> (Option<String>, Option<String>) {
        let lookup_url = format!("https://api.tvmaze.com/lookup/shows?thetvdb={tvdb_id}");
        let Ok(resp) = self.client.get(&lookup_url).send().await else {
            return (None, None);
        };
        if !resp.status().is_success() {
            return (None, None);
        }
        let Ok(bytes) = resp.bytes().await else {
            return (None, None);
        };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return (None, None);
        };
        let premiered = normalize_iso_date(val["premiered"].as_str());
        let status = val["status"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        (premiered, status)
    }

    fn parse_skyhook_episodes(
        json_val: &serde_json::Value,
    ) -> Vec<(u32, u32, String, Option<String>)> {
        let mut episodes = Vec::new();
        if let Some(eps) = json_val["episodes"].as_array() {
            for ep in eps {
                let season = ep["seasonNumber"].as_u64().unwrap_or(0) as u32;
                let episode = ep["episodeNumber"].as_u64().unwrap_or(0) as u32;
                if season == 0 {
                    // Omitir especiales por defecto
                    continue;
                }
                let title = ep["title"].as_str().unwrap_or("").to_string();
                let air_date = normalize_iso_date(ep["airDate"].as_str());
                episodes.push((season, episode, title, air_date));
            }
        }
        episodes
    }

    /// Obtiene metadatos de serie (con respaldo TVMaze para fecha/estado) y su lista de episodios en una sola llamada a Skyhook.
    pub async fn get_show_with_episodes(
        &self,
        tvdb_id: u64,
    ) -> Result<(SearchMediaResult, Vec<(u32, u32, String, Option<String>)>), String> {
        let url = format!("https://skyhook.sonarr.tv/v1/tvdb/shows/en/{tvdb_id}");
        let resp = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("Get show failed with status: {}", resp.status()));
        }
        let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
        let item: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;

        let episodes = Self::parse_skyhook_episodes(&item);
        let tmdb_id = item["tmdbId"].as_u64();
        let imdb_id = item["imdbId"].as_str().map(String::from);
        let raw_title = item["title"].as_str().unwrap_or("");
        let title = crate::services::scorer::strip_trailing_year_suffix(raw_title).to_string();

        let mut release_date = normalize_iso_date(item["firstAired"].as_str());
        if release_date.is_none() {
            release_date = episodes
                .iter()
                .filter_map(|(_, _, _, d)| d.as_ref())
                .min()
                .cloned();
        }
        let mut release_status = item["status"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);

        if release_date.is_none() || release_status.is_none() {
            let (maze_premiered, maze_status) = self.get_show_release_from_tvmaze(tvdb_id).await;
            if release_date.is_none() {
                release_date = maze_premiered;
            }
            if release_status.is_none() {
                release_status = maze_status;
            }
        }

        let year = release_date
            .as_deref()
            .and_then(|d| d.get(0..4))
            .and_then(|y| y.parse::<u32>().ok())
            .or_else(|| item["year"].as_u64().filter(|&y| y > 0).map(|y| y as u32));

        let raw_overview = item["overview"].as_str().map(String::from);
        let overview = self
            .ensure_spanish_overview(&format!("tv:{tvdb_id}"), raw_overview)
            .await;
        let mut poster_url = None;
        let mut backdrop_url = None;

        if let Some(images) = item["images"].as_array() {
            for img in images {
                let ctype = img["coverType"].as_str().unwrap_or("");
                let u = img["url"].as_str().map(String::from);
                if ctype == "Poster" && poster_url.is_none() {
                    poster_url = u;
                } else if ctype == "Fanart" && backdrop_url.is_none() {
                    backdrop_url = u;
                }
            }
        }
        let rating = item["rating"]["value"]
            .as_str()
            .and_then(|v| v.parse::<f64>().ok());

        let result = SearchMediaResult {
            id: tvdb_id.to_string(),
            tmdb_id,
            tvdb_id: Some(tvdb_id),
            imdb_id,
            media_type: "tv".to_string(),
            title,
            original_title: None,
            year,
            overview,
            poster_url,
            backdrop_url,
            rating,
            release_date,
            digital_release_date: None,
            release_status,
        };

        Ok((result, episodes))
    }

    /// Obtiene metadatos e imágenes completas de series de TV por ID de TVDB a través de Skyhook de Sonarr
    pub async fn get_show(&self, tvdb_id: u64) -> Result<SearchMediaResult, String> {
        let (res, _) = self.get_show_with_episodes(tvdb_id).await?;
        Ok(res)
    }

    /// Obtiene detalles de una serie incluyendo todos los episodios (temporada, episodio, título, fecha de emisión)
    pub async fn get_show_episodes(
        &self,
        tvdb_id: u64,
    ) -> Result<Vec<(u32, u32, String, Option<String>)>, String> {
        let (_, episodes) = self.get_show_with_episodes(tvdb_id).await?;
        Ok(episodes)
    }

    /// Obtiene detalles enriquecidos (director, creadores, reparto con fotos, valoraciones,
    /// géneros, estudio/cadena, tráiler y miniaturas de episodios) con almacenamiento en caché.
    pub async fn get_extended_details(&self, item: &MediaItem) -> MediaExtendedDetails {
        if let Some(cached) = self.details_cache.read().await.get(&item.id).cloned() {
            return cached;
        }

        let mut details = if item.media_type == "tv" {
            self.fetch_show_extended_details(item).await
        } else {
            self.fetch_movie_extended_details(item).await
        };

        if let Some(es_trailer) = crate::services::spanish_trailer::resolve_spanish_youtube_trailer(
            &self.client,
            item.media_type == "tv",
            details.tmdb_id,
            &item.title,
            item.year,
        )
        .await
        {
            details.trailer_youtube_id = Some(es_trailer);
        }

        // Solo cachear respuestas con metadatos enriquecidos para que un timeout o caída
        // temporal del proveedor no deje la ficha vacía hasta reiniciar el daemon.
        if has_extended_details_metadata(&details) {
            let mut cache = self.details_cache.write().await;
            bounded_cache_insert(&mut cache, item.id.clone(), details.clone());
        }
        details
    }

    async fn fetch_movie_extended_details(&self, item: &MediaItem) -> MediaExtendedDetails {
        let mut details = MediaExtendedDetails {
            tmdb_id: item.tmdb_id,
            tvdb_id: item.tvdb_id,
            imdb_id: item.imdb_id.clone(),
            backdrop_url: item.backdrop_path.clone(),
            poster_url: item.poster_path.clone(),
            ..Default::default()
        };

        let mut tmdb_id = item.tmdb_id;
        if tmdb_id.is_none() {
            if let Ok(results) = self.search_movies(&item.title).await {
                if let Some(best) = results
                    .iter()
                    .find(|r| item.year.is_none() || r.year == item.year)
                    .or_else(|| results.first())
                {
                    tmdb_id = best.tmdb_id;
                    if details.imdb_id.is_none() {
                        details.imdb_id = best.imdb_id.clone();
                    }
                }
            }
        }

        if let Some(tid) = tmdb_id {
            details.tmdb_id = Some(tid);
            // Si el usuario ha configurado una API key de TMDB v3, es la fuente más completa y rápida.
            if let Some(api_key) = self.get_tmdb_api_key().await {
                if self
                    .try_populate_movie_details_tmdb(tid, &api_key, &mut details)
                    .await
                {
                    if details.cast.iter().any(|c| c.photo_url.is_none())
                        || details.directors.iter().any(|d| d.photo_url.is_none())
                    {
                        self.enrich_missing_photos(&mut details).await;
                    }
                    return details;
                }
            }
            if self.try_populate_movie_details_radarr(tid, &mut details).await {
                self.enrich_missing_photos(&mut details).await;
                return details;
            }
        }

        // Respaldo independiente de api.radarr.video mediante Cinemeta usando el IMDb ID.
        if details.imdb_id.is_none() {
            if let Ok(results) = self
                .search_imdb_suggestions(&item.title, true, item.year)
                .await
            {
                if let Some(best) = results
                    .iter()
                    .find(|r| item.year.is_none() || r.year == item.year)
                    .or_else(|| results.first())
                {
                    details.imdb_id = best.imdb_id.clone();
                }
            }
        }

        if let Some(imdb_id) = details.imdb_id.clone() {
            if let Some(raw_overview) = self
                .try_populate_movie_details_cinemeta(&imdb_id, &mut details)
                .await
            {
                if details.spanish_overview.is_none() {
                    details.spanish_overview = self
                        .ensure_spanish_overview(&format!("movie:{imdb_id}"), Some(raw_overview))
                        .await;
                }
            }
        }

        self.enrich_missing_photos(&mut details).await;
        details
    }

    /// Consulta la API v3 de TMDB usando la clave opcional configurada por el usuario.
    async fn try_populate_movie_details_tmdb(
        &self,
        tid: u64,
        api_key: &str,
        details: &mut MediaExtendedDetails,
    ) -> bool {
        let encoded_key: String = url::form_urlencoded::byte_serialize(api_key.as_bytes()).collect();
        let url = format!(
            "{TMDB_API_BASE_URL}/movie/{tid}?api_key={encoded_key}&language=es-ES&append_to_response=credits,videos,release_dates"
        );
        let Ok(Ok(resp)) = tokio::time::timeout(
            Duration::from_secs(TMDB_MOVIE_DETAILS_TIMEOUT_SECS),
            self.client.get(&url).send(),
        )
        .await
        else {
            tracing::debug!(
                tmdb_id = tid,
                "TMDB v3 no respondió a tiempo para detalles de película; se probará respaldo"
            );
            return false;
        };
        if !resp.status().is_success() {
            tracing::debug!(
                tmdb_id = tid,
                status = %resp.status(),
                "TMDB v3 devolvió error HTTP para detalles de película; se probará respaldo"
            );
            return false;
        }
        let Ok(bytes) = resp.bytes().await else {
            return false;
        };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return false;
        };
        parse_tmdb_movie_details(&val, details);
        has_extended_details_metadata(details)
    }

    /// Intenta obtener los detalles extendidos de una película desde `api.radarr.video`
    /// con un tiempo de espera acotado para permitir conmutar rápidamente al respaldo.
    async fn try_populate_movie_details_radarr(
        &self,
        tid: u64,
        details: &mut MediaExtendedDetails,
    ) -> bool {
        let url = format!("https://api.radarr.video/v1/movie/{tid}");
        let Ok(Ok(resp)) = tokio::time::timeout(
            Duration::from_secs(RADARR_MOVIE_DETAILS_TIMEOUT_SECS),
            self.client.get(&url).send(),
        )
        .await
        else {
            tracing::debug!(
                tmdb_id = tid,
                "api.radarr.video no respondió a tiempo para detalles de película; se usará respaldo"
            );
            return false;
        };
        if !resp.status().is_success() {
            tracing::debug!(
                tmdb_id = tid,
                status = %resp.status(),
                "api.radarr.video devolvió estado no exitoso para detalles de película; se usará respaldo"
            );
            return false;
        }
        let Ok(bytes) = resp.bytes().await else {
            return false;
        };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return false;
        };

        if details.imdb_id.is_none() {
            details.imdb_id = val["ImdbId"].as_str().map(String::from);
        }
        details.runtime_mins = val["Runtime"].as_u64().map(|v| v as u32);
        details.studio_or_network = val["Studio"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from);
        details.trailer_youtube_id = val["YoutubeTrailerId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from);
        details.original_language = val["OriginalLanguage"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from);
        let (rel_date, dig_date, rel_status) = extract_radarr_release_info(&val);
        details.release_date = rel_date;
        details.digital_release_date = dig_date;
        details.release_status = rel_status;

        // Extraer títulos alternativos y traducciones oficiales solo en español o inglés
        if let Some(translations) = val["Translations"].as_array() {
            for t in translations {
                if !is_allowed_alt_title_locale(t) {
                    continue;
                }
                if let Some(t_title) = t["Title"].as_str().map(str::trim).filter(|s| !s.is_empty())
                {
                    if !details
                        .alternative_titles
                        .iter()
                        .any(|existing| existing.eq_ignore_ascii_case(t_title))
                    {
                        details.alternative_titles.push(t_title.to_string());
                    }
                }
            }
        }
        if let Some(alts) = val["AlternativeTitles"].as_array() {
            for a in alts {
                if !is_allowed_alt_title_locale(a) {
                    continue;
                }
                if let Some(a_title) = a["Title"].as_str().map(str::trim).filter(|s| !s.is_empty())
                {
                    if !details
                        .alternative_titles
                        .iter()
                        .any(|existing| existing.eq_ignore_ascii_case(a_title))
                    {
                        details.alternative_titles.push(a_title.to_string());
                    }
                }
            }
        }

        let (es_title, es_overview) = Self::extract_spanish_translation(&val);
        details.spanish_title = es_title;
        let raw_overview = es_overview.or_else(|| val["Overview"].as_str().map(String::from));
        details.spanish_overview = self
            .ensure_spanish_overview(&format!("movie:{tid}"), raw_overview)
            .await;

        if let Some(genres) = val["Genres"].as_array() {
            details.genres = genres
                .iter()
                .filter_map(|g| g.as_str().map(translate_genre_to_spanish))
                .collect();
        }

        if let Some(certs) = val["Certifications"].as_array() {
            let preferred_countries = ["ES", "US", "GB", "FR", "MX"];
            for country in preferred_countries {
                if let Some(cert) = certs.iter().find_map(|c| {
                    if c["Country"].as_str() == Some(country) {
                        c["Certification"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(String::from)
                    } else {
                        None
                    }
                }) {
                    details.certification = Some(cert);
                    break;
                }
            }
        }

        if let Some(images) = val["Images"].as_array() {
            for img in images {
                let ctype = img["CoverType"].as_str().unwrap_or("");
                if let Some(u) = img["Url"].as_str() {
                    if ctype == "Poster" && details.poster_url.is_none() {
                        details.poster_url = Some(optimize_tmdb_image_url(u, "w500"));
                    } else if (ctype == "Fanart" || ctype == "Backdrop")
                        && details.backdrop_url.is_none()
                    {
                        details.backdrop_url = Some(optimize_tmdb_image_url(u, "w1280"));
                    }
                }
            }
        }

        details.ratings.tmdb = val["MovieRatings"]["Tmdb"]["Value"].as_f64();
        details.ratings.imdb = val["MovieRatings"]["Imdb"]["Value"].as_f64();
        details.ratings.rotten_tomatoes = val["MovieRatings"]["RottenTomatoes"]["Value"].as_f64();
        details.ratings.metacritic = val["MovieRatings"]["Metacritic"]["Value"].as_f64();

        if let Some(crew) = val["Credits"]["Crew"].as_array() {
            let mut seen_names = Vec::new();
            // Prioridad a directores, luego guionistas y compositores
            let role_priority = [
                ("Director", "Director", "directing"),
                ("Screenplay", "Guion", "writing"),
                ("Writer", "Guion", "writing"),
                ("Original Music Composer", "Música", "music"),
                ("Director of Photography", "Fotografía", "camera"),
            ];
            for (job_key, role_label, dept) in role_priority {
                for member in crew {
                    if details.directors.len() >= MAX_CREATIVE_CREDITS {
                        break;
                    }
                    if member["Job"].as_str() == Some(job_key) {
                        let name = member["Name"].as_str().unwrap_or("").trim().to_string();
                        if name.is_empty() || seen_names.contains(&name) {
                            continue;
                        }
                        let photo_url = extract_headshot_url(&member["Images"]);
                        seen_names.push(name.clone());
                        details.directors.push(CreditPerson {
                            name,
                            role: role_label.to_string(),
                            department: dept.to_string(),
                            photo_url,
                        });
                    }
                }
            }
        }

        if let Some(cast) = val["Credits"]["Cast"].as_array() {
            for actor in cast.iter().take(MAX_CAST_CREDITS) {
                let name = actor["Name"].as_str().unwrap_or("").trim().to_string();
                if name.is_empty() {
                    continue;
                }
                let character = actor["Character"].as_str().unwrap_or("").trim().to_string();
                let photo_url = extract_headshot_url(&actor["Images"]);
                details.cast.push(CreditPerson {
                    name,
                    role: character,
                    department: "acting".to_string(),
                    photo_url,
                });
            }
        }

        has_extended_details_metadata(details)
    }

    /// Consulta el respaldo público de Cinemeta para completar la ficha de una película por IMDb ID.
    /// Devuelve la sinopsis original (si está presente) para su posible traducción al español.
    async fn try_populate_movie_details_cinemeta(
        &self,
        imdb_id: &str,
        details: &mut MediaExtendedDetails,
    ) -> Option<String> {
        let encoded_id: String = url::form_urlencoded::byte_serialize(imdb_id.as_bytes()).collect();
        let url = format!("{CINEMETA_MOVIE_META_BASE_URL}/{encoded_id}.json");
        let Ok(Ok(resp)) = tokio::time::timeout(
            Duration::from_secs(CINEMETA_MOVIE_DETAILS_TIMEOUT_SECS),
            self.client.get(&url).send(),
        )
        .await
        else {
            tracing::debug!(
                imdb_id = %imdb_id,
                "Respaldo Cinemeta no respondió a tiempo para detalles de película"
            );
            return None;
        };
        if !resp.status().is_success() {
            return None;
        }
        let Ok(bytes) = resp.bytes().await else {
            return None;
        };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return None;
        };
        parse_cinemeta_movie_details(&val, details)
    }

    async fn fetch_show_extended_details(&self, item: &MediaItem) -> MediaExtendedDetails {
        let mut details = MediaExtendedDetails {
            tmdb_id: item.tmdb_id,
            tvdb_id: item.tvdb_id,
            imdb_id: item.imdb_id.clone(),
            backdrop_url: item.backdrop_path.clone(),
            poster_url: item.poster_path.clone(),
            ..Default::default()
        };

        let mut tvdb_id = item.tvdb_id;
        if tvdb_id.is_none() {
            if let Ok(results) = self.search_shows(&item.title).await {
                if let Some(best) = results
                    .iter()
                    .find(|r| item.year.is_none() || r.year == item.year)
                    .or_else(|| results.first())
                {
                    tvdb_id = best.tvdb_id;
                }
            }
        }

        let Some(tvid) = tvdb_id else {
            return details;
        };
        details.tvdb_id = Some(tvid);

        let url = format!("https://skyhook.sonarr.tv/v1/tvdb/shows/en/{tvid}");
        let Ok(resp) = self.client.get(&url).send().await else {
            return details;
        };
        if !resp.status().is_success() {
            return details;
        }
        let Ok(bytes) = resp.bytes().await else {
            return details;
        };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return details;
        };

        if details.tmdb_id.is_none() {
            details.tmdb_id = val["tmdbId"].as_u64();
        }
        if details.imdb_id.is_none() {
            details.imdb_id = val["imdbId"].as_str().map(String::from);
        }
        details.runtime_mins = val["runtime"].as_u64().map(|v| v as u32);
        details.studio_or_network = val["network"]
            .as_str()
            .or_else(|| val["originalNetwork"].as_str())
            .filter(|s| !s.is_empty())
            .map(String::from);
        details.certification = val["contentRating"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from);
        details.show_status = val["status"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from);
        details.original_language = val["originalLanguage"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from);

        for key in ["aliases", "alternativeTitles", "translations"] {
            if let Some(entries) = val[key].as_array() {
                for entry in entries {
                    if !is_allowed_alt_title_locale(entry) {
                        continue;
                    }
                    if let Some(alt_title) = entry["title"]
                        .as_str()
                        .or_else(|| entry["name"].as_str())
                        .or_else(|| entry.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        if !details
                            .alternative_titles
                            .iter()
                            .any(|existing| existing.eq_ignore_ascii_case(alt_title))
                        {
                            details.alternative_titles.push(alt_title.to_string());
                        }
                    }
                }
            }
        }

        details.ratings.tmdb = val["rating"]["value"]
            .as_str()
            .and_then(|v| v.parse::<f64>().ok())
            .or_else(|| val["rating"]["value"].as_f64());

        details.spanish_overview = self
            .ensure_spanish_overview(
                &format!("tv:{tvid}"),
                val["overview"].as_str().map(String::from),
            )
            .await;

        if let Some(genres) = val["genres"].as_array() {
            let raw_genres: Vec<&str> = genres.iter().filter_map(|g| g.as_str()).collect();
            let has_anime_genre = raw_genres.iter().any(|g| g.eq_ignore_ascii_case("anime"));
            let has_animation_genre = raw_genres.iter().any(|g| {
                g.eq_ignore_ascii_case("animation") || g.eq_ignore_ascii_case("animación")
            });
            let is_japanese = details.original_language.as_deref().is_some_and(|l| {
                matches!(l.to_ascii_lowercase().as_str(), "jpn" | "ja" | "japanese")
            });
            details.is_anime = has_anime_genre || (has_animation_genre && is_japanese);
            details.genres = raw_genres
                .into_iter()
                .map(translate_genre_to_spanish)
                .collect();
        }

        if details.is_anime {
            if let Some(anilist_id) = val["aniListIds"]
                .as_array()
                .and_then(|arr| arr.first())
                .and_then(|v| v.as_u64())
            {
                let prioritized = self
                    .fetch_anilist_alternative_titles(anilist_id, &item.title)
                    .await;
                if !prioritized.is_empty() {
                    let existing = std::mem::take(&mut details.alternative_titles);
                    for title in prioritized.into_iter().chain(existing) {
                        if !details
                            .alternative_titles
                            .iter()
                            .any(|cur| cur.eq_ignore_ascii_case(&title))
                        {
                            details.alternative_titles.push(title);
                        }
                    }
                }
            }
        }

        if let Some(images) = val["images"].as_array() {
            for img in images {
                let ctype = img["coverType"].as_str().unwrap_or("");
                if let Some(u) = img["url"].as_str() {
                    if ctype == "Poster" && details.poster_url.is_none() {
                        details.poster_url = Some(u.to_string());
                    } else if ctype == "Fanart" && details.backdrop_url.is_none() {
                        details.backdrop_url = Some(u.to_string());
                    }
                }
            }
        }

        // Extraer pósters específicos por temporada cuando Skyhook los proporciona
        if let Some(seasons) = val["seasons"].as_array() {
            for season_obj in seasons {
                let season_num = season_obj["seasonNumber"].as_u64().unwrap_or(0) as u32;
                if season_num == 0 {
                    continue;
                }
                if let Some(s_images) = season_obj["images"].as_array() {
                    for img in s_images {
                        let ctype = img["coverType"].as_str().unwrap_or("");
                        if ctype.eq_ignore_ascii_case("Poster") {
                            if let Some(u) = img["url"].as_str().filter(|s| !s.is_empty()) {
                                details.season_posters.insert(season_num, u.to_string());
                                break;
                            }
                        }
                    }
                }
            }
        }

        if let Some(actors) = val["actors"].as_array() {
            let mut seen_actors = Vec::new();
            for actor in actors {
                if details.cast.len() >= MAX_CAST_CREDITS {
                    break;
                }
                let name = actor["name"].as_str().unwrap_or("").trim().to_string();
                if name.is_empty() || seen_actors.contains(&name) {
                    continue;
                }
                seen_actors.push(name.clone());
                let character = actor["character"].as_str().unwrap_or("").trim().to_string();
                let photo_url = actor["image"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                details.cast.push(CreditPerson {
                    name,
                    role: character,
                    department: "acting".to_string(),
                    photo_url,
                });
            }
        }

        if let Some(eps) = val["episodes"].as_array() {
            for ep in eps {
                let season = ep["seasonNumber"].as_u64().unwrap_or(0) as u32;
                let episode = ep["episodeNumber"].as_u64().unwrap_or(0) as u32;
                if season == 0 {
                    continue;
                }
                let key = format!("S{season:02}E{episode:02}");
                details.episode_meta.insert(
                    key,
                    EpisodeRichMeta {
                        season_number: season,
                        episode_number: episode,
                        title: ep["title"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(String::from),
                        overview: ep["overview"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(String::from),
                        image_url: ep["image"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(String::from),
                        runtime_mins: ep["runtime"].as_u64().map(|r| r as u32),
                        air_date: ep["airDate"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(String::from),
                        absolute_episode_number: ep["absoluteEpisodeNumber"]
                            .as_u64()
                            .filter(|&n| n > 0)
                            .map(|n| n as u32),
                    },
                );
            }
        }

        // Traducir al español las sinopsis de episodios que sigan en inglés
        self.translate_episode_overviews_in_place(tvid, &mut details.episode_meta)
            .await;

        // Recuperación de creadores / showrunners a través de TVMaze
        let tvmaze_id = val["tvMazeId"].as_u64();
        self.populate_tvmaze_crew_and_cast(tvid, tvmaze_id, &mut details)
            .await;

        self.enrich_missing_photos(&mut details).await;
        details
    }

    async fn populate_tvmaze_crew_and_cast(
        &self,
        tvdb_id: u64,
        known_tvmaze_id: Option<u64>,
        details: &mut MediaExtendedDetails,
    ) {
        let mut tvmaze_id = known_tvmaze_id;
        if tvmaze_id.is_none() {
            let lookup_url = format!("https://api.tvmaze.com/lookup/shows?thetvdb={tvdb_id}");
            if let Ok(resp) = self.client.get(&lookup_url).send().await {
                if resp.status().is_success() {
                    if let Ok(bytes) = resp.bytes().await {
                        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                            tvmaze_id = v["id"].as_u64();
                        }
                    }
                }
            }
        }

        let Some(maze_id) = tvmaze_id else {
            return;
        };

        let crew_url = format!("https://api.tvmaze.com/shows/{maze_id}/crew");
        if let Ok(resp) = self.client.get(&crew_url).send().await {
            if resp.status().is_success() {
                if let Ok(bytes) = resp.bytes().await {
                    if let Ok(arr) = serde_json::from_slice::<Vec<serde_json::Value>>(&bytes) {
                        let mut seen = Vec::new();
                        let role_map = [
                            ("Creator", "Creador"),
                            ("Developer", "Creador"),
                            ("Showrunner", "Showrunner"),
                            ("Executive Producer", "Prod. Ejecutivo"),
                            ("Co-Executive Producer", "Co-Prod. Ejecutivo"),
                        ];
                        for (raw_type, label) in role_map {
                            for entry in &arr {
                                if details.directors.len() >= MAX_CREATIVE_CREDITS {
                                    break;
                                }
                                if entry["type"].as_str() == Some(raw_type) {
                                    let name = entry["person"]["name"]
                                        .as_str()
                                        .unwrap_or("")
                                        .trim()
                                        .to_string();
                                    if name.is_empty() || seen.contains(&name) {
                                        continue;
                                    }
                                    seen.push(name.clone());
                                    let photo_url = entry["person"]["image"]["medium"]
                                        .as_str()
                                        .or_else(|| entry["person"]["image"]["original"].as_str())
                                        .map(String::from);
                                    details.directors.push(CreditPerson {
                                        name,
                                        role: label.to_string(),
                                        department: "directing".to_string(),
                                        photo_url,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    async fn enrich_missing_photos(&self, details: &mut MediaExtendedDetails) {
        // Priorizar director principal y reparto protagonista antes que el resto del equipo
        // para que los actores nunca queden fuera por culpa del límite de consultas.
        let mut names_to_lookup: Vec<String> = Vec::new();
        let prioritized_iter = details
            .directors
            .iter()
            .filter(|d| d.department == "directing")
            .chain(details.cast.iter())
            .chain(details.directors.iter());
        for person in prioritized_iter {
            if person.photo_url.is_some() || names_to_lookup.contains(&person.name) {
                continue;
            }
            names_to_lookup.push(person.name.clone());
            if names_to_lookup.len() >= MAX_PHOTO_FALLBACK_LOOKUPS {
                break;
            }
        }
        if names_to_lookup.is_empty() {
            return;
        }
        let futs = names_to_lookup
            .iter()
            .map(|name| self.resolve_person_photo(name));
        let Ok(resolved) = tokio::time::timeout(
            PHOTO_ENRICH_TOTAL_TIMEOUT,
            futures_util::future::join_all(futs),
        )
        .await
        else {
            return;
        };
        let mut map: HashMap<String, Option<String>> = HashMap::new();
        for (name, url_opt) in names_to_lookup.into_iter().zip(resolved) {
            map.insert(name, url_opt);
        }
        for person in details.directors.iter_mut().chain(details.cast.iter_mut()) {
            if person.photo_url.is_none() {
                if let Some(Some(url)) = map.get(&person.name) {
                    person.photo_url = Some(url.clone());
                }
            }
        }
    }

    /// Resuelve la fotografía de una persona priorizando IMDb Suggestions y usando Wikipedia
    /// (con resolución de desambiguaciones mediante MediaWiki Search) como respaldo.
    /// Solo almacena en caché aciertos positivos para no bloquear reintentos tras timeouts puntuales.
    async fn resolve_person_photo(&self, name: &str) -> Option<String> {
        if let Some(Some(cached)) = self.person_photo_cache.read().await.get(name).cloned() {
            return Some(cached);
        }

        let mut photo = self.fetch_person_photo_imdb(name).await;
        if photo.is_none() {
            photo = self.scrape_person_photo_wikipedia(name).await;
        }

        if let Some(ref url) = photo {
            let mut cache = self.person_photo_cache.write().await;
            bounded_cache_insert(&mut cache, name.to_string(), Some(url.clone()));
        }
        photo
    }

    /// Consulta la API pública de sugerencias de IMDb para obtener el retrato de una persona (`nm*`).
    async fn fetch_person_photo_imdb(&self, name: &str) -> Option<String> {
        let encoded_name: String =
            url::form_urlencoded::byte_serialize(name.trim().as_bytes()).collect();
        let url = format!("https://v3.sg.media-imdb.com/suggestion/x/{encoded_name}.json");
        let Ok(Ok(resp)) = tokio::time::timeout(
            Duration::from_secs(PERSON_PHOTO_IMDB_TIMEOUT_SECS),
            self.client.get(&url).send(),
        )
        .await
        else {
            return None;
        };
        if !resp.status().is_success() {
            return None;
        }
        let Ok(bytes) = resp.bytes().await else {
            return None;
        };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return None;
        };
        extract_imdb_person_photo_url(&val, name)
    }

    async fn fetch_wikipedia_summary_thumbnail(&self, title_slug: &str) -> (Option<String>, bool) {
        let encoded_slug: String =
            url::form_urlencoded::byte_serialize(title_slug.as_bytes()).collect();
        // Restablecer los guiones bajos intactos para la API REST de Wikipedia
        let encoded_slug = encoded_slug.replace("%5F", "_");
        let url = format!("https://en.wikipedia.org/api/rest_v1/page/summary/{encoded_slug}");

        let Ok(Ok(resp)) = tokio::time::timeout(
            Duration::from_secs(PHOTO_FALLBACK_TIMEOUT_SECS),
            self.client.get(&url).send(),
        )
        .await
        else {
            return (None, false);
        };
        if !resp.status().is_success() {
            return (None, false);
        }
        let Ok(bytes) = resp.bytes().await else {
            return (None, false);
        };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return (None, false);
        };
        let is_disambig = val["type"].as_str() == Some("disambiguation");
        let thumb = val["thumbnail"]["source"].as_str().map(String::from);
        (thumb, is_disambig)
    }

    async fn scrape_person_photo_wikipedia(&self, name: &str) -> Option<String> {
        let wiki_slug = name.trim().replace(' ', "_");
        let (thumb, is_disambig) = self.fetch_wikipedia_summary_thumbnail(&wiki_slug).await;
        if thumb.is_some() && !is_disambig {
            return thumb;
        }

        // Si cayó en desambiguación o no devolvió foto, buscar el artículo correcto en MediaWiki.
        let query = format!("{} (actor OR actress OR director OR writer)", name.trim());
        let encoded_q: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
        let search_url = format!(
            "https://en.wikipedia.org/w/api.php?action=query&list=search&srsearch={encoded_q}&srlimit=2&format=json"
        );
        let Ok(Ok(resp)) = tokio::time::timeout(
            Duration::from_secs(WIKIPEDIA_SEARCH_TIMEOUT_SECS),
            self.client.get(&search_url).send(),
        )
        .await
        else {
            return None;
        };
        if !resp.status().is_success() {
            return None;
        }
        let Ok(bytes) = resp.bytes().await else {
            return None;
        };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return None;
        };
        let first_title = val["query"]["search"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|item| item["title"].as_str())
            .map(|t| t.trim().replace(' ', "_"))?;
        if first_title.eq_ignore_ascii_case(&wiki_slug) {
            return None;
        }
        let (resolved_thumb, _) = self.fetch_wikipedia_summary_thumbnail(&first_title).await;
        resolved_thumb
    }

    /// Consulta la API GraphQL pública de AniList para obtener el título Romaji y los sinónimos en español
    /// de un anime identificado por su `anilist_id`. Falla de forma silenciosa ante timeouts o errores de red.
    async fn fetch_anilist_alternative_titles(
        &self,
        anilist_id: u64,
        primary_title: &str,
    ) -> Vec<String> {
        let payload = serde_json::json!({
            "query": "query ($id: Int) { Media(id: $id, type: ANIME) { title { romaji english } synonyms } }",
            "variables": { "id": anilist_id }
        });
        let req_fut = self
            .client
            .post(ANILIST_GRAPHQL_URL)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(payload.to_string())
            .send();
        let Ok(Ok(resp)) =
            tokio::time::timeout(Duration::from_secs(ANILIST_TIMEOUT_SECS), req_fut).await
        else {
            tracing::debug!(
                anilist_id,
                "No se pudo consultar AniList (timeout o error de red); se continúa sin títulos extra"
            );
            return Vec::new();
        };
        if !resp.status().is_success() {
            tracing::debug!(
                anilist_id,
                status = %resp.status(),
                "AniList devolvió estado HTTP no exitoso"
            );
            return Vec::new();
        }
        let Ok(bytes) = resp.bytes().await else {
            return Vec::new();
        };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return Vec::new();
        };
        extract_prioritized_anilist_titles(&val, primary_title)
    }
}

/// Comprueba si un título está escrito exclusivamente con caracteres latinos (ASCII o Latin-1/Latin Extended).
fn is_latin_title(title: &str) -> bool {
    !title.is_empty()
        && title
            .chars()
            .all(|c| c.is_ascii() || ('\u{00C0}'..='\u{024F}').contains(&c))
}

/// Puntúa un sinónimo latino para priorizar títulos en español de España frente a otros idiomas europeos.
fn score_spanish_synonym(title: &str) -> i32 {
    let lower = title.to_lowercase();
    if lower.contains('ñ') || lower.contains('¡') || lower.contains('¿') {
        return 10;
    }

    // Marcadores inequívocos de francés, alemán, italiano, portugués o polaco.
    if lower.contains("l'")
        || lower.contains("d'")
        || lower.contains("ção")
        || lower.contains("ões")
        || lower.chars().any(|c| {
            matches!(
                c,
                'ã' | 'õ'
                    | 'ł'
                    | 'ż'
                    | 'ź'
                    | 'ć'
                    | 'ś'
                    | 'ń'
                    | 'ę'
                    | 'ą'
                    | 'ä'
                    | 'ö'
                    | 'ü'
                    | 'ß'
            )
        })
    {
        return -100;
    }

    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();

    let foreign_markers = [
        "les", "des", "aux", "du", "une", "dans", "monde", "die", "der", "das", "und", "ein",
        "eine", "il", "lo", "gli", "della", "degli", "delle", "diários", "uma", "zapiski",
        "zielarki", "the", "of", "and",
    ];
    if words.iter().any(|w| foreign_markers.contains(w)) {
        return -100;
    }

    let spanish_markers = [
        "los",
        "las",
        "el",
        "la",
        "de",
        "del",
        "una",
        "un",
        "diarios",
        "diario",
        "cronicas",
        "crónicas",
        "aventuras",
        "leyenda",
        "mundo",
        "reino",
        "chica",
        "chico",
        "vida",
        "historia",
        "sobre",
        "con",
        "sin",
        "entre",
        "para",
        "por",
        "boticaria",
    ];
    let mut score = 0i32;
    for w in &words {
        if spanish_markers.contains(w) {
            score += 2;
        }
    }
    if lower
        .chars()
        .any(|c| matches!(c, 'á' | 'é' | 'í' | 'ó' | 'ú'))
    {
        score += 1;
    }
    score
}

/// Extrae y ordena títulos alternativos desde una respuesta JSON de AniList:
/// primero sinónimos en español, luego el título Romaji y por último el título inglés si difiere.
pub(crate) fn extract_prioritized_anilist_titles(
    val: &serde_json::Value,
    primary_title: &str,
) -> Vec<String> {
    let media = if val["data"]["Media"].is_object() {
        &val["data"]["Media"]
    } else {
        val
    };

    let mut spanish_candidates: Vec<(i32, String)> = Vec::new();
    if let Some(synonyms) = media["synonyms"].as_array() {
        for s in synonyms {
            let Some(raw) = s.as_str().map(str::trim).filter(|t| !t.is_empty()) else {
                continue;
            };
            if !is_latin_title(raw) || raw.eq_ignore_ascii_case(primary_title) {
                continue;
            }
            let sp_score = score_spanish_synonym(raw);
            if sp_score > 0 {
                spanish_candidates.push((sp_score, raw.to_string()));
            }
        }
    }
    spanish_candidates.sort_by_key(|a| std::cmp::Reverse(a.0));

    let mut out: Vec<String> = Vec::new();
    let mut push_unique = |cand: &str| {
        let trimmed = cand.trim();
        if trimmed.is_empty()
            || !is_latin_title(trimmed)
            || trimmed.eq_ignore_ascii_case(primary_title)
        {
            return;
        }
        if !out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(trimmed))
        {
            out.push(trimmed.to_string());
        }
    };

    for (_, sp) in spanish_candidates
        .into_iter()
        .take(MAX_SPANISH_SYNONYMS_FROM_ANILIST)
    {
        push_unique(&sp);
    }

    if let Some(romaji) = media["title"]["romaji"].as_str() {
        push_unique(romaji);
    }
    if let Some(english) = media["title"]["english"].as_str() {
        push_unique(english);
    }

    out
}

fn extract_headshot_url(images_val: &serde_json::Value) -> Option<String> {
    images_val.as_array().and_then(|arr| {
        arr.iter().find_map(|img| {
            img["Url"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|u| optimize_tmdb_image_url(u, "w300"))
        })
    })
}

fn optimize_tmdb_image_url(url: &str, size: &str) -> String {
    if url.contains("image.tmdb.org/t/p/original/") {
        url.replace(
            "image.tmdb.org/t/p/original/",
            &format!("image.tmdb.org/t/p/{size}/"),
        )
    } else {
        url.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluate_movie_availability_distinguishes_unreleased_and_released() {
        // Caso 1: Dune 3 con estreno futuro en cines
        let dune3 = evaluate_movie_availability(
            Some(2026),
            Some("2026-12-18"),
            None,
            Some("announced"),
            "2026-11-26",
        );
        assert!(!dune3.is_released);
        assert_eq!(dune3.recommended_status, "unreleased");
        assert_eq!(dune3.available_from.as_deref(), Some("2027-02-01"));

        // Caso 2: En cines, pero con fecha digital futura
        let in_cinemas = evaluate_movie_availability(
            Some(2026),
            Some("2026-11-10"),
            Some("2027-01-15"),
            Some("inCinemas"),
            "2026-11-26",
        );
        assert!(!in_cinemas.is_released);
        assert!(in_cinemas.is_in_cinemas_only);
        assert_eq!(in_cinemas.recommended_status, "unreleased");
        assert_eq!(in_cinemas.available_from.as_deref(), Some("2027-01-15"));

        // Caso 3: Sin fechas pero estado 'announced' o año futuro
        let announced =
            evaluate_movie_availability(Some(2027), None, None, Some("announced"), "2026-11-26");
        assert!(!announced.is_released);
        assert_eq!(announced.recommended_status, "unreleased");

        // Caso 4: Película ya estrenada en digital
        let released = evaluate_movie_availability(
            Some(2024),
            Some("2024-03-01"),
            Some("2024-04-16"),
            Some("released"),
            "2026-11-26",
        );
        assert!(released.is_released);
        assert_eq!(released.recommended_status, "wanted");
    }

    #[test]
    fn evaluate_series_availability_distinguishes_unreleased_tbd_and_released() {
        // Caso 1: Serie de 2027 sin episodios ni fecha exacta (por determinar)
        let vought =
            evaluate_series_availability(Some(2027), None, Some("upcoming"), &[], "2026-12-07");
        assert!(!vought.is_released);
        assert_eq!(vought.recommended_status, "unreleased");

        // Caso 2: Serie de 2027 sin estado ni episodios
        let wanted_man = evaluate_series_availability(Some(2027), None, None, &[], "2026-12-07");
        assert!(!wanted_man.is_released);
        assert_eq!(wanted_man.recommended_status, "unreleased");

        // Caso 3: Serie con fecha de estreno futura conocida
        let future_ep = evaluate_series_availability(
            Some(2027),
            Some("2027-04-10"),
            Some("upcoming"),
            &[Some("2027-04-10")],
            "2026-12-07",
        );
        assert!(!future_ep.is_released);
        assert_eq!(future_ep.recommended_status, "unreleased");
        assert_eq!(future_ep.available_from.as_deref(), Some("2027-04-10"));

        // Caso 4: Serie con al menos un episodio ya emitido
        let aired = evaluate_series_availability(
            Some(2026),
            Some("2026-12-01"),
            Some("continuing"),
            &[Some("2026-12-01"), Some("2026-12-08")],
            "2026-12-07",
        );
        assert!(aired.is_released);
        assert_eq!(aired.recommended_status, "wanted");

        // Caso 5: Serie histórica antigua sin fechas detalladas
        let classic = evaluate_series_availability(Some(2015), None, None, &[], "2026-12-07");
        assert!(classic.is_released);
        assert_eq!(classic.recommended_status, "wanted");
    }

    #[test]
    fn adaptive_refresh_interval_scales_with_proximity() {
        let today = parse_iso_date("2026-12-07").expect("fecha válida");
        assert_eq!(
            compute_unreleased_refresh_interval_ms(None, None, today),
            UNRELEASED_REFRESH_FAR_MS
        );
        assert_eq!(
            compute_unreleased_refresh_interval_ms(Some("2027-05-01"), None, today),
            UNRELEASED_REFRESH_FAR_MS
        );
        assert_eq!(
            compute_unreleased_refresh_interval_ms(Some("2026-12-25"), None, today),
            UNRELEASED_REFRESH_MONTH_MS
        );
        assert_eq!(
            compute_unreleased_refresh_interval_ms(Some("2026-12-10"), None, today),
            UNRELEASED_REFRESH_WEEK_MS
        );
        assert_eq!(
            compute_unreleased_refresh_interval_ms(Some("2026-12-07"), None, today),
            0
        );
    }

    #[test]
    fn extract_prioritized_anilist_titles_picks_spanish_and_romaji_first() {
        let payload = serde_json::json!({
            "data": {
                "Media": {
                    "title": {
                        "romaji": "Kusuriya no Hitorigoto",
                        "english": "The Apothecary Diaries",
                        "native": "薬屋のひとりごと"
                    },
                    "synonyms": [
                        "Drugstore Soliloquy",
                        "Les Carnets de l'Apothicaire",
                        "Zapiski zielarki",
                        "Diários de uma Apotecária",
                        "Il monologo della Speziale",
                        "Los diarios de la boticaria",
                        "สืบคดีปริศนา หมอยาตำรับโคมแดง",
                        "Записки аптекаря",
                        "Die Tagebücher der Apothekerin",
                        "يوميات الصيدلانيّة",
                        "藥師少女的獨語",
                        "Монолог фармацевта"
                    ]
                }
            }
        });

        let titles = extract_prioritized_anilist_titles(&payload, "The Apothecary Diaries");
        assert_eq!(
            titles,
            vec![
                "Los diarios de la boticaria".to_string(),
                "Kusuriya no Hitorigoto".to_string(),
            ]
        );
    }

    #[test]
    fn parse_cinemeta_movie_details_populates_missing_fields() {
        let payload = serde_json::json!({
            "meta": {
                "imdb_id": "tt0077533",
                "moviedb_id": 12237,
                "name": "Faces of Death",
                "description": "A collection of death scenes.",
                "director": ["John Alan Schwartz"],
                "writer": ["John Alan Schwartz", "Alan Black"],
                "cast": ["Michael Carr", "Samuel Berkowitz", "Mary Ellen Brighton"],
                "genres": ["Documentary", "Horror"],
                "imdbRating": "4.2",
                "runtime": "109 min",
                "released": "1978-11-10T00:00:00.000Z",
                "country": "United States",
                "poster": "https://images.metahub.space/poster/small/tt0077533/img",
                "background": "https://images.metahub.space/background/medium/tt0077533/img",
                "trailers": [{ "source": "TXH7T74xdIQ", "type": "Trailer" }]
            }
        });

        let mut details = MediaExtendedDetails::default();
        let overview = parse_cinemeta_movie_details(&payload, &mut details);

        assert_eq!(overview.as_deref(), Some("A collection of death scenes."));
        assert_eq!(details.imdb_id.as_deref(), Some("tt0077533"));
        assert_eq!(details.tmdb_id, Some(12237));
        assert_eq!(details.runtime_mins, Some(109));
        assert_eq!(details.ratings.imdb, Some(4.2));
        assert_eq!(details.genres, vec!["Documental", "Terror"]);
        assert_eq!(details.release_date.as_deref(), Some("1978-11-10"));
        assert_eq!(details.trailer_youtube_id.as_deref(), Some("TXH7T74xdIQ"));
        assert_eq!(details.directors.len(), 3);
        assert_eq!(details.directors[0].department, "directing");
        assert_eq!(details.directors[0].name, "John Alan Schwartz");
        assert_eq!(details.directors[1].department, "writing");
        assert_eq!(details.cast.len(), 3);
        assert_eq!(details.cast[0].name, "Michael Carr");
        assert!(has_extended_details_metadata(&details));
    }

    #[test]
    fn has_extended_details_metadata_rejects_empty_shell() {
        let shell = MediaExtendedDetails {
            tmdb_id: Some(12237),
            imdb_id: Some("tt0077533".to_string()),
            ..Default::default()
        };
        assert!(!has_extended_details_metadata(&shell));
    }

    #[test]
    fn extract_imdb_person_photo_url_filters_only_nm_people() {
        let payload = serde_json::json!({
            "d": [
                {
                    "id": "tt13536078",
                    "l": "Doug Bradley",
                    "i": { "imageUrl": "https://example.com/movie-poster.jpg" }
                },
                {
                    "id": "nm0103208",
                    "l": "Doug Bradley",
                    "i": { "imageUrl": "https://m.media-amazon.com/images/doug.jpg" }
                }
            ]
        });

        let url = extract_imdb_person_photo_url(&payload, "Doug Bradley");
        assert_eq!(
            url.as_deref(),
            Some("https://m.media-amazon.com/images/doug.jpg")
        );
    }

    #[test]
    fn parse_tmdb_movie_details_populates_full_movie_sheet() {
        let payload = serde_json::json!({
            "id": 11569,
            "imdb_id": "tt0104409",
            "title": "Hellraiser III: Infierno en la Tierra",
            "overview": "El propietario de un club nocturno...",
            "runtime": 93,
            "release_date": "1992-09-11",
            "original_language": "en",
            "vote_average": 5.9,
            "poster_path": "/poster.jpg",
            "backdrop_path": "/backdrop.jpg",
            "genres": [{ "name": "Horror" }],
            "production_companies": [{ "name": "Dimension Films" }],
            "release_dates": {
                "results": [
                    {
                        "iso_3166_1": "ES",
                        "release_dates": [{ "certification": "18" }]
                    }
                ]
            },
            "videos": {
                "results": [{ "site": "YouTube", "type": "Trailer", "key": "abc123" }]
            },
            "credits": {
                "crew": [
                    { "job": "Director", "name": "Anthony Hickox", "profile_path": "/dir.jpg" },
                    { "job": "Original Music Composer", "name": "Randy Miller", "profile_path": "/mus.jpg" }
                ],
                "cast": [
                    { "name": "Doug Bradley", "character": "Pinhead", "profile_path": "/pinhead.jpg" }
                ]
            }
        });

        let mut details = MediaExtendedDetails::default();
        parse_tmdb_movie_details(&payload, &mut details);

        assert_eq!(details.tmdb_id, Some(11569));
        assert_eq!(details.runtime_mins, Some(93));
        assert_eq!(details.studio_or_network.as_deref(), Some("Dimension Films"));
        assert_eq!(details.certification.as_deref(), Some("18"));
        assert_eq!(details.ratings.tmdb, Some(5.9));
        assert_eq!(details.genres, vec!["Terror"]);
        assert_eq!(details.directors.len(), 2);
        assert_eq!(
            details.directors[0].photo_url.as_deref(),
            Some("https://image.tmdb.org/t/p/w185/dir.jpg")
        );
        assert_eq!(details.cast[0].role, "Pinhead");
        assert_eq!(
            details.cast[0].photo_url.as_deref(),
            Some("https://image.tmdb.org/t/p/w185/pinhead.jpg")
        );
    }
}
