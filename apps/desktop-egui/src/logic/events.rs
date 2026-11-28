//! P4b：`EventCoordinator` 移植（演出触发器、时间线与覆盖层抽象）。
//!
//! 规范来源：
//! - `packages/events/coordinator.ts`（`EventCoordinator.trigger/cancel/finish` 的状态机）
//! - `docs/contracts/timeline-v2.md`（动作类型、时长、轨道、图标/窗口/鼠标/力场约束）
//! - `docs/contracts/event-mouse-v1.md`（`mouse-sequence` 点数/边沿/归一化坐标）
//! - `docs/contracts/event-window-v1.md`（“此电脑”窗口动作顺序）
//!
//! # P4b 边界
//!
//! - **只读事件**：`trigger_revision` 通过 [`Store::revision`] 读取已发布版本（`revisions`
//!   表），不重新发布、不修改草稿。`publish` 是对 [`Store::publish`] 的薄包装。
//! - **覆盖层抽象**：[`OverlayFactory`] 负责“准备覆盖窗口 + 视频”，[`Overlay`] 暴露
//!   play/load_clip/mouse/close；默认实现 [`VideoOverlayFactory`] 用 P4b 的透明分层窗口
//!   （[`crate::overlay`]）。猜拳/音乐只需替换/复用同一抽象。
//! - **桌面副作用**：`show-desktop` / `restore-windows` 通过 [`DesktopHost`] 端口执行；
//!   [`LoggingDesktopHost`]（默认）只记录，[`WindowsDesktopHost`] 才真正最小化/恢复其它
//!   应用窗口（演示必须显式开启）。图标动画/窗口编排/鼠标注入的系统级执行属于原生桌面
//!   代理（P4/P5 协议），P4b 只保证时间线产生正确的动作序列并交给端口/覆盖层。
//! - **显示基础**：视频由覆盖窗口播放；`mouse-sequence` 的指针/框选在覆盖层上可视化
//!   （不注入系统鼠标），供猜拳/音乐模式复用。

use std::path::Path;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::logic::store::contracts::PublishedEvent;
use crate::logic::store::{Store, StoreError};
use crate::overlay::{
    self, Fit, MonitorInfo, MouseOverlay, OverlayConfig, OverlayHandle, PhysicalRect,
    ScreenshotReport,
};

/// 单个演出的动作上限（`timeline-v2`）。
pub const MAX_ACTIONS: usize = 64;
/// 单个演出的视频片段上限。
pub const MAX_VIDEO_CLIPS: usize = 32;
/// 演出最短时长（毫秒）。
pub const MIN_DURATION_MS: i64 = 500;
/// 演出最长时长（毫秒；`timeline-v2` 的 0.5–30 s）。
pub const MAX_DURATION_MS: i64 = 30_000;
/// 鼠标片段最短时长。
pub const MIN_MOUSE_SEQUENCE_MS: i64 = 200;
/// 单个鼠标片段的点数上限。
pub const MAX_MOUSE_POINTS: usize = 2048;
/// 整场演出的鼠标采样点上限。
pub const MAX_TOTAL_MOUSE_POINTS: usize = 4096;
/// 窗口/图标动作的时长上限。
pub const MAX_ACTION_DURATION_MS: i64 = 10_000;

/// 事件/时间线错误：机器码 + 中文文案（与 `AppError` 等价）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventError {
    /// 机器码（`busy` / `timeline_limit` / `invalid_game` / `timeline_overflow` /
    /// `event_missing` / `prepare_failed` ...）。
    pub code: String,
    /// 可直接展示的中文文案。
    pub message: String,
}

impl EventError {
    /// 构造错误。
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid_request", message)
    }

    /// 覆盖层准备/播放失败。
    pub fn prepare(message: impl Into<String>) -> Self {
        Self::new("prepare_failed", message)
    }
}

impl std::fmt::Display for EventError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for EventError {}

impl From<StoreError> for EventError {
    fn from(error: StoreError) -> Self {
        Self::new(error.code, error.message)
    }
}

/// 动作类型（`timeline-v2` 全集，旧 `force-field` 保留读取）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ActionKind {
    /// 保存并收起演出开始时可见的应用窗口。
    ShowDesktop,
    /// 恢复这些窗口。
    RestoreWindows,
    /// 隐藏桌面图标。
    HideIcons,
    /// 显示桌面图标（重置此前掉落结果）。
    ShowIcons,
    /// 图标掉落动画（区域/顺序/物理）。
    IconsFall,
    /// 区域力场（旧类型 = 图标动画的兼容入口）。
    ForceField,
    /// 打开“此电脑”。
    WindowOpen,
    /// 关闭“此电脑”。
    WindowClose,
    /// 移动“此电脑”。
    WindowMove,
    /// 最小化“此电脑”。
    WindowMinimize,
    /// 最大化“此电脑”。
    WindowMaximize,
    /// 还原“此电脑”。
    WindowRestore,
    /// 独占鼠标操作。
    MouseSequence,
}

impl ActionKind {
    /// 字符串形式（与发布 JSON 一致）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ShowDesktop => "show-desktop",
            Self::RestoreWindows => "restore-windows",
            Self::HideIcons => "hide-icons",
            Self::ShowIcons => "show-icons",
            Self::IconsFall => "icons-fall",
            Self::ForceField => "force-field",
            Self::WindowOpen => "window-open",
            Self::WindowClose => "window-close",
            Self::WindowMove => "window-move",
            Self::WindowMinimize => "window-minimize",
            Self::WindowMaximize => "window-maximize",
            Self::WindowRestore => "window-restore",
            Self::MouseSequence => "mouse-sequence",
        }
    }

    /// 解析动作类型。
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "show-desktop" => Self::ShowDesktop,
            "restore-windows" => Self::RestoreWindows,
            "hide-icons" => Self::HideIcons,
            "show-icons" => Self::ShowIcons,
            "icons-fall" => Self::IconsFall,
            "force-field" => Self::ForceField,
            "window-open" => Self::WindowOpen,
            "window-close" => Self::WindowClose,
            "window-move" => Self::WindowMove,
            "window-minimize" => Self::WindowMinimize,
            "window-maximize" => Self::WindowMaximize,
            "window-restore" => Self::WindowRestore,
            "mouse-sequence" => Self::MouseSequence,
            _ => return None,
        })
    }

    /// 是否“此电脑”窗口动作。
    pub fn is_window(self) -> bool {
        matches!(
            self,
            Self::WindowOpen
                | Self::WindowClose
                | Self::WindowMove
                | Self::WindowMinimize
                | Self::WindowMaximize
                | Self::WindowRestore
        )
    }

    /// 是否带 `durationMs` 并按时间窗执行。
    pub fn has_duration(self) -> bool {
        matches!(
            self,
            Self::IconsFall
                | Self::ForceField
                | Self::WindowMove
                | Self::MouseSequence
                | Self::WindowOpen
                | Self::WindowClose
                | Self::WindowMinimize
                | Self::WindowMaximize
                | Self::WindowRestore
        )
    }

    /// 轨道分组（`timeline.ts:4-11`）。
    pub fn group(self) -> TrackGroup {
        match self {
            Self::ShowDesktop | Self::RestoreWindows => TrackGroup::Windows,
            Self::WindowOpen
            | Self::WindowClose
            | Self::WindowMove
            | Self::WindowMinimize
            | Self::WindowMaximize
            | Self::WindowRestore => TrackGroup::ThisPc,
            Self::HideIcons | Self::ShowIcons => TrackGroup::Icons,
            Self::IconsFall => TrackGroup::Animation,
            Self::MouseSequence => TrackGroup::Mouse,
            Self::ForceField => TrackGroup::Field,
        }
    }
}

/// 轨道分组。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrackGroup {
    /// 桌面窗口（显示/恢复桌面）。
    Windows,
    /// “此电脑”窗口。
    ThisPc,
    /// 图标显隐。
    Icons,
    /// 图标动画。
    Animation,
    /// 鼠标操作。
    Mouse,
    /// 区域力场。
    Field,
}

/// 归一化窗口矩形（`event-window-v1`：主屏工作区 0..1）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowBounds {
    /// 左。
    pub x: f64,
    /// 上。
    pub y: f64,
    /// 宽。
    pub width: f64,
    /// 高。
    pub height: f64,
}

impl WindowBounds {
    /// 映射到物理工作区（与 `boundsToPhysical` 同义）。
    pub fn to_physical(self, work_area: PhysicalRect) -> PhysicalRect {
        let x = work_area.x as f64 + self.x.clamp(0.0, 1.0) * work_area.width as f64;
        let y = work_area.y as f64 + self.y.clamp(0.0, 1.0) * work_area.height as f64;
        let width = (self.width.clamp(0.0, 1.0) * work_area.width as f64).round();
        let height = (self.height.clamp(0.0, 1.0) * work_area.height as f64).round();
        let width = (width.max(1.0) as i64)
            .min(work_area.right() - x.round() as i64)
            .max(1) as u32;
        let height = (height.max(1.0) as i64)
            .min(work_area.bottom() - y.round() as i64)
            .max(1) as u32;
        PhysicalRect::new(x.round() as i32, y.round() as i32, width, height)
    }
}

/// 单个鼠标采样点（归一化虚拟桌面坐标，buttons 为状态位）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MousePoint {
    /// 相对片段起点的毫秒。
    pub ms: i64,
    /// 归一化 x（0..1）。
    pub x: f64,
    /// 归一化 y（0..1）。
    pub y: f64,
    /// 按键状态：0 无，1 左，2 右，3 左右。
    pub buttons: u8,
}

/// 鼠标插值帧（`mouse.ts:5-21`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MouseFrame {
    /// 归一化 x。
    pub x: f64,
    /// 归一化 y。
    pub y: f64,
    /// 当前按键状态。
    pub buttons: u8,
    /// 左键按下期间的框选矩形（归一化）。
    pub selection: Option<MouseSelection>,
}

/// 框选矩形（归一化）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MouseSelection {
    /// 左。
    pub x: f64,
    /// 上。
    pub y: f64,
    /// 宽。
    pub width: f64,
    /// 高。
    pub height: f64,
}

impl MouseFrame {
    /// 转成覆盖层提示用的物理坐标（`desktop` 为虚拟桌面物理边界）。
    pub fn to_overlay(self, desktop: PhysicalRect) -> MouseOverlay {
        MouseOverlay::from_normalized(
            self.x,
            self.y,
            self.selection
                .map(|selection| (selection.x, selection.y, selection.width, selection.height)),
            desktop,
        )
    }
}

/// 一个时间线动作（保留原始 JSON，供 P5 的几何/物理字段使用）。
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    /// 动作 ID（发布数据为 UUID）。
    pub id: String,
    /// 动作类型。
    pub kind: ActionKind,
    /// 时间线起点（毫秒）。
    pub at_ms: i64,
    /// 动作时长（仅 `has_duration` 的动作有）。
    pub duration_ms: Option<i64>,
    /// 轨道 ID。
    pub track_id: Option<String>,
    /// 图标动画的相邻启动间隔。
    pub stagger_ms: i64,
    /// 鼠标采样点。
    pub points: Vec<MousePoint>,
    /// 窗口动作的归一化 bounds。
    pub bounds: Option<WindowBounds>,
    /// 原始动作 JSON（P5 字段原样保留）。
    pub raw: Value,
}

