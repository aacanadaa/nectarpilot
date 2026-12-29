# Configuration Reference

NectarPilot loads YAML with strict validation (`deny_unknown_fields`, `schema_version: 1`). The canonical example is [`config/default.yaml`](../config/default.yaml).

```powershell
cargo run -p nectarpilot-cli -- validate-config config/default.yaml
cargo run -p nectarpilot-cli -- config-init --path my-config.yaml
```

## Safety defaults (cannot silently weaken)

| Setting | Default | Rule |
| --- | --- | --- |
| `capture.dry_run` | `true` | Dry-run records input intents instead of sending OS input. Live mode is an explicit CLI/UI unlock in M1. |
| `relay.bind_addr` | `127.0.0.1` | Non-loopback bind (e.g. `0.0.0.0`) is rejected unless `relay.allow_lan: true`. |
| `relay.enabled` | `false` | Relay is opt-in. |
| `remote.enabled` | `false` | Remote control is opt-in. |
| `remote.require_session_approval` | `true` | Cannot be `false` while `remote.enabled` is true. |
| `remote.bind_addr` | `127.0.0.1` | Must stay loopback in the current config schema. |
| `telemetry.*` | `false` | `crash_reports` / `anonymous_metrics` require `telemetry.enabled: true`. |
| `safety.dry_run_default` | `true` | UI/runtime default for new profiles. |
| `safety.enable_kill_switch` | `true` | Kill switch (default `F8`) should remain enabled. |

## Sections

### `capture`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `backend` | string | `auto` | `auto`, `mock`, `windows`, `macos`, `linux` (native backends planned) |
| `target_fps` | int | `30` | 1–240 |
| `detection_fps` | int | `10` | 1–120 and ≤ `target_fps` |
| `dry_run` | bool | `true` | Record intents instead of injecting input |
| `allow_window_capture_fallback` | bool | `true` | Permit fallback capture method when supported |

### `vision`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `backend` | string | `color-blob` | `color-blob` (M0) or `onnx` (planned M2) |
| `min_confidence` | float | `0.55` | 0.0–1.0 |
| `max_detections_per_frame` | int | `128` | 1–1024 |
| `smoothing_frames` | int | `2` | 0–30 |
| `model_dir` | string | `models` | Non-empty; local model directory (gitignored by default) |

### `gather`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `profile` | string | `balanced` | `balanced` \| `eco` \| `ultra` |
| `hive` | string | `blue` | `blue` \| `red` \| `mixed` |
| `mode` | string | `balanced` | `balanced` \| `eco` \| `ultra` |
| `max_move_distance_px` | float | `900.0` | > 0; targets beyond this are ignored |
| `movement_tick_ms` | int | `100` | 10–5000 |
| `stuck_timeout_seconds` | int | `30` | 5–600 |

### `planters`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `enabled` | bool | `false` | Enabling requires non-empty `tracks` |
| `max_planters` | int | `2` | 1–12 concurrent cycles |
| `horizon_minutes` | int | `240` | 5–1440 |
| `tracks[]` | list | example tracks in default.yaml | `id` (unique), `field`, `planter`, `cycle_minutes` 1–720, `loot_interval_minutes` ≤ cycle |

### `quests`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `enabled` | bool | `false` | |
| `auto_turn_in` | bool | `true` | |
| `max_active` | int | `3` | 1–10 |

### `relay`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `enabled` | bool | `false` | |
| `bind_addr` | string | `127.0.0.1` | Non-loopback requires `allow_lan: true` |
| `port` | int | `39123` | ≥ 1024 |
| `allow_lan` | bool | `false` | Explicit opt-in to non-loopback binds |
| `join_policy` | string | `approval` | `open` \| `approval` \| `trusted_only` |
| `max_members` | int | `8` | 1–64 |

### `remote`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `enabled` | bool | `false` | |
| `require_session_approval` | bool | `true` | Must be true when enabled |
| `allow_web_ui` | bool | `true` | Local dashboard preview |
| `bind_addr` | string | `127.0.0.1` | Loopback only |
| `port` | int | `39124` | ≥ 1024 |

### `telemetry`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `enabled` | bool | `false` | Master switch; off by default |
| `crash_reports` | bool | `false` | Requires `enabled: true`; local-only by design |
| `anonymous_metrics` | bool | `false` | Requires `enabled: true`; no implementation in M0 |

### `safety`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `dry_run_default` | bool | `true` | |
| `enable_kill_switch` | bool | `true` | |
| `kill_switch_hotkey` | string | `F8` | Non-empty |
| `max_consecutive_errors` | int | `5` | 1–100 |
| `max_actions_per_minute` | int | `600` | 1–100000 |

## Movement profile schema (YAML)

Profiles can be exported as YAML matching `nectarpilot_core::MovementProfile`:

```yaml
name: "blue ultra"
hive: blue
base_weights: { pollen: 1.0, nectar: 1.4, honey: 1.3, precise_mark: 3.0, duped_token: 2.8, flame: 2.6, rare: 3.5 }
class_multipliers: { pollen: 1.2, nectar: 1.3, honey: 1.3, precise_mark: 1.2, duped_token: 1.2, flame: 1.2, rare: 1.5 }
target_classes: [pollen, nectar, honey, precise_mark, duped_token, flame, rare]
high_value_classes: [precise_mark, duped_token, flame, rare]
distance_penalty_per_100px: 0.5
min_score: 0.4
max_target_distance_px: 700.0
special_urgency_bonus: 1.1
```

## Pattern plan schema

See [`config/patterns/forage_loop.yaml`](../config/patterns/forage_loop.yaml) and [`nectarpilot-script`](../crates/nectarpilot-script/src/plan.rs). Steps:

- `move_to { x, y }` — normalized screen coordinates in `[0,1]`.
- `walk_to { vertex }` — named waypoint (M1+).
- `key { key, hold_ms }` — key tap/hold.
- `sleep { ms }` — bounded wait.
- `set_yaw { yaw }` — 0–7 camera step.
- `jump` — jump input.
- `repeat { times, steps }` — nested repeats capped by `max_repeat`/`max_depth`.
- `status { message }` — human-readable note.

Limits (overridable per plan): `max_steps: 256`, `max_repeat: 64`, `max_sleep_ms: 10000`, `max_depth: 4`.
