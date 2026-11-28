//! 「演出工作室 · 编辑器（时间线）」屏幕的像素级复刻（`page='editor'`，`Editor` +
//! `editor.css`）。
//!
//! 规范来源：`docs/ui-spec.md` §3.5（几何+逐字文案）与 `docs/theme.json`；几何/文案逐项
//! 对照 Electron 原版实测（`apps/desktop-egui/out/show-editor-dom.json`，参考图
//! `docs/pixel-ref/show-editor-dark.png`，2000×1250 设备像素 = 1600×1000 CSS @125%）。
//!
//! **参考图状态（如实记录）**：开源仓库不含内置演出视频，本机也没有可用的原生桌面交互
//! 运行器（`desktop.layout` 失败）。采集脚本通过原版 UI「新建演出」创建空白草稿进入
//! 编辑器，得到确定性的空时间线状态（1 个「显示桌面」瞬时动作、8.00 秒、无背景视频）；
//! 采集时只把环境错误提示替换成设计文案（错误浮层是 `position:absolute`，移除不引起回流），
//! 其余像素均为原版实拍（见 `docs/pixel-ref/show-editor-report.md` §2）。
//!
//! 坐标系：1 逻辑点 = 1 CSS 像素；窗口 1600×1000。矩形/边框边缘按 Chromium 的像素吸附
//! 写入（多数 1px CSS 边框在 125% 下占 1 物理像素），文字基线用 `pixels::baseline`
//! （Blink 行盒公式），文字 x 不吸附（Chromium 保留分数设备像素）。
//!
//! 预览列 `.sequence-preview` 是**中性显示器色板**（`themes.css` 里覆盖了 15 个令牌：
//! canvas #151515 / panel #202020 / line-strong #66665e / text #ececea …），不能混用
//! 应用外壳的 Studio v6 令牌——本模块用 `pv::` 前缀单独定义。
//!
//! 字重：原版变量字体按 CSS 数值插值，本屏有 12px/13px 的 `font-weight:550` 文本；
//! `skia_painter::fonts` 为此新增了 550 静态实例（`Weight::SemiBold550`）。
//!
//! 禁用控件：CSS `opacity:.38` 是**整层合成**（不是逐图元乘 alpha），且 Chromium 对
//! 非不透明层上的文字关闭 LCD 亚像素抗锯齿。本模块按下式预先合成：
//! `层内底色 composite = blend(bg, under, .38)`、`最终墨色 = blend(ink, under, .38)`，
//! 文字用灰度 AA 画在合成底色上；对覆盖率 c 的像素恰好等价于
//! `0.38*(c*ink + (1-c)*bg) + 0.62*under`。

use egui::Color32;
use skia_safe::font::Edging;

use crate::pixels::{baseline, rect_px, snap, HAIR};
use crate::skia_painter::fonts::{TextConfig, Weight};
use crate::skia_painter::painter::{Corners, Painter, RectF};

// ---------------------------------------------------------------------------
// 设计令牌（docs/theme.json / themes.css，Studio v6 深色）
// ---------------------------------------------------------------------------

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
    /// `--editor-panel`
    pub const EDITOR_PANEL: Color32 = Color32::from_rgb(0x20, 0x20, 0x23);
    /// `--editor-panel-header`
    pub const EDITOR_HEADER: Color32 = Color32::from_rgb(0x29, 0x29, 0x2d);
    /// `--editor-panel-footer`
    pub const EDITOR_FOOTER: Color32 = Color32::from_rgb(0x24, 0x24, 0x27);
    /// `--editor-control-line`
    pub const EDITOR_CONTROL_LINE: Color32 = Color32::from_rgb(0x41, 0x41, 0x49);
    /// `--accent-text`
    pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0xf5, 0xa3, 0xbc);
    /// `--accent-wash`
    pub const ACCENT_WASH: Color32 = Color32::from_rgb(0x35, 0x25, 0x2e);
    /// `--accent-line`
    pub const ACCENT_LINE: Color32 = Color32::from_rgb(0xa1, 0x63, 0x79);
    /// `--accent-ink`
    pub const ACCENT_INK: Color32 = Color32::from_rgb(0x26, 0x16, 0x1e);
    /// `--pink`
    pub const PINK: Color32 = Color32::from_rgb(0xe8, 0x71, 0x91);
    /// `--blue-text`
    pub const BLUE_TEXT: Color32 = Color32::from_rgb(0x7e, 0xce, 0xf4);
    /// `--primary-bg`
    pub const PRIMARY_BG: Color32 = Color32::from_rgb(0xf0, 0x8a, 0xa8);
    /// `--primary-text`
    pub const PRIMARY_TEXT: Color32 = Color32::from_rgb(0x2a, 0x15, 0x20);
    /// `--warning`
    pub const WARNING: Color32 = Color32::from_rgb(0xf3, 0xd1, 0x5a);
    /// `--track-window-bg`
    pub const TRACK_WINDOW_BG: Color32 = Color32::from_rgb(0x30, 0x43, 0x4a);
    /// `--track-window-line`
    pub const TRACK_WINDOW_LINE: Color32 = Color32::from_rgb(0x69, 0x88, 0x95);
    /// `--track-window-text`
    pub const TRACK_WINDOW_TEXT: Color32 = Color32::from_rgb(0xd4, 0xe6, 0xec);
}

/// 预览列（`.sequence-preview`）的中性显示器色板覆盖。
#[allow(missing_docs)]
pub mod pv {
    use egui::Color32;
    /// `--canvas`（预览内）
    pub const CANVAS: Color32 = Color32::from_rgb(0x15, 0x15, 0x15);
    /// `--panel`（预览内）
    pub const PANEL: Color32 = Color32::from_rgb(0x20, 0x20, 0x20);
    /// `--field`（预览内）
    pub const FIELD: Color32 = Color32::from_rgb(0x29, 0x29, 0x29);
    /// `--editor-control`（预览内）
    pub const CONTROL: Color32 = Color32::from_rgb(0x30, 0x30, 0x30);
    /// `--editor-control-line`（预览内）
    pub const CONTROL_LINE: Color32 = Color32::from_rgb(0x5f, 0x5f, 0x59);
    /// `--text`（预览内）
    pub const TEXT: Color32 = Color32::from_rgb(0xec, 0xec, 0xea);
    /// `--text-muted`（预览内）
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(0xaa, 0xaa, 0xa4);
    /// `--line-strong`（预览内）
    pub const LINE_STRONG: Color32 = Color32::from_rgb(0x66, 0x66, 0x5e);
    /// `--accent-text`（预览内）
    pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0xf1, 0xb0, 0xc5);
}

// ---------------------------------------------------------------------------
// 文案（逐字来自 docs/ui-spec.md §3.5）
// ---------------------------------------------------------------------------

/// 顶栏字标。
pub const T_WORDMARK: &str = "TooDesktop";
/// 草稿名（新建演出的默认名；参考图即此状态）。
pub const T_DRAFT_NAME: &str = "新的桌面演出";
/// 自动保存状态。
pub const T_AUTOSAVE: &str = "已自动保存";
/// 顶栏返回。
pub const T_LIBRARY_BACK: &str = "作品库";
/// 顶栏发布。
pub const T_PUBLISH: &str = "发布";

/// 侧栏主导航。
pub const SIDEBAR_NAV: &[&str] = &["角色", "聊天", "我的壁纸", "AI 创作", "演出工作室"];
/// 侧栏底部。
pub const T_TASKS: &str = "任务中心";
pub const T_SETTINGS: &str = "设置";
/// 演出导航。
pub const T_EVENTS_HEADING: &str = "桌面演出";
pub const T_LIBRARY_ENTRY: &str = "作品与草稿";
pub const T_RECENT_HEADING: &str = "最近编辑";
pub const T_RECENT_COUNT: &str = "1 个作品";
/// 最近编辑条目副文本（参考图采集时刻）。
pub const T_RECENT_META: &str = "草稿 · 11/28 16:25";

