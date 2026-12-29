# Community Feature Parity Goals

This document lists the capabilities the community wants in an open-source Bee Swarm Simulator macro, described as original functional requirements. It is **not** a copy of any product's internals. Every item is intended to be free, local-first, and implemented from scratch in NectarPilot.

Status legend: ✅ M0 scaffold exists · 🚧 planned · 💡 idea/help wanted.

| Area | Capability | Target | Status / notes |
| --- | --- | --- | --- |
| Capture | Window/region capture at 10–30 FPS, backend selection, dry-run | M1 | 🚧 traits + mock exist; native Windows first |
| Input | Mouse/keyboard with safety unlock, budgets, kill switch | M1 | 🚧 dry-run recorder exists |
| Vision | Fast token/sprinkler/boss/loot detectors | M2 | 🚧 color-blob baseline; ONNX adapter next |
| Vision | Local OCR for inventory, quests, menus | M2 | 🚧 adapter planned; permissive/licensed model required |
| AI Gather | Profile-driven target scoring with buff multipliers | M0+ | ✅ scorer/profiles exist; live loop M1 |
| AI Gather modes | Blue / Red / Mixed / Eco / Ultra profiles | M1–M3 | ✅ profile modes in core; tuning + live loop next |
| Anti-stuck | No-progress watchdog, capture recovery, pause/stop | M0+ | ✅ detector primitive exists; runtime integration M1 |
| Planters | Planter inventory scan, auto-placement, harvest, loot schedule | M3 | ✅ scheduler preview; execution M3 |
| Quests | Quest log OCR, task selection, turn-in, skip lists | M3 | 🚧 |
| Dispensers | Memory Match, free item claims, timed interactions | M3 | 🚧 |
| Bug runs | Field-aware bug targeting, loot pickup, death detection | M3 | 🚧 |
| Server coordination | Server hop helpers, join timeout handling, role assignment | M3 | 🚧 |
| Multi-account | Roles (main/search/fuzzy/passive/alt…), field redirects, approvals | M0+M4 | ✅ in-memory relay policy; transport M4 |
| Scripting | Declarative patterns with strict limits | M0 | ✅ implemented + tested |
| Scripting | Sandboxed Lua 5.4 API, dry-run preview, budgets | M2 | 🚧 |
| Configuration | YAML config + validation + presets, sanitized export | M0–M1 | 🚧 config core done; presets/UI M1 |
| Dashboard | Local overview, detection feed, planter timeline | M0 preview | ✅ static preview; live data M1+ |
| Remote view | Opt-in, approval-gated, local/self-hosted, view vs control | M4 | 🚧 off by default; design in spec |
| Privacy | Zero telemetry by default; local-only diagnostics | M0 | ✅ defaults + tests; no upload code |
| Cross-platform | Windows, macOS, Linux/Sober | M1/M4 | 🚧 Windows first |
| Accessibility | Keyboard nav, focus states, contrast, reduced motion | M1+ | 🚧 static preview has semantic HTML/focusable controls |
| Internationalization | Externalized UI strings, community translations | M2+ | 💡 help wanted |

## Explicitly out of scope

- Paid tiers, license keys, account servers, or feature gating.
- Copying any existing macro's code, assets, UI, models, datasets, or branding.
- Roblox injection, memory access, anti-cheat bypass, or game-file modification.
- Unattended remote access without per-session host approval.

## Community wishlist

Open an issue with a concrete user need and acceptance criteria. Good first contributions: synthetic-scene detectors, planter scheduling algorithms, pattern examples, docs, accessibility, and tests.
