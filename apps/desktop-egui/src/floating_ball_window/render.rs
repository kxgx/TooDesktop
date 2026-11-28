//! 悬浮球窗口的 Skia 绘制与离屏像素验收。
//!
//! 球本体绘制与 `crate::floating_ball::draw_orb` 逐条一致（同一套常量/画笔/采样模式），
//! 只是因为屏绘制函数把球画在 1600×1000 画布的绝对坐标上、且清屏为不透明桌面色，
//! 这里把画布平移到球左上角并清成透明，得到真实窗口的 RGBA 帧。
//!
//! `--floatball-shot` 同时用同一台 GPU 画 2000×1250 的 `floating-ball` 整屏
//! （`floating_ball::draw`），裁出球区域，与「透明窗口帧按 `--shell` 合成」逐像素比较。

use std::sync::OnceLock;

use skia_safe::{
    AlphaType, ClipOp, Color, ColorType, Data, FilterMode, ImageInfo, MipmapMode, Paint, PaintCap,
    PaintStyle, PathBuilder, Point, Rect, SamplingOptions,
};

use crate::floating_ball::{self, c, ORB_SIZE, ORB_X, ORB_Y};
use crate::skia_painter::gpu::{self, SkiaGpu};
use crate::skia_painter::painter::Painter;

use super::ball_size_px;

/// 透明窗口帧（straight alpha RGBA，交给 PNG）。
#[derive(Debug, Clone)]
pub(crate) struct StraightFrame {
    pub width: u32,
    pub height: u32,
    pub straight: Vec<u8>,
}

/// 不透明屏幕裁剪（RGBA，premul == straight）。
#[derive(Debug, Clone)]
pub(crate) struct OpaqueFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// `--floatball-shot` 的三帧（+ CPU raster 对照帧）。
pub(crate) struct ShotFrames {
    pub window: StraightFrame,
    pub screen: OpaqueFrame,
    pub opaque_diff_pixels: u64,
    /// CPU raster 回退路径的透明帧（straight RGBA；仅对照，不是默认窗口路径）。
    pub raster: StraightFrame,
    /// GPU 窗口帧（BGRA premul）的 FNV-1a 指纹，用于与运行期共享渲染帧对比。
    pub window_hash: u64,
}

/// 真实窗口内容（BGRA premul，`UpdateLayeredWindow` 的 DIB 格式）。
#[derive(Debug, Clone)]
pub(crate) struct OrbFrame {
    pub width: u32,
    pub height: u32,
    pub bgra_premul: Vec<u8>,
}

// ---------------------------------------------------------------------------
// 球本体绘制（与 `floating_ball::draw_orb` 同一套指令，平移到窗口原点）
// ---------------------------------------------------------------------------

fn portrait() -> &'static (u32, u32, Vec<u8>) {
    static PORTRAIT: OnceLock<(u32, u32, Vec<u8>)> = OnceLock::new();
    PORTRAIT.get_or_init(|| {
        let img = image::load_from_memory(include_bytes!(
            "../../../../resources/branding/icon-256.png"
        ))
        .expect("原版品牌图 icon-256.png 必须可解码")
        .to_rgba8();
        let (w, h) = img.dimensions();
        (w, h, img.into_raw())
    })
}

fn draw_portrait(p: &mut Painter) {
    let (w, h, rgba) = portrait();
    let info = ImageInfo::new(
        (*w as i32, *h as i32),
        ColorType::RGBA8888,
        AlphaType::Unpremul,
        None,
    );
    let Some(image) =
        skia_safe::images::raster_from_data(&info, Data::new_copy(rgba), *w as usize * 4)
    else {
        return;
    };
    let dpi = p.dpi();
    let dst = Rect::from_xywh(
        (ORB_X + 6.0) * dpi,
        (ORB_Y + 6.0) * dpi,
        44.0 * dpi,
        44.0 * dpi,
    );
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    p.canvas().draw_image_rect_with_sampling_options(
        &image,
        None,
        dst,
        SamplingOptions::new(FilterMode::Linear, MipmapMode::Nearest),
        &paint,
    );
}

