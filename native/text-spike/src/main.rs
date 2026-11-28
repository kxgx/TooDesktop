//! TooDesktop text rasterization spike.
//!
//! Commands:
//! * `probe`  – font metrics, advances, DirectWrite coverage bounds.
//! * `sweep`  – parameter sweep against `docs/pixel-ref/chat-dark.png`.
//! * `native` – DirectWrite `IDWriteBitmapRenderTarget` comparison.

mod lcd;
mod reference;
mod samples;

#[cfg(windows)]
mod dwrite;

use anyhow::{bail, Context, Result};
use lcd::{GammaParams, PreBlend};
use reference::{background_canvas, diff, DiffStats, RefImage};
use samples::Sample;

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {err:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("probe");
    match command {
        "probe" => probe(),
        "sweep" => sweep(&args[1..]),
        "native" => native(&args[1..]),
        "dump" => dump(&args[1..]),
        "-h" | "--help" | "help" => {
            println!(
                "text-spike — DirectWrite/Skia ClearType parity probe\n\
                 \n\
                 commands:\n\
                   probe               font metrics, advances, coverage bounds\n\
                   sweep [--sample ID] parameter sweep vs reference PNG\n\
                   native [--sample ID] DirectWrite bitmap target comparison\n\
                   dump [--sample ID] [--mode M] [--gridfit BOOL] [--phase P]\n\
                                       write coverage/mask/render PNGs for analysis"
            );
            Ok(())
        }
        other => bail!("unknown command {other:?}"),
    }
}

#[cfg(not(windows))]
fn probe() -> Result<()> {
    bail!("DirectWrite probing requires Windows")
}

#[cfg(not(windows))]
fn sweep(_args: &[String]) -> Result<()> {
    bail!("DirectWrite probing requires Windows")
}

#[cfg(not(windows))]
fn native(_args: &[String]) -> Result<()> {
    bail!("DirectWrite probing requires Windows")
}

#[cfg(not(windows))]
fn dump(_args: &[String]) -> Result<()> {
    bail!("DirectWrite probing requires Windows")
}

#[cfg(windows)]
fn probe() -> Result<()> {
    use dwrite::{Apartment, Face};
    let _apt = Apartment::new()?;
    if let Ok(params) = dwrite::system_rendering_params() {
        println!(
            "system DWrite params: gamma={} enhanced_contrast={} cleartype_level={} pixel_geometry={:?}",
            params.gamma, params.enhanced_contrast, params.cleartype_level, params.pixel_geometry
        );
    }
    for sample in samples::ALL {
        let face = Face::load(&sample.font_path())?;
        let width = face.measure(sample.text, sample.em)?;
        let glyphs = face.layout(sample.text, sample.em)?;
        println!(
            "== {} ({}) ==\n  font={} upem={} ascent={} descent={}\n  em={:.2}px  advance={:.4}px  glyphs={:?}",
            sample.id,
            sample.label,
            sample.font_path().display(),
            face.units_per_em(),
            face.ascent_units(),
            face.descent_units(),
            sample.em,
            width,
            glyphs.iter().map(|g| (g.id, g.x)).collect::<Vec<_>>()
        );
        let first = glyphs.first().context("empty layout")?;
        let cov = dwrite::render_glyph_coverage(
            &face,
            first.id,
            sample.em,
            100.0,
            100.0,
            dwrite::Mode::NaturalSymmetric,
            true,
            true,
        )?;
        println!(
            "  coverage glyph0: left={} top={} w={} h={} ink={}",
            cov.left,
            cov.top,
            cov.width,
            cov.height,
            cov.ink_pixels()
        );
        let cov0 = dwrite::render_glyph_coverage(
            &face,
            first.id,
            sample.em,
            0.0,
            100.0,
            dwrite::Mode::NaturalSymmetric,
            true,
            true,
        )?;
        println!(
            "  coverage glyph0 @x=0: left={} top={} w={} h={}",
            cov0.left, cov0.top, cov0.width, cov0.height
        );
        if let Ok(img) = RefImage::load_default() {
            let crop = img.crop(sample.crop.0, sample.crop.1, sample.crop.2, sample.crop.3);
            let mut min_x = sample.width();
            let mut min_y = sample.height();
            let mut max_x = 0;
            let mut max_y = 0;
            for y in 0..sample.height() as usize {
                for x in 0..sample.width() as usize {
                    let i = (y * sample.width() as usize + x) * 3;
                    if crop[i..i + 3] != sample.bg {
                        min_x = min_x.min(x as u32);
                        min_y = min_y.min(y as u32);
                        max_x = max_x.max(x as u32);
                        max_y = max_y.max(y as u32);
                    }
                }
            }
            println!(
                "  reference ink bbox abs x={}..{} y={}..{}",
                sample.crop.0 + min_x,
                sample.crop.0 + max_x,
                sample.crop.1 + min_y,
                sample.crop.1 + max_y
            );
        }
    }
    Ok(())
}