/// 素材库 tab。
pub const LIBRARY_TABS: &[&str] = &["动作", "素材", "对象"];
/// 动作分类。
pub const ACTION_CATEGORIES: &[&str] = &["图标", "力场", "窗口", "桌面", "鼠标"];
/// 图标动画工具。
pub const ACTION_TOOLS: &[&str] = &["向外炸开", "自由下落", "轻盈漂浮", "自定义"];
pub const T_ICON_ANIMATION: &str = "图标动画";
pub const T_INSERT_AT: &str = "插入位置";
pub const T_INSERT_TIME: &str = "00:00.00";
pub const T_STARTER_SUMMARY: &str = "示例编排";
pub const T_STARTER_TITLE: &str = "图标依次落下，再回到原位";
pub const T_STARTER_DESC: &str = "自动安排显示桌面、掉落和恢复。";
pub const T_STARTER_APPLY: &str = "应用示例编排";

/// 预览头。
pub const T_PREVIEW: &str = "演出预览";
pub const T_STAGE_PRIMARY: &str = "主屏幕";
pub const T_RECORD: &str = "录制鼠标";
pub const T_VIEW: &str = "查看";
pub const T_EDIT_TARGET: &str = "编辑目标";
pub const T_NO_VIDEO: &str = "时间线暂无视频";
pub const T_PICK_LIBRARY: &str = "从素材库选择";
pub const T_SELECTED: &str = "所选";
pub const T_STAGE_NOTE: &str = "仅预览 · 不操作真实桌面";

/// 属性面板。
pub const T_INSPECTOR_SETTINGS: &str = "演出设置";
pub const T_CHOOSE_MEDIA: &str = "选择视频素材";
pub const T_MANAGE_CLIPS: &str = "管理视频片段";
pub const T_TOTAL_DURATION: &str = "演出总时长";
pub const T_DURATION_VALUE: &str = "8.00 秒 · 按内容结束";
pub const T_DURATION_HELP: [&str; 2] = ["无固定时长上限。视频与动作之后可添加收尾时", "间。"];
pub const T_TAIL: &str = "收尾时间";
pub const T_TAIL_HELP: [&str; 2] = [
    "内容结束后继续保持画面和图标状态；不会强制",
    "物理图标归位。",
];
pub const T_GAP_FILL: &str = "无视频时的画面";
pub const T_GAP_BLACK: &str = "黑场";
pub const T_GAP_HELP: [&str; 2] = [
    "作用于片段间空隙和动作尾段；首段之前没有末",
    "帧时显示黑场。",
];
pub const T_FIT: &str = "画面适配";
pub const T_FIT_COVER: &str = "铺满主屏幕";
pub const T_MUTE: &str = "视频静音";
pub const T_PLAYBACK_TITLE: &str = "按时间线显示桌面";
pub const T_PLAYBACK_BODY: [&str; 2] = ["00:00.00 收起窗口。仅添加“恢复窗口”才恢", "复。"];
pub const T_PLAYBACK_NOTE: [&str; 2] = [
    "正式演出期间鼠标由剧本独占控制，屏幕下方持",
    "续显示退出提示。Ctrl + Alt + Esc 随时结束。",
];
pub const T_FOOTER: &str = "正常播完不自动恢复窗口";

/// 时间线头。
pub const T_TIMELINE: &str = "时间线";
pub const T_ACTION_COUNT: &str = "1 个动作";
pub const T_SNAP: &str = "吸附";
pub const T_AUTO_JOIN: &str = "自动衔接";
pub const T_FIT_WINDOW: &str = "适合窗口";
pub const T_ZOOM: &str = "1×";
/// 轨道。
pub const T_TRACK_SECONDS: &str = "轨道 / 秒";
pub const T_VIDEO_TRACK: &str = "背景视频";
pub const T_WINDOW_TRACK: &str = "桌面窗口 1";
pub const T_ADD_TRACK: &str = "＋ 添加轨道";
pub const T_DROP_NEW: &str = "＋ 拖放动作到这里，自动创建轨道";
pub const T_EMPTY_VIDEO: &str = "把视频拖到这里，可添加多个片段";
/// 时间线里的瞬时动作名（`actionNames['show-desktop']`）。
pub const T_SHOW_DESKTOP: &str = "显示桌面";
pub const T_END_LABEL: &str = "结束 8.00s";
pub const T_HELP_LEFT: &str = "单击选中 · 双击定位 · 拖动片段移动 · Esc 取消拖动";
pub const T_HELP_RIGHT: &str = "◆ 瞬时动作　 ┄ 物理运动继续";

/// 本屏用到的全部图标（测试保证 `assets/icons.json` 里存在且可被 Skia 解析）。
pub const ICONS_USED: &[&str] = &[
    "Check",
    "ArrowLeft",
    "Undo2",
    "Redo2",
    "ArrowUpRight",
    "Moon",
    "ChevronDown",
    "ChevronRight",
    "Settings2",
    "UsersRound",
    "MessageCircleHeart",
    "Monitor",
    "Workflow",
    "Clapperboard",
    "Plus",
    "ListVideo",
    "ListChecks",
    "Bomb",
    "ArrowDown",
    "Wind",
    "SlidersHorizontal",
    "MoveDown",
    "Scan",
    "Eye",
    "MousePointer2",
    "Maximize",
    "Film",
    "SkipBack",
    "Play",
    "RotateCcw",
    "Magnet",
    "ZoomIn",
    "LockKeyholeOpen",
];

// ---------------------------------------------------------------------------
// 画笔助手
// ---------------------------------------------------------------------------

/// 吸附后的逻辑矩形（CSS 值进；Skia 侧再 × DPI 得到设备像素）。
fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::from_egui(rect_px(x0, y0, x1, y1))
}

/// 设备像素矩形（参考图实测的整设备像素位置；不做 CSS 吸附）。
fn dev(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::ltrb(x0 / 1.25, y0 / 1.25, x1 / 1.25, y1 / 1.25)
}

fn hair_h(p: &mut Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    p.fill_rect(rect(x0, y, x1, y + HAIR), color);
}

fn hair_v(p: &mut Painter, y0: f32, y1: f32, x: f32, color: Color32) {
    p.fill_rect(rect(x, y0, x + HAIR, y1), color);
}

/// lucide 图标：Chromium 对 SVG 的 paint offset 做整设备像素吸附。
fn icon(p: &mut Painter, name: &str, x: f32, y: f32, size: f32, color: Color32) {
    p.icon(name, snap(x), snap(y), size, color);
}

/// 文字：`top` 为行盒顶（DOM `Range.getClientRects` 实测），`lh` 为计算行高。
fn txt(
    p: &mut Painter,
    x: f32,
    top: f32,
    lh: f32,
    size: f32,
    weight: Weight,
    color: Color32,
    s: &str,
) {
    p.text(x, baseline(top, lh, size), s, size, weight, color);
}

/// 灰度 AA 文字（CSS `opacity < 1` 的层内文字，Chromium 关闭 LCD 亚像素）。
///
/// 实测 Chromium 的灰度覆盖率与 Skia `AntiAlias` 有一点差距（max 级别 20–50，无位移；
/// `FontHinting::Full` 无效、LCD 进亮度层反而让差异像素更多），归为版本级 AA 残差。
fn txt_gray(
    p: &mut Painter,
    x: f32,
    top: f32,
    lh: f32,
    size: f32,
    weight: Weight,
    color: Color32,
    s: &str,
) {
    let cfg = p.text_config();
    p.set_text_config(TextConfig {
        edging: Edging::AntiAlias,
        ..cfg
    });
    txt(p, x, top, lh, size, weight, color, s);
    p.set_text_config(cfg);
}

/// 灰度 AA 图标（同 `opacity < 1` 层；矢量覆盖率与 AA 模式无关，仅统一入口）。
fn icon_gray(p: &mut Painter, name: &str, x: f32, y: f32, size: f32, color: Color32) {
    icon(p, name, x, y, size, color);
}

/// 不透明前景色按层不透明度合成到已知底色上。
///
/// Chromium 的层合成是**预乘 8 位**两步取整：`premul = round(fg·a/255)`，
/// `out = premul + round(bg·(255−a)/255)`（a = round(opacity·255)）。
/// 直接用 `round(fg·α + bg·(1−α))` 会在部分通道差 1 级（实测工具格底色 / 发布按钮）。
fn over(fg: Color32, bg: Color32, alpha: f32) -> Color32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as i32;
    let mix = |f: u8, b: u8| -> u8 {
        let premul = (f as i32 * a + 127) / 255;
        let under = (b as i32 * (255 - a) + 127) / 255;
        (premul + under).clamp(0, 255) as u8
    };
    Color32::from_rgb(
        mix(fg.r(), bg.r()),
        mix(fg.g(), bg.g()),
        mix(fg.b(), bg.b()),
    )
}

