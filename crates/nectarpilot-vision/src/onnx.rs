//! ONNX Runtime adapter layer with execution-provider fallback, GPU crash
//! guarding, latency statistics, a pure-Rust tensor post-processing pipeline
//! and an optional `onnx` feature that wires the real `ort` crate through
//! dynamic loading (`load-dynamic`, no compile-time binary download).
//!
//! Even without the `onnx` feature (and without `onnxruntime.dll` present) the
//! complete detector/OCR pipeline is exercisable through [`InferenceSession`]
//! and [`MockInferenceSession`].

use crate::decoders::{DetectionDecoder, YoloDecoder};
use crate::error::VisionError;
use crate::frame::RgbFrame;
use crate::frame_pool::{crop_frame, resize_letterbox, rgb_to_gray, LetterboxTransform};
use crate::ocr::{OcrEngine, TextRegion};
use nectarpilot_core::{BoundingBox, Detection};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Hardware execution provider preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionProvider {
    DirectML,
    Cuda,
    Cpu,
}

impl ExecutionProvider {
    pub const ALL: [ExecutionProvider; 3] = [
        ExecutionProvider::DirectML,
        ExecutionProvider::Cuda,
        ExecutionProvider::Cpu,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::DirectML => "directml",
            Self::Cuda => "cuda",
            Self::Cpu => "cpu",
        }
    }

    pub fn is_gpu(self) -> bool {
        !matches!(self, Self::Cpu)
    }
}

impl std::fmt::Display for ExecutionProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Ordered provider preference list. CPU is always present as last resort.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderFallbackChain {
    providers: Vec<ExecutionProvider>,
}

impl Default for ProviderFallbackChain {
    fn default() -> Self {
        Self::new(vec![
            ExecutionProvider::DirectML,
            ExecutionProvider::Cuda,
            ExecutionProvider::Cpu,
        ])
    }
}

impl ProviderFallbackChain {
    /// Build a deduplicated chain preserving order and always appending CPU
    /// when missing. An empty input yields the default DirectML -> CUDA -> CPU
    /// chain.
    pub fn new(providers: Vec<ExecutionProvider>) -> Self {
        let mut deduped = Vec::new();
        for provider in providers {
            if !deduped.contains(&provider) {
                deduped.push(provider);
            }
        }
        if deduped.is_empty() {
            deduped = vec![
                ExecutionProvider::DirectML,
                ExecutionProvider::Cuda,
                ExecutionProvider::Cpu,
            ];
        }
        if !deduped.contains(&ExecutionProvider::Cpu) {
            deduped.push(ExecutionProvider::Cpu);
        }
        Self { providers: deduped }
    }

    /// DirectML -> CUDA -> CPU chain.
    pub fn directml_cuda_cpu() -> Self {
        Self::default()
    }

    pub fn providers(&self) -> &[ExecutionProvider] {
        &self.providers
    }

    pub fn iter(&self) -> std::slice::Iter<'_, ExecutionProvider> {
        self.providers.iter()
    }

    pub fn len(&self) -> usize {
        self.providers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.providers.is_empty()
    }
}

/// Process-wide fault threshold before a GPU execution provider is disabled.
pub const DEFAULT_GPU_FAULT_THRESHOLD: u32 = 2;

/// Snapshot of one execution provider's health in a [`GpuCrashGuard`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderStatus {
    pub provider: ExecutionProvider,
    pub disabled: bool,
    pub consecutive_failures: u32,
    pub total_failures: u64,
    pub total_successes: u64,
    pub disabled_reason: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct ProviderHealth {
    consecutive_failures: u32,
    total_failures: u64,
    total_successes: u64,
    disabled: bool,
    disabled_reason: Option<String>,
}

struct GuardInner {
    fault_threshold: u32,
    providers: Mutex<HashMap<ExecutionProvider, ProviderHealth>>,
}

/// Tracks consecutive/GPU session faults and disables faulty execution
/// providers process-wide. Cloning a guard shares the same underlying state.
#[derive(Clone)]
pub struct GpuCrashGuard {
    inner: Arc<GuardInner>,
}

impl std::fmt::Debug for GpuCrashGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuCrashGuard")
            .field("fault_threshold", &self.inner.fault_threshold)
            .field("statuses", &self.statuses())
            .finish()
    }
}

static GLOBAL_GUARD: OnceLock<GpuCrashGuard> = OnceLock::new();

