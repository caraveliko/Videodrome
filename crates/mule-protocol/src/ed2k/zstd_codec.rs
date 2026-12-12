// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Códec puro y acotado de compresión Zstd para bloques compatibles con `PC26`.
//!
//! Reutiliza contextos `ZSTD_CCtx`/`ZSTD_DCtx` por hilo para evitar asignaciones de ~1 MiB
//! por bloque, y protege frente a bombas de descompresión deteniendo la lectura cuando
//! los bytes descomprimidos superan `max_out`.

use std::cell::RefCell;
use std::io::{Cursor, Read};

/// Nivel predeterminado de compresión Zstd (equilibrio óptimo velocidad/ratio).
pub const DEFAULT_ZSTD_LEVEL: i32 = 3;
/// Límite predeterminado de descompresión Zstd por bloque (256 KiB).
pub const ZSTD_MAX_DECOMPRESSED_DEFAULT: usize = 256 * 1024;

/// Errores de compresión o descompresión acotada Zstd.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ZstdCodecError {
    /// Error subyacente del codificador/decodificador Zstd.
    #[error("error de códec Zstd: {0}")]
    Io(String),
    /// El flujo descomprimido supera el límite máximo permitido (bomba de descompresión).
    #[error("carga descomprimida Zstd supera el límite de {limit} bytes")]
    DecompressedExceedsLimit {
        /// Límite configurado en bytes.
        limit: usize,
    },
}

thread_local! {
    /// Compresor Zstd reutilizable por hilo (cachea nivel y contexto interno `ZSTD_CCtx`).
    static TLS_ZSTD_COMPRESSOR: RefCell<Option<(i32, zstd::bulk::Compressor<'static>)>> =
        const { RefCell::new(None) };
    /// Descompresor Zstd reutilizable por hilo (cachea contexto interno `ZSTD_DCtx`).
    static TLS_ZSTD_DECOMPRESSOR: RefCell<Option<zstd::bulk::Decompressor<'static>>> =
        const { RefCell::new(None) };
}

/// Comprime `data` usando Zstd al nivel indicado reutilizando el contexto del hilo.
pub fn compress_zstd_bounded(data: &[u8], level: i32) -> Result<Vec<u8>, ZstdCodecError> {
    TLS_ZSTD_COMPRESSOR.with(|cell| {
        if let Ok(mut slot) = cell.try_borrow_mut() {
            let needs_init = match slot.as_ref() {
                Some((cached_level, _)) => *cached_level != level,
                None => true,
            };
            if needs_init {
                let comp = zstd::bulk::Compressor::new(level)
                    .map_err(|e| ZstdCodecError::Io(e.to_string()))?;
                *slot = Some((level, comp));
            }
            if let Some((_, comp)) = slot.as_mut() {
                return comp
                    .compress(data)
                    .map_err(|e| ZstdCodecError::Io(e.to_string()));
            }
        }
        zstd::bulk::compress(data, level).map_err(|e| ZstdCodecError::Io(e.to_string()))
    })
}

/// Descomprime un flujo Zstd en modo streaming acotado cuando la cabecera no incluye tamaño conocido.
fn decompress_zstd_streaming(data: &[u8], max_out: usize) -> Result<Vec<u8>, ZstdCodecError> {
    let decoder = zstd::stream::read::Decoder::new(Cursor::new(data))
        .map_err(|e| ZstdCodecError::Io(e.to_string()))?;
    let mut limited = decoder.take((max_out as u64).saturating_add(1));
    let mut out = Vec::with_capacity(data.len().min(max_out));
    limited
        .read_to_end(&mut out)
        .map_err(|e| ZstdCodecError::Io(e.to_string()))?;
    if out.len() > max_out {
        return Err(ZstdCodecError::DecompressedExceedsLimit { limit: max_out });
    }
    Ok(out)
}

/// Descomprime `data` con Zstd asegurando que la salida no supere `max_out` bytes.
///
/// Cuando la trama incluye tamaño de contenido en cabecera (caso estándar de `compress_zstd_bounded`),
/// rechaza bombas de descompresión en $O(1)$ antes de asignar memoria y reutiliza `ZSTD_DCtx` por hilo.
pub fn decompress_zstd_bounded(data: &[u8], max_out: usize) -> Result<Vec<u8>, ZstdCodecError> {
    if let Ok(Some(declared_size)) = zstd::zstd_safe::get_frame_content_size(data) {
        if declared_size > max_out as u64 {
            return Err(ZstdCodecError::DecompressedExceedsLimit { limit: max_out });
        }
        let target_len = declared_size as usize;
        return TLS_ZSTD_DECOMPRESSOR.with(|cell| {
            if let Ok(mut slot) = cell.try_borrow_mut() {
                if slot.is_none() {
                    let decomp = zstd::bulk::Decompressor::new()
                        .map_err(|e| ZstdCodecError::Io(e.to_string()))?;
                    *slot = Some(decomp);
                }
                if let Some(decomp) = slot.as_mut() {
                    return decomp
                        .decompress(data, target_len)
                        .map_err(|e| ZstdCodecError::Io(e.to_string()));
                }
            }
            zstd::bulk::decompress(data, target_len)
                .map_err(|e| ZstdCodecError::Io(e.to_string()))
        });
    }

    decompress_zstd_streaming(data, max_out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zstd_roundtrip_and_bomb_protection() {
        let payload = b"bloque repetitivo de prueba eMuleRust 2026 ".repeat(200);
        let compressed = compress_zstd_bounded(&payload, DEFAULT_ZSTD_LEVEL).unwrap();
        assert!(compressed.len() < payload.len());

        let restored = decompress_zstd_bounded(&compressed, payload.len()).unwrap();
        assert_eq!(restored, payload);

        let err = decompress_zstd_bounded(&compressed, 100).unwrap_err();
        assert_eq!(err, ZstdCodecError::DecompressedExceedsLimit { limit: 100 });
    }
}
