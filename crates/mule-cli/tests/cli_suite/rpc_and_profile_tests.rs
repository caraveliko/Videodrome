// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Pruebas de integración en loopback para `mule-cli rpc`, `mule-cli profile` y `DaemonWsClient`.

use mule_cli::client::{resolve_connection, DaemonWsClient, ProfileStore};
use mule_cli::commands::profile::{run_profile, ProfileAction};
use mule_cli::commands::rpc::execute_rpc;
use mule_test_support::spawn_test_daemon;
use serde_json::json;
use tempfile::tempdir;

#[test]
fn test_cli_profile_lifecycle_and_connection_resolution() {
    let tmp = tempdir().expect("directorio temporal");

    run_profile(
        tmp.path(),
        ProfileAction::Set {
            name: "rpi".to_string(),
            url: "http://192.168.1.50:4660/".to_string(),
            token: Some("tok_rpi_123".to_string()),
        },
        false,
    )
    .expect("guardar perfil rpi");

    let store = ProfileStore::load(tmp.path()).expect("cargar perfiles");
    let prof = store.profiles.get("rpi").expect("perfil rpi presente");
    assert_eq!(prof.url, "http://192.168.1.50:4660");
    assert_eq!(prof.token.as_deref(), Some("tok_rpi_123"));

    let conn =
        resolve_connection(None, None, Some("rpi"), tmp.path()).expect("resolver conexión rpi");
    assert_eq!(conn.base_url, "http://192.168.1.50:4660");
    assert_eq!(conn.token.as_deref(), Some("tok_rpi_123"));

    run_profile(
        tmp.path(),
        ProfileAction::Remove {
            name: "rpi".to_string(),
        },
        false,
    )
    .expect("eliminar perfil rpi");

    let store_after = ProfileStore::load(tmp.path()).expect("recargar perfiles");
    assert!(!store_after.profiles.contains_key("rpi"));
}

#[tokio::test]
async fn test_cli_rpc_http_and_websocket_loopback() {
    let (addr, token, tmp) =
        spawn_test_daemon("cli_rpc_secret_0123456789abcdef0123456789abcdef0123456789abcdef")
            .await;
    let base_url = format!("http://{addr}");

    let conn = resolve_connection(Some(&base_url), Some(&token), None, tmp.path())
        .expect("resolver conexión loopback");

    // 1. Llamada por HTTP (POST /api/rpc)
    let http_res = execute_rpc(&conn, "system.status", json!({}), false)
        .await
        .expect("rpc HTTP system.status");
    assert!(
        http_res.get("version").is_some() && http_res.get("status").is_some(),
        "Respuesta inesperada de system.status HTTP: {http_res}"
    );

    // 2. Llamada por WebSocket (WS /rpc con handshake system.hello)
    let ws_res = execute_rpc(&conn, "system.status", json!({}), true)
        .await
        .expect("rpc WS system.status");
    assert_eq!(http_res.get("version"), ws_res.get("version"));

    // 3. Suscripción a eventos por WebSocket
    let mut ws = DaemonWsClient::connect(&conn.base_url, conn.token.as_deref())
        .await
        .expect("conectar DaemonWsClient");
    let sub = ws
        .subscribe_events(&["downloads", "search"])
        .await
        .expect("suscribirse a eventos");
    assert!(
        sub.get("subscribed").is_some() || sub.is_object(),
        "Respuesta inesperada de events.subscribe: {sub}"
    );
}
