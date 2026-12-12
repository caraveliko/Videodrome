// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Cockpit TUI en vivo (`mule-cli ui` / `mule-cli top`) con soporte gráfico Kitty/Sixel/Halfblocks.

pub mod render;
pub mod state;

use crate::client::{run_async, ConnectionConfig, DaemonHttpClient, DaemonWsClient};
use crate::commands::subtitles::run_play;
use crossterm::event::{
    DisableMouseCapture, EnableMouseCapture, Event, EventStream, KeyCode, KeyEvent, KeyModifiers,
    MouseButton, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use futures_util::StreamExt;
use image::DynamicImage;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use ratatui_image::picker::Picker;
use serde_json::{json, Value};
use state::{InputMode, TuiState, TuiTab};
use std::io;
use std::time::Duration;
use tokio::sync::mpsc;

/// Intervalo de refresco periódico de telemetría y listas en la TUI.
const TELEMETRY_POLL_INTERVAL: Duration = Duration::from_secs(2);

/// Tiempo máximo de espera al descargar una carátula/póster para la vista de biblioteca.
const POSTER_FETCH_TIMEOUT: Duration = Duration::from_secs(6);

/// Tamaño máximo en píxeles de caché por defecto para el detector gráfico si falla el sondeo stdio.
const FALLBACK_FONT_SIZE: (u16, u16) = (8, 16);

/// Guardia RAII para restaurar siempre el terminal al salir (incluso ante errores).
struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
    }
}

/// Arranca de forma síncrona el Cockpit TUI conectado a `conn`.
pub fn run_ui(conn: &ConnectionConfig) -> Result<(), Box<dyn std::error::Error>> {
    run_async(execute_ui(conn))
}

/// Bucle principal asíncrono de la TUI.
async fn execute_ui(conn: &ConnectionConfig) -> Result<(), Box<dyn std::error::Error>> {
    let http = DaemonHttpClient::new(&conn.base_url, conn.token.clone())?;
    let mut ws_opt = DaemonWsClient::connect(&conn.base_url, conn.token.as_deref())
        .await
        .ok();
    if let Some(ws) = ws_opt.as_mut() {
        let _ = ws
            .subscribe_events(&["downloads", "search", "system", "media"])
            .await;
    }

    // Sondeo gráfico ANTES de entrar en raw mode o justo tras inicializar terminal
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let _guard = TerminalGuard;

    let picker =
        Picker::from_query_stdio().unwrap_or_else(|_| Picker::from_fontsize(FALLBACK_FONT_SIZE));
    let mut state = TuiState::new(Some(picker));

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    refresh_all(&http, &mut state).await;

    let (poster_tx, mut poster_rx) = mpsc::channel::<(String, DynamicImage)>(8);
    let poster_http = reqwest::Client::builder()
        .timeout(POSTER_FETCH_TIMEOUT)
        .build()
        .ok();
    let mut events = EventStream::new();
    let mut poll_tick = tokio::time::interval(TELEMETRY_POLL_INTERVAL);

    while !state.should_quit {
        maybe_spawn_poster_fetch(&mut state, poster_http.as_ref(), &poster_tx);
        terminal.draw(|f| render::draw_ui(f, &mut state))?;

        tokio::select! {
            Some(Ok(ev)) = events.next() => {
                handle_terminal_event(ev, &http, conn, &mut state).await;
            }
            Some((url, img)) = poster_rx.recv() => {
                state.store_poster(url, img);
            }
            _ = poll_tick.tick() => {
                refresh_all(&http, &mut state).await;
            }
            ws_res = async {
                match ws_opt.as_mut() {
                    Some(ws) => ws.next_event().await,
                    None => std::future::pending().await,
                }
            } => {
                if let Ok(Some(evt)) = ws_res {
                    if let Some(items) = evt
                        .get("params")
                        .and_then(|p| p.get("results"))
                        .and_then(|r| r.as_array())
                    {
                        for item in items {
                            state.push_search_result(item, "server");
                        }
                        state.clamp_selections();
                    } else {
                        refresh_fast_metrics(&http, &mut state).await;
                    }
                } else {
                    ws_opt = None;
                }
            }
        }
    }

    Ok(())
}

