//! 调试：打印 egui 排版中每个字形的 x 位置（用 --nocapture 运行）。
//! cargo test --release galley_debug -- --nocapture

use crate::settings_models::install_fonts;
use egui::{Color32, FontFamily, FontId, TextFormat};

#[test]
fn galley_debug() {
    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let sample = "5 GB）、对话与语音（约 27 GB）、本";
    let mut out = ctx.run_ui(Default::default(), |ctx| {
        install_fonts(ctx);
        let font_id = FontId::new(13.0, FontFamily::Name("too-sans-400".into()));
        let mut job = egui::text::LayoutJob::default();
        job.append(sample, 0.0, TextFormat::simple(font_id, Color32::WHITE));
        let galley = ctx.fonts_mut(|f| f.layout_job(job));
        println!("sample: {sample}");
        for row in &galley.rows {
            for (i, g) in row.glyphs.iter().enumerate() {
                println!(
                    "  [{i:2}] {:?} pos.x={:.3} adv={:.3}",
                    g.chr, g.pos.x, g.advance_width
                );
            }
        }
    });
    out.textures_delta.clear(); // 无渲染后端，显式丢弃字体纹素增量
}
