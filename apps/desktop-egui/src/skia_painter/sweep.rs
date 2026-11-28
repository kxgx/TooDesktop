// ---------------------------------------------------------------------------
// 文字标定扫描（`--skia-sweep`）：逐样本在 ±1 设备像素内以 1/4 像素步长搜索
// 最佳 (dx, dy)，用来区分「位置差」与「光栅/合成差」。
// ---------------------------------------------------------------------------

use std::collections::HashMap;
use std::path::Path;

use super::card::RefImage;
use super::fonts::Weight;
use super::gpu::{self, SkiaGpu};
use super::painter::Painter;
use crate::chat::{self, c as chat_c};
use crate::settings_models::{self, c as set_c};

/// 125% DPI（与 card 模块一致）。
const DPI: f32 = 1.25;

/// 文字标定样本：参考图区域（设备像素）+ 文案/字体/颜色 + 当前 CSS 位置。
struct TextSample {
    name: &'static str,
    reference: RefImage,
    rect: [i32; 4],
    text: &'static str,
    size: f32,
    weight: Weight,
    color: egui::Color32,
    bg: egui::Color32,
    x: f32,
    baseline: f32,
}

/// 与 [`TILES`] 中文字位置一致（x 为 CSS 左边界、baseline 为 CSS 基线）。
const TEXT_SAMPLES: &[TextSample] = &[
    TextSample {
        name: "title",
        reference: RefImage::Chat,
        rect: [1470, 105, 1545, 128],
        text: chat::T_WHO,
        size: 15.0,
        weight: Weight::Title,
        color: chat_c::TEXT,
        bg: chat_c::PANEL,
        x: 1180.8,
        baseline: 96.8,
    },
    TextSample {
        name: "presence",
        reference: RefImage::Chat,
        rect: [1486, 140, 1535, 162],
        text: chat::T_PRESENCE,
        size: 12.0,
        weight: Weight::Regular,
        color: chat_c::TEXT_MUTED,
        bg: chat_c::PANEL,
        x: 1193.8,
        baseline: 122.4,
    },
    TextSample {
        name: "permission",
        reference: RefImage::Chat,
        rect: [1788, 118, 1840, 140],
        text: chat::T_PERMISSION,
        size: 12.0,
        weight: Weight::Regular,
        color: chat_c::TEXT_MUTED,
        bg: chat_c::PANEL,
        x: 1432.3,
        baseline: 105.6,
    },
    TextSample {
        name: "time",
        reference: RefImage::Chat,
        rect: [1666, 264, 1770, 298],
        text: chat::T_TIME_1,
        size: 11.0,
        weight: Weight::Regular,
        color: chat_c::TEXT_FAINT,
        bg: chat_c::PANEL,
        x: 1348.03,
        baseline: 229.6,
    },
    TextSample {
        name: "bubble",
        reference: RefImage::Chat,
        rect: [1536, 322, 1775, 352],
        text: chat::MSG_A1,
        size: 14.0,
        weight: Weight::Regular,
        color: chat_c::TEXT,
        bg: chat_c::FIELD,
        x: 1232.8,
        baseline: 276.8,
    },
    TextSample {
        name: "placeholder",
        reference: RefImage::Chat,
        rect: [1484, 1150, 1660, 1178],
        text: chat::T_PLACEHOLDER,
        size: 14.0,
        weight: Weight::Regular,
        color: chat_c::PLACEHOLDER,
        bg: chat_c::CANVAS,
        x: 1191.6,
        baseline: 928.8,
    },
    TextSample {
        name: "dock-text",
        reference: RefImage::Chat,
        rect: [766, 1166, 884, 1190],
        text: chat::T_MIC,
        size: 14.0,
        weight: Weight::Medium,
        color: chat_c::PRIMARY_TEXT,
        bg: chat_c::PRIMARY_BG,
        x: 617.7,
        baseline: 938.8,
    },
    TextSample {
        name: "ready",
        reference: RefImage::Settings,
        rect: [680, 240, 810, 275],
        text: settings_models::T_READY,
        size: 15.0,
        weight: Weight::Medium,
        color: set_c::TEXT,
        bg: set_c::PANEL,
        x: 546.8,
        baseline: 212.8,
    },
    TextSample {
        name: "dl-title",
        reference: RefImage::Settings,
        rect: [738, 350, 905, 375],
        text: settings_models::T_DOWNLOAD,
        size: 15.0,
        weight: Weight::Medium,
        color: set_c::TEXT,
        bg: set_c::ACCENT_WASH,
        x: 593.6,
        baseline: 305.6,
    },
    TextSample {
        name: "start",
        reference: RefImage::Settings,
        rect: [1478, 396, 1532, 418],
        text: settings_models::T_START,
        size: 12.0,
        weight: Weight::Medium,
        color: set_c::PRIMARY_TEXT,
        bg: set_c::PRIMARY_BG,
        x: 1185.6,
        baseline: 324.8,
    },
];

