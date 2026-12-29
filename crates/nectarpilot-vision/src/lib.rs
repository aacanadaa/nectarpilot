//! Vision abstractions for NectarPilot.
//!
//! Preserves the M0 dependency-free color-blob baseline detector and adds the
//! Wave 2 computer-vision stack:
//!
//! - [`frame_pool`]: reusable frame buffers, letterboxing, crops, colour conversion.
//! - [`registry`]: manifest model registry with SPDX allowlist, safe paths and SHA-256 checks.
//! - [`decoders`]: YOLO/YOLOX/RT-DETR, CenterNet, heatmap-peak and tile-classifier post-processors.
//! - [`onnx`]: execution-provider fallback (`DirectML -> CUDA -> CPU`), crash guard, timing,
//!   optional `ort` dynamic loading, CTC OCR.
//! - [`cv_fallback`]: calibrated HSV/RGB blob detector with morphology and NCC template matching.
//! - [`tracker`]: IoU + centroid tracker and temporal smoother.
//! - [`analyzers`]: backpack, quest scroll, inventory grid and Memory Match UI analyzers.
//! - [`ocr`]: OCR trait, pure-Rust 5x7 glyph engine, ROI cache and Windows.Media.Ocr wrapper.
//! - [`synthetic`]: deterministic synthetic fixtures for every subsystem.

pub mod analyzers;
pub mod color;
pub mod cv_fallback;
pub mod decoders;
pub mod error;
pub mod frame;
pub mod frame_pool;
pub mod ocr;
pub mod onnx;
pub mod registry;
pub mod synthetic;
pub mod tracker;

pub use analyzers::{
    BackpackAnalyzer, BackpackAnalyzerConfig, BackpackReading, FillDirection,
    InventoryGridAnalysis, InventoryGridAnalyzer, InventoryGridConfig, InventorySlot,
    MemoryMatchConfig, MemoryMatchGridAnalysis, MemoryMatchGridAnalyzer, MemoryMatchTile,
    MemoryTileState, QuestRowBoundary, QuestScrollAnalysis, QuestScrollAnalyzer, QuestScrollConfig,
    ScrollThumb,
};
pub use color::{BlobClass, ColorBlobDetector, RgbRange};
pub use cv_fallback::{
    saturated_class, CalibratedCvDetector, HsvColorClass, HsvRange, MorphologyConfig, Template,
    TemplateMatch, TemplateMatcher,
};
pub use decoders::{
    bbox_iou, nms_per_class, softmax, token_class_to_kind, CenterNetDecoded, CenterNetDecoder,
    CenterNetSizeScale, DetectionClass, DetectionDecoder, HeatmapPeak, HeatmapPeakDecoder,
    TileClassifierDecoder, TilePrediction, YoloDecoder,
};
pub use error::VisionError;
pub use frame::RgbFrame;
pub use frame_pool::{
    crop_frame, resize_letterbox, resize_nearest, rgb_to_gray, rgb_to_hsv, FrameMeta, FramePool,
    FramePoolStats, LetterboxTransform, PooledFrame,
};
#[cfg(windows)]
pub use ocr::WinOcrEngine;
pub use ocr::{
    glyph_font_chars, CachedOcrEngine, GlyphOcrEngine, OcrCacheStats, OcrEngine, TextRegion,
};
#[cfg(feature = "onnx")]
pub use onnx::OnnxRuntimeSession;
pub use onnx::{
    preprocess_frame, CtcDecoder, DynamicOnnxBackend, ExecutionProvider, GpuCrashGuard,
    InferenceSession, InferenceTensor, MockInferenceSession, MockSessionLoader, OnnxDetector,
    OnnxOcrEngine, PreprocessConfig, ProviderFallbackChain, ProviderStatus, SessionLoader,
    TensorLayout, TimingSnapshot, TimingStats, DEFAULT_GPU_FAULT_THRESHOLD,
};
pub use registry::{
    is_license_allowed, safe_resolve_model_path, validate_license, validate_model_extension,
    verify_model_file, ModelEntry, ModelKind, ModelManifest, ModelRegistry,
    ALLOWED_MODEL_EXTENSIONS, ALLOWED_SPDX_LICENSES,
};
pub use synthetic::{
    demo_scene, grid_slot_bbox, memory_match_geometry, synthetic_backpack_frame,
    synthetic_inventory_frame, synthetic_memory_match_frame, synthetic_multi_token_scene,
    synthetic_quest_scroll_frame, synthetic_text_frame, synthetic_text_frame_scaled,
    MemoryMatchGeometry, SyntheticScene, BACKPACK_FILL_COLOR, BACKPACK_FRAME_HEIGHT,
    BACKPACK_FRAME_WIDTH, BACKPACK_ROI, BACKPACK_TRACK_COLOR, DEMO_HEIGHT, DEMO_WIDTH,
    INVENTORY_FRAME_HEIGHT, INVENTORY_FRAME_WIDTH, INVENTORY_ITEM_COLORS, INVENTORY_ROI,
    INVENTORY_SLOT_BACKGROUND, INVENTORY_SLOT_BORDER, INVENTORY_SLOT_GAP,
    MEMORY_MATCH_CLOSED_BORDER, MEMORY_MATCH_CLOSED_COLOR, MEMORY_MATCH_GAP, MEMORY_MATCH_MARGIN,
    MEMORY_MATCH_REVEALED_COLOR, MEMORY_MATCH_REVEALED_ICON, MEMORY_MATCH_TILE_SIZE,
    MULTI_TOKEN_COLORS, MULTI_TOKEN_HEIGHT, MULTI_TOKEN_WIDTH, QUEST_FRAME_HEIGHT,
    QUEST_FRAME_WIDTH, QUEST_LIST_ROI, QUEST_SCROLLBAR_ROI, QUEST_THUMB_COLOR,
    QUEST_THUMB_HEIGHT_RATIO, QUEST_TITLE_BAR_COLOR, QUEST_TITLE_BAR_HEIGHT, QUEST_TRACK_COLOR,
};
pub use tracker::{IoUTracker, TemporalSmoother, Track, TrackerConfig};

use nectarpilot_core::Detection;

pub trait Detector {
    fn detect(&self, frame: &RgbFrame) -> Vec<Detection>;
}

impl Detector for ColorBlobDetector {
    fn detect(&self, frame: &RgbFrame) -> Vec<Detection> {
        self.detect_all(frame)
    }
}

impl<T: Detector + ?Sized> Detector for Box<T> {
    fn detect(&self, frame: &RgbFrame) -> Vec<Detection> {
        (**self).detect(frame)
    }
}

impl<T: Detector + ?Sized> Detector for std::sync::Arc<T> {
    fn detect(&self, frame: &RgbFrame) -> Vec<Detection> {
        (**self).detect(frame)
    }
}
