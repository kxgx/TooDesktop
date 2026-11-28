//! 真实独立「桌面悬浮球」窗口（不是像素屏）。
//!
//! 上游规范来源：
//! - `apps/desktop/main/index.ts:578` 的窗口创建参数：
//!   `width:56,height:56,focusable:false,frame:false,thickFrame:false,
//!   transparent:true,resizable:false,skipTaskbar:true,hasShadow:false,show:false`；
//! - `packages/core/interaction-geometry.ts` 的位置模型：右下角 24px 默认位、
//!   拖动后按 `(ball.workArea.x / (workArea.width-56), ...)` 归一化保存、越界夹取；
//! - `apps/desktop/main/interaction-launcher.ts` 的可见性/拖动/点击语义。
//!
//! 本模块只负责「球窗口」本身：
//! - 尺寸：上游球本体 56×56 CSS（`surfaceWindow` 的 create 参数；面板是第二个窗口，
//!   本移植没有接入面板窗口，所以不保留 400×548 的透明并集画布）；
//! - 内容：用 `crate::floating_ball` 同一套 Skia 画法只画球（透明底），
//!   `--floatball-shot` 与 `--skia-screen floating-ball` 的球区域做同尺寸裁剪对比；
//! - 窗口：Win32 分层窗口（`UpdateLayeredWindow`，逐像素 alpha）+ 圆形窗口区域，
//!   无边框 / 置顶 / 任务栏不显示 / `WS_EX_NOACTIVATE` 不抢焦点；
//! - 行为：拖动（位置记忆、越界夹取、跨显示器按光标所在屏）、点击打开/唤回主窗口、
//!   右键菜单（显示/隐藏悬浮球、打开主窗口、退出）；关闭主窗口到托盘时保留（上游
//!   launcher 与主窗口相互独立）；退出时保存位置；
//! - 降级：窗口/分层/渲染任一步失败 → 不创建悬浮球，把原因交给主窗口设置面板显示，
//!   不崩溃。
//!
//! 纯逻辑（位置解析、夹取、命中、拖动阈值、可见性决策、菜单项）与 Win32 窗口分离：
//! 默认 `cargo test` 不创建真实窗口。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::logic::store::contracts::InteractionPosition;

pub(crate) mod render;
#[cfg(windows)]
mod win;

/// 球本体边长（CSS 像素；`index.ts:578` 的 `width:56,height:56`）。
pub const BALL_CSS: f64 = 56.0;
/// 默认位置距工作区右下角（`interaction-geometry.ts` 的 24）。
pub const BALL_MARGIN_CSS: f64 = 24.0;
/// 拖动判定阈值（CSS 像素；`interaction-surface.tsx` 的 4）。
pub const DRAG_THRESHOLD_CSS: f64 = 4.0;
/// 窗口标题（与上游 `TooDesktop · 桌面互动` 一致；真实窗口冒烟按它找句柄）。
pub const WINDOW_TITLE: &str = "TooDesktop · 桌面互动";
/// 像素验收/离屏渲染固定 DPI（与 `--skia-screen` 一致：1600×1000 CSS @125%）。
pub const SHOT_DPI: f32 = 1.25;
/// `--floatball-shot` 允许的 AA 残差像素（严格 0 为目标；差额只允许记录，不掩盖）。
pub const SHOT_AA_BUDGET_PIXELS: u64 = 0;

/// 物理像素矩形（虚拟桌面坐标，可为负）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BallRect {
    /// 左边界。
    pub x: i32,
    /// 上边界。
    pub y: i32,
    /// 宽度（物理像素）。
    pub width: i32,
    /// 高度（物理像素）。
    pub height: i32,
}

impl BallRect {
    /// 矩形右边界（不含）。
    pub fn right(&self) -> i32 {
        self.x + self.width
    }

    /// 矩形下边界（不含）。
    pub fn bottom(&self) -> i32 {
        self.y + self.height
    }

    /// 中心点。
    pub fn center(&self) -> (i32, i32) {
        (self.x + self.width / 2, self.y + self.height / 2)
    }
}

/// 显示器工作区（物理像素）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkArea {
    /// 左边界。
    pub x: i32,
    /// 上边界。
    pub y: i32,
    /// 宽度。
    pub width: i32,
    /// 高度。
    pub height: i32,
}

impl WorkArea {
    fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

/// 纯逻辑用的显示器信息（物理像素 + 稳定 id）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayInfo {
    /// 稳定 id：`MONITORINFOEXW.szDevice`（例如 `\\.\DISPLAY1`）。
    pub id: String,
    /// 是否主显示器。
    pub primary: bool,
    /// 工作区。
    pub work_area: WorkArea,
}

