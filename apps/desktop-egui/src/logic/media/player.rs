//! 真实播放器：ffmpeg 解码 rawvideo RGBA → premultiplied `ColorImage`（供 egui/Skia 纹理）。
//!
//! ## 线程/进程模型
//!
//! ```text
//! UI 线程（tick/status）  --Command-->  decoder worker  --SyncSender<Frame>-->  UI
//!                                        |
//!                                        +-- ffmpeg.exe 子进程（stdout=rawvideo, stderr=showinfo PTS）
//! ```
//!
//! - worker 常驻一个 ffmpeg 子进程，按 PTS 读取/转换帧；有界队列做背压，
//!   队列容量按帧字节数限制（见 [`lookahead_frames`]）。
//! - seek / loop 通过**重启子进程**实现：`-ss` 输入定位，PTS 以重启后首帧为基准，
//!   因此 VFR 素材也按真实 PTS 节奏呈递；代价约 0.15–0.3 s（与 spike 一致）。
//! - 丢帧策略：UI 时钟落后超过 [`PRESENT_TOLERANCE_MS`] 的待呈递帧被丢弃，只显示最新
//!   到期帧；解码端不会被 UI 拖死（有界队列 + `try_send` 检查停止/seek）。
//! - alpha：VP9/VP8 WebM 强制 libvpx 解码器，输出 `format=rgba` 保留 alpha。

use std::collections::VecDeque;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdout, Command as ProcessCommand, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::probe::{probe_with_tools, MediaProbe};
use super::runtime::{locate_ffmpeg, FfmpegTools};
use super::{
    lookahead_frames, media_command, rgba_to_color_image, scale_dims, MediaError, MediaResult,
};

/// 到期容差：PTS 比 UI 时钟晚不超过该值的帧仍视为“现在该显示”。
pub(crate) const PRESENT_TOLERANCE_MS: f64 = 6.0;
/// UI 卡顿后，落后超过该值的帧直接丢弃，等待解码端追上当前时钟。
const DROP_LATE_MS: f64 = 80.0;
/// 等待 showinfo 行解析 PTS 的上限；超时后本次进程改用合成时钟。
const PTS_WAIT_MS: u64 = 20;
/// PTS 队列上限：防止 ffmpeg stderr 远远跑在 stdout 前面时无限增长。
const PTS_QUEUE_LIMIT: usize = 2048;

#[derive(Clone, Debug)]
pub struct PlayerOptions {
    pub looping: bool,
    pub start_paused: bool,
    pub start_position_ms: u64,
    /// 播放/纹理尺寸上限（等比、偶数）；`None` = 源分辨率。
    pub max_width: Option<u32>,
    /// 可选硬件解码（`d3d11va` 等）。默认关闭；rawvideo 回读路径实测无收益。
    pub hwaccel: Option<String>,
}

impl Default for PlayerOptions {
    fn default() -> Self {
        Self {
            looping: false,
            start_paused: false,
            start_position_ms: 0,
            max_width: None,
            hwaccel: None,
        }
    }
}

/// 一帧可显示的画面（PTS 为**源时间轴绝对毫秒**，seek 后已加回目标位置）。
#[derive(Clone, Debug)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub pts_ms: f64,
    /// 每次重启 ffmpeg 自增；UI 据此重置时钟（seek/loop）。
    pub epoch: u64,
    pub image: Arc<egui::ColorImage>,
    /// 从读满一帧到转换成 ColorImage 的耗时。
    pub decode_ms: f32,
}

#[derive(Clone, Debug, Default)]
pub struct PlayerStatus {
    pub path: PathBuf,
    pub ffmpeg_source: String,
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    pub source_fps: f64,
    pub codec: String,
    pub has_alpha: bool,
    pub playing: bool,
    pub ended: bool,
    pub looping: bool,
    pub position_ms: f64,
    pub frames_decoded: u64,
    pub frames_presented: u64,
    pub frames_dropped: u64,
    pub dropped_generation: u64,
    pub dropped_epoch: u64,
    pub dropped_late: u64,
    pub epoch: u64,
    pub anchored: bool,
    pub pts_fallback_frames: u64,
    pub decode_fps: f64,
    pub present_fps: f64,
    /// 打开到第一帧呈递的墙钟毫秒（含探测/ffmpeg 启动）。
    pub startup_ms: Option<f64>,
    pub error: Option<String>,
}

impl PlayerStatus {
    pub fn summary(&self) -> String {
        format!(
            "{}x{} {} alpha={} pos {:.2}/{:.2}s fps {:.1} (decode {:.1}) dropped {}",
            self.width,
            self.height,
            if self.codec.is_empty() {
                "?"
            } else {
                &self.codec
            },
            if self.has_alpha { "yes" } else { "no" },
            self.position_ms / 1000.0,
            self.duration_ms as f64 / 1000.0,
            self.present_fps,
            self.decode_fps,
            self.frames_dropped
        )
    }
}

enum WorkerEvent {
    Frame { generation: u64, frame: VideoFrame },
    Ended { generation: u64, epoch: u64 },
    Error { generation: u64, message: String },
    Stopped,
}

enum Command {
    Seek { generation: u64, target_ms: u64 },
    SetLooping(bool),
    Stop,
}

/// 播放器：UI 线程持有，所有方法都非阻塞（除 [`VideoPlayer::open`] 的探测/启动）。
pub struct VideoPlayer {
    path: PathBuf,
    tools: FfmpegTools,
    info: MediaProbe,
    width: u32,
    height: u32,

