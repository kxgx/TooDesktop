//! 「音乐模式」屏的像素级复刻（`MusicPanel` 默认态：无外部音频时打开的控制弹窗）。
//!
//! 规范来源：`docs/ui-spec.md` §3.10（音乐模式：几何 + 逐字文案）与 §1.6 C6（音乐邀请
//! 0.24s ease-out 动效）；令牌取 `docs/theme.json colors.dark`（含 `modalBackdrop`）与
//! `apps/desktop/renderer/src/{music-mode.css,experience.css,style.css,studio.css}` 的级联
//! 终值。几何/文案逐项对照 Electron 原版 125% 实拍
//! `docs/pixel-ref/music-mode-dark.png`（2000×1250 设备像素）与
//! `apps/desktop-egui/out/music-dom.json`（弹窗 20 元素 / 11 文本节点 / 4 图标）。
//!
//! # 屏幕构成
//!
//! 原版音乐模式不是一个独立路由，而是「角色主页」上的 `<dialog class="studio-modal
//! music-panel">`（入口 = 底部播放条「音乐模式」按钮，`desktop-player.tsx`）。因此本屏：
//!
//! 1. 复用 [`crate::wardrobe::draw_without_tour`] 画角色主页底图（弹窗打开时顶栏导览
//!    问号被隐藏，见该函数文档）；
//! 2. 叠加 `dialog::backdrop { background: rgba(0,0,0,.58) }`（`--modal-backdrop`）；
//! 3. 画 520×319.7 的弹窗（标题栏 70 + 控制区 174.3 + 偏好区 73.8，边框 0.8 CSS =
//!    1 设备像素）。
//!
//! 画笔：Skia GPU（Ganesh/GL），与其它迁移屏同一 [`Painter`]；egui 只负责窗口/布局/
//! `PaintCallback` 挂载（`skia_painter::live`）。
//!
//! 坐标系：**1 逻辑点 = 1 CSS 像素**（窗口 1600×1000，125% DPI → 2000×1250 设备像素）。
//!
//! # 默认态（采集时如实记录）
//!
//! 参考环境没有系统音频：`MusicMode.monitor = 'starting'`（核心 `music-mode.ts` 的
//! `listen()` 一直等待原生 WASAPI），所以弹窗**不显示**「暂时无法读取系统声音…」提示；
//! `assignments=[]`、`available=false`、`outfitId=null` → 副题「每套装扮都有自己的打碟视频」、
//! 主按钮禁用（`opacity:.38`）、说明「先在衣橱里将装扮设为桌面。目前已提供：暂无」。
//! 邀请卡（C6 `music-prompt` 0.24s ease-out）只在检测到持续外部音频时出现，本屏默认态
//! 不包含它；动效说明见报告 §「动效」。
//!
//! # 非矢量图元
//!
//! 弹窗内全部是 Skia 矢量 + 文字/图标：标题栏（eyebrow + h2 + 关闭 X）、`Disc3` 图标、
//! 17px 标题、12px 副题、禁用主按钮（Play + 文案，整层 `opacity:.38`）、文字按钮
//! （Settings2 + 文案）、说明行、分隔线、偏好行与 14×14 复选框（粉圆 + TooDesktopSans
//! 800 实例的 `✓` 字形）。**没有从参考图拷贝任何像素。**

use egui::Color32;

use crate::pixels::{snap, HAIR};
use crate::skia_painter::fonts::Weight;
use crate::skia_painter::painter::{Corners, Painter, RectF};

// ---------------------------------------------------------------------------
// 设计令牌（docs/theme.json colors.dark；测试保证一致）
// ---------------------------------------------------------------------------

