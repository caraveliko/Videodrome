// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

use serde_json::{json, Value};

use crate::error::JsonRpcError;
use crate::services::downloads::now_ms;
use crate::state::AppState;

/// Porcentaje inicial emitido al preparar las variantes de búsqueda manual.
const RELEASES_PROGRESS_PREPARE_PCT: u8 = 8;
/// Porcentaje base al iniciar el bucle de consultas a indexadores y Kad.
const RELEASES_PROGRESS_SEARCH_START_PCT: u8 = 15;
/// Rango de porcentaje repartido entre las consultas activas de búsqueda.
const RELEASES_PROGRESS_SEARCH_SPAN_PCT: u8 = 70;
/// Porcentaje asignado a la fase de filtrado estricto de idioma y lista negra.
const RELEASES_PROGRESS_FILTER_PCT: u8 = 92;

/// Emite un evento WebSocket `media.releasesProgress` para el visor en vivo del modal de lanzamientos.
#[allow(clippy::too_many_arguments)]
fn emit_releases_progress(
    state: &AppState,
    search_id: &str,
    media_id: &str,
    stage: &str,
    badge: &str,
    title: &str,
    detail: &str,
    percent: u8,
    metrics: Option<Value>,
) {
    if search_id.is_empty() {
        return;
    }
    crate::services::events::DaemonEvent::Custom {
        method: "media.releasesProgress".to_string(),
        payload: json!({
            "searchId": search_id,
            "mediaId": media_id,
            "stage": stage,
            "badge": badge,
            "title": title,
            "detail": detail,
            "percent": percent.min(100),
            "metrics": metrics,
            "timestampMs": now_ms(),
        }),
    }
    .send(&state.event_tx);
}

