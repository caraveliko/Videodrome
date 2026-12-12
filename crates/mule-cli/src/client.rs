// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Cliente HTTP/WebSocket compartido para comunicarse con `mule-daemon`.

use futures_util::{SinkExt, StreamExt};
use mule_daemon::DaemonSession;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;
use thiserror::Error;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

/// URL base por defecto del plano de control HTTP del demonio.
pub const DEFAULT_DAEMON_URL: &str = "http://127.0.0.1:4660";

/// Versión del protocolo JSON-RPC negociada en `system.hello`.
const RPC_PROTOCOL_VERSION: u32 = 1;

/// Tiempo máximo de espera para consultas JSON-RPC sobre HTTP.
const HTTP_RPC_TIMEOUT: Duration = Duration::from_secs(15);

/// Tiempo máximo de espera para sondeos ligeros de salud (`/health`).
const HEALTH_CHECK_TIMEOUT: Duration = Duration::from_secs(2);

/// Nombre del archivo donde se almacenan los perfiles remotos de `mule-cli`.
const PROFILES_FILENAME: &str = "cli_profiles.json";

/// Permisos restrictivos en Unix para el archivo de perfiles (puede incluir tokens).
#[cfg(unix)]
const PROFILES_FILE_MODE: u32 = 0o600;

/// Errores tipados del cliente de consola frente a `mule-daemon`.
#[derive(Debug, Error)]
pub enum CliClientError {
    /// Error de transporte HTTP.
    #[error("Error de red HTTP: {0}")]
    Http(#[from] reqwest::Error),

    /// Error de transporte WebSocket.
    #[error("Error de conexión WebSocket: {0}")]
    WebSocket(#[from] tokio_tungstenite::tungstenite::Error),

    /// Error de serialización o deserialización JSON.
    #[error("Error JSON: {0}")]
    Json(#[from] serde_json::Error),

    /// Error de entrada/salida al leer o escribir perfiles o archivos locales.
    #[error("Error de E/S: {0}")]
    Io(#[from] std::io::Error),

    /// Respuesta HTTP no satisfactoria del servidor.
    #[error("El servidor devolvió HTTP {status}: {body}")]
    HttpStatus {
        /// Código de estado HTTP devuelto por el demonio.
        status: reqwest::StatusCode,
        /// Cuerpo textual de la respuesta.
        body: String,
    },

    /// Error devuelto por el protocolo JSON-RPC del demonio.
    #[error("Error RPC ({code}): {message}")]
    Rpc {
        /// Código de error JSON-RPC.
        code: i64,
        /// Mensaje descriptivo devuelto por el servidor.
        message: String,
    },

    /// El perfil solicitado no existe en `cli_profiles.json`.
    #[error("El perfil «{0}» no existe en la configuración local")]
    ProfileNotFound(String),

    /// La URL base indicada no tiene un esquema válido (`http://` o `https://`).
    #[error("URL del demonio no válida: «{0}»")]
    InvalidUrl(String),

    /// La conexión WebSocket se cerró antes de completar la operación.
    #[error("La conexión WebSocket con el demonio se cerró inesperadamente")]
    WsClosed,
}

/// Perfil de conexión guardado para acceder a demonios locales o remotos (p. ej. Raspberry Pi).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CliProfile {
    /// URL base HTTP del demonio (ej. `http://192.168.1.50:4660`).
    pub url: String,
    /// Token Bearer opcional asociado a este perfil.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

/// Almacén serializado de perfiles en `<data_dir>/cli_profiles.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProfileStore {
    /// Mapa ordenado por nombre de perfil.
    #[serde(default)]
    pub profiles: BTreeMap<String, CliProfile>,
}

impl ProfileStore {
    /// Ruta del archivo de perfiles dentro del directorio de datos.
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join(PROFILES_FILENAME)
    }

    /// Carga los perfiles desde disco (devuelve un almacén vacío si el archivo aún no existe).
    pub fn load(data_dir: &Path) -> Result<Self, CliClientError> {
        let path = Self::path(data_dir);
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = std::fs::read_to_string(&path)?;
        let store: Self = serde_json::from_str(&content)?;
        Ok(store)
    }

    /// Persiste los perfiles en disco creando el directorio padre si es necesario.
    pub fn save(&self, data_dir: &Path) -> Result<(), CliClientError> {
        std::fs::create_dir_all(data_dir)?;
        let path = Self::path(data_dir);
        let serialized = serde_json::to_string_pretty(self)?;
        std::fs::write(&path, serialized)?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(PROFILES_FILE_MODE);
            std::fs::set_permissions(&path, perms)?;
        }

        Ok(())
    }
}

/// Opciones de conexión resueltas para operar contra `mule-daemon`.
#[derive(Debug, Clone)]
pub struct ConnectionConfig {
    /// URL base normalizada sin barra final.
    pub base_url: String,
    /// Token Bearer resuelto, si está disponible.
    pub token: Option<String>,
}

/// Resuelve el token de autenticación por prioridad: `--token`, `MULE_AUTH_TOKEN`, perfil o `auth.token`.
pub fn resolve_token(explicit_token: Option<&str>, data_dir: &Path) -> Option<String> {
    if let Some(tok) = explicit_token.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(tok.to_string());
    }
    if let Ok(env_tok) = std::env::var("MULE_AUTH_TOKEN") {
        let trimmed = env_tok.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    DaemonSession::read_token(data_dir)
}

/// Resuelve la URL base y el token combinando flags CLI, variables de entorno, perfil y `auth.token`.
pub fn resolve_connection(
    explicit_url: Option<&str>,
    explicit_token: Option<&str>,
    profile_name: Option<&str>,
    data_dir: &Path,
) -> Result<ConnectionConfig, CliClientError> {
    let env_profile = std::env::var("MULE_PROFILE").ok();
    let active_profile = profile_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            env_profile
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });

    let loaded_profile = if let Some(name) = active_profile {
        let store = ProfileStore::load(data_dir)?;
        let prof = store
            .profiles
            .get(name)
            .cloned()
            .ok_or_else(|| CliClientError::ProfileNotFound(name.to_string()))?;
        Some(prof)
    } else {
        None
    };

    let env_url = std::env::var("MULE_URL").ok();
    let raw_url = explicit_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| env_url.as_deref().map(str::trim).filter(|s| !s.is_empty()))
        .or_else(|| loaded_profile.as_ref().map(|p| p.url.trim()))
        .unwrap_or(DEFAULT_DAEMON_URL);

    let base_url = raw_url.trim_end_matches('/').to_string();
    if !base_url.starts_with("http://") && !base_url.starts_with("https://") {
        return Err(CliClientError::InvalidUrl(raw_url.to_string()));
    }

    let profile_token = loaded_profile.as_ref().and_then(|p| p.token.as_deref());
    let token = explicit_token
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            std::env::var("MULE_AUTH_TOKEN")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            profile_token
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .or_else(|| DaemonSession::read_token(data_dir));

    Ok(ConnectionConfig { base_url, token })
}

