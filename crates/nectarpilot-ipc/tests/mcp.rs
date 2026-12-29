mod common;

use common::*;
use nectarpilot_core::AppConfig;
use nectarpilot_ipc::{new_app_state, start_mcp_server, McpServerConfig};
use serde_json::{json, Value};

async fn mcp_post(
    addr: std::net::SocketAddr,
    token: &str,
    body: &Value,
    extra_headers: &[(&str, &str)],
) -> HttpResponse {
    let auth = format!("Bearer {token}");
    let mut headers: Vec<(&str, &str)> = vec![("Authorization", auth.as_str())];
    headers.extend_from_slice(extra_headers);
    http_request(addr, "POST", "/mcp", &headers, Some(&body.to_string())).await
}

fn parse_jsonrpc(response: &HttpResponse) -> Value {
    serde_json::from_str(&response.body)
        .unwrap_or_else(|error| panic!("invalid JSON-RPC body {:?}: {error}", response.body))
}

fn tool_payload(response: &HttpResponse) -> Value {
    let rpc = parse_jsonrpc(response);
    assert_eq!(
        rpc["result"]["isError"],
        json!(false),
        "tool returned error: {rpc}"
    );
    let text = rpc["result"]["content"][0]["text"]
        .as_str()
        .expect("tool text content");
    serde_json::from_str(text).expect("tool payload JSON")
}

