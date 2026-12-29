# NectarPilot — Design Specification

**Version:** 0.1 (M0 draft) · **Status:** living document · **License:** MIT

## 1. Purpose

NectarPilot is an open-source, local-first macro for **Bee Swarm Simulator** on Roblox. It observes the game window through ordinary screen capture, extracts meaningful game state with computer vision/OCR, decides what to do using transparent rules and schedulers, and acts through OS-level mouse/keyboard input.

The goal is to make the full feature set — gathering, planters, quests, collection, multi-account coordination, scripting, and remote visibility — **free, auditable, and community-owned**. There is no paid tier, license server, obfuscated core, or mandatory cloud dependency.

## 2. Goals and non-goals

### Goals

1. **All features free and open source** (MIT) with no accounts, subscriptions, or paywalled modules.
2. **Local-first and privacy-preserving**: no telemetry, crash upload, or cloud dependency by default.
3. **Safe defaults**: dry-run mode, loopback-only services, explicit opt-in for LAN/remote, input budgets, kill switch.
4. **Explainable automation**: user-editable profiles, transparent scoring, testable schedulers.
5. **Cross-platform**: Windows 10/11, macOS 12+, and Linux (X11 + Wayland/Sober) behind clean platform abstractions.
6. **Extensible**: stable Rust traits, declarative pattern plans, optional sandboxed Lua, and a model adapter interface.
7. **Community-verifiable**: deterministic tests, documented provenance, reproducible builds, and CI.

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
| Explainability | Every automated decision can show its inputs, score components, and chosen action. |
| Dry-run first | New users and CI start in dry-run: capture/detection may read test frames, but inputs are recorded, not sent. |
| Data as configuration | Profiles, weights, schedules, and patterns are files users can inspect and version. |
| Testability | Pure decision logic in `core`; OS/network edges behind traits with deterministic mocks. |
| Clean-room | Only original code and properly licensed third-party dependencies/models with provenance. |

## 4. Safety, legal, and clean-room boundary

NectarPilot is an independent project. It is not affiliated with Roblox Corporation, Bee Swarm Simulator, or any macro vendor.

- **No copied proprietary material.** Contributors must not paste code, assets, models, keys, or configs from other macros or from decompiled/extracted software. See [`CLEAN_ROOM_POLICY.md`](CLEAN_ROOM_POLICY.md).
- **No anti-cheat evasion or injection.** Capture uses public OS screen-capture APIs; input uses public OS input APIs. No process memory access, DLL injection, hooks into Roblox, or game-file edits.
- **Respect platform terms.** Users are responsible for Roblox/game terms and local law. Automation may lead to account penalties. See [`SAFETY_AND_ETHICS.md`](SAFETY_AND_ETHICS.md).
- **No hidden data flows.** All network activity must be visible in config, off by default, and documented.

## 5. Target users and core journeys

1. **New user:** installs app → sees dry-run defaults → calibrates capture region → runs a synthetic/dry-run gather preview → enables live input explicitly.
2. **Everyday user:** picks a movement profile and field → starts gather → monitors status/dashboard → pauses with kill switch.
3. **Planner user:** configures planter tracks, nectar targets, and loot windows → previews timeline → starts schedule.
4. **Multi-account user:** optionally starts an authenticated local relay (loopback default) → approves alts → assigns roles → coordinates field redirects.
5. **Tinkerer:** imports a movement profile or declarative pattern; optionally runs sandboxed Lua (M2); inspects scoring breakdown.
6. **Remote viewer (optional):** explicitly enables remote control → approves each session on the host → grants `view` or `control` capability.

## 6. System architecture

```mermaid
flowchart LR
  subgraph OS["OS / Game"]
    G["Roblox / Sober window"]
    OSAPI["Screen capture + input APIs"]
  end

  subgraph App["NectarPilot desktop app"]
    UI["Local UI / static dashboard (M1+ Tauri shell)"]
    CFG["Config & profile store (YAML)"]
    CAP["CaptureBackend trait"]
    VIS["Detector + OCR traits"]
    WORLD["World model / temporal state"]
    CORE["Decision core: scorer, profiles, watchdog"]
    MOD["Automation modules: gather, planters, quests, ..."]
    PAT["Pattern engine: declarative plans (M0) + sandboxed Lua (M2)"]
    INP["InputBackend trait + dry-run recorder"]
    RELAY["Relay hub / optional self-hosted transport"]
    REMOTE["Optional approval-gated remote view/control"]
    DIAG["Local diagnostics & logs (no upload by default)"]
  end

  G --> OSAPI --> CAP --> VIS --> WORLD --> CORE --> MOD --> INP --> OSAPI --> G
  CFG --> CORE
  CFG --> MOD
  PAT --> MOD
  UI <--> CORE
  UI <--> CFG
  MOD <--> RELAY
  UI <--> RELAY
  REMOTE <--> RELAY
  CORE --> DIAG
```

