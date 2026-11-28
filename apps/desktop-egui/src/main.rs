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
use std::time::Duration;

use too_desktop_egui::{capture, screens, theme};

/// 品牌图标（窗口 / 任务栏），原版 PNG 直引仓库 resources/branding/。
mod icon;

const USAGE: &str = "TooDesktop egui 桌面壳
用法:
  too-desktop-egui [--screen <名称>] [--theme <path/to/theme.json>]
  too-desktop-egui --screenshot <out.png> [--screen <名称>] [--theme <theme.json>]
  too-desktop-egui --skia-card <out.png>      Skia GPU 验证卡 + 逐像素验收（容差 0）
  too-desktop-egui --skia-screen <out.png> [--screen <名称>]  Skia GPU 整屏离屏渲染 + 逐像素验收
  too-desktop-egui --skia-probe <out.png>     Skia GL/Ganesh 最小探针（Go/No-Go）
  too-desktop-egui --skia-sweep <out.txt>     文字位置 1/4 像素标定扫描
  too-desktop-egui --skia-icon-sweep <out.txt> 图标描边宽度/亚像素原点标定扫描
  too-desktop-egui --media-demo <文件>        播放视频（egui 窗口 + fps/分辨率/alpha 状态行）
  too-desktop-egui --media-bench <文件>       无窗口解码基准（JSON 输出）
  too-desktop-egui --list-screens

选项:
  --screen <名称>        初始/截图目标屏幕（--list-screens 查看全部 id）
  --screenshot <out.png> 渲染后截取客户区 PNG 并退出（Windows PrintWindow/BitBlt）
  --skia-card <out.png>  离屏渲染 2000×1250 验证卡，并与 docs/pixel-ref 对应区域逐像素对比
  --skia-screen <out.png> 离屏渲染 2000×1250 整屏（迁移到 Skia 的屏幕），并与参考图逐像素对比
  --skia-probe <out.png> 离屏渲染 Go/No-Go 探针（圆角矩形 + 真实文字）
  --skia-sweep <out.txt> 离屏扫描 10 个文字样本的最佳亚像素位置（标定用）
  --skia-icon-sweep <out.txt> 离屏扫描 6 个图标的描边宽度/亚像素原点（标定用）
  --theme <path>         指定主题 JSON（缺省查找 docs/theme.json，最终回退内置占位主题）
  --media-demo <文件>    媒体演示：播放/暂停/seek/循环，状态行显示 fps/分辨率/alpha/掉帧
  --media-exit-secs <秒> 演示首帧后自动打印统计 JSON 并退出（截图证据用）
  --media-shot <png>     演示自动退出前截整窗 PNG；未指定 exit-secs 时默认 3 秒
  --media-bench <文件>   纯解码基准：输出 probe/open/首帧/解码 fps/p50/p95 JSON
  --media-bench-frames <n> 基准最多解码 n 帧（缺省整段）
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
    skia_screen: Option<PathBuf>,
    skia_probe: Option<PathBuf>,
    skia_sweep: Option<PathBuf>,
    skia_icon_sweep: Option<PathBuf>,
    media_demo: Option<PathBuf>,
    media_exit_secs: Option<f64>,
    media_shot: Option<PathBuf>,
    media_bench: Option<PathBuf>,
    media_bench_frames: Option<u64>,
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
            "--skia-screen" => {
                i += 1;
                cli.skia_screen = Some(PathBuf::from(
                    args.get(i).ok_or("--skia-screen 需要输出 PNG 路径")?,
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
            "--media-demo" => {
                i += 1;
                cli.media_demo = Some(PathBuf::from(
                    args.get(i).ok_or("--media-demo 需要视频文件路径")?,
                ));
            }
            "--media-exit-secs" => {
                i += 1;
                let text = args.get(i).ok_or("--media-exit-secs 需要秒数")?;
                let seconds: f64 = text
                    .parse()
                    .map_err(|_| format!("--media-exit-secs 需要非负数字: {text}"))?;
                if !seconds.is_finite() || seconds < 0.0 {
                    return Err(format!("--media-exit-secs 需要非负数字: {text}"));
                }
                cli.media_exit_secs = Some(seconds);
            }
            "--media-shot" => {
                i += 1;
                cli.media_shot = Some(PathBuf::from(
                    args.get(i).ok_or("--media-shot 需要输出 PNG 路径")?,
                ));
            }
            "--media-bench" => {
                i += 1;
                cli.media_bench = Some(PathBuf::from(
                    args.get(i).ok_or("--media-bench 需要视频文件路径")?,
                ));
            }
            "--media-bench-frames" => {
                i += 1;
                let text = args.get(i).ok_or("--media-bench-frames 需要帧数")?;
                let frames: u64 = text
                    .parse()
                    .map_err(|_| format!("--media-bench-frames 需要正整数: {text}"))?;
                if frames == 0 {
                    return Err(format!("--media-bench-frames 需要正整数: {text}"));
                }
                cli.media_bench_frames = Some(frames);
            }
            "--list-screens" => cli.list_screens = true,
            "--help" | "-h" => cli.help = true,
            other => return Err(format!("未知参数: {other}\n{USAGE}")),
        }
        i += 1;
    }
    if cli.media_demo.is_some() && cli.media_bench.is_some() {
        return Err("--media-demo 与 --media-bench 不能同时使用".into());
    }
    if cli.media_demo.is_none() {
        if cli.media_exit_secs.is_some() {
            return Err("--media-exit-secs 只能与 --media-demo 一起使用".into());
        }
        if cli.media_shot.is_some() {
            return Err("--media-shot 只能与 --media-demo 一起使用".into());
        }
    }
    if cli.media_bench.is_none() && cli.media_bench_frames.is_some() {
        return Err("--media-bench-frames 只能与 --media-bench 一起使用".into());
    }
    Ok(cli)
}

