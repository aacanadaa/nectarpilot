# Architecture

NectarPilot is a Cargo workspace separating pure decision logic from OS, network, and UI edges. Every crate has a single responsibility, deterministic tests, and explicit safety boundaries. The workspace comprises **10 units** (`core`, `vision`, `platform`, `script`, `relay`, `engine`, `ipc`, `cli`, `desktop`, and `ui/`) plus the `nectarpilot-e2e` verification crate.

## Crate map

| Unit | Path | Responsibility | Key public items |
| --- | --- | --- | --- |
| `nectarpilot-core` | `crates/nectarpilot-core` | Config schema/validation, reactive path store, atomic storage + quarantine, presets + redaction, token taxonomy, curves, AI movement profiles, scoring, planters solver, statistics, accounts, watchdogs | `AppConfig`, `PathStoreHandle`, `AiMovementProfile`, `AiScorer`, `PlanterSolver`, `PlanterExecutor` config types, `SessionStats`, `StallDetector`, `ActionRateBudget` |
| `nectarpilot-vision` | `crates/nectarpilot-vision` | RGB frames, color-blob + calibrated HSV/template detectors, ONNX runtime adapter, model registry, decoders, OCR engines, analyzers, tracker, synthetic fixtures | `RgbFrame`, `Detector`, `ColorBlobDetector`, `CalibratedCvDetector`, `OnnxDetector`, `ModelRegistry`, `GlyphOcrEngine`, `OcrEngine`, `IoUTracker`, `BackpackAnalyzer`, `QuestScrollAnalyzer`, `InventoryGridAnalyzer`, `MemoryMatchGridAnalyzer` |
| `nectarpilot-platform` | `crates/nectarpilot-platform` | Capture/input traits, mock + dry-run backends, native Windows backends, macOS/Linux stubs, hotkeys, credentials, window discovery/launch | `CaptureBackend`, `InputBackend`, `StaticCapture`, `DryRunInput`, `LiveInputUnlock`, `WindowsCaptureBackend`, `WindowsInputBackend`, `WindowsHotkeyGuard`, `WindowsCredentialStore`, `backend_statuses()` |
| `nectarpilot-script` | `crates/nectarpilot-script` | Declarative YAML patterns, sandboxed Lua 5.4 engine, pattern library + watcher, gather recordings, path test suites | `PatternPlan`, `FlatStep`, `LuaSandbox`, `LuaBudget`, `LuaPatternContext`, `PatternLibrary`, `GatherRecording`, `PathTestSuite` |
| `nectarpilot-relay` | `crates/nectarpilot-relay` | Relay protocol/policy hub, three transports, AEAD framing | `LocalRelayHub`, `JoinPolicy`, `Role`, `Envelope`, `RelayMessage`, `InternalRelay`, `LocalRelayServer`, `LocalRelayClient`, `SelfHostedRelayServer`, `SelfHostedRelayClient`, `SessionKeys`, `TransportError` |
| `nectarpilot-engine` | `crates/nectarpilot-engine` | Master state machine + all automation domain controllers | `AutomationEngine`, `EngineState`, `EngineSnapshot`, `GatherController`, `FieldRouter`, `PlanterExecutor`, `QuestController`, `InventoryScannerState`, `CollectScheduler`, `MemoryMatchSolver`, `ServerHopController`, `VicHopController`, `MondoHopController`, `RbcController`, `TadSyncController`, `AutoFieldBoostController`, `HotbarScheduler`, `AutoJellyController`, `SessionTracker`, `ReportPreview`, `WebhookConfig` |
| `nectarpilot-ipc` | `crates/nectarpilot-ipc` | Loopback HTTP/WS IPC, reactive state sync, Studio live link, approval-gated remote control, opt-in MCP | `start_ipc_server`, `IpcServerConfig`, `new_app_state`, `AppState`, `dispatch_rpc`, `RemoteManager`, `handle_studio_ws`, `start_mcp_server`, `McpServerConfig`, `STATIC_CSP_HEADER` |
| `nectarpilot-cli` | `crates/nectarpilot-cli` | `nectarpilot` command-line interface | `nectarpilot` binary |
| `nectarpilot-desktop` | `crates/nectarpilot-desktop` | Tauri v2 desktop shell (loads `ui/dist`, loopback IPC sidecar, strict CSP) | `nectarpilot-desktop` binary |
| `ui/` | `ui/` | React 19 + TypeScript + Vite multi-window SPA (main 6-tab window, dashboard, relay, studio); static dashboard preview in `ui/dashboard/` | `pnpm --dir ui run build` → `ui/dist/` |
| `nectarpilot-e2e` | `crates/nectarpilot-e2e` | End-to-end synthetic automation + security regression suites | `tests/e2e_automation.rs`, `tests/e2e_security.rs`, shared harness in `src/lib.rs` |

## Dependency graph

```text
nectarpilot-desktop (Tauri v2 shell) ──> nectarpilot-ipc ──> engine/relay/script/vision/platform/core
nectarpilot-cli ───────────────────────> ipc, engine, relay, script, platform, vision, core
nectarpilot-ipc ───────────────────────> engine, relay, script, vision, platform, core
nectarpilot-engine ────────────────────> core, vision, platform, script, relay
nectarpilot-platform ──> nectarpilot-vision ──> nectarpilot-core
nectarpilot-script ──> nectarpilot-core (optional)
nectarpilot-relay (standalone; serde/tokio/crypto)
nectarpilot-core (pure domain/config/store/profiles/planters/watchdogs)
nectarpilot-e2e ──> all crates (integration + security verification)
```