impl Action {
    /// 从发布 JSON 解析一个动作（结构校验；时序约束在 [`EventSpec::validate_timeline`]）。
    pub fn parse(value: &Value) -> Result<Self, EventError> {
        let object = value
            .as_object()
            .ok_or_else(|| EventError::invalid("动作需为对象"))?;
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| EventError::invalid("动作缺少 id"))?
            .to_string();
        if id.is_empty() {
            return Err(EventError::invalid("动作缺少 id"));
        }
        let kind_text = object
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| EventError::invalid("动作缺少 kind"))?;
        let kind = ActionKind::parse(kind_text)
            .ok_or_else(|| EventError::invalid(format!("未知动作类型 {kind_text}")))?;
        let at_ms = object
            .get("atMs")
            .and_then(Value::as_i64)
            .filter(|at| *at >= 0)
            .ok_or_else(|| EventError::invalid("动作 atMs 需为非负整数"))?;
        let duration_ms = match object.get("durationMs") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                value
                    .as_i64()
                    .ok_or_else(|| EventError::invalid("动作 durationMs 需为整数"))?,
            ),
        };
        if kind.has_duration() && duration_ms.is_none() {
            return Err(EventError::invalid("动作缺少 durationMs"));
        }
        let track_id = object
            .get("trackId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let stagger_ms = object
            .get("staggerMs")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0);
        let points = match object.get("points") {
            None | Some(Value::Null) => Vec::new(),
            Some(value) => {
                let array = value
                    .as_array()
                    .ok_or_else(|| EventError::invalid("points 需为数组"))?;
                if array.len() > MAX_MOUSE_POINTS {
                    return Err(EventError::invalid("鼠标轨迹点数超过 2048"));
                }
                array
                    .iter()
                    .map(|point| {
                        let point = point
                            .as_object()
                            .ok_or_else(|| EventError::invalid("鼠标点需为对象"))?;
                        let ms = point
                            .get("ms")
                            .and_then(Value::as_i64)
                            .filter(|ms| *ms >= 0)
                            .ok_or_else(|| EventError::invalid("鼠标点 ms 需为非负整数"))?;
                        let x = point
                            .get("x")
                            .and_then(Value::as_f64)
                            .filter(|x| (0.0..=1.0).contains(x))
                            .ok_or_else(|| EventError::invalid("鼠标点 x 需在 0..1"))?;
                        let y = point
                            .get("y")
                            .and_then(Value::as_f64)
                            .filter(|y| (0.0..=1.0).contains(y))
                            .ok_or_else(|| EventError::invalid("鼠标点 y 需在 0..1"))?;
                        let buttons = point
                            .get("buttons")
                            .and_then(Value::as_u64)
                            .filter(|buttons| *buttons <= 3)
                            .ok_or_else(|| EventError::invalid("鼠标点 buttons 需在 0..3"))?;
                        Ok(MousePoint {
                            ms,
                            x,
                            y,
                            buttons: buttons as u8,
                        })
                    })
                    .collect::<Result<Vec<_>, EventError>>()?
            }
        };
        let bounds = object.get("bounds").and_then(|bounds| {
            let bounds = bounds.as_object()?;
            Some(WindowBounds {
                x: bounds.get("x")?.as_f64()?,
                y: bounds.get("y")?.as_f64()?,
                width: bounds.get("width")?.as_f64()?,
                height: bounds.get("height")?.as_f64()?,
            })
        });
        Ok(Self {
            id,
            kind,
            at_ms,
            duration_ms,
            track_id,
            stagger_ms,
            points,
            bounds,
            raw: value.clone(),
        })
    }

    /// 动作在时间线上的可见跨度（`animation.ts:37`）。
    ///
    /// `icon_count` 为图标动画选中的真实图标数；P4b 没有桌面快照时传 `None`（按 1 个算）。
    pub fn span_ms(&self, icon_count: Option<usize>) -> i64 {
        match self.kind {
            ActionKind::ForceField | ActionKind::WindowMove | ActionKind::MouseSequence => {
                self.duration_ms.unwrap_or(0)
            }
            ActionKind::IconsFall => {
                let icons = icon_count.unwrap_or(1).max(1) as i64;
                self.duration_ms.unwrap_or(0) + (icons - 1).max(0) * self.stagger_ms
            }
            _ => 0,
        }
    }

    /// 鼠标帧插值（`mouse.ts:5-21`）：上界二分保证同一时刻按下/松开顺序可重建。
    pub fn mouse_frame(&self, time_ms: f64) -> Option<MouseFrame> {
        if self.kind != ActionKind::MouseSequence || self.points.is_empty() {
            return None;
        }
        let duration = self.duration_ms.unwrap_or(0) as f64;
        let ms = time_ms - self.at_ms as f64;
        if ms < 0.0 || ms > duration {
            return None;
        }
        let points = &self.points;
        let mut lo = 0usize;
        let mut hi = points.len();
        while lo < hi {
            let mid = (lo + hi) / 2;
            if points[mid].ms as f64 <= ms {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let index = lo.saturating_sub(1);
        let a = points[index];
        let b = points.get(index + 1).copied().unwrap_or(a);
        let t = if b.ms > a.ms {
            ((ms - a.ms as f64) / (b.ms - a.ms) as f64).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut frame = MouseFrame {
            x: a.x + (b.x - a.x) * t,
            y: a.y + (b.y - a.y) * t,
            buttons: a.buttons,
            selection: None,
        };
        if frame.buttons & 1 != 0 {
            let mut start = index;
            while start > 0 && points[start - 1].buttons & 1 != 0 {
                start -= 1;
            }
            let origin = points[start];
            frame.selection = Some(MouseSelection {
                x: origin.x.min(frame.x),
                y: origin.y.min(frame.y),
                width: (origin.x - frame.x).abs(),
                height: (origin.y - frame.y).abs(),
            });
        }
        Some(frame)
    }
}

/// 视频片段（发布 JSON）。
#[derive(Debug, Clone, PartialEq)]
pub struct ClipSpec {
    /// 片段 ID。
    pub id: String,
    /// 素材 ID。
    pub asset_id: String,
    /// 时间线起点。
    pub at_ms: i64,
    /// 源视频入点。
    pub in_ms: i64,
    /// 片段时长。
    pub duration_ms: i64,
}

/// 已解析的演出规格。
#[derive(Debug, Clone, PartialEq)]
pub struct EventSpec {
    /// 演出 ID。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 总时长（毫秒）。
    pub duration_ms: i64,
    /// 视频缩放方式。
    pub fit: Fit,
    /// 静音标记（音频层未实现，仅保留语义）。
    pub muted: bool,
    /// 动作（保持发布数组顺序）。
    pub actions: Vec<Action>,
    /// 视频片段（`videoClips` 或旧版单 `assetId`）。
    pub clips: Vec<ClipSpec>,
    /// 原始发布 JSON。
    pub raw: Value,
}

impl EventSpec {
    /// 从发布 JSON 解析并做 `timeline-v2` 时序校验。
    pub fn parse(value: &Value) -> Result<Self, EventError> {
        let object = value
            .as_object()
            .ok_or_else(|| EventError::invalid("演出需为对象"))?;
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| EventError::invalid("请为事件命名"))?
            .to_string();
        let duration_ms = object
            .get("durationMs")
            .and_then(Value::as_i64)
            .filter(|duration| (MIN_DURATION_MS..=MAX_DURATION_MS).contains(duration))
            .ok_or_else(|| {
                EventError::invalid(format!(
                    "演出时长需在 {}–{} ms 之间",
                    MIN_DURATION_MS, MAX_DURATION_MS
                ))
            })?;
        let fit = match object.get("fit").and_then(Value::as_str) {
            Some("cover") => Fit::Cover,
            Some("contain") | None => Fit::Contain,
            Some(other) => return Err(EventError::invalid(format!("未知 fit {other}"))),
        };
        let muted = object
            .get("muted")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let actions_value = object
            .get("actions")
            .and_then(Value::as_array)
            .ok_or_else(|| EventError::invalid("演出缺少 actions"))?;
        if actions_value.len() > MAX_ACTIONS {
            return Err(EventError::invalid("actions 最多 64 个"));
        }
        let actions = actions_value
            .iter()
            .map(Action::parse)
            .collect::<Result<Vec<_>, EventError>>()?;
        let clips = parse_clips(object, &id, duration_ms)?;
        let spec = Self {
            id,
            name,
            duration_ms,
            fit,
            muted,
            actions,
            clips,
            raw: value.clone(),
        };
        spec.validate_timeline()?;
        Ok(spec)
    }

    /// 从已发布版本解析。
    pub fn from_revision(revision: &PublishedEvent) -> Result<Self, EventError> {
        let mut spec = Self::parse(&revision.spec)?;
        if spec.id.is_empty() {
            spec.id.clone_from(&revision.revision_id);
        }
        Ok(spec)
    }

    /// 按 `atMs` 稳定排序（`animation.ts:19`：同时间保持数组顺序）。
    pub fn sorted_actions(&self) -> Vec<&Action> {
        let mut indexed = self.actions.iter().enumerate().collect::<Vec<_>>();
        indexed.sort_by_key(|(index, action)| (action.at_ms, *index));
        indexed.into_iter().map(|(_, action)| action).collect()
    }

    /// 指定时间点的视频片段（时间线为空时 `None`）。
    pub fn clip_at(&self, time_ms: f64) -> Option<&ClipSpec> {
        self.clips
            .iter()
            .find(|clip| {
                let at = clip.at_ms as f64;
                time_ms >= at && time_ms < at + clip.duration_ms as f64
            })
            .or_else(|| {
                // 片段之间的空隙沿用最后一个已开始的片段（保持画面）。
                self.clips
                    .iter()
                    .filter(|clip| clip.at_ms as f64 <= time_ms)
                    .max_by_key(|clip| clip.at_ms)
            })
    }

    /// 指定时间点的片段下标。
    pub fn clip_index_at(&self, time_ms: f64) -> Option<usize> {
        let active = self.clip_at(time_ms)?;
        self.clips.iter().position(|clip| clip.id == active.id)
    }

    /// `timeline-v2` / `event-mouse-v1` / `event-window-v1` 的时序校验。
    pub fn validate_timeline(&self) -> Result<(), EventError> {
        // 动作 ID 唯一。
        let mut ids = std::collections::HashSet::new();
        for action in &self.actions {
            if !ids.insert(action.id.as_str()) {
                return Err(EventError::invalid("动作 ID 重复"));
            }
            if action.at_ms >= self.duration_ms {
                return Err(EventError::invalid("动作必须位于演出时长内"));
            }
            if let Some(duration) = action.duration_ms {
                if duration < MIN_MOUSE_SEQUENCE_MS && action.kind != ActionKind::MouseSequence {
                    return Err(EventError::invalid("动作 durationMs 不能小于 200"));
                }
                if action.kind != ActionKind::MouseSequence && duration > MAX_ACTION_DURATION_MS {
                    return Err(EventError::invalid("动作 durationMs 不能超过 10000"));
                }
                if action.at_ms.checked_add(duration).is_none() {
                    return Err(EventError::invalid("动作时间超出可精确表示的范围"));
                }
            }
            if matches!(
                action.kind,
                ActionKind::ForceField | ActionKind::WindowMove | ActionKind::IconsFall
            ) {
                let duration = action.duration_ms.unwrap_or(0);
                if action.at_ms + duration > self.duration_ms {
                    return Err(EventError::invalid(match action.kind {
                        ActionKind::ForceField => "力场超出演出范围",
                        ActionKind::WindowMove => "窗口移动超出演出范围",
                        _ => "图标动画的单图标时长超出演出范围",
                    }));
                }
            }
        }
        // 视频片段不重叠、在演出内、入点安全。
        let mut sorted_clips = self.clips.iter().collect::<Vec<_>>();
        sorted_clips.sort_by_key(|clip| clip.at_ms);
        let mut clip_ids = std::collections::HashSet::new();
        for (index, clip) in sorted_clips.iter().enumerate() {
            if !clip_ids.insert(clip.id.as_str()) {
                return Err(EventError::invalid("视频片段 ID 重复"));
            }
            if clip.duration_ms < 100 {
                return Err(EventError::invalid("视频片段至少 0.1 秒"));
            }
            if clip.at_ms.checked_add(clip.duration_ms).is_none()
                || clip.in_ms.checked_add(clip.duration_ms).is_none()
            {
                return Err(EventError::invalid("视频时间超出可精确表示的范围"));
            }
            if clip.at_ms + clip.duration_ms > self.duration_ms {
                return Err(EventError::invalid("视频片段超出演出时长"));
            }
            if index > 0 {
                let previous = sorted_clips[index - 1];
                if previous.at_ms + previous.duration_ms > clip.at_ms {
                    return Err(EventError::invalid("同一视频轨道的片段不能重叠"));
                }
            }
        }
        // 窗口时间线（event-window-v1）。
        let mut windows = self
            .actions
            .iter()
            .enumerate()
            .filter(|(_, action)| action.kind.is_window())
            .map(|(index, action)| (action, index))
            .collect::<Vec<_>>();
        windows.sort_by_key(|(action, index)| (action.at_ms, *index));
        if !windows.is_empty() {
            let opens = windows
                .iter()
                .filter(|(action, _)| action.kind == ActionKind::WindowOpen)
                .count();
            if opens != 1 || windows[0].0.kind != ActionKind::WindowOpen {
                return Err(EventError::invalid("窗口动作需要先添加一次“打开此电脑”。"));
            }
            if let Some(close) = windows
                .iter()
                .position(|(action, _)| action.kind == ActionKind::WindowClose)
            {
                if close != windows.len() - 1 {
                    return Err(EventError::invalid(
                        "关闭此电脑之后不能继续操作该窗口，请把关闭动作移到最后。",
                    ));
                }
            }
        }
        // 鼠标时间线（event-mouse-v1）。
        let mut mouse_actions = self
            .actions
            .iter()
            .filter(|action| action.kind == ActionKind::MouseSequence)
            .collect::<Vec<_>>();
        mouse_actions.sort_by_key(|action| action.at_ms);
        let mut mouse_point_total = 0usize;
        let mut end = 0i64;
        for action in mouse_actions {
            let duration = action.duration_ms.unwrap_or(0);
            if duration < MIN_MOUSE_SEQUENCE_MS {
                return Err(EventError::invalid("鼠标片段至少 200ms"));
            }
            if action.at_ms < end {
                return Err(EventError::invalid(
                    "鼠标只有一个，鼠标操作片段不能同时播放。",
                ));
            }
            end = action.at_ms + duration;
            if end > self.duration_ms {
                return Err(EventError::invalid("鼠标操作超出演出结束时间。"));
            }
            mouse_point_total += action.points.len();
            let points = &action.points;
            let invalid = points.len() < 2
                || points.first().map(|point| point.ms) != Some(0)
                || points.first().map(|point| point.buttons) != Some(0)
                || points.last().map(|point| point.buttons) != Some(0)
                || points
                    .last()
                    .map(|point| point.ms > duration)
                    .unwrap_or(true)
                || points
                    .iter()
                    .enumerate()
                    .any(|(index, point)| index > 0 && point.ms < points[index - 1].ms);
            if invalid {
                return Err(EventError::invalid(
                    "鼠标录制顺序无效，必须以松开全部按键结束。",
                ));
            }
        }
        if mouse_point_total > MAX_TOTAL_MOUSE_POINTS {
            return Err(EventError::invalid("鼠标轨迹过长，请减少录制片段。"));
        }
        Ok(())
    }
}

fn parse_clips(
    object: &serde_json::Map<String, Value>,
    spec_id: &str,
    duration_ms: i64,
) -> Result<Vec<ClipSpec>, EventError> {
    if let Some(clips) = object.get("videoClips") {
        let clips = clips
            .as_array()
            .ok_or_else(|| EventError::invalid("videoClips 需为数组"))?;
        if clips.len() > MAX_VIDEO_CLIPS {
            return Err(EventError::invalid("videoClips 最多 32 个"));
        }
        return clips
            .iter()
            .map(|clip| {
                let clip = clip
                    .as_object()
                    .ok_or_else(|| EventError::invalid("视频片段需为对象"))?;
                let id = clip
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| EventError::invalid("视频片段缺少 id"))?
                    .to_string();
                let asset_id = clip
                    .get("assetId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| EventError::invalid("视频片段缺少 assetId"))?
                    .to_string();
                let at_ms = clip
                    .get("atMs")
                    .and_then(Value::as_i64)
                    .filter(|at| *at >= 0)
                    .ok_or_else(|| EventError::invalid("视频片段 atMs 需为非负整数"))?;
                let in_ms = clip
                    .get("inMs")
                    .and_then(Value::as_i64)
                    .filter(|in_ms| *in_ms >= 0)
                    .ok_or_else(|| EventError::invalid("视频片段 inMs 需为非负整数"))?;
                let clip_duration = clip
                    .get("durationMs")
                    .and_then(Value::as_i64)
                    .filter(|duration| *duration >= 100)
                    .ok_or_else(|| EventError::invalid("视频片段 durationMs 至少 100"))?;
                Ok(ClipSpec {
                    id,
                    asset_id,
                    at_ms,
                    in_ms,
                    duration_ms: clip_duration,
                })
            })
            .collect();
    }
    if let Some(asset_id) = object.get("assetId").and_then(Value::as_str) {
        return Ok(vec![ClipSpec {
            id: spec_id.to_string(),
            asset_id: asset_id.to_string(),
            at_ms: 0,
            in_ms: 0,
            duration_ms,
        }]);
    }
    Err(EventError::invalid("请向时间线添加视频片段"))
}

/// 视频片段的本地素材路径（`Store::asset_path` 解析，只读）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoClipSource {
    /// 片段下标。
    pub index: usize,
    /// 片段 ID。
    pub clip_id: String,
    /// 素材 ID。
    pub asset_id: String,
    /// 本地路径。
    pub path: std::path::PathBuf,
    /// 时间线起点。
    pub at_ms: i64,
    /// 源入点。
    pub in_ms: i64,
    /// 片段时长。
    pub duration_ms: i64,
}