### Data flow (gather loop)

1. `CaptureBackend::capture()` returns an RGB frame.
2. `Detector::detect()` and `OcrEngine::read()` produce typed observations (class, confidence, bbox, centroid, text).
3. Temporal smoothing builds a short-lived world snapshot (field, tokens, buffs, UI state, backpack estimate).
4. `PriorityScorer` ranks target candidates using a movement profile + buff multipliers − distance penalty + urgency.
5. Movement/action planner converts the chosen target into input intents (move, click, key, pattern steps).
6. `InputBackend` executes intents live, or `DryRunInput` records them in dry-run.
7. `StallDetector` and budgets monitor progress/error rates; the kill switch halts immediately.

## 7. Subsystem specifications

### 7.1 Capture and input (`nectarpilot-platform`)

**Traits**

```rust
pub trait CaptureBackend {
    fn name(&self) -> &'static str;
    fn capture(&mut self) -> Result<RgbFrame, PlatformError>;
}

pub trait InputBackend {
    fn name(&self) -> &'static str;
    fn move_to(&mut self, x: f32, y: f32) -> Result<(), PlatformError>;
    fn click(&mut self, button: MouseButton) -> Result<(), PlatformError>;
    fn key_down(&mut self, key: &str) -> Result<(), PlatformError>;
    fn key_up(&mut self, key: &str) -> Result<(), PlatformError>;
}
```

**M0:** only `StaticCapture` (fixed/synthetic frames) and `DryRunInput` (action log) exist. This is intentional: CI and new users cannot accidentally inject input.

**M1 native targets**

| Platform | Capture | Input | Notes |
| --- | --- | --- | --- |
| Windows 10/11 | Windows Graphics Capture or DXGI desktop/window duplication; `PrintWindow` only as explicit fallback | `SendInput` (absolute/relative moves, key down/up, clicks); optional scan-code mode | No process injection; asInvoker; DPI-aware; capture region calibration UI |
| macOS 12+ | ScreenCaptureKit (permission-gated) | `CGEvent` keyboard/mouse events | Accessibility + Screen Recording permissions requested lazily with explanation; no private APIs |
| Linux | PipeWire portal / X11 XShm/XComposite | `libei`/portal or `uinput` (when granted) / XTest | X11 first, Wayland via portal/libei; Sober window targeting; Flatpak-optional later |

**Requirements:** configurable FPS (capture vs detection), frame timestamps, backpressure (drop stale frames), explicit backend selection, graceful permission errors, and kill-switch handling independent of the main loop.

### 7.2 Vision and OCR (`nectarpilot-vision`)

**M0 baseline:** `ColorBlobDetector` — pure Rust, no external CV dependencies, finds connected components per class from calibrated RGB ranges. It validates the `Detector` trait and scoring pipeline with deterministic synthetic scenes.

**Planned adapters**

- **Object detection:** ONNX model adapter behind `Detector`; models must be trained/owned by the project or carry a compatible license; no proprietary weights.
- **OCR:** pluggable local OCR adapter (e.g., Tesseract or a permissively licensed ONNX OCR model) for quests, inventory counts, and menu text.
- **Temporal smoothing:** track detections across N frames by IoU/centroid, debounce confidence, suppress stale targets.
- **Calibration:** per-capture-mode color/ROI profiles; exported calibration reports without screenshots by default.
- **Explainability overlay:** show bboxes, class, confidence, and chosen target in the local UI.

Detail: [`VISION_AND_OCR.md`](VISION_AND_OCR.md).

### 7.3 Decision core (`nectarpilot-core`)

