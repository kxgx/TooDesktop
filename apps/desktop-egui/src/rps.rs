//! 「石头剪刀布」游戏屏（原版 `RpsControls` + `rps-game.css`）的像素级复刻
//! （Skia GPU 画笔；`screens::ScreenDef::skia` 挂载，路由 id `rps`）。
//!
//! 规范来源：`docs/ui-spec.md` §3.9（几何 + 逐字文案）与 `docs/theme.json`
//! `colors.rps.dark`（R7 圆角例外族：控件 18px / 出拳按钮 10px / 字幕 12px）；
//! 几何/文案逐项对照 Electron 原版实测（`apps/desktop-egui/out/rps-dom.json`），
//! 参考图 `docs/pixel-ref/rps-dark.png`。验收数字与残差构成见
//! `docs/pixel-ref/rps-report.md`。
//!
//! **画面构成（参考图是合成的，原因见报告）**：原版猜拳是「全屏视频窗 + 左侧透明
//! 控件窗」两个窗口。开源版不发布猜拳视频（`resources/rps-game/` 只有 catalog.json），
//! 主进程从不构造 `RpsGame`，`rps.start` 不可达 —— 因此参考图按 ui-spec 用**同一份
//! 原版样式表/素材在 Chromium 152 里合成**（默认开局态：phase=choosing、第 1 局、
//! 比分 0:0、页脚 `1 / 2 / 3 出拳`）：
//! - 视频窗层：没有视频帧 → 用视频窗自己的底色 `--desktop-loading-bg`（#ffedf4）铺满；
//! - 控件窗：`rpsControlsBounds(1600×1000, 1.25)` 的真实几何 **252×336 放在 (20,332)**
//!   （横屏靠左外侧五分之一、垂直居中）。
//!
//! 坐标：1 逻辑点 = 1 CSS 像素（窗口 1600×1000，125% → 2000×1250 设备像素）。
//! - 面板/按钮的边框盒按 Chromium 的整设备像素吸附（`PixelSnappedIntRect`）取值，
//!   见 [`CHOICE_RECTS`]；文字 x **不吸附**，基线用 [`crate::pixels::baseline`]
//!   （Blink 行盒公式：hhea ascent=1em / descent=0.2em）。
//! - 控件窗玻璃是半透明色（`rgba(40,35,43,.68)`）：本屏按参考图实测**合成后的不透明
//!   值**绘制（109,100,107），边框同理（面板 135,122,131 / 按钮 134,122,131）。
//!   半透明画笔在 `Painter` 里会被二次预乘（迁移指南坑 16），不能直接传 alpha。
//! - 文字是 **LCD 亚像素 AA**（参考图有彩色边；面板半透明底没有关掉 Chromium 的
//!   subpixel），因此用画笔默认 `TextConfig`（`SubpixelAntiAlias`）。
//! - 比分数字是 `font-weight:700`（`<b>` + 变量字体插值）：现有 `fonts::Weight` 只有
//!   400/500/550/600/650，650 与 700 的 advance 16.97 vs 17.5 设备像素会把整段比分
//!   拉偏，因此本屏自带 **700 子集字体**（`assets/fonts/TooDesktopSans-700-digits.woff2`，
//!   由 `tools/build-rps-assets.py` 生成），不改共享的 `fonts.rs` 字重表。
//! - 手势图（1254² PNG → 39×39 CSS）的缩小由 Chromium 的 mipmap+三线性完成：离线按
//!   拟合模型（LOD 4.5，SAD 1.34–2.18 级）缩到 **49×49 设备像素**并合成到玻璃底色，
//!   Rust 侧 1:1 绘制（同迁移指南坑 13 的做法），生成脚本 `tools/build-rps-assets.py`。

use std::sync::OnceLock;

use egui::Color32;
use skia_safe::{font::Edging, Font, FontHinting, Paint, Point, Typeface};

use crate::pixels::{baseline, HAIR};
use crate::skia_painter::fonts::Weight;
use crate::skia_painter::painter::{Corners, Painter, RectF};

// ---------------------------------------------------------------------------
// 设计令牌（docs/theme.json colors.rps.dark + 合成后的实测值）
// ---------------------------------------------------------------------------

