// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Detección de subtítulos acompañantes (`.srt` / `.vtt`) junto al archivo de vídeo
//! y conversión al vuelo desde SubRip (`.srt`) hacia WebVTT (`text/vtt`).

use std::path::{Path, PathBuf};

use serde::Serialize;

/// Límite máximo de tamaño permitido al leer un archivo de subtítulos en memoria (16 MiB).
const MAX_SUBTITLE_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Metadatos públicos de una pista de subtítulos detectada junto al vídeo.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleTrackInfo {
    /// Identificador estable dentro del directorio del vídeo (nombre de archivo).
    pub id: String,
    /// Etiqueta legible para el selector del reproductor (p. ej. «Español»).
    pub label: String,
    /// Código de idioma ISO-639-1 estimado (p. ej. `"es"`, `"en"`, `"und"`).
    pub lang: String,
    /// Ruta local al archivo de subtítulos (no serializada en respuestas JSON).
    #[serde(skip_serializing)]
    pub path: PathBuf,
}

/// Descubre los archivos `.srt` y `.vtt` acompañantes que comparten el prefijo del vídeo.
pub async fn discover_companion_subtitles(video_path: &Path) -> Vec<SubtitleTrackInfo> {
    let owned = video_path.to_path_buf();
    tokio::task::spawn_blocking(move || discover_companion_subtitles_sync(&owned))
        .await
        .unwrap_or_default()
}

/// Implementación síncrona reutilizable en pruebas unitarias.
pub fn discover_companion_subtitles_sync(video_path: &Path) -> Vec<SubtitleTrackInfo> {
    let Some(parent) = video_path.parent() else {
        return Vec::new();
    };
    let Some(video_stem) = video_path.file_stem().and_then(|s| s.to_str()) else {
        return Vec::new();
    };
    let video_stem_lower = video_stem.to_ascii_lowercase();

    let Ok(entries) = std::fs::read_dir(parent) else {
        return Vec::new();
    };

    let mut tracks = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        let ext_lower = ext.to_ascii_lowercase();
        if ext_lower != "srt" && ext_lower != "vtt" {
            continue;
        }
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(sub_stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let sub_stem_lower = sub_stem.to_ascii_lowercase();

        // Coincidencia exacta o sufijo de idioma tras punto/guion (p. ej. `Pelicula.es.srt`).
        let matches = sub_stem_lower == video_stem_lower
            || sub_stem_lower.starts_with(&format!("{video_stem_lower}."))
            || sub_stem_lower.starts_with(&format!("{video_stem_lower}-"))
            || sub_stem_lower.starts_with(&format!("{video_stem_lower}_"));
        if !matches {
            continue;
        }

        let suffix = sub_stem
            .get(video_stem.len()..)
            .unwrap_or("")
            .trim_start_matches(['.', '-', '_']);
        let (lang, label) = classify_subtitle_language(suffix);

        tracks.push(SubtitleTrackInfo {
            id: file_name.to_string(),
            label,
            lang,
            path,
        });
    }

    // Priorizar pistas en español primero y ordenar alfabéticamente el resto.
    tracks.sort_by(|a, b| {
        let a_es = a.lang == "es";
        let b_es = b.lang == "es";
        b_es.cmp(&a_es).then_with(|| a.label.cmp(&b.label))
    });
    tracks
}

/// Carga una pista por su identificador (validado contra la lista descubierta) y la convierte a WebVTT.
pub async fn load_subtitle_as_vtt(video_path: &Path, track_id: &str) -> Option<String> {
    let tracks = discover_companion_subtitles(video_path).await;
    let target = tracks.into_iter().find(|t| t.id == track_id)?;

    let meta = tokio::fs::metadata(&target.path).await.ok()?;
    if meta.len() > MAX_SUBTITLE_FILE_BYTES {
        return None;
    }

    let bytes = tokio::fs::read(&target.path).await.ok()?;
    let ext = target
        .path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());

    match ext.as_deref() {
        Some("vtt") => Some(normalize_vtt(&bytes)),
        Some("ass" | "ssa") => Some(ass_to_webvtt(&bytes)),
        _ => Some(srt_to_webvtt(&bytes)),
    }
}

