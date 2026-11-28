//! 「主窗口聊天页」屏幕的像素级复刻（`page='chat'`，`TulingChatPage`）。
//!
//! 规范来源：`docs/ui-spec.md` §3.1/§3.0 与 `docs/theme.json`（深色令牌）。
//! 几何/文案逐项对照 Electron 原版实测
//! （`apps/desktop-egui/out/reference-geometry-chat.json`、`out/dom-chat.json`，参考图
//! `docs/pixel-ref/chat-dark.png`，1600×1000 CSS @125% DPI）。
//!
//! **画笔：Skia GPU（Ganesh/GL）**。本屏是第二块迁移到 Skia 的屏幕（先例
//! [`crate::settings_models`]）：绘制全部由 [`draw`] 完成（Skia `Painter`），egui 只负责
//! 窗口/布局/输入与 `PaintCallback` 挂载（见 `skia_painter::live`）。旧 egui 画笔实现已删除，
//! 不再维护两套绘制代码。
//!
//! 坐标系：**1 逻辑点 = 1 CSS 像素**（窗口 1600×1000 点，125% DPI 下 1 点 = 1.25 物理像素）。
//! 矩形/边框边缘吸附到物理像素网格（Chromium 的像素吸附）；文字基线按 Blink 行盒公式
//! `baseline = top + (line_height - 1.2em)/2 + ascent`（ascent = 1em）取整物理像素；
//! **文字 x 不吸附**（Chromium 保留分数设备像素，Skia 逐字形量化到 1/64 设备像素）。
//! 文字起点优先取参考图 DOM 实测的逐字 origin（`out/dom-chat.json` 的 `chars[0].rect.x`），
//! 而不是 egui 版为整像素网格吸附过的值——这是迁移后文字归零的关键（见迁移指南坑 8）。

use std::sync::OnceLock;

use egui::Color32;

use crate::pixels::{baseline, rect_px, snap, HAIR};
use crate::skia_painter::fonts::Weight;
use crate::skia_painter::painter::{Corners, Painter, RectF};

// ---------------------------------------------------------------------------
// 设计令牌（docs/theme.json colors.dark + 参考图实测合成色）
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
    /// `--accent-line`
    pub const ACCENT_LINE: Color32 = Color32::from_rgb(0xa1, 0x63, 0x79);
    /// `--accent-wash`
    pub const ACCENT_WASH: Color32 = Color32::from_rgb(0x35, 0x25, 0x2e);
    /// `--pink`
    pub const PINK: Color32 = Color32::from_rgb(0xe8, 0x71, 0x91);
    /// `--focus`
    pub const FOCUS: Color32 = Color32::from_rgb(0x7e, 0xce, 0xf4);
    /// `--warning`
    pub const WARNING: Color32 = Color32::from_rgb(0xf3, 0xd1, 0x5a);
    /// `--generation-success`（在线点）
    pub const GENERATION_SUCCESS: Color32 = Color32::from_rgb(0x73, 0xb8, 0x8a);

    /// 舞台背景 `--preview-bg`（#111113）。
    pub const PREVIEW_BG: Color32 = Color32::from_rgb(0x11, 0x11, 0x13);

    /// 参考图实测：状态胶囊 / 语音 dock 背景
    /// （`--image-caption-bg` rgba(25,25,25,.79) 合成到 #111113 后的最终值）。
    pub const CAPTION_BG: Color32 = Color32::from_rgb(0x18, 0x18, 0x18);
    /// 参考图实测：打断按钮底 `--media-control-bg` 合成值。
    pub const STOP_BG: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x2a);
    /// 参考图实测：打断按钮 1px 边（`--media-control-line` 合成值）。
    pub const STOP_LINE: Color32 = Color32::from_rgb(0x65, 0x65, 0x65);
    /// 参考图实测：打断文字（rgba(255,255,255,.68) 合成值）。
    pub const STOP_TEXT: Color32 = Color32::from_rgb(0xbb, 0xbb, 0xbb);
    /// 参考图实测：发送按钮底（primary 38% 合成到合成器框底）。
    pub const SEND_BG: Color32 = Color32::from_rgb(0x6c, 0x45, 0x53);
    /// 参考图实测：发送箭头（primary-text 38% 合成值）。
    pub const SEND_ICON: Color32 = Color32::from_rgb(0x21, 0x19, 0x1f);
    /// 参考图实测：textarea placeholder（整字覆盖处众数）。
    pub const PLACEHOLDER: Color32 = Color32::from_rgb(0x75, 0x75, 0x75);
    /// 头像人物剪影：`#c9b8c4` @55% 合成到 `--accent-wash`（参考图实测 #877681）。
    pub const AVATAR_FIGURE: Color32 = Color32::from_rgb(0x87, 0x76, 0x81);
}

