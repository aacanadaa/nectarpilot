# NectarPilot

**Open-source, local-first Bee Swarm Simulator macro — clean-room, modular, and free for everyone.**

> **Status: complete Wave 4 workspace (v0.1.0).** NectarPilot is a clean-room Rust workspace with a Tauri v2 desktop shell entrypoint, a loopback IPC/Studio/Remote/MCP server, a full automation engine, a sandboxed Lua 5.4 pattern engine, native Windows capture/input backends, a React 19 + TypeScript multi-window UI, and end-to-end verification and security regression suites. Nothing injects into Roblox, reads game memory, modifies game files, or bypasses anti-cheat.

## Why NectarPilot?

- **Free and open.** No paid tiers, no license keys, no account servers, no paywalled "Pro" features. Everything is MIT-licensed.
- **Local-first.** Screen capture, vision, decisions, schedules, and input stay on your machine. Zero telemetry and zero cloud dependency by default.
- **Safe by default.** Dry-run mode, loopback-only services, remote control off, LAN relay off unless explicitly enabled, allowlisted relay commands, ChaCha20-Poly1305 AEAD relay framing, kill switch, and strict Lua pattern budgets.
- **Explainable.** Token scoring, movement profiles, planter schedules, and quest queues are transparent, data-driven algorithms — not opaque black boxes.
- **Clean-room.** Original code, original UI, original configs, and a model registry that rejects proprietary/copyleft licenses, opaque `.bin`/`.pkl` files, path traversal, and SHA-256 mismatches. See [`docs/CLEAN_ROOM_POLICY.md`](docs/CLEAN_ROOM_POLICY.md).

## Quick start

Requires **Rust stable** (1.80+), **Node.js 20+** with **pnpm 9+** for the UI, and **Python 3.10+** for the audit scripts. The core workspace builds without Python.

```powershell
# Run the full Rust test suite (unit + integration + e2e + security suites)
cargo test --workspace

# Build the E2E and security regression suites specifically
cargo test -p nectarpilot-e2e

# Inspect build/safety/backend status
cargo run -p nectarpilot-cli -- doctor
cargo run -p nectarpilot-cli -- doctor --json

# Validate the sample config and pattern, or write a default config
cargo run -p nectarpilot-cli -- validate-config config/default.yaml
cargo run -p nectarpilot-cli -- config-init --path my-config.yaml
cargo run -p nectarpilot-cli -- validate-pattern config/patterns/forage_loop.yaml

# Validate and expand a sandboxed Lua 5.4 pattern
cargo run -p nectarpilot-cli -- lua-check config/patterns/lua/pine_tree.lua --json

# Synthetic vision + scoring + engine dry-run (no screen capture, no OS input)
cargo run -p nectarpilot-cli -- simulate --ticks 12
cargo run -p nectarpilot-cli -- run --dry-run --ticks 12 --record out\gather.jsonl
cargo run -p nectarpilot-cli -- replay out\gather.jsonl --max-ticks 12 --json

# Planter schedule preview (legacy planner or Planter Studio solver)
cargo run -p nectarpilot-cli -- plan --horizon-minutes 240 --studio

# In-memory relay policy demo, dashboard path, capture/calibration dry-run
cargo run -p nectarpilot-cli -- relay-demo
cargo run -p nectarpilot-cli -- dashboard-path
cargo run -p nectarpilot-cli -- calibrate --mock --json
cargo run -p nectarpilot-cli -- capture --dry-run --json

# Loopback IPC/collaboration server config checks, diagnostics, preset export
cargo run -p nectarpilot-cli -- serve --check
cargo run -p nectarpilot-cli -- serve --mcp --check
cargo run -p nectarpilot-cli -- relay-server --check
cargo run -p nectarpilot-cli -- diagnostics --out out\diagnostics.json
cargo run -p nectarpilot-cli -- export-preset Default --out out\preset.yaml
```

### UI and desktop shell

```powershell
# Install locked UI dependencies, typecheck, test, and build the SPA into ui/dist
pnpm --dir ui install --frozen-lockfile
pnpm --dir ui run typecheck
pnpm --dir ui run test
pnpm --dir ui run build

# Run the Tauri v2 desktop shell entrypoint (loads ui/dist + loopback IPC)
cargo run -p nectarpilot-desktop

# Optional: static preview dashboard without Node
python -m http.server 8787 --directory ui/dashboard
```

### Clean-room and link audits

```powershell
python scripts/clean_room_audit.py
python scripts/check_links.py
```

