//! 「AI 创作画布」屏幕的像素级复刻（`page='generation'`，`GenerationCanvas` + `generation.css`）。
//!
//! 规范来源：`docs/ui-spec.md` §3.6 与 `docs/theme.json`（深色令牌，Studio v6 最终值）。
//! 几何/文案逐项对照 Electron 原版实测：参考图 `docs/pixel-ref/creation-canvas-dark.png`、
//! 全量 DOM `apps/desktop-egui/out/creation-canvas-dom.json`（1600×1000 CSS @125% DPI）。
//!
//! **画笔：Skia GPU（Ganesh/GL）**。绘制全部由 [`draw`] 完成，egui 只负责窗口/布局/输入与
//! `PaintCallback` 挂载（见 `skia_painter::live`）。本屏的静态状态对应原版「无已保存项目时
//! 自动新建的默认项目」：`新的创作`、文字输入 → 视频生成（选中）→ 生成结果，本机运行时
//! 未安装 H3 模型（`首尾帧 · 待安装` / `准备模型`），保存状态 `已保存`。
//!
//! 坐标系：**1 逻辑点 = 1 CSS 像素**（1600×1000，125% DPI → 2000×1250 设备像素）。
//!
//! 与其它屏幕的几何差异（本屏实测）：
//! - React Flow 的节点/节点工具条/合成器是**独立合成层**（`transform: translate(...)`），
//!   Chromium 不对层内边框做整设备像素吸附：1px 边框（used 0.8 CSS = 1 设备像素）会落在
//!   半设备像素上，在两行/两列各占 50% 覆盖率。因此这些区域用**未吸附**的 `RectF::ltrb`
//!   画「内填充 + even-odd 边框环带」；只有外壳（appbar/sidebar/footer）与 React Flow 的
//!   浮层工具条（`.canvas-toolbar`/`.canvas-view-tools`，非变换子树）才吸附到设备像素。
//! - 画布点阵来自 React Flow `<Background gap=22 size=1>` 的 SVG pattern：
//!   `patternTransform="translate(-11,-11)"` + `circle(cx=.5,cy=.5,r=.5)`，即舞台内
//!   `11.5 + 22k`；圆直径 1 CSS（1.25 设备像素），必须用解析 AA 画，不能用整像素方块。
//! - 连线是 React Flow 的 cubic Bezier（`getBezierPath`，source/target 各内缩 13px），
//!   1.25 CSS 宽；本屏无箭头 marker。

use egui::Color32;
use skia_safe::{Paint, PaintStyle, PathBuilder, PathDirection, PathEffect, RRect, Rect, Vector};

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
    /// `--field`
    pub const FIELD: Color32 = Color32::from_rgb(0x29, 0x29, 0x2d);
    /// `--hover`
    pub const HOVER: Color32 = Color32::from_rgb(0x2e, 0x2e, 0x32);
    /// `--text`
    pub const TEXT: Color32 = Color32::from_rgb(0xed, 0xed, 0xf0);
    /// `--text-secondary`
    pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xc4, 0xc4, 0xce);
    /// `--text-muted`
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(0xa1, 0xa1, 0xad);
    /// `--text-faint`
    pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x92, 0x92, 0x9d);
    /// `--line`
    pub const LINE: Color32 = Color32::from_rgb(0x30, 0x30, 0x34);
    /// `--line-strong`
    pub const LINE_STRONG: Color32 = Color32::from_rgb(0x41, 0x41, 0x49);
    /// `--primary-bg`
    pub const PRIMARY_BG: Color32 = Color32::from_rgb(0xf0, 0x8a, 0xa8);
    /// `--primary-text`
    pub const PRIMARY_TEXT: Color32 = Color32::from_rgb(0x2a, 0x15, 0x20);
    /// `--accent-text`
    pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0xf5, 0xa3, 0xbc);
    /// `--accent-wash`
    pub const ACCENT_WASH: Color32 = Color32::from_rgb(0x35, 0x25, 0x2e);
    /// `--pink`
    pub const PINK: Color32 = Color32::from_rgb(0xe8, 0x71, 0x91);
    /// `--focus`
    pub const FOCUS: Color32 = Color32::from_rgb(0x7e, 0xce, 0xf4);
    /// `--warning`
    pub const WARNING: Color32 = Color32::from_rgb(0xf3, 0xd1, 0x5a);
    /// `--generation-canvas`
    pub const GENERATION_CANVAS: Color32 = Color32::from_rgb(0x19, 0x19, 0x1c);
    /// `--generation-grid`
    pub const GENERATION_GRID: Color32 = Color32::from_rgb(0x32, 0x32, 0x37);
    /// React Flow 点阵的**实际**填充色：`--generation-grid` 的规则
    /// `.react-flow__background pattern circle { fill: var(--generation-grid) }`（0,1,2）
    /// 被 `.react-flow__background-pattern.dots { fill: var(...默认值) }`（0,2,0）压过，
    /// 实测计算值 = React Flow 默认 `#91919a`（145,145,154）。
    pub const GENERATION_DOT: Color32 = Color32::from_rgb(0x91, 0x91, 0x9a);
    /// `--generation-node`
    pub const GENERATION_NODE: Color32 = Color32::from_rgb(0x24, 0x24, 0x27);
    /// `--generation-handle`
    pub const GENERATION_HANDLE: Color32 = Color32::from_rgb(0xf1, 0x92, 0xb0);
    /// `--generation-edge`
    pub const GENERATION_EDGE: Color32 = Color32::from_rgb(0x62, 0x62, 0x6e);
}

// ---------------------------------------------------------------------------
// 文案（逐字来自 docs/ui-spec.md §3.6/§3.0；测试保证逐字一致）
// ---------------------------------------------------------------------------

/// 顶栏字标。
pub const T_WORDMARK: &str = "TooDesktop";
/// 默认项目名（`createGenerationProject()` 的默认值）。
pub const T_PROJECT: &str = "新的创作";
/// 保存状态（`useGenerationSave` 落盘后）。
pub const T_SAVED: &str = "已保存";
/// 侧栏导航项（label）。
pub const SIDEBAR_NAV: &[&str] = &["角色", "聊天", "我的壁纸", "AI 创作", "演出工作室"];
/// 侧栏底栏按钮。
pub const SIDEBAR_BOTTOM: &[&str] = &["任务中心", "设置"];
/// 侧栏项目列表头。
pub const T_PROJECTS: &str = "项目";

