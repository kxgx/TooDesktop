//! 桌面播放状态机（P4a）：壁纸 / 演出的准备、运行、恢复与崩溃清理。
//!
//! 规范来源：
//! - `packages/core/desktop-playback.ts`：模式互斥、列表推进、失败回滚
//!   （P2 的持久化子集在 [`super::desktop::DesktopPlayback`]，本模块负责**媒体宿主**）。
//! - `packages/events/coordinator.ts`：`preparing → running → restoring`、取消等待恢复确认、
//!   原生进程意外退出后的守护恢复、`waitForRecovery`。
//! - `docs/architecture.md:128-144`：正常演出 ≤ 30 s，原生守护最后期限 34 s；
//!   主进程收到恢复确认、状态日志清理后才释放执行权。
//!
//! 状态机：
//!
//! ```text
//! Idle --apply--> Preparing --成功--> Running --取消/结束--> Restoring --> Idle
//!                      |                                         |
//!                      +--失败--> Failed <----恢复未确认/崩溃------+
//! ```
//!
//! **与 TS 的边界（P4a）**：
//! - 壁纸后端由 [`super::lively::LivelyBackend`] 实现；演出窗口由 [`VideoSurface`] 钩子占位
//!   （真实视频面属于 P4b），P4a 通过原生 `start` 请求建立演出会话并发送心跳/进度；
//! - 显示器枚举通过 [`DisplayProvider`] 注入，P4a 默认单主屏（真实多屏枚举随后接线）；
//! - 所有时间来自 [`Clock`]，测试使用 [`ManualClock`]（不 sleep、不 spawn）。
//!
//! ## 命令接线
//!
//! [`PlaybackController`] 组合 P2 的持久化状态机与媒体宿主：`desktop.play/stop/next`
//! 先走 P2 的校验/落盘，再调用媒体宿主；媒体失败时按 TS 的 `rollback` 语义恢复上一份
//! 桌面状态（两套 `autoPlay=false`、互动项回退到已保存壁纸）。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(test)]
use std::collections::VecDeque;

use serde_json::{json, Map, Value};

use super::desktop::{ApplyTarget, DesktopPlayback, NextDirection};
use super::store::contracts::{
    asset_duration_ms, spec_id, video_asset_ids, DesktopItem, DesktopMode, DesktopState, ItemKind,
    PlaylistTiming, PublishedEvent, WallpaperFit, WallpaperLayout, CODE_INVALID_REQUEST,
};
use super::store::{
    Store, StoreError, CODE_BUSY, CODE_EVENT_MISSING, CODE_INVALID_DURATION, MSG_EVENT_MISSING,
};

/// 正式演出上限（`architecture.md:135`：正常事件上限 30 秒）。
pub const MAX_EVENT_MS: u64 = 30_000;
/// 原生守护在演出时长之外的恢复余量（`main.rs:480`：`duration + 4000`）。
pub const GUARDIAN_GRACE_MS: u64 = 4_000;
/// 32 位时间线的最长守护期限：30 s 演出 → 34 s（`architecture.md:135`）。
pub const GUARDIAN_MAX_MS: u64 = MAX_EVENT_MS + GUARDIAN_GRACE_MS;
/// `finish` 等待原生 `restored` 事件的上限（`coordinator.ts:149`：2500 ms）。
pub const RESTORE_CONFIRM_MS: u64 = 2_500;
/// `NativeClient.waitForRecovery` 的默认上限（`native.ts:111`：35 s）。
pub const RECOVERY_TIMEOUT_MS: u64 = 35_000;
/// 心跳间隔（`coordinator.ts:118`：300 ms）。
pub const HEARTBEAT_MS: u64 = 300;
/// 进度上报间隔；原生 `media_stalled` 阈值 1800 ms（`main.rs:582`）。
pub const PROGRESS_MS: u64 = 1_000;

/// 播放阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    /// 没有桌面或演出在运行。
    #[default]
    Idle,
    /// 正在准备（壁纸应用 / 原生握手 / 媒体准备）。
    Preparing,
    /// 壁纸已应用或演出已开始。
    Running,
    /// 正在恢复桌面。
    Restoring,
    /// 切换/恢复失败（最后一次错误保留在 [`MediaRuntime::error`]）。
    Failed,
}

impl Phase {
    /// 契约字符串（诊断/日志用）。
    pub const fn as_str(self) -> &'static str {
        match self {
            Phase::Idle => "idle",
            Phase::Preparing => "preparing",
            Phase::Running => "running",
            Phase::Restoring => "restoring",
            Phase::Failed => "failed",
        }
    }
}

/// 可注入时钟（毫秒；测试用假时钟，不 sleep）。
pub trait Clock: Send + Sync {
    /// 当前毫秒。
    fn now_ms(&self) -> u64;
}

/// 系统时钟（Unix epoch 毫秒）。
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or(0)
    }
}

/// 手动时钟（测试）。
#[derive(Debug, Default)]
pub struct ManualClock {
    millis: AtomicU64,
}

impl ManualClock {
    /// 从某个毫秒值开始。
    pub fn new(start: u64) -> Self {
        Self {
            millis: AtomicU64::new(start),
        }
    }

    /// 设为某个值。
    pub fn set(&self, value: u64) {
        self.millis.store(value, Ordering::SeqCst);
    }

    /// 前进 `delta` 毫秒并返回新值。
    pub fn advance(&self, delta: u64) -> u64 {
        self.millis.fetch_add(delta, Ordering::SeqCst) + delta
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.millis.load(Ordering::SeqCst)
    }
}

// ---------------------------------------------------------------------------
// 显示器
// ---------------------------------------------------------------------------

/// 一块已连接的显示器（Lively 用 `index` 作为屏幕序号）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Display {
    /// 稳定显示器 id（桌面状态里的 `wallpaperDisplayId`）。
    pub id: String,
    /// Lively/Windows 屏幕序号（从 1 起）。
    pub index: u32,
    /// 是否主屏。
    pub primary: bool,
}

/// 显示器来源（真实枚举在窗口层接线；逻辑层只消费）。
pub trait DisplayProvider: Send + Sync {
    /// 当前连接的显示器；为空时调用方退回一块主屏。
    fn displays(&self) -> Vec<Display>;
}

/// 单主屏兜底（P4a 默认；与 TS `fallbackDisplay` 的语义一致）。
#[derive(Debug, Default, Clone, Copy)]
pub struct FallbackDisplays;

impl DisplayProvider for FallbackDisplays {
    fn displays(&self) -> Vec<Display> {
        vec![Display {
            id: "primary".to_string(),
            index: 1,
            primary: true,
        }]
    }
}

fn normalized_displays(provider: &dyn DisplayProvider) -> Vec<Display> {
    let displays = provider.displays();
    if displays.is_empty() {
        FallbackDisplays.displays()
    } else {
        displays
    }
}

// ---------------------------------------------------------------------------
// 壁纸计划（Lively）
// ---------------------------------------------------------------------------

/// Lively 公开 CLI 的布局参数（`wallpaper-v1.md:64`：`per | span | duplicate`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LivelyLayout {
    /// 每屏独立（`single` / `per-display` 都落成 `per`）。
    Per,
    /// 全部屏幕复制同一份。
    Duplicate,
    /// 跨屏铺开。
    Span,
}

impl LivelyLayout {
    /// CLI 参数。
    pub const fn as_str(self) -> &'static str {
        match self {
            LivelyLayout::Per => "per",
            LivelyLayout::Duplicate => "duplicate",
            LivelyLayout::Span => "span",
        }
    }
}

/// 一个 Lively 壁纸目标（文件 + 可选的屏幕序号）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WallpaperTarget {
    /// 素材文件绝对路径。
    pub path: PathBuf,
    /// 屏幕序号；`duplicate` / `span` 为 `None`。
    pub monitor: Option<u32>,
}

/// 当前播放列表在 Lively 后端的快照（播放/切段/看门狗重启后重放当前项）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistState {
    /// 列表里所有可播放的素材路径（按列表顺序）。
    pub items: Vec<PathBuf>,
    /// 当前项下标。
    pub index: usize,
    /// 间隔（`timing=interval` 时为 `intervalSeconds*1000`，否则为当前素材时长）。
    pub interval_ms: u64,
}

/// 一次壁纸应用计划（`packages/core/application.ts:70-88` 的同义结构）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WallpaperPlan {
    /// Lively 布局。
    pub layout: LivelyLayout,
    /// 画面适配。
    pub fit: WallpaperFit,
    /// 全部已连接屏幕序号（清旧壁纸用）。
    pub monitors: Vec<u32>,
    /// 应用目标。
    pub targets: Vec<WallpaperTarget>,
    /// 是否暂停播放。
    pub paused: bool,
    /// 音量 0–100。
    pub volume: i64,
    /// 播放列表快照（仅当前项是素材时）。
    pub playlist: Option<PlaylistState>,
    /// 当前项应停留的毫秒数（宿主调度使用；Lively 忽略）。
    pub hold_ms: u64,
}

impl WallpaperPlan {
    /// 空计划（没有壁纸目标 → 清空 Lively 壁纸）。
    pub fn is_empty(&self) -> bool {
        self.targets.is_empty()
    }
}

// ---------------------------------------------------------------------------
// 原生端口
// ---------------------------------------------------------------------------

/// 原生运行器事件（`native.ts` 的 `ready`/`journal`/`restored`/`action`/`closed`/`fault`）。
#[derive(Debug, Clone, PartialEq)]
pub enum NativeEvent {
    /// 运行器就绪（`{v:1,event:"ready",pid,iconsAvailable}`）。
    Ready {
        /// 桌面图标是否可用（原生回报）。
        icons_available: bool,
    },
    /// 演出状态日志路径（`{event:"journal",path}`）。
    Journal {
        /// 状态日志。
        path: PathBuf,
    },
    /// 原生已恢复桌面（`{event:"restored",reason,errors}`）。
    Restored {
        /// 结束原因（completed/cancelled/timeout/...）。
        reason: String,
        /// 恢复错误（空 = 成功）。
        errors: Vec<String>,
    },
    /// 动作已执行（`{event:"action",id,atMs}`）。
    Action {
        /// 动作 id。
        id: String,
        /// 媒体时间。
        at_ms: u64,
    },
    /// 连接关闭。
    Closed {
        /// 关闭原因（含退出码与 stderr 尾部）。
        reason: String,
    },
    /// 协议/启动故障。
    Fault {
        /// 面向用户的中文文案。
        message: String,
    },
}

/// 原生恢复确认（`coordinator.ts:18`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreReport {
    /// 结束原因。
    pub reason: String,
    /// 恢复错误。
    pub errors: Vec<String>,
}

