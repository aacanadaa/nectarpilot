# Configuration Reference

NectarPilot loads YAML with strict validation (`deny_unknown_fields`, `schema_version: 1`). The canonical example is [`config/default.yaml`](../config/default.yaml).

```powershell
cargo run -p nectarpilot-cli -- validate-config config/default.yaml
cargo run -p nectarpilot-cli -- config-init --path my-config.yaml
```

Configuration is written atomically (temp file + `sync_all` + rename). Corrupt YAML/JSON files encountered by `load_yaml_or_quarantine` / `load_json_or_quarantine` are moved to `<filename>.corrupt-<unix_ts>` and safe defaults are returned.

## Safety defaults (cannot silently weaken)

| Setting | Default | Rule |
| --- | --- | --- |
| `capture.dry_run` | `true` | Dry-run records input intents instead of sending OS input. Live mode requires an explicit `LiveInputUnlock` token and an inactive kill switch. |
| `relay.bind_addr` | `127.0.0.1` | Non-loopback bind (e.g. `0.0.0.0`) is rejected unless `relay.allow_lan: true`. |
| `relay.enabled` | `false` | Relay is opt-in. |
| `relay.self_hosted_url` | `null` | Required when `relay.mode: self_hosted`; must be `https://` for non-loopback hosts. |
| `remote.enabled` | `false` | Remote control is opt-in. |
| `remote.require_session_approval` | `true` | Cannot be `false` while `remote.enabled` is true. |
| `remote.bind_addr` | `127.0.0.1` | Must stay loopback in the config schema. |
| `telemetry.*` | `false` | `crash_reports` / `anonymous_metrics` require `telemetry.enabled: true`. |
| `discord.webhook_url` | `""` | Optional; when set must be `https://` (plain `http://` rejected). Webhook delivery is disabled by default. |
| `join.private_server_link` | `""` | Optional; when set must be `https://`; redacted in exports/diagnostics. |
| `safety.dry_run_default` | `true` | UI/runtime default for new profiles. |
| `safety.enable_kill_switch` | `true` | Kill switch (default `F8`) should remain enabled. |

## Sections

### `capture`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `backend` | string | `auto` | `auto`, `mock`, `windows`, `macos`, `linux` |
| `target_fps` | int | `30` | 1–240 |
| `detection_fps` | int | `10` | 1–120 and ≤ `target_fps` |
| `dry_run` | bool | `true` | Record intents instead of injecting input |
| `allow_window_capture_fallback` | bool | `true` | Permit fallback capture method when supported |

### `vision`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `backend` | string | `color-blob` | `color-blob` (baseline/calibrated CV) or `onnx` (adapter; weights optional) |
| `min_confidence` | float | `0.55` | 0.0–1.0 |
| `max_detections_per_frame` | int | `128` | 1–1024 |
| `smoothing_frames` | int | `2` | 0–30 |
| `model_dir` | string | `models` | Non-empty; model registry manifest + optional `.onnx`/`.safetensors` weights (never `.bin`/`.pkl`) |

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
| `tracks[]` | list | example tracks in `default.yaml` | `id` (unique), `field`, `planter`, `cycle_minutes` 1–720, `loot_interval_minutes` ≤ cycle |

### `quests`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `enabled` | bool | `false` | |
| `auto_turn_in` | bool | `true` | |
| `max_active` | int | `3` | 1–10 |
| `priority` | string | `normal` | Queue ordering policy |
| `interrupt` | bool | `false` | Allow quest actions to interrupt other automation |