/// CSS `opacity:.38` 的层内实心色（合成到页面上）。
fn off_fill(fg: Color32, under: Color32) -> Color32 {
    over(fg, under, 0.38)
}

/// CSS `opacity:.38` 的层内墨色（最终像素颜色；用灰度 AA 画在 `off_fill` 底色上）。
fn off_ink(ink: Color32, under: Color32) -> Color32 {
    over(ink, under, 0.38)
}

/// 设备像素虚线（横）：Chromium 的 1px dashed 不是整设备像素对齐（实测 1.25 缩放后
/// 起点带分数相位、周期 5.028（标签列）/5.006（轨道区）设备像素、实线长 3）。用分数起点
/// 的光栅矩形让 Skia 解析 AA 生成同样的边界覆盖率；整像素版本会每 5 列错 1 列。
fn dash_h_seq(
    p: &mut Painter,
    x0: f32,
    x1: f32,
    y: f32,
    start: f32,
    period: f32,
    len: f32,
    color: Color32,
) {
    let mut s = start;
    while s + period > x0 {
        s -= period;
    }
    s += period;
    while s < x1 {
        let a = s.max(x0);
        let b = (s + len).min(x1);
        if b > a {
            p.fill_rect(dev(a, y, b, y + 1.0), color);
        }
        s += period;
    }
}

/// 设备像素虚线（竖，分数相位/周期版）。
fn dash_v_seq(
    p: &mut Painter,
    y0: f32,
    y1: f32,
    x: f32,
    start: f32,
    period: f32,
    len: f32,
    color: Color32,
) {
    let mut s = start;
    while s + period > y0 {
        s -= period;
    }
    s += period;
    while s < y1 {
        let a = s.max(y0);
        let b = (s + len).min(y1);
        if b > a {
            p.fill_rect(dev(x, a, x + 1.0, b), color);
        }
        s += period;
    }
}

/// `<details>` 折叠三角（右指，实心）。
fn disclosure_triangle(p: &mut Painter, x: f32, y0: f32, y1: f32, color: Color32) {
    let mid = (y0 + y1) / 2.0;
    p.fill_polygon(&[(x, y0), (x, y1), (x + 4.8, mid)], color);
}

// ---------------------------------------------------------------------------
// 屏幕绘制（Skia GPU；1600×1000 逻辑像素）
// ---------------------------------------------------------------------------

/// 顶栏品牌图标 26×26 设备像素位图（RGBA8，非预乘）。
///
/// 与设置屏相同的结论：Chromium 对 128px PNG → 21 CSS（26.25 设备像素）的缩放核
/// 不能用 Skia 复现（设置屏用 `FilterType::Triangle` 预缩放到 26×26 仍有 386 px、
/// max 42 的位图残差）。本屏按衣橱舞台位图的先例，直接用**同设备相位的 26×26 位图**
/// （设备 (38,14)-(64,40)）1:1 贴回，消除 389 px 位图残差。
fn brand_icon_26() -> &'static (u32, u32, Vec<u8>) {
    static ICON: std::sync::OnceLock<(u32, u32, Vec<u8>)> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let img =
            image::load_from_memory(include_bytes!("../assets/show-editor/brand-icon-26.png"))
                .expect("品牌位图可解析")
                .to_rgba8();
        (img.width(), img.height(), img.into_raw())
    })
}

/// 渲染「演出工作室 · 编辑器」整屏（1600×1000 CSS → 2000×1250 设备像素）。
pub fn draw(p: &mut Painter) {
    // ---- 基底 ----
    p.fill_rect(rect(0.0, 0.0, 1600.0, 1000.0), c::SHELL);
    p.fill_rect(rect(224.0, 44.0, 1600.0, 1000.0), c::SHELL);

    // ---- 外壳分隔线（逐像素 0 的 1 物理像素线）----
    hair_h(p, 0.0, 1600.0, 43.2, c::LINE); // 顶栏底边
    hair_v(p, 44.0, 1000.0, 223.2, c::LINE); // 侧栏右边

    draw_appbar(p);
    draw_sidebar(p);
    draw_library(p);
    draw_preview(p);
    draw_inspector(p);
    draw_timeline(p);

    // 三栏之间的 1 物理像素缝线（grid gap 1px；Chromium 吸附到整设备像素列）
    hair_v(p, 44.0, 682.4, 544.0, c::LINE_STRONG);
    hair_v(p, 44.0, 682.4, 1295.2, c::LINE_STRONG);
}

// ---------------------------------------------------------------------------
// 顶栏（44px，编辑器页面：项目名 + 保存状态 + 作品库/撤销/重做/发布）
// ---------------------------------------------------------------------------

fn draw_appbar(p: &mut Painter) {
    // wordmark：品牌图标 21×21（26×26 设备像素位图，见 `brand_icon_26`）+ 字标 + 4×4 粉点
    let (tw, th, rgba) = brand_icon_26();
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

    // 项目名（input[aria-label="演出名称"]，12px/500，无边框/背景；实测基线 27.2）
    p.text(164.0, 27.2, T_DRAFT_NAME, 12.0, Weight::Medium, c::TEXT);

    // 保存状态（Check 12 + 已自动保存 11px）
    icon(p, "Check", 386.0, 15.6, 12.0, c::TEXT_MUTED);
    txt(
        p,
        403.0,
        13.35,
        16.5,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_AUTOSAVE,
    );

    // 作品库（text-button）
    icon(p, "ArrowLeft", 1175.6, 14.6, 14.0, c::TEXT_SECONDARY);
    txt(
        p,
        1195.6,
        13.35,
        16.5,
        11.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_LIBRARY_BACK,
    );

    // 撤销 / 重做（icon-button，disabled opacity .38，透明底 → 墨色合成到顶栏底色）
    let off_icon = off_ink(c::TEXT, c::SHELL);
    icon(p, "Undo2", 1248.9, 14.6, 14.0, off_icon);
    icon(p, "Redo2", 1279.9, 14.6, 14.0, off_icon);

    // 发布（primary，disabled opacity .38：先合成按钮底色，再画合成后的墨色）
    let pub_rect = rect(1305.4, 7.6, 1371.0, 35.6);
    p.fill_rrect(
        pub_rect,
        Corners::all(8.0),
        off_fill(c::PRIMARY_BG, c::SHELL),
    );
    let off_primary_ink = off_ink(c::PRIMARY_TEXT, c::SHELL);
    icon(p, "ArrowUpRight", 1317.2, 14.6, 14.0, off_primary_ink);
    txt_gray(
        p,
        1337.2,
        13.35,
        16.5,
        11.0,
        Weight::Medium,
        off_primary_ink,
        T_PUBLISH,
    );

    // 主题切换（28×28 图标式 select：Moon 14 + ChevronDown 12；文字透明不画）
    icon(p, "Moon", 1398.0, 14.6, 14.0, c::TEXT_MUTED);
    icon(p, "ChevronDown", 1407.0, 15.6, 12.0, c::TEXT_MUTED);

    // 运行状态（Settings2 14 + 3×3 warning 点）
    icon(p, "Settings2", 1430.0, 14.6, 14.0, c::TEXT_MUTED);
    p.fill_rect(rect(1444.0, 11.6, 1447.0, 14.6), c::WARNING);

    // 工具组前的 1 物理像素竖线（appbar-tools::before）
    hair_v(p, 13.6, 29.6, 1379.2, c::LINE);
}

// ---------------------------------------------------------------------------
// 侧栏（224px：主导航 + 演出导航 + 底栏）
// ---------------------------------------------------------------------------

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
        let active = i == 4;
        if active {
            p.fill_rrect(rect(9.0, y, 214.2, y + 38.0), Corners::all(8.0), c::HOVER);
        }
        icon(
            p,
            icons[i],
            19.0,
            y + 11.0,
            16.0,
            if active {
                c::ACCENT_TEXT
            } else {
                c::TEXT_SECONDARY
            },
        );
        txt(
            p,
            45.0,
            y + 9.25,
            19.5,
            13.0,
            Weight::Regular,
            if active { c::TEXT } else { c::TEXT_SECONDARY },
            label,
        );
    }

    draw_event_navigation(p);
    draw_sidebar_bottom(p);
}

