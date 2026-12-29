//! End-to-end integration and security regression test support crate.
//!
//! Provides shared harness utilities (temporary directories, a handle to the
//! dry-run input recorder, raw loopback HTTP helpers, and WebSocket helpers)
//! used by the `e2e_automation` and `e2e_security` suites.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nectarpilot_platform::{DryRunInput, InputAction, InputBackend, MouseButton, PlatformError};
use serde_json::Value;

/// Create a unique temporary directory for a test and return its path.
pub fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "nectarpilot-e2e-{label}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

/// A cloneable [`DryRunInput`] handle so tests can inspect recorded actions
/// after the engine takes ownership of the backend.
#[derive(Clone)]
pub struct SharedDryRunInput(pub Arc<Mutex<DryRunInput>>);

impl SharedDryRunInput {
    pub fn new(max_actions: usize) -> Self {
        Self(Arc::new(Mutex::new(DryRunInput::new(max_actions))))
    }

    pub fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn actions(&self) -> Vec<InputAction> {
        self.0.lock().unwrap().actions().to_vec()
    }
}

impl InputBackend for SharedDryRunInput {
    fn name(&self) -> &'static str {
        "dry-run"
    }

    fn move_to(&mut self, x: f32, y: f32) -> Result<(), PlatformError> {
        self.0.lock().unwrap().move_to(x, y)
    }

    fn click(&mut self, button: MouseButton) -> Result<(), PlatformError> {
        self.0.lock().unwrap().click(button)
    }

    fn key_down(&mut self, key: &str) -> Result<(), PlatformError> {
        self.0.lock().unwrap().key_down(key)
    }

    fn key_up(&mut self, key: &str) -> Result<(), PlatformError> {
        self.0.lock().unwrap().key_up(key)
    }
}

/// Minimal parsed HTTP response used by the loopback security tests.
#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: String,
}

/// Send a raw HTTP/1.1 request over a loopback TCP socket.
pub async fn http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> HttpResponse {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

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
        request.push_str(&format!("Host: {addr}\r\n"));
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

/// POST a JSON-RPC envelope to `/api/rpc` and return `(http_status, json)`.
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
    let value: Value = serde_json::from_str(&response.body).unwrap_or(Value::Null);
    (response.status, value)
}

/// POST an authenticated JSON-RPC call, asserting HTTP 200 and `ok: true`.
pub async fn rpc_ok(
    addr: SocketAddr,
    token: &str,
    namespace: &str,
    method: &str,
    params: Value,
) -> Value {
    let (status, value) = rpc_raw(addr, Some(token), namespace, method, params).await;
    assert_eq!(
        status, 200,
        "RPC {namespace}.{method} HTTP status: {value}"
    );
    assert_eq!(
        value["ok"],
        Value::Bool(true),
        "RPC {namespace}.{method} failed: {value}"
    );
    value["result"].clone()
}

/// Connect to a loopback WebSocket URL with a timeout.
pub async fn ws_connect(
    url: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let (stream, _response) = tokio::time::timeout(
        Duration::from_secs(5),
        tokio_tungstenite::connect_async(url),
    )
    .await
    .expect("ws connect timeout")
    .expect("ws connect should succeed");
    stream
}

/// Return the HTTP status of a rejected WebSocket handshake.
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

/// Read the next JSON text message from a WebSocket, skipping control frames.
pub async fn ws_next_json(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Option<Value> {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    loop {
        let message = match tokio::time::timeout(Duration::from_secs(5), ws.next()).await {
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

/// Wait for the next WebSocket JSON event with `event == expected`.
pub async fn ws_next_event(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    expected: &str,
) -> Value {
    for _ in 0..100 {
        let Some(value) = ws_next_json(ws).await else {
            panic!("websocket closed before event {expected}");
        };
        if value.get("event").and_then(Value::as_str) == Some(expected) {
            return value;
        }
    }
    panic!("did not receive ws event {expected}");
}