impl VideoClipSource {
    /// 在时间线 `time_ms` 播放时应 seek 到的源位置。
    pub fn source_time_ms(&self, time_ms: f64) -> u64 {
        let offset = (time_ms - self.at_ms as f64).max(0.0);
        (self.in_ms as f64 + offset).max(0.0).round() as u64
    }
}

/// 解析演出引用的素材路径（只读 Store）。
pub fn resolve_clip_sources(
    spec: &EventSpec,
    store: &Store,
) -> Result<Vec<VideoClipSource>, EventError> {
    let mut sources = Vec::with_capacity(spec.clips.len());
    for (index, clip) in spec.clips.iter().enumerate() {
        let path = store.asset_path(&clip.asset_id)?;
        sources.push(VideoClipSource {
            index,
            clip_id: clip.id.clone(),
            asset_id: clip.asset_id.clone(),
            path,
            at_ms: clip.at_ms,
            in_ms: clip.in_ms,
            duration_ms: clip.duration_ms,
        });
    }
    if sources.is_empty() {
        return Err(EventError::invalid("请向时间线添加视频片段"));
    }
    Ok(sources)
}

/// 覆盖窗口（物理坐标 + 缩放/穿透策略）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventWindow {
    /// 窗口物理矩形。
    pub rect: PhysicalRect,
    /// 视频缩放方式。
    pub fit: Fit,
    /// 点击穿透（演出默认 true；猜拳面板 false）。
    pub click_through: bool,
    /// 是否置顶（分层窗口目前始终置顶）。
    pub always_on_top: bool,
    /// 所在显示器设备名（诊断用）。
    pub monitor_device: Option<String>,
}

impl EventWindow {
    /// 覆盖指定显示器的工作区。
    pub fn work_area(
        monitors: &[MonitorInfo],
        monitor: usize,
        fit: Fit,
    ) -> Result<Self, EventError> {
        let monitor_info = monitors.get(monitor).ok_or_else(|| {
            EventError::invalid(format!(
                "显示器 {monitor} 不存在（共 {} 台）",
                monitors.len()
            ))
        })?;
        Ok(Self {
            rect: monitor_info.work_area,
            fit,
            click_through: true,
            always_on_top: true,
            monitor_device: Some(monitor_info.device.clone()),
        })
    }

    /// 由 [`overlay::plan_overlay_rect`] 的结果构造。
    pub fn from_plan(plan: overlay::OverlayPlan, click_through: bool) -> Self {
        Self {
            rect: plan.window,
            fit: plan.fit,
            click_through,
            always_on_top: true,
            monitor_device: Some(plan.monitor.device),
        }
    }
}

/// 音乐模式的覆盖层输入（`MusicPresentation`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MusicPresentation {
    /// 装扮名。
    pub outfit_name: String,
    /// 节拍目标矩形（归一化）。
    pub targets: Vec<MusicTarget>,
    /// 是否减少动效。
    pub reduce_motion: bool,
}

/// 音乐节拍目标。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MusicTarget {
    /// 左。
    pub x: f64,
    /// 上。
    pub y: f64,
    /// 宽。
    pub width: f64,
    /// 高。
    pub height: f64,
}

/// 音乐脉冲（`MusicPulse`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MusicPulse {
    /// 序号。
    pub sequence: u64,
    /// 电平（0..1）。
    pub level: f32,
    /// 强度（0..1）。
    pub strength: f32,
    /// 是否播放中。
    pub playing: bool,
}

