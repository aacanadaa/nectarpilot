//! HTTP JSON-RPC dispatcher for all 10 IPC namespaces.
//!
//! Request: `{ "namespace": "<NS>", "method": "<Method>", "params": { ... } }`
//! Response: `{ "ok": true, "result": ... }` or
//! `{ "ok": false, "error": { "code": "...", "message": "..." } }`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use nectarpilot_core::{
    all_field_meta, builtin_profile, builtin_profiles, load_profile_file, planter_config_to_studio,
    profile_content_hash, redact_secrets, redact_string_secrets, save_profile_json,
    validate_profile, AiMovementProfile, PlanterKind, PlanterPlant, PlanterRuntimeState,
    PlanterSolver, PresetConfig, SessionStats,
};
use nectarpilot_engine::reporting::ReportTheme;
use nectarpilot_platform::{
    backend_statuses, CaptureBackend, MockWindowLocator, StaticCapture, WindowLocator,
};
use nectarpilot_relay::JoinPolicy;
use nectarpilot_script::{
    validate_pattern_id, GatherRecording, GatherTickRecord, LuaSandbox, PatternEntry, PatternKind,
    PatternPlan,
};
use nectarpilot_vision::{ColorBlobDetector, Detector};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::IpcError;
use crate::remote::RemotePermission;
use crate::server::{lock_or_recover, AppState, LogEntry};

/// Incoming RPC request body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcRequest {
    pub namespace: String,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl RpcRequest {
    pub fn new(namespace: impl Into<String>, method: impl Into<String>, params: Value) -> Self {
        Self {
            namespace: namespace.into(),
            method: method.into(),
            params,
        }
    }
}

/// Error body returned inside [`RpcResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: String,
    pub message: String,
}

/// Outgoing RPC response body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl RpcResponse {
    pub fn ok(result: Value) -> Self {
        Self {
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            ok: false,
            result: None,
            error: Some(RpcError {
                code: code.into(),
                message: message.into(),
            }),
        }
    }
}

fn get_str<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params.get(key).and_then(Value::as_str)
}

fn first_str(params: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| get_str(params, key).map(str::to_owned))
}

fn require_str(params: &Value, keys: &[&str], what: &str) -> Result<String, IpcError> {
    first_str(params, keys)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| IpcError::Validation(format!("missing required parameter: {what}")))
}

fn get_i64(params: &Value, keys: &[&str]) -> Option<i64> {
    keys.iter()
        .find_map(|key| params.get(*key).and_then(Value::as_i64))
}

fn get_u64(params: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter()
        .find_map(|key| params.get(*key).and_then(Value::as_u64))
}

fn get_bool(params: &Value, keys: &[&str]) -> Option<bool> {
    keys.iter()
        .find_map(|key| params.get(*key).and_then(Value::as_bool))
}

fn active_account(state: &AppState) -> String {
    state
        .store
        .get_path("state.config.active_account")
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| "Default".to_owned())
}

fn load_planter_runtime(state: &AppState) -> PlanterRuntimeState {
    state
        .store
        .get_path("planters.runtime")
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

fn save_planter_runtime(state: &AppState, runtime: &PlanterRuntimeState) -> Result<(), IpcError> {
    state
        .store
        .set_path("planters.runtime", serde_json::to_value(runtime)?)?;
    Ok(())
}

fn sync_presets_to_store(
    state: &AppState,
    presets: &nectarpilot_core::PresetLibrary,
) -> Result<(), IpcError> {
    state
        .store
        .set_path("settings.presets", serde_json::to_value(&presets.presets)?)?;
    Ok(())
}

fn validate_timer_id(params: &Value) -> Result<String, IpcError> {
    let id = require_str(params, &["id", "name", "timer"], "timer id")?;
    if id.len() > 64
        || !id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        return Err(IpcError::Validation(
            "timer id may only contain ASCII letters, digits, '_' or '-'".to_owned(),
        ));
    }
    Ok(id)
}

/// Dispatch one JSON-RPC request against the shared application state.
pub async fn dispatch_rpc(state: &AppState, request: RpcRequest) -> RpcResponse {
    let namespace = request.namespace.trim().to_ascii_lowercase();
    let result = match namespace.as_str() {
        "control" => dispatch_control(state, &request.method, &request.params).await,
        "field" => dispatch_field(state, &request.method, &request.params).await,
        "preset" => dispatch_preset(state, &request.method, &request.params),
        "planter" => dispatch_planter(state, &request.method, &request.params),
        "profilestudio" => dispatch_profile_studio(state, &request.method, &request.params).await,
        "system" => dispatch_system(state, &request.method, &request.params).await,
        "theme" => dispatch_theme(state, &request.method, &request.params).await,
        "dashboard" => dispatch_dashboard(state, &request.method, &request.params).await,
        "relay" => dispatch_relay(state, &request.method, &request.params),
        "statistics" => dispatch_statistics(state, &request.method, &request.params),
        _ => Err(IpcError::Rpc(format!(
            "unknown namespace {:?}",
            request.namespace
        ))),
    };
    match result {
        Ok(value) => RpcResponse::ok(value),
        Err(error) => RpcResponse::err(error.code(), error.to_string()),
    }
}

// ---------------------------------------------------------------------------
// Control
// ---------------------------------------------------------------------------

