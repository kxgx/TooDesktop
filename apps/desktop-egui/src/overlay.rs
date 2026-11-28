//! P4b：透明覆盖窗口（演出 / 猜拳 / 音乐模式的显示基础）。
//!
//! # 设计
//!
//! - **第二个真实窗口**：用 `winit` 创建无边框、不激活、不占任务栏的第二窗口；窗口线程
//!   拥有自己的消息循环，与主程序的 eframe 窗口互不影响。
//! - **逐像素 alpha**：窗口加 `WS_EX_LAYERED`，每帧用
//!   [`UpdateLayeredWindow`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-updatelayeredwindow)
//!   提交 32 位 BGRA **premultiplied** DIB（`AC_SRC_ALPHA`）。透明区域让桌面/壁纸原样透出；
//!   这是 Windows 上不依赖 DWM 特殊配置、且能直接合成 VP9/VP8/ProRes alpha 的方式。
//! - **渲染**：视频帧用 Skia **raster** surface（`ColorType::BGRA8888` / `AlphaType::Premul`）
//!   绘制——缩放/letterbox/鼠标提示都在 Skia 里完成，随后 `readPixels` 直接写进
//!   `CreateDIBSection` 的像素内存，alpha 全程保留。GPU Ganesh 的
//!   `wrap_backend_render_target` 绑定 GL 帧缓冲，而分层窗口需要 CPU 位图才能提交；取舍
//!   与后续 DComp 路线见 `docs/p4b-events-overlay-report.md`。
//! - **播放驱动**：复用媒体层 [`VideoPlayer`](crate::logic::media::VideoPlayer)；帧时钟、
//!   seek、循环语义与 `--media-demo` 相同。
//! - **点击穿透**：`WS_EX_TRANSPARENT` 开关；运行中可通过
//!   [`OverlayHandle::set_click_through`] 切换（猜拳操作面板需要接收点击，演出默认穿透）。
//! - **多屏物理坐标**：所有矩形都是**物理像素**（winit 在 Windows 启动时把进程设为
//!   Per-Monitor V2 aware）。[`enumerate_monitors`] 给出每个显示器的完整边界与工作区，
//!   [`plan_overlay_rect`] 负责“工作区 / 浮动窗口 / 显式矩形”三种摆放（含负数副屏坐标）。
//!
//! # 测试
//!
//! 默认 `cargo test` 只跑纯函数（矩形/多屏/letterbox/alpha 统计/合成差异）。真开窗口的
//! `#[ignore]` 用例 `overlay_alpha_composites_on_desktop` 会播放 VP9 alpha 视频，截取
//! “覆盖前 / 覆盖后”的桌面区域到 `docs/media-evidence/`，断言透明区域像素不变、视频区域
//! 像素变化，从而验证桌面逐像素 alpha 合成。

#![allow(non_snake_case)]

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::logic::media::{locate_ffmpeg, PlayerOptions, VideoPlayer};

/// 覆盖层视频缩放方式（与 `EventDraft.fit` 同义）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fit {
    /// 完整显示视频，窗口多出来的区域透明。
    Contain,
    /// 铺满窗口，超出部分裁剪。
    Cover,
}

impl Default for Fit {
    fn default() -> Self {
        Self::Contain
    }
}

/// 物理像素矩形（虚拟桌面坐标，可为负；原点在主显示器左上角）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PhysicalRect {
    /// 左边界（物理像素）。
    pub x: i32,
    /// 上边界（物理像素）。
    pub y: i32,
    /// 宽度（物理像素，至少 1）。
    pub width: u32,
    /// 高度（物理像素，至少 1）。
    pub height: u32,
}

impl PhysicalRect {
    /// 构造并规范化宽高（至少 1）。
    pub fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width: width.max(1),
            height: height.max(1),
        }
    }

    /// 右边界（不含）。
    pub fn right(&self) -> i64 {
        self.x as i64 + self.width as i64
    }

    /// 下边界（不含）。
    pub fn bottom(&self) -> i64 {
        self.y as i64 + self.height as i64
    }

    /// 点是否在矩形内（含左/上，不含右/下）。
    pub fn contains(&self, x: i32, y: i32) -> bool {
        (x as i64) >= self.x as i64
            && (x as i64) < self.right()
            && (y as i64) >= self.y as i64
            && (y as i64) < self.bottom()
    }

    /// 与另一个矩形求交；无交集返回 `None`。
    pub fn intersect(&self, other: &Self) -> Option<Self> {
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right <= left as i64 || bottom <= top as i64 {
            return None;
        }
        Some(Self::new(
            left,
            top,
            (right - left as i64) as u32,
            (bottom - top as i64) as u32,
        ))
    }

    /// 把本矩形夹进 `outer`（超出部分裁掉；完全在外时返回 `None`）。
    pub fn clamp_to(&self, outer: &Self) -> Option<Self> {
        self.intersect(outer)
    }

    /// 相对另一个矩形左上角的偏移矩形（覆盖窗口内部坐标）。
    pub fn relative_to(&self, origin: &Self) -> Self {
        Self::new(
            self.x - origin.x,
            self.y - origin.y,
            self.width,
            self.height,
        )
    }
}

/// 一个显示器：[`enumerate_monitors`] 的结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    /// 枚举序号（按虚拟桌面 x/y 排序；`--overlay-screen` 用它）。
    pub index: usize,
    /// `MONITORINFOEXW.szDevice`（例如 `\\.\DISPLAY1`）。
    pub device: String,
    /// 完整显示器边界（物理像素）。
    pub bounds: PhysicalRect,
    /// 工作区（去掉任务栏；物理像素）。
    pub work_area: PhysicalRect,
    /// 是否主显示器。
    pub primary: bool,
}

/// 列出所有显示器（按 x、y 排序，保证跨进程/测试顺序稳定）；不建窗口、不 spawn。
#[cfg(windows)]
pub fn enumerate_monitors() -> Result<Vec<MonitorInfo>, String> {
    win::enumerate_monitors()
}

/// 非 Windows：透明覆盖层不可用。
#[cfg(not(windows))]
pub fn enumerate_monitors() -> Result<Vec<MonitorInfo>, String> {
    Err("透明覆盖层仅支持 Windows".into())
}

/// 虚拟桌面总边界（所有显示器边界的并集；含负数副屏）。
pub fn virtual_desktop_bounds(monitors: &[MonitorInfo]) -> Option<PhysicalRect> {
    let first = monitors.first()?;
    let mut left = first.bounds.x as i64;
    let mut top = first.bounds.y as i64;
    let mut right = first.bounds.right();
    let mut bottom = first.bounds.bottom();
    for monitor in &monitors[1..] {
        left = left.min(monitor.bounds.x as i64);
        top = top.min(monitor.bounds.y as i64);
        right = right.max(monitor.bounds.right());
        bottom = bottom.max(monitor.bounds.bottom());
    }
    Some(PhysicalRect::new(
        left as i32,
        top as i32,
        (right - left) as u32,
        (bottom - top) as u32,
    ))
}

/// 主显示器（没有 `primary` 标记时退回第一个）。
pub fn primary_monitor(monitors: &[MonitorInfo]) -> Option<&MonitorInfo> {
    monitors
        .iter()
        .find(|monitor| monitor.primary)
        .or_else(|| monitors.first())
}

/// 指定物理坐标落在哪个显示器（完整边界；落在缝隙时选最近中心）。
pub fn monitor_at(monitors: &[MonitorInfo], x: i32, y: i32) -> Option<&MonitorInfo> {
    monitors
        .iter()
        .find(|monitor| monitor.bounds.contains(x, y))
        .or_else(|| {
            monitors.iter().min_by_key(|monitor| {
                let cx = monitor.bounds.x as i64 + monitor.bounds.width as i64 / 2;
                let cy = monitor.bounds.y as i64 + monitor.bounds.height as i64 / 2;
                (cx - x as i64).pow(2) + (cy - y as i64).pow(2)
            })
        })
}

/// 浮动窗口的锚点（相对工作区，`margin` 为物理像素）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Anchor {
    /// 居中。
    #[default]
    Center,
    /// 左上。
    TopLeft,
    /// 右上。
    TopRight,
    /// 右下。
    BottomRight,
    /// 左下。
    BottomLeft,
}

