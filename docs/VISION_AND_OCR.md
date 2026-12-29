# Vision and OCR

NectarPilot ships a complete local vision stack in `nectarpilot-vision` with zero model weights required. Everything runs locally and offline; model files are optional and gated by the clean-room model registry.

## Implemented stack

- **Frames:** `RgbFrame` (packed RGB8, bounds-checked pixel helpers), `FramePool` (reusable buffers + stats), letterbox/nearest resize, crop, RGB→HSV/gray conversion (`frame_pool`).
- **Baseline detector:** `ColorBlobDetector` — connected-component analysis per class over calibrated RGB ranges; returns `Detection { class_id, label, kind, confidence, bbox, centroid, area_px }`.
- **Calibrated CV:** `CalibratedCvDetector` — HSV and/or RGB blob classes with binary morphology (`MorphologyConfig`), confidence/min/max-area filters, and normalized cross-correlation template matching (`TemplateMatcher`, `Template`).
- **ONNX adapter:** `OnnxDetector` / `OnnxOcrEngine` with optional dynamic loading behind the `onnx` cargo feature (`ORT_DYLIB_PATH` / `NECTARPILOT_ORT_PATH`, nothing downloaded at build time), execution-provider fallback chain `DirectML -> CUDA -> CPU`, `GpuCrashGuard` fault tracking, timing snapshots, and deterministic `MockInferenceSession` for tests.
- **Decoders:** `YoloDecoder` (`[N, 5+C]`, `[N, 4+C]`, `[1, 5+C, N]`, `[1, 4+C, N]`, per-class NMS, `token_class_to_kind`), `CenterNetDecoder` (heatmap + offset + size), `HeatmapPeakDecoder`, `TileClassifierDecoder` (softmax top-K), plus reusable `softmax`, `bbox_iou`, `nms_per_class`.
- **Tracker:** `IoUTracker` + `TemporalSmoother` with confidence decay and track IDs.
- **OCR:**
  - `GlyphOcrEngine` — pure-Rust 5x7 glyph OCR with Otsu binarization, both text polarities (auto/light-on-dark/dark-on-light), segmentation, confidence filtering, and region cropping. Reads the synthetic text fixtures and common UI strings without any model.
  - `CachedOcrEngine` — LRU ROI cache with hit/miss stats.
  - `WinOcrEngine` — Windows.Media.Ocr wrapper (`#[cfg(windows)]`).
  - `OnnxOcrEngine` — CTC decoder (`CtcDecoder`) for `[T, C+1]`/`[1, C+1, T]` logits.
- **Analyzers:**
  - `BackpackAnalyzer` (fill bar + track detection, backpack percentage).
  - `QuestScrollAnalyzer` (quest rows, boundaries, scroll thumb).
  - `InventoryGridAnalyzer` (inventory slots, counts, confidence).
  - `MemoryMatchGridAnalyzer` (grid geometry, tile states closed/revealed/matched, signatures).
- **Synthetic fixtures:** `demo_scene(tick)`, `synthetic_multi_token_scene(tick)`, `synthetic_text_frame(text)`, `synthetic_text_frame_scaled`, `synthetic_backpack_frame`, `synthetic_quest_scroll_frame`, `synthetic_inventory_frame`, `synthetic_memory_match_frame`. These keep CI hermetic and deterministic with no game assets.

## Model registry and licensing (`models/`)

`models/README.md` documents the manifest schema and model-card requirements. `ModelRegistry` enforces:

- **License allowlist:** only `MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `CC0-1.0`, `CC-BY-4.0`, `Unlicense`, `ISC`. Copyleft (`AGPL-*`, `GPL-*`, `LGPL-*`), proprietary, and unknown licenses are rejected. `spdx_allowed` in JSON is recomputed and never trusted.
- **Safe formats:** only plain `.onnx` and `.safetensors`. `.bin`, `.pkl`, `.pickle`, `.pt`, `.pth`, `.ckpt`, `.joblib` are rejected before any file is read.
- **Safe paths:** absolute paths, drive/stream prefixes, `..` traversal, and symlink escapes outside the model directory are rejected (`safe_resolve_model_path`).
- **Integrity:** lowercase 64-hex SHA-256 required; `verify_entry` streams the file and checks byte size and digest; `verify_model_card` checks the model card exists; `verify_all` checks every entry.
- **No weights committed:** the repository ships no model files. `scripts/clean_room_audit.py` fails if any `.bin` blob appears anywhere outside build/dependency folders.

## Model strategy

1. **Self-collected or synthetic data.** Contributors capture screenshots **they created** (respecting game terms), redact personal info, and label tokens, sprinklers, loot, UI icons, and text regions. Synthetic fixtures are preferred for committed tests.
2. **Permissive detector families.** Do not commit models whose license is AGPL or requires a commercial license; record provenance in a model card.
3. **Quantized ONNX models.** Ship small CPU-friendly `.onnx` models; GPU variants optional via execution-provider fallback.
4. **Model cards.** Each model directory contains `MODEL_CARD.md`, `LICENSE`, `SHA256SUMS`, input/output spec, preprocessing, training provenance, and evaluation metrics.
5. **No pickle/arbitrary code.** Only safe tensor formats and validated metadata parsing.

## OCR use cases

- Inventory item counts and backpack fullness.
- Quest log names/objectives and turn-in state.
- Menu labels/cooldowns for dispensers and Memory Match.
- Field/server names for status display.

Pipeline: crop ROI → preprocess (scale/threshold/grayscale) → local OCR → confidence filter → temporal cache. Never upload frames.

## Datasets and privacy

- Screenshots and datasets are gitignored by default (`datasets/`, `artifacts/`, image extensions).
- Only synthetic or explicitly consented/redacted samples may enter `datasets/samples/`; contributor attestation required.
- No player names, chat logs, account identifiers, or personal data in committed samples.

## Evaluation and acceptance

- Per-class precision/recall on a held-out local test set; calibration report saved locally.
- Latency budget: detector ≤ 50 ms on CPU for small input; configurable input resolution.
- Temporal smoothing reduces single-frame flicker without missing targets.
- Every model change updates the model card with metrics and hash.
- Scripted invariants: `cargo test -p nectarpilot-vision` and `cargo test -p nectarpilot-e2e` exercise detectors, OCR, analyzers, registry gates, and the end-to-end vision→engine pipeline.
