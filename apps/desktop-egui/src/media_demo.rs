//! `--media-demo`：egui 窗口内真实播放 + 状态行（fps/分辨率/alpha/丢帧/来源）。
//!
//! 设计成独立的 eframe App，不触碰现有屏幕路由/Skia 绘制，因此不会影响
//! `--skia-card`/`--skia-screen` 的像素基线。
//!
//! 交互：
//! - 空格：播放/暂停；←/→：±1 s；L：循环；
//! - 底部滑杆拖动时暂停，松手 seek；勾选“循环”切换 loop；
//! - 棋盘格底图用于直观看到 VP9/VP8/ProRes 的 alpha。
//!
//! 自动化（报告取证）：
//! `--media-exit-secs <秒>` 到点后打印一行 JSON 统计并退出；
//! 配合 `--media-shot <png>` 可截整窗离开，作为 alpha/播放证据。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::capture;
use crate::logic::media::{
    locate_ffmpeg, FfmpegTools, MediaError, PlayerOptions, PlayerStatus, VideoPlayer,
};
use crate::theme;

#[derive(Clone, Debug, Default)]
pub struct DemoOptions {
    /// 首帧呈现后等待多久自动打印统计并退出。
    pub exit_after: Option<Duration>,
    /// 自动退出前截整窗 PNG（可选）。
    pub screenshot: Option<PathBuf>,
}

pub struct MediaDemoApp {
    player: VideoPlayer,
    tools: FfmpegTools,
    version: String,
    texture: Option<egui::TextureHandle>,
    video_size: Option<[u32; 2]>,
    first_frame_at: Option<Instant>,
    started_at: Instant,
    exit_after: Option<Duration>,
    screenshot: Option<PathBuf>,
    finished: bool,
    resume_after_scrub: bool,
    error: Option<String>,
    ui_calls: u64,
    tick_calls: u64,
}

impl MediaDemoApp {
    pub fn new(path: &Path, options: DemoOptions) -> Result<Self, MediaError> {
        let tools = locate_ffmpeg()?;
        let version = tools
            .version()
            .unwrap_or_else(|error| format!("未知版本（{error}）"));
        let player = VideoPlayer::open_with_tools(
            path,
            PlayerOptions {
                looping: true,
                ..PlayerOptions::default()
            },
            tools.clone(),
        )?;
        Ok(Self {
            player,
            tools,
            version,
            texture: None,
            video_size: None,
            first_frame_at: None,
            started_at: Instant::now(),
            exit_after: options.exit_after,
            screenshot: options.screenshot,
            finished: false,
            resume_after_scrub: false,
            error: None,
            ui_calls: 0,
            tick_calls: 0,
        })
    }

    fn upload_frame(&mut self, ctx: &egui::Context) {
        self.tick_calls += 1;
        let Some(image) = self.player.tick() else {
            return;
        };
        if self.first_frame_at.is_none() {
            self.first_frame_at = Some(Instant::now());
        }
        self.video_size = Some([image.size[0] as u32, image.size[1] as u32]);
        match &mut self.texture {
            Some(texture) => texture.set(image.clone(), egui::TextureOptions::LINEAR),
            None => {
                self.texture =
                    Some(ctx.load_texture("media-demo-frame", image, egui::TextureOptions::LINEAR))
            }
        }
    }

    fn handle_keyboard(&mut self, ctx: &egui::Context, status: &PlayerStatus) {
        let pressed = |key| ctx.input(|input| input.key_pressed(key));
        if pressed(egui::Key::Space) {
            self.player.toggle_playback();
        }
        if pressed(egui::Key::ArrowLeft) {
            self.player
                .seek_ms((status.position_ms - 1000.0).max(0.0) as u64);
        }
        if pressed(egui::Key::ArrowRight) {
            self.player.seek_ms(
                (status.position_ms + 1000.0).min(self.player.duration_ms() as f64) as u64,
            );
        }
        if pressed(egui::Key::L) {
            self.player.set_looping(!self.player.looping());
        }
    }