/// 演出导航（`.studio-secondary`，仅编辑器页）
fn draw_event_navigation(p: &mut Painter) {
    // 桌面演出 + 新建（Plus）
    txt(
        p,
        19.0,
        293.75,
        16.5,
        11.0,
        Weight::Regular,
        c::TEXT_FAINT,
        T_EVENTS_HEADING,
    );
    icon(p, "Plus", 183.4, 295.5, 13.0, c::TEXT_SECONDARY);

    // 作品与草稿
    icon(p, "ListVideo", 19.0, 333.5, 14.0, c::TEXT_SECONDARY);
    txt(
        p,
        43.0,
        331.5,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_LIBRARY_ENTRY,
    );

    // 最近编辑 + 计数
    txt(
        p,
        19.0,
        378.75,
        16.5,
        11.0,
        Weight::Regular,
        c::TEXT_FAINT,
        T_RECENT_HEADING,
    );
    txt(
        p,
        166.4,
        379.5,
        15.0,
        10.0,
        Weight::Regular,
        c::TEXT_FAINT,
        "1",
    );
    txt(
        p,
        171.95,
        379.5,
        15.0,
        10.0,
        Weight::Regular,
        c::TEXT_FAINT,
        " 个作品",
    );

    // 最近编辑条目（active 草稿）
    p.fill_rrect(rect(9.0, 405.0, 214.2, 457.0), Corners::all(8.0), c::HOVER);
    icon(p, "Clapperboard", 19.0, 419.0, 24.0, c::TEXT);
    txt(
        p,
        52.0,
        413.0,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT,
        T_DRAFT_NAME,
    );
    txt(
        p,
        52.0,
        434.0,
        15.0,
        10.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_RECENT_META,
    );
}

/// 侧栏底栏（任务中心 / 设置 + 异常点）
fn draw_sidebar_bottom(p: &mut Painter) {
    icon(p, "ListChecks", 19.0, 907.0, 15.0, c::TEXT_SECONDARY);
    txt(
        p,
        44.0,
        905.5,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_TASKS,
    );
    icon(p, "Settings2", 19.0, 940.0, 15.0, c::TEXT_SECONDARY);
    txt(
        p,
        44.0,
        938.5,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_SETTINGS,
    );
    // 设置黄点 7×7（DOM rect 197.2,944；圆心 200.7,947.5）
    p.fill_circle(200.7, 947.5, 3.5, c::WARNING);
}

// ---------------------------------------------------------------------------
// 左：素材库（320px）
// ---------------------------------------------------------------------------

fn draw_library(p: &mut Painter) {
    let right = 544.0;
    // 底板
    p.fill_rect(rect(224.0, 44.0, right, 682.4), c::EDITOR_PANEL);

    // tab 头（44px）
    p.fill_rect(rect(224.0, 44.0, right, 87.2), c::EDITOR_HEADER);
    hair_h(p, 224.0, right, 87.2, c::EDITOR_CONTROL_LINE);
    // 选中 tab 的 2px 粉底线（实测 3 物理像素 107..110）
    p.fill_rect(dev(300.0, 107.0, 405.0, 110.0), c::PINK);
    txt(
        p,
        270.0,
        56.6,
        18.0,
        12.0,
        Weight::SemiBold550,
        c::TEXT,
        LIBRARY_TABS[0],
    );
    txt(
        p,
        372.0,
        56.6,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
        LIBRARY_TABS[1],
    );
    txt(
        p,
        474.0,
        56.6,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
        LIBRARY_TABS[2],
    );

    // 动作分类条（1px 边框 + 5 等分；选中「图标」为 accent 态：8px 圆角底色 +
    // accent-line 右边框 + 2px 粉底边，见 `.sequence-editor button.selected`）
    p.fill_rect(rect(240.0, 106.0, 517.6, 137.6), c::EDITOR_CONTROL_LINE);
    p.fill_rect(rect(240.8, 106.8, 516.8, 136.8), c::FIELD);
    let cat_sel = rect(240.8, 106.8, 296.15, 136.8);
    p.fill_rrect(cat_sel, Corners::all(8.0), c::PINK);
    p.fill_rrect(
        rect(240.8, 106.8, 295.35, 134.8),
        Corners {
            tl: 8.0,
            tr: 7.0,
            br: 6.0,
            bl: 6.0,
        },
        c::ACCENT_WASH,
    );
    p.fill_rect(
        rect(295.35, 106.8, 296.15, 136.8),
        Color32::from_rgb(160, 98, 120),
    );
    // 底部 2px 粉带在直线段上的实测色（层级合成取整后比 --pink 低 1–2 级）
    p.fill_rect(
        rect(246.0, 135.0, 290.0, 136.8),
        Color32::from_rgb(230, 112, 144),
    );
    for x in [350.71, 406.08, 461.44] {
        p.fill_rect(
            rect(x, 106.8, x + HAIR, 136.8),
            Color32::from_rgb(64, 64, 73),
        );
    }
    let cat_x = [256.07, 311.43, 366.79, 422.15, 477.51];
    for (i, label) in ACTION_CATEGORIES.iter().enumerate() {
        txt(
            p,
            cat_x[i],
            if i == 0 { 112.0 } else { 112.8 },
            18.0,
            12.0,
            Weight::Regular,
            if i == 0 {
                c::ACCENT_TEXT
            } else {
                c::TEXT_MUTED
            },
            label,
        );
    }

    // 「图标动画」标题
    txt(
        p,
        240.0,
        151.6,
        18.0,
        12.0,
        Weight::SemiBold550,
        c::TEXT_SECONDARY,
        T_ICON_ANIMATION,
    );

    // 图标工具格（2×2，disabled）
    let tool_icons = ["Bomb", "ArrowDown", "Wind", "SlidersHorizontal"];
    let tool_x = [240.0, 382.8, 240.0, 382.8];
    let tool_y = [179.6, 179.6, 253.6, 253.6];
    let label_x = [283.4, 426.2, 283.4, 432.2];
    let label_y = [216.1, 216.1, 290.1, 290.1];
    for i in 0..4 {
        let r = rect(tool_x[i], tool_y[i], tool_x[i] + 134.8, tool_y[i] + 66.0);
        p.fill_rrect(r, Corners::all(8.0), off_fill(c::FIELD, c::EDITOR_PANEL));
        p.stroke_rrect(
            r,
            Corners::all(8.0),
            HAIR,
            off_fill(c::EDITOR_CONTROL_LINE, c::EDITOR_PANEL),
        );
        icon_gray(
            p,
            tool_icons[i],
            tool_x[i] + 58.4,
            tool_y[i] + 11.5,
            18.0,
            off_ink(c::TEXT_SECONDARY, c::EDITOR_PANEL),
        );
        txt_gray(
            p,
            label_x[i],
            label_y[i],
            18.0,
            12.0,
            Weight::Medium,
            off_ink(c::TEXT_SECONDARY, c::EDITOR_PANEL),
            ACTION_TOOLS[i],
        );
    }

    // 插入位置（分隔线 + 蓝色等宽时间码）
    hair_h(p, 240.0, 517.6, 339.6, c::LINE);
    txt(
        p,
        240.0,
        350.4,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_INSERT_AT,
    );
    txt(
        p,
        469.4,
        350.4,
        18.0,
        12.0,
        Weight::Medium,
        c::BLUE_TEXT,
        T_INSERT_TIME,
    );

    // 示例编排（details 折叠头 + 展开的起始卡）
    hair_h(p, 240.0, 517.6, 392.8, c::LINE);
    disclosure_triangle(p, 240.0, 412.6, 420.2, c::TEXT_MUTED);
    txt(
        p,
        251.75,
        407.2,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_STARTER_SUMMARY,
    );
    // `<details>` 默认关闭：起始卡（快速开始 / 应用示例编排）不渲染。
}

// ---------------------------------------------------------------------------
// 中：预览（中性显示器色板）
// ---------------------------------------------------------------------------

