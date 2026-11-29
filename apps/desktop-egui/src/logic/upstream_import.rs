//! 从原版 TooDesktop 的数据目录导入对话模型与在线语音密钥（安全敏感）。
//!
//! 规范来源：`docs/upstream-config-import-design.md`（威胁模型、失败关闭、
//! 同意门控、DPAPI 边界）与上游只读实现：
//!
//! - 原版数据目录：`apps/desktop/main/index.ts:106-110`（`TOO_DATA_DIR` →
//!   打包态 `<exeDir>/data` → 开发态 `<repo>/.data/app`）；
//! - 模型配置：`packages/ai/model-router.ts:23-58` 与 `packages/contracts/models.ts:6-13`
//!   （`{version:1, profiles:[{id,revision,name,protocol,location,baseUrl,model,vision,
//!   tools,contextWindow,maxTokens,secret?}]}`，`secret` 是
//!   `safeStorage.encryptString(apiKey).toString('base64')`）；
//! - 在线语音密钥：`packages/core/tuling-chat.ts` 读 `data/tuling/voice-keys.json`
//!   的 `asr` / `tts`，同一套 safeStorage 密文；
//! - safeStorage：Windows 后端是当前用户作用域的 DPAPI（无 app entropy）。
//!
//! # 安全约束（实现即约束）
//!
//! - **默认不读**：只有调用方显式传入 `consent = true`（设置面板的确认勾选）才会
//!   打开原版文件；「探测目录」只做 `metadata`，不读内容。
//! - 明文只存在于本模块的调用栈：`base64` 解码缓冲、DPAPI 输出、UTF-8 字符串都放进
//!   `zeroize::Zeroizing`，离开作用域清零；不实现 `Debug`/`Display`，不写日志、
//!   不进命令行/环境变量、不落盘明文。
//! - 解密失败**整批失败**（fail-closed），不跳过失败条目写一半；错误信息不含密文、
//!   密钥、baseUrl 或原版路径。
//! - 导入成功后用本应用自己的 DPAPI entropy 重新加密，只把密文写进 Store
//!   （`too-desktop.sqlite` 的 `meta` 键 `upstream-import:v1`）；可用「清除」删除。
//! - 读取有大小上限与符号链接/reparse point 检查，并做前后元数据比对（原版目录
//!   正在被写入时整次失败）。

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::{Zeroize, Zeroizing};

use super::models::data_dir;
use super::store::Store;

// ---------------------------------------------------------------------------
// 常量与错误
// ---------------------------------------------------------------------------

/// Store `meta` 中保存导入配置的键（只含本应用 DPAPI 重新加密的密文）。
pub const META_KEY: &str = "upstream-import:v1";
/// 本应用重新加密的格式标识；升级格式时必须换版本并保留迁移逻辑。
pub const FORMAT: &str = "toodesktop-egui/dpapi-app-entropy/v1";
/// 本应用 re-protect 使用的固定上下文（编译进二进制，不放用户目录）。
const APP_ENTROPY: &[u8] = b"TooDesktop/egui/upstream-import/dpapi/v1";
/// `models.json` 大小上限（design §6.1）。
pub const MODELS_MAX_BYTES: u64 = 1024 * 1024;
/// `voice-keys.json` 大小上限。
pub const VOICE_MAX_BYTES: u64 = 64 * 1024;
/// 最多导入的 profile 数（上游 `ModelRouter` 上限）。
pub const MAX_PROFILES: usize = 40;
/// 上游 `MAX_MODEL_CONTEXT`（`contracts/model-budget.ts`）。
pub const MAX_CONTEXT: u32 = 1_048_576;
/// 上游 `MAX_MODEL_OUTPUT`。
pub const MAX_OUTPUT: u32 = 131_072;
/// 单条密钥明文上限（模型 Key）。
const MODEL_KEY_MAX_CHARS: usize = 2_000;
/// 单条密钥明文上限（在线语音）。
const VOICE_KEY_MAX_CHARS: usize = 4_000;
/// 单条 safeStorage 密文（base64 文本）上限。
const SECRET_TEXT_MAX_BYTES: usize = 24 * 1024;
/// 探测原版目录时允许的环境变量（显式路径，不含任何密钥）。
pub const SOURCE_ENV: &str = "TOO_UPSTREAM_DATA_DIR";

/// 导入错误码（日志/UI 只暴露这些稳定值，不包含路径或密文）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportCode {
    /// 未勾选同意（未读取任何文件）。
    NotConsented,
    /// 没有找到原版数据目录。
    NotFound,
    /// 文件不可读/不是普通文件。
    Unreadable,
    /// 读取前后元数据变化（原版正在写）。
    Changed,
    /// 超过大小上限。
    TooLarge,
    /// JSON 结构或字段不合法。
    Malformed,
    /// `models.json` 版本不是 1。
    UnsupportedVersion,
    /// DPAPI 无法解密（跨用户/跨机器/格式不符）。
    Undecryptable,
    /// 本应用 DPAPI 重新加密失败。
    ProtectFailed,
    /// Store 写入失败。
    StoreFailed,
    /// 用户在导入提交前取消。
    Cancelled,
}

impl ImportCode {
    /// 稳定机器码（诊断/报告用，不含内容）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotConsented => "not_consented",
            Self::NotFound => "not_found",
            Self::Unreadable => "unreadable",
            Self::Changed => "changed",
            Self::TooLarge => "too_large",
            Self::Malformed => "malformed",
            Self::UnsupportedVersion => "unsupported_version",
            Self::Undecryptable => "undecryptable",
            Self::ProtectFailed => "protect_failed",
            Self::StoreFailed => "store_failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// 导入错误：固定中文文案，绝不拼接用户文件内容/密文/密钥。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportError {
    /// 稳定错误码。
    pub code: ImportCode,
    /// 面向用户的中文说明。
    pub message: String,
}

impl ImportError {
    fn new(code: ImportCode, message: &str) -> Self {
        Self {
            code,
            message: message.to_string(),
        }
    }

    fn not_consented() -> Self {
        Self::new(
            ImportCode::NotConsented,
            "需要先阅读风险说明并勾选同意，才会读取原版配置。",
        )
    }

    fn not_found() -> Self {
        Self::new(ImportCode::NotFound, "未找到原版配置。")
    }

    fn unreadable() -> Self {
        Self::new(
            ImportCode::Unreadable,
            "原版配置文件无法读取，未导入任何内容。",
        )
    }

    fn changed() -> Self {
        Self::new(
            ImportCode::Changed,
            "原版目录正在被修改，请关闭原版后重试（未导入任何内容）。",
        )
    }

    fn too_large() -> Self {
        Self::new(
            ImportCode::TooLarge,
            "原版配置文件超过大小限制，未导入任何内容。",
        )
    }

    fn malformed() -> Self {
        Self::new(
            ImportCode::Malformed,
            "原版配置文件格式不正确，未导入任何内容。",
        )
    }

    fn unsupported_version() -> Self {
        Self::new(
            ImportCode::UnsupportedVersion,
            "原版配置版本不受支持，未导入任何内容。",
        )
    }

    fn undecryptable() -> Self {
        Self::new(
            ImportCode::Undecryptable,
            "此电脑/此用户无法解密原版保存的密钥，请重新填写。",
        )
    }