/// 深色主题令牌。测试 `palette_matches_theme_json` 保证与 docs/theme.json 一致。
#[allow(missing_docs)]
pub mod c {
    use egui::Color32;
    /// `--panel`（弹窗底/按钮文字底）
    pub const PANEL: Color32 = Color32::from_rgb(0x24, 0x24, 0x27);
    /// `--line`（标题栏底边/偏好区上边）
    pub const LINE: Color32 = Color32::from_rgb(0x30, 0x30, 0x34);
    /// `--line-strong`（弹窗外框）
    pub const LINE_STRONG: Color32 = Color32::from_rgb(0x41, 0x41, 0x49);
    /// `--text`
    pub const TEXT: Color32 = Color32::from_rgb(0xed, 0xed, 0xf0);
    /// `--text-secondary`
    pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xc4, 0xc4, 0xce);
    /// `--text-muted`
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(0xa1, 0xa1, 0xad);
    /// `--pink`（Disc3 图标 / 复选框）
    pub const PINK: Color32 = Color32::from_rgb(0xe8, 0x71, 0x91);
    /// `--primary-bg`（主按钮底/边）
    pub const PRIMARY_BG: Color32 = Color32::from_rgb(0xf0, 0x8a, 0xa8);
    /// `--primary-text`（主按钮文字/图标）
    pub const PRIMARY_TEXT: Color32 = Color32::from_rgb(0x2a, 0x15, 0x20);
    /// `--accent-ink`（复选框 ✓）
    pub const ACCENT_INK: Color32 = Color32::from_rgb(0x26, 0x16, 0x1e);
}

// ---------------------------------------------------------------------------
// 逐字文案（docs/ui-spec.md §3.10；测试保证逐字）
// ---------------------------------------------------------------------------

/// 标题栏 eyebrow。
pub const T_EYEBROW: &str = "TooDesktop";
/// 弹窗标题（`<h2>`）。
pub const T_DIALOG_TITLE: &str = "音乐模式";
/// 控制区标题。
pub const T_CONTROLS_TITLE: &str = "音乐模式";
/// 控制区副题（未就绪分支）。
pub const T_CONTROLS_NOTE: &str = "每套装扮都有自己的打碟视频";
/// 主按钮（未开启，禁用）。
pub const T_ENTER: &str = "进入音乐模式";
/// 文字按钮。
pub const T_MANAGE: &str = "视频与提醒";
/// 说明行：原版是同一 `<p>` 内的三个文本节点（DOM `Range` x 562.8 / 718.8 / 790.8）。
pub const T_NOTE: &[&str] = &["先在衣橱里将装扮设为桌面。", "目前已提供：", "暂无"];
/// 偏好项标题。
pub const T_PREFERENCE: &str = "播放音乐时提醒我";
/// 偏好项说明。
pub const T_PREFERENCE_NOTE: &str = "只读取系统播放的声音，不使用麦克风，不保存音频。";
/// checkbox 对勾（`content:"✓"`，font-weight 800）。
pub const T_CHECK: &str = "✓";

/// 本屏用到的 lucide 图标（`assets/icons.json`）。
pub const ICONS_USED: &[&str] = &["Disc3", "Play", "Settings2", "X"];

// ---------------------------------------------------------------------------
// 几何（CSS 像素；设备像素 = ×1.25）
// ---------------------------------------------------------------------------

/// 画布宽（CSS）。
pub const W: f32 = 1600.0;
/// 画布高（CSS）。
pub const H: f32 = 1000.0;

/// 弹窗 border-box（DOM `(540,340.15)-(1060,659.85)`；Chromium 把 border box 吸附为设备
/// `[675,425)-(1325,825)`，即 CSS 540..1060 / 340..660；外框 1 设备像素）。
pub const DIALOG: (f32, f32, f32, f32) = (540.0, 340.0, 1060.0, 660.0);
/// 弹窗内容区左右边界（540+0.8 .. 1060−0.8）。
pub const CONTENT_X: (f32, f32) = (540.8, 1059.2);
/// 标题栏底边所在的设备行（DOM 340.95+70=410.95 → 吸附设备行 513）。
pub const HEADER_BORDER_Y: f32 = 410.4;
/// 偏好区上边框所在的设备行（DOM 585.25 → 吸附设备行 732）。
pub const PREFERENCE_BORDER_Y: f32 = 585.6;

// ---------------------------------------------------------------------------
// 绘制助手
// ---------------------------------------------------------------------------

/// 吸附后的逻辑矩形（CSS 值进；Skia 侧再 × DPI 得到设备像素）。
fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::from_egui(crate::pixels::rect_px(x0, y0, x1, y1))
}