    fn top_panel(&mut self, ui: &mut egui::Ui, status: &PlayerStatus) {
        ui.horizontal(|ui| {
            ui.heading("TooDesktop 媒体演示");
            ui.separator();
            ui.label(
                egui::RichText::new(format!(
                    "{}x{}  {}  alpha={}  position {:.2}/{:.2}s",
                    status.width,
                    status.height,
                    status.codec,
                    if status.has_alpha { "是" } else { "否" },
                    status.position_ms / 1000.0,
                    status.duration_ms as f64 / 1000.0,
                ))
                .monospace(),
            );
        });
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "ffmpeg: {}  ·  {}",
                    self.version,
                    self.tools.describe()
                ))
                .size(11.0)
                .color(egui::Color32::from_gray(160)),
            );
        });
        if let Some(error) = self.error.as_deref().or(status.error.as_deref()) {
            ui.label(egui::RichText::new(error).color(egui::Color32::from_rgb(240, 90, 90)));
        }
    }

    fn bottom_panel(&mut self, ui: &mut egui::Ui, status: &PlayerStatus) {
        ui.horizontal(|ui| {
            let play_label = if self.player.is_playing() {
                "暂停"
            } else if self.player.is_ended() {
                "重播"
            } else {
                "播放"
            };
            if ui.button(play_label).clicked() {
                self.player.toggle_playback();
            }
            if ui.button("-1 s").clicked() {
                self.player
                    .seek_ms((status.position_ms - 1000.0).max(0.0) as u64);
            }
            if ui.button("+1 s").clicked() {
                self.player.seek_ms((status.position_ms + 1000.0) as u64);
            }

            let duration = self.player.duration_ms().max(1) as f64;
            let mut seek = status.position_ms.min(duration);
            let slider = ui.add(
                egui::Slider::new(&mut seek, 0.0..=duration)
                    .show_value(false)
                    .text("seek"),
            );
            if slider.drag_started() {
                self.resume_after_scrub = self.player.is_playing();
                self.player.pause();
            }
            if slider.drag_stopped() || slider.clicked() {
                self.player.seek_ms(seek as u64);
                if self.resume_after_scrub {
                    self.player.play();
                }
                self.resume_after_scrub = false;
            }

            let mut looping = self.player.looping();
            if ui.checkbox(&mut looping, "循环").changed() {
                self.player.set_looping(looping);
            }
            if ui.button("重载").clicked() {
                self.reload();
            }
        });
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(status.summary())
                    .monospace()
                    .size(12.0)
                    .color(egui::Color32::from_gray(190)),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "present {:.1} fps · decode {:.1} fps · dropped {} · pts fallback {}",
                        status.present_fps,
                        status.decode_fps,
                        status.frames_dropped,
                        status.pts_fallback_frames
                    ))
                    .monospace()
                    .size(11.0)
                    .color(egui::Color32::from_gray(150)),
                );
            });
        });
        ui.label(
            egui::RichText::new("空格 播放/暂停 · ←/→ ±1s · L 循环 · 拖动滑杆 seek")
                .size(11.0)
                .color(egui::Color32::from_gray(140)),
        );
    }

    fn reload(&mut self) {
        let path = self.player.path().to_path_buf();
        let looping = self.player.looping();
        let position = self.player.status().position_ms;
        match VideoPlayer::open_with_tools(
            &path,
            PlayerOptions {
                looping,
                start_position_ms: position as u64,
                start_paused: true,
                ..PlayerOptions::default()
            },
            self.tools.clone(),
        ) {
            Ok(player) => {
                self.player = player;
                self.texture = None;
                self.video_size = None;
                self.first_frame_at = None;
                self.error = None;
            }
            Err(error) => self.error = Some(error.message()),
        }
    }

    fn draw_stage(&mut self, ui: &mut egui::Ui) {
        let available = ui.available_rect_before_wrap();
        let painter = ui.painter();
        painter.rect_filled(available, 0.0, egui::Color32::from_gray(18));

        let Some(size) = self.video_size else {
            painter.text(
                available.center(),
                egui::Align2::CENTER_CENTER,
                "等待第一帧…",
                egui::FontId::proportional(16.0),
                egui::Color32::from_gray(150),
            );
            return;
        };
        let aspect = size[0] as f32 / size[1].max(1) as f32;
        let mut draw_size = egui::vec2(available.width(), available.width() / aspect);
        if draw_size.y > available.height() {
            draw_size = egui::vec2(available.height() * aspect, available.height());
        }
        let rect = egui::Rect::from_center_size(available.center(), draw_size);
        draw_checkerboard(painter, rect);
        if let Some(texture) = &self.texture {
            painter.image(
                texture.id(),
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        // 边界提示（alpha 素材的透明区域能透出棋盘格）。
        painter.rect_stroke(
            rect,
            0.0,
            egui::Stroke::new(1.0, egui::Color32::from_gray(70)),
            egui::StrokeKind::Inside,
        );
    }

    fn maybe_finish(&mut self, ctx: &egui::Context) {
        if self.finished {
            return;
        }
        let Some(exit_after) = self.exit_after else {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        };
        let anchor = self.first_frame_at.unwrap_or(self.started_at);
        let waited = anchor.elapsed();
        // 第一帧迟迟不到时最多再等 3 s，避免坏文件把自动化挂死。
        let limit = if self.first_frame_at.is_some() {
            exit_after
        } else {
            exit_after + Duration::from_secs(3)
        };
        if waited < limit {
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        self.finished = true;
        let status = self.player.status();
        let (working_set, peak) = crate::skia_painter::gpu::process_memory_mib();
        let screenshot_ok = match &self.screenshot {
            Some(path) => match capture::capture_main_window_png(path) {
                Ok(size) => {
                    eprintln!(
                        "[media-demo] 截图 {} ({}x{})",
                        path.display(),
                        size.width,
                        size.height
                    );
                    Some(true)
                }
                Err(error) => {
                    eprintln!("[media-demo] 截图失败: {error}");
                    Some(false)
                }
            },
            None => None,
        };
        let payload = serde_json::json!({
            "kind": "media-demo",
            "path": status.path.display().to_string(),
            "ffmpeg": self.version,
            "source": status.ffmpeg_source,
            "width": status.width,
            "height": status.height,
            "duration_ms": status.duration_ms,
            "source_fps": status.source_fps,
            "codec": status.codec,
            "has_alpha": status.has_alpha,
            "looping": status.looping,
            "position_ms": (status.position_ms * 1000.0).round() / 1000.0,
            "frames_decoded": status.frames_decoded,
            "frames_presented": status.frames_presented,
            "frames_dropped": status.frames_dropped,
            "dropped_generation": status.dropped_generation,
            "dropped_epoch": status.dropped_epoch,
            "dropped_late": status.dropped_late,
            "epoch": status.epoch,
            "anchored": status.anchored,
            "ui_calls": self.ui_calls,
            "tick_calls": self.tick_calls,
            "pts_fallback_frames": status.pts_fallback_frames,
            "decode_fps": (status.decode_fps * 1000.0).round() / 1000.0,
            "present_fps": (status.present_fps * 1000.0).round() / 1000.0,
            "startup_ms": status.startup_ms.map(|ms| (ms * 1000.0).round() / 1000.0),
            "error": status.error,
            "working_set_mib": (working_set * 1000.0).round() / 1000.0,
            "peak_working_set_mib": (peak * 1000.0).round() / 1000.0,
            "screenshot": match (&self.screenshot, screenshot_ok) {
                (Some(path), Some(true)) => serde_json::Value::String(path.display().to_string()),
                (Some(path), Some(false)) => serde_json::Value::String(format!("failed: {}", path.display())),
                _ => serde_json::Value::Null,
            },
        });
        println!("media-demo: {payload}");
        use std::io::Write;
        let _ = std::io::stdout().flush();
        std::process::exit(if screenshot_ok == Some(false) { 3 } else { 0 });
    }
}

impl eframe::App for MediaDemoApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // 后台/被遮挡窗口默认不跑 egui pass（eframe 0.37），且该命令只授权“这一帧”
        // 的绘制；因此每帧都申请一次，形成连续绘制链。演示要能用
        // `--media-exit-secs`/`--media-shot` 在窗口不可见时继续采样；
        // 正常前台运行时该命令无副作用。
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        self.ui_calls += 1;
        self.upload_frame(&ctx);
        let status = self.player.status();
        self.handle_keyboard(&ctx, &status);

        egui::Panel::top("media-demo-top").show(ui, |ui| {
            self.top_panel(ui, &status);
        });
        egui::Panel::bottom("media-demo-bottom").show(ui, |ui| {
            self.bottom_panel(ui, &status);
        });
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                self.draw_stage(ui);
            });

        if self.player.is_playing() {
            // 连续 repaint（而不是 request_repaint_after）：被遮挡/后台窗口在 Windows
            // 上会被节流，4ms timer 可能变成秒级；显式 repaint 保证播放流畅。
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        self.maybe_finish(&ctx);
    }
}