    fn protect_failed() -> Self {
        Self::new(
            ImportCode::ProtectFailed,
            "系统密钥保护不可用，未导入任何内容。",
        )
    }

    fn store_failed() -> Self {
        Self::new(
            ImportCode::StoreFailed,
            "无法写入本机设置，未导入任何内容。",
        )
    }

    fn cancelled() -> Self {
        Self::new(ImportCode::Cancelled, "已取消导入，未写入任何内容。")
    }
}

// ---------------------------------------------------------------------------
// 模型配置（上游 contracts/models.ts 的保存形态；不含 secret 明文）
// ---------------------------------------------------------------------------

/// 上游 `protocol`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Protocol {
    /// `ollama`
    #[serde(rename = "ollama")]
    Ollama,
    /// `openai-compatible`
    #[serde(rename = "openai-compatible")]
    OpenAiCompatible,
}

impl Protocol {
    /// 写进 Store 的稳定字符串。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ollama => "ollama",
            Self::OpenAiCompatible => "openai-compatible",
        }
    }

    /// 从 Store/上游 JSON 解析。
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "ollama" => Some(Self::Ollama),
            "openai-compatible" => Some(Self::OpenAiCompatible),
            _ => None,
        }
    }
}

/// 上游 `location`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Location {
    /// `local`：只允许环回地址。
    #[serde(rename = "local")]
    Local,
    /// `remote`：必须 HTTPS。
    #[serde(rename = "remote")]
    Remote,
}

impl Location {
    /// 写进 Store 的稳定字符串。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Remote => "remote",
        }
    }

    /// 从 Store/上游 JSON 解析。
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "local" => Some(Self::Local),
            "remote" => Some(Self::Remote),
            _ => None,
        }
    }
}

/// 一条导入的模型配置（字段与上游 `ModelChoice`/`ModelProfile` 对齐，不含密钥）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelProfile {
    /// 上游 profile UUID。
    pub id: String,
    /// revision（正数）。
    pub revision: u32,
    /// 展示名。
    pub name: String,
    /// 协议。
    pub protocol: Protocol,
    /// 本地/远程。
    pub location: Location,
    /// 接口根地址（不含查询、密钥）。
    pub base_url: String,
    /// provider 的模型 id。
    pub model: String,
    /// 是否支持图片。
    pub vision: bool,
    /// 是否支持工具调用。
    pub tools: bool,
    /// 上下文窗口。
    pub context_window: u32,
    /// 最大输出。
    pub max_tokens: u32,
}

impl ModelProfile {
    /// UI 显示用的服务名（只取 host，不含完整地址/路径/密钥）。
    pub fn service_label(&self) -> String {
        service_host(&self.base_url)
    }
}

/// 上游 `modelChoiceSchema` 的精确字段（宿主 `run.model` 用；不含密钥）。
pub fn model_choice_json(profile: &ModelProfile) -> Value {
    serde_json::json!({
        "id": profile.id,
        "revision": profile.revision,
        "name": profile.name,
        "model": profile.model,
        "location": match profile.location { Location::Local => "local", Location::Remote => "remote" },
        "vision": profile.vision,
        "tools": profile.tools,
        "contextWindow": profile.context_window,
        "maxTokens": profile.max_tokens,
    })
}

/// 从 baseUrl 取 host（仅展示；不返回路径）。
fn service_host(base_url: &str) -> String {
    let Some((_, rest)) = base_url.split_once("://") else {
        return "在线服务".to_string();
    };
    let authority = rest.split('/').next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or(authority);
    if let Some(inner) = host.strip_prefix('[') {
        if let Some(end) = inner.find(']') {
            return inner[..end].to_string();
        }
    }
    host.split(':').next().unwrap_or(host).to_string()
}

// ---------------------------------------------------------------------------
// 明文容器（只在导入线程内使用）
// ---------------------------------------------------------------------------

/// 同一批次导入的所有明文密钥；`Zeroize` 在离开作用域时清零。
#[derive(Default)]
pub struct ImportedKeys {
    /// 与 [`ImportedConfig::models`] 按索引对应；没有 `secret` 的条目为 `None`。
    pub model: Vec<Option<Zeroizing<String>>>,
    /// 在线语音识别密钥。
    pub asr: Option<Zeroizing<String>>,
    /// 在线语音合成密钥。
    pub tts: Option<Zeroizing<String>>,
}

impl Zeroize for ImportedKeys {
    fn zeroize(&mut self) {
        for key in &mut self.model {
            key.zeroize();
        }
        self.asr.zeroize();
        self.tts.zeroize();
    }
}

/// 一次导入的产物：配置元数据 + 仅内存中的明文密钥。
pub struct ImportedConfig {
    /// 模型配置（不含 secret）。
    pub models: Vec<ModelProfile>,
    /// 明文密钥（离开作用域清零）。
    pub keys: Zeroizing<ImportedKeys>,
}

impl ImportedConfig {
    /// 模型密钥条数（不含语音）。
    pub fn model_key_count(&self) -> usize {
        self.keys.model.iter().filter(|key| key.is_some()).count()
    }

    /// 语音密钥条数。
    pub fn voice_key_count(&self) -> usize {
        usize::from(self.keys.asr.is_some()) + usize::from(self.keys.tts.is_some())
    }
}

