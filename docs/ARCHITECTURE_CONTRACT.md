# NectarPilot — Architecture Contract

**Version:** 1.0 · **Status:** Canonical cross-crate contract for Waves 1–4 · **License:** MIT

This document pins the exact crate graph, file ownership boundaries, core traits, DTOs, and wire protocols so parallel implementation agents can build clean, compatible modules with zero merge conflicts.

---

## 1. Strict Clean-Room & Security Rules (Non-Negotiable)

1. **Clean-room boundary:**
   - Implementers may read ONLY NectarPilot files, this contract, and clean functional/architectural specifications derived from public documentation and an external functional specification.
   - **NEVER** read, copy, embed, reference, or decrypt anything from any external proprietary reverse-engineering directory (no extracted frontend bundles, images, fonts, `.bin` model/pattern files, disassembly, or proprietary keys).
   - **Zero** proprietary branding, URLs, account servers, OAuth flows, paid tiers, license keys, HWID fingerprinting, DRM/virtualizer hooks, Tor binaries, or default-on telemetry/crash upload.
   - Run `python scripts/clean_room_audit.py` before every merge; it enforces the prohibited-identifier and opaque-blob checks with zero allowlist exceptions.
2. **Security-by-default invariants (addressing all 15 findings in reference `docs/12`):**
   - `capture.dry_run: true` and `safety.dry_run_default: true` by default; live input requires an explicit `LiveInputUnlock` AND an un-triggered kill switch (`F8` default).
   - All network services default to loopback `127.0.0.1`. Non-loopback LAN relay requires explicit `allow_lan: true` AND authenticated AEAD encryption (never plaintext LAN traffic).
   - Remote control defaults to `enabled: false`, mandates `require_session_approval: true`, enforces `view` vs `control` scopes, blocks mutations to `remote.*`, `safety.*`, `relay.allow_lan`, and secret fields, and writes an append-only local audit log.
   - Loopback IPC (`nectarpilot-ipc`) and opt-in MCP (`NECTARPILOT_MCP=1`) refuse non-loopback binds, require a per-session random 256-bit bearer token, and validate `Host` and `Origin` headers.
   - Telemetry and crash uploads default to `false`; diagnostic bundles and preset exports automatically redact Discord tokens, webhook URLs, private server links, and bearer tokens.
   - Persistence writes atomically (temp file + `sync_all` + rename) and quarantines corrupt files to `<filename>.corrupt-<unix_ts>`.
   - Lua sandbox (`mlua` Lua 5.4 vendored) strips `os`, `io`, `package`, `debug`, `dofile`, `loadfile`, `loadlib`, `collectgarbage`, `string.dump`, and enforces instruction, step, sleep, recursion, and wall-time budgets externally.
   - WebView/UI uses strict CSP (`default-src 'self'`) and zero external CDN links.

---

## 2. Workspace Crate Graph (10 Units)

```text
nectarpilot-desktop (Tauri v2 shell, Wave 4)
  ├── ui/ (React 19 + TypeScript + Vite -> ui/dist, Wave 3)
  ├── nectarpilot-ipc (Loopback HTTP/WS + Studio /link + Remote + MCP, Wave 3)
  ├── nectarpilot-engine (Master state machine + all automation modules, Wave 2)
  └── nectarpilot-platform (Native Windows capture/input/hotkeys/vault, Wave 1)

nectarpilot-cli (Full CLI binary `nectarpilot`, Wave 3)
  ├── nectarpilot-ipc
  ├── nectarpilot-engine
  ├── nectarpilot-relay
  ├── nectarpilot-script
  ├── nectarpilot-platform
  ├── nectarpilot-vision
  └── nectarpilot-core

nectarpilot-ipc
  ├── nectarpilot-engine
  ├── nectarpilot-relay
  ├── nectarpilot-script
  ├── nectarpilot-vision
  ├── nectarpilot-platform
  └── nectarpilot-core

nectarpilot-engine
  ├── nectarpilot-core
  ├── nectarpilot-vision
  ├── nectarpilot-platform
  ├── nectarpilot-script
  └── nectarpilot-relay

nectarpilot-platform ──> nectarpilot-vision ──> nectarpilot-core
nectarpilot-script   ──> nectarpilot-core (optional)
nectarpilot-relay    (standalone; serde/tokio/crypto)
nectarpilot-core     (pure domain/config/store/AI profiles/planters/watchdogs)
```

---

## 3. Parallel File Ownership Matrix

To prevent merge conflicts, each worker edits ONLY its assigned paths:

