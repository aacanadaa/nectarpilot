# Vision and OCR Plan

NectarPilot starts with a deterministic, dependency-free baseline and grows into a local model pipeline. Everything must remain local and license-clean.

## M0 baseline

- `RgbFrame`: packed RGB8 buffer with bounds-checked pixel helpers.
- `ColorBlobDetector`: connected-component analysis per class over calibrated RGB ranges; returns `Detection { class_id, label, kind, confidence, bbox, centroid, area_px }`.
- Synthetic scene: draws deterministic moving tokens so detector + scoring + CLI integration tests run without screenshots or game assets.
- Detection classes in the demo: `pollen`, `nectar`, `honey`, `precision` (special).

The baseline is intentionally simple: it proves the interface and keeps CI hermetic. It is not expected to be robust against real game lighting/UI changes.

## Adapter interfaces

```rust
pub trait Detector {
    fn detect(&self, frame: &RgbFrame) -> Vec<Detection>;
}
```

Planned OCR trait (M2):

```rust
pub trait OcrEngine {
    fn read_text(&self, frame: &RgbFrame, region: Option<BoundingBox>) -> Result<Vec<TextRegion>, VisionError>;
}
```

Implementations live in separate modules/crates so models are optional downloads rather than hard build dependencies.

## Model strategy

1. **Self-collected dataset.** Contributors capture screenshots **they created** (respecting game terms), redact personal info, and label tokens, sprinklers, loot, UI icons, and text regions.
2. **Permissive detector families.** Evaluate models whose licenses allow redistribution and commercial/open use. Note: some popular YOLO implementations are AGPL-3.0 or require commercial licenses; do not commit models until the license is reviewed and recorded in a model card.
3. **Quantized ONNX models.** Ship small, CPU-friendly models; larger GPU/quality variants optional.
4. **Model registry.** Each model directory contains `MODEL_CARD.md`, `LICENSE`, `SHA256SUMS`, input/output spec, expected preprocessing, training data provenance, and evaluation metrics.
5. **No pickle/arbitrary code.** Only safe tensor formats (ONNX, safetensors) and validated metadata parsing.

## OCR use cases

- Inventory item counts and backpack fullness.
- Quest log names/objectives and turn-in state.
- Menu labels/cooldowns for dispensers and Memory Match.
- Field/server names where needed for status display.

Pipeline: crop ROI → preprocess (scale/threshold) → local OCR → confidence filter → temporal cache. Never upload frames.

## Datasets and privacy

- Screenshots are gitignored by default (`datasets/`, `artifacts/`, image extensions).
- Only synthetic or explicitly consented/redacted samples enter `datasets/samples/`; contributor attestation required.
- No player names, chat logs, account identifiers, or personal data in committed samples.
- Provide a labeling guide and deterministic train/eval split scripts in M2.

## Evaluation and acceptance

- Per-class precision/recall on a held-out local test set; calibration report saved locally.
- Latency budget: detector ≤ 50 ms on CPU for small input; configurable input resolution.
- Temporal smoothing reduces single-frame flicker without missing targets.
- Every model change updates the model card with metrics and hash.

## Near-term tasks (help wanted)

- [ ] Build synthetic multi-token scene generator with randomized overlap/lighting.
- [ ] Implement IoU tracker / temporal smoother in `nectarpilot-vision`.
- [ ] Draft ONNX adapter behind the `Detector` trait (no model weights committed).
- [ ] Draft OCR adapter interface + stub engine for tests.
- [ ] Write dataset/model-card templates and a license gate script.