/// `overlay::MonitorInfo` → 本模块的纯逻辑显示器。
pub fn display_from_monitor(monitor: &crate::overlay::MonitorInfo) -> DisplayInfo {
    DisplayInfo {
        id: monitor.device.clone(),
        primary: monitor.primary,
        work_area: WorkArea {
            x: monitor.work_area.x,
            y: monitor.work_area.y,
            width: monitor.work_area.width as i32,
            height: monitor.work_area.height as i32,
        },
    }
}

/// 当前 DPI 缩放下的球物理尺寸（56 CSS × scale，四舍五入）。
pub fn ball_size_px(scale: f64) -> i32 {
    ((BALL_CSS * scale).round() as i32).max(1)
}

/// 默认位置：工作区右下角内缩 24 CSS（按当前 DPI 缩放），越界夹取。
pub fn default_ball(work_area: WorkArea, size_px: i32, scale: f64) -> BallRect {
    let margin = (BALL_MARGIN_CSS * scale).round() as i32;
    let x = work_area.x + (work_area.width - size_px).max(0) - margin;
    let y = work_area.y + (work_area.height - size_px).max(0) - margin;
    clamp_ball(
        BallRect {
            x,
            y,
            width: size_px,
            height: size_px,
        },
        work_area,
    )
}

/// 把球夹进工作区（左/上含，右/下不含；与 `clampBall` 同语义）。
pub fn clamp_ball(ball: BallRect, work_area: WorkArea) -> BallRect {
    let max_x = work_area.x + (work_area.width - ball.width).max(0);
    let max_y = work_area.y + (work_area.height - ball.height).max(0);
    BallRect {
        x: ball.x.clamp(work_area.x, max_x),
        y: ball.y.clamp(work_area.y, max_y),
        width: ball.width,
        height: ball.height,
    }
}

/// 上游 `interactionBall` 的等价解析：
/// 1. 保存的 displayId 仍存在 → 用归一化 x/y 还原；
/// 2. 否则（无保存/显示器已消失）→ 主显示器右下角 24 CSS。
pub fn resolve_ball(
    displays: &[DisplayInfo],
    saved: Option<&InteractionPosition>,
    size_px: i32,
    scale: f64,
) -> Option<BallRect> {
    let primary = displays
        .iter()
        .find(|display| display.primary)
        .or_else(|| displays.first())?;
    if let Some(position) = saved {
        if let Some(display) = displays
            .iter()
            .find(|display| display.id == position.display_id)
        {
            let area = display.work_area;
            let travel_x = (area.width - size_px).max(1) as f64;
            let travel_y = (area.height - size_px).max(1) as f64;
            let x = area.x + (position.x.clamp(0.0, 1.0) * travel_x).round() as i32;
            let y = area.y + (position.y.clamp(0.0, 1.0) * travel_y).round() as i32;
            return Some(clamp_ball(
                BallRect {
                    x,
                    y,
                    width: size_px,
                    height: size_px,
                },
                area,
            ));
        }
    }
    Some(default_ball(primary.work_area, size_px, scale))
}

/// 球位置 → 上游归一化坐标（夹取后按 `width-56` 的可用行程归一化）。
pub fn normalize_ball(ball: BallRect, work_area: WorkArea) -> (f64, f64) {
    let ball = clamp_ball(ball, work_area);
    let travel_x = (work_area.width - ball.width).max(1) as f64;
    let travel_y = (work_area.height - ball.height).max(1) as f64;
    (
        ((ball.x - work_area.x) as f64 / travel_x).clamp(0.0, 1.0),
        ((ball.y - work_area.y) as f64 / travel_y).clamp(0.0, 1.0),
    )
}

/// 点是否命中球（圆形；与窗口区域同语义，不含方角）。
pub fn hit_ball(ball: BallRect, x: i32, y: i32) -> bool {
    let radius = ball.width.min(ball.height) as f64 / 2.0;
    let cx = ball.x as f64 + radius;
    let cy = ball.y as f64 + radius;
    let dx = x as f64 + 0.5 - cx;
    let dy = y as f64 + 0.5 - cy;
    dx * dx + dy * dy <= radius * radius
}

/// 拖动阈值（物理像素）：`4 * scale`，至少 1。
pub fn drag_threshold_px(scale: f64) -> i32 {
    ((DRAG_THRESHOLD_CSS * scale).round() as i32).max(1)
}

/// 位移是否已超过拖动阈值（超过才算拖动；未超过仍是点击）。
pub fn drag_moved(dx: i32, dy: i32, scale: f64) -> bool {
    let threshold = drag_threshold_px(scale) as f64;
    ((dx * dx + dy * dy) as f64).sqrt() > threshold
}

