// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

//! Persistencia relacional SQLite para el estado del AutoGrabber
//! (`autograb_diagnostics`, `autograb_blacklist` y `autograb_active_grabs`).

use rusqlite::{params, Connection};

use crate::error::CoreError;

/// Fila persistida en `autograb_diagnostics`.
#[derive(Debug, Clone, Default)]
pub struct AutoGrabDiagnosticRow {
    pub target_id: String,
    pub last_search_ms: i64,
    pub consecutive_empty_searches: u32,
    pub next_eligible_search_ms: i64,
    pub total_candidates: usize,
    pub valid_candidates: usize,
    pub last_status: String,
    pub summary_message: String,
    pub top_rejection_reasons_json: String,
    pub grabbed_title: Option<String>,
    pub grabbed_quality: Option<String>,
    pub grabbed_language: Option<String>,
    pub grabbed_score: Option<i32>,
}

/// Fila persistida en `autograb_blacklist`.
#[derive(Debug, Clone, Default)]
pub struct AutoGrabBlacklistRow {
    pub target_id: String,
    pub hash: String,
    pub title: String,
    pub reason: String,
    pub timestamp_ms: i64,
}

/// Fila persistida en `autograb_active_grabs`.
#[derive(Debug, Clone, Default)]
pub struct AutoGrabActiveGrabRow {
    pub download_id: String,
    pub target_id: String,
    pub media_id: String,
    pub is_episode: bool,
    pub hash: String,
    pub release_title: String,
    pub protocol: String,
    pub quality: String,
    pub language: String,
    pub score: i32,
    pub started_at_ms: i64,
    pub last_progress_bytes: u64,
    pub last_progress_at_ms: i64,
    pub is_upgrade: bool,
}

/// Conjunto completo de tablas del AutoGrabber.
pub type AutoGrabTablesData = (
    Vec<AutoGrabDiagnosticRow>,
    Vec<AutoGrabBlacklistRow>,
    Vec<AutoGrabActiveGrabRow>,
);

/// Carga todas las filas de diagnóstico, lista negra y capturas activas del AutoGrabber.
pub fn load_all(conn: &Connection) -> Result<AutoGrabTablesData, CoreError> {
    let mut diagnostics = Vec::new();
    {
        let mut stmt = conn.prepare_cached(
            "SELECT target_id, last_search_ms, consecutive_empty_searches, next_eligible_search_ms,
                    total_candidates, valid_candidates, last_status, summary_message,
                    top_rejection_reasons_json, grabbed_title, grabbed_quality, grabbed_language,
                    grabbed_score
             FROM autograb_diagnostics",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let empty_i64: i64 = row.get(2)?;
            let total_i64: i64 = row.get(4)?;
            let valid_i64: i64 = row.get(5)?;
            diagnostics.push(AutoGrabDiagnosticRow {
                target_id: row.get(0)?,
                last_search_ms: row.get(1)?,
                consecutive_empty_searches: empty_i64.max(0) as u32,
                next_eligible_search_ms: row.get(3)?,
                total_candidates: total_i64.max(0) as usize,
                valid_candidates: valid_i64.max(0) as usize,
                last_status: row.get(6)?,
                summary_message: row.get(7)?,
                top_rejection_reasons_json: row.get(8)?,
                grabbed_title: row.get(9)?,
                grabbed_quality: row.get(10)?,
                grabbed_language: row.get(11)?,
                grabbed_score: row.get(12)?,
            });
        }
    }

    let mut blacklists = Vec::new();
    {
        let mut stmt = conn.prepare_cached(
            "SELECT target_id, hash, title, reason, timestamp_ms FROM autograb_blacklist",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            blacklists.push(AutoGrabBlacklistRow {
                target_id: row.get(0)?,
                hash: row.get(1)?,
                title: row.get(2)?,
                reason: row.get(3)?,
                timestamp_ms: row.get(4)?,
            });
        }
    }

    let mut active_grabs = Vec::new();
    {
        let mut stmt = conn.prepare_cached(
            "SELECT download_id, target_id, media_id, is_episode, hash, release_title,
                    protocol, quality, language, score, started_at_ms, last_progress_bytes,
                    last_progress_at_ms, is_upgrade
             FROM autograb_active_grabs",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let is_ep: i64 = row.get(3)?;
            let last_bytes: i64 = row.get(11)?;
            let is_upg: i64 = row.get(13)?;
            active_grabs.push(AutoGrabActiveGrabRow {
                download_id: row.get(0)?,
                target_id: row.get(1)?,
                media_id: row.get(2)?,
                is_episode: is_ep != 0,
                hash: row.get(4)?,
                release_title: row.get(5)?,
                protocol: row.get(6)?,
                quality: row.get(7)?,
                language: row.get(8)?,
                score: row.get(9)?,
                started_at_ms: row.get(10)?,
                last_progress_bytes: last_bytes.max(0) as u64,
                last_progress_at_ms: row.get(12)?,
                is_upgrade: is_upg != 0,
            });
        }
    }

    Ok((diagnostics, blacklists, active_grabs))
}

