//! 「主窗口聊天页」屏幕的像素级复刻（`page='chat'`，`TulingChatPage`）。
//!
//! 规范来源：`docs/ui-spec.md` §3.1/§3.0 与 `docs/theme.json`（深色令牌）。
//! 几何/文案逐项对照 Electron 原版实测
//! （`apps/desktop-egui/out/reference-geometry-chat.json`，参考图
//! `docs/pixel-ref/chat-dark.png`，1600×1000 CSS @125% DPI）。
//!
//! 坐标系：**1 egui 点 = 1 CSS 像素**（窗口 1600×1000 点，125% DPI 下 1 点 = 1.25 物理像素）。
//! 所有矩形边缘吸附到物理像素网格（对齐 Chromium 的像素吸附）；文字基线按 Blink 行盒公式
//! `baseline = top + (line_height - 1.2em)/2 + ascent`（ascent = 1em）放置并吸附整物理像素。
//! 复用 `settings_models` 已标定的字体/图标/基线/像素吸附基建（样板屏先例）。

use std::sync::OnceLock;

use egui::{Color32, Pos2, Rect, Stroke};

use crate::egui_pen::{brand_texture, icon, install_fonts, text, text_spaced, Weight};
use crate::pixels::{baseline, hair_h, hair_v, rect_px};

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
    /// 参考图实测：头像人物剪影（#c9b8c4@55% 合成到 --accent-wash）。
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

// ---------------------------------------------------------------------------
// 字体安装（一次）
// ---------------------------------------------------------------------------

fn install_once(ctx: &egui::Context) {
    static ONCE: OnceLock<()> = OnceLock::new();
    let ctx = ctx.clone();
    ONCE.get_or_init(|| {
        install_fonts(&ctx);
        // 与设置页一致：Chromium 不做暗色字形覆盖度增强，用接近 1 的 gamma 校准字重。
        let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
        style.visuals.text_options.color_transfer_function =
            egui::epaint::FontColorTransferFunction::Gamma(0.80);
        ctx.set_style_of(egui::Theme::Dark, style);
    });
}

// ---------------------------------------------------------------------------
// 屏幕绘制
// ---------------------------------------------------------------------------

/// 渲染「主窗口聊天页」整屏（1600×1000 点）。调用方负责把窗口设为该尺寸。
pub fn render(ui: &mut egui::Ui) {
    install_once(ui.ctx());
    let p = ui.painter().clone();
    let brand = brand_texture(ui.ctx());

    // ---- 外壳底色（§3.0）----
    p.rect_filled(rect_px(0.0, 0.0, 1600.0, 1000.0), 0.0, c::CANVAS);
    p.rect_filled(rect_px(0.0, 0.0, 1600.0, 44.0), 0.0, c::SHELL);
    p.rect_filled(rect_px(0.0, 44.0, 224.0, 1000.0), 0.0, c::SHELL);

    // ---- 外壳分隔线（0.8px = 1 物理像素）----
    hair_h(&p, 0.0, 1600.0, 43.2, c::LINE); // 顶栏底边
    hair_v(&p, 44.0, 1000.0, 223.2, c::LINE); // 侧栏右边

    draw_appbar(ui, &p, &brand);
    draw_sidebar(&p);
    draw_stage(&p);
    draw_chat(&p);
}

