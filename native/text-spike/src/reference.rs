//! Loading and comparing against `docs/pixel-ref/chat-dark.png`.

use anyhow::{Context, Result};
use image::GenericImageView;
use std::path::{Path, PathBuf};

/// RGB8 reference image.
pub struct RefImage {
    /// Width in device pixels.
    pub width: u32,
    /// Height in device pixels.
    pub height: u32,
    /// Tightly packed RGB8.
    pub rgb: Vec<u8>,
}

impl RefImage {
    /// Loads the canonical Chromium chat screenshot.
    pub fn load_default() -> Result<Self> {
        Self::load(&reference_path())
    }

    /// Loads any PNG.
    pub fn load(path: &Path) -> Result<Self> {
        let image = image::open(path)
            .with_context(|| format!("opening reference PNG {}", path.display()))?;
        let (width, height) = image.dimensions();
        let rgb = image.to_rgb8().into_raw();
        Ok(Self { width, height, rgb })
    }

    /// Returns a tightly packed RGB crop.
    pub fn crop(&self, x0: u32, y0: u32, x1: u32, y1: u32) -> Vec<u8> {
        assert!(x1 <= self.width && y1 <= self.height && x0 < x1 && y0 < y1);
        let w = (x1 - x0) as usize;
        let mut out = Vec::with_capacity(w * (y1 - y0) as usize * 3);
        for y in y0..y1 {
            let start = ((y * self.width + x0) * 3) as usize;
            out.extend_from_slice(&self.rgb[start..start + w * 3]);
        }
        out
    }
}

/// Absolute path to the reference screenshot.
pub fn reference_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/pixel-ref/chat-dark.png")
}

/// Per-sample diff numbers for the report.
#[derive(Clone, Copy, Debug, Default)]
pub struct DiffStats {
    /// Total pixels in the crop.
    pub pixels: usize,
    /// Pixels with at least one differing channel (zero tolerance).
    pub mismatch: usize,
    /// Pixels in the reference whose colour differs from the sample background.
    pub ref_text_pixels: usize,
    /// Mismatching pixels that are text/AA pixels in the reference.
    pub text_mismatch: usize,
    /// Sum of absolute channel differences over the crop.
    pub sum_abs: u64,
    /// Largest channel difference.
    pub max_diff: u8,
    /// Pixels with a channel difference above 1 (pxdiff-style ±1 tolerance).
    pub mismatch_gt1: usize,
}

impl DiffStats {
    /// Mismatch ratio in percent.
    pub fn mismatch_pct(&self) -> f64 {
        if self.pixels == 0 {
            0.0
        } else {
            self.mismatch as f64 * 100.0 / self.pixels as f64
        }
    }

    /// Mean absolute error per channel.
    pub fn mae(&self) -> f64 {
        if self.pixels == 0 {
            0.0
        } else {
            self.sum_abs as f64 / (self.pixels as f64 * 3.0)
        }
    }
}

/// Compares two equally sized RGB images.
pub fn diff(actual: &[u8], expected: &[u8], background: [u8; 3]) -> DiffStats {
    assert_eq!(actual.len(), expected.len());
    let mut stats = DiffStats {
        pixels: expected.len() / 3,
        ..DiffStats::default()
    };
    for (a, e) in actual.chunks_exact(3).zip(expected.chunks_exact(3)) {
        let ref_is_bg = e == background;
        if !ref_is_bg {
            stats.ref_text_pixels += 1;
        }
        let mut pixel_diff = 0u8;
        for i in 0..3 {
            let d = a[i].abs_diff(e[i]);
            pixel_diff = pixel_diff.max(d);
            stats.sum_abs += u64::from(d);
        }
        if pixel_diff > 0 {
            stats.mismatch += 1;
            if !ref_is_bg {
                stats.text_mismatch += 1;
            }
        }
        if pixel_diff > 1 {
            stats.mismatch_gt1 += 1;
        }
        stats.max_diff = stats.max_diff.max(pixel_diff);
    }
    stats
}

/// Fills a crop-sized RGB canvas with `bg`.
pub fn background_canvas(sample: &crate::samples::Sample) -> Vec<u8> {
    let mut canvas = vec![0u8; sample.width() as usize * sample.height() as usize * 3];
    for px in canvas.chunks_exact_mut(3) {
        px.copy_from_slice(&sample.bg);
    }
    canvas
}

/// Amplified diff image for visual inspection (red = mismatch).
pub fn diff_image(actual: &[u8], expected: &[u8]) -> image::RgbImage {
    let w = 1;
    let pixels = actual.len() / 3;
    let mut img = image::RgbImage::new(pixels as u32, w);
    for i in 0..pixels {
        let mut d = 0u8;
        for c in 0..3 {
            d = d.max(actual[i * 3 + c].abs_diff(expected[i * 3 + c]));
        }
        let v = if d == 0 { 0 } else { 64 + d.min(191) };
        img.put_pixel(i as u32, 0, image::Rgb([v, 0, 0]));
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_counts_exact_mismatches() {
        let a = [1, 2, 3, 4, 5, 6];
        let b = [1, 2, 3, 4, 5, 7];
        let s = diff(&a, &b, [0, 0, 0]);
        assert_eq!(s.pixels, 2);
        assert_eq!(s.mismatch, 1);
        assert_eq!(s.max_diff, 1);
        assert_eq!(s.mismatch_gt1, 0);
        assert_eq!(s.sum_abs, 1);
    }
}
