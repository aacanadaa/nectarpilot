//! Frame pooling, metadata, color conversion, letterboxing and crop helpers.
//!
//! The pool keeps a bounded number of reusable RGB allocations so the capture
//! loop does not allocate on every frame. Buffers that are released when the
//! pool is already at capacity, or that exceed the configured byte ceiling,
//! are dropped cleanly instead of being retained forever.

use crate::error::VisionError;
use crate::frame::RgbFrame;
use nectarpilot_core::{BoundingBox, Point};
use serde::{Deserialize, Serialize};
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Metadata attached to a captured frame by the platform layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameMeta {
    pub timestamp_ms: u64,
    pub frame_id: u64,
    pub source: String,
    pub capture_mode: String,
}

impl FrameMeta {
    pub fn new(
        timestamp_ms: u64,
        frame_id: u64,
        source: impl Into<String>,
        capture_mode: impl Into<String>,
    ) -> Self {
        Self {
            timestamp_ms,
            frame_id,
            source: source.into(),
            capture_mode: capture_mode.into(),
        }
    }

    /// Convenience metadata for deterministic synthetic test frames.
    pub fn synthetic(frame_id: u64) -> Self {
        Self::new(
            frame_id.saturating_mul(16),
            frame_id,
            "synthetic",
            "synthetic",
        )
    }
}

impl Default for FrameMeta {
    fn default() -> Self {
        Self::new(0, 0, "unknown", "unknown")
    }
}

/// Point-in-time statistics for a [`FramePool`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FramePoolStats {
    pub capacity: usize,
    pub idle: usize,
    pub in_use: usize,
    pub allocated: u64,
    pub reused: u64,
    pub dropped: u64,
}

#[derive(Debug, Default)]
struct PoolCounters {
    allocated: u64,
    reused: u64,
    dropped: u64,
    in_use: usize,
}

struct FramePoolInner {
    capacity: usize,
    max_buffer_bytes: usize,
    idle: Mutex<Vec<RgbFrame>>,
    counters: Mutex<PoolCounters>,
    next_generation: AtomicU64,
}

/// Bounded reusable RGB buffer pool.
#[derive(Clone)]
pub struct FramePool {
    inner: Arc<FramePoolInner>,
}

impl std::fmt::Debug for FramePool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FramePool")
            .field("capacity", &self.inner.capacity)
            .field("max_buffer_bytes", &self.inner.max_buffer_bytes)
            .field("stats", &self.stats())
            .finish()
    }
}

impl FramePool {
    /// Create a pool that retains at most `capacity` buffers (minimum 1).
    pub fn new(capacity: usize) -> Self {
        Self::with_max_buffer_bytes(capacity, 64 * 1024 * 1024)
    }

    /// Create a pool with an explicit per-buffer byte ceiling. Buffers larger
    /// than this are dropped on release so a single oversized capture cannot
    /// pin memory in the pool forever.
    pub fn with_max_buffer_bytes(capacity: usize, max_buffer_bytes: usize) -> Self {
        Self {
            inner: Arc::new(FramePoolInner {
                capacity: capacity.max(1),
                max_buffer_bytes: max_buffer_bytes.max(3),
                idle: Mutex::new(Vec::new()),
                counters: Mutex::new(PoolCounters::default()),
                next_generation: AtomicU64::new(1),
            }),
        }
    }

    pub fn capacity(&self) -> usize {
        self.inner.capacity
    }