fn draw_preview(p: &mut Painter) {
    let left = 544.8;
    let right = 1295.2;
    // 列底板（画布 #151515）
    p.fill_rect(RectF::ltrb(left, 44.0, right, 682.4), pv::CANVAS);

    // 头部（44px）
    p.fill_rect(RectF::ltrb(left, 44.0, right, 87.2), pv::PANEL);
    hair_h(p, left, right, 87.2, pv::LINE_STRONG);
    txt(
        p,
        561.0,
        56.6,
        18.0,
        12.0,
        Weight::Medium,
        pv::TEXT,
        T_PREVIEW,
    );

    // 右侧：两个效果开关 + 预览范围 select
    let check = rect(1129.4, 59.1, 1142.4, 72.1);
    p.fill_rrect(check, Corners::all(8.0), pv::CONTROL);
    p.stroke_rrect(check, Corners::all(8.0), HAIR, pv::CONTROL_LINE);
    icon(p, "Scan", 1146.4, 59.1, 13.0, pv::TEXT);

    let check2 = rect(1167.4, 59.1, 1180.4, 72.1);
    p.fill_rrect(check2, Corners::all(8.0), c::PINK);
    p.stroke_rrect(check2, Corners::all(8.0), HAIR, c::PINK);
    check_mark(p, 1169.2, 60.6, c::ACCENT_INK);
    icon(p, "Eye", 1184.4, 59.1, 13.0, pv::TEXT);

    let sel = rect(1205.4, 51.6, 1279.0, 79.6);
    p.fill_rrect(sel, Corners::all(8.0), pv::CONTROL);
    p.stroke_rrect(sel, Corners::all(8.0), HAIR, pv::CONTROL_LINE);
    txt(
        p,
        1214.2,
        56.6,
        18.0,
        12.0,
        Weight::Regular,
        pv::TEXT,
        T_STAGE_PRIMARY,
    );
    icon(p, "ChevronDown", 1258.2, 59.6, 12.0, pv::TEXT_MUTED);

    // 工具行（42px）
    draw_range_context(p);

    // 舞台（16:9 居中；无视频时为黑场 + 空态）
    p.fill_rect(RectF::ltrb(left, 130.0, right, 592.0), pv::CANVAS);
    let stage = rect(561.0, 159.0625, 1279.0, 562.9375);
    p.fill_rect(stage, Color32::BLACK);
    icon(p, "Film", 905.0, 309.25, 30.0, pv::TEXT_MUTED);
    txt(
        p,
        874.5,
        351.25,
        19.5,
        13.0,
        Weight::Regular,
        pv::TEXT_MUTED,
        T_NO_VIDEO,
    );
    let pick = rect(875.2, 382.75, 964.8, 412.75);
    p.stroke_rrect(pick, Corners::all(8.0), HAIR, pv::LINE_STRONG);
    txt(
        p,
        884.0,
        388.75,
        18.0,
        12.0,
        Weight::Regular,
        pv::TEXT_MUTED,
        T_PICK_LIBRARY,
    );

    // 控制条（48px）
    p.fill_rect(RectF::ltrb(left, 600.0, right, 648.0), pv::PANEL);
    hair_h(p, left, right, 600.0, pv::LINE_STRONG);
    icon(p, "SkipBack", 568.5, 616.9, 15.0, pv::TEXT);

    let play = rect(595.0, 609.4, 626.6, 639.4);
    p.fill_rrect(play, Corners::all(8.0), off_fill(pv::FIELD, pv::PANEL));
    p.stroke_rrect(
        play,
        Corners::all(8.0),
        HAIR,
        off_fill(pv::LINE_STRONG, pv::PANEL),
    );
    icon_gray(p, "Play", 602.8, 616.4, 16.0, off_ink(pv::TEXT, pv::PANEL));

    let selected_btn = rect(630.6, 609.4, 689.2, 639.4);
    p.fill_rrect(
        selected_btn,
        Corners::all(8.0),
        off_fill(pv::FIELD, pv::PANEL),
    );
    p.stroke_rrect(
        selected_btn,
        Corners::all(8.0),
        HAIR,
        off_fill(pv::LINE_STRONG, pv::PANEL),
    );
    icon_gray(p, "Play", 638.4, 617.9, 13.0, off_ink(pv::TEXT, pv::PANEL));
    txt_gray(
        p,
        657.4,
        615.4,
        18.0,
        12.0,
        Weight::Regular,
        off_ink(pv::TEXT, pv::PANEL),
        T_SELECTED,
    );

    // 播放头时间输入（65×28，右对齐当前值 0）+ `/ 8.00s`
    let time_input = rect(917.94, 610.4, 982.94, 638.4);
    p.fill_rrect(time_input, Corners::all(8.0), pv::FIELD);
    p.stroke_rrect(time_input, Corners::all(8.0), HAIR, pv::CONTROL_LINE);
    txt(p, 971.6, 617.6, 14.4, 12.0, Weight::Regular, pv::TEXT, "0");
    txt(
        p,
        986.94,
        616.15,
        16.5,
        11.0,
        Weight::Regular,
        pv::TEXT_MUTED,
        "/",
    );
    txt(
        p,
        993.73,
        616.15,
        16.5,
        11.0,
        Weight::Regular,
        pv::TEXT_MUTED,
        "8.00",
    );
    txt(
        p,
        1015.10,
        616.15,
        16.5,
        11.0,
        Weight::Regular,
        pv::TEXT_MUTED,
        "s",
    );
    icon(p, "RotateCcw", 1257.0, 617.4, 14.0, pv::TEXT);

    // 状态行（34px；参考图为灰度 AA——该行不是 LCD 亚像素）
    txt_gray(
        p,
        561.0,
        656.75,
        16.0,
        11.0,
        Weight::Regular,
        pv::TEXT_MUTED,
        T_STAGE_NOTE,
    );
}

/// 预览工具行（录制鼠标 / 查看 / 编辑目标 / 重绘 / 全桌面）
fn draw_range_context(p: &mut Painter) {
    // 录制鼠标（disabled：底色合成到预览画布）
    let record = rect(561.0, 95.0, 642.6, 123.0);
    p.fill_rrect(record, Corners::all(8.0), off_fill(pv::PANEL, pv::CANVAS));
    p.stroke_rrect(
        record,
        Corners::all(8.0),
        HAIR,
        off_fill(pv::LINE_STRONG, pv::CANVAS),
    );
    icon_gray(
        p,
        "MousePointer2",
        567.8,
        102.0,
        14.0,
        off_ink(pv::TEXT, pv::CANVAS),
    );
    txt_gray(
        p,
        587.8,
        100.0,
        18.0,
        12.0,
        Weight::Regular,
        off_ink(pv::TEXT, pv::CANVAS),
        T_RECORD,
    );

    // 查看 / 编辑目标（stage-tools，1px 外边框，内部按钮无边框）
    let tools = rect(859.9, 94.2, 1002.5, 123.8);
    p.fill_rect(tools, pv::PANEL);
    p.stroke_rect(tools, HAIR, pv::LINE_STRONG);
    p.fill_rrect(
        rect(860.7, 95.0, 918.7, 123.0),
        Corners::all(8.0),
        c::ACCENT_WASH,
    );
    icon(p, "MousePointer2", 867.7, 102.0, 14.0, pv::ACCENT_TEXT);
    txt(
        p,
        887.7,
        100.0,
        18.0,
        12.0,
        Weight::Regular,
        pv::ACCENT_TEXT,
        T_VIEW,
    );
    icon_gray(p, "Scan", 926.7, 102.0, 14.0, off_ink(pv::TEXT, pv::PANEL));
    txt_gray(
        p,
        946.7,
        100.0,
        18.0,
        12.0,
        Weight::Regular,
        off_ink(pv::TEXT, pv::PANEL),
        T_EDIT_TARGET,
    );

    // 重新框选 / 全桌面（disabled）
    for (x, name) in [(1219.8, "Plus"), (1251.4, "Maximize")] {
        let b = rect(x, 95.0, x + 27.6, 123.0);
        p.fill_rrect(b, Corners::all(8.0), off_fill(pv::PANEL, pv::CANVAS));
        p.stroke_rrect(
            b,
            Corners::all(8.0),
            HAIR,
            off_fill(pv::LINE_STRONG, pv::CANVAS),
        );
        icon_gray(p, name, x + 6.8, 102.0, 14.0, off_ink(pv::TEXT, pv::CANVAS));
    }
}

/// 自定义 checkbox 的对勾：原版是 `content:"✓"; font-size:13px; font-weight:800`
/// （TooDesktopSans 的 U+2713 字形，LCD 亚像素），不是图标；用子集字体按同位置绘制。
fn check_mark(p: &mut Painter, x: f32, y: f32, color: Color32) {
    // Segoe UI Symbol 13px：墨迹左 0.596、上 9.62（相对基线）→ 原点 (x+1.0, 基线 y+11.0)
    p.text(x - 0.2, y + 10.2, "✓", 13.0, Weight::Check800, color);
}

// ---------------------------------------------------------------------------
// 右：属性面板（304px；演出设置）
// ---------------------------------------------------------------------------