/// Busca todos los lanzamientos en Kad y en indexadores Torznab externos para un elemento de la biblioteca
pub async fn handle_media_search_releases(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let params = params.ok_or_else(|| JsonRpcError::invalid_params("Missing params object"))?;
    let media_id = params["mediaId"].as_str().unwrap_or("");
    let search_id = params["searchId"].as_str().unwrap_or("");
    let query_param = params["query"].as_str().unwrap_or("");
    let strict_castilian = params["strictCastilian"].as_bool().unwrap_or(false);
    let episode_id = params["episodeId"].as_str().filter(|s| !s.is_empty());
    let season_number = params["seasonNumber"].as_u64().map(|n| n as u32);
    let episode_number = params["episodeNumber"].as_u64().map(|n| n as u32);

    let ep_coords = match (season_number, episode_number) {
        (Some(s), Some(e)) => Some((s, e)),
        _ => None,
    };

    let (queries, is_movie, quality_profile, item_ctx) = if !media_id.is_empty() {
        let item = {
            let dl_svc = state.downloads.lock().await;
            dl_svc
                .db()
                .get_media_item(media_id)
                .map_err(|e| JsonRpcError::business(e.to_string()))?
                .ok_or_else(|| {
                    JsonRpcError::business(format!("Media item '{media_id}' not found"))
                })?
        };

        let ext_details = state.media_metadata.get_extended_details(&item).await;

        let mut q_list = Vec::new();
        let mut push_unique_q = |candidate: String| {
            let trimmed = candidate.trim();
            if !trimmed.is_empty()
                && !q_list
                    .iter()
                    .any(|existing: &String| existing.eq_ignore_ascii_case(trimmed))
            {
                q_list.push(trimmed.to_string());
            }
        };

        if !query_param.is_empty() {
            push_unique_q(query_param.to_string());
        } else {
            let clean_item_title = crate::services::scorer::strip_trailing_year_suffix(&item.title);
            let is_ep = ep_coords.is_some();
            let ep_tags: Option<(String, String)> =
                ep_coords.map(|(s, e)| (format!("S{s:02}E{e:02}"), format!("{s}x{e:02}")));

            let mut add_title_variants = |title_str: &str, include_x_ep: bool| {
                if let Some((ref ep_std, ref ep_x)) = ep_tags {
                    push_unique_q(format!("{title_str} {ep_std}"));
                    if include_x_ep {
                        push_unique_q(format!("{title_str} {ep_x}"));
                    }
                } else {
                    if let Some(year) = item.year {
                        push_unique_q(format!("{title_str} {year}"));
                    }
                    push_unique_q(title_str.to_string());
                }
            };

            add_title_variants(clean_item_title, true);
            if let Some(ref orig) = item.original_title {
                if !orig.is_empty() && !orig.eq_ignore_ascii_case(&item.title) {
                    add_title_variants(orig, is_ep);
                }
            }
            for es_t in crate::services::scorer::spanish_title_search_variants(
                &item.title,
                item.original_title.as_deref(),
            ) {
                add_title_variants(&es_t, false);
            }
            for alt_title in &ext_details.alternative_titles {
                add_title_variants(alt_title, false);
            }
            if !is_ep && item.title.contains(':') {
                let parts: Vec<&str> = item.title.split(':').collect();
                if parts.len() >= 2 {
                    let prefix = parts[0].trim();
                    let suffix = parts[1].trim();
                    if !prefix.is_empty() {
                        add_title_variants(prefix, false);
                    }
                    if !suffix.is_empty() {
                        add_title_variants(suffix, false);
                    }
                }
            }
            // Respaldo sin coordenadas de episodio por si el buscador manual de serie completa lo necesita
            if is_ep {
                push_unique_q(clean_item_title.to_string());
            }
        }
        let ctx = Some((
            item.title,
            item.original_title,
            ext_details.alternative_titles,
            item.year,
        ));
        (
            q_list,
            item.media_type == "movie",
            item.quality_profile,
            ctx,
        )
    } else if !query_param.is_empty() {
        let is_m = params["isMovie"].as_bool().unwrap_or(true);
        (
            vec![query_param.to_string()],
            is_m,
            "1080p-es".to_string(),
            None,
        )
    } else {
        return Err(JsonRpcError::invalid_params(
            "Must provide either 'mediaId' or 'query'",
        ));
    };

    /// Número mínimo de candidatos válidos para detener búsquedas de respaldo adicionales.
    const MIN_VALID_RELEASES_EARLY_STOP: usize = 3;

    let preview_queries = queries
        .iter()
        .take(3)
        .map(|q| format!("«{q}»"))
        .collect::<Vec<_>>()
        .join(", ");
    let extra_queries = queries.len().saturating_sub(3);
    let preview_suffix = if extra_queries > 0 {
        format!(" (+{extra_queries} más)")
    } else {
        String::new()
    };
    emit_releases_progress(
        state,
        search_id,
        media_id,
        "prepare",
        "QUERY",
        &format!("{} variante(s) de consulta preparadas", queries.len()),
        &format!("{preview_queries}{preview_suffix}"),
        RELEASES_PROGRESS_PREPARE_PCT,
        Some(json!({
            "totalQueries": queries.len(),
            "strictCastilian": strict_castilian,
        })),
    );

    let aggregator = crate::services::IndexerAggregator::new();
    let mut all_releases = Vec::new();
    let mut seen_links = std::collections::HashSet::new();
    let mut valid_candidates_found = 0usize;
    let total_queries = queries.len().max(1);

    for (q_idx, q) in queries.iter().enumerate() {
        if q_idx >= 2 && valid_candidates_found >= MIN_VALID_RELEASES_EARLY_STOP {
            emit_releases_progress(
                state,
                search_id,
                media_id,
                "early_stop",
                "OK",
                "Búsqueda acortada por suficiencia de resultados",
                &format!(
                    "{valid_candidates_found} candidatos válidos ya encontrados tras {q_idx} consultas"
                ),
                RELEASES_PROGRESS_SEARCH_START_PCT + RELEASES_PROGRESS_SEARCH_SPAN_PCT,
                Some(json!({
                    "validSoFar": valid_candidates_found,
                    "totalSoFar": all_releases.len(),
                })),
            );
            break;
        }
        let step_pct = RELEASES_PROGRESS_SEARCH_START_PCT
            + ((q_idx * usize::from(RELEASES_PROGRESS_SEARCH_SPAN_PCT)) / total_queries) as u8;
        emit_releases_progress(
            state,
            search_id,
            media_id,
            "query",
            "BUSCAR",
            &format!("Consulta {}/{}: «{}»", q_idx + 1, queries.len(), q),
            "Consultando Kad DHT, servidor eD2k e indexadores Torznab en paralelo…",
            step_pct,
            Some(json!({
                "queryIndex": q_idx + 1,
                "totalQueries": queries.len(),
                "validSoFar": valid_candidates_found,
                "totalSoFar": all_releases.len(),
            })),
        );

        let rels = aggregator
            .search_all(state, q, is_movie, &quality_profile)
            .await;
        let mut new_ed2k = 0usize;
        let mut new_torrent = 0usize;
        for mut r in rels {
            if seen_links.insert(r.link.clone()) {
                if r.protocol == "torrent" {
                    new_torrent += 1;
                } else {
                    new_ed2k += 1;
                }
                if !r.is_rejected {
                    if let Some((ref exp_title, ref exp_orig, ref alts, exp_year)) = item_ctx {
                        let alt_refs: Vec<&str> = alts.iter().map(|s| s.as_str()).collect();
                        let matches = if is_movie {
                            crate::services::scorer::matches_release_with_alts(
                                &r.title,
                                exp_title,
                                exp_orig.as_deref(),
                                &alt_refs,
                                exp_year,
                                true,
                                None,
                            )
                        } else if let Some(coords) = ep_coords {
                            query_param.is_empty()
                                && !crate::services::scorer::matches_release_with_alts(
                                    &r.title,
                                    exp_title,
                                    exp_orig.as_deref(),
                                    &alt_refs,
                                    exp_year,
                                    false,
                                    Some(coords),
                                )
                        } else {
                            true
                        };
                        let should_reject = if is_movie {
                            !matches
                        } else {
                            ep_coords.is_some() && matches
                        };
                        if should_reject {
                            r.is_rejected = true;
                            r.score = -500;
                            r.rejection_reason = Some(format!(
                                "No coincide con '{}'{}",
                                exp_title,
                                exp_year.map(|y| format!(" ({y})")).unwrap_or_default()
                            ));
                        }
                    }
                }
                if !r.is_rejected {
                    let passes_strict = !strict_castilian
                        || matches!(
                            crate::services::scorer::castilian_confidence_level(&r),
                            "verified" | "dual" | "possible"
                        );
                    if passes_strict {
                        valid_candidates_found += 1;
                    }
                }
                all_releases.push(r);
            }
        }
        let done_pct = RELEASES_PROGRESS_SEARCH_START_PCT
            + (((q_idx + 1) * usize::from(RELEASES_PROGRESS_SEARCH_SPAN_PCT)) / total_queries)
                as u8;
        emit_releases_progress(
            state,
            search_id,
            media_id,
            "query_done",
            "RESPUESTA",
            &format!("«{q}» → {} nuevos", new_ed2k + new_torrent),
            &format!(
                "{new_ed2k} eD2k/Kad · {new_torrent} Torznab · {valid_candidates_found} válidos acumulados"
            ),
            done_pct,
            Some(json!({
                "queryIndex": q_idx + 1,
                "totalQueries": queries.len(),
                "newEd2k": new_ed2k,
                "newTorrent": new_torrent,
                "validSoFar": valid_candidates_found,
                "totalSoFar": all_releases.len(),
            })),
        );
    }

    if strict_castilian {
        let before_filter = all_releases.iter().filter(|r| !r.is_rejected).count();
        crate::services::scorer::apply_strict_castilian_filter(&mut all_releases);
        let after_filter = all_releases.iter().filter(|r| !r.is_rejected).count();
        let discarded = before_filter.saturating_sub(after_filter);
        emit_releases_progress(
            state,
            search_id,
            media_id,
            "filter",
            "FILTRO",
            "Filtro de audio verificado (castellano)",
            &format!("{after_filter} válidos · {discarded} descartados por idioma"),
            RELEASES_PROGRESS_FILTER_PCT,
            Some(json!({
                "validAfterFilter": after_filter,
                "discardedByLanguage": discarded,
            })),
        );
    }

    let ag_state = crate::services::AutoGrabber::load_state(state).await;
    let target_id = episode_id.unwrap_or(media_id);

    let mut enriched: Vec<(i32, u64, Value)> = Vec::with_capacity(all_releases.len());
    let mut blacklisted_count = 0usize;
    let mut valid_final = 0usize;
    for mut r in all_releases {
        let is_blacklisted =
            !target_id.is_empty() && ag_state.is_release_blacklisted(target_id, &r.hash, &r.title);
        if is_blacklisted {
            blacklisted_count += 1;
        }
        if is_blacklisted && strict_castilian && !r.is_rejected {
            r.is_rejected = true;
            r.score = -999;
            r.rejection_reason = Some("Descartada previamente (lista negra)".to_string());
        }
        if !r.is_rejected && !is_blacklisted {
            valid_final += 1;
        }
        let confidence = crate::services::scorer::castilian_confidence_level(&r);
        let sort_score = r.score;
        let sort_sources = r.sources;
        if let Ok(mut val) = serde_json::to_value(&r) {
            if let Some(obj) = val.as_object_mut() {
                obj.insert("castilianConfidence".to_string(), json!(confidence));
                obj.insert("isBlacklisted".to_string(), json!(is_blacklisted));
            }
            enriched.push((sort_score, sort_sources, val));
        }
    }

    enriched.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let rejected_final = enriched.len().saturating_sub(valid_final);
    let bl_note = if blacklisted_count > 0 {
        format!(" · {blacklisted_count} en lista negra")
    } else {
        String::new()
    };
    emit_releases_progress(
        state,
        search_id,
        media_id,
        "done",
        "LISTO",
        &format!("Clasificación completada ({} candidatos)", enriched.len()),
        &format!("{valid_final} válidos · {rejected_final} descartados{bl_note}"),
        100,
        Some(json!({
            "total": enriched.len(),
            "valid": valid_final,
            "rejected": rejected_final,
            "blacklisted": blacklisted_count,
        })),
    );
    let result_vals: Vec<Value> = enriched.into_iter().map(|(_, _, v)| v).collect();

    Ok(Value::Array(result_vals))
}

