//! 原生桌面交互运行器客户端（P4a）：`packages/integrations/native.ts` 的 Rust 版。
//!
//! 协议（`native/desktop-runtime/src/main.rs`、`docs/contracts/desktop-host-v1.md`）：
//! 子进程使用标准输入/输出收发 **JSON lines**；每行一个 `{v:1,...}` 对象。
//!
//! ```text
//! 运行器 → 客户端   {"v":1,"event":"ready","pid":...,"iconsAvailable":true}
//!                   {"v":1,"event":"journal","path":"..."}
//!                   {"v":1,"event":"restored","reason":"completed","errors":[]}
//!                   {"v":1,"event":"action","id":"...","atMs":...}
//! 客户端 → 运行器   {"v":1,"type":"probe","id":"UUID 标识"}
//! 运行器 → 客户端   {"v":1,"id":"UUID 标识","ok":true,"data":{...}}
//!                   {"v":1,"id":"UUID 标识","ok":false,"error":"desktop_unavailable"}
//! ```
//!
//! 行为与 TS 逐条对齐：
//! - 定位顺序：`TOO_DESKTOP_RUNTIME` → 打包态 `native/too-desktop-runtime.exe`
//!   → 开发态 `native/desktop-runtime/target/<triple>/release/too-desktop-runtime.exe`
//!   （`apps/desktop/main/index.ts:316` 的 triple 与打包布局）；
//! - `CREATE_NO_WINDOW` 启动；stdout 逐行解析、stderr 保留最后 2000 字节用于退出文案；
//! - 就绪超时 **5 s**（`原生运行器启动超时`）；请求超时沿用 TS：
//!   `desktop-layout`/`start` 15 s、`drag-interaction` 130 s、其余 4 s；
//! - 错误码/文案：`backend_unavailable` + `找不到桌面交互运行器` / `原生运行器启动超时`；
//!   退出事件 `原生运行器已退出 (code) stderr`；服务端错误码按 `native.ts:80` 逐字映射；
//! - `Drop` 级联终止：关闭 stdin → 最多等 2.5 s → `kill()` 回收（无遗留子进程）。
//!
//! 安全/测试约定：默认 `cargo test` **不 spawn** 任何进程；真实运行器用例为 `#[ignore]`
//! （`real_runtime_starts_probes_and_closes`），手工验证记录见
//! `docs/p4a-native-playback-report.md`。

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use uuid::Uuid;

use super::playback::{NativeEvent, NativeFactory, NativePort, RestoreReport};
use super::store::StoreError;
use super::{current_exe, repo_root};

/// 覆盖运行器路径（直接生效，不校验存在性；缺失时 `open` 报 `找不到桌面交互运行器`）。
pub const ENV_RUNTIME: &str = "TOO_DESKTOP_RUNTIME";
/// 就绪超时（`native.ts:24`：5000 ms）。
pub const READY_TIMEOUT_MS: u64 = 5_000;
/// 单行消息上限（`native.ts:70`：8 MB）。
pub const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
/// 退出后保留的 stderr 尾部（`native.ts:34`：2000 字节）。
pub const STDERR_TAIL_BYTES: usize = 2_000;
/// 正常关闭等待子进程退出的上限（`native.ts:109`：2500 ms）。
pub const CLOSE_GRACE_MS: u64 = 2_500;
/// 状态日志轮询步长（`native.ts:114`：100 ms）。
pub const RECOVERY_POLL_MS: u64 = 100;

/// 错误码：运行器/壁纸后端不可用。
pub const CODE_BACKEND_UNAVAILABLE: &str = "backend_unavailable";
/// 文案：找不到运行器（`native.ts:22` 逐字）。
pub const MSG_RUNTIME_MISSING: &str = "找不到桌面交互运行器";
/// 文案：就绪超时（`native.ts:24` 逐字）。
pub const MSG_READY_TIMEOUT: &str = "原生运行器启动超时";
/// 文案：就绪前提前退出（`native.ts:25` 逐字）。
pub const MSG_EARLY_EXIT: &str = "原生运行器提前退出";
/// 文案：无效消息（`native.ts:67` 逐字）。
pub const MSG_INVALID_MESSAGE: &str = "原生运行器返回了无效消息";
/// 文案：关闭过程（`native.ts:107` 逐字）。
pub const MSG_PREPARE_CANCELLED: &str = "桌面交互准备已取消";

/// 退出文案前缀（`native.ts:37`）。
pub fn exited_message(code: Option<i32>, diagnostic: &str) -> String {
    let code = code
        .map(|value| value.to_string())
        .unwrap_or_else(|| "null".to_string());
    format!("原生运行器已退出 ({code}) {diagnostic}")
}

/// 请求超时（沿用 `native.ts:96` 的取值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeouts {
    /// `desktop-layout` / `start`：15 s。
    pub long_ms: u64,
    /// `drag-interaction`：130 s。
    pub drag_ms: u64,
    /// 其它命令：4 s。
    pub default_ms: u64,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            long_ms: 15_000,
            drag_ms: 130_000,
            default_ms: 4_000,
        }
    }
}

impl Timeouts {
    /// 某类命令的超时。
    pub fn for_type(&self, kind: &str) -> Duration {
        let millis = match kind {
            "desktop-layout" | "start" => self.long_ms,
            "drag-interaction" => self.drag_ms,
            _ => self.default_ms,
        };
        Duration::from_millis(millis)
    }
}

/// 消息上限（测试可注入更小值，避免分配 8 MB）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WireLimits {
    /// 单行上限。
    pub max_message_bytes: usize,
}