fn stroke_arc(
    p: &mut Painter,
    cx: f32,
    cy: f32,
    radius: f32,
    start_deg: f32,
    sweep_deg: f32,
    width: f32,
    color: egui::Color32,
    alpha: u8,
) {
    let dpi = p.dpi();
    let oval = Rect::from_ltrb(
        (cx - radius) * dpi,
        (cy - radius) * dpi,
        (cx + radius) * dpi,
        (cy + radius) * dpi,
    );
    let mut builder = PathBuilder::new();
    builder.arc_to(oval, start_deg, sweep_deg, true);
    let path = builder.detach();
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(width * dpi);
    paint.set_stroke_cap(PaintCap::Round);
    paint.set_color(Color::from_argb(alpha, color.r(), color.g(), color.b()));
    p.canvas().draw_path(&path, &paint);
}

fn draw_orb(p: &mut Painter) {
    let cx = ORB_X + ORB_SIZE / 2.0;
    let cy = ORB_Y + ORB_SIZE / 2.0;
    p.fill_circle(cx, cy, ORB_SIZE / 2.0, c::CANVAS);
    let dpi = p.dpi();
    let mut clip = PathBuilder::new();
    clip.add_circle(Point::new(cx * dpi, cy * dpi), 24.0 * dpi, None);
    let clip = clip.detach();
    p.canvas().save();
    p.canvas().clip_path(&clip, ClipOp::Intersect, true);
    draw_portrait(p);
    p.canvas().restore();
    let mut track = Paint::default();
    track.set_anti_alias(true);
    track.set_style(PaintStyle::Stroke);
    track.set_stroke_width(1.0 * p.dpi());
    let pink = c::PINK;
    track.set_color(Color::from_argb(61, pink.r(), pink.g(), pink.b()));
    p.canvas().draw_circle(
        Point::new(cx * p.dpi(), cy * p.dpi()),
        25.5 * p.dpi(),
        &track,
    );
    stroke_arc(p, cx, cy, 25.5, 278.615, 40.447, 1.3, c::BLUE, 166);
}

/// 把球画在窗口 (0,0)-(56,56) 的透明/指定底色画布上。
pub(crate) fn draw_orb_window(
    canvas: &skia_safe::Canvas,
    dpi: f32,
    background: Option<egui::Color32>,
) {
    match background {
        Some(color) => {
            canvas.clear(Color::from_argb(color.a(), color.r(), color.g(), color.b()));
        }
        None => {
            canvas.clear(Color::TRANSPARENT);
        }
    }
    let mut p = Painter::new(canvas, dpi);
    p.canvas().save();
    p.canvas().translate((-ORB_X * dpi, -ORB_Y * dpi));
    draw_orb(&mut p);
    p.canvas().restore();
}

// ---------------------------------------------------------------------------
// 真实窗口渲染（BGRA premul）
// ---------------------------------------------------------------------------

/// 窗口渲染器：默认 **共享主窗口 Skia 上下文**（不新建 WGL/Ganesh 上下文）。
///
/// 2026-11-29 空闲内存专项：独立悬浮球窗口原来在窗口线程里常驻一个 WGL 上下文 +
/// Ganesh `DirectContext`（GPU 驱动为这个 70×70 的球常驻约 22 MiB 工作集 / 36 MiB
/// 私有内存）。现在把「渲染一帧」的请求交给主窗口渲染线程，在**同一个** Ganesh
/// `DirectContext` 上离屏渲染（[`super::OrbBridge`]），像素仍来自 GPU 光栅路径。
///
/// 开关（诊断/回滚）：
/// - `TOO_FLOATBALL_GPU=1`：恢复旧行为（窗口线程常驻 GPU 上下文）；
/// - `TOO_FLOATBALL_RASTER=1`：强制 CPU raster（无 WGL 环境/主窗口长期不渲染时的回退）。
pub(crate) enum OrbRenderer {
    /// 共享主窗口的 Ganesh 上下文（默认）。
    Shared,
    /// 常驻 GPU 上下文（旧行为；`TOO_FLOATBALL_GPU=1`）；`None` = 已失败并切到 raster。
    Gpu(Option<SkiaGpu>),
    /// CPU raster 回退（`TOO_FLOATBALL_RASTER=1` 或 GPU 不可用）。
    Raster,
}

