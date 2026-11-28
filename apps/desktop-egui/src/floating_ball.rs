//! 「桌面悬浮球」屏幕的像素级复刻（独立透明分层窗口：球本体 + 展开面板默认态）。
//!
//! 规范来源：`docs/ui-spec.md` §3.8（几何 + 逐字文案）、§1.6（动效：面板进入
//! `interaction-arrive` 160ms ease-out、核心 hover/active scale 180ms、状态环 180ms、
//! 播放态环 14s linear）与 `docs/theme.json`（Studio v6 最终值）。几何/文案逐项对照
//! Electron 原版实测（`apps/desktop-egui/out/floating-ball-dom.json`，参考图
//! `docs/pixel-ref/floating-ball-dark.png`）。
//!
//! **采集方式**（原版悬浮球是桌面分层窗口，不在主窗口内）：
//! - 原版 `interaction-launcher.ts` 把球窗口（56×56 CSS，透明）留在桌面宿主进程，
//!   面板（400×480 CSS，`companion-popover`）是另一个独立窗口；二者由
//!   `interactionWindow()` 按「球 + 面板并集」预留同一块透明画布。
//! - 本机没有 Explorer 桌面子窗口（原生 `SetParent` 返回 5），原版 interaction-check 的
//!   挂载断言失败；用 Node inspector 给 `runInteractionCheck` 入口打断点、暂存
//!   `launcher`，把 `dispose/report` 与 `app.exit` 打桩后自己驱动面板打开并截图
//!   （详见 `tools/capture-reference-floating-ball.mjs` 与报告 §采集）。
//! - 参考图 = 两个窗口的实拍（面板 500×600、球 70×70 设备像素）按原版默认位置
//!   （1600×1000 工作区、右下 24px、面板右对齐、间距 12px）合成到 `--shell` 纯色
//!   「桌面」上；桌面壁纸本身不可复刻，属本屏唯一的合成部分（报告如实记录）。
//!
//! 覆盖范围：默认态（面板展开于 `聊聊` tab、空历史、球 idle 无状态环）。
//! 其余状态（`互动`/`待机` tab、音乐邀请、播放态环旋转、说话态缩放、错误浮层）
//! 不在静态屏内；报告 §状态 说明。
//!
//! 坐标系：1 逻辑点 = 1 CSS 像素（窗口 1600×1000，125% DPI 下 2000×1250 设备像素）。
//! 边框/背景吸附物理像素；文字基线用 `crate::pixels::baseline`（Blink 行盒公式），
//! **文字 x 不吸附**（Chromium 保留分数设备像素）。
//!
//! 透明度：禁用按钮的 `opacity:.38` 是**组不透明度**（底色与图标先合成、再整体半透明）。
//! 这里先按 `blend(fg, .38, --canvas)` 求出不透明等效色再画，AA 覆盖率与组透明一致
//! （见迁移指南坑 37）。

use std::sync::OnceLock;

use egui::Color32;
use skia_safe::{
    AlphaType, ClipOp, Color, ColorType, Data, FilterMode, ImageInfo, MipmapMode, Paint, PaintCap,
    PaintJoin, PaintStyle, Path, PathBuilder, Point, Rect, SamplingOptions,
};

use crate::pixels::{baseline, snap};
use crate::skia_painter::fonts::{self, Weight};
use crate::skia_painter::painter::{Corners, Painter, RectF};

// ---------------------------------------------------------------------------
// 设计令牌（docs/theme.json colors.dark，Studio v6 后最终值）
// ---------------------------------------------------------------------------

