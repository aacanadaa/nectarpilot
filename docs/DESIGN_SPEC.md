# NectarPilot — Design Specification

**Version:** 1.0 (Wave 4 workspace) · **Status:** implemented living document · **License:** MIT

## 1. Purpose

NectarPilot is an open-source, local-first macro for **Bee Swarm Simulator** on Roblox. It observes the game window through ordinary screen capture, extracts meaningful game state with computer vision/OCR, decides what to do using transparent rules and schedulers, and acts through OS-level mouse/keyboard input (or dry-run recording).

The goal is to make the full feature set — gathering, planters, quests, collection, multi-account coordination, scripting, remote visibility, and a desktop UI — **free, auditable, and community-owned**. There is no paid tier, license server, obfuscated core, or mandatory cloud dependency.

## 2. Goals and non-goals

### Goals

1. **All features free and open source** (MIT) with no accounts, subscriptions, or paywalled modules.
2. **Local-first and privacy-preserving**: no telemetry, crash upload, or cloud dependency by default.
3. **Safe defaults**: dry-run mode, loopback-only services, explicit opt-in for LAN/remote, input budgets, kill switch.
4. **Explainable automation**: user-editable profiles, transparent scoring, testable schedulers.
5. **Cross-platform architecture**: native Windows 10/11 backends implemented; macOS 12+ and Linux (X11 + Wayland/Sober) behind documented trait stubs.
6. **Extensible**: stable Rust traits, declarative pattern plans, sandboxed Lua 5.4, optional ONNX adapters, and a model registry.
7. **Community-verifiable**: deterministic unit/integration/E2E/security tests, clean-room audit script, link checks, and CI.

### Non-goals

- No license/DRM bypass, cracked Premium tiers, or reuse of proprietary code/assets/models.
- No Roblox injection, memory reading, game-file patching, anti-cheat evasion, or stealth mechanisms.
- No cloud-hosted macro execution, account trading, or sale of user data.
- No guarantee of ban avoidance; automation happens at the user's own risk.
- Not a general-purpose RAT or remote administration tool. Remote control is optional, local/self-hosted, and approval-gated.

## 3. Design principles

| Principle | Implication |
| --- | --- |
| Local-first | Core loop runs without Internet; optional collaboration uses user-controlled endpoints. |
| Secure defaults | Off unless explicitly enabled: remote control, LAN relay, telemetry, crash upload, webhooks. |
| Least privilege | Loopback binds by default; OS permissions requested only when needed; no admin elevation. |
| Explainability | Every automated decision shows its inputs, score components, and chosen action. |
| Dry-run first | New users and CI start in dry-run: capture/detection may read test frames, but inputs are recorded, not sent. |
| Data as configuration | Profiles, weights, schedules, and patterns are files users can inspect and version. |
| Testability | Pure decision logic in `core`; OS/network edges behind traits with deterministic mocks. |
| Clean-room | Only original code and properly licensed third-party dependencies/models with provenance. |

## 4. Safety, legal, and clean-room boundary

NectarPilot is an independent project. It is not affiliated with Roblox Corporation, Bee Swarm Simulator, or any macro vendor.

- **No copied proprietary material.** Contributors must not paste code, assets, models, keys, or configs from other macros or from decompiled/extracted software. See [`CLEAN_ROOM_POLICY.md`](CLEAN_ROOM_POLICY.md).
- **Automated audit.** `scripts/clean_room_audit.py` scans repository text for prohibited proprietary identifiers, fails on opaque `.bin` blobs, and forbids external CDN/http asset links in the UI; it has zero allowlist exceptions.
- **No anti-cheat evasion or injection.** Capture uses public OS screen-capture APIs; input uses public OS input APIs. No process memory access, DLL injection, hooks into Roblox, or game-file edits.
- **Respect platform terms.** Users are responsible for Roblox/game terms and local law. Automation may lead to account penalties. See [`SAFETY_AND_ETHICS.md`](SAFETY_AND_ETHICS.md).
- **No hidden data flows.** All network activity is visible in config, off by default, and documented.

## 5. Target users and core journeys

