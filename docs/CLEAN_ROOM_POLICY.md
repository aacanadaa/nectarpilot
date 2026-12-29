# Clean-Room Policy

NectarPilot is a **clean-room** open-source project. We want everyone to be able to study, use, and improve it without redistributing anyone else's proprietary work.

## What you may contribute

- Original source code, tests, docs, diagrams, icons, and UI designs created by you and licensed under MIT (or a compatible license for third-party dependencies).
- Behavior specifications and UX requirements written in your own words, based on publicly available documentation and observable user-facing behavior.
- Publicly licensed models/datasets with clear provenance, license file, and model card (see [`VISION_AND_OCR.md`](VISION_AND_OCR.md)).
- Bug reports, feature requests, logs/screenshots that **you** created and that contain no third-party secrets or proprietary assets.

## What you must not contribute

- Source code, decompiled code, scripts, configs, or data copied or extracted from another macro, including its frontend bundles, Lua patterns, model files, or datasets.
- Images, icons, fonts, themes, sounds, or branding from another app.
- Model weights, decrypted model files, license keys, tokens, or authentication material from another product.
- Links to or instructions for bypassing licensing, payments, anti-cheat, or access controls.
- Anti-cheat evasion, process injection, memory tampering, or game-file patching techniques.

## How to propose a feature

Describe the **user need and behavior** in an issue:

> "When the backpack is nearly full, the user needs an alert and a configurable return-to-hive action. Settings: threshold percent, sound/toast, optional repeat interval."

Do not submit "here is another macro's config/schema/code — copy it." Maintainers may rewrite or reject contributions that risk tainting the clean-room boundary.

## Using reverse-engineering observations

Independent interoperability research and public documentation can inform **requirements** (for example, "users expect a scheduling timeline for planters"). If you rely on observations of existing software:

1. Write only your own high-level description of needed behavior.
2. Do not copy identifiers, strings, assets, code structure, or internal protocols verbatim.
3. Do not include keys, tokens, encrypted blobs, or extracted assets.
4. When in doubt, open an issue for maintainer review before submitting code.

## Review checklist for maintainers

- [ ] No copied/extracted third-party code, assets, models, or configs.
- [ ] New dependencies and models have compatible licenses recorded.
- [ ] No secrets, credentials, or personal data.
- [ ] No bypass/injection/anti-cheat-evasion capability.
- [ ] Tests and docs are original and consistent with the design spec.

Thank you for helping keep NectarPilot clean, legal, and community-owned.
