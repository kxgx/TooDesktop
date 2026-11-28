//! 助手 Node 侧车客户端（P7）：`packages/agent/client.ts` 的 Rust 版。
//!
//! 侧车是 Pi 宿主（`out/main/agent-host.js`，运行在 `.runtime/node/node.exe`）：
//! TS 用 `child_process.spawn(..., stdio: ['ignore','ignore','pipe','ipc'])` 建立
//! **Node IPC** 通道。Rust 不能直接用 Node 的 `ChildProcess`，因此在这里实现同一条线协议：
//!
//! - **传输**：Windows 双工命名管道；子进程把管道句柄当 stdout（`NODE_CHANNEL_FD=1`），
//!   因此需要 `FILE_FLAG_OVERLAPPED` 客户端句柄（libuv 的 IPC 管道断言；
//!   服务端句柄保持同步读，见 [`PipeLineReader`]）。
//! - **帧**：libuv 对 `ipc=1` 的管道在 Windows 上加 16 字节头
//!   `[flags u32][reserved u32][data_length u32][reserved u32]`（`uv__ipc_frame_header_t`，
//!   flags `0x01` = 有数据）。JSON 正文是 `JSON.stringify(message) + '\n'`，
//!   与 `lib/internal/child_process/serialization.js` 的 `json` 模式逐字节一致。
//! - **消息**（`contracts/assistant.ts:79` 的 `hostMessageSchema`）：只接受
//!   `v=1` / uuid `id` / 白名单 `type` / `sessionId`/`taskId` uuid / `data` 任意 / `error` ≤ 2000；
//!   未知字段拒绝（zod `.strict()`），解析失败时终止宿主（与 TS `child.kill()` 一致）。
//! - **请求**：`{v:1,id,type,sessionId,taskId?,data?}`，type ∈
//!   `control` / `native-tool` / `run` / `history` / `steer` / `fork`；`cancel` 只发不等回复。
//!   请求 id 用 uuid v4；默认单请求超时（Rust 侧护栏，TS 无）。
//! - **握手**：20 s 内必须收到 `ready`；`data.node`/`data.pi` 与 `config/agent-runtime.json`
//!   逐字段比较（失败文案同 TS）。ready 之前的 stderr 保留最后 8000 字符用于诊断。
//! - **关停**：`DisconnectNamedPipe` → 宿主收到 IPC `disconnect` 后自行退出（最多 3 s）→
//!   仍未退出则 `TerminateJobObject`；Job Object 开 `KILL_ON_JOB_CLOSE` 级联清理。
//! - **事件转发**：`reply` 之外的宿主消息（model/tool/text/user/phase/extension-*）进入有界
//!   事件队列，由上层 `assistant.events` / `agent_service` 取走；`ready`/`reply` 不进入队列。
//! - **RPC 应答（P8）**：宿主反向发来的 `model`/`tool`/`extension-ui` 请求需要父进程回
//!   `reply`（并可先发 `delta` 流式增量）。[`SidecarClient::reply`] /
//!   [`SidecarClient::send_delta`] 提供这条下行通道；上层 `logic::agent_service` 用它
//!   回传模型结果与工具执行结果。
//!
//! 默认 `cargo test` 不 spawn：协议/超时/错误映射用假管道；真实宿主链路是 `#[ignore]`
//! （`tests/p7_sidecar_api.rs`），缺少 `.runtime/node` 或宿主 JS 时跳过。

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::diagnostics::DiagnosticLevel;
use super::{current_exe, repo_root};

/// 覆盖 Node 路径（直接生效，不校验存在性）。
pub const ENV_NODE: &str = "TOO_AGENT_NODE";
/// 覆盖宿主 JS 路径。
pub const ENV_HOST: &str = "TOO_AGENT_HOST";
/// 宿主 JS 文件名（`electron.vite.config.ts` 的 `agent-host` 入口）。
pub const HOST_FILE: &str = "agent-host.js";
/// 助手数据目录（`apps/desktop/main/index.ts:400`：`join(dataDir,'assistant')`）。
pub const ASSISTANT_DIR: &str = "assistant";
/// 握手超时（`client.ts:30`：20 s）。
pub const STARTUP_TIMEOUT: Duration = Duration::from_secs(20);
/// 正常关闭等待宿主退出的上限（`client.ts:67`：3 s）。
pub const CLOSE_GRACE: Duration = Duration::from_secs(3);
/// 单请求默认超时（TS 无；Rust 侧护栏，避免命令线程永久挂起）。
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(600);
/// IPC 单条消息上限（`client.ts:36`：`JSON.stringify(raw).length > 24 MiB`）。
pub const MAX_MESSAGE_UTF16: usize = 24 * 1024 * 1024;
/// 事件队列上限（丢弃最旧的；上层应定期取走）。
pub const MAX_EVENT_QUEUE: usize = 1024;
/// ready 之前保留的 stderr 字符数（`client.ts:33`：`slice(-8000)`）。
pub const STDERR_TAIL_CHARS: usize = 8_000;
/// 帧正文上限（24 MiB 消息 + 换行/编码余量）。
pub const MAX_FRAME_BYTES: usize = MAX_MESSAGE_UTF16 + 1024;
/// 未按行结束的缓冲区上限（防止对端不发换行导致无限增长）。
pub const MAX_LINE_BYTES: usize = MAX_MESSAGE_UTF16 * 4;

/// `CREATE_NO_WINDOW`（无控制台窗口启动）。
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 内嵌的运行时版本（`config/agent-runtime.json`，与 TS `client.ts:7,41` 同源）。
const AGENT_RUNTIME_CONFIG: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../config/agent-runtime.json"
));

/// 侧车错误分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SidecarErrorKind {
    /// 缺少 node/宿主 JS。
    MissingComponent,
    /// 进程创建失败。
    Spawn,
    /// 20 s 内没有 ready。
    StartupTimeout,
    /// ready 前退出 / 意外退出。
    Exited,
    /// node/pi 版本不匹配。
    VersionMismatch,
    /// 按预期关闭。
    Closed,
    /// 请求超时。
    Timeout,
    /// 非法消息/帧。
    Protocol,
    /// 写入失败。
    Write,
    /// 宿主返回的业务错误（`message.error`）。
    Host,
}

impl SidecarErrorKind {
    /// 契约错误码（`Reply.code`）。
    pub const fn code(self) -> &'static str {
        match self {
            SidecarErrorKind::MissingComponent | SidecarErrorKind::Spawn => "unavailable",
            SidecarErrorKind::StartupTimeout | SidecarErrorKind::Timeout => "timeout",
            SidecarErrorKind::VersionMismatch => "version_mismatch",
            SidecarErrorKind::Closed => "closed",
            SidecarErrorKind::Exited => "interrupted",
            SidecarErrorKind::Protocol => "sidecar_error",
            SidecarErrorKind::Write => "sidecar_error",
            SidecarErrorKind::Host => "host_error",
        }
    }
}

/// 侧车错误（可直接转成 `Reply` 文案）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SidecarError {
    /// 分类。
    pub kind: SidecarErrorKind,
    /// 用户文案。
    pub message: String,
}

impl SidecarError {
    /// 构造。
    pub fn new(kind: SidecarErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    /// 契约错误码。
    pub fn code(&self) -> &'static str {
        self.kind.code()
    }

    /// 缺失组件（`client.ts:25` 逐字）。
    pub fn missing() -> Self {
        Self::new(
            SidecarErrorKind::MissingComponent,
            "助手运行组件缺失，请使用完整版本或运行 agent:prepare",
        )
    }

    /// 进程创建失败（`client.ts:34` 逐字）。
    pub fn spawn() -> Self {
        Self::new(SidecarErrorKind::Spawn, "助手进程启动失败，请复制诊断")
    }

    /// 握手超时（`client.ts:30` 逐字）。
    pub fn startup_timeout() -> Self {
        Self::new(
            SidecarErrorKind::StartupTimeout,
            "助手进程未就绪，请复制诊断",
        )
    }

    /// 版本不匹配（`client.ts:41` 逐字）。
    pub fn version_mismatch() -> Self {
        Self::new(
            SidecarErrorKind::VersionMismatch,
            "助手运行组件版本不匹配，请使用完整版本",
        )
    }

    /// 意外退出（`client.ts:49` 逐字）。
    pub fn exited() -> Self {
        Self::new(SidecarErrorKind::Exited, "助手进程意外退出，请复制诊断")
    }