// ---------------------------------------------------------------------------
// 文案（逐字来自 docs/ui-spec.md §3.1/§3.0；测试保证逐字一致）
// ---------------------------------------------------------------------------

/// 顶栏字标。
pub const T_WORDMARK: &str = "TooDesktop";
/// 面包屑（pageTitles.chat）。
pub const T_BREADCRUMB: &str = "聊天";
/// 侧栏导航项（label）。
pub const SIDEBAR_NAV: &[&str] = &["角色", "聊天", "我的壁纸", "AI 创作", "演出工作室"];
/// 侧栏底栏按钮。
pub const SIDEBAR_BOTTOM: &[&str] = &["任务中心", "设置"];

/// 舞台状态（phaseLabel.idle）。
pub const T_STATUS: &str = "语音未开启";
/// 语音 dock 按钮。
pub const T_MIC: &str = "开始语音聊天";
pub const T_STOP: &str = "打断";

/// 角色名（h2）。
pub const T_WHO: &str = "图零零";
/// 在线态（本地运行）。
pub const T_PRESENCE: &str = "本地运行";
/// 权限胶囊。
pub const T_PERMISSION: &str = "只聊天";

/// 配置横条。
pub const T_SETUP: &str = "尚未配置对话模型。";
pub const T_DOWNLOAD: &str = "下载本地模型";
pub const T_CONFIGURE: &str = "自己配置在线服务";

/// 时间分隔。
pub const T_TIME_1: &str = "今天 09:20";
pub const T_TIME_2: &str = "今天 10:05";

/// 消息（逐字；多行消息按参考图实测换行位置切分，拼接后逐字等于规范原文）。
pub const MSG_A1: &str = "早上好呀！今天想做点什么？";
pub const MSG_U1: &str = "陪我聊聊吧，今天有点累。";
pub const MSG_A2: &str = "好呀，我在呢。";
pub const MSG_A3: &[&str] = &["发生什么了？跟我说说吧，说完可能会轻松", "一点。"];
pub const MSG_U2: &str = "昨天加班到很晚，今天一直没什么精神。";
pub const MSG_A4: &[&str] = &[
    "辛苦啦。要不要先休息一会儿？我可以放首",
    "歌，或者就这样安安静静陪着你。",
];

/// 合成器 placeholder 与底部小字。
pub const T_PLACEHOLDER: &str = "和图零零说点什么…";
pub const T_COMPOSER_SMALL: &str = "Enter 发送 · Shift+Enter 换行";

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
    "MessageCircle",
    "Trash2",
    "ChevronDown",
    "Mic",
    "Square",
    "ArrowUp",
];

// ---------------------------------------------------------------------------
// 品牌图标（resources/branding/icon-128.png，缩放到 26 物理像素绘制）
// ---------------------------------------------------------------------------

/// 品牌图标 26×26 设备像素位图（RGBA8，非预乘）。
///
/// 与「设置 → 模型」共用同一份预缩放位图（`settings_models::brand_icon_rgba`）：
/// Chromium 把 `<img>` 的绘制矩形吸附成整设备像素 (38,14)-(64,40) = 26×26，
/// 128→26 的缩放核实测为**双线性族**（`FilterType::Triangle`），`Lanczos3` 会多 30% 差异。
pub(crate) fn brand_icon_rgba() -> &'static (u32, u32, Vec<u8>) {
    static ICON: OnceLock<(u32, u32, Vec<u8>)> = OnceLock::new();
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

/// 1 物理像素横线（`x0..x1` 为 CSS 坐标，y 为 CSS 线位置 [y, y+HAIR]）。
fn hair_h(p: &mut Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    p.fill_rect(rect(x0, y, x1, y + HAIR), color);
}

/// 1 物理像素竖线。
fn hair_v(p: &mut Painter, y0: f32, y1: f32, x: f32, color: Color32) {
    p.fill_rect(rect(x, y0, x + HAIR, y1), color);
}

