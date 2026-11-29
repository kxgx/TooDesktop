//! 聊天会话与消息持久化（P6）。**不做 LLM 推理**：对话回合由 Node 侧车（Pi + 语音）
//! 执行，本模块只提供数据与状态。
//!
//! 规范来源：
//! - `packages/core/tuling-chat.ts:90,140-147,645-651,653-654,677,781`：每个角色一个
//!   `session*.json`（只存 Pi 会话 id；清空写 `{}`；删除角色删文件）；
//! - `packages/core/tuling-chat.ts:608-631`：从 Pi 会话正文
//!   `agent/sessions/<id>/*.jsonl` 还原全部消息（时间顺序、去掉隐藏标记/表情标记）；
//! - `packages/contracts/tuling.ts:5,93-127`：`TulingMessage` 字段；
//! - `packages/core/character-prompt.ts:37-61`：时间戳/表情标记的剥离规则。
//!
//! 数据分工（与 TS 一致 + 一处 Rust 侧补充）：
//! 1. **Pi 独占正文**：`agent/sessions/<id>/*.jsonl` 只读，绝不写（`architecture.md:118`
//!    原始记录不双写）；
//! 2. **角色 → 会话指针**：`session.json`（图零零）/ `session-<charId>.json`，读写成
//!    TS 的紧凑 JSON，可互读；
//! 3. **本机显示层消息**：TS 的 `local` 消息（关键词回复、记忆回执等）只在内存里，
//!    Rust 需要跨重启显示，落在 `chat/<character>.jsonl`（追加 + 最近 500 条）。它们
//!    不是第二份聊天历史：合并读取时按 `(role,text,at)` 去重，Pi 已有的一律以 Pi 为准。
//!
//! 分页/顺序/最近会话的黄金用例见 `tests/p6_chat.rs` 与
//! `tests/fixtures/p6/chat/…`（fixture 由 `tools/p6-fixtures.mjs` 用 TS 规则生成）。

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use crate::logic::memory::ChatRole;

use crate::logic::memory::{iso_from_millis, now_ms, parse_iso_millis, ChatLine};
use crate::logic::store::contracts::{is_uuid, new_uuid};
use crate::logic::store::StoreError;

/// 图零零的会话指针文件（`session.json`）。
pub const SESSION_FILE: &str = "session.json";
/// 用户角色的会话指针前缀（`session-<charId>.json`）。
pub const SESSION_PREFIX: &str = "session-";
/// 内置角色 id。
pub const BUILTIN_CHARACTER: &str = "tuling";
/// 显示层消息日志目录。
pub const CHAT_DIR: &str = "chat";
/// 显示层消息最多保留的条数（超出时重写文件；TS 只保留内存里的最近 80 条）。
pub const MAX_APPENDED: usize = 500;
/// 单条消息内容上限（与 `tuling send` 一致）。
pub const MAX_MESSAGE_CHARS: usize = 2000;
/// 默认分页大小（聊天页一次显示最近 80 条）。
pub const DEFAULT_PAGE_LIMIT: usize = 80;
/// 分页上限。
pub const MAX_PAGE_LIMIT: usize = 200;

/// 角色 id 规则：内置 `tuling` 或 `char-<36 位小写 hex/连字符>`（`characterIdSchema`）。
static CHARACTER_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:tuling|char-[a-f0-9-]{36})$").expect("内置正则"));
/// Pi 会话 id：小写 UUID 形态（`tuling-chat.ts:146` 的 `^[a-f0-9-]{36}$`）。
static SESSION_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-f0-9-]{36}$").expect("内置正则"));
/// 用户消息开头的隐藏标记（`character-prompt.ts:39`）。
static CONTEXT_MARKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\[(?:现在 [^\]]{1,40}|相关经历：[^\]]{0,800}|上一段对话：[^\]]{0,1500})\] )+")
        .expect("内置正则")
});
/// 句首表情标记（`character-prompt.ts:52`）。
static EXPRESSION_TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[【\[]\s*(开心|害羞|难过|生气|惊讶|思考|平静)\s*[】\]]").expect("内置正则")
});
/// 正在流式到达的半截表情标记（`character-prompt.ts:61`）。
static PARTIAL_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[【\[]([^】\]]{0,3})$").expect("内置正则"));

const CODE_IO_ERROR: &str = "io_error";
const CODE_INVALID_DATA: &str = "invalid_request";