async fn dispatch_control(
    state: &AppState,
    method: &str,
    params: &Value,
) -> Result<Value, IpcError> {
    match method.to_ascii_lowercase().as_str() {
        "start" | "pause" | "stop" | "killswitch" | "resetkillswitch" => {
            let snapshot = {
                let mut engine = state.lock_engine();
                match method.to_ascii_lowercase().as_str() {
                    "start" => engine.start()?,
                    "pause" => engine.pause()?,
                    "stop" => engine.stop("ipc rpc stop")?,
                    "killswitch" => {
                        let reason = get_str(params, "reason").unwrap_or("ipc rpc kill switch");
                        engine.trigger_kill_switch(reason);
                    }
                    "resetkillswitch" => engine.reset_kill_switch(),
                    _ => unreachable!(),
                }
                engine.snapshot()
            };
            state.broadcast_engine_snapshot(&snapshot);
            state.push_log(
                "info",
                format!("control {} -> {}", method, snapshot.state.as_str()),
            );
            Ok(serde_json::to_value(snapshot)?)
        }
        "status" => {
            let snapshot = state.lock_engine().snapshot();
            Ok(serde_json::to_value(snapshot)?)
        }
        "hopserver" => {
            let account = active_account(state);
            let now = chrono::Utc::now().to_rfc3339();
            let _ = state
                .store
                .set_path(&format!("state.macros.{account}.last_hop_at"), json!(now));
            state.push_log("info", "server hop requested via RPC");
            Ok(json!({
                "hopped": true,
                "account": account,
                "requested_at": now,
            }))
        }
        "refreshplanterschedule" => {
            let config = state.config_snapshot();
            let studio = planter_config_to_studio(&config.planters);
            let runtime = load_planter_runtime(state);
            let horizon = get_u64(params, &["horizon_minutes", "horizonMinutes", "horizon"])
                .map(|value| value as u32)
                .unwrap_or(config.planters.horizon_minutes);
            let schedule = PlanterSolver::solve(&studio, &runtime, horizon)?;
            state
                .store
                .set_path("planters.schedule", serde_json::to_value(&schedule)?)?;
            state.push_log(
                "info",
                format!(
                    "planter schedule refreshed: {} items over {} min",
                    schedule.items.len(),
                    schedule.horizon_minutes
                ),
            );
            Ok(json!({
                "horizon_minutes": schedule.horizon_minutes,
                "items": schedule.items.len(),
                "schedule": schedule,
            }))
        }
        "clearplanterschedule" => {
            if state.store.get_path("planters.schedule").is_some() {
                let _ = state.store.delete_path("planters.schedule");
            }
            Ok(json!({ "cleared": true }))
        }
        "triggerreportpreview" => {
            let config = state.config_snapshot();
            let theme = ReportTheme::from_key(&config.discord.report_theme)
                .unwrap_or(ReportTheme::Midnight);
            let stats = lock_or_recover(&state.stats);
            let session = stats
                .current_session
                .clone()
                .unwrap_or_else(|| SessionStats {
                    started_at: chrono::Utc::now().timestamp(),
                    account: active_account(state),
                    preset: config
                        .presets
                        .keys()
                        .next()
                        .cloned()
                        .unwrap_or_else(|| "Default".to_owned()),
                    ..SessionStats::default()
                });
            let hourly = stats.hourly.values().next().cloned();
            drop(stats);
            let preview = nectarpilot_engine::reporting::ReportPreview::build(
                theme,
                &session,
                hourly.as_ref(),
                None,
                config.discord.include_text_in_hourly_embed,
                chrono::Utc::now().timestamp_millis(),
            );
            let payload = preview.payload();
            Ok(json!({
                "preview": preview,
                "payload": payload,
            }))
        }
        other => Err(IpcError::Rpc(format!("unknown Control method {other:?}"))),
    }
}

// ---------------------------------------------------------------------------
// Field
// ---------------------------------------------------------------------------

async fn dispatch_field(state: &AppState, method: &str, params: &Value) -> Result<Value, IpcError> {
    match method.to_ascii_lowercase().as_str() {
        "listfields" => {
            let fields: Vec<Value> = all_field_meta()
                .into_iter()
                .map(|meta| {
                    json!({
                        "id": meta.field,
                        "label": meta.label,
                        "growth_rate_multiplier": meta.growth_rate_multiplier,
                        "nectar_affinities": meta.nectar_affinities,
                    })
                })
                .collect();
            Ok(json!({
                "fields": fields,
                "count": fields.len(),
                "route_nodes": nectarpilot_engine::ROUTE_NODES,
            }))
        }
        "listpatterns" => {
            let library = lock_or_recover(&state.patterns);
            let patterns: Vec<Value> = library
                .list()
                .into_iter()
                .map(|entry| {
                    json!({
                        "id": entry.id,
                        "name": entry.name,
                        "kind": entry.kind,
                        "metadata": entry.metadata,
                    })
                })
                .collect();
            Ok(json!({
                "patterns": patterns,
                "count": patterns.len(),
            }))
        }
        "loadpattern" => {
            let name = require_str(params, &["name", "id", "pattern"], "pattern name or id")?;
            let entry = {
                let library = lock_or_recover(&state.patterns);
                library.find(&name).cloned()
            }
            .ok_or_else(|| IpcError::NotFound(format!("pattern {name:?} not found")))?;
            let steps = {
                let mut engine = state.lock_engine();
                let (_, steps) = engine.gather_mut().compile_pattern(&entry.id)?;
                steps.len()
            };
            state
                .store
                .set_path("state.active_pattern", json!(entry.id))?;
            Ok(json!({
                "loaded": true,
                "id": entry.id,
                "name": entry.name,
                "kind": entry.kind,
                "steps": steps,
            }))
        }
        "savepattern" => {
            let id = require_str(params, &["id", "name", "pattern"], "pattern id")?;
            validate_pattern_id(&id)?;
            let kind_raw = get_str(params, "kind")
                .unwrap_or("yaml")
                .to_ascii_lowercase();
            let source = first_str(params, &["source", "content", "text"]).ok_or_else(|| {
                IpcError::Validation("missing required parameter: source".to_owned())
            })?;
            let (kind, name, metadata, extension) = match kind_raw.as_str() {
                "lua" => {
                    let mut metadata = LuaSandbox::check_pattern(&source)?;
                    if metadata.source_path.is_none() {
                        metadata.source_path = Some(PathBuf::from(format!("{id}.lua")));
                    }
                    let name = if metadata.name.trim().is_empty() {
                        id.clone()
                    } else {
                        metadata.name.clone()
                    };
                    (PatternKind::Lua, name, Some(metadata), "lua")
                }
                "yaml" | "yml" => {
                    let plan = PatternPlan::from_yaml_str(&source)?;
                    (PatternKind::Yaml, plan.name, None, "yaml")
                }
                other => {
                    return Err(IpcError::Validation(format!(
                        "unsupported pattern kind {other:?} (expected lua or yaml)"
                    )));
                }
            };
            let entry = PatternEntry {
                id: id.clone(),
                name: name.clone(),
                kind,
                path: PathBuf::from(format!("{id}.{extension}")),
                metadata,
                source,
            };
            {
                let mut library = lock_or_recover(&state.patterns);
                library.upsert_entry(entry)?;
            }
            Ok(json!({
                "saved": true,
                "id": id,
                "name": name,
                "kind": kind,
            }))
        }
        "movealt" => {
            let field = require_str(params, &["field", "target", "destination"], "field")?;
            let normalized = field.trim().to_ascii_lowercase().replace([' ', '-'], "_");
            let valid = all_field_meta().iter().any(|meta| {
                meta.field == normalized || meta.label.eq_ignore_ascii_case(field.trim())
            });
            if !valid {
                return Err(IpcError::Validation(format!("unknown field {field:?}")));
            }
            let snapshot = {
                let mut engine = state.lock_engine();
                engine.set_field(&normalized);
                engine.snapshot()
            };
            let account = active_account(state);
            let _ = state.store.set_path(
                &format!("state.macros.{account}.active_field"),
                json!(normalized),
            );
            state.broadcast_engine_snapshot(&snapshot);
            Ok(json!({
                "moved": true,
                "account": account,
                "field": normalized,
            }))
        }
        "resetalt" => {
            let snapshot = {
                let mut engine = state.lock_engine();
                engine.set_field("");
                engine.snapshot()
            };
            let account = active_account(state);
            let _ = state
                .store
                .set_path(&format!("state.macros.{account}.active_field"), json!(""));
            state.broadcast_engine_snapshot(&snapshot);
            Ok(json!({
                "reset": true,
                "account": account,
            }))
        }
        other => Err(IpcError::Rpc(format!("unknown Field method {other:?}"))),
    }
}

