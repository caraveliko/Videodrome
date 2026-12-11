// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::{generate, Shell};
use std::io;
use std::path::PathBuf;

use mule_cli::client::{resolve_connection, ConnectionConfig};
use mule_cli::commands::{
    downloads, hash, identity, import_amule, kad, known_met, link, media, network, part_met,
    profile, rpc, search, servers, settings, shares, subtitles, system, update,
};
#[cfg(feature = "tui")]
use mule_cli::tui;

fn home_subdir(leaf: &str) -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(leaf)
}

#[derive(Parser)]
#[command(name = "mule-cli")]
#[command(
    about = "CLI de control, inspección y automatización para Videodrome (eMule-Rust)",
    long_about = None
)]
struct Cli {
    /// URL base HTTP del demonio en ejecución (o variable MULE_URL)
    #[arg(long, global = true)]
    url: Option<String>,

    /// Token Bearer de autenticación (si se omite, lee MULE_AUTH_TOKEN, perfil o auth.token)
    #[arg(long, global = true)]
    token: Option<String>,

    /// Directorio de datos del demonio donde residen `auth.token` y `cli_profiles.json`
    #[arg(long, global = true, default_value_os_t = home_subdir(".mule"))]
    data_dir: PathBuf,

    /// Perfil de conexión guardado (`mule-cli profile set ...`) o variable MULE_PROFILE
    #[arg(long, short = 'P', global = true)]
    profile: Option<String>,

    /// Emite la salida en formato JSON estructurado cuando sea aplicable
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Inspecciona y valida un enlace ed2k://
    InspectLink {
        /// La cadena URI ed2k://
        link: String,
    },
    /// Calcula hashes deterministas eD2K y AICH para un archivo local
    Hash {
        /// Ruta al archivo
        file: PathBuf,
    },
    /// Inspecciona un archivo .part.met de eMule
    InspectPartMet {
        /// Ruta al archivo .part.met
        file: PathBuf,
    },
    /// Inspecciona un archivo known.met de eMule (índice de archivos compartidos)
    InspectKnownMet {
        /// Ruta al archivo known.met
        file: PathBuf,
    },
    /// Genera un enlace de archivo ed2k:// a partir de un archivo local
    MakeLink {
        /// Ruta al archivo local
        file: PathBuf,
        /// Muestra información detallada junto al enlace
        #[arg(long, short)]
        detailed: bool,
    },
    /// Migra el estado de aMule / eMule (créditos, identidad, nodos y descargas activas)
    ImportAmule {
        /// Ruta al directorio de configuración de aMule
        #[arg(long, default_value_os_t = home_subdir(".aMule"))]
        amule_dir: PathBuf,

        /// Modo de simulación (simula la migración sin modificar el disco)
        #[arg(long)]
        dry_run: bool,

        /// Crear enlaces duros (hardlinks) para los archivos part en lugar de copiar para ahorrar espacio en disco
        #[arg(long)]
        link_parts: bool,
    },
    /// Consulta, comprueba, sube o revierte actualizaciones en un demonio Videodrome
    Update {
        #[command(subcommand)]
        action: update::UpdateAction,
    },
    /// Invoca directamente cualquier método JSON-RPC expuesto por `mule-daemon`
    Rpc {
        /// Nombre del método RPC (ej. `system.status`, `downloads.list`, `media.list`)
        method: String,
        /// Objeto JSON de parámetros opcional (por defecto `{}`)
        params: Option<String>,
        /// Usar WebSocket (`WS /rpc`) en lugar de HTTP (`POST /api/rpc`)
        #[arg(long)]
        ws: bool,
    },
    /// Gestiona perfiles de conexión locales y remotos (`cli_profiles.json`)
    Profile {
        #[command(subcommand)]
        action: profile::ProfileAction,
    },
    /// Diagnóstico, estado general, logs, mantenimiento y control del demonio
    #[command(visible_alias = "sys")]
    System {
        #[command(subcommand)]
        action: system::SystemAction,
    },
    /// Gestiona descargas eD2K y BitTorrent
    #[command(visible_alias = "dl")]
    Downloads {
        #[command(subcommand)]
        action: downloads::DownloadsAction,
    },
    /// Busca archivos en Kad DHT y servidores eD2K en vivo
    Search(search::SearchArgs),
    /// Gestiona la biblioteca multimedia (Radarr/Sonarr nativo)
    Media {
        #[command(subcommand)]
        action: media::MediaAction,
    },
    /// Busca, descarga y sincroniza subtítulos (OpenSubtitles / Bazarr nativo)
    #[command(visible_alias = "sub")]
    Subtitles {
        #[command(subcommand)]
        action: subtitles::SubtitlesAction,
    },
    /// Gestiona indexadores Torznab (Prowlarr/Jackett)
    #[command(visible_alias = "idx")]
    Indexer {
        #[command(subcommand)]
        action: subtitles::IndexerAction,
    },
    /// Gestiona servidores eD2K
    #[command(visible_alias = "srv")]
    Servers {
        #[command(subcommand)]
        action: servers::ServersAction,
    },
    /// Gestiona la red DHT Kademlia
    Kad {
        #[command(subcommand)]
        action: kad::KadAction,
    },
    /// Política de red, interruptor de corte, límites de velocidad, filtro IP y UPnP
    #[command(visible_alias = "net")]
    Network {
        #[command(subcommand)]
        action: network::NetworkAction,
    },
    /// Gestiona archivos compartidos, subidas y categorías
    Shares {
        #[command(subcommand)]
        action: shares::SharesAction,
    },
    /// Ajustes en caliente, historial de transferencias y notificaciones
    #[command(visible_alias = "cfg")]
    Settings {
        #[command(subcommand)]
        action: settings::SettingsAction,
    },
    /// Reproduce o muestra la URL de streaming de un medio o descarga
    Play {
        /// Origen (`media` o `download`)
        source: String,
        /// Identificador del elemento
        id: String,
        /// Reproductor externo a lanzar (`mpv`, `vlc`, `ffplay`)
        #[arg(long)]
        player: Option<String>,
        /// Imprimir únicamente la URL autenticada sin lanzar reproductor
        #[arg(long)]
        url_only: bool,
    },
    /// Gestiona la identidad criptográfica del nodo
    #[command(visible_alias = "id")]
    Identity {
        #[command(subcommand)]
        action: identity::IdentityAction,
    },
    /// Consulta e importa créditos P2P (`clients.met`)
    Credits {
        #[command(subcommand)]
        action: identity::CreditsAction,
    },
    /// Gestiona la lista de amigos (`emfriends.met`)
    Friends {
        #[command(subcommand)]
        action: identity::FriendsAction,
    },
    /// Abre el Cockpit TUI interactivo en vivo (gráficas, mapa de partes y pósters)
    #[cfg(feature = "tui")]
    #[command(visible_alias = "top")]
    Ui,
    /// Genera script de autocompletado para tu shell (`bash`, `zsh`, `fish`, `powershell`)
    Completions {
        /// Shell de destino
        shell: Shell,
    },
}

