//! too-desktop-egui：egui 桌面壳入口。
//!
//! 用法：
//! ```text
//! too-desktop-egui [--screen <名称>] [--theme <path/to/theme.json>]
//! too-desktop-egui --screenshot <out.png> [--screen <名称>]
//! too-desktop-egui --list-screens
//! ```
//!
//! `--screenshot` 模式：渲染指定屏幕到窗口（默认 1600×1000）后，用
//! Windows API（PrintWindow/BitBlt）截取客户区 PNG 并退出；供逐像素对比
//! （`pxdiff`）验收管线使用。

use std::path::PathBuf;

use too_desktop_egui::{capture, screens, theme};

/// 品牌图标（窗口 / 任务栏），原版 PNG 直引仓库 resources/branding/。
mod icon;

const USAGE: &str = "TooDesktop egui 桌面壳
用法:
  too-desktop-egui [--screen <名称>] [--theme <path/to/theme.json>]
  too-desktop-egui --screenshot <out.png> [--screen <名称>] [--theme <theme.json>]
  too-desktop-egui --skia-card <out.png>      Skia GPU 验证卡 + 逐像素验收（容差 0）
  too-desktop-egui --skia-probe <out.png>     Skia GL/Ganesh 最小探针（Go/No-Go）
  too-desktop-egui --skia-sweep <out.txt>     文字位置 1/4 像素标定扫描
  too-desktop-egui --skia-icon-sweep <out.txt> 图标描边宽度/亚像素原点标定扫描
  too-desktop-egui --list-screens

选项:
  --screen <名称>        初始/截图目标屏幕（--list-screens 查看全部 id）
  --screenshot <out.png> 渲染后截取客户区 PNG 并退出（Windows PrintWindow/BitBlt）
  --skia-card <out.png>  离屏渲染 2000×1250 验证卡，并与 docs/pixel-ref 对应区域逐像素对比
  --skia-probe <out.png> 离屏渲染 Go/No-Go 探针（圆角矩形 + 真实文字）
  --skia-sweep <out.txt> 离屏扫描 10 个文字样本的最佳亚像素位置（标定用）
  --skia-icon-sweep <out.txt> 离屏扫描 6 个图标的描边宽度/亚像素原点（标定用）
  --theme <path>         指定主题 JSON（缺省查找 docs/theme.json，最终回退内置占位主题）
  --list-screens         列出全部屏幕 id
  --help, -h             显示本帮助";

#[derive(Debug, Default)]
struct Cli {
    screenshot: Option<PathBuf>,
    screen: Option<String>,
    theme: Option<PathBuf>,
    list_screens: bool,
    help: bool,
    skia_card: Option<PathBuf>,
    skia_probe: Option<PathBuf>,
    skia_sweep: Option<PathBuf>,
    skia_icon_sweep: Option<PathBuf>,
}

fn parse_cli(args: &[String]) -> Result<Cli, String> {
    let mut cli = Cli::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--screenshot" | "-s" => {
                i += 1;
                cli.screenshot = Some(PathBuf::from(
                    args.get(i).ok_or("--screenshot 需要输出 PNG 路径")?,
                ));
            }
            "--screen" => {
                i += 1;
                cli.screen = Some(args.get(i).ok_or("--screen 需要屏幕名称")?.clone());
            }
            "--theme" => {
                i += 1;
                cli.theme = Some(PathBuf::from(args.get(i).ok_or("--theme 需要 JSON 路径")?));
            }
            "--skia-card" => {
                i += 1;
                cli.skia_card = Some(PathBuf::from(
                    args.get(i).ok_or("--skia-card 需要输出 PNG 路径")?,
                ));
            }
            "--skia-probe" => {
                i += 1;
                cli.skia_probe = Some(PathBuf::from(
                    args.get(i).ok_or("--skia-probe 需要输出 PNG 路径")?,
                ));
            }
            "--skia-sweep" => {
                i += 1;
                cli.skia_sweep = Some(PathBuf::from(
                    args.get(i).ok_or("--skia-sweep 需要输出 txt 路径")?,
                ));
            }
            "--skia-icon-sweep" => {
                i += 1;
                cli.skia_icon_sweep = Some(PathBuf::from(
                    args.get(i).ok_or("--skia-icon-sweep 需要输出 txt 路径")?,
                ));
            }
            "--list-screens" => cli.list_screens = true,
            "--help" | "-h" => cli.help = true,
            other => return Err(format!("未知参数: {other}\n{USAGE}")),
        }
        i += 1;
    }
    Ok(cli)
}