- `core` has no OS, input, or network dependencies; only file/config persistence.
- `vision` has a dependency-free baseline plus opt-in ONNX runtime loading via the `onnx` feature; no model weights ship in the repo.
- `platform` depends on `vision` only for `RgbFrame`; native Windows calls are compiled only on Windows, with documented stubs elsewhere.
- `script` and `relay` are independent of platform code and fully unit-testable.
- `ipc` refuses non-loopback binds; the desktop shell and UI talk to it over loopback with a per-session bearer token and strict CSP.

## Runtime flow (`nectarpilot run --dry-run`)

```text
CaptureBackend::capture()            (StaticCapture::demo or native Windows capture)
        │
        ▼
Detector/OCR pipeline                (ColorBlobDetector / CalibratedCvDetector / ONNX / GlyphOcr)
        │
        ▼
GatherController + AiMovementProfile (weights, buffs, gates, action rules, idle patrol, Lua fallback)
        │
        ▼
AutomationEngine::step_tick()        (state machine, watchdogs, action budget, kill switch)
        │
        ▼
InputBackend (DryRunInput records;  live WindowsInputBackend needs LiveInputUnlock + kill switch)
        │
        ▼
GatherRecording (JSONL) + PathStore (reactive state.*) + /ws/state broadcast
```

## IPC and wire protocols

- **HTTP JSON-RPC** `POST /api/rpc` with `Authorization: Bearer <token>`; 10 namespaces: `Control`, `Field`, `Preset`, `Planter`, `ProfileStudio`, `System`, `Theme`, `Dashboard`, `Relay`, `Statistics`.
- **WebSocket `/ws/state`** pushes `preload_batch`, `runtime_snapshot`, `set`/`append`/`delete`/`rollback`, `engine_state`, `remote_session`, `log`, `resync`/`counter_resync`; accepts `set_client`/`append_client`/`delete_client`, `ack_preload`, `request_resync`.
- **Profile Studio `/link`** authenticated WebSocket carrying tagged envelopes (`Hello`, `HelloOK`, `ProfileApply`, `ProfileApplied`, `ProfileError`, `GatherStart`, `GatherSession`, `CameraConfirm`, `CameraSetYaw`, `EngineCaps`, `StudioClosing`, `StudioCloseAck`).
- **MCP** opt-in `NECTARPILOT_MCP=1` streamable HTTP JSON-RPC at `127.0.0.1:38472/mcp` with `initialize`, `tools/list`, `tools/call` (`np_get_state`, `np_set_path`, `np_reset_paths`, `np_validate_config`, `np_plan_planters`, `np_run_simulation`, `np_list_patterns`).
- **Relay transports**:
  - `InternalRelay` — zero-network in-process bus.
  - `LocalRelayServer`/`LocalRelayClient` — loopback-by-default TCP (`127.0.0.1:39123`) with mandatory ChaCha20-Poly1305 AEAD framing (HKDF-SHA256 directional keys, authenticated nonce handshake, monotonic sequence anti-replay). Non-loopback bind refused unless `allow_lan: true`.
  - `SelfHostedRelayServer`/`SelfHostedRelayClient` — embeddable Axum REST + `/ws/relay` server; plaintext `ws://` refused for non-loopback hosts.

## Security boundaries

- **Dry-run is a backend choice, not a UI flag.** Live runs require an explicit `LiveInputUnlock` plus a shared kill-switch flag re-checked before every action; dry-run mode refuses non-dry-run backends.
- **Config forbids unsafe combinations** (LAN bind without `allow_lan`, remote control without session approval, telemetry sub-switches without master consent, plain `http://` webhooks/links, remote non-loopback binds).
- **Relay hub rejects** non-allowlisted commands (e.g. `shell`), wrong join codes, banned/duplicate identities, unknown targets, spoofed senders, and unsupported protocol versions.
- **Lua sandbox** strips `os`, `io`, `package`, `debug`, `dofile`, `loadfile`, `load`, `collectgarbage`, `string.dump`; static admission checks plus runtime instruction/step/sleep/wall-clock/recursion/memory budgets run outside the script.
- **IPC/MCP** bind loopback only, require a 256-bit bearer token, reject disallowed `Host`/`Origin` with `403`, attach strict CSP to static UI responses, and block path traversal.
- **Remote control** is disabled by default; enabling still requires per-session approval; `view` cannot mutate; `control` cannot touch `remote.*`, `safety.*`, `relay.allow_lan`, or secret paths; every event is appended to a redacted audit log.
- **Model registry** validates SPDX allowlist, `.onnx`/`.safetensors` extension only, relative safe paths (no traversal/symlink escape), size, and SHA-256 before any file is read.
- **Persistence** writes atomically and quarantines corrupt files to `<name>.corrupt-<unix_ts>`.
- **Clean-room automation**: `scripts/clean_room_audit.py` scans all text files for proprietary identifiers, fails on opaque `.bin` blobs, and blocks external CDN/http asset links in the UI.

## Extension points

1. **New detector:** implement `nectarpilot_vision::Detector` and return `Vec<Detection>`, or add a calibrated class/template to `CalibratedCvDetector`.
2. **New capture/input backend:** implement `CaptureBackend`/`InputBackend` in `nectarpilot-platform`; live input must require `LiveInputUnlock` and honour the kill switch.
3. **New movement profile:** add YAML/JSON under `config/profiles/` matching `AiMovementProfile`; `validate_profile` and content hashing gate it.
4. **New pattern step/API:** extend `FlatStep` + YAML plan validation + Lua sandbox API; keep all budgets mandatory.
5. **New RPC/MCP tool:** add to `nectarpilot-ipc` with namespace allowlisting, remote read-only classification, and security tests in `crates/nectarpilot-e2e/tests/e2e_security.rs`.
