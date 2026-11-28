//! 「配置向导」首屏（首次启动向导第一步「运行方式」）的像素级复刻
//! （`SetupWizard` + `setup-wizard.css`）。
//!
//! 规范来源：`docs/ui-spec.md` §3.7（几何 + 逐字文案）与 `docs/theme.json`
//! （Studio v6 最终值，见风险点 R1）；几何/文案逐项对照 Electron 原版实测
//! （`apps/desktop-egui/out/wizard-dom.json`，参考图 `docs/pixel-ref/wizard-dark.png`）。
//! 验收数字与残差构成见 `docs/pixel-ref/wizard-report.md`
//! （离屏/窗口两通道容差 0：2,603 / 2,500,000 = 0.1041%，基线 0.52%）。
//!
//! **触发条件**（原版 `app.tsx`）：`tuling` 状态里 `settings.setupDone === false` 时，
//! 主窗口整窗渲染 `SetupWizard`（不套 `.app-shell`）。全新空 `TOO_DATA_DIR`（或
//! `settings.json` 显式 `setupDone:false`）即可复现；首启后向导只在
//! 「设置 → 运行方式 → 重新运行配置向导」（`save({setupDone:false})`）时再次出现。
//!
//! **覆盖范围**：首屏（欢迎页 / 第 1 步「运行方式」）逐像素复刻。其余 4 步
//! （模型与服务 / 音频设备 / 你的角色 / 完成）的页面内容依赖本地模型清单、
//! 音频设备枚举、角色库与设置摘要（异步/环境相关），本轮不在静态屏范围内；
//! 顶栏步骤条与底栏（跳过 / 下一步）在各步之间共用，已完整复刻。
//! 步骤清单（逐字）：`运行方式`、`模型与服务`、`音频设备`、`你的角色`、`完成`。
//!
//! 坐标系：1 逻辑点 = 1 CSS 像素（窗口 1600×1000 点，125% DPI 下 2000×1250 设备像素）。
//! 边框/背景矩形吸附物理像素（Chromium 的 pixel snapping）；文字基线用
//! `crate::pixels::baseline`（Blink 行盒公式），**文字 x 不吸附**。
//!
//! 字标例外：`.setup-head .wordmark` 的字体族是静态 **"Segoe UI"**、weight 650，
//! Chromium 实测选中 `SegoeUI-Bold`（不是设置屏字标用的 Segoe UI Variable Display 600），
//! 因此用 `fonts::Weight::WordmarkBold`——运行时从系统字体读取 `segoeuib.ttf`，
//! 系统缺失时回退仓库内的开源 650 字重实例。

use std::sync::OnceLock;

use egui::Color32;
use skia_safe::{Color, Paint, PaintStyle, PathBuilder, PathDirection, PathFillType, Rect};

use crate::pixels::{baseline, rect_px, snap, HAIR};
use crate::skia_painter::fonts::Weight;
use crate::skia_painter::painter::{Corners, Painter, RectF};

// ---------------------------------------------------------------------------
// 设计令牌（docs/theme.json colors.dark，Studio v6 后最终值）
// ---------------------------------------------------------------------------