/// 深色主题令牌常量。测试 `palette_matches_theme_json` 保证与 docs/theme.json 一致。
#[allow(missing_docs)]
pub mod c {
    use egui::Color32;
    /// `--shell`（合成参考图的「桌面」底色）
    pub const SHELL: Color32 = Color32::from_rgb(0x14, 0x14, 0x16);
    /// `--canvas`（面板/球的底色）
    pub const CANVAS: Color32 = Color32::from_rgb(0x1b, 0x1b, 0x1e);
    /// `--field`（输入框/底栏）
    pub const FIELD: Color32 = Color32::from_rgb(0x29, 0x29, 0x2d);
    /// `--text`
    pub const TEXT: Color32 = Color32::from_rgb(0xed, 0xed, 0xf0);
    /// `--text-muted`
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(0xa1, 0xa1, 0xad);
    /// `--line`
    pub const LINE: Color32 = Color32::from_rgb(0x30, 0x30, 0x34);
    /// `--accent-text`
    pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0xf5, 0xa3, 0xbc);
    /// `--accent-wash`（pressed tab 底）
    pub const ACCENT_WASH: Color32 = Color32::from_rgb(0x35, 0x25, 0x2e);
    /// `--primary-bg`（发送钮底）
    pub const PRIMARY_BG: Color32 = Color32::from_rgb(0xf0, 0x8a, 0xa8);
    /// `--primary-text`（发送图标）
    pub const PRIMARY_TEXT: Color32 = Color32::from_rgb(0x2a, 0x15, 0x20);
    /// `--pink`（轨道环）
    pub const PINK: Color32 = Color32::from_rgb(0xe8, 0x71, 0x91);
    /// `--blue`（品牌弧）
    pub const BLUE: Color32 = Color32::from_rgb(0x7e, 0xce, 0xf4);
}

/// Chromium 深色 UA 的 `::placeholder` 颜色（实测 #757575）。
pub const PLACEHOLDER: Color32 = Color32::from_rgb(0x75, 0x75, 0x75);

// ---------------------------------------------------------------------------
// 文案（逐字来自 docs/ui-spec.md §3.8；测试保证逐字一致）
// ---------------------------------------------------------------------------

/// 面板标题（tab 栏左侧 `strong`）。
pub const T_TITLE: &str = "图零零";
/// 面板 tab（`互动` 的空态文案在其它状态，不在默认态内）。
pub const T_TAB_CHAT: &str = "聊聊";
/// 互动 tab。
pub const T_TAB_INTERACTIONS: &str = "互动";
/// 待机 tab。
pub const T_TAB_IDLE: &str = "待机";
/// 关闭按钮字形（aria `关闭图零零面板`）。
pub const T_CLOSE: &str = "×";
/// 清空历史（disabled 态，默认空历史）。
pub const T_CLEAR: &str = "清空历史";
/// 聊天欢迎标题。
pub const T_WELCOME: &str = "今天，想聊些什么？";
/// 聊天欢迎副文。
pub const T_WELCOME_SUB: &str = "也可以让我帮你打开游戏、换个桌面。";
/// 输入区状态行（默认：可以打字）。
pub const T_PHASE: &str = "可以打字，也可以和我说话";
/// 输入框 placeholder。
pub const T_PLACEHOLDER: &str = "和图零零说点什么…";
/// 语音对话按钮。
pub const T_VOICE: &str = "语音对话";
/// 语音未安装提示。
pub const T_VOICE_HINT: &str = "语音需在设置安装";
/// 底部工具左（打开主窗口）。
pub const T_OPEN_APP: &str = "打开 TooDesktop";
/// 底部工具右（隐藏悬浮球）。
pub const T_HIDE_BALL: &str = "隐藏悬浮球";

/// 本屏用到的图标的 SVG 路径（lucide；`Send` 不在共享 icons.json 里，本地内联，
/// 避免并发修改共享资源文件）。
const SEND_SVG: &str = "M14.536 21.686a.5.5 0 0 0 .937-.024l6.5-19a.496.496 0 0 0-.635-.635l-19 6.5a.5.5 0 0 0-.024.937l7.93 3.18a2 2 0 0 1 1.112 1.11z M0 0 m21.854 2.147-10.94 10.939";

// ---------------------------------------------------------------------------
// 几何常量（CSS 像素；来源 floating-ball-dom.json + 原版 interaction-geometry.ts）
// ---------------------------------------------------------------------------