### `relay`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `enabled` | bool | `false` | |
| `bind_addr` | string | `127.0.0.1` | Non-loopback requires `allow_lan: true` |
| `port` | int | `39123` | ≥ 1024 |
| `allow_lan` | bool | `false` | Explicit opt-in to non-loopback binds |
| `join_policy` | string | `approval` | `open` \| `approval` \| `trusted_only` |
| `max_members` | int | `8` | 1–64 |
| `mode` | string | `local` | `internal` \| `local` \| `self_hosted` |
| `self_hosted_url` | string/null | `null` | Required for `self_hosted`; `https://` required for non-loopback hosts |
| `auto_start` | bool | `false` | Start relay on launch |
| `auto_connect` | bool | `false` | Connect to configured relay on launch |
| `mdns_discovery` | bool | `false` | Optional `_nectarpilot._tcp` announcement (LAN only) |

### `remote`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `enabled` | bool | `false` | |
| `require_session_approval` | bool | `true` | Must remain true when enabled |
| `allow_web_ui` | bool | `true` | Local dashboard preview |
| `bind_addr` | string | `127.0.0.1` | Loopback only |
| `port` | int | `39124` | ≥ 1024 |

### `telemetry`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `enabled` | bool | `false` | Master switch; off by default |
| `crash_reports` | bool | `false` | Requires `enabled: true`; local-only by design |
| `anonymous_metrics` | bool | `false` | Requires `enabled: true`; no upload implementation |

### `safety`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `dry_run_default` | bool | `true` | |
| `enable_kill_switch` | bool | `true` | |
| `kill_switch_hotkey` | string | `F8` | Non-empty |
| `max_consecutive_errors` | int | `5` | 1–100 |
| `max_actions_per_minute` | int | `600` | 1–100000 |

### `graphics`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `preferred_capture_mode` | string | `auto` | `auto`, `wgc`, `dxgi`, `bitblt`, `print_window` |
| `detection_frame_rate` | int | `10` | 1–240 |
| `roblox_fps` | int | `60` | 1–360 |
| `virtual_monitor_resolution` | string | `1920x1080` | `WIDTHxHEIGHT`, each 1–16384 |
| `ui_suspension_disabled` | bool | `false` | |
| `disable_cursor_return` | bool | `false` | |
| `memory_diagnostics_deep` | bool | `false` | |
| `linux_gpu` | string | `auto` | Non-empty |

### `hotkeys`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `start` | string | `F1` | Non-empty |
| `pause` | string | `F2` | Non-empty |
| `stop` | string | `F3` | Non-empty |
| `kill_switch` | string | `F8` | Non-empty |
| `custom_sequences` | list | `[]` | `id` (unique), `action`, `sequence` all non-empty |

### `appearance`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `theme` | string | `dark` | `dark` \| `light` \| `system` |
| `color_scheme` | string | `amber` | Non-empty |
| `always_on_top` | bool | `false` | |
| `background_opacity` | float | `0.95` | 0.1–1.0 |
| `font_family` | string | `system` | Non-empty |
| `reduced_motion` | bool | `false` | |

### `dispensers`, `kill`, `buffs`, `tools`

- `dispensers.*`: per-dispenser `{enabled, gather_tokens}` for wealth clock, blueberry, strawberry, coconut, glue, royal jelly, honeystorm, sticker printer, beesmas; `memory_match` has `{enabled, disabled_loot[], high_priority_loot[]}`.
- `kill.bug_run.*` / `kill.bosses.*`: known bugs (`ladybug`, `rhino_beetle`, `mantis`, `spider`, `scorpion`, `werewolf`) and bosses (`stump_snail`, `mondo_chick`); `min_time_secs` ≤ 3600 for bugs.
- `buffs.hq_booster`, `buffs.sticker_stack` (`stack_time_secs` 1–86400), `buffs.wind_shrine`, `buffs.hotbar`.
- `tools.jelly_tool`, `tools.server_hop` (`max_hops` ≤ 10000), `tools.vic_hop`, `tools.mondo_hop` (`loot_seconds` ≤ 600), `tools.auto_field_boost` (`boost_every_secs` 1–86400, limits ≤ 1000), `tools.rbc_gather` (`switch_threshold`/`detect_quest_after_round` ≤ 100, `max_alts_on_field` ≤ 8), `tools.tad_sync` (`glitter_lead_seconds` ≤ 600).

