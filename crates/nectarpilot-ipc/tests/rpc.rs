mod common;

use common::*;
use nectarpilot_core::AppConfig;
use nectarpilot_ipc::{IpcServerConfig, RemotePermission};
use serde_json::json;

#[tokio::test]
async fn rpc_exercises_all_ten_namespaces_and_sanitizes_presets() {
    let (handle, state) = start_default_ipc().await;
    let addr = handle.addr;
    let token = TEST_TOKEN;

    // ---- Control ---------------------------------------------------------
    let status = rpc_ok(addr, token, "Control", "Status", json!({})).await;
    assert_eq!(status["state"], json!("idle"));
    assert_eq!(status["dry_run"], json!(true));
    let started = rpc_ok(addr, token, "Control", "Start", json!({})).await;
    assert_eq!(started["state"], json!("capturing"));
    let paused = rpc_ok(addr, token, "Control", "Pause", json!({})).await;
    assert_eq!(paused["state"], json!("paused"));
    let _ = rpc_ok(addr, token, "Control", "Stop", json!({})).await;
    let killed = rpc_ok(addr, token, "Control", "KillSwitch", json!({})).await;
    assert_eq!(killed["kill_switch"], json!(true));
    assert_eq!(killed["state"], json!("stopped"));
    let reset = rpc_ok(addr, token, "Control", "ResetKillSwitch", json!({})).await;
    assert_eq!(reset["kill_switch"], json!(false));
    let hop = rpc_ok(addr, token, "Control", "HopServer", json!({})).await;
    assert_eq!(hop["hopped"], json!(true));
    let refreshed = rpc_ok(addr, token, "Control", "RefreshPlanterSchedule", json!({})).await;
    assert!(refreshed["horizon_minutes"].as_u64().unwrap() >= 5);
    let cleared = rpc_ok(addr, token, "Control", "ClearPlanterSchedule", json!({})).await;
    assert_eq!(cleared["cleared"], json!(true));
    let preview = rpc_ok(addr, token, "Control", "TriggerReportPreview", json!({})).await;
    assert!(preview["preview"]["title"].is_string());
    assert!(preview["payload"].is_object());

    // ---- Field -----------------------------------------------------------
    let fields = rpc_ok(addr, token, "Field", "ListFields", json!({})).await;
    assert_eq!(fields["fields"].as_array().unwrap().len(), 15);
    let patterns = rpc_ok(addr, token, "Field", "ListPatterns", json!({})).await;
    let pattern_list = patterns["patterns"].as_array().unwrap();
    assert!(!pattern_list.is_empty());
    let first_pattern = pattern_list[0]["id"].as_str().unwrap().to_owned();
    let loaded = rpc_ok(
        addr,
        token,
        "Field",
        "LoadPattern",
        json!({ "name": first_pattern }),
    )
    .await;
    assert_eq!(loaded["loaded"], json!(true));
    assert_eq!(
        state.store.get_path("state.active_pattern"),
        Some(json!(first_pattern))
    );
    let saved = rpc_ok(
        addr,
        token,
        "Field",
        "SavePattern",
        json!({
            "id": "rpc_test_pattern",
            "kind": "yaml",
            "source": "name: RPC Test Pattern\nsteps:\n  - op: sleep\n    ms: 10\n"
        }),
    )
    .await;
    assert_eq!(saved["saved"], json!(true));
    let patterns = rpc_ok(addr, token, "Field", "ListPatterns", json!({})).await;
    assert!(patterns["patterns"]
        .as_array()
        .unwrap()
        .iter()
        .any(|pattern| pattern["id"] == "rpc_test_pattern"));
    let moved = rpc_ok(
        addr,
        token,
        "Field",
        "MoveAlt",
        json!({ "field": "bamboo" }),
    )
    .await;
    assert_eq!(moved["moved"], json!(true));
    assert_eq!(moved["field"], json!("bamboo"));
    let reset_alt = rpc_ok(addr, token, "Field", "ResetAlt", json!({})).await;
    assert_eq!(reset_alt["reset"], json!(true));

    // ---- Preset ----------------------------------------------------------
    let list = rpc_ok(addr, token, "Preset", "List", json!({})).await;
    assert_eq!(list["active"], json!("Default"));
    let _ = rpc_ok(
        addr,
        token,
        "Preset",
        "Create",
        json!({ "name": "CreatedPreset" }),
    )
    .await;
    let _ = rpc_ok(
        addr,
        token,
        "Preset",
        "Duplicate",
        json!({ "source": "CreatedPreset", "new_name": "DupPreset" }),
    )
    .await;
    let _ = rpc_ok(
        addr,
        token,
        "Preset",
        "Rename",
        json!({ "old_name": "DupPreset", "new_name": "RenamedPreset" }),
    )
    .await;
    let _ = rpc_ok(
        addr,
        token,
        "Preset",
        "Delete",
        json!({ "name": "RenamedPreset" }),
    )
    .await;
    let preset_yaml = r#"discord:
  enabled: true
  webhook_url: "https://discord.com/api/webhooks/123456789/secret-token-abc123"
join:
  private_server_link: "https://www.roblox.com/games/123?privateServerLinkCode=SECRETCODE999"
"#;
    let _ = rpc_ok(
        addr,
        token,
        "Preset",
        "Import",
        json!({ "name": "SecretPreset", "yaml": preset_yaml }),
    )
    .await;
    let exported = rpc_ok(
        addr,
        token,
        "Preset",
        "ExportSanitized",
        json!({ "name": "SecretPreset" }),
    )
    .await;
    let exported_yaml = exported
        .as_str()
        .expect("ExportSanitized returns YAML string");
    assert!(exported_yaml.contains("[REDACTED]"), "{exported_yaml}");
    assert!(
        !exported_yaml.contains("secret-token-abc123"),
        "{exported_yaml}"
    );
    assert!(!exported_yaml.contains("SECRETCODE999"), "{exported_yaml}");
    assert!(
        !exported_yaml.contains("discord.com/api/webhooks"),
        "{exported_yaml}"
    );
    // Sanitized YAML can be re-imported.
    let _ = rpc_ok(
        addr,
        token,
        "Preset",
        "Import",
        json!({ "name": "SanitizedRoundTrip", "yaml": exported_yaml }),
    )
    .await;
    let active = rpc_ok(
        addr,
        token,
        "Preset",
        "SetActive",
        json!({ "name": "CreatedPreset" }),
    )
    .await;
    assert_eq!(active["active"], json!("CreatedPreset"));
    let _ = rpc_ok(
        addr,
        token,
        "Preset",
        "SetActive",
        json!({ "name": "Default" }),
    )
    .await;

    // ---- Planter ---------------------------------------------------------
    let planter_state = rpc_ok(addr, token, "Planter", "GetState", json!({})).await;
    assert!(planter_state["config"].is_object());
    assert!(planter_state["runtime"].is_object());
    let adjusted = rpc_ok(
        addr,
        token,
        "Planter",
        "AdjustPlanter",
        json!({ "now_minute": 12.5 }),
    )
    .await;
    assert_eq!(adjusted["now_minute"], json!(12.5));
    let action = rpc_ok(
        addr,
        token,
        "Planter",
        "RunAction",
        json!({ "action": "plant" }),
    )
    .await;
    assert_eq!(action["ran"], json!(true));
    let prediction = rpc_ok(
        addr,
        token,
        "Planter",
        "PredictHorizon",
        json!({ "horizon_minutes": 120 }),
    )
    .await;
    assert_eq!(prediction["horizon_minutes"], json!(120));
    let combo = rpc_ok(addr, token, "Planter", "ResetCombo", json!({})).await;
    assert_eq!(combo["reset"], json!(true));

    // ---- ProfileStudio ---------------------------------------------------
    let profiles = rpc_ok(addr, token, "ProfileStudio", "ListProfiles", json!({})).await;
    let entries = profiles["profiles"].as_array().unwrap();
    assert!(entries.len() >= 5);
    let profile_name = entries[0]["name"].as_str().unwrap().to_owned();
    let profile_value = rpc_ok(
        addr,
        token,
        "ProfileStudio",
        "GetProfile",
        json!({ "name": profile_name }),
    )
    .await;
    assert!(profile_value["version"].is_number());
    let mut profile_obj = profile_value.clone();
    profile_obj.as_object_mut().unwrap().remove("hash");
    let mut saved_profile = profile_obj.clone();
    saved_profile["name"] = json!("RpcSavedProfile");
    let saved = rpc_ok(
        addr,
        token,
        "ProfileStudio",
        "SaveProfile",
        json!({ "name": "RpcSavedProfile", "profile": saved_profile }),
    )
    .await;
    assert_eq!(saved["saved"], json!(true));
    let mut imported_profile = profile_obj.clone();
    imported_profile["name"] = json!("ImportedProfile");
    let imported = rpc_ok(
        addr,
        token,
        "ProfileStudio",
        "ImportProfile",
        json!({ "content": serde_json::to_string(&imported_profile).unwrap() }),
    )
    .await;
    assert_eq!(imported["imported"], json!(true));
    let selected = rpc_ok(
        addr,
        token,
        "ProfileStudio",
        "SelectProfile",
        json!({ "name": "ImportedProfile" }),
    )
    .await;
    assert_eq!(selected["selected"], json!(true));
    {
        let engine = state.lock_engine();
        assert_eq!(engine.context().active_profile.name, "ImportedProfile");
    }
    let reloaded = rpc_ok(
        addr,
        token,
        "ProfileStudio",
        "ReloadProfile",
        json!({ "name": "ImportedProfile" }),
    )
    .await;
    assert_eq!(reloaded["reloaded"], json!(true));
    let recordings = rpc_ok(addr, token, "ProfileStudio", "ListRecordings", json!({})).await;
    assert!(recordings["recordings"].is_array());
    let step = rpc_ok(
        addr,
        token,
        "ProfileStudio",
        "StepRecording",
        json!({ "index": 0, "ticks": [ { "tick": 1, "field": "bamboo" } ] }),
    )
    .await;
    assert_eq!(step["tick"]["tick"], json!(1));

    // ---- System ----------------------------------------------------------
    let doctor = rpc_ok(addr, token, "System", "Doctor", json!({})).await;
    assert_eq!(doctor["ok"], json!(true));
    assert!(doctor["checks"].is_array());
    let backends = rpc_ok(addr, token, "System", "BackendStatuses", json!({})).await;
    assert_eq!(backends["backends"].as_array().unwrap().len(), 4);
    let windows = rpc_ok(addr, token, "System", "ListWindows", json!({})).await;
    assert!(!windows["windows"].as_array().unwrap().is_empty());
    let capture = rpc_ok(addr, token, "System", "ProbeCapture", json!({})).await;
    assert_eq!(capture["width"], json!(320));
    assert!(!capture["detections"].as_array().unwrap().is_empty());
    let diagnostics = rpc_ok(addr, token, "System", "ExportDiagnostics", json!({})).await;
    assert_eq!(diagnostics["redacted"], json!(true));
    let diagnostics_text = diagnostics.to_string();
    assert!(!diagnostics_text.contains("secret-token-abc123"));
    let reset_settings = rpc_ok(addr, token, "System", "ResetSettings", json!({})).await;
    assert_eq!(reset_settings["reset"], json!(true));
    let logs = rpc_ok(addr, token, "System", "GetLogs", json!({ "limit": 20 })).await;
    assert!(logs["logs"].is_array());

    // ---- Theme -----------------------------------------------------------
    let theme = rpc_ok(addr, token, "Theme", "GetTheme", json!({})).await;
    assert_eq!(theme["theme"], json!("dark"));
    let theme = rpc_ok(
        addr,
        token,
        "Theme",
        "SetTheme",
        json!({ "theme": "light" }),
    )
    .await;
    assert_eq!(theme["theme"], json!("light"));
    let theme = rpc_ok(addr, token, "Theme", "GetTheme", json!({})).await;
    assert_eq!(theme["theme"], json!("light"));
    let scheme = rpc_ok(
        addr,
        token,
        "Theme",
        "SetColorScheme",
        json!({ "color_scheme": "blue" }),
    )
    .await;
    assert_eq!(scheme["color_scheme"], json!("blue"));
    let scheme = rpc_ok(addr, token, "Theme", "GetColorScheme", json!({})).await;
    assert_eq!(scheme["color_scheme"], json!("blue"));
    let bad_theme = rpc_err(addr, token, "Theme", "SetTheme", json!({ "theme": "neon" })).await;
    assert!(bad_theme["message"].is_string());

    // ---- Dashboard -------------------------------------------------------
    let snapshot = rpc_ok(addr, token, "Dashboard", "Snapshot", json!({})).await;
    assert!(snapshot["engine"].is_object());
    assert!(snapshot["relay"].is_object());
    let timer = rpc_ok(
        addr,
        token,
        "Dashboard",
        "AdjustTimer",
        json!({ "id": "frenzy", "delta_secs": 60 }),
    )
    .await;
    assert_eq!(timer["remaining_secs"], json!(60));
    let timer = rpc_ok(
        addr,
        token,
        "Dashboard",
        "SetTimerEnabled",
        json!({ "id": "frenzy", "enabled": false }),
    )
    .await;
    assert_eq!(timer["running"], json!(false));
    let timer = rpc_ok(
        addr,
        token,
        "Dashboard",
        "MarkTimer",
        json!({ "id": "frenzy" }),
    )
    .await;
    assert_eq!(timer["marked"], json!(true));
    assert_eq!(timer["remaining_secs"], json!(0));
    let skipped = rpc_ok(
        addr,
        token,
        "Dashboard",
        "SkipQuest",
        json!({ "quest": "bears" }),
    )
    .await;
    assert_eq!(skipped["skipped"], json!(true));

    // ---- Relay -----------------------------------------------------------
    let relay_status = rpc_ok(addr, token, "Relay", "Status", json!({})).await;
    assert_eq!(relay_status["policy"], json!("approval"));
    assert!(relay_status["join_code"].is_string());
    let started_relay = rpc_ok(addr, token, "Relay", "StartLocal", json!({})).await;
    assert_eq!(started_relay["started"], json!(true));
    assert_eq!(started_relay["connected"], json!(true));
    let stopped_relay = rpc_ok(addr, token, "Relay", "StopLocal", json!({})).await;
    assert_eq!(stopped_relay["stopped"], json!(true));
    let join_code = relay_status["join_code"].as_str().unwrap().to_owned();
    let connected = rpc_ok(
        addr,
        token,
        "Relay",
        "Connect",
        json!({ "join_code": join_code, "address": "127.0.0.1:39123" }),
    )
    .await;
    assert_eq!(connected["connected"], json!(true));
    let disconnected = rpc_ok(addr, token, "Relay", "Disconnect", json!({})).await;
    assert_eq!(disconnected["disconnected"], json!(true));
    let _ = rpc_err(
        addr,
        token,
        "Relay",
        "ApproveJoin",
        json!({ "request_id": "missing-request" }),
    )
    .await;
    let _ = rpc_err(
        addr,
        token,
        "Relay",
        "DenyJoin",
        json!({ "request_id": "missing-request" }),
    )
    .await;
    let policy = rpc_ok(
        addr,
        token,
        "Relay",
        "SetPolicy",
        json!({ "policy": "trusted_only" }),
    )
    .await;
    assert_eq!(policy["policy"], json!("trusted_only"));
    let rotated = rpc_ok(addr, token, "Relay", "RotateCode", json!({})).await;
    let code = rotated["join_code"].as_str().unwrap();
    assert_eq!(code.len(), 7);
    assert_eq!(rotated["formatted"].as_str().unwrap(), code);
    let trusted = rpc_ok(
        addr,
        token,
        "Relay",
        "TrustIdentity",
        json!({ "identity": "peer-1" }),
    )
    .await;
    assert_eq!(trusted["trusted"], json!(true));
    let banned = rpc_ok(
        addr,
        token,
        "Relay",
        "BanIdentity",
        json!({ "identity": "peer-2" }),
    )
    .await;
    assert_eq!(banned["banned"], json!(true));
    let remote_list = rpc_ok(addr, token, "Relay", "ListRemoteRequests", json!({})).await;
    assert_eq!(remote_list["enabled"], json!(false));
    assert!(remote_list["requests"].as_array().unwrap().is_empty());
    let disabled_error = rpc_err(
        addr,
        token,
        "Relay",
        "ApproveRemote",
        json!({ "request_id": "x" }),
    )
    .await;
    assert_eq!(disabled_error["code"], json!("remote_disabled"));
    let _ = rpc_err(
        addr,
        token,
        "Relay",
        "DenyRemote",
        json!({ "request_id": "x" }),
    )
    .await;
    let _ = rpc_err(addr, token, "Relay", "EndRemoteSession", json!({})).await;

    // ---- Statistics ------------------------------------------------------
    let session = rpc_ok(addr, token, "Statistics", "GetSession", json!({})).await;
    assert_eq!(session["active"], json!(true));
    assert!(session["current_session"].is_object());
    let hourly = rpc_ok(addr, token, "Statistics", "GetHourly", json!({})).await;
    assert!(hourly["hourly"].is_array());
    let history = rpc_ok(addr, token, "Statistics", "GetHistory", json!({})).await;
    assert!(history["sessions"].is_array());

    // Unknown namespace/method produce structured errors.
    let error = rpc_err(addr, token, "Nope", "Nope", json!({})).await;
    assert_eq!(error["code"], json!("rpc_error"));
}

