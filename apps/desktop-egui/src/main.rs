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
//!
//! 交互模式：`Esc` 关闭窗口，`F1` 打开/收起开发面板；屏幕本身用 `--screen` 的
//! 初始值，点击已绘制侧栏项切屏、点击顶栏右上三键最小化/最大化(还原)/关闭
//! （命中表见 `shell_nav`，不新增任何绘制）。截图模式不注册导航，`--screen`
//! 仍然直接决定渲染目标。

use std::path::PathBuf;
use std::time::Duration;

use too_desktop_egui::shell_nav::{self, NavItem, ShellHit, WindowControl};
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
  --help, -h             显示本帮助

交互模式按键:
  Esc                     关闭窗口
  F1                      打开 / 收起开发面板（屏幕切换、截图）
  侧栏项                  点击切屏（角色/AI 创作/演出工作室/聊天/设置）
  顶栏右上三键            最小化 / 最大化(还原) / 关闭（原版 titleBarOverlay 区域）";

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
    /// 当前屏幕（导航状态）。启动值来自 `--screen`，缺省 `screens::default_screen()`
    /// （= `chat`，见 README「交互模式默认缺省 chat」）；截图模式不响应导航。
    current_screen: &'static screens::ScreenDef,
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
    /// 交互模式：浮动开发面板是否展开（F1 切换；默认收起，避免遮住侧栏/顶栏命中区）。
    dev_panel_open: bool,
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
                    self.current_screen.id,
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

    /// 应用一次外壳命中（侧栏切屏或窗口三键）。
    fn apply_shell_hit(&mut self, ctx: &egui::Context, hit: ShellHit) {
        match hit {
            ShellHit::Sidebar(item) => self.navigate(ctx, item),
            ShellHit::Window(WindowControl::Minimize) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            // egui 0.37 没有 `ToggleMaximized`：读当前视口状态后发 `Maximized(!state)`，
            // 等价于原版最大化/还原双向键。
            ShellHit::Window(WindowControl::MaximizeRestore) => {
                let maximized = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            }
            ShellHit::Window(WindowControl::Close) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// 侧栏切屏：命中表里的目标屏直接重绘目标屏；未迁移项只回执，不改当前屏。
    fn navigate(&mut self, ctx: &egui::Context, item: NavItem) {
        let Some(target) = item.screen_id() else {
            self.status = format!(
                "侧栏「{}」：{}",
                item.label(),
                item.unavailable_reason().unwrap_or("本轮没有对应屏幕")
            );
            ctx.request_repaint();
            return;
        };
        let def = screens::find_screen(target).expect("命中表里的屏幕均已注册");
        if def.id != self.current_screen.id {
            self.current_screen = def;
            self.status = format!("侧栏「{}」→ 屏幕 {}「{}」", item.label(), def.id, def.label);
            ctx.request_repaint();
        }
    }

    /// 浮动开发面板（F1）：屏幕切换、状态回执、窗口截图。只在交互模式显示。
    fn show_dev_panel(&mut self, ctx: &egui::Context) {
        if !self.dev_panel_open {
            return;
        }
        let current_id = self.current_screen.id;
        let status = self.status.clone();
        let theme = &self.theme;
        let mut open = true;
        let mut next_screen: Option<&'static screens::ScreenDef> = None;
        let mut capture_clicked = false;

        egui::Window::new("开发面板")
            .open(&mut open)
            .default_pos([260.0, 64.0])
            .default_width(320.0)
            .resizable(true)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new("屏幕切换 / 像素验收")
                        .size(theme.typography.sizes.sm)
                        .color(theme.colors.text_secondary.to_egui()),
                );
                ui.add_space(theme.spacing.sm);
                for def in screens::SCREENS {
                    let selected = def.id == current_id;
                    if ui
                        .selectable_label(selected, format!("{}  ({})", def.label, def.id))
                        .on_hover_text(def.note)
                        .clicked()
                    {
                        next_screen = Some(def);
                    }
                }
                ui.add_space(theme.spacing.sm);
                ui.separator();
                ui.label(
                    egui::RichText::new(status)
                        .size(theme.typography.sizes.xs)
                        .color(theme.colors.text_muted.to_egui()),
                );
                ui.add_space(theme.spacing.sm);
                if ui.button("截取当前屏幕 PNG").clicked() {
                    capture_clicked = true;
                }
                ui.label(
                    egui::RichText::new("Esc 关闭窗口 · F1 收起本面板 · 侧栏与顶栏右上三键可点击")
                        .size(theme.typography.sizes.xs)
                        .color(theme.colors.text_muted.to_egui()),
                );
            });

        // egui 窗口右上角的关闭按钮会把 `open` 置 false。
        self.dev_panel_open = open;
        if let Some(def) = next_screen {
            if def.id != self.current_screen.id {
                self.current_screen = def;
                self.status = format!("开发面板 → 屏幕 {}「{}」", def.id, def.label);
                ctx.request_repaint();
            }
        }
        if capture_clicked {
            let path = PathBuf::from(format!("out/capture-{}.png", self.current_screen.id));
            match capture::capture_main_window_png(&path) {
                Ok(size) => {
                    self.status =
                        format!("已截取 {} ({}x{})", path.display(), size.width, size.height);
                }
                Err(e) => {
                    self.status = format!("截图失败: {e}");
                }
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

        // 截图模式：把 egui 的缩放钉到 125%，客户区钉到 2000×1250 设备像素，
        // 使 `--screenshot` 的产物与 `docs/pixel-ref/*.png` 同坐标系（与采集机显示缩放无关）。
        // 窗口尺寸在 `try_screenshot` 里再校验一次（首帧窗口可能还没映射）。
        if screenshot_mode && !self.ref_geometry_locked {
            ctx.set_pixels_per_point(REF_DPI);
            self.ref_geometry_locked = true;
        }

        // 键盘：Esc 关闭窗口；F1 打开/收起浮动开发面板。
        // 截图模式不接键盘，避免干扰采集（采集期间也没有用户输入）。
        if !screenshot_mode {
            if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            if ctx.input(|input| input.key_pressed(egui::Key::F1)) {
                self.dev_panel_open = !self.dev_panel_open;
            }
        }

        let current = self.current_screen;
        let mut shell_hit = None;
        {
            let theme = &self.theme;
            egui::CentralPanel::default().show(ui, |ui| {
                if !screenshot_mode {
                    // `CentralPanel` 默认有 8pt 内边距；顶栏 y=0..44 与关闭键 x 到 1600
                    // 的命中区会被裁掉。这里只把**交互模式**的 egui 裁剪扩到整窗——
                    // 不新增任何绘制，截图模式不受影响。
                    ui.set_clip_rect(ctx.content_rect());
                }
                // 屏幕绘制与改动前完全一致：导航只在绘制之后注册不可见命中区。
                screens::render_screen(ui, theme, current, &self.skia);
                if !screenshot_mode {
                    // 侧栏切屏 + 标题栏三键（命中表见 `shell_nav`）。
                    shell_hit = shell_nav::interact(ui, current.id);
                    // 「设置 → 模型」的三个真实按钮（打开模型文件夹 / 重新检测 / 开始下载）。
                    // 只做不可见命中区，不参与绘制。
                    too_desktop_egui::settings_models::interact(ui, current.id);
                }
            });
        }

        if let Some(hit) = shell_hit {
            self.apply_shell_hit(&ctx, hit);
        }
        if !screenshot_mode {
            self.show_dev_panel(&ctx);
        }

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
    eframe::run_native(
        "TooDesktop",
        native_options,
        Box::new(move |cc| {
            let apply_report = theme_tokens.apply(&cc.egui_ctx, base_dir.as_deref());
            for w in &apply_report.font_warnings {
                eprintln!("[theme] {w}");
            }
            let mut status = format!(
                "主题「{}」已应用；字体告警 {} 条",
                apply_report.theme_name,
                apply_report.font_warnings.len()
            );
            if screenshot.is_none() {
                status.push_str(" · F1 开发面板 · Esc 关闭窗口");
                eprintln!("[shell] 交互模式：侧栏切屏已启用；Esc 关闭窗口，F1 打开/收起开发面板。");
            }
            // 窗口/任务栏最终图标：Windows 从 exe 内嵌 TooDesktop.ico 按系统尺寸取帧，
            // 与 Electron 的 icon 加载路径一致；失败时保留 with_icon 的 PNG 图标。
            let exact_window_icon = icon::exact_window_icon_from(&cc);
            Ok(Box::new(ShellApp {
                theme: theme_tokens,
                current_screen: current,
                screenshot,
                frame_count: 0,
                captured: false,
                status,
                // 交互/截图都覆盖整窗：屏幕绘制用绝对 CSS 坐标（0,0 在客户区左上角）。
                skia: too_desktop_egui::skia_painter::live::SkiaHost::full_window(),
                ref_geometry_locked: false,
                exact_window_icon,
                dev_panel_open: false,
            }))
        }),
    )
}