    /// 中断未完成请求（`client.ts:52` 逐字）。
    pub fn interrupted() -> Self {
        Self::new(
            SidecarErrorKind::Exited,
            "助手进程中断，请核对已执行操作后继续",
        )
    }

    /// 按预期关闭（`AgentClosedError` 逐字）。
    pub fn closed() -> Self {
        Self::new(SidecarErrorKind::Closed, "助手已关闭")
    }

    /// 单请求超时。
    pub fn request_timeout(kind: RequestType) -> Self {
        Self::new(
            SidecarErrorKind::Timeout,
            format!("助手请求超时（{}）", kind.as_str()),
        )
    }

    /// 协议/会话解析失败（`host.ts:225` 的兜底文案）。
    pub fn protocol(message: impl Into<String>) -> Self {
        Self::new(SidecarErrorKind::Protocol, message)
    }
}

impl std::fmt::Display for SidecarError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for SidecarError {}

/// 宿主请求类型（`client.ts:59`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RequestType {
    /// 资源/会话/统计等只读控制。
    #[serde(rename = "control")]
    Control,
    /// 一个原生工具调用。
    #[serde(rename = "native-tool")]
    NativeTool,
    /// 开始一轮任务。
    #[serde(rename = "run")]
    Run,
    /// 读取会话正文。
    #[serde(rename = "history")]
    History,
    /// 任务纠正。
    #[serde(rename = "steer")]
    Steer,
    /// 从历史消息分叉。
    #[serde(rename = "fork")]
    Fork,
}

impl RequestType {
    /// 线协议字面量。
    pub const fn as_str(self) -> &'static str {
        match self {
            RequestType::Control => "control",
            RequestType::NativeTool => "native-tool",
            RequestType::Run => "run",
            RequestType::History => "history",
            RequestType::Steer => "steer",
            RequestType::Fork => "fork",
        }
    }

    /// 全部取值（测试/状态用）。
    pub const ALL: [RequestType; 6] = [
        RequestType::Control,
        RequestType::NativeTool,
        RequestType::Run,
        RequestType::History,
        RequestType::Steer,
        RequestType::Fork,
    ];
}

/// 宿主消息（`hostMessageSchema`，strict）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostMessage {
    /// 协议版本（恒为 1）。
    pub v: u8,
    /// 消息/请求 id（uuid）。
    pub id: String,
    /// 任务 id。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// 会话 id。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// 消息类型。
    #[serde(rename = "type")]
    pub kind: String,
    /// 负载。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    /// 错误文案（≤ 2000）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// 宿主消息类型白名单（`hostMessageSchema` 的 z.enum）。
pub const HOST_MESSAGE_TYPES: [&str; 11] = [
    "ready",
    "reply",
    "model",
    "model-cancel",
    "tool",
    "tool-error",
    "extension-event",
    "extension-ui",
    "text",
    "user",
    "phase",
];

impl HostMessage {
    /// 解析一行 JSON（zod strict 语义 + 长度/枚举/uuid 校验）。
    pub fn from_line(line: &str) -> Result<Self, SidecarError> {
        let utf16 = line.encode_utf16().count();
        if utf16 > MAX_MESSAGE_UTF16 {
            return Err(SidecarError::protocol("助手 IPC 消息超过限制"));
        }
        let message: Self = serde_json::from_str(line)
            .map_err(|error| SidecarError::protocol(format!("助手进程返回了无效消息：{error}")))?;
        if message.v != 1 {
            return Err(SidecarError::protocol("助手消息协议版本不正确"));
        }
        if Uuid::parse_str(&message.id).is_err() {
            return Err(SidecarError::protocol("助手消息 id 不是 UUID"));
        }
        if let Some(task_id) = &message.task_id {
            if Uuid::parse_str(task_id).is_err() {
                return Err(SidecarError::protocol("助手消息 taskId 不是 UUID"));
            }
        }
        if let Some(session_id) = &message.session_id {
            if Uuid::parse_str(session_id).is_err() {
                return Err(SidecarError::protocol("助手消息 sessionId 不是 UUID"));
            }
        }
        if !HOST_MESSAGE_TYPES.contains(&message.kind.as_str()) {
            return Err(SidecarError::protocol("助手消息类型未知"));
        }
        if message
            .error
            .as_ref()
            .is_some_and(|error| error.chars().count() > 2000)
        {
            return Err(SidecarError::protocol("助手消息错误文案超过限制"));
        }
        Ok(message)
    }
}

/// 宿主就绪信息（`ready.data`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadyInfo {
    /// `process.versions.node`。
    pub node: String,
    /// 固定 Pi 版本（本版 0.85.1）。
    pub pi: String,
}

impl ReadyInfo {
    /// 从 `ready` 消息里取（缺字段按空串；版本比较在 [`SidecarClient::start`]）。
    pub fn from_message(message: &HostMessage) -> Self {
        Self {
            node: message
                .data
                .as_ref()
                .and_then(|data| data.get("node"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            pi: message
                .data
                .as_ref()
                .and_then(|data| data.get("pi"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        }
    }
}

/// 侧车路径（`HostPaths`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarPaths {
    /// Node 可执行文件。
    pub node: PathBuf,
    /// 宿主 JS。
    pub host: PathBuf,
}

impl SidecarPaths {
    /// 显式路径（测试/运维覆盖）。
    pub fn new(node: impl Into<PathBuf>, host: impl Into<PathBuf>) -> Self {
        Self {
            node: node.into(),
            host: host.into(),
        }
    }

    /// 按当前构建定位（`TOO_AGENT_NODE`/`TOO_AGENT_HOST` → 打包布局 → 仓库开发布局）。
    pub fn discover() -> Self {
        Self::for_build(&current_exe(), repo_root().as_deref())
    }

    /// [`discover`](Self::discover) 的纯路径版本（单测用）。
    pub fn for_build(exe: &Path, repo: Option<&Path>) -> Self {
        let env_node = std::env::var_os(ENV_NODE)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let env_host = std::env::var_os(ENV_HOST)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let (nodes, hosts) = candidate_paths(exe, repo);
        let node = env_node
            .or_else(|| nodes.iter().find(|path| path.is_file()).cloned())
            .or_else(|| nodes.first().cloned())
            .unwrap_or_else(|| PathBuf::from(".runtime/node/node.exe"));
        let host = env_host
            .or_else(|| hosts.iter().find(|path| path.is_file()).cloned())
            .or_else(|| hosts.first().cloned())
            .unwrap_or_else(|| PathBuf::from("out/main/agent-host.js"));
        Self { node, host }
    }

    /// 两个文件都存在（`AgentClient.available`）。
    pub fn available(&self) -> bool {
        self.node.is_file() && self.host.is_file()
    }

    /// 缺失清单（错误详情用）。
    pub fn missing(&self) -> Vec<String> {
        let mut missing = Vec::new();
        if !self.node.is_file() {
            missing.push(self.node.display().to_string());
        }
        if !self.host.is_file() {
            missing.push(self.host.display().to_string());
        }
        missing
    }
}

/// 候选路径（打包 → 开发；顺序同 `apps/desktop/main/index.ts:315,400`）。
pub(crate) fn candidate_paths(exe: &Path, repo: Option<&Path>) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let arm64 = cfg!(target_arch = "aarch64");
    let mut nodes = Vec::new();
    let mut hosts = Vec::new();
    if let Some(dir) = exe.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        // electron-builder extraResources：<exeDir>/resources/{node,agent}
        nodes.push(dir.join("resources").join("node").join("node.exe"));
        hosts.push(dir.join("resources").join("agent").join(HOST_FILE));
        // 扁平发行布局：<exeDir>/{node,agent}
        nodes.push(dir.join("node").join("node.exe"));
        hosts.push(dir.join("agent").join(HOST_FILE));
    }
    if let Some(root) = repo {
        if arm64 {
            nodes.push(root.join(".runtime/node-arm64/node.exe"));
        }
        nodes.push(root.join(".runtime/node/node.exe"));
        hosts.push(root.join("out/main").join(HOST_FILE));
        hosts.push(root.join("agent").join(HOST_FILE));
    }
    (nodes, hosts)
}

/// 侧车选项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidecarOptions {
    /// 握手超时。
    pub startup_timeout: Duration,
    /// 单请求默认超时。
    pub request_timeout: Duration,
    /// 正常关闭等待。
    pub close_grace: Duration,
}