### `join`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `private_server_link` | string | `""` | Secret; `https://` when set; redacted in exports/diagnostics |
| `fallback_to_public_server` | bool | `true` | |
| `preferred_hive_slot` | int | `1` | 1–6 |
| `hive_claim_method` | string | `detect` | Non-empty |
| `reconnect_after_hours` | int | `0` | ≤ 168 |
| `place_id` | int | `0` | |

### `discord`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `enabled` | bool | `false` | |
| `webhook_url` | string | `""` | Secret; `https://` when set; webhook reporting disabled by default |
| `bot_prefix` | string | `"!"` | Non-empty |
| `use_slash_commands` | bool | `true` | |
| `rich_presence_enabled` | bool | `false` | |
| `include_text_in_hourly_embed` | bool | `true` | |
| `report_theme` | string | `midnight` | Non-empty |
| `allowed_user_ids` | list | `[]` | Non-empty entries |

### `diagnostics`

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `log_level` | string | `info` | `trace` \| `debug` \| `info` \| `warn` \| `error` |
| `screenshots_on_miss` | bool | `false` | Local-only PPM captures on planter miss |
| `save_quest_debug_frames` | bool | `false` | |
| `capture_trace` | bool | `false` | |

### `presets`

Named `PresetConfig` overrides (`gather`, `planters`, `quests`, `dispensers`, `kill`, `buffs`, `tools`, `join`, `discord`). Exported via `nectarpilot export-preset <name> --out <path>` with all secret fields/strings replaced by `[REDACTED]`; sanitized output can be re-imported with `import_preset_yaml`.

## AI movement profiles (`config/profiles/*.yaml`)

Five clean-room built-ins are embedded and also present as YAML:

| Profile id | Display name | Notes |
| --- | --- | --- |
| `blue` | Blue Gather (Default) | Blue-hive balanced gather |
| `blue_eco` | Blue Eco Gather (Default) | Lower travel threshold/penalty, eco mode |
| `red` | Red Gather (Default) | Red-hive gather, flame heat gating |
| `mixed` | Mixed Gather (Default) | Mixed-hive balanced weights |
| `all_hives` | Gather (All Hives) | Hive-agnostic profile with pattern rules for field types |

Profiles are validated by `validate_profile` and identified by a SHA-256 content hash (`profile_content_hash`). The engine reloads profiles live from disk and emits a `ProfileReloaded` event with the new hash.

## Pattern plans and Lua patterns

Declarative YAML plans live in `config/patterns/forage_loop.yaml`. Sandboxed Lua 5.4 patterns live in `config/patterns/lua/*.lua` (13 built-ins: `pine_tree`, `blue_flower`, `bamboo`, `pepper`, `rose`, `cactus`, `clover`, `spider`, `pumpkin`, `sunflower`, `coconut`, `mountain`, `squares_drift`). Validate with:

```powershell
cargo run -p nectarpilot-cli -- validate-pattern config/patterns/forage_loop.yaml
cargo run -p nectarpilot-cli -- lua-check config/patterns/lua/pine_tree.lua --json
```

YAML step types: `move_to`, `walk_to`, `key`, `sleep`, `set_yaw`, `jump`, `repeat`, `status`. Limits (overridable per plan): `max_steps: 256`, `max_repeat: 64`, `max_sleep_ms: 10000`, `max_depth: 4`.

Lua patterns run under static admission checks (no `os`, `io`, `package`, `debug`, `require`, `dofile`, `loadfile`, `loadlib`, `collectgarbage`, `string.dump`, `newproxy`) and runtime budgets (`LuaBudget`: 100k instructions, 512 steps, 10s max sleep, 2s wall-clock, 8 MB memory, recursion depth 256). All steps are re-validated in Rust before use.
