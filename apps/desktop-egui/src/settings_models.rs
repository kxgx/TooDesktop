//! 「设置 → 模型」屏幕的像素级复刻（`SettingsPage section='models'` + `ModelGuide`）。
//!
//! 规范来源：`docs/ui-spec.md` §3.2（★最高优先）与 `docs/theme.json`（取 Studio v6 后最终值，
//! 见风险点 R1）；几何/文案逐项对照 Electron 原版实测
//! （`apps/desktop-egui/out/reference-geometry.json`，参考图 `docs/pixel-ref/settings-models-dark.png`）。
//!
//! 坐标系：**1 egui 点 = 1 CSS 像素**（窗口 1600×1000 点，125% DPI 下 1 点 = 1.25 物理像素）。
//! 所有矩形边缘吸附到物理像素网格（对齐 Chromium 的像素吸附），文字基线按 Blink 行盒公式
//! `baseline = top + (line_height - 1.2em)/2 + ascent`（ascent = 1em，hhea 度量）放置并吸附整物理像素。
//!
//! 字重（R10/R15 相关）：egui/ab_glyph 不插值可变字体，`assets/fonts/` 由
//! `tools/build-fonts.py` 把 TooDesktopSans.woff2 按 400/500/600/650 实例化；
//! 图标为 lucide（`tools/extract-icons.mjs` 抽出的 SVG 路径，stroke-width 1.65，圆头圆角）。

use std::collections::HashMap;
use std::sync::OnceLock;

use egui::{Align2, Color32, FontFamily, FontId, Pos2, Rect, Stroke, TextFormat, Vec2};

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
    /// `--text-secondary`
    pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xc4, 0xc4, 0xce);
    /// `--text-muted`
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(0xa1, 0xa1, 0xad);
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
    /// `--focus`（= --blue-text）
    pub const FOCUS: Color32 = Color32::from_rgb(0x7e, 0xce, 0xf4);
    /// `--warning`
    pub const WARNING: Color32 = Color32::from_rgb(0xf3, 0xd1, 0x5a);
}

// ---------------------------------------------------------------------------
// 几何常量（CSS 像素；来源 reference-geometry.json + 规范 §3.2）
// ---------------------------------------------------------------------------

/// 125% DPI：1 CSS 像素 = 1.25 物理像素。
const PHYS: f32 = 1.25;

/// 边框宽度（构建产物实测 0.8 CSS px = 1 物理像素）。
const HAIR: f32 = 0.8;

// ---------------------------------------------------------------------------
// 文案（逐字来自 docs/ui-spec.md §3.2/§3.0；测试保证逐字一致）
// ---------------------------------------------------------------------------

/// 顶栏字标。
pub const T_WORDMARK: &str = "TooDesktop";
/// 面包屑（pageTitles.settings）。
pub const T_BREADCRUMB: &str = "设置";

/// 侧栏导航项（label）。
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

/// 导航 h1。
pub const T_H1: &str = "设置";
/// 内容 h2。
pub const T_H2: &str = "模型";
/// 页头说明（原样两行，换行位置与原版排版一致；拼接后逐字等于 ui-spec 文案）。
pub const HEADER_P: &[&str] = &[
    "本地运行所需的模型。导入模型包可一次完成配置，也可按清单逐项下载。模型包：语音（约 6.5 GB）、对话与语音（约 27 GB）、本",
    "地视频生成 H3、全部模型；后两者仅适用于 x64 + NVIDIA。",
];

/// ModelGuide 头：`{n} / {m} 已就绪`（本机 7 项、0 项就绪）。
pub const T_READY: &str = "0 / 7 已就绪";
/// 硬件行：`本机：{gpu} · {vram} GB 显存` + ` · {ram} GB 内存`（实测数据）。
pub const T_HW: &str = "本机：NVIDIA GeForce RTX 4070 Ti SUPER · 15.7 GB 显存 · 59.8 GB 内存";
/// 头部按钮。
pub const T_OPEN_FOLDER: &str = "打开模型文件夹";
pub const T_RECHECK: &str = "重新检测";

/// 一键下载卡：`一键下载本地模型`。
pub const T_DOWNLOAD: &str = "一键下载本地模型";
/// 一键下载行（原样两行，拼接后逐字等于 ui-spec 模板实参）。
pub const DOWNLOAD_LINE: &[&str] = &[
    "对话、听懂你说话、TA 的声音、生图 · 共 20.1 GB · 约 34 分钟 · 存到模型文件夹 · 生图模",
    "型仅限个人非商业使用",
];
/// 主按钮 `开始下载`。
pub const T_START: &str = "开始下载";
/// 手动区 summary。
pub const T_MANUAL: &str = "自己下载、拖入文件（已经下好了文件时用）";
/// 底注。
pub const T_DIR: &str = "模型文件夹：软件数据 / models";
/// H3 折叠卡 summary。
pub const T_MORE: &str = "更多：本地视频生成 · MiniMax H3";