/// Ejecuta un futuro asíncrono en un runtime Tokio ligero de hilo único.
pub fn run_async<F, T, E>(future: F) -> Result<T, Box<dyn std::error::Error>>
where
    F: Future<Output = Result<T, E>>,
    E: Into<Box<dyn std::error::Error>>,
{
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(future).map_err(Into::into)
}

/// Cliente HTTP ligero para llamadas JSON-RPC y endpoints REST de `mule-daemon`.
#[derive(Debug, Clone)]
pub struct DaemonHttpClient {
    base_url: String,
    token: Option<String>,
    http: reqwest::Client,
}

impl DaemonHttpClient {
    /// Construye un cliente HTTP sin proxy (aislado para loopback y LAN).
    pub fn new(base_url: impl Into<String>, token: Option<String>) -> Result<Self, CliClientError> {
        let base_url = base_url.into().trim_end_matches('/').to_string();
        if !base_url.starts_with("http://") && !base_url.starts_with("https://") {
            return Err(CliClientError::InvalidUrl(base_url));
        }
        let http = reqwest::Client::builder()
            .timeout(HTTP_RPC_TIMEOUT)
            .no_proxy()
            .build()?;
        Ok(Self {
            base_url,
            token,
            http,
        })
    }

    /// Devuelve la URL base configurada.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Devuelve el token Bearer configurado, si existe.
    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    /// Ejecuta una llamada JSON-RPC 2.0 sobre `POST /api/rpc`.
    pub async fn call_rpc(&self, method: &str, params: Value) -> Result<Value, CliClientError> {
        let url = format!("{}/api/rpc", self.base_url);
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": method,
            "params": params,
        });

        let mut req = self
            .http
            .post(&url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(&body)?);
        if let Some(tok) = &self.token {
            req = req.header(reqwest::header::AUTHORIZATION, format!("Bearer {tok}"));
        }

        let resp = req.send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(CliClientError::HttpStatus { status, body: text });
        }

        let parsed: Value = serde_json::from_str(&text)?;
        extract_rpc_result(&parsed)
    }

    /// Consulta `GET /health` devolviendo el JSON de salud si el demonio responde con éxito.
    pub async fn health(&self) -> Result<Value, CliClientError> {
        let client = reqwest::Client::builder()
            .timeout(HEALTH_CHECK_TIMEOUT)
            .no_proxy()
            .build()?;
        let url = format!("{}/health", self.base_url);
        let resp = client.get(&url).send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(CliClientError::HttpStatus { status, body: text });
        }
        let val: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        Ok(val)
    }

    /// Envía una carga binaria por `POST` con cabeceras personalizadas y tiempo de espera propio.
    pub async fn post_binary(
        &self,
        route: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
        timeout: Duration,
    ) -> Result<(reqwest::StatusCode, String), CliClientError> {
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .no_proxy()
            .build()?;
        let url = format!("{}{}", self.base_url, route);
        let mut req = client
            .post(&url)
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(body);
        for (name, val) in headers {
            req = req.header(*name, *val);
        }
        if let Some(tok) = &self.token {
            req = req.header(reqwest::header::AUTHORIZATION, format!("Bearer {tok}"));
        }
        let resp = req.send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        Ok((status, text))
    }

    /// Convierte la URL HTTP base en la URL WebSocket `/rpc` correspondiente.
    pub fn ws_url(&self) -> Result<String, CliClientError> {
        if let Some(rest) = self.base_url.strip_prefix("http://") {
            return Ok(format!("ws://{rest}/rpc"));
        }
        if let Some(rest) = self.base_url.strip_prefix("https://") {
            return Ok(format!("wss://{rest}/rpc"));
        }
        Err(CliClientError::InvalidUrl(self.base_url.clone()))
    }
}