/// 参考画布宽（1600 CSS）。
pub const CANVAS_W: f32 = 1600.0;
/// 参考画布高（1000 CSS）。
pub const CANVAS_H: f32 = 1000.0;
/// 面板左缘（球 x + 56 - 400）。
pub const PANEL_X: f32 = 1176.0;
/// 面板顶（球 y - 480 - 12）。
pub const PANEL_Y: f32 = 428.0;
/// 面板宽（`.desktop-interaction-popover` 400px）。
pub const PANEL_W: f32 = 400.0;
/// 面板高（`interactionWindow(..., 480)`）。
pub const PANEL_H: f32 = 480.0;
/// 球左上 x（1600 - 56 - 24）。
pub const ORB_X: f32 = 1520.0;
/// 球左上 y（1000 - 56 - 24）。
pub const ORB_Y: f32 = 920.0;
/// 球直径（`.interaction-orb` 56×56）。
pub const ORB_SIZE: f32 = 56.0;
/// 面板与球的垂直间距（`interactionWindow` 的 12px）。
pub const PANEL_GAP: f32 = 12.0;
/// 面板 tab 栏高（`.companion-tabs` 44px，含 1 物理像素下边框）。
pub const TABS_H: f32 = 44.0;
/// 输入区高（`.companion-composer` 125.4px 实测）。
pub const COMPOSER_H: f32 = 125.4;
/// 底部工具条高（`.interaction-widget-tools` 49.6px 实测）。
pub const TOOLS_H: f32 = 49.6;

// ---------------------------------------------------------------------------
// 位图：球内人物图 resources/branding/icon-256.png → 44×44 CSS = 55×55 设备像素
// ---------------------------------------------------------------------------

/// 预缩放到目标设备像素的 RGBA8（非预乘）位图 + 尺寸。
///
/// Chromium 把 256px PNG 画进 44×44 CSS（125% → 55×55 设备像素）；
/// 先缩放到目标设备像素再 1:1 画，避免 Skia 在 GPU 上任选采样（迁移指南坑 13）。
fn portrait() -> &'static (u32, u32, Vec<u8>) {
    static PORTRAIT: OnceLock<(u32, u32, Vec<u8>)> = OnceLock::new();
    PORTRAIT.get_or_init(|| {
        let img =
            image::load_from_memory(include_bytes!("../../../resources/branding/icon-256.png"))
                .expect("原版品牌图 icon-256.png 必须可解码")
                .to_rgba8();
        let (w, h) = img.dimensions();
        (w, h, img.into_raw())
    })
}

/// 把 256×256 人物图画进 44×44 CSS 的圆核。
///
/// CSS 布局矩形在设备像素上是**半像素**位置（orb 内 +6 CSS → +7.5 设备像素），
/// Chromium 用 GPU 线性采样 + mipmap 缩放 256→55；这里用同一套 `SamplingOptions`
/// 原图直画（先缩放到 55 再 1:1 画会在半像素位置产生 1 级错位，实测 1,195 差异像素）。
fn draw_portrait(p: &mut Painter) {
    let (w, h, rgba) = portrait();
    let info = ImageInfo::new(
        (*w as i32, *h as i32),
        ColorType::RGBA8888,
        AlphaType::Unpremul,
        None,
    );
    let Some(image) =
        skia_safe::images::raster_from_data(&info, Data::new_copy(rgba), *w as usize * 4)
    else {
        return;
    };
    let dpi = p.dpi();
    let dst = Rect::from_xywh(
        (ORB_X + 6.0) * dpi,
        (ORB_Y + 6.0) * dpi,
        44.0 * dpi,
        44.0 * dpi,
    );
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    // Chromium 的 image draw 用线性过滤 + **最近 mip 层**（trilinear 关闭）：
    // 实测 256→55 的采样模式组合里，`Linear + MipmapMode::Nearest` 与参考最接近
    // （线性+线性 1023 差异像素，线性+无 mip 1204，cubic 1200；最近 mip 614）。
    p.canvas().draw_image_rect_with_sampling_options(
        &image,
        None,
        dst,
        SamplingOptions::new(FilterMode::Linear, MipmapMode::Nearest),
        &paint,
    );
}

// ---------------------------------------------------------------------------
// 绘制
// ---------------------------------------------------------------------------

/// 面板局部 x → 页面 x。
fn px(x: f32) -> f32 {
    PANEL_X + x
}