/// 猜拳状态（`rps.ts:10` 的 JSON 视图；P4a 状态机负责字段语义）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpsState {
    /// 是否可用。
    pub available: bool,
    /// 阶段（idle/preparing/choosing/playing/result/stopping/failed）。
    pub phase: String,
    /// 会话 ID。
    pub session_id: Option<String>,
    /// 回合 ID。
    pub round_id: Option<String>,
    /// 回合数。
    pub round: u64,
    /// 比分。
    pub score: RpsScore,
    /// 装扮 ID。
    pub outfit_id: Option<String>,
    /// 装扮名。
    pub outfit_name: Option<String>,
    /// 玩家出拳。
    pub player: Option<String>,
    /// 对手出拳。
    pub opponent: Option<String>,
    /// 结果。
    pub outcome: Option<String>,
    /// 当前片段。
    pub clip: String,
    /// 错误。
    pub error: Option<String>,
}

/// 猜拳比分。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpsScore {
    /// 玩家胜。
    pub player: u64,
    /// 图零零胜。
    pub tuling: u64,
    /// 平局。
    pub ties: u64,
}

impl RpsState {
    /// 从 JSON 解析（缺失字段用保守默认值）。
    pub fn from_value(value: &Value) -> Self {
        let score = value.get("score");
        Self {
            available: value
                .get("available")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            phase: value
                .get("phase")
                .and_then(Value::as_str)
                .unwrap_or("idle")
                .to_string(),
            session_id: value
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::to_string),
            round_id: value
                .get("roundId")
                .and_then(Value::as_str)
                .map(str::to_string),
            round: value.get("round").and_then(Value::as_u64).unwrap_or(0),
            score: RpsScore {
                player: score
                    .and_then(|score| score.get("player"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                tuling: score
                    .and_then(|score| score.get("tuling"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                ties: score
                    .and_then(|score| score.get("ties"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            },
            outfit_id: value
                .get("outfitId")
                .and_then(Value::as_str)
                .map(str::to_string),
            outfit_name: value
                .get("outfitName")
                .and_then(Value::as_str)
                .map(str::to_string),
            player: value
                .get("player")
                .and_then(Value::as_str)
                .map(str::to_string),
            opponent: value
                .get("opponent")
                .and_then(Value::as_str)
                .map(str::to_string),
            outcome: value
                .get("outcome")
                .and_then(Value::as_str)
                .map(str::to_string),
            clip: value
                .get("clip")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            error: value
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_string),
        }
    }
}

/// 猜拳覆盖层输入（`RpsPresentation`）。
#[derive(Debug, Clone, PartialEq)]
pub struct RpsPresentation {
    /// 目标显示器。
    pub display_id: String,
    /// 状态。
    pub state: RpsState,
    /// 媒体清单（原样 JSON，片段路径由 P4a 解析）。
    pub media: Vec<Value>,
    /// 音量。
    pub volume: f64,
}

/// 触发类型（事件 / 音乐 / 猜拳互斥）。
#[derive(Debug, Clone, PartialEq)]
pub enum TriggerKind {
    /// 普通互动演出。
    Event,
    /// 音乐模式（覆盖层显示脉冲）。
    Music(MusicPresentation),
    /// 猜拳（覆盖层交给游戏状态机）。
    Rps(RpsPresentation),
}

impl TriggerKind {
    /// 状态里展示的模式名。
    pub fn kind_name(&self) -> EventKind {
        match self {
            Self::Event => EventKind::Event,
            Self::Music(_) => EventKind::Music,
            Self::Rps(_) => EventKind::Rps,
        }
    }
}

/// 事件状态机阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    /// 空闲。
    Idle,
    /// 准备覆盖层/媒体。
    Preparing,
    /// 播放中。
    Running,
    /// 恢复桌面/关窗。
    Restoring,
    /// 失败。
    Failed,
}

/// 事件类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum EventKind {
    /// 互动演出。
    Event,
    /// 音乐模式。
    Music,
    /// 猜拳。
    Rps,
}

/// 可序列化的演出状态（`EventState` 的 P4b 子集）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventState {
    /// 当前阶段。
    pub phase: Phase,
    /// 模式（仅准备/运行时）。
    pub kind: Option<EventKind>,
    /// 演出名。
    pub name: String,
    /// 已发布版本 ID。
    pub revision_id: String,
    /// 总时长（毫秒）。
    pub duration_ms: i64,
    /// 当前媒体时间（毫秒）。
    pub current_ms: f64,
    /// 失败文案。
    pub error: Option<String>,
    /// 结束原因（completed / cancelled / ...）。
    pub outcome: Option<String>,
}

impl Default for EventState {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            kind: None,
            name: String::new(),
            revision_id: String::new(),
            duration_ms: 0,
            current_ms: 0.0,
            error: None,
            outcome: None,
        }
    }
}

/// 时间线产生的一条动作命令。
#[derive(Debug, Clone, PartialEq)]
pub enum ActionCommand {
    /// 显示桌面。
    ShowDesktop { at_ms: i64 },
    /// 恢复窗口。
    RestoreWindows { at_ms: i64 },
    /// 隐藏图标。
    HideIcons { at_ms: i64 },
    /// 显示图标。
    ShowIcons { at_ms: i64 },
    /// 图标掉落。
    IconsFall {
        /// 动作 ID。
        action_id: String,
        /// 起点。
        at_ms: i64,
        /// 单图标时长。
        duration_ms: i64,
        /// 相邻图标间隔。
        stagger_ms: i64,
    },
    /// 区域力场。
    ForceField {
        /// 动作 ID。
        action_id: String,
        /// 起点。
        at_ms: i64,
        /// 时长。
        duration_ms: i64,
    },
    /// “此电脑”窗口动作（bounds 已映射为物理像素）。
    Window {
        /// 窗口动作类型。
        kind: ActionKind,
        /// 动作 ID。
        action_id: String,
        /// 起点。
        at_ms: i64,
        /// 时长。
        duration_ms: i64,
        /// 物理 bounds（打开/移动时）。
        bounds: Option<PhysicalRect>,
    },
    /// 鼠标片段开始。
    MouseStart {
        /// 动作 ID。
        action_id: String,
        /// 起点。
        at_ms: i64,
    },
    /// 鼠标插值帧。
    MouseFrame(MouseFrame),
    /// 鼠标片段结束。
    MouseEnd {
        /// 动作 ID。
        action_id: String,
    },
    /// 演出时间到。
    Finished,
}

impl ActionCommand {
    /// 一行诊断文本。
    pub fn describe(&self) -> String {
        match self {
            Self::ShowDesktop { at_ms } => format!("show-desktop @{at_ms}"),
            Self::RestoreWindows { at_ms } => format!("restore-windows @{at_ms}"),
            Self::HideIcons { at_ms } => format!("hide-icons @{at_ms}"),
            Self::ShowIcons { at_ms } => format!("show-icons @{at_ms}"),
            Self::IconsFall {
                action_id,
                at_ms,
                duration_ms,
                stagger_ms,
            } => format!("icons-fall {action_id} @{at_ms} {duration_ms}ms stagger={stagger_ms}"),
            Self::ForceField {
                action_id,
                at_ms,
                duration_ms,
            } => format!("force-field {action_id} @{at_ms} {duration_ms}ms"),
            Self::Window {
                kind,
                action_id,
                at_ms,
                duration_ms,
                bounds,
            } => format!(
                "{} {action_id} @{at_ms} {duration_ms}ms bounds={bounds:?}",
                kind.as_str()
            ),
            Self::MouseStart { action_id, at_ms } => format!("mouse-start {action_id} @{at_ms}"),
            Self::MouseFrame(frame) => format!(
                "mouse-frame ({:.3},{:.3}) buttons={}",
                frame.x, frame.y, frame.buttons
            ),
            Self::MouseEnd { action_id } => format!("mouse-end {action_id}"),
            Self::Finished => "finished".to_string(),
        }
    }

    /// 是否是结束命令。
    pub fn is_finished(&self) -> bool {
        matches!(self, Self::Finished)
    }
}

/// 时间线推进器：把媒体时间映射为有序动作命令（可单测，无窗口/无 Store）。
#[derive(Debug, Clone)]
pub struct TimelineRunner {
    spec: EventSpec,
    order: Vec<usize>,
    work_area: PhysicalRect,
    cursor: usize,
    last_ms: f64,
    active_mouse: Option<usize>,
    finished: bool,
}

impl TimelineRunner {
    /// 为演出建立推进器；`work_area` 用于窗口动作 bounds 的物理映射。
    pub fn new(spec: EventSpec, work_area: PhysicalRect) -> Self {
        let mut order = (0..spec.actions.len()).collect::<Vec<_>>();
        order.sort_by_key(|index| (spec.actions[*index].at_ms, *index));
        Self {
            spec,
            order,
            work_area,
            cursor: 0,
            last_ms: 0.0,
            active_mouse: None,
            finished: false,
        }
    }

    /// 已推进到的媒体时间。
    pub fn last_ms(&self) -> f64 {
        self.last_ms
    }

    /// 是否已到演出结束。
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// 演出规格。
    pub fn spec(&self) -> &EventSpec {
        &self.spec
    }

    /// 推进到 `time_ms`（单调；自动夹到 `[last, duration]`）。
    ///
    /// 返回本 tick 需要执行的动作命令。同一时刻的动作保持发布数组顺序；鼠标片段在
    /// 每个 tick 产生插值帧。到 `durationMs` 时追加一次 [`ActionCommand::Finished`]。
    pub fn advance(&mut self, time_ms: f64) -> Vec<ActionCommand> {
        if self.finished {
            return Vec::new();
        }
        let now = time_ms.clamp(self.last_ms, self.spec.duration_ms as f64);
        let mut commands = Vec::new();
        while self.cursor < self.order.len() {
            let action = &self.spec.actions[self.order[self.cursor]];
            if action.at_ms as f64 > now {
                break;
            }
            if action.kind != ActionKind::MouseSequence {
                commands.push(command_for(action, self.work_area));
            }
            self.cursor += 1;
        }
        // 鼠标片段：开始边沿 + 每 tick 插值帧 + 结束边沿。
        let active = self
            .spec
            .actions
            .iter()
            .enumerate()
            .find_map(|(index, action)| {
                if action.kind != ActionKind::MouseSequence {
                    return None;
                }
                let duration = action.duration_ms.unwrap_or(0) as f64;
                let at = action.at_ms as f64;
                (now >= at && now < at + duration).then_some(index)
            });
        match (self.active_mouse, active) {
            (None, Some(index)) => {
                self.active_mouse = Some(index);
                let action = &self.spec.actions[index];
                commands.push(ActionCommand::MouseStart {
                    action_id: action.id.clone(),
                    at_ms: action.at_ms,
                });
                if let Some(frame) = action.mouse_frame(now) {
                    commands.push(ActionCommand::MouseFrame(frame));
                }
            }
            (Some(previous), Some(index)) if previous != index => {
                commands.push(ActionCommand::MouseEnd {
                    action_id: self.spec.actions[previous].id.clone(),
                });
                self.active_mouse = Some(index);
                let action = &self.spec.actions[index];
                commands.push(ActionCommand::MouseStart {
                    action_id: action.id.clone(),
                    at_ms: action.at_ms,
                });
                if let Some(frame) = action.mouse_frame(now) {
                    commands.push(ActionCommand::MouseFrame(frame));
                }
            }
            (Some(index), Some(_)) => {
                if let Some(frame) = self.spec.actions[index].mouse_frame(now) {
                    commands.push(ActionCommand::MouseFrame(frame));
                }
            }
            (Some(index), None) => {
                commands.push(ActionCommand::MouseEnd {
                    action_id: self.spec.actions[index].id.clone(),
                });
                self.active_mouse = None;
            }
            (None, None) => {}
        }
        self.last_ms = now;
        if now >= self.spec.duration_ms as f64 {
            self.finished = true;
            if commands.last() != Some(&ActionCommand::Finished) {
                commands.push(ActionCommand::Finished);
            }
        }
        commands
    }
}

