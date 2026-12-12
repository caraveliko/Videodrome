// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Renderizado visual TrueColor del Cockpit TUI (`ratatui` + `ratatui-image`).

use crate::output::{format_bytes, format_eta, format_speed, progress_bar, truncate};
use crate::tui::state::{InputMode, TuiState, TuiTab};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Clear, Gauge, List, ListItem, Paragraph, Row, Sparkline, Table, Tabs, Wrap,
};
use ratatui::Frame;
use ratatui_image::StatefulImage;
use serde_json::Value;

/// Altura fija de la cabecera (estado + pestañas).
const HEADER_HEIGHT: u16 = 3;

/// Altura fija del pie de página (atajos + toast).
const FOOTER_HEIGHT: u16 = 2;

/// Número máximo de bloques mostrados en el mapa de partes eD2K.
const PART_MAP_BLOCKS: usize = 48;

/// Renderiza un fotograma completo de la TUI.
pub fn draw_ui(f: &mut Frame, state: &mut TuiState) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(HEADER_HEIGHT),
            Constraint::Min(8),
            Constraint::Length(FOOTER_HEIGHT),
        ])
        .split(f.area());

    draw_header(f, chunks[0], state);

    match state.active_tab {
        TuiTab::Dashboard => draw_dashboard(f, chunks[1], state),
        TuiTab::Downloads => draw_downloads(f, chunks[1], state),
        TuiTab::Media => draw_media(f, chunks[1], state),
        TuiTab::Search => draw_search(f, chunks[1], state),
        TuiTab::Network => draw_network(f, chunks[1], state),
        TuiTab::Logs => draw_logs(f, chunks[1], state),
    }

    draw_footer(f, chunks[2], state);

    match &state.input_mode {
        InputMode::Normal => {}
        InputMode::AddLink(buf) => draw_input_modal(
            f,
            " Añadir enlace ed2k:// o magnet: (Enter confirmar, Esc cancelar) ",
            buf,
        ),
        InputMode::SearchQuery(buf) => draw_input_modal(
            f,
            " Buscar en Kad DHT y servidores eD2K (Enter buscar, Esc cancelar) ",
            buf,
        ),
    }
    if state.show_help {
        draw_help_modal(f);
    }
}

/// Dibuja la cabecera superior con estado de conexión, velocidades y pestañas.
fn draw_header(f: &mut Frame, area: Rect, state: &TuiState) {
    let ver = state
        .system_status
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("—");
    let net_state = state
        .system_status
        .get("networkState")
        .and_then(|v| v.as_str())
        .unwrap_or("desconectado");

    let title = Line::from(vec![
        Span::styled(
            format!(" VIDEODROME v{ver} "),
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled(
            format!("↓ {}", format_speed(state.current_dl_bps)),
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled(
            format!("↑ {}", format_speed(state.current_ul_bps)),
            Style::default()
                .fg(Color::Magenta)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(format!("  [{net_state}]")),
    ]);

    let tab_titles: Vec<Line> = TuiTab::ALL.iter().map(|t| Line::from(t.label())).collect();
    let tabs = Tabs::new(tab_titles)
        .block(Block::default().borders(Borders::ALL).title(title))
        .select(state.active_tab.index())
        .style(Style::default().fg(Color::Gray))
        .highlight_style(
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
        );

    f.render_widget(tabs, area);
}

/// Dibuja el panel principal con gráficas `Sparkline`, almacenamiento y resumen.
fn draw_dashboard(f: &mut Frame, area: Rect, state: &TuiState) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(7),
            Constraint::Length(4),
            Constraint::Min(6),
        ])
        .split(area);

    let graphs = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(rows[0]);

    let dl_data: Vec<u64> = state.dl_history.iter().copied().collect();
    let dl_spark = Sparkline::default()
        .block(Block::default().borders(Borders::ALL).title(format!(
            " Descarga ({}) ",
            format_speed(state.current_dl_bps)
        )))
        .data(&dl_data)
        .style(Style::default().fg(Color::Green));
    f.render_widget(dl_spark, graphs[0]);

    let ul_data: Vec<u64> = state.ul_history.iter().copied().collect();
    let ul_spark = Sparkline::default()
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" Subida ({}) ", format_speed(state.current_ul_bps))),
        )
        .data(&ul_data)
        .style(Style::default().fg(Color::Magenta));
    f.render_widget(ul_spark, graphs[1]);

    // Barra de almacenamiento en disco
    let (used_pct, disk_label) = compute_storage_gauge(&state.system_status);
    let gauge = Gauge::default()
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Almacenamiento "),
        )
        .gauge_style(Style::default().fg(Color::Cyan).bg(Color::DarkGray))
        .percent(used_pct)
        .label(disk_label);
    f.render_widget(gauge, rows[1]);

    // Mitad inferior: descargas activas + últimos logs
    let bottom = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .split(rows[2]);

    let dl_items: Vec<ListItem> = state
        .downloads
        .iter()
        .take(10)
        .map(|d| {
            let name = d
                .get("fileName")
                .or_else(|| d.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("—");
            let pct = download_percent(d);
            let bar = progress_bar(pct, 10);
            ListItem::new(format!("{bar} {pct:>5.1}%  {}", truncate(name, 34)))
        })
        .collect();
    let dl_list = List::new(dl_items).block(
        Block::default()
            .borders(Borders::ALL)
            .title(format!(" Descargas ({}) ", state.downloads.len())),
    );
    f.render_widget(dl_list, bottom[0]);

    let log_items: Vec<ListItem> = state
        .logs
        .iter()
        .rev()
        .take(10)
        .rev()
        .map(|l| ListItem::new(l.as_str()))
        .collect();
    let log_list =
        List::new(log_items).block(Block::default().borders(Borders::ALL).title(" Actividad "));
    f.render_widget(log_list, bottom[1]);
}

