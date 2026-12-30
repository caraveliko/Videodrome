// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

//! Sincronización automática (reescalado de FPS y alineación sub-a-sub) y manual de subtítulos SRT.

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::OnceLock;
use tokio::io::AsyncReadExt;
use tokio::sync::Semaphore;

use super::srt::{parse_srt, SrtCue};

/// Límite de concurrencia para procesos `ffmpeg` de sincronización (protege CPU/RAM en Raspberry Pi).
const MAX_CONCURRENT_SYNC_JOBS: usize = 1;
/// Desplazamiento máximo buscado en la alineación automática (±60 segundos).
const MAX_AUTO_OFFSET_MS: i64 = 60_000;
/// Tamaño del cubo de histograma inicial para estimar el desplazamiento (250 ms).
const COARSE_HISTOGRAM_BUCKET_MS: i64 = 250;
/// Ventana de refinamiento fino alrededor del mejor desplazamiento (±500 ms).
const FINE_SEARCH_RADIUS_MS: i64 = 500;
/// Paso de refinamiento fino (50 ms).
const FINE_SEARCH_STEP_MS: i64 = 50;
/// Tolerancia de emparejamiento entre un inicio de *cue* objetivo y uno de referencia (350 ms).
const MATCH_TOLERANCE_MS: i64 = 350;
/// Mejora mínima de bloques alineados exigida para aplicar la sincronización automática.
const MIN_ALIGNED_GAIN: usize = 3;
/// Número máximo de bloques muestreados para la alineación rápida.
const MAX_ALIGNMENT_SAMPLE_CUES: usize = 400;

/// Duración de cada trama de actividad vocal VAD (100 ms).
pub const VAD_FRAME_MS: i64 = 100;
/// Frecuencia de muestreo del flujo PCM mono extraído para VAD (8 kHz).
const VAD_AUDIO_SAMPLE_RATE: u32 = 8_000;
/// Muestras PCM de 16 bits por trama de 100 ms (`8000 * 0.1`).
const VAD_SAMPLES_PER_FRAME: usize = (VAD_AUDIO_SAMPLE_RATE as usize * VAD_FRAME_MS as usize) / 1_000;
/// Bytes PCM por trama (`s16le` = 2 bytes por muestra).
const VAD_BYTES_PER_FRAME: usize = VAD_SAMPLES_PER_FRAME * 2;
/// Duración máxima analizada en tramas VAD (3 horas = 108 000 tramas).
const VAD_MAX_FRAMES: usize = 108_000;
/// Percentil de energía RMS usado como umbral adaptativo de voz.
const VAD_SPEECH_ENERGY_PERCENTILE: usize = 65;
/// Energía RMS mínima para no confundir silencio absoluto con voz.
const VAD_MIN_RMS_FLOOR: f32 = 120.0;
/// Ganancia mínima de correlación normalizada respecto a `lag = 0` para aplicar ajuste VAD.
const VAD_MIN_CORRELATION_GAIN: f64 = 0.03;
/// Mínimo de tramas activas de subtítulo requeridas para intentar alineación VAD.
const VAD_MIN_ACTIVE_SUB_FRAMES: usize = 20;
/// Paso grueso de pendiente en la búsqueda 2D de deriva lineal (`0,5 %`).
const VAD_DRIFT_COARSE_SLOPE_STEP: f64 = 0.005;
/// Paso fino de pendiente en la búsqueda 2D de deriva lineal (`0,1 %`).
const VAD_DRIFT_FINE_SLOPE_STEP: f64 = 0.001;
/// Pendiente máxima explorada en la búsqueda de deriva lineal (`±5 %`).
const VAD_MAX_DRIFT_SLOPE: f64 = 0.05;
/// Paso grueso de desplazamiento en la búsqueda 2D de deriva (`500 ms`).
const VAD_DRIFT_COARSE_OFFSET_STEP_MS: i64 = 500;
/// Muestras máximas usadas en la malla gruesa 2D de deriva para mantener latencia < 5 ms.
const VAD_DRIFT_SAMPLE_LIMIT: usize = 300;

