// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Pruebas offline de renderizado y estado del Cockpit TUI (`ratatui::backend::TestBackend`).

use image::DynamicImage;
use mule_cli::tui::render::draw_ui;
use mule_cli::tui::state::{InputMode, TuiState, TuiTab, BANDWIDTH_HISTORY_CAP};
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use ratatui_image::picker::Picker;
use serde_json::json;

#[test]
fn test_tui_state_navigation_bandwidth_and_poster_cache() {
    let picker = Picker::from_fontsize((8, 16));
    let mut state = TuiState::new(Some(picker));

    // 1. Anillo de ancho de banda acotado
    for i in 0..100 {
        state.push_bandwidth(i * 1024, i * 512);
    }
    assert_eq!(state.dl_history.len(), BANDWIDTH_HISTORY_CAP);
    assert_eq!(state.ul_history.len(), BANDWIDTH_HISTORY_CAP);
    assert_eq!(state.dl_history.back().copied(), Some(99));

    // 2. Navegación cíclica de pestañas
    assert_eq!(state.active_tab, TuiTab::Dashboard);
    state.active_tab = state.active_tab.next();
    assert_eq!(state.active_tab, TuiTab::Downloads);
    state.active_tab = state.active_tab.prev();
    assert_eq!(state.active_tab, TuiTab::Dashboard);

    // 3. Caché de póster en memoria con ratatui-image
    state.media_items = vec![json!({
        "id": "mov-1",
        "title": "Ejemplo",
        "year": 2026,
        "mediaType": "movie",
        "status": "wanted",
        "posterUrl": "https://example.invalid/poster.png"
    })];
    state.active_tab = TuiTab::Media;
    state.store_poster(
        "https://example.invalid/poster.png".to_string(),
        DynamicImage::new_rgb8(32, 48),
    );
    assert!(state.poster_state.is_some());
}

#[test]
fn test_tui_renders_all_tabs_and_modal_without_panicking() {
    let picker = Picker::from_fontsize((8, 16));
    let mut state = TuiState::new(Some(picker));
    state.system_status = json!({
        "version": "0.5.5",
        "networkState": "preview-active",
        "storage": { "incoming": { "freeBytes": 50_000_000_000u64, "totalBytes": 100_000_000_000u64 } }
    });
    state.downloads = vec![json!({
        "id": "abcdef123456",
        "fileName": "BigBuckBunny.mkv",
        "progressPercent": 62.5,
        "totalBytes": 1_048_576_000u64,
        "downloadSpeedBytesPerSec": 2_097_152u64,
        "etaSeconds": 120,
        "state": "downloading",
        "sourcesCount": 14
    })];
    state.media_items = vec![json!({
        "id": "m1",
        "title": "Big Buck Bunny",
        "year": 2008,
        "mediaType": "movie",
        "status": "downloaded",
        "overview": "Corto de animación libre."
    })];
    state.servers = vec![json!({
        "address": "127.0.0.1:4661",
        "name": "eMule Loopback",
        "users": 120
    })];
    state.logs = vec!["2026-12-11 [INFO] Demonio listo".to_string()];

    let backend = TestBackend::new(100, 32);
    let mut terminal = Terminal::new(backend).expect("crear TestBackend");

    for tab in TuiTab::ALL {
        state.active_tab = tab;
        terminal
            .draw(|f| draw_ui(f, &mut state))
            .expect("renderizar pestaña TUI");
    }

    state.input_mode = InputMode::AddLink("ed2k://|file|".to_string());
    terminal
        .draw(|f| draw_ui(f, &mut state))
        .expect("renderizar modal AddLink");

    state.input_mode = InputMode::SearchQuery("ubuntu".to_string());
    terminal
        .draw(|f| draw_ui(f, &mut state))
        .expect("renderizar modal SearchQuery");

    state.input_mode = InputMode::Normal;
    state.show_help = true;
    terminal
        .draw(|f| draw_ui(f, &mut state))
        .expect("renderizar ayuda flotante");
}
