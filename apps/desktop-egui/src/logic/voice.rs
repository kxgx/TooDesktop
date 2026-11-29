//! 本地语音引擎桥（`native/voice-engine` 的 `too-voice.exe`）。
//!
//! 规范来源：
//! - 进程与协议：`packages/ai/too-voice.ts`（NDJSON；`{id,op,…}` 请求 / `{id,ok,…}` 应答 /
//!   `{event,…}` 事件）、`native/voice-engine/Program.cs`（`--root`/`--models`/`--bundled`，
//!   `ready`/`state`/`wake`/`utterance`/`transcribe`/`error` 事件）；
//! - 路径与启动：`apps/desktop/main/index.ts:414,493-505`（`data/tuling-voice`、
//!   `<exeDir>/resources/voice-engine`、开发态 `native/voice-engine/bin/publish/win-x64`，
//!   `DOTNET_ROOT` 指向随应用发布的 .NET 运行时）；
//! - 模型目录：`native/voice-engine/Models.cs`（`models/{asr,vad,wake,voice}`）与
//!   `packages/ai/*` 的 `models/{tts,voice}` 约定（Rust 侧两者都认）；
//! - 进程树：`logic/sidecar.rs` 的 Job Object（`KILL_ON_JOB_CLOSE`）先例。
//!
//! **默认不启动子进程**：`cargo test` 里 [`VoiceClient::start`] 在
//! `TOO_TEST_SPAWN_VOICE=1` 未设置时直接返回「缺少本地语音组件」。真实引擎用例全部
//! `#[ignore]`，用 `cargo test -- --include-ignored --test-threads=1` 跑。
//!
//! **模型/引擎缺失是普通状态，不是错误**：[`VoicePaths::health`] 只读文件系统，
//! 不建目录、不起进程；`语音引擎未安装` / `语音模型未下载` 直接交给设置屏显示，
//! 文字聊天等主流程不受影响。

use std::collections::{HashMap, VecDeque};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use uuid::Uuid;

use super::{current_exe, models, repo_root};

/// 显式指定 `too-voice.exe`（排障/测试；直接生效，不校验存在性）。
pub const ENV_VOICE_EXE: &str = "TOO_VOICE_EXE";
/// 语音引擎数据目录覆盖（默认 `<dataDir>/tuling-voice`）。
pub const ENV_VOICE_ROOT: &str = "TOO_VOICE_ROOT";
/// 语音引擎模型目录覆盖（默认 `<dataDir>/models`）。
pub const ENV_VOICE_MODELS: &str = "TOO_VOICE_MODELS";
/// 随应用发布的小模型目录覆盖（默认 `resources/voice/bundled-models`）。
pub const ENV_VOICE_BUNDLED: &str = "TOO_VOICE_BUNDLED";
/// 随应用发布的 .NET 运行时覆盖（默认 `resources/dotnet` / `.runtime/dotnet`）。
pub const ENV_DOTNET_ROOT: &str = "TOO_DOTNET_ROOT";
/// 测试里允许真实 spawn 的开关（与 `logic/core.rs` 的守卫同一思路）。
pub const ENV_TEST_SPAWN: &str = "TOO_TEST_SPAWN_VOICE";

/// 引擎可执行文件名。
pub const EXE_NAME: &str = "too-voice.exe";
/// 引擎数据目录名（`<dataDir>/tuling-voice`）。
pub const VOICE_DIR: &str = "tuling-voice";
/// 启动后必须在这段时间内收到 `{"ready":true,…}`（上游没有握手超时，Rust 侧护栏）。
pub const STARTUP_TIMEOUT: Duration = Duration::from_secs(20);
/// 普通请求超时（status/listen/devices/transcribed 等）。
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// 合成请求超时：首次加载 TTS 模型在慢机器上可能更久。
pub const SYNTHESIZE_TIMEOUT: Duration = Duration::from_secs(120);
/// 正常关闭：先关 stdin 让引擎收尾，最多等这么久再 Job 级联终止。
pub const STOP_GRACE: Duration = Duration::from_secs(3);
/// 单次合成文本上限（引擎 `Program.cs:96`）。
pub const MAX_SPEECH_CHARS: usize = 1200;

/// 缺少本地语音组件（`too-voice.exe` 不存在/起不来）。
pub const MSG_COMPONENT_MISSING: &str = "缺少本地语音组件";
/// 设置屏降级文案：引擎不存在。
pub const MSG_ENGINE_MISSING: &str = "语音引擎未安装";
/// 设置屏降级文案：模型目录缺失。
pub const MSG_MODELS_MISSING: &str = "语音模型未下载";
/// 模型缺失时指向的下载入口。
pub const MSG_MODELS_HINT: &str = "去「设置 → 模型」下载";
/// 引擎缺失时指向的修复入口。
pub const MSG_ENGINE_HINT: &str = "请重新安装应用";
/// 引擎与模型都就位。
pub const MSG_ENGINE_READY: &str = "语音引擎已就绪";
/// 引擎给了失败但没有文案时的兜底（与 `too-voice.ts:44` 同一句）。
pub const MSG_PROCESS_FAILED: &str = "本地语音处理失败";
/// 没有在超时内 ready。
pub const MSG_STARTUP_TIMEOUT: &str = "本地语音组件启动超时";
/// 请求在超时内没有应答（Rust 侧护栏；上游 `TooVoiceEngine` 无此文案）。
pub const MSG_REQUEST_TIMEOUT: &str = "本地语音组件响应超时，请重试";
/// `speechPath` 的非法 id（与 `too-voice.ts:30` 同一句）。
pub const MSG_INVALID_SPEECH: &str = "无效语音";
/// 合成文本为空/过长（与 `Program.cs:96` 同一句）。
pub const MSG_TEXT_INVALID: &str = "朗读文本为空或过长";

/// Windows 启动子进程不弹控制台（等价 `windowsHide: true`）。
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 语音桥错误分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceErrorKind {
    /// 找不到可执行文件/组件。
    Missing,
    /// 进程创建失败。
    Spawn,
    /// 启动后没有 ready。
    StartupTimeout,
    /// 进程退出/停止。
    Exited,
    /// 请求超时。
    Timeout,
    /// 协议/参数非法。
    Protocol,
    /// 写入 stdin 失败。
    Write,
    /// 引擎返回的业务错误。
    Failed,
    /// 调用方主动停止。
    Closed,
}

impl VoiceErrorKind {
    /// 机器码（诊断/测试用）。
    pub const fn code(self) -> &'static str {
        match self {
            VoiceErrorKind::Missing => "missing",
            VoiceErrorKind::Spawn => "spawn",
            VoiceErrorKind::StartupTimeout => "startup_timeout",
            VoiceErrorKind::Exited => "exited",
            VoiceErrorKind::Timeout => "timeout",
            VoiceErrorKind::Protocol => "protocol",
            VoiceErrorKind::Write => "write",
            VoiceErrorKind::Failed => "failed",
            VoiceErrorKind::Closed => "closed",
        }
    }
}

/// 语音桥错误：保留机器码 + 已本地化的用户文案。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceError {
    /// 分类。
    pub kind: VoiceErrorKind,
    /// 可直接展示给用户的文案。
    pub message: String,
}

impl VoiceError {
    /// 构造。
    pub fn new(kind: VoiceErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    /// 缺少组件。
    pub fn missing_component() -> Self {
        Self::new(VoiceErrorKind::Missing, MSG_COMPONENT_MISSING)
    }

    /// 进程退出（文案与 `too-voice.ts:55` 一致）。
    pub fn stopped(code: Option<i32>) -> Self {
        Self::new(VoiceErrorKind::Exited, stopped_message(code))
    }

    /// 请求超时。
    pub fn request_timeout() -> Self {
        Self::new(VoiceErrorKind::Timeout, MSG_REQUEST_TIMEOUT)
    }

    /// 协议/参数非法。
    pub fn protocol(message: impl Into<String>) -> Self {
        Self::new(VoiceErrorKind::Protocol, message)
    }

    /// 引擎业务失败。
    pub fn failed(message: impl Into<String>) -> Self {
        Self::new(VoiceErrorKind::Failed, message)
    }

    /// 主动停止。
    pub fn closed() -> Self {
        Self::new(VoiceErrorKind::Closed, stopped_message(None))
    }
}

impl std::fmt::Display for VoiceError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for VoiceError {}

fn stopped_message(code: Option<i32>) -> String {
    // 上游是 `'本地语音组件已停止（' + code + '）'`；没有退出码时 JS 会拼出 null。
    let code = code
        .map(|code| code.to_string())
        .unwrap_or_else(|| "null".to_string());
    format!("本地语音组件已停止（{code}）")
}

/// 引擎阶段（设置屏「引擎状态」）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EnginePhase {
    /// 找不到 exe。
    #[default]
    Missing,
    /// 已安装但未启动。
    Stopped,
    /// 已拉起、等 ready。
    Starting,
    /// 已就绪。
    Ready,
    /// 启动失败或意外退出。
    Faulted,
}

impl EnginePhase {
    /// 中文状态。
    pub const fn label(self) -> &'static str {
        match self {
            EnginePhase::Missing => MSG_ENGINE_MISSING,
            EnginePhase::Stopped => "语音引擎未启动",
            EnginePhase::Starting => "语音引擎启动中…",
            EnginePhase::Ready => "语音引擎运行中",
            EnginePhase::Faulted => "语音引擎出错",
        }
    }
}

