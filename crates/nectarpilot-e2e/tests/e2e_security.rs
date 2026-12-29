//! Comprehensive security regression suite.
//!
//! Covers the Lua sandbox, relay transport/policy security, approval-gated
//! remote control, loopback IPC/MCP hardening, config validation, corrupt-file
//! quarantine, secret redaction, live-input kill-switch enforcement, model
//! registry gates, and webhook reporting defaults.

use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use nectarpilot_core::{
    export_sanitized_preset, import_preset_yaml, load_json_or_quarantine, load_yaml_or_quarantine,
    redact_string_secrets, AppConfig, PresetConfig, PresetLibrary,
};
use nectarpilot_e2e::{
    http_request, temp_dir, ws_status,
};
use nectarpilot_engine::reporting::{
    validate_webhook_url, RecordingWebhookTransport, WebhookConfig, WebhookError,
};
use nectarpilot_ipc::{
    new_app_state, start_ipc_server, start_mcp_server, IpcError, IpcServerConfig, McpServerConfig,
    RemoteManager, RemotePermission, RemoteRequestStatus, STATIC_CSP_HEADER,
};
use nectarpilot_platform::{
    CaptureBackend, DryRunInput, InputBackend, LinuxInputBackend, LiveInputUnlock,
    MacOsInputBackend, MouseButton, PlatformError, StaticCapture,
};
use nectarpilot_relay::{
    client_handshake, server_handshake, validate_ws_url, Envelope, EncryptedFrameChannel,
    JoinPolicy, LocalRelayBindConfig, LocalRelayHub, LocalRelayServer, RelayMessage, Role,
    SelfHostedRelayClient, SelfHostedRelayConfig, SelfHostedRelayServer, TransportError,
    PROTOCOL_VERSION,
};
use nectarpilot_script::{static_check, LuaBudget, LuaPatternContext, LuaSandbox};
use nectarpilot_vision::{
    safe_resolve_model_path, validate_license, validate_model_extension, ModelEntry, ModelKind,
    ModelManifest, ModelRegistry, VisionError,
};
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, ReadBuf};

// ---------------------------------------------------------------------------
// 1. Lua sandbox
// ---------------------------------------------------------------------------

#[test]
fn lua_sandbox_rejects_dangerous_apis_and_enforces_budgets() {
    let disallowed: [(&str, &str); 8] = [
        ("SetName('x')\nos.execute('whoami')", "os"),
        ("SetName('x')\nio.open('C:\\\\Windows\\\\win.ini')", "io"),
        ("SetName('x')\nrequire('os')", "require"),
        ("SetName('x')\npackage.loadlib('a', 'b')", "package"),
        ("SetName('x')\ndebug.getinfo(1)", "debug"),
        ("SetName('x')\nlocal f = function() end\nstring.dump(f)", "string.dump"),
        ("SetName('x')\ndofile('x.lua')", "dofile"),
        ("SetName('x')\nloadfile('x.lua')", "loadfile"),
    ];
    for (source, needle) in disallowed {
        let static_error = static_check(source).expect_err("static check rejects");
        assert!(
            static_error.to_string().contains(needle),
            "{source:?}: {static_error}"
        );
        let error = LuaSandbox::compile_and_expand(
            source,
            &LuaPatternContext::default(),
            LuaBudget::default(),
        )
        .expect_err("sandbox rejects");
        assert!(
            error.to_string().contains(needle),
            "{source:?}: {error}"
        );
    }

    // Infinite loop is aborted by the instruction budget, without panicking.
    let started = Instant::now();
    let error = LuaSandbox::compile_and_expand(
        "SetName('loop')\nwhile true do end",
        &LuaPatternContext::default(),
        LuaBudget::default(),
    )
    .expect_err("infinite loop aborted");
    assert!(
        error.to_string().contains("instruction budget exceeded"),
        "{error}"
    );
    assert!(started.elapsed() < Duration::from_secs(5));

    // pcall cannot wrap and swallow the infinite loop.
    let error = LuaSandbox::compile_and_expand(
        "SetName('sneaky')\nwhile true do\n  local ok = pcall(function() while true do end end)\n  if ok then break end\nend\nStatus('escaped')",
        &LuaPatternContext::default(),
        LuaBudget::default(),
    )
    .expect_err("pcall cannot swallow budget abort");
    assert!(
        error.to_string().contains("instruction budget exceeded"),
        "{error}"
    );

    // Step-flood loop exceeds the step budget.
    let error = LuaSandbox::compile_and_expand(
        "SetName('Flood')\nfor i = 1, 2000 do Walk(Direction.Forward, 4) end",
        &LuaPatternContext::default(),
        LuaBudget::default(),
    )
    .expect_err("step flood rejected");
    assert!(
        error.to_string().contains("step budget exceeded"),
        "{error}"
    );

    // Huge Sleep exceeds max_sleep_ms.
    let error = LuaSandbox::compile_and_expand(
        "SetName('sleepy')\nSleep(999999)",
        &LuaPatternContext::default(),
        LuaBudget::default(),
    )
    .expect_err("huge sleep rejected");
    assert!(
        error.to_string().contains("exceeds max_sleep_ms"),
        "{error}"
    );

    // Memory bomb is rejected within the wall-clock/memory bounds.
    let started = Instant::now();
    let error = LuaSandbox::compile_and_expand(
        "SetName('Bomb')\nlocal chunks = {}\nfor i = 1, 64 do chunks[i] = string.rep('x', 1024 * 1024) end",
        &LuaPatternContext::default(),
        LuaBudget::default(),
    )
    .expect_err("memory bomb rejected");
    let message = error.to_string().to_lowercase();
    assert!(
        message.contains("memory") || message.contains("not enough") || message.contains("budget"),
        "expected memory error, got {message}"
    );
    assert!(started.elapsed() < Duration::from_secs(10));
}