## Workspace layout (10 units + E2E)

| Unit | Path | Responsibility |
| --- | --- | --- |
| `nectarpilot-core` | `crates/nectarpilot-core` | Config schema/validation, reactive path store, atomic persistence + corrupt-file quarantine, presets + secret redaction, 67-class token taxonomy, curves, AI movement profiles (5 built-ins), explainable priority scorer, planters solver, statistics, accounts, watchdogs |
| `nectarpilot-vision` | `crates/nectarpilot-vision` | `RgbFrame`, color-blob baseline detector, calibrated HSV/RGB + template detector, ONNX runtime adapter (`DirectML -> CUDA -> CPU` fallback, crash guard), YOLO/CenterNet/heatmap/tile decoders, model registry (SPDX + path + SHA-256 gates), IoU tracker, pure-Rust 5x7 glyph OCR + Windows OCR, backpack/quest/inventory/memory-match analyzers, deterministic synthetic fixtures |
| `nectarpilot-platform` | `crates/nectarpilot-platform` | `CaptureBackend`/`InputBackend` traits, `StaticCapture`, `DryRunInput`; native Windows GDI/DXGI capture, `SendInput` input behind `LiveInputUnlock` + kill switch, global hotkeys, Credential Manager vault, window discovery/launcher; documented macOS/Linux stubs |
| `nectarpilot-script` | `crates/nectarpilot-script` | Declarative YAML pattern plans + bounded expansion; sandboxed Lua 5.4 engine (mlua vendored) with static admission checks and instruction/step/sleep/wall-clock/memory budgets; pattern library + hot reload; `GatherRecording` JSONL and path test suites |
| `nectarpilot-relay` | `crates/nectarpilot-relay` | Relay protocol + policy hub (join policies, roles, bans, allowlisted commands), in-process `InternalRelay`, loopback-by-default AEAD TCP relay (HKDF-SHA256 + ChaCha20-Poly1305, authenticated handshake, anti-replay), embeddable self-hosted HTTP/WS relay |
| `nectarpilot-engine` | `crates/nectarpilot-engine` | Master `AutomationEngine` state machine; AI gather controller (live profile reload, idle patrol, sprinkler returns, drift compensation, Lua fallback); field router (hive/cannon + 17 fields); planter executor; quests, inventory scanner, collect scheduler, memory match solver, server/Vic/Mondo hops, RBC, TADSync with AFB conflict suppression, boosts, hotbar, auto-jelly, session tracker + redacted reports + opt-in webhooks |
| `nectarpilot-ipc` | `crates/nectarpilot-ipc` | Loopback HTTP/WS IPC server (10 RPC namespaces, `/ws/state` reactive sync, static UI with strict CSP), Profile Studio live `/link` WebSocket, approval-gated remote view/control with audit log, opt-in MCP server (7 tools) |
| `nectarpilot-cli` | `crates/nectarpilot-cli` | `nectarpilot` binary with doctor, validation, simulation, planning, engine run/replay, Lua check, calibrate/capture, serve/relay-server checks, preset export, diagnostics |
| `nectarpilot-desktop` | `crates/nectarpilot-desktop` | Tauri v2 desktop shell (Windows-first, loads `ui/dist`, loopback IPC sidecar, strict CSP) |
| `nectarpilot-e2e` | `crates/nectarpilot-e2e` | End-to-end synthetic automation suite and comprehensive security regression suite |
| `ui/` | `ui/` | React 19 + TypeScript + Vite multi-window SPA (`/?window=dashboard|relay|studio`), no external CDN assets; static dependency-free dashboard preview in `ui/dashboard/` |

Supporting directories: `config/` (safe `default.yaml`, 5 AI movement profiles, 13 clean-room Lua patterns + YAML plan), `models/` (model registry documentation and manifest schema, no committed weights), `docs/`, `scripts/` (`clean_room_audit.py`, `check_links.py`), `.github/` (CI workflow + issue/PR templates).

## Security defaults

