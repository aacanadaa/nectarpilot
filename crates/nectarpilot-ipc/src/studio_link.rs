//! Profile Studio live link (`WS /link`).
//!
//! Authenticated loopback WebSocket carrying tagged envelopes:
//! `{ "kind": "...", "payload": { ... } }`.
//!
//! The handler integrates with [`crate::server::IpcAppState`]: applied
//! movement profiles are validated, hashed (SHA-256), installed into the
//! automation engine context/gather controller, mirrored into the reactive
//! store, and answered with `ProfileApplied` or `ProfileError` carrying clear
//! error lists.

use std::path::Path;

use axum::extract::ws::{Message, WebSocket};
use futures_util::StreamExt;
use nectarpilot_core::{
    load_profile_file, profile_content_hash, validate_profile, AiMovementProfile,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::server::AppState;

/// Protocol version negotiated by the Studio live link.
pub const LINK_PROTOCOL_VERSION: u32 = 1;

/// Engine capability strings advertised in `EngineCaps` / `HelloOK`.
pub const LINK_ENGINE_CAPS: &[&str] = &[
    "profile.apply",
    "profile.content_hash",
    "gather.start",
    "gather.session",
    "camera.confirm",
    "camera.set_yaw",
    "macro.state",
    "recordings",
    "planter.solver",
];

/// Tagged envelope discriminator carried under `"kind"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LinkKind {
    Hello,
    HelloOK,
    ProfileApply,
    ProfileApplied,
    ProfileError,
    GatherStart,
    GatherSession,
    CameraConfirm,
    CameraSetYaw,
    MacroState,
    EngineCaps,
    StudioClosing,
    StudioCloseAck,
}

impl LinkKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hello => "Hello",
            Self::HelloOK => "HelloOK",
            Self::ProfileApply => "ProfileApply",
            Self::ProfileApplied => "ProfileApplied",
            Self::ProfileError => "ProfileError",
            Self::GatherStart => "GatherStart",
            Self::GatherSession => "GatherSession",
            Self::CameraConfirm => "CameraConfirm",
            Self::CameraSetYaw => "CameraSetYaw",
            Self::MacroState => "MacroState",
            Self::EngineCaps => "EngineCaps",
            Self::StudioClosing => "StudioClosing",
            Self::StudioCloseAck => "StudioCloseAck",
        }
    }
}

/// Wire envelope: `{ "kind": "Hello", "payload": { ... } }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkEnvelope {
    pub kind: LinkKind,
    #[serde(default)]
    pub payload: Value,
}

impl LinkEnvelope {
    /// Build a new envelope with a JSON-serializable payload.
    pub fn new(kind: LinkKind, payload: impl Serialize) -> Self {
        Self {
            kind,
            payload: serde_json::to_value(payload).unwrap_or(Value::Null),
        }
    }

    /// Serialize to a compact JSON text frame.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self)
            .unwrap_or_else(|_| format!("{{\"kind\":\"{}\",\"payload\":null}}", self.kind.as_str()))
    }

    /// Parse a JSON text frame.
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }
}

fn default_protocol_version() -> u32 {
    LINK_PROTOCOL_VERSION
}

/// `Hello` payload sent by the Studio client on connect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloPayload {
    #[serde(
        rename = "protocolVersion",
        alias = "protocol_version",
        default = "default_protocol_version"
    )]
    pub protocol_version: u32,
    #[serde(rename = "cameraZoom", alias = "camera_zoom", default)]
    pub camera_zoom: Option<f32>,
    #[serde(rename = "clientName", alias = "client_name", default)]
    pub client_name: Option<String>,
}

impl Default for HelloPayload {
    fn default() -> Self {
        Self {
            protocol_version: LINK_PROTOCOL_VERSION,
            camera_zoom: None,
            client_name: None,
        }
    }
}

/// `HelloOK` payload returned by the host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloOkPayload {
    #[serde(rename = "protocolVersion")]
    pub protocol_version: u32,
    #[serde(rename = "cameraZoom", skip_serializing_if = "Option::is_none")]
    pub camera_zoom: Option<f32>,
    #[serde(rename = "engineCaps")]
    pub engine_caps: EngineCapsPayload,
    #[serde(rename = "macroState")]
    pub macro_state: Value,
}