impl Default for SidecarOptions {
    fn default() -> Self {
        Self {
            startup_timeout: STARTUP_TIMEOUT,
            request_timeout: REQUEST_TIMEOUT,
            close_grace: CLOSE_GRACE,
        }
    }
}

/// 诊断观察者（应用注入 `DiagnosticLog`；测试可记录调用）。
pub trait SidecarObserver: Send + Sync {
    /// 记录一条诊断（级别/scope/文案/details）。
    fn record(&self, level: DiagnosticLevel, scope: &str, message: &str, details: Value);
}

/// 不记录（默认）。
#[derive(Debug, Default)]
pub struct NoopSidecarObserver;

impl SidecarObserver for NoopSidecarObserver {
    fn record(&self, _level: DiagnosticLevel, _scope: &str, _message: &str, _details: Value) {}
}

/// 侧车状态（`assistant.status` / `AgentService.diagnostics`）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarStatus {
    /// node + 宿主 JS 都在。
    pub available: bool,
    /// 宿主进程在运行。
    pub running: bool,
    /// 进程 id。
    pub pid: Option<u32>,
    /// ready 的 Node 版本。
    pub node: Option<String>,
    /// ready 的 Pi 版本。
    pub pi: Option<String>,
    /// 等回复的请求数。
    pub pending: usize,
    /// 事件队列长度。
    pub events: usize,
    /// 最近一次失败文案。
    pub last_error: Option<String>,
    /// 最近一次失败错误码。
    pub last_code: Option<String>,
    /// 解析出的 Node 路径。
    pub node_path: String,
    /// 解析出的宿主路径。
    pub host_path: String,
    /// 助手数据根。
    pub root: String,
}

// ---------------------------------------------------------------------------
// 线协议编解码（帧 + JSON 行）
// ---------------------------------------------------------------------------

/// libuv IPC 帧头。
pub const IPC_FRAME_HEADER_BYTES: usize = 16;
const IPC_FRAME_HAS_DATA: u32 = 0x01;
const IPC_FRAME_HAS_SOCKET_XFER: u32 = 0x02;
const IPC_FRAME_VALID_FLAGS: u32 = 0x07;

/// 编码一个 libuv IPC 帧（`uv__ipc_frame_header_t` + 正文）。
pub fn encode_frame(payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(IPC_FRAME_HEADER_BYTES + payload.len());
    frame.extend_from_slice(&IPC_FRAME_HAS_DATA.to_ne_bytes());
    frame.extend_from_slice(&0u32.to_ne_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_ne_bytes());
    frame.extend_from_slice(&0u32.to_ne_bytes());
    frame.extend_from_slice(payload);
    frame
}

/// 增量帧解码器：容忍帧头/正文被拆成任意块，也支持一次读多个帧。
#[derive(Debug, Default)]
pub struct FrameDecoder {
    buffer: Vec<u8>,
}

impl FrameDecoder {
    /// 新建。
    pub fn new() -> Self {
        Self::default()
    }

    /// 喂入原始字节，返回本次能取出的完整正文。
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, SidecarError> {
        self.buffer.extend_from_slice(bytes);
        let mut payloads = Vec::new();
        loop {
            if self.buffer.len() < IPC_FRAME_HEADER_BYTES {
                break;
            }
            let flags = u32::from_ne_bytes([
                self.buffer[0],
                self.buffer[1],
                self.buffer[2],
                self.buffer[3],
            ]);
            let length = u32::from_ne_bytes([
                self.buffer[8],
                self.buffer[9],
                self.buffer[10],
                self.buffer[11],
            ]) as usize;
            let reserved2 = u32::from_ne_bytes([
                self.buffer[12],
                self.buffer[13],
                self.buffer[14],
                self.buffer[15],
            ]);
            if flags & !IPC_FRAME_VALID_FLAGS != 0 || reserved2 != 0 {
                return Err(SidecarError::protocol("助手 IPC 帧格式不正确"));
            }
            if flags & IPC_FRAME_HAS_SOCKET_XFER != 0 {
                return Err(SidecarError::protocol("助手 IPC 不支持句柄传递"));
            }
            if flags & IPC_FRAME_HAS_DATA == 0 {
                if length != 0 {
                    return Err(SidecarError::protocol("助手 IPC 帧长度标志不一致"));
                }
                self.buffer.drain(..IPC_FRAME_HEADER_BYTES);
                continue;
            }
            if length > MAX_FRAME_BYTES {
                return Err(SidecarError::protocol("助手 IPC 帧超过大小限制"));
            }
            let total = IPC_FRAME_HEADER_BYTES + length;
            if self.buffer.len() < total {
                break;
            }
            let payload = self.buffer[IPC_FRAME_HEADER_BYTES..total].to_vec();
            self.buffer.drain(..total);
            payloads.push(payload);
        }
        Ok(payloads)
    }
}

/// 构造一条请求 JSON 行（字段与 TS `request()` 的 `send` 完全一致；缺省字段省略）。
pub fn request_line(
    id: &str,
    request_type: RequestType,
    session_id: &str,
    task_id: Option<&str>,
    data: Option<&Value>,
) -> String {
    let mut map = serde_json::Map::new();
    map.insert("v".to_string(), Value::from(1));
    map.insert("id".to_string(), Value::from(id));
    map.insert("type".to_string(), Value::from(request_type.as_str()));
    map.insert("sessionId".to_string(), Value::from(session_id));
    if let Some(task_id) = task_id {
        map.insert("taskId".to_string(), Value::from(task_id));
    }
    if let Some(data) = data {
        map.insert("data".to_string(), data.clone());
    }
    Value::Object(map).to_string()
}

/// 构造一条宿主 `reply` 行（应答宿主的 `model` / `tool` / `extension-ui` 请求）。
///
/// 宿主只按 `id` 找自己的 pending 请求（`host.ts:89-92`），所以回复行不需要
/// `sessionId`/`taskId`；`data` 与 `error` 二选一（zod strict 允许缺省）。
pub fn reply_line(id: &str, data: Option<&Value>, error: Option<&str>) -> String {
    let mut map = serde_json::Map::new();
    map.insert("v".to_string(), Value::from(1));
    map.insert("id".to_string(), Value::from(id));
    map.insert("type".to_string(), Value::from("reply"));
    if let Some(data) = data {
        map.insert("data".to_string(), data.clone());
    }
    if let Some(error) = error {
        map.insert(
            "error".to_string(),
            Value::from(error.chars().take(2000).collect::<String>()),
        );
    }
    Value::Object(map).to_string()
}

/// 构造一条宿主 `delta` 行（模型流式增量；`host.ts:90-91`）。
pub fn delta_line(id: &str, delta: &str) -> String {
    json!({ "v": 1, "id": id, "type": "delta", "data": delta }).to_string()
}

/// 构造取消行（`host.ts:54,94`）。
pub fn cancel_line(id: &str, session_id: &str, task_id: &str) -> String {
    json!({
        "v": 1,
        "id": id,
        "taskId": task_id,
        "sessionId": session_id,
        "type": "cancel",
    })
    .to_string()
}

/// 读取通道（真实管道 / 测试假流）。
trait LineReader: Send {
    /// 读一行（不含换行）；`None` = EOF。
    fn read_line(&mut self) -> io::Result<Option<String>>;
}

/// 写入通道。
trait LineWriter: Send + Sync {
    /// 写一行（实现负责加帧/换行）。
    fn write_line(&self, line: &str) -> io::Result<()>;
}

/// 强制断开（正常关闭 / 协议失败）。
trait ChannelControl: Send + Sync {
    /// 断开底层连接。
    fn disconnect(&self);
}

// ---------------------------------------------------------------------------
// Windows 真实传输
// ---------------------------------------------------------------------------