/// 圆形输入区域的逐行矩形（上游 `interactionShape` 的 `circleRows` 等价）。
pub fn shape_rows(width: i32, height: i32) -> Vec<(i32, i32, i32)> {
    let width = width.max(1);
    let height = height.max(1);
    let radius = height as f64 / 2.0;
    let center = width as f64 / 2.0;
    (0..height)
        .map(|y| {
            let dy = y as f64 + 0.5 - radius;
            let half = (radius * radius - dy * dy).max(0.0).sqrt();
            let left = (center - half).floor() as i32;
            let right = (center + half).ceil() as i32;
            (left, y, (right - left).max(1))
        })
        .collect()
}

/// 可见性决策（纯逻辑）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisibilityDecision {
    /// 显示（设置开启或 `--floatball-show` 强制）。
    Show,
    /// 设置关闭。
    Disabled,
    /// 环境降级（窗口/分层/渲染失败）。
    Unavailable,
    /// 正在退出。
    Quitting,
}

/// 可见性输入：设置开关、强制显示、环境是否可用、是否退出中。
pub fn visibility_decision(
    enabled: bool,
    force_show: bool,
    available: bool,
    quitting: bool,
) -> VisibilityDecision {
    if quitting {
        VisibilityDecision::Quitting
    } else if !available {
        VisibilityDecision::Unavailable
    } else if enabled || force_show {
        VisibilityDecision::Show
    } else {
        VisibilityDecision::Disabled
    }
}

/// 右键菜单动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextAction {
    /// 显示/隐藏悬浮球（隐藏时同时写 `interactionWidget.enabled=false`）。
    ToggleVisibility,
    /// 打开/唤回主窗口。
    OpenMainWindow,
    /// 退出 TooDesktop。
    Quit,
}

/// 右键菜单项（标签逐字用于 Win32 菜单与单测）。
pub fn context_menu(visible: bool) -> [(ContextAction, &'static str); 3] {
    [
        (
            ContextAction::ToggleVisibility,
            if visible {
                "隐藏悬浮球"
            } else {
                "显示悬浮球"
            },
        ),
        (ContextAction::OpenMainWindow, "打开主窗口"),
        (ContextAction::Quit, "退出"),
    ]
}

/// 悬浮球窗口状态（主窗口设置面板展示用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FloatBallStatus {
    /// 设置关闭，未创建窗口。
    Disabled,
    /// 正在创建。
    Starting,
    /// 运行中。
    Running {
        /// 物理宽。
        width: u32,
        /// 物理高。
        height: u32,
        /// 物理 x。
        x: i32,
        /// 物理 y。
        y: i32,
        /// 显示器稳定 id。
        display: String,
        /// Win32 窗口句柄（十进制）。
        hwnd: isize,
    },
    /// 已由右键菜单隐藏（设置 enabled=false）。
    Hidden,
    /// 环境降级（原因）。
    Unavailable(String),
    /// 线程已停止。
    Stopped,
}

impl FloatBallStatus {
    /// 一行可读状态（设置面板/日志用）。
    pub fn summary(&self) -> String {
        match self {
            Self::Disabled => "已关闭（设置 → 悬浮球）".into(),
            Self::Starting => "正在创建独立窗口…".into(),
            Self::Running {
                width,
                height,
                x,
                y,
                display,
                hwnd,
            } => format!("运行中 · {width}×{height} @ ({x},{y}) · {display} · hwnd=0x{hwnd:x}"),
            Self::Hidden => "已隐藏（设置 enabled=false）".into(),
            Self::Unavailable(reason) => format!("不可用：{reason}（已回退为不创建悬浮球）"),
            Self::Stopped => "已停止".into(),
        }
    }
}

/// 悬浮球线程 → 主窗口的事件。
#[derive(Debug, Clone, PartialEq)]
pub enum FloatBallEvent {
    /// 窗口创建并绘制完成。
    Ready {
        /// HWND。
        hwnd: isize,
        /// 物理宽。
        width: u32,
        /// 物理高。
        height: u32,
        /// 物理 x。
        x: i32,
        /// 物理 y。
        y: i32,
        /// 显示器稳定 id。
        display: String,
    },
    /// 拖动结束后的新归一化位置（应写 Store）。
    Moved {
        /// 归一化位置 + displayId。
        position: InteractionPosition,
        /// 物理 x（日志/状态）。
        x: i32,
        /// 物理 y。
        y: i32,
        /// 显示器稳定 id。
        display: String,
    },
    /// 右键菜单「隐藏悬浮球」：要求把 enabled 写为 false。
    EnabledChanged(bool),
    /// 点击球/菜单「打开主窗口」。
    OpenMainWindow,
    /// 菜单「退出」或线程要求退出应用。
    Quit,
    /// 创建/绘制失败（降级，不崩溃）。
    Unavailable(String),
    /// 线程退出。
    Stopped,
}

