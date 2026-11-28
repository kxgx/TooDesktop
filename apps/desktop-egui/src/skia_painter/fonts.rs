//! Skia 字体：把工程内的 woff2 字重实例解压成 ttf 后从内存建立 `Typeface`。
//!
//! 字体来源与 egui 侧完全一致（`assets/fonts/TooDesktopSans-{400,500,600,650}.woff2`
//! + `segui-var-wordmark-600.ttf`），保证 Skia 与 Chromium 拿到同一份字形轮廓。
//!
//! 文字整形：Skia 的 `measure_str`/`draw_str` **不做 GPOS 字距**（实测 "TA" 的宽度
//! 等于 T+A 的宽度之和），而 Chromium/Blink 用 HarfBuzz 整形后再把逐字形位置交给 Skia。
//! 因此这里用纯 Rust 的 HarfBuzz 实现 [`rustybuzz`] 对同一份 ttf 整形，得到与 Blink
//! 相同的字形 ID 与前进量（含 GPOS kern），再交给 Skia 的 `draw_glyphs` 光栅化——
//! 既保留 `SubpixelAntiAlias` 的 LCD 3×1 亚像素光栅，也修正了混排正文的相位。

use std::sync::OnceLock;

use rustybuzz::UnicodeBuffer;
use skia_safe::font::Edging;
use skia_safe::{Data, Font, FontHinting, FontMgr, GlyphId, Typeface};

const FONT_400: &[u8] = include_bytes!("../../assets/fonts/TooDesktopSans-400.woff2");
const FONT_500: &[u8] = include_bytes!("../../assets/fonts/TooDesktopSans-500.woff2");
const FONT_600: &[u8] = include_bytes!("../../assets/fonts/TooDesktopSans-600.woff2");
const FONT_650: &[u8] = include_bytes!("../../assets/fonts/TooDesktopSans-650.woff2");
/// CSS `font-weight:550` 的变量字体插值实例（Chromium 对 100–900 变量字体按数值插值；
/// 只有设置屏等用 600/650 静态实例的屏不需要它）。实拍：演出编辑器屏「时间线」「演出设置」
/// 「动作」等 550 文本用 600 会整段偏重（逐像素残差 100+ 级），见 show-editor 报告。
const FONT_550: &[u8] = include_bytes!("../../assets/fonts/TooDesktopSans-550.woff2");
/// checkbox 的 "✓"（U+2713）专用子集：原版 `input[type=checkbox]:checked:after`
/// `{content:"✓";font-size:13px;font-weight:800}` 实际由 **Segoe UI Symbol** 渲染
/// （TooDesktopSans 虽含 U+2713，Chromium 的符号字形回退仍选了系统符号字体；
/// 参考图墨迹 8.54×9.69 CSS 与 Segoe UI Symbol 13px 完全一致，与 TooDesktopSans 的
/// 10.5 CSS 高不符）。子集只保留这一个字符；`font-synthesis:none` 所以没有合成加粗。
const FONT_CHECK: &[u8] = include_bytes!("../../assets/fonts/check-symbol.ttf");
const FONT_WORDMARK: &[u8] = include_bytes!("../../assets/fonts/segui-var-wordmark-600.ttf");
/// 「配置向导」顶栏字标：`.setup-head .wordmark` 的 font-family 是 "Segoe UI"（不是
/// Variable Display）、weight 650 → Chromium 选 **SegoeUI-Bold** 静态字面
/// （CDP `CSS.getPlatformFontsForNode` 实测 postScriptName=SegoeUI-Bold）。
const FONT_WORDMARK_BOLD: &[u8] = include_bytes!("../../assets/fonts/segui-bold-wordmark-700.ttf");

/// 与 `settings_models::Weight` 一一对应的字重档位。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    Regular,
    Medium,
    SemiBold,
    /// CSS `font-weight:550`（变量字体插值实例；其他屏未用到）。
    SemiBold550,
    /// `✓`（U+2713）的 800 字重子集字体（checkbox 对勾）。
    Check800,
    Title,
    Wordmark,
    /// "Segoe UI" Bold（静态字面，设置屏字标用的是 Variable Display 600）。
    WordmarkBold,
}