/// 节点：文字输入。
pub const T_PROMPT: &str = "文字输入";
/// 文字节点的 placeholder（`描述人物、动作和镜头`）。
pub const T_PROMPT_EMPTY: &str = "描述人物、动作和镜头";
/// 节点：视频生成（默认项目只有一个生成节点，标题编号 01）。
pub const T_GENERATOR: &str = "视频 01";
/// 节点：生成结果。
pub const T_OUTPUT: &str = "生成结果";
/// 未生成占位。
pub const T_EMPTY: &str = "未生成";
/// 生成节点底栏参考数。
pub const T_REFERENCES: &str = "1 个参考";
/// 选中节点工具条。
pub const T_VARIANT: &str = "变体";
/// 合成器标题。
pub const T_VIDEO_GEN: &str = "视频生成";
/// 生成能力（`h3Capabilities` 的 fl2va 标签 + 未安装后缀）。
pub const T_CAPABILITY: &str = "首尾帧 · 待安装";
/// 高级按钮。
pub const T_ADVANCED: &str = "高级";
/// 已连接的 prompt 引用标签。
pub const T_ACTION_TEXT: &str = "动作描述";
/// 首/尾帧添加入口。
pub const T_FIRST_FRAME: &str = "首帧";
pub const T_LAST_FRAME: &str = "尾帧";
/// 合成器 textarea placeholder（fl2va）。
pub const T_PROMPT_PLACEHOLDER: &str = "描述画面、人物动作和镜头运动…";
/// 合成器提示（`compileH3Project` 缺描述时的错误）。
pub const T_HINT: &str = "请填写生成描述，或连接已填写的文字节点";
/// 生成参数。
pub const T_MODEL: &str = "MiniMax H3";
pub const T_ASPECT: &str = "16:9";
pub const T_RESOLUTION: &str = "768P";
pub const T_DURATION: &str = "时长";
pub const T_DURATION_VALUE: &str = "6";
pub const T_SECONDS: &str = "秒";
pub const T_MIN_DURATION: &str = "4s";
pub const T_MAX_DURATION: &str = "15s";
/// 提交按钮（未安装模型时 `准备模型`）。
pub const T_SUBMIT: &str = "准备模型";
/// 缩放控件。
pub const T_ZOOM: &str = "100";

/// 本屏用到的全部图标（测试保证 `assets/icons.json` 里存在且可被 Skia 解析）。
pub const ICONS_USED: &[&str] = &[
    "CircleHelp",
    "Moon",
    "Settings2",
    "UsersRound",
    "MessageCircleHeart",
    "Monitor",
    "Workflow",
    "Clapperboard",
    "ListChecks",
    "Plus",
    "Type",
    "Film",
    "Video",
    "CopyPlus",
    "Trash2",
    "ChevronDown",
    "SlidersHorizontal",
    "X",
    "Cpu",
    "Ratio",
    "Scan",
    "MousePointer2",
    "Hand",
    "Undo2",
    "Redo2",
    "Minus",
    "Check",
];

// ---------------------------------------------------------------------------
// 品牌图标（与其它屏幕共用同一份预缩放位图）
// ---------------------------------------------------------------------------

/// 品牌图标 26×26 设备像素位图（RGBA8，非预乘；Chromium 128→26 的双线性族缩放）。
pub(crate) fn brand_icon_rgba() -> &'static (u32, u32, Vec<u8>) {
    crate::settings_models::brand_icon_rgba()
}

// ---------------------------------------------------------------------------
// 画笔助手
// ---------------------------------------------------------------------------

/// 吸附后的逻辑矩形（外壳/浮层用：Chromium 对非合成层做整设备像素吸附）。
fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::from_egui(rect_px(x0, y0, x1, y1))
}

/// 合成层内的矩形：**不吸附**（节点/节点工具条/合成器落在半设备像素上）。
fn raw(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::ltrb(x0, y0, x1, y1)
}

/// 1 物理像素横线（外壳）。
fn hair_h(p: &mut Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    p.fill_rect(rect(x0, y, x1, y + HAIR), color);
}

/// 1 物理像素竖线（外壳）。
fn hair_v(p: &mut Painter, y0: f32, y1: f32, x: f32, color: Color32) {
    p.fill_rect(rect(x, y0, x + HAIR, y1), color);
}

/// lucide 图标：Chromium 对非合成层的 SVG paint offset 做整设备像素吸附。
fn icon(p: &mut Painter, name: &str, x: f32, y: f32, size: f32, color: Color32) {
    p.icon(name, snap(x), snap(y), size, color);
}

/// 合成层内的图标：不吸附（与边框/文字同处一个变换子树）。
fn icon_raw(p: &mut Painter, name: &str, x: f32, y: f32, size: f32, color: Color32) {
    p.icon(name, x, y, size, color);
}

/// 合成层内的不透明盒子：内填充 + 1 物理像素 even-odd 边框环带（Chromium 的
/// background-clip: padding-box + border 两次绘制在分数坐标下的等价物）。
fn layer_box(p: &mut Painter, r: RectF, corners: Corners, border: Color32, fill: Color32) {
    let inner = raw(r.x + HAIR, r.y + HAIR, r.right() - HAIR, r.bottom() - HAIR);
    let ic = Corners {
        tl: (corners.tl - HAIR).max(0.0),
        tr: (corners.tr - HAIR).max(0.0),
        br: (corners.br - HAIR).max(0.0),
        bl: (corners.bl - HAIR).max(0.0),
    };
    if inner.w > 0.0 && inner.h > 0.0 {
        p.fill_rrect(inner, ic, fill);
    }
    p.stroke_rrect(r, corners, HAIR, border);
}

/// 不透明卡片（外壳）：Chromium 对整设备像素对齐的边框/背景用两遍覆盖最准。
fn card(p: &mut Painter, r: RectF, corners: Corners, border: Color32, fill: Color32) {
    p.border_rrect_over(r, corners, HAIR, border, fill);
}