impl GpuCrashGuard {
    /// Create a guard that disables a GPU provider after `fault_threshold`
    /// consecutive faults (minimum 1).
    pub fn new(fault_threshold: u32) -> Self {
        Self {
            inner: Arc::new(GuardInner {
                fault_threshold: fault_threshold.max(1),
                providers: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// Process-wide guard shared by default constructors (threshold = 2).
    pub fn global() -> Self {
        GLOBAL_GUARD
            .get_or_init(|| Self::new(DEFAULT_GPU_FAULT_THRESHOLD))
            .clone()
    }

    pub fn fault_threshold(&self) -> u32 {
        self.inner.fault_threshold
    }

    fn lock_providers(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<ExecutionProvider, ProviderHealth>> {
        self.inner
            .providers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Record an execution fault. For GPU providers, reaching the threshold
    /// disables the provider process-wide. CPU is tracked but never disabled.
    /// Returns `true` when the provider is disabled as a result of this call.
    pub fn record_fault(&self, provider: ExecutionProvider) -> bool {
        self.record_fault_with_reason(provider, "execution provider fault")
    }

    /// Same as [`GpuCrashGuard::record_fault`] with an explicit reason stored
    /// for diagnostics.
    pub fn record_fault_with_reason(&self, provider: ExecutionProvider, reason: &str) -> bool {
        let mut providers = self.lock_providers();
        let health = providers.entry(provider).or_default();
        health.total_failures += 1;
        health.consecutive_failures = health.consecutive_failures.saturating_add(1);
        if provider.is_gpu()
            && !health.disabled
            && health.consecutive_failures >= self.inner.fault_threshold
        {
            health.disabled = true;
            health.disabled_reason = Some(format!(
                "disabled after {} consecutive failures: {}",
                health.consecutive_failures, reason
            ));
        }
        health.disabled
    }

    /// Record a successful inference, resetting the consecutive-failure streak.
    pub fn record_success(&self, provider: ExecutionProvider) {
        let mut providers = self.lock_providers();
        let health = providers.entry(provider).or_default();
        health.total_successes += 1;
        health.consecutive_failures = 0;
    }

    /// Explicitly disable a provider process-wide.
    pub fn disable(&self, provider: ExecutionProvider, reason: &str) {
        let mut providers = self.lock_providers();
        let health = providers.entry(provider).or_default();
        health.disabled = true;
        health.disabled_reason = Some(reason.to_owned());
    }

    /// Re-enable a disabled provider and reset its consecutive failure streak.
    pub fn reenable(&self, provider: ExecutionProvider) {
        let mut providers = self.lock_providers();
        let health = providers.entry(provider).or_default();
        health.disabled = false;
        health.disabled_reason = None;
        health.consecutive_failures = 0;
    }

    /// Clear all tracked state and disabled flags.
    pub fn reset(&self) {
        self.lock_providers().clear();
    }

    pub fn is_disabled(&self, provider: ExecutionProvider) -> bool {
        self.lock_providers()
            .get(&provider)
            .map(|h| h.disabled)
            .unwrap_or(false)
    }

    pub fn status(&self, provider: ExecutionProvider) -> ProviderStatus {
        let providers = self.lock_providers();
        let health = providers.get(&provider).cloned().unwrap_or_default();
        ProviderStatus {
            provider,
            disabled: health.disabled,
            consecutive_failures: health.consecutive_failures,
            total_failures: health.total_failures,
            total_successes: health.total_successes,
            disabled_reason: health.disabled_reason,
        }
    }

    pub fn statuses(&self) -> Vec<ProviderStatus> {
        ExecutionProvider::ALL
            .iter()
            .map(|&provider| self.status(provider))
            .collect()
    }

    /// First provider in `chain` that is not disabled.
    pub fn select_provider(&self, chain: &ProviderFallbackChain) -> Option<ExecutionProvider> {
        chain
            .providers()
            .iter()
            .copied()
            .find(|&provider| !self.is_disabled(provider))
    }

    /// Provider to fall back to after `faulty` fails, walking the chain from
    /// `faulty`'s position (or from the start when it is absent) and skipping
    /// disabled providers.
    pub fn fallback_after_fault(
        &self,
        faulty: ExecutionProvider,
        chain: &ProviderFallbackChain,
    ) -> Option<ExecutionProvider> {
        let providers = chain.providers();
        let start = providers
            .iter()
            .position(|&p| p == faulty)
            .map(|idx| idx + 1)
            .unwrap_or(0);
        providers[start.min(providers.len())..]
            .iter()
            .copied()
            .find(|&provider| !self.is_disabled(provider))
    }
}

/// Bounded latency statistics in microseconds.
#[derive(Debug, Clone)]
pub struct TimingStats {
    capacity: usize,
    samples: VecDeque<u64>,
    total_samples: u64,
}

impl TimingStats {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            samples: VecDeque::new(),
            total_samples: 0,
        }
    }

    pub fn record_us(&mut self, micros: u64) {
        if self.samples.len() == self.capacity {
            self.samples.pop_front();
        }
        self.samples.push_back(micros);
        self.total_samples = self.total_samples.saturating_add(1);
    }

    pub fn record(&mut self, duration: Duration) {
        self.record_us(duration.as_micros().min(u64::MAX as u128) as u64);
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn total_recorded(&self) -> u64 {
        self.total_samples
    }

    pub fn reset(&mut self) {
        self.samples.clear();
        self.total_samples = 0;
    }

    /// Nearest-rank percentile (`percentile` in `0.0..=100.0`).
    pub fn percentile_us(&self, percentile: f32) -> u64 {
        if self.samples.is_empty() {
            return 0;
        }
        let p = percentile.clamp(0.0, 100.0);
        let mut sorted: Vec<u64> = self.samples.iter().copied().collect();
        sorted.sort_unstable();
        let n = sorted.len();
        let rank = ((p as f64 / 100.0) * n as f64).ceil() as usize;
        let rank = rank.clamp(1, n);
        sorted[rank - 1]
    }

    pub fn p50_us(&self) -> u64 {
        self.percentile_us(50.0)
    }

    pub fn p95_us(&self) -> u64 {
        self.percentile_us(95.0)
    }

    pub fn p99_us(&self) -> u64 {
        self.percentile_us(99.0)
    }

    pub fn mean_us(&self) -> f64 {
        if self.samples.is_empty() {
            0.0
        } else {
            let sum: u128 = self.samples.iter().map(|&v| v as u128).sum();
            sum as f64 / self.samples.len() as f64
        }
    }

    pub fn max_us(&self) -> u64 {
        self.samples.iter().copied().max().unwrap_or(0)
    }

    pub fn snapshot(&self) -> TimingSnapshot {
        TimingSnapshot {
            samples: self.samples.len(),
            total_samples: self.total_samples,
            p50_us: self.p50_us(),
            p95_us: self.p95_us(),
            p99_us: self.p99_us(),
            mean_us: self.mean_us(),
            max_us: self.max_us(),
        }
    }
}

/// Serializable summary of [`TimingStats`].
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct TimingSnapshot {
    pub samples: usize,
    pub total_samples: u64,
    pub p50_us: u64,
    pub p95_us: u64,
    pub p99_us: u64,
    pub mean_us: f64,
    pub max_us: u64,
}

/// Dense f32 tensor exchanged with an [`InferenceSession`].
#[derive(Debug, Clone, PartialEq)]
pub struct InferenceTensor {
    pub name: String,
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
}

impl InferenceTensor {
    /// Construct a tensor, validating that `data.len()` equals the product of
    /// `shape`.
    pub fn new(
        name: impl Into<String>,
        shape: Vec<usize>,
        data: Vec<f32>,
    ) -> Result<Self, VisionError> {
        let name = name.into();
        let expected = shape.iter().try_fold(1usize, |acc, &dim| {
            acc.checked_mul(dim)
                .ok_or_else(|| VisionError::InvalidTensor("tensor shape overflow".to_owned()))
        })?;
        if expected != data.len() {
            return Err(VisionError::InvalidTensor(format!(
                "tensor '{name}' shape {shape:?} expects {expected} values, got {}",
                data.len()
            )));
        }
        Ok(Self { name, shape, data })
    }

    pub fn new_named(&self, name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            shape: self.shape.clone(),
            data: self.data.clone(),
        }
    }

    pub fn rank(&self) -> usize {
        self.shape.len()
    }

    pub fn numel(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Row-major element lookup.
    pub fn get(&self, indices: &[usize]) -> Option<f32> {
        if indices.len() != self.shape.len() {
            return None;
        }
        let mut offset = 0usize;
        for (&idx, &dim) in indices.iter().zip(self.shape.iter()) {
            if idx >= dim {
                return None;
            }
            offset = offset.checked_mul(dim)?.checked_add(idx)?;
        }
        self.data.get(offset).copied()
    }
}

/// Minimal inference session abstraction implemented by the optional `ort`
/// adapter, [`MockInferenceSession`], and user backends.
pub trait InferenceSession: Send + Sync {
    fn provider(&self) -> ExecutionProvider;
    fn model_name(&self) -> &str {
        "unnamed"
    }
    fn input_names(&self) -> Vec<String> {
        vec!["input".to_owned()]
    }
    fn output_names(&self) -> Vec<String> {
        Vec::new()
    }
    fn run(&self, inputs: &[InferenceTensor]) -> Result<Vec<InferenceTensor>, VisionError>;
}

/// Loads an [`InferenceSession`] for a given provider (e.g. from an ONNX file).
pub trait SessionLoader: Send + Sync {
    fn load(
        &self,
        provider: ExecutionProvider,
        model_path: &Path,
    ) -> Result<Box<dyn InferenceSession>, VisionError>;
}

/// Deterministic in-memory session for unit-testing decoders, OCR and the
/// execution-provider fallback path without any native ONNX Runtime library.
pub struct MockInferenceSession {
    provider: ExecutionProvider,
    model_name: String,
    script: Mutex<VecDeque<Result<Vec<InferenceTensor>, VisionError>>>,
    default_result: Result<Vec<InferenceTensor>, VisionError>,
    calls: AtomicU64,
    recorded_inputs: Mutex<Vec<Vec<InferenceTensor>>>,
    input_names: Vec<String>,
    output_names: Vec<String>,
}

impl std::fmt::Debug for MockInferenceSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MockInferenceSession")
            .field("provider", &self.provider)
            .field("model_name", &self.model_name)
            .field("calls", &self.calls.load(Ordering::Relaxed))
            .finish()
    }
}

impl MockInferenceSession {
    pub fn new(provider: ExecutionProvider, outputs: Vec<InferenceTensor>) -> Self {
        Self {
            provider,
            model_name: "mock".to_owned(),
            script: Mutex::new(VecDeque::new()),
            default_result: Ok(outputs),
            calls: AtomicU64::new(0),
            recorded_inputs: Mutex::new(Vec::new()),
            input_names: vec!["input".to_owned()],
            output_names: Vec::new(),
        }
    }

    pub fn failing(provider: ExecutionProvider, message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            provider,
            model_name: "mock-failing".to_owned(),
            script: Mutex::new(VecDeque::new()),
            default_result: Err(VisionError::ExecutionProvider {
                provider: provider.as_str().to_owned(),
                message,
            }),
            calls: AtomicU64::new(0),
            recorded_inputs: Mutex::new(Vec::new()),
            input_names: vec!["input".to_owned()],
            output_names: Vec::new(),
        }
    }

    pub fn with_model_name(mut self, model_name: impl Into<String>) -> Self {
        self.model_name = model_name.into();
        self
    }

    pub fn with_io_names(mut self, inputs: Vec<String>, outputs: Vec<String>) -> Self {
        self.input_names = inputs;
        self.output_names = outputs;
        self
    }

    /// Queue one scripted result consumed by the next `run` call.
    pub fn push_result(&self, result: Result<Vec<InferenceTensor>, VisionError>) {
        self.script
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push_back(result);
    }

    /// Replace the default result returned once the script queue is empty.
    pub fn set_default_result(&mut self, result: Result<Vec<InferenceTensor>, VisionError>) {
        self.default_result = result;
    }

    pub fn calls(&self) -> u64 {
        self.calls.load(Ordering::Relaxed)
    }

    pub fn recorded_inputs(&self) -> Vec<Vec<InferenceTensor>> {
        self.recorded_inputs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl InferenceSession for MockInferenceSession {
    fn provider(&self) -> ExecutionProvider {
        self.provider
    }

    fn model_name(&self) -> &str {
        &self.model_name
    }

    fn input_names(&self) -> Vec<String> {
        self.input_names.clone()
    }

    fn output_names(&self) -> Vec<String> {
        self.output_names.clone()
    }

    fn run(&self, inputs: &[InferenceTensor]) -> Result<Vec<InferenceTensor>, VisionError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.recorded_inputs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(inputs.to_vec());
        let scripted = self
            .script
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pop_front();
        match scripted {
            Some(result) => result,
            None => self.default_result.clone(),
        }
    }
}

#[derive(Debug, Clone)]
enum MockLoadBehavior {
    Outputs(Vec<InferenceTensor>),
    Failure(String),
}

/// Scripted [`SessionLoader`] for testing model-load fallback across
/// execution providers.
#[derive(Debug, Default)]
pub struct MockSessionLoader {
    behaviors: Mutex<HashMap<ExecutionProvider, MockLoadBehavior>>,
    attempts: Mutex<Vec<ExecutionProvider>>,
}

impl MockSessionLoader {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_outputs(self, provider: ExecutionProvider, outputs: Vec<InferenceTensor>) -> Self {
        self.behaviors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(provider, MockLoadBehavior::Outputs(outputs));
        self
    }

    pub fn with_failure(self, provider: ExecutionProvider, message: impl Into<String>) -> Self {
        self.behaviors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(provider, MockLoadBehavior::Failure(message.into()));
        self
    }

    pub fn attempts(&self) -> Vec<ExecutionProvider> {
        self.attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl SessionLoader for MockSessionLoader {
    fn load(
        &self,
        provider: ExecutionProvider,
        _model_path: &Path,
    ) -> Result<Box<dyn InferenceSession>, VisionError> {
        self.attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(provider);
        let behavior = self
            .behaviors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&provider)
            .cloned();
        match behavior {
            Some(MockLoadBehavior::Outputs(outputs)) => {
                Ok(Box::new(MockInferenceSession::new(provider, outputs)))
            }
            Some(MockLoadBehavior::Failure(message)) => Err(VisionError::ExecutionProvider {
                provider: provider.as_str().to_owned(),
                message,
            }),
            None => Err(VisionError::ExecutionProvider {
                provider: provider.as_str().to_owned(),
                message: "no mock session configured for provider".to_owned(),
            }),
        }
    }
}

/// Input tensor memory layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TensorLayout {
    Nchw,
    Nhwc,
}

/// Preprocessing configuration for [`OnnxDetector`] (letterbox + normalize).
#[derive(Debug, Clone, PartialEq)]
pub struct PreprocessConfig {
    pub input_width: u32,
    pub input_height: u32,
    pub pad_color: [u8; 3],
    pub mean: [f32; 3],
    pub std: [f32; 3],
    /// Multiplier applied to 8-bit pixel values before mean/std normalization.
    pub scale: f32,
    pub layout: TensorLayout,
}

impl PreprocessConfig {
    /// Defaults: 640x640, YOLO gray padding, `pixel * (1/255)` scaling, CHW.
    pub fn new(input_width: u32, input_height: u32) -> Self {
        Self {
            input_width,
            input_height,
            pad_color: [114, 114, 114],
            mean: [0.0, 0.0, 0.0],
            std: [1.0, 1.0, 1.0],
            scale: 1.0 / 255.0,
            layout: TensorLayout::Nchw,
        }
    }

    pub fn with_mean(mut self, mean: [f32; 3]) -> Self {
        self.mean = mean;
        self
    }

    pub fn with_std(mut self, std: [f32; 3]) -> Self {
        self.std = std;
        self
    }

    pub fn with_scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    pub fn with_pad_color(mut self, pad_color: [u8; 3]) -> Self {
        self.pad_color = pad_color;
        self
    }

    pub fn with_layout(mut self, layout: TensorLayout) -> Self {
        self.layout = layout;
        self
    }
}

impl Default for PreprocessConfig {
    fn default() -> Self {
        Self::new(640, 640)
    }
}

/// Letterbox `frame` and convert it to a normalized `[1, 3, H, W]` (or NHWC)
/// f32 input tensor. Returns the tensor and the exact transform required to
/// unscale model outputs.
pub fn preprocess_frame(
    frame: &RgbFrame,
    config: &PreprocessConfig,
) -> Result<(InferenceTensor, LetterboxTransform), VisionError> {
    if config.input_width == 0 || config.input_height == 0 {
        return Err(VisionError::ZeroDimension);
    }
    if config
        .std
        .iter()
        .any(|s| !s.is_finite() || s.abs() < f32::EPSILON)
    {
        return Err(VisionError::Inference(
            "preprocess std values must be finite and non-zero".to_owned(),
        ));
    }
    if !config.scale.is_finite() {
        return Err(VisionError::Inference(
            "preprocess scale must be finite".to_owned(),
        ));
    }
    let (letterboxed, transform) = resize_letterbox(
        frame,
        config.input_width,
        config.input_height,
        config.pad_color,
    )?;
    let w = config.input_width as usize;
    let h = config.input_height as usize;
    let mut data = vec![0.0f32; 3 * h * w];
    for y in 0..h {
        for x in 0..w {
            let px = letterboxed.pixel(x as u32, y as u32);
            for c in 0..3 {
                let value = (px[c] as f32 * config.scale - config.mean[c]) / config.std[c];
                let index = match config.layout {
                    TensorLayout::Nchw => (c * h + y) * w + x,
                    TensorLayout::Nhwc => (y * w + x) * 3 + c,
                };
                data[index] = value;
            }
        }
    }
    let tensor = InferenceTensor::new("input", vec![1, 3, h, w], data)?;
    Ok((tensor, transform))
}

struct BackendEntry {
    provider: ExecutionProvider,
    session: Box<dyn InferenceSession>,
    faulted: bool,
}

/// ONNX detector implementing [`crate::Detector`].
///
/// Pipeline: letterbox/resize/normalize -> active [`InferenceSession`] ->
/// [`DetectionDecoder`] -> `Vec<Detection>`. Execution provider failures
/// automatically demote to the next healthy backend in DirectML -> CUDA -> CPU
/// order and are reported to the [`GpuCrashGuard`].
pub struct OnnxDetector {
    decoder: Box<dyn DetectionDecoder>,
    preprocess: PreprocessConfig,
    backends: Mutex<Vec<BackendEntry>>,
    guard: GpuCrashGuard,
    timing: Mutex<TimingStats>,
    last_provider: Mutex<Option<ExecutionProvider>>,
    last_error: Mutex<Option<String>>,
    fallback_count: AtomicU64,
}

impl std::fmt::Debug for OnnxDetector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OnnxDetector")
            .field("preprocess", &self.preprocess)
            .field("providers", &self.providers())
            .field("fallback_count", &self.fallback_count())
            .finish()
    }
}

impl OnnxDetector {
    /// Build a detector from explicit sessions. Sessions are re-ordered into
    /// canonical DirectML -> CUDA -> CPU preference regardless of input order.
    pub fn from_sessions(
        decoder: impl DetectionDecoder + 'static,
        preprocess: PreprocessConfig,
        sessions: Vec<(ExecutionProvider, Box<dyn InferenceSession>)>,
    ) -> Self {
        Self::from_sessions_with_guard(decoder, preprocess, sessions, GpuCrashGuard::global())
    }