/// 启动参数。
#[derive(Debug, Clone)]
pub struct FloatBallOptions {
    /// 上次保存的位置（None = 默认右下角）。
    pub saved: Option<InteractionPosition>,
    /// 设置 enabled。
    pub enabled: bool,
    /// `--floatball-show`：即使 enabled=false 也强制显示（冒烟用）。
    pub force_show: bool,
}

/// 悬浮球帧请求 → 主窗口 Skia 渲染线程的跨线程桥。
///
/// 悬浮球窗口线程**不再**自建 WGL/Ganesh 上下文；它把「按当前 DPI 渲染一帧」的请求
/// 放进队列并 `request_repaint`，主窗口的 `PaintCallback`（eFrame 的 GL 上下文 current）
/// 在**同一个** Ganesh `DirectContext` 上离屏渲染 70×70 帧，再把 BGRA 像素回传。
pub struct OrbBridge {
    requests: Mutex<Vec<OrbRequest>>,
    wake: egui::Context,
}

/// 一条悬浮球帧请求。
pub(crate) struct OrbRequest {
    /// 设备像素边长。
    pub(crate) size: i32,
    /// DPI 缩放（1.25 = 125%）。
    pub(crate) dpi: f32,
    /// 像素回传通道。
    pub(crate) reply: mpsc::Sender<Result<render::OrbFrame, String>>,
}

impl OrbBridge {
    /// 新建（`wake` 用来唤醒主窗口渲染线程）。
    pub fn new(wake: egui::Context) -> Self {
        Self {
            requests: Mutex::new(Vec::new()),
            wake,
        }
    }

    /// 是否有尚未处理的请求（主窗口 `ui` 每帧检查；只读锁）。
    pub fn has_pending(&self) -> bool {
        self.requests
            .lock()
            .map(|pending| !pending.is_empty())
            .unwrap_or(false)
    }

    /// 悬浮球窗口线程调用：排队并等待主窗口渲染线程回传像素。
    ///
    /// 主窗口隐藏/最小化时 eframe 可能不跑 `ui`：2s 超时后返回错误，调用方本帧回退
    /// CPU raster（下一次主窗口可见时自动恢复共享渲染，不永久降级）。
    pub(crate) fn request(&self, scale: f64) -> Result<render::OrbFrame, String> {
        let size = ball_size_px(scale);
        let (reply, response) = mpsc::channel();
        {
            let mut pending = self
                .requests
                .lock()
                .map_err(|_| "悬浮球帧请求队列损坏".to_string())?;
            pending.push(OrbRequest {
                size,
                dpi: scale as f32,
                reply,
            });
        }
        self.wake.request_repaint();
        match response.recv_timeout(Duration::from_secs(2)) {
            Ok(result) => result,
            Err(_) => {
                // 主窗口隐藏/最小化不跑 ui：清掉超时请求，避免下次可见时补渲染一堆陈旧帧。
                if let Ok(mut pending) = self.requests.lock() {
                    pending.clear();
                }
                Err("主窗口渲染线程 2s 内未响应悬浮球帧请求".to_string())
            }
        }
    }

    /// 主窗口渲染线程取走全部待处理请求。
    pub(crate) fn take(&self) -> Vec<OrbRequest> {
        self.requests
            .lock()
            .map(|mut pending| std::mem::take(&mut *pending))
            .unwrap_or_default()
    }
}

/// 主机命令码（经 `PostMessageW(WM_APP_HOST, code)` 投递）。
pub(crate) const CMD_SHOW: u32 = 1;
/// 隐藏窗口。
pub(crate) const CMD_HIDE: u32 = 2;
/// 销毁窗口并退出线程。
pub(crate) const CMD_STOP: u32 = 3;
/// DPI/显示器变化后重绘。
pub(crate) const CMD_REFRESH: u32 = 4;

/// 悬浮球窗口线程句柄（主窗口持有；Drop 时停止线程）。
pub struct FloatBallHost {
    events: Receiver<FloatBallEvent>,
    hwnd: Arc<AtomicIsize>,
    pending: Arc<Mutex<Vec<u32>>>,
    latest: Arc<Mutex<Option<InteractionPosition>>>,
    exit_rx: Receiver<()>,
    join: Option<JoinHandle<()>>,
    bridge: Arc<OrbBridge>,
}

