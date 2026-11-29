//! 卸载器窗口：小型 egui 确认页（同一主题令牌 + 内嵌主程序字体）。
//!
//! 卸载器必须"小型"：只用 egui 控件，不初始化 Skia；但颜色/字体/图标仍来自主程序资产。
//! 卸载完成后由 cleanup 子进程在窗口退出后删除安装目录（见 `win::spawn_self_cleanup`）。

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui;
use egui::RichText;

use crate::gui::UninstallerStart;
use crate::theme_embed::{self, PRIMARY_INK};
use crate::uninstall::{self, UninstallConfig, UninstallError, UninstallReport};

#[derive(Debug, Clone)]
enum Msg {
    Progress(String),
    Done(Result<UninstallReport, UninstallError>),
}

enum Phase {
    Confirm,
    Running,
    Done(UninstallReport),
    Error(String),
}

pub fn run_uninstaller(start: UninstallerStart) -> eframe::Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("TooDesktop 卸载程序")
            .with_inner_size([560.0, 400.0])
            .with_min_inner_size([560.0, 400.0])
            .with_max_inner_size([560.0, 400.0])
            .with_resizable(false)
            .with_icon(crate::ui::viewport_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "TooDesktop 卸载程序",
        native_options,
        Box::new(move |cc| {
            theme_embed::apply_egui_theme(&cc.egui_ctx);
            Ok(Box::new(UninstallApp::new(start.install_dir)))
        }),
    )
}

struct UninstallApp {
    install_dir: PathBuf,
    delete_data: bool,
    phase: Phase,
    status: String,
    worker: Option<Receiver<Msg>>,
    pending_cleanup: Option<(PathBuf, bool)>,
    icon: Option<egui::TextureHandle>,
}

impl UninstallApp {
    fn new(install_dir: PathBuf) -> Self {
        Self {
            install_dir,
            delete_data: false,
            phase: Phase::Confirm,
            status: String::new(),
            worker: None,
            pending_cleanup: None,
            icon: None,
        }
    }