static SUBTITLE_SYNC_SEMAPHORE: OnceLock<Semaphore> = OnceLock::new();

fn sync_semaphore() -> &'static Semaphore {
    SUBTITLE_SYNC_SEMAPHORE.get_or_init(|| Semaphore::new(MAX_CONCURRENT_SYNC_JOBS))
}

/// Resultado de la alineación automática frente a una pista de referencia.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncAlignmentResult {
    pub applied: bool,
    pub offset_ms: i64,
    pub matched_before: usize,
    pub matched_after: usize,
}

/// Desplaza todos los bloques del subtítulo en `offset_ms` milisegundos (sin bajar de `0 ms`).
pub fn shift_cues_ms(cues: &mut [SrtCue], offset_ms: i64) {
    if offset_ms == 0 {
        return;
    }
    for cue in cues.iter_mut() {
        let dur = (cue.end_ms - cue.start_ms).max(100);
        let new_start = (cue.start_ms + offset_ms).max(0);
        cue.start_ms = new_start;
        cue.end_ms = new_start + dur;
    }
}

/// Reeescala todas las marcas temporales desde `from_fps_milli` hasta `to_fps_milli`.
pub fn rescale_cues_fps(cues: &mut [SrtCue], from_fps_milli: u32, to_fps_milli: u32) {
    if from_fps_milli == 0 || to_fps_milli == 0 || from_fps_milli == to_fps_milli {
        return;
    }
    let ratio = (from_fps_milli as f64) / (to_fps_milli as f64);
    for cue in cues.iter_mut() {
        let start = ((cue.start_ms as f64) * ratio).round() as i64;
        let end = ((cue.end_ms as f64) * ratio).round() as i64;
        cue.start_ms = start.max(0);
        cue.end_ms = end.max(cue.start_ms + 100);
    }
}

fn evaluate_offset_alignment(
    target_starts: &[i64],
    ref_starts: &[i64],
    offset_ms: i64,
) -> (usize, i64) {
    let mut hits = 0usize;
    let mut total_err = 0i64;
    let mut r_idx = 0usize;
    for &ts in target_starts {
        let shifted = ts + offset_ms;
        while r_idx < ref_starts.len() && ref_starts[r_idx] < shifted - MATCH_TOLERANCE_MS {
            r_idx += 1;
        }
        if r_idx < ref_starts.len() {
            let mut best_diff = (ref_starts[r_idx] - shifted).abs();
            if r_idx + 1 < ref_starts.len() {
                let next_diff = (ref_starts[r_idx + 1] - shifted).abs();
                if next_diff < best_diff {
                    best_diff = next_diff;
                }
            }
            if best_diff <= MATCH_TOLERANCE_MS {
                hits += 1;
                total_err += best_diff;
            }
        }
    }
    (hits, total_err)
}