/// 引擎 `models` 状态（`{"asr":null|"错误文案",…}`）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VoiceModels {
    /// 模型根目录（引擎回填）。
    pub root: Option<PathBuf>,
    /// ASR 缺失文案；`None` = 就绪。
    pub asr: Option<String>,
    /// VAD 缺失文案。
    pub vad: Option<String>,
    /// 唤醒词缺失文案。
    pub wake: Option<String>,
    /// 合成（引擎 `voice`；兼容 `tts`）缺失文案。
    pub voice: Option<String>,
}

impl VoiceModels {
    /// 从 `models` 对象解析（非字符串按缺失处理；未知键忽略）。
    pub fn from_value(value: &Value) -> Self {
        let mut models = Self::default();
        let Some(map) = value.as_object() else {
            return models;
        };
        models.root = map.get("root").and_then(Value::as_str).map(PathBuf::from);
        let slot = |key: &str| -> Option<String> {
            match map.get(key) {
                None | Some(Value::Null) => None,
                Some(Value::String(text)) => Some(text.clone()),
                Some(_) => Some("模型状态未知".to_string()),
            }
        };
        models.asr = slot("asr");
        models.vad = slot("vad");
        models.wake = slot("wake");
        models.voice = slot("voice").or_else(|| slot("tts"));
        models
    }

    /// 四个部件是否全部就绪。
    pub fn is_ready(&self) -> bool {
        self.asr.is_none() && self.vad.is_none() && self.wake.is_none() && self.voice.is_none()
    }

    /// 缺失的部件（显示名，`asr/vad/wake/voice` 顺序）。
    pub fn missing_labels(&self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        if self.asr.is_some() {
            missing.push("语音识别");
        }
        if self.vad.is_some() {
            missing.push("语音端点检测");
        }
        if self.wake.is_some() {
            missing.push("唤醒词");
        }
        if self.voice.is_some() {
            missing.push("语音合成");
        }
        missing
    }
}

/// `ready` 行（`Program.cs:24`）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReadyInfo {
    /// 引擎版本。
    pub version: Option<String>,
    /// 引擎架构（`x64`/`arm64`）。
    pub arch: Option<String>,
    /// 模型状态。
    pub models: VoiceModels,
}

/// 一条 NDJSON 的解析结果。
#[derive(Debug, Clone, PartialEq)]
pub enum ParsedLine {
    /// `{"ready":true,…}`。
    Ready(ReadyInfo),
    /// `{"event":…}`。
    Event(VoiceEvent),
    /// `{"id","ok",…}` 应答。
    Response {
        /// 请求 id。
        id: String,
        /// 成功时是应答对象（含 id/ok 之外的全部字段），失败时是错误文案。
        result: Result<Value, String>,
    },
    /// 空行/非 JSON/未知事件：忽略（与上游 `try { JSON.parse } catch { return }` 一致）。
    Noise,
}

/// 引擎推送事件（上游 `VoiceEvent` + 任务要求的统一命名）。
///
/// 线协议里没有 `asr-partial`/`tts-audio`/`tts-done`：它们由[`parse_line`]的宽容分支
/// 识别（未来引擎若推送）以及 [`VoiceClient::synthesize`] 从应答派生；`utterance` 映射为
/// [`VoiceEvent::AsrFinal`]，`error` 映射为 [`VoiceEvent::Fault`]。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceEvent {
    /// 引擎就绪（`ready`）。
    Ready(ReadyInfo),
    /// 监听状态（`state`：off/sleeping/awake/hearing/thinking）。
    State {
        /// 原始状态串。
        state: String,
    },
    /// 唤醒（`wake`）。
    Wake {
        /// 命中的唤醒词。
        keyword: String,
    },
    /// 识别中间结果（`asr-partial`；当前 .NET 引擎不推送）。
    AsrPartial {
        /// 中间文本。
        text: String,
    },
    /// 识别完成（`utterance` / `asr-final`）。
    AsrFinal {
        /// 最终文本。
        text: String,
    },
    /// 在线识别请求（`transcribe`；调用方要回 `transcribed`）。
    Transcribe {
        /// 请求 id。
        rid: String,
        /// 句子 WAV 路径。
        path: PathBuf,
    },
    /// 合成音频文件已生成（从 `synthesize` 应答派生）。
    TtsAudio {
        /// 语音 id。
        speech_id: String,
        /// WAV 路径。
        path: PathBuf,
    },
    /// 合成完成（从 `synthesize` 应答派生；当前引擎无流式播放回执）。
    TtsDone {
        /// 语音 id。
        speech_id: String,
    },
    /// 引擎报错/故障（`error` / `fault`）。
    Fault {
        /// 用户文案。
        message: String,
    },
}

impl VoiceEvent {
    /// 最近事件的一行中文（设置屏“最近事件”）。
    pub fn display_text(&self) -> String {
        match self {
            VoiceEvent::Ready(_) => MSG_ENGINE_READY.to_string(),
            VoiceEvent::State { state } => match state.as_str() {
                "off" => "语音已停止".to_string(),
                "sleeping" => "等待唤醒".to_string(),
                "awake" | "hearing" => "正在聆听".to_string(),
                "thinking" => "正在识别".to_string(),
                other if other.is_empty() => "语音状态更新".to_string(),
                other => format!("语音状态：{other}"),
            },
            VoiceEvent::Wake { keyword } => format!("听到唤醒词「{keyword}」"),
            VoiceEvent::AsrPartial { text } => format!("识别中：{text}"),
            VoiceEvent::AsrFinal { text } => format!("识别：{text}"),
            VoiceEvent::Transcribe { .. } => "正在在线识别…".to_string(),
            VoiceEvent::TtsAudio { .. } => "已生成语音".to_string(),
            VoiceEvent::TtsDone { .. } => "朗读完成".to_string(),
            VoiceEvent::Fault { message } => format!("出错：{message}"),
        }
    }
}

/// 解析一行 NDJSON。空行/非法 JSON/未知消息返回 [`ParsedLine::Noise`]。
pub fn parse_line(line: &str) -> ParsedLine {
    let text = line.trim();
    if text.is_empty() {
        return ParsedLine::Noise;
    }
    let Ok(Value::Object(object)) = serde_json::from_str::<Value>(text) else {
        return ParsedLine::Noise;
    };
    if object.get("ready").and_then(Value::as_bool) == Some(true) {
        return ParsedLine::Ready(ready_from(&object));
    }
    if let Some(event) = event_from(&object) {
        return ParsedLine::Event(event);
    }
    let id = object.get("id").and_then(Value::as_str).map(str::to_string);
    let ok = object.get("ok").and_then(Value::as_bool);
    if let (Some(id), Some(ok)) = (id, ok) {
        let result = if ok {
            Ok(Value::Object(object))
        } else {
            let message = object
                .get("error")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .unwrap_or(MSG_PROCESS_FAILED);
            Err(message.to_string())
        };
        return ParsedLine::Response { id, result };
    }
    ParsedLine::Noise
}

fn ready_from(object: &Map<String, Value>) -> ReadyInfo {
    ReadyInfo {
        version: object
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_string),
        arch: object
            .get("arch")
            .and_then(Value::as_str)
            .map(str::to_string),
        models: object
            .get("models")
            .map(VoiceModels::from_value)
            .unwrap_or_default(),
    }
}

fn event_from(object: &Map<String, Value>) -> Option<VoiceEvent> {
    let name = object.get("event").and_then(Value::as_str)?;
    let text = |key: &str| -> String {
        object
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    Some(match name {
        "state" => VoiceEvent::State {
            state: text("state"),
        },
        "wake" => VoiceEvent::Wake {
            keyword: text("keyword"),
        },
        "utterance" | "asr-final" => VoiceEvent::AsrFinal { text: text("text") },
        "asr-partial" => VoiceEvent::AsrPartial { text: text("text") },
        "transcribe" => VoiceEvent::Transcribe {
            rid: text("rid"),
            path: PathBuf::from(text("path")),
        },
        "tts-audio" => VoiceEvent::TtsAudio {
            speech_id: text("speechId"),
            path: PathBuf::from(text("path")),
        },
        "tts-done" => VoiceEvent::TtsDone {
            speech_id: text("speechId"),
        },
        "error" | "fault" => VoiceEvent::Fault {
            message: object
                .get("message")
                .and_then(Value::as_str)
                .filter(|message| !message.is_empty())
                .unwrap_or(MSG_PROCESS_FAILED)
                .to_string(),
        },
        _ => return None,
    })
}

/// 单个语音模型部件（降级文案用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceModelPart {
    /// `models/asr`。
    Asr,
    /// `models/vad`（或 bundled）。
    Vad,
    /// `models/wake`（或 bundled）。
    Wake,
    /// `models/tts` 或 `models/voice`。
    Tts,
}

impl VoiceModelPart {
    /// 中文显示名。
    pub const fn label(self) -> &'static str {
        match self {
            VoiceModelPart::Asr => "语音识别",
            VoiceModelPart::Vad => "语音端点检测",
            VoiceModelPart::Wake => "唤醒词",
            VoiceModelPart::Tts => "语音合成",
        }
    }
}

/// 不启动引擎就能确定的健康状态（设置屏降级路径）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceHealth {
    /// 实际找到的 exe（`None` = 未安装）。
    pub engine: Option<PathBuf>,
    /// 缺失的模型部件（空 = 就绪）。
    pub missing_models: Vec<VoiceModelPart>,
    /// 检查的模型根（诊断用）。
    pub models_root: PathBuf,
}

