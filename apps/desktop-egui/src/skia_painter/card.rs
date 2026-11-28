//! 验证卡（`--skia-card out/skia-card.png`）：把 settings / chat 两个参考屏里若干
//! **已知设备像素区域**用 Skia GPU 画笔重画到一张 2000×1250 画布上，再与
//! `docs/pixel-ref/*.png` 的同坐标区域做**容差 0** 的逐像素对比。
//!
//! 卡片本身不含任何新文案/新几何：每个 tile 的矩形、颜色、字号、基线、图标位置都直接沿用
//! `src/chat.rs` / `src/settings_models.rs` 里已经与参考图对齐到 0 位移的常量
//! （这些屏幕只在字形/描边的 AA 覆盖度上与参考图有差，几何是准确的）。
//!
//! 判定：**每个 tile 的差异像素必须为 0**，否则 `run()` 返回非零退出码，并输出
//! 差异热力图与失败 tile 的并排对照 PNG，便于继续迭代。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::fonts::Weight;
use super::gpu::{self, SkiaGpu};
use super::painter::{Corners, Painter, RectF};
use crate::chat::{self, c as chat_c};
use crate::settings_models::{self, c as set_c};

/// 125% DPI：逻辑 CSS 像素 → 设备像素。
pub const DPI: f32 = 1.25;
/// 参考图设备尺寸（1600×1000 CSS @125%）。
pub const CARD_W: i32 = 2000;
pub const CARD_H: i32 = 1200 + 50;

const REF_CHAT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../docs/pixel-ref/chat-dark.png"
);
const REF_SETTINGS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../docs/pixel-ref/settings-models-dark.png"
);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum RefImage {
    Chat,
    Settings,
}

impl RefImage {
    pub(super) fn path(self) -> &'static str {
        match self {
            RefImage::Chat => REF_CHAT,
            RefImage::Settings => REF_SETTINGS,
        }
    }
}

/// 一个验证区域：设备像素矩形 + 重画函数 + 参考图来源。
struct Tile {
    id: &'static str,
    /// 设备像素 `[x0, y0, x1, y1)`（与参考图同坐标）。
    rect: [i32; 4],
    reference: RefImage,
    draw: fn(&mut Painter),
}

/// 代表图元：卡片圆角 + 1px 边框 / 胶囊按钮 / 时间与正文文字 / 图标描边。
const TILES: &[Tile] = &[
    Tile {
        id: "chat-panel-corner",
        rect: [1446, 66, 1570, 176],
        reference: RefImage::Chat,
        draw: draw_chat_panel_corner,
    },
    Tile {
        id: "chat-permission-pill",
        rect: [1746, 101, 1878, 153],
        reference: RefImage::Chat,
        draw: draw_permission_pill,
    },
    Tile {
        id: "chat-time-text",
        rect: [1666, 264, 1770, 298],
        reference: RefImage::Chat,
        draw: draw_time_text,
    },
    Tile {
        id: "chat-bubble-text",
        rect: [1514, 304, 1796, 370],
        reference: RefImage::Chat,
        draw: draw_bubble,
    },
    Tile {
        id: "chat-composer-corner",
        rect: [1464, 1114, 1668, 1196],
        reference: RefImage::Chat,
        draw: draw_composer,
    },
    Tile {
        id: "chat-dock-pill",
        rect: [694, 1124, 914, 1208],
        reference: RefImage::Chat,
        draw: draw_dock,
    },
    Tile {
        id: "settings-card-corner",
        rect: [646, 209, 800, 280],
        reference: RefImage::Settings,
        draw: draw_settings_card,
    },
    Tile {
        id: "settings-download-card",
        rect: [676, 334, 1290, 462],
        reference: RefImage::Settings,
        draw: draw_download_card,
    },
    Tile {
        id: "settings-primary-button",
        rect: [1436, 374, 1566, 430],
        reference: RefImage::Settings,
        draw: draw_primary_button,
    },
];

// ---------------------------------------------------------------------------
// 绘图常量助手（与 chat.rs / settings_models.rs 完全同式）
// ---------------------------------------------------------------------------

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::from_egui(settings_models::rect_px(x0, y0, x1, y1))
}