// ---------------------------------------------------------------------------
// 解析（纯内存；单测直接喂 JSON）
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct ModelsFile {
    version: u32,
    #[serde(default)]
    profiles: Vec<RawProfile>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawProfile {
    id: String,
    revision: i64,
    name: String,
    protocol: String,
    location: String,
    base_url: String,
    model: String,
    vision: bool,
    tools: bool,
    #[serde(default = "default_context_window")]
    context_window: u32,
    #[serde(default = "default_max_tokens")]
    max_tokens: u32,
    #[serde(default)]
    secret: Option<String>,
    #[serde(flatten)]
    unknown: BTreeMap<String, Value>,
}

fn default_context_window() -> u32 {
    131_072
}

fn default_max_tokens() -> u32 {
    16_384
}

/// 解析 `models.json`（严格校验，返回 profile 与原始 secret 文本）。
fn parse_models(raw: &str) -> Result<(Vec<ModelProfile>, Vec<Option<String>>), ImportError> {
    let file: ModelsFile = serde_json::from_str(raw).map_err(|_| ImportError::malformed())?;
    if file.version != 1 {
        return Err(ImportError::unsupported_version());
    }
    if file.profiles.len() > MAX_PROFILES {
        return Err(ImportError::malformed());
    }
    let mut profiles = Vec::with_capacity(file.profiles.len());
    let mut secrets = Vec::with_capacity(file.profiles.len());
    for raw in file.profiles {
        let id = raw.id.trim().to_string();
        if id.is_empty()
            || id.len() > 80
            || uuid::Uuid::parse_str(&id).is_err()
            || raw.revision <= 0
            || raw.revision > i64::from(u32::MAX)
        {
            return Err(ImportError::malformed());
        }
        let name = raw.name.trim().to_string();
        if name.is_empty() || name.chars().count() > 60 {
            return Err(ImportError::malformed());
        }
        let protocol = Protocol::parse(&raw.protocol).ok_or_else(ImportError::malformed)?;
        let location = Location::parse(&raw.location).ok_or_else(ImportError::malformed)?;
        let base_url = raw.base_url.trim().to_string();
        validate_base_url(location, &base_url)?;
        let model = raw.model.trim().to_string();
        if model.is_empty() || model.chars().count() > 160 {
            return Err(ImportError::malformed());
        }
        if !(8_192..=MAX_CONTEXT).contains(&raw.context_window)
            || !(256..=MAX_OUTPUT).contains(&raw.max_tokens)
            || raw.max_tokens.saturating_add(4_096) > raw.context_window
        {
            return Err(ImportError::malformed());
        }
        if !raw.unknown.is_empty() {
            // 未知字段忽略但计数（不记录值）；与设计 §6.1 一致。
            let _unknown_fields = raw.unknown.len();
        }
        let secret = match raw.secret {
            Some(secret) => {
                if secret.is_empty()
                    || secret.len() > SECRET_TEXT_MAX_BYTES
                    || !is_base64_text(&secret)
                {
                    return Err(ImportError::malformed());
                }
                Some(secret)
            }
            None => None,
        };
        profiles.push(ModelProfile {
            id,
            revision: raw.revision as u32,
            name,
            protocol,
            location,
            base_url,
            model,
            vision: raw.vision,
            tools: raw.tools,
            context_window: raw.context_window,
            max_tokens: raw.max_tokens,
        });
        secrets.push(secret);
    }
    Ok((profiles, secrets))
}

/// 解析 `voice-keys.json`，返回 `(asr, tts)` 的原始密文文本。
fn parse_voice(raw: &str) -> Result<(Option<String>, Option<String>), ImportError> {
    let value: Value = serde_json::from_str(raw).map_err(|_| ImportError::malformed())?;
    let object = value.as_object().ok_or_else(ImportError::malformed)?;
    let mut asr = None;
    let mut tts = None;
    for (key, value) in object {
        if key != "asr" && key != "tts" {
            continue;
        }
        let text = value.as_str().ok_or_else(ImportError::malformed)?;
        if text.is_empty() || text.len() > SECRET_TEXT_MAX_BYTES || !is_base64_text(text) {
            return Err(ImportError::malformed());
        }
        if key == "asr" {
            asr = Some(text.to_string());
        } else {
            tts = Some(text.to_string());
        }
    }
    Ok((asr, tts))
}

fn is_base64_text(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
}

/// 校验上游 baseUrl（`packages/ai/model-endpoint.ts` 同语义）：
/// 不含账号/查询/片段；远程必须 HTTPS；本机只允许环回地址。
fn validate_base_url(location: Location, base_url: &str) -> Result<(), ImportError> {
    if base_url.is_empty() || base_url.chars().count() > 500 {
        return Err(ImportError::malformed());
    }
    if base_url
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(ImportError::malformed());
    }
    let Some((scheme, rest)) = base_url.split_once("://") else {
        return Err(ImportError::malformed());
    };
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(ImportError::malformed());
    }
    if rest.is_empty() || rest.starts_with('/') {
        return Err(ImportError::malformed());
    }
    if rest.contains('?') || rest.contains('#') || rest.contains('@') {
        return Err(ImportError::malformed());
    }
    let authority = rest.split('/').next().unwrap_or("");
    let host = if let Some(inner) = authority.strip_prefix('[') {
        let Some(end) = inner.find(']') else {
            return Err(ImportError::malformed());
        };
        inner[..end].to_string()
    } else if authority.matches(':').count() > 1 {
        return Err(ImportError::malformed());
    } else {
        authority.split(':').next().unwrap_or("").to_string()
    };
    if host.is_empty()
        || host.starts_with('.')
        || host
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || matches!(ch, '/' | '\\' | '?' | '#'))
    {
        return Err(ImportError::malformed());
    }
    let loopback = matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1");
    if location == Location::Local && !loopback {
        return Err(ImportError::malformed());
    }
    if !loopback && scheme != "https" {
        return Err(ImportError::malformed());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// DPAPI（Electron safeStorage 兼容 = 当前用户、无 entropy；仅一次、仅内存）
// ---------------------------------------------------------------------------

/// DPAPI 当前用户作用域：`Some(entropy)` 用于本应用自己的存储，`None` 用于原版
/// safeStorage 密文。输入/输出都不实现 Debug；调用方负责 `Zeroizing`。
#[cfg(windows)]
fn dpapi(protect: bool, input: &[u8], entropy: Option<&[u8]>) -> Result<Vec<u8>, ImportError> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    if input.is_empty() {
        return Err(ImportError::undecryptable());
    }
    let mut input_blob = CRYPT_INTEGER_BLOB {
        cbData: input.len() as u32,
        pbData: input.as_ptr() as *mut u8,
    };
    let mut entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: entropy.map_or(0, |bytes| bytes.len() as u32),
        pbData: entropy.map_or(std::ptr::null_mut(), |bytes| bytes.as_ptr() as *mut u8),
    };
    let entropy_ptr = if entropy.is_some() {
        &mut entropy_blob as *mut CRYPT_INTEGER_BLOB
    } else {
        std::ptr::null_mut()
    };
    let mut output_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let flags = CRYPTPROTECT_UI_FORBIDDEN;
    let ok = unsafe {
        if protect {
            CryptProtectData(
                &mut input_blob,
                std::ptr::null(),
                entropy_ptr,
                std::ptr::null(),
                std::ptr::null(),
                flags,
                &mut output_blob,
            )
        } else {
            CryptUnprotectData(
                &mut input_blob,
                std::ptr::null_mut(),
                entropy_ptr,
                std::ptr::null(),
                std::ptr::null(),
                flags,
                &mut output_blob,
            )
        }
    };
    if ok == 0 || output_blob.pbData.is_null() || output_blob.cbData == 0 {
        if !output_blob.pbData.is_null() {
            unsafe {
                LocalFree(output_blob.pbData as _);
            }
        }
        return Err(if protect {
            ImportError::protect_failed()
        } else {
            ImportError::undecryptable()
        });
    }
    let output = unsafe {
        std::slice::from_raw_parts(output_blob.pbData, output_blob.cbData as usize).to_vec()
    };
    unsafe {
        LocalFree(output_blob.pbData as _);
    }
    Ok(output)
}

#[cfg(not(windows))]
fn dpapi(_protect: bool, _input: &[u8], _entropy: Option<&[u8]>) -> Result<Vec<u8>, ImportError> {
    Err(ImportError::protect_failed())
}