1. **New user:** installs app → sees dry-run defaults → calibrates capture region (`calibrate --mock` / Windows locator) → runs a synthetic/dry-run gather preview → enables live input explicitly with `LiveInputUnlock`.
2. **Everyday user:** picks a movement profile and field → starts gather → monitors status/dashboard → pauses or stops with the `F8` kill switch.
3. **Planner user:** configures planter tracks, nectar targets, and loot windows → previews timeline → starts schedule.
4. **Multi-account user:** optionally starts an authenticated loopback relay → approves alts → assigns roles → coordinates field redirects via RBC/TADSync.
5. **Tinkerer:** imports a movement profile or declarative/Lua pattern; runs sandboxed Lua patterns; inspects scoring breakdowns and Test Bench recordings.
6. **Remote viewer (optional):** explicitly enables remote control → approves each session on the host → grants `view` or `control` capability; every action is audited.

## 6. System architecture

```mermaid
flowchart LR
  subgraph OS["OS / Game"]
    G["Roblox / Sober window"]
    OSAPI["Screen capture + input APIs"]
  end

  subgraph App["NectarPilot desktop app (Tauri v2 shell + React 19 UI)"]
    UI["React 19 multi-window SPA (ui/dist)"]
    IPC["Loopback IPC / WS / Studio link / MCP"]
    CFG["Config, profiles, presets, patterns (YAML/JSON/Lua)"]
    CAP["CaptureBackend trait"]
    VIS["Detector + ONNX + OCR + trackers + analyzers"]
    CORE["Decision core: profiles, curves, scorer, watchdogs"]
    MOD["Automation modules: gather, planters, quests, collect, hops, RBC, TADSync, boosts"]
    PAT["Pattern engine: YAML plans + sandboxed Lua 5.4"]
    INP["InputBackend trait + DryRunInput / WindowsInputBackend"]
    RELAY["Relay: internal / AEAD TCP / self-hosted HTTP+WS"]
    REMOTE["Approval-gated remote view/control + audit"]
    DIAG["Local diagnostics & logs (redacted, no upload)"]
  end

  G --> OSAPI --> CAP --> VIS --> CORE --> MOD --> INP --> OSAPI --> G
  CFG --> CORE
  CFG --> MOD
  PAT --> MOD
  UI <--> IPC <--> CORE
  UI <--> IPC <--> CFG
  IPC <--> MOD
  MOD <--> RELAY
  IPC <--> RELAY
  IPC <--> REMOTE
  CORE --> DIAG
```

### Data flow (gather loop)

1. `CaptureBackend::capture()` returns an RGB frame (`StaticCapture` in dry-run/CI, native Windows capture live).
2. `Detector::detect()` and `OcrEngine::read_text()` produce typed observations (class, confidence, bbox, centroid, text).
3. Temporal smoothing (`IoUTracker`/`TemporalSmoother`) and analyzers build the world snapshot (field, tokens, buffs, UI state, backpack estimate).
4. `AiScorer` ranks target candidates using a movement profile + buff multipliers + gates + distance penalty + urgency curve.
5. `GatherController` chooses an action: move to token, return to sprinkler, idle-square patrol, convert backpack, execute profile pattern rule, or fall back to a bundled Lua pattern when vision is unavailable.
6. `AutomationEngine` executes the decision in dry-run (`DryRunInput` records) or live (`WindowsInputBackend` gated by `LiveInputUnlock` + kill switch + action budget).
7. Watchdogs (`StallDetector`, `CaptureWatchdog`, `ConsecutiveErrorGuard`, `LaunchDeadlockWatchdog`) and the kill switch halt/recover safely; recordings are saved as JSONL and state is synced to `PathStore`/`/ws/state`.

## 7. Subsystem specifications (as implemented)

### 7.1 Capture and input (`nectarpilot-platform`)

**Traits:** `CaptureBackend { name, capture }`, `InputBackend { name, move_to, click, key_down, key_up }`, plus `WindowLocator`, `GlobalHotkeyGuard`, `CredentialStore`, `ProcessLauncher`.

**Backends:**

