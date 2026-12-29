mod common;

use common::*;
use nectarpilot_core::AppConfig;
use nectarpilot_ipc::{
    new_app_state, start_ipc_server, start_mcp_server, IpcError, IpcServerConfig, McpServerConfig,
    STATIC_CSP_HEADER,
};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;

#[tokio::test]
async fn non_loopback_bind_is_refused_for_ipc_and_mcp() {
    let state = new_app_state(AppConfig::default());
    let mut config = IpcServerConfig::loopback().with_token(TEST_TOKEN);
    config.bind_addr = "0.0.0.0".parse().unwrap();
    config.port = 0;
    let error = start_ipc_server(config, state)
        .await
        .expect_err("IPC server must refuse 0.0.0.0");
    assert!(matches!(error, IpcError::NonLoopbackBind(_)));

    let state = new_app_state(AppConfig::default());
    let mut config = IpcServerConfig::loopback().with_token(TEST_TOKEN);
    config.bind_addr = "192.168.1.25".parse().unwrap();
    config.port = 0;
    let error = start_ipc_server(config, state)
        .await
        .expect_err("IPC server must refuse LAN address");
    assert!(matches!(error, IpcError::NonLoopbackBind(_)));

    let mcp_config = McpServerConfig {
        bind_addr: "0.0.0.0".parse().unwrap(),
        port: 0,
        token: "mcp-token".to_owned(),
    };
    let error = start_mcp_server(mcp_config, new_app_state(AppConfig::default()))
        .await
        .expect_err("MCP server must refuse 0.0.0.0");
    assert!(matches!(error, IpcError::NonLoopbackBind(_)));

    let mcp_config = McpServerConfig {
        bind_addr: "10.0.0.7".parse().unwrap(),
        port: 0,
        token: "mcp-token".to_owned(),
    };
    let error = start_mcp_server(mcp_config, new_app_state(AppConfig::default()))
        .await
        .expect_err("MCP server must refuse LAN address");
    assert!(matches!(error, IpcError::NonLoopbackBind(_)));
}

#[tokio::test]
async fn missing_and_wrong_bearer_tokens_return_401() {
    let (handle, _state) = start_default_ipc().await;
    let addr = handle.addr;

    // /api/health and /api/rpc require Authorization: Bearer <token>.
    let health = http_request(addr, "GET", "/api/health", &[], None).await;
    assert_eq!(health.status, 401, "health without token: {:?}", health);
    let wrong = format!("Bearer {}", "0".repeat(64));
    let health = http_request(
        addr,
        "GET",
        "/api/health",
        &[("Authorization", wrong.as_str())],
        None,
    )
    .await;
    assert_eq!(health.status, 401);
    let good = format!("Bearer {TEST_TOKEN}");
    let health = http_request(
        addr,
        "GET",
        "/api/health",
        &[("Authorization", good.as_str())],
        None,
    )
    .await;
    assert_eq!(health.status, 200);
    let health_json: Value = serde_json::from_str(&health.body).unwrap();
    assert_eq!(health_json["ok"], json!(true));
    assert_eq!(health_json["authenticated"], json!(true));

    let body = r#"{"namespace":"Control","method":"Status","params":{}}"#;
    let response = http_request(addr, "POST", "/api/rpc", &[], Some(body)).await;
    assert_eq!(response.status, 401);
    let response = http_request(
        addr,
        "POST",
        "/api/rpc",
        &[("Authorization", wrong.as_str())],
        Some(body),
    )
    .await;
    assert_eq!(response.status, 401);
    let response = http_request(
        addr,
        "POST",
        "/api/rpc",
        &[("Authorization", good.as_str())],
        Some(body),
    )
    .await;
    assert_eq!(response.status, 200);
    let response: Value = serde_json::from_str(&response.body).unwrap();
    assert_eq!(response["ok"], json!(true));

    // WebSocket upgrades: ?token= or Sec-WebSocket-Protocol: bearer.<token>.
    let base_ws = format!("ws://{}", handle.addr);
    assert_eq!(ws_status(&format!("{base_ws}/ws/state")).await, 401);
    assert_eq!(
        ws_status(&format!("{base_ws}/ws/state?token=wrong-token")).await,
        401
    );
    assert_eq!(ws_status(&format!("{base_ws}/link")).await, 401);
    assert_eq!(
        ws_status(&format!("{base_ws}/link?token=wrong-token")).await,
        401
    );

    // MCP endpoint requires bearer auth too.
    let mcp_handle = start_mcp_server(
        McpServerConfig {
            bind_addr: "127.0.0.1".parse().unwrap(),
            port: 0,
            token: "mcp-secret-token".to_owned(),
        },
        new_app_state(AppConfig::default()),
    )
    .await
    .expect("MCP loopback server should start");
    let mcp_body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    let response = http_request(mcp_handle.addr, "POST", "/mcp", &[], Some(mcp_body)).await;
    assert_eq!(response.status, 401);
    let response = http_request(
        mcp_handle.addr,
        "POST",
        "/mcp",
        &[("Authorization", "Bearer wrong-mcp-token")],
        Some(mcp_body),
    )
    .await;
    assert_eq!(response.status, 401);
    let response = http_request(
        mcp_handle.addr,
        "POST",
        "/mcp",
        &[("Authorization", "Bearer mcp-secret-token")],
        Some(mcp_body),
    )
    .await;
    assert_eq!(response.status, 200, "MCP valid token: {}", response.body);
    let value: Value = serde_json::from_str(&response.body).unwrap();
    assert_eq!(value["jsonrpc"], json!("2.0"));
    assert_eq!(value["id"], json!(1));
    assert!(value["result"]["serverInfo"]["name"].is_string());
}