    rx: Receiver<WorkerEvent>,
    cmd_tx: Sender<Command>,
    worker: Option<JoinHandle<()>>,
    child_slot: Arc<Mutex<Option<Child>>>,
    stop: Arc<AtomicBool>,
    decoded: Arc<AtomicU64>,
    pts_fallback: Arc<AtomicU64>,

    playing: bool,
    looping: bool,
    ended: bool,
    error: Option<String>,

    /// 当前已接受的 worker 重启序号（UI 侧）。
    epoch: u64,
    /// 当前 seek 请求序号；旧代次的帧会被丢弃。
    generation: u64,
    /// 首帧到达后才把时钟锚到 PTS，避免启动耗时把第一帧判成“迟到”。
    anchored: bool,
    clock_start: Instant,
    clock_base_ms: f64,
    position_ms: f64,
    pending: Option<(u64, VideoFrame)>,
    /// 晚帧追赶时暂存的 Ended/Error，下一 tick 再处理（不丢控制事件）。
    deferred: VecDeque<WorkerEvent>,

    frames_presented: u64,
    frames_dropped: u64,
    dropped_generation: u64,
    dropped_epoch: u64,
    dropped_late: u64,
    present_instants: VecDeque<Instant>,
    opened_at: Instant,
    startup_ms: Option<f64>,
}

impl VideoPlayer {
    /// 定位 ffmpeg、探测、启动解码 worker。返回后第一帧可能尚未到达。
    pub fn open(path: impl AsRef<Path>, options: PlayerOptions) -> MediaResult<Self> {
        let tools = locate_ffmpeg()?;
        Self::open_with_tools(path.as_ref(), options, tools)
    }

    /// 使用已定位的工具链（测试/批量场景避免重复查找）。
    pub fn open_with_tools(
        path: &Path,
        options: PlayerOptions,
        tools: FfmpegTools,
    ) -> MediaResult<Self> {
        let info = probe_with_tools(path, &tools)?;
        let (width, height) = scale_dims(info.width, info.height, options.max_width);
        let capacity = lookahead_frames(width, height);
        let (frame_tx, rx) = mpsc::sync_channel(capacity);
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let child_slot = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let decoded = Arc::new(AtomicU64::new(0));
        let pts_fallback = Arc::new(AtomicU64::new(0));
        let start_ms = clamp_seek_ms(options.start_position_ms, info.duration_ms);

        let ctx = WorkerContext {
            path: path.to_path_buf(),
            ffmpeg: tools.ffmpeg.clone(),
            probe: info.clone(),
            width,
            height,
            start_ms,
            options: options.clone(),
            frame_tx,
            cmd_rx,
            child_slot: child_slot.clone(),
            stop: stop.clone(),
            decoded: decoded.clone(),
            pts_fallback: pts_fallback.clone(),
        };
        let worker = thread::Builder::new()
            .name("too-media-decoder".into())
            .spawn(move || worker_loop(ctx))
            .map_err(|source| MediaError::io("启动解码线程失败", source))?;

        Ok(Self {
            path: path.to_path_buf(),
            tools,
            info,
            width,
            height,
            rx,
            cmd_tx,
            worker: Some(worker),
            child_slot,
            stop,
            decoded,
            pts_fallback,
            playing: !options.start_paused,
            looping: options.looping,
            ended: false,
            error: None,
            epoch: 0,
            generation: 0,
            anchored: false,
            clock_start: Instant::now(),
            clock_base_ms: start_ms as f64,
            position_ms: start_ms as f64,
            pending: None,
            deferred: VecDeque::new(),
            frames_presented: 0,
            frames_dropped: 0,
            dropped_generation: 0,
            dropped_epoch: 0,
            dropped_late: 0,
            present_instants: VecDeque::new(),
            opened_at: Instant::now(),
            startup_ms: None,
        })
    }

    pub fn info(&self) -> &MediaProbe {
        &self.info
    }

