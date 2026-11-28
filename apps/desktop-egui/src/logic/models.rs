//! 模型目录/状态（P1 真实逻辑）。
//!
//! 规范来源：
//! - 7 项模型清单与名称：`apps/desktop/renderer/src/model-guide.tsx`（llm/asr/vad/wake/tts/voice/image）
//! - 推荐下载与磁盘余量：`packages/ai/model-download.ts`（`recommendedDownloads` / `planDownloads`）
//! - 就绪检查：`packages/ai/small-llm.ts`（对话 GGUF 魔数+≥1 GiB）、`voice-clone.ts`
//!   （TTS 两个 GGUF）、`local-image.ts`（生图三件套）、`model-import.ts`（分类/`selected.json`）
//! - 路径：`apps/desktop/main/index.ts`（开发态 `<repo>/.data/app`，打包态 `<exeDir>/data`；
//!   `TOO_DATA_DIR` / `TOO_MODELS_DIR` 覆盖）
//!
//! 这一层只读 `models/**` 与 `config/local-models.json`（编译期内嵌）；唯一的写操作是
//! [`open_models_folder`] 里建目录。**不碰 SQLite**。

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use serde::Deserialize;

use super::core::{self, Hardware};
use super::{current_exe, exe_in_repo, repo_root};

/// 推荐下载里「生图」要求的最低显存（`local-image.ts:23`）。
pub const IMAGE_MIN_VRAM_GB: f64 = 8.0;
/// `voice` 与 `tts` 的分档显存（`model-download.ts:26`）。
pub const TTS_MIN_VRAM_GB: f64 = 6.0;
/// 对话模型最低有效大小（`small-llm.ts:55`）。
pub const LLM_MIN_BYTES: u64 = 1024 * 1024 * 1024;
/// TTS 主权重与 mmproj 的最低有效大小（`voice-clone.ts:40`）。
pub const TTS_MIN_BYTES: u64 = 512 * 1024 * 1024;
/// TTS mmproj 的最低有效大小。
pub const TTS_MMPROJ_MIN_BYTES: u64 = 100 * 1024 * 1024;

/// 本地模型类别（顺序即模型清单顺序）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelKind {
    /// 对话模型（models/llm）。
    Llm,
    /// 语音识别（models/asr）。
    Asr,
    /// 语音端点检测（models/vad）。
    Vad,
    /// 唤醒词（models/wake）。
    Wake,
    /// 角色语音（models/tts）。
    Tts,
    /// 备用语音（models/voice）。
    Voice,
    /// 生图模型（models/image）。
    Image,
}

impl ModelKind {
    /// 全部 7 类（显示顺序）。
    pub const ALL: [ModelKind; 7] = [
        ModelKind::Llm,
        ModelKind::Asr,
        ModelKind::Vad,
        ModelKind::Wake,
        ModelKind::Tts,
        ModelKind::Voice,
        ModelKind::Image,
    ];

    /// 供电缆/目录使用的稳定小写 id。
    pub const fn as_str(self) -> &'static str {
        match self {
            ModelKind::Llm => "llm",
            ModelKind::Asr => "asr",
            ModelKind::Vad => "vad",
            ModelKind::Wake => "wake",
            ModelKind::Tts => "tts",
            ModelKind::Voice => "voice",
            ModelKind::Image => "image",
        }
    }

    /// 用户可见名称（`model-guide.tsx:7`）。
    pub const fn title(self) -> &'static str {
        match self {
            ModelKind::Llm => "对话模型",
            ModelKind::Asr => "语音识别",
            ModelKind::Vad => "语音端点检测",
            ModelKind::Wake => "唤醒词",
            ModelKind::Tts => "角色语音",
            ModelKind::Voice => "备用语音",
            ModelKind::Image => "生图模型",
        }
    }

    /// `models/<folder>` 的目录名。
    pub const fn folder(self) -> &'static str {
        match self {
            ModelKind::Llm => "llm",
            ModelKind::Asr => "asr",
            ModelKind::Vad => "vad",
            ModelKind::Wake => "wake",
            ModelKind::Tts => "tts",
            ModelKind::Voice => "voice",
            ModelKind::Image => "image",
        }
    }
}

