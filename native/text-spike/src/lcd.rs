//! Chromium/Skia LCD text model, implemented from Skia sources.
//!
//! Chromium rasterizes glyphs through `SkScalerContext_DW`, which asks
//! DirectWrite for a 3x1 ClearType coverage texture, converts the per-channel
//! coverage through `SkMaskGamma` (sRGB gamma + contrast 0.5 by default), packs
//! it into a 5-6-5 LCD mask, and blends it with `blend_lcd16_opaque`:
//!
//! ```text
//! scale = upscale_31_to_32(top5(gamma_lut[fg_channel][coverage]))
//! out   = dst + ((src - dst) * scale >> 5)
//! ```
//!
//! References (Skia main, fetched 2026-11-28):
//! * `src/core/SkMaskGamma.cpp` (`SkTMaskGamma_build_correcting_lut`)
//! * `src/core/SkBlitter_ARGB32.cpp` (`blend_lcd16_opaque`)
//! * `src/ports/SkScalerContext_win_dw.cpp` (`RGBToLcd16`)
//! * `include/core/SkTypes.h` (`SK_GAMMA_EXPONENT = 0.0` = sRGB,
//!   `SK_GAMMA_CONTRAST = 0.5`)

/// Default Skia text contrast (`SK_GAMMA_CONTRAST`).
pub const DEFAULT_CONTRAST: f32 = 0.5;
/// Default Skia text gamma (`SK_GAMMA_EXPONENT`): 0.0 means sRGB.
pub const DEFAULT_GAMMA: f32 = 0.0;

/// Chromium/Skia text gamma + contrast pair.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GammaParams {
    /// `SkSurfaceProps::textContrast()`
    pub contrast: f32,
    /// `SkSurfaceProps::textGamma()`; 0.0 is the sRGB transfer function.
    pub gamma: f32,
}

impl GammaParams {
    /// sRGB transfer curve with Skia's default contrast.
    pub const SKIA_DEFAULT: Self = Self {
        contrast: DEFAULT_CONTRAST,
        gamma: DEFAULT_GAMMA,
    };

    /// Classic Skia gamma 1.4 assumption, kept for the calibration sweep.
    pub const GAMMA_14: Self = Self {
        contrast: DEFAULT_CONTRAST,
        gamma: 1.4,
    };

    /// DirectWrite's default gamma, used when Chromium's gamma feature is on.
    pub const GAMMA_18: Self = Self {
        contrast: DEFAULT_CONTRAST,
        gamma: 1.8,
    };

    /// Constructor.
    pub const fn new(contrast: f32, gamma: f32) -> Self {
        Self { contrast, gamma }
    }
}

impl Default for GammaParams {
    fn default() -> Self {
        Self::SKIA_DEFAULT
    }
}

/// `SkColorSpaceLuminance::toLuma`.
pub fn to_luma(gamma: f32, x: f32) -> f32 {
    if gamma == 0.0 {
        // sRGB
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    } else if gamma == 1.0 {
        x
    } else {
        x.powf(gamma)
    }
}

/// `SkColorSpaceLuminance::fromLuma`.
pub fn from_luma(gamma: f32, luma: f32) -> f32 {
    if gamma == 0.0 {
        if luma <= 0.003_130_8 {
            luma * 12.92
        } else {
            1.055 * luma.powf(1.0 / 2.4) - 0.055
        }
    } else if gamma == 1.0 {
        luma
    } else {
        luma.powf(1.0 / gamma)
    }
}

/// Skia's `apply_contrast` from `SkMaskGamma.cpp`.
fn apply_contrast(srca: f32, contrast: f32) -> f32 {
    srca + ((1.0 - srca) * contrast * srca)
}

/// `sk_float_round2int` for the non-negative values used here.
fn round_to_int(x: f32) -> i32 {
    (x + 0.5).floor() as i32
}

