mod common;

use common::*;
use nectarpilot_core::{builtin_profile, profile_content_hash};
use nectarpilot_ipc::IpcServerConfig;
use serde_json::json;

#[tokio::test]
async fn studio_link_handshake_profile_apply_errors_and_close() {
    let (handle, state) = start_ipc(
        IpcServerConfig::loopback().with_token(TEST_TOKEN),
        nectarpilot_core::AppConfig::default(),
    )
    .await;
    let url = handle.ws_url("/link");
    let mut ws = ws_connect(&url).await;

    // Hello -> HelloOK
    ws_send_json(
        &mut ws,
        &json!({
            "kind": "Hello",
            "payload": { "protocolVersion": 1, "cameraZoom": 1.5 }
        }),
    )
    .await;
    let hello_ok = ws_next_kind(&mut ws, "HelloOK").await;
    assert_eq!(hello_ok["payload"]["protocolVersion"], json!(1));
    assert_eq!(hello_ok["payload"]["cameraZoom"], json!(1.5));
    assert!(hello_ok["payload"]["engineCaps"]["caps"].is_array());
    assert_eq!(state.studio.lock().unwrap().connected_clients, 1);
    assert_eq!(state.studio.lock().unwrap().hellos, 1);

    // ProfileApply (valid profile + matching hash) -> ProfileApplied
    let profile = builtin_profile("red").expect("builtin red profile");
    let hash = profile_content_hash(&profile);
    ws_send_json(
        &mut ws,
        &json!({
            "kind": "ProfileApply",
            "payload": {
                "profile": profile,
                "contentHash": hash,
                "preset": "Default"
            }
        }),
    )
    .await;
    let applied = ws_next_kind(&mut ws, "ProfileApplied").await;
    assert_eq!(applied["payload"]["profileName"], json!(profile.name));
    assert_eq!(applied["payload"]["profileHash"], json!(hash));
    assert_eq!(applied["payload"]["contentHash"], json!(hash));
    assert_eq!(applied["payload"]["confirmed"], json!(true));
    {
        let engine = state.lock_engine();
        assert_eq!(engine.context().active_profile.name, profile.name);
        assert_eq!(engine.context().active_profile_hash, hash);
    }
    assert_eq!(
        state.store.get_path("state.profile_hash"),
        Some(json!(hash))
    );

    // Invalid profile -> ProfileError with a clear error list
    ws_send_json(
        &mut ws,
        &json!({
            "kind": "ProfileApply",
            "payload": {
                "profile": { "version": 99, "name": "", "mode": "" }
            }
        }),
    )
    .await;
    let error = ws_next_kind(&mut ws, "ProfileError").await;
    let errors = error["payload"]["errors"].as_array().expect("errors array");
    assert!(!errors.is_empty());
    assert!(error["payload"]["message"].is_string());

    // Hash mismatch -> ProfileError
    ws_send_json(
        &mut ws,
        &json!({
            "kind": "ProfileApply",
            "payload": {
                "profile": profile,
                "contentHash": "deadbeef"
            }
        }),
    )
    .await;
    let error = ws_next_kind(&mut ws, "ProfileError").await;
    assert_eq!(
        error["payload"]["errors"][0],
        json!(format!(
            "content hash mismatch: expected deadbeef, computed {hash}"
        ))
    );

    // ProfileApply via profilePath
    let base = temp_dir("studio-profile");
    let profile_path = base.join("blue.json");
    let blue = builtin_profile("blue").unwrap();
    nectarpilot_core::save_profile_json(&profile_path, &blue).unwrap();
    ws_send_json(
        &mut ws,
        &json!({
            "kind": "ProfileApply",
            "payload": { "profilePath": profile_path.to_string_lossy() }
        }),
    )
    .await;
    let applied = ws_next_kind(&mut ws, "ProfileApplied").await;
    assert_eq!(applied["payload"]["profileName"], json!(blue.name));

    // Camera + gather auxiliary messages
    ws_send_json(
        &mut ws,
        &json!({
            "kind": "CameraSetYaw",
            "payload": { "yaw": 3 }
        }),
    )
    .await;
    let yaw = ws_next_kind(&mut ws, "CameraSetYaw").await;
    assert_eq!(yaw["payload"]["yaw"], json!(3));
    assert_eq!(yaw["payload"]["saved"], json!(true));

    // StudioClosing -> StudioCloseAck, then connection closes
    ws_send_json(
        &mut ws,
        &json!({
            "kind": "StudioClosing",
            "payload": { "reason": "test done" }
        }),
    )
    .await;
    let ack = ws_next_kind(&mut ws, "StudioCloseAck").await;
    assert_eq!(ack["payload"]["ok"], json!(true));
    assert!(ws_next_json(&mut ws).await.is_none());
    assert_eq!(state.studio.lock().unwrap().connected_clients, 0);
}
