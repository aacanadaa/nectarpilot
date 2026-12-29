# NectarPilot

**Open-source, local-first Bee Swarm Simulator macro — clean-room, modular, and free for everyone.**

> **Status: M0 developer preview / scaffold.** NectarPilot is a clean-room Rust workspace with a design spec, deterministic core crates, a dry-run CLI, and a static dashboard preview. Native capture/input backends and trained vision models are planned for M1–M2. Nothing in this repo connects to Roblox, injects input, or touches game files.

## Why NectarPilot?

- **Free and open.** No paid tiers, no license keys, no account servers, no paywalled "Pro" features. Everything in the roadmap is open source under MIT.
- **Local-first.** Screen capture, vision, decisions, schedules, and input stay on your machine. No telemetry or cloud dependency by default.
- **Safe by default.** Dry-run mode, loopback-only services, remote control off, LAN relay off unless explicitly enabled, allowlisted relay commands, and strict pattern budgets.
- **Explainable.** Token scoring and scheduling are transparent, testable algorithms — not opaque black boxes.
- **Clean-room.** Original code, original UI, original configs. No proprietary assets, weights, or code copied from other macros.

## Quick start

Requires **Rust stable** (1.80+). No Go, Node, or Python is required for the core scaffold.

```powershell
# Run the test suite (34+ tests)
cargo test --workspace

# Inspect build/safety/backend status
cargo run -p nectarpilot-cli -- doctor

# Validate the sample config and pattern
cargo run -p nectarpilot-cli -- validate-config config/default.yaml
cargo run -p nectarpilot-cli -- validate-pattern config/patterns/forage_loop.yaml

# Synthetic vision + scoring dry-run (no screen capture, no OS input)
cargo run -p nectarpilot-cli -- simulate --ticks 12

# Sample planter schedule, in-memory relay policy demo, dashboard path
cargo run -p nectarpilot-cli -- plan --horizon-minutes 240
cargo run -p nectarpilot-cli -- relay-demo
cargo run -p nectarpilot-cli -- dashboard-path

# Build or open the static dashboard preview
python -m http.server 8787 --directory ui/dashboard
# then open http://127.0.0.1:8787/
```

## What exists in M0

| Area | Status |
| --- | --- |
| Clean-room design spec & roadmap | ✅ [`docs/DESIGN_SPEC.md`](docs/DESIGN_SPEC.md), [`docs/ROADMAP.md`](docs/ROADMAP.md) |
| Config schema + validation + safe defaults | ✅ `crates/nectarpilot-core` |
| Buff-aware, explainable token scorer | ✅ `crates/nectarpilot-core` |
| Planter timeline scheduler (greedy M0) | ✅ `crates/nectarpilot-core` |
| Stall watchdog primitive | ✅ `crates/nectarpilot-core` |
| Color-blob baseline detector + synthetic scene | ✅ `crates/nectarpilot-vision` |
| Capture/input traits + dry-run/mock backends | ✅ `crates/nectarpilot-platform` |
| Declarative pattern plans with hard limits | ✅ `crates/nectarpilot-script` |
| In-memory relay hub + policies + allowlisted commands | ✅ `crates/nectarpilot-relay` |
| CLI (`doctor`, `validate-config`, `simulate`, `plan`, …) | ✅ `crates/nectarpilot-cli` |
| Static local dashboard preview | ✅ [`ui/dashboard`](ui/dashboard/) |
| Native Windows/macOS/Linux capture + input | 🚧 M1 |
| ONNX detector + OCR adapters, dataset/model licensing | 🚧 M2 |
| Sandboxed Lua 5.4 patterns | 🚧 M2 |
| Gather, planters, quests, memory match, hops, relay transport | 🚧 M3–M4 |

## Repository layout

```text
crates/
  nectarpilot-core/       config, domain model, scoring, planter scheduler, watchdog
  nectarpilot-vision/     RgbFrame, color-blob detector, synthetic scene, Detector trait
  nectarpilot-platform/   CaptureBackend/InputBackend traits, mock capture, dry-run input
  nectarpilot-script/     declarative pattern plans + limit validation + expansion
  nectarpilot-relay/      relay protocol, join policies, in-memory hub, command allowlist
  nectarpilot-cli/        `nectarpilot` command-line interface + integration tests
config/
  default.yaml            safe defaults (dry-run on, telemetry off, remote off, loopback only)
  patterns/forage_loop.yaml
ui/dashboard/             dependency-free HTML/CSS/JS control-panel preview
docs/                     design spec, architecture, roadmap, clean-room policy, safety, etc.
.github/                  CI workflow and issue/PR templates
scripts/                  docs link checker
```

## Documentation

- [`docs/DESIGN_SPEC.md`](docs/DESIGN_SPEC.md) — product, architecture, subsystem specs, security/privacy model, milestones, acceptance criteria.
- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — crate map and data flow as implemented in M0.
- [`docs/CLEAN_ROOM_POLICY.md`](docs/CLEAN_ROOM_POLICY.md) — what contributors may and may not contribute.
- [`docs/FEATURE_PARITY.md`](docs/FEATURE_PARITY.md) — community parity goals in functional terms.
- [`docs/CONFIGURATION.md`](docs/CONFIGURATION.md) — configuration reference and safety defaults.
- [`docs/VISION_AND_OCR.md`](docs/VISION_AND_OCR.md) — detection/OCR adapter plan, datasets, and model licensing.
- [`docs/ROADMAP.md`](docs/ROADMAP.md) — M0–M5 milestones.
- [`docs/SAFETY_AND_ETHICS.md`](docs/SAFETY_AND_ETHICS.md) — account risk, game/OS terms, responsible use.
- [`docs/RELEASE.md`](docs/RELEASE.md) — versioning, checksums, signed releases, SBOM.
- [`CONTRIBUTING.md`](CONTRIBUTING.md), [`SECURITY.md`](SECURITY.md), [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md), [`DISCLAIMER.md`](DISCLAIMER.md).

## Safety and legal notice

NectarPilot is an independent community project and is **not affiliated with, endorsed by, or sponsored by** Roblox Corporation, the developers of Bee Swarm Simulator, or any other macro product. Automating gameplay may violate Roblox or game terms and can result in account restrictions or bans. Use at your own risk. NectarPilot does not inject into Roblox, modify game files, circumvent anti-cheat, or include any bypass/exploit capability.

Read [`DISCLAIMER.md`](DISCLAIMER.md) and [`docs/SAFETY_AND_ETHICS.md`](docs/SAFETY_AND_ETHICS.md) before using or contributing.

## Contributing

Contributions are welcome — code, docs, tests, dataset tooling, and UI/UX. Read [`CONTRIBUTING.md`](CONTRIBUTING.md) and [`docs/CLEAN_ROOM_POLICY.md`](docs/CLEAN_ROOM_POLICY.md) first. We do not accept code, assets, model files, or configuration copied from proprietary macros.

## License

Code and documentation are licensed under the [MIT License](LICENSE), unless a file states otherwise. Third-party dependencies and future models retain their own licenses; every model added to the repo must include a model card and compatible license.