// ---------------------------------------------------------------------------
// 类型
// ---------------------------------------------------------------------------

/// 一条聊天消息（`TulingMessage`，`contracts/tuling.ts:5`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatMessage {
    /// 消息 id（Pi 消息用会话 + 序号生成展示 id；本机追加的用 v4 UUID）。
    pub id: String,
    /// 说话的人。
    pub role: ChatRole,
    /// 内容。
    pub text: String,
    /// 时间（毫秒时间戳）。
    pub at: i64,
    /// 这句话播放的动作（`play_action`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}

impl ChatMessage {
    /// 校验并归一化（追加命令用）。
    pub fn validate(&self) -> Result<(), StoreError> {
        if self.id.is_empty() || self.id.chars().count() > 200 {
            return Err(invalid("消息 id 需为 1–200 个字符"));
        }
        let length = self.text.chars().count();
        if length == 0 || length > MAX_MESSAGE_CHARS {
            return Err(invalid("消息内容需为 1–2000 个字符"));
        }
        if self.at < 0 {
            return Err(invalid("消息时间不能为负"));
        }
        Ok(())
    }
}

/// 分页结果（`chat.session.messages` 的回复）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatPage {
    /// 这一页的消息（按时间升序）。
    pub messages: Vec<ChatMessage>,
    /// 全部消息条数。
    pub total: usize,
    /// 起始偏移。
    pub offset: usize,
    /// 本次请求的分页大小。
    pub limit: usize,
    /// 后面还有没有。
    pub has_more: bool,
}

/// 最近会话（`chat.session.list`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSessionSummary {
    /// 角色 id（`tuling` = 图零零）。
    pub character_id: String,
    /// 角色名（用于标题）。
    pub character_name: String,
    /// Pi 会话 id。
    pub session_id: String,
    /// 会话标题（与 TS `assistant.rename` 的 `和{name}聊天` 一致）。
    pub title: String,
    /// 最后一条消息的时间（毫秒；没有消息时取指针文件修改时间）。
    pub updated_at: i64,
    /// 消息条数。
    pub message_count: usize,
    /// 最后一条消息（最多 80 字）。
    pub last_text: String,
}

/// `chat.session.get` 的状态。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSessionState {
    /// 角色 id（`tuling` = 图零零）。
    pub character_id: String,
    /// Pi 会话 id（`{}` = 还没有对话）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// 全部消息条数。
    pub total: usize,
    /// 最近一页消息。
    pub messages: Vec<ChatMessage>,
}

/// 追加一条消息的入参（`chat.session.append`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatAppendInput {
    /// user / assistant。
    pub role: ChatRole,
    /// 内容（trim 后 1–2000）。
    pub text: String,
    /// 时间（毫秒；缺省 = 现在）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    /// 动作标签。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}

// ---------------------------------------------------------------------------
// 命令参数（`chat.session.*`，字段 camelCase；characterId 缺省 = 当前角色）
// ---------------------------------------------------------------------------

/// `chat.session.list`。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatSessionListArgs {}

/// `chat.session.get` / `chat.session.clear` / `chat.session.forget`。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatSessionCharacterArgs {
    /// 角色 id（缺省 = 当前角色；`tuling` = 图零零）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_id: Option<String>,
}

/// `chat.session.messages`。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatSessionMessagesArgs {
    /// 角色 id（缺省 = 当前角色）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_id: Option<String>,
    /// Pi 会话 id（缺省 = 指针里的会话）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// 起始偏移（缺省 0）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<usize>,
    /// 分页大小（缺省 80，1–200）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

/// `chat.session.append`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatSessionAppendArgs {
    /// 角色 id（缺省 = 当前角色）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_id: Option<String>,
    /// 消息。
    pub message: ChatAppendInput,
}

/// `chat.session.attach`（侧车建好 Pi 会话后回写指针）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatSessionAttachArgs {
    /// 角色 id（缺省 = 当前角色）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_id: Option<String>,
    /// Pi 会话 id（小写 UUID）。
    pub session_id: String,
}

/// 规范化的角色 id（`tuling` = 图零零）。
pub fn character_key(character_id: Option<&str>) -> String {
    builtin_character(character_id)
        .unwrap_or(BUILTIN_CHARACTER)
        .to_string()
}

// ---------------------------------------------------------------------------
// 会话指针（与 TS 互读写）
// ---------------------------------------------------------------------------

