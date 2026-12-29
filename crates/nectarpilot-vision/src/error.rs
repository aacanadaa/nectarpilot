use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum VisionError {
    #[error("frame dimensions must be non-zero")]
    ZeroDimension,
    #[error("rgb buffer has {actual} bytes, expected {expected}")]
    BufferSize { expected: usize, actual: usize },
}
