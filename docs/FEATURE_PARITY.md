# Community Feature Parity Goals

This document maps the capabilities the community wants in an open-source Bee Swarm Simulator macro to their implementation in NectarPilot. It is **not** a copy of any product's internals. Everything is free, local-first, and implemented from scratch.

Status legend: ✅ implemented and tested · 🚧 partial/stub · 💡 idea/help wanted.

| Area | Capability | Status | Implementation notes |
| --- | --- | --- | --- |
| Capture | Window/region capture, backend selection, dry-run | ✅ | `StaticCapture`/dry-run on all platforms; native Windows GDI BitBlt/PrintWindow + DXGI duplication probe in `nectarpilot-platform`; macOS ScreenCaptureKit and Linux PipeWire/X11 documented stubs with trait boundaries |
| Input | Mouse/keyboard with safety unlock, budgets, kill switch | ✅ | `DryRunInput` recorder; native Windows `SendInput` backend requires `LiveInputUnlock` and re-checks the shared kill switch before every action; 60s action budget |
| Hotkeys / credentials | Global start/pause/stop/kill switch, OS vault | ✅ | Windows global hotkeys (`F1/F2/F3/F8` defaults) and Credential Manager vault; mock guards for tests |
| Vision | Fast token/sprinkler/boss/loot detectors | ✅ | `ColorBlobDetector` baseline, `CalibratedCvDetector` (HSV/RGB + morphology + template NCC), ONNX adapter (`DirectML -> CUDA -> CPU` fallback + crash guard), YOLO/CenterNet/heatmap/tile decoders, IoU tracker + temporal smoother |
| Vision | Local OCR for inventory, quests, menus | ✅ | Pure-Rust 5x7 `GlyphOcrEngine`, cached OCR wrapper, Windows.Media.Ocr wrapper, ONNX CTC OCR adapter |
| Vision | Model licensing/provenance | ✅ | `ModelRegistry`: permissive SPDX allowlist, `.onnx`/`.safetensors` only, no `.bin`/`.pkl`, safe path resolution, SHA-256 verification, model card checks |
| AI Gather | Profile-driven target scoring with buff multipliers | ✅ | `AiMovementProfile` + `AiScorer` with 5 built-in profiles (`blue`, `blue_eco`, `red`, `mixed`, `all_hives`), live reload, 67-class token taxonomy, curves, gates, action rules |
| AI Gather modes | Blue / Red / Mixed / Eco / All Hives | ✅ | Built-in YAML profiles under `config/profiles/`; live reload updates hash + emits `ProfileReloaded` |
| Gather loop | Token targeting, idle-square patrol, backpack/balloon conversion, sprinkler returns, drift compensation, vision-unavailable Lua fallback | ✅ | `GatherController` + `AutomationEngine`; 12-tick synthetic gather loop covered by E2E suite |
| Anti-stuck | No-progress watchdog, capture recovery, consecutive errors, pause/stop | ✅ | `StallDetector`, `CaptureWatchdog` + `CaptureModeSelector` demotion, `ConsecutiveErrorGuard`, `LaunchDeadlockWatchdog`, `ActionRateBudget`, kill switch |
| Field navigation | Hive/cannon routing for all fields | ✅ | `FieldRouter` graph (hive, cannon, 17 fields), path test suite simulation |
| Planters | Planter inventory scan, auto-placement, harvest, loot schedule | ✅ | `PlanterSolver` multi-nectar/loot schedule solver + `PlanterExecutor` action queue, plant/harvest lifecycle, inventory reconciliation, backoff, missing-planter search, local optional miss screenshots |
| Planters | Nectar targets + loot schedule combos | ✅ | 5 nectar types, targets with priority/min blessing, per-combo loot curves |
| Quests | Quest log OCR, task selection, turn-in, skip lists | ✅ | `QuestController` + fuzzy `QuestOcrParser`, 8 bear givers, scroll calibration/thumb tracking, skip lists, gumdrop gate, priority queue, auto turn-in |
| Inventory | Inventory OCR scanning and deltas | ✅ | `InventoryScannerState` scroll-to-top, sticky-scroll detection, confidence filtering, truncation, snapshot deltas |
| Dispensers / collect | Memory Match, dispensers, bugs, bosses | ✅ | 12 dispensers, 6 bugs, 2 bosses with canonical priority and failure backoff; `MemoryMatchSolver` with card memory, loot priorities, retries/cooldown, stuck detection, last-turn high-priority gamble |
| Bug runs / bosses | Field-aware targeting, loot pickup, min times | ✅ | `CollectScheduler` bug/boss settings, field filters, loot flags, respawn/min-time overrides |
| Server coordination | Server hop helpers, Vic/Mondo hops, ADC/RBC, TADSync | ✅ | `ServerHopController`, `VicHopController`, `MondoHopController`, `RbcController`, `TadSyncController` (AFB conflict suppression, glitter extension), `AutoFieldBoostController`, `HotbarScheduler`, `AutoJellyController` |
| Multi-account | Roles, field redirects, approvals, bans | ✅ | `LocalRelayHub` policies (`open`/`approval`/`trusted_only`), roles, allowlisted commands, bans/trust, join-code rotation; internal + AEAD TCP + self-hosted HTTP/WS transports |
| Scripting | Declarative patterns with strict limits | ✅ | `PatternPlan` YAML steps with step/repeat/sleep/depth validation |
| Scripting | Sandboxed Lua 5.4 API, dry-run preview, budgets | ✅ | `LuaSandbox` (mlua 5.4 vendored): static checks, stripped libraries, instruction/step/sleep/wall-clock/memory/recursion budgets; 13 clean-room built-in `.lua` patterns; `PatternLibrary` hot reload |
| Test Bench | Gather recordings and path tests | ✅ | `GatherRecording` JSONL round-trip/step replay; `PathTestSuite` YAML/JSON route tests |
| Configuration | YAML config + validation + presets, sanitized export | ✅ | Strict `AppConfig` validation, atomic writes, corrupt-file quarantine, `PresetLibrary`, `export_sanitized_preset`, `import_preset_yaml`, secret redaction |
| CLI | Diagnostics, simulation, run/replay, validation, serve/relay checks | ✅ | `nectarpilot` binary with `doctor`, `validate-config`, `config-init`, `validate-pattern`, `simulate`, `plan`, `relay-demo`, `dashboard-path`, `lua-check`, `calibrate`, `capture`, `run`, `serve`, `relay-server`, `replay`, `export-preset`, `diagnostics` |
| Dashboard / UI | Local overview, multi-window UI, detection feed, schedule | ✅ | React 19 + TypeScript + Vite SPA (`main`, `dashboard`, `relay`, `studio` windows) served by loopback IPC with strict CSP and zero external CDN assets; static preview in `ui/dashboard/` |
| Desktop shell | Tauri v2 desktop app | ✅ | `nectarpilot-desktop` crate (Tauri v2 shell entrypoint) loading `ui/dist` over loopback IPC |
| Remote view/control | Opt-in, approval-gated, local/self-hosted, view vs control | ✅ | `RemoteManager`: disabled by default, per-session approval, `view` read-only, `control` protected-path blocks, append-only redacted audit log |
| Privacy | Zero telemetry by default; local-only diagnostics | ✅ | Config defaults off + tests; `diagnostics` bundle local and redacted; webhook reporting off by default and HTTPS-only |
| Security verification | Automated security regression coverage | ✅ | `crates/nectarpilot-e2e/tests/e2e_security.rs` covers Lua sandbox, relay AEAD/replay/policy, remote control, IPC/MCP auth/CSP/traversal, config/quarantine/redaction, kill switch, model registry, webhooks |
| Cross-platform | Windows, macOS, Linux/Sober | 🚧 | Windows native backends implemented; macOS/Linux stubs with guidance and trait boundaries (M5/help wanted) |
| Accessibility | Keyboard nav, focus states, contrast, reduced motion | 🚧 | Semantic HTML, focusable controls, reduced-motion handling in UI; community audit welcome |
| Internationalization | Externalized UI strings, community translations | 💡 | Help wanted |

## Explicitly out of scope

- Paid tiers, license keys, account servers, or feature gating.
- Copying any existing macro's code, assets, UI, models, datasets, or branding.
- Roblox injection, memory access, anti-cheat bypass, or game-file modification.
- Unattended remote access without per-session host approval.
- Committing opaque `.bin`/pickle weights or non-permissive models.

## Community wishlist

Open an issue with a concrete user need and acceptance criteria. Good first contributions: native macOS/Linux capture/input backends, additional clean-room Lua patterns, permissively licensed ONNX models with model cards, accessibility/i18n improvements, and more synthetic test fixtures.