/// 一条原生 JSON-lines 连接（stdio 或测试注入的假管道）。
pub trait NativePort: Send {
    /// 发送请求并等待响应；超时/错误返回 `StoreError`。
    fn request(&mut self, kind: &str, fields: Value) -> Result<Value, StoreError>;
    /// 单向消息（心跳/进度/取消），不等待响应。
    fn send(&mut self, kind: &str, fields: Value);
    /// 取走到达的事件。
    fn drain_events(&mut self) -> Vec<NativeEvent>;
    /// 等待 `restored` 事件（最多 `timeout_ms`）。
    fn wait_restored(&mut self, timeout_ms: u64) -> Option<RestoreReport>;
    /// 等待状态日志被清理（`native.ts:111-118`）。
    fn wait_for_recovery(&mut self, timeout_ms: u64) -> bool;
    /// 结束连接（幂等）。
    fn close(&mut self);
    /// 是否已断开。
    fn is_closed(&self) -> bool;
    /// 断开原因。
    fn closed_reason(&self) -> Option<String>;
}

/// 原生运行器工厂（每次演出一条新连接，`coordinator.ts:38`）。
pub trait NativeFactory: Send + Sync {
    /// 打开并等待 `ready`（5 s 超时）。
    fn open(&mut self) -> Result<Box<dyn NativePort>, StoreError>;
}

// ---------------------------------------------------------------------------
// 壁纸后端
// ---------------------------------------------------------------------------

/// 壁纸后端健康状态（Lively 看门狗）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendHealth {
    /// 可用。
    Ready,
    /// 未安装 / 不可定位（优雅降级，不 panic）。
    Missing,
    /// 已崩溃/已退出（带原因）。
    Crashed(String),
}

/// 壁纸后端（P4a 由 `LivelyBackend` 实现；测试注入假后端）。
pub trait WallpaperBackend: Send {
    /// 定位并启动引擎（缺 Lively 时返回 `backend_unavailable`）。
    fn ensure(&mut self) -> Result<(), StoreError>;
    /// 应用一份壁纸计划（失败时调用方回滚）。
    fn apply(&mut self, plan: &WallpaperPlan) -> Result<(), StoreError>;
    /// 音量 / 暂停（`LivelyBackend.settings`）。
    fn settings(&mut self, paused: bool, volume: i64) -> Result<(), StoreError>;
    /// 停止壁纸（保留引擎进程，`LivelyBackend.stop`）。
    fn stop(&mut self) -> Result<(), StoreError>;
    /// 关闭引擎（退出产品时 `--shutdown true`）。
    fn close(&mut self);
    /// 看门狗健康状态。
    fn health(&self) -> BackendHealth;
    /// 周期检查（看门狗；默认什么都不做）。
    fn tick(&mut self, _now_ms: u64) {}
}

// ---------------------------------------------------------------------------
// 视频面占位钩子（P4b）
// ---------------------------------------------------------------------------

/// 演出视频面（P4a 占位；P4b 接真实窗口/媒体面）。
pub trait VideoSurface: Send {
    /// 准备媒体面（P4a 只记录/校验，不建窗口）。
    fn prepare(&mut self, spec: &Value, media: &[PathBuf]) -> Result<(), StoreError>;
    /// 显示（挂载成功后）。
    fn show(&mut self) -> Result<(), StoreError>;
    /// 隐藏（恢复前）。
    fn hide(&mut self);
    /// 销毁。
    fn close(&mut self);
}

/// 占位视频面：记录调用并返回成功。真实窗口与视频解码在 P4b。
#[derive(Debug, Default)]
pub struct PlaceholderVideoSurface {
    prepared: usize,
    visible: bool,
}

impl PlaceholderVideoSurface {
    /// 已准备次数（诊断/测试）。
    pub fn prepared_count(&self) -> usize {
        self.prepared
    }
}

impl VideoSurface for PlaceholderVideoSurface {
    fn prepare(&mut self, _spec: &Value, _media: &[PathBuf]) -> Result<(), StoreError> {
        self.prepared += 1;
        Ok(())
    }

    fn show(&mut self) -> Result<(), StoreError> {
        self.visible = true;
        Ok(())
    }

    fn hide(&mut self) {
        self.visible = false;
    }

    fn close(&mut self) {
        self.visible = false;
    }
}

// ---------------------------------------------------------------------------
// 媒体宿主
// ---------------------------------------------------------------------------

/// 运行中会话的结束/推进事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeEvent {
    /// 素材停留时间到（自动轮播/切段）。
    Advance,
    /// 演出结束并已恢复桌面。
    Completed {
        /// 结束原因。
        reason: String,
        /// 恢复错误。
        errors: Vec<String>,
    },
    /// 达到 34 s 守护期限（原生未确认恢复时宿主强制取消）。
    GuardTimeout,
    /// 原生进程崩溃/连接断开（守护进程负责恢复桌面）。
    NativeLost(String),
    /// 壁纸后端退出（看门狗）。
    BackendLost(String),
    /// 恢复未确认（需要禁止开始新的演出）。
    RestoreFailed(String),
}

struct Session {
    event: bool,
    native: Option<Box<dyn NativePort>>,
    started_at: u64,
    hold_ms: u64,
    guard_ms: u64,
    auto_play: bool,
    awaiting_restore: bool,
    restore_deadline: u64,
    last_beat: u64,
    last_progress: u64,
}

/// 媒体宿主：壁纸后端 + 原生演出 + 视频面占位 + 34 s 看门狗。
pub struct MediaRuntime {
    native: Box<dyn NativeFactory>,
    wallpaper: Box<dyn WallpaperBackend>,
    surface: Box<dyn VideoSurface>,
    displays: Box<dyn DisplayProvider>,
    clock: Arc<dyn Clock>,
    phase: Phase,
    session: Option<Session>,
    error: Option<StoreError>,
    closed: bool,
}