/// Refresca todas las vistas del demonio en paralelo mediante `tokio::join!`.
async fn refresh_all(http: &DaemonHttpClient, state: &mut TuiState) {
    let (_, media_res, srv_res, kad_res, pol_res, logs_res) = tokio::join!(
        refresh_fast_metrics(http, state),
        http.call_rpc("media.list", json!({})),
        http.call_rpc("servers.list", json!({})),
        http.call_rpc("kad.status", json!({})),
        http.call_rpc("network.getPolicy", json!({})),
        http.call_rpc("system.logs", json!({ "limit": 50 })),
    );

    if let Ok(res) = media_res {
        state.media_items = extract_array(&res, "items");
    }
    if let Ok(res) = srv_res {
        state.servers = extract_array(&res, "servers");
    }
    if let Ok(res) = kad_res {
        state.kad_status = res;
    }
    if let Ok(res) = pol_res {
        state.network_policy = res;
    }
    if let Ok(res) = logs_res {
        state.logs = extract_log_lines(&res);
    }
    state.clamp_selections();
}

/// Refresca en paralelo métricas rápidas de estado y cola de descargas.
async fn refresh_fast_metrics(http: &DaemonHttpClient, state: &mut TuiState) {
    let (status_res, dl_res) = tokio::join!(
        http.call_rpc("system.status", json!({})),
        http.call_rpc("downloads.list", json!({})),
    );
    if let Ok(res) = status_res {
        state.system_status = res;
    }
    if let Ok(res) = dl_res {
        state.downloads = extract_array(&res, "downloads");
        let mut dl_bps = 0u64;
        let mut ul_bps = 0u64;
        for d in &state.downloads {
            dl_bps += d
                .get("downloadSpeedBytesPerSec")
                .or_else(|| d.get("speedBytesPerSec"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            ul_bps += d
                .get("uploadSpeedBytesPerSec")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
        }
        state.push_bandwidth(dl_bps, ul_bps);
    }
    state.clamp_selections();
}

/// Gestiona eventos de teclado y ratón de `crossterm`.
async fn handle_terminal_event(
    ev: Event,
    http: &DaemonHttpClient,
    conn: &ConnectionConfig,
    state: &mut TuiState,
) {
    match ev {
        Event::Key(key) => handle_key_event(key, http, conn, state).await,
        Event::Mouse(mouse) => {
            if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) && mouse.row <= 2 {
                // Cambio rápido de pestaña por clic en la cabecera
                state.active_tab = state.active_tab.next();
                state.sync_poster_from_cache();
            } else if matches!(mouse.kind, MouseEventKind::ScrollDown) {
                state.next_row();
            } else if matches!(mouse.kind, MouseEventKind::ScrollUp) {
                state.prev_row();
            }
        }
        _ => {}
    }
}

/// Procesa atajos de teclado según el modo activo (`Normal` o `AddLink`).
async fn handle_key_event(
    key: KeyEvent,
    http: &DaemonHttpClient,
    conn: &ConnectionConfig,
    state: &mut TuiState,
) {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        state.should_quit = true;
        return;
    }

    if state.show_help {
        if matches!(
            key.code,
            KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') | KeyCode::Enter
        ) {
            state.show_help = false;
        }
        return;
    }

    match state.input_mode.clone() {
        InputMode::Normal => {}
        InputMode::AddLink(mut buf) => {
            match key.code {
                KeyCode::Esc => state.input_mode = InputMode::Normal,
                KeyCode::Enter => {
                    let link = buf.trim().to_string();
                    state.input_mode = InputMode::Normal;
                    if !link.is_empty() {
                        match http
                            .call_rpc("downloads.addEd2kLink", json!({ "link": link }))
                            .await
                        {
                            Ok(_) => {
                                state.set_toast("Enlace añadido a la cola de descargas");
                                refresh_fast_metrics(http, state).await;
                            }
                            Err(e) => state.set_toast(format!("Error al añadir: {e}")),
                        }
                    }
                }
                KeyCode::Backspace => {
                    buf.pop();
                    state.input_mode = InputMode::AddLink(buf);
                }
                KeyCode::Char(c) => {
                    buf.push(c);
                    state.input_mode = InputMode::AddLink(buf);
                }
                _ => {}
            }
            return;
        }
        InputMode::SearchQuery(mut buf) => {
            match key.code {
                KeyCode::Esc => state.input_mode = InputMode::Normal,
                KeyCode::Enter => {
                    let query = buf.trim().to_string();
                    state.input_mode = InputMode::Normal;
                    if !query.is_empty() {
                        run_tui_search(http, state, &query).await;
                    }
                }
                KeyCode::Backspace => {
                    buf.pop();
                    state.input_mode = InputMode::SearchQuery(buf);
                }
                KeyCode::Char(c) => {
                    buf.push(c);
                    state.input_mode = InputMode::SearchQuery(buf);
                }
                _ => {}
            }
            return;
        }
    }

    match key.code {
        KeyCode::Char('q') | KeyCode::Esc => state.should_quit = true,
        KeyCode::Char('?') => state.show_help = !state.show_help,
        KeyCode::Char('/') => {
            state.active_tab = TuiTab::Search;
            state.input_mode = InputMode::SearchQuery(String::new());
        }
        KeyCode::Tab => {
            state.active_tab = state.active_tab.next();
            state.sync_poster_from_cache();
        }
        KeyCode::BackTab => {
            state.active_tab = state.active_tab.prev();
            state.sync_poster_from_cache();
        }
        KeyCode::Char('1') => state.active_tab = TuiTab::Dashboard,
        KeyCode::Char('2') => state.active_tab = TuiTab::Downloads,
        KeyCode::Char('3') => {
            state.active_tab = TuiTab::Media;
            state.sync_poster_from_cache();
        }
        KeyCode::Char('4') => state.active_tab = TuiTab::Search,
        KeyCode::Char('5') => state.active_tab = TuiTab::Network,
        KeyCode::Char('6') => state.active_tab = TuiTab::Logs,
        KeyCode::Down | KeyCode::Char('j') => state.next_row(),
        KeyCode::Up | KeyCode::Char('k') if state.active_tab != TuiTab::Network => state.prev_row(),
        KeyCode::Char('R') => {
            refresh_all(http, state).await;
            state.set_toast("Datos actualizados");
        }
        KeyCode::Char('a') if state.active_tab == TuiTab::Downloads => {
            state.input_mode = InputMode::AddLink(String::new());
        }
        KeyCode::Char('p') if state.active_tab == TuiTab::Downloads => {
            if let Some(id) = selected_id(state.selected_download_item()) {
                let _ = http.call_rpc("downloads.pause", json!({ "id": id })).await;
                state.set_toast("Descarga pausada");
                refresh_fast_metrics(http, state).await;
            }
        }
        KeyCode::Char('r') if state.active_tab == TuiTab::Downloads => {
            if let Some(id) = selected_id(state.selected_download_item()) {
                let _ = http.call_rpc("downloads.resume", json!({ "id": id })).await;
                state.set_toast("Descarga reanudada");
                refresh_fast_metrics(http, state).await;
            }
        }
        KeyCode::Char('d') if state.active_tab == TuiTab::Downloads => {
            if let Some(id) = selected_id(state.selected_download_item()) {
                let _ = http
                    .call_rpc(
                        "downloads.remove",
                        json!({ "id": id, "deleteFiles": false }),
                    )
                    .await;
                state.set_toast("Descarga eliminada de la cola");
                refresh_fast_metrics(http, state).await;
            }
        }
        KeyCode::Char('g') if state.active_tab == TuiTab::Media => {
            if let Some(id) = selected_id(state.selected_media_item()) {
                match http
                    .call_rpc("media.autoGrab", json!({ "mediaId": id }))
                    .await
                {
                    Ok(_) => state.set_toast("Auto-grab lanzado"),
                    Err(e) => state.set_toast(format!("Error auto-grab: {e}")),
                }
            }
        }
        KeyCode::Char('s') if state.active_tab == TuiTab::Media => {
            let _ = http.call_rpc("media.scanDisk", json!({})).await;
            state.set_toast("Escaneo de disco completado");
        }
        KeyCode::Char('o') if state.active_tab == TuiTab::Media => {
            let _ = http.call_rpc("media.organize", json!({})).await;
            state.set_toast("Organización de biblioteca completada");
        }
        KeyCode::Enter if state.active_tab == TuiTab::Media => {
            if let Some(id) = selected_id(state.selected_media_item()) {
                match run_play(conn, "media", &id, None, false) {
                    Ok(()) => state.set_toast("Reproducción finalizada"),
                    Err(e) => state.set_toast(format!("{e}")),
                }
            }
        }
        KeyCode::Enter if state.active_tab == TuiTab::Search => {
            if let Some(item) = state.search_results.get(state.selected_search) {
                if let (Some(name), Some(size), Some(hash)) = (
                    item.get("fileName").and_then(|v| v.as_str()),
                    item.get("fileSize").and_then(|v| v.as_u64()),
                    item.get("fileHash").and_then(|v| v.as_str()),
                ) {
                    let link = format!("ed2k://|file|{name}|{size}|{hash}|/");
                    match http
                        .call_rpc("downloads.addEd2kLink", json!({ "link": link }))
                        .await
                    {
                        Ok(_) => {
                            state.set_toast(format!("Añadido a descargas: {name}"));
                            refresh_fast_metrics(http, state).await;
                        }
                        Err(e) => state.set_toast(format!("Error al añadir: {e}")),
                    }
                }
            }
        }
        KeyCode::Char('k') if state.active_tab == TuiTab::Network => {
            let _ = http.call_rpc("network.disconnectAll", json!({})).await;
            state.set_toast("Kill-switch activado");
            refresh_all(http, state).await;
        }
        KeyCode::Char('e') if state.active_tab == TuiTab::Network => {
            let _ = http.call_rpc("network.enable", json!({})).await;
            state.set_toast("Red habilitada");
            refresh_all(http, state).await;
        }
        _ => {}
    }
}

