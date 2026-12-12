// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

use serde_json::json;
use std::fs::File;
use std::net::Ipv4Addr;

use mule_daemon::rpc::methods::handle_request;
use mule_format::{ServerEntry, ServerMetFile, Tag};
use mule_test_support::{make_req, rpc_state};

#[tokio::test]
async fn test_servers_rpc_workflow() {
    let (state, dir) = rpc_state("servers_test_token_123");
    let mut authenticated = false;

    // 1. Authenticate with system.hello
    let hello_req = make_req(
        1,
        "system.hello",
        Some(json!({
            "clientName": "test-client",
            "clientVersion": "0.1.0",
            "protocolVersion": 1,
            "token": "servers_test_token_123"
        })),
    );
    let resp = handle_request(&state, hello_req, &mut authenticated)
        .await
        .unwrap();
    assert!(resp.error.is_none());
    let caps = resp.result.unwrap()["capabilities"]
        .as_array()
        .unwrap()
        .clone();
    assert!(caps.iter().any(|c| c.as_str() == Some("servers")));

    // 2. Load an ipfilter rule into the daemon to verify cross-check
    // Block 10.0.0.0 - 10.255.255.255
    let ipfilter_path = dir.path().join("ipfilter.dat");
    std::fs::write(
        &ipfilter_path,
        "010.000.000.000 - 010.255.255.255 , 100 , Malicious Range\n",
    )
    .unwrap();
    let import_filter_req = make_req(
        2,
        "filter.importFile",
        Some(json!({ "filePath": ipfilter_path.to_str().unwrap() })),
    );
    let resp = handle_request(&state, import_filter_req, &mut authenticated)
        .await
        .unwrap();
    assert!(resp.error.is_none());

    // 3. Create a test server.met with 2 servers:
    // Server 1: 192.168.1.50:49661 (Allowed)
    // Server 2: 10.1.2.3:4242 (Blocked by filter)
    let s1 = ServerEntry {
        ip: Ipv4Addr::new(192, 168, 1, 50),
        port: 49661,
        name: "Allowed Donkey".to_string(),
        description: "Fast server".to_string(),
        ping: 20,
        preference: 5,
        failed_count: 0,
        dyn_ip: None,
        version: Some("17.15".to_string()),
        tags: vec![
            Tag::new_id(
                mule_format::SN_NAME,
                mule_format::MetTagValue::String("Allowed Donkey".to_string()),
            ),
            Tag::new_id(
                mule_format::SN_DESCRIPTION,
                mule_format::MetTagValue::String("Fast server".to_string()),
            ),
        ],
    };
    let s2 = ServerEntry {
        ip: Ipv4Addr::new(10, 1, 2, 3),
        port: 4242,
        name: "Rogue Donkey".to_string(),
        description: "Dangerous server".to_string(),
        ping: 300,
        preference: 1,
        failed_count: 5,
        dyn_ip: None,
        version: None,
        tags: vec![Tag::new_id(
            mule_format::SN_NAME,
            mule_format::MetTagValue::String("Rogue Donkey".to_string()),
        )],
    };

    let met_file = ServerMetFile {
        version: mule_format::SERVER_MET_VERSION,
        servers: vec![s1, s2],
    };

    let server_met_path = dir.path().join("test_server.met");
    {
        let mut out = File::create(&server_met_path).unwrap();
        met_file.write_to(&mut out).unwrap();
    }

    // 4. Test servers.inspectMet (Preview without persisting)
    let inspect_req = make_req(
        3,
        "servers.inspectMet",
        Some(json!({ "filePath": server_met_path.to_str().unwrap() })),
    );
    let resp = handle_request(&state, inspect_req, &mut authenticated)
        .await
        .unwrap();
    assert!(resp.error.is_none());
    let inspect_res = resp.result.unwrap();
    assert_eq!(inspect_res["totalCount"], 2);
    assert_eq!(inspect_res["allowedCount"], 1);
    assert_eq!(inspect_res["blockedCount"], 1);

    // Verify servers in SQLite is still 0
    let list_req = make_req(4, "servers.list", None);
    let resp = handle_request(&state, list_req, &mut authenticated)
        .await
        .unwrap();
    assert_eq!(resp.result.unwrap()["total"], 0);

    // 5. Test servers.importMet (Persist)
    let import_req = make_req(
        5,
        "servers.importMet",
        Some(json!({ "filePath": server_met_path.to_str().unwrap() })),
    );
    let resp = handle_request(&state, import_req, &mut authenticated)
        .await
        .unwrap();
    assert!(resp.error.is_none());
    let import_res = resp.result.unwrap();
    assert_eq!(import_res["imported"], 2);
    assert_eq!(import_res["allowedCount"], 1);
    assert_eq!(import_res["blockedCount"], 1);

    // 6. Prueba servers.list (debe devolver 2 servidores con filter_status correcto)
    let list_req = make_req(6, "servers.list", None);
    let resp = handle_request(&state, list_req, &mut authenticated)
        .await
        .unwrap();
    let list_res = resp.result.unwrap();
    assert_eq!(list_res["total"], 2);
    let servers = list_res["servers"].as_array().unwrap();

    let s_allowed = servers
        .iter()
        .find(|s| s["address"] == "192.168.1.50:49661")
        .unwrap();
    assert_eq!(s_allowed["filterStatus"], "allowed");
    let s_blocked = servers
        .iter()
        .find(|s| s["address"] == "10.1.2.3:4242")
        .unwrap();
    assert_eq!(s_blocked["filterStatus"], "blocked_by_filter");

    // 7. Test servers.setEnabled (toggle disabled)
    let disable_req = make_req(
        7,
        "servers.setEnabled",
        Some(json!({
            "address": "192.168.1.50:49661",
            "enabled": false,
        })),
    );
    let resp = handle_request(&state, disable_req, &mut authenticated)
        .await
        .unwrap();
    assert!(resp.error.is_none());

    let list_req = make_req(8, "servers.list", None);
    let resp = handle_request(&state, list_req, &mut authenticated)
        .await
        .unwrap();
    let s_disabled = resp.result.unwrap()["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["address"] == "192.168.1.50:49661")
        .unwrap()
        .clone();
    assert_eq!(s_disabled["filterStatus"], "disabled");

    // 8. Test servers.delete
    let del_req = make_req(
        9,
        "servers.delete",
        Some(json!({ "address": "10.1.2.3:4242" })),
    );
    let resp = handle_request(&state, del_req, &mut authenticated)
        .await
        .unwrap();
    assert!(resp.error.is_none());

    let list_req = make_req(10, "servers.list", None);
    let resp = handle_request(&state, list_req, &mut authenticated)
        .await
        .unwrap();
    assert_eq!(resp.result.unwrap()["total"], 1);

    // 9. Test servers.clear
    let clear_req = make_req(11, "servers.clear", None);
    let resp = handle_request(&state, clear_req, &mut authenticated)
        .await
        .unwrap();
    assert!(resp.error.is_none());

    let list_req = make_req(12, "servers.list", None);
    let resp = handle_request(&state, list_req, &mut authenticated)
        .await
        .unwrap();
    assert_eq!(resp.result.unwrap()["total"], 0);

    // 10. Verificar copia de seguridad automática server.met.bak y recuperación sin conexión
    let backup_path = state
        .config
        .data_dir
        .join(mule_daemon::rpc::handlers::servers::SERVER_MET_BACKUP_FILENAME);
    assert!(
        backup_path.is_file(),
        "servers.clear debe guardar server.met.bak antes de vaciar"
    );

    // Desactivar acceso remoto (perfil LocalLab) para probar la restauración 100 % sin conexión.
    state
        .network_policy
        .set_profile(mule_network_policy::NetworkProfile::LocalLab);
    let recovered = mule_daemon::rpc::handlers::servers::auto_recover_server_list(&state, "").await;
    assert!(
        recovered,
        "auto_recover_server_list debe restaurar desde server.met.bak sin conexión"
    );

    let list_req = make_req(13, "servers.list", None);
    let resp = handle_request(&state, list_req, &mut authenticated)
        .await
        .unwrap();
    assert_eq!(resp.result.unwrap()["total"], 1);
}

#[tokio::test]
async fn test_servers_update_from_url_prunes_obsolete_servers() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let (state, dir) = rpc_state("servers_prune_token_123");
    state
        .network_policy
        .set_profile(mule_network_policy::NetworkProfile::LocalLab);
    let mut authenticated = true;

    // 1. Sembrar un servidor antiguo/muerto y otro que seguirá vigente
    let obsolete = ServerEntry {
        ip: Ipv4Addr::new(127, 0, 0, 10),
        port: 4242,
        name: "Dead Security".to_string(),
        description: "Old dead server".to_string(),
        ping: 80,
        preference: 0,
        failed_count: 5,
        dyn_ip: None,
        version: None,
        tags: vec![Tag::new_id(
            mule_format::SN_NAME,
            mule_format::MetTagValue::String("Dead Security".to_string()),
        )],
    };
    let alive = ServerEntry {
        ip: Ipv4Addr::new(127, 0, 0, 11),
        port: 4325,
        name: "Alive Devils".to_string(),
        description: "Active server".to_string(),
        ping: 15,
        preference: 1,
        failed_count: 0,
        dyn_ip: None,
        version: None,
        tags: vec![Tag::new_id(
            mule_format::SN_NAME,
            mule_format::MetTagValue::String("Alive Devils".to_string()),
        )],
    };

    let initial_met = dir.path().join("initial.met");
    let mut f = File::create(&initial_met).unwrap();
    ServerMetFile {
        version: 0xE0,
        servers: vec![obsolete, alive.clone()],
    }
    .write_to(&mut f)
    .unwrap();

    let import_req = make_req(
        1,
        "servers.importMet",
        Some(json!({ "filePath": initial_met.to_str().unwrap() })),
    );
    let resp = handle_request(&state, import_req, &mut authenticated)
        .await
        .unwrap();
    assert!(resp.error.is_none());

    // 2. Servir por loopback un server.met actualizado que solo contiene `Alive Devils`
    let mut updated_bytes = Vec::new();
    ServerMetFile {
        version: 0xE0,
        servers: vec![alive],
    }
    .write_to(&mut updated_bytes)
    .unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_task = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                updated_bytes.len()
            );
            let _ = sock.write_all(header.as_bytes()).await;
            let _ = sock.write_all(&updated_bytes).await;
        }
    });

    let update_req = make_req(
        2,
        "servers.updateFromUrl",
        Some(json!({ "url": format!("http://127.0.0.1:{}/server.met", addr.port()) })),
    );
    let resp = handle_request(&state, update_req, &mut authenticated)
        .await
        .unwrap();
    let _ = server_task.await;
    assert!(resp.error.is_none(), "unexpected error: {:?}", resp.error);
    let result = resp.result.unwrap();
    assert_eq!(result["prunedCount"], 1);

    let list_req = make_req(3, "servers.list", None);
    let list_resp = handle_request(&state, list_req, &mut authenticated)
        .await
        .unwrap();
    let servers = list_resp.result.unwrap()["servers"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0]["address"], "127.0.0.11:4325");
}