/// 不吸附的矩形（Chromium 对分数布局坐标的图元，如文本/圆形复选框）。
fn raw(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::ltrb(x0, y0, x1, y1)
}

/// 1 物理像素横线（`x0..x1` CSS，y 为线所在的 CSS 位置，画到 y+HAIR）。
fn hair_h(p: &mut Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    p.fill_rect(rect(x0, y, x1, y + HAIR), color);
}

/// lucide 图标：Chromium 对 SVG 的 paint offset 做整设备像素吸附。
fn ic(p: &mut Painter, name: &str, x: f32, y: f32, size: f32, color: Color32) {
    p.icon(name, snap(x), snap(y), size, color);
}

/// 文本基线（设备像素）：`Range.getClientRects()` 行盒顶吸附到整设备像素 + 字体
/// `usWinAscent`（1.16em），与 `wardrobe`/`wizard` 等屏同一公式（实测逐像素 0）。
fn text_base(top: f32, size: f32) -> f32 {
    let asc_dev = (1.16 * size * 1.25).round();
    ((top * 1.25).round() + asc_dev) / 1.25
}

/// 绘制一段文本：`x` 为 DOM 行盒 x，`top` 为 `Range.getClientRects()` 行盒顶。
fn txt(p: &mut Painter, x: f32, top: f32, s: &str, size: f32, weight: Weight, color: Color32) {
    p.text(x, text_base(top, size), s, size, weight, color);
}

/// 带字距的文本（CSS `letter-spacing`）。
fn txt_spaced(
    p: &mut Painter,
    x: f32,
    top: f32,
    s: &str,
    size: f32,
    weight: Weight,
    color: Color32,
    spacing: f32,
) {
    p.text_spaced(x, text_base(top, size), s, size, weight, color, spacing);
}

// ---------------------------------------------------------------------------
// 屏幕绘制
// ---------------------------------------------------------------------------

/// 渲染「音乐模式」整屏（角色主页底图 + 58% 压暗 + 音乐模式弹窗默认态）。
///
/// 由 `skia_painter::live::SkiaHost` 在 eframe 的 `PaintCallback` 里调用；
/// 离屏验收入口是 `too-desktop-egui --skia-screen out/music-mode.png --screen music-mode`。
pub fn draw(p: &mut Painter) {
    // 1) 角色主页（弹窗打开态：顶栏导览问号隐藏、工具组分隔线右移 32px）
    crate::wardrobe::draw_without_tour(p);

    // 2) `<dialog>::backdrop`：rgba(0,0,0,.58)。8-bit alpha = round(.58×255) = 148；
    //    Chromium 的整屏压暗实测为 round(base × (255−148)/255)（见报告 §5）。
    p.fill_rect(
        raw(0.0, 0.0, W, H),
        Color32::from_rgba_unmultiplied(0, 0, 0, 148),
    );

    // 3) 弹窗
    draw_dialog(p);
}

/// 弹窗：外框 + 内容区（标题栏 / 控制区 / 偏好区）。
fn draw_dialog(p: &mut Painter) {
    let (x0, y0, x1, y1) = DIALOG;
    // 外框（0.8 CSS = 1 设备像素）+ 不透明底色：先填边框色，再填内矩形（Chromium 两次覆盖）。
    p.border_rrect_over(
        rect(x0, y0, x1, y1),
        Corners::default(),
        HAIR,
        c::LINE_STRONG,
        c::PANEL,
    );

    draw_header(p);
    draw_controls(p);
    draw_preference(p);
}

/// 标题栏：eyebrow + h2 + 关闭 X；底边 1 设备像素 `--line`。
fn draw_header(p: &mut Painter) {
    // eyebrow `TooDesktop`：11px/400，letter-spacing .06em。注意 **0.06em×11px 的 CSS
    // 计算值是 0.66px，但 Blink 实际用的是 0.65px**（LayoutUnit/浮点取整）；用 0.66
    // 会让 "t"/"o" 两个字形落进相邻的 1/64 相位桶（100 差异像素），0.65 逐像素 0。
    txt_spaced(
        p,
        564.8,
        354.7,
        T_EYEBROW,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
        0.65,
    );
    // h2 `音乐模式`：16px/500，letter-spacing .02em=0.32px
    txt_spaced(
        p,
        564.8,
        374.8,
        T_DIALOG_TITLE,
        16.0,
        Weight::Medium,
        c::TEXT,
        0.32,
    );
    // 关闭按钮（32×32，icon-button；X 17px，DOM 矩形 (1010.7,367.05)）
    ic(p, "X", 1010.7, 367.05, 17.0, c::TEXT);
    // 标题栏底边（设备行 513）
    hair_h(p, CONTENT_X.0, CONTENT_X.1, HEADER_BORDER_Y, c::LINE);
}