    /// Same as [`OnnxDetector::from_sessions`] with an explicit guard.
    pub fn from_sessions_with_guard(
        decoder: impl DetectionDecoder + 'static,
        preprocess: PreprocessConfig,
        sessions: Vec<(ExecutionProvider, Box<dyn InferenceSession>)>,
        guard: GpuCrashGuard,
    ) -> Self {
        let mut entries: Vec<BackendEntry> = Vec::new();
        // Keep the first session supplied for each provider, then order them
        // canonically DirectML -> Cuda -> Cpu.
        let mut taken = [false; 3];
        for (provider, session) in sessions {
            let rank = match provider {
                ExecutionProvider::DirectML => 0,
                ExecutionProvider::Cuda => 1,
                ExecutionProvider::Cpu => 2,
            };
            if taken[rank] {
                continue;
            }
            taken[rank] = true;
            entries.push(BackendEntry {
                provider,
                session,
                faulted: false,
            });
        }
        entries.sort_by_key(|entry| match entry.provider {
            ExecutionProvider::DirectML => 0,
            ExecutionProvider::Cuda => 1,
            ExecutionProvider::Cpu => 2,
        });
        Self {
            decoder: Box::new(decoder),
            preprocess,
            backends: Mutex::new(entries),
            guard,
            timing: Mutex::new(TimingStats::new(512)),
            last_provider: Mutex::new(None),
            last_error: Mutex::new(None),
            fallback_count: AtomicU64::new(0),
        }
    }

    /// Convenience constructor for a single backend.
    pub fn with_single_session(
        decoder: impl DetectionDecoder + 'static,
        preprocess: PreprocessConfig,
        provider: ExecutionProvider,
        session: Box<dyn InferenceSession>,
    ) -> Self {
        Self::from_sessions(decoder, preprocess, vec![(provider, session)])
    }

    /// Use the default [`YoloDecoder`] configured for all 67 token classes.
    pub fn with_yolo(
        preprocess: PreprocessConfig,
        sessions: Vec<(ExecutionProvider, Box<dyn InferenceSession>)>,
        yolo: YoloDecoder,
    ) -> Self {
        Self::from_sessions(yolo, preprocess, sessions)
    }

    /// Load sessions for every healthy provider in `chain`, skipping providers
    /// disabled by `guard` and continuing on load failure. If no provider could
    /// be loaded an [`VisionError::AllBackendsFailed`] is returned.
    pub fn load(
        decoder: impl DetectionDecoder + 'static,
        preprocess: PreprocessConfig,
        model_path: &Path,
        chain: &ProviderFallbackChain,
        guard: GpuCrashGuard,
        loader: &dyn SessionLoader,
    ) -> Result<Self, VisionError> {
        let mut sessions = Vec::new();
        let mut errors = Vec::new();
        for &provider in chain.providers() {
            if guard.is_disabled(provider) {
                errors.push(format!("{provider}: disabled by crash guard"));
                continue;
            }
            match loader.load(provider, model_path) {
                Ok(session) => sessions.push((provider, session)),
                Err(err) => {
                    guard.record_fault_with_reason(provider, &err.to_string());
                    errors.push(format!("{provider}: {err}"));
                }
            }
        }
        if sessions.is_empty() {
            return Err(VisionError::AllBackendsFailed(errors.join("; ")));
        }
        Ok(Self::from_sessions_with_guard(
            decoder, preprocess, sessions, guard,
        ))
    }

    pub fn preprocess(
        &self,
        frame: &RgbFrame,
    ) -> Result<(InferenceTensor, LetterboxTransform), VisionError> {
        preprocess_frame(frame, &self.preprocess)
    }

    pub fn guard(&self) -> &GpuCrashGuard {
        &self.guard
    }

    pub fn preprocess_config(&self) -> &PreprocessConfig {
        &self.preprocess
    }

    /// Providers that currently have a loaded, non-faulted backend (in
    /// preference order), ignoring guard-disabled providers.
    pub fn providers(&self) -> Vec<ExecutionProvider> {
        let backends = self
            .backends
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        backends
            .iter()
            .filter(|b| !b.faulted && !self.guard.is_disabled(b.provider))
            .map(|b| b.provider)
            .collect()
    }

    pub fn preferred_provider(&self) -> Option<ExecutionProvider> {
        self.providers().into_iter().next()
    }