impl MediaRuntime {
    /// 组装宿主（`displays` 默认 [`FallbackDisplays`]）。
    pub fn new(
        native: Box<dyn NativeFactory>,
        wallpaper: Box<dyn WallpaperBackend>,
        surface: Box<dyn VideoSurface>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            native,
            wallpaper,
            surface,
            displays: Box::new(FallbackDisplays),
            clock,
            phase: Phase::Idle,
            session: None,
            error: None,
            closed: false,
        }
    }

    /// 注入显示器来源。
    pub fn with_displays(mut self, displays: Box<dyn DisplayProvider>) -> Self {
        self.displays = displays;
        self
    }

    /// 当前阶段。
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// 最后一次错误。
    pub fn error(&self) -> Option<&StoreError> {
        self.error.as_ref()
    }

    /// 壁纸后端（诊断/测试）。
    pub fn wallpaper(&self) -> &dyn WallpaperBackend {
        self.wallpaper.as_ref()
    }

    /// 壁纸后端（可变）。
    pub fn wallpaper_mut(&mut self) -> &mut dyn WallpaperBackend {
        self.wallpaper.as_mut()
    }

    /// 应用一套桌面并开始运行（壁纸或演出）。
    ///
    /// 调用前调用方已把目标状态提交到 Store；失败时返回错误，调用方负责回滚持久化状态。
    pub fn apply(
        &mut self,
        store: &Store,
        mode: DesktopMode,
        state: &DesktopState,
        item: &DesktopItem,
        revision: Option<&PublishedEvent>,
        auto_play: bool,
    ) -> Result<(), StoreError> {
        if self.closed {
            return Err(StoreError::new("closing", "应用正在退出"));
        }
        if matches!(self.phase, Phase::Preparing | Phase::Restoring) {
            return Err(StoreError::new(CODE_BUSY, "桌面正在切换，请稍后重试"));
        }
        if self.phase == Phase::Running {
            // 切换壁纸/列表：先结束旧会话（演出会取消并等待恢复确认）。
            self.stop_current(true);
        }
        self.phase = Phase::Preparing;
        self.error = None;
        match self.prepare(store, mode, state, item, revision, auto_play) {
            Ok(session) => {
                self.session = Some(session);
                self.phase = Phase::Running;
                Ok(())
            }
            Err(error) => {
                self.fail_cleanup();
                self.phase = Phase::Failed;
                self.error = Some(error.clone());
                Err(error)
            }
        }
    }

    fn prepare(
        &mut self,
        store: &Store,
        mode: DesktopMode,
        state: &DesktopState,
        item: &DesktopItem,
        revision: Option<&PublishedEvent>,
        auto_play: bool,
    ) -> Result<Session, StoreError> {
        // 先校验演出时长（30 s 上限），避免为一个注定失败的演出先动桌面。
        let event_duration = if item.kind == ItemKind::Event {
            let revision =
                revision.ok_or_else(|| StoreError::new(CODE_EVENT_MISSING, MSG_EVENT_MISSING))?;
            let duration = event_duration_ms(&revision.spec)?;
            if duration > MAX_EVENT_MS {
                return Err(StoreError::new(
                    CODE_INVALID_DURATION,
                    "演出时长不能超过 30 秒",
                ));
            }
            Some((revision, duration))
        } else {
            None
        };
        let displays = normalized_displays(self.displays.as_ref());
        let plan = build_plan(store, mode, state, item, revision, &displays)?;
        let profile = state.profiles.get(mode);
        if plan.is_empty() {
            // 没有壁纸目标（例如没有背景的互动演出）不要求 Lively 存在，与 TS
            // `applySettings` 的 `backend.stop()` 分支一致。
            self.wallpaper.stop()?;
        } else {
            self.wallpaper.ensure()?;
            self.wallpaper.apply(&plan)?;
            self.wallpaper
                .settings(profile.settings.paused, profile.settings.volume)?;
        }
        let started_at = self.clock.now_ms();
        if let Some((revision, duration)) = event_duration {
            let media = video_media_paths(store, &revision.spec)?;
            self.surface.prepare(&revision.spec, &media)?;
            let spec = event_start_spec(&revision.spec, duration)?;
            let mut native = self.native.open()?;
            self.surface.show()?;
            native.request("start", json!({ "spec": spec }))?;
            let now = self.clock.now_ms();
            Ok(Session {
                event: true,
                native: Some(native),
                started_at,
                hold_ms: duration,
                guard_ms: duration
                    .saturating_add(GUARDIAN_GRACE_MS)
                    .min(GUARDIAN_MAX_MS),
                auto_play,
                awaiting_restore: false,
                restore_deadline: 0,
                last_beat: now,
                last_progress: now,
            })
        } else {
            Ok(Session {
                event: false,
                native: None,
                started_at,
                hold_ms: plan.hold_ms,
                guard_ms: plan.hold_ms.saturating_add(GUARDIAN_GRACE_MS),
                auto_play,
                awaiting_restore: false,
                restore_deadline: 0,
                last_beat: 0,
                last_progress: 0,
            })
        }
    }

    /// 周期驱动：心跳/进度/自动切段/守护期限/看门狗/原生崩溃。
    ///
    /// 由窗口层每秒调用一次（`application.ts:56` 的 1 s 定时器等价）；测试用假时钟。
    pub fn tick(&mut self) -> Vec<RuntimeEvent> {
        let now = self.clock.now_ms();
        self.wallpaper.tick(now);
        if self.closed || self.phase != Phase::Running {
            return Vec::new();
        }
        let Some(mut session) = self.session.take() else {
            return Vec::new();
        };
        let mut events = Vec::new();
        let keep = if session.event {
            self.tick_event(&mut session, now, &mut events)
        } else {
            self.tick_asset(&mut session, now, &mut events)
        };
        if keep {
            self.session = Some(session);
        } else {
            self.session = None;
        }
        events
    }

    fn tick_asset(
        &mut self,
        session: &mut Session,
        now: u64,
        events: &mut Vec<RuntimeEvent>,
    ) -> bool {
        if let BackendHealth::Crashed(reason) = self.wallpaper.health() {
            // 看门狗已确认引擎退出：停壁纸并报告，由控制层关闭自动播放。
            let _ = self.wallpaper.stop();
            self.phase = Phase::Failed;
            self.error = Some(StoreError::new(
                "backend_unavailable",
                format!("壁纸引擎已退出，桌面已恢复：{reason}"),
            ));
            events.push(RuntimeEvent::BackendLost(reason));
            return false;
        }
        if let BackendHealth::Missing = self.wallpaper.health() {
            self.phase = Phase::Failed;
            self.error = Some(StoreError::new(
                "backend_unavailable",
                "找不到 Lively 壁纸引擎，请先运行环境安装",
            ));
            events.push(RuntimeEvent::BackendLost(
                "找不到 Lively 壁纸引擎，请先运行环境安装".to_string(),
            ));
            return false;
        }
        if session.auto_play && now.saturating_sub(session.started_at) >= session.hold_ms {
            events.push(RuntimeEvent::Advance);
        }
        true
    }

    fn tick_event(
        &mut self,
        session: &mut Session,
        now: u64,
        events: &mut Vec<RuntimeEvent>,
    ) -> bool {
        let Some(native) = session.native.as_mut() else {
            return false;
        };
        let mut restored: Option<RestoreReport> = None;
        let mut fault: Option<String> = None;
        let mut closed: Option<String> = None;
        for event in native.drain_events() {
            match event {
                NativeEvent::Restored { reason, errors } => {
                    restored = Some(RestoreReport { reason, errors })
                }
                NativeEvent::Fault { message } => fault = Some(message),
                NativeEvent::Closed { reason } => closed = Some(reason),
                _ => {}
            }
        }
        if let Some(report) = restored {
            native.close();
            self.surface.close();
            let ok = report.errors.is_empty()
                && matches!(report.reason.as_str(), "completed" | "cancelled");
            self.phase = if ok { Phase::Idle } else { Phase::Failed };
            if !ok {
                self.error = Some(StoreError::new(
                    "execution_failed",
                    if report.errors.is_empty() {
                        report.reason.clone()
                    } else {
                        report.errors.join("；")
                    },
                ));
            }
            events.push(RuntimeEvent::Completed {
                reason: report.reason,
                errors: report.errors,
            });
            return false;
        }
        if let Some(reason) = closed.or_else(|| {
            native
                .is_closed()
                .then(|| native.closed_reason().unwrap_or_default())
        }) {
            let recovered = native.wait_for_recovery(RECOVERY_TIMEOUT_MS);
            native.close();
            self.surface.close();
            self.phase = Phase::Failed;
            let message = if recovered {
                format!("原生运行器已退出：{reason}")
            } else {
                "桌面恢复尚未确认，已禁止开始新的演出。请退出应用后检查桌面状态。".to_string()
            };
            if recovered {
                self.error = Some(StoreError::new("execution_failed", message.clone()));
                events.push(RuntimeEvent::NativeLost(message));
            } else {
                self.error = Some(StoreError::new("restore_failed", message.clone()));
                events.push(RuntimeEvent::RestoreFailed(message));
            }
            return false;
        }
        if let Some(message) = fault {
            // 协议故障：与关闭同样走守护恢复。
            let recovered = native.wait_for_recovery(RECOVERY_TIMEOUT_MS);
            native.close();
            self.surface.close();
            self.phase = Phase::Failed;
            if recovered {
                self.error = Some(StoreError::new("execution_failed", message.clone()));
                events.push(RuntimeEvent::NativeLost(message));
            } else {
                self.error = Some(StoreError::new("restore_failed", message.clone()));
                events.push(RuntimeEvent::RestoreFailed(message));
            }
            return false;
        }
        if session.awaiting_restore {
            if now >= session.restore_deadline {
                let recovered = native.wait_for_recovery(RECOVERY_TIMEOUT_MS);
                native.close();
                self.surface.close();
                self.phase = Phase::Failed;
                let message = if recovered {
                    "已请求恢复桌面，但未收到原生恢复确认".to_string()
                } else {
                    "桌面恢复尚未确认，已禁止开始新的演出。请退出应用后检查桌面状态。".to_string()
                };
                self.error = Some(StoreError::new("restore_failed", message.clone()));
                events.push(RuntimeEvent::RestoreFailed(message));
                return false;
            }
            return true;
        }
        let elapsed = now.saturating_sub(session.started_at);
        if elapsed >= session.guard_ms {
            native.send("cancel", json!({}));
            let _ = native.wait_restored(RESTORE_CONFIRM_MS);
            if !native.wait_for_recovery(RECOVERY_TIMEOUT_MS) {
                self.error = Some(StoreError::new(
                    "restore_failed",
                    "桌面恢复尚未确认，已禁止开始新的演出。请退出应用后检查桌面状态。",
                ));
                events.push(RuntimeEvent::RestoreFailed(
                    "桌面恢复尚未确认，已禁止开始新的演出。请退出应用后检查桌面状态。".to_string(),
                ));
            } else {
                self.error = Some(StoreError::new(
                    "timeout",
                    "演出达到时间上限，已结束并恢复桌面",
                ));
                events.push(RuntimeEvent::GuardTimeout);
            }
            native.close();
            self.surface.close();
            self.phase = Phase::Failed;
            return false;
        }
        if elapsed >= session.hold_ms {
            native.send("progress", json!({ "currentMs": elapsed }));
            session.awaiting_restore = true;
            session.restore_deadline = now.saturating_add(RESTORE_CONFIRM_MS);
            return true;
        }
        if now.saturating_sub(session.last_beat) >= HEARTBEAT_MS {
            native.send("heartbeat", json!({}));
            session.last_beat = now;
        }
        if now.saturating_sub(session.last_progress) >= PROGRESS_MS {
            native.send("progress", json!({ "currentMs": elapsed }));
            session.last_progress = now;
        }
        true
    }

    /// 取消/停止当前会话并恢复桌面。
    pub fn stop(&mut self) -> Result<(), StoreError> {
        if self.closed {
            return Ok(());
        }
        self.phase = Phase::Restoring;
        let failure = self.stop_current(false);
        self.phase = if failure.is_some() {
            Phase::Failed
        } else {
            Phase::Idle
        };
        self.error = failure.clone();
        match failure {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// 内部停会话；返回恢复/停止失败。
    fn stop_current(&mut self, switching: bool) -> Option<StoreError> {
        let Some(mut session) = self.session.take() else {
            if !switching {
                return self.wallpaper.stop().err();
            }
            return None;
        };
        let mut failure = None;
        if session.event {
            if let Some(native) = session.native.as_mut() {
                native.send("cancel", json!({}));
                // 与 `coordinator.ts:149-156` 相同：最多等 2.5 s，然后以 35 s 上限等待
                // 守护进程清理状态日志；恢复确认后才释放执行权。
                let _ = native.wait_restored(RESTORE_CONFIRM_MS);
                if !native.wait_for_recovery(RECOVERY_TIMEOUT_MS) {
                    failure = Some(StoreError::new(
                        "restore_failed",
                        "桌面恢复尚未确认，已禁止开始新的演出。请退出应用后检查桌面状态。",
                    ));
                }
                native.close();
            }
        }
        self.surface.close();
        if failure.is_none() {
            if let Err(error) = self.wallpaper.stop() {
                failure = Some(error);
            }
        }
        failure
    }

    /// 失败清理（准备阶段报错后调用）；不覆盖原始错误。
    fn fail_cleanup(&mut self) {
        if let Some(mut session) = self.session.take() {
            if let Some(native) = session.native.as_mut() {
                native.send("cancel", json!({}));
                let _ = native.wait_restored(200);
                native.close();
            }
        }
        self.surface.close();
        let _ = self.wallpaper.stop();
        self.phase = Phase::Idle;
    }

    /// 关闭媒体宿主（退出产品）。
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        let _ = self.stop();
        self.closed = true;
        self.wallpaper.close();
        self.phase = Phase::Idle;
    }
}

impl Drop for MediaRuntime {
    fn drop(&mut self) {
        if !self.closed {
            self.close();
        }
    }
}

// ---------------------------------------------------------------------------
// 计划构造
// ---------------------------------------------------------------------------