// ---------------------------------------------------------------------------
// 物理像素吸附
// ---------------------------------------------------------------------------

/// CSS 值 → 吸附到物理像素网格后的 CSS 值（Chromium 绘制背景/边框时的像素吸附）。
pub(crate) fn snap(v: f32) -> f32 {
    (v * PHYS).round() / PHYS
}

/// 吸附后的矩形（CSS 值进、egui 点出）。
pub(crate) fn rect_px(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
    Rect::from_min_max(Pos2::new(snap(x0), snap(y0)), Pos2::new(snap(x1), snap(y1)))
}

/// 1 物理像素横线（`x0..x1` 为 CSS 坐标，y 为 CSS 线位置 [y, y+0.8]）。
pub(crate) fn hair_h(p: &egui::Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    p.rect_filled(rect_px(x0, y, x1, y + HAIR), 0.0, color);
}

/// 1 物理像素竖线。
pub(crate) fn hair_v(p: &egui::Painter, y0: f32, y1: f32, x: f32, color: Color32) {
    p.rect_filled(rect_px(x, y0, x + HAIR, y1), 0.0, color);
}

/// Blink 行盒基线（ascent=1em、descent=0.2em 的 hhea 度量）。
/// Chromium 先把行盒顶边吸附到整物理像素，再加上半行距与 ascent，最后取整物理像素
/// （与参考图实测一致：如页头说明行基线 164/190、dir 558、more 660）。
pub(crate) fn baseline(box_top: f32, line_height: f32, size: f32) -> f32 {
    let top_dev = (box_top * PHYS).round();
    let dev = top_dev + (line_height - 1.2 * size) * PHYS / 2.0 + size * PHYS;
    dev.round() / PHYS
}

// ---------------------------------------------------------------------------
// 字体
// ---------------------------------------------------------------------------

/// 字重档位（egui 无字重概念，按实例化字体的命名族区分）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    /// 400 常规
    Regular,
    /// 500 中黑
    Medium,
    /// 600 半粗
    SemiBold,
    /// 650 标题
    Title,
    /// wordmark（Segoe UI Variable Display 600）
    Wordmark,
}

fn family(w: Weight) -> FontFamily {
    let name = match w {
        Weight::Regular => "too-sans-400",
        Weight::Medium => "too-sans-500",
        Weight::SemiBold => "too-sans-600",
        Weight::Title => "too-sans-650",
        Weight::Wordmark => "too-wordmark-600",
    };
    FontFamily::Name(name.into())
}

/// 字体实例（`tools/build-fonts.py` 生成；wordmark 为 Segoe UI Variable 子集实例）。
const FONT_400: &[u8] = include_bytes!("../assets/fonts/TooDesktopSans-400.woff2");
const FONT_500: &[u8] = include_bytes!("../assets/fonts/TooDesktopSans-500.woff2");
const FONT_600: &[u8] = include_bytes!("../assets/fonts/TooDesktopSans-600.woff2");
const FONT_650: &[u8] = include_bytes!("../assets/fonts/TooDesktopSans-650.woff2");
const FONT_WORDMARK: &[u8] = include_bytes!("../assets/fonts/segui-var-wordmark-600.ttf");

/// 注册本屏字体族（每个字重一个命名族；Proportional 保持常规体供开发面板）。
pub fn install_fonts(ctx: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    let fonts: &[(&str, &[u8])] = &[
        ("too-sans-400", FONT_400),
        ("too-sans-500", FONT_500),
        ("too-sans-600", FONT_600),
        ("too-sans-650", FONT_650),
        ("too-wordmark-600", FONT_WORDMARK),
    ];
    for (key, bytes) in fonts {
        match crate::theme::decode_font_bytes(bytes) {
            Ok(data) => {
                defs.font_data.insert(
                    (*key).to_string(),
                    std::sync::Arc::new(egui::FontData::from_owned(data)),
                );
            }
            Err(e) => eprintln!("[settings-models] 字体 {key} 解码失败: {e}"),
        }
    }
    let has = |name: &str| defs.font_data.contains_key(name);
    for (key, _) in fonts {
        let mut chain = vec![(*key).to_string()];
        for fallback in ["egui-icons", "NotoEmoji-Regular"] {
            if has(fallback) {
                chain.push(fallback.to_string());
            }
        }
        defs.families
            .insert(FontFamily::Name((*key).into()), chain.clone());
        if *key == "too-sans-400" {
            defs.families.insert(FontFamily::Proportional, chain);
        }
    }
    if let Some(mono) = defs.families.get(&FontFamily::Monospace).cloned() {
        defs.families.insert(FontFamily::Monospace, mono);
    }
    ctx.set_fonts(defs);
}