/// `ProfileApply` payload. Either `profile` (inline), `profilePath` (file to
/// load), or a bare profile object in the payload is accepted.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileApplyPayload {
    #[serde(default)]
    pub profile: Option<AiMovementProfile>,
    #[serde(rename = "profilePath", alias = "profile_path")]
    pub profile_path: Option<String>,
    #[serde(rename = "contentHash", alias = "content_hash")]
    pub content_hash: Option<String>,
    pub preset: Option<String>,
    pub record: Option<Value>,
    #[serde(rename = "graceMillis", alias = "grace_millis")]
    pub grace_millis: Option<u64>,
}

/// `ProfileApplied` success payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileAppliedPayload {
    #[serde(rename = "profileName")]
    pub profile_name: String,
    #[serde(rename = "profileHash")]
    pub profile_hash: String,
    #[serde(rename = "contentHash")]
    pub content_hash: String,
    #[serde(rename = "appliedAt")]
    pub applied_at: String,
    pub saved: bool,
    pub confirmed: bool,
    pub gathering: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub following: Option<String>,
}

/// `ProfileError` failure payload with clear machine-readable error list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileErrorPayload {
    pub errors: Vec<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(rename = "profileName", skip_serializing_if = "Option::is_none")]
    pub profile_name: Option<String>,
}

/// `GatherStart` payload.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GatherStartPayload {
    #[serde(rename = "activePath", alias = "active_path")]
    pub active_path: Option<String>,
}

/// `GatherSession` payload.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GatherSessionPayload {
    pub active: bool,
    pub field: Option<String>,
    pub hint: Option<String>,
    pub error: Option<String>,
}

/// `CameraConfirm` payload.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraConfirmPayload {
    pub field: Option<String>,
    pub zoom: Option<f32>,
    pub yaw: Option<i32>,
    pub confirmed: Option<bool>,
}

/// `CameraSetYaw` payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraSetYawPayload {
    pub yaw: i32,
    pub saved: bool,
}

/// `EngineCaps` payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineCapsPayload {
    pub caps: Vec<String>,
    #[serde(rename = "protocolVersion")]
    pub protocol_version: u32,
}

impl Default for EngineCapsPayload {
    fn default() -> Self {
        Self {
            caps: LINK_ENGINE_CAPS
                .iter()
                .map(|cap| (*cap).to_owned())
                .collect(),
            protocol_version: LINK_PROTOCOL_VERSION,
        }
    }
}

/// `StudioClosing` payload.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StudioClosingPayload {
    pub reason: Option<String>,
}

/// `StudioCloseAck` payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioCloseAckPayload {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Shared state of connected Studio clients (tracked in [`crate::server::IpcAppState`]).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StudioLinkState {
    pub connected_clients: usize,
    pub total_connections: u64,
    pub hellos: u64,
    pub camera_zoom: Option<f32>,
    pub camera_confirmed: bool,
    pub camera_yaw: Option<i32>,
    pub last_profile_hash: Option<String>,
    pub last_hello_at: Option<String>,
}

