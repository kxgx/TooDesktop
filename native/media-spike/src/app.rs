//! egui player and evidence UI.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{Color32, ColorImage, FontId, Pos2, Rect, TextureHandle, TextureOptions, Vec2};

use crate::cli::Cli;
use crate::decode::{Frame as DecodeFrame, VideoInfo};
use crate::player::{Event, Player};
use crate::stats::{round3, Stats, Timing};
use crate::{bench, sysinfo};

pub struct SpikeApp {
    cli: Cli,
    start: Instant,
    player: Option<Player>,
    info: Option<VideoInfo>,
    index: usize,
    duration: Duration,
    texture: Option<TextureHandle>,
    texture_size: (u32, u32),
    pending: Option<DecodeFrame>,
    waiting_serial: Option<u64>,
    serial: u64,
    awaiting_open: bool,
    needs_clock_anchor: bool,
    playing: bool,
    play_origin: Instant,
    current_pts: Duration,
    decoded: u64,
    presented: u64,
    dropped: u64,
    decode_times: Vec<f64>,
    switch_gaps: Vec<f64>,
    gap_from: Option<Instant>,
    gap_pending: bool,
    last_presented: Option<Instant>,
    first_presented: Option<Instant>,
    startup_ms: Option<f64>,
    first_update_ms: Option<f64>,
    first_frame_ms: Option<f64>,
    ppi: Option<f32>,
    error: Option<String>,
    screenshot_requested: bool,
    screenshot_done: Arc<AtomicBool>,
    ended: bool,
    stats_written: bool,
    request_count: u64,
    first_frame_dumped: bool,
    notes: Vec<String>,
}