/// 用原版 safeStorage 的语义（DPAPI 当前用户 + 无 entropy）解密密文。
fn unprotect_upstream(sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, ImportError> {
    dpapi(false, sealed, None).map(Zeroizing::new)
}

/// 用本应用固定 entropy 解密密文（Store 里的重新保护格式）。
fn unprotect_app(sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, ImportError> {
    dpapi(false, sealed, Some(APP_ENTROPY)).map(Zeroizing::new)
}

/// 用本应用固定 entropy 重新加密（只把返回的密文写入 Store）。
fn protect_app(plaintext: &[u8]) -> Result<Vec<u8>, ImportError> {
    dpapi(true, plaintext, Some(APP_ENTROPY))
}

/// 解密上游 base64 密文并校验明文形态；失败只回固定错误，不含密文。
fn decrypt_upstream_secret(text: &str, max_chars: usize) -> Result<Zeroizing<String>, ImportError> {
    let cipher = Zeroizing::new(
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .map_err(|_| ImportError::undecryptable())?,
    );
    if cipher.is_empty() || cipher.len() > SECRET_TEXT_MAX_BYTES {
        return Err(ImportError::undecryptable());
    }
    let plain = unprotect_upstream(&cipher)?;
    validated_secret(&plain, max_chars)
}

fn validated_secret(bytes: &[u8], max_chars: usize) -> Result<Zeroizing<String>, ImportError> {
    let text = std::str::from_utf8(bytes).map_err(|_| ImportError::undecryptable())?;
    let trimmed = text.trim();
    let count = trimmed.chars().count();
    if count == 0 || count > max_chars || trimmed.chars().any(char::is_control) {
        return Err(ImportError::undecryptable());
    }
    Ok(Zeroizing::new(trimmed.to_string()))
}

/// 把明文密钥重新加密成 Store 用的 `v1:` + base64 文本。
pub fn seal_for_store(plaintext: &str) -> Result<String, ImportError> {
    let sealed = protect_app(plaintext.as_bytes())?;
    Ok(format!(
        "v1:{}",
        base64::engine::general_purpose::STANDARD.encode(sealed)
    ))
}

/// 解密 Store 里的重新保护密文（每次模型请求时调用，用完即清零）。
pub fn open_sealed(sealed: &str) -> Result<Zeroizing<String>, ImportError> {
    let Some(text) = sealed.strip_prefix("v1:") else {
        return Err(ImportError::undecryptable());
    };
    let cipher = Zeroizing::new(
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .map_err(|_| ImportError::undecryptable())?,
    );
    if cipher.is_empty() || cipher.len() > SECRET_TEXT_MAX_BYTES {
        return Err(ImportError::undecryptable());
    }
    let plain = unprotect_app(&cipher)?;
    validated_secret(&plain, VOICE_KEY_MAX_CHARS)
}

// ---------------------------------------------------------------------------
// 目录探测与只读读取
// ---------------------------------------------------------------------------

fn is_reparse_point(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

/// 候选目录「看起来像原版 data」：只查文件存在性，不读内容。
fn looks_like_upstream(dir: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return false;
    };
    if !meta.is_dir() || meta.file_type().is_symlink() || is_reparse_point(&meta) {
        return false;
    }
    ["ai/models.json", "tuling/voice-keys.json"]
        .iter()
        .any(|rel| {
            let path = dir.join(rel);
            fs::symlink_metadata(&path)
                .map(|meta| {
                    meta.is_file() && !meta.file_type().is_symlink() && !is_reparse_point(&meta)
                })
                .unwrap_or(false)
        })
}

/// 按上游 data 目录规则 + `%APPDATA%` 候选探测原版数据目录（只读、不扫描无关目录）。
///
/// 顺序：显式 `TOO_UPSTREAM_DATA_DIR` → 新栈/原版便携包的 `<exeDir>/data` →
/// 开发态 `<repo>/.data/app` → `%APPDATA%\TooDesktop\data` → `%APPDATA%\TooDesktop`
/// → `%APPDATA%\too-desktop\data`。找不到返回 [`ImportCode::NotFound`]。
pub fn detect_upstream(
    exe: &Path,
    env_override: Option<&OsStr>,
    appdata: Option<&Path>,
    repo: Option<&Path>,
) -> Result<PathBuf, ImportError> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(raw) = env_override.filter(|value| !value.is_empty()) {
        candidates.push(PathBuf::from(raw));
    }
    if let Some(dir) = exe.parent() {
        candidates.push(dir.join("data"));
    }
    if let Some(root) = repo {
        candidates.push(root.join(".data").join("app"));
    }
    if let Some(appdata) = appdata {
        candidates.push(appdata.join("TooDesktop").join("data"));
        candidates.push(appdata.join("TooDesktop"));
        candidates.push(appdata.join("too-desktop").join("data"));
    }
    let mut seen = Vec::new();
    for candidate in candidates {
        if seen.iter().any(|item: &PathBuf| item == &candidate) {
            continue;
        }
        seen.push(candidate.clone());
        if looks_like_upstream(&candidate) {
            return candidate
                .canonicalize()
                .map_err(|_| ImportError::unreadable());
        }
    }
    Err(ImportError::not_found())
}

/// 当前进程下的原版目录探测（入口只在用户同意后调用）。
pub fn detect_upstream_data_dir() -> Result<PathBuf, ImportError> {
    let exe = super::current_exe();
    let repo = super::repo_root();
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    let env_override = std::env::var_os(SOURCE_ENV);
    detect_upstream(
        &exe,
        env_override.as_deref(),
        appdata.as_deref(),
        repo.as_deref(),
    )
}

fn read_limited(root: &Path, relative: &str, limit: u64) -> Result<Option<String>, ImportError> {
    let path = root.join(relative);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(ImportError::unreadable()),
    };
    if !meta.is_file() || meta.file_type().is_symlink() || is_reparse_point(&meta) {
        return Err(ImportError::unreadable());
    }
    if meta.len() > limit {
        return Err(ImportError::too_large());
    }
    let canonical = path.canonicalize().map_err(|_| ImportError::unreadable())?;
    let root_canonical = root.canonicalize().map_err(|_| ImportError::unreadable())?;
    if !canonical.starts_with(&root_canonical) {
        return Err(ImportError::unreadable());
    }
    let mut file = File::open(&canonical).map_err(|_| ImportError::unreadable())?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.by_ref()
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ImportError::unreadable())?;
    if bytes.len() as u64 > limit {
        return Err(ImportError::too_large());
    }
    let after = fs::metadata(&canonical).map_err(|_| ImportError::unreadable())?;
    if after.len() != meta.len() || after.modified().ok() != meta.modified().ok() {
        return Err(ImportError::changed());
    }
    let text = String::from_utf8(bytes).map_err(|_| ImportError::malformed())?;
    Ok(Some(text.trim_start_matches('\u{feff}').to_string()))
}

/// 读取并解密原版配置；`consent == false` 时**不触碰文件系统**（只返回错误）。
///
/// 任何一条密文解不开 → 整批失败，不返回部分配置。
pub fn load_import(consent: bool, source: &Path) -> Result<ImportedConfig, ImportError> {
    if !consent {
        return Err(ImportError::not_consented());
    }
    let models_raw = read_limited(source, "ai/models.json", MODELS_MAX_BYTES)?;
    let voice_raw = read_limited(source, "tuling/voice-keys.json", VOICE_MAX_BYTES)?;
    if models_raw.is_none() && voice_raw.is_none() {
        return Err(ImportError::not_found());
    }
    let (models, secrets) = match models_raw {
        Some(raw) => parse_models(&raw)?,
        None => (Vec::new(), Vec::new()),
    };
    let mut keys = ImportedKeys {
        model: Vec::with_capacity(secrets.len()),
        asr: None,
        tts: None,
    };
    for secret in secrets {
        keys.model.push(match secret {
            Some(text) => Some(decrypt_upstream_secret(&text, MODEL_KEY_MAX_CHARS)?),
            None => None,
        });
    }
    if let Some(raw) = voice_raw {
        let (asr, tts) = parse_voice(&raw)?;
        keys.asr = asr
            .map(|text| decrypt_upstream_secret(&text, VOICE_KEY_MAX_CHARS))
            .transpose()?;
        keys.tts = tts
            .map(|text| decrypt_upstream_secret(&text, VOICE_KEY_MAX_CHARS))
            .transpose()?;
    }
    Ok(ImportedConfig {
        models,
        keys: Zeroizing::new(keys),
    })
}

