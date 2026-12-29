# Security Policy

## Supported versions

NectarPilot is pre-1.0 (M0 developer preview). Security fixes target the `main` branch until versioned releases begin.

## Reporting a vulnerability

Please **do not** open a public issue for security vulnerabilities. Use GitHub's **private vulnerability reporting / Security Advisory** on the repository, or contact the maintainers privately if that is unavailable.

Include:

- Affected component/version and platform.
- Reproduction steps or proof-of-concept (local/offline only).
- Impact assessment (confidentiality, integrity, availability, safety).
- Suggested fix if known.

We aim to acknowledge within 72 hours and will coordinate disclosure. Please do not test against other users' accounts, public servers, or third-party systems.

## Security model and defaults

- Remote control and LAN relay are **off by default**; loopback bind is enforced unless explicitly opted out.
- Telemetry/crash upload is **off by default** and no upload code exists in M0.
- Dry-run mode is default; live input requires explicit unlock.
- No license bypass, injection, anti-cheat evasion, or game-file modification will be accepted.
- Relay commands are allowlisted; pattern plans enforce step/repeat/depth/sleep budgets.

## Out of scope

- Vulnerabilities requiring a compromised OS/administrator or debugger access to the user's own machine.
- Game-account bans or ToS enforcement outcomes.
- Third-party dependencies themselves (report upstream, but tell us if it affects NectarPilot).
- Features we explicitly refuse to implement (see [`DISCLAIMER.md`](DISCLAIMER.md) and [`docs/CLEAN_ROOM_POLICY.md`](docs/CLEAN_ROOM_POLICY.md)).