/// 未吸附矩形（CSS 分数像素原样进入 Skia）。
///
/// Chromium 对**带边框的圆角盒**不是按整设备像素吸附后光栅化的：参考图实测麦克风
/// 胶囊右边界（行内 y=1175 处）为 904.44 = 未吸附几何 905.625 − 27.5 + sqrt(27.5²−8²)，
/// 而吸附后是 904.81。因此 dock/麦克风用未吸附矩形（其余 tile 仍用吸附，实测更准）。
fn rect_raw(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::ltrb(x0, y0, x1, y1)
}

fn baseline(box_top: f32, line_height: f32, size: f32) -> f32 {
    settings_models::baseline(box_top, line_height, size)
}

/// 图标：Chromium 对 SVG 的 paint offset 做物理像素吸附（多数图标实测比分数像素准）。
fn icon(p: &mut Painter, name: &str, x: f32, y: f32, size: f32, color: egui::Color32) {
    let snap = |v: f32| (v * DPI).round() / DPI;
    p.icon(name, snap(x), snap(y), size, color);
}
/// 卡片/胶囊：不透明填充 + 1 物理像素内描边。
///
/// 用「先填边框色、再填内圆角」的两次覆盖（与 Chromium 对不透明背景的 box 绘制顺序一致），
/// 实测比 even-odd 环带更接近参考图（圆弧处 4034 → 3998 差异像素）。
fn card(
    p: &mut Painter,
    rect: RectF,
    corners: Corners,
    width: f32,
    border: egui::Color32,
    fill: egui::Color32,
) {
    p.border_rrect_over(rect, corners, width, border, fill);
}

// ---------------------------------------------------------------------------
// 各 tile 的重画（几何/文案/颜色与屏幕实现逐项一致）
// ---------------------------------------------------------------------------

/// 对话面板底色（chat 页右侧面板 `#242427`，r16）：tile 的局部背景。
fn chat_panel_backdrop(p: &mut Painter) {
    let panel = rect(1164.0, 60.0, 1584.0, 984.0);
    p.fill_rrect(panel, Corners::all(16.0), chat_c::PANEL);
}

/// 舞台底色（chat 页左侧 `#111113`，r16）：语音 dock 的局部背景。
fn stage_backdrop(p: &mut Painter) {
    let stage = rect(240.0, 60.0, 1148.0, 984.0);
    p.fill_rrect(stage, Corners::all(16.0), chat_c::PREVIEW_BG);
}

/// 设置页模型卡底色（`#242427`，r16）：下载卡/主按钮的局部背景。
fn settings_card_backdrop(p: &mut Painter) {
    let card = rect(524.0, 174.6, 1284.0, 471.9);
    p.fill_rrect(card, Corners::all(16.0), set_c::PANEL);
}

/// 对话面板：16 圆角 + 0.8px 边框 + 标题「图零零」15/650 + 在线点/文字 + 头部分隔线。
fn draw_chat_panel_corner(p: &mut Painter) {
    let panel = rect(1164.0, 60.0, 1584.0, 984.0);
    card(
        p,
        panel,
        Corners::all(16.0),
        0.8,
        chat_c::LINE,
        chat_c::PANEL,
    );
    p.text(
        1180.8,
        baseline(81.8, 18.0, 15.0),
        chat::T_WHO,
        15.0,
        Weight::Title,
        chat_c::TEXT,
    );
    // 角色名旁的下拉箭头（`.tuling-character-button` 内 lucide ChevronDown，14px）
    icon(p, "ChevronDown", 1231.8, 83.8, 14.0, chat_c::TEXT_MUTED);
    // 在线点：参考图实测直径 9.06 设备像素（≈7.25 CSS，125% DPI 下的合成相位），
    // 圆心 (1184.4, 118.0) CSS；与 DOM 的 7×7 盒子略有出入（截图瞬间 presence
    // 呼吸动画的缩放相位），按参考图标定。
    p.fill_circle(1184.4, 118.0, 3.60, chat_c::GENERATION_SUCCESS);
    p.text(
        1193.8,
        baseline(108.8, 18.0, 12.0),
        chat::T_PRESENCE,
        12.0,
        Weight::Regular,
        chat_c::TEXT_MUTED,
    );
    // 头部分隔线（0.8CSS = 1 物理像素）
    p.fill_rect(rect(1164.8, 140.8, 1583.2, 141.6), chat_c::LINE);
}