/// Ejecuta una búsqueda en Kad DHT y dispara búsqueda en servidores eD2K desde la TUI.
async fn run_tui_search(http: &DaemonHttpClient, state: &mut TuiState, query: &str) {
    state.last_search_query = query.to_string();
    state.search_results.clear();
    state.selected_search = 0;

    if let Ok(kad_res) = http
        .call_rpc("kad.searchKeywords", json!({ "term": query }))
        .await
    {
        if let Some(arr) = kad_res.get("results").and_then(|v| v.as_array()) {
            for item in arr {
                state.push_search_result(item, "kad");
            }
        }
    }
    let _ = http
        .call_rpc("servers.search", json!({ "term": query }))
        .await;
    state.clamp_selections();
    state.set_toast(format!(
        "Búsqueda «{query}»: {} resultados iniciales en Kad",
        state.search_results.len()
    ));
}

/// Descarga en segundo plano el póster de la película/serie seleccionada reutilizando el cliente HTTP.
fn maybe_spawn_poster_fetch(
    state: &mut TuiState,
    poster_http: Option<&reqwest::Client>,
    tx: &mpsc::Sender<(String, DynamicImage)>,
) {
    let Some(client) = poster_http.cloned() else {
        return;
    };
    if state.active_tab != TuiTab::Media || state.picker.is_none() {
        return;
    }
    let Some(url) = state.selected_poster_url() else {
        return;
    };
    if state.poster_cache.contains_key(&url)
        || state.loading_poster_url.as_deref() == Some(url.as_str())
    {
        return;
    }

    state.loading_poster_url = Some(url.clone());
    let sender = tx.clone();
    tokio::spawn(async move {
        if let Ok(resp) = client.get(&url).send().await {
            if let Ok(bytes) = resp.bytes().await {
                if let Ok(img) = image::load_from_memory(&bytes) {
                    let _ = sender.send((url, img)).await;
                }
            }
        }
    });
}