    pub fn last_provider(&self) -> Option<ExecutionProvider> {
        *self
            .last_provider
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn fallback_count(&self) -> u64 {
        self.fallback_count.load(Ordering::Relaxed)
    }

    pub fn timing_snapshot(&self) -> TimingSnapshot {
        self.timing
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .snapshot()
    }

    pub fn timing_stats(&self) -> TimingStats {
        self.timing
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Run the full pipeline and surface errors instead of returning an empty
    /// detection list like the infallible [`crate::Detector`] impl.
    pub fn try_detect(&self, frame: &RgbFrame) -> Result<Vec<Detection>, VisionError> {
        let started = Instant::now();
        let result = self.try_detect_inner(frame);
        let elapsed = started.elapsed();
        self.timing
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .record(elapsed);
        match &result {
            Ok(_) => {
                *self
                    .last_error
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
            }
            Err(err) => {
                *self
                    .last_error
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(err.to_string());
            }
        }
        result
    }

    fn try_detect_inner(&self, frame: &RgbFrame) -> Result<Vec<Detection>, VisionError> {
        let (input, transform) = self.preprocess(frame)?;
        let mut backends = self
            .backends
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if backends.is_empty() {
            return Err(VisionError::AllBackendsFailed(
                "no inference backends configured".to_owned(),
            ));
        }
        let mut errors: Vec<String> = Vec::new();
        let mut attempted = false;
        for index in 0..backends.len() {
            let provider = backends[index].provider;
            if backends[index].faulted || self.guard.is_disabled(provider) {
                continue;
            }
            attempted = true;
            let input_name = backends[index]
                .session
                .input_names()
                .into_iter()
                .next()
                .unwrap_or_else(|| input.name.clone());
            let session_input = input.new_named(input_name);
            let run_result = backends[index].session.run(&[session_input]);
            match run_result {
                Ok(outputs) => {
                    self.guard.record_success(provider);
                    let decoded = self.decoder.decode_outputs(&outputs, &transform);
                    match decoded {
                        Ok(detections) => {
                            *self
                                .last_provider
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(provider);
                            return Ok(detections);
                        }
                        Err(err) => {
                            // Decoder errors are model/shape problems, not EP
                            // faults: do not punish the provider, just report.
                            return Err(err);
                        }
                    }
                }
                Err(err) => {
                    backends[index].faulted = true;
                    self.guard
                        .record_fault_with_reason(provider, &err.to_string());
                    errors.push(format!("{provider}: {err}"));
                    if index + 1 < backends.len() {
                        self.fallback_count.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }
        if !attempted {
            return Err(VisionError::AllBackendsFailed(format!(
                "all execution providers are disabled or faulted ({})",
                errors.join("; ")
            )));
        }
        Err(VisionError::AllBackendsFailed(errors.join("; ")))
    }
}

impl crate::Detector for OnnxDetector {
    fn detect(&self, frame: &RgbFrame) -> Vec<Detection> {
        self.try_detect(frame).unwrap_or_default()
    }
}

/// Greedy CTC decoder with configurable alphabet. Blank is a dedicated class
/// index (default: one past the last alphabet symbol).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtcDecoder {
    alphabet: Vec<String>,
    blank_index: usize,
}

impl CtcDecoder {
    /// Alphabet excluding the blank symbol; blank defaults to `alphabet.len()`.
    pub fn new(alphabet: Vec<String>) -> Self {
        let blank_index = alphabet.len();
        Self {
            alphabet,
            blank_index,
        }
    }

    pub fn from_chars(alphabet: &str) -> Self {
        Self::new(alphabet.chars().map(|c| c.to_string()).collect())
    }

    /// Override the blank class index (0..=alphabet.len()). If `blank_index`
    /// is inside the alphabet range, logit indices after it shift by one when
    /// mapped back to alphabet symbols.
    pub fn with_blank_index(mut self, blank_index: usize) -> Self {
        self.blank_index = blank_index.min(self.alphabet.len());
        self
    }

    pub fn alphabet(&self) -> &[String] {
        &self.alphabet
    }

    pub fn blank_index(&self) -> usize {
        self.blank_index
    }

    /// Number of logit classes expected: alphabet length + 1 blank.
    pub fn num_classes(&self) -> usize {
        self.alphabet.len() + 1
    }

    fn symbol_for(&self, class_index: usize) -> Option<&str> {
        if class_index == self.blank_index || class_index > self.alphabet.len() {
            return None;
        }
        let alphabet_index = if class_index < self.blank_index {
            class_index
        } else {
            class_index - 1
        };
        self.alphabet.get(alphabet_index).map(String::as_str)
    }

    /// Greedy CTC decode over logits shaped `[T, C]` (or batch-of-one variants
    /// `[1, T, C]`, `[T, 1, C]`, `[C, T]`, `[1, C, T]`).
    /// Returns `(text, mean_confidence_of_emitted_symbols)`.
    pub fn greedy(&self, logits: &InferenceTensor) -> Result<(String, f32), VisionError> {
        let classes = self.num_classes();
        let (steps, class_count, layout) = self.resolve_layout(logits, classes)?;
        let mut prev_index: Option<usize> = None;
        let mut text = String::new();
        let mut confidence_sum = 0.0f32;
        let mut emitted = 0usize;
        for t in 0..steps {
            let mut probs = Vec::with_capacity(class_count);
            for c in 0..class_count {
                let value = match layout {
                    CtcLayout::TimeMajor => logits.data[t * class_count + c],
                    CtcLayout::ClassMajor => logits.data[c * steps + t],
                };
                probs.push(value);
            }
            let (best_index, best_prob) = argmax_softmax(&probs)?;
            if Some(best_index) != prev_index && best_index != self.blank_index {
                if let Some(symbol) = self.symbol_for(best_index) {
                    text.push_str(symbol);
                    confidence_sum += best_prob;
                    emitted += 1;
                }
            }
            prev_index = Some(best_index);
        }
        let confidence = if emitted == 0 {
            0.0
        } else {
            confidence_sum / emitted as f32
        };
        Ok((text, confidence))
    }

    fn resolve_layout(
        &self,
        tensor: &InferenceTensor,
        classes: usize,
    ) -> Result<(usize, usize, CtcLayout), VisionError> {
        match tensor.shape.as_slice() {
            [t, c] => {
                if *c == classes {
                    Ok((*t, *c, CtcLayout::TimeMajor))
                } else if *t == classes {
                    Ok((*c, *t, CtcLayout::ClassMajor))
                } else {
                    Err(self.ctc_shape_error(&tensor.shape, classes))
                }
            }
            [1, second, third] => {
                if *third == classes {
                    // [1, T, C]
                    Ok((*second, *third, CtcLayout::TimeMajor))
                } else if *second == classes {
                    // [1, C, T]
                    Ok((*third, *second, CtcLayout::ClassMajor))
                } else {
                    Err(self.ctc_shape_error(&tensor.shape, classes))
                }
            }
            [second, 1, third] => {
                if *third == classes {
                    // [T, 1, C]
                    Ok((*second, *third, CtcLayout::TimeMajor))
                } else {
                    Err(self.ctc_shape_error(&tensor.shape, classes))
                }
            }
            _ => Err(self.ctc_shape_error(&tensor.shape, classes)),
        }
    }

    fn ctc_shape_error(&self, shape: &[usize], classes: usize) -> VisionError {
        VisionError::InvalidTensor(format!(
            "CTC tensor shape {shape:?} does not match {classes} classes ({} alphabet symbols + blank)",
            self.alphabet.len()
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CtcLayout {
    TimeMajor,
    ClassMajor,
}

fn argmax_softmax(logits: &[f32]) -> Result<(usize, f32), VisionError> {
    if logits.is_empty() || logits.iter().any(|v| !v.is_finite()) {
        return Err(VisionError::InvalidTensor(
            "CTC logits must be finite and non-empty".to_owned(),
        ));
    }
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut best_index = 0usize;
    let mut best_logit = f32::NEG_INFINITY;
    let mut sum = 0.0f32;
    for (index, &value) in logits.iter().enumerate() {
        sum += (value - max).exp();
        if value > best_logit {
            best_logit = value;
            best_index = index;
        }
    }
    if sum <= 0.0 || !sum.is_finite() {
        return Err(VisionError::InvalidTensor(
            "CTC softmax normalization failed".to_owned(),
        ));
    }
    let prob = ((best_logit - max).exp()) / sum;
    Ok((best_index, prob))
}

/// ONNX OCR engine using an [`InferenceSession`] + [`CtcDecoder`].
pub struct OnnxOcrEngine {
    session: Box<dyn InferenceSession>,
    decoder: CtcDecoder,
    input_width: u32,
    input_height: u32,
    channels: u8,
    pad_color: [u8; 3],
}

impl std::fmt::Debug for OnnxOcrEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OnnxOcrEngine")
            .field("provider", &self.session.provider())
            .field("input_width", &self.input_width)
            .field("input_height", &self.input_height)
            .field("alphabet_len", &self.decoder.alphabet().len())
            .finish()
    }
}

impl OnnxOcrEngine {
    pub fn new(session: Box<dyn InferenceSession>, alphabet: Vec<String>) -> Self {
        Self {
            session,
            decoder: CtcDecoder::new(alphabet),
            input_width: 256,
            input_height: 32,
            channels: 1,
            pad_color: [0, 0, 0],
        }
    }

    /// Alphabet supplied as a string (one character per class).
    pub fn from_chars(session: Box<dyn InferenceSession>, alphabet: &str) -> Self {
        Self::new(session, alphabet.chars().map(|c| c.to_string()).collect())
    }

    pub fn with_decoder(mut self, decoder: CtcDecoder) -> Self {
        self.decoder = decoder;
        self
    }

    pub fn with_input_size(mut self, width: u32, height: u32) -> Self {
        self.input_width = width.max(1);
        self.input_height = height.max(1);
        self
    }

    /// `1` = grayscale input, `3` = RGB input.
    pub fn with_channels(mut self, channels: u8) -> Self {
        self.channels = if channels == 3 { 3 } else { 1 };
        self
    }

    pub fn with_pad_color(mut self, pad_color: [u8; 3]) -> Self {
        self.pad_color = pad_color;
        self
    }

    pub fn decoder(&self) -> &CtcDecoder {
        &self.decoder
    }

    pub fn preprocess(
        &self,
        frame: &RgbFrame,
        region: Option<BoundingBox>,
    ) -> Result<(InferenceTensor, BoundingBox), VisionError> {
        let (cropped, bbox) = match region {
            Some(region) => (
                crop_frame(frame, region)?,
                clamp_bbox(region, frame.width(), frame.height()),
            ),
            None => (
                frame.clone(),
                BoundingBox::new(0.0, 0.0, frame.width() as f32, frame.height() as f32),
            ),
        };
        let (letterboxed, _) = resize_letterbox(
            &cropped,
            self.input_width,
            self.input_height,
            self.pad_color,
        )?;
        let w = self.input_width as usize;
        let h = self.input_height as usize;
        let channels = self.channels as usize;
        let mut data = vec![0.0f32; channels * h * w];
        for y in 0..h {
            for x in 0..w {
                let px = letterboxed.pixel(x as u32, y as u32);
                if channels == 1 {
                    data[y * w + x] = rgb_to_gray(px) as f32 / 255.0;
                } else {
                    for c in 0..3 {
                        data[(c * h + y) * w + x] = px[c] as f32 / 255.0;
                    }
                }
            }
        }
        let tensor = InferenceTensor::new("input", vec![1, channels, h, w], data)?;
        Ok((tensor, bbox))
    }
}

impl OcrEngine for OnnxOcrEngine {
    fn name(&self) -> &'static str {
        "onnx-ctc"
    }

    fn read_text(
        &self,
        frame: &RgbFrame,
        region: Option<BoundingBox>,
    ) -> Result<Vec<TextRegion>, VisionError> {
        let (mut input, bbox) = self.preprocess(frame, region)?;
        if let Some(name) = self.session.input_names().into_iter().next() {
            input.name = name;
        }
        let outputs = self.session.run(&[input])?;
        let logits = outputs.first().ok_or_else(|| {
            VisionError::InvalidTensor("OCR session returned no output tensors".to_owned())
        })?;
        let (text, confidence) = self.decoder.greedy(logits)?;
        if text.is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![TextRegion {
            text,
            confidence,
            bbox,
        }])
    }
}

fn clamp_bbox(bbox: BoundingBox, frame_width: u32, frame_height: u32) -> BoundingBox {
    let x0 = bbox.x.clamp(0.0, frame_width as f32);
    let y0 = bbox.y.clamp(0.0, frame_height as f32);
    let x1 = (bbox.x + bbox.width).clamp(0.0, frame_width as f32);
    let y1 = (bbox.y + bbox.height).clamp(0.0, frame_height as f32);
    BoundingBox::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
}

/// Runtime discovery and session-creation facade for ONNX Runtime dynamic
/// loading. With the `onnx` feature enabled it delegates to the `ort` crate's
/// `load-dynamic` support; otherwise it returns a clean
/// [`VisionError::Unsupported`] error while the rest of the vision stack
/// (including `MockInferenceSession`) remains fully functional.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicOnnxBackend {
    library_path: Option<PathBuf>,
    providers: ProviderFallbackChain,
}

impl Default for DynamicOnnxBackend {
    fn default() -> Self {
        Self::from_env()
    }
}

impl DynamicOnnxBackend {
    pub fn new(providers: ProviderFallbackChain) -> Self {
        Self {
            library_path: None,
            providers,
        }
    }

    /// Read `NECTARPILOT_ORT_PATH` / `ORT_DYLIB_PATH` for an explicit runtime
    /// path and use the default DirectML -> CUDA -> CPU provider chain.
    pub fn from_env() -> Self {
        let library_path = std::env::var_os("NECTARPILOT_ORT_PATH")
            .or_else(|| std::env::var_os("ORT_DYLIB_PATH"))
            .map(PathBuf::from);
        Self {
            library_path,
            providers: ProviderFallbackChain::default(),
        }
    }

    pub fn with_library_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.library_path = Some(path.into());
        self
    }

    pub fn with_chain(mut self, providers: ProviderFallbackChain) -> Self {
        self.providers = providers;
        self
    }

    pub fn library_path(&self) -> Option<&Path> {
        self.library_path.as_deref()
    }

    pub fn providers(&self) -> &ProviderFallbackChain {
        &self.providers
    }

    /// Candidate runtime library locations probed by [`Self::discover_library`].
    pub fn candidates(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(path) = &self.library_path {
            out.push(path.clone());
        }
        let file_name = if cfg!(target_os = "windows") {
            "onnxruntime.dll"
        } else if cfg!(target_os = "macos") {
            "libonnxruntime.dylib"
        } else {
            "libonnxruntime.so"
        };
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                out.push(dir.join(file_name));
                out.push(dir.join("dependencies").join("windows").join(file_name));
                out.push(dir.join("dependencies").join("linux").join(file_name));
            }
        }
        out.push(PathBuf::from("dependencies/windows").join(file_name));
        out.push(PathBuf::from("dependencies/windows/onnxruntime-cuda-dml").join(file_name));
        out.push(PathBuf::from(file_name));
        out
    }