#[cfg(windows)]
#[cfg_attr(test, allow(dead_code))]
mod transport {
    use super::*;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, RawHandle};
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};

    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_GENERIC_READ, FILE_GENERIC_WRITE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PeekNamedPipe, PIPE_READMODE_BYTE,
        PIPE_TYPE_BYTE, PIPE_WAIT,
    };

    /// 错误：连接已建立（客户端先连上）。
    const ERROR_PIPE_CONNECTED: u32 = 535;
    /// 命名管道客户端句柄：异步（libuv IPC 要求）。
    const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 同步管道读端：**不挂起阻塞 ReadFile**，先用 `PeekNamedPipe` 看可读字节。
    ///
    /// Windows 的同步命名管道在同一句柄上同时挂起阻塞读时会阻塞写线程；
    /// libuv 自己的非 overlapped 读路径也是 `PeekNamedPipe` + 小步读。这样写线程
    /// 与读线程可以并发使用同一个双工句柄。
    struct PipeLineReader {
        file: Arc<std::fs::File>,
        decoder: FrameDecoder,
        line: Vec<u8>,
        stop: Arc<AtomicBool>,
    }

    impl PipeLineReader {
        fn take_line(&mut self) -> io::Result<Option<String>> {
            loop {
                let Some(position) = self.line.iter().position(|byte| *byte == b'\n') else {
                    return Ok(None);
                };
                let mut bytes: Vec<u8> = self.line.drain(..=position).collect();
                bytes.pop();
                while bytes.last() == Some(&b'\r') {
                    bytes.pop();
                }
                if bytes.is_empty() {
                    continue;
                }
                let text = String::from_utf8(bytes).map_err(|error| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("助手 IPC 不是 UTF-8：{error}"),
                    )
                })?;
                return Ok(Some(text));
            }
        }
    }

    impl LineReader for PipeLineReader {
        fn read_line(&mut self) -> io::Result<Option<String>> {
            loop {
                if let Some(line) = self.take_line()? {
                    return Ok(Some(line));
                }
                if self.stop.load(Ordering::SeqCst) {
                    return Ok(None);
                }
                let mut available = 0u32;
                let peek = unsafe {
                    PeekNamedPipe(
                        self.file.as_raw_handle() as HANDLE,
                        std::ptr::null_mut(),
                        0,
                        std::ptr::null_mut(),
                        &mut available,
                        std::ptr::null_mut(),
                    )
                };
                if peek == 0 {
                    let code = unsafe { GetLastError() };
                    // ERROR_BROKEN_PIPE / ERROR_PIPE_NOT_CONNECTED / ERROR_INVALID_HANDLE
                    if matches!(code, 109 | 233 | 6) {
                        return Ok(None);
                    }
                    return Err(io::Error::from_raw_os_error(code as i32));
                }
                if available == 0 {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }
                let mut chunk = vec![0u8; available.min(65536) as usize];
                let read = {
                    let mut file = &*self.file;
                    file.read(&mut chunk)?
                };
                if read == 0 {
                    return Ok(None);
                }
                let payloads = self
                    .decoder
                    .feed(&chunk[..read])
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.message))?;
                for payload in payloads {
                    self.line.extend_from_slice(&payload);
                }
                if self.line.len() > MAX_LINE_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "助手 IPC 单行超过大小限制",
                    ));
                }
            }
        }
    }

    /// 单帧写入（每次一行）。
    struct PipeLineWriter {
        file: Arc<std::fs::File>,
    }

    impl LineWriter for PipeLineWriter {
        fn write_line(&self, line: &str) -> io::Result<()> {
            // Node 的 json 序列化是 `JSON.stringify(message) + '\n'`；
            // 帧正文必须带换行，否则宿主的行解析器会一直等这一行结束。
            let mut payload = Vec::with_capacity(line.len() + 1);
            payload.extend_from_slice(line.as_bytes());
            payload.push(b'\n');
            let frame = encode_frame(&payload);
            let mut file = &*self.file;
            file.write_all(&frame)
        }
    }

    /// `DisconnectNamedPipe`：宿主读到 EOF 后触发 `disconnect` 并优雅退出。
    struct PipeControl {
        file: Arc<std::fs::File>,
        disconnected: AtomicBool,
        stop: Arc<AtomicBool>,
    }

    impl ChannelControl for PipeControl {
        fn disconnect(&self) {
            if self.disconnected.swap(true, Ordering::SeqCst) {
                return;
            }
            self.stop.store(true, Ordering::SeqCst);
            unsafe {
                DisconnectNamedPipe(self.file.as_raw_handle() as HANDLE);
            }
        }
    }

    /// Job Object（`KILL_ON_JOB_CLOSE`，Drop 级联终止子进程树）。
    pub(super) struct JobHandle(HANDLE);

    // Kernel handles are process-wide and only used for terminate/close.
    unsafe impl Send for JobHandle {}
    unsafe impl Sync for JobHandle {}

    impl JobHandle {
        fn create() -> io::Result<Self> {
            let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set = unsafe {
                SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const std::ffi::c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if set == 0 {
                let error = io::Error::last_os_error();
                unsafe { CloseHandle(handle) };
                return Err(error);
            }
            Ok(Self(handle))
        }

        fn assign(&self, child: &Child) -> io::Result<()> {
            let assigned =
                unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle() as HANDLE) };
            if assigned == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        fn terminate(&self) {
            unsafe { TerminateJobObject(self.0, 1) };
        }
    }

    impl Drop for JobHandle {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }

    pub(super) struct Spawned {
        pub reader: Box<dyn LineReader>,
        pub writer: Arc<dyn LineWriter>,
        pub control: Arc<dyn ChannelControl>,
        pub kill: Arc<dyn Fn() + Send + Sync>,
        pub process: ProcessParts,
    }

    pub(super) struct ProcessParts {
        pub pid: u32,
        pub child: Arc<Mutex<Child>>,
        /// Job Object（创建/加入失败时为 `None`；诊断里有记录）。
        pub job: Option<Arc<JobHandle>>,
        pub monitor: JoinHandle<()>,
        pub stderr: Option<JoinHandle<()>>,
    }

    /// 用命名管道 + `NODE_CHANNEL_FD=1` 启动 Node IPC 宿主。
    pub(super) fn spawn(
        shared: &Arc<Shared>,
        paths: &SidecarPaths,
        root: &Path,
        options: &SidecarOptions,
    ) -> Result<Spawned, SidecarError> {
        fs_create_dir(root).map_err(|error| {
            SidecarError::new(
                SidecarErrorKind::Spawn,
                format!("助手数据目录创建失败：{error}"),
            )
        })?;
        let name = format!(
            r"\\.\pipe\toodesktop-agent-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.subsec_nanos())
                .unwrap_or_default(),
            Uuid::new_v4().simple()
        );
        let name_w = wide(&name);
        let server = unsafe {
            CreateNamedPipeW(
                name_w.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                65536,
                65536,
                0,
                std::ptr::null(),
            )
        };
        if server == INVALID_HANDLE_VALUE || server.is_null() {
            return Err(SidecarError::new(
                SidecarErrorKind::Spawn,
                format!("助手 IPC 管道创建失败：{}", io::Error::last_os_error()),
            ));
        }
        let client = unsafe {
            CreateFileW(
                name_w.as_ptr(),
                FILE_GENERIC_READ | FILE_GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            )
        };
        if client == INVALID_HANDLE_VALUE || client.is_null() {
            let error = io::Error::last_os_error();
            unsafe { CloseHandle(server) };
            return Err(SidecarError::new(
                SidecarErrorKind::Spawn,
                format!("助手 IPC 管道连接失败：{error}"),
            ));
        }
        let connected = unsafe { ConnectNamedPipe(server, std::ptr::null_mut()) };
        if connected == 0 {
            let code = unsafe { GetLastError() };
            if code != ERROR_PIPE_CONNECTED {
                unsafe {
                    CloseHandle(client);
                    CloseHandle(server);
                }
                return Err(SidecarError::new(
                    SidecarErrorKind::Spawn,
                    format!("助手 IPC 管道连接失败：{code}"),
                ));
            }
        }
        let server_file = unsafe { std::fs::File::from_raw_handle(server as RawHandle) };
        let pipe = Arc::new(server_file);

        // 子进程环境：`childEnvironment()` 白名单 + `client.ts:26` 覆盖。
        let mut command = Command::new(&paths.node);
        command
            .arg(&paths.host)
            .current_dir(root)
            .stdin(Stdio::null())
            .stdout(unsafe { Stdio::from_raw_handle(client as RawHandle) })
            .stderr(Stdio::piped())
            .env_clear();
        for key in [
            "PATH",
            "Path",
            "SystemRoot",
            "SYSTEMROOT",
            "WINDIR",
            "TEMP",
            "TMP",
            "COMSPEC",
            "PATHEXT",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "ProgramData",
            "HTTPS_PROXY",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        let inherited_path = std::env::var_os("PATH")
            .or_else(|| std::env::var_os("Path"))
            .unwrap_or_default();
        let node_dir = paths
            .node
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let mut path = OsString::from(node_dir);
        if !inherited_path.is_empty() {
            path.push(";");
            path.push(inherited_path);
        }
        command
            .env_remove("Path")
            .env("PATH", path)
            .env("TOO_AGENT_ROOT", root)
            .env("PI_CODING_AGENT_DIR", root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("APPDATA", root)
            .env("LOCALAPPDATA", root)
            .env("npm_config_cache", root.join("pi").join("npm-cache"))
            .env("HTTPS_PROXY", "")
            .env("HTTP_PROXY", "")
            .env("ALL_PROXY", "")
            .env("OTEL_SDK_DISABLED", "true")
            .env("NODE_OPTIONS", "")
            .env("NO_PROXY", "localhost,127.0.0.1,::1")
            .env("NODE_CHANNEL_FD", "1")
            .env("NODE_CHANNEL_SERIALIZATION_MODE", "json")
            .creation_flags(CREATE_NO_WINDOW);
        let mut child = command.spawn().map_err(|error| {
            let kind = if error.kind() == io::ErrorKind::NotFound {
                SidecarErrorKind::MissingComponent
            } else {
                SidecarErrorKind::Spawn
            };
            SidecarError::new(kind, format!("助手进程启动失败：{error}"))
        })?;
        let pid = child.id();
        let job = match JobHandle::create().and_then(|job| {
            job.assign(&child)?;
            Ok(job)
        }) {
            Ok(job) => Some(Arc::new(job)),
            Err(error) => {
                shared.observer.record(
                    DiagnosticLevel::Warn,
                    "sidecar",
                    "助手进程未能加入 Job Object（级联终止退化为直接结束）",
                    json!({ "error": error.to_string() }),
                );
                None
            }
        };
        let stderr = child.stderr.take().map(|mut stderr| {
            let shared = shared.clone();
            thread::Builder::new()
                .name("sidecar-stderr".to_string())
                .spawn(move || {
                    let mut buffer = [0u8; 8192];
                    loop {
                        match stderr.read(&mut buffer) {
                            Ok(0) | Err(_) => break,
                            Ok(read) => shared.append_stderr(&buffer[..read]),
                        }
                    }
                })
                .ok()
        });
        let child = Arc::new(Mutex::new(child));
        let monitor_child = child.clone();
        let monitor_shared = shared.clone();
        let monitor = thread::Builder::new()
            .name("sidecar-monitor".to_string())
            .spawn(move || loop {
                let status = {
                    let mut child = match monitor_child.lock() {
                        Ok(child) => child,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    match child.try_wait() {
                        Ok(Some(status)) => Some(status.code()),
                        Ok(None) => None,
                        Err(_) => Some(None),
                    }
                };
                if let Some(code) = status {
                    monitor_shared.on_process_exit(code);
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            })
            .map_err(|error| SidecarError::new(SidecarErrorKind::Spawn, format!("{error}")))?;
        let kill_child = child.clone();
        let kill_job = job.clone();
        let kill: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            if let Some(job) = &kill_job {
                job.terminate();
            }
            if let Ok(mut child) = kill_child.lock() {
                let _ = child.kill();
            }
        });
        // 未使用的 startup_timeout 参数由调用方等待；保留签名以便日志。
        let _ = options;
        let reader_stop = Arc::new(AtomicBool::new(false));
        Ok(Spawned {
            reader: Box::new(PipeLineReader {
                file: pipe.clone(),
                decoder: FrameDecoder::new(),
                line: Vec::new(),
                stop: reader_stop.clone(),
            }),
            writer: Arc::new(PipeLineWriter { file: pipe.clone() }),
            control: Arc::new(PipeControl {
                file: pipe,
                disconnected: AtomicBool::new(false),
                stop: reader_stop,
            }),
            kill,
            process: ProcessParts {
                pid,
                child,
                job,
                monitor,
                stderr: stderr.flatten(),
            },
        })
    }

    fn fs_create_dir(path: &Path) -> io::Result<()> {
        std::fs::create_dir_all(path)
    }
}

#[cfg(not(windows))]
mod transport {
    use super::*;

    pub(super) struct Spawned {
        pub reader: Box<dyn LineReader>,
        pub writer: Arc<dyn LineWriter>,
        pub control: Arc<dyn ChannelControl>,
        pub kill: Arc<dyn Fn() + Send + Sync>,
        pub process: ProcessParts,
    }

    pub(super) struct ProcessParts {
        pub pid: u32,
        pub monitor: JoinHandle<()>,
        pub stderr: Option<JoinHandle<()>>,
    }

    pub(super) fn spawn(
        _shared: &Arc<Shared>,
        _paths: &SidecarPaths,
        _root: &Path,
        _options: &SidecarOptions,
    ) -> Result<Spawned, SidecarError> {
        Err(SidecarError::new(
            SidecarErrorKind::MissingComponent,
            "助手侧车仅在 Windows 上可用",
        ))
    }
}

// ---------------------------------------------------------------------------
// 共享状态 / 会话
// ---------------------------------------------------------------------------

struct RuntimeState {
    running: bool,
    ready: Option<ReadyInfo>,
    pid: Option<u32>,
    last_error: Option<SidecarError>,
    exit_code: Option<i32>,
}

struct Shared {
    observer: Arc<dyn SidecarObserver>,
    pending: Mutex<HashMap<String, mpsc::Sender<Result<Value, SidecarError>>>>,
    events: Mutex<VecDeque<HostMessage>>,
    stderr_tail: Mutex<String>,
    state: Mutex<RuntimeState>,
    startup: Mutex<Option<mpsc::Sender<Result<ReadyInfo, SidecarError>>>>,
    control: Mutex<Option<Arc<dyn ChannelControl>>>,
    kill: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    closing: AtomicBool,
    ready: AtomicBool,
    stopped: Mutex<bool>,
    stop_signal: Condvar,
    exit_logged: AtomicBool,
}

impl Shared {
    fn new(observer: Arc<dyn SidecarObserver>) -> Arc<Self> {
        Arc::new(Self {
            observer,
            pending: Mutex::new(HashMap::new()),
            events: Mutex::new(VecDeque::new()),
            stderr_tail: Mutex::new(String::new()),
            state: Mutex::new(RuntimeState {
                running: false,
                ready: None,
                pid: None,
                last_error: None,
                exit_code: None,
            }),
            startup: Mutex::new(None),
            control: Mutex::new(None),
            kill: Mutex::new(None),
            closing: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            stopped: Mutex::new(false),
            stop_signal: Condvar::new(),
            exit_logged: AtomicBool::new(false),
        })
    }

    fn running(&self) -> bool {
        self.state
            .lock()
            .map(|state| state.running)
            .unwrap_or(false)
    }

    fn ready(&self) -> Option<ReadyInfo> {
        self.state.lock().ok().and_then(|state| state.ready.clone())
    }

    fn pid(&self) -> Option<u32> {
        self.state.lock().ok().and_then(|state| state.pid)
    }

    fn set_running(&self, pid: u32) {
        if let Ok(mut state) = self.state.lock() {
            state.running = true;
            state.pid = Some(pid);
        }
    }

    fn set_ready(&self, ready: ReadyInfo) {
        self.ready.store(true, Ordering::SeqCst);
        if let Ok(mut tail) = self.stderr_tail.lock() {
            tail.clear();
        }
        if let Ok(mut state) = self.state.lock() {
            state.ready = Some(ready);
            state.running = true;
        }
    }

    fn take_startup(&self) -> Option<mpsc::Sender<Result<ReadyInfo, SidecarError>>> {
        self.startup.lock().ok().and_then(|mut slot| slot.take())
    }

    fn install(&self, control: Arc<dyn ChannelControl>, kill: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut slot) = self.control.lock() {
            *slot = Some(control);
        }
        if let Ok(mut slot) = self.kill.lock() {
            *slot = Some(kill);
        }
    }

    fn append_stderr(&self, bytes: &[u8]) {
        if self.ready.load(Ordering::SeqCst) {
            return;
        }
        let Ok(mut tail) = self.stderr_tail.lock() else {
            return;
        };
        tail.push_str(&String::from_utf8_lossy(bytes));
        let count = tail.chars().count();
        if count > STDERR_TAIL_CHARS {
            let skip = count - STDERR_TAIL_CHARS;
            let start = tail
                .char_indices()
                .nth(skip)
                .map(|(index, _)| index)
                .unwrap_or(0);
            *tail = tail[start..].to_string();
        }
    }

    fn stderr_tail(&self) -> String {
        self.stderr_tail
            .lock()
            .map(|tail| tail.clone())
            .unwrap_or_default()
    }

    fn push_event(&self, message: HostMessage) {
        let Ok(mut events) = self.events.lock() else {
            return;
        };
        if events.len() >= MAX_EVENT_QUEUE {
            events.pop_front();
        }
        events.push_back(message);
    }

    fn take_events(&self, limit: usize) -> Vec<HostMessage> {
        let Ok(mut events) = self.events.lock() else {
            return Vec::new();
        };
        let count = limit.min(events.len());
        events.drain(..count).collect()
    }

    fn event_count(&self) -> usize {
        self.events.lock().map(|events| events.len()).unwrap_or(0)
    }

    fn pending_count(&self) -> usize {
        self.pending
            .lock()
            .map(|pending| pending.len())
            .unwrap_or(0)
    }

    fn reject_pending(&self, error: SidecarError) {
        let Ok(mut pending) = self.pending.lock() else {
            return;
        };
        for (_, sender) in pending.drain() {
            let _ = sender.send(Err(error.clone()));
        }
    }

    fn fail_protocol(&self, error: SidecarError) {
        if let Ok(mut state) = self.state.lock() {
            if state.last_error.is_none() {
                state.last_error = Some(error.clone());
            }
        }
        self.observer.record(
            DiagnosticLevel::Error,
            "sidecar",
            "助手进程协议失败",
            json!({ "code": error.code(), "error": error.message }),
        );
        let kill = self.kill.lock().ok().and_then(|slot| slot.clone());
        if let Some(kill) = kill {
            kill();
        }
    }

    /// 通道 EOF / 进程退出后统一收尾（可重入）。
    fn mark_stopped(&self) {
        if let Ok(mut stopped) = self.stopped.lock() {
            if *stopped {
                return;
            }
            *stopped = true;
        }
        if let Ok(mut state) = self.state.lock() {
            state.running = false;
        }
        let closing = self.closing.load(Ordering::SeqCst);
        let pending_error = if closing {
            SidecarError::closed()
        } else {
            SidecarError::interrupted()
        };
        self.reject_pending(pending_error.clone());
        if let Some(startup) = self.take_startup() {
            let error = if closing {
                SidecarError::closed()
            } else {
                self.state
                    .lock()
                    .ok()
                    .and_then(|state| state.last_error.clone())
                    .unwrap_or_else(SidecarError::exited)
            };
            let _ = startup.send(Err(error));
        }
        self.stop_signal.notify_all();
    }

    fn on_process_exit(&self, code: Option<i32>) {
        if let Ok(mut state) = self.state.lock() {
            state.exit_code = code;
        }
        self.mark_stopped();
        if self.exit_logged.swap(true, Ordering::SeqCst) {
            return;
        }
        let closing = self.closing.load(Ordering::SeqCst);
        let ready = self.ready.load(Ordering::SeqCst);
        let last_error = self
            .state
            .lock()
            .ok()
            .and_then(|state| state.last_error.clone());
        if closing {
            self.observer.record(
                DiagnosticLevel::Info,
                "sidecar",
                "助手进程已关闭",
                json!({
                    "code": code,
                    "stage": if ready { "process-exit" } else { "initialize" },
                    "startup": if ready { String::new() } else { self.stderr_tail() },
                }),
            );
        } else if let Some(error) = last_error {
            self.observer.record(
                DiagnosticLevel::Error,
                "sidecar",
                "助手进程意外退出",
                json!({
                    "code": code,
                    "signal": Value::Null,
                    "stage": if ready { "process-exit" } else { "initialize" },
                    "error": error.message,
                    "startup": if ready { String::new() } else { self.stderr_tail() },
                }),
            );
        } else {
            self.observer.record(
                DiagnosticLevel::Error,
                "sidecar",
                "助手进程意外退出，请复制诊断",
                json!({
                    "code": code,
                    "stage": if ready { "process-exit" } else { "initialize" },
                    "startup": if ready { String::new() } else { self.stderr_tail() },
                }),
            );
        }
    }

    fn wait_stopped(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let Ok(mut stopped) = self.stopped.lock() else {
            return true;
        };
        while !*stopped {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let Ok((guard, result)) = self.stop_signal.wait_timeout(stopped, remaining) else {
                return true;
            };
            stopped = guard;
            if result.timed_out() {
                break;
            }
        }
        *stopped
    }
}