### Wave 1
| Worker | Owned Paths | Must NOT Edit |
| --- | --- | --- |
| `w1-core-store` | `crates/nectarpilot-core/src/{store.rs, persistence.rs, config.rs, state.rs, accounts.rs, presets.rs, statistics.rs}`, `config/default.yaml` | `lib.rs`, `Cargo.toml`, `tokens.rs`, `curves.rs`, `profiles.rs`, `scoring.rs`, `planters.rs`, `scheduler.rs`, `watchdog.rs` |
| `w1-core-ai-planters` | `crates/nectarpilot-core/src/{tokens.rs, curves.rs, profiles.rs, scoring.rs, planters.rs, scheduler.rs, watchdog.rs}`, `config/profiles/**` | `lib.rs`, `Cargo.toml`, `store.rs`, `persistence.rs`, `config.rs`, `state.rs`, `accounts.rs`, `presets.rs`, `statistics.rs` |
| `w1-platform-win` | `crates/nectarpilot-platform/**` | Any other crate or root `Cargo.toml` |
| `w1-script-lua` | `crates/nectarpilot-script/**`, `config/patterns/**` | Any other crate or root `Cargo.toml` |

### Wave 2
| Worker | Owned Paths | Must NOT Edit |
| --- | --- | --- |
| `w2-vision-onnx-ocr` | `crates/nectarpilot-vision/**`, `models/README.md` | Any other crate or root `Cargo.toml` |
| `w2-engine-gather-planters` | `crates/nectarpilot-engine/src/{lib.rs, context.rs, state_machine.rs, gather.rs, field_router.rs, planters.rs}`, `crates/nectarpilot-engine/Cargo.toml` (only add crate-local deps if needed) | `quests.rs`, `inventory.rs`, `collect.rs`, `memory_match.rs`, `hops.rs`, `rbc.rs`, `tad_sync.rs`, `boosts.rs`, `reporting.rs` |
| `w2-engine-collect-tools` | `crates/nectarpilot-engine/src/{quests.rs, inventory.rs, collect.rs, memory_match.rs, hops.rs, rbc.rs, tad_sync.rs, boosts.rs, reporting.rs}` | `lib.rs`, `Cargo.toml`, `context.rs`, `state_machine.rs`, `gather.rs`, `field_router.rs`, `planters.rs` |
| `w2-relay-net` | `crates/nectarpilot-relay/**` | Any other crate or root `Cargo.toml` |

### Wave 3
| Worker | Owned Paths |
| --- | --- |
| `w3-ipc-api-mcp` | `crates/nectarpilot-ipc/**` |
| `w3-cli-diag` | `crates/nectarpilot-cli/**` |
| `w3-frontend-react` | `ui/**` (Vite + React 19 + TypeScript outputting `ui/dist/`) |

### Wave 4
| Worker | Owned Paths |
| --- | --- |
| `w4-desktop-shell` | `crates/nectarpilot-desktop/**` (+ adding member to root `Cargo.toml` if not yet added) |
| `w4-verify-audit` | `crates/nectarpilot-e2e/**`, `scripts/clean_room_audit.py`, `docs/*.md`, `README.md`, `.github/workflows/ci.yml` |

---

## 4. Core Module Contracts (`nectarpilot-core`)

### Preserved M0 Exports (never break signatures)
- `AppConfig`, `CoreError`, `ActiveBuff`, `BoundingBox`, `Detection`, `GatherState`, `HiveColor`, `MovementProfile`, `Point`, `TokenKind`, `PlanterAction`, `PlanterActionKind`, `PlanterPlanner`, `PriorityScorer`, `ScoreBreakdown`, `StallDetector`.
- Existing `config/default.yaml` fields must continue to parse and pass validation with `#[serde(default, deny_unknown_fields)]`. New optional sections must use `#[serde(default)]` so existing minimal configs remain valid.

### `store.rs` — Reactive Path Store
- Root namespaces: `["settings", "state", "accounts", "planters", "statistics", "analytics", "pathtest"]`.
- Path grammar: dot + bracket notation (`settings.presets[Default].gather.ai.hive_color`, `accounts.accounts[0].preset`, wildcard listeners `*` and `**`).
- `PathStore`: `new()`, `get_path(&str) -> Option<serde_json::Value>`, `set_path(&str, Value) -> Result<PathChange, CoreError>`, `append_path(&str, Value) -> Result<PathChange, CoreError>`, `delete_path(&str) -> Result<PathChange, CoreError>`, `rollback(&PathChange) -> Result<(), CoreError>`, `snapshot_root(&str) -> Option<Value>`, `preload_ops() -> Vec<PathOp>`, `subscribe(pattern, callback) -> SubscriptionId`, `unsubscribe(id)`.
- `PathOp`: `{ op: "set" | "append" | "delete" | "rollback", path: String, value: Option<Value>, id: u64, client_id: Option<String> }`.

