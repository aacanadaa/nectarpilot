#![allow(dead_code)]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nectarpilot_core::AppConfig;
use nectarpilot_ipc::{
    new_app_state, start_ipc_server, AppState, IpcServerConfig, IpcServerHandle,
};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

pub const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: String,
}

pub fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "nectarpilot-ipc-test-{label}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

pub async fn http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> HttpResponse {
    let mut stream = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(addr))
        .await
        .expect("connect timeout")
        .expect("connect tcp");
    let mut request = String::new();
    request.push_str(&format!("{method} {path} HTTP/1.1\r\n"));
    let has_host = headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"));
    if !has_host {
        request.push_str(&format!("Host: {}\r\n", addr));
    }
    let has_connection = headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("connection"));
    if !has_connection {
        request.push_str("Connection: close\r\n");
    }
    if let Some(body) = body {
        request.push_str("Content-Type: application/json\r\n");
        request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    if let Some(body) = body {
        request.push_str(body);
    }
    stream
        .write_all(request.as_bytes())
        .await
        .expect("write request");
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut raw))
        .await
        .expect("read timeout")
        .expect("read response");
    let raw_text = String::from_utf8_lossy(&raw).to_string();
    let (head, body) = raw_text
        .split_once("\r\n\r\n")
        .map(|(head, body)| (head.to_owned(), body.to_owned()))
        .unwrap_or_else(|| (raw_text.clone(), String::new()));
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(0);
    let mut parsed_headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            parsed_headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    HttpResponse {
        status,
        headers: parsed_headers,
        body,
    }
}

pub async fn start_ipc(
    config: IpcServerConfig,
    app_config: AppConfig,
) -> (IpcServerHandle, AppState) {
    let mut config = config;
    config.port = 0;
    let state = new_app_state(app_config);
    let handle = start_ipc_server(config, state.clone())
        .await
        .expect("IPC server should start on loopback");
    (handle, state)
}

pub async fn start_default_ipc() -> (IpcServerHandle, AppState) {
    start_ipc(
        IpcServerConfig::loopback().with_token(TEST_TOKEN),
        AppConfig::default(),
    )
    .await
}

pub async fn rpc_raw(
    addr: SocketAddr,
    token: Option<&str>,
    namespace: &str,
    method: &str,
    params: Value,
) -> (u16, Value) {
    let body = serde_json::json!({
        "namespace": namespace,
        "method": method,
        "params": params,
    })
    .to_string();
    let auth = token.map(|token| format!("Bearer {token}"));
    let mut headers: Vec<(&str, &str)> = Vec::new();
    if let Some(auth) = auth.as_deref() {
        headers.push(("Authorization", auth));
    }
    let response = http_request(addr, "POST", "/api/rpc", &headers, Some(&body)).await;
    let value = serde_json::from_str(&response.body).unwrap_or_else(|_| {
        panic!(
            "RPC response should be JSON (status {}): {}",
            response.status, response.body
        )
    });
    (response.status, value)
}

pub async fn rpc_ok(
    addr: SocketAddr,
    token: &str,
    namespace: &str,
    method: &str,
    params: Value,
) -> Value {
    let (status, value) = rpc_raw(addr, Some(token), namespace, method, params).await;
    assert_eq!(status, 200, "RPC {namespace}.{method} HTTP status: {value}");
    assert_eq!(
        value["ok"],
        Value::Bool(true),
        "RPC {namespace}.{method} failed: {value}"
    );
    value["result"].clone()
}

pub async fn rpc_err(
    addr: SocketAddr,
    token: &str,
    namespace: &str,
    method: &str,
    params: Value,
) -> Value {
    let (status, value) = rpc_raw(addr, Some(token), namespace, method, params).await;
    assert_eq!(status, 200, "RPC {namespace}.{method} HTTP status: {value}");
    assert_eq!(
        value["ok"],
        Value::Bool(false),
        "RPC {namespace}.{method} unexpectedly succeeded: {value}"
    );
    value["error"].clone()
}

pub async fn ws_connect(url: &str) -> WebSocketStream<MaybeTlsStream<TcpStream>> {
    let (stream, _response) = tokio::time::timeout(
        Duration::from_secs(5),
        tokio_tungstenite::connect_async(url),
    )
    .await
    .expect("ws connect timeout")
    .expect("ws connect should succeed");
    stream
}

pub async fn ws_connect_raw(
    request: tokio_tungstenite::tungstenite::handshake::client::Request,
) -> WebSocketStream<MaybeTlsStream<TcpStream>> {
    let (stream, _response) = tokio::time::timeout(
        Duration::from_secs(5),
        tokio_tungstenite::connect_async(request),
    )
    .await
    .expect("ws connect timeout")
    .expect("ws connect should succeed");
    stream
}

pub async fn ws_status(url: &str) -> u16 {
    match tokio::time::timeout(
        Duration::from_secs(5),
        tokio_tungstenite::connect_async(url),
    )
    .await
    {
        Ok(Err(tokio_tungstenite::tungstenite::Error::Http(response))) => {
            response.status().as_u16()
        }
        Ok(Err(other)) => panic!("unexpected ws error: {other}"),
        Ok(Ok(_)) => panic!("expected websocket handshake to be rejected"),
        Err(_) => panic!("ws handshake timeout"),
    }
}

pub async fn ws_send_json(ws: &mut WebSocketStream<MaybeTlsStream<TcpStream>>, value: &Value) {
    use futures_util::SinkExt;
    ws.send(WsMessage::Text(value.to_string()))
        .await
        .expect("send ws json");
}

pub async fn ws_next_json(ws: &mut WebSocketStream<MaybeTlsStream<TcpStream>>) -> Option<Value> {
    use futures_util::StreamExt;
    loop {
        let next = tokio::time::timeout(Duration::from_secs(5), ws.next()).await;
        let message = match next {
            Err(_) => panic!("timed out waiting for websocket message"),
            Ok(None) => return None,
            Ok(Some(Ok(message))) => message,
            Ok(Some(Err(error))) => panic!("websocket read error: {error}"),
        };
        match message {
            WsMessage::Text(text) => {
                return Some(
                    serde_json::from_str(&text)
                        .unwrap_or_else(|error| panic!("invalid ws JSON {text:?}: {error}")),
                );
            }
            WsMessage::Close(_) => return None,
            WsMessage::Ping(_)
            | WsMessage::Pong(_)
            | WsMessage::Binary(_)
            | WsMessage::Frame(_) => {}
        }
    }
}

pub async fn ws_next_kind(
    ws: &mut WebSocketStream<MaybeTlsStream<TcpStream>>,
    kind: &str,
) -> Value {
    for _ in 0..50 {
        let Some(value) = ws_next_json(ws).await else {
            panic!("websocket closed before {kind}");
        };
        if value.get("kind").and_then(Value::as_str) == Some(kind) {
            return value;
        }
    }
    panic!("did not receive link envelope kind {kind}");
}

pub async fn ws_next_event(
    ws: &mut WebSocketStream<MaybeTlsStream<TcpStream>>,
    event: &str,
) -> Value {
    for _ in 0..100 {
        let Some(value) = ws_next_json(ws).await else {
            panic!("websocket closed before event {event}");
        };
        if value.get("event").and_then(Value::as_str) == Some(event) {
            return value;
        }
    }
    panic!("did not receive ws event {event}");
}
