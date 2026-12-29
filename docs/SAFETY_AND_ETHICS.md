# Safety and Ethics

NectarPilot is a community tool for game automation. It should be transparent, safe by default, and respectful of other users and platforms.

## Account and platform risk

- Automating Roblox gameplay may violate Roblox's terms or game rules. Account warnings, suspensions, or permanent bans are possible even when using tools that only capture the screen and send normal input.
- NectarPilot does not inject into Roblox, read/write game memory, modify game files, bypass anti-cheat, or hide itself. It uses ordinary screen capture and input APIs.
- You are responsible for deciding whether to use automation, for following platform terms, and for any consequences.

## Safety features (defaults)

| Protection | Default | Notes |
| --- | --- | --- |
| Dry-run | On | Inputs are recorded, not sent |
| Kill switch | On (`F8`) | Stops automation immediately |
| Remote control | Off | Requires explicit enable + per-session approval |
| LAN relay | Off | Loopback only unless `allow_lan: true` |
| Telemetry / crash upload | Off | Local logs only |
| Input/error budgets | On | Caps actions/min and consecutive errors |
| Pattern limits | On | Steps, repeats, depth, sleep caps |
| Relay command allowlist | On | Only safe coordination commands accepted |

## Responsible use

- Do not use NectarPilot on accounts you cannot afford to lose; test with dry-run first.
- Do not run multiple accounts in ways that disrupt other players or public servers.
- Do not share configs containing private information; presets should be sanitized before export.
- Do not disguise the tool as another product or use another project's branding/assets.
- Do not add hidden collection, remote code execution, or unapproved network calls.

## What the project will not add

- Anti-cheat evasion, process injection, game-file patching, memory tampering.
- License/DRM bypass or paid-tier cracking.
- Telemetry, crash dumps, or frame uploads enabled by default.
- Unapproved remote control, hidden persistence, or always-on background services.
- Dark patterns, paid feature gates, or account servers.

## Reporting safety issues

Open a private security advisory (see [`../SECURITY.md`](../SECURITY.md)) or contact maintainers if you find a vulnerability, privacy leak, or abuse risk. For ordinary bugs, use GitHub issues.
