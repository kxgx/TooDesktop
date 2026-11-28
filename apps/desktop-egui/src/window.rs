//! 窗口生命周期：单实例、关闭到托盘、窗口状态记忆。
//!
//! 上游行为来源 `apps/desktop/main/index.ts`：
//!
//! - `:284` `app.requestSingleInstanceLock()`：已有实例时第二个进程立即退出；
//! - `:289` `second-instance` → `main.show(); main.focus()`：二次启动把已有窗口置前；
//! - `:587` `main.on('close', ... main.hide())`：非退出路径的关闭只隐藏窗口；
//! - `:282` `before-quit` 清理链：保存状态 → `tray.destroy()` → 退出；
//! - `:596` `main.getNormalBounds()`：记录最大化之前的常规外框。
//!
//! 本模块只放两类东西：
//!
//! 1. **纯逻辑**（跨平台、默认单测不创建互斥体/窗口/子进程）：单实例命名与
//!    一次性模式判定、PID 身份记录解析/激活决策、窗口候选筛选、屏幕布局与保存
//!    边界校验、关闭策略、托盘自检重试、窗口状态序列化；
//! 2. **Windows 系统调用封装**：命名互斥体、命名激活事件、`EnumWindows` +
//!    `GetWindowThreadProcessId`（按进程身份找窗口）、`ShowWindow`/
//!    `SetForegroundWindow`、显示器工作区枚举、外框读写。
//!
//! **二次启动激活已有窗口按 PID 身份，不按窗口标题全局查找**：首个实例把
//! `instance.pid`（PID + 进程创建时间）写入数据目录，退出删除；第二实例只在该
//! PID 的窗口里找主窗口。PID 记录缺失/进程不存在/身份不符时安静退出，不回退到
//! `FindWindowW(null, "TooDesktop")`，避免误激活 Electron 原版等其它程序。
//!
//! 窗口状态存 Store 的 `meta['window-bounds:v1']`（与 `settings` 等键并列，
//! 其它键原样保留）；坐标/尺寸统一为**物理像素**，与 Win32 `GetWindowRect`
//! 和显示器工作区一致，不受采集机 DPI/缩放影响。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::logic::store::Store;

/// 产品名（互斥体名、窗口标题与上游一致）。
pub const PRODUCT_NAME: &str = "TooDesktop";
/// 主窗口标题（`ViewportBuilder::with_title("TooDesktop")`）。
pub const WINDOW_TITLE: &str = "TooDesktop";
/// 单实例命名互斥体：`Local\` 命名空间 = 当前登录会话（与 Electron 单实例锁同范围）。
pub const MUTEX_NAME: &str = "Local\\TooDesktop.SingleInstance.v1";
/// 二次启动「注册激活」备选：命名事件（`Local\` = 当前登录会话）。
pub const ACTIVATE_EVENT_NAME: &str = "Local\\TooDesktop.Activate.v1";
/// 首个实例的 PID 身份记录文件名（数据目录下，退出即删）。
pub const INSTANCE_FILE_NAME: &str = "instance.pid";
/// Store meta 键：窗口常规外框 + 最大化标志（v1）。
pub const WINDOW_BOUNDS_KEY: &str = "window-bounds:v1";
/// 无保存状态时的默认**内容区**尺寸（与 `native_options` 的 1600×1000 一致；
/// 内容区 = 内窗口，实际外框含标题栏/边框，略大于此值）。
pub const DEFAULT_WINDOW_SIZE: (u32, u32) = (1600, 1000);
/// 可恢复的最小外框宽度（小于此值视为损坏状态，回退主屏居中）。
pub const MIN_WINDOW_WIDTH: u32 = 320;
/// 可恢复的最小外框高度。
pub const MIN_WINDOW_HEIGHT: u32 = 240;
/// 可恢复的最大窗口尺寸（Windows 窗口/虚拟桌面安全上界）。
pub const MAX_WINDOW_DIMENSION: u32 = 16384;
/// 至少要有百分之多少的窗口面积落在屏幕工作区内才恢复（否则回退居中）。
pub const MIN_VISIBLE_PERCENT: i64 = 25;
/// 激活已有实例时的轮询间隔。
pub const ACTIVATE_RETRY: Duration = Duration::from_millis(50);
/// 激活已有实例的总等待上限（首个实例启动/建窗期间的宽限）。
pub const ACTIVATE_TIMEOUT: Duration = Duration::from_millis(5000);
/// 第二实例等待首个实例创建命名激活事件的短上限（事件是备选，不阻塞退出）。
pub const EVENT_SIGNAL_TIMEOUT: Duration = Duration::from_millis(500);
/// 首个实例后台监听激活事件的等待超时（同时作为唤醒粒度）。
pub const ACTIVATION_WATCH_INTERVAL: Duration = Duration::from_millis(250);
/// 托盘通知区域自检的重试间隔（P2-5：Pending 失败后先重试再定案）。
pub const TRAY_RECHECK_INTERVAL: Duration = Duration::from_millis(250);
/// 托盘自检总尝试次数（首次 + 2 次重试 = 500ms 重试窗口）。
pub const TRAY_CHECK_ATTEMPTS: u8 = 3;
/// `CreateMutexW` 的 `bInitialOwner`（0 = 不占用所有权；只关心对象是否存在）。
pub const MUTEX_INITIAL_OWNER: i32 = 0;

/// 一次性/验收模式：短命进程，不受单实例限制（任务要求允许并发运行）。
///
/// 覆盖 `USAGE` 里所有不进入交互事件循环的入口；`--screenshot` 虽然会建窗，
/// 也是渲染若干帧后 `process::exit` 的采集模式，同样豁免。`--floatball-show`
/// 是真实窗口冒烟，也豁免单实例（便于与正常实例并行观察独立窗口）。
pub const ONE_SHOT_FLAGS: &[&str] = &[
    "--screenshot",
    "-s",
    "--skia-card",
    "--skia-screen",
    "--skia-probe",
    "--skia-sweep",
    "--skia-icon-sweep",
    "--media-demo",
    "--media-bench",
    "--overlay-demo",
    "--events-demo",
    "--tray-icon-parity",
    "--floatball-shot",
    "--floatball-show",
    "--floatball-exit-secs",
    "--list-screens",
    "--help",
    "-h",
];

/// 命名互斥体名（纯函数，便于单测命名空间/产品名约束）。
pub fn mutex_name(product: &str) -> String {
    format!("Local\\{product}.SingleInstance.v1")
}

/// Rust 字符串 → NUL 结尾的 UTF-16（Win32 `PCWSTR` 参数）。
pub fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 本次进程是否需要单实例锁：交互模式需要；任何一次性/验收模式都不需要。
pub fn should_enforce_single_instance(args: &[String]) -> bool {
    !args
        .iter()
        .any(|arg| ONE_SHOT_FLAGS.contains(&arg.as_str()))
}

// ---------------------------------------------------------------------------
// 关闭策略
// ---------------------------------------------------------------------------

/// 托盘可用性（关闭策略的唯一输入）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAvailability {
    /// 托盘尚未创建/创建失败（无托盘）。
    Missing,
    /// 托盘创建返回成功，但通知区域注册自检尚未完成：按可用处理（乐观）。
    Pending,
    /// 托盘创建成功且通知区域自检通过。
    Ready,
    /// 托盘创建成功但通知区域自检失败（如 Low IL/UIPI 拦截）：实际不可用。
    Unavailable,
}

impl TrayAvailability {
    /// 用户是否真的能把窗口从托盘恢复出来。
    pub fn is_available(self) -> bool {
        matches!(self, Self::Pending | Self::Ready)
    }
}

/// 关闭请求的处理方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// 隐藏主窗口，进程继续驻留托盘（上游 `main.hide()`）。
    HideToTray,
    /// 真正退出（保存状态 → 移除托盘 → 关窗）；无托盘时与上游一致。
    Exit,
}

/// 关闭策略：托盘可用 → 隐藏；托盘缺失/实际不可用 → 退出。
///
/// 对应上游 `index.ts:587`（有托盘时拦截 close → hide）。上游没有托盘创建失败
/// 的分支：Electron 里 `new Tray()` 抛错会终止启动；egui 栈按任务要求改为
/// 「关闭即退出」，避免窗口藏进一个看不见的托盘。
pub fn close_action(tray: TrayAvailability) -> CloseAction {
    if tray.is_available() {
        CloseAction::HideToTray
    } else {
        CloseAction::Exit
    }
}

/// 托盘通知区域自检的下一步（P2-5）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCheck {
    /// 图标已在通知区域。
    Ready,
    /// 暂未查到：等 [`TRAY_RECHECK_INTERVAL`] 后再试（`attempt` 已含本次）。
    Retry,
    /// 达到 [`TRAY_CHECK_ATTEMPTS`] 仍查不到：定案不可用（关闭即退出）。
    Unavailable,
}