/// 绘制三次贝塞尔描边（React Flow 连线；SVG 默认 butt cap）。
fn stroke_bezier(
    p: &mut Painter,
    x0: f32,
    y0: f32,
    c1x: f32,
    c1y: f32,
    c2x: f32,
    c2y: f32,
    x1: f32,
    y1: f32,
    width: f32,
    color: Color32,
) {
    let d = p.dpi();
    let mut builder = PathBuilder::new();
    builder.move_to((x0 * d, y0 * d));
    builder.cubic_to((c1x * d, c1y * d), (c2x * d, c2y * d), (x1 * d, y1 * d));
    let path = builder.detach();
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(width * d);
    paint.set_color(skia_safe::Color::from_argb(
        color.a(),
        color.r(),
        color.g(),
        color.b(),
    ));
    p.canvas().draw_path(&path, &paint);
}

/// 一行文字（`line_top` 为行盒顶，`line_height` 为 CSS line-height）。
#[allow(clippy::too_many_arguments)]
fn text_line(
    p: &mut Painter,
    x: f32,
    line_top: f32,
    line_height: f32,
    s: &str,
    size: f32,
    weight: Weight,
    color: Color32,
) {
    p.text(
        x,
        baseline(line_top, line_height, size),
        s,
        size,
        weight,
        color,
    );
}

// ---------------------------------------------------------------------------
// 屏幕绘制（Skia GPU；1600×1000 逻辑像素）
// ---------------------------------------------------------------------------

/// 渲染「AI 创作画布」整屏（1600×1000 CSS 点 → 2000×1250 设备像素）。
///
/// 由 `skia_painter::live::SkiaHost` 在 eframe 的 `PaintCallback` 里调用；
/// 离屏验收入口是 `too-desktop-egui --skia-screen <out.png> --screen creation-canvas`。
pub fn draw(p: &mut Painter) {
    // ---- 画布底（React Flow 的 .generation-stage，裁剪在 workspace 内） ----
    draw_stage(p);
    draw_edges(p);
    draw_prompt_node(p);
    draw_generator_node(p);
    draw_output_node(p);
    draw_node_toolbar(p);
    draw_composer(p);
    draw_toolbars(p);
    draw_shell(p);
}

/// 舞台底：`generation-canvas` 填充 + React Flow 点阵。
///
/// 交互层（[`crate::creation_canvas_live`]）在真实工程数据与静态默认态不同时，
/// 会先用它清空舞台里的静态节点/合成器，再按视图模型重绘。
pub(crate) fn draw_stage(p: &mut Painter) {
    p.fill_rect(raw(224.0, 44.0, 1600.0, 976.0), c::GENERATION_CANVAS);
    draw_grid(p);
}

/// 舞台内的浮层工具条：左下画布工具条 + 右下缩放控件（不受节点层重绘影响）。
pub(crate) fn draw_toolbars(p: &mut Painter) {
    draw_canvas_toolbar(p);
    draw_view_tools(p);
}

/// 背景点阵：`<Background gap=22 size=1>`，pattern 平移 -11，圆心在 `11.5 + 22k`。
///
/// React Flow 的点阵是 SVG `<pattern>`（圆直径 1 CSS），在 125% 下落在半设备像素上；
/// Chromium 的 pattern 光栅覆盖率与 Skia 直接画圆不同（实测中心 0.58 vs 0.73，参考图
/// 向周围 8 个设备像素扩散、总面积相同）。这里按参考图反解**四种亚像素相位**的
/// 3×3 覆盖率（每种相位的像素值在整屏完全一致；见 `docs/pixel-ref/creation-canvas-report.md`），
/// 逐设备像素画实色块，做到点阵逐像素 0 差异。颜色为 `--generation-grid` 的规则被
/// `.react-flow__background-pattern.dots` 覆盖后的实际值 `#91919a`。
fn draw_grid(p: &mut Painter) {
    // 3×3 覆盖率增量（R=G；B 通道略高）：[r_delta, b_delta]
    const PHASE: [[[[u8; 2]; 3]; 3]; 4] = [
        // 索引 0：(k 偶, m 偶)
        [
            [[8, 7], [23, 24], [6, 6]],
            [[23, 24], [74, 77], [16, 17]],
            [[6, 6], [16, 17], [0, 0]],
        ],
        // 索引 1：(k 奇, m 偶)
        [
            [[21, 22], [12, 13], [2, 2]],
            [[70, 72], [39, 40], [5, 5]],
            [[17, 18], [5, 6], [0, 0]],
        ],
        // 索引 2：(k 偶, m 奇)
        [
            [[21, 22], [70, 72], [17, 18]],
            [[12, 13], [39, 40], [5, 6]],
            [[2, 2], [5, 5], [0, 0]],
        ],
        // 索引 3：(k 奇, m 奇)
        [
            [[65, 68], [38, 39], [5, 5]],
            [[38, 39], [16, 17], [2, 2]],
            [[5, 5], [2, 2], [0, 0]],
        ],
    ];
    for row in 0..42usize {
        let cy = 69.375 + 27.5 * row as f32;
        for col in 0..63usize {
            let cx = 294.375 + 27.5 * col as f32;
            let phase = PHASE[(col & 1) + 2 * (row & 1)];
            let x0 = cx.floor() as i32 - if col & 1 == 0 { 1 } else { 0 };
            let y0 = cy.floor() as i32 - if row & 1 == 0 { 1 } else { 0 };
            for (dy, line) in phase.iter().enumerate() {
                for (dx, d) in line.iter().enumerate() {
                    if d[0] == 0 && d[1] == 0 {
                        continue;
                    }
                    let x = x0 + dx as i32;
                    let y = y0 + dy as i32;
                    if x < 280 || x >= 2000 || y < 55 || y >= 1220 {
                        continue;
                    }
                    draw_device_px(p, x, y, Color32::from_rgb(25 + d[0], 25 + d[0], 28 + d[1]));
                }
            }
        }
    }
}