fn install_once(ctx: &egui::Context) {
    static ONCE: OnceLock<()> = OnceLock::new();
    let ctx = ctx.clone();
    ONCE.get_or_init(|| {
        install_fonts(&ctx);
        // Chromium 对字形覆盖度不做暗色增强（egui 默认 2c-c² 会让文字偏粗），
        // 用接近 1 的 gamma 使 alpha ≈ 覆盖度，与参考图字重一致（实测 gamma 0.75）。
        let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
        style.visuals.text_options.color_transfer_function =
            egui::epaint::FontColorTransferFunction::Gamma(0.75);
        ctx.set_style_of(egui::Theme::Dark, style);
    });
}

// ---------------------------------------------------------------------------
// 文本绘制
// ---------------------------------------------------------------------------

/// 在基线处画一行文本（左对齐）。
pub(crate) fn text(
    p: &egui::Painter,
    x: f32,
    baseline_y: f32,
    s: &str,
    size: f32,
    w: Weight,
    color: Color32,
) {
    let ascent = match w {
        Weight::Wordmark => 2210.0 / 2048.0 * size,
        _ => size,
    };
    p.text(
        Pos2::new(snap(x), baseline_y - ascent),
        Align2::LEFT_TOP,
        s,
        FontId::new(size, family(w)),
        color,
    );
}

/// 带字距的文本（wordmark：-0.4px，见风险点 R2）。
pub(crate) fn text_spaced(
    ui: &egui::Ui,
    x: f32,
    baseline_y: f32,
    s: &str,
    size: f32,
    w: Weight,
    color: Color32,
    spacing: f32,
) {
    let mut job = egui::text::LayoutJob::default();
    let mut format = TextFormat::simple(FontId::new(size, family(w)), color);
    format.extra_letter_spacing = spacing;
    job.append(s, 0.0, format);
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let ascent = match w {
        Weight::Wordmark => 2210.0 / 2048.0 * size,
        _ => size,
    };
    ui.painter().add(egui::Shape::galley(
        Pos2::new(snap(x), baseline_y - ascent),
        galley,
        color,
    ));
}

// ---------------------------------------------------------------------------
// 图标（lucide 线性图标：stroke-width 1.65、圆头圆角，24×24 viewBox）
// ---------------------------------------------------------------------------

const ICONS_JSON: &str = include_str!("../assets/icons.json");

fn icons() -> &'static HashMap<String, Vec<Vec<(f32, f32)>>> {
    static ICONS: OnceLock<HashMap<String, Vec<Vec<(f32, f32)>>>> = OnceLock::new();
    ICONS.get_or_init(|| {
        let value: serde_json::Value =
            serde_json::from_str(ICONS_JSON).expect("icons.json 必须可解析");
        let mut out = HashMap::new();
        for (name, paths) in value.as_object().expect("icons.json 顶层为对象") {
            let mut polys = Vec::new();
            for path in paths.as_array().expect("图标为路径数组") {
                let d = path["d"].as_str().unwrap_or("");
                let mut poly = flatten_svg_path(d);
                if poly.len() >= 2 {
                    polys.push(std::mem::take(&mut poly));
                }
            }
            out.insert(name.clone(), polys);
        }
        out
    })
}

/// 画图标（x, y 为 24×24 viewBox 映射到 size 的左上角；CSS 坐标）。
pub(crate) fn icon(p: &egui::Painter, name: &str, x: f32, y: f32, size: f32, color: Color32) {
    let Some(polys) = icons().get(name) else {
        return;
    };
    let scale = size / 24.0;
    let width = 1.65 * scale;
    for poly in polys {
        let pts: Vec<Pos2> = poly
            .iter()
            .map(|(a, b)| Pos2::new(snap(x + a * scale), snap(y + b * scale)))
            .collect();
        stroke_polyline(p, &pts, width, color);
    }
}

/// 圆头圆角描边折线：线段胶囊 + 顶点圆。
fn stroke_polyline(p: &egui::Painter, pts: &[Pos2], width: f32, color: Color32) {
    if pts.len() < 2 {
        return;
    }
    let half = width / 2.0;
    for pair in pts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a == b {
            continue;
        }
        let dir = (b - a).normalized();
        let n = Vec2::new(-dir.y, dir.x) * half;
        p.add(egui::Shape::convex_polygon(
            vec![a + n, b + n, b - n, a - n],
            color,
            Stroke::NONE,
        ));
    }
    for pt in pts {
        p.circle_filled(*pt, half, color);
    }
}