impl StudioLinkState {
    pub fn lock(state: &AppState) -> std::sync::MutexGuard<'_, Self> {
        state
            .studio
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn error_envelope(
    errors: Vec<String>,
    hint: Option<String>,
    profile_name: Option<String>,
) -> LinkEnvelope {
    let message = errors
        .first()
        .cloned()
        .unwrap_or_else(|| "profile apply failed".to_owned());
    LinkEnvelope::new(
        LinkKind::ProfileError,
        ProfileErrorPayload {
            errors,
            message,
            hint,
            profile_name,
        },
    )
}

async fn send_envelope(socket: &mut WebSocket, envelope: &LinkEnvelope) -> bool {
    socket.send(Message::Text(envelope.to_json())).await.is_ok()
}

async fn macro_state_payload(state: &AppState) -> Value {
    let engine = state.lock_engine();
    let snapshot = engine.snapshot();
    json!({
        "line": format!(
            "{} · field={} · tick={}",
            snapshot.state.as_str(),
            if snapshot.field.is_empty() { "none" } else { snapshot.field.as_str() },
            snapshot.tick
        ),
        "state": snapshot.state.as_str(),
        "dryRun": snapshot.dry_run,
        "dry_run": snapshot.dry_run,
        "killSwitch": snapshot.kill_switch,
        "kill_switch": snapshot.kill_switch,
        "paused": snapshot.paused,
        "field": snapshot.field,
        "profileName": snapshot.profile_name,
        "profileHash": snapshot.profile_hash,
        "tick": snapshot.tick,
        "recordingTicks": snapshot.recording_ticks,
    })
}

fn extract_profile_candidate(payload: &Value) -> Result<AiMovementProfile, Vec<String>> {
    let Some(object) = payload.as_object() else {
        return Err(vec![
            "ProfileApply payload must be a JSON object containing a profile or profilePath"
                .to_owned(),
        ]);
    };

    if let Some(profile_value) = object.get("profile") {
        if !profile_value.is_null() {
            return serde_json::from_value::<AiMovementProfile>(profile_value.clone())
                .map_err(|error| vec![format!("invalid movement profile: {error}")]);
        }
    }

    if let Some(path) = object
        .get("profilePath")
        .or_else(|| object.get("profile_path"))
        .and_then(Value::as_str)
    {
        let path = path.trim();
        if path.is_empty() {
            return Err(vec!["profilePath must not be empty".to_owned()]);
        }
        return load_profile_file(Path::new(path))
            .map_err(|error| vec![format!("failed to load profile from {path:?}: {error}")]);
    }

    if let Some(record) = object.get("record") {
        if let Some(inner) = record.get("profile") {
            return serde_json::from_value::<AiMovementProfile>(inner.clone())
                .map_err(|error| vec![format!("invalid movement profile in record: {error}")]);
        }
        if record.is_object()
            && (record.get("version").is_some()
                || record.get("name").is_some()
                || record.get("hive").is_some())
        {
            return serde_json::from_value::<AiMovementProfile>(record.clone())
                .map_err(|error| vec![format!("invalid movement profile in record: {error}")]);
        }
    }

    // Allow the payload itself to be the profile object (optionally mixed with
    // link metadata keys such as contentHash / preset / graceMillis).
    let mut candidate = object.clone();
    for key in [
        "contentHash",
        "content_hash",
        "preset",
        "record",
        "graceMillis",
        "grace_millis",
        "profilePath",
        "profile_path",
    ] {
        candidate.remove(key);
    }
    if candidate.contains_key("version")
        || candidate.contains_key("name")
        || candidate.contains_key("hive")
    {
        return serde_json::from_value::<AiMovementProfile>(Value::Object(candidate))
            .map_err(|error| vec![format!("invalid movement profile: {error}")]);
    }

    Err(vec![
        "ProfileApply payload is missing a profile, profilePath, or profile fields".to_owned(),
    ])
}

/// Validate, hash, and install an [`AiMovementProfile`] into the shared engine
/// context and reactive store.
pub async fn apply_profile_to_state(
    state: &AppState,
    profile: AiMovementProfile,
) -> Result<String, Vec<String>> {
    if let Err(error) = validate_profile(&profile) {
        return Err(vec![error.to_string()]);
    }
    let hash = profile_content_hash(&profile);
    let name = profile.name.clone();
    let hive_value = serde_json::to_value(profile.hive).unwrap_or_else(|_| json!("blue"));

    {
        let mut engine = state.lock_engine();
        if let Err(error) = engine.context_mut().apply_profile(profile.clone()) {
            return Err(vec![error.to_string()]);
        }
        if let Err(error) = engine.gather_mut().adopt_profile(profile.clone()) {
            return Err(vec![error.to_string()]);
        }
        engine.context_mut().config.gather.profile = name.clone();
        engine.context_mut().config.gather.hive = profile.hive;
    }

    {
        let mut profiles = state
            .profiles
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        profiles.insert(name.clone(), profile);
    }

    let _ = state.store.set_path("settings.gather.profile", json!(name));
    let _ = state.store.set_path("settings.gather.hive", hive_value);
    let _ = state.store.set_path("state.profile_hash", json!(hash));

    let snapshot = state.lock_engine().snapshot();
    state.broadcast_engine_snapshot(&snapshot);
    state.push_log("info", format!("studio profile applied: {name} ({hash})"));
    Ok(hash)
}

async fn handle_profile_apply(state: &AppState, payload: &Value) -> LinkEnvelope {
    let profile = match extract_profile_candidate(payload) {
        Ok(profile) => profile,
        Err(errors) => return error_envelope(errors, Some("profile validation".to_owned()), None),
    };
    let profile_name = profile.name.clone();
    if let Some(expected) = payload
        .get("contentHash")
        .or_else(|| payload.get("content_hash"))
        .and_then(Value::as_str)
    {
        let expected = expected.trim();
        if !expected.is_empty() {
            let actual = profile_content_hash(&profile);
            if !actual.eq_ignore_ascii_case(expected) {
                return error_envelope(
                    vec![format!(
                        "content hash mismatch: expected {expected}, computed {actual}"
                    )],
                    Some("profile content changed during transfer".to_owned()),
                    Some(profile_name),
                );
            }
        }
    }
    if let Err(error) = validate_profile(&profile) {
        return error_envelope(
            vec![error.to_string()],
            Some("profile validation failed".to_owned()),
            Some(profile_name),
        );
    }
    match apply_profile_to_state(state, profile).await {
        Ok(hash) => {
            let active = {
                let engine = state.lock_engine();
                engine.state().as_str() != "idle" && engine.state().as_str() != "stopped"
            };
            {
                let mut studio = StudioLinkState::lock(state);
                studio.last_profile_hash = Some(hash.clone());
            }
            LinkEnvelope::new(
                LinkKind::ProfileApplied,
                ProfileAppliedPayload {
                    profile_name,
                    profile_hash: hash.clone(),
                    content_hash: hash,
                    applied_at: now_rfc3339(),
                    saved: false,
                    confirmed: true,
                    gathering: active,
                    hint: Some("profile applied".to_owned()),
                    following: Some("studio".to_owned()),
                },
            )
        }
        Err(errors) => error_envelope(
            errors,
            Some("engine rejected the profile".to_owned()),
            Some(profile_name),
        ),
    }
}

struct ConnectionGuard {
    state: AppState,
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        let mut studio = StudioLinkState::lock(&self.state);
        studio.connected_clients = studio.connected_clients.saturating_sub(1);
    }
}

