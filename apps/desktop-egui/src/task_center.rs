//! 「任务中心」弹层屏的像素级复刻（聊天页之上的右侧抽屉 `TaskCenter` 空任务默认态）。
//!
//! 规范来源：`docs/ui-spec.md`（外壳与抽屉几何）、`docs/theme.json colors.dark`；
//! 几何/文案逐项对照 Electron 原版 125% 实拍
//! `docs/pixel-ref/task-center-dark.png`（2000×1250 设备像素）与
//! `apps/desktop-egui/out/task-center-dom.json`（抽屉 18 元素 / 11 文本节点 / 3 图标 +
//! 外壳 appbar/sidebar 的矩形与计算样式）。
//!
//! # 屏幕构成
//!
//! 原版任务中心不是一个路由页，而是覆盖在当前页面（参考态 = 聊天页）上的抽屉：
//!
//! 1. [`crate::chat::draw_under_overlay`] 画聊天页底图（导览问号隐藏、侧栏焦点环消失，
//!    见该函数文档；`out/task-center-background.png` 对 `docs/pixel-ref/chat-dark.png`
//!    的差异只有焦点环 1,300 px）；
//! 2. `.health-backdrop { position:fixed; top:44px; bottom:24px; background:var(--scrim) }`
//!    —— `--scrim = #0008`（8-bit alpha 136）压暗顶栏以下、状态栏以上的整块工作区；
//! 3. `section.health-panel.studio-drawer`：右对齐 390×932，`border-left:1px solid
//!    var(--line-strong)`，`padding:0 22px 24px`，背景 `--panel`；
//! 4. 抽屉内容：标题栏（`任务中心` + 关闭 X，52px 高、1 设备像素底边）→
//!    「生成任务 / AI 创作的视频生成」→ 5 段筛选器（最近/进行中/完成/失败/已取消）→
//!    空任务态（ListChecks 24 + 「还没有生成任务」+ 说明 + 「打开创作画布」按钮）。
//!
//! 画笔：Skia GPU（Ganesh/GL），与其它迁移屏同一 [`Painter`]；egui 只负责窗口/布局/
//! `PaintCallback` 挂载（`skia_painter::live`）。
//!
//! 坐标系：**1 逻辑点 = 1 CSS 像素**（窗口 1600×1000，125% DPI → 2000×1250 设备像素）。
//! 背景/边框盒按 Chromium 的像素吸附取整设备像素（`pixels::rect_px`），**文字 x 不吸附**
//! （逐字形量化到 1/64 设备像素），SVG 图标的 paint offset 吸附。
//!
//! # 默认态（采集时如实记录）
//!
//! 独立数据目录（`generationJobs=[]`）下打开抽屉即空任务态：筛选器默认「最近」、
//! 无本地组件安装进度条、无任务卡。原版数据目录里已有任务卡时本屏不适用（本屏是
//! 默认空态基线）；任务行的文案/几何未在参考图出现，因此不臆造。

use egui::Color32;

use crate::pixels::{baseline, rect_px, snap, HAIR};
use crate::skia_painter::fonts::Weight;
use crate::skia_painter::painter::{Corners, Painter, RectF};

// ---------------------------------------------------------------------------
// 设计令牌（docs/theme.json colors.dark；测试保证一致）
// ---------------------------------------------------------------------------

/// 深色主题令牌。测试 `palette_matches_theme_json` 保证与 docs/theme.json 一致。
#[allow(missing_docs)]
pub mod c {
    use egui::Color32;
    /// `--panel`（抽屉底 / 选中筛选项底）
    pub const PANEL: Color32 = Color32::from_rgb(0x24, 0x24, 0x27);
    /// `--field`（筛选器轨道底）
    pub const FIELD: Color32 = Color32::from_rgb(0x29, 0x29, 0x2d);
    /// `--line`（标题栏底边）
    pub const LINE: Color32 = Color32::from_rgb(0x30, 0x30, 0x34);
    /// `--line-strong`（抽屉左边框 / 筛选项边框 / 按钮边框）
    pub const LINE_STRONG: Color32 = Color32::from_rgb(0x41, 0x41, 0x49);
    /// `--text`（h2 / 筛选项文案）
    pub const TEXT: Color32 = Color32::from_rgb(0xed, 0xed, 0xf0);
    /// `--text-muted`（标题栏 / 副题 / 空态文案 / 图标）
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(0xa1, 0xa1, 0xad);
}

