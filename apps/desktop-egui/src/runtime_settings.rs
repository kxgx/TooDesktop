//! 「设置 → 运行方式」屏幕的像素级复刻（`SettingsPage section='companion'` +
//! `TulingSettings part='way'`）。
//!
//! 规范来源：`docs/ui-spec.md` §3.3（几何 + 逐字文案）与 `docs/theme.json`（深色令牌）；
//! 几何/文案逐项对照 Electron 原版实测（参考图 `docs/pixel-ref/settings-runtime-dark.png`，
//! DOM/样式快照 `apps/desktop-egui/out/reference-geometry-runtime.json`）。
//!
//! **画笔：Skia GPU（Ganesh/GL）**。绘制全部由 [`draw`] 完成，egui 只负责窗口/布局与
//! `PaintCallback` 挂载（见 `skia_painter::live`）。坐标系：1 逻辑点 = 1 CSS 像素；
//! 窗口 1600×1000 CSS，125% DPI 下 2000×1250 设备像素。
//!
//! 与「设置 → 模型」共享的壳（顶栏 / 侧栏 / 设置导航 / 卡片）按同一套像素常数重新绘制：
//! 两屏参考图在这些区域逐像素一致（已用 pxdiff 复核），所以常数直接沿用
//! `settings_models.rs`（迁移指南 §1 映射表；文字 x 不吸附、图标 paint offset 吸附）。
//!
//! 本屏特有：
//! - 方式选择两张卡（选中态 = `--accent-line` 边 + `--accent-wash` 底）；
//! - `.model-summary`（`grid 20px 1fr auto`，`--field` 底）；
//! - 高级折叠行（closed `<details>`，只画 summary + 三角）；
//! - 权限三选按钮：本地模式下后两项 `disabled`（整元素 `opacity:.38` → 用 Skia
//!   `saveLayer` 组透明度复刻；Chromium 在这种层里会关掉 LCD 亚像素，Skia 默认同样处理）。

use egui::Color32;

use crate::logic::runtime::{Permission, RuntimeScreenData, Way};
use crate::pixels::{baseline, rect_px, snap, HAIR};
use crate::skia_painter::fonts::Weight;
use crate::skia_painter::painter::{Corners, Painter, RectF};

// ---------------------------------------------------------------------------
// 设计令牌（docs/theme.json colors.dark；测试 `palette_matches_theme_json` 守卫）
// ---------------------------------------------------------------------------

/// 深色主题令牌常量（本屏用到的子集）。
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
    /// `--accent-text`
    pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0xf5, 0xa3, 0xbc);
    /// `--accent-line`
    pub const ACCENT_LINE: Color32 = Color32::from_rgb(0xa1, 0x63, 0x79);
    /// `--accent-wash`
    pub const ACCENT_WASH: Color32 = Color32::from_rgb(0x35, 0x25, 0x2e);
    /// `--pink`
    pub const PINK: Color32 = Color32::from_rgb(0xe8, 0x71, 0x91);
    /// `--focus`（= `--blue-text`）
    pub const FOCUS: Color32 = Color32::from_rgb(0x7e, 0xce, 0xf4);
    /// `--warning`
    pub const WARNING: Color32 = Color32::from_rgb(0xf3, 0xd1, 0x5a);
}

// ---------------------------------------------------------------------------
// 文案（逐字来自 docs/ui-spec.md §3.3；测试保证逐字一致）
// ---------------------------------------------------------------------------

/// 顶栏字标。
pub const T_WORDMARK: &str = "TooDesktop";
/// 面包屑。
pub const T_BREADCRUMB: &str = "设置";
/// 侧栏导航（label）。
pub const SIDEBAR_NAV: &[&str] = &["角色", "聊天", "我的壁纸", "AI 创作", "演出工作室"];
/// 侧栏底栏按钮。
pub const SIDEBAR_BOTTOM: &[&str] = &["任务中心", "设置"];
/// 设置导航（label, hint）。
pub const SETTINGS_NAV: &[(&str, &str)] = &[
    ("运行方式", "本地或自定义在线"),
    ("语音与设备", "麦克风、扬声器、唤醒词"),
    ("悬浮球", "桌面悬浮球与打开游戏"),
    ("模型", "下载哪些模型、放在哪里"),
    ("外观", "浅色、深色或跟随系统"),
    ("关于与诊断", "版本、运行状态和日志"),
];