/// 极简 SVG path 展平（M/L/H/V/C/S/Q/A/Z，大小写相对/绝对）。
fn flatten_svg_path(d: &str) -> Vec<(f32, f32)> {
    let tokens = tokenize_path(d);
    let mut out: Vec<(f32, f32)> = Vec::new();
    let mut cur = (0.0f32, 0.0f32);
    let mut start = (0.0f32, 0.0f32);
    let mut prev_ctrl: Option<(f32, f32)> = None;
    let mut i = 0usize;
    let mut cmd = 'M';
    while i < tokens.len() {
        let t = &tokens[i];
        if t.len() == 1 && t.chars().next().unwrap().is_ascii_alphabetic() {
            cmd = t.chars().next().unwrap();
            i += 1;
        }
        let rel = cmd.is_ascii_lowercase();
        let c = cmd.to_ascii_uppercase();
        let next = |i: &mut usize| -> f32 {
            if *i >= tokens.len() {
                return 0.0; // 防御：参数不足时不 panic
            }
            let v: f32 = tokens[*i].parse().unwrap_or(0.0);
            *i += 1;
            v
        };
        match c {
            'M' => {
                let x = next(&mut i);
                let y = next(&mut i);
                cur = (
                    if rel { cur.0 + x } else { x },
                    if rel { cur.1 + y } else { y },
                );
                start = cur;
                out.push(cur);
                cmd = if rel { 'l' } else { 'L' };
            }
            'L' => {
                let x = next(&mut i);
                let y = next(&mut i);
                cur = (
                    if rel { cur.0 + x } else { x },
                    if rel { cur.1 + y } else { y },
                );
                out.push(cur);
            }
            'H' => {
                let x = next(&mut i);
                cur.0 = if rel { cur.0 + x } else { x };
                out.push(cur);
            }
            'V' => {
                let y = next(&mut i);
                cur.1 = if rel { cur.1 + y } else { y };
                out.push(cur);
            }
            'C' => {
                let mut p2 = [(0.0, 0.0); 3];
                for slot in &mut p2 {
                    let x = next(&mut i);
                    let y = next(&mut i);
                    *slot = (
                        if rel { cur.0 + x } else { x },
                        if rel { cur.1 + y } else { y },
                    );
                }
                for k in 1..=10 {
                    let t = k as f32 / 10.0;
                    out.push(bezier3(cur, p2[0], p2[1], p2[2], t));
                }
                prev_ctrl = Some(p2[1]);
                cur = p2[2];
            }
            'S' => {
                let p1 = prev_ctrl
                    .map(|c| (2.0 * cur.0 - c.0, 2.0 * cur.1 - c.1))
                    .unwrap_or(cur);
                let x2 = next(&mut i);
                let y2 = next(&mut i);
                let p2 = (
                    if rel { cur.0 + x2 } else { x2 },
                    if rel { cur.1 + y2 } else { y2 },
                );
                let x3 = next(&mut i);
                let y3 = next(&mut i);
                let p3 = (
                    if rel { cur.0 + x3 } else { x3 },
                    if rel { cur.1 + y3 } else { y3 },
                );
                for k in 1..=10 {
                    let t = k as f32 / 10.0;
                    out.push(bezier3(cur, p1, p2, p3, t));
                }
                prev_ctrl = Some(p2);
                cur = p3;
            }
            'Q' => {
                let x1 = next(&mut i);
                let y1 = next(&mut i);
                let p1 = (
                    if rel { cur.0 + x1 } else { x1 },
                    if rel { cur.1 + y1 } else { y1 },
                );
                let x2 = next(&mut i);
                let y2 = next(&mut i);
                let p2 = (
                    if rel { cur.0 + x2 } else { x2 },
                    if rel { cur.1 + y2 } else { y2 },
                );
                for k in 1..=10 {
                    let t = k as f32 / 10.0;
                    let a = lerp2(cur, p1, t);
                    let b = lerp2(p1, p2, t);
                    out.push(lerp2(a, b, t));
                }
                prev_ctrl = Some(p1);
                cur = p2;
            }
            'A' => {
                let rx = next(&mut i).abs();
                let ry = next(&mut i).abs();
                let _rot = next(&mut i);
                let laf = next(&mut i) != 0.0;
                let sf = next(&mut i) != 0.0;
                let x = next(&mut i);
                let y = next(&mut i);
                let end = (
                    if rel { cur.0 + x } else { x },
                    if rel { cur.1 + y } else { y },
                );
                for pt in flatten_arc(cur, end, rx, ry, laf, sf) {
                    out.push(pt);
                }
                cur = end;
            }
            'Z' => {
                cur = start;
                out.push(cur);
            }
            _ => break,
        }
        prev_ctrl = if matches!(c, 'C' | 'S' | 'Q') {
            prev_ctrl
        } else {
            None
        };
    }
    out
}