/// lucide 图标：Chromium 对 SVG 的 paint offset 做整设备像素吸附（验证卡实测更准）。
fn icon(p: &mut Painter, name: &str, x: f32, y: f32, size: f32, color: Color32) {
    p.icon(name, snap(x), snap(y), size, color);
}

/// 变换容器内的图标（语音 dock）：SVG 的 paint offset 在**变换前**已落在整设备像素，
/// 施加分数平移后位置是分数（不能吸附）。与 dock/mic/stop 的分数矩形同一规则。
fn icon_raw(p: &mut Painter, name: &str, x: f32, y: f32, size: f32, color: Color32) {
    p.icon(name, x, y, size, color);
}

/// 不透明卡片/按钮 = 1 物理像素内边框 + 填充（先边框色再内圆角，两遍覆盖）。
///
/// 与 Chromium 对不透明背景的 box 绘制顺序一致（见 `settings_models::card`）。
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

// ---------------------------------------------------------------------------
// 屏幕绘制（Skia GPU；1600×1000 逻辑像素）
// ---------------------------------------------------------------------------

/// 渲染「主窗口聊天页」整屏（1600×1000 CSS 点 → 2000×1250 设备像素）。
///
/// 由 `skia_painter::live::SkiaHost` 在 eframe 的 `PaintCallback` 里调用；
/// 离屏验收入口是 `too-desktop-egui --skia-screen <out.png> --screen chat`。
pub fn draw(p: &mut Painter) {
    draw_base(p, true, true);
}

/// 同一屏的「弹层底图」：供覆盖在聊天页之上的弹层屏（任务中心）复用。
///
/// 原版在任意 `.health-backdrop` / `dialog[open]` 存在时有三处可见差异：
/// 1. 顶栏导览问号（`TourButton`）不渲染（`guided-tour.tsx` 的 `dialogOpen()` 把
///    `.health-backdrop` 也算了进去），右侧工具组分隔线从 1347.2 右移到 1379.2；
/// 2. `Drawer` 挂载时把焦点移到关闭按钮 → 侧栏「聊天」激活行的 `:focus-visible`
///    焦点环消失（`docs/pixel-ref/task-center-dark.png` 实测确认）；
/// 3. 侧栏/主区被 `inert`（不影响像素）。
///
/// 其余区域与 [`draw`] 逐像素一致（`out/task-center-background.png` 对
/// `docs/pixel-ref/chat-dark.png` 的差异只有焦点环 1,300 px）。
pub fn draw_under_overlay(p: &mut Painter) {
    draw_base(p, false, false);
}

fn draw_base(p: &mut Painter, tour: bool, focus: bool) {
    // ---- 外壳底色（§3.0）----
    p.fill_rect(rect(0.0, 0.0, 1600.0, 1000.0), c::CANVAS);
    p.fill_rect(rect(0.0, 0.0, 1600.0, 44.0), c::SHELL);
    p.fill_rect(rect(0.0, 44.0, 224.0, 1000.0), c::SHELL);

    // ---- 外壳分隔线（0.8px = 1 物理像素）----
    hair_h(p, 0.0, 1600.0, 43.2, c::LINE); // 顶栏底边
    hair_v(p, 44.0, 1000.0, 223.2, c::LINE); // 侧栏右边

    draw_appbar(p, tour);
    draw_sidebar(p, focus);
    draw_stage(p);
    draw_chat(p);
}

/// 顶栏：wordmark + 面包屑 + 右侧工具组（帮助/主题/运行状态）。
///
/// `tour=false` 时不画导览问号，并把工具组分隔线右移 32px（弹层打开态，
/// 见 [`draw_under_overlay`]）；主题/状态图标由右对齐定位，位置不变。
fn draw_appbar(p: &mut Painter, tour: bool) {
    // wordmark：图标 21×21 + 字标 + 4×4 粉点（DOM: SPAN x=58.188，line-height 13）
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

    // 面包屑（DOM: STRONG x=164、line-height 21、14px/600）
    p.text(
        164.0,
        baseline(11.1, 21.0, 14.0),
        T_BREADCRUMB,
        14.0,
        Weight::SemiBold,
        c::TEXT,
    );

    // 工具组分隔竖线 + 三个图标按钮
    if tour {
        hair_v(p, 13.6, 29.6, 1347.0, c::LINE);
        icon(p, "CircleHelp", 1365.5, 14.1, 15.0, c::TEXT_MUTED);
    } else {
        hair_v(p, 13.6, 29.6, 1379.2, c::LINE);
    }
    icon(p, "Moon", 1398.0, 14.6, 14.0, c::TEXT_MUTED);
    icon(p, "Settings2", 1430.0, 14.6, 14.0, c::TEXT_MUTED);
    // 运行状态点（3.2×2.4 CSS = 4×3 物理像素，warning = 有需要处理的问题）
    p.fill_rect(rect(1444.0, 11.6, 1447.0, 14.6), c::WARNING);
}