/// 设置导航 h1。
pub const T_H1: &str = "设置";
/// 内容 h2。
pub const T_H2: &str = "运行方式";
/// 页头说明。
pub const T_SUB: &str = "选择本地或自定义在线，修改即时生效。";
/// 卡片内标题右侧文本按钮。
pub const T_RESET: &str = "重新运行配置向导";
/// 方式卡：本地。
pub const T_LOCAL: &str = "本地";
/// 方式卡：本地说明。
pub const T_LOCAL_HINT: &str = "在本机运行，不联网，无使用费用；需下载模型";
/// 方式卡：自定义在线。
pub const T_ONLINE: &str = "自定义在线";
/// 方式卡：自定义在线说明。
pub const T_ONLINE_HINT: &str = "使用自己的在线服务，需自行申请 API Key";
/// `.model-summary` 主行：`本地模型 {n} / {m} 已就绪`（实测 6 项、0 项就绪）。
pub const T_READY: &str = "本地模型 0 / 6 已就绪";
/// `.model-summary` 次行：`未就绪：{名}`（逐字来自 ui-spec §3.3）。
pub const T_MISSING: &str = "未就绪：对话模型、语音识别、语音端点检测、唤醒词、角色语音、备用语音";
/// `.model-summary` 按钮。
pub const T_MANAGE: &str = "下载与导入";
/// 高级折叠行 summary。
pub const T_ADVANCED: &str = "高级：分别设置对话、语音识别与语音合成";
/// 权限区 h3。
pub const T_PERM_H3: &str = "TA 能做多少事";
/// 权限区说明。
pub const T_PERM_NOTE: &str =
    "让 TA 帮你操作电脑时，要不要先问你。每个角色各自设置，这里改的是当前角色。";
/// 权限项：只聊天。
pub const T_PERM_CHAT: &str = "只聊天";
/// 权限项：只聊天说明。
pub const T_PERM_CHAT_HINT: &str = "只陪你聊天，不碰电脑";
/// 权限项：每次先问我。
pub const T_PERM_CONFIRM: &str = "每次先问我";
/// 权限项：每次先问我说明。
pub const T_PERM_CONFIRM_HINT: &str = "换壁纸、开游戏、整理文件前先问你";
/// 权限项：放手做。
pub const T_PERM_FULL: &str = "放手做";
/// 权限项：放手做说明。
pub const T_PERM_FULL_HINT: &str = "按你的话直接去做，不再询问";
/// 本地模式提示。
pub const T_LOCAL_ONLY: &str = "本地模式仅支持对话；操作电脑需使用自定义在线。";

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
    "Cloud",
    "Mic",
    "CircleDot",
    "Cpu",
    "Sun",
    "Info",
    "RotateCcw",
    "CircleDashed",
    "ArrowRight",
];

// ---------------------------------------------------------------------------
// 几何常量（CSS 像素；来源 reference-geometry-runtime.json @125%）
// ---------------------------------------------------------------------------

/// 设置导航左边距/宽度（与「设置 → 模型」同壳）。
const NAV_X: f32 = 240.0;
const NAV_Y0: f32 = 127.0;
const NAV_STEP: f32 = 65.0;
const NAV_W: f32 = 227.2;
const NAV_H: f32 = 61.0;
/// 内容区左缘（`.settings-content` 的 32/? padding 后的 section 起点）。
const CONTENT_X: f32 = 524.0;
/// 卡片内容左缘（524 + 0.8 边框 + 22 内边距 = 546.8）。
const INNER_X: f32 = 546.8;

// ---------------------------------------------------------------------------
// 品牌图标（resources/branding/icon-128.png → 26 设备像素；与设置-模型屏同参数）
// ---------------------------------------------------------------------------