fn tokenize_path(d: &str) -> Vec<String> {
    // SVG 数字支持紧凑写法：`1.2.3` = `1.2 .3`、`1-2` = `1 -2`、`1e-2` 为一个数。
    let mut out: Vec<String> = Vec::new();
    let mut num = String::new();
    let flush = |num: &mut String, out: &mut Vec<String>| {
        if !num.is_empty() {
            out.push(std::mem::take(num));
        }
    };
    let chars: Vec<char> = d.chars().collect();
    for (idx, &ch) in chars.iter().enumerate() {
        if ch.is_ascii_alphabetic() {
            // 指数符号 e/E 只有跟在数字后、且其后还有数字/符号时属于数字
            if (ch == 'e' || ch == 'E')
                && !num.is_empty()
                && matches!(chars.get(idx + 1), Some(c) if c.is_ascii_digit() || *c == '+' || *c == '-')
            {
                num.push(ch);
                continue;
            }
            flush(&mut num, &mut out);
            out.push(ch.to_string());
        } else if ch == '+' || ch == '-' {
            if !num.is_empty() && !num.ends_with('e') && !num.ends_with('E') {
                flush(&mut num, &mut out);
            }
            num.push(ch);
        } else if ch == '.' {
            if num.contains('.') {
                flush(&mut num, &mut out);
            }
            num.push(ch);
        } else if ch.is_ascii_digit() {
            num.push(ch);
        } else {
            flush(&mut num, &mut out);
        }
    }
    flush(&mut num, &mut out);
    out
}

fn lerp2(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

fn bezier3(p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), p3: (f32, f32), t: f32) -> (f32, f32) {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    (
        a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0,
        a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1,
    )
}

/// SVG 椭圆弧端点式 → 采样点（W3C 端点到中心参数化）。
fn flatten_arc(
    p0: (f32, f32),
    p1: (f32, f32),
    rx: f32,
    ry: f32,
    large_arc: bool,
    sweep: bool,
) -> Vec<(f32, f32)> {
    if rx == 0.0 || ry == 0.0 || (p0 == p1) {
        return vec![p1];
    }
    let (x0, y0) = ((p0.0 - p1.0) / 2.0, (p0.1 - p1.1) / 2.0);
    let l = x0 * x0 / (rx * rx) + y0 * y0 / (ry * ry);
    let (rx, ry) = if l > 1.0 {
        let k = l.sqrt();
        (rx * k, ry * k)
    } else {
        (rx, ry)
    };
    let num = (rx * rx * ry * ry - rx * rx * y0 * y0 - ry * ry * x0 * x0).max(0.0);
    let den = rx * rx * y0 * y0 + ry * ry * x0 * x0;
    let coef = if den == 0.0 {
        0.0
    } else {
        (num / den).sqrt() * if large_arc == sweep { -1.0 } else { 1.0 }
    };
    let cx = coef * rx * y0 / ry;
    let cy = coef * -ry * x0 / rx;
    let angle = |ux: f32, uy: f32, vx: f32, vy: f32| {
        let dot = ux * vx + uy * vy;
        let len = ((ux * ux + uy * uy) * (vx * vx + vy * vy)).sqrt();
        let mut a = (dot / len).clamp(-1.0, 1.0).acos();
        if ux * vy - uy * vx < 0.0 {
            a = -a;
        }
        a
    };
    let theta = angle(1.0, 0.0, (x0 - cx) / rx, (y0 - cy) / ry);
    let mut delta = angle(
        (x0 - cx) / rx,
        (y0 - cy) / ry,
        (-x0 - cx) / rx,
        (-y0 - cy) / ry,
    );
    if !sweep && delta > 0.0 {
        delta -= 2.0 * std::f32::consts::PI;
    } else if sweep && delta < 0.0 {
        delta += 2.0 * std::f32::consts::PI;
    }
    let steps = ((delta.abs() * 6.0).ceil() as usize).max(4);
    let center = ((p0.0 + p1.0) / 2.0 + cx, (p0.1 + p1.1) / 2.0 + cy);
    let mut out = Vec::with_capacity(steps + 1);
    for k in 1..=steps {
        let t = theta + delta * k as f32 / steps as f32;
        out.push((center.0 + rx * t.cos(), center.1 + ry * t.sin()));
    }
    out
}

// ---------------------------------------------------------------------------
// 品牌图标（resources/branding/icon-128.png，缩放到 26 物理像素绘制）
// ---------------------------------------------------------------------------

pub(crate) fn brand_texture(ctx: &egui::Context) -> egui::TextureHandle {
    static NAME: &str = "too-brand-icon-26";
    let bytes = include_bytes!("../assets/brand-icon-128.png");
    let img = image::load_from_memory(bytes)
        .expect("品牌图标可解析")
        .to_rgba8();
    let small = image::imageops::resize(&img, 26, 26, image::imageops::FilterType::Lanczos3);
    let color = egui::ColorImage::from_rgba_unmultiplied([26, 26], bytemuck_stub(&small));
    ctx.load_texture(NAME, color, egui::TextureOptions::NEAREST)
}

/// `RgbaImage` → `&[u8]`（避免额外依赖 bytemuck）。
fn bytemuck_stub(img: &image::RgbaImage) -> &[u8] {
    img.as_raw()
}

// ---------------------------------------------------------------------------
// 屏幕绘制
// ---------------------------------------------------------------------------

