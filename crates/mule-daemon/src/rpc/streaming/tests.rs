// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use tempfile::TempDir;

use super::range::{parse_byte_range, serve_video_with_range, ByteRange};
use super::resolver::{validate_authorized_video_path_sync, ResolveMediaError};
use super::subtitles::{ass_to_webvtt, discover_companion_subtitles_sync, srt_to_webvtt};
use super::transcode::{
    build_ffmpeg_args, select_effective_accel_mode, AudioTrackInfo, ChapterInfo,
    MediaProbeSummary, TranscodeOptions,
};

#[test]
fn test_parse_byte_range_cases() {
    assert_eq!(
        parse_byte_range("bytes=0-99", 1000),
        Some(ByteRange { start: 0, end: 99 })
    );
    assert_eq!(
        parse_byte_range("bytes=500-", 1000),
        Some(ByteRange {
            start: 500,
            end: 999
        })
    );
    assert_eq!(
        parse_byte_range("bytes=-200", 1000),
        Some(ByteRange {
            start: 800,
            end: 999
        })
    );
    assert_eq!(
        parse_byte_range("bytes=900-5000", 1000),
        Some(ByteRange {
            start: 900,
            end: 999
        })
    );
    assert_eq!(parse_byte_range("bytes=1000-", 1000), None);
    assert_eq!(parse_byte_range("bytes=500-400", 1000), None);
    assert_eq!(parse_byte_range("bytes=0-10", 0), None);
    assert_eq!(parse_byte_range("items=0-10", 1000), None);
}

#[test]
fn test_srt_to_webvtt_conversion() {
    let srt = "\u{feff}1\r\n00:00:01,500 --> 00:00:04,250\r\nHola mundo\r\n\r\n2\r\n00:01:00,000 --> 00:01:02,100\r\nSegunda línea\r\n";
    let vtt = srt_to_webvtt(srt.as_bytes());
    assert!(vtt.starts_with("WEBVTT\n\n"));
    assert!(vtt.contains("00:00:01.500 --> 00:00:04.250"));
    assert!(vtt.contains("00:01:00.000 --> 00:01:02.100"));
    assert!(!vtt.contains('\r'));
}

#[test]
fn test_ass_to_webvtt_filters_hidden_fansub_warnings_and_drawings() {
    let ass = "\u{feff}[Script Info]\r\nTitle: Test\r\n\r\n[Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\nDialogue: 99,0:00:00.01,0:00:15.01,Default,,0,0,0,,{\\org(0,0)\\fscx0\\fscy0\\clip(0,0,0,0)}Tu reproductor no soporta \\Nel formato de subtítulos de este episodio.\r\nDialogue: 0,0:00:00.50,0:00:02.00,Signs,,0,0,0,,{\\p1}m 0 0 l 100 0 100 100{\\p0}\r\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\alpha&HFF&}Texto oculto estático\r\nDialogue: 0,0:00:01.50,0:00:04.25,Default,,0,0,0,,{\\i1}Hola{\\i0}\\NMundo\r\nDialogue: 0,0:00:05.00,0:00:07.00,Default,,0,0,0,,{\\alpha&HFF&\\fad(200,200)}Con fundido visible\r\n";
    let vtt = ass_to_webvtt(ass.as_bytes());
    assert!(vtt.starts_with("WEBVTT\n\n"));
    assert!(!vtt.contains("Tu reproductor no soporta"));
    assert!(!vtt.contains("m 0 0 l 100 0"));
    assert!(!vtt.contains("Texto oculto estático"));
    assert!(vtt.contains("00:00:01.500 --> 00:00:04.250\n<i>Hola</i>\nMundo"));
    assert!(vtt.contains("00:00:05.000 --> 00:00:07.000\nCon fundido visible"));
}