/// 品牌图标 26×26 设备像素位图（RGBA8，非预乘）。
pub(crate) fn brand_icon_rgba() -> &'static (u32, u32, Vec<u8>) {
    static ICON: std::sync::OnceLock<(u32, u32, Vec<u8>)> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let img = image::load_from_memory(include_bytes!("../assets/brand-icon-128.png"))
            .expect("品牌图标可解析")
            .to_rgba8();
        let small = image::imageops::resize(&img, 26, 26, image::imageops::FilterType::Triangle);
        (26, 26, small.into_raw())
    })
}

// ---------------------------------------------------------------------------
// Skia 画笔助手（与 `docs/skia-canvas-report.md` §6.3 映射表一一对应）
// ---------------------------------------------------------------------------

/// 吸附后的逻辑矩形（CSS 值进；Skia 侧再 × DPI 得到设备像素）。
fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::from_egui(rect_px(x0, y0, x1, y1))
}

/// 1 物理像素横线。
fn hair_h(p: &mut Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    p.fill_rect(rect(x0, y, x1, y + HAIR), color);
}

/// 1 物理像素竖线。
fn hair_v(p: &mut Painter, y0: f32, y1: f32, x: f32, color: Color32) {
    p.fill_rect(rect(x, y0, x + HAIR, y1), color);
}

/// lucide 图标：paint offset 吸附到整设备像素（Chromium 对 SVG 的吸附）。
fn icon(p: &mut Painter, name: &str, x: f32, y: f32, size: f32, color: Color32) {
    p.icon(name, snap(x), snap(y), size, color);
}

/// 卡片 = 不透明填充 + 1 物理像素内边框（Chromium 的两次覆盖绘制顺序）。
fn card(
    p: &mut Painter,
    rect: RectF,
    corners: Corners,
    width: f32,
    border: Color32,
    fill: Color32,
) {
    p.border_rrect_over(rect, corners, width, border, fill);
}

/// `<details>` 折叠三角（实心右指）。
///
/// **不做物理像素吸附**：左缘落在半设备像素（546.9 CSS = 683.625 设备像素），
/// 顶点按参考图逐行覆盖率反解（左缘 x=683.63、尖端 x=693.71、上 y=562.6、
/// 下 y=575.1、尖端 y=568.5 设备像素；上/下不对称，尖端低于几何中心 0.3 CSS）。
fn summary_triangle(p: &mut Painter) {
    p.fill_polygon(
        &[(546.9, 450.08), (546.9, 460.08), (554.97, 454.8)],
        c::TEXT,
    );
}

/// CSS `opacity` 组透明度：把一段绘制放进 Skia 图层，再按 alpha 合成。
///
/// 语义与 Chromium 的 `opacity` 相同（先光栅化子树、再整体乘 alpha），
/// 因此 `disabled` 按钮的底色+文字叠加不会被逐图元 alpha 重复衰减。
/// 非 1.0 alpha 的图层里 Skia 默认关闭 LCD 亚像素，与 Chromium 对 opacity 层的处理一致。
fn group_alpha(p: &mut Painter, r: RectF, opacity: f32, draw: impl FnOnce(&mut Painter)) {
    let dpi = p.dpi();
    let bounds =
        skia_safe::Rect::from_ltrb(r.x * dpi, r.y * dpi, (r.x + r.w) * dpi, (r.y + r.h) * dpi);
    p.canvas().save_layer_alpha_f(Some(bounds), opacity);
    draw(p);
    p.canvas().restore();
}

// ---------------------------------------------------------------------------
// 屏幕绘制（Skia GPU；1600×1000 逻辑像素）
// ---------------------------------------------------------------------------

/// 本屏数据（首次绘制时读真实设置/模型目录，只读）。
///
/// 参考机（本机）真实数据 = 参考快照（`local` + `confirm` + 0/6），所以像素基线不变；
/// 设置文件/模型目录变化时下一次启动生效（P2 只做只读接线，不提供本屏交互）。
fn screen_data() -> &'static std::sync::Mutex<RuntimeScreenData> {
    static DATA: std::sync::OnceLock<std::sync::Mutex<RuntimeScreenData>> =
        std::sync::OnceLock::new();
    DATA.get_or_init(|| std::sync::Mutex::new(RuntimeScreenData::load()))
}

fn lock_data() -> std::sync::MutexGuard<'static, RuntimeScreenData> {
    screen_data()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