/// 截图前先渲染的帧数（等字体/纹理/窗口映射稳定）。
const WARMUP_FRAMES: u32 = 5;

/// egui 桌面壳。
struct ShellApp {
    theme: theme::Theme,
    current: &'static screens::ScreenDef,
    screenshot: Option<PathBuf>,
    frame_count: u32,
    captured: bool,
    status: String,
    /// Windows：从 exe 内嵌 TooDesktop.ico 取系统尺寸 HICON，保持与 Electron 一致。
    exact_window_icon: Option<icon::ExactWindowIcon>,
}

impl ShellApp {
    /// 截图模式：渲染若干帧后采集客户区 PNG 并退出。
    fn try_screenshot(&mut self) {
        if self.captured {
            return;
        }
        self.frame_count += 1;
        if self.frame_count < WARMUP_FRAMES {
            return;
        }
        let path = self
            .screenshot
            .clone()
            .expect("screenshot 模式必有输出路径");
        match capture::capture_main_window_png(&path) {
            Ok(size) => {
                println!(
                    "screenshot saved: {} ({}x{}) screen={}",
                    path.display(),
                    size.width,
                    size.height,
                    self.current.id
                );
                self.captured = true;
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("screenshot failed: {e}");
                std::process::exit(3);
            }
        }
    }
}

impl eframe::App for ShellApp {
    /// egui 0.37：App 收到根 Ui；面板对同一根 Ui 依次 show。
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // eframe 每帧可能用 PNG 的 Lanczos3 缩略图重设窗口图标；这里保持在
        // Windows 从内嵌 .ico 取帧的版本（与 Electron 逐像素一致）。
        if let Some(icon) = &self.exact_window_icon {
            icon.ensure();
        }
        let ctx = ui.ctx().clone();
        let screenshot_mode = self.screenshot.is_some();
        let current = self.current;
        let theme = &self.theme;