- **Movement profiles:** YAML/JSON data defining hive color, mode, class weights, class multipliers, high-value classes, distance penalty, min score, max distance, urgency bonus.
- **Scoring formula (M0):**
  `final = max(0, (base_weight × class_multiplier × buff_multiplier × confidence) − distance_penalty + urgency_bonus)`
  where `distance_penalty = (distance_px / 100) × penalty_per_100px`, and `buff_multiplier = clamp(∏ active positive buff multipliers, 0.1, 10)`.
- **Tie-breaking:** higher score, then shorter distance, then stable detection order.
- **Watchdogs:** `StallDetector` tracks ticks without progress; runtime adds timeouts for capture, movement, UI dialogs, and server joins. Consecutive errors/budget hits trigger recovery or stop.
- **State machines (M3):** explicit states (`Idle`, `Capturing`, `Gathering`, `Traveling`, `Interacting`, `Recovering`, `Stopped`) with logged transitions.

### 7.4 Automation modules (M3)

| Module | Responsibility | Inputs | Outputs / safety |
| --- | --- | --- | --- |
| Gather | Token detection/target selection, movement, return-to-sprinkler, field switching | Profile, world snapshot, buffs, backpack | Input intents; watchdog; stop at backpack/field thresholds |
| Planters | Planter inventory detection, placement/harvest scheduling, nectar/loot plans | Planter config, timeline, inventory scan | Scheduler actions; dry-run preview before live |
| Quests | Quest OCR, track selection, turn-in flow, inventory-aware collection | Quest config, OCR | Local state; no cloud calls |
| Dispensers / Memory Match | Menu interaction, tile recall, loot priority | OCR/detector, config | Bounded retries/cooldowns |
| Bug runs | Bug detection, attack loop, loot pickup | Detector, field config | Stop on death/no-detect watchdog |
| Server hops | Server list/join, timeout handling, occupancy checks | Config, UI state | Rate limits; no exploit/automation of anti-cheat |
| Multi-role tools | Field redirects, alt coordination, boost scheduling | Relay messages, local config | Allowlisted commands; approvals |

Every module must run in dry-run preview, expose its plan, and respect global safety budgets.

### 7.5 Pattern engine (`nectarpilot-script`)

**M0:** declarative YAML plans (`PatternPlan`) with steps `move_to`, `walk_to`, `key`, `sleep`, `set_yaw`, `jump`, `repeat`, `status`. Limits enforce `max_steps`, `max_repeat`, `max_sleep_ms`, and nesting `max_depth`; validation expands repeats into a flat bounded step stream.

**M2:** sandboxed Lua 5.4 adapter that compiles to / emits the same validated step stream:

- No filesystem, network, process, FFI, `os.*`, or `io.*` access.
- Explicit API only (movement, key, sleep, status, query helpers).
- Instruction/step/time budgets enforced outside the sandbox.
- Untrusted patterns show a warning and require dry-run first.

### 7.6 Configuration, presets, and state (`nectarpilot-core::config`)

- YAML with `schema_version`, strict `deny_unknown_fields`, documented defaults.
- Validation rejects unsafe combinations (LAN bind without opt-in, remote enabled without approval, telemetry sub-switches without master opt-in, invalid ports/limits).
- Store locations (M1): per-user config dir; presets exportable as sanitized YAML; secrets (if ever added for optional self-hosted remote) go to OS credential vault, **not** plaintext files.
- Writes are atomic (temp + rename) with corrupt-file quarantine (`*.corrupt-<timestamp>`).
- No auth tokens or paid entitlements exist in NectarPilot.

### 7.7 Relay and optional remote control (`nectarpilot-relay`)

**M0:** in-memory `LocalRelayHub` with:

- Join policies: `open`, `approval` (default), `trusted_only`.
- Roles: `main`, `search`, `fuzzy`, `passive`, `tad`, `alt`, `rotator`, `catcher`.
- Messages: register/registered/pending approval, role update, heartbeat, field redirect, allowlisted commands (`start`, `pause`, `resume`, `stop`, `status`, `harvest`, `profile`), ack/error.
- Bounds: max members, duplicate identity rejection, bans, trusted list, join-code rotation, protocol version check.

**M4 transport:** default loopback bind (`127.0.0.1:39123`); LAN requires explicit `allow_lan: true` plus authenticated pairing/encryption (no plaintext LAN protocol); optional self-hosted relay server with short-lived tokens; no vendor cloud dependency. Remote view/control is off by default, requires per-session host approval, scoped view/control permissions, audit log, and self-hosted signaling/WebRTC or local network only.