fn command_for(action: &Action, work_area: PhysicalRect) -> ActionCommand {
    let duration = action.duration_ms.unwrap_or(0);
    match action.kind {
        ActionKind::ShowDesktop => ActionCommand::ShowDesktop {
            at_ms: action.at_ms,
        },
        ActionKind::RestoreWindows => ActionCommand::RestoreWindows {
            at_ms: action.at_ms,
        },
        ActionKind::HideIcons => ActionCommand::HideIcons {
            at_ms: action.at_ms,
        },
        ActionKind::ShowIcons => ActionCommand::ShowIcons {
            at_ms: action.at_ms,
        },
        ActionKind::IconsFall => ActionCommand::IconsFall {
            action_id: action.id.clone(),
            at_ms: action.at_ms,
            duration_ms: duration,
            stagger_ms: action.stagger_ms,
        },
        ActionKind::ForceField => ActionCommand::ForceField {
            action_id: action.id.clone(),
            at_ms: action.at_ms,
            duration_ms: duration,
        },
        ActionKind::WindowOpen
        | ActionKind::WindowClose
        | ActionKind::WindowMove
        | ActionKind::WindowMinimize
        | ActionKind::WindowMaximize
        | ActionKind::WindowRestore => ActionCommand::Window {
            kind: action.kind,
            action_id: action.id.clone(),
            at_ms: action.at_ms,
            duration_ms: duration,
            bounds: action.bounds.map(|bounds| bounds.to_physical(work_area)),
        },
        ActionKind::MouseSequence => ActionCommand::MouseStart {
            action_id: action.id.clone(),
            at_ms: action.at_ms,
        },
    }
}

/// 桌面动作端口：真实系统副作用（窗口/图标/鼠标）由实现方负责。
pub trait DesktopHost: Send {
    /// 执行一条动作命令。
    fn handle(&mut self, command: &ActionCommand) -> Result<(), EventError>;
    /// 演出结束/取消后的清理（恢复窗口等）。
    fn finish(&mut self) -> Result<(), EventError> {
        Ok(())
    }
}

/// 只记录不产生系统副作用的宿主（默认；演示/测试安全）。
#[derive(Debug, Default)]
pub struct LoggingDesktopHost {
    /// 已执行命令的文本（诊断/测试）。
    pub dispatched: Vec<String>,
    /// 是否已结束。
    pub finished: bool,
}

impl DesktopHost for LoggingDesktopHost {
    fn handle(&mut self, command: &ActionCommand) -> Result<(), EventError> {
        self.dispatched.push(command.describe());
        Ok(())
    }

    fn finish(&mut self) -> Result<(), EventError> {
        self.finished = true;
        self.dispatched.push("finish".into());
        Ok(())
    }
}

/// Windows 宿主：只真正执行 `show-desktop` / `restore-windows`（最小化/恢复其它应用窗口）。
///
/// 图标动画、窗口编排、鼠标注入保持为日志（需要原生桌面代理）。默认不启用；只有
/// `--events-demo-control-desktop` 才会构造本类型，避免演示时打扰用户的窗口。
pub struct WindowsDesktopHost {
    log: LoggingDesktopHost,
    hidden: Vec<isize>,
}

impl Default for WindowsDesktopHost {
    fn default() -> Self {
        Self {
            log: LoggingDesktopHost::default(),
            hidden: Vec::new(),
        }
    }
}

impl std::fmt::Debug for WindowsDesktopHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowsDesktopHost")
            .field("log", &self.log)
            .field("hidden", &self.hidden)
            .finish()
    }
}

impl WindowsDesktopHost {
    /// 已记录的动作（测试/演示报告用）。
    pub fn dispatched(&self) -> &[String] {
        &self.log.dispatched
    }

    /// 本次演出收起的窗口数。
    pub fn hidden_count(&self) -> usize {
        self.hidden.len()
    }
}

impl DesktopHost for WindowsDesktopHost {
    fn handle(&mut self, command: &ActionCommand) -> Result<(), EventError> {
        self.log.handle(command)?;
        match command {
            ActionCommand::ShowDesktop { .. } => self.show_desktop()?,
            ActionCommand::RestoreWindows { .. } => self.restore_windows(),
            _ => {}
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), EventError> {
        self.restore_windows();
        self.log.finish()
    }
}

#[cfg(windows)]
impl WindowsDesktopHost {
    fn show_desktop(&mut self) -> Result<(), EventError> {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, ShowWindow, SW_MINIMIZE};
        let handles = desktop_windows();
        for hwnd in handles {
            let handle = hwnd as HWND;
            unsafe {
                if IsIconic(handle) == 0 {
                    ShowWindow(handle, SW_MINIMIZE);
                    self.hidden.push(hwnd);
                }
            }
        }
        Ok(())
    }

    fn restore_windows(&mut self) {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_RESTORE};
        for hwnd in self.hidden.drain(..) {
            unsafe {
                ShowWindow(hwnd as HWND, SW_RESTORE);
            }
        }
    }
}

#[cfg(not(windows))]
impl WindowsDesktopHost {
    fn show_desktop(&mut self) -> Result<(), EventError> {
        Ok(())
    }

    fn restore_windows(&mut self) {}
}

/// 枚举可收起的顶层应用窗口（跳过本进程、任务栏/桌面 Shell、工具窗、无标题窗口）。
#[cfg(windows)]
fn desktop_windows() -> Vec<isize> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, TRUE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowThreadProcessId,
        IsWindowVisible, GWL_EXSTYLE, WS_EX_TOOLWINDOW,
    };

    unsafe extern "system" fn callback(
        hwnd: HWND,
        data: LPARAM,
    ) -> windows_sys::Win32::Foundation::BOOL {
        let list = &mut *(data as *mut Vec<isize>);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == std::process::id() || IsWindowVisible(hwnd) == 0 {
            return TRUE;
        }
        if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOOLWINDOW as isize != 0 {
            return TRUE;
        }
        if GetWindowTextLengthW(hwnd) == 0 {
            return TRUE;
        }
        // 跳过任务栏/桌面 Shell 窗口。
        let class = window_class(hwnd);
        if matches!(
            class.as_str(),
            "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Progman"
                | "WorkerW"
                | "Button"
                | "Windows.UI.Core.CoreWindow"
                | "ApplicationFrameWindow"
                | "MultitaskingViewFrame"
        ) {
            return TRUE;
        }
        list.push(hwnd as isize);
        TRUE
    }

    unsafe fn window_class(hwnd: HWND) -> String {
        use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;
        let mut buffer = [0u16; 256];
        let len = GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
        if len <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buffer[..len as usize])
    }

    let mut windows: Vec<isize> = Vec::new();
    unsafe {
        EnumWindows(Some(callback), &mut windows as *mut Vec<isize> as LPARAM);
    }
    let _ = std::mem::size_of::<*mut c_void>();
    windows
}

#[cfg(not(windows))]
fn desktop_windows() -> Vec<isize> {
    Vec::new()
}

/// 覆盖层抽象：默认实现见 [`VideoOverlayFactory`]，测试可用假实现。
pub trait Overlay: Send {
    /// 覆盖窗口物理矩形。
    fn window_rect(&mut self) -> Option<PhysicalRect> {
        None
    }
    /// 开始播放（覆盖层已可见）。
    fn play(&mut self) -> Result<(), EventError>;
    /// 关闭窗口并释放媒体（幂等）。
    fn close(&mut self);
    /// 切换视频片段；`offset_ms` 为时间线当前位置。
    fn load_clip(&mut self, clip: &VideoClipSource, offset_ms: f64) -> Result<(), EventError>;
    /// 更新鼠标提示。
    fn set_mouse(&mut self, _mouse: Option<MouseOverlay>) {}
    /// 切换点击穿透。
    fn set_click_through(&mut self, _enabled: bool) {}
    /// 音乐脉冲（接线点）。
    fn music_pulse(&mut self, _pulse: &MusicPulse) {}
    /// 猜拳状态（接线点）。
    fn rps_state(&mut self, _state: &RpsPresentation) {}
    /// 截取当前桌面合成图（演示/证据用）。
    fn screenshot(&mut self, _path: &Path) -> Result<ScreenshotReport, EventError> {
        Err(EventError::prepare("覆盖层不支持截图"))
    }
}

/// 覆盖层准备请求。
#[derive(Debug, Clone)]
pub struct OverlayRequest {
    /// 已解析演出。
    pub spec: EventSpec,
    /// 视频片段（已解析路径）。
    pub clips: Vec<VideoClipSource>,
    /// 覆盖窗口。
    pub window: EventWindow,
    /// 虚拟桌面物理边界（鼠标归一化坐标映射）。
    pub desktop_bounds: PhysicalRect,
    /// 是否音乐模式。
    pub music: Option<MusicPresentation>,
    /// 是否猜拳。
    pub game: Option<RpsPresentation>,
}

/// 覆盖层工厂：准备覆盖窗口 + 媒体（对应 TS `OverlayFactory.prepare`）。
pub trait OverlayFactory: Send + Sync {
    /// 准备覆盖层；失败时返回 [`EventError::prepare`]。
    fn prepare(&self, request: &OverlayRequest) -> Result<Box<dyn Overlay>, EventError>;
}

/// 默认工厂：透明分层窗口 + `VideoPlayer`。
#[derive(Debug, Default)]
pub struct VideoOverlayFactory;

impl OverlayFactory for VideoOverlayFactory {
    fn prepare(&self, request: &OverlayRequest) -> Result<Box<dyn Overlay>, EventError> {
        let first = request
            .clips
            .first()
            .ok_or_else(|| EventError::invalid("请向时间线添加视频片段"))?;
        let mut config = OverlayConfig::new(first.path.clone(), request.window.rect);
        config.fit = request.window.fit;
        config.click_through = request.window.click_through;
        config.looping = false;
        config.start_ms = first.source_time_ms(0.0);
        config.max_width = Some(request.window.rect.width);
        config.title = format!("TooDesktop 演出覆盖层 — {}", request.spec.name);
        config.save_frame = true;
        let handle = OverlayHandle::spawn(config)
            .map_err(|error| EventError::prepare(format!("覆盖窗口准备失败: {error}")))?;
        Ok(Box::new(VideoOverlay {
            handle: Some(handle),
            current_clip: Some(first.index),
            mouse: None,
        }))
    }
}

/// 默认覆盖层：委托给 [`OverlayHandle`]。
struct VideoOverlay {
    handle: Option<OverlayHandle>,
    current_clip: Option<usize>,
    mouse: Option<MouseOverlay>,
}

impl Overlay for VideoOverlay {
    fn window_rect(&mut self) -> Option<PhysicalRect> {
        self.handle.as_ref().map(OverlayHandle::rect)
    }