// ---------------------------------------------------------------------------
// Preset
// ---------------------------------------------------------------------------

fn dispatch_preset(state: &AppState, method: &str, params: &Value) -> Result<Value, IpcError> {
    match method.to_ascii_lowercase().as_str() {
        "list" => {
            let library = lock_or_recover(&state.presets);
            let names: Vec<String> = library.presets.keys().cloned().collect();
            Ok(json!({
                "active": library.active_default,
                "presets": names,
                "count": names.len(),
            }))
        }
        "create" => {
            let name = require_str(params, &["name", "preset"], "preset name")?;
            let preset = match params.get("preset") {
                Some(value) if !value.is_null() && get_str(params, "name").is_some() => {
                    serde_json::from_value::<PresetConfig>(value.clone()).map_err(|error| {
                        IpcError::Validation(format!("invalid preset payload: {error}"))
                    })?
                }
                _ => PresetConfig::default(),
            };
            let mut library = lock_or_recover(&state.presets);
            library.create(&name, preset)?;
            sync_presets_to_store(state, &library)?;
            Ok(json!({ "created": true, "name": name }))
        }
        "duplicate" => {
            let source = first_str(params, &["source", "from", "old_name", "oldName"])
                .or_else(|| get_str(params, "name").map(str::to_owned))
                .ok_or_else(|| {
                    IpcError::Validation("missing required parameter: source".to_owned())
                })?;
            let new_name = first_str(params, &["new_name", "newName", "target", "to"])
                .or_else(|| {
                    if params.get("source").is_some()
                        || params.get("from").is_some()
                        || params.get("old_name").is_some()
                        || params.get("oldName").is_some()
                    {
                        get_str(params, "name").map(str::to_owned)
                    } else {
                        None
                    }
                })
                .ok_or_else(|| {
                    IpcError::Validation("missing required parameter: new_name".to_owned())
                })?;
            let mut library = lock_or_recover(&state.presets);
            library.duplicate(&source, &new_name)?;
            sync_presets_to_store(state, &library)?;
            Ok(json!({
                "duplicated": true,
                "source": source,
                "name": new_name,
            }))
        }
        "rename" => {
            let old_name = first_str(
                params,
                &["old_name", "oldName", "from", "source", "old", "name"],
            )
            .ok_or_else(|| {
                IpcError::Validation("missing required parameter: old_name".to_owned())
            })?;
            let new_name = first_str(params, &["new_name", "newName", "to", "target", "new"])
                .ok_or_else(|| {
                    IpcError::Validation("missing required parameter: new_name".to_owned())
                })?;
            let mut library = lock_or_recover(&state.presets);
            library.rename(&old_name, &new_name)?;
            sync_presets_to_store(state, &library)?;
            if library.active_default == new_name {
                let _ = state
                    .store
                    .set_path("state.config.default_preset", json!(new_name));
            }
            Ok(json!({ "renamed": true, "old_name": old_name, "name": new_name }))
        }
        "delete" => {
            let name = require_str(params, &["name", "preset"], "preset name")?;
            let replacement = first_str(params, &["replacement", "replace_with", "fallback"]);
            let mut library = lock_or_recover(&state.presets);
            library.delete(&name, replacement.as_deref())?;
            sync_presets_to_store(state, &library)?;
            Ok(json!({ "deleted": true, "name": name }))
        }
        "exportsanitized" => {
            let library = lock_or_recover(&state.presets);
            let name = first_str(params, &["name", "preset"])
                .unwrap_or_else(|| library.active_default.clone());
            let yaml = library.export_sanitized(&name)?;
            Ok(Value::String(yaml))
        }
        "import" => {
            let name = require_str(params, &["name", "preset"], "preset name")?;
            let yaml = if let Some(yaml) = first_str(
                params,
                &["yaml", "content", "text", "preset_yaml", "presetYaml"],
            ) {
                yaml
            } else if let Some(preset) = params.get("preset").filter(|value| value.is_object()) {
                serde_yaml::to_string(preset)?
            } else {
                return Err(IpcError::Validation(
                    "missing required parameter: yaml".to_owned(),
                ));
            };
            let mut library = lock_or_recover(&state.presets);
            library.import(&name, &yaml)?;
            sync_presets_to_store(state, &library)?;
            Ok(json!({ "imported": true, "name": name }))
        }
        "setactive" => {
            let name = require_str(params, &["name", "preset"], "preset name")?;
            let mut library = lock_or_recover(&state.presets);
            library.set_active_default(&name)?;
            state
                .store
                .set_path("state.config.default_preset", json!(name))?;
            Ok(json!({ "active": name }))
        }
        other => Err(IpcError::Rpc(format!("unknown Preset method {other:?}"))),
    }
}

// ---------------------------------------------------------------------------
// Planter
// ---------------------------------------------------------------------------

