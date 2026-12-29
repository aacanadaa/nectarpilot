# NectarPilot Models Directory

NectarPilot ships **no model weights**. Every model in this directory is
optional, open, and user-supplied. The vision crate (`nectarpilot-vision`)
works with zero models through its calibrated CV fallback, pure-Rust 5×7 glyph
OCR, and synthetic fixtures.

## Clean-Room & License Policy

- Only permissively licensed models may be loaded. The SPDX license field in
  `manifest.json` must be one of:

  `MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `CC0-1.0`, `CC-BY-4.0`,
  `Unlicense`, `ISC`

- Copyleft licenses (`AGPL-*`, `GPL-*`, `LGPL-*`), proprietary licenses, and
  unknown/unlisted licenses are rejected by `ModelRegistry`.
- Only plain `.onnx` and `.safetensors` files are accepted. Pickle-based or
  opaque formats (`.pkl`, `.pickle`, `.pt`, `.pth`, `.bin`, `.ckpt`, `.joblib`)
  are rejected before any file is read.
- Never place weights, glyphs, or datasets extracted from proprietary software
  or distributed under a non-permissive license in this directory. NectarPilot
  does not include any decryption logic or obfuscated container support.

## Directory Layout

```text
models/
├── README.md                  # this file
├── manifest.json              # registry manifest (validated on load)
└── <your-model-file>.onnx     # open or user-trained ONNX model(s)
```

`ModelRegistry::load_manifest(dir)` reads `manifest.json` (or `models.json`)
from the model directory, validates every entry, and rejects:
- duplicate ids,
- absolute paths, drive/stream prefixes, `..` traversal, and symlink escapes,
- unsafe or unknown file extensions,
- non-permissive licenses,
- malformed SHA-256 digests, zero sizes, zero input dimensions, empty class ids.

`ModelRegistry::verify_entry(id)` additionally streams the model file and
checks its byte size and SHA-256 digest before a runtime session is created.
`ModelRegistry::verify_model_card(id)` checks that the referenced model card
exists inside the model directory.

## Manifest Schema

```json
{
  "version": 1,
  "models": [
    {
      "id": "token_detection_blue",
      "kind": "token_detector",
      "file": "token_detection_blue.onnx",
      "sha256": "<64 lowercase hex characters>",
      "size_bytes": 1048576,
      "license": "Apache-2.0",
      "spdx_allowed": true,
      "input_width": 640,
      "input_height": 640,
      "class_ids": ["honey", "pollen", "treat", "blue_boost"],
      "model_card_path": "cards/token_detection_blue.md"
    }
  ]
}
```

- `id`: stable ASCII identifier (`A-Z a-z 0-9 _ - .`).
- `kind`: one of `token_detector`, `sprinkler_heatmap`, `bloom_heatmap`,
  `loot_detector`, `vicious_centernet`, `tile_classifier`, `ocr_recognizer`,
  `field_buff_detector`.
- `file`: path relative to this directory, ending in `.onnx` or
  `.safetensors`.
- `sha256`: SHA-256 of the model file. `spdx_allowed` is recomputed from
  `license` during registry validation; setting it to `true` cannot bypass the
  license allowlist.
- `input_width` / `input_height`: model input dimensions in pixels.
- `class_ids`: output class ordering for detectors/classifiers. `token_detector`
  models map class indices onto the 67-class `TokenClass` taxonomy using the
  canonical ids (`honey`, `pollen`, `precise_mark`, …); any `TokenClass::from_id`
  / alias form is accepted by decoders.
- `model_card_path`: relative path to the model card markdown file.

## Model Card Requirements (`MODEL_CARD`)

Every model must have a model card (markdown) inside this directory that
documents:

1. **Identity**: model name, version, training date, and maintainer/author.
2. **License**: SPDX identifier matching `manifest.json`, plus the source URL
   or training-code repository. Include attribution and any NOTICE text for
   `CC-BY-4.0` / `BSD-*` / `Apache-2.0` models.
3. **Provenance & clean-room statement**: dataset sources, whether screenshots
   or synthetic data were used, and confirmation that no proprietary assets,
   closed-source weights, or reverse-engineered model files were used.
4. **Architecture & I/O contract**: input layout (letterboxed NCHW/NHWC,
   normalization mean/std/scale), output tensor names/shapes (e.g. YOLO
   `[1, 4+C, N]` / `[1, 5+C, N]` / `[N, 5+C]`, CenterNet heatmap/offset/size,
   spatial heatmap, softmax logits, CTC logits `[T, C+1]`), and class list.
5. **Evaluation**: validation metrics, known failure modes, and recommended
   confidence thresholds / NMS IoU.
6. **Safety**: note any false-positive risks for automation (e.g. hazard tokens).

## Dropping In an Open or User-Trained ONNX Model

1. Export your own trained model to ONNX (opset 17+ recommended) as a single
   `.onnx` file. Do not commit `.pkl`/`.pt`/`.pth`/`.bin` artifacts.
2. Copy the `.onnx` file into this directory (or a subdirectory such as
   `cards/` for model cards).
3. Compute its digest and size, e.g. on PowerShell:

   ```powershell
   (Get-FileHash .\models\my_model.onnx -Algorithm SHA256).Hash.ToLower()
   (Get-Item .\models\my_model.onnx).Length
   ```

4. Write `cards/my_model.md` following the model card requirements above and
   add an entry to `manifest.json` with a permissive license.
5. Validate the manifest and files with `ModelRegistry::load_manifest` +
   `verify_all()` (the `nectarpilot-cli` doctor command and the vision unit
   tests cover this flow).
6. Runtime loading uses ONNX Runtime through the optional `onnx` feature of
   `nectarpilot-vision` (`load-dynamic`; no binaries are downloaded at build
   time). Point `NECTARPILOT_ORT_PATH` or `ORT_DYLIB_PATH` at a compatible
   `onnxruntime.dll` / `libonnxruntime.so`, or place it next to the executable.
   The default execution-provider chain is `DirectML -> CUDA -> CPU`; GPU
   faults are tracked process-wide by `GpuCrashGuard`, which disables a faulty
   provider and falls back cleanly.

## Expected Tensor Contracts (Reference)

| Model kind | Input | Output | Decoder |
| --- | --- | --- | --- |
| `token_detector` | `[1, 3, H, W]` letterboxed, normalized | `[N, 5+C]`, `[N, 4+C]`, `[1, 5+C, N]`, `[1, 4+C, N]` (cx, cy, w, h, [obj], class scores) | `YoloDecoder` + per-class NMS |
| `vicious_centernet` | `[1, 3, H, W]` (+ optional `field_onehot`) | heatmap `[1, C, h, w]`, offset `[1, 2, h, w]`, size `[1, 2, h, w]` | `CenterNetDecoder` |
| `sprinkler_heatmap` / `bloom_heatmap` | `[1, 3, H, W]` | spatial heatmap `[1, 1, h, w]` or `[1, C, h, w]` | `HeatmapPeakDecoder` |
| `tile_classifier` | `[1, 3, H, W]` tile crop | logits `[1, C]` | `TileClassifierDecoder` (softmax top-K) |
| `ocr_recognizer` | `[1, 1, H, W]` or `[1, 3, H, W]` text line | CTC logits `[T, C+1]` (blank last by default) | `OnnxOcrEngine` + `CtcDecoder` |

Models can also output `[T, C+1]` transposed (`[1, C+1, T]`) for CTC; the
decoder accepts both layouts. All model paths, hashes, and licenses are
validated by `ModelRegistry` before `OnnxDetector::load` or `OnnxOcrEngine`
touches a file.
