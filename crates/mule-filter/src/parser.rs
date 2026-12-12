// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, Read};
use std::net::Ipv4Addr;
use std::str::FromStr;
use std::sync::Arc;
use thiserror::Error;

use crate::interval::{coalesce_ranges, FilterRange};

/// Tamaño máximo permitido para un archivo `ipfilter.dat` (50 MiB).
pub const MAX_FILE_SIZE: u64 = 50 * 1024 * 1024;
/// Longitud máxima permitida por línea en bytes (protege contra líneas sin salto).
pub const MAX_LINE_LEN: usize = 1024;
/// Número máximo de reglas válidas admitidas por importación.
pub const MAX_ENTRIES: usize = 500_000;
/// Número máximo de advertencias acumuladas en el informe de análisis.
const MAX_WARNINGS: usize = 50;
/// Tamaño del búfer de descarte cuando una línea supera `MAX_LINE_LEN`.
const DISCARD_CHUNK_BYTES: usize = 4096;
/// Capacidad inicial del búfer reutilizable de lectura por línea.
const INITIAL_LINE_BUF_CAPACITY: usize = 256;

#[derive(Debug, Error)]
pub enum ParseError {
    #[error(
        "El tamaño del archivo ({0} bytes) supera el máximo permitido ({MAX_FILE_SIZE} bytes)"
    )]
    FileTooLarge(u64),
    #[error("La línea {0} supera la longitud máxima de {MAX_LINE_LEN} bytes")]
    LineTooLong(usize),
    #[error("El número de entradas supera el máximo permitido ({MAX_ENTRIES})")]
    TooManyEntries,
    #[error("Error de E/S: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ParseReport {
    pub total_lines: usize,
    pub comment_or_empty_lines: usize,
    pub valid_entries_parsed: usize,
    pub invalid_lines: usize,
    pub coalesced_count: usize,
    pub final_range_count: usize,
    pub warnings: Vec<String>,
}

/// Lee una única línea acotada a `MAX_LINE_LEN` bytes en `buf` para evitar
/// asignaciones descontroladas ante líneas maliciosas sin salto de línea.
/// Devuelve `Ok(Some(true))` si la línea excedió `MAX_LINE_LEN`, `Ok(Some(false))` si es válida,
/// o `Ok(None)` al alcanzar EOF.
fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
) -> Result<Option<bool>, std::io::Error> {
    buf.clear();
    let mut limited = reader.by_ref().take((MAX_LINE_LEN + 1) as u64);
    let n = limited.read_until(b'\n', buf)?;
    if n == 0 {
        return Ok(None);
    }

    let ended_with_nl = buf.ends_with(b"\n");
    let content_len = if ended_with_nl {
        let mut l = buf.len() - 1;
        if l > 0 && buf[l - 1] == b'\r' {
            l -= 1;
        }
        l
    } else {
        buf.len()
    };

    if content_len > MAX_LINE_LEN {
        if !ended_with_nl {
            // Drenar el resto de la línea sobredimensionada hasta el siguiente `\n` o EOF.
            let mut scratch = [0u8; DISCARD_CHUNK_BYTES];
            loop {
                let available = reader.fill_buf()?;
                if available.is_empty() {
                    break;
                }
                if let Some(pos) = available.iter().position(|&b| b == b'\n') {
                    reader.consume(pos + 1);
                    break;
                }
                let to_consume = available.len().min(scratch.len());
                scratch[..to_consume].copy_from_slice(&available[..to_consume]);
                reader.consume(to_consume);
            }
        }
        return Ok(Some(true));
    }

    buf.truncate(content_len);
    Ok(Some(false))
}

/// Analiza defensivamente un flujo de `ipfilter.dat`.
///
/// Formatos admitidos:
/// 1) Estándar eMule / PeerGuardian:
///    `001.000.000.000 - 001.255.255.255 , 000 , Description`
/// 2) Formato corto:
///    `1.0.0.0 - 1.255.255.255 , Description` (nivel 0 por defecto)
/// 3) CIDR o IP única:
///    `1.2.3.0/24 , 100 , Spam` o `1.2.3.4 , 100 , Spam`
///
/// Las líneas que comienzan por `#`, `//`, `;` se tratan como comentarios.
pub fn parse_ipfilter<R: BufRead>(
    mut reader: R,
) -> Result<(Vec<FilterRange>, ParseReport), ParseError> {
    let mut report = ParseReport::default();
    let mut raw_ranges = Vec::new();
    let mut line_buf = Vec::with_capacity(INITIAL_LINE_BUF_CAPACITY);
    let mut desc_pool: HashMap<String, Arc<str>> = HashMap::new();
    let mut line_num = 0usize;

    while let Some(too_long) = read_bounded_line(&mut reader, &mut line_buf)? {
        line_num += 1;

        if too_long {
            report.invalid_lines += 1;
            if report.warnings.len() < MAX_WARNINGS {
                report.warnings.push(format!(
                    "Línea {line_num}: supera el límite de {MAX_LINE_LEN} bytes"
                ));
            }
            continue;
        }

        report.total_lines += 1;
        let line_cow = String::from_utf8_lossy(&line_buf);
        let trimmed = line_cow.trim();

        // Comentarios o línea vacía
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with("//")
            || trimmed.starts_with(';')
        {
            report.comment_or_empty_lines += 1;
            continue;
        }

        match parse_line(trimmed, &mut desc_pool) {
            Some(range) => {
                if raw_ranges.len() >= MAX_ENTRIES {
                    return Err(ParseError::TooManyEntries);
                }
                raw_ranges.push(range);
                report.valid_entries_parsed += 1;
            }
            None => {
                report.invalid_lines += 1;
                if report.warnings.len() < MAX_WARNINGS {
                    report.warnings.push(format!(
                        "Línea {line_num}: formato ipfilter inválido: '{trimmed}'"
                    ));
                }
            }
        }
    }

    let (merged, coalesced) = coalesce_ranges(raw_ranges);
    report.coalesced_count = coalesced;
    report.final_range_count = merged.len();

    Ok((merged, report))
}

