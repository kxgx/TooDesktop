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
// 正式版不显示控制台窗口：Windows 上 GUI 应用不应带终端；
// 调试构建保留控制台便于看日志。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//!
//! 交互模式：`Esc` 关闭窗口，`F1` 打开/收起开发面板；屏幕本身用 `--screen` 的
//! 初始值，点击已绘制侧栏项切屏、点击顶栏右上三键最小化/最大化(还原)/关闭
//! （命中表见 `shell_nav`，不新增任何绘制）。截图模式不注册导航，`--screen`
//! 仍然直接决定渲染目标。
//!
//! 窗口生命周期（`window` 模块）：
//! - **单实例**：交互模式启动先取命名互斥体 `Local\TooDesktop.SingleInstance.v1`；
//!   已有实例时把它的窗口 `SW_RESTORE` + `SetForegroundWindow` 后本进程退出码 0。
//!   `--screenshot` / `--skia-*` / `--media-*` / `--overlay-demo` / `--events-demo`
//!   等一次性模式豁免（允许并发采集）。
//! - **关闭到托盘**：主窗口关闭按钮 / Alt+F4 / Esc / 顶栏关闭键在托盘可用时
//!   `CancelClose` + `Visible(false)`；托盘不可用（创建失败或通知区域自检失败，
//!   如 Low IL）则保存状态后退出（与上游无托盘时的行为一致）。
//! - **窗口状态**：每帧跟踪最大化前的常规外框，退出时写入 Store
//!   `meta['window-bounds:v1']`；下次启动按物理像素恢复，屏幕消失/越界回退主屏居中。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use too_desktop_egui::chat_live::{ChatAction, ChatLive};
use too_desktop_egui::creation_canvas_live::{
    CanvasAction, CanvasLive, SCREEN_ID as CREATION_CANVAS_SCREEN_ID,
};
use too_desktop_egui::creation_canvas_worker::{CanvasCommand, CanvasEvent, CanvasWorker};
use too_desktop_egui::logic::agent_service::{
    AgentRuntime, AgentState, CharacterPermission, MSG_BUSY, MSG_NOT_READY, MSG_READY,
};
use too_desktop_egui::logic::characters::{CharacterFile, CHARACTERS_V2};
use too_desktop_egui::logic::chat::BUILTIN_CHARACTER;
use too_desktop_egui::logic::model_bridge;
use too_desktop_egui::logic::sidecar::{NoopSidecarObserver, SidecarPaths};
use too_desktop_egui::logic::store::contracts::InteractionPosition;
use too_desktop_egui::logic::store::{Store, MSG_EMPTY_OUTFIT};
use too_desktop_egui::media_worker::{
    ImportTarget, MediaCommand, MediaEvent, MediaWorker, TickGate, WallpaperOp, WallpaperState,
    WardrobeOp, WardrobeState, TICK_INTERVAL,
};
use too_desktop_egui::shell_nav::{self, NavItem, ShellHit, WindowControl};
use too_desktop_egui::show_editor_live::{
    EditorAction as ShowEditorAction, ShowEditorLive, PLAYBACK_INTERVAL as EDITOR_PLAYBACK_INTERVAL,
};
use too_desktop_egui::show_editor_worker::{
    EditorCommand, EditorEvent, EditorWorker, SCREEN_ID as SHOW_EDITOR_SCREEN_ID,
};
use too_desktop_egui::task_center_live::{TaskAction, TaskCenterLive};
use too_desktop_egui::task_center_worker::{TaskCommand, TaskEvent, TaskWorker};
use too_desktop_egui::wallpaper_live::{
    Notice as WallpaperNotice, WallpaperAction, WallpaperLive, MSG_EMPTY_LIBRARY, MSG_IMPORTED,
    MSG_STOPPED,
};
use too_desktop_egui::wardrobe_live::{
    Notice as WardrobeNotice, WardrobeAction, WardrobeLive, TILE_IDS,
};
use too_desktop_egui::{
    capture, events_demo, floating_ball_window, mem_profile, overlay_demo, screens, theme, tray,
    window,
};

/// 品牌图标（窗口 / 任务栏），原版 PNG 直引仓库 resources/branding/。
mod icon;

const USAGE: &str = "TooDesktop egui 桌面壳
用法:
  too-desktop-egui [--screen <名称>] [--theme <path/to/theme.json>]
  too-desktop-egui --screenshot <out.png> [--screen <名称>] [--theme <theme.json>]
  too-desktop-egui --skia-card <out.png>      Skia GPU 验证卡 + 逐像素验收（容差 0）
  too-desktop-egui --skia-screen <out.png> [--screen <名称>] [--screen-live]  Skia GPU 整屏离屏渲染 + 逐像素验收
  too-desktop-egui --skia-probe <out.png>     Skia GL/Ganesh 最小探针（Go/No-Go）
  too-desktop-egui --skia-sweep <out.txt>     文字位置 1/4 像素标定扫描
  too-desktop-egui --skia-icon-sweep <out.txt> 图标描边宽度/亚像素原点标定扫描
  too-desktop-egui --media-demo <文件>        播放视频（egui 窗口 + fps/分辨率/alpha 状态行）
  too-desktop-egui --media-bench <文件>       无窗口解码基准（JSON 输出）
  too-desktop-egui --overlay-demo <视频>      透明覆盖窗口播放 alpha 视频（桌面合成）
  too-desktop-egui --events-demo              从 Store revisions 读一场已发布演出并跑完整时间线
  too-desktop-egui --tray-icon-parity <out.txt> 托盘图标一致性数值（LoadImageW/ExtractIconExW → pxdiff）
  too-desktop-egui --floatball-shot <out.png> 离屏渲染真实悬浮球窗口内容 + 与 floating-ball 球区域逐像素对比
  too-desktop-egui --floatball-show     真实创建独立悬浮球窗口（冒烟；可与 --floatball-exit-secs 联用）
  too-desktop-egui --list-screens

选项:
  --screen <名称>        初始/截图目标屏幕（--list-screens 查看全部 id）
  --screenshot <out.png> 渲染后截取客户区 PNG 并退出（Windows PrintWindow/BitBlt）
  --skia-card <out.png>  离屏渲染 2000×1250 验证卡，并与 docs/pixel-ref 对应区域逐像素对比
  --skia-screen <out.png> 离屏渲染 2000×1250 整屏（迁移到 Skia 的屏幕），并与参考图逐像素对比
  --screen-live          与 --skia-screen --screen creation-canvas 联用：渲染「有内容态」
                         （真实工程 + 交互层），并打印与静态屏的差异（容差 0）
  --skia-probe <out.png> 离屏渲染 Go/No-Go 探针（圆角矩形 + 真实文字）
  --skia-sweep <out.txt> 离屏扫描 10 个文字样本的最佳亚像素位置（标定用）
  --skia-icon-sweep <out.txt> 离屏扫描 6 个图标的描边宽度/亚像素原点（标定用）
  --floatball-shot <png> 离屏渲染悬浮球窗口帧（透明 RGBA）并与 --skia-screen floating-ball 的
                         球区域（1900,1150 起 70×70 设备像素）逐像素比较；另写 -screen/-composited/-diff
  --floatball-show       交互模式下真实创建独立悬浮球窗口（强制显示，供冒烟）
  --floatball-exit-secs <秒> 与 --floatball-show 联用：到点自动退出（冒烟证据用）
  --theme <path>         指定主题 JSON（缺省查找 docs/theme.json，最终回退内置占位主题）
  --media-demo <文件>    媒体演示：播放/暂停/seek/循环，状态行显示 fps/分辨率/alpha/掉帧
  --media-exit-secs <秒> 演示首帧后自动打印统计 JSON 并退出（截图证据用）
  --media-shot <png>     演示自动退出前截整窗 PNG；未指定 exit-secs 时默认 3 秒
  --media-bench <文件>   纯解码基准：输出 probe/open/首帧/解码 fps/p50/p95 JSON
  --media-bench-frames <n> 基准最多解码 n 帧（缺省整段）
  --overlay-demo <视频>  透明覆盖窗口演示：播放 VP9/VP8/ProRes alpha 视频，点击穿透/置顶
  --overlay-screen <n>   覆盖层目标显示器序号（--overlay-demo 与 --events-demo 共用）
  --overlay-rect <x,y,w,h> 覆盖层显式物理像素矩形（含负数副屏坐标）
  --overlay-width <px>   浮动覆盖窗口宽度（缺省工作区 1/3）
  --overlay-margin <px>  浮动窗口边距（缺省 24）
  --overlay-anchor <位置> center/top-left/top-right/bottom-right/bottom-left（缺省 top-right）
  --overlay-click-through <on|off> 点击穿透（缺省 on）
  --overlay-fit <contain|cover> 视频缩放（缺省 contain）
  --overlay-exit-secs <秒> 覆盖层自动退出（缺省一直播放）
  --overlay-shot <png>   退出前截桌面合成图
  --overlay-baseline-shot <png> 打开覆盖窗口前先截同区域（验证透明合成）
  --events-demo          从 Store 的 revisions 只读取一场已发布演出，跑完整时间线
  --events-demo-data-dir <目录> 数据根（缺省 logic::models::data_dir()）
  --event-revision <id>  指定 revisions.id（缺省最新发布）
  --events-demo-exit-secs <秒> 事件演示上限（缺省演出时长 + 0.5 s）
  --events-demo-shot <png> 运行中途截桌面合成图
  --events-demo-control-desktop 真正最小化/恢复其它应用窗口（缺省只记录）
  --tray-icon-parity <out.txt> 从 TooDesktop.ico 提取 16/32 帧与品牌 PNG 做 pxdiff，写数值报告
  --list-screens         列出全部屏幕 id
  --help, -h             显示本帮助

交互模式窗口生命周期:
  关闭按钮 / Alt+F4 / Esc 托盘可用时隐藏到托盘；托盘不可用时保存状态并退出
  托盘「打开 TooDesktop」  恢复、取消最小化并置前主窗口
  托盘「退出」            保存窗口状态 → 移除托盘 → 退出
  单实例                  二次启动把已有窗口置前后立即退出（退出码 0）
  窗口状态                退出时写入 Store，下次启动恢复；屏幕消失回退主屏居中
                          （一次性模式 --screenshot/--skia-*/--media-*/--overlay-demo
                          /--events-demo 不受单实例限制）

