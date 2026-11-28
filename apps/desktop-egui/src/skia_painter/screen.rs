//! 离屏整屏渲染与像素验收（`--skia-screen <out.png> [--screen <id>]`）。
//!
//! 与 `--skia-card` 的区别：卡片只重画**若干代表图元区域**；这里用同一份屏幕绘制代码
//! （[`crate::screens::ScreenDef::skia`]）渲染**整屏** 2000×1250，再与 `docs/pixel-ref/`
//! 的同屏参考图做**容差 0** 的逐像素比较，供逐屏迁移迭代使用（不需要开窗口，秒级）。
//!
//! 最终验收仍以窗口截图为准（`--screenshot`，见 `docs/pixel-ref/settings-models-skia-report.md`）；
//! 本工具是同一份 Skia 绘制命令在离屏 GPU surface 上的确定性输出，用于快速迭代与回归。

use std::path::{Path, PathBuf};

use super::gpu::{self, SkiaGpu};
use super::live::ScreenDraw;
use super::painter::Painter;
use crate::screens::ScreenDef;

/// 125% DPI：逻辑 CSS 像素 → 设备像素（与参考图一致）。
pub const DPI: f32 = 1.25;
/// 整屏设备像素（1600×1000 CSS @125%）。
pub const WIDTH: i32 = 2000;
pub const HEIGHT: i32 = 1250;

/// 单屏验收基线：差异像素占整屏 ≤ 0.52%（`docs/pixel-baseline.md`）。
pub const DIFF_BUDGET: f64 = 0.0052;

/// 整屏渲染 + 比较结果。
#[derive(Debug, Clone)]
pub struct ScreenReport {
    pub png: PathBuf,
    pub diff_png: Option<PathBuf>,
    pub width: i32,
    pub height: i32,
    pub diff_pixels: u64,
    pub total_pixels: u64,
    pub diff_ratio: f64,
    pub max_channel_delta: u8,
    pub bbox: Option<[u32; 4]>,
    pub render_ms: f64,
}

impl ScreenReport {
    /// 是否满足 `docs/pixel-baseline.md` 的单屏基线（≤0.52%）。
    pub fn within_baseline(&self) -> bool {
        self.diff_ratio <= DIFF_BUDGET
    }
}

/// 用 Skia GPU 离屏渲染 `screen` 到 `out`，并与参考图（若有）逐像素比较。
pub fn run(out: &Path, screen: &ScreenDef) -> Result<ScreenReport, String> {
    let draw: ScreenDraw = screen.skia.ok_or_else(|| {
        format!(
            "屏幕 {} 尚未迁移到 Skia 画笔（--screen 换 settings-models）",
            screen.id
        )
    })?;
    let t0 = std::time::Instant::now();
    let mut gpu = SkiaGpu::new()?;
    let idle_mib = gpu::process_memory_mib().0;
    let mut surface = gpu.surface(WIDTH, HEIGHT)?;
    {
        let canvas = surface.canvas();
        let mut p = Painter::new(canvas, DPI);
        draw(&mut p);
    }
    gpu.flush();
    let (w, h, pixels) = gpu::read_rgba(&mut surface)?;
    let render_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let (rss_mib, peak_mib) = gpu::process_memory_mib();
    gpu::write_png(out, w, h, &pixels)?;
    let actual = image::RgbaImage::from_raw(w as u32, h as u32, pixels)
        .ok_or_else(|| "RGBA 缓冲区尺寸与画布不一致".to_string())?;

    let Some(reference) = screen.reference else {
        return Ok(ScreenReport {
            png: out.to_path_buf(),
            diff_png: None,
            width: w,
            height: h,
            diff_pixels: 0,
            total_pixels: (w as u64) * (h as u64),
            diff_ratio: 0.0,
            max_channel_delta: 0,
            bbox: None,
            render_ms,
        });
    };
    let reference_path = repo_root().join(reference);
    let expected = image::open(&reference_path)
        .map_err(|e| format!("读取参考图失败 {}: {e}", reference_path.display()))?
        .to_rgba8();
    if expected.dimensions() != actual.dimensions() {
        return Err(format!(
            "参考图尺寸 {:?} 与渲染尺寸 {:?} 不一致",
            expected.dimensions(),
            actual.dimensions()
        ));
    }
    let stats = crate::pxdiff::compare(&actual, &expected, 0)
        .map_err(|e| format!("逐像素比较失败: {e}"))?;
    let diff_png = sibling_path(out, "-diff");
    let heatmap = crate::pxdiff::render_heatmap(&actual, &expected, 0)
        .map_err(|e| format!("热力图生成失败: {e}"))?;
    heatmap
        .save(&diff_png)
        .map_err(|e| format!("热力图写入失败 {}: {e}", diff_png.display()))?;

    println!(
        "[skia-screen] {} 渲染 {}x{}，{render_ms:.1} ms（工作集 {rss_mib:.1} MiB / 峰值 {peak_mib:.1} MiB，空闲 {idle_mib:.1} MiB）→ {}",
        screen.id,
        w,
        h,
        out.display()
    );
    println!(
        "[skia-screen] pxdiff 容差 0：差异 {} / {}（{:.4}%），最大通道差 {}，包围盒 {}，基线 {:.2}% {}",
        stats.diff_pixels,
        stats.total_pixels,
        stats.diff_ratio * 100.0,
        stats.max_channel_delta,
        stats
            .bbox
            .map(|b| format!("({}, {})-({}, {})", b[0], b[1], b[2], b[3]))
            .unwrap_or_else(|| "无".into()),
        DIFF_BUDGET * 100.0,
        if stats.diff_ratio <= DIFF_BUDGET {
            "PASS"
        } else {
            "FAIL"
        }
    );
    println!(
        "[skia-screen] 热力图 {}（参照 {}",
        diff_png.display(),
        reference
    );

    Ok(ScreenReport {
        png: out.to_path_buf(),
        diff_png: Some(diff_png),
        width: w,
        height: h,
        diff_pixels: stats.diff_pixels,
        total_pixels: stats.total_pixels,
        diff_ratio: stats.diff_ratio,
        max_channel_delta: stats.max_channel_delta,
        bbox: stats.bbox,
        render_ms,
    })
}

/// 仓库根目录（`apps/desktop-egui` 上两级）。
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sibling_path(base: &Path, suffix: &str) -> PathBuf {
    let stem = base
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "skia-screen".into());
    base.with_file_name(format!("{stem}{suffix}.png"))
}
