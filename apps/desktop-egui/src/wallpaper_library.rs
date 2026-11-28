//! 「我的壁纸」库页（`page='wallpapers'`：`DesktopLibrary` + `DesktopPlayer`）。
//!
//! 规范来源：`docs/ui-spec.md` §3.0（应用外壳：顶栏/侧栏/底栏）与 §3.4/§3.5 的壁纸模式页头文案、
//! `docs/theme.json`（`colors.dark` + 令牌）；几何/文案逐项对照 Electron 原版 125% 实拍
//! （`docs/pixel-ref/wallpaper-library-dark.png`，2000×1250 设备像素）与
//! `apps/desktop-egui/out/wallpaper-library-dom.json`（75 元素 / 39 文本节点 / 30 图标的矩形与
//! 计算样式）。采集脚本 `tools/capture-reference-wallpaper.mjs`（独立数据目录 + 独立实例 + CDP）。
//!
//! **画笔：Skia GPU（Ganesh/GL）**，与其余已迁移屏同一套 [`Painter`]；egui 只负责窗口/布局/
//! `PaintCallback` 挂载（`skia_painter::live`），整屏由 [`draw`] 绘制。
//!
//! 坐标系：**1 逻辑点 = 1 CSS 像素**（窗口 1600×1000，125% DPI → 2000×1250 设备像素）。
//!
//! # 唯一的非矢量图元：封面缩略图
//!
//! 三张壁纸封面是用户图片的缩略图（原版缩略图 640×360 PNG，CSS 目标框 314.5×176.9、被
//! 12px 圆角裁剪；第三列左缘还落在半设备像素）。Chromium 的 GPU 图文缩放核无法用 Skia 逐像素
//! 复现（迁移指南坑 13/55 的同类结论），故按衣橱（舞台三维帧/入口海报卡）与猜拳（手势图）先例，
//! 把参考帧里的封面区域按**整设备像素**裁成 `assets/wallpaper/cover-{0,1,2}.png`
//! （394×222 设备像素），Rust 侧按设备矩形 1:1 贴回（不重采样）。
//! 采集脚本另拍一张「角标文字透明」帧（[`tools/crop-wallpaper-covers.py`] 用它裁剪），
//! 所以底图里保留了角标的不透明底盒与圆角裁切，`静态` 文字与图标仍由本模块用 Skia 绘制。
//!
//! # 数据态
//!
//! 参考帧的数据态：独立 `TOO_DATA_DIR` + 3 张内置样张经原版 `assets.import` 入库
//! （`source:'import'`；`source:'sample'` 的内置内容被原版过滤，见 `desktop-library.tsx:48`），
//! 当前未启用桌面、播放列表 0 项、音量 0。逐字文案与尺寸（`1920 × 1080`）来自该状态。

use std::sync::OnceLock;

use egui::Color32;
use skia_safe::{AlphaType, BlendMode, ColorType, Data, ImageInfo, Paint, Rect};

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
    /// `--shell`（顶栏/侧栏）
    pub const SHELL: Color32 = Color32::from_rgb(0x14, 0x14, 0x16);
    /// `--canvas`（工作区）
    pub const CANVAS: Color32 = Color32::from_rgb(0x1b, 0x1b, 0x1e);
    /// `--panel`（播放条/封面角标底）
    pub const PANEL: Color32 = Color32::from_rgb(0x24, 0x24, 0x27);
    /// `--field`（搜索框/播放列表计数底）
    pub const FIELD: Color32 = Color32::from_rgb(0x29, 0x29, 0x2d);
    /// `--hover`（侧栏激活行/音量轨道）
    pub const HOVER: Color32 = Color32::from_rgb(0x2e, 0x2e, 0x32);
    /// `--text`
    pub const TEXT: Color32 = Color32::from_rgb(0xed, 0xed, 0xf0);
    /// `--text-secondary`
    pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xc4, 0xc4, 0xce);
    /// `--text-muted`
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(0xa1, 0xa1, 0xad);
    /// `--text-faint`（封面尺寸/搜索占位符）
    pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x92, 0x92, 0x9d);
    /// `--line`
    pub const LINE: Color32 = Color32::from_rgb(0x30, 0x30, 0x34);
    /// `--line-strong`
    pub const LINE_STRONG: Color32 = Color32::from_rgb(0x41, 0x41, 0x49);
    /// `--pink`
    pub const PINK: Color32 = Color32::from_rgb(0xe8, 0x71, 0x91);
    /// `--accent-wash`
    pub const ACCENT_WASH: Color32 = Color32::from_rgb(0x35, 0x25, 0x2e);
    /// `--accent-text`（`设为桌面` 文字）
    pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0xf5, 0xa3, 0xbc);
    /// `--accent-line`
    pub const ACCENT_LINE: Color32 = Color32::from_rgb(0xa1, 0x63, 0x79);
    /// `--primary-bg`（`导入壁纸` 底）
    pub const PRIMARY_BG: Color32 = Color32::from_rgb(0xf0, 0x8a, 0xa8);
    /// `--primary-text`（`导入壁纸` 文字/图标）
    pub const PRIMARY_TEXT: Color32 = Color32::from_rgb(0x2a, 0x15, 0x20);
    /// `--warning`（运行状态点/设置异常点）
    pub const WARNING: Color32 = Color32::from_rgb(0xf3, 0xd1, 0x5a);
}