/// Build one 256-entry `SkMaskGamma` row for a canonical foreground value.
///
/// `src_i` is the 3-bit-canonicalized channel value (0, 18, 36, ... 255); see
/// `canonical_color`. This is a direct port of
/// `SkTMaskGamma_build_correcting_lut`.
pub fn build_correcting_lut(src_i: u8, params: GammaParams) -> [u8; 256] {
    let contrast = params.contrast;
    let gamma = params.gamma;
    let src = src_i as f32 / 255.0;
    let lin_src = to_luma(gamma, src);
    let dst = 1.0 - src;
    let lin_dst = to_luma(gamma, dst);
    let adjusted_contrast = contrast * lin_dst;

    let mut table = [0u8; 256];
    if (src - dst).abs() < (1.0 / 256.0) {
        for (i, entry) in table.iter_mut().enumerate() {
            let raw_srca = i as f32 / 255.0;
            let srca = apply_contrast(raw_srca, adjusted_contrast);
            *entry = round_to_int(255.0 * srca).clamp(0, 255) as u8;
        }
    } else {
        for (i, entry) in table.iter_mut().enumerate() {
            let raw_srca = i as f32 / 255.0;
            let srca = apply_contrast(raw_srca, adjusted_contrast);
            let dsta = 1.0 - srca;
            let lin_out = lin_src * srca + dsta * lin_dst;
            let out = from_luma(gamma, lin_out);
            let result = (out - dst) / (src - dst);
            *entry = round_to_int(255.0 * result).clamp(0, 255) as u8;
        }
    }
    table
}

/// `sk_t_scale255<3>`: expands a 3-bit value to a byte.
pub fn scale_3bit(base: u8) -> u8 {
    debug_assert!(base <= 7);
    let base = (base as u32) << 5;
    let mut lum = base;
    let mut i = 3;
    while i < 8 {
        lum |= base >> i;
        i += 3;
    }
    (lum & 0xff) as u8
}

/// `SkTMaskGamma<3,3,3>::CanonicalColor` for one channel.
pub fn canonical_channel(channel: u8) -> u8 {
    scale_3bit(channel >> 5)
}

/// Chromium/Skia mask pre-blend tables for one text color.
#[derive(Clone, Debug)]
pub struct PreBlend {
    /// Row per byte value (the table selected by the canonicalised channel).
    rows: [[u8; 256]; 3],
}

impl PreBlend {
    /// Builds the three channel LUTs Skia would use for `fg`.
    pub fn new(fg: [u8; 3], params: GammaParams) -> Self {
        let mut rows = [[0u8; 256]; 3];
        for (row, channel) in rows.iter_mut().zip(fg) {
            *row = build_correcting_lut(canonical_channel(channel), params);
        }
        Self { rows }
    }

    /// Applies the per-channel pre-blend LUT (Skia `sk_apply_lut_if`).
    pub fn apply(&self, coverage: [u8; 3]) -> [u8; 3] {
        [
            self.rows[0][coverage[0] as usize],
            self.rows[1][coverage[1] as usize],
            self.rows[2][coverage[2] as usize],
        ]
    }

    /// Applies the LUT and packs the result into Skia's RGB16 LCD mask.
    pub fn mask(&self, coverage: [u8; 3]) -> u16 {
        let [r, g, b] = self.apply(coverage);
        pack_lcd16(r, g, b)
    }

    /// One channel's table (used by tests/CSV dumps).
    pub fn row(&self, channel: usize) -> &[u8; 256] {
        &self.rows[channel]
    }
}

/// `SkPack888ToRGB16`.
pub fn pack_lcd16(r: u8, g: u8, b: u8) -> u16 {
    (((r as u16) >> 3) << 11) | (((g as u16) >> 2) << 5) | ((b as u16) >> 3)
}

fn upscale_31_to_32(v: i32) -> i32 {
    v + (v >> 4)
}

fn blend_32(src: i32, dst: i32, scale: i32) -> i32 {
    dst + (((src - dst) * scale) >> 5)
}