/// Convierte el contenido binario de un archivo SubRip (`.srt`) en una cadena WebVTT válida.
pub fn srt_to_webvtt(srt_bytes: &[u8]) -> String {
    let raw = decode_subtitle_bytes(srt_bytes);
    let normalized = raw
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");

    let mut out = String::with_capacity(normalized.len() + 16);
    out.push_str("WEBVTT\n\n");

    for line in normalized.lines() {
        if line.contains("-->") {
            let converted = convert_srt_timestamp_line(line);
            out.push_str(&converted);
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }

    out
}

fn normalize_vtt(vtt_bytes: &[u8]) -> String {
    let raw = decode_subtitle_bytes(vtt_bytes);
    let clean = raw
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    if clean.starts_with("WEBVTT") {
        clean
    } else {
        format!("WEBVTT\n\n{clean}")
    }
}

fn decode_subtitle_bytes(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        // Respaldo ISO-8859-1 / Windows-1252 habitual en subtítulos antiguos.
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

fn convert_srt_timestamp_line(line: &str) -> String {
    if let Some((left, right)) = line.split_once("-->") {
        let left_vtt = left.trim().replace(',', ".");
        let right_vtt = right.trim().replace(',', ".");
        format!("{left_vtt} --> {right_vtt}")
    } else {
        line.to_string()
    }
}

/// Convierte el contenido binario de un archivo ASS/SSA en WebVTT, filtrando avisos ocultos y dibujos vectoriales.
pub fn ass_to_webvtt(ass_bytes: &[u8]) -> String {
    let raw = decode_subtitle_bytes(ass_bytes);
    let normalized = raw
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");

    let mut in_events = false;
    let mut start_idx: usize = 1;
    let mut end_idx: usize = 2;
    let mut text_idx: usize = 9;
    let mut cues: Vec<(String, String, String)> = Vec::new();

    for line in normalized.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(';') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_events = trimmed.eq_ignore_ascii_case("[Events]");
            continue;
        }
        if !in_events {
            continue;
        }

        if let Some(rest) = strip_ascii_prefix_ignore_case(trimmed, "Format:") {
            let cols: Vec<&str> = rest.split(',').map(str::trim).collect();
            for (idx, col) in cols.iter().enumerate() {
                if col.eq_ignore_ascii_case("Start") {
                    start_idx = idx;
                } else if col.eq_ignore_ascii_case("End") {
                    end_idx = idx;
                } else if col.eq_ignore_ascii_case("Text") {
                    text_idx = idx;
                }
            }
            continue;
        }

        let Some(payload) = strip_ascii_prefix_ignore_case(trimmed, "Dialogue:") else {
            continue;
        };

        let fields: Vec<&str> = payload.splitn(text_idx + 1, ',').collect();
        let (Some(raw_start), Some(raw_end), Some(raw_text)) = (
            fields.get(start_idx),
            fields.get(end_idx),
            fields.get(text_idx),
        ) else {
            continue;
        };

        let (Some(start_vtt), Some(end_vtt)) =
            (ass_time_to_vtt(raw_start), ass_time_to_vtt(raw_end))
        else {
            continue;
        };
        if start_vtt == end_vtt {
            continue;
        }

        if is_hidden_or_drawing_ass_text(raw_text) {
            continue;
        }

        let clean_text = clean_ass_text_to_vtt(raw_text);
        if clean_text.is_empty() {
            continue;
        }
        cues.push((start_vtt, end_vtt, clean_text));
    }

    cues.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    cues.dedup();

    let mut out = String::with_capacity(cues.len().saturating_mul(64) + 16);
    out.push_str("WEBVTT\n\n");
    for (start, end, text) in cues {
        out.push_str(&start);
        out.push_str(" --> ");
        out.push_str(&end);
        out.push('\n');
        out.push_str(&text);
        out.push_str("\n\n");
    }
    out
}

fn strip_ascii_prefix_ignore_case<'a>(input: &'a str, prefix: &str) -> Option<&'a str> {
    if input.len() < prefix.len() {
        return None;
    }
    let (head, tail) = input.split_at(prefix.len());
    if head.eq_ignore_ascii_case(prefix) {
        Some(tail)
    } else {
        None
    }
}

fn ass_time_to_vtt(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let mut parts = trimmed.split(':');
    let hours_str = parts.next()?;
    let mins_str = parts.next()?;
    let secs_part = parts.next()?;
    if parts.next().is_some() {
        return None;
    }

    let (secs_str, cs_str) = secs_part.split_once('.')?;
    let hours: u32 = hours_str.parse().ok()?;
    let mins: u32 = mins_str.parse().ok()?;
    let secs: u32 = secs_str.parse().ok()?;
    let cs_trimmed = cs_str.trim();
    if cs_trimmed.is_empty()
        || cs_trimmed.len() > 3
        || !cs_trimmed.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let millis: u32 = match cs_trimmed.len() {
        1 => cs_trimmed.parse::<u32>().ok()? * 100,
        2 => cs_trimmed.parse::<u32>().ok()? * 10,
        _ => cs_trimmed.parse::<u32>().ok()?,
    };
    if mins >= 60 || secs >= 60 || millis >= 1000 {
        return None;
    }

    Some(format!("{hours:02}:{mins:02}:{secs:02}.{millis:03}"))
}

