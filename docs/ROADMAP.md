# Roadmap

NectarPilot is developed in small, testable milestones. Everything on this roadmap is intended to be free and open source; no feature is reserved for a paid tier.

## M0 — Clean-room scaffold (done)

- [x] Cargo workspace with core, vision, platform, script, relay, CLI crates.
- [x] YAML config schema + validation + safe defaults ([`CONFIGURATION.md`](CONFIGURATION.md)).
- [x] Explainable buff-aware priority scorer + movement profiles.
- [x] Greedy planter scheduler with concurrency limit.
- [x] Stall watchdog primitive.
- [x] Color-blob baseline detector + synthetic frames + tests.
- [x] Dry-run input recorder and capture traits (no native calls).
- [x] Declarative pattern plans with step/repeat/depth/sleep limits.
- [x] In-memory relay hub with join policies, approvals, bans, allowlisted commands.
- [x] CLI (`doctor`, `validate-config`, `config-init`, `validate-pattern`, `simulate`, `plan`, `relay-demo`, `dashboard-path`).
- [x] Static local dashboard preview (HTML/CSS/JS, no external assets).
- [x] Design spec, architecture, clean-room policy, safety docs, CI, issue templates.

## M1 — Windows MVP

**Goal:** safe live gather in one field on Windows, dry-run by default.

- [ ] Windows Graphics Capture / DXGI backend with region selection and FPS pacing.
- [ ] `SendInput` input backend with absolute/relative movement, key down/up, clicks; live mode requires explicit unlock + kill switch (default `F8`).
- [ ] Config/state directory under `%APPDATA%\NectarPilot` using atomic writes and corrupt-file quarantine.
- [ ] Simple capture calibration flow (select window, crop ROI, verify scale).
- [ ] Real-screen color/template detection → gather loop in dry-run, then opt-in live movement for one field.
- [ ] Watchdog integration: capture stall, no-progress movement, consecutive errors → pause/stop.
- [ ] CLI `calibrate`, `capture --dry-run`, `run --dry-run/--live --acknowledge-risk`.
- **Exit criteria:** 10-minute live gather in one field; dry-run default; no injection/game-file changes; tests pass on Windows CI (compile + unit/mock tests, no live game tests).

## M2 — Vision, OCR, scripting, desktop shell

- [ ] `OnnxDetector` adapter (ONNX Runtime or pure-Rust inference) with model registry + model card + license gate.
- [ ] Initial project-owned or permissively licensed token/sprinkler detector; dataset pipeline + labeling guide.
- [ ] Local OCR adapter for inventory counts, quest names, and menu text.
- [ ] Temporal-smoothing layer (IoU/centroid tracking, confidence decay).
- [ ] Sandboxed Lua 5.4 patterns compiling to validated `FlatStep` streams, with dry-run preview and budgets.
- [ ] Desktop shell (Tauri v2 or Wails) with strict CSP, local IPC token, and the dashboard pages from `ui/dashboard`.
- [ ] Movement profile editor + live score breakdown overlay.
- **Exit criteria:** user can edit profiles/patterns, see detection overlays and scoring explanations, and run all of it fully offline.

## M3 — Feature modules

- [ ] Gather enhancements: return-to-sprinkler, idle patrol, field switching, buff-aware priorities, mixed/red/blue profiles.
- [ ] Planter execution: inventory scan, placement, harvest, loot schedule preview + execution.
- [ ] Quests: OCR quest log, task queue, turn-in flow.
- [ ] Memory Match: board detection, card memory, priority loot.
- [ ] Bug runs + boss/loot helpers.
- [ ] Server hop + multi-role coordination helpers (field redirects, boost schedules).
- [ ] Every module: dry-run preview, watchdog, config schema, tests.

## M4 — Cross-platform + authenticated relay

- [ ] macOS backend: ScreenCaptureKit + CGEvent with clear permission flow.
- [ ] Linux backend: PipeWire/X11 capture + libei/uinput input (Sober-friendly).
- [ ] Authenticated, encrypted relay transport: loopback default (`127.0.0.1:39123`), explicit LAN opt-in, pairing code or PSK/Noise/TLS, replay protection.
- [ ] Optional self-hosted relay server (no vendor cloud required).
- [ ] Approval-gated remote view/control: per-session approval, view vs control permissions, audit log, WebRTC or local-only transport.

## M5 — 1.0

- [ ] Signed Windows/macOS/Linux release artifacts + checksums + SBOM.
- [ ] Reproducible build guide, dependency audit (`cargo deny`), fuzzing for config/pattern/relay parsers.
- [ ] Performance/soak testing; accessibility & localization pass.
- [ ] Stable config schema migration policy.
- [ ] Model/plugin registry with license metadata.
- [ ] Community governance, security disclosure process, release checklist.

## How to help

Pick an issue tagged `good first issue` or `M1`/`M2`. Mock-based work (detectors, schedulers, pattern validation, docs, tests) is mergeable without owning the game or any proprietary software. Read [`CLEAN_ROOM_POLICY.md`](CLEAN_ROOM_POLICY.md) first.