#[tokio::test]
async fn disallowed_origin_and_host_headers_return_403() {
    let (handle, _state) = start_default_ipc().await;
    let addr = handle.addr;
    let auth = format!("Bearer {TEST_TOKEN}");

    let response = http_request(
        addr,
        "GET",
        "/api/health",
        &[
            ("Authorization", auth.as_str()),
            ("Origin", "https://evil.example"),
        ],
        None,
    )
    .await;
    assert_eq!(response.status, 403);

    let response = http_request(
        addr,
        "POST",
        "/api/rpc",
        &[
            ("Authorization", auth.as_str()),
            ("Origin", "https://evil.example"),
        ],
        Some(r#"{"namespace":"Control","method":"Status","params":{}}"#),
    )
    .await;
    assert_eq!(response.status, 403);

    let response = http_request(
        addr,
        "GET",
        "/api/health",
        &[("Authorization", auth.as_str()), ("Host", "evil.example")],
        None,
    )
    .await;
    assert_eq!(response.status, 403);

    // Allowed Tauri and loopback origins pass.
    for origin in [
        "tauri://localhost",
        "http://tauri.localhost",
        "http://127.0.0.1:39124",
        "http://localhost:5173",
    ] {
        let response = http_request(
            addr,
            "GET",
            "/api/health",
            &[("Authorization", auth.as_str()), ("Origin", origin)],
            None,
        )
        .await;
        assert_eq!(response.status, 200, "origin {origin} should be allowed");
    }

    // Absent Origin is allowed for CLI/curl with a valid bearer token.
    let response = http_request(
        addr,
        "GET",
        "/api/health",
        &[("Authorization", auth.as_str())],
        None,
    )
    .await;
    assert_eq!(response.status, 200);

    // WebSocket upgrades with a disallowed Origin are rejected with 403 too.
    let ws_url = format!("ws://{addr}/ws/state?token={TEST_TOKEN}");
    let mut request = ws_url.into_client_request().unwrap();
    request
        .headers_mut()
        .insert("Origin", HeaderValue::from_static("https://evil.example"));
    let outcome = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tokio_tungstenite::connect_async(request),
    )
    .await
    .expect("ws origin request timeout");
    match outcome {
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => {
            assert_eq!(response.status().as_u16(), 403);
        }
        Ok(_) => panic!("websocket with evil origin should be rejected"),
        Err(other) => panic!("unexpected websocket error: {other}"),
    }
}