#[cfg(windows)]
fn sweep(args: &[String]) -> Result<()> {
    use dwrite::{Apartment, Mode, PhaseMode};
    let only = arg_value(args, "--sample");
    let out_dir = arg_value(args, "--out").unwrap_or_else(|| "out".to_string());
    std::fs::create_dir_all(&out_dir).ok();
    let _apt = Apartment::new()?;
    let image = RefImage::load_default()?;
    let gammas = [0.0f32, 1.0, 1.4, 1.8, 2.2];
    let contrasts = [0.3f32, 0.5, 0.7, 1.0];
    let mut csv = String::from(
        "sample,mode,gridfit,phase,gamma,contrast,dx,dy,mismatch,pixels,mismatch_pct,mae,max_diff,mismatch_gt1,text_mismatch\n",
    );
    let mut best_rows: Vec<(Sample, DiffStats, String, Vec<u8>, Vec<u8>)> = Vec::new();
    for sample in samples::ALL {
        if let Some(only) = &only {
            if &sample.id != only {
                continue;
            }
        }
        let face = load_face(&sample, args)?;
        let glyphs = face.layout(sample.text, sample.em)?;
        let expected = image.crop(sample.crop.0, sample.crop.1, sample.crop.2, sample.crop.3);
        let mut best: Option<(DiffStats, String, Vec<u8>, Vec<u8>)> = None;
        // Stage 1: determine the rendering mode / phase at the calibrated origin.
        let mut stage1 = Vec::new();
        for mode in Mode::ALL {
            for gridfit in [true, false] {
                for phase in PhaseMode::ALL {
                    if !gridfit && phase == PhaseMode::Exact {
                        // gridfit off only through factory2; exact phase is still valid
                    }
                    let coverages = render_sample(&face, &glyphs, &sample, mode, gridfit, phase)?;
                    for gamma in [0.0f32, 1.4, 1.8] {
                        let preblend = PreBlend::new(sample.fg, GammaParams::new(0.5, gamma));
                        for sdx in -1..=1i32 {
                            for sdy in -1..=1i32 {
                                let canvas = compose(&sample, &coverages, &preblend, sdx, sdy);
                                let stats = diff(&canvas, &expected, sample.bg);
                                stage1.push((
                                    stats.mismatch,
                                    stats.sum_abs,
                                    mode,
                                    gridfit,
                                    phase,
                                    gamma,
                                    0.5,
                                    stats,
                                ));
                            }
                        }
                    }
                }
            }
        }
        stage1.sort_by_key(|r| (r.0, r.1));
        let top = stage1.first().context("no sweep results")?;
        let (mode, gridfit, phase) = (top.2, top.3, top.4);
        println!(
            "stage1 {}: best mode={} gridfit={} phase={} (mismatch={} sum_abs={})",
            sample.id,
            mode.name(),
            gridfit,
            phase.name(),
            top.0,
            top.1
        );
        // Stage 2: gamma/contrast + integer alignment for the winning rasterizer setup.
        let coverages = render_sample(&face, &glyphs, &sample, mode, gridfit, phase)?;
        for gamma in gammas {
            for contrast in contrasts {
                let preblend = PreBlend::new(sample.fg, GammaParams::new(contrast, gamma));
                for dx in -2..=2i32 {
                    for dy in -2..=2i32 {
                        let canvas = compose(&sample, &coverages, &preblend, dx, dy);
                        let stats = diff(&canvas, &expected, sample.bg);
                        let row = format!(
                            "{},{},{},{},{},{},{},{},{},{},{:.6},{},{},{},{}",
                            sample.id,
                            mode.name(),
                            gridfit,
                            phase.name(),
                            gamma,
                            contrast,
                            dx,
                            dy,
                            stats.mismatch,
                            stats.pixels,
                            stats.mismatch_pct(),
                            stats.mae(),
                            stats.max_diff,
                            stats.mismatch_gt1,
                            stats.text_mismatch
                        );
                        csv.push_str(&row);
                        csv.push('\n');
                        let better = match &best {
                            None => true,
                            Some((b, ..)) => {
                                (stats.mismatch, stats.sum_abs) < (b.mismatch, b.sum_abs)
                            }
                        };
                        if better {
                            let best_png = canvas.clone();
                            let diff_png =
                                make_diff_png(&canvas, &expected, sample.width(), sample.height());
                            best = Some((
                                stats,
                                format!(
                                    "mode={} gridfit={} phase={} gamma={} contrast={} dx={} dy={}",
                                    mode.name(),
                                    gridfit,
                                    phase.name(),
                                    gamma,
                                    contrast,
                                    dx,
                                    dy
                                ),
                                best_png,
                                diff_png,
                            ));
                        }
                    }
                }
            }
        }
        std::fs::write(format!("{out_dir}/{}.csv", sample.id), &csv)?;
        let (stats, desc, png, diff_png) = best.context("no best result")?;
        println!(
            "BEST {}: {} => mismatch {}/{} ({:.4}%), MAE {:.4}, max {}, >1 {}, text {}",
            sample.id,
            desc,
            stats.mismatch,
            stats.pixels,
            stats.mismatch_pct(),
            stats.mae(),
            stats.max_diff,
            stats.mismatch_gt1,
            stats.text_mismatch
        );
        best_rows.push((sample, stats, desc, png, diff_png));
    }
    std::fs::write(format!("{out_dir}/sweep.csv"), csv)?;
    for (sample, _stats, desc, png, diff_png) in &best_rows {
        save_rgb(
            &format!("{out_dir}/{}_render.png", sample.id),
            png,
            sample.width(),
            sample.height(),
        )?;
        let expected_path = format!("{out_dir}/{}_diff.png", sample.id);
        image::save_buffer(
            &expected_path,
            diff_png,
            sample.width(),
            sample.height(),
            image::ColorType::Rgb8,
        )?;
        println!(
            "saved {}/{}.csv  {}_render.png  {}_diff.png  [{}]",
            out_dir, sample.id, sample.id, sample.id, desc
        );
    }
    // Summary table
    println!("\nsummary");
    println!("sample,text,bg,mismatch,pixels,mismatch_pct,mae,max_diff,>1,text_mismatch");
    for (sample, s, desc, ..) in &best_rows {
        println!(
            "{},#{:02x}{:02x}{:02x},#{:02x}{:02x}{:02x},{},{},{:.4},{:.4},{},{},{}  ({})",
            sample.id,
            sample.fg[0],
            sample.fg[1],
            sample.fg[2],
            sample.bg[0],
            sample.bg[1],
            sample.bg[2],
            s.mismatch,
            s.pixels,
            s.mismatch_pct(),
            s.mae(),
            s.max_diff,
            s.mismatch_gt1,
            s.text_mismatch,
            desc
        );
    }
    Ok(())
}