// ---------------------------------------------------------------------------
// 2. Relay security
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum TapMode {
    Normal,
    Tamper,
    Replay,
}

struct TapState {
    mode: TapMode,
}

/// AsyncRead/AsyncWrite wrapper that can flip a bit in the next flushed frame
/// or duplicate it, proving AEAD tamper detection and anti-replay at the wire
/// level without needing access to private crypto helpers.
struct TapStream<S> {
    inner: S,
    state: Arc<Mutex<TapState>>,
    pending: Vec<u8>,
    out: Vec<u8>,
}

impl<S> TapStream<S> {
    fn new(inner: S, state: Arc<Mutex<TapState>>) -> Self {
        Self {
            inner,
            state,
            pending: Vec::new(),
            out: Vec::new(),
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for TapStream<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for TapStream<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let me = self.get_mut();
        me.pending.extend_from_slice(buf);
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let me = self.get_mut();
        if me.out.is_empty() && !me.pending.is_empty() {
            let mode = me.state.lock().unwrap().mode;
            let mut payload = std::mem::take(&mut me.pending);
            match mode {
                TapMode::Normal => {}
                TapMode::Tamper => {
                    if let Some(last) = payload.last_mut() {
                        *last ^= 0x01;
                    }
                }
                TapMode::Replay => {
                    let copy = payload.clone();
                    payload.extend_from_slice(&copy);
                }
            }
            me.out.extend_from_slice(&payload);
        }
        while !me.out.is_empty() {
            match Pin::new(&mut me.inner).poll_write(cx, &me.out) {
                Poll::Ready(Ok(0)) => {
                    return Poll::Ready(Err(std::io::Error::new(
                        std::io::ErrorKind::WriteZero,
                        "failed to write tapped frame",
                    )))
                }
                Poll::Ready(Ok(written)) => {
                    me.out.drain(..written);
                }
                Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                Poll::Pending => return Poll::Pending,
            }
        }
        Pin::new(&mut me.inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let me = self.get_mut();
        Pin::new(&mut me.inner).poll_shutdown(cx)
    }
}

async fn encrypted_pair(
    psk: &str,
) -> (
    EncryptedFrameChannel<TapStream<DuplexStream>>,
    EncryptedFrameChannel<DuplexStream>,
    Arc<Mutex<TapState>>,
) {
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let state = Arc::new(Mutex::new(TapState {
        mode: TapMode::Normal,
    }));
    let client_stream = TapStream::new(client_io, state.clone());
    let (server_result, client_result) = tokio::join!(
        server_handshake(server_io, psk),
        client_handshake(client_stream, psk)
    );
    let (server_io, server_keys) = server_result.expect("server handshake");
    let (client_stream, client_keys) = client_result.expect("client handshake");
    (
        EncryptedFrameChannel::new(client_stream, client_keys, false),
        EncryptedFrameChannel::new(server_io, server_keys, true),
        state,
    )
}

fn register_envelope(identity: &str, role: Role, join_code: &str) -> Envelope {
    Envelope {
        protocol_version: PROTOCOL_VERSION,
        from: identity.to_owned(),
        to: None,
        message: RelayMessage::Register {
            identity: identity.to_owned(),
            role,
            join_code: join_code.to_owned(),
        },
    }
}

#[tokio::test]
async fn relay_bind_handshake_ciphertext_replay_and_policy_security() {
    // Non-loopback binds are refused without allow_lan.
    let lan_config = LocalRelayBindConfig {
        bind_addr: "0.0.0.0".parse().unwrap(),
        port: 0,
        psk_or_join_code: "ABC-234".to_owned(),
        allow_lan: false,
        ..LocalRelayBindConfig::default()
    };
    assert!(matches!(
        lan_config.validate(),
        Err(TransportError::BindRefused(_))
    ));
    assert!(matches!(
        LocalRelayServer::bind(lan_config).await,
        Err(TransportError::BindRefused(_))
    ));
    let self_hosted_lan = SelfHostedRelayConfig {
        bind_addr: "0.0.0.0".parse().unwrap(),
        port: 0,
        allow_lan: false,
        host_token: "host-token-1234567890".to_owned(),
        ..SelfHostedRelayConfig::default()
    };
    assert!(matches!(
        SelfHostedRelayServer::bind(self_hosted_lan).await,
        Err(TransportError::BindRefused(_))
    ));

    // Plaintext ws:// to non-loopback hosts is refused by the self-hosted client.
    let error = SelfHostedRelayClient::connect("ws://192.168.1.50:39123/ws/relay", "token")
        .await
        .err()
        .expect("non-loopback ws refused");
    assert!(matches!(error, TransportError::InsecureUrl(_)));
    assert!(matches!(
        validate_ws_url("ws://example.com/ws/relay", false),
        Err(TransportError::InsecureUrl(_))
    ));
    assert!(validate_ws_url("ws://127.0.0.1:39123/ws/relay", false).is_ok());
    assert!(validate_ws_url("wss://relay.example.com/ws/relay", false).is_ok());

    // Wrong pairing code fails the AEAD handshake.
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let (server_result, client_result) = tokio::join!(
        server_handshake(server_io, "ABC-DEF"),
        client_handshake(client_io, "ABC-DEG")
    );
    assert_eq!(
        client_result.unwrap_err(),
        TransportError::AuthenticationFailed
    );
    assert!(matches!(
        server_result,
        Err(TransportError::UnexpectedEof) | Err(TransportError::AuthenticationFailed)
    ));

    // Tampered ciphertext fails tag verification.
    let (mut client, mut server, tap) = encrypted_pair("ABC-DEF").await;
    tap.lock().unwrap().mode = TapMode::Tamper;
    client.send_frame(b"top secret").await.unwrap();
    assert_eq!(server.recv_frame().await.unwrap_err(), TransportError::AuthFailed);

    // Replayed sequence frame is rejected.
    let (mut client, mut server, tap) = encrypted_pair("ABC-DEF").await;
    tap.lock().unwrap().mode = TapMode::Replay;
    client.send_frame(b"replay me").await.unwrap();
    assert_eq!(server.recv_frame().await.unwrap(), b"replay me");
    assert_eq!(
        server.recv_frame().await.unwrap_err(),
        TransportError::Replay {
            expected: 1,
            got: 0
        }
    );

    // Hub policy: disallowed command rejected, banned identity denied.
    let mut hub = LocalRelayHub::new("security", JoinPolicy::Open, 4, 42);
    let code = hub.join_code().to_owned();
    assert!(matches!(
        hub.handle(register_envelope("main", Role::Main, &code))[0].message,
        RelayMessage::Registered { .. }
    ));
    assert!(matches!(
        hub.handle(register_envelope("alt1", Role::Alt, &code))[0].message,
        RelayMessage::Registered { .. }
    ));
    let rejected = hub.handle(Envelope {
        protocol_version: PROTOCOL_VERSION,
        from: "main".to_owned(),
        to: None,
        message: RelayMessage::Command {
            action: "shell".to_owned(),
        },
    });
    assert!(matches!(
        rejected[0].message,
        RelayMessage::Error { ref code, .. } if code == "invalid_action"
    ));
    hub.ban_identity("alt1");
    let banned = hub.handle(register_envelope("alt1", Role::Alt, &code));
    assert!(matches!(
        banned[0].message,
        RelayMessage::Error { ref code, .. } if code == "banned"
    ));
}

// ---------------------------------------------------------------------------
// 3. Remote control security
// ---------------------------------------------------------------------------

#[test]
fn remote_control_defaults_approval_scopes_and_redacted_audit() {
    let defaults = AppConfig::default();
    assert!(!defaults.remote.enabled);
    assert!(defaults.remote.require_session_approval);

    let mut disabled = RemoteManager::default();
    assert!(!disabled.enabled());
    let error = disabled
        .request_session("guest", RemotePermission::View)
        .unwrap_err();
    assert!(matches!(error, IpcError::RemoteDisabled));
    assert_eq!(disabled.audit_log().len(), 1);
    assert!(!disabled.audit_log()[0].allowed);

    // Enabled manager requires explicit per-session approval.
    let mut manager = RemoteManager::new(true);
    let request = manager
        .request_session("alice", RemotePermission::Control)
        .unwrap();
    assert_eq!(request.status, RemoteRequestStatus::Pending);
    assert!(manager.active_session().is_none());
    let session = manager
        .approve(&request.id, RemotePermission::View)
        .unwrap();
    assert_eq!(session.permission, RemotePermission::View);
    assert!(manager.authorize_rpc("Control", "Status", &json!({})).is_ok());
    // View scope rejects every mutation.
    for (namespace, method) in [
        ("Control", "Start"),
        ("Control", "KillSwitch"),
        ("Field", "LoadPattern"),
        ("Preset", "Import"),
        ("Theme", "SetTheme"),
        ("Relay", "ApproveRemote"),
        ("System", "ResetSettings"),
    ] {
        let error = manager
            .authorize_rpc(namespace, method, &json!({}))
            .unwrap_err();
        assert!(
            matches!(error, IpcError::Forbidden(_)),
            "{namespace}.{method} should be forbidden for view: {error}"
        );
    }
    assert!(matches!(
        manager.authorize_patch("settings.capture.dry_run"),
        Err(IpcError::Forbidden(_))
    ));
    assert!(manager.end_session(&session.id).is_ok());

    // Control scope blocks protected mutating paths and secret keys.
    let audit_dir = temp_dir("remote-security");
    let audit_file = audit_dir.join("audit.jsonl");
    let mut manager = RemoteManager::new(true);
    manager.set_audit_file(Some(audit_file.clone()));
    let secret_webhook = "https://discord.com/api/webhooks/123456789/abcdefTOKENvalue";
    let request = manager
        .request_session(
            format!("guest {secret_webhook}"),
            RemotePermission::Control,
        )
        .unwrap();
    let session = manager
        .approve(&request.id, RemotePermission::Control)
        .unwrap();
    assert_eq!(session.permission, RemotePermission::Control);
    assert!(manager.authorize_patch("state.ui.theme").is_ok());
    assert!(manager.authorize_rpc("Control", "Start", &json!({})).is_ok());
    for path in [
        "remote.enabled",
        "settings.remote.enabled",
        "remote.require_session_approval",
        "safety.dry_run_default",
        "settings.safety.dry_run_default",
        "safety.enable_kill_switch",
        "relay.allow_lan",
        "settings.relay.allow_lan",
        "settings.discord.token",
        "settings.discord.webhook_url",
        "settings.presets[Default].discord.webhook_url",
        "settings.join.private_server_link",
    ] {
        let error = manager
            .authorize_patch(path)
            .expect_err("protected path blocked");
        assert!(
            matches!(error, IpcError::Forbidden(_)),
            "expected control patch block for {path}: {error}"
        );
    }
    assert!(manager
        .authorize_rpc("Relay", "SetPolicy", &json!({ "path": "settings.relay.allow_lan" }))
        .is_err());
    assert!(manager
        .authorize_rpc("System", "ResetSettings", &json!({}))
        .is_err());
    assert!(manager.end_session(&session.id).is_ok());

    // Deny flow.
    let deny_request = manager
        .request_session("carol", RemotePermission::View)
        .unwrap();
    let denied = manager.deny(&deny_request.id).unwrap();
    assert_eq!(denied.status, RemoteRequestStatus::Denied);
    assert!(manager.active_session().is_none());

    // Append-only audit captures every event and redacts secrets.
    let audit = manager.audit_log();
    for action in [
        "session_requested",
        "session_approved",
        "session_ended",
        "patch_allowed",
        "patch_blocked",
        "rpc_allowed",
        "rpc_blocked",
        "session_denied",
    ] {
        assert!(
            audit.iter().any(|entry| entry.action == action),
            "missing audit action {action}"
        );
    }
    let serialized = serde_json::to_string(audit).unwrap();
    assert!(!serialized.contains("abcdefTOKENvalue"));
    assert!(serialized.contains("[REDACTED]"));
    let contents = std::fs::read_to_string(&audit_file).expect("audit file written");
    let lines: Vec<&str> = contents.lines().filter(|line| !line.trim().is_empty()).collect();
    assert_eq!(lines.len(), audit.len());
    let first_line = lines[0].to_owned();
    for (index, line) in lines.iter().enumerate() {
        let parsed: Value = serde_json::from_str(line).unwrap();
        assert_eq!(parsed["seq"], json!((index + 1) as u64));
        assert!(parsed["action"].is_string());
        assert!(parsed["allowed"].is_boolean());
    }
    // Subsequent events append without rewriting existing JSONL lines.
    let appended = manager
        .request_session("dave", RemotePermission::View)
        .unwrap();
    let _ = manager.deny(&appended.id);
    let contents_after = std::fs::read_to_string(&audit_file).unwrap();
    assert!(contents_after.starts_with(&first_line));
    assert!(contents_after.lines().count() > lines.len());
    let _ = std::fs::remove_dir_all(&audit_dir);
}

// ---------------------------------------------------------------------------
// 4. IPC & MCP security
// ---------------------------------------------------------------------------

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

async fn mcp_post(
    addr: std::net::SocketAddr,
    token: Option<&str>,
    body: &Value,
    extra_headers: &[(&str, &str)],
) -> nectarpilot_e2e::HttpResponse {
    let auth = token.map(|token| format!("Bearer {token}"));
    let mut headers: Vec<(&str, &str)> = Vec::new();
    if let Some(auth) = auth.as_deref() {
        headers.push(("Authorization", auth));
    }
    headers.extend_from_slice(extra_headers);
    http_request(addr, "POST", "/mcp", &headers, Some(&body.to_string())).await
}

fn mcp_tool_payload(response: &nectarpilot_e2e::HttpResponse) -> Value {
    let rpc: Value = serde_json::from_str(&response.body).expect("JSON-RPC body");
    assert_eq!(rpc["result"]["isError"], json!(false), "tool error: {rpc}");
    let text = rpc["result"]["content"][0]["text"]
        .as_str()
        .expect("tool text content");
    serde_json::from_str(text).expect("tool payload JSON")
}

#[tokio::test]
async fn ipc_and_mcp_refuse_non_loopback_and_enforce_auth_origin_csp_and_mcp_flow() {
    // Both IPC and MCP refuse non-loopback binds.
    let mut config = IpcServerConfig::loopback().with_token(TOKEN).with_port(0);
    config.bind_addr = "0.0.0.0".parse().unwrap();
    let error = start_ipc_server(config, new_app_state(AppConfig::default()))
        .await
        .expect_err("IPC refuses 0.0.0.0");
    assert!(matches!(error, IpcError::NonLoopbackBind(_)));
    let mut config = IpcServerConfig::loopback().with_token(TOKEN).with_port(0);
    config.bind_addr = "192.168.1.25".parse().unwrap();
    assert!(matches!(
        start_ipc_server(config, new_app_state(AppConfig::default())).await,
        Err(IpcError::NonLoopbackBind(_))
    ));
    for bind in ["0.0.0.0", "10.0.0.7"] {
        let mcp_config = McpServerConfig {
            bind_addr: bind.parse().unwrap(),
            port: 0,
            token: "mcp-token".to_owned(),
        };
        let error = start_mcp_server(mcp_config, new_app_state(AppConfig::default()))
            .await
            .expect_err("MCP refuses non-loopback");
        assert!(matches!(error, IpcError::NonLoopbackBind(_)));
    }

    // Static UI dist with a file outside the root to detect traversal leaks.
    let base = temp_dir("static-ui-security");
    let dist = base.join("dist");
    std::fs::create_dir_all(dist.join("assets")).unwrap();
    std::fs::write(
        dist.join("index.html"),
        "<!doctype html><html><body>nectarpilot-e2e-ui</body></html>",
    )
    .unwrap();
    std::fs::write(dist.join("assets/app.js"), "console.log('assets-ok');").unwrap();
    std::fs::write(base.join("secret.txt"), "TOP-SECRET-OUTSIDE-ROOT").unwrap();

    let state = new_app_state(AppConfig::default());
    let config = IpcServerConfig::loopback()
        .with_port(0)
        .with_token(TOKEN)
        .with_ui_dist_dir(&dist);
    let handle = start_ipc_server(config, state.clone())
        .await
        .expect("IPC starts");
    let addr = handle.addr;
    let auth = format!("Bearer {TOKEN}");

    // Missing / wrong bearer token returns 401 on all protected endpoints.
    let rpc_body = r#"{"namespace":"Control","method":"Status","params":{}}"#;
    assert_eq!(
        http_request(addr, "POST", "/api/rpc", &[], Some(rpc_body))
            .await
            .status,
        401
    );
    assert_eq!(
        http_request(
            addr,
            "POST",
            "/api/rpc",
            &[("Authorization", "Bearer wrong-token")],
            Some(rpc_body),
        )
        .await
        .status,
        401
    );
    let base_ws = format!("ws://{addr}");
    assert_eq!(ws_status(&format!("{base_ws}/ws/state")).await, 401);
    assert_eq!(
        ws_status(&format!("{base_ws}/ws/state?token=wrong")).await,
        401
    );
    assert_eq!(ws_status(&format!("{base_ws}/link")).await, 401);
    assert_eq!(ws_status(&format!("{base_ws}/link?token=wrong")).await, 401);
    // Valid token succeeds.
    let ok = http_request(
        addr,
        "POST",
        "/api/rpc",
        &[("Authorization", auth.as_str())],
        Some(rpc_body),
    )
    .await;
    assert_eq!(ok.status, 200);

    // Disallowed Origin -> 403; allowed loopback/Tauri origins pass.
    let evil = http_request(
        addr,
        "POST",
        "/api/rpc",
        &[
            ("Authorization", auth.as_str()),
            ("Origin", "https://evil.example"),
        ],
        Some(rpc_body),
    )
    .await;
    assert_eq!(evil.status, 403);
    let evil_health = http_request(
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
    assert_eq!(evil_health.status, 403);
    for origin in ["tauri://localhost", "http://tauri.localhost", "http://127.0.0.1:39124"] {
        let response = http_request(
            addr,
            "GET",
            "/api/health",
            &[("Authorization", auth.as_str()), ("Origin", origin)],
            None,
        )
        .await;
        assert_eq!(response.status, 200, "origin {origin} should pass");
    }
    let evil_host = http_request(
        addr,
        "GET",
        "/api/health",
        &[
            ("Authorization", auth.as_str()),
            ("Host", "evil.example"),
        ],
        None,
    )
    .await;
    assert_eq!(evil_host.status, 403);

    // Static UI serves strict CSP and blocks path traversal.
    let root = http_request(addr, "GET", "/", &[], None).await;
    assert_eq!(root.status, 200);
    assert_eq!(
        root.headers
            .get("content-security-policy")
            .map(String::as_str),
        Some(STATIC_CSP_HEADER)
    );
    assert!(root.body.contains("nectarpilot-e2e-ui"));
    let asset = http_request(addr, "GET", "/assets/app.js", &[], None).await;
    assert_eq!(asset.status, 200);
    assert_eq!(
        asset
            .headers
            .get("content-security-policy")
            .map(String::as_str),
        Some(STATIC_CSP_HEADER)
    );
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
            "secret leaked for {path}"
        );
    }
    handle.shutdown();

    // MCP server: auth, origin, JSON-RPC flow and protected-path rollback.
    let mcp_token = "mcp-secure-token";
    let mcp_state = new_app_state(AppConfig::default());
    let mcp_handle = start_mcp_server(
        McpServerConfig {
            bind_addr: "127.0.0.1".parse().unwrap(),
            port: 0,
            token: mcp_token.to_owned(),
        },
        mcp_state.clone(),
    )
    .await
    .expect("MCP starts");
    let mcp_addr = mcp_handle.addr;
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    assert_eq!(mcp_post(mcp_addr, None, &ping, &[]).await.status, 401);
    assert_eq!(
        mcp_post(mcp_addr, Some("wrong-token"), &ping, &[]).await.status,
        401
    );
    assert_eq!(
        mcp_post(
            mcp_addr,
            Some(mcp_token),
            &ping,
            &[("Origin", "https://evil.example")],
        )
        .await
        .status,
        403
    );
    assert_eq!(
        mcp_post(
            mcp_addr,
            Some(mcp_token),
            &ping,
            &[("Origin", "http://tauri.localhost")],
        )
        .await
        .status,
        200
    );

    // 401 also applies to /mcp paths with valid method even without Origin.
    let missing = http_request(mcp_addr, "POST", "/mcp", &[], Some(&ping.to_string())).await;
    assert_eq!(missing.status, 401);

    // initialize -> tools/list -> np_set_path -> np_get_state -> np_reset_paths.
    let initialize = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "e2e-security", "version": "1.0" }
        }
    });
    let response = mcp_post(mcp_addr, Some(mcp_token), &initialize, &[]).await;
    assert_eq!(response.status, 200);
    let rpc: Value = serde_json::from_str(&response.body).unwrap();
    assert_eq!(rpc["result"]["serverInfo"]["name"], json!("nectarpilot-mcp"));
    assert!(rpc["result"]["capabilities"]["tools"].is_object());

    let list = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} });
    let response = mcp_post(mcp_addr, Some(mcp_token), &list, &[]).await;
    let rpc: Value = serde_json::from_str(&response.body).unwrap();
    let tools = rpc["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|tool| tool["name"].as_str().unwrap()).collect();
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

    let set_call = json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {
            "name": "np_set_path",
            "arguments": { "path": "state.security_probe", "value": { "ok": true } }
        }
    });
    let payload = mcp_tool_payload(&mcp_post(mcp_addr, Some(mcp_token), &set_call, &[]).await);
    assert_eq!(payload["ok"], json!(true));
    assert_eq!(
        mcp_state.store.get_path("state.security_probe"),
        Some(json!({ "ok": true }))
    );

    let get_call = json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "tools/call",
        "params": { "name": "np_get_state", "arguments": { "path": "state.security_probe" } }
    });
    let payload = mcp_tool_payload(&mcp_post(mcp_addr, Some(mcp_token), &get_call, &[]).await);
    assert_eq!(payload["exists"], json!(true));
    assert_eq!(payload["value"], json!({ "ok": true }));

    let reset_call = json!({
        "jsonrpc": "2.0",
        "id": 5,
        "method": "tools/call",
        "params": { "name": "np_reset_paths", "arguments": {} }
    });
    let payload = mcp_tool_payload(&mcp_post(mcp_addr, Some(mcp_token), &reset_call, &[]).await);
    assert!(payload["reset"].as_u64().unwrap() >= 1);
    assert!(payload["paths"]
        .as_array()
        .unwrap()
        .iter()
        .any(|path| path == "state.security_probe"));
    assert_eq!(mcp_state.store.get_path("state.security_probe"), None);

    let get_after = json!({
        "jsonrpc": "2.0",
        "id": 6,
        "method": "tools/call",
        "params": { "name": "np_get_state", "arguments": { "path": "state.security_probe" } }
    });
    let payload = mcp_tool_payload(&mcp_post(mcp_addr, Some(mcp_token), &get_after, &[]).await);
    assert_eq!(payload["exists"], json!(false));

    // Protected path mutation is refused as a tool error.
    let blocked = json!({
        "jsonrpc": "2.0",
        "id": 7,
        "method": "tools/call",
        "params": {
            "name": "np_set_path",
            "arguments": { "path": "settings.safety.dry_run_default", "value": false }
        }
    });
    let response = mcp_post(mcp_addr, Some(mcp_token), &blocked, &[]).await;
    let rpc: Value = serde_json::from_str(&response.body).unwrap();
    assert_eq!(rpc["result"]["isError"], json!(true));
    assert_eq!(
        mcp_state.store.get_path("settings.safety.dry_run_default"),
        Some(json!(true))
    );

    mcp_handle.shutdown();
    let _ = std::fs::remove_dir_all(&base);
}

