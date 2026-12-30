// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

//! Abstracción común y orquestador paralelo de proveedores de subtítulos.

pub mod bsplayer;
pub mod opensubtitles;
pub mod podnapisi;
pub mod subdl;

use futures_util::future::{join_all, BoxFuture};
use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;
use tracing::warn;

use super::compute_opensubtitles_hash_async;

/// Elemento crudo normalizado procedente de un proveedor de subtítulos.
#[derive(Debug, Clone)]
pub struct RawSubtitleItem {
    pub provider: String,
    pub id: String,
    pub title: String,
    pub release_name: Option<String>,
    pub language: String,
    pub format: String,
    pub download_link: String,
    pub downloads: u64,
    pub rating: String,
    pub matched_by: String,
    pub is_hi: bool,
    pub is_bad: bool,
    pub is_trusted: bool,
    pub is_auto_translated: bool,
    pub fps_milli: Option<u32>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub variant: Option<String>,
}

/// Tiempo máximo de espera HTTP por petición individual (en segundos).
pub const SUBTITLE_HTTP_TIMEOUT_SECS: u64 = 12;
/// Tiempo máximo de espera por proveedor durante una búsqueda paralela (en segundos).
pub const SUBTITLE_PROVIDER_TIMEOUT_SECS: u64 = 15;
/// Lista por defecto de proveedores habilitados en orden de prioridad.
pub const DEFAULT_SUBTITLE_PROVIDERS: &[&str] =
    &["opensubtitles", "bsplayer", "podnapisi", "subdl"];

static SUBTITLE_HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

/// Cliente HTTP compartido para todos los proveedores de subtítulos.
pub fn subtitle_http_client() -> &'static reqwest::Client {
    SUBTITLE_HTTP_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(SUBTITLE_HTTP_TIMEOUT_SECS))
            .user_agent("VLSub 0.10.2")
            .build()
            .unwrap_or_default()
    })
}

/// Parámetros normalizados para consultar cualquier proveedor de subtítulos.
#[derive(Debug, Clone)]
pub struct SubtitleSearchRequest<'a> {
    pub video_path: Option<&'a Path>,
    pub title: &'a str,
    pub year: Option<u32>,
    pub imdb_id: Option<&'a str>,
    pub is_movie: bool,
    pub season_ep: Option<(u32, u32)>,
    pub lang: &'a str,
    /// Hash de 64 bits de OpenSubtitles/BSPlayer precalculado `(hash_hex, file_size)`.
    pub video_hash: Option<(String, u64)>,
}

/// Interfaz común que debe implementar cada proveedor de subtítulos.
pub trait SubtitleProvider: Send + Sync {
    /// Identificador estable del proveedor (p. ej. `"opensubtitles"`, `"bsplayer"`).
    fn id(&self) -> &'static str;

    /// Busca candidatos de subtítulos en el proveedor.
    fn search<'a>(
        &'a self,
        req: &'a SubtitleSearchRequest<'a>,
    ) -> BoxFuture<'a, Result<Vec<RawSubtitleItem>, String>>;
}

/// Normaliza el código de idioma a ISO 639-2 de 3 letras (`spa`, `eng`).
pub fn to_iso639_2_lang(lang: &str) -> &str {
    match lang.trim().to_ascii_lowercase().as_str() {
        "es" | "spa" | "spanish" | "castellano" | "es-es" | "es-la" => "spa",
        "en" | "eng" | "english" => "eng",
        _ => lang,
    }
}

/// Normaliza el código de idioma a ISO 639-1 de 2 letras (`es`, `en`).
pub fn to_iso639_1_lang(lang: &str) -> String {
    let lower = lang.trim().to_ascii_lowercase();
    match lower.as_str() {
        "es" | "spa" | "spanish" | "castellano" | "es-es" | "es-la" => "es".to_string(),
        "en" | "eng" | "english" => "en".to_string(),
        other if other.len() >= 2 => other[..2].to_string(),
        other => other.to_string(),
    }
}

/// Construye la lista ordenada de proveedores habilitados a partir de la configuración.
pub fn build_enabled_providers(
    enabled_names: &[String],
    subdl_api_key: Option<&str>,
) -> Vec<Box<dyn SubtitleProvider>> {
    let mut seen = HashSet::new();
    let mut providers: Vec<Box<dyn SubtitleProvider>> = Vec::new();

    for raw_name in enabled_names {
        let name = raw_name.trim().to_ascii_lowercase();
        if !seen.insert(name.clone()) {
            continue;
        }
        match name.as_str() {
            "opensubtitles" => providers.push(Box::new(opensubtitles::OpenSubtitlesProvider::default())),
            "bsplayer" => providers.push(Box::new(bsplayer::BsplayerProvider::default())),
            "podnapisi" => providers.push(Box::new(podnapisi::PodnapisiProvider::default())),
            "subdl" => providers.push(Box::new(subdl::SubdlProvider::new(subdl_api_key.map(str::to_string)))),
            unknown => {
                warn!("[SUBTITLES] Proveedor de subtítulos desconocido ignorado: '{unknown}'");
            }
        }
    }

    providers
}