fn dispatch_planter(state: &AppState, method: &str, params: &Value) -> Result<Value, IpcError> {
    match method.to_ascii_lowercase().as_str() {
        "getstate" => {
            let config = state.config_snapshot();
            let studio = planter_config_to_studio(&config.planters);
            let runtime = load_planter_runtime(state);
            Ok(json!({
                "config": studio,
                "runtime": runtime,
                "schedule": state.store.get_path("planters.schedule").unwrap_or(Value::Null),
            }))
        }
        "adjustplanter" => {
            let mut runtime = if let Some(value) = params.get("runtime") {
                serde_json::from_value::<PlanterRuntimeState>(value.clone()).map_err(|error| {
                    IpcError::Validation(format!("invalid planter runtime: {error}"))
                })?
            } else {
                let mut runtime = load_planter_runtime(state);
                if let Some(now_minute) = params
                    .get("now_minute")
                    .or_else(|| params.get("nowMinute"))
                    .and_then(Value::as_f64)
                {
                    runtime.now_minute = now_minute as f32;
                }
                if let Some(inventory) = params.get("inventory") {
                    runtime.inventory =
                        serde_json::from_value::<BTreeMap<PlanterKind, u32>>(inventory.clone())
                            .map_err(|error| {
                                IpcError::Validation(format!("invalid planter inventory: {error}"))
                            })?;
                }
                if let Some(plants) = params.get("plants") {
                    runtime.plants = serde_json::from_value::<Vec<PlanterPlant>>(plants.clone())
                        .map_err(|error| {
                            IpcError::Validation(format!("invalid planter plants: {error}"))
                        })?;
                }
                runtime
            };
            if let Some(field) = get_str(params, "field") {
                if !field.trim().is_empty() {
                    let normalized = field.trim().to_ascii_lowercase().replace([' ', '-'], "_");
                    for plant in &mut runtime.plants {
                        if plant.field.eq_ignore_ascii_case(field.trim()) {
                            plant.field = normalized.clone();
                        }
                    }
                }
            }
            save_planter_runtime(state, &runtime)?;
            Ok(serde_json::to_value(runtime)?)
        }
        "runaction" => {
            let action =
                require_str(params, &["action", "kind"], "planter action")?.to_ascii_lowercase();
            const ALLOWED: &[&str] = &["plant", "harvest", "loot", "reconcile", "search"];
            if !ALLOWED.contains(&action.as_str()) {
                return Err(IpcError::Validation(format!(
                    "unsupported planter action {action:?} (expected one of {ALLOWED:?})"
                )));
            }
            let now = chrono::Utc::now().to_rfc3339();
            let field = first_str(params, &["field"]);
            state.store.set_path(
                "planters.last_action",
                json!({ "action": action, "field": field, "at": now }),
            )?;
            state.push_log("info", format!("planter action {action} dispatched"));
            Ok(json!({
                "ran": true,
                "action": action,
                "field": field,
                "at": now,
            }))
        }
        "predicthorizon" => {
            let config = state.config_snapshot();
            let studio = planter_config_to_studio(&config.planters);
            let runtime = load_planter_runtime(state);
            let horizon = get_u64(params, &["horizon_minutes", "horizonMinutes", "horizon"])
                .map(|value| value as u32)
                .unwrap_or(config.planters.horizon_minutes);
            let schedule = PlanterSolver::solve(&studio, &runtime, horizon)?;
            Ok(serde_json::to_value(schedule)?)
        }
        "resetcombo" => {
            let combo_id = first_str(params, &["combo_id", "comboId", "combo", "id"]);
            let mut runtime = load_planter_runtime(state);
            let before = runtime.cycles.len();
            match &combo_id {
                Some(combo) => {
                    runtime.cycles.retain(|cycle| cycle.combo_id != *combo);
                    runtime
                        .backoff_until
                        .retain(|key, _| key != combo && !key.starts_with(&format!("{combo}/")));
                }
                None => {
                    runtime.cycles.clear();
                    runtime.backoff_until.clear();
                }
            }
            let cleared = before.saturating_sub(runtime.cycles.len());
            save_planter_runtime(state, &runtime)?;
            Ok(json!({
                "reset": true,
                "combo_id": combo_id,
                "cycles_cleared": cleared,
            }))
        }
        other => Err(IpcError::Rpc(format!("unknown Planter method {other:?}"))),
    }
}

// ---------------------------------------------------------------------------
// ProfileStudio
// ---------------------------------------------------------------------------

async fn apply_profile_rpc(
    state: &AppState,
    profile: AiMovementProfile,
) -> Result<String, IpcError> {
    crate::studio_link::apply_profile_to_state(state, profile)
        .await
        .map_err(|errors| IpcError::Validation(errors.join("; ")))
}

fn parse_profile_payload(params: &Value) -> Result<AiMovementProfile, IpcError> {
    if let Some(value) = params.get("profile") {
        if !value.is_null() {
            return serde_json::from_value::<AiMovementProfile>(value.clone()).map_err(|error| {
                IpcError::Validation(format!("invalid movement profile: {error}"))
            });
        }
    }
    let mut candidate = params.clone();
    if let Some(object) = candidate.as_object_mut() {
        object.remove("path");
        object.remove("name_override");
    }
    serde_json::from_value::<AiMovementProfile>(candidate)
        .map_err(|error| IpcError::Validation(format!("invalid movement profile: {error}")))
}