struct Session {
    shared: Arc<Shared>,
    writer_tx: Mutex<Option<mpsc::Sender<String>>>,
    reader: Mutex<Option<JoinHandle<()>>>,
    writer: Mutex<Option<JoinHandle<()>>>,
    reader_done: Arc<AtomicBool>,
    control: Arc<dyn ChannelControl>,
    process: Mutex<Option<transport::ProcessParts>>,
    stopped: AtomicBool,
}

impl Session {
    fn send(&self, line: String) -> Result<(), SidecarError> {
        let guard = self.writer_tx.lock().map_err(|_| SidecarError::closed())?;
        let Some(sender) = guard.as_ref() else {
            return Err(SidecarError::closed());
        };
        sender.send(line).map_err(|_| SidecarError::closed())
    }

    fn request(
        &self,
        request_type: RequestType,
        session_id: &str,
        task_id: Option<&str>,
        data: Option<Value>,
        timeout: Duration,
    ) -> Result<Value, SidecarError> {
        if !self.shared.running() {
            return Err(if self.shared.closing.load(Ordering::SeqCst) {
                SidecarError::closed()
            } else {
                SidecarError::exited()
            });
        }
        let id = Uuid::new_v4().to_string();
        let (sender, receiver) = mpsc::channel();
        {
            let mut pending = self
                .shared
                .pending
                .lock()
                .map_err(|_| SidecarError::closed())?;
            pending.insert(id.clone(), sender);
        }
        let line = request_line(&id, request_type, session_id, task_id, data.as_ref());
        if let Err(error) = self.send(line) {
            if let Ok(mut pending) = self.shared.pending.lock() {
                pending.remove(&id);
            }
            return Err(error);
        }
        match receiver.recv_timeout(timeout) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => {
                if let Ok(mut pending) = self.shared.pending.lock() {
                    pending.remove(&id);
                }
                Err(SidecarError::request_timeout(request_type))
            }
            Err(RecvTimeoutError::Disconnected) => Err(SidecarError::interrupted()),
        }
    }

    fn cancel(&self, session_id: &str, task_id: &str) -> Result<bool, SidecarError> {
        if !self.shared.running() {
            return Ok(false);
        }
        let line = cancel_line(&Uuid::new_v4().to_string(), session_id, task_id);
        self.send(line)?;
        Ok(true)
    }

    /// 应答宿主的 RPC（tool/model/extension-ui）：`data` 与 `error` 二选一。
    fn reply(
        &self,
        id: &str,
        data: Option<&Value>,
        error: Option<&str>,
    ) -> Result<(), SidecarError> {
        if Uuid::parse_str(id).is_err() {
            return Err(SidecarError::protocol("助手回复 id 不是 UUID"));
        }
        self.send(reply_line(id, data, error))
    }

    /// 模型流式增量（宿主收到的 `delta` 只转发给当前模型流）。
    fn delta(&self, id: &str, text: &str) -> Result<(), SidecarError> {
        if Uuid::parse_str(id).is_err() {
            return Err(SidecarError::protocol("助手增量 id 不是 UUID"));
        }
        self.send(delta_line(id, text))
    }

    fn shutdown(&self) {
        self.finish(true);
    }

    /// 启动失败/版本不匹配时的清理：不标记「用户主动关闭」，
    /// 这样监视线程仍按意外退出版本记录 code/stderr（对齐 TS `child.kill()` 路径）。
    fn abort(&self) {
        self.finish(false);
    }

    fn finish(&self, intentional: bool) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        if intentional {
            self.shared.closing.store(true, Ordering::SeqCst);
        }
        self.control.disconnect();
        // 读线程用 PeekNamedPipe 轮询（不挂起阻塞 ReadFile），会在 ≤5 ms 内看到 stop。
        let mut stopped = self.shared.wait_stopped(CLOSE_GRACE);
        if !stopped {
            let kill = self.shared.kill.lock().ok().and_then(|slot| slot.clone());
            if let Some(kill) = kill {
                kill();
            }
            stopped = self.shared.wait_stopped(Duration::from_secs(2));
        }
        let _ = stopped;
        // 停写线程。
        let sender = self.writer_tx.lock().ok().and_then(|mut slot| slot.take());
        drop(sender);
        let writer = self.writer.lock().ok().and_then(|mut slot| slot.take());
        if let Some(writer) = writer {
            let _ = writer.join();
        }
        let reader = self.reader.lock().ok().and_then(|mut slot| slot.take());
        if let Some(reader) = reader {
            // 读线程只可能在管道仍异常挂起时未结束；此时不阻塞关闭（线程随进程退出回收）。
            if self.reader_done.load(Ordering::SeqCst) {
                let _ = reader.join();
            }
        }
        let parts = self.process.lock().ok().and_then(|mut slot| slot.take());
        if let Some(parts) = parts {
            let _ = parts.monitor.join();
            if let Some(stderr) = parts.stderr {
                let _ = stderr.join();
            }
            // 关闭 Job Object（KILL_ON_JOB_CLOSE）并回收 Child 句柄。
            drop(parts.job);
            drop(parts.child);
        }
        // 提前断开仍未完成的请求（异常/正常关闭路径都会）。
        self.shared.mark_stopped();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn reader_loop(shared: Arc<Shared>, mut reader: Box<dyn LineReader>) {
    loop {
        match reader.read_line() {
            Ok(Some(line)) => {
                if shared.closing.load(Ordering::SeqCst) {
                    continue;
                }
                match HostMessage::from_line(&line) {
                    Ok(message) => handle_message(&shared, message),
                    Err(error) => {
                        shared.fail_protocol(error);
                        shared.mark_stopped();
                        break;
                    }
                }
            }
            Ok(None) => {
                shared.mark_stopped();
                break;
            }
            Err(error) => {
                if !shared.closing.load(Ordering::SeqCst) {
                    shared.fail_protocol(SidecarError::protocol(format!(
                        "助手进程通信中断：{error}"
                    )));
                }
                shared.mark_stopped();
                break;
            }
        }
    }
}

