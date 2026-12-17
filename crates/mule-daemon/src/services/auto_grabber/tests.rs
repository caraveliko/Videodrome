// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

use super::*;

#[test]
fn test_blacklist_release_matches_hash_and_normalized_title() {
    let mut ag_state = AutoGrabberState::default();
    let target_id = "media-123";
    let now = 1_700_000_000_000;

    ag_state.blacklist_release(
        target_id,
        Some("abc123def"),
        "Pelicula.Ejemplo.(2024).1080p.Latino.mkv",
        WRONG_LANGUAGE_REASON,
        now,
    );

    assert!(ag_state.is_release_blacklisted(target_id, "ABC123DEF", "Otro.Nombre.mkv"));
    assert!(ag_state.is_release_blacklisted(
        target_id,
        "otrohash999",
        "Pelicula Ejemplo (2024) 1080p Latino mkv"
    ));
    assert!(!ag_state.is_release_blacklisted(
        target_id,
        "otrohash999",
        "Pelicula.Ejemplo.(2024).1080p.Castellano.mkv"
    ));

    // Sin hash conocido: genera clave sintética y sigue bloqueando por título normalizado
    ag_state.blacklist_release(
        "ep-456",
        None,
        "Mi.Serie.S01E01.720p.English.mkv",
        WRONG_LANGUAGE_REASON,
        now,
    );
    assert!(ag_state.is_release_blacklisted("ep-456", "", "Mi Serie S01E01 720p English mkv"));
}

#[test]
fn test_prune_expired_blacklists_keeps_language_and_expires_stalls() {
    let mut ag_state = AutoGrabberState::default();
    let t0 = 1_700_000_000_000i64;

    ag_state.blacklist_hash(
        "ep-1",
        "hash_stall_old",
        "Naruto.01x005.Castellano.mkv",
        "Estancada (0% y 0 fuentes en eD2K durante >45 min)",
        t0,
    );
    ag_state.blacklist_hash(
        "ep-1",
        "hash_wrong_lang_old",
        "Naruto.01x005.Latino.mkv",
        WRONG_LANGUAGE_REASON,
        t0,
    );
    ag_state.blacklist_hash(
        "ep-2",
        "hash_stall_recent",
        "Naruto.01x006.Castellano.mkv",
        "Estancada (0 bytes sin cola activa en eD2K durante >4 h)",
        t0 + STALL_BLACKLIST_TTL_MS - 60_000,
    );

    let now = t0 + STALL_BLACKLIST_TTL_MS + 1_000;
    let pruned = ag_state.prune_expired_blacklists(now, STALL_BLACKLIST_TTL_MS);
    assert_eq!(pruned, 1);
    assert!(!ag_state.is_hash_blacklisted("ep-1", "hash_stall_old"));
    assert!(ag_state.is_hash_blacklisted("ep-1", "hash_wrong_lang_old"));
    assert!(ag_state.is_hash_blacklisted("ep-2", "hash_stall_recent"));
}