/// Reemplaza transaccionalmente las tres tablas de estado del AutoGrabber.
pub fn replace_all(
    conn: &mut Connection,
    diagnostics: &[AutoGrabDiagnosticRow],
    blacklists: &[AutoGrabBlacklistRow],
    active_grabs: &[AutoGrabActiveGrabRow],
) -> Result<(), CoreError> {
    let tx = conn.transaction()?;

    tx.execute("DELETE FROM autograb_diagnostics", [])?;
    {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO autograb_diagnostics (
                target_id, last_search_ms, consecutive_empty_searches, next_eligible_search_ms,
                total_candidates, valid_candidates, last_status, summary_message,
                top_rejection_reasons_json, grabbed_title, grabbed_quality, grabbed_language,
                grabbed_score
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        )?;
        for d in diagnostics {
            stmt.execute(params![
                d.target_id,
                d.last_search_ms,
                d.consecutive_empty_searches as i64,
                d.next_eligible_search_ms,
                d.total_candidates as i64,
                d.valid_candidates as i64,
                d.last_status,
                d.summary_message,
                d.top_rejection_reasons_json,
                d.grabbed_title,
                d.grabbed_quality,
                d.grabbed_language,
                d.grabbed_score,
            ])?;
        }
    }

    tx.execute("DELETE FROM autograb_blacklist", [])?;
    {
        let mut stmt = tx.prepare_cached(
            "INSERT OR REPLACE INTO autograb_blacklist (
                target_id, hash, title, reason, timestamp_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for b in blacklists {
            stmt.execute(params![
                b.target_id,
                b.hash,
                b.title,
                b.reason,
                b.timestamp_ms,
            ])?;
        }
    }

    tx.execute("DELETE FROM autograb_active_grabs", [])?;
    {
        let mut stmt = tx.prepare_cached(
            "INSERT OR REPLACE INTO autograb_active_grabs (
                download_id, target_id, media_id, is_episode, hash, release_title,
                protocol, quality, language, score, started_at_ms, last_progress_bytes,
                last_progress_at_ms, is_upgrade
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        )?;
        for g in active_grabs {
            stmt.execute(params![
                g.download_id,
                g.target_id,
                g.media_id,
                if g.is_episode { 1i64 } else { 0i64 },
                g.hash,
                g.release_title,
                g.protocol,
                g.quality,
                g.language,
                g.score,
                g.started_at_ms,
                g.last_progress_bytes.min(i64::MAX as u64) as i64,
                g.last_progress_at_ms,
                if g.is_upgrade { 1i64 } else { 0i64 },
            ])?;
        }
    }

    tx.commit()?;
    Ok(())
}

/// Carga únicamente el mapa `target_id -> last_status` desde `autograb_diagnostics`
/// sin cargar listas negras, capturas activas ni deserializar JSON de rechazos.
pub fn load_last_statuses(
    conn: &Connection,
) -> Result<std::collections::HashMap<String, String>, CoreError> {
    let mut stmt =
        conn.prepare_cached("SELECT target_id, last_status FROM autograb_diagnostics")?;
    let mut rows = stmt.query([])?;
    let mut out = std::collections::HashMap::new();
    while let Some(row) = rows.next()? {
        let target_id: String = row.get(0)?;
        let last_status: String = row.get(1)?;
        out.insert(target_id, last_status);
    }
    Ok(out)
}

/// Elimina directamente en SQLite las filas huérfanas de diagnóstico y lista negra
/// cuyos `target_id` ya no existen ni en `media_library` ni en `media_episodes`.
pub fn prune_orphans(conn: &mut Connection) -> Result<usize, CoreError> {
    let diag = conn.execute(
        "DELETE FROM autograb_diagnostics
         WHERE NOT EXISTS (SELECT 1 FROM media_library m WHERE m.id = autograb_diagnostics.target_id)
           AND NOT EXISTS (SELECT 1 FROM media_episodes e WHERE e.id = autograb_diagnostics.target_id)",
        [],
    )?;
    let bl = conn.execute(
        "DELETE FROM autograb_blacklist
         WHERE NOT EXISTS (SELECT 1 FROM media_library m WHERE m.id = autograb_blacklist.target_id)
           AND NOT EXISTS (SELECT 1 FROM media_episodes e WHERE e.id = autograb_blacklist.target_id)",
        [],
    )?;
    Ok(diag + bl)
}