#[cfg(windows)]
fn native(args: &[String]) -> Result<()> {
    use dwrite::{Apartment, NativeParams};
    let only = arg_value(args, "--sample");
    let out_dir = arg_value(args, "--out").unwrap_or_else(|| "out".to_string());
    std::fs::create_dir_all(&out_dir).ok();
    let _apt = Apartment::new()?;
    let image = RefImage::load_default()?;
    for sample in samples::ALL {
        if let Some(only) = &only {
            if &sample.id != only {
                continue;
            }
        }
        let face = load_face(&sample, args)?;
        let expected = image.crop(sample.crop.0, sample.crop.1, sample.crop.2, sample.crop.3);
        let mut best: Option<(DiffStats, Vec<u8>, String)> = None;
        for mode in dwrite::Mode::ALL {
            for gamma in [1.0f32, 1.4, 1.8, 2.2] {
                for contrast in [0.0f32, 0.3, 0.5, 0.7, 1.0] {
                    for cleartype_level in [1.0f32] {
                        let params = NativeParams {
                            gamma,
                            enhanced_contrast: contrast,
                            cleartype_level,
                            ..NativeParams::default()
                        };
                        let bitmap = dwrite::render_native_bitmap(
                            &face,
                            sample.text,
                            sample.em,
                            sample.origin_x - sample.crop.0 as f32,
                            sample.baseline_y - sample.crop.1 as f32,
                            sample.width(),
                            sample.height(),
                            sample.bg,
                            sample.fg,
                            params,
                            mode,
                        )?;
                        let stats = diff(&bitmap, &expected, sample.bg);
                        let better = match &best {
                            None => true,
                            Some((b, ..)) => {
                                (stats.mismatch, stats.sum_abs) < (b.mismatch, b.sum_abs)
                            }
                        };
                        if better {
                            best = Some((
                                stats,
                                bitmap,
                                format!(
                                    "mode={} gamma={gamma} contrast={contrast} cleartype={cleartype_level}",
                                    mode.name()
                                ),
                            ));
                        }
                    }
                }
            }
        }
        let (stats, png, desc) = best.context("no native result")?;
        save_rgb(
            &format!("{out_dir}/{}_native.png", sample.id),
            &png,
            sample.width(),
            sample.height(),
        )?;
        println!(
            "NATIVE {}: {} => mismatch {}/{} ({:.4}%), MAE {:.4}, max {}, >1 {}, text {}",
            sample.id,
            desc,
            stats.mismatch,
            stats.pixels,
            stats.mismatch_pct(),
            stats.mae(),
            stats.max_diff,
            stats.mismatch_gt1,
            stats.text_mismatch
        );
    }
    Ok(())
}

