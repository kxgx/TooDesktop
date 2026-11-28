// ---------------------------------------------------------------------------
// 图标标定扫描（`--skia-icon-sweep out/icon-sweep.txt`）：
// 对验证卡里的 6 个 lucide 图标，在「描边宽度 × 原点偏移（含像素吸附开关）」
// 上扫描，找出与参考图逐像素 0 差异的参数，用来区分几何差与 AA 差。
// ---------------------------------------------------------------------------

use std::collections::HashMap;
use std::path::Path;

use super::card::RefImage;
use super::gpu::{self, SkiaGpu};
use super::painter::Painter;

/// 125% DPI（与 card 模块一致）。
const DPI: f32 = 1.25;

/// 一个图标样本：参考图区域（设备像素）+ DOM 几何（CSS 像素）+ 颜色。
struct IconSample {
    name: &'static str,
    reference: RefImage,
    /// 参考图裁剪（设备像素，x0,y0,x1,y1）。
    crop: [i32; 4],
    /// SVG 元素在页面里的左上角（CSS 像素）与 CSS 尺寸。
    pos: (f32, f32),
    size: f32,
    icon: &'static str,
    color: egui::Color32,
    bg: egui::Color32,
}

const ICON_SAMPLES: &[IconSample] = &[
    IconSample {
        name: "dl-icon",
        reference: RefImage::Settings,
        crop: [702, 387, 730, 414],
        pos: (563.6, 311.55),
        size: 18.0,
        icon: "Download",
        color: crate::settings_models::c::ACCENT_TEXT,
        bg: crate::settings_models::c::ACCENT_WASH,
    },
    IconSample {
        name: "btn-icon",
        reference: RefImage::Settings,
        crop: [1454, 389, 1477, 412],
        pos: (1165.6, 313.55),
        size: 14.0,
        icon: "Download",
        color: crate::settings_models::c::PRIMARY_TEXT,
        bg: crate::settings_models::c::PRIMARY_BG,
    },
    IconSample {
        name: "msg-icon",
        reference: RefImage::Chat,
        crop: [1766, 115, 1789, 137],
        pos: (1415.4, 94.3),
        size: 13.0,
        icon: "MessageCircle",
        color: crate::chat::c::TEXT_MUTED,
        bg: crate::chat::c::PANEL,
    },
    IconSample {
        name: "chev-pill",
        reference: RefImage::Chat,
        crop: [1838, 116, 1858, 136],
        pos: (1472.4, 94.8),
        size: 12.0,
        icon: "ChevronDown",
        color: crate::chat::c::TEXT_MUTED,
        bg: crate::chat::c::PANEL,
    },
    IconSample {
        name: "chev-title",
        reference: RefImage::Chat,
        crop: [1537, 102, 1560, 125],
        pos: (1231.8, 83.8),
        size: 14.0,
        icon: "ChevronDown",
        color: crate::chat::c::TEXT_MUTED,
        bg: crate::chat::c::PANEL,
    },
    IconSample {
        name: "mic-icon",
        reference: RefImage::Chat,
        crop: [737, 1154, 765, 1181],
        pos: (591.7, 925.0),
        size: 18.0,
        icon: "Mic",
        color: crate::chat::c::PRIMARY_TEXT,
        bg: crate::chat::c::PRIMARY_BG,
    },
];

