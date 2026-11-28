//! Skia 字体：把工程内的 woff2 字重实例解压成 ttf 后从内存建立 `Typeface`。
//!
//! 字体来源与 egui 侧完全一致（`assets/fonts/TooDesktopSans-{400,500,600,650}.woff2`
//! + `segui-var-wordmark-600.ttf`），保证 Skia 与 Chromium 拿到同一份字形轮廓。

use std::sync::OnceLock;

use skia_safe::font::Edging;
use skia_safe::{Data, Font, FontHinting, FontMgr, Typeface};

const FONT_400: &[u8] = include_bytes!("../../assets/fonts/TooDesktopSans-400.woff2");
const FONT_500: &[u8] = include_bytes!("../../assets/fonts/TooDesktopSans-500.woff2");
const FONT_600: &[u8] = include_bytes!("../../assets/fonts/TooDesktopSans-600.woff2");
const FONT_650: &[u8] = include_bytes!("../../assets/fonts/TooDesktopSans-650.woff2");
const FONT_WORDMARK: &[u8] = include_bytes!("../../assets/fonts/segui-var-wordmark-600.ttf");

/// 与 `settings_models::Weight` 一一对应的字重档位。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    Regular,
    Medium,
    SemiBold,
    Title,
    Wordmark,
}

impl Weight {
    fn index(self) -> usize {
        match self {
            Weight::Regular => 0,
            Weight::Medium => 1,
            Weight::SemiBold => 2,
            Weight::Title => 3,
            Weight::Wordmark => 4,
        }
    }

    fn bytes(self) -> &'static [u8] {
        match self {
            Weight::Regular => FONT_400,
            Weight::Medium => FONT_500,
            Weight::SemiBold => FONT_600,
            Weight::Title => FONT_650,
            Weight::Wordmark => FONT_WORDMARK,
        }
    }
}

fn cache() -> &'static [Option<Typeface>; 5] {
    static CACHE: OnceLock<[Option<Typeface>; 5]> = OnceLock::new();
    CACHE.get_or_init(|| {
        let mgr = FontMgr::new();
        [
            Weight::Regular,
            Weight::Medium,
            Weight::SemiBold,
            Weight::Title,
            Weight::Wordmark,
        ]
        .map(|w| {
            let ttf = match crate::theme::decode_font_bytes(w.bytes()) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("[skia] 字体 {:?} 解码失败: {e}", w);
                    return None;
                }
            };
            mgr.new_from_data(Data::new_copy(&ttf), None)
        })
    })
}

/// 取某字重的 Skia `Typeface`（进程内只解析一次）。
pub fn typeface(weight: Weight) -> Option<Typeface> {
    cache()[weight.index()].clone()
}

/// 字形推进量的取整策略（Chromium 的亚像素定位模式标定用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapGlyphX {
    /// 不取整：每个字形按精确的分数设备像素绘制，由 Skia 量化到 1/4 相位。
    None,
    /// 每个字形原点取整到整设备像素（推进量仍为分数）。
    Origin,
    /// 每个字形原点与推进量都取整到整设备像素。
    Advance,
}

impl SnapGlyphX {
    pub fn to_round(self, v: f32) -> f32 {
        match self {
            SnapGlyphX::None => v,
            SnapGlyphX::Origin | SnapGlyphX::Advance => v.round(),
        }
    }

    /// 是否为「推进量也取整」模式。
    pub fn rounds_advance(self) -> bool {
        self == SnapGlyphX::Advance
    }
}

/// 文字渲染参数（Chromium/Blink 在 Windows 上的组合；标定见 text-spike REPORT §3）。
#[derive(Debug, Clone, Copy)]
pub struct TextConfig {
    /// 亚像素定位（Skia 把 x 量化到 1/4 像素；Chromium GPU 文本开启）。
    pub subpixel: bool,
    /// hinting：字体无 hint（Noto Sans SC），Chromium 用 none。
    pub hinting: FontHinting,
    /// 边缘模式：`SubpixelAntiAlias` = ClearType 3×1 LCD（参考图有彩色亚像素边）。
    pub edging: Edging,
    /// 是否使用线性度量（Chromium 不用）。
    pub linear_metrics: bool,
    /// 字形 x 取整策略（标定用，默认不取整）。
    pub snap_glyph_x: SnapGlyphX,
}

impl Default for TextConfig {
    fn default() -> Self {
        Self {
            subpixel: true,
            hinting: FontHinting::None,
            edging: Edging::SubpixelAntiAlias,
            linear_metrics: false,
            snap_glyph_x: SnapGlyphX::None,
        }
    }
}

impl TextConfig {
    /// 从环境变量读取标定开关（`SKIA_TEXT_SNAP`）。
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        cfg.snap_glyph_x = match std::env::var("SKIA_TEXT_SNAP").ok().as_deref() {
            Some("1") => SnapGlyphX::Origin,
            Some("2") => SnapGlyphX::Advance,
            _ => SnapGlyphX::None,
        };
        cfg
    }
}

/// 建立指定字重/字号的 Skia `Font`（字号单位 = 设备像素）。
pub fn font(weight: Weight, size_dev: f32, cfg: TextConfig) -> Option<Font> {
    let typeface = typeface(weight)?;
    let mut font = Font::from_typeface(typeface, size_dev);
    font.set_subpixel(cfg.subpixel);
    font.set_hinting(cfg.hinting);
    font.set_edging(cfg.edging);
    font.set_linear_metrics(cfg.linear_metrics);
    font.set_embedded_bitmaps(true);
    Some(font)
}