交互模式按键:
  Esc                     关闭窗口（语义见上）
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
    /// `--screen-live`：`--skia-screen` 渲染**有内容态**（创作画布的真实工程 + 交互层）。
    screen_live: bool,
    skia_probe: Option<PathBuf>,
    skia_sweep: Option<PathBuf>,
    skia_icon_sweep: Option<PathBuf>,
    media_demo: Option<PathBuf>,
    media_exit_secs: Option<f64>,
    media_shot: Option<PathBuf>,
    media_bench: Option<PathBuf>,
    media_bench_frames: Option<u64>,
    overlay_demo: Option<PathBuf>,
    overlay_screen: Option<usize>,
    overlay_rect: Option<String>,
    overlay_width: Option<u32>,
    overlay_margin: Option<i32>,
    overlay_anchor: Option<String>,
    overlay_click_through: Option<bool>,
    overlay_fit: Option<String>,
    overlay_exit_secs: Option<f64>,
    overlay_shot: Option<PathBuf>,
    overlay_baseline_shot: Option<PathBuf>,
    events_demo: bool,
    events_demo_data_dir: Option<PathBuf>,
    event_revision: Option<String>,
    events_demo_exit_secs: Option<f64>,
    events_demo_shot: Option<PathBuf>,
    events_demo_control_desktop: bool,
    tray_icon_parity: Option<PathBuf>,
    floatball_shot: Option<PathBuf>,
    floatball_show: bool,
    floatball_exit_secs: Option<f64>,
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
            "--screen-live" => {
                cli.screen_live = true;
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
            "--overlay-demo" => {
                i += 1;
                cli.overlay_demo = Some(PathBuf::from(
                    args.get(i).ok_or("--overlay-demo 需要视频文件路径")?,
                ));
            }
            "--overlay-screen" => {
                i += 1;
                let text = args.get(i).ok_or("--overlay-screen 需要显示器序号")?;
                cli.overlay_screen = Some(
                    text.parse()
                        .map_err(|_| format!("--overlay-screen 需要非负整数: {text}"))?,
                );
            }
            "--overlay-rect" => {
                i += 1;
                cli.overlay_rect = Some(args.get(i).ok_or("--overlay-rect 需要 x,y,w,h")?.clone());
            }
            "--overlay-width" => {
                i += 1;
                let text = args.get(i).ok_or("--overlay-width 需要像素宽度")?;
                let width: u32 = text
                    .parse()
                    .map_err(|_| format!("--overlay-width 需要正整数: {text}"))?;
                if width < 16 {
                    return Err(format!("--overlay-width 需要不小于 16: {text}"));
                }
                cli.overlay_width = Some(width);
            }
            "--overlay-margin" => {
                i += 1;
                let text = args.get(i).ok_or("--overlay-margin 需要像素边距")?;
                let margin: i32 = text
                    .parse()
                    .map_err(|_| format!("--overlay-margin 需要整数: {text}"))?;
                if margin < 0 {
                    return Err(format!("--overlay-margin 需要非负整数: {text}"));
                }
                cli.overlay_margin = Some(margin);
            }
            "--overlay-anchor" => {
                i += 1;
                cli.overlay_anchor = Some(
                    args.get(i)
                        .ok_or("--overlay-anchor 需要 center/top-left/...")?
                        .clone(),
                );
            }
            "--overlay-click-through" => {
                i += 1;
                let text = args.get(i).ok_or("--overlay-click-through 需要 on/off")?;
                cli.overlay_click_through = Some(match text.as_str() {
                    "on" | "true" | "1" => true,
                    "off" | "false" | "0" => false,
                    other => return Err(format!("--overlay-click-through 需要 on/off: {other}")),
                });
            }
            "--overlay-fit" => {
                i += 1;
                cli.overlay_fit = Some(
                    args.get(i)
                        .ok_or("--overlay-fit 需要 contain/cover")?
                        .clone(),
                );
            }
            "--overlay-exit-secs" => {
                i += 1;
                let text = args.get(i).ok_or("--overlay-exit-secs 需要秒数")?;
                let seconds: f64 = text
                    .parse()
                    .map_err(|_| format!("--overlay-exit-secs 需要非负数字: {text}"))?;
                if !seconds.is_finite() || seconds <= 0.0 {
                    return Err(format!("--overlay-exit-secs 需要正数: {text}"));
                }
                cli.overlay_exit_secs = Some(seconds);
            }
            "--overlay-shot" => {
                i += 1;
                cli.overlay_shot = Some(PathBuf::from(
                    args.get(i).ok_or("--overlay-shot 需要输出 PNG 路径")?,
                ));
            }
            "--overlay-baseline-shot" => {
                i += 1;
                cli.overlay_baseline_shot = Some(PathBuf::from(
                    args.get(i)
                        .ok_or("--overlay-baseline-shot 需要输出 PNG 路径")?,
                ));
            }
            "--events-demo" => cli.events_demo = true,
            "--events-demo-data-dir" => {
                i += 1;
                cli.events_demo_data_dir = Some(PathBuf::from(
                    args.get(i).ok_or("--events-demo-data-dir 需要目录")?,
                ));
            }
            "--event-revision" => {
                i += 1;
                cli.event_revision = Some(
                    args.get(i)
                        .ok_or("--event-revision 需要 revisions.id")?
                        .clone(),
                );
            }
            "--events-demo-exit-secs" => {
                i += 1;
                let text = args.get(i).ok_or("--events-demo-exit-secs 需要秒数")?;
                let seconds: f64 = text
                    .parse()
                    .map_err(|_| format!("--events-demo-exit-secs 需要非负数字: {text}"))?;
                if !seconds.is_finite() || seconds <= 0.0 {
                    return Err(format!("--events-demo-exit-secs 需要正数: {text}"));
                }
                cli.events_demo_exit_secs = Some(seconds);
            }
            "--events-demo-shot" => {
                i += 1;
                cli.events_demo_shot = Some(PathBuf::from(
                    args.get(i).ok_or("--events-demo-shot 需要输出 PNG 路径")?,
                ));
            }
            "--events-demo-control-desktop" => cli.events_demo_control_desktop = true,
            "--tray-icon-parity" => {
                i += 1;
                cli.tray_icon_parity = Some(PathBuf::from(
                    args.get(i).ok_or("--tray-icon-parity 需要输出 txt 路径")?,
                ));
            }
            "--floatball-shot" => {
                i += 1;
                cli.floatball_shot = Some(PathBuf::from(
                    args.get(i).ok_or("--floatball-shot 需要输出 PNG 路径")?,
                ));
            }
            "--floatball-show" => cli.floatball_show = true,
            "--floatball-exit-secs" => {
                i += 1;
                let text = args.get(i).ok_or("--floatball-exit-secs 需要秒数")?;
                let seconds: f64 = text
                    .parse()
                    .map_err(|_| format!("--floatball-exit-secs 需要非负数字: {text}"))?;
                if !seconds.is_finite() || seconds <= 0.0 {
                    return Err(format!("--floatball-exit-secs 需要正数: {text}"));
                }
                cli.floatball_exit_secs = Some(seconds);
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
    if cli.overlay_demo.is_some() && cli.events_demo {
        return Err("--overlay-demo 与 --events-demo 不能同时使用".into());
    }
    if cli.overlay_demo.is_some() && (cli.media_demo.is_some() || cli.media_bench.is_some()) {
        return Err("--overlay-demo 不能与媒体演示/基准同时使用".into());
    }
    if cli.events_demo && (cli.media_demo.is_some() || cli.media_bench.is_some()) {
        return Err("--events-demo 不能与媒体演示/基准同时使用".into());
    }
    let overlay_demo_used = cli.overlay_demo.is_some() || cli.events_demo;
    for (present, flag) in [
        (cli.overlay_screen.is_some(), "--overlay-screen"),
        (cli.overlay_rect.is_some(), "--overlay-rect"),
        (cli.overlay_width.is_some(), "--overlay-width"),
        (cli.overlay_margin.is_some(), "--overlay-margin"),
        (cli.overlay_anchor.is_some(), "--overlay-anchor"),
        (
            cli.overlay_click_through.is_some(),
            "--overlay-click-through",
        ),
        (cli.overlay_fit.is_some(), "--overlay-fit"),
    ] {
        if present && !overlay_demo_used {
            return Err(format!(
                "{flag} 只能与 --overlay-demo / --events-demo 一起使用"
            ));
        }
    }
    for (present, flag) in [
        (cli.overlay_exit_secs.is_some(), "--overlay-exit-secs"),
        (cli.overlay_shot.is_some(), "--overlay-shot"),
        (
            cli.overlay_baseline_shot.is_some(),
            "--overlay-baseline-shot",
        ),
    ] {
        if present && cli.overlay_demo.is_none() {
            return Err(format!("{flag} 只能与 --overlay-demo 一起使用"));
        }
    }
    if cli.overlay_rect.is_some() && (cli.overlay_width.is_some() || cli.overlay_margin.is_some()) {
        return Err("--overlay-rect 不能与 --overlay-width/--overlay-margin 同时使用".into());
    }
    for (present, flag) in [
        (cli.events_demo_data_dir.is_some(), "--events-demo-data-dir"),
        (cli.event_revision.is_some(), "--event-revision"),
        (
            cli.events_demo_exit_secs.is_some(),
            "--events-demo-exit-secs",
        ),
        (cli.events_demo_shot.is_some(), "--events-demo-shot"),
        (
            cli.events_demo_control_desktop,
            "--events-demo-control-desktop",
        ),
    ] {
        if present && !cli.events_demo {
            return Err(format!("{flag} 只能与 --events-demo 一起使用"));
        }
    }
    if cli.floatball_exit_secs.is_some() && !cli.floatball_show {
        return Err("--floatball-exit-secs 只能与 --floatball-show 一起使用".into());
    }
    if cli.screen_live && cli.skia_screen.is_none() {
        return Err("--screen-live 只能与 --skia-screen 一起使用".into());
    }
    let one_shot_elsewhere = cli.screenshot.is_some()
        || cli.skia_card.is_some()
        || cli.skia_screen.is_some()
        || cli.skia_probe.is_some()
        || cli.skia_sweep.is_some()
        || cli.skia_icon_sweep.is_some()
        || cli.media_demo.is_some()
        || cli.media_bench.is_some()
        || cli.overlay_demo.is_some()
        || cli.events_demo
        || cli.tray_icon_parity.is_some();
    if cli.floatball_shot.is_some() && one_shot_elsewhere {
        return Err(
            "--floatball-shot 不能与 --screenshot/--skia-*/--media-*/--overlay-demo/--events-demo/--tray-icon-parity 同时使用"
                .into(),
        );
    }
    if cli.floatball_show && one_shot_elsewhere {
        return Err(
            "--floatball-show 是交互模式，不能与 --screenshot/--skia-*/--media-*/--overlay-demo/--events-demo/--tray-icon-parity 同时使用"
                .into(),
        );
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

/// 助手运行时的**轻量启动状态**（懒加载用）。
///
/// 只做两件不落盘的事：侧车组件路径是否存在、`characters.v2.json` 里 active
/// 角色的 `permission`。**不创建** `characters/` 目录、不打开第二个 Store，
/// 也不构造 `AgentRuntime`。返回值与 `AgentRuntime::open` + `status()` 的启动态
/// 逐字段一致（detail 文案、权限档、available），所以空闲聊天屏像素不变。
fn probe_agent_boot() -> (bool, CharacterPermission) {
    let available = SidecarPaths::discover().available();
    let permission = read_active_permission(&too_desktop_egui::logic::models::data_dir());
    (available, permission)
}

/// 只读解析 active 角色的权限档（与 `CharacterLibrary::active()` + `prefs()` 同语义，
/// 但文件缺失/损坏时**不**创建目录、不迁移、不写回）。缺省「只聊天」。
fn read_active_permission(data_root: &std::path::Path) -> CharacterPermission {
    let path = data_root.join("characters").join(CHARACTERS_V2);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return CharacterPermission::Chat;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return CharacterPermission::Chat;
    };
    let Ok(data) = CharacterFile::from_value(&value) else {
        return CharacterPermission::Chat;
    };
    // `CharacterLibrary::active()` 只在 characters 里找到同 id 时返回 Some；
    // `AgentRuntime::open` 对 None 走内置角色。
    let active = data
        .characters
        .iter()
        .find(|character| character.id == data.active)
        .map(|character| character.id.as_str())
        .unwrap_or(BUILTIN_CHARACTER);
    data.prefs
        .get(active)
        .and_then(|prefs| prefs.permission)
        .unwrap_or(CharacterPermission::Chat)
}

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
    /// 主题字体按需加载所需的主题目录（`docs/`）；打开开发面板时才会读取。
    theme_base_dir: Option<PathBuf>,
    /// 主题字体是否已加载（默认 false：开发面板打开前不加载 16.5 MiB 的全量 CJK 字体）。
    theme_fonts_loaded: bool,
    /// 系统托盘（仅交互模式；截图模式 / 创建失败为 None）。
    tray: Option<tray::Tray>,
    /// 交互模式下首帧再创建托盘：eframe 的创建回调发生在窗口初始化期间，而
    /// tray-icon 文档要求 winit 在 `StartCause::Init` 之后创建；首帧时事件循环
    /// 已在跑、消息泵可用，事件处理器能拿到点击/菜单事件。
    tray_pending: bool,
    /// 托盘创建约 500ms 后自检一次通知区域注册状态（失败时给出可诊断的告警）。
    tray_check_at: Option<std::time::Instant>,
    /// P2-5：托盘自检累计尝试次数（首次 + 2 次重试后才定案 Unavailable）。
    tray_check_attempts: u8,
    /// 托盘实际可用性（关闭策略输入）：创建失败或通知区域自检失败 → 关闭即退出。
    tray_health: window::TrayAvailability,
    /// 首个实例的互斥体/PID 记录/激活事件 guard；第二实例不会构造 ShellApp。
    single_instance: Option<window::SingleInstance>,
    /// 窗口状态持久化（交互模式打开 Store；打开失败为 None，功能降级但不影响关闭策略）。
    store: Option<Store>,
    /// 启动恢复计划：首帧拿到窗口句柄后应用一次（`None` = 无保存状态，保持默认尺寸）。
    restore_plan: Option<window::RestorePlan>,
    /// 恢复计划是否已尝试应用（窗口句柄首帧可能尚未就绪，用独立标志避免重复）。
    restore_applied: bool,
    /// 最大化前的常规外框跟踪（`getNormalBounds()` 等价物）。
    bounds_tracker: window::BoundsTracker,
    /// 退出流程已开始（保存状态 + 移除托盘 + 允许 eframe 关窗）；之后 close 不再拦截。
    quitting: bool,
    /// 退出状态已保存（托盘「退出」/窗口关闭/on_exit 共用，幂等）。
    exit_state_saved: bool,
    /// 「显示桌面悬浮球」设置（Store `interactionWidget.enabled`）；关闭后不创建窗口。
    floatball_enabled: bool,
    /// `--floatball-show`：冒烟时强制显示（不覆盖用户设置，除非用户自己切换）。
    floatball_force_show: bool,
    /// 悬浮球归一化位置（Store `interactionWidget.position`）；拖动结束/退出时写回。
    floatball_position: Option<InteractionPosition>,
    /// 真实独立窗口线程（仅启动成功时 Some）。
    floatball_host: Option<floating_ball_window::FloatBallHost>,
    /// 悬浮球帧渲染桥：窗口线程 → 主窗口 Skia 渲染线程（共享同一个 GL 上下文）。
    floatball_bridge: Option<Arc<floating_ball_window::OrbBridge>>,
    /// 最近一次 Ready 的窗口几何（隐藏后再次显示时恢复状态文案）。
    floatball_geometry: Option<(u32, u32, i32, i32, String, isize)>,
    /// 设置面板状态（降级原因在这里展示）。
    floatball_status: floating_ball_window::FloatBallStatus,
    /// 首帧是否已经尝试创建悬浮球。
    floatball_started: bool,
    /// 「设置 · 悬浮球」小窗是否展开（主窗口内的 egui 设置面板）。
    floatball_settings_open: bool,
    /// `--floatball-exit-secs` 冒烟自动退出时刻。
    floatball_exit_at: Option<std::time::Instant>,
    /// 助手运行时（P8；**懒加载**：首次发送/确认/改权限才 open，启动不建 Store/目录）。
    agent: Option<AgentRuntime>,
    /// 助手运行时尚未打开；首次需要时由 [`ShellApp::ensure_agent`] 打开。
    agent_pending: bool,
    /// 启动时轻量探测的侧车组件可用性（只做路径检查）。
    agent_boot_available: bool,
    /// 启动时轻量探测的 active 角色权限档（只读 characters.v2.json）。
    agent_boot_permission: CharacterPermission,
    /// 聊天屏输入/流式/确认层（P8；空闲态不绘制新像素）。
    chat_live: ChatLive,
    /// 壁纸库/衣橱媒体 worker：UI 只入队/读事件，所有 Store/媒体宿主操作在 worker 线程。
    media: MediaWorker,
    /// 壁纸库交互层（应用/停止/导入；空闲态不绘制新像素）。
    wallpaper_live: WallpaperLive,
    /// 衣橱交互层（选中装扮/设为桌面/添加视频/本套内容；空闲态不绘制新像素）。
    wardrobe_live: WardrobeLive,
    /// 任务中心交互层（真实生成任务卡/筛选/操作；空闲态不绘制新像素）。
    task_live: TaskCenterLive,
    /// 任务中心 worker：UI 只入队/读事件，生成域读取与取消/重试都在 worker 线程。
    task_worker: TaskWorker,
    /// 进入任务中心屏后需要强制刷新一次任务列表。
    task_refresh: bool,
    /// 演出编辑器交互层（真实草稿/片段/播放状态；空闲态不绘制新像素）。
    show_editor_live: ShowEditorLive,
    /// 演出编辑器 worker：UI 只入队/读事件，草稿/素材/作品包都在 worker 线程。
    show_editor_worker: EditorWorker,
    /// 进入演出编辑器屏后需要强制刷新一次编辑域数据。
    show_editor_refresh: bool,
    /// 创作画布交互层（真实工程/节点/合成器；空闲态不绘制新像素）。
    creation_canvas_live: CanvasLive,
    /// 创作画布 worker：UI 只入队/读事件，工程读取与保存/提交都在 worker 线程。
    creation_canvas_worker: CanvasWorker,
    /// 进入创作画布屏后需要强制刷新一次工程数据。
    creation_canvas_refresh: bool,
    /// 当前屏的交互状态需要从 Store 重新同步。
    live_dirty: bool,
    /// 正在等待 rfd 文件选择器的后台线程（同一时间只允许一个）。
    import_pick: Option<std::sync::mpsc::Receiver<Option<Vec<PathBuf>>>>,
    /// 本次文件选择的目标。
    import_target: Option<ImportTarget>,
    /// 最近一次入队的壁纸操作序号（用于忽略被后续操作取代的旧结果）。
    wallpaper_op_seq: Option<u64>,
    /// 最近一次入队的衣橱操作序号。
    wardrobe_op_seq: Option<u64>,
    /// 媒体宿主是否还需要每秒 tick（由 worker 事件回传）。
    media_needs_tick: bool,
    /// 每秒 tick 闸门：到点只推进一次，失败不立即重试。
    media_tick_gate: TickGate,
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
                // 顶栏关闭键与 Esc 一样是「应用内请求关闭」，与窗口 X/Alt+F4 共用
                // 关闭策略：托盘可用 → 隐藏；托盘不可用 → 保存状态后退出。
                self.request_close(ctx);
            }
        }
    }

    /// 取出托盘命令并执行（`logic` 每帧调用；窗口最小化/隐藏时 eframe 只跑
    /// `logic` 不跑 `ui`，在这里处理才能保证「左键恢复」生效）。
    fn drain_tray(&mut self, ctx: &egui::Context) {
        let Some(tray) = &self.tray else {
            return;
        };
        let actions = tray.drain();
        for action in actions {
            self.apply_tray_action(ctx, action);
        }
    }

    /// 执行一条托盘命令。
    fn apply_tray_action(&mut self, ctx: &egui::Context, action: tray::TrayAction) {
        match action {
            tray::TrayAction::OpenMainWindow => {
                self.show_main_window(ctx, "托盘");
            }
            tray::TrayAction::ToggleFloatBall => {
                let target = !self.floatball_effective_visible();
                self.set_floatball_enabled(ctx, target);
                self.status = format!(
                    "托盘：{}悬浮球{}",
                    if target { "显示" } else { "隐藏" },
                    if self.floatball_host.is_some() {
                        ""
                    } else if target {
                        "（窗口不可用，见设置 → 悬浮球）"
                    } else {
                        ""
                    }
                );
            }
            tray::TrayAction::CancelShow => {
                // 原版 `core.events.cancel()`（index.ts:589）；egui 外壳当前没有
                // 演出运行时，先只回执状态（见 docs/tray-capability-report.md 遗留）。
                self.status = "托盘「结束当前演出」：当前没有运行中的演出".to_string();
                ctx.request_repaint();
            }
            tray::TrayAction::Quit => {
                // 原版 `app.quit()` → `before-quit`：保存状态 → 移除托盘 → 关闭。
                // 走 eframe 正常关闭：on_exit 在 GL 上下文销毁前释放 Skia 会话。
                self.begin_exit(ctx);
            }
        }
    }

    /// 显示/取消最小化/置前主窗口（托盘、二次启动、悬浮球点击/菜单共用的激活路径）。
    fn show_main_window(&mut self, ctx: &egui::Context, source: &str) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        // 主窗口重新可见后，悬浮球从 CPU 回退切回共享 GPU 渲染（隐藏期间可能已降级）。
        if let Some(host) = &self.floatball_host {
            host.refresh();
        }
        self.status = format!("{source}：显示并置前主窗口");
        eprintln!("[window] {source}：恢复并置前主窗口");
        ctx.request_repaint();
    }

    /// 有效可见性：设置开启，或 `--floatball-show` 强制（用户手动切换后强制解除）。
    fn floatball_effective_visible(&self) -> bool {
        self.floatball_enabled || self.floatball_force_show
    }

    /// 懒加载助手运行时：首次需要（发送/确认/取消/改权限）才打开。
    ///
    /// 启动只做 [`probe_agent_boot`] 的只读探测；`StoreDesktop`（第二个 SQLite 连接）
    /// 与 `characters/` 目录都在这里才创建。打开后立即同步 `ChatLive`，之后的每帧
    /// 事件泵与同步走原有路径。
    fn ensure_agent(&mut self) -> Option<&mut AgentRuntime> {
        if self.agent.is_none() && self.agent_pending {
            self.agent_pending = false;
            mem_profile::log("AgentRuntime::open begin (lazy, first use)");
            match AgentRuntime::open(
                too_desktop_egui::logic::models::data_dir(),
                model_bridge::shared().clone(),
                Arc::new(NoopSidecarObserver),
            ) {
                Ok(runtime) => {
                    mem_profile::log("AgentRuntime::open done (lazy, first use)");
                    self.agent_boot_available = runtime.status().available;
                    self.chat_live.sync(&runtime.status(), runtime.state());
                    self.agent = Some(runtime);
                }
                Err(error) => {
                    mem_profile::log("AgentRuntime::open failed (lazy, first use)");
                    eprintln!(
                        "[agent] 助手运行时初始化失败（聊天降级）：{}",
                        error.message
                    );
                    self.chat_live.sync_agent(
                        &AgentState::new(self.agent_boot_permission, false),
                        false,
                        false,
                        MSG_NOT_READY,
                    );
                }
            }
        }
        self.agent.as_mut()
    }

    /// 首帧/托盘开启时启动真实独立窗口线程。
    fn start_floatball(&mut self, ctx: &egui::Context) {
        if self.floatball_host.is_some() {
            if let Some(host) = &self.floatball_host {
                host.show();
            }
            return;
        }
        if !self.floatball_effective_visible() || self.quitting {
            return;
        }
        // 诊断/剖析：跳过独立窗口线程（用于测第二 GPU/Skia 上下文的固定成本）。
        if mem_profile::flag("TOO_FLOATBALL_DISABLE") {
            self.floatball_status = floating_ball_window::FloatBallStatus::Disabled;
            mem_profile::log("floatball disabled by TOO_FLOATBALL_DISABLE");
            return;
        }
        let options = floating_ball_window::FloatBallOptions {
            saved: self.floatball_position.clone(),
            enabled: self.floatball_enabled,
            force_show: self.floatball_force_show,
        };
        mem_profile::log("floatball host start begin");
        match floating_ball_window::FloatBallHost::start(options, ctx.clone()) {
            Ok(host) => {
                self.floatball_bridge = Some(host.bridge());
                self.floatball_host = Some(host);
                self.floatball_status = floating_ball_window::FloatBallStatus::Starting;
                mem_profile::log("floatball host start done (thread spawned)");
                eprintln!("[floatball] 正在创建独立窗口（56×56 CSS，透明/置顶/不抢焦点）");
            }
            Err(error) => {
                eprintln!("[floatball] 无法创建独立窗口，已降级为不创建悬浮球: {error}");
                self.floatball_status = floating_ball_window::FloatBallStatus::Unavailable(error);
                self.floatball_bridge = None;
            }
        }
        ctx.request_repaint();
    }

    /// 每帧处理悬浮球线程事件（窗口隐藏/最小化时 `logic` 仍会跑）。
    fn tick_floatball(&mut self, ctx: &egui::Context) {
        if self.screenshot.is_some() {
            return;
        }
        if !self.floatball_started {
            self.floatball_started = true;
            if self.floatball_effective_visible() {
                self.start_floatball(ctx);
            } else {
                self.floatball_status = floating_ball_window::FloatBallStatus::Disabled;
            }
        }
        let events = self
            .floatball_host
            .as_ref()
            .map(|host| host.drain())
            .unwrap_or_default();
        for event in events {
            self.apply_floatball_event(ctx, event);
        }
        if let Some(at) = self.floatball_exit_at {
            let now = std::time::Instant::now();
            if now >= at {
                if !self.quitting {
                    eprintln!("[floatball] --floatball-exit-secs 到点，自动退出");
                    self.begin_exit(ctx);
                }
            } else {
                ctx.request_repaint_after(at - now);
            }
        }
    }

    /// 处理一条悬浮球线程事件。
    fn apply_floatball_event(
        &mut self,
        ctx: &egui::Context,
        event: floating_ball_window::FloatBallEvent,
    ) {
        use floating_ball_window::{FloatBallEvent, FloatBallStatus};
        match event {
            FloatBallEvent::Ready {
                hwnd,
                width,
                height,
                x,
                y,
                display,
            } => {
                eprintln!(
                    "[floatball] 真实窗口就绪 {width}×{height} @({x},{y}) display={display} hwnd=0x{hwnd:x}"
                );
                self.floatball_geometry = Some((width, height, x, y, display.clone(), hwnd));
                self.floatball_status = FloatBallStatus::Running {
                    width,
                    height,
                    x,
                    y,
                    display,
                    hwnd,
                };
                self.sync_floatball_tray_label();
                ctx.request_repaint();
            }
            FloatBallEvent::Moved {
                position,
                x,
                y,
                display,
            } => {
                eprintln!(
                    "[floatball] 拖动结束 → display={display} 归一化=({:.5},{:.5}) 物理=({x},{y})",
                    position.x, position.y
                );
                self.floatball_position = Some(position);
                self.persist_floatball();
                ctx.request_repaint();
            }
            FloatBallEvent::EnabledChanged(enabled) => {
                eprintln!("[floatball] 右键菜单切换可见性: enabled={enabled}");
                self.floatball_enabled = enabled;
                self.floatball_force_show = false;
                self.persist_floatball();
                if enabled {
                    self.floatball_status = self
                        .floatball_geometry
                        .clone()
                        .map(
                            |(width, height, x, y, display, hwnd)| FloatBallStatus::Running {
                                width,
                                height,
                                x,
                                y,
                                display,
                                hwnd,
                            },
                        )
                        .unwrap_or(FloatBallStatus::Starting);
                } else {
                    self.floatball_status = FloatBallStatus::Hidden;
                }
                self.sync_floatball_tray_label();
                ctx.request_repaint();
            }
            FloatBallEvent::OpenMainWindow => {
                self.show_main_window(ctx, "悬浮球");
            }
            FloatBallEvent::Quit => {
                eprintln!("[floatball] 右键菜单「退出」→ 保存状态并退出");
                self.begin_exit(ctx);
            }
            FloatBallEvent::Unavailable(reason) => {
                eprintln!(
                    "[floatball] 降级：独立窗口不可用，改为不创建悬浮球: {reason}（设置 → 悬浮球 显示状态）"
                );
                self.floatball_status = FloatBallStatus::Unavailable(reason);
                self.floatball_geometry = None;
                self.floatball_host = None;
                self.floatball_bridge = None;
                self.sync_floatball_tray_label();
                ctx.request_repaint();
            }
            FloatBallEvent::Stopped => {
                if !matches!(
                    self.floatball_status,
                    FloatBallStatus::Unavailable(_) | FloatBallStatus::Hidden
                ) {
                    self.floatball_status = FloatBallStatus::Stopped;
                }
                self.floatball_geometry = None;
                // 线程意外结束（非本进程退出）时释放句柄，下一次开启会重建窗口。
                if !self.quitting {
                    self.floatball_host = None;
                    self.floatball_bridge = None;
                }
                ctx.request_repaint();
            }
        }
    }

    /// 开关悬浮球：写设置、显示/隐藏窗口、更新托盘菜单文案。
    fn set_floatball_enabled(&mut self, ctx: &egui::Context, enabled: bool) {
        self.floatball_enabled = enabled;
        self.floatball_force_show = false;
        self.persist_floatball();
        if enabled {
            if self.floatball_host.is_none() {
                self.start_floatball(ctx);
            } else if let Some(host) = &self.floatball_host {
                host.show();
                self.floatball_status = self
                    .floatball_geometry
                    .clone()
                    .map(|(width, height, x, y, display, hwnd)| {
                        floating_ball_window::FloatBallStatus::Running {
                            width,
                            height,
                            x,
                            y,
                            display,
                            hwnd,
                        }
                    })
                    .unwrap_or(floating_ball_window::FloatBallStatus::Starting);
            }
        } else {
            if let Some(host) = &self.floatball_host {
                host.hide();
            }
            self.floatball_status = floating_ball_window::FloatBallStatus::Hidden;
        }
        self.sync_floatball_tray_label();
        ctx.request_repaint();
    }

    /// 托盘菜单「显示/隐藏悬浮球」文案跟随设置。
    fn sync_floatball_tray_label(&self) {
        if let Some(tray) = &self.tray {
            tray.set_floatball_visible(self.floatball_effective_visible());
        }
    }

    /// 把 enabled/position 写回 `desktop-playback:v1`（失败只告警，不阻塞交互/退出）。
    fn persist_floatball(&mut self) {
        let Some(store) = &self.store else {
            return;
        };
        let mut state = match store.desktop_state() {
            Ok(state) => state,
            Err(error) => {
                eprintln!("[floatball] 读取桌面状态失败，位置/开关不落盘: {error}");
                return;
            }
        };
        state.interaction_widget.enabled = self.floatball_enabled;
        if let Some(position) = &self.floatball_position {
            state.interaction_widget.position = Some(position.clone());
        }
        match store.save_desktop_state(&state) {
            Ok(_) => {
                eprintln!(
                    "[floatball] 已保存设置 enabled={} position={:?}",
                    self.floatball_enabled,
                    self.floatball_position.as_ref().map(|position| (
                        position.display_id.clone(),
                        position.x,
                        position.y
                    ))
                );
            }
            Err(error) => eprintln!("[floatball] 设置/位置保存失败: {error}"),
        }
    }

    /// 退出兜底：把线程内最新拖动位置取回并落盘，然后停止窗口线程。
    fn shutdown_floatball(&mut self) {
        if let Some(host) = &self.floatball_host {
            if let Some(position) = host.latest_position() {
                self.floatball_position = Some(position);
            }
        }
        self.persist_floatball();
        if let Some(mut host) = self.floatball_host.take() {
            host.stop();
        }
        self.floatball_bridge = None;
    }

    /// P1-1：首个实例收到命名激活事件（第二实例已按 PID 找到窗口的直接路径之外
    /// 的备选通道）后恢复并置前主窗口。与托盘「打开」同一组视口命令，覆盖最小化/
    /// 隐藏到托盘的窗口。
    fn restore_from_activation(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        self.status = "二次启动：已恢复并置前主窗口".to_string();
        eprintln!("[single-instance] 收到激活请求：恢复并置前主窗口");
        ctx.request_repaint();
    }

    /// 关闭请求的统一入口（应用内请求：Esc、顶栏关闭键）。
    ///
    /// 窗口 X/Alt+F4 走 eframe 的 `close_requested`，在 `logic` 里调用同一策略。
    fn request_close(&mut self, ctx: &egui::Context) {
        self.settle_tray_health();
        match window::close_action(self.tray_health) {
            window::CloseAction::HideToTray => self.hide_to_tray(ctx),
            window::CloseAction::Exit => self.begin_exit(ctx),
        }
    }

    /// 关闭前把「托盘创建成功但尚未自检」立即定案：通知区域里查得到图标才算
    /// 可用。否则窗口会藏进一个看不见的托盘（Low IL/UIPI 场景），按无托盘退出。
    ///
    /// P2-5：首次查不到时按 [`window::TRAY_CHECK_ATTEMPTS`] 重试（间隔
    /// [`window::TRAY_RECHECK_INTERVAL`]），避免 Explorer 注册延迟把「关闭」误判成
    /// 「关闭即退出」。最多阻塞约 500ms，发生在用户已经请求关闭时。
    fn settle_tray_health(&mut self) {
        if self.tray_health != window::TrayAvailability::Pending {
            return;
        }
        let mut attempt: u8 = 0;
        loop {
            attempt += 1;
            match self.tray.as_ref().map(|tray| tray.rect()) {
                Some(Some(_)) => {
                    self.tray_health = window::TrayAvailability::Ready;
                    eprintln!("[tray] 关闭请求自检：托盘图标已注册到通知区域");
                    return;
                }
                Some(None) => match window::tray_check(false, attempt) {
                    window::TrayCheck::Retry => {
                        eprintln!(
                            "[tray] 关闭请求自检第 {attempt}/{} 次未注册，{}ms 后重试",
                            window::TRAY_CHECK_ATTEMPTS,
                            window::TRAY_RECHECK_INTERVAL.as_millis()
                        );
                        std::thread::sleep(window::TRAY_RECHECK_INTERVAL);
                    }
                    _ => {
                        self.tray_health = window::TrayAvailability::Unavailable;
                        eprintln!(
                            "[tray] 关闭请求自检：托盘图标未注册（重试 {} 次后）→ 关闭即退出（与上游无托盘时一致）",
                            window::TRAY_CHECK_ATTEMPTS - 1
                        );
                        return;
                    }
                },
                None => {
                    self.tray_health = window::TrayAvailability::Missing;
                    return;
                }
            }
        }
    }

    /// 隐藏到托盘：`CancelClose` 撤销本帧的关窗意图，`Visible(false)` 真正隐藏。
    ///
    /// 对应上游 `index.ts:587` 的 `event.preventDefault(); main.hide()`。托盘
    /// 「打开 TooDesktop」走 `Visible(true)` + 取消最小化 + `Focus` 恢复。
    fn hide_to_tray(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        eprintln!(
            "[window] 关闭请求 → 隐藏到托盘（tray_health={:?}）",
            self.tray_health
        );
        self.status = "已隐藏到系统托盘；托盘「打开 TooDesktop」恢复".to_string();
    }

    /// 退出前状态：保存窗口外框 → 移除托盘 → 标记退出（幂等）。
    fn prepare_exit(&mut self) {
        if self.quitting {
            return;
        }
        self.save_required_state();
        self.quitting = true;
    }

    /// 主动退出（托盘「退出」，或托盘不可用时的关闭）：保存后让 eframe 正常关窗。
    fn begin_exit(&mut self, ctx: &egui::Context) {
        if self.quitting {
            return;
        }
        self.prepare_exit();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// 每帧窗口生命周期：首帧恢复保存的外框，之后跟踪常规外框/最大化状态。
    fn tick_window(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.screenshot.is_some() {
            return;
        }
        let Some(winit_window) = frame.winit_window() else {
            return;
        };
        let Some(hwnd) = window::hwnd_of(winit_window.as_ref()) else {
            return;
        };
        if !self.restore_applied {
            self.restore_applied = true;
            if let Some(plan) = self.restore_plan.take() {
                let bounds = plan.bounds();
                // 先 seed：即使 SetWindowPos 失败，退出时也保留上一份保存值。
                self.bounds_tracker.seed(bounds);
                if window::apply_window_bounds(hwnd, bounds) {
                    eprintln!(
                        "[window] 已恢复窗口外框: {} (fallback={})",
                        bounds.summary(),
                        plan.is_fallback()
                    );
                } else {
                    eprintln!(
                        "[window] 恢复窗口外框失败（保持默认尺寸）: {}",
                        bounds.summary()
                    );
                }
                ctx.request_repaint();
            }
        }
        if let Some(probe) = window::probe_window(hwnd) {
            self.bounds_tracker
                .observe(probe.bounds, probe.maximized, probe.minimized);
        }
    }

    /// 退出前的「保存必需状态」钩子（幂等）：窗口外框写 Store → 移除托盘。
    ///
    /// 原版 `before-quit`（index.ts:282）先关服务/运行时，再 `tray?.destroy()`，
    /// 最后 `app.exit()`。egui 外壳没有服务/运行时/演出协调器；这个外壳唯一
    /// 必需持久化的状态是窗口外框（Store `window-bounds:v1`）。真正必需的清理
    /// 是 Skia GPU 会话，由 `on_exit` 调 `skia.shutdown()` 完成（GL 上下文仍存活时）。
    fn save_required_state(&mut self) {
        if self.exit_state_saved {
            return;
        }
        self.exit_state_saved = true;
        // 任务顺序：保存状态 → 移除托盘 → 关闭。
        // 悬浮球线程内的最新拖动位置先取回（退出时保存位置），再停止窗口线程。
        self.shutdown_floatball();
        self.persist_window_bounds();
        // P1-2：退出前收掉下载/导入子进程树（Job KILL_ON_JOB_CLOSE + 显式 terminate），
        // 等待 worker 收尾；否则 too-core 可能继续写 `.partial` 成为孤儿。
        let stopped =
            too_desktop_egui::logic::download::downloads().shutdown(Duration::from_secs(2));
        if stopped {
            eprintln!("[download] 退出收尾：下载/导入执行器已停止（无 too-core 孤儿）");
        } else {
            eprintln!("[download] 退出收尾：2s 内 worker 未完全退出，子进程已终止");
        }
        // 对应原版 `tray?.destroy()`：在消息循环仍在运行时移除图标。
        self.tray = None;
        self.tray_health = window::TrayAvailability::Missing;
        // eframe 默认在 `on_exit` 后 `std::process::exit(0)`（不跑字段 Drop）：
        // 显式删除 instance.pid，保证正常退出后不留陈旧 PID 记录（Drop 仍兜底）。
        if let Some(instance) = &self.single_instance {
            instance.cleanup();
        }
        eprintln!("[window] 退出：已保存窗口状态 → 移除托盘 → 关闭窗口");
        self.status = "退出：窗口状态已保存，正在关闭".to_string();
    }

    /// 把最近一次非最大化外框 + 最大化标志写入 Store（失败只告警，不阻塞退出）。
    fn persist_window_bounds(&self) {
        if self.screenshot.is_some() {
            return;
        }
        let Some(store) = &self.store else {
            eprintln!("[window] 无可用 Store，窗口状态不落盘");
            return;
        };
        let Some(bounds) = self.bounds_tracker.state() else {
            eprintln!("[window] 尚未取得窗口外框，跳过保存");
            return;
        };
        match window::save_bounds(store, &bounds) {
            Ok(()) => eprintln!(
                "[window] 已保存窗口状态 {} -> meta['{}']",
                bounds.summary(),
                window::WINDOW_BOUNDS_KEY
            ),
            Err(error) => eprintln!("[window] 窗口状态保存失败: {error}"),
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
            if matches!(def.id, "wallpaper-library" | "wardrobe") {
                self.live_dirty = true;
            }
            if def.id == too_desktop_egui::task_center_live::SCREEN_ID {
                // 进入任务中心：强制从生成域读一次（之后只按状态变化轮询）。
                self.task_refresh = true;
            }
            if def.id == SHOW_EDITOR_SCREEN_ID {
                // 进入演出编辑器：强制从编辑域读一次草稿列表（并自动打开最近草稿）。
                self.show_editor_refresh = true;
            }
            if def.id == CREATION_CANVAS_SCREEN_ID {
                // 进入创作画布：强制从生成域读一次工程（无工程时 worker 自动新建默认工程）。
                self.creation_canvas_refresh = true;
            }
            self.status = format!("侧栏「{}」→ 屏幕 {}「{}」", item.label(), def.id, def.label);
            ctx.request_repaint();
        }
    }

    /// 任务中心 worker 事件（每帧 `logic` 处理；窗口隐藏/最小化时也能收尾）。
    ///
    /// **只在任务状态/提示真的变化时**请求重绘（`apply_*` 返回是否变化）。
    fn drain_task_events(&mut self, ctx: &egui::Context) {
        while let Some(event) = self.task_worker.try_recv() {
            let changed = match event {
                TaskEvent::Snapshot { data, .. } => match data {
                    Ok(data) => self.task_live.apply_data(data),
                    Err(error) => self.task_live.apply_error(error),
                },
                TaskEvent::Op {
                    op, result, data, ..
                } => self.task_live.apply_op_result(op, result, data),
                TaskEvent::Error { message, .. } => self.task_live.apply_error(message),
                TaskEvent::Shutdown { error, .. } => {
                    if let Some(error) = error {
                        eprintln!("[task-center] 退出关闭生成域失败: {error}");
                    }
                    false
                }
            };
            if changed {
                ctx.request_repaint();
            }
        }
    }

    /// 任务中心刷新节拍：进入屏幕强制一次；有进行中任务时按 1 s 轮询。
    fn tick_task_center(&mut self, ctx: &egui::Context) {
        if self.screenshot.is_some() {
            return;
        }
        let force = self.task_refresh;
        if self.task_live.refresh_due(std::time::Instant::now(), force) {
            self.task_refresh = false;
            self.enqueue_task(ctx, TaskCommand::Refresh);
        } else if let Some(wait) = self.task_live.next_poll() {
            ctx.request_repaint_after(wait);
        }
    }

    /// 把一条任务命令交给 worker（首次入队才启动线程）。
    ///
    /// 本函数只做一次 mpsc send：不打开 Store、不读生成域、不做文件 I/O。
    fn enqueue_task(&mut self, ctx: &egui::Context, command: TaskCommand) {
        match self.task_worker.enqueue(command) {
            Ok(_) => ctx.request_repaint(),
            Err(error) => {
                eprintln!("[task-center] 入队失败: {error}");
                self.status = format!("任务命令入队失败：{error}");
                self.task_live.apply_error(error);
                ctx.request_repaint();
            }
        }
    }

    /// 任务中心动作 → 生成域命令 / 导航。
    fn handle_task_action(&mut self, ctx: &egui::Context, action: TaskAction) {
        match action {
            TaskAction::Close => {
                if let Some(def) = screens::find_screen("chat") {
                    self.current_screen = def;
                    self.status = "任务中心 → 回聊天页".to_string();
                    ctx.request_repaint();
                }
            }
            TaskAction::Filter(filter) => {
                if self.task_live.set_filter(filter) {
                    ctx.request_repaint();
                }
            }
            TaskAction::OpenCanvas => {
                if let Some(def) = screens::find_screen(CREATION_CANVAS_SCREEN_ID) {
                    self.current_screen = def;
                    // 从任务中心进入画布：强制读一次真实工程。
                    self.creation_canvas_refresh = true;
                    self.status = "任务中心 → 创作画布".to_string();
                    ctx.request_repaint();
                }
            }
            TaskAction::Cancel(job_id) => self.enqueue_task(ctx, TaskCommand::Cancel { job_id }),
            TaskAction::Retry(job_id) => self.enqueue_task(ctx, TaskCommand::Retry { job_id }),
            TaskAction::OpenResult(job_id) => {
                self.enqueue_task(ctx, TaskCommand::OpenResult { job_id })
            }
        }
    }

    /// 退出收尾：有界等待任务中心 worker（不阻塞退出超过 2 s）。
    fn shutdown_task_worker(&mut self) {
        if !self.task_worker.started() {
            return;
        }
        if !self.task_worker.shutdown_bounded(Duration::from_secs(2)) {
            eprintln!("[task-center] worker 未在 2 s 内退出（后台仍在读生成域），继续退出");
        }
    }

    /// 演出编辑器 worker 事件（每帧 `logic` 处理；窗口隐藏/最小化时也能收尾）。
    ///
    /// **只在编辑域数据/提示/保存状态真的变化时**请求重绘（`apply_*` 返回是否变化）。
    fn drain_show_editor_events(&mut self, ctx: &egui::Context) {
        while let Some(event) = self.show_editor_worker.try_recv() {
            let changed = match event {
                EditorEvent::Snapshot { data, .. } => match data {
                    Ok(data) => self.show_editor_live.apply_data(data),
                    Err(error) => self.show_editor_live.apply_error(error),
                },
                EditorEvent::Op { seq, op, result } => {
                    self.show_editor_live.apply_op(seq, op, result)
                }
                EditorEvent::Error { message, .. } => self.show_editor_live.apply_error(message),
                EditorEvent::Shutdown { error, .. } => {
                    if let Some(error) = error {
                        eprintln!("[show-editor] 退出关闭编辑域失败: {error}");
                    }
                    false
                }
            };
            if changed {
                ctx.request_repaint();
            }
        }
    }

    /// 进入演出编辑器屏的首次/强制刷新（只入队一条 `Refresh`）。
    fn tick_show_editor(&mut self, ctx: &egui::Context) {
        if self.screenshot.is_some() {
            return;
        }
        let force = self.show_editor_refresh;
        if self.show_editor_live.refresh_due(force) {
            self.show_editor_refresh = false;
            self.enqueue_show_editor(ctx, EditorCommand::Refresh);
        }
    }

    /// 把一条演出编辑器命令交给 worker（首次入队才启动线程）。
    ///
    /// 本函数只做一次 mpsc send：不打开 Store、不弹 rfd、不做文件 I/O。
    fn enqueue_show_editor(&mut self, ctx: &egui::Context, command: EditorCommand) -> Option<u64> {
        match self.show_editor_worker.enqueue(command) {
            Ok(seq) => {
                ctx.request_repaint();
                Some(seq)
            }
            Err(error) => {
                eprintln!("[show-editor] 入队失败: {error}");
                self.status = format!("演出编辑器命令入队失败：{error}");
                self.show_editor_live.apply_error(error);
                ctx.request_repaint();
                None
            }
        }
    }

    /// 执行演出编辑器屏上动作：选择/播放头/缩放是纯 UI；其余只入队。
    fn handle_show_editor_action(&mut self, ctx: &egui::Context, action: ShowEditorAction) {
        match action {
            ShowEditorAction::NewDraft => self.enqueue_editor_op(ctx, EditorCommand::NewDraft),
            ShowEditorAction::OpenPackage => {
                self.enqueue_editor_op(ctx, EditorCommand::ImportPackage)
            }
            ShowEditorAction::OpenDraft(id) => {
                self.enqueue_editor_op(ctx, EditorCommand::OpenDraft { id })
            }
            ShowEditorAction::AddVideo => {
                self.enqueue_editor_op(ctx, EditorCommand::AddVideo { paths: None })
            }
            ShowEditorAction::Save => self.enqueue_editor_op(ctx, EditorCommand::Save),
            ShowEditorAction::ExportAs => self.enqueue_editor_op(ctx, EditorCommand::ExportAs),
            ShowEditorAction::SelectClip(id) => {
                if self.show_editor_live.select_clip(&id) {
                    ctx.request_repaint();
                }
            }
            ShowEditorAction::SelectAction(id) => {
                if self.show_editor_live.select_action(&id) {
                    ctx.request_repaint();
                }
            }
            ShowEditorAction::ClearSelection => {
                if self.show_editor_live.clear_selection() {
                    ctx.request_repaint();
                }
            }
            ShowEditorAction::DeleteSelected => {
                if let Some(clip_id) = self.show_editor_live.selected_clip().map(str::to_string) {
                    self.enqueue_editor_op(ctx, EditorCommand::DeleteClip { clip_id });
                } else if let Some(action_id) =
                    self.show_editor_live.selected_action().map(str::to_string)
                {
                    self.enqueue_editor_op(ctx, EditorCommand::DeleteAction { action_id });
                }
            }
            ShowEditorAction::ReorderSelected(direction) => {
                if let Some(clip_id) = self.show_editor_live.selected_clip().map(str::to_string) {
                    self.enqueue_editor_op(ctx, EditorCommand::ReorderClip { clip_id, direction });
                }
            }
            ShowEditorAction::Seek(ms) => {
                if self.show_editor_live.seek(ms) {
                    ctx.request_repaint();
                }
            }
            ShowEditorAction::PlayPause => {
                if self.show_editor_live.toggle_play(std::time::Instant::now()) {
                    ctx.request_repaint();
                }
            }
            ShowEditorAction::SeekStart => {
                self.show_editor_live.pause();
                if self.show_editor_live.seek(0.0) {
                    ctx.request_repaint();
                }
            }
            ShowEditorAction::ZoomFit => {
                if self.show_editor_live.zoom_fit() {
                    ctx.request_repaint();
                }
            }
            ShowEditorAction::CycleZoom => {
                if self.show_editor_live.cycle_zoom() {
                    ctx.request_repaint();
                }
            }
            ShowEditorAction::Scroll(delta) => {
                if self.show_editor_live.scroll_by(delta) {
                    ctx.request_repaint();
                }
            }
            ShowEditorAction::Refresh => {
                self.show_editor_refresh = true;
                ctx.request_repaint();
            }
        }
    }

    /// 入队一条编辑命令并标记进行中（状态行「正在…」）。
    fn enqueue_editor_op(&mut self, ctx: &egui::Context, command: EditorCommand) {
        let op = command.op();
        match self.show_editor_worker.enqueue(command) {
            Ok(seq) => {
                if let Some(op) = op {
                    self.show_editor_live.begin_op(seq, op);
                }
                ctx.request_repaint();
            }
            Err(error) => {
                eprintln!("[show-editor] 入队失败: {error}");
                self.status = format!("演出编辑器命令入队失败：{error}");
                self.show_editor_live.apply_error(error);
                ctx.request_repaint();
            }
        }
    }

    /// 演出编辑器键盘（空格播放、Delete 删除、Ctrl+S 保存、[ ] 调序、方向键定位）。
    fn handle_show_editor_keys(&mut self, ctx: &egui::Context) -> Option<ShowEditorAction> {
        if self.screenshot.is_some() || self.current_screen.id != SHOW_EDITOR_SCREEN_ID {
            return None;
        }
        let modifiers = ctx.input(|input| input.modifiers);
        let ctrl = modifiers.ctrl || modifiers.command;
        let key = |k: egui::Key| ctx.input(|input| input.key_pressed(k));
        if ctrl && key(egui::Key::S) {
            return Some(if modifiers.shift {
                ShowEditorAction::ExportAs
            } else {
                ShowEditorAction::Save
            });
        }
        if ctrl && key(egui::Key::O) {
            return Some(ShowEditorAction::OpenPackage);
        }
        if ctrl && key(egui::Key::N) {
            return Some(ShowEditorAction::NewDraft);
        }
        if key(egui::Key::Space) {
            return Some(ShowEditorAction::PlayPause);
        }
        if key(egui::Key::Delete) || key(egui::Key::Backspace) {
            return Some(ShowEditorAction::DeleteSelected);
        }
        if key(egui::Key::OpenBracket) {
            return Some(ShowEditorAction::ReorderSelected(-1));
        }
        if key(egui::Key::CloseBracket) {
            return Some(ShowEditorAction::ReorderSelected(1));
        }
        if key(egui::Key::Home) {
            return Some(ShowEditorAction::SeekStart);
        }
        if key(egui::Key::ArrowLeft) {
            let cursor = self.show_editor_live.cursor_ms();
            return Some(ShowEditorAction::Seek(cursor - 100.0));
        }
        if key(egui::Key::ArrowRight) {
            let cursor = self.show_editor_live.cursor_ms();
            return Some(ShowEditorAction::Seek(cursor + 100.0));
        }
        None
    }

    /// 退出收尾：有界等待演出编辑器 worker（不阻塞退出超过 2 s）。
    fn shutdown_show_editor_worker(&mut self) {
        if !self.show_editor_worker.started() {
            return;
        }
        if !self
            .show_editor_worker
            .shutdown_bounded(Duration::from_secs(2))
        {
            eprintln!("[show-editor] worker 未在 2 s 内退出（后台仍在读编辑域），继续退出");
        }
    }

    /// 创作画布 worker 事件（每帧 `logic` 处理；窗口隐藏/最小化时也能收尾）。
    ///
    /// **只在工程数据/保存状态/提示真的变化时**请求重绘（`apply_*` 返回是否变化）。
    fn drain_canvas_events(&mut self, ctx: &egui::Context) {
        while let Some(event) = self.creation_canvas_worker.try_recv() {
            let changed = match event {
                CanvasEvent::Snapshot { data, .. } => match data {
                    Ok(data) => self.creation_canvas_live.apply_data(data),
                    Err(error) => self.creation_canvas_live.apply_error(error),
                },
                CanvasEvent::Op {
                    op, result, data, ..
                } => self.creation_canvas_live.apply_op(op, result, data),
                CanvasEvent::Error { message, .. } => {
                    self.creation_canvas_live.apply_error(message)
                }
                CanvasEvent::Shutdown { error, .. } => {
                    if let Some(error) = error {
                        eprintln!("[creation-canvas] 退出关闭生成域失败: {error}");
                    }
                    false
                }
            };
            if changed {
                ctx.request_repaint();
            }
        }
    }

    /// 进入创作画布屏的首次/轮询刷新（只入队一条 `Refresh`）。
    fn tick_creation_canvas(&mut self, ctx: &egui::Context) {
        if self.screenshot.is_some() {
            return;
        }
        let force = self.creation_canvas_refresh;
        if self
            .creation_canvas_live
            .refresh_due(std::time::Instant::now(), force)
        {
            self.creation_canvas_refresh = false;
            self.creation_canvas_live
                .mark_refreshed(std::time::Instant::now());
            self.enqueue_canvas(ctx, CanvasCommand::Refresh);
        } else if let Some(wait) = self.creation_canvas_live.next_poll() {
            ctx.request_repaint_after(wait);
        }
    }

    /// 把一条画布命令交给 worker（首次入队才启动线程）。
    ///
    /// 本函数只做一次 mpsc send：不打开 Store、不读数据库、不做文件 I/O。
    fn enqueue_canvas(&mut self, ctx: &egui::Context, command: CanvasCommand) {
        match self.creation_canvas_worker.enqueue(command) {
            Ok(_) => ctx.request_repaint(),
            Err(error) => {
                eprintln!("[creation-canvas] 入队失败: {error}");
                self.status = format!("创作画布命令入队失败：{error}");
                self.creation_canvas_live.apply_error(error);
                ctx.request_repaint();
            }
        }
    }

    /// 创作画布动作 → 生成域命令（只入队；读取/保存在 worker）。
    fn handle_canvas_action(&mut self, ctx: &egui::Context, action: CanvasAction) {
        match action {
            CanvasAction::Repaint => ctx.request_repaint(),
            CanvasAction::Refresh => {
                self.creation_canvas_refresh = true;
                ctx.request_repaint();
            }
            CanvasAction::NewProject => self.enqueue_canvas(ctx, CanvasCommand::NewProject),
            CanvasAction::OpenProject(id) => {
                self.enqueue_canvas(ctx, CanvasCommand::OpenProject { id })
            }
            CanvasAction::Save => self.enqueue_canvas(ctx, CanvasCommand::Save),
            CanvasAction::Apply(mutation) => {
                self.enqueue_canvas(ctx, CanvasCommand::Apply(mutation))
            }
            CanvasAction::Submit(node_id) => {
                self.enqueue_canvas(ctx, CanvasCommand::Submit { node_id })
            }
            CanvasAction::Cancel(job_id) => {
                self.enqueue_canvas(ctx, CanvasCommand::Cancel { job_id })
            }
            CanvasAction::RememberSelection {
                project_id,
                node_ids,
                edge_id,
            } => self.enqueue_canvas(
                ctx,
                CanvasCommand::RememberSelection {
                    project_id,
                    node_ids,
                    edge_id,
                },
            ),
        }
    }

    /// 退出收尾：有界等待创作画布 worker（不阻塞退出超过 2 s）。
    fn shutdown_canvas_worker(&mut self) {
        if !self.creation_canvas_worker.started() {
            return;
        }
        if !self
            .creation_canvas_worker
            .shutdown_bounded(Duration::from_secs(2))
        {
            eprintln!("[creation-canvas] worker 未在 2 s 内退出（后台仍在读生成域），继续退出");
        }
    }

    /// 把一条媒体命令交给 worker（首次入队才启动线程）。
    ///
    /// 本函数只做一次 mpsc send：不打开 Store、不启动 Lively、不复制导入文件。
    fn enqueue_media(&mut self, ctx: &egui::Context, command: MediaCommand) -> Option<u64> {
        match self.media.enqueue(command) {
            Ok(seq) => {
                ctx.request_repaint();
                Some(seq)
            }
            Err(error) => {
                eprintln!("[desktop-media] 入队失败: {error}");
                self.status = format!("媒体命令入队失败：{error}");
                ctx.request_repaint();
                None
            }
        }
    }

    /// 从 Store 重新同步当前交互屏（进入屏幕、导入完成、轮播 tick 后）。
    ///
    /// 只入队刷新命令；Store 读取与状态计算在 worker 线程完成。
    fn sync_live_state(&mut self, ctx: &egui::Context) {
        let id = self.current_screen.id;
        if !matches!(id, "wallpaper-library" | "wardrobe") {
            self.live_dirty = false;
            return;
        }
        let command = if id == "wallpaper-library" {
            MediaCommand::RefreshWallpaper
        } else {
            MediaCommand::RefreshWardrobe {
                fallback_outfit_id: self.wardrobe_live.outfit_id().to_string(),
            }
        };
        if self.enqueue_media(ctx, command).is_none() {
            let message = "媒体 worker 不可用";
            match id {
                "wallpaper-library" => self.wallpaper_live.set_error(message),
                "wardrobe" => self.wardrobe_live.set_error(message),
                _ => {}
            }
        }
        self.live_dirty = false;
    }

    /// 每秒驱动一次播放调度（轮播推进/失败关闭自动播放）。
    ///
    /// UI 侧只按 [`TickGate`] 入队 `Tick` 并处理事件；worker 忙时自行丢弃 Tick，
    /// 不会在主线程等待 Lively。`next` 失败的事件不会触发立即重试（闸门到下一
    /// 个 1 s 边界才再次放行）。
    fn tick_desktop_media(&mut self, ctx: &egui::Context) {
        if self.screenshot.is_some() || !self.media_needs_tick {
            return;
        }
        let now = std::time::Instant::now();
        if let Some(wait) = self.media_tick_gate.poll(now) {
            ctx.request_repaint_after(wait);
            return;
        }
        if self.enqueue_media(ctx, MediaCommand::Tick).is_none() {
            self.media_needs_tick = false;
            self.media_tick_gate.reset();
            return;
        }
        ctx.request_repaint_after(TICK_INTERVAL);
    }

    /// 打开 rfd 文件选择器（后台线程，避免阻塞 painter）；结果由 [`Self::poll_import_pick`] 取回。
    fn start_import_pick(&mut self, ctx: &egui::Context, target: ImportTarget) {
        if self.import_pick.is_some() || self.screenshot.is_some() {
            return;
        }
        match &target {
            ImportTarget::Wallpaper if self.wallpaper_live.is_busy() => return,
            ImportTarget::Wardrobe { .. } if self.wardrobe_live.is_busy() => return,
            _ => {}
        }
        match &target {
            ImportTarget::Wallpaper => self.wallpaper_live.set_picking(),
            ImportTarget::Wardrobe { .. } => self.wardrobe_live.set_picking(),
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.import_pick = Some(rx);
        let pick_target = target.clone();
        self.import_target = Some(target);
        let notify = ctx.clone();
        std::thread::spawn(move || {
            let dialog = rfd::FileDialog::new();
            let picked = match pick_target {
                ImportTarget::Wallpaper => dialog
                    .set_title("导入壁纸")
                    .add_filter(
                        "图片或视频",
                        &["png", "jpg", "jpeg", "webp", "mp4", "webm", "mov"],
                    )
                    .pick_files(),
                ImportTarget::Wardrobe { .. } => dialog
                    .set_title("选择日常视频")
                    .add_filter("视频", &["mp4", "webm", "mov"])
                    .pick_files(),
            };
            let _ = tx.send(picked);
            notify.request_repaint();
        });
        ctx.request_repaint();
    }

    /// 取回 rfd 结果并把导入命令入队（导入/绑定本身在 worker 执行）。
    fn poll_import_pick(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.import_pick.take() else {
            return;
        };
        match rx.try_recv() {
            Ok(picked) => {
                let target = self.import_target.take();
                let paths = picked.unwrap_or_default();
                if paths.is_empty() {
                    // 取消：与上游 `paths.length === 0` 一样保持安静。
                    self.wallpaper_live.cancel_picking();
                    self.wardrobe_live.cancel_picking();
                } else if let Some(target) = target {
                    self.enqueue_import(ctx, target, paths);
                }
                ctx.request_repaint();
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.import_pick = Some(rx);
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.import_target = None;
                self.wallpaper_live.cancel_picking();
                self.wardrobe_live.cancel_picking();
                ctx.request_repaint();
            }
        }
    }

    /// 文件选择完成后把导入任务入队（壁纸库只入库；衣橱导入后绑定到点击时的装扮）。
    fn enqueue_import(&mut self, ctx: &egui::Context, target: ImportTarget, paths: Vec<PathBuf>) {
        let files: Vec<String> = paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        if files.is_empty() {
            self.wallpaper_live.cancel_picking();
            self.wardrobe_live.cancel_picking();
            return;
        }
        match &target {
            ImportTarget::Wallpaper => self.wallpaper_live.begin_remote("正在导入壁纸…"),
            ImportTarget::Wardrobe { outfit_id } => {
                // 选择器打开期间装扮选择被 `busy` 挡住；这里守住绑定目标与当前装扮一致。
                debug_assert_eq!(outfit_id, self.wardrobe_live.outfit_id());
                self.wardrobe_live.begin_remote("正在导入视频…");
            }
        }
        let command = MediaCommand::Import {
            target: target.clone(),
            files,
        };
        let seq = self.enqueue_media(ctx, command);
        match (&target, seq) {
            (ImportTarget::Wallpaper, Some(seq)) => self.wallpaper_op_seq = Some(seq),
            (ImportTarget::Wardrobe { .. }, Some(seq)) => self.wardrobe_op_seq = Some(seq),
            (ImportTarget::Wallpaper, None) => {
                self.wallpaper_op_seq = None;
                self.wallpaper_live
                    .finish_remote(Some(WallpaperNotice::error("媒体 worker 不可用")));
            }
            (ImportTarget::Wardrobe { .. }, None) => {
                self.wardrobe_op_seq = None;
                self.wardrobe_live
                    .finish_remote(Some(WardrobeNotice::error("媒体 worker 不可用")));
            }
        }
    }

    /// 执行壁纸库动作：只解析目标/入队，不同步调用媒体 API。
    fn handle_wallpaper_action(&mut self, ctx: &egui::Context, action: WallpaperAction) {
        match action {
            WallpaperAction::Import => self.start_import_pick(ctx, ImportTarget::Wallpaper),
            WallpaperAction::Apply(index) => {
                if self.import_pick.is_some() {
                    return;
                }
                if !self.wallpaper_live.loaded() {
                    // 首次进入屏幕的刷新还在 worker 里：先请求重绘，等状态到达。
                    self.live_dirty = true;
                    ctx.request_repaint();
                    return;
                }
                let Some(item) = self.wallpaper_live.resolve_apply(index) else {
                    self.wallpaper_live.set_error(MSG_EMPTY_LIBRARY);
                    ctx.request_repaint();
                    return;
                };
                self.wallpaper_live.begin_remote("正在设置壁纸…");
                let command = MediaCommand::ApplyWallpaper { asset_id: item.id };
                match self.enqueue_media(ctx, command) {
                    Some(seq) => self.wallpaper_op_seq = Some(seq),
                    None => {
                        self.wallpaper_op_seq = None;
                        self.wallpaper_live
                            .finish_remote(Some(WallpaperNotice::error("媒体 worker 不可用")));
                    }
                }
                ctx.request_repaint();
            }
            WallpaperAction::Stop => {
                self.wallpaper_live.begin_remote("正在停止桌面…");
                match self.enqueue_media(ctx, MediaCommand::StopWallpaper) {
                    Some(seq) => self.wallpaper_op_seq = Some(seq),
                    None => {
                        self.wallpaper_op_seq = None;
                        self.wallpaper_live
                            .finish_remote(Some(WallpaperNotice::error("媒体 worker 不可用")));
                    }
                }
                ctx.request_repaint();
            }
        }
    }

    /// 执行衣橱动作：只解析目标/入队，不同步调用媒体 API。
    fn handle_wardrobe_action(&mut self, ctx: &egui::Context, action: WardrobeAction) {
        match action {
            WardrobeAction::OpenContent => self.wardrobe_live.open_content(),
            WardrobeAction::CloseContent => self.wardrobe_live.close_content(),
            WardrobeAction::AddVideo => self.start_import_pick(
                ctx,
                ImportTarget::Wardrobe {
                    outfit_id: self.wardrobe_live.outfit_id().to_string(),
                },
            ),
            WardrobeAction::Select(index) => {
                if self.import_pick.is_some()
                    || self.wardrobe_live.is_busy()
                    || index >= TILE_IDS.len()
                    || index == self.wardrobe_live.selected()
                {
                    return;
                }
                let outfit_id = TILE_IDS[index].to_string();
                self.wardrobe_live.begin_remote("正在切换装扮…");
                match self.enqueue_media(ctx, MediaCommand::SelectOutfit { outfit_id }) {
                    Some(seq) => self.wardrobe_op_seq = Some(seq),
                    None => {
                        self.wardrobe_op_seq = None;
                        self.wardrobe_live
                            .finish_remote(Some(WardrobeNotice::error("媒体 worker 不可用")));
                    }
                }
            }
            WardrobeAction::Apply => {
                if self.import_pick.is_some() || self.wardrobe_live.is_busy() {
                    return;
                }
                if !self.wardrobe_live.can_apply() {
                    return;
                }
                if self.wardrobe_live.dailies().is_empty() {
                    self.wardrobe_live.set_error(MSG_EMPTY_OUTFIT);
                    ctx.request_repaint();
                    return;
                }
                let outfit_id = self.wardrobe_live.outfit_id().to_string();
                self.wardrobe_live.begin_remote("正在设为桌面…");
                match self.enqueue_media(ctx, MediaCommand::ApplyOutfit { outfit_id }) {
                    Some(seq) => self.wardrobe_op_seq = Some(seq),
                    None => {
                        self.wardrobe_op_seq = None;
                        self.wardrobe_live
                            .finish_remote(Some(WardrobeNotice::error("媒体 worker 不可用")));
                    }
                }
            }
        }
        ctx.request_repaint();
    }

    /// 处理 worker 事件（每帧 `logic` 调用；窗口隐藏/最小化时仍会执行）。
    fn drain_media_events(&mut self, ctx: &egui::Context) {
        let events: Vec<MediaEvent> = std::iter::from_fn(|| self.media.try_recv()).collect();
        for event in events {
            match event {
                MediaEvent::Wallpaper {
                    seq,
                    op,
                    result,
                    state,
                } => self.handle_wallpaper_event(seq, op, result, state),
                MediaEvent::Wardrobe {
                    seq,
                    op,
                    result,
                    state,
                } => self.handle_wardrobe_event(seq, op, result, state),
                MediaEvent::Tick {
                    needs_tick, error, ..
                } => {
                    self.set_media_needs_tick(needs_tick);
                    if let Some(error) = error {
                        eprintln!("[desktop-media] 轮播调度失败: {error}");
                        self.status = format!("轮播调度失败：{error}");
                    }
                    if matches!(self.current_screen.id, "wallpaper-library" | "wardrobe") {
                        self.live_dirty = true;
                    }
                }
                MediaEvent::Error { seq, message } => self.handle_media_error(seq, message),
                MediaEvent::Shutdown { error, .. } => {
                    if let Some(error) = error {
                        eprintln!("[desktop-media] 退出关闭媒体宿主失败: {error}");
                    }
                }
            }
            ctx.request_repaint();
        }
    }

    /// 壁纸事件：先应用状态，最后按「最新序号」决定是否显示成功/失败并结束 busy。
    fn handle_wallpaper_event(
        &mut self,
        seq: u64,
        op: Option<WallpaperOp>,
        result: Result<(), String>,
        state: Result<WallpaperState, String>,
    ) {
        let state_error = match state {
            Ok(state) => {
                self.set_media_needs_tick(state.needs_tick);
                self.wallpaper_live
                    .apply_remote_state(state.library, state.current);
                None
            }
            Err(error) => Some(error),
        };
        let Some(op) = op else {
            if let Some(error) = state_error {
                self.wallpaper_live
                    .set_remote_notice(WallpaperNotice::error(error));
            }
            return;
        };
        // 被后续 Apply/Stop 取代的旧结果：只应用状态，不覆盖当前的「正在设置…」。
        if self.wallpaper_op_seq != Some(seq) {
            return;
        }
        self.wallpaper_op_seq = None;
        let notice = match (result, state_error) {
            (Err(error), _) => WallpaperNotice::error(error),
            (Ok(()), Some(error)) => WallpaperNotice::error(error),
            (Ok(()), None) => match op {
                WallpaperOp::Apply => {
                    let name = self
                        .wallpaper_live
                        .current()
                        .map(|item| item.name.clone())
                        .unwrap_or_else(|| "壁纸".to_string());
                    WallpaperNotice::info(format!("已设为桌面：{name}"))
                }
                WallpaperOp::Stop => WallpaperNotice::info(MSG_STOPPED),
                WallpaperOp::Import { count } => {
                    WallpaperNotice::info(format!("{MSG_IMPORTED} {count} 个文件"))
                }
            },
        };
        self.wallpaper_live.finish_remote(Some(notice));
    }

    /// 衣橱事件（与壁纸同样的「最新序号」规则）。
    fn handle_wardrobe_event(
        &mut self,
        seq: u64,
        op: Option<WardrobeOp>,
        result: Result<(), String>,
        state: Result<WardrobeState, String>,
    ) {
        let state_error = match state {
            Ok(state) => {
                self.set_media_needs_tick(state.needs_tick);
                let selected = state.selected;
                self.wardrobe_live.apply_remote_state(
                    selected.as_deref(),
                    state.dailies,
                    state.applied,
                );
                None
            }
            Err(error) => Some(error),
        };
        let Some(op) = op else {
            if let Some(error) = state_error {
                self.wardrobe_live
                    .set_remote_notice(WardrobeNotice::error(error));
            }
            return;
        };
        if self.wardrobe_op_seq != Some(seq) {
            return;
        }
        self.wardrobe_op_seq = None;
        let notice = match (result, state_error) {
            (Err(error), _) => Some(WardrobeNotice::error(error)),
            (Ok(()), Some(error)) => Some(WardrobeNotice::error(error)),
            (Ok(()), None) => match op {
                WardrobeOp::Select => None,
                WardrobeOp::Apply => Some(WardrobeNotice::info(format!(
                    "已设为桌面：{} · {} 个日常",
                    self.wardrobe_live.outfit_name(),
                    self.wardrobe_live.dailies().len()
                ))),
                WardrobeOp::Import { .. } => Some(WardrobeNotice::info(format!(
                    "已加入当前装扮（{}）",
                    self.wardrobe_live.outfit_name()
                ))),
            },
        };
        self.wardrobe_live.finish_remote(notice);
    }

    /// 后端打开失败等 worker 级错误。
    fn handle_media_error(&mut self, seq: u64, message: String) {
        eprintln!("[desktop-media] {message}");
        self.status = message.clone();
        self.set_media_needs_tick(false);
        if self.wallpaper_op_seq == Some(seq) {
            self.wallpaper_op_seq = None;
            self.wallpaper_live
                .finish_remote(Some(WallpaperNotice::error(message)));
            return;
        }
        if self.wardrobe_op_seq == Some(seq) {
            self.wardrobe_op_seq = None;
            self.wardrobe_live
                .finish_remote(Some(WardrobeNotice::error(message)));
            return;
        }
        // 纯刷新失败：不覆盖进行中操作的 busy。
        match self.current_screen.id {
            "wallpaper-library" => {
                if self.wallpaper_op_seq.is_some() {
                    self.wallpaper_live
                        .set_remote_notice(WallpaperNotice::error(message));
                } else {
                    self.wallpaper_live.set_error(message);
                }
            }
            "wardrobe" => {
                if self.wardrobe_op_seq.is_some() {
                    self.wardrobe_live
                        .set_remote_notice(WardrobeNotice::error(message));
                } else {
                    self.wardrobe_live.set_error(message);
                }
            }
            _ => {}
        }
    }

    /// 更新 tick 需求；从空闲变为运行时重置闸门（允许重新开始 1 s 调度）。
    fn set_media_needs_tick(&mut self, needs_tick: bool) {
        if needs_tick && !self.media_needs_tick {
            self.media_tick_gate.reset();
        }
        self.media_needs_tick = needs_tick;
    }

    /// 退出：先让 worker 停止 Lively/清 activeMode，再有界等待线程退出。
    fn shutdown_media_worker(&mut self) {
        if !self.media.started() {
            return;
        }
        let stopped = self.media.shutdown_bounded(Duration::from_secs(2));
        if stopped {
            eprintln!(
                "[desktop-media] 退出：媒体 worker 已停止（Lively 已关闭；Store activeMode 已清理）"
            );
        } else {
            eprintln!(
                "[desktop-media] 退出：2s 内媒体 worker 未退出（同步媒体调用仍在进行，进程退出）"
            );
        }
    }

    /// 退出：先停后台模型 worker（有界 2 s），再走既有「窗口保存 → 下载 shutdown →
    /// 托盘 → pid」顺序。模型请求卡在同步网络读时最多等 2 s，不让退出挂死。
    fn shutdown_model_worker(&mut self) {
        let Some(agent) = &mut self.agent else {
            return;
        };
        let stopped = agent.shutdown_model_worker();
        if stopped {
            eprintln!("[agent-model] 退出：模型 worker 已停止");
        } else {
            eprintln!(
                "[agent-model] 退出：2s 内模型 worker 未退出（同步模型调用仍在进行，进程退出）"
            );
        }
    }

    /// 打开开发面板时才加载主题字体（16.5 MiB 解码后的全量 CJK 字体）。
    ///
    /// 十个目标屏幕全部由 Skia 绘制，egui 侧只有开发面板需要中文文本；默认收起时
    /// 不加载这份字体（`docs/memory-profile-report.md` 的「主题字体按需加载」项）。
    fn ensure_theme_fonts(&mut self, ctx: &egui::Context) {
        if self.theme_fonts_loaded {
            return;
        }
        self.theme_fonts_loaded = true;
        let warnings = self.theme.apply_fonts(ctx, self.theme_base_dir.as_deref());
        if !warnings.is_empty() {
            self.status = format!("字体告警 {} 条: {}", warnings.len(), warnings.join("；"));
        }
        ctx.request_repaint();
    }

    /// 浮动开发面板（F1）：屏幕切换、状态回执、窗口截图、悬浮球设置入口。只在交互模式显示。
    fn show_dev_panel(&mut self, ctx: &egui::Context) {
        if !self.dev_panel_open {
            return;
        }
        self.ensure_theme_fonts(ctx);
        let current_id = self.current_screen.id;
        let status = self.status.clone();
        let floatball_status = self.floatball_status.summary();
        let mut floatball_visible = self.floatball_effective_visible();
        let theme = &self.theme;
        let mut open = true;
        let mut next_screen: Option<&'static screens::ScreenDef> = None;
        let mut capture_clicked = false;
        let mut floatball_changed = false;
        let mut open_floatball_settings = false;

        egui::Window::new("开发面板")
            .open(&mut open)
            .default_pos([260.0, 64.0])
            .default_width(340.0)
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
                ui.separator();
                ui.label(
                    egui::RichText::new("桌面悬浮球（真实独立窗口）")
                        .size(theme.typography.sizes.sm)
                        .color(theme.colors.text_secondary.to_egui()),
                );
                ui.label(
                    egui::RichText::new(floatball_status)
                        .size(theme.typography.sizes.xs)
                        .color(theme.colors.text_muted.to_egui()),
                );
                if ui
                    .checkbox(&mut floatball_visible, "显示桌面悬浮球")
                    .changed()
                {
                    floatball_changed = true;
                }
                if ui.button("悬浮球设置…").clicked() {
                    open_floatball_settings = true;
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
                if def.id == too_desktop_egui::task_center_live::SCREEN_ID {
                    // 开发面板进入任务中心同样强制刷新一次真实任务列表。
                    self.task_refresh = true;
                }
                if def.id == SHOW_EDITOR_SCREEN_ID {
                    // 开发面板进入演出编辑器同样强制刷新一次编辑域。
                    self.show_editor_refresh = true;
                }
                if def.id == CREATION_CANVAS_SCREEN_ID {
                    // 开发面板进入创作画布同样强制刷新一次工程数据。
                    self.creation_canvas_refresh = true;
                }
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
        if floatball_changed {
            self.set_floatball_enabled(ctx, floatball_visible);
        }
        if open_floatball_settings {
            self.floatball_settings_open = true;
            self.ensure_theme_fonts(ctx);
        }
    }

    /// 「设置 · 悬浮球」小窗：开关、状态、位置与降级原因（主窗口内 egui 面板）。
    ///
    /// 上游「设置 → 悬浮球」页在本移植里只有像素导航项、尚未逐像素迁移；这里提供
    /// 同一设置数据（`interactionWidget.enabled/position`）的可用 UI，降级状态也在此
    /// 展示（任务要求「在设置里显示状态」）。
    fn show_floatball_settings(&mut self, ctx: &egui::Context) {
        if !self.floatball_settings_open {
            return;
        }
        self.ensure_theme_fonts(ctx);
        let mut open = true;
        let mut visible = self.floatball_effective_visible();
        let mut changed = false;
        let mut open_main = false;
        let mut quit = false;
        let status = self.floatball_status.summary();
        let position = match &self.floatball_position {
            Some(position) => format!(
                "{} · 归一化 ({:.4}, {:.4})",
                position.display_id, position.x, position.y
            ),
            None => "未保存（默认右下角 24px）".to_string(),
        };
        let force_show = self.floatball_force_show;
        egui::Window::new("设置 · 悬浮球")
            .open(&mut open)
            .default_pos([360.0, 140.0])
            .default_width(380.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.heading("桌面悬浮球");
                if ui.checkbox(&mut visible, "显示桌面悬浮球").changed() {
                    changed = true;
                }
                ui.label("拖动可调整位置，点击打开对话与互动。");
                ui.add_space(6.0);
                ui.separator();
                ui.label(format!("状态：{status}"));
                ui.label(format!("位置：{position}"));
                if force_show {
                    ui.label("当前由 --floatball-show 强制显示（冒烟）；手动切换后会写回设置。");
                }
                ui.add_space(6.0);
                ui.label(
                    "说明：上游「设置 → 悬浮球」页尚未逐像素迁移；此处提供同一 \
                     interactionWidget.enabled/position 开关与降级状态。",
                );
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("打开主窗口").clicked() {
                        open_main = true;
                    }
                    if ui.button("退出 TooDesktop").clicked() {
                        quit = true;
                    }
                });
            });
        self.floatball_settings_open = open;
        if changed {
            self.set_floatball_enabled(ctx, visible);
        }
        if open_main {
            self.show_main_window(ctx, "悬浮球设置");
        }
        if quit {
            self.begin_exit(ctx);
        }
    }
}

