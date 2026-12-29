# Architecture (M0 scaffold)

NectarPilot is a Cargo workspace separating pure decision logic from OS and network edges. The M0 scaffold implements deterministic, testable pieces and leaves native/game-facing work behind explicit traits.

## Crate map

| Crate | Responsibility | Key public items |
| --- | --- | --- |
| `nectarpilot-core` | Config schema/validation, domain types, priority scoring, planter planner, stall detector | `AppConfig`, `MovementProfile`, `PriorityScorer`, `PlanterPlanner`, `StallDetector` |
| `nectarpilot-vision` | RGB frame container, color-blob baseline detector, synthetic demo scene | `RgbFrame`, `Detector`, `ColorBlobDetector`, `SyntheticScene` |
| `nectarpilot-platform` | Capture/input traits and safe mock backends | `CaptureBackend`, `InputBackend`, `StaticCapture`, `DryRunInput`, `backend_statuses()` |
| `nectarpilot-script` | Declarative pattern plans, validation, bounded expansion | `PatternPlan`, `PatternStep`, `PatternLimits`, `FlatStep` |
| `nectarpilot-relay` | Relay protocol types, join policies, in-memory hub | `LocalRelayHub`, `JoinPolicy`, `Role`, `Envelope`, `RelayMessage` |
| `nectarpilot-cli` | Command-line interface and integration tests | `nectarpilot` binary |

## Dependency direction

```text
nectarpilot-cli
 ├─ nectarpilot-core
 ├─ nectarpilot-vision ──> nectarpilot-core
 ├─ nectarpilot-platform ─> nectarpilot-vision
 ├─ nectarpilot-script
 └─ nectarpilot-relay
```

- `core` has no OS, I/O, or network dependencies beyond YAML config reading.
- `vision` has no external CV dependencies in M0.
- `platform` depends on `vision` only for `RgbFrame`; there are no native calls yet.
- `script` and `relay` are independent of platform code and fully unit-testable.

## Runtime flow in M0 (`nectarpilot simulate`)

```text
SyntheticScene::next_frame()  (RgbFrame, deterministic)
        │
        ▼
ColorBlobDetector::detect()   ──> Vec<Detection>
        │
        ▼
PriorityScorer::select_best() ──> chosen target + ScoreBreakdown
        │
        ▼
DryRunInput::move_to()        ──> recorded action (no OS input)
        │
        ▼
Console summary: ticks, detections, selections, recorded_actions
```

## Runtime flow in M1+ (planned)

```text
Native CaptureBackend ─┐
                       ├─> RgbFrame -> Detector/OCR -> WorldSnapshot
DryRun StaticCapture ──┘                                  │
                                                          ▼
Config + Profiles ───────────────────────────────> Decision core / modules
                                                          │
                                                          ▼
                                             InputBackend (live or dry-run)
                                                          │
                                               watchdogs, budgets, kill switch
```

Native backends and automation modules are introduced only after trait-level tests, dry-run previews, and explicit live-mode opt-in exist.

## Safety boundaries

- **Dry-run is a backend choice, not a UI flag.** Live runs require explicitly constructing a native input backend; mocks cannot touch the OS.
- **Config forbids unsafe combinations** (LAN bind without `allow_lan`, remote control without session approval, telemetry sub-switches without master consent).
- **Relay hub rejects** non-allowlisted commands, wrong join codes, banned/duplicate identities, unknown targets, and unsupported protocol versions.
- **Pattern expansion** enforces step/repeat/sleep/depth limits before anything could execute.
- **No native code** in M0: there is no `unsafe` block anywhere in the workspace.

## Extension points

1. **New detector:** implement `nectarpilot_vision::Detector` and return `Vec<Detection>`.
2. **New capture/input backend:** implement `CaptureBackend`/`InputBackend` in `nectarpilot-platform`.
3. **New movement profile:** add YAML (schema in `nectarpilot-core::model::MovementProfile`).
4. **New pattern step:** extend `PatternStep` + expansion validation; keep limits mandatory.
5. **New relay message:** add typed variant; update allowlists and policy tests before transport work.