async fn dispatch_profile_studio(
    state: &AppState,
    method: &str,
    params: &Value,
) -> Result<Value, IpcError> {
    match method.to_ascii_lowercase().as_str() {
        "listprofiles" => {
            let active_name = state.lock_engine().context().active_profile.name.clone();
            let builtin_names: Vec<String> = builtin_profiles()
                .into_iter()
                .map(|profile| profile.name)
                .collect();
            let profiles = lock_or_recover(&state.profiles);
            let entries: Vec<Value> = profiles
                .iter()
                .map(|(name, profile)| {
                    json!({
                        "name": name,
                        "hash": profile_content_hash(profile),
                        "hive": profile.hive,
                        "mode": profile.mode,
                        "builtin": builtin_names.contains(name),
                    })
                })
                .collect();
            Ok(json!({
                "profiles": entries,
                "count": entries.len(),
                "active": active_name,
            }))
        }
        "getprofile" => {
            let name = require_str(params, &["name", "id", "profile"], "profile name")?;
            let profile = {
                let profiles = lock_or_recover(&state.profiles);
                profiles.get(&name).cloned()
            }
            .or_else(|| builtin_profile(&name))
            .ok_or_else(|| IpcError::NotFound(format!("profile {name:?} not found")))?;
            let mut value = serde_json::to_value(&profile)?;
            if let Some(object) = value.as_object_mut() {
                object.insert("hash".to_owned(), json!(profile_content_hash(&profile)));
            }
            Ok(value)
        }
        "saveprofile" => {
            let mut profile = parse_profile_payload(params)?;
            if let Some(name) = get_str(params, "name") {
                if !name.trim().is_empty() {
                    profile.name = name.trim().to_owned();
                }
            }
            validate_profile(&profile)?;
            let hash = profile_content_hash(&profile);
            if let Some(path) = get_str(params, "path").filter(|path| !path.trim().is_empty()) {
                save_profile_json(Path::new(path), &profile)?;
            }
            let name = profile.name.clone();
            lock_or_recover(&state.profiles).insert(name.clone(), profile);
            Ok(json!({ "saved": true, "name": name, "hash": hash }))
        }
        "importprofile" => {
            let mut profile = if let Some(value) = params.get("profile") {
                if !value.is_null() {
                    serde_json::from_value::<AiMovementProfile>(value.clone()).map_err(|error| {
                        IpcError::Validation(format!("invalid movement profile: {error}"))
                    })?
                } else {
                    return Err(IpcError::Validation(
                        "profile payload must not be null".to_owned(),
                    ));
                }
            } else {
                let content = first_str(
                    params,
                    &[
                        "content",
                        "yaml",
                        "json",
                        "text",
                        "profile_yaml",
                        "profileYaml",
                    ],
                )
                .ok_or_else(|| {
                    IpcError::Validation(
                        "missing required parameter: content (JSON or YAML profile)".to_owned(),
                    )
                })?;
                serde_json::from_str::<AiMovementProfile>(&content)
                    .or_else(|_| serde_yaml::from_str::<AiMovementProfile>(&content))
                    .map_err(|error| {
                        IpcError::Validation(format!("invalid movement profile document: {error}"))
                    })?
            };
            if let Some(name) = get_str(params, "name") {
                if !name.trim().is_empty() {
                    profile.name = name.trim().to_owned();
                }
            }
            validate_profile(&profile)?;
            let hash = profile_content_hash(&profile);
            let name = profile.name.clone();
            lock_or_recover(&state.profiles).insert(name.clone(), profile);
            Ok(json!({ "imported": true, "name": name, "hash": hash }))
        }
        "selectprofile" => {
            let name = require_str(params, &["name", "id", "profile"], "profile name")?;
            let profile = {
                let profiles = lock_or_recover(&state.profiles);
                profiles.get(&name).cloned()
            }
            .or_else(|| builtin_profile(&name))
            .ok_or_else(|| IpcError::NotFound(format!("profile {name:?} not found")))?;
            let profile_name = profile.name.clone();
            let hash = apply_profile_rpc(state, profile).await?;
            Ok(json!({ "selected": true, "name": profile_name, "hash": hash }))
        }
        "reloadprofile" => {
            let profile = if let Some(path) =
                get_str(params, "path").filter(|path| !path.trim().is_empty())
            {
                load_profile_file(Path::new(path))?
            } else {
                let name = require_str(params, &["name", "id", "profile"], "profile name or path")?;
                let from_map = {
                    let profiles = lock_or_recover(&state.profiles);
                    profiles.get(&name).cloned()
                };
                from_map
                    .or_else(|| builtin_profile(&name))
                    .ok_or_else(|| IpcError::NotFound(format!("profile {name:?} not found")))?
            };
            let profile_name = profile.name.clone();
            let hash = apply_profile_rpc(state, profile).await?;
            Ok(json!({ "reloaded": true, "name": profile_name, "hash": hash }))
        }
        "listrecordings" => {
            let recording = {
                let engine = state.lock_engine();
                engine.context().recording.clone()
            };
            let ticks = recording.as_ref().map(|rec| rec.len()).unwrap_or(0);
            let mut recordings = Vec::new();
            if recording.is_some() {
                recordings.push(json!({
                    "id": "current",
                    "ticks": ticks,
                }));
            }
            Ok(json!({
                "recording_enabled": recording.is_some(),
                "recordings": recordings,
                "ticks": ticks,
            }))
        }
        "steprecording" => {
            let index = get_u64(params, &["index", "tick"]).unwrap_or(0) as usize;
            let tick: GatherTickRecord = if let Some(ticks_value) = params.get("ticks") {
                let ticks: Vec<GatherTickRecord> = serde_json::from_value(ticks_value.clone())
                    .map_err(|error| {
                        IpcError::Validation(format!("invalid recording ticks: {error}"))
                    })?;
                ticks.get(index).cloned().ok_or_else(|| {
                    IpcError::NotFound(format!("recording tick {index} out of bounds"))
                })?
            } else if let Some(jsonl) = get_str(params, "recording") {
                let recording = GatherRecording::load_jsonl(jsonl)?;
                recording.step(index).cloned().ok_or_else(|| {
                    IpcError::NotFound(format!("recording tick {index} out of bounds"))
                })?
            } else {
                let engine = state.lock_engine();
                let recording =
                    engine.context().recording.clone().ok_or_else(|| {
                        IpcError::NotFound("no active gather recording".to_owned())
                    })?;
                recording.step(index).cloned().ok_or_else(|| {
                    IpcError::NotFound(format!("recording tick {index} out of bounds"))
                })?
            };
            Ok(json!({ "index": index, "tick": tick }))
        }
        other => Err(IpcError::Rpc(format!(
            "unknown ProfileStudio method {other:?}"
        ))),
    }
}

// ---------------------------------------------------------------------------
// System
// ---------------------------------------------------------------------------