impl eframe::App for ShellApp {
    /// 窗口最小化/隐藏时 eframe 只跑 `logic`（不跑 `ui`）：托盘命令必须在这里
    /// 取出执行，才能把最小化的主窗口恢复出来。
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // 窗口外框恢复/跟踪：放在最前，保证同帧的关闭策略看到最新状态。
        self.tick_window(ctx, frame);
        // 独立悬浮球窗口：首帧创建，之后每帧取事件（主窗口隐藏/最小化时 logic 仍会跑）。
        self.tick_floatball(ctx);
        // 壁纸/衣橱 worker 事件：窗口隐藏/最小化时也要处理 tick 结果与状态。
        self.drain_media_events(ctx);
        // 任务中心 worker 事件：只在任务状态变化时请求重绘。
        self.drain_task_events(ctx);
        // 演出编辑器 worker 事件：编辑域数据/保存状态变化时请求重绘。
        self.drain_show_editor_events(ctx);
        // 创作画布 worker 事件：工程数据/保存状态变化时请求重绘。
        self.drain_canvas_events(ctx);
        // 壁纸/日常轮播调度（只入队 Tick；worker 忙时自行丢弃；每秒一次）。
        self.tick_desktop_media(ctx);
        // P1-1：第二实例按 PID 找到窗口后会直接 ShowWindow；命名事件是备选通道，
        // 后台监听线程置位后 `request_repaint`，这里恢复/置前（含托盘隐藏态）。
        if let Some(instance) = &self.single_instance {
            if instance.take_activation_request() {
                self.restore_from_activation(ctx);
            }
        }
        if self.tray_pending {
            self.tray_pending = false;
            // 诊断/剖析：不建托盘（用于测 tray-icon 的通知区域/菜单固定成本）。
            if mem_profile::flag("TOO_TRAY_DISABLE") {
                self.tray_health = window::TrayAvailability::Missing;
                mem_profile::log("tray disabled by TOO_TRAY_DISABLE");
            } else {
                mem_profile::log("tray install begin");
                match tray::Tray::install(ctx.clone(), self.floatball_effective_visible()) {
                    Ok(tray) => {
                        mem_profile::log("tray install done");
                        eprintln!(
                            "[tray] 系统托盘已创建：图标=icon-32.png tooltip={} 菜单项={}（上游 4 项 + 悬浮球联动 1 项）",
                            tray::TRAY_TOOLTIP,
                            tray::TRAY_MENU.len() + 1
                        );
                        self.tray = Some(tray);
                        // 自检完成前乐观按「可用」处理（见 window::TrayAvailability::Pending）。
                        self.tray_health = window::TrayAvailability::Pending;
                        // 约 500ms 后核对一次：图标确实进了通知区域吗？
                        self.tray_check_attempts = 0;
                        self.tray_check_at =
                            Some(std::time::Instant::now() + Duration::from_millis(500));
                    }
                    Err(error) => {
                        // 与上游一致：没有托盘就不驻留，主窗口关闭即退出。
                        self.tray_health = window::TrayAvailability::Missing;
                        eprintln!(
                            "[tray] 系统托盘创建失败（主窗口继续运行；关闭窗口将直接退出）: {error}"
                        );
                    }
                }
            }
        }
        if let Some(at) = self.tray_check_at {
            let now = std::time::Instant::now();
            if now >= at {
                self.tray_check_at = None;
                self.tray_check_attempts = self.tray_check_attempts.saturating_add(1);
                match self.tray.as_ref().map(|tray| tray.rect()) {
                    Some(Some(_)) => {
                        self.tray_health = window::TrayAvailability::Ready;
                        eprintln!("[tray] 托盘图标已注册到通知区域");
                    }
                    Some(None) => match window::tray_check(false, self.tray_check_attempts) {
                        window::TrayCheck::Retry => {
                            // P2-5：Explorer 注册可能晚于 500ms，先重试再定案。
                            self.tray_check_at = Some(now + window::TRAY_RECHECK_INTERVAL);
                            eprintln!(
                                "[tray] 自检第 {}/{} 次未发现图标，{}ms 后重试",
                                self.tray_check_attempts,
                                window::TRAY_CHECK_ATTEMPTS,
                                window::TRAY_RECHECK_INTERVAL.as_millis()
                            );
                        }
                        _ => {
                            // 从仓库工作目录（Low IL）启动时 tray-icon 的 NIM_ADD 被
                            // UIPI 挡掉：托盘实际不可见，关闭必须退出，否则窗口找不回来。
                            self.tray_health = window::TrayAvailability::Unavailable;
                            eprintln!(
                                "[tray] 警告：托盘图标未出现在通知区域（重试 {} 次后；进程完整性级别低于 Explorer 或系统策略禁止）；关闭窗口将直接退出（与上游无托盘时一致）",
                                window::TRAY_CHECK_ATTEMPTS - 1
                            );
                        }
                    },
                    None => {}
                }
            } else {
                ctx.request_repaint_after(at - now);
            }
        }
        self.drain_tray(ctx);
        // 原生关闭（窗口 X / Alt+F4）：托盘可用 → 隐藏；不可用 → 保存后退出。
        // Esc 与顶栏关闭键在 `ui` 里走同一 `request_close` 策略。
        if ctx.input(|input| input.viewport().close_requested()) && !self.quitting {
            self.settle_tray_health();
            match window::close_action(self.tray_health) {
                window::CloseAction::HideToTray => self.hide_to_tray(ctx),
                // 不发送 Close：eframe 已经收到关窗事件，本帧不 CancelClose 即关闭。
                window::CloseAction::Exit => self.prepare_exit(),
            }
        }
    }

    /// egui 0.37：App 收到根 Ui；面板对同一根 Ui 依次 show。
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // eframe 每帧可能用 PNG 的 Lanczos3 缩略图重设窗口图标；这里保持在
        // Windows 从内嵌 .ico 取帧的版本（与 Electron 逐像素一致）。
        if let Some(icon) = &self.exact_window_icon {
            icon.ensure();
        }
        let ctx = ui.ctx().clone();
        let screenshot_mode = self.screenshot.is_some();
        mem_profile::tick("ui");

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
                self.request_close(&ctx);
            }
            if ctx.input(|input| input.key_pressed(egui::Key::F1)) {
                self.dev_panel_open = !self.dev_panel_open;
            }
        }

        let current = self.current_screen;
        // 壁纸库/衣橱：取回文件选择器结果，并按需从 Store 重新同步交互状态。
        if !screenshot_mode {
            self.poll_import_pick(&ctx);
            if self.live_dirty {
                self.sync_live_state(&ctx);
            }
        }
        // 任务中心：按节拍入队刷新（进入屏幕强制一次；有进行中任务时 1 s 轮询）。
        // 读取在 worker 线程，UI 线程只做一次 mpsc send。
        if !screenshot_mode && current.id == too_desktop_egui::task_center_live::SCREEN_ID {
            self.tick_task_center(&ctx);
        }
        // 演出编辑器：进入屏幕时入队一次刷新；播放预览推进是纯 UI 状态机。
        if !screenshot_mode && current.id == SHOW_EDITOR_SCREEN_ID {
            self.tick_show_editor(&ctx);
            if self.show_editor_live.advance(std::time::Instant::now()) {
                ctx.request_repaint();
            }
        }
        // 创作画布：进入屏幕时入队一次工程读取；有进行中任务时按 1 s 轮询。
        if !screenshot_mode && current.id == CREATION_CANVAS_SCREEN_ID {
            self.tick_creation_canvas(&ctx);
        }
        // 懒加载期间组件可用性可能在运行中变化（安装/移除完整版）：只读路径探测，
        // 仅在变化时同步一次（不能每帧 sync，否则会清掉输入态/局部错误）。
        if self.agent.is_none() && self.agent_pending {
            let available = SidecarPaths::discover().available();
            if available != self.agent_boot_available {
                self.agent_boot_available = available;
                self.chat_live.sync_agent(
                    &AgentState::new(self.agent_boot_permission, false),
                    available,
                    false,
                    if available { MSG_READY } else { MSG_NOT_READY },
                );
            }
        }
        // P8：助手事件泵 + 聊天屏状态同步（每帧；不 spawn、不碰磁盘）。
        if let Some(agent) = &mut self.agent {
            if agent.pump() {
                ctx.request_repaint();
            }
            self.chat_live.sync(&agent.status(), agent.state());
        }
        // 光标闪烁相位（聚焦/流式/确认时每帧重绘，见末尾 request_repaint_after）。
        let caret_on = ctx.input(|input| ((input.time * 2.0).floor() as i64) % 2 == 0);
        let chat_snapshot = if !screenshot_mode && current.id == "chat" && self.chat_live.engaged()
        {
            Some(self.chat_live.snapshot(caret_on))
        } else {
            None
        };
        // 两屏的交互层：只有 engaged 时才走「静态底图 + 动态层」，空闲态仍走纯静态屏。
        let wallpaper_snapshot = if !screenshot_mode
            && current.id == "wallpaper-library"
            && self.wallpaper_live.engaged()
        {
            Some(self.wallpaper_live.snapshot())
        } else {
            None
        };
        let wardrobe_snapshot =
            if !screenshot_mode && current.id == "wardrobe" && self.wardrobe_live.engaged() {
                Some(self.wardrobe_live.snapshot())
            } else {
                None
            };
        // 任务中心：有真实任务/非默认筛选/提示时才走「静态底图 + 动态层」；
        // 空闲态（无任务、默认「最近」、无提示）仍走纯静态屏 → 像素基线不变。
        let task_snapshot = if !screenshot_mode
            && current.id == too_desktop_egui::task_center_live::SCREEN_ID
            && self.task_live.engaged()
        {
            Some(self.task_live.snapshot())
        } else {
            None
        };
        // 演出编辑器：读到真实草稿（或空态/提示）后才走「静态底图 + 动态层」；
        // 首帧未读到时仍走纯静态屏 → 像素基线不变。
        let editor_snapshot = if !screenshot_mode
            && current.id == SHOW_EDITOR_SCREEN_ID
            && self.show_editor_live.engaged()
        {
            Some(self.show_editor_live.snapshot())
        } else {
            None
        };
        // 创作画布：读到真实工程（或有提示/编辑态）后才走「静态底图 + 动态层」；
        // 首帧未读到时仍走纯静态屏 → 像素基线不变。
        let canvas_snapshot = if !screenshot_mode
            && current.id == CREATION_CANVAS_SCREEN_ID
            && self.creation_canvas_live.engaged()
        {
            Some(self.creation_canvas_live.snapshot())
        } else {
            None
        };
        let mut shell_hit = None;
        let mut settings_target: Option<&'static str> = None;
        let mut chat_action: Option<ChatAction> = None;
        let mut wallpaper_action: Option<WallpaperAction> = None;
        let mut wardrobe_action: Option<WardrobeAction> = None;
        let mut task_action: Option<TaskAction> = None;
        let mut editor_action: Option<ShowEditorAction> = None;
        let mut canvas_action: Option<CanvasAction> = None;
        {
            let theme = &self.theme;
            egui::CentralPanel::default().show(ui, |ui| {
                if !screenshot_mode {
                    // `CentralPanel` 默认有 8pt 内边距；顶栏 y=0..44 与关闭键 x 到 1600
                    // 的命中区会被裁掉。这里只把**交互模式**的 egui 裁剪扩到整窗——
                    // 不新增任何绘制，截图模式不受影响。
                    ui.set_clip_rect(ctx.content_rect());
                }
                // 空闲态：静态屏（与 12 屏像素基线逐像素相同）。
                // 有输入/对话/确认时：同一个静态底图 + 动态层（`chat_live::draw`）。
                if let Some(snapshot) = chat_snapshot.clone() {
                    self.skia
                        .paint_with(ui, move |p| too_desktop_egui::chat_live::draw(p, &snapshot));
                } else if let Some(snapshot) = wallpaper_snapshot.clone() {
                    self.skia.paint_with(ui, move |p| {
                        too_desktop_egui::wallpaper_live::draw(p, &snapshot)
                    });
                } else if let Some(snapshot) = wardrobe_snapshot.clone() {
                    self.skia.paint_with(ui, move |p| {
                        too_desktop_egui::wardrobe_live::draw(p, &snapshot)
                    });
                } else if let Some(snapshot) = task_snapshot.clone() {
                    self.skia.paint_with(ui, move |p| {
                        too_desktop_egui::task_center_live::draw(p, &snapshot)
                    });
                } else if let Some(snapshot) = editor_snapshot.clone() {
                    self.skia.paint_with(ui, move |p| {
                        too_desktop_egui::show_editor_live::draw(p, &snapshot)
                    });
                } else if let Some(snapshot) = canvas_snapshot.clone() {
                    self.skia.paint_with(ui, move |p| {
                        too_desktop_egui::creation_canvas_live::draw(p, &snapshot)
                    });
                } else {
                    // 屏幕绘制与改动前完全一致：导航只在绘制之后注册不可见命中区。
                    screens::render_screen(ui, theme, current, &self.skia);
                }
                if !screenshot_mode {
                    // 侧栏切屏 + 标题栏三键（命中表见 `shell_nav`）。
                    shell_hit = shell_nav::interact(ui, current.id);
                    // 「设置 → 模型」的三个真实按钮（打开模型文件夹 / 重新检测 / 开始下载）。
                    // 只做不可见命中区，不参与绘制。
                    too_desktop_egui::settings_models::interact(ui, current.id);
                    // 「设置 → 运行方式」的语音与设备面板（点导航第二项展开；
                    // 模型缺失时点「去设置 → 模型」跳转）。空闲态没有任何绘制变化。
                    if let Some(target) =
                        too_desktop_egui::runtime_settings::interact(ui, current.id)
                    {
                        settings_target = Some(target);
                    }
                    // 聊天屏输入框/发送/权限/确认（P8；只注册命中区，绘制由 Skia 完成）。
                    chat_action = self.chat_live.interact(ui, current.id);
                    // 壁纸库：卡片「设为桌面」/ 停止 / 导入（只注册命中区）。
                    wallpaper_action = too_desktop_egui::wallpaper_live::interact(
                        &self.wallpaper_live,
                        ui,
                        current.id,
                    );
                    // 衣橱：装扮格 / 设为桌面 / 本套内容 / 添加视频（只注册命中区）。
                    wardrobe_action = too_desktop_egui::wardrobe_live::interact(
                        &self.wardrobe_live,
                        ui,
                        current.id,
                    );
                    // 任务中心：关闭 / 筛选 / 取消 / 重试 / 查看结果 / 回到画布（只注册命中区）。
                    task_action = too_desktop_egui::task_center_live::interact(
                        &self.task_live,
                        ui,
                        current.id,
                    );
                    // 演出编辑器：最近编辑/加号/视频/保存/时间线（只注册命中区）。
                    editor_action = too_desktop_egui::show_editor_live::interact(
                        &self.show_editor_live,
                        ui,
                        current.id,
                    );
                    // 创作画布：节点/连线/合成器/侧栏工程列表（只注册命中区）。
                    canvas_action = self.creation_canvas_live.interact(ui, current.id);
                }
            });
        }

        // 悬浮球窗口的帧请求：在**本帧**追加一个 Skia PaintCallback，复用主窗口同一个
        // Ganesh 上下文离屏渲染（不新建 WGL/GL 上下文）。只在有请求时挂载。
        if let Some(bridge) = &self.floatball_bridge {
            if bridge.has_pending() {
                self.skia.paint_orb_requests(ui, bridge.clone());
            }
        }

        if let Some(action) = chat_action {
            match action {
                ChatAction::Send(text) => {
                    // 懒加载：第一次发送才打开助手运行时（第二个 Store/characters 目录）。
                    let result = self
                        .ensure_agent()
                        .map(|agent| agent.service_mut().send(&text));
                    match result {
                        Some(Ok(())) => self.chat_live.accept_sent(),
                        Some(Err(error)) => {
                            // 忙/等待确认时保留草稿；其它失败（组件缺失）已进聊天记录。
                            if error == MSG_BUSY || error.contains("确认") {
                                self.chat_live.set_local_error(error);
                            } else {
                                self.chat_live.accept_sent();
                                self.chat_live.set_local_error(error);
                            }
                        }
                        None => {
                            self.chat_live.accept_sent();
                            self.chat_live.set_local_error(MSG_NOT_READY);
                        }
                    }
                }
                ChatAction::Cancel => {
                    if let Some(agent) = self.ensure_agent() {
                        agent.cancel();
                    }
                }
                ChatAction::Confirm(allow) => {
                    if let Some(agent) = self.ensure_agent() {
                        agent.answer_confirm(allow);
                    }
                }
                ChatAction::SetPermission(permission) => {
                    let result = self
                        .ensure_agent()
                        .map(|agent| agent.set_permission(permission));
                    if let Some(Err(error)) = result {
                        self.chat_live.set_local_error(error);
                    }
                }
            }
            ctx.request_repaint();
        }
        if let Some(action) = wallpaper_action {
            self.handle_wallpaper_action(&ctx, action);
        }
        if let Some(action) = wardrobe_action {
            self.handle_wardrobe_action(&ctx, action);
        }
        if let Some(action) = task_action {
            self.handle_task_action(&ctx, action);
        }
        // 演出编辑器：键盘优先（Ctrl+S/空格/Delete/方向键），再执行本帧命中动作。
        if let Some(action) = self.handle_show_editor_keys(&ctx) {
            self.handle_show_editor_action(&ctx, action);
        }
        if let Some(action) = editor_action {
            self.handle_show_editor_action(&ctx, action);
        }
        if let Some(action) = canvas_action {
            self.handle_canvas_action(&ctx, action);
        }
        if !screenshot_mode
            && current.id == SHOW_EDITOR_SCREEN_ID
            && self.show_editor_live.playing()
        {
            ctx.request_repaint_after(EDITOR_PLAYBACK_INTERVAL);
        }
        let busy = self.agent.as_ref().is_some_and(|agent| agent.state().busy);
        if busy {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if self.chat_live.needs_animation() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        if let Some(target) = settings_target {
            if let Some(def) = screens::find_screen(target) {
                if def.id != self.current_screen.id {
                    self.current_screen = def;
                    self.status = format!("设置 → 模型（语音模型下载入口）");
                    ctx.request_repaint();
                }
            }
        }
        if let Some(hit) = shell_hit {
            self.apply_shell_hit(&ctx, hit);
        }
        if !screenshot_mode {
            self.show_dev_panel(&ctx);
            self.show_floatball_settings(&ctx);
        }

        if screenshot_mode {
            // 截图模式下持续请求重绘，直到采集完成。
            ctx.request_repaint();
            self.try_screenshot();
        }
    }

    /// eframe 在 GL 上下文销毁**之前**调用：先给媒体 worker 发 `Shutdown`（有界 2 s），
    /// 再保存窗口状态 → 移除托盘图标，最后显式销毁 Skia 会话。
    ///
    /// 正常退出时 `save_required_state` 已执行过（幂等）；这里兜底「直接走
    /// `run_native` 返回路径 / 系统关机」等未经过关闭策略的退出。
    ///
    /// Ganesh 释放纹理要调用 GL，`DirectContext` 必须先于 WGL 上下文析构，
    /// 否则进程会在退出时挂死（见 `docs/skia-canvas-report.md` §1.2 要点 5）。
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // P1：先给媒体 worker 发 Shutdown 并有界 join（2 s）。worker 内停止 Lively；
        // Lively 停止失败时仍清理 Store 的 activeMode（P2，见媒体后端 shutdown）。
        self.shutdown_media_worker();
        // 任务中心 worker：同样有界 2 s（在 worker 内关闭生成域连接）。
        self.shutdown_task_worker();
        // 演出编辑器 worker：有界 2 s（在 worker 内释放编辑域 Store 连接）。
        self.shutdown_show_editor_worker();
        // 创作画布 worker：有界 2 s（在 worker 内释放生成域连接）。
        self.shutdown_canvas_worker();
        // 模型桥异步化：先停后台模型 worker（有界 2 s），不影响下面既有的
        // 「窗口保存 → 下载 shutdown → 托盘 → pid」顺序。
        self.shutdown_model_worker();
        self.save_required_state();
        self.tray = None;
        too_desktop_egui::runtime_settings::shutdown_voice();
        // P8：先优雅关闭助手侧车（DisconnectNamedPipe → 最多 3 s → Job 终止）。
        if let Some(agent) = &mut self.agent {
            agent.close();
        }
        self.skia.shutdown();
    }
}

