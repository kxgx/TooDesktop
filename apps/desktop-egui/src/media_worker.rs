//! 壁纸/衣橱媒体操作的**单 worker 串行执行层**。
//!
//! 复审 P1：`main.rs` 原来在 UI 线程直接调用 `PlaybackController::play/stop/apply_outfit`
//! 与 `AssetService::import_files`。Lively 启动最多 12 s、清理最多 3 s、帧校验 700 ms，
//! 一次「设为桌面」可能冻结界面十余秒；每秒 tick 也会在 UI 线程等待 Lively。
//!
//! 本模块把 `DesktopMedia`（Store + `PlaybackController` + 媒体宿主）整体搬进一个
//! 命名 worker 线程：
//!
//! - UI 线程只 [`MediaWorker::enqueue`] 命令，并用 [`MediaWorker::try_recv`] 非阻塞读取
//!   [`MediaEvent`]；打开 Store / 启动 Lively / 复制导入文件 / ffprobe / tick 全在 worker；
//! - 命令串行执行，`Apply`/`Stop` 等同类意图在队列里合并（连续 Apply 只留最后一个），
//!   `Tick` 在 worker 忙或有积压时直接丢弃，不排队堆积；
//! - `Shutdown` 清空待执行队列，worker 内关闭媒体宿主；`Host::stop` 失败时仍清理
//!   Store 的 `activeMode`（复审 P2，见 `DesktopMedia::shutdown`）；
//! - 默认不 spawn：`MediaWorker::new` 只保存工厂，首次 `enqueue` 才启动线程；
//!   测试通过 [`MediaBackend`] 注入假后端，不打开 Store、不启动 Lively/原生命令。
//!
//! 线程边界：
//! ```text
//! UI 线程                           worker 线程
//! ───────                           ───────────
//! enqueue(cmd) ──mpsc──────────────> 串行执行 DesktopMedia
//! try_recv()   <──mpsc────────────── 事件（状态 + 成功/失败文案数据）
//! ```
//!
//! UI 侧状态机（`WallpaperLive` / `WardrobeLive`）仍只做纯数据更新，不在这里调用。

use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::desktop_media::DesktopMedia;
use crate::logic::assets::MediaItem;
use crate::logic::models::data_dir;
use crate::wallpaper_live::WallpaperPort;
use crate::wardrobe_live::WardrobePort;

/// 轮播调度间隔（与旧 `main.rs` 的每秒 tick 一致）。
pub const TICK_INTERVAL: Duration = Duration::from_secs(1);

/// 一次文件选择的目标（交互层只传路径；导入在 worker 执行）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportTarget {
    /// 我的壁纸：图片或视频。
    Wallpaper,
    /// 衣橱：视频，导入后绑定到该装扮。
    Wardrobe { outfit_id: String },
}

/// UI → worker 的命令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaCommand {
    /// 应用一张壁纸（`asset_id` 已由 UI 从已同步素材库解析）。
    ApplyWallpaper { asset_id: String },
    /// 停止并恢复系统桌面。
    StopWallpaper,
    /// `desktop.outfit.apply`。
    ApplyOutfit { outfit_id: String },
    /// 切换浏览选中的装扮（只持久化选择 + 刷新日常）。
    SelectOutfit { outfit_id: String },
    /// 导入文件；衣橱目标会在导入后绑定到装扮。
    Import {
        target: ImportTarget,
        files: Vec<String>,
    },
    /// 每秒轮播调度（忙时 worker 会丢弃）。
    Tick,
    /// 从 Store 重新读取壁纸库/当前壁纸。
    RefreshWallpaper,
    /// 从 Store 重新读取衣橱选择/当前装扮状态。
    RefreshWardrobe { fallback_outfit_id: String },
    /// 退出收尾（清空队列 + 关闭媒体宿主）。
    Shutdown,
}

/// worker 回传的壁纸状态（纯数据；UI 只做状态替换）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WallpaperState {
    /// 素材库（已过滤音频/内置样张）。
    pub library: Vec<MediaItem>,
    /// 当前壁纸。
    pub current: Option<MediaItem>,
    /// 是否还需要每秒调度。
    pub needs_tick: bool,
}

/// worker 回传的衣橱状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WardrobeState {
    /// Store 里持久化的浏览选中装扮（`None` = 沿用 UI 当前选择）。
    pub selected: Option<String>,
    /// 当前装扮的日常素材。
    pub dailies: Vec<MediaItem>,
    /// 当前桌面是否正在播放这套日常。
    pub applied: bool,
    /// 是否还需要每秒调度。
    pub needs_tick: bool,
}

/// 壁纸操作类型（用于生成屏上成功/失败文案）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallpaperOp {
    /// 设为桌面。
    Apply,
    /// 停止。
    Stop,
    /// 导入（`count` 为成功导入的文件数）。
    Import { count: usize },
}

/// 衣橱操作类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WardrobeOp {
    /// 切换装扮。
    Select,
    /// 设为桌面。
    Apply,
    /// 添加视频（`count` 为成功导入数）。
    Import { count: usize },
}

/// worker → UI 的事件（携带命令序号，UI 用来忽略被后续操作取代的旧结果）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaEvent {
    /// 壁纸状态/操作结果。
    Wallpaper {
        /// `enqueue` 返回的序号。
        seq: u64,
        /// `None` = 纯刷新；`Some` = 用户操作。
        op: Option<WallpaperOp>,
        /// 操作本身结果（刷新恒为 `Ok(())`）。
        result: Result<(), String>,
        /// 操作后重新读取的状态。
        state: Result<WallpaperState, String>,
    },
    /// 衣橱状态/操作结果。
    Wardrobe {
        /// `enqueue` 返回的序号。
        seq: u64,
        /// `None` = 纯刷新。
        op: Option<WardrobeOp>,
        /// 操作本身结果。
        result: Result<(), String>,
        /// 操作后重新读取的状态。
        state: Result<WardrobeState, String>,
    },
    /// 一次轮播调度结果（`needs_tick` 是调度后是否还需要继续）。
    Tick {
        /// `enqueue` 返回的序号。
        seq: u64,
        /// 后续是否继续每秒调度。
        needs_tick: bool,
        /// tick 失败文案（`next` 等）；UI 只记录，不自动重试。
        error: Option<String>,
    },
    /// 命令无法执行（后端打开失败等）；`seq` 对应被卡住的命令。
    Error { seq: u64, message: String },
    /// worker 已处理 `Shutdown`。
    Shutdown { seq: u64, error: Option<String> },
}