/// 自检决策：`registered` 是本次 `Tray::rect()` 是否拿到图标矩形；
/// `attempt` 是**含本次**的累计尝试次数。失败先重试 2 次再定案，降低
/// Explorer 注册延迟造成的「关闭即退出」误判。
pub fn tray_check(registered: bool, attempt: u8) -> TrayCheck {
    if registered {
        TrayCheck::Ready
    } else if attempt < TRAY_CHECK_ATTEMPTS {
        TrayCheck::Retry
    } else {
        TrayCheck::Unavailable
    }
}

// ---------------------------------------------------------------------------
// 窗口边界与屏幕布局（物理像素）
// ---------------------------------------------------------------------------

/// 主窗口常规外框（`GetWindowRect` 语义，含边框/标题栏）+ 最大化标志。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowBounds {
    /// 外框左上角 x（虚拟桌面物理像素，可为负）。
    pub x: i32,
    /// 外框左上角 y（可为负）。
    pub y: i32,
    /// 外框宽度。
    pub width: u32,
    /// 外框高度。
    pub height: u32,
    /// 保存时窗口是否最大化（`normal` 外框仍是最大化前的值）。
    #[serde(default)]
    pub maximized: bool,
}

impl WindowBounds {
    /// 构造一份外框。
    pub const fn new(x: i32, y: i32, width: u32, height: u32, maximized: bool) -> Self {
        Self {
            x,
            y,
            width,
            height,
            maximized,
        }
    }

    /// 面积（像素²，i64 防溢出）。
    pub fn area(self) -> i64 {
        self.width as i64 * self.height as i64
    }

    /// 单行摘要（日志/报告用）。
    pub fn summary(self) -> String {
        format!(
            "x={} y={} {}x{} maximized={}",
            self.x, self.y, self.width, self.height, self.maximized
        )
    }
}

/// 屏幕工作区矩形（`GetMonitorInfoW().rcWork`，物理像素；任务栏之外）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    /// 左上角 x。
    pub x: i32,
    /// 左上角 y。
    pub y: i32,
    /// 宽度（正常显示器 > 0）。
    pub width: i32,
    /// 高度（正常显示器 > 0）。
    pub height: i32,
}

impl ScreenRect {
    /// 构造矩形。
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// 右缘（开区间）。
    pub fn right(self) -> i64 {
        self.x as i64 + self.width as i64
    }

    /// 下缘（开区间）。
    pub fn bottom(self) -> i64 {
        self.y as i64 + self.height as i64
    }

    /// 与窗口外框的交集面积。
    pub fn intersection_area(self, bounds: WindowBounds) -> i64 {
        let left = (self.x as i64).max(bounds.x as i64);
        let top = (self.y as i64).max(bounds.y as i64);
        let right = self.right().min(bounds.x as i64 + bounds.width as i64);
        let bottom = self.bottom().min(bounds.y as i64 + bounds.height as i64);
        let width = (right - left).max(0);
        let height = (bottom - top).max(0);
        width * height
    }
}

/// 当前所有显示器工作区 + 主屏（主屏也在 `monitors` 里）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenLayout {
    /// 主屏工作区（回退居中目标）。
    pub primary: ScreenRect,
    /// 全部显示器工作区（Windows 保证工作区互不重叠）。
    pub monitors: Vec<ScreenRect>,
}

impl Default for ScreenLayout {
    fn default() -> Self {
        let primary = ScreenRect::new(0, 0, 1920, 1080);
        Self {
            primary,
            monitors: vec![primary],
        }
    }
}

impl ScreenLayout {
    /// 构造布局；`primary` 不在 `monitors` 里时补进去（避免单测漏传）。
    pub fn new(primary: ScreenRect, mut monitors: Vec<ScreenRect>) -> Self {
        if !monitors.contains(&primary) {
            monitors.push(primary);
        }
        Self { primary, monitors }
    }

    /// 窗口外框落在所有屏幕工作区内的总面积（按互不重叠计算）。
    pub fn visible_area(&self, bounds: WindowBounds) -> i64 {
        self.monitors
            .iter()
            .map(|monitor| monitor.intersection_area(bounds))
            .sum()
    }

    /// 主屏工作区居中的窗口外框；尺寸超过主屏时收缩到主屏。
    pub fn center_window(&self, size: (u32, u32), maximized: bool) -> WindowBounds {
        let primary_width = self.primary.width.max(1) as i64;
        let primary_height = self.primary.height.max(1) as i64;
        let width = (size.0.max(1) as i64).min(primary_width).max(1);
        let height = (size.1.max(1) as i64).min(primary_height).max(1);
        let x = self.primary.x as i64 + (primary_width - width) / 2;
        let y = self.primary.y as i64 + (primary_height - height) / 2;
        WindowBounds::new(x as i32, y as i32, width as u32, height as u32, maximized)
    }

    /// 保存的外框至少 `MIN_VISIBLE_PERCENT`% 面积在屏幕内才认为可恢复。
    pub fn has_enough_visible(&self, bounds: WindowBounds) -> bool {
        let area = bounds.area();
        if area <= 0 {
            return false;
        }
        let visible = self.visible_area(bounds);
        visible > 0 && visible * 100 >= area * MIN_VISIBLE_PERCENT
    }
}

/// 回退原因（日志/单测用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallbackReason {
    /// 保存的尺寸为 0/过小/过大。
    InvalidSize,
    /// 保存的位置不在任何现存屏幕内（或可见面积不足）。
    ScreenMissing,
}

impl FallbackReason {
    /// 中文原因（写日志/报告）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidSize => "保存的窗口尺寸无效",
            Self::ScreenMissing => "保存的窗口不在任何屏幕内",
        }
    }
}

/// 启动时的窗口恢复计划。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestorePlan {
    /// 保存的位置/尺寸/屏幕都有效：按原值恢复。
    Restore(WindowBounds),
    /// 不可恢复：回退到主屏工作区居中。
    CenterOnPrimary {
        /// 回退后的外框（尺寸尽量沿用原值，尺寸损坏时用默认值）。
        bounds: WindowBounds,
        /// 回退原因。
        reason: FallbackReason,
    },
}

impl RestorePlan {
    /// 计划要应用的窗口外框。
    pub fn bounds(self) -> WindowBounds {
        match self {
            Self::Restore(bounds) | Self::CenterOnPrimary { bounds, .. } => bounds,
        }
    }

    /// 是否发生了回退。
    pub fn is_fallback(self) -> bool {
        matches!(self, Self::CenterOnPrimary { .. })
    }
}

/// 保存状态 → 启动恢复计划。`None` = 没有保存状态（保持默认启动尺寸）。
///
/// 校验规则（任务要求的多屏/负坐标/越界回退）：
/// - 尺寸必须在 [`MIN_WINDOW_WIDTH`]..=[`MAX_WINDOW_DIMENSION`]；
/// - 外框至少 25% 面积落在某个现存显示器工作区内；
/// - 负坐标合法（左侧/上方副屏），只要窗口落在该屏工作区内；
/// - 屏幕消失/越界/尺寸损坏 → 主屏居中，尺寸沿用原值（损坏时用 `default_size`）。
pub fn resolve_restore(
    saved: Option<WindowBounds>,
    layout: &ScreenLayout,
    default_size: (u32, u32),
) -> Option<RestorePlan> {
    let saved = saved?;
    let size_valid = (MIN_WINDOW_WIDTH..=MAX_WINDOW_DIMENSION).contains(&saved.width)
        && (MIN_WINDOW_HEIGHT..=MAX_WINDOW_DIMENSION).contains(&saved.height);
    if !size_valid {
        return Some(RestorePlan::CenterOnPrimary {
            bounds: layout.center_window(default_size, saved.maximized),
            reason: FallbackReason::InvalidSize,
        });
    }
    if !layout.has_enough_visible(saved) {
        return Some(RestorePlan::CenterOnPrimary {
            bounds: layout.center_window((saved.width, saved.height), saved.maximized),
            reason: FallbackReason::ScreenMissing,
        });
    }
    Some(RestorePlan::Restore(saved))
}

/// 窗口外框跟踪器：记住最大化之前的常规外框 + 当前最大化标志。
///
/// 对应上游 `getNormalBounds()`：窗口最大化时 `GetWindowRect` 返回的是最大化
/// 外框，不能直接当恢复值；这里在窗口处于常规状态的帧记录外框，最大化期间
/// 保留上一份常规值。最小化帧忽略（Win32 下 `IsZoomed` 在最小化时不可靠）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BoundsTracker {
    normal: Option<WindowBounds>,
    maximized: bool,
}

impl BoundsTracker {
    /// 用启动恢复计划（最大化前的常规外框）作为初始值。
    pub fn seed(&mut self, bounds: WindowBounds) {
        self.maximized = bounds.maximized;
        self.normal = Some(WindowBounds {
            maximized: false,
            ..bounds
        });
    }

    /// 每帧观察一次窗口状态。
    pub fn observe(&mut self, bounds: WindowBounds, maximized: bool, minimized: bool) {
        if minimized {
            return;
        }
        self.maximized = maximized;
        if !maximized {
            self.normal = Some(WindowBounds {
                maximized: false,
                ..bounds
            });
        }
    }