impl FloatBallHost {
    /// 启动独立窗口线程。窗口创建是异步的：成功与否通过
    /// [`FloatBallEvent::Ready`] / [`FloatBallEvent::Unavailable`] 通知。
    pub fn start(options: FloatBallOptions, wake: egui::Context) -> Result<Self, String> {
        #[cfg(not(windows))]
        {
            let _ = (options, wake);
            return Err("悬浮球独立窗口仅支持 Windows（当前平台已降级）".into());
        }
        #[cfg(windows)]
        {
            let (event_tx, events) = mpsc::channel();
            let (exit_tx, exit_rx) = mpsc::channel();
            let hwnd = Arc::new(AtomicIsize::new(0));
            let pending = Arc::new(Mutex::new(Vec::new()));
            let latest = Arc::new(Mutex::new(options.saved.clone()));
            let bridge = Arc::new(OrbBridge::new(wake.clone()));
            let join = win::spawn(
                options,
                event_tx,
                hwnd.clone(),
                pending.clone(),
                latest.clone(),
                exit_tx,
                wake,
                bridge.clone(),
            )?;
            Ok(Self {
                events,
                hwnd,
                pending,
                latest,
                exit_rx,
                join: Some(join),
                bridge,
            })
        }
    }

    /// 主窗口渲染线程用的帧请求桥。
    pub fn bridge(&self) -> Arc<OrbBridge> {
        self.bridge.clone()
    }

    /// 取出自上次调用以来的事件。
    pub fn drain(&self) -> Vec<FloatBallEvent> {
        self.events.try_iter().collect()
    }

    /// 当前物理窗口句柄（0 = 尚未创建）。
    pub fn hwnd(&self) -> isize {
        self.hwnd.load(Ordering::Acquire)
    }

    /// 线程内最新的归一化位置（退出兜底保存用）。
    pub fn latest_position(&self) -> Option<InteractionPosition> {
        self.latest.lock().ok().and_then(|value| value.clone())
    }

    /// 投递命令；窗口尚未创建时先入队，线程创建后自行取出。
    fn send(&self, code: u32) {
        let hwnd = self.hwnd.load(Ordering::Acquire);
        if hwnd != 0 {
            #[cfg(windows)]
            unsafe {
                use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;
                PostMessageW(hwnd as _, win::HOST_MESSAGE, code as usize, 0);
            }
            #[cfg(not(windows))]
            {
                let _ = (code, hwnd);
            }
        } else if let Ok(mut pending) = self.pending.lock() {
            pending.push(code);
        }
    }

    /// 显示窗口（不激活）。
    pub fn show(&self) {
        self.send(CMD_SHOW);
    }

    /// 隐藏窗口。
    pub fn hide(&self) {
        self.send(CMD_HIDE);
    }

    /// 请求重绘（DPI/显示器变化）。
    pub fn refresh(&self) {
        self.send(CMD_REFRESH);
    }

    /// 停止线程；最多等 1.5s，超时则放弃 join（进程退出时线程随进程结束）。
    pub fn stop(&mut self) {
        if self.join.is_none() {
            return;
        }
        self.send(CMD_STOP);
        let joined = self
            .exit_rx
            .recv_timeout(Duration::from_millis(1500))
            .is_ok();
        if let Some(join) = self.join.take() {
            if joined {
                let _ = join.join();
            } else {
                drop(join);
            }
        }
    }
}

impl Drop for FloatBallHost {
    fn drop(&mut self) {
        self.stop();
    }
}

/// `--floatball-shot` 的结果。
#[derive(Debug, Clone)]
pub struct ShotReport {
    /// 透明窗口内容 PNG（实际窗口帧）。
    pub png: PathBuf,
    /// 同尺寸屏幕裁剪 PNG（`--skia-screen floating-ball` 的球区域）。
    pub screen_png: PathBuf,
    /// 透明窗口内容按 `--shell` 合成后的 PNG（与屏幕裁剪可直接比较）。
    pub composed_png: PathBuf,
    /// 差异热力图。
    pub diff_png: PathBuf,
    /// 宽（设备像素）。
    pub width: u32,
    /// 高（设备像素）。
    pub height: u32,
    /// 合成帧 vs 屏幕裁剪的差异像素数。
    pub diff_pixels: u64,
    /// 总像素。
    pub total_pixels: u64,
    /// 最大通道差。
    pub max_channel_delta: u8,
    /// 包围盒。
    pub bbox: Option<[u32; 4]>,
    /// 是否在 AA 预算内（预算 0 = 必须逐像素相同）。
    pub within_budget: bool,
    /// CPU raster 回退路径的透明帧 PNG（对照用；默认窗口路径是共享主窗口 GPU 上下文）。
    pub raster_png: PathBuf,
    /// CPU raster 合成帧 vs 屏幕裁剪的差异像素数（独立于上面的 GPU 验收口径）。
    pub raster_diff_pixels: u64,
    /// CPU raster 最大通道差。
    pub raster_max_channel_delta: u8,
}