/// 画 1 设备像素实色块（点阵逐像素还原用；轴对齐、关 AA 保证恰好一个像素）。
fn draw_device_px(p: &mut Painter, x: i32, y: i32, color: Color32) {
    draw_device_rect(p, x, y, x + 1, y + 1, color);
}

/// 画设备像素矩形（`x1`/`y1` 为开区间；关 AA，边界恰好落在整设备像素）。
fn draw_device_rect(p: &mut Painter, x0: i32, y0: i32, x1: i32, y1: i32, color: Color32) {
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let mut paint = Paint::default();
    paint.set_anti_alias(false);
    paint.set_color(skia_safe::Color::from_argb(
        color.a(),
        color.r(),
        color.g(),
        color.b(),
    ));
    p.canvas().draw_rect(
        Rect::from_ltrb(x0 as f32, y0 as f32, x1 as f32, y1 as f32),
        &paint,
    );
}

/// 两条连线：prompt → 生成（选中目标，粉色）、生成 → 结果（灰色）。
fn draw_edges(p: &mut Painter) {
    // M481.2,230.8 C521,230.8 521,215.85 560.8,215.85
    stroke_bezier(
        p,
        481.2,
        230.8,
        521.0,
        230.8,
        521.0,
        215.85,
        560.8,
        215.85,
        1.25,
        c::GENERATION_HANDLE,
    );
    // M827.2,215.85 C859,215.85 859,230.85 890.8,230.85
    stroke_bezier(
        p,
        827.2,
        215.85,
        859.0,
        215.85,
        859.0,
        230.85,
        890.8,
        230.85,
        1.25,
        c::GENERATION_EDGE,
    );
}

/// 右侧「+」连接柄（14×14 SVG：canvas 底 + 1px edge 边 + Plus 图标）。
fn source_handle(p: &mut Painter, x: f32, y: f32) {
    let r = raw(x, y, x + 14.0, y + 14.0);
    layer_box(
        p,
        r,
        Corners::default(),
        c::GENERATION_EDGE,
        c::GENERATION_CANVAS,
    );
    icon_raw(p, "Plus", x, y, 14.0, c::TEXT_MUTED);
}

/// 左侧目标连接柄（伪元素 7×7 + 1px edge 边，外套 9×9）。
fn target_handle(p: &mut Painter, cx: f32, cy: f32) {
    let half = 4.5;
    layer_box(
        p,
        raw(cx - half, cy - half, cx + half, cy + half),
        Corners::default(),
        c::GENERATION_EDGE,
        c::GENERATION_CANVAS,
    );
}

/// 文字输入节点边框（div，分数位置：左右各 1 列、上下各 2 行，覆盖率见参考图）。
fn draw_prompt_body(p: &mut Painter) {
    const EDGE1: Color32 = Color32::from_rgb(40, 40, 43);
    const EDGE2: Color32 = Color32::from_rgb(42, 42, 46);
    const SIDE: Color32 = Color32::from_rgb(48, 48, 52);
    // 填充 + 边框（设备像素）
    draw_device_rect(p, 355, 227, 585, 350, c::GENERATION_NODE);
    draw_device_rect(p, 355, 227, 356, 350, SIDE);
    draw_device_rect(p, 584, 227, 585, 350, SIDE);
    draw_device_rect(p, 355, 227, 585, 228, EDGE1);
    draw_device_rect(p, 355, 228, 585, 229, EDGE2);
    draw_device_rect(p, 355, 348, 585, 349, EDGE2);
    draw_device_rect(p, 355, 349, 585, 350, EDGE1);
}

/// 视频生成节点边框（选中粉色；左右两列半覆盖，上下整行）。
fn draw_generator_body(p: &mut Painter) {
    const LEFT1: Color32 = Color32::from_rgb(136, 89, 105);
    const LEFT2: Color32 = Color32::from_rgb(138, 91, 108);
    const EDGE: Color32 = c::GENERATION_HANDLE;
    draw_device_rect(p, 717, 185, 1018, 355, c::GENERATION_NODE);
    draw_device_rect(p, 717, 185, 718, 355, LEFT1);
    draw_device_rect(p, 718, 185, 719, 355, LEFT2);
    draw_device_rect(p, 1016, 185, 1017, 355, LEFT2);
    draw_device_rect(p, 1017, 185, 1018, 355, LEFT1);
    draw_device_rect(p, 717, 185, 1018, 186, EDGE);
    draw_device_rect(p, 717, 354, 1018, 355, EDGE);
}

/// 生成结果节点边框（整数设备像素：整行/整列）。
fn draw_output_body(p: &mut Painter) {
    const SIDE: Color32 = Color32::from_rgb(48, 48, 52);
    draw_device_rect(p, 1130, 215, 1390, 362, c::GENERATION_NODE);
    draw_device_rect(p, 1130, 215, 1131, 362, SIDE);
    draw_device_rect(p, 1389, 215, 1390, 362, SIDE);
    draw_device_rect(p, 1130, 215, 1390, 216, SIDE);
    draw_device_rect(p, 1130, 361, 1390, 362, SIDE);
}

/// 节点工具条边框（两行/两列低覆盖率）。
fn draw_toolbar_body(p: &mut Painter) {
    const T1: Color32 = Color32::from_rgb(33, 33, 36);
    const T2: Color32 = Color32::from_rgb(45, 45, 49);
    const B1: Color32 = Color32::from_rgb(39, 39, 42);
    const B2: Color32 = Color32::from_rgb(44, 44, 48);
    draw_device_rect(p, 812, 101, 923, 140, c::PANEL);
    draw_device_rect(p, 812, 101, 813, 140, T1);
    draw_device_rect(p, 813, 101, 814, 140, T2);
    draw_device_rect(p, 921, 101, 922, 140, B1);
    draw_device_rect(p, 922, 101, 923, 140, B2);
    draw_device_rect(p, 812, 101, 923, 102, T1);
    draw_device_rect(p, 812, 102, 923, 103, T2);
    draw_device_rect(p, 812, 138, 923, 139, B1);
    draw_device_rect(p, 812, 139, 923, 140, B2);
}

