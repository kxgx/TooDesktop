//! 「衣橱 / 角色主页」屏幕的像素级复刻（`page='tuling'`：`DesktopLibrary` + `character-wardrobe`
//! + `wardrobe-hub`）。
//!
//! 规范来源：`docs/ui-spec.md` §3.4（衣橱/角色主页，几何 + 逐字文案 + R8 抽屉三档宽度）与
//! `docs/theme.json`（`colors.dark` + `colors.wardrobePalettes`）；几何/文案逐项对照 Electron
//! 原版 125% 实拍（`docs/pixel-ref/wardrobe-dark.png`，2000×1250 设备像素）与
//! `apps/desktop-egui/out/wardrobe-dom.json`（129 元素 / 57 文本节点 / 42 图标的矩形与计算样式）。
//!
//! **画笔：Skia GPU（Ganesh/GL）**，与「设置 → 模型」同一套 [`Painter`]；egui 只负责窗口/
//! 布局/`PaintCallback` 挂载（`skia_painter::live`），整屏由 [`draw`] 绘制。
//!
//! 坐标系：**1 逻辑点 = 1 CSS 像素**（窗口 1600×1000，125% DPI → 2000×1250 设备像素）。
//!
//! # 两类「非矢量」图元
//!
//! 1. **舞台三维视图**（`.character-stage-viewport` 里的 Three.js WebGL 画布）是实时动画：
//!    静态屏无法重放 Three.js 的 PBR 光照/阴影/环境贴图，故以**同帧位图**落地
//!    （`assets/wardrobe/stage.png`，1270×763 设备像素，取自参考图同一帧：应用自带
//!    `prefers-reduced-motion` 静止姿态、呼吸幅度 0）。绘制时 1:1 贴回设备像素。
//! 2. **活动入口海报卡**（`听首歌` / `玩个小游戏`）：插画（768×512 webp）+ CSS 渐变遮罩 +
//!    不规则圆角边框的合成层。Chromium 的 GPU 图文缩放核无法用 Skia 逐像素复现（实测即使
//!    拟合到亚像素，仍 >90% 像素有 1~3 级差，见报告 §5），故同样以**同帧合成位图**落地
//!    （采集时隐藏卡片内文字，文字仍由本模块用 Skia 逐字绘制）。
//!
//! 除这两项位图外，其余全部是 Skia 矢量绘制：文字（rustybuzz 整形 + 逐字形 1/64 设备像素
//! 量化）、lucide 图标（`Path::from_svg`）、圆角/1 物理像素线/色块/占位人物剪影。
//!
//! 字体：`skia_painter::fonts`（`assets/fonts/TooDesktopSans-{400,500,600,650}.woff2` +
//! `segui-var-wordmark-600.ttf`）。图标：`assets/icons.json`（本屏新增 16 个 lucide 图标，
//! 见 `tools/extract-icons-wardrobe.mjs`）。
//!
//! # R8 抽屉三档宽度
//!
//! `--wardrobe-drawer-width`：350px 默认 / **360px（≥1450px 窗口）** / 304px（≤1180px）。
//! 参考窗口 1600px → **360px**；本屏是 1600×1000 固定画布，故常量取 360，其余两档不绘制，
//! 但保留 [`DRAWER_WIDTH`] 常量与注释，供将来响应式扩展。

use std::sync::OnceLock;

use egui::Color32;

use crate::pixels::{snap, HAIR};
use crate::skia_painter::fonts::Weight;
use crate::skia_painter::painter::{Corners, Painter, RectF};

// ---------------------------------------------------------------------------
// 设计令牌（docs/theme.json colors.dark + 衣橱专用令牌；测试保证一致）
// ---------------------------------------------------------------------------

/// 深色主题令牌。测试 `palette_matches_theme_json` 保证与 docs/theme.json 一致。
#[allow(missing_docs)]
pub mod c {
    use egui::Color32;
    /// `--shell`（顶栏/侧栏底）
    pub const SHELL: Color32 = Color32::from_rgb(0x14, 0x14, 0x16);
    /// `--canvas`
    pub const CANVAS: Color32 = Color32::from_rgb(0x1b, 0x1b, 0x1e);
    /// `--panel`（角色条/抽屉/播放条）
    pub const PANEL: Color32 = Color32::from_rgb(0x24, 0x24, 0x27);
    /// `--field`（输入/头像底）
    pub const FIELD: Color32 = Color32::from_rgb(0x29, 0x29, 0x2d);
    /// `--hover`（侧栏激活行/滑轨）
    pub const HOVER: Color32 = Color32::from_rgb(0x2e, 0x2e, 0x32);
    /// `--text`
    pub const TEXT: Color32 = Color32::from_rgb(0xed, 0xed, 0xf0);
    /// `--text-secondary`
    pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xc4, 0xc4, 0xce);
    /// `--text-muted`
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(0xa1, 0xa1, 0xad);
    /// `--text-faint`（交互层次要计数；参考帧本身未用到）
    pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x92, 0x92, 0x9d);
    /// `--line`
    pub const LINE: Color32 = Color32::from_rgb(0x30, 0x30, 0x34);
    /// `--line-strong`
    pub const LINE_STRONG: Color32 = Color32::from_rgb(0x41, 0x41, 0x49);
    /// `--pink`
    pub const PINK: Color32 = Color32::from_rgb(0xe8, 0x71, 0x91);
    /// `--accent-text`
    pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0xf5, 0xa3, 0xbc);
    /// `--accent-wash`
    pub const ACCENT_WASH: Color32 = Color32::from_rgb(0x35, 0x25, 0x2e);
    /// `--accent-line`
    pub const ACCENT_LINE: Color32 = Color32::from_rgb(0xa1, 0x63, 0x79);
    /// `--warning`
    pub const WARNING: Color32 = Color32::from_rgb(0xf3, 0xd1, 0x5a);
    /// `--wardrobe-room`（rose，默认配色板）
    pub const ROOM_ROSE: Color32 = Color32::from_rgb(0x28, 0x24, 0x2c);
    /// 配色板 blue 的 room
    pub const ROOM_BLUE: Color32 = Color32::from_rgb(0x23, 0x2b, 0x32);
    /// 配色板 sage 的 room
    pub const ROOM_SAGE: Color32 = Color32::from_rgb(0x25, 0x2e, 0x2b);
    /// 配色板 sand 的 room
    pub const ROOM_SAND: Color32 = Color32::from_rgb(0x2e, 0x28, 0x23);
    /// 配色板 wine 的 room
    pub const ROOM_WINE: Color32 = Color32::from_rgb(0x30, 0x23, 0x2a);
    /// `--wardrobe-portal-ink`
    pub const PORTAL_INK: Color32 = Color32::from_rgb(0xff, 0xf6, 0xed);
    /// `--wardrobe-apply-bg`（设为桌面按钮）
    pub const APPLY_BG: Color32 = Color32::from_rgb(0xb9, 0x38, 0x62);
    /// `--wardrobe-apply-ink`
    pub const WHITE: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
    /// `--wardrobe-control-line`（dock 分隔线 = `#ffffff25`，覆盖在房间色上）
    pub const CONTROL_LINE: Color32 = Color32::from_rgba_premultiplied(0x25, 0x25, 0x25, 0x25);
}