/// Extrae una cadena obligatoria desde un objeto JSON de lanzamiento.
fn extract_release_str(
    obj: &serde_json::Map<String, Value>,
    field: &str,
) -> Result<String, JsonRpcError> {
    obj.get(field)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| {
            JsonRpcError::invalid_params(&format!("Invalid release object: missing '{field}'"))
        })
}

/// Construye `ScoredRelease` extrayendo explícitamente cada campo desde JSON.
fn parse_scored_release(
    val: &Value,
) -> Result<crate::services::scorer::ScoredRelease, JsonRpcError> {
    let obj = val.as_object().ok_or_else(|| {
        JsonRpcError::invalid_params("Invalid release object: expected JSON object")
    })?;

    let size_bytes = obj
        .get("sizeBytes")
        .and_then(Value::as_u64)
        .ok_or_else(|| {
            JsonRpcError::invalid_params("Invalid release object: missing 'sizeBytes'")
        })?;
    let sources = obj
        .get("sources")
        .and_then(Value::as_u64)
        .ok_or_else(|| JsonRpcError::invalid_params("Invalid release object: missing 'sources'"))?;
    let score_raw = obj
        .get("score")
        .and_then(Value::as_i64)
        .ok_or_else(|| JsonRpcError::invalid_params("Invalid release object: missing 'score'"))?;
    let score = i32::try_from(score_raw).map_err(|_| {
        JsonRpcError::invalid_params("Invalid release object: out-of-range 'score'")
    })?;
    let is_rejected = obj
        .get("isRejected")
        .and_then(Value::as_bool)
        .ok_or_else(|| {
            JsonRpcError::invalid_params("Invalid release object: missing 'isRejected'")
        })?;
    let rejection_reason = match obj.get("rejectionReason") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => {
            return Err(JsonRpcError::invalid_params(
                "Invalid release object: invalid 'rejectionReason'",
            ))
        }
    };

    Ok(crate::services::scorer::ScoredRelease {
        title: extract_release_str(obj, "title")?,
        protocol: extract_release_str(obj, "protocol")?,
        link: extract_release_str(obj, "link")?,
        hash: extract_release_str(obj, "hash")?,
        size_bytes,
        sources,
        score,
        quality: extract_release_str(obj, "quality")?,
        language: extract_release_str(obj, "language")?,
        is_rejected,
        rejection_reason,
        indexer_name: extract_release_str(obj, "indexerName")?,
    })
}

