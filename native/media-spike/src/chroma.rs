//! Chroma-key fallback for sources without an alpha channel.

use egui::Color32;

/// Key colour in sRGB 0..=255.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const GREEN: Self = Self {
        r: 0,
        g: 177,
        b: 64,
    };

    pub fn parse(hex: &str) -> Option<Self> {
        let hex = hex.trim().trim_start_matches('#');
        if hex.len() != 6 {
            return None;
        }
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        Some(Self { r, g, b })
    }
}

/// Key settings expressed in normalised distance units (0..1.73 max).
#[derive(Clone, Copy, Debug)]
pub struct ChromaKey {
    pub color: Rgb,
    /// Distances below this stay transparent.
    pub tolerance: f32,
    /// Distances above `tolerance + softness` stay opaque.
    pub softness: f32,
    /// Spill suppression strength 0..=1.
    pub despill: f32,
}

impl Default for ChromaKey {
    fn default() -> Self {
        Self {
            color: Rgb::GREEN,
            tolerance: 0.18,
            softness: 0.12,
            despill: 0.65,
        }
    }
}

/// RGB distance normalised to 0..~1.73.
#[inline]
pub fn key_distance(r: u8, g: u8, b: u8, key: Rgb) -> f32 {
    let dr = r as f32 - key.r as f32;
    let dg = g as f32 - key.g as f32;
    let db = b as f32 - key.b as f32;
    (dr * dr + dg * dg + db * db).sqrt() / 255.0
}

/// Key one sRGB pixel and return a **premultiplied** `Color32`, which is what
/// `ColorImage::pixels` stores.
#[inline]
pub fn key_pixel(r: u8, g: u8, b: u8, key: &ChromaKey) -> Color32 {
    if r == 0 && g == 0 && b == 0 {
        // Fast path for the common "alpha already black" case is not used for
        // chroma content; keep the distance formula consistent instead.
    }
    let d = key_distance(r, g, b, key.color);
    let a = ((d - key.tolerance.max(0.0)) / key.softness.max(1e-4)).clamp(0.0, 1.0);
    if a <= 0.0 {
        return Color32::TRANSPARENT;
    }
    let mut gg = g as f32;
    if key.despill > 0.0 && g > r.max(b) {
        let cap = r.max(b) as f32;
        // Spill suppression applies to opaque foreground too, so it must not
        // be scaled by (1 - alpha).
        let pull = key.despill.clamp(0.0, 1.0);
        gg -= (g as f32 - cap) * pull;
    }
    let pr = (r as f32 * a).round().clamp(0.0, 255.0) as u8;
    let pg = (gg * a).round().clamp(0.0, 255.0) as u8;
    let pb = (b as f32 * a).round().clamp(0.0, 255.0) as u8;
    let pa = (a * 255.0).round() as u8;
    Color32::from_rgba_premultiplied(pr, pg, pb, pa)
}

/// Opaque BGRX row (Media Foundation RGB32) to RGBA pixels.
#[inline]
pub fn opaque_bgr(b: u8, g: u8, r: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// Convert straight RGBA bytes to premultiplied `Color32` pixels.
pub fn rgba_bytes_to_pixels(src: &[u8]) -> Vec<Color32> {
    let mut out = Vec::with_capacity(src.len() / 4);
    for px in src.chunks_exact(4) {
        let a = px[3];
        if a == 0 {
            out.push(Color32::TRANSPARENT);
        } else if a == 255 {
            out.push(Color32::from_rgb(px[0], px[1], px[2]));
        } else {
            let f = a as f32 / 255.0;
            out.push(Color32::from_rgba_premultiplied(
                (px[0] as f32 * f).round() as u8,
                (px[1] as f32 * f).round() as u8,
                (px[2] as f32 * f).round() as u8,
                a,
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_colours() {
        assert_eq!(Rgb::parse("#00b140"), Some(Rgb::GREEN));
        assert_eq!(Rgb::parse("00B140"), Some(Rgb::GREEN));
        assert_eq!(Rgb::parse("#00b14"), None);
    }

    #[test]
    fn pure_key_is_fully_transparent() {
        let key = ChromaKey::default();
        let px = key_pixel(key.color.r, key.color.g, key.color.b, &key);
        assert_eq!(px.a(), 0);
    }

    #[test]
    fn foreground_is_fully_opaque_and_spill_suppressed() {
        let key = ChromaKey {
            despill: 1.0,
            ..Default::default()
        };
        // Strongly green-tinted white: red/blue 200, green 255.  Distance to
        // the key is large enough to stay opaque, but the spill cap should pull
        // green down to 200.
        let px = key_pixel(200, 255, 200, &key);
        assert_eq!(px.a(), 255);
        assert_eq!(px.g(), 200);
    }

    #[test]
    fn soft_threshold_produces_intermediate_alpha() {
        let key = ChromaKey {
            color: Rgb { r: 0, g: 0, b: 0 },
            tolerance: 0.0,
            softness: 1.0,
            despill: 0.0,
        };
        let px = key_pixel(128, 0, 0, &key);
        assert!(px.a() > 0 && px.a() < 255, "alpha was {}", px.a());
        assert_eq!(px.r(), (128.0 * (px.a() as f32 / 255.0)).round() as u8);
    }

    #[test]
    fn rgba_conversion_keeps_opaque_and_alpha() {
        let pixels = rgba_bytes_to_pixels(&[10, 20, 30, 255, 100, 50, 25, 0, 100, 50, 25, 128]);
        assert_eq!(pixels[0], Color32::from_rgb(10, 20, 30));
        assert_eq!(pixels[1], Color32::TRANSPARENT);
        assert_eq!(pixels[2].a(), 128);
        assert_eq!(pixels[2].r(), 50);
    }
}
