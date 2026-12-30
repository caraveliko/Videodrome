// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

//! Extractor unificado de subtítulos para respuestas planas, `.gz` y `.zip` con límites acotados.

use flate2::read::{DeflateDecoder, GzDecoder};
use std::io::Read;

use super::srt::decode_subtitle_bytes;

/// Tamaño máximo permitido para el archivo comprimido descargado (16 MiB).
pub const MAX_SUBTITLE_ARCHIVE_BYTES: usize = 16 * 1024 * 1024;
/// Tamaño máximo permitido para el subtítulo descomprimido (4 MiB).
pub const MAX_SUBTITLE_DECOMPRESSED_BYTES: u64 = 4 * 1024 * 1024;
/// Número máximo de entradas inspeccionadas dentro de un archivo ZIP.
const MAX_ZIP_ENTRIES: usize = 64;

const ZIP_LOCAL_HEADER_SIG: [u8; 4] = [0x50, 0x4b, 0x03, 0x04];
const ZIP_CENTRAL_DIR_SIG: [u8; 4] = [0x50, 0x4b, 0x01, 0x02];
const ZIP_EOCD_SIG: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
const ZIP_METHOD_STORED: u16 = 0;
const ZIP_METHOD_DEFLATE: u16 = 8;

/// Extrae y decodifica a UTF-8 el texto de un subtítulo desde bytes planos, `.gz` o `.zip`.
pub fn extract_subtitle_text(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() > MAX_SUBTITLE_ARCHIVE_BYTES {
        return Err("La respuesta de subtítulo supera el límite máximo de 16 MiB".to_string());
    }

    if bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        let gz = GzDecoder::new(bytes);
        let mut out = Vec::new();
        gz.take(MAX_SUBTITLE_DECOMPRESSED_BYTES + 1)
            .read_to_end(&mut out)
            .map_err(|e| format!("Fallo descomprimiendo gzip: {e}"))?;
        if out.len() as u64 > MAX_SUBTITLE_DECOMPRESSED_BYTES {
            return Err("Subtítulo gzip supera el límite de 4 MiB".to_string());
        }
        return Ok(decode_subtitle_bytes(&out));
    }

    if bytes.len() >= 4 && bytes[0..4] == ZIP_LOCAL_HEADER_SIG {
        let extracted = extract_best_srt_from_zip(bytes)?;
        return Ok(decode_subtitle_bytes(&extracted));
    }

    if bytes.len() as u64 > MAX_SUBTITLE_DECOMPRESSED_BYTES {
        return Err("Subtítulo plano supera el límite de 4 MiB".to_string());
    }

    Ok(decode_subtitle_bytes(bytes))
}