fn draw_inspector(p: &mut Painter) {
    p.fill_rect(rect(1296.0, 44.0, 1600.0, 682.4), c::EDITOR_PANEL);
    p.fill_rect(rect(1296.0, 44.0, 1600.0, 87.2), c::EDITOR_HEADER);
    hair_h(p, 1296.0, 1600.0, 87.2, c::EDITOR_CONTROL_LINE);

    icon(p, "Settings2", 1308.0, 58.6, 14.0, c::TEXT);
    txt(
        p,
        1332.0,
        55.85,
        19.5,
        13.0,
        Weight::SemiBold550,
        c::TEXT,
        T_INSPECTOR_SETTINGS,
    );
    icon(p, "Film", 1566.0, 58.6, 14.0, c::TEXT);

    // 内容区（裁剪 + 右侧滚动条）
    p.save();
    p.clip_rect(rect(1296.0, 88.0, 1600.0, 638.0));
    draw_inspector_content(p);
    p.restore();

    // 滚动条（Chromium 经典细滚动条：上下箭头 + 圆角滑块；track 透明）
    draw_scrollbar(p);

    // 底栏（44px）
    p.fill_rect(rect(1296.0, 638.0, 1600.0, 682.4), c::EDITOR_FOOTER);
    hair_h(p, 1296.0, 1600.0, 638.0, c::EDITOR_CONTROL_LINE);
    txt(
        p,
        1312.0,
        651.6,
        17.6,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_FOOTER,
    );
}

fn draw_inspector_content(p: &mut Painter) {
    // 选择视频素材（无素材时仅标题/管理链接，居中；底边框实测 1 level 偏暗）
    txt(
        p,
        1399.3,
        104.0,
        19.5,
        13.0,
        Weight::Medium,
        c::TEXT,
        T_CHOOSE_MEDIA,
    );
    txt(
        p,
        1399.3,
        129.5,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_MANAGE_CLIPS,
    );
    icon(p, "ChevronRight", 1474.3, 132.5, 12.0, c::TEXT_MUTED);
    p.fill_rect(
        rect(1312.0, 163.2, 1573.6, 164.0),
        Color32::from_rgb(64, 64, 72),
    );

    // 演出总时长
    txt(
        p,
        1312.0,
        178.3,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_TOTAL_DURATION,
    );
    txt(
        p,
        1312.0,
        203.3,
        18.0,
        12.0,
        Weight::Medium,
        c::TEXT_SECONDARY,
        T_DURATION_VALUE,
    );
    for (i, line) in T_DURATION_HELP.iter().enumerate() {
        txt(
            p,
            1312.0,
            228.3 + 19.2 * i as f32,
            19.2,
            12.0,
            Weight::Regular,
            c::TEXT_MUTED,
            line,
        );
    }

    // 收尾时间（数字输入 + 秒；input 文本左对齐）
    txt(
        p,
        1312.0,
        280.7,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_TAIL,
    );
    let tail = rect(1312.0, 305.7, 1573.6, 337.7);
    p.fill_rrect(tail, Corners::all(8.0), c::FIELD);
    p.stroke_rrect(tail, Corners::all(8.0), HAIR, c::EDITOR_CONTROL_LINE);
    p.text(1320.8, 327.2, "0", 13.0, Weight::Regular, c::TEXT);
    txt(
        p,
        1538.6,
        313.7,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
        "秒",
    );
    for (i, line) in T_TAIL_HELP.iter().enumerate() {
        txt(
            p,
            1312.0,
            344.7 + 19.2 * i as f32,
            19.2,
            12.0,
            Weight::Regular,
            c::TEXT_MUTED,
            line,
        );
    }

    // 无视频时的画面
    txt(
        p,
        1312.0,
        397.1,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_GAP_FILL,
    );
    let gap = rect(1312.0, 422.1, 1573.6, 454.1);
    p.fill_rrect(gap, Corners::all(8.0), c::FIELD);
    p.stroke_rrect(gap, Corners::all(8.0), HAIR, c::EDITOR_CONTROL_LINE);
    txt(
        p,
        1320.8,
        428.35,
        19.5,
        13.0,
        Weight::Regular,
        c::TEXT,
        T_GAP_BLACK,
    );
    icon(p, "ChevronDown", 1552.8, 432.1, 12.0, c::TEXT_MUTED);
    for (i, line) in T_GAP_HELP.iter().enumerate() {
        txt(
            p,
            1312.0,
            461.1 + 19.2 * i as f32,
            19.2,
            12.0,
            Weight::Regular,
            c::TEXT_MUTED,
            line,
        );
    }

    // 画面适配
    txt(
        p,
        1312.0,
        513.5,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_FIT,
    );
    let fit = rect(1312.0, 538.5, 1573.6, 570.5);
    p.fill_rrect(fit, Corners::all(8.0), c::FIELD);
    p.stroke_rrect(fit, Corners::all(8.0), HAIR, c::EDITOR_CONTROL_LINE);
    txt(
        p,
        1320.8,
        544.75,
        19.5,
        13.0,
        Weight::Regular,
        c::TEXT,
        T_FIT_COVER,
    );
    icon(p, "ChevronDown", 1552.8, 548.5, 12.0, c::TEXT_MUTED);

    // 视频静音（checked checkbox + 13px 文字）
    let cb = rect(1312.0, 589.0, 1325.0, 602.0);
    p.fill_rrect(cb, Corners::all(8.0), c::PINK);
    check_mark(p, 1313.6, 590.4, c::ACCENT_INK);
    txt(
        p,
        1333.0,
        586.5,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_MUTE,
    );

    // 播放说明块
    hair_h(p, 1312.0, 1573.6, 624.5, c::EDITOR_CONTROL_LINE);
    icon(p, "Monitor", 1312.0, 644.48, 17.0, c::BLUE_TEXT);
    txt(
        p,
        1335.0,
        641.3,
        19.2,
        13.0,
        Weight::Medium,
        c::TEXT,
        T_PLAYBACK_TITLE,
    );
    for (i, line) in T_PLAYBACK_BODY.iter().enumerate() {
        txt(
            p,
            1312.0,
            671.48 + 21.6 * i as f32,
            21.6,
            12.0,
            Weight::Regular,
            c::TEXT_MUTED,
            line,
        );
    }
    for (i, line) in T_PLAYBACK_NOTE.iter().enumerate() {
        txt(
            p,
            1312.0,
            724.67 + 21.0 * i as f32,
            21.0,
            12.0,
            Weight::Regular,
            c::TEXT_MUTED,
            line,
        );
    }
}

/// 属性面板滚动条（Chromium 细滚动条：上/下三角按钮 + 滑块，track 透明）。
fn draw_scrollbar(p: &mut Painter) {
    // 箭头是**整设备像素**的三角（参考图 1990..1996 为满色，边缘无 AA）。
    // 上箭头
    p.fill_polygon(
        &[(1594.4, 91.2), (1591.8, 96.0), (1597.0, 96.0)],
        c::EDITOR_CONTROL_LINE,
    );
    // 下箭头
    p.fill_polygon(
        &[(1594.4, 636.0), (1591.8, 631.2), (1597.0, 631.2)],
        c::EDITOR_CONTROL_LINE,
    );
    // 滑块：设备列 1990..1997、行 125..639；参考图满色无边 AA
    p.fill_rect(dev(1990.0, 125.0, 1997.0, 639.0), c::EDITOR_CONTROL_LINE);
}

// ---------------------------------------------------------------------------
// 底：时间线（311px：42 头 + 243 轨道 + 26 帮助）
// ---------------------------------------------------------------------------

fn draw_timeline(p: &mut Painter) {
    // 分隔条（7px + 上下各 1 物理像素线 + 抓手）
    p.fill_rect(rect(224.0, 683.2, 1600.0, 688.0), c::SHELL);
    hair_h(p, 224.0, 1600.0, 682.4, c::LINE_STRONG);
    hair_h(p, 224.0, 1600.0, 688.0, c::LINE_STRONG);
    p.fill_rect(rect(892.0, 684.8, 932.0, 687.2), c::LINE_STRONG);

    // 时间线底板
    p.fill_rect(rect(224.0, 688.8, 1600.0, 1000.0), c::EDITOR_PANEL);

    draw_timeline_heading(p);
    draw_timeline_body(p);
}