/// 深色主题 rps 令牌。测试 `palette_matches_theme_json` 保证与 docs/theme.json 一致。
#[allow(missing_docs)]
pub mod c {
    use egui::Color32;
    /// `--rps-paper`
    pub const PAPER: Color32 = Color32::from_rgb(0x35, 0x30, 0x39);
    /// `--rps-edge`
    pub const EDGE: Color32 = Color32::from_rgb(0x78, 0x64, 0x75);
    /// `--rps-ink`（面板正文/图标）
    pub const INK: Color32 = Color32::from_rgb(0xf9, 0xee, 0xe7);
    /// `--rps-muted`
    pub const MUTED: Color32 = Color32::from_rgb(0xc4, 0xb1, 0xbe);
    /// `--rps-accent`（比分数字）
    pub const ACCENT: Color32 = Color32::from_rgb(0xf3, 0xb2, 0xc7);
    /// `--rps-glass` `rgba(40,35,43,.68)` 合成到视频窗底色后的实测值
    /// （0.68×(40,35,43) + 0.32×(255,237,244) → 108.8/99.64/107.32 → 8 位取整）。
    pub const GLASS: Color32 = Color32::from_rgb(109, 100, 107);
    /// 面板边框 `--rps-glass-edge` `rgba(234,210,224,.2)` 合成到玻璃上的实测值
    /// （控件窗是独立透明窗口/合成层，参考图实测 135,122,131；按钮边框 134,122,131，
    /// 差 1 级来自合成层取整，按参考图分别取）。
    pub const PANEL_EDGE: Color32 = Color32::from_rgb(135, 122, 131);
    /// 出拳按钮边框（同一 `--rps-glass-edge`，合成到玻璃上的实测值）
    pub const CHOICE_EDGE: Color32 = Color32::from_rgb(134, 122, 131);
    /// 视频窗底色 `--desktop-loading-bg`（两主题同值）
    pub const DESKTOP_LOADING_BG: Color32 = Color32::from_rgb(0xff, 0xed, 0xf4);
    /// `--rps-caption-bg`（字幕底；默认开局态无字幕，登记备查）
    pub const CAPTION_BG: Color32 = Color32::from_rgb(30, 26, 33);
    /// `--rps-caption-ink`
    pub const CAPTION_INK: Color32 = Color32::from_rgb(0xff, 0xf7, 0xfa);
}

// ---------------------------------------------------------------------------
// 文案（逐字来自 docs/ui-spec.md §3.9；测试保证逐字一致）
// ---------------------------------------------------------------------------

/// 面板标题（`<header><strong>`）。
pub const T_TITLE: &str = "猜拳";
/// 局数（`.rps-round-number`；默认开局态第 1 局）。
pub const T_ROUND: &str = "第 1 局";
/// 回合行占位文案（phase=choosing）。
pub const T_CHOOSING: &str = "选一个手势";
/// 记分左侧标签。
pub const T_YOU: &str = "你";
/// 记分右侧标签。
pub const T_TULING: &str = "图零零";
/// 记分分隔符。
pub const T_COLON: &str = ":";
/// 默认开局态比分（你 / 图零零）。
pub const SCORE: [&str; 2] = ["0", "0"];
/// 页脚左：退出提示。
pub const T_FOOT_ESC: &str = "Esc 退出";
/// 页脚右：快捷键提示（非结算态）。
pub const T_FOOT_KEYS: &str = "1 / 2 / 3 出拳";
/// 手势按钮（`rps-game.tsx` `names`）与 kbd 序号。
pub const MOVES: [(&str, &str); 3] = [("石头", "1"), ("剪刀", "2"), ("布", "3")];
/// 关闭按钮 aria（不绘制，登记备查）。
pub const T_CLOSE_ARIA: &str = "退出猜拳";
/// 关闭按钮 title（不绘制，登记备查）。
pub const T_CLOSE_TITLE: &str = "退出 · Esc";

/// 本屏用到的全部图标（测试保证 `assets/icons.json` 里存在）。
pub const ICONS_USED: &[&str] = &["X"];

// ---------------------------------------------------------------------------
// 几何（CSS 像素；来源 rps-dom.json + §3.9）
// ---------------------------------------------------------------------------

/// 控件窗几何：`rpsControlsBounds(workArea=1600×1000, scale=1.25)` 的真实值
/// （margin=min(20,100,62.5)=20，宽=252，高=336，x=20，y=(1000-336)/2=332）。
pub const PANEL: RectF = RectF {
    x: 20.0,
    y: 332.0,
    w: 252.0,
    h: 336.0,
};
/// 控件窗圆角（R7 例外族 18px）。
pub const PANEL_RADIUS: f32 = 18.0;
/// 出拳按钮圆角（R7 例外族 10px）。
pub const CHOICE_RADIUS: f32 = 10.0;
/// 字幕圆角（R7 例外族 12px；默认开局态无字幕，登记备查）。
pub const SUBTITLE_RADIUS: f32 = 12.0;