impl OrbRenderer {
    pub(crate) fn new() -> Self {
        if crate::mem_profile::flag("TOO_FLOATBALL_RASTER") {
            crate::mem_profile::log(
                "floatball OrbRenderer CPU raster (forced by TOO_FLOATBALL_RASTER)",
            );
            return Self::Raster;
        }
        if crate::mem_profile::flag("TOO_FLOATBALL_GPU") {
            crate::mem_profile::log("floatball OrbRenderer GPU init begin (persistent)");
            match SkiaGpu::new() {
                Ok(gpu) => {
                    crate::mem_profile::log("floatball OrbRenderer GPU ready (persistent)");
                    return Self::Gpu(Some(gpu));
                }
                Err(error) => {
                    eprintln!("[floatball] GPU Skia 不可用，窗口回退 CPU raster: {error}");
                    return Self::Raster;
                }
            }
        }
        crate::mem_profile::log(
            "floatball OrbRenderer shared main Skia context (no extra GL context)",
        );
        Self::Shared
    }

    /// 按当前 DPI 渲染一帧（透明底）。
    ///
    /// `bridge` 只用于 [`Self::Shared`]：把渲染请求送到主窗口渲染线程并等待像素回传。
    pub(crate) fn render(
        &mut self,
        scale: f64,
        bridge: &super::OrbBridge,
    ) -> Result<OrbFrame, String> {
        let dpi = scale as f32;
        let size = ball_size_px(scale);
        let frame = match self {
            Self::Shared => match bridge.request(scale) {
                Ok(frame) => frame,
                Err(error) => {
                    // 主窗口隐藏/最小化时不跑 `ui`：本帧回退 CPU raster，下一次可见时自动恢复。
                    eprintln!("[floatball] 共享 Skia 渲染不可用（{error}），本帧回退 CPU raster");
                    render_raster_frame(size, dpi)?
                }
            },
            Self::Gpu(gpu) => match gpu.as_mut() {
                Some(context) => match render_gpu_frame(context, size, dpi) {
                    Ok(frame) => frame,
                    Err(error) => {
                        eprintln!("[floatball] GPU 帧渲染失败，回退 CPU raster: {error}");
                        *self = Self::Raster;
                        render_raster_frame(size, dpi)?
                    }
                },
                None => render_raster_frame(size, dpi)?,
            },
            Self::Raster => render_raster_frame(size, dpi)?,
        };
        static FIRST_RENDER: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(true);
        if FIRST_RENDER.swap(false, std::sync::atomic::Ordering::Relaxed) {
            let mode = match self {
                Self::Shared => "GPU shared-main-context",
                Self::Gpu(_) => "GPU persistent",
                Self::Raster => "raster",
            };
            crate::mem_profile::log(&format!(
                "floatball first frame rendered ({mode} {}x{})",
                frame.width, frame.height
            ));
        }
        if crate::mem_profile::enabled() {
            eprintln!(
                "[mem] floatball frame {}x{} fnv=0x{:016x}",
                frame.width,
                frame.height,
                frame_hash(&frame)
            );
        }
        Ok(frame)
    }
}

fn render_gpu_frame(gpu: &mut SkiaGpu, size: i32, dpi: f32) -> Result<OrbFrame, String> {
    let mut surface = gpu.surface(size, size)?;
    draw_orb_window(surface.canvas(), dpi, None);
    gpu.flush();
    let (width, height, rgba_premul) = gpu::read_rgba(&mut surface)?;
    Ok(OrbFrame {
        width: width as u32,
        height: height as u32,
        bgra_premul: rgba_premul_to_bgra(&rgba_premul),
    })
}