fn draw_checkerboard(painter: &egui::Painter, rect: egui::Rect) {
    let tile = 16.0;
    let cols = (rect.width() / tile).ceil() as i32;
    let rows = (rect.height() / tile).ceil() as i32;
    let light = egui::Color32::from_gray(58);
    let dark = egui::Color32::from_gray(36);
    painter.rect_filled(rect, 0.0, dark);
    for row in 0..rows {
        for col in 0..cols {
            if (row + col) % 2 == 0 {
                let min = rect.min + egui::vec2(col as f32 * tile, row as f32 * tile);
                let tile_rect = egui::Rect::from_min_size(min, egui::vec2(tile, tile));
                painter.rect_filled(tile_rect, 0.0, light);
            }
        }
    }
}

/// 运行演示窗口；打开失败直接以退出码 3 结束（CLI 语义与 `--screenshot` 一致）。
pub fn run(path: PathBuf, options: DemoOptions) -> eframe::Result<()> {
    let title = format!(
        "TooDesktop 媒体演示 — {}",
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string())
    );
    let app = match MediaDemoApp::new(&path, options) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("media-demo 打开失败: {error}");
            std::process::exit(3);
        }
    };
    // 与主壳一致地加载 docs/theme.json：中文状态行/按钮需要主题里的 CJK 字体，
    // 否则 egui 默认字体只显示方框。
    let loaded = theme::load_theme(None);
    for warning in &loaded.warnings {
        eprintln!("[media-demo][theme] {warning}");
    }
    let theme_tokens = loaded.theme;
    let base_dir = match &loaded.source {
        theme::ThemeSource::File(path) => path.parent().map(|dir| dir.to_path_buf()),
        theme::ThemeSource::Builtin => None,
    };
    eframe::run_native(
        &title,
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title(&title)
                .with_inner_size([1280.0, 800.0])
                .with_min_inner_size([640.0, 400.0]),
            ..Default::default()
        },
        Box::new(move |cc| {
            let report = theme_tokens.apply(&cc.egui_ctx, base_dir.as_deref());
            for warning in &report.font_warnings {
                eprintln!("[media-demo][theme] {warning}");
            }
            Ok(Box::new(app))
        }),
    )
}