    /// First candidate that exists on disk.
    pub fn discover_library(&self) -> Option<PathBuf> {
        self.candidates().into_iter().find(|p| p.is_file())
    }

    pub fn runtime_available(&self) -> bool {
        self.discover_library().is_some()
    }

    pub fn provider_statuses(&self, guard: &GpuCrashGuard) -> Vec<ProviderStatus> {
        guard.statuses()
    }

    /// Create a real ONNX Runtime session for `provider` and `model_path`.
    pub fn create_session(
        &self,
        provider: ExecutionProvider,
        model_path: &Path,
    ) -> Result<Box<dyn InferenceSession>, VisionError> {
        ort_runtime::create_session(provider, model_path, self.library_path.as_deref())
    }
}

impl SessionLoader for DynamicOnnxBackend {
    fn load(
        &self,
        provider: ExecutionProvider,
        model_path: &Path,
    ) -> Result<Box<dyn InferenceSession>, VisionError> {
        self.create_session(provider, model_path)
    }
}

#[cfg(not(feature = "onnx"))]
mod ort_runtime {
    use super::*;

    pub fn create_session(
        provider: ExecutionProvider,
        _model_path: &Path,
        _library_path: Option<&Path>,
    ) -> Result<Box<dyn InferenceSession>, VisionError> {
        Err(VisionError::Unsupported(format!(
            "ONNX Runtime support for '{provider}' was not compiled in; rebuild nectarpilot-vision with --features onnx and provide onnxruntime.dll via NECTARPILOT_ORT_PATH/ORT_DYLIB_PATH"
        )))
    }
}

#[cfg(feature = "onnx")]
mod ort_runtime {
    use super::*;
    use ort::session::Session;
    use ort::value::Tensor;

    static ORT_ENV: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();

    fn environment(
        library_path: Option<&Path>,
    ) -> Result<ort::environment::Environment, VisionError> {
        let result = ORT_ENV.get_or_init(|| {
            let builder = match library_path {
                Some(path) => ort::init_from(path).map_err(|err| {
                    format!(
                        "failed to load ONNX Runtime from '{}': {err}",
                        path.display()
                    )
                })?,
                None => {
                    let default_lib = if cfg!(windows) {
                        "onnxruntime.dll"
                    } else if cfg!(target_os = "macos") {
                        "libonnxruntime.dylib"
                    } else {
                        "libonnxruntime.so"
                    };
                    ort::init_from(default_lib).map_err(|err| {
                        format!(
                            "failed to load ONNX Runtime from '{default_lib}': {err}"
                        )
                    })?
                }
            };
            builder
                .with_name("NectarPilot")
                .build()
                .map_err(|err| format!("failed to initialize ONNX Runtime environment: {err}"))
        });
        match result {
            Ok(env) => Ok(env.clone()),
            Err(message) => Err(VisionError::Inference(message.clone())),
        }
    }

    fn ort_err(error: impl std::fmt::Display) -> VisionError {
        VisionError::Inference(error.to_string())
    }

    pub struct OrtInferenceSession {
        session: Mutex<Session>,
        provider: ExecutionProvider,
        model_name: String,
        input_names: Vec<String>,
        output_names: Vec<String>,
    }