/// `--scrim: #0008` 的 8-bit alpha（0.533×255 = 135.9 → 136）。
///
/// 参考图实测：`round(base × (255−136)/255)`（如 `--shell` 20→9、`--canvas` 17→8、
/// `--panel` 36→17），与 Skia 的 SrcOver 逐像素一致。
pub const SCRIM_ALPHA: u8 = 136;

// ---------------------------------------------------------------------------
// 逐字文案（docs/ui-spec.md「任务中心」；测试保证逐字）
// ---------------------------------------------------------------------------

/// 抽屉标题栏（`<strong>`，12px/500）。
pub const T_TITLE: &str = "任务中心";
/// 内容标题（`<h2>`，20px/500）。
pub const T_HEADING: &str = "生成任务";
/// 内容副题（`<small>`，11px/400）。
pub const T_SUBHEADING: &str = "AI 创作的视频生成";
/// 筛选项（`.segmented.task-filters` 的 5 个按钮，12px/400）。
pub const T_FILTERS: &[&str] = &["最近", "进行中", "完成", "失败", "已取消"];
/// 空态标题（`<h3>`，15px/500）。
pub const T_EMPTY_TITLE: &str = "还没有生成任务";
/// 空态说明（`<p>`，12px/400）。
pub const T_EMPTY_NOTE: &str = "在 AI 创作里生成视频后，进度会显示在这里。";
/// 空态按钮（12px/400 + ArrowRight 13）。
pub const T_EMPTY_ACTION: &str = "打开创作画布";

/// 本屏用到的 lucide 图标（`assets/icons.json`）。
pub const ICONS_USED: &[&str] = &["X", "ListChecks", "ArrowRight"];

// ---------------------------------------------------------------------------
// 几何（CSS 像素；设备像素 = ×1.25）
// ---------------------------------------------------------------------------

/// 画布宽（CSS）。
pub const W: f32 = 1600.0;
/// 画布高（CSS）。
pub const H: f32 = 1000.0;

/// 遮罩上沿（`--titlebar-height`，顶栏不被压暗）。
pub const SCRIM_TOP: f32 = 44.0;
/// 遮罩下沿（`1000 − 24`，状态栏条带不被压暗）。
pub const SCRIM_BOTTOM: f32 = 976.0;

/// 抽屉 border-box（DOM `(1210,44)-(1600,976)`，width 390 = 窗口右缘）。
pub const PANEL: (f32, f32, f32, f32) = (1210.0, 44.0, 1600.0, 976.0);
/// 抽屉内容盒左右（1210+0.8 边框+22 内边距 .. 1600−22）。
pub const CONTENT_X: (f32, f32) = (1232.8, 1578.0);

/// 标题栏高度（`.health-heading{height:52px}`，含 1 设备像素底边）。
pub const HEADING_H: f32 = 52.0;
/// 标题栏底边（0.8 CSS = 1 设备像素，设备行 119）。
pub const HEADING_BORDER_Y: f32 = 95.2;
/// 标题栏文字行盒顶（`.health-heading` 52 高、line-height 18 → 垂直居中）。
pub const HEADING_TEXT_TOP: f32 = 60.6;
/// 关闭按钮图标 `X`（16px；DOM `(1556,61.6)`，设备整数——无需吸附补偿）。
pub const CLOSE_ICON: (f32, f32, f32) = (1556.0, 61.6, 16.0);