/// Internado de descripciones para reutilizar el mismo `Arc<str>` entre miles de reglas.
#[inline]
fn intern_description(desc: &str, pool: &mut HashMap<String, Arc<str>>) -> Arc<str> {
    if desc.is_empty() {
        return Arc::from("");
    }
    if let Some(existing) = pool.get(desc) {
        return Arc::clone(existing);
    }
    let arc: Arc<str> = Arc::from(desc);
    pool.insert(desc.to_string(), Arc::clone(&arc));
    arc
}

/// Analiza una línea de regla sin crear vectores intermedios en el heap.
fn parse_line(line: &str, desc_pool: &mut HashMap<String, Arc<str>>) -> Option<FilterRange> {
    // Formato: "rango , nivel , descripción" o "rango , descripción" o "rango"
    let (ip_part, rest_opt) = match line.split_once(',') {
        Some((ip, rest)) => (ip.trim(), Some(rest)),
        None => (line.trim(), None),
    };

    let (start_ip, end_ip) = parse_ip_range(ip_part)?;

    let (level, desc_str) = match rest_opt {
        None => (0u32, ""),
        Some(rest) => match rest.split_once(',') {
            None => {
                let second = rest.trim();
                if let Ok(lvl) = second.parse::<u32>() {
                    (lvl, "")
                } else {
                    (0u32, second)
                }
            }
            Some((lvl_part, desc_part)) => {
                let lvl_trimmed = lvl_part.trim();
                let lvl = if lvl_trimmed.is_empty() {
                    0
                } else {
                    lvl_trimmed.parse::<u32>().ok()?
                };
                (lvl, desc_part.trim())
            }
        },
    };

    let (s_u32, e_u32) = {
        let a = u32::from(start_ip);
        let b = u32::from(end_ip);
        if a <= b {
            (a, b)
        } else {
            (b, a)
        }
    };

    Some(FilterRange {
        start: s_u32,
        end: e_u32,
        level,
        description: intern_description(desc_str, desc_pool),
    })
}

/// Analiza un rango `a.b.c.d - e.f.g.h`, un bloque CIDR `a.b.c.d/n` o una IP única `a.b.c.d`.
fn parse_ip_range(part: &str) -> Option<(Ipv4Addr, Ipv4Addr)> {
    if let Some((left, right)) = part.split_once('-') {
        let start = parse_ipv4(left.trim())?;
        let end = parse_ipv4(right.trim())?;
        return Some((start, end));
    }

    if let Some((ip_str, prefix_str)) = part.split_once('/') {
        let ip = parse_ipv4(ip_str.trim())?;
        let prefix = prefix_str.trim().parse::<u32>().ok()?;
        if prefix > 32 {
            return None;
        }
        let mask = if prefix == 0 {
            0u32
        } else {
            u32::MAX.checked_shl(32 - prefix).unwrap_or(0)
        };
        let ip_u32 = u32::from(ip);
        let start = Ipv4Addr::from(ip_u32 & mask);
        let end = Ipv4Addr::from(ip_u32 | !mask);
        return Some((start, end));
    }

    let single = parse_ipv4(part)?;
    Some((single, single))
}

/// Analiza una dirección IPv4 sin asignaciones en heap, admitiendo octetos con relleno de ceros (p. ej., "001.000.000.000").
fn parse_ipv4(s: &str) -> Option<Ipv4Addr> {
    let mut b = [0u8; 4];
    let mut iter = s.split('.');
    for slot in &mut b {
        let octet_str = iter.next()?.trim();
        *slot = u8::from_str(octet_str).ok()?;
    }
    if iter.next().is_some() {
        return None;
    }

    Some(Ipv4Addr::new(b[0], b[1], b[2], b[3]))
}