/// 渲染「设置 → 模型」整屏（1600×1000 点）。调用方负责把窗口设为该尺寸。
pub fn render(ui: &mut egui::Ui) {
    install_once(ui.ctx());
    let p = ui.painter().clone();
    let brand = brand_texture(ui.ctx());

    // ---- 背景 ----
    p.rect_filled(rect_px(0.0, 0.0, 1600.0, 1000.0), 0.0, c::CANVAS);
    p.rect_filled(rect_px(0.0, 0.0, 1600.0, 44.0), 0.0, c::SHELL);
    p.rect_filled(rect_px(0.0, 44.0, 224.0, 1000.0), 0.0, c::SHELL);

    // ---- 分隔线（0.8px = 1 物理像素） ----
    hair_h(&p, 0.0, 1600.0, 43.2, c::LINE); // 顶栏底边
    hair_v(&p, 44.0, 1000.0, 223.2, c::LINE); // 侧栏右边
    hair_v(&p, 44.0, 1000.0, 483.2, c::LINE); // 设置导航右边

    draw_appbar(ui, &p, &brand);
    draw_sidebar(&p);
    draw_settings_nav(&p);
    draw_content(&p);
}

/// 顶栏：wordmark + 面包屑 + 右侧工具组（问号/主题/运行状态）。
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
    hair_v(&p, 13.6, 29.6, 1347.0, c::LINE);
    icon(p, "CircleHelp", 1365.5, 14.1, 15.0, c::TEXT_MUTED);
    icon(p, "Moon", 1398.0, 14.6, 14.0, c::TEXT_MUTED);
    icon(p, "Settings2", 1430.0, 14.6, 14.0, c::TEXT_MUTED);
    // 运行状态点（3×3，warning = 有需要处理的问题）
    p.rect_filled(rect_px(1444.0, 11.6, 1447.0, 14.6), 0.0, c::WARNING);
}

/// 左侧栏：主导航 5 项 + 底栏（任务中心/设置）。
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
        icon(p, icons[i], 19.0, y + 11.0, 16.0, c::TEXT_SECONDARY);
        text(
            p,
            45.0,
            baseline(y + 9.25, 19.5, 13.0),
            label,
            13.0,
            Weight::Regular,
            c::TEXT_SECONDARY,
        );
    }
    // 底栏：任务中心
    icon(p, "ListChecks", 19.0, 898.0 + 9.0, 15.0, c::TEXT_SECONDARY);
    text(
        p,
        44.0,
        baseline(898.0 + 7.5, 18.0, 12.0),
        SIDEBAR_BOTTOM[0],
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );
    // 底栏：设置（active）
    p.rect_filled(
        rect_px(9.0, 931.0, 214.2, 964.0),
        egui::CornerRadius::same(8),
        c::ACCENT_WASH,
    );
    icon(p, "Settings2", 19.0, 931.0 + 9.0, 15.0, c::ACCENT_TEXT);
    text(
        p,
        44.0,
        baseline(931.0 + 7.5, 18.0, 12.0),
        SIDEBAR_BOTTOM[1],
        12.0,
        Weight::Regular,
        c::ACCENT_TEXT,
    );
    p.circle_filled(Pos2::new(snap(200.4), snap(947.2)), 3.5, c::WARNING);
}

/// 设置页左导航（6 项，模型项 active + 焦点环；关于与诊断带异常点）。
fn draw_settings_nav(p: &egui::Painter) {
    text(
        p,
        248.0,
        baseline(72.0, 33.0, 22.0),
        T_H1,
        22.0,
        Weight::Title,
        c::TEXT,
    );
    let icons = ["Cloud", "Mic", "CircleDot", "Cpu", "Sun", "Info"];
    for (i, (label, hint)) in SETTINGS_NAV.iter().enumerate() {
        let y = 127.0 + 65.0 * i as f32;
        let active = i == 3;
        if active {
            p.rect_filled(
                rect_px(240.0, y, 467.2, y + 61.0),
                egui::CornerRadius::same(12),
                c::ACCENT_WASH,
            );
            // 焦点环（outline: 2px solid var(--focus)，offset 2px）。
            // Chromium 把环带像素吸附为恰好 2 物理像素（实测外缘在边框外 3.2px 处）。
            let ring = rect_px(236.8, y - 3.2, 470.4, y + 64.4);
            p.rect_stroke(
                ring,
                egui::CornerRadius::same(16),
                Stroke::new(1.6, c::FOCUS),
                egui::StrokeKind::Inside,
            );
        }
        let strong_c = if active { c::ACCENT_TEXT } else { c::TEXT };
        icon(p, icons[i], 252.0, y + 22.5, 16.0, strong_c);
        text(
            p,
            280.0,
            baseline(y + 10.0, 21.0, 14.0),
            label,
            14.0,
            Weight::SemiBold,
            strong_c,
        );
        text(
            p,
            280.0,
            baseline(y + 33.0, 18.0, 12.0),
            hint,
            12.0,
            Weight::Regular,
            c::TEXT_MUTED,
        );
        if i == 5 {
            p.circle_filled(Pos2::new(snap(451.6), snap(482.8)), 3.5, c::WARNING);
        }
    }
}