#[test]
fn test_discover_companion_subtitles_sync() {
    let dir = TempDir::new().unwrap();
    let video = dir.path().join("Pelicula (2025).mp4");
    std::fs::write(&video, b"fake").unwrap();
    std::fs::write(dir.path().join("Pelicula (2025).en.srt"), b"1").unwrap();
    std::fs::write(dir.path().join("Pelicula (2025).es.srt"), b"1").unwrap();
    std::fs::write(dir.path().join("OtraPelicula.es.srt"), b"1").unwrap();

    let tracks = discover_companion_subtitles_sync(&video);
    assert_eq!(tracks.len(), 2);
    // Español debe ir primero.
    assert_eq!(tracks[0].lang, "es");
    assert_eq!(tracks[0].label, "Español");
    assert_eq!(tracks[1].lang, "en");
    assert_eq!(tracks[1].label, "Inglés");
}

#[test]
fn test_validate_authorized_video_path_security() {
    let auth_dir = TempDir::new().unwrap();
    let outside_dir = TempDir::new().unwrap();

    let valid_video = auth_dir.path().join("demo.mp4");
    let invalid_ext = auth_dir.path().join("notas.txt");
    let outside_video = outside_dir.path().join("secreto.mp4");
    std::fs::write(&valid_video, b"0000").unwrap();
    std::fs::write(&invalid_ext, b"hola").unwrap();
    std::fs::write(&outside_video, b"0000").unwrap();

    let roots = vec![auth_dir.path().to_path_buf()];

    assert!(validate_authorized_video_path_sync(&valid_video, &roots).is_ok());
    assert!(matches!(
        validate_authorized_video_path_sync(&invalid_ext, &roots),
        Err(ResolveMediaError::UnsupportedMedia)
    ));
    assert!(matches!(
        validate_authorized_video_path_sync(&outside_video, &roots),
        Err(ResolveMediaError::Forbidden)
    ));
    let traversal = auth_dir.path().join("..").join("demo.mp4");
    assert!(matches!(
        validate_authorized_video_path_sync(&traversal, &roots),
        Err(ResolveMediaError::Forbidden)
    ));
}

#[tokio::test]
async fn test_serve_video_with_range_partial_and_invalid() {
    let dir = TempDir::new().unwrap();
    let video = dir.path().join("clip.mp4");
    std::fs::write(&video, b"0123456789ABCDEF").unwrap();

    let mut headers = HeaderMap::new();
    headers.insert(header::RANGE, HeaderValue::from_static("bytes=4-9"));
    let resp = serve_video_with_range(&video, 16, &headers).await;
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        resp.headers().get(header::CONTENT_RANGE).unwrap(),
        "bytes 4-9/16"
    );
    assert_eq!(resp.headers().get(header::CONTENT_LENGTH).unwrap(), "6");
    assert_eq!(
        resp.headers().get(header::CACHE_CONTROL).unwrap(),
        "private, max-age=3600"
    );
    let etag = resp.headers().get(header::ETAG).unwrap().clone();
    let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(&body[..], b"456789");

    // `If-None-Match` coincidente sin `Range` debe devolver 304 Not Modified.
    let mut inm_headers = HeaderMap::new();
    inm_headers.insert(header::IF_NONE_MATCH, etag);
    let not_mod = serve_video_with_range(&video, 16, &inm_headers).await;
    assert_eq!(not_mod.status(), StatusCode::NOT_MODIFIED);

    // `If-Range` no coincidente debe ignorar `Range` y devolver el archivo completo (200 OK).
    let mut stale_ir_headers = HeaderMap::new();
    stale_ir_headers.insert(header::RANGE, HeaderValue::from_static("bytes=4-9"));
    stale_ir_headers.insert(header::IF_RANGE, HeaderValue::from_static("W/\"stale\""));
    let full_resp = serve_video_with_range(&video, 16, &stale_ir_headers).await;
    assert_eq!(full_resp.status(), StatusCode::OK);
    assert_eq!(full_resp.headers().get(header::CONTENT_LENGTH).unwrap(), "16");

    let mut bad_headers = HeaderMap::new();
    bad_headers.insert(header::RANGE, HeaderValue::from_static("bytes=99-120"));
    let bad_resp = serve_video_with_range(&video, 16, &bad_headers).await;
    assert_eq!(bad_resp.status(), StatusCode::RANGE_NOT_SATISFIABLE);
}

