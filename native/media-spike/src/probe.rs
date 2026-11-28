//! Probe / thumbnail implementations and their comparison harness.
//!
//! D is deliberately about *cheapest*, not most complete: Media Foundation can
//! produce metadata + a first frame in-process with no extra binary, while the
//! ffprobe/ffmpeg CLIs pay process startup and a full distribution.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use anyhow::{anyhow, Context};
use egui::Color32;
use image::codecs::png::PngEncoder;
use image::{ImageEncoder, RgbaImage};
use serde::Serialize;

use crate::decode::ffmpeg::{ffprobe_json, ProbeMeta};
use crate::decode::{DecoderOptions, Frame, VideoDecoder};
use crate::stats::round3;

#[derive(Serialize, Clone, Debug, Default)]
pub struct ProbeReport {
    pub backend: String,
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    pub fps: f64,
    pub codec: String,
    pub pix_fmt: String,
    pub has_alpha: bool,
    pub open_ms: f64,
    pub first_frame_ms: f64,
    pub thumbnail_ms: f64,
    pub total_ms: f64,
    pub thumbnail_bytes: u64,
    pub thumbnail_path: Option<String>,
    pub thumbnail_width: u32,
    pub thumbnail_height: u32,
}

impl ProbeReport {
    pub fn summary(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

/// Media Foundation: open, read one frame, scale to <=640 px wide, encode PNG.
pub fn probe_mf(
    path: &Path,
    max_width: Option<u32>,
    thumbnail: Option<&Path>,
    dump_frame: Option<&Path>,
    thumb_max_width: u32,
) -> anyhow::Result<ProbeReport> {
    let total = Instant::now();
    let options = DecoderOptions {
        max_width,
        ..Default::default()
    };
    let open_started = Instant::now();
    let mut decoder = crate::decode::mf::MfDecoder::open(path, &options)?;
    let open_ms = open_started.elapsed().as_secs_f64() * 1000.0;
    let info = decoder.info().clone();
    let first_started = Instant::now();
    let frame = decoder
        .next_frame()?
        .ok_or_else(|| anyhow!("video has no decodable first frame"))?;
    let first_frame_ms = first_started.elapsed().as_secs_f64() * 1000.0;
    if let Some(path) = dump_frame {
        write_frame_png(&frame, path)?;
    }
    let (thumb_ms, bytes, size) = match thumbnail {
        Some(path) => {
            let started = Instant::now();
            let bytes = write_thumbnail(&frame, thumb_max_width, path)?;
            (
                started.elapsed().as_secs_f64() * 1000.0,
                bytes,
                image_size(path).unwrap_or((0, 0)),
            )
        }
        None => (0.0, 0, (0, 0)),
    };
    Ok(ProbeReport {
        backend: "mf".into(),
        path: path.display().to_string(),
        width: info.width,
        height: info.height,
        duration_ms: info.duration_ms,
        fps: info.fps,
        codec: info.codec,
        pix_fmt: "RGB32".into(),
        has_alpha: info.has_alpha,
        open_ms: round3(open_ms),
        first_frame_ms: round3(first_frame_ms),
        thumbnail_ms: round3(thumb_ms),
        total_ms: round3(total.elapsed().as_secs_f64() * 1000.0),
        thumbnail_bytes: bytes,
        thumbnail_path: thumbnail.map(|p| p.display().to_string()),
        thumbnail_width: size.0,
        thumbnail_height: size.1,
    })
}

/// ffprobe only: process startup + JSON parse. This is what a Rust port would
/// still need if it uses the ffmpeg family for metadata.
pub fn probe_ffprobe(
    path: &Path,
    ffprobe: &Path,
    thumb_max_width: u32,
) -> anyhow::Result<ProbeReport> {
    let total = Instant::now();
    let started = Instant::now();
    let meta = ffprobe_json(path, ffprobe)?;
    let probe_ms = started.elapsed().as_secs_f64() * 1000.0;
    Ok(report_from_meta(
        "ffprobe",
        path,
        &meta,
        probe_ms,
        total.elapsed().as_secs_f64() * 1000.0,
        thumb_max_width,
    ))
}

fn report_from_meta(
    backend: &str,
    path: &Path,
    meta: &ProbeMeta,
    open_ms: f64,
    total_ms: f64,
    _thumb_max_width: u32,
) -> ProbeReport {
    ProbeReport {
        backend: backend.into(),
        path: path.display().to_string(),
        width: meta.width,
        height: meta.height,
        duration_ms: meta.duration_ms,
        fps: meta.fps,
        codec: meta.codec.clone(),
        pix_fmt: meta.pix_fmt.clone(),
        has_alpha: meta.has_alpha,
        open_ms: round3(open_ms),
        first_frame_ms: 0.0,
        thumbnail_ms: 0.0,
        total_ms: round3(total_ms),
        ..Default::default()
    }
}

/// ffprobe metadata + `ffmpeg -frames:v 1` thumbnail, as a realistic CLI
/// pipeline a Rust port might ship.
pub fn probe_ffmpeg_thumb(
    path: &Path,
    ffmpeg: &Path,
    ffprobe: &Path,
    thumb_max_width: u32,
    thumbnail: &Path,
) -> anyhow::Result<ProbeReport> {
    let total = Instant::now();
    let started = Instant::now();
    let meta = ffprobe_json(path, ffprobe)?;
    let probe_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    let status = command(ffmpeg)
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            &format!("scale={thumb_max_width}:-2:flags=bilinear"),
        ])
        .arg(thumbnail)
        .status()
        .with_context(|| format!("spawn {}", ffmpeg.display()))?;
    if !status.success() {
        return Err(anyhow!("ffmpeg thumbnail extraction failed: {status}"));
    }
    let thumb_ms = started.elapsed().as_secs_f64() * 1000.0;
    let bytes = std::fs::metadata(thumbnail).map(|m| m.len()).unwrap_or(0);
    let size = image_size(thumbnail).unwrap_or((0, 0));
    let mut report = report_from_meta(
        "ffmpeg-cli+ffprobe",
        path,
        &meta,
        probe_ms,
        total.elapsed().as_secs_f64() * 1000.0,
        thumb_max_width,
    );
    report.first_frame_ms = round3(thumb_ms);
    report.thumbnail_ms = round3(thumb_ms);
    report.thumbnail_bytes = bytes;
    report.thumbnail_path = Some(thumbnail.display().to_string());
    report.thumbnail_width = size.0;
    report.thumbnail_height = size.1;
    Ok(report)
}

fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

pub fn write_frame_png(frame: &Frame, path: &Path) -> anyhow::Result<u64> {
    let image = frame_to_rgba_image(frame);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    image.save(path)?;
    Ok(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
}

pub fn write_thumbnail(frame: &Frame, max_width: u32, path: &Path) -> anyhow::Result<u64> {
    let image = frame_to_rgba_image(frame);
    let (width, height) = image.dimensions();
    let scale = (max_width as f64 / width as f64).min(1.0);
    let target_width = ((width as f64 * scale).round() as u32).max(1);
    let target_height = ((height as f64 * scale).round() as u32).max(1);
    let resized = if target_width == width && target_height == height {
        image
    } else {
        image::imageops::resize(
            &image,
            target_width,
            target_height,
            image::imageops::FilterType::Triangle,
        )
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    resized.save(path)?;
    Ok(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
}

/// Encode a premultiplied frame as straight RGBA PNG bytes (for screenshots).
pub fn frame_to_png_bytes(frame: &Frame) -> anyhow::Result<Vec<u8>> {
    let image = frame_to_rgba_image(frame);
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes).write_image(
        image.as_raw(),
        image.width(),
        image.height(),
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(bytes)
}

pub fn frame_to_rgba_image(frame: &Frame) -> RgbaImage {
    let mut raw = Vec::with_capacity(frame.pixels.len() * 4);
    for pixel in &frame.pixels {
        let [r, g, b, a] = pixel.to_srgba_unmultiplied();
        raw.extend_from_slice(&[r, g, b, a]);
    }
    RgbaImage::from_raw(frame.width, frame.height, raw).expect("frame dimensions match pixel count")
}

fn image_size(path: &Path) -> Option<(u32, u32)> {
    image::image_dimensions(path).ok()
}

pub fn colour_swatch(pixels: &[Color32]) -> [u8; 3] {
    let mut r = 0u64;
    let mut g = 0u64;
    let mut b = 0u64;
    for pixel in pixels.iter().step_by(97) {
        r += pixel.r() as u64;
        g += pixel.g() as u64;
        b += pixel.b() as u64;
    }
    let n = pixels.len().div_ceil(97).max(1) as u64;
    [(r / n) as u8, (g / n) as u8, (b / n) as u8]
}

/// Best-effort fallback thumbnail when MF cannot decode a file (e.g. VP9 alpha
/// WebM without the Windows codec package): use the ffmpeg CLI.
pub fn fallback_thumb(
    path: &Path,
    ffmpeg: &Path,
    thumbnail: &Path,
    max_width: u32,
) -> anyhow::Result<u64> {
    let status = command(ffmpeg)
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            &format!("scale={max_width}:-2:flags=bilinear"),
        ])
        .arg(thumbnail)
        .status()?;
    if !status.success() {
        return Err(anyhow!("ffmpeg thumbnail fallback failed"));
    }
    Ok(std::fs::metadata(thumbnail).map(|m| m.len()).unwrap_or(0))
}

/// Convenience for the CLI's `--probe` mode.
pub fn write_report(report: &ProbeReport, path: &Path) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, serde_json::to_vec_pretty(report)?)?;
    Ok(())
}

/// Keep the ffmpeg path type visible for callers that build a sibling ffprobe.
pub fn sibling_tool(ffmpeg: &Path, name: &str) -> PathBuf {
    ffmpeg
        .parent()
        .map(|parent| parent.join(format!("{name}.exe")))
        .unwrap_or_else(|| PathBuf::from(name))
}