fn handle_message(shared: &Arc<Shared>, message: HostMessage) {
    if message.kind == "ready" {
        let ready = ReadyInfo::from_message(&message);
        shared.set_ready(ready.clone());
        if let Some(startup) = shared.take_startup() {
            let _ = startup.send(Ok(ready.clone()));
        }
        shared.observer.record(
            DiagnosticLevel::Info,
            "sidecar",
            "助手宿主已就绪",
            json!({ "node": ready.node, "pi": ready.pi, "pid": shared.pid() }),
        );
        return;
    }
    if message.kind == "reply" {
        let sender = shared
            .pending
            .lock()
            .ok()
            .and_then(|mut pending| pending.remove(&message.id));
        if let Some(sender) = sender {
            let result = match &message.error {
                Some(error) => Err(SidecarError::new(SidecarErrorKind::Host, error.clone())),
                None => Ok(message.data.clone().unwrap_or(Value::Null)),
            };
            let _ = sender.send(result);
        }
        return;
    }
    shared.push_event(message);
}

fn writer_loop(shared: Arc<Shared>, writer: Arc<dyn LineWriter>, receiver: mpsc::Receiver<String>) {
    while let Ok(line) = receiver.recv() {
        if let Err(error) = writer.write_line(&line) {
            if !shared.closing.load(Ordering::SeqCst) {
                shared.fail_protocol(SidecarError::new(
                    SidecarErrorKind::Write,
                    format!("助手进程通信写入失败：{error}"),
                ));
            }
            shared.mark_stopped();
            break;
        }
    }
}