/// Expands Skia's RGB565 LCD mask to the 8-bit per-channel coverage that the
/// GPU atlas shader sees (bit replication, verified against Chromium 152).
pub fn expand_565(mask: u16) -> [u8; 3] {
    let r5 = ((mask >> 11) & 0x1f) as u8;
    let g6 = ((mask >> 5) & 0x3f) as u8;
    let b5 = (mask & 0x1f) as u8;
    [
        (r5 << 3) | (r5 >> 2),
        (g6 << 2) | (g6 >> 4),
        (b5 << 3) | (b5 >> 2),
    ]
}

/// Chromium GPU text blend for a 565 LCD coverage mask.
///
/// The GPU path rasterizes the same DirectWrite mask as the CPU path, but
/// expands the 565 mask to 8 bits (bit replication) and composites with
/// premultiplied 8-bit rounding:
///
/// ```text
/// src_premul = (src * cov8 + 127) / 255
/// dst_premul = (dst * (255 - cov8) + 127) / 255
/// out        = src_premul + dst_premul
/// ```
///
/// This was reverse-engineered from Chromium 152 GPU captures and reproduces
/// the reference exactly (0 differing pixels) on the measured samples.
pub fn blend_lcd_gpu(dst: [u8; 3], src: [u8; 3], mask: u16) -> [u8; 3] {
    if mask == 0 {
        return dst;
    }
    if mask == 0xffff {
        return src;
    }
    let cov = expand_565(mask);
    let mut out = [0u8; 3];
    for i in 0..3 {
        let c = u32::from(cov[i]);
        let s = u32::from(src[i]);
        let d = u32::from(dst[i]);
        let src_premul = (s * c + 127) / 255;
        let dst_premul = (d * (255 - c) + 127) / 255;
        out[i] = (src_premul + dst_premul).min(255) as u8;
    }
    out
}

/// Skia `blend_lcd16_opaque` for an opaque destination.
///
/// Returns the composited RGB pixel. `mask == 0xffff` is the fast path that
/// yields the source color exactly, as in Skia.
pub fn blend_lcd16_opaque(dst: [u8; 3], src: [u8; 3], mask: u16) -> [u8; 3] {
    if mask == 0 {
        return dst;
    }
    if mask == 0xffff {
        return src;
    }
    let r5 = (mask >> 11) & 0x1f;
    let g6 = (mask >> 5) & 0x3f;
    let b5 = mask & 0x1f;
    let r = upscale_31_to_32(i32::from(r5));
    let g = upscale_31_to_32(i32::from(g6 >> 1));
    let b = upscale_31_to_32(i32::from(b5));
    let d = [i32::from(dst[0]), i32::from(dst[1]), i32::from(dst[2])];
    let s = [i32::from(src[0]), i32::from(src[1]), i32::from(src[2])];
    let out = [
        blend_32(s[0], d[0], r),
        blend_32(s[1], d[1], g),
        blend_32(s[2], d[2], b),
    ];
    [
        out[0].clamp(0, 255) as u8,
        out[1].clamp(0, 255) as u8,
        out[2].clamp(0, 255) as u8,
    ]
}