| Platform | Capture | Input | Notes |
| --- | --- | --- | --- |
| Mock | `StaticCapture` (`demo()` synthetic frame) | `DryRunInput` action log | Safe default for CI/dry-run |
| Windows | `WindowsCaptureBackend` (GDI BitBlt/PrintWindow + DXGI duplication probe, `CaptureModeSelector` demotion) | `WindowsInputBackend` (`SendInput`, absolute/relative move, clicks, key down/up) | Live input requires `LiveInputUnlock` + shared kill switch re-checked per action; `WindowsHotkeyGuard` (`F1/F2/F3/F8`); `WindowsCredentialStore` (Credential Manager); `WindowsWindowLocator`/`WindowsProcessLauncher` |
| macOS | `MacOsCaptureBackend` stub returning guidance | `MacOsInputBackend` (kill switch honoured; otherwise guidance) | ScreenCaptureKit/CGEvent plan documented |
| Linux | `LinuxCaptureBackend` stub returning guidance | `LinuxInputBackend` (kill switch honoured; otherwise guidance) | PipeWire/X11 + libei/uinput plan documented |

**Safety:** `LiveInputUnlock::acknowledge_live_input()` is required to construct native input backends; kill switch takes precedence over every action; `CaptureMode` fallback chain is `Auto -> WGC -> DXGI -> PrintWindow`.

### 7.2 Vision and OCR (`nectarpilot-vision`)

`ColorBlobDetector` baseline, `CalibratedCvDetector` (HSV/RGB + morphology + NCC templates), `OnnxDetector`/`OnnxOcrEngine` with provider fallback and crash guard, YOLO/CenterNet/heatmap/tile decoders, `IoUTracker`/`TemporalSmoother`, `GlyphOcrEngine` pure-Rust OCR + `CachedOcrEngine` + `WinOcrEngine`, `BackpackAnalyzer`/`QuestScrollAnalyzer`/`InventoryGridAnalyzer`/`MemoryMatchGridAnalyzer`, synthetic fixtures, and `ModelRegistry` (permissive license allowlist, `.onnx`/`.safetensors` only, safe paths, SHA-256 verification). Detail: [`VISION_AND_OCR.md`](VISION_AND_OCR.md).

### 7.3 Decision core (`nectarpilot-core`)

- **Movement profiles:** 5 built-ins (`blue`, `blue_eco`, `red`, `mixed`, `all_hives`) with token weights, buff curves, collection gates, action rules, weighted picker tuning, idle-square patrol, drift compensation, sprinkler and conversion thresholds. Validated by `validate_profile`, identified by `profile_content_hash`.
- **Scoring:** `AiScorer` evaluates class weights, class multipliers, active buffs, confidence, distance penalty, urgency, gates, cluster counts, and profile action rules; `RichScoreBreakdown` explains every component.
- **Token taxonomy:** 67 `TokenClass` variants with metadata (`default_token_registry`).
- **State store:** `PathStore` with dot/bracket paths (`settings`, `state`, `accounts`, `planters`, `statistics`, `analytics`, `pathtest`), wildcard subscriptions, snapshot/rollback, and `PathOp` serialization for `/ws/state`.
- **Persistence:** atomic writes (temp + `sync_all` + rename), corrupt YAML/JSON quarantine (`*.corrupt-<ts>`), config dir under `%APPDATA%\NectarPilot`.
- **Presets and redaction:** `PresetLibrary` CRUD, `export_sanitized_preset`, `import_preset_yaml`, `redact_secrets`, `redact_string_secrets` (Discord webhooks, bearer tokens, private server links, `.ROBLOSECURITY`).
- **Watchdogs:** `StallDetector`, `CaptureWatchdog`, `LaunchDeadlockWatchdog` (30 min default), `ConsecutiveErrorGuard`, `ActionRateBudget` (sliding 60s window).
- **Planters solver:** 5 nectar types, `PlanterStudioConfig`, `PlanterSolver::solve` producing plant/harvest/loot schedules, projections, and usage summaries.
- **Statistics/accounts:** session/hourly/history stats, bug/hop/planter counters, account database, server records, preset bindings.

### 7.4 Automation modules (`nectarpilot-engine`)