    /// Number of buffers currently sitting idle in the pool.
    pub fn idle_count(&self) -> usize {
        self.inner
            .idle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    /// Monotonic acquisition generation, useful for marking stale frames.
    pub fn next_generation(&self) -> u64 {
        self.inner.next_generation.fetch_add(1, Ordering::Relaxed)
    }

    pub fn stats(&self) -> FramePoolStats {
        let idle = self.idle_count();
        let counters = self
            .inner
            .counters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        FramePoolStats {
            capacity: self.inner.capacity,
            idle,
            in_use: counters.in_use,
            allocated: counters.allocated,
            reused: counters.reused,
            dropped: counters.dropped,
        }
    }

    /// Acquire a pooled frame of `width x height` filled with `fill`.
    ///
    /// Reuses an idle allocation when one is available (even if the dimensions
    /// changed, as long as the backing vector has enough capacity).
    pub fn acquire(
        &self,
        width: u32,
        height: u32,
        fill: [u8; 3],
    ) -> Result<PooledFrame, VisionError> {
        if width == 0 || height == 0 {
            return Err(VisionError::ZeroDimension);
        }
        let pixel_count = (width as usize)
            .checked_mul(height as usize)
            .ok_or(VisionError::ZeroDimension)?;
        let byte_count = pixel_count
            .checked_mul(3)
            .ok_or(VisionError::ZeroDimension)?;

        let reused_frame = {
            let mut idle = self
                .inner
                .idle
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            idle.pop()
        };

        let mut counters = self
            .inner
            .counters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let mut data = if let Some(frame) = reused_frame {
            let (_, _, mut buf) = frame.into_rgb();
            buf.clear();
            if buf.capacity() < byte_count {
                buf.reserve(byte_count - buf.capacity());
            }
            counters.reused += 1;
            buf
        } else {
            counters.allocated += 1;
            Vec::with_capacity(byte_count)
        };

        for _ in 0..pixel_count {
            data.extend_from_slice(&fill);
        }
        debug_assert_eq!(data.len(), byte_count);
        counters.in_use += 1;
        drop(counters);

        let frame = RgbFrame::from_rgb_vec(width, height, data)?;
        Ok(PooledFrame {
            frame: Some(frame),
            pool: Arc::clone(&self.inner),
        })
    }

    /// Explicitly return a frame to the pool. Equivalent to dropping a
    /// [`PooledFrame`], but useful when the frame was detached via
    /// [`PooledFrame::into_frame`].
    pub fn release(&self, frame: RgbFrame) {
        let mut counters = self
            .inner
            .counters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        counters.in_use = counters.in_use.saturating_sub(1);
        if frame.as_rgb().len() > self.inner.max_buffer_bytes {
            counters.dropped += 1;
            return;
        }
        let mut idle = self
            .inner
            .idle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if idle.len() < self.inner.capacity {
            idle.push(frame);
        } else {
            counters.dropped += 1;
        }
    }

    /// Discard every idle buffer.
    pub fn clear(&self) {
        let mut idle = self
            .inner
            .idle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let removed = idle.len() as u64;
        idle.clear();
        idle.shrink_to_fit();
        drop(idle);
        let mut counters = self
            .inner
            .counters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        counters.dropped += removed;
    }
}

/// RAII guard for a pooled frame. Returns the backing buffer to its pool when
/// dropped unless detached with [`PooledFrame::into_frame`].
pub struct PooledFrame {
    frame: Option<RgbFrame>,
    pool: Arc<FramePoolInner>,
}

impl PooledFrame {
    /// Detach the frame from the pool. The caller owns the allocation and the
    /// pool's `in_use` counter is decremented.
    pub fn into_frame(mut self) -> RgbFrame {
        let frame = self.frame.take().expect("pooled frame already detached");
        let mut counters = self
            .pool
            .counters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        counters.in_use = counters.in_use.saturating_sub(1);
        frame
    }

    pub fn as_frame(&self) -> &RgbFrame {
        self.frame.as_ref().expect("pooled frame already detached")
    }

    pub fn as_frame_mut(&mut self) -> &mut RgbFrame {
        self.frame.as_mut().expect("pooled frame already detached")
    }
}

impl Deref for PooledFrame {
    type Target = RgbFrame;

    fn deref(&self) -> &Self::Target {
        self.as_frame()
    }
}

impl DerefMut for PooledFrame {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.as_frame_mut()
    }
}

impl Drop for PooledFrame {
    fn drop(&mut self) {
        let Some(frame) = self.frame.take() else {
            return;
        };
        let byte_len = frame.as_rgb().len();
        let mut counters = self
            .pool
            .counters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        counters.in_use = counters.in_use.saturating_sub(1);
        if byte_len > self.pool.max_buffer_bytes {
            counters.dropped += 1;
            return;
        }
        let mut idle = self
            .pool
            .idle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if idle.len() < self.pool.capacity {
            idle.push(frame);
        } else {
            // Pool is full: drop this older-newer frame cleanly.
            counters.dropped += 1;
        }
    }
}

/// Result of a letterbox resize, storing everything needed to map boxes back
/// into original frame coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LetterboxTransform {
    pub src_width: u32,
    pub src_height: u32,
    pub dst_width: u32,
    pub dst_height: u32,
    pub resized_width: u32,
    pub resized_height: u32,
    pub pad_x: u32,
    pub pad_y: u32,
    pub scale: f32,
}

impl LetterboxTransform {
    /// Map a point from model-input (letterboxed) space back to source pixels.
    pub fn unscale_point(&self, point: Point) -> Point {
        if self.scale <= 0.0 {
            return Point::new(0.0, 0.0);
        }
        Point::new(
            ((point.x - self.pad_x as f32) / self.scale).clamp(0.0, self.src_width as f32),
            ((point.y - self.pad_y as f32) / self.scale).clamp(0.0, self.src_height as f32),
        )
    }