async fn dispatch_system(
    state: &AppState,
    method: &str,
    params: &Value,
) -> Result<Value, IpcError> {
    match method.to_ascii_lowercase().as_str() {
        "doctor" => {
            let config = state.config_snapshot();
            let config_check = config.validate();
            let engine_snapshot = state.lock_engine().snapshot();
            let pattern_count = lock_or_recover(&state.patterns).len();
            let profile_count = lock_or_recover(&state.profiles).len();
            let remote_enabled = lock_or_recover(&state.remote).enabled();
            let checks = vec![
                json!({
                    "name": "config_schema",
                    "ok": config_check.is_ok(),
                    "detail": config_check.as_ref().err().map(|e| e.to_string()).unwrap_or_else(|| format!("schema_version={}", config.schema_version)),
                }),
                json!({
                    "name": "dry_run_default",
                    "ok": config.capture.dry_run && config.safety.dry_run_default,
                    "detail": format!("capture.dry_run={} safety.dry_run_default={}", config.capture.dry_run, config.safety.dry_run_default),
                }),
                json!({
                    "name": "loopback_relay_bind",
                    "ok": !config.relay.allow_lan,
                    "detail": format!("bind={} allow_lan={}", config.relay.bind_addr, config.relay.allow_lan),
                }),
                json!({
                    "name": "remote_control_disabled",
                    "ok": !remote_enabled,
                    "status": if remote_enabled { "warn" } else { "ok" },
                    "detail": if remote_enabled { "remote control enabled with per-session approval" } else { "remote control disabled (default)" },
                }),
                json!({
                    "name": "patterns_loaded",
                    "ok": pattern_count > 0,
                    "detail": format!("{pattern_count} patterns"),
                }),
                json!({
                    "name": "profiles_loaded",
                    "ok": profile_count > 0,
                    "detail": format!("{profile_count} profiles"),
                }),
            ];
            Ok(json!({
                "ok": config_check.is_ok(),
                "checks": checks,
                "config_summary": config.summary(),
                "dry_run": engine_snapshot.dry_run,
                "engine_state": engine_snapshot.state.as_str(),
                "version": env!("CARGO_PKG_VERSION"),
            }))
        }
        "backendstatuses" => {
            let statuses: Vec<Value> = backend_statuses()
                .into_iter()
                .map(|status| {
                    json!({
                        "name": status.name,
                        "state": status.state,
                        "notes": status.notes,
                    })
                })
                .collect();
            Ok(json!({ "backends": statuses, "count": statuses.len() }))
        }
        "listwindows" => {
            let locator = MockWindowLocator::with_sample_window();
            let windows: Vec<Value> = locator
                .find_game_windows()?
                .into_iter()
                .map(|window| {
                    json!({
                        "hwnd": window.hwnd,
                        "pid": window.pid,
                        "title": window.title,
                        "width": window.width,
                        "height": window.height,
                        "x": window.x,
                        "y": window.y,
                        "dpi_scale": window.dpi_scale,
                        "is_minimized": window.is_minimized,
                        "is_elevated": window.is_elevated,
                    })
                })
                .collect();
            Ok(json!({ "windows": windows, "count": windows.len(), "source": "mock" }))
        }
        "probecapture" => {
            let mut capture = StaticCapture::demo();
            let backend_name = capture.name();
            let frame = capture.capture()?;
            let detector = ColorBlobDetector::new(ColorBlobDetector::demo_classes());
            let detections = detector.detect(&frame);
            let detections_value: Vec<Value> = detections
                .iter()
                .map(|detection| {
                    json!({
                        "class_id": detection.class_id,
                        "label": detection.label,
                        "kind": detection.kind,
                        "confidence": detection.confidence,
                        "bbox": detection.bbox,
                        "centroid": detection.centroid,
                        "area_px": detection.area_px,
                    })
                })
                .collect();
            Ok(json!({
                "backend": backend_name,
                "width": frame.width(),
                "height": frame.height(),
                "detections": detections_value,
                "count": detections_value.len(),
            }))
        }
        "exportdiagnostics" => {
            let config = state.config_snapshot();
            let mut config_value = serde_json::to_value(&config)?;
            redact_secrets(&mut config_value);
            let backends: Vec<Value> = backend_statuses()
                .into_iter()
                .map(|status| {
                    json!({ "name": status.name, "state": status.state, "notes": status.notes })
                })
                .collect();
            let engine_logs = {
                let engine = state.lock_engine();
                engine.snapshot().logs
            };
            let mut logs: Vec<Value> = engine_logs
                .iter()
                .map(|entry| {
                    json!({
                        "source": "engine",
                        "level": entry.level,
                        "message": redact_string_secrets(&entry.message),
                        "ts_ms": entry.ts_ms,
                    })
                })
                .collect();
            let server_logs = state.server_logs();
            let start = server_logs.len().saturating_sub(100);
            logs.extend(server_logs[start..].iter().map(|entry| {
                json!({
                    "source": "ipc",
                    "level": entry.level,
                    "message": redact_string_secrets(&entry.message),
                    "ts": entry.ts,
                    "ts_ms": entry.ts_ms,
                })
            }));
            Ok(json!({
                "generated_at": chrono::Utc::now().to_rfc3339(),
                "version": env!("CARGO_PKG_VERSION"),
                "redacted": true,
                "config": config_value,
                "config_summary": redact_string_secrets(&config.summary()),
                "backends": backends,
                "logs": logs,
            }))
        }
        "resetsettings" => {
            let defaults = nectarpilot_core::AppConfig::default();
            {
                let mut config = lock_or_recover(&state.config);
                *config = defaults.clone();
            }
            let snapshot = {
                let mut engine = state.lock_engine();
                engine.context_mut().config = defaults.clone();
                engine.set_dry_run(defaults.capture.dry_run || defaults.safety.dry_run_default);
                engine.snapshot()
            };
            let _ = state
                .store
                .set_path("settings", serde_json::to_value(&defaults)?);
            let _ = state
                .store
                .set_path("state.ui.theme", json!(defaults.appearance.theme));
            let _ = state.store.set_path(
                "state.ui.color_scheme",
                json!(defaults.appearance.color_scheme),
            );
            {
                let mut remote = lock_or_recover(&state.remote);
                remote.set_enabled(defaults.remote.enabled);
            }
            state.broadcast_remote_session(false, None, None);
            state.broadcast_engine_snapshot(&snapshot);
            state.push_log("info", "settings reset to defaults via RPC");
            Ok(json!({
                "reset": true,
                "summary": defaults.summary(),
            }))
        }
        "getlogs" => {
            let limit = get_u64(params, &["limit", "count"])
                .unwrap_or(200)
                .clamp(1, 5_000) as usize;
            let engine_logs = {
                let engine = state.lock_engine();
                engine.snapshot().logs
            };
            let mut combined: Vec<LogEntry> = engine_logs
                .into_iter()
                .map(|entry| LogEntry {
                    level: entry.level,
                    message: redact_string_secrets(&entry.message),
                    ts: chrono::DateTime::<chrono::Utc>::from_timestamp_millis(entry.ts_ms as i64)
                        .map(|dt| dt.to_rfc3339())
                        .unwrap_or_default(),
                    ts_ms: entry.ts_ms,
                    source: "engine".to_owned(),
                })
                .collect();
            combined.extend(state.server_logs());
            combined.sort_by_key(|entry| entry.ts_ms);
            if combined.len() > limit {
                let overflow = combined.len() - limit;
                combined.drain(..overflow);
            }
            Ok(json!({
                "logs": combined,
                "count": combined.len(),
            }))
        }
        other => Err(IpcError::Rpc(format!("unknown System method {other:?}"))),
    }
}

// ---------------------------------------------------------------------------
// Theme
// ---------------------------------------------------------------------------

async fn dispatch_theme(state: &AppState, method: &str, params: &Value) -> Result<Value, IpcError> {
    match method.to_ascii_lowercase().as_str() {
        "gettheme" => {
            let theme = state
                .store
                .get_path("state.ui.theme")
                .and_then(|value| value.as_str().map(str::to_owned))
                .unwrap_or_else(|| state.config_snapshot().appearance.theme);
            Ok(json!({ "theme": theme }))
        }
        "settheme" => {
            let theme = require_str(params, &["theme"], "theme")?.to_ascii_lowercase();
            if !matches!(theme.as_str(), "dark" | "light" | "system") {
                return Err(IpcError::Validation(format!(
                    "theme must be one of [\"dark\", \"light\", \"system\"], got {theme:?}"
                )));
            }
            {
                let mut config = lock_or_recover(&state.config);
                config.appearance.theme = theme.clone();
            }
            {
                let mut engine = state.lock_engine();
                engine.context_mut().config.appearance.theme = theme.clone();
            }
            state.store.set_path("state.ui.theme", json!(theme))?;
            state
                .store
                .set_path("settings.appearance.theme", json!(theme))?;
            Ok(json!({ "theme": theme }))
        }
        "getcolorscheme" => {
            let scheme = state
                .store
                .get_path("state.ui.color_scheme")
                .and_then(|value| value.as_str().map(str::to_owned))
                .unwrap_or_else(|| state.config_snapshot().appearance.color_scheme);
            Ok(json!({ "color_scheme": scheme }))
        }
        "setcolorscheme" => {
            let scheme = require_str(
                params,
                &["color_scheme", "colorScheme", "scheme"],
                "color scheme",
            )?;
            if scheme.len() > 32
                || !scheme
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
            {
                return Err(IpcError::Validation(
                    "color scheme may only contain ASCII letters, digits, '_' or '-'".to_owned(),
                ));
            }
            {
                let mut config = lock_or_recover(&state.config);
                config.appearance.color_scheme = scheme.clone();
            }
            {
                let mut engine = state.lock_engine();
                engine.context_mut().config.appearance.color_scheme = scheme.clone();
            }
            state
                .store
                .set_path("state.ui.color_scheme", json!(scheme))?;
            state
                .store
                .set_path("settings.appearance.color_scheme", json!(scheme))?;
            Ok(json!({ "color_scheme": scheme }))
        }
        other => Err(IpcError::Rpc(format!("unknown Theme method {other:?}"))),
    }
}

// ---------------------------------------------------------------------------
// Dashboard
// ---------------------------------------------------------------------------