/// 截图前先渲染的帧数（等字体/纹理/窗口映射稳定）。
const WARMUP_FRAMES: u32 = 5;

/// 像素验收的参考图坐标系：1600×1000 CSS @ 125% = 2000×1250 设备像素。
///
/// 截图模式把窗口客户区钉死到这个尺寸、并把 egui 的 `pixels_per_point` 固定为 1.25，
/// 这样采集机的显示缩放（100%/125%/150%）不影响验收结果（参考图与 pxdiff 都是设备像素）。
const REF_DPI: f32 = 1.25;
const REF_SIZE_PX: (u32, u32) = (2000, 1250);

/// egui 桌面壳。
struct ShellApp {
    theme: theme::Theme,
    current: &'static screens::ScreenDef,
    screenshot: Option<PathBuf>,
    frame_count: u32,
    captured: bool,
    status: String,
    /// Skia GPU 整屏绘制（已在 `CreationContext` 里复用 eframe 的 GL 上下文）。
    skia: too_desktop_egui::skia_painter::live::SkiaHost,
    /// 截图模式：已把 DPI/客户区钉到参考图坐标系（只做一次）。
    ref_geometry_locked: bool,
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
        // 客户区必须是参考图的设备像素尺寸，否则这一帧不采集、先把窗口调整好。
        if let Some(hwnd) = capture::find_main_window() {
            match capture::client_size(hwnd) {
                Ok(size) if (size.width, size.height) == REF_SIZE_PX => {}
                Ok(_) => {
                    if let Err(e) = capture::set_client_size(hwnd, REF_SIZE_PX.0, REF_SIZE_PX.1) {
                        eprintln!("screenshot aborted: 固定客户区尺寸失败: {e}");
                        std::process::exit(3);
                    }
                    return;
                }
                Err(e) => {
                    eprintln!("screenshot aborted: 读取客户区尺寸失败: {e}");
                    std::process::exit(3);
                }
            }
        }
        if self.frame_count < WARMUP_FRAMES {
            return;
        }
        // Skia 初始化/绘制失败时不要落一张空白图（会让 pxdiff 误判成"结构差异"）。
        if let Some(e) = self.skia.error() {
            eprintln!("screenshot aborted: Skia GPU 绘制失败: {e}");
            std::process::exit(4);
        }
        let path = self
            .screenshot
            .clone()
            .expect("screenshot 模式必有输出路径");
        match capture::capture_main_window_png(&path) {
            Ok(size) => {
                println!(
                    "screenshot saved: {} ({}x{}) screen={} skia_frames={}",
                    path.display(),
                    size.width,
                    size.height,
                    self.current.id,
                    self.skia.frames()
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

        // 截图模式：把 egui 的缩放钉到 125%，客户区钉到 2000×1250 设备像素，
        // 使 `--screenshot` 的产物与 `docs/pixel-ref/*.png` 同坐标系（与采集机显示缩放无关）。
        // 窗口尺寸在 `try_screenshot` 里再校验一次（首帧窗口可能还没映射）。
        if screenshot_mode && !self.ref_geometry_locked {
            ctx.set_pixels_per_point(REF_DPI);
            self.ref_geometry_locked = true;
        }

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
            screens::render_screen(ui, theme, current, &self.skia);
            // 「设置 → 模型」的三个真实按钮（打开模型文件夹 / 重新检测 / 开始下载）。
            // 只做不可见命中区，不参与绘制；截图模式没有点击事件，像素不受影响。
            too_desktop_egui::settings_models::interact(ui, current.id);
        });

        if screenshot_mode {
            // 截图模式下持续请求重绘，直到采集完成。
            ctx.request_repaint();
            self.try_screenshot();
        }
    }