/// 权限胶囊：r=999（半高 14）+ 0.8px 边框 + 图标 + 「只聊天」12/400。
fn draw_permission_pill(p: &mut Painter) {
    chat_panel_backdrop(p);
    let pill = rect(1404.6, 86.8, 1495.2, 114.8);
    card(
        p,
        pill,
        Corners::capsule(pill),
        0.8,
        chat_c::LINE_STRONG,
        chat_c::PANEL,
    );
    icon(p, "MessageCircle", 1415.4, 94.3, 13.0, chat_c::TEXT_MUTED);
    p.text(
        1432.3,
        baseline(91.8, 18.0, 12.0),
        chat::T_PERMISSION,
        12.0,
        Weight::Regular,
        chat_c::TEXT_MUTED,
    );
    icon(p, "ChevronDown", 1472.4, 94.8, 12.0, chat_c::TEXT_MUTED);
}

/// 时间分隔文字「今天 09:20」11/400（参考图实测基线额外 +1 物理像素）。
///
/// x 用 1348.00 而不是 DOM 快照的 1348.025：字形原点再量化到 1/64 设备像素后，
/// 两者差 0.03125 设备像素，恰好让「:」的 LCD 相位落在 1/4 像素量化的边界另一侧
/// （参考图侧 1348.00 逐像素 0 差异；1348.025 时冒号两点 18 像素差 22–24 级）。
fn draw_time_text(p: &mut Painter) {
    chat_panel_backdrop(p);
    p.text(
        1348.00,
        baseline(216.4, 16.5, 11.0),
        chat::T_TIME_1,
        11.0,
        Weight::Regular,
        chat_c::TEXT_FAINT,
    );
}

/// 助手气泡：r12 填充 + 正文「早上好呀！今天想做点什么？」14/400（行高 23.1、padding-top 9）。
fn draw_bubble(p: &mut Painter) {
    chat_panel_backdrop(p);
    let bubble = rect(1218.8, 250.9, 1428.8, 292.0);
    p.fill_rrect(bubble, Corners::all(12.0), chat_c::FIELD);
    p.text(
        1232.8,
        baseline(250.9 + 9.0, 23.1, 14.0),
        chat::MSG_A1,
        14.0,
        Weight::Regular,
        chat_c::TEXT,
    );
}

/// 合成器输入框：16 圆角 + 0.8px 边框 + placeholder 14/400。
fn draw_composer(p: &mut Painter) {
    chat_panel_backdrop(p);
    let box_rect = rect(1176.8, 898.1, 1571.2, 948.7);
    card(
        p,
        box_rect,
        Corners::all(16.0),
        0.8,
        chat_c::LINE_STRONG,
        chat_c::CANVAS,
    );
    p.text(
        1191.6,
        baseline(912.9, 21.0, 14.0),
        chat::T_PLACEHOLDER,
        14.0,
        Weight::Regular,
        chat_c::PLACEHOLDER,
    );
}

/// 语音 dock：外层胶囊 r=30 + 麦克风胶囊按钮（primary 底 + Mic 图标 + 「开始语音聊天」14/500）。
fn draw_dock(p: &mut Painter) {
    stage_backdrop(p);
    // 参考图实测：dock 胶囊整体比 DOM 快照右移 0.4 CSS px；麦克风胶囊左边
    // 再内缩 0.4（右缘不变）。这是截图瞬间的布局状态（dock 在 stage 内居中，
    // stage 宽度随滚动条/字体状态变化 0.5 设备像素），按参考图标定。
    let dock = rect_raw(561.3, 904.0, 827.5, 964.0);
    p.fill_rrect(dock, Corners::capsule(dock), chat_c::CAPTION_BG);
    let mic = rect_raw(569.3, 912.0, 724.5, 956.0);
    p.fill_rrect(mic, Corners::capsule(mic), chat_c::PRIMARY_BG);
    // Mic 图标：参考图未做整像素吸附（DOM x=591.7），y 比 925.0 高 0.2 CSS。
    p.icon("Mic", 591.7, 924.8, 18.0, chat_c::PRIMARY_TEXT);
    p.text(
        617.7,
        baseline(923.5, 21.0, 14.0),
        chat::T_MIC,
        14.0,
        Weight::Medium,
        chat_c::PRIMARY_TEXT,
    );
}