fn main() -> eframe::Result<()> {
    mem_profile::log("main start");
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

    // 托盘图标一致性（只做 PNG/ICO 解码与 pxdiff，不建窗口、不建托盘）。
    if let Some(out) = &cli.tray_icon_parity {
        match tray::icon_parity::write_report(out) {
            Ok(()) => {
                println!("tray-icon-parity: 数值报告已写入 {}", out.display());
                return Ok(());
            }
            Err(error) => {
                eprintln!("tray-icon-parity 失败: {error}");
                std::process::exit(3);
            }
        }
    }

    // 悬浮球独立窗口的离屏像素验收（不建窗口、不建托盘、不进入 eframe）。
    if let Some(out) = &cli.floatball_shot {
        match too_desktop_egui::floating_ball_window::shot(out) {
            Ok(report) => {
                if report.within_budget {
                    return Ok(());
                }
                eprintln!(
                    "floatball-shot FAIL: 合成帧与 --skia-screen floating-ball 球区域差异 {} px\
                     （预算 {} px，最大通道差 {}）→ 热力图 {}",
                    report.diff_pixels,
                    too_desktop_egui::floating_ball_window::SHOT_AA_BUDGET_PIXELS,
                    report.max_channel_delta,
                    report.diff_png.display()
                );
                std::process::exit(1);
            }
            Err(error) => {
                eprintln!("floatball-shot 失败: {error}");
                std::process::exit(3);
            }
        }
    }

    // 单实例：只有交互模式需要；一次性/验收模式（--screenshot / --skia-* /
    // --media-* / --overlay-demo / --events-demo / --list-screens …）豁免，允许并发。
    // guard 必须活到进程退出（Drop 关互斥体 + 删 instance.pid + 关激活事件），
    // 因此随 ShellApp 一起持有。
    let single_instance = if window::should_enforce_single_instance(&args) {
        match window::acquire_single_instance() {
            window::AcquireOutcome::Primary(guard) => Some(guard),
            window::AcquireOutcome::AlreadyRunning {
                window: hwnd,
                pid,
                event_signaled,
                note,
            } => {
                match (hwnd, pid) {
                    (Some(hwnd), Some(pid)) => eprintln!(
                        "[single-instance] {note}：PID {pid} hwnd=0x{hwnd:x} 事件信号={event_signaled}；第二个实例退出（退出码 0）"
                    ),
                    _ => eprintln!(
                        "[single-instance] {note}（事件信号={event_signaled}）；第二个实例退出（退出码 0，未按标题查找其它程序）"
                    ),
                }
                return Ok(());
            }
            window::AcquireOutcome::Unavailable(error) => {
                eprintln!("[single-instance] 单实例互斥体不可用，本次不限制多开: {error}");
                None
            }
        }
    } else {
        eprintln!("[single-instance] 一次性/验收模式：跳过单实例锁");
        None
    };

    // P4b：透明覆盖层演示（winit 第二窗口，不进入 eframe 主循环）。
    if let Some(path) = &cli.overlay_demo {
        let mut options = overlay_demo::OverlayDemoOptions::new(path.clone());
        options.monitor = cli.overlay_screen;
        options.rect = match cli.overlay_rect.as_deref() {
            Some(text) => match overlay_demo::parse_rect(text) {
                Ok(rect) => Some(rect),
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(2);
                }
            },
            None => None,
        };
        options.width = cli.overlay_width;
        options.margin = cli.overlay_margin.unwrap_or(24);
        options.anchor = match cli.overlay_anchor.as_deref() {
            Some(text) => match overlay_demo::parse_anchor(text) {
                Ok(anchor) => anchor,
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(2);
                }
            },
            None => too_desktop_egui::overlay::Anchor::TopRight,
        };
        options.click_through = cli.overlay_click_through.unwrap_or(true);
        options.fit = match cli.overlay_fit.as_deref() {
            Some(text) => match overlay_demo::parse_fit(text) {
                Ok(fit) => fit,
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(2);
                }
            },
            None => too_desktop_egui::overlay::Fit::Contain,
        };
        options.exit_secs = cli.overlay_exit_secs;
        options.shot = cli.overlay_shot.clone();
        options.baseline_shot = cli.overlay_baseline_shot.clone();
        match overlay_demo::run(options) {
            Ok(()) => return Ok(()),
            Err(error) => {
                eprintln!("overlay-demo 失败: {error}");
                std::process::exit(3);
            }
        }
    }

    // P4b：从 Store revisions 读一场已发布演出并跑完整时间线。
    if cli.events_demo {
        let mut options = events_demo::EventsDemoOptions::default();
        if let Some(dir) = &cli.events_demo_data_dir {
            options.data_dir = dir.clone();
        }
        options.revision_id = cli.event_revision.clone();
        options.exit_secs = cli.events_demo_exit_secs;
        options.screenshot = cli.events_demo_shot.clone();
        options.click_through = cli.overlay_click_through.unwrap_or(true);
        options.control_desktop = cli.events_demo_control_desktop;
        options.monitor = cli.overlay_screen;
        match events_demo::run(options) {
            Ok(()) => return Ok(()),
            Err(error) => {
                eprintln!("events-demo 失败: {error}");
                std::process::exit(3);
            }
        }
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
                // 已接受的「视觉零基线」：Skia m152（原版 Chromium）与 m153（可用预编译）
                // 的解析 AA 固定残差，详见 `docs/pixel-baseline.md`。
                // 与该基线一致视为通过；超出说明渲染发生回归，退出码 1。
                const ACCEPTED_CARD_DIFF: u64 = 912;
                if report.total_diff <= ACCEPTED_CARD_DIFF {
                    println!(
                        "skia-card OK（基线内）: 差异 {} ≤ 已接受基线 {}（容差 0）→ 热力图 {}",
                        report.total_diff,
                        ACCEPTED_CARD_DIFF,
                        report.diff_png.display()
                    );
                    return Ok(());
                }
                eprintln!(
                    "skia-card FAIL: 差异 {} 超过已接受基线 {}（容差 0）→ 热力图 {}",
                    report.total_diff,
                    ACCEPTED_CARD_DIFF,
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
        if cli.screen_live {
            // 有内容态整屏（创作画布真实工程 + 交互层），并输出与静态屏的差异。
            if screen.id != CREATION_CANVAS_SCREEN_ID {
                eprintln!("--screen-live 只支持 --screen creation-canvas");
                std::process::exit(2);
            }
            // 独立 CLI 进程：不是 UI 线程，允许在这里同步打开 Store/生成域读一次数据。
            let data_root = too_desktop_egui::logic::models::data_dir();
            match too_desktop_egui::creation_canvas_live::evidence(out, &data_root) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    eprintln!("skia-screen --screen-live 失败: {error}");
                    std::process::exit(3);
                }
            }
        }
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

    // 窗口生命周期（仅交互模式；--screenshot 是一次性采集，不读写窗口状态）。
    let interactive = cli.screenshot.is_none();
    let screen_layout = if interactive {
        window::current_screens()
    } else {
        window::ScreenLayout::default()
    };
    let store = if interactive {
        match Store::open(too_desktop_egui::logic::models::data_dir()) {
            Ok(store) => Some(store),
            Err(error) => {
                eprintln!("[window] Store 打开失败，窗口状态不持久化: {error}");
                None
            }
        }
    } else {
        None
    };
    let restore_plan = match &store {
        Some(store) => match window::load_bounds(store) {
            Ok(saved) => {
                window::resolve_restore(saved, &screen_layout, window::DEFAULT_WINDOW_SIZE)
            }
            Err(error) => {
                eprintln!("[window] 读取窗口状态失败（按无状态启动）: {error}");
                None
            }
        },
        None => None,
    };
    if let Some(plan) = restore_plan {
        match plan {
            window::RestorePlan::Restore(bounds) => {
                eprintln!("[window] 恢复上次窗口外框: {}", bounds.summary());
            }
            window::RestorePlan::CenterOnPrimary { bounds, reason } => {
                eprintln!(
                    "[window] {}，回退主屏居中: {}",
                    reason.as_str(),
                    bounds.summary()
                );
            }
        }
    }
    if interactive {
        eprintln!(
            "[window] 显示器工作区 {} 块；窗口状态 {}",
            screen_layout.monitors.len(),
            if store.is_some() {
                "落盘 Store"
            } else {
                "不落盘（Store 不可用）"
            }
        );
    }

    // 悬浮球设置（Store `interactionWidget.enabled/position`）：
    // - `--floatball-show` 只强制显示，不覆盖用户设置；
    // - Store 不可用时按默认 enabled=true、位置默认右下角，功能降级但不崩溃。
    let (floatball_enabled, floatball_position) = match (&store, interactive) {
        (Some(store), true) => match store.desktop_state() {
            Ok(state) => (
                state.interaction_widget.enabled,
                state.interaction_widget.position,
            ),
            Err(error) => {
                eprintln!("[floatball] 读取 interactionWidget 失败（按默认开启）: {error}");
                (true, None)
            }
        },
        _ => (true, None),
    };
    let floatball_force_show = cli.floatball_show && interactive;
    let floatball_exit_at = cli
        .floatball_exit_secs
        .map(|seconds| std::time::Instant::now() + Duration::from_secs_f64(seconds));
    if floatball_force_show {
        eprintln!("[floatball] --floatball-show：本次强制显示独立悬浮球窗口（冒烟）");
    }
    if interactive {
        eprintln!(
            "[floatball] 设置 enabled={floatball_enabled} position={} 强制={floatball_force_show}",
            floatball_position
                .as_ref()
                .map(|position| format!(
                    "{} ({:.4},{:.4})",
                    position.display_id, position.x, position.y
                ))
                .unwrap_or_else(|| "默认右下角".into())
        );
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
            mem_profile::log("eframe CreationContext");
            // 只应用视觉令牌，不加载主题字体：十个目标屏幕都由 Skia 绘制，egui 侧
            // 只有 F1 开发面板显示中文；字体在面板首次打开时再加载（`ensure_theme_fonts`）。
            theme_tokens.apply_visuals(&cc.egui_ctx);
            // 媒体 worker 产生结果时唤醒窗口（隐藏/最小化时 `logic` 仍能处理 tick）。
            let media_wake = cc.egui_ctx.clone();
            let task_wake = cc.egui_ctx.clone();
            // 演出编辑器 worker 产生结果时唤醒窗口（打开文件对话框期间也要能重绘）。
            let show_editor_wake = cc.egui_ctx.clone();
            // 创作画布 worker 产生结果时唤醒窗口（保存/提交/读取都在 worker 线程）。
            let creation_canvas_wake = cc.egui_ctx.clone();
            let theme_name = theme_tokens.name.clone();
            mem_profile::log("theme applied (visuals only; fonts deferred)");
            let mut status = format!("主题「{theme_name}」已应用；字体按需加载");
            if screenshot.is_none() {
                status.push_str(" · F1 开发面板 · Esc 关闭窗口（托盘可用时隐藏到托盘）");
                eprintln!(
                    "[shell] 交互模式：侧栏切屏已启用；Esc/Alt+F4/顶栏关闭键在托盘可用时隐藏到托盘，F1 打开/收起开发面板。"
                );
            }
            // 窗口/任务栏最终图标：Windows 从 exe 内嵌 TooDesktop.ico 按系统尺寸取帧，
            // 与 Electron 的 icon 加载路径一致；失败时保留 with_icon 的 PNG 图标。
            let exact_window_icon = icon::exact_window_icon_from(&cc);
            // P1-1：命名激活事件监听线程（首个实例）。触发后 request_repaint，
            // `logic()` 下一帧恢复并置前窗口；事件是「按 PID 直接激活」的备选通道。
            if let Some(activation) = single_instance
                .as_ref()
                .and_then(|guard| guard.activation())
            {
                let wake_ctx = cc.egui_ctx.clone();
                window::spawn_activation_watcher(activation, move || wake_ctx.request_repaint());
            } else {
                eprintln!("[single-instance] 无命名激活事件（二次启动仍按 PID 直接激活）");
            }
            mem_profile::log("ShellApp constructed");
            // P8：助手运行时**懒加载**（2026-11-29 空闲内存专项）：
            // - 启动只做只读探测（侧车路径 + characters.v2.json 的 active permission），
            //   不打开第二个 Store、不创建 characters/ 目录；
            // - 首次发送/确认/改权限时 `ensure_agent()` 才 `AgentRuntime::open`；
            // - `TOO_AGENT_EAGER=1` 恢复旧行为（启动即 open），用于 A/B 测量与回滚。
            let mut chat_live = ChatLive::new();
            let mut agent = None;
            let mut agent_pending = false;
            let mut agent_boot_available = false;
            let mut agent_boot_permission = CharacterPermission::Chat;
            if screenshot.is_none() && !mem_profile::flag("TOO_AGENT_DISABLE") {
                if mem_profile::flag("TOO_AGENT_EAGER") {
                    mem_profile::log("AgentRuntime::open begin (eager)");
                    match AgentRuntime::open(
                        too_desktop_egui::logic::models::data_dir(),
                        model_bridge::shared().clone(),
                        Arc::new(NoopSidecarObserver),
                    ) {
                        Ok(runtime) => {
                            mem_profile::log("AgentRuntime::open done (eager)");
                            chat_live.sync(&runtime.status(), runtime.state());
                            agent = Some(runtime);
                        }
                        Err(error) => eprintln!(
                            "[agent] 助手运行时初始化失败（聊天降级）：{}",
                            error.message
                        ),
                    }
                } else {
                    let (available, permission) = probe_agent_boot();
                    agent_boot_available = available;
                    agent_boot_permission = permission;
                    agent_pending = true;
                    chat_live.sync_agent(
                        &AgentState::new(permission, false),
                        available,
                        false,
                        if available { MSG_READY } else { MSG_NOT_READY },
                    );
                    mem_profile::log(&format!(
                        "agent lazy boot (read-only probe; available={available}, permission={permission:?})"
                    ));
                }
            } else if mem_profile::flag("TOO_AGENT_DISABLE") {
                mem_profile::log("agent disabled by TOO_AGENT_DISABLE");
            }
            Ok(Box::new(ShellApp {
                theme: theme_tokens,
                current_screen: current,
                screenshot: screenshot.clone(),
                frame_count: 0,
                captured: false,
                status,
                // 交互/截图都覆盖整窗：屏幕绘制用绝对 CSS 坐标（0,0 在客户区左上角）。
                skia: too_desktop_egui::skia_painter::live::SkiaHost::full_window(),
                ref_geometry_locked: false,
                exact_window_icon,
                dev_panel_open: false,
                theme_base_dir: base_dir,
                theme_fonts_loaded: false,
                tray: None,
                tray_pending: screenshot.is_none(),
                tray_check_at: None,
                tray_check_attempts: 0,
                // 托盘尚未创建前视为不可用：此刻关窗直接退出，避免藏进不存在的托盘。
                tray_health: window::TrayAvailability::Missing,
                single_instance,
                store,
                restore_plan,
                restore_applied: false,
                bounds_tracker: window::BoundsTracker::default(),
                quitting: false,
                exit_state_saved: false,
                floatball_enabled,
                floatball_force_show,
                floatball_position,
                floatball_host: None,
                floatball_bridge: None,
                floatball_geometry: None,
                floatball_status: if floatball_enabled || floatball_force_show {
                    floating_ball_window::FloatBallStatus::Starting
                } else {
                    floating_ball_window::FloatBallStatus::Disabled
                },
                floatball_started: false,
                floatball_settings_open: false,
                floatball_exit_at,
                agent,
                agent_pending,
                agent_boot_available,
                agent_boot_permission,
                chat_live,
                media: MediaWorker::new(move || media_wake.request_repaint()),
                wallpaper_live: WallpaperLive::new(),
                wardrobe_live: WardrobeLive::new(),
                task_live: TaskCenterLive::new(),
                task_worker: TaskWorker::new(move || task_wake.request_repaint()),
                task_refresh: false,
                show_editor_live: ShowEditorLive::new(),
                show_editor_worker: EditorWorker::new(move || show_editor_wake.request_repaint()),
                show_editor_refresh: false,
                creation_canvas_live: CanvasLive::new(),
                creation_canvas_worker: CanvasWorker::new(move || {
                    creation_canvas_wake.request_repaint()
                }),
                creation_canvas_refresh: false,
                live_dirty: true,
                import_pick: None,
                import_target: None,
                wallpaper_op_seq: None,
                wardrobe_op_seq: None,
                media_needs_tick: false,
                media_tick_gate: TickGate::new(TICK_INTERVAL),
            }))
        }),
    )
}