/// 左侧栏：主导航 5 项（聊天 active+焦点环）+ 底栏（任务中心/设置）。
///
/// `focus=false` 时不画「聊天」行的 `:focus-visible` 焦点环（弹层打开时焦点被
/// `Drawer` 移走，见 [`draw_under_overlay`]）。
fn draw_sidebar(p: &mut Painter, focus: bool) {
    let icons = [
        "UsersRound",
        "MessageCircleHeart",
        "Monitor",
        "Workflow",
        "Clapperboard",
    ];
    for (i, label) in SIDEBAR_NAV.iter().enumerate() {
        let y = 58.0 + 42.0 * i as f32;
        if i == 1 {
            // active：background var(--hover)；icon --accent-text；text --text（§2.3）
            p.fill_rrect(rect(9.0, y, 214.2, y + 38.0), Corners::all(8.0), c::HOVER);
            // 焦点环：CSS `outline: 2px solid var(--focus); outline-offset: 2px`。
            // outline 的圆角 = border-radius(8) + outline-offset(3.2) = 11.2；
            // 参考图实测环带像素吸附为恰好 2 物理像素（描边 1.6 CSS）。
            if focus {
                p.stroke_rrect(
                    rect(5.8, y - 3.2, 217.4, y + 41.2),
                    Corners::all(11.2),
                    1.6,
                    c::FOCUS,
                );
            }
        }
        let icon_c = if i == 1 {
            c::ACCENT_TEXT
        } else {
            c::TEXT_SECONDARY
        };
        let label_c = if i == 1 { c::TEXT } else { c::TEXT_SECONDARY };
        icon(p, icons[i], 19.0, y + 11.0, 16.0, icon_c);
        p.text(
            45.0,
            baseline(y + 9.25, 19.5, 13.0),
            label,
            13.0,
            Weight::Regular,
            label_c,
        );
    }
    // 底栏：任务中心（DOM: SPAN x=44、line-height 18）
    icon(p, "ListChecks", 19.0, 907.0, 15.0, c::TEXT_SECONDARY);
    p.text(
        44.0,
        baseline(905.5, 18.0, 12.0),
        SIDEBAR_BOTTOM[0],
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );
    // 底栏：设置（本页非 active，二次色）+ 异常点
    icon(p, "Settings2", 19.0, 940.0, 15.0, c::TEXT_SECONDARY);
    p.text(
        44.0,
        baseline(938.5, 18.0, 12.0),
        SIDEBAR_BOTTOM[1],
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );
    p.fill_circle(200.8, 947.6, 3.5, c::WARNING);
}