impl VoiceHealth {
    /// 构造“全缺”状态（默认值/未探测）。
    pub fn unavailable(models_root: PathBuf) -> Self {
        Self {
            engine: None,
            missing_models: vec![
                VoiceModelPart::Asr,
                VoiceModelPart::Vad,
                VoiceModelPart::Wake,
                VoiceModelPart::Tts,
            ],
            models_root,
        }
    }

    /// exe 是否找到。
    pub fn engine_ready(&self) -> bool {
        self.engine.is_some()
    }

    /// 模型是否齐。
    pub fn models_ready(&self) -> bool {
        self.missing_models.is_empty()
    }

    /// 能否启动语音（引擎在且模型齐）。
    pub fn can_start(&self) -> bool {
        self.engine_ready() && self.models_ready()
    }

    /// 设置屏状态行：`语音引擎未安装` / `语音模型未下载` / `语音引擎已就绪`。
    pub fn status_text(&self) -> &'static str {
        if !self.engine_ready() {
            MSG_ENGINE_MISSING
        } else if !self.models_ready() {
            MSG_MODELS_MISSING
        } else {
            MSG_ENGINE_READY
        }
    }

    /// 状态行下面的入口提示。
    pub fn hint(&self) -> &'static str {
        if !self.engine_ready() {
            MSG_ENGINE_HINT
        } else if !self.models_ready() {
            MSG_MODELS_HINT
        } else {
            ""
        }
    }

    /// 诊断细节（缺了哪些部件）。
    pub fn detail(&self) -> String {
        if !self.engine_ready() {
            return "找不到 too-voice.exe（本地语音组件）".to_string();
        }
        if self.missing_models.is_empty() {
            return "语音识别、唤醒词与语音合成模型都已就位".to_string();
        }
        format!(
            "缺少：{}",
            self.missing_models
                .iter()
                .map(|part| part.label())
                .collect::<Vec<_>>()
                .join("、")
        )
    }
}

/// 引擎路径与运行目录（定位规则集中在这里，便于单测）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoicePaths {
    /// `too-voice.exe`（`TOO_VOICE_EXE` 覆盖或按候选找第一个存在的文件）。
    pub exe: Option<PathBuf>,
    /// 引擎数据目录（`<dataDir>/tuling-voice`）。
    pub root: PathBuf,
    /// 模型根（`<dataDir>/models`）。
    pub models: PathBuf,
    /// 随应用发布的小模型（`resources/voice/bundled-models`）。
    pub bundled: Option<PathBuf>,
    /// 随应用发布的 .NET 运行时（`resources/dotnet`）；`None` = 用系统运行时。
    pub dotnet_root: Option<PathBuf>,
}

impl VoicePaths {
    /// 以当前进程/环境定位（开发态与打包态同一套规则）。
    pub fn discover() -> Self {
        let data = models::data_dir();
        let models_dir = models::models_dir();
        Self::for_build(
            &current_exe(),
            std::env::var_os(ENV_VOICE_EXE).as_deref(),
            repo_root().as_deref(),
            &data,
            &models_dir,
            std::env::var_os(ENV_VOICE_ROOT).as_deref(),
            std::env::var_os(ENV_VOICE_MODELS).as_deref(),
            std::env::var_os(ENV_VOICE_BUNDLED).as_deref(),
            std::env::var_os(ENV_DOTNET_ROOT).as_deref(),
        )
    }

    /// [`VoicePaths::discover`] 的可注入版本（路径解析单测用）。
    ///
    /// 环境覆盖按上游语义**直接生效**（不校验文件存在性）；其余候选取第一个存在的文件/目录。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn for_build(
        exe: &Path,
        exe_override: Option<&OsStr>,
        repo: Option<&Path>,
        data_dir: &Path,
        models_dir: &Path,
        root_override: Option<&OsStr>,
        models_override: Option<&OsStr>,
        bundled_override: Option<&OsStr>,
        dotnet_override: Option<&OsStr>,
    ) -> Self {
        let exe = resolve_exe(exe, exe_override, repo);
        let root = match root_override.filter(|value| !value.is_empty()) {
            Some(raw) => PathBuf::from(raw),
            None => data_dir.join(VOICE_DIR),
        };
        let models = match models_override.filter(|value| !value.is_empty()) {
            Some(raw) => PathBuf::from(raw),
            None => models_dir.to_path_buf(),
        };
        let bundled = match bundled_override.filter(|value| !value.is_empty()) {
            Some(raw) => Some(PathBuf::from(raw)),
            None => bundled_candidates(exe.as_deref(), repo)
                .into_iter()
                .find(|path| path.is_dir()),
        };
        let dotnet_root = match dotnet_override.filter(|value| !value.is_empty()) {
            Some(raw) => Some(PathBuf::from(raw)),
            None => dotnet_candidates(exe.as_deref(), repo)
                .into_iter()
                .find(|path| has_dotnet(path)),
        };
        Self {
            exe,
            root,
            models,
            bundled,
            dotnet_root,
        }
    }

    /// `too-voice.exe` 是否存在。
    pub fn available(&self) -> bool {
        self.exe.as_ref().is_some_and(|path| path.is_file())
    }

    /// 不启动引擎的健康检查（只读文件系统）。
    pub fn health(&self) -> VoiceHealth {
        let engine = self.exe.as_ref().filter(|path| path.is_file()).cloned();
        let bundled = self.bundled.as_deref();
        let mut missing = Vec::new();
        if !has_asr(&self.models.join("asr")) {
            missing.push(VoiceModelPart::Asr);
        }
        if !has_vad(&self.models.join("vad"))
            && !bundled.is_some_and(|dir| has_vad(&dir.join("vad")))
        {
            missing.push(VoiceModelPart::Vad);
        }
        if !has_wake(&self.models.join("wake"))
            && !bundled.is_some_and(|dir| has_wake(&dir.join("wake")))
        {
            missing.push(VoiceModelPart::Wake);
        }
        if !has_tts(&self.models.join("tts")) && !has_tts(&self.models.join("voice")) {
            missing.push(VoiceModelPart::Tts);
        }
        VoiceHealth {
            engine,
            missing_models: missing,
            models_root: self.models.clone(),
        }
    }

    /// `speech/UUID 标识.wav`（拒绝路径穿越；与 `too-voice.ts:30` 同一校验）。
    pub fn speech_path(&self, id: &str) -> Result<PathBuf, VoiceError> {
        if !is_uuid(id) {
            return Err(VoiceError::protocol(MSG_INVALID_SPEECH));
        }
        Ok(self.root.join("speech").join(format!("{id}.wav")))
    }

    /// 引擎 stderr 落盘文件（`too-voice.ts:46` 的 `engine.log`）。
    pub fn log_path(&self) -> PathBuf {
        self.root.join("engine.log")
    }
}

fn resolve_exe(exe: &Path, override_value: Option<&OsStr>, repo: Option<&Path>) -> Option<PathBuf> {
    if let Some(raw) = override_value.filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(raw));
    }
    exe_candidates(exe, repo)
        .into_iter()
        .find(|path| path.is_file())
}

/// 候选 exe（按优先级；纯路径计算，不碰文件系统）。
pub(crate) fn exe_candidates(exe: &Path, repo: Option<&Path>) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(dir) = exe.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        // electron-builder `extraResources: native/voice-engine/bin/publish/win-x64 → voice-engine`。
        candidates.push(dir.join("resources").join("voice-engine").join(EXE_NAME));
        // 任务约定的打包态 `native/voice-engine/`（也接受 exe 同级目录）。
        candidates.push(
            dir.join("resources")
                .join("native")
                .join("voice-engine")
                .join(EXE_NAME),
        );
        candidates.push(dir.join("voice-engine").join(EXE_NAME));
        candidates.push(dir.join("native").join("voice-engine").join(EXE_NAME));
        // exe 位于仓库子目录时（例如 `install/`）向上兜底。
        for ancestor in dir.ancestors().skip(1).take(6) {
            candidates.push(publish_path(ancestor));
        }
    }
    if let Some(root) = repo {
        candidates.push(publish_path(root));
    }
    candidates
}

fn publish_path(root: &Path) -> PathBuf {
    root.join("native")
        .join("voice-engine")
        .join("bin")
        .join("publish")
        .join(publish_rid())
        .join(EXE_NAME)
}

const fn publish_rid() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "win-arm64"
    } else {
        "win-x64"
    }
}

fn bundled_candidates(exe: Option<&Path>, repo: Option<&Path>) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(dir) = exe.and_then(Path::parent) {
        candidates.push(dir.join("resources").join("voice").join("bundled-models"));
        candidates.push(dir.join("voice").join("bundled-models"));
    }
    if let Some(root) = repo {
        candidates.push(root.join("resources").join("voice").join("bundled-models"));
    }
    candidates
}

fn dotnet_candidates(exe: Option<&Path>, repo: Option<&Path>) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(dir) = exe.and_then(Path::parent) {
        candidates.push(dir.join("resources").join("dotnet"));
        candidates.push(dir.join("dotnet"));
    }
    if let Some(root) = repo {
        candidates.push(root.join(".runtime").join("dotnet"));
        candidates.push(root.join("resources").join("dotnet"));
    }
    candidates
}

fn has_dotnet(dir: &Path) -> bool {
    dir.join("dotnet.exe").is_file() || dir.join("dotnet").is_file()
}