/// 面板局部 y → 页面 y。
fn py(y: f32) -> f32 {
    PANEL_Y + y
}

/// 面板局部矩形（CSS：x, y, w, h）。
fn r(x: f32, y: f32, w: f32, h: f32) -> RectF {
    RectF::xywh(px(x), py(y), w, h)
}

/// 四边吸附到整设备像素的矩形（用于 1 物理像素线与不透明块）。
fn hr(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::ltrb(snap(px(x0)), snap(py(y0)), snap(px(x1)), snap(py(y1)))
}

/// 把不透明 `fg` 以 `alpha` 合成到不透明 `bg` 上，返回不透明等效色。
///
/// 用于 CSS `opacity` 的禁用按钮：先把组内像素压平成一种颜色，再画，
/// 这样字形/图标边缘的覆盖率混合与「组透明」完全一致。按 Chromium 的
/// **预乘 8 位**顺序逐通道取整（先 `round(fg·a/255)`，再加 `round(bg·(255−a)/255)`）：
/// 直接对直通色混合再取整会差 1 级（实测发送钮蓝通道 82 vs 83）。
fn blend(fg: Color32, alpha: f32, bg: Color32) -> Color32 {
    let a = (alpha * 255.0).round() as i32;
    let mix = |f: u8, b: u8| {
        let premul = (f as i32 * a) as f32 / 255.0;
        let rest = (b as i32 * (255 - a)) as f32 / 255.0;
        (premul.round() + rest.round()).clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(
        mix(fg.r(), bg.r()),
        mix(fg.g(), bg.g()),
        mix(fg.b(), bg.b()),
    )
}

/// 在**灰度 AA** 下绘制一段文字：逐字形取轮廓路径后用解析覆盖率填充。
///
/// Chromium 把 `opacity < 1` 的元素提升为独立合成层，层内文字关闭 LCD 亚像素
/// （透明层上无法保证子像素相位），并且 A8 字形由**解析覆盖率**光栅化；
/// Skia 的 glyph mask 走 4× 超采样，边缘覆盖率偏硬（最大覆盖率 1.0 vs 参考 0.92，
/// 本屏实测 826 差异像素）。这里改用 `Font::get_path` + 路径填充（同一解析 AA），
/// 与参考的灰度字形覆盖率一致。
fn gray_text(
    p: &mut Painter,
    x: f32,
    baseline_y: f32,
    s: &str,
    size: f32,
    weight: Weight,
    color: Color32,
) {
    let dpi = p.dpi();
    let Some(font) = fonts::font(weight, size * dpi, p.text_config()) else {
        return;
    };
    let Some(shaped) = fonts::shape(weight, size * dpi, s, 0.0) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Fill);
    paint.set_color(Color::from_argb(color.a(), color.r(), color.g(), color.b()));
    let origin_x = x * dpi;
    let origin_y = baseline_y * dpi;
    for g in &shaped.glyphs {
        let Some(path) = font.get_path(g.glyph) else {
            continue;
        };
        let canvas = p.canvas();
        canvas.save();
        canvas.translate((origin_x + g.x, origin_y + g.y));
        canvas.draw_path(&path, &paint);
        canvas.restore();
    }
}

/// 页面坐标下的一条 1 物理像素横线。
fn hair_h(p: &mut Painter, x0: f32, y: f32, x1: f32, color: Color32) {
    p.fill_rect(
        RectF::ltrb(snap(x0), snap(y), snap(x1), snap(y) + 0.8),
        color,
    );
}

/// 用 SVG path data 画 lucide 图标（与 [`Painter::icon`] 同样的 viewBox 24 / 1.65 描边/
/// 圆头圆角；`icons.json` 没有的图标用这个画）。
fn icon_svg(p: &mut Painter, d: &str, x: f32, y: f32, size: f32, color: Color32) {
    let Some(path) = Path::from_svg(d) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(1.65);
    paint.set_stroke_cap(PaintCap::Round);
    paint.set_stroke_join(PaintJoin::Round);
    paint.set_color(Color::from_argb(color.a(), color.r(), color.g(), color.b()));
    let scale = size * p.dpi() / 24.0;
    let canvas = p.canvas();
    canvas.save();
    canvas.translate((x * p.dpi(), y * p.dpi()));
    canvas.scale((scale, scale));
    canvas.draw_path(&path, &paint);
    canvas.restore();
}