/// `.studio-task-heading` 的 h2 行盒顶（`margin:22px 0 16px`，块顶 96）。行高 30。
pub const H2_TOP: f32 = 118.0;
/// 副题行盒顶（与 h2 基线对齐；line-height 16.5）。
pub const SUB_TOP: f32 = 128.4;
/// 副题行盒 x（space-between 右对齐：1578 − 89.375）。
pub const SUB_X: f32 = 1488.625;

/// 筛选器轨道 border-box（`.segmented.task-filters{margin:18px 0}`，高 35.6）。
pub const FILTERS: (f32, f32, f32, f32) = (1232.8, 182.0, 1578.0, 217.6);
/// 筛选项按钮的 border-box 顶（轨道 3px padding 后为 185，高 29.6）。
pub const FILTER_BTN_TOP: f32 = 185.0;
/// 筛选项按钮高度（`min-height:28` + 上下 0.8 边框 = 29.6）。
pub const FILTER_BTN_H: f32 = 29.6;
/// 筛选项按钮的 DOM x 与宽度（flex + gap 2；首项为选中态）。
pub const FILTER_BTNS: [(f32, f32); 5] = [
    (1235.8, 49.6), // 最近（aria-pressed=true）
    (1287.4, 61.6), // 进行中
    (1351.0, 49.6), // 完成
    (1402.6, 49.6), // 失败
    (1454.2, 61.6), // 已取消
];
/// 筛选项文字行盒 x（按钮 border-box x + 0.8 边框 + 12 padding）。
pub const FILTER_TEXT_X: [f32; 5] = [1248.6, 1300.2, 1363.8, 1415.4, 1467.0];
/// 筛选项文字行盒顶（按钮 29.6 高、line-height 18、border 0.8 → 5.8 偏移）。
pub const FILTER_TEXT_TOP: f32 = 190.8;

/// 空态区顶（`.studio-empty-tasks{padding:50px 0;gap:15px}`）。
pub const EMPTY_TOP: f32 = 235.6;
/// ListChecks 图标（24px；DOM `(1393.4,285.6)`，x 落在半设备像素 → 吸附 1393.6）。
pub const EMPTY_ICON: (f32, f32, f32) = (1393.4, 285.6, 24.0);
/// 空态标题行盒（x / 顶 / 行高 22.5 / 字号 15）。
pub const EMPTY_TITLE: (f32, f32, f32, f32) = (1352.9, 324.6, 22.5, 15.0);
/// 空态说明行盒（x / 顶 / 行高 18 / 字号 12）。
pub const EMPTY_NOTE: (f32, f32, f32, f32) = (1283.3, 362.1, 18.0, 12.0);
/// 空态按钮 border-box（DOM `(1349.1,395.1)-(1461.7,427.1)`）。
pub const EMPTY_BTN: (f32, f32, f32, f32) = (1349.1, 395.1, 1461.7, 427.1);
/// 空态按钮文字行盒（x / 顶 / 行高 18 / 字号 12）。
pub const EMPTY_BTN_TEXT: (f32, f32, f32, f32) = (1359.9, 402.1, 18.0, 12.0);
/// 空态按钮 ArrowRight（13px，DOM `(1437.9,404.6)`，半设备像素 → 吸附）。
pub const EMPTY_BTN_ICON: (f32, f32, f32) = (1437.9, 404.6, 13.0);

// ---------------------------------------------------------------------------
// 绘制助手
// ---------------------------------------------------------------------------

/// 吸附后的逻辑矩形（CSS 值进；Skia 侧再 × DPI 得到设备像素）。
fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::from_egui(rect_px(x0, y0, x1, y1))
}

/// 1 物理像素横线（`x0..x1` CSS，y 为线所在的 CSS 位置，画到 y+HAIR）。
fn hair_h(p: &mut Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    p.fill_rect(rect(x0, y, x1, y + HAIR), color);
}