fn build_plan(
    store: &Store,
    mode: DesktopMode,
    state: &DesktopState,
    item: &DesktopItem,
    revision: Option<&PublishedEvent>,
    displays: &[Display],
) -> Result<WallpaperPlan, StoreError> {
    let profile = state.profiles.get(mode);
    let settings = &profile.settings;
    let primary = displays
        .iter()
        .find(|display| display.primary)
        .or_else(|| displays.first())
        .expect("normalized_displays 至少返回一块屏幕");
    let target_display = settings
        .wallpaper_display_id
        .as_deref()
        .and_then(|id| displays.iter().find(|display| display.id == id))
        .unwrap_or(primary);
    let background_id = if item.kind == ItemKind::Asset {
        Some(item.id.clone())
    } else {
        settings.wallpaper_id.clone()
    };
    let layout = match settings.wallpaper_layout {
        WallpaperLayout::Duplicate => LivelyLayout::Duplicate,
        WallpaperLayout::Span => LivelyLayout::Span,
        WallpaperLayout::Single | WallpaperLayout::PerDisplay => LivelyLayout::Per,
    };
    let monitors = displays
        .iter()
        .map(|display| display.index)
        .collect::<Vec<_>>();
    let mut targets = Vec::new();
    match settings.wallpaper_layout {
        WallpaperLayout::Duplicate | WallpaperLayout::Span => {
            if let Some(id) = background_id.as_deref() {
                targets.push(WallpaperTarget {
                    path: store.asset_path(id)?,
                    monitor: None,
                });
            }
        }
        WallpaperLayout::PerDisplay => {
            for assignment in &settings.wallpaper_assignments {
                let Some(display) = displays
                    .iter()
                    .find(|display| display.id == assignment.display_id)
                else {
                    continue;
                };
                targets.push(WallpaperTarget {
                    path: store.asset_path(&assignment.asset_id)?,
                    monitor: Some(display.index),
                });
            }
            if targets.is_empty() {
                if let Some(id) = background_id.as_deref() {
                    targets.push(WallpaperTarget {
                        path: store.asset_path(id)?,
                        monitor: Some(target_display.index),
                    });
                }
            }
        }
        WallpaperLayout::Single => {
            if let Some(id) = background_id.as_deref() {
                targets.push(WallpaperTarget {
                    path: store.asset_path(id)?,
                    monitor: Some(target_display.index),
                });
            }
        }
    }
    let playlist = if item.kind == ItemKind::Asset {
        playlist_state(store, profile, item)?
    } else {
        None
    };
    let hold_ms = if item.kind == ItemKind::Event {
        revision
            .map(|revision| event_duration_ms(&revision.spec))
            .transpose()?
            .unwrap_or(0)
    } else {
        hold_ms_for_asset(store, profile, item)?
    };
    Ok(WallpaperPlan {
        layout,
        fit: settings.wallpaper_fit,
        monitors,
        targets,
        paused: settings.paused,
        volume: settings.volume,
        playlist,
        hold_ms,
    })
}

fn playlist_state(
    store: &Store,
    profile: &super::store::contracts::DesktopProfile,
    item: &DesktopItem,
) -> Result<Option<PlaylistState>, StoreError> {
    let Some(list) = profile.playlist(&profile.selected_playlist_id) else {
        return Ok(None);
    };
    let mut items = Vec::new();
    let mut index = 0usize;
    for candidate in &list.items {
        if candidate.kind != ItemKind::Asset {
            continue;
        }
        let path = store.asset_path(&candidate.id)?;
        if candidate.same(item) {
            index = items.len();
        }
        items.push(path);
    }
    if items.is_empty() {
        return Ok(None);
    }
    Ok(Some(PlaylistState {
        items,
        index,
        interval_ms: interval_ms(list.timing, list.interval_seconds),
    }))
}

fn interval_ms(timing: PlaylistTiming, interval_seconds: i64) -> u64 {
    match timing {
        PlaylistTiming::Interval => (interval_seconds.max(1) as u64) * 1_000,
        PlaylistTiming::Duration => (interval_seconds.max(0) as u64) * 1_000,
    }
}

fn hold_ms_for_asset(
    store: &Store,
    profile: &super::store::contracts::DesktopProfile,
    item: &DesktopItem,
) -> Result<u64, StoreError> {
    let Some(list) = profile.playlist(&profile.selected_playlist_id) else {
        return Ok(300_000);
    };
    let interval = interval_ms(list.timing, list.interval_seconds);
    if list.timing == PlaylistTiming::Duration {
        let asset = store.asset(&item.id)?;
        if let Some(duration) = asset_duration_ms(&asset) {
            return Ok((duration.max(1000.0)) as u64);
        }
    }
    Ok(if interval == 0 { 300_000 } else { interval })
}

fn event_duration_ms(spec: &Value) -> Result<u64, StoreError> {
    let duration = spec
        .get("durationMs")
        .and_then(Value::as_f64)
        .filter(|duration| duration.is_finite() && *duration >= 500.0)
        .ok_or_else(|| StoreError::new(CODE_INVALID_DURATION, "演出时长需在 0.5–30 秒之间"))?;
    Ok(duration as u64)
}

fn video_media_paths(store: &Store, spec: &Value) -> Result<Vec<PathBuf>, StoreError> {
    let mut paths = Vec::new();
    for id in video_asset_ids(spec) {
        if let Ok(path) = store.asset_path(&id) {
            paths.push(path);
        }
    }
    Ok(paths)
}

/// 把发布版本的动作编译成原生 `start` 的 `actions`。
///
/// 与 `coordinator.ts:115` 同一规则：窗口/鼠标动作剔除 `trackId` 后原样传递；
/// 图标动作只发 `{id,atMs,kind}`，`force-field` 落成 `icons-fall`、进入合成后
/// `show-icons` 落成 `hide-icons`。
fn event_start_spec(spec: &Value, duration: u64) -> Result<Value, StoreError> {
    let actions = spec
        .get("actions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if actions.len() > 64 {
        return Err(StoreError::new(CODE_INVALID_REQUEST, "演出动作最多 64 个"));
    }
    let compositing = actions.iter().any(|action| {
        matches!(
            action.get("kind").and_then(Value::as_str),
            Some("icons-fall" | "force-field")
        )
    });
    let mut compiled = Vec::new();
    for action in actions {
        let Some(kind) = action.get("kind").and_then(Value::as_str) else {
            continue;
        };
        let id = action.get("id").cloned().unwrap_or(Value::Null);
        let at_ms = action.get("atMs").cloned().unwrap_or(Value::from(0));
        if action.get("atMs").and_then(Value::as_u64).unwrap_or(0) >= duration {
            return Err(StoreError::new(
                CODE_INVALID_DURATION,
                "动作必须位于演出时长内",
            ));
        }
        if kind.starts_with("window-") || kind == "mouse-sequence" {
            let mut native = Map::new();
            native.insert("id".to_string(), id);
            native.insert("atMs".to_string(), at_ms);
            native.insert("kind".to_string(), Value::String(kind.to_string()));
            for key in ["points", "target", "bounds", "durationMs", "easing"] {
                if let Some(value) = action.get(key) {
                    native.insert(key.to_string(), value.clone());
                }
            }
            compiled.push(Value::Object(native));
        } else {
            let mapped = if kind == "force-field" {
                "icons-fall"
            } else if compositing && kind == "show-icons" {
                "hide-icons"
            } else {
                kind
            };
            compiled.push(json!({ "id": id, "atMs": at_ms, "kind": mapped }));
        }
    }
    Ok(json!({
        "durationMs": duration,
        "actions": compiled,
        "excludePid": std::process::id(),
        "lockDesktop": true
    }))
}

// ---------------------------------------------------------------------------
// 控制器（命令接线）
// ---------------------------------------------------------------------------

/// 媒体宿主接口（`MediaRuntime` 实现；测试注入记录用假宿主）。
pub trait PlaybackHost: Send {
    /// 当前阶段。
    fn phase(&self) -> Phase;
    /// 应用/开始。
    fn apply(
        &mut self,
        store: &Store,
        mode: DesktopMode,
        state: &DesktopState,
        item: &DesktopItem,
        revision: Option<&PublishedEvent>,
        auto_play: bool,
    ) -> Result<(), StoreError>;
    /// 停止并恢复。
    fn stop(&mut self) -> Result<(), StoreError>;
    /// 周期驱动。
    fn tick(&mut self) -> Vec<RuntimeEvent>;
    /// 关闭。
    fn close(&mut self);
}

impl PlaybackHost for MediaRuntime {
    fn phase(&self) -> Phase {
        self.phase()
    }

    fn apply(
        &mut self,
        store: &Store,
        mode: DesktopMode,
        state: &DesktopState,
        item: &DesktopItem,
        revision: Option<&PublishedEvent>,
        auto_play: bool,
    ) -> Result<(), StoreError> {
        self.apply(store, mode, state, item, revision, auto_play)
    }

    fn stop(&mut self) -> Result<(), StoreError> {
        self.stop()
    }

    fn tick(&mut self) -> Vec<RuntimeEvent> {
        self.tick()
    }

    fn close(&mut self) {
        self.close()
    }
}

/// P2 无媒体宿主（`Application::open` 的默认；保持 P2 行为逐字节不变）。
#[derive(Debug, Default)]
pub struct StateOnlyHost {
    phase: Phase,
    closed: bool,
}

impl StateOnlyHost {
    /// 新建。
    pub fn new() -> Self {
        Self::default()
    }
}

impl PlaybackHost for StateOnlyHost {
    fn phase(&self) -> Phase {
        self.phase
    }

    fn apply(
        &mut self,
        _store: &Store,
        _mode: DesktopMode,
        _state: &DesktopState,
        _item: &DesktopItem,
        _revision: Option<&PublishedEvent>,
        _auto_play: bool,
    ) -> Result<(), StoreError> {
        if self.closed {
            return Err(StoreError::new("closing", "应用正在退出"));
        }
        self.phase = Phase::Running;
        Ok(())
    }

    fn stop(&mut self) -> Result<(), StoreError> {
        self.phase = Phase::Idle;
        Ok(())
    }

    fn tick(&mut self) -> Vec<RuntimeEvent> {
        Vec::new()
    }

    fn close(&mut self) {
        self.closed = true;
        self.phase = Phase::Idle;
    }
}

/// 命令层：P2 持久化状态机 + 媒体宿主。
pub struct PlaybackController {
    machine: DesktopPlayback,
    host: Box<dyn PlaybackHost>,
    closed: bool,
}

impl PlaybackController {
    /// 用现成媒体宿主组装。
    pub fn new(machine: DesktopPlayback, host: Box<dyn PlaybackHost>) -> Self {
        Self {
            machine,
            host,
            closed: false,
        }
    }

    /// 无媒体宿主（P2 默认行为）。
    pub fn state_only() -> Self {
        Self::new(DesktopPlayback::new(), Box::new(StateOnlyHost::new()))
    }

    /// P2 状态机（只读；其它命令仍直接使用）。
    pub fn machine(&self) -> &DesktopPlayback {
        &self.machine
    }

    /// P2 状态机（可变；设置/列表/装扮命令使用）。
    pub fn machine_mut(&mut self) -> &mut DesktopPlayback {
        &mut self.machine
    }

    /// 媒体宿主（诊断/测试）。
    pub fn host(&self) -> &dyn PlaybackHost {
        self.host.as_ref()
    }

    /// 阶段：媒体宿主优先，空闲时回落到 P2 状态机。
    ///
    /// `desktop.autoplay` / `desktop.outfit.apply` 目前仍直接走 P2 状态机，
    /// 因此空闲宿主也必须反映 P2 的 Running/Failed。
    pub fn phase(&self) -> Option<super::desktop::Phase> {
        match self.host.phase() {
            Phase::Preparing => Some(super::desktop::Phase::Preparing),
            Phase::Running => Some(super::desktop::Phase::Running),
            Phase::Restoring => Some(super::desktop::Phase::Restoring),
            Phase::Failed => Some(super::desktop::Phase::Failed),
            Phase::Idle => self.machine.phase(),
        }
    }