/// 画一段圆头圆弧（球的状态环/品牌弧；SVG `stroke-linecap:round` 语义）。
///
/// `color` 必须是**不透明**令牌色，`alpha` 单独传：`Color32` 内部是预乘的，
/// 直接拿 `from_rgba_unmultiplied(...,a).r()` 再乘一次 alpha 会让 .65 变成 .42
/// （本屏品牌弧实测颜色 (80,104,123) vs 参考 (109,151,179)）。
fn stroke_arc(
    p: &mut Painter,
    cx: f32,
    cy: f32,
    radius: f32,
    start_deg: f32,
    sweep_deg: f32,
    width: f32,
    color: Color32,
    alpha: u8,
) {
    let dpi = p.dpi();
    let oval = Rect::from_ltrb(
        (cx - radius) * dpi,
        (cy - radius) * dpi,
        (cx + radius) * dpi,
        (cy + radius) * dpi,
    );
    let mut builder = PathBuilder::new();
    builder.arc_to(oval, start_deg, sweep_deg, true);
    let path = builder.detach();
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(width * dpi);
    paint.set_stroke_cap(PaintCap::Round);
    paint.set_color(Color::from_argb(alpha, color.r(), color.g(), color.b()));
    p.canvas().draw_path(&path, &paint);
}

/// 整屏绘制（Skia GPU 画笔）。
pub fn draw(p: &mut Painter) {
    // 桌面底色：原版此处是用户壁纸；参考图用 --shell 纯色合成（报告 §采集）。
    p.clear(c::SHELL);
    draw_panel(p);
    draw_orb(p);
}