#[tokio::test]
async fn relay_remote_rpc_lifecycle_when_enabled() {
    let mut config = AppConfig::default();
    config.remote.enabled = true;
    let (handle, state) =
        start_ipc(IpcServerConfig::loopback().with_token(TEST_TOKEN), config).await;
    let addr = handle.addr;
    let token = TEST_TOKEN;

    let request = state
        .remote
        .lock()
        .unwrap()
        .request_session("guest-rpc", RemotePermission::Control)
        .unwrap();
    let listed = rpc_ok(addr, token, "Relay", "ListRemoteRequests", json!({})).await;
    assert_eq!(listed["enabled"], json!(true));
    assert_eq!(listed["requests"].as_array().unwrap().len(), 1);
    assert!(listed["active_session"].is_null());

    // Explicitly downgrade to view on approval.
    let approved = rpc_ok(
        addr,
        token,
        "Relay",
        "ApproveRemote",
        json!({ "request_id": request.id, "permission": "view" }),
    )
    .await;
    assert_eq!(approved["approved"], json!(true));
    assert_eq!(approved["session"]["permission"], json!("view"));
    {
        let remote = state.remote.lock().unwrap();
        assert_eq!(
            remote.active_session().unwrap().permission,
            RemotePermission::View
        );
    }

    // Approving a second request while one is active fails.
    let second = state
        .remote
        .lock()
        .unwrap()
        .request_session("guest-2", RemotePermission::View)
        .unwrap();
    let conflict = rpc_err(
        addr,
        token,
        "Relay",
        "ApproveRemote",
        json!({ "request_id": second.id, "permission": "control" }),
    )
    .await;
    assert!(conflict["message"].is_string());

    let ended = rpc_ok(addr, token, "Relay", "EndRemoteSession", json!({})).await;
    assert_eq!(ended["ended"], json!(true));
    assert_eq!(ended["session"]["active"], json!(false));

    let denied = rpc_ok(
        addr,
        token,
        "Relay",
        "DenyRemote",
        json!({ "request_id": second.id }),
    )
    .await;
    assert_eq!(denied["denied"], json!(true));

    let invalid_permission = rpc_err(
        addr,
        token,
        "Relay",
        "ApproveRemote",
        json!({ "request_id": request.id, "permission": "admin" }),
    )
    .await;
    assert!(invalid_permission["message"].is_string());
}