fn is_uuid(id: &str) -> bool {
    Uuid::parse_str(id).is_ok()
        && id.len() == 36
        && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

// ---------------------------------------------------------------------------
// 模型目录探测（与 Models.cs 的判据同源，未启动引擎时的近似）
// ---------------------------------------------------------------------------

fn has_asr(dir: &Path) -> bool {
    has_extension(dir, "onnx") && has_dir_prefix(dir, "Qwen3")
}

fn has_vad(dir: &Path) -> bool {
    has_file_name(dir, "silero_vad.onnx")
}

fn has_wake(dir: &Path) -> bool {
    has_extension(dir, "onnx") && has_file_name(dir, "tokens.txt")
}

fn has_tts(dir: &Path) -> bool {
    has_extension(dir, "onnx") && has_file_name(dir, "tokens.txt")
}

fn walk(dir: &Path, depth: usize, predicate: &mut dyn FnMut(&Path) -> bool) -> bool {
    if depth > 4 {
        return false;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    let mut children = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if predicate(&path) {
            return true;
        }
        if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            children.push(path);
        }
    }
    children
        .iter()
        .any(|child| walk(child, depth + 1, predicate))
}

fn has_extension(dir: &Path, extension: &str) -> bool {
    walk(dir, 0, &mut |path| {
        path.extension()
            .and_then(OsStr::to_str)
            .is_some_and(|value| value.eq_ignore_ascii_case(extension))
            && path.is_file()
    })
}

fn has_file_name(dir: &Path, name: &str) -> bool {
    walk(dir, 0, &mut |path| {
        path.file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|value| value.eq_ignore_ascii_case(name))
            && path.is_file()
    })
}

fn has_dir_prefix(dir: &Path, prefix: &str) -> bool {
    walk(dir, 0, &mut |path| {
        path.is_dir()
            && path
                .file_name()
                .and_then(OsStr::to_str)
                .is_some_and(|value| value.starts_with(prefix))
    })
}

// ---------------------------------------------------------------------------
// 客户端
// ---------------------------------------------------------------------------

/// 引擎 `status` / `listen` 应答。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineStatus {
    /// 模型状态。
    pub models: VoiceModels,
    /// 是否正在监听。
    pub listening: bool,
    /// 麦克风名称（未开始时为空）。
    pub device: Option<String>,
}

/// `listen` 参数（对应 `Program.cs:138-153`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListenOptions {
    /// 是否需要唤醒词（`wake`）。
    pub wake: bool,
    /// 唤醒词（2–8 个汉字；空 = 引擎默认 `图零零`/`你好图零零`）。
    pub wake_words: Vec<String>,
    /// 麦克风设备名（空 = 系统默认）。
    pub microphone: String,
    /// 开发/测试：不打开麦克风（`noMicrophone`）。
    pub no_microphone: bool,
    /// 使用在线识别（`remote`；引擎发 `transcribe` 事件）。
    pub remote: bool,
}

impl Default for ListenOptions {
    fn default() -> Self {
        Self {
            wake: true,
            wake_words: Vec::new(),
            microphone: String::new(),
            no_microphone: false,
            remote: false,
        }
    }
}

/// `listen` 成功的应答。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListenResult {
    /// 实际打开的麦克风。
    pub device: Option<String>,
    /// 是否启用唤醒词。
    pub wake: bool,
}

/// 合成结果（`speech/UUID 标识.wav`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Speech {
    /// 语音 id。
    pub id: String,
    /// 落盘 WAV。
    pub path: PathBuf,
}

/// 引擎的实时状态快照（UI 每帧读取，不阻塞）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VoiceStatus {
    /// 引擎阶段。
    pub phase: EnginePhase,
    /// 是否正在监听。
    pub listening: bool,
    /// 麦克风名称。
    pub device: Option<String>,
    /// 模型状态（ready/status 回填）。
    pub models: VoiceModels,
    /// 最近一条事件。
    pub last_event: Option<VoiceEvent>,
    /// 最近一次错误（成功启动后清空）。
    pub last_error: Option<String>,
}

/// `too-voice.exe` 客户端：NDJSON 请求/应答 + 事件 + Job Object 级联。
pub struct VoiceClient {
    shared: Arc<VoiceShared>,
    start_gate: Mutex<()>,
    stop_gate: Mutex<()>,
}

impl VoiceClient {
    /// 用已定位的路径创建（不启动进程）。
    pub fn new(paths: VoicePaths) -> Self {
        Self {
            shared: Arc::new(VoiceShared::new(paths)),
            start_gate: Mutex::new(()),
            stop_gate: Mutex::new(()),
        }
    }

    /// 路径（诊断/测试）。
    pub fn paths(&self) -> &VoicePaths {
        &self.shared.paths
    }

    /// 当前状态快照。
    pub fn snapshot(&self) -> VoiceStatus {
        self.shared.lock_status().clone()
    }

    /// 取走已缓存事件（最多 64 条）。
    pub fn take_events(&self) -> Vec<VoiceEvent> {
        let mut events = self.shared.events.lock().unwrap_or_else(|e| e.into_inner());
        events.drain(..).collect()
    }

    /// 引擎 stderr 尾部（诊断用，最多 8000 字节）。
    pub fn stderr_tail(&self) -> String {
        let tail = self
            .shared
            .stderr_tail
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let bytes: Vec<u8> = tail.iter().copied().collect();
        String::from_utf8_lossy(&bytes).to_string()
    }

    /// 启动引擎并等待 `ready`（20 s）。
    pub fn start(&self) -> Result<ReadyInfo, VoiceError> {
        let _gate = self
            .start_gate
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if self.shared.lock_status().phase == EnginePhase::Ready {
            return Ok(ReadyInfo {
                version: None,
                arch: None,
                models: self.shared.lock_status().models.clone(),
            });
        }
        if !spawn_allowed() {
            let error = VoiceError::missing_component();
            self.shared.fail(&error);
            return Err(error);
        }
        let Some(exe) = self
            .shared
            .paths
            .exe
            .as_ref()
            .filter(|path| path.is_file())
            .cloned()
        else {
            let error = VoiceError::missing_component();
            self.shared.fail(&error);
            return Err(error);
        };
        if let Err(error) = fs::create_dir_all(&self.shared.paths.root) {
            let error = VoiceError::new(
                VoiceErrorKind::Spawn,
                format!("语音数据目录创建失败：{error}"),
            );
            self.shared.fail(&error);
            return Err(error);
        }
        // 上一轮若被 stop() 标记，重试时必须清掉，否则退出会被当成“主动停止”。
        self.shared.intentional.store(false, Ordering::SeqCst);
        let generation = self.shared.next_generation();
        let (ready_tx, ready_rx) = mpsc::channel();
        self.shared.set_starting(ready_tx);
        if let Err(error) = self.spawn_process(&exe, generation) {
            self.shared.fail(&error);
            return Err(error);
        }
        match ready_rx.recv_timeout(STARTUP_TIMEOUT) {
            Ok(Ok(info)) => Ok(info),
            Ok(Err(error)) => {
                self.shared.kill();
                Err(error)
            }
            Err(RecvTimeoutError::Timeout) => {
                let error = VoiceError::new(VoiceErrorKind::StartupTimeout, MSG_STARTUP_TIMEOUT);
                self.shared.fail(&error);
                self.shared.kill();
                Err(error)
            }
            Err(RecvTimeoutError::Disconnected) => {
                let error = VoiceError::stopped(None);
                self.shared.fail(&error);
                self.shared.kill();
                Err(error)
            }
        }
    }

    /// 发请求并等待同 id 应答；失败保留引擎的中文文案。
    pub fn request(
        &self,
        op: &str,
        data: Map<String, Value>,
        timeout: Duration,
    ) -> Result<Value, VoiceError> {
        self.start()?;
        let id = Uuid::new_v4().to_string();
        let (sender, receiver) = mpsc::channel();
        {
            let mut pending = self
                .shared
                .pending
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            pending.insert(id.clone(), sender);
        }
        let line = request_line(&id, op, &data);
        if let Err(error) = self.shared.write_line(&line) {
            if let Ok(mut pending) = self.shared.pending.lock() {
                pending.remove(&id);
            }
            return Err(error);
        }
        match receiver.recv_timeout(timeout) {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(error),
            Err(RecvTimeoutError::Timeout) => {
                if let Ok(mut pending) = self.shared.pending.lock() {
                    pending.remove(&id);
                }
                Err(VoiceError::request_timeout())
            }
            Err(RecvTimeoutError::Disconnected) => {
                if let Ok(mut pending) = self.shared.pending.lock() {
                    pending.remove(&id);
                }
                Err(VoiceError::stopped(None))
            }
        }
    }

    /// 引擎状态（`status` 指令）。
    pub fn engine_status(&self) -> Result<EngineStatus, VoiceError> {
        let value = self.request("status", Map::new(), REQUEST_TIMEOUT)?;
        let models = value
            .get("models")
            .map(VoiceModels::from_value)
            .unwrap_or_else(|| self.shared.lock_status().models.clone());
        let listening = value
            .get("listening")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let device = value
            .get("device")
            .and_then(Value::as_str)
            .filter(|device| !device.is_empty())
            .map(str::to_string);
        {
            let mut status = self.shared.lock_status();
            status.models = models.clone();
            status.listening = listening;
            status.device = device.clone();
        }
        Ok(EngineStatus {
            models,
            listening,
            device,
        })
    }