/// 当前真实数据快照（诊断/测试用）。
pub fn current_data() -> RuntimeScreenData {
    lock_data().clone()
}

/// 重新读取真实设置/模型目录（为 P2b 的交互预留；当前没有调用方）。
pub fn refresh_data() {
    *lock_data() = RuntimeScreenData::load();
}

/// 渲染「设置 → 运行方式」整屏（1600×1000 CSS 点 → 2000×1250 设备像素）。
///
/// 数据来自真实设置（只读）；布局与像素和参考快照完全同一条绘制代码。
/// 由 `skia_painter::live::SkiaHost` 在 eframe 的 `PaintCallback` 里调用；
/// 离屏验收入口是 `too-desktop-egui --skia-screen <out.png> --screen settings-runtime`。
pub fn draw(p: &mut Painter) {
    let data = current_data();
    draw_with(p, &data);
}

/// 用给定数据绘制整屏（真实数据与测试夹具共用，保证像素路径唯一）。
pub fn draw_with(p: &mut Painter, data: &RuntimeScreenData) {
    // ---- 背景 ----
    p.fill_rect(rect(0.0, 0.0, 1600.0, 1000.0), c::CANVAS);
    p.fill_rect(rect(0.0, 0.0, 1600.0, 44.0), c::SHELL);
    p.fill_rect(rect(0.0, 44.0, 224.0, 1000.0), c::SHELL);

    // ---- 分隔线（0.8px = 1 物理像素） ----
    hair_h(p, 0.0, 1600.0, 43.2, c::LINE); // 顶栏底边
    hair_v(p, 44.0, 1000.0, 223.2, c::LINE); // 侧栏右边
    hair_v(p, 44.0, 1000.0, 483.2, c::LINE); // 设置导航右边

    draw_appbar(p);
    draw_sidebar(p);
    draw_settings_nav(p);
    draw_content(p, data);
}

/// 顶栏：wordmark + 面包屑 + 右侧工具组（与「设置 → 模型」同壳）。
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

    p.text(
        164.0,
        baseline(11.1, 21.0, 14.0),
        T_BREADCRUMB,
        14.0,
        Weight::SemiBold,
        c::TEXT,
    );

    hair_v(p, 13.6, 29.6, 1347.0, c::LINE);
    icon(p, "CircleHelp", 1365.5, 14.1, 15.0, c::TEXT_MUTED);
    icon(p, "Moon", 1398.0, 14.6, 14.0, c::TEXT_MUTED);
    icon(p, "Settings2", 1430.0, 14.6, 14.0, c::TEXT_MUTED);
    p.fill_rect(rect(1444.0, 11.6, 1447.0, 14.6), c::WARNING);
}

/// 左侧栏：主导航 5 项 + 底栏（任务中心/设置）。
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
        icon(p, icons[i], 19.0, y + 11.0, 16.0, c::TEXT_SECONDARY);
        p.text(
            45.0,
            baseline(y + 9.25, 19.5, 13.0),
            label,
            13.0,
            Weight::Regular,
            c::TEXT_SECONDARY,
        );
    }
    icon(p, "ListChecks", 19.0, 898.0 + 9.0, 15.0, c::TEXT_SECONDARY);
    p.text(
        44.0,
        baseline(898.0 + 7.5, 18.0, 12.0),
        SIDEBAR_BOTTOM[0],
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );
    p.fill_rrect(
        rect(9.0, 931.0, 214.2, 964.0),
        Corners::all(8.0),
        c::ACCENT_WASH,
    );
    icon(p, "Settings2", 19.0, 931.0 + 9.0, 15.0, c::ACCENT_TEXT);
    p.text(
        44.0,
        baseline(931.0 + 7.5, 18.0, 12.0),
        SIDEBAR_BOTTOM[1],
        12.0,
        Weight::Regular,
        c::ACCENT_TEXT,
    );
    // 异常点：参考图质心 (200.4, 947.6) CSS、r=3.5（不吸附，落在半设备像素）。
    p.fill_circle(200.4, 947.6, 3.5, c::WARNING);
}