// ---------------------------------------------------------------------------
// 5. Config safety, quarantine & secret redaction
// ---------------------------------------------------------------------------

#[test]
fn config_validation_quarantine_redaction_and_webhook_safety() {
    // Safe defaults validate cleanly.
    let defaults = AppConfig::default();
    defaults.validate().expect("default config valid");
    assert!(defaults.capture.dry_run);
    assert!(defaults.safety.dry_run_default);
    assert!(defaults.safety.enable_kill_switch);
    assert!(!defaults.relay.enabled);
    assert!(!defaults.relay.allow_lan);
    assert!(!defaults.remote.enabled);
    assert!(!defaults.telemetry.enabled);
    assert!(!defaults.telemetry.crash_reports);
    assert!(!defaults.telemetry.anonymous_metrics);

    // Non-loopback relay bind without allow_lan is rejected.
    let mut config = AppConfig::default();
    config.relay.bind_addr = "0.0.0.0".to_owned();
    config.relay.allow_lan = false;
    assert!(config.validate().is_err());
    config.relay.allow_lan = true;
    config.validate().expect("explicit LAN opt-in allowed");

    // Remote enabled without session approval is rejected.
    let mut config = AppConfig::default();
    config.remote.enabled = true;
    config.remote.require_session_approval = false;
    assert!(config.validate().is_err());

    // Telemetry sub-switches without master switch are rejected.
    let mut config = AppConfig::default();
    config.telemetry.crash_reports = true;
    assert!(config.validate().is_err());
    let mut config = AppConfig::default();
    config.telemetry.anonymous_metrics = true;
    assert!(config.validate().is_err());
    config.telemetry.enabled = true;
    config.validate().expect("explicit telemetry opt-in allowed");

    // Plain http:// Discord webhook URL rejected by config validation.
    let mut config = AppConfig::default();
    config.discord.webhook_url =
        "http://discord.com/api/webhooks/123456789/abcdefTOKENvalue".to_owned();
    assert!(config.validate().is_err());

    // Corrupt YAML/JSON files are quarantined to *.corrupt-*.
    let dir = temp_dir("quarantine");
    let yaml_path = dir.join("config.yaml");
    std::fs::write(&yaml_path, "schema_version: [not valid yaml").unwrap();
    let (loaded, quarantined) =
        load_yaml_or_quarantine::<AppConfig>(&yaml_path).expect("yaml load");
    assert_eq!(loaded, AppConfig::default());
    let quarantined = quarantined.expect("yaml quarantined");
    assert!(!yaml_path.exists());
    assert!(quarantined.exists());
    let name = quarantined.file_name().unwrap().to_string_lossy();
    assert!(name.starts_with("config.yaml.corrupt-"), "{name}");

    let json_path = dir.join("state.json");
    std::fs::write(&json_path, "{ not valid json").unwrap();
    let (loaded, quarantined) =
        load_json_or_quarantine::<Value>(&json_path).expect("json load");
    assert_eq!(loaded, Value::Null);
    let quarantined = quarantined.expect("json quarantined");
    assert!(!json_path.exists());
    let name = quarantined.file_name().unwrap().to_string_lossy();
    assert!(name.starts_with("state.json.corrupt-"), "{name}");

    // Missing files yield defaults with no quarantine.
    let (missing, quarantined) =
        load_yaml_or_quarantine::<AppConfig>(&dir.join("missing.yaml")).unwrap();
    assert_eq!(missing, AppConfig::default());
    assert!(quarantined.is_none());

    // Sanitized preset export scrubs webhooks + private server links.
    let mut preset = PresetConfig::default();
    preset.discord.webhook_url =
        "https://discord.com/api/webhooks/123456789/abcdefTOKENvalue".to_owned();
    preset.join.private_server_link =
        "https://www.roblox.com/games/1?privateServerLinkCode=TOPSECRET".to_owned();
    let yaml = export_sanitized_preset(&preset).expect("export sanitized preset");
    assert!(!yaml.contains("abcdefTOKENvalue"));
    assert!(!yaml.contains("TOPSECRET"));
    assert!(yaml.contains("[REDACTED]"));
    let reimported = import_preset_yaml(&yaml).expect("sanitized preset re-imports");
    assert_eq!(reimported.discord.webhook_url, "[REDACTED]");
    assert_eq!(reimported.join.private_server_link, "[REDACTED]");
    let library = PresetLibrary::new();
    assert!(library.presets.contains_key("Default"));

    // Free-form redaction scrubs Discord tokens, webhooks, bearer tokens,
    // Roblox private server links, and .ROBLOSECURITY cookies.
    let text = "hook https://discord.com/api/webhooks/42/zyxwvutSECRET \
                Authorization: Bearer superSecretToken123 \
                link https://www.roblox.com/games/1?privateServerLinkCode=TOPSECRET \
                Cookie: .ROBLOSECURITY=evil-cookie-value; path=/";
    let redacted = redact_string_secrets(text);
    for secret in [
        "zyxwvutSECRET",
        "superSecretToken123",
        "TOPSECRET",
        "evil-cookie-value",
    ] {
        assert!(!redacted.contains(secret), "secret leaked: {secret} in {redacted}");
    }
    assert!(redacted.contains("[REDACTED]"));

    // Webhook reporting defaults to disabled and rejects plain http://.
    let webhook = WebhookConfig::default();
    assert!(!webhook.enabled);
    assert_eq!(
        validate_webhook_url("http://discord.com/api/webhooks/123/abcdefTOKENvalue"),
        Err(WebhookError::InsecureScheme)
    );
    assert_eq!(
        validate_webhook_url(""),
        Err(WebhookError::EmptyUrl)
    );
    assert!(matches!(
        validate_webhook_url("https://example.com/api/webhooks/123/abcdefTOKENvalue"),
        Err(WebhookError::NotDiscordHost(_))
    ));
    let mut insecure = WebhookConfig::new("http://discord.com/api/webhooks/123/abcdefTOKENvalue");
    insecure.set_enabled(true);
    let transport = RecordingWebhookTransport::new();
    let session = tracker_preview_session();
    let preview = nectarpilot_engine::reporting::ReportPreview::build(
        nectarpilot_engine::reporting::ReportTheme::Midnight,
        &session,
        None,
        None,
        false,
        1_700_000_000_000,
    );
    assert_eq!(
        insecure.send(&preview, Some(&transport)).unwrap_err(),
        WebhookError::InsecureScheme
    );
    assert_eq!(transport.count(), 0);
    let disabled_delivery = webhook.send(&preview, Some(&transport)).unwrap();
    assert!(!disabled_delivery.was_sent());
    assert_eq!(transport.count(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

fn tracker_preview_session() -> nectarpilot_core::SessionStats {
    nectarpilot_core::SessionStats {
        started_at: 1_700_000_000,
        ended_at: Some(1_700_003_600),
        duration_secs: 3_600,
        account: "Main".to_owned(),
        preset: "Default".to_owned(),
        honey_collected: 1_000,
        ..nectarpilot_core::SessionStats::default()
    }
}

// ---------------------------------------------------------------------------
// 6. Platform kill switch enforcement
// ---------------------------------------------------------------------------

#[test]
fn platform_live_input_kill_switch_and_dry_run_safety() {
    // DryRunInput records actions and never touches the OS.
    let mut dry = DryRunInput::new(100);
    assert_eq!(dry.name(), "dry-run");
    dry.move_to(10.0, 20.0).unwrap();
    dry.click(MouseButton::Left).unwrap();
    dry.key_down("w").unwrap();
    dry.key_up("w").unwrap();
    assert_eq!(dry.len(), 4);
    use nectarpilot_platform::InputAction;
    assert_eq!(
        dry.actions(),
        &[
            InputAction::MoveTo { x: 10.0, y: 20.0 },
            InputAction::Click(MouseButton::Left),
            InputAction::KeyDown("w".to_owned()),
            InputAction::KeyUp("w".to_owned()),
        ]
    );
    let mut capture = StaticCapture::demo();
    assert_eq!(capture.name(), "mock-demo");
    assert!(capture.capture().is_ok());

    // Live input requires an explicit LiveInputUnlock and an inactive kill
    // switch. With the kill switch active, every backend refuses all input.
    let unlock = LiveInputUnlock::acknowledge_live_input();
    let _ = unlock;

    let mut linux = LinuxInputBackend::new(
        LiveInputUnlock::acknowledge_live_input(),
        Arc::new(AtomicBool::new(true)),
        600,
    );
    for result in [
        linux.move_to(1.0, 2.0),
        linux.click(MouseButton::Left),
        linux.key_down("w"),
        linux.key_up("w"),
    ] {
        assert_eq!(
            result.unwrap_err(),
            PlatformError::Input("kill switch active".to_owned())
        );
    }

    let mut macos = MacOsInputBackend::new(
        LiveInputUnlock::acknowledge_live_input(),
        Arc::new(AtomicBool::new(true)),
        600,
    );
    assert_eq!(
        macos.move_to(1.0, 2.0).unwrap_err(),
        PlatformError::Input("kill switch active".to_owned())
    );

    #[cfg(windows)]
    {
        use nectarpilot_platform::WindowsInputBackend;
        let flag = Arc::new(AtomicBool::new(true));
        let mut backend = WindowsInputBackend::new(
            LiveInputUnlock::acknowledge_live_input(),
            flag.clone(),
            600,
        );
        assert_eq!(backend.name(), "windows-sendinput");
        assert!(backend
            .kill_switch_flag()
            .load(std::sync::atomic::Ordering::SeqCst));
        let expected = PlatformError::Input("kill switch active".to_owned());
        assert_eq!(backend.move_to(10.0, 20.0).unwrap_err(), expected);
        assert_eq!(backend.click(MouseButton::Left).unwrap_err(), expected);
        assert_eq!(backend.click(MouseButton::Right).unwrap_err(), expected);
        assert_eq!(backend.click(MouseButton::Middle).unwrap_err(), expected);
        assert_eq!(backend.key_down("w").unwrap_err(), expected);
        assert_eq!(backend.key_up("w").unwrap_err(), expected);
        // Invalid keys are also refused before key parsing/injection.
        assert_eq!(backend.key_down("not-a-key").unwrap_err(), expected);
    }
}

// ---------------------------------------------------------------------------
// 7. Model registry gates
// ---------------------------------------------------------------------------

fn model_entry(
    id: &str,
    file: &str,
    license: &str,
    sha256: &str,
    size_bytes: u64,
    card: &str,
) -> ModelEntry {
    ModelEntry {
        id: id.to_owned(),
        kind: ModelKind::TokenDetector,
        file: file.to_owned(),
        sha256: sha256.to_owned(),
        size_bytes,
        license: license.to_owned(),
        spdx_allowed: false,
        input_width: 640,
        input_height: 640,
        class_ids: vec!["pollen".to_owned()],
        model_card_path: card.to_owned(),
    }
}

#[test]
fn model_registry_rejects_agpl_unsafe_formats_hash_mismatch_and_traversal() {
    assert!(matches!(
        validate_license("AGPL-3.0"),
        Err(VisionError::DisallowedLicense(_))
    ));
    assert!(validate_license("MIT").is_ok());
    assert!(matches!(
        validate_model_extension(Path::new("weights.bin")),
        Err(VisionError::UnsafeModelFormat(_))
    ));
    assert!(matches!(
        validate_model_extension(Path::new("weights.pkl")),
        Err(VisionError::UnsafeModelFormat(_))
    ));
    assert!(validate_model_extension(Path::new("weights.onnx")).is_ok());

    let dir = temp_dir("model-registry");
    let manifest = |entry: ModelEntry| ModelManifest {
        version: 1,
        models: vec![entry],
    };

    // AGPL license is rejected even with a valid file/format.
    let agpl = model_entry("m1", "model.onnx", "AGPL-3.0", &"0".repeat(64), 3, "MODEL_CARD.md");
    assert!(matches!(
        ModelRegistry::from_manifest(&dir, manifest(agpl)),
        Err(VisionError::DisallowedLicense(_))
    ));

    // .bin and .pkl model blobs are rejected before any file read.
    for bad_file in ["model.bin", "model.pkl"] {
        let entry = model_entry("m2", bad_file, "MIT", &"0".repeat(64), 3, "MODEL_CARD.md");
        assert!(matches!(
            ModelRegistry::from_manifest(&dir, manifest(entry)),
            Err(VisionError::UnsafeModelFormat(_))
        ));
    }

    // Path traversal is rejected in manifest entries and safe path resolution.
    let traversal = model_entry(
        "m3",
        "../escape.onnx",
        "MIT",
        &"0".repeat(64),
        3,
        "MODEL_CARD.md",
    );
    assert!(matches!(
        ModelRegistry::from_manifest(&dir, manifest(traversal)),
        Err(VisionError::PathTraversal(_))
    ));
    assert!(matches!(
        safe_resolve_model_path(&dir, "../escape.onnx"),
        Err(VisionError::PathTraversal(_))
    ));
    assert!(matches!(
        safe_resolve_model_path(&dir, "/absolute/model.onnx"),
        Err(VisionError::PathTraversal(_))
    ));

    // SHA-256 mismatch is detected on verification.
    std::fs::write(dir.join("model.onnx"), [1u8, 2, 3]).unwrap();
    std::fs::write(dir.join("MODEL_CARD.md"), "# Model Card\n").unwrap();
    let valid = model_entry("m4", "model.onnx", "MIT", &"0".repeat(64), 3, "MODEL_CARD.md");
    let registry =
        ModelRegistry::from_manifest(&dir, manifest(valid)).expect("manifest validates");
    assert_eq!(registry.len(), 1);
    assert!(registry.resolve_path("m4").unwrap().ends_with("model.onnx"));
    assert!(matches!(
        registry.verify_entry("m4"),
        Err(VisionError::HashMismatch { .. })
    ));
    assert!(registry.verify_model_card("m4").is_ok());
    assert!(matches!(
        registry.resolve_path("missing"),
        Err(VisionError::ModelNotFound(_))
    ));
    let _ = std::fs::remove_dir_all(&dir);
}