/// 左：舞台（状态胶囊 + 语音 dock）。
fn draw_stage(p: &mut Painter) {
    p.fill_rrect(
        rect(240.0, 60.0, 1148.0, 984.0),
        Corners::all(16.0),
        c::PREVIEW_BG,
    );

    // 状态胶囊：top/left 16px；padding 6px 12px；12px；圆点 7×7。
    p.fill_rrect(
        rect(256.0, 76.0, 355.0, 106.0),
        Corners::all(15.0),
        c::CAPTION_BG,
    );
    p.fill_circle(271.6, 90.8, 3.5, c::TEXT_FAINT);
    p.text(
        283.0,
        baseline(82.0, 18.0, 12.0),
        T_STATUS,
        12.0,
        Weight::Regular,
        Color32::WHITE,
    );

    // 语音 dock：bottom 20px 水平居中；padding 8px；radius 999px；gap 10px。
    //
    // dock 是带 `transform: translateX(-50%)` 的居中容器：Chromium 先把**变换前**的
    // 布局矩形吸附到整设备像素，再施加分数平移（-宽/2）。因此实际绘制矩形不是 DOM
    // `getBoundingClientRect` 的 560.9..827.1，而是 701.625..1033.625 设备像素
    // = 561.3..826.9 CSS；下面的 dock/mic/stop 都用这组**分数**矩形（不要吸附）。
    p.fill_rrect(
        RectF::ltrb(561.3, 904.0, 826.9, 964.0),
        Corners::all(30.0),
        c::CAPTION_BG,
    );
    // 麦克按钮（primary 态；同上：变换前吸附 877.5→878、1072.0，平移 -166.375）
    p.fill_rrect(
        RectF::ltrb(569.3, 912.0, 724.5, 956.0),
        Corners::all(22.0),
        c::PRIMARY_BG,
    );
    icon_raw(p, "Mic", 591.7, 925.0, 18.0, c::PRIMARY_TEXT);
    p.text(
        617.7,
        baseline(923.5, 21.0, 14.0),
        T_MIC,
        14.0,
        Weight::Medium,
        c::PRIMARY_TEXT,
    );
    // 打断（disabled 空闲态；变换后 918.625..1023.625 设备像素 = 734.9..818.9 CSS）
    card(
        p,
        RectF::ltrb(734.9, 912.0, 818.9, 956.0),
        Corners::all(22.0),
        HAIR,
        c::STOP_LINE,
        c::STOP_BG,
    );
    icon(p, "Square", 753.3, 927.5, 13.0, c::STOP_TEXT);
    // 打断文案：参考图质心反推 origin = 965.390625 设备像素 = 772.3125 CSS
    //（egui 版吸附到 772.0，Skia 保留分数像素后整体右移 0.3125 CSS）。
    p.text(
        772.3125,
        baseline(923.5, 21.0, 14.0),
        T_STOP,
        14.0,
        Weight::Medium,
        c::STOP_TEXT,
    );
}

/// 右：对话面板（头部 / 配置横条 / 消息流 / 合成器）。
fn draw_chat(p: &mut Painter) {
    card(
        p,
        rect(1164.0, 60.0, 1584.0, 984.0),
        Corners::all(16.0),
        HAIR,
        c::LINE,
        c::PANEL,
    );

    draw_chat_header(p);
    draw_setup_bar(p);
    draw_messages(p);
    draw_composer(p);
}