async fn dispatch_dashboard(
    state: &AppState,
    method: &str,
    params: &Value,
) -> Result<Value, IpcError> {
    match method.to_ascii_lowercase().as_str() {
        "snapshot" => {
            let engine_snapshot = state.lock_engine().snapshot();
            let active_preset = lock_or_recover(&state.presets).active_default.clone();
            let relay = {
                let hub = lock_or_recover(&state.relay_hub);
                serde_json::to_value(hub.status_snapshot())?
            };
            let (remote_enabled, remote_session) = {
                let remote = lock_or_recover(&state.remote);
                (remote.enabled(), remote.active_session().cloned())
            };
            let stats = lock_or_recover(&state.stats).clone();
            Ok(json!({
                "engine": engine_snapshot,
                "active_preset": active_preset,
                "relay": relay,
                "remote_enabled": remote_enabled,
                "remote_session": remote_session,
                "current_session": stats.current_session,
                "timers": state.store.get_path("state.dashboard.timers").unwrap_or_else(|| json!({})),
                "skipped_quests": state.store.get_path("state.quests.skipped").unwrap_or_else(|| json!([])),
            }))
        }
        "adjusttimer" => {
            let id = validate_timer_id(params)?;
            let path = format!("state.dashboard.timers.{id}");
            let mut timer = read_timer(state, &id);
            let current = timer
                .get("remaining_secs")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let delta =
                get_i64(params, &["delta_secs", "deltaSeconds", "delta", "seconds"]).unwrap_or(0);
            let remaining = current.saturating_add(delta).max(0);
            let running = get_bool(params, &["running", "enabled"])
                .or_else(|| timer.get("running").and_then(Value::as_bool))
                .unwrap_or(true);
            timer = json!({
                "id": id,
                "remaining_secs": remaining,
                "running": running,
            });
            state.store.set_path(&path, timer.clone())?;
            Ok(timer)
        }
        "marktimer" => {
            let id = validate_timer_id(params)?;
            let path = format!("state.dashboard.timers.{id}");
            let now = chrono::Utc::now().to_rfc3339();
            let timer = json!({
                "id": id,
                "remaining_secs": 0,
                "running": false,
                "marked": true,
                "marked_at": now,
            });
            state.store.set_path(&path, timer.clone())?;
            Ok(timer)
        }
        "settimerenabled" => {
            let id = validate_timer_id(params)?;
            let enabled = get_bool(params, &["enabled", "running"]).unwrap_or(true);
            let path = format!("state.dashboard.timers.{id}");
            let mut timer = read_timer(state, &id);
            if let Some(object) = timer.as_object_mut() {
                object.insert("id".to_owned(), json!(id));
                object.insert("running".to_owned(), json!(enabled));
            }
            state.store.set_path(&path, timer.clone())?;
            Ok(timer)
        }
        "skipquest" => {
            let quest = require_str(params, &["quest", "name", "id"], "quest")?;
            let mut skipped = state
                .store
                .get_path("state.quests.skipped")
                .and_then(|value| value.as_array().cloned())
                .unwrap_or_default();
            if !skipped
                .iter()
                .any(|value| value.as_str() == Some(quest.as_str()))
            {
                skipped.push(json!(quest));
            }
            state
                .store
                .set_path("state.quests.skipped", Value::Array(skipped.clone()))?;
            Ok(json!({
                "skipped": true,
                "quest": quest,
                "count": skipped.len(),
            }))
        }
        other => Err(IpcError::Rpc(format!("unknown Dashboard method {other:?}"))),
    }
}

fn read_timer(state: &AppState, id: &str) -> Value {
    state
        .store
        .get_path(&format!("state.dashboard.timers.{id}"))
        .filter(|value| value.is_object())
        .unwrap_or_else(|| json!({ "id": id, "remaining_secs": 0, "running": false }))
}

// ---------------------------------------------------------------------------
// Relay
// ---------------------------------------------------------------------------

fn relay_status_value(state: &AppState) -> Result<Value, IpcError> {
    let snapshot = lock_or_recover(&state.relay_hub).status_snapshot();
    let mut value = serde_json::to_value(&snapshot)?;
    if let Some(object) = value.as_object_mut() {
        object.insert("mode".to_owned(), json!("local"));
        object.insert(
            "connected".to_owned(),
            state
                .store
                .get_path("state.networking.connected")
                .unwrap_or(Value::Bool(false)),
        );
        object.insert(
            "allow_lan".to_owned(),
            json!(state.config_snapshot().relay.allow_lan),
        );
        object.insert(
            "allowed_commands".to_owned(),
            json!(nectarpilot_relay::ALLOWED_COMMANDS),
        );
        object.insert(
            "remote_enabled".to_owned(),
            json!(lock_or_recover(&state.remote).enabled()),
        );
    }
    Ok(value)
}

fn with_flag(mut value: Value, key: &str, flag: bool) -> Value {
    if let Some(object) = value.as_object_mut() {
        object.insert(key.to_owned(), json!(flag));
    }
    value
}

