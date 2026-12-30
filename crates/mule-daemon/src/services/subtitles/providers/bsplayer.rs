// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

//! Proveedor de subtítulos BSPlayer mediante su API SOAP/XML heredada (búsqueda por hash de 64 bits).

use futures_util::future::BoxFuture;
use quick_xml::events::Event;
use quick_xml::Reader;
use std::collections::HashMap;
use tracing::info;

use super::{subtitle_http_client, to_iso639_2_lang, RawSubtitleItem, SubtitleProvider, SubtitleSearchRequest};
use crate::services::organizer::nfo::xml_escape;
use crate::services::subtitles::scorer::detect_spanish_variant;

/// URL por defecto del servicio SOAP de BSPlayer.
const BSPLAYER_DEFAULT_URL: &str = "http://s1.api.bsplayer-subtitles.com/v1.php";
/// Identificador de aplicación aceptado por el endpoint heredado de BSPlayer.
const BSPLAYER_APP_ID: &str = "BSPlayer v2.72";
/// User-Agent requerido por el servicio SOAP de BSPlayer.
const BSPLAYER_USER_AGENT: &str = "BSPlayer/2.x (1022.12360)";

/// Proveedor BSPlayer basado en hash exacto de 64 bits.
#[derive(Debug, Clone)]
pub struct BsplayerProvider {
    endpoint_url: String,
}

impl Default for BsplayerProvider {
    fn default() -> Self {
        Self {
            endpoint_url: BSPLAYER_DEFAULT_URL.to_string(),
        }
    }
}

impl BsplayerProvider {
    pub fn with_base_url(endpoint_url: impl Into<String>) -> Self {
        Self {
            endpoint_url: endpoint_url.into(),
        }
    }
}

fn build_login_soap() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<SOAP-ENV:Envelope xmlns:SOAP-ENV="http://schemas.xmlsoap.org/soap/envelope/" xmlns:SOAP-ENC="http://schemas.xmlsoap.org/soap/encoding/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns:ns1="http://api.bsplayer-subtitles.com/v1.php">
<SOAP-ENV:Body SOAP-ENV:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
<ns1:logIn>
<username xsi:type="xsd:string"></username>
<password xsi:type="xsd:string"></password>
<AppID xsi:type="xsd:string">{BSPLAYER_APP_ID}</AppID>
</ns1:logIn>
</SOAP-ENV:Body>
</SOAP-ENV:Envelope>"#
    )
}

fn build_search_soap(
    handle: &str,
    movie_hash: &str,
    movie_size: u64,
    lang_iso3: &str,
    imdb_id: &str,
) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<SOAP-ENV:Envelope xmlns:SOAP-ENV="http://schemas.xmlsoap.org/soap/envelope/" xmlns:SOAP-ENC="http://schemas.xmlsoap.org/soap/encoding/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns:ns1="http://api.bsplayer-subtitles.com/v1.php">
<SOAP-ENV:Body SOAP-ENV:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
<ns1:searchSubtitles>
<handle xsi:type="xsd:string">{}</handle>
<movieHash xsi:type="xsd:string">{}</movieHash>
<movieSize xsi:type="xsd:unsignedLong">{movie_size}</movieSize>
<languageId xsi:type="xsd:string">{}</languageId>
<imdbId xsi:type="xsd:string">{}</imdbId>
</ns1:searchSubtitles>
</SOAP-ENV:Body>
</SOAP-ENV:Envelope>"#,
        xml_escape(handle),
        xml_escape(movie_hash),
        xml_escape(lang_iso3),
        xml_escape(imdb_id),
    )
}

fn parse_login_token(xml: &str) -> Result<String, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut in_data = false;
    let mut token = None;
    let mut status = None;
    let mut in_status = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if name == "data" {
                    in_data = true;
                } else if name == "status" {
                    in_status = true;
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if name == "data" {
                    in_data = false;
                } else if name == "status" {
                    in_status = false;
                }
            }
            Ok(Event::Text(e)) => {
                let text = e.decode().map_err(|err| err.to_string())?.to_string();
                if in_data && !text.is_empty() {
                    token = Some(text);
                } else if in_status && !text.is_empty() {
                    status = Some(text);
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("Error XML en logIn de BSPlayer: {e}")),
            _ => {}
        }
    }

    if let Some(t) = token {
        Ok(t)
    } else {
        Err(format!(
            "BSPlayer no devolvió token de sesión (status={})",
            status.unwrap_or_else(|| "desconocido".to_string())
        ))
    }
}

