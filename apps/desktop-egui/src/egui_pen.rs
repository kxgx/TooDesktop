//! egui 画笔（历史保留）：原「主窗口聊天页」的 egui 版画笔图元。
//!
//! 「设置 → 模型」与「主窗口聊天页」都已迁移到 Skia GPU 画笔（`src/skia_painter/`），
//! 当前**没有屏幕**再使用本模块；它只被 `#[cfg(test)]` 的 `galley_debug` 诊断引用，
//! 并作为迁移前的对照实现保留（迁移指南 §1 的映射表逐项来自这里）。
//!
//! 与 Skia 画笔的对应关系见 `docs/skia-canvas-report.md` §6.3 映射表：
//! `text`/`text_spaced`/`icon`/`hair_h`/`hair_v`/`triangle` 都有一一对应的 Skia 调用。

use std::collections::HashMap;
use std::sync::OnceLock;

use egui::{Align2, Color32, FontFamily, FontId, Pos2, Stroke, TextFormat, Vec2};

use crate::pixels::snap;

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

/// 注册本屏字体族（每个字重一个命名族；Proportional 保持常规体供开发面板）。
pub fn install_fonts(ctx: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    let fonts: &[(&str, &[u8])] = &[
        ("too-sans-400", FONT_400),
        ("too-sans-500", FONT_500),
        ("too-sans-600", FONT_600),
        ("too-sans-650", FONT_650),
        // 字标字体（Segoe UI Variable 600）许可不允许再分发：运行时从系统字体读取。
        (
            "too-wordmark-600",
            crate::skia_painter::fonts::wordmark_bytes(),
        ),
    ];
    for (key, bytes) in fonts {
        match crate::theme::decode_font_bytes(bytes) {
            Ok(data) => {
                defs.font_data.insert(
                    (*key).to_string(),
                    std::sync::Arc::new(egui::FontData::from_owned(data)),
                );
            }
            Err(e) => eprintln!("[egui-pen] 字体 {key} 解码失败: {e}"),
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

// ---------------------------------------------------------------------------
// 文本绘制
// ---------------------------------------------------------------------------

/// 在基线处画一行文本（左对齐）。
pub fn text(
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
pub fn text_spaced(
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
pub fn icon(p: &egui::Painter, name: &str, x: f32, y: f32, size: f32, color: Color32) {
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

/// 品牌图标纹理（egui 版）。
pub fn brand_texture(ctx: &egui::Context) -> egui::TextureHandle {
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
// 折叠三角（`<details>` 的实心右指三角）
// ---------------------------------------------------------------------------

/// `<details>` 折叠三角（实心右指，垂直居中于 `y0..y1`，宽约 0.6em）。
pub fn triangle(p: &egui::Painter, x: f32, y0: f32, x_tip: f32, y1: f32, color: Color32) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_path_flatten_covers_all_lucide_icons() {
        // 图标表必须能全部展平出至少一条折线（chat 屏仍用 egui 画笔）。
        for (name, polys) in icons() {
            assert!(!polys.is_empty(), "图标 {name} 没有路径");
            for poly in polys {
                assert!(poly.len() >= 2, "图标 {name} 的折线点不足");
            }
        }
    }

    #[test]
    fn relative_moveto_starts_at_origin() {
        // lucide 的多 `<path>` 在 egui 侧是逐条展平（每条都是独立的当前点），
        // 下载图标的箭头 `m7 10 5 5 5-5` 必须从 (7,10) 开始而不是偏移。
        let poly = flatten_svg_path("m7 10 5 5 5-5");
        assert_eq!(poly[0], (7.0, 10.0));
        assert_eq!(poly[1], (12.0, 15.0));
        assert_eq!(poly[2], (17.0, 10.0));
    }
}