impl Default for WireLimits {
    fn default() -> Self {
        Self {
            max_message_bytes: MAX_MESSAGE_BYTES,
        }
    }
}

/// 当前运行器应使用的目标 triple（与 `apps/desktop/main/index.ts:314` 一致）。
pub const fn runtime_triple() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "aarch64-pc-windows-gnullvm"
    } else {
        "x86_64-pc-windows-gnullvm"
    }
}

/// 定位运行器：`TOO_DESKTOP_RUNTIME` → 打包 → 开发。
pub fn runtime_path() -> Option<PathBuf> {
    runtime_path_for(
        &current_exe(),
        std::env::var_os(ENV_RUNTIME).as_deref(),
        repo_root().as_deref(),
        runtime_triple(),
    )
}

/// [`runtime_path`] 的可注入版本（路径解析单测用）。
pub(crate) fn runtime_path_for(
    exe: &Path,
    env_override: Option<&std::ffi::OsStr>,
    repo: Option<&Path>,
    triple: &str,
) -> Option<PathBuf> {
    // `TOO_DESKTOP_RUNTIME` 直接生效（不校验存在性；缺失时 `open` 报找不到）。
    if let Some(raw) = env_override.filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(raw));
    }
    runtime_candidates(exe, None, repo, triple)
        .into_iter()
        .find(|path| path.is_file())
}

/// 候选路径（按优先级；纯路径计算，不碰文件系统）。
///
/// 存在性测试不创建 `.exe` 文件：部分安全软件会隔离测试进程写出的可执行文件
/// （见 `logic/core.rs` 的同款说明），所以用纯候选表 + 环境覆盖验证优先级。
pub(crate) fn runtime_candidates(
    exe: &Path,
    env_override: Option<&std::ffi::OsStr>,
    repo: Option<&Path>,
    triple: &str,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(raw) = env_override.filter(|value| !value.is_empty()) {
        candidates.push(PathBuf::from(raw));
        return candidates;
    }
    let name = "too-desktop-runtime.exe";
    if let Some(dir) = exe.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        // electron-builder extraResources → <exeDir>/resources/native/too-desktop-runtime.exe；
        // 独立发行版 → <exeDir>/native/too-desktop-runtime.exe。
        candidates.push(dir.join("native").join(name));
        candidates.push(dir.join("resources").join("native").join(name));
        for ancestor in dir.ancestors().skip(1).take(8) {
            candidates.push(
                ancestor
                    .join("native")
                    .join("desktop-runtime")
                    .join("target")
                    .join(triple)
                    .join("release")
                    .join(name),
            );
        }
    }
    if let Some(root) = repo {
        candidates.push(
            root.join("native")
                .join("desktop-runtime")
                .join("target")
                .join(triple)
                .join("release")
                .join(name),
        );
        // 开发机直接 `cargo build --release` 时没有 triple 子目录。
        candidates.push(
            root.join("native")
                .join("desktop-runtime")
                .join("target")
                .join("release")
                .join(name),
        );
    }
    candidates
}

/// 原生服务端错误码 → 用户文案（`native.ts:80` 逐字）。
pub fn map_native_error(error: &str) -> StoreError {
    let message = if error == "desktop_input_unavailable" {
        "桌面操作拦截未能启动，演出没有开始。"
    } else if error.starts_with("guardian_unavailable") {
        "桌面恢复守护进程未能启动，演出没有开始。"
    } else if error == "wallpaper_layer_unavailable" {
        "未找到可用的 Windows 桌面壁纸层，演出没有开始。"
    } else if error.starts_with("surface_") {
        "演出画面无法挂载到桌面，演出没有开始。"
    } else if error == "desktop_unavailable" {
        "当前不在可交互的 Windows 桌面，演出没有开始。"
    } else if error == "desktop_icons_unavailable" {
        "未找到桌面图标，请等待 Windows 资源管理器就绪后重试。"
    } else {
        error
    };
    StoreError::new("execution_failed", message)
}

/// 取消/关闭后仍有请求在等待时的错误。
fn pending_error(message: &str) -> StoreError {
    StoreError::new("execution_failed", message)
}

#[derive(Debug, Clone)]
enum ReadyState {
    Waiting,
    Ready,
    Failed(StoreError),
}

struct Inner {
    pending: Mutex<HashMap<String, SyncSender<Result<Value, StoreError>>>>,
    events: Mutex<VecDeque<NativeEvent>>,
    events_cv: Condvar,
    ready: Mutex<ReadyState>,
    ready_cv: Condvar,
    journal: Mutex<Option<PathBuf>>,
    ended: AtomicBool,
    close_reason: Mutex<Option<String>>,
    stderr: Mutex<Vec<u8>>,
    input: Mutex<Option<Box<dyn Write + Send>>>,
    closing: AtomicBool,
    limits: WireLimits,
    timeouts: Timeouts,
}

impl Inner {
    fn new(limits: WireLimits, timeouts: Timeouts) -> Self {
        Self {
            pending: Mutex::new(HashMap::new()),
            events: Mutex::new(VecDeque::new()),
            events_cv: Condvar::new(),
            ready: Mutex::new(ReadyState::Waiting),
            ready_cv: Condvar::new(),
            journal: Mutex::new(None),
            ended: AtomicBool::new(false),
            close_reason: Mutex::new(None),
            stderr: Mutex::new(Vec::new()),
            input: Mutex::new(None),
            closing: AtomicBool::new(false),
            limits,
            timeouts,
        }
    }

