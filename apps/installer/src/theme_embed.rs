//! 主题令牌：编译期内嵌 `docs/theme.json` 与主程序同一份 TooDesktop Sans 字体。
//!
//! 安装器运行在用户机器上时没有仓库的 `docs/theme.json`，因此不能走
//! `theme::load_theme()` 的文件查找；这里 `include_str!` 同一份设计令牌，
//! 再用主程序 `Theme::from_json_str`（design-token 适配）解析。这样安装器
//! 的 `background/panel/primary/line/text` 与主程序逐值一致，且可被单测守卫。

use std::sync::OnceLock;

/// 设计令牌源（与主程序 `src/theme.rs` 的 `docs/theme.json` 是同一文件）。
pub const THEME_JSON: &str = include_str!("../../../docs/theme.json");

/// 主程序同款可变字体实例（400 / 600），卸载器（egui 控件）使用。
pub const FONT_400_WOFF2: &[u8] =
    include_bytes!("../../desktop-egui/assets/fonts/TooDesktopSans-400.woff2");
pub const FONT_600_WOFF2: &[u8] =
    include_bytes!("../../desktop-egui/assets/fonts/TooDesktopSans-600.woff2");

/// 解析后的主题（进程内只解析一次）。
pub fn embedded_theme() -> &'static too_desktop_egui::theme::Theme {
    static THEME: OnceLock<too_desktop_egui::theme::Theme> = OnceLock::new();
    THEME.get_or_init(|| {
        too_desktop_egui::theme::Theme::from_json_str(THEME_JSON)
            .expect("内嵌 docs/theme.json 必须可解析")
    })
}

/// 安装器强调色按钮上的深色文字（`docs/theme.json colors.dark.primaryText`）。
pub const PRIMARY_INK: egui::Color32 = egui::Color32::from_rgb(0x2a, 0x15, 0x20);
/// 深色主题的强分隔线（`colors.dark.lineStrong`）。
pub const LINE_STRONG: egui::Color32 = egui::Color32::from_rgb(0x41, 0x41, 0x49);
/// 控件悬停底色（`colors.dark.hover`）。
pub const FIELD_HOVER: egui::Color32 = egui::Color32::from_rgb(0x2e, 0x2e, 0x32);
/// 强调色浅底（`colors.dark.accentWash`）。
pub const ACCENT_WASH: egui::Color32 = egui::Color32::from_rgb(0x35, 0x25, 0x2e);
/// 强调色描边（`colors.dark.accentLine`）。
pub const ACCENT_LINE: egui::Color32 = egui::Color32::from_rgb(0xa1, 0x63, 0x79);

/// 卸载器（egui 控件）应用主题：视觉令牌 + 内嵌主程序字体。
pub fn apply_egui_theme(ctx: &egui::Context) {
    let theme = embedded_theme();
    theme.apply_visuals(ctx);

    let mut definitions = egui::FontDefinitions::default();
    for (name, bytes) in [
        ("too-installer-sans", FONT_400_WOFF2),
        ("too-installer-sans-semibold", FONT_600_WOFF2),
    ] {
        match too_desktop_egui::theme::decode_font_bytes(bytes) {
            Ok(decoded) => {
                definitions.font_data.insert(
                    name.to_string(),
                    std::sync::Arc::new(egui::FontData::from_owned(decoded)),
                );
            }
            Err(error) => {
                eprintln!("[installer] 内嵌字体 {name} 解码失败（使用 egui 默认字体）: {error}");
            }
        }
    }
    if definitions.font_data.contains_key("too-installer-sans") {
        definitions
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "too-installer-sans".to_string());
    }
    ctx.set_fonts(definitions);
}

#[cfg(test)]
mod tests {
    use super::*;
    use too_desktop_egui::theme::Rgba;

    fn rgb(hex: &str) -> Rgba {
        too_desktop_egui::theme::parse_hex_color(hex).unwrap()
    }

    #[test]
    fn embedded_theme_matches_design_tokens() {
        let theme = embedded_theme();
        assert_eq!(theme.colors.background, rgb("#141416"), "shell");
        assert_eq!(theme.colors.surface, rgb("#242427"), "panel");
        assert_eq!(theme.colors.surface_alt, rgb("#29292d"), "field");
        assert_eq!(theme.colors.primary, rgb("#f08aa8"), "primaryBg");
        assert_eq!(theme.colors.primary_hover, rgb("#f5a3bc"), "primaryHover");
        assert_eq!(theme.colors.accent, rgb("#e87191"), "pink");
        assert_eq!(theme.colors.text_primary, rgb("#ededf0"), "text");
        assert_eq!(theme.colors.text_secondary, rgb("#c4c4ce"), "textSecondary");
        assert_eq!(theme.colors.text_muted, rgb("#a1a1ad"), "textMuted");
        assert_eq!(theme.colors.border, rgb("#303034"), "line");
        assert_eq!(theme.colors.info, rgb("#7ecef4"), "focus");
        assert_eq!(theme.colors.danger, rgb("#f2b09a"), "errorText");
        assert_eq!(theme.colors.success, rgb("#73b88a"), "generationSuccess");
        assert_eq!(theme.radii.sm, 8.0);
        assert_eq!(theme.radii.md, 12.0);
        assert_eq!(theme.radii.lg, 16.0);
        assert_eq!(theme.typography.sizes.md, 13.0);
        assert_eq!(theme.typography.sizes.xs, 11.0);
    }

    #[test]
    fn extra_palette_constants_match_theme_json() {
        let value: serde_json::Value = serde_json::from_str(THEME_JSON).unwrap();
        let dark = &value["colors"]["dark"];
        let expect = |key: &str| {
            too_desktop_egui::theme::parse_hex_color(dark[key].as_str().unwrap()).unwrap()
        };
        assert_eq!(PRIMARY_INK, expect("primaryText").to_egui());
        assert_eq!(LINE_STRONG, expect("lineStrong").to_egui());
        assert_eq!(FIELD_HOVER, expect("hover").to_egui());
        assert_eq!(ACCENT_WASH, expect("accentWash").to_egui());
        assert_eq!(ACCENT_LINE, expect("accentLine").to_egui());
    }

    #[test]
    fn embedded_fonts_decode_to_valid_egui_fonts() {
        for bytes in [FONT_400_WOFF2, FONT_600_WOFF2] {
            let decoded = too_desktop_egui::theme::decode_font_bytes(bytes).unwrap();
            assert!(!decoded.is_empty());
            assert!(too_desktop_egui::theme::font_bytes_valid(&decoded));
        }
    }
}