fn draw_timeline_heading(p: &mut Painter) {
    p.fill_rect(rect(224.0, 689.0, 1600.0, 730.4), c::EDITOR_HEADER);
    hair_h(p, 224.0, 1600.0, 730.4, c::EDITOR_CONTROL_LINE);

    icon(p, "MousePointer2", 238.0, 702.1, 15.0, c::TEXT);
    txt(
        p,
        263.0,
        699.85,
        19.5,
        13.0,
        Weight::SemiBold550,
        c::TEXT,
        T_TIMELINE,
    );
    txt(
        p,
        312.0,
        700.6,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_ACTION_COUNT,
    );

    // 吸附 / 自动衔接（selected）
    for (x, label) in [(367.36, T_SNAP), (438.96, T_AUTO_JOIN)] {
        let b = rect(
            x,
            695.6,
            x + if label == T_SNAP { 61.6 } else { 65.6 },
            723.6,
        );
        p.fill_rrect(b, Corners::all(8.0), c::ACCENT_WASH);
        p.stroke_rrect(b, Corners::all(8.0), HAIR, c::ACCENT_LINE);
        if label == T_SNAP {
            icon(p, "Magnet", 376.16, 702.6, 14.0, c::ACCENT_TEXT);
            txt(
                p,
                396.16,
                700.6,
                18.0,
                12.0,
                Weight::Regular,
                c::ACCENT_TEXT,
                label,
            );
        } else {
            txt(
                p,
                447.76,
                700.6,
                18.0,
                12.0,
                Weight::Regular,
                c::ACCENT_TEXT,
                label,
            );
        }
    }

    // 适合窗口 + 缩放
    let fit = rect(1430.14, 695.6, 1495.74, 723.6);
    p.stroke_rrect(fit, Corners::all(8.0), HAIR, c::EDITOR_CONTROL_LINE);
    txt(
        p,
        1438.94,
        700.6,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT,
        T_FIT_WINDOW,
    );
    icon(p, "ZoomIn", 1505.74, 702.6, 14.0, c::TEXT);

    let zoom = rect(1529.74, 695.6, 1586.0, 723.6);
    p.fill_rrect(zoom, Corners::all(8.0), c::FIELD);
    p.stroke_rrect(zoom, Corners::all(8.0), HAIR, c::EDITOR_CONTROL_LINE);
    // 参考图这个 select 的 selectedcontent 是灰度 AA（与相邻「适合窗口」的 LCD 不同）
    txt_gray(
        p,
        1538.54,
        700.6,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT,
        T_ZOOM,
    );
    icon(p, "ChevronDown", 1565.2, 703.6, 12.0, c::TEXT_MUTED);
}

fn draw_timeline_body(p: &mut Painter) {
    // 轨道标签列 / 刻度尺 / 帮助条底色
    p.fill_rect(rect(224.0, 731.2, 371.2, 974.0), c::EDITOR_HEADER);
    p.fill_rect(rect(371.2, 731.2, 372.0, 974.0), c::EDITOR_CONTROL_LINE);
    p.fill_rect(rect(372.0, 731.2, 1600.0, 764.0), c::EDITOR_FOOTER);
    p.fill_rect(rect(372.0, 764.0, 1600.0, 974.0), c::EDITOR_PANEL);

    // 时间线竖向栅格线（10% 一条，实测 9 条整设备像素列）
    for x in [
        617.0, 771.0, 924.0, 1078.0, 1231.0, 1385.0, 1538.0, 1692.0, 1845.0, 1999.0,
    ] {
        p.fill_rect(
            dev(x, 955.0, x + 1.0, 1061.0),
            Color32::from_rgb(39, 39, 42),
        );
    }

    // 横线：刻度尺底（标签列 #303034 / 轨道区 #414149）/ 视频轨底 / 动作轨底 /
    // 虚线新建轨顶 / 标签列添加行底 / 帮助条顶
    hair_h(p, 224.0, 371.2, 764.0, c::LINE);
    hair_h(p, 372.0, 1600.0, 764.0, c::EDITOR_CONTROL_LINE);
    hair_h(p, 224.0, 371.2, 806.4, Color32::from_rgb(47, 47, 52));
    hair_h(p, 372.0, 1600.0, 806.4, c::LINE);
    hair_h(p, 224.0, 1600.0, 848.0, c::LINE);
    dash_h_seq(
        p,
        280.0,
        465.0,
        1061.0,
        280.0,
        5.028,
        3.0,
        c::EDITOR_CONTROL_LINE,
    );
    dash_h_seq(
        p,
        465.0,
        2000.0,
        1061.0,
        470.1,
        5.006,
        3.0,
        c::EDITOR_CONTROL_LINE,
    );
    hair_h(p, 224.0, 371.2, 896.0, c::LINE);
    hair_h(p, 224.0, 1600.0, 974.4, c::LINE);

    draw_track_labels(p);

    // `.track-lanes` 有 `overflow:clip`：瞬时片段的 translateX(-12px) 左半被裁掉，
    // 播放头三角左半同理。所有轨道内容都裁剪在 x≥372 / y 731.2..974。
    p.save();
    p.clip_rect(rect(372.0, 731.2, 1600.0, 974.0));
    draw_ruler(p);
    draw_tracks(p);
    // 结束线（z-index 2：被 sticky 刻度尺 z-index 5 盖住，从刻度尺下沿开始可见；
    // 虚线相位实测起点 ~954.2 设备像素、周期 5.0、实线 3）
    p.save();
    p.clip_rect(rect(0.0, 764.0, 1600.0, 974.0));
    dash_v_seq(p, 954.2, 1218.0, 1999.0, 954.2, 5.0, 3.0, c::TEXT_MUTED);
    p.restore();
    draw_playhead(p);
    p.restore();

    // 帮助条
    txt(
        p,
        238.0,
        979.15,
        16.5,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_HELP_LEFT,
    );
    txt(
        p,
        1435.6,
        979.15,
        16.5,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_HELP_RIGHT,
    );
}

fn draw_track_labels(p: &mut Painter) {
    // 轨道 / 秒
    txt(
        p,
        233.0,
        739.35,
        16.5,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_TRACK_SECONDS,
    );

    // 背景视频
    icon(p, "Film", 233.0, 778.6, 14.0, c::TEXT_SECONDARY);
    txt(
        p,
        253.0,
        776.6,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_VIDEO_TRACK,
    );

    // 桌面窗口 1 + 蓝点 + 锁
    p.fill_rect(rect(233.0, 821.6, 237.0, 833.6), c::BLUE_TEXT);
    txt(
        p,
        243.0,
        818.6,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_WINDOW_TRACK,
    );
    icon(p, "LockKeyholeOpen", 344.2, 821.6, 12.0, c::TEXT_MUTED);

    // ＋ 添加轨道
    txt(
        p,
        233.0,
        864.0,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_ADD_TRACK,
    );
}

fn draw_ruler(p: &mut Painter) {
    // 刻度标签 0.00 … 8.00（0 起始左对齐 + 4px 内边距，其余居中）
    let xs = [
        376.0, 514.81, 668.31, 821.81, 975.31, 1128.81, 1282.31, 1435.81, 1589.31,
    ];
    for (i, x) in xs.iter().enumerate() {
        let label = format!("{i}.00");
        // 参考图里 7.00 这一个刻度是灰度 AA（0.00–6.00 都是 LCD）：Chromium 在该
        // 分数变换位置的图层行为，属实拍事实；按同样方式绘制以逐像素对齐。
        if i == 7 {
            txt_gray(
                p,
                *x,
                741.0,
                16.5,
                11.0,
                Weight::Regular,
                c::TEXT_MUTED,
                &label,
            );
        } else {
            txt(
                p,
                *x,
                741.0,
                16.5,
                11.0,
                Weight::Regular,
                c::TEXT_MUTED,
                &label,
            );
        }
    }
    // 结束标签（盖住右侧刻度）
    p.fill_rect(rect(1541.0, 741.0, 1600.0, 757.5), c::EDITOR_FOOTER);
    txt(
        p,
        1545.0,
        741.0,
        16.5,
        11.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_END_LABEL,
    );
}