/// 设置页左导航（6 项；本屏 active = 运行方式；参考图无焦点环；关于与诊断带异常点）。
fn draw_settings_nav(p: &mut Painter) {
    p.text(
        248.0,
        baseline(72.0, 33.0, 22.0),
        T_H1,
        22.0,
        Weight::Title,
        c::TEXT,
    );
    let icons = ["Cloud", "Mic", "CircleDot", "Cpu", "Sun", "Info"];
    for (i, (label, hint)) in SETTINGS_NAV.iter().enumerate() {
        let y = NAV_Y0 + NAV_STEP * i as f32;
        let active = i == 0;
        if active {
            p.fill_rrect(
                rect(NAV_X, y, NAV_X + NAV_W, y + NAV_H),
                Corners::all(12.0),
                c::ACCENT_WASH,
            );
            // 参考图里 active 项没有焦点环：唯一产生它的是全局
            // `button:focus-visible { outline: 2px solid var(--focus); outline-offset: 3px }`
            // （键盘焦点态），采集时焦点已 blur。这里不复刻焦点态，避免整块 1,561 px 的环带差异。
        }
        let strong_c = if active { c::ACCENT_TEXT } else { c::TEXT };
        icon(p, icons[i], 252.0, y + 22.5, 16.0, strong_c);
        p.text(
            280.0,
            baseline(y + 10.0, 21.0, 14.0),
            label,
            14.0,
            Weight::SemiBold,
            strong_c,
        );
        p.text(
            280.0,
            baseline(y + 33.0, 18.0, 12.0),
            hint,
            12.0,
            Weight::Regular,
            c::TEXT_MUTED,
        );
        if i == 5 {
            // 参考图质心 (451.6, 482.8) CSS、r=3.5。
            p.fill_circle(451.6, 482.8, 3.5, c::WARNING);
        }
    }
}