/// 上屏用配色板（`docs/theme.json colors.wardrobePalettes`，深色组）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Palette {
    /// rose（默认；默认皮肤/衬衣）
    Rose,
    /// blue（晴日学园/初雪来访/轻羽时刻）
    Blue,
    /// sage（森野漫游/晨露精灵）
    Sage,
    /// sand（旧街来信）
    Sand,
    /// wine（灯下新岁）
    Wine,
}

impl Palette {
    /// `--wardrobe-room` 深色值。
    pub fn room(self) -> Color32 {
        match self {
            Palette::Rose => c::ROOM_ROSE,
            Palette::Blue => c::ROOM_BLUE,
            Palette::Sage => c::ROOM_SAGE,
            Palette::Sand => c::ROOM_SAND,
            Palette::Wine => c::ROOM_WINE,
        }
    }

    /// 主题里的配色板键名（测试用）。
    pub fn key(self) -> &'static str {
        match self {
            Palette::Rose => "rose",
            Palette::Blue => "blue",
            Palette::Sage => "sage",
            Palette::Sand => "sand",
            Palette::Wine => "wine",
        }
    }
}

// ---------------------------------------------------------------------------
// 文案（逐字来自 docs/ui-spec.md §3.4；测试保证逐字一致）
// ---------------------------------------------------------------------------

/// 顶栏字标。
pub const T_WORDMARK: &str = "TooDesktop";
/// 顶栏面包屑（pageTitles.tuling = 角色）。
pub const T_BREADCRUMB: &str = "角色";
/// 侧栏主导航。
pub const SIDEBAR_NAV: &[&str] = &["角色", "聊天", "我的壁纸", "AI 创作", "演出工作室"];
/// 侧栏底栏。
pub const SIDEBAR_BOTTOM: &[&str] = &["任务中心", "设置"];
/// 当前角色名（图零零）。
pub const T_CHARACTER: &str = "图零零";
/// 新建角色。
pub const T_NEW_CHARACTER: &str = "新建角色";
/// 人设按钮。
pub const T_PERSONA: &str = "人设";
/// 角色设置按钮。
pub const T_CHARACTER_SETTINGS: &str = "角色设置";
/// 装扮名（当前装扮 = 衬衣）。
pub const T_OUTFIT: &str = "衬衣";
/// 舞台描述。
pub const T_STAGE_DESCRIPTION: &str = "把喜欢的小事，收进今天。";
/// 抽屉 tab（`衣橱` / `本套内容`）。
pub const RAIL_TABS: &[&str] = &["衣橱", "本套内容"];
/// 筛选行下拉（`全部系列`）。
pub const T_FILTER_ALL: &str = "全部系列";
/// 装扮总数文案（`{n} 套装扮`：14 套装扮）。
pub const T_COUNT: &[&str] = &["14", " 套装扮"];
/// 添加装扮。
pub const T_ADD: &str = "添加";
/// 装扮网格（3×3 可见页，第 2 格为当前选中「衬衣」）。
pub const TILE_NAMES: &[&str] = &[
    "默认皮肤",
    "衬衣",
    "晴日学园",
    "森野漫游",
    "旧街来信",
    "初雪来访",
    "灯下新岁",
    "晨露精灵",
    "轻羽时刻",
];
/// 装扮格配色板（与 TILE_NAMES 一一对应）。
pub const TILE_PALETTES: &[Palette] = &[
    Palette::Rose,
    Palette::Rose,
    Palette::Blue,
    Palette::Sage,
    Palette::Sand,
    Palette::Blue,
    Palette::Wine,
    Palette::Sage,
    Palette::Blue,
];
/// 分页计数（`1–9 / 14`，DOM 里是三段独立文本节点）。
pub const T_PAGE_COUNT: &[&str] = &["1–9", " / ", "14"];
/// 分页页码。
pub const PAGE_NUMBERS: &[&str] = &["1", "2"];
/// 底部活动入口：`听首歌` / `桌面跟着节奏动`。
pub const PORTAL_MUSIC: &[&str] = &["听首歌", "桌面跟着节奏动"];
/// 底部活动入口：`玩个小游戏` / `和图零零猜拳`。
pub const PORTAL_GAME: &[&str] = &["玩个小游戏", "和图零零猜拳"];
/// dock：屏幕选择（`主屏幕` · `{屏幕名}`）。
pub const T_DOCK_TARGET: &[&str] = &["主屏幕", " · ", "P27QBD-RG"];
/// 「设为桌面」按钮文案（R13：另有 `正在设为桌面…` / `已设为桌面` 两分支，本帧为 `设为桌面`）。
pub const T_APPLY: &str = "设为桌面";
/// dock 说明（本套装扮暂无日常）。
pub const T_DOCK_NOTE: &str = "这套装扮暂无日常，当前桌面保持不变。";
/// 播放条：桌面状态。
pub const T_DESKTOP_NONE: &str = "尚未启用桌面";
/// 播放条副文。
pub const T_DESKTOP_NOTE: &str = "图零零桌面列表已独立保存";
/// 播放条：互动。
pub const T_INTERACTION: &str = "互动";
/// 播放条：音乐模式入口。
pub const T_MUSIC_MODE: &str = "音乐模式";
/// 播放条：屏幕按钮。
pub const T_SCREEN: &str = "屏幕";
/// 播放条：播放列表按钮。
pub const T_QUEUE: &str = "播放列表";

