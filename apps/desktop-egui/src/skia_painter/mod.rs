//! Skia GPU（Ganesh/GL）全画布渲染基座。
//!
//! 目标：用与 Chromium 同源的 Skia（m153）+ GPU 后端，做到文字与形状对
//! Electron GPU 参考图逐像素 0 差异（见 `docs/skia-canvas-report.md`）。
//!
//! 模块：
//! - [`gl`]：Windows 隐藏窗口 + WGL 上下文（`--skia-card` 无窗口模式）。
//! - [`gpu`]：Skia `DirectContext` / GPU `Surface` / RGBA8 读回。
//! - [`fonts`]：从工程内 woff2 实例（400/500/600/650）建立 Skia `Typeface`。
//! - [`painter`]：图元画笔 API（逻辑像素 × DPI，圆角矩形/描边/线/圆/胶囊/文字/图片/裁剪/透明度）。
//! - [`card`]：验证卡（真实参考图区域）与逐像素验收。
//! - [`live`]：eframe/glow 帧循环里的整屏 Skia 绘制（`PaintCallback` + FBO 0）。
//! - [`screen`]：离屏整屏渲染与逐像素验收（`--skia-screen`）。

pub mod card;
pub mod fonts;
pub mod gl;
pub mod gpu;
pub mod icon_sweep;
pub mod live;
pub mod painter;
pub mod screen;
pub mod sweep;

use std::path::Path;

use skia_safe::{Color, Font, Paint, RRect, Rect};

/// Go/No-Go 探针：GL 上下文 + GPU surface + 圆角矩形 + 真实文字 → PNG。
///
/// 只用于验证「Skia GPU 能在这台机器上建起来并输出 PNG」；验证卡见 [`card::run`]。
pub fn probe(out: &Path) -> Result<(), String> {
    let mut gpu = gpu::SkiaGpu::new()?;
    let (vendor, renderer, version) = &gpu.gl_info;
    println!("GL_VENDOR   = {vendor}");
    println!("GL_RENDERER = {renderer}");
    println!("GL_VERSION  = {version}");

    let mut surface = gpu.surface(400, 200)?;
    {
        let canvas = surface.canvas();
        canvas.clear(Color::from_rgb(0x24, 0x24, 0x27));

        let mut fill = Paint::default();
        fill.set_anti_alias(true);
        fill.set_color(Color::from_rgb(0xf0, 0x8a, 0xa8));
        canvas.draw_rrect(
            RRect::new_rect_xy(Rect::from_xywh(20.0, 20.0, 60.0, 60.0), 16.0, 16.0),
            &fill,
        );

        if let Some(typeface) = fonts::typeface(fonts::Weight::Title) {
            let mut font = Font::from_typeface(typeface, 18.75);
            font.set_subpixel(true);
            let mut text_paint = Paint::default();
            text_paint.set_anti_alias(true);
            text_paint.set_color(Color::from_rgb(0xed, 0xed, 0xf0));
            canvas.draw_str("图零零", (110.0, 60.0), &font, &text_paint);
        }

        let mut stroke = Paint::default();
        stroke.set_anti_alias(true);
        stroke.set_style(skia_safe::PaintStyle::Stroke);
        stroke.set_stroke_width(1.25);
        stroke.set_color(Color::from_rgb(0x41, 0x41, 0x49));
        canvas.draw_rrect(
            RRect::new_rect_xy(Rect::from_xywh(110.0, 90.0, 200.0, 50.0), 16.0, 16.0),
            &stroke,
        );
    }
    gpu.flush();
    let (w, h, pixels) = gpu::read_rgba(&mut surface)?;
    gpu::write_png(out, w, h, &pixels)?;
    println!("wrote {} ({}x{})", out.display(), w, h);
    Ok(())
}