/// 三个出拳按钮的边框盒（CSS；已按 Chromium 整设备像素吸附）：
/// 设备 `[45,546)-[320,621)` / `[45,628)-[320,703)` / `[45,711)-[320,785)`。
pub const CHOICE_RECTS: [RectF; 3] = [
    RectF {
        x: 36.0,
        y: 436.8,
        w: 220.0,
        h: 60.0,
    },
    RectF {
        x: 36.0,
        y: 502.4,
        w: 220.0,
        h: 60.0,
    },
    RectF {
        x: 36.0,
        y: 568.8,
        w: 220.0,
        h: 59.2,
    },
];

/// 手势图内容框的设备像素窗口（左列固定 62，行起点见 `build-rps-assets.py`）：
/// 49×49 设备像素 = 39.2×39.2 CSS（object-fit:contain 后的 39×39 内容 + 边缘半像素）。
pub const HAND_POS: [(f32, f32); 3] = [(49.6, 447.2), (49.6, 512.8), (49.6, 578.4)];
/// 手势图每边设备像素（49）。
pub const HAND_DEV: f32 = 49.0;
/// 手势图的 CSS 绘制边长（49 / 1.25 = 39.2）。
pub const HAND_SIZE: f32 = HAND_DEV / 1.25;

/// 关闭图标（lucide `X`，15×15，stroke-width 1.65 用户单位）位置。
pub const ICON_X: (f32, f32, f32) = (234.4, 350.4, 15.0);

/// 一条文本的绘制规格（x / 行盒顶 / 行高 / 字号 / 字重 / 颜色）。
#[derive(Debug, Clone, Copy)]
pub struct TextSpec {
    pub text: &'static str,
    pub x: f32,
    pub top: f32,
    pub line_height: f32,
    pub size: f32,
    pub weight: Weight,
    pub color: Color32,
}

/// 全部正文文本（顺序即绘制顺序；几何取自 `rps-dom.json` 行盒）。
pub const TEXTS: &[TextSpec] = &[
    TextSpec {
        text: T_TITLE,
        x: 35.8,
        top: 348.05,
        line_height: 19.5,
        size: 13.0,
        weight: Weight::SemiBold,
        color: c::INK,
    },
    TextSpec {
        text: T_ROUND,
        x: 71.8,
        top: 350.3,
        line_height: 15.0,
        size: 10.0,
        weight: Weight::Regular,
        color: c::INK,
    },
    TextSpec {
        text: T_YOU,
        x: 84.8875,
        top: 378.55,
        line_height: 16.5,
        size: 11.0,
        weight: Weight::Regular,
        color: c::INK,
    },
    TextSpec {
        text: T_COLON,
        x: 133.4625,
        top: 378.55,
        line_height: 16.5,
        size: 11.0,
        weight: Weight::Regular,
        color: c::INK,
    },
    TextSpec {
        text: T_TULING,
        x: 174.1,
        top: 378.55,
        line_height: 16.5,
        size: 11.0,
        weight: Weight::Regular,
        color: c::INK,
    },
    TextSpec {
        text: T_CHOOSING,
        x: 35.8,
        top: 411.3,
        line_height: 18.0,
        size: 12.0,
        weight: Weight::Medium,
        color: c::INK,
    },
    TextSpec {
        text: MOVES[0].0,
        x: 100.6,
        top: 456.95,
        line_height: 19.5,
        size: 13.0,
        weight: Weight::Medium,
        color: c::INK,
    },
    TextSpec {
        text: MOVES[1].0,
        x: 100.6,
        top: 522.75,
        line_height: 19.5,
        size: 13.0,
        weight: Weight::Medium,
        color: c::INK,
    },
    TextSpec {
        text: MOVES[2].0,
        x: 100.6,
        top: 588.55,
        line_height: 19.5,
        size: 13.0,
        weight: Weight::Medium,
        color: c::INK,
    },
    TextSpec {
        text: MOVES[0].1,
        x: 236.85,
        top: 459.2,
        line_height: 15.0,
        size: 10.0,
        weight: Weight::Regular,
        color: c::INK,
    },
    TextSpec {
        text: MOVES[1].1,
        x: 236.85,
        top: 525.0,
        line_height: 15.0,
        size: 10.0,
        weight: Weight::Regular,
        color: c::INK,
    },
    TextSpec {
        text: MOVES[2].1,
        x: 236.85,
        top: 590.8,
        line_height: 15.0,
        size: 10.0,
        weight: Weight::Regular,
        color: c::INK,
    },
    TextSpec {
        text: T_FOOT_ESC,
        x: 35.8,
        top: 638.2,
        line_height: 15.0,
        size: 10.0,
        weight: Weight::Regular,
        color: c::INK,
    },
    TextSpec {
        text: T_FOOT_KEYS,
        x: 200.5,
        top: 638.2,
        line_height: 15.0,
        size: 10.0,
        weight: Weight::Regular,
        color: c::INK,
    },
];