/// Extrae un array JSON desde una clave conocida o directamente desde la raíz.
fn extract_array(v: &Value, key: &str) -> Vec<Value> {
    v.get(key)
        .and_then(|x| x.as_array())
        .or_else(|| v.as_array())
        .cloned()
        .unwrap_or_default()
}

/// Extrae las líneas de registro formateadas para la vista `Logs`.
fn extract_log_lines(v: &Value) -> Vec<String> {
    let arr = v
        .get("lines")
        .and_then(|x| x.as_array())
        .or_else(|| v.get("logs").and_then(|x| x.as_array()))
        .or_else(|| v.as_array());
    let Some(items) = arr else {
        return Vec::new();
    };
    items
        .iter()
        .map(|entry| {
            if let Some(s) = entry.as_str() {
                s.to_string()
            } else {
                let ts = entry
                    .get("timestamp")
                    .and_then(|x| x.as_str())
                    .unwrap_or("");
                let lvl = entry
                    .get("level")
                    .and_then(|x| x.as_str())
                    .unwrap_or("INFO");
                let msg = entry.get("message").and_then(|x| x.as_str()).unwrap_or("");
                format!("{ts} [{lvl}] {msg}")
            }
        })
        .collect()
}

/// Extrae el campo `id` de un objeto JSON seleccionado.
fn selected_id(item: Option<&Value>) -> Option<String> {
    item.and_then(|v| v.get("id"))
        .and_then(|v| v.as_str())
        .map(String::from)
}