### `persistence.rs` — Atomic Storage & Quarantine
- `config_dir(override_dir: Option<&Path>) -> PathBuf` (uses `directories::ProjectDirs::from("org", "nectarpilot", "NectarPilot")` or `%APPDATA%\NectarPilot`).
- `atomic_write(path: &Path, bytes: &[u8]) -> Result<(), CoreError>` (write `.tmp`, `sync_all`, rename).
- `load_yaml_or_quarantine<T: DeserializeOwned + Default>(path: &Path) -> Result<(T, Option<PathBuf>), CoreError>` — on parse error, moves corrupt file to `<filename>.corrupt-<unix_ts>` and returns `(T::default(), Some(quarantine_path))`.
- `load_json_or_quarantine<T: DeserializeOwned + Default>(path: &Path) -> Result<(T, Option<PathBuf>), CoreError>`.

### `presets.rs` — Secret Redaction & Sanitized Export
- `redact_secrets(value: &mut serde_json::Value)` scrubs keys matching `token`, `webhook`, `webhook_url`, `private_server_link`, `secret`, `password`, `api_key`, `bearer`, `join_code` (replaced with `""` or `"[REDACTED]"` in diagnostic strings).
- `export_sanitized_preset(preset: &PresetConfig) -> Result<String, CoreError>`.
- `import_preset_yaml(yaml: &str) -> Result<PresetConfig, CoreError>`.

### `tokens.rs` — 67-Class Token & Field-Object Taxonomy
- `TokenClass` enum with all 67 distinct Bee Swarm Simulator classes (standard pollen/nectar/honey/ability tokens, marks, flames, bubbles, duped tokens, fuzz bombs, balloons, tornadoes, sprinklers, blooms, loot/eggs, vicious spikes, etc.) + `TokenClassMeta { id, label, category, high_value, duped, default_lifespan_secs }`.
- `TokenClass::all() -> &'static [TokenClass]` (length == 67), `from_id(&str) -> Option<TokenClass>`, `meta(&self) -> TokenClassMeta`.

### `curves.rs` & `profiles.rs` — Curve-Based Movement Profiles
- `Curve`: `Linear { points }`, `Exponential { base, rate, offset, clamp_min, clamp_max }`, `Piecewise { knots: Vec<(f32, f32)> }` with `eval(&self, x: f32) -> f32`.
- `AiMovementProfile`: `version`, `name`, `hive`, `base_token_weights: BTreeMap<String, f32>`, `tuning: ProfileTuning`, `action_rules: Vec<ActionRule>` (`ReturnToSprinkler`, `ExecutePattern { pattern }`).
- 5 clean-room built-in defaults: `Blue`, `Blue Eco`, `Red`, `Mixed`, `Gather (All Hives)` (exported in `config/profiles/*.yaml` and embedded via `include_str!` or constructors).
- `validate_profile`, `profile_content_hash` (SHA-256 hex).

### `planters.rs` — Planter Studio Solver
- 5 nectar types (`Comforting`, `Motivating`, `Refreshing`, `Satisfying`, `Invigorating`).
- `PlanterPlant`, `PlanterCycle`, `PlanterTrack`, `NectarTarget`, `LootScheduleCombo`, `PlanterStudioConfig`, `PlanterSolver::solve(&PlanterStudioConfig, &PlanterRuntimeState, horizon_minutes) -> Result<PlanterSchedule, CoreError>`.
- `PlanterPlanner` M0 API remains unchanged and working.

### `watchdog.rs`
- `StallDetector` (M0 preserved), `CaptureWatchdog`, `LaunchDeadlockWatchdog` (default 30 min), `ConsecutiveErrorGuard`, `ActionRateBudget` (sliding 60-second window).

---

## 5. Platform, Vision, Script & Relay Contracts