// ---------------------------------------------------------------------------
// SidecarClient
// ---------------------------------------------------------------------------

/// 助手侧车客户端（`AgentClient`）。
pub struct SidecarClient {
    paths: SidecarPaths,
    root: PathBuf,
    options: SidecarOptions,
    observer: Arc<dyn SidecarObserver>,
    session: Mutex<Option<Arc<Session>>>,
    start_lock: Mutex<()>,
    #[cfg(test)]
    test_transport: Mutex<Option<TestTransport>>,
}

#[cfg(test)]
struct TestTransport {
    reader: Box<dyn LineReader>,
    writer: Arc<dyn LineWriter>,
    control: Arc<dyn ChannelControl>,
    kill: Arc<dyn Fn() + Send + Sync>,
}

impl SidecarClient {
    /// 新建（不启动进程；首次 `request`/`start` 才 spawn）。
    pub fn new(
        paths: SidecarPaths,
        root: impl Into<PathBuf>,
        options: SidecarOptions,
        observer: Arc<dyn SidecarObserver>,
    ) -> Self {
        Self {
            paths,
            root: root.into(),
            options,
            observer,
            session: Mutex::new(None),
            start_lock: Mutex::new(()),
            #[cfg(test)]
            test_transport: Mutex::new(None),
        }
    }

    /// 按当前构建定位并新建。
    pub fn discover(
        root: impl Into<PathBuf>,
        options: SidecarOptions,
        observer: Arc<dyn SidecarObserver>,
    ) -> Self {
        Self::new(SidecarPaths::discover(), root, options, observer)
    }

    /// 解析出的路径。
    pub fn paths(&self) -> &SidecarPaths {
        &self.paths
    }

    /// 数据根。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 启动宿主并等待 `ready`（幂等）。返回就绪版本。
    pub fn start(&self) -> Result<ReadyInfo, SidecarError> {
        let _guard = self.start_lock.lock().map_err(|_| SidecarError::spawn())?;
        if let Some(session) = self.current_session() {
            if session.shared.running() {
                return match session.shared.ready() {
                    Some(ready) => Ok(ready),
                    None => Err(SidecarError::new(
                        SidecarErrorKind::Spawn,
                        "助手正在启动，请稍后重试",
                    )),
                };
            }
            // 上一次崩溃/关闭留下的会话：回收后再按需重启（TS `onExit` 清空 child）。
            if let Some(stale) = self.take_session() {
                stale.shutdown();
            }
        }
        if !self.paths.available() {
            self.observer.record(
                DiagnosticLevel::Error,
                "sidecar",
                "助手运行组件缺失",
                json!({
                    "node": self.paths.node.display().to_string(),
                    "host": self.paths.host.display().to_string(),
                    "missing": self.paths.missing(),
                }),
            );
            return Err(SidecarError::missing());
        }
        let shared = Shared::new(self.observer.clone());
        let (startup_tx, startup_rx) = mpsc::channel();
        if let Ok(mut slot) = shared.startup.lock() {
            *slot = Some(startup_tx);
        }
        self.observer.record(
            DiagnosticLevel::Info,
            "sidecar",
            "准备启动助手宿主",
            json!({
                "node": self.paths.node.display().to_string(),
                "host": self.paths.host.display().to_string(),
                "root": self.root.display().to_string(),
            }),
        );
        let (reader, writer, control, kill, process, pid) = match self.acquire_transport(&shared) {
            Ok(parts) => parts,
            Err(error) => {
                self.observer.record(
                    DiagnosticLevel::Error,
                    "sidecar",
                    "助手进程启动失败",
                    json!({ "code": error.code(), "error": error.message }),
                );
                return Err(error);
            }
        };
        shared.set_running(pid);
        shared.install(control.clone(), kill.clone());
        let reader_done = Arc::new(AtomicBool::new(false));
        let reader_done_thread = reader_done.clone();
        let threads = (|| {
            let (sender, receiver) = mpsc::channel::<String>();
            let shared_writer = shared.clone();
            let writer = thread::Builder::new()
                .name("sidecar-writer".to_string())
                .spawn(move || writer_loop(shared_writer, writer, receiver))
                .map_err(|error| SidecarError::new(SidecarErrorKind::Spawn, error.to_string()))?;
            let shared_reader = shared.clone();
            let reader = thread::Builder::new()
                .name("sidecar-reader".to_string())
                .spawn(move || {
                    reader_loop(shared_reader, reader);
                    reader_done_thread.store(true, Ordering::SeqCst);
                })
                .map_err(|error| SidecarError::new(SidecarErrorKind::Spawn, error.to_string()))?;
            Ok::<_, SidecarError>((sender, writer, reader))
        })();
        let (sender, writer_handle, reader_handle) = match threads {
            Ok(threads) => threads,
            Err(error) => {
                kill();
                return Err(error);
            }
        };
        let session = Arc::new(Session {
            shared: shared.clone(),
            writer_tx: Mutex::new(Some(sender)),
            reader: Mutex::new(Some(reader_handle)),
            writer: Mutex::new(Some(writer_handle)),
            reader_done,
            control,
            process: Mutex::new(process),
            stopped: AtomicBool::new(false),
        });
        match startup_rx.recv_timeout(self.options.startup_timeout) {
            Ok(Ok(ready)) => {
                if let Some((expected_node, expected_pi)) = runtime_versions() {
                    if ready.node != expected_node || ready.pi != expected_pi {
                        self.observer.record(
                            DiagnosticLevel::Error,
                            "sidecar",
                            "助手运行组件版本不匹配",
                            json!({
                                "node": ready.node,
                                "pi": ready.pi,
                                "expectedNode": expected_node,
                                "expectedPi": expected_pi,
                            }),
                        );
                        session.abort();
                        return Err(SidecarError::version_mismatch());
                    }
                }
                if let Ok(mut slot) = self.session.lock() {
                    *slot = Some(session);
                }
                Ok(ready)
            }
            Ok(Err(error)) => {
                self.observer.record(
                    DiagnosticLevel::Error,
                    "sidecar",
                    "助手宿主启动失败",
                    json!({
                        "code": error.code(),
                        "error": error.message,
                        "startup": shared.stderr_tail(),
                    }),
                );
                session.abort();
                Err(error)
            }
            Err(_) => {
                self.observer.record(
                    DiagnosticLevel::Error,
                    "sidecar",
                    "助手进程未就绪",
                    json!({
                        "stage": "initialize",
                        "timeoutMs": self.options.startup_timeout.as_millis() as u64,
                        "startup": shared.stderr_tail(),
                    }),
                );
                session.abort();
                Err(SidecarError::startup_timeout())
            }
        }
    }