/// Descarga manualmente un candidato de lanzamiento específico para un elemento multimedia o episodio
pub async fn handle_media_grab_release(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let params = params.ok_or_else(|| JsonRpcError::invalid_params("Missing params object"))?;
    let media_id = params["mediaId"]
        .as_str()
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'mediaId' parameter"))?;
    let episode_id = params["episodeId"].as_str().filter(|s| !s.is_empty());
    let blacklist_current = params["blacklistCurrent"].as_bool().unwrap_or(false);
    let release = parse_scored_release(&params["release"])?;

    if blacklist_current {
        let mut ag_state = crate::services::AutoGrabber::load_state(state).await;
        crate::services::AutoGrabber::blacklist_current_for_target(
            state,
            &mut ag_state,
            media_id,
            episode_id,
            None,
            crate::services::auto_grabber::WRONG_LANGUAGE_REASON,
            true,
        )
        .await
        .map_err(JsonRpcError::business)?;
        crate::services::AutoGrabber::save_state(state, &ag_state).await;
    }

    match crate::services::AutoGrabber::grab_release_for_target(
        state, media_id, episode_id, &release,
    )
    .await
    {
        Ok(dl_id) => Ok(json!({ "success": true, "downloadId": dl_id })),
        Err(e) => Err(JsonRpcError::business(e)),
    }
}

