//! `--events-demo`：从本地 Store 的 `revisions` 只读取一场已发布演出，跑完整时间线。
//!
//! 这是 P4b 对 `EventCoordinator.trigger` 的端到端演示：
//! 1. `Store::revision`（只读）→ [`EventSpec`](crate::logic::events::EventSpec)；
//! 2. 素材路径经 `Store::asset_path` 解析；
//! 3. 透明覆盖窗口按演出 `fit` 铺满主屏工作区，播放第一段视频；
//! 4. `Coordinator::tick` 按媒体时钟派发显示桌面/图标/窗口/鼠标动作；
//! 5. 结束时关闭覆盖层并打印统计。桌面副作用默认只记录（`--events-demo-control-desktop`
//!    才真正最小化/恢复其它应用窗口）。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::logic::events::{
    resolve_clip_sources, Coordinator, EventSpec, EventWindow, LoggingDesktopHost, TriggerOptions,
    WindowsDesktopHost,
};
use crate::logic::models::data_dir;
use crate::logic::store::Store;
use crate::overlay;

/// `--events-demo` 选项。
#[derive(Debug, Clone)]
pub struct EventsDemoOptions {
    /// 数据根（默认 `logic::models::data_dir()`）。
    pub data_dir: PathBuf,
    /// 指定 `revisions.id`；默认取最新发布。
    pub revision_id: Option<String>,
    /// 最多运行秒数（默认演出时长 + 0.5 s）。
    pub exit_secs: Option<f64>,
    /// 运行中途截图（桌面合成图）。
    pub screenshot: Option<PathBuf>,
    /// 点击穿透。
    pub click_through: bool,
    /// 是否真正执行显示桌面/恢复窗口。
    pub control_desktop: bool,
    /// 目标显示器序号（默认主屏）。
    pub monitor: Option<usize>,
}

impl Default for EventsDemoOptions {
    fn default() -> Self {
        Self {
            data_dir: data_dir(),
            revision_id: None,
            exit_secs: None,
            screenshot: None,
            click_through: true,
            control_desktop: false,
            monitor: None,
        }
    }
}

/// 运行事件演示；返回退出码语义（`Ok(())` = 成功）。
pub fn run(options: EventsDemoOptions) -> Result<(), String> {
    let store = Store::open(&options.data_dir).map_err(|error| {
        format!(
            "打开数据目录失败 {}（{}: {}）",
            options.data_dir.display(),
            error.code,
            error.message
        )
    })?;
    let published = store
        .published(false)
        .map_err(|error| format!("读取已发布演出失败: {}", error.message))?;
    if published.is_empty() {
        return Err(format!(
            "数据目录 {} 里没有已发布演出；请先在演出工作室发布一场，或把 --events-demo-data-dir 指到有数据的目录",
            options.data_dir.display()
        ));
    }
    let revision = match &options.revision_id {
        Some(id) => published
            .iter()
            .find(|revision| &revision.revision_id == id)
            .ok_or_else(|| format!("找不到发布版本 {id}"))?
            .clone(),
        None => published[0].clone(),
    };
    let spec = EventSpec::from_revision(&revision)
        .map_err(|error| format!("解析演出失败（{}）: {}", error.code, error.message))?;
    let clips = resolve_clip_sources(&spec, &store)
        .map_err(|error| format!("解析演出素材失败（{}）: {}", error.code, error.message))?;
    eprintln!(
        "[events-demo] 选择「{}」修订 {}（rev {}，{} 个动作，{} 段视频，{} ms）",
        spec.name,
        revision.revision_id,
        revision.revision,
        spec.actions.len(),
        clips.len(),
        spec.duration_ms
    );
    let monitors = overlay::enumerate_monitors()?;
    let monitor = options.monitor.unwrap_or_else(|| {
        overlay::primary_monitor(&monitors)
            .map(|m| m.index)
            .unwrap_or(0)
    });
    let window = {
        let mut window = EventWindow::work_area(&monitors, monitor, spec.fit)
            .map_err(|error| format!("覆盖窗口计算失败（{}）: {}", error.code, error.message))?;
        window.click_through = options.click_through;
        window
    };
    let desktop_bounds =
        overlay::virtual_desktop_bounds(&monitors).ok_or_else(|| "没有可用显示器".to_string())?;
    let host: Box<dyn crate::logic::events::DesktopHost> = if options.control_desktop {
        Box::new(WindowsDesktopHost::default())
    } else {
        Box::new(LoggingDesktopHost::default())
    };
    let mut coordinator =
        Coordinator::new(Box::new(crate::logic::events::VideoOverlayFactory), host);
    let mut trigger = TriggerOptions::event(window.clone(), desktop_bounds);
    trigger.kind = crate::logic::events::TriggerKind::Event;
    trigger.revision_id = revision.revision_id.clone();
    coordinator
        .trigger_revision(&store, &revision.revision_id, trigger)
        .map_err(|error| format!("触发失败（{}）: {}", error.code, error.message))?;
    let started = Instant::now();
    let limit = options
        .exit_secs
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .unwrap_or(spec.duration_ms as f64 / 1000.0 + 0.5);
    let screenshot_at = if options.screenshot.is_some() {
        (spec.duration_ms as f64 / 2000.0).clamp(0.4, 2.0)
    } else {
        f64::MAX
    };
    let mut screenshot_done = false;
    let mut last_error: Option<String> = None;
    loop {
        let elapsed = started.elapsed().as_secs_f64();
        match coordinator.tick_now() {
            Ok(_) => {}
            Err(error) => {
                last_error = Some(format!("{}: {}", error.code, error.message));
                break;
            }
        }
        if !screenshot_done && elapsed >= screenshot_at {
            if let Some(path) = options.screenshot.as_deref() {
                match coordinator.screenshot(path) {
                    Ok(report) => eprintln!("[events-demo] 截图 {report:?}"),
                    Err(error) => eprintln!(
                        "[events-demo] 截图失败（{}）: {}",
                        error.code, error.message
                    ),
                }
            }
            screenshot_done = true;
        }
        if !coordinator.busy() {
            break;
        }
        if elapsed > limit {
            let state = coordinator
                .stop()
                .map_err(|error| format!("停止失败: {}", error.message))?;
            eprintln!("[events-demo] 到达演示上限，已停止（{:?}）", state.outcome);
            break;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    if coordinator.busy() {
        let _ = coordinator.stop();
    }
    let state = coordinator.state().clone();
    let payload = serde_json::json!({
        "kind": "events-demo",
        "dataDir": options.data_dir.display().to_string(),
        "revisionId": revision.revision_id,
        "name": spec.name,
        "durationMs": spec.duration_ms,
        "actions": spec.actions.len(),
        "clips": clips.len(),
        "window": window.rect,
        "monitor": window.monitor_device,
        "clickThrough": options.click_through,
        "controlDesktop": options.control_desktop,
        "phase": state.phase,
        "outcome": state.outcome,
        "currentMs": (state.current_ms * 10.0).round() / 10.0,
        "error": state.error,
        "runtimeError": last_error,
    });
    println!(
        "events-demo: {}",
        serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into())
    );
    if let Some(error) = payload["error"].as_str().or(last_error.as_deref()) {
        return Err(error.to_string());
    }
    Ok(())
}