/// Alinea `target` contra una pista de referencia `reference` ya sincronizada mediante histograma + refinamiento.
pub fn align_cues_to_reference(target: &mut [SrtCue], reference: &[SrtCue]) -> SyncAlignmentResult {
    if target.is_empty() || reference.is_empty() {
        return SyncAlignmentResult {
            applied: false,
            offset_ms: 0,
            matched_before: 0,
            matched_after: 0,
        };
    }

    let mut target_starts: Vec<i64> = target
        .iter()
        .take(MAX_ALIGNMENT_SAMPLE_CUES)
        .map(|c| c.start_ms)
        .collect();
    let mut ref_starts: Vec<i64> = reference
        .iter()
        .take(MAX_ALIGNMENT_SAMPLE_CUES)
        .map(|c| c.start_ms)
        .collect();
    target_starts.sort_unstable();
    ref_starts.sort_unstable();

    let (matched_before, initial_err) = evaluate_offset_alignment(&target_starts, &ref_starts, 0);

    // 1. Histograma grueso de diferencias `ref - target` dentro de `[-MAX_AUTO_OFFSET_MS, +MAX_AUTO_OFFSET_MS]`.
    let mut buckets: HashMap<i64, usize> = HashMap::new();
    for &ts in &target_starts {
        for &rs in &ref_starts {
            let diff = rs - ts;
            if diff.abs() <= MAX_AUTO_OFFSET_MS {
                let bucket = (diff / COARSE_HISTOGRAM_BUCKET_MS) * COARSE_HISTOGRAM_BUCKET_MS;
                *buckets.entry(bucket).or_insert(0) += 1;
            }
        }
    }

    let Some((&coarse_best, _)) = buckets.iter().max_by_key(|(_, &cnt)| cnt) else {
        return SyncAlignmentResult {
            applied: false,
            offset_ms: 0,
            matched_before,
            matched_after: matched_before,
        };
    };

    // 2. Refinamiento fino alrededor del pico grueso minimizando el error absoluto medio.
    let mut best_offset = 0i64;
    let mut best_hits = matched_before;
    let mut best_err = initial_err;
    let mut candidate = coarse_best - FINE_SEARCH_RADIUS_MS;
    while candidate <= coarse_best + FINE_SEARCH_RADIUS_MS {
        let (hits, err) = evaluate_offset_alignment(&target_starts, &ref_starts, candidate);
        if hits > best_hits
            || (hits == best_hits
                && (err < best_err || (err == best_err && candidate.abs() < best_offset.abs())))
        {
            best_hits = hits;
            best_err = err;
            best_offset = candidate;
        }
        candidate += FINE_SEARCH_STEP_MS;
    }

    if best_offset != 0 && best_hits >= matched_before + MIN_ALIGNED_GAIN {
        shift_cues_ms(target, best_offset);
        return SyncAlignmentResult {
            applied: true,
            offset_ms: best_offset,
            matched_before,
            matched_after: best_hits,
        };
    }

    SyncAlignmentResult {
        applied: false,
        offset_ms: 0,
        matched_before,
        matched_after: matched_before,
    }
}