/// RGBA premultiplied → BGRA premultiplied（`UpdateLayeredWindow` 的 DIB 格式）。
pub(crate) fn rgba_premul_to_bgra(rgba: &[u8]) -> Vec<u8> {
    let mut bgra = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        bgra.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    bgra
}

/// 悬浮球帧像素的 FNV-1a 指纹（诊断：比对"窗口线程实际拿到的帧"与 `--floatball-shot`
/// 的 GPU 窗口帧是否逐字节一致）。
pub(crate) fn frame_hash(frame: &OrbFrame) -> u64 {
    bytes_hash(&frame.bgra_premul)
}

pub(crate) fn bytes_hash(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn render_raster_frame(size: i32, dpi: f32) -> Result<OrbFrame, String> {
    let info = ImageInfo::new((size, size), ColorType::BGRA8888, AlphaType::Premul, None);
    let mut pixels = vec![0u8; (size * size * 4) as usize];
    let row_bytes = (size * 4) as usize;
    let props = gpu::surface_props();
    {
        let Some(mut surface) =
            skia_safe::surfaces::wrap_pixels(&info, &mut pixels, row_bytes, Some(&props))
        else {
            return Err(format!("Skia raster surface 创建失败（{size}×{size}）"));
        };
        draw_orb_window(surface.canvas(), dpi, None);
    }
    Ok(OrbFrame {
        width: size as u32,
        height: size as u32,
        bgra_premul: pixels,
    })
}

// ---------------------------------------------------------------------------
// --floatball-shot
// ---------------------------------------------------------------------------

/// 渲染窗口透明帧、屏幕裁剪帧，并返回不透明帧与屏幕裁剪的差异数。
pub(crate) fn render_shot_frames(dpi: f32, size: i32) -> Result<ShotFrames, String> {
    let mut gpu = SkiaGpu::new()?;

    let mut window_surface = gpu.surface(size, size)?;
    draw_orb_window(window_surface.canvas(), dpi, None);
    gpu.flush();
    let (window_w, window_h, window_premul) = gpu::read_rgba(&mut window_surface)?;
    drop(window_surface);

    let mut opaque_surface = gpu.surface(size, size)?;
    draw_orb_window(opaque_surface.canvas(), dpi, Some(c::SHELL));
    gpu.flush();
    let (opaque_w, opaque_h, opaque_pixels) = gpu::read_rgba(&mut opaque_surface)?;
    drop(opaque_surface);

    let mut screen_surface = gpu.surface(2000, 1250)?;
    {
        let mut painter = Painter::new(screen_surface.canvas(), dpi);
        floating_ball::draw(&mut painter);
    }
    gpu.flush();
    let (screen_w, screen_h, screen_pixels) = gpu::read_rgba(&mut screen_surface)?;
    drop(screen_surface);

    if (window_w, window_h) != (opaque_w, opaque_h) {
        return Err("窗口帧尺寸不一致".into());
    }
    if (screen_w, screen_h) != (2000, 1250) {
        return Err(format!("整屏尺寸异常: {screen_w}×{screen_h}"));
    }
    let crop_x = (ORB_X * dpi).round() as i32;
    let crop_y = (ORB_Y * dpi).round() as i32;
    let screen_crop = crop_rgba(&screen_pixels, screen_w, crop_x, crop_y, window_w, window_h)?;
    let opaque_diff_pixels = count_diff(
        &opaque_pixels,
        &screen_crop,
        window_w as u32,
        window_h as u32,
        0,
    );

    let straight = rgba_premul_to_straight(&window_premul);
    let window_hash = bytes_hash(&rgba_premul_to_bgra(&window_premul));

    // CPU raster 对照（GPU 不可用时的回退路径；用于量化它与 GPU 屏幕裁剪的 AA 差异）。
    // 用同一套绘制指令 + 同一 `SurfaceProps` 光栅，量化它与 GPU 屏幕裁剪的 AA 差异。
    let raster_frame = render_raster_frame(size, dpi)?;
    let raster_rgba = bgra_premul_to_rgba(&raster_frame.bgra_premul);
    let raster_straight = rgba_premul_to_straight(&raster_rgba);

    Ok(ShotFrames {
        window: StraightFrame {
            width: window_w as u32,
            height: window_h as u32,
            straight,
        },
        screen: OpaqueFrame {
            width: window_w as u32,
            height: window_h as u32,
            pixels: screen_crop,
        },
        opaque_diff_pixels,
        raster: StraightFrame {
            width: raster_frame.width,
            height: raster_frame.height,
            straight: raster_straight,
        },
        window_hash,
    })
}

/// RGBA premultiplied → straight-alpha RGBA（`alpha==0` 时通道归零）。
fn rgba_premul_to_straight(premul: &[u8]) -> Vec<u8> {
    let mut straight = Vec::with_capacity(premul.len());
    for px in premul.chunks_exact(4) {
        let alpha = px[3] as u32;
        let channel = |value: u8| -> u8 {
            if alpha == 0 {
                0
            } else {
                ((value as u32 * 255 + alpha / 2) / alpha).min(255) as u8
            }
        };
        straight.extend_from_slice(&[channel(px[0]), channel(px[1]), channel(px[2]), px[3]]);
    }
    straight
}

/// BGRA premultiplied（`UpdateLayeredWindow` 的 DIB 格式）→ RGBA premultiplied。
fn bgra_premul_to_rgba(bgra: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(bgra.len());
    for px in bgra.chunks_exact(4) {
        rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    rgba
}

fn crop_rgba(
    pixels: &[u8],
    width: i32,
    x: i32,
    y: i32,
    crop_w: i32,
    crop_h: i32,
) -> Result<Vec<u8>, String> {
    if x < 0 || y < 0 || x + crop_w > width || crop_w <= 0 || crop_h <= 0 {
        return Err(format!("裁剪越界: ({x},{y}) {crop_w}×{crop_h} of {width}"));
    }
    let row_bytes = (width * 4) as usize;
    let crop_row = (crop_w * 4) as usize;
    let mut out = Vec::with_capacity((crop_w * crop_h * 4) as usize);
    for row in 0..crop_h {
        let start = (y + row) as usize * row_bytes + x as usize * 4;
        out.extend_from_slice(&pixels[start..start + crop_row]);
    }
    Ok(out)
}

fn count_diff(a: &[u8], b: &[u8], width: u32, height: u32, threshold: u8) -> u64 {
    let total = (width as usize) * (height as usize);
    let mut diff = 0u64;
    for index in 0..total {
        let offset = index * 4;
        if (0..4).any(|channel| a[offset + channel].abs_diff(b[offset + channel]) > threshold) {
            diff += 1;
        }
    }
    diff
}

/// 透明帧按 `--shell` 底色合成（与 Skia 预乘 8 位取整同序：源通道先
/// `round(src·a/255)`，再加 `round(bg·(255−a)/255)`；直接按直通色一次取整
/// 会在球圆边产生 80 px、max 1 的舍入残差）。
pub(crate) fn composite_over_shell(straight: &[u8], width: u32, height: u32) -> Vec<u8> {
    let shell = [c::SHELL.r(), c::SHELL.g(), c::SHELL.b()];
    let mut out = Vec::with_capacity(straight.len());
    for px in straight.chunks_exact(4) {
        let alpha = px[3] as u32;
        let rest = 255 - alpha;
        for channel in 0..3 {
            let source = (px[channel] as u32 * alpha + 127) / 255;
            let background = (shell[channel] as u32 * rest + 127) / 255;
            out.push((source + background).min(255) as u8);
        }
        out.push(255);
    }
    let expected = width as usize * height as usize * 4;
    assert_eq!(out.len(), expected, "合成帧尺寸必须与像素数一致");
    out
}