/// 角色 id 是否合法（内置或 `char-UUID 标识`）。
pub fn is_character_id(value: &str) -> bool {
    CHARACTER_ID.is_match(value)
}

/// 把命令里的可省略角色 id 归一化：`None` / `tuling` 都是图零零。
pub fn builtin_character(character_id: Option<&str>) -> Option<&str> {
    match character_id {
        None | Some(BUILTIN_CHARACTER) => None,
        Some(id) => Some(id),
    }
}

/// `session.json` / `session-<charId>.json` 的路径（`tuling-chat.ts:90`）。
pub fn session_path(root: &Path, character_id: Option<&str>) -> Result<PathBuf, StoreError> {
    match builtin_character(character_id) {
        None => Ok(root.join(SESSION_FILE)),
        Some(id) => {
            if !is_character_id(id) {
                return Err(invalid("角色 id 不正确"));
            }
            Ok(root.join(format!("{SESSION_PREFIX}{id}.json")))
        }
    }
}

/// 读指针里的 Pi 会话 id（`{}` / 坏文件 / 非 UUID = 还没有对话）。
pub fn read_session_id(
    root: &Path,
    character_id: Option<&str>,
) -> Result<Option<String>, StoreError> {
    let path = session_path(root, character_id)?;
    let Ok(raw) = fs::read_to_string(&path) else {
        return Ok(None);
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return Ok(None);
    };
    Ok(value
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| SESSION_ID.is_match(id))
        .map(str::to_string))
}

/// 指针文件是否合法（`is_id_ok`）。
pub fn is_session_id(value: &str) -> bool {
    SESSION_ID.is_match(value)
}

/// 写指针（`writeFileSync(sessionFile(), JSON.stringify({id}))` 的等价物）。
pub fn write_session_id(
    root: &Path,
    character_id: Option<&str>,
    session_id: &str,
) -> Result<(), StoreError> {
    if !is_session_id(session_id) {
        return Err(invalid("会话 id 不正确"));
    }
    let path = session_path(root, character_id)?;
    fs::create_dir_all(root).map_err(io_error)?;
    fs::write(&path, format!("{{\"id\":\"{session_id}\"}}")).map_err(io_error)
}

/// 清空指针（TS `writeFileSync(sessionFile(), '{}')`）。
pub fn clear_session(root: &Path, character_id: Option<&str>) -> Result<(), StoreError> {
    let path = session_path(root, character_id)?;
    if path.exists() {
        fs::write(&path, "{}").map_err(io_error)?;
    }
    Ok(())
}

/// 角色删除了：指针与显示层日志都删掉（`forgetCharacter` + `removed(id)`）。
pub fn forget_character(root: &Path, character_id: &str) -> Result<(), StoreError> {
    if !is_character_id(character_id) {
        return Err(invalid("角色 id 不正确"));
    }
    if character_id != BUILTIN_CHARACTER {
        let path = session_path(root, Some(character_id))?;
        let _ = fs::remove_file(path);
    }
    let _ = fs::remove_file(log_path(root, character_id)?);
    Ok(())
}

// ---------------------------------------------------------------------------
// 隐藏标记与表情标记（`character-prompt.ts`）
// ---------------------------------------------------------------------------

/// 去掉用户消息开头的隐藏标记（`withoutTimeStamp`）。
pub fn without_time_stamp(text: &str) -> String {
    CONTEXT_MARKS.replace(text, "").to_string()
}

/// 去掉表情标记（`withoutExpressionTags`：替换后去掉前导空白）。
pub fn without_expression_tags(text: &str) -> String {
    EXPRESSION_TAG
        .replace_all(text, "")
        .trim_start()
        .to_string()
}

/// 流式时隐藏还没到齐的半截标记（`withoutPartialTag`）。
pub fn without_partial_tag(text: &str) -> String {
    let stripped = without_expression_tags(text);
    PARTIAL_TAG.replace(&stripped, "").to_string()
}

/// 一句话的表情（`sentenceExpression`）：第一个标记 + 去掉标记的正文。
pub fn sentence_expression(sentence: &str) -> (Option<&'static str>, String) {
    let mood = EXPRESSION_TAG.captures(sentence).and_then(|captures| {
        let name = captures.get(1)?.as_str();
        Some(match name {
            "开心" => "happy",
            "害羞" => "shy",
            "难过" => "sad",
            "生气" => "angry",
            "惊讶" => "surprised",
            "思考" => "thinking",
            _ => "calm",
        })
    });
    (mood, without_expression_tags(sentence))
}