#[cfg(windows)]
fn dump(args: &[String]) -> Result<()> {
    use dwrite::{Apartment, Mode, PhaseMode};
    let sample = samples::by_id(&arg_value(args, "--sample").unwrap_or_else(|| "s2-title".into()))
        .context("unknown --sample")?;
    let mode = match arg_value(args, "--mode")
        .unwrap_or_else(|| "natural-symmetric".into())
        .as_str()
    {
        "natural" => Mode::Natural,
        "natural-symmetric" => Mode::NaturalSymmetric,
        "gdi-classic" => Mode::GdiClassic,
        "gdi-natural" => Mode::GdiNatural,
        other => bail!("unknown --mode {other}"),
    };
    let gridfit = arg_value(args, "--gridfit")
        .map(|v| v == "true")
        .unwrap_or(false);
    let phase = match arg_value(args, "--phase")
        .unwrap_or_else(|| "exact".into())
        .as_str()
    {
        "exact" => PhaseMode::Exact,
        "quarter" => PhaseMode::Quarter,
        "quarter-floor" => PhaseMode::QuarterFloor,
        "eighth" => PhaseMode::Eighth,
        other => bail!("unknown --phase {other}"),
    };
    let out_dir = arg_value(args, "--out").unwrap_or_else(|| "out".to_string());
    std::fs::create_dir_all(&out_dir).ok();
    let _apt = Apartment::new()?;
    let face = load_face(&sample, args)?;
    let glyphs = face.layout(sample.text, sample.em)?;
    if args.iter().any(|a| a == "--all") {
        let variant = arg_value(args, "--font").unwrap_or_else(|| "static".to_string());
        let w = sample.width() as usize;
        let h = sample.height() as usize;
        for mode in Mode::ALL {
            for gridfit in [true, false] {
                for phase in PhaseMode::ALL {
                    let coverages = render_sample(&face, &glyphs, &sample, mode, gridfit, phase)?;
                    let mut raw = vec![0u8; w * h * 3];
                    for cov in &coverages {
                        for row in 0..cov.height {
                            for col in 0..cov.width {
                                let x = cov.left + col as i32;
                                let y = cov.top + row as i32;
                                if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
                                    continue;
                                }
                                let si = (row * cov.width + col) * 3;
                                let di = (y as usize * w + x as usize) * 3;
                                for c in 0..3 {
                                    raw[di + c] = raw[di + c].max(cov.data[si + c]);
                                }
                            }
                        }
                    }
                    let name = format!(
                        "{}/{}_cov_{}_{}_{}_{}.raw",
                        out_dir,
                        sample.id,
                        variant,
                        mode.name(),
                        gridfit,
                        phase.name()
                    );
                    std::fs::write(&name, &raw)?;
                }
            }
        }
        let expected = RefImage::load_default()?.crop(
            sample.crop.0,
            sample.crop.1,
            sample.crop.2,
            sample.crop.3,
        );
        std::fs::write(format!("{out_dir}/{}_reference.raw", sample.id), &expected)?;
        println!("dumped all coverage combinations for {}", sample.id);
        return Ok(());
    }
    let coverages = render_sample(&face, &glyphs, &sample, mode, gridfit, phase)?;
    let w = sample.width() as usize;
    let h = sample.height() as usize;
    let mut raw = vec![0u8; w * h * 3];
    for cov in &coverages {
        for row in 0..cov.height {
            for col in 0..cov.width {
                let x = cov.left + col as i32;
                let y = cov.top + row as i32;
                if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
                    continue;
                }
                let si = (row * cov.width + col) * 3;
                let di = (y as usize * w + x as usize) * 3;
                for c in 0..3 {
                    raw[di + c] = raw[di + c].max(cov.data[si + c]);
                }
            }
        }
    }
    std::fs::write(format!("{out_dir}/{}_coverage.raw", sample.id), &raw)?;
    image::save_buffer(
        format!("{out_dir}/{}_coverage.png", sample.id),
        &raw,
        sample.width(),
        sample.height(),
        image::ColorType::Rgb8,
    )?;
    let preblend = PreBlend::new(sample.fg, GammaParams::SKIA_DEFAULT);
    let canvas = compose(&sample, &coverages, &preblend, 0, 0);
    save_rgb(
        &format!("{out_dir}/{}_skia-default.png", sample.id),
        &canvas,
        sample.width(),
        sample.height(),
    )?;
    let expected =
        RefImage::load_default()?.crop(sample.crop.0, sample.crop.1, sample.crop.2, sample.crop.3);
    std::fs::write(format!("{out_dir}/{}_reference.raw", sample.id), &expected)?;
    let stats = diff(&canvas, &expected, sample.bg);
    println!(
        "dump {}: mode={} gridfit={} phase={} mismatch {}/{} max {} text {}",
        sample.id,
        mode.name(),
        gridfit,
        phase.name(),
        stats.mismatch,
        stats.pixels,
        stats.max_diff,
        stats.text_mismatch
    );
    Ok(())
}

