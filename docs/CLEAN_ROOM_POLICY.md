# Clean-Room Policy

NectarPilot is an original, MIT-licensed, clean-room implementation. Every line of code, UI, configuration, pattern, and documentation in this repository must be written from scratch or derived only from public, permissively licensed sources.

## Rules for contributors

1. **No proprietary material.** Do not read, copy, embed, decrypt, or reference code, assets, fonts, images, configurations, keys, model weights, patterns, or extracted bundles from any proprietary macro or reverse-engineering directory.
2. **No vendor identifiers.** Repository files must not contain proprietary product names, domains, DLL names, or account-server URLs. `scripts/clean_room_audit.py` enforces this with zero allowlist exceptions.
3. **No opaque blobs.** Do not commit `.bin` model/dataset blobs. Only plain `.onnx` and `.safetensors` files with a permissive license, model card, and SHA-256 manifest entry are accepted (see [`../models/README.md`](../models/README.md)).
4. **No copied UI or assets.** The React 19 + TypeScript UI in `ui/` and the static preview in `ui/dashboard/` are original work and ship no external CDN assets.
5. **No injection or anti-cheat evasion.** NectarPilot uses public OS screen-capture and input APIs only. No process memory access, DLL injection, game-file modification, or bypass capability.
6. **No hidden data flows.** Telemetry, crash uploads, webhook reporting, LAN relay, and remote control are all disabled by default. Model files are validated by license allowlist, extension allowlist, safe path resolution, and SHA-256 verification before use.

## Automated audit

Run the clean-room and security audit before every commit or pull request:

```powershell
python scripts/clean_room_audit.py
```

The script scans every tracked text file (case-insensitive) for prohibited proprietary identifiers, fails on any `.bin` file outside build/dependency folders, and checks the UI for external CDN URLs or plain `http://` script/link assets. It exits `0` only when the report shows `0 violations`.

Also run the relative-link checker:

```powershell
python scripts/check_links.py
```

## Model and pattern provenance

- Built-in Lua gather patterns under `config/patterns/lua/` are original clean-room patterns.
- Built-in AI movement profiles under `config/profiles/` are original data files.
- Any third-party model must document its SPDX license (permissive allowlist only: `MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `CC0-1.0`, `CC-BY-4.0`, `Unlicense`, `ISC`), provenance, and evaluation metrics in a model card.

## Reporting violations

If you believe repository content violates this policy, open a private security advisory as described in [`../SECURITY.md`](../SECURITY.md).
