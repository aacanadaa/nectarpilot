# Release Process

Target: trustworthy, reproducible, open builds for Windows, macOS, and Linux. M0 is a source-only developer preview; signed binaries start with M5 (or earlier nightlies once M1 is usable).

## Versioning

- Semantic Versioning: `MAJOR.MINOR.PATCH`.
- Pre-1.0 milestones use `0.x.0` (e.g., `0.1.0` = M0 scaffold, `0.2.0` = M1 Windows MVP, `0.3.0` = M2, `0.4.0` = M3, `0.5.0` = M4, `1.0.0` = M5).
- Config schema version is independent (`schema_version: 1`); breaking config changes bump it and include a migration note.

## Checklist before a release

1. `cargo fmt --all -- --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`
4. `python scripts/check_links.py`
5. `python scripts/index_evidence.py` (if docs structure changed; ensure links pass)
6. `cargo deny check` / dependency audit (once configured; no known high-severity advisories)
7. Verify no models/assets with unclear licenses; update model cards.
8. Update `CHANGELOG.md` and version in `Cargo.toml` workspace.
9. Confirm clean-room checklist: no copied proprietary code/assets/models/configs/secrets.

## Artifacts and integrity

- **Source:** signed git tag (`git tag -s vX.Y.Z`) pushed to the official repository.
- **Binaries (M1+):** Windows Authenticode, macOS Developer ID + notarization, Linux repo/package signatures. Never ship unsigned "official" binaries.
- **Checksums:** publish `SHA256SUMS` alongside every release.
- **SBOM:** CycloneDX or SPDX SBOM generated in CI.
- **Reproducibility:** document toolchain versions (`rust-toolchain.toml`) and build commands; compare hashes across two clean CI runs where feasible.
- **No hidden downloads:** installers must not fetch/execute unreviewed binaries at runtime.

## CI

`.github/workflows/ci.yml` runs formatting, clippy, tests (Linux, Windows, macOS matrix once native crates exist), docs link check, and a clean-room/fixture check. CI never connects to Roblox or executes live automation.

## Release notes

Include: highlights, breaking config changes, new safety defaults, known issues, model/dependency license changes, and SHA-256 checksums.