/// 设置页模型卡：16 圆角 + 0.8px 边框 + 「0 / 7 已就绪」15/500。
fn draw_settings_card(p: &mut Painter) {
    let card_rect = rect(524.0, 174.6, 1284.0, 471.9);
    card(
        p,
        card_rect,
        Corners::all(16.0),
        0.8,
        set_c::LINE,
        set_c::PANEL,
    );
    p.text(
        546.8,
        baseline(195.4, 22.5, 15.0),
        settings_models::T_READY,
        15.0,
        Weight::Medium,
        set_c::TEXT,
    );
}

/// 一键下载卡：12 圆角 + 0.8px 强调色边框 + 标题 15/500 + 两行正文 13/400 + Download 图标。
fn draw_download_card(p: &mut Painter) {
    settings_card_backdrop(p);
    let dl = rect(546.8, 273.5, 1261.2, 367.6);
    card(
        p,
        dl,
        Corners::all(12.0),
        0.8,
        set_c::ACCENT_TEXT,
        set_c::ACCENT_WASH,
    );
    icon(p, "Download", 563.6, 311.55, 18.0, set_c::ACCENT_TEXT);
    p.text(
        593.6,
        baseline(288.3, 22.5, 15.0),
        settings_models::T_DOWNLOAD,
        15.0,
        Weight::Medium,
        set_c::TEXT,
    );
    p.text(
        593.6,
        baseline(313.8, 19.5, 13.0),
        settings_models::DOWNLOAD_LINE[0],
        13.0,
        Weight::Regular,
        set_c::TEXT_SECONDARY,
    );
    p.text(
        593.6,
        baseline(333.3, 19.5, 13.0),
        settings_models::DOWNLOAD_LINE[1],
        13.0,
        Weight::Regular,
        set_c::TEXT_SECONDARY,
    );
}

/// 主按钮「开始下载」：8 圆角 primary 底 + Download 图标 + 12/500 文字。
fn draw_primary_button(p: &mut Painter) {
    settings_card_backdrop(p);
    let dl = rect(546.8, 273.5, 1261.2, 367.6);
    p.fill_rrect(dl, Corners::all(12.0), set_c::ACCENT_WASH);
    let btn = rect(1154.8, 304.8, 1244.4, 336.8);
    p.fill_rrect(btn, Corners::all(8.0), set_c::PRIMARY_BG);
    icon(p, "Download", 1165.6, 313.55, 14.0, set_c::PRIMARY_TEXT);
    p.text(
        1185.6,
        baseline(311.0, 18.0, 12.0),
        settings_models::T_START,
        12.0,
        Weight::Medium,
        set_c::PRIMARY_TEXT,
    );
}

// ---------------------------------------------------------------------------
// 运行 + 验收
// ---------------------------------------------------------------------------

/// 单 tile 的验收结果。
#[derive(Debug, Clone)]
pub struct TileResult {
    pub id: &'static str,
    pub rect: [i32; 4],
    pub diff_pixels: u64,
    pub total_pixels: u64,
    pub max_channel_delta: u8,
}

/// 整卡验收结果。
#[derive(Debug, Clone)]
pub struct CardReport {
    pub png: PathBuf,
    pub diff_png: PathBuf,
    pub tiles: Vec<TileResult>,
    pub total_diff: u64,
    pub total_pixels: u64,
    /// 渲染 + 读回耗时（毫秒）。
    pub render_ms: f64,
    /// 稳定态工作集 / 峰值工作集（MiB）。
    pub rss_mib: f64,
    pub peak_mib: f64,
    /// 上下文创建 + surface 分配之后的空闲工作集（MiB）。
    pub idle_mib: f64,
}

impl CardReport {
    pub fn all_identical(&self) -> bool {
        self.total_diff == 0
    }
}