/// 顶栏：wordmark + 面包屑 + 右侧工具组（帮助/主题/运行状态）。
fn draw_appbar(ui: &mut egui::Ui, p: &egui::Painter, brand: &egui::TextureHandle) {
    // wordmark：图标 21×21 + 字标 + 4×4 粉点
    p.image(
        brand.id(),
        rect_px(30.19, 11.1, 51.19, 32.1),
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
    text_spaced(
        ui,
        58.19,
        baseline(15.1, 13.0, 13.0),
        T_WORDMARK,
        13.0,
        Weight::Wordmark,
        c::TEXT,
        -0.4,
    );
    p.rect_filled(rect_px(127.8, 24.1, 131.8, 28.1), 0.0, c::PINK);

    // 面包屑
    text(
        p,
        164.0,
        baseline(11.1, 21.0, 14.0),
        T_BREADCRUMB,
        14.0,
        Weight::SemiBold,
        c::TEXT,
    );

    // 工具组分隔竖线 + 三个图标按钮
    hair_v(p, 13.6, 29.6, 1347.0, c::LINE);
    icon(p, "CircleHelp", 1365.5, 14.1, 15.0, c::TEXT_MUTED);
    icon(p, "Moon", 1398.0, 14.6, 14.0, c::TEXT_MUTED);
    icon(p, "Settings2", 1430.0, 14.6, 14.0, c::TEXT_MUTED);
    // 运行状态点（3×3，warning = 有需要处理的问题）
    p.rect_filled(rect_px(1444.0, 11.6, 1447.0, 14.6), 0.0, c::WARNING);
}

/// 左侧栏：主导航 5 项（聊天 active+焦点环）+ 底栏（任务中心/设置）。
fn draw_sidebar(p: &egui::Painter) {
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
            p.rect_filled(
                rect_px(9.0, y, 214.2, y + 38.0),
                egui::CornerRadius::same(8),
                c::HOVER,
            );
            // 焦点环：outline 2px var(--focus) / offset 2px；参考图实测外扩 3.2px、环带 2 物理像素。
            p.rect_stroke(
                rect_px(5.8, y - 3.2, 217.4, y + 41.2),
                egui::CornerRadius::same(11),
                Stroke::new(1.6, c::FOCUS),
                egui::StrokeKind::Inside,
            );
        }
        let icon_c = if i == 1 {
            c::ACCENT_TEXT
        } else {
            c::TEXT_SECONDARY
        };
        let label_c = if i == 1 { c::TEXT } else { c::TEXT_SECONDARY };
        icon(p, icons[i], 19.0, y + 11.0, 16.0, icon_c);
        text(
            p,
            45.0,
            baseline(y + 9.25, 19.5, 13.0),
            label,
            13.0,
            Weight::Regular,
            label_c,
        );
    }
    // 底栏：任务中心
    icon(p, "ListChecks", 19.0, 907.0, 15.0, c::TEXT_SECONDARY);
    text(
        p,
        44.0,
        baseline(905.5, 18.0, 12.0),
        SIDEBAR_BOTTOM[0],
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );
    // 底栏：设置（本页非 active，二次色）+ 异常点
    icon(p, "Settings2", 19.0, 940.0, 15.0, c::TEXT_SECONDARY);
    text(
        p,
        44.0,
        baseline(938.5, 18.0, 12.0),
        SIDEBAR_BOTTOM[1],
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );
    p.circle_filled(Pos2::new(200.8, 947.6), 3.5, c::WARNING);
}

/// 左：舞台（状态胶囊 + 语音 dock）。
fn draw_stage(p: &egui::Painter) {
    p.rect_filled(
        rect_px(240.0, 60.0, 1148.0, 984.0),
        egui::CornerRadius::same(16),
        c::PREVIEW_BG,
    );

    // 状态胶囊：top/left 16px；padding 6px 12px；12px；圆点 7×7。
    let pill = rect_px(256.0, 76.0, 355.0, 106.0);
    p.rect_filled(pill, egui::CornerRadius::same(15), c::CAPTION_BG);
    p.circle_filled(Pos2::new(271.6, 90.8), 3.5, c::TEXT_FAINT);
    text(
        p,
        283.0,
        baseline(82.0, 18.0, 12.0),
        T_STATUS,
        12.0,
        Weight::Regular,
        Color32::WHITE,
    );

    // 语音 dock：bottom 20px 水平居中；padding 8px；radius 999px；gap 10px。
    p.rect_filled(
        rect_px(560.9, 904.0, 827.1, 964.0),
        egui::CornerRadius::same(30),
        c::CAPTION_BG,
    );
    // 麦克按钮（primary 态）
    p.rect_filled(
        rect_px(568.9, 912.0, 724.5, 956.0),
        egui::CornerRadius::same(22),
        c::PRIMARY_BG,
    );
    icon(p, "Mic", 592.7, 926.8, 16.0, c::PRIMARY_TEXT);
    text(
        p,
        617.5,
        baseline(923.5, 21.0, 14.0),
        T_MIC,
        14.0,
        Weight::Medium,
        c::PRIMARY_TEXT,
    );
    // 打断（disabled 空闲态）
    let stop = rect_px(734.5, 912.0, 819.1, 956.0);
    p.rect_filled(stop, egui::CornerRadius::same(22), c::STOP_BG);
    p.rect_stroke(
        stop,
        egui::CornerRadius::same(22),
        Stroke::new(0.8, c::STOP_LINE),
        egui::StrokeKind::Inside,
    );
    icon(p, "Square", 754.4, 927.0, 12.0, c::STOP_TEXT);
    text(
        p,
        772.0,
        baseline(923.5, 21.0, 14.0),
        T_STOP,
        14.0,
        Weight::Medium,
        c::STOP_TEXT,
    );
}