/// 覆盖窗口的摆放策略（全部物理像素）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayPlacement {
    /// 覆盖指定显示器的工作区（演出/猜拳的默认全屏覆盖层）。
    WorkArea {
        /// 显示器序号。
        monitor: usize,
    },
    /// 工作区内按视频宽高比缩放的浮动窗口（演示/音乐脉冲用）。
    Floating {
        /// 显示器序号。
        monitor: usize,
        /// 窗口宽度；`None` = 工作区宽度 / 3（夹在 240..960）。
        width: Option<u32>,
        /// 距工作区边缘的物理像素。
        margin: i32,
        /// 锚点。
        anchor: Anchor,
    },
    /// 显式矩形（越界部分夹到虚拟桌面内）。
    Rect(PhysicalRect),
}

/// 计算后的覆盖层布局。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayPlan {
    /// 分层窗口的物理矩形。
    pub window: PhysicalRect,
    /// 视频内容在窗口内的相对矩形（letterbox 后）。
    pub content: PhysicalRect,
    /// 窗口所在显示器。
    pub monitor: MonitorInfo,
    /// 缩放方式。
    pub fit: Fit,
}

/// 按视频尺寸计算窗口矩形与内容矩形。
pub fn plan_overlay_rect(
    monitors: &[MonitorInfo],
    placement: OverlayPlacement,
    video_size: (u32, u32),
    fit: Fit,
) -> Result<OverlayPlan, String> {
    let (video_w, video_h) = (video_size.0.max(1), video_size.1.max(1));
    let (window, monitor) = match placement {
        OverlayPlacement::WorkArea { monitor } => {
            let monitor = monitors
                .get(monitor)
                .ok_or_else(|| format!("显示器 {monitor} 不存在（共 {} 台）", monitors.len()))?;
            (monitor.work_area, monitor.clone())
        }
        OverlayPlacement::Floating {
            monitor,
            width,
            margin,
            anchor,
        } => {
            let monitor = monitors
                .get(monitor)
                .ok_or_else(|| format!("显示器 {monitor} 不存在（共 {} 台）", monitors.len()))?;
            let work = monitor.work_area;
            let margin = margin.max(0) as u32;
            let available_w = work.width.saturating_sub(margin.saturating_mul(2)).max(16);
            let available_h = work.height.saturating_sub(margin.saturating_mul(2)).max(16);
            let mut width = width
                .filter(|w| *w >= 16)
                .unwrap_or_else(|| (work.width / 3).clamp(240, 960))
                .min(available_w);
            let mut height = ((width as u64 * video_h as u64) / video_w as u64).max(1) as u32;
            if height > available_h {
                height = available_h;
                width = ((height as u64 * video_w as u64) / video_h as u64).max(1) as u32;
            }
            let (x, y) = match anchor {
                Anchor::Center => (
                    work.x as i64 + (work.width as i64 - width as i64) / 2,
                    work.y as i64 + (work.height as i64 - height as i64) / 2,
                ),
                Anchor::TopLeft => (work.x as i64 + margin as i64, work.y as i64 + margin as i64),
                Anchor::TopRight => (
                    work.x as i64 + work.width as i64 - width as i64 - margin as i64,
                    work.y as i64 + margin as i64,
                ),
                Anchor::BottomRight => (
                    work.x as i64 + work.width as i64 - width as i64 - margin as i64,
                    work.y as i64 + work.height as i64 - height as i64 - margin as i64,
                ),
                Anchor::BottomLeft => (
                    work.x as i64 + margin as i64,
                    work.y as i64 + work.height as i64 - height as i64 - margin as i64,
                ),
            };
            (
                PhysicalRect::new(x as i32, y as i32, width, height),
                monitor.clone(),
            )
        }
        OverlayPlacement::Rect(rect) => {
            let virtual_desktop =
                virtual_desktop_bounds(monitors).ok_or_else(|| "没有可用显示器".to_string())?;
            let window = rect
                .clamp_to(&virtual_desktop)
                .ok_or_else(|| "覆盖窗口完全在虚拟桌面之外".to_string())?;
            let center_x = window.x as i64 + window.width as i64 / 2;
            let center_y = window.y as i64 + window.height as i64 / 2;
            let monitor = monitor_at(monitors, center_x as i32, center_y as i32)
                .cloned()
                .ok_or_else(|| "覆盖窗口不在任何显示器上".to_string())?;
            (window, monitor)
        }
    };
    let content = fit_content(window, video_w, video_h, fit);
    Ok(OverlayPlan {
        window,
        content: content.relative_to(&window),
        monitor,
        fit,
    })
}

/// 在窗口内按 `fit` 计算视频绘制矩形（绝对虚拟桌面坐标）。
pub fn fit_content(window: PhysicalRect, video_w: u32, video_h: u32, fit: Fit) -> PhysicalRect {
    let video_w = video_w.max(1) as f64;
    let video_h = video_h.max(1) as f64;
    let scale_x = window.width as f64 / video_w;
    let scale_y = window.height as f64 / video_h;
    let scale = match fit {
        Fit::Contain => scale_x.min(scale_y),
        Fit::Cover => scale_x.max(scale_y),
    };
    let width = (video_w * scale).round().max(1.0) as u32;
    let height = (video_h * scale).round().max(1.0) as u32;
    let x = window.x as i64 + (window.width as i64 - width as i64) / 2;
    let y = window.y as i64 + (window.height as i64 - height as i64) / 2;
    PhysicalRect::new(x as i32, y as i32, width, height)
}

/// 归一化虚拟桌面坐标（0..1，`mouse-sequence` 契约）→ 物理屏幕坐标。
pub fn normalized_to_screen(x: f64, y: f64, desktop: PhysicalRect) -> (i32, i32) {
    let px = desktop.x as f64 + x.clamp(0.0, 1.0) * desktop.width as f64;
    let py = desktop.y as f64 + y.clamp(0.0, 1.0) * desktop.height as f64;
    let max_x = (desktop.right() - 1).max(desktop.x as i64);
    let max_y = (desktop.bottom() - 1).max(desktop.y as i64);
    (
        (px.round() as i64).clamp(desktop.x as i64, max_x) as i32,
        (py.round() as i64).clamp(desktop.y as i64, max_y) as i32,
    )
}

/// 覆盖层上绘制的鼠标提示（物理屏幕坐标）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MouseOverlay {
    /// 光标位置（物理屏幕坐标）。
    pub position: (i32, i32),
    /// 框选矩形（物理屏幕坐标）。
    pub selection: Option<PhysicalRect>,
    /// 是否显示。
    pub visible: bool,
}

impl MouseOverlay {
    /// 从 `mouse-sequence` 归一化帧构造；`desktop` 为虚拟桌面物理边界。
    pub fn from_normalized(
        x: f64,
        y: f64,
        selection: Option<(f64, f64, f64, f64)>,
        desktop: PhysicalRect,
    ) -> Self {
        let (px, py) = normalized_to_screen(x, y, desktop);
        let selection = selection.map(|(x, y, w, h)| {
            let (x0, y0) = normalized_to_screen(x, y, desktop);
            let (x1, y1) = normalized_to_screen(x + w, y + h, desktop);
            PhysicalRect::new(
                x0,
                y0,
                (x1 - x0).unsigned_abs().max(1),
                (y1 - y0).unsigned_abs().max(1),
            )
        });
        Self {
            position: (px, py),
            selection,
            visible: true,
        }
    }
}

/// 一帧 alpha 的统计（报告/证据用）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlphaStats {
    /// 完全透明像素占比。
    pub transparent_ratio: f32,
    /// 完全不透明像素占比。
    pub opaque_ratio: f32,
    /// 半透明像素占比。
    pub translucent_ratio: f32,
    /// 非零 alpha 的包围盒（窗口相对坐标；全透明时 `None`）。
    pub visible_bounds: Option<PhysicalRect>,
}

/// 统计 RGBA（straight 或 premultiplied，只看 alpha）缓冲区。
pub fn alpha_stats(rgba: &[u8], width: u32, height: u32) -> AlphaStats {
    let count = width as usize * height as usize;
    if count == 0 || rgba.len() < count * 4 {
        return AlphaStats::default();
    }
    let mut transparent = 0u64;
    let mut opaque = 0u64;
    let mut translucent = 0u64;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (u32::MAX, u32::MAX, 0u32, 0u32);
    for y in 0..height as usize {
        for x in 0..width as usize {
            let alpha = rgba[(y * width as usize + x) * 4 + 3];
            match alpha {
                0 => transparent += 1,
                255 => opaque += 1,
                _ => translucent += 1,
            }
            if alpha != 0 {
                min_x = min_x.min(x as u32);
                min_y = min_y.min(y as u32);
                max_x = max_x.max(x as u32 + 1);
                max_y = max_y.max(y as u32 + 1);
            }
        }
    }
    let total = count as f32;
    AlphaStats {
        transparent_ratio: transparent as f32 / total,
        opaque_ratio: opaque as f32 / total,
        translucent_ratio: translucent as f32 / total,
        visible_bounds: (min_x != u32::MAX)
            .then(|| PhysicalRect::new(min_x as i32, min_y as i32, max_x - min_x, max_y - min_y)),
    }
}