### 7.8 Local UI and dashboard (`ui/dashboard`, M1+ desktop shell)

- M0 static preview mirrors planned screens: Overview, Gather, Planters, Relay, Settings.
- M1+ desktop shell (candidate: Tauri v2 + TypeScript or Wails) communicates only with the local Rust core; no external CDN assets.
- Accessibility: keyboard navigation, semantic HTML, color contrast, focus states, reduced-motion respect.
- Localization-ready strings (English first).
- UI must clearly show dry-run/live state, active safety budgets, and an always-available Stop/kill action.

### 7.9 Diagnostics and recovery

- Structured logs local-only, rotated with size caps.
- Panic/crash hook writes a local diagnostic summary (no automatic upload); user can inspect/export after redaction.
- Stall/error watchdogs trigger restart of capture/input backend or stop automation.
- No hidden crash uploader, no automatic screenshot/video upload.

## 8. Configuration model

See [`CONFIGURATION.md`](CONFIGURATION.md) and [`config/default.yaml`](../config/default.yaml). Key sections:

- `capture`: backend, target/detection FPS, dry-run, fallback toggle.
- `vision`: backend, min confidence, max detections/frame, smoothing, model dir.
- `gather`: profile, hive, mode, max move distance, tick, stuck timeout.
- `planters`: enabled, max concurrent, horizon, track list.
- `quests`: enabled, auto turn-in, max active.
- `relay`: enabled, loopback bind, port, `allow_lan`, join policy, max members.
- `remote`: disabled, mandatory session approval, local dashboard, loopback bind/port.
- `telemetry`: disabled, crash upload off, anonymous metrics off.
- `safety`: dry-run default, kill switch + hotkey, max consecutive errors, max actions/minute.

## 9. Security, privacy, and threat model

| Threat | Mitigation |
| --- | --- |
| Unauthorized local control | All servers loopback by default; remote off; per-session approval; CSRF/Origin checks and random bearer tokens for any local HTTP API (M1+). |
| LAN eavesdropping / spoofing | LAN opt-in; authenticated encryption with pairing code/PSK or Noise/TLS (M4); replay protection; no plaintext relay. |
| Untrusted script | Declarative M0 plans only; Lua sandbox (M2) with no OS/network libs and external step/time budgets. |
| Malicious/fake model | Models ship with license/provenance; loading from user dir is explicit; no pickle/unsafe deserialization; ONNX graph checks where feasible. |
| Supply chain | Lockfile committed, `cargo deny`/audit in CI (M1+), signed release checksums, SBOM, reproducible build docs. |
| Data leakage | No telemetry by default; local logs; redaction utility for exported diagnostics; no secrets stored plaintext. |
| Toxic/Griefing automation | No remote commands beyond allowlist; no hidden background service; explicit stop/kill switch; respect local rate budgets. |
| Webview injection (desktop shell) | Strict CSP, no remote content, narrow IPC allowlist, local assets only (M1+). |

Non-goal: resisting a user with full admin/debugger access to their own machine; NectarPilot does not use DRM, obfuscation, kernel drivers, or anti-tamper tricks.

## 10. Performance and reliability targets

- Capture pipeline: 10–30 FPS window capture on typical hardware; detection 5–15 FPS CPU baseline or 30+ FPS with GPU adapter.
- Input latency: decision → input intent under 50 ms on a local machine (excluding deliberate sleeps).
- Memory: under 500 MB resident for single account without large models; idle CPU under 5%.
- No unbounded queues: drop stale frames; action budgets cap event rates.
- Recovery: capture stalls trigger backend restart, repeated errors stop automation safely.

## 11. Roadmap and acceptance criteria

### M0 — Scaffold (current)

- [x] Rust workspace compiles and tests pass offline (34+ tests).
- [x] Config schema/validation + safe defaults; invalid unsafe combos rejected.
- [x] Explainable scorer, planter scheduler, stall detector, color-blob detector, dry-run input, pattern validator, in-memory relay hub.
- [x] CLI commands + static dashboard preview + CI + docs/design spec.

### M1 — Windows MVP (next)

