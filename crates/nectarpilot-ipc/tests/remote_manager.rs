mod common;

use common::temp_dir;
use nectarpilot_core::AppConfig;
use nectarpilot_ipc::{IpcError, RemoteManager, RemotePermission, RemoteRequestStatus};
use serde_json::json;

#[test]
fn remote_manager_disabled_by_default_rejects_requests() {
    assert!(!AppConfig::default().remote.enabled);
    assert!(AppConfig::default().remote.require_session_approval);

    let mut manager = RemoteManager::default();
    assert!(!manager.enabled());
    let error = manager
        .request_session("guest", RemotePermission::View)
        .unwrap_err();
    assert!(matches!(error, IpcError::RemoteDisabled));
    assert!(manager.list_requests().is_empty());
    assert!(manager.active_session().is_none());
    assert_eq!(manager.audit_log().len(), 1);
    assert_eq!(manager.audit_log()[0].action, "session_request_rejected");
    assert!(!manager.audit_log()[0].allowed);
}

#[test]
fn remote_manager_requires_host_approval_and_enforces_view_scope() {
    let mut manager = RemoteManager::new(true);
    let request = manager
        .request_session("alice", RemotePermission::Control)
        .unwrap();
    assert_eq!(request.status, RemoteRequestStatus::Pending);
    assert_eq!(request.requested_permission, RemotePermission::Control);
    assert!(manager.active_session().is_none());

    let session = manager
        .approve(&request.id, RemotePermission::View)
        .unwrap();
    assert_eq!(session.permission, RemotePermission::View);
    assert!(session.active);
    assert_eq!(manager.active_session().unwrap().guest, "alice");

    // View may execute read-only RPCs and only read-only RPCs.
    assert!(manager
        .authorize_rpc("Control", "Status", &json!({}))
        .is_ok());
    assert!(manager
        .authorize_rpc("System", "Doctor", &json!({}))
        .is_ok());
    assert!(manager
        .authorize_rpc("Statistics", "GetHistory", &json!({}))
        .is_ok());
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
    let patch_error = manager
        .authorize_patch("settings.capture.dry_run")
        .unwrap_err();
    assert!(matches!(patch_error, IpcError::Forbidden(_)));

    // Ending the session revokes authorization immediately.
    let ended = manager.end_session("active").unwrap();
    assert!(!ended.active);
    assert!(manager.active_session().is_none());
    let error = manager
        .authorize_rpc("Control", "Status", &json!({}))
        .unwrap_err();
    assert!(matches!(error, IpcError::NoActiveRemoteSession));
}

#[test]
fn remote_manager_control_blocks_protected_paths_secrets_and_audits_everything() {
    let audit_dir = temp_dir("remote-audit");
    let audit_file = audit_dir.join("audit.jsonl");
    let mut manager = RemoteManager::new(true).with_audit_file(&audit_file);
    let request = manager
        .request_session("bob", RemotePermission::Control)
        .unwrap();
    let session = manager
        .approve(&request.id, RemotePermission::Control)
        .unwrap();
    assert_eq!(session.permission, RemotePermission::Control);

    // Allowed mutations and commands.
    assert!(manager.authorize_patch("settings.capture.dry_run").is_ok());
    assert!(manager.authorize_patch("state.ui.theme").is_ok());
    assert!(manager
        .authorize_rpc("Control", "Start", &json!({}))
        .is_ok());
    assert!(manager
        .authorize_rpc("Field", "MoveAlt", &json!({ "field": "bamboo" }))
        .is_ok());

    // Blocked protected paths (both relative and settings-prefixed).
    for path in [
        "remote.enabled",
        "settings.remote.enabled",
        "safety.dry_run_default",
        "settings.safety.dry_run_default",
        "relay.allow_lan",
        "settings.relay.allow_lan",
        "settings.discord.token",
        "settings.discord.webhook_url",
        "settings.presets[Default].discord.webhook_url",
        "settings.join.private_server_link",
    ] {
        let error = manager.authorize_patch(path).unwrap_err();
        assert!(
            matches!(error, IpcError::Forbidden(_)),
            "expected control patch block for {path}: {error}"
        );
    }

    // RPC carrying a blocked path param and ResetSettings are rejected too.
    assert!(manager
        .authorize_rpc(
            "Relay",
            "SetPolicy",
            &json!({ "path": "settings.relay.allow_lan" })
        )
        .is_err());
    assert!(manager
        .authorize_rpc("System", "ResetSettings", &json!({}))
        .is_err());

    // Unknown request / denial / duplicate approval paths are audited.
    assert!(matches!(
        manager.deny("missing-request"),
        Err(IpcError::RemoteRequestNotFound(_))
    ));
    assert!(manager.end_session(&session.id).is_ok());
    assert!(matches!(
        manager.approve(&request.id, RemotePermission::Control),
        Err(IpcError::Validation(_))
    ));

    let audit = manager.audit_log();
    assert!(audit
        .iter()
        .any(|entry| entry.action == "session_requested" && entry.allowed));
    assert!(audit
        .iter()
        .any(|entry| entry.action == "session_approved" && entry.allowed));
    assert!(audit
        .iter()
        .any(|entry| entry.action == "patch_allowed" && entry.allowed));
    assert!(audit
        .iter()
        .any(|entry| entry.action == "patch_blocked" && !entry.allowed));
    assert!(audit
        .iter()
        .any(|entry| entry.action == "rpc_allowed" && entry.allowed));
    assert!(audit
        .iter()
        .any(|entry| entry.action == "rpc_blocked" && !entry.allowed));
    assert!(audit
        .iter()
        .any(|entry| entry.action == "session_ended" && entry.allowed));

    // Append-only JSONL file exists and contains every audit entry.
    let file_contents = std::fs::read_to_string(&audit_file).expect("audit file written");
    let lines: Vec<&str> = file_contents
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    assert_eq!(lines.len(), audit.len());
    for line in &lines {
        let parsed: serde_json::Value = serde_json::from_str(line).unwrap();
        assert!(parsed["seq"].as_u64().is_some());
        assert!(parsed["action"].is_string());
        assert!(parsed["allowed"].is_boolean());
    }
}

#[test]
fn remote_manager_deny_and_disable_end_active_session() {
    let mut manager = RemoteManager::new(true);
    let request = manager
        .request_session("carol", RemotePermission::View)
        .unwrap();
    let denied = manager.deny(&request.id).unwrap();
    assert_eq!(denied.status, RemoteRequestStatus::Denied);
    assert!(manager.active_session().is_none());

    let request2 = manager
        .request_session("dave", RemotePermission::Control)
        .unwrap();
    manager
        .approve(&request2.id, RemotePermission::Control)
        .unwrap();
    assert!(manager.active_session().is_some());
    manager.set_enabled(false);
    assert!(manager.active_session().is_none());
    assert!(manager
        .audit_log()
        .iter()
        .any(|entry| entry.action == "session_ended_disabled"));

    // Requests are refused again once disabled.
    let error = manager
        .request_session("eve", RemotePermission::Control)
        .unwrap_err();
    assert!(matches!(error, IpcError::RemoteDisabled));
}
