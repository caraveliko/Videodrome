// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

use super::TITLE_BLACKLIST_PREFIX;
use crate::services::scorer::normalize_accents_and_symbols;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BlacklistedEntry {
    pub hash: String,
    pub title: String,
    pub reason: String,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveGrabTracker {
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

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GrabDiagnostic {
    pub last_search_ms: i64,
    pub consecutive_empty_searches: u32,
    pub next_eligible_search_ms: i64,
    pub total_candidates: usize,
    pub valid_candidates: usize,
    pub last_status: String,
    pub summary_message: String,
    pub top_rejection_reasons: Vec<String>,
    pub grabbed_title: Option<String>,
    pub grabbed_quality: Option<String>,
    pub grabbed_language: Option<String>,
    pub grabbed_score: Option<i32>,
    /// Número de candidatos válidos en Versión Original descartados únicamente por idioma español.
    #[serde(default)]
    pub vo_candidates_count: usize,
    /// Indica si los metadatos y la antigüedad sugieren que el título nunca tuvo ni tendrá traducción al español.
    #[serde(default)]
    pub vo_likely_untranslated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AutoGrabberState {
    #[serde(default)]
    pub blacklisted_hashes: HashMap<String, Vec<BlacklistedEntry>>,
    #[serde(default)]
    pub active_grabs: HashMap<String, ActiveGrabTracker>,
    #[serde(default)]
    pub diagnostics: HashMap<String, GrabDiagnostic>,
}

impl AutoGrabberState {
    fn normalized_title_key(title: &str) -> String {
        normalize_accents_and_symbols(title)
    }

    pub fn is_hash_blacklisted(&self, target_id: &str, hash: &str) -> bool {
        if hash.is_empty() {
            return false;
        }
        self.blacklisted_hashes
            .get(target_id)
            .map(|list| list.iter().any(|e| e.hash.eq_ignore_ascii_case(hash)))
            .unwrap_or(false)
    }

    /// Comprueba si una release está en lista negra por hash o por título normalizado equivalente.
    pub fn is_release_blacklisted(&self, target_id: &str, hash: &str, title: &str) -> bool {
        let Some(list) = self.blacklisted_hashes.get(target_id) else {
            return false;
        };
        if !hash.is_empty() && list.iter().any(|e| e.hash.eq_ignore_ascii_case(hash)) {
            return true;
        }
        let title_key = Self::normalized_title_key(title);
        if title_key.is_empty() {
            return false;
        }
        list.iter()
            .any(|e| !e.title.is_empty() && Self::normalized_title_key(&e.title) == title_key)
    }

    pub fn blacklist_hash(
        &mut self,
        target_id: &str,
        hash: &str,
        title: &str,
        reason: &str,
        now: i64,
    ) {
        if hash.is_empty() {
            return;
        }
        let entry = self
            .blacklisted_hashes
            .entry(target_id.to_string())
            .or_default();
        if !entry.iter().any(|e| e.hash.eq_ignore_ascii_case(hash)) {
            entry.push(BlacklistedEntry {
                hash: hash.to_lowercase(),
                title: title.to_string(),
                reason: reason.to_string(),
                timestamp_ms: now,
            });
        }
    }

    /// Registra una release en lista negra usando su hash o, si no existe, una clave sintética de título.
    pub fn blacklist_release(
        &mut self,
        target_id: &str,
        hash: Option<&str>,
        title: &str,
        reason: &str,
        now: i64,
    ) {
        if let Some(h) = hash.filter(|s| !s.trim().is_empty()) {
            self.blacklist_hash(target_id, h.trim(), title, reason, now);
            return;
        }
        let title_key = Self::normalized_title_key(title);
        if title_key.is_empty() {
            return;
        }
        let synthetic_hash = format!("{TITLE_BLACKLIST_PREFIX}{title_key}");
        self.blacklist_hash(target_id, &synthetic_hash, title, reason, now);
    }

    /// Indica si un motivo de lista negra debe ser permanente (idioma erróneo o archivo inválido)
    /// frente a motivos transitorios de disponibilidad o estancamiento en red P2P.
    pub fn is_permanent_blacklist_reason(reason: &str) -> bool {
        let lower = reason.to_lowercase();
        lower == super::WRONG_LANGUAGE_REASON
            || lower.contains("idioma")
            || lower.contains("wrong_language")
            || lower.contains("corrupt")
            || lower.contains("fake")
    }

    /// Purga las entradas temporales de lista negra (estancamiento / sin fuentes) cuyo plazo `ttl_ms`
    /// haya caducado, manteniendo intactas las exclusiones permanentes por idioma erróneo o archivo inválido.
    pub fn prune_expired_blacklists(&mut self, now: i64, ttl_ms: i64) -> usize {
        let mut pruned = 0usize;
        self.blacklisted_hashes.retain(|_, entries| {
            let before = entries.len();
            entries.retain(|entry| {
                Self::is_permanent_blacklist_reason(&entry.reason)
                    || now.saturating_sub(entry.timestamp_ms) < ttl_ms
            });
            let removed = before.saturating_sub(entries.len());
            if removed > 0 && !entries.is_empty() {
                entries.shrink_to_fit();
            }
            pruned += removed;
            !entries.is_empty()
        });
        if pruned > 0 {
            self.blacklisted_hashes.shrink_to_fit();
        }
        pruned
    }

    /// Purga las entradas huérfanas de `diagnostics` y `blacklisted_hashes` cuyos `id`
    /// ya no existan en `media_library` ni en `media_episodes`, evitando que
    /// el estado crezca indefinidamente en SQLite.
    pub fn prune_orphans(&mut self, valid_ids: &std::collections::HashSet<String>) -> usize {
        let diag_before = self.diagnostics.len();
        self.diagnostics.retain(|id, _| valid_ids.contains(id));
        let diag_removed = diag_before.saturating_sub(self.diagnostics.len());
        if diag_removed > 0 {
            self.diagnostics.shrink_to_fit();
        }
        let bl_before = self.blacklisted_hashes.len();
        self.blacklisted_hashes
            .retain(|id, _| valid_ids.contains(id));
        let bl_removed = bl_before.saturating_sub(self.blacklisted_hashes.len());
        if bl_removed > 0 {
            self.blacklisted_hashes.shrink_to_fit();
        }
        diag_removed + bl_removed
    }

    /// Reconstruye `AutoGrabberState` desde las filas relacionales SQLite.
    pub fn from_sqlite_rows(
        diag_rows: Vec<mule_core::persistence::sqlite::autograb::AutoGrabDiagnosticRow>,
        bl_rows: Vec<mule_core::persistence::sqlite::autograb::AutoGrabBlacklistRow>,
        grab_rows: Vec<mule_core::persistence::sqlite::autograb::AutoGrabActiveGrabRow>,
    ) -> Self {
        let mut diagnostics = HashMap::with_capacity(diag_rows.len());
        for row in diag_rows {
            let top_rejection_reasons: Vec<String> =
                serde_json::from_str(&row.top_rejection_reasons_json).unwrap_or_default();
            diagnostics.insert(
                row.target_id,
                GrabDiagnostic {
                    last_search_ms: row.last_search_ms,
                    consecutive_empty_searches: row.consecutive_empty_searches,
                    next_eligible_search_ms: row.next_eligible_search_ms,
                    total_candidates: row.total_candidates,
                    valid_candidates: row.valid_candidates,
                    last_status: row.last_status,
                    summary_message: row.summary_message,
                    top_rejection_reasons,
                    grabbed_title: row.grabbed_title,
                    grabbed_quality: row.grabbed_quality,
                    grabbed_language: row.grabbed_language,
                    grabbed_score: row.grabbed_score,
                    vo_candidates_count: 0,
                    vo_likely_untranslated: false,
                },
            );
        }

        let mut blacklisted_hashes: HashMap<String, Vec<BlacklistedEntry>> = HashMap::new();
        for row in bl_rows {
            blacklisted_hashes
                .entry(row.target_id)
                .or_default()
                .push(BlacklistedEntry {
                    hash: row.hash,
                    title: row.title,
                    reason: row.reason,
                    timestamp_ms: row.timestamp_ms,
                });
        }

        let mut active_grabs = HashMap::with_capacity(grab_rows.len());
        for row in grab_rows {
            active_grabs.insert(
                row.download_id.clone(),
                ActiveGrabTracker {
                    download_id: row.download_id,
                    target_id: row.target_id,
                    media_id: row.media_id,
                    is_episode: row.is_episode,
                    hash: row.hash,
                    release_title: row.release_title,
                    protocol: row.protocol,
                    quality: row.quality,
                    language: row.language,
                    score: row.score,
                    started_at_ms: row.started_at_ms,
                    last_progress_bytes: row.last_progress_bytes,
                    last_progress_at_ms: row.last_progress_at_ms,
                    is_upgrade: row.is_upgrade,
                },
            );
        }

        Self {
            blacklisted_hashes,
            active_grabs,
            diagnostics,
        }
    }

    /// Serializa `AutoGrabberState` a filas relacionales SQLite.
    pub fn to_sqlite_rows(&self) -> mule_core::persistence::sqlite::autograb::AutoGrabTablesData {
        use mule_core::persistence::sqlite::autograb::{
            AutoGrabActiveGrabRow, AutoGrabBlacklistRow, AutoGrabDiagnosticRow,
        };

        let diagnostics = self
            .diagnostics
            .iter()
            .map(|(target_id, d)| AutoGrabDiagnosticRow {
                target_id: target_id.clone(),
                last_search_ms: d.last_search_ms,
                consecutive_empty_searches: d.consecutive_empty_searches,
                next_eligible_search_ms: d.next_eligible_search_ms,
                total_candidates: d.total_candidates,
                valid_candidates: d.valid_candidates,
                last_status: d.last_status.clone(),
                summary_message: d.summary_message.clone(),
                top_rejection_reasons_json: serde_json::to_string(&d.top_rejection_reasons)
                    .unwrap_or_else(|_| "[]".to_string()),
                grabbed_title: d.grabbed_title.clone(),
                grabbed_quality: d.grabbed_quality.clone(),
                grabbed_language: d.grabbed_language.clone(),
                grabbed_score: d.grabbed_score,
            })
            .collect();

        let mut blacklists = Vec::new();
        for (target_id, entries) in &self.blacklisted_hashes {
            for e in entries {
                blacklists.push(AutoGrabBlacklistRow {
                    target_id: target_id.clone(),
                    hash: e.hash.clone(),
                    title: e.title.clone(),
                    reason: e.reason.clone(),
                    timestamp_ms: e.timestamp_ms,
                });
            }
        }

        let active_grabs = self
            .active_grabs
            .values()
            .map(|g| AutoGrabActiveGrabRow {
                download_id: g.download_id.clone(),
                target_id: g.target_id.clone(),
                media_id: g.media_id.clone(),
                is_episode: g.is_episode,
                hash: g.hash.clone(),
                release_title: g.release_title.clone(),
                protocol: g.protocol.clone(),
                quality: g.quality.clone(),
                language: g.language.clone(),
                score: g.score,
                started_at_ms: g.started_at_ms,
                last_progress_bytes: g.last_progress_bytes,
                last_progress_at_ms: g.last_progress_at_ms,
                is_upgrade: g.is_upgrade,
            })
            .collect();

        (diagnostics, blacklists, active_grabs)
    }
}
