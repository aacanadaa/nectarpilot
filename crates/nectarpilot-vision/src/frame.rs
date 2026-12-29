use crate::error::VisionError;

/// Simple packed RGB8 frame shared by capture, vision, and tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbFrame {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl RgbFrame {
    /// Create a frame filled with one color.
    ///
    /// Panics if either dimension is zero; use [`RgbFrame::try_filled`] when
    /// dimensions come from untrusted input.
    pub fn filled(width: u32, height: u32, color: [u8; 3]) -> Self {
        Self::try_filled(width, height, color).expect("frame dimensions must be non-zero")
    }

    pub fn try_filled(width: u32, height: u32, color: [u8; 3]) -> Result<Self, VisionError> {
        if width == 0 || height == 0 {
            return Err(VisionError::ZeroDimension);
        }
        let pixel_count = (width as usize)
            .checked_mul(height as usize)
            .ok_or(VisionError::ZeroDimension)?;
        let byte_count = pixel_count
            .checked_mul(3)
            .ok_or(VisionError::ZeroDimension)?;
        let mut data = Vec::with_capacity(byte_count);
        for _ in 0..pixel_count {
            data.extend_from_slice(&color);
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    pub fn from_rgb(width: u32, height: u32, data: Vec<u8>) -> Result<Self, VisionError> {
        if width == 0 || height == 0 {
            return Err(VisionError::ZeroDimension);
        }
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(3))
            .ok_or(VisionError::ZeroDimension)?;
        if data.len() != expected {
            return Err(VisionError::BufferSize {
                expected,
                actual: data.len(),
            });
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn as_rgb(&self) -> &[u8] {
        &self.data
    }

    /// Decompose into `(width, height, rgb_bytes)` so buffer pools can recycle
    /// the backing allocation without copying.
    pub fn into_rgb(self) -> (u32, u32, Vec<u8>) {
        (self.width, self.height, self.data)
    }

    /// Build a frame from owned RGB bytes, reusing the allocation directly.
    /// Same validation as [`RgbFrame::from_rgb`].
    pub fn from_rgb_vec(width: u32, height: u32, data: Vec<u8>) -> Result<Self, VisionError> {
        Self::from_rgb(width, height, data)
    }

    /// Returns black for out-of-bounds coordinates.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 3] {
        if x >= self.width || y >= self.height {
            return [0, 0, 0];
        }
        let index = ((y as usize) * (self.width as usize) + (x as usize)) * 3;
        [self.data[index], self.data[index + 1], self.data[index + 2]]
    }

    pub fn set_pixel(&mut self, x: u32, y: u32, color: [u8; 3]) {
        if x >= self.width || y >= self.height {
            return;
        }
        let index = ((y as usize) * (self.width as usize) + (x as usize)) * 3;
        self.data[index] = color[0];
        self.data[index + 1] = color[1];
        self.data[index + 2] = color[2];
    }

    pub fn fill_rect(&mut self, x: u32, y: u32, width: u32, height: u32, color: [u8; 3]) {
        let x_end = x.saturating_add(width).min(self.width);
        let y_end = y.saturating_add(height).min(self.height);
        for py in y..y_end {
            for px in x..x_end {
                self.set_pixel(px, py, color);
            }
        }
    }

    pub fn fill_circle(&mut self, cx: i32, cy: i32, radius: i32, color: [u8; 3]) {
        let radius_sq = radius * radius;
        let x0 = (cx - radius).max(0);
        let x1 = (cx + radius).min(self.width as i32 - 1);
        let y0 = (cy - radius).max(0);
        let y1 = (cy + radius).min(self.height as i32 - 1);
        for py in y0..=y1 {
            for px in x0..=x1 {
                let dx = px - cx;
                let dy = py - cy;
                if dx * dx + dy * dy <= radius_sq {
                    self.set_pixel(px as u32, py as u32, color);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_zero_and_bad_buffer_sizes() {
        assert_eq!(
            RgbFrame::try_filled(0, 10, [0, 0, 0]),
            Err(VisionError::ZeroDimension)
        );
        assert_eq!(
            RgbFrame::from_rgb(2, 2, vec![0; 4]),
            Err(VisionError::BufferSize {
                expected: 12,
                actual: 4
            })
        );
    }

    #[test]
    fn pixel_operations_are_bounds_checked() {
        let mut frame = RgbFrame::filled(4, 3, [1, 2, 3]);
        frame.set_pixel(2, 1, [9, 8, 7]);
        assert_eq!(frame.pixel(2, 1), [9, 8, 7]);
        assert_eq!(frame.pixel(4, 0), [0, 0, 0]);
        frame.fill_rect(3, 2, 10, 10, [4, 5, 6]);
        assert_eq!(frame.pixel(3, 2), [4, 5, 6]);
    }
}