| Area | Default | Enforcement |
| --- | --- | --- |
| Capture / input | Dry-run | `capture.dry_run: true`, `DryRunInput` records actions; live input requires `LiveInputUnlock` + inactive kill switch (`F8`) |
| IPC / MCP | Loopback only | Refuses non-loopback binds; 256-bit bearer token required; strict `Host`/`Origin` checks; disallowed origins get `403`; static UI carries strict CSP |
| Relay | Off / loopback | Non-loopback bind refused unless `relay.allow_lan: true`; AEAD handshake + anti-replay; commands allowlisted; banned identities denied |
| Remote control | Off | `remote.enabled: false`; per-session host approval; `view` is read-only; `control` blocks `remote.*`, `safety.*`, `relay.allow_lan`, and secret paths; append-only audit log with secret redaction |
| Telemetry / webhooks | Off | Telemetry sub-switches require master opt-in; webhook reporting disabled by default, HTTPS Discord hosts only, payloads scrubbed |
| Lua patterns | Sandboxed | No `os`/`io`/`package`/`debug`/`dofile`/`loadfile`/`string.dump`; instruction, step, sleep, wall-clock, recursion, and memory budgets |
| Models | Allowlist | SPDX permissive licenses only; `.onnx`/`.safetensors` only; no `.bin`/`.pkl`; path traversal blocked; SHA-256 verified before load |
| Persistence | Atomic + quarantine | Temp file + `sync_all` + rename; corrupt YAML/JSON moved to `<name>.corrupt-<ts>` |
| Secrets | Redacted | Preset exports, diagnostics, report previews, remote audit entries, and logs scrub Discord tokens/webhooks, bearer tokens, private server links, and `.ROBLOSECURITY` cookies |

## Configuration

See [`docs/CONFIGURATION.md`](docs/CONFIGURATION.md) and [`config/default.yaml`](config/default.yaml). Strict YAML validation (`deny_unknown_fields`, `schema_version: 1`) rejects unsafe combinations such as non-loopback relay without `allow_lan`, remote control without session approval, and telemetry sub-switches without the master switch.

## Documentation

- [`docs/DESIGN_SPEC.md`](docs/DESIGN_SPEC.md) — product, architecture, subsystem specs, security/privacy model, milestones, acceptance criteria.
- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — implemented crate graph, protocols, data flow, and extension points.
- [`docs/ARCHITECTURE_CONTRACT.md`](docs/ARCHITECTURE_CONTRACT.md) — canonical cross-crate contract (traits, DTOs, wire protocols).
- [`docs/FEATURE_PARITY.md`](docs/FEATURE_PARITY.md) — community parity goals and implementation status.
- [`docs/CONFIGURATION.md`](docs/CONFIGURATION.md) — full configuration reference and safety rules.
- [`docs/VISION_AND_OCR.md`](docs/VISION_AND_OCR.md) — vision/OCR stack, model registry, datasets, and licensing.
- [`docs/ROADMAP.md`](docs/ROADMAP.md) — milestones M0–M5.
- [`docs/CLEAN_ROOM_POLICY.md`](docs/CLEAN_ROOM_POLICY.md) — clean-room rules and automated audit.
- [`docs/SAFETY_AND_ETHICS.md`](docs/SAFETY_AND_ETHICS.md) — account risk, game/OS terms, responsible use.
- [`docs/RELEASE.md`](docs/RELEASE.md) — versioning, checksums, signed releases, SBOM.
- [`CONTRIBUTING.md`](CONTRIBUTING.md), [`SECURITY.md`](SECURITY.md), [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md), [`DISCLAIMER.md`](DISCLAIMER.md).

## Safety and legal notice

NectarPilot is an independent community project and is **not affiliated with, endorsed by, or sponsored by** Roblox Corporation, the developers of Bee Swarm Simulator, or any other macro product. Automating gameplay may violate Roblox or game terms and can result in account restrictions or bans. Use at your own risk. NectarPilot does not inject into Roblox, modify game files, circumvent anti-cheat, or include any bypass/exploit capability.

Read [`DISCLAIMER.md`](DISCLAIMER.md) and [`docs/SAFETY_AND_ETHICS.md`](docs/SAFETY_AND_ETHICS.md) before using or contributing.

## Contributing

Contributions are welcome — code, docs, tests, dataset tooling, and UI/UX. Read [`CONTRIBUTING.md`](CONTRIBUTING.md) and [`docs/CLEAN_ROOM_POLICY.md`](docs/CLEAN_ROOM_POLICY.md) first, then run `cargo test --workspace`, `pnpm --dir ui run test`, `python scripts/clean_room_audit.py`, and `python scripts/check_links.py`. We do not accept code, assets, model files, or configuration copied from proprietary macros.

## License

Code and documentation are licensed under the [MIT License](LICENSE), unless a file states otherwise. Third-party dependencies and future models retain their own licenses; every model added to the repo must include a model card and compatible license.
