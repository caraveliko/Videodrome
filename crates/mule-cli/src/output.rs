// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Utilidades comunes de formato humano, tablas, barras de progreso y resolución de IDs.

use crate::client::{CliClientError, DaemonHttpClient};
use serde_json::{json, Value};

/// Factor de conversión binario entre unidades de almacenamiento (1024).
const KIB: f64 = 1024.0;
const MIB: f64 = KIB * 1024.0;
const GIB: f64 = MIB * 1024.0;
const TIB: f64 = GIB * 1024.0;

/// Segundos por minuto y por hora para formateo de tiempos estimados.
const SECS_PER_MIN: u64 = 60;
const SECS_PER_HOUR: u64 = 3600;

/// Imprime un resultado JSON si `json_mode` está activo o delega en el formateador humano.
pub fn emit_result<F>(
    val: &Value,
    json_mode: bool,
    human_fn: F,
) -> Result<(), Box<dyn std::error::Error>>
where
    F: FnOnce(&Value),
{
    if json_mode {
        println!("{}", serde_json::to_string_pretty(val)?);
    } else {
        human_fn(val);
    }
    Ok(())
}

/// Formatea una cantidad de bytes en unidades binarias legibles (`B`, `KiB`, `MiB`, `GiB`, `TiB`).
pub fn format_bytes(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= TIB {
        format!("{:.2} TiB", b / TIB)
    } else if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// Formatea una velocidad en bytes/s a `KiB/s` o `MiB/s`.
pub fn format_speed(bytes_per_sec: u64) -> String {
    let b = bytes_per_sec as f64;
    if b >= MIB {
        format!("{:.2} MiB/s", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB/s", b / KIB)
    } else {
        format!("{bytes_per_sec} B/s")
    }
}

/// Formatea una duración en segundos a `HH:MM:SS` o `MM:SS`.
pub fn format_eta(secs_opt: Option<u64>) -> String {
    let Some(secs) = secs_opt else {
        return "—".to_string();
    };
    let h = secs / SECS_PER_HOUR;
    let m = (secs % SECS_PER_HOUR) / SECS_PER_MIN;
    let s = secs % SECS_PER_MIN;
    if h > 0 {
        format!("{h}h{m:02}m")
    } else if m > 0 {
        format!("{m}m{s:02}s")
    } else {
        format!("{s}s")
    }
}

/// Genera una barra de progreso Unicode compacta (`█` y `░`) para un porcentaje `0.0..=100.0`.
pub fn progress_bar(percent: f64, width: usize) -> String {
    let clamped = percent.clamp(0.0, 100.0);
    let filled = ((clamped / 100.0) * width as f64).round() as usize;
    let empty = width.saturating_sub(filled);
    format!("{}{}", "█".repeat(filled), "░".repeat(empty))
}

/// Recorta una cadena a un máximo de caracteres añadiendo `…` si excede el límite.
pub fn truncate(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars || max_chars == 0 {
        return s.to_string();
    }
    let prefix: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{prefix}…")
}

/// Resuelve un ID exacto o prefijo único de descarga consultando `downloads.list`.
pub async fn resolve_download_id(
    client: &DaemonHttpClient,
    id_or_prefix: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let needle = id_or_prefix.trim();
    if needle.is_empty() {
        return Err("El identificador de descarga no puede estar vacío".into());
    }

    let list = client.call_rpc("downloads.list", json!({})).await?;
    let items = list
        .get("downloads")
        .and_then(|v| v.as_array())
        .or_else(|| list.as_array());

    let Some(arr) = items else {
        return Ok(needle.to_string());
    };

    // Coincidencia exacta primero
    for item in arr {
        if item.get("id").and_then(|v| v.as_str()) == Some(needle) {
            return Ok(needle.to_string());
        }
    }

    // Coincidencia por prefijo único (insensible a mayúsculas)
    let lower = needle.to_lowercase();
    let matches: Vec<String> = arr
        .iter()
        .filter_map(|item| item.get("id").and_then(|v| v.as_str()))
        .filter(|id| id.to_lowercase().starts_with(&lower))
        .map(String::from)
        .collect();

    match matches.len() {
        1 => Ok(matches[0].clone()),
        0 => Ok(needle.to_string()),
        n => Err(format!(
            "El prefijo «{needle}» es ambiguo ({n} descargas coinciden); especifica más caracteres"
        )
        .into()),
    }
}

/// Ejecuta una llamada RPC simple y muestra su salida en JSON o mediante un mensaje breve.
pub async fn simple_rpc(
    client: &DaemonHttpClient,
    method: &str,
    params: Value,
    json_mode: bool,
    ok_label: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let res = client.call_rpc(method, params).await?;
    emit_result(&res, json_mode, |v| {
        if let Some(msg) = v.get("message").and_then(|m| m.as_str()) {
            println!("{ok_label}: {msg}");
        } else {
            println!("{ok_label}");
        }
    })
}

/// Convierte un error de cliente en `Box<dyn Error>` manteniendo el tipo original.
pub fn box_err(err: CliClientError) -> Box<dyn std::error::Error> {
    Box::new(err)
}