/// 渲染一个文字样本到小 GPU surface 并与参考图同区域比较（返回差异像素数）。
fn render_sample(
    gpu: &mut SkiaGpu,
    surface: &mut skia_safe::Surface,
    s: &TextSample,
    dx: f32,
    dy: f32,
    reference: &image::RgbaImage,
) -> Result<u64, String> {
    // 样本坐标是页面 CSS 坐标，surface 是 tile 尺寸 → 平移到 tile 局部坐标。
    let origin_css = |v: i32| v as f32 / DPI;
    {
        let canvas = surface.canvas();
        let mut p = Painter::new(canvas, DPI);
        p.clear(s.bg);
        p.text(
            s.x - origin_css(s.rect[0]) + dx / DPI,
            s.baseline - origin_css(s.rect[1]) + dy / DPI,
            s.text,
            s.size,
            s.weight,
            s.color,
        );
    }
    gpu.flush();
    let (w, h, pixels) = gpu::read_rgba(surface)?;
    let actual = image::RgbaImage::from_raw(w as u32, h as u32, pixels)
        .ok_or_else(|| "读回尺寸不一致".to_string())?;
    Ok(crate::pxdiff::compare(&actual, reference, 0)
        .map_err(|e| format!("比较失败: {e}"))?
        .diff_pixels)
}

/// 文字标定扫描：输出每个样本在 ±1 设备像素内的差异矩阵（1/4 像素步长）。
pub fn sweep(out_txt: &Path) -> Result<(), String> {
    let mut gpu = SkiaGpu::new()?;
    let mut lines: Vec<String> = Vec::new();
    let mut refs: HashMap<RefImage, image::RgbaImage> = HashMap::new();
    for s in TEXT_SAMPLES {
        let img = match refs.get(&s.reference) {
            Some(v) => v.clone(),
            None => {
                let img = image::open(s.reference.path())
                    .map_err(|e| format!("读取参考图失败: {e}"))?
                    .to_rgba8();
                refs.insert(s.reference, img.clone());
                img
            }
        };
        let [x0, y0, x1, y1] = s.rect;
        let (tw, th) = (x1 - x0, y1 - y0);
        let reference =
            image::imageops::crop_imm(&img, x0 as u32, y0 as u32, tw as u32, th as u32).to_image();
        let mut surface = gpu.surface(tw, th)?;
        let mut best: Option<(u64, f32, f32)> = None;
        let mut rows: Vec<String> = Vec::new();
        for dy_i in -4..=4i32 {
            let mut row = String::new();
            for dx_i in -4..=4i32 {
                let dx = dx_i as f32 * 0.25;
                let dy = dy_i as f32 * 0.25;
                let n = render_sample(&mut gpu, &mut surface, s, dx, dy, &reference)?;
                row.push_str(&format!("{n:5}"));
                if best.is_none() || n < best.unwrap().0 {
                    best = Some((n, dx, dy));
                }
            }
            rows.push(format!("    dy={:+.2}:{}", (dy_i as f32) * 0.25, row));
        }
        let base = render_sample(&mut gpu, &mut surface, s, 0.0, 0.0, &reference)?;
        let (bd, bx, by) = best.unwrap();
        lines.push(format!(
            "{:<12} size={:<5} base_diff={:<5} best_diff={:<5} @ dx={:+.2} dy={:+.2}",
            s.name, s.size, base, bd, bx, by
        ));
        lines.extend(rows);
    }
    if let Some(dir) = out_txt.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    std::fs::write(out_txt, lines.join("\n") + "\n")
        .map_err(|e| format!("扫描结果写入失败 {}: {e}", out_txt.display()))?;
    for line in &lines {
        if !line.starts_with("    dy=") {
            println!("{line}");
        }
    }
    println!("[skia-sweep] 结果已写入 {}", out_txt.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skia_painter::card::CARD_H;
    use crate::skia_painter::card::CARD_W;

    #[test]
    fn text_samples_are_inside_reference_images() {
        for s in TEXT_SAMPLES {
            let [x0, y0, x1, y1] = s.rect;
            assert!(
                x0 >= 0 && y0 >= 0 && x1 <= CARD_W && y1 <= CARD_H,
                "{} 越界",
                s.name
            );
            assert!(x0 < x1 && y0 < y1, "{} 矩形为空", s.name);
        }
    }
}