/// 比分数字（`<b>`：23px / 700 / 行高 1 / accent）：(x, 行盒顶, 文本)。
pub const SCORE_DIGITS: [(f32, f32, &str); 2] =
    [(107.8875, 375.3, SCORE[0]), (148.525, 375.3, SCORE[1])];
/// 比分数字字号（CSS）。
pub const SCORE_SIZE: f32 = 23.0;
/// 比分数字行高（`line-height:1`）。
pub const SCORE_LINE_HEIGHT: f32 = 23.0;

// ---------------------------------------------------------------------------
// 位图与 700 字重数字字体
// ---------------------------------------------------------------------------

/// 一张解码后的 RGBA8 位图。
struct Bitmap {
    w: u32,
    h: u32,
    rgba: Vec<u8>,
}

fn decode(bytes: &[u8], what: &str) -> Bitmap {
    match image::load_from_memory(bytes) {
        Ok(img) => {
            let rgba = img.to_rgba8();
            Bitmap {
                w: rgba.width(),
                h: rgba.height(),
                rgba: rgba.into_raw(),
            }
        }
        Err(e) => {
            eprintln!("[skia] rps 位图「{what}」解码失败: {e}");
            Bitmap {
                w: 1,
                h: 1,
                rgba: vec![0, 0, 0, 0],
            }
        }
    }
}

/// 三个手势位图（由 `tools/build-rps-assets.py` 从原版 1254² PNG 预先缩到设备像素并
/// 合成玻璃底色；见模块注释）。
fn hand_bitmaps() -> &'static [Bitmap; 3] {
    static HANDS: OnceLock<[Bitmap; 3]> = OnceLock::new();
    HANDS.get_or_init(|| {
        [
            decode(include_bytes!("../assets/rps/rock.png"), "石头"),
            decode(include_bytes!("../assets/rps/scissors.png"), "剪刀"),
            decode(include_bytes!("../assets/rps/paper.png"), "布"),
        ]
    })
}

/// 比分数字的 700 字重子集字体（原版变量字体 wght=700 实例，只含 0-9；存 ttf 不压缩：
/// `woff2-patched` 对 fontTools 子集+实例化产物实测解压失败，见 `build-rps-assets.py`）。
const SCORE_FONT_TTF: &[u8] = include_bytes!("../assets/fonts/TooDesktopSans-700-digits.ttf");

fn score_ttf() -> Option<&'static [u8]> {
    static TTF: OnceLock<Option<&'static [u8]>> = OnceLock::new();
    *TTF.get_or_init(|| match crate::theme::decode_font_bytes(SCORE_FONT_TTF) {
        Ok(bytes) => Some(&*Box::leak(bytes.into_boxed_slice())),
        Err(e) => {
            eprintln!("[skia] rps 比分字体解码失败: {e}");
            None
        }
    })
}

fn score_typeface() -> Option<Typeface> {
    static TF: OnceLock<Option<Typeface>> = OnceLock::new();
    (*TF.get_or_init(|| {
        let bytes = score_ttf()?;
        skia_safe::FontMgr::new().new_from_data(skia_safe::Data::new_copy(bytes), None)
    }))
    .clone()
}

fn score_face() -> Option<&'static rustybuzz::Face<'static>> {
    static FACE: OnceLock<Option<rustybuzz::Face<'static>>> = OnceLock::new();
    FACE.get_or_init(|| score_ttf().and_then(|b| rustybuzz::Face::from_slice(b, 0)))
        .as_ref()
}

