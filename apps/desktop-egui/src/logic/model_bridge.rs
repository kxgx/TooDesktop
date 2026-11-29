//! 在线模型桥（P8）：把 Pi 宿主的 `model` RPC 变成真实模型请求。
//!
//! 上游对照（只读）：
//!
//! - `packages/agent/host.ts:49-64`：宿主把 `AIChatRequest` 经 `rpc('model', …)` 发回父进程，
//!   父进程用 `ModelRouter.chat` 处理；Rust 分支在这里实现同一职责；
//! - `packages/ai/model-router.ts:63-81`：选择 profile、预算/视觉/工具校验、远程请求与错误收敛；
//! - `packages/ai/remote-chat.ts:59-76`：OpenAI 兼容 `/chat/completions` 与 Ollama `/api/chat`
//!   的请求体/请求头/SSE（NDJSON）解析；
//! - `packages/contracts/assistant.ts`：`AIChatRequest` / `AIChatResult` 精确字段；
//! - `packages/contracts/models.ts:12`：`ModelChoice`（宿主 `run.model` 用的形状）。
//!
//! # 安全边界
//!
//! - 密钥只在本模块的调用栈内解密（`zeroize::Zeroizing`），只放进 HTTPS 请求的
//!   `Authorization` 头；不写日志、不进 argv/env、不落盘明文、不交给 Pi/Node；
//! - 错误消息固定收敛（HTTP 状态码除外），不包含 baseUrl、密钥或 provider 响应体；
//! - 导入配置存在 Store 的 DPAPI 密文里，每次请求前才解密，请求结束立即清零。
//!
//! # 已知限制
//!
//! `ModelBridge` 是同步 trait：请求在 UI 线程执行，期间界面不重绘；取消只能等请求
//! 返回（`handle_model` 已改为边收边回 `delta`）。30 分钟总超时与上游一致。

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::net::Ipv6Addr;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};
use zeroize::{Zeroize, Zeroizing};

use super::agent_service::{ModelBridge, MSG_NO_MODEL};
use super::models::data_dir;
use super::store::Store;
use super::upstream_import::{
    self, model_choice_json, ImportReport, Location, ModelProfile, PersistedImport, Protocol,
    StoredModel,
};

/// 上游 `MAX_MODEL_OUTPUT`（`contracts/model-budget.ts`）。
const MAX_MODEL_OUTPUT: u32 = 131_072;
/// 上游 `MAX_MODEL_STREAM_BYTES`。
const MAX_STREAM_BYTES: usize = 64 * 1024 * 1024;
/// 上游 `MAX_MODEL_CONTENT_BYTES`。
const MAX_CONTENT_BYTES: usize = 2 * 1024 * 1024;
/// 请求体上限（6 张 2.8MB base64 图片 + 文本/工具）。
const MAX_REQUEST_BYTES: usize = 32 * 1024 * 1024;
/// 与上游 `AbortSignal.timeout(1800000)` 一致的总超时。
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// 单次 WinHTTP 接收超时（防止半连接永久阻塞）。
const RECEIVE_TIMEOUT_MS: i32 = 60_000;

/// 上游 `model-router.ts:79` 的非协议错误收敛文案。
const MSG_GENERIC: &str = "模型接口返回异常或连接中断，请检查设置并复制诊断";
/// 上游 `model-router.ts:71` 的密钥解密失败文案。
const MSG_UNDECRYPTABLE: &str = "此电脑无法解密保存的密钥，请在模型设置中重新填写";

fn generic_error() -> String {
    MSG_GENERIC.to_string()
}

// ---------------------------------------------------------------------------
// 配置状态
// ---------------------------------------------------------------------------

struct ActiveProfile {
    profile: ModelProfile,
    sealed_key: Option<String>,
}

struct Active {
    persisted: PersistedImport,
    profile: ModelProfile,
    sealed_key: Option<String>,
}

/// 从 Store 读入的模型桥。没有配置时保持与 [`super::agent_service::UnconfiguredModel`]
/// 相同的降级文案。
pub struct ConfiguredModel {
    active: RwLock<Option<Active>>,
}

fn shared_slot() -> &'static OnceLock<Arc<ConfiguredModel>> {
    static SLOT: OnceLock<Arc<ConfiguredModel>> = OnceLock::new();
    &SLOT
}

/// 全局模型桥（AgentRuntime 与设置面板共用同一个实例，导入后立即生效）。
pub fn shared() -> &'static Arc<ConfiguredModel> {
    shared_slot().get_or_init(|| Arc::new(ConfiguredModel::load()))
}

impl ConfiguredModel {
    /// 空桥（测试 / Store 不可用时）。
    pub fn empty() -> Self {
        Self {
            active: RwLock::new(None),
        }
    }

