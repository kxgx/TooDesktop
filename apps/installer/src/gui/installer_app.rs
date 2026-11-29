//! 安装器窗口：Skia 整窗绘制 + 自绘命中区/单行路径输入框。
//!
//! 页面绘制与 `--setup-shot` 共用 [`crate::ui::draw_page`]；eframe 只负责窗口、
//! 鼠标/键盘事件与每帧的 `PaintCallback`（与主程序 `SkiaHost::full_window` 相同）。

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui;
use too_desktop_egui::skia_painter::live::SkiaHost;

use crate::gui::InstallerStart;
use crate::install::{self, InstallConfig, InstallError, InstallProgress, InstallReport};
use crate::paths::{self, SystemDirs};
use crate::payload::{self, PayloadLayout};
use crate::ui::{self, Action, DoneView, Page, ProgressView, UiOptions, UiSnapshot};

#[derive(Debug, Clone)]
enum WorkerMsg {
    Progress(InstallProgress),
    Finished(Result<InstallReport, InstallError>),
}

pub fn run_installer(start: InstallerStart) -> eframe::Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("TooDesktop 安装程序")
            .with_inner_size([ui::WIDTH, ui::HEIGHT])
            .with_min_inner_size([ui::WIDTH, ui::HEIGHT])
            .with_max_inner_size([ui::WIDTH, ui::HEIGHT])
            .with_resizable(false)
            .with_icon(ui::viewport_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "TooDesktop 安装程序",
        native_options,
        Box::new(move |cc| {
            crate::theme_embed::embedded_theme().apply_visuals(&cc.egui_ctx);
            Ok(Box::new(InstallerApp::new(start)))
        }),
    )
}

struct InstallerApp {
    page: Page,
    install_dir: String,
    path_caret: usize,
    path_focused: bool,
    path_error: Option<String>,
    options: UiOptions,
    progress: ProgressView,
    done: Option<DoneView>,
    payload_error: Option<String>,
    payload_layout: Option<PayloadLayout>,
    running_warning: Option<String>,
    worker: Option<Receiver<WorkerMsg>>,
    last_config: Option<InstallConfig>,
    dirs: SystemDirs,
    skia: SkiaHost,
}

impl InstallerApp {
    fn new(start: InstallerStart) -> Self {
        let (payload_layout, payload_error) = match payload::inspect_embedded() {
            Ok(layout) => (Some(layout), None),
            Err(error) => (None, Some(error)),
        };
        let install_dir = start.initial_dir.display().to_string();
        let path_caret = install_dir.chars().count();
        Self {
            page: Page::Welcome,
            install_dir,
            path_caret,
            path_focused: false,
            path_error: None,
            options: start.initial_options,
            progress: ProgressView::default(),
            done: None,
            payload_error,
            payload_layout,
            running_warning: None,
            worker: None,
            last_config: None,
            dirs: SystemDirs::from_env(),
            skia: SkiaHost::full_window(),
        }
    }

    fn required_bytes(&self) -> Option<u64> {
        self.payload_layout
            .as_ref()
            .map(|layout| layout.total_bytes)
    }

    fn structural_error(&self) -> Option<String> {
        let text = self.install_dir.trim();
        if text.is_empty() {
            return Some("请输入安装目录".to_string());
        }
        match paths::validate_install_path(std::path::Path::new(text), &self.dirs) {
            Ok(()) => None,
            Err(problem) => Some(problem.message()),
        }
    }

    fn data_preserved_note(&self) -> Option<String> {
        let dir = std::path::Path::new(self.install_dir.trim());
        if dir.join("data").is_dir() {
            Some("已检测到旧版本的 data 数据：覆盖安装将保留。".to_string())
        } else if dir.join(crate::APP_FILE_NAME).is_file() {
            Some("目标目录已有 TooDesktop，将覆盖程序文件并保留 data。".to_string())
        } else {
            None
        }
    }