        if !screenshot_mode {
            egui::Panel::left("screen-switcher")
                .resizable(true)
                .default_size(220.0)
                .show(ui, |ui| {
                    ui.heading("屏幕切换（开发面板）");
                    ui.add_space(theme.spacing.sm);
                    ui.label(
                        egui::RichText::new("像素级复刻验收：选择屏幕后可用 --screenshot 截图对比")
                            .size(theme.typography.sizes.xs)
                            .color(theme.colors.text_muted.to_egui()),
                    );
                    ui.add_space(theme.spacing.md);
                    for def in screens::SCREENS {
                        let selected = def.id == current.id;
                        if ui
                            .selectable_label(selected, format!("{}  ({})", def.label, def.id))
                            .on_hover_text(def.note)
                            .clicked()
                        {
                            self.current = def;
                        }
                    }
                    ui.add_space(theme.spacing.lg);
                    ui.separator();
                    ui.label(
                        egui::RichText::new(format!(
                            "命令行: too-desktop-egui --screenshot out.png --screen {}",
                            self.current.id
                        ))
                        .monospace()
                        .size(theme.typography.sizes.xs)
                        .color(theme.colors.text_secondary.to_egui()),
                    );
                });

            egui::Panel::bottom("status-bar").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(&self.status)
                            .size(theme.typography.sizes.xs)
                            .color(theme.colors.text_muted.to_egui()),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("截取当前屏幕 PNG").clicked() {
                            let path =
                                PathBuf::from(format!("out/capture-{}.png", self.current.id));
                            match capture::capture_main_window_png(&path) {
                                Ok(size) => {
                                    self.status = format!(
                                        "已截取 {} ({}x{})",
                                        path.display(),
                                        size.width,
                                        size.height
                                    );
                                }
                                Err(e) => {
                                    self.status = format!("截图失败: {e}");
                                }
                            }
                        }
                    });
                });
            });
        }

        egui::CentralPanel::default().show(ui, |ui| {
            screens::render_screen(ui, theme, current);
        });

        if screenshot_mode {
            // 截图模式下持续请求重绘，直到采集完成。
            ctx.request_repaint();
            self.try_screenshot();
        }
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match parse_cli(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };

    if cli.help {
        println!("{USAGE}");
        return Ok(());
    }

    if cli.list_screens {
        for def in screens::SCREENS {
            println!("{:<18} {}  — {}", def.id, def.label, def.note);
        }
        return Ok(());
    }

    // Skia GPU 无窗口模式（不创建 eframe 窗口）。
    if let Some(out) = &cli.skia_probe {
        if let Err(e) = too_desktop_egui::skia_painter::probe(out) {
            eprintln!("skia-probe 失败: {e}");
            std::process::exit(3);
        }
        return Ok(());
    }
    if let Some(out) = &cli.skia_sweep {
        if let Err(e) = too_desktop_egui::skia_painter::sweep::sweep(out) {
            eprintln!("skia-sweep 失败: {e}");
            std::process::exit(3);
        }
        return Ok(());
    }
    if let Some(out) = &cli.skia_icon_sweep {
        if let Err(e) = too_desktop_egui::skia_painter::icon_sweep::sweep(out) {
            eprintln!("skia-icon-sweep 失败: {e}");
            std::process::exit(3);
        }
        return Ok(());
    }
    if let Some(out) = &cli.skia_card {
        match too_desktop_egui::skia_painter::card::run(out) {
            Ok(report) => {
                if report.all_identical() {
                    println!(
                        "skia-card OK: {} 个区域全部 0 差异（容差 0，验证 {} 像素）→ {}",
                        report.tiles.len(),
                        report.total_pixels,
                        report.png.display()
                    );
                    return Ok(());
                }
                eprintln!(
                    "skia-card FAIL: 差异 {} 像素（容差 0）→ 热力图 {}",
                    report.total_diff,
                    report.diff_png.display()
                );
                std::process::exit(1);
            }
            Err(e) => {
                eprintln!("skia-card 失败: {e}");
                std::process::exit(3);
            }
        }
    }

    // 屏幕解析
    let current = match &cli.screen {
        Some(id) => match screens::find_screen(id) {
            Some(def) => def,
            None => {
                eprintln!("未知屏幕: {id}（--list-screens 查看全部）");
                std::process::exit(2);
            }
        },
        None => screens::default_screen(),
    };

    // 主题加载（docs/theme.json → 内置占位）
    let loaded = theme::load_theme(cli.theme.as_deref());
    match &loaded.source {
        theme::ThemeSource::File(p) => eprintln!("[theme] 加载 {}", p.display()),
        theme::ThemeSource::Builtin => eprintln!("[theme] 使用内置占位主题"),
    }
    for w in &loaded.warnings {
        eprintln!("[theme] {w}");
    }
    let base_dir: Option<PathBuf> = match &loaded.source {
        theme::ThemeSource::File(p) => p.parent().map(|d| d.to_path_buf()),
        theme::ThemeSource::Builtin => None,
    };
    let theme_tokens: theme::Theme = loaded.theme.clone();

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("TooDesktop")
            .with_inner_size([1600.0, 1000.0])
            .with_min_inner_size([960.0, 640.0])
            // 原版资源 branding/icon-256.png（== TooDesktop.ico 的 256 帧）；
            // eframe 在 Windows 上按系统 ICON_BIG/ICON_SMALL 尺寸 Lanczos3 缩放后
            // WM_SETICON，窗口与任务栏图标均来自同一张原版 PNG。
            .with_icon(icon::viewport_icon()),
        ..Default::default()
    };

    let screenshot = cli.screenshot.clone();
    eframe::run_native(
        "TooDesktop",
        native_options,
        Box::new(move |cc| {
            let apply_report = theme_tokens.apply(&cc.egui_ctx, base_dir.as_deref());
            for w in &apply_report.font_warnings {
                eprintln!("[theme] {w}");
            }
            let status = format!(
                "主题「{}」已应用；字体告警 {} 条",
                apply_report.theme_name,
                apply_report.font_warnings.len()
            );
            // 窗口/任务栏最终图标：Windows 从 exe 内嵌 TooDesktop.ico 按系统尺寸取帧，
            // 与 Electron 的 icon 加载路径一致；失败时保留 with_icon 的 PNG 图标。
            let exact_window_icon = icon::exact_window_icon_from(&cc);
            Ok(Box::new(ShellApp {
                theme: theme_tokens,
                current,
                screenshot,
                frame_count: 0,
                captured: false,
                status,
                exact_window_icon,
            }))
        }),
    )
}
