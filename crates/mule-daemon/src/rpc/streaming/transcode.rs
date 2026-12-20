// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Respaldo automático con `ffmpeg` / `ffprobe` externo del sistema para contenedores
//! o códecs no reproducibles de forma nativa en el navegador (`.mkv`, `.avi`, HEVC, AC3/DTS),
//! con soporte multi-audio, limitación de calidad y aceleración por hardware o software.
//! No empaqueta códecs propietarios; delega íntegramente en el binario del sistema si existe.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

use axum::{
    body::Body,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};
use bytes::{Bytes, BytesMut};
use futures_util::stream;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::{mpsc, OnceCell};

use super::ffmpeg_locator::resolve_media_binary;

/// Caché en memoria de los aceleradores hardware detectados por `ffmpeg -hwaccels`.
static HW_ACCELS_CACHE: OnceCell<Vec<String>> = OnceCell::const_new();

/// Conjunto de aceleradores hardware que han fallado al abrir el codificador en esta sesión,
/// para evitar penalizaciones repetidas en cada salto temporal (*seek*).
static FAILED_HW_ACCELS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

/// Entrada cacheada de inspección `ffprobe` validada por tamaño y fecha de modificación.
#[derive(Clone)]
struct CachedProbeEntry {
    size_bytes: u64,
    modified_ms: u128,
    summary: MediaProbeSummary,
}

/// Caché en memoria de resultados de `ffprobe` para evitar relanzarlo en cada petición `Range`.
static PROBE_CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedProbeEntry>>> = OnceLock::new();

/// Número máximo de entradas conservadas en la caché de `ffprobe`.
const MAX_PROBE_CACHE_ENTRIES: usize = 128;

/// Tamaño de bloque leído desde la salida estándar de `ffmpeg` (256 KiB).
const FFMPEG_STREAM_CHUNK_BYTES: usize = 256 * 1024;

/// Número máximo de bloques pre-cargados en memoria entre `ffmpeg` y la respuesta HTTP (32 × 256 KiB = 8 MiB).
const FFMPEG_READAHEAD_CHUNKS: usize = 32;

/// Tiempo máximo permitido para que `ffprobe` inspeccione un archivo local (ms).
const FFPROBE_TIMEOUT_MS: u64 = 4_000;

/// Tiempo máximo para consultar los aceleradores hardware de `ffmpeg` (ms).
const FFMPEG_HWACCEL_TIMEOUT_MS: u64 = 2_000;

/// Tasa de bits de audio AAC al transcodificar pistas incompatibles (AC3/DTS/TrueHD).
const TRANSCODE_AUDIO_BITRATE: &str = "192k";

/// Factor de calidad constante (CRF) para transcodificación H.264 rápida por software.
const TRANSCODE_VIDEO_CRF: &str = "26";

/// Número de hilos de CPU en codificación por software (`0` = automático, usa todos los núcleos).
const SOFTWARE_TRANSCODE_THREADS: &str = "0";

/// Preset de `libx264` priorizando fluidez sostenida en tiempo real (> 1.4× en ARM Cortex-A76).
const SOFTWARE_TRANSCODE_PRESET: &str = "ultrafast";

/// Intervalo máximo entre fotogramas clave (*GOP*) para emitir fragmentos MP4 cada ~2 s.
const SOFTWARE_TRANSCODE_GOP_FRAMES: &str = "48";

/// Tamaño máximo de sonda de `ffmpeg` antes de emitir el primer fotograma.
const FFMPEG_PROBESIZE: &str = "1M";

/// Duración máxima de análisis de contenedor en microsegundos (2 s).
const FFMPEG_ANALYZEDURATION: &str = "2M";

/// Tiempo máximo de espera para recibir el primer bloque de vídeo desde `ffmpeg` (ms).
const FFMPEG_FIRST_CHUNK_TIMEOUT_MS: u64 = 12_000;

/// Tiempo máximo permitido para extraer una pista de subtítulos embebida con `ffmpeg` (ms).
const FFMPEG_SUBTITLE_EXTRACT_TIMEOUT_MS: u64 = 15_000;

/// Límite máximo de bytes leídos de `stderr` de `ffmpeg` para diagnóstico de errores.
const MAX_FFMPEG_STDERR_BYTES: usize = 4_096;

/// Límite máximo de tamaño permitido para una pista de subtítulos extraída (8 MiB).
const MAX_EXTRACTED_SUBTITLE_BYTES: usize = 8 * 1024 * 1024;

/// Metadatos de una pista de subtítulos de texto embebida en el contenedor multimedia.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddedSubtitleInfo {
    /// Índice relativo de pista de subtítulos (`0`, `1`, ... para `-map 0:s:<index>`).
    pub index: usize,
    /// Código de idioma (p. ej. `"spa"`, `"eng"`, `"und"`).
    pub lang: String,
    /// Título descriptivo de la pista si existe en los metadatos.
    pub title: String,
    /// Códec de subtítulos (`"subrip"`, `"ass"`, `"webvtt"`, etc.).
    pub codec: String,
    /// Etiqueta legible para el selector del reproductor.
    pub label: String,
}