/// Drive a connected Profile Studio WebSocket until it closes.
pub async fn handle_studio_ws(mut socket: WebSocket, state: AppState) {
    {
        let mut studio = StudioLinkState::lock(&state);
        studio.connected_clients = studio.connected_clients.saturating_add(1);
        studio.total_connections = studio.total_connections.saturating_add(1);
    }
    let _guard = ConnectionGuard {
        state: state.clone(),
    };
    state.push_log("info", "profile studio link connected");

    while let Some(message) = socket.next().await {
        let message = match message {
            Ok(message) => message,
            Err(error) => {
                tracing::debug!(target: "nectarpilot_ipc", "studio link read error: {error}");
                break;
            }
        };
        let text = match message {
            Message::Text(text) => text,
            Message::Binary(_) => {
                let response = error_envelope(
                    vec!["binary frames are not supported on the studio link".to_owned()],
                    Some("send JSON text envelopes".to_owned()),
                    None,
                );
                if !send_envelope(&mut socket, &response).await {
                    break;
                }
                continue;
            }
            Message::Close(_) => break,
            Message::Ping(_) | Message::Pong(_) => continue,
        };

        let envelope = match LinkEnvelope::from_json(&text) {
            Ok(envelope) => envelope,
            Err(error) => {
                let response = error_envelope(
                    vec![format!("invalid link envelope: {error}")],
                    Some("expected { kind, payload }".to_owned()),
                    None,
                );
                if !send_envelope(&mut socket, &response).await {
                    break;
                }
                continue;
            }
        };

        match envelope.kind {
            LinkKind::Hello => {
                let hello: HelloPayload =
                    serde_json::from_value(envelope.payload.clone()).unwrap_or_default();
                {
                    let mut studio = StudioLinkState::lock(&state);
                    studio.hellos = studio.hellos.saturating_add(1);
                    studio.last_hello_at = Some(now_rfc3339());
                    if let Some(zoom) = hello.camera_zoom {
                        studio.camera_zoom = Some(zoom);
                    }
                }
                let macro_state = macro_state_payload(&state).await;
                let response = LinkEnvelope::new(
                    LinkKind::HelloOK,
                    HelloOkPayload {
                        protocol_version: LINK_PROTOCOL_VERSION,
                        camera_zoom: hello.camera_zoom,
                        engine_caps: EngineCapsPayload::default(),
                        macro_state,
                    },
                );
                if !send_envelope(&mut socket, &response).await {
                    break;
                }
            }
            LinkKind::ProfileApply => {
                let response = handle_profile_apply(&state, &envelope.payload).await;
                if !send_envelope(&mut socket, &response).await {
                    break;
                }
            }
            LinkKind::GatherStart => {
                let payload: GatherStartPayload =
                    serde_json::from_value(envelope.payload.clone()).unwrap_or_default();
                let response = {
                    let mut engine = state.lock_engine();
                    match engine.start() {
                        Ok(()) => {
                            if let Some(active_path) = payload.active_path.as_deref() {
                                if !active_path.trim().is_empty() {
                                    engine.set_field(active_path);
                                }
                            }
                            let snapshot = engine.snapshot();
                            drop(engine);
                            state.broadcast_engine_snapshot(&snapshot);
                            LinkEnvelope::new(
                                LinkKind::GatherSession,
                                GatherSessionPayload {
                                    active: true,
                                    field: Some(snapshot.field),
                                    hint: payload.active_path,
                                    error: None,
                                },
                            )
                        }
                        Err(error) => LinkEnvelope::new(
                            LinkKind::GatherSession,
                            GatherSessionPayload {
                                active: false,
                                field: None,
                                hint: payload.active_path,
                                error: Some(error.to_string()),
                            },
                        ),
                    }
                };
                if !send_envelope(&mut socket, &response).await {
                    break;
                }
            }
            LinkKind::GatherSession => {
                let active = envelope
                    .payload
                    .get("active")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let response = if !active {
                    let mut engine = state.lock_engine();
                    let _ = engine.stop("studio gather stop");
                    let snapshot = engine.snapshot();
                    drop(engine);
                    state.broadcast_engine_snapshot(&snapshot);
                    LinkEnvelope::new(
                        LinkKind::GatherSession,
                        GatherSessionPayload {
                            active: false,
                            field: Some(snapshot.field),
                            hint: Some("gather stopped".to_owned()),
                            error: None,
                        },
                    )
                } else {
                    let snapshot = state.lock_engine().snapshot();
                    LinkEnvelope::new(
                        LinkKind::GatherSession,
                        GatherSessionPayload {
                            active: snapshot.state.as_str() != "stopped"
                                && snapshot.state.as_str() != "idle",
                            field: Some(snapshot.field),
                            hint: None,
                            error: None,
                        },
                    )
                };
                if !send_envelope(&mut socket, &response).await {
                    break;
                }
            }
            LinkKind::CameraConfirm => {
                let payload: CameraConfirmPayload =
                    serde_json::from_value(envelope.payload.clone()).unwrap_or_default();
                {
                    let mut studio = StudioLinkState::lock(&state);
                    studio.camera_confirmed = payload.confirmed.unwrap_or(true);
                    if let Some(zoom) = payload.zoom {
                        studio.camera_zoom = Some(zoom);
                    }
                    if let Some(yaw) = payload.yaw {
                        studio.camera_yaw = Some(yaw);
                    }
                }
                let macro_state = macro_state_payload(&state).await;
                let response = LinkEnvelope::new(LinkKind::MacroState, macro_state);
                if !send_envelope(&mut socket, &response).await {
                    break;
                }
            }
            LinkKind::CameraSetYaw => {
                let yaw = envelope
                    .payload
                    .get("yaw")
                    .and_then(Value::as_i64)
                    .unwrap_or(0) as i32;
                {
                    let mut studio = StudioLinkState::lock(&state);
                    studio.camera_yaw = Some(yaw);
                }
                let _ = state.store.set_path("state.camera_yaw", json!(yaw));
                let response = LinkEnvelope::new(
                    LinkKind::CameraSetYaw,
                    CameraSetYawPayload { yaw, saved: true },
                );
                if !send_envelope(&mut socket, &response).await {
                    break;
                }
            }
            LinkKind::MacroState => {
                // Studio-supplied status line; acknowledged implicitly through
                // the next pushed MacroState. Nothing to persist here.
            }
            LinkKind::EngineCaps => {
                // Studio-supplied capability advertisement; accepted.
            }
            LinkKind::StudioClosing => {
                let payload: StudioClosingPayload =
                    serde_json::from_value(envelope.payload.clone()).unwrap_or_default();
                let response = LinkEnvelope::new(
                    LinkKind::StudioCloseAck,
                    StudioCloseAckPayload {
                        ok: true,
                        reason: payload.reason,
                    },
                );
                let _ = send_envelope(&mut socket, &response).await;
                let _ = socket.close().await;
                break;
            }
            LinkKind::StudioCloseAck => break,
            LinkKind::HelloOK | LinkKind::ProfileApplied | LinkKind::ProfileError => {
                // Host-to-studio replies are not expected from the studio.
            }
        }
    }

    state.push_log("info", "profile studio link disconnected");
}