/// 本屏用到的全部图标（测试保证 `assets/icons.json` 里存在且 Skia 可解析）。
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
    "Check",
    "Plus",
    "Heart",
    "RotateCw",
    "ArrowRight",
    "ArrowUpRight",
    "Search",
    "PanelRightClose",
    "ChevronDown",
    "ChevronLeft",
    "ChevronRight",
    "SkipBack",
    "Play",
    "SkipForward",
    "Headphones",
    "Volume2",
    "ListVideo",
    "Ellipsis",
];

// ---------------------------------------------------------------------------
// 几何常量（CSS 像素；DOM 实测，见 out/wardrobe-dom.json）
// ---------------------------------------------------------------------------

/// 窗口逻辑宽。
pub const W: f32 = 1600.0;
/// 窗口逻辑高。
pub const H: f32 = 1000.0;
/// 顶栏高。
pub const APPBAR_H: f32 = 44.0;
/// 侧栏宽。
pub const SIDEBAR_W: f32 = 224.0;
/// 抽屉宽（R8：1600px 窗口取 360px；默认 350 / ≤1180 时 304）。
pub const DRAWER_WIDTH: f32 = 360.0;
/// 舞台区顶（角色条底）。
pub const STAGE_TOP: f32 = 104.0;
/// 舞台区底（播放条顶）。
pub const STAGE_BOTTOM: f32 = 936.0;
/// 抽屉左边（= W - DRAWER_WIDTH）。
pub const RAIL_X: f32 = W - DRAWER_WIDTH;
/// 舞台三维位图位置/尺寸（CSS；设备像素整数对齐：280,287 → 1550,1050）。
pub const STAGE_CANVAS: (f32, f32, f32, f32) = (224.0, 229.6, 1016.0, 610.4);
/// 抽屉内容左右内边距（≥1450px：24px）。
pub const RAIL_PAD: f32 = 24.0;
/// 抽屉头高。
pub const RAIL_HEADER_H: f32 = 66.0;
/// 装扮网格列左边（3 列）。
pub const GRID_COLS_X: [f32; 3] = [1264.8, 1372.2, 1479.6];
/// 装扮网格行顶（3 行）。
pub const GRID_ROWS_Y: [f32; 3] = [218.0, 404.663, 591.325];
/// 装扮格宽。
pub const TILE_W: f32 = 96.4;
/// 装扮图区高。
pub const TILE_ART_H: f32 = 146.163;
/// 占位人物框：相对装扮图区的偏移与尺寸（DOM 实测）。
pub const FIGURE_BOX: (f32, f32, f32, f32) = (20.45, 10.012, 55.5, 126.125);
/// 入口海报卡位图（含 1px 外扩的设备像素框；music / game）。
pub const PORTAL_IMG: [(f32, f32, f32, f32); 2] =
    [(1264.0, 825.6, 152.0, 92.8), (1424.8, 825.6, 152.0, 92.8)];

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
    /// 字距（CSS px；仅 h2 的 -0.5）。
    pub spacing: f32,
    /// 文本（逐字，保留前后空格——Blink 按文本节点分别整形，前后空格参与前进量）。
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

// ---- 各区域文本表（x/top/size/weight/color 全部来自 DOM 计算样式）----

/// 顶栏（面包屑）。
pub const TEXT_APPBAR: &[TextSpec] = &[t(
    164.0,
    11.1,
    14.0,
    Weight::SemiBold,
    c::TEXT,
    T_BREADCRUMB,
)];

/// 角色条。
pub const TEXT_CHARACTER_BAR: &[TextSpec] = &[
    t(1402.8, 63.1, 14.0, Weight::SemiBold, c::TEXT, T_CHARACTER),
    t(
        292.8,
        63.85,
        13.0,
        Weight::Regular,
        c::ACCENT_TEXT,
        T_CHARACTER,
    ),
    t(
        419.4,
        63.85,
        13.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_NEW_CHARACTER,
    ),
    t(
        1467.6,
        64.6,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_PERSONA,
    ),
    t(
        1523.2,
        64.6,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_CHARACTER_SETTINGS,
    ),
];