    fn play(&mut self) -> Result<(), EventError> {
        // `VideoPlayer` 在 spawn 时自动播放；这里只保留语义与错误入口。
        Ok(())
    }

    fn close(&mut self) {
        if let Some(handle) = self.handle.take() {
            match handle.stop() {
                Ok(report) => {
                    if let Some(error) = report.error {
                        eprintln!("[events] 覆盖层结束: {error}");
                    }
                }
                Err(error) => eprintln!("[events] 覆盖层关闭失败: {error}"),
            }
        }
    }

    fn load_clip(&mut self, clip: &VideoClipSource, offset_ms: f64) -> Result<(), EventError> {
        let Some(handle) = self.handle.as_ref() else {
            return Err(EventError::prepare("覆盖层已关闭"));
        };
        if self.current_clip == Some(clip.index) {
            return Ok(());
        }
        let source = clip.source_time_ms(offset_ms);
        handle
            .load_video(clip.path.clone(), source, false)
            .map_err(|error| EventError::prepare(format!("切换视频片段失败: {error}")))?;
        self.current_clip = Some(clip.index);
        Ok(())
    }

    fn set_mouse(&mut self, mouse: Option<MouseOverlay>) {
        self.mouse = mouse;
        if let Some(handle) = self.handle.as_ref() {
            handle.set_mouse(mouse);
        }
    }

    fn set_click_through(&mut self, enabled: bool) {
        if let Some(handle) = self.handle.as_ref() {
            handle.set_click_through(enabled);
        }
    }

    fn music_pulse(&mut self, pulse: &MusicPulse) {
        // 音乐模式：P4b 只保证覆盖层在线；脉冲动效由音乐 UI（`music_mode.rs`）消费。
        eprintln!(
            "[events] music pulse seq={} level={:.2} playing={}",
            pulse.sequence, pulse.level, pulse.playing
        );
    }

    fn rps_state(&mut self, state: &RpsPresentation) {
        // 猜拳：P4a 状态机驱动；这里只记录接线点（操作面板另开窗口时再扩展）。
        eprintln!(
            "[events] rps state display={} phase={} round={}",
            state.display_id, state.state.phase, state.state.round
        );
    }

    fn screenshot(&mut self, path: &Path) -> Result<ScreenshotReport, EventError> {
        self.handle
            .as_ref()
            .ok_or_else(|| EventError::prepare("覆盖层已关闭"))?
            .screenshot(path)
            .map_err(EventError::prepare)
    }
}

/// 触发选项。
#[derive(Debug, Clone)]
pub struct TriggerOptions {
    /// 事件/音乐/猜拳。
    pub kind: TriggerKind,
    /// 是否注入“显示桌面”（API `revealDesktop:true`）。
    pub reveal_desktop: bool,
    /// 覆盖窗口。
    pub window: EventWindow,
    /// 虚拟桌面物理边界（鼠标映射）。
    pub desktop_bounds: PhysicalRect,
    /// 主屏工作区（窗口动作 bounds 映射）。
    pub work_area: PhysicalRect,
    /// 已发布版本 ID（诊断/状态）。
    pub revision_id: String,
}

impl TriggerOptions {
    /// 普通演出触发（显示桌面由时间线决定）。
    pub fn event(window: EventWindow, desktop_bounds: PhysicalRect) -> Self {
        let work_area = window.rect;
        Self {
            kind: TriggerKind::Event,
            reveal_desktop: false,
            window,
            desktop_bounds,
            work_area,
            revision_id: String::new(),
        }
    }
}

struct Session {
    spec: EventSpec,
    clips: Vec<VideoClipSource>,
    window: EventWindow,
    desktop_bounds: PhysicalRect,
    runner: TimelineRunner,
    overlay: Box<dyn Overlay>,
    kind: TriggerKind,
    started_at: Instant,
    current_clip: Option<usize>,
    mouse_active: bool,
    dispatched: Vec<String>,
}

/// `EventCoordinator` 的 Rust 移植。
pub struct Coordinator {
    factory: Box<dyn OverlayFactory>,
    host: Box<dyn DesktopHost>,
    state: EventState,
    session: Option<Session>,
}

impl Coordinator {
    /// 构造协调器（工厂 + 桌面宿主）。
    pub fn new(factory: Box<dyn OverlayFactory>, host: Box<dyn DesktopHost>) -> Self {
        Self {
            factory,
            host,
            state: EventState::default(),
            session: None,
        }
    }

    /// 覆盖层工厂（测试/演示检查用）。
    pub fn factory(&self) -> &dyn OverlayFactory {
        self.factory.as_ref()
    }

    /// 桌面宿主（测试/演示检查用）。
    pub fn host(&self) -> &dyn DesktopHost {
        self.host.as_ref()
    }

    /// 当前状态。
    pub fn state(&self) -> &EventState {
        &self.state
    }

    /// 是否有演出在运行。
    pub fn busy(&self) -> bool {
        self.session.is_some()
    }

    /// 发布（薄包装 [`Store::publish`]；事件读取/触发器本身只读 revisions）。
    pub fn publish(&self, store: &Store, spec: &Value) -> Result<PublishedEvent, EventError> {
        store.publish(spec).map_err(EventError::from)
    }

    /// 按已发布版本 ID 触发（从 `revisions` 只读读取）。
    pub fn trigger_revision(
        &mut self,
        store: &Store,
        revision_id: &str,
        mut options: TriggerOptions,
    ) -> Result<(), EventError> {
        let revision = store.revision(revision_id)?;
        let spec = EventSpec::from_revision(&revision)?;
        let clips = resolve_clip_sources(&spec, store)?;
        if options.revision_id.is_empty() {
            options.revision_id = revision.revision_id.clone();
        }
        self.trigger_spec(spec, clips, options)
    }

    /// 直接触发已解析规格（测试/演示）。
    pub fn trigger_spec(
        &mut self,
        mut spec: EventSpec,
        clips: Vec<VideoClipSource>,
        options: TriggerOptions,
    ) -> Result<(), EventError> {
        if self.busy() {
            return Err(EventError::new(
                "busy",
                "已有触发壁纸正在运行，请等待演出结束",
            ));
        }
        if matches!(options.kind, TriggerKind::Rps(_))
            && (options.reveal_desktop || !spec.actions.is_empty())
        {
            return Err(EventError::new(
                "invalid_game",
                "小游戏不能控制桌面输入或窗口",
            ));
        }
        if options.reveal_desktop
            && spec.actions.len() >= MAX_ACTIONS
            && !spec
                .actions
                .iter()
                .any(|action| action.kind == ActionKind::ShowDesktop && action.at_ms == 0)
        {
            return Err(EventError::new(
                "timeline_limit",
                "显示桌面需要一个动作位置，请先在编辑器中腾出一个动作",
            ));
        }
        if options.reveal_desktop
            && !spec
                .actions
                .iter()
                .any(|action| action.kind == ActionKind::ShowDesktop && action.at_ms == 0)
        {
            let id = uuid::Uuid::new_v4().to_string();
            spec.actions.insert(
                0,
                Action {
                    id: id.clone(),
                    kind: ActionKind::ShowDesktop,
                    at_ms: 0,
                    duration_ms: None,
                    track_id: None,
                    stagger_ms: 0,
                    points: Vec::new(),
                    bounds: None,
                    raw: serde_json::json!({
                        "id": id,
                        "kind": "show-desktop",
                        "atMs": 0,
                    }),
                },
            );
        }
        spec.validate_timeline()?;
        self.state = EventState {
            phase: Phase::Preparing,
            kind: Some(options.kind.kind_name()),
            name: spec.name.clone(),
            revision_id: options.revision_id.clone(),
            duration_ms: spec.duration_ms,
            current_ms: 0.0,
            error: None,
            outcome: None,
        };
        let request = OverlayRequest {
            spec: spec.clone(),
            clips: clips.clone(),
            window: options.window.clone(),
            desktop_bounds: options.desktop_bounds,
            music: match &options.kind {
                TriggerKind::Music(presentation) => Some(presentation.clone()),
                _ => None,
            },
            game: match &options.kind {
                TriggerKind::Rps(presentation) => Some(presentation.clone()),
                _ => None,
            },
        };
        let mut overlay = match self.factory.prepare(&request) {
            Ok(overlay) => overlay,
            Err(error) => {
                self.state.phase = Phase::Failed;
                self.state.error = Some(error.message.clone());
                return Err(error);
            }
        };
        if let Err(error) = overlay.play() {
            overlay.close();
            self.state.phase = Phase::Failed;
            self.state.error = Some(error.message.clone());
            return Err(error);
        }
        let runner = TimelineRunner::new(spec.clone(), options.work_area);
        self.session = Some(Session {
            spec,
            clips,
            window: options.window,
            desktop_bounds: options.desktop_bounds,
            runner,
            overlay,
            kind: options.kind,
            started_at: Instant::now(),
            current_clip: None,
            mouse_active: false,
            dispatched: Vec::new(),
        });
        // 首帧片段：若第一个片段从 0 开始，交给工厂的初始播放器；否则在它到点时切换。
        if let Some(session) = self.session.as_mut() {
            session.current_clip = session.clips.first().map(|clip| clip.index);
        }
        self.state.phase = Phase::Running;
        Ok(())
    }

    /// 当前媒体时间（毫秒）。
    pub fn elapsed_ms(&self) -> f64 {
        self.session
            .as_ref()
            .map(|session| {
                (session.started_at.elapsed().as_secs_f64() * 1000.0)
                    .min(session.spec.duration_ms as f64)
            })
            .unwrap_or_default()
    }

    /// 推进一 tick（`timeline_ms` 为媒体时间；调用方可用 [`Self::elapsed_ms`]）。
    pub fn tick(&mut self, timeline_ms: f64) -> Result<Vec<ActionCommand>, EventError> {
        let Some(mut session) = self.session.take() else {
            return Ok(Vec::new());
        };
        let commands = session.runner.advance(timeline_ms);
        let time = session.runner.last_ms();
        let mut executed = Vec::new();
        let mut finish = false;
        let mut fatal: Option<EventError> = None;
        for command in &commands {
            if command.is_finished() {
                finish = true;
                continue;
            }
            session.dispatched.push(command.describe());
            self.state.current_ms = time;
            if let Err(error) = self.host.handle(command) {
                fatal = Some(error);
                break;
            }
            match command {
                ActionCommand::MouseStart { .. } => {
                    session.mouse_active = true;
                }
                ActionCommand::MouseFrame(frame) => {
                    let overlay = frame.to_overlay(session.desktop_bounds);
                    session.overlay.set_mouse(Some(overlay));
                }
                ActionCommand::MouseEnd { .. } => {
                    session.mouse_active = false;
                    session.overlay.set_mouse(None);
                }
                _ => {}
            }
            executed.push(command.clone());
        }
        if !session.mouse_active && time > 0.0 {
            session.overlay.set_mouse(None);
        }
        // 视频片段切换。
        if fatal.is_none() {
            let active = session.spec.clip_at(time).and_then(|clip| {
                session
                    .clips
                    .iter()
                    .position(|source| source.clip_id == clip.id)
            });
            if let Some(index) = active {
                if session.current_clip != Some(index) {
                    let clip = &session.clips[index];
                    if let Err(error) = session.overlay.load_clip(clip, time) {
                        fatal = Some(error);
                    } else {
                        session.current_clip = Some(index);
                    }
                }
            } else if session.current_clip.is_none() {
                if let Some(clip) = session.clips.first() {
                    if let Err(error) = session.overlay.load_clip(clip, time) {
                        fatal = Some(error);
                    } else {
                        session.current_clip = Some(clip.index);
                    }
                }
            }
        }
        self.state.current_ms = time;
        if let Some(error) = fatal {
            session.overlay.close();
            let _ = self.host.finish();
            self.state.phase = Phase::Failed;
            self.state.error = Some(error.message.clone());
            return Err(error);
        }
        if finish {
            session.overlay.close();
            let _ = self.host.finish();
            self.state.phase = Phase::Idle;
            self.state.current_ms = session.spec.duration_ms as f64;
            self.state.outcome = Some("completed".into());
            return Ok(executed);
        }
        self.session = Some(session);
        Ok(executed)
    }