#[test]
fn test_select_effective_accel_mode_auto_priority() {
    assert_eq!(
        select_effective_accel_mode("auto", &["qsv".to_string(), "vaapi".to_string()]),
        "vaapi"
    );
    assert_eq!(
        select_effective_accel_mode("auto", &["v4l2m2m".to_string()]),
        "v4l2m2m"
    );
    assert_eq!(select_effective_accel_mode("auto", &[]), "software");
    assert_eq!(
        select_effective_accel_mode("nvenc", &["vaapi".to_string()]),
        "nvenc"
    );
}

#[test]
fn test_build_ffmpeg_args_hw_sw_and_multiaudio() {
    let probe = MediaProbeSummary {
        native_playable: false,
        ffmpeg_available: true,
        duration_seconds: Some(120.0),
        video_codec: Some("hevc".to_string()),
        audio_codec: Some("ac3".to_string()),
        video_pix_fmt: Some("yuv420p".to_string()),
        video_width: Some(1920),
        video_height: Some(1080),
        audio_tracks: vec![
            AudioTrackInfo {
                index: 0,
                lang: "eng".to_string(),
                title: String::new(),
                codec: "ac3".to_string(),
                channels: 6,
                label: "Inglés #1 (AC3 5.1)".to_string(),
            },
            AudioTrackInfo {
                index: 1,
                lang: "spa".to_string(),
                title: String::new(),
                codec: "aac".to_string(),
                channels: 2,
                label: "Español #2 (AAC 2.0)".to_string(),
            },
        ],
        embedded_subtitles: Vec::new(),
        chapters: Vec::new(),
    };

    let vaapi_args = build_ffmpeg_args(
        std::path::Path::new("/tmp/movie.mkv"),
        &probe,
        &TranscodeOptions {
            start_seconds: Some(42.5),
            audio_track_index: Some(1),
            accel_mode: "vaapi".to_string(),
            max_quality: "720p".to_string(),
            allow_hevc_copy: false,
        },
    );
    assert!(vaapi_args.contains(&"-vaapi_device".to_string()));
    assert!(vaapi_args.contains(&"h264_vaapi".to_string()));
    assert!(vaapi_args.contains(&"0:a:1?".to_string()));
    assert!(vaapi_args.contains(&"aac".to_string()));
    assert!(!vaapi_args.windows(2).any(|w| w == ["-c:a", "copy"]));
    assert!(!vaapi_args.contains(&"-avoid_negative_ts".to_string()));

    let sw_args_aac_no_seek = build_ffmpeg_args(
        std::path::Path::new("/tmp/movie.mkv"),
        &probe,
        &TranscodeOptions {
            start_seconds: None,
            audio_track_index: Some(1),
            accel_mode: "software".to_string(),
            max_quality: "original".to_string(),
            allow_hevc_copy: false,
        },
    );
    assert!(sw_args_aac_no_seek
        .windows(2)
        .any(|w| w == ["-c:a", "copy"]));

    let sw_args = build_ffmpeg_args(
        std::path::Path::new("/tmp/movie.mkv"),
        &probe,
        &TranscodeOptions {
            start_seconds: None,
            audio_track_index: Some(0),
            accel_mode: "software".to_string(),
            max_quality: "original".to_string(),
            allow_hevc_copy: false,
        },
    );
    assert!(sw_args.windows(2).any(|w| w == ["-probesize", "1M"]));
    assert!(sw_args.windows(2).any(|w| w == ["-analyzeduration", "2M"]));
    assert!(sw_args.contains(&"libx264".to_string()));
    assert!(sw_args.windows(2).any(|w| w == ["-preset", "ultrafast"]));
    assert!(sw_args.windows(2).any(|w| w == ["-tune", "fastdecode"]));
    assert!(sw_args.windows(2).any(|w| w == ["-g", "48"]));
    assert!(sw_args.windows(2).any(|w| w == ["-threads", "0"]));
    assert!(sw_args.contains(&"aac".to_string()));
    assert!(!sw_args.contains(&"-avoid_negative_ts".to_string()));

    let hevc_copy_args = build_ffmpeg_args(
        std::path::Path::new("/tmp/movie.mkv"),
        &probe,
        &TranscodeOptions {
            start_seconds: Some(12.0),
            audio_track_index: Some(0),
            accel_mode: "software".to_string(),
            max_quality: "original".to_string(),
            allow_hevc_copy: true,
        },
    );
    assert!(hevc_copy_args.windows(2).any(|w| w == ["-c:v", "copy"]));
    assert!(hevc_copy_args.windows(2).any(|w| w == ["-tag:v", "hvc1"]));
    assert!(hevc_copy_args.windows(2).any(|w| w == ["-fflags", "+genpts"]));
    assert!(hevc_copy_args
        .windows(2)
        .any(|w| w == ["-avoid_negative_ts", "make_zero"]));
    assert!(hevc_copy_args
        .iter()
        .any(|a| a.contains("negative_cts_offsets")));
    assert!(!hevc_copy_args.contains(&"libx264".to_string()));
}