fn conn_from_cli(cli: &Cli) -> Result<ConnectionConfig, Box<dyn std::error::Error>> {
    resolve_connection(
        cli.url.as_deref(),
        cli.token.as_deref(),
        cli.profile.as_deref(),
        &cli.data_dir,
    )
    .map_err(Into::into)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let json = cli.json;

    match &cli.command {
        Commands::InspectLink { link: link_uri } => {
            link::inspect_link(link_uri);
        }
        Commands::Hash { file } => {
            hash::hash_file(file)?;
        }
        Commands::InspectPartMet { file } => {
            part_met::inspect_part_met(file);
        }
        Commands::InspectKnownMet { file } => {
            known_met::inspect_known_met(file);
        }
        Commands::MakeLink { file, detailed } => {
            hash::make_link(file, *detailed)?;
        }
        Commands::ImportAmule {
            amule_dir,
            dry_run,
            link_parts,
        } => {
            import_amule::run_import_amule(amule_dir, &cli.data_dir, *dry_run, *link_parts)?;
        }
        Commands::Update { action } => {
            let conn = conn_from_cli(&cli)?;
            update::run_update(
                &conn.base_url,
                conn.token.as_deref(),
                &cli.data_dir,
                action.clone(),
            )?;
        }
        Commands::Rpc { method, params, ws } => {
            let conn = conn_from_cli(&cli)?;
            rpc::run_rpc(&conn, method, params.as_deref(), *ws, json)?;
        }
        Commands::Profile { action } => {
            profile::run_profile(&cli.data_dir, action.clone(), json)?;
        }
        Commands::System { action } => {
            let conn = conn_from_cli(&cli)?;
            system::run_system(&conn, action.clone(), json)?;
        }
        Commands::Downloads { action } => {
            let conn = conn_from_cli(&cli)?;
            downloads::run_downloads(&conn, action.clone(), json)?;
        }
        Commands::Search(args) => {
            let conn = conn_from_cli(&cli)?;
            search::run_search(&conn, args.clone(), json)?;
        }
        Commands::Media { action } => {
            let conn = conn_from_cli(&cli)?;
            media::run_media(&conn, action.clone(), json)?;
        }
        Commands::Subtitles { action } => {
            let conn = conn_from_cli(&cli)?;
            subtitles::run_subtitles(&conn, action.clone(), json)?;
        }
        Commands::Indexer { action } => {
            let conn = conn_from_cli(&cli)?;
            subtitles::run_indexer(&conn, action.clone(), json)?;
        }
        Commands::Servers { action } => {
            let conn = conn_from_cli(&cli)?;
            servers::run_servers(&conn, action.clone(), json)?;
        }
        Commands::Kad { action } => {
            let conn = conn_from_cli(&cli)?;
            kad::run_kad(&conn, action.clone(), json)?;
        }
        Commands::Network { action } => {
            let conn = conn_from_cli(&cli)?;
            network::run_network(&conn, action.clone(), json)?;
        }
        Commands::Shares { action } => {
            let conn = conn_from_cli(&cli)?;
            shares::run_shares(&conn, action.clone(), json)?;
        }
        Commands::Settings { action } => {
            let conn = conn_from_cli(&cli)?;
            settings::run_settings(&conn, action.clone(), json)?;
        }
        Commands::Play {
            source,
            id,
            player,
            url_only,
        } => {
            let conn = conn_from_cli(&cli)?;
            subtitles::run_play(&conn, source, id, player.as_deref(), *url_only)?;
        }
        Commands::Identity { action } => {
            let conn = conn_from_cli(&cli)?;
            identity::run_identity(&conn, action.clone(), json)?;
        }
        Commands::Credits { action } => {
            let conn = conn_from_cli(&cli)?;
            identity::run_credits(&conn, action.clone(), json)?;
        }
        Commands::Friends { action } => {
            let conn = conn_from_cli(&cli)?;
            identity::run_friends(&conn, action.clone(), json)?;
        }
        #[cfg(feature = "tui")]
        Commands::Ui => {
            let conn = conn_from_cli(&cli)?;
            tui::run_ui(&conn)?;
        }
        Commands::Completions { shell } => {
            let mut cmd = Cli::command();
            generate(*shell, &mut cmd, "mule-cli", &mut io::stdout());
        }
    }

    Ok(())
}