/// 两次同区域截图的差异统计（验证 alpha 合成：透明区域不变、视频区域变化）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompositionStats {
    /// 有差异的像素数。
    pub changed_pixels: u64,
    /// 完全相同的像素数。
    pub unchanged_pixels: u64,
    /// 总像素数。
    pub total_pixels: u64,
    /// 差异像素占比。
    pub changed_ratio: f32,
    /// 相同像素占比。
    pub unchanged_ratio: f32,
    /// 平均通道差（0..255）。
    pub mean_delta: f32,
}

/// 比较两张同尺寸 RGBA 图像的逐像素差异（只比 RGB，忽略截屏 alpha）。
pub fn compare_captures(before: &[u8], after: &[u8]) -> CompositionStats {
    let total = (before.len() / 4).min(after.len() / 4);
    if total == 0 {
        return CompositionStats::default();
    }
    let mut changed = 0u64;
    let mut delta_sum = 0u64;
    for index in 0..total {
        let base = index * 4;
        let (a, b) = (&before[base..base + 3], &after[base..base + 3]);
        if a != b {
            changed += 1;
            delta_sum += a
                .iter()
                .zip(b.iter())
                .map(|(x, y)| (*x as i64 - *y as i64).unsigned_abs())
                .sum::<u64>();
        }
    }
    CompositionStats {
        changed_pixels: changed,
        unchanged_pixels: total as u64 - changed,
        total_pixels: total as u64,
        changed_ratio: changed as f32 / total as f32,
        unchanged_ratio: 1.0 - changed as f32 / total as f32,
        mean_delta: delta_sum as f32 / total.max(1) as f32,
    }
}

/// 截取屏幕物理区域（桌面合成后的真实像素）；不建窗口、不 spawn。
#[cfg(windows)]
pub fn capture_screen_rect(region: PhysicalRect) -> Result<image::RgbaImage, String> {
    win::capture_screen_rect(region)
}

/// 非 Windows：截屏不可用。
#[cfg(not(windows))]
pub fn capture_screen_rect(_region: PhysicalRect) -> Result<image::RgbaImage, String> {
    Err("透明覆盖层仅支持 Windows".into())
}

/// 把 RGBA 图像保存成 PNG（自动建目录）。
pub fn save_png(path: &Path, image: &image::RgbaImage) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("创建目录失败 {}: {error}", parent.display()))?;
        }
    }
    image
        .save(path)
        .map_err(|error| format!("PNG 写入失败 {}: {error}", path.display()))
}

/// 覆盖窗口配置。
#[derive(Debug, Clone)]
pub struct OverlayConfig {
    /// 要播放的视频。
    pub video: PathBuf,
    /// 分层窗口物理矩形。
    pub window: PhysicalRect,
    /// 视频缩放方式。
    pub fit: Fit,
    /// 点击穿透（演出默认开；游戏面板需要关）。
    pub click_through: bool,
    /// 循环播放。
    pub looping: bool,
    /// 起始播放位置（毫秒）。
    pub start_ms: u64,
    /// 解码尺寸上限（`None` = 窗口宽度）。
    pub max_width: Option<u32>,
    /// 窗口标题（诊断用，不出现在任务栏）。
    pub title: String,
    /// 自动退出时长（从首帧显示开始计；`None` = 一直播放到 `stop`）。
    pub play_for: Option<Duration>,
    /// 退出前截取桌面合成图（PNG）。
    pub screenshot: Option<PathBuf>,
    /// 是否同时保存带 alpha 的当前帧 PNG（默认 true）。
    pub save_frame: bool,
    /// 初始鼠标提示。
    pub mouse: Option<MouseOverlay>,
}

impl OverlayConfig {
    /// 最小配置：视频 + 窗口 + 默认穿透/循环。
    pub fn new(video: impl Into<PathBuf>, window: PhysicalRect) -> Self {
        Self {
            video: video.into(),
            window,
            fit: Fit::Contain,
            click_through: true,
            looping: true,
            start_ms: 0,
            max_width: None,
            title: "TooDesktop 演出覆盖层".to_string(),
            play_for: None,
            screenshot: None,
            save_frame: true,
            mouse: None,
        }
    }
}

/// 一次覆盖层播放的统计（`--overlay-demo` / 证据报告用）。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayReport {
    /// 成功提交到桌面的帧数。
    pub frames_presented: u64,
    /// 解码器 tick 次数。
    pub ticks: u64,
    /// 呈递 fps（墙钟）。
    pub present_fps: f64,
    /// 实测 alpha 统计（首帧与截图时更新）。
    pub alpha: Option<AlphaStats>,
    /// 视频位置（毫秒）。
    pub position_ms: f64,
    /// 视频时长（毫秒）。
    pub duration_ms: u64,
    /// 视频宽高。
    pub video_size: (u32, u32),
    /// 编码（H.264/VP9/...）。
    pub codec: String,
    /// 视频是否带 alpha。
    pub has_alpha: bool,
    /// ffmpeg 来源描述。
    pub ffmpeg_source: String,
    /// 窗口物理矩形。
    pub window: Option<PhysicalRect>,
    /// 所在显示器设备名。
    pub monitor: Option<String>,
    /// 结束时是否点击穿透。
    pub click_through: bool,
    /// 截图路径（桌面合成图、带 alpha 帧图）。
    pub screenshots: Vec<String>,
    /// 错误（窗口/播放失败）。
    pub error: Option<String>,
}

/// 截图命令的结果。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotReport {
    /// 桌面合成图路径。
    pub composed: Option<String>,
    /// 带 alpha 当前帧路径。
    pub frame: Option<String>,
    /// 截取区域。
    pub rect: Option<PhysicalRect>,
}

enum OverlayCommand {
    SetClickThrough(bool),
    SetMouse(Option<MouseOverlay>),
    LoadVideo {
        path: PathBuf,
        start_ms: u64,
        looping: bool,
        ack: SyncSender<Result<(), String>>,
    },
    Screenshot {
        path: PathBuf,
        ack: SyncSender<Result<ScreenshotReport, String>>,
    },
    Stop,
}

/// 覆盖窗口句柄：可跨线程发送命令，窗口线程负责渲染。
pub struct OverlayHandle {
    tx: Sender<OverlayCommand>,
    join: Option<JoinHandle<OverlayReport>>,
    window: PhysicalRect,
    hwnd: isize,
}

impl OverlayHandle {
    /// 启动覆盖窗口线程并等待首帧（窗口真正可见）或失败。
    pub fn spawn(config: OverlayConfig) -> Result<Self, String> {
        if config.window.width == 0 || config.window.height == 0 {
            return Err("覆盖窗口尺寸为 0".into());
        }
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let join = thread::Builder::new()
            .name("too-desktop-overlay".into())
            .spawn(move || run_overlay(config, rx, ready_tx))
            .map_err(|error| format!("覆盖窗口线程启动失败: {error}"))?;
        match ready_rx.recv_timeout(Duration::from_secs(15)) {
            Ok(Ok((rect, hwnd))) => Ok(Self {
                tx,
                join: Some(join),
                window: rect,
                hwnd,
            }),
            Ok(Err(error)) => {
                let _ = join.join();
                Err(error)
            }
            Err(error) => {
                let _ = tx.send(OverlayCommand::Stop);
                let _ = join.join();
                Err(format!("覆盖窗口准备超时（{error}）"))
            }
        }
    }

    /// 窗口物理矩形。
    pub fn rect(&self) -> PhysicalRect {
        self.window
    }

    /// 原生窗口句柄。
    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    /// 切换点击穿透（猜拳操作面板需要接收点击时关闭）。
    pub fn set_click_through(&self, enabled: bool) {
        let _ = self.tx.send(OverlayCommand::SetClickThrough(enabled));
    }

    /// 设置/清除鼠标提示。
    pub fn set_mouse(&self, mouse: Option<MouseOverlay>) {
        let _ = self.tx.send(OverlayCommand::SetMouse(mouse));
    }