/// Dibuja la pestaña de descargas con tabla interactiva y mapa visual de partes eD2K.
fn draw_downloads(f: &mut Frame, area: Rect, state: &TuiState) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(8), Constraint::Length(6)])
        .split(area);

    let header = Row::new([
        "ID", "Archivo", "Progreso", "%", "Tamaño", "Vel.", "ETA", "Estado",
    ])
    .style(
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    );

    let rows: Vec<Row> = state
        .downloads
        .iter()
        .enumerate()
        .map(|(idx, d)| {
            let id = d.get("id").and_then(|v| v.as_str()).unwrap_or("—");
            let name = d
                .get("fileName")
                .or_else(|| d.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("—");
            let pct = download_percent(d);
            let total = d.get("totalBytes").and_then(|v| v.as_u64()).unwrap_or(0);
            let speed = d
                .get("downloadSpeedBytesPerSec")
                .or_else(|| d.get("speedBytesPerSec"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let eta = d.get("etaSeconds").and_then(|v| v.as_u64());
            let st = d
                .get("state")
                .or_else(|| d.get("status"))
                .and_then(|v| v.as_str())
                .unwrap_or("—");

            let style = if idx == state.selected_download {
                Style::default()
                    .bg(Color::DarkGray)
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };

            Row::new([
                truncate(id, 8),
                truncate(name, 34),
                progress_bar(pct, 10),
                format!("{pct:>5.1}%"),
                format_bytes(total),
                format_speed(speed),
                format_eta(eta),
                st.to_string(),
            ])
            .style(style)
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(9),
            Constraint::Min(22),
            Constraint::Length(11),
            Constraint::Length(7),
            Constraint::Length(10),
            Constraint::Length(10),
            Constraint::Length(7),
            Constraint::Length(12),
        ],
    )
    .header(header)
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(format!(" Cola de Descargas ({}) ", state.downloads.len())),
    );
    f.render_widget(table, chunks[0]);

    // Panel inferior: detalle y mapa visual de chunks
    let detail_lines = if let Some(d) = state.selected_download_item() {
        let name = d
            .get("fileName")
            .or_else(|| d.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("—");
        let pct = download_percent(d);
        let sources = d.get("sourcesCount").and_then(|v| v.as_u64()).unwrap_or(0);
        let map_line = render_part_map_line(pct);
        vec![
            Line::from(vec![
                Span::styled("Seleccionado: ", Style::default().fg(Color::Cyan)),
                Span::raw(format!("{name}  (fuentes: {sources})")),
            ]),
            map_line,
        ]
    } else {
        vec![Line::from(
            "Sin descargas seleccionadas. Pulsa `a` para añadir un enlace ed2k:// o magnet:.",
        )]
    };

    let detail = Paragraph::new(detail_lines)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Mapa de Partes eD2K / Detalle "),
        )
        .wrap(Wrap { trim: true });
    f.render_widget(detail, chunks[1]);
}

/// Dibuja la pestaña de biblioteca multimedia con póster real incrustado mediante `ratatui-image`.
fn draw_media(f: &mut Frame, area: Rect, state: &mut TuiState) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
        .split(area);

    let header = Row::new(["Título", "Año", "Tipo", "Estado"]).style(
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    );
    let rows: Vec<Row> = state
        .media_items
        .iter()
        .enumerate()
        .map(|(idx, m)| {
            let title = m.get("title").and_then(|v| v.as_str()).unwrap_or("—");
            let year = m
                .get("year")
                .and_then(|v| v.as_u64())
                .map(|y| y.to_string())
                .unwrap_or_else(|| "—".to_string());
            let kind = m.get("mediaType").and_then(|v| v.as_str()).unwrap_or("—");
            let st = m.get("status").and_then(|v| v.as_str()).unwrap_or("—");
            let style = if idx == state.selected_media {
                Style::default()
                    .bg(Color::DarkGray)
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            Row::new([truncate(title, 34), year, kind.to_string(), st.to_string()]).style(style)
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Min(20),
            Constraint::Length(5),
            Constraint::Length(8),
            Constraint::Length(12),
        ],
    )
    .header(header)
    .block(Block::default().borders(Borders::ALL).title(format!(
        " Biblioteca Multimedia ({}) ",
        state.media_items.len()
    )));
    f.render_widget(table, cols[0]);

    // Panel derecho: imagen real del póster + metadatos
    let right = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(10), Constraint::Length(7)])
        .split(cols[1]);

    let poster_block = Block::default().borders(Borders::ALL).title(" Póster ");
    let poster_inner = poster_block.inner(right[0]);
    f.render_widget(poster_block, right[0]);

    if let Some(proto) = state.poster_state.as_mut() {
        let img_widget = StatefulImage::default();
        f.render_stateful_widget(img_widget, poster_inner, proto);
    } else {
        let placeholder = Paragraph::new("Sin póster disponible\n(o cargando imagen...)")
            .style(Style::default().fg(Color::DarkGray));
        f.render_widget(placeholder, poster_inner);
    }

    let info_text = if let Some(m) = state.selected_media_item() {
        let title = m.get("title").and_then(|v| v.as_str()).unwrap_or("—");
        let overview = m
            .get("overview")
            .and_then(|v| v.as_str())
            .unwrap_or("Sin sinopsis.");
        format!("{title}\n{overview}")
    } else {
        "Selecciona una película o serie.".to_string()
    };
    let info = Paragraph::new(info_text)
        .block(Block::default().borders(Borders::ALL).title(" Sinopsis "))
        .wrap(Wrap { trim: true });
    f.render_widget(info, right[1]);
}