    /// 开始识别（`listen`）；`wake=false` 时一直听。
    pub fn start_listening(&self, options: &ListenOptions) -> Result<ListenResult, VoiceError> {
        let mut data = Map::new();
        data.insert("wake".to_string(), Value::Bool(options.wake));
        data.insert(
            "wakeWords".to_string(),
            Value::Array(
                options
                    .wake_words
                    .iter()
                    .map(|word| Value::String(word.clone()))
                    .collect(),
            ),
        );
        data.insert(
            "microphone".to_string(),
            Value::String(options.microphone.clone()),
        );
        if options.no_microphone {
            data.insert("noMicrophone".to_string(), Value::Bool(true));
        }
        if options.remote {
            data.insert("remote".to_string(), Value::Bool(true));
        }
        let value = self.request("listen", data, REQUEST_TIMEOUT)?;
        let result = ListenResult {
            device: value
                .get("device")
                .and_then(Value::as_str)
                .filter(|device| !device.is_empty())
                .map(str::to_string),
            wake: value
                .get("wake")
                .and_then(Value::as_bool)
                .unwrap_or(options.wake),
        };
        {
            let mut status = self.shared.lock_status();
            status.listening = true;
            status.device = result.device.clone();
        }
        Ok(result)
    }

    /// 停止识别（`stop-listening`）。
    pub fn stop_listening(&self) -> Result<(), VoiceError> {
        self.request("stop-listening", Map::new(), REQUEST_TIMEOUT)?;
        self.shared.lock_status().listening = false;
        Ok(())
    }

    /// 应用朗读时暂停/恢复麦克风（`pause`）。
    pub fn set_paused(&self, paused: bool) -> Result<(), VoiceError> {
        let mut data = Map::new();
        data.insert("on".to_string(), Value::Bool(paused));
        self.request("pause", data, REQUEST_TIMEOUT)?;
        Ok(())
    }

    /// 用户点击/打字时保持对话（`awake`）。
    pub fn keep_awake(&self) -> Result<(), VoiceError> {
        self.request("awake", Map::new(), REQUEST_TIMEOUT)?;
        Ok(())
    }

    /// 在线识别回执（回答 `transcribe` 事件）。
    pub fn transcribed(
        &self,
        rid: &str,
        text: Option<&str>,
        error: Option<&str>,
    ) -> Result<(), VoiceError> {
        let mut data = Map::new();
        data.insert("rid".to_string(), Value::String(rid.to_string()));
        match (text, error) {
            (_, Some(error)) => {
                data.insert("error".to_string(), Value::String(error.to_string()));
            }
            (Some(text), None) => {
                data.insert("text".to_string(), Value::String(text.to_string()));
            }
            (None, None) => {
                data.insert("text".to_string(), Value::String(String::new()));
            }
        }
        self.request("transcribed", data, REQUEST_TIMEOUT)?;
        Ok(())
    }

    /// 合成文本（`synthesize`）并返回 WAV 路径；同时派生 `tts-audio`/`tts-done` 事件。
    pub fn synthesize(&self, text: &str) -> Result<Speech, VoiceError> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > MAX_SPEECH_CHARS {
            return Err(VoiceError::failed(MSG_TEXT_INVALID));
        }
        let mut data = Map::new();
        data.insert("text".to_string(), Value::String(text.to_string()));
        let value = self.request("synthesize", data, SYNTHESIZE_TIMEOUT)?;
        let id = value
            .get("speechId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| VoiceError::protocol("语音合成没有返回语音编号"))?
            .to_string();
        let path = self.shared.paths.speech_path(&id)?;
        self.shared.emit(VoiceEvent::TtsAudio {
            speech_id: id.clone(),
            path: path.clone(),
        });
        self.shared.emit(VoiceEvent::TtsDone {
            speech_id: id.clone(),
        });
        Ok(Speech { id, path })
    }

    /// 打断当前语音：停止监听并恢复麦克风（上游 `interrupt()` 的引擎侧部分）。
    pub fn interrupt(&self) -> Result<(), VoiceError> {
        let _ = self.stop_listening();
        let _ = self.set_paused(false);
        Ok(())
    }

    /// 正常停止：关 stdin，最多等 3 s，再 Job 级联终止。
    pub fn stop(&self) {
        let _gate = self
            .stop_gate
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        self.shared.intentional.store(true, Ordering::SeqCst);
        // 作废旧进程的 monitor/reader：stop() 自己收尾，迟到的退出通知不能覆盖 Stopped。
        self.shared.next_generation();
        self.shared.take_stdin();
        let deadline = Instant::now() + STOP_GRACE;
        while !self.shared.has_exited() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
        }
        self.shared.kill();
        {
            let mut status = self.shared.lock_status();
            if status.phase != EnginePhase::Missing {
                status.phase = EnginePhase::Stopped;
            }
            status.listening = false;
        }
        self.shared.reject_pending(VoiceError::new(
            VoiceErrorKind::Closed,
            "本地语音组件已停止",
        ));
    }

    fn spawn_process(&self, exe: &Path, generation: u64) -> Result<(), VoiceError> {
        let mut command = Command::new(exe);
        command
            .arg("--root")
            .arg(&self.shared.paths.root)
            .arg("--models")
            .arg(&self.shared.paths.models)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(bundled) = &self.shared.paths.bundled {
            command.arg("--bundled").arg(bundled);
        }
        if let Some(dotnet) = &self.shared.paths.dotnet_root {
            command
                .env("DOTNET_ROOT", dotnet)
                .env("DOTNET_MULTILEVEL_LOOKUP", "0");
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn().map_err(|error| {
            VoiceError::new(
                VoiceErrorKind::Spawn,
                format!("{MSG_COMPONENT_MISSING}：{error}"),
            )
        })?;
        let Some(stdin) = child.stdin.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(VoiceError::new(
                VoiceErrorKind::Spawn,
                "本地语音组件没有标准输入",
            ));
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(VoiceError::new(
                VoiceErrorKind::Spawn,
                "本地语音组件没有标准输出",
            ));
        };
        let Some(stderr) = child.stderr.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(VoiceError::new(
                VoiceErrorKind::Spawn,
                "本地语音组件没有错误输出",
            ));
        };
        let job = JobHandle::create().ok();
        if let Some(job) = &job {
            let _ = job.assign(&child);
        }
        let child = Arc::new(Mutex::new(child));
        self.shared.install(child.clone(), stdin, job);
        let reader = self.shared.clone();
        thread::spawn(move || reader_loop(reader, stdout, generation));
        let logger = self.shared.clone();
        thread::spawn(move || stderr_loop(logger, stderr));
        let monitor = self.shared.clone();
        thread::spawn(move || monitor_loop(monitor, child, generation));
        Ok(())
    }
}

impl Drop for VoiceClient {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 构造请求行（UTF-8，不转义中文；与 `too-voice.ts:65` 的 `JSON.stringify` 语义一致）。
pub fn request_line(id: &str, op: &str, data: &Map<String, Value>) -> String {
    let mut object = data.clone();
    object.insert("id".to_string(), Value::String(id.to_string()));
    object.insert("op".to_string(), Value::String(op.to_string()));
    serde_json::to_string(&Value::Object(object)).unwrap_or_else(|_| "{}".to_string())
}

fn spawn_allowed() -> bool {
    #[cfg(test)]
    {
        std::env::var_os(ENV_TEST_SPAWN).is_some()
    }
    #[cfg(not(test))]
    {
        true
    }
}

struct VoiceShared {
    paths: VoicePaths,
    status: Mutex<VoiceStatus>,
    pending: Mutex<HashMap<String, Sender<Result<Value, VoiceError>>>>,
    ready: Mutex<Option<Sender<Result<ReadyInfo, VoiceError>>>>,
    child: Mutex<Option<Arc<Mutex<Child>>>>,
    stdin: Mutex<Option<ChildStdin>>,
    job: Mutex<Option<JobHandle>>,
    events: Mutex<VecDeque<VoiceEvent>>,
    stderr_tail: Mutex<VecDeque<u8>>,
    intentional: AtomicBool,
    generation: AtomicU64,
}

impl VoiceShared {
    fn new(paths: VoicePaths) -> Self {
        let phase = if paths.available() {
            EnginePhase::Stopped
        } else {
            EnginePhase::Missing
        };
        Self {
            paths,
            status: Mutex::new(VoiceStatus {
                phase,
                ..VoiceStatus::default()
            }),
            pending: Mutex::new(HashMap::new()),
            ready: Mutex::new(None),
            child: Mutex::new(None),
            stdin: Mutex::new(None),
            job: Mutex::new(None),
            events: Mutex::new(VecDeque::new()),
            stderr_tail: Mutex::new(VecDeque::new()),
            intentional: AtomicBool::new(false),
            generation: AtomicU64::new(0),
        }
    }

    fn next_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn is_current(&self, generation: u64) -> bool {
        self.generation.load(Ordering::SeqCst) == generation
    }

    fn lock_status(&self) -> std::sync::MutexGuard<'_, VoiceStatus> {
        self.status
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn set_starting(&self, sender: Sender<Result<ReadyInfo, VoiceError>>) {
        let mut status = self.lock_status();
        status.phase = EnginePhase::Starting;
        status.listening = false;
        status.last_error = None;
        if let Ok(mut ready) = self.ready.lock() {
            // 上一轮若还留着 sender，先拒绝掉，避免旧的 start() 永远等下去。
            if let Some(old) = ready.take() {
                let _ = old.send(Err(VoiceError::closed()));
            }
            *ready = Some(sender);
        }
    }

