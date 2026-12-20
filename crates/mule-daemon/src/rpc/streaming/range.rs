// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Servicio de archivos de vídeo locales con soporte completo de cabeceras HTTP `Range`
//! (`206 Partial Content`) para reproducción instantánea y búsqueda temporal (*seek*).

use std::io::SeekFrom;
use std::path::Path;
use std::time::UNIX_EPOCH;

use axum::{
    body::Body,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use bytes::{Bytes, BytesMut};
use futures_util::stream;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

/// Tamaño de bloque de lectura secuencial al emitir vídeo por HTTP (512 KiB).
const STREAM_CHUNK_SIZE_BYTES: usize = 512 * 1024;

/// Directiva de caché privada para archivos de vídeo completados (1 hora).
const STREAM_CACHE_CONTROL: &str = "private, max-age=3600";

/// Construye un `ETag` débil estable a partir del tamaño y la fecha de modificación del archivo.
fn build_file_etag(size_bytes: u64, modified_ms: u128) -> String {
    format!("W/\"{size_bytes:x}-{modified_ms:x}\"")
}

/// Comprueba si una cabecera `If-None-Match` coincide con el `ETag` actual.
fn if_none_match_matches(header_val: &str, etag: &str) -> bool {
    let target = header_val.trim();
    if target == "*" {
        return true;
    }
    target.split(',').any(|token| {
        let cand = token.trim();
        cand == etag || cand.strip_prefix("W/") == etag.strip_prefix("W/")
    })
}

/// Representa un rango de bytes inclusivo `[start, end]` validado sobre un archivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

impl ByteRange {
    /// Longitud total del segmento en bytes.
    pub fn len(&self) -> u64 {
        self.end.saturating_sub(self.start).saturating_add(1)
    }

    /// Indica si el rango no contiene bytes.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Analiza una cabecera HTTP `Range: bytes=...` respecto al tamaño total `total_len`.
/// Devuelve `None` si la cabecera está mal formada o fuera de límites.
pub fn parse_byte_range(range_header: &str, total_len: u64) -> Option<ByteRange> {
    if total_len == 0 {
        return None;
    }
    let spec = range_header.trim().strip_prefix("bytes=")?;
    // Solo se procesa el primer rango (los navegadores envían un único intervalo).
    let first = spec.split(',').next()?.trim();
    let (raw_start, raw_end) = first.split_once('-')?;
    let start_s = raw_start.trim();
    let end_s = raw_end.trim();

    if start_s.is_empty() {
        // Rango sufijo: `bytes=-N` (últimos N bytes).
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total_len.saturating_sub(suffix);
        return Some(ByteRange {
            start,
            end: total_len - 1,
        });
    }

    let start: u64 = start_s.parse().ok()?;
    if start >= total_len {
        return None;
    }

    let end = if end_s.is_empty() {
        total_len - 1
    } else {
        let parsed_end: u64 = end_s.parse().ok()?;
        if parsed_end < start {
            return None;
        }
        parsed_end.min(total_len - 1)
    };

    Some(ByteRange { start, end })
}

/// Determina el tipo MIME adecuado para un archivo de vídeo nativo.
pub fn video_mime_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("mp4" | "m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        Some("ogv") => "video/ogg",
        Some("mkv") => "video/x-matroska",
        Some("avi") => "video/x-msvideo",
        _ => "application/octet-stream",
    }
}

/// Sirve el archivo de vídeo en `path` respetando las cabeceras HTTP `Range`, `If-Range`
/// e `If-None-Match` con caché privada para evitar relecturas innecesarias del navegador.
pub async fn serve_video_with_range(path: &Path, size_bytes: u64, headers: &HeaderMap) -> Response {
    let mime = video_mime_for_path(path);
    let mut file = match tokio::fs::File::open(path).await {
        Ok(f) => f,
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "Error abriendo archivo de vídeo");
            return StatusCode::NOT_FOUND.into_response();
        }
    };

    let modified_ms = file
        .metadata()
        .await
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let etag = build_file_etag(size_bytes, modified_ms);

    let range_hdr = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let if_none_match = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok());
    let if_range = headers.get(header::IF_RANGE).and_then(|v| v.to_str().ok());

    if range_hdr.is_none() {
        if let Some(inm) = if_none_match {
            if if_none_match_matches(inm, &etag) {
                return (
                    StatusCode::NOT_MODIFIED,
                    [
                        (header::ETAG, etag),
                        (header::CACHE_CONTROL, STREAM_CACHE_CONTROL.to_string()),
                    ],
                )
                    .into_response();
            }
        }
    }

    // Según RFC 9110, si `If-Range` no coincide con el `ETag`, se sirve el recurso completo (200).
    let effective_range_hdr = match (range_hdr, if_range) {
        (Some(_), Some(ir)) if !if_none_match_matches(ir, &etag) => None,
        (Some(r), _) => Some(r),
        (None, _) => None,
    };

    let (status, range) = match effective_range_hdr {
        Some(raw) => match parse_byte_range(raw, size_bytes) {
            Some(r) => (StatusCode::PARTIAL_CONTENT, r),
            None => {
                return (
                    StatusCode::RANGE_NOT_SATISFIABLE,
                    [(header::CONTENT_RANGE, format!("bytes */{size_bytes}"))],
                )
                    .into_response();
            }
        },
        None => {
            if size_bytes == 0 {
                return (
                    StatusCode::OK,
                    [
                        (header::CONTENT_TYPE, mime.to_string()),
                        (header::ACCEPT_RANGES, "bytes".to_string()),
                        (header::CONTENT_LENGTH, "0".to_string()),
                        (header::ETAG, etag),
                        (header::CACHE_CONTROL, STREAM_CACHE_CONTROL.to_string()),
                    ],
                    Body::empty(),
                )
                    .into_response();
            }
            (
                StatusCode::OK,
                ByteRange {
                    start: 0,
                    end: size_bytes - 1,
                },
            )
        }
    };

    if range.start > 0 {
        if let Err(e) = file.seek(SeekFrom::Start(range.start)).await {
            tracing::warn!(path = %path.display(), error = %e, "Error posicionando lectura de vídeo");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    }

    let content_len = range.len();
    let body_stream = stream::unfold((file, content_len), |(mut file, remaining)| async move {
        if remaining == 0 {
            return None;
        }
        let to_read = (remaining as usize).min(STREAM_CHUNK_SIZE_BYTES);
        let mut buf = BytesMut::with_capacity(to_read);
        match file.read_buf(&mut buf).await {
            Ok(0) => None,
            Ok(n) => Some((
                Ok::<Bytes, std::io::Error>(buf.freeze()),
                (file, remaining.saturating_sub(n as u64)),
            )),
            Err(e) => Some((Err(e), (file, 0))),
        }
    });

    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, content_len.to_string())
        .header(header::ETAG, etag)
        .header(header::CACHE_CONTROL, STREAM_CACHE_CONTROL);

    if status == StatusCode::PARTIAL_CONTENT {
        builder = builder.header(
            header::CONTENT_RANGE,
            format!("bytes {}-{}/{}", range.start, range.end, size_bytes),
        );
    }

    match builder.body(Body::from_stream(body_stream)) {
        Ok(resp) => resp,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