/// 文字输入节点（184×125.6）。
fn draw_prompt_node(p: &mut Painter) {
    draw_prompt_body(p);
    icon_raw(p, "Type", 284.0, 161.5, 13.0, c::TEXT_SECONDARY);
    text_line(
        p,
        303.0,
        159.0,
        18.0,
        T_PROMPT,
        12.0,
        Weight::Medium,
        c::TEXT_SECONDARY,
    );
    text_line(
        p,
        298.8,
        195.8,
        22.2,
        T_PROMPT_EMPTY,
        12.0,
        Weight::Regular,
        c::TEXT_FAINT,
    );
    source_handle(p, 474.2, 223.8);
}

/// 视频生成节点（240 宽；选中态：粉色边框 + 右下补角 + 粉字 + 参考数）。
fn draw_generator_node(p: &mut Painter) {
    draw_generator_body(p);
    icon_raw(p, "Film", 574.0, 127.5, 13.0, c::TEXT);
    text_line(
        p,
        593.0,
        125.0,
        18.0,
        T_GENERATOR,
        12.0,
        Weight::Medium,
        c::TEXT,
    );
    // .canvas-media-empty：22px 图标（stroke-width 1.2）+ 8 gap + 11px 标签
    icon_raw_stroked(p, "Film", 683.0, 192.6, 22.0, 1.2, c::TEXT_FAINT);
    text_line(
        p,
        677.5,
        222.6,
        16.5,
        T_EMPTY,
        11.0,
        Weight::Regular,
        c::TEXT_FAINT,
    );
    // footer 第二个 span 右对齐到节点右缘
    text_line(
        p,
        772.413,
        287.45,
        16.5,
        T_REFERENCES,
        11.0,
        Weight::Regular,
        c::TEXT_FAINT,
    );
    // 选中补角（5×5 内容 + 1px 边框，right/bottom:-3，落在 padding-box 外）
    layer_box(
        p,
        raw(809.6, 279.3, 816.2, 285.9),
        Corners::default(),
        c::GENERATION_HANDLE,
        c::GENERATION_NODE,
    );
    target_handle(p, 560.8, 215.85);
    source_handle(p, 820.2, 208.85);
}

/// 生成结果节点（208 宽）。
fn draw_output_node(p: &mut Painter) {
    draw_output_body(p);
    icon_raw(p, "Video", 904.0, 151.5, 13.0, c::TEXT_SECONDARY);
    text_line(
        p,
        923.0,
        149.0,
        18.0,
        T_OUTPUT,
        12.0,
        Weight::Medium,
        c::TEXT_SECONDARY,
    );
    icon_raw_stroked(p, "Video", 997.0, 207.6, 22.0, 1.2, c::TEXT_FAINT);
    text_line(
        p,
        991.5,
        237.6,
        16.5,
        T_EMPTY,
        11.0,
        Weight::Regular,
        c::TEXT_FAINT,
    );
    target_handle(p, 890.8, 230.85);
    source_handle(p, 1118.2, 223.85);
}

/// 自定义描边宽度的图标（`.canvas-media-empty svg{stroke-width:1.2}`）。
fn icon_raw_stroked(
    p: &mut Painter,
    name: &str,
    x: f32,
    y: f32,
    size: f32,
    stroke_width: f32,
    color: Color32,
) {
    p.icon_stroked(name, x, y, size, stroke_width, color);
}

/// 选中节点的浮动工具条（变体 / 删除）。
fn draw_node_toolbar(p: &mut Painter) {
    draw_toolbar_body(p);
    icon_raw(p, "CopyPlus", 660.0, 90.2, 13.0, c::TEXT);
    text_line(
        p,
        678.0,
        88.45,
        16.5,
        T_VARIANT,
        11.0,
        Weight::Regular,
        c::TEXT,
    );
    icon_raw(p, "Trash2", 715.0, 90.2, 13.0, c::TEXT);
}