// ---------------------------------------------------------------------------
// Pi 会话正文（只读）
// ---------------------------------------------------------------------------

/// `agent/sessions/<sessionId>` 目录。
pub fn transcript_dir(root: &Path, session_id: &str) -> Result<PathBuf, StoreError> {
    if !is_session_id(session_id) {
        return Err(invalid("会话 id 不正确"));
    }
    Ok(root.join("agent").join("sessions").join(session_id))
}

/// 读 Pi 的会话正文（`tuling-chat.ts:608-631` 等价）：按时间升序、去掉隐藏/表情标记。
pub fn read_transcript(root: &Path, session_id: &str) -> Result<Vec<ChatMessage>, StoreError> {
    let directory = transcript_dir(root, session_id)?;
    let Ok(entries) = fs::read_dir(&directory) else {
        return Ok(Vec::new());
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("jsonl"))
        .collect();
    files.sort();
    let mut messages = Vec::new();
    let mut ordinal = 0usize;
    for file in files {
        let Ok(raw) = fs::read_to_string(&file) else {
            continue;
        };
        for line in raw.split('\n') {
            if line.trim().is_empty() {
                continue;
            }
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if entry.get("type").and_then(Value::as_str) != Some("message") {
                continue;
            }
            let Some(message) = entry.get("message") else {
                continue;
            };
            let role = match message.get("role").and_then(Value::as_str) {
                Some("user") => ChatRole::User,
                Some("assistant") => ChatRole::Assistant,
                _ => continue,
            };
            let raw_text = match message.get("content") {
                Some(Value::String(text)) => text.clone(),
                Some(Value::Array(parts)) => parts
                    .iter()
                    .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
                    .filter_map(|part| part.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join(""),
                _ => String::new(),
            };
            let text = match role {
                ChatRole::User => without_time_stamp(&raw_text),
                ChatRole::Assistant => without_expression_tags(&raw_text),
            };
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let at = match message.get("timestamp").and_then(Value::as_f64) {
                Some(value) if value.is_finite() => value as i64,
                _ => entry
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .and_then(parse_iso_millis)
                    .unwrap_or(0),
            };
            ordinal += 1;
            messages.push(ChatMessage {
                id: format!("pi-{session_id}-{ordinal}"),
                role,
                text: trimmed.to_string(),
                at,
                action: None,
            });
        }
    }
    messages.sort_by_key(|message| message.at);
    Ok(messages)
}

// ---------------------------------------------------------------------------
// 显示层消息日志（Rust 侧补充）
// ---------------------------------------------------------------------------

/// `<root>/chat/<character>.jsonl`。
pub fn log_path(root: &Path, character_id: &str) -> Result<PathBuf, StoreError> {
    if !is_character_id(character_id) {
        return Err(invalid("角色 id 不正确"));
    }
    Ok(root.join(CHAT_DIR).join(format!("{character_id}.jsonl")))
}

/// 读显示层消息（坏行跳过）。
pub fn read_appended(root: &Path, character_id: &str) -> Result<Vec<ChatMessage>, StoreError> {
    let path = log_path(root, character_id)?;
    let Ok(raw) = fs::read_to_string(&path) else {
        return Ok(Vec::new());
    };
    Ok(raw
        .split('\n')
        .filter(|line| !line.trim().is_empty())
        .flat_map(|line| serde_json::from_str::<ChatMessage>(line).ok())
        .collect())
}

/// 追加一条显示层消息（超过 [`MAX_APPENDED`] 时只留最近的）。
pub fn append_message(
    root: &Path,
    character_id: &str,
    message: &ChatMessage,
) -> Result<ChatMessage, StoreError> {
    let mut message = message.clone();
    message.text = message.text.trim().to_string();
    message.validate()?;
    let path = log_path(root, character_id)?;
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory).map_err(io_error)?;
    }
    let existing = read_appended(root, character_id)?;
    let mut lines: Vec<String> = existing
        .iter()
        .map(|message| serde_json::to_string(message).unwrap_or_default())
        .collect();
    lines.push(serde_json::to_string(&message).map_err(|error| invalid(error.to_string()))?);
    if lines.len() > MAX_APPENDED {
        let drop = lines.len() - MAX_APPENDED;
        lines.drain(0..drop);
    }
    let mut text = lines.join("\n");
    text.push('\n');
    let mut partial = path.clone().into_os_string();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    fs::write(&partial, text).map_err(io_error)?;
    fs::rename(&partial, &path).map_err(io_error)?;
    Ok(message)
}