    /// 从本机 Store 读取导入配置；任何失败都降级为空桥（不阻塞、不读原版目录）。
    pub fn load() -> Self {
        let persisted = Store::open(data_dir())
            .ok()
            .and_then(|store| upstream_import::load_persisted(&store));
        match persisted {
            Some(persisted) => Self::from_persisted(persisted).unwrap_or_else(Self::empty),
            None => Self::empty(),
        }
    }

    fn from_persisted(persisted: PersistedImport) -> Option<Self> {
        let active = select_active(persisted)?;
        Some(Self {
            active: RwLock::new(Some(active)),
        })
    }

    /// 导入成功后替换内存配置（Store 已由导入线程写好）。
    pub fn install(&self, persisted: PersistedImport) {
        let active = select_active(persisted);
        *self
            .active
            .write()
            .unwrap_or_else(|poison| poison.into_inner()) = active;
    }

    /// 清除内存配置（Store 删除由调用方完成）。
    pub fn clear(&self) {
        *self
            .active
            .write()
            .unwrap_or_else(|poison| poison.into_inner()) = None;
    }

    /// 已导入摘要（没有配置返回 `None`）。
    pub fn summary(&self) -> Option<ImportReport> {
        let guard = self
            .active
            .read()
            .unwrap_or_else(|poison| poison.into_inner());
        guard
            .as_ref()
            .map(|active| ImportReport::from_persisted(&active.persisted))
    }

    /// 当前生效的 profile（不含密钥）。
    pub fn active_profile(&self) -> Option<ModelProfile> {
        let guard = self
            .active
            .read()
            .unwrap_or_else(|poison| poison.into_inner());
        guard.as_ref().map(|active| active.profile.clone())
    }

    fn active(&self) -> Option<ActiveProfile> {
        let guard = self
            .active
            .read()
            .unwrap_or_else(|poison| poison.into_inner());
        guard.as_ref().map(|active| ActiveProfile {
            profile: active.profile.clone(),
            sealed_key: active.sealed_key.clone(),
        })
    }
}

/// 选一条生效配置：优先有密钥的，其次第一条合法 profile。
fn select_active(persisted: PersistedImport) -> Option<Active> {
    let usable: Vec<(ModelProfile, Option<String>)> = persisted
        .models
        .iter()
        .filter_map(|model: &StoredModel| {
            model
                .profile()
                .map(|profile| (profile, model.sealed_key.clone()))
        })
        .collect();
    let (profile, sealed_key) = usable
        .iter()
        .find(|(_, key)| key.is_some())
        .cloned()
        .or_else(|| usable.first().cloned())?;
    Some(Active {
        persisted,
        profile,
        sealed_key,
    })
}

impl ModelBridge for ConfiguredModel {
    fn available(&self) -> bool {
        self.active().is_some()
    }

    fn chat(&self, request: &Value, delta: &mut dyn FnMut(&str)) -> Result<Value, String> {
        let Some(active) = self.active() else {
            return Err(MSG_NO_MODEL.to_string());
        };
        let key = match active.sealed_key.as_deref() {
            Some(sealed) => Some(
                upstream_import::open_sealed(sealed).map_err(|_| MSG_UNDECRYPTABLE.to_string())?,
            ),
            None => None,
        };
        let request: ChatRequest = serde_json::from_value(request.clone())
            .map_err(|_| "模型请求格式不正确".to_string())?;
        request.validate()?;
        let key = key.as_ref().map(|key| key.as_str());
        let result = match active.profile.protocol {
            Protocol::OpenAiCompatible => request_openai(&active.profile, key, &request, delta),
            Protocol::Ollama => request_ollama(&active.profile, key, &request, delta),
        };
        result.map_err(surface_error)
    }

    fn model_choice(&self) -> Option<Value> {
        self.active_profile()
            .map(|profile| model_choice_json(&profile))
    }

    fn unavailable_message(&self) -> &'static str {
        MSG_NO_MODEL
    }
}

/// 上游 `ModelRouter.chat` 的错误收敛：只有明确以「模型接口」开头（HTTP 状态码等）
/// 或固定的密钥/请求错误直接展示，其它一律隐藏细节。
fn surface_error(message: String) -> String {
    if message.starts_with("模型接口")
        || message == MSG_UNDECRYPTABLE
        || message.starts_with("模型请求")
    {
        message
    } else {
        generic_error()
    }
}