/// 以 700 字重画一行数字（与 `Painter::text_spaced` 同一条光栅管线：rustybuzz 整形 +
/// 1/64 设备像素量化 + Skia `SubpixelAntiAlias`）。
fn text_bold(
    p: &mut Painter,
    x: f32,
    top: f32,
    line_height: f32,
    text: &str,
    size: f32,
    color: Color32,
) {
    let Some(face) = score_face() else { return };
    let Some(typeface) = score_typeface() else {
        return;
    };
    let dpi = p.dpi();
    let mut font = Font::from_typeface(typeface, size * dpi);
    font.set_subpixel(true);
    font.set_hinting(FontHinting::None);
    font.set_edging(Edging::SubpixelAntiAlias);
    font.set_linear_metrics(false);
    let upem = face.units_per_em() as f32;
    let scale = size * dpi / upem;
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    let shaped = rustybuzz::shape(face, &[], buffer);
    let origin_x = x * dpi;
    let origin_y = baseline(top, line_height, size) * dpi;
    let mut glyphs = Vec::new();
    let mut positions = Vec::new();
    let mut pen = 0.0f32;
    for (info, pos) in shaped
        .glyph_infos()
        .iter()
        .zip(shaped.glyph_positions().iter())
    {
        let gx = pen + pos.x_offset as f32 * scale;
        let q = ((origin_x + gx) * 64.0).round() / 64.0 - origin_x;
        glyphs.push(skia_safe::GlyphId::from(info.glyph_id as u16));
        positions.push(Point::new(q, pos.y_offset as f32 * scale));
        pen += pos.x_advance as f32 * scale;
    }
    if glyphs.is_empty() {
        return;
    }
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_safe::Color::from_argb(
        color.a(),
        color.r(),
        color.g(),
        color.b(),
    ));
    p.canvas().draw_glyphs_at(
        &glyphs,
        positions.as_slice(),
        (origin_x, origin_y),
        &font,
        &paint,
    );
}

// ---------------------------------------------------------------------------
// 绘制
// ---------------------------------------------------------------------------

