// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Pruebas de integración en loopback para los subcomandos de dominio de `mule-cli`.

use mule_cli::client::resolve_connection;
use mule_cli::commands::downloads::{execute_downloads, DownloadsAction};
use mule_cli::commands::identity::{
    execute_credits, execute_friends, execute_identity, CreditsAction, FriendsAction,
    IdentityAction,
};
use mule_cli::commands::kad::{execute_kad, KadAction};
use mule_cli::commands::media::{execute_media, MediaAction};
use mule_cli::commands::network::{execute_network, NetworkAction};
use mule_cli::commands::servers::{execute_servers, ServersAction};
use mule_cli::commands::system::{execute_system, SystemAction};
use mule_cli::output::{format_bytes, format_eta, format_speed, progress_bar};
use mule_test_support::spawn_test_daemon;

#[test]
fn test_output_formatting_helpers() {
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(2048), "2.0 KiB");
    assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MiB");
    assert_eq!(format_speed(1024 * 1024), "1.00 MiB/s");
    assert_eq!(format_eta(None), "—");
    assert_eq!(format_eta(Some(65)), "1m05s");
    assert_eq!(progress_bar(50.0, 10), "█████░░░░░");
}

#[tokio::test]
async fn test_cli_domain_commands_loopback() {
    let (addr, token, tmp) =
        spawn_test_daemon("cli_domain_secret_0123456789abcdef0123456789abcdef0123456789abcdef")
            .await;
    let base_url = format!("http://{addr}");
    let conn = resolve_connection(Some(&base_url), Some(&token), None, tmp.path())
        .expect("resolver conexión");

    execute_system(&conn, SystemAction::Status, true)
        .await
        .expect("system status");
    execute_system(&conn, SystemAction::DiskSpace, true)
        .await
        .expect("system disk-space");
    execute_downloads(&conn, DownloadsAction::List { watch: false }, true)
        .await
        .expect("downloads list");
    execute_servers(&conn, ServersAction::List, true)
        .await
        .expect("servers list");
    execute_kad(&conn, KadAction::Status, true)
        .await
        .expect("kad status");
    execute_network(&conn, NetworkAction::Policy, true)
        .await
        .expect("network policy");
    execute_network(&conn, NetworkAction::Limits, true)
        .await
        .expect("network limits");
    execute_media(&conn, MediaAction::List { media_type: None }, true)
        .await
        .expect("media list");
    execute_media(&conn, MediaAction::Stats, true)
        .await
        .expect("media stats");
    execute_identity(&conn, IdentityAction::Status, true)
        .await
        .expect("identity status");
    execute_credits(&conn, CreditsAction::Stats, true)
        .await
        .expect("credits stats");
    execute_friends(&conn, FriendsAction::List, true)
        .await
        .expect("friends list");
}
