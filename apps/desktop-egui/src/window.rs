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
//!    一次性模式判定、屏幕布局与保存边界校验、关闭策略、窗口状态序列化；
//! 2. **Windows 系统调用封装**：命名互斥体、`FindWindowW`/`ShowWindow`/
//!    `SetForegroundWindow`、显示器工作区枚举、外框读写。
//!
//! 窗口状态存 Store 的 `meta['window-bounds:v1']`（与 `settings` 等键并列，
//! 其它键原样保留）；坐标/尺寸统一为**物理像素**，与 Win32 `GetWindowRect`
//! 和显示器工作区一致，不受采集机 DPI/缩放影响。

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::logic::store::Store;

/// 产品名（互斥体名、窗口标题与上游一致）。
pub const PRODUCT_NAME: &str = "TooDesktop";
/// 主窗口标题（`ViewportBuilder::with_title("TooDesktop")`）。
pub const WINDOW_TITLE: &str = "TooDesktop";
/// 单实例命名互斥体：`Local\` 命名空间 = 当前登录会话（与 Electron 单实例锁同范围）。
pub const MUTEX_NAME: &str = "Local\\TooDesktop.SingleInstance.v1";
/// Store meta 键：窗口常规外框 + 最大化标志（v1）。
pub const WINDOW_BOUNDS_KEY: &str = "window-bounds:v1";
/// 无保存状态时的默认窗口外框尺寸（与 `native_options` 的 1600×1000 一致）。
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
/// `CreateMutexW` 的 `bInitialOwner`（0 = 不占用所有权；只关心对象是否存在）。
pub const MUTEX_INITIAL_OWNER: i32 = 0;

/// 一次性/验收模式：短命进程，不受单实例限制（任务要求允许并发运行）。
///
/// 覆盖 `USAGE` 里所有不进入交互事件循环的入口；`--screenshot` 虽然会建窗，
/// 也是渲染若干帧后 `process::exit` 的采集模式，同样豁免。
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

/// 首个实例持有的命名互斥体句柄；进程存活期间保持打开，`Drop` 关闭。
#[cfg(windows)]
pub struct SingleInstance {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
impl Drop for SingleInstance {
    fn drop(&mut self) {
        // SAFETY: 句柄来自本结构独占的 CreateMutexW，CloseHandle 只调用一次。
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

/// 非 Windows：没有命名互斥体实现，单实例不生效（产品当前只发布 Windows）。
#[cfg(not(windows))]
pub struct SingleInstance;

/// 单实例获取结果。
pub enum AcquireOutcome {
    /// 本次是首个实例，继续启动（guard 要活到进程退出）。
    Primary(SingleInstance),
    /// 已有实例：已尝试把它的窗口置前，本进程应立即以退出码 0 退出。
    AlreadyRunning {
        /// 被置前的窗口句柄；找不到窗口时 `None`（仍退出，避免双开）。
        window: Option<isize>,
    },
    /// 互斥体不可用（权限等）：记录诊断后按多开放行，产品功能不受影响。
    Unavailable(String),
}

/// 获取单实例锁；已有实例时顺便激活它的主窗口。
///
/// Windows 实现：`CreateMutexW` 的名字带产品名（[`MUTEX_NAME`]），
/// `ERROR_ALREADY_EXISTS` 即第二实例。第二实例关闭自己拿到的句柄后，
/// 轮询 `FindWindowW(None, "TooDesktop")`，找到后
/// `ShowWindow(SW_RESTORE)` + `SetForegroundWindow`（任务要求）。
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
            // 第二实例不持有锁；关闭自己打开的句柄后激活首个实例的窗口。
            // SAFETY: handle 由本次 CreateMutexW 返回，尚未交给任何结构。
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(handle);
            }
            let window = activate_existing_window(WINDOW_TITLE);
            return AcquireOutcome::AlreadyRunning { window };
        }
        AcquireOutcome::Primary(SingleInstance { handle })
    }
    #[cfg(not(windows))]
    {
        AcquireOutcome::Primary(SingleInstance)
    }
}

/// 把已有实例的主窗口置前（任务要求：`FindWindowW` / `ShowWindow(SW_RESTORE)` /
/// `SetForegroundWindow`）。
///
/// 首个实例刚启动时窗口可能还没创建：在 [`ACTIVATE_TIMEOUT`] 内每
/// [`ACTIVATE_RETRY`] 重试一次。找不到窗口时也返回 `None`（由调用方决定退出）。
#[cfg(windows)]
pub fn activate_existing_window(title: &str) -> Option<isize> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    let wide_title = to_wide(title);
    let deadline = Instant::now() + ACTIVATE_TIMEOUT;
    loop {
        // SAFETY: 类名为 null（任意类）、标题为 NUL 结尾 UTF-16。
        let hwnd = unsafe { FindWindowW(std::ptr::null(), wide_title.as_ptr()) };
        if !hwnd.is_null() {
            // SAFETY: hwnd 是 FindWindowW 返回的有效顶层窗口句柄；
            // SW_RESTORE 同时处理最小化/隐藏窗口，随后按上游 main.focus() 置前。
            let previous_visible = unsafe { ShowWindow(hwnd, SW_RESTORE) };
            let foreground = unsafe { SetForegroundWindow(hwnd) };
            eprintln!(
                "[single-instance] 已有实例窗口已置前 hwnd=0x{:x} 之前可见={} 置前成功={}",
                hwnd as usize, previous_visible, foreground
            );
            return Some(hwnd as isize);
        }
        if Instant::now() >= deadline {
            eprintln!(
                "[single-instance] 互斥体已被占用，但 {}ms 内未找到标题「{title}」的窗口",
                ACTIVATE_TIMEOUT.as_millis()
            );
            return None;
        }
        std::thread::sleep(ACTIVATE_RETRY);
    }
}

/// 非 Windows：没有 `FindWindowW`，不激活（单实例本身也未启用）。
#[cfg(not(windows))]
pub fn activate_existing_window(_title: &str) -> Option<isize> {
    None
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
    use std::path::PathBuf;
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