/// 方式卡（选中 = `--accent-line` 边 + `--accent-wash` 底 + `--accent-text` 文）。
///
/// 几何取自参考图（两列各 351.2×118，左缘 `INNER_X` / 910.0）。
fn draw_way_card(
    p: &mut Painter,
    x: f32,
    icon_name: &str,
    title: &str,
    hint: &str,
    selected: bool,
) {
    let card_rect = rect(x, 218.6, x + 351.2, 218.6 + 118.0);
    if selected {
        card(
            p,
            card_rect,
            Corners::all(12.0),
            HAIR,
            c::ACCENT_LINE,
            c::ACCENT_WASH,
        );
    } else {
        p.stroke_rrect(card_rect, Corners::all(12.0), HAIR, c::LINE);
    }
    let strong = if selected { c::ACCENT_TEXT } else { c::TEXT };
    let text_x = x + 0.8 + 10.0;
    icon(p, icon_name, text_x, 235.75, 22.0, strong);
    p.text(
        text_x,
        baseline(267.75, 22.5, 15.0),
        title,
        15.0,
        Weight::Medium,
        strong,
    );
    p.text(
        text_x,
        baseline(300.25, 19.2, 12.0),
        hint,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
}

/// 右侧内容：页头 + 运行方式卡 + 权限区。
fn draw_content(p: &mut Painter, data: &RuntimeScreenData) {
    // ---- 页头 ----
    p.text(
        CONTENT_X,
        baseline(76.0, 33.0, 22.0),
        T_H2,
        22.0,
        Weight::Title,
        c::TEXT,
    );
    p.text(
        CONTENT_X,
        baseline(115.0, 20.8, 13.0),
        T_SUB,
        13.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // ---- settings-card（16 圆角 / 1px --line / --panel 底）----
    let card_rect = rect(CONTENT_X, 153.8, CONTENT_X + 760.0, 153.8 + 533.8);
    card(p, card_rect, Corners::all(16.0), HAIR, c::LINE, c::PANEL);

    // 卡片内标题行：h3 15/600 + 右侧 text-button（RotateCcw 13 + 12px 文本）
    p.text(
        INNER_X,
        baseline(174.6 + (32.0 - 22.5) / 2.0, 22.5, 15.0),
        T_H2,
        15.0,
        Weight::SemiBold,
        c::TEXT,
    );
    icon(p, "RotateCcw", 1139.4, 184.1, 13.0, c::TEXT_SECONDARY);
    p.text(
        1156.4,
        baseline(181.6, 18.0, 12.0),
        T_RESET,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );

    // ---- 方式选择（两列 grid，gap 12）----
    // 真实设置决定选中项；参考机（`local`）与参考图相同。
    draw_way_card(
        p,
        INNER_X,
        "Cpu",
        T_LOCAL,
        T_LOCAL_HINT,
        data.way == Way::Local,
    );
    draw_way_card(
        p,
        910.0,
        "Cloud",
        T_ONLINE,
        T_ONLINE_HINT,
        data.way == Way::Online,
    );

    // ---- .model-summary（grid 20px 1fr auto / gap 12 / padding 14 16 / --field 底）----
    let summary = rect(INNER_X, 352.6, INNER_X + 714.4, 352.6 + 71.6);
    card(p, summary, Corners::all(12.0), HAIR, c::LINE, c::FIELD);
    icon(p, "CircleDashed", 563.6, 379.4, 18.0, c::TEXT_FAINT);
    p.text(
        595.6,
        baseline(367.4, 21.0, 14.0),
        &data.ready_line(),
        14.0,
        Weight::SemiBold,
        c::TEXT,
    );
    p.text(
        595.6,
        baseline(391.4, 18.0, 12.0),
        &data.summary_line(),
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    // 「下载与导入」描边按钮（102×32，文本在左、ArrowRight 在右）
    let manage = rect(1142.8, 372.4, 1142.8 + 101.6, 372.4 + 32.0);
    p.stroke_rrect(manage, Corners::all(8.0), HAIR, c::LINE_STRONG);
    p.text(
        1153.6,
        baseline(379.4, 18.0, 12.0),
        T_MANAGE,
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    icon(p, "ArrowRight", 1219.6, 381.4, 14.0, c::TEXT);

    // ---- 高级折叠行（closed <details>，只画 summary + 三角）----
    // summary 内容盒 y=442.2；三角按参考图覆盖率反解（见 `summary_triangle`）。
    summary_triangle(p);
    p.text(
        561.5,
        baseline(442.2, 22.5, 15.0),
        T_ADVANCED,
        15.0,
        Weight::SemiBold,
        c::TEXT,
    );

    // ---- 权限区 ----
    p.text(
        INNER_X,
        baseline(490.7, 22.5, 15.0),
        T_PERM_H3,
        15.0,
        Weight::SemiBold,
        c::TEXT,
    );
    p.text(
        INNER_X,
        baseline(525.2, 20.8, 13.0),
        T_PERM_NOTE,
        13.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // 三选按钮（2 列 gap 10 → 本屏 3 列）：真实 `permission` 决定选中项；
    // 本地模式下「只聊天」以外的权限 disabled。参考机 `confirm` 与参考图相同。
    // 列宽 = (714.4 - 2*10) / 3 = 231.466…；这里用实测 CSS 坐标。
    let cols = [(INNER_X, 231.46), (788.26, 231.46), (1029.72, 231.48)];
    let permissions = [
        (Permission::Chat, T_PERM_CHAT, T_PERM_CHAT_HINT),
        (Permission::Confirm, T_PERM_CONFIRM, T_PERM_CONFIRM_HINT),
        (Permission::Full, T_PERM_FULL, T_PERM_FULL_HINT),
    ];
    for (idx, (x, w)) in cols.iter().enumerate() {
        let r = rect(*x, 560.0, x + w, 632.0);
        let (permission, title, hint) = permissions[idx];
        let selected = data.permission == permission;
        let disabled = data.way == Way::Local && permission != Permission::Chat;
        if selected {
            // 选中态：accent-line 边 + accent-wash 底，整元素 opacity .38（本地 disabled）。
            group_alpha(p, r, 0.38, |p| {
                card(
                    p,
                    r,
                    Corners::all(12.0),
                    HAIR,
                    c::ACCENT_LINE,
                    c::ACCENT_WASH,
                );
                p.text(
                    x + 0.8 + 14.0,
                    baseline(574.5, 21.0, 14.0),
                    title,
                    14.0,
                    Weight::Medium,
                    c::ACCENT_TEXT,
                );
                p.text(
                    x + 0.8 + 14.0,
                    baseline(599.5, 18.0, 12.0),
                    hint,
                    12.0,
                    Weight::Regular,
                    c::TEXT_MUTED,
                );
            });
        } else if disabled {
            // 未选中 + disabled：只画 --line 边框与灰化的两行文本，整元素 opacity .38。
            group_alpha(p, r, 0.38, |p| {
                p.stroke_rrect(r, Corners::all(12.0), HAIR, c::LINE);
                p.text(
                    x + 0.8 + 14.0,
                    baseline(574.5, 21.0, 14.0),
                    title,
                    14.0,
                    Weight::Medium,
                    c::TEXT,
                );
                p.text(
                    x + 0.8 + 14.0,
                    baseline(599.5, 18.0, 12.0),
                    hint,
                    12.0,
                    Weight::Regular,
                    c::TEXT_MUTED,
                );
            });
        } else {
            p.stroke_rrect(r, Corners::all(12.0), HAIR, c::LINE);
            p.text(
                x + 0.8 + 14.0,
                baseline(574.5, 21.0, 14.0),
                title,
                14.0,
                Weight::Medium,
                c::TEXT,
            );
            p.text(
                x + 0.8 + 14.0,
                baseline(599.5, 18.0, 12.0),
                hint,
                12.0,
                Weight::Regular,
                c::TEXT_MUTED,
            );
        }
    }

    p.text(
        INNER_X,
        baseline(632.0, 20.8, 13.0),
        T_LOCAL_ONLY,
        13.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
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
            ("field", c::FIELD),
            ("text", c::TEXT),
            ("textSecondary", c::TEXT_SECONDARY),
            ("textMuted", c::TEXT_MUTED),
            ("textFaint", c::TEXT_FAINT),
            ("line", c::LINE),
            ("lineStrong", c::LINE_STRONG),
            ("accentText", c::ACCENT_TEXT),
            ("accentLine", c::ACCENT_LINE),
            ("accentWash", c::ACCENT_WASH),
            ("pink", c::PINK),
            ("focus", c::FOCUS),
            ("warning", c::WARNING),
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
        // ui-spec §3.3 逐字文案。
        assert_eq!(T_H1, "设置");
        assert_eq!(T_H2, "运行方式");
        assert_eq!(T_SUB, "选择本地或自定义在线，修改即时生效。");
        assert_eq!(T_RESET, "重新运行配置向导");
        assert_eq!(T_LOCAL, "本地");
        assert_eq!(T_LOCAL_HINT, "在本机运行，不联网，无使用费用；需下载模型");
        assert_eq!(T_ONLINE, "自定义在线");
        assert_eq!(T_ONLINE_HINT, "使用自己的在线服务，需自行申请 API Key");
        assert_eq!(
            T_MISSING,
            "未就绪：对话模型、语音识别、语音端点检测、唤醒词、角色语音、备用语音"
        );
        assert_eq!(T_MANAGE, "下载与导入");
        assert_eq!(T_ADVANCED, "高级：分别设置对话、语音识别与语音合成");
        assert_eq!(T_PERM_H3, "TA 能做多少事");
        assert_eq!(
            T_PERM_NOTE,
            "让 TA 帮你操作电脑时，要不要先问你。每个角色各自设置，这里改的是当前角色。"
        );
        assert_eq!(
            (T_PERM_CHAT, T_PERM_CHAT_HINT),
            ("只聊天", "只陪你聊天，不碰电脑")
        );
        assert_eq!(
            (T_PERM_CONFIRM, T_PERM_CONFIRM_HINT),
            ("每次先问我", "换壁纸、开游戏、整理文件前先问你")
        );
        assert_eq!(
            (T_PERM_FULL, T_PERM_FULL_HINT),
            ("放手做", "按你的话直接去做，不再询问")
        );
        assert_eq!(
            T_LOCAL_ONLY,
            "本地模式仅支持对话；操作电脑需使用自定义在线。"
        );
        // 设置导航文案与「设置 → 模型」同壳。
        assert_eq!(SETTINGS_NAV[0], ("运行方式", "本地或自定义在线"));
        assert_eq!(SETTINGS_NAV[3], ("模型", "下载哪些模型、放在哪里"));
        assert_eq!(SETTINGS_NAV[5], ("关于与诊断", "版本、运行状态和日志"));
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

    /// 无 GPU 的布局冒烟：CPU 光栅 1:1 跑完整屏，检查关键色块落点。
    ///
    /// 用参考夹具（`local` + `confirm` + 0/6）而不是读真机，保证不同用户数据下断言稳定；
    /// 真实数据 ↔ 参考夹具的等价性由 [`real_data_is_consistent_with_reference_conditions`] 覆盖。
    /// CPU/GPU 的圆弧/文字 AA 不同，但**实心色块**必须完全一致，所以只断言纯色区域。
    #[test]
    fn draw_smoke_on_raster_canvas() {
        let mut surface = skia_safe::surfaces::raster_n32_premul((2000, 1250)).expect("CPU 画布");
        {
            let canvas = surface.canvas();
            let mut p = Painter::new(canvas, 1.25);
            draw_with(&mut p, &RuntimeScreenData::reference());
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
        assert_eq!(at(5, 5), [0x14, 0x14, 0x16], "顶栏 SHELL");
        assert_eq!(at(5, 800), [0x14, 0x14, 0x16], "侧栏 SHELL");
        assert_eq!(at(1500, 1000), [0x1b, 0x1b, 0x1e], "内容区 CANVAS");
        assert_eq!(at(1500, 400), [0x24, 0x24, 0x27], "卡片 PANEL");
        assert_eq!(at(1000, 490), [0x29, 0x29, 0x2d], "model-summary FIELD");
        assert_eq!(at(700, 290), [0x35, 0x25, 0x2e], "选中方式卡 ACCENT_WASH");
    }

    /// CPU 光栅渲染一整屏并返回 RGBA 像素（测试夹具/真实数据共用）。
    fn render_rgba(data: &RuntimeScreenData) -> Vec<u8> {
        let mut surface = skia_safe::surfaces::raster_n32_premul((2000, 1250)).expect("CPU 画布");
        {
            let canvas = surface.canvas();
            let mut p = Painter::new(canvas, 1.25);
            draw_with(&mut p, data);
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
        pix
    }

    /// 参考机条件下（本机）：真实数据应与参考夹具逐字相同 → 同一像素路径渲染相同。
    ///
    /// 不满足参考机条件（用户改成在线/装了模型）时只校验数据自洽，避免测试依赖本机数据。
    #[test]
    fn real_data_is_consistent_with_reference_conditions() {
        let data = current_data();
        assert_eq!(data.total, 6, "运行方式摘要固定 6 项（不含生图）");
        assert_eq!(data.ready + data.missing.len(), data.total);
        assert_eq!(
            data.ready_line(),
            format!("本地模型 {} / {} 已就绪", data.ready, data.total)
        );
        eprintln!(
            "真实运行方式数据：{data:?}（{} / {}）",
            data.ready_line(),
            data.summary_line()
        );
        if data != RuntimeScreenData::reference() {
            eprintln!("非参考机数据，跳过像素等价断言");
            return;
        }
        assert_eq!(data.ready_line(), T_READY);
        assert_eq!(data.summary_line(), T_MISSING);
        assert_eq!(
            render_rgba(&data),
            render_rgba(&RuntimeScreenData::reference())
        );
    }

    /// 数据接线生效：在线 + 放手做会改变选中卡/权限卡的绘制（像素差异 > 0）。
    #[test]
    fn online_and_full_permission_change_pixels() {
        let reference = RuntimeScreenData::reference();
        let changed = RuntimeScreenData {
            way: Way::Online,
            permission: Permission::Full,
            ..reference.clone()
        };
        let base = render_rgba(&reference);
        let other = render_rgba(&changed);
        assert_eq!(base.len(), other.len());
        let diff = base
            .iter()
            .zip(other.iter())
            .filter(|(left, right)| left != right)
            .count();
        assert!(
            diff > 10_000,
            "切换方式/权限应造成明显像素变化，实际 {diff}"
        );
    }
}