/// `--floatball-shot <png>`：离屏渲染球窗口内容，并与 `--skia-screen floating-ball`
/// 的球区域做同尺寸裁剪逐像素对比。
pub fn shot(out: &Path) -> Result<ShotReport, String> {
    let dpi = SHOT_DPI;
    let size = ball_size_px(dpi as f64);
    let frames = render::render_shot_frames(dpi, size)?;
    let (width, height) = (frames.window.width, frames.window.height);
    if frames.screen.width != width || frames.screen.height != height {
        return Err(format!(
            "裁剪尺寸不一致：窗口 {width}×{height} vs 屏幕裁剪 {}×{}",
            frames.screen.width, frames.screen.height
        ));
    }

    let window_image = image::RgbaImage::from_raw(width, height, frames.window.straight.clone())
        .ok_or_else(|| "窗口 RGBA 缓冲区尺寸不一致".to_string())?;
    let composed = render::composite_over_shell(&frames.window.straight, width, height);
    let composed_image = image::RgbaImage::from_raw(width, height, composed)
        .ok_or_else(|| "合成 RGBA 缓冲区尺寸不一致".to_string())?;
    let screen_image = image::RgbaImage::from_raw(width, height, frames.screen.pixels.clone())
        .ok_or_else(|| "屏幕裁剪 RGBA 缓冲区尺寸不一致".to_string())?;
    // CPU raster 对照（回退路径）：同样做 transparent→shell 合成后与屏幕裁剪比。
    if frames.raster.width != width || frames.raster.height != height {
        return Err(format!(
            "CPU raster 帧尺寸不一致：{}×{} vs {width}×{height}",
            frames.raster.width, frames.raster.height
        ));
    }
    let raster_image = image::RgbaImage::from_raw(width, height, frames.raster.straight.clone())
        .ok_or_else(|| "CPU raster RGBA 缓冲区尺寸不一致".to_string())?;
    let raster_composed = render::composite_over_shell(&frames.raster.straight, width, height);
    let raster_composed_image = image::RgbaImage::from_raw(width, height, raster_composed)
        .ok_or_else(|| "CPU raster 合成 RGBA 缓冲区尺寸不一致".to_string())?;

    let stats = crate::pxdiff::compare(&composed_image, &screen_image, 0)
        .map_err(|error| format!("逐像素比较失败: {error}"))?;
    let heatmap = crate::pxdiff::render_heatmap(&composed_image, &screen_image, 0)
        .map_err(|error| format!("热力图生成失败: {error}"))?;
    let raster_stats = crate::pxdiff::compare(&raster_composed_image, &screen_image, 0)
        .map_err(|error| format!("CPU raster 逐像素比较失败: {error}"))?;
    let raster_heatmap = crate::pxdiff::render_heatmap(&raster_composed_image, &screen_image, 0)
        .map_err(|error| format!("CPU raster 热力图生成失败: {error}"))?;

    let png = out.to_path_buf();
    let screen_png = sibling_path(out, "-screen");
    let composed_png = sibling_path(out, "-composited");
    let diff_png = sibling_path(out, "-diff");
    let raster_png = sibling_path(out, "-raster");
    let raster_composed_png = sibling_path(out, "-raster-composited");
    let raster_diff_png = sibling_path(out, "-raster-diff");
    if let Some(dir) = out.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)
                .map_err(|error| format!("创建目录失败 {}: {error}", dir.display()))?;
        }
    }
    window_image
        .save(&png)
        .map_err(|error| format!("窗口帧 PNG 写入失败 {}: {error}", png.display()))?;
    screen_image
        .save(&screen_png)
        .map_err(|error| format!("屏幕裁剪 PNG 写入失败 {}: {error}", screen_png.display()))?;
    composed_image
        .save(&composed_png)
        .map_err(|error| format!("合成帧 PNG 写入失败 {}: {error}", composed_png.display()))?;
    heatmap
        .save(&diff_png)
        .map_err(|error| format!("热力图写入失败 {}: {error}", diff_png.display()))?;
    raster_image
        .save(&raster_png)
        .map_err(|error| format!("CPU raster PNG 写入失败 {}: {error}", raster_png.display()))?;
    raster_composed_image
        .save(&raster_composed_png)
        .map_err(|error| {
            format!(
                "CPU raster 合成帧 PNG 写入失败 {}: {error}",
                raster_composed_png.display()
            )
        })?;
    raster_heatmap.save(&raster_diff_png).map_err(|error| {
        format!(
            "CPU raster 热力图写入失败 {}: {error}",
            raster_diff_png.display()
        )
    })?;

    let within_budget = stats.diff_pixels <= SHOT_AA_BUDGET_PIXELS && stats.max_channel_delta <= 1;
    println!(
        "[floatball-shot] 窗口帧 {}×{} @{dpi}x（DPI 设备像素），透明内容 → {}",
        width,
        height,
        png.display()
    );
    println!(
        "[floatball-shot] GPU 窗口帧 BGRA-premul FNV-1a 指纹 = 0x{:016x}（运行期 TOO_MEM_PROFILE 的 floatball frame 应一致）",
        frames.window_hash
    );
    println!(
        "[floatball-shot] 屏幕裁剪 {} → {}（--skia-screen floating-ball 的球区域）",
        screen_png.display(),
        composed_png.display()
    );
    println!(
        "[floatball-shot] 合成 vs 屏幕：差异 {} / {}（{:.4}%），最大通道差 {}，包围盒 {}，AA 预算 {} px → {}",
        stats.diff_pixels,
        stats.total_pixels,
        stats.diff_ratio * 100.0,
        stats.max_channel_delta,
        stats
            .bbox
            .map(|b| format!("({}, {})-({}, {})", b[0], b[1], b[2], b[3]))
            .unwrap_or_else(|| "无".into()),
        SHOT_AA_BUDGET_PIXELS,
        if within_budget { "PASS" } else { "FAIL" }
    );
    println!(
        "[floatball-shot] CPU raster（回退路径）合成 vs 屏幕：差异 {} / {}（{:.4}%），最大通道差 {} → {}；热力图 {}",
        raster_stats.diff_pixels,
        raster_stats.total_pixels,
        raster_stats.diff_ratio * 100.0,
        raster_stats.max_channel_delta,
        raster_composed_png.display(),
        raster_diff_png.display()
    );
    if frames.opaque_diff_pixels != 0 {
        println!(
            "[floatball-shot] 不透明帧 vs 屏幕（同一 Skia 绘制路径）：差异 {} px（用于区分合成舍入）",
            frames.opaque_diff_pixels
        );
    }

    Ok(ShotReport {
        png,
        screen_png,
        composed_png,
        diff_png,
        width,
        height,
        diff_pixels: stats.diff_pixels,
        total_pixels: stats.total_pixels,
        max_channel_delta: stats.max_channel_delta,
        bbox: stats.bbox,
        within_budget,
        raster_png,
        raster_diff_pixels: raster_stats.diff_pixels,
        raster_max_channel_delta: raster_stats.max_channel_delta,
    })
}