/// Descarta la versión actual por idioma incorrecto y busca o descarga la siguiente recomendación
/// en Castellano de España, manteniendo intacto el archivo actual en disco hasta completar el reemplazo.
pub async fn handle_media_replace_wrong_language(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    let params = params.ok_or_else(|| JsonRpcError::invalid_params("Missing params object"))?;
    let media_id = params["mediaId"]
        .as_str()
        .ok_or_else(|| JsonRpcError::invalid_params("Missing 'mediaId' parameter"))?;
    let episode_id = params["episodeId"].as_str().filter(|s| !s.is_empty());
    let season_number = params["seasonNumber"].as_u64().map(|n| n as u32);
    let auto_grab = params["autoGrab"].as_bool().unwrap_or(true);
    let cancel_active_download = params["cancelActiveDownload"].as_bool().unwrap_or(true);

    let aggregator = crate::services::IndexerAggregator::new();
    crate::services::AutoGrabber::replace_wrong_language(
        state,
        &aggregator,
        media_id,
        episode_id,
        season_number,
        auto_grab,
        cancel_active_download,
    )
    .await
    .map_err(JsonRpcError::business)
}

/// Desencadena una pasada bajo demanda del programador de auto-descarga (global o para un medio/episodio/lista negra específico)
pub async fn handle_media_auto_grab(
    state: &AppState,
    params: Option<Value>,
) -> Result<Value, JsonRpcError> {
    if let Some(ref p) = params {
        if let Some(clear_id) = p["clearBlacklistId"].as_str() {
            if !clear_id.is_empty() {
                return Ok(crate::services::AutoGrabber::clear_blacklist(state, clear_id).await);
            }
        }
        if let Some(media_id) = p["mediaId"].as_str() {
            if !media_id.is_empty() {
                let ep_id = p["episodeId"].as_str().filter(|s| !s.is_empty());
                let season_num = p["seasonNumber"].as_u64().map(|n| n as u32);
                let aggregator = crate::services::IndexerAggregator::new();
                return crate::services::AutoGrabber::grab_for_media_id(
                    state,
                    &aggregator,
                    media_id,
                    ep_id,
                    season_num,
                )
                .await
                .map_err(JsonRpcError::business);
            }
        }
    }
    let force = params
        .as_ref()
        .and_then(|p| p.get("force").and_then(|v| v.as_bool()))
        .unwrap_or(true);
    let include_upgrades = params
        .as_ref()
        .and_then(|p| p.get("includeUpgrades").and_then(|v| v.as_bool()))
        .unwrap_or(!force);
    let aggregator = crate::services::IndexerAggregator::new();
    let res = crate::services::AutoGrabber::run_auto_grab_round_with_options(
        state,
        &aggregator,
        force,
        include_upgrades,
    )
    .await;
    Ok(res)
}
