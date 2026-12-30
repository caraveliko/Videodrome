// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

use super::*;

/// Puntuación mínima en Castellano/Dual para detener las consultas de película tras la fase rápida.
const STRONG_MOVIE_HIT_SCORE: i32 = 80;
/// Máximo de consultas primarias ejecutadas en la fase 1 de una película.
const MAX_MOVIE_PRIMARY_QUERIES: usize = 3;
/// Máximo de consultas de respaldo ejecutadas en la fase 2 si la fase 1 no obtuvo un candidato fuerte.
const MAX_MOVIE_FALLBACK_QUERIES: usize = 5;

/// Normaliza una consulta de búsqueda colapsando espacios y signos de puntuación
/// para evitar enviar variantes duplicadas como `"Dune: Parte tres"` y `"Dune  Parte tres"`.
fn normalize_movie_query_key(q: &str) -> String {
    q.replace([':', '-', '\''], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Inserta una consulta en `dst` solo si su clave normalizada no existe ni en `seen`.
fn push_unique_movie_query(dst: &mut Vec<String>, seen: &mut HashSet<String>, raw: String) {
    let trimmed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.is_empty() {
        return;
    }
    let key = normalize_movie_query_key(&trimmed);
    if !key.is_empty() && seen.insert(key) {
        dst.push(trimmed);
    }
}

impl AutoGrabber {
    /// Ejecuta la búsqueda, el filtrado, el diagnóstico y la descarga automática para una película dada.
    pub(super) async fn process_movie_item(
        state: &AppState,
        aggregator: &IndexerAggregator,
        item: &MediaItem,
        ag_state: &mut AutoGrabberState,
        force: bool,
        include_upgrades: bool,
    ) -> Option<Value> {
        let now = now_ms();
        let mut effective_item = item.clone();

        // Comprobación inteligente de estreno: evitar buscar películas aún no estrenadas o sin lanzamiento disponible
        if effective_item.status == "wanted" || effective_item.status == "unreleased" {
            let today = time::OffsetDateTime::now_utc().date();
            let today_str = format!("{today}");
            let current_year = today.year() as u32;

            let has_no_dates = effective_item.release_date.is_none()
                && effective_item.digital_release_date.is_none();
            let refresh_interval =
                crate::services::media_metadata::compute_unreleased_refresh_interval_ms(
                    effective_item.release_date.as_deref(),
                    effective_item.digital_release_date.as_deref(),
                    today,
                );

            let prev_had_date = effective_item.release_date.is_some()
                || effective_item.digital_release_date.is_some();

            let needs_refresh = effective_item.tmdb_id.is_some()
                && ((effective_item.status == "unreleased"
                    && (force
                        || now.saturating_sub(effective_item.updated_at) >= refresh_interval))
                    || (has_no_dates && effective_item.year.is_none_or(|y| y >= current_year)));

            let mut metadata_updated = false;
            if needs_refresh {
                if let Some(tid) = effective_item.tmdb_id {
                    if let Ok(meta) = state.media_metadata.get_movie(tid).await {
                        if effective_item.year.is_none() {
                            effective_item.year = meta.year;
                        }
                        if meta.release_date.is_some() {
                            effective_item.release_date = meta.release_date;
                        }
                        if meta.digital_release_date.is_some() {
                            effective_item.digital_release_date = meta.digital_release_date;
                        }
                        if meta.release_status.is_some() {
                            effective_item.release_status = meta.release_status;
                        }
                        metadata_updated = true;
                    }
                }
            }

            let avail = crate::services::media_metadata::evaluate_movie_availability(
                effective_item.year,
                effective_item.release_date.as_deref(),
                effective_item.digital_release_date.as_deref(),
                effective_item.release_status.as_deref(),
                &today_str,
            );

            if !avail.is_released {
                if effective_item.status != "unreleased" || metadata_updated {
                    effective_item.status = "unreleased".to_string();
                    let dl_svc = state.downloads.lock().await;
                    let _ = dl_svc.db().update_media_release_info(
                        &effective_item.id,
                        effective_item.year,
                        effective_item.release_date.as_deref(),
                        effective_item.digital_release_date.as_deref(),
                        effective_item.release_status.as_deref(),
                        Some("unreleased"),
                        now,
                    );
                }

                let diag = ag_state
                    .diagnostics
                    .entry(effective_item.id.clone())
                    .or_default();
                diag.last_search_ms = now;
                diag.last_status = "unreleased".to_string();
                diag.summary_message = match avail.available_from {
                    Some(ref dt) => format!("{} · Disponible aprox.: {dt}", avail.reason),
                    None => avail.reason,
                };
                let reason_log = diag.summary_message.clone();
                Self::save_state(state, ag_state).await;
                let confirmed_new_date = effective_item
                    .digital_release_date
                    .as_deref()
                    .or(effective_item.release_date.as_deref());
                if !prev_had_date {
                    if let Some(dt) = confirmed_new_date {
                        Self::notify_release_milestone(
                            state,
                            &effective_item.id,
                            &effective_item.title,
                            format!("{} ya tiene fecha confirmada: {dt}", effective_item.title),
                            "date_confirmed",
                        )
                        .await;
                    }
                }
                tracing::debug!(
                    title = %effective_item.title,
                    reason = %reason_log,
                    "AutoGrabber omite película por estrenar"
                );
                return None;
            } else if effective_item.status == "unreleased" {
                effective_item.status = "wanted".to_string();
                let dl_svc = state.downloads.lock().await;
                let _ = dl_svc.db().update_media_release_info(
                    &effective_item.id,
                    effective_item.year,
                    effective_item.release_date.as_deref(),
                    effective_item.digital_release_date.as_deref(),
                    effective_item.release_status.as_deref(),
                    Some("wanted"),
                    now,
                );
                drop(dl_svc);
                Self::notify_release_milestone(
                    state,
                    &effective_item.id,
                    &effective_item.title,
                    format!(
                        "{} se ha estrenado y pasa automáticamente a Buscada",
                        effective_item.title
                    ),
                    "promoted",
                )
                .await;
                tracing::info!(
                    title = %effective_item.title,
                    "Película estrenada: promocionada automáticamente de 'unreleased' a 'wanted'"
                );
            }
        }
        let item = &effective_item;
        let (upgrade_enabled, max_res) = {
            let dl_svc = state.downloads.lock().await;
            let upg = dl_svc
                .get_setting("quality_upgrade_enabled")
                .ok()
                .flatten()
                .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
                .unwrap_or(true);
            let res = dl_svc
                .get_setting("quality_max_resolution")
                .ok()
                .flatten()
                .unwrap_or_else(|| "1080p".to_string());
            (upg, res)
        };
        let upgrade_ctx = if include_upgrades && (upgrade_enabled || force) {
            Self::check_movie_upgrade_eligibility(item, ag_state, now, force).await
        } else {
            None
        };
        let is_upgrade = upgrade_ctx.is_some();

        if item.status != "wanted" && !is_upgrade {
            return None;
        }

        // Comprobar el retroceso inteligente si no está forzado
        if !force && item.status == "wanted" {
            if let Some(diag) = ag_state.diagnostics.get(&item.id) {
                if now < diag.next_eligible_search_ms {
                    return None;
                }
            }
        }

        let mut seen_query_keys: HashSet<String> = HashSet::new();
        let mut primary_queries: Vec<String> = Vec::new();
        let mut fallback_queries: Vec<String> = Vec::new();

        // Fase 1 (primaria): título principal + año, título original + año y variantes en español + año.
        // La deduplicación normalizada evita duplicados como "Dune: Parte tres 2026" y "Dune  Parte tres 2026".
        if let Some(year) = item.year {
            push_unique_movie_query(
                &mut primary_queries,
                &mut seen_query_keys,
                format!("{} {year}", item.title),
            );
            if let Some(ref orig) = item.original_title {
                if !orig.is_empty() && !orig.eq_ignore_ascii_case(&item.title) {
                    push_unique_movie_query(
                        &mut primary_queries,
                        &mut seen_query_keys,
                        format!("{orig} {year}"),
                    );
                }
            }
        } else {
            push_unique_movie_query(&mut primary_queries, &mut seen_query_keys, item.title.clone());
            if let Some(ref orig) = item.original_title {
                if !orig.is_empty() && !orig.eq_ignore_ascii_case(&item.title) {
                    push_unique_movie_query(
                        &mut primary_queries,
                        &mut seen_query_keys,
                        orig.clone(),
                    );
                }
            }
        }

        let es_variants =
            spanish_title_search_variants(&item.title, item.original_title.as_deref());
        for es_t in &es_variants {
            let target = if primary_queries.len() < MAX_MOVIE_PRIMARY_QUERIES {
                &mut primary_queries
            } else {
                &mut fallback_queries
            };
            if let Some(year) = item.year {
                push_unique_movie_query(target, &mut seen_query_keys, format!("{es_t} {year}"));
            } else {
                push_unique_movie_query(target, &mut seen_query_keys, es_t.clone());
            }
        }
        primary_queries.truncate(MAX_MOVIE_PRIMARY_QUERIES);

        let effective_profile = match max_res.as_str() {
            "2160p"
                if !item.quality_profile.contains("2160p")
                    && !item.quality_profile.contains("4k") =>
            {
                format!("{}-2160p", item.quality_profile)
            }
            "720p" => "720p-es".to_string(),
            _ => item.quality_profile.clone(),
        };

        super::emit_autograb_progress(
            state,
            "searching",
            &item.title,
            &format!(
                "Fase rápida: consultando eD2k, Kad, BT y Torznab ({} consulta(s))...",
                primary_queries.len()
            ),
            20,
            Some(json!({ "queries": primary_queries, "phase": 1 })),
        );

        let primary_batches = join_all(
            primary_queries
                .iter()
                .map(|q| aggregator.search_all(state, q, true, &effective_profile)),
        )
        .await;

        let mut all_releases = Vec::new();
        let mut seen_links = HashSet::new();
        for rels in primary_batches {
            for r in rels {
                if seen_links.insert(r.link.clone()) {
                    all_releases.push(r);
                }
            }
        }

        // Salida temprana si la fase 1 ya obtuvo un candidato fuerte en Castellano o Dual
        let has_strong_hit = all_releases.iter().any(|r| {
            !r.is_rejected
                && r.score >= STRONG_MOVIE_HIT_SCORE
                && (r.language == "Castellano" || r.language == "Dual")
                && !ag_state.is_release_blacklisted(&item.id, &r.hash, &r.title)
                && matches_release_with_alts(
                    &r.title,
                    &item.title,
                    item.original_title.as_deref(),
                    &[],
                    item.year,
                    true,
                    None,
                )
                && upgrade_ctx.as_ref().is_none_or(|(_, _, current_score)| {
                    movie_upgrade_rejection_reason(r, &item.quality_profile, *current_score)
                        .is_none()
                })
        });

        let ext_details = super::load_extended_details_bounded(state, item).await;
        if !has_strong_hit {
            // Fase 2 (respaldo): títulos alternativos oficiales, subcadenas tras ':' y secuelas
            for alt_title in &ext_details.alternative_titles {
                if let Some(year) = item.year {
                    push_unique_movie_query(
                        &mut fallback_queries,
                        &mut seen_query_keys,
                        format!("{alt_title} {year}"),
                    );
                } else {
                    push_unique_movie_query(
                        &mut fallback_queries,
                        &mut seen_query_keys,
                        alt_title.clone(),
                    );
                }
            }

            if item.title.contains(':') {
                let parts: Vec<&str> = item.title.split(':').collect();
                if parts.len() >= 2 {
                    let prefix = parts[0].trim();
                    let suffix = parts[1].trim();
                    if !prefix.is_empty() {
                        if let Some(year) = item.year {
                            push_unique_movie_query(
                                &mut fallback_queries,
                                &mut seen_query_keys,
                                format!("{prefix} {year}"),
                            );
                        } else {
                            push_unique_movie_query(
                                &mut fallback_queries,
                                &mut seen_query_keys,
                                prefix.to_string(),
                            );
                        }
                    }
                    if !suffix.is_empty() {
                        if let Some(year) = item.year {
                            push_unique_movie_query(
                                &mut fallback_queries,
                                &mut seen_query_keys,
                                format!("{suffix} {year}"),
                            );
                        }
                    }
                }
            }

            let title_lower = item.title.to_lowercase();
            if title_lower.contains("part two") || title_lower.contains("part 2") {
                let base = item.title.split(':').next().unwrap_or(&item.title).trim();
                let suffix = item.year.map(|y| format!(" {y}")).unwrap_or_default();
                push_unique_movie_query(
                    &mut fallback_queries,
                    &mut seen_query_keys,
                    format!("{base} Parte Dos{suffix}"),
                );
                push_unique_movie_query(
                    &mut fallback_queries,
                    &mut seen_query_keys,
                    format!("{base} Parte 2{suffix}"),
                );
                push_unique_movie_query(
                    &mut fallback_queries,
                    &mut seen_query_keys,
                    format!("{base} 2{suffix}"),
                );
            } else if title_lower.contains("part three") || title_lower.contains("part 3") {
                let base = item.title.split(':').next().unwrap_or(&item.title).trim();
                let suffix = item.year.map(|y| format!(" {y}")).unwrap_or_default();
                push_unique_movie_query(
                    &mut fallback_queries,
                    &mut seen_query_keys,
                    format!("{base} Parte Tres{suffix}"),
                );
                push_unique_movie_query(
                    &mut fallback_queries,
                    &mut seen_query_keys,
                    format!("{base} Parte 3{suffix}"),
                );
                push_unique_movie_query(
                    &mut fallback_queries,
                    &mut seen_query_keys,
                    format!("{base} 3{suffix}"),
                );
            }

            // Respaldo sin año solo si el año no aportó resultados suficientes
            if item.year.is_some() {
                push_unique_movie_query(
                    &mut fallback_queries,
                    &mut seen_query_keys,
                    item.title.clone(),
                );
            }

            fallback_queries.truncate(MAX_MOVIE_FALLBACK_QUERIES);
            if !fallback_queries.is_empty() {
                super::emit_autograb_progress(
                    state,
                    "searching",
                    &item.title,
                    &format!(
                        "Ampliando búsqueda ({} consulta(s) de respaldo)...",
                        fallback_queries.len()
                    ),
                    35,
                    Some(json!({ "queries": fallback_queries, "phase": 2 })),
                );
                let fallback_batches = join_all(
                    fallback_queries
                        .iter()
                        .map(|q| aggregator.search_all(state, q, true, &effective_profile)),
                )
                .await;
                for rels in fallback_batches {
                    for r in rels {
                        if seen_links.insert(r.link.clone()) {
                            all_releases.push(r);
                        }
                    }
                }
            }
        } else {
            tracing::info!(
                "[AUTO_GRAB] Salida temprana en fase 1 para '{}' tras encontrar candidato fuerte (>= {} pts)",
                item.title,
                STRONG_MOVIE_HIT_SCORE
            );
        }

        let total_candidates = all_releases.len();
        let sources_summary = super::summarize_release_sources(&all_releases);
        let mut rejection_counts: HashMap<String, usize> = HashMap::new();
        let mut valid_releases = Vec::new();
        let mut vo_only_rejected: Vec<ScoredRelease> = Vec::new();
        let alt_refs: Vec<&str> = ext_details
            .alternative_titles
            .iter()
            .map(|s| s.as_str())
            .collect();

        for r in all_releases {
            if ag_state.is_release_blacklisted(&item.id, &r.hash, &r.title) {
                *rejection_counts
                    .entry("En lista negra (descartada)".to_string())
                    .or_insert(0) += 1;
                continue;
            }
            if r.is_rejected {
                let is_lang_only = is_language_only_rejection(r.rejection_reason.as_deref());
                if is_lang_only
                    && !is_vo_profile(&effective_profile)
                    && r.sources > 0
                    && matches_release_with_alts(
                        &r.title,
                        &item.title,
                        item.original_title.as_deref(),
                        &alt_refs,
                        item.year,
                        true,
                        None,
                    )
                {
                    vo_only_rejected.push(r.clone());
                }
                let reason = r
                    .rejection_reason
                    .clone()
                    .unwrap_or_else(|| "Calidad/idioma no válido".to_string());
                *rejection_counts.entry(reason).or_insert(0) += 1;
                continue;
            }
            if !matches_release_with_alts(
                &r.title,
                &item.title,
                item.original_title.as_deref(),
                &alt_refs,
                item.year,
                true,
                None,
            ) {
                *rejection_counts
                    .entry("No coincide título/año exacto o es secuela".to_string())
                    .or_insert(0) += 1;
                continue;
            }
            if r.score < 20 {
                *rejection_counts
                    .entry("Puntuación insuficiente".to_string())
                    .or_insert(0) += 1;
                continue;
            }
            if let Some((_, _, current_score)) = upgrade_ctx {
                if let Some(reason) =
                    movie_upgrade_rejection_reason(&r, &item.quality_profile, current_score)
                {
                    *rejection_counts.entry(reason.to_string()).or_insert(0) += 1;
                    continue;
                }
            }
            valid_releases.push(r);
        }

        valid_releases.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| b.sources.cmp(&a.sources))
        });

        let valid_count = valid_releases.len();
        let mut top_reasons: Vec<(String, usize)> = rejection_counts.into_iter().collect();
        top_reasons.sort_by_key(|a| std::cmp::Reverse(a.1));
        let formatted_reasons: Vec<String> = top_reasons
            .iter()
            .take(3)
            .map(|(r, c)| format!("{c}× {r}"))
            .collect();

        super::emit_autograb_progress(
            state,
            "evaluated",
            &item.title,
            &format!(
                "{total_candidates} candidatas analizadas → {valid_count} válidas{}",
                if formatted_reasons.is_empty() {
                    String::new()
                } else {
                    format!(
                        " ({})",
                        formatted_reasons
                            .iter()
                            .take(2)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(" · ")
                    )
                }
            ),
            65,
            Some(json!({
                "sources": sources_summary,
                "totalCandidates": total_candidates,
                "validCandidates": valid_count,
                "topRejections": formatted_reasons,
            })),
        );

        if let Some(best) = valid_releases.into_iter().next() {
            // Guardar temporalmente el estado antes de `grab_release`, que lo recarga
            Self::save_state(state, ag_state).await;
            if let Ok(dl_id) = Self::grab_release(state, &item.id, &best).await {
                *ag_state = Self::load_state(state).await;
                if let Some(diag) = ag_state.diagnostics.get_mut(&item.id) {
                    diag.total_candidates = total_candidates;
                    diag.valid_candidates = valid_count;
                    diag.top_rejection_reasons = formatted_reasons;
                    diag.summary_message = format!(
                        "Analizadas {} releases ({} válidas) → Seleccionada '{}' [{} · {} · {} pts]",
                        total_candidates, valid_count, best.title, best.quality, best.language, best.score
                    );
                }
                Self::save_state(state, ag_state).await;
                super::emit_autograb_progress(
                    state,
                    "grabbed",
                    &item.title,
                    &format!(
                        "Capturada '{}' [{} · {} · {} pts · {} fuentes]",
                        best.title, best.quality, best.language, best.score, best.sources
                    ),
                    90,
                    Some(json!({
                        "sources": sources_summary,
                        "protocol": best.protocol,
                        "release": best.title,
                        "quality": best.quality,
                        "language": best.language,
                        "score": best.score,
                        "peerSources": best.sources,
                        "indexerName": best.indexer_name,
                    })),
                );
                return Some(json!({
                    "mediaId": item.id,
                    "title": item.title,
                    "release": best.title,
                    "protocol": best.protocol,
                    "quality": best.quality,
                    "language": best.language,
                    "score": best.score,
                    "indexerName": best.indexer_name,
                    "isUpgrade": is_upgrade,
                    "downloadId": dl_id
                }));
            }
        }

        let vo_profile = to_vo_profile(&effective_profile);
        let mut vo_valid_releases: Vec<ScoredRelease> = if valid_count == 0 && !is_upgrade {
            vo_only_rejected
                .into_iter()
                .map(|r| {
                    evaluate_release(
                        &r.title,
                        &r.protocol,
                        &r.link,
                        &r.hash,
                        r.size_bytes,
                        r.sources,
                        &r.indexer_name,
                        true,
                        &vo_profile,
                        "es",
                    )
                })
                .filter(|r| !r.is_rejected && r.score >= 20)
                .collect()
        } else {
            Vec::new()
        };
        vo_valid_releases.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| b.sources.cmp(&a.sources))
        });
        let vo_candidates_count = vo_valid_releases.len();

        let (vo_enabled, vo_after_days) = Self::load_vo_fallback_config(state).await;
        let next_empty = ag_state
            .diagnostics
            .get(&item.id)
            .map_or(0, |d| d.consecutive_empty_searches)
            .saturating_add(1);
        let (vo_likely_untranslated, vo_status_reason) = Self::classify_untranslated_status(
            &item.title,
            item.original_title.as_deref(),
            item.year,
            item.release_date.as_deref(),
            item.digital_release_date.as_deref(),
            next_empty,
            vo_after_days,
        );

        if valid_count == 0
            && vo_candidates_count > 0
            && !is_upgrade
            && Self::should_trigger_vo_fallback(
                vo_enabled,
                vo_after_days,
                next_empty,
                vo_candidates_count,
                &item.title,
                item.original_title.as_deref(),
                item.year,
                item.release_date.as_deref(),
                item.digital_release_date.as_deref(),
                &item.quality_profile,
            )
        {
            if let Some(best_vo) = vo_valid_releases.into_iter().next() {
                Self::save_state(state, ag_state).await;
                if let Ok(dl_id) = Self::grab_release(state, &item.id, &best_vo).await {
                    *ag_state = Self::load_state(state).await;
                    if let Some(diag) = ag_state.diagnostics.get_mut(&item.id) {
                        diag.total_candidates = total_candidates;
                        diag.valid_candidates = vo_candidates_count;
                        diag.vo_candidates_count = vo_candidates_count;
                        diag.vo_likely_untranslated = vo_likely_untranslated;
                        diag.top_rejection_reasons = formatted_reasons;
                        diag.summary_message = format!(
                            "Sin español tras {} rondas → Respaldo VO+Subtítulos: '{}' [{} · {} · {} pts]",
                            next_empty, best_vo.title, best_vo.quality, best_vo.language, best_vo.score
                        );
                    }
                    Self::save_state(state, ag_state).await;
                    super::emit_autograb_progress(
                        state,
                        "grabbed",
                        &item.title,
                        &format!(
                            "Respaldo VO+Subtítulos: '{}' [{} · {} · {} pts · {} fuentes]",
                            best_vo.title, best_vo.quality, best_vo.language, best_vo.score, best_vo.sources
                        ),
                        90,
                        Some(json!({
                            "sources": sources_summary,
                            "protocol": best_vo.protocol,
                            "release": best_vo.title,
                            "quality": best_vo.quality,
                            "language": best_vo.language,
                            "score": best_vo.score,
                            "peerSources": best_vo.sources,
                            "indexerName": best_vo.indexer_name,
                            "voFallback": true,
                        })),
                    );
                    return Some(json!({
                        "mediaId": item.id,
                        "title": item.title,
                        "release": best_vo.title,
                        "protocol": best_vo.protocol,
                        "quality": best_vo.quality,
                        "language": best_vo.language,
                        "score": best_vo.score,
                        "indexerName": best_vo.indexer_name,
                        "isUpgrade": false,
                        "voFallback": true,
                        "downloadId": dl_id
                    }));
                }
            }
        }

        // Ninguna versión válida encontrada -> actualizar el diagnóstico y el retroceso inteligente
        let diag = ag_state.diagnostics.entry(item.id.clone()).or_default();
        diag.last_search_ms = now;
        diag.total_candidates = total_candidates;
        diag.valid_candidates = 0;
        diag.vo_candidates_count = vo_candidates_count;
        diag.vo_likely_untranslated = vo_likely_untranslated;
        diag.consecutive_empty_searches = diag.consecutive_empty_searches.saturating_add(1);
        diag.next_eligible_search_ms = Self::compute_next_backoff_for_release_ms(
            now,
            diag.consecutive_empty_searches,
            item.release_date.as_deref(),
            item.digital_release_date.as_deref(),
        );
        diag.top_rejection_reasons = formatted_reasons.clone();

        if is_upgrade {
            diag.last_status = "completed_monitoring_upgrade".to_string();
            diag.summary_message = format!(
                "Búsqueda de Upgrade ({total_candidates} analizadas): aún no hay versión superior en Castellano/Dual 1080p+."
            );
        } else if total_candidates == 0 {
            diag.last_status = "no_results".to_string();
            diag.summary_message =
                "0 resultados encontrados en la red Kademlia/Torznab. Reintento programado con Smart Backoff.".to_string();
        } else if vo_candidates_count > 0 && !is_vo_profile(&item.quality_profile) {
            diag.last_status = "spanish_unavailable".to_string();
            diag.summary_message = format!(
                "{vo_status_reason} ({vo_candidates_count} candidato(s) en Versión Original disponibles para bajar con subtítulos)."
            );
        } else {
            diag.last_status = "rejected_all".to_string();
            diag.summary_message = format!(
                "Analizadas {} releases, ninguna superó el filtro estricto ({})",
                total_candidates,
                formatted_reasons.join(" · ")
            );
        }
        Self::save_state(state, ag_state).await;
        if let Some(diag) = ag_state.diagnostics.get(&item.id) {
            super::emit_autograb_progress(
                state,
                "no_match",
                &item.title,
                &diag.summary_message,
                85,
                Some(json!({
                    "sources": sources_summary,
                    "totalCandidates": total_candidates,
                    "validCandidates": 0,
                })),
            );
        }
        None
    }
}