/// Metadatos de un capítulo detectado en el contenedor multimedia.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChapterInfo {
    /// Título del capítulo.
    pub title: String,
    /// Instante de inicio en segundos.
    pub start_seconds: f64,
    /// Instante de fin en segundos.
    pub end_seconds: f64,
}

/// Metadatos de una pista de audio detectada en el contenedor multimedia.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioTrackInfo {
    /// Índice relativo de pista de audio (`0`, `1`, ... para `-map 0:a:<index>`).
    pub index: usize,
    /// Código de idioma (p. ej. `"spa"`, `"eng"`, `"und"`).
    pub lang: String,
    /// Título descriptivo de la pista si existe en los metadatos.
    pub title: String,
    /// Códec de audio (`"aac"`, `"ac3"`, `"dts"`, etc.).
    pub codec: String,
    /// Número de canales de audio (`2`, `6`, etc.).
    pub channels: u32,
    /// Etiqueta legible para el selector del reproductor.
    pub label: String,
}

/// Resultado de la inspección de compatibilidad de un archivo de vídeo.
#[derive(Debug, Clone)]
pub struct MediaProbeSummary {
    /// `true` si el navegador puede reproducirlo directamente con HTTP `Range`.
    pub native_playable: bool,
    /// `true` si `ffmpeg` está disponible en el sistema como respaldo.
    pub ffmpeg_available: bool,
    /// Duración total en segundos si pudo determinarse.
    pub duration_seconds: Option<f64>,
    /// Códec de vídeo detectado (p. ej. `"h264"`, `"hevc"`).
    pub video_codec: Option<String>,
    /// Códec de audio principal detectado (p. ej. `"aac"`, `"ac3"`, `"dts"`).
    pub audio_codec: Option<String>,
    /// Formato de píxel del flujo de vídeo principal (p. ej. `"yuv420p"`, `"yuv420p10le"`).
    pub video_pix_fmt: Option<String>,
    /// Anchura en píxeles del vídeo principal si está disponible.
    pub video_width: Option<u32>,
    /// Altura en píxeles del vídeo principal si está disponible.
    pub video_height: Option<u32>,
    /// Lista completa de pistas de audio disponibles en el archivo.
    pub audio_tracks: Vec<AudioTrackInfo>,
    /// Lista de pistas de subtítulos de texto embebidas en el contenedor.
    pub embedded_subtitles: Vec<EmbeddedSubtitleInfo>,
    /// Lista de capítulos detectados en el contenedor multimedia.
    pub chapters: Vec<ChapterInfo>,
}

/// Opciones de transcodificación / remuxado solicitadas para una reproducción.
#[derive(Debug, Clone)]
pub struct TranscodeOptions {
    pub start_seconds: Option<f64>,
    pub audio_track_index: Option<usize>,
    pub accel_mode: String,
    pub max_quality: String,
    /// Permite copiar la pista HEVC/H.265 sin recodificar si el navegador la soporta.
    pub allow_hevc_copy: bool,
}

#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    format: Option<FfprobeFormat>,
    streams: Option<Vec<FfprobeStream>>,
    chapters: Option<Vec<FfprobeChapter>>,
}

#[derive(Debug, Deserialize)]
struct FfprobeChapter {
    start_time: Option<String>,
    end_time: Option<String>,
    tags: Option<FfprobeChapterTags>,
}