/// 整屏绘制入口（1600×1000 CSS → 2000×1250 设备像素）。
pub fn draw(p: &mut Painter) {
    // 视频窗层：全屏，没有视频帧 → 视频窗自己的 `--desktop-loading-bg`。
    p.clear(c::DESKTOP_LOADING_BG);

    // `#root{border-radius:18px;overflow:hidden}` 的圆角裁剪：原版控件窗是 100% 的
    // `#root`，面板填充/边框与裁剪掩膜**同半径叠加**。参考图的圆角外缘比单次绘制更淡
    // （实测 §5.4：把这一层 AA 圆角裁剪也画上后，面板四角残差 480→264、max 37→17），
    // 因此这里显式复刻该裁剪层（不用只画 fill+border 的近似）。
    p.save();
    p.clip_rrect(PANEL, Corners::all(PANEL_RADIUS));

    // 控件窗：玻璃底 + 1 设备像素边（R7 例外圆角 18px）。
    p.fill_rrect(PANEL, Corners::all(PANEL_RADIUS), c::GLASS);
    p.stroke_rrect(PANEL, Corners::all(PANEL_RADIUS), HAIR, c::PANEL_EDGE);

    // 三个出拳按钮的描边（无填充；10px 圆角）。
    for rect in &CHOICE_RECTS {
        p.stroke_rrect(*rect, Corners::all(CHOICE_RADIUS), HAIR, c::CHOICE_EDGE);
    }

    // 手势位图（预缩放到设备像素，1:1 绘制）。
    let hands = hand_bitmaps();
    for (i, bmp) in hands.iter().enumerate() {
        let (x, y) = HAND_POS[i];
        p.image_rgba(
            RectF::xywh(x, y, HAND_SIZE, HAND_SIZE),
            bmp.w,
            bmp.h,
            &bmp.rgba,
            1.0,
        );
    }

    // 正文。
    for t in TEXTS {
        p.text(
            t.x,
            baseline(t.top, t.line_height, t.size),
            t.text,
            t.size,
            t.weight,
            t.color,
        );
    }

    // 比分数字（23px / 700 / accent）。
    for (x, top, text) in SCORE_DIGITS {
        text_bold(p, x, top, SCORE_LINE_HEIGHT, text, SCORE_SIZE, c::ACCENT);
    }

    // 关闭图标（lucide X，subpixel 位置不吸附）。
    p.icon("X", ICON_X.0, ICON_X.1, ICON_X.2, c::INK);

    p.restore();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(v: f32) -> f32 {
        v * crate::pixels::PHYS
    }

    fn assert_device_integer(v: f32, what: &str) {
        let d = dev(v);
        assert!((d - d.round()).abs() < 1e-3, "{what} = {d} 不是整设备像素");
    }

    /// 令牌与 `docs/theme.json` 的 rps 深色令牌一致；合成色由令牌/底色推导。
    #[test]
    fn palette_matches_theme_json() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/theme.json");
        let raw = std::fs::read_to_string(path).expect("读取 docs/theme.json");
        let v: serde_json::Value = serde_json::from_str(&raw).expect("theme.json 可解析");
        let dark = &v["colors"]["rps"]["dark"];
        let expect = |key: &str| -> Color32 {
            let s = dark[key].as_str().unwrap_or("");
            crate::theme::parse_hex_color(s)
                .unwrap_or_default()
                .to_egui()
        };
        for (key, got) in [
            ("paper", c::PAPER),
            ("edge", c::EDGE),
            ("ink", c::INK),
            ("muted", c::MUTED),
            ("accent", c::ACCENT),
        ] {
            assert_eq!(got, expect(key), "令牌 rps.{key} 与 docs/theme.json 不一致");
        }
        // 半透明令牌的合成实测值：glass 0.68 叠在视频窗底色上。
        assert_eq!(
            dark["glass"].as_str(),
            Some("rgba(40,35,43,.68)"),
            "--rps-glass 变化后必须重测合成色"
        );
        assert_eq!(
            dark["glassEdge"].as_str(),
            Some("rgba(234,210,224,.2)"),
            "--rps-glass-edge 变化后必须重测合成色"
        );
        // 合成：0.68×(40,35,43)+0.32×(255,237,244)。
        let glass: [f32; 3] = [
            0.68 * 40.0 + 0.32 * 255.0,
            0.68 * 35.0 + 0.32 * 237.0,
            0.68 * 43.0 + 0.32 * 244.0,
        ];
        assert_eq!(
            [c::GLASS.r(), c::GLASS.g(), c::GLASS.b()],
            [
                glass[0].round() as u8,
                glass[1].round() as u8,
                glass[2].round() as u8
            ],
            "玻璃合成色与推导不一致"
        );
        assert_eq!(
            c::DESKTOP_LOADING_BG,
            crate::theme::parse_hex_color("#ffedf4")
                .unwrap_or_default()
                .to_egui()
        );
        // R7 圆角例外族：18/10/12，不是 8/12/16。
        assert_eq!(PANEL_RADIUS, 18.0);
        assert_eq!(CHOICE_RADIUS, 10.0);
        assert_eq!(SUBTITLE_RADIUS, 12.0);
        let radii = &v["radii"]["exceptions"];
        assert_eq!(radii["rpsControls"].as_str(), Some("18px"));
        assert_eq!(radii["rpsChoice"].as_str(), Some("10px"));
        assert_eq!(radii["rpsSubtitle"].as_str(), Some("12px"));
    }

    /// 文案逐字来自 docs/ui-spec.md §3.9（默认开局态）。
    #[test]
    fn text_is_verbatim_from_spec() {
        assert_eq!(T_TITLE, "猜拳");
        assert_eq!(T_ROUND, "第 1 局");
        assert_eq!(T_CHOOSING, "选一个手势");
        assert_eq!((T_YOU, T_TULING, T_COLON), ("你", "图零零", ":"));
        assert_eq!(SCORE, ["0", "0"]);
        assert_eq!(T_FOOT_ESC, "Esc 退出");
        assert_eq!(T_FOOT_KEYS, "1 / 2 / 3 出拳");
        assert_eq!(MOVES, [("石头", "1"), ("剪刀", "2"), ("布", "3")]);
        assert_eq!(T_CLOSE_ARIA, "退出猜拳");
        assert_eq!(T_CLOSE_TITLE, "退出 · Esc");
        // 绘制文本里出现的手势名/kbd 序号/提示必须逐字来自 MOVES / 页脚常量。
        for t in TEXTS {
            assert!(
                MOVES
                    .iter()
                    .any(|(name, key)| *name == t.text || *key == t.text)
                    || t.text == T_FOOT_KEYS
                    || t.text == T_FOOT_ESC
                    || t.text == T_TITLE
                    || t.text == T_ROUND
                    || t.text == T_CHOOSING
                    || t.text == T_YOU
                    || t.text == T_TULING
                    || t.text == T_COLON,
                "未登记的文案: {}",
                t.text
            );
        }
    }

    /// 控件窗几何 = 原版 `rpsControlsBounds(1600×1000, 1.25)`（252×336 @ (20,332)）。
    #[test]
    fn panel_geometry_matches_rps_layout() {
        assert_eq!(
            (PANEL.x, PANEL.y, PANEL.w, PANEL.h),
            (20.0, 332.0, 252.0, 336.0)
        );
        assert_device_integer(PANEL.x, "面板左");
        assert_device_integer(PANEL.y, "面板顶");
        assert_device_integer(PANEL.x + PANEL.w, "面板右");
        assert_device_integer(PANEL.y + PANEL.h, "面板底");
        // 边框 0.8 CSS = 1 设备像素（Chromium 对 1px 边框的吸附）。
        assert_eq!(dev(HAIR), 1.0);
    }

    /// 按钮边框盒按整设备像素吸附，且与参考图实测的设备矩形一致。
    #[test]
    fn choice_rects_are_pixel_snapped() {
        let expect_dev = [
            [45.0, 546.0, 320.0, 621.0],
            [45.0, 628.0, 320.0, 703.0],
            [45.0, 711.0, 320.0, 785.0],
        ];
        for (i, rect) in CHOICE_RECTS.iter().enumerate() {
            let got = [
                dev(rect.x),
                dev(rect.y),
                dev(rect.right()),
                dev(rect.bottom()),
            ];
            for (a, b) in got.iter().zip(expect_dev[i].iter()) {
                assert!(
                    (a - b).abs() < 1e-3,
                    "按钮 {i} 设备矩形 {got:?} != {expect_dev:?}"
                );
            }
            for v in got {
                assert!((v - v.round()).abs() < 1e-3, "按钮 {i} 不是整设备像素");
            }
        }
        // 手势图窗口：设备列 62..111，行 559/641/723（49×49）。
        for (i, (x, y)) in HAND_POS.iter().enumerate() {
            assert!((dev(*x) - 62.0).abs() < 1e-3, "手势图 {i} 左缘");
            assert!(
                (dev(*y) - [559.0, 641.0, 723.0][i]).abs() < 1e-3,
                "手势图 {i} 顶"
            );
            assert!((dev(HAND_SIZE) - 49.0).abs() < 1e-3, "手势图尺寸");
        }
    }

    /// 图标必须存在于 `assets/icons.json` 且能被 Skia 解析。
    #[test]
    fn icons_exist() {
        let raw = include_str!("../assets/icons.json");
        let value: serde_json::Value = serde_json::from_str(raw).expect("icons.json 必须可解析");
        let map = value.as_object().expect("icons.json 顶层为对象");
        for name in ICONS_USED {
            let paths = map
                .get(*name)
                .unwrap_or_else(|| panic!("缺少图标 {name}"))
                .as_array()
                .expect("图标为路径数组");
            assert!(!paths.is_empty(), "图标 {name} 没有路径");
            for p in paths {
                let d = p["d"].as_str().expect("路径有 d");
                assert!(
                    skia_safe::Path::from_svg(d).is_some(),
                    "图标 {name} 的 SVG 路径无法被 Skia 解析"
                );
            }
        }
    }

    /// 比分数字字体（700 子集）可用，且 "0" 的 advance 与 Blink DOM 一致：
    /// DOM `.rps-score b` 宽 13.575 CSS（23px，wght=700）→ 16.96875 设备像素。
    #[test]
    fn score_digit_font_matches_blink_dom() {
        let face = score_face().expect("700 数字字体整形面");
        assert!(score_typeface().is_some(), "700 数字字体 Typeface");
        let dpi = crate::pixels::PHYS;
        let upem = face.units_per_em() as f32;
        let scale = SCORE_SIZE * dpi / upem;
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str("0");
        buffer.guess_segment_properties();
        let shaped = rustybuzz::shape(face, &[], buffer);
        let mut adv = 0.0f32;
        for pos in shaped.glyph_positions() {
            adv += pos.x_advance as f32 * scale;
        }
        assert!(
            (adv - 13.575 * dpi).abs() < 0.05,
            "数字 0 的 advance {adv}（设备像素）与 Blink DOM 13.575 CSS 不一致"
        );
        // 650 档（Title）在同字号下的 advance 只差 0.14 设备像素、但字面墨迹明显不同
        // （见 `score_digit_700_ink_differs_from_650`）—— 这正是本屏要自带 700 的原因。
        let s650 = crate::skia_painter::fonts::shape(Weight::Title, SCORE_SIZE * dpi, "0", 0.0)
            .expect("650 整形");
        assert!(
            (s650.width - adv).abs() < 0.5,
            "650 与 700 的 advance 异常（{} vs {}）",
            s650.width,
            adv
        );
    }

    /// 650 与 700 实例的 "0" 光栅必须明显不同：否则本屏自带的 700 字体是多余的，
    /// 应改用共享 `Weight::Title`（回归保护：字重表新增 700 后可以合并）。
    ///
    /// 注意两者 **advance 只差 0.14 设备像素、墨迹像素数几乎相同**（实测 240/238），
    /// 但逐像素灰度分布差异很大（笔画粗细不同）——所以只能比较位图，不能比墨量。
    #[test]
    fn score_digit_700_ink_differs_from_650() {
        let raster = |font: Font| -> Vec<u8> {
            let mut surface = skia_safe::surfaces::raster_n32_premul((64, 64)).expect("CPU 画布");
            let canvas = surface.canvas();
            canvas.clear(skia_safe::Color::TRANSPARENT);
            let mut paint = Paint::default();
            paint.set_anti_alias(true);
            paint.set_color(skia_safe::Color::WHITE);
            canvas.draw_str("0", (8.0, 44.0), &font, &paint);
            let img = surface.image_snapshot();
            let mut pix = vec![0u8; 64 * 64 * 4];
            let info = skia_safe::ImageInfo::new(
                (64, 64),
                skia_safe::ColorType::RGBA8888,
                skia_safe::AlphaType::Premul,
                None,
            );
            assert!(img.read_pixels(
                &info,
                &mut pix,
                64 * 4,
                (0, 0),
                skia_safe::image::CachingHint::Allow
            ));
            pix
        };
        let dpi = crate::pixels::PHYS;
        let font = |tf: Typeface| {
            let mut f = Font::from_typeface(tf, SCORE_SIZE * dpi);
            f.set_subpixel(true);
            f.set_hinting(FontHinting::None);
            f.set_edging(Edging::SubpixelAntiAlias);
            f
        };
        let a = raster(font(score_typeface().expect("700 字面")));
        let b = raster(font(
            crate::skia_painter::fonts::typeface(Weight::Title).expect("650 字面"),
        ));
        let diff = a
            .chunks_exact(4)
            .zip(b.chunks_exact(4))
            .filter(|(x, y)| x != y)
            .count();
        assert!(
            diff > 100,
            "700/650 光栅只有 {diff} 个像素不同，700 字体可删除"
        );
    }

    /// 无 GPU 的布局冒烟：CPU 光栅 1:1 跑完整屏，抽样关键色块（设备像素坐标）。
    #[test]
    fn draw_smoke_on_raster_canvas() {
        let mut surface = skia_safe::surfaces::raster_n32_premul((2000, 1250)).expect("CPU 画布");
        {
            let canvas = surface.canvas();
            let mut p = Painter::new(canvas, crate::pixels::PHYS);
            draw(&mut p);
        }
        let img = surface.image_snapshot();
        let (w, h) = (img.width(), img.height());
        assert_eq!((w, h), (2000, 1250));
        let mut pix = vec![0u8; (w * h * 4) as usize];
        let info = skia_safe::ImageInfo::new(
            (w, h),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Premul,
            None,
        );
        assert!(img.read_pixels(
            &info,
            &mut pix,
            (w * 4) as usize,
            (0, 0),
            skia_safe::image::CachingHint::Allow,
        ));
        let at = |x: usize, y: usize| -> [u8; 3] {
            let i = (y * w as usize + x) * 4;
            [pix[i], pix[i + 1], pix[i + 2]]
        };
        // 视频窗底色（面板外）。
        assert_eq!(at(5, 5), [0xff, 0xed, 0xf4], "视频窗底色");
        assert_eq!(at(1990, 1240), [0xff, 0xed, 0xf4], "视频窗底色（右下）");
        // 面板玻璃 / 边框（设备 25..339 / 415..834）。
        assert_eq!(at(200, 520), [109, 100, 107], "玻璃底");
        assert_eq!(at(330, 460), [109, 100, 107], "玻璃底（右侧）");
        assert_eq!(at(25, 600), [135, 122, 131], "面板左边框");
        assert_eq!(at(200, 415), [135, 122, 131], "面板上边框");
        // 18px 圆角把左上角最外一格让给视频窗底色。
        assert_eq!(at(25, 415), [0xff, 0xed, 0xf4], "面板圆角外");
        // 出拳按钮边框（设备 45..319 / 546..620）。
        assert_eq!(at(45, 580), [134, 122, 131], "按钮左边框");
        assert_eq!(at(100, 546), [134, 122, 131], "按钮上边框");
        // 按钮内部仍是玻璃（无填充）。
        assert_eq!(at(150, 600), [109, 100, 107], "按钮内部");
    }
}