| Module | Responsibility | Inputs | Outputs / safety |
| --- | --- | --- | --- |
| `AutomationEngine` | Master state machine (`Idle -> Starting -> Capturing -> Gathering/Paused/Recovering/Stopped`), tick loop, hotkey polling, budgets, kill switch, store sync, snapshot | Capture, input, detector, config, store | `TickOutcome`, `RunSummary`, `EngineSnapshot`, events/logs |
| `GatherController` | Token target selection, sprinkler returns, idle-square patrol, backpack/balloon conversion, drift compensation, profile reload, Lua pattern fallback | Detections, vision flag, profile, field, buffs | `GatherDecision`, recording ticks |
| `FieldRouter` | Graph routing between `hive`, `cannon`, and 17 fields (walk/cannon segments, steps) | from/to nodes | `RouteSegment`, `FlatStep`, path test evaluation |
| `PlanterExecutor` | Schedule preview, action queue, plant/harvest lifecycle, nacre gain tracking, failure backoff, inventory reconciliation, missing-planter search, optional local PPM screenshots | `PlanterStudioConfig`, runtime state | `PlanterExecuted`, runtime state, events |
| `QuestController` | Fuzzy quest title/objective OCR parsing, scroll calibration/thumb tracking, priority queue, skip lists, gumdrop gate, turn-in flow | OCR lines, scroll thumb y | `QuestAction` queue |
| `InventoryScannerState` | Scroll-to-top, sticky detection, confidence filter, truncation, snapshot + deltas | Thumb positions, `RawItemCount` rows | `InventorySnapshot`, `ItemDelta` |
| `CollectScheduler` | Dispensers (12), bugs (6), bosses (2), canonical priority, cooldowns/respawns, failure backoff | `CollectConfig`, current field, time | `CollectAction` |
| `MemoryMatchSolver` | Board tiers (Basic/Extreme/Winter/Mega), card memory, loot priority/disabled lists, retries/cooldown, stuck detection, last-turn high-priority gamble | Tile observations | `MemoryMatchMove` |
| `ServerHopController` | Join policies, rate limits, failure taxonomy (12 failures), capped exponential backoff, target verification | `ServerHopConfig` | `ServerHopDecision` |
| `VicHopController` | Search rotation, local/remote detection, battle lifecycle, join timeouts, hive claim, limits | `VicHopConfig` | `VicHopAction` |
| `MondoHopController` | Minute-of-hour spawn window, join/wait/detect/kill/loot/finish, loot priority filter | `MondoHopConfig`, timestamps | `MondoHopAction` |
| `RbcController` | Main/FuzzyAlt roles, field rotation modes, round lifecycle, alt slot assignment/strength, reconnect recovery | `RbcConfig` | `RbcAction` |
| `TadSyncController` | Main → Alt boost redirect broadcast, alt application, AFB conflict suppression, glitter extension windows | `TadSyncConfig`, timestamps | `TadSyncDecision`, `TadSyncBroadcast`, `GlitterAction` |
| `AutoFieldBoostController` | Booster → dice → glitter priority, limits, rate limit, failure rollback | Inventory, timestamp | `AutoBoostAction` |
| `HotbarScheduler` | 7 hotbar slots, per-slot interval/cooldown, manual trigger | Bindings, timestamp | `HotbarAction` |
| `AutoJellyController` | Bee type/mutation criteria, gifted/mythic stops, hard safety cap (`max_jellies`) | Roll observations | `AutoJellyAction` |
| `SessionTracker` + `ReportPreview` + `WebhookConfig` | Session counters, hourly preview, themed report text/embed, secret redaction, disabled-by-default HTTPS Discord webhooks with recording transport | Session events, theme | `SessionStats`, `ReportPreview`, `WebhookDelivery` |

Every module runs in dry-run preview, exposes structured state/events, honours global safety budgets, and is covered by unit + E2E tests.

### 7.5 Pattern engine (`nectarpilot-script`)

- **YAML plans:** `PatternPlan` with `move_to`, `walk_to`, `key`, `sleep`, `set_yaw`, `jump`, `repeat`, `status`; limits enforce `max_steps`, `max_repeat`, `max_sleep_ms`, and `max_depth`, expanding repeats into a bounded `Vec<FlatStep>`.
- **Lua 5.4 sandbox:** `LuaSandbox::compile_and_expand` (mlua vendored, `StdLib::NONE` + explicit safe libs). Static token scan rejects dangerous identifiers before state creation; runtime hook budgets enforce instructions, steps, sleep, wall-clock, recursion, and memory; emitted steps are revalidated in Rust. `pcall` cannot swallow budget aborts. Built-in clean-room patterns are embedded and loaded via `PatternLibrary` with `notify` hot reload.
- **Test Bench:** `GatherRecording` JSONL round-trip + indexed step replay; `PathTestSuite` YAML/JSON route test suite evaluation.