impl std::fmt::Display for ModelKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `config/local-models.json` 的一条固定文件。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModelItem {
    /// 稳定 id（如 `llm-9b`、`image-vae`）。
    pub id: String,
    /// 模型类别。
    pub kind: ModelKind,
    /// 目标文件名。
    pub file: String,
    /// 固定字节数。
    pub bytes: u64,
    /// 固定 SHA-256（小写 hex）。
    pub sha256: String,
    /// 许可（展示用）。
    pub license: String,
    /// 下载地址（首个的 hostname 用作 source 展示）。
    #[serde(default)]
    pub urls: Vec<String>,
    /// 是否是压缩包（下载到 `.downloads`，再导入）。
    #[serde(default)]
    pub archive: bool,
    /// 推荐该文件的最低显存（GB）。
    #[serde(default)]
    pub min_vram_gb: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct CatalogFile {
    items: Vec<LocalModelItem>,
}

/// 编译期内嵌的模型清单（打包后无需仓库 `config/` 目录）。
pub fn catalog() -> &'static [LocalModelItem] {
    static CATALOG: OnceLock<Vec<LocalModelItem>> = OnceLock::new();
    CATALOG
        .get_or_init(|| {
            let raw = include_str!("../../../../config/local-models.json");
            let parsed: CatalogFile =
                serde_json::from_str(raw).expect("config/local-models.json 必须可解析");
            parsed.items
        })
        .as_slice()
}

/// 单个模型的就绪状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelStatus {
    /// 类别。
    pub kind: ModelKind,
    /// 用户可见名称。
    pub title: &'static str,
    /// 是否就绪。
    pub ready: bool,
    /// 未就绪原因（就绪时为 `None`）。
    pub missing: Option<String>,
}

/// 模型清单扫描结果（设置 → 模型头部计数与条目清单共用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inventory {
    /// 依显示顺序排列的模型状态；`total == models.len()`。
    pub models: Vec<ModelStatus>,
    /// 就绪数。
    pub ready: usize,
    /// 总项数（有 ≥8 GB 显存时 7，否则 6；无显卡时 6）。
    pub total: usize,
    /// 当前在用的对话模型文件名（`models/llm/selected.json` 优先，否则最大的 GGUF）。
    pub chat_model: Option<String>,
    /// 本次扫描的模型根目录。
    pub models_dir: PathBuf,
}

impl Inventory {
    /// 已就绪的类别集合（推荐下载输入）。
    pub fn ready_kinds(&self) -> Vec<ModelKind> {
        self.models
            .iter()
            .filter(|model| model.ready)
            .map(|model| model.kind)
            .collect()
    }

    /// 某一类是否就绪；清单里没有该类时返回 `false`。
    pub fn is_ready(&self, kind: ModelKind) -> bool {
        self.models
            .iter()
            .any(|model| model.kind == kind && model.ready)
    }
}

/// 以本机硬件 + 默认模型目录扫描一次（便捷入口）。
pub fn model_state() -> Inventory {
    let hardware = core::hardware().ok();
    scan_models(&models_dir(), hardware.as_ref())
}

/// 扫描 `models_dir` 下的模型状态。
///
/// 与 Electron 的 `entries(hardware)` 一致：`vramGb >= 8` 时清单才含「生图模型」。
pub fn scan_models(models_dir: &Path, hardware: Option<&Hardware>) -> Inventory {
    let vram = hardware
        .and_then(|hardware| hardware.vram_gb)
        .unwrap_or(0.0);
    let mut kinds = vec![
        ModelKind::Llm,
        ModelKind::Asr,
        ModelKind::Vad,
        ModelKind::Wake,
        ModelKind::Tts,
        ModelKind::Voice,
    ];
    if vram >= IMAGE_MIN_VRAM_GB {
        kinds.push(ModelKind::Image);
    }
    let models: Vec<ModelStatus> = kinds
        .into_iter()
        .map(|kind| status_for(models_dir, kind))
        .collect();
    let ready = models.iter().filter(|model| model.ready).count();
    Inventory {
        total: models.len(),
        models,
        ready,
        chat_model: selected_chat_model(models_dir),
        models_dir: models_dir.to_path_buf(),
    }
}

fn status_for(models_dir: &Path, kind: ModelKind) -> ModelStatus {
    let missing = match kind {
        ModelKind::Llm => llm_missing(models_dir),
        ModelKind::Tts => tts_missing(models_dir),
        ModelKind::Image => image_missing(models_dir),
        ModelKind::Asr | ModelKind::Vad | ModelKind::Wake | ModelKind::Voice => {
            folder_missing(models_dir, kind)
        }
    };
    ModelStatus {
        kind,
        title: kind.title(),
        ready: missing.is_none(),
        missing,
    }
}

fn folder_missing(models_dir: &Path, kind: ModelKind) -> Option<String> {
    let dir = models_dir.join(kind.folder());
    if has_any_file(&dir) {
        None
    } else {
        Some(format!("models/{}：还没有放好模型文件", kind.folder()))
    }
}