    /// 常规外框（不含最大化标志）。
    pub fn normal(&self) -> Option<WindowBounds> {
        self.normal
    }

    /// 当前是否最大化（最近一次非最小化观察值）。
    pub fn maximized(&self) -> bool {
        self.maximized
    }

    /// 退出时要写入 Store 的状态；尚未取得外框时 `None`。
    pub fn state(&self) -> Option<WindowBounds> {
        self.normal.map(|normal| WindowBounds {
            maximized: self.maximized,
            ..normal
        })
    }
}

// ---------------------------------------------------------------------------
// Store 持久化（meta['window-bounds:v1']）
// ---------------------------------------------------------------------------

/// 读保存的窗口状态：缺失 = `Ok(None)`，JSON 损坏 = `Err`（调用方按无状态启动）。
pub fn load_bounds(store: &Store) -> Result<Option<WindowBounds>, String> {
    let Some(raw) = store
        .meta_get(WINDOW_BOUNDS_KEY)
        .map_err(|error| format!("读取 {WINDOW_BOUNDS_KEY} 失败: {error}"))?
    else {
        return Ok(None);
    };
    let bounds = serde_json::from_str(&raw)
        .map_err(|error| format!("解析 {WINDOW_BOUNDS_KEY} 失败: {error}"))?;
    Ok(Some(bounds))
}

/// 写窗口状态（只覆盖本键，`settings` / `desktop-playback:v1` 等原样保留）。
pub fn save_bounds(store: &Store, bounds: &WindowBounds) -> Result<(), String> {
    let json = serde_json::to_string(bounds)
        .map_err(|error| format!("序列化 {WINDOW_BOUNDS_KEY} 失败: {error}"))?;
    store
        .meta_set(WINDOW_BOUNDS_KEY, &json)
        .map_err(|error| format!("写入 {WINDOW_BOUNDS_KEY} 失败: {error}"))
}

// ---------------------------------------------------------------------------
// 单实例
// ---------------------------------------------------------------------------

/// `instance.pid` 里的进程身份：PID + 进程创建时间。
///
/// 只带 PID 时（旧记录/手写）只校验进程存活；带创建时间时同时校验，避免 PID
/// 被系统复用后误认成首个实例（`GetProcessTimes` 的 FILETIME 精度 100ns）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstanceRecord {
    /// 进程 PID（0 无效）。
    pub pid: u32,
    /// 进程创建时间（Windows FILETIME，100ns 自 1601-01-01；`None` = 旧记录）。
    pub started_at: Option<u64>,
}

/// 数据目录下的 `instance.pid` 路径。
pub fn instance_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join(INSTANCE_FILE_NAME)
}

/// 序列化 PID 身份记录（`pid=<n>` + 可选 `started=<FILETIME>`，行尾 `\n`）。
pub fn format_instance_record(pid: u32, started_at: Option<u64>) -> String {
    match started_at {
        Some(started) => format!("pid={pid}\nstarted={started}\n"),
        None => format!("pid={pid}\n"),
    }
}

/// 解析 `instance.pid`；容忍 CRLF/空白/`#` 注释与只有 PID 的旧格式。
///
/// 返回 `None` 表示文件缺失或内容无效（调用方必须安静退出，不能回退按标题找窗口）。
pub fn parse_instance_record(text: &str) -> Option<InstanceRecord> {
    let mut pid: Option<u32> = None;
    let mut started_at: Option<u64> = None;
    let mut bare: Option<u32> = None;
    for (line_index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(value) = line.strip_prefix("pid=") {
            pid = value.trim().parse::<u32>().ok();
            continue;
        }
        if let Some(value) = line.strip_prefix("started=") {
            started_at = value.trim().parse::<u64>().ok();
            continue;
        }
        // 旧格式：第一行裸 PID。其它未知行忽略（向前兼容）。
        if line_index == 0 {
            bare = line.parse::<u32>().ok();
        }
    }
    let pid = pid.or(bare).filter(|value| *value != 0)?;
    if started_at == Some(0) {
        started_at = None;
    }
    Some(InstanceRecord { pid, started_at })
}

/// 第二实例的激活决策。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivationDecision {
    /// PID 身份有效：只在这个 PID 的窗口里找主窗口。
    ByPid {
        /// 目标进程 PID。
        pid: u32,
        /// 目标进程创建时间（用于再次核对，`None` = 旧记录）。
        started_at: Option<u64>,
    },
    /// 记录缺失/无效/进程不存在/身份不符：安静退出，**不按标题查找**。
    SilentExit {
        /// 写日志用的原因。
        reason: &'static str,
    },
}

/// 由 `instance.pid` 文本 + 进程身份探测决定第二实例怎么激活。
///
/// `identity_matches` 由平台层提供（`OpenProcess` + 退出码 + 创建时间）；
/// 纯函数形式让单测能无 Win32 地钉住「失效记录/掉 PID 绝不回退按标题」。
pub fn activation_decision(
    record: Option<&str>,
    identity_matches: impl FnOnce(&InstanceRecord) -> bool,
) -> ActivationDecision {
    let Some(record) = record.and_then(parse_instance_record) else {
        return ActivationDecision::SilentExit {
            reason: "instance.pid 缺失或内容无效",
        };
    };
    if !identity_matches(&record) {
        return ActivationDecision::SilentExit {
            reason: "instance.pid 对应的进程已不存在或身份不符（PID 可能被复用）",
        };
    }
    ActivationDecision::ByPid {
        pid: record.pid,
        started_at: record.started_at,
    }
}

/// `EnumWindows` 采集到的一个顶层窗口（纯数据，便于单测筛选）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowCandidate {
    /// Win32 `HWND`（测试里用任意 isize）。
    pub hwnd: isize,
    /// `GetWindowThreadProcessId`。
    pub pid: u32,
    /// `IsWindowVisible`。
    pub visible: bool,
    /// `GetWindowTextW`（跨进程顶层窗口可读）。
    pub title: String,
    /// `GetWindowRect` 面积（≤0 视为不可用）。
    pub area: i64,
}

/// 在候选窗口里选首个实例的主窗口：**只接受目标 PID**，标题只作为该 PID
/// 内部的主窗口排序依据（绝不跨 PID 按标题匹配）。
///
/// 顺序：
/// 1. 目标 PID 内可见且标题 == [`WINDOW_TITLE`] 的最大窗口；
/// 2. 目标 PID 内标题 == [`WINDOW_TITLE`] 的最大窗口（隐藏到托盘时可见性为 false，
///    二次启动仍应能恢复）；
/// 3. 目标 PID 内任意可见且面积 > 0 的最大窗口（兜底，标题读取失败时仍可用）。
pub fn select_activation_window(candidates: &[WindowCandidate], pid: u32) -> Option<isize> {
    if pid == 0 {
        return None;
    }
    let owned = || candidates.iter().filter(move |window| window.pid == pid);
    if let Some(window) = owned()
        .filter(|window| window.visible && window.title == WINDOW_TITLE)
        .max_by_key(|window| window.area)
    {
        return Some(window.hwnd);
    }
    if let Some(window) = owned()
        .filter(|window| window.title == WINDOW_TITLE)
        .max_by_key(|window| window.area)
    {
        return Some(window.hwnd);
    }
    owned()
        .filter(|window| window.visible && window.area > 0)
        .max_by_key(|window| window.area)
        .map(|window| window.hwnd)
}

/// 首个实例持有的命名互斥体 + 命名激活事件 + PID 记录路径；`Drop` 清理。
#[cfg(windows)]
pub struct SingleInstance {
    handle: windows_sys::Win32::Foundation::HANDLE,
    pid_path: Option<PathBuf>,
    activation: Option<Arc<ActivationEvent>>,
}

#[cfg(windows)]
impl SingleInstance {
    /// 后台监听线程用的激活事件（None = 事件创建失败，仍可按 PID 激活）。
    pub fn activation(&self) -> Option<Arc<ActivationEvent>> {
        self.activation.clone()
    }

    /// 首个实例每帧调用：命名事件/后台监听线程报告过激活请求吗？
    pub fn take_activation_request(&self) -> bool {
        self.activation
            .as_ref()
            .is_some_and(|event| event.take_request())
    }

    /// 退出钩子**显式**删除 PID 记录。
    ///
    /// eframe 默认走 `run_and_exit`（`save_and_destroy` 后 `std::process::exit(0)`），
    /// 不会运行 App 字段的 `Drop`；因此不能只依赖 [`Drop`] 清 `instance.pid`。
    /// 幂等：文件已不存在/已被新实例覆盖时什么都不做。
    pub fn cleanup(&self) {
        if let Some(path) = &self.pid_path {
            remove_instance_file_if_ours(path);
        }
    }
}

#[cfg(windows)]
impl Drop for SingleInstance {
    fn drop(&mut self) {
        // 顺序：先删除 PID 记录，再关互斥体。否则新实例可能在两步之间成为 primary
        // 并写入自己的记录，随后被这里的删除误删。
        self.cleanup();
        // SAFETY: 句柄来自本结构独占的 CreateMutexW，CloseHandle 只调用一次。
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
        // `activation` 的 Arc 在字段析构时关闭命名事件句柄。
    }
}