    /// 发起一次请求（自动 `start`）。`timeout` 覆盖默认单请求超时。
    pub fn request(
        &self,
        request_type: RequestType,
        session_id: &str,
        task_id: Option<&str>,
        data: Option<Value>,
        timeout: Option<Duration>,
    ) -> Result<Value, SidecarError> {
        self.start()?;
        let session = self.current_session().ok_or_else(SidecarError::closed)?;
        session.request(
            request_type,
            session_id,
            task_id,
            data,
            timeout.unwrap_or(self.options.request_timeout),
        )
    }

    /// 取消一个正在执行的任务（只发不等回复；未运行返回 `false`）。
    pub fn cancel(&self, session_id: &str, task_id: &str) -> Result<bool, SidecarError> {
        let Some(session) = self.current_session() else {
            return Ok(false);
        };
        session.cancel(session_id, task_id)
    }

    /// 应答宿主的 RPC 请求（`tool` / `model` / `extension-ui`）。
    ///
    /// 助手服务在事件泵里用这条通道把工具执行结果、模型结果回传宿主；
    /// 未运行时返回「助手已关闭」。
    pub fn reply(
        &self,
        id: &str,
        data: Option<Value>,
        error: Option<&str>,
    ) -> Result<(), SidecarError> {
        let Some(session) = self.current_session() else {
            return Err(SidecarError::closed());
        };
        session.reply(id, data.as_ref(), error)
    }

    /// 模型流式增量（对应宿主 `delta` 消息）。
    pub fn send_delta(&self, id: &str, text: &str) -> Result<(), SidecarError> {
        let Some(session) = self.current_session() else {
            return Err(SidecarError::closed());
        };
        session.delta(id, text)
    }

    /// 取走最多 `limit` 条宿主事件。
    pub fn take_events(&self, limit: usize) -> Vec<HostMessage> {
        match self.session.lock() {
            Ok(session) => session
                .as_ref()
                .map(|session| session.shared.take_events(limit))
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    }

    /// 关闭宿主（幂等；Drop 也会调用）。
    pub fn close(&self) {
        if let Ok(_guard) = self.start_lock.lock() {
            let session = self.take_session();
            if let Some(session) = session {
                session.shutdown();
            }
        }
    }

    /// 当前状态（不启动进程）。
    pub fn status(&self) -> SidecarStatus {
        let session = self.session.lock().ok().and_then(|slot| slot.clone());
        let (running, ready, pid, last_error) = match session.as_ref() {
            Some(session) => {
                let shared = &session.shared;
                let state = shared.state.lock().ok();
                let running = state.as_ref().map(|state| state.running).unwrap_or(false);
                let ready = state.as_ref().and_then(|state| state.ready.clone());
                let pid = state.as_ref().and_then(|state| state.pid);
                let last_error = state.as_ref().and_then(|state| state.last_error.clone());
                (running, ready, pid, last_error)
            }
            None => (false, None, None, None),
        };
        let ready_for_status = ready
            .clone()
            .or_else(|| session.as_ref().and_then(|session| session.shared.ready()));
        SidecarStatus {
            available: self.paths.available(),
            running,
            pid,
            node: ready_for_status.as_ref().map(|ready| ready.node.clone()),
            pi: ready_for_status.as_ref().map(|ready| ready.pi.clone()),
            pending: session
                .as_ref()
                .map(|session| session.shared.pending_count())
                .unwrap_or(0),
            events: session
                .as_ref()
                .map(|session| session.shared.event_count())
                .unwrap_or(0),
            last_error: last_error.as_ref().map(|error| error.message.clone()),
            last_code: last_error.as_ref().map(|error| error.code().to_string()),
            node_path: self.paths.node.display().to_string(),
            host_path: self.paths.host.display().to_string(),
            root: self.root.display().to_string(),
        }
    }

    fn take_session(&self) -> Option<Arc<Session>> {
        self.session.lock().ok().and_then(|mut slot| slot.take())
    }

    fn current_session(&self) -> Option<Arc<Session>> {
        self.session.lock().ok().and_then(|slot| slot.clone())
    }

    #[cfg(test)]
    fn use_test_transport(&self, transport: TestTransport) {
        if let Ok(mut slot) = self.test_transport.lock() {
            *slot = Some(transport);
        }
    }

    #[cfg(test)]
    fn acquire_transport(
        &self,
        _shared: &Arc<Shared>,
    ) -> Result<
        (
            Box<dyn LineReader>,
            Arc<dyn LineWriter>,
            Arc<dyn ChannelControl>,
            Arc<dyn Fn() + Send + Sync>,
            Option<transport::ProcessParts>,
            u32,
        ),
        SidecarError,
    > {
        let transport = self
            .test_transport
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
            .ok_or_else(|| {
                SidecarError::new(
                    SidecarErrorKind::Spawn,
                    "测试未注入假传输（默认测试不 spawn 真实宿主）",
                )
            })?;
        Ok((
            transport.reader,
            transport.writer,
            transport.control,
            transport.kill,
            None,
            4242,
        ))
    }

    #[cfg(not(test))]
    fn acquire_transport(
        &self,
        shared: &Arc<Shared>,
    ) -> Result<
        (
            Box<dyn LineReader>,
            Arc<dyn LineWriter>,
            Arc<dyn ChannelControl>,
            Arc<dyn Fn() + Send + Sync>,
            Option<transport::ProcessParts>,
            u32,
        ),
        SidecarError,
    > {
        let spawned = transport::spawn(shared, &self.paths, &self.root, &self.options)?;
        let pid = spawned.process.pid;
        Ok((
            spawned.reader,
            spawned.writer,
            spawned.control,
            spawned.kill,
            Some(spawned.process),
            pid,
        ))
    }
}

impl Drop for SidecarClient {
    fn drop(&mut self) {
        self.close();
    }
}

/// 内嵌运行时配置里的 (nodeVersion, piVersion)。
fn runtime_versions() -> Option<(String, String)> {
    static VERSIONS: std::sync::OnceLock<Option<(String, String)>> = std::sync::OnceLock::new();
    VERSIONS
        .get_or_init(|| {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Config {
                node_version: String,
                pi_version: String,
            }
            serde_json::from_str::<Config>(AGENT_RUNTIME_CONFIG)
                .ok()
                .map(|config| (config.node_version, config.pi_version))
        })
        .clone()
}

#[cfg(test)]
mod tests;