/// 右：对话面板（头部 / 配置横条 / 消息流 / 合成器）。
fn draw_chat(p: &egui::Painter) {
    let panel = rect_px(1164.0, 60.0, 1584.0, 984.0);
    p.rect_filled(panel, egui::CornerRadius::same(16), c::PANEL);
    p.rect_stroke(
        panel,
        egui::CornerRadius::same(16),
        Stroke::new(0.8, c::LINE),
        egui::StrokeKind::Inside,
    );

    draw_chat_header(p);
    draw_setup_bar(p);
    draw_messages(p);
    draw_composer(p);
}

/// 对话面板头部：角色名/下拉、在线点、权限胶囊、设置、清空。
fn draw_chat_header(p: &egui::Painter) {
    // 角色名 h2 15px/650（行高 18）+ 下拉箭头
    text(
        p,
        1180.8,
        baseline(81.8, 18.0, 15.0),
        T_WHO,
        15.0,
        Weight::Title,
        c::TEXT,
    );
    icon(p, "ChevronDown", 1231.2, 82.8, 16.0, c::TEXT_MUTED);

    // 在线点 + 本地运行
    p.circle_filled(Pos2::new(1184.4, 118.0), 3.5, c::GENERATION_SUCCESS);
    text(
        p,
        1193.8,
        baseline(108.8, 18.0, 12.0),
        T_PRESENCE,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // 权限胶囊：28px 高、radius 999、12px、gap 4；边框 --line-strong。
    let pill = rect_px(1404.6, 86.8, 1495.2, 114.8);
    p.rect_stroke(
        pill,
        egui::CornerRadius::same(14),
        Stroke::new(0.8, c::LINE_STRONG),
        egui::StrokeKind::Inside,
    );
    icon(p, "MessageCircle", 1414.9, 93.8, 14.0, c::TEXT_MUTED);
    text(
        p,
        1432.9,
        baseline(91.8, 18.0, 12.0),
        T_PERMISSION,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    icon(p, "ChevronDown", 1472.9, 95.6, 12.0, c::TEXT_MUTED);

    // 设置按钮（28×28，图标 16，亮色）
    icon(p, "Settings2", 1511.2, 92.8, 16.0, c::TEXT);
    // 清空按钮（28×28，图标 16，弱化色）
    icon(p, "Trash2", 1550.0, 92.8, 16.0, c::TEXT_MUTED);

    // 头部分隔线
    hair_h(p, 1164.8, 1583.2, 140.8, c::LINE);
}

/// 缺模型横条（sticky top）：高 48.8，--accent-wash 底，--accent-line 下边。
fn draw_setup_bar(p: &egui::Painter) {
    p.rect_filled(rect_px(1164.8, 141.6, 1583.2, 190.4), 0.0, c::ACCENT_WASH);
    text(
        p,
        1178.8,
        baseline(156.6, 16.8, 12.0),
        T_SETUP,
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    text(
        p,
        1364.8,
        baseline(156.6, 16.8, 12.0),
        T_DOWNLOAD,
        12.0,
        Weight::Regular,
        c::ACCENT_TEXT,
    );
    text(
        p,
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
fn draw_messages(p: &egui::Painter) {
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
fn time_sep(p: &egui::Painter, x: f32, top: f32, s: &str) {
    // 参考图实测：11px 时间行字形底沿比 Blink 公式低 1 物理像素（216.4 行盒）。
    text(
        p,
        x,
        baseline(top, 16.5, 11.0) + 0.8,
        s,
        11.0,
        Weight::Regular,
        c::TEXT_FAINT,
    );
}

/// 气泡：r=12；助手 `--field`，用户 `--primary-bg`。
fn bubble(p: &egui::Painter, x: f32, y: f32, w: f32, h: f32, user: bool) {
    let fill = if user { c::PRIMARY_BG } else { c::FIELD };
    p.rect_filled(
        rect_px(x, y, x + w, y + h),
        egui::CornerRadius::same(12),
        fill,
    );
}

/// 气泡文本（padding-top 9 / 行高 23.1 / 14px）。
fn bubble_text(p: &egui::Painter, x: f32, bubble_top: f32, line_no: usize, s: &str, user: bool) {
    text(
        p,
        x,
        baseline(bubble_top + 9.0 + 23.1 * line_no as f32, 23.1, 14.0),
        s,
        14.0,
        Weight::Regular,
        if user { c::PRIMARY_TEXT } else { c::TEXT },
    );
}

/// 助手头像 32×32：圆形裁剪的深色底 + 人物剪影（参考图实测圆心/半径）。
fn avatar(p: &egui::Painter, x: f32, y: f32) {
    let center = Pos2::new(x + 16.0, y + 16.0);
    p.circle_filled(center, 16.0, c::ACCENT_WASH);

    // 人物剪影：与头像圆求交的镜片形。参考图 alpha=0.5 边界拟合得 head 圆半径 22.8px、
    // 圆心在头像中心下方 12.35px；绘制时再 +0.4px 光栅相位补偿（实测边界最优）。
    let head = Pos2::new(x + 16.35, y + 28.75);
    let ra = 16.0f32; // 头像圆（background-clip: border-box）
    let rh = 22.8f32;
    let d = head.y - center.y;
    let yi = (ra * ra - rh * rh + d * d) / (2.0 * d);
    let xi = (ra * ra - yi * yi).max(0.0).sqrt();
    let a_head_r = (-(d - yi)).atan2(xi); // 交点相对 head 圆心（右上）
    let a_head_l = (-(d - yi)).atan2(-xi); // 左上
    let a_av_l = yi.atan2(-xi) + std::f32::consts::TAU; // 左交点（头像圆心，换算到 2π 侧）
    let a_av_r = yi.atan2(xi); // 右交点

    let mut pts: Vec<Pos2> = Vec::new();
    let steps = 24;
    for k in 0..=steps {
        let t = k as f32 / steps as f32;
        let a = a_head_r + (a_head_l - a_head_r) * t;
        pts.push(Pos2::new(head.x + rh * a.cos(), head.y + rh * a.sin()));
    }
    for k in 1..=steps {
        let t = k as f32 / steps as f32;
        let a = a_av_l + (a_av_r - a_av_l) * t;
        pts.push(Pos2::new(center.x + ra * a.cos(), center.y + ra * a.sin()));
    }
    p.add(egui::Shape::convex_polygon(
        pts,
        c::AVATAR_FIGURE,
        Stroke::NONE,
    ));

    // 头像边框 1px --line（border-box 内侧）。
    p.circle_stroke(center, 15.6, Stroke::new(0.8, c::LINE));
}

/// 合成器：输入框 + 语音圆钮 + 发送圆钮 + 底部小字。
fn draw_composer(p: &egui::Painter) {
    let box_rect = rect_px(1176.8, 898.1, 1571.2, 948.7);
    p.rect_filled(box_rect, egui::CornerRadius::same(16), c::CANVAS);
    p.rect_stroke(
        box_rect,
        egui::CornerRadius::same(16),
        Stroke::new(0.8, c::LINE_STRONG),
        egui::StrokeKind::Inside,
    );

    // textarea placeholder（14px，padding 8px 0，行高 21；x 按参考图光栅相位微调 -0.6px）
    text(
        p,
        1191.0,
        baseline(912.9, 21.0, 14.0),
        T_PLACEHOLDER,
        14.0,
        Weight::Regular,
        c::PLACEHOLDER,
    );

    // 语音圆钮 36×36（透明底，图标 16）
    icon(p, "Mic", 1498.4, 915.9, 16.0, c::TEXT_MUTED);

    // 发送圆钮 36×36（primary @38% 合成），箭头
    p.circle_filled(Pos2::new(1546.8, 923.6), 18.0, c::SEND_BG);
    icon(p, "ArrowUp", 1538.4, 915.9, 16.0, c::SEND_ICON);

    // 底部小字 11px --text-faint（padding-left 6；参考图实测比公式低 1 物理像素）
    text(
        p,
        1182.8,
        baseline(954.7, 16.5, 11.0) + 0.8,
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
        for name in [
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
        ] {
            let paths = obj.get(name).unwrap_or_else(|| panic!("缺少图标 {name}"));
            assert!(
                !paths.as_array().map(|a| a.is_empty()).unwrap_or(true),
                "图标 {name} 没有路径"
            );
        }
    }

    #[test]
    fn baseline_matches_chat_line_boxes() {
        // 参考图实测：消息体字形顶沿 264.8（14px / 23.1 行高），时间分隔底沿 229.6。
        assert!((baseline(259.9, 23.1, 14.0) - 276.8).abs() < 0.01);
        assert!((baseline(216.4, 16.5, 11.0) - 229.6).abs() < 0.01);
    }

    #[test]
    fn render_smoke_headless() {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| render(ui));
        });
        out.textures_delta.clear(); // 无渲染后端，显式丢弃字体/图片纹素增量
    }
}