/// Dibuja la pestaña de búsqueda P2P en Kad DHT y servidores eD2K.
fn draw_search(f: &mut Frame, area: Rect, state: &TuiState) {
    let header = Row::new(["Archivo", "Tamaño", "Fuentes", "Red"]).style(
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    );

    let rows: Vec<Row> = state
        .search_results
        .iter()
        .enumerate()
        .map(|(idx, item)| {
            let name = item.get("fileName").and_then(|v| v.as_str()).unwrap_or("—");
            let size = item.get("fileSize").and_then(|v| v.as_u64()).unwrap_or(0);
            let sources = item
                .get("sources")
                .or_else(|| item.get("availability"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let net = item.get("network").and_then(|v| v.as_str()).unwrap_or("—");
            let style = if idx == state.selected_search {
                Style::default()
                    .bg(Color::DarkGray)
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            Row::new([
                truncate(name, 48),
                format_bytes(size),
                sources.to_string(),
                net.to_string(),
            ])
            .style(style)
        })
        .collect();

    let title = if state.last_search_query.is_empty() {
        " Búsqueda P2P (pulsa / para buscar) ".to_string()
    } else {
        format!(
            " Búsqueda: «{}» ({} resultados) ",
            state.last_search_query,
            state.search_results.len()
        )
    };

    let table = Table::new(
        rows,
        [
            Constraint::Min(30),
            Constraint::Length(12),
            Constraint::Length(9),
            Constraint::Length(10),
        ],
    )
    .header(header)
    .block(Block::default().borders(Borders::ALL).title(title));
    f.render_widget(table, area);
}

/// Dibuja la pestaña de red (servidores eD2K, Kad DHT y política).
fn draw_network(f: &mut Frame, area: Rect, state: &TuiState) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(60), Constraint::Percentage(40)])
        .split(area);

    let srv_items: Vec<ListItem> = state
        .servers
        .iter()
        .map(|s| {
            let addr = s.get("address").and_then(|v| v.as_str()).unwrap_or("—");
            let name = s.get("name").and_then(|v| v.as_str()).unwrap_or("—");
            let users = s.get("users").and_then(|v| v.as_u64()).unwrap_or(0);
            ListItem::new(format!(
                "{addr:<22}  {:<24}  ({users} usr)",
                truncate(name, 24)
            ))
        })
        .collect();
    let srv_list = List::new(srv_items).block(
        Block::default()
            .borders(Borders::ALL)
            .title(format!(" Servidores eD2K ({}) ", state.servers.len())),
    );
    f.render_widget(srv_list, cols[0]);

    let kad_text = format!(
        "Kad DHT:\n{}\n\nPolítica de Red:\n{}",
        serde_json::to_string_pretty(&state.kad_status).unwrap_or_default(),
        serde_json::to_string_pretty(&state.network_policy).unwrap_or_default()
    );
    let kad_para = Paragraph::new(kad_text)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Kad DHT y Política "),
        )
        .wrap(Wrap { trim: true });
    f.render_widget(kad_para, cols[1]);
}