- [ ] Windows Graphics Capture/DXGI backend + capture region calibration UI/CLI.
- [ ] `SendInput` backend with explicit live-mode unlock and kill switch.
- [ ] Real screen capture → color/template detection → dry-run gather loop; then opt-in live movement in one field.
- [ ] Config write/load under `%APPDATA%\NectarPilot`, atomic + quarantine.
- Acceptance: 10-minute live gather in one field with watchdog recovery; dry-run by default; no injection/game modification; tests in CI.

### M2 — Vision, OCR, scripting, UI shell

- [ ] ONNX detector adapter + model card/license gate; project-trained or permissively licensed model.
- [ ] OCR adapter for inventory/quest/menu text with caching.
- [ ] Sandboxed Lua 5.4 patterns + declarative pattern library.
- [ ] Desktop UI shell (Tauri/Wails) wrapping local core; local IPC with token/CSP.
- [ ] Movement profile editor + live score overlay.

### M3 — Feature modules

- [ ] Planter execution (placement, harvest, loot schedule) with preview; quest automation; memory match; bug runs; hop tools; multi-role field redirects/boosts.
- [ ] Each module has dry-run preview, unit tests, watchdog, and config schema.

### M4 — Cross-platform + relay transport

- [ ] macOS ScreenCaptureKit/CGEvent backend; Linux PipeWire/X11 + libei/uinput backend.
- [ ] Authenticated encrypted relay transport (loopback default; explicit LAN opt-in; self-hosted optional).
- [ ] Approval-gated remote dashboard (view/control permissions, audit log, no vendor cloud).

### M5 — 1.0 release

- [ ] Signed Windows/macOS/Linux builds, checksums, SBOM, reproducible build guide.
- [ ] Performance/soak testing, accessibility pass, security review, community docs.
- [ ] Stable config schema migration policy and plugin/model registry.

## 12. Testing strategy

- **Unit tests:** scoring, config validation, scheduler, detector on synthetic frames, pattern expansion/limits, relay policies.
- **Integration tests:** CLI doctor/validate/simulate/relay; golden config validation; deterministic synthetic scenes.
- **Property/fuzz (M2+):** pattern parser, detector bounds, config loader, relay decoder.
- **Platform tests (M1+):** opt-in OS-specific smoke tests using synthetic windows, never game automation in CI.
- **No game assets in CI:** all tests use generated frames and text fixtures.

## 13. Risks and mitigations

| Risk | Impact | Mitigation |
| --- | --- | --- |
| Game UI/version changes break detection | High | Adapter/calibration profiles, synthetic tests, fast detector updates, confidence/watchdogs |
| Roblox ToS enforcement / bans | High | Explicit user warning; no evasion; conservative defaults; community discussion |
| Platform API fragmentation (macOS permissions, Wayland) | Medium | Trait boundaries, graceful fallbacks, documented permission requirements |
| Model licensing (e.g., AGPL detectors) | Medium | License gate in model registry; prefer permissive models or original training |
| Remote/relay security flaws | High | Disabled by default, approval gates, authenticated transport, audit logs, security policy |
| Scam/fork misuse of project name | Medium | Clear disclaimer, official repo list, reproducible signed releases |

## 14. Governance and licensing

- **License:** MIT for code and docs unless noted. Model/dataset directories carry their own LICENSE/MODEL_CARD.
- **Contributions:** DCO sign-off (`Signed-off-by`) or lightweight CLA not required; maintainers review for clean-room provenance.
- **Decision making:** public issues/PRs; design changes via `docs/` proposals; security issues via [`SECURITY.md`](../SECURITY.md).
- **No monetization/paywalls:** the project must not add paid feature gates, license servers, or closed-source modules.

## 15. Open questions for the community

1. Preferred desktop shell: Tauri v2 (Rust + web UI) vs Wails vs native egui? (Current lean: Tauri v2 for small binary + web UI, or pure Rust UI if webview friction is high.)
2. First-class platform priority after Windows: macOS or Linux/Sober?
3. Detector dataset/model strategy: original labeled dataset + permissive model vs template/color CV for long-term maintainability.
4. How much of the automation language should be Lua vs declarative YAML?
5. Which self-hosted relay transport: authenticated TLS WebSocket, QUIC, or embedded libp2p/Noise?
6. Accessibility and localization priorities for the first UI release.