// ---------------------------------------------------------------------------
// 文案（逐字来自参考图 DOM；测试保证逐字一致）
// ---------------------------------------------------------------------------

/// 顶栏字标。
pub const T_WORDMARK: &str = "TooDesktop";
/// 顶栏面包屑（`pageTitles.wallpapers = 我的壁纸`）。
pub const T_BREADCRUMB: &str = "我的壁纸";
/// 顶栏右侧主按钮（`#workspace-actions .primary`）。
pub const T_IMPORT: &str = "导入壁纸";
/// 侧栏主导航（与 `shell_nav::NavItem::label` 逐字一致）。
pub const SIDEBAR_NAV: &[&str] = &["角色", "聊天", "我的壁纸", "AI 创作", "演出工作室"];
/// 侧栏底栏。
pub const SIDEBAR_BOTTOM: &[&str] = &["任务中心", "设置"];
/// 页头 h1（`desktopNames.wallpaper`）。
pub const T_PAGE_TITLE: &str = "我的壁纸";
/// 页头副文。
pub const T_PAGE_SUBTITLE: &str = "静态画面、动态影像，按你的节奏播放。";
/// 桌面启用状态（未启用）。
pub const T_MODE_IDLE: &str = "未启用";
/// 类型筛选 tab。
pub const TABS: [&str; 4] = ["全部", "动态壁纸", "静态壁纸", "AI 生成"];
/// 搜索框占位符。
pub const T_SEARCH: &str = "搜索内容";
/// 封面类型角标（静态图片）。
pub const T_KIND_STILL: &str = "静态";
/// 三张内置壁纸的名称（`friendlyAssetName`：去掉扩展名后照原样显示）。
pub const COVER_TITLES: [&str; 3] = ["暮色 · 赤陶", "潮汐 · 雾蓝", "浮光 · 苔绿"];
/// 封面尺寸行（`{width} × {height}`）。
pub const T_COVER_SIZE: &str = "1920 × 1080";
/// 封面操作：加入播放列表。
pub const T_ADD_TO_PLAYLIST: &str = "加入播放列表";
/// 封面操作：设为桌面。
pub const T_SET_DESKTOP: &str = "设为桌面";
/// 播放条：桌面状态。
pub const T_DESKTOP_NONE: &str = "尚未启用桌面";
/// 播放条副文。
pub const T_DESKTOP_NOTE: &str = "我的壁纸列表已独立保存";
/// 播放条：音乐模式入口。
pub const T_MUSIC_MODE: &str = "音乐模式";
/// 播放条：屏幕按钮。
pub const T_SCREEN: &str = "屏幕";
/// 播放条：播放列表按钮。
pub const T_QUEUE: &str = "播放列表";
/// 播放列表计数（0 项）。
pub const T_QUEUE_COUNT: &str = "0";

/// 本屏用到的全部图标（测试保证 `assets/icons.json` 里存在且 Skia 可解析）。
pub const ICONS_USED: &[&str] = &[
    "Upload",
    "CircleHelp",
    "Moon",
    "Settings2",
    "UsersRound",
    "MessageCircleHeart",
    "Monitor",
    "Workflow",
    "Clapperboard",
    "ListChecks",
    "Search",
    "Image",
    "Plus",
    "Play",
    "SkipBack",
    "SkipForward",
    "Headphones",
    "Volume2",
    "ListVideo",
    "Ellipsis",
];

// ---------------------------------------------------------------------------
// 几何常量（CSS 像素；DOM 实测，见 out/wallpaper-library-dom.json）
// ---------------------------------------------------------------------------