    fn push_event(&self, event: NativeEvent) {
        if let Ok(mut events) = self.events.lock() {
            events.push_back(event);
            self.events_cv.notify_all();
        }
    }

    fn fail_ready(&self, error: StoreError) {
        if let Ok(mut ready) = self.ready.lock() {
            if matches!(*ready, ReadyState::Waiting) {
                *ready = ReadyState::Failed(error);
                self.ready_cv.notify_all();
            }
        }
    }

    fn mark_ready(&self) {
        if let Ok(mut ready) = self.ready.lock() {
            if matches!(*ready, ReadyState::Waiting) {
                *ready = ReadyState::Ready;
                self.ready_cv.notify_all();
            }
        }
    }

    fn fault(&self, message: &str) {
        self.fail_ready(StoreError::new(CODE_BACKEND_UNAVAILABLE, message));
        self.push_event(NativeEvent::Fault {
            message: message.to_string(),
        });
    }

    /// 连接结束：唤醒就绪等待、拒绝所有在途请求、广播 `closed`。
    fn disconnect(&self, message: String) {
        if self.ended.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Ok(mut reason) = self.close_reason.lock() {
            *reason = Some(message.clone());
        }
        self.fail_ready(StoreError::new(CODE_BACKEND_UNAVAILABLE, MSG_EARLY_EXIT));
        let pending = self
            .pending
            .lock()
            .map(|mut pending| {
                pending
                    .drain()
                    .map(|(_, sender)| sender)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for sender in pending {
            let _ = sender.send(Err(pending_error(&message)));
        }
        self.push_event(NativeEvent::Closed { reason: message });
    }

    fn journal_path(&self) -> Option<PathBuf> {
        self.journal.lock().ok().and_then(|journal| journal.clone())
    }
}

/// 解析结果。
#[derive(Debug, Clone, PartialEq)]
enum Parsed {
    /// `v != 1` / 未知结构：忽略（`native.ts:72`）。
    Ignored,
    /// 事件行。
    Event(NativeEvent),
    /// 请求响应。
    Reply {
        id: String,
        result: Result<Value, String>,
    },
}

/// 解析一行（纯函数；测试可注入更小上限）。
fn parse_line(line: &str, limit: usize) -> Result<Parsed, ()> {
    if line.len() > limit {
        return Err(());
    }
    let message: Value = serde_json::from_str(line).map_err(|_| ())?;
    let Value::Object(object) = message else {
        return Err(());
    };
    if object.get("v").and_then(Value::as_u64) != Some(1) {
        return Ok(Parsed::Ignored);
    }
    if let Some(event) = object.get("event").and_then(Value::as_str) {
        // 只认识运行器公开的 4 种事件；未知事件与 TS 一样忽略（不能当成协议故障）。
        return Ok(match event {
            "ready" | "journal" | "restored" | "action" => {
                Parsed::Event(parse_event(event, &object))
            }
            _ => Parsed::Ignored,
        });
    }
    let Some(id) = object.get("id").and_then(Value::as_str) else {
        return Ok(Parsed::Ignored);
    };
    let result = if object.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(object.get("data").cloned().unwrap_or(Value::Null))
    } else {
        Err(object
            .get("error")
            .map(|value| match value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default())
    };
    Ok(Parsed::Reply {
        id: id.to_string(),
        result,
    })
}

fn parse_event(event: &str, object: &Map<String, Value>) -> NativeEvent {
    match event {
        "ready" => NativeEvent::Ready {
            icons_available: object
                .get("iconsAvailable")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        },
        "journal" => NativeEvent::Journal {
            path: PathBuf::from(object.get("path").and_then(Value::as_str).unwrap_or("")),
        },
        "restored" => NativeEvent::Restored {
            reason: object
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            errors: object
                .get("errors")
                .and_then(Value::as_array)
                .map(|errors| {
                    errors
                        .iter()
                        .map(|error| match error {
                            Value::String(text) => text.clone(),
                            other => other.to_string(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        },
        "action" => NativeEvent::Action {
            id: object
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            at_ms: object.get("atMs").and_then(Value::as_u64).unwrap_or(0),
        },
        _ => NativeEvent::Fault {
            message: MSG_INVALID_MESSAGE.to_string(),
        },
    }
}
/// 一条原生命令连接（stdio）。
pub struct NativeClient {
    executable: PathBuf,
    inner: Arc<Inner>,
    child: Option<Arc<Mutex<Child>>>,
}

impl NativeClient {
    /// 按 [`runtime_path`] 定位并启动；等待 `ready`（5 s）。
    pub fn open() -> Result<Self, StoreError> {
        let executable = runtime_path()
            .ok_or_else(|| StoreError::new(CODE_BACKEND_UNAVAILABLE, MSG_RUNTIME_MISSING))?;
        Self::open_exe(&executable)
    }

    /// 从指定 exe 启动（测试/诊断）。
    pub fn open_exe(executable: &Path) -> Result<Self, StoreError> {
        if !executable.is_file() {
            return Err(StoreError::new(
                CODE_BACKEND_UNAVAILABLE,
                MSG_RUNTIME_MISSING,
            ));
        }
        Self::open_exe_with_limits(executable, WireLimits::default(), Timeouts::default())
    }

    fn open_exe_with_limits(
        executable: &Path,
        limits: WireLimits,
        timeouts: Timeouts,
    ) -> Result<Self, StoreError> {
        let inner = Arc::new(Inner::new(limits, timeouts));
        let mut command = Command::new(executable);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            /// `CREATE_NO_WINDOW`：不弹控制台窗口（`native.ts:30` 的 `windowsHide`）。
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn().map_err(|error| {
            StoreError::new(
                CODE_BACKEND_UNAVAILABLE,
                format!("无法启动桌面交互运行器：{error}"),
            )
        })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| StoreError::new(CODE_BACKEND_UNAVAILABLE, "原生运行器没有标准输出"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| StoreError::new(CODE_BACKEND_UNAVAILABLE, "原生运行器没有错误输出"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| StoreError::new(CODE_BACKEND_UNAVAILABLE, "原生运行器没有标准输入"))?;
        if let Ok(mut input) = inner.input.lock() {
            *input = Some(Box::new(stdin));
        }
        spawn_stderr(inner.clone(), stderr);
        spawn_reader(inner.clone(), stdout);
        let child = Arc::new(Mutex::new(child));
        spawn_reaper(inner.clone(), child.clone());
        let client = Self {
            executable: executable.to_path_buf(),
            inner,
            child: Some(child),
        };
        if let Err(error) = client.wait_ready(Duration::from_millis(READY_TIMEOUT_MS)) {
            client.close();
            return Err(error);
        }
        Ok(client)
    }

    /// 当前连接使用的 exe。
    pub fn executable(&self) -> &Path {
        &self.executable
    }

    /// 等待就绪（测试可传更短超时）。
    fn wait_ready(&self, timeout: Duration) -> Result<(), StoreError> {
        let deadline = Instant::now() + timeout;
        let mut ready = self
            .inner
            .ready
            .lock()
            .map_err(|_| StoreError::new(CODE_BACKEND_UNAVAILABLE, MSG_READY_TIMEOUT))?;
        loop {
            match &*ready {
                ReadyState::Ready => return Ok(()),
                ReadyState::Failed(error) => return Err(error.clone()),
                ReadyState::Waiting => {}
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                let error = StoreError::new(CODE_BACKEND_UNAVAILABLE, MSG_READY_TIMEOUT);
                *ready = ReadyState::Failed(error.clone());
                drop(ready);
                self.inner.push_event(NativeEvent::Fault {
                    message: MSG_READY_TIMEOUT.to_string(),
                });
                return Err(error);
            }
            let (guard, _) = self
                .inner
                .ready_cv
                .wait_timeout(ready, remaining)
                .map_err(|_| StoreError::new(CODE_BACKEND_UNAVAILABLE, MSG_READY_TIMEOUT))?;
            ready = guard;
        }
    }

    /// 发送请求并等待响应（超时按 [`Timeouts`]）。
    pub fn request(&self, kind: &str, fields: Value) -> Result<Value, StoreError> {
        let timeout = self.inner.timeouts.for_type(kind);
        self.request_with_timeout(kind, fields, timeout)
    }

    fn request_with_timeout(
        &self,
        kind: &str,
        fields: Value,
        timeout: Duration,
    ) -> Result<Value, StoreError> {
        if self.inner.ended.load(Ordering::SeqCst) {
            return Err(pending_error(
                &self
                    .inner
                    .close_reason
                    .lock()
                    .ok()
                    .and_then(|reason| reason.clone())
                    .unwrap_or_else(|| "原生运行器连接已关闭".to_string()),
            ));
        }
        let id = Uuid::new_v4().to_string();
        let (sender, receiver) = sync_channel(1);
        if let Ok(mut pending) = self.inner.pending.lock() {
            pending.insert(id.clone(), sender);
        }
        let mut message = match fields {
            Value::Object(object) => object,
            other => {
                let mut object = Map::new();
                object.insert("value".to_string(), other);
                object
            }
        };
        message.insert("id".to_string(), Value::String(id.clone()));
        message.insert("type".to_string(), Value::String(kind.to_string()));
        self.write_line(&message);
        match receiver.recv_timeout(timeout) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => {
                if let Ok(mut pending) = self.inner.pending.lock() {
                    pending.remove(&id);
                }
                Err(StoreError::new("timeout", format!("原生命令超时：{kind}")))
            }
            Err(RecvTimeoutError::Disconnected) => {
                if let Ok(mut pending) = self.inner.pending.lock() {
                    pending.remove(&id);
                }
                Err(pending_error("原生运行器连接已关闭"))
            }
        }
    }

    /// 单向消息（不等待响应）。
    pub fn send(&self, kind: &str, fields: Value) {
        let mut message = match fields {
            Value::Object(object) => object,
            other => {
                let mut object = Map::new();
                object.insert("value".to_string(), other);
                object
            }
        };
        message.insert("type".to_string(), Value::String(kind.to_string()));
        self.write_line(&message);
    }

    fn write_line(&self, message: &Map<String, Value>) {
        let Ok(mut line) = serde_json::to_string(&Value::Object({
            let mut object = message.clone();
            object.insert("v".to_string(), Value::from(1));
            object
        })) else {
            return;
        };
        line.push('\n');
        if let Ok(mut input) = self.inner.input.lock() {
            if let Some(writer) = input.as_mut() {
                let _ = writer.write_all(line.as_bytes());
                let _ = writer.flush();
            }
        }
    }

    /// 取走到达的事件。
    pub fn take_events(&self) -> Vec<NativeEvent> {
        self.inner
            .events
            .lock()
            .map(|mut events| events.drain(..).collect())
            .unwrap_or_default()
    }

    /// 等待 `restored`（或连接关闭）。
    pub fn wait_restored(&self, timeout_ms: u64) -> Option<RestoreReport> {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let mut events = self.inner.events.lock().ok()?;
        loop {
            if let Some(index) = events.iter().position(|event| {
                matches!(
                    event,
                    NativeEvent::Restored { .. } | NativeEvent::Closed { .. }
                )
            }) {
                return match events.remove(index) {
                    Some(NativeEvent::Restored { reason, errors }) => {
                        Some(RestoreReport { reason, errors })
                    }
                    _ => None,
                };
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            let (guard, _) = self.inner.events_cv.wait_timeout(events, remaining).ok()?;
            events = guard;
        }
    }

    /// 等待状态日志被清理（`native.ts:111-118`：最多 35 s）。
    pub fn wait_for_recovery(&self, timeout_ms: u64) -> bool {
        let Some(journal) = self.inner.journal_path() else {
            return true;
        };
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while journal.exists() {
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(RECOVERY_POLL_MS));
        }
        true
    }

    /// 结束连接；幂等。
    pub fn close(&self) {
        if self.inner.closing.swap(true, Ordering::SeqCst) {
            return;
        }
        let input = self
            .inner
            .input
            .lock()
            .ok()
            .and_then(|mut input| input.take());
        drop(input);
        let Some(child) = &self.child else {
            self.inner.disconnect(MSG_PREPARE_CANCELLED.to_string());
            return;
        };
        let deadline = Instant::now() + Duration::from_millis(CLOSE_GRACE_MS);
        loop {
            let status = child
                .lock()
                .ok()
                .and_then(|mut child| child.try_wait().ok().flatten());
            if let Some(status) = status {
                self.inner
                    .disconnect(exited_message(status.code(), &self.stderr_tail()));
                return;
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        let status = child.lock().ok().and_then(|mut child| {
            let _ = child.kill();
            child.wait().ok()
        });
        self.inner.disconnect(exited_message(
            status.and_then(|status| status.code()),
            &self.stderr_tail(),
        ));
    }

    fn stderr_tail(&self) -> String {
        let bytes = self
            .inner
            .stderr
            .lock()
            .map(|stderr| stderr.clone())
            .unwrap_or_default();
        let start = bytes.len().saturating_sub(STDERR_TAIL_BYTES);
        String::from_utf8_lossy(&bytes[start..]).into_owned()
    }

    /// 是否已断开（`native.ts` 的 `closed` 事件）。
    pub fn is_closed(&self) -> bool {
        self.inner.ended.load(Ordering::SeqCst)
    }

    /// 断开原因。
    pub fn closed_reason(&self) -> Option<String> {
        self.inner
            .close_reason
            .lock()
            .ok()
            .and_then(|reason| reason.clone())
    }

    /// 测试/诊断：事件列表长度。
    pub fn pending_event_count(&self) -> usize {
        self.inner
            .events
            .lock()
            .map(|events| events.len())
            .unwrap_or(0)
    }
}

impl Drop for NativeClient {
    fn drop(&mut self) {
        self.close();
    }
}

impl NativePort for NativeClient {
    fn request(&mut self, kind: &str, fields: Value) -> Result<Value, StoreError> {
        NativeClient::request(self, kind, fields)
    }

    fn send(&mut self, kind: &str, fields: Value) {
        NativeClient::send(self, kind, fields);
    }

    fn drain_events(&mut self) -> Vec<NativeEvent> {
        self.take_events()
    }

    fn wait_restored(&mut self, timeout_ms: u64) -> Option<RestoreReport> {
        NativeClient::wait_restored(self, timeout_ms)
    }

    fn wait_for_recovery(&mut self, timeout_ms: u64) -> bool {
        NativeClient::wait_for_recovery(self, timeout_ms)
    }

    fn close(&mut self) {
        NativeClient::close(self);
    }

    fn is_closed(&self) -> bool {
        NativeClient::is_closed(self)
    }

    fn closed_reason(&self) -> Option<String> {
        NativeClient::closed_reason(self)
    }
}

/// 原生运行器工厂：按 [`runtime_path`] 定位；每次 `open` 建立一条新连接。
pub struct NativeClientFactory {
    executable: Option<PathBuf>,
}

impl NativeClientFactory {
    /// 立即解析路径（缺失时 `open` 返回 `找不到桌面交互运行器`）。
    pub fn discover() -> Self {
        Self {
            executable: runtime_path(),
        }
    }

    /// 指定 exe。
    pub fn with_executable(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: Some(executable.into()),
        }
    }

    /// 解析到的 exe（诊断）。
    pub fn executable(&self) -> Option<&Path> {
        self.executable.as_deref()
    }
}

impl NativeFactory for NativeClientFactory {
    fn open(&mut self) -> Result<Box<dyn NativePort>, StoreError> {
        let executable = self
            .executable
            .clone()
            .ok_or_else(|| StoreError::new(CODE_BACKEND_UNAVAILABLE, MSG_RUNTIME_MISSING))?;
        Ok(Box::new(NativeClient::open_exe(&executable)?))
    }
}

fn spawn_reader(inner: Arc<Inner>, stdout: std::process::ChildStdout) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = Vec::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) => break,
                Ok(_) => {
                    let text = String::from_utf8_lossy(&line);
                    handle_line(&inner, text.trim_end_matches(['\r', '\n']));
                }
                Err(_) => break,
            }
        }
    })
}

fn spawn_stderr(inner: Arc<Inner>, mut stderr: std::process::ChildStderr) {
    thread::spawn(move || {
        let mut buffer = [0u8; 4096];
        loop {
            match stderr.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    if let Ok(mut tail) = inner.stderr.lock() {
                        tail.extend_from_slice(&buffer[..count]);
                        if tail.len() > STDERR_TAIL_BYTES * 2 {
                            let start = tail.len() - STDERR_TAIL_BYTES;
                            tail.drain(..start);
                        }
                    }
                }
                Err(_) => break,
            }
        }
    });
}