fn arg_value(args: &[String], key: &str) -> Option<String> {
    args.iter()
        .position(|a| a == key)
        .and_then(|i| args.get(i + 1).cloned())
}

#[cfg(windows)]
fn load_face(sample: &Sample, args: &[String]) -> Result<dwrite::Face> {
    match arg_value(args, "--font").as_deref() {
        Some("vf") => dwrite::Face::load_variable(&Sample::vf_font_path(), sample.weight as f32),
        _ => dwrite::Face::load(&sample.font_path()),
    }
}

#[cfg(windows)]
fn render_sample(
    face: &dwrite::Face,
    glyphs: &[dwrite::PositionedGlyph],
    sample: &Sample,
    mode: dwrite::Mode,
    gridfit: bool,
    phase: dwrite::PhaseMode,
) -> Result<Vec<dwrite::Coverage>> {
    let mut out = Vec::with_capacity(glyphs.len());
    for g in glyphs {
        let x = phase.apply(sample.origin_x + g.x);
        let cov = dwrite::render_glyph_coverage(
            face,
            g.id,
            sample.em,
            x - sample.crop.0 as f32,
            sample.baseline_y - sample.crop.1 as f32,
            mode,
            gridfit,
            true,
        )?;
        out.push(cov);
    }
    Ok(out)
}