    /// 用内部时钟推进（演示循环用）。
    pub fn tick_now(&mut self) -> Result<Vec<ActionCommand>, EventError> {
        let elapsed = self.elapsed_ms();
        self.tick(elapsed)
    }

    /// 停止当前演出（用户取消/窗口关闭）。
    pub fn stop(&mut self) -> Result<EventState, EventError> {
        if let Some(mut session) = self.session.take() {
            self.state.phase = Phase::Restoring;
            session.overlay.close();
            let _ = self.host.finish();
            self.state.phase = Phase::Idle;
            self.state.outcome = Some("cancelled".into());
            self.state.current_ms = session.runner.last_ms();
        }
        Ok(self.state.clone())
    }

    /// 音乐脉冲（仅音乐模式转发到覆盖层）。
    pub fn music_pulse(&mut self, pulse: &MusicPulse) {
        if let Some(session) = self.session.as_mut() {
            if matches!(session.kind, TriggerKind::Music(_)) {
                session.overlay.music_pulse(pulse);
            }
        }
    }

    /// 猜拳状态（仅猜拳模式转发到覆盖层）。
    pub fn rps_state(&mut self, state: &RpsPresentation) {
        if let Some(session) = self.session.as_mut() {
            if matches!(session.kind, TriggerKind::Rps(_)) {
                session.overlay.rps_state(state);
            }
        }
    }

    /// 切换点击穿透（音乐/猜拳面板需要点击时）。
    pub fn set_click_through(&mut self, enabled: bool) {
        if let Some(session) = self.session.as_mut() {
            session.overlay.set_click_through(enabled);
        }
    }

    /// 覆盖窗口物理矩形。
    pub fn overlay_window(&mut self) -> Option<PhysicalRect> {
        self.session
            .as_mut()
            .and_then(|session| session.overlay.window_rect())
    }

    /// 截取覆盖层桌面合成图。
    pub fn screenshot(&mut self, path: &Path) -> Result<ScreenshotReport, EventError> {
        self.session
            .as_mut()
            .ok_or_else(|| EventError::prepare("没有正在运行的演出"))?
            .overlay
            .screenshot(path)
    }

    /// 已派发的动作文本（诊断/演示报告）。
    pub fn dispatched(&self) -> &[String] {
        self.session
            .as_ref()
            .map(|session| session.dispatched.as_slice())
            .unwrap_or(&[])
    }

    /// 本次会话覆盖窗口。
    pub fn window(&self) -> Option<&EventWindow> {
        self.session.as_ref().map(|session| &session.window)
    }

    /// 当前片段数量。
    pub fn clip_count(&self) -> usize {
        self.session
            .as_ref()
            .map(|session| session.clips.len())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn uuid(n: u8) -> String {
        format!("00000000-0000-4000-8000-{n:012}")
    }

    fn base_action(id: &str, kind: &str, at_ms: i64) -> Value {
        serde_json::json!({ "id": id, "kind": kind, "atMs": at_ms })
    }

    fn spec_json(actions: Vec<Value>) -> Value {
        serde_json::json!({
            "id": uuid(90),
            "name": "测试演出",
            "assetId": uuid(1),
            "durationMs": 3000,
            "fit": "contain",
            "muted": true,
            "actions": actions,
        })
    }

    fn mouse_action(at_ms: i64, points: Vec<(i64, f64, f64, u8)>) -> Value {
        serde_json::json!({
            "id": uuid(50),
            "kind": "mouse-sequence",
            "atMs": at_ms,
            "durationMs": 600,
            "points": points.into_iter().map(|(ms, x, y, buttons)| {
                serde_json::json!({ "ms": ms, "x": x, "y": y, "buttons": buttons })
            }).collect::<Vec<_>>(),
        })
    }

    fn parse(actions: Vec<Value>) -> Result<EventSpec, EventError> {
        EventSpec::parse(&spec_json(actions))
    }

    #[test]
    fn parses_timeline_and_sorts_stably() {
        let spec = parse(vec![
            base_action(&uuid(10), "hide-icons", 500),
            base_action(&uuid(11), "show-desktop", 0),
            base_action(&uuid(12), "show-icons", 500),
        ])
        .unwrap();
        let sorted = spec.sorted_actions();
        assert_eq!(
            sorted
                .iter()
                .map(|action| action.id.as_str())
                .collect::<Vec<_>>(),
            vec![uuid(11), uuid(10), uuid(12)]
        );
        assert_eq!(spec.clips.len(), 1);
        assert_eq!(spec.clips[0].duration_ms, 3000);
    }

    #[test]
    fn rejects_unknown_kind_and_bad_duration() {
        let error = parse(vec![base_action(&uuid(10), "explode", 0)]).unwrap_err();
        assert_eq!(error.code, "invalid_request");
        let error = parse(vec![base_action(&uuid(10), "show-desktop", 3000)]).unwrap_err();
        assert!(error.message.contains("演出时长内"));
    }

    #[test]
    fn rejects_mouse_contract_violations() {
        // 首点 buttons 非 0。
        let error = parse(vec![mouse_action(
            0,
            vec![(0, 0.1, 0.1, 1), (100, 0.2, 0.2, 0)],
        )])
        .unwrap_err();
        assert!(error.message.contains("鼠标录制顺序无效"));
        // 末点没有松开。
        let error = parse(vec![mouse_action(
            0,
            vec![(0, 0.1, 0.1, 0), (100, 0.2, 0.2, 1)],
        )])
        .unwrap_err();
        assert!(error.message.contains("鼠标录制顺序无效"));
        // 时刻倒退。
        let error = parse(vec![mouse_action(
            0,
            vec![(0, 0.1, 0.1, 0), (200, 0.2, 0.2, 0), (100, 0.3, 0.3, 0)],
        )])
        .unwrap_err();
        assert!(error.message.contains("鼠标录制顺序无效"));
        // 两个鼠标片段重叠（ID 需各不相同）。
        let mut second = mouse_action(200, vec![(0, 0.3, 0.3, 0), (100, 0.4, 0.4, 0)]);
        second["id"] = serde_json::json!(uuid(51));
        let error = parse(vec![
            mouse_action(0, vec![(0, 0.1, 0.1, 0), (100, 0.2, 0.2, 0)]),
            second,
        ])
        .unwrap_err();
        assert!(error.message.contains("不能同时播放"));
    }

    #[test]
    fn rejects_window_timeline_order_violations() {
        let mut window = base_action(&uuid(10), "window-open", 100);
        window["durationMs"] = serde_json::json!(400);
        window["target"] = serde_json::json!("this-pc");
        window["bounds"] = serde_json::json!({ "x": 0.1, "y": 0.1, "width": 0.5, "height": 0.5 });
        window["easing"] = serde_json::json!("linear");
        let mut close = window.clone();
        close["id"] = serde_json::json!(uuid(11));
        close["kind"] = serde_json::json!("window-close");
        close["atMs"] = serde_json::json!(0);
        // 关闭先于打开：第一个窗口动作不是 window-open。
        let error = parse(vec![close, window.clone()]).unwrap_err();
        assert!(error.message.contains("打开此电脑"));
        // 关闭之后继续出现窗口动作。
        let mut move_after_close = window.clone();
        move_after_close["id"] = serde_json::json!(uuid(12));
        move_after_close["kind"] = serde_json::json!("window-move");
        move_after_close["atMs"] = serde_json::json!(1200);
        let mut late_close = window.clone();
        late_close["id"] = serde_json::json!(uuid(13));
        late_close["kind"] = serde_json::json!("window-close");
        late_close["atMs"] = serde_json::json!(1000);
        let error = parse(vec![window, late_close, move_after_close]).unwrap_err();
        assert!(error.message.contains("关闭此电脑之后"));
    }

    #[test]
    fn mouse_frame_interpolates_and_builds_selection() {
        let action = Action::parse(&mouse_action(
            1000,
            vec![
                (0, 0.10, 0.10, 0),
                (100, 0.20, 0.20, 1),
                (200, 0.40, 0.30, 1),
                (300, 0.40, 0.30, 0),
            ],
        ))
        .unwrap();
        assert!(action.mouse_frame(999.0).is_none());
        let frame = action.mouse_frame(1150.0).unwrap();
        assert!((frame.x - 0.30).abs() < 1e-9);
        assert!((frame.y - 0.25).abs() < 1e-9);
        assert_eq!(frame.buttons, 1);
        let selection = frame.selection.unwrap();
        assert!((selection.x - 0.20).abs() < 1e-9);
        assert!((selection.y - 0.20).abs() < 1e-9);
        assert!((selection.width - 0.10).abs() < 1e-9);
        assert!((selection.height - 0.05).abs() < 1e-9);
        // 松开后没有框选。
        let frame = action.mouse_frame(1300.0).unwrap();
        assert_eq!(frame.buttons, 0);
        assert!(frame.selection.is_none());
    }

    #[test]
    fn runner_emits_actions_in_timeline_order() {
        let mut mouse = mouse_action(
            800,
            vec![
                (0, 0.10, 0.10, 0),
                (100, 0.20, 0.20, 1),
                (200, 0.30, 0.30, 0),
            ],
        );
        mouse["durationMs"] = serde_json::json!(200);
        let spec = parse(vec![
            base_action(&uuid(11), "show-desktop", 0),
            base_action(&uuid(12), "hide-icons", 500),
            base_action(&uuid(13), "show-icons", 500),
            mouse,
        ])
        .unwrap();
        let mut runner = TimelineRunner::new(spec, PhysicalRect::new(0, 0, 1920, 1040));
        let first = runner.advance(0.0);
        assert_eq!(first[0], ActionCommand::ShowDesktop { at_ms: 0 });
        assert!(runner.advance(400.0).is_empty());
        let at_500 = runner.advance(500.0);
        assert_eq!(
            at_500
                .iter()
                .filter(|command| matches!(
                    command,
                    ActionCommand::HideIcons { .. } | ActionCommand::ShowIcons { .. }
                ))
                .count(),
            2
        );
        let at_800 = runner.advance(800.0);
        assert!(at_800
            .iter()
            .any(|command| matches!(command, ActionCommand::MouseStart { .. })));
        assert!(at_800
            .iter()
            .any(|command| matches!(command, ActionCommand::MouseFrame(_))));
        let at_1000 = runner.advance(1000.0);
        assert!(at_1000
            .iter()
            .any(|command| matches!(command, ActionCommand::MouseEnd { .. })));
        let finished = runner.advance(3000.0);
        assert_eq!(finished.last(), Some(&ActionCommand::Finished));
        assert!(runner.finished());
        assert!(runner.advance(4000.0).is_empty());
    }

    #[test]
    fn span_uses_icon_count_for_fall() {
        let mut fall = base_action(&uuid(10), "icons-fall", 100);
        fall["durationMs"] = serde_json::json!(500);
        fall["staggerMs"] = serde_json::json!(100);
        fall["region"] = serde_json::json!({ "x": 0.0, "y": 0.0, "width": 1.0, "height": 1.0 });
        let action = Action::parse(&fall).unwrap();
        assert_eq!(action.span_ms(None), 500);
        assert_eq!(action.span_ms(Some(4)), 800);
    }

    #[test]
    fn window_bounds_map_to_physical_work_area() {
        let bounds = WindowBounds {
            x: 0.25,
            y: 0.5,
            width: 0.5,
            height: 0.25,
        };
        let work_area = PhysicalRect::new(-1920, 0, 1920, 1040);
        let physical = bounds.to_physical(work_area);
        assert_eq!(physical, PhysicalRect::new(-1440, 520, 960, 260));
    }

    #[test]
    fn trigger_reveal_desktop_injects_show_desktop() {
        let mut coordinator = Coordinator::new(
            Box::new(FakeFactory::default()),
            Box::new(LoggingDesktopHost::default()),
        );
        let spec = parse(vec![base_action(&uuid(12), "hide-icons", 500)]).unwrap();
        let mut options = TriggerOptions::event(
            EventWindow {
                rect: PhysicalRect::new(0, 0, 1920, 1040),
                fit: Fit::Contain,
                click_through: true,
                always_on_top: true,
                monitor_device: None,
            },
            PhysicalRect::new(0, 0, 1920, 1080),
        );
        options.reveal_desktop = true;
        coordinator
            .trigger_spec(spec, fake_clips(), options)
            .unwrap();
        assert!(coordinator.dispatched().is_empty());
        let commands = coordinator.tick(0.0).unwrap();
        assert!(commands
            .iter()
            .any(|command| matches!(command, ActionCommand::ShowDesktop { .. })));
        coordinator.stop().unwrap();
    }

    #[test]
    fn trigger_rejects_game_with_desktop_actions() {
        let mut coordinator = Coordinator::new(
            Box::new(FakeFactory::default()),
            Box::new(LoggingDesktopHost::default()),
        );
        let spec = parse(vec![base_action(&uuid(12), "hide-icons", 500)]).unwrap();
        let mut options = TriggerOptions::event(
            EventWindow {
                rect: PhysicalRect::new(0, 0, 100, 100),
                fit: Fit::Contain,
                click_through: true,
                always_on_top: true,
                monitor_device: None,
            },
            PhysicalRect::new(0, 0, 100, 100),
        );
        options.kind = TriggerKind::Rps(RpsPresentation {
            display_id: "1".into(),
            state: RpsState::from_value(&serde_json::json!({ "phase": "idle" })),
            media: Vec::new(),
            volume: 100.0,
        });
        let error = coordinator
            .trigger_spec(spec, fake_clips(), options)
            .unwrap_err();
        assert_eq!(error.code, "invalid_game");
    }

    #[test]
    fn coordinator_runs_full_timeline_with_fake_overlay() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let factory = FakeFactory {
            log: log.clone(),
            ..FakeFactory::default()
        };
        let mut coordinator =
            Coordinator::new(Box::new(factory), Box::new(LoggingDesktopHost::default()));
        let mut mouse = mouse_action(
            1000,
            vec![
                (0, 0.10, 0.10, 0),
                (100, 0.20, 0.20, 1),
                (200, 0.30, 0.30, 0),
            ],
        );
        mouse["durationMs"] = serde_json::json!(200);
        let spec = parse(vec![
            base_action(&uuid(11), "show-desktop", 0),
            base_action(&uuid(12), "hide-icons", 500),
            mouse,
        ])
        .unwrap();
        let mut options = TriggerOptions::event(
            EventWindow {
                rect: PhysicalRect::new(0, 0, 1920, 1040),
                fit: Fit::Contain,
                click_through: true,
                always_on_top: true,
                monitor_device: None,
            },
            PhysicalRect::new(-100, 0, 2020, 1080),
        );
        options.revision_id = "rev-1".into();
        coordinator
            .trigger_spec(spec, fake_clips(), options)
            .unwrap();
        assert_eq!(coordinator.state().phase, Phase::Running);
        assert_eq!(coordinator.state().revision_id, "rev-1");
        assert_eq!(log.lock().unwrap().first().unwrap(), "prepare");
        coordinator.tick(0.0).unwrap();
        let commands = coordinator.tick(500.0).unwrap();
        assert!(commands
            .iter()
            .any(|command| matches!(command, ActionCommand::HideIcons { .. })));
        let commands = coordinator.tick(1100.0).unwrap();
        assert!(commands
            .iter()
            .any(|command| matches!(command, ActionCommand::MouseFrame(_))));
        let commands = coordinator.tick(3000.0).unwrap();
        // 快进越过鼠标片段末尾时只补一个 MouseEnd，不应再派发其它动作。
        assert!(commands
            .iter()
            .all(|command| matches!(command, ActionCommand::MouseEnd { .. })));
        assert_eq!(coordinator.state().phase, Phase::Idle);
        assert_eq!(coordinator.state().outcome.as_deref(), Some("completed"));
        assert!(log.lock().unwrap().contains(&"play".to_string()));
        assert!(log.lock().unwrap().contains(&"close".to_string()));
    }