    /// Map a bounding box from model-input (letterboxed) space back to source
    /// pixels, clamping to the source frame.
    pub fn unscale_bbox(&self, bbox: BoundingBox) -> BoundingBox {
        if self.scale <= 0.0 {
            return BoundingBox::new(0.0, 0.0, 0.0, 0.0);
        }
        let x0 = ((bbox.x - self.pad_x as f32) / self.scale).clamp(0.0, self.src_width as f32);
        let y0 = ((bbox.y - self.pad_y as f32) / self.scale).clamp(0.0, self.src_height as f32);
        let x1 = ((bbox.x + bbox.width - self.pad_x as f32) / self.scale)
            .clamp(0.0, self.src_width as f32);
        let y1 = ((bbox.y + bbox.height - self.pad_y as f32) / self.scale)
            .clamp(0.0, self.src_height as f32);
        BoundingBox::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }

    /// Map a source-space box into model-input space (inverse of
    /// [`LetterboxTransform::unscale_bbox`]).
    pub fn scale_bbox(&self, bbox: BoundingBox) -> BoundingBox {
        BoundingBox::new(
            bbox.x * self.scale + self.pad_x as f32,
            bbox.y * self.scale + self.pad_y as f32,
            bbox.width * self.scale,
            bbox.height * self.scale,
        )
    }
}