/// 深色主题令牌常量。测试 `palette_matches_theme_json` 保证与 docs/theme.json 一致。
#[allow(missing_docs)]
pub mod c {
    use egui::Color32;
    /// `--shell`
    pub const SHELL: Color32 = Color32::from_rgb(0x14, 0x14, 0x16);
    /// `--canvas`
    pub const CANVAS: Color32 = Color32::from_rgb(0x1b, 0x1b, 0x1e);
    /// `--panel`
    pub const PANEL: Color32 = Color32::from_rgb(0x24, 0x24, 0x27);
    /// `--text`
    pub const TEXT: Color32 = Color32::from_rgb(0xed, 0xed, 0xf0);
    /// `--text-muted`
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(0xa1, 0xa1, 0xad);
    /// `--line`
    pub const LINE: Color32 = Color32::from_rgb(0x30, 0x30, 0x34);
    /// `--line-strong`
    pub const LINE_STRONG: Color32 = Color32::from_rgb(0x41, 0x41, 0x49);
    /// `--accent-line`
    pub const ACCENT_LINE: Color32 = Color32::from_rgb(0xa1, 0x63, 0x79);
    /// `--accent-wash`
    pub const ACCENT_WASH: Color32 = Color32::from_rgb(0x35, 0x25, 0x2e);
    /// `--accent-text`
    pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0xf5, 0xa3, 0xbc);
    /// `--primary-bg`（主按钮底色；`button.primary` 的最终值，**不是** `--pink`）
    pub const PRIMARY_BG: Color32 = Color32::from_rgb(0xf0, 0x8a, 0xa8);
    /// `--primary-text`
    pub const PRIMARY_TEXT: Color32 = Color32::from_rgb(0x2a, 0x15, 0x20);
}

// ---------------------------------------------------------------------------
// 文案（逐字来自 docs/ui-spec.md §3.7；测试保证逐字一致）
// ---------------------------------------------------------------------------

/// 顶栏字标。
pub const T_WORDMARK: &str = "TooDesktop";

/// 步骤条（5 步，原版 `steps[].name`）。
pub const STEPS: &[&str] = &["运行方式", "模型与服务", "音频设备", "你的角色", "完成"];

/// 首屏标题（`way.title`）。
pub const T_H1: &str = "欢迎使用 TooDesktop";
/// 首屏说明（`way.lead`）。
pub const T_LEAD: &str = "选择角色的运行方式，之后可在“设置 → 运行方式”中更改。";

/// 运行方式卡（name, hint）。首屏默认选中「本地」（原版 `shown` 计算：
/// 本机未就绪本地对话模型且显存 ≥8 GB → 无「推荐」标记，选 currentWay='local'）。
pub const WAYS: &[(&str, &str)] = &[
    ("本地", "在本机运行，不联网，无使用费用；需下载模型"),
    ("自定义在线", "使用自己的在线服务，需自行申请 API Key"),
];

/// 硬件行（`本机：{gpu} · {vram} GB 显存 · {ram} GB 内存`，采集机实测数据）。
///
/// 与「设置 → 模型」的硬件行同性质：内容来自 `detectHardware()`（环境相关），
/// 静态屏复刻参考图所在机器的值；换机器时这一段文案会不同，属预期差异。
pub const T_HW: &str = "本机：AMD Radeon 780M Graphics · 48 GB 显存 · 60 GB 内存";
/// 硬件行内部实测分段起点（CSS px；Chromium 逐文本节点排版，见 `wizard-dom.json`）。
pub const HW_RUNS: &[(f32, &str)] = &[
    (439.0, "本机："),
    (478.0, "AMD Radeon 780M Graphics · 48 GB 显存"),
    (728.663, " · 60 GB 内存"),
];

/// 底栏左侧文字按钮（跳过本步）。
pub const T_SKIP: &str = "跳过，稍后设置";
/// 底栏右侧主按钮（第 1 步 = 下一步）。
pub const T_NEXT: &str = "下一步";

/// 本屏用到的全部图标（测试保证 `assets/icons.json` 里存在）。
pub const ICONS_USED: &[&str] = &["Cpu", "Cloud", "ArrowRight"];

// ---------------------------------------------------------------------------
// 几何常量（CSS 像素；来源 wizard-dom.json + 规范 §3.7）
// ---------------------------------------------------------------------------

/// 顶栏高度（`--titlebar-height: 44px`，grid 首行；含底边框）。
pub const HEAD_H: f32 = 44.0;
/// 底栏顶（grid 第三行起点；含上边框）。
pub const FOOT_TOP: f32 = 939.2;
/// 内容卡左缘 / 宽（`max-width:760px` 在 1600 宽窗口中居中）。
pub const CARD_X: f32 = 420.0;
/// 内容卡宽度。
pub const CARD_W: f32 = 760.0;
/// 内容区左内边距（`padding:40px 32px 48px`）。
pub const BODY_PAD_TOP: f32 = 40.0;