### `nectarpilot-platform`
- M0 traits preserved: `CaptureBackend`, `InputBackend`, `StaticCapture`, `DryRunInput`, `MouseButton`, `InputAction`, `BackendStatus`, `backend_statuses()`.
- New traits:
  - `WindowLocator`: `find_game_windows() -> Result<Vec<GameWindowInfo>, PlatformError>`, `rebind_window(previous: &GameWindowInfo) -> Result<GameWindowInfo, PlatformError>`.
  - `GlobalHotkeyGuard`: `is_kill_switch_triggered(&self) -> bool`, `reset_kill_switch(&self)`, `poll_events(&self) -> Vec<HotkeyEvent>` (`Start`, `Pause`, `Stop`, `KillSwitch`).
  - `CredentialStore`: `get_secret(&self, key: &str)`, `set_secret(&self, key: &str, value: &str)`, `delete_secret(&self, key: &str)`.
  - `ProcessLauncher`: `parse_private_server_uri(uri: &str) -> Result<RobloxJoinTarget, PlatformError>`, `read_launch_command() -> Result<String, PlatformError>`.
- `LiveInputUnlock`: explicit safety token required to construct a live `WindowsInputBackend`; checks kill switch before every single OS input event.
- `CaptureMode`: `Auto`, `WindowWgc`, `DxgiDuplication`, `BitBlt`, `PrintWindow` with automatic demotion on consecutive failure.

### `nectarpilot-vision`
- M0 preserved: `RgbFrame`, `Detector`, `ColorBlobDetector`, `BlobClass`, `RgbRange`, `SyntheticScene`, `demo_scene`, `DEMO_WIDTH`, `DEMO_HEIGHT`, `VisionError`.
- New: `FramePool`, `OcrEngine` trait (`read_text(&self, frame: &RgbFrame, region: Option<BoundingBox>) -> Result<Vec<TextRegion>, VisionError>`), `TextRegion`, `OnnxDetector` (runtime dynamic-load `ort` adapter with DirectML → CUDA → CPU fallback & `GpuCrashGuard`), YOLO/CenterNet/Heatmap/Tile decoders, `ModelRegistry` (SHA-256 + license allowlist gate), `CalibratedCvDetector` (HSV/RGB + template NCC), `IoUTracker`, `BackpackAnalyzer`, `QuestScrollAnalyzer`, `InventoryGridAnalyzer`, `MemoryMatchGridAnalyzer`, `GlyphOcrEngine` (pure-Rust fallback), `WinOcrEngine` (`#[cfg(windows)]`), `OnnxOcrEngine`.

### `nectarpilot-script`
- M0 preserved: `PatternPlan`, `PatternStep`, `PatternLimits`, `FlatStep`, `ScriptError`.
- New: `LuaSandbox` (mlua 5.4 vendored, static admission check + runtime hook budgets), `LuaPatternMetadata` (`@Settings` JSON parser + `SetName`/dimensions), `PatternLibrary` (directory loader + `notify` watcher), `GatherRecording` / `GatherTickRecord` / `PathTestSuite` (JSONL read/write + step-replayer).
- Clean-room built-in Lua gather patterns under `config/patterns/lua/`.

### `nectarpilot-relay`
- M0 preserved: `PROTOCOL_VERSION`, `ALLOWED_COMMANDS`, `RelayError`, `JoinPolicy`, `Role`, `Envelope`, `RelayMessage`, `Member`, `PendingRequest`, `LocalRelayHub`.
- Extended `RelayMessage` variants (non-breaking additions): `SetRoleAck`, `Status`, `Subscribe`, `AltAction`, `Mondo`, `TadSync`, `VicDetect`, `SearchedServer`.
- 3 relay modes:
  - `InternalRelay`: in-process single-user bus.
  - `LocalRelay`: TCP server/client binding `127.0.0.1:39123` by default; non-loopback requires `allow_lan: true` AND ChaCha20-Poly1305 AEAD framing keyed via HKDF-SHA256 from pairing code/PSK + random nonce + monotonic sequence counter (anti-replay). Optional mDNS `_nectarpilot._tcp`.
  - `SelfHostedRelay`: HTTP/WS server + client (`axum` + `tokio`) with REST endpoints `/relays/{me,join,update,delete,requests,requests/resolve,members/ban,regenerate-code}` and `/ws/relay`.

---

## 6. Wire Protocols (`nectarpilot-ipc` & `ui/`)

### Loopback IPC Server
- Bind: ALWAYS `127.0.0.1:<port>` (default `39124`; refuses non-loopback).
- Auth: `Authorization: Bearer <session_token>` on HTTP; `?token=<session_token>` or `Sec-WebSocket-Protocol: bearer.<token>` on WS. Strict `Host` & `Origin` validation allowing only `127.0.0.1`, `localhost`, and Tauri app origin (`tauri://localhost` / `http://tauri.localhost`).
- Static UI serving: serves `ui/dist` with CSP header `default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self' ws://127.0.0.1:* http://127.0.0.1:*;`.