fn llm_missing(models_dir: &Path) -> Option<String> {
    let dir = models_dir.join("llm");
    let names = gguf_names(&dir, false);
    let Some(name) = selected_chat_model(models_dir).or_else(|| largest(&dir, &names)) else {
        return Some(
            "models/llm：需要一个对话模型文件（.gguf，推荐 Qwen3.6-35B-A3B-UD-Q4_K_M.gguf）"
                .to_string(),
        );
    };
    check_gguf(&dir.join(name), LLM_MIN_BYTES, "models/llm")
}

fn tts_missing(models_dir: &Path) -> Option<String> {
    let dir = models_dir.join("tts");
    let gguf = gguf_names(&dir, true);
    let model = largest_of(&dir, &gguf, |name| !name.to_lowercase().contains("mmproj"));
    let mmproj = largest_of(&dir, &gguf, |name| name.to_lowercase().contains("mmproj"));
    let Some(model) = model else {
        return Some("models/tts：需要声音模型文件（Qwen3-TTS-12Hz-1.7B-Base-Q8_0.gguf）".into());
    };
    let Some(mmproj) = mmproj else {
        return Some("models/tts：还需要 mmproj-Qwen3-TTS-12Hz-1.7B-Base-Q8_0.gguf".into());
    };
    check_gguf(&dir.join(model), TTS_MIN_BYTES, "models/tts")
        .or_else(|| check_gguf(&dir.join(mmproj), TTS_MMPROJ_MIN_BYTES, "models/tts"))
}

fn image_missing(models_dir: &Path) -> Option<String> {
    let dir = models_dir.join("image");
    let names: Vec<String> = file_names(&dir)
        .into_iter()
        .filter(|name| {
            let lower = name.to_lowercase();
            lower.ends_with(".gguf") || lower.ends_with(".safetensors")
        })
        .collect();
    let pick = |predicate: fn(&str) -> bool| -> Option<String> {
        names.iter().filter(|name| predicate(name)).min().cloned()
    };
    let dit = pick(is_image_dit);
    let llm = pick(is_image_llm);
    let vae = pick(|name| name.to_lowercase().contains("vae"));
    (dit.is_none() || llm.is_none() || vae.is_none()).then(|| "本地还没下载生图模型".to_string())
}

/// 生图去噪权重：`qwen-image-2.1*` 且不是 VAE/文本编码器（`local-image.ts:33`）。
fn is_image_dit(name: &str) -> bool {
    let lower = name.to_lowercase();
    let normalized = lower.replace('_', "-");
    (normalized.starts_with("qwen-image-2.1")
        || normalized.starts_with("qwenimage-2.1")
        || normalized.starts_with("qwenimage2.1")
        || normalized.starts_with("qwen-image2.1"))
        && !normalized.contains("vae")
        && !normalized.contains("text-encoder")
}

/// 生图文本编码器：Qwen3-VL（不含 mmproj 视觉附加件）。
fn is_image_llm(name: &str) -> bool {
    let lower = name.to_lowercase();
    (lower.contains("qwen3-vl") || lower.contains("qwen3_vl") || lower.contains("qwen3vl"))
        && !lower.contains("mmproj")
}

/// GGUF 文件名（可排除 mmproj）。
fn gguf_names(dir: &Path, include_mmproj: bool) -> Vec<String> {
    file_names(dir)
        .into_iter()
        .filter(|name| {
            let lower = name.to_lowercase();
            lower.ends_with(".gguf") && (include_mmproj || !lower.contains("mmproj"))
        })
        .collect()
}

/// 目录下普通文件名（忽略 `.partial` 与临时导入目录），无序。
fn file_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_file = entry
                .file_type()
                .map(|kind| kind.is_file())
                .unwrap_or(false);
            (is_file && !is_temporary(&name)).then_some(name)
        })
        .collect()
}

fn is_temporary(name: &str) -> bool {
    name.ends_with(".partial") || name.starts_with(".importing-")
}

fn size_of(path: &Path) -> u64 {
    fs::metadata(path).map(|meta| meta.len()).unwrap_or(0)
}

fn largest(dir: &Path, names: &[String]) -> Option<String> {
    names
        .iter()
        .max_by_key(|name| size_of(&dir.join(name.as_str())))
        .cloned()
}

fn largest_of(dir: &Path, names: &[String], predicate: impl Fn(&str) -> bool) -> Option<String> {
    let filtered: Vec<String> = names
        .iter()
        .filter(|name| predicate(name))
        .cloned()
        .collect();
    largest(dir, &filtered)
}

