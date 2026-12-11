// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Estado reactivo de la interfaz TUI (`mule-cli ui`).

use image::DynamicImage;
use ratatui_image::picker::Picker;
use ratatui_image::protocol::StatefulProtocol;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

/// Número máximo de muestras almacenadas para las gráficas de ancho de banda (`Sparkline`).
pub const BANDWIDTH_HISTORY_CAP: usize = 60;

/// Duración de visibilidad de las notificaciones emergentes (*toasts*) en el pie de la TUI.
const TOAST_TTL: Duration = Duration::from_secs(4);

/// Número máximo de carátulas cacheadas en memoria para contener el uso de RAM en Raspberry Pi.
const MAX_POSTER_CACHE_ENTRIES: usize = 24;

/// Pestañas principales del Cockpit TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuiTab {
    /// Resumen global, gráficas en vivo y almacenamiento
    Dashboard,
    /// Cola de descargas y mapa de partes
    Downloads,
    /// Biblioteca multimedia (Radarr/Sonarr) con pósters incrustados
    Media,
    /// Búsqueda en vivo en Kad DHT y servidores eD2K
    Search,
    /// Servidores eD2K, Kad DHT y política de red
    Network,
    /// Visor de registro en tiempo real
    Logs,
}

impl TuiTab {
    /// Todas las pestañas en orden de navegación.
    pub const ALL: [Self; 6] = [
        Self::Dashboard,
        Self::Downloads,
        Self::Media,
        Self::Search,
        Self::Network,
        Self::Logs,
    ];

    /// Etiquetas visibles en la barra de pestañas en el mismo orden que `ALL`.
    const LABELS: [&'static str; 6] = [
        "1:Panel",
        "2:Descargas",
        "3:Biblioteca",
        "4:Buscar",
        "5:Red/P2P",
        "6:Registros",
    ];

    /// Etiqueta visible en la barra de pestañas.
    pub fn label(self) -> &'static str {
        Self::LABELS[self.index()]
    }

    /// Índice numérico base 0 de la pestaña.
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }

    /// Avanza cíclicamente a la siguiente pestaña.
    pub fn next(self) -> Self {
        let next_idx = (self.index() + 1) % Self::ALL.len();
        Self::ALL[next_idx]
    }

    /// Retrocede cíclicamente a la pestaña anterior.
    pub fn prev(self) -> Self {
        let len = Self::ALL.len();
        let prev_idx = (self.index() + len - 1) % len;
        Self::ALL[prev_idx]
    }
}

/// Modo de entrada de teclado en la TUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputMode {
    /// Navegación normal por atajos y flechas
    Normal,
    /// Diálogo modal para añadir un enlace `ed2k://` o `magnet:`
    AddLink(String),
    /// Diálogo modal para lanzar una búsqueda P2P en Kad/servidores
    SearchQuery(String),
}

/// Estado completo renderizado por `tui::render`.
pub struct TuiState {
    /// Pestaña actualmente seleccionada
    pub active_tab: TuiTab,
    /// Modo de entrada activo
    pub input_mode: InputMode,
    /// Última respuesta de `system.status`
    pub system_status: Value,
    /// Lista de descargas actual
    pub downloads: Vec<Value>,
    /// Índice seleccionado en la tabla de descargas
    pub selected_download: usize,
    /// Elementos de la biblioteca multimedia
    pub media_items: Vec<Value>,
    /// Índice seleccionado en la biblioteca multimedia
    pub selected_media: usize,
    /// Lista de servidores eD2K
    pub servers: Vec<Value>,
    /// Último estado de Kad DHT
    pub kad_status: Value,
    /// Última política de red
    pub network_policy: Value,
    /// Últimas líneas de registro del demonio
    pub logs: Vec<String>,
    /// Resultados de búsqueda P2P en la pestaña `Buscar`
    pub search_results: Vec<Value>,
    /// Índice seleccionado en la tabla de resultados de búsqueda
    pub selected_search: usize,
    /// Última consulta de búsqueda ejecutada en la TUI
    pub last_search_query: String,
    /// Muestra la ventana flotante de ayuda (`?`)
    pub show_help: bool,
    /// Histórico de velocidad de descarga (KiB/s)
    pub dl_history: VecDeque<u64>,
    /// Histórico de velocidad de subida (KiB/s)
    pub ul_history: VecDeque<u64>,
    /// Velocidad total de descarga actual (bytes/s)
    pub current_dl_bps: u64,
    /// Velocidad total de subida actual (bytes/s)
    pub current_ul_bps: u64,
    /// Detector de protocolo gráfico del terminal (Kitty, Sixel, iTerm2 o Halfblocks)
    pub picker: Option<Picker>,
    /// Caché en memoria de pósters ya descargados por URL
    pub poster_cache: HashMap<String, DynamicImage>,
    /// Orden de inserción de URLs en caché para expulsar las más antiguas al superar el tope
    pub poster_order: VecDeque<String>,
    /// Estado de protocolo gráfico del póster actualmente visible
    pub poster_state: Option<StatefulProtocol>,
    /// URL del póster actualmente enlazado en `poster_state`
    pub active_poster_url: Option<String>,
    /// URL que se está descargando en segundo plano para evitar peticiones duplicadas
    pub loading_poster_url: Option<String>,
    /// Mensaje emergente temporal
    pub toast: Option<(String, Instant)>,
    /// Señal de salida limpia del bucle principal
    pub should_quit: bool,
}