// ---------------------------------------------------------------------------
// 合并 / 分页 / 最近会话
// ---------------------------------------------------------------------------

/// 合并 Pi 正文与显示层消息：按时间升序，`(role,text,at)` 去重（Pi 优先）。
pub fn merge_messages(
    transcript: Vec<ChatMessage>,
    appended: Vec<ChatMessage>,
) -> Vec<ChatMessage> {
    let mut seen: HashSet<(ChatRole, String, i64)> = HashSet::new();
    let mut merged: Vec<ChatMessage> = Vec::with_capacity(transcript.len() + appended.len());
    for message in transcript {
        seen.insert((message.role, message.text.clone(), message.at));
        merged.push(message);
    }
    for message in appended {
        if seen.contains(&(message.role, message.text.clone(), message.at)) {
            continue;
        }
        seen.insert((message.role, message.text.clone(), message.at));
        merged.push(message);
    }
    merged.sort_by_key(|message| message.at);
    merged
}

/// 全部消息（Pi 正文 + 显示层；会话 id 为空时只有显示层）。
pub fn history(
    root: &Path,
    character_id: Option<&str>,
    session_id: Option<&str>,
) -> Result<Vec<ChatMessage>, StoreError> {
    let character = builtin_character(character_id).unwrap_or(BUILTIN_CHARACTER);
    let transcript = match session_id {
        Some(session_id) if is_session_id(session_id) => read_transcript(root, session_id)?,
        _ => Vec::new(),
    };
    let appended = read_appended(root, character)?;
    Ok(merge_messages(transcript, appended))
}

/// 分页（按时间升序，`offset` 从 0 开始；`limit` 夹在 1–200）。
pub fn page(messages: &[ChatMessage], offset: usize, limit: usize) -> ChatPage {
    let limit = limit.clamp(1, MAX_PAGE_LIMIT);
    let total = messages.len();
    let start = offset.min(total);
    let end = (start + limit).min(total);
    ChatPage {
        messages: messages[start..end].to_vec(),
        total,
        offset,
        limit,
        has_more: end < total,
    }
}

/// 最近 `limit` 条（聊天页首屏）。
pub fn recent(messages: &[ChatMessage], limit: usize) -> Vec<ChatMessage> {
    let limit = limit.clamp(1, MAX_PAGE_LIMIT);
    let start = messages.len().saturating_sub(limit);
    messages[start..].to_vec()
}

/// 会话 id + 消息 → `ChatSessionState`（最近一页）。
pub fn session_state(
    root: &Path,
    character_id: Option<&str>,
    session_id: Option<String>,
    limit: usize,
) -> Result<ChatSessionState, StoreError> {
    let messages = history(root, character_id, session_id.as_deref())?;
    let total = messages.len();
    Ok(ChatSessionState {
        character_id: builtin_character(character_id)
            .unwrap_or(BUILTIN_CHARACTER)
            .to_string(),
        session_id,
        total,
        messages: recent(&messages, limit),
    })
}

/// 扫描指针文件，按最后活动时间倒序返回最近会话。
pub fn recent_sessions(
    root: &Path,
    names: &BTreeMap<String, String>,
) -> Result<Vec<ChatSessionSummary>, StoreError> {
    let Ok(entries) = fs::read_dir(root) else {
        return Ok(Vec::new());
    };
    let mut summaries = Vec::new();
    for entry in entries.filter_map(|entry| entry.ok()) {
        let path = entry.path();
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !file_name.ends_with(".json") {
            continue;
        }
        let character_id = if file_name == SESSION_FILE {
            BUILTIN_CHARACTER.to_string()
        } else if let Some(rest) = file_name
            .strip_prefix(SESSION_PREFIX)
            .and_then(|name| name.strip_suffix(".json"))
        {
            if !is_character_id(rest) {
                continue;
            }
            rest.to_string()
        } else {
            continue;
        };
        let Some(session_id) = read_session_id(root, Some(character_id.as_str()))? else {
            continue;
        };
        let messages = read_transcript(root, &session_id)?;
        let appended = read_appended(root, &character_id)?;
        let merged = merge_messages(messages, appended);
        let modified = path
            .metadata()
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0);
        let updated_at = merged.last().map(|message| message.at).unwrap_or(modified);
        let character_name = names.get(&character_id).cloned().unwrap_or_else(|| {
            if character_id == BUILTIN_CHARACTER {
                "图零零".to_string()
            } else {
                "角色".to_string()
            }
        });
        summaries.push(ChatSessionSummary {
            character_id: character_id.clone(),
            title: format!("和{character_name}聊天"),
            character_name,
            session_id,
            updated_at,
            message_count: merged.len(),
            last_text: merged
                .last()
                .map(|message| message.text.chars().take(80).collect())
                .unwrap_or_default(),
        });
    }
    summaries.sort_by(|left, right| {
        right
            .updated_at
            .cmp(&left.updated_at)
            .then(left.character_id.cmp(&right.character_id))
    });
    Ok(summaries)
}

