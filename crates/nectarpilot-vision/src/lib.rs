//! Vision abstractions and a dependency-free color-blob baseline detector.
//! Production ONNX/OCR engines implement the same [`Detector`] trait.

pub mod color;
pub mod error;
pub mod frame;
pub mod synthetic;

pub use color::{BlobClass, ColorBlobDetector, RgbRange};
pub use error::VisionError;
pub use frame::RgbFrame;
pub use synthetic::{demo_scene, SyntheticScene, DEMO_HEIGHT, DEMO_WIDTH};

use nectarpilot_core::Detection;

pub trait Detector {
    fn detect(&self, frame: &RgbFrame) -> Vec<Detection>;
}

impl Detector for ColorBlobDetector {
    fn detect(&self, frame: &RgbFrame) -> Vec<Detection> {
        self.detect_all(frame)
    }
}