/// 非 Windows：没有命名互斥体实现，单实例不生效（产品当前只发布 Windows）。
#[cfg(not(windows))]
pub struct SingleInstance;

#[cfg(not(windows))]
impl SingleInstance {
    /// 非 Windows 没有激活事件。
    pub fn activation(&self) -> Option<Arc<ActivationEvent>> {
        None
    }

    /// 非 Windows 没有激活请求。
    pub fn take_activation_request(&self) -> bool {
        false
    }

    /// 非 Windows 没有 PID 记录。
    pub fn cleanup(&self) {}
}

/// 命名激活事件（`Local\TooDesktop.Activate.v1`）：首个实例创建并监听，第二实例
/// `SetEvent` 作为「按进程身份激活」的备选通道。自动重置事件（单次触发即消费）。
#[cfg(windows)]
pub struct ActivationEvent {
    handle: windows_sys::Win32::Foundation::HANDLE,
    /// 后台监听线程消费事件后置位；`logic()` 无需 Win32 调用即可读取。
    requested: AtomicBool,
}

#[cfg(windows)]
unsafe impl Send for ActivationEvent {}
#[cfg(windows)]
unsafe impl Sync for ActivationEvent {}

#[cfg(windows)]
impl ActivationEvent {
    fn create() -> std::io::Result<Arc<Self>> {
        use windows_sys::Win32::System::Threading::CreateEventW;

        let name = to_wide(ACTIVATE_EVENT_NAME);
        // SAFETY: 默认安全属性；自动重置（manual reset=false）；初始未触发；
        // name 是 NUL 结尾 UTF-16。
        let handle = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Arc::new(Self {
            handle,
            requested: AtomicBool::new(false),
        }))
    }

    /// 等待事件触发（最多 `timeout`）；`true` = 本次被触发。
    fn wait(&self, timeout: Duration) -> bool {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;

        let millis = timeout.as_millis().min(u32::MAX as u128) as u32;
        // SAFETY: handle 由本结构独占，等待期间保持有效。
        unsafe { WaitForSingleObject(self.handle, millis) == WAIT_OBJECT_0 }
    }

    /// 消费一次激活请求（后台监听线程置位或事件仍处于触发状态）。
    pub fn take_request(&self) -> bool {
        let flagged = self.requested.swap(false, Ordering::SeqCst);
        flagged || self.wait(Duration::ZERO)
    }
}

#[cfg(windows)]
impl Drop for ActivationEvent {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        // SAFETY: handle 由本结构独占，CloseHandle 只调用一次。
        unsafe {
            CloseHandle(self.handle);
        }
    }
}

/// 非 Windows：没有命名事件。
#[cfg(not(windows))]
pub struct ActivationEvent;

#[cfg(not(windows))]
impl ActivationEvent {
    /// 非 Windows 无请求可消费。
    pub fn take_request(&self) -> bool {
        false
    }
}

/// 首个实例子线程：等待命名激活事件；触发后置位请求并调用 `wake`（`request_repaint`）。
///
/// 用 `Weak` 持有事件，`SingleInstance` 析构后线程最多再等一个
/// [`ACTIVATION_WATCH_INTERVAL`] 就自然退出，不会拖住进程退出。
#[cfg(windows)]
pub fn spawn_activation_watcher(event: Arc<ActivationEvent>, wake: impl Fn() + Send + 'static) {
    let weak = Arc::downgrade(&event);
    drop(event);
    let spawn = std::thread::Builder::new()
        .name("too-desktop-activate".to_string())
        .spawn(move || loop {
            let Some(event) = weak.upgrade() else {
                return;
            };
            let signaled = event.wait(ACTIVATION_WATCH_INTERVAL);
            if signaled {
                event.requested.store(true, Ordering::SeqCst);
                wake();
            }
        });
    if let Err(error) = spawn {
        eprintln!("[single-instance] 激活事件监听线程启动失败（仍按 PID 直接激活）: {error}");
    }
}

/// 非 Windows：没有激活事件监听。
#[cfg(not(windows))]
pub fn spawn_activation_watcher(_event: Arc<ActivationEvent>, _wake: impl Fn() + Send + 'static) {}

/// 单实例获取结果。
pub enum AcquireOutcome {
    /// 本次是首个实例，继续启动（guard 要活到进程退出）。
    Primary(SingleInstance),
    /// 已有实例：已按 PID 身份尝试激活，本进程应立即以退出码 0 退出。
    AlreadyRunning {
        /// 被置前的窗口句柄；找不到窗口时 `None`（仍退出，避免双开）。
        window: Option<isize>,
        /// `instance.pid` 里有效的目标 PID（记录缺失/失效时 `None`）。
        pid: Option<u32>,
        /// 是否成功向命名激活事件发信号（首个实例的 `logic()` 会恢复窗口）。
        event_signaled: bool,
        /// 诊断原因（缺失/失效/未找到窗口）。
        note: &'static str,
    },
    /// 互斥体不可用（权限等）：记录诊断后按多开放行，产品功能不受影响。
    Unavailable(String),
}

/// 获取单实例锁；已有实例时按 **PID 身份**激活它的主窗口。
///
/// Windows 实现：`CreateMutexW` 的名字带产品名（[`MUTEX_NAME`]），
/// `ERROR_ALREADY_EXISTS` 即第二实例。第二实例关闭自己拿到的句柄后：
///
/// 1. 读 `<数据目录>/instance.pid`（PID + 进程创建时间）；
/// 2. 缺失/无效/进程不存在/创建时间不符 → **安静退出**，绝不按标题全局查找；
/// 3. 有效 → 向命名事件发信号（备选），再 `EnumWindows` +
///    `GetWindowThreadProcessId` 只在该 PID 的窗口里找主窗口 →
///    `ShowWindow(SW_RESTORE)` + `SetForegroundWindow`。
pub fn acquire_single_instance() -> AcquireOutcome {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
        use windows_sys::Win32::System::Threading::CreateMutexW;

        let name = to_wide(MUTEX_NAME);
        // SAFETY: name 是 NUL 结尾 UTF-16；null 安全属性 = 默认 DACL。
        let handle = unsafe { CreateMutexW(std::ptr::null(), MUTEX_INITIAL_OWNER, name.as_ptr()) };
        // GetLastError 必须紧跟 CreateMutexW（其它调用可能覆盖）。
        let last_error = unsafe { GetLastError() };
        if handle.is_null() {
            return AcquireOutcome::Unavailable(format!(
                "CreateMutexW({MUTEX_NAME}) 失败: Win32 错误 {last_error}"
            ));
        }
        if last_error == ERROR_ALREADY_EXISTS {
            // 第二实例不持有锁；关闭自己打开的句柄后按 PID 身份激活首个实例。
            // SAFETY: handle 由本次 CreateMutexW 返回，尚未交给任何结构。
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(handle);
            }
            return activate_primary_instance();
        }
        // primary：先建命名事件（第二实例可能马上发信号），再写 PID 身份记录。
        let activation = match ActivationEvent::create() {
            Ok(event) => Some(event),
            Err(error) => {
                eprintln!("[single-instance] 命名激活事件创建失败（按 PID 激活仍可用）: {error}");
                None
            }
        };
        let pid_path = match write_instance_file(&crate::logic::models::data_dir()) {
            Ok(path) => Some(path),
            Err(error) => {
                eprintln!(
                    "[single-instance] 写入 {} 失败（二次启动将安静退出，不按标题误激活）: {error}",
                    INSTANCE_FILE_NAME
                );
                None
            }
        };
        AcquireOutcome::Primary(SingleInstance {
            handle,
            pid_path,
            activation,
        })
    }
    #[cfg(not(windows))]
    {
        AcquireOutcome::Primary(SingleInstance)
    }
}

/// 第二实例：读 PID 身份记录 → 决策 → 发事件信号 → 按 PID 找窗口并置前。
#[cfg(windows)]
fn activate_primary_instance() -> AcquireOutcome {
    let path = instance_file_path(&crate::logic::models::data_dir());
    let text = std::fs::read_to_string(&path).ok();
    let decision = activation_decision(text.as_deref(), process_identity_matches);

    // 先发命名事件：首个实例的监听线程会 request_repaint，由 `logic()` 恢复窗口。
    // 事件不存在（旧版本/未建好）时最多等 EVENT_SIGNAL_TIMEOUT，不阻塞退出太久。
    let event_signaled = signal_activation_event(EVENT_SIGNAL_TIMEOUT);

    match decision {
        ActivationDecision::ByPid { pid, .. } => {
            let window = activate_window_by_pid(pid);
            let note = if window.is_some() {
                "已按进程身份激活已有窗口"
            } else {
                "PID 身份有效，但未在该进程找到可激活的主窗口"
            };
            AcquireOutcome::AlreadyRunning {
                window,
                pid: Some(pid),
                event_signaled,
                note,
            }
        }
        ActivationDecision::SilentExit { reason } => {
            eprintln!("[single-instance] {reason}；第二实例安静退出（不按窗口标题查找）");
            AcquireOutcome::AlreadyRunning {
                window: None,
                pid: None,
                event_signaled,
                note: reason,
            }
        }
    }
}

