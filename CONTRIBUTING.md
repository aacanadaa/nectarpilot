# Contributing to NectarPilot

Thanks for helping build a free, open, local-first macro! We welcome code, docs, tests, design feedback, datasets, and model tooling.

## Ground rules

1. **Clean-room only.** Read [`docs/CLEAN_ROOM_POLICY.md`](docs/CLEAN_ROOM_POLICY.md) before contributing. Do not copy code, assets, models, datasets, configs, or keys from any other macro or proprietary app.
2. **Open and free forever.** No paid tiers, license checks, account servers, or closed-source modules.
3. **Safety defaults are sacred.** Keep telemetry off, remote control off, loopback-only networking, dry-run defaults, input budgets, and kill switch behavior unless a design discussion explicitly approves a safe change.
4. **Be respectful.** Follow [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md).

## Development setup

- Rust stable (1.80+). Install via [rustup](https://rustup.rs/).
- Optional: Python 3.10+ for `scripts/check_links.py`.
- No game installation or account is needed for tests.

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python scripts/check_links.py
cargo run -p nectarpilot-cli -- doctor
```

## What to work on

- Issues tagged `good first issue`, `M1`, `M2`, `docs`, `vision`, `relay`, `ui`.
- See [`docs/ROADMAP.md`](docs/ROADMAP.md) and [`docs/FEATURE_PARITY.md`](docs/FEATURE_PARITY.md).
- Good first contributions: synthetic-scene generators, scoring/profile tests, planter scheduler improvements, pattern examples, docs, accessibility improvements, static dashboard polish.

## Pull request checklist

- [ ] `cargo fmt --all -- --check` passes.
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passes.
- [ ] `cargo test --workspace` passes.
- [ ] `python scripts/check_links.py` passes (if docs changed).
- [ ] Tests cover new logic (unit tests preferred; synthetic data only).
- [ ] No game assets, proprietary code, keys, or copied material.
- [ ] No new network calls enabled by default; new config fields validated and documented.
- [ ] Docs updated (`docs/CONFIGURATION.md`, `docs/DESIGN_SPEC.md`, etc.).
- [ ] Commits include `Signed-off-by` (`git commit -s`).

## Commit style

Conventional commits are appreciated: `feat(core): ...`, `fix(vision): ...`, `docs: ...`, `test: ...`, `chore: ...`.

## Design proposals

For larger changes (new automation module, transport, scripting language, UI shell), open a design issue or draft PR with:

- Problem and user need
- Proposed design and alternatives
- Safety/security impact (defaults, permissions, budgets)
- Testing and rollout plan
- Clean-room provenance statement

## Adding models or datasets

Every model/dataset contribution requires:

- `LICENSE` and `MODEL_CARD.md` (source, license, training data provenance, metrics, limitations).
- No personal data, player names, chat logs, or account identifiers.
- SHA-256 checksums and deterministic preprocessing notes.
- Maintainer license review before merge.

## Reporting bugs / security issues

- Regular bugs: GitHub issue using the bug template (include version, OS, config snippet, expected/actual, logs with secrets removed).
- Security vulnerabilities: follow [`SECURITY.md`](SECURITY.md), not public issues.