    impl OrtInferenceSession {
        /// Create a real ONNX Runtime session for `provider` and `model_path`,
        /// dynamically loading the runtime from `library_path` (or via ort's
        /// default `load-dynamic` search).
        pub fn create(
            provider: ExecutionProvider,
            model_path: &Path,
            library_path: Option<&Path>,
        ) -> Result<Self, VisionError> {
            let env = environment(library_path)?;
            let mut builder =
                Session::builder(&env).map_err(|err| VisionError::ExecutionProvider {
                    provider: provider.as_str().to_owned(),
                    message: format!("failed to create session builder: {err}"),
                })?;
            builder = match provider {
                ExecutionProvider::DirectML => builder
                    .with_execution_providers([ort::ep::DirectML::default().build()])
                    .map_err(|err| VisionError::ExecutionProvider {
                        provider: provider.as_str().to_owned(),
                        message: format!("DirectML provider registration failed: {err}"),
                    })?,
                ExecutionProvider::Cuda => builder
                    .with_execution_providers([ort::ep::CUDA::default().build()])
                    .map_err(|err| VisionError::ExecutionProvider {
                        provider: provider.as_str().to_owned(),
                        message: format!("CUDA provider registration failed: {err}"),
                    })?,
                ExecutionProvider::Cpu => builder,
            };
            let session = builder.commit_from_file(model_path).map_err(|err| {
                VisionError::ExecutionProvider {
                    provider: provider.as_str().to_owned(),
                    message: format!("failed to load model '{}': {err}", model_path.display()),
                }
            })?;
            let input_names = session
                .inputs()
                .iter()
                .map(|outlet| outlet.name().to_owned())
                .collect();
            let output_names = session
                .outputs()
                .iter()
                .map(|outlet| outlet.name().to_owned())
                .collect();
            let model_name = model_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("model")
                .to_owned();
            Ok(Self {
                session: Mutex::new(session),
                provider,
                model_name,
                input_names,
                output_names,
            })
        }
    }

    impl InferenceSession for OrtInferenceSession {
        fn provider(&self) -> ExecutionProvider {
            self.provider
        }

        fn model_name(&self) -> &str {
            &self.model_name
        }

        fn input_names(&self) -> Vec<String> {
            self.input_names.clone()
        }

        fn output_names(&self) -> Vec<String> {
            self.output_names.clone()
        }

        fn run(&self, inputs: &[InferenceTensor]) -> Result<Vec<InferenceTensor>, VisionError> {
            let mut guard = self
                .session
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut named_inputs: Vec<(String, ort::session::SessionInputValue<'_>)> =
                Vec::with_capacity(inputs.len());
            // Build tensors first so they outlive SessionInputValue borrows.
            let mut values = Vec::with_capacity(inputs.len());
            for input in inputs {
                let tensor = Tensor::<f32>::from_array((input.shape.clone(), input.data.clone()))
                    .map_err(ort_err)?;
                values.push(tensor);
            }
            for (input, value) in inputs.iter().zip(values) {
                named_inputs.push((input.name.clone(), value.into()));
            }
            let outputs =
                guard
                    .run(named_inputs)
                    .map_err(|err| VisionError::ExecutionProvider {
                        provider: self.provider.as_str().to_owned(),
                        message: err.to_string(),
                    })?;
            let mut result = Vec::with_capacity(outputs.len());
            for index in 0..outputs.len() {
                let value = &outputs[index];
                let (shape, data) = value.try_extract_tensor::<f32>().map_err(|err| {
                    VisionError::InvalidTensor(format!("output tensor {index} is not f32: {err}"))
                })?;
                let dims: Vec<usize> = shape.iter().map(|&d| d.max(0) as usize).collect();
                let name = self
                    .output_names
                    .get(index)
                    .cloned()
                    .unwrap_or_else(|| format!("output{index}"));
                result.push(InferenceTensor::new(name, dims, data.to_vec())?);
            }
            Ok(result)
        }
    }

    pub fn create_session(
        provider: ExecutionProvider,
        model_path: &Path,
        library_path: Option<&Path>,
    ) -> Result<Box<dyn InferenceSession>, VisionError> {
        OrtInferenceSession::create(provider, model_path, library_path)
            .map(|session| Box::new(session) as Box<dyn InferenceSession>)
    }
}

#[cfg(feature = "onnx")]
pub use ort_runtime::OrtInferenceSession as OnnxRuntimeSession;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Detector, RgbFrame};
    use nectarpilot_core::TokenClass;

    fn yolo_output(
        cx: f32,
        cy: f32,
        w: f32,
        h: f32,
        score0: f32,
        score1: f32,
    ) -> Vec<InferenceTensor> {
        // [1, 4+C=6] without objectness.
        let data = vec![cx, cy, w, h, score0, score1];
        vec![InferenceTensor::new("output0", vec![1, 6], data).unwrap()]
    }

    #[test]
    fn provider_chain_defaults_to_directml_cuda_cpu() {
        let chain = ProviderFallbackChain::default();
        assert_eq!(
            chain.providers(),
            &[
                ExecutionProvider::DirectML,
                ExecutionProvider::Cuda,
                ExecutionProvider::Cpu
            ]
        );
        // Deduplicates and appends CPU.
        let chain = ProviderFallbackChain::new(vec![
            ExecutionProvider::Cuda,
            ExecutionProvider::Cuda,
            ExecutionProvider::DirectML,
        ]);
        assert_eq!(
            chain.providers(),
            &[
                ExecutionProvider::Cuda,
                ExecutionProvider::DirectML,
                ExecutionProvider::Cpu
            ]
        );
        assert_eq!(
            ProviderFallbackChain::new(vec![]).providers(),
            ProviderFallbackChain::default().providers()
        );
        assert!(ExecutionProvider::DirectML.is_gpu());
        assert!(!ExecutionProvider::Cpu.is_gpu());
        assert_eq!(ExecutionProvider::Cuda.as_str(), "cuda");
    }

    #[test]
    fn gpu_crash_guard_tracks_consecutive_faults_and_disables_process_wide() {
        let guard = GpuCrashGuard::new(2);
        assert!(!guard.is_disabled(ExecutionProvider::Cuda));
        assert!(!guard.record_fault(ExecutionProvider::Cuda));
        let status = guard.status(ExecutionProvider::Cuda);
        assert_eq!(status.consecutive_failures, 1);
        assert_eq!(status.total_failures, 1);
        assert!(!status.disabled);

        // Success resets the consecutive streak.
        guard.record_success(ExecutionProvider::Cuda);
        assert_eq!(
            guard.status(ExecutionProvider::Cuda).consecutive_failures,
            0
        );
        assert!(!guard.record_fault(ExecutionProvider::Cuda));
        assert!(guard.record_fault_with_reason(ExecutionProvider::Cuda, "device lost"));
        assert!(guard.is_disabled(ExecutionProvider::Cuda));
        let status = guard.status(ExecutionProvider::Cuda);
        assert!(status.disabled);
        assert!(status.disabled_reason.unwrap().contains("device lost"));
        assert_eq!(status.total_successes, 1);

        // Clones share process-wide state.
        let clone = guard.clone();
        assert!(clone.is_disabled(ExecutionProvider::Cuda));
        clone.reenable(ExecutionProvider::Cuda);
        assert!(!guard.is_disabled(ExecutionProvider::Cuda));

        // CPU is tracked but never auto-disabled.
        let guard1 = GpuCrashGuard::new(1);
        assert!(!guard1.record_fault(ExecutionProvider::Cpu));
        assert!(!guard1.record_fault(ExecutionProvider::Cpu));
        assert!(!guard1.is_disabled(ExecutionProvider::Cpu));
        assert_eq!(guard1.status(ExecutionProvider::Cpu).total_failures, 2);

        // Fallback selection skips disabled GPU providers.
        let chain = ProviderFallbackChain::default();
        let guard = GpuCrashGuard::new(1);
        guard.record_fault(ExecutionProvider::DirectML);
        assert!(guard.is_disabled(ExecutionProvider::DirectML));
        assert_eq!(guard.select_provider(&chain), Some(ExecutionProvider::Cuda));
        assert_eq!(
            guard.fallback_after_fault(ExecutionProvider::DirectML, &chain),
            Some(ExecutionProvider::Cuda)
        );
        guard.record_fault(ExecutionProvider::Cuda);
        assert_eq!(guard.select_provider(&chain), Some(ExecutionProvider::Cpu));
        assert_eq!(
            guard.fallback_after_fault(ExecutionProvider::Cuda, &chain),
            Some(ExecutionProvider::Cpu)
        );
        guard.record_fault(ExecutionProvider::Cpu);
        assert_eq!(guard.select_provider(&chain), Some(ExecutionProvider::Cpu));

        // Global guard has the documented default threshold.
        let global = GpuCrashGuard::global();
        assert_eq!(global.fault_threshold(), DEFAULT_GPU_FAULT_THRESHOLD);
    }

    #[test]
    fn timing_stats_percentiles_and_ring_capacity() {
        let mut stats = TimingStats::new(100);
        for i in 1..=100u64 {
            stats.record_us(i);
        }
        assert_eq!(stats.len(), 100);
        assert_eq!(stats.total_recorded(), 100);
        assert_eq!(stats.p50_us(), 50);
        assert_eq!(stats.p95_us(), 95);
        assert_eq!(stats.p99_us(), 99);
        assert!((stats.mean_us() - 50.5).abs() < 1e-9);
        assert_eq!(stats.max_us(), 100);
        let snap = stats.snapshot();
        assert_eq!(snap.p95_us, 95);
        assert_eq!(snap.total_samples, 100);

        // Bounded ring keeps the most recent samples.
        let mut ring = TimingStats::new(4);
        for us in [10u64, 20, 30, 40, 50, 60] {
            ring.record_us(us);
        }
        assert_eq!(ring.len(), 4);
        assert_eq!(ring.total_recorded(), 6);
        assert_eq!(ring.max_us(), 60);
        assert_eq!(ring.p50_us(), 40);
        ring.record(Duration::from_micros(70));
        assert_eq!(ring.max_us(), 70);
        ring.reset();
        assert!(ring.is_empty());
        assert_eq!(ring.p50_us(), 0);

        // Empty stats are zero.
        let mut empty = TimingStats::new(8);
        empty.record_us(1234);
        assert_eq!(empty.snapshot().p50_us, 1234);
        let empty = TimingStats::new(8);
        assert_eq!(empty.snapshot(), TimingSnapshot::default());
    }