/// 一次 tick 的结果：`needs_tick` 无论成功失败都取自媒体宿主，失败时仍可停止调度。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TickOutcome {
    /// 是否还需要继续每秒调度。
    pub needs_tick: bool,
    /// tick 失败文案。
    pub error: Option<String>,
}

/// worker 独占的媒体后端接口。
///
/// 生产实现是 [`DesktopMediaBackend`]（`DesktopMedia` 的唯一使用点）；
/// 单测用假实现注入，**默认不打开 Store / 不 spawn Lively**。
pub trait MediaBackend: Send {
    /// 读取壁纸库、当前壁纸与 tick 需求。
    fn wallpaper_state(&mut self) -> Result<WallpaperState, String>;
    /// 读取衣橱选中项与当前装扮状态；`fallback_outfit_id` 在 Store 无选择时使用。
    fn wardrobe_state(&mut self, fallback_outfit_id: &str) -> Result<WardrobeState, String>;
    /// 应用壁纸。
    fn apply_wallpaper(&mut self, asset_id: &str) -> Result<(), String>;
    /// 停止壁纸。
    fn stop_wallpaper(&mut self) -> Result<(), String>;
    /// 选中装扮。
    fn select_outfit(&mut self, outfit_id: &str) -> Result<(), String>;
    /// 应用装扮日常。
    fn apply_outfit(&mut self, outfit_id: &str) -> Result<(), String>;
    /// 导入文件，返回成功导入数。
    fn import(&mut self, target: &ImportTarget, files: &[String]) -> Result<usize, String>;
    /// 轮播调度。
    fn tick(&mut self) -> TickOutcome;
    /// 退出收尾：停止媒体宿主；失败也必须清理 Store 的 activeMode（P2）。
    fn shutdown(&mut self) -> Result<(), String>;
}

/// 生产后端：`DesktopMedia` 只允许从 worker 线程持有和调用。
struct DesktopMediaBackend(DesktopMedia);

impl MediaBackend for DesktopMediaBackend {
    fn wallpaper_state(&mut self) -> Result<WallpaperState, String> {
        let library = WallpaperPort::library(&mut self.0)?;
        let current = WallpaperPort::current(&mut self.0)?;
        Ok(WallpaperState {
            library,
            current,
            needs_tick: self.0.needs_tick(),
        })
    }

    fn wardrobe_state(&mut self, fallback_outfit_id: &str) -> Result<WardrobeState, String> {
        let selected = WardrobePort::selected_outfit(&mut self.0)?;
        let outfit_id = selected
            .clone()
            .unwrap_or_else(|| fallback_outfit_id.to_string());
        let status = WardrobePort::status(&mut self.0, &outfit_id)?;
        Ok(WardrobeState {
            selected,
            dailies: status.dailies,
            applied: status.applied,
            needs_tick: self.0.needs_tick(),
        })
    }

    fn apply_wallpaper(&mut self, asset_id: &str) -> Result<(), String> {
        WallpaperPort::apply(&mut self.0, asset_id)
    }

    fn stop_wallpaper(&mut self) -> Result<(), String> {
        WallpaperPort::stop(&mut self.0)
    }

    fn select_outfit(&mut self, outfit_id: &str) -> Result<(), String> {
        WardrobePort::select_outfit(&mut self.0, outfit_id)
    }

    fn apply_outfit(&mut self, outfit_id: &str) -> Result<(), String> {
        WardrobePort::apply_outfit(&mut self.0, outfit_id)
    }

    fn import(&mut self, target: &ImportTarget, files: &[String]) -> Result<usize, String> {
        match target {
            ImportTarget::Wallpaper => {
                WallpaperPort::import(&mut self.0, files).map(|items| items.len())
            }
            ImportTarget::Wardrobe { outfit_id } => {
                WardrobePort::import_and_bind(&mut self.0, outfit_id, files)
                    .map(|items| items.len())
            }
        }
    }

    fn tick(&mut self) -> TickOutcome {
        let error = self.0.tick().err().map(|error| error.message);
        TickOutcome {
            needs_tick: self.0.needs_tick(),
            error,
        }
    }

    fn shutdown(&mut self) -> Result<(), String> {
        self.0.shutdown().map_err(|error| error.message)
    }
}

/// 单 worker 句柄：UI 线程只持有它。
pub struct MediaWorker {
    sender: Option<Sender<WorkerMessage>>,
    events: Option<Receiver<MediaEvent>>,
    handle: Option<JoinHandle<()>>,
    factory: Option<BackendFactory>,
    wake: Option<Wake>,
    next_seq: u64,
    shutdown_sent: bool,
}

type BackendFactory = Box<dyn FnOnce() -> Result<Box<dyn MediaBackend>, String> + Send>;
type Wake = Box<dyn Fn() + Send + Sync>;