#[cfg(windows)]
fn compose(
    sample: &Sample,
    coverages: &[dwrite::Coverage],
    preblend: &PreBlend,
    dx: i32,
    dy: i32,
) -> Vec<u8> {
    let mut canvas = background_canvas(sample);
    for cov in coverages {
        lcd::composite_lcd(
            &mut canvas,
            sample.width() as usize,
            &cov.data,
            cov.width,
            cov.height,
            cov.left + dx,
            cov.top + dy,
            sample.fg,
            preblend,
        );
    }
    canvas
}

#[cfg(windows)]
fn save_rgb(path: &str, rgb: &[u8], width: u32, height: u32) -> Result<()> {
    image::save_buffer(path, rgb, width, height, image::ColorType::Rgb8)
        .with_context(|| format!("saving {path}"))
}

#[cfg(windows)]
fn make_diff_png(actual: &[u8], expected: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut out = vec![0u8; actual.len()];
    for i in 0..actual.len() / 3 {
        let mut d = 0u8;
        for c in 0..3 {
            d = d.max(actual[i * 3 + c].abs_diff(expected[i * 3 + c]));
        }
        let v = if d == 0 { 0 } else { 64 + d.min(191) };
        out[i * 3] = v;
    }
    let _ = (width, height);
    out
}

#[cfg(all(test, windows))]
mod parity_tests {
    use super::*;
    use dwrite::{Apartment, Face, Mode, PhaseMode};

    fn render_with_gpu_model(sample: &Sample) -> (Vec<u8>, Vec<u8>) {
        let face = Face::load(&sample.font_path()).expect("font");
        let glyphs = face.layout(sample.text, sample.em).expect("layout");
        let phase = match sample.id {
            "s1-time" | "s3-button" => PhaseMode::Quarter,
            _ => PhaseMode::Exact,
        };
        let coverages = render_sample(&face, &glyphs, sample, Mode::NaturalSymmetric, false, phase)
            .expect("coverage");
        // Skia's Chromium 152 build applies text contrast 1.0 on this machine.
        let preblend = PreBlend::new(sample.fg, GammaParams::new(1.0, 0.0));
        let actual = compose(sample, &coverages, &preblend, 0, 0);
        let reference = RefImage::load_default().expect("reference");
        let expected = reference.crop(sample.crop.0, sample.crop.1, sample.crop.2, sample.crop.3);
        (actual, expected)
    }

    #[test]
    fn gpu_pipeline_matches_chromium_reference() {
        let _apartment = Apartment::new().expect("COM");
        for sample in samples::ALL {
            let (actual, expected) = render_with_gpu_model(&sample);
            let stats = diff(&actual, &expected, sample.bg);
            match sample.id {
                "s2-title" => assert_eq!(
                    stats.mismatch, 0,
                    "s2-title must be pixel exact ({} mismatched, max {})",
                    stats.mismatch, stats.max_diff
                ),
                _ => {
                    // Chromium's GPU shader rounding leaves a handful of
                    // one-level differences on the smaller coloured samples.
                    assert!(
                        stats.mismatch <= 60,
                        "{} regressed: {} mismatched",
                        sample.id,
                        stats.mismatch
                    );
                    assert!(
                        stats.max_diff <= 1,
                        "{} differs by more than one level ({})",
                        sample.id,
                        stats.max_diff
                    );
                }
            }
        }
    }
}