#[test]
fn test_skips_sd_pack_when_hd_episodes_exist_in_pool() {
    let item = MediaItem {
        id: "sp-id".to_string(),
        media_type: "tv".to_string(),
        title: "South Park".to_string(),
        original_title: None,
        year: Some(1997),
        overview: None,
        poster_path: None,
        backdrop_path: None,
        status: "downloading".to_string(),
        quality_profile: "1080p-es".to_string(),
        monitored: true,
        root_folder: "/tmp".to_string(),
        tmdb_id: None,
        tvdb_id: None,
        imdb_id: None,
        file_path: None,
        download_id: None,
        original_release_name: None,
        release_date: None,
        digital_release_date: None,
        release_status: None,
        created_at: 0,
        updated_at: 0,
    };
    let sd_pack = ScoredRelease {
        title: "South Park 5 [By Macleod].avi".to_string(),
        protocol: "torrent".to_string(),
        link: "magnet:?xt=urn:btih:2e1e7671d0d22a1959c96a0f1dae2baa5e953837".to_string(),
        hash: "2e1e7671d0d22a1959c96a0f1dae2baa5e953837".to_string(),
        size_bytes: 2_100_000_000,
        sources: 2,
        indexer_name: "BT/apibay".to_string(),
        quality: "SD".to_string(),
        language: "Castellano".to_string(),
        score: 84,
        is_rejected: false,
        rejection_reason: None,
    };
    let ep1 = evaluate_release(
        "South.Park.S05E01.WEB-DL.1080p.Castellano.mkv",
        "ed2k",
        "ed2k://|file|ep1|1000000|aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa|/",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        500_000_000,
        5,
        "eD2k/Kad",
        false,
        "1080p-es",
        "es",
    );
    let ep2 = evaluate_release(
        "South.Park.S05E02.WEB-DL.1080p.Castellano.mkv",
        "ed2k",
        "ed2k://|file|ep2|1000000|bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb|/",
        "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        500_000_000,
        5,
        "eD2k/Kad",
        false,
        "1080p-es",
        "es",
    );

    assert_eq!(
        series::should_skip_sd_pack_for_hd_pool("1080p-es", &sd_pack, &[], &item, &[], 5),
        0
    );
    assert!(
        series::should_skip_sd_pack_for_hd_pool(
            "1080p-es",
            &sd_pack,
            &[ep1.clone(), ep2.clone()],
            &item,
            &[],
            5
        ) >= 2
    );

    let mut hd_pack = sd_pack.clone();
    hd_pack.quality = "1080p".to_string();
    assert_eq!(
        series::should_skip_sd_pack_for_hd_pool("1080p-es", &hd_pack, &[ep1, ep2], &item, &[], 5),
        0
    );
}

fn make_test_episode(
    id: &str,
    season: u32,
    ep: u32,
    status: &str,
    air_date: Option<&str>,
) -> EpisodeItem {
    EpisodeItem {
        id: id.to_string(),
        media_id: "series-1".to_string(),
        season_number: season,
        episode_number: ep,
        title: format!("Ep {ep}"),
        air_date: air_date.map(str::to_string),
        status: status.to_string(),
        monitored: true,
        file_path: None,
        original_release_name: None,
        download_id: None,
        created_at: 0,
        updated_at: 0,
    }
}

#[test]
fn test_summarize_series_queue_need_distinguishes_finale_and_cooldown() {
    let item = MediaItem {
        id: "series-1".to_string(),
        media_type: "tv".to_string(),
        tmdb_id: Some(1),
        imdb_id: None,
        tvdb_id: None,
        title: "Serie Test".to_string(),
        original_title: None,
        year: Some(2020),
        overview: None,
        poster_path: None,
        backdrop_path: None,
        quality_profile: "1080p-es".to_string(),
        root_folder: String::new(),
        monitored: true,
        status: "downloading".to_string(),
        file_path: None,
        original_release_name: None,
        release_date: None,
        digital_release_date: None,
        release_status: None,
        download_id: None,
        created_at: 0,
        updated_at: 0,
    };
    let now = 1_000_000i64;
    let today = "2026-12-09";
    let ag_state = AutoGrabberState::default();

    // Caso 1: 2 descargando y 1 episodio ya emitido en 'wanted' -> necesita rellenado
    let eps_needs_refill = vec![
        make_test_episode("e1", 2, 1, "downloading", Some("2025-01-01")),
        make_test_episode("e2", 2, 2, "downloading", Some("2025-01-08")),
        make_test_episode("e3", 2, 3, "wanted", Some("2025-01-15")),
    ];
    assert_eq!(
        series::summarize_series_queue_need(&item, &eps_needs_refill, &ag_state, today, 2026, now),
        (2, true)
    );

    // Caso 2: final de serie / última temporada: 2 descargando, el resto completados o futuros -> NO rellenar
    let eps_finale_or_future = vec![
        make_test_episode("e1", 5, 8, "completed", Some("2026-11-01")),
        make_test_episode("e2", 5, 9, "downloading", Some("2026-12-01")),
        make_test_episode("e3", 5, 10, "downloading", Some("2026-12-08")),
        make_test_episode("e4", 5, 11, "wanted", Some("2026-12-16")),
    ];
    assert_eq!(
        series::summarize_series_queue_need(
            &item,
            &eps_finale_or_future,
            &ag_state,
            today,
            2026,
            now
        ),
        (2, false)
    );

    // Caso 3: hay episodio emitido en 'wanted', pero está en cooldown por búsqueda vacía reciente -> NO rellenar
    let mut ag_cooldown = AutoGrabberState::default();
    ag_cooldown.diagnostics.insert(
        "e3".to_string(),
        GrabDiagnostic {
            next_eligible_search_ms: now + 60_000,
            ..Default::default()
        },
    );
    assert_eq!(
        series::summarize_series_queue_need(
            &item,
            &eps_needs_refill,
            &ag_cooldown,
            today,
            2026,
            now
        ),
        (2, false)
    );
}