/// 步骤条：每个步标的左缘 x（22×22 圆）。
pub const MARK_X: [f32; 5] = [866.0, 994.0, 1135.0, 1263.0, 1391.0];
/// 步骤条：每个步名的左缘 x（步标右缘 + 8px）。
pub const NAME_X: [f32; 5] = [896.0, 1024.0, 1165.0, 1293.0, 1421.0];
/// 步骤条：步标与步名的行盒顶（`li` 22 高，行盒 19.5 → 11.85）。
pub const STEP_NAME_TOP: f32 = 11.85;
/// 步骤条：步标圆形区域的顶（`li` 高 22，垂直居中于 43.2 内容高）。
pub const STEP_MARK_TOP: f32 = 10.6;
/// 步标直径。
pub const STEP_MARK: f32 = 22.0;
/// 步间分隔线（`li+li::before`）宽。
pub const STEP_SEP_W: f32 = 28.0;
/// 步骤条当前步下标（首屏）。
pub const CURRENT_STEP: usize = 0;

/// 运行方式卡（两列 grid，gap 12，各 374 宽、118 高）。
pub const WAY_TOP: f32 = 171.8;
/// 运行方式卡高（`min-height:118px`）。
pub const WAY_H: f32 = 118.0;
/// 运行方式卡宽。
pub const WAY_W: f32 = 374.0;
/// 第二张运行方式卡的左缘（420 + 374 + 12）。
pub const WAY2_X: f32 = 806.0;
/// 卡片内容左缘（border 0.8 + padding 10）。
pub const WAY_PAD_X: f32 = 430.8;

// ---------------------------------------------------------------------------
// 品牌图标（resources/branding/icon-128.png → 24 CSS = 30 设备像素）
// ---------------------------------------------------------------------------

/// 品牌图标 30×30 设备像素位图（RGBA8，非预乘）。
///
/// `img` 的布局矩形是 24×24 CSS @ (20, 9.6) → 设备 30×30 @ (25, 12)；
/// Chromium 对 128→30 的缩放核是双线性族（与设置屏 128→26 的结论一致），
/// 先 `FilterType::Triangle` 预缩放到目标设备像素，再按 1:1 设备像素画。
pub(crate) fn brand_icon_rgba() -> &'static (u32, u32, Vec<u8>) {
    static ICON: OnceLock<(u32, u32, Vec<u8>)> = OnceLock::new();
    ICON.get_or_init(|| {
        let img = image::load_from_memory(include_bytes!("../assets/brand-icon-128.png"))
            .expect("品牌图标可解析")
            .to_rgba8();
        let small = image::imageops::resize(&img, 30, 30, image::imageops::FilterType::Triangle);
        (30, 30, small.into_raw())
    })
}

// ---------------------------------------------------------------------------
// Skia 画笔助手（与 `docs/skia-screen-migration-guide.md` §1 映射表一一对应）
// ---------------------------------------------------------------------------

/// 吸附后的逻辑矩形（CSS 值进；Skia 侧再 × DPI 得到设备像素）。
fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::from_egui(rect_px(x0, y0, x1, y1))
}

/// 1 物理像素横线（`x0..x1` 为 CSS 坐标，y 为 CSS 线位置 [y, y+HAIR]）。
fn hair_h(p: &mut Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    p.fill_rect(rect(x0, y, x1, y + HAIR), color);
}

/// lucide 图标：Chromium 对 SVG 的 paint offset 做整设备像素吸附。
fn icon(p: &mut Painter, name: &str, x: f32, y: f32, size: f32, color: Color32) {
    p.icon(name, snap(x), snap(y), size, color);
}

/// 卡片 = 填充 + 1 物理像素内边框（Chromium 对不透明背景的两次覆盖绘制）。
fn card(p: &mut Painter, r: RectF, radius: f32, border: Color32, fill: Color32) {
    p.border_rrect_over(r, Corners::all(radius), HAIR, border, fill);
}

