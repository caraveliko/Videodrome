// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

//! Proveedor de subtítulos OpenSubtitles (API REST heredada VLSub).

use futures_util::future::BoxFuture;
use serde::Deserialize;
use std::collections::HashSet;
use tracing::{info, warn};

use super::{
    subtitle_http_client, to_iso639_2_lang, RawSubtitleItem, SubtitleProvider,
    SubtitleSearchRequest,
};
use crate::services::subtitles::scorer::detect_spanish_variant;

/// URL base por defecto de la API REST heredada de OpenSubtitles.
const OPENSUBTITLES_DEFAULT_BASE_URL: &str = "https://rest.opensubtitles.org";
/// Mínimo de candidatos por hash/IMDb antes de omitir la búsqueda textual.
const MIN_CANDIDATES_BEFORE_TEXT_SKIP: usize = 5;

/// Proveedor OpenSubtitles configurable (permite sobreescribir `base_url` en pruebas offline).
#[derive(Debug, Clone)]
pub struct OpenSubtitlesProvider {
    base_url: String,
}

impl Default for OpenSubtitlesProvider {
    fn default() -> Self {
        Self {
            base_url: OPENSUBTITLES_DEFAULT_BASE_URL.to_string(),
        }
    }
}

impl OpenSubtitlesProvider {
    pub fn with_base_url(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
        }
    }
}

#[derive(Deserialize)]
struct OpenSubtitlesRawItem {
    #[serde(rename = "IDSubtitleFile")]
    id_subtitle_file: Option<String>,
    #[serde(rename = "SubFileName")]
    sub_file_name: Option<String>,
    #[serde(rename = "MovieReleaseName")]
    movie_release_name: Option<String>,
    #[serde(rename = "MovieFPS")]
    movie_fps: Option<String>,
    #[serde(rename = "SubLanguageID")]
    sub_language_id: Option<String>,
    #[serde(rename = "SubFormat")]
    sub_format: Option<String>,
    #[serde(rename = "SubDownloadLink")]
    sub_download_link: Option<String>,
    #[serde(rename = "SubDownloadsCnt")]
    sub_downloads_cnt: Option<String>,
    #[serde(rename = "SubRating")]
    sub_rating: Option<String>,
    #[serde(rename = "MatchedBy")]
    matched_by: Option<String>,
    #[serde(rename = "SubHearingImpaired")]
    sub_hearing_impaired: Option<String>,
    #[serde(rename = "SubBad")]
    sub_bad: Option<String>,
    #[serde(rename = "SubFromTrusted")]
    sub_from_trusted: Option<String>,
    #[serde(rename = "SubAutoTranslation")]
    sub_auto_translation: Option<String>,
    #[serde(rename = "SeriesSeason")]
    series_season: Option<String>,
    #[serde(rename = "SeriesEpisode")]
    series_episode: Option<String>,
}

/// Construye la URL de búsqueda por hash incluyendo obligatoriamente `moviebytesize`.
pub fn build_hash_search_url_with_base(
    base_url: &str,
    size: u64,
    hash: &str,
    lang_code: &str,
) -> String {
    format!("{base_url}/search/moviebytesize-{size}/moviehash-{hash}/sublanguageid-{lang_code}")
}

/// Construye la URL de búsqueda por IMDb ID, incluyendo `season`/`episode` en series.
pub fn build_imdb_search_url_with_base(
    base_url: &str,
    clean_imdb: &str,
    is_movie: bool,
    season_ep: Option<(u32, u32)>,
    lang_code: &str,
) -> String {
    if !is_movie {
        if let Some((s, e)) = season_ep {
            return format!(
                "{base_url}/search/imdbid-{clean_imdb}/season-{s}/episode-{e}/sublanguageid-{lang_code}"
            );
        }
    }
    format!("{base_url}/search/imdbid-{clean_imdb}/sublanguageid-{lang_code}")
}