#[cfg(test)]
mod tests {
    use super::*;
    use nectarpilot_core::builtin_profile;

    #[test]
    fn envelope_round_trip() {
        let profile = builtin_profile("blue").unwrap();
        let envelope = LinkEnvelope::new(
            LinkKind::ProfileApplied,
            ProfileAppliedPayload {
                profile_name: profile.name.clone(),
                profile_hash: "abc".to_owned(),
                content_hash: "abc".to_owned(),
                applied_at: "now".to_owned(),
                saved: false,
                confirmed: true,
                gathering: false,
                hint: None,
                following: None,
            },
        );
        let json = envelope.to_json();
        let parsed = LinkEnvelope::from_json(&json).unwrap();
        assert_eq!(parsed.kind, LinkKind::ProfileApplied);
        assert_eq!(parsed.payload["profileName"], json!(profile.name));
    }

    #[test]
    fn profile_candidate_accepts_inline_path_and_bare_shapes() {
        let profile = builtin_profile("red").unwrap();
        let inline = json!({ "profile": profile });
        assert_eq!(extract_profile_candidate(&inline).unwrap(), profile);
        let bare = serde_json::to_value(&profile).unwrap();
        assert_eq!(extract_profile_candidate(&bare).unwrap(), profile);
        let mixed = json!({ "contentHash": "abc", "profile": profile });
        assert_eq!(extract_profile_candidate(&mixed).unwrap(), profile);
        assert!(extract_profile_candidate(&json!({})).is_err());
    }

    #[test]
    fn link_kind_serializes_exact_names() {
        for (kind, expected) in [
            (LinkKind::Hello, "Hello"),
            (LinkKind::HelloOK, "HelloOK"),
            (LinkKind::ProfileApply, "ProfileApply"),
            (LinkKind::ProfileApplied, "ProfileApplied"),
            (LinkKind::ProfileError, "ProfileError"),
            (LinkKind::GatherStart, "GatherStart"),
            (LinkKind::GatherSession, "GatherSession"),
            (LinkKind::CameraConfirm, "CameraConfirm"),
            (LinkKind::CameraSetYaw, "CameraSetYaw"),
            (LinkKind::MacroState, "MacroState"),
            (LinkKind::EngineCaps, "EngineCaps"),
            (LinkKind::StudioClosing, "StudioClosing"),
            (LinkKind::StudioCloseAck, "StudioCloseAck"),
        ] {
            assert_eq!(
                serde_json::to_string(&kind).unwrap(),
                format!("\"{expected}\"")
            );
            assert_eq!(kind.as_str(), expected);
        }
    }
}