/// Cliente WebSocket interactivo para llamadas RPC y suscripción a eventos en tiempo real.
pub struct DaemonWsClient {
    stream: WebSocketStream<MaybeTlsStream<TcpStream>>,
    next_id: u64,
}

impl DaemonWsClient {
    /// Abre una conexión WebSocket contra `/rpc` y negocia `system.hello`.
    pub async fn connect(base_url: &str, token: Option<&str>) -> Result<Self, CliClientError> {
        let http_helper = DaemonHttpClient::new(base_url, token.map(str::to_string))?;
        let ws_url = http_helper.ws_url()?;
        let (stream, _) = tokio_tungstenite::connect_async(&ws_url).await?;
        let mut client = Self { stream, next_id: 1 };

        let hello_params = json!({
            "protocolVersion": RPC_PROTOCOL_VERSION,
            "token": token.unwrap_or(""),
            "client": "mule-cli",
        });
        client.call_rpc("system.hello", hello_params).await?;
        Ok(client)
    }

    /// Envía una petición JSON-RPC por WebSocket y espera su respuesta (descartando notificaciones intermedias).
    pub async fn call_rpc(&mut self, method: &str, params: Value) -> Result<Value, CliClientError> {
        let req_id = self.next_id;
        self.next_id += 1;

        let payload = json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "method": method,
            "params": params,
        });
        self.stream
            .send(Message::Text(payload.to_string().into()))
            .await?;

        while let Some(msg_res) = self.stream.next().await {
            let msg = msg_res?;
            if let Message::Text(text) = msg {
                let parsed: Value = serde_json::from_str(&text)?;
                if parsed.get("id").and_then(|v| v.as_u64()) == Some(req_id) {
                    return extract_rpc_result(&parsed);
                }
            } else if matches!(msg, Message::Close(_)) {
                return Err(CliClientError::WsClosed);
            }
        }
        Err(CliClientError::WsClosed)
    }

    /// Suscribe la sesión WebSocket a una lista de temas de eventos del daemon.
    pub async fn subscribe_events(&mut self, topics: &[&str]) -> Result<Value, CliClientError> {
        self.call_rpc("events.subscribe", json!({ "topics": topics }))
            .await
    }

    /// Espera la siguiente notificación o evento JSON enviado por el demonio.
    pub async fn next_event(&mut self) -> Result<Option<Value>, CliClientError> {
        while let Some(msg_res) = self.stream.next().await {
            let msg = msg_res?;
            match msg {
                Message::Text(text) => {
                    let parsed: Value = serde_json::from_str(&text)?;
                    return Ok(Some(parsed));
                }
                Message::Close(_) => return Ok(None),
                _ => {}
            }
        }
        Ok(None)
    }
}

/// Extrae `result` o convierte `error` en `CliClientError::Rpc`.
fn extract_rpc_result(parsed: &Value) -> Result<Value, CliClientError> {
    if let Some(err) = parsed.get("error").filter(|v| !v.is_null()) {
        let code = err.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
        let message = err
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Error RPC desconocido")
            .to_string();
        return Err(CliClientError::Rpc { code, message });
    }
    Ok(parsed.get("result").cloned().unwrap_or(Value::Null))
}