/// 窗口逻辑宽。
pub const W: f32 = 1600.0;
/// 窗口逻辑高。
pub const H: f32 = 1000.0;
/// 顶栏高。
pub const APPBAR_H: f32 = 44.0;
/// 侧栏宽。
pub const SIDEBAR_W: f32 = 224.0;
/// 工作区顶（= 顶栏高）。
pub const WORK_TOP: f32 = 44.0;
/// 播放条顶（工作区底）。
pub const PLAYER_TOP: f32 = 936.0;
/// 播放条高。
pub const PLAYER_H: f32 = 64.0;
/// 页面内容左缘（`.desktop-library` 的 `padding-left: 32`）。
pub const PAGE_X: f32 = 256.0;
/// 页面内容宽（1376 − 2×32）。
pub const PAGE_W: f32 = 1312.0;
/// 三张封面卡左缘（4 列网格，gap 18；1600px 窗口 `@media(min-width:1600px)` 取 4 列）。
pub const COVER_X: [f32; 3] = [256.0, 588.5, 921.0];
/// 封面卡宽。
pub const COVER_W: f32 = 314.5;
/// 封面图区顶。
pub const COVER_IMAGE_TOP: f32 = 231.5;
/// 封面图区高（16:9 的 `aspect-ratio`）。
pub const COVER_IMAGE_H: f32 = 176.9;
/// 封面卡下边框所在的 CSS 行（Chromium 把 0.8px 边吸附到设备行 598）。
pub const COVER_LINE_Y: f32 = 478.4;

/// 封面烘焙位图（设备像素）的矩形：`(x, y, w, h)`。
///
/// 由 `tools/crop-wallpaper-covers.py` 按整设备像素从参考帧裁出；绘制时直接落在这些
/// 设备像素上（`1:1`，不重采样）。
pub const COVER_ART_DEV: [(i32, i32, i32, i32); 3] = [
    (320, 289, 394, 222),
    (735, 289, 394, 222),
    (1151, 289, 394, 222),
];

/// 一条文本的绘制规格。
#[derive(Debug, Clone, Copy)]
pub struct TextSpec {
    /// 左边界（CSS，Range 行盒 x；不吸附）。
    pub x: f32,
    /// 行盒顶（CSS，Range 行盒 y；基线 = 行盒顶吸附设备像素 + 字体 ascent）。
    pub top: f32,
    /// 字号（CSS px）。
    pub size: f32,
    /// 字重。
    pub weight: Weight,
    /// 颜色。
    pub color: Color32,
    /// 字距（CSS px；仅 h1 的 -0.5 与字标的 -0.4）。
    pub spacing: f32,
    /// 文本（逐字）。
    pub text: &'static str,
}

/// 构造一条无字距文本。
const fn t(
    x: f32,
    top: f32,
    size: f32,
    weight: Weight,
    color: Color32,
    text: &'static str,
) -> TextSpec {
    TextSpec {
        x,
        top,
        size,
        weight,
        color,
        spacing: 0.0,
        text,
    }
}

/// 顶栏（面包屑 + 导入按钮文字）。
pub const TEXT_APPBAR: &[TextSpec] = &[
    t(164.0, 11.1, 14.0, Weight::SemiBold, c::TEXT, T_BREADCRUMB),
    t(
        1283.2,
        13.35,
        11.0,
        Weight::Medium,
        c::PRIMARY_TEXT,
        T_IMPORT,
    ),
];

/// 侧栏（主导航 + 底栏）。
pub const TEXT_SIDEBAR: &[TextSpec] = &[
    t(
        45.0,
        67.25,
        13.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        SIDEBAR_NAV[0],
    ),
    t(
        45.0,
        109.25,
        13.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        SIDEBAR_NAV[1],
    ),
    t(45.0, 151.25, 13.0, Weight::Regular, c::TEXT, SIDEBAR_NAV[2]),
    t(
        45.0,
        193.25,
        13.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        SIDEBAR_NAV[3],
    ),
    t(
        45.0,
        235.25,
        13.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        SIDEBAR_NAV[4],
    ),
    t(
        44.0,
        905.5,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        SIDEBAR_BOTTOM[0],
    ),
    t(
        44.0,
        938.5,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        SIDEBAR_BOTTOM[1],
    ),
];

/// 页头（h1 + 副文 + 桌面状态）。
pub const TEXT_HEADING: &[TextSpec] = &[
    TextSpec {
        x: 256.0,
        top: 77.0,
        size: 25.0,
        weight: Weight::SemiBold550,
        color: c::TEXT,
        spacing: -0.5,
        text: T_PAGE_TITLE,
    },
    t(
        256.0,
        120.5,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_PAGE_SUBTITLE,
    ),
    t(
        1529.0,
        97.0,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_MODE_IDLE,
    ),
];

/// 类型筛选 tab（选中态文字为主色，其余 muted）。
pub const TEXT_TABS: &[TextSpec] = &[
    t(256.0, 178.85, 13.0, Weight::Regular, c::TEXT, TABS[0]),
    t(304.0, 178.85, 13.0, Weight::Regular, c::TEXT_MUTED, TABS[1]),
    t(378.0, 178.85, 13.0, Weight::Regular, c::TEXT_MUTED, TABS[2]),
    t(452.0, 178.85, 13.0, Weight::Regular, c::TEXT_MUTED, TABS[3]),
];