/// 当前进程创建时间（Windows FILETIME，100ns）。
#[cfg(windows)]
fn current_process_started_at() -> Option<u64> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    let mut creation: FILETIME = unsafe { std::mem::zeroed() };
    let mut exit: FILETIME = unsafe { std::mem::zeroed() };
    let mut kernel: FILETIME = unsafe { std::mem::zeroed() };
    let mut user: FILETIME = unsafe { std::mem::zeroed() };
    // SAFETY: 当前进程伪句柄无需关闭；四个 FILETIME 出参由系统写满。
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    };
    (ok != 0).then(|| ((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64)
}

/// 写 `<数据目录>/instance.pid`（先写临时文件再 rename，第二实例不会读到半截记录）。
#[cfg(windows)]
fn write_instance_file(data_dir: &Path) -> std::io::Result<PathBuf> {
    let path = instance_file_path(data_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let body = format_instance_record(std::process::id(), current_process_started_at());
    let temp = path.with_extension("pid.tmp");
    std::fs::write(&temp, body)?;
    std::fs::rename(&temp, &path)?;
    Ok(path)
}

/// 只删除确属本进程的 PID 记录（防止误删新实例刚写入的记录）。
#[cfg(windows)]
fn remove_instance_file_if_ours(path: &Path) {
    let ours = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| parse_instance_record(&text))
        .is_some_and(|record| record.pid == std::process::id());
    if !ours {
        return;
    }
    if let Err(error) = std::fs::remove_file(path) {
        eprintln!("[single-instance] 删除 {} 失败: {error}", path.display());
    }
}

/// 进程身份核对：`OpenProcess` 能打开、仍在运行，且（有记录时）创建时间一致。
///
/// 创建时间比较防止 PID 复用：仅 PID 相同的**另一个程序**不会被当成首个实例。
#[cfg(windows)]
fn process_identity_matches(record: &InstanceRecord) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    // SAFETY: OpenProcess 只读查询；进程不存在返回 NULL。
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, record.pid) };
    if handle.is_null() {
        return false;
    }
    let mut exit_code: u32 = 0;
    let alive = unsafe { GetExitCodeProcess(handle, &mut exit_code) } != 0
        && exit_code == STILL_ACTIVE as u32;
    let same_creation = record.started_at.is_none_or(|started| {
        let mut creation: FILETIME = unsafe { std::mem::zeroed() };
        let mut exit: FILETIME = unsafe { std::mem::zeroed() };
        let mut kernel: FILETIME = unsafe { std::mem::zeroed() };
        let mut user: FILETIME = unsafe { std::mem::zeroed() };
        let ok =
            unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) };
        ok != 0
            && (((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64) == started
    });
    // SAFETY: handle 由本次 OpenProcess 返回，尚未交给任何结构。
    unsafe {
        CloseHandle(handle);
    }
    alive && same_creation
}

/// 向命名激活事件发信号；事件还没创建好时在 `timeout` 内重试。
#[cfg(windows)]
fn signal_activation_event(timeout: Duration) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};

    let name = to_wide(ACTIVATE_EVENT_NAME);
    let deadline = Instant::now() + timeout;
    loop {
        // SAFETY: name 是 NUL 结尾 UTF-16；只需 SetEvent 权限。
        let handle = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
        if !handle.is_null() {
            let signaled = unsafe { SetEvent(handle) } != 0;
            // SAFETY: handle 由本次 OpenEventW 返回。
            unsafe {
                CloseHandle(handle);
            }
            eprintln!(
                "[single-instance] 已向激活事件 {} 发信号: {signaled}",
                ACTIVATE_EVENT_NAME
            );
            return signaled;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(ACTIVATE_RETRY);
    }
}

/// 只枚举**目标 PID** 的顶层窗口并置前；最多等 [`ACTIVATE_TIMEOUT`]。
///
/// 目标 PID 的首个实例可能还在建窗，故按 [`ACTIVATE_RETRY`] 重试；绝不再按标题
/// 全局 `FindWindowW`（会命中 Electron 原版等同名窗口）。
#[cfg(windows)]
fn activate_window_by_pid(pid: u32) -> Option<isize> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    let deadline = Instant::now() + ACTIVATE_TIMEOUT;
    loop {
        let candidates = enumerate_top_level_windows();
        if let Some(hwnd) = select_activation_window(&candidates, pid) {
            // SAFETY: hwnd 来自 EnumWindows + 目标 PID 过滤；
            // SW_RESTORE 同时覆盖最小化与隐藏到托盘的窗口，随后按上游 main.focus() 置前。
            let previous_visible = unsafe { ShowWindow(hwnd as _, SW_RESTORE) };
            let foreground = unsafe { SetForegroundWindow(hwnd as _) };
            eprintln!(
                "[single-instance] 已按进程身份激活已有窗口 hwnd=0x{:x} pid={pid} 之前可见={} 置前成功={}",
                hwnd as usize, previous_visible, foreground
            );
            return Some(hwnd);
        }
        if Instant::now() >= deadline {
            eprintln!(
                "[single-instance] PID {pid} 身份有效，但 {}ms 内未找到该进程的主窗口",
                ACTIVATE_TIMEOUT.as_millis()
            );
            return None;
        }
        std::thread::sleep(ACTIVATE_RETRY);
    }
}

/// 采集所有顶层窗口（`EnumWindows`），供 [`select_activation_window`] 纯逻辑筛选。
#[cfg(windows)]
fn enumerate_top_level_windows() -> Vec<WindowCandidate> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, TRUE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
        IsWindowVisible,
    };

    // SAFETY: lparam 是调用方传入的 &mut Vec<WindowCandidate>；EnumWindows 同步枚举，
    // 回调返回 TRUE 继续。
    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let out = unsafe { &mut *(lparam as *mut Vec<WindowCandidate>) };
        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        let visible = unsafe { IsWindowVisible(hwnd) } != 0;
        let length = unsafe { GetWindowTextLengthW(hwnd) };
        let title = if length > 0 {
            let mut buffer = vec![0u16; length as usize + 1];
            let written = unsafe { GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
            if written > 0 {
                String::from_utf16_lossy(&buffer[..written as usize])
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        let area = if unsafe { GetWindowRect(hwnd, &mut rect) } != 0 {
            let width = rect.right.saturating_sub(rect.left).max(0) as i64;
            let height = rect.bottom.saturating_sub(rect.top).max(0) as i64;
            width * height
        } else {
            0
        };
        out.push(WindowCandidate {
            hwnd: hwnd as isize,
            pid,
            visible,
            title,
            area,
        });
        TRUE
    }

    let mut windows = Vec::new();
    // SAFETY: 回调与 Vec 在同步枚举期间有效。
    unsafe {
        EnumWindows(Some(collect), &mut windows as *mut _ as LPARAM);
    }
    windows
}

// ---------------------------------------------------------------------------
// Windows 窗口几何 / 显示器枚举
// ---------------------------------------------------------------------------

/// 当前窗口探针结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowProbe {
    /// `GetWindowRect` 外框（最大化时是最大化外框）。
    pub bounds: WindowBounds,
    /// `IsZoomed`。
    pub maximized: bool,
    /// `IsIconic`。
    pub minimized: bool,
}

/// 从 winit 窗口取 Win32 `HWND`。
#[cfg(windows)]
pub fn hwnd_of(window: &winit::window::Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

/// 非 Windows：没有 Win32 句柄。
#[cfg(not(windows))]
pub fn hwnd_of(_window: &winit::window::Window) -> Option<isize> {
    None
}

/// 读当前窗口外框与最大化/最小化状态（物理像素）。
#[cfg(windows)]
pub fn probe_window(hwnd: isize) -> Option<WindowProbe> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsZoomed};

    // SAFETY: RECT 是 Win32 出参，GetWindowRect 会写满结构体。
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetWindowRect(hwnd as _, &mut rect) } == 0 {
        return None;
    }
    let width = rect.right.checked_sub(rect.left)?;
    let height = rect.bottom.checked_sub(rect.top)?;
    if width <= 0 || height <= 0 {
        return None;
    }
    let maximized = unsafe { IsZoomed(hwnd as _) } != 0;
    Some(WindowProbe {
        bounds: WindowBounds::new(rect.left, rect.top, width as u32, height as u32, maximized),
        maximized,
        minimized: unsafe { IsIconic(hwnd as _) } != 0,
    })
}

/// 非 Windows：没有 Win32 外框。
#[cfg(not(windows))]
pub fn probe_window(_hwnd: isize) -> Option<WindowProbe> {
    None
}

