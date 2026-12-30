// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

use super::types::{
    DeviceCodeResponse, ScrobbleAction, TraktEpisodeScrobbleBody, TraktEpisodeSpec, TraktIds,
    TraktMovieRef, TraktMovieScrobbleBody, TraktShowRef, TraktWatchlistEntry,
};
use super::TraktService;

#[test]
fn resolve_scrobble_action_respects_threshold_and_pause() {
    assert_eq!(
        TraktService::resolve_scrobble_action(15.0, false, false),
        ScrobbleAction::Start
    );
    assert_eq!(
        TraktService::resolve_scrobble_action(45.0, true, false),
        ScrobbleAction::Pause
    );
    assert_eq!(
        TraktService::resolve_scrobble_action(80.0, false, false),
        ScrobbleAction::Stop
    );
    assert_eq!(
        TraktService::resolve_scrobble_action(95.0, true, false),
        ScrobbleAction::Stop
    );
    assert_eq!(
        TraktService::resolve_scrobble_action(10.0, false, true),
        ScrobbleAction::Stop
    );
}

#[test]
fn trakt_scrobble_payloads_serialize_expected_json() {
    let movie_body = TraktMovieScrobbleBody {
        movie: TraktMovieRef {
            title: Some("Breeder".to_string()),
            year: Some(2026),
            ids: TraktIds {
                tmdb: Some(1496696),
                imdb: Some("tt9213874".to_string()),
                ..Default::default()
            },
        },
        progress: 87.5,
    };
    let val = serde_json::to_value(&movie_body).expect("serialización película");
    assert_eq!(val["movie"]["ids"]["tmdb"], 1496696);
    assert_eq!(val["movie"]["ids"]["imdb"], "tt9213874");
    assert_eq!(val["progress"], 87.5);

    let ep_body = TraktEpisodeScrobbleBody {
        show: TraktShowRef {
            title: Some("Breaking Bad".to_string()),
            year: Some(2008),
            ids: TraktIds {
                tvdb: Some(81189),
                ..Default::default()
            },
        },
        episode: TraktEpisodeSpec {
            season: 1,
            number: 1,
        },
        progress: 50.0,
    };
    let ep_val = serde_json::to_value(&ep_body).expect("serialización episodio");
    assert_eq!(ep_val["show"]["ids"]["tvdb"], 81189);
    assert_eq!(ep_val["episode"]["season"], 1);
    assert_eq!(ep_val["episode"]["number"], 1);
}

#[test]
fn trakt_device_and_watchlist_deserialization_works_offline() {
    let dev_json = r#"{
        "device_code": "d9c126a77c0321b8096d8351c0b33b62",
        "user_code": "5055CC52",
        "verification_url": "https://trakt.tv/activate",
        "expires_in": 600,
        "interval": 5
    }"#;
    let dev: DeviceCodeResponse = serde_json::from_str(dev_json).expect("parse device_code");
    assert_eq!(dev.user_code, "5055CC52");
    assert_eq!(dev.interval, 5);

    let wl_json = r#"[{
        "rank": 1,
        "type": "movie",
        "movie": {
            "title": "El criadero",
            "year": 2026,
            "ids": { "tmdb": 1496696, "imdb": "tt9213874" }
        }
    }]"#;
    let wl: Vec<TraktWatchlistEntry> = serde_json::from_str(wl_json).expect("parse watchlist");
    assert_eq!(wl.len(), 1);
    assert_eq!(wl[0].movie.as_ref().unwrap().ids.tmdb, Some(1496696));
}
