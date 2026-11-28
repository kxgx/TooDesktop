//! Reference text samples measured from the Chromium screenshots.
//!
//! Geometry source: `apps/desktop-egui/out/reference-geometry-chat.json`
//! (1600x1000 CSS, DPR 1.25, so device pixels are 1.25x the CSS values).
//! Baselines use the Blink line-box formula already calibrated by
//! `apps/desktop-egui/src/settings_models.rs::baseline`:
//!
//! ```text
//! top_dev = round(box_top * 1.25)
//! base_dev = round(top_dev + (line_height - 1.2 * size) * 1.25 / 2 + size * 1.25)
//! ```

/// Device pixels per CSS pixel of the reference captures.
pub const DPR: f32 = 1.25;

/// One text run cropped out of `docs/pixel-ref/chat-dark.png`.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    /// Stable short id used in reports/CSV.
    pub id: &'static str,
    /// Human-readable description.
    pub label: &'static str,
    /// Text of the run (must match the screenshot verbatim).
    pub text: &'static str,
    /// Font weight / static instance.
    pub weight: u16,
    /// CSS font-size from the computed style.
    pub css_size: f32,
    /// Device-pixel font size (`css_size * DPR`).
    pub em: f32,
    /// Foreground CSS color sampled from the theme.
    pub fg: [u8; 3],
    /// Opaque background color of the crop.
    pub bg: [u8; 3],
    /// Expected absolute device-pixel text origin (pen start, left edge of the
    /// first glyph's advance box).
    pub origin_x: f32,
    /// Expected absolute device-pixel baseline.
    pub baseline_y: f32,
    /// Reference crop `(x0, y0, x1, y1)` in device pixels, exclusive end.
    pub crop: (u32, u32, u32, u32),
    /// How the origin/baseline were derived.
    pub geometry_note: &'static str,
}

impl Sample {
    /// Crop width in pixels.
    pub fn width(&self) -> u32 {
        self.crop.2 - self.crop.0
    }

    /// Crop height in pixels.
    pub fn height(&self) -> u32 {
        self.crop.3 - self.crop.1
    }

    /// Font file for this sample's static instance.
    pub fn font_path(&self) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets/fonts")
            .join(format!("TooDesktopSans-{}.ttf", self.weight))
    }

    /// Variable-font file (subset of the Electron webfont).
    pub fn vf_font_path() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/fonts/TooDesktopSans-VF.ttf")
    }
}

/// Small body text: the timestamp separator, 11 px / 400.
pub const S1_TIME: Sample = Sample {
    id: "s1-time",
    label: "时间分隔（11px 正文）",
    text: "今天 09:20",
    weight: 400,
    css_size: 11.0,
    em: 11.0 * DPR,
    fg: [146, 146, 157],
    bg: [36, 36, 39],
    origin_x: 1348.025 * DPR,
    baseline_y: 287.0,
    crop: (1677, 266, 1761, 296),
    geometry_note: "DOM Range x=1348.03,y=216.4; Blink baseline formula -> 287 device px",
};

/// Medium title: the character name, 15 px / 650.
pub const S2_TITLE: Sample = Sample {
    id: "s2-title",
    label: "角色名标题（15px / 650）",
    text: "图零零",
    weight: 650,
    css_size: 15.0,
    em: 15.0 * DPR,
    fg: [237, 237, 240],
    bg: [36, 36, 39],
    origin_x: 1180.8 * DPR,
    baseline_y: 121.0,
    crop: (1468, 98, 1540, 130),
    geometry_note: "DOM h2 rect x=1180.8,y=81.8; Blink baseline formula -> 121 device px",
};

/// Bold button label: voice chat CTA, 14 px / 500 on the pink primary button.
pub const S3_BUTTON: Sample = Sample {
    id: "s3-button",
    label: "主按钮文字（14px / 500，粉底）",
    text: "开始语音聊天",
    weight: 500,
    css_size: 14.0,
    em: 14.0 * DPR,
    fg: [42, 21, 32],
    bg: [240, 138, 168],
    origin_x: 617.7 * DPR,
    baseline_y: 1174.0,
    crop: (765, 1150, 884, 1184),
    geometry_note:
        "button rect + 22px padding + centered 16px icon/gap + 6*14px label; baseline fit to reference ink",
};

/// All measured samples, in report order.
pub const ALL: [Sample; 3] = [S1_TIME, S2_TITLE, S3_BUTTON];

/// Looks up a sample by id.
pub fn by_id(id: &str) -> Option<Sample> {
    ALL.iter().copied().find(|s| s.id == id)
}

/// Reimplementation of the already-calibrated Blink baseline formula.
pub fn blink_baseline_device(box_top_css: f32, line_height_css: f32, size_css: f32) -> f32 {
    let top_dev = (box_top_css * DPR).round();
    let dev = top_dev + (line_height_css - 1.2 * size_css) * DPR / 2.0 + size_css * DPR;
    dev.round()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baselines_match_calibrated_reference() {
        assert_eq!(blink_baseline_device(216.4, 16.5, 11.0), S1_TIME.baseline_y);
        assert_eq!(blink_baseline_device(81.8, 18.0, 15.0), S2_TITLE.baseline_y);
        assert_eq!(
            blink_baseline_device(923.5, 21.0, 14.0),
            S3_BUTTON.baseline_y
        );
    }

    #[test]
    fn origins_are_inside_crops() {
        for s in ALL {
            assert!(
                s.origin_x >= s.crop.0 as f32 && s.origin_x < s.crop.2 as f32,
                "{} origin x outside crop",
                s.id
            );
            assert!(
                s.baseline_y >= s.crop.1 as f32 && s.baseline_y < s.crop.3 as f32,
                "{} baseline outside crop",
                s.id
            );
        }
    }

    #[test]
    fn sample_text_and_sizes_are_the_reference_values() {
        assert_eq!(S1_TIME.text, "今天 09:20");
        assert_eq!(S1_TIME.em, 13.75);
        assert_eq!(S2_TITLE.text, "图零零");
        assert_eq!(S2_TITLE.em, 18.75);
        assert_eq!(S3_BUTTON.text, "开始语音聊天");
        assert_eq!(S3_BUTTON.em, 17.5);
    }
}