/// Composites an LCD mask (3 bytes coverage per pixel) over an opaque canvas.
///
/// The canvas is RGB8 at `[x0, y0]`; the caller guarantees the rectangle fits.
/// Each pixel is blended independently, mirroring Chromium's GPU text blend.
pub fn composite_lcd(
    canvas: &mut [u8],
    canvas_width: usize,
    mask: &[u8],
    mask_width: usize,
    mask_height: usize,
    x0: i32,
    y0: i32,
    fg: [u8; 3],
    preblend: &PreBlend,
) {
    for row in 0..mask_height {
        let py = y0 + row as i32;
        if py < 0 {
            continue;
        }
        let py = py as usize;
        for col in 0..mask_width {
            let px = x0 + col as i32;
            if px < 0 {
                continue;
            }
            let idx = (py * canvas_width + px as usize) * 3;
            if idx + 2 >= canvas.len() {
                continue;
            }
            let m = ((row * mask_width + col) * 3) as usize;
            let coverage = [mask[m], mask[m + 1], mask[m + 2]];
            let lcd_mask = preblend.mask(coverage);
            if lcd_mask == 0 {
                continue;
            }
            let dst = [canvas[idx], canvas[idx + 1], canvas[idx + 2]];
            let out = blend_lcd_gpu(dst, fg, lcd_mask);
            canvas[idx] = out[0];
            canvas[idx + 1] = out[1];
            canvas[idx + 2] = out[2];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_channel_matches_skia_scale255() {
        assert_eq!(canonical_channel(0), 0);
        assert_eq!(canonical_channel(255), 255);
        // 146 >> 5 == 4, canonical row built with srcI = 146.
        assert_eq!(canonical_channel(146), 146);
        assert_eq!(scale_3bit(4), 146);
        assert_eq!(scale_3bit(7), 255);
    }

    #[test]
    fn lut_endpoints_are_stable() {
        let lut = build_correcting_lut(255, GammaParams::SKIA_DEFAULT);
        assert_eq!(lut[0], 0);
        assert_eq!(lut[255], 255);
        // Monotonic non-decreasing.
        assert!(lut.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn full_coverage_returns_source_color() {
        let pre = PreBlend::new([237, 237, 240], GammaParams::SKIA_DEFAULT);
        let mask = pre.mask([255, 255, 255]);
        assert_eq!(mask, 0xffff);
        assert_eq!(
            blend_lcd16_opaque([36, 36, 39], [237, 237, 240], mask),
            [237, 237, 240]
        );
    }

    #[test]
    fn zero_coverage_returns_destination() {
        let pre = PreBlend::new([237, 237, 240], GammaParams::SKIA_DEFAULT);
        assert_eq!(pre.mask([0, 0, 0]), 0);
        assert_eq!(
            blend_lcd16_opaque([36, 36, 39], [237, 237, 240], 0),
            [36, 36, 39]
        );
    }

    #[test]
    fn blend_math_matches_skia_integer_formula() {
        // scale 20 of 32 over dst 36, src 237 -> 36 + ((237-36)*20 >> 5) = 161
        let pre = PreBlend::new([237, 237, 240], GammaParams::SKIA_DEFAULT);
        let mask = pre.mask([170, 255, 255]);
        let out = blend_lcd16_opaque([36, 36, 39], [237, 237, 240], mask);
        let r = pre.apply([170, 255, 255]);
        let scale = (i32::from(r[0] >> 3)) + (i32::from(r[0] >> 3) >> 4);
        assert_eq!(i32::from(out[0]), 36 + (((237 - 36) * scale) >> 5));
    }

    #[test]
    fn gpu_blend_reproduces_chromium_gpu_pixel() {
        // Reference pixel: coverage (9,19,28), fg #ededf0, bg #242427,
        // Chromium 152 GPU output (75,97,110).
        let pre = PreBlend::new([237, 237, 240], GammaParams::SKIA_DEFAULT);
        let mask = pre.mask([9, 19, 28]);
        assert_eq!(
            blend_lcd_gpu([36, 36, 39], [237, 237, 240], mask),
            [75, 97, 110]
        );
    }

    #[test]
    fn expand_565_uses_bit_replication() {
        assert_eq!(expand_565(0), [0, 0, 0]);
        assert_eq!(expand_565(0xffff), [255, 255, 255]);
        // R5=24 -> 198, G6=59 -> 239, B5=24 -> 198.
        let mask = (24u16 << 11) | (59u16 << 5) | 24u16;
        assert_eq!(expand_565(mask), [198, 239, 198]);
    }

    #[test]
    fn gamma14_and_srgb_differ_in_midtones() {
        let a = build_correcting_lut(255, GammaParams::SKIA_DEFAULT);
        let b = build_correcting_lut(255, GammaParams::GAMMA_14);
        assert_ne!(a[128], b[128]);
    }
}