    fn snapshot(&self, ctx: &egui::Context) -> UiSnapshot {
        let caret_on = ctx.input(|input| ((input.time * 2.0).floor() as i64) % 2 == 0);
        let free_space = if matches!(self.page, Page::Path | Page::Options) {
            crate::win::free_space(std::path::Path::new(self.install_dir.trim()))
        } else {
            None
        };
        UiSnapshot {
            page: self.page,
            version: crate::VERSION.to_string(),
            install_dir: self.install_dir.clone(),
            path_focused: self.path_focused,
            path_caret: self.path_caret,
            path_error: self.path_error.clone().or_else(|| self.structural_error()),
            path_note: self.data_preserved_note(),
            free_space,
            required_bytes: self.required_bytes(),
            options: self.options,
            progress: self.progress.clone(),
            done: self.done.clone(),
            hover: None,
            caret_on,
            payload_error: self.payload_error.clone(),
            running_warning: self.running_warning.clone(),
        }
    }

    fn poll_worker(&mut self) {
        let Some(receiver) = &self.worker else {
            return;
        };
        loop {
            match receiver.try_recv() {
                Ok(WorkerMsg::Progress(progress)) => {
                    self.progress = ProgressView::from_progress(&progress);
                }
                Ok(WorkerMsg::Finished(result)) => {
                    self.worker = None;
                    self.finish_install(result);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.worker = None;
                    if self.page == Page::Progress && self.progress.error.is_none() {
                        self.progress.error = Some("安装线程意外结束（未收到结果）".to_string());
                    }
                    break;
                }
            }
        }
    }

    fn finish_install(&mut self, result: Result<InstallReport, InstallError>) {
        match result {
            Ok(report) => {
                let mut launched = false;
                let mut launch_error = None;
                if self
                    .last_config
                    .as_ref()
                    .map(|c| c.launch_on_finish && !c.silent)
                    .unwrap_or(false)
                {
                    match std::process::Command::new(report.install_dir.join(crate::APP_FILE_NAME))
                        .current_dir(&report.install_dir)
                        .spawn()
                    {
                        Ok(_) => launched = true,
                        Err(error) => launch_error = Some(error.to_string()),
                    }
                }
                self.progress = ProgressView {
                    stage: install::InstallStage::Done,
                    files_done: report.files_written,
                    files_total: report.files_written,
                    bytes_done: report.bytes_written,
                    bytes_total: report.bytes_written,
                    current: "安装完成".to_string(),
                    error: None,
                };
                self.done = Some(DoneView {
                    install_dir: report.install_dir,
                    data_preserved: report.data_preserved,
                    files: report.files_written,
                    bytes: report.bytes_written,
                    shortcuts: report.shortcuts.len(),
                    launched,
                    launch_error,
                    notice: report
                        .partial_state
                        .clone()
                        .or_else(|| report.warnings.first().cloned()),
                });
                self.page = Page::Done;
                self.running_warning = None;
            }
            Err(error) => {
                self.progress.error = Some(error.to_string());
                self.page = Page::Progress;
            }
        }
    }

    fn start_install(&mut self, ctx: &egui::Context) {
        let path = PathBuf::from(self.install_dir.trim());
        if let Err(problem) = paths::validate_for_install(&path, &self.dirs, &paths::probe_writable)
        {
            self.path_error = Some(problem.message());
            self.page = Page::Path;
            return;
        }
        match crate::win::running_instance() {
            Ok(Some(what)) => {
                self.running_warning =
                    Some(format!("TooDesktop 正在运行（{what}），请退出后再安装。"));
                self.page = Page::Options;
                return;
            }
            Ok(None) => {}
            Err(error) => {
                self.running_warning = Some(format!("无法确认运行中实例（{error}），已阻止安装。"));
                self.page = Page::Options;
                return;
            }
        }
        let config = InstallConfig::for_gui(
            path,
            self.options.desktop_shortcut,
            self.options.start_menu_shortcut,
            self.options.launch_on_finish,
        );
        self.begin_install(config, ctx);
    }

