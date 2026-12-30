// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

//! Proveedor de subtítulos SubDL mediante su API REST JSON v1.

use futures_util::future::BoxFuture;
use serde::Deserialize;
use tracing::info;
use url::Url;

use super::{
    subtitle_http_client, to_iso639_1_lang, to_iso639_2_lang, RawSubtitleItem, SubtitleProvider,
    SubtitleSearchRequest,
};
use crate::services::subtitles::scorer::detect_spanish_variant;

/// URL base de la API REST v1 de SubDL.
const SUBDL_DEFAULT_API_BASE_URL: &str = "https://api.subdl.com";
/// URL base de descarga directa de SubDL.
const SUBDL_DEFAULT_DL_BASE_URL: &str = "https://dl.subdl.com";

/// Proveedor SubDL (requiere `subdlApiKey`; si no está configurada se omite sin error).
#[derive(Debug, Clone)]
pub struct SubdlProvider {
    api_base_url: String,
    dl_base_url: String,
    api_key: Option<String>,
}

impl SubdlProvider {
    pub fn new(api_key: Option<String>) -> Self {
        Self {
            api_base_url: SUBDL_DEFAULT_API_BASE_URL.to_string(),
            dl_base_url: SUBDL_DEFAULT_DL_BASE_URL.to_string(),
            api_key: api_key.filter(|k| !k.trim().is_empty()),
        }
    }

    pub fn with_base_urls(
        api_base_url: impl Into<String>,
        dl_base_url: impl Into<String>,
        api_key: Option<String>,
    ) -> Self {
        Self {
            api_base_url: api_base_url.into().trim_end_matches('/').to_string(),
            dl_base_url: dl_base_url.into().trim_end_matches('/').to_string(),
            api_key: api_key.filter(|k| !k.trim().is_empty()),
        }
    }
}

#[derive(Deserialize)]
struct SubdlApiResponse {
    status: Option<bool>,
    #[serde(default)]
    subtitles: Vec<SubdlSubtitleEntry>,
}

#[derive(Deserialize)]
struct SubdlSubtitleEntry {
    release_name: Option<String>,
    name: Option<String>,
    lang: Option<String>,
    url: Option<String>,
    hi: Option<bool>,
    season: Option<u32>,
    episode: Option<u32>,
}

pub(crate) fn build_subdl_search_url(
    api_base_url: &str,
    api_key: &str,
    req: &SubtitleSearchRequest<'_>,
) -> Result<String, String> {
    let mut url = Url::parse(&format!("{api_base_url}/api/v1/subtitles"))
        .map_err(|e| format!("URL base inválida de SubDL: {e}"))?;
    let lang_upper = to_iso639_1_lang(req.lang).to_ascii_uppercase();

    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("api_key", api_key);
        pairs.append_pair("languages", &lang_upper);
        pairs.append_pair("type", if req.is_movie { "movie" } else { "tv" });
        if let Some(imdb) = req.imdb_id {
            let trimmed = imdb.trim();
            if !trimmed.is_empty() {
                let with_tt = if trimmed.starts_with("tt") {
                    trimmed.to_string()
                } else {
                    format!("tt{trimmed}")
                };
                pairs.append_pair("imdb_id", &with_tt);
            }
        }
        pairs.append_pair("film_name", req.title);
        if let Some(y) = req.year {
            pairs.append_pair("year", &y.to_string());
        }
        if !req.is_movie {
            if let Some((s, e)) = req.season_ep {
                pairs.append_pair("season_number", &s.to_string());
                pairs.append_pair("episode_number", &e.to_string());
            }
        }
    }

    Ok(url.to_string())
}

pub(crate) fn parse_subdl_json(
    bytes: &[u8],
    dl_base_url: &str,
    default_lang: &str,
    matched_by_imdb: bool,
) -> Result<Vec<RawSubtitleItem>, String> {
    let parsed: SubdlApiResponse =
        serde_json::from_slice(bytes).map_err(|e| format!("JSON inválido de SubDL: {e}"))?;
    if parsed.status == Some(false) {
        return Ok(Vec::new());
    }

    let items = parsed
        .subtitles
        .into_iter()
        .filter_map(|entry| {
            let raw_url = entry.url?.trim().to_string();
            if raw_url.is_empty() {
                return None;
            }
            let download_link = if raw_url.starts_with("http://") || raw_url.starts_with("https://")
            {
                raw_url.clone()
            } else if raw_url.starts_with('/') {
                format!("{dl_base_url}{raw_url}")
            } else {
                format!("{dl_base_url}/{raw_url}")
            };

            let release_name = entry.release_name.filter(|s| !s.trim().is_empty());
            let title = entry
                .name
                .filter(|s| !s.trim().is_empty())
                .or_else(|| release_name.clone())
                .unwrap_or_else(|| "subtitle.srt".to_string());
            let combined_lower = format!(
                "{} {}",
                title.to_lowercase(),
                release_name.as_deref().unwrap_or("").to_lowercase()
            );
            let variant = detect_spanish_variant(&combined_lower);
            let language = entry
                .lang
                .map(|l| to_iso639_2_lang(&l).to_string())
                .unwrap_or_else(|| default_lang.to_string());

            Some(RawSubtitleItem {
                provider: "subdl".to_string(),
                id: raw_url,
                title,
                release_name,
                language,
                format: "srt".to_string(),
                download_link,
                downloads: 0,
                rating: "0.0".to_string(),
                matched_by: if matched_by_imdb {
                    "imdb".to_string()
                } else {
                    "query".to_string()
                },
                is_hi: entry.hi.unwrap_or(false),
                is_bad: false,
                is_trusted: false,
                is_auto_translated: false,
                fps_milli: None,
                season: entry.season,
                episode: entry.episode,
                variant,
            })
        })
        .collect();

    Ok(items)
}

impl SubtitleProvider for SubdlProvider {
    fn id(&self) -> &'static str {
        "subdl"
    }

    fn search<'a>(
        &'a self,
        req: &'a SubtitleSearchRequest<'a>,
    ) -> BoxFuture<'a, Result<Vec<RawSubtitleItem>, String>> {
        Box::pin(async move {
            let Some(ref api_key) = self.api_key else {
                return Ok(Vec::new());
            };

            let url = build_subdl_search_url(&self.api_base_url, api_key, req)?;
            let client = subtitle_http_client();
            let resp = client
                .get(&url)
                .send()
                .await
                .map_err(|e| format!("Error de red en SubDL: {e}"))?;
            if !resp.status().is_success() {
                return Err(format!("HTTP {} en SubDL", resp.status()));
            }
            let bytes = resp
                .bytes()
                .await
                .map_err(|e| format!("Error leyendo respuesta de SubDL: {e}"))?;
            let default_lang = to_iso639_2_lang(req.lang);
            let items = parse_subdl_json(
                &bytes,
                &self.dl_base_url,
                default_lang,
                req.imdb_id.is_some(),
            )?;
            if !items.is_empty() {
                info!(
                    "[SUBTITLES] Encontradas {} coincidencias para '{}' en SubDL",
                    items.len(),
                    req.title
                );
            }
            Ok(items)
        })
    }
}