// ---------------------------------------------------------------------------
// Store 持久化（只写 DPAPI 重新加密后的密文）
// ---------------------------------------------------------------------------

/// Store 中一条模型配置 + 本应用 DPAPI 密文（不含明文）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredModel {
    /// UUID。
    pub id: String,
    /// revision。
    pub revision: u32,
    /// 展示名。
    pub name: String,
    /// `ollama` / `openai-compatible`。
    pub protocol: String,
    /// `local` / `remote`。
    pub location: String,
    /// 接口根地址。
    pub base_url: String,
    /// 模型 id。
    pub model: String,
    /// 视觉。
    pub vision: bool,
    /// 工具。
    pub tools: bool,
    /// 上下文。
    pub context_window: u32,
    /// 最大输出。
    pub max_tokens: u32,
    /// `v1:` + base64(DPAPI(app entropy)(key))；没有密钥为 `None`。
    pub sealed_key: Option<String>,
}

impl StoredModel {
    /// 转回内存 profile（字段已在上游导入时校验；这里再校验一次以防 Store 被改坏）。
    pub fn profile(&self) -> Option<ModelProfile> {
        let protocol = Protocol::parse(&self.protocol)?;
        let location = Location::parse(&self.location)?;
        validate_base_url(location, &self.base_url).ok()?;
        if self.id.is_empty()
            || self.id.len() > 80
            || uuid::Uuid::parse_str(&self.id).is_err()
            || self.revision == 0
            || self.name.trim().is_empty()
            || self.name.chars().count() > 60
            || self.model.trim().is_empty()
            || self.model.chars().count() > 160
            || !(8_192..=MAX_CONTEXT).contains(&self.context_window)
            || !(256..=MAX_OUTPUT).contains(&self.max_tokens)
            || self.max_tokens.saturating_add(4_096) > self.context_window
        {
            return None;
        }
        Some(ModelProfile {
            id: self.id.clone(),
            revision: self.revision,
            name: self.name.clone(),
            protocol,
            location,
            base_url: self.base_url.clone(),
            model: self.model.clone(),
            vision: self.vision,
            tools: self.tools,
            context_window: self.context_window,
            max_tokens: self.max_tokens,
        })
    }

    /// UI 服务名。
    pub fn service_label(&self) -> String {
        service_host(&self.base_url)
    }
}

/// Store 中的完整导入记录（只有密文）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedImport {
    /// 格式版本（当前 1）。
    pub version: u32,
    /// [`FORMAT`]。
    pub format: String,
    /// 导入时间（Unix 秒，审计用）。
    pub imported_at: u64,
    /// 本地时间展示串（`YYYY-MM-DD HH:MM`）。
    pub imported_local: String,
    /// 来源标识（路径 + 文件大小/mtime 的 SHA-256 前 16 hex；不可逆）。
    pub source_id: String,
    /// 模型配置。
    pub models: Vec<StoredModel>,
    /// 语音识别密文。
    pub voice_asr: Option<String>,
    /// 语音合成密文。
    pub voice_tts: Option<String>,
}

impl PersistedImport {
    /// 是否为本实现可读的格式。
    pub fn is_supported(&self) -> bool {
        self.version == 1 && self.format == FORMAT
    }

    /// 解析 Store JSON；损坏/版本不符返回 `None`（UI 会当作未导入）。
    pub fn parse(raw: &str) -> Option<Self> {
        let parsed: Self = serde_json::from_str(raw).ok()?;
        parsed.is_supported().then_some(parsed)
    }

    /// 成功导入的模型条数。
    pub fn model_count(&self) -> usize {
        self.models.len()
    }

    /// 成功导入的密钥条数（模型 + 语音）。
    pub fn key_count(&self) -> usize {
        self.models
            .iter()
            .filter(|m| m.sealed_key.is_some())
            .count()
            + usize::from(self.voice_asr.is_some())
            + usize::from(self.voice_tts.is_some())
    }
}

/// 从 Store 读导入记录（缺失/损坏 → `None`）。
pub fn load_persisted(store: &Store) -> Option<PersistedImport> {
    let raw = store.meta_get(META_KEY).ok().flatten()?;
    PersistedImport::parse(&raw)
}

/// 计算来源标识：规范路径 + 两个文件的大小/mtime 的 SHA-256 前 16 hex。
fn source_identity(source: &Path) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(source.to_string_lossy().as_bytes());
    for rel in ["ai/models.json", "tuling/voice-keys.json"] {
        let path = source.join(rel);
        if let Ok(meta) = fs::metadata(&path) {
            hasher.update(rel.as_bytes());
            hasher.update(meta.len().to_le_bytes());
            if let Ok(modified) = meta.modified() {
                if let Ok(since) = modified.duration_since(UNIX_EPOCH) {
                    hasher.update(since.as_secs().to_le_bytes());
                    hasher.update(since.subsec_nanos().to_le_bytes());
                }
            }
        }
    }
    let digest = hasher.finalize();
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// 当前本地时间 `YYYY-MM-DD HH:MM`（Windows `GetLocalTime`；失败回退 Unix 秒）。
fn local_now_text() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        let mut time: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe {
            GetLocalTime(&mut time);
        }
        if time.wYear >= 2000 {
            return format!(
                "{:04}-{:02}-{:02} {:02}:{:02}",
                time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute
            );
        }
    }
    format!("{}", now_unix())
}

/// 把一次导入的明文密钥用本应用 DPAPI 重新加密后写入 Store。
///
/// `cancel` 在真正写 Store 前检查：取消 → 不写任何东西（`Cancelled`）。
pub fn persist_import(
    data_dir: &Path,
    config: &ImportedConfig,
    source: &Path,
    cancel: &AtomicBool,
) -> Result<PersistedImport, ImportError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(ImportError::cancelled());
    }
    let mut models = Vec::with_capacity(config.models.len());
    for (index, profile) in config.models.iter().enumerate() {
        let sealed_key = config
            .keys
            .model
            .get(index)
            .and_then(|key| key.as_ref())
            .map(|key| seal_for_store(key.as_str()))
            .transpose()?;
        models.push(StoredModel {
            id: profile.id.clone(),
            revision: profile.revision,
            name: profile.name.clone(),
            protocol: profile.protocol.as_str().to_string(),
            location: profile.location.as_str().to_string(),
            base_url: profile.base_url.clone(),
            model: profile.model.clone(),
            vision: profile.vision,
            tools: profile.tools,
            context_window: profile.context_window,
            max_tokens: profile.max_tokens,
            sealed_key,
        });
    }
    let voice_asr = config
        .keys
        .asr
        .as_ref()
        .map(|key| seal_for_store(key.as_str()))
        .transpose()?;
    let voice_tts = config
        .keys
        .tts
        .as_ref()
        .map(|key| seal_for_store(key.as_str()))
        .transpose()?;
    let persisted = PersistedImport {
        version: 1,
        format: FORMAT.to_string(),
        imported_at: now_unix(),
        imported_local: local_now_text(),
        source_id: source_identity(source),
        models,
        voice_asr,
        voice_tts,
    };
    if cancel.load(Ordering::Relaxed) {
        return Err(ImportError::cancelled());
    }
    let store = Store::open(data_dir).map_err(|_| ImportError::store_failed())?;
    let json = serde_json::to_string(&persisted).map_err(|_| ImportError::store_failed())?;
    store
        .meta_set(META_KEY, &json)
        .map_err(|_| ImportError::store_failed())?;
    Ok(persisted)
}