fn spawn_reaper(inner: Arc<Inner>, child: Arc<Mutex<Child>>) -> thread::JoinHandle<()> {
    thread::spawn(move || loop {
        let status = child
            .lock()
            .ok()
            .and_then(|mut child| child.try_wait().ok().flatten());
        match status {
            Some(status) => {
                let diagnostic = {
                    let bytes = inner
                        .stderr
                        .lock()
                        .map(|stderr| stderr.clone())
                        .unwrap_or_default();
                    let start = bytes.len().saturating_sub(STDERR_TAIL_BYTES);
                    String::from_utf8_lossy(&bytes[start..]).into_owned()
                };
                inner.disconnect(exited_message(status.code(), &diagnostic));
                break;
            }
            None => thread::sleep(Duration::from_millis(25)),
        }
    })
}

/// 处理一行并分发（纯同步；测试直接调用）。
fn handle_line(inner: &Arc<Inner>, line: &str) {
    let parsed = match parse_line(line, inner.limits.max_message_bytes) {
        Ok(parsed) => parsed,
        Err(()) => {
            inner.fault(MSG_INVALID_MESSAGE);
            return;
        }
    };
    match parsed {
        Parsed::Ignored => {}
        Parsed::Event(event) => match &event {
            NativeEvent::Ready { .. } => {
                inner.mark_ready();
                inner.push_event(event);
            }
            NativeEvent::Journal { path } => {
                if let Ok(mut journal) = inner.journal.lock() {
                    *journal = Some(path.clone());
                }
                inner.push_event(event);
            }
            _ => inner.push_event(event),
        },
        Parsed::Reply { id, result } => {
            let sender = inner
                .pending
                .lock()
                .ok()
                .and_then(|mut pending| pending.remove(&id));
            if let Some(sender) = sender {
                let _ = sender.send(match result {
                    Ok(data) => Ok(data),
                    Err(error) => Err(map_native_error(&error)),
                });
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex;

    #[derive(Clone)]
    struct SharedSink(Arc<Mutex<Vec<u8>>>);

    impl Write for SharedSink {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buffer);
            Ok(buffer.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn test_client(limits: WireLimits, timeouts: Timeouts) -> (NativeClient, Arc<Mutex<Vec<u8>>>) {
        let sink = Arc::new(Mutex::new(Vec::new()));
        let inner = Arc::new(Inner::new(limits, timeouts));
        if let Ok(mut input) = inner.input.lock() {
            *input = Some(Box::new(SharedSink(sink.clone())));
        }
        let client = NativeClient {
            executable: PathBuf::new(),
            inner,
            child: None,
        };
        (client, sink)
    }

    fn written(sink: &Arc<Mutex<Vec<u8>>>) -> String {
        String::from_utf8_lossy(&sink.lock().unwrap()).into_owned()
    }

    #[test]
    fn runtime_candidates_follow_env_packaged_and_development_order() {
        let exe = Path::new("C:/install/TooDesktop/too-desktop-egui.exe");
        let repo = Path::new("C:/repo");
        let named = runtime_candidates(exe, None, Some(repo), "x86_64-pc-windows-gnullvm");
        assert_eq!(
            named[0],
            PathBuf::from("C:/install/TooDesktop/native/too-desktop-runtime.exe")
        );
        assert_eq!(
            named[1],
            PathBuf::from("C:/install/TooDesktop/resources/native/too-desktop-runtime.exe")
        );
        assert!(named.contains(&PathBuf::from(
            "C:/repo/native/desktop-runtime/target/x86_64-pc-windows-gnullvm/release/too-desktop-runtime.exe"
        )));
        assert!(named.contains(&PathBuf::from(
            "C:/repo/native/desktop-runtime/target/release/too-desktop-runtime.exe"
        )));
        // 开发 exe：祖先目录也能找到仓库构建产物。
        let dev_exe = Path::new("C:/repo/apps/desktop-egui/target/debug/too-desktop-egui.exe");
        let dev = runtime_candidates(dev_exe, None, Some(repo), "x86_64-pc-windows-gnullvm");
        assert!(dev.iter().any(|path| path.ends_with(
            Path::new("native/desktop-runtime/target/x86_64-pc-windows-gnullvm/release/too-desktop-runtime.exe")
        )));
        // 环境覆盖是唯一候选（直接生效，不校验存在性）。
        let env = runtime_candidates(
            exe,
            Some(std::ffi::OsStr::new("D:/custom/runtime.exe")),
            Some(repo),
            "x86_64-pc-windows-gnullvm",
        );
        assert_eq!(env, vec![PathBuf::from("D:/custom/runtime.exe")]);
        assert_eq!(
            runtime_path_for(
                exe,
                Some(std::ffi::OsStr::new("D:/custom/runtime.exe")),
                Some(repo),
                "x86_64-pc-windows-gnullvm"
            ),
            Some(PathBuf::from("D:/custom/runtime.exe"))
        );
    }

    #[test]
    fn request_timeouts_match_ts_values() {
        let timeouts = Timeouts::default();
        assert_eq!(
            timeouts.for_type("desktop-layout"),
            Duration::from_millis(15_000)
        );
        assert_eq!(timeouts.for_type("start"), Duration::from_millis(15_000));
        assert_eq!(
            timeouts.for_type("drag-interaction"),
            Duration::from_millis(130_000)
        );
        assert_eq!(timeouts.for_type("probe"), Duration::from_millis(4_000));
        assert_eq!(timeouts.for_type("heartbeat"), Duration::from_millis(4_000));
    }

    #[test]
    fn protocol_parses_ready_journal_restored_and_actions() {
        let (client, _) = test_client(WireLimits::default(), Timeouts::default());
        handle_line(
            &client.inner,
            r#"{"v":1,"event":"ready","pid":42,"iconsAvailable":true}"#,
        );
        handle_line(
            &client.inner,
            r#"{"v":1,"event":"journal","path":"C:/Temp/too-desktop-event-1.json"}"#,
        );
        handle_line(
            &client.inner,
            r#"{"v":1,"event":"restored","reason":"completed","errors":[]}"#,
        );
        handle_line(
            &client.inner,
            r#"{"v":1,"event":"action","id":"a1","atMs":120}"#,
        );
        let events = client.take_events();
        assert_eq!(
            events[0],
            NativeEvent::Ready {
                icons_available: true
            }
        );
        assert_eq!(
            events[1],
            NativeEvent::Journal {
                path: PathBuf::from("C:/Temp/too-desktop-event-1.json")
            }
        );
        assert_eq!(
            events[2],
            NativeEvent::Restored {
                reason: "completed".to_string(),
                errors: vec![]
            }
        );
        assert_eq!(
            events[3],
            NativeEvent::Action {
                id: "a1".to_string(),
                at_ms: 120
            }
        );
        assert!(client.wait_for_recovery(0), "日志不存在 → 立即恢复成功");
    }

    #[test]
    fn invalid_and_oversized_lines_emit_fault_with_exact_text() {
        let (client, _) = test_client(
            WireLimits {
                max_message_bytes: 32,
            },
            Timeouts::default(),
        );
        handle_line(&client.inner, "not json");
        let events = client.take_events();
        assert_eq!(
            events,
            vec![NativeEvent::Fault {
                message: MSG_INVALID_MESSAGE.to_string()
            }]
        );
        handle_line(&client.inner, &"x".repeat(33));
        let events = client.take_events();
        assert_eq!(
            events,
            vec![NativeEvent::Fault {
                message: MSG_INVALID_MESSAGE.to_string()
            }]
        );
        // v != 1 / 未知结构忽略，不产生事件。
        handle_line(&client.inner, r#"{"v":2,"event":"ready"}"#);
        handle_line(&client.inner, r#"{"v":1,"hello":"world"}"#);
        assert!(client.take_events().is_empty());
    }

    #[test]
    fn ready_timeout_reports_backend_unavailable_and_ts_text() {
        let (client, _) = test_client(WireLimits::default(), Timeouts::default());
        let error = client
            .wait_ready(Duration::from_millis(5))
            .expect_err("没有 ready 必须超时");
        assert_eq!(error.code, "backend_unavailable");
        assert_eq!(error.message, MSG_READY_TIMEOUT);
        assert_eq!(MSG_READY_TIMEOUT, "原生运行器启动超时");
        // 超时也会留下 fault 事件（与 TS `emit('fault')` 一致）。
        assert!(client.take_events().iter().any(|event| matches!(
            event,
            NativeEvent::Fault { message } if message == MSG_READY_TIMEOUT
        )));
    }

    #[test]
    fn server_errors_map_to_verbatim_messages() {
        let cases = [
            (
                "desktop_input_unavailable",
                "桌面操作拦截未能启动，演出没有开始。",
            ),
            (
                "guardian_unavailable:startup_timeout",
                "桌面恢复守护进程未能启动，演出没有开始。",
            ),
            (
                "wallpaper_layer_unavailable",
                "未找到可用的 Windows 桌面壁纸层，演出没有开始。",
            ),
            (
                "surface_attach_failed",
                "演出画面无法挂载到桌面，演出没有开始。",
            ),
            (
                "desktop_unavailable",
                "当前不在可交互的 Windows 桌面，演出没有开始。",
            ),
            (
                "desktop_icons_unavailable",
                "未找到桌面图标，请等待 Windows 资源管理器就绪后重试。",
            ),
            ("unknown_command", "unknown_command"),
        ];
        for (input, expected) in cases {
            let error = map_native_error(input);
            assert_eq!(error.code, "execution_failed");
            assert_eq!(error.message, expected);
        }
    }

    #[test]
    fn request_resolves_data_and_rejects_server_error() {
        // 成功响应。
        let (client, sink) = test_client(WireLimits::default(), Timeouts::default());
        let inner = client.inner.clone();
        let responder = thread::spawn(move || client.request("probe", json!({})));
        wait_for_written(&sink, "\"type\":\"probe\"");
        let id = last_request_id(&sink);
        handle_line(
            &inner,
            &format!(r#"{{"v":1,"id":"{id}","ok":true,"data":{{"desktopActive":true}}}}"#),
        );
        let value = responder.join().unwrap().unwrap();
        assert_eq!(value["desktopActive"], true);

        // 服务端错误 → AppError(execution_failed, 中文文案)。
        let (client, sink) = test_client(WireLimits::default(), Timeouts::default());
        let inner = client.inner.clone();
        let responder = thread::spawn(move || client.request("start", json!({"spec": {}})));
        wait_for_written(&sink, "\"type\":\"start\"");
        let id = last_request_id(&sink);
        handle_line(
            &inner,
            &format!(r#"{{"v":1,"id":"{id}","ok":false,"error":"desktop_unavailable"}}"#),
        );
        let error = responder.join().unwrap().unwrap_err();
        assert_eq!(error.code, "execution_failed");
        assert_eq!(
            error.message,
            "当前不在可交互的 Windows 桌面，演出没有开始。"
        );
    }

    #[test]
    fn request_timeout_uses_type_name_and_removes_pending() {
        let (client, sink) = test_client(
            WireLimits::default(),
            Timeouts {
                long_ms: 10,
                drag_ms: 10,
                default_ms: 10,
            },
        );
        let error = client
            .request_with_timeout("probe", json!({}), Duration::from_millis(10))
            .unwrap_err();
        assert_eq!(error.code, "timeout");
        assert_eq!(error.message, "原生命令超时：probe");
        assert!(last_request_id(&sink).len() == 36, "请求带 UUID id");
        assert!(client.inner.pending.lock().unwrap().is_empty());
    }

    #[test]
    fn disconnect_rejects_pending_with_exit_message() {
        let (client, sink) = test_client(WireLimits::default(), Timeouts::default());
        let inner = client.inner.clone();
        let responder = thread::spawn(move || client.request("probe", json!({})));
        wait_for_written(&sink, "\"type\":\"probe\"");
        inner.disconnect("原生运行器已退出 (7) boom".to_string());
        let error = responder.join().unwrap().unwrap_err();
        assert_eq!(error.code, "execution_failed");
        assert_eq!(error.message, "原生运行器已退出 (7) boom");
        assert!(inner.ended.load(Ordering::SeqCst));
        assert_eq!(
            inner.close_reason.lock().unwrap().clone(),
            Some("原生运行器已退出 (7) boom".to_string())
        );
    }

    #[test]
    fn restored_event_is_consumed_by_wait_restored() {
        let (client, _) = test_client(WireLimits::default(), Timeouts::default());
        handle_line(
            &client.inner,
            r#"{"v":1,"event":"restored","reason":"completed","errors":[]}"#,
        );
        let report = client.wait_restored(50).expect("应收到 restored");
        assert_eq!(report.reason, "completed");
        assert!(report.errors.is_empty());
        // 已消费：再等不会重复返回。
        assert!(client.wait_restored(10).is_none());
    }

    #[test]
    fn close_without_child_is_idempotent_and_records_reason() {
        let (client, _) = test_client(WireLimits::default(), Timeouts::default());
        client.close();
        client.close();
        assert!(client.is_closed());
        assert_eq!(
            client.closed_reason().as_deref(),
            Some(MSG_PREPARE_CANCELLED)
        );
    }

    #[test]
    fn exited_message_matches_ts_template() {
        assert_eq!(exited_message(Some(0), ""), "原生运行器已退出 (0) ");
        assert_eq!(exited_message(None, "x"), "原生运行器已退出 (null) x");
    }

    fn wait_for_written(sink: &Arc<Mutex<Vec<u8>>>, needle: &str) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if written(sink).contains(needle) {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("请求没有写出：{needle}");
    }

    fn last_request_id(sink: &Arc<Mutex<Vec<u8>>>) -> String {
        let text = written(sink);
        let line = text.lines().last().expect("至少一行");
        let value: Value = serde_json::from_str(line).expect("JSON line");
        value
            .get("id")
            .and_then(Value::as_str)
            .expect("请求 id")
            .to_string()
    }

    /// 手工验证用例（默认不跑）：
    ///
    /// ```powershell
    /// cd apps/desktop-egui
    /// $env:TOO_DESKTOP_RUNTIME='..\..\native\desktop-runtime\target\x86_64-pc-windows-gnullvm\release\too-desktop-runtime.exe'
    /// cargo test --lib real_runtime_starts_probes_and_closes -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore = "会启动真实 too-desktop-runtime.exe；手工验证记录见 docs/p4a-native-playback-report.md"]
    fn real_runtime_starts_probes_and_closes() {
        // CI/无运行器的机器上跳过而不是失败：该用例验证真实链路，需要先构建
        // native/desktop-runtime 或显式设置 TOO_DESKTOP_RUNTIME。
        let Some(executable) = runtime_path().or_else(|| {
            let candidate = Path::new(env!("CARGO_MANIFEST_DIR")).join(
                "../../native/desktop-runtime/target/x86_64-pc-windows-gnullvm/release/too-desktop-runtime.exe",
            );
            candidate.is_file().then_some(candidate)
        }) else {
            eprintln!("跳过：未找到真实运行器（请先构建 native/desktop-runtime）");
            return;
        };
        eprintln!("runtime = {}", executable.display());
        let client = NativeClient::open_exe(&executable).expect("启动原生运行器");
        eprintln!("events = {:?}", client.take_events());
        let probe = client.request("probe", json!({})).expect("probe 成功");
        eprintln!("probe = {probe}");
        assert!(probe.get("desktopActive").is_some(), "probe 返回桌面状态");
        assert!(probe.get("virtualDesktop").is_some(), "probe 返回虚拟桌面");
        client.close();
        assert!(client.is_closed(), "关闭后连接必须标记为已结束");
        assert!(
            client.closed_reason().is_some(),
            "关闭后应有退出文案：{:?}",
            client.closed_reason()
        );
        eprintln!("closed = {:?}", client.closed_reason());
    }
}