// ---------------------------------------------------------------------------
// AIChatRequest（contracts/assistant.ts 精确字段）
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChatRequest {
    messages: Vec<ChatMessage>,
    tools: Vec<ChatTool>,
    max_tokens: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChatMessage {
    role: String,
    content: String,
    #[serde(default)]
    images: Option<Vec<ChatImage>>,
    #[serde(default)]
    tool_calls: Option<Vec<ChatCall>>,
    #[serde(default)]
    tool_name: Option<String>,
    #[serde(default)]
    tool_call_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChatImage {
    data: String,
    mime_type: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChatCall {
    id: String,
    name: String,
    arguments: Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChatTool {
    name: String,
    description: String,
    parameters: Value,
}

impl ChatRequest {
    fn validate(&self) -> Result<(), String> {
        if self.messages.len() > 2_048 || self.tools.len() > 128 {
            return Err("模型请求格式不正确".to_string());
        }
        if self.max_tokens == 0 || self.max_tokens > MAX_MODEL_OUTPUT {
            return Err("模型请求格式不正确".to_string());
        }
        for message in &self.messages {
            if !matches!(
                message.role.as_str(),
                "system" | "user" | "assistant" | "tool"
            ) || message.content.chars().count() > 2_000_000
            {
                return Err("模型请求格式不正确".to_string());
            }
            if message
                .images
                .as_ref()
                .is_some_and(|images| images.len() > 6)
            {
                return Err("模型请求格式不正确".to_string());
            }
            if let Some(calls) = &message.tool_calls {
                if calls.len() > 16 {
                    return Err("模型请求格式不正确".to_string());
                }
            }
        }
        for tool in &self.tools {
            if !valid_tool_name(&tool.name) || tool.description.chars().count() > 4_000 {
                return Err("模型请求格式不正确".to_string());
            }
        }
        Ok(())
    }
}

fn valid_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

// ---------------------------------------------------------------------------
// 请求构造（逐字段对照 remote-chat.ts:61-73）
// ---------------------------------------------------------------------------

fn message_json(protocol: Protocol, message: &ChatMessage) -> Result<Value, String> {
    let images = message.images.as_deref().unwrap_or(&[]);
    let mut value = match protocol {
        Protocol::Ollama => {
            let mut value = json!({"role": message.role, "content": message.content});
            if !images.is_empty() {
                value["images"] = json!(images
                    .iter()
                    .map(|image| image.data.as_str())
                    .collect::<Vec<_>>());
            }
            if let Some(tool_name) = &message.tool_name {
                value["tool_name"] = json!(tool_name);
            }
            if let Some(calls) = &message.tool_calls {
                value["tool_calls"] = json!(calls
                    .iter()
                    .map(
                        |call| json!({"function": {"name": call.name, "arguments": call.arguments}})
                    )
                    .collect::<Vec<_>>());
            }
            value
        }
        Protocol::OpenAiCompatible => {
            let content = if images.is_empty() {
                json!(message.content)
            } else {
                let mut parts = vec![json!({"type": "text", "text": message.content})];
                for image in images {
                    parts.push(json!({
                        "type": "image_url",
                        "image_url": {"url": format!("data:{};base64,{}", image.mime_type, image.data)}
                    }));
                }
                Value::Array(parts)
            };
            let mut value = json!({"role": message.role, "content": content});
            if let Some(tool_call_id) = &message.tool_call_id {
                value["tool_call_id"] = json!(tool_call_id);
            }
            if let Some(calls) = &message.tool_calls {
                value["tool_calls"] = json!(calls
                    .iter()
                    .map(|call| json!({
                        "id": call.id,
                        "type": "function",
                        "function": {"name": call.name, "arguments": serde_json::to_string(&call.arguments).unwrap_or_else(|_| "{}".into())}
                    }))
                    .collect::<Vec<_>>());
            }
            value
        }
    };
    if serde_json::to_vec(&value).map_or(true, |bytes| bytes.len() > MAX_REQUEST_BYTES) {
        return Err("模型请求内容过大".to_string());
    }
    if protocol == Protocol::OpenAiCompatible {
        value["role"] = json!(message.role);
    }
    Ok(value)
}

fn build_body(
    profile: &ModelProfile,
    request: &ChatRequest,
    protocol: Protocol,
) -> Result<Vec<u8>, String> {
    let mut messages = Vec::with_capacity(request.messages.len());
    for message in &request.messages {
        messages.push(message_json(protocol, message)?);
    }
    let mut body = match protocol {
        Protocol::OpenAiCompatible => json!({
            "model": profile.model,
            "messages": messages,
            "stream": true,
            "max_tokens": request.max_tokens,
        }),
        Protocol::Ollama => json!({
            "model": profile.model,
            "messages": messages,
            "stream": true,
            "think": false,
            "options": {"num_ctx": profile.context_window, "num_predict": request.max_tokens},
        }),
    };
    if !request.tools.is_empty() {
        body["tools"] = json!(request
            .tools
            .iter()
            .map(|tool| json!({"type": "function", "function": {"name": tool.name, "description": tool.description, "parameters": tool.parameters}}))
            .collect::<Vec<_>>());
    }
    let bytes = serde_json::to_vec(&body).map_err(|_| "模型请求格式不正确".to_string())?;
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err("模型请求内容过大".to_string());
    }
    Ok(bytes)
}

// ---------------------------------------------------------------------------
// 流解析
// ---------------------------------------------------------------------------

#[derive(Default)]
struct ChatResult {
    text: String,
    calls: Vec<Value>,
    input_tokens: u64,
    output_tokens: u64,
    stop_reason: Option<&'static str>,
}

impl ChatResult {
    fn to_json(self) -> Value {
        let mut value = json!({
            "text": self.text,
            "calls": self.calls,
            "inputTokens": self.input_tokens,
            "outputTokens": self.output_tokens,
        });
        if let Some(reason) = self.stop_reason {
            value["stopReason"] = json!(reason);
        }
        value
    }
}

struct CallAcc {
    id: String,
    name: String,
    args: String,
}

/// OpenAI 兼容 SSE（`remote-chat.ts:8-58`）。
struct OpenAiStream<'a> {
    result: ChatResult,
    calls: BTreeMap<u32, CallAcc>,
    event: String,
    done: bool,
    finished: bool,
    content_bytes: usize,
    delta: &'a mut dyn FnMut(&str),
}

impl<'a> OpenAiStream<'a> {
    fn new(delta: &'a mut dyn FnMut(&str)) -> Self {
        Self {
            result: ChatResult::default(),
            calls: BTreeMap::new(),
            event: String::new(),
            done: false,
            finished: false,
            content_bytes: 0,
            delta,
        }
    }

    fn line(&mut self, value: &str) -> Result<(), String> {
        if value.trim().is_empty() {
            self.accept()
        } else if let Some(data) = value.strip_prefix("data:") {
            if !self.event.is_empty() {
                self.event.push('\n');
            }
            self.event.push_str(data.trim_start());
            Ok(())
        } else {
            Ok(())
        }
    }

    fn accept(&mut self) -> Result<(), String> {
        let data = std::mem::take(&mut self.event);
        if data.is_empty() {
            return Ok(());
        }
        if self.done {
            return Err("模型接口在结束后继续返回数据".to_string());
        }
        if data.trim() == "[DONE]" {
            if !self.finished {
                return Err("模型接口回复未完整结束".to_string());
            }
            self.done = true;
            return Ok(());
        }
        let part: Value = serde_json::from_str(&data).map_err(|_| generic_error())?;
        if part.get("error").is_some_and(|error| !error.is_null()) {
            return Err("模型接口返回运行错误".to_string());
        }
        if let Some(usage) = part.get("usage") {
            self.result.input_tokens = json_count(usage.get("prompt_tokens"));
            self.result.output_tokens = json_count(usage.get("completion_tokens"));
        }
        let Some(choices) = part.get("choices").and_then(Value::as_array) else {
            return Ok(());
        };
        for choice in choices {
            if choice.get("index").and_then(Value::as_u64) != Some(0) {
                continue;
            }
            if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                if !matches!(reason, "stop" | "tool_calls" | "length") {
                    return Err("模型接口回复未完整结束，请缩小任务范围".to_string());
                }
                if reason == "length" {
                    self.result.stop_reason = Some("length");
                }
                self.finished = true;
            }
            if let Some(content) = choice
                .get("delta")
                .and_then(|delta| delta.get("content"))
                .and_then(Value::as_str)
            {
                self.content_bytes += content.len();
                if self.content_bytes > MAX_CONTENT_BYTES {
                    return Err("模型接口正文超过大小限制，请分批生成".to_string());
                }
                let content = content.to_string();
                self.result.text.push_str(&content);
                (self.delta)(&content);
            }
            let Some(fragments) = choice
                .get("delta")
                .and_then(|delta| delta.get("tool_calls"))
                .and_then(Value::as_array)
            else {
                continue;
            };
            for fragment in fragments {
                let index = fragment
                    .get("index")
                    .and_then(Value::as_u64)
                    .and_then(|index| u32::try_from(index).ok())
                    .ok_or_else(generic_error)?;
                if !self.calls.contains_key(&index) && self.calls.len() >= 16 {
                    return Err(
                        "模型单次回复提出超过16个工具调用，本批操作尚未执行。请缩小任务范围后继续"
                            .to_string(),
                    );
                }
                let entry = self.calls.entry(index).or_insert_with(|| CallAcc {
                    id: String::new(),
                    name: String::new(),
                    args: String::new(),
                });
                if let Some(id) = fragment.get("id").and_then(Value::as_str) {
                    if entry.id.len() + id.len() > 200 {
                        return Err("模型接口回复未完整结束".to_string());
                    }
                    entry.id.push_str(id);
                }
                if let Some(name) = fragment
                    .get("function")
                    .and_then(|function| function.get("name"))
                    .and_then(Value::as_str)
                {
                    if entry.name.len() + name.len() > 80 {
                        return Err("模型接口回复未完整结束".to_string());
                    }
                    entry.name.push_str(name);
                }
                if let Some(args) = fragment
                    .get("function")
                    .and_then(|function| function.get("arguments"))
                    .and_then(Value::as_str)
                {
                    self.content_bytes += args.len();
                    if self.content_bytes > MAX_CONTENT_BYTES {
                        return Err("模型接口工具参数超过大小限制，请分批生成".to_string());
                    }
                    entry.args.push_str(args);
                }
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Value, String> {
        if !self.event.is_empty() {
            self.accept()?;
        }
        self.accept()?;
        if !self.done {
            return Err("模型接口连接提前结束，回复未完成".to_string());
        }
        if self.result.stop_reason != Some("length") {
            for call in self.calls.values() {
                if call.id.is_empty() || !valid_tool_name(&call.name) {
                    return Err(generic_error());
                }
                let arguments: Value = if call.args.trim().is_empty() {
                    // 上游 `JSON.parse(call.args || '{}')`：无参数工具调用是合法的。
                    json!({})
                } else {
                    serde_json::from_str(&call.args).map_err(|_| generic_error())?
                };
                if !arguments.is_object() {
                    return Err(generic_error());
                }
                self.result.calls.push(json!({
                    "id": call.id,
                    "name": call.name,
                    "arguments": arguments,
                }));
            }
        }
        Ok(self.result.to_json())
    }
}

/// Ollama NDJSON（`chat.ts:14-53`）。
struct OllamaStream<'a> {
    result: ChatResult,
    done: bool,
    content_bytes: usize,
    delta: &'a mut dyn FnMut(&str),
}

impl<'a> OllamaStream<'a> {
    fn new(delta: &'a mut dyn FnMut(&str)) -> Self {
        Self {
            result: ChatResult::default(),
            done: false,
            content_bytes: 0,
            delta,
        }
    }

    fn line(&mut self, value: &str) -> Result<(), String> {
        if value.trim().is_empty() {
            return Ok(());
        }
        if self.done {
            return Err("本地模型在结束后继续返回数据".to_string());
        }
        let chunk: Value = serde_json::from_str(value).map_err(|_| generic_error())?;
        if chunk.get("error").is_some_and(|error| !error.is_null()) {
            return Err("本地模型流返回运行错误".to_string());
        }
        if let Some(content) = chunk
            .get("message")
            .and_then(|message| message.get("content"))
            .and_then(Value::as_str)
            .filter(|content| !content.is_empty())
        {
            self.content_bytes += content.len();
            if self.content_bytes > MAX_CONTENT_BYTES {
                return Err("本地模型正文超过大小限制，请分批生成".to_string());
            }
            let content = content.to_string();
            self.result.text.push_str(&content);
            (self.delta)(&content);
        }
        if let Some(calls) = chunk
            .get("message")
            .and_then(|message| message.get("tool_calls"))
            .and_then(Value::as_array)
        {
            for call in calls {
                let name = call
                    .get("function")
                    .and_then(|function| function.get("name"))
                    .and_then(Value::as_str)
                    .ok_or_else(generic_error)?;
                let arguments = call
                    .get("function")
                    .and_then(|function| function.get("arguments"))
                    .cloned()
                    .ok_or_else(generic_error)?;
                self.content_bytes += arguments.to_string().len();
                if self.content_bytes > MAX_CONTENT_BYTES {
                    return Err("本地模型工具参数超过大小限制，请分批生成".to_string());
                }
                self.result.calls.push(json!({
                    "id": uuid::Uuid::new_v4().to_string(),
                    "name": name,
                    "arguments": arguments,
                }));
            }
            if self.result.calls.len() > 16 {
                return Err("本次工具调用数量超过限制".to_string());
            }
        }
        if chunk.get("done").and_then(Value::as_bool) == Some(true) {
            self.done = true;
            self.result.input_tokens = json_count(chunk.get("prompt_eval_count"));
            self.result.output_tokens = json_count(chunk.get("eval_count"));
            if chunk.get("done_reason").and_then(Value::as_str) == Some("length") {
                self.result.stop_reason = Some("length");
                self.result.calls.clear();
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<Value, String> {
        if !self.done {
            return Err("本地模型连接提前结束，回复未完成".to_string());
        }
        Ok(self.result.to_json())
    }
}

fn json_count(value: Option<&Value>) -> u64 {
    value
        .and_then(|value| {
            value
                .as_u64()
                .or_else(|| value.as_f64().map(|number| number.max(0.0) as u64))
        })
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// 请求执行
// ---------------------------------------------------------------------------

fn request_openai(
    profile: &ModelProfile,
    key: Option<&str>,
    request: &ChatRequest,
    delta: &mut dyn FnMut(&str),
) -> Result<Value, String> {
    let endpoint = endpoint_url(profile, "chat/completions")?;
    let body = Zeroizing::new(build_body(profile, request, Protocol::OpenAiCompatible)?);
    let headers = headers(key);
    let mut parser = OpenAiStream::new(delta);
    post_stream(&endpoint, &headers, &body, &mut |line| parser.line(line))?;
    parser.finish()
}

fn request_ollama(
    profile: &ModelProfile,
    key: Option<&str>,
    request: &ChatRequest,
    delta: &mut dyn FnMut(&str),
) -> Result<Value, String> {
    let endpoint = endpoint_url(profile, "api/chat")?;
    let body = Zeroizing::new(build_body(profile, request, Protocol::Ollama)?);
    let headers = headers(key);
    let mut parser = OllamaStream::new(delta);
    post_stream(&endpoint, &headers, &body, &mut |line| parser.line(line))?;
    parser.finish()
}

fn headers(key: Option<&str>) -> Zeroizing<String> {
    let mut headers = String::from("Content-Type: application/json\r\nAccept: text/event-stream");
    if let Some(key) = key {
        headers.push_str("\r\nAuthorization: Bearer ");
        headers.push_str(key);
    }
    Zeroizing::new(headers)
}

/// 模型接口 URL（`model-endpoint.ts` 同语义；导入时已校验，这里防 Store 被改坏）。
struct Endpoint {
    secure: bool,
    host: String,
    port: u16,
    path: String,
}

fn endpoint_url(profile: &ModelProfile, target: &str) -> Result<Endpoint, String> {
    let base_url = profile.base_url.trim_end_matches('/');
    let Some((scheme, rest)) = base_url.split_once("://") else {
        return Err(generic_error());
    };
    let scheme = scheme.to_ascii_lowercase();
    if rest.contains('?') || rest.contains('#') || rest.contains('@') {
        return Err(generic_error());
    }
    let authority = rest.split('/').next().unwrap_or("");
    let host_port = authority;
    let (host, port) = if let Some(inner) = host_port.strip_prefix('[') {
        let Some(end) = inner.find(']') else {
            return Err(generic_error());
        };
        let host = &inner[..end];
        if host.parse::<Ipv6Addr>().is_err() {
            return Err(generic_error());
        }
        let rest = &inner[end + 1..];
        let port = if let Some(port) = rest.strip_prefix(':') {
            port.parse::<u16>().map_err(|_| generic_error())?
        } else if rest.is_empty() {
            default_port(&scheme)?
        } else {
            return Err(generic_error());
        };
        (host.to_string(), port)
    } else {
        let (host, port) = match host_port.rsplit_once(':') {
            Some((host, port)) if !host.contains(':') => (
                host.to_string(),
                port.parse::<u16>().map_err(|_| generic_error())?,
            ),
            Some(_) => return Err(generic_error()),
            None => (host_port.to_string(), default_port(&scheme)?),
        };
        (host, port)
    };
    if host.is_empty() {
        return Err(generic_error());
    }
    let loopback = matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1");
    if !loopback && scheme != "https" {
        return Err(generic_error());
    }
    if profile.location == Location::Local && !loopback {
        return Err(generic_error());
    }
    let base_path = rest[authority.len()..].trim_start_matches('/');
    let mut path = String::from("/");
    if !base_path.is_empty() {
        path.push_str(base_path);
        path.push('/');
    }
    path.push_str(target.trim_start_matches('/'));
    Ok(Endpoint {
        secure: scheme == "https",
        host,
        port,
        path,
    })
}

fn default_port(scheme: &str) -> Result<u16, String> {
    match scheme {
        "https" => Ok(443),
        "http" => Ok(80),
        _ => Err(generic_error()),
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

struct WinHttpHandle(*mut c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Networking::WinHttp::WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// 同步 POST 并逐行回调（WinHTTP 系统 TLS/代理；不跟随重定向）。
fn post_stream(
    endpoint: &Endpoint,
    headers: &str,
    body: &[u8],
    on_line: &mut dyn FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    let agent = wide("TooDesktop/0.1.7 (upstream-config-import)");
    let session = unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    if session.is_null() {
        return Err(generic_error());
    }
    let session = WinHttpHandle(session);
    unsafe {
        WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, RECEIVE_TIMEOUT_MS);
    }
    let host = wide(&endpoint.host);
    let connect = unsafe { WinHttpConnect(session.0, host.as_ptr(), endpoint.port, 0) };
    if connect.is_null() {
        return Err(generic_error());
    }
    let connect = WinHttpHandle(connect);
    let verb = wide("POST");
    let path = wide(&endpoint.path);
    let request = unsafe {
        WinHttpOpenRequest(
            connect.0,
            verb.as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            if endpoint.secure {
                WINHTTP_FLAG_SECURE
            } else {
                0
            },
        )
    };
    if request.is_null() {
        return Err(generic_error());
    }
    let request = WinHttpHandle(request);
    let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    unsafe {
        WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            &policy as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }
    let mut headers_wide = wide(headers);
    let sent = unsafe {
        WinHttpSendRequest(
            request.0,
            headers_wide.as_ptr(),
            u32::MAX,
            body.as_ptr() as *const c_void,
            body.len() as u32,
            body.len() as u32,
            0,
        )
    };
    headers_wide.zeroize();
    if sent == 0 {
        return Err(generic_error());
    }
    if unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) } == 0 {
        return Err(generic_error());
    }
    let mut status: u32 = 0;
    let mut length = std::mem::size_of::<u32>() as u32;
    let queried = unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            &mut status as *mut u32 as *mut c_void,
            &mut length,
            std::ptr::null_mut(),
        )
    };
    if queried == 0 {
        return Err(generic_error());
    }
    if !(200..300).contains(&status) {
        return Err(format!("模型接口请求失败（HTTP {status}）"));
    }
    let deadline = Instant::now() + REQUEST_TIMEOUT;
    let mut pending: Vec<u8> = Vec::new();
    let mut total = 0usize;
    loop {
        if Instant::now() > deadline {
            return Err("模型接口请求超时".to_string());
        }
        let mut available: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(request.0, &mut available) } == 0 {
            return Err(generic_error());
        }
        if available == 0 {
            break;
        }
        let want = available.min(64 * 1024) as usize;
        let mut buffer = vec![0u8; want];
        let mut read: u32 = 0;
        if unsafe {
            WinHttpReadData(
                request.0,
                buffer.as_mut_ptr() as *mut c_void,
                want as u32,
                &mut read,
            )
        } == 0
        {
            return Err(generic_error());
        }
        if read == 0 {
            break;
        }
        total += read as usize;
        if total > MAX_STREAM_BYTES {
            return Err("模型接口流数据超过大小限制".to_string());
        }
        pending.extend_from_slice(&buffer[..read as usize]);
        while let Some(index) = pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = pending.drain(..=index).collect();
            let line = &line[..line.len() - 1];
            let line = std::str::from_utf8(line).map_err(|_| generic_error())?;
            let line = line.strip_suffix('\r').unwrap_or(line);
            on_line(line)?;
        }
    }
    if !pending.is_empty() {
        let line = std::str::from_utf8(&pending).map_err(|_| generic_error())?;
        let line = line.strip_suffix('\r').unwrap_or(line);
        let line = line.to_string();
        on_line(&line)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 单测（不 spawn、不联网）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::upstream_import::FORMAT;

    fn profile() -> ModelProfile {
        ModelProfile {
            id: "01234567-89ab-cdef-0123-456789abcdef".into(),
            revision: 3,
            name: "测试服务".into(),
            protocol: Protocol::OpenAiCompatible,
            location: Location::Remote,
            base_url: "https://api.example.com/v1/".into(),
            model: "example-model".into(),
            vision: true,
            tools: true,
            context_window: 131_072,
            max_tokens: 16_384,
        }
    }

    fn persisted(profile: ModelProfile, sealed_key: Option<String>) -> PersistedImport {
        PersistedImport {
            version: 1,
            format: FORMAT.into(),
            imported_at: 1,
            imported_local: "2026-01-01 00:00".into(),
            source_id: "0123456789abcdef".into(),
            models: vec![StoredModel {
                id: profile.id,
                revision: profile.revision,
                name: profile.name,
                protocol: profile.protocol.as_str().into(),
                location: profile.location.as_str().into(),
                base_url: profile.base_url,
                model: profile.model,
                vision: profile.vision,
                tools: profile.tools,
                context_window: profile.context_window,
                max_tokens: profile.max_tokens,
                sealed_key,
            }],
            voice_asr: None,
            voice_tts: None,
        }
    }

    #[test]
    fn installed_profile_is_available_and_choice_matches_upstream_fields() {
        let model = ConfiguredModel::empty();
        assert!(!model.available());
        model.install(persisted(profile(), None));
        assert!(model.available());
        let choice = model.model_choice().expect("choice");
        for field in [
            "id",
            "revision",
            "name",
            "model",
            "location",
            "vision",
            "tools",
            "contextWindow",
            "maxTokens",
        ] {
            assert!(choice.get(field).is_some(), "缺少字段 {field}");
        }
        assert!(choice.get("hasKey").is_none());
        assert!(choice.get("baseUrl").is_none());
        let summary = model.summary().expect("summary");
        assert_eq!(summary.models, 1);
        assert_eq!(summary.keys, 0);
        model.clear();
        assert!(!model.available());
        assert!(model.summary().is_none());
    }

    #[test]
    fn unavailable_message_keeps_upstream_fallback() {
        let model = ConfiguredModel::empty();
        assert_eq!(model.unavailable_message(), MSG_NO_MODEL);
        let error = model
            .chat(
                &json!({"messages":[],"tools":[],"maxTokens":1}),
                &mut |_| {},
            )
            .unwrap_err();
        assert_eq!(error, MSG_NO_MODEL);
    }

    #[test]
    fn endpoint_url_matches_upstream_rules_without_leaking() {
        let endpoint = endpoint_url(&profile(), "chat/completions").unwrap();
        assert!(endpoint.secure);
        assert_eq!(endpoint.host, "api.example.com");
        assert_eq!(endpoint.port, 443);
        assert_eq!(endpoint.path, "/v1/chat/completions");

        let mut local = profile();
        local.location = Location::Local;
        local.base_url = "http://127.0.0.1:11434".into();
        let endpoint = endpoint_url(&local, "api/chat").unwrap();
        assert!(!endpoint.secure);
        assert_eq!(endpoint.port, 11434);
        assert_eq!(endpoint.path, "/api/chat");

        let mut bad = profile();
        bad.base_url = "http://api.example.com/v1".into();
        let error = endpoint_url(&bad, "chat/completions").err().unwrap();
        assert!(!error.contains("api.example.com"));
    }

    #[test]
    fn request_messages_match_upstream_payload_shape() {
        let request: ChatRequest = serde_json::from_value(json!({
            "messages": [
                {"role": "user", "content": "你好", "images": [{"data": "QUJD", "mimeType": "image/png"}]},
                {"role": "assistant", "content": "", "toolCalls": [{"id": "c1", "name": "read", "arguments": {"path": "a"}}]},
                {"role": "tool", "content": "ok", "toolName": "read", "toolCallId": "c1"}
            ],
            "tools": [{"name": "read", "description": "读文件", "parameters": {"type": "object"}}],
            "maxTokens": 64
        }))
        .unwrap();
        request.validate().unwrap();
        let body: Value = serde_json::from_slice(
            &build_body(&profile(), &request, Protocol::OpenAiCompatible).unwrap(),
        )
        .unwrap();
        assert_eq!(body["model"], "example-model");
        assert_eq!(body["stream"], true);
        assert_eq!(body["max_tokens"], 64);
        assert_eq!(body["messages"][0]["content"][0]["type"], "text");
        assert_eq!(
            body["messages"][0]["content"][1]["image_url"]["url"],
            "data:image/png;base64,QUJD"
        );
        assert_eq!(body["messages"][1]["tool_calls"][0]["type"], "function");
        assert_eq!(
            body["messages"][1]["tool_calls"][0]["function"]["arguments"],
            "{\"path\":\"a\"}"
        );
        assert_eq!(body["messages"][2]["tool_call_id"], "c1");
        assert_eq!(body["tools"][0]["function"]["name"], "read");
    }

    #[test]
    fn encrypted_store_key_failure_is_friendly_and_does_not_echo_cipher() {
        let model = ConfiguredModel::empty();
        model.install(persisted(profile(), Some("v1:AAAA".into())));
        let error = model
            .chat(
                &json!({"messages":[{"role":"user","content":"hi"}],"tools":[],"maxTokens":16}),
                &mut |_| {},
            )
            .unwrap_err();
        assert_eq!(error, MSG_UNDECRYPTABLE);
        assert!(!error.contains("AAAA"));
    }

    #[test]
    fn parse_and_validate_stream_helpers() {
        let mut deltas = Vec::new();
        {
            let mut delta = |text: &str| deltas.push(text.to_string());
            let mut parser = OpenAiStream::new(&mut delta);
            parser
                .line("data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"你\"}}]}")
                .unwrap();
            parser.line("").unwrap();
            parser
                .line("data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"好\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":2,\"completion_tokens\":2}}")
                .unwrap();
            parser.line("").unwrap();
            parser.line("data: [DONE]").unwrap();
            parser.line("").unwrap();
            let value = parser.finish().unwrap();
            assert_eq!(value["text"], "你好");
            assert_eq!(value["inputTokens"], 2);
        }
        assert_eq!(deltas, vec!["你", "好"]);

        let mut deltas = Vec::new();
        {
            let mut delta = |text: &str| deltas.push(text.to_string());
            let mut parser = OllamaStream::new(&mut delta);
            parser
                .line("{\"message\":{\"content\":\"嗨\"},\"done\":false}")
                .unwrap();
            parser
                .line("{\"message\":{\"content\":\"\"},\"done\":true,\"prompt_eval_count\":1,\"eval_count\":2}")
                .unwrap();
            let value = parser.finish().unwrap();
            assert_eq!(value["text"], "嗨");
            assert_eq!(value["outputTokens"], 2);
        }
        assert_eq!(deltas, vec!["嗨"]);
    }
}