/// 步标圆环：**必须用吸附后的设备像素椭圆环**。
///
/// Chromium 先把 22×22 的 border-box 吸附成整设备像素矩形（实测步标 1：
/// (866,10.6)-(888,32.6) CSS → 1082.5,13.25-1110,40.75 → 吸附为
/// (1083,13)-(1110,41)，即 27×28 设备像素），再按 border-box 椭圆外缘 − 1 设备像素
/// 内缘画 even-odd 环带。直接按未吸附圆心/半径画解析圆会让整圈描边错半个设备像素
/// （本屏实测：每个步标 114 个差异像素、环带两侧各半分覆盖率）。
fn step_mark(p: &mut Painter, i: usize, current: bool) {
    let dpi = p.dpi();
    let css = rect_px(
        MARK_X[i],
        STEP_MARK_TOP,
        MARK_X[i] + STEP_MARK,
        STEP_MARK_TOP + STEP_MARK,
    );
    let outer = Rect::from_ltrb(
        css.min.x * dpi,
        css.min.y * dpi,
        css.max.x * dpi,
        css.max.y * dpi,
    );
    let color = |value: Color32| Color::from_argb(value.a(), value.r(), value.g(), value.b());
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Fill);
    if current {
        let mut builder = PathBuilder::new();
        builder.add_oval(outer, PathDirection::CW, None);
        paint.set_color(color(c::ACCENT_WASH));
        p.canvas().draw_path(&builder.detach(), &paint);
    }
    // border-box 内缩 1 设备像素 = CSS 侧 0.8px（Chromium 的 border-width 计算值）。
    let w = 1.0;
    let inner = Rect::from_ltrb(
        outer.left + w,
        outer.top + w,
        outer.right - w,
        outer.bottom - w,
    );
    let mut builder = PathBuilder::new();
    builder.add_oval(outer, PathDirection::CW, None);
    builder.add_oval(inner, PathDirection::CW, None);
    let mut path = builder.detach();
    path.set_fill_type(PathFillType::EvenOdd);
    paint.set_color(color(if current {
        c::ACCENT_LINE
    } else {
        c::LINE_STRONG
    }));
    p.canvas().draw_path(&path, &paint);
}

// ---------------------------------------------------------------------------
// 屏幕绘制（Skia GPU；1600×1000 逻辑像素）
// ---------------------------------------------------------------------------

/// 渲染「配置向导」首屏（1600×1000 CSS 点 → 2000×1250 设备像素）。
///
/// 由 `skia_painter::live::SkiaHost` 在 eframe 的 `PaintCallback` 里调用；
/// 离屏验收入口是 `too-desktop-egui --skia-screen <out.png> --screen wizard`。
pub fn draw(p: &mut Painter) {
    // ---- 背景：整窗 canvas + 顶栏/底栏 panel ----
    p.fill_rect(rect(0.0, 0.0, 1600.0, 1000.0), c::CANVAS);
    p.fill_rect(rect(0.0, 0.0, 1600.0, HEAD_H), c::PANEL);
    p.fill_rect(rect(0.0, FOOT_TOP, 1600.0, 1000.0), c::PANEL);
    // 1 物理像素分隔线（头底 / 脚顶）
    hair_h(p, 0.0, 1600.0, HEAD_H - HAIR, c::LINE);
    hair_h(p, 0.0, 1600.0, FOOT_TOP, c::LINE);

    draw_head(p);
    draw_body(p);
    draw_foot(p);
}