fn read_u16_le(buf: &[u8], offset: usize) -> Option<u16> {
    let slice = buf.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(buf: &[u8], offset: usize) -> Option<u32> {
    let slice = buf.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn is_ignored_zip_entry(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.ends_with('/')
        || lower.starts_with("__macosx/")
        || lower.rsplit('/').next().unwrap_or("").starts_with("._")
}

fn score_zip_entry_name(name: &str) -> i32 {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".srt") {
        let mut score = 100;
        if lower.contains("spa") || lower.contains(".es.") || lower.contains("spanish") {
            score += 20;
        }
        score
    } else if lower.ends_with(".vtt") || lower.ends_with(".sub") || lower.ends_with(".txt") {
        10
    } else {
        0
    }
}

fn extract_best_srt_from_zip(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let eocd_pos = bytes
        .windows(4)
        .rposition(|w| w == ZIP_EOCD_SIG)
        .ok_or_else(|| "Archivo ZIP inválido: sin directorio central".to_string())?;

    let cd_offset = read_u32_le(bytes, eocd_pos + 16)
        .ok_or_else(|| "Archivo ZIP inválido: offset de directorio central".to_string())?
        as usize;
    let total_entries = read_u16_le(bytes, eocd_pos + 10)
        .ok_or_else(|| "Archivo ZIP inválido: contador de entradas".to_string())?
        as usize;

    let mut pos = cd_offset;
    let mut best: Option<(i32, Vec<u8>)> = None;

    for _ in 0..total_entries.min(MAX_ZIP_ENTRIES) {
        if bytes.get(pos..pos + 4) != Some(&ZIP_CENTRAL_DIR_SIG) {
            break;
        }
        let method = read_u16_le(bytes, pos + 10).unwrap_or(u16::MAX);
        let compressed_size = read_u32_le(bytes, pos + 20).unwrap_or(0) as usize;
        let uncompressed_size = read_u32_le(bytes, pos + 24).unwrap_or(0) as u64;
        let name_len = read_u16_le(bytes, pos + 28).unwrap_or(0) as usize;
        let extra_len = read_u16_le(bytes, pos + 30).unwrap_or(0) as usize;
        let comment_len = read_u16_le(bytes, pos + 32).unwrap_or(0) as usize;
        let local_offset = read_u32_le(bytes, pos + 42).unwrap_or(0) as usize;

        let name_start = pos + 46;
        let name_end = name_start.saturating_add(name_len);
        let next_pos = name_end
            .saturating_add(extra_len)
            .saturating_add(comment_len);

        if let Some(name_bytes) = bytes.get(name_start..name_end) {
            let name = String::from_utf8_lossy(name_bytes);
            if !is_ignored_zip_entry(&name)
                && uncompressed_size <= MAX_SUBTITLE_DECOMPRESSED_BYTES
                && (method == ZIP_METHOD_STORED || method == ZIP_METHOD_DEFLATE)
            {
                let priority = score_zip_entry_name(&name);
                if priority > 0 {
                    if let Ok(data) =
                        decompress_zip_local_entry(bytes, local_offset, method, compressed_size)
                    {
                        let replace = match &best {
                            None => true,
                            Some((best_prio, best_data)) => {
                                priority > *best_prio
                                    || (priority == *best_prio && data.len() > best_data.len())
                            }
                        };
                        if replace {
                            best = Some((priority, data));
                        }
                    }
                }
            }
        }
        pos = next_pos;
    }

    best.map(|(_, data)| data)
        .ok_or_else(|| "El archivo ZIP no contiene ningún subtítulo válido".to_string())
}

fn decompress_zip_local_entry(
    bytes: &[u8],
    local_offset: usize,
    method: u16,
    compressed_size: usize,
) -> Result<Vec<u8>, String> {
    if bytes.get(local_offset..local_offset + 4) != Some(&ZIP_LOCAL_HEADER_SIG) {
        return Err("Cabecera local ZIP inválida".to_string());
    }
    let name_len = read_u16_le(bytes, local_offset + 26).unwrap_or(0) as usize;
    let extra_len = read_u16_le(bytes, local_offset + 28).unwrap_or(0) as usize;
    let data_start = local_offset
        .saturating_add(30)
        .saturating_add(name_len)
        .saturating_add(extra_len);
    let data_end = data_start.saturating_add(compressed_size);
    let payload = bytes
        .get(data_start..data_end)
        .ok_or_else(|| "Entrada ZIP truncada".to_string())?;

    if method == ZIP_METHOD_STORED {
        if payload.len() as u64 > MAX_SUBTITLE_DECOMPRESSED_BYTES {
            return Err("Entrada ZIP supera el límite de 4 MiB".to_string());
        }
        return Ok(payload.to_vec());
    }

    let mut out = Vec::new();
    let decoder = DeflateDecoder::new(payload);
    decoder
        .take(MAX_SUBTITLE_DECOMPRESSED_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(|e| format!("Fallo descomprimiendo entrada ZIP: {e}"))?;
    if out.len() as u64 > MAX_SUBTITLE_DECOMPRESSED_BYTES {
        return Err("Entrada ZIP descomprimida supera el límite de 4 MiB".to_string());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::{DeflateEncoder, GzEncoder};
    use flate2::Compression;
    use std::io::Write;

    fn build_minimal_zip(entries: &[(&str, &[u8], u16)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central_dir = Vec::new();

        for (name, content, method) in entries {
            let local_offset = out.len() as u32;
            let compressed = if *method == ZIP_METHOD_DEFLATE {
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                enc.write_all(content).expect("deflate write");
                enc.finish().expect("deflate finish")
            } else {
                content.to_vec()
            };
            let name_bytes = name.as_bytes();

            // Local file header
            out.extend_from_slice(&ZIP_LOCAL_HEADER_SIG);
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            out.extend_from_slice(&(content.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&compressed);

            // Central directory header
            central_dir.extend_from_slice(&ZIP_CENTRAL_DIR_SIG);
            central_dir.extend_from_slice(&20u16.to_le_bytes());
            central_dir.extend_from_slice(&20u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&method.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u32.to_le_bytes());
            central_dir.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            central_dir.extend_from_slice(&(content.len() as u32).to_le_bytes());
            central_dir.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u32.to_le_bytes());
            central_dir.extend_from_slice(&local_offset.to_le_bytes());
            central_dir.extend_from_slice(name_bytes);
        }

        let cd_offset = out.len() as u32;
        let cd_size = central_dir.len() as u32;
        out.extend_from_slice(&central_dir);

        // End of central directory
        out.extend_from_slice(&ZIP_EOCD_SIG);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn extracts_plain_gzip_and_zip_subtitles() {
        let srt = "1\n00:00:01,000 --> 00:00:02,000\nHola mundo\n";

        // Plano
        assert_eq!(extract_subtitle_text(srt.as_bytes()).expect("plain"), srt);

        // Gzip
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(srt.as_bytes()).expect("gz write");
        let gz_bytes = gz.finish().expect("gz finish");
        assert_eq!(extract_subtitle_text(&gz_bytes).expect("gzip"), srt);

        // ZIP con readme + srt comprimido con deflate
        let zip_bytes = build_minimal_zip(&[
            ("readme.txt", b"ignorar", ZIP_METHOD_STORED),
            ("pelicula.es.srt", srt.as_bytes(), ZIP_METHOD_DEFLATE),
        ]);
        assert_eq!(extract_subtitle_text(&zip_bytes).expect("zip"), srt);
    }
}
