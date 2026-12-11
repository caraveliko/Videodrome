// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Subcomando `mule-cli network` (`net`) para política de red, límites, filtro IP y UPnP.

use crate::client::{run_async, ConnectionConfig, DaemonHttpClient};
use crate::output::{emit_result, simple_rpc};
use clap::Subcommand;
use serde_json::json;

/// Acciones disponibles bajo `mule-cli network`.
#[derive(Debug, Clone, Subcommand)]
pub enum NetworkAction {
    /// Muestra la política de red activa y su estado
    Policy,
    /// Cambia el perfil de red (`loopback-only`, `public-ed2k-kad-preview`, etc.)
    SetProfile {
        /// Nombre del perfil de red
        profile: String,
    },
    /// Activa el tráfico de red (desactiva el interruptor de corte)
    Enable,
    /// Activa el interruptor de corte (*kill switch*): desconecta todas las sesiones P2P
    KillSwitch,
    /// Consulta el registro de auditoría de red
    AuditLog,
    /// Muestra los límites actuales de velocidad y tasas
    Limits,
    /// Ajusta los límites de descarga y subida en KiB/s (`0` = ilimitado)
    SetLimits {
        /// Límite de descarga en KiB/s
        #[arg(long)]
        down_kbs: Option<u64>,
        /// Límite de subida en KiB/s
        #[arg(long)]
        up_kbs: Option<u64>,
    },
    /// Muestra el estado del filtro IP (`ipfilter.dat`)
    FilterStatus,
    /// Activa o desactiva el filtro IP
    FilterEnable {
        /// `true` para activar, `false` para desactivar
        enabled: bool,
    },
    /// Importa un archivo `ipfilter.dat`
    FilterImport {
        /// Ruta al archivo `ipfilter.dat`
        path: String,
    },
    /// Limpia las reglas del filtro IP
    FilterClear,
    /// Muestra el estado de UPnP / mapeo de puertos
    UpnpStatus,
    /// Mapea los puertos eD2K/Kad mediante UPnP
    UpnpMap,
    /// Elimina los mapeos UPnP
    UpnpUnmap,
}

/// Ejecuta de forma síncrona el subcomando `network`.
pub fn run_network(
    conn: &ConnectionConfig,
    action: NetworkAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    run_async(execute_network(conn, action, json_mode))
}

/// Ejecuta de forma asíncrona la acción solicitada de `network`.
pub async fn execute_network(
    conn: &ConnectionConfig,
    action: NetworkAction,
    json_mode: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let client = DaemonHttpClient::new(&conn.base_url, conn.token.clone())?;

    match action {
        NetworkAction::Policy => {
            let res = client.call_rpc("network.getPolicy", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        NetworkAction::SetProfile { profile } => {
            simple_rpc(
                &client,
                "network.setProfile",
                json!({ "profile": profile }),
                json_mode,
                "Perfil de red actualizado",
            )
            .await?;
        }
        NetworkAction::Enable => {
            simple_rpc(
                &client,
                "network.enable",
                json!({}),
                json_mode,
                "Red habilitada",
            )
            .await?;
        }
        NetworkAction::KillSwitch => {
            simple_rpc(
                &client,
                "network.disconnectAll",
                json!({}),
                json_mode,
                "Interruptor de corte activado (todas las conexiones cerradas)",
            )
            .await?;
        }
        NetworkAction::AuditLog => {
            let res = client.call_rpc("network.getAuditLog", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        NetworkAction::Limits => {
            let res = client.call_rpc("limits.get", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        NetworkAction::SetLimits { down_kbs, up_kbs } => {
            let mut params = json!({});
            if let Some(d) = down_kbs {
                params["downloadLimit"] = json!(d);
            }
            if let Some(u) = up_kbs {
                params["uploadLimit"] = json!(u);
            }
            simple_rpc(
                &client,
                "limits.set",
                params,
                json_mode,
                "Límites de velocidad actualizados",
            )
            .await?;
        }
        NetworkAction::FilterStatus => {
            let res = client.call_rpc("filter.getStatus", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        NetworkAction::FilterEnable { enabled } => {
            simple_rpc(
                &client,
                "filter.setEnabled",
                json!({ "enabled": enabled }),
                json_mode,
                "Estado del filtro IP actualizado",
            )
            .await?;
        }
        NetworkAction::FilterImport { path } => {
            simple_rpc(
                &client,
                "filter.importFile",
                json!({ "filePath": path }),
                json_mode,
                "Filtro IP importado",
            )
            .await?;
        }
        NetworkAction::FilterClear => {
            simple_rpc(
                &client,
                "filter.clear",
                json!({}),
                json_mode,
                "Filtro IP vaciado",
            )
            .await?;
        }
        NetworkAction::UpnpStatus => {
            let res = client.call_rpc("upnp.status", json!({})).await?;
            emit_result(&res, json_mode, |v| {
                println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
            })?;
        }
        NetworkAction::UpnpMap => {
            simple_rpc(
                &client,
                "upnp.mapPorts",
                json!({}),
                json_mode,
                "Puertos mapeados por UPnP",
            )
            .await?;
        }
        NetworkAction::UpnpUnmap => {
            simple_rpc(
                &client,
                "upnp.unmapPorts",
                json!({}),
                json_mode,
                "Mapeos UPnP eliminados",
            )
            .await?;
        }
    }

    Ok(())
}