#[test]
fn test_episode_search_query_rounds_and_strong_hit_early_exit() {
    let alts = ["Los diarios de la boticaria", "Kusuriya no Hitorigoto"];
    let (primary, fallback) = series::build_episode_search_query_rounds(
        "The Apothecary Diaries",
        2,
        7,
        Some(31),
        &[],
        &alts,
    );

    assert_eq!(
        primary,
        vec![
            "The Apothecary Diaries S02E07".to_string(),
            "The Apothecary Diaries 2x07".to_string(),
            "The Apothecary Diaries 031".to_string(),
            "Los diarios de la boticaria 2x07".to_string(),
        ]
    );
    assert!(fallback.contains(&"The Apothecary Diaries Cap.207".to_string()));
    assert!(fallback.contains(&"The Apothecary Diaries 1x31".to_string()));
    assert!(fallback.contains(&"Los diarios de la boticaria S02E07".to_string()));
    assert!(fallback.contains(&"Kusuriya no Hitorigoto 2x07".to_string()));
    // Sin duplicados entre ronda primaria y de respaldo
    for q in &primary {
        assert!(!fallback.iter().any(|f| f.eq_ignore_ascii_case(q)));
    }

    let item = MediaItem {
        id: "series-apo".to_string(),
        media_type: "tv".to_string(),
        tmdb_id: Some(220542),
        imdb_id: None,
        tvdb_id: Some(431162),
        title: "The Apothecary Diaries".to_string(),
        original_title: None,
        year: Some(2023),
        overview: None,
        poster_path: None,
        backdrop_path: None,
        quality_profile: "1080p-es".to_string(),
        root_folder: String::new(),
        monitored: true,
        status: "downloading".to_string(),
        file_path: None,
        original_release_name: None,
        release_date: None,
        digital_release_date: None,
        release_status: None,
        download_id: None,
        created_at: 0,
        updated_at: 0,
    };
    let ag_state = AutoGrabberState::default();

    // Un candidato VOSE con puntuación < 80 NO debe activar la parada temprana
    let weak_vose = vec![ScoredRelease {
        title: "[Erai-raws] Kusuriya no Hitorigoto 2nd Season - 07 [1080p][MultiSub].mkv"
            .to_string(),
        protocol: "ed2k".to_string(),
        link: "ed2k://|file|a|100|11111111111111111111111111111111|/".to_string(),
        hash: "11111111111111111111111111111111".to_string(),
        size_bytes: 500_000_000,
        sources: 2,
        score: 75,
        quality: "1080p".to_string(),
        language: "VOSE".to_string(),
        is_rejected: false,
        rejection_reason: None,
        indexer_name: "eD2k/Kad".to_string(),
    }];
    assert!(!series::is_strong_episode_hit(
        &weak_vose,
        &item,
        &alts,
        "ep-2-7",
        2,
        7,
        Some(31),
        &ag_state,
    ));

    // Un candidato Castellano 1080p con score >= 80 SÍ activa la parada temprana
    let strong_es = vec![ScoredRelease {
        title:
            "Los.Diarios.De.La.Boticaria.2x07.El.templo.(Spa-Jap-Spanishsub).1080.HEVC.by.nara.mkv"
                .to_string(),
        protocol: "ed2k".to_string(),
        link: "ed2k://|file|b|100|22222222222222222222222222222222|/".to_string(),
        hash: "22222222222222222222222222222222".to_string(),
        size_bytes: 200_000_000,
        sources: 3,
        score: 185,
        quality: "1080p".to_string(),
        language: "Castellano".to_string(),
        is_rejected: false,
        rejection_reason: None,
        indexer_name: "eD2k/Server+Kad".to_string(),
    }];
    assert!(series::is_strong_episode_hit(
        &strong_es,
        &item,
        &alts,
        "ep-2-7",
        2,
        7,
        Some(31),
        &ag_state,
    ));
}