/// 页头说明第 1 行的分段绘制（x 为 CSS 坐标）。
///
/// Chromium 对全角右括号「）」应用 -0.5em 的前进宽度压缩（`GB）、` 实测压缩 8px），
/// egui/harfrust 不应用该 GPOS 调整；为保证行内每个字与参考图同位，
/// 以参考图实测的分段起点绘制。三段拼接后逐字等于 [HEADER_P] 第一行。
pub const HEADER_P_L1_RUNS: &[(f32, &str)] = &[
    (
        524.0,
        "本地运行所需的模型。导入模型包可一次完成配置，也可按清单逐项下载。模型包：语音（约 6.5 GB）",
    ),
    (1104.8, "、对话与语音（约 27 GB）"),
    (1252.8, "、本"),
];

/// 右侧内容：页头 + 模型卡 + H3 折叠卡。
fn draw_content(p: &egui::Painter) {
    // 页头
    text(
        p,
        524.0,
        baseline(76.0, 33.0, 22.0),
        T_H2,
        22.0,
        Weight::Title,
        c::TEXT,
    );
    let p1 = baseline(115.0, 20.8, 13.0);
    for (x, s) in HEADER_P_L1_RUNS {
        text(p, *x, p1, s, 13.0, Weight::Regular, c::TEXT_MUTED);
    }
    text(
        p,
        524.0,
        baseline(135.8, 20.8, 13.0),
        HEADER_P[1],
        13.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // 模型卡（settings-card）
    let card = rect_px(524.0, 174.6, 1284.0, 471.9);
    p.rect_filled(card, egui::CornerRadius::same(16), c::PANEL);
    p.rect_stroke(
        card,
        egui::CornerRadius::same(16),
        Stroke::new(HAIR, c::LINE),
        egui::StrokeKind::Inside,
    );

    // ModelGuide 头
    text(
        p,
        546.8,
        baseline(195.4, 22.5, 15.0),
        T_READY,
        15.0,
        Weight::Medium,
        c::TEXT,
    );
    icon(p, "Cpu", 546.8, 229.8, 13.0, c::TEXT_MUTED);
    text(
        p,
        564.8,
        baseline(225.9, 20.8, 13.0),
        T_HW,
        13.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    button(p, 1034.0, 204.8, 126.6, "FolderOpen", 15.0, T_OPEN_FOLDER);
    button(p, 1170.6, 204.8, 90.6, "RefreshCw", 15.0, T_RECHECK);
    hair_h(&p, 546.8, 1261.2, 260.7, c::LINE); // 头下边框

    // 一键下载卡
    let dl = rect_px(546.8, 273.5, 1261.2, 367.6);
    p.rect_filled(dl, egui::CornerRadius::same(12), c::ACCENT_WASH);
    p.rect_stroke(
        dl,
        egui::CornerRadius::same(12),
        Stroke::new(HAIR, c::ACCENT_TEXT),
        egui::StrokeKind::Inside,
    );
    icon(p, "Download", 563.6, 311.55, 18.0, c::ACCENT_TEXT);
    text(
        p,
        593.6,
        baseline(288.3, 22.5, 15.0),
        T_DOWNLOAD,
        15.0,
        Weight::Medium,
        c::TEXT,
    );
    text(
        p,
        593.6,
        baseline(313.8, 19.5, 13.0),
        DOWNLOAD_LINE[0],
        13.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );
    text(
        p,
        593.6,
        baseline(333.3, 19.5, 13.0),
        DOWNLOAD_LINE[1],
        13.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );
    // 主按钮「开始下载」（内容纵向位置实测对齐：比常规按钮内容高 1 物理像素）
    let btn = rect_px(1154.8, 304.8, 1244.4, 336.8);
    p.rect_filled(btn, egui::CornerRadius::same(8), c::PRIMARY_BG);
    icon(p, "Download", 1165.6, 313.0, 14.0, c::PRIMARY_TEXT);
    text(
        p,
        1185.6,
        baseline(311.0, 18.0, 12.0),
        T_START,
        12.0,
        Weight::Medium,
        c::PRIMARY_TEXT,
    );

    // 手动区 summary（折叠）+ 三角标记
    triangle(p, 546.4, 391.6, 554.4, 401.2, c::TEXT_SECONDARY);
    // 文本 x 实测对齐参考图（Chromium summary 文本略偏左）
    text(
        p,
        559.2,
        baseline(385.6, 19.5, 13.0),
        T_MANUAL,
        13.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );

    // 底注
    text(
        p,
        546.8,
        baseline(433.1, 18.0, 12.0),
        T_DIR,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // H3 折叠卡
    let more = rect_px(524.0, 489.9, 1284.0, 554.0);
    p.rect_filled(more, egui::CornerRadius::same(16), c::PANEL);
    p.rect_stroke(
        more,
        egui::CornerRadius::same(16),
        Stroke::new(HAIR, c::LINE),
        egui::StrokeKind::Inside,
    );
    triangle(p, 546.4, 517.2, 555.2, 528.0, c::TEXT);
    text(
        p,
        561.6,
        baseline(510.7, 22.5, 15.0),
        T_MORE,
        15.0,
        Weight::SemiBold,
        c::TEXT,
    );
}

/// 通用描边按钮（icon 15 + 6px gap + 12px 文本；`打开模型文件夹`/`重新检测`）。
fn button(p: &egui::Painter, x: f32, y: f32, w: f32, icon_name: &str, icon_size: f32, label: &str) {
    let rect = rect_px(x, y, x + w, y + 32.0);
    p.rect_stroke(
        rect,
        egui::CornerRadius::same(8),
        Stroke::new(HAIR, c::LINE_STRONG),
        egui::StrokeKind::Inside,
    );
    icon(p, icon_name, x + 10.8, y + 8.5, icon_size, c::TEXT);
    text(
        p,
        x + 10.8 + icon_size + 6.0,
        baseline(y + 7.0, 18.0, 12.0),
        label,
        12.0,
        Weight::Regular,
        c::TEXT,
    );
}

/// `<details>` 折叠三角（实心右指，垂直居中于 `y0..y1`，宽约 0.6em）。
fn triangle(p: &egui::Painter, x: f32, y0: f32, x_tip: f32, y1: f32, color: Color32) {
    let mid = (y0 + y1) / 2.0;
    p.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(snap(x), snap(y0)),
            Pos2::new(snap(x), snap(y1)),
            Pos2::new(snap(x_tip), snap(mid)),
        ],
        color,
        Stroke::NONE,
    ));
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
            ("textSecondary", c::TEXT_SECONDARY),
            ("textMuted", c::TEXT_MUTED),
            ("line", c::LINE),
            ("lineStrong", c::LINE_STRONG),
            ("primaryBg", c::PRIMARY_BG),
            ("primaryText", c::PRIMARY_TEXT),
            ("accentText", c::ACCENT_TEXT),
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
        // 页头说明：两行拼接后逐字等于 ui-spec §3.2 本页头部文案。
        let joined = HEADER_P.join("");
        assert!(joined.starts_with("本地运行所需的模型。导入模型包可一次完成配置，也可按清单逐项下载。模型包：语音（约 6.5 GB）、对话与语音（约 27 GB）、本地视频生成 H3、全部模型；后两者仅适用于 x64 + NVIDIA。"));
        // 分段绘制的行 1 拼接后逐字等于原行。
        let l1: String = HEADER_P_L1_RUNS.iter().map(|(_, s)| *s).collect();
        assert_eq!(l1, HEADER_P[0]);
        // 一键下载行：拼接后逐字等于 ui-spec §3.2 一键下载行模板实参。
        let line = DOWNLOAD_LINE.join("");
        assert_eq!(
            line,
            "对话、听懂你说话、TA 的声音、生图 · 共 20.1 GB · 约 34 分钟 · 存到模型文件夹 · 生图模型仅限个人非商业使用"
        );
        // 导航文案逐字（ui-spec §3.2 文案清单）。
        assert_eq!(SETTINGS_NAV[3], ("模型", "下载哪些模型、放在哪里"));
        assert_eq!(T_MANUAL, "自己下载、拖入文件（已经下好了文件时用）");
        assert_eq!(T_MORE, "更多：本地视频生成 · MiniMax H3");
        assert_eq!(T_DIR, "模型文件夹：软件数据 / models");
        assert_eq!(T_H1, "设置");
        assert_eq!(T_H2, "模型");
    }

    #[test]
    fn icons_present_and_parse() {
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
            "Cloud",
            "Mic",
            "CircleDot",
            "Cpu",
            "Sun",
            "Info",
            "FolderOpen",
            "RefreshCw",
            "Download",
        ] {
            let polys = icons()
                .get(name)
                .unwrap_or_else(|| panic!("缺少图标 {name}"));
            assert!(!polys.is_empty(), "图标 {name} 没有路径");
        }
    }

    #[test]
    fn baseline_matches_blink_line_box() {
        // Blink：行盒顶边吸附整物理像素后 + 半行距 + ascent(1em)，再取整物理像素。
        assert_eq!(baseline(115.0, 20.8, 13.0), 164.0 / 1.25); // header p 行 1（参考图实测 164）
        assert_eq!(baseline(135.8, 20.8, 13.0), 190.0 / 1.25); // header p 行 2（实测 190）
        assert_eq!(baseline(76.0, 33.0, 22.0), 127.0 / 1.25); // h2
        assert_eq!(baseline(433.1, 18.0, 12.0), 558.0 / 1.25); // dir（实测 558）
        assert_eq!(baseline(510.7, 22.5, 15.0), 660.0 / 1.25); // more summary（实测 660）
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