/// 应用保存的窗口外框：先还原（若当前最大化），`SetWindowPos` 到目标外框，
/// 需要时再最大化。坐标/尺寸都是物理像素，跨混合 DPI 屏幕不需要换算。
#[cfg(windows)]
pub fn apply_window_bounds(hwnd: isize, bounds: WindowBounds) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsZoomed, SetWindowPos, ShowWindow, HWND_TOP, SWP_NOACTIVATE, SWP_NOZORDER, SW_MAXIMIZE,
        SW_RESTORE,
    };

    // SAFETY: hwnd 是当前进程主窗口；SetWindowPos/ShowWindow 均在 UI 线程调用。
    unsafe {
        if IsZoomed(hwnd as _) != 0 {
            ShowWindow(hwnd as _, SW_RESTORE);
        }
        let moved = SetWindowPos(
            hwnd as _,
            HWND_TOP,
            bounds.x,
            bounds.y,
            bounds.width as i32,
            bounds.height as i32,
            SWP_NOZORDER | SWP_NOACTIVATE,
        ) != 0;
        if moved && bounds.maximized {
            ShowWindow(hwnd as _, SW_MAXIMIZE);
        }
        moved
    }
}

/// 非 Windows：无 Win32 窗口。
#[cfg(not(windows))]
pub fn apply_window_bounds(_hwnd: isize, _bounds: WindowBounds) -> bool {
    false
}

/// 枚举当前显示器的**工作区**（`rcWork`，已扣除任务栏），物理像素；
/// 主屏由 `MONITORINFOF_PRIMARY` 标记，找不到时退回第一块屏。
#[cfg(windows)]
pub fn current_screens() -> ScreenLayout {
    use windows_sys::Win32::Foundation::{BOOL, LPARAM, RECT, TRUE};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

    struct Collector {
        monitors: Vec<ScreenRect>,
        primary: Option<ScreenRect>,
    }

    // SAFETY: lparam 是调用方传入的 &mut Collector；EnumDisplayMonitors 同步枚举，
    // 回调返回 TRUE 继续。MONITORINFO 以 cbSize 初始化后由系统写入。
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let collector = unsafe { &mut *(lparam as *mut Collector) };
        let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
            return TRUE;
        }
        let work = ScreenRect::new(
            info.rcWork.left,
            info.rcWork.top,
            info.rcWork.right - info.rcWork.left,
            info.rcWork.bottom - info.rcWork.top,
        );
        if info.dwFlags & MONITORINFOF_PRIMARY != 0 {
            collector.primary = Some(work);
        }
        collector.monitors.push(work);
        TRUE
    }

    let mut collector = Collector {
        monitors: Vec::new(),
        primary: None,
    };
    // SAFETY: hdc/裁剪矩形为 null = 枚举全部显示器；collector 指针在调用期间有效。
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(collect),
            &mut collector as *mut _ as LPARAM,
        );
    }
    let primary = collector
        .primary
        .or_else(|| collector.monitors.first().copied())
        .unwrap_or_else(|| ScreenRect::new(0, 0, 1920, 1080));
    ScreenLayout::new(primary, collector.monitors)
}