/// Ejecuta la búsqueda en paralelo sobre los proveedores indicados con timeout individual y tolerancia a fallos.
pub async fn search_providers_parallel(
    providers: &[Box<dyn SubtitleProvider>],
    video_path: Option<&Path>,
    title: &str,
    year: Option<u32>,
    imdb_id: Option<&str>,
    is_movie: bool,
    season_ep: Option<(u32, u32)>,
    lang: &str,
) -> Vec<RawSubtitleItem> {
    if providers.is_empty() {
        return Vec::new();
    }

    let video_hash = match video_path {
        Some(p) if p.is_file() => compute_opensubtitles_hash_async(p).await.ok(),
        _ => None,
    };

    let req = SubtitleSearchRequest {
        video_path,
        title,
        year,
        imdb_id,
        is_movie,
        season_ep,
        lang,
        video_hash,
    };

    let timeout_dur = Duration::from_secs(SUBTITLE_PROVIDER_TIMEOUT_SECS);
    let futures = providers.iter().map(|provider| {
        let req_ref = &req;
        async move {
            let pid = provider.id();
            match tokio::time::timeout(timeout_dur, provider.search(req_ref)).await {
                Ok(Ok(items)) => items,
                Ok(Err(err)) => {
                    warn!("[SUBTITLES] Proveedor '{pid}' falló durante la búsqueda: {err}");
                    Vec::new()
                }
                Err(_) => {
                    warn!(
                        "[SUBTITLES] Proveedor '{pid}' superó el timeout de {SUBTITLE_PROVIDER_TIMEOUT_SECS}s"
                    );
                    Vec::new()
                }
            }
        }
    });

    let results = join_all(futures).await;
    let mut merged = Vec::new();
    let mut seen_keys = HashSet::new();
    for batch in results {
        for item in batch {
            if seen_keys.insert((item.provider.clone(), item.id.clone())) {
                merged.push(item);
            }
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Query;
    use axum::http::StatusCode;
    use axum::routing::{get, post};
    use axum::Router;
    use std::collections::HashMap;
    use std::io::Write;

    #[test]
    fn parses_bsplayer_podnapisi_and_subdl_fixtures() {
        let bsp_xml = r#"<?xml version="1.0" encoding="utf-8"?>
<SOAP-ENV:Envelope xmlns:SOAP-ENV="http://schemas.xmlsoap.org/soap/envelope/">
  <SOAP-ENV:Body>
    <ns1:searchSubtitlesResponse>
      <return>
        <result><status>200</status></result>
        <data>
          <item>
            <subID>9911</subID>
            <subName>Matrix.1999.1080p.BluRay.x264-GROUP.srt</subName>
            <subFormat>srt</subFormat>
            <subLang>spa</subLang>
            <subDownloads>42</subDownloads>
            <subRating>9.5</subRating>
            <subDownloadLink>http://127.0.0.1/dl/9911.gz</subDownloadLink>
          </item>
        </data>
      </return>
    </ns1:searchSubtitlesResponse>
  </SOAP-ENV:Body>
</SOAP-ENV:Envelope>"#;
        let bsp_items = bsplayer::parse_bsplayer_search_xml(bsp_xml, "spa").expect("bsplayer xml");
        assert_eq!(bsp_items.len(), 1);
        assert_eq!(bsp_items[0].provider, "bsplayer");
        assert_eq!(bsp_items[0].id, "9911");
        assert_eq!(bsp_items[0].matched_by, "moviehash");

        let pod_xml = r#"<?xml version="1.0" encoding="utf-8"?>
<results>
  <subtitle>
    <id>5544</id>
    <title>The Matrix</title>
    <release>The.Matrix.1999.1080p.BluRay.x264-SPARKS</release>
    <downloads>1500</downloads>
    <rating>8.8</rating>
    <flags>u</flags>
    <url>http://127.0.0.1/subtitles/5544</url>
  </subtitle>
</results>"#;
        let pod_items =
            podnapisi::parse_podnapisi_xml(pod_xml, "http://127.0.0.1", "spa").expect("podnapisi");
        assert_eq!(pod_items.len(), 1);
        assert_eq!(pod_items[0].provider, "podnapisi");
        assert_eq!(
            pod_items[0].download_link,
            "http://127.0.0.1/subtitles/5544/download"
        );

        let subdl_json = br#"{
          "status": true,
          "subtitles": [
            {
              "release_name": "The.Matrix.1999.1080p.BluRay.x264",
              "name": "The Matrix Spanish",
              "lang": "spanish",
              "url": "/subtitle/abc123.zip",
              "hi": false
            }
          ]
        }"#;
        let subdl_items =
            subdl::parse_subdl_json(subdl_json, "http://127.0.0.1", "spa", true).expect("subdl");
        assert_eq!(subdl_items.len(), 1);
        assert_eq!(subdl_items[0].provider, "subdl");
        assert_eq!(
            subdl_items[0].download_link,
            "http://127.0.0.1/subtitle/abc123.zip"
        );
    }

    #[tokio::test]
    async fn parallel_search_aggregates_and_tolerates_partial_failures() {
        let app = Router::new()
            .route(
                "/search/{*rest}",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"[{
                            "IDSubtitleFile": "os-1",
                            "SubFileName": "Movie.2024.1080p.WEB-DL.srt",
                            "MovieReleaseName": "Movie.2024.1080p.WEB-DL-FLUX",
                            "SubLanguageID": "spa",
                            "SubFormat": "srt",
                            "SubDownloadLink": "http://127.0.0.1/os-1.gz",
                            "SubDownloadsCnt": "100",
                            "SubRating": "9.0",
                            "MatchedBy": "moviehash"
                        }]"#,
                    )
                }),
            )
            .route(
                "/bsplayer.php",
                post(|body: String| async move {
                    if body.contains("logIn") {
                        (
                            StatusCode::OK,
                            "<SOAP-ENV:Envelope><SOAP-ENV:Body><return><result><status>200</status></result><data>tok123</data></return></SOAP-ENV:Body></SOAP-ENV:Envelope>",
                        )
                    } else {
                        (
                            StatusCode::OK,
                            "<SOAP-ENV:Envelope><SOAP-ENV:Body><return><data><item><subID>bsp-1</subID><subName>Movie.2024.1080p.WEB-DL-FLUX.srt</subName><subLang>spa</subLang><subDownloadLink>http://127.0.0.1/bsp-1.gz</subDownloadLink><subDownloads>10</subDownloads></item></data></return></SOAP-ENV:Body></SOAP-ENV:Envelope>",
                        )
                    }
                }),
            )
            .route(
                "/subtitles/search/old",
                get(|| async {
                    (StatusCode::INTERNAL_SERVER_ERROR, "simulated podnapisi outage")
                }),
            )
            .route(
                "/api/v1/subtitles",
                get(|Query(q): Query<HashMap<String, String>>| async move {
                    if q.get("api_key").map(String::as_str) == Some("test-key") {
                        (
                            StatusCode::OK,
                            r#"{"status":true,"subtitles":[{"release_name":"Movie.2024.1080p.WEB-DL-FLUX","name":"Movie Spanish","lang":"spanish","url":"/dl/subdl-1.zip","hi":false}]}"#,
                        )
                    } else {
                        (StatusCode::UNAUTHORIZED, "{}")
                    }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server_handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let base = format!("http://{addr}");
        let mut temp_video = tempfile::NamedTempFile::new().expect("temp video");
        let dummy_video = vec![0x42u8; 256 * 1024];
        temp_video.write_all(&dummy_video).expect("write video");

        let providers: Vec<Box<dyn SubtitleProvider>> = vec![
            Box::new(opensubtitles::OpenSubtitlesProvider::with_base_url(&base)),
            Box::new(bsplayer::BsplayerProvider::with_base_url(format!(
                "{base}/bsplayer.php"
            ))),
            Box::new(podnapisi::PodnapisiProvider::with_base_url(&base)),
            Box::new(subdl::SubdlProvider::with_base_urls(
                &base,
                &base,
                Some("test-key".to_string()),
            )),
            // Sin clave: debe omitirse limpiamente
            Box::new(subdl::SubdlProvider::with_base_urls(&base, &base, None)),
        ];

        let mut blacklisted = HashSet::new();
        blacklisted.insert(("bsplayer".to_string(), "bsp-1".to_string()));

        let candidates = crate::services::SubtitleService::search_subtitles_scored_with_providers(
            &providers,
            Some(temp_video.path()),
            Some("Movie.2024.1080p.WEB-DL-FLUX"),
            "Movie",
            Some(2024),
            Some("tt1234567"),
            true,
            None,
            "spa",
            &crate::services::subtitles::scorer::SubtitlePreferences::default(),
            &blacklisted,
            None,
        )
        .await
        .expect("scored search");

        server_handle.abort();

        let provider_ids: Vec<&str> = candidates.iter().map(|c| c.provider.as_str()).collect();
        assert!(provider_ids.contains(&"opensubtitles"));
        assert!(provider_ids.contains(&"subdl"));
        // bsp-1 estaba en lista negra por (provider, id)
        assert!(!provider_ids.contains(&"bsplayer"));
    }
}