#[tokio::test]
async fn static_ui_attaches_csp_and_blocks_path_traversal() {
    let base = temp_dir("static-ui");
    let dist = base.join("dist");
    std::fs::create_dir_all(dist.join("assets")).unwrap();
    std::fs::write(
        dist.join("index.html"),
        "<!doctype html><html><body>harness-index</body></html>",
    )
    .unwrap();
    std::fs::write(dist.join("assets/app.js"), "console.log('assets-ok');").unwrap();
    std::fs::write(base.join("secret.txt"), "TOP-SECRET-OUTSIDE-ROOT").unwrap();

    let config = IpcServerConfig::loopback()
        .with_token(TEST_TOKEN)
        .with_ui_dist_dir(&dist);
    let (handle, _state) = start_ipc(config, AppConfig::default()).await;
    let addr = handle.addr;

    // Static UI does not require bearer auth.
    let root = http_request(addr, "GET", "/", &[], None).await;
    assert_eq!(root.status, 200, "GET /: {}", root.body);
    assert_eq!(
        root.headers
            .get("content-security-policy")
            .map(String::as_str),
        Some(STATIC_CSP_HEADER)
    );
    assert!(root.body.contains("harness-index"));
    assert!(root
        .headers
        .get("content-type")
        .unwrap_or(&String::new())
        .starts_with("text/html"));

    let asset = http_request(addr, "GET", "/assets/app.js", &[], None).await;
    assert_eq!(asset.status, 200);
    assert_eq!(
        asset
            .headers
            .get("content-security-policy")
            .map(String::as_str),
        Some(STATIC_CSP_HEADER)
    );
    assert!(asset.body.contains("assets-ok"));
    assert!(asset
        .headers
        .get("content-type")
        .unwrap_or(&String::new())
        .contains("javascript"));

    // SPA fallback serves index.html for unknown routes.
    let spa = http_request(addr, "GET", "/deep/spa/route?window=dashboard", &[], None).await;
    assert_eq!(spa.status, 200);
    assert!(spa.body.contains("harness-index"));
    assert_eq!(
        spa.headers
            .get("content-security-policy")
            .map(String::as_str),
        Some(STATIC_CSP_HEADER)
    );

    // Traversal attempts never leak files outside ui/dist.
    for path in [
        "/../secret.txt",
        "/assets/../../secret.txt",
        "/%2e%2e/secret.txt",
        "/assets/%2e%2e/%2e%2e/secret.txt",
        "/assets/..%2f..%2fsecret.txt",
        "/assets/%2e%2e%5c%2e%2e%5csecret.txt",
    ] {
        let response = http_request(addr, "GET", path, &[], None).await;
        assert_ne!(response.status, 200, "traversal path served: {path}");
        assert!(
            !response.body.contains("TOP-SECRET-OUTSIDE-ROOT"),
            "secret leaked for {path}: {}",
            response.body
        );
    }

    // Fallback disabled: unknown route is 404, index still works.
    let config = IpcServerConfig::loopback()
        .with_token(TEST_TOKEN)
        .with_ui_dist_dir(&dist)
        .with_ui_fallback(false);
    let (handle2, _state2) = start_ipc(config, AppConfig::default()).await;
    let root = http_request(handle2.addr, "GET", "/", &[], None).await;
    assert_eq!(root.status, 200);
    let missing = http_request(handle2.addr, "GET", "/missing/route", &[], None).await;
    assert_eq!(missing.status, 404);
    assert_eq!(
        missing
            .headers
            .get("content-security-policy")
            .map(String::as_str),
        Some(STATIC_CSP_HEADER)
    );
}