impl Default for TuiState {
    fn default() -> Self {
        Self::new(None)
    }
}

impl TuiState {
    /// Inicializa el estado TUI con un detector gráfico opcional (`Picker`).
    pub fn new(picker: Option<Picker>) -> Self {
        let mut dl_history = VecDeque::with_capacity(BANDWIDTH_HISTORY_CAP);
        let mut ul_history = VecDeque::with_capacity(BANDWIDTH_HISTORY_CAP);
        for _ in 0..BANDWIDTH_HISTORY_CAP {
            dl_history.push_back(0);
            ul_history.push_back(0);
        }
        Self {
            active_tab: TuiTab::Dashboard,
            input_mode: InputMode::Normal,
            system_status: Value::Null,
            downloads: Vec::new(),
            selected_download: 0,
            media_items: Vec::new(),
            selected_media: 0,
            servers: Vec::new(),
            kad_status: Value::Null,
            network_policy: Value::Null,
            logs: Vec::new(),
            search_results: Vec::new(),
            selected_search: 0,
            last_search_query: String::new(),
            show_help: false,
            dl_history,
            ul_history,
            current_dl_bps: 0,
            current_ul_bps: 0,
            picker,
            poster_cache: HashMap::new(),
            poster_order: VecDeque::with_capacity(MAX_POSTER_CACHE_ENTRIES),
            poster_state: None,
            active_poster_url: None,
            loading_poster_url: None,
            toast: None,
            should_quit: false,
        }
    }

    /// Registra una nueva muestra de ancho de banda en KiB/s para los gráficos `Sparkline`.
    pub fn push_bandwidth(&mut self, dl_bps: u64, ul_bps: u64) {
        self.current_dl_bps = dl_bps;
        self.current_ul_bps = ul_bps;
        if self.dl_history.len() >= BANDWIDTH_HISTORY_CAP {
            self.dl_history.pop_front();
        }
        if self.ul_history.len() >= BANDWIDTH_HISTORY_CAP {
            self.ul_history.pop_front();
        }
        self.dl_history.push_back(dl_bps / 1024);
        self.ul_history.push_back(ul_bps / 1024);
    }