/// Dibuja la pestaña de registro en tiempo real.
fn draw_logs(f: &mut Frame, area: Rect, state: &TuiState) {
    let items: Vec<ListItem> = state
        .logs
        .iter()
        .map(|line| ListItem::new(line.as_str()))
        .collect();
    let list = List::new(items).block(
        Block::default()
            .borders(Borders::ALL)
            .title(format!(" Registros del Demonio ({}) ", state.logs.len())),
    );
    f.render_widget(list, area);
}

/// Dibuja la barra inferior con atajos contextuales o notificación temporal.
fn draw_footer(f: &mut Frame, area: Rect, state: &TuiState) {
    let text = if let Some(msg) = state.active_toast() {
        Line::from(Span::styled(
            format!(" >> {msg} "),
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ))
    } else {
        let ctx = match state.active_tab {
            TuiTab::Downloads => {
                "↑/↓ mover | p pausar | r reanudar | d borrar | a añadir | ? ayuda"
            }
            TuiTab::Media => {
                "↑/↓ mover | g auto-grab | s escanear | o organizar | Enter reproducir | ? ayuda"
            }
            TuiTab::Search => "/ buscar | ↑/↓ mover | Enter descargar resultado | ? ayuda",
            TuiTab::Network => "k kill-switch | e activar red | ? ayuda",
            _ => "1-6 pestañas | / buscar | Tab siguiente | R refrescar | ? ayuda",
        };
        Line::from(vec![
            Span::styled(" q ", Style::default().fg(Color::Black).bg(Color::Gray)),
            Span::raw(" salir  "),
            Span::styled(ctx, Style::default().fg(Color::Cyan)),
        ])
    };
    f.render_widget(Paragraph::new(text), area);
}