/// 侧栏（主导航 + 底栏）。
pub const TEXT_SIDEBAR: &[TextSpec] = &[
    t(45.0, 67.25, 13.0, Weight::Regular, c::TEXT, SIDEBAR_NAV[0]),
    t(
        45.0,
        109.25,
        13.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        SIDEBAR_NAV[1],
    ),
    t(
        45.0,
        151.25,
        13.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        SIDEBAR_NAV[2],
    ),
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

/// 舞台说明区（`图零零 · 日常` / h2 / 描述）。
pub const TEXT_STAGE_HEAD: &[TextSpec] = &[
    t(
        252.0,
        134.4,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_CHARACTER,
    ),
    t(285.0, 134.4, 11.0, Weight::Regular, c::TEXT_MUTED, " · "),
    t(300.938, 134.4, 11.0, Weight::Regular, c::TEXT_MUTED, "日常"),
    TextSpec {
        x: 252.0,
        top: 156.5,
        size: 30.0,
        weight: Weight::Medium,
        color: c::TEXT,
        spacing: -0.5,
        text: T_OUTFIT,
    },
    t(
        252.0,
        208.8,
        11.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_STAGE_DESCRIPTION,
    ),
];

/// 本套内容 peek（右上）。
pub const TEXT_PEEK: &[TextSpec] = &[t(
    1137.2,
    161.75,
    11.0,
    Weight::Regular,
    c::TEXT_MUTED,
    RAIL_TABS[1],
)];

/// 舞台应用 dock（屏幕选择行 + 说明）。
pub const TEXT_DOCK: &[TextSpec] = &[
    t(
        524.0,
        878.35,
        11.0,
        Weight::Regular,
        c::TEXT,
        T_DOCK_TARGET[0],
    ),
    t(
        557.0,
        878.35,
        11.0,
        Weight::Regular,
        c::TEXT,
        T_DOCK_TARGET[1],
    ),
    t(
        572.938,
        878.35,
        11.0,
        Weight::Regular,
        c::TEXT,
        T_DOCK_TARGET[2],
    ),
    t(
        501.0,
        914.8,
        10.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_DOCK_NOTE,
    ),
];

/// 抽屉头 tab。
pub const TEXT_RAIL_TABS: &[TextSpec] = &[
    t(1264.8, 126.85, 13.0, Weight::Regular, c::TEXT, RAIL_TABS[0]),
    t(
        1312.8,
        126.85,
        13.0,
        Weight::Regular,
        c::TEXT_MUTED,
        RAIL_TABS[1],
    ),
];

/// 抽屉筛选行。
pub const TEXT_RAIL_FILTER: &[TextSpec] = &[
    t(1272.8, 185.75, 11.0, Weight::Regular, c::TEXT, T_FILTER_ALL),
    t(
        1403.26,
        185.75,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_COUNT[0],
    ),
    t(
        1415.47,
        185.75,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_COUNT[1],
    ),
    t(
        1545.2,
        185.75,
        11.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_ADD,
    ),
];

/// 装扮名（9 格；第 2 格为选中态 accent-text）。
pub const TEXT_TILE_NAMES: &[TextSpec] = &[
    t(
        1264.8,
        370.163,
        13.0,
        Weight::Medium,
        c::TEXT,
        TILE_NAMES[0],
    ),
    t(
        1372.2,
        370.163,
        13.0,
        Weight::Medium,
        c::ACCENT_TEXT,
        TILE_NAMES[1],
    ),
    t(
        1479.6,
        370.163,
        13.0,
        Weight::Medium,
        c::TEXT,
        TILE_NAMES[2],
    ),
    t(
        1264.8,
        556.825,
        13.0,
        Weight::Medium,
        c::TEXT,
        TILE_NAMES[3],
    ),
    t(
        1372.2,
        556.825,
        13.0,
        Weight::Medium,
        c::TEXT,
        TILE_NAMES[4],
    ),
    t(
        1479.6,
        556.825,
        13.0,
        Weight::Medium,
        c::TEXT,
        TILE_NAMES[5],
    ),
    t(
        1264.8,
        743.487,
        13.0,
        Weight::Medium,
        c::TEXT,
        TILE_NAMES[6],
    ),
    t(
        1372.2,
        743.487,
        13.0,
        Weight::Medium,
        c::TEXT,
        TILE_NAMES[7],
    ),
    t(
        1479.6,
        743.487,
        13.0,
        Weight::Medium,
        c::TEXT,
        TILE_NAMES[8],
    ),
];

/// 分页计数与页码。
pub const TEXT_PAGINATION: &[TextSpec] = &[
    t(
        1264.8,
        778.25,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_PAGE_COUNT[0],
    ),
    t(
        1282.91,
        778.25,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_PAGE_COUNT[1],
    ),
    t(
        1292.16,
        778.25,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_PAGE_COUNT[2],
    ),
    t(
        1514.66,
        777.5,
        12.0,
        Weight::Regular,
        c::ACCENT_TEXT,
        PAGE_NUMBERS[0],
    ),
    t(
        1537.66,
        777.5,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
        PAGE_NUMBERS[1],
    ),
];

/// 活动入口标题/副题。
pub const TEXT_PORTALS: &[TextSpec] = &[
    t(
        1275.6,
        868.5,
        14.0,
        Weight::SemiBold,
        c::PORTAL_INK,
        PORTAL_MUSIC[0],
    ),
    t(
        1436.2,
        868.5,
        14.0,
        Weight::SemiBold,
        c::PORTAL_INK,
        PORTAL_GAME[0],
    ),
    t(
        1275.6,
        892.5,
        9.0,
        Weight::Regular,
        c::PORTAL_INK,
        PORTAL_MUSIC[1],
    ),
    t(
        1436.2,
        892.5,
        9.0,
        Weight::Regular,
        c::PORTAL_INK,
        PORTAL_GAME[1],
    ),
];

/// 播放条文本（状态 / 按钮 / 计数）。
pub const TEXT_PLAYER: &[TextSpec] = &[
    t(248.0, 951.9, 12.0, Weight::Medium, c::TEXT, T_DESKTOP_NONE),
    t(
        248.0,
        969.3,
        10.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_DESKTOP_NOTE,
    ),
    t(
        1061.89,
        959.4,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        T_INTERACTION,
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
    t(1092.89, 960.15, 11.0, Weight::Regular, c::TEXT_MUTED, "0"),
    t(1511.22, 960.9, 10.0, Weight::Regular, c::TEXT_MUTED, "0"),
];

// ---------------------------------------------------------------------------
// 位图资产（舞台三维单帧 / 活动入口海报卡合成层）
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

/// 9 个装扮格的占位人物位图（真实角色图缺失 → 与参考一致的占位渲染；CSS 目标矩形见
/// `out/wardrobe-figures.json`，由 `tools/extract-wardrobe-figures.py` 生成）。
const FIGURE_PNGS: [&[u8]; 9] = [
    include_bytes!("../assets/wardrobe/figure-0.png"),
    include_bytes!("../assets/wardrobe/figure-1.png"),
    include_bytes!("../assets/wardrobe/figure-2.png"),
    include_bytes!("../assets/wardrobe/figure-3.png"),
    include_bytes!("../assets/wardrobe/figure-4.png"),
    include_bytes!("../assets/wardrobe/figure-5.png"),
    include_bytes!("../assets/wardrobe/figure-6.png"),
    include_bytes!("../assets/wardrobe/figure-7.png"),
    include_bytes!("../assets/wardrobe/figure-8.png"),
];

/// 9 个占位人物位图的 CSS 目标矩形（x, y, w, h；与设备像素 1:1）。
pub const FIGURE_RECTS: [(f32, f32, f32, f32); 9] = [
    (1284.0, 227.2, 57.6, 128.0),
    (1391.2, 227.2, 58.4, 128.0),
    (1499.2, 227.2, 57.6, 128.0),
    (1284.0, 413.6, 57.6, 128.0),
    (1391.2, 413.6, 58.4, 128.0),
    (1499.2, 413.6, 57.6, 128.0),
    (1284.0, 600.0, 57.6, 128.8),
    (1391.2, 600.0, 58.4, 128.8),
    (1499.2, 600.0, 57.6, 128.8),
];

/// 角色条头像位图（含圆形裁切与 --accent-wash 底；CSS 矩形 248.0,54.4 37.6×38.4）。
const AVATAR_PNG: &[u8] = include_bytes!("../assets/wardrobe/avatar.png");

fn figures() -> &'static [Bitmap; 9] {
    static FIGURES: OnceLock<[Bitmap; 9]> = OnceLock::new();
    FIGURES.get_or_init(|| FIGURE_PNGS.map(|png| decode(png, "占位人物")))
}

fn avatar_bitmap() -> &'static Bitmap {
    static AVATAR: OnceLock<Bitmap> = OnceLock::new();
    AVATAR.get_or_init(|| decode(AVATAR_PNG, "角色头像"))
}

