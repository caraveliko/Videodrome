// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Subcomando `mule-cli profile` para gestionar perfiles de conexión locales y remotos.

use crate::client::{CliProfile, ProfileStore};
use clap::Subcommand;
use std::path::Path;

/// Acciones disponibles bajo `mule-cli profile`.
#[derive(Debug, Clone, Subcommand)]
pub enum ProfileAction {
    /// Lista los perfiles de conexión guardados
    List,
    /// Crea o actualiza un perfil de conexión
    Set {
        /// Nombre del perfil (ej. `local`, `rpi`)
        name: String,
        /// URL base del demonio (ej. `http://192.168.1.50:4660`)
        #[arg(long)]
        url: String,
        /// Token Bearer opcional para este perfil
        #[arg(long)]
        token: Option<String>,
    },
    /// Elimina un perfil guardado
    Remove {
        /// Nombre del perfil a eliminar
        name: String,
    },
}

/// Ejecuta la gestión de perfiles sobre `<data_dir>/cli_profiles.json`.
pub fn run_profile(
    data_dir: &Path,
    action: ProfileAction,
    json_output: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    match action {
        ProfileAction::List => {
            let store = ProfileStore::load(data_dir)?;
            if json_output {
                println!("{}", serde_json::to_string_pretty(&store)?);
                return Ok(());
            }
            if store.profiles.is_empty() {
                println!(
                    "No hay perfiles configurados en {}.",
                    ProfileStore::path(data_dir).display()
                );
                return Ok(());
            }
            for (name, prof) in &store.profiles {
                let token_status = if prof.token.as_deref().is_some_and(|t| !t.is_empty()) {
                    "con token"
                } else {
                    "sin token"
                };
                println!("{name:<16} {} ({token_status})", prof.url);
            }
        }
        ProfileAction::Set { name, url, token } => {
            let clean_name = name.trim();
            if clean_name.is_empty() {
                return Err("El nombre del perfil no puede estar vacío".into());
            }
            let clean_url = url.trim().trim_end_matches('/').to_string();
            if !clean_url.starts_with("http://") && !clean_url.starts_with("https://") {
                return Err(format!("URL no válida: «{clean_url}»").into());
            }
            let mut store = ProfileStore::load(data_dir)?;
            store.profiles.insert(
                clean_name.to_string(),
                CliProfile {
                    url: clean_url.clone(),
                    token: token
                        .map(|t| t.trim().to_string())
                        .filter(|t| !t.is_empty()),
                },
            );
            store.save(data_dir)?;
            if json_output {
                println!(
                    "{}",
                    serde_json::json!({ "ok": true, "profile": clean_name, "url": clean_url })
                );
            } else {
                println!("Perfil «{clean_name}» guardado ({clean_url}).");
            }
        }
        ProfileAction::Remove { name } => {
            let mut store = ProfileStore::load(data_dir)?;
            if store.profiles.remove(name.trim()).is_none() {
                return Err(format!("El perfil «{}» no existe", name.trim()).into());
            }
            store.save(data_dir)?;
            if json_output {
                println!(
                    "{}",
                    serde_json::json!({ "ok": true, "removed": name.trim() })
                );
            } else {
                println!("Perfil «{}» eliminado.", name.trim());
            }
        }
    }

    Ok(())
}