impl SpikeApp {
    pub fn new(cc: &eframe::CreationContext<'_>, cli: Cli, start: Instant) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let mut app = Self {
            cli,
            start,
            player: None,
            info: None,
            index: 0,
            duration: Duration::ZERO,
            texture: None,
            texture_size: (0, 0),
            pending: None,
            waiting_serial: None,
            serial: 0,
            awaiting_open: false,
            needs_clock_anchor: true,
            playing: false,
            play_origin: Instant::now(),
            current_pts: Duration::ZERO,
            decoded: 0,
            presented: 0,
            dropped: 0,
            decode_times: Vec::new(),
            switch_gaps: Vec::new(),
            gap_from: None,
            gap_pending: false,
            last_presented: None,
            first_presented: None,
            startup_ms: None,
            first_update_ms: None,
            first_frame_ms: None,
            ppi: None,
            error: None,
            screenshot_requested: false,
            screenshot_done: Arc::new(AtomicBool::new(false)),
            ended: false,
            stats_written: false,
            request_count: 0,
            first_frame_dumped: false,
            notes: Vec::new(),
        };
        if !app.cli.no_video && !app.cli.media.is_empty() {
            match Player::new(app.cli.media.clone(), app.cli.decoder_options()) {
                Ok(player) => {
                    app.player = Some(player);
                    app.playing = app.cli.autoplay;
                    app.play_origin = Instant::now();
                    // The first update issues a Request, which opens the file in
                    // the worker and yields both Opened and Frame.
                    app.awaiting_open = false;
                }
                Err(error) => app.error = Some(error.to_string()),
            }
        }
        if app.cli.backend == crate::decode::Backend::Mf {
            app.notes.push(
                "Media Foundation decodes to RGB32 and drops any source alpha channel".into(),
            );
        }
        app
    }

    fn target_pts(&self, now: Instant) -> Duration {
        if self.playing {
            now.saturating_duration_since(self.play_origin)
                .min(self.duration)
        } else {
            self.current_pts
        }
    }

    fn request_frame(&mut self) {
        if self.waiting_serial.is_some() || self.awaiting_open || self.pending.is_some() {
            return;
        }
        let Some(player) = &self.player else { return };
        self.serial += 1;
        self.waiting_serial = Some(self.serial);
        self.request_count += 1;
        player.request(self.serial);
    }

    fn seek_to(&mut self, ms: u64) {
        let Some(player) = &self.player else { return };
        let ms = ms.min(self.duration.as_millis() as u64);
        self.serial += 1;
        let serial = self.serial;
        self.waiting_serial = Some(serial);
        self.pending = None;
        self.current_pts = Duration::from_millis(ms);
        self.play_origin = Instant::now() - self.current_pts;
        self.needs_clock_anchor = true;
        player.seek(ms, serial);
        player.request(serial);
        self.request_count += 1;
    }

    fn switch_next(&mut self, _ctx: &egui::Context) {
        if self.player.is_none() {
            return;
        }
        self.begin_switch();
        if let Some(player) = &self.player {
            player.next();
        }
    }

    fn switch_prev(&mut self, _ctx: &egui::Context) {
        if self.player.is_none() {
            return;
        }
        self.begin_switch();
        if let Some(player) = &self.player {
            player.prev();
        }
    }

    fn begin_switch(&mut self) {
        self.gap_from = self.last_presented;
        self.gap_pending = self.gap_from.is_some();
        self.pending = None;
        self.waiting_serial = None;
        self.awaiting_open = true;
        self.needs_clock_anchor = true;
        self.current_pts = Duration::ZERO;
        self.play_origin = Instant::now();
        self.ended = false;
    }

    fn can_advance(&self) -> bool {
        self.index + 1 < self.cli.media.len().max(1) || self.cli.r#loop
    }

    fn handle_event(&mut self, event: Event, ctx: &egui::Context) {
        match event {
            Event::Opened {
                index,
                path: _,
                info,
            } => {
                self.index = index;
                self.duration = Duration::from_millis(info.duration_ms);
                self.info = Some(info);
                self.awaiting_open = false;
                self.needs_clock_anchor = true;
                if self.cli.backend == crate::decode::Backend::Ffmpeg {
                    self.notes
                        .push(format!("opened clip {index} with ffmpeg CLI"));
                }
                // The request that opened the file (if any) still delivers the
                // first frame. Otherwise ask for it now.
                if self.waiting_serial.is_none() {
                    self.request_frame();
                }
            }
            Event::Frame { serial, frame } => {
                if Some(serial) != self.waiting_serial {
                    return;
                }
                self.waiting_serial = None;
                self.decoded += 1;
                self.decode_times.push(frame.decode_ms);
                let now = Instant::now();
                if self.needs_clock_anchor {
                    // Open/decode latency must not be treated as a late frame:
                    // anchor the presentation clock to the first frame of this
                    // clip (the cold-start case was dropping whole videos).
                    self.play_origin = now - frame.pts;
                    self.needs_clock_anchor = false;
                }
                if let Some(existing) = &self.pending {
                    // Should not happen once requests are gated on `pending`,
                    // but never let a stale extra response overwrite the frame
                    // that is actually due next.
                    let _ = existing;
                    self.dropped += 1;
                    return;
                }
                if !self.first_frame_dumped {
                    self.first_frame_dumped = true;
                    if let Some(path) = &self.cli.dump_frame {
                        let _ = crate::probe::write_frame_png(&frame, path);
                    }
                }
                let now = Instant::now();
                let mut target = self.target_pts(now);
                if self.playing && frame.pts + Duration::from_millis(120) < target {
                    if target > frame.pts + Duration::from_millis(300) {
                        // The sink (egui upload + compositor) cannot keep up
                        // with the presentation clock. Re-anchor instead of
                        // entering an endless catch-up drop loop.
                        self.play_origin = now - frame.pts;
                        target = frame.pts;
                    } else {
                        self.dropped += 1;
                        self.request_frame();
                        return;
                    }
                }
                if self.playing && frame.pts > target + Duration::from_millis(20) {
                    let wait = frame.pts - target;
                    self.pending = Some(frame);
                    ctx.request_repaint_after(wait);
                    return;
                }
                self.present(frame, ctx);
                if self.playing {
                    self.request_frame();
                    ctx.request_repaint();
                } else {
                    ctx.request_repaint();
                }
            }
            Event::Eof { index } => {
                if index != self.index {
                    return;
                }
                if self.can_advance() {
                    self.switch_next(ctx);
                } else {
                    self.playing = false;
                    self.current_pts = self.duration;
                    self.ended = true;
                }
            }
            Event::Seeked { .. } => {}
            Event::Error { message, path } => {
                self.error = Some(match path {
                    Some(path) => format!("{}: {message}", path.display()),
                    None => message,
                });
                self.playing = false;
            }
        }
    }

    fn present(&mut self, frame: DecodeFrame, ctx: &egui::Context) {
        let now = Instant::now();
        if self.gap_pending {
            if let Some(from) = self.gap_from.take() {
                self.switch_gaps
                    .push(round3(now.duration_since(from).as_secs_f64() * 1000.0));
            }
            self.gap_pending = false;
        }
        let width = frame.width as usize;
        let height = frame.height as usize;
        let image = ColorImage::new([width, height], frame.pixels);
        let options = TextureOptions::LINEAR;
        if let Some(texture) = &mut self.texture {
            if self.texture_size == (frame.width, frame.height) {
                texture.set(image, options);
            } else {
                self.texture =
                    Some(ctx.load_texture(format!("video-{}", self.presented), image, options));
                self.texture_size = (frame.width, frame.height);
            }
        } else {
            self.texture =
                Some(ctx.load_texture(format!("video-{}", self.presented), image, options));
            self.texture_size = (frame.width, frame.height);
        }
        self.presented += 1;
        self.current_pts = frame.pts;
        if self.first_presented.is_none() {
            let elapsed = now.duration_since(self.start).as_secs_f64() * 1000.0;
            self.first_presented = Some(now);
            self.startup_ms = Some(round3(elapsed));
            self.first_frame_ms = Some(round3(elapsed));
            // The decode/open startup must not be mistaken for a seek: start
            // the presentation clock at the first frame we actually have.
            if self.playing {
                self.play_origin = now - frame.pts;
            }
        }
        self.last_presented = Some(now);
        let target = self.target_pts(now);
        if self.playing && target > frame.pts + Duration::from_millis(300) {
            // A long decode stall must not turn into slow motion: re-anchor the
            // presentation clock to the frame we actually got.
            self.play_origin = now - frame.pts;
            self.dropped += 1;
        }
    }

    fn toggle_play(&mut self, ctx: &egui::Context) {
        if self.player.is_none() {
            return;
        }
        if self.playing {
            self.current_pts = self.target_pts(Instant::now());
            self.playing = false;
        } else {
            if self.current_pts >= self.duration && self.duration > Duration::ZERO {
                self.seek_to(0);
            }
            self.playing = true;
            self.play_origin = Instant::now() - self.current_pts;
            self.ended = false;
            self.request_frame();
        }
        ctx.request_repaint();
    }

    fn update_stats_fields(&self) -> Stats {
        let mut stats = Stats::new(if self.cli.no_video { "idle" } else { "play" });
        stats.backend = self.cli.backend.as_str().into();
        stats.media = self
            .cli
            .media
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        stats.alpha = self.cli.alpha.as_str().into();
        stats.window = Some(format!("{}x{}", self.cli.window.0, self.cli.window.1));
        stats.pixels_per_point = self.ppi;
        stats.startup_ms = self.startup_ms.or(self.first_update_ms);
        stats.first_frame_ms = self.first_frame_ms;
        let span = match (self.first_presented, self.last_presented) {
            (Some(first), Some(last)) if last > first => last.duration_since(first).as_secs_f64(),
            _ => 0.0,
        };
        stats.play_seconds = Some(round3(span));
        stats.decoded_frames = self.decoded;
        stats.presented_frames = self.presented;
        stats.dropped_frames = self.dropped;
        stats.present_fps = if span > 0.0 && self.presented > 1 {
            Some(round3((self.presented - 1) as f64 / span))
        } else {
            None
        };
        stats.decode_fps = if span > 0.0 {
            Some(round3(self.decoded as f64 / span))
        } else {
            None
        };
        stats.decode_ms = Some(Timing::from_values(&self.decode_times));
        stats.switch_gap_ms = self.switch_gaps.clone();
        stats.info = self
            .info
            .as_ref()
            .map(|info| vec![serde_json::to_value(info).unwrap_or_default()])
            .unwrap_or_default();
        stats.texture_bytes = if self.texture_size.0 > 0 {
            Some(bench::texture_bytes(
                self.texture_size.0,
                self.texture_size.1,
            ))
        } else {
            None
        };
        let usage = sysinfo::usage();
        stats.working_set_mb = Some(round3(usage.working_set_mb));
        stats.private_mb = Some(round3(usage.private_mb));
        stats.cpu_seconds = Some(round3(usage.cpu_seconds));
        stats.notes = self.notes.clone();
        if let Some(error) = &self.error {
            stats.notes.push(format!("error: {error}"));
        }
        stats.extra.insert(
            "requests".into(),
            serde_json::Value::from(self.request_count),
        );
        stats.extra.insert(
            "first_update_ms".into(),
            serde_json::json!(self.first_update_ms),
        );
        stats
    }

    fn finalize(&mut self) {
        if self.stats_written {
            return;
        }
        self.stats_written = true;
        let stats = self.update_stats_fields();
        if let Some(path) = &self.cli.stats {
            if let Err(error) = stats.write(path) {
                eprintln!("write stats {}: {error}", path.display());
            }
        }
        if let Ok(text) = serde_json::to_string_pretty(&stats) {
            println!("{text}");
        }
    }

    fn draw_video(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let painter = ui.painter_at(rect);
        let alpha = self
            .info
            .as_ref()
            .map(|info| info.has_alpha)
            .unwrap_or(false)
            || self.cli.alpha == crate::cli::AlphaMode::Chroma;
        if alpha {
            let size = 12.0;
            let cols = (rect.width() / size).ceil() as usize;
            let rows = (rect.height() / size).ceil() as usize;
            for row in 0..rows {
                for col in 0..cols {
                    let color = if (row + col) % 2 == 0 {
                        Color32::from_gray(42)
                    } else {
                        Color32::from_gray(24)
                    };
                    let min = rect.min + Vec2::new(col as f32 * size, row as f32 * size);
                    let cell = Rect::from_min_size(min, Vec2::splat(size)).intersect(rect);
                    painter.rect_filled(cell, 0.0, color);
                }
            }
        } else {
            painter.rect_filled(rect, 0.0, Color32::BLACK);
        }
        if let (Some(texture), Some(info)) = (&self.texture, &self.info) {
            let aspect = info.width as f32 / info.height.max(1) as f32;
            let target = if rect.width() / rect.height() > aspect {
                let width = rect.height() * aspect;
                Rect::from_center_size(rect.center(), Vec2::new(width, rect.height()))
            } else {
                let height = rect.width() / aspect;
                Rect::from_center_size(rect.center(), Vec2::new(rect.width(), height))
            };
            painter.image(
                texture.id(),
                target,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            painter.rect_stroke(
                target,
                0.0,
                egui::Stroke::new(1.0, Color32::from_gray(70)),
                egui::StrokeKind::Inside,
            );
        } else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                if self.cli.no_video {
                    "idle: no video loaded"
                } else {
                    "waiting for first frame..."
                },
                FontId::proportional(18.0),
                Color32::from_gray(150),
            );
        }
        let usage = sysinfo::usage();
        let mut lines = vec![
            format!(
                "backend {}   alpha {}   window {}x{} @ {:.2}x",
                self.cli.backend.as_str(),
                self.cli.alpha.as_str(),
                self.cli.window.0,
                self.cli.window.1,
                ui.ctx().pixels_per_point()
            ),
            format!(
                "decoded {}   presented {}   dropped {}   requests {}",
                self.decoded, self.presented, self.dropped, self.request_count
            ),
            format!(
                "clock {:.2}s   target {:.2}s   clip {}/{}",
                self.current_pts.as_secs_f64(),
                self.target_pts(Instant::now()).as_secs_f64(),
                self.index + 1,
                self.cli.media.len().max(1)
            ),
            format!(
                "working set {:.1} MB   private {:.1} MB   texture {:.1} MB",
                usage.working_set_mb,
                usage.private_mb,
                self.texture_size.0 as f64 * self.texture_size.1 as f64 * 4.0 / 1048576.0
            ),
        ];
        if let Some(info) = &self.info {
            lines.insert(
                0,
                format!(
                    "{}x{}  {:.3} fps  {}  {} ms",
                    info.width, info.height, info.fps, info.codec, info.duration_ms
                ),
            );
        }
        if let Some(error) = &self.error {
            lines.push(format!("error: {error}"));
        }
        let mut y = rect.top() + 8.0;
        for line in lines {
            painter.text(
                Pos2::new(rect.left() + 10.0, y),
                egui::Align2::LEFT_TOP,
                line,
                FontId::monospace(12.0),
                Color32::from_rgb(230, 230, 230),
            );
            y += 16.0;
        }
        if alpha {
            painter.text(
                Pos2::new(rect.right() - 10.0, rect.top() + 8.0),
                egui::Align2::RIGHT_TOP,
                "CHROMA/ALPHA COMPOSITE",
                FontId::monospace(11.0),
                Color32::from_rgb(255, 180, 200),
            );
        }
    }
}