#[derive(Debug, Deserialize)]
struct FfprobeChapterTags {
    title: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobeFormat {
    duration: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    pix_fmt: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    channels: Option<u32>,
    tags: Option<FfprobeStreamTags>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStreamTags {
    language: Option<String>,
    title: Option<String>,
}

/// Comprueba si `ffmpeg` está disponible en el sistema o rutas estándar.
pub async fn is_ffmpeg_available() -> bool {
    resolve_media_binary("ffmpeg").await.is_some()
}

/// Detecta los métodos de aceleración hardware anunciados por `ffmpeg -hwaccels` (resultado cacheado).
pub async fn detect_hw_accels() -> Vec<String> {
    let Some(ffmpeg_bin) = resolve_media_binary("ffmpeg").await else {
        return Vec::new();
    };
    HW_ACCELS_CACHE
        .get_or_init(|| async move {
            let fut = Command::new(&ffmpeg_bin)
                .args(["-hide_banner", "-hwaccels"])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output();

            let Ok(Ok(output)) =
                tokio::time::timeout(Duration::from_millis(FFMPEG_HWACCEL_TIMEOUT_MS), fut).await
            else {
                return Vec::new();
            };
            if !output.status.success() {
                return Vec::new();
            }

            let text = String::from_utf8_lossy(&output.stdout);
            let mut accels = Vec::new();
            for line in text.lines() {
                let token = line.trim().to_ascii_lowercase();
                let mapped = match token.as_str() {
                    "vaapi" => Some("vaapi"),
                    "cuda" => Some("nvenc"),
                    "qsv" => Some("qsv"),
                    "v4l2m2m" => Some("v4l2m2m"),
                    _ => None,
                };
                if let Some(name) = mapped {
                    if !accels.iter().any(|existing: &String| existing == name) {
                        accels.push(name.to_string());
                    }
                }
            }
            accels
        })
        .await
        .clone()
}

/// Obtiene la clave `(tamaño, mtime_ms)` de un archivo local para validar la caché de `ffprobe`.
async fn file_cache_fingerprint(path: &Path) -> Option<(u64, u128)> {
    let meta = tokio::fs::metadata(path).await.ok()?;
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    Some((meta.len(), modified_ms))
}

/// Inspecciona el contenedor, códecs y pistas de audio del vídeo mediante `ffprobe`
/// (con caché en memoria validada por tamaño y fecha de modificación).
pub async fn probe_media_file(path: &Path) -> MediaProbeSummary {
    let fingerprint = file_cache_fingerprint(path).await;
    if let Some((size_bytes, modified_ms)) = fingerprint {
        let cache = PROBE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(guard) = cache.lock() {
            if let Some(entry) = guard.get(path) {
                if entry.size_bytes == size_bytes && entry.modified_ms == modified_ms {
                    return entry.summary.clone();
                }
            }
        }
    }

    let summary = probe_media_file_uncached(path).await;

    // Guardar en caché únicamente cuando `ffprobe` devolvió información útil de duración o códec.
    if let Some((size_bytes, modified_ms)) = fingerprint {
        let has_metadata = summary.duration_seconds.is_some()
            || summary.video_codec.is_some()
            || !summary.audio_tracks.is_empty();
        if has_metadata {
            let cache = PROBE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
            if let Ok(mut guard) = cache.lock() {
                if guard.len() >= MAX_PROBE_CACHE_ENTRIES && !guard.contains_key(path) {
                    if let Some(oldest_key) = guard.keys().next().cloned() {
                        guard.remove(&oldest_key);
                    }
                }
                guard.insert(
                    path.to_path_buf(),
                    CachedProbeEntry {
                        size_bytes,
                        modified_ms,
                        summary: summary.clone(),
                    },
                );
            }
        }
    }

    summary
}

/// Ejecuta `ffprobe` sin consultar la caché en memoria.
async fn probe_media_file_uncached(path: &Path) -> MediaProbeSummary {
    let ffmpeg_available = is_ffmpeg_available().await;
    let ext_native = is_container_browser_friendly(path);

    let Some(ffprobe_bin) = resolve_media_binary("ffprobe").await else {
        return MediaProbeSummary {
            native_playable: ext_native,
            ffmpeg_available,
            duration_seconds: None,
            video_codec: None,
            audio_codec: None,
            video_pix_fmt: None,
            video_width: None,
            video_height: None,
            audio_tracks: Vec::new(),
            embedded_subtitles: Vec::new(),
            chapters: Vec::new(),
        };
    };

    let probe_future = Command::new(&ffprobe_bin)
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            "-show_chapters",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();

    let Ok(Ok(output)) =
        tokio::time::timeout(Duration::from_millis(FFPROBE_TIMEOUT_MS), probe_future).await
    else {
        return MediaProbeSummary {
            native_playable: ext_native,
            ffmpeg_available,
            duration_seconds: None,
            video_codec: None,
            audio_codec: None,
            video_pix_fmt: None,
            video_width: None,
            video_height: None,
            audio_tracks: Vec::new(),
            embedded_subtitles: Vec::new(),
            chapters: Vec::new(),
        };
    };

    if !output.status.success() {
        return MediaProbeSummary {
            native_playable: ext_native,
            ffmpeg_available,
            duration_seconds: None,
            video_codec: None,
            audio_codec: None,
            video_pix_fmt: None,
            video_width: None,
            video_height: None,
            audio_tracks: Vec::new(),
            embedded_subtitles: Vec::new(),
            chapters: Vec::new(),
        };
    }

    let parsed: Option<FfprobeOutput> = serde_json::from_slice(&output.stdout).ok();
    let duration_seconds = parsed
        .as_ref()
        .and_then(|p| p.format.as_ref())
        .and_then(|f| f.duration.as_deref())
        .and_then(|d| d.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d > 0.0);

    let mut video_codec: Option<String> = None;
    let mut audio_codec: Option<String> = None;
    let mut video_pix_fmt: Option<String> = None;
    let mut video_width: Option<u32> = None;
    let mut video_height: Option<u32> = None;
    let mut audio_tracks: Vec<AudioTrackInfo> = Vec::new();
    let mut embedded_subtitles: Vec<EmbeddedSubtitleInfo> = Vec::new();
    let mut raw_sub_index: usize = 0;

    let chapters: Vec<ChapterInfo> = parsed
        .as_ref()
        .and_then(|p| p.chapters.as_ref())
        .map(|list| {
            list.iter()
                .enumerate()
                .filter_map(|(idx, ch)| {
                    let start = ch.start_time.as_deref()?.parse::<f64>().ok()?;
                    let end = ch.end_time.as_deref()?.parse::<f64>().ok()?;
                    if !start.is_finite() || !end.is_finite() || end <= start {
                        return None;
                    }
                    let raw_title = ch
                        .tags
                        .as_ref()
                        .and_then(|t| t.title.as_deref())
                        .map(str::trim)
                        .unwrap_or("");
                    let title = if raw_title.is_empty() {
                        format!("Capítulo {}", idx + 1)
                    } else {
                        raw_title.to_string()
                    };
                    Some(ChapterInfo {
                        title,
                        start_seconds: start,
                        end_seconds: end,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    if let Some(streams) = parsed.and_then(|p| p.streams) {
        for s in streams {
            match s.codec_type.as_deref() {
                Some("video") if video_codec.is_none() => {
                    video_codec = s.codec_name.map(|c| c.to_ascii_lowercase());
                    video_pix_fmt = s.pix_fmt.map(|p| p.to_ascii_lowercase());
                    video_width = s.width;
                    video_height = s.height;
                }
                Some("audio") => {
                    let codec = s
                        .codec_name
                        .unwrap_or_else(|| "audio".to_string())
                        .to_ascii_lowercase();
                    if audio_codec.is_none() {
                        audio_codec = Some(codec.clone());
                    }
                    let lang = s
                        .tags
                        .as_ref()
                        .and_then(|t| t.language.as_deref())
                        .unwrap_or("und")
                        .to_ascii_lowercase();
                    let title = s
                        .tags
                        .as_ref()
                        .and_then(|t| t.title.as_deref())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let channels = s.channels.unwrap_or(2);
                    let idx = audio_tracks.len();
                    let label = format_audio_track_label(idx, &lang, &title, &codec, channels);
                    audio_tracks.push(AudioTrackInfo {
                        index: idx,
                        lang,
                        title,
                        codec,
                        channels,
                        label,
                    });
                }
                Some("subtitle") => {
                    let sub_idx = raw_sub_index;
                    raw_sub_index += 1;
                    let codec = s.codec_name.unwrap_or_default().to_ascii_lowercase();
                    if is_text_subtitle_codec(&codec) {
                        let lang = s
                            .tags
                            .as_ref()
                            .and_then(|t| t.language.as_deref())
                            .unwrap_or("und")
                            .to_ascii_lowercase();
                        let title = s
                            .tags
                            .as_ref()
                            .and_then(|t| t.title.as_deref())
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        let label = format_embedded_subtitle_label(sub_idx, &lang, &title);
                        embedded_subtitles.push(EmbeddedSubtitleInfo {
                            index: sub_idx,
                            lang: normalize_iso_lang(&lang),
                            title,
                            codec,
                            label,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    let video_ok = video_codec
        .as_deref()
        .map(is_video_codec_browser_friendly)
        .unwrap_or(true);
    let pix_fmt_ok = video_pix_fmt
        .as_deref()
        .map(is_pixel_format_browser_friendly)
        .unwrap_or(true);
    let audio_ok = audio_codec
        .as_deref()
        .map(is_audio_codec_browser_friendly)
        .unwrap_or(true);

    MediaProbeSummary {
        native_playable: ext_native
            && video_ok
            && pix_fmt_ok
            && audio_ok
            && audio_tracks.len() <= 1,
        ffmpeg_available,
        duration_seconds,
        video_codec,
        audio_codec,
        video_pix_fmt,
        video_width,
        video_height,
        audio_tracks,
        embedded_subtitles,
        chapters,
    }
}

fn map_language_display_name(lang: &str) -> &str {
    match lang {
        "es" | "spa" | "esp" => "Español",
        "en" | "eng" => "Inglés",
        "fr" | "fra" | "fre" => "Francés",
        "de" | "deu" | "ger" => "Alemán",
        "it" | "ita" => "Italiano",
        "pt" | "por" => "Portugués",
        "ja" | "jpn" => "Japonés",
        "und" | "" => "Pista",
        other => other,
    }
}

fn normalize_iso_lang(lang: &str) -> String {
    match lang {
        "spa" | "esp" | "es" => "es".to_string(),
        "eng" | "en" => "en".to_string(),
        "fra" | "fre" | "fr" => "fr".to_string(),
        "deu" | "ger" | "de" => "de".to_string(),
        "ita" | "it" => "it".to_string(),
        "por" | "pt" => "pt".to_string(),
        "jpn" | "ja" => "ja".to_string(),
        "" | "und" => "und".to_string(),
        other => other.to_string(),
    }
}

fn format_embedded_subtitle_label(index: usize, lang: &str, title: &str) -> String {
    let lang_name = map_language_display_name(lang);
    if title.is_empty() {
        if lang_name == "Pista" {
            format!("Subtítulo #{}", index + 1)
        } else {
            lang_name.to_string()
        }
    } else {
        format!("{lang_name} · {title}")
    }
}

fn is_text_subtitle_codec(codec: &str) -> bool {
    matches!(
        codec,
        "subrip" | "srt" | "ass" | "ssa" | "webvtt" | "mov_text" | "text"
    )
}

fn format_audio_track_label(
    index: usize,
    lang: &str,
    title: &str,
    codec: &str,
    channels: u32,
) -> String {
    let lang_name = map_language_display_name(lang);
    let ch_label = match channels {
        1 => "1.0",
        2 => "2.0",
        6 => "5.1",
        8 => "7.1",
        _ => "",
    };
    let codec_upper = codec.to_ascii_uppercase();
    let base = if title.is_empty() {
        format!("{lang_name} #{}", index + 1)
    } else {
        format!("{lang_name} · {title}")
    };
    if ch_label.is_empty() {
        format!("{base} ({codec_upper})")
    } else {
        format!("{base} ({codec_upper} {ch_label})")
    }
}

fn is_container_browser_friendly(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("mp4" | "m4v" | "webm" | "mov")
    )
}

fn is_video_codec_browser_friendly(codec: &str) -> bool {
    matches!(codec, "h264" | "avc1" | "vp8" | "vp9" | "av1")
}

fn is_audio_codec_browser_friendly(codec: &str) -> bool {
    matches!(codec, "aac" | "mp3" | "opus" | "vorbis" | "flac")
}

/// Selecciona el modo de aceleración efectivo a partir del ajuste solicitado y los
/// aceleradores hardware detectados por `ffmpeg -hwaccels`.
pub fn select_effective_accel_mode(requested: &str, available_hw: &[String]) -> String {
    let norm = requested.trim().to_ascii_lowercase();
    if matches!(norm.as_str(), "" | "auto") {
        for preferred in ["vaapi", "nvenc", "qsv", "v4l2m2m"] {
            if available_hw.iter().any(|hw| hw == preferred) {
                return preferred.to_string();
            }
        }
        "software".to_string()
    } else {
        norm
    }
}

/// Comprueba que el formato de píxel sea de 8 bits compatible con decodificadores web estándar.
fn is_pixel_format_browser_friendly(pix_fmt: &str) -> bool {
    let lower = pix_fmt.to_ascii_lowercase();
    !lower.contains("10") && !lower.contains("12") && !lower.contains("16")
}

/// Construye la lista de argumentos de `ffmpeg` para remuxado o transcodificación HW/SW.
/// Función pura y comprobable en pruebas unitarias sin invocar procesos externos.
pub fn build_ffmpeg_args(
    path: &Path,
    probe: &MediaProbeSummary,
    opts: &TranscodeOptions,
) -> Vec<String> {
    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-probesize".to_string(),
        FFMPEG_PROBESIZE.to_string(),
        "-analyzeduration".to_string(),
        FFMPEG_ANALYZEDURATION.to_string(),
    ];

    let has_start = opts.start_seconds.is_some_and(|s| s.is_finite() && s > 0.0);
    if has_start {
        args.push("-ss".to_string());
        args.push(format!("{:.3}", opts.start_seconds.unwrap_or(0.0)));
    }

    let accel = opts.accel_mode.trim().to_ascii_lowercase();
    let quality_capped = matches!(opts.max_quality.as_str(), "1080p" | "720p" | "480p");
    let pix_fmt_ok = probe
        .video_pix_fmt
        .as_deref()
        .map(is_pixel_format_browser_friendly)
        .unwrap_or(true);
    let is_h264 = probe
        .video_codec
        .as_deref()
        .map(|c| matches!(c, "h264" | "avc1"))
        .unwrap_or(false);
    let is_hevc = probe
        .video_codec
        .as_deref()
        .map(|c| matches!(c, "hevc" | "h265" | "hev1" | "hvc1"))
        .unwrap_or(false);
    let copy_hevc = !quality_capped && opts.allow_hevc_copy && is_hevc;
    let can_copy_video = (!quality_capped && pix_fmt_ok && is_h264) || copy_hevc;

    if !can_copy_video && accel == "vaapi" {
        args.extend([
            "-vaapi_device".to_string(),
            "/dev/dri/renderD128".to_string(),
        ]);
    }

    // Regenerar marcas de tiempo faltantes en MKV con B-frames antes de remuxar o transcodificar.
    args.extend(["-fflags".to_string(), "+genpts".to_string()]);

    args.push("-i".to_string());
    args.push(path.to_string_lossy().into_owned());

    // Al copiar vídeo (remux), normalizar siempre las marcas de tiempo a 0 para evitar
    // que el navegador se bloquee en `00:00` con desfases entre vídeo y audio.
    if can_copy_video {
        args.extend(["-avoid_negative_ts".to_string(), "make_zero".to_string()]);
    }

    let audio_idx = opts
        .audio_track_index
        .filter(|&i| probe.audio_tracks.is_empty() || i < probe.audio_tracks.len())
        .unwrap_or(0);
    args.extend([
        "-map".to_string(),
        "0:v:0".to_string(),
        "-map".to_string(),
        format!("0:a:{audio_idx}?"),
    ]);

    if can_copy_video {
        args.extend(["-c:v".to_string(), "copy".to_string()]);
        // Chrome, Edge y Safari exigen etiqueta `hvc1` para reproducir HEVC en contenedor MP4.
        if copy_hevc {
            args.extend(["-tag:v".to_string(), "hvc1".to_string()]);
        }
    } else {
        let scale_height = match opts.max_quality.as_str() {
            "1080p" => Some(1080),
            "720p" => Some(720),
            "480p" => Some(480),
            _ => None,
        };
        match accel.as_str() {
            "vaapi" => {
                let vf = match scale_height {
                    Some(h) => format!("format=nv12,hwupload,scale_vaapi=w=-2:h='min({h},ih)'"),
                    None => "format=nv12,hwupload".to_string(),
                };
                args.extend([
                    "-vf".to_string(),
                    vf,
                    "-c:v".to_string(),
                    "h264_vaapi".to_string(),
                ]);
            }
            "nvenc" => {
                if let Some(h) = scale_height {
                    args.extend(["-vf".to_string(), format!("scale=-2:'min({h},ih)'")]);
                }
                args.extend([
                    "-c:v".to_string(),
                    "h264_nvenc".to_string(),
                    "-preset".to_string(),
                    "p4".to_string(),
                ]);
            }
            "qsv" => {
                if let Some(h) = scale_height {
                    args.extend(["-vf".to_string(), format!("scale=-2:'min({h},ih)'")]);
                }
                args.extend([
                    "-c:v".to_string(),
                    "h264_qsv".to_string(),
                    "-preset".to_string(),
                    "veryfast".to_string(),
                ]);
            }
            "v4l2m2m" => {
                if let Some(h) = scale_height {
                    args.extend(["-vf".to_string(), format!("scale=-2:'min({h},ih)'")]);
                }
                args.extend(["-c:v".to_string(), "h264_v4l2m2m".to_string()]);
            }
            _ => {
                // Modo software / auto acotado en hilos para mantener bajo consumo de CPU.
                if let Some(h) = scale_height {
                    args.extend(["-vf".to_string(), format!("scale=-2:'min({h},ih)'")]);
                }
                args.extend([
                    "-c:v".to_string(),
                    "libx264".to_string(),
                    "-preset".to_string(),
                    SOFTWARE_TRANSCODE_PRESET.to_string(),
                    "-tune".to_string(),
                    "fastdecode".to_string(),
                    "-crf".to_string(),
                    TRANSCODE_VIDEO_CRF.to_string(),
                    "-g".to_string(),
                    SOFTWARE_TRANSCODE_GOP_FRAMES.to_string(),
                    "-keyint_min".to_string(),
                    SOFTWARE_TRANSCODE_GOP_FRAMES.to_string(),
                    "-sc_threshold".to_string(),
                    "0".to_string(),
                    "-threads".to_string(),
                    SOFTWARE_TRANSCODE_THREADS.to_string(),
                    "-pix_fmt".to_string(),
                    "yuv420p".to_string(),
                ]);
            }
        }
    }

    let selected_audio_codec = probe
        .audio_tracks
        .get(audio_idx)
        .map(|t| t.codec.as_str())
        .or(probe.audio_codec.as_deref());
    // Si se recodifica vídeo con salto temporal, recodificar también el audio para que arranque exactamente en `start_seconds`.
    let copy_audio = !(has_start && !can_copy_video)
        && selected_audio_codec
            .map(|c| matches!(c, "aac" | "mp3"))
            .unwrap_or(false);

    if copy_audio {
        args.extend(["-c:a".to_string(), "copy".to_string()]);
    } else {
        args.extend([
            "-c:a".to_string(),
            "aac".to_string(),
            "-ac".to_string(),
            "2".to_string(),
            "-b:a".to_string(),
            TRANSCODE_AUDIO_BITRATE.to_string(),
        ]);
    }

    args.extend([
        "-f".to_string(),
        "mp4".to_string(),
        "-movflags".to_string(),
        "frag_keyframe+empty_moov+default_base_moof+negative_cts_offsets".to_string(),
        "pipe:1".to_string(),
    ]);

    args
}

/// Guarda de proceso hijo y tarea de lectura anticipada (*read-ahead*).
/// Al abandonar la respuesta HTTP (cierre del reproductor o salto temporal)
/// aborta la tarea lectora y `kill_on_drop(true)` termina `ffmpeg` automáticamente.
struct FfmpegReadaheadStream {
    rx: mpsc::Receiver<Result<Bytes, std::io::Error>>,
    reader_abort: tokio::task::AbortHandle,
}

impl Drop for FfmpegReadaheadStream {
    fn drop(&mut self) {
        self.reader_abort.abort();
    }
}

/// Lanza una tarea en segundo plano que lee la salida de `ffmpeg` hacia un canal acotado
/// de lectura anticipada para amortiguar ráfagas del navegador y picos de CPU.
fn spawn_readahead_reader(mut stdout: ChildStdout, mut child: Child) -> FfmpegReadaheadStream {
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(FFMPEG_READAHEAD_CHUNKS);
    let handle = tokio::spawn(async move {
        loop {
            let mut buf = BytesMut::with_capacity(FFMPEG_STREAM_CHUNK_BYTES);
            match stdout.read_buf(&mut buf).await {
                Ok(0) => break,
                Ok(_) => {
                    if tx.send(Ok(buf.freeze())).await.is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e)).await;
                    break;
                }
            }
        }
        let _ = child.start_kill();
    });
    FfmpegReadaheadStream {
        rx,
        reader_abort: handle.abort_handle(),
    }
}

/// Lanza `ffmpeg` y espera el primer bloque de datos antes de comprometer una respuesta HTTP 200.
async fn spawn_ffmpeg_and_read_first_chunk(
    ffmpeg_bin: &Path,
    path: &Path,
    probe: &MediaProbeSummary,
    opts: &TranscodeOptions,
) -> Result<(FfmpegReadaheadStream, Bytes), String> {
    let args = build_ffmpeg_args(path, probe, opts);
    let mut cmd = Command::new(ffmpeg_bin);
    cmd.kill_on_drop(true);
    cmd.args(&args);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("No se pudo iniciar ffmpeg: {e}"))?;

    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.start_kill();
        return Err("No se pudo capturar la salida estándar de ffmpeg".to_string());
    };
    let stderr_opt = child.stderr.take();

    let mut first_buf = BytesMut::with_capacity(FFMPEG_STREAM_CHUNK_BYTES);
    let first_read = tokio::time::timeout(
        Duration::from_millis(FFMPEG_FIRST_CHUNK_TIMEOUT_MS),
        stdout.read_buf(&mut first_buf),
    )
    .await;

    match first_read {
        Ok(Ok(n)) if n > 0 => {
            // Drenar stderr en segundo plano para evitar bloqueos del pipe durante reproducciones largas.
            if let Some(mut err_pipe) = stderr_opt {
                tokio::spawn(async move {
                    let mut sink = [0u8; 1024];
                    while let Ok(read_n) = err_pipe.read(&mut sink).await {
                        if read_n == 0 {
                            break;
                        }
                    }
                });
            }
            let first_chunk = first_buf.freeze();
            let state = spawn_readahead_reader(stdout, child);
            Ok((state, first_chunk))
        }
        other => {
            let _ = child.start_kill();
            let mut err_detail = String::new();
            if let Some(mut err_pipe) = stderr_opt {
                let mut err_buf = vec![0u8; MAX_FFMPEG_STDERR_BYTES];
                if let Ok(Ok(err_n)) =
                    tokio::time::timeout(Duration::from_millis(500), err_pipe.read(&mut err_buf))
                        .await
                {
                    err_detail = String::from_utf8_lossy(&err_buf[..err_n])
                        .trim()
                        .to_string();
                }
            }
            let reason = match other {
                Ok(Ok(_)) => "ffmpeg finalizó sin emitir datos".to_string(),
                Ok(Err(e)) => format!("Error leyendo salida de ffmpeg: {e}"),
                Err(_) => "Tiempo de espera agotado al iniciar ffmpeg".to_string(),
            };
            if err_detail.is_empty() {
                Err(reason)
            } else {
                Err(format!("{reason}: {err_detail}"))
            }
        }
    }
}

/// Resuelve el acelerador hardware efectivo descartando los que ya fallaron en esta sesión.
pub async fn resolve_effective_accel_mode(requested: &str) -> String {
    let hw_accels = detect_hw_accels().await;
    let failed_snapshot: HashSet<String> = FAILED_HW_ACCELS
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let usable_hw: Vec<String> = hw_accels
        .into_iter()
        .filter(|hw| !failed_snapshot.contains(hw))
        .collect();
    let requested_accel = requested.trim().to_ascii_lowercase();
    if failed_snapshot.contains(&requested_accel) {
        "software".to_string()
    } else {
        select_effective_accel_mode(requested, &usable_hw)
    }
}

/// Inicia un proceso `ffmpeg` bajo demanda para remuxar o transcodificar al vuelo a MP4 fragmentado
/// con búfer de lectura anticipada en memoria y respaldo automático de hardware a software.
pub async fn stream_with_ffmpeg(
    path: &Path,
    probe: &MediaProbeSummary,
    opts: &TranscodeOptions,
) -> Response {
    let Some(ffmpeg_bin) = resolve_media_binary("ffmpeg").await else {
        return (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Formato no compatible de forma nativa y ffmpeg no está disponible en el sistema",
        )
            .into_response();
    };

    let mut effective_opts = opts.clone();
    effective_opts.accel_mode = resolve_effective_accel_mode(&opts.accel_mode).await;

    let attempt =
        spawn_ffmpeg_and_read_first_chunk(&ffmpeg_bin, path, probe, &effective_opts).await;
    let (state, first_chunk) = match attempt {
        Ok(ok) => ok,
        Err(hw_err) => {
            let can_fallback_sw = effective_opts.accel_mode != "software";
            if !can_fallback_sw {
                tracing::warn!(path = %path.display(), error = %hw_err, "Error al iniciar flujo con ffmpeg");
                return (StatusCode::BAD_GATEWAY, hw_err).into_response();
            }

            if let Ok(mut guard) = FAILED_HW_ACCELS
                .get_or_init(|| Mutex::new(HashSet::new()))
                .lock()
            {
                guard.insert(effective_opts.accel_mode.clone());
            }

            tracing::warn!(
                path = %path.display(),
                accel = %effective_opts.accel_mode,
                error = %hw_err,
                "Fallo en transcodificación hardware; desactivándolo para la sesión y reintentando por software"
            );
            let mut sw_opts = effective_opts.clone();
            sw_opts.accel_mode = "software".to_string();
            match spawn_ffmpeg_and_read_first_chunk(&ffmpeg_bin, path, probe, &sw_opts).await {
                Ok(ok) => ok,
                Err(sw_err) => {
                    tracing::warn!(path = %path.display(), error = %sw_err, "Fallo también en transcodificación por software");
                    return (StatusCode::BAD_GATEWAY, sw_err).into_response();
                }
            }
        }
    };

    let body_stream = stream::unfold(Some((state, Some(first_chunk))), |ctx| async move {
        let (mut st, pending_first) = ctx?;
        if let Some(chunk) = pending_first {
            return Some((Ok::<Bytes, std::io::Error>(chunk), Some((st, None))));
        }
        match st.rx.recv().await {
            Some(Ok(chunk)) => Some((Ok::<Bytes, std::io::Error>(chunk), Some((st, None)))),
            Some(Err(e)) => Some((Err(e), None)),
            None => None,
        }
    });

    match Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "video/mp4")
        .header(header::ACCEPT_RANGES, "none")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from_stream(body_stream))
    {
        Ok(resp) => resp,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Caché en memoria de subtítulos embebidos ya extraídos como WebVTT.
type SubtitleCacheMap = HashMap<(PathBuf, usize), (u64, u128, String)>;
static SUBTITLE_VTT_CACHE: OnceLock<Mutex<SubtitleCacheMap>> = OnceLock::new();

/// Número máximo de pistas de subtítulos embebidos conservadas en caché.
const MAX_SUBTITLE_CACHE_ENTRIES: usize = 64;

/// Resultado de intentar extraer una pista de subtítulos embebida con `ffmpeg`.
enum SubtitleExtractOutcome {
    Data(Vec<u8>),
    Failed,
    TimedOut,
}

/// Extrae una pista de subtítulos embebida del contenedor con `ffmpeg` en el formato indicado.
async fn run_ffmpeg_subtitle_extract(
    ffmpeg_bin: &Path,
    path: &Path,
    sub_index: usize,
    format: &str,
) -> SubtitleExtractOutcome {
    let fut = Command::new(ffmpeg_bin)
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-map", &format!("0:s:{sub_index}"), "-f", format, "pipe:1"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();

    let output = match tokio::time::timeout(
        Duration::from_millis(FFMPEG_SUBTITLE_EXTRACT_TIMEOUT_MS),
        fut,
    )
    .await
    {
        Ok(Ok(out)) => out,
        Ok(Err(_)) => return SubtitleExtractOutcome::Failed,
        Err(_) => return SubtitleExtractOutcome::TimedOut,
    };
    if !output.status.success() || output.stdout.len() > MAX_EXTRACTED_SUBTITLE_BYTES {
        return SubtitleExtractOutcome::Failed;
    }
    SubtitleExtractOutcome::Data(output.stdout)
}

/// Extrae una pista de subtítulos embebida del contenedor y la convierte al formato WebVTT
/// (con caché en memoria por archivo y pista para evitar releer el `.mkv` completo).
pub async fn extract_embedded_subtitle_as_vtt(path: &Path, sub_index: usize) -> Option<String> {
    let fingerprint = file_cache_fingerprint(path).await;
    if let Some((size_bytes, modified_ms)) = fingerprint {
        let cache = SUBTITLE_VTT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(guard) = cache.lock() {
            if let Some((cached_size, cached_mtime, cached_vtt)) =
                guard.get(&(path.to_path_buf(), sub_index))
            {
                if *cached_size == size_bytes && *cached_mtime == modified_ms {
                    return Some(cached_vtt.clone());
                }
            }
        }
    }

    let ffmpeg_bin = resolve_media_binary("ffmpeg").await?;

    // Extraer primero como ASS para filtrar avisos ocultos de fansubs (\fscx0, \clip(0,0,0,0)) y dibujos vectoriales.
    let result_vtt = match run_ffmpeg_subtitle_extract(&ffmpeg_bin, path, sub_index, "ass").await {
        SubtitleExtractOutcome::Data(ass_bytes) => {
            let vtt = super::subtitles::ass_to_webvtt(&ass_bytes);
            if vtt.trim() != "WEBVTT" {
                Some(vtt)
            } else {
                None
            }
        }
        // No duplicar la espera de 15 s si el primer intento ya agotó el tiempo máximo.
        SubtitleExtractOutcome::TimedOut => None,
        SubtitleExtractOutcome::Failed => None,
    };

    let final_vtt = match result_vtt {
        Some(vtt) => Some(vtt),
        None => {
            // Respaldo directo en WebVTT solo si no se agotó el tiempo en el primer intento.
            match run_ffmpeg_subtitle_extract(&ffmpeg_bin, path, sub_index, "webvtt").await {
                SubtitleExtractOutcome::Data(vtt_bytes) => {
                    let text = String::from_utf8_lossy(&vtt_bytes).into_owned();
                    if text.trim().is_empty() {
                        None
                    } else if text.trim_start().starts_with("WEBVTT") {
                        Some(text)
                    } else {
                        Some(format!("WEBVTT\n\n{text}"))
                    }
                }
                SubtitleExtractOutcome::Failed | SubtitleExtractOutcome::TimedOut => None,
            }
        }
    };

    if let (Some(vtt), Some((size_bytes, modified_ms))) = (&final_vtt, fingerprint) {
        let cache = SUBTITLE_VTT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(mut guard) = cache.lock() {
            if guard.len() >= MAX_SUBTITLE_CACHE_ENTRIES {
                if let Some(oldest_key) = guard.keys().next().cloned() {
                    guard.remove(&oldest_key);
                }
            }
            guard.insert(
                (path.to_path_buf(), sub_index),
                (size_bytes, modified_ms, vtt.clone()),
            );
        }
    }

    final_vtt
}