impl Weight {
    fn index(self) -> usize {
        match self {
            Weight::Regular => 0,
            Weight::Medium => 1,
            Weight::SemiBold => 2,
            Weight::SemiBold550 => 3,
            Weight::Check800 => 4,
            Weight::Title => 5,
            Weight::Wordmark => 6,
            Weight::WordmarkBold => 7,
        }
    }

    fn bytes(self) -> &'static [u8] {
        match self {
            Weight::Regular => FONT_400,
            Weight::Medium => FONT_500,
            Weight::SemiBold => FONT_600,
            Weight::SemiBold550 => FONT_550,
            Weight::Check800 => FONT_CHECK,
            Weight::Title => FONT_650,
            Weight::Wordmark => FONT_WORDMARK,
            Weight::WordmarkBold => FONT_WORDMARK_BOLD,
        }
    }
}

const ALL_WEIGHTS: [Weight; 8] = [
    Weight::Regular,
    Weight::Medium,
    Weight::SemiBold,
    Weight::SemiBold550,
    Weight::Check800,
    Weight::Title,
    Weight::Wordmark,
    Weight::WordmarkBold,
];

/// woff2 解码后的 ttf 字节（进程内常驻，`rustybuzz::Face` 借用它）。
fn ttf(weight: Weight) -> Option<&'static [u8]> {
    static TTF: OnceLock<[Option<&'static [u8]>; 8]> = OnceLock::new();
    TTF.get_or_init(|| {
        ALL_WEIGHTS.map(|w| match crate::theme::decode_font_bytes(w.bytes()) {
            Ok(bytes) => Some(&*Box::leak(bytes.into_boxed_slice())),
            Err(e) => {
                eprintln!("[skia] 字体 {w:?} 解码失败: {e}");
                None
            }
        })
    })[weight.index()]
}

fn cache() -> &'static [Option<Typeface>; 8] {
    static CACHE: OnceLock<[Option<Typeface>; 8]> = OnceLock::new();
    CACHE.get_or_init(|| {
        let mgr = FontMgr::new();
        ALL_WEIGHTS.map(|w| {
            let bytes = ttf(w)?;
            mgr.new_from_data(Data::new_copy(bytes), None)
        })
    })
}

/// 取某字重的 Skia `Typeface`（进程内只解析一次）。
pub fn typeface(weight: Weight) -> Option<Typeface> {
    cache()[weight.index()].clone()
}

/// rustybuzz 的整形面（与 Skia `Typeface` 共用同一份 ttf 字节）。
fn face(weight: Weight) -> Option<&'static rustybuzz::Face<'static>> {
    static FACES: OnceLock<[Option<rustybuzz::Face<'static>>; 8]> = OnceLock::new();
    FACES
        .get_or_init(|| {
            ALL_WEIGHTS.map(|w| ttf(w).and_then(|bytes| rustybuzz::Face::from_slice(bytes, 0)))
        })
        .get(weight.index())
        .and_then(|f| f.as_ref())
}

/// 整形后的单个字形：Skia 字形 ID + 相对行首的设备像素位置。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapedGlyph {
    pub glyph: GlyphId,
    /// 相对行首（origin）的 x 偏移（设备像素，含 GPOS 字距与 letter-spacing）。
    pub x: f32,
    /// 相对基线的 y 偏移（设备像素；横排为 0）。
    pub y: f32,
}

/// 整形结果：逐字形位置 + 整行前进量（设备像素）。
#[derive(Debug, Clone, PartialEq)]
pub struct ShapedText {
    pub glyphs: Vec<ShapedGlyph>,
    pub width: f32,
}