    fn install(&self, child: Arc<Mutex<Child>>, stdin: ChildStdin, job: Option<JobHandle>) {
        *self.child.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
        *self.stdin.lock().unwrap_or_else(|e| e.into_inner()) = Some(stdin);
        *self.job.lock().unwrap_or_else(|e| e.into_inner()) = job;
    }

    fn take_stdin(&self) {
        let _ = self.stdin.lock().map(|mut slot| slot.take());
    }

    fn has_exited(&self) -> bool {
        let child = self
            .child
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        let Some(child) = child else {
            return true;
        };
        let mut child = child.lock().unwrap_or_else(|poison| poison.into_inner());
        match child.try_wait() {
            Ok(Some(_)) => true,
            Ok(None) => false,
            Err(_) => true,
        }
    }

    fn kill(&self) {
        if let Ok(mut job) = self.job.lock() {
            if let Some(job) = job.as_ref() {
                job.terminate();
            }
            *job = None;
        }
        let child = self
            .child
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take();
        if let Some(child) = child {
            if let Ok(mut child) = child.lock() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        let _ = self.stdin.lock().map(|mut slot| slot.take());
    }

    fn write_line(&self, line: &str) -> Result<(), VoiceError> {
        let mut slot = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stdin) = slot.as_mut() else {
            return Err(VoiceError::stopped(None));
        };
        let mut payload = Vec::with_capacity(line.len() + 1);
        payload.extend_from_slice(line.as_bytes());
        payload.push(b'\n');
        stdin
            .write_all(&payload)
            .and_then(|_| stdin.flush())
            .map_err(|_| VoiceError::new(VoiceErrorKind::Write, MSG_PROCESS_FAILED))
    }

    fn emit(&self, event: VoiceEvent) {
        {
            let mut status = self.lock_status();
            if let VoiceEvent::State { state } = &event {
                status.listening = state != "off";
            }
            status.last_event = Some(event.clone());
        }
        let mut events = self.events.lock().unwrap_or_else(|e| e.into_inner());
        if events.len() >= 64 {
            events.pop_front();
        }
        events.push_back(event);
    }

    fn handle_line(&self, line: &str) {
        match parse_line(line) {
            ParsedLine::Ready(info) => self.handle_ready(info),
            ParsedLine::Event(event) => {
                if let VoiceEvent::Fault { message } = &event {
                    self.lock_status().last_error = Some(message.clone());
                }
                self.emit(event);
            }
            ParsedLine::Response { id, result } => {
                if let Some(sender) = self
                    .pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id)
                {
                    let _ = sender.send(result.map_err(VoiceError::failed));
                }
            }
            ParsedLine::Noise => {}
        }
    }

    fn handle_ready(&self, info: ReadyInfo) {
        {
            let mut status = self.lock_status();
            // 启动超时后进程可能又吐出一行 ready；此时已经判定失败，不能再翻回 Ready。
            if !matches!(status.phase, EnginePhase::Starting | EnginePhase::Ready) {
                return;
            }
            status.phase = EnginePhase::Ready;
            status.models = info.models.clone();
            status.last_error = None;
        }
        self.emit(VoiceEvent::Ready(info.clone()));
        if let Some(sender) = self.ready.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = sender.send(Ok(info));
        }
    }

    fn handle_exit(&self, code: Option<i32>) {
        let intentional = self.intentional.swap(false, Ordering::SeqCst);
        let error = if intentional {
            VoiceError::new(VoiceErrorKind::Closed, stopped_message(code))
        } else {
            VoiceError::stopped(code)
        };
        {
            let mut status = self.lock_status();
            status.phase = if intentional {
                EnginePhase::Stopped
            } else {
                EnginePhase::Faulted
            };
            status.listening = false;
            if !intentional {
                status.last_error = Some(error.message.clone());
            }
        }
        if let Some(sender) = self.ready.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = sender.send(Err(error.clone()));
        }
        self.reject_pending(error.clone());
        if intentional {
            self.emit(VoiceEvent::State {
                state: "off".to_string(),
            });
        } else {
            self.emit(VoiceEvent::Fault {
                message: error.message,
            });
        }
    }

    fn fail(&self, error: &VoiceError) {
        {
            let mut status = self.lock_status();
            status.phase = if error.kind == VoiceErrorKind::Missing {
                EnginePhase::Missing
            } else {
                EnginePhase::Faulted
            };
            status.listening = false;
            status.last_error = Some(error.message.clone());
        }
        if let Some(sender) = self.ready.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = sender.send(Err(error.clone()));
        }
        self.reject_pending(error.clone());
    }

    fn reject_pending(&self, error: VoiceError) {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        for (_, sender) in pending.drain() {
            let _ = sender.send(Err(error.clone()));
        }
    }
}

fn reader_loop(shared: Arc<VoiceShared>, stdout: ChildStdout, generation: u64) {
    let reader = BufReader::new(stdout);
    for line in reader.split(b'\n') {
        if !shared.is_current(generation) {
            return;
        }
        let Ok(bytes) = line else {
            break;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        let text = text.trim_end_matches('\r');
        if text.is_empty() {
            continue;
        }
        // 再检查一次：读一行与 stop() 换代之间可能正好发生切换。
        if !shared.is_current(generation) {
            return;
        }
        shared.handle_line(text);
    }
}

fn stderr_loop(shared: Arc<VoiceShared>, mut stderr: impl Read) {
    let mut log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(shared.paths.log_path())
        .ok();
    let mut buffer = [0u8; 4096];
    loop {
        match stderr.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                if let Some(log) = log.as_mut() {
                    let _ = log.write_all(&buffer[..read]);
                }
                let mut tail = shared.stderr_tail.lock().unwrap_or_else(|e| e.into_inner());
                for byte in &buffer[..read] {
                    if tail.len() >= 8000 {
                        tail.pop_front();
                    }
                    tail.push_back(*byte);
                }
            }
            Err(_) => break,
        }
    }
}