#[tokio::test]
async fn ws_state_preload_set_client_append_delete_and_resync() {
    let (handle, state) = start_default_ipc().await;
    let url = handle.ws_url("/ws/state");
    let mut ws = ws_connect(&url).await;

    let preload = ws_next_json(&mut ws).await.expect("preload_batch");
    assert_eq!(preload["event"], json!("preload_batch"));
    assert!(preload["ops"].is_array());
    assert!(!preload["ops"].as_array().unwrap().is_empty());
    assert!(preload["counter"].as_u64().unwrap() > 0);

    ws_send_json(
        &mut ws,
        &json!({
            "op": "set_client",
            "path": "state.ws_probe",
            "value": { "n": 1 },
            "id": 7,
            "client_id": "win-1"
        }),
    )
    .await;
    let event = ws_next_event(&mut ws, "set").await;
    assert_eq!(event["path"], json!("state.ws_probe"));
    assert_eq!(event["value"], json!({ "n": 1 }));
    assert_eq!(event["client_id"], json!("win-1"));
    assert!(event["id"].as_u64().unwrap() > 0);
    assert_eq!(
        state.store.get_path("state.ws_probe"),
        Some(json!({ "n": 1 }))
    );

    ws_send_json(
        &mut ws,
        &json!({
            "op": "set_client",
            "path": "state.ws_list",
            "value": [],
            "client_id": "win-1"
        }),
    )
    .await;
    let event = ws_next_event(&mut ws, "set").await;
    assert_eq!(event["path"], json!("state.ws_list"));

    ws_send_json(
        &mut ws,
        &json!({
            "op": "append_client",
            "path": "state.ws_list",
            "value": "x",
            "client_id": "win-2"
        }),
    )
    .await;
    let event = ws_next_event(&mut ws, "append").await;
    assert_eq!(event["path"], json!("state.ws_list"));
    assert_eq!(event["value"], json!("x"));
    assert_eq!(event["client_id"], json!("win-2"));
    assert_eq!(state.store.get_path("state.ws_list"), Some(json!(["x"])));

    ws_send_json(
        &mut ws,
        &json!({
            "op": "delete_client",
            "path": "state.ws_probe",
            "client_id": "win-1"
        }),
    )
    .await;
    let event = ws_next_event(&mut ws, "delete").await;
    assert_eq!(event["path"], json!("state.ws_probe"));
    assert_eq!(event["client_id"], json!("win-1"));
    assert_eq!(state.store.get_path("state.ws_probe"), None);

    ws_send_json(&mut ws, &json!({ "op": "ack_preload" })).await;
    ws_send_json(&mut ws, &json!({ "op": "request_resync" })).await;
    let resync = ws_next_json(&mut ws).await.expect("resync");
    assert_eq!(resync["event"], json!("resync"));
    assert_eq!(resync["counter"].as_u64(), Some(state.store.counter()));
    let batch = ws_next_json(&mut ws).await.expect("resync preload_batch");
    assert_eq!(batch["event"], json!("preload_batch"));
    assert_eq!(batch["counter"].as_u64(), Some(state.store.counter()));
    let ops = batch["ops"].as_array().unwrap();
    assert!(ops.iter().any(|op| op["path"] == "state.ws_list"));
}

#[tokio::test]
async fn ws_upgrade_accepts_bearer_subprotocol() {
    let (handle, _state) = start_default_ipc().await;
    let url = format!("ws://{}/ws/state", handle.addr);
    let mut request = url.into_client_request().unwrap();
    request.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_str(&format!("bearer.{TEST_TOKEN}")).unwrap(),
    );
    let mut ws = ws_connect_raw(request).await;
    let preload = ws_next_json(&mut ws).await.expect("preload_batch");
    assert_eq!(preload["event"], json!("preload_batch"));
}

#[tokio::test]
async fn cors_allows_tauri_origin_and_blocks_disallowed_preflight() {
    let (handle, _state) = start_default_ipc().await;
    let addr = handle.addr;

    let preflight = http_request(
        addr,
        "OPTIONS",
        "/api/rpc",
        &[
            ("Origin", "http://tauri.localhost"),
            ("Access-Control-Request-Method", "POST"),
            ("Access-Control-Request-Headers", "authorization, content-type"),
        ],
        None,
    )
    .await;
    assert_eq!(preflight.status, 204);
    assert_eq!(
        preflight
            .headers
            .get("access-control-allow-origin")
            .map(String::as_str),
        Some("http://tauri.localhost")
    );
    let allow_headers = preflight
        .headers
        .get("access-control-allow-headers")
        .map(String::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    assert!(
        allow_headers.contains("authorization"),
        "missing authorization in allow headers: {allow_headers}"
    );

    let auth = format!("Bearer {TEST_TOKEN}");
    let rpc_body = json!({
        "namespace": "Control",
        "method": "Status",
        "params": {}
    })
    .to_string();
    let rpc_res = http_request(
        addr,
        "POST",
        "/api/rpc",
        &[
            ("Authorization", &auth),
            ("Origin", "http://tauri.localhost"),
        ],
        Some(&rpc_body),
    )
    .await;
    assert_eq!(rpc_res.status, 200);
    assert_eq!(
        rpc_res
            .headers
            .get("access-control-allow-origin")
            .map(String::as_str),
        Some("http://tauri.localhost")
    );

    let evil_preflight = http_request(
        addr,
        "OPTIONS",
        "/api/rpc",
        &[("Origin", "https://evil.example")],
        None,
    )
    .await;
    assert_eq!(evil_preflight.status, 403);
}