/// Detecta líneas ASS ocultadas intencionadamente (p. ej. avisos trampa de fansubs) o bloques de dibujo vectorial (`\p1`..`\p9`).
fn is_hidden_or_drawing_ass_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let has_fade_or_anim =
        lower.contains("\\t(") || lower.contains("\\fad(") || lower.contains("\\fade(");

    let mut rest = text;
    while let Some(open_idx) = rest.find('{') {
        let after_open = &rest[open_idx + 1..];
        let Some(close_idx) = after_open.find('}') else {
            break;
        };
        let block = &after_open[..close_idx];
        for raw_tag in block.split('\\') {
            let tag = raw_tag.trim();
            if tag.is_empty() {
                continue;
            }
            let tag_lower = tag.to_ascii_lowercase();

            // Escala horizontal o vertical a cero (`\fscx0`, `\fscy0`, `\fscx0.0`).
            if let Some(val) = tag_lower
                .strip_prefix("fscx")
                .or_else(|| tag_lower.strip_prefix("fscy"))
            {
                let num_str: String = val
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
                    .collect();
                if let Ok(parsed) = num_str.parse::<f64>() {
                    if parsed == 0.0 {
                        return true;
                    }
                }
            }

            // Recorte rectangular vacío (`\clip(0,0,0,0)`).
            if let Some(inner) = tag_lower.strip_prefix("clip(") {
                if let Some(end_paren) = inner.find(')') {
                    let coords: String = inner[..end_paren]
                        .chars()
                        .filter(|c| !c.is_ascii_whitespace())
                        .collect();
                    if coords == "0,0,0,0" {
                        return true;
                    }
                }
            }

            // Transparencia total estática (`\alpha&HFF&` o `\1a&HFF&`) sin animación de entrada.
            if !has_fade_or_anim {
                let normalized_alpha = tag_lower.trim_end_matches('&');
                if normalized_alpha == "alpha&hff" || normalized_alpha == "1a&hff" {
                    return true;
                }
            }

            // Dibujo vectorial ASS (`\p1`..`\p9`, sin confundir con `\pos`, `\pbo` o `\p0`).
            if let Some(rest_p) = tag_lower.strip_prefix('p') {
                if rest_p.len() == 1 && matches!(rest_p.as_bytes()[0], b'1'..=b'9') {
                    return true;
                }
            }
        }
        rest = &after_open[close_idx + 1..];
    }

    false
}

fn clean_ass_text_to_vtt(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut italic_open = false;
    let mut bold_open = false;
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '{' {
            let mut block = String::new();
            let mut closed = false;
            for inner in chars.by_ref() {
                if inner == '}' {
                    closed = true;
                    break;
                }
                block.push(inner);
            }
            if !closed {
                continue;
            }
            for raw_tag in block.split('\\') {
                let tag = raw_tag.trim().to_ascii_lowercase();
                if tag.is_empty() {
                    continue;
                }
                if tag == "i1" {
                    if !italic_open {
                        out.push_str("<i>");
                        italic_open = true;
                    }
                } else if tag == "i0" {
                    if italic_open {
                        out.push_str("</i>");
                        italic_open = false;
                    }
                } else if tag == "b1" || tag == "b700" || tag == "b800" || tag == "b900" {
                    if !bold_open {
                        out.push_str("<b>");
                        bold_open = true;
                    }
                } else if tag == "b0" {
                    if bold_open {
                        out.push_str("</b>");
                        bold_open = false;
                    }
                } else if tag == "r" || tag.starts_with("r(") {
                    if italic_open {
                        out.push_str("</i>");
                        italic_open = false;
                    }
                    if bold_open {
                        out.push_str("</b>");
                        bold_open = false;
                    }
                }
            }
            continue;
        }

        if ch == '\\' {
            match chars.peek().copied() {
                Some('N') | Some('n') => {
                    chars.next();
                    out.push('\n');
                    continue;
                }
                Some('h') => {
                    chars.next();
                    out.push(' ');
                    continue;
                }
                _ => {}
            }
        }

        out.push(ch);
    }

    if italic_open {
        out.push_str("</i>");
    }
    if bold_open {
        out.push_str("</b>");
    }

    let trimmed = out.trim().to_string();
    let visible = trimmed
        .replace("<i>", "")
        .replace("</i>", "")
        .replace("<b>", "")
        .replace("</b>", "");
    if visible.trim().is_empty() {
        String::new()
    } else {
        trimmed
    }
}

fn classify_subtitle_language(suffix: &str) -> (String, String) {
    let lower = suffix.to_ascii_lowercase();
    let token = lower.split(['.', '-', '_']).next().unwrap_or("");
    match token {
        "es" | "spa" | "esp" | "castellano" | "espanol" | "español" => {
            ("es".to_string(), "Español".to_string())
        }
        "en" | "eng" | "english" | "ingles" => ("en".to_string(), "Inglés".to_string()),
        "fr" | "fre" | "fra" | "french" => ("fr".to_string(), "Francés".to_string()),
        "de" | "ger" | "deu" | "german" => ("de".to_string(), "Alemán".to_string()),
        "it" | "ita" | "italian" => ("it".to_string(), "Italiano".to_string()),
        "pt" | "por" | "portuguese" => ("pt".to_string(), "Portugués".to_string()),
        "forced" | "forzados" => ("es".to_string(), "Forzados".to_string()),
        "" => ("und".to_string(), "Subtítulos".to_string()),
        other => (other.to_string(), format!("Subtítulos ({suffix})")),
    }
}