/// 目录（递归）里是否有至少一个非空普通文件；`.partial` 不算就绪。
fn has_any_file(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_temporary(&name) {
            continue;
        }
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => {
                if has_any_file(&path) {
                    return true;
                }
            }
            Ok(kind) if kind.is_file() => {
                if size_of(&path) > 0 {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// GGUF 完整性：魔数 + 最低大小（与 `small-llm.ts:83-88` 同一判据与文案）。
fn check_gguf(path: &Path, min_bytes: u64, folder: &str) -> Option<String> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(_) => return Some(format!("{folder}：模型文件读不了")),
    };
    let mut magic = [0u8; 4];
    let complete =
        file.read_exact(&mut magic).is_ok() && &magic == b"GGUF" && size_of(path) >= min_bytes;
    (!complete).then(|| format!("{folder}：模型文件不完整，请重新下载"))
}

/// `models/llm/selected.json` 指向的对话模型；无效时回退最大的非 mmproj GGUF。
pub fn selected_chat_model(models_dir: &Path) -> Option<String> {
    let dir = models_dir.join("llm");
    let names = gguf_names(&dir, false);
    if let Some(chosen) = read_selected(&dir) {
        if names.iter().any(|name| name == &chosen) && dir.join(&chosen).is_file() {
            return Some(chosen);
        }
    }
    largest(&dir, &names)
}

#[derive(Debug, Deserialize)]
struct SelectedFile {
    file: String,
}

fn read_selected(llm_dir: &Path) -> Option<String> {
    let raw = fs::read_to_string(llm_dir.join("selected.json")).ok()?;
    let selected: SelectedFile = serde_json::from_str(&raw).ok()?;
    Some(selected.file)
}

/// `llm/selected.json` 路径（导入/下载在 P1b 写它；本屏只读）。
pub fn selected_path(models_dir: &Path) -> PathBuf {
    models_dir.join("llm").join("selected.json")
}

/// 开发态数据目录：`<repo>/.data/app`；打包态：`<exeDir>/data`；`TOO_DATA_DIR` 优先。
pub fn data_dir() -> PathBuf {
    resolve_data_dir(
        &current_exe(),
        std::env::var_os("TOO_DATA_DIR").as_deref(),
        repo_root().as_deref(),
    )
}

/// [`data_dir`] 的可注入版本（路径解析单测用）。
pub fn resolve_data_dir(exe: &Path, env_override: Option<&OsStr>, repo: Option<&Path>) -> PathBuf {
    if let Some(raw) = env_override.filter(|value| !value.is_empty()) {
        return PathBuf::from(raw);
    }
    if let Some(root) = repo {
        if exe_in_repo(exe, Some(root)) {
            return root.join(".data").join("app");
        }
    }
    match exe.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        Some(dir) => dir.join("data"),
        None => PathBuf::from("data"),
    }
}

/// 模型根目录：`<dataDir>/models`；`TOO_MODELS_DIR` 优先（与 Electron 一致）。
pub fn models_dir() -> PathBuf {
    resolve_models_dir(&data_dir(), std::env::var_os("TOO_MODELS_DIR").as_deref())
}

/// [`models_dir`] 的可注入版本。
pub fn resolve_models_dir(data_dir: &Path, env_override: Option<&OsStr>) -> PathBuf {
    match env_override.filter(|value| !value.is_empty()) {
        Some(raw) => PathBuf::from(raw),
        None => data_dir.join("models"),
    }
}

/// 图零零设置文件 `tuling/settings.json`（P1 只定位，不读写）。
pub fn settings_path(data_dir: &Path) -> PathBuf {
    data_dir.join("tuling").join("settings.json")
}

/// 打开模型文件夹（shell）；不存在时先建出来（Electron `open-models` 同行为）。
pub fn open_models_folder() -> Result<PathBuf, String> {
    let dir = models_dir();
    fs::create_dir_all(&dir).map_err(|_| "模型文件夹打开失败".to_string())?;
    open_folder(&dir)?;
    Ok(dir)
}

/// 用系统 shell 打开目录。
#[cfg(windows)]
pub fn open_folder(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if result > 32 {
        Ok(())
    } else {
        Err("模型文件夹打开失败".to_string())
    }
}

/// 非 Windows：不提供 shell 打开。
#[cfg(not(windows))]
pub fn open_folder(_path: &Path) -> Result<(), String> {
    Err("当前平台不支持打开文件夹".to_string())
}