/// Evalúa si un candidato cumple los requisitos de idioma, calidad, puntuación y fuentes confirmadas
/// para sustituir una película ya existente en disco (Upgrade).
fn movie_upgrade_rejection_reason(
    release: &ScoredRelease,
    quality_profile: &str,
    current_score: i32,
) -> Option<&'static str> {
    if release.sources < MIN_UPGRADE_CONFIRMED_SOURCES {
        return Some("Sin fuentes confirmadas para Upgrade");
    }
    let is_better_lang = is_vo_profile(quality_profile)
        || release.language == "Castellano"
        || release.language == "Dual";
    let profile_lower = quality_profile.to_lowercase();
    let wants_4k = profile_lower.contains("4k") || profile_lower.contains("2160p");
    let is_acceptable_hd = release.quality == "1080p" || (wants_4k && release.quality == "2160p");
    if !is_better_lang
        || !is_acceptable_hd
        || release.score < current_score + MIN_UPGRADE_SCORE_DELTA
    {
        return Some("No supera la versión actual para Upgrade");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_release(score: i32, sources: u64) -> ScoredRelease {
        ScoredRelease {
            title: "Pelicula.2024.1080p.Castellano.mkv".to_string(),
            link: "ed2k://|file|Pelicula.mkv|1024|0123456789ABCDEF0123456789ABCDEF|/".to_string(),
            protocol: "ed2k".to_string(),
            size_bytes: 1_500_000_000,
            sources,
            indexer_name: "Kad".to_string(),
            score,
            quality: "1080p".to_string(),
            language: "Castellano".to_string(),
            hash: "0123456789ABCDEF0123456789ABCDEF".to_string(),
            is_rejected: false,
            rejection_reason: None,
        }
    }

    #[test]
    fn upgrade_rejects_candidate_without_confirmed_sources() {
        let candidate = sample_release(180, 0);
        assert_eq!(
            movie_upgrade_rejection_reason(&candidate, "1080p-es", 100),
            Some("Sin fuentes confirmadas para Upgrade")
        );
    }

    #[test]
    fn upgrade_accepts_candidate_with_confirmed_sources_and_better_score() {
        let candidate = sample_release(140, 3);
        assert_eq!(
            movie_upgrade_rejection_reason(&candidate, "1080p-es", 100),
            None
        );
    }
}