/// 生成合成器（节点下方的 NodeToolbar，480×342.4）。
fn draw_composer(p: &mut Painter) {
    draw_composer_frame(p);

    // ---- header ----
    text_line(
        p,
        470.8,
        339.8,
        18.0,
        T_VIDEO_GEN,
        12.0,
        Weight::Medium,
        c::TEXT,
    );
    // generation-capability 的 border-left（1px = 0.8 CSS）
    p.fill_rect(raw(525.8, 334.8, 526.6, 362.8), c::LINE_STRONG);
    text_line(
        p,
        541.4,
        339.8,
        18.0,
        T_CAPABILITY,
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    icon_raw(p, "ChevronDown", 638.788, 342.8, 12.0, c::TEXT_MUTED);
    icon_raw(
        p,
        "SlidersHorizontal",
        872.4,
        341.8,
        14.0,
        c::TEXT_SECONDARY,
    );
    text_line(
        p,
        892.4,
        340.55,
        16.5,
        T_ADVANCED,
        11.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );

    // ---- 引用缩略图（prompt） ----
    let reference = raw(470.8, 374.8, 534.8, 438.8);
    layer_box(p, reference, Corners::default(), c::LINE, c::FIELD);
    icon_raw(p, "Type", 492.8, 389.8, 20.0, c::TEXT_MUTED);
    p.fill_rect(raw(474.6, 417.0, 524.6, 435.0), c::PANEL);
    text_line(
        p,
        477.6,
        418.0,
        16.0,
        T_ACTION_TEXT,
        11.0,
        Weight::Regular,
        c::TEXT,
    );
    // 关闭按钮（button 元素：背景是 8px 圆角，绘制盒落在半设备像素）
    p.fill_rrect(raw(512.4, 378.0, 532.4, 398.0), Corners::all(8.0), c::PANEL);
    icon_raw(p, "X", 516.0, 381.6, 12.0, c::TEXT_SECONDARY);

    // ---- 首帧 / 尾帧 添加按钮（1px dashed；button 的绘制盒在垂直方向吸附） ----
    for (x, label) in [(542.8, T_FIRST_FRAME), (614.8, T_LAST_FRAME)] {
        dashed_add_button(p, x);
        let icon_x = if label == T_FIRST_FRAME { 568.3 } else { 640.3 };
        icon_raw(p, "Plus", icon_x, 389.55, 13.0, c::TEXT_MUTED);
        let text_x = if label == T_FIRST_FRAME { 563.8 } else { 635.8 };
        text_line(
            p,
            text_x,
            407.55,
            16.5,
            label,
            11.0,
            Weight::Regular,
            c::TEXT_MUTED,
        );
    }

    // ---- textarea placeholder + 原生 resize 角 ----
    text_line(
        p,
        470.8,
        458.8,
        22.1,
        T_PROMPT_PLACEHOLDER,
        13.0,
        Weight::Regular,
        c::TEXT_FAINT,
    );
    // Chromium 的 resize 角：深色斜线 + 1px 浅色斜线（用户缩放 textarea 用）
    p.line(
        915.2,
        528.8,
        909.6,
        534.4,
        0.8,
        Color32::from_rgb(0x0e, 0x0e, 0x10),
    );
    p.line(
        915.2,
        530.4,
        910.4,
        534.4,
        0.8,
        Color32::from_rgb(0xa7, 0xa7, 0xa9),
    );
    p.line(
        914.8,
        534.4,
        914.0,
        534.4,
        0.8,
        Color32::from_rgb(0xa7, 0xa7, 0xa9),
    );

    // ---- 错误提示 ----
    text_line(
        p,
        470.8,
        544.8,
        18.0,
        T_HINT,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // ---- 底栏：上边框 + 参数行 + 时长行 ----
    p.fill_rect(raw(470.8, 570.8, 917.2, 571.6), c::LINE);

    icon_raw(p, "Cpu", 475.6, 588.6, 14.0, c::TEXT_MUTED);
    text_line(
        p,
        493.6,
        586.6,
        18.0,
        T_MODEL,
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    icon_raw(p, "ChevronDown", 636.688, 589.6, 12.0, c::TEXT_MUTED);
    p.fill_rect(raw(659.487, 579.6, 660.287, 611.6), c::LINE);
    icon_raw(p, "Ratio", 671.088, 588.6, 14.0, c::TEXT_MUTED);
    text_line(
        p,
        689.088,
        586.6,
        18.0,
        T_ASPECT,
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    icon_raw(p, "ChevronDown", 716.413, 589.6, 12.0, c::TEXT_MUTED);
    p.fill_rect(raw(739.213, 579.6, 740.013, 611.6), c::LINE);
    icon_raw(p, "Scan", 750.813, 588.6, 14.0, c::TEXT_MUTED);
    text_line(
        p,
        768.813,
        586.6,
        18.0,
        T_RESOLUTION,
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    icon_raw(p, "ChevronDown", 800.4, 589.6, 12.0, c::TEXT_MUTED);

    // 提交（primary 圆角按钮；button 的绘制盒吸附到半设备像素）
    p.fill_rrect(
        raw(827.6, 580.0, 917.2, 612.0),
        Corners::all(8.0),
        c::PRIMARY_BG,
    );
    icon_raw(p, "Settings2", 838.2, 588.6, 14.0, c::PRIMARY_TEXT);
    text_line(
        p,
        858.2,
        586.6,
        18.0,
        T_SUBMIT,
        12.0,
        Weight::Medium,
        c::PRIMARY_TEXT,
    );

    // 时长
    text_line(
        p,
        470.8,
        624.4,
        16.5,
        T_DURATION,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    text_line(
        p,
        500.275,
        623.6,
        18.0,
        T_DURATION_VALUE,
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    text_line(
        p,
        506.938,
        624.4,
        16.5,
        " 秒",
        11.0,
        Weight::Regular,
        c::TEXT,
    );
    text_line(
        p,
        532.413,
        624.35,
        16.5,
        T_MIN_DURATION,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    text_line(
        p,
        899.838,
        624.35,
        16.5,
        T_MAX_DURATION,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    // 轨道与滑块由 Chromium 的原生 range 控件绘制：轨道吸附到整设备像素行
    // (789..792)，滑块同样落在半设备像素边界（763.5..776.5）。
    p.fill_rect(raw(550.816, 631.2, 893.216, 634.4), c::LINE_STRONG);
    p.fill_rect(raw(610.8, 626.4, 621.2, 640.0), c::PINK);
}

/// 合成器的外框：Chromium 在这个分数位置的 div 上画出的 1px 边框不是对称 AA，
/// 而是「外侧 39/39/43 + 内侧 50/50/56」两列（左右）与整行 65/65/73（上下）。
/// 这里按参考图逐设备像素复刻（div 的 border/background 精确到 1 级）。
fn draw_composer_frame(p: &mut Painter) {
    const OUTER: Color32 = Color32::from_rgb(39, 39, 43);
    const INNER: Color32 = Color32::from_rgb(50, 50, 56);
    const EDGE: Color32 = Color32::from_rgb(65, 65, 73);
    // 内部（padding box）
    draw_device_rect(p, 569, 401, 1166, 827, c::PANEL);
    // 上下边框（整行）
    draw_device_rect(p, 568, 400, 1167, 401, EDGE);
    draw_device_rect(p, 568, 827, 1167, 828, EDGE);
    // 四角
    draw_device_px(p, 567, 400, OUTER);
    draw_device_px(p, 1167, 400, OUTER);
    draw_device_px(p, 567, 827, OUTER);
    draw_device_px(p, 1167, 827, OUTER);
    // 左右边框（两列不对称覆盖率）
    draw_device_rect(p, 567, 401, 568, 827, OUTER);
    draw_device_rect(p, 568, 401, 569, 827, INNER);
    draw_device_rect(p, 1166, 401, 1167, 827, INNER);
    draw_device_rect(p, 1167, 401, 1168, 827, OUTER);
}

/// 「首帧 / 尾帧」虚线按钮：button 的绘制盒水平方向保持 678.5..758.5（半设备像素），
/// 垂直方向吸附成 469..549 整设备像素；虚线为 4 设备基准段 + 1 设备间隔、圆角 8 CSS。
fn dashed_add_button(p: &mut Painter, x_css: f32) {
    let dpi = p.dpi();
    let x0 = x_css * dpi; // 678.5
    let x1 = (x_css + 64.0) * dpi; // 758.5
    let y0 = snap(374.8) * dpi; // 469
    let y1 = snap(438.8) * dpi; // 549
    let inset = 0.5; // 半设备像素（边框中心线）
    let radius = 8.0 * dpi - inset;
    let r = Rect::from_ltrb(x0 + inset, y0 + inset, x1 - inset, y1 - inset);
    let max_r = r.width().min(r.height()) / 2.0;
    let v = Vector::new(radius.clamp(0.0, max_r), radius.clamp(0.0, max_r));
    let rr = RRect::new_rect_radii(r, &[v, v, v, v]);
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(1.0);
    paint.set_stroke_cap(skia_safe::PaintCap::Butt);
    paint.set_color(skia_safe::Color::from_argb(
        c::LINE_STRONG.a(),
        c::LINE_STRONG.r(),
        c::LINE_STRONG.g(),
        c::LINE_STRONG.b(),
    ));
    if let Some(effect) = PathEffect::dash(&[4.0, 1.0], 0.0) {
        paint.set_path_effect(effect);
    }
    let mut builder = PathBuilder::new();
    builder.add_rrect(&rr, PathDirection::CW, None);
    p.canvas().draw_path(&builder.detach(), &paint);
}

/// 左下角画布工具条（添加/选择/平移/撤销/重做/连线/帮助）。
fn draw_canvas_toolbar(p: &mut Painter) {
    card(
        p,
        rect(244.0, 924.4, 486.6, 960.0),
        Corners::default(),
        c::LINE,
        c::PANEL,
    );
    // 添加节点
    p.fill_rrect(
        rect(247.8, 928.2, 275.8, 956.2),
        Corners::all(8.0),
        c::PRIMARY_BG,
    );
    icon(p, "Plus", 253.3, 933.7, 17.0, c::PRIMARY_TEXT);
    hair_v(p, 934.7, 949.7, 280.8, c::LINE);
    // 选择（active）
    p.fill_rrect(
        rect(286.8, 928.2, 314.8, 956.2),
        Corners::all(8.0),
        c::ACCENT_WASH,
    );
    icon(p, "MousePointer2", 293.3, 934.7, 15.0, c::ACCENT_TEXT);
    icon(p, "Hand", 323.3, 934.7, 15.0, c::TEXT);
    hair_v(p, 934.7, 949.7, 349.8, c::LINE);
    // 撤销/重做：disabled（opacity .38）
    p.set_opacity(0.38);
    icon(p, "Undo2", 362.8, 935.2, 14.0, c::TEXT);
    icon(p, "Redo2", 392.8, 935.2, 14.0, c::TEXT);
    p.set_opacity(1.0);
    // 显示连线（active）
    p.fill_rrect(
        rect(415.8, 928.2, 443.8, 956.2),
        Corners::all(8.0),
        c::ACCENT_WASH,
    );
    icon(p, "Workflow", 422.8, 935.2, 14.0, c::ACCENT_TEXT);
    hair_v(p, 934.7, 949.7, 448.8, c::LINE);
    icon(p, "CircleHelp", 461.3, 934.7, 15.0, c::TEXT);
}

/// 右下角缩放控件（− 100% + / 适应全部节点）。
fn draw_view_tools(p: &mut Painter) {
    card(
        p,
        rect(1442.4, 925.4, 1585.0, 961.0),
        Corners::default(),
        c::LINE,
        c::PANEL,
    );
    icon(p, "Minus", 1453.2, 936.2, 14.0, c::TEXT);
    text_line(
        p,
        1479.963,
        934.95,
        16.5,
        T_ZOOM,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    text_line(
        p,
        1498.287,
        934.95,
        16.5,
        "%",
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    icon(p, "Plus", 1521.2, 936.2, 14.0, c::TEXT);
    hair_v(p, 935.7, 950.7, 1547.2, c::LINE);
    icon(p, "Scan", 1560.2, 936.2, 14.0, c::TEXT);
}

// ---------------------------------------------------------------------------
// 外壳（appbar / sidebar / footer）
// ---------------------------------------------------------------------------

/// 整屏外壳：顶栏（项目名 + 保存状态 + 工具组）、侧栏（AI 创作 active + 项目列表）、底栏。
fn draw_shell(p: &mut Painter) {
    p.fill_rect(rect(0.0, 0.0, 1600.0, 44.0), c::SHELL);
    p.fill_rect(rect(0.0, 44.0, 224.0, 1000.0), c::SHELL);
    p.fill_rect(rect(0.0, 976.0, 1600.0, 1000.0), c::SHELL);
    hair_h(p, 0.0, 1600.0, 43.2, c::LINE);
    hair_v(p, 44.0, 1000.0, 223.2, c::LINE);
    draw_appbar(p);
    draw_sidebar(p);
}

/// 顶栏：wordmark + 项目名输入 + 保存状态 + 右侧工具组。
fn draw_appbar(p: &mut Painter) {
    let (tw, th, rgba) = brand_icon_rgba();
    p.image_rgba(rect(30.19, 11.1, 51.19, 32.1), *tw, *th, rgba, 1.0);
    p.text_spaced(
        58.19,
        baseline(15.1, 13.0, 13.0),
        T_WORDMARK,
        13.0,
        Weight::Wordmark,
        c::TEXT,
        -0.4,
    );
    p.fill_rect(rect(127.8, 24.1, 131.8, 28.1), c::PINK);

    // 项目名输入（#workspace-title 里的 portal；无边框，12px/500）
    p.text(
        164.0,
        baseline(13.4, 18.0, 12.0),
        T_PROJECT,
        12.0,
        Weight::Medium,
        c::TEXT,
    );
    // 保存状态按钮：Check 12 + 6 gap + 11px 文本
    icon(p, "Check", 387.0, 15.6, 12.0, c::TEXT_MUTED);
    text_line(
        p,
        405.0,
        13.35,
        16.5,
        T_SAVED,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    hair_v(p, 13.6, 29.6, 1347.0, c::LINE);
    icon(p, "CircleHelp", 1365.5, 14.1, 15.0, c::TEXT_MUTED);
    icon(p, "Moon", 1398.0, 14.6, 14.0, c::TEXT_MUTED);
    icon(p, "Settings2", 1430.0, 14.6, 14.0, c::TEXT_MUTED);
    p.fill_rect(rect(1444.0, 11.6, 1447.0, 14.6), c::WARNING);
}

/// 侧栏：主导航（AI 创作 active + 焦点环）、项目列表、底栏。
fn draw_sidebar(p: &mut Painter) {
    let icons = [
        "UsersRound",
        "MessageCircleHeart",
        "Monitor",
        "Workflow",
        "Clapperboard",
    ];
    for (i, label) in SIDEBAR_NAV.iter().enumerate() {
        let y = 58.0 + 42.0 * i as f32;
        let active = i == 3;
        if active {
            p.fill_rrect(rect(9.0, y, 214.2, y + 38.0), Corners::all(8.0), c::HOVER);
            // outline: 2px solid var(--focus); outline-offset: 2px → 圆角 8+3.2、环带 1.6 CSS
            p.stroke_rrect(
                rect(5.8, y - 3.2, 217.4, y + 41.2),
                Corners::all(11.2),
                1.6,
                c::FOCUS,
            );
        }
        let icon_c = if active {
            c::ACCENT_TEXT
        } else {
            c::TEXT_SECONDARY
        };
        let label_c = if active { c::TEXT } else { c::TEXT_SECONDARY };
        icon(p, icons[i], 19.0, y + 11.0, 16.0, icon_c);
        text_line(
            p,
            45.0,
            y + 9.25,
            19.5,
            label,
            13.0,
            Weight::Regular,
            label_c,
        );
    }

    // 项目列表
    text_line(
        p,
        19.0,
        285.2,
        32.0,
        T_PROJECTS,
        11.0,
        Weight::Regular,
        c::TEXT_FAINT,
    );
    icon(p, "Plus", 184.2, 295.5, 13.0, c::TEXT_SECONDARY);
    p.fill_rrect(rect(9.0, 324.0, 214.2, 357.0), Corners::all(8.0), c::HOVER);
    icon(p, "Workflow", 19.0, 333.5, 14.0, c::TEXT);
    text_line(
        p,
        43.0,
        331.5,
        18.0,
        T_PROJECT,
        12.0,
        Weight::Regular,
        c::TEXT,
    );

    // 底栏
    icon(p, "ListChecks", 19.0, 907.0, 15.0, c::TEXT_SECONDARY);
    text_line(
        p,
        44.0,
        905.5,
        18.0,
        SIDEBAR_BOTTOM[0],
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );
    icon(p, "Settings2", 19.0, 940.0, 15.0, c::TEXT_SECONDARY);
    text_line(
        p,
        44.0,
        938.5,
        18.0,
        SIDEBAR_BOTTOM[1],
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );
    p.fill_circle(200.7, 947.5, 3.5, c::WARNING);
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
        let raw_json = std::fs::read_to_string(path).expect("读取 docs/theme.json");
        let v: serde_json::Value = serde_json::from_str(&raw_json).expect("theme.json 可解析");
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
            ("field", c::FIELD),
            ("hover", c::HOVER),
            ("text", c::TEXT),
            ("textSecondary", c::TEXT_SECONDARY),
            ("textMuted", c::TEXT_MUTED),
            ("textFaint", c::TEXT_FAINT),
            ("line", c::LINE),
            ("lineStrong", c::LINE_STRONG),
            ("primaryBg", c::PRIMARY_BG),
            ("primaryText", c::PRIMARY_TEXT),
            ("accentText", c::ACCENT_TEXT),
            ("accentWash", c::ACCENT_WASH),
            ("pink", c::PINK),
            ("focus", c::FOCUS),
            ("warning", c::WARNING),
            ("generationCanvas", c::GENERATION_CANVAS),
            ("generationGrid", c::GENERATION_GRID),
            ("generationNode", c::GENERATION_NODE),
            ("generationHandle", c::GENERATION_HANDLE),
            ("generationEdge", c::GENERATION_EDGE),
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
        assert_eq!(T_PROJECT, "新的创作");
        assert_eq!(T_PROMPT_EMPTY, "描述人物、动作和镜头");
        assert_eq!(T_OUTPUT, "生成结果");
        assert_eq!(T_REFERENCES, "1 个参考");
        assert_eq!(T_VARIANT, "变体");
        assert_eq!(T_VIDEO_GEN, "视频生成");
        assert_eq!(T_ADVANCED, "高级");
        assert_eq!(T_ACTION_TEXT, "动作描述");
        assert_eq!(T_PROMPT_PLACEHOLDER, "描述画面、人物动作和镜头运动…");
        assert_eq!(T_HINT, "请填写生成描述，或连接已填写的文字节点");
        assert_eq!(T_SUBMIT, "准备模型");
        // ui-spec §3.6 的生成能力标签（fl2va）
        assert!(T_CAPABILITY.starts_with("首尾帧"));
        // 侧栏导航与底栏逐字来自 §3.0
        assert_eq!(SIDEBAR_NAV[3], "AI 创作");
        assert_eq!(SIDEBAR_BOTTOM, &["任务中心", "设置"]);
    }

    #[test]
    fn icons_present_and_parse() {
        let raw_json = include_str!("../assets/icons.json");
        let value: serde_json::Value = serde_json::from_str(raw_json).expect("icons.json 可解析");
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

    /// 无 GPU 的冒烟：CPU 光栅 1:1 跑完整屏，检查关键色块落点。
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
        assert_eq!(at(5, 5), [0x14, 0x14, 0x16], "顶栏 SHELL");
        assert_eq!(at(5, 800), [0x14, 0x14, 0x16], "侧栏 SHELL");
        assert_eq!(at(1500, 700), [0x19, 0x19, 0x1c], "画布 GENERATION_CANVAS");
        assert_eq!(at(900, 300), [0x24, 0x24, 0x27], "生成节点 GENERATION_NODE");
        assert_eq!(at(330, 1170), [0xf0, 0x8a, 0xa8], "添加节点 PRIMARY_BG");
        assert_eq!(at(600, 700), [0x24, 0x24, 0x27], "合成器 PANEL");
        assert_eq!(at(1000, 1240), [0x14, 0x14, 0x16], "底栏 SHELL");
    }
}