fn sibling_path(base: &Path, suffix: &str) -> PathBuf {
    let stem = base
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "floatball".into());
    base.with_file_name(format!("{stem}{suffix}.png"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(id: &str, primary: bool, x: i32, y: i32, width: i32, height: i32) -> DisplayInfo {
        DisplayInfo {
            id: id.into(),
            primary,
            work_area: WorkArea {
                x,
                y,
                width,
                height,
            },
        }
    }

    fn primary_display() -> DisplayInfo {
        display("\\\\.\\DISPLAY1", true, 0, 0, 1600, 1000)
    }

    fn position(display_id: &str, x: f64, y: f64) -> InteractionPosition {
        InteractionPosition {
            display_id: display_id.into(),
            x,
            y,
        }
    }

    #[test]
    fn ball_size_scales_with_dpi() {
        assert_eq!(ball_size_px(1.0), 56);
        assert_eq!(ball_size_px(1.25), 70);
        assert_eq!(ball_size_px(1.5), 84);
        assert_eq!(ball_size_px(0.0), 1);
    }

    #[test]
    fn default_position_is_bottom_right_24_css() {
        let displays = vec![primary_display()];
        let ball = resolve_ball(&displays, None, 56, 1.0).unwrap();
        assert_eq!(
            ball,
            BallRect {
                x: 1520,
                y: 920,
                width: 56,
                height: 56
            }
        );
        // 125% DPI 下同一工作区是 2000×1250 物理像素：56 CSS → 70 px，24 CSS → 30 px。
        let displays_125 = vec![display("\\\\.\\DISPLAY1", true, 0, 0, 2000, 1250)];
        let ball125 = resolve_ball(&displays_125, None, 70, 1.25).unwrap();
        assert_eq!(
            ball125,
            BallRect {
                x: 1900,
                y: 1150,
                width: 70,
                height: 70
            }
        );
    }

    #[test]
    fn saved_position_restores_on_saved_display() {
        let displays = vec![
            primary_display(),
            display("\\\\.\\DISPLAY2", false, -1920, 0, 1920, 1040),
        ];
        let ball = resolve_ball(
            &displays,
            Some(&position("\\\\.\\DISPLAY2", 0.5, 0.25)),
            56,
            1.0,
        )
        .unwrap();
        assert_eq!(ball.x, -1920 + 932);
        assert_eq!(ball.y, 246);
    }

    #[test]
    fn missing_saved_display_falls_back_to_primary_default() {
        let displays = vec![primary_display()];
        let ball = resolve_ball(
            &displays,
            Some(&position("\\\\.\\DISPLAY9", 0.0, 0.0)),
            56,
            1.0,
        )
        .unwrap();
        assert_eq!((ball.x, ball.y), (1520, 920));
    }

    #[test]
    fn clamp_ball_keeps_inside_work_area() {
        let area = WorkArea {
            x: 100,
            y: 50,
            width: 800,
            height: 600,
        };
        assert_eq!(
            clamp_ball(
                BallRect {
                    x: -20,
                    y: 9999,
                    width: 56,
                    height: 56
                },
                area
            ),
            BallRect {
                x: 100,
                y: 594,
                width: 56,
                height: 56
            }
        );
    }

    #[test]
    fn normalize_round_trips_on_same_display() {
        let area = WorkArea {
            x: -1920,
            y: -200,
            width: 1920,
            height: 1040,
        };
        let displays = vec![DisplayInfo {
            id: "d2".into(),
            primary: false,
            work_area: area,
        }];
        for (x, y) in [
            (area.x, area.y),
            (area.x + 100, area.y + 200),
            (area.x + 1864, area.y + 984),
        ] {
            let (nx, ny) = normalize_ball(
                BallRect {
                    x,
                    y,
                    width: 56,
                    height: 56,
                },
                area,
            );
            let restored =
                resolve_ball(&displays, Some(&position("d2", nx, ny)), 56, 1.0).expect("restore");
            assert_eq!((restored.x, restored.y), (x, y), "roundtrip {x},{y}");
        }
    }

    #[test]
    fn hit_test_is_circular() {
        let ball = BallRect {
            x: 100,
            y: 100,
            width: 56,
            height: 56,
        };
        // 圆心 / 中心附近命中。
        assert!(hit_ball(ball, 127, 127));
        assert!(hit_ball(ball, 120, 128));
        // 四个方角不命中（窗口区域只保留圆）。
        assert!(!hit_ball(ball, 100, 100));
        assert!(!hit_ball(ball, 155, 100));
        assert!(!hit_ball(ball, 100, 155));
        assert!(!hit_ball(ball, 155, 155));
    }

    #[test]
    fn drag_threshold_uses_four_css_pixels() {
        assert!(!drag_moved(0, 0, 1.0));
        assert!(!drag_moved(4, 0, 1.0));
        assert!(drag_moved(5, 0, 1.0));
        assert!(!drag_moved(5, 0, 1.25));
        assert!(drag_moved(6, 0, 1.25));
        assert_eq!(drag_threshold_px(1.25), 5);
    }

    #[test]
    fn visibility_matrix_matches_setting_and_environment() {
        assert_eq!(
            visibility_decision(true, false, true, false),
            VisibilityDecision::Show
        );
        assert_eq!(
            visibility_decision(false, false, true, false),
            VisibilityDecision::Disabled
        );
        assert_eq!(
            visibility_decision(false, true, true, false),
            VisibilityDecision::Show
        );
        assert_eq!(
            visibility_decision(true, false, false, false),
            VisibilityDecision::Unavailable
        );
        assert_eq!(
            visibility_decision(true, false, true, true),
            VisibilityDecision::Quitting
        );
    }

    #[test]
    fn context_menu_labels_and_actions() {
        let visible = context_menu(true);
        assert_eq!(visible[0], (ContextAction::ToggleVisibility, "隐藏悬浮球"));
        assert_eq!(visible[1], (ContextAction::OpenMainWindow, "打开主窗口"));
        assert_eq!(visible[2], (ContextAction::Quit, "退出"));
        assert_eq!(context_menu(false)[0].1, "显示悬浮球");
    }

    #[test]
    fn shape_rows_enclose_circle_and_full_width_at_center() {
        let rows = shape_rows(56, 56);
        assert_eq!(rows.len(), 56);
        assert!(rows.iter().all(|(x, _, w)| *x >= 0 && x + w <= 56));
        let (x, _, width) = rows[28];
        assert_eq!((x, width), (0, 56));
        // 顶行为圆的一条窄带，不应覆盖整行。
        assert!(rows[0].2 < 56);
        assert!(rows[0].2 > 0);
    }

    #[test]
    fn status_summary_mentions_running_and_fallback() {
        let running = FloatBallStatus::Running {
            width: 70,
            height: 70,
            x: 1900,
            y: 1150,
            display: "\\\\.\\DISPLAY1".into(),
            hwnd: 0x1234,
        };
        assert!(running.summary().contains("70×70"));
        assert!(FloatBallStatus::Unavailable("层窗口失败".into())
            .summary()
            .contains("不创建悬浮球"));
    }
}