    #[test]
    fn coordinator_busy_and_stop() {
        let mut coordinator = Coordinator::new(
            Box::new(FakeFactory::default()),
            Box::new(LoggingDesktopHost::default()),
        );
        let spec = parse(vec![base_action(&uuid(11), "show-desktop", 0)]).unwrap();
        let window = EventWindow {
            rect: PhysicalRect::new(0, 0, 800, 600),
            fit: Fit::Contain,
            click_through: true,
            always_on_top: true,
            monitor_device: None,
        };
        coordinator
            .trigger_spec(
                spec.clone(),
                fake_clips(),
                TriggerOptions::event(window.clone(), window.rect),
            )
            .unwrap();
        let error = coordinator
            .trigger_spec(
                spec,
                fake_clips(),
                TriggerOptions::event(window, PhysicalRect::new(0, 0, 800, 600)),
            )
            .unwrap_err();
        assert_eq!(error.code, "busy");
        let state = coordinator.stop().unwrap();
        assert_eq!(state.phase, Phase::Idle);
        assert_eq!(state.outcome.as_deref(), Some("cancelled"));
        assert!(!coordinator.busy());
    }

    #[test]
    fn music_and_rps_hooks_only_forward_in_their_mode() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let factory = FakeFactory {
            log: log.clone(),
            ..FakeFactory::default()
        };
        let mut coordinator =
            Coordinator::new(Box::new(factory), Box::new(LoggingDesktopHost::default()));
        let spec = parse(vec![]).unwrap();
        let window = EventWindow {
            rect: PhysicalRect::new(0, 0, 640, 360),
            fit: Fit::Contain,
            click_through: true,
            always_on_top: true,
            monitor_device: None,
        };
        let mut options = TriggerOptions::event(window.clone(), window.rect);
        options.kind = TriggerKind::Music(MusicPresentation {
            outfit_name: "测试装扮".into(),
            targets: Vec::new(),
            reduce_motion: false,
        });
        coordinator
            .trigger_spec(spec, fake_clips(), options)
            .unwrap();
        coordinator.music_pulse(&MusicPulse {
            sequence: 1,
            level: 0.5,
            strength: 0.5,
            playing: true,
        });
        assert!(log
            .lock()
            .unwrap()
            .iter()
            .any(|entry| entry.starts_with("music:")));
        // 事件模式不转发音乐脉冲。
        let log2 = Arc::new(Mutex::new(Vec::new()));
        let factory2 = FakeFactory {
            log: log2.clone(),
            ..FakeFactory::default()
        };
        let mut coordinator2 =
            Coordinator::new(Box::new(factory2), Box::new(LoggingDesktopHost::default()));
        let spec = parse(vec![]).unwrap();
        coordinator2
            .trigger_spec(
                spec,
                fake_clips(),
                TriggerOptions::event(window, PhysicalRect::new(0, 0, 640, 360)),
            )
            .unwrap();
        coordinator2.music_pulse(&MusicPulse {
            sequence: 2,
            level: 0.5,
            strength: 0.5,
            playing: true,
        });
        assert!(!log2
            .lock()
            .unwrap()
            .iter()
            .any(|entry| entry.starts_with("music:")));
    }

    fn fake_clips() -> Vec<VideoClipSource> {
        vec![VideoClipSource {
            index: 0,
            clip_id: uuid(70),
            asset_id: uuid(1),
            path: std::path::PathBuf::from("missing.webm"),
            at_ms: 0,
            in_ms: 0,
            duration_ms: 3000,
        }]
    }

    #[derive(Default)]
    struct FakeOverlay {
        log: Arc<Mutex<Vec<String>>>,
    }

    impl Overlay for FakeOverlay {
        fn play(&mut self) -> Result<(), EventError> {
            self.log.lock().unwrap().push("play".into());
            Ok(())
        }
        fn close(&mut self) {
            self.log.lock().unwrap().push("close".into());
        }
        fn load_clip(&mut self, clip: &VideoClipSource, offset_ms: f64) -> Result<(), EventError> {
            self.log.lock().unwrap().push(format!(
                "load:{}:{}",
                clip.index,
                clip.source_time_ms(offset_ms)
            ));
            Ok(())
        }
        fn set_mouse(&mut self, mouse: Option<MouseOverlay>) {
            self.log.lock().unwrap().push(format!(
                "mouse:{}",
                mouse.map(|m| m.visible).unwrap_or(false)
            ));
        }
        fn music_pulse(&mut self, _pulse: &MusicPulse) {
            self.log.lock().unwrap().push("music:pulse".into());
        }
        fn rps_state(&mut self, _state: &RpsPresentation) {
            self.log.lock().unwrap().push("rps:state".into());
        }
    }

    #[derive(Default)]
    struct FakeFactory {
        log: Arc<Mutex<Vec<String>>>,
    }

    impl std::fmt::Debug for FakeFactory {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("FakeFactory")
        }
    }

    impl OverlayFactory for FakeFactory {
        fn prepare(&self, _request: &OverlayRequest) -> Result<Box<dyn Overlay>, EventError> {
            self.log.lock().unwrap().push("prepare".into());
            Ok(Box::new(FakeOverlay {
                log: self.log.clone(),
            }))
        }
    }
}