/// 搜索框占位符（`::placeholder` = --text-faint）。
pub const TEXT_SEARCH: &[TextSpec] = &[t(
    1398.41,
    179.6,
    12.0,
    Weight::Regular,
    c::TEXT_FAINT,
    T_SEARCH,
)];

/// 播放条文本。
pub const TEXT_PLAYER: &[TextSpec] = &[
    t(248.0, 951.9, 12.0, Weight::Medium, c::TEXT, T_DESKTOP_NONE),
    t(
        248.0,
        969.1,
        10.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_DESKTOP_NOTE,
    ),
    t(
        1157.6,
        959.4,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_MUSIC_MODE,
    ),
    t(
        1262.2,
        960.15,
        11.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_SCREEN,
    ),
    t(
        1455.0,
        960.15,
        11.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_QUEUE,
    ),
    t(
        1511.22,
        960.1,
        10.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_QUEUE_COUNT,
    ),
];

/// 封面卡内的相对文本位置（相对卡片左缘；`x`/`top` 来自 DOM）。
pub const TEXT_COVER_OFFSETS: [TextSpec; 4] = [
    // 角标 `静态`（10px，居中于 48×19 的角标盒）
    t(
        30.8,
        382.0,
        10.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_KIND_STILL,
    ),
    // 尺寸行（10px --text-faint）
    t(
        0.0,
        447.9,
        10.0,
        Weight::Regular,
        c::TEXT_FAINT,
        T_COVER_SIZE,
    ),
    // `加入播放列表`（12px --text-secondary）
    t(
        146.1,
        447.2,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_ADD_TO_PLAYLIST,
    ),
    // `设为桌面`（12px --accent-text）
    t(
        257.7,
        447.2,
        12.0,
        Weight::Regular,
        c::ACCENT_TEXT,
        T_SET_DESKTOP,
    ),
];

/// 封面名（12px/500 --text；文本按卡片取 [`COVER_TITLES`]）。
pub const TEXT_COVER_TITLE: TextSpec = t(0.0, 420.4, 12.0, Weight::Medium, c::TEXT, "");

// ---------------------------------------------------------------------------
// 位图资产
// ---------------------------------------------------------------------------

/// 解码后的 RGBA 位图。
struct Bitmap {
    w: u32,
    h: u32,
    rgba: Vec<u8>,
}

fn decode(png: &[u8], what: &str) -> Bitmap {
    let img = image::load_from_memory(png)
        .unwrap_or_else(|e| panic!("{what} 位图无法解析: {e}"))
        .to_rgba8();
    Bitmap {
        w: img.width(),
        h: img.height(),
        rgba: img.into_raw(),
    }
}

/// 三张封面底图（394×222 设备像素，含角标底盒与圆角裁切；文字/图标另行绘制）。
fn cover_bitmaps() -> &'static [Bitmap; 3] {
    static COVERS: OnceLock<[Bitmap; 3]> = OnceLock::new();
    COVERS.get_or_init(|| {
        [
            decode(
                include_bytes!("../assets/wallpaper/cover-0.png"),
                "暮色 · 赤陶封面",
            ),
            decode(
                include_bytes!("../assets/wallpaper/cover-1.png"),
                "潮汐 · 雾蓝封面",
            ),
            decode(
                include_bytes!("../assets/wallpaper/cover-2.png"),
                "浮光 · 苔绿封面",
            ),
        ]
    })
}

/// 品牌图标 26×26 设备像素 RGBA（128px PNG 用 Triangle 核预缩放，与设置/衣橱屏同一标定）。
fn brand_icon_rgba() -> &'static (u32, u32, Vec<u8>) {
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
// 绘制助手
// ---------------------------------------------------------------------------

/// 吸附后的逻辑矩形（CSS 值进；Skia 侧再 × DPI 得到设备像素）。
fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::from_egui(crate::pixels::rect_px(x0, y0, x1, y1))
}