fn dispatch_relay(state: &AppState, method: &str, params: &Value) -> Result<Value, IpcError> {
    match method.to_ascii_lowercase().as_str() {
        "status" => relay_status_value(state),
        "startlocal" => {
            let config = state.config_snapshot();
            let address = format!("{}:{}", config.relay.bind_addr, config.relay.port);
            let name = lock_or_recover(&state.relay_hub).name().to_owned();
            let _ = state
                .store
                .set_path("state.networking.connected", json!(true));
            let _ = state
                .store
                .set_path("state.networking.relay_name", json!(name));
            let _ = state
                .store
                .set_path("state.networking.connecting_address", json!(address));
            let status = relay_status_value(state)?;
            Ok(with_flag(status, "started", true))
        }
        "stoplocal" => {
            let _ = state
                .store
                .set_path("state.networking.connected", json!(false));
            let _ = state
                .store
                .set_path("state.networking.connecting_address", json!(""));
            let status = relay_status_value(state)?;
            Ok(with_flag(status, "stopped", true))
        }
        "connect" => {
            if let Some(join_code) = first_str(
                params,
                &["join_code", "joinCode", "code", "join_link", "joinLink"],
            ) {
                let hub = lock_or_recover(&state.relay_hub);
                if !hub.join_code_matches(&join_code) {
                    return Err(IpcError::Validation(
                        "join code does not match this relay".to_owned(),
                    ));
                }
            }
            let config = state.config_snapshot();
            let address = first_str(params, &["address", "addr", "url"])
                .unwrap_or_else(|| format!("{}:{}", config.relay.bind_addr, config.relay.port));
            let _ = state
                .store
                .set_path("state.networking.connected", json!(true));
            let _ = state
                .store
                .set_path("state.networking.connecting_address", json!(address));
            let status = relay_status_value(state)?;
            Ok(with_flag(status, "connected", true))
        }
        "disconnect" => {
            let _ = state
                .store
                .set_path("state.networking.connected", json!(false));
            let _ = state
                .store
                .set_path("state.networking.connecting_address", json!(""));
            let status = relay_status_value(state)?;
            Ok(with_flag(status, "disconnected", true))
        }
        "approvejoin" => {
            let request_id = require_str(params, &["request_id", "requestId", "id"], "request_id")?;
            let envelopes = {
                let mut hub = lock_or_recover(&state.relay_hub);
                hub.approve(&request_id)?
            };
            let _ = state
                .store
                .delete_path(&format!("state.networking.pending_requests[{request_id}]"));
            Ok(json!({
                "approved": true,
                "request_id": request_id,
                "responses": envelopes.len(),
            }))
        }
        "denyjoin" => {
            let request_id = require_str(params, &["request_id", "requestId", "id"], "request_id")?;
            let envelopes = {
                let mut hub = lock_or_recover(&state.relay_hub);
                hub.deny(&request_id)?
            };
            let _ = state
                .store
                .delete_path(&format!("state.networking.pending_requests[{request_id}]"));
            Ok(json!({
                "denied": true,
                "request_id": request_id,
                "responses": envelopes.len(),
            }))
        }
        "trustidentity" => {
            let identity = require_str(params, &["identity", "id"], "identity")?;
            lock_or_recover(&state.relay_hub).trust_identity(identity.clone());
            Ok(json!({ "trusted": true, "identity": identity }))
        }
        "banidentity" => {
            let identity = require_str(params, &["identity", "id"], "identity")?;
            lock_or_recover(&state.relay_hub).ban_identity(&identity);
            Ok(json!({ "banned": true, "identity": identity }))
        }
        "rotatecode" => {
            let code = lock_or_recover(&state.relay_hub).rotate_join_code();
            Ok(json!({
                "join_code": code,
                "formatted": nectarpilot_relay::format_join_code(&code),
            }))
        }
        "setpolicy" => {
            let raw = require_str(params, &["policy", "join_policy", "joinPolicy"], "policy")?;
            let policy = match raw.to_ascii_lowercase().as_str() {
                "open" => JoinPolicy::Open,
                "approval" => JoinPolicy::Approval,
                "trusted_only" => JoinPolicy::TrustedOnly,
                other => {
                    return Err(IpcError::Validation(format!(
                        "invalid join policy {other:?} (expected open, approval, or trusted_only)"
                    )));
                }
            };
            lock_or_recover(&state.relay_hub).set_policy(policy);
            {
                let mut config = lock_or_recover(&state.config);
                config.relay.join_policy = raw.to_ascii_lowercase();
            }
            let _ = state.store.set_path(
                "settings.relay.join_policy",
                json!(raw.to_ascii_lowercase()),
            );
            Ok(json!({ "policy": raw.to_ascii_lowercase() }))
        }
        "listremoterequests" => {
            let remote = lock_or_recover(&state.remote);
            let requests = remote.list_requests();
            let active = remote.active_session().cloned();
            Ok(json!({
                "enabled": remote.enabled(),
                "requests": requests,
                "active_session": active,
                "audit_entries": remote.audit_log().len(),
            }))
        }
        "approveremote" => {
            let request_id = require_str(params, &["request_id", "requestId", "id"], "request_id")?;
            let permission = if let Some(raw) =
                first_str(params, &["permission", "permission_granted", "grant"])
            {
                RemotePermission::parse(&raw).ok_or_else(|| {
                    IpcError::Validation(format!(
                        "invalid remote permission {raw:?} (expected view or control)"
                    ))
                })?
            } else {
                let remote = lock_or_recover(&state.remote);
                remote
                    .list_requests()
                    .into_iter()
                    .find(|request| request.id == request_id)
                    .map(|request| request.requested_permission)
                    .unwrap_or(RemotePermission::Control)
            };
            let session = {
                let mut remote = lock_or_recover(&state.remote);
                remote.approve(&request_id, permission)?
            };
            state.broadcast_remote_session(
                true,
                Some(session.permission),
                Some(session.guest.clone()),
            );
            state.push_log(
                "info",
                format!(
                    "remote session approved: {} ({})",
                    session.guest,
                    session.permission.as_str()
                ),
            );
            Ok(json!({ "approved": true, "session": session }))
        }
        "denyremote" => {
            let request_id = require_str(params, &["request_id", "requestId", "id"], "request_id")?;
            let request = {
                let mut remote = lock_or_recover(&state.remote);
                remote.deny(&request_id)?
            };
            state.push_log(
                "info",
                format!("remote session request denied: {}", request.guest),
            );
            Ok(json!({ "denied": true, "request_id": request_id }))
        }
        "endremotesession" => {
            let selector = first_str(params, &["session_id", "sessionId", "id", "session"])
                .unwrap_or_else(|| "active".to_owned());
            let ended = {
                let mut remote = lock_or_recover(&state.remote);
                remote.end_session(&selector)?
            };
            state.broadcast_remote_session(false, None, None);
            state.push_log("info", "remote session ended");
            Ok(json!({ "ended": true, "session": ended }))
        }
        other => Err(IpcError::Rpc(format!("unknown Relay method {other:?}"))),
    }
}

// ---------------------------------------------------------------------------
// Statistics
// ---------------------------------------------------------------------------

fn dispatch_statistics(state: &AppState, method: &str, params: &Value) -> Result<Value, IpcError> {
    match method.to_ascii_lowercase().as_str() {
        "getsession" => {
            let stats = lock_or_recover(&state.stats);
            Ok(json!({
                "active": stats.has_active_session(),
                "current_session": stats.current_session,
                "sessions_recorded": stats.sessions.len(),
                "updated_at": stats.updated_at,
            }))
        }
        "gethourly" => {
            let limit = get_u64(params, &["limit", "count"])
                .unwrap_or(48)
                .clamp(1, 10_000) as usize;
            let stats = lock_or_recover(&state.stats);
            let mut buckets: Vec<_> = stats.hourly.values().cloned().collect();
            buckets.sort_by_key(|bucket| bucket.hour_epoch);
            if buckets.len() > limit {
                let overflow = buckets.len() - limit;
                buckets.drain(..overflow);
            }
            Ok(json!({
                "hourly": buckets,
                "count": buckets.len(),
            }))
        }
        "gethistory" => {
            let limit = get_u64(params, &["limit", "count"])
                .unwrap_or(50)
                .clamp(1, 10_000) as usize;
            let stats = lock_or_recover(&state.stats);
            let mut sessions = stats.sessions.clone();
            if sessions.len() > limit {
                let overflow = sessions.len() - limit;
                sessions.drain(..overflow);
            }
            Ok(json!({
                "sessions": sessions,
                "count": sessions.len(),
            }))
        }
        other => Err(IpcError::Rpc(format!(
            "unknown Statistics method {other:?}"
        ))),
    }
}