    /// 切换到另一个视频片段（事件时间线的多片段播放）。
    pub fn load_video(
        &self,
        path: impl Into<PathBuf>,
        start_ms: u64,
        looping: bool,
    ) -> Result<(), String> {
        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        self.tx
            .send(OverlayCommand::LoadVideo {
                path: path.into(),
                start_ms,
                looping,
                ack: ack_tx,
            })
            .map_err(|_| "覆盖窗口已关闭".to_string())?;
        ack_rx
            .recv_timeout(Duration::from_secs(15))
            .map_err(|error| format!("切换视频超时: {error}"))?
    }

    /// 请求截图（阻塞等待窗口线程完成）。
    pub fn screenshot(&self, path: impl Into<PathBuf>) -> Result<ScreenshotReport, String> {
        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        self.tx
            .send(OverlayCommand::Screenshot {
                path: path.into(),
                ack: ack_tx,
            })
            .map_err(|_| "覆盖窗口已关闭".to_string())?;
        ack_rx
            .recv_timeout(Duration::from_secs(15))
            .map_err(|error| format!("截图超时: {error}"))?
    }

    /// 请求关闭并等待线程退出。
    pub fn stop(self) -> Result<OverlayReport, String> {
        let _ = self.tx.send(OverlayCommand::Stop);
        self.wait()
    }

    /// 等待窗口线程退出（返回最终统计）。
    pub fn wait(mut self) -> Result<OverlayReport, String> {
        self.join
            .take()
            .ok_or_else(|| "覆盖窗口已回收".to_string())?
            .join()
            .map_err(|_| "覆盖窗口线程 panic".to_string())
    }
}

impl Drop for OverlayHandle {
    fn drop(&mut self) {
        let _ = self.tx.send(OverlayCommand::Stop);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

// ---------------------------------------------------------------------------
// Win32：显示器枚举 / 分层窗口 / 截图
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod win {
    use super::*;

    use std::slice;

    use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT, SIZE, TRUE};
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EnumDisplayMonitors,
        GetDC, GetMonitorInfoW, ReleaseDC, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CAPTUREBLT, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
        HMONITOR, MONITORINFOEXW, SRCCOPY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, ShowWindow, UpdateLayeredWindow,
        GWL_EXSTYLE, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_NOZORDER, SW_SHOWNOACTIVATE, ULW_ALPHA, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };

    /// `MONITORINFOF_PRIMARY`（windows-sys 0.59 未导出该常量）。
    const MONITORINFOF_PRIMARY: u32 = 0x1;

    /// 32 位 top-down DIB 头（`bmiColors` 用 `zeroed` 避开 windows-sys 的 RGBQUAD 类型细节）。
    fn bitmap_info(width: i32, height: i32) -> BITMAPINFO {
        let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        info
    }

    /// 枚举显示器。
    pub fn enumerate_monitors() -> Result<Vec<MonitorInfo>, String> {
        let mut raw: Vec<MonitorInfo> = Vec::new();
        unsafe extern "system" fn callback(
            monitor: HMONITOR,
            _hdc: HDC,
            _rect: *mut RECT,
            data: LPARAM,
        ) -> windows_sys::Win32::Foundation::BOOL {
            let list = &mut *(data as *mut Vec<MonitorInfo>);
            let mut info: MONITORINFOEXW = std::mem::zeroed();
            info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(monitor, &mut info.monitorInfo as *mut _ as *mut _) == 0 {
                return TRUE;
            }
            let device = {
                let name = &info.szDevice;
                let len = name.iter().position(|c| *c == 0).unwrap_or(name.len());
                String::from_utf16_lossy(&name[..len])
            };
            list.push(MonitorInfo {
                index: 0,
                device,
                bounds: rect(info.monitorInfo.rcMonitor),
                work_area: rect(info.monitorInfo.rcWork),
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            });
            TRUE
        }
        unsafe {
            let ok = EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                Some(callback),
                &mut raw as *mut Vec<MonitorInfo> as LPARAM,
            );
            if ok == 0 {
                return Err(format!(
                    "EnumDisplayMonitors 失败: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }
        if raw.is_empty() {
            return Err("没有枚举到任何显示器".into());
        }
        raw.sort_by_key(|monitor| (monitor.bounds.x, monitor.bounds.y));
        for (index, monitor) in raw.iter_mut().enumerate() {
            monitor.index = index;
        }
        Ok(raw)
    }

    fn rect(raw: RECT) -> PhysicalRect {
        PhysicalRect::new(
            raw.left,
            raw.top,
            (raw.right - raw.left).max(1) as u32,
            (raw.bottom - raw.top).max(1) as u32,
        )
    }

    /// 截取屏幕上的一块物理区域（桌面合成后的真实像素）。
    pub fn capture_screen_rect(region: PhysicalRect) -> Result<image::RgbaImage, String> {
        let (width, height) = (region.width as i32, region.height as i32);
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            if screen.is_null() {
                return Err("GetDC(NULL) 失败".into());
            }
            let memory = CreateCompatibleDC(screen);
            if memory.is_null() {
                ReleaseDC(std::ptr::null_mut(), screen);
                return Err("CreateCompatibleDC 失败".into());
            }
            let bmi = bitmap_info(width, height);
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(
                memory,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            );
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(memory);
                ReleaseDC(std::ptr::null_mut(), screen);
                return Err("CreateDIBSection 失败".into());
            }
            let bits = bits as *mut u8;
            let old = SelectObject(memory, bitmap);
            let ok = BitBlt(
                memory,
                0,
                0,
                width,
                height,
                screen,
                region.x,
                region.y,
                SRCCOPY | CAPTUREBLT,
            );
            let mut out = image::RgbaImage::new(region.width, region.height);
            if ok != 0 {
                let stride = region.width as usize * 4;
                for y in 0..region.height as usize {
                    let row = slice::from_raw_parts(bits.add(y * stride), stride);
                    for x in 0..region.width as usize {
                        // GDI 32bpp BI_RGB 的内存布局是 BGRA（alpha 不可信）。
                        out.put_pixel(
                            x as u32,
                            y as u32,
                            image::Rgba([row[x * 4 + 2], row[x * 4 + 1], row[x * 4], 255]),
                        );
                    }
                }
            }
            SelectObject(memory, old);
            DeleteObject(bitmap);
            DeleteDC(memory);
            ReleaseDC(std::ptr::null_mut(), screen);
            if ok == 0 {
                return Err(format!(
                    "BitBlt 截屏失败: {}",
                    std::io::Error::last_os_error()
                ));
            }
            Ok(out)
        }
    }

    /// 把窗口设为分层、置顶、不激活、可点击穿透。
    pub fn apply_layered_window(hwnd: isize, region: PhysicalRect, click_through: bool) {
        unsafe {
            let hwnd = hwnd as HWND;
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let mut style =
                ex | WS_EX_LAYERED as isize | WS_EX_TOOLWINDOW as isize | WS_EX_NOACTIVATE as isize;
            if click_through {
                style |= WS_EX_TRANSPARENT as isize;
            } else {
                style &= !(WS_EX_TRANSPARENT as isize);
            }
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                region.x,
                region.y,
                region.width as i32,
                region.height as i32,
                SWP_FRAMECHANGED | SWP_NOACTIVATE,
            );
        }
    }