/// 1 物理像素竖线。
fn hair_v(p: &mut Painter, y0: f32, y1: f32, x: f32, color: Color32) {
    p.fill_rect(rect(x, y0, x + HAIR, y1), color);
}

/// lucide 图标：Chromium 对 SVG 的 paint offset 做整设备像素吸附。
fn ic(p: &mut Painter, name: &str, x: f32, y: f32, size: f32, color: Color32) {
    p.icon(name, snap(x), snap(y), size, color);
}

/// 基线（Blink 行盒公式）：`top` 为 `getClientRects()` 的行盒顶，`line_height` 为
/// 计算样式行高。与 `chat`/`music_mode` 等屏同一实现（`pixels::baseline`）。
fn txt(
    p: &mut Painter,
    x: f32,
    top: f32,
    line_height: f32,
    s: &str,
    size: f32,
    weight: Weight,
    color: Color32,
) {
    p.text(x, baseline(top, line_height, size), s, size, weight, color);
}

// ---------------------------------------------------------------------------
// 屏幕绘制
// ---------------------------------------------------------------------------

/// 渲染「任务中心」整屏（聊天页底图 + `--scrim` 压暗 + 右侧抽屉空任务态）。
///
/// 由 `skia_painter::live::SkiaHost` 在 eframe 的 `PaintCallback` 里调用；
/// 离屏验收入口是 `too-desktop-egui --skia-screen out/task-center.png --screen task-center`。
pub fn draw(p: &mut Painter) {
    // 1) 聊天页底图（弹层打开态：导览问号隐藏、侧栏焦点环消失）
    crate::chat::draw_under_overlay(p);

    // 2) `.health-backdrop`：rgba(0,0,0,.533) 只压暗 44..976（顶栏与状态栏不压暗）
    p.fill_rect(
        RectF::ltrb(0.0, SCRIM_TOP, W, SCRIM_BOTTOM),
        Color32::from_rgba_unmultiplied(0, 0, 0, SCRIM_ALPHA),
    );

    // 3) 抽屉
    draw_panel(p);
}

/// 抽屉：底板 + 左边框 + 标题栏 / 内容标题 / 筛选器 / 空任务态。
fn draw_panel(p: &mut Painter) {
    let (x0, y0, x1, y1) = PANEL;
    // 底板（Chromium 把 border-box 左缘 1210 吸附到设备列 1513 = CSS 1210.4）
    p.fill_rect(rect(x0, y0, x1, y1), c::PANEL);
    // 左边框 1 设备像素（画在底板上；吸附后正好是设备列 1513，与参考图一致）
    hair_v(p, y0, y1, x0, c::LINE_STRONG);

    draw_heading(p);
    draw_task_heading(p);
    draw_filters(p);
    draw_empty(p);
}

/// 标题栏：`任务中心`（12px/500）+ 关闭 X（16px）+ 1 设备像素底边。
fn draw_heading(p: &mut Painter) {
    txt(
        p,
        CONTENT_X.0,
        HEADING_TEXT_TOP,
        18.0,
        T_TITLE,
        12.0,
        Weight::Medium,
        c::TEXT_MUTED,
    );
    let (ix, iy, size) = CLOSE_ICON;
    ic(p, "X", ix, iy, size, c::TEXT_MUTED);
    // 标题栏底边（设备行 119）只覆盖内容盒（padding 区内）
    hair_h(p, CONTENT_X.0, CONTENT_X.1, HEADING_BORDER_Y, c::LINE);
}