    pub fn tools(&self) -> &FfmpegTools {
        &self.tools
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn duration_ms(&self) -> u64 {
        self.info.duration_ms
    }

    pub fn has_alpha(&self) -> bool {
        self.info.has_alpha
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn is_ended(&self) -> bool {
        self.ended
    }

    pub fn looping(&self) -> bool {
        self.looping
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// 播放（若已到结尾则先回到 0）。
    pub fn play(&mut self) {
        if self.ended {
            self.seek_ms(0);
            self.ended = false;
        }
        if self.anchored {
            self.clock_start = Instant::now();
            self.clock_base_ms = self.position_ms;
        }
        self.playing = true;
    }

    /// 暂停。解码 worker 会因有界队列很快阻塞，不会持续占 CPU。
    pub fn pause(&mut self) {
        self.update_clock();
        self.playing = false;
        self.clock_base_ms = self.position_ms;
    }

    pub fn toggle_playback(&mut self) {
        if self.playing {
            self.pause();
        } else {
            self.play();
        }
    }

    /// 跳到指定位置（毫秒）。保留播放/暂停状态；异步等待新 PTS 帧重新锚定时钟。
    pub fn seek_ms(&mut self, ms: u64) {
        let target = clamp_seek_ms(ms, self.info.duration_ms);
        self.generation = self.generation.wrapping_add(1);
        self.seek_target_ms(target);
        self.ended = false;
        self.error = None;
        // 丢弃尚未呈现的旧代次帧；同时解除 worker 的队列背压。
        self.pending = None;
        while self.rx.try_recv().is_ok() {}
        let _ = self.cmd_tx.send(Command::Seek {
            generation: self.generation,
            target_ms: target,
        });
    }

    fn seek_target_ms(&mut self, target: u64) {
        self.anchored = false;
        self.position_ms = target as f64;
        self.clock_base_ms = target as f64;
        self.clock_start = Instant::now();
    }

    pub fn set_looping(&mut self, looping: bool) {
        if self.looping == looping {
            return;
        }
        self.looping = looping;
        let _ = self.cmd_tx.send(Command::SetLooping(looping));
        if looping && self.ended {
            self.seek_ms(0);
        }
    }

    /// 每帧调用：推进时钟 → 收帧 → 返回到期的最新一帧（可能为 None）。
    ///
    /// 返回的 `Arc<ColorImage>` 可直接 `TextureHandle::set(frame.image.clone(), ...)`，
    /// 不会在 CPU 侧深拷贝。
    pub fn tick(&mut self) -> Option<Arc<egui::ColorImage>> {
        self.update_clock();
        self.poll_events();
        self.present_due()
    }

    fn update_clock(&mut self) {
        if self.playing && self.anchored && !self.ended {
            self.position_ms =
                self.clock_base_ms + self.clock_start.elapsed().as_secs_f64() * 1000.0;
        }
    }

    fn poll_events(&mut self) {
        self.drain_deferred();
        loop {
            // pending 里已有“下一帧”时不再读队列：一次 tick 最多接收一帧，
            // 队列背压让 worker/ffmpeg 停住，避免 UI 卡顿时积压几十帧。
            if self.pending.is_some() {
                break;
            }
            match self.rx.try_recv() {
                Ok(WorkerEvent::Frame { generation, frame }) => {
                    if generation != self.generation {
                        // seek 之前的旧帧，或未来代次（不应出现）——丢弃。
                        self.frames_dropped += 1;
                        self.dropped_generation += 1;
                        continue;
                    }
                    if frame.epoch < self.epoch {
                        self.frames_dropped += 1;
                        self.dropped_epoch += 1;
                        continue;
                    }
                    if frame.epoch > self.epoch {
                        self.adopt_epoch(&frame);
                    }
                    // UI 卡顿/解码慢于实时的晚帧：优先用队列里更新的帧替换；
                    // 若队列已经空了，说明这已经是“最新可显示帧”，照常呈递
                    // （否则 4K 等实时解码跟不上的素材会永远停在第一帧）。
                    let mut candidate = frame;
                    loop {
                        if self.position_ms - candidate.pts_ms <= DROP_LATE_MS {
                            break;
                        }
                        match self.rx.try_recv() {
                            Ok(WorkerEvent::Frame {
                                generation: newer_generation,
                                frame: newer,
                            }) => {
                                if newer_generation != self.generation {
                                    continue;
                                }
                                if newer.epoch < self.epoch {
                                    continue;
                                }
                                if newer.epoch > self.epoch {
                                    self.adopt_epoch(&newer);
                                }
                                self.frames_dropped += 1;
                                self.dropped_late += 1;
                                candidate = newer;
                            }
                            Ok(other) => {
                                self.deferred.push_back(other);
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                    self.pending = Some((generation, candidate));
                    break;
                }
                Ok(WorkerEvent::Ended { generation, epoch }) => {
                    self.handle_ended(generation, epoch);
                    break;
                }
                Ok(WorkerEvent::Error {
                    generation,
                    message,
                }) => {
                    self.handle_error(generation, &message);
                    break;
                }
                Ok(WorkerEvent::Stopped) => break,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if !self.ended && self.error.is_none() && self.worker.is_some() {
                        self.error = Some("解码线程已退出".into());
                    }
                    break;
                }
            }
        }
    }

    fn drain_deferred(&mut self) {
        while let Some(event) = self.deferred.pop_front() {
            match event {
                WorkerEvent::Ended { generation, epoch } => self.handle_ended(generation, epoch),
                WorkerEvent::Error {
                    generation,
                    message,
                } => self.handle_error(generation, &message),
                _ => {}
            }
        }
    }

    fn handle_ended(&mut self, generation: u64, epoch: u64) {
        if generation != self.generation || epoch < self.epoch {
            return;
        }
        self.ended = true;
        if !self.looping {
            self.playing = false;
            if self.info.duration_ms > 0 {
                self.position_ms = self.info.duration_ms as f64;
            }
        }
    }

    fn handle_error(&mut self, generation: u64, message: &str) {
        if generation != self.generation {
            return;
        }
        self.error = Some(message.to_string());
        self.playing = false;
    }

    /// 新 epoch 的首帧：把时钟锚到它的 PTS（seek 后目标/循环后 0）。
    fn adopt_epoch(&mut self, frame: &VideoFrame) {
        self.epoch = frame.epoch;
        self.anchored = true;
        self.clock_base_ms = frame.pts_ms.max(0.0);
        self.clock_start = Instant::now();
        self.position_ms = self.clock_base_ms;
        self.pending = None;
        self.ended = false;
        self.error = None;
    }

    fn present_due(&mut self) -> Option<Arc<egui::ColorImage>> {
        let (generation, frame) = self.pending.take()?;
        if generation != self.generation || frame.epoch != self.epoch {
            return None;
        }
        if frame.pts_ms > self.position_ms + PRESENT_TOLERANCE_MS {
            self.pending = Some((generation, frame));
            return None;
        }
        self.frames_presented += 1;
        if self.startup_ms.is_none() {
            self.startup_ms = Some(self.opened_at.elapsed().as_secs_f64() * 1000.0);
        }
        let now = Instant::now();
        self.present_instants.push_back(now);
        while let Some(front) = self.present_instants.front() {
            if now.duration_since(*front) > Duration::from_secs(1) {
                self.present_instants.pop_front();
            } else {
                break;
            }
        }
        Some(frame.image)
    }

    /// 状态快照（含最近 1 s 的呈递 fps）。会推进内部统计窗口，故取 `&mut self`。
    pub fn status(&mut self) -> PlayerStatus {
        let elapsed = self.opened_at.elapsed().as_secs_f64();
        let decoded = self.decoded.load(Ordering::Relaxed);
        let decode_fps = if elapsed > 0.2 {
            decoded as f64 / elapsed
        } else {
            0.0
        };
        let present_fps = self.present_fps();
        let position = if self.info.duration_ms > 0 {
            self.position_ms.min(self.info.duration_ms as f64).max(0.0)
        } else {
            self.position_ms.max(0.0)
        };
        PlayerStatus {
            path: self.path.clone(),
            ffmpeg_source: self.tools.source.label().to_string(),
            width: self.width,
            height: self.height,
            duration_ms: self.info.duration_ms,
            source_fps: self.info.fps,
            codec: self.info.codec.clone(),
            has_alpha: self.info.has_alpha,
            playing: self.playing,
            ended: self.ended,
            looping: self.looping,
            position_ms: position,
            frames_decoded: decoded,
            frames_presented: self.frames_presented,
            frames_dropped: self.frames_dropped,
            dropped_generation: self.dropped_generation,
            dropped_epoch: self.dropped_epoch,
            dropped_late: self.dropped_late,
            epoch: self.epoch,
            anchored: self.anchored,
            pts_fallback_frames: self.pts_fallback.load(Ordering::Relaxed),
            decode_fps,
            present_fps,
            startup_ms: self.startup_ms,
            error: self.error.clone(),
        }
    }

    fn present_fps(&mut self) -> f64 {
        let now = Instant::now();
        while let Some(front) = self.present_instants.front() {
            if now.duration_since(*front) > Duration::from_secs(1) {
                self.present_instants.pop_front();
            } else {
                break;
            }
        }
        if self.present_instants.len() < 2 {
            return 0.0;
        }
        let first = *self.present_instants.front().expect("len >= 2");
        let last = *self.present_instants.back().expect("len >= 2");
        let span = last.duration_since(first).as_secs_f64();
        if span <= 0.0 {
            0.0
        } else {
            (self.present_instants.len() - 1) as f64 / span
        }
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.cmd_tx.send(Command::Stop);
        // worker 可能正阻塞在读 stdout；先杀掉子进程让它退出，再 join。
        terminate_child(&self.child_slot);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

struct WorkerContext {
    path: PathBuf,
    ffmpeg: PathBuf,
    probe: MediaProbe,
    width: u32,
    height: u32,
    start_ms: u64,
    options: PlayerOptions,
    frame_tx: SyncSender<WorkerEvent>,
    cmd_rx: Receiver<Command>,
    child_slot: Arc<Mutex<Option<Child>>>,
    stop: Arc<AtomicBool>,
    decoded: Arc<AtomicU64>,
    pts_fallback: Arc<AtomicU64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CycleOutcome {
    Eof,
    Seek,
    Stop,
    Error,
}

fn worker_loop(ctx: WorkerContext) {
    let mut epoch = 0u64;
    let mut generation = 0u64;
    let mut seek_ms = ctx.start_ms;
    let mut looping = ctx.options.looping;
    let mut frame_index = 0u64;

    'outer: loop {
        // 启动新进程前先吃掉命令（seek 会重置目标/frame index）。
        if let Some(outcome) = handle_commands(
            &ctx,
            &mut generation,
            &mut seek_ms,
            &mut frame_index,
            &mut looping,
        ) {
            match outcome {
                CycleOutcome::Seek => continue,
                CycleOutcome::Stop => break,
                _ => {}
            }
        }
        if ctx.stop.load(Ordering::Acquire) {
            break;
        }

        let mut process = match DecoderProcess::spawn(
            &ctx.ffmpeg,
            &ctx.path,
            &ctx.probe,
            seek_ms,
            ctx.width,
            ctx.height,
            ctx.options.hwaccel.as_deref(),
            &ctx.child_slot,
        ) {
            Ok(process) => process,
            Err(error) => {
                terminate_child(&ctx.child_slot);
                send_blocking(
                    &ctx,
                    WorkerEvent::Error {
                        generation,
                        message: error.message(),
                    },
                );
                break 'outer;
            }
        };
        epoch += 1;

        let outcome = run_cycle(
            &ctx,
            &mut process,
            epoch,
            &mut generation,
            &mut seek_ms,
            &mut frame_index,
            &mut looping,
        );
        terminate_child(&ctx.child_slot);
        process.stop();

        match outcome {
            CycleOutcome::Seek => continue 'outer,
            CycleOutcome::Stop | CycleOutcome::Error => break 'outer,
            CycleOutcome::Eof => {
                if looping {
                    seek_ms = 0;
                    frame_index = 0;
                    continue 'outer;
                }
                if !send_blocking(&ctx, WorkerEvent::Ended { generation, epoch }) {
                    break 'outer;
                }
                // 非循环播完后 worker 不退出：等待 seek/重播/开启循环，
                // 否则用户按“重播”会对着已经结束的线程发命令。
                loop {
                    if ctx.stop.load(Ordering::Acquire) {
                        break 'outer;
                    }
                    if let Some(outcome) = handle_commands(
                        &ctx,
                        &mut generation,
                        &mut seek_ms,
                        &mut frame_index,
                        &mut looping,
                    ) {
                        match outcome {
                            CycleOutcome::Seek => continue 'outer,
                            CycleOutcome::Stop => break 'outer,
                            _ => {}
                        }
                    }
                    if looping {
                        seek_ms = 0;
                        frame_index = 0;
                        continue 'outer;
                    }
                    thread::sleep(Duration::from_millis(25));
                }
            }
        }
    }
    // 必须 try_send：Drop 正在 join 本线程时 receiver 仍存活，若队列已满，
    // blocking send 会与 join 互等（实测挂死点）。Stopped 只是诊断事件，丢也无妨。
    let _ = ctx.frame_tx.try_send(WorkerEvent::Stopped);
}

/// 消费命令；返回需要立即脱离当前进程的原因（Seek/Stop），其余返回 None。
fn handle_commands(
    ctx: &WorkerContext,
    generation: &mut u64,
    seek_ms: &mut u64,
    frame_index: &mut u64,
    looping: &mut bool,
) -> Option<CycleOutcome> {
    let mut seek = false;
    loop {
        match ctx.cmd_rx.try_recv() {
            Ok(Command::Seek {
                generation: requested,
                target_ms,
            }) => {
                *generation = requested;
                *seek_ms = target_ms;
                *frame_index = 0;
                seek = true;
            }
            Ok(Command::SetLooping(value)) => *looping = value,
            Ok(Command::Stop) => return Some(CycleOutcome::Stop),
            Err(_) => break,
        }
    }
    if seek {
        Some(CycleOutcome::Seek)
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn run_cycle(
    ctx: &WorkerContext,
    process: &mut DecoderProcess,
    epoch: u64,
    generation: &mut u64,
    seek_ms: &mut u64,
    frame_index: &mut u64,
    looping: &mut bool,
) -> CycleOutcome {
    // 以本进程第一帧的源 PTS 为基准：-ss 重启后不同容器的 PTS 可能重置为 0，
    // 也可能保留绝对时间；先减基准再加回 seek 目标，两种都得到源时间轴绝对毫秒。
    let mut base_pts: Option<f64> = None;
    loop {
        if let Some(outcome) = handle_commands(ctx, generation, seek_ms, frame_index, looping) {
            return outcome;
        }
        if ctx.stop.load(Ordering::Acquire) {
            return CycleOutcome::Stop;
        }
        let started = Instant::now();
        match process.next_frame(*frame_index, fallback_fps(&ctx.probe)) {
            Ok(Some(raw)) => {
                if raw.fallback {
                    ctx.pts_fallback.fetch_add(1, Ordering::Relaxed);
                }
                ctx.decoded.fetch_add(1, Ordering::Relaxed);
                let image = Arc::new(rgba_to_color_image(ctx.width, ctx.height, process.bytes()));
                let base = *base_pts.get_or_insert(raw.pts_secs);
                let relative_secs = (raw.pts_secs - base).max(0.0);
                let frame = VideoFrame {
                    width: ctx.width,
                    height: ctx.height,
                    pts_ms: *seek_ms as f64 + relative_secs * 1000.0,
                    epoch,
                    image,
                    decode_ms: started.elapsed().as_secs_f32() * 1000.0,
                };
                if !send_frame(
                    ctx,
                    WorkerEvent::Frame {
                        generation: *generation,
                        frame,
                    },
                ) {
                    return CycleOutcome::Stop;
                }
                *frame_index += 1;
            }
            Ok(None) => return CycleOutcome::Eof,
            Err(error) => {
                send_blocking(
                    ctx,
                    WorkerEvent::Error {
                        generation: *generation,
                        message: error.message(),
                    },
                );
                return CycleOutcome::Error;
            }
        }
    }
}

/// 帧队列满时轮询停止位，避免 Drop/seek 被阻塞的 send 卡死。
fn send_frame(ctx: &WorkerContext, mut event: WorkerEvent) -> bool {
    loop {
        match ctx.frame_tx.try_send(event) {
            Ok(()) => return true,
            Err(TrySendError::Full(returned)) => {
                if ctx.stop.load(Ordering::Acquire) {
                    return false;
                }
                event = returned;
                thread::sleep(Duration::from_millis(1));
            }
            Err(TrySendError::Disconnected(_)) => return false,
        }
    }
}

fn send_blocking(ctx: &WorkerContext, mut event: WorkerEvent) -> bool {
    loop {
        match ctx.frame_tx.try_send(event) {
            Ok(()) => return true,
            Err(TrySendError::Full(returned)) => {
                if ctx.stop.load(Ordering::Acquire) {
                    return false;
                }
                event = returned;
                thread::sleep(Duration::from_millis(1));
            }
            Err(TrySendError::Disconnected(_)) => return false,
        }
    }
}

fn fallback_fps(probe: &MediaProbe) -> f64 {
    if probe.fps.is_finite() && probe.fps > 0.0 {
        probe.fps
    } else {
        30.0
    }
}

pub(crate) fn clamp_seek_ms(at_ms: u64, duration_ms: u64) -> u64 {
    if duration_ms > 0 && at_ms >= duration_ms {
        duration_ms.saturating_sub(1)
    } else {
        at_ms
    }
}

fn terminate_child(slot: &Arc<Mutex<Option<Child>>>) {
    let child = match slot.lock() {
        Ok(mut guard) => guard.take(),
        Err(poisoned) => poisoned.into_inner().take(),
    };
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
}

// ---------------------------------------------------------------------------
// ffmpeg 子进程
// ---------------------------------------------------------------------------

struct RawFrame {
    pts_secs: f64,
    fallback: bool,
}

struct DecoderProcess {
    stdout: BufReader<ChildStdout>,
    stderr_sink: Arc<Mutex<StderrSink>>,
    stderr_thread: Option<JoinHandle<()>>,
    frame_bytes: usize,
    buffer: Vec<u8>,
    pts_disabled: bool,
}

impl DecoderProcess {
    #[allow(clippy::too_many_arguments)]
    fn spawn(
        ffmpeg: &Path,
        path: &Path,
        probe: &MediaProbe,
        target_ms: u64,
        width: u32,
        height: u32,
        hwaccel: Option<&str>,
        child_slot: &Arc<Mutex<Option<Child>>>,
    ) -> MediaResult<Self> {
        let mut command = decoder_command(ffmpeg, path, probe, target_ms, width, height, hwaccel);
        command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null());
        let mut child = command.spawn().map_err(|source| MediaError::Spawn {
            program: ffmpeg.to_path_buf(),
            source,
        })?;
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(MediaError::Parse("ffmpeg stdout 不可用".into()));
        };
        let Some(stderr) = child.stderr.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(MediaError::Parse("ffmpeg stderr 不可用".into()));
        };
        match child_slot.lock() {
            Ok(mut slot) => *slot = Some(child),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(MediaError::Parse("解码进程句柄锁已损坏".into()));
            }
        }

        let sink = Arc::new(Mutex::new(StderrSink::default()));
        let thread_sink = sink.clone();
        let stderr_thread = match thread::Builder::new()
            .name("too-media-stderr".into())
            .spawn(move || drain_stderr(stderr, thread_sink))
        {
            Ok(handle) => handle,
            Err(error) => {
                terminate_child(child_slot);
                return Err(MediaError::io("启动 stderr 读取线程失败", error));
            }
        };
        let frame_bytes = width as usize * height as usize * 4;
        Ok(Self {
            stdout: BufReader::with_capacity(64 * 1024, stdout),
            stderr_sink: sink,
            stderr_thread: Some(stderr_thread),
            frame_bytes,
            buffer: vec![0u8; frame_bytes],
            pts_disabled: false,
        })
    }

    /// 读取下一帧原始 RGBA 并返回 PTS；EOF 返回 `None`。
    fn next_frame(&mut self, frame_index: u64, fps: f64) -> MediaResult<Option<RawFrame>> {
        let mut filled = 0usize;
        while filled < self.frame_bytes {
            match self.stdout.read(&mut self.buffer[filled..]) {
                Ok(0) => break,
                Ok(read) => filled += read,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(MediaError::io("读取 ffmpeg rawvideo", error)),
            }
        }
        if filled == 0 {
            return Ok(None);
        }
        if filled < self.frame_bytes {
            return Err(MediaError::Parse(format!(
                "ffmpeg 在帧中途结束（{filled}/{} 字节）",
                self.frame_bytes
            )));
        }
        let (pts_secs, fallback) = self.next_pts(frame_index, fps);
        Ok(Some(RawFrame { pts_secs, fallback }))
    }

    fn next_pts(&mut self, frame_index: u64, fps: f64) -> (f64, bool) {
        if !self.pts_disabled {
            let deadline = Instant::now() + Duration::from_millis(PTS_WAIT_MS);
            loop {
                {
                    let mut sink = lock_sink(&self.stderr_sink);
                    if sink.lost > 0 {
                        sink.pts.clear();
                        self.pts_disabled = true;
                        break;
                    }
                    if let Some(pts) = sink.pts.pop_front() {
                        return (pts, false);
                    }
                }
                if Instant::now() >= deadline {
                    // showinfo 缺行/队列溢出：本进程改用合成时钟，并清空迟到的 PTS，
                    // 否则下一帧会拿到上一帧的 PTS，整条时间轴错位。
                    self.pts_disabled = true;
                    lock_sink(&self.stderr_sink).pts.clear();
                    break;
                }
                thread::sleep(Duration::from_micros(500));
            }
        }
        let index = frame_index as f64;
        let fps = if fps.is_finite() && fps > 0.0 {
            fps
        } else {
            30.0
        };
        (index / fps, true)
    }

    fn bytes(&self) -> &[u8] {
        &self.buffer
    }

    fn stop(&mut self) {
        if let Some(handle) = self.stderr_thread.take() {
            let _ = handle.join();
        }
    }
}

/// 构造解码命令。抽成纯函数以便单测检查参数（不启动进程）。
fn decoder_command(
    ffmpeg: &Path,
    path: &Path,
    probe: &MediaProbe,
    target_ms: u64,
    width: u32,
    height: u32,
    hwaccel: Option<&str>,
) -> ProcessCommand {
    let mut command = media_command(ffmpeg);
    command
        .arg("-nostdin")
        .arg("-hide_banner")
        .arg("-nostats")
        // showinfo 在 info 级别输出 pts_time；这是帧时钟的唯一时间来源。
        .arg("-loglevel")
        .arg("info")
        // 旋转元数据由 probe 的宽高决定；关闭自动旋转避免输出尺寸与缓冲区不一致。
        .arg("-noautorotate");
    if target_ms > 0 {
        command
            .arg("-ss")
            .arg(format!("{:.3}", target_ms as f64 / 1000.0));
    }
    if let Some(hwaccel) = hwaccel {
        command
            .arg("-hwaccel")
            .arg(hwaccel)
            .arg("-hwaccel_output_format")
            .arg("nv12");
    }
    if let Some(decoder) = probe.alpha_decoder() {
        // WebM alpha side data 只有 libvpx 解码器会还原。
        command.arg("-c:v").arg(decoder);
    }
    command
        .arg("-i")
        .arg(path)
        .arg("-map")
        .arg("0:v:0")
        .arg("-an")
        .arg("-sn")
        .arg("-dn")
        .arg("-vf")
        .arg(format!(
            "format=rgba,scale={width}:{height}:flags=bilinear,showinfo"
        ))
        .arg("-fps_mode")
        .arg("passthrough")
        .arg("-f")
        .arg("rawvideo")
        .arg("-pix_fmt")
        .arg("rgba")
        .arg("-");
    command
}

#[derive(Default)]
struct StderrSink {
    pts: VecDeque<f64>,
    text: String,
    line_buf: String,
    lost: u64,
}

impl StderrSink {
    fn push(&mut self, chunk: &[u8]) {
        let chunk = String::from_utf8_lossy(chunk);
        self.text.push_str(&chunk);
        trim_tail(&mut self.text, 16 * 1024);
        self.line_buf.push_str(&chunk);
        trim_tail(&mut self.line_buf, 64 * 1024);
        while let Some(position) = self.line_buf.find('\n') {
            let line = self.line_buf[..position].to_string();
            self.line_buf.drain(..=position);
            if let Some(pts) = parse_showinfo_pts(&line) {
                if self.pts.len() >= PTS_QUEUE_LIMIT {
                    self.pts.pop_front();
                    self.lost += 1;
                }
                self.pts.push_back(pts);
            }
        }
    }
}

fn trim_tail(text: &mut String, limit: usize) {
    if text.len() <= limit {
        return;
    }
    let mut start = text.len() - limit;
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    text.drain(..start);
}

fn lock_sink(sink: &Arc<Mutex<StderrSink>>) -> std::sync::MutexGuard<'_, StderrSink> {
    match sink.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn drain_stderr(mut pipe: ChildStderr, sink: Arc<Mutex<StderrSink>>) {
    let mut buffer = [0u8; 4096];
    loop {
        match pipe.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => lock_sink(&sink).push(&buffer[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

/// 从 ffmpeg showinfo 行提取 `pts_time`。
///
/// 例：`[Parsed_showinfo_3 @ ...] n:   0 pts:      0 pts_time:0 duration:...`
pub(crate) fn parse_showinfo_pts(line: &str) -> Option<f64> {
    const MARKER: &str = "pts_time:";
    let index = line.find(MARKER)?;
    let rest = &line[index + MARKER.len()..];
    let end = rest
        .find(|character: char| {
            !(character.is_ascii_digit()
                || character == '-'
                || character == '+'
                || character == '.'
                || character == 'e'
                || character == 'E')
        })
        .unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    rest[..end]
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

// ---------------------------------------------------------------------------
// 无窗口解码基准（性能报告/诊断）
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
pub struct BenchReport {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub has_alpha: bool,
    pub source_fps: f64,
    pub probe_ms: f64,
    pub open_ms: f64,
    pub first_frame_ms: f64,
    pub frames: u64,
    pub decode_ms: f64,
    pub decode_fps: f64,
    pub frame_ms_p50: f64,
    pub frame_ms_p95: f64,
    pub pts_fallback_frames: u64,
}

/// 纯解码吞吐：不控帧时钟，读满即转换/丢弃，包含 RGBA→ColorImage 开销。
pub fn bench_decode(path: &Path, max_frames: Option<u64>) -> MediaResult<BenchReport> {
    let started = Instant::now();
    let tools = locate_ffmpeg()?;
    let probe_started = Instant::now();
    let probe = probe_with_tools(path, &tools)?;
    let probe_ms = probe_started.elapsed().as_secs_f64() * 1000.0;
    let (width, height) = scale_dims(probe.width, probe.height, None);
    let child_slot = Arc::new(Mutex::new(None));
    let open_started = Instant::now();
    let mut process = DecoderProcess::spawn(
        &tools.ffmpeg,
        path,
        &probe,
        0,
        width,
        height,
        None,
        &child_slot,
    )?;
    let open_ms = open_started.elapsed().as_secs_f64() * 1000.0;

    let mut frames = 0u64;
    let mut first_frame_ms = None;
    let mut timings = Vec::new();
    let mut pts_fallback_frames = 0u64;
    loop {
        if max_frames.is_some_and(|limit| frames >= limit) {
            break;
        }
        let frame_started = Instant::now();
        match process.next_frame(frames, fallback_fps(&probe))? {
            Some(raw) => {
                if raw.fallback {
                    pts_fallback_frames += 1;
                }
                // 与真实播放一样做 RGBA→premultiplied ColorImage 转换，不让基准虚高。
                let _image = rgba_to_color_image(width, height, process.bytes());
                if first_frame_ms.is_none() {
                    first_frame_ms = Some(started.elapsed().as_secs_f64() * 1000.0);
                }
                timings.push(frame_started.elapsed().as_secs_f64() * 1000.0);
                frames += 1;
            }
            None => break,
        }
    }
    terminate_child(&child_slot);
    process.stop();

    let decode_ms = first_frame_ms
        .map(|first| (started.elapsed().as_secs_f64() * 1000.0 - first).max(0.0))
        .unwrap_or(0.0);
    timings.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p50 = percentile(&timings, 0.50);
    let p95 = percentile(&timings, 0.95);
    let decode_fps = if decode_ms > 0.0 && frames > 1 {
        (frames - 1) as f64 / (decode_ms / 1000.0)
    } else {
        0.0
    };
    Ok(BenchReport {
        path: path.display().to_string(),
        width,
        height,
        codec: probe.codec,
        has_alpha: probe.has_alpha,
        source_fps: probe.fps,
        probe_ms,
        open_ms,
        first_frame_ms: first_frame_ms.unwrap_or(0.0),
        frames,
        decode_ms,
        decode_fps,
        frame_ms_p50: p50,
        frame_ms_p95: p95,
        pts_fallback_frames,
    })
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((sorted.len() as f64 - 1.0) * fraction).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe() -> MediaProbe {
        MediaProbe {
            path: PathBuf::from("C:/media/sample.webm"),
            width: 1280,
            height: 720,
            duration_ms: 4000,
            fps: 30.0,
            codec: "vp9".into(),
            profile: None,
            pix_fmt: "yuv420p".into(),
            has_alpha: true,
            container: Some("matroska,webm".into()),
            nb_frames: None,
            bit_rate: None,
        }
    }

    fn args(command: &ProcessCommand) -> Vec<String> {
        command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn parses_showinfo_pts_time() {
        let line = "[Parsed_showinfo_3 @ 0000022ee1bc4100] n:   1 pts:   1024 pts_time:0.1     duration:   1024 duration_time:0.1 fmt:rgba";
        assert_eq!(parse_showinfo_pts(line), Some(0.1));
        assert_eq!(
            parse_showinfo_pts("[Parsed_showinfo_3 @ x] n:0 pts_time:0 duration:1"),
            Some(0.0)
        );
        assert_eq!(
            parse_showinfo_pts("n:2 pts_time:0.0333333 duration_time:0.033"),
            Some(0.033_333_3)
        );
        assert_eq!(parse_showinfo_pts("pts_time:-0.02 "), Some(-0.02));
        assert_eq!(parse_showinfo_pts("pts_time:N/A"), None);
        assert_eq!(parse_showinfo_pts("config in time_base"), None);
        assert_eq!(parse_showinfo_pts(""), None);
    }

    #[test]
    fn clamps_seek_to_last_millisecond() {
        assert_eq!(clamp_seek_ms(0, 4000), 0);
        assert_eq!(clamp_seek_ms(4000, 4000), 3999);
        assert_eq!(clamp_seek_ms(99999, 4000), 3999);
        assert_eq!(clamp_seek_ms(99999, 0), 99999);
    }

    #[test]
    fn decoder_args_use_showinfo_and_passthrough() {
        let probe = probe();
        let command = decoder_command(
            Path::new("ffmpeg.exe"),
            Path::new("C:/media/alpha.webm"),
            &probe,
            1500,
            1280,
            720,
            None,
        );
        let args = args(&command);
        assert!(args.windows(2).any(|w| w[0] == "-ss" && w[1] == "1.500"));
        assert!(args
            .windows(2)
            .any(|w| w[0] == "-c:v" && w[1] == "libvpx-vp9"));
        assert!(args
            .iter()
            .any(|arg| arg == "format=rgba,scale=1280:720:flags=bilinear,showinfo"));
        assert!(args
            .windows(2)
            .any(|w| w[0] == "-fps_mode" && w[1] == "passthrough"));
        assert!(args.contains(&"-noautorotate".to_string()));
        assert!(args
            .windows(2)
            .any(|w| w[0] == "-pix_fmt" && w[1] == "rgba"));
    }

    #[test]
    fn decoder_args_omit_seek_for_first_frame() {
        let command = decoder_command(
            Path::new("ffmpeg.exe"),
            Path::new("C:/media/plain.mp4"),
            &MediaProbe {
                has_alpha: false,
                codec: "h264".into(),
                ..probe()
            },
            0,
            320,
            180,
            None,
        );
        let args = args(&command);
        assert!(!args.iter().any(|arg| arg == "-ss"));
        assert!(!args.iter().any(|arg| arg == "-c:v"));
    }

    #[test]
    fn stderr_sink_collects_pts_and_caps_queue() {
        let mut sink = StderrSink::default();
        sink.push(b"junk line\n[Parsed_showinfo_3 @ x] n:0 pts:0 pts_time:0.1 duration:1\n");
        assert_eq!(sink.pts.len(), 1);
        assert_eq!(sink.pts[0], 0.1);
        for index in 0..(PTS_QUEUE_LIMIT + 10) {
            sink.push(format!("pts_time:{index}\n").as_bytes());
        }
        assert_eq!(sink.pts.len(), PTS_QUEUE_LIMIT);
        assert!(sink.lost > 0);
        assert!(sink.text.len() <= 16 * 1024);
    }

    #[test]
    fn fallback_fps_handles_unknown() {
        let mut probe = probe();
        probe.fps = 0.0;
        assert_eq!(fallback_fps(&probe), 30.0);
        probe.fps = 24.0;
        assert_eq!(fallback_fps(&probe), 24.0);
    }
}