/// 顶栏：字标（品牌图标 24 + 16px 字标）+ 右侧步骤条。
fn draw_head(p: &mut Painter) {
    let (tw, th, rgba) = brand_icon_rgba();
    p.image_rgba(rect(20.0, 9.6, 44.0, 33.6), *tw, *th, rgba, 1.0);
    // Chromium 的 DirectWrite 对 **Segoe UI Bold** 应用垂直 hinting（自然对称），
    // 而项目内的 Noto Sans SC 子集无 hinting 指令（hinting 开关对它无影响）。
    // 实测：`FontHinting::None` 时字标区 463 差异像素（T 的墨量多 17%），
    // `Slight/Normal/Full` 都降到 60（版本级残差）。只在这段文本上开启。
    let saved_cfg = p.text_config();
    let mut cfg = saved_cfg;
    cfg.hinting = skia_safe::FontHinting::Slight;
    p.set_text_config(cfg);
    p.text_spaced(
        52.0,
        baseline(13.6, 16.0, 16.0),
        T_WORDMARK,
        16.0,
        Weight::WordmarkBold,
        c::TEXT,
        -0.3,
    );
    p.set_text_config(saved_cfg);

    // 步骤条：`li+li::before` 28×1 分隔线（先画线，再画步标覆盖不到的地方）
    for (i, name) in STEPS.iter().enumerate() {
        if i > 0 {
            // ::before 是 li 的第一个 flex 子项：宽 28、高 1、垂直居中于 22 高的 li。
            let x = MARK_X[i] - STEP_SEP_W - 8.0;
            let y = STEP_MARK_TOP + (STEP_MARK - 1.0) / 2.0;
            p.fill_rect(rect(x, y, x + STEP_SEP_W, y + 1.0), c::LINE_STRONG);
        }
        let current = i == CURRENT_STEP;
        let cx = MARK_X[i] + STEP_MARK / 2.0;
        step_mark(p, i, current);
        let (num_c, num_w, name_c, name_w) = if current {
            (c::ACCENT_TEXT, Weight::SemiBold, c::TEXT, Weight::SemiBold)
        } else {
            (
                c::TEXT_MUTED,
                Weight::Regular,
                c::TEXT_MUTED,
                Weight::Regular,
            )
        };
        // 步标数字：22 圆内容盒 20.4 高，18 行盒垂直居中 → 行盒顶 12.6。
        p.text_centered(
            cx,
            baseline(
                STEP_MARK_TOP + HAIR + (STEP_MARK - 2.0 * HAIR - 18.0) / 2.0,
                18.0,
                12.0,
            ),
            &(i + 1).to_string(),
            12.0,
            num_w,
            num_c,
        );
        p.text(
            NAME_X[i],
            baseline(STEP_NAME_TOP, 19.5, 13.0),
            name,
            13.0,
            name_w,
            name_c,
        );
    }
}