/// 非 Windows：没有 Win32 显示器枚举，给一份 1920×1080 的占位布局。
#[cfg(not(windows))]
pub fn current_screens() -> ScreenLayout {
    ScreenLayout::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::store::StoreOptions;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    fn single_screen_layout() -> ScreenLayout {
        ScreenLayout::new(
            ScreenRect::new(0, 0, 1920, 1080),
            vec![ScreenRect::new(0, 0, 1920, 1080)],
        )
    }

    fn left_secondary_layout() -> ScreenLayout {
        let primary = ScreenRect::new(0, 0, 1920, 1080);
        ScreenLayout::new(
            primary,
            vec![primary, ScreenRect::new(-1920, 0, 1920, 1080)],
        )
    }

    fn normal_bounds() -> WindowBounds {
        WindowBounds::new(100, 80, 1600, 1000, false)
    }

    // ------------------------------------------------------------------
    // 单实例命名/参数
    // ------------------------------------------------------------------

    #[test]
    fn mutex_name_is_session_local_and_contains_product_name() {
        let name = mutex_name(PRODUCT_NAME);
        assert_eq!(name, MUTEX_NAME);
        assert!(
            name.starts_with("Local\\"),
            "互斥体必须在当前登录会话: {name}"
        );
        assert!(name.contains(PRODUCT_NAME));
        assert!(
            name.is_ascii(),
            "互斥体名只用 ASCII（CreateMutexW 参数稳定）: {name}"
        );
        // 除 Local\ 命名空间前缀外不再有反斜杠（避免意外的目录命名空间）。
        assert_eq!(name.matches('\\').count(), 1, "只允许 Local\\ 前缀: {name}");
    }

    #[test]
    fn wide_string_is_nul_terminated() {
        let wide = to_wide(WINDOW_TITLE);
        assert_eq!(wide.len(), WINDOW_TITLE.chars().count() + 1);
        assert_eq!(wide.last().copied(), Some(0));
        assert!(!wide[..wide.len() - 1].contains(&0), "正文不能有内嵌 NUL");
        // 与 CreateMutexW 使用同一份名称参数。
        let mutex = to_wide(MUTEX_NAME);
        assert_eq!(mutex.last().copied(), Some(0));
        assert!(!mutex[..mutex.len() - 1].contains(&0));
    }

    #[test]
    fn mutex_does_not_take_initial_ownership() {
        // 只关心「对象是否存在」；不占用所有权 => 不需要 ReleaseMutex。
        assert_eq!(MUTEX_INITIAL_OWNER, 0);
        assert!(ACTIVATE_TIMEOUT > ACTIVATE_RETRY);
        assert!(ACTIVATE_RETRY > Duration::ZERO);
    }

    #[test]
    fn interactive_mode_enforces_single_instance() {
        assert!(should_enforce_single_instance(&[]));
        assert!(should_enforce_single_instance(&args(&["--screen", "chat"])));
        assert!(should_enforce_single_instance(&args(&[
            "--theme",
            "docs/theme.json"
        ])));
    }

    #[test]
    fn one_shot_modes_are_exempt_from_single_instance() {
        for flag in ONE_SHOT_FLAGS {
            assert!(
                !should_enforce_single_instance(&args(&[flag])),
                "一次性模式 {flag} 必须允许并发"
            );
            assert!(
                !should_enforce_single_instance(&args(&["--screen", "chat", flag, "out.png"])),
                "带其它参数时 {flag} 仍必须豁免"
            );
        }
        // 验收管线常见组合。
        assert!(!should_enforce_single_instance(&args(&[
            "--skia-screen",
            "out/chat.png",
            "--screen",
            "chat"
        ])));
        assert!(!should_enforce_single_instance(&args(&[
            "--screenshot",
            "out/shot.png",
            "--theme",
            "docs/theme.json"
        ])));
    }

    // ------------------------------------------------------------------
    // 单实例 PID 身份（P1-1：不按窗口标题全局匹配）
    // ------------------------------------------------------------------

    #[test]
    fn instance_record_round_trips_and_rejects_invalid_text() {
        let path = instance_file_path(Path::new(r"C:\data\TooDesktop"));
        assert_eq!(path, PathBuf::from(r"C:\data\TooDesktop\instance.pid"));
        assert_eq!(INSTANCE_FILE_NAME, "instance.pid");

        let body = format_instance_record(4242, Some(133_700_000_000_000_000));
        assert_eq!(
            body, "pid=4242\nstarted=133700000000000000\n",
            "记录格式要稳定（版本化文件名）"
        );
        assert_eq!(
            parse_instance_record(&body),
            Some(InstanceRecord {
                pid: 4242,
                started_at: Some(133_700_000_000_000_000),
            })
        );
        // CRLF / 空白 / 注释 / 字段顺序 / 旧格式裸 PID。
        assert_eq!(
            parse_instance_record("  # instance\r\npid= 7 \r\nstarted=9\r\n"),
            Some(InstanceRecord {
                pid: 7,
                started_at: Some(9)
            })
        );
        assert_eq!(
            parse_instance_record("1234\n"),
            Some(InstanceRecord {
                pid: 1234,
                started_at: None
            }),
            "旧记录只有 PID 时仍可做存活校验"
        );
        for invalid in ["", "0", "pid=0", "pid=abc", "abc", "started=5"] {
            assert_eq!(
                parse_instance_record(invalid),
                None,
                "无效记录: {invalid:?}"
            );
        }
    }

    #[test]
    fn activation_decision_never_falls_back_to_window_title() {
        // 记录缺失：安静退出，不按标题找 TooDesktop。
        assert_eq!(
            activation_decision(None, |_| true),
            ActivationDecision::SilentExit {
                reason: "instance.pid 缺失或内容无效"
            }
        );
        // 记录损坏：同上。
        assert_eq!(
            activation_decision(Some("garbage"), |_| true),
            ActivationDecision::SilentExit {
                reason: "instance.pid 缺失或内容无效"
            }
        );
        // PID 记录有效但进程已不存在 / 创建时间不符（PID 复用）：安静退出。
        let stale = format_instance_record(999_999, Some(1));
        assert_eq!(
            activation_decision(Some(&stale), |_| false),
            ActivationDecision::SilentExit {
                reason: "instance.pid 对应的进程已不存在或身份不符（PID 可能被复用）"
            }
        );
        // 有效身份：只带 PID + 创建时间，不存在任何「按标题」的分支。
        let live = format_instance_record(4242, Some(77));
        assert_eq!(
            activation_decision(Some(&live), |record| {
                assert_eq!(record.pid, 4242);
                assert_eq!(record.started_at, Some(77));
                true
            }),
            ActivationDecision::ByPid {
                pid: 4242,
                started_at: Some(77)
            }
        );
    }

    fn candidate(hwnd: isize, pid: u32, visible: bool, title: &str, area: i64) -> WindowCandidate {
        WindowCandidate {
            hwnd,
            pid,
            visible,
            title: title.to_string(),
            area,
        }
    }

    #[test]
    fn activation_window_is_scoped_to_target_pid() {
        // 另一个进程的同标题窗口（例如 Electron 原版？）绝不能被选中。
        let foreign = vec![candidate(0x100, 111, true, WINDOW_TITLE, 10_000_000)];
        assert_eq!(
            select_activation_window(&foreign, 222),
            None,
            "只允许目标 PID；不得按标题跨进程匹配"
        );
        // 自己的 PID：同标题的隐藏窗口（托盘隐藏）也能恢复。
        let own = vec![
            candidate(0x100, 111, true, WINDOW_TITLE, 10_000_000),
            candidate(0x200, 222, true, WINDOW_TITLE, 1_000),
            candidate(0x201, 222, false, WINDOW_TITLE, 2_000),
        ];
        assert_eq!(select_activation_window(&own, 222), Some(0x200));
        let hidden_only = vec![candidate(0x201, 222, false, WINDOW_TITLE, 2_000)];
        assert_eq!(
            select_activation_window(&hidden_only, 222),
            Some(0x201),
            "隐藏到托盘的主窗口仍应被二次启动唤醒"
        );
        // 标题读取失败时，目标 PID 内最大可见窗口兜底；无 PID 的记录不匹配。
        let untitled = vec![
            candidate(0x300, 222, true, "", 500),
            candidate(0x301, 222, true, "", 900),
            candidate(0x302, 222, false, "", 9_999),
        ];
        assert_eq!(select_activation_window(&untitled, 222), Some(0x301));
        assert_eq!(select_activation_window(&untitled, 0), None);
        // 隐藏消息窗口（托盘内部）无标题且不可见时不能被当成主窗口。
        let tray_only = vec![candidate(0x400, 222, false, "", 0)];
        assert_eq!(select_activation_window(&tray_only, 222), None);
    }

    #[test]
    fn activation_event_name_is_session_local_and_versioned() {
        assert_eq!(ACTIVATE_EVENT_NAME, "Local\\TooDesktop.Activate.v1");
        assert!(ACTIVATE_EVENT_NAME.starts_with("Local\\"));
        assert!(ACTIVATE_EVENT_NAME.is_ascii());
        assert_eq!(
            ACTIVATE_EVENT_NAME.matches('\\').count(),
            1,
            "只允许 Local\\ 命名空间前缀"
        );
        assert!(ACTIVATION_WATCH_INTERVAL > Duration::ZERO);
        assert!(EVENT_SIGNAL_TIMEOUT > ACTIVATION_WATCH_INTERVAL);
    }

    #[cfg(windows)]
    #[test]
    fn instance_pid_file_round_trips_and_is_cleaned_up_safely() {
        let root = temp_store_root("pid-file");
        let path = write_instance_file(&root).expect("写 instance.pid");
        let record =
            parse_instance_record(&std::fs::read_to_string(&path).expect("读 instance.pid"))
                .expect("记录应可解析");
        assert_eq!(record.pid, std::process::id());
        assert_eq!(record.started_at, current_process_started_at());

        // 退出钩子显式清理：属于本进程的记录被删除。
        remove_instance_file_if_ours(&path);
        assert!(!path.exists(), "正常退出后不应留下 instance.pid");

        // 其它进程的记录不能被误删（避免新实例刚写入就被旧的退出流程删掉）。
        std::fs::write(
            &path,
            format_instance_record(std::process::id().wrapping_add(1), None),
        )
        .expect("写入外来记录");
        remove_instance_file_if_ours(&path);
        assert!(path.exists(), "不能删除其它进程的 PID 记录");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tray_self_check_retries_before_declaring_unavailable() {
        assert_eq!(tray_check(true, 1), TrayCheck::Ready);
        assert_eq!(tray_check(true, TRAY_CHECK_ATTEMPTS), TrayCheck::Ready);
        assert_eq!(tray_check(false, 1), TrayCheck::Retry);
        assert_eq!(tray_check(false, 2), TrayCheck::Retry);
        assert_eq!(
            tray_check(false, TRAY_CHECK_ATTEMPTS),
            TrayCheck::Unavailable,
            "首次 + 2 次重试（250ms 间隔）后才定案"
        );
        assert!(TRAY_RECHECK_INTERVAL >= Duration::from_millis(250));
    }

    // ------------------------------------------------------------------
    // 关闭策略
    // ------------------------------------------------------------------

    #[test]
    fn close_hides_only_when_tray_is_available() {
        assert_eq!(
            close_action(TrayAvailability::Ready),
            CloseAction::HideToTray
        );
        // 创建成功但自检尚未完成：乐观按可用处理（≤500ms 窗口期）。
        assert_eq!(
            close_action(TrayAvailability::Pending),
            CloseAction::HideToTray
        );
        assert_eq!(close_action(TrayAvailability::Missing), CloseAction::Exit);
        assert_eq!(
            close_action(TrayAvailability::Unavailable),
            CloseAction::Exit
        );
    }

    #[test]
    fn tray_availability_predicate_matches_close_policy() {
        for tray in [
            TrayAvailability::Missing,
            TrayAvailability::Pending,
            TrayAvailability::Ready,
            TrayAvailability::Unavailable,
        ] {
            assert_eq!(
                close_action(tray),
                if tray.is_available() {
                    CloseAction::HideToTray
                } else {
                    CloseAction::Exit
                }
            );
        }
    }

    // ------------------------------------------------------------------
    // 窗口边界校验
    // ------------------------------------------------------------------

    #[test]
    fn no_saved_state_means_default_startup_size() {
        assert_eq!(
            resolve_restore(None, &single_screen_layout(), (1600, 1000)),
            None
        );
    }

    #[test]
    fn valid_bounds_on_single_screen_are_restored() {
        let plan = resolve_restore(Some(normal_bounds()), &single_screen_layout(), (1600, 1000))
            .expect("有保存状态就有计划");
        assert_eq!(plan, RestorePlan::Restore(normal_bounds()));
        assert!(!plan.is_fallback());
        assert_eq!(plan.bounds(), normal_bounds());
    }

    #[test]
    fn negative_coordinates_on_secondary_screen_are_valid() {
        let saved = WindowBounds::new(-800, 100, 800, 600, false);
        let plan = resolve_restore(Some(saved), &left_secondary_layout(), (1600, 1000))
            .expect("有保存状态就有计划");
        assert_eq!(
            plan,
            RestorePlan::Restore(saved),
            "左侧副屏的负坐标是合法位置"
        );
    }

    #[test]
    fn top_secondary_screen_negative_y_is_valid() {
        let primary = ScreenRect::new(0, 0, 1920, 1080);
        let layout = ScreenLayout::new(
            primary,
            vec![primary, ScreenRect::new(0, -1080, 1920, 1080)],
        );
        let saved = WindowBounds::new(200, -900, 1200, 800, false);
        assert_eq!(
            resolve_restore(Some(saved), &layout, (1600, 1000)),
            Some(RestorePlan::Restore(saved))
        );
    }

    #[test]
    fn removed_screen_falls_back_to_primary_center() {
        // 保存时在左侧副屏（-1500），现在只剩主屏。
        let saved = WindowBounds::new(-1500, 200, 800, 600, false);
        let plan = resolve_restore(Some(saved), &single_screen_layout(), (1600, 1000))
            .expect("有保存状态就有计划");
        let RestorePlan::CenterOnPrimary { bounds, reason } = plan else {
            panic!("屏幕消失必须回退居中: {plan:?}");
        };
        assert_eq!(reason, FallbackReason::ScreenMissing);
        assert_eq!(bounds.width, 800);
        assert_eq!(bounds.height, 600);
        assert_eq!(bounds.maximized, false);
        // 主屏 (0,0,1920,1080) 居中：x=(1920-800)/2=560, y=(1080-600)/2=240。
        assert_eq!((bounds.x, bounds.y), (560, 240));
    }

    #[test]
    fn fully_offscreen_bounds_fall_back_to_primary_center() {
        let saved = WindowBounds::new(5000, 5000, 1200, 800, false);
        let plan = resolve_restore(Some(saved), &single_screen_layout(), (1600, 1000))
            .expect("有保存状态就有计划");
        let RestorePlan::CenterOnPrimary { bounds, reason } = plan else {
            panic!("越界必须回退居中: {plan:?}");
        };
        assert_eq!(reason, FallbackReason::ScreenMissing);
        assert_eq!((bounds.x, bounds.y), (360, 140));
    }

    #[test]
    fn partially_visible_bounds_follow_the_visibility_threshold() {
        let layout = single_screen_layout();
        // 1600×1000 窗口，可见 300×1000 = 18.75% < 25% → 回退。
        let hidden = WindowBounds::new(-1300, 100, 1600, 1000, false);
        assert!(resolve_restore(Some(hidden), &layout, (1600, 1000))
            .expect("有计划")
            .is_fallback());
        // 可见 500×1000 = 31.25% ≥ 25% → 按原值恢复（用户仍能抓住标题栏）。
        let visible = WindowBounds::new(-1100, 100, 1600, 1000, false);
        assert_eq!(
            resolve_restore(Some(visible), &layout, (1600, 1000)),
            Some(RestorePlan::Restore(visible))
        );
    }

    #[test]
    fn invalid_sizes_fall_back_with_default_size() {
        for saved in [
            WindowBounds::new(100, 100, 0, 1000, false),
            WindowBounds::new(100, 100, 1600, 0, false),
            WindowBounds::new(100, 100, MIN_WINDOW_WIDTH - 1, 1000, false),
            WindowBounds::new(100, 100, 1600, MIN_WINDOW_HEIGHT - 1, false),
            WindowBounds::new(100, 100, MAX_WINDOW_DIMENSION + 1, 1000, false),
            WindowBounds::new(100, 100, 1600, MAX_WINDOW_DIMENSION + 1, false),
        ] {
            let plan = resolve_restore(Some(saved), &single_screen_layout(), (1600, 1000))
                .expect("有保存状态就有计划");
            let RestorePlan::CenterOnPrimary { bounds, reason } = plan else {
                panic!("尺寸损坏必须回退: {saved:?}");
            };
            assert_eq!(reason, FallbackReason::InvalidSize);
            assert_eq!((bounds.width, bounds.height), (1600, 1000));
            assert_eq!((bounds.x, bounds.y), (160, 40));
        }
    }

    #[test]
    fn fallback_preserves_maximized_flag_and_clamps_to_primary() {
        let saved = WindowBounds::new(9000, 9000, 5000, 4000, true);
        let plan = resolve_restore(Some(saved), &single_screen_layout(), (1600, 1000))
            .expect("有保存状态就有计划");
        let bounds = plan.bounds();
        assert!(plan.is_fallback());
        assert!(bounds.maximized, "回退后仍应按保存的最大化状态启动");
        // 尺寸超过主屏工作区 → 收到主屏 1920×1080，位置居中 (0,0)。
        assert_eq!((bounds.width, bounds.height), (1920, 1080));
        assert_eq!((bounds.x, bounds.y), (0, 0));
    }

    #[test]
    fn fallback_centers_on_negative_origin_primary_screen() {
        let primary = ScreenRect::new(-1920, -200, 1920, 1080);
        let layout = ScreenLayout::new(primary, vec![primary]);
        let plan = resolve_restore(
            Some(WindowBounds::new(5000, 5000, 1000, 800, false)),
            &layout,
            (1600, 1000),
        )
        .expect("有保存状态就有计划");
        let bounds = plan.bounds();
        assert_eq!((bounds.x, bounds.y), (-1460, -60));
    }

    #[test]
    fn spanning_window_uses_visible_area_across_screens() {
        let layout = left_secondary_layout();
        // 横跨副屏与主屏：左半 800 在副屏，右半 800 在主屏。
        let saved = WindowBounds::new(-800, 100, 1600, 900, false);
        assert_eq!(
            resolve_restore(Some(saved), &layout, (1600, 1000)),
            Some(RestorePlan::Restore(saved))
        );
        assert_eq!(layout.visible_area(saved), 1600 * 900);
    }

    // ------------------------------------------------------------------
    // 窗口状态跟踪
    // ------------------------------------------------------------------

    #[test]
    fn tracker_remembers_normal_bounds_while_maximized() {
        let mut tracker = BoundsTracker::default();
        assert_eq!(tracker.state(), None);
        tracker.observe(normal_bounds(), false, false);
        assert_eq!(tracker.state(), Some(normal_bounds()));
        // 最大化：外框变了，但常规值必须保留。
        let maximized_rect = WindowBounds::new(0, 0, 1920, 1080, true);
        tracker.observe(maximized_rect, true, false);
        assert_eq!(
            tracker.state(),
            Some(WindowBounds {
                maximized: true,
                ..normal_bounds()
            })
        );
        // 还原：更新常规值。
        let restored = WindowBounds::new(200, 120, 1500, 900, false);
        tracker.observe(restored, false, false);
        assert_eq!(tracker.state(), Some(restored));
    }

    #[test]
    fn tracker_ignores_minimized_frames() {
        let mut tracker = BoundsTracker::default();
        tracker.observe(normal_bounds(), false, false);
        // 最大化后最小化：IsZoomed 在最小化帧不可靠，不能把最大化标志清掉。
        tracker.observe(WindowBounds::new(0, 0, 1920, 1080, true), true, false);
        tracker.observe(
            WindowBounds::new(-32000, -32000, 160, 40, false),
            false,
            true,
        );
        assert!(tracker.maximized());
        assert_eq!(tracker.normal(), Some(normal_bounds()));
        assert_eq!(
            tracker.state(),
            Some(WindowBounds {
                maximized: true,
                ..normal_bounds()
            })
        );
    }

    #[test]
    fn tracker_seed_uses_saved_normal_bounds() {
        let saved = WindowBounds::new(50, 60, 1400, 900, true);
        let mut tracker = BoundsTracker::default();
        tracker.seed(saved);
        assert_eq!(
            tracker.normal(),
            Some(WindowBounds::new(50, 60, 1400, 900, false))
        );
        assert_eq!(tracker.state(), Some(saved));
    }

    // ------------------------------------------------------------------
    // Store 持久化（不 spawn、不建窗口）
    // ------------------------------------------------------------------

    fn temp_store_root(tag: &str) -> PathBuf {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("window-state-tests")
            .join(format!(
                "{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::SeqCst)
            ));
        std::fs::create_dir_all(&root).expect("创建测试数据目录");
        root
    }

    #[test]
    fn bounds_round_trip_through_store_meta() {
        let root = temp_store_root("round-trip");
        let store = Store::open_with(&root, StoreOptions::primary()).expect("打开测试 Store");
        assert_eq!(load_bounds(&store).expect("读缺失键"), None);
        store.meta_set("keep-me", "1").expect("写无关键");
        let bounds = WindowBounds::new(-800, 100, 1600, 1000, true);
        save_bounds(&store, &bounds).expect("写窗口状态");
        assert_eq!(load_bounds(&store).expect("读回窗口状态"), Some(bounds));
        assert_eq!(
            store.meta_get(WINDOW_BOUNDS_KEY).expect("读原始 JSON"),
            Some(serde_json::to_string(&bounds).expect("序列化窗口状态"))
        );
        assert_eq!(
            store.meta_get("keep-me").expect("读无关键").as_deref(),
            Some("1"),
            "写窗口状态不能删除其它 meta 键"
        );
        drop(store);

        let reopened =
            Store::open_with(&root, StoreOptions::primary()).expect("重新打开测试 Store");
        assert_eq!(
            load_bounds(&reopened).expect("重启后读窗口状态"),
            Some(bounds)
        );
        drop(reopened);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_bounds_json_is_reported_not_silently_defaulted() {
        let root = temp_store_root("corrupt");
        let store = Store::open_with(&root, StoreOptions::primary()).expect("打开测试 Store");
        store
            .meta_set(WINDOW_BOUNDS_KEY, "{ not-json")
            .expect("写入损坏状态");
        let error = load_bounds(&store).expect_err("损坏 JSON 必须报错");
        assert!(
            error.contains(WINDOW_BOUNDS_KEY),
            "错误信息要能定位键: {error}"
        );
        drop(store);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn bounds_json_shape_is_versioned_and_stable() {
        assert_eq!(WINDOW_BOUNDS_KEY, "window-bounds:v1");
        let bounds = WindowBounds::new(-800, 100, 1600, 1000, true);
        let json = serde_json::to_value(bounds).expect("序列化窗口状态");
        assert_eq!(json["x"], -800);
        assert_eq!(json["y"], 100);
        assert_eq!(json["width"], 1600);
        assert_eq!(json["height"], 1000);
        assert_eq!(json["maximized"], true);
        // 前向兼容：旧状态缺 maximized 时按 false 读。
        let without_flag: WindowBounds =
            serde_json::from_str(r#"{"x":10,"y":20,"width":800,"height":600}"#)
                .expect("旧状态可读");
        assert!(!without_flag.maximized);
    }

    #[test]
    fn screen_layout_default_is_a_sane_single_primary() {
        let layout = ScreenLayout::default();
        assert_eq!(layout.primary, ScreenRect::new(0, 0, 1920, 1080));
        assert_eq!(layout.monitors, vec![layout.primary]);
        assert_eq!(
            layout.center_window((1600, 1000), false),
            WindowBounds::new(160, 40, 1600, 1000, false)
        );
    }
}