impl eframe::App for SpikeApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.first_update_ms.is_none() {
            self.first_update_ms = Some(round3(self.start.elapsed().as_secs_f64() * 1000.0));
            self.ppi = Some(ctx.pixels_per_point());
        }
        let events: Vec<Event> =
            std::iter::from_fn(|| self.player.as_ref().and_then(|player| player.try_recv()))
                .collect();
        for event in events {
            self.handle_event(event, &ctx);
        }
        let now = Instant::now();
        if let Some(frame) = &self.pending {
            let due = self.play_origin + frame.pts;
            if now >= due {
                let frame = self.pending.take().expect("pending frame");
                self.present(frame, &ctx);
                if self.playing {
                    self.request_frame();
                }
            } else {
                ctx.request_repaint_after(due - now);
            }
        }
        if self.playing {
            if let Some(clip_seconds) = self.cli.clip_seconds {
                if self.target_pts(now) >= Duration::from_secs_f64(clip_seconds) {
                    if self.can_advance() {
                        self.switch_next(&ctx);
                    } else {
                        self.playing = false;
                        self.ended = true;
                    }
                }
            }
            if self.pending.is_none() {
                self.request_frame();
            }
            ctx.request_repaint_after(Duration::from_millis(8));
        }
        // Keyboard shortcuts.
        let (space, left, right, next, prev) = ctx.input(|input| {
            (
                input.key_pressed(egui::Key::Space),
                input.key_pressed(egui::Key::ArrowLeft),
                input.key_pressed(egui::Key::ArrowRight),
                input.key_pressed(egui::Key::N),
                input.key_pressed(egui::Key::P),
            )
        });
        if space {
            self.toggle_play(&ctx);
        }
        if left {
            let target = self
                .target_pts(Instant::now())
                .saturating_sub(Duration::from_secs(1));
            self.seek_to(target.as_millis() as u64);
        }
        if right {
            let target = self.target_pts(Instant::now()) + Duration::from_secs(1);
            self.seek_to(target.as_millis() as u64);
        }
        if next {
            self.switch_next(&ctx);
        }
        if prev {
            self.switch_prev(&ctx);
        }

        egui::Panel::top("header").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("TooDesktop media-spike");
                ui.separator();
                ui.label(format!("backend: {}", self.cli.backend.as_str()));
                ui.label(format!("alpha: {}", self.cli.alpha.as_str()));
                if let Some(info) = &self.info {
                    ui.label(format!(
                        "{}x{} @ {:.2} fps",
                        info.width, info.height, info.fps
                    ));
                    ui.label(format!("codec: {}", info.codec));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.ended {
                        ui.colored_label(Color32::from_rgb(255, 180, 80), "ended");
                    } else if self.playing {
                        ui.colored_label(Color32::from_rgb(120, 220, 150), "playing");
                    } else {
                        ui.colored_label(Color32::from_gray(160), "paused");
                    }
                });
            });
        });
        egui::Panel::bottom("controls").show(ui, |ui| {
            ui.horizontal(|ui| {
                let label = if self.playing { "Pause" } else { "Play" };
                if ui
                    .add_enabled(self.player.is_some(), egui::Button::new(label))
                    .clicked()
                {
                    self.toggle_play(&ctx);
                }
                if ui.button("Prev").clicked() {
                    self.switch_prev(&ctx);
                }
                if ui.button("Next").clicked() {
                    self.switch_next(&ctx);
                }
                let duration_ms = self.duration.as_secs_f64() * 1000.0;
                let mut value = self.current_pts.as_secs_f64() * 1000.0;
                let response = ui.add(
                    egui::Slider::new(&mut value, 0.0..=duration_ms.max(1.0))
                        .show_value(false)
                        .clamping(egui::SliderClamping::Always),
                );
                if response.drag_stopped() || (response.clicked() && !response.dragged()) {
                    self.seek_to(value as u64);
                }
                ui.label(format!(
                    "{:.2} / {:.2} s",
                    self.current_pts.as_secs_f64(),
                    self.duration.as_secs_f64()
                ));
                ui.separator();
                let avg_decode = if self.decode_times.is_empty() {
                    0.0
                } else {
                    self.decode_times.iter().sum::<f64>() / self.decode_times.len() as f64
                };
                ui.label(format!("decode {:.2} ms", avg_decode));
                if let Some(last) = self.switch_gaps.last() {
                    ui.label(format!("switch gap {:.0} ms", last));
                }
            });
        });
        egui::CentralPanel::default().show(ui, |ui| {
            self.draw_video(ui);
        });

        // Window screenshot for evidence.
        if self.cli.screenshot.is_some()
            && !self.screenshot_requested
            && self.texture.is_some()
            && self.start.elapsed().as_secs_f64() * 1000.0 >= self.cli.screenshot_at_ms
        {
            self.screenshot_requested = true;
            let path = self.cli.screenshot.clone().unwrap();
            let done = self.screenshot_done.clone();
            ctx.request_screenshot(move |image| {
                if let Err(error) = save_color_image(&image, &path) {
                    eprintln!("screenshot {}: {error}", path.display());
                }
                done.store(true, Ordering::SeqCst);
            });
        }

        // Auto-exit, holding for a pending screenshot.
        if let Some(deadline) = self.cli.auto_exit {
            let elapsed = self.start.elapsed();
            let screenshot_wait =
                self.screenshot_requested && !self.screenshot_done.load(Ordering::SeqCst);
            if elapsed >= deadline
                && (!screenshot_wait || elapsed > deadline + Duration::from_secs(2))
            {
                self.finalize();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.finalize();
    }
}

fn save_color_image(image: &ColorImage, path: &PathBuf) -> anyhow::Result<()> {
    let mut bytes = Vec::with_capacity(image.pixels.len() * 4);
    for pixel in &image.pixels {
        let [r, g, b, a] = pixel.to_srgba_unmultiplied();
        bytes.extend_from_slice(&[r, g, b, a]);
    }
    let rgba = image::RgbaImage::from_raw(image.size[0] as u32, image.size[1] as u32, bytes)
        .ok_or_else(|| anyhow::anyhow!("screenshot size mismatch"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    rgba.save(path)?;
    Ok(())
}