/// 主体：内容卡（标题 + 说明 + 运行方式卡 + 硬件行）。
fn draw_body(p: &mut Painter) {
    // h1 24/650，行高 36；p 14/400，行高 23.8，margin-top 8。
    let body_top = HEAD_H + BODY_PAD_TOP;
    p.text(
        CARD_X,
        baseline(body_top, 36.0, 24.0),
        T_H1,
        24.0,
        Weight::Title,
        c::TEXT,
    );
    p.text(
        CARD_X,
        baseline(body_top + 36.0 + 8.0, 23.8, 14.0),
        T_LEAD,
        14.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // 运行方式：两张卡（第一张 selected）
    for (i, (name, hint)) in WAYS.iter().enumerate() {
        let x = if i == 0 { CARD_X } else { WAY2_X };
        let selected = i == 0;
        let (border, fill) = if selected {
            (c::ACCENT_LINE, c::ACCENT_WASH)
        } else {
            (c::LINE, c::CANVAS)
        };
        card(
            p,
            rect(x, WAY_TOP, x + WAY_W, WAY_TOP + WAY_H),
            12.0,
            border,
            fill,
        );
        let (icon_c, title_c) = if selected {
            (c::ACCENT_TEXT, c::ACCENT_TEXT)
        } else {
            (c::TEXT, c::TEXT)
        };
        let icon_x = x + 0.8 + 10.0;
        // 卡内容（border 0.8 + padding 5/10；flex column，gap 10，justify-content:center）：
        // icon 22 → strong 22.5 → small 19.2，剩余 22.7 垂直居中 → 首项顶 = 171.8+0.8+5+11.35。
        icon(
            p,
            if i == 0 { "Cpu" } else { "Cloud" },
            icon_x,
            WAY_TOP + 17.15,
            22.0,
            icon_c,
        );
        p.text(
            icon_x,
            baseline(WAY_TOP + 49.15, 22.5, 15.0),
            name,
            15.0,
            Weight::Medium,
            title_c,
        );
        p.text(
            icon_x,
            baseline(WAY_TOP + 81.65, 19.2, 12.0),
            hint,
            12.0,
            Weight::Regular,
            c::TEXT_MUTED,
        );
    }

    // 硬件行（图标 13 + gap 6；13px/400，行高 19.5）
    let hw_top = WAY_TOP + WAY_H + 20.0;
    icon(p, "Cpu", CARD_X, hw_top + 3.25, 13.0, c::TEXT_MUTED);
    for (x, s) in HW_RUNS {
        p.text(
            *x,
            baseline(hw_top, 19.5, 13.0),
            s,
            13.0,
            Weight::Regular,
            c::TEXT_MUTED,
        );
    }
}

/// 底栏：左「跳过，稍后设置」（文字按钮）+ 右「下一步」（主按钮 + 箭头图标）。
fn draw_foot(p: &mut Painter) {
    // 文字按钮：透明底/边，padding 6px 8px，12px/400，行高 18。
    p.text(
        40.8,
        baseline(961.0, 18.0, 12.0),
        T_SKIP,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // 主按钮：min-width 96、min-height 32、radius 8、padding 5px 10px、gap 6。
    let btn = rect(1472.0, 954.0, 1568.0, 986.0);
    p.fill_rrect(btn, Corners::all(8.0), c::PRIMARY_BG);
    p.text(
        1492.0,
        baseline(961.0, 18.0, 12.0),
        T_NEXT,
        12.0,
        Weight::Medium,
        c::PRIMARY_TEXT,
    );
    icon(p, "ArrowRight", 1534.0, 963.0, 14.0, c::PRIMARY_TEXT);
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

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
            ("shell", c::SHELL),
            ("canvas", c::CANVAS),
            ("panel", c::PANEL),
            ("text", c::TEXT),
            ("textMuted", c::TEXT_MUTED),
            ("line", c::LINE),
            ("lineStrong", c::LINE_STRONG),
            ("accentLine", c::ACCENT_LINE),
            ("accentWash", c::ACCENT_WASH),
            ("accentText", c::ACCENT_TEXT),
            ("primaryBg", c::PRIMARY_BG),
            ("primaryText", c::PRIMARY_TEXT),
        ] {
            assert_eq!(
                got,
                expect(key),
                "令牌 {key} 与 docs/theme.json 不一致（R1）"
            );
        }
    }

    #[test]
    fn text_is_verbatim_from_spec() {
        // docs/ui-spec.md §3.7 文案（逐字）。
        assert_eq!(T_WORDMARK, "TooDesktop");
        assert_eq!(
            STEPS,
            ["运行方式", "模型与服务", "音频设备", "你的角色", "完成"]
        );
        assert_eq!(T_H1, "欢迎使用 TooDesktop");
        assert_eq!(
            T_LEAD,
            "选择角色的运行方式，之后可在“设置 → 运行方式”中更改。"
        );
        assert_eq!(
            WAYS[0],
            ("本地", "在本机运行，不联网，无使用费用；需下载模型")
        );
        assert_eq!(
            WAYS[1],
            ("自定义在线", "使用自己的在线服务，需自行申请 API Key")
        );
        assert_eq!(T_SKIP, "跳过，稍后设置");
        assert_eq!(T_NEXT, "下一步");
        // 硬件行三段拼接后逐字等于 `本机：{gpu} · {vram} GB 显存 · {ram} GB 内存`。
        let joined: String = HW_RUNS.iter().map(|(_, s)| *s).collect();
        assert_eq!(joined, T_HW);
        assert!(T_HW.starts_with("本机："));
        assert!(T_HW.ends_with(" · 60 GB 内存"));
    }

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

    /// 硬件行（Latin 段）的整形位置必须与 Blink DOM 逐字符 x 一致（误差 <0.02 CSS）。
    ///
    /// DOM 实测（`out/wizard-glyphs.json`，run 起点 478）：'7' +79.775、
    /// '·' +170.987、'显' +224.650，整行前进 250.653（CSS px）。
    #[test]
    fn hw_shaping_matches_blink_dom() {
        let dpi = 1.25;
        let shaped = crate::skia_painter::fonts::shape(
            Weight::Regular,
            13.0 * dpi,
            "AMD Radeon 780M Graphics · 48 GB 显存",
            0.0,
        )
        .expect("整形失败");
        let xs: Vec<f32> = shaped.glyphs.iter().map(|g| g.x / dpi).collect();
        assert_eq!(xs.len(), 35, "字形数（DOM 35 个字符）");
        for (i, expect) in [(11usize, 79.775f32), (25, 170.987), (33, 224.650)] {
            assert!(
                (xs[i] - expect).abs() < 0.02,
                "第 {i} 个字形 x={} 与 Blink DOM {expect} 不一致",
                xs[i]
            );
        }
        assert!(
            (shaped.width / dpi - 250.653).abs() < 0.05,
            "整行前进量 {} 与 Blink DOM 250.653 不一致",
            shaped.width / dpi
        );
    }

    /// 字标：Segoe UI Bold 16px / letter-spacing -0.3px 的逐字位置与 Blink DOM 一致。
    ///
    /// DOM 实测（`out/wizard-glyphs.json`）：字标 span 左缘 52、最后一个 'p' 的左缘
    /// 129.088（绝对坐标 → 相对 77.088），整段宽 86.713。
    #[test]
    fn wordmark_shaping_matches_blink_dom() {
        let dpi = 1.25;
        let shaped = crate::skia_painter::fonts::shape(
            Weight::WordmarkBold,
            16.0 * dpi,
            T_WORDMARK,
            -0.3 * dpi,
        )
        .expect("整形失败");
        assert_eq!(shaped.glyphs.len(), 10, "TooDesktop 10 个字形");
        let last = shaped.glyphs[9].x / dpi;
        assert!(
            (last - 77.088).abs() < 0.02,
            "最后一个字形相对 x={last} 与 Blink DOM 77.088 不一致"
        );
        // Blink 的 letter-spacing 含尾随字距（span 宽 86.713 = 本工程 width 87.011 − 0.3）；
        // 末端墨迹位置不受影响（字形原点只加前 9 个字距）。
        let width = shaped.width / dpi;
        assert!(
            ((width - 0.3) - 86.713).abs() < 0.05,
            "字标前进量 {width}（−尾随字距 0.3）与 Blink DOM 86.713 不一致"
        );
    }

    /// 无 GPU 的布局冒烟：用 CPU 光栅画布 1:1 跑完整屏，检查关键色块落点。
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
        // 纯色采样点（设备像素）：避开文字/图标/边框。
        assert_eq!(at(5, 5), [0x24, 0x24, 0x27], "顶栏 PANEL");
        assert_eq!(at(5, 600), [0x1b, 0x1b, 0x1e], "主体 CANVAS");
        assert_eq!(at(5, 1240), [0x24, 0x24, 0x27], "底栏 PANEL");
        assert_eq!(at(1000, 1174), [0x30, 0x30, 0x34], "底栏上边框 LINE");
        assert_eq!(at(700, 300), [0x35, 0x25, 0x2e], "选中卡 ACCENT_WASH");
        assert_eq!(at(1000, 300), [0x1b, 0x1b, 0x1e], "未选卡 CANVAS");
        assert_eq!(at(1850, 1210), [0xf0, 0x8a, 0xa8], "主按钮 PRIMARY_BG");
        assert_eq!(at(1090, 30), [0x35, 0x25, 0x2e], "当前步标底 ACCENT_WASH");
    }
}