/// 推荐下载的一行（`TulingDownloadRow` 的 Rust 版）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadRow {
    /// `config/local-models.json` 的 id。
    pub id: String,
    /// 类别。
    pub kind: ModelKind,
    /// 目标文件名。
    pub file: String,
    /// 固定字节数。
    pub bytes: u64,
    /// 本地已有字节（整文件或 `.partial`）。
    pub have: u64,
    /// 许可。
    pub license: String,
    /// 首个下载源的 hostname。
    pub source: String,
}

/// 下载计划（`TulingDownloadPlan` 的 Rust 版）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadPlan {
    /// 逐文件计划。
    pub rows: Vec<DownloadRow>,
    /// 计划总字节数。
    pub total_bytes: u64,
    /// 还差多少字节。
    pub remaining_bytes: u64,
    /// 含解压余量与 512 MiB 缓冲的所需空间。
    pub need_bytes: u64,
    /// 模型卷可用字节（拿不到为 `None`）。
    pub free_bytes: Option<u64>,
    /// 空间是否够（拿不到可用空间时不拦截）。
    pub enough: bool,
    /// 模型卷根（Windows 为 `C:\`）。
    pub folder: PathBuf,
}

/// 一键下载选哪些文件（逐条对应 `model-download.ts:19-33`）。
pub fn recommended_items(
    vram_gb: f64,
    ready: &[ModelKind],
    items: &[LocalModelItem],
) -> Vec<LocalModelItem> {
    let ready: BTreeSet<ModelKind> = ready.iter().copied().collect();
    let mut out = Vec::new();
    if !ready.contains(&ModelKind::Llm) {
        let mut tiers: Vec<&LocalModelItem> = items
            .iter()
            .filter(|item| item.kind == ModelKind::Llm)
            .collect();
        tiers.sort_by(|a, b| min_vram(b).total_cmp(&min_vram(a)));
        if let Some(item) = tiers.into_iter().find(|item| vram_gb >= min_vram(item)) {
            out.push(item.clone());
        }
    }
    if !ready.contains(&ModelKind::Asr) {
        out.extend(
            items
                .iter()
                .filter(|item| item.kind == ModelKind::Asr)
                .cloned(),
        );
    }
    if vram_gb >= TTS_MIN_VRAM_GB {
        if !ready.contains(&ModelKind::Tts) {
            out.extend(
                items
                    .iter()
                    .filter(|item| item.kind == ModelKind::Tts)
                    .cloned(),
            );
        }
    } else if !ready.contains(&ModelKind::Voice) {
        out.extend(
            items
                .iter()
                .filter(|item| item.kind == ModelKind::Voice)
                .cloned(),
        );
    }
    if !ready.contains(&ModelKind::Image) && vram_gb >= IMAGE_MIN_VRAM_GB {
        for prefix in ["image-dit-", "image-llm-"] {
            let mut tiers: Vec<&LocalModelItem> = items
                .iter()
                .filter(|item| item.id.starts_with(prefix))
                .collect();
            tiers.sort_by(|a, b| min_vram(b).total_cmp(&min_vram(a)));
            if let Some(item) = tiers.into_iter().find(|item| vram_gb >= min_vram(item)) {
                out.push(item.clone());
            }
        }
        for id in ["image-vision", "image-vae"] {
            if let Some(item) = items.iter().find(|item| item.id == id) {
                out.push(item.clone());
            }
        }
    }
    out
}

fn min_vram(item: &LocalModelItem) -> f64 {
    item.min_vram_gb.unwrap_or(0.0)
}

/// 文件落点：压缩包进 `models/.downloads`，其余进 `models/<kind>`（`model-download.ts:36`）。
pub fn download_target(models_dir: &Path, item: &LocalModelItem) -> PathBuf {
    if item.archive {
        models_dir.join(".downloads").join(&item.file)
    } else {
        models_dir.join(item.kind.folder()).join(&item.file)
    }
}

/// 已有字节：整文件大小匹配算全部，否则用 `.partial` 的续传进度（最多到期望大小）。
fn have_bytes(path: &Path, bytes: u64) -> u64 {
    if fs::metadata(path)
        .map(|meta| meta.is_file() && meta.len() == bytes)
        .unwrap_or(false)
    {
        return bytes;
    }
    let mut partial = path.as_os_str().to_os_string();
    partial.push(".partial");
    fs::metadata(PathBuf::from(partial))
        .map(|meta| meta.len().min(bytes))
        .unwrap_or(0)
}