/// Dibuja un diálogo modal genérico de entrada de texto.
fn draw_input_modal(f: &mut Frame, title: &str, buf: &str) {
    let area = centered_rect(70, 5, f.area());
    f.render_widget(Clear, area);
    let modal = Paragraph::new(format!("{buf}_"))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(title)
                .border_style(Style::default().fg(Color::Cyan)),
        )
        .wrap(Wrap { trim: false });
    f.render_widget(modal, area);
}

/// Dibuja la ventana flotante de ayuda con todos los atajos del Cockpit TUI.
fn draw_help_modal(f: &mut Frame) {
    let area = centered_rect(72, 16, f.area());
    f.render_widget(Clear, area);
    let help = [
        "1-6 / Tab / Shift+Tab : Cambiar de pestaña (clic en cabecera también)",
        "↑ / ↓ o j / k         : Mover selección en listas (y rueda del ratón)",
        "/                     : Abrir búsqueda en vivo (Kad DHT + servidores eD2K)",
        "R                     : Refrescar todos los datos manualmente",
        "",
        "[Descargas]  p pausar | r reanudar | d eliminar | a añadir enlace",
        "[Biblioteca] g auto-grab | s escanear disco | o organizar | Enter reproducir",
        "[Buscar]     Enter añadir resultado seleccionado a descargas",
        "[Red/P2P]    k activar kill-switch | e reactivar tráfico de red",
        "",
        "? / Esc / q           : Cerrar ayuda o salir de la TUI",
    ]
    .join("\n");
    let modal = Paragraph::new(help)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Atajos de Teclado — Videodrome Cockpit ")
                .border_style(Style::default().fg(Color::Yellow)),
        )
        .wrap(Wrap { trim: true });
    f.render_widget(modal, area);
}

/// Calcula un rectángulo centrado de anchura porcentual y altura fija.
fn centered_rect(percent_x: u16, height: u16, r: Rect) -> Rect {
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Fill(1),
            Constraint::Length(height),
            Constraint::Fill(1),
        ])
        .split(r);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vert[1])[1]
}

/// Calcula el porcentaje completado de una descarga.
fn download_percent(d: &Value) -> f64 {
    if let Some(pct) = d.get("progressPercent").and_then(|v| v.as_f64()) {
        return pct.clamp(0.0, 100.0);
    }
    let total = d.get("totalBytes").and_then(|v| v.as_u64()).unwrap_or(0);
    let done = d
        .get("downloadedBytes")
        .or_else(|| d.get("completedBytes"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    if total > 0 {
        ((done as f64 / total as f64) * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// Calcula el porcentaje usado y etiqueta de disco a partir de `system.status`.
fn compute_storage_gauge(status: &Value) -> (u16, String) {
    let inc = status.get("storage").and_then(|s| s.get("incoming"));
    let total = inc
        .and_then(|i| i.get("totalBytes"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let free = inc
        .and_then(|i| i.get("freeBytes"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    if total == 0 {
        return (0, "Disco: sin datos".to_string());
    }
    let used = total.saturating_sub(free);
    let pct = ((used as f64 / total as f64) * 100.0).round() as u16;
    (
        pct.min(100),
        format!(
            "Libre: {} / Total: {} ({pct}% usado)",
            format_bytes(free),
            format_bytes(total)
        ),
    )
}

/// Genera una línea de bloques coloreados simulando el mapa de partes eD2K.
fn render_part_map_line(pct: f64) -> Line<'static> {
    let filled = ((pct / 100.0) * PART_MAP_BLOCKS as f64).round() as usize;
    let mut spans = vec![Span::raw("Partes: ")];
    for i in 0..PART_MAP_BLOCKS {
        if i < filled {
            spans.push(Span::styled("█", Style::default().fg(Color::Green)));
        } else if i == filled && pct > 0.0 && pct < 100.0 {
            spans.push(Span::styled("▓", Style::default().fg(Color::Yellow)));
        } else {
            spans.push(Span::styled("░", Style::default().fg(Color::DarkGray)));
        }
    }
    Line::from(spans)
}
