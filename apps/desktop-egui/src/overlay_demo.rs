//! `--overlay-demo`：在真实桌面上打开透明覆盖窗口播放 alpha 视频。
//!
//! 演示入口只做三件事：选显示器/矩形 → 打开覆盖层 → 打印统计并截图。窗口/播放逻辑
//! 全部在 [`crate::overlay`]，不在 eframe 主屏里，因此不会影响 `--skia-*` 像素基线。

use std::path::PathBuf;
use std::time::Duration;

use crate::logic::media::probe;
use crate::overlay::{
    self, compare_captures, Anchor, Fit, OverlayConfig, OverlayHandle, OverlayPlacement,
    PhysicalRect,
};

/// `--overlay-demo` 选项。
#[derive(Debug, Clone, Default)]
pub struct OverlayDemoOptions {
    /// 视频路径。
    pub video: PathBuf,
    /// 显示器序号（默认主屏）。
    pub monitor: Option<usize>,
    /// 显式物理矩形（优先于显示器/浮动布局）。
    pub rect: Option<PhysicalRect>,
    /// 浮动窗口宽度（物理像素）。
    pub width: Option<u32>,
    /// 距工作区边缘的物理像素。
    pub margin: i32,
    /// 浮动窗口锚点。
    pub anchor: Anchor,
    /// 点击穿透。
    pub click_through: bool,
    /// 视频缩放方式。
    pub fit: Fit,
    /// 自动退出秒数（证据用；`None` 表示一直播放，Ctrl+C 退出）。
    pub exit_secs: Option<f64>,
    /// 退出前截取桌面合成图 PNG。
    pub shot: Option<PathBuf>,
    /// 打开窗口前先截同区域 PNG（对比透明区域是否保留桌面）。
    pub baseline_shot: Option<PathBuf>,
}

impl OverlayDemoOptions {
    /// 默认演示选项。
    pub fn new(video: impl Into<PathBuf>) -> Self {
        Self {
            video: video.into(),
            monitor: None,
            rect: None,
            width: None,
            margin: 24,
            anchor: Anchor::TopRight,
            click_through: true,
            fit: Fit::Contain,
            exit_secs: None,
            shot: None,
            baseline_shot: None,
        }
    }
}

/// 解析 `x,y,w,h`（物理像素，允许负坐标）。空串返回 `None`。
pub fn parse_rect(text: &str) -> Result<PhysicalRect, String> {
    let parts = text
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    if parts.len() != 4 {
        return Err(format!("矩形需为 x,y,w,h：{text}"));
    }
    let x: i32 = parts[0]
        .parse()
        .map_err(|_| format!("矩形 x 非法: {}", parts[0]))?;
    let y: i32 = parts[1]
        .parse()
        .map_err(|_| format!("矩形 y 非法: {}", parts[1]))?;
    let width: u32 = parts[2]
        .parse()
        .map_err(|_| format!("矩形宽非法: {}", parts[2]))?;
    let height: u32 = parts[3]
        .parse()
        .map_err(|_| format!("矩形高非法: {}", parts[3]))?;
    if width == 0 || height == 0 {
        return Err("矩形宽高必须大于 0".into());
    }
    Ok(PhysicalRect::new(x, y, width, height))
}

/// 解析锚点（`top-right` / `center` ...）。
pub fn parse_anchor(text: &str) -> Result<Anchor, String> {
    Ok(match text {
        "center" => Anchor::Center,
        "top-left" => Anchor::TopLeft,
        "top-right" => Anchor::TopRight,
        "bottom-right" => Anchor::BottomRight,
        "bottom-left" => Anchor::BottomLeft,
        other => return Err(format!("未知锚点: {other}")),
    })
}

/// 解析缩放方式。
pub fn parse_fit(text: &str) -> Result<Fit, String> {
    Ok(match text {
        "contain" => Fit::Contain,
        "cover" => Fit::Cover,
        other => return Err(format!("未知 fit: {other}（contain/cover）")),
    })
}

/// 运行透明覆盖层演示。
pub fn run(options: OverlayDemoOptions) -> Result<(), String> {
    if !options.video.is_file() {
        return Err(format!("媒体文件不存在: {}", options.video.display()));
    }
    let monitors = overlay::enumerate_monitors()?;
    let video = probe(&options.video).map_err(|error| error.message())?;
    let video_size = (video.width, video.height);
    let monitor = options.monitor.unwrap_or_else(|| {
        overlay::primary_monitor(&monitors)
            .map(|m| m.index)
            .unwrap_or(0)
    });
    let plan = if let Some(rect) = options.rect {
        overlay::plan_overlay_rect(
            &monitors,
            OverlayPlacement::Rect(rect),
            video_size,
            options.fit,
        )?
    } else {
        overlay::plan_overlay_rect(
            &monitors,
            OverlayPlacement::Floating {
                monitor,
                width: options.width,
                margin: options.margin,
                anchor: options.anchor,
            },
            video_size,
            options.fit,
        )?
    };
    eprintln!(
        "[overlay-demo] 显示器 {} 台（主屏 {}），窗口 {}x{}+{}+{}，视频 {}x{} {}",
        monitors.len(),
        monitors
            .iter()
            .find(|m| m.primary)
            .map(|m| m.device.clone())
            .unwrap_or_default(),
        plan.window.width,
        plan.window.height,
        plan.window.x,
        plan.window.y,
        video.width,
        video.height,
        video.codec
    );
    if let Some(path) = options.baseline_shot.as_deref() {
        let before = overlay::capture_screen_rect(plan.window)?;
        overlay::save_png(path, &before)?;
        eprintln!("[overlay-demo] 覆盖前截图 {}", path.display());
    }
    let title = format!(
        "TooDesktop 透明覆盖层 — {}",
        options
            .video
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "视频".into())
    );
    let config = OverlayConfig {
        video: options.video.clone(),
        window: plan.window,
        fit: plan.fit,
        click_through: options.click_through,
        looping: true,
        start_ms: 0,
        max_width: Some(plan.window.width),
        title,
        play_for: options
            .exit_secs
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
            .map(Duration::from_secs_f64),
        screenshot: options.shot.clone(),
        save_frame: true,
        mouse: None,
    };
    let handle = OverlayHandle::spawn(config)?;
    let report = handle.wait()?;
    let mut payload = serde_json::json!({
        "kind": "overlay-demo",
        "video": options.video.display().to_string(),
        "codec": report.codec,
        "has_alpha": report.has_alpha,
        "window": report.window,
        "monitor": report.monitor,
        "click_through": report.click_through,
        "frames_presented": report.frames_presented,
        "present_fps": (report.present_fps * 100.0).round() / 100.0,
        "alpha": report.alpha,
        "screenshots": report.screenshots,
        "error": report.error,
    });
    if let (Some(before_path), Some(after_path)) =
        (options.baseline_shot.as_ref(), options.shot.as_ref())
    {
        if before_path.is_file() && after_path.is_file() {
            let before = image::open(before_path)
                .map_err(|error| format!("读取覆盖前截图失败: {error}"))?
                .to_rgba8();
            let after = image::open(after_path)
                .map_err(|error| format!("读取覆盖后截图失败: {error}"))?
                .to_rgba8();
            if before.dimensions() == after.dimensions() {
                let stats = compare_captures(before.as_raw(), after.as_raw());
                payload["composition"] = serde_json::to_value(stats).unwrap_or_default();
            }
        }
    }
    println!(
        "overlay-demo: {}",
        serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into())
    );
    if let Some(error) = report.error {
        return Err(error);
    }
    Ok(())
}