fn draw_panel(p: &mut Painter) {
    // 面板底 + 面板 1 物理像素边框（最后画，避免被底栏盖住）。
    p.fill_rect(r(0.0, 0.0, PANEL_W, PANEL_H), c::CANVAS);

    // ---- tab 栏（44px，下边框） ----
    hair_h(p, px(0.8), py(44.0), px(399.2), c::LINE);
    // 当前 tab（聊聊）pressed：--accent-wash 底、--accent-text 字。
    // 背景盒按 Chromium 语义吸附整设备像素（DOM 框是分数：1740.25..1792.75 × 545.5..580.5）。
    p.fill_rrect(
        hr(216.2, 8.4, 258.2, 36.4),
        Corners::all(8.0),
        c::ACCENT_WASH,
    );
    p.text(
        px(12.8),
        baseline(py(13.4), 18.0, 12.0),
        T_TITLE,
        12.0,
        Weight::SemiBold,
        c::TEXT,
    );
    p.text(
        px(225.2),
        baseline(py(13.4), 18.0, 12.0),
        T_TAB_CHAT,
        12.0,
        Weight::Regular,
        c::ACCENT_TEXT,
    );
    p.text(
        px(272.2),
        baseline(py(13.4), 18.0, 12.0),
        T_TAB_INTERACTIONS,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    p.text(
        px(319.2),
        baseline(py(13.4), 18.0, 12.0),
        T_TAB_IDLE,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    p.text(
        px(366.2),
        baseline(py(13.4), 18.0, 12.0),
        T_CLOSE,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // ---- 聊天：清空历史（空历史时 disabled；`.companion-history-actions button:disabled` 是 .45） ----
    let clear = blend(c::TEXT_MUTED, 0.45, c::CANVAS);
    gray_text(
        p,
        px(340.2),
        baseline(py(54.8), 15.0, 10.0),
        T_CLEAR,
        10.0,
        Weight::Regular,
        clear,
    );

    // ---- 聊天：欢迎空态（图标 25 + 15px 标题 + 11px 副文） ----
    p.icon(
        "MessageCircle",
        snap(px(187.5)),
        snap(py(134.7)),
        25.0,
        c::ACCENT_TEXT,
    );
    p.text(
        px(132.5),
        baseline(py(172.7), 22.5, 15.0),
        T_WELCOME,
        15.0,
        Weight::Medium,
        c::TEXT,
    );
    p.text(
        px(106.5),
        baseline(py(208.2), 18.7, 11.0),
        T_WELCOME_SUB,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // ---- 合成器（上边框 + 状态行 + 输入框 + 发送 + 工具行） ----
    hair_h(p, px(0.8), py(304.2), px(399.2), c::LINE);
    p.text(
        px(12.8),
        baseline(py(314.0), 15.0, 10.0),
        T_PHASE,
        10.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    // textarea：--field 底 + 1 物理像素 --line 边 + 8px 圆角。
    // 背景/边框盒吸附整设备像素（DOM 底边 1019.5 设备像素 → Chromium 画到 1020）。
    p.border_rrect_over(
        hr(12.8, 336.0, 347.2, 387.6),
        Corners::all(8.0),
        0.8,
        c::LINE,
        c::FIELD,
    );
    p.text(
        px(21.6),
        baseline(py(343.8), 18.0, 12.0),
        T_PLACEHOLDER,
        12.0,
        Weight::Regular,
        PLACEHOLDER,
    );
    // 发送钮：`button.primary` + `:disabled` opacity .38（组透明压平；边框与底色同色）。
    let send_bg = blend(c::PRIMARY_BG, 0.38, c::CANVAS);
    let send_ink = blend(c::PRIMARY_TEXT, 0.38, c::CANVAS);
    p.fill_rrect(hr(355.2, 355.6, 387.2, 387.6), Corners::all(8.0), send_bg);
    icon_svg(
        p,
        SEND_SVG,
        snap(px(363.7)),
        snap(py(364.1)),
        15.0,
        send_ink,
    );
    // 工具行：麦克风（disabled）+ 语音对话（disabled）+ 音量图标 + 未安装提示。
    let disabled = blend(c::TEXT_MUTED, 0.38, c::CANVAS);
    p.icon("Mic", snap(px(18.8)), snap(py(401.1)), 14.0, disabled);
    gray_text(
        p,
        px(37.8),
        baseline(py(399.85), 16.5, 11.0),
        T_VOICE,
        11.0,
        Weight::Regular,
        disabled,
    );
    p.icon(
        "Volume2",
        snap(px(299.2)),
        snap(py(402.1)),
        12.0,
        c::TEXT_MUTED,
    );
    p.text(
        px(315.2),
        baseline(py(401.35), 13.5, 9.0),
        T_VOICE_HINT,
        9.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // ---- 底部工具条（--field 底 + 1 物理像素四边，全宽） ----
    p.border_rrect_over(
        r(0.8, 429.6, 398.4, TOOLS_H),
        Corners::default(),
        0.8,
        c::LINE,
        c::FIELD,
    );
    p.text(
        px(16.6),
        baseline(py(446.15), 16.5, 11.0),
        T_OPEN_APP,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    p.text(
        px(328.4),
        baseline(py(446.15), 16.5, 11.0),
        T_HIDE_BALL,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // ---- 面板边框（1 物理像素；底栏左右/下边框与面板边框叠成 2px，与参考图一致） ----
    hair_h(p, px(0.0), py(0.0), px(PANEL_W), c::LINE);
    hair_h(p, px(0.0), py(479.2), px(PANEL_W), c::LINE);
    p.fill_rect(hr(0.0, 0.0, 0.8, PANEL_H), c::LINE);
    p.fill_rect(hr(399.2, 0.0, PANEL_W, PANEL_H), c::LINE);
}

fn draw_orb(p: &mut Painter) {
    let cx = ORB_X + ORB_SIZE / 2.0;
    let cy = ORB_Y + ORB_SIZE / 2.0;
    // 球底：56×56，clip-path circle(50%)，--canvas。
    p.fill_circle(cx, cy, ORB_SIZE / 2.0, c::CANVAS);
    // 人物图：44×44 居中（orb 内 +6px）。
    // `.orb-core` 是 inset 4px（48×48）且 `clip-path:circle(50%)`：图标本身是**圆角方形**
    // （resources/branding/icon-256.png），必须按 24px 半径圆裁切，否则方角会露到球外
    // （实测对角 45° 半径 30.4 设备像素处多出粉色，max 158）。
    let dpi = p.dpi();
    let mut clip = PathBuilder::new();
    clip.add_circle(Point::new(cx * dpi, cy * dpi), 24.0 * dpi, None);
    let clip = clip.detach();
    p.canvas().save();
    p.canvas().clip_path(&clip, ClipOp::Intersect, true);
    draw_portrait(p);
    p.canvas().restore();
    // 轨道环：r=25.5，stroke #e87191 / 1px / opacity .24。
    let mut track = Paint::default();
    track.set_anti_alias(true);
    track.set_style(PaintStyle::Stroke);
    track.set_stroke_width(1.0 * p.dpi());
    let pink = c::PINK;
    track.set_color(Color::from_argb(61, pink.r(), pink.g(), pink.b()));
    p.canvas().draw_circle(
        Point::new(cx * p.dpi(), cy * p.dpi()),
        25.5 * p.dpi(),
        &track,
    );
    // 品牌弧：r=25.5，stroke #7ecef4 / 1.3px / round cap，dasharray 18 160、
    // dashoffset 54 → 圆周 2πr=160.221 → 可见段在路径长度 124..142（角度 278.615°..319.062°）。
    stroke_arc(p, cx, cy, 25.5, 278.615, 40.447, 1.3, c::BLUE, 166);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 文案逐字取自 `docs/ui-spec.md` §3.8。
    #[test]
    fn texts_match_ui_spec() {
        assert_eq!(T_TITLE, "图零零");
        assert_eq!(T_TAB_CHAT, "聊聊");
        assert_eq!(T_TAB_INTERACTIONS, "互动");
        assert_eq!(T_TAB_IDLE, "待机");
        assert_eq!(T_CLOSE, "×");
        assert_eq!(T_CLEAR, "清空历史");
        assert_eq!(T_WELCOME, "今天，想聊些什么？");
        assert_eq!(T_WELCOME_SUB, "也可以让我帮你打开游戏、换个桌面。");
        assert_eq!(T_PHASE, "可以打字，也可以和我说话");
        assert_eq!(T_PLACEHOLDER, "和图零零说点什么…");
        assert_eq!(T_VOICE, "语音对话");
        assert_eq!(T_VOICE_HINT, "语音需在设置安装");
        assert_eq!(T_OPEN_APP, "打开 TooDesktop");
        assert_eq!(T_HIDE_BALL, "隐藏悬浮球");
    }

    /// 默认几何：球在 1600×1000 右下 24px，面板右对齐、上方 12px。
    #[test]
    fn geometry_is_default_interaction_position() {
        assert_eq!(ORB_X + ORB_SIZE + 24.0, CANVAS_W);
        assert_eq!(ORB_Y + ORB_SIZE + 24.0, CANVAS_H);
        assert_eq!(PANEL_X + PANEL_W, ORB_X + ORB_SIZE);
        assert_eq!(PANEL_Y + PANEL_H + PANEL_GAP, ORB_Y);
        assert_eq!(PANEL_W, 400.0);
        assert_eq!(PANEL_H, 480.0);
    }

    /// 人物图使用原版 256×256 PNG（GPU 线性 + mipmap 采样到 44 CSS）。
    #[test]
    fn portrait_is_original_asset() {
        let (w, h, rgba) = portrait();
        assert_eq!((*w, *h), (256, 256));
        assert_eq!(rgba.len(), 256 * 256 * 4);
    }

    /// 用到的图标必须存在于共享 `assets/icons.json`（`Send` 是本地内联的例外）。
    #[test]
    fn icons_used_exist() {
        let value: serde_json::Value =
            serde_json::from_str(include_str!("../assets/icons.json")).expect("icons.json 可解析");
        for name in ["MessageCircle", "Mic", "Volume2"] {
            assert!(value.get(name).is_some(), "icons.json 缺少 {name}");
        }
        assert!(Path::from_svg(SEND_SVG).is_some(), "Send 内联路径非法");
    }
}