/// 本机显示层消息里，供旧对话检索的行（`searchPast` 用）。
pub fn past_lines(root: &Path, character_id: Option<&str>) -> Result<Vec<ChatLine>, StoreError> {
    let character = builtin_character(character_id).unwrap_or(BUILTIN_CHARACTER);
    let session_id = read_session_id(root, character_id)?;
    let messages = history(root, Some(character), session_id.as_deref())?;
    Ok(messages
        .into_iter()
        .map(|message| ChatLine {
            role: message.role,
            text: message.text,
            at: message.at,
        })
        .collect())
}

/// 现在 + 毫秒 → ISO（`chat.session.append` 的时间回执）。
pub fn message_iso(message: &ChatMessage) -> String {
    iso_from_millis(message.at)
}

fn invalid(message: impl Into<String>) -> StoreError {
    StoreError::new(CODE_INVALID_DATA, message.into())
}

fn io_error(error: std::io::Error) -> StoreError {
    StoreError::new(CODE_IO_ERROR, format!("会话文件读写失败：{error}"))
}

/// 新消息的时间（缺省 = 现在）。
pub fn append_at(input: &ChatAppendInput) -> i64 {
    input.at.unwrap_or_else(now_ms)
}

/// 由追加入参构造消息（id 用 v4 UUID）。
pub fn message_from_input(input: &ChatAppendInput) -> ChatMessage {
    ChatMessage {
        id: new_uuid(),
        role: input.role,
        text: input.text.trim().to_string(),
        at: append_at(input),
        action: input.action.clone(),
    }
}

/// 会话 id 是否是合法 UUID（命令层校验用）。
pub fn validate_session_id(value: &str) -> Result<(), StoreError> {
    if is_session_id(value) {
        Ok(())
    } else {
        Err(invalid("会话 id 不正确"))
    }
}