### WebSocket `/ws/state` Reactive Sync
Server → Client JSON messages:
- `{ "event": "preload_batch", "ops": [...], "counter": u64 }`
- `{ "event": "runtime_snapshot", "roots": { ... }, "counter": u64 }`
- `{ "event": "set" | "append" | "delete" | "rollback", "path": "...", "value": ..., "id": u64, "client_id": "..." }`
- `{ "event": "resync" | "counter_resync", "counter": u64 }`
- `{ "event": "engine_state", "state": "...", "dry_run": bool, "kill_switch": bool, ... }`
- `{ "event": "remote_session", "active": bool, "permission": "view" | "control" | null, "guest": "..." }`
- `{ "event": "log", "level": "...", "message": "...", "ts": "..." }`

Client → Server JSON messages:
- `{ "op": "set_client" | "append_client" | "delete_client", "path": "...", "value": ..., "id": u64, "client_id": "..." }`
- `{ "op": "ack_preload" }`
- `{ "op": "request_resync" }`

### HTTP JSON-RPC `POST /api/rpc`
Request: `{ "namespace": "<NS>", "method": "<Method>", "params": { ... } }`
Response: `{ "ok": true, "result": ... }` or `{ "ok": false, "error": { "code": "...", "message": "..." } }`

Namespaces:
- `Control`: `Start`, `Pause`, `Stop`, `KillSwitch`, `ResetKillSwitch`, `Status`, `HopServer`, `RefreshPlanterSchedule`, `ClearPlanterSchedule`, `TriggerReportPreview`
- `Field`: `ListFields`, `ListPatterns`, `LoadPattern`, `SavePattern`, `MoveAlt`, `ResetAlt`
- `Preset`: `List`, `Create`, `Duplicate`, `Rename`, `Delete`, `ExportSanitized`, `Import`, `SetActive`
- `Planter`: `GetState`, `AdjustPlanter`, `RunAction`, `PredictHorizon`, `ResetCombo`
- `ProfileStudio`: `ListProfiles`, `GetProfile`, `SaveProfile`, `ImportProfile`, `SelectProfile`, `ReloadProfile`, `ListRecordings`, `StepRecording`
- `System`: `Doctor`, `BackendStatuses`, `ListWindows`, `ProbeCapture`, `ExportDiagnostics`, `ResetSettings`, `GetLogs`
- `Theme`: `GetTheme`, `SetTheme`, `GetColorScheme`, `SetColorScheme`
- `Dashboard`: `Snapshot`, `AdjustTimer`, `MarkTimer`, `SetTimerEnabled`, `SkipQuest`
- `Relay`: `Status`, `StartLocal`, `StopLocal`, `Connect`, `Disconnect`, `ApproveJoin`, `DenyJoin`, `TrustIdentity`, `BanIdentity`, `RotateCode`, `SetPolicy`, `ListRemoteRequests`, `ApproveRemote`, `DenyRemote`, `EndRemoteSession`
- `Statistics`: `GetSession`, `GetHourly`, `GetHistory`

### Profile Studio Live Link `WS /link`
Authenticated loopback WebSocket carrying tagged envelopes `{ "kind": "...", "payload": { ... } }`:
`Hello`, `HelloOK`, `ProfileApply`, `ProfileApplied`, `ProfileError`, `GatherStart`, `GatherSession`, `CameraConfirm`, `CameraSetYaw`, `MacroState`, `EngineCaps`, `StudioClosing`, `StudioCloseAck`.

### Opt-In MCP Server (`NECTARPILOT_MCP=1`, default `127.0.0.1:38472/mcp`)
Refuses non-loopback bind. Requires bearer token (`NECTARPILOT_MCP_TOKEN` or auto-generated). Streamable HTTP JSON-RPC 2.0 supporting `initialize`, `tools/list`, `tools/call`:
- `np_get_state`, `np_set_path`, `np_reset_paths`, `np_validate_config`, `np_plan_planters`, `np_run_simulation`, `np_list_patterns`.

### UI Multi-Window Query Routing
- `/` (default): main window with 6 tabs (`gather`, `collect`, `planters`, `status`, `tools`, `settings`)
- `/?window=dashboard`: Compact Dashboard
- `/?window=relay`: Squads & Relay Manager
- `/?window=studio`: Profile Studio & Test Bench