    fn replay_install(&mut self, ctx: &egui::Context) {
        let Some(config) = self.last_config.clone() else {
            self.page = Page::Options;
            return;
        };
        self.install_dir = config.install_dir.display().to_string();
        self.path_caret = self.install_dir.chars().count();
        self.start_install(ctx);
    }

    fn begin_install(&mut self, config: InstallConfig, ctx: &egui::Context) {
        self.last_config = Some(config.clone());
        self.install_dir = config.install_dir.display().to_string();
        self.path_caret = self.install_dir.chars().count();
        self.path_error = None;
        self.running_warning = None;
        self.page = Page::Progress;
        let (files_total, bytes_total) = self
            .payload_layout
            .as_ref()
            .map(|layout| (layout.file_count as u64, layout.total_bytes))
            .unwrap_or((0, 0));
        self.progress = ProgressView {
            stage: install::InstallStage::Extract,
            files_done: 0,
            files_total,
            bytes_done: 0,
            bytes_total,
            current: "解压程序文件".to_string(),
            error: None,
        };
        self.worker = Some(spawn_worker(config, ctx.clone()));
        ctx.request_repaint();
    }

    fn choose_folder(&mut self) {
        let current = PathBuf::from(self.install_dir.trim());
        let mut dialog = rfd::FileDialog::new().set_title("选择 TooDesktop 安装位置");
        if current.exists() {
            dialog = dialog.set_directory(current.clone());
        } else if let Some(parent) = current.parent().filter(|p| p.is_dir()) {
            dialog = dialog.set_directory(parent.to_path_buf());
        }
        if let Some(dir) = dialog.pick_folder() {
            self.install_dir = dir.display().to_string();
            self.path_caret = self.install_dir.chars().count();
            self.path_error = None;
        }
    }

    fn continue_from_path(&mut self) {
        let path = PathBuf::from(self.install_dir.trim());
        match paths::validate_for_install(&path, &self.dirs, &paths::probe_writable) {
            Ok(()) => {
                self.install_dir = path.display().to_string();
                self.path_caret = self.install_dir.chars().count();
                self.path_error = None;
                self.running_warning = None;
                self.page = Page::Options;
                self.path_focused = false;
            }
            Err(problem) => {
                self.path_error = Some(problem.message());
                self.page = Page::Path;
            }
        }
    }

    fn handle_action(&mut self, action: Action, ctx: &egui::Context) {
        if action != Action::FocusPath {
            self.path_focused = false;
        }
        match action {
            Action::Cancel | Action::Finish => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Action::Continue => match self.page {
                Page::Welcome => {
                    if self.payload_error.is_none() {
                        self.page = Page::Path;
                        self.path_focused = true;
                        self.path_caret = self.install_dir.chars().count();
                    }
                }
                Page::Path => self.continue_from_path(),
                _ => {}
            },
            Action::Back => {
                self.path_error = None;
                self.running_warning = None;
                self.page = match self.page {
                    Page::Path => Page::Welcome,
                    Page::Options => Page::Path,
                    Page::Progress => Page::Options,
                    _ => Page::Welcome,
                };
            }
            Action::Browse => self.choose_folder(),
            Action::Install => self.start_install(ctx),
            Action::Retry => self.replay_install(ctx),
            Action::FocusPath => {
                self.path_focused = true;
                self.path_caret = self.install_dir.chars().count();
            }
            Action::OpenFolder => {
                if let Some(done) = &self.done {
                    let _ = std::process::Command::new("explorer.exe")
                        .arg(&done.install_dir)
                        .spawn();
                }
            }
            Action::ToggleDesktop => {
                self.options.desktop_shortcut = !self.options.desktop_shortcut;
            }
            Action::ToggleStartMenu => {
                self.options.start_menu_shortcut = !self.options.start_menu_shortcut;
            }
            Action::ToggleLaunch => {
                self.options.launch_on_finish = !self.options.launch_on_finish;
            }
        }
    }