/// UUID 校验（`chat.session.append` 的显式 id）。
pub fn is_message_id(value: &str) -> bool {
    is_uuid(value)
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
                "p6-chat-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn message(role: ChatRole, text: &str, at: i64) -> ChatMessage {
        ChatMessage {
            id: new_uuid(),
            role,
            text: text.to_string(),
            at,
            action: None,
        }
    }

    #[test]
    fn session_pointer_round_trips_ts_format() {
        let root = temp_dir("pointer");
        assert_eq!(read_session_id(&root, None).unwrap(), None);
        let id = "123e4567-e89b-12d3-a456-426614174000";
        write_session_id(&root, None, id).unwrap();
        assert_eq!(
            fs::read_to_string(root.join(SESSION_FILE)).unwrap(),
            format!("{{\"id\":\"{id}\"}}")
        );
        assert_eq!(read_session_id(&root, None).unwrap().as_deref(), Some(id));
        // 图零零既可以用 None 也可以用 "tuling"。
        assert_eq!(
            read_session_id(&root, Some("tuling")).unwrap().as_deref(),
            Some(id)
        );
        // 用户角色独立文件。
        let character = format!("char-{}", new_uuid());
        write_session_id(&root, Some(&character), id).unwrap();
        assert!(root.join(format!("session-{character}.json")).exists());
        assert!(read_session_id(&root, Some(&character)).unwrap().is_some());
        // 清空写 `{}`。
        clear_session(&root, None).unwrap();
        assert_eq!(fs::read_to_string(root.join(SESSION_FILE)).unwrap(), "{}");
        assert_eq!(read_session_id(&root, None).unwrap(), None);
        // 非法 id 拒绝。
        assert!(write_session_id(&root, None, "nope").is_err());
        assert!(session_path(&root, Some("../evil")).is_err());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn transcript_parses_lines_strips_marks_and_orders() {
        let root = temp_dir("transcript");
        let session = "123e4567-e89b-12d3-a456-426614174000";
        let dir = transcript_dir(&root, session).unwrap();
        fs::create_dir_all(&dir).unwrap();
        let header = serde_json::json!({"type":"session","version":3,"timestamp":"2026-11-28T10:00:00.000Z","id":session,"cwd":"C:/"});
        let user = serde_json::json!({
            "type":"message","id":"e1","parentId":null,"timestamp":"2026-11-28T10:00:01.000Z",
            "message":{"role":"user","content":"[现在 2026年11月28日 周六 10:00] 你好呀","timestamp":1764324001000i64}
        });
        let assistant = serde_json::json!({
            "type":"message","id":"e2","parentId":"e1","timestamp":"2026-11-28T10:00:02.000Z",
            "message":{"role":"assistant","content":[{"type":"text","text":"【开心】你好！"},{"type":"toolCall","name":"x"}],"timestamp":1764324002000i64}
        });
        let broken = "{not json";
        let other = serde_json::json!({"type":"model_change","id":"e3","parentId":"e2","timestamp":"2026-11-28T10:00:03.000Z"});
        let second = serde_json::json!({
            "type":"message","id":"e4","parentId":"e3","timestamp":"2026-11-28T10:00:04.000Z",
            "message":{"role":"user","content":"[相关经历：用户喜欢猫] 再说说","timestamp":1764324004000i64}
        });
        fs::write(
            dir.join("2026-11-28.jsonl"),
            format!(
                "{}\n{}\n{}\n{}\n{}\n{}\n",
                header, user, broken, assistant, other, second
            ),
        )
        .unwrap();
        let messages = read_transcript(&root, session).unwrap();
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0].text, "你好呀");
        assert_eq!(messages[0].role, ChatRole::User);
        assert_eq!(messages[1].text, "你好！");
        assert_eq!(messages[1].role, ChatRole::Assistant);
        assert_eq!(messages[2].text, "再说说");
        assert!(messages[0].at < messages[1].at && messages[1].at < messages[2].at);
        // 会话不存在 → 空。
        assert!(
            read_transcript(&root, "00000000-0000-4000-8000-000000000000")
                .unwrap()
                .is_empty()
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn appended_messages_merge_dedupe_and_page() {
        let root = temp_dir("merge");
        let session = "123e4567-e89b-12d3-a456-426614174000";
        let dir = transcript_dir(&root, session).unwrap();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("a.jsonl"),
            format!(
                "{}\n",
                serde_json::json!({
                    "type":"message","id":"e1","timestamp":"2026-11-28T10:00:00.000Z",
                    "message":{"role":"user","content":"第一句","timestamp":1000i64}
                })
            ),
        )
        .unwrap();
        let appended = append_message(
            &root,
            BUILTIN_CHARACTER,
            &message(ChatRole::Assistant, "第二句", 2000),
        )
        .unwrap();
        // 同一条重复追加不去重（单条追加只负责落盘），但合并时按 (role,text,at) 去重。
        append_message(&root, BUILTIN_CHARACTER, &appended).unwrap();
        append_message(
            &root,
            BUILTIN_CHARACTER,
            &message(ChatRole::User, "第三句", 3000),
        )
        .unwrap();
        let merged = history(&root, None, Some(session)).unwrap();
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].text, "第一句");
        assert_eq!(merged[1].text, "第二句");
        assert_eq!(merged[2].text, "第三句");
        let first = page(&merged, 0, 2);
        assert_eq!(first.messages.len(), 2);
        assert_eq!(first.total, 3);
        assert!(first.has_more);
        let second = page(&merged, 2, 2);
        assert_eq!(second.messages.len(), 1);
        assert!(!second.has_more);
        let empty = page(&merged, 99, 2);
        assert!(empty.messages.is_empty());
        assert_eq!(empty.offset, 99);
        // limit 夹取。
        assert_eq!(page(&merged, 0, 0).limit, 1);
        assert_eq!(page(&merged, 0, 999).limit, MAX_PAGE_LIMIT);
        // 最近 N 条。
        assert_eq!(recent(&merged, 2)[0].text, "第二句");
        // 会话状态。
        let state = session_state(&root, None, Some(session.to_string()), 2).unwrap();
        assert_eq!(state.total, 3);
        assert_eq!(state.messages.len(), 2);
        assert_eq!(state.character_id, "tuling");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn recent_sessions_are_sorted_and_titled() {
        let root = temp_dir("recent");
        let session = "123e4567-e89b-12d3-a456-426614174000";
        let other_session = "223e4567-e89b-12d3-a456-426614174000";
        let character = format!("char-{}", new_uuid());
        write_session_id(&root, None, session).unwrap();
        write_session_id(&root, Some(&character), other_session).unwrap();
        // 图零零：一条早消息；角色：一条晚消息。
        let builtin_dir = transcript_dir(&root, session).unwrap();
        fs::create_dir_all(&builtin_dir).unwrap();
        fs::write(
            builtin_dir.join("a.jsonl"),
            format!(
                "{}\n",
                serde_json::json!({
                    "type":"message","id":"e1","timestamp":"2026-11-27T10:00:00.000Z",
                    "message":{"role":"user","content":"昨天的消息","timestamp":1000i64}
                })
            ),
        )
        .unwrap();
        let character_dir = transcript_dir(&root, other_session).unwrap();
        fs::create_dir_all(&character_dir).unwrap();
        fs::write(
            character_dir.join("a.jsonl"),
            format!(
                "{}\n",
                serde_json::json!({
                    "type":"message","id":"e1","timestamp":"2026-11-28T10:00:00.000Z",
                    "message":{"role":"assistant","content":"最新的消息","timestamp":9000i64}
                })
            ),
        )
        .unwrap();
        let mut names = BTreeMap::new();
        names.insert(character.clone(), "小满".to_string());
        let sessions = recent_sessions(&root, &names).unwrap();
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].character_id, character);
        assert_eq!(sessions[0].title, "和小满聊天");
        assert_eq!(sessions[0].last_text, "最新的消息");
        assert_eq!(sessions[1].character_id, "tuling");
        assert_eq!(sessions[1].title, "和图零零聊天");
        assert_eq!(sessions[1].message_count, 1);
        // 清空指针后不再出现在最近会话。
        clear_session(&root, None).unwrap();
        assert_eq!(recent_sessions(&root, &names).unwrap().len(), 1);
        // 删除角色清掉指针与日志。
        forget_character(&root, &character).unwrap();
        assert!(!root.join(format!("session-{character}.json")).exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn append_rejects_empty_and_keeps_last_500() {
        let root = temp_dir("append-cap");
        assert!(
            append_message(&root, BUILTIN_CHARACTER, &message(ChatRole::User, "   ", 1)).is_err()
        );
        for index in 0..MAX_APPENDED + 5 {
            append_message(
                &root,
                BUILTIN_CHARACTER,
                &message(ChatRole::User, &format!("消息{index}"), index as i64 + 1),
            )
            .unwrap();
        }
        let messages = read_appended(&root, BUILTIN_CHARACTER).unwrap();
        assert_eq!(messages.len(), MAX_APPENDED);
        assert_eq!(messages[0].text, "消息5");
        assert!(CHAT_DIR == "chat");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn helper_text_rules_match_character_prompt() {
        assert_eq!(
            without_time_stamp("[现在 2026年11月28日 周六 10:00] 你好"),
            "你好"
        );
        assert_eq!(
            without_time_stamp("[相关经历：用户喜欢猫] [上一段对话：聊了猫] 你好"),
            "你好"
        );
        assert_eq!(without_expression_tags("【开心】你好"), "你好");
        assert_eq!(without_expression_tags("[害羞] 你好"), "你好");
        assert_eq!(without_partial_tag("你好【开"), "你好");
        assert_eq!(
            sentence_expression("【生气】别这样"),
            (Some("angry"), "别这样".to_string())
        );
        assert_eq!(
            sentence_expression("平静地说"),
            (None, "平静地说".to_string())
        );
        assert!(is_character_id("tuling"));
        assert!(is_character_id(&format!("char-{}", new_uuid())));
        assert!(!is_character_id("char-xyz"));
        assert!(!is_character_id("../evil"));
        // `chat.session.append` 的时间回执。
        let msg = message_from_input(&ChatAppendInput {
            role: ChatRole::User,
            text: " 你好 ".into(),
            at: Some(1_700_000_000_000),
            action: None,
        });
        assert_eq!(msg.text, "你好");
        assert_eq!(message_iso(&msg), "2023-11-14T22:13:20.000Z");
    }
}