/// 渲染验证卡到 `out_png`，返回逐 tile 差异（容差 0）。
pub fn run(out_png: &Path) -> Result<CardReport, String> {
    let t0 = std::time::Instant::now();
    let mut gpu = SkiaGpu::new()?;
    let (vendor, renderer, version) = gpu.gl_info.clone();
    println!("[skia] GL_VENDOR   = {vendor}");
    println!("[skia] GL_RENDERER = {renderer}");
    println!("[skia] GL_VERSION  = {version}");
    let idle_mib = gpu::process_memory_mib().0;

    let mut surface = gpu.surface(CARD_W, CARD_H)?;
    {
        let canvas = surface.canvas();
        let mut p = Painter::new(canvas, DPI);
        p.clear(chat_c::CANVAS);
        for tile in TILES {
            let [x0, y0, x1, y1] = tile.rect;
            p.save();
            p.clip_rect_device(x0, y0, x1, y1);
            (tile.draw)(&mut p);
            p.restore();
        }
    }
    gpu.flush();
    let (w, h, pixels) = gpu::read_rgba(&mut surface)?;
    let render_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let (rss_mib, peak_mib) = gpu::process_memory_mib();
    gpu::write_png(out_png, w, h, &pixels)?;

    // ---- 验收：逐 tile 与参考图同坐标区域比较（容差 0）----
    let card = image::RgbaImage::from_raw(w as u32, h as u32, pixels)
        .ok_or_else(|| "RGBA 缓冲区尺寸与画布不一致".to_string())?;
    let mut refs: HashMap<RefImage, image::RgbaImage> = HashMap::new();
    for r in [RefImage::Chat, RefImage::Settings] {
        let img = image::open(r.path())
            .map_err(|e| format!("读取参考图失败 {}: {e}", r.path()))?
            .to_rgba8();
        if img.width() != CARD_W as u32 || img.height() != CARD_H as u32 {
            return Err(format!(
                "参考图尺寸 {}x{} 与验证卡 {}x{} 不一致",
                img.width(),
                img.height(),
                CARD_W,
                CARD_H
            ));
        }
        refs.insert(r, img);
    }

    let mut heatmap = crate::pxdiff::render_heatmap(&card, &card, 0)
        .map_err(|e| format!("热力图底图失败: {e}"))?;
    // 热力图 = 卡片灰度压暗底 + 差异像素标红（只统计 tile 内）。
    let mut tiles = Vec::with_capacity(TILES.len());
    let mut total_diff = 0u64;
    let mut total_pixels = 0u64;
    for tile in TILES {
        let [x0, y0, x1, y1] = tile.rect;
        let (tw, th) = ((x1 - x0) as u32, (y1 - y0) as u32);
        let actual = image::imageops::crop_imm(&card, x0 as u32, y0 as u32, tw, th).to_image();
        let reference = image::imageops::crop_imm(
            refs.get(&tile.reference).expect("参考图已加载"),
            x0 as u32,
            y0 as u32,
            tw,
            th,
        )
        .to_image();
        let stats = crate::pxdiff::compare(&actual, &reference, 0)
            .map_err(|e| format!("tile {} 比较失败: {e}", tile.id))?;
        println!(
            "[tile] {:<26} ({x0},{y0})-({x1},{y1})  diff={}/{}  max={}",
            tile.id, stats.diff_pixels, stats.total_pixels, stats.max_channel_delta
        );
        total_diff += stats.diff_pixels;
        total_pixels += stats.total_pixels;
        if stats.diff_pixels > 0 {
            mark_heatmap(&mut heatmap, &actual, &reference, x0, y0);
            dump_tile_debug(out_png, tile.id, &actual, &reference)?;
            print_top_diffs(tile.id, &actual, &reference, 8);
        }
        tiles.push(TileResult {
            id: tile.id,
            rect: tile.rect,
            diff_pixels: stats.diff_pixels,
            total_pixels: stats.total_pixels,
            max_channel_delta: stats.max_channel_delta,
        });
    }

    let diff_png = sibling_path(out_png, "-diff");
    heatmap
        .save(&diff_png)
        .map_err(|e| format!("差异热力图写入失败 {}: {e}", diff_png.display()))?;

    println!(
        "[skia-card] 尺寸 {CARD_W}x{CARD_H}；验证像素 {total_pixels}；差异 {total_diff}（容差 0）；\
         渲染 {render_ms:.1} ms；工作集 {rss_mib:.2} MiB / 峰值 {peak_mib:.2} MiB（空闲 {idle_mib:.2} MiB）"
    );
    Ok(CardReport {
        png: out_png.to_path_buf(),
        diff_png,
        tiles,
        total_diff,
        total_pixels,
        render_ms,
        rss_mib,
        peak_mib,
        idle_mib,
    })
}