/// 舞台三维视图单帧（1270×763 设备像素；来源见模块文档）。
fn stage_bitmap() -> &'static Bitmap {
    static STAGE: OnceLock<Bitmap> = OnceLock::new();
    STAGE.get_or_init(|| decode(include_bytes!("../assets/wardrobe/stage.png"), "舞台"))
}

/// 活动入口海报卡底图（含 CSS 渐变遮罩与圆角边框；190×116 设备像素）。
fn portal_bitmaps() -> &'static [Bitmap; 2] {
    static PORTALS: OnceLock<[Bitmap; 2]> = OnceLock::new();
    PORTALS.get_or_init(|| {
        [
            decode(
                include_bytes!("../assets/wardrobe/portal-music.png"),
                "听首歌海报",
            ),
            decode(
                include_bytes!("../assets/wardrobe/portal-game.png"),
                "玩个小游戏海报",
            ),
        ]
    })
}

// ---------------------------------------------------------------------------
// 绘制助手
// ---------------------------------------------------------------------------

/// 吸附后的逻辑矩形（CSS 值进；Skia 侧再 × DPI 得到设备像素）。
fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::from_egui(crate::pixels::rect_px(x0, y0, x1, y1))
}

/// 不吸附的矩形（用于 Chromium 亚像素绘制的元素，如 3px 圆点、2px 粉条、位图）。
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
/// Chromium 的 `opacity`/`color-mix` 都是 source-over；对**已知背景**的禁用控件，
/// 先混合成不透明色再交给画笔，避免半透明色走 `Painter` 的二次预乘路径。
fn over(fg: Color32, a: f32, bg: Color32) -> Color32 {
    let mix = |f: u8, b: u8| -> u8 {
        (f as f32 * a + b as f32 * (1.0 - a))
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(
        mix(fg.r(), bg.r()),
        mix(fg.g(), bg.g()),
        mix(fg.b(), bg.b()),
    )
}

/// 文本基线（设备像素）：Range 行盒顶吸附到整设备像素 + `usWinAscent`（1.16em）。
///
/// 与 `pixels::baseline` 的分工：后者用于「块级行盒」（行高已知、由 Blink 行盒公式推进），
/// 本屏大量文本是 flex 项/`<span>`，行盒顶由 DOM 直接给出（`Range.getClientRects`），
/// 故用「行盒顶 + 字体 ascent」反推基线（两者在 `设置→模型` 屏的文本上完全等价）。
fn text_base(top: f32, size: f32) -> f32 {
    let asc_dev = (1.16 * size * 1.25).round();
    ((top * 1.25).round() + asc_dev) / 1.25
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

/// 绘制解码位图（1:1 设备像素；rect 的 CSS 边界需对应整设备像素）。
fn bitmap(p: &mut Painter, bmp: &Bitmap, r: RectF) {
    p.image_rgba(r, bmp.w, bmp.h, &bmp.rgba, 1.0);
}

// ---------------------------------------------------------------------------
// 屏幕绘制（1600×1000 CSS → 2000×1250 设备像素）
// ---------------------------------------------------------------------------

/// 渲染「衣橱 / 角色主页」整屏。
///
/// 由 `skia_painter::live::SkiaHost` 在 eframe 的 `PaintCallback` 里调用；
/// 离屏验收入口是 `too-desktop-egui --skia-screen out/wardrobe.png --screen wardrobe`。
pub fn draw(p: &mut Painter) {
    draw_base(p, true);
}

/// 同一屏的「弹窗打开」底图（供「音乐模式」屏复用）。
///
/// 原版顶栏右上角的导览问号（`TourButton`）在任意 `dialog[open]` 时被移除：
/// `guided-tour.tsx` 的 `currentTour()` 是 `found && !dialogOpen(...) ? found : undefined`，
/// 每 300ms 的 tick 会把 `available=null` 广播给按钮 → 不渲染。右侧工具组是右对齐 flex，
/// 少掉 28px 按钮 + 4px gap 后，组左缘（`::before` 分隔线）从 1347.2 右移到 1379.2，
/// 月亮/设置/状态点位置不变。其余 6 个区域与 [`draw`] 逐像素一致。
pub fn draw_without_tour(p: &mut Painter) {
    draw_base(p, false);
}

fn draw_base(p: &mut Painter, tour: bool) {
    draw_backgrounds(p);
    draw_appbar(p, tour);
    draw_sidebar(p);
    draw_character_bar(p);
    draw_stage(p);
    draw_rail(p);
    draw_player(p);
}

/// 底色与分区（顶栏/侧栏/角色条/舞台/抽屉/播放条）+ 1 物理像素分隔线。
fn draw_backgrounds(p: &mut Painter) {
    p.fill_rect(raw(0.0, 0.0, W, H), c::CANVAS);
    // 顶栏 + 侧栏
    p.fill_rect(raw(0.0, 0.0, W, APPBAR_H), c::SHELL);
    p.fill_rect(raw(0.0, APPBAR_H, SIDEBAR_W, H), c::SHELL);
    // 角色条（工作区顶部 60px）
    p.fill_rect(raw(SIDEBAR_W, APPBAR_H, W, STAGE_TOP), c::PANEL);
    // 舞台房间（rose 默认配色板；右侧被抽屉覆盖）
    p.fill_rect(raw(SIDEBAR_W, STAGE_TOP, W, STAGE_BOTTOM), c::ROOM_ROSE);
    // 播放条 + 抽屉
    p.fill_rect(raw(SIDEBAR_W, STAGE_BOTTOM, W, H), c::PANEL);
    p.fill_rect(raw(RAIL_X, STAGE_TOP, W, STAGE_BOTTOM), c::PANEL);

    // ---- 1 物理像素分隔线（位置为 Chromium 吸附后的设备行/列）----
    hair_h(p, 0.0, W, 43.2, c::LINE); // 顶栏底边（设备行 54）
    hair_v(p, APPBAR_H, H, 223.2, c::LINE); // 侧栏右边（设备列 279）
    hair_h(p, SIDEBAR_W, W, 103.2, c::LINE); // 角色条底边（设备行 129）
    hair_v(p, STAGE_TOP, STAGE_BOTTOM, 1240.0, c::LINE); // 抽屉左边（设备列 1550）
    hair_h(p, RAIL_X + 0.8, W, 169.6, c::LINE); // 抽屉头底边（设备行 212）
    hair_h(p, RAIL_X + 0.8, W, 811.2, c::LINE); // 入口区顶边（设备行 1014）
    hair_h(p, SIDEBAR_W, W, 936.0, c::LINE); // 播放条顶边（设备行 1170）
}

/// 顶栏：品牌图标 + 字标 + 粉点 + 面包屑 + 右侧工具组。
///
/// `tour=false` 时不画导览问号，并把工具组分隔线右移 32px（弹窗打开态，见
/// [`draw_without_tour`]）。
fn draw_appbar(p: &mut Painter, tour: bool) {
    // 品牌图标（128px PNG → 26×26 设备像素，Triangle 预缩放；与设置屏同一标定）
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
    texts(p, TEXT_APPBAR);

    // 工具组分隔竖线（appbar-tools::before：1px，top 6 / bottom 6 of 28px 工具条）
    if tour {
        hair_v(p, 13.6, 29.6, 1347.0, c::LINE);
        ic(p, "CircleHelp", 1365.5, 14.1, 15.0, c::TEXT_MUTED);
    } else {
        hair_v(p, 13.6, 29.6, 1379.2, c::LINE);
    }
    ic(p, "Moon", 1398.0, 14.6, 14.0, c::TEXT_MUTED);
    ic(p, "Settings2", 1430.0, 14.6, 14.0, c::TEXT_MUTED);
    // 运行状态点（3×3 CSS，warning）：设备边界非整数，按未吸附矩形绘制（与 Chromium AA 一致）
    p.fill_rect(raw(1444.0, 11.6, 1447.0, 14.6), c::WARNING);
}

/// 左侧栏：主导航 5 项 + 底栏（任务中心/设置）+ 警告点。
fn draw_sidebar(p: &mut Painter) {
    // 激活行底（--hover，8px 圆角）
    p.fill_rrect(rect(9.0, 58.0, 214.2, 96.0), Corners::all(8.0), c::HOVER);
    let nav_icons = [
        "UsersRound",
        "MessageCircleHeart",
        "Monitor",
        "Workflow",
        "Clapperboard",
    ];
    for (i, name) in nav_icons.iter().enumerate() {
        let y = 58.0 + 42.0 * i as f32;
        let color = if i == 0 {
            c::ACCENT_TEXT
        } else {
            c::TEXT_SECONDARY
        };
        ic(p, name, 19.0, y + 11.0, 16.0, color);
    }
    texts(p, TEXT_SIDEBAR);
    ic(p, "ListChecks", 19.0, 907.0, 15.0, c::TEXT_SECONDARY);
    ic(p, "Settings2", 19.0, 940.0, 15.0, c::TEXT_SECONDARY);
    // 设置异常点（7×7 CSS；参考图黄色核心 8×7 设备像素，圆心实测 ≈(250.75, 1184.2) 设备）
    p.fill_circle(200.6, 947.4, 3.5, c::WARNING);
}

/// 角色条：当前角色胶囊 + 新建角色 + 右侧角色名/人设/角色设置。
fn draw_character_bar(p: &mut Painter) {
    // 当前角色胶囊（--accent-wash 底 + --accent-line 1px 边，999px 圆角）
    let pill = rect(244.0, 51.6, 364.6, 95.6);
    p.border_rrect_over(
        pill,
        Corners::all(22.0),
        HAIR,
        c::ACCENT_LINE,
        c::ACCENT_WASH,
    );
    // 头像（36×36 圆 + 占位人物；占位渲染位图 1:1）
    bitmap(p, avatar_bitmap(), raw(248.0, 54.4, 285.6, 92.8));
    // 「新建角色」胶囊（无边框；头像底 --field）
    p.fill_circle(393.4, 73.6, 18.0, c::FIELD);
    ic(p, "Check", 339.8, 67.6, 12.0, c::ACCENT_TEXT);
    ic(p, "Plus", 385.4, 65.6, 16.0, c::TEXT_MUTED);
    texts(p, TEXT_CHARACTER_BAR);
}

/// 舞台：三维单帧位图 + 说明区 + 本套内容 peek + dock。
fn draw_stage(p: &mut Painter) {
    // 1) 三维视图（1270×763 设备像素，1:1）
    bitmap(
        p,
        stage_bitmap(),
        raw(
            STAGE_CANVAS.0,
            STAGE_CANVAS.1,
            STAGE_CANVAS.0 + STAGE_CANVAS.2,
            STAGE_CANVAS.1 + STAGE_CANVAS.3,
        ),
    );
    // 2) 说明区（图零零 · 日常 / 衬衣 / 描述 + 收藏/重播按钮）
    texts(p, TEXT_STAGE_HEAD);
    ic(p, "Heart", 336.0, 172.25, 14.0, c::TEXT_MUTED);
    ic(
        p,
        "RotateCw",
        368.0,
        172.25,
        14.0,
        over(c::TEXT_MUTED, 0.38, c::ROOM_ROSE),
    );
    // 3) 本套内容 peek（右上）
    texts(p, TEXT_PEEK);
    ic(p, "ArrowRight", 1189.2, 163.0, 14.0, c::TEXT_MUTED);

    // 4) 应用 dock（bottom 28px，居中于扣除抽屉后的舞台区：x 497..967）
    //    屏幕选择行下边框（--wardrobe-control-line = #ffffff25 覆盖在房间色上）
    p.fill_rect(
        raw(497.0, 907.2, 809.0, 908.0),
        over(c::WHITE, 0x25 as f32 / 255.0, c::ROOM_ROSE),
    );
    ic(p, "Monitor", 501.0, 879.1, 15.0, c::TEXT_MUTED);
    texts(p, TEXT_DOCK);
    ic(p, "ChevronDown", 793.0, 880.6, 12.0, c::TEXT_MUTED);
    // 「设为桌面」（disabled → opacity .38，Chromium 把它作为独立合成层，栅格平移 +0.5
    // 设备像素；底/字/箭头都用「预混合到房间色」的不透明等价色，避免二次预乘）。
    // opacity .38 在 Chromium 里是「整层合成」：用 Skia 图层 alpha=97 复现（否则底色/字的
    // 两次 8-bit 舍入会差 1 级、字形边缘多出 ~600 像素残差）。
    let layer = skia_safe::Rect::from_ltrb(826.0 * 1.25, 865.0 * 1.25, 969.0 * 1.25, 910.0 * 1.25);
    p.canvas().save_layer_alpha(layer, 97);
    p.fill_rrect(
        rect(827.0, 866.0, 967.0, 908.0),
        Corners::all(7.0),
        c::APPLY_BG,
    );
    p.text(
        841.8,
        text_base(877.25, 13.0),
        T_APPLY,
        13.0,
        Weight::SemiBold,
        c::WHITE,
    );
    p.icon("ArrowUpRight", snap(937.2), snap(879.5), 15.0, c::WHITE);
    p.canvas().restore();
}

/// 抽屉：头/tab + 筛选行 + 3×3 装扮格 + 分页 + 活动入口。
fn draw_rail(p: &mut Painter) {
    // ---- 头：tab（衣橱选中，2px 粉底线，Chromium 吸附为 3 设备行）+ 搜索/收起 ----
    p.fill_rect(raw(1264.8, 168.0, 1291.2, 170.4), c::PINK);
    texts(p, TEXT_RAIL_TABS);
    ic(p, "Search", 1522.0, 129.6, 14.0, c::TEXT_MUTED);
    ic(p, "PanelRightClose", 1554.5, 129.1, 15.0, c::TEXT_MUTED);

    // ---- 筛选行 ----
    texts(p, TEXT_RAIL_FILTER);
    ic(p, "ChevronDown", 1324.8, 188.0, 12.0, c::TEXT_MUTED);
    ic(p, "Plus", 1528.2, 187.5, 13.0, c::TEXT_SECONDARY);

    // ---- 装扮网格 3×3 ----
    for (i, _name) in TILE_NAMES.iter().enumerate() {
        let col = i % 3;
        let row = i / 3;
        let x = GRID_COLS_X[col];
        let y = GRID_ROWS_Y[row];
        // 每格底：配色板 room 色
        p.fill_rect(
            rect(x, y, x + TILE_W, y + TILE_ART_H),
            TILE_PALETTES[i].room(),
        );
        // 占位人物（与参考一致的占位渲染位图，1:1）
        let (fx, fy, fw, fh) = FIGURE_RECTS[i];
        bitmap(p, &figures()[i], raw(fx, fy, fx + fw, fy + fh));
    }
    // 选中格（第 2 格）：底部 2px 粉条（参考图实测设备矩形 x1715..1836, y453..455）
    p.fill_rect(raw(1372.0, 362.4, 1468.8, 364.0), c::PINK);
    texts(p, TEXT_TILE_NAMES);

    // ---- 分页 ----
    // 当前页按钮底（--accent-wash，8px 圆角）
    p.fill_rrect(
        rect(1507.0, 773.5, 1529.0, 799.5),
        Corners::all(8.0),
        c::ACCENT_WASH,
    );
    texts(p, TEXT_PAGINATION);
    ic(
        p,
        "ChevronLeft",
        1486.0,
        779.5,
        14.0,
        over(c::TEXT_MUTED, 0.38, c::PANEL),
    );
    ic(p, "ChevronRight", 1559.0, 779.5, 14.0, c::TEXT_MUTED);

    // ---- 活动入口（海报底图 + 逐字标题/副题）----
    let portals = portal_bitmaps();
    for (i, bmp) in portals.iter().enumerate() {
        let (x, y, w, h) = PORTAL_IMG[i];
        bitmap(p, bmp, raw(x, y, x + w, y + h));
    }
    texts(p, TEXT_PORTALS);
}

/// 播放条：桌面状态 + 传输控制 + 互动/音乐/屏幕/音量/队列/更多。
fn draw_player(p: &mut Painter) {
    // 底：互动按钮描边（1px --line-strong，8px 圆角）+ 队列计数徽标（--field，设备矩形实测
    // x1883..1903 / y1201..1220 → CSS 1506.4,960.8 - 1522.4,976.0）。先画底再画字。
    p.stroke_rrect(
        rect(1027.088, 952.4, 1109.801, 984.4),
        Corners::all(8.0),
        HAIR,
        c::LINE_STRONG,
    );
    p.fill_rect(raw(1506.4, 960.8, 1522.4, 976.0), c::FIELD);
    // 音量：滑轨（2px 高，--hover 色，设备行 1209..1212）+ 8×12 粉色滑块（左端）
    p.fill_rect(raw(1332.0, 967.2, 1402.4, 969.6), c::HOVER);
    p.fill_rect(raw(1332.0, 962.4, 1340.0, 974.4), c::PINK);
    // 文本
    texts(p, TEXT_PLAYER);
    // 图标（禁用态用预混合到面板底的不透明等价色）
    ic(
        p,
        "SkipBack",
        925.088,
        960.4,
        16.0,
        over(c::TEXT_SECONDARY, 0.38, c::PANEL),
    );
    ic(
        p,
        "Play",
        956.088,
        959.4,
        18.0,
        over(c::TEXT_SECONDARY, 0.38, c::PANEL),
    );
    ic(
        p,
        "SkipForward",
        989.088,
        960.4,
        16.0,
        over(c::TEXT_SECONDARY, 0.38, c::PANEL),
    );
    ic(p, "Clapperboard", 1037.888, 959.9, 17.0, c::TEXT_SECONDARY);
    ic(p, "Headphones", 1134.6, 959.9, 17.0, c::TEXT_SECONDARY);
    ic(p, "Monitor", 1239.2, 960.4, 16.0, c::TEXT_SECONDARY);
    ic(p, "Volume2", 1309.0, 960.9, 15.0, c::TEXT_MUTED);
    ic(p, "ListVideo", 1430.0, 959.4, 18.0, c::TEXT_SECONDARY);
    ic(p, "Ellipsis", 1553.0, 959.4, 18.0, c::TEXT_SECONDARY);
}

// ---------------------------------------------------------------------------
// 品牌位图（与 settings_models 同一份资产/缩放核）
// ---------------------------------------------------------------------------

/// 品牌图标 26×26 设备像素 RGBA（128px PNG 用 Triangle 核预缩放，见迁移报告 §5.4）。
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
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// 令牌与 docs/theme.json（colors.dark / wardrobePalettes）一致（R1）。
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
            ("pink", c::PINK),
            ("accentText", c::ACCENT_TEXT),
            ("accentWash", c::ACCENT_WASH),
            ("accentLine", c::ACCENT_LINE),
            ("warning", c::WARNING),
        ] {
            assert_eq!(
                got,
                expect(key),
                "令牌 {key} 与 docs/theme.json 不一致（R1）"
            );
        }
        // 衣橱专用令牌（`--wardrobe-portal-ink` 在 colors.dark；apply 三件套在 colors.fixed）
        assert_eq!(
            c::PORTAL_INK,
            expect("wardrobePortalInk"),
            "wardrobePortalInk"
        );
        let fixed = &v["colors"]["fixed"];
        assert_eq!(
            c::APPLY_BG,
            crate::theme::parse_hex_color(fixed["wardrobeApplyBg"].as_str().unwrap_or(""))
                .unwrap_or_default()
                .to_egui(),
            "wardrobeApplyBg 与 theme.json 不一致"
        );
        assert_eq!(
            c::WHITE,
            crate::theme::parse_hex_color(fixed["wardrobeApplyInk"].as_str().unwrap_or(""))
                .unwrap_or_default()
                .to_egui(),
            "wardrobeApplyInk 与 theme.json 不一致"
        );
        // 配色板 room（colors.wardrobePalettes）
        let pal = &v["colors"]["wardrobePalettes"];
        for p in [
            Palette::Rose,
            Palette::Blue,
            Palette::Sage,
            Palette::Sand,
            Palette::Wine,
        ] {
            let s = pal[p.key()]["dark"]["room"].as_str().unwrap_or("");
            assert_eq!(
                p.room(),
                crate::theme::parse_hex_color(s)
                    .unwrap_or_default()
                    .to_egui(),
                "配色板 {} 的 room 与 theme.json 不一致",
                p.key()
            );
        }
    }

    /// 文案逐字来自 docs/ui-spec.md §3.4（含 R8/R13 分支说明）。
    #[test]
    fn text_is_verbatim_from_spec() {
        // showroom aria / 按钮 / 说明
        assert_eq!(T_BREADCRUMB, "角色");
        assert_eq!(T_OUTFIT, "衬衣");
        assert_eq!(T_STAGE_DESCRIPTION, "把喜欢的小事，收进今天。");
        assert_eq!(T_DOCK_NOTE, "这套装扮暂无日常，当前桌面保持不变。");
        assert_eq!(T_APPLY, "设为桌面");
        // 抽屉
        assert_eq!(RAIL_TABS, ["衣橱", "本套内容"]);
        assert_eq!(T_FILTER_ALL, "全部系列");
        assert_eq!(T_COUNT.concat(), "14 套装扮");
        assert_eq!(T_ADD, "添加");
        assert_eq!(T_PAGE_COUNT.concat(), "1–9 / 14");
        // 活动入口
        assert_eq!(PORTAL_MUSIC, ["听首歌", "桌面跟着节奏动"]);
        assert_eq!(PORTAL_GAME, ["玩个小游戏", "和图零零猜拳"]);
        // 侧栏 / 角色条
        assert_eq!(
            SIDEBAR_NAV,
            ["角色", "聊天", "我的壁纸", "AI 创作", "演出工作室"]
        );
        assert_eq!(SIDEBAR_BOTTOM, ["任务中心", "设置"]);
        assert_eq!(T_NEW_CHARACTER, "新建角色");
        // 播放条
        assert_eq!(T_DESKTOP_NONE, "尚未启用桌面");
        assert_eq!(T_DESKTOP_NOTE, "图零零桌面列表已独立保存");
        assert_eq!(T_MUSIC_MODE, "音乐模式");
        assert_eq!(T_QUEUE, "播放列表");
        // 网格
        assert_eq!(TILE_NAMES.len(), 9);
        assert_eq!(TILE_PALETTES.len(), 9);
        assert_eq!(TILE_NAMES[1], "衬衣");
        // 文本表总量（55 个可见文本节点；wordmark 与按钮内容单独绘制）
        let total = TEXT_APPBAR.len()
            + TEXT_CHARACTER_BAR.len()
            + TEXT_SIDEBAR.len()
            + TEXT_STAGE_HEAD.len()
            + TEXT_PEEK.len()
            + TEXT_DOCK.len()
            + TEXT_RAIL_TABS.len()
            + TEXT_RAIL_FILTER.len()
            + TEXT_TILE_NAMES.len()
            + TEXT_PAGINATION.len()
            + TEXT_PORTALS.len()
            + TEXT_PLAYER.len();
        assert_eq!(total, 55, "文本节点数与 DOM 实测不一致");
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

    /// 无 GPU 的冒烟：CPU 光栅画布 1:1 跑完整屏，检查关键纯色区域。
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
        assert_eq!(at(300, 250), [0x28, 0x24, 0x2c], "舞台房间 ROOM_ROSE");
        assert_eq!(at(1990, 250), [0x24, 0x24, 0x27], "抽屉 PANEL");
        assert_eq!(at(300, 1200), [0x24, 0x24, 0x27], "播放条 PANEL");
        assert_eq!(
            at(1600, 340),
            [0x28, 0x24, 0x2c],
            "装扮格 rose room（无人物处）"
        );
    }
}