/// 计算下载计划（`planDownloads`：逐文件大小 + 解压余量 1.5× + 512 MiB 缓冲 + 磁盘余量）。
pub fn plan_downloads(models_dir: &Path, items: &[LocalModelItem]) -> DownloadPlan {
    let _ = fs::create_dir_all(models_dir);
    let rows: Vec<DownloadRow> = items
        .iter()
        .map(|item| DownloadRow {
            id: item.id.clone(),
            kind: item.kind,
            file: item.file.clone(),
            bytes: item.bytes,
            have: have_bytes(&download_target(models_dir, item), item.bytes),
            license: item.license.clone(),
            source: hostname(item.urls.first().map(String::as_str).unwrap_or("")),
        })
        .collect();
    let total_bytes = rows.iter().map(|row| row.bytes).sum();
    let remaining_bytes: u64 = rows
        .iter()
        .map(|row| row.bytes.saturating_sub(row.have))
        .sum();
    let archive_headroom: u64 = items
        .iter()
        .filter(|item| item.archive)
        .map(|item| (item.bytes as f64 * 1.5).ceil() as u64)
        .sum();
    let need_bytes = if rows.is_empty() {
        0
    } else {
        remaining_bytes
            .saturating_add(archive_headroom)
            .saturating_add(512 * 1024 * 1024)
    };
    let free_bytes = core::free_bytes(models_dir);
    DownloadPlan {
        enough: rows.is_empty() || free_bytes.map_or(true, |free| free >= need_bytes),
        folder: root_of(models_dir),
        rows,
        total_bytes,
        remaining_bytes,
        need_bytes,
        free_bytes,
    }
}

/// 从 URL 取 hostname（不引第三方 url 解析；契约里都是 `https://host/...`）。
fn hostname(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split('/').next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or(authority);
    host.split(':').next().unwrap_or(host).to_string()
}

