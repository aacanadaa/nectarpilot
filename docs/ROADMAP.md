# Roadmap

NectarPilot is developed in small, testable milestones. Everything on this roadmap is free and open source; no feature is reserved for a paid tier. Milestones **M0–M4 are implemented** in the Wave 4 workspace; **M5 (1.0 hardening)** remains.

## M0 — Clean-room scaffold (done)

- [x] Cargo workspace with core, vision, platform, script, relay, CLI crates.
- [x] YAML config schema + validation + safe defaults ([`CONFIGURATION.md`](CONFIGURATION.md)).
- [x] Explainable buff-aware priority scorer + movement profiles.
- [x] Planter scheduler with concurrency limit.
- [x] Stall watchdog primitive.
- [x] Color-blob baseline detector + synthetic frames + tests.
- [x] Dry-run input recorder and capture traits.
- [x] Declarative pattern plans with step/repeat/depth/sleep limits.
- [x] In-memory relay hub with join policies, approvals, bans, allowlisted commands.
- [x] CLI (`doctor`, `validate-config`, `config-init`, `validate-pattern`, `simulate`, `plan`, `relay-demo`, `dashboard-path`).
- [x] Static local dashboard preview (HTML/CSS/JS, no external assets).
- [x] Design spec, architecture, clean-room policy, safety docs, CI, issue templates.

## M1 — Windows MVP (done)

- [x] Native Windows capture backend (GDI BitBlt/PrintWindow + DXGI duplication probe) with capture-mode demotion (`CaptureModeSelector`) and calibration CLI (`calibrate --mock`, `capture --dry-run`).
- [x] `SendInput` input backend with absolute/relative movement, key down/up, clicks; live mode requires explicit `LiveInputUnlock` + kill switch (`F8` default), re-checked before every action.
- [x] Config/state directory under `%APPDATA%\NectarPilot` using atomic writes (`atomic_write`) and corrupt-file quarantine (`*.corrupt-<ts>`).
- [x] Simple capture calibration (`RoiRect`/`PixelRect`, mock window locator, crop helpers).
- [x] Real-screen color/template detection (`CalibratedCvDetector`) + synthetic gather loop; opt-in live movement backend.
- [x] Watchdog integration: capture stall, no-progress movement, consecutive errors, launch deadlock, action budget.
- [x] CLI `calibrate`, `capture --dry-run`, `run --dry-run/--live --acknowledge-risk`.
- [x] Windows global hotkeys (`F1/F2/F3/F8`) and Windows Credential Manager vault.

## M2 — Vision, OCR, scripting, desktop shell (done)

- [x] `OnnxDetector` adapter (runtime dynamic-load `ort` behind optional feature) with `DirectML -> CUDA -> CPU` fallback, `GpuCrashGuard`, timing stats, and model registry + model card + license/extension/path/SHA-256 gates.
- [x] Permissively licensed / project-owned model policy with `MODEL_CARD` template and dataset provenance guidance (no weights committed).
- [x] Local OCR: pure-Rust 5x7 `GlyphOcrEngine`, cached OCR, Windows.Media.Ocr wrapper, ONNX CTC OCR adapter.
- [x] Temporal smoothing: `IoUTracker` + `TemporalSmoother`.
- [x] Sandboxed Lua 5.4 patterns (`LuaSandbox`, mlua vendored) compiling to validated `FlatStep` streams with static checks and instruction/step/sleep/wall-clock/memory/recursion budgets; 13 built-in `.lua` patterns + `PatternLibrary` hot reload.
- [x] Desktop shell crate `nectarpilot-desktop` (Tauri v2, Windows-first, loads `ui/dist`) and loopback IPC server with bearer token, strict `Host`/`Origin` checks, and strict CSP.
- [x] React 19 + TypeScript + Vite multi-window UI (`ui/`) with profile editor, score/planter views, and Studio Test Bench; static dashboard preview retained.

## M3 — Feature modules (done)

- [x] Gather controller: token targeting, return-to-sprinkler, idle-square patrol, field switching, buff-aware priorities, drift compensation, live profile reload, Lua fallback when vision is unavailable.
- [x] Planter Studio solver + executor: multi-nectar targets, loot schedules, inventory scan, placement, harvest, reconciliation, local optional miss screenshots.
- [x] Quests: fuzzy OCR parser, scroll calibration/thumb tracking, skip lists, gumdrop gate, turn-in flow.
- [x] Inventory scanner: scroll-to-top, sticky-scroll detection, confidence filtering, snapshot deltas.
- [x] Collect scheduler: 12 dispensers, 6 bugs, 2 bosses, priority ordering, failure backoff.
- [x] Memory Match solver: card memory, loot priorities, retries/cooldown, stuck detection, last-turn high-priority gamble.
- [x] Hosts: server hops, Vic hop, Mondo hop, RBC, TADSync (AFB conflict suppression, glitter extension), auto field boost, hotbar scheduler, auto-jelly.
- [x] Session tracker, report previews with secret redaction, opt-in webhook reporting (HTTPS Discord only, disabled by default).
- [x] Every module: dry-run preview, watchdog, config schema, tests, and E2E integration coverage.

## M4 — Cross-platform + authenticated relay (done for Windows; macOS/Linux stubs)

- [ ] macOS backend: ScreenCaptureKit + CGEvent with clear permission flow (documented stubs return guidance).
- [ ] Linux backend: PipeWire/X11 capture + libei/uinput input (Sober-friendly; documented stubs return guidance).
- [x] Authenticated, encrypted relay transport: loopback default (`127.0.0.1:39123`), explicit LAN opt-in, HKDF-SHA256 + ChaCha20-Poly1305 AEAD framing, authenticated nonce handshake, anti-replay sequence numbers.
- [x] Internal in-process relay mode and optional self-hosted HTTP/WS relay server/client (no vendor cloud required).
- [x] Approval-gated remote view/control: disabled by default, per-session approval, `view` vs `control` permissions, protected-path blocks, append-only redacted audit log.
- [x] Opt-in MCP server (`NECTARPILOT_MCP=1`) with bearer auth, loopback-only bind, and 7 tools including `np_set_path`/`np_reset_paths` rollback.

## M5 — 1.0 (remaining)

- [ ] Signed Windows/macOS/Linux release artifacts + checksums + SBOM.
- [ ] Reproducible build guide, dependency audit (`cargo deny`), fuzzing for config/pattern/relay parsers.
- [ ] Performance/soak testing; accessibility & localization pass.
- [ ] Stable config schema migration policy.
- [ ] Model/plugin registry UI with license metadata (registry core exists).
- [ ] Community governance, security disclosure process, release checklist.
- [ ] Native macOS and Linux capture/input backends.

## Verification and CI

Every milestone is guarded by:

- `cargo test --workspace` (unit + CLI + IPC + E2E automation + security regression suites).
- `cargo clippy --workspace --all-targets`.
- `pnpm --dir ui run typecheck && pnpm --dir ui run test && pnpm --dir ui run build`.
- `python scripts/clean_room_audit.py` (zero violations, no allowlist exceptions).
- `python scripts/check_links.py` (all relative Markdown links valid).

## How to help

Pick an issue tagged `good first issue` or `M5`. Mock-based work (detectors, schedulers, pattern validation, docs, tests) is mergeable without owning the game or any proprietary software. Read [`CLEAN_ROOM_POLICY.md`](CLEAN_ROOM_POLICY.md) first.