/// 用 rustybuzz（HarfBuzz 的纯 Rust 实现）整形一行文本，返回逐字形设备像素位置。
///
/// `size_dev` 为设备像素字号；`letter_spacing_dev` 为设备像素字距（CSS
/// `letter-spacing` 语义：每个字符簇后累加一次，含最后一个字符）。
pub fn shape(
    weight: Weight,
    size_dev: f32,
    text: &str,
    letter_spacing_dev: f32,
) -> Option<ShapedText> {
    let face = face(weight)?;
    let upem = face.units_per_em() as f32;
    let scale = size_dev / upem;
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    let shaped = rustybuzz::shape(face, &[], buffer);

    let mut glyphs = Vec::with_capacity(shaped.len());
    let mut pen_x = 0.0f32;
    let mut last_cluster = u32::MAX;
    let mut cluster_index = -1i32;
    for (info, pos) in shaped
        .glyph_infos()
        .iter()
        .zip(shaped.glyph_positions().iter())
    {
        if info.cluster != last_cluster {
            last_cluster = info.cluster;
            cluster_index += 1;
        }
        let spacing = cluster_index as f32 * letter_spacing_dev;
        glyphs.push(ShapedGlyph {
            glyph: info.glyph_id as GlyphId,
            x: pen_x + pos.x_offset as f32 * scale + spacing,
            y: pos.y_offset as f32 * scale,
        });
        pen_x += pos.x_advance as f32 * scale;
    }
    let width = pen_x + cluster_index as f32 * letter_spacing_dev;
    Some(ShapedText { glyphs, width })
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
    /// 从环境变量读取标定开关（`SKIA_TEXT_SNAP`、`SKIA_TEXT_HINT`）。
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        cfg.snap_glyph_x = match std::env::var("SKIA_TEXT_SNAP").ok().as_deref() {
            Some("1") => SnapGlyphX::Origin,
            Some("2") => SnapGlyphX::Advance,
            _ => SnapGlyphX::None,
        };
        // 字重/字体文件的 hinting 标定（仅标定用；默认 none，与 Chromium 的
        // Noto Sans SC 一致）。`SKIA_TEXT_HINT=1|2|3` → slight/normal/full。
        cfg.hinting = match std::env::var("SKIA_TEXT_HINT").ok().as_deref() {
            Some("1") => FontHinting::Slight,
            Some("2") => FontHinting::Normal,
            Some("3") => FontHinting::Full,
            _ => cfg.hinting,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 混排长正文的整形位置必须与 Blink 参考图布局一致（DOM 逐字符 x）：
    /// 「对话、听懂你说话、TA 的声音…」13px/400，第 10 个字符 A 相对行首
    /// 124.163 CSS px（T 的 7.787 前进量 + GPOS “TA” 字距 -0.624），
    /// 第 12 个字（的）相对行首 134.975 CSS px。Skia 自身测量不含字距（+0.624 偏差），
    /// 这正是 2.2k 像素差异的根因。
    #[test]
    fn shaping_matches_blink_layout() {
        let text = "对话、听懂你说话、TA 的声音、生图 · 共 20.1 GB";
        let dpi = 1.25;
        let shaped = shape(Weight::Regular, 13.0 * dpi, text, 0.0).expect("整形失败");
        let xs: Vec<f32> = shaped.glyphs.iter().map(|g| g.x / dpi).collect();
        assert!(
            (xs[10] - 124.163).abs() < 0.01,
            "A 的位置 {} 与 Blink 不符",
            xs[10]
        );
        assert!(
            (xs[12] - 134.975).abs() < 0.02,
            "的 的位置 {} 与 Blink 不符",
            xs[12]
        );
        // 不带字距的朴素累加会多出 0.624 CSS px，这里必须已修正。
        let naive: f32 = text
            .chars()
            .take(10)
            .map(|c| {
                font(Weight::Regular, 13.0 * dpi, TextConfig::default())
                    .unwrap()
                    .measure_str(c.to_string(), None)
                    .0
                    / dpi
            })
            .sum();
        assert!(xs[10] < naive - 0.5, "rustybuzz 整形未应用 GPOS 字距");
    }
}