#[test]
fn test_undated_episode_eligibility_skips_ongoing_or_future_seasons() {
    let item = MediaItem {
        id: "series-apothecary".to_string(),
        media_type: "tv".to_string(),
        tmdb_id: Some(220542),
        imdb_id: None,
        tvdb_id: Some(431162),
        title: "The Apothecary Diaries".to_string(),
        original_title: None,
        year: Some(2023),
        overview: None,
        poster_path: None,
        backdrop_path: None,
        quality_profile: "1080p-es".to_string(),
        root_folder: String::new(),
        monitored: true,
        status: "downloading".to_string(),
        file_path: None,
        original_release_name: None,
        release_date: None,
        digital_release_date: None,
        release_status: None,
        download_id: None,
        created_at: 0,
        updated_at: 0,
    };
    let ag_state = AutoGrabberState::default();
    let now = 1_000_000i64;

    let ep_s01e04 = make_test_episode("s1e4", 1, 4, "completed", Some("2023-11-12"));
    let ep_s01e05_undated = make_test_episode("s1e5", 1, 5, "wanted", None);
    let ep_s03e11 = make_test_episode("s3e11", 3, 11, "completed", Some("2026-12-11"));
    let ep_s03e12_future = make_test_episode("s3e12", 3, 12, "wanted", Some("2026-12-18"));
    let ep_s03e13_undated = make_test_episode("s3e13", 3, 13, "wanted", None);
    let ep_s04e01_undated = make_test_episode("s4e1", 4, 1, "wanted", None);

    // 1. Serie de 2023 con S03E12 futuro (2026-12-18) y S03E13 sin fecha: hoy 2026-12-16 no debe buscarse S03E13
    let eps_ongoing = vec![
        ep_s03e11.clone(),
        ep_s03e12_future.clone(),
        ep_s03e13_undated.clone(),
    ];
    assert!(!series::is_episode_eligible_for_search(
        &ep_s03e13_undated,
        &item,
        &eps_ongoing,
        &ag_state,
        "2026-12-16",
        2026,
        now,
        false,
    ));
    assert_eq!(
        series::summarize_series_queue_need(
            &item,
            &eps_ongoing,
            &ag_state,
            "2026-12-16",
            2026,
            now
        ),
        (0, false)
    );

    // 2. El 2026-12-19 ya se emitió S03E12 (año 2026 >= current_year), pero S03E13 sigue sin fecha -> sigue siendo TBA
    assert!(!series::is_episode_eligible_for_search(
        &ep_s03e13_undated,
        &item,
        &eps_ongoing,
        &ag_state,
        "2026-12-19",
        2026,
        now,
        false,
    ));

    // 3. Temporada 4 anunciada sin fechas mientras S03E12 es futuro -> tampoco es elegible
    let eps_with_s4 = vec![
        ep_s03e11,
        ep_s03e12_future.clone(),
        ep_s03e13_undated,
        ep_s04e01_undated.clone(),
    ];
    assert!(!series::is_episode_eligible_for_search(
        &ep_s04e01_undated,
        &item,
        &eps_with_s4,
        &ag_state,
        "2026-12-16",
        2026,
        now,
        false,
    ));

    // 4. Un episodio sin fecha de una temporada pasada (S01E05 tras S01E04 de 2023) sí es elegible aunque haya S03E12 futuro
    let eps_with_old_gap = vec![ep_s01e04, ep_s01e05_undated.clone(), ep_s03e12_future];
    assert!(series::is_episode_eligible_for_search(
        &ep_s01e05_undated,
        &item,
        &eps_with_old_gap,
        &ag_state,
        "2026-12-16",
        2026,
        now,
        false,
    ));
}