fn draw_tracks(p: &mut Painter) {
    // 背景视频轨空态
    txt(
        p,
        386.0,
        778.0,
        16.5,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_EMPTY_VIDEO,
    );

    // 桌面窗口轨：瞬时动作「显示桌面」
    // 片段按钮 26×30（transform translateX(-12px) → 左侧落在 360），无边框/背景；
    // 菱形 9×9 旋转 45°（设备相位 → 顶点落在半像素），标签底 #202023。
    p.fill_polygon(
        &[
            (372.5, 821.14),
            (378.86, 827.5),
            (372.5, 833.86),
            (366.14, 827.5),
        ],
        c::TRACK_WINDOW_TEXT,
    );
    p.fill_rect(rect(385.0, 819.0, 441.0, 837.0), c::EDITOR_PANEL);
    txt(
        p,
        389.0,
        819.0,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_SHOW_DESKTOP,
    );

    // 新建轨拖放区
    txt(
        p,
        382.0,
        863.8,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_DROP_NEW,
    );
}

fn draw_playhead(p: &mut Painter) {
    // 1 物理像素粉色竖线（参考图实测覆盖设备列 465/466 = 0.75/0.25）
    p.fill_rect(dev(465.25, 914.0, 466.25, 1218.0), c::PINK);
    // 顶部下指三角（border 5px / border-top 9px；左半被 `.track-lanes` 的
    // overflow:clip 裁掉，参考图只剩右半边：竖边 x=372、顶边到 ~376.7、斜边回落）
    p.fill_polygon(&[(372.0, 731.2), (376.7, 731.2), (372.0, 739.7)], c::PINK);
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn theme_color(key: &str) -> Color32 {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/theme.json");
        let raw = std::fs::read_to_string(path).expect("读取 docs/theme.json");
        let v: serde_json::Value = serde_json::from_str(&raw).expect("theme.json 可解析");
        crate::theme::parse_hex_color(v["colors"]["dark"][key].as_str().unwrap_or(""))
            .map(|c| c.to_egui())
            .unwrap_or_default()
    }

    #[test]
    fn palette_matches_theme_json() {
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
            ("accentText", c::ACCENT_TEXT),
            ("accentWash", c::ACCENT_WASH),
            ("accentLine", c::ACCENT_LINE),
            ("accentInk", c::ACCENT_INK),
            ("pink", c::PINK),
            ("blueText", c::BLUE_TEXT),
            ("primaryBg", c::PRIMARY_BG),
            ("primaryText", c::PRIMARY_TEXT),
            ("warning", c::WARNING),
        ] {
            assert_eq!(
                got,
                theme_color(key),
                "令牌 {key} 与 docs/theme.json 不一致"
            );
        }
    }

    /// `.sequence-preview` 的显示器色板（themes.css 局部覆盖，不来自 theme.json）。
    #[test]
    fn monitor_palette_matches_stylesheet() {
        assert_eq!(pv::CANVAS, Color32::from_rgb(0x15, 0x15, 0x15));
        assert_eq!(pv::PANEL, Color32::from_rgb(0x20, 0x20, 0x20));
        assert_eq!(pv::FIELD, Color32::from_rgb(0x29, 0x29, 0x29));
        assert_eq!(pv::CONTROL, Color32::from_rgb(0x30, 0x30, 0x30));
        assert_eq!(pv::CONTROL_LINE, Color32::from_rgb(0x5f, 0x5f, 0x59));
        assert_eq!(pv::TEXT, Color32::from_rgb(0xec, 0xec, 0xea));
        assert_eq!(pv::TEXT_MUTED, Color32::from_rgb(0xaa, 0xaa, 0xa4));
        assert_eq!(pv::LINE_STRONG, Color32::from_rgb(0x66, 0x66, 0x5e));
        assert_eq!(pv::ACCENT_TEXT, Color32::from_rgb(0xf1, 0xb0, 0xc5));
    }

    /// 文案逐字来自 ui-spec §3.5（关键长句；模板实参按参考图数据填）。
    #[test]
    fn text_is_verbatim_from_spec() {
        assert_eq!(T_PREVIEW, "演出预览");
        assert_eq!(T_RECORD, "录制鼠标");
        assert_eq!(T_VIEW, "查看");
        assert_eq!(T_EDIT_TARGET, "编辑目标");
        assert_eq!(T_NO_VIDEO, "时间线暂无视频");
        assert_eq!(T_PICK_LIBRARY, "从素材库选择");
        assert_eq!(T_STAGE_NOTE, "仅预览 · 不操作真实桌面");
        assert_eq!(T_CHOOSE_MEDIA, "选择视频素材");
        assert_eq!(T_MANAGE_CLIPS, "管理视频片段");
        assert_eq!(T_DURATION_VALUE, "8.00 秒 · 按内容结束");
        assert_eq!(
            T_DURATION_HELP.join(""),
            "无固定时长上限。视频与动作之后可添加收尾时间。"
        );
        assert_eq!(
            T_TAIL_HELP.join(""),
            "内容结束后继续保持画面和图标状态；不会强制物理图标归位。"
        );
        assert_eq!(
            T_GAP_HELP.join(""),
            "作用于片段间空隙和动作尾段；首段之前没有末帧时显示黑场。"
        );
        assert_eq!(T_PLAYBACK_TITLE, "按时间线显示桌面");
        assert_eq!(
            T_PLAYBACK_BODY.join(""),
            "00:00.00 收起窗口。仅添加“恢复窗口”才恢复。"
        );
        assert_eq!(
            T_PLAYBACK_NOTE.join(""),
            "正式演出期间鼠标由剧本独占控制，屏幕下方持续显示退出提示。Ctrl + Alt + Esc 随时结束。"
        );
        assert_eq!(T_FOOTER, "正常播完不自动恢复窗口");
        assert_eq!(T_TIMELINE, "时间线");
        assert_eq!(T_SNAP, "吸附");
        assert_eq!(T_AUTO_JOIN, "自动衔接");
        assert_eq!(T_FIT_WINDOW, "适合窗口");
        assert_eq!(T_TRACK_SECONDS, "轨道 / 秒");
        assert_eq!(T_VIDEO_TRACK, "背景视频");
        assert_eq!(T_WINDOW_TRACK, "桌面窗口 1");
        assert_eq!(T_ADD_TRACK, "＋ 添加轨道");
        assert_eq!(T_DROP_NEW, "＋ 拖放动作到这里，自动创建轨道");
        assert_eq!(T_EMPTY_VIDEO, "把视频拖到这里，可添加多个片段");
        assert_eq!(T_SHOW_DESKTOP, "显示桌面");
        assert_eq!(T_END_LABEL, "结束 8.00s");
        assert_eq!(
            T_HELP_LEFT,
            "单击选中 · 双击定位 · 拖动片段移动 · Esc 取消拖动"
        );
        assert_eq!(T_HELP_RIGHT, "◆ 瞬时动作　 ┄ 物理运动继续");
        assert_eq!(LIBRARY_TABS, &["动作", "素材", "对象"]);
        assert_eq!(ACTION_CATEGORIES, &["图标", "力场", "窗口", "桌面", "鼠标"]);
        assert_eq!(
            ACTION_TOOLS,
            &["向外炸开", "自由下落", "轻盈漂浮", "自定义"]
        );
        assert_eq!(SIDEBAR_NAV[4], "演出工作室");
        assert_eq!(T_LIBRARY_ENTRY, "作品与草稿");
        assert_eq!(T_RECENT_HEADING, "最近编辑");
        assert_eq!(T_STARTER_SUMMARY, "示例编排");
        assert_eq!(T_STARTER_TITLE, "图标依次落下，再回到原位");
        assert_eq!(T_STARTER_DESC, "自动安排显示桌面、掉落和恢复。");
        assert_eq!(T_STARTER_APPLY, "应用示例编排");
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

    /// 无 GPU 的布局冒烟：CPU 光栅 1:1 跑完整屏，断言纯色采样点。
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
        assert_eq!(at(5, 5), [0x14, 0x14, 0x16], "顶栏 SHELL");
        assert_eq!(at(375, 750), [0x20, 0x20, 0x23], "素材库 EDITOR_PANEL");
        assert_eq!(at(1750, 750), [0x20, 0x20, 0x23], "属性面板 EDITOR_PANEL");
        assert_eq!(at(100, 1000), [0x14, 0x14, 0x16], "侧栏 SHELL");
        assert_eq!(at(760, 560), [0x00, 0x00, 0x00], "舞台黑场");
        assert_eq!(at(1000, 1000), [0x20, 0x20, 0x23], "轨道底板");
        assert_eq!(at(375, 1125), [0x29, 0x29, 0x2d], "轨道标签列");
    }
}