    fn start(&mut self, ctx: &egui::Context) {
        let config = UninstallConfig {
            install_dir: self.install_dir.clone(),
            delete_data: self.delete_data,
            silent: false,
        };
        self.phase = Phase::Running;
        self.status = "正在卸载…".to_string();
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = uninstall::uninstall_real(&config, &mut |text| {
                let _ = sender.send(Msg::Progress(text.to_string()));
                ctx.request_repaint();
            });
            let _ = sender.send(Msg::Done(result));
            ctx.request_repaint();
        });
        self.worker = Some(receiver);
    }

    fn poll(&mut self) {
        let Some(receiver) = &self.worker else {
            return;
        };
        loop {
            match receiver.try_recv() {
                Ok(Msg::Progress(text)) => self.status = text,
                Ok(Msg::Done(result)) => {
                    self.worker = None;
                    match result {
                        Ok(report) => {
                            if report.needs_cleanup {
                                self.pending_cleanup =
                                    Some((report.install_dir.clone(), !report.data_preserved));
                            }
                            self.status = "卸载完成".to_string();
                            self.phase = Phase::Done(report);
                        }
                        Err(error) => {
                            self.phase = Phase::Error(error.to_string());
                        }
                    }
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.phase = Phase::Error("卸载线程意外结束".to_string());
                    break;
                }
            }
        }
    }

    fn close(&self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

impl eframe::App for UninstallApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll();
        let theme = theme_embed::embedded_theme();
        let palette = theme.colors.clone();
        let bg = palette.background.to_egui();
        let panel = palette.surface.to_egui();
        let line = palette.border.to_egui();
        let text = palette.text_primary.to_egui();
        let secondary = palette.text_secondary.to_egui();
        let muted = palette.text_muted.to_egui();
        let primary = palette.primary.to_egui();
        let danger = palette.danger.to_egui();

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(bg).inner_margin(24))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let texture = self.icon.get_or_insert_with(|| {
                        let icon = crate::ui::viewport_icon();
                        ui.ctx().load_texture(
                            "uninstaller-icon",
                            egui::ColorImage::from_rgba_unmultiplied(
                                [icon.width as usize, icon.height as usize],
                                &icon.rgba,
                            ),
                            egui::TextureOptions::LINEAR,
                        )
                    });
                    ui.add(egui::Image::new((texture.id(), egui::vec2(34.0, 34.0))));
                    ui.add_space(10.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("TooDesktop").size(20.0).color(text));
                        ui.label(
                            RichText::new(format!("卸载程序 {}", crate::VERSION))
                                .size(11.0)
                                .color(muted),
                        );
                    });
                });
                ui.add_space(18.0);
                egui::Frame::NONE
                    .fill(panel)
                    .stroke(egui::Stroke::new(1.0, line))
                    .corner_radius(16)
                    .inner_margin(20)
                    .show(ui, |ui| match &self.phase {
                        Phase::Confirm => {
                            ui.label(RichText::new("卸载 TooDesktop").size(20.0).color(text));
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(
                                    "将删除程序文件、桌面与开始菜单快捷方式，以及卸载注册信息。",
                                )
                                .size(13.0)
                                .color(secondary),
                            );
                            ui.add_space(10.0);
                            ui.label(RichText::new("安装位置").size(11.0).color(muted));
                            ui.label(
                                RichText::new(self.install_dir.display().to_string())
                                    .size(12.5)
                                    .color(text),
                            );
                            ui.add_space(12.0);
                            ui.checkbox(
                                &mut self.delete_data,
                                RichText::new("同时删除用户数据（data 文件夹）").color(text),
                            );
                            ui.label(
                                RichText::new(
                                    "data 文件夹包含模型、聊天记录、登录状态等。默认保留；勾选后不可恢复。",
                                )
                                .size(11.0)
                                .color(if self.delete_data { danger } else { muted }),
                            );
                            if !self.install_dir.exists() {
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new(
                                        "目标目录不存在：仍会清理快捷方式与卸载注册信息。",
                                    )
                                    .size(11.0)
                                    .color(danger),
                                );
                            }
                        }
                        Phase::Running => {
                            ui.label(RichText::new("正在卸载…").size(20.0).color(text));
                            ui.add_space(14.0);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new(&self.status).size(12.5).color(secondary));
                            });
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new(
                                    "卸载器退出后会由清理进程删除剩余文件（包括卸载器自身）。",
                                )
                                .size(11.0)
                                .color(muted),
                            );
                        }
                        Phase::Done(report) => {
                            ui.label(RichText::new("卸载完成").size(20.0).color(text));
                            ui.add_space(8.0);
                            let data = if report.data_preserved {
                                "已保留 data 用户数据。"
                            } else {
                                "已删除 data 用户数据。"
                            };
                            ui.label(
                                RichText::new(format!(
                                    "已删除 {} 个文件（{}），{}",
                                    report.files_removed,
                                    crate::paths::format_bytes(report.bytes_freed),
                                    data
                                ))
                                .size(12.5)
                                .color(secondary),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(format!(
                                    "快捷方式 {} 个 · 卸载注册信息 {}",
                                    report.shortcuts_removed,
                                    if report.registry_removed {
                                        "已删除"
                                    } else {
                                        "未删除（见告警）"
                                    }
                                ))
                                .size(11.5)
                                .color(muted),
                            );
                            for warning in &report.warnings {
                                ui.label(
                                    RichText::new(format!("告警：{warning}"))
                                        .size(11.0)
                                        .color(danger),
                                );
                            }
                        }
                        Phase::Error(error) => {
                            ui.label(RichText::new("卸载失败").size(20.0).color(danger));
                            ui.add_space(8.0);
                            ui.label(RichText::new(error.as_str()).size(12.5).color(secondary));
                        }
                    });
                ui.add_space(14.0);
                let phase_kind = match &self.phase {
                    Phase::Confirm => 0,
                    Phase::Running => 1,
                    Phase::Done(_) => 2,
                    Phase::Error(_) => 3,
                };
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    match phase_kind {
                        0 => {
                            let uninstall = ui.add_sized(
                                [112.0, 36.0],
                                egui::Button::new(
                                    RichText::new("卸载").size(13.0).color(PRIMARY_INK),
                                )
                                .fill(primary)
                                .corner_radius(8),
                            );
                            if uninstall.clicked() {
                                self.start(&ctx);
                            }
                            let cancel = ui.add_sized(
                                [96.0, 36.0],
                                egui::Button::new(RichText::new("取消").size(13.0).color(text))
                                    .fill(palette.surface_alt.to_egui())
                                    .stroke(egui::Stroke::new(1.0, line))
                                    .corner_radius(8),
                            );
                            if cancel.clicked() {
                                self.close(&ctx);
                            }
                        }
                        1 => {
                            let _ = ui.add_enabled(
                                false,
                                egui::Button::new(RichText::new("正在卸载…").size(13.0)),
                            );
                        }
                        2 => {
                            let close = ui.add_sized(
                                [112.0, 36.0],
                                egui::Button::new(
                                    RichText::new("关闭").size(13.0).color(PRIMARY_INK),
                                )
                                .fill(primary)
                                .corner_radius(8),
                            );
                            if close.clicked() {
                                self.close(&ctx);
                            }
                        }
                        _ => {
                            let retry = ui.add_sized(
                                [96.0, 36.0],
                                egui::Button::new(RichText::new("重试").size(13.0).color(text))
                                    .fill(palette.surface_alt.to_egui())
                                    .stroke(egui::Stroke::new(1.0, line))
                                    .corner_radius(8),
                            );
                            if retry.clicked() {
                                self.start(&ctx);
                            }
                            let close = ui.add_sized(
                                [96.0, 36.0],
                                egui::Button::new(RichText::new("关闭").size(13.0).color(text))
                                    .fill(palette.surface_alt.to_egui())
                                    .stroke(egui::Stroke::new(1.0, line))
                                    .corner_radius(8),
                            );
                            if close.clicked() {
                                self.close(&ctx);
                            }
                        }
                    }
                });
            });
        if self.worker.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some((dir, keep_data)) = self.pending_cleanup.take() {
            if let Err(error) = crate::win::spawn_self_cleanup(&dir, keep_data) {
                eprintln!("[uninstall] 启动清理进程失败: {error}");
            }
        }
    }
}