#[test]
fn test_build_ffmpeg_args_10bit_h264_and_quality_cap() {
    let probe_10bit = MediaProbeSummary {
        native_playable: false,
        ffmpeg_available: true,
        duration_seconds: Some(90.0),
        video_codec: Some("h264".to_string()),
        audio_codec: Some("aac".to_string()),
        video_pix_fmt: Some("yuv420p10le".to_string()),
        video_width: Some(1920),
        video_height: Some(1080),
        audio_tracks: Vec::new(),
        embedded_subtitles: Vec::new(),
        chapters: Vec::new(),
    };
    let args_10bit = build_ffmpeg_args(
        std::path::Path::new("/tmp/anime.mkv"),
        &probe_10bit,
        &TranscodeOptions {
            start_seconds: None,
            audio_track_index: None,
            accel_mode: "software".to_string(),
            max_quality: "original".to_string(),
            allow_hevc_copy: false,
        },
    );
    assert!(args_10bit.contains(&"libx264".to_string()));
    assert!(!args_10bit.windows(2).any(|w| w == ["-c:v", "copy"]));

    let probe_8bit = MediaProbeSummary {
        video_pix_fmt: Some("yuv420p".to_string()),
        ..probe_10bit
    };
    let args_720p = build_ffmpeg_args(
        std::path::Path::new("/tmp/movie.mp4"),
        &probe_8bit,
        &TranscodeOptions {
            start_seconds: Some(30.0),
            audio_track_index: None,
            accel_mode: "software".to_string(),
            max_quality: "720p".to_string(),
            allow_hevc_copy: false,
        },
    );
    assert!(args_720p.contains(&"libx264".to_string()));
    assert!(args_720p.iter().any(|a| a.contains("min(720,ih)")));
    assert!(!args_720p.contains(&"-avoid_negative_ts".to_string()));
}

#[test]
fn test_playback_state_sqlite_roundtrip() {
    let db = mule_core::Database::open_in_memory().unwrap();
    let rec = mule_core::persistence::sqlite::media::PlaybackState {
        source_kind: "movie".to_string(),
        item_id: "mov-123".to_string(),
        position_seconds: 1234.5,
        duration_seconds: 5400.0,
        audio_track_index: Some(1),
        subtitle_track_id: Some("Pelicula.es.srt".to_string()),
        subtitle_offset_ms: -500,
        completed: false,
        updated_at: 99999,
    };
    db.upsert_playback_state(&rec).unwrap();
    let loaded = db.get_playback_state("movie", "mov-123").unwrap().unwrap();
    assert!((loaded.position_seconds - 1234.5).abs() < 0.01);
    assert_eq!(loaded.audio_track_index, Some(1));
    assert_eq!(loaded.subtitle_track_id.as_deref(), Some("Pelicula.es.srt"));
    assert_eq!(loaded.subtitle_offset_ms, -500);
    assert!(!loaded.completed);
}

#[test]
fn test_chapter_info_serialization() {
    let chapter = ChapterInfo {
        title: "Introducción".to_string(),
        start_seconds: 12.5,
        end_seconds: 95.0,
    };
    let val = serde_json::to_value(&chapter).unwrap();
    assert_eq!(val["title"], "Introducción");
    assert_eq!(val["startSeconds"], 12.5);
    assert_eq!(val["endSeconds"], 95.0);
}