### 7.6 Configuration, presets, and state

See [`CONFIGURATION.md`](CONFIGURATION.md). Strict YAML (`schema_version: 1`, `deny_unknown_fields`), validation rejects unsafe combinations (LAN bind without opt-in, remote enabled without approval, telemetry sub-switches without master, plain http URLs, remote non-loopback binds). Writes are atomic with corrupt-file quarantine. Secrets go to the OS credential vault (Windows Credential Manager), never plaintext files.

### 7.7 Relay and optional remote control (`nectarpilot-relay`, `nectarpilot-ipc::remote`)

- **Policy engine:** `LocalRelayHub` with join policies (`open`, `approval` default, `trusted_only`), roles (`main`, `search`, `fuzzy`, `passive`, `tad`, `alt`, `rotator`, `catcher`), allowlisted commands (`start`, `pause`, `resume`, `stop`, `status`, `harvest`, `profile`), max members, duplicate identity seat takeover, bans/trust, join-code rotation, protocol version check, spoofed-sender rejection.
- **Transports:** `InternalRelay` in-process bus; `LocalRelayServer`/`LocalRelayClient` loopback-default TCP (`127.0.0.1:39123`) with mandatory HKDF-SHA256 + ChaCha20-Poly1305 AEAD framing, authenticated nonce handshake, monotonic sequence anti-replay; optional mDNS only for explicit LAN binds; `SelfHostedRelayServer`/`SelfHostedRelayClient` embeddable Axum REST + `/ws/relay` with host token, join codes, approval, bans, code rotation, and non-loopback `ws://` refusal.
- **Remote view/control:** `RemoteManager` disabled by default (`remote.enabled: false`), explicit per-session approval, `view` read-only, `control` blocks `remote.*`, `safety.*`, `relay.allow_lan`, secret paths, and `ResetSettings`; append-only audit log (in-memory + optional JSONL file) with secret redaction on every event.

### 7.8 Local UI, IPC, and desktop shell

- **Desktop shell:** `nectarpilot-desktop` (Tauri v2 entrypoint) loads the built `ui/dist` and connects to the local IPC server.
- **IPC server:** loopback-only `127.0.0.1:<port>` (default `39124`), refuses non-loopback binds, requires a 256-bit bearer token (`Authorization: Bearer`, `?token=` or `Sec-WebSocket-Protocol: bearer.<token>`), validates `Host`/`Origin` (loopback + Tauri origins allowed, others `403`), serves static UI with strict `Content-Security-Policy` and blocks path traversal.
- **RPC:** `POST /api/rpc` across 10 namespaces (`Control`, `Field`, `Preset`, `Planter`, `ProfileStudio`, `System`, `Theme`, `Dashboard`, `Relay`, `Statistics`).
- **Reactive sync:** `/ws/state` preload/snapshot/change events, client mutations, resync, engine state, remote session, and redacted logs.
- **Profile Studio link:** `/link` authenticated WebSocket envelopes for live profile apply, gather sessions, camera confirm/yaw, engine caps, and close handshake.
- **MCP:** opt-in `NECTARPILOT_MCP=1` server on `127.0.0.1:38472/mcp` with bearer auth, loopback-only bind, `initialize`/`tools/list`/`tools/call` and 7 tools (`np_get_state`, `np_set_path`, `np_reset_paths`, `np_validate_config`, `np_plan_planters`, `np_run_simulation`, `np_list_patterns`); protected paths blocked and rollback supported.
- **React UI:** React 19 + TypeScript + Vite multi-window SPA (main window with 6 tabs, `?window=dashboard|relay|studio`), zero external CDN assets, strict CSP-compatible build; static dependency-free dashboard preview in `ui/dashboard/`.
- **Accessibility:** semantic HTML, keyboard focus states, contrast, reduced-motion support.

### 7.9 Diagnostics and recovery

- Structured logs local-only, bounded ring buffers, rotated with size caps; secrets redacted.
- `nectarpilot diagnostics --out <path>` writes a local redacted diagnostic bundle with zero network uploads.
- Stall/error watchdogs trigger capture-mode demotion, recovery, or stop.
- No hidden crash uploader, no automatic screenshot/video upload; planter miss screenshots are local-only and opt-in.