/// 路径所在卷的根（`C:\`；相对路径原样返回）。
pub fn root_of(path: &Path) -> PathBuf {
    match path.components().next() {
        Some(Component::Prefix(prefix)) => {
            let mut root = PathBuf::from(prefix.as_os_str());
            root.push(std::path::MAIN_SEPARATOR_STR);
            root
        }
        Some(Component::RootDir) => PathBuf::from(std::path::MAIN_SEPARATOR_STR),
        _ => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "models-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn hardware(vram: f64) -> Hardware {
        Hardware {
            gpu: Some("NVIDIA GeForce RTX 4070 Ti SUPER".into()),
            vram_gb: Some(vram),
            ram_gb: 59.8,
            dedicated: Some(true),
            source: Some("dxgi".into()),
            llama_devices: Vec::new(),
        }
    }

    fn sparse(path: &Path, bytes: u64, magic: bool) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut file = File::create(path).unwrap();
        if magic {
            file.write_all(b"GGUF").unwrap();
        }
        // 稀疏化：逻辑长度是真实模型大小，磁盘占用可忽略（不设 sparse 会实际分配，
        // 曾把测试盘/CI runner 撑爆）。
        crate::logic::sparse_len(&file, bytes).unwrap();
    }

    fn write(path: &Path, content: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn full_tree(root: &Path) {
        sparse(
            &root.join("llm/Qwen3.5-9B-Q4_K_M.gguf"),
            LLM_MIN_BYTES + 16,
            true,
        );
        write(
            &root.join("llm/selected.json"),
            br#"{"file":"Qwen3.5-9B-Q4_K_M.gguf"}"#,
        );
        write(&root.join("asr/model.onnx"), b"onnx");
        sparse(&root.join("vad/silero_vad.onnx"), 8, false);
        write(&root.join("wake/kws.bin"), b"kws");
        sparse(
            &root.join("tts/Qwen3-TTS-12Hz-1.7B-Base-Q8_0.gguf"),
            TTS_MIN_BYTES + 16,
            true,
        );
        sparse(
            &root.join("tts/mmproj-Qwen3-TTS-12Hz-1.7B-Base-Q8_0.gguf"),
            TTS_MMPROJ_MIN_BYTES + 16,
            true,
        );
        write(&root.join("voice/melo/model.onnx"), b"melo");
        sparse(
            &root.join("image/qwen-image-2.1-turbo-Q4_K_M.gguf"),
            16,
            true,
        );
        sparse(
            &root.join("image/Qwen3-VL-8B-Instruct-Q4_K_M.gguf"),
            16,
            true,
        );
        sparse(
            &root.join("image/qwen_image_2.1_vae_bf16.safetensors"),
            16,
            false,
        );
    }

    #[test]
    fn empty_models_dir_is_zero_ready_and_degrades_cleanly() {
        let root = temp_dir("empty");
        let inventory = scan_models(&root, Some(&hardware(15.7)));
        assert_eq!(inventory.total, 7, "≥8 GB 显存时清单 7 项");
        assert_eq!(inventory.ready, 0);
        assert_eq!(inventory.models.len(), 7);
        for model in &inventory.models {
            assert!(!model.ready, "空目录不应就绪: {}", model.kind);
            assert!(model.missing.as_deref().is_some_and(|m| !m.is_empty()));
        }
        assert_eq!(
            inventory.models[0].missing.as_deref(),
            Some("models/llm：需要一个对话模型文件（.gguf，推荐 Qwen3.6-35B-A3B-UD-Q4_K_M.gguf）")
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn full_tree_counts_seven_of_seven() {
        let root = temp_dir("full");
        full_tree(&root);
        let inventory = scan_models(&root, Some(&hardware(15.7)));
        assert_eq!((inventory.ready, inventory.total), (7, 7));
        assert_eq!(
            inventory.chat_model.as_deref(),
            Some("Qwen3.5-9B-Q4_K_M.gguf")
        );
        assert!(inventory.is_ready(ModelKind::Tts));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn image_is_counted_only_with_eight_gb_vram() {
        let root = temp_dir("vram");
        full_tree(&root);
        let low = scan_models(&root, Some(&hardware(7.9)));
        assert_eq!(low.total, 6);
        assert!(!low.is_ready(ModelKind::Image));
        let none = scan_models(&root, None);
        assert_eq!(none.total, 6);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn selected_json_wins_over_larger_file() {
        let root = temp_dir("selected");
        sparse(&root.join("llm/big.gguf"), LLM_MIN_BYTES + 64, true);
        sparse(&root.join("llm/chosen.gguf"), LLM_MIN_BYTES + 16, true);
        write(
            &root.join("llm/selected.json"),
            br#"{"file":"chosen.gguf"}"#,
        );
        assert_eq!(selected_chat_model(&root).as_deref(), Some("chosen.gguf"));
        // 选中的文件不存在 → 回退最大的 GGUF。
        write(&root.join("llm/selected.json"), br#"{"file":"gone.gguf"}"#);
        assert_eq!(selected_chat_model(&root).as_deref(), Some("big.gguf"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn image_requires_a_denoiser_not_only_a_vae() {
        let root = temp_dir("image-vae");
        write(
            &root.join("image/qwen_image_2.1_vae_bf16.safetensors"),
            b"vae",
        );
        write(&root.join("image/Qwen3-VL-8B-Instruct-Q4_K_M.gguf"), b"llm");
        let inventory = scan_models(&root, Some(&hardware(15.7)));
        assert!(
            !inventory.is_ready(ModelKind::Image),
            "VAE/文本编码器不能顶替去噪权重"
        );
        write(&root.join("image/qwen-image-2.1-turbo-Q4_K_M.gguf"), b"dit");
        assert!(
            scan_models(&root, Some(&hardware(15.7))).is_ready(ModelKind::Image),
            "去噪 + 文本编码 + VAE 三件套齐全才就绪"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn incomplete_gguf_and_partial_files_are_not_ready() {
        let root = temp_dir("partial");
        sparse(&root.join("llm/broken.gguf"), 8, true);
        write(&root.join("asr/model.onnx.partial"), b"part");
        let inventory = scan_models(&root, Some(&hardware(15.7)));
        assert!(!inventory.is_ready(ModelKind::Llm));
        assert_eq!(
            inventory.models[0].missing.as_deref(),
            Some("models/llm：模型文件不完整，请重新下载")
        );
        assert!(!inventory.is_ready(ModelKind::Asr), ".partial 不算就绪");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn paths_follow_dev_packaged_and_env_rules() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dev_exe =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/release/too-desktop-egui.exe");
        assert_eq!(
            resolve_data_dir(&dev_exe, None, Some(&repo)),
            repo.join(".data/app")
        );
        assert_eq!(
            resolve_data_dir(&dev_exe, Some(OsStr::new("D:/TooData")), Some(&repo)),
            PathBuf::from("D:/TooData")
        );
        let packaged_exe = repo.join("install/TooDesktop.exe");
        assert_eq!(
            resolve_data_dir(&packaged_exe, None, Some(&repo)),
            repo.join("install/data")
        );
        assert_eq!(
            resolve_models_dir(Path::new("C:/app/data"), None),
            PathBuf::from("C:/app/data/models")
        );
        assert_eq!(
            resolve_models_dir(Path::new("C:/app/data"), Some(OsStr::new("E:/models"))),
            PathBuf::from("E:/models")
        );
        assert_eq!(
            selected_path(Path::new("C:/app/data/models")),
            PathBuf::from("C:/app/data/models/llm/selected.json")
        );
        assert_eq!(
            settings_path(Path::new("C:/app/data")),
            PathBuf::from("C:/app/data/tuling/settings.json")
        );
        assert_eq!(
            root_of(Path::new("C:/app/data/models")),
            PathBuf::from("C:/")
        );
    }

    #[test]
    fn catalog_is_pinned_and_every_kind_parses() {
        let items = catalog();
        assert_eq!(items.len(), 14, "config/local-models.json 当前 14 条");
        for item in items {
            assert_eq!(item.sha256.len(), 64, "{} 的 SHA-256 长度", item.id);
            assert!(item.bytes > 0, "{} 的字节数", item.id);
            assert!(ModelKind::ALL.contains(&item.kind), "{} 的类别", item.id);
        }
    }

    #[test]
    fn recommended_download_tiers_match_electron_rules() {
        let items = catalog();
        let ids = |vram: f64, ready: &[ModelKind]| -> Vec<String> {
            recommended_items(vram, ready, items)
                .into_iter()
                .map(|item| item.id)
                .collect()
        };
        let empty: &[ModelKind] = &[];
        assert!(ids(24.0, empty).contains(&"llm-35b".to_string()));
        assert!(ids(12.0, empty).contains(&"llm-9b".to_string()));
        assert!(ids(6.0, empty).contains(&"llm-4b".to_string()));
        assert!(ids(15.7, empty).contains(&"tts-model".to_string()));
        assert!(!ids(15.7, empty).contains(&"voice".to_string()));
        assert!(ids(5.0, empty).contains(&"voice".to_string()));
        assert!(!ids(7.9, empty).contains(&"image-dit-q5".to_string()));
        let high = ids(15.7, empty);
        assert!(high.contains(&"image-dit-q5".to_string()));
        assert!(high.contains(&"image-llm-q4".to_string()));
        assert!(high.contains(&"image-vision".to_string()));
        assert!(high.contains(&"image-vae".to_string()));
        assert!(!ids(15.7, &[ModelKind::Llm]).contains(&"llm-9b".to_string()));
        assert_eq!(
            recommended_items(15.7, empty, items)
                .iter()
                .map(|item| item.bytes)
                .sum::<u64>(),
            21_545_024_048,
            "参考机一键下载总量（20.1 GB）"
        );
    }

    #[test]
    fn download_plan_matches_size_and_disk_formula() {
        let root = temp_dir("plan");
        let item = |id: &str, archive: bool, bytes: u64| LocalModelItem {
            id: id.into(),
            kind: if archive {
                ModelKind::Asr
            } else {
                ModelKind::Llm
            },
            file: format!("{id}.bin"),
            bytes,
            sha256: "a".repeat(64),
            license: "Apache-2.0".into(),
            urls: vec!["https://modelscope.cn/models/x/files".into()],
            archive,
            min_vram_gb: None,
        };
        let normal = item("llm", false, 2000);
        let archive = item("asr", true, 1000);
        assert_eq!(download_target(&root, &normal), root.join("llm/llm.bin"));
        assert_eq!(
            download_target(&root, &archive),
            root.join(".downloads/asr.bin")
        );
        // 断点：.partial 计入 have（整文件不完整时）。
        write(&root.join("llm/llm.bin.partial"), &[0u8; 500]);
        let plan = plan_downloads(&root, &[normal.clone(), archive.clone()]);
        assert_eq!(plan.total_bytes, 3000);
        assert_eq!(plan.remaining_bytes, 2500);
        assert_eq!(
            plan.need_bytes,
            2500 + 1500 + 512 * 1024 * 1024,
            "解压余量 1.5× + 512 MiB"
        );
        assert_eq!(plan.rows[0].source, "modelscope.cn");
        assert!(plan.enough, "磁盘充裕时应够");
        let empty = plan_downloads(&root, &[]);
        assert_eq!((empty.total_bytes, empty.need_bytes), (0, 0));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn hostname_handles_ports_and_credentials() {
        assert_eq!(
            hostname("https://modelscope.cn/models/x/files"),
            "modelscope.cn"
        );
        assert_eq!(
            hostname("https://user:pass@github.com:443/a/b"),
            "github.com"
        );
        assert_eq!(hostname(""), "");
    }
}