    /// eframe 在 GL 上下文销毁**之前**调用：显式销毁 Skia 会话。
    ///
    /// Ganesh 释放纹理要调用 GL，`DirectContext` 必须先于 WGL 上下文析构，
    /// 否则进程会在退出时挂死（见 `docs/skia-canvas-report.md` §1.2 要点 5）。
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.skia.shutdown();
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

    // 媒体层入口（不创建 Skia 屏幕），先于 skia-* 模式处理。
    if let Some(path) = &cli.media_bench {
        if !path.is_file() {
            eprintln!("媒体文件不存在: {}", path.display());
            std::process::exit(2);
        }
        match too_desktop_egui::logic::media::bench_decode(path, cli.media_bench_frames) {
            Ok(report) => {
                let (working_set, peak) = too_desktop_egui::skia_painter::gpu::process_memory_mib();
                match serde_json::to_string(&report) {
                    Ok(json) => println!("media-bench: {json}"),
                    Err(error) => {
                        eprintln!("media-bench JSON 序列化失败: {error}");
                        std::process::exit(3);
                    }
                }
                println!(
                    "media-bench-memory: {}",
                    serde_json::json!({
                        "working_set_mib": (working_set * 1000.0).round() / 1000.0,
                        "peak_working_set_mib": (peak * 1000.0).round() / 1000.0,
                    })
                );
                return Ok(());
            }
            Err(error) => {
                eprintln!("media-bench 失败: {error}");
                std::process::exit(3);
            }
        }
    }
    if let Some(path) = &cli.media_demo {
        if !path.is_file() {
            eprintln!("媒体文件不存在: {}", path.display());
            std::process::exit(2);
        }
        let exit_after = match (cli.media_exit_secs, cli.media_shot.is_some()) {
            (Some(seconds), _) => Some(Duration::from_secs_f64(seconds)),
            (None, true) => Some(Duration::from_secs(3)),
            (None, false) => None,
        };
        return too_desktop_egui::media_demo::run(
            path.clone(),
            too_desktop_egui::media_demo::DemoOptions {
                exit_after,
                screenshot: cli.media_shot.clone(),
            },
        );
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
    if let Some(out) = &cli.skia_screen {
        let screen = match &cli.screen {
            Some(id) => match screens::find_screen(id) {
                Some(def) => def,
                None => {
                    eprintln!("未知屏幕: {id}（--list-screens 查看全部）");
                    std::process::exit(2);
                }
            },
            None => screens::find_screen("settings-models").expect("settings-models 已注册"),
        };
        match too_desktop_egui::skia_painter::screen::run(out, screen) {
            Ok(report) => {
                if report.within_baseline() {
                    return Ok(());
                }
                eprintln!(
                    "skia-screen FAIL: 差异 {:.4}% 超出单屏基线 {:.2}%",
                    report.diff_ratio * 100.0,
                    too_desktop_egui::skia_painter::screen::DIFF_BUDGET * 100.0
                );
                std::process::exit(1);
            }
            Err(e) => {
                eprintln!("skia-screen 失败: {e}");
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
    let screenshot_mode = screenshot.is_some();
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
                skia: if screenshot_mode {
                    too_desktop_egui::skia_painter::live::SkiaHost::full_window()
                } else {
                    too_desktop_egui::skia_painter::live::SkiaHost::default()
                },
                ref_geometry_locked: false,
                exact_window_icon,
            }))
        }),
    )
}
