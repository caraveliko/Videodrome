// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

//! Proveedor de subtítulos Podnapisi.net mediante su API XML pública.

use futures_util::future::BoxFuture;
use quick_xml::events::Event;
use quick_xml::Reader;
use std::collections::HashMap;
use tracing::info;
use url::Url;

use super::{
    subtitle_http_client, to_iso639_1_lang, to_iso639_2_lang, RawSubtitleItem, SubtitleProvider,
    SubtitleSearchRequest,
};
use crate::services::subtitles::scorer::detect_spanish_variant;

/// URL base por defecto de la búsqueda XML de Podnapisi.net.
const PODNAPISI_DEFAULT_BASE_URL: &str = "https://www.podnapisi.net";

/// Proveedor Podnapisi.net sin clave de API obligatoria.
#[derive(Debug, Clone)]
pub struct PodnapisiProvider {
    base_url: String,
}

impl Default for PodnapisiProvider {
    fn default() -> Self {
        Self {
            base_url: PODNAPISI_DEFAULT_BASE_URL.to_string(),
        }
    }
}

impl PodnapisiProvider {
    pub fn with_base_url(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
        }
    }
}

pub(crate) fn build_podnapisi_search_url(
    base_url: &str,
    req: &SubtitleSearchRequest<'_>,
) -> Result<String, String> {
    let mut url = Url::parse(&format!("{base_url}/subtitles/search/old"))
        .map_err(|e| format!("URL base inválida de Podnapisi: {e}"))?;
    let lang_iso1 = to_iso639_1_lang(req.lang);

    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("sXML", "1");
        pairs.append_pair("sL", &lang_iso1);
        pairs.append_pair("sK", req.title);
        if let Some(y) = req.year {
            if req.is_movie {
                pairs.append_pair("sY", &y.to_string());
            }
        }
        if !req.is_movie {
            if let Some((s, e)) = req.season_ep {
                pairs.append_pair("sTS", &s.to_string());
                pairs.append_pair("sTE", &e.to_string());
            }
        }
        if let Some(imdb) = req.imdb_id {
            let clean = imdb.trim_start_matches("tt");
            if !clean.is_empty() {
                pairs.append_pair("sI", clean);
            }
        }
    }

    Ok(url.to_string())
}

pub(crate) fn parse_podnapisi_xml(
    xml: &str,
    base_url: &str,
    default_lang: &str,
) -> Result<Vec<RawSubtitleItem>, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut items = Vec::new();
    let mut in_subtitle = false;
    let mut current_tag = String::new();
    let mut fields: HashMap<String, String> = HashMap::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if name == "subtitle" {
                    in_subtitle = true;
                    fields.clear();
                } else if in_subtitle {
                    current_tag = name;
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if name == "subtitle" && in_subtitle {
                    in_subtitle = false;
                    if let Some(item) = build_podnapisi_item(&fields, base_url, default_lang) {
                        items.push(item);
                    }
                    fields.clear();
                } else if in_subtitle && current_tag == name {
                    current_tag.clear();
                }
            }
            Ok(Event::Text(e)) if in_subtitle && !current_tag.is_empty() => {
                let text = e.decode().map_err(|err| err.to_string())?.to_string();
                fields
                    .entry(current_tag.clone())
                    .or_default()
                    .push_str(&text);
            }
            Ok(Event::CData(e)) if in_subtitle && !current_tag.is_empty() => {
                let text = String::from_utf8_lossy(e.as_ref()).to_string();
                fields
                    .entry(current_tag.clone())
                    .or_default()
                    .push_str(&text);
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("Error XML en Podnapisi: {e}")),
            _ => {}
        }
    }

    Ok(items)
}

fn build_podnapisi_item(
    fields: &HashMap<String, String>,
    base_url: &str,
    default_lang: &str,
) -> Option<RawSubtitleItem> {
    let id = fields
        .get("id")
        .or_else(|| fields.get("pid"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;

    let download_link = fields
        .get("url")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|u| {
            let trimmed = u.trim_end_matches('/');
            if trimmed.ends_with("/download") {
                trimmed.to_string()
            } else {
                format!("{trimmed}/download")
            }
        })
        .unwrap_or_else(|| format!("{base_url}/subtitles/{id}/download"));

    let release_name = fields
        .get("release")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let title = fields
        .get("title")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| release_name.clone())
        .unwrap_or_else(|| format!("podnapisi-{id}.srt"));

    let flags = fields.get("flags").map(|s| s.as_str()).unwrap_or("");
    let is_hi = flags.contains('n');
    let downloads = fields
        .get("downloads")
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let rating = fields
        .get("rating")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "0.0".to_string());
    let matched_by = if fields.get("imdb").is_some_and(|v| !v.trim().is_empty()) {
        "imdb".to_string()
    } else {
        "query".to_string()
    };

    let combined_lower = format!(
        "{} {}",
        title.to_lowercase(),
        release_name.as_deref().unwrap_or("").to_lowercase()
    );
    let variant = detect_spanish_variant(&combined_lower);

    Some(RawSubtitleItem {
        provider: "podnapisi".to_string(),
        id,
        title,
        release_name,
        language: default_lang.to_string(),
        format: "srt".to_string(),
        download_link,
        downloads,
        rating,
        matched_by,
        is_hi,
        is_bad: false,
        is_trusted: false,
        is_auto_translated: false,
        fps_milli: None,
        season: fields
            .get("season")
            .and_then(|s| s.trim().parse::<u32>().ok()),
        episode: fields
            .get("episode")
            .and_then(|s| s.trim().parse::<u32>().ok()),
        variant,
    })
}

impl SubtitleProvider for PodnapisiProvider {
    fn id(&self) -> &'static str {
        "podnapisi"
    }

    fn search<'a>(
        &'a self,
        req: &'a SubtitleSearchRequest<'a>,
    ) -> BoxFuture<'a, Result<Vec<RawSubtitleItem>, String>> {
        Box::pin(async move {
            let url = build_podnapisi_search_url(&self.base_url, req)?;
            let client = subtitle_http_client();
            let resp = client
                .get(&url)
                .send()
                .await
                .map_err(|e| format!("Error de red en Podnapisi: {e}"))?;
            if !resp.status().is_success() {
                return Err(format!("HTTP {} en Podnapisi", resp.status()));
            }
            let xml = resp
                .text()
                .await
                .map_err(|e| format!("Error leyendo respuesta de Podnapisi: {e}"))?;
            let default_lang = to_iso639_2_lang(req.lang);
            let items = parse_podnapisi_xml(&xml, &self.base_url, default_lang)?;
            if !items.is_empty() {
                info!(
                    "[SUBTITLES] Encontradas {} coincidencias para '{}' en Podnapisi",
                    items.len(),
                    req.title
                );
            }
            Ok(items)
        })
    }
}