    #[test]
    fn preprocess_letterboxes_normalizes_and_supports_nhwc() {
        let mut frame = RgbFrame::filled(100, 50, [255, 0, 0]);
        frame.set_pixel(0, 0, [255, 255, 255]);
        let config = PreprocessConfig::new(64, 64).with_pad_color([1, 2, 3]);
        let (tensor, transform) = preprocess_frame(&frame, &config).unwrap();
        assert_eq!(tensor.shape, vec![1, 3, 64, 64]);
        assert_eq!(transform.pad_y, 16);
        assert_eq!(transform.resized_height, 32);
        // Top-left padding pixel (0,0) is pad color [1,2,3] scaled by 1/255.
        assert!((tensor.data[0] - 1.0 / 255.0).abs() < 1e-6);
        assert!((tensor.data[64 * 64] - 2.0 / 255.0).abs() < 1e-6);
        assert!((tensor.data[2 * 64 * 64] - 3.0 / 255.0).abs() < 1e-6);
        // Red pixel inside content area at (5, pad_y): R=1, G=0, B=0.
        let idx = 16 * 64 + 5;
        assert!((tensor.data[idx] - 1.0).abs() < 1e-6);
        assert!((tensor.data[64 * 64 + idx] - 0.0).abs() < 1e-6);
        // The overridden white source pixel (0,0) sits at content (0, pad_y)
        // and is white in all channels.
        let white_idx = 16 * 64;
        assert!((tensor.data[white_idx] - 1.0).abs() < 1e-6);
        assert!((tensor.data[64 * 64 + white_idx] - 1.0).abs() < 1e-6);
        assert!(tensor.data.iter().all(|v| v.is_finite()));

        let config_nhwc = PreprocessConfig::new(64, 64).with_layout(TensorLayout::Nhwc);
        let (nhwc, _) = preprocess_frame(&frame, &config_nhwc).unwrap();
        assert_eq!(nhwc.shape, vec![1, 3, 64, 64]);
        assert_eq!(nhwc.data.len(), tensor.data.len());
        // Pixel (10, 20) NHWC offset vs NCHW offset carry the same channels.
        let px_nchw = [
            tensor.data[20 * 64 + 10],
            tensor.data[64 * 64 + 20 * 64 + 10],
            tensor.data[2 * 64 * 64 + 20 * 64 + 10],
        ];
        let base = (20 * 64 + 10) * 3;
        assert_eq!(&nhwc.data[base..base + 3], &px_nchw);

        // Invalid std rejected.
        let bad = PreprocessConfig::new(64, 64).with_std([1.0, 0.0, 1.0]);
        assert!(preprocess_frame(&frame, &bad).is_err());
    }

    #[test]
    fn onnx_detector_lock_free_pipeline_with_mock_session() {
        let frame = RgbFrame::filled(64, 64, [0, 0, 0]);
        let outputs = yolo_output(32.0, 32.0, 20.0, 10.0, 0.9, 0.0);
        let session = MockInferenceSession::new(ExecutionProvider::Cpu, outputs);
        let decoder = YoloDecoder::new(vec![TokenClass::Honey, TokenClass::Pollen], 0.3, 0.5);
        let detector = OnnxDetector::from_sessions_with_guard(
            decoder,
            PreprocessConfig::new(64, 64),
            vec![(ExecutionProvider::Cpu, Box::new(session))],
            GpuCrashGuard::new(2),
        );
        let dets = detector.detect(&frame);
        assert_eq!(dets.len(), 1);
        assert_eq!(dets[0].class_id, "honey");
        // Box 20x10 centered at 32,32 -> x=22, y=27, same in source frame.
        assert!((dets[0].bbox.x - 22.0).abs() < 1e-4);
        assert!((dets[0].bbox.y - 27.0).abs() < 1e-4);
        assert_eq!(detector.preferred_provider(), Some(ExecutionProvider::Cpu));
        assert_eq!(detector.last_provider(), Some(ExecutionProvider::Cpu));
        let snap = detector.timing_snapshot();
        assert_eq!(snap.samples, 1);
        assert_eq!(snap.total_samples, 1);
    }

    #[test]
    fn onnx_detector_falls_back_when_provider_load_fails() {
        let frame = RgbFrame::filled(64, 64, [0, 0, 0]);
        let loaded = yolo_output(32.0, 32.0, 10.0, 10.0, 0.8, 0.0);
        let loader = MockSessionLoader::new()
            .with_failure(ExecutionProvider::DirectML, "DirectML adapter missing")
            .with_outputs(ExecutionProvider::Cuda, loaded.clone())
            .with_outputs(ExecutionProvider::Cpu, loaded.clone());
        let guard = GpuCrashGuard::new(1);
        let decoder = YoloDecoder::new(vec![TokenClass::Honey, TokenClass::Pollen], 0.3, 0.5);
        let detector = OnnxDetector::load(
            decoder,
            PreprocessConfig::new(64, 64),
            Path::new("model.onnx"),
            &ProviderFallbackChain::default(),
            guard.clone(),
            &loader,
        )
        .unwrap();
        assert_eq!(
            loader.attempts(),
            vec![
                ExecutionProvider::DirectML,
                ExecutionProvider::Cuda,
                ExecutionProvider::Cpu
            ]
        );
        // DirectML load fault hit the threshold (1) and is disabled.
        assert!(guard.is_disabled(ExecutionProvider::DirectML));
        assert_eq!(
            detector.providers(),
            vec![ExecutionProvider::Cuda, ExecutionProvider::Cpu]
        );
        let dets = detector.try_detect(&frame).unwrap();
        assert_eq!(dets.len(), 1);
        assert_eq!(detector.last_provider(), Some(ExecutionProvider::Cuda));
        assert_eq!(detector.fallback_count(), 0);
    }

    #[test]
    fn onnx_detector_falls_back_on_runtime_fault_and_guard_disables_after_threshold() {
        let frame = RgbFrame::filled(64, 64, [0, 0, 0]);
        let loaded = yolo_output(32.0, 32.0, 10.0, 10.0, 0.8, 0.0);
        let guard = GpuCrashGuard::new(2);
        let decoder = || YoloDecoder::new(vec![TokenClass::Honey, TokenClass::Pollen], 0.3, 0.5);

        // First detector: DirectML session faults at inference, Cuda works.
        let sessions: Vec<(ExecutionProvider, Box<dyn InferenceSession>)> = vec![
            (
                ExecutionProvider::DirectML,
                Box::new(MockInferenceSession::failing(
                    ExecutionProvider::DirectML,
                    "device removed",
                )),
            ),
            (
                ExecutionProvider::Cuda,
                Box::new(MockInferenceSession::new(
                    ExecutionProvider::Cuda,
                    loaded.clone(),
                )),
            ),
            (
                ExecutionProvider::Cpu,
                Box::new(MockInferenceSession::new(
                    ExecutionProvider::Cpu,
                    loaded.clone(),
                )),
            ),
        ];
        // Supply sessions deliberately out of order to verify canonical sorting.
        let detector = OnnxDetector::from_sessions_with_guard(
            decoder(),
            PreprocessConfig::new(64, 64),
            sessions,
            guard.clone(),
        );
        assert_eq!(
            detector.providers(),
            vec![
                ExecutionProvider::DirectML,
                ExecutionProvider::Cuda,
                ExecutionProvider::Cpu
            ]
        );
        let dets = detector.try_detect(&frame).unwrap();
        assert_eq!(dets.len(), 1);
        assert_eq!(detector.last_provider(), Some(ExecutionProvider::Cuda));
        assert_eq!(detector.fallback_count(), 1);
        // First fault is recorded but threshold 2 not reached yet.
        assert_eq!(
            guard
                .status(ExecutionProvider::DirectML)
                .consecutive_failures,
            1
        );
        assert!(!guard.is_disabled(ExecutionProvider::DirectML));

        // Subsequent frames on the same detector skip the faulted DirectML
        // backend without recording more guard faults.
        let dets = detector.try_detect(&frame).unwrap();
        assert_eq!(dets.len(), 1);
        assert_eq!(guard.status(ExecutionProvider::DirectML).total_failures, 1);
        assert_eq!(detector.fallback_count(), 1);

        // A new detector (same guard) tries DirectML again; the second
        // consecutive fault disables DirectML process-wide.
        let second = OnnxDetector::from_sessions_with_guard(
            decoder(),
            PreprocessConfig::new(64, 64),
            vec![
                (
                    ExecutionProvider::DirectML,
                    Box::new(MockInferenceSession::failing(
                        ExecutionProvider::DirectML,
                        "device removed again",
                    )),
                ),
                (
                    ExecutionProvider::Cuda,
                    Box::new(MockInferenceSession::new(
                        ExecutionProvider::Cuda,
                        loaded.clone(),
                    )),
                ),
            ],
            guard.clone(),
        );
        let dets = second.try_detect(&frame).unwrap();
        assert_eq!(dets.len(), 1);
        assert_eq!(second.last_provider(), Some(ExecutionProvider::Cuda));
        assert!(guard.is_disabled(ExecutionProvider::DirectML));
        assert_eq!(guard.status(ExecutionProvider::DirectML).total_failures, 2);
        // Guard-disabled providers are filtered out of the provider list.
        assert_eq!(second.providers(), vec![ExecutionProvider::Cuda]);
    }