#[tokio::test]
async fn test_servers_list_recommends_most_shared_files_and_users() {
    let (state, _dir) = rpc_state("servers_recommend_token_123");
    let mut authenticated = true;

    let fast_empty = mule_core::model::Ed2kServer {
        address: "127.0.0.1:4242".to_string(),
        ip: "127.0.0.1".to_string(),
        port: 4242,
        name: "Fast Empty".to_string(),
        description: String::new(),
        ping: 5,
        preference: 10,
        failed_count: 0,
        users: 20,
        files: 1_000,
        dyn_ip: None,
        version: None,
        filter_status: mule_core::model::ServerFilterStatus::Allowed,
        last_seen_unix_ms: None,
        created_at_unix_ms: 0,
        updated_at_unix_ms: 0,
    };
    let big_alive = mule_core::model::Ed2kServer {
        address: "127.0.0.2:4325".to_string(),
        ip: "127.0.0.2".to_string(),
        port: 4325,
        name: "Big Alive".to_string(),
        description: String::new(),
        ping: 45,
        preference: 0,
        failed_count: 0,
        users: 1_800,
        files: 1_050_000,
        dyn_ip: None,
        version: None,
        filter_status: mule_core::model::ServerFilterStatus::Allowed,
        last_seen_unix_ms: None,
        created_at_unix_ms: 0,
        updated_at_unix_ms: 0,
    };

    state
        .downloads
        .lock()
        .await
        .upsert_servers(&[fast_empty, big_alive])
        .unwrap();

    let list_req = make_req(1, "servers.list", None);
    let resp = handle_request(&state, list_req, &mut authenticated)
        .await
        .unwrap();
    assert!(resp.error.is_none());
    let res = resp.result.unwrap();
    assert_eq!(res["recommendedAddress"], "127.0.0.2:4325");
}