/// 清除 Store 中的导入记录（不影响其它 meta 键）。
pub fn clear_persisted(store: &Store) -> Result<(), ImportError> {
    store
        .meta_remove(META_KEY)
        .map_err(|_| ImportError::store_failed())
}

// ---------------------------------------------------------------------------
// 导入结果（UI 只拿计数与服务名，不拿密钥/密文）
// ---------------------------------------------------------------------------

/// 导入成功后的展示信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    /// 模型条数。
    pub models: usize,
    /// 密钥条数（模型 + 语音）。
    pub keys: usize,
    /// 模型 profile 名与服务名（不含地址路径/key）。
    pub names: Vec<String>,
    /// 本地时间字符串。
    pub imported_local: String,
    /// 跳过的条目（当前无覆盖策略：0）。
    pub skipped: usize,
}

impl ImportReport {
    /// 从持久化记录生成（UI/启动态共用）。
    pub fn from_persisted(persisted: &PersistedImport) -> Self {
        let mut names = Vec::new();
        for model in &persisted.models {
            let service = model.service_label();
            if service.is_empty() {
                names.push(model.name.clone());
            } else {
                names.push(format!("{}（{}）", model.name, service));
            }
        }
        Self {
            models: persisted.model_count(),
            keys: persisted.key_count(),
            names,
            imported_local: persisted.imported_local.clone(),
            skipped: 0,
        }
    }
}

// ---------------------------------------------------------------------------
// 设置面板状态机（默认不读；同意后才起后台线程）
// ---------------------------------------------------------------------------

/// 导入面板状态。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ImportState {
    /// 未开始/已取消；不读任何文件。
    #[default]
    Idle,
    /// 后台读取/解密/重新加密中。
    Busy,
    /// 成功。
    Done(ImportReport),
    /// 失败（固定文案）。
    Failed(String),
}

/// 全局导入面板状态（只在设置屏交互后创建；`--skia-screen` 永远不创建）。
pub struct ImportUi {
    /// 面板是否展开。
    pub open: bool,
    /// 「我已了解并同意」勾选；默认 false。
    pub agreed: bool,
    /// 当前状态。
    pub state: ImportState,
    /// 已导入摘要（来自 Store/内存中的 bridge）。
    pub summary: Option<ImportReport>,
    /// 已导入后再次点「重新导入」时展开的风险说明（默认 false，不重复打扰）。
    pub show_consent: bool,
    cancel: Arc<AtomicBool>,
    receiver: Option<mpsc::Receiver<Result<ImportReport, ImportError>>>,
    /// 测试/高级用法：显式来源目录（跳过自动探测）。
    source: Option<PathBuf>,
}

fn import_ui_slot() -> &'static Mutex<Option<ImportUi>> {
    static SLOT: OnceLock<Mutex<Option<ImportUi>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// 取全局导入面板（首次调用才读取 Store 摘要；不读原版文件、不调用 DPAPI）。
pub fn shared_ui() -> std::sync::MutexGuard<'static, Option<ImportUi>> {
    let mut slot = import_ui_slot()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if slot.is_none() {
        let summary = super::model_bridge::shared().summary();
        *slot = Some(ImportUi {
            open: false,
            agreed: false,
            state: ImportState::Idle,
            summary,
            show_consent: false,
            cancel: Arc::new(AtomicBool::new(false)),
            receiver: None,
            source: None,
        });
    }
    slot
}

/// 导入面板是否已经创建过（绘制路径用：未创建就绝不初始化 Store/DPAPI）。
pub fn has_ui() -> bool {
    import_ui_slot()
        .lock()
        .map(|slot| slot.is_some())
        .unwrap_or(false)
}

impl ImportUi {
    /// 展开/收起面板；收起时取消正在进行的导入（提交前生效）。
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if !self.open {
            self.agreed = false;
            if matches!(self.state, ImportState::Busy) {
                self.cancel();
            }
        }
    }

    /// 勾选/取消同意。
    pub fn set_agreed(&mut self, agreed: bool) {
        self.agreed = agreed;
    }

    /// 从「已导入」状态重新打开风险说明（必须重新勾选才读）。
    pub fn show_consent(&mut self) {
        self.show_consent = true;
        self.agreed = false;
        self.state = ImportState::Idle;
    }

    /// 关闭风险说明，回到「已导入」摘要。
    pub fn hide_consent(&mut self) {
        self.show_consent = false;
        self.agreed = false;
    }

    /// 用户点击「同意并导入」：未勾选时直接返回错误，不起线程、不读文件。
    pub fn begin(&mut self) -> Result<(), ImportError> {
        if matches!(self.state, ImportState::Busy) {
            return Err(ImportError::new(
                ImportCode::StoreFailed,
                "正在导入，请稍候。",
            ));
        }
        if !self.agreed {
            return Err(ImportError::not_consented());
        }
        let (sender, receiver) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Arc::clone(&cancel);
        self.state = ImportState::Busy;
        let source = self.source.clone();
        let bridge = super::model_bridge::shared();
        let data_root = data_dir();
        let spawned = std::thread::Builder::new()
            .name("upstream-import".to_string())
            .spawn(move || {
                let result = Self::run_import(&data_root, source.as_deref(), &cancel, bridge);
                let _ = sender.send(result);
            });
        if spawned.is_err() {
            self.state = ImportState::Failed("导入线程启动失败，未读取任何文件。".to_string());
            return Err(ImportError::new(
                ImportCode::StoreFailed,
                "导入线程启动失败，未读取任何文件。",
            ));
        }
        self.receiver = Some(receiver);
        Ok(())
    }

    fn run_import(
        data_root: &Path,
        source: Option<&Path>,
        cancel: &AtomicBool,
        bridge: &Arc<super::model_bridge::ConfiguredModel>,
    ) -> Result<ImportReport, ImportError> {
        if cancel.load(Ordering::Relaxed) {
            return Err(ImportError::cancelled());
        }
        let source = match source {
            Some(path) => path.to_path_buf(),
            None => detect_upstream_data_dir()?,
        };
        let config = load_import(true, &source)?;
        if cancel.load(Ordering::Relaxed) {
            return Err(ImportError::cancelled());
        }
        let persisted = persist_import(data_root, &config, &source, cancel)?;
        // config（含明文）在这里离开作用域清零。
        drop(config);
        bridge.install(persisted.clone());
        Ok(ImportReport::from_persisted(&persisted))
    }

    /// 轮询后台导入结果；返回是否有状态变化（调用方据此重绘）。
    pub fn poll(&mut self) -> bool {
        let Some(receiver) = self.receiver.as_ref() else {
            return false;
        };
        match receiver.try_recv() {
            Ok(Ok(report)) => {
                self.receiver = None;
                self.summary = Some(report.clone());
                self.state = ImportState::Done(report);
                self.agreed = false;
                self.show_consent = false;
                true
            }
            Ok(Err(error)) => {
                self.receiver = None;
                self.state = ImportState::Failed(error.message);
                self.agreed = false;
                self.show_consent = true;
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                self.receiver = None;
                self.state = ImportState::Failed("导入线程意外结束，未导入任何内容。".to_string());
                self.agreed = false;
                self.show_consent = true;
                true
            }
        }
    }

    /// 取消：置取消标志（提交前检查）；面板立即回到空闲态，已写入的结果不再展示。
    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.agreed = false;
        self.receiver = None;
        self.state = ImportState::Idle;
    }

    /// 清除已导入配置（删除 Store meta 键 + 内存 bridge；不碰原版目录）。
    pub fn clear(&mut self) -> Result<(), ImportError> {
        let store = Store::open(data_dir()).map_err(|_| ImportError::store_failed())?;
        clear_persisted(&store)?;
        super::model_bridge::shared().clear();
        self.summary = None;
        self.state = ImportState::Idle;
        self.agreed = false;
        Ok(())
    }

    /// 测试：显式来源目录。
    #[cfg(test)]
    pub fn set_source_for_test(&mut self, source: Option<PathBuf>) {
        self.source = source;
    }

    /// 测试/面板像素用例：构造指定状态的 UI（未读取任何文件）。
    #[cfg(test)]
    pub fn fixture(summary: Option<ImportReport>, state: ImportState) -> Self {
        Self {
            open: true,
            agreed: false,
            state,
            summary,
            show_consent: false,
            cancel: Arc::new(AtomicBool::new(false)),
            receiver: None,
            source: None,
        }
    }
}