    /// `desktop.play`：先校验/落盘（P2），再应用媒体；媒体失败按 TS `rollback` 恢复。
    pub fn play(
        &mut self,
        store: &Store,
        mode: DesktopMode,
        item: Option<DesktopItem>,
        auto_play: Option<bool>,
    ) -> Result<(), StoreError> {
        if self.closed {
            return Err(StoreError::new(CODE_BUSY, "桌面正在切换，请稍后重试"));
        }
        self.machine.init(store)?;
        let before = self.machine.state().cloned();
        self.machine.play(store, mode, item, auto_play)?;
        let Some(state) = self.machine.state().cloned() else {
            return Err(StoreError::new(CODE_INVALID_REQUEST, "桌面状态尚未初始化"));
        };
        let Some(current) = state.profiles.get(mode).current.clone() else {
            return Err(StoreError::new(CODE_INVALID_REQUEST, "没有可播放的内容"));
        };
        let revision = self.revision_for(store, &current)?;
        let auto = state.profiles.get(mode).auto_play;
        match self
            .host
            .apply(store, mode, &state, &current, revision.as_ref(), auto)
        {
            Ok(()) => Ok(()),
            Err(error) => {
                let _ = self.host.stop();
                let restore = before
                    .map(|before| rollback_state(before))
                    .map(|before| self.machine.restore_state(store, before))
                    .transpose();
                match restore {
                    Ok(_) => Err(error),
                    Err(restore_error) => Err(StoreError::new(
                        "restore_failed",
                        format!("桌面切换失败；上一桌面恢复失败：{restore_error}"),
                    )),
                }
            }
        }
    }

    /// `desktop.outfit.apply`：先按 P2 语义把本套装扮的日常写进图零零播放列表，
    /// 再按媒体宿主应用；媒体失败时回滚到替换前状态（与 [`PlaybackController::play`]
    /// 的 rollback 语义一致）。
    ///
    /// 上游 `DesktopPlayback.applyOutfit` 走的是 `playOnce(..., outfitApply)`：替换列表、
    /// 当前项设为第一条日常、`autoPlay=true`，随后 `applyProfile(next,'tuling')`。
    /// Rust 的 [`super::desktop::DesktopPlayback::outfit_apply`] 负责同一份持久化语义，
    /// 本方法只补「媒体宿主应用 + 失败回滚」这一段（P4b 的窗口层接线）。
    pub fn apply_outfit(
        &mut self,
        store: &Store,
        outfit_id: &str,
        target: &ApplyTarget,
    ) -> Result<(), StoreError> {
        if self.closed {
            return Err(StoreError::new(CODE_BUSY, "桌面正在切换，请稍后重试"));
        }
        self.machine.init(store)?;
        let before = self.machine.state().cloned();
        self.machine.outfit_apply(store, outfit_id, target)?;
        let Some(state) = self.machine.state().cloned() else {
            return Err(StoreError::new(CODE_INVALID_REQUEST, "桌面状态尚未初始化"));
        };
        let profile = state.profiles.get(DesktopMode::Tuling);
        let Some(current) = profile.current.clone() else {
            return Err(StoreError::new(CODE_INVALID_REQUEST, "没有可播放的内容"));
        };
        let auto = profile.auto_play;
        match self
            .host
            .apply(store, DesktopMode::Tuling, &state, &current, None, auto)
        {
            Ok(()) => Ok(()),
            Err(error) => {
                let _ = self.host.stop();
                let restore = before
                    .map(|before| rollback_state(before))
                    .map(|before| self.machine.restore_state(store, before))
                    .transpose();
                match restore {
                    Ok(_) => Err(error),
                    Err(restore_error) => Err(StoreError::new(
                        "restore_failed",
                        format!("桌面切换失败；上一桌面恢复失败：{restore_error}"),
                    )),
                }
            }
        }
    }

    /// `desktop.stop`（`desktop-playback.ts:158`）：先停媒体，再清持久化状态。
    pub fn stop(&mut self, store: &Store) -> Result<(), StoreError> {
        if self.closed {
            return Err(StoreError::new(CODE_BUSY, "桌面正在切换，请稍后重试"));
        }
        self.machine.init(store)?;
        self.host.stop()?;
        self.machine.stop(store)
    }

    /// `desktop.next`：与 TS 相同（先算目标项，再走完整 `play`）。
    pub fn next(
        &mut self,
        store: &Store,
        mode: DesktopMode,
        direction: NextDirection,
    ) -> Result<(), StoreError> {
        let (item, auto_play) = self.machine.next_target(store, mode, direction)?;
        self.play(store, mode, Some(item), Some(auto_play))
    }

    /// `desktop.autoplay`：开启时走完整 `play`（含媒体宿主），关闭只改持久化标记。
    pub fn autoplay(
        &mut self,
        store: &Store,
        mode: DesktopMode,
        enabled: bool,
    ) -> Result<(), StoreError> {
        if !enabled {
            return self.machine.autoplay(store, mode, false);
        }
        self.machine.init(store)?;
        let state = self
            .machine
            .state()
            .cloned()
            .ok_or_else(|| StoreError::new(CODE_INVALID_REQUEST, "桌面状态尚未初始化"))?;
        let profile = state.profiles.get(mode);
        let in_list = profile.current.as_ref().is_some_and(|current| {
            profile
                .playlist(&profile.selected_playlist_id)
                .is_some_and(|list| list.items.iter().any(|item| item.same(current)))
        });
        let item = if in_list {
            profile.current.clone()
        } else {
            None
        };
        self.play(store, mode, item, Some(true))
    }