fn monitor_loop(shared: Arc<VoiceShared>, child: Arc<Mutex<Child>>, generation: u64) {
    loop {
        if !shared.is_current(generation) {
            return;
        }
        let code = {
            let Ok(mut child) = child.lock() else {
                break;
            };
            match child.try_wait() {
                Ok(Some(status)) => Some(status.code()),
                Ok(None) => None,
                Err(_) => Some(None),
            }
        };
        if let Some(code) = code {
            if shared.is_current(generation) {
                shared.handle_exit(code);
            }
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Job Object（`KILL_ON_JOB_CLOSE`，Drop 级联终止子进程树）。
#[cfg(windows)]
struct JobHandle(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
unsafe impl Send for JobHandle {}
#[cfg(windows)]
unsafe impl Sync for JobHandle {}

#[cfg(windows)]
impl JobHandle {
    fn create() -> io::Result<Self> {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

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
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;

        let assigned = unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle() as HANDLE) };
        if assigned == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn terminate(&self) {
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        unsafe { TerminateJobObject(self.0, 1) };
    }
}

#[cfg(windows)]
impl Drop for JobHandle {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        unsafe { CloseHandle(self.0) };
    }
}

#[cfg(not(windows))]
struct JobHandle;

#[cfg(not(windows))]
impl JobHandle {
    fn create() -> io::Result<Self> {
        Ok(Self)
    }

    fn assign(&self, _child: &Child) -> io::Result<()> {
        Ok(())
    }

    fn terminate(&self) {}
}

#[cfg(not(windows))]
impl Drop for JobHandle {
    fn drop(&mut self) {}
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "voice-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut file = fs::File::create(path).unwrap();
        file.write_all(bytes).unwrap();
    }

    fn ready_line() -> &'static str {
        r#"{"ready":true,"version":"0.1.0","arch":"x64","models":{"root":"C:/data/models","asr":null,"vad":null,"wake":null,"voice":null}}"#
    }

    #[test]
    fn parses_ready_and_keeps_model_status() {
        let ParsedLine::Ready(ready) = parse_line(ready_line()) else {
            panic!("应为 ready");
        };
        assert_eq!(ready.version.as_deref(), Some("0.1.0"));
        assert_eq!(ready.arch.as_deref(), Some("x64"));
        assert_eq!(ready.models.root, Some(PathBuf::from("C:/data/models")));
        assert!(ready.models.is_ready());
        assert!(ready.models.missing_labels().is_empty());
    }

    #[test]
    fn parses_model_missing_strings_and_tts_alias() {
        let line = r#"{"ready":true,"models":{"asr":"models/asr：需要 Fun-ASR-Nano","vad":null,"wake":"models/wake：需要唤醒词模型","voice":null,"tts":"models/tts：需要声音模型"}}"#;
        let ParsedLine::Ready(ready) = parse_line(line) else {
            panic!("应为 ready");
        };
        assert!(!ready.models.is_ready());
        assert_eq!(
            ready.models.missing_labels(),
            vec!["语音识别", "唤醒词", "语音合成"]
        );
        assert_eq!(
            ready.models.asr.as_deref(),
            Some("models/asr：需要 Fun-ASR-Nano")
        );
    }

    #[test]
    fn parses_all_wire_events() {
        let cases = [
            (
                r#"{"event":"state","state":"sleeping"}"#,
                VoiceEvent::State {
                    state: "sleeping".into(),
                },
            ),
            (
                r#"{"event":"wake","keyword":"图零零"}"#,
                VoiceEvent::Wake {
                    keyword: "图零零".into(),
                },
            ),
            (
                r#"{"event":"utterance","text":"你好"}"#,
                VoiceEvent::AsrFinal {
                    text: "你好".into(),
                },
            ),
            (
                r#"{"event":"asr-final","text":"最终"}"#,
                VoiceEvent::AsrFinal {
                    text: "最终".into(),
                },
            ),
            (
                r#"{"event":"asr-partial","text":"你"}"#,
                VoiceEvent::AsrPartial { text: "你".into() },
            ),
            (
                r#"{"event":"transcribe","rid":"abc","path":"C:/r/abc.wav"}"#,
                VoiceEvent::Transcribe {
                    rid: "abc".into(),
                    path: PathBuf::from("C:/r/abc.wav"),
                },
            ),
            (
                r#"{"event":"tts-audio","speechId":"id","path":"C:/s/id.wav"}"#,
                VoiceEvent::TtsAudio {
                    speech_id: "id".into(),
                    path: PathBuf::from("C:/s/id.wav"),
                },
            ),
            (
                r#"{"event":"tts-done","speechId":"id"}"#,
                VoiceEvent::TtsDone {
                    speech_id: "id".into(),
                },
            ),
            (
                r#"{"event":"error","message":"麦克风出错：没有设备"}"#,
                VoiceEvent::Fault {
                    message: "麦克风出错：没有设备".into(),
                },
            ),
            (
                r#"{"event":"fault","message":"内部错误"}"#,
                VoiceEvent::Fault {
                    message: "内部错误".into(),
                },
            ),
        ];
        for (line, expected) in cases {
            assert_eq!(
                parse_line(line),
                ParsedLine::Event(expected.clone()),
                "解析 {line}"
            );
        }
    }

    #[test]
    fn ignores_noise_and_unknown_events() {
        for line in [
            "",
            "   ",
            "not json",
            "[]",
            r#"{"event":"unknown"}"#,
            r#"{"op":"status"}"#,
            r#"{"id":"x"}"#,
        ] {
            assert_eq!(parse_line(line), ParsedLine::Noise, "应忽略 {line:?}");
        }
    }

    #[test]
    fn parses_ok_and_error_responses() {
        assert_eq!(
            parse_line(r#"{"id":"a","ok":true,"models":{}}"#),
            ParsedLine::Response {
                id: "a".into(),
                result: Ok(serde_json::json!({"id":"a","ok":true,"models":{}})),
            }
        );
        assert_eq!(
            parse_line(r#"{"id":"b","ok":false,"error":"模型没有放好"}"#),
            ParsedLine::Response {
                id: "b".into(),
                result: Err("模型没有放好".into()),
            }
        );
        assert_eq!(
            parse_line(r#"{"id":"c","ok":false}"#),
            ParsedLine::Response {
                id: "c".into(),
                result: Err(MSG_PROCESS_FAILED.into()),
            }
        );
    }

    #[test]
    fn parses_ready_without_optional_fields() {
        assert_eq!(
            parse_line(r#"{"ready":true}"#),
            ParsedLine::Ready(ReadyInfo::default())
        );
    }

    #[test]
    fn event_texts_are_user_facing() {
        assert_eq!(
            VoiceEvent::Wake {
                keyword: "图零零".into()
            }
            .display_text(),
            "听到唤醒词「图零零」"
        );
        assert_eq!(
            VoiceEvent::AsrFinal {
                text: "你好".into()
            }
            .display_text(),
            "识别：你好"
        );
        assert_eq!(
            VoiceEvent::Fault {
                message: "麦克风出错".into()
            }
            .display_text(),
            "出错：麦克风出错"
        );
        assert_eq!(
            VoiceEvent::State {
                state: "hearing".into()
            }
            .display_text(),
            "正在聆听"
        );
    }

    #[test]
    fn request_lines_are_nfkc_free_utf8_json_with_id_and_op() {
        let mut data = Map::new();
        data.insert("wake".into(), Value::Bool(true));
        data.insert("wakeWords".into(), serde_json::json!(["图零零"]));
        let line = request_line("uuid-1", "listen", &data);
        let value: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["id"], "uuid-1");
        assert_eq!(value["op"], "listen");
        assert_eq!(value["wakeWords"][0], "图零零");
        assert!(line.contains("图零零"), "中文不应被转义：{line}");
        assert!(!line.contains('\n'));
    }

    #[test]
    fn exe_candidates_put_packaged_then_dev() {
        let exe = Path::new("C:/app/TooDesktop.exe");
        let repo = Path::new("C:/repo");
        let candidates = exe_candidates(exe, Some(repo));
        assert_eq!(
            candidates[0],
            PathBuf::from("C:/app/resources/voice-engine/too-voice.exe")
        );
        assert_eq!(
            candidates[1],
            PathBuf::from("C:/app/resources/native/voice-engine/too-voice.exe")
        );
        assert!(candidates.contains(&PathBuf::from(
            "C:/repo/native/voice-engine/bin/publish/win-x64/too-voice.exe"
        )));
    }

    #[test]
    fn exe_override_wins_and_missing_returns_none() {
        let base = VoicePaths::for_build(
            Path::new("C:/app/TooDesktop.exe"),
            Some(OsStr::new("D:/custom/too-voice.exe")),
            None,
            Path::new("C:/data"),
            Path::new("C:/data/models"),
            None,
            None,
            None,
            None,
        );
        assert_eq!(base.exe, Some(PathBuf::from("D:/custom/too-voice.exe")));
        assert!(!base.available(), "覆盖路径不存在时 available=false");

        let missing = VoicePaths::for_build(
            Path::new("Z:/nothing/TooDesktop.exe"),
            None,
            None,
            Path::new("C:/data"),
            Path::new("C:/data/models"),
            None,
            None,
            None,
            None,
        );
        // 纯路径：不创建任何文件，不应命中外层候选。
        for candidate in exe_candidates(Path::new("Z:/nothing/TooDesktop.exe"), None) {
            assert!(
                !candidate.is_file(),
                "不应命中的候选：{}",
                candidate.display()
            );
        }
        assert_eq!(missing.exe, None);
        assert_eq!(missing.root, PathBuf::from("C:/data/tuling-voice"));
        assert_eq!(missing.models, PathBuf::from("C:/data/models"));
    }

    #[test]
    fn root_and_models_overrides_are_direct() {
        let paths = VoicePaths::for_build(
            Path::new("C:/app/TooDesktop.exe"),
            Some(OsStr::new("D:/voice/too-voice.exe")),
            None,
            Path::new("C:/data"),
            Path::new("C:/data/models"),
            Some(OsStr::new("D:/voice-root")),
            Some(OsStr::new("D:/voice-models")),
            Some(OsStr::new("D:/bundled")),
            Some(OsStr::new("D:/dotnet")),
        );
        assert_eq!(paths.root, PathBuf::from("D:/voice-root"));
        assert_eq!(paths.models, PathBuf::from("D:/voice-models"));
        assert_eq!(paths.bundled, Some(PathBuf::from("D:/bundled")));
        assert_eq!(paths.dotnet_root, Some(PathBuf::from("D:/dotnet")));
    }

    #[test]
    fn speech_path_requires_uuid() {
        let paths = VoicePaths {
            exe: None,
            root: PathBuf::from("C:/data/tuling-voice"),
            models: PathBuf::from("C:/data/models"),
            bundled: None,
            dotnet_root: None,
        };
        let id = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
        assert_eq!(
            paths.speech_path(id).unwrap(),
            PathBuf::from(format!("C:/data/tuling-voice/speech/{id}.wav"))
        );
        for bad in [
            "",
            "../x",
            "not-a-uuid",
            "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee/../x",
        ] {
            assert_eq!(
                paths.speech_path(bad).unwrap_err().message,
                MSG_INVALID_SPEECH
            );
        }
    }

    #[test]
    fn health_reports_engine_missing_then_models_missing_then_ready() {
        let dir = temp_dir("health");
        let exe = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let models = dir.join("models");
        let mut paths = VoicePaths {
            exe: Some(exe),
            root: dir.join("voice"),
            models: models.clone(),
            bundled: None,
            dotnet_root: None,
        };
        let health = paths.health();
        assert!(health.engine_ready());
        assert_eq!(health.status_text(), MSG_MODELS_MISSING);
        assert_eq!(health.hint(), MSG_MODELS_HINT);
        assert_eq!(health.missing_models.len(), 4);
        assert!(!health.can_start());

        write_file(&models.join("asr/encoder_adaptor.onnx"), b"x");
        write_file(&models.join("asr/Qwen3-0.6B/tokenizer.json"), b"{}");
        write_file(&models.join("vad/silero_vad.onnx"), b"x");
        write_file(&models.join("wake/encoder-epoch-99.onnx"), b"x");
        write_file(&models.join("wake/tokens.txt"), b"a\n");
        write_file(&models.join("tts/model.onnx"), b"x");
        write_file(&models.join("tts/tokens.txt"), b"a\n");
        let health = paths.health();
        assert!(health.models_ready(), "{health:?}");
        assert_eq!(health.status_text(), MSG_ENGINE_READY);
        assert!(health.hint().is_empty());
        assert!(health.can_start());

        paths.models = dir.join("empty");
        let health = paths.health();
        assert_eq!(health.status_text(), MSG_MODELS_MISSING);
        assert_eq!(
            health.detail(),
            "缺少：语音识别、语音端点检测、唤醒词、语音合成"
        );

        paths.exe = Some(dir.join("missing/too-voice.exe"));
        let health = paths.health();
        assert_eq!(health.status_text(), MSG_ENGINE_MISSING);
        assert_eq!(health.hint(), MSG_ENGINE_HINT);
        assert!(!health.can_start());
    }

    #[test]
    fn health_accepts_voice_folder_for_tts_and_bundled_vad_wake() {
        let dir = temp_dir("health-voice");
        let models = dir.join("models");
        write_file(&models.join("asr/embedding.onnx"), b"x");
        write_file(&models.join("asr/Qwen3-0.6B/tokenizer.json"), b"{}");
        write_file(&models.join("voice/model.onnx"), b"x");
        write_file(&models.join("voice/tokens.txt"), b"a\n");
        write_file(&dir.join("bundled/vad/silero_vad.onnx"), b"x");
        write_file(&dir.join("bundled/wake/decoder.onnx"), b"x");
        write_file(&dir.join("bundled/wake/tokens.txt"), b"a\n");
        let paths = VoicePaths {
            exe: Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")),
            root: dir.join("voice"),
            models,
            bundled: Some(dir.join("bundled")),
            dotnet_root: None,
        };
        let health = paths.health();
        assert!(health.models_ready(), "{health:?}");
    }

    #[test]
    fn readiness_texts_are_the_degradation_wording() {
        assert_eq!(MSG_ENGINE_MISSING, "语音引擎未安装");
        assert_eq!(MSG_MODELS_MISSING, "语音模型未下载");
        assert_eq!(MSG_MODELS_HINT, "去「设置 → 模型」下载");
        assert_eq!(MSG_ENGINE_READY, "语音引擎已就绪");
        assert_eq!(EnginePhase::Missing.label(), MSG_ENGINE_MISSING);
        assert_eq!(EnginePhase::Ready.label(), "语音引擎运行中");
    }

    #[test]
    fn client_without_exe_is_missing_and_never_spawns() {
        let paths = VoicePaths {
            exe: None,
            root: PathBuf::from("Z:/voice-root"),
            models: PathBuf::from("Z:/models"),
            bundled: None,
            dotnet_root: None,
        };
        let client = VoiceClient::new(paths);
        assert_eq!(client.snapshot().phase, EnginePhase::Missing);
        let error = client.start().unwrap_err();
        assert_eq!(error.kind, VoiceErrorKind::Missing);
        assert_eq!(error.message, MSG_COMPONENT_MISSING);
        // 模块目录必须不被创建（只读降级）。
        assert!(!Path::new("Z:/voice-root").exists());
    }

    #[test]
    fn synthesize_rejects_bad_text_before_spawning() {
        let paths = VoicePaths {
            exe: None,
            root: PathBuf::from("Z:/voice-root"),
            models: PathBuf::from("Z:/models"),
            bundled: None,
            dotnet_root: None,
        };
        let client = VoiceClient::new(paths);
        let empty = client.synthesize("   ").unwrap_err();
        assert_eq!(empty.message, MSG_TEXT_INVALID);
        let long = "字".repeat(MAX_SPEECH_CHARS + 1);
        assert_eq!(
            client.synthesize(&long).unwrap_err().message,
            MSG_TEXT_INVALID
        );
    }

    #[test]
    fn state_machine_handles_ready_events_and_responses() {
        let paths = VoicePaths {
            exe: None,
            root: PathBuf::from("Z:/voice-root"),
            models: PathBuf::from("Z:/models"),
            bundled: None,
            dotnet_root: None,
        };
        let shared = VoiceShared::new(paths);
        shared.set_starting(mpsc::channel().0);
        shared.handle_line(ready_line());
        let status = shared.lock_status().clone();
        assert_eq!(status.phase, EnginePhase::Ready);
        assert!(status.models.is_ready());
        assert_eq!(
            status.last_event,
            Some(VoiceEvent::Ready(ReadyInfo {
                version: Some("0.1.0".into()),
                arch: Some("x64".into()),
                models: VoiceModels {
                    root: Some(PathBuf::from("C:/data/models")),
                    asr: None,
                    vad: None,
                    wake: None,
                    voice: None,
                },
            }))
        );

        shared.handle_line(r#"{"event":"state","state":"hearing"}"#);
        assert!(shared.lock_status().listening);
        shared.handle_line(r#"{"event":"wake","keyword":"图零零"}"#);
        assert_eq!(
            shared.lock_status().last_event,
            Some(VoiceEvent::Wake {
                keyword: "图零零".into()
            })
        );
        shared.handle_line(r#"{"event":"error","message":"麦克风出错"}"#);
        assert_eq!(
            shared.lock_status().last_error.as_deref(),
            Some("麦克风出错")
        );
        assert_eq!(shared.lock_status().phase, EnginePhase::Ready);

        shared.handle_line(r#"{"event":"state","state":"off"}"#);
        assert!(!shared.lock_status().listening);

        let (sender, receiver) = mpsc::channel();
        shared
            .pending
            .lock()
            .unwrap()
            .insert("req-1".into(), sender);
        shared.handle_line(r#"{"id":"req-1","ok":false,"error":"模型没有放好"}"#);
        assert_eq!(
            receiver.recv_timeout(Duration::from_millis(100)).unwrap(),
            Err(VoiceError::failed("模型没有放好"))
        );
    }

    #[test]
    fn unexpected_exit_sets_fault_and_rejects_pending() {
        let paths = VoicePaths {
            exe: None,
            root: PathBuf::from("Z:/voice-root"),
            models: PathBuf::from("Z:/models"),
            bundled: None,
            dotnet_root: None,
        };
        let shared = VoiceShared::new(paths);
        shared.set_starting(mpsc::channel().0);
        shared.handle_line(ready_line());
        let (sender, receiver) = mpsc::channel();
        shared.pending.lock().unwrap().insert("req".into(), sender);
        shared.handle_exit(Some(3));
        let status = shared.lock_status().clone();
        assert_eq!(status.phase, EnginePhase::Faulted);
        assert_eq!(
            status.last_error.as_deref(),
            Some("本地语音组件已停止（3）")
        );
        assert_eq!(
            receiver.recv_timeout(Duration::from_millis(100)).unwrap(),
            Err(VoiceError::stopped(Some(3)))
        );
        assert!(matches!(status.last_event, Some(VoiceEvent::Fault { .. })));
    }

    #[test]
    fn intentional_stop_is_not_a_fault() {
        let paths = VoicePaths {
            exe: None,
            root: PathBuf::from("Z:/voice-root"),
            models: PathBuf::from("Z:/models"),
            bundled: None,
            dotnet_root: None,
        };
        let shared = VoiceShared::new(paths);
        shared.set_starting(mpsc::channel().0);
        shared.handle_line(ready_line());
        shared.intentional.store(true, Ordering::SeqCst);
        shared.handle_exit(Some(0));
        let status = shared.lock_status().clone();
        assert_eq!(status.phase, EnginePhase::Stopped);
        assert!(status.last_error.is_none());
        assert_eq!(
            status.last_event,
            Some(VoiceEvent::State {
                state: "off".into()
            })
        );
    }

    #[test]
    fn startup_timeout_and_stopped_messages_match_upstream() {
        assert_eq!(stopped_message(Some(2)), "本地语音组件已停止（2）");
        assert_eq!(stopped_message(None), "本地语音组件已停止（null）");
        assert_eq!(MSG_STARTUP_TIMEOUT, "本地语音组件启动超时");
        assert_eq!(MSG_REQUEST_TIMEOUT, "本地语音组件响应超时，请重试");
    }

    #[test]
    #[ignore = "启动真实 too-voice.exe；cargo test -- --include-ignored --test-threads=1"]
    fn real_engine_ready_and_no_model_errors() {
        std::env::set_var(ENV_TEST_SPAWN, "1");
        let discovered = VoicePaths::discover();
        if !discovered.available() {
            eprintln!("跳过：没有 too-voice.exe（先 node scripts/voice-build.mjs）");
            return;
        }
        let dir = temp_dir("real");
        let paths = VoicePaths {
            exe: discovered.exe,
            root: dir.join("root"),
            models: dir.join("models"),
            bundled: discovered.bundled,
            dotnet_root: discovered.dotnet_root,
        };
        let client = VoiceClient::new(paths);
        let ready = client.start().expect("真实引擎应能 ready");
        assert!(ready.arch.is_some(), "ready 应带架构");
        assert!(!ready.models.is_ready(), "空模型目录应报告全部缺失");
        assert_eq!(client.snapshot().phase, EnginePhase::Ready);

        let status = client.engine_status().expect("status 应有应答");
        assert!(!status.listening);
        assert!(!status.models.is_ready());

        let error = client.synthesize("你好").expect_err("无模型时合成应失败");
        assert!(
            error.message.contains("模型没有放好"),
            "真实错误文案：{}",
            error.message
        );
        let error = client
            .request("selftest", Map::new(), SYNTHESIZE_TIMEOUT)
            .expect_err("无模型时自检应失败");
        assert!(
            error.message.contains("模型没有放好"),
            "真实自检错误文案：{}",
            error.message
        );
        client.stop();
        assert_eq!(client.snapshot().phase, EnginePhase::Stopped);
        let _ = fs::remove_dir_all(dir);
    }
}