    /// Muestra una notificación temporal en la barra inferior.
    pub fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now() + TOAST_TTL));
    }

    /// Devuelve el mensaje emergente vigente o `None` si ya expiró.
    pub fn active_toast(&self) -> Option<&str> {
        self.toast.as_ref().and_then(|(msg, until)| {
            if Instant::now() < *until {
                Some(msg.as_str())
            } else {
                None
            }
        })
    }

    /// Devuelve el elemento de descarga actualmente seleccionado.
    pub fn selected_download_item(&self) -> Option<&Value> {
        self.downloads.get(self.selected_download)
    }

    /// Devuelve el elemento multimedia actualmente seleccionado.
    pub fn selected_media_item(&self) -> Option<&Value> {
        self.media_items.get(self.selected_media)
    }

    /// Avanza la selección en la lista activa.
    pub fn next_row(&mut self) {
        match self.active_tab {
            TuiTab::Downloads if !self.downloads.is_empty() => {
                self.selected_download = (self.selected_download + 1) % self.downloads.len();
            }
            TuiTab::Media if !self.media_items.is_empty() => {
                self.selected_media = (self.selected_media + 1) % self.media_items.len();
                self.sync_poster_from_cache();
            }
            TuiTab::Search if !self.search_results.is_empty() => {
                self.selected_search = (self.selected_search + 1) % self.search_results.len();
            }
            _ => {}
        }
    }

    /// Retrocede la selección en la lista activa.
    pub fn prev_row(&mut self) {
        match self.active_tab {
            TuiTab::Downloads if !self.downloads.is_empty() => {
                let len = self.downloads.len();
                self.selected_download = (self.selected_download + len - 1) % len;
            }
            TuiTab::Media if !self.media_items.is_empty() => {
                let len = self.media_items.len();
                self.selected_media = (self.selected_media + len - 1) % len;
                self.sync_poster_from_cache();
            }
            TuiTab::Search if !self.search_results.is_empty() => {
                let len = self.search_results.len();
                self.selected_search = (self.selected_search + len - 1) % len;
            }
            _ => {}
        }
    }

    /// Ajusta los índices tras recargar listas para evitar desbordamientos.
    pub fn clamp_selections(&mut self) {
        if self.downloads.is_empty() {
            self.selected_download = 0;
        } else if self.selected_download >= self.downloads.len() {
            self.selected_download = self.downloads.len() - 1;
        }
        if self.media_items.is_empty() {
            self.selected_media = 0;
        } else if self.selected_media >= self.media_items.len() {
            self.selected_media = self.media_items.len() - 1;
        }
        if self.search_results.is_empty() {
            self.selected_search = 0;
        } else if self.selected_search >= self.search_results.len() {
            self.selected_search = self.search_results.len() - 1;
        }
        self.sync_poster_from_cache();
    }

    /// Devuelve la URL del póster del elemento multimedia seleccionado si existe.
    pub fn selected_poster_url(&self) -> Option<String> {
        let item = self.selected_media_item()?;
        item.get("posterUrl")
            .or_else(|| item.get("posterPath"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
            .map(String::from)
    }

    /// Actualiza `poster_state` inmediatamente si la imagen ya está en `poster_cache`.
    pub fn sync_poster_from_cache(&mut self) {
        let Some(url) = self.selected_poster_url() else {
            self.active_poster_url = None;
            self.poster_state = None;
            return;
        };
        if self.active_poster_url.as_deref() == Some(url.as_str()) && self.poster_state.is_some() {
            return;
        }
        if let (Some(picker), Some(img)) = (&self.picker, self.poster_cache.get(&url)) {
            self.poster_state = Some(picker.new_resize_protocol(img.clone()));
            self.active_poster_url = Some(url);
        } else {
            self.poster_state = None;
            self.active_poster_url = None;
        }
    }

    /// Almacena una imagen descargada en la caché (acotada a `MAX_POSTER_CACHE_ENTRIES`) y la activa si sigue seleccionada.
    pub fn store_poster(&mut self, url: String, img: DynamicImage) {
        if self.loading_poster_url.as_deref() == Some(url.as_str()) {
            self.loading_poster_url = None;
        }
        if !self.poster_cache.contains_key(&url) {
            while self.poster_cache.len() >= MAX_POSTER_CACHE_ENTRIES {
                if let Some(oldest) = self.poster_order.pop_front() {
                    self.poster_cache.remove(&oldest);
                } else {
                    break;
                }
            }
            self.poster_order.push_back(url.clone());
        }
        self.poster_cache.insert(url, img);
        self.sync_poster_from_cache();
    }

    /// Añade un resultado de búsqueda P2P evitando duplicados por `fileHash`.
    pub fn push_search_result(&mut self, item: &Value, network: &str) {
        let Some(hash) = item.get("fileHash").and_then(|v| v.as_str()) else {
            return;
        };
        let lower = hash.to_lowercase();
        let exists = self.search_results.iter().any(|existing| {
            existing
                .get("fileHash")
                .and_then(|v| v.as_str())
                .is_some_and(|h| h.to_lowercase() == lower)
        });
        if exists {
            return;
        }
        let mut obj = item.clone();
        obj["network"] = serde_json::json!(network);
        self.search_results.push(obj);
    }
}