#[tokio::test]
async fn mcp_jsonrpc_flow_tools_and_rollback() {
    let token = "mcp-integration-secret-token";
    let state = new_app_state(AppConfig::default());
    let handle = start_mcp_server(
        McpServerConfig {
            bind_addr: "127.0.0.1".parse().unwrap(),
            port: 0,
            token: token.to_owned(),
        },
        state.clone(),
    )
    .await
    .expect("MCP server should start on loopback");
    let addr = handle.addr;
    assert!(handle.url.starts_with("http://127.0.0.1:"));
    assert!(handle.url.ends_with("/mcp"));

    // Wrong/missing bearer token -> 401; disallowed Origin -> 403.
    let ping_body = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    let response = http_request(addr, "POST", "/mcp", &[], Some(&ping_body.to_string())).await;
    assert_eq!(response.status, 401);
    let response = http_request(
        addr,
        "POST",
        "/mcp",
        &[("Authorization", "Bearer nope")],
        Some(&ping_body.to_string()),
    )
    .await;
    assert_eq!(response.status, 401);
    let response = mcp_post(
        addr,
        token,
        &ping_body,
        &[("Origin", "https://evil.example")],
    )
    .await;
    assert_eq!(response.status, 403);
    let response = mcp_post(
        addr,
        token,
        &ping_body,
        &[("Origin", "http://tauri.localhost")],
    )
    .await;
    assert_eq!(response.status, 200, "allowed origin: {}", response.body);

    // initialize
    let initialize = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "integration-test", "version": "1.0" }
        }
    });
    let response = mcp_post(addr, token, &initialize, &[]).await;
    assert_eq!(response.status, 200);
    let rpc = parse_jsonrpc(&response);
    assert_eq!(rpc["jsonrpc"], json!("2.0"));
    assert_eq!(rpc["id"], json!(1));
    assert_eq!(rpc["result"]["protocolVersion"], json!("2024-11-05"));
    assert_eq!(
        rpc["result"]["serverInfo"]["name"],
        json!("nectarpilot-mcp")
    );
    assert!(rpc["result"]["capabilities"]["tools"].is_object());

    // notifications/initialized -> 202 with empty body (no response).
    let notification = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let response = mcp_post(addr, token, &notification, &[]).await;
    assert_eq!(response.status, 202);
    assert!(response.body.trim().is_empty());

    // tools/list -> 7 tools
    let list = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} });
    let response = mcp_post(addr, token, &list, &[]).await;
    let rpc = parse_jsonrpc(&response);
    let tools = rpc["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(tools.len(), 7);
    for expected in [
        "np_get_state",
        "np_set_path",
        "np_reset_paths",
        "np_validate_config",
        "np_plan_planters",
        "np_run_simulation",
        "np_list_patterns",
    ] {
        assert!(names.contains(&expected), "missing tool {expected}");
    }

    // np_set_path -> np_get_state -> np_reset_paths rollback
    let set_call = json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {
            "name": "np_set_path",
            "arguments": { "path": "state.mcp_probe", "value": { "hello": ["world"] } }
        }
    });
    let response = mcp_post(addr, token, &set_call, &[]).await;
    let payload = tool_payload(&response);
    assert_eq!(payload["ok"], json!(true));
    assert_eq!(payload["previous"], Value::Null);
    assert_eq!(
        state.store.get_path("state.mcp_probe"),
        Some(json!({ "hello": ["world"] }))
    );

    let get_call = json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "tools/call",
        "params": {
            "name": "np_get_state",
            "arguments": { "path": "state.mcp_probe" }
        }
    });
    let response = mcp_post(addr, token, &get_call, &[]).await;
    let payload = tool_payload(&response);
    assert_eq!(payload["exists"], json!(true));
    assert_eq!(payload["value"], json!({ "hello": ["world"] }));

    let reset_call = json!({
        "jsonrpc": "2.0",
        "id": 5,
        "method": "tools/call",
        "params": { "name": "np_reset_paths", "arguments": {} }
    });
    let response = mcp_post(addr, token, &reset_call, &[]).await;
    let payload = tool_payload(&response);
    assert_eq!(payload["reset"], json!(1));
    assert_eq!(payload["paths"], json!(["state.mcp_probe"]));
    assert_eq!(state.store.get_path("state.mcp_probe"), None);

    let get_after = json!({
        "jsonrpc": "2.0",
        "id": 6,
        "method": "tools/call",
        "params": { "name": "np_get_state", "arguments": { "path": "state.mcp_probe" } }
    });
    let response = mcp_post(addr, token, &get_after, &[]).await;
    let payload = tool_payload(&response);
    assert_eq!(payload["exists"], json!(false));
    assert_eq!(payload["value"], Value::Null);

    // Protected path mutation is refused as a tool error.
    let blocked_set = json!({
        "jsonrpc": "2.0",
        "id": 7,
        "method": "tools/call",
        "params": {
            "name": "np_set_path",
            "arguments": { "path": "settings.safety.dry_run_default", "value": false }
        }
    });
    let response = mcp_post(addr, token, &blocked_set, &[]).await;
    let rpc = parse_jsonrpc(&response);
    assert_eq!(rpc["result"]["isError"], json!(true));

    // np_validate_config: current config valid, invalid YAML reports errors.
    let validate_current = json!({
        "jsonrpc": "2.0",
        "id": 8,
        "method": "tools/call",
        "params": { "name": "np_validate_config", "arguments": {} }
    });
    let response = mcp_post(addr, token, &validate_current, &[]).await;
    let payload = tool_payload(&response);
    assert_eq!(payload["valid"], json!(true));
    let validate_bad = json!({
        "jsonrpc": "2.0",
        "id": 9,
        "method": "tools/call",
        "params": {
            "name": "np_validate_config",
            "arguments": { "yaml": "schema_version: 999\n" }
        }
    });
    let response = mcp_post(addr, token, &validate_bad, &[]).await;
    let payload = tool_payload(&response);
    assert_eq!(payload["valid"], json!(false));
    assert!(!payload["errors"].as_array().unwrap().is_empty());

    // np_plan_planters
    let plan_call = json!({
        "jsonrpc": "2.0",
        "id": 10,
        "method": "tools/call",
        "params": {
            "name": "np_plan_planters",
            "arguments": { "horizonMinutes": 60 }
        }
    });
    let response = mcp_post(addr, token, &plan_call, &[]).await;
    let payload = tool_payload(&response);
    assert_eq!(payload["horizon_minutes"], json!(60));
    assert!(payload["items"].is_array());
    assert!(payload["nectar_projection"].is_object());

    // np_run_simulation
    let sim_call = json!({
        "jsonrpc": "2.0",
        "id": 11,
        "method": "tools/call",
        "params": {
            "name": "np_run_simulation",
            "arguments": { "ticks": 2, "tickIntervalMs": 1 }
        }
    });
    let response = mcp_post(addr, token, &sim_call, &[]).await;
    let payload = tool_payload(&response);
    assert_eq!(payload["summary"]["ticks_run"], json!(2));
    assert!(payload["snapshot"]["state"].is_string());

    // np_list_patterns
    let patterns_call = json!({
        "jsonrpc": "2.0",
        "id": 12,
        "method": "tools/call",
        "params": { "name": "np_list_patterns", "arguments": {} }
    });
    let response = mcp_post(addr, token, &patterns_call, &[]).await;
    let payload = tool_payload(&response);
    assert!(payload["count"].as_u64().unwrap() > 0);
    assert!(payload["patterns"].is_array());

    // np_get_state full snapshot (redacts secrets).
    let full_state = json!({
        "jsonrpc": "2.0",
        "id": 13,
        "method": "tools/call",
        "params": { "name": "np_get_state", "arguments": {} }
    });
    let response = mcp_post(addr, token, &full_state, &[]).await;
    let payload = tool_payload(&response);
    assert!(payload["roots"].is_object());
    assert!(payload["engine"]["state"].is_string());

    // Unknown method and unknown tool produce JSON-RPC errors.
    let unknown_method = json!({ "jsonrpc": "2.0", "id": 14, "method": "nope/nope" });
    let response = mcp_post(addr, token, &unknown_method, &[]).await;
    let rpc = parse_jsonrpc(&response);
    assert_eq!(rpc["error"]["code"], json!(-32601));
    let unknown_tool = json!({
        "jsonrpc": "2.0",
        "id": 15,
        "method": "tools/call",
        "params": { "name": "np_does_not_exist", "arguments": {} }
    });
    let response = mcp_post(addr, token, &unknown_tool, &[]).await;
    let rpc = parse_jsonrpc(&response);
    assert_eq!(rpc["error"]["code"], json!(-32602));
}