    /// 周期驱动：自动切段、演出结束推进、失败关闭自动播放。
    pub fn tick(&mut self, store: &Store) -> Result<(), StoreError> {
        if self.closed {
            return Ok(());
        }
        let events = self.host.tick();
        for event in events {
            match event {
                RuntimeEvent::Completed { errors, .. } => {
                    let Some(state) = self.machine.state().cloned() else {
                        continue;
                    };
                    let Some(mode) = state.active_mode else {
                        continue;
                    };
                    if !errors.is_empty() || self.host.phase() == Phase::Failed {
                        self.machine.autoplay(store, mode, false)?;
                    } else if state.profiles.get(mode).auto_play {
                        self.next(store, mode, NextDirection::Next)?;
                    }
                }
                RuntimeEvent::Advance => {
                    let Some(state) = self.machine.state().cloned() else {
                        continue;
                    };
                    let Some(mode) = state.active_mode else {
                        continue;
                    };
                    if state.profiles.get(mode).auto_play {
                        self.next(store, mode, NextDirection::Next)?;
                    }
                }
                RuntimeEvent::GuardTimeout
                | RuntimeEvent::NativeLost(_)
                | RuntimeEvent::BackendLost(_)
                | RuntimeEvent::RestoreFailed(_) => {
                    let Some(state) = self.machine.state().cloned() else {
                        continue;
                    };
                    let Some(mode) = state.active_mode else {
                        continue;
                    };
                    if state.profiles.get(mode).auto_play {
                        self.machine.autoplay(store, mode, false)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// 退出收尾：停止媒体宿主；**无论 `Host::stop` 是否成功都清理 Store 的
    /// `activeMode`**（复审 P2），随后关闭宿主。
    ///
    /// 与 [`PlaybackController::stop`] 的区别：普通停止失败保留最后成功配置（P4a
    /// `failed_restore_keeps_active_mode` 语义）；退出时应用即将消失，残留
    /// `activeMode` 会让下次启动误以为桌面仍在播放，因此这里强制清理。
    pub fn shutdown(&mut self, store: &Store) -> Result<(), StoreError> {
        if self.closed {
            return Ok(());
        }
        let stop_result = self.host.stop();
        let clear_result = self.machine.stop(store);
        if let Err(error) = &clear_result {
            eprintln!(
                "[desktop-media] 退出清理 activeMode 失败: {}",
                error.message
            );
        }
        self.closed = true;
        self.host.close();
        match stop_result {
            Err(error) => Err(error),
            Ok(()) => clear_result,
        }
    }

    /// 关闭（退出产品）。
    pub fn close(&mut self) {
        self.closed = true;
        self.host.close();
    }

    fn revision_for(
        &self,
        store: &Store,
        item: &DesktopItem,
    ) -> Result<Option<PublishedEvent>, StoreError> {
        if item.kind != ItemKind::Event {
            return Ok(None);
        }
        let published = store.published(false)?;
        published
            .into_iter()
            .find(|revision| spec_id(&revision.spec) == Some(item.id.as_str()))
            .map(Some)
            .ok_or_else(|| StoreError::new(CODE_EVENT_MISSING, MSG_EVENT_MISSING))
    }
}

/// TS `rollback`：两套自动播放关闭、互动项回退到已保存壁纸。
fn rollback_state(mut state: DesktopState) -> DesktopState {
    for profile in [&mut state.profiles.wallpaper, &mut state.profiles.tuling] {
        profile.auto_play = false;
        if profile
            .current
            .as_ref()
            .is_some_and(|item| item.kind == ItemKind::Event)
        {
            profile.current = profile
                .settings
                .wallpaper_id
                .as_ref()
                .map(|id| DesktopItem::asset(id.clone()));
        }
    }
    state
}

// ---------------------------------------------------------------------------
// 测试辅助
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::desktop::{DesktopPlayback, NextDirection};
    use crate::logic::store::contracts::{
        OutfitAssignment, PlaylistTiming, PublishedEvent, WallpaperLayout,
    };
    use crate::logic::store::{Store, StoreOptions};
    use rusqlite::{params as sql_params, Connection};
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    const IMAGE: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    const VIDEO: &str = "123e4567-e89b-12d3-a456-426614174000";

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "p4a-playback-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seed_asset(store: &Store, id: &str, file: &str, kind: &str, duration_ms: Option<i64>) {
        std::fs::write(store.root().join("assets").join(file), b"fake").unwrap();
        let asset = json!({
            "id": id,
            "name": file,
            "kind": kind,
            "createdAt": "2026-11-28T10:00:00.000Z",
            "bytes": 4,
            "width": 640,
            "height": 480,
            "durationMs": duration_ms,
            "url": format!("too-asset://media/{id}"),
            "thumbnail": format!("too-asset://media/{id}/thumb"),
            "source": "import"
        });
        let connection = Connection::open(store.path()).unwrap();
        connection
            .execute(
                "INSERT OR REPLACE INTO assets VALUES (?1, ?2, ?3)",
                sql_params![id, file, serde_json::to_string(&asset).unwrap()],
            )
            .unwrap();
    }

    /// 一套已保存的「壁纸」桌面：列表 = [video, image]，当前 = video，自动播放。
    fn base(tag: &str) -> (Store, PathBuf, DesktopState) {
        let root = temp_dir(tag);
        let store = Store::open_with(&root, StoreOptions::primary()).unwrap();
        seed_asset(&store, IMAGE, "image.png", "image", None);
        seed_asset(&store, VIDEO, "video.mp4", "video", Some(1000));
        let mut state = store.desktop_state().unwrap();
        state.profiles.wallpaper.playlists[0].items =
            vec![DesktopItem::asset(VIDEO), DesktopItem::asset(IMAGE)];
        state.profiles.wallpaper.playlists[0].timing = PlaylistTiming::Duration;
        state.profiles.wallpaper.playlists[0].interval_seconds = 300;
        state.profiles.wallpaper.current = Some(DesktopItem::asset(VIDEO));
        state.profiles.wallpaper.settings.wallpaper_id = Some(VIDEO.to_string());
        state.profiles.wallpaper.settings.wallpaper_layout = WallpaperLayout::Single;
        state.profiles.wallpaper.settings.wallpaper_display_id = Some("primary".to_string());
        state.profiles.wallpaper.auto_play = true;
        state.active_mode = Some(DesktopMode::Wallpaper);
        let state = store.save_desktop_state(&state).unwrap();
        (store, root, state)
    }

    fn revision(duration_ms: u64) -> PublishedEvent {
        PublishedEvent {
            revision_id: "cccccccc-dddd-4eee-8fff-aaaaaaaaaaaa".to_string(),
            revision: 1,
            spec: json!({
                "id": "dddddddd-eeee-4fff-8aaa-bbbbbbbbbbbb",
                "name": "测试演出",
                "durationMs": duration_ms,
                "actions": [],
                "fit": "cover",
                "muted": true
            }),
            published_at: "2026-11-28T10:00:00.000Z".to_string(),
        }
    }

    #[derive(Default)]
    struct NativeState {
        requests: Vec<(String, Value)>,
        sent: Vec<(String, Value)>,
        restored: Option<RestoreReport>,
        closed: Option<String>,
        closed_reported: bool,
        recovery: bool,
        recovery_calls: usize,
        fail_start: Option<StoreError>,
        auto_finish: bool,
        auto_cancel: bool,
        duration: u64,
        opened: usize,
        closed_calls: usize,
    }

    struct FakeNative {
        state: Arc<Mutex<NativeState>>,
    }

    impl FakeNative {
        fn new() -> (Self, Arc<Mutex<NativeState>>) {
            let state = Arc::new(Mutex::new(NativeState::default()));
            (
                Self {
                    state: state.clone(),
                },
                state,
            )
        }
    }

    struct FakePort {
        state: Arc<Mutex<NativeState>>,
    }

    impl NativeFactory for FakeNative {
        fn open(&mut self) -> Result<Box<dyn NativePort>, StoreError> {
            self.state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .opened += 1;
            Ok(Box::new(FakePort {
                state: self.state.clone(),
            }))
        }
    }

    impl NativePort for FakePort {
        fn request(&mut self, kind: &str, fields: Value) -> Result<Value, StoreError> {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            state.requests.push((kind.to_string(), fields.clone()));
            if kind == "start" {
                state.duration = fields
                    .get("spec")
                    .and_then(|spec| spec.get("durationMs"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                if let Some(error) = &state.fail_start {
                    return Err(error.clone());
                }
            }
            Ok(json!({ "started": true }))
        }

        fn send(&mut self, kind: &str, fields: Value) {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            state.sent.push((kind.to_string(), fields.clone()));
            match kind {
                "cancel" if state.auto_cancel => {
                    state.restored = Some(RestoreReport {
                        reason: "cancelled".to_string(),
                        errors: Vec::new(),
                    });
                }
                "progress"
                    if state.auto_finish
                        && fields.get("currentMs").and_then(Value::as_u64).unwrap_or(0)
                            >= state.duration =>
                {
                    state.restored = Some(RestoreReport {
                        reason: "completed".to_string(),
                        errors: Vec::new(),
                    });
                }
                _ => {}
            }
        }

        fn drain_events(&mut self) -> Vec<NativeEvent> {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(restored) = state.restored.take() {
                return vec![NativeEvent::Restored {
                    reason: restored.reason,
                    errors: restored.errors,
                }];
            }
            if let Some(reason) = state.closed.clone().filter(|_| !state.closed_reported) {
                state.closed_reported = true;
                return vec![NativeEvent::Closed { reason }];
            }
            Vec::new()
        }

        fn wait_restored(&mut self, _timeout_ms: u64) -> Option<RestoreReport> {
            self.state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .restored
                .take()
        }

        fn wait_for_recovery(&mut self, _timeout_ms: u64) -> bool {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            state.recovery_calls += 1;
            state.recovery
        }

        fn close(&mut self) {
            self.state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .closed_calls += 1;
        }

        fn is_closed(&self) -> bool {
            self.state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .closed
                .is_some()
        }

        fn closed_reason(&self) -> Option<String> {
            self.state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .closed
                .clone()
        }
    }

    struct WallpaperState {
        health: BackendHealth,
        plans: Vec<WallpaperPlan>,
        ensures: usize,
        stopped: usize,
        closes: usize,
        settings: Vec<(bool, i64)>,
        fail_apply: Option<StoreError>,
        fail_stop: Option<StoreError>,
    }

    impl Default for WallpaperState {
        fn default() -> Self {
            Self {
                health: BackendHealth::Ready,
                plans: Vec::new(),
                ensures: 0,
                stopped: 0,
                closes: 0,
                settings: Vec::new(),
                fail_apply: None,
                fail_stop: None,
            }
        }
    }

    struct FakeWallpaper {
        state: Arc<Mutex<WallpaperState>>,
    }

    impl FakeWallpaper {
        fn new() -> (Self, Arc<Mutex<WallpaperState>>) {
            let state = Arc::new(Mutex::new(WallpaperState::default()));
            (
                Self {
                    state: state.clone(),
                },
                state,
            )
        }
    }

    impl WallpaperBackend for FakeWallpaper {
        fn ensure(&mut self) -> Result<(), StoreError> {
            self.state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .ensures += 1;
            Ok(())
        }

        fn apply(&mut self, plan: &WallpaperPlan) -> Result<(), StoreError> {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(error) = &state.fail_apply {
                return Err(error.clone());
            }
            state.plans.push(plan.clone());
            Ok(())
        }

        fn settings(&mut self, paused: bool, volume: i64) -> Result<(), StoreError> {
            self.state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .settings
                .push((paused, volume));
            Ok(())
        }

        fn stop(&mut self) -> Result<(), StoreError> {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            state.stopped += 1;
            if let Some(error) = &state.fail_stop {
                return Err(error.clone());
            }
            Ok(())
        }

        fn close(&mut self) {
            self.state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .closes += 1;
        }

        fn health(&self) -> BackendHealth {
            self.state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .health
                .clone()
        }
    }

    #[derive(Default)]
    struct SurfaceState {
        prepared: usize,
        shown: usize,
        closed: usize,
        media: Vec<PathBuf>,
    }

    struct FakeSurface {
        state: Arc<Mutex<SurfaceState>>,
    }

    impl FakeSurface {
        fn new() -> (Self, Arc<Mutex<SurfaceState>>) {
            let state = Arc::new(Mutex::new(SurfaceState::default()));
            (
                Self {
                    state: state.clone(),
                },
                state,
            )
        }
    }

    impl VideoSurface for FakeSurface {
        fn prepare(&mut self, _spec: &Value, media: &[PathBuf]) -> Result<(), StoreError> {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            state.prepared += 1;
            state.media = media.to_vec();
            Ok(())
        }

        fn show(&mut self) -> Result<(), StoreError> {
            self.state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .shown += 1;
            Ok(())
        }

        fn hide(&mut self) {}

        fn close(&mut self) {
            self.state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .closed += 1;
        }
    }

    struct Harness {
        runtime: MediaRuntime,
        native: Arc<Mutex<NativeState>>,
        wallpaper: Arc<Mutex<WallpaperState>>,
        surface: Arc<Mutex<SurfaceState>>,
        clock: Arc<ManualClock>,
    }

    fn harness() -> Harness {
        let (native, native_state) = FakeNative::new();
        let (wallpaper, wallpaper_state) = FakeWallpaper::new();
        let (surface, surface_state) = FakeSurface::new();
        let clock = Arc::new(ManualClock::new(1_000));
        Harness {
            runtime: MediaRuntime::new(
                Box::new(native),
                Box::new(wallpaper),
                Box::new(surface),
                clock.clone(),
            ),
            native: native_state,
            wallpaper: wallpaper_state,
            surface: surface_state,
            clock,
        }
    }

    fn apply_asset(
        harness: &mut Harness,
        store: &Store,
        state: &DesktopState,
    ) -> Result<(), StoreError> {
        harness.runtime.apply(
            store,
            DesktopMode::Wallpaper,
            state,
            &DesktopItem::asset(VIDEO),
            None,
            true,
        )
    }

    #[test]
    fn asset_apply_runs_and_stop_restores_desktop() {
        let (store, root, state) = base("asset");
        let mut harness = harness();
        apply_asset(&mut harness, &store, &state).expect("应用壁纸");
        assert_eq!(harness.runtime.phase(), Phase::Running);
        {
            let wallpaper = harness
                .wallpaper
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            assert_eq!(wallpaper.plans.len(), 1);
            assert_eq!(wallpaper.plans[0].layout, LivelyLayout::Per);
            assert_eq!(wallpaper.plans[0].targets.len(), 1);
            assert_eq!(
                wallpaper.settings,
                vec![(false, state.profiles.wallpaper.settings.volume)]
            );
        }
        harness.clock.advance(1_000);
        assert_eq!(harness.runtime.tick(), vec![RuntimeEvent::Advance]);
        harness.runtime.stop().expect("恢复桌面");
        assert_eq!(harness.runtime.phase(), Phase::Idle);
        assert!(
            harness
                .wallpaper
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .stopped
                >= 1
        );
        assert_eq!(
            harness
                .native
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .opened,
            0,
            "素材不启动原生"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn prepare_failure_leaves_failed_phase_and_stops_backend() {
        let (store, root, state) = base("prepare-fail");
        let mut harness = harness();
        harness
            .wallpaper
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .fail_apply = Some(StoreError::new("backend_unavailable", "壁纸引擎调用失败"));
        let error = apply_asset(&mut harness, &store, &state).unwrap_err();
        assert_eq!(error.code, "backend_unavailable");
        assert_eq!(harness.runtime.phase(), Phase::Failed);
        assert!(harness.runtime.error().is_some());
        assert!(
            harness
                .wallpaper
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .stopped
                >= 1
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn event_runs_then_completes_and_restores() {
        let (store, root, _) = base("event");
        let mut harness = harness();
        harness
            .native
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .auto_finish = true;
        let revision = revision(3_000);
        harness
            .runtime
            .apply(
                &store,
                DesktopMode::Tuling,
                &state_tuling(&store),
                &DesktopItem {
                    kind: ItemKind::Event,
                    id: "dddddddd-eeee-4fff-8aaa-bbbbbbbbbbbb".to_string(),
                },
                Some(&revision),
                true,
            )
            .expect("开始演出");
        assert_eq!(harness.runtime.phase(), Phase::Running);
        {
            let native = harness
                .native
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            assert_eq!(native.opened, 1);
            let (kind, fields) = native
                .requests
                .iter()
                .find(|(kind, _)| kind == "start")
                .unwrap();
            assert_eq!(kind.as_str(), "start");
            assert_eq!(fields["spec"]["durationMs"], 3_000);
        }
        assert_eq!(
            harness
                .surface
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .prepared,
            1
        );
        assert_eq!(
            harness
                .surface
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .shown,
            1
        );
        harness.clock.advance(1_000);
        assert!(harness.runtime.tick().is_empty());
        harness.clock.advance(2_000);
        assert!(harness.runtime.tick().is_empty(), "发送进度后等待 restored");
        let events = harness.runtime.tick();
        assert_eq!(
            events,
            vec![RuntimeEvent::Completed {
                reason: "completed".to_string(),
                errors: Vec::new()
            }]
        );
        assert_eq!(harness.runtime.phase(), Phase::Idle);
        assert_eq!(
            harness
                .surface
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .closed,
            1
        );
        assert_eq!(
            harness
                .native
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .closed_calls,
            1
        );
        let _ = std::fs::remove_dir_all(root);
    }

    fn state_tuling(store: &Store) -> DesktopState {
        let mut state = store.desktop_state().unwrap();
        state.active_mode = Some(DesktopMode::Tuling);
        state
    }

    #[test]
    fn event_guard_fires_at_duration_plus_four_seconds() {
        let (store, root, _) = base("guard");
        let mut harness = harness();
        // 不自动结束：只能靠宿主 34 s 守卫（3 s 演出 → duration+4 s）。
        harness
            .native
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .recovery = true;
        let revision = revision(3_000);
        harness
            .runtime
            .apply(
                &store,
                DesktopMode::Tuling,
                &state_tuling(&store),
                &DesktopItem {
                    kind: ItemKind::Event,
                    id: "dddddddd-eeee-4fff-8aaa-bbbbbbbbbbbb".to_string(),
                },
                Some(&revision),
                true,
            )
            .unwrap();
        harness.clock.advance(7_000);
        assert_eq!(harness.runtime.tick(), vec![RuntimeEvent::GuardTimeout]);
        assert_eq!(harness.runtime.phase(), Phase::Failed);
        let native = harness
            .native
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        assert!(native.sent.iter().any(|(kind, _)| kind == "cancel"));
        assert_eq!(native.recovery_calls, 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn event_longer_than_thirty_seconds_is_rejected_before_desktop_changes() {
        let (store, root, _) = base("too-long");
        let mut harness = harness();
        let revision = revision(MAX_EVENT_MS + 1);
        let error = harness
            .runtime
            .apply(
                &store,
                DesktopMode::Tuling,
                &state_tuling(&store),
                &DesktopItem {
                    kind: ItemKind::Event,
                    id: "dddddddd-eeee-4fff-8aaa-bbbbbbbbbbbb".to_string(),
                },
                Some(&revision),
                true,
            )
            .unwrap_err();
        assert_eq!(error.code, "invalid_duration");
        assert_eq!(error.message, "演出时长不能超过 30 秒");
        assert_eq!(
            harness
                .wallpaper
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .ensures,
            0
        );
        assert_eq!(
            harness
                .native
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .opened,
            0
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn event_without_background_does_not_require_lively() {
        let (store, root, _) = base("event-no-bg");
        let mut harness = harness();
        harness
            .wallpaper
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .health = BackendHealth::Missing;
        harness
            .native
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .auto_finish = true;
        let mut state = state_tuling(&store);
        state.profiles.tuling.settings.wallpaper_id = None;
        let revision = revision(3_000);
        harness
            .runtime
            .apply(
                &store,
                DesktopMode::Tuling,
                &state,
                &DesktopItem {
                    kind: ItemKind::Event,
                    id: "dddddddd-eeee-4fff-8aaa-bbbbbbbbbbbb".to_string(),
                },
                Some(&revision),
                true,
            )
            .expect("没有背景的演出不依赖 Lively");
        assert_eq!(harness.runtime.phase(), Phase::Running);
        let wallpaper = harness
            .wallpaper
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        assert_eq!(wallpaper.ensures, 0, "空计划走 stop，不启动引擎");
        assert!(wallpaper.stopped >= 1);
        drop(wallpaper);
        assert_eq!(
            harness
                .native
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .opened,
            1
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn native_crash_restores_via_guardian_and_reports_loss() {
        let (store, root, _) = base("crash");
        let mut harness = harness();
        harness
            .native
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .recovery = true;
        let revision = revision(3_000);
        harness
            .runtime
            .apply(
                &store,
                DesktopMode::Tuling,
                &state_tuling(&store),
                &DesktopItem {
                    kind: ItemKind::Event,
                    id: "dddddddd-eeee-4fff-8aaa-bbbbbbbbbbbb".to_string(),
                },
                Some(&revision),
                true,
            )
            .unwrap();
        harness
            .native
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .closed = Some("原生运行器已退出 (1) boom".to_string());
        let events = harness.runtime.tick();
        assert!(matches!(events.as_slice(), [RuntimeEvent::NativeLost(_)]));
        assert_eq!(harness.runtime.phase(), Phase::Failed);
        assert_eq!(
            harness
                .surface
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .closed,
            1
        );
        assert_eq!(
            harness
                .native
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .recovery_calls,
            1
        );

        // 守护恢复未确认 → RestoreFailed（禁止开始新的演出）。
        let mut harness2 = self::harness();
        let revision2 = self::revision(3_000);
        harness2
            .runtime
            .apply(
                &store,
                DesktopMode::Tuling,
                &state_tuling(&store),
                &DesktopItem {
                    kind: ItemKind::Event,
                    id: "dddddddd-eeee-4fff-8aaa-bbbbbbbbbbbb".to_string(),
                },
                Some(&revision2),
                true,
            )
            .unwrap();
        harness2
            .native
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .closed = Some("原生运行器已退出 (1) boom".to_string());
        let events = harness2.runtime.tick();
        assert!(matches!(
            events.as_slice(),
            [RuntimeEvent::RestoreFailed(_)]
        ));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn stop_cancels_event_and_waits_for_restore() {
        let (store, root, _) = base("stop-event");
        let mut harness = harness();
        {
            let mut native = harness
                .native
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            native.auto_cancel = true;
            native.recovery = true;
        }
        let revision = revision(3_000);
        harness
            .runtime
            .apply(
                &store,
                DesktopMode::Tuling,
                &state_tuling(&store),
                &DesktopItem {
                    kind: ItemKind::Event,
                    id: "dddddddd-eeee-4fff-8aaa-bbbbbbbbbbbb".to_string(),
                },
                Some(&revision),
                true,
            )
            .unwrap();
        harness.runtime.stop().expect("取消成功");
        assert_eq!(harness.runtime.phase(), Phase::Idle);
        let native = harness
            .native
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        assert!(native.sent.iter().any(|(kind, _)| kind == "cancel"));
        assert_eq!(native.closed_calls, 1);
        assert!(
            harness
                .wallpaper
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .stopped
                >= 1
        );
        assert_eq!(
            harness
                .surface
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .closed,
            1
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn wallpaper_backend_loss_is_reported_by_tick() {
        let (store, root, state) = base("backend-lost");
        let mut harness = harness();
        apply_asset(&mut harness, &store, &state).unwrap();
        harness
            .wallpaper
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .health = BackendHealth::Crashed("壁纸引擎已退出，桌面已恢复".to_string());
        let events = harness.runtime.tick();
        assert!(matches!(events.as_slice(), [RuntimeEvent::BackendLost(_)]));
        assert_eq!(harness.runtime.phase(), Phase::Failed);
        assert!(
            harness
                .wallpaper
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .stopped
                >= 1
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[derive(Default)]
    struct ProbeState {
        phase: Phase,
        applied: Vec<(DesktopMode, DesktopItem, bool)>,
        stopped: usize,
        tick_events: VecDeque<RuntimeEvent>,
        fail_apply: Option<StoreError>,
        fail_stop: Option<StoreError>,
    }

    struct ProbeHost {
        state: Arc<Mutex<ProbeState>>,
    }

    impl PlaybackHost for ProbeHost {
        fn phase(&self) -> Phase {
            self.state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .phase
        }

        fn apply(
            &mut self,
            _store: &Store,
            mode: DesktopMode,
            _state: &DesktopState,
            item: &DesktopItem,
            _revision: Option<&PublishedEvent>,
            auto_play: bool,
        ) -> Result<(), StoreError> {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(error) = &state.fail_apply {
                return Err(error.clone());
            }
            state.applied.push((mode, item.clone(), auto_play));
            state.phase = Phase::Running;
            Ok(())
        }

        fn stop(&mut self) -> Result<(), StoreError> {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            state.stopped += 1;
            if let Some(error) = state.fail_stop.clone() {
                state.phase = Phase::Failed;
                return Err(error);
            }
            state.phase = Phase::Idle;
            Ok(())
        }

        fn tick(&mut self) -> Vec<RuntimeEvent> {
            self.state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .tick_events
                .drain(..)
                .collect()
        }

        fn close(&mut self) {
            self.state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .phase = Phase::Idle;
        }
    }

    fn controller() -> (PlaybackController, Arc<Mutex<ProbeState>>) {
        let state = Arc::new(Mutex::new(ProbeState::default()));
        (
            PlaybackController::new(
                DesktopPlayback::new(),
                Box::new(ProbeHost {
                    state: state.clone(),
                }),
            ),
            state,
        )
    }

    #[test]
    fn command_play_stop_next_use_the_real_state_machine() {
        let (store, root, _) = base("controller");
        let (mut playback, probe) = controller();
        playback
            .play(
                &store,
                DesktopMode::Wallpaper,
                Some(DesktopItem::asset(VIDEO)),
                Some(true),
            )
            .unwrap();
        assert_eq!(
            probe
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .applied
                .len(),
            1
        );
        {
            let state = store.desktop_state().unwrap();
            assert_eq!(state.active_mode, Some(DesktopMode::Wallpaper));
            assert_eq!(
                state.profiles.wallpaper.current,
                Some(DesktopItem::asset(VIDEO))
            );
            assert!(state.profiles.wallpaper.auto_play);
        }
        playback
            .next(&store, DesktopMode::Wallpaper, NextDirection::Next)
            .unwrap();
        {
            let state = store.desktop_state().unwrap();
            assert_eq!(
                state.profiles.wallpaper.current,
                Some(DesktopItem::asset(IMAGE))
            );
            assert_eq!(
                probe
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .applied
                    .len(),
                2
            );
        }
        playback.stop(&store).unwrap();
        assert_eq!(store.desktop_state().unwrap().active_mode, None);
        assert_eq!(
            probe
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .stopped,
            1
        );
        assert_eq!(playback.phase(), Some(crate::logic::desktop::Phase::Idle));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn failed_media_rolls_back_persisted_state() {
        let (store, root, _) = base("controller-fail");
        let (mut playback, probe) = controller();
        let before = store.desktop_state().unwrap();
        probe
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .fail_apply = Some(StoreError::new(
            "backend_unavailable",
            "找不到桌面交互运行器",
        ));
        let error = playback
            .play(
                &store,
                DesktopMode::Tuling,
                Some(DesktopItem::asset(IMAGE)),
                Some(true),
            )
            .unwrap_err();
        assert_eq!(error.code, "backend_unavailable");
        let after = store.desktop_state().unwrap();
        assert_eq!(after.active_mode, before.active_mode);
        assert_eq!(
            after.profiles.tuling.current,
            before.profiles.tuling.current
        );
        assert!(!after.profiles.tuling.auto_play, "回滚会关闭自动播放");
        assert_eq!(
            probe
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .stopped,
            1
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn apply_outfit_replaces_daily_playlist_and_runs_media_host() {
        let (store, root, _) = base("controller-outfit");
        // 本套装扮的日常：只归属视频（图片不参与）。
        let mut state = store.desktop_state().unwrap();
        state.outfit_assignments = vec![OutfitAssignment {
            item: DesktopItem::asset(VIDEO),
            outfit_id: Some("shirt-v1".to_string()),
        }];
        store.save_desktop_state(&state).unwrap();
        let (mut playback, probe) = controller();
        playback
            .apply_outfit(
                &store,
                "shirt-v1",
                &ApplyTarget::Single {
                    display_id: "primary".to_string(),
                },
            )
            .unwrap();
        let after = store.desktop_state().unwrap();
        assert_eq!(after.active_mode, Some(DesktopMode::Tuling));
        assert_eq!(
            after.profiles.tuling.current,
            Some(DesktopItem::asset(VIDEO))
        );
        assert!(after.profiles.tuling.auto_play);
        let list = after
            .profiles
            .tuling
            .playlist(&after.profiles.tuling.selected_playlist_id)
            .unwrap();
        assert_eq!(list.items, vec![DesktopItem::asset(VIDEO)]);
        assert_eq!(list.timing, PlaylistTiming::Duration);
        {
            let probe = probe.lock().unwrap_or_else(|error| error.into_inner());
            assert_eq!(probe.applied.len(), 1);
            assert_eq!(probe.applied[0].0, DesktopMode::Tuling);
            assert_eq!(probe.applied[0].1, DesktopItem::asset(VIDEO));
            assert!(probe.applied[0].2, "outfit.apply 走 autoPlay=true");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn apply_outfit_without_dailies_keeps_playlist_and_reports_upstream_text() {
        let (store, root, _) = base("controller-outfit-empty");
        let before = store.desktop_state().unwrap();
        let (mut playback, probe) = controller();
        let error = playback
            .apply_outfit(
                &store,
                "shirt-v1",
                &ApplyTarget::Single {
                    display_id: "primary".to_string(),
                },
            )
            .unwrap_err();
        assert_eq!(error.code, "empty_outfit");
        assert_eq!(error.message, "这套装扮暂无日常壁纸，当前播放列表已保留");
        assert!(probe
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .applied
            .is_empty());
        let after = store.desktop_state().unwrap();
        assert_eq!(
            after.profiles.tuling.playlists,
            before.profiles.tuling.playlists
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn apply_outfit_rolls_back_when_media_host_fails() {
        let (store, root, _) = base("controller-outfit-fail");
        let mut state = store.desktop_state().unwrap();
        state.outfit_assignments = vec![OutfitAssignment {
            item: DesktopItem::asset(VIDEO),
            outfit_id: Some("shirt-v1".to_string()),
        }];
        store.save_desktop_state(&state).unwrap();
        let before = store.desktop_state().unwrap();
        let (mut playback, probe) = controller();
        probe
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .fail_apply = Some(StoreError::new(
            "backend_unavailable",
            "找不到 Lively 壁纸引擎，请先运行环境安装",
        ));
        let error = playback
            .apply_outfit(
                &store,
                "shirt-v1",
                &ApplyTarget::Single {
                    display_id: "primary".to_string(),
                },
            )
            .unwrap_err();
        assert_eq!(error.code, "backend_unavailable");
        let after = store.desktop_state().unwrap();
        assert_eq!(after.active_mode, before.active_mode);
        assert_eq!(
            after.profiles.tuling.playlists, before.profiles.tuling.playlists,
            "媒体失败必须回滚整套日常替换"
        );
        assert_eq!(
            probe
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .stopped,
            1
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn failed_restore_keeps_active_mode_and_reports_restore_failed() {
        let (store, root, _) = base("controller-restore-fail");
        let (mut playback, probe) = controller();
        probe
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .fail_stop = Some(StoreError::new("backend_unavailable", "壁纸引擎调用失败"));
        playback
            .play(
                &store,
                DesktopMode::Wallpaper,
                Some(DesktopItem::asset(VIDEO)),
                Some(true),
            )
            .unwrap();
        let error = playback.stop(&store).unwrap_err();
        assert_eq!(error.code, "backend_unavailable");
        assert_eq!(
            store.desktop_state().unwrap().active_mode,
            Some(DesktopMode::Wallpaper),
            "恢复失败时不覆盖最后成功配置"
        );
        assert_eq!(playback.phase(), Some(crate::logic::desktop::Phase::Failed));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn controller_tick_advances_playlist_and_disables_autoplay_on_failure() {
        let (store, root, _) = base("controller-tick");
        let (mut playback, probe) = controller();
        playback
            .play(
                &store,
                DesktopMode::Wallpaper,
                Some(DesktopItem::asset(VIDEO)),
                Some(true),
            )
            .unwrap();
        probe
            .lock()
            .unwrap()
            .tick_events
            .push_back(RuntimeEvent::Advance);
        playback.tick(&store).unwrap();
        assert_eq!(
            store.desktop_state().unwrap().profiles.wallpaper.current,
            Some(DesktopItem::asset(IMAGE))
        );
        probe
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .tick_events
            .push_back(RuntimeEvent::Completed {
                reason: "timeout".to_string(),
                errors: vec!["演出达到时间上限".to_string()],
            });
        playback.tick(&store).unwrap();
        assert!(
            !store.desktop_state().unwrap().profiles.wallpaper.auto_play,
            "失败结束必须关闭自动播放"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn event_start_spec_strips_editor_only_fields_and_maps_kinds() {
        let spec = json!({
            "durationMs": 3000,
            "actions": [
                {"id":"a1","atMs":0,"kind":"icons-fall","region":{"x":0,"y":0,"width":1,"height":1},"trackId":"t1"},
                {"id":"a2","atMs":500,"kind":"force-field","durationMs":200,"trackId":"t2"},
                {"id":"a3","atMs":800,"kind":"show-icons"},
                {"id":"a4","atMs":900,"kind":"window-open","target":"this-pc","bounds":{"x":0,"y":0,"width":100,"height":100},"durationMs":200,"easing":"linear","trackId":"t4"}
            ]
        });
        let compiled = event_start_spec(&spec, 3000).unwrap();
        let actions = compiled["actions"].as_array().unwrap();
        assert_eq!(actions[0]["kind"], "icons-fall");
        assert!(actions[0].get("region").is_none(), "编辑字段不发给原生");
        assert_eq!(
            actions[1]["kind"], "icons-fall",
            "force-field 落成 icons-fall"
        );
        assert_eq!(
            actions[2]["kind"], "hide-icons",
            "合成后 show-icons 落成 hide-icons"
        );
        assert_eq!(actions[3]["kind"], "window-open");
        assert!(actions[3].get("trackId").is_none());
        assert_eq!(compiled["lockDesktop"], true);
        assert_eq!(compiled["excludePid"], std::process::id());
        // 超出演出时长的动作被拒绝。
        let bad =
            json!({"durationMs": 500, "actions": [{"id":"a","atMs":500,"kind":"hide-icons"}]});
        assert_eq!(
            event_start_spec(&bad, 500).unwrap_err().code,
            "invalid_duration"
        );
    }

    #[test]
    fn playlist_sync_carries_items_index_and_hold() {
        let (store, root, state) = base("playlist");
        let mut harness = harness();
        apply_asset(&mut harness, &store, &state).unwrap();
        let plan = harness
            .wallpaper
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .plans[0]
            .clone();
        let playlist = plan.playlist.expect("素材计划带列表");
        assert_eq!(playlist.items.len(), 2);
        assert_eq!(playlist.index, 0);
        assert_eq!(plan.hold_ms, 1_000, "timing=duration 用素材时长");
        harness.clock.advance(1_000);
        assert_eq!(harness.runtime.tick(), vec![RuntimeEvent::Advance]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn phase_and_constants_match_architecture() {
        assert_eq!(MAX_EVENT_MS, 30_000);
        assert_eq!(GUARDIAN_MAX_MS, 34_000);
        assert_eq!(Phase::Idle.as_str(), "idle");
        assert_eq!(Phase::Preparing.as_str(), "preparing");
        assert_eq!(Phase::Running.as_str(), "running");
        assert_eq!(Phase::Restoring.as_str(), "restoring");
        assert_eq!(Phase::Failed.as_str(), "failed");
        // 30 s 演出 → 34 s 守护；更短演出按 duration+4 s 计算。
        let long = revision(MAX_EVENT_MS);
        assert_eq!(long.spec["durationMs"], 30_000);
    }
}