    fn handle_text_input(&mut self, ctx: &egui::Context) {
        if self.page != Page::Path || !self.path_focused {
            return;
        }
        let events = ctx.input(|input| input.events.clone());
        for event in events {
            match event {
                egui::Event::Text(text) => self.insert_text(&text),
                egui::Event::Paste(text) => self.insert_text(&text),
                egui::Event::Ime(egui::ImeEvent::Commit(text)) => self.insert_text(&text),
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    let mut chars: Vec<char> = self.install_dir.chars().collect();
                    let mut caret = self.path_caret.min(chars.len());
                    match key {
                        egui::Key::Backspace if caret > 0 => {
                            chars.remove(caret - 1);
                            caret -= 1;
                            self.install_dir = chars.into_iter().collect();
                            self.path_caret = caret;
                            self.path_error = None;
                        }
                        egui::Key::Delete if caret < chars.len() => {
                            chars.remove(caret);
                            self.install_dir = chars.into_iter().collect();
                            self.path_error = None;
                        }
                        egui::Key::ArrowLeft => {
                            self.path_caret = caret.saturating_sub(1);
                        }
                        egui::Key::ArrowRight => {
                            self.path_caret = (caret + 1).min(chars.len());
                        }
                        egui::Key::Home => self.path_caret = 0,
                        egui::Key::End => self.path_caret = chars.len(),
                        egui::Key::Enter => {
                            self.continue_from_path();
                        }
                        egui::Key::Escape => {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        _ => {
                            let _ = modifiers;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn insert_text(&mut self, text: &str) {
        let cleaned: String = text.chars().filter(|c| !c.is_control()).collect();
        if cleaned.is_empty() {
            return;
        }
        let mut chars: Vec<char> = self.install_dir.chars().collect();
        let caret = self.path_caret.min(chars.len());
        for (offset, ch) in cleaned.chars().enumerate() {
            chars.insert(caret + offset, ch);
        }
        self.path_caret = caret + cleaned.chars().count();
        self.install_dir = chars.into_iter().collect();
        self.path_error = None;
    }
}

fn spawn_worker(config: InstallConfig, ctx: egui::Context) -> Receiver<WorkerMsg> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut last_stage = None;
        let mut last_sent = Instant::now()
            .checked_sub(Duration::from_secs(1))
            .unwrap_or_else(Instant::now);
        let result = install::install_real(&config, &mut |progress| {
            let stage_changed = last_stage != Some(progress.stage);
            if stage_changed || last_sent.elapsed() >= Duration::from_millis(40) {
                last_stage = Some(progress.stage);
                last_sent = Instant::now();
                let _ = sender.send(WorkerMsg::Progress(progress));
                ctx.request_repaint();
            }
        });
        let _ = sender.send(WorkerMsg::Finished(result));
        ctx.request_repaint();
    });
    receiver
}

impl eframe::App for InstallerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_worker();

        let pointer = ctx.input(|input| input.pointer.hover_pos());
        let clicked = ctx.input(|input| input.pointer.primary_clicked());
        let mut snapshot = self.snapshot(&ctx);
        let layout = ui::layout(&snapshot);
        snapshot.hover = pointer.and_then(|pos| layout.hit_test(pos.x, pos.y));
        let clicked_action = pointer
            .filter(|_| clicked)
            .and_then(|pos| layout.hit_test(pos.x, pos.y));
        if clicked && clicked_action.is_none() {
            self.path_focused = false;
        }
        if let Some(action) = clicked_action {
            self.handle_action(action, &ctx);
        }
        self.handle_text_input(&ctx);

        let mut snapshot = self.snapshot(&ctx);
        let layout = ui::layout(&snapshot);
        snapshot.hover = pointer.and_then(|pos| layout.hit_test(pos.x, pos.y));
        if let Some(hover) = snapshot.hover {
            ctx.set_cursor_icon(match hover {
                Action::FocusPath => egui::CursorIcon::Text,
                _ => egui::CursorIcon::PointingHand,
            });
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                ui.set_clip_rect(ctx.content_rect());
                self.skia
                    .paint_with(ui, move |painter| ui::draw_page(painter, &snapshot));
            });

        if self.worker.is_some() || (self.page == Page::Path && self.path_focused) {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.skia.shutdown();
    }
}