// ---------------------------------------------------------------------------
// 单测（默认不 spawn、不联网、不读真实密钥）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "too-upstream-{tag}-{}-{}",
            std::process::id(),
            now_unix()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, rel: &str, text: &str) {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn profile_json(id: &str) -> Value {
        serde_json::json!({
            "id": id,
            "revision": 2,
            "name": "测试服务",
            "protocol": "openai-compatible",
            "location": "remote",
            "baseUrl": "https://api.example.com/v1",
            "model": "example-model",
            "vision": true,
            "tools": true,
            "contextWindow": 131072,
            "maxTokens": 16384
        })
    }

    fn models_json(profiles: Vec<Value>) -> String {
        serde_json::json!({"version": 1, "profiles": profiles}).to_string()
    }

    fn encrypt_upstream(plaintext: &str) -> String {
        let sealed = dpapi(true, plaintext.as_bytes(), None).expect("DPAPI 加密");
        base64::engine::general_purpose::STANDARD.encode(sealed)
    }

    #[test]
    fn dpapi_roundtrip_with_synthetic_key() {
        let secret = "sk-test-synthetic-0123456789";
        let sealed = encrypt_upstream(secret);
        let opened = decrypt_upstream_secret(&sealed, MODEL_KEY_MAX_CHARS).unwrap();
        assert_eq!(opened.as_str(), secret);
        // 本应用重新保护：密文不同，能解回同一明文。
        let stored = seal_for_store(secret).unwrap();
        assert!(stored.starts_with("v1:"));
        assert_ne!(stored.trim_start_matches("v1:"), sealed);
        assert_eq!(open_sealed(&stored).unwrap().as_str(), secret);
    }

    #[test]
    fn dpapi_bad_ciphertext_is_undecryptable_and_contains_no_ciphertext() {
        let bad = base64::engine::general_purpose::STANDARD.encode(b"not a dpapi blob");
        let error = decrypt_upstream_secret(&bad, MODEL_KEY_MAX_CHARS).unwrap_err();
        assert_eq!(error.code, ImportCode::Undecryptable);
        assert!(!error.message.contains("not a dpapi blob"));
        assert!(!error.message.contains(&bad[..8]));
        let error = open_sealed("v1:AAAA").unwrap_err();
        assert_eq!(error.code, ImportCode::Undecryptable);
    }

    #[test]
    fn app_entropy_isolation() {
        let secret = "sk-test-synthetic-entropy";
        let sealed = protect_app(secret.as_bytes()).unwrap();
        // 用原版（无 entropy）语义无法解开本应用重新保护的密文。
        assert!(dpapi(false, &sealed, None).is_err());
        assert_eq!(
            unprotect_app(&sealed).unwrap().as_slice(),
            secret.as_bytes()
        );
    }

    #[test]
    fn base64_decode_errors_never_echo_input() {
        for raw in ["", "!!!", "sk-very-secret/key"] {
            let error = decrypt_upstream_secret(raw, 100).unwrap_err();
            assert_eq!(error.code, ImportCode::Undecryptable);
            if !raw.is_empty() {
                assert!(!error.message.contains(raw));
            }
        }
    }

    #[test]
    fn models_schema_accepts_upstream_shape_and_ignores_unknown_fields() {
        let mut profile = profile_json("01234567-89ab-cdef-0123-456789abcdef");
        profile["futureField"] = serde_json::json!({"x": 1});
        profile["contextWindow"] = serde_json::json!(65536);
        let raw = models_json(vec![profile]);
        let (models, secrets) = parse_models(&raw).unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].context_window, 65536);
        assert_eq!(models[0].service_label(), "api.example.com");
        assert!(secrets[0].is_none());
    }

    #[test]
    fn models_schema_rejects_version_and_bad_fields() {
        let id = "01234567-89ab-cdef-0123-456789abcdef";
        assert_eq!(
            parse_models(r#"{"version":2,"profiles":[]}"#)
                .unwrap_err()
                .code,
            ImportCode::UnsupportedVersion
        );
        let mut bad = profile_json(id);
        bad["baseUrl"] = serde_json::json!("http://api.example.com");
        assert_eq!(
            parse_models(&models_json(vec![bad.clone()]))
                .unwrap_err()
                .code,
            ImportCode::Malformed
        );
        bad["baseUrl"] = serde_json::json!("https://api.example.com/v1?key=1");
        assert!(parse_models(&models_json(vec![bad.clone()])).is_err());
        bad["baseUrl"] = serde_json::json!("https://api.example.com/v1");
        bad["contextWindow"] = serde_json::json!(100);
        assert!(parse_models(&models_json(vec![bad.clone()])).is_err());
        bad["contextWindow"] = serde_json::json!(131072);
        bad["protocol"] = serde_json::json!("managed");
        assert!(parse_models(&models_json(vec![bad])).is_err());
        assert_eq!(
            parse_models(&models_json(vec![profile_json("not-a-uuid")]))
                .unwrap_err()
                .code,
            ImportCode::Malformed
        );
        let mut local = profile_json(id);
        local["location"] = serde_json::json!("local");
        local["baseUrl"] = serde_json::json!("http://127.0.0.1:11434");
        assert!(parse_models(&models_json(vec![local.clone()])).is_ok());
        local["baseUrl"] = serde_json::json!("http://192.168.1.2:11434");
        assert!(parse_models(&models_json(vec![local])).is_err());
    }

    #[test]
    fn models_schema_limits_profile_count() {
        let id = "01234567-89ab-cdef-0123-456789abcdef";
        let profiles = (0..=MAX_PROFILES)
            .map(|_| profile_json(id))
            .collect::<Vec<_>>();
        assert_eq!(
            parse_models(&models_json(profiles)).unwrap_err().code,
            ImportCode::Malformed
        );
    }

    #[test]
    fn voice_schema_reads_two_keys_and_rejects_non_strings() {
        let (asr, tts) = parse_voice(r#"{"asr":"QUJD","tts":"REVG"}"#).unwrap();
        assert_eq!(asr.as_deref(), Some("QUJD"));
        assert_eq!(tts.as_deref(), Some("REVG"));
        assert!(parse_voice(r#"{"asr":123}"#).is_err());
        assert!(parse_voice(r#"[]"#).is_err());
        assert!(parse_voice(r#"{"asr":""}"#).is_err());
    }

    #[test]
    fn directory_detection_uses_candidates_and_does_not_scan_everywhere() {
        let root = temp_dir("detect");
        let appdata = root.join("roaming");
        let exe = root.join("install/TooDesktop.exe");
        let portable = root.join("install/data");
        fs::create_dir_all(&portable).unwrap();
        write(&portable, "ai/models.json", &models_json(vec![]));
        let found = detect_upstream(&exe, None, Some(&appdata), None).unwrap();
        assert_eq!(found, portable.canonicalize().unwrap());

        let empty = root.join("empty");
        fs::create_dir_all(empty.join("data")).unwrap();
        assert_eq!(
            detect_upstream(
                &empty.join("data/TooDesktop.exe"),
                None,
                Some(&root.join("nope")),
                None
            )
            .unwrap_err()
            .code,
            ImportCode::NotFound
        );
        assert_eq!(
            detect_upstream(&exe, Some(OsStr::new("")), Some(&appdata), None)
                .unwrap()
                .file_name()
                .unwrap(),
            "data"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unsupported_consent_returns_before_reading_files() {
        // 目录里有损坏 JSON：若读取会得到 Malformed；未同意必须得到 NotConsented。
        let root = temp_dir("consent");
        write(&root, "ai/models.json", "{ broken");
        let error = load_import(false, &root).err().unwrap();
        assert_eq!(error.code, ImportCode::NotConsented);
        let error = load_import(true, &root).err().unwrap();
        assert_eq!(error.code, ImportCode::Malformed);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn oversized_file_fails_closed() {
        let root = temp_dir("size");
        let path = root.join("ai/models.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "x".repeat(MODELS_MAX_BYTES as usize + 1)).unwrap();
        assert_eq!(
            load_import(true, &root).err().unwrap().code,
            ImportCode::TooLarge
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn import_reads_synthetic_keys_and_persists_only_sealed_text() {
        let root = temp_dir("import");
        let data = root.join("new-data");
        let source = root.join("upstream");
        let plaintext = "sk-test-synthetic-import-key";
        let mut profile = profile_json("01234567-89ab-cdef-0123-456789abcdef");
        profile["secret"] = serde_json::json!(encrypt_upstream(plaintext));
        write(&source, "ai/models.json", &models_json(vec![profile]));
        write(
            &source,
            "tuling/voice-keys.json",
            &serde_json::json!({"asr": encrypt_upstream("asr-synthetic"), "tts": encrypt_upstream("tts-synthetic")}).to_string(),
        );
        let config = load_import(true, &source).unwrap();
        assert_eq!(config.models.len(), 1);
        assert_eq!(config.model_key_count(), 1);
        assert_eq!(config.voice_key_count(), 2);
        let cancel = AtomicBool::new(false);
        let persisted = persist_import(&data, &config, &source, &cancel).unwrap();
        assert_eq!(persisted.key_count(), 3);
        drop(config);
        let store = Store::open(&data).unwrap();
        let raw = store.meta_get(META_KEY).unwrap().unwrap();
        // Store 里只有密文；明文不出现在 meta JSON 中。
        assert!(!raw.contains(plaintext));
        assert!(!raw.contains("asr-synthetic"));
        assert!(!raw.contains("tts-synthetic"));
        let loaded = load_persisted(&store).unwrap();
        assert_eq!(loaded.model_count(), 1);
        assert_eq!(loaded.models[0].service_label(), "api.example.com");
        let key = open_sealed(loaded.models[0].sealed_key.as_deref().unwrap()).unwrap();
        assert_eq!(key.as_str(), plaintext);
        // 清除后读不到。
        clear_persisted(&store).unwrap();
        assert!(load_persisted(&store).is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn persist_is_cancelled_before_commit() {
        let root = temp_dir("cancel");
        let source = root.join("upstream");
        write(&source, "ai/models.json", &models_json(vec![]));
        let config = load_import(true, &source).unwrap();
        let cancel = AtomicBool::new(true);
        let error = persist_import(&root.join("new-data"), &config, &source, &cancel).unwrap_err();
        assert_eq!(error.code, ImportCode::Cancelled);
        assert!(!root.join("new-data/too-desktop.sqlite").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn missing_both_files_is_not_found() {
        let root = temp_dir("missing");
        assert_eq!(
            load_import(true, &root).err().unwrap().code,
            ImportCode::NotFound
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn report_names_do_not_contain_paths_or_keys() {
        let root = temp_dir("report");
        let source = root.join("upstream");
        let plaintext = "sk-test-synthetic-report-key";
        let mut profile = profile_json("01234567-89ab-cdef-0123-456789abcdef");
        profile["secret"] = serde_json::json!(encrypt_upstream(plaintext));
        write(&source, "ai/models.json", &models_json(vec![profile]));
        let config = load_import(true, &source).unwrap();
        let persisted = persist_import(
            &root.join("new-data"),
            &config,
            &source,
            &AtomicBool::new(false),
        )
        .unwrap();
        let report = ImportReport::from_persisted(&persisted);
        let text = format!("{report:?}");
        assert!(!text.contains(plaintext));
        assert!(!text.contains("api.example.com/v1"));
        assert!(text.contains("测试服务"));
        assert!(text.contains("api.example.com"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn ui_begin_without_consent_does_not_spawn_or_read() {
        let mut ui = ImportUi::fixture(None, ImportState::Idle);
        ui.agreed = false;
        let error = ui.begin().unwrap_err();
        assert_eq!(error.code, ImportCode::NotConsented);
        assert!(matches!(ui.state, ImportState::Idle));
        assert!(!ui.poll(), "未同意不得起后台线程");
    }

    #[test]
    fn background_import_end_to_end_without_keys() {
        let root = temp_dir("ui-e2e");
        let data = root.join("new-data");
        let source = root.join("upstream");
        let mut profile = profile_json("01234567-89ab-cdef-0123-456789abcdef");
        // 无 secret：不需要 DPAPI，验证线程/Store/报告链路。
        profile["name"] = serde_json::json!("无密钥服务");
        write(&source, "ai/models.json", &models_json(vec![profile]));
        let bridge = Arc::new(super::super::model_bridge::ConfiguredModel::empty());
        let cancel = AtomicBool::new(false);
        let report = ImportUi::run_import(&data, Some(&source), &cancel, &bridge).unwrap();
        use super::super::agent_service::ModelBridge;
        assert_eq!(report.models, 1);
        assert_eq!(report.keys, 0);
        assert!(bridge.available());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[ignore = "需要本机存在原版配置；不打印/断言任何真实密钥"]
    fn real_upstream_import_is_opt_in() {
        // 有原版配置才跑；不打印任何密钥/密文。`cargo test -- --ignored`
        let Ok(source) = detect_upstream_data_dir() else {
            return;
        };
        let config = load_import(true, &source).expect("真实原版配置解析");
        assert!(config.models.len() <= MAX_PROFILES);
        assert!(config.keys.model.len() == config.models.len());
    }
}