    #[test]
    fn onnx_detector_reports_all_backends_failed_cleanly() {
        let frame = RgbFrame::filled(32, 32, [0, 0, 0]);
        let guard = GpuCrashGuard::new(1);
        let loader = MockSessionLoader::new()
            .with_failure(ExecutionProvider::DirectML, "no dml")
            .with_failure(ExecutionProvider::Cuda, "no cuda")
            .with_failure(ExecutionProvider::Cpu, "no cpu");
        let decoder = YoloDecoder::new(vec![TokenClass::Honey], 0.3, 0.5);
        let err = OnnxDetector::load(
            decoder,
            PreprocessConfig::new(32, 32),
            Path::new("missing.onnx"),
            &ProviderFallbackChain::default(),
            guard.clone(),
            &loader,
        )
        .unwrap_err();
        assert!(matches!(err, VisionError::AllBackendsFailed(_)), "{err:?}");
        // GPU providers disabled at threshold 1, CPU never auto-disabled.
        assert!(guard.is_disabled(ExecutionProvider::DirectML));
        assert!(guard.is_disabled(ExecutionProvider::Cuda));
        assert!(!guard.is_disabled(ExecutionProvider::Cpu));

        // Sessions that all fail at inference also surface AllBackendsFailed
        // through try_detect and an empty Vec through Detector::detect.
        let guard = GpuCrashGuard::new(1);
        let detector = OnnxDetector::from_sessions_with_guard(
            YoloDecoder::new(vec![TokenClass::Honey], 0.3, 0.5),
            PreprocessConfig::new(32, 32),
            vec![
                (
                    ExecutionProvider::DirectML,
                    Box::new(MockInferenceSession::failing(
                        ExecutionProvider::DirectML,
                        "boom",
                    )),
                ),
                (
                    ExecutionProvider::Cpu,
                    Box::new(MockInferenceSession::failing(
                        ExecutionProvider::Cpu,
                        "boom cpu",
                    )),
                ),
            ],
            guard,
        );
        let err = detector.try_detect(&frame).unwrap_err();
        assert!(matches!(err, VisionError::AllBackendsFailed(_)), "{err:?}");
        assert_eq!(detector.detect(&frame), Vec::<Detection>::new());
        assert!(detector.last_error().is_some());
        assert_eq!(detector.fallback_count(), 1);

        // A guard that already disabled every provider yields an error too.
        let guard = GpuCrashGuard::new(1);
        guard.disable(ExecutionProvider::DirectML, "test");
        guard.disable(ExecutionProvider::Cpu, "test");
        let detector = OnnxDetector::from_sessions_with_guard(
            YoloDecoder::new(vec![TokenClass::Honey], 0.3, 0.5),
            PreprocessConfig::new(32, 32),
            vec![(
                ExecutionProvider::DirectML,
                Box::new(MockInferenceSession::new(
                    ExecutionProvider::DirectML,
                    yolo_output(16.0, 16.0, 4.0, 4.0, 0.9, 0.0),
                )),
            )],
            guard,
        );
        assert!(detector.try_detect(&frame).is_err());
    }

    #[test]
    fn decoder_errors_are_not_treated_as_provider_faults() {
        let frame = RgbFrame::filled(32, 32, [0, 0, 0]);
        let bad_outputs = vec![InferenceTensor::new("out", vec![1, 2, 3], vec![0.0; 6]).unwrap()];
        let guard = GpuCrashGuard::new(1);
        let detector = OnnxDetector::from_sessions_with_guard(
            YoloDecoder::new(vec![TokenClass::Honey], 0.3, 0.5),
            PreprocessConfig::new(32, 32),
            vec![(
                ExecutionProvider::Cuda,
                Box::new(MockInferenceSession::new(
                    ExecutionProvider::Cuda,
                    bad_outputs,
                )),
            )],
            guard.clone(),
        );
        let err = detector.try_detect(&frame).unwrap_err();
        assert!(matches!(err, VisionError::InvalidTensor(_)), "{err:?}");
        assert!(!guard.is_disabled(ExecutionProvider::Cuda));
        assert_eq!(guard.status(ExecutionProvider::Cuda).total_failures, 0);
    }

    #[test]
    fn ctc_greedy_decoding_collapses_repeats_and_blanks() {
        // alphabet: A, B, space; blank index 3.
        let alphabet = vec!["A".to_owned(), "B".to_owned(), " ".to_owned()];
        let decoder = CtcDecoder::new(alphabet.clone());
        assert_eq!(decoder.blank_index(), 3);
        assert_eq!(decoder.num_classes(), 4);
        let low = -10.0f32;
        // T=7 sequence: A, A, blank, B, B, space, blank -> "AB "
        let seq = [0usize, 0, 3, 1, 1, 2, 3];
        let mut data = Vec::new();
        for idx in seq {
            let mut step = [low; 4];
            step[idx] = 5.0;
            data.extend_from_slice(&step);
        }
        let tensor = InferenceTensor::new("logits", vec![1, 7, 4], data.clone()).unwrap();
        let (text, confidence) = decoder.greedy(&tensor).unwrap();
        assert_eq!(text, "AB ");
        assert!(confidence > 0.97, "confidence {confidence}");

        // Same sequence as [T, C].
        let t_major = InferenceTensor::new("logits", vec![7, 4], data).unwrap();
        assert_eq!(decoder.greedy(&t_major).unwrap().0, "AB ");

        // All blanks -> empty text, zero confidence.
        let blanks: Vec<f32> = (0..3).flat_map(|_| [low, low, low, 5.0]).collect();
        let blank_tensor = InferenceTensor::new("logits", vec![3, 4], blanks).unwrap();
        let (text, conf) = decoder.greedy(&blank_tensor).unwrap();
        assert_eq!(text, "");
        assert_eq!(conf, 0.0);

        // Custom blank at index 0 (alphabet shifts by one).
        let custom = CtcDecoder::new(alphabet).with_blank_index(0);
        assert_eq!(custom.blank_index(), 0);
        // logits classes = blank=0, A=1, B=2, space=3; sequence A(1), blank(0), B(2)
        let seq = [1usize, 0, 2];
        let mut data = Vec::new();
        for idx in seq {
            let mut step = [low; 4];
            step[idx] = 5.0;
            data.extend_from_slice(&step);
        }
        let tensor = InferenceTensor::new("logits", vec![3, 4], data).unwrap();
        assert_eq!(custom.greedy(&tensor).unwrap().0, "AB");

        // Wrong class count rejected.
        let wrong = InferenceTensor::new("logits", vec![3, 5], vec![0.0; 15]).unwrap();
        assert!(matches!(
            decoder.greedy(&wrong),
            Err(VisionError::InvalidTensor(_))
        ));
    }

    #[test]
    fn onnx_ocr_engine_runs_ctc_pipeline_and_returns_text_region() {
        let alphabet = "AB ";
        let low = -10.0f32;
        let seq = [0usize, 0, 3, 1, 3]; // A A blank B blank -> "AB"
        let mut data = Vec::new();
        for idx in seq {
            let mut step = [low; 4];
            step[idx] = 6.0;
            data.extend_from_slice(&step);
        }
        let logits = InferenceTensor::new("output", vec![1, 5, 4], data).unwrap();
        let session = MockInferenceSession::new(ExecutionProvider::Cpu, vec![logits]);
        let region = BoundingBox::new(4.0, 2.0, 40.0, 16.0);
        let engine = OnnxOcrEngine::from_chars(Box::new(session), alphabet)
            .with_input_size(64, 24)
            .with_channels(1);
        assert_eq!(engine.name(), "onnx-ctc");
        let frame = RgbFrame::filled(64, 32, [10, 10, 10]);
        let regions = engine.read_text(&frame, Some(region)).unwrap();
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].text, "AB");
        assert!(regions[0].confidence > 0.95);
        assert_eq!(regions[0].bbox, region);
        // Blanks only -> no text regions.
        let blank_data: Vec<f32> = (0..2).flat_map(|_| [low, low, low, 6.0]).collect();
        let blank = InferenceTensor::new("output", vec![2, 4], blank_data).unwrap();
        let session = MockInferenceSession::new(ExecutionProvider::Cpu, vec![blank]);
        let engine = OnnxOcrEngine::from_chars(Box::new(session), alphabet).with_input_size(32, 16);
        assert!(engine.read_text(&frame, None).unwrap().is_empty());
    }

    #[test]
    fn dynamic_backend_reports_clean_error_without_feature() {
        let backend = DynamicOnnxBackend::new(ProviderFallbackChain::default());
        assert_eq!(backend.providers().providers().len(), 3);
        assert!(
            backend
                .candidates()
                .iter()
                .any(|p| p.ends_with("onnxruntime.dll")
                    || p.to_string_lossy().contains("onnxruntime"))
        );
        let result = backend.create_session(ExecutionProvider::Cpu, Path::new("model.onnx"));
        #[cfg(not(feature = "onnx"))]
        assert!(matches!(result, Err(VisionError::Unsupported(_))));
        #[cfg(feature = "onnx")]
        let _ = result;
        let _ = MockInferenceSession::new;
    }
}