/// Convert RGB8 to HSV with `H` in `0..360`, `S` in `0..1`, `V` in `0..1`.
pub fn rgb_to_hsv(rgb: [u8; 3]) -> [f32; 3] {
    let r = rgb[0] as f32 / 255.0;
    let g = rgb[1] as f32 / 255.0;
    let b = rgb[2] as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let hue = if delta <= f32::EPSILON {
        0.0
    } else if max == r {
        60.0 * (((g - b) / delta) % 6.0)
    } else if max == g {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    let hue = if hue < 0.0 { hue + 360.0 } else { hue };
    let saturation = if max <= f32::EPSILON {
        0.0
    } else {
        delta / max
    };
    [hue, saturation, max]
}

/// Rec. 601 luma conversion to 8-bit grayscale.
pub fn rgb_to_gray(rgb: [u8; 3]) -> u8 {
    ((rgb[0] as f32 * 0.299) + (rgb[1] as f32 * 0.587) + (rgb[2] as f32 * 0.114))
        .round()
        .clamp(0.0, 255.0) as u8
}

/// Resize a frame to exactly `dst_width x dst_height` using nearest-neighbor
/// sampling (fast, deterministic, exact for synthetic fixtures).
pub fn resize_nearest(
    frame: &RgbFrame,
    dst_width: u32,
    dst_height: u32,
) -> Result<RgbFrame, VisionError> {
    let transform = LetterboxTransform {
        src_width: frame.width(),
        src_height: frame.height(),
        dst_width,
        dst_height,
        resized_width: dst_width,
        resized_height: dst_height,
        pad_x: 0,
        pad_y: 0,
        scale: dst_width as f32 / frame.width() as f32,
    };
    resize_with_transform(frame, &transform)
}

fn resize_with_transform(
    frame: &RgbFrame,
    transform: &LetterboxTransform,
) -> Result<RgbFrame, VisionError> {
    if transform.dst_width == 0 || transform.dst_height == 0 {
        return Err(VisionError::ZeroDimension);
    }
    let mut out = RgbFrame::try_filled(transform.dst_width, transform.dst_height, [0, 0, 0])?;
    let sw = frame.width() as f32;
    let sh = frame.height() as f32;
    let rw = transform.resized_width;
    let rh = transform.resized_height;
    let pad_x = transform.pad_x;
    let pad_y = transform.pad_y;
    for y in 0..rh {
        let sy = (((y as f32 + 0.5) * sh / rh as f32).floor() as u32).min(frame.height() - 1);
        for x in 0..rw {
            let sx = (((x as f32 + 0.5) * sw / rw as f32).floor() as u32).min(frame.width() - 1);
            out.set_pixel(pad_x + x, pad_y + y, frame.pixel(sx, sy));
        }
    }
    Ok(out)
}

/// Resize `frame` to fit inside `target_width x target_height` preserving
/// aspect ratio, padding the remainder with `pad_color` so the result is
/// exactly the requested size.
pub fn resize_letterbox(
    frame: &RgbFrame,
    target_width: u32,
    target_height: u32,
    pad_color: [u8; 3],
) -> Result<(RgbFrame, LetterboxTransform), VisionError> {
    if target_width == 0 || target_height == 0 {
        return Err(VisionError::ZeroDimension);
    }
    let scale = (target_width as f64 / frame.width() as f64)
        .min(target_height as f64 / frame.height() as f64);
    let resized_width = ((frame.width() as f64 * scale).round() as u32).clamp(1, target_width);
    let resized_height = ((frame.height() as f64 * scale).round() as u32).clamp(1, target_height);
    let pad_x = (target_width - resized_width) / 2;
    let pad_y = (target_height - resized_height) / 2;

    let transform = LetterboxTransform {
        src_width: frame.width(),
        src_height: frame.height(),
        dst_width: target_width,
        dst_height: target_height,
        resized_width,
        resized_height,
        pad_x,
        pad_y,
        // Use the exact ratio of the rounded output rectangle so that
        // pixel-space scaling and `unscale_bbox` stay consistent.
        scale: resized_width as f32 / frame.width() as f32,
    };

    let mut out = RgbFrame::try_filled(target_width, target_height, pad_color)?;
    let sw = frame.width() as f32;
    let sh = frame.height() as f32;
    for y in 0..resized_height {
        let sy = (((y as f32 + 0.5) * sh / resized_height as f32).floor() as u32)
            .min(frame.height() - 1);
        for x in 0..resized_width {
            let sx = (((x as f32 + 0.5) * sw / resized_width as f32).floor() as u32)
                .min(frame.width() - 1);
            out.set_pixel(pad_x + x, pad_y + y, frame.pixel(sx, sy));
        }
    }
    Ok((out, transform))
}

/// Crop `frame` to `bbox` (clamped to frame bounds, rounded outward to whole
/// pixels). Returns an error if the resulting region is empty.
pub fn crop_frame(frame: &RgbFrame, bbox: BoundingBox) -> Result<RgbFrame, VisionError> {
    if !bbox.x.is_finite()
        || !bbox.y.is_finite()
        || !bbox.width.is_finite()
        || !bbox.height.is_finite()
        || bbox.width <= 0.0
        || bbox.height <= 0.0
    {
        return Err(VisionError::InvalidRegion(format!(
            "non-positive or non-finite crop box: {bbox:?}"
        )));
    }
    let fw = frame.width() as i64;
    let fh = frame.height() as i64;
    let x0 = (bbox.x.floor() as i64).clamp(0, fw);
    let y0 = (bbox.y.floor() as i64).clamp(0, fh);
    let x1 = ((bbox.x + bbox.width).ceil() as i64).clamp(0, fw);
    let y1 = ((bbox.y + bbox.height).ceil() as i64).clamp(0, fh);
    if x1 <= x0 || y1 <= y0 {
        return Err(VisionError::InvalidRegion(format!(
            "crop box {bbox:?} does not overlap frame {}x{}",
            frame.width(),
            frame.height()
        )));
    }
    let width = (x1 - x0) as u32;
    let height = (y1 - y0) as u32;
    let mut out = RgbFrame::try_filled(width, height, [0, 0, 0])?;
    for y in 0..height {
        for x in 0..width {
            out.set_pixel(x, y, frame.pixel(x0 as u32 + x, y0 as u32 + y));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_hsv_and_gray_conversion() {
        let red = rgb_to_hsv([255, 0, 0]);
        assert!((red[0] - 0.0).abs() < 1e-3);
        assert!((red[1] - 1.0).abs() < 1e-3);
        assert!((red[2] - 1.0).abs() < 1e-3);

        let green = rgb_to_hsv([0, 255, 0]);
        assert!((green[0] - 120.0).abs() < 1e-3);
        let blue = rgb_to_hsv([0, 0, 255]);
        assert!((blue[0] - 240.0).abs() < 1e-3);
        let gray = rgb_to_hsv([128, 128, 128]);
        assert!(gray[1] < 1e-6);
        assert!((gray[2] - 128.0 / 255.0).abs() < 1e-3);

        assert_eq!(rgb_to_gray([255, 255, 255]), 255);
        assert_eq!(rgb_to_gray([0, 0, 0]), 0);
        assert_eq!(rgb_to_gray([255, 0, 0]), 76);
    }

    #[test]
    fn letterbox_and_unscale_round_trip() {
        let mut frame = RgbFrame::filled(200, 100, [10, 20, 30]);
        frame.fill_rect(40, 20, 60, 30, [250, 10, 10]);
        let (resized, transform) = resize_letterbox(&frame, 128, 128, [0, 0, 0]).unwrap();
        assert_eq!(resized.width(), 128);
        assert_eq!(resized.height(), 128);
        assert_eq!(transform.resized_width, 128);
        assert_eq!(transform.resized_height, 64);
        assert_eq!(transform.pad_x, 0);
        assert_eq!(transform.pad_y, 32);
        // Padding pixel is pad color; content region contains scaled source.
        assert_eq!(resized.pixel(2, 2), [0, 0, 0]);

        let original = BoundingBox::new(40.0, 20.0, 60.0, 30.0);
        let scaled = transform.scale_bbox(original);
        let round_trip = transform.unscale_bbox(scaled);
        assert!((round_trip.x - original.x).abs() < 0.05, "{round_trip:?}");
        assert!((round_trip.y - original.y).abs() < 0.05, "{round_trip:?}");
        assert!((round_trip.width - original.width).abs() < 0.05);
        assert!((round_trip.height - original.height).abs() < 0.05);

        // A box inside the vertical padding collapses to zero height while its
        // horizontal extent still maps through the content column.
        let padded = transform.unscale_bbox(BoundingBox::new(0.0, 0.0, 10.0, 10.0));
        assert!((padded.width - 10.0 / 0.64).abs() < 0.01);
        assert_eq!(padded.height, 0.0);
    }

    #[test]
    fn crop_frame_clamps_and_rejects_empty() {
        let mut frame = RgbFrame::filled(16, 12, [1, 2, 3]);
        frame.set_pixel(8, 6, [200, 100, 50]);
        let crop = crop_frame(&frame, BoundingBox::new(7.5, 5.5, 2.0, 2.0)).unwrap();
        // Rounded outward to whole pixels: x 7..10, y 5..8.
        assert_eq!(crop.width(), 3);
        assert_eq!(crop.height(), 3);
        assert_eq!(crop.pixel(1, 1), [200, 100, 50]);
        assert!(crop_frame(&frame, BoundingBox::new(50.0, 50.0, 2.0, 2.0)).is_err());
        assert!(crop_frame(&frame, BoundingBox::new(0.0, 0.0, 0.0, 2.0)).is_err());
    }

    #[test]
    fn frame_pool_reuses_buffers_and_caps_retention() {
        let pool = FramePool::new(2);
        assert_eq!(pool.capacity(), 2);
        let f1 = pool.acquire(32, 16, [1, 2, 3]).unwrap();
        assert_eq!(f1.width(), 32);
        assert_eq!(f1.pixel(0, 0), [1, 2, 3]);
        assert_eq!(pool.stats().allocated, 1);
        assert_eq!(pool.stats().in_use, 1);
        drop(f1);
        assert_eq!(pool.idle_count(), 1);
        assert_eq!(pool.stats().in_use, 0);

        let f2 = pool.acquire(16, 8, [9, 8, 7]).unwrap();
        assert_eq!(pool.stats().reused, 1);
        assert_eq!(pool.stats().allocated, 1);
        assert_eq!(f2.width(), 16);
        assert_eq!(f2.pixel(0, 0), [9, 8, 7]);

        // Hold more frames than capacity, then release all: only `capacity`
        // idle buffers may be retained.
        let a = pool.acquire(8, 8, [0; 3]).unwrap();
        let b = pool.acquire(8, 8, [0; 3]).unwrap();
        let c = pool.acquire(8, 8, [0; 3]).unwrap();
        drop(f2);
        drop(a);
        drop(b);
        drop(c);
        assert_eq!(pool.idle_count(), 2);
        assert_eq!(pool.stats().in_use, 0);
        assert!(pool.stats().dropped >= 2);

        pool.clear();
        assert_eq!(pool.idle_count(), 0);
    }

    #[test]
    fn frame_pool_drops_oversized_buffers() {
        let pool = FramePool::with_max_buffer_bytes(2, 3 * 4 * 4);
        let small = pool.acquire(4, 4, [1; 3]).unwrap();
        drop(small);
        assert_eq!(pool.idle_count(), 1);
        let big = pool.acquire(8, 8, [1; 3]).unwrap();
        drop(big);
        // Reused small buffer was grown to 8x8 and is now over ceiling.
        assert_eq!(pool.idle_count(), 0);
        assert!(pool.stats().dropped >= 1);
    }

    #[test]
    fn pooled_frame_can_be_detached() {
        let pool = FramePool::new(1);
        let pooled = pool.acquire(4, 4, [5, 6, 7]).unwrap();
        assert_eq!(pool.stats().in_use, 1);
        let frame = pooled.into_frame();
        assert_eq!(pool.stats().in_use, 0);
        assert_eq!(pool.idle_count(), 0);
        assert_eq!(frame.pixel(1, 1), [5, 6, 7]);
        pool.release(frame);
        assert_eq!(pool.idle_count(), 1);
    }
}