/// Límite de tiempo para la extracción de subtítulos embebidos con `ffmpeg`.
const FFMPEG_SYNC_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// Extrae una pista de subtítulos textual embebida usando `ffmpeg` bajo semáforo de concurrencia.
pub async fn extract_embedded_srt_via_ffmpeg(
    video_path: &Path,
    sub_stream_idx: usize,
) -> Option<Vec<SrtCue>> {
    let _permit = sync_semaphore().acquire().await.ok()?;
    let path_buf = video_path.to_path_buf();
    let map_arg = format!("0:s:{sub_stream_idx}");

    let mut cmd = tokio::process::Command::new("ffmpeg");
    cmd.args(["-v", "quiet", "-i"])
        .arg(&path_buf)
        .args(["-map", &map_arg, "-f", "srt", "pipe:1"])
        .kill_on_drop(true);

    let output = tokio::time::timeout(FFMPEG_SYNC_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_srt(&text).ok()
}

/// Resultado de la sincronización contra actividad vocal (VAD) del audio.
#[derive(Debug, Clone)]
pub struct AudioVadSyncResult {
    pub applied: bool,
    pub offset_ms: i64,
    pub drift_applied: bool,
    pub drift_scale: f64,
    pub confidence_before: f64,
    pub confidence_after: f64,
}

/// Aplica escalado lineal de tiempo y desplazamiento (`t' = round(t * scale) + offset_ms`).
pub fn scale_and_shift_cues(cues: &mut [SrtCue], scale: f64, offset_ms: i64) {
    for cue in cues.iter_mut() {
        let dur = ((cue.end_ms - cue.start_ms) as f64 * scale).round() as i64;
        let new_start = ((cue.start_ms as f64 * scale).round() as i64 + offset_ms).max(0);
        cue.start_ms = new_start;
        cue.end_ms = new_start + dur.max(100);
    }
}

/// Convierte un listado de bloques SRT en índices de tramas VAD activas (`100 ms`).
fn collect_active_sub_frames(cues: &[SrtCue], max_frames: usize) -> Vec<usize> {
    let mut flags = vec![false; max_frames];
    for cue in cues {
        let start_f = (cue.start_ms.max(0) / VAD_FRAME_MS) as usize;
        let end_f = (cue.end_ms.max(cue.start_ms) / VAD_FRAME_MS) as usize;
        for flag in flags.iter_mut().take((end_f + 1).min(max_frames)).skip(start_f) {
            *flag = true;
        }
    }
    flags
        .into_iter()
        .enumerate()
        .filter_map(|(idx, active)| active.then_some(idx))
        .collect()
}

fn vad_correlation(audio_vad: &[u8], active_sub_frames: &[usize], lag_frames: isize) -> f64 {
    if active_sub_frames.is_empty() || audio_vad.is_empty() {
        return 0.0;
    }
    let len = audio_vad.len() as isize;
    let mut hits = 0usize;
    for &sub_idx in active_sub_frames {
        let target = sub_idx as isize + lag_frames;
        if target >= 0 && target < len && audio_vad[target as usize] > 0 {
            hits += 1;
        }
    }
    hits as f64 / active_sub_frames.len() as f64
}

/// Duración mínima del subtítulo para activar estimación de deriva lineal (5 minutos).
const VAD_MIN_SPAN_FOR_DRIFT_MS: i64 = 300_000;
/// Variación mínima de pendiente para aplicar reescalado de deriva (`0,05 %`).
const VAD_MIN_DRIFT_SLOPE: f64 = 0.0005;

fn score_linear_transform(
    sample_centers_ms: &[i64],
    audio_vad: &[u8],
    slope: f64,
    mid_ms: i64,
    offset_at_mid_ms: i64,
) -> f64 {
    if sample_centers_ms.is_empty() || audio_vad.is_empty() {
        return 0.0;
    }
    let len = audio_vad.len() as isize;
    let mut hits = 0usize;
    for &t in sample_centers_ms {
        let shifted_ms = t + ((t - mid_ms) as f64 * slope).round() as i64 + offset_at_mid_ms;
        let frame = (shifted_ms / VAD_FRAME_MS) as isize;
        if frame >= 0 && frame < len && audio_vad[frame as usize] > 0 {
            hits += 1;
        }
    }
    hits as f64 / sample_centers_ms.len() as f64
}

fn estimate_linear_drift(cues: &[SrtCue], audio_vad: &[u8]) -> Option<(f64, i64)> {
    let first_ms = cues.first()?.start_ms;
    let last_ms = cues.last()?.end_ms;
    let span_ms = last_ms - first_ms;
    if span_ms < VAD_MIN_SPAN_FOR_DRIFT_MS {
        return None;
    }

    let active_frames = collect_active_sub_frames(cues, audio_vad.len());
    if active_frames.len() < VAD_MIN_ACTIVE_SUB_FRAMES {
        return None;
    }

    let step = (active_frames.len() / VAD_DRIFT_SAMPLE_LIMIT).max(1);
    let sample_centers_ms: Vec<i64> = active_frames
        .iter()
        .step_by(step)
        .map(|&f| (f as i64) * VAD_FRAME_MS + (VAD_FRAME_MS / 2))
        .collect();
    let mid_ms = (first_ms + last_ms) / 2;

    let mut best_slope = 0.0f64;
    let mut best_offset_mid = 0i64;
    let mut best_score = -1.0f64;

    let coarse_slope_steps = (VAD_MAX_DRIFT_SLOPE / VAD_DRIFT_COARSE_SLOPE_STEP).round() as i32;
    for s_idx in -coarse_slope_steps..=coarse_slope_steps {
        let slope = (s_idx as f64) * VAD_DRIFT_COARSE_SLOPE_STEP;
        if slope.abs() < VAD_MIN_DRIFT_SLOPE {
            continue;
        }
        let mut off = -MAX_AUTO_OFFSET_MS;
        while off <= MAX_AUTO_OFFSET_MS {
            let sc = score_linear_transform(&sample_centers_ms, audio_vad, slope, mid_ms, off);
            if sc > best_score {
                best_score = sc;
                best_slope = slope;
                best_offset_mid = off;
            }
            off += VAD_DRIFT_COARSE_OFFSET_STEP_MS;
        }
    }

    // Refinamiento fino alrededor del mejor punto grueso usando todas las tramas activas.
    let all_centers_ms: Vec<i64> = active_frames
        .iter()
        .map(|&f| (f as i64) * VAD_FRAME_MS + (VAD_FRAME_MS / 2))
        .collect();
    let mut fine_slope = best_slope;
    let mut fine_offset_mid = best_offset_mid;
    let mut fine_score = -1.0f64;

    for ds in -5..=5 {
        let slope = best_slope + (ds as f64) * VAD_DRIFT_FINE_SLOPE_STEP;
        if slope.abs() < VAD_MIN_DRIFT_SLOPE || slope.abs() > VAD_MAX_DRIFT_SLOPE {
            continue;
        }
        let mut off = best_offset_mid - VAD_DRIFT_COARSE_OFFSET_STEP_MS;
        while off <= best_offset_mid + VAD_DRIFT_COARSE_OFFSET_STEP_MS {
            let sc = score_linear_transform(&all_centers_ms, audio_vad, slope, mid_ms, off);
            if sc > fine_score {
                fine_score = sc;
                fine_slope = slope;
                fine_offset_mid = off;
            }
            off += VAD_FRAME_MS;
        }
    }

    let intercept_ms = fine_offset_mid - ((mid_ms as f64) * fine_slope).round() as i64;
    let scale = 1.0 + fine_slope;
    Some((scale, intercept_ms))
}

/// Alinea `cues` contra un vector binario de actividad vocal (`100 ms` por trama) con detección de deriva lineal.
pub fn align_cues_to_audio_vad(cues: &mut [SrtCue], audio_vad: &[u8]) -> AudioVadSyncResult {
    let active_sub_frames = collect_active_sub_frames(cues, audio_vad.len());
    if active_sub_frames.len() < VAD_MIN_ACTIVE_SUB_FRAMES {
        return AudioVadSyncResult {
            applied: false,
            offset_ms: 0,
            drift_applied: false,
            drift_scale: 1.0,
            confidence_before: 0.0,
            confidence_after: 0.0,
        };
    }

    let confidence_before = vad_correlation(audio_vad, &active_sub_frames, 0);
    let max_lag_frames = (MAX_AUTO_OFFSET_MS / VAD_FRAME_MS) as isize;

    let mut best_lag = 0isize;
    let mut best_corr = confidence_before;
    for lag in -max_lag_frames..=max_lag_frames {
        let corr = vad_correlation(audio_vad, &active_sub_frames, lag);
        if corr > best_corr
            || ((corr - best_corr).abs() < 1e-9 && lag.abs() < best_lag.abs())
        {
            best_corr = corr;
            best_lag = lag;
        }
    }

    if best_corr < confidence_before + VAD_MIN_CORRELATION_GAIN {
        return AudioVadSyncResult {
            applied: false,
            offset_ms: 0,
            drift_applied: false,
            drift_scale: 1.0,
            confidence_before,
            confidence_after: confidence_before,
        };
    }

    if let Some((scale, intercept_ms)) = estimate_linear_drift(cues, audio_vad) {
        let mut trial = cues.to_vec();
        scale_and_shift_cues(&mut trial, scale, intercept_ms);
        let trial_active = collect_active_sub_frames(&trial, audio_vad.len());
        let drift_corr = vad_correlation(audio_vad, &trial_active, 0);
        if drift_corr > best_corr + 0.01 {
            cues.clone_from_slice(&trial);
            return AudioVadSyncResult {
                applied: true,
                offset_ms: intercept_ms,
                drift_applied: true,
                drift_scale: scale,
                confidence_before,
                confidence_after: drift_corr,
            };
        }
    }

    let offset_ms = (best_lag as i64) * VAD_FRAME_MS;
    shift_cues_ms(cues, offset_ms);
    AudioVadSyncResult {
        applied: true,
        offset_ms,
        drift_applied: false,
        drift_scale: 1.0,
        confidence_before,
        confidence_after: best_corr,
    }
}

/// Convierte energías RMS por trama en un vector binario VAD usando umbral adaptativo y suavizado.
pub(crate) fn rms_energies_to_vad_mask(energies: &[f32]) -> Vec<u8> {
    if energies.is_empty() {
        return Vec::new();
    }
    let mut non_zero: Vec<f32> = energies.iter().copied().filter(|&e| e > 1.0).collect();
    if non_zero.is_empty() {
        return vec![0; energies.len()];
    }
    non_zero.sort_by(|a, b| a.total_cmp(b));
    let pct_idx = ((non_zero.len() - 1) * VAD_SPEECH_ENERGY_PERCENTILE) / 100;
    let threshold = non_zero[pct_idx].max(VAD_MIN_RMS_FLOOR);

    let mut mask: Vec<u8> = energies
        .iter()
        .map(|&e| u8::from(e >= threshold))
        .collect();

    // Suavizado ligero de huecos de 1 trama (100 ms) entre palabras.
    for i in 1..mask.len().saturating_sub(1) {
        if mask[i] == 0 && mask[i - 1] == 1 && mask[i + 1] == 1 {
            mask[i] = 1;
        }
    }
    mask
}

/// Extrae el flujo de energía vocal (VAD a 100 ms por trama) desde el audio del vídeo usando `ffmpeg`.
pub async fn extract_audio_vad_frames_via_ffmpeg(video_path: &Path) -> Option<Vec<u8>> {
    let _permit = sync_semaphore().acquire().await.ok()?;
    let path_buf = video_path.to_path_buf();

    let mut child = tokio::process::Command::new("ffmpeg")
        .args(["-v", "quiet", "-i"])
        .arg(&path_buf)
        .args([
            "-vn",
            "-sn",
            "-dn",
            "-ac",
            "1",
            "-ar",
            &VAD_AUDIO_SAMPLE_RATE.to_string(),
            "-af",
            "highpass=f=200,lowpass=f=3000",
            "-f",
            "s16le",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;

    let mut stdout = child.stdout.take()?;
    let read_fut = async {
        let mut energies = Vec::new();
        let mut buf = vec![0u8; VAD_BYTES_PER_FRAME];
        let mut filled = 0usize;

        while energies.len() < VAD_MAX_FRAMES {
            let n = stdout.read(&mut buf[filled..]).await.ok()?;
            if n == 0 {
                break;
            }
            filled += n;
            if filled == VAD_BYTES_PER_FRAME {
                let mut sum_sq = 0.0f64;
                for &chunk in buf.as_chunks::<2>().0 {
                    let sample = i16::from_le_bytes(chunk) as f64;
                    sum_sq += sample * sample;
                }
                let rms = (sum_sq / VAD_SAMPLES_PER_FRAME as f64).sqrt() as f32;
                energies.push(rms);
                filled = 0;
            }
        }
        let _ = child.wait().await;
        Some(energies)
    };

    let energies = tokio::time::timeout(FFMPEG_SYNC_TIMEOUT, read_fut)
        .await
        .ok()??;
    if energies.is_empty() {
        return None;
    }
    Some(rms_energies_to_vad_mask(&energies))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_cues(starts: &[i64]) -> Vec<SrtCue> {
        starts
            .iter()
            .enumerate()
            .map(|(i, &s)| SrtCue {
                index: i + 1,
                start_ms: s,
                end_ms: s + 1500,
                text: format!("Línea {}", i + 1),
            })
            .collect()
    }

    #[test]
    fn test_shift_and_rescale_fps() {
        let mut cues = make_cues(&[10_000, 25_000, 100_000]);
        rescale_cues_fps(&mut cues, 25_000, 23_976);
        // 100_000 * (25000 / 23976) ≈ 104_271
        assert!((cues[2].start_ms - 104_271).abs() <= 2);

        shift_cues_ms(&mut cues, -15_000);
        assert_eq!(cues[0].start_ms, 0);
    }

    #[test]
    fn test_align_cues_recovers_constant_offset() {
        let reference = make_cues(&[
            5_000, 12_000, 18_500, 24_000, 31_200, 40_000, 48_700, 55_100, 63_400, 72_000,
        ]);
        // El subtítulo objetivo llega adelantado 4,2 segundos respecto al vídeo.
        let mut target = make_cues(&[
            800, 7_800, 14_300, 19_800, 27_000, 35_800, 44_500, 50_900, 59_200, 67_800,
        ]);

        let res = align_cues_to_reference(&mut target, &reference);
        assert!(res.applied);
        assert!((res.offset_ms - 4_200).abs() <= FINE_SEARCH_STEP_MS);
        assert_eq!(res.matched_after, 10);
    }

    #[test]
    fn test_rms_energies_to_vad_mask_adaptive_and_smooths() {
        let energies = [50.0, 40.0, 900.0, 80.0, 950.0, 30.0, 20.0, 1000.0];
        let mask = rms_energies_to_vad_mask(&energies);
        // El hueco de 1 trama en índice 3 entre dos tramas activas se suaviza a 1.
        assert_eq!(mask, vec![0, 0, 1, 1, 1, 0, 0, 1]);
    }

    #[test]
    fn test_align_cues_to_audio_vad_constant_offset() {
        // 120 s de audio sintético (1200 tramas de 100 ms).
        let mut vad = vec![0u8; 1200];
        let true_starts = [
            10_000, 18_000, 26_000, 34_000, 42_000, 52_000, 61_000, 70_000, 82_000, 95_000,
        ];
        for &s in &true_starts {
            let f0 = (s / VAD_FRAME_MS) as usize;
            for slot in vad.iter_mut().skip(f0).take(15) {
                *slot = 1;
            }
        }

        // Subtítulo desfasado -3.5 s (llega antes).
        let shifted_starts: Vec<i64> = true_starts.iter().map(|&s| s - 3_500).collect();
        let mut cues = make_cues(&shifted_starts);
        let res = align_cues_to_audio_vad(&mut cues, &vad);

        assert!(res.applied);
        assert!(!res.drift_applied);
        assert!((res.offset_ms - 3_500).abs() <= VAD_FRAME_MS);
        assert!(res.confidence_after > res.confidence_before);
    }

    #[test]
    fn test_align_cues_to_audio_vad_detects_linear_drift() {
        // 12 minutos de audio sintético (7200 tramas de 100 ms).
        let mut vad = vec![0u8; 7200];
        let mut sub_starts = Vec::new();
        let scale = 1.04_f64;
        let base_offset = 1_000_i64;

        for i in 0..24_i64 {
            let sub_t = 15_000 + i * 23_000 + (i % 3) * 4_700 + (i % 5) * 2_100;
            sub_starts.push(sub_t);
            let audio_t = ((sub_t as f64) * scale).round() as i64 + base_offset;
            let f0 = (audio_t / VAD_FRAME_MS) as usize;
            for slot in vad.iter_mut().skip(f0).take(15) {
                *slot = 1;
            }
        }

        let mut cues = make_cues(&sub_starts);
        let res = align_cues_to_audio_vad(&mut cues, &vad);

        assert!(res.applied, "res={res:?}");
        assert!(res.drift_applied, "res={res:?}");
        assert!((res.drift_scale - scale).abs() < 0.01);
        assert!(res.confidence_after > 0.85);
    }
}