/// 对话面板头部：角色名/下拉、在线点、权限胶囊、设置、清空。
fn draw_chat_header(p: &mut Painter) {
    // 角色名 h2 15px/650（行高 18）+ 下拉箭头（DOM: H2 x=1180.8）
    p.text(
        1180.8,
        baseline(81.8, 18.0, 15.0),
        T_WHO,
        15.0,
        Weight::Title,
        c::TEXT,
    );
    icon(p, "ChevronDown", 1231.8, 83.8, 14.0, c::TEXT_MUTED);

    // 在线点 + 本地运行（DOM: 首个字 x=1193.8、line-height 18）
    p.fill_circle(1184.4, 118.0, 3.5, c::GENERATION_SUCCESS);
    p.text(
        1193.8,
        baseline(108.8, 18.0, 12.0),
        T_PRESENCE,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // 权限胶囊：28px 高、radius 999、12px、gap 4；边框 --line-strong。
    // DOM 文本 origin x=1432.4（egui 版吸附到 1432.8，Skia 用参考图分数像素）。
    p.stroke_rrect(
        rect(1404.6, 86.8, 1495.2, 114.8),
        Corners::capsule(rect(1404.6, 86.8, 1495.2, 114.8)),
        HAIR,
        c::LINE_STRONG,
    );
    icon(p, "MessageCircle", 1415.4, 94.3, 13.0, c::TEXT_MUTED);
    p.text(
        1432.4,
        baseline(91.8, 18.0, 12.0),
        T_PERMISSION,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    icon(p, "ChevronDown", 1472.4, 94.8, 12.0, c::TEXT_MUTED);

    // 设置按钮（28×28，图标 16，亮色）
    icon(p, "Settings2", 1511.2, 92.8, 16.0, c::TEXT);
    // 清空按钮（28×28，图标 16；DOM x=1549.2，不是 1550.0）
    icon(p, "Trash2", 1549.2, 92.8, 16.0, c::TEXT_MUTED);

    // 头部分隔线
    hair_h(p, 1164.8, 1583.2, 140.8, c::LINE);
}

/// 缺模型横条（sticky top）：高 48.8，--accent-wash 底，--accent-line 下边。
fn draw_setup_bar(p: &mut Painter) {
    p.fill_rect(rect(1164.8, 141.6, 1583.2, 190.4), c::ACCENT_WASH);
    // 三段文本的 origin 取 DOM 实测（x=1178.8 / 1364.8 / 1464.4）。
    p.text(
        1178.8,
        baseline(156.6, 16.8, 12.0),
        T_SETUP,
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    p.text(
        1364.8,
        baseline(156.6, 16.8, 12.0),
        T_DOWNLOAD,
        12.0,
        Weight::Regular,
        c::ACCENT_TEXT,
    );
    p.text(
        1464.4,
        baseline(156.6, 16.8, 12.0),
        T_CONFIGURE,
        12.0,
        Weight::Regular,
        c::ACCENT_TEXT,
    );
    hair_h(p, 1164.8, 1583.2, 189.6, c::ACCENT_LINE);
}

/// 消息区：时间分隔 + 气泡（几何来自参考图实测）。
fn draw_messages(p: &mut Painter) {
    // 时间分隔（11px --text-faint，居中）
    time_sep(p, 1348.03, 216.4, T_TIME_1);

    // 助手 1：头像 32 + 气泡（padding 9 14 / 14px / 行高 23.1 / radius 12）
    avatar(p, 1178.8, 260.0);
    bubble(p, 1218.8, 250.9, 210.0, 41.1, false);
    bubble_text(p, 1232.8, 250.9, 0, MSG_A1, false);

    // 用户 1（右对齐）
    bubble(p, 1373.2, 304.0, 196.0, 41.1, true);
    bubble_text(p, 1387.2, 304.0, 0, MSG_U1, true);

    // 助手 2
    avatar(p, 1178.8, 366.2);
    bubble(p, 1218.8, 357.1, 126.0, 41.1, false);
    bubble_text(p, 1232.8, 357.1, 0, MSG_A2, false);

    // 助手 3（两行，同角色连发 → 头像占位）
    bubble(p, 1218.8, 402.2, 304.5, 64.2, false);
    bubble_text(p, 1232.8, 402.2, 0, MSG_A3[0], false);
    bubble_text(p, 1232.8, 402.2, 1, MSG_A3[1], false);

    time_sep(p, 1348.03, 484.4, T_TIME_2);

    // 用户 2（右对齐）
    bubble(p, 1289.2, 518.9, 280.0, 41.1, true);
    bubble_text(p, 1303.2, 518.9, 0, MSG_U2, true);

    // 助手 4（两行）
    avatar(p, 1178.8, 604.2);
    bubble(p, 1218.8, 572.0, 304.5, 64.2, false);
    bubble_text(p, 1232.8, 572.0, 0, MSG_A4[0], false);
    bubble_text(p, 1232.8, 572.0, 1, MSG_A4[1], false);
}

/// 时间分隔行。
fn time_sep(p: &mut Painter, x: f32, top: f32, s: &str) {
    // Skia 侧直接用 Blink 行盒基线（参考图质心实测 dy=0）；egui 版曾 +0.8 补偿
    // ab_glyph 的整像素网格，迁移后必须去掉（否则整行低 1 物理像素）。
    p.text(
        x,
        baseline(top, 16.5, 11.0),
        s,
        11.0,
        Weight::Regular,
        c::TEXT_FAINT,
    );
}

/// 气泡：r=12；助手 `--field`，用户 `--primary-bg`。
fn bubble(p: &mut Painter, x: f32, y: f32, w: f32, h: f32, user: bool) {
    let fill = if user { c::PRIMARY_BG } else { c::FIELD };
    p.fill_rrect(rect(x, y, x + w, y + h), Corners::all(12.0), fill);
}

/// 气泡文本（padding-top 9 / 行高 23.1 / 14px）。
fn bubble_text(p: &mut Painter, x: f32, bubble_top: f32, line_no: usize, s: &str, user: bool) {
    p.text(
        x,
        baseline(bubble_top + 9.0 + 23.1 * line_no as f32, 23.1, 14.0),
        s,
        14.0,
        Weight::Regular,
        if user { c::PRIMARY_TEXT } else { c::TEXT },
    );
}

/// 助手头像 32×32：圆形裁剪的深色底 + 人物剪影（参考图实测圆心/半径）。
///
/// 参考图的头像是**内联 SVG**（`<circle cx=300 cy=230 r=150>`，viewBox 600×1360），
/// 以 `background-size: 300% auto`、`background-position: 50% 4%` 画在 32px 圆内：
/// 背景定位区是 padding-box（32 - 2×0.8 = 30.4），缩放 30.4×3/600 = **0.152**，
/// 于是可见的头部圆为 `r = 150×0.152 = 22.8`、圆心 `(x+16, y+28.7072)`（仅头部在 32px 圆内，
/// 身体矩形的上缘在 y+59.8 之外）。旧 egui 版用「圆∩镜片」24 段折线近似；这里直接画真实
/// 圆并按头像圆裁剪，边缘由 Skia 解析 AA，误差只剩 m152/m153 覆盖率差。
pub(crate) fn avatar(p: &mut Painter, x: f32, y: f32) {
    let cx = x + 16.0;
    let cy = y + 16.0;
    p.fill_circle(cx, cy, 16.0, c::ACCENT_WASH);

    // 剪影：SVG 圆 r=22.8、圆心在头像中心下方 12.7072；裁剪到头像圆（border-radius:50%）。
    // 用**不透明**合成色（#877681 = #c9b8c4@55% over #35252e）：画笔的 alpha 通道对
    // egui `Color32`（内部预乘）会二次相乘，半透明色会偏暗（迁移指南坑 16）。
    p.save();
    p.clip_rrect(rect(x, y, x + 32.0, y + 32.0), Corners::all(16.0));
    p.fill_circle(cx, y + 28.7072, 22.8, c::AVATAR_FIGURE);
    p.restore();

    // 头像边框 1px --line（border-box 内侧）。
    p.stroke_circle(cx, cy, 16.0, 0.8, c::LINE);
}

/// 合成器：输入框 + 语音圆钮 + 发送圆钮 + 底部小字。
fn draw_composer(p: &mut Painter) {
    let box_rect = rect(1176.8, 898.1, 1571.2, 948.7);
    card(
        p,
        box_rect,
        Corners::all(16.0),
        HAIR,
        c::LINE_STRONG,
        c::CANVAS,
    );

    // textarea placeholder（14px，padding 8px 0，行高 21；DOM 文本 x=1191.6）
    p.text(
        1191.6,
        baseline(912.9, 21.0, 14.0),
        T_PLACEHOLDER,
        14.0,
        Weight::Regular,
        c::PLACEHOLDER,
    );

    // 语音圆钮 36×36（透明底，图标 16）
    icon(p, "Mic", 1498.4, 915.9, 16.0, c::TEXT_MUTED);

    // 发送圆钮 36×36：`opacity:.38` 让它成为一个独立的绘制层，Chromium 把层矩形
    // 吸附为整设备像素 (1911,1132)-(1956,1177) → 圆心 (1933.5,1154.5) = (1546.8,923.6) CSS。
    p.fill_circle(1546.8, 923.6, 18.0, c::SEND_BG);
    icon(p, "ArrowUp", 1538.4, 915.9, 16.0, c::SEND_ICON);

    // 底部小字 11px --text-faint（padding-left 6；直接用 Blink 行盒基线，不做 +0.8 补偿）
    p.text(
        1182.8,
        baseline(954.7, 16.5, 11.0),
        T_COMPOSER_SMALL,
        11.0,
        Weight::Regular,
        c::TEXT_FAINT,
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
            ("accentLine", c::ACCENT_LINE),
            ("accentWash", c::ACCENT_WASH),
            ("pink", c::PINK),
            ("focus", c::FOCUS),
            ("warning", c::WARNING),
            ("generationSuccess", c::GENERATION_SUCCESS),
            ("previewBg", c::PREVIEW_BG),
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
        // 消息：逐行切分拼接后逐字等于 ui-spec §3.1 文案。
        assert_eq!(MSG_A1, "早上好呀！今天想做点什么？");
        assert_eq!(MSG_U1, "陪我聊聊吧，今天有点累。");
        assert_eq!(MSG_A2, "好呀，我在呢。");
        assert_eq!(
            MSG_A3.join(""),
            "发生什么了？跟我说说吧，说完可能会轻松一点。"
        );
        assert_eq!(MSG_U2, "昨天加班到很晚，今天一直没什么精神。");
        assert_eq!(
            MSG_A4.join(""),
            "辛苦啦。要不要先休息一会儿？我可以放首歌，或者就这样安安静静陪着你。"
        );
        // 头部/配置横条/合成器/舞台文案逐字。
        assert_eq!(T_WHO, "图零零");
        assert_eq!(T_PRESENCE, "本地运行");
        assert_eq!(T_PERMISSION, "只聊天");
        assert_eq!(T_STATUS, "语音未开启");
        assert_eq!(T_MIC, "开始语音聊天");
        assert_eq!(T_STOP, "打断");
        assert_eq!(T_SETUP, "尚未配置对话模型。");
        assert_eq!(T_DOWNLOAD, "下载本地模型");
        assert_eq!(T_CONFIGURE, "自己配置在线服务");
        assert_eq!(T_PLACEHOLDER, "和图零零说点什么…");
        assert_eq!(T_COMPOSER_SMALL, "Enter 发送 · Shift+Enter 换行");
        assert_eq!(T_TIME_1, "今天 09:20");
        assert_eq!(T_TIME_2, "今天 10:05");
        assert_eq!(SIDEBAR_NAV[1], "聊天");
        assert_eq!(SIDEBAR_BOTTOM, ["任务中心", "设置"]);
        assert_eq!(T_BREADCRUMB, "聊天");
        assert_eq!(T_WORDMARK, "TooDesktop");
    }

    #[test]
    fn icons_present_and_parse() {
        let raw = include_str!("../assets/icons.json");
        let v: serde_json::Value = serde_json::from_str(raw).expect("icons.json 可解析");
        let obj = v.as_object().expect("icons.json 顶层为对象");
        for name in ICONS_USED {
            let paths = obj.get(*name).unwrap_or_else(|| panic!("缺少图标 {name}"));
            let arr = paths.as_array().expect("图标为路径数组");
            assert!(!arr.is_empty(), "图标 {name} 没有路径");
            for p in arr {
                let d = p["d"].as_str().expect("路径有 d");
                // 与 Skia 画笔同一条解析路径：任何图标路径都不得在迁移后解析失败。
                assert!(
                    skia_safe::Path::from_svg(d).is_some(),
                    "图标 {name} 的 SVG 路径无法被 Skia 解析"
                );
            }
        }
    }

    #[test]
    fn baseline_matches_chat_line_boxes() {
        // 参考图实测：消息体字形顶沿 264.8（14px / 23.1 行高），时间分隔底沿 229.6。
        assert!((baseline(259.9, 23.1, 14.0) - 276.8).abs() < 0.01);
        assert!((baseline(216.4, 16.5, 11.0) - 229.6).abs() < 0.01);
    }

    /// 无 GPU 的布局冒烟：用 CPU 光栅画布 1:1 跑完整屏，检查关键色块落点。
    ///
    /// CPU/GPU 的圆弧/文字 AA 不同，但**实心色块**必须完全一致，所以这里只断言纯色区域。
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
        // 纯色采样点（设备像素）：避开文字/图标/边框/圆弧。
        assert_eq!(at(5, 5), [0x14, 0x14, 0x16], "顶栏 SHELL");
        assert_eq!(at(5, 800), [0x14, 0x14, 0x16], "侧栏 SHELL");
        assert_eq!(at(700, 300), [0x11, 0x11, 0x13], "舞台 PREVIEW_BG");
        assert_eq!(at(1500, 500), [0x24, 0x24, 0x27], "对话面板 PANEL");
        assert_eq!(
            at(1500, 800),
            [0x24, 0x24, 0x27],
            "对话面板 PANEL（消息区下方）"
        );
        assert_eq!(at(1780, 350), [0x29, 0x29, 0x2d], "助手气泡 FIELD");
        assert_eq!(at(1900, 695), [0xf0, 0x8a, 0xa8], "用户气泡 PRIMARY_BG");
        assert_eq!(at(1500, 190), [0x35, 0x25, 0x2e], "配置横条 ACCENT_WASH");
        assert_eq!(at(330, 125), [0x18, 0x18, 0x18], "状态胶囊 CAPTION_BG");
        assert_eq!(at(725, 1168), [0xf0, 0x8a, 0xa8], "麦克按钮 PRIMARY_BG");
        assert_eq!(at(1010, 1168), [0x2a, 0x2a, 0x2a], "打断按钮 STOP_BG");
        assert_eq!(at(1930, 1160), [0x6c, 0x45, 0x53], "发送圆钮 SEND_BG");
    }
}