/// 控制区：Disc3 + 17px 标题 + 12px 副题 / 按钮行 / 说明行。
fn draw_controls(p: &mut Painter) {
    // Disc3（24px，--pink，DOM 矩形 (562.8,444.4)）
    ic(p, "Disc3", 562.8, 444.4, 24.0, c::PINK);
    // 标题 17px/600 与副题 12px/400（行盒顶 430.95 / 463.05）
    txt(
        p,
        599.8,
        430.95,
        T_CONTROLS_TITLE,
        17.0,
        Weight::SemiBold,
        c::TEXT,
    );
    txt(
        p,
        599.8,
        463.05,
        T_CONTROLS_NOTE,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    draw_disabled_primary(p);

    // 文字按钮「视频与提醒」：Settings2 14px + 12px/400 文案；背景/边框透明。
    ic(p, "Settings2", 707.2, 508.85, 14.0, c::TEXT_SECONDARY);
    txt(
        p,
        727.2,
        506.85,
        T_MANAGE,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );

    // 说明行：三个文本节点按 DOM 各自的 x 绘制（原版是同一 `<p>` 的连续文本）。
    for (x, s) in [(562.8, T_NOTE[0]), (718.8, T_NOTE[1]), (790.8, T_NOTE[2])] {
        txt(p, x, 546.45, s, 12.0, Weight::Regular, c::TEXT_MUTED);
    }
}

/// 禁用的主按钮（`button.primary:disabled`，整层 `opacity:.38`）。
///
/// Chromium 把 0.38 作为**整层合成**（不是逐图元 alpha）：0.38×255 = 96.9，Skia 的
/// `save_layer_alpha` 用 8-bit 混合（向下取整）；实测 alpha=97 时与 Chromium 的
/// round(0.38 合成) 逐像素一致（113/74/88），alpha=96 会整体暗 1 级。用一层
/// 把「粉底 + Play + 文案」先画进层再整体压暗（与 `wardrobe` 的「设为桌面」同一做法）。
fn draw_disabled_primary(p: &mut Painter) {
    let layer = skia_safe::Rect::from_ltrb(704.0, 625.0, 851.0, 665.0);
    p.canvas().save_layer_alpha(layer, 97);
    // 绘制盒 = 吸附后的 border-box（CSS 563.2,500.0 - 680.8,532.0），8px 圆角（实测 8.0
    // 逐像素最优；6.4–8.8 扫描只有 8.0 能让四角只剩 m152/m153 的圆弧 AA）。
    p.fill_rrect(
        raw(563.2, 500.0, 680.8, 532.0),
        Corners::all(8.0),
        c::PRIMARY_BG,
    );
    // Play 14px（DOM 矩形 575.6,508.85）+ 12px/500 文案（DOM 行盒 x 595.6 / 顶 506.85）。
    ic(p, "Play", 575.6, 508.85, 14.0, c::PRIMARY_TEXT);
    txt(
        p,
        595.6,
        506.85,
        T_ENTER,
        12.0,
        Weight::Medium,
        c::PRIMARY_TEXT,
    );
    p.canvas().restore();
}

/// 偏好区：上边框 1 设备像素 + 13px 文案 + 11px 说明 + 14×14 复选框。
fn draw_preference(p: &mut Painter) {
    hair_h(p, CONTENT_X.0, CONTENT_X.1, PREFERENCE_BORDER_Y, c::LINE);
    // 「播放音乐时提醒我」（13px/400，DOM 行盒 x 562.8 / 顶 602.05）
    txt(
        p,
        562.8,
        602.05,
        T_PREFERENCE,
        13.0,
        Weight::Regular,
        c::TEXT,
    );
    // 只读取系统播放的声音…（11px/400，DOM 行盒 x 562.8 / 顶 626.55）
    txt(
        p,
        562.8,
        626.55,
        T_PREFERENCE_NOTE,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    // 复选框（input[type=checkbox] 14×14；border-radius 8px 被 CSS 夹到 7px → 圆）。
    // 选中态 --pink 底 + --pink 边。Chromium 把边框盒吸附为设备 [1279,769] 18×18，
    // 圆角半径按设备 9px 画（不是 DOM 的 8.75）→ 圆心设备 (1288,778) / r=9，
    // 即 CSS 圆心 (1030.4,622.4) / r=7.2（半径吸附差 1 级覆盖率会多 27 像素差）。
    p.fill_circle(1030.4, 622.4, 7.2, c::PINK);
    draw_check(p);
}

/// 复选框的 `✓`：`content:"✓"; font-size:13px; font-weight:800; line-height:1`。
///
/// 实测（CDP `CSS.getPlatformFontsForNode`）：Chromium 用的**不是** Segoe UI Symbol，
/// 而是 `TooDesktop Sans` 自己的 U+2713 字形（postScriptName `Noto-Sans-SC-Bold`，
/// 变量字体 800 实例）；`::after` 的宽度 9.55px 与 800 实例的 advance 734/1000×13=9.54
/// 完全一致。因此这里直接嵌入单字形 800 实例（`assets/fonts/music-check800.ttf`），
/// 用与 Chromium 相同的 `subpixel + LCD` 光栅参数画这一个字形。其它屏的勾选符号
/// 走 `fonts::Weight::Check800`（运行时读取系统 Segoe UI Symbol，缺失回退开源 800 实例）。
fn draw_check(p: &mut Painter) {
    let Some(font) = check_font() else { return };
    let mut paint = skia_safe::Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_safe::Color::from_argb(
        255,
        c::ACCENT_INK.r(),
        c::ACCENT_INK.g(),
        c::ACCENT_INK.b(),
    ));
    // ::after 的 grid 项：left = 1024.0+(12.4−9.55)/2 = 1025.425，top = 616.35+(12.4−13)/2
    // = 616.05；行盒 13px、字体 content 高 1.448em（usWinAscent 1160 + usWinDescent 288）
    // → 基线 = 616.05 + (13−18.824)/2 + 15.08 = 628.218（参考图墨迹 bbox/质心逐像素一致）。
    p.canvas().draw_str(
        T_CHECK,
        (1025.425 * p.dpi(), 628.218 * p.dpi()),
        &font,
        &paint,
    );
}

/// checkbox 对勾专用字体（`TooDesktopSans` 800 实例，`font-synthesis:none` 不合成）。
///
/// 资产 `assets/fonts/music-check800.ttf` 由 800 字重单字形实例
/// （`TooDesktopSans-check800.woff2`，只含 U+2713）离线解码为 TTF 后入库：该 woff2
/// 子集在本工程 `woff2-patched 0.4` + `FontMgr` 路径上无法建立 Typeface（实测
/// `check_font()` 返回 None），离线解码可绕开。音乐模式的 ✓ 实测来自这份 800 实例
/// （与其它屏使用的 Segoe UI Symbol 不同源），所以本屏保留独立资产。
fn check_font() -> Option<skia_safe::Font> {
    static FACE: std::sync::OnceLock<Option<skia_safe::Typeface>> = std::sync::OnceLock::new();
    let face = FACE
        .get_or_init(|| {
            let bytes = include_bytes!("../assets/fonts/music-check800.ttf");
            skia_safe::FontMgr::new().new_from_data(skia_safe::Data::new_copy(&bytes[..]), None)
        })
        .clone()?;
    let mut font = skia_safe::Font::from_typeface(face, 13.0 * 1.25);
    font.set_subpixel(true);
    font.set_hinting(skia_safe::FontHinting::None);
    font.set_edging(skia_safe::font::Edging::SubpixelAntiAlias);
    font.set_linear_metrics(false);
    font.set_embedded_bitmaps(true);
    Some(font)
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// 令牌与 docs/theme.json（colors.dark）一致（R1：取级联终值）。
    #[test]
    fn palette_matches_theme_json() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/theme.json");
        let raw = std::fs::read_to_string(path).expect("读取 docs/theme.json");
        let v: serde_json::Value = serde_json::from_str(&raw).expect("theme.json 可解析");
        let dark = &v["colors"]["dark"];
        let expect = |key: &str| -> Color32 {
            let s = dark[key].as_str().unwrap_or("");
            crate::theme::parse_hex_color(s)
                .unwrap_or_default()
                .to_egui()
        };
        for (key, got) in [
            ("panel", c::PANEL),
            ("line", c::LINE),
            ("lineStrong", c::LINE_STRONG),
            ("text", c::TEXT),
            ("textSecondary", c::TEXT_SECONDARY),
            ("textMuted", c::TEXT_MUTED),
            ("pink", c::PINK),
            ("primaryBg", c::PRIMARY_BG),
            ("primaryText", c::PRIMARY_TEXT),
            ("accentInk", c::ACCENT_INK),
        ] {
            assert_eq!(
                got,
                expect(key),
                "令牌 {key} 与 docs/theme.json 不一致（R1）"
            );
        }
        assert_eq!(
            dark["modalBackdrop"].as_str(),
            Some("rgba(0,0,0,.58)"),
            "--modal-backdrop 必须仍是 58% 黑（C6 邀请卡同令牌）"
        );
    }

    /// 文案逐字来自 docs/ui-spec.md §3.10。
    #[test]
    fn text_is_verbatim_from_spec() {
        assert_eq!(T_EYEBROW, "TooDesktop");
        assert_eq!(T_DIALOG_TITLE, "音乐模式");
        assert_eq!(T_CONTROLS_TITLE, "音乐模式");
        assert_eq!(T_CONTROLS_NOTE, "每套装扮都有自己的打碟视频");
        assert_eq!(T_ENTER, "进入音乐模式");
        assert_eq!(T_MANAGE, "视频与提醒");
        assert_eq!(
            T_NOTE.concat(),
            "先在衣橱里将装扮设为桌面。目前已提供：暂无"
        );
        assert_eq!(T_PREFERENCE, "播放音乐时提醒我");
        assert_eq!(
            T_PREFERENCE_NOTE,
            "只读取系统播放的声音，不使用麦克风，不保存音频。"
        );
        assert_eq!(T_CHECK, "✓");
    }

    /// 图标齐备且可被 Skia 解析。
    #[test]
    fn icons_present_and_parse() {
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

    /// 对勾字体（`music-check800.ttf`）可建立 Typeface 并含 U+2713 字形。
    #[test]
    fn check_font_is_available() {
        let font = check_font().expect("music-check800.ttf 必须可建立 Typeface");
        assert_eq!(font.size(), 13.0 * 1.25);
        let glyph = font.unichar_to_glyph('✓' as i32);
        assert_ne!(glyph, 0, "check800 字体必须含 U+2713 字形");
    }

    /// 无 GPU 的冒烟：CPU 光栅画布 1:1 跑完整屏，检查弹窗/压暗的关键纯色区域。
    #[test]
    fn draw_smoke_on_raster_canvas() {
        let mut surface = skia_safe::surfaces::raster_n32_premul((2000, 1250)).expect("CPU 画布");
        {
            let canvas = surface.canvas();
            let mut p = Painter::new(canvas, 1.25);
            draw(&mut p);
        }
        let img = surface.image_snapshot();
        let (w, h) = (img.width(), img.height());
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
        // 压暗后的顶栏：round(0x14 × 107/255) = 8
        assert_eq!(at(5, 5), [8, 8, 9], "压暗后的顶栏 SHELL");
        // 弹窗内底色 --panel（无压暗）
        assert_eq!(at(700, 500), [0x24, 0x24, 0x27], "弹窗 PANEL");
        // 弹窗外框 1 设备像素 --line-strong
        assert_eq!(at(675, 600), [0x41, 0x41, 0x49], "弹窗外框 LINE_STRONG");
        // 复选框粉色圆盘（避开对勾墨迹：圆心附近是 ✓）
        assert_eq!(at(1280, 778), [0xe8, 0x71, 0x91], "复选框 PINK");
    }
}