/// Construye la URL de búsqueda textual en OpenSubtitles.
pub fn build_query_search_url_with_base(
    base_url: &str,
    title: &str,
    year: Option<u32>,
    is_movie: bool,
    season_ep: Option<(u32, u32)>,
    lang_code: &str,
) -> String {
    let clean_title = title
        .replace([':', '/', '\\', '(', ')', '[', ']', '.', '_', '-'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("+");

    if !is_movie {
        if let Some((s, e)) = season_ep {
            return format!(
                "{base_url}/search/query-{clean_title}/season-{s}/episode-{e}/sublanguageid-{lang_code}"
            );
        }
        return format!("{base_url}/search/query-{clean_title}/sublanguageid-{lang_code}");
    }

    if let Some(y) = year {
        format!("{base_url}/search/query-{clean_title}+{y}/sublanguageid-{lang_code}")
    } else {
        format!("{base_url}/search/query-{clean_title}/sublanguageid-{lang_code}")
    }
}

fn parse_fps_str_to_milli(raw: Option<&str>) -> Option<u32> {
    let s = raw?.trim();
    if s.is_empty() || s == "0" || s == "0.0" || s == "0.000" {
        return None;
    }
    let val: f64 = s.parse().ok()?;
    if !val.is_finite() || !(10.0..=240.0).contains(&val) {
        return None;
    }
    Some((val * 1000.0).round() as u32)
}

async fn fetch_legacy_items(url: &str) -> Result<Vec<RawSubtitleItem>, String> {
    let client = subtitle_http_client();
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Error de red en OpenSubtitles: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {} en OpenSubtitles ({url})", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Error leyendo respuesta de OpenSubtitles: {e}"))?;

    let items = serde_json::from_slice::<Vec<OpenSubtitlesRawItem>>(&bytes).map_err(|e| {
        warn!("[SUBTITLES] Error analizando respuesta de OpenSubtitles ({url}): {e}");
        format!("JSON inválido de OpenSubtitles: {e}")
    })?;

    Ok(items
        .into_iter()
        .filter_map(|it| {
            let link = it.sub_download_link?;
            let id = it
                .id_subtitle_file
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            let title = it
                .sub_file_name
                .unwrap_or_else(|| "subtitle.srt".to_string());
            let release_name = it.movie_release_name.filter(|s| !s.trim().is_empty());
            let combined_lower = format!(
                "{} {}",
                title.to_lowercase(),
                release_name.as_deref().unwrap_or("").to_lowercase()
            );
            let variant = detect_spanish_variant(&combined_lower);
            Some(RawSubtitleItem {
                provider: "opensubtitles".to_string(),
                id,
                title,
                release_name,
                language: it.sub_language_id.unwrap_or_else(|| "spa".to_string()),
                format: it.sub_format.unwrap_or_else(|| "srt".to_string()),
                download_link: link,
                downloads: it
                    .sub_downloads_cnt
                    .and_then(|d| d.parse::<u64>().ok())
                    .unwrap_or(0),
                rating: it.sub_rating.unwrap_or_else(|| "0.0".to_string()),
                matched_by: it.matched_by.unwrap_or_else(|| "query".to_string()),
                is_hi: it.sub_hearing_impaired.as_deref() == Some("1"),
                is_bad: it.sub_bad.as_deref() == Some("1"),
                is_trusted: it.sub_from_trusted.as_deref() == Some("1"),
                is_auto_translated: it.sub_auto_translation.as_deref() == Some("1"),
                fps_milli: parse_fps_str_to_milli(it.movie_fps.as_deref()),
                season: it.series_season.and_then(|s| s.parse::<u32>().ok()),
                episode: it.series_episode.and_then(|e| e.parse::<u32>().ok()),
                variant,
            })
        })
        .collect())
}

impl SubtitleProvider for OpenSubtitlesProvider {
    fn id(&self) -> &'static str {
        "opensubtitles"
    }

    fn search<'a>(
        &'a self,
        req: &'a SubtitleSearchRequest<'a>,
    ) -> BoxFuture<'a, Result<Vec<RawSubtitleItem>, String>> {
        Box::pin(async move {
            let lang_code = to_iso639_2_lang(req.lang);
            let mut all_items = Vec::new();
            let mut seen_ids: HashSet<String> = HashSet::new();
            let mut last_err: Option<String> = None;

            if let Some((ref hash, size)) = req.video_hash {
                let url = build_hash_search_url_with_base(&self.base_url, size, hash, lang_code);
                match fetch_legacy_items(&url).await {
                    Ok(hash_items) => {
                        if !hash_items.is_empty() {
                            info!(
                                "[SUBTITLES] Encontradas {} coincidencias por hash exacto en OpenSubtitles",
                                hash_items.len()
                            );
                        }
                        for item in hash_items {
                            if seen_ids.insert(item.id.clone()) {
                                all_items.push(item);
                            }
                        }
                    }
                    Err(e) => last_err = Some(e),
                }
            }

            if let Some(imdb) = req.imdb_id {
                let clean_imdb = imdb.trim_start_matches("tt");
                if !clean_imdb.is_empty() {
                    let url = build_imdb_search_url_with_base(
                        &self.base_url,
                        clean_imdb,
                        req.is_movie,
                        req.season_ep,
                        lang_code,
                    );
                    match fetch_legacy_items(&url).await {
                        Ok(imdb_items) => {
                            if !imdb_items.is_empty() {
                                info!(
                                    "[SUBTITLES] Encontradas {} coincidencias por IMDb '{}' en OpenSubtitles",
                                    imdb_items.len(),
                                    imdb
                                );
                            }
                            for item in imdb_items {
                                if seen_ids.insert(item.id.clone()) {
                                    all_items.push(item);
                                }
                            }
                        }
                        Err(e) => last_err = Some(e),
                    }
                }
            }

            let has_hash = all_items.iter().any(|i| i.matched_by == "moviehash");
            if !has_hash || all_items.len() < MIN_CANDIDATES_BEFORE_TEXT_SKIP {
                let url = build_query_search_url_with_base(
                    &self.base_url,
                    req.title,
                    req.year,
                    req.is_movie,
                    req.season_ep,
                    lang_code,
                );
                match fetch_legacy_items(&url).await {
                    Ok(query_items) => {
                        if !query_items.is_empty() {
                            info!(
                                "[SUBTITLES] Encontradas {} coincidencias por texto para '{}' en OpenSubtitles",
                                query_items.len(),
                                req.title
                            );
                        }
                        for item in query_items {
                            if seen_ids.insert(item.id.clone()) {
                                all_items.push(item);
                            }
                        }
                    }
                    Err(e) => last_err = Some(e),
                }
            }

            if all_items.is_empty() {
                if let Some(err) = last_err {
                    return Err(err);
                }
            }
            Ok(all_items)
        })
    }
}