/// 内容标题行：`生成任务`（20px/500）+ 右对齐副题 `AI 创作的视频生成`（11px/400）。
fn draw_task_heading(p: &mut Painter) {
    txt(
        p,
        CONTENT_X.0,
        H2_TOP,
        30.0,
        T_HEADING,
        20.0,
        Weight::Medium,
        c::TEXT,
    );
    txt(
        p,
        SUB_X,
        SUB_TOP,
        16.5,
        T_SUBHEADING,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
}

/// 筛选器：`--field` 轨道（padding 3、gap 2）+ 5 项；首项是选中态。
///
/// 选中项 = 不透明 `--panel` 底 + 1 设备像素 `--line-strong` 边框（两遍覆盖）；
/// 其余项背景/边框透明。五项文案颜色都是 `--text`（参考图实测，不随选中态变淡）。
fn draw_filters(p: &mut Painter) {
    let (x0, y0, x1, y1) = FILTERS;
    p.fill_rect(rect(x0, y0, x1, y1), c::FIELD);

    for (i, label) in T_FILTERS.iter().enumerate() {
        let (bx, bw) = FILTER_BTNS[i];
        let by = FILTER_BTN_TOP;
        if i == 0 {
            // 选中项：先边框色再内圆（Chromium 对不透明背景的两遍覆盖）
            p.border_rrect_over(
                rect(bx, by, bx + bw, by + FILTER_BTN_H),
                Corners::all(8.0),
                HAIR,
                c::LINE_STRONG,
                c::PANEL,
            );
        }
        txt(
            p,
            FILTER_TEXT_X[i],
            FILTER_TEXT_TOP,
            18.0,
            label,
            12.0,
            Weight::Regular,
            c::TEXT,
        );
    }
}

/// 空任务态：ListChecks 24 + 标题 + 说明 + 描边按钮（打开创作画布 →）。
fn draw_empty(p: &mut Painter) {
    let (ix, iy, isize) = EMPTY_ICON;
    ic(p, "ListChecks", ix, iy, isize, c::TEXT_MUTED);

    let (tx, ttop, tline, tsize) = EMPTY_TITLE;
    txt(
        p,
        tx,
        ttop,
        tline,
        T_EMPTY_TITLE,
        tsize,
        Weight::Medium,
        c::TEXT_MUTED,
    );

    let (px, ptop, pline, psize) = EMPTY_NOTE;
    txt(
        p,
        px,
        ptop,
        pline,
        T_EMPTY_NOTE,
        psize,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // 空态按钮：透明底 + 1 设备像素描边 + 8px 圆角（无填充 → even-odd 环带）
    let (bx0, by0, bx1, by1) = EMPTY_BTN;
    p.stroke_rrect(
        rect(bx0, by0, bx1, by1),
        Corners::all(8.0),
        HAIR,
        c::LINE_STRONG,
    );
    let (tx2, ttop2, tline2, tsize2) = EMPTY_BTN_TEXT;
    txt(
        p,
        tx2,
        ttop2,
        tline2,
        T_EMPTY_ACTION,
        tsize2,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    let (ax, ay, asize) = EMPTY_BTN_ICON;
    ic(p, "ArrowRight", ax, ay, asize, c::TEXT_MUTED);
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
            ("field", c::FIELD),
            ("line", c::LINE),
            ("lineStrong", c::LINE_STRONG),
            ("text", c::TEXT),
            ("textMuted", c::TEXT_MUTED),
        ] {
            assert_eq!(
                got,
                expect(key),
                "令牌 {key} 与 docs/theme.json 不一致（R1）"
            );
        }
        assert_eq!(
            dark["scrim"].as_str(),
            Some("#0008"),
            "--scrim 必须仍是 #0008"
        );
        assert_eq!(SCRIM_ALPHA, 136, "#0008 的 8-bit alpha");
    }

    /// 文案逐字（参考图 `task-center-dark.png` 实测 + `TaskCenter`/`Drawer` 组件）。
    #[test]
    fn text_is_verbatim_from_reference() {
        assert_eq!(T_TITLE, "任务中心");
        assert_eq!(T_HEADING, "生成任务");
        assert_eq!(T_SUBHEADING, "AI 创作的视频生成");
        assert_eq!(T_FILTERS, ["最近", "进行中", "完成", "失败", "已取消"]);
        assert_eq!(T_EMPTY_TITLE, "还没有生成任务");
        assert_eq!(T_EMPTY_NOTE, "在 AI 创作里生成视频后，进度会显示在这里。");
        assert_eq!(T_EMPTY_ACTION, "打开创作画布");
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

    /// 几何自洽：390 宽抽屉 = 窗口右缘；内容盒 = 抽屉 − 边框 − 两侧 22 内边距；
    /// 筛选器轨道宽度 = 内容盒宽；按钮左缘/间距与 DOM 一致。
    #[test]
    fn geometry_is_self_consistent() {
        let (x0, _, x1, _) = PANEL;
        assert_eq!(x1 - x0, 390.0);
        assert_eq!(x1, W, "抽屉贴窗口右缘");
        assert_eq!(CONTENT_X.0, x0 + HAIR + 22.0);
        assert_eq!(CONTENT_X.1, x1 - 22.0);
        let (fx0, _, fx1, _) = FILTERS;
        assert_eq!((fx0, fx1), CONTENT_X);
        // 5 个按钮按 flex 自然宽排布（不是等分轨道）：按钮 + 4 个 2px gap 后，
        // 右侧余量 = 轨道内容宽 − (272 + 8) = 339.2 − 280 = 59.2 CSS（参考图 x 到 1515.8）。
        let btns: f32 = FILTER_BTNS.iter().map(|(_, w)| *w).sum();
        let content_w = (fx1 - fx0) - 3.0 * 2.0;
        assert!(
            ((fx1 - fx0) - (btns + 2.0 * 4.0 + 3.0 * 2.0) - 59.2).abs() < 0.05,
            "筛选器右侧余量与参考图不符"
        );
        assert!(btns + 2.0 * 4.0 <= content_w);
        // 按钮相邻关系：btn[i] 右缘 + 2 = btn[i+1] 左缘
        for i in 0..FILTER_BTNS.len() - 1 {
            let (x, w) = FILTER_BTNS[i];
            assert!((x + w + 2.0 - FILTER_BTNS[i + 1].0).abs() < 1e-3);
        }
        // 文字行盒 x = 按钮 x + 边框 0.8 + padding 12
        for (i, (x, _)) in FILTER_BTNS.iter().enumerate() {
            assert!((FILTER_TEXT_X[i] - (x + HAIR + 12.0)).abs() < 1e-3);
        }
        // 空态按钮：内容左缘 = 边框 + 10 padding；文字宽 72（6 个 12px CJK 字）
        assert!((EMPTY_BTN_TEXT.0 - (EMPTY_BTN.0 + HAIR + 10.0)).abs() < 1e-3);
        assert!((EMPTY_BTN.2 - EMPTY_BTN.0 - 112.6).abs() < 1e-3);
        // 标题栏：44 + 52 − 0.8 底边 = 95.2（设备行 119）
        assert!((PANEL.1 + HEADING_H - HAIR - HEADING_BORDER_Y).abs() < 1e-3);
        // 空态顶 = 抽屉顶 + 52 标题栏 + 68 内容标题行 + 18 上边距 + 35.6 筛选器 + 18 下边距
        let expected_top = PANEL.1 + HEADING_H + 68.0 + 18.0 + (FILTERS.3 - FILTERS.1) + 18.0;
        assert!(
            (EMPTY_TOP - expected_top).abs() < 1e-3,
            "空态顶 {EMPTY_TOP} != {expected_top}"
        );
        assert!((EMPTY_ICON.1 - (EMPTY_TOP + 50.0)).abs() < 1e-3);
        assert!((EMPTY_TITLE.1 - (EMPTY_ICON.1 + EMPTY_ICON.2 + 15.0)).abs() < 1e-3);
        assert!((EMPTY_NOTE.1 - (EMPTY_TITLE.1 + EMPTY_TITLE.2 + 15.0)).abs() < 1e-3);
        assert!((EMPTY_BTN.1 - (EMPTY_NOTE.1 + EMPTY_NOTE.2 + 15.0)).abs() < 1e-3);
    }

    /// 基线实测：标题栏 / h2 / 副题共用 h2 的基线（`align-items:baseline`），
    /// 值都落在整设备像素上（Blink 行盒公式）。
    #[test]
    fn baselines_match_reference_line_boxes() {
        let dev = |v: f32| v * 1.25;
        for (top, line, size) in [
            (HEADING_TEXT_TOP, 18.0, 12.0),
            (H2_TOP, 30.0, 20.0),
            (SUB_TOP, 16.5, 11.0),
            (FILTER_TEXT_TOP, 18.0, 12.0),
            (EMPTY_TITLE.1, EMPTY_TITLE.2, EMPTY_TITLE.3),
            (EMPTY_NOTE.1, EMPTY_NOTE.2, EMPTY_NOTE.3),
            (EMPTY_BTN_TEXT.1, EMPTY_BTN_TEXT.2, EMPTY_BTN_TEXT.3),
        ] {
            let b = baseline(top, line, size);
            assert!(
                (dev(b) - dev(b).round()).abs() < 1e-3,
                "基线 {b} 不是整设备像素"
            );
        }
        // h2 与副题同基线（141.6 CSS = 设备行 177）
        assert!((baseline(H2_TOP, 30.0, 20.0) - baseline(SUB_TOP, 16.5, 11.0)).abs() < 1e-3);
        assert!((dev(baseline(H2_TOP, 30.0, 20.0)) - 177.0).abs() < 1e-3);
    }

    /// 无 GPU 的冒烟：CPU 光栅画布 1:1 跑完整屏，检查遮罩/抽屉/控件的纯色区域。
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
        // 顶栏不被压暗（--shell）；遮罩区内的侧栏 = round(20×119/255) = 9
        assert_eq!(at(5, 5), [0x14, 0x14, 0x16], "顶栏 SHELL（未压暗）");
        // 压暗合成在 **GPU（验收通道）** 上是 round(base×119/255)：侧栏 20→9、
        // 舞台 17→8（参考图实测）。CPU 光栅的 SrcOver 取整略低（17→7），
        // 所以这两个点只断言 ±1（纯色块本身仍是精确的 `--shell`/`--preview-bg`）。
        let scrim_close = |got: [u8; 3], want: [u8; 3]| {
            (0..3).all(|i| (got[i] as i32 - want[i] as i32).abs() <= 1)
        };
        assert!(
            scrim_close(at(100, 600), [9, 9, 10]),
            "压暗后的侧栏 {:?}",
            at(100, 600)
        );
        assert!(
            scrim_close(at(800, 600), [8, 8, 9]),
            "压暗后的舞台 {:?}",
            at(800, 600)
        );
        // 状态栏条带（976..1000）不被压暗：侧栏 SHELL 原色
        assert_eq!(at(100, 1245), [0x14, 0x14, 0x16], "状态栏条带未压暗");
        // 抽屉：底板 --panel、左边框 1 设备像素 --line-strong（设备列 1513）
        assert_eq!(at(1800, 600), [0x24, 0x24, 0x27], "抽屉 PANEL");
        assert_eq!(at(1513, 600), [0x41, 0x41, 0x49], "抽屉左边框 LINE_STRONG");
        // 标题栏底边（设备行 119）
        assert_eq!(at(1600, 119), [0x30, 0x30, 0x34], "标题栏底边 LINE");
        // 筛选器轨道 --field + 选中项底 --panel（1600 落在选中项内，1960 是轨道右侧余量）
        assert_eq!(at(1960, 250), [0x29, 0x29, 0x2d], "筛选器轨道 FIELD");
        assert_eq!(at(1560, 250), [0x24, 0x24, 0x27], "选中筛选项 PANEL");
    }
}