## 8. Configuration model

All sections are documented in [`CONFIGURATION.md`](CONFIGURATION.md) and demonstrated in [`config/default.yaml`](../config/default.yaml): `capture`, `vision`, `gather`, `planters`, `quests`, `relay`, `remote`, `telemetry`, `safety`, `graphics`, `hotkeys`, `appearance`, `dispensers`, `kill`, `buffs`, `tools`, `join`, `discord`, `diagnostics`, `presets`.

## 9. Security, privacy, and threat model

| Threat | Mitigation (implemented) |
| --- | --- |
| Unauthorized local control | Loopback-only IPC/MCP (non-loopback refused), 256-bit bearer token on every protected endpoint, strict `Host`/`Origin` checks (`403`), static CSP, path-traversal blocking. |
| LAN eavesdropping / spoofing | LAN opt-in only; mandatory ChaCha20-Poly1305 AEAD framing with HKDF-SHA256 keys, authenticated nonce handshake, anti-replay sequence numbers; non-loopback plaintext `ws://` refused. |
| Untrusted script | Lua sandbox with static admission checks + stripped libraries + instruction/step/sleep/wall-clock/recursion/memory budgets; `pcall` cannot swallow budget aborts; output steps revalidated. |
| Malicious/fake model | SPDX permissive allowlist, `.onnx`/`.safetensors` only (no `.bin`/`.pickle`), safe relative paths (no traversal/symlink escape), SHA-256 + size verification before load. |
| Supply chain / clean-room | Lockfile committed, clean-room audit script (`scripts/clean_room_audit.py`), link checker, CI tests/clippy/typecheck/build, signed release/SBOM process documented in [`RELEASE.md`](RELEASE.md). |
| Data leakage | No telemetry by default; local logs; redaction of webhooks/bearer tokens/private server links/cookies across presets, reports, diagnostics, audit logs, and remote guest strings. |
| Remote abuse | Disabled by default, per-session approval, `view`/`control` scopes, protected-path blocks, append-only audit log, health/doctor read-only. |
| Webview injection | Tauri v2 shell + strict CSP `default-src 'self'`, no remote content, loopback-only IPC, path-traversal-safe static serving. |
| Destructive persistence errors | Atomic temp+sync+rename writes; corrupt files quarantined with timestamp suffix. |
| Unintended live input | Dry-run backend default; `LiveInputUnlock` required for live backends; kill switch re-checked before every input event; dry-run refuses non-dry-run backends. |

Non-goal: resisting a user with full admin/debugger access to their own machine; NectarPilot does not use DRM, obfuscation, kernel drivers, or anti-tamper tricks.

## 10. Performance and reliability targets

- Capture pipeline: 10–30 FPS window capture on typical hardware; detection 5–15 FPS CPU baseline or 30+ FPS with GPU adapter.
- Input latency: decision → input intent under 50 ms on a local machine (excluding deliberate sleeps).
- Memory: under 500 MB resident for single account without large models; idle CPU under 5%.
- No unbounded queues: drop stale frames; action budgets cap event rates; log/event buffers are bounded.
- Recovery: capture stalls trigger mode demotion/recovery; repeated errors stop automation safely.

## 11. Roadmap and acceptance criteria

### M0–M2 — Scaffold, Windows MVP, vision/OCR/scripting/desktop (done)

- [x] Rust workspace compiles and tests pass offline.
- [x] Config schema/validation + safe defaults; invalid unsafe combos rejected.
- [x] Explainable scorer, planter scheduler, stall detector, color-blob detector, dry-run input, pattern validator, in-memory relay hub.
- [x] CLI commands + static dashboard preview + CI + docs/design spec.
- [x] Native Windows capture/input/hotkeys/vault + kill switch + atomic state/quarantine.
- [x] ONNX detector/OCR adapters + model registry + calibrated CV + tracker + analyzers + pure-Rust OCR.
- [x] Sandboxed Lua 5.4 patterns + built-in clean-room patterns + recordings/path tests.
- [x] Loopback IPC/WS/Studio link/MCP + React 19 UI + Tauri v2 desktop shell entrypoint.

### M3–M4 — Feature modules, relay, remote control (done)