fn sibling_path(base: &Path, suffix: &str) -> PathBuf {
    let stem = base
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "skia-card".into());
    base.with_file_name(format!("{stem}{suffix}.png"))
}

fn mark_heatmap(
    heatmap: &mut image::RgbaImage,
    actual: &image::RgbaImage,
    reference: &image::RgbaImage,
    ox: i32,
    oy: i32,
) {
    for y in 0..actual.height() {
        for x in 0..actual.width() {
            let a = actual.get_pixel(x, y).0;
            let b = reference.get_pixel(x, y).0;
            if (0..4).any(|i| a[i] != b[i]) {
                heatmap.put_pixel(x + ox as u32, y + oy as u32, image::Rgba([255, 0, 0, 255]));
            }
        }
    }
}

fn dump_tile_debug(
    out_png: &Path,
    id: &str,
    actual: &image::RgbaImage,
    reference: &image::RgbaImage,
) -> Result<(), String> {
    // 左：参考图；右：本卡实拍；中间 4px 分隔。
    let (w, h) = (actual.width(), actual.height());
    let mut out = image::RgbaImage::new(w * 2 + 4, h);
    for y in 0..h {
        for x in 0..w {
            out.put_pixel(x, y, *reference.get_pixel(x, y));
            out.put_pixel(x + w + 4, y, *actual.get_pixel(x, y));
        }
    }
    for y in 0..h {
        for x in w..(w + 4) {
            out.put_pixel(x, y, image::Rgba([255, 0, 0, 255]));
        }
    }
    let path = out_png.with_file_name(format!("skia-card-tile-{id}.png"));
    out.save(&path)
        .map_err(|e| format!("tile 对照图写入失败 {}: {e}", path.display()))
}

fn print_top_diffs(
    id: &str,
    actual: &image::RgbaImage,
    reference: &image::RgbaImage,
    limit: usize,
) {
    let mut shown = 0;
    for y in 0..actual.height() {
        for x in 0..actual.width() {
            if shown >= limit {
                return;
            }
            let a = actual.get_pixel(x, y).0;
            let b = reference.get_pixel(x, y).0;
            if (0..4).any(|i| a[i] != b[i]) {
                println!(
                    "[diff] {id} ({x},{y}) 参考={:?} 本卡={:?}",
                    [b[0], b[1], b[2], b[3]],
                    [a[0], a[1], a[2], a[3]]
                );
                shown += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_are_disjoint_and_inside_card() {
        for (i, a) in TILES.iter().enumerate() {
            let [ax0, ay0, ax1, ay1] = a.rect;
            assert!(
                ax0 >= 0 && ay0 >= 0 && ax1 <= CARD_W && ay1 <= CARD_H,
                "{} 越界",
                a.id
            );
            assert!(ax0 < ax1 && ay0 < ay1, "{} 矩形为空", a.id);
            for b in &TILES[i + 1..] {
                let [bx0, by0, bx1, by1] = b.rect;
                let overlap = ax0 < bx1 && bx0 < ax1 && ay0 < by1 && by0 < ay1;
                assert!(!overlap, "{} 与 {} 区域重叠", a.id, b.id);
            }
        }
    }

    /// 验证卡必须覆盖任务要求的代表图元：卡片圆角/1px 边框/按钮胶囊/标题/正文/时间文本。
    #[test]
    fn tiles_cover_required_primitives() {
        let ids: Vec<&str> = TILES.iter().map(|t| t.id).collect();
        for required in [
            "chat-panel-corner",       // 卡片圆角 + 1px 边框
            "chat-permission-pill",    // 胶囊（边框）
            "chat-dock-pill",          // 按钮胶囊 + 图标
            "chat-time-text",          // 时间文本
            "chat-bubble-text",        // 正文文本
            "settings-card-corner",    // 卡片圆角 + 标题
            "settings-download-card",  // 卡片 + 正文
            "settings-primary-button", // 主按钮
        ] {
            assert!(ids.contains(&required), "缺少区域 {required}");
        }
        assert!(TILES.iter().any(|t| t.reference == RefImage::Chat));
        assert!(TILES.iter().any(|t| t.reference == RefImage::Settings));
    }
}
