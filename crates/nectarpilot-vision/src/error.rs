use thiserror::Error;

/// Error type shared by every vision component.
///
/// M0 variants ([`VisionError::ZeroDimension`] and [`VisionError::BufferSize`])
/// are preserved verbatim. New variants use owned strings/integers only so the
/// enum keeps `PartialEq + Eq`.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum VisionError {
    #[error("frame dimensions must be non-zero")]
    ZeroDimension,
    #[error("rgb buffer has {actual} bytes, expected {expected}")]
    BufferSize { expected: usize, actual: usize },
    #[error("i/o error: {0}")]
    Io(String),
    #[error("invalid model manifest: {0}")]
    InvalidManifest(String),
    #[error("disallowed or unsafe model format: {0}")]
    UnsafeModelFormat(String),
    #[error("license is not on the permissive SPDX allowlist: {0}")]
    DisallowedLicense(String),
    #[error("unsafe model path (traversal or absolute path rejected): {0}")]
    PathTraversal(String),
    #[error("model sha256 mismatch: expected {expected}, actual {actual}")]
    HashMismatch { expected: String, actual: String },
    #[error("model '{0}' was not found in the registry")]
    ModelNotFound(String),
    #[error("invalid tensor: {0}")]
    InvalidTensor(String),
    #[error("inference failed: {0}")]
    Inference(String),
    #[error("execution provider '{provider}' failed: {message}")]
    ExecutionProvider { provider: String, message: String },
    #[error("all inference backends failed: {0}")]
    AllBackendsFailed(String),
    #[error("OCR engine is unavailable: {0}")]
    OcrUnavailable(String),
    #[error("invalid frame region: {0}")]
    InvalidRegion(String),
    #[error("operation is unsupported: {0}")]
    Unsupported(String),
}

impl From<std::io::Error> for VisionError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

impl VisionError {
    /// Whether this error indicates a lost/faulted GPU execution provider
    /// rather than a malformed tensor or decoder bug.
    pub fn is_provider_fault(&self) -> bool {
        matches!(self, Self::ExecutionProvider { .. })
    }
}