fn render_sample(
    gpu: &mut SkiaGpu,
    surface: &mut skia_safe::Surface,
    s: &IconSample,
    stroke_width: f32,
    dx_dev: f32,
    dy_dev: f32,
    snap: bool,
    reference: &image::RgbaImage,
) -> Result<u64, String> {
    let [x0, y0, ..] = s.crop;
    let to_css = |v: i32| v as f32 / DPI;
    let mut x = s.pos.0 + dx_dev / DPI;
    let mut y = s.pos.1 + dy_dev / DPI;
    if snap {
        x = (x * DPI).round() / DPI;
        y = (y * DPI).round() / DPI;
    }
    {
        let canvas = surface.canvas();
        let mut p = Painter::new(canvas, DPI);
        p.clear(s.bg);
        p.icon_stroked(
            s.icon,
            x - to_css(x0),
            y - to_css(y0),
            s.size,
            stroke_width,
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

/// CPU 光栅渲染同一图标并与参考图比较（验证参考图的 SVG 光栅路径）。
fn render_cpu_sample(
    s: &IconSample,
    stroke_width: f32,
    dx_dev: f32,
    dy_dev: f32,
    snap: bool,
    reference: &image::RgbaImage,
) -> Result<u64, String> {
    let [x0, y0, x1, y1] = s.crop;
    let to_css = |v: i32| v as f32 / DPI;
    let mut x = s.pos.0 + dx_dev / DPI;
    let mut y = s.pos.1 + dy_dev / DPI;
    if snap {
        x = (x * DPI).round() / DPI;
        y = (y * DPI).round() / DPI;
    }
    let mut surface = skia_safe::surfaces::raster_n32_premul((x1 - x0, y1 - y0))
        .ok_or_else(|| "CPU raster surface 创建失败".to_string())?;
    {
        let canvas = surface.canvas();
        let mut p = Painter::new(canvas, DPI);
        p.clear(s.bg);
        p.icon_stroked(
            s.icon,
            x - to_css(x0),
            y - to_css(y0),
            s.size,
            stroke_width,
            s.color,
        );
    }
    let (w, h, pixels) = {
        let (w, h) = (surface.width(), surface.height());
        let info = skia_safe::ImageInfo::new(
            (w, h),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Premul,
            None,
        );
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        if !surface.read_pixels(&info, &mut pixels, (w * 4) as usize, (0, 0)) {
            return Err("CPU read_pixels 失败".into());
        }
        (w, h, pixels)
    };
    let actual = image::RgbaImage::from_raw(w as u32, h as u32, pixels)
        .ok_or_else(|| "CPU 读回尺寸不一致".to_string())?;
    Ok(crate::pxdiff::compare(&actual, reference, 0)
        .map_err(|e| format!("比较失败: {e}"))?
        .diff_pixels)
}

/// 图标参数扫描：先扫「吸附 × 描边宽度」，再对最优组合扫 ±0.5 设备像素原点。
pub fn sweep(out_txt: &Path) -> Result<(), String> {
    let mut gpu = SkiaGpu::new()?;
    let mut refs: HashMap<RefImage, image::RgbaImage> = HashMap::new();
    let mut lines: Vec<String> = Vec::new();
    for s in ICON_SAMPLES {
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
        let [x0, y0, x1, y1] = s.crop;
        let (tw, th) = (x1 - x0, y1 - y0);
        let reference =
            image::imageops::crop_imm(&img, x0 as u32, y0 as u32, tw as u32, th as u32).to_image();
        let mut surface = gpu.surface(tw, th)?;

        // 1) 吸附开关 × 描边宽度（原点不动）
        let mut width_grid: Vec<(u64, f32, bool)> = Vec::new();
        for snap in [true, false] {
            let mut row = String::new();
            for w_i in 0..=22 {
                let w = 1.50 + w_i as f32 * 0.025;
                let n = render_sample(&mut gpu, &mut surface, s, w, 0.0, 0.0, snap, &reference)?;
                width_grid.push((n, w, snap));
                row.push_str(&format!(" {n:4}"));
            }
            lines.push(format!(
                "{:<10} width 1.50..2.05 (snap={snap}):{row}",
                s.name
            ));
        }
        width_grid.sort_by(|a, b| a.0.cmp(&b.0));
        let (_, best_w, best_snap) = width_grid[0];

        // 2) 原点偏移（±0.5 设备像素，1/8 步长）+ 最优宽度
        let mut pos_grid: Vec<(u64, f32, f32)> = Vec::new();
        for dy_i in -4..=4 {
            let mut row = String::new();
            for dx_i in -4..=4 {
                let dx = dx_i as f32 * 0.125;
                let dy = dy_i as f32 * 0.125;
                let n = render_sample(
                    &mut gpu,
                    &mut surface,
                    s,
                    best_w,
                    dx,
                    dy,
                    best_snap,
                    &reference,
                )?;
                pos_grid.push((n, dx, dy));
                row.push_str(&format!(" {n:4}"));
            }
            lines.push(format!(
                "{:<10} pos dy={:+.3} (dx -0.5..+0.5):{row}",
                s.name,
                dy_i as f32 * 0.125
            ));
        }
        pos_grid.sort_by(|a, b| a.0.cmp(&b.0));
        let (best_n, best_dx, best_dy) = pos_grid[0];
        // 最佳参数下复核
        let base = render_sample(&mut gpu, &mut surface, s, 1.65, 0.0, 0.0, true, &reference)?;
        // 3) CPU 光栅（Skia raster surface）对照：验证「参考图的 SVG 是否走 CPU 光栅」
        let cpu = render_cpu_sample(s, 1.65, 0.0, 0.0, true, &reference)?;
        let cpu_raw = render_cpu_sample(s, 1.65, 0.0, 0.0, false, &reference)?;
        lines.push(format!(
            "{:<10} base(1.65,snap,0,0)={base}  best={best_n} @ width={best_w:.3} snap={best_snap} dx={best_dx:+.3} dy={best_dy:+.3}  cpu(snap)={cpu} cpu(raw)={cpu_raw}",
            s.name
        ));
    }
    if let Some(dir) = out_txt.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    std::fs::write(out_txt, lines.join("\n") + "\n")
        .map_err(|e| format!("扫描结果写入失败 {}: {e}", out_txt.display()))?;
    for line in &lines {
        if line.contains("base(") {
            println!("{line}");
        }
    }
    println!("[skia-icon-sweep] 结果已写入 {}", out_txt.display());
    Ok(())
}