pub(crate) fn parse_bsplayer_search_xml(xml: &str, default_lang: &str) -> Result<Vec<RawSubtitleItem>, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut items = Vec::new();
    let mut in_item = false;
    let mut current_tag = String::new();
    let mut fields: HashMap<String, String> = HashMap::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if name == "item" {
                    in_item = true;
                    fields.clear();
                } else if in_item {
                    current_tag = name;
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if name == "item" && in_item {
                    in_item = false;
                    if let Some(item) = build_raw_item_from_fields(&fields, default_lang) {
                        items.push(item);
                    }
                    fields.clear();
                } else if in_item && current_tag == name {
                    current_tag.clear();
                }
            }
            Ok(Event::Text(e)) if in_item && !current_tag.is_empty() => {
                let text = e.decode().map_err(|err| err.to_string())?.to_string();
                fields.entry(current_tag.clone()).or_default().push_str(&text);
            }
            Ok(Event::CData(e)) if in_item && !current_tag.is_empty() => {
                let text = String::from_utf8_lossy(e.as_ref()).to_string();
                fields.entry(current_tag.clone()).or_default().push_str(&text);
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("Error XML en búsqueda de BSPlayer: {e}")),
            _ => {}
        }
    }

    Ok(items)
}

fn build_raw_item_from_fields(
    fields: &HashMap<String, String>,
    default_lang: &str,
) -> Option<RawSubtitleItem> {
    let download_link = fields
        .get("subDownloadLink")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())?
        .to_string();
    let id = fields
        .get("subID")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let title = fields
        .get("subName")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "subtitle.srt".to_string());
    let language = fields
        .get("subLang")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default_lang.to_string());
    let format = fields
        .get("subFormat")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "srt".to_string());
    let downloads = fields
        .get("subDownloads")
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let rating = fields
        .get("subRating")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "0.0".to_string());
    let variant = detect_spanish_variant(&title.to_lowercase());

    Some(RawSubtitleItem {
        provider: "bsplayer".to_string(),
        id,
        title: title.clone(),
        release_name: Some(title),
        language,
        format,
        download_link,
        downloads,
        rating,
        matched_by: "moviehash".to_string(),
        is_hi: false,
        is_bad: false,
        is_trusted: false,
        is_auto_translated: false,
        fps_milli: None,
        season: None,
        episode: None,
        variant,
    })
}

async fn post_soap(url: &str, action: &str, body: String) -> Result<String, String> {
    let client = subtitle_http_client();
    let resp = client
        .post(url)
        .header("User-Agent", BSPLAYER_USER_AGENT)
        .header("Content-Type", "text/xml; charset=utf-8")
        .header(
            "SOAPAction",
            format!("\"http://api.bsplayer-subtitles.com/v1.php#{action}\""),
        )
        .body(body)
        .send()
        .await
        .map_err(|e| format!("Error de red en BSPlayer ({action}): {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("HTTP {} en BSPlayer ({action})", resp.status()));
    }
    resp.text()
        .await
        .map_err(|e| format!("Error leyendo respuesta BSPlayer ({action}): {e}"))
}

impl SubtitleProvider for BsplayerProvider {
    fn id(&self) -> &'static str {
        "bsplayer"
    }

    fn search<'a>(
        &'a self,
        req: &'a SubtitleSearchRequest<'a>,
    ) -> BoxFuture<'a, Result<Vec<RawSubtitleItem>, String>> {
        Box::pin(async move {
            let Some((ref hash_hex, file_size)) = req.video_hash else {
                return Ok(Vec::new());
            };

            let login_xml = post_soap(&self.endpoint_url, "logIn", build_login_soap()).await?;
            let token = parse_login_token(&login_xml)?;
            let lang_iso3 = to_iso639_2_lang(req.lang);
            let imdb_clean = req
                .imdb_id
                .map(|id| id.trim_start_matches("tt"))
                .filter(|id| !id.is_empty())
                .unwrap_or("*");

            let search_xml = post_soap(
                &self.endpoint_url,
                "searchSubtitles",
                build_search_soap(&token, hash_hex, file_size, lang_iso3, imdb_clean),
            )
            .await?;

            let items = parse_bsplayer_search_xml(&search_xml, lang_iso3)?;
            if !items.is_empty() {
                info!(
                    "[SUBTITLES] Encontradas {} coincidencias por hash en BSPlayer",
                    items.len()
                );
            }
            Ok(items)
        })
    }
}