    /// 切换 `WS_EX_TRANSPARENT`（点击穿透）。
    pub fn set_click_through(hwnd: isize, enabled: bool) {
        unsafe {
            let hwnd = hwnd as HWND;
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let style = if enabled {
                ex | WS_EX_TRANSPARENT as isize
            } else {
                ex & !(WS_EX_TRANSPARENT as isize)
            };
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    /// 显示窗口（不激活）。
    pub fn show_no_activate(hwnd: isize) {
        unsafe {
            ShowWindow(hwnd as HWND, SW_SHOWNOACTIVATE);
        }
    }

    /// 分层窗口的 DIB + Skia raster surface。
    pub struct LayeredSurface {
        width: i32,
        height: i32,
        screen: HDC,
        memory: HDC,
        bitmap: HBITMAP,
        old: HGDIOBJ,
        bits: *mut u8,
        surface: skia_safe::Surface,
        bgra_info: skia_safe::ImageInfo,
    }

    impl LayeredSurface {
        /// 创建与窗口同尺寸的分层位图与 Skia raster surface。
        pub fn new(width: u32, height: u32) -> Result<Self, String> {
            let width = width.max(1) as i32;
            let height = height.max(1) as i32;
            unsafe {
                let screen = GetDC(std::ptr::null_mut());
                if screen.is_null() {
                    return Err("GetDC(NULL) 失败".into());
                }
                let memory = CreateCompatibleDC(screen);
                if memory.is_null() {
                    ReleaseDC(std::ptr::null_mut(), screen);
                    return Err("CreateCompatibleDC 失败".into());
                }
                let bmi = bitmap_info(width, height);
                let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
                let bitmap = CreateDIBSection(
                    memory,
                    &bmi,
                    DIB_RGB_COLORS,
                    &mut bits,
                    std::ptr::null_mut(),
                    0,
                );
                if bitmap.is_null() || bits.is_null() {
                    DeleteDC(memory);
                    ReleaseDC(std::ptr::null_mut(), screen);
                    return Err("CreateDIBSection 失败".into());
                }
                let bits = bits as *mut u8;
                let old = SelectObject(memory, bitmap);
                let bgra_info = skia_safe::ImageInfo::new(
                    (width, height),
                    skia_safe::ColorType::BGRA8888,
                    skia_safe::AlphaType::Premul,
                    None,
                );
                let surface = skia_safe::surfaces::raster(&bgra_info, None, None)
                    .ok_or_else(|| "Skia raster surface 创建失败".to_string())?;
                Ok(Self {
                    width,
                    height,
                    screen,
                    memory,
                    bitmap,
                    old,
                    bits,
                    surface,
                    bgra_info,
                })
            }
        }

        /// 绘制一帧并提交到分层窗口（`content` 为窗口内相对矩形）。
        pub fn present(
            &mut self,
            hwnd: isize,
            origin: PhysicalRect,
            image: &egui::ColorImage,
            content: PhysicalRect,
            mouse: Option<MouseOverlay>,
        ) -> Result<AlphaStats, String> {
            let (image_w, image_h) = (image.size[0] as i32, image.size[1] as i32);
            if image_w <= 0 || image_h <= 0 {
                return Err("视频帧尺寸为 0".into());
            }
            {
                let canvas = self.surface.canvas();
                canvas.clear(skia_safe::Color::TRANSPARENT);

                let mut rgba = Vec::with_capacity(image.size[0] * image.size[1] * 4);
                for pixel in &image.pixels {
                    rgba.extend_from_slice(&pixel.to_array());
                }
                let info = skia_safe::ImageInfo::new(
                    (image_w, image_h),
                    skia_safe::ColorType::RGBA8888,
                    skia_safe::AlphaType::Premul,
                    None,
                );
                if let Some(skia_image) = skia_safe::images::raster_from_data(
                    &info,
                    skia_safe::Data::new_copy(&rgba),
                    image.size[0] * 4,
                ) {
                    let mut paint = skia_safe::Paint::default();
                    paint.set_anti_alias(true);
                    paint.set_blend_mode(skia_safe::BlendMode::SrcOver);
                    let dst = skia_safe::Rect::from_xywh(
                        content.x as f32,
                        content.y as f32,
                        content.width as f32,
                        content.height as f32,
                    );
                    canvas.draw_image_rect_with_sampling_options(
                        &skia_image,
                        None,
                        dst,
                        skia_safe::SamplingOptions::new(
                            skia_safe::FilterMode::Linear,
                            skia_safe::MipmapMode::None,
                        ),
                        &paint,
                    );
                }

                if let Some(mouse) = mouse.filter(|mouse| mouse.visible) {
                    let mut paint = skia_safe::Paint::default();
                    paint.set_anti_alias(true);
                    paint.set_style(skia_safe::PaintStyle::Stroke);
                    paint.set_stroke_width(2.0);
                    paint.set_color(skia_safe::Color::from_argb(230, 255, 255, 255));
                    let x = mouse.position.0 as f32 - origin.x as f32;
                    let y = mouse.position.1 as f32 - origin.y as f32;
                    if x >= 0.0 && y >= 0.0 && x <= self.width as f32 && y <= self.height as f32 {
                        canvas.draw_circle((x, y), 10.0, &paint);
                        canvas.draw_line((x - 16.0, y), (x + 16.0, y), &paint);
                        canvas.draw_line((x, y - 16.0), (x, y + 16.0), &paint);
                    }
                    if let Some(selection) = mouse.selection {
                        let mut stroke = paint;
                        stroke.set_stroke_width(1.5);
                        stroke.set_color(skia_safe::Color::from_argb(220, 120, 190, 255));
                        canvas.draw_rect(
                            skia_safe::Rect::from_xywh(
                                selection.x as f32 - origin.x as f32,
                                selection.y as f32 - origin.y as f32,
                                selection.width as f32,
                                selection.height as f32,
                            ),
                            &stroke,
                        );
                    }
                }
            }

            // Skia BGRA premul → DIB 像素内存（行距 = 宽 × 4）。
            let row_bytes = self.width as usize * 4;
            let total = row_bytes * self.height as usize;
            let pixels = unsafe { slice::from_raw_parts_mut(self.bits, total) };
            if !self
                .surface
                .read_pixels(&self.bgra_info, pixels, row_bytes, (0, 0))
            {
                return Err("Skia readPixels 失败".into());
            }
            let alpha = alpha_stats(pixels, self.width as u32, self.height as u32);

            let point = POINT {
                x: origin.x,
                y: origin.y,
            };
            let size = SIZE {
                cx: self.width,
                cy: self.height,
            };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let ok = unsafe {
                UpdateLayeredWindow(
                    hwnd as HWND,
                    self.screen,
                    &point,
                    &size,
                    self.memory,
                    &src,
                    0,
                    &blend,
                    ULW_ALPHA,
                )
            };
            if ok == 0 {
                return Err(format!(
                    "UpdateLayeredWindow 失败: {}",
                    std::io::Error::last_os_error()
                ));
            }
            Ok(alpha)
        }

        /// 分层 surface 的像素尺寸。
        pub fn pixel_size(&self) -> (u32, u32) {
            (self.width as u32, self.height as u32)
        }

        /// 当前帧的 straight-alpha RGBA（保存证据 PNG 用）。
        pub fn straight_rgba(&self) -> Vec<u8> {
            let total = self.width as usize * self.height as usize * 4;
            let pixels = unsafe { slice::from_raw_parts(self.bits, total) };
            let mut out = Vec::with_capacity(total);
            for px in pixels.chunks_exact(4) {
                // BGRA premul → RGBA straight
                let alpha = px[3] as u32;
                let straight = |value: u8| -> u8 {
                    if alpha == 0 {
                        0
                    } else {
                        ((value as u32 * 255 + alpha / 2) / alpha).min(255) as u8
                    }
                };
                out.extend_from_slice(&[
                    straight(px[2]),
                    straight(px[1]),
                    straight(px[0]),
                    alpha as u8,
                ]);
            }
            out
        }
    }

    impl Drop for LayeredSurface {
        fn drop(&mut self) {
            unsafe {
                SelectObject(self.memory, self.old);
                DeleteObject(self.bitmap);
                DeleteDC(self.memory);
                ReleaseDC(std::ptr::null_mut(), self.screen);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 窗口线程：winit 第二窗口 + 播放/呈递循环
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn run_overlay(
    config: OverlayConfig,
    commands: Receiver<OverlayCommand>,
    ready: SyncSender<Result<(PhysicalRect, isize), String>>,
) -> OverlayReport {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::application::ApplicationHandler;
    use winit::dpi::{PhysicalPosition, PhysicalSize};
    use winit::event::{ElementState, WindowEvent};
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::keyboard::{Key, NamedKey};
    use winit::platform::windows::{EventLoopBuilderExtWindows, WindowAttributesExtWindows};
    use winit::window::{Window, WindowLevel};

    struct OverlayApp {
        config: OverlayConfig,
        commands: Receiver<OverlayCommand>,
        ready: Option<SyncSender<Result<(PhysicalRect, isize), String>>>,
        window: Option<Window>,
        hwnd: isize,
        rect: PhysicalRect,
        content: PhysicalRect,
        player: Option<VideoPlayer>,
        surface: Option<win::LayeredSurface>,
        mouse: Option<MouseOverlay>,
        click_through: bool,
        shown: bool,
        monitor_device: Option<String>,
        first_frame_at: Option<Instant>,
        started_at: Instant,
        ticks: u64,
        frames: u64,
        alpha: Option<AlphaStats>,
        screenshots: Vec<String>,
        final_status: Option<crate::logic::media::PlayerStatus>,
        error: Option<String>,
        finished: bool,
    }

    impl OverlayApp {
        fn new(config: OverlayConfig, commands: Receiver<OverlayCommand>) -> Self {
            Self {
                rect: config.window,
                click_through: config.click_through,
                mouse: config.mouse,
                content: PhysicalRect::new(0, 0, 1, 1),
                config,
                commands,
                ready: None,
                window: None,
                hwnd: 0,
                player: None,
                surface: None,
                shown: false,
                monitor_device: None,
                first_frame_at: None,
                started_at: Instant::now(),
                ticks: 0,
                frames: 0,
                alpha: None,
                screenshots: Vec::new(),
                final_status: None,
                error: None,
                finished: false,
            }
        }

        fn report(&mut self) -> OverlayReport {
            let status = self
                .player
                .as_mut()
                .map(|player| player.status())
                .or_else(|| self.final_status.clone());
            let elapsed = self
                .first_frame_at
                .map(|first| first.elapsed().as_secs_f64())
                .unwrap_or_default();
            OverlayReport {
                frames_presented: self.frames,
                ticks: self.ticks,
                present_fps: if elapsed > 0.0 {
                    self.frames as f64 / elapsed
                } else {
                    0.0
                },
                alpha: self.alpha,
                position_ms: status
                    .as_ref()
                    .map(|status| status.position_ms)
                    .unwrap_or_default(),
                duration_ms: status
                    .as_ref()
                    .map(|status| status.duration_ms)
                    .unwrap_or_default(),
                video_size: status
                    .as_ref()
                    .map(|status| (status.width, status.height))
                    .unwrap_or_default(),
                codec: status
                    .as_ref()
                    .map(|status| status.codec.clone())
                    .unwrap_or_default(),
                has_alpha: status
                    .as_ref()
                    .map(|status| status.has_alpha)
                    .unwrap_or(false),
                ffmpeg_source: status
                    .as_ref()
                    .map(|status| status.ffmpeg_source.clone())
                    .unwrap_or_default(),
                window: Some(self.rect),
                monitor: self.monitor_device.clone(),
                click_through: self.click_through,
                screenshots: self.screenshots.clone(),
                error: self.error.clone(),
            }
        }

        fn fail(&mut self, event_loop: &ActiveEventLoop, message: impl Into<String>) {
            let message = message.into();
            if self.error.is_none() {
                self.error = Some(message.clone());
            }
            if let Some(ready) = self.ready.take() {
                let _ = ready.send(Err(message));
            }
            self.finish(event_loop);
        }

        fn finish(&mut self, event_loop: &ActiveEventLoop) {
            if self.finished {
                return;
            }
            self.finished = true;
            if let Some(path) = self.config.screenshot.clone() {
                if self.error.is_none() {
                    if let Err(error) = self.capture_to(&path) {
                        self.error = Some(error);
                    }
                }
            }
            if let Some(player) = self.player.as_mut() {
                self.final_status = Some(player.status());
            }
            self.player = None;
            self.surface = None;
            self.window = None;
            event_loop.exit();
        }

        fn capture_to(&mut self, path: &Path) -> Result<ScreenshotReport, String> {
            let composed = win::capture_screen_rect(self.rect)?;
            save_png(path, &composed)?;
            self.screenshots.push(path.display().to_string());
            let frame_path = if self.config.save_frame {
                let stem = path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "overlay".to_string());
                let name = format!("{stem}-frame.png");
                let frame_path = path.with_file_name(name);
                if let Some(surface) = self.surface.as_ref() {
                    let (width, height) = surface.pixel_size();
                    let rgba = surface.straight_rgba();
                    let image = image::RgbaImage::from_raw(width, height, rgba)
                        .ok_or_else(|| "帧缓冲区尺寸不一致".to_string())?;
                    save_png(&frame_path, &image)?;
                    self.alpha = Some(alpha_stats(image.as_raw(), image.width(), image.height()));
                    self.screenshots.push(frame_path.display().to_string());
                    Some(frame_path)
                } else {
                    None
                }
            } else {
                None
            };
            Ok(ScreenshotReport {
                composed: Some(path.display().to_string()),
                frame: frame_path.map(|path| path.display().to_string()),
                rect: Some(self.rect),
            })
        }

        fn create_window(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
            let attributes = Window::default_attributes()
                .with_title(self.config.title.clone())
                .with_inner_size(PhysicalSize::new(self.rect.width, self.rect.height))
                .with_position(PhysicalPosition::new(self.rect.x, self.rect.y))
                .with_decorations(false)
                .with_resizable(false)
                .with_active(false)
                .with_visible(false)
                .with_skip_taskbar(true)
                .with_window_level(WindowLevel::AlwaysOnTop);
            let window = event_loop
                .create_window(attributes)
                .map_err(|error| format!("创建透明覆盖窗口失败: {error}"))?;
            eprintln!("[overlay] 窗口已创建");
            let hwnd = match window
                .window_handle()
                .map_err(|error| format!("读取窗口句柄失败: {error}"))?
                .as_raw()
            {
                RawWindowHandle::Win32(handle) => handle.hwnd.get(),
                other => return Err(format!("不是 Win32 窗口句柄: {other:?}")),
            };
            win::apply_layered_window(hwnd, self.rect, self.click_through);
            eprintln!("[overlay] 分层样式已应用，打开视频 {:?}", self.config.video);

            let tools = locate_ffmpeg().map_err(|error| error.message())?;
            let mut player = VideoPlayer::open_with_tools(
                &self.config.video,
                PlayerOptions {
                    looping: self.config.looping,
                    start_paused: false,
                    start_position_ms: self.config.start_ms,
                    max_width: self.config.max_width.or(Some(self.rect.width)),
                    hwaccel: None,
                },
                tools,
            )
            .map_err(|error| format!("覆盖层视频打开失败: {error}"))?;
            let status = player.status();
            eprintln!(
                "[overlay] 视频已打开 {}x{} {}",
                status.width, status.height, status.codec
            );
            if status.width == 0 || status.height == 0 {
                return Err("视频尺寸未知".into());
            }
            let plan = plan_overlay_rect(
                &[MonitorInfo {
                    index: 0,
                    device: String::new(),
                    bounds: self.rect,
                    work_area: self.rect,
                    primary: true,
                }],
                OverlayPlacement::Rect(self.rect),
                (status.width, status.height),
                self.config.fit,
            )
            .map_err(|error| format!("覆盖层内容矩形计算失败: {error}"))?;
            self.content = plan.content;
            let center_x = self.rect.x as i64 + self.rect.width as i64 / 2;
            let center_y = self.rect.y as i64 + self.rect.height as i64 / 2;
            self.monitor_device = enumerate_monitors().ok().and_then(|monitors| {
                monitor_at(&monitors, center_x as i32, center_y as i32)
                    .map(|monitor| monitor.device.clone())
            });
            let surface = win::LayeredSurface::new(self.rect.width, self.rect.height)?;
            self.hwnd = hwnd;
            self.window = Some(window);
            self.player = Some(player);
            self.surface = Some(surface);
            self.started_at = Instant::now();
            Ok(())
        }

        fn switch_video(
            &mut self,
            path: &Path,
            start_ms: u64,
            looping: bool,
        ) -> Result<(), String> {
            let tools = locate_ffmpeg().map_err(|error| error.message())?;
            let mut player = VideoPlayer::open_with_tools(
                path,
                PlayerOptions {
                    looping,
                    start_paused: false,
                    start_position_ms: start_ms,
                    max_width: self.config.max_width.or(Some(self.rect.width)),
                    hwaccel: None,
                },
                tools,
            )
            .map_err(|error| format!("切换视频失败 {}: {error}", path.display()))?;
            let status = player.status();
            if status.width == 0 || status.height == 0 {
                return Err("切换的视频尺寸未知".into());
            }
            let plan = plan_overlay_rect(
                &[MonitorInfo {
                    index: 0,
                    device: String::new(),
                    bounds: self.rect,
                    work_area: self.rect,
                    primary: true,
                }],
                OverlayPlacement::Rect(self.rect),
                (status.width, status.height),
                self.config.fit,
            )
            .map_err(|error| format!("覆盖层内容矩形计算失败: {error}"))?;
            self.content = plan.content;
            self.config.video = path.to_path_buf();
            self.player = Some(player);
            Ok(())
        }

        fn redraw(&mut self, event_loop: &ActiveEventLoop) {
            if self.finished {
                return;
            }
            let Some(player) = self.player.as_mut() else {
                return;
            };
            self.ticks += 1;
            let Some(image) = player.tick() else {
                return;
            };
            self.alpha = {
                let Some(surface) = self.surface.as_mut() else {
                    return;
                };
                let hwnd = self.hwnd;
                let rect = self.rect;
                let content = self.content;
                match surface.present(hwnd, rect, &image, content, self.mouse) {
                    Ok(alpha) => {
                        self.frames += 1;
                        Some(alpha)
                    }
                    Err(error) => {
                        self.fail(event_loop, error);
                        return;
                    }
                }
            };
            if self.first_frame_at.is_none() {
                self.first_frame_at = Some(Instant::now());
            }
            if !self.shown {
                win::show_no_activate(self.hwnd);
                self.shown = true;
            }
            // 首帧已经提交到桌面：先回执 ready，再判断自动退出。
            if let Some(ready) = self.ready.take() {
                let _ = ready.send(Ok((self.rect, self.hwnd)));
            }
            if let Some(first) = self.first_frame_at {
                if self
                    .config
                    .play_for
                    .is_some_and(|limit| first.elapsed() >= limit)
                {
                    self.finish(event_loop);
                }
            }
        }

        fn poll_commands(&mut self, event_loop: &ActiveEventLoop) {
            loop {
                match self.commands.try_recv() {
                    Ok(OverlayCommand::SetClickThrough(enabled)) => {
                        self.click_through = enabled;
                        win::set_click_through(self.hwnd, enabled);
                    }
                    Ok(OverlayCommand::SetMouse(mouse)) => {
                        self.mouse = mouse;
                    }
                    Ok(OverlayCommand::LoadVideo {
                        path,
                        start_ms,
                        looping,
                        ack,
                    }) => {
                        let result = self.switch_video(&path, start_ms, looping);
                        if let Err(error) = &result {
                            if self.error.is_none() {
                                self.error = Some(error.clone());
                            }
                        }
                        let _ = ack.send(result);
                    }
                    Ok(OverlayCommand::Screenshot { path, ack }) => {
                        let result = self.capture_to(&path);
                        let _ = ack.send(result);
                    }
                    Ok(OverlayCommand::Stop) => {
                        self.finish(event_loop);
                        return;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.finish(event_loop);
                        return;
                    }
                }
            }
        }
    }

    impl ApplicationHandler for OverlayApp {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            if self.window.is_some() {
                return;
            }
            eprintln!("[overlay] resumed：创建分层窗口");
            if let Err(error) = self.create_window(event_loop) {
                self.fail(event_loop, error);
            }
        }

        fn window_event(
            &mut self,
            event_loop: &ActiveEventLoop,
            _window_id: winit::window::WindowId,
            event: WindowEvent,
        ) {
            match event {
                WindowEvent::RedrawRequested => self.redraw(event_loop),
                WindowEvent::CloseRequested => self.finish(event_loop),
                WindowEvent::KeyboardInput { event, .. }
                    if event.state == ElementState::Pressed =>
                {
                    if let Key::Named(NamedKey::Escape) = event.logical_key {
                        self.finish(event_loop);
                    }
                }
                _ => {}
            }
        }

        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            if self.finished {
                return;
            }
            self.poll_commands(event_loop);
            if self.finished {
                return;
            }
            // 隐藏窗口在 Windows 上收不到 WM_PAINT/RedrawRequested，首帧前必须直接驱动；
            // 窗口显示后这里同样持续 tick（与 `--media-demo` 的连续 repaint 一致）。
            self.redraw(event_loop);
            if self.finished {
                return;
            }
            if let Some(first) = self.first_frame_at {
                if self
                    .config
                    .play_for
                    .is_some_and(|limit| first.elapsed() >= limit)
                {
                    self.finish(event_loop);
                    return;
                }
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(8),
            ));
        }

        fn exiting(&mut self, _event_loop: &ActiveEventLoop) {}
    }

    let mut app = OverlayApp::new(config, commands);
    app.ready = Some(ready);
    let event_loop = match EventLoop::builder().with_any_thread(true).build() {
        Ok(event_loop) => event_loop,
        Err(error) => {
            let message = format!("winit 事件循环创建失败: {error}");
            if let Some(ready) = app.ready.take() {
                let _ = ready.send(Err(message.clone()));
            }
            return OverlayReport {
                error: Some(message),
                ..OverlayReport::default()
            };
        }
    };
    if let Err(error) = event_loop.run_app(&mut app) {
        let message = format!("winit 事件循环失败: {error}");
        if app.error.is_none() {
            app.error = Some(message);
        }
    }
    // 事件循环提前退出但未发 ready：把错误交回主线程。
    if let Some(ready) = app.ready.take() {
        let message = app
            .error
            .clone()
            .unwrap_or_else(|| "覆盖窗口在首帧前退出".to_string());
        let _ = ready.send(Err(message));
    }
    app.report()
}

/// 非 Windows：覆盖窗口不可用（直接报告错误，不 panic）。
#[cfg(not(windows))]
fn run_overlay(
    config: OverlayConfig,
    _commands: Receiver<OverlayCommand>,
    ready: SyncSender<Result<(PhysicalRect, isize), String>>,
) -> OverlayReport {
    let message = "透明覆盖层仅支持 Windows".to_string();
    let _ = ready.send(Err(message.clone()));
    OverlayReport {
        window: Some(config.window),
        error: Some(message),
        ..OverlayReport::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitors() -> Vec<MonitorInfo> {
        vec![
            MonitorInfo {
                index: 0,
                device: r"\\.\DISPLAY1".into(),
                bounds: PhysicalRect::new(0, 0, 1920, 1080),
                work_area: PhysicalRect::new(0, 0, 1920, 1040),
                primary: true,
            },
            MonitorInfo {
                index: 1,
                device: r"\\.\DISPLAY2".into(),
                bounds: PhysicalRect::new(-1280, 0, 1280, 1024),
                work_area: PhysicalRect::new(-1280, 0, 1280, 984),
                primary: false,
            },
        ]
    }

    #[test]
    fn virtual_desktop_includes_negative_monitors() {
        let desktop = virtual_desktop_bounds(&monitors()).unwrap();
        assert_eq!(desktop, PhysicalRect::new(-1280, 0, 3200, 1080));
        assert!(desktop.contains(-1280, 0));
        assert!(desktop.contains(1919, 1079));
        assert!(!desktop.contains(1920, 1079));
    }

    #[test]
    fn primary_and_point_lookup() {
        let monitors = monitors();
        assert_eq!(primary_monitor(&monitors).unwrap().index, 0);
        assert_eq!(monitor_at(&monitors, -100, 100).unwrap().index, 1);
        assert_eq!(monitor_at(&monitors, 100, 100).unwrap().index, 0);
        // 显示器之间的缝隙：取最近中心的显示器。
        assert!(monitor_at(&monitors, -2000, 5000).is_some());
    }

    #[test]
    fn floating_plan_fits_work_area_and_aspect() {
        let monitors = monitors();
        let plan = plan_overlay_rect(
            &monitors,
            OverlayPlacement::Floating {
                monitor: 0,
                width: Some(480),
                margin: 24,
                anchor: Anchor::TopRight,
            },
            (640, 360),
            Fit::Contain,
        )
        .unwrap();
        assert_eq!(plan.window.width, 480);
        assert_eq!(plan.window.height, 270);
        assert_eq!(plan.window.x, 1920 - 480 - 24);
        assert_eq!(plan.window.y, 24);
        assert_eq!(plan.content, PhysicalRect::new(0, 0, 480, 270));
    }

    #[test]
    fn floating_plan_clamps_on_secondary_negative_screen() {
        let monitors = monitors();
        let plan = plan_overlay_rect(
            &monitors,
            OverlayPlacement::Floating {
                monitor: 1,
                width: Some(4000),
                margin: 10,
                anchor: Anchor::BottomLeft,
            },
            (640, 360),
            Fit::Contain,
        )
        .unwrap();
        assert!(plan.window.width <= 1280);
        assert!(plan.window.x >= -1280);
        assert!(plan.window.right() <= 0);
    }

    #[test]
    fn work_area_letterboxes_video() {
        let monitors = monitors();
        let plan = plan_overlay_rect(
            &monitors,
            OverlayPlacement::WorkArea { monitor: 0 },
            (1000, 1000),
            Fit::Contain,
        )
        .unwrap();
        assert_eq!(plan.window, PhysicalRect::new(0, 0, 1920, 1040));
        assert_eq!(plan.content.width, 1040);
        assert_eq!(plan.content.height, 1040);
        assert_eq!(plan.content.x, (1920 - 1040) / 2);
        assert_eq!(plan.content.y, 0);
    }

    #[test]
    fn cover_crops_instead_of_letterboxing() {
        let window = PhysicalRect::new(10, 20, 400, 400);
        let content = fit_content(window, 800, 400, Fit::Cover);
        assert_eq!(content.width, 800);
        assert_eq!(content.height, 400);
        assert_eq!(content.x, 10 - 200);
        // 完全覆盖窗口：内容矩形必须包住窗口。
        assert!(content.x <= window.x);
        assert!(content.right() >= window.right());
    }

    #[test]
    fn explicit_rect_is_clamped_to_virtual_desktop() {
        let monitors = monitors();
        let plan = plan_overlay_rect(
            &monitors,
            OverlayPlacement::Rect(PhysicalRect::new(-1400, -100, 800, 600)),
            (800, 600),
            Fit::Contain,
        )
        .unwrap();
        assert_eq!(plan.window, PhysicalRect::new(-1280, 0, 680, 500));
        assert_eq!(plan.monitor.index, 1);
    }

    #[test]
    fn normalized_mouse_maps_to_physical_virtual_desktop() {
        let desktop = PhysicalRect::new(-1280, 0, 3200, 1080);
        assert_eq!(normalized_to_screen(0.0, 0.0, desktop), (-1280, 0));
        assert_eq!(normalized_to_screen(1.0, 1.0, desktop), (1919, 1079));
        assert_eq!(normalized_to_screen(0.5, 0.5, desktop), (320, 540));
        // 越界输入夹到桌面边界。
        assert_eq!(normalized_to_screen(-1.0, 2.0, desktop), (-1280, 1079));
    }

    #[test]
    fn mouse_overlay_builds_selection_on_negative_screen() {
        let desktop = PhysicalRect::new(-1280, 0, 3200, 1080);
        let overlay = MouseOverlay::from_normalized(0.1, 0.2, Some((0.1, 0.2, 0.2, 0.3)), desktop);
        assert!(overlay.visible);
        assert_eq!(overlay.position, (-960, 216));
        let selection = overlay.selection.unwrap();
        assert_eq!(selection.x, -960);
        assert_eq!(selection.y, 216);
        assert!(selection.width > 600);
        assert!(selection.height > 300);
    }

    #[test]
    fn alpha_stats_counts_transparent_opaque_and_semi() {
        let pixels = [
            10, 20, 30, 0, // 透明
            10, 20, 30, 255, // 不透明
            10, 20, 30, 128, // 半透明
            10, 20, 30, 0, // 透明
        ];
        let stats = alpha_stats(&pixels, 2, 2);
        assert!((stats.transparent_ratio - 0.5).abs() < 1e-6);
        assert!((stats.opaque_ratio - 0.25).abs() < 1e-6);
        assert!((stats.translucent_ratio - 0.25).abs() < 1e-6);
        assert_eq!(stats.visible_bounds, Some(PhysicalRect::new(0, 0, 2, 2)));
    }

    #[test]
    fn comparison_detects_changed_region() {
        let before = vec![0u8; 4 * 4 * 4];
        let mut after = before.clone();
        // 改变两块像素。
        after[0] = 255;
        after[4 * 4] = 128;
        let stats = compare_captures(&before, &after);
        assert_eq!(stats.changed_pixels, 2);
        assert_eq!(stats.unchanged_pixels, 14);
        assert!((stats.changed_ratio - 0.125).abs() < 1e-6);
    }

    #[test]
    fn fit_content_rejects_zero_sized_video() {
        let window = PhysicalRect::new(0, 0, 100, 50);
        let content = fit_content(window, 0, 0, Fit::Contain);
        assert_eq!(content.width, 50);
        assert_eq!(content.height, 50);
    }

    #[test]
    fn rect_helpers_handle_negative_coordinates() {
        let rect = PhysicalRect::new(-100, -50, 200, 100);
        assert!(rect.contains(-100, -50));
        assert!(!rect.contains(100, -50));
        assert_eq!(rect.right(), 100);
        assert_eq!(rect.bottom(), 50);
        let clip = rect.intersect(&PhysicalRect::new(0, 0, 100, 100)).unwrap();
        assert_eq!(clip, PhysicalRect::new(0, 0, 100, 50));
        assert!(rect
            .intersect(&PhysicalRect::new(500, 500, 10, 10))
            .is_none());
    }

    #[test]
    fn overlay_config_defaults_are_safe() {
        let config = OverlayConfig::new("video.webm", PhysicalRect::new(-10, 20, 640, 360));
        assert!(config.click_through);
        assert!(config.looping);
        assert_eq!(config.fit, Fit::Contain);
        assert!(config.play_for.is_none());
    }

    /// 真开透明窗口 + VP9 alpha 视频，验证桌面合成：透明区域不变、视频区域变化。
    ///
    /// 需要交互式 Windows 桌面（RDP 亦可），默认不跑：
    /// `cargo test --lib overlay_alpha_composites_on_desktop -- --ignored --nocapture`
    #[test]
    #[ignore = "需要真实桌面：会打开透明覆盖窗口并截屏"]
    fn overlay_alpha_composites_on_desktop() {
        // CI 等无交互式桌面的环境默认跳过（避免 “无法建窗口/截图失败” 式假失败）。
        if std::env::var_os("TOO_OVERLAY_TEST").is_none() {
            eprintln!("跳过：需要交互式桌面；设 TOO_OVERLAY_TEST=1 运行");
            return;
        }
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/alpha-vp9-720p.webm");
        assert!(fixture.is_file(), "缺少测试素材 {}", fixture.display());
        let monitors = enumerate_monitors().expect("枚举显示器");
        let monitor = primary_monitor(&monitors).expect("主显示器").index;
        let plan = plan_overlay_rect(
            &monitors,
            OverlayPlacement::Floating {
                monitor,
                width: Some(480),
                margin: 40,
                anchor: Anchor::TopRight,
            },
            (1280, 720),
            Fit::Contain,
        )
        .expect("规划覆盖窗口");
        let before = capture_screen_rect(plan.window).expect("覆盖前截屏");
        let config = OverlayConfig {
            window: plan.window,
            video: fixture.clone(),
            fit: plan.fit,
            click_through: true,
            looping: true,
            start_ms: 0,
            max_width: Some(960),
            title: "P4b alpha overlay".into(),
            play_for: Some(Duration::from_millis(1400)),
            screenshot: None,
            save_frame: true,
            mouse: None,
        };
        let handle = OverlayHandle::spawn(config).expect("打开透明覆盖窗口");
        thread::sleep(Duration::from_millis(900));
        let after = capture_screen_rect(plan.window).expect("覆盖后截屏");
        let stats = compare_captures(before.as_raw(), after.as_raw());
        let evidence = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/media-evidence");
        let _ = std::fs::create_dir_all(&evidence);
        save_png(&evidence.join("overlay-alpha-before.png"), &before).unwrap();
        save_png(&evidence.join("overlay-alpha-composed.png"), &after).unwrap();
        let shot = handle
            .screenshot(evidence.join("overlay-alpha-live.png"))
            .expect("覆盖层截图");
        let report = handle.stop().expect("关闭覆盖窗口");
        println!(
            "overlay alpha evidence: changed_ratio={:.4} unchanged_ratio={:.4} mean_delta={:.2} shot={:?} report={:?}",
            stats.changed_ratio, stats.unchanged_ratio, stats.mean_delta, shot, report
        );
        assert!(
            stats.changed_ratio > 0.02,
            "视频区域应有明显像素变化: {stats:?}"
        );
        assert!(
            stats.unchanged_ratio > 0.05,
            "透明区域应保留桌面像素: {stats:?}"
        );
        assert!(shot.frame.is_some(), "应保存带 alpha 的帧证据: {shot:?}");
        // 帧证据必须包含透明像素。
        let frame_path = shot.frame.unwrap();
        let frame = image::open(&frame_path).expect("读取帧证据").to_rgba8();
        let stats = alpha_stats(frame.as_raw(), frame.width(), frame.height());
        assert!(
            stats.transparent_ratio > 0.05,
            "alpha 视频帧应有透明区域: {stats:?}"
        );
        assert!(
            stats.opaque_ratio > 0.01,
            "alpha 视频帧应有可见像素: {stats:?}"
        );
        assert_eq!(report.error, None);
        assert!(report.frames_presented > 0);
    }
}