/// 不吸附的矩形（用于 Chromium 亚像素绘制的元素，如 3px 状态点、5px 粉点）。
fn raw(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::ltrb(x0, y0, x1, y1)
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

/// 预混合：把 `fg`（不透明）按 `a` 混合到 `bg` 上，得到不透明结果色。
///
/// Chromium 的整层 `opacity` 是**预乘 8 位两步合成**（迁移指南坑 37/62）：
/// `premul=round(fg·a/255)`、`out=premul+round(bg·(255−a)/255)`。播放条三个按钮
/// `opacity:.38` 作用在 16/18px 图标上，先把结果色算成不透明再画，避免 `Painter` 的
/// 二次预乘路径（坑 16/46）。
fn over(fg: Color32, a: f32, bg: Color32) -> Color32 {
    let a8 = (a * 255.0).round().clamp(0.0, 255.0) as u32;
    let mix = |f: u8, b: u8| -> u8 {
        let premul = (f as u32 * a8 + 127) / 255;
        let rest = (b as u32 * (255 - a8) + 127) / 255;
        (premul + rest).min(255) as u8
    };
    Color32::from_rgb(
        mix(fg.r(), bg.r()),
        mix(fg.g(), bg.g()),
        mix(fg.b(), bg.b()),
    )
}

/// 文本基线（设备像素）：Range 行盒顶吸附到整设备像素 + `usWinAscent`（1.16em）。
///
/// 与 `pixels::baseline` 的分工同衣橱屏：本屏文本行盒顶由 DOM Range 直接给出，
/// 故用「行盒顶 + 字体 ascent」反推基线（对 TooDesktopSans 的短行与已迁移屏等价）。
///
/// **10px 行补 1 设备像素**：本屏 10px 文本（`静态`/`1920 × 1080`/`我的壁纸列表已独立保存`）
/// 的参考墨迹比 1.16em 公式低 1 个设备像素（质心扫描 dy=+1.000，5 个区域一致）；
/// 12/11/13px 行都是 0。这是该字号下 Blink 行盒取整的实测差，不是原点错误。
fn text_base(top: f32, size: f32) -> f32 {
    let asc_dev = (1.16 * size * 1.25).round();
    let small = if (size - 10.0).abs() < 0.01 { 1.0 } else { 0.0 };
    ((top * 1.25).round() + asc_dev + small) / 1.25
}

/// 绘制一组文本。
fn texts(p: &mut Painter, specs: &[TextSpec]) {
    for spec in specs {
        let base = text_base(spec.top, spec.size);
        if spec.spacing.abs() > f32::EPSILON {
            p.text_spaced(
                spec.x,
                base,
                spec.text,
                spec.size,
                spec.weight,
                spec.color,
                spec.spacing,
            );
        } else {
            p.text(spec.x, base, spec.text, spec.size, spec.weight, spec.color);
        }
    }
}

/// 在**整设备像素**矩形上 1:1 贴一张位图（不重采样；用于参考帧烘焙的封面底图）。
fn bitmap_at(p: &mut Painter, bmp: &Bitmap, x: i32, y: i32) {
    let info = ImageInfo::new(
        (bmp.w as i32, bmp.h as i32),
        ColorType::RGBA8888,
        AlphaType::Unpremul,
        None,
    );
    let Some(image) =
        skia_safe::images::raster_from_data(&info, Data::new_copy(&bmp.rgba), bmp.w as usize * 4)
    else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_alpha(255);
    paint.set_blend_mode(BlendMode::SrcOver);
    p.canvas().draw_image_rect(
        image,
        None,
        Rect::from_xywh(x as f32, y as f32, bmp.w as f32, bmp.h as f32),
        &paint,
    );
}

// ---------------------------------------------------------------------------
// 屏幕绘制（1600×1000 CSS → 2000×1250 设备像素）
// ---------------------------------------------------------------------------

/// 渲染「我的壁纸」库页整屏。
///
/// 由 `skia_painter::live::SkiaHost` 在 eframe 的 `PaintCallback` 里调用；
/// 离屏验收入口是 `too-desktop-egui --skia-screen out/wallpaper-library.png --screen wallpaper-library`。
pub fn draw(p: &mut Painter) {
    draw_backgrounds(p);
    draw_appbar(p);
    draw_sidebar(p);
    draw_library(p);
    draw_player(p);
}

/// 底色与分区（顶栏/侧栏/工作区/播放条）+ 1 物理像素分隔线。
fn draw_backgrounds(p: &mut Painter) {
    p.fill_rect(raw(0.0, 0.0, W, H), c::CANVAS);
    // 顶栏 + 侧栏（侧栏 grid-row 2/5，贯穿到窗口底）
    p.fill_rect(raw(0.0, 0.0, W, APPBAR_H), c::SHELL);
    p.fill_rect(raw(0.0, APPBAR_H, SIDEBAR_W, H), c::SHELL);
    // 播放条（grid 第 3 行，只占第 2 列）
    p.fill_rect(raw(SIDEBAR_W, PLAYER_TOP, W, H), c::PANEL);

    // ---- 1 物理像素分隔线（位置为 Chromium 吸附后的设备行/列，参考图实测）----
    hair_h(p, 0.0, W, 43.2, c::LINE); // 顶栏底边（设备行 54）
    hair_v(p, APPBAR_H, H, 223.2, c::LINE); // 侧栏右边（设备列 279）
    hair_h(p, SIDEBAR_W, W, 936.0, c::LINE); // 播放条顶边（设备行 1170）
}

/// 顶栏：品牌图标 + 字标 + 粉点 + 面包屑 + 导入壁纸 + 外观/状态工具组。
fn draw_appbar(p: &mut Painter) {
    // 品牌图标（128px PNG → 26×26 设备像素，Triangle 预缩放）
    let (tw, th, rgba) = brand_icon_rgba();
    p.image_rgba(rect(30.19, 11.1, 51.19, 32.1), *tw, *th, rgba, 1.0);
    // 字标（Segoe UI Variable Display 600；系统安装的可变字体不应用 opsz，用默认实例）
    p.text_spaced(
        58.1875,
        27.2,
        T_WORDMARK,
        13.0,
        Weight::Wordmark,
        c::TEXT,
        -0.4,
    );
    // 粉色品牌点
    p.fill_rect(raw(127.8, 24.1, 131.8, 28.1), c::PINK);

    // `导入壁纸`（primary：粉底 + 1px 同色边框 + 8px 圆角；图标 14 + gap 6 + 文字 11px/500）。
    // 同色边框实测：单次 fill_rrect 最接近参考帧（圆角 100 px / max 13；`border_rrect_over`
    // 两遍覆盖同样 100 px / max 14；fill + `stroke_rrect` 环带反而更差 116 px / max 68——
    // Chromium 对「边框色 == 背景色」的按钮没有把两次 AA 叠加出来，不要照搬坑 11 的卡片写法）。
    p.fill_rrect(
        rect(1251.4, 7.6, 1339.0, 35.6),
        Corners::all(8.0),
        c::PRIMARY_BG,
    );
    ic(p, "Upload", 1263.2, 14.6, 14.0, c::PRIMARY_TEXT);
    texts(p, TEXT_APPBAR);

    // 工具组分隔竖线（`.appbar-tools::before`：1px，top 6 / bottom 6 of 28px 工具条）
    hair_v(p, 13.6, 29.6, 1347.0, c::LINE);
    ic(p, "CircleHelp", 1365.5, 14.1, 15.0, c::TEXT_MUTED);
    ic(p, "Moon", 1398.0, 14.6, 14.0, c::TEXT_MUTED);
    ic(p, "Settings2", 1430.0, 14.6, 14.0, c::TEXT_MUTED);
    // 运行状态点（3×3 CSS，warning）：Chromium 把这一小块背景盒吸附成 4×3 设备像素
    // （参考图实测列 1805..1808、行 15..17），用 rect() 吸附比 raw() 更准（坑 67）。
    p.fill_rect(rect(1444.0, 11.6, 1447.0, 14.6), c::WARNING);
}

/// 左侧栏：主导航 5 项 + 底栏（任务中心/设置）+ 警告点。
fn draw_sidebar(p: &mut Painter) {
    // 激活行底（--hover，8px 圆角；我的壁纸是第 3 项）
    p.fill_rrect(rect(9.0, 142.0, 214.2, 180.0), Corners::all(8.0), c::HOVER);
    let nav_icons = [
        "UsersRound",
        "MessageCircleHeart",
        "Monitor",
        "Workflow",
        "Clapperboard",
    ];
    for (i, name) in nav_icons.iter().enumerate() {
        let y = 58.0 + 42.0 * i as f32;
        let color = if i == 2 {
            c::ACCENT_TEXT
        } else {
            c::TEXT_SECONDARY
        };
        ic(p, name, 19.0, y + 11.0, 16.0, color);
    }
    texts(p, TEXT_SIDEBAR);
    ic(p, "ListChecks", 19.0, 907.0, 15.0, c::TEXT_SECONDARY);
    ic(p, "Settings2", 19.0, 940.0, 15.0, c::TEXT_SECONDARY);
    // 设置异常点（7×7 CSS；圆心由参考图质心实测 (200.8, 947.6)，比衣橱屏右/下各 0.2）
    p.fill_circle(200.8, 947.6, 3.5, c::WARNING);
}

/// 壁纸库主体：页头 + 筛选/搜索工具条 + 封面网格。
fn draw_library(p: &mut Painter) {
    // ---- 页头 ----
    texts(p, TEXT_HEADING);
    // h1 后的粉点（5×5，baseline 对齐）
    p.fill_rect(raw(363.0, 100.8, 368.0, 105.8), c::PINK);

    // ---- 筛选/搜索工具条（min-height 45 + 下边框 1px）----
    texts(p, TEXT_TABS);
    // 选中 tab 的 1px 粉色下划线（`bottom:10px; height:1px`；设备行 250）
    p.fill_rect(rect(256.0, 199.6, 282.0, 200.6), c::PINK);
    hair_h(p, PAGE_X, PAGE_X + PAGE_W, 210.4, c::LINE);
    // 搜索框（`--field` 底、无边框；背景盒吸附到设备像素）
    p.fill_rect(rect(1368.0, 174.1, 1568.0, 203.1), c::FIELD);
    // 搜索图标：`.search-field` 是 flex 容器，14×14 的 SVG 被 input 的固有宽度压成
    // 12.4125×14 的**盒子**；SVG 默认 `preserveAspectRatio:xMidYMid meet` → 图形按 12.4125
    // 等比缩放并垂直居中（`(14 − 12.4125)/2 = 0.79375`），不是被横向拉伸（坑 66）。
    ic(p, "Search", 1378.4, 182.4, 12.4125, c::TEXT_MUTED);
    texts(p, TEXT_SEARCH);

    // ---- 封面网格（4 列的可见 3 张）----
    let covers = cover_bitmaps();
    for (i, bmp) in covers.iter().enumerate() {
        let (dx, dy, _, _) = COVER_ART_DEV[i];
        bitmap_at(p, bmp, dx, dy);

        let off = COVER_X[i];
        // 角标图标（底盒已烘焙在封面底图里，文字/图标由 Skia 绘制）
        ic(p, "Image", off + 14.8, 384.1, 12.0, c::TEXT_SECONDARY);
        for spec in TEXT_COVER_OFFSETS.iter() {
            let base = text_base(spec.top, spec.size);
            p.text(
                off + spec.x,
                base,
                spec.text,
                spec.size,
                spec.weight,
                spec.color,
            );
        }
        // 封面名（每张不同）
        p.text(
            off + TEXT_COVER_TITLE.x,
            text_base(TEXT_COVER_TITLE.top, TEXT_COVER_TITLE.size),
            COVER_TITLES[i],
            TEXT_COVER_TITLE.size,
            TEXT_COVER_TITLE.weight,
            TEXT_COVER_TITLE.color,
        );
        // 操作按钮图标（plus / play）
        ic(p, "Plus", off + 128.1, 450.2, 12.0, c::TEXT_SECONDARY);
        ic(p, "Play", off + 239.7, 450.2, 12.0, c::ACCENT_TEXT);
        // 卡片下边框（1px --line；Chromium 吸附到设备行 598）
        hair_h(p, off, off + COVER_W, COVER_LINE_Y, c::LINE);
    }
}

/// 底部播放条：当前桌面状态 + 传输键 + 音乐模式/屏幕 + 音量 + 播放列表 + 选项。
fn draw_player(p: &mut Painter) {
    // 播放列表计数徽标底（`--field`；必须在文字之前画，否则会盖住「0」）
    p.fill_rect(rect(1506.0, 960.9, 1522.0, 975.9), c::FIELD);
    texts(p, TEXT_PLAYER);

    // 传输键：三个透明按钮 `opacity:.38`（整层合成 → 预混合成不透明色）
    let dim = over(c::TEXT_SECONDARY, 0.38, c::PANEL);
    ic(p, "SkipBack", 1023.8, 960.4, 16.0, dim);
    ic(p, "Play", 1054.8, 959.4, 18.0, dim);
    ic(p, "SkipForward", 1087.8, 960.4, 16.0, dim);

    // 音乐模式（text-button；边框透明）
    ic(p, "Headphones", 1134.6, 959.9, 17.0, c::TEXT_SECONDARY);
    // 屏幕（text-button，11px）
    ic(p, "Monitor", 1239.2, 960.4, 16.0, c::TEXT_SECONDARY);

    // 音量（原生 range：轨道 2px --hover，滑轨盒吸附整设备像素；滑块 8×12 粉色）
    ic(p, "Volume2", 1309.0, 960.9, 15.0, c::TEXT_MUTED);
    p.fill_rect(rect(1332.0, 967.4, 1402.0, 969.4), c::HOVER);
    p.fill_rect(rect(1332.0, 962.4, 1340.0, 974.4), c::PINK);

    // 播放列表（图标 18 + 文字 11px + 计数徽标）
    ic(p, "ListVideo", 1430.0, 959.4, 18.0, c::TEXT_SECONDARY);

    // 播放选项（MoreHorizontal → lucide Ellipsis）
    ic(p, "Ellipsis", 1553.0, 959.4, 18.0, c::TEXT_SECONDARY);
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// 令牌与 docs/theme.json 的 `colors.dark` 一致。
    #[test]
    fn palette_matches_theme_json() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/theme.json");
        let raw = std::fs::read_to_string(path).expect("读取 docs/theme.json");
        let json: serde_json::Value = serde_json::from_str(&raw).expect("解析 docs/theme.json");
        let dark = &json["colors"]["dark"];
        let hex = |v: &serde_json::Value| v.as_str().expect("颜色是字符串").to_lowercase();
        let cases = [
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
            ("pink", c::PINK),
            ("accentWash", c::ACCENT_WASH),
            ("accentText", c::ACCENT_TEXT),
            ("accentLine", c::ACCENT_LINE),
            ("primaryBg", c::PRIMARY_BG),
            ("primaryText", c::PRIMARY_TEXT),
            ("warning", c::WARNING),
        ];
        for (key, color) in cases {
            let want = hex(&dark[key]);
            let got = format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b());
            assert_eq!(got, want, "令牌 {key} 与 theme.json 不一致");
        }
    }

    /// 全部图标都在 `assets/icons.json` 里且能被 Skia 解析成路径。
    #[test]
    fn icons_used_are_present_and_parse() {
        let raw = include_str!("../assets/icons.json");
        let json: serde_json::Value = serde_json::from_str(raw).expect("解析 assets/icons.json");
        for name in ICONS_USED {
            let paths = json
                .get(*name)
                .unwrap_or_else(|| panic!("assets/icons.json 缺少图标 {name}"));
            let d = paths
                .as_array()
                .expect("图标是路径数组")
                .iter()
                .filter_map(|p| p["d"].as_str())
                .collect::<Vec<_>>()
                .join(" M0 0 ");
            assert!(
                skia_safe::Path::from_svg(&d).is_some(),
                "图标 {name} 的 SVG 路径无法解析"
            );
        }
    }

    /// 三张封面底图必须是 394×222 设备像素（与 `COVER_ART_DEV` 一致，1:1 贴回）。
    #[test]
    fn cover_bitmaps_are_device_sized() {
        for (i, bmp) in cover_bitmaps().iter().enumerate() {
            let (_, _, w, h) = COVER_ART_DEV[i];
            assert_eq!(
                (bmp.w as i32, bmp.h as i32),
                (w, h),
                "第 {i} 张封面底图尺寸与设备矩形不一致"
            );
            assert_eq!(bmp.rgba.len(), (bmp.w * bmp.h * 4) as usize);
        }
    }

    /// 封面底图的设备矩形必须覆盖 DOM 里的封面图区（`COVER_X`/`COVER_IMAGE_TOP`/`COVER_IMAGE_H`）。
    #[test]
    fn cover_art_covers_dom_image_box() {
        for (i, &(dx, dy, dw, dh)) in COVER_ART_DEV.iter().enumerate() {
            let left = (dx as f32 / 1.25).floor();
            let right = ((dx + dw) as f32 / 1.25).ceil();
            let top = (dy as f32 / 1.25).floor();
            let bottom = ((dy + dh) as f32 / 1.25).ceil();
            let (x, y, w, h) = (COVER_X[i], COVER_IMAGE_TOP, COVER_W, COVER_IMAGE_H);
            assert!(
                left <= x && right >= x + w && top <= y && bottom >= y + h,
                "第 {i} 张封面底图 {left}..{right}/{top}..{bottom} 未覆盖图区 {x}..{}/{y}..{}",
                x + w,
                y + h
            );
        }
    }

    /// 侧栏文案必须与导航模型（`shell_nav::NavItem`）逐字一致（命中区与绘制几何同源）。
    #[test]
    fn sidebar_labels_match_nav_items() {
        use crate::shell_nav::NavItem;
        let nav: Vec<&str> = NavItem::NAV.iter().map(|i| i.label()).collect();
        let bottom: Vec<&str> = NavItem::BOTTOM.iter().map(|i| i.label()).collect();
        assert_eq!(nav, SIDEBAR_NAV);
        assert_eq!(bottom, SIDEBAR_BOTTOM);
    }

    /// 4 列网格的几何自洽：列宽 / 列距与 DOM 实测一致（1600px 窗口走 4 列分支）。
    #[test]
    fn cover_grid_geometry_matches_media_query() {
        // (1312 − 3×18) / 4 = 314.5
        assert_eq!((PAGE_W - 3.0 * 18.0) / 4.0, COVER_W);
        for i in 0..3 {
            let want = PAGE_X + (COVER_W + 18.0) * i as f32;
            assert!((COVER_X[i] - want).abs() < 1e-3, "第 {i} 列左缘");
        }
        assert_eq!(PLAYER_TOP + PLAYER_H, H);
        assert_eq!(COVER_IMAGE_TOP + COVER_IMAGE_H, 408.4);
    }
}