impl MediaWorker {
    /// 生产构造：首次 `enqueue` 时在 worker 线程打开 `DesktopMedia`。
    ///
    /// `wake` 在 worker 产生事件时调用（主窗口传 `egui::Context::request_repaint` 的克隆），
    /// 保证窗口隐藏/最小化时也能被事件唤醒。
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::with_factory(
            Box::new(|| {
                DesktopMedia::open(data_dir())
                    .map(|media| Box::new(DesktopMediaBackend(media)) as Box<dyn MediaBackend>)
                    .map_err(|error| error.message)
            }),
            Box::new(wake),
        )
    }

    fn with_factory(factory: BackendFactory, wake: Wake) -> Self {
        Self {
            sender: None,
            events: None,
            handle: None,
            factory: Some(factory),
            wake: Some(wake),
            next_seq: 1,
            shutdown_sent: false,
        }
    }

    /// 入队一条命令，返回给事件用的序号。
    ///
    /// 首次调用启动 worker 线程（只 spawn 线程；`DesktopMedia::open` 在 worker 里执行）。
    /// 本调用只做一次 mpsc send，不打开 Store、不启动 Lively、不做文件 I/O。
    pub fn enqueue(&mut self, command: MediaCommand) -> Result<u64, String> {
        self.ensure_started()?;
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        let sent = {
            let sender = self
                .sender
                .as_ref()
                .ok_or_else(|| "媒体 worker 未启动".to_string())?;
            sender.send(WorkerMessage { seq, command })
        };
        match sent {
            Ok(()) => Ok(seq),
            Err(_) => {
                self.sender = None;
                Err("媒体 worker 已退出".to_string())
            }
        }
    }

    /// 非阻塞读取一条事件（UI 每帧调用）。
    pub fn try_recv(&mut self) -> Option<MediaEvent> {
        let result = self.events.as_ref().map(|events| events.try_recv());
        match result {
            Some(Ok(event)) => Some(event),
            Some(Err(TryRecvError::Empty)) | None => None,
            Some(Err(TryRecvError::Disconnected)) => {
                self.events = None;
                None
            }
        }
    }

    /// 是否已经启动过 worker 线程（诊断/测试）。
    pub fn started(&self) -> bool {
        self.sender.is_some()
    }

    /// 退出收尾：发 `Shutdown` 并在 `timeout` 内等待 worker 退出。
    ///
    /// 返回 `false` 表示 worker 仍在执行一个无法中断的同步媒体调用（例如 Lively 启动
    /// 12 s 超时）；`on_exit` 会记录后继续退出，不阻塞 UI 超过有界时间。
    pub fn shutdown_bounded(&mut self, timeout: Duration) -> bool {
        if !self.shutdown_sent {
            self.shutdown_sent = true;
            if let Some(sender) = self.sender.as_ref() {
                let seq = self.next_seq;
                self.next_seq = self.next_seq.saturating_add(1);
                let _ = sender.send(WorkerMessage {
                    seq,
                    command: MediaCommand::Shutdown,
                });
            }
        }
        self.wait_finished(timeout)
    }

    fn ensure_started(&mut self) -> Result<(), String> {
        if self.sender.is_some() {
            return Ok(());
        }
        if self.shutdown_sent {
            return Err("媒体 worker 已关闭".to_string());
        }
        let Some(factory) = self.factory.take() else {
            return Err("媒体 worker 已启动".to_string());
        };
        let Some(wake) = self.wake.take() else {
            return Err("媒体 worker 已启动".to_string());
        };
        let (command_tx, command_rx) = mpsc::channel::<WorkerMessage>();
        let (event_tx, event_rx) = mpsc::channel::<MediaEvent>();
        let handle = thread::Builder::new()
            .name("too-media-worker".to_string())
            .spawn(move || worker_main(command_rx, event_tx, factory, wake))
            .map_err(|error| format!("媒体 worker 启动失败：{error}"))?;
        self.sender = Some(command_tx);
        self.events = Some(event_rx);
        self.handle = Some(handle);
        Ok(())
    }

    fn wait_finished(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            let finished = self.handle.as_ref().is_some_and(JoinHandle::is_finished);
            if finished {
                if let Some(handle) = self.handle.take() {
                    let _ = handle.join();
                }
                return true;
            }
            if Instant::now() >= deadline {
                return self.handle.is_none();
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

/// 每秒 tick 闸门：到点只放行一次；失败结果不会导致立即重试。
#[derive(Debug, Clone)]
pub struct TickGate {
    interval: Duration,
    last: Option<Instant>,
}

impl TickGate {
    /// 新建；首次 `poll` 立即到点。
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            last: None,
        }
    }

    /// 到点返回 `None` 并记录本次时刻；未到点返回距下次的等待时长。
    pub fn poll(&mut self, now: Instant) -> Option<Duration> {
        if let Some(last) = self.last {
            let elapsed = now.saturating_duration_since(last);
            if elapsed < self.interval {
                return Some(self.interval - elapsed);
            }
        }
        self.last = Some(now);
        None
    }

    /// 重置闸门（媒体从空闲变为运行时，允许重新开始调度）。
    pub fn reset(&mut self) {
        self.last = None;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkerMessage {
    seq: u64,
    command: MediaCommand,
}

/// 待执行命令队列：合并同类意图，避免用户连点/长操作期间堆积。
#[derive(Debug, Default)]
struct CommandQueue {
    pending: VecDeque<WorkerMessage>,
    shutdown: Option<u64>,
}

impl CommandQueue {
    /// 入队；返回是否接受。`busy` 表示上一条命令刚执行完/正在执行，用于丢弃 Tick。
    fn push(&mut self, message: WorkerMessage, busy: bool) -> bool {
        if self.shutdown.is_some() {
            return false;
        }
        match &message.command {
            MediaCommand::Shutdown => {
                self.pending.clear();
                self.shutdown = Some(message.seq);
                true
            }
            MediaCommand::Tick => {
                if busy || !self.pending.is_empty() {
                    return false;
                }
                self.pending.push_back(message);
                true
            }
            MediaCommand::ApplyWallpaper { .. } | MediaCommand::StopWallpaper => {
                self.remove_wallpaper_intents();
                self.pending.push_back(message);
                true
            }
            MediaCommand::ApplyOutfit { .. } => {
                self.pending.retain(|pending| {
                    !matches!(&pending.command, MediaCommand::ApplyOutfit { .. })
                });
                self.pending.push_back(message);
                true
            }
            MediaCommand::SelectOutfit { .. } => {
                self.pending.retain(|pending| {
                    !matches!(&pending.command, MediaCommand::SelectOutfit { .. })
                });
                self.pending.push_back(message);
                true
            }
            MediaCommand::RefreshWallpaper => {
                self.pending
                    .retain(|pending| !matches!(&pending.command, MediaCommand::RefreshWallpaper));
                self.pending.push_back(message);
                true
            }
            MediaCommand::RefreshWardrobe { .. } => {
                self.pending.retain(|pending| {
                    !matches!(&pending.command, MediaCommand::RefreshWardrobe { .. })
                });
                self.pending.push_back(message);
                true
            }
            MediaCommand::Import { .. } => {
                if self
                    .pending
                    .iter()
                    .any(|pending| pending.command == message.command)
                {
                    return false;
                }
                self.pending.push_back(message);
                true
            }
        }
    }

    fn remove_wallpaper_intents(&mut self) {
        self.pending.retain(|pending| {
            !matches!(
                &pending.command,
                MediaCommand::ApplyWallpaper { .. } | MediaCommand::StopWallpaper
            )
        });
    }

    fn pop(&mut self) -> Option<WorkerMessage> {
        self.pending.pop_front()
    }

    fn take_shutdown(&mut self) -> Option<u64> {
        self.shutdown.take()
    }
}

fn worker_main(
    command_rx: Receiver<WorkerMessage>,
    event_tx: Sender<MediaEvent>,
    factory: BackendFactory,
    wake: Wake,
) {
    let mut backend: Option<Box<dyn MediaBackend>> = None;
    let mut factory = Some(factory);
    let mut open_failure: Option<String> = None;
    let mut queue = CommandQueue::default();
    // true 表示上一条命令刚执行完（或打开后端耗时），此时到达的 Tick 一律丢弃。
    let mut busy = false;

    loop {
        let mut disconnected = false;
        while !disconnected {
            match command_rx.try_recv() {
                Ok(message) => {
                    queue.push(message, busy);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => disconnected = true,
            }
        }

        if let Some(seq) = queue.take_shutdown() {
            let error = match backend.as_mut() {
                Some(backend) => backend.shutdown().err(),
                None => None,
            };
            if let Some(error) = &error {
                eprintln!("[desktop-media] 退出关闭媒体宿主失败（activeMode 已清理）: {error}");
            }
            send_event(&event_tx, &wake, MediaEvent::Shutdown { seq, error });
            return;
        }
        if disconnected {
            if let Some(backend) = backend.as_mut() {
                let _ = backend.shutdown();
            }
            return;
        }

        busy = false;

        let Some(message) = queue.pop() else {
            match command_rx.recv() {
                Ok(message) => {
                    queue.push(message, false);
                    continue;
                }
                Err(_) => {
                    if let Some(backend) = backend.as_mut() {
                        let _ = backend.shutdown();
                    }
                    return;
                }
            }
        };

        busy = true;
        let seq = message.seq;
        if backend.is_none() {
            let message = match factory.take() {
                Some(open) => match open() {
                    Ok(media) => {
                        eprintln!(
                            "[desktop-media] worker 已打开桌面媒体后端（Store + Lively + NativeClientFactory）"
                        );
                        backend = Some(media);
                        None
                    }
                    Err(error) => Some(format!("媒体后端不可用：{error}")),
                },
                None => Some(
                    open_failure
                        .clone()
                        .unwrap_or_else(|| "媒体后端不可用".to_string()),
                ),
            };
            if let Some(message) = message {
                open_failure = Some(message.clone());
                send_event(&event_tx, &wake, MediaEvent::Error { seq, message });
                continue;
            }
        }

        if let Some(backend) = backend.as_mut() {
            execute(backend.as_mut(), message, &event_tx, &wake);
        }
    }
}

fn execute(
    backend: &mut dyn MediaBackend,
    message: WorkerMessage,
    event_tx: &Sender<MediaEvent>,
    wake: &Wake,
) {
    let seq = message.seq;
    match message.command {
        MediaCommand::ApplyWallpaper { asset_id } => {
            let result = backend.apply_wallpaper(&asset_id);
            let state = backend.wallpaper_state();
            send_event(
                event_tx,
                wake,
                MediaEvent::Wallpaper {
                    seq,
                    op: Some(WallpaperOp::Apply),
                    result,
                    state,
                },
            );
        }
        MediaCommand::StopWallpaper => {
            let result = backend.stop_wallpaper();
            let state = backend.wallpaper_state();
            send_event(
                event_tx,
                wake,
                MediaEvent::Wallpaper {
                    seq,
                    op: Some(WallpaperOp::Stop),
                    result,
                    state,
                },
            );
        }
        MediaCommand::ApplyOutfit { outfit_id } => {
            let result = backend.apply_outfit(&outfit_id);
            let state = backend.wardrobe_state(&outfit_id);
            send_event(
                event_tx,
                wake,
                MediaEvent::Wardrobe {
                    seq,
                    op: Some(WardrobeOp::Apply),
                    result,
                    state,
                },
            );
        }
        MediaCommand::SelectOutfit { outfit_id } => {
            let result = backend.select_outfit(&outfit_id);
            let state = backend.wardrobe_state(&outfit_id);
            send_event(
                event_tx,
                wake,
                MediaEvent::Wardrobe {
                    seq,
                    op: Some(WardrobeOp::Select),
                    result,
                    state,
                },
            );
        }
        MediaCommand::Import { target, files } => {
            let (result, count) = match backend.import(&target, &files) {
                Ok(count) => (Ok(()), count),
                Err(error) => (Err(error), 0),
            };
            match target {
                ImportTarget::Wallpaper => {
                    let state = backend.wallpaper_state();
                    send_event(
                        event_tx,
                        wake,
                        MediaEvent::Wallpaper {
                            seq,
                            op: Some(WallpaperOp::Import { count }),
                            result,
                            state,
                        },
                    );
                }
                ImportTarget::Wardrobe { outfit_id } => {
                    let state = backend.wardrobe_state(&outfit_id);
                    send_event(
                        event_tx,
                        wake,
                        MediaEvent::Wardrobe {
                            seq,
                            op: Some(WardrobeOp::Import { count }),
                            result,
                            state,
                        },
                    );
                }
            }
        }
        MediaCommand::RefreshWallpaper => {
            let state = backend.wallpaper_state();
            send_event(
                event_tx,
                wake,
                MediaEvent::Wallpaper {
                    seq,
                    op: None,
                    result: Ok(()),
                    state,
                },
            );
        }
        MediaCommand::RefreshWardrobe { fallback_outfit_id } => {
            let state = backend.wardrobe_state(&fallback_outfit_id);
            send_event(
                event_tx,
                wake,
                MediaEvent::Wardrobe {
                    seq,
                    op: None,
                    result: Ok(()),
                    state,
                },
            );
        }
        MediaCommand::Tick => {
            let outcome = backend.tick();
            send_event(
                event_tx,
                wake,
                MediaEvent::Tick {
                    seq,
                    needs_tick: outcome.needs_tick,
                    error: outcome.error,
                },
            );
        }
        MediaCommand::Shutdown => {}
    }
}

fn send_event(event_tx: &Sender<MediaEvent>, wake: &Wake, event: MediaEvent) {
    if event_tx.send(event).is_ok() {
        (wake)();
    }
}
// ---------------------------------------------------------------------------
// 测试（默认不 spawn Lively / 原生运行器；worker 线程 + 假后端）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[derive(Default)]
    struct FakeState {
        calls: Vec<String>,
        in_flight: usize,
        max_in_flight: usize,
        apply_started: bool,
        import_started: bool,
        apply_delay: Duration,
        import_delay: Duration,
        fail_apply: Option<String>,
        fail_stop: Option<String>,
        fail_import: Option<String>,
        wallpaper: Option<MediaItem>,
        library: Vec<MediaItem>,
        dailies: Vec<MediaItem>,
        applied: bool,
        needs_tick: bool,
        tick_calls: usize,
        tick_error: Option<String>,
        stop_calls: usize,
        select_calls: Vec<String>,
        apply_outfit_calls: Vec<String>,
        import_calls: Vec<(ImportTarget, Vec<String>)>,
        shutdown_calls: usize,
    }

    struct FakeBackend {
        state: Arc<Mutex<FakeState>>,
    }

    impl FakeBackend {
        fn state(&self) -> std::sync::MutexGuard<'_, FakeState> {
            self.state.lock().unwrap_or_else(|error| error.into_inner())
        }

        fn enter(&self, call: String) {
            let mut state = self.state();
            state.calls.push(call);
            state.in_flight += 1;
            state.max_in_flight = state.max_in_flight.max(state.in_flight);
        }

        fn leave(&self) {
            let mut state = self.state();
            state.in_flight = state.in_flight.saturating_sub(1);
        }
    }

    impl MediaBackend for FakeBackend {
        fn wallpaper_state(&mut self) -> Result<WallpaperState, String> {
            let state = self.state();
            Ok(WallpaperState {
                library: state.library.clone(),
                current: state.wallpaper.clone(),
                needs_tick: state.needs_tick,
            })
        }

        fn wardrobe_state(&mut self, _fallback_outfit_id: &str) -> Result<WardrobeState, String> {
            let state = self.state();
            Ok(WardrobeState {
                selected: None,
                dailies: state.dailies.clone(),
                applied: state.applied,
                needs_tick: state.needs_tick,
            })
        }

        fn apply_wallpaper(&mut self, asset_id: &str) -> Result<(), String> {
            self.enter(format!("apply:{asset_id}"));
            let (delay, failure) = {
                let mut state = self.state();
                state.apply_started = true;
                (state.apply_delay, state.fail_apply.clone())
            };
            if !delay.is_zero() {
                thread::sleep(delay);
            }
            self.leave();
            if let Some(error) = failure {
                return Err(error);
            }
            let mut state = self.state();
            state.wallpaper = state
                .library
                .iter()
                .find(|item| item.id == asset_id)
                .cloned();
            Ok(())
        }

        fn stop_wallpaper(&mut self) -> Result<(), String> {
            self.enter("stop".to_string());
            let failure = {
                let mut state = self.state();
                state.stop_calls += 1;
                state.fail_stop.clone()
            };
            self.leave();
            if let Some(error) = failure {
                return Err(error);
            }
            self.state().wallpaper = None;
            Ok(())
        }

        fn select_outfit(&mut self, outfit_id: &str) -> Result<(), String> {
            self.enter(format!("select:{outfit_id}"));
            self.state().select_calls.push(outfit_id.to_string());
            self.leave();
            Ok(())
        }

        fn apply_outfit(&mut self, outfit_id: &str) -> Result<(), String> {
            self.enter(format!("outfit:{outfit_id}"));
            {
                let mut state = self.state();
                state.apply_outfit_calls.push(outfit_id.to_string());
                state.applied = true;
            }
            self.leave();
            Ok(())
        }

        fn import(&mut self, target: &ImportTarget, files: &[String]) -> Result<usize, String> {
            self.enter(format!("import:{}", files.join(",")));
            let (delay, failure) = {
                let mut state = self.state();
                state.import_started = true;
                state.import_calls.push((target.clone(), files.to_vec()));
                (state.import_delay, state.fail_import.clone())
            };
            if !delay.is_zero() {
                thread::sleep(delay);
            }
            self.leave();
            if let Some(error) = failure {
                return Err(error);
            }
            Ok(files.len())
        }

        fn tick(&mut self) -> TickOutcome {
            let mut state = self.state();
            state.tick_calls += 1;
            TickOutcome {
                needs_tick: state.needs_tick,
                error: state.tick_error.clone(),
            }
        }

        fn shutdown(&mut self) -> Result<(), String> {
            self.state().shutdown_calls += 1;
            Ok(())
        }
    }

    fn item(id: &str, name: &str) -> MediaItem {
        MediaItem {
            id: id.to_string(),
            name: name.to_string(),
            kind: crate::logic::assets::MediaKind::Image,
            width: 1920,
            height: 1080,
        }
    }

    fn fake_worker(configure: impl FnOnce(&mut FakeState)) -> (MediaWorker, Arc<Mutex<FakeState>>) {
        let state = Arc::new(Mutex::new(FakeState::default()));
        configure(&mut state.lock().unwrap_or_else(|error| error.into_inner()));
        let backend_state = state.clone();
        let worker = MediaWorker::with_factory(
            Box::new(move || {
                Ok(Box::new(FakeBackend {
                    state: backend_state,
                }) as Box<dyn MediaBackend>)
            }),
            Box::new(|| {}),
        );
        (worker, state)
    }

    fn wait_event(worker: &mut MediaWorker, timeout: Duration) -> MediaEvent {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(event) = worker.try_recv() {
                return event;
            }
            assert!(Instant::now() < deadline, "等待 worker 事件超时");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_until(mut condition: impl FnMut() -> bool, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        while !condition() {
            assert!(Instant::now() < deadline, "等待 worker 状态超时");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn worker_enqueue_returns_before_slow_media_call_finishes() {
        let (mut worker, probe) = fake_worker(|state| {
            state.apply_delay = Duration::from_millis(300);
            state.needs_tick = true;
            state.library = vec![item("asset-a", "a.png")];
        });
        let started = Instant::now();
        let seq = worker
            .enqueue(MediaCommand::ApplyWallpaper {
                asset_id: "asset-a".to_string(),
            })
            .expect("入队壁纸应用");
        let enqueue_elapsed = started.elapsed();
        assert!(
            enqueue_elapsed < Duration::from_millis(100),
            "UI 入队不应等待媒体调用，实测 {enqueue_elapsed:?}"
        );
        let event = wait_event(&mut worker, Duration::from_secs(3));
        let total_elapsed = started.elapsed();
        assert!(
            total_elapsed >= Duration::from_millis(250),
            "慢媒体调用应在 worker 线程耗时，实测 {total_elapsed:?}"
        );
        eprintln!("worker 路径：UI enqueue {enqueue_elapsed:?}，结果回传 {total_elapsed:?}");
        match event {
            MediaEvent::Wallpaper {
                seq: event_seq,
                op: Some(WallpaperOp::Apply),
                result,
                state,
            } => {
                assert_eq!(event_seq, seq);
                assert!(result.is_ok(), "result = {result:?}");
                let state = state.expect("壁纸状态");
                assert_eq!(
                    state.current.as_ref().map(|item| item.id.as_str()),
                    Some("asset-a")
                );
            }
            other => panic!("意外事件: {other:?}"),
        }
        let calls = probe.lock().unwrap().calls.clone();
        assert_eq!(calls, vec!["apply:asset-a"]);
        assert!(worker.shutdown_bounded(Duration::from_secs(1)));
    }

    /// 旧路径复现：`WallpaperLive::apply` 直接调用慢端口会阻塞调用线程；
    /// 同一耗时放到 worker 后，UI 只承担入队开销。
    struct SlowWallpaperPort {
        items: Vec<MediaItem>,
        current: Option<MediaItem>,
        apply_delay: Duration,
    }

    impl crate::wallpaper_live::WallpaperPort for SlowWallpaperPort {
        fn library(&mut self) -> Result<Vec<MediaItem>, String> {
            Ok(self.items.clone())
        }

        fn current(&mut self) -> Result<Option<MediaItem>, String> {
            Ok(self.current.clone())
        }

        fn apply(&mut self, asset_id: &str) -> Result<(), String> {
            thread::sleep(self.apply_delay);
            self.current = self.items.iter().find(|item| item.id == asset_id).cloned();
            Ok(())
        }

        fn stop(&mut self) -> Result<(), String> {
            self.current = None;
            Ok(())
        }

        fn import(&mut self, _paths: &[String]) -> Result<Vec<MediaItem>, String> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn old_synchronous_ui_path_blocks_while_worker_enqueue_does_not() {
        let mut port = SlowWallpaperPort {
            items: vec![item("asset-a", "a.png")],
            current: None,
            apply_delay: Duration::from_millis(300),
        };
        let mut live = crate::wallpaper_live::WallpaperLive::new();
        live.sync(&mut port);
        let started = Instant::now();
        live.apply(0, &mut port);
        let sync_elapsed = started.elapsed();
        assert!(
            sync_elapsed >= Duration::from_millis(250),
            "旧同步路径会阻塞调用线程，实测 {sync_elapsed:?}"
        );

        let (mut worker, _probe) = fake_worker(|state| {
            state.apply_delay = Duration::from_millis(300);
            state.library = vec![item("asset-a", "a.png")];
        });
        let started = Instant::now();
        worker
            .enqueue(MediaCommand::ApplyWallpaper {
                asset_id: "asset-a".to_string(),
            })
            .expect("入队");
        let enqueue_elapsed = started.elapsed();
        assert!(
            enqueue_elapsed < Duration::from_millis(100),
            "worker 路径入队不应阻塞，实测 {enqueue_elapsed:?}"
        );
        let _ = wait_event(&mut worker, Duration::from_secs(3));
        eprintln!(
            "A/B：旧同步 UI 路径阻塞 {sync_elapsed:?}；新 worker 路径 UI enqueue {enqueue_elapsed:?}"
        );
        assert!(worker.shutdown_bounded(Duration::from_secs(1)));
    }

    #[test]
    fn worker_serializes_queued_commands() {
        let (mut worker, probe) = fake_worker(|state| {
            state.import_delay = Duration::from_millis(40);
        });
        for (index, name) in ["a.png", "b.png"].iter().enumerate() {
            worker
                .enqueue(MediaCommand::Import {
                    target: ImportTarget::Wallpaper,
                    files: vec![(*name).to_string()],
                })
                .unwrap_or_else(|error| panic!("入队 {index}: {error}"));
        }
        let first = wait_event(&mut worker, Duration::from_secs(2));
        let second = wait_event(&mut worker, Duration::from_secs(2));
        for event in [first, second] {
            match event {
                MediaEvent::Wallpaper {
                    op: Some(WallpaperOp::Import { count }),
                    result,
                    ..
                } => {
                    assert_eq!(count, 1);
                    assert!(result.is_ok());
                }
                other => panic!("意外事件: {other:?}"),
            }
        }
        let state = probe.lock().unwrap();
        assert_eq!(state.max_in_flight, 1, "命令必须串行执行");
        assert_eq!(
            state.calls,
            vec!["import:a.png".to_string(), "import:b.png".to_string()]
        );
        drop(state);
        assert!(worker.shutdown_bounded(Duration::from_secs(1)));
    }

    #[test]
    fn worker_skips_tick_while_busy_then_accepts_after_idle() {
        let (mut worker, probe) = fake_worker(|state| {
            state.apply_delay = Duration::from_millis(200);
            state.needs_tick = true;
            state.library = vec![item("asset-a", "a.png")];
        });
        worker
            .enqueue(MediaCommand::ApplyWallpaper {
                asset_id: "asset-a".to_string(),
            })
            .expect("入队壁纸应用");
        wait_until(
            || {
                probe
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .apply_started
            },
            Duration::from_secs(2),
        );
        worker.enqueue(MediaCommand::Tick).expect("入队 tick");
        let event = wait_event(&mut worker, Duration::from_secs(2));
        assert!(matches!(
            event,
            MediaEvent::Wallpaper {
                op: Some(WallpaperOp::Apply),
                ..
            }
        ));
        thread::sleep(Duration::from_millis(100));
        assert_eq!(
            probe.lock().unwrap().tick_calls,
            0,
            "忙时到达的 Tick 必须丢弃"
        );

        worker.enqueue(MediaCommand::Tick).expect("空闲 tick");
        let event = wait_event(&mut worker, Duration::from_secs(2));
        match event {
            MediaEvent::Tick {
                needs_tick, error, ..
            } => {
                assert!(needs_tick);
                assert!(error.is_none());
            }
            other => panic!("意外事件: {other:?}"),
        }
        assert_eq!(probe.lock().unwrap().tick_calls, 1);
        assert!(worker.shutdown_bounded(Duration::from_secs(1)));
    }

    #[test]
    fn worker_tick_error_is_not_retried_automatically() {
        let (mut worker, probe) = fake_worker(|state| {
            state.needs_tick = true;
            state.tick_error = Some("下一项应用失败".to_string());
        });
        worker.enqueue(MediaCommand::Tick).expect("入队 tick");
        let event = wait_event(&mut worker, Duration::from_secs(2));
        match event {
            MediaEvent::Tick {
                needs_tick, error, ..
            } => {
                assert!(needs_tick, "失败后是否继续调度由 UI 决定");
                assert_eq!(error.as_deref(), Some("下一项应用失败"));
            }
            other => panic!("意外事件: {other:?}"),
        }
        thread::sleep(Duration::from_millis(100));
        assert_eq!(
            probe.lock().unwrap().tick_calls,
            1,
            "一次 Tick 失败不得在 worker 内自动重试"
        );
        assert!(worker.shutdown_bounded(Duration::from_secs(1)));
    }

    #[test]
    fn worker_shutdown_joins_and_closes_backend() {
        let (mut worker, probe) = fake_worker(|state| {
            state.needs_tick = true;
        });
        worker
            .enqueue(MediaCommand::RefreshWallpaper)
            .expect("入队刷新");
        assert!(matches!(
            wait_event(&mut worker, Duration::from_secs(2)),
            MediaEvent::Wallpaper { op: None, .. }
        ));
        assert!(worker.shutdown_bounded(Duration::from_secs(1)));
        assert_eq!(probe.lock().unwrap().shutdown_calls, 1);
        assert!(
            worker.enqueue(MediaCommand::RefreshWallpaper).is_err(),
            "Shutdown 后不再接受命令"
        );
    }

    #[test]
    fn worker_shutdown_is_bounded_while_slow_call_runs() {
        let (mut worker, probe) = fake_worker(|state| {
            state.import_delay = Duration::from_millis(300);
        });
        worker
            .enqueue(MediaCommand::Import {
                target: ImportTarget::Wallpaper,
                files: vec!["a.png".to_string()],
            })
            .expect("入队导入");
        wait_until(
            || {
                probe
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .import_started
            },
            Duration::from_secs(2),
        );
        let started = Instant::now();
        assert!(
            !worker.shutdown_bounded(Duration::from_millis(50)),
            "慢调用期间 50ms join 必须超时"
        );
        assert!(
            started.elapsed() < Duration::from_millis(250),
            "shutdown 必须有界返回，实测 {:?}",
            started.elapsed()
        );
        let event = wait_event(&mut worker, Duration::from_secs(2));
        assert!(matches!(
            event,
            MediaEvent::Wallpaper {
                op: Some(WallpaperOp::Import { .. }),
                ..
            }
        ));
        assert!(
            worker.shutdown_bounded(Duration::from_secs(1)),
            "慢调用结束后 Shutdown 应完成"
        );
        assert_eq!(probe.lock().unwrap().shutdown_calls, 1);
    }

    fn message(seq: u64, command: MediaCommand) -> WorkerMessage {
        WorkerMessage { seq, command }
    }

    fn apply(seq: u64, id: &str) -> WorkerMessage {
        message(
            seq,
            MediaCommand::ApplyWallpaper {
                asset_id: id.to_string(),
            },
        )
    }

    #[test]
    fn queue_coalesces_consecutive_wallpaper_apply_last_wins() {
        let mut queue = CommandQueue::default();
        assert!(queue.push(apply(1, "a"), false));
        assert!(queue.push(apply(2, "b"), false));
        let command = queue.pop().expect("保留最后一条 Apply");
        assert_eq!(command.seq, 2);
        assert_eq!(
            command.command,
            MediaCommand::ApplyWallpaper {
                asset_id: "b".to_string()
            }
        );
        assert!(queue.pop().is_none());
    }

    #[test]
    fn queue_stop_cancels_pending_apply_and_later_apply_cancels_stop() {
        let mut queue = CommandQueue::default();
        queue.push(apply(1, "a"), false);
        queue.push(message(2, MediaCommand::StopWallpaper), false);
        assert_eq!(
            queue.pop().map(|message| message.command),
            Some(MediaCommand::StopWallpaper)
        );

        queue.push(apply(3, "b"), false);
        queue.push(message(4, MediaCommand::StopWallpaper), false);
        queue.push(apply(5, "c"), false);
        assert_eq!(
            queue.pop().map(|message| message.seq),
            Some(5),
            "最后一次用户意图（Apply c）胜出"
        );
        assert!(queue.pop().is_none());
    }

    #[test]
    fn queue_skips_tick_when_busy_or_when_other_work_pending() {
        let mut queue = CommandQueue::default();
        assert!(!queue.push(message(1, MediaCommand::Tick), true));
        assert!(queue.pop().is_none());

        queue.push(message(2, MediaCommand::RefreshWallpaper), false);
        assert!(!queue.push(message(3, MediaCommand::Tick), false));
        assert_eq!(
            queue.pop().map(|message| message.command),
            Some(MediaCommand::RefreshWallpaper)
        );

        assert!(queue.push(message(4, MediaCommand::Tick), false));
        assert_eq!(
            queue.pop().map(|message| message.command),
            Some(MediaCommand::Tick)
        );
    }

    #[test]
    fn queue_dedupes_identical_imports_but_keeps_distinct_ones() {
        let mut queue = CommandQueue::default();
        let first = message(
            1,
            MediaCommand::Import {
                target: ImportTarget::Wallpaper,
                files: vec!["a.png".to_string()],
            },
        );
        let mut same = first.clone();
        same.seq = 2;
        assert!(queue.push(first, false));
        assert!(!queue.push(same, false));
        assert!(queue.push(
            message(
                3,
                MediaCommand::Import {
                    target: ImportTarget::Wallpaper,
                    files: vec!["b.png".to_string()],
                },
            ),
            false
        ));
        assert_eq!(queue.pop().map(|message| message.seq), Some(1));
        assert_eq!(queue.pop().map(|message| message.seq), Some(3));
    }

    #[test]
    fn queue_shutdown_clears_pending_and_rejects_late_commands() {
        let mut queue = CommandQueue::default();
        queue.push(apply(1, "a"), false);
        queue.push(message(2, MediaCommand::Shutdown), false);
        assert!(
            !queue.push(apply(3, "b"), false),
            "Shutdown 已排入后不得再接受命令"
        );
        assert_eq!(queue.take_shutdown(), Some(2));
        assert!(queue.pop().is_none());
    }

    #[test]
    fn tick_gate_fires_once_per_interval() {
        let mut gate = TickGate::new(Duration::from_secs(1));
        let start = Instant::now();
        assert_eq!(gate.poll(start), None, "首次检查到点");
        assert!(gate.poll(start).is_some(), "同一次到点不得重复推进");
        assert!(
            gate.poll(start + Duration::from_millis(999)).is_some(),
            "未到 1s 不得推进"
        );
        assert_eq!(
            gate.poll(start + Duration::from_secs(1)),
            None,
            "到下一个 1s 边界只推进一次"
        );
        assert!(gate.poll(start + Duration::from_secs(1)).is_some());
    }

    #[test]
    fn tick_gate_does_not_retry_immediately_after_failure() {
        let mut gate = TickGate::new(Duration::from_secs(1));
        let start = Instant::now();
        assert_eq!(gate.poll(start), None);
        // 模拟 tick 返回 next 失败：不重置闸门，下一次只能等 1s 边界。
        assert!(
            gate.poll(start + Duration::from_millis(10)).is_some(),
            "失败后不得立即重试"
        );
        assert_eq!(gate.poll(start + Duration::from_secs(1)), None);
    }

    #[test]
    fn tick_gate_reset_allows_immediate_schedule() {
        let mut gate = TickGate::new(Duration::from_secs(1));
        let start = Instant::now();
        assert_eq!(gate.poll(start), None);
        assert!(gate.poll(start).is_some());
        gate.reset();
        assert_eq!(gate.poll(start), None, "reset 后允许立即调度一次");
    }

    #[test]
    fn ui_thread_source_never_calls_synchronous_media_apis() {
        let main = include_str!("main.rs");
        for needle in [
            "DesktopMedia",
            "PlaybackController",
            "AssetService",
            "import_files(",
            ".apply_outfit(",
            "wallpaper_live.apply(",
            "wallpaper_live.stop(",
            "wallpaper_live.sync(",
            "wallpaper_live.import_paths(",
            "wardrobe_live.apply(",
            "wardrobe_live.select(",
            "wardrobe_live.sync(",
            "wardrobe_live.import_videos(",
            "too_desktop_egui::desktop_media",
        ] {
            assert!(
                !main.contains(needle),
                "UI 线程源码仍出现同步媒体调用/类型 `{needle}`；\
                 媒体操作必须只经 media_worker 入队"
            );
        }
    }
}