- [x] Gather, planters, quests, inventory, collect, memory match, hops (server/Vic/Mondo), RBC, TADSync, boosts/hotbar/jelly, session tracking/reporting.
- [x] Authenticated encrypted relay transport (internal / AEAD TCP / self-hosted HTTP+WS) + approval-gated remote view/control + audit log.
- [x] E2E automation and security regression suites in `crates/nectarpilot-e2e`.

### M5 — 1.0 release (remaining)

- [ ] Signed Windows/macOS/Linux builds, checksums, SBOM, reproducible build guide.
- [ ] Native macOS/Linux capture/input backends (stubs currently provide guidance).
- [ ] Performance/soak testing, `cargo deny`/audit, fuzzing, accessibility/localization pass.
- [ ] Stable config schema migration policy and model/plugin registry UI.

## 12. Testing strategy

- **Unit tests:** scoring, config validation, scheduler, detectors on synthetic frames, pattern expansion/limits/Lua sandbox escapes, relay policies/crypto, IPC auth/remote/Studio link, UI components.
- **Integration tests:** CLI doctor/validate/simulate/relay/run/replay; golden config validation; deterministic synthetic scenes; IPC server/MCP/RPC.
- **E2E automation suite (`crates/nectarpilot-e2e/tests/e2e_automation.rs`):** full `core -> vision -> platform -> script -> engine -> relay -> ipc` pipeline, 12-tick dry-run gather with JSONL recording replay, all 5 built-in profiles + live reload, idle patrol, Lua fallback, field router, planters, quests/inventory/collect, memory match (incl. last-turn gamble), hops, RBC/TADSync AFB suppression, boosts/hotbar/jelly, redacted session report, and IPC `Control.Start/Status/KillSwitch/ResetKillSwitch/Stop` with `/ws/state` sync.
- **Security regression suite (`crates/nectarpilot-e2e/tests/e2e_security.rs`):** Lua sandbox rejection/budgets; relay bind refusal, wrong pairing code, tampered ciphertext, replayed sequence, disallowed `shell`, banned identity, non-loopback `ws://`; remote control defaults/approval/scopes/protected paths/redacted audit; IPC/MCP non-loopback refusal, 401 auth on `/api/rpc`/`/ws/state`/`/link`/`/mcp`, 403 origin, CSP, traversal, MCP tool flow + rollback; config validation, quarantine, preset/free-form secret redaction, webhook defaults/http rejection; kill-switch enforcement + `DryRunInput`; model registry license/extension/hash/traversal gates.
- **Audits in CI:** `python scripts/clean_room_audit.py`, `python scripts/check_links.py`.
- **No game assets in CI:** all tests use generated frames and text fixtures.

## 13. Risks and mitigations

| Risk | Impact | Mitigation |
| --- | --- | --- |
| Game UI/version changes break detection | High | Calibrated CV fallback, synthetic tests, adapters, confidence/watchdogs, model registry |
| Roblox ToS enforcement / bans | High | Explicit user warning; no evasion; conservative defaults; community discussion |
| Platform API fragmentation (macOS permissions, Wayland) | Medium | Trait boundaries, documented stubs, graceful fallback errors |
| Model licensing (e.g., AGPL detectors) | Medium | License gate in model registry; prefer permissive models or original training |
| Remote/relay security flaws | High | Disabled by default, approval gates, AEAD transport, audit logs, security regression suite |
| Scam/fork misuse of project name | Medium | Clear disclaimer, official repo list, reproducible signed releases |

## 14. Governance and licensing

- **License:** MIT for code and docs unless noted. Model/dataset directories carry their own LICENSE/MODEL_CARD.
- **Contributions:** maintainers review for clean-room provenance; automated audit script enforces no proprietary identifiers/blobs.
- **Decision making:** public issues/PRs; design changes via `docs/` proposals; security issues via [`SECURITY.md`](../SECURITY.md).
- **No monetization/paywalls:** the project must not add paid feature gates, license servers, or closed-source modules.

## 15. Open questions for the community

1. Native macOS and Linux capture/input backend priority and release timing.
2. Detector dataset/model strategy: original labeled dataset + permissive ONNX models vs long-term calibrated CV.
3. How much of the automation language should be Lua vs declarative YAML?
4. Which self-hosted relay transport extensions (WebRTC? QUIC?) are worth adding?
5. Accessibility and localization priorities for the 1.0 release.
