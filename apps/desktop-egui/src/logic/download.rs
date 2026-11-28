//! 一键下载执行器与模型导入（too-core `download` / `import` 的流式封装）。
//!
//! 规范来源：
//! - `packages/ai/model-download.ts`（`LocalModelDownloads`：按显存选档、逐项下载、
//!   暂停/继续、失败文案 `downloadFailure`、对话模型写 `selected.json`、压缩包下载后
//!   `import` 并删除临时文件）
//! - `native/too-core/README.md`（`download` / `import` 的 NDJSON 进度与结果契约）
//! - `packages/ai/core-bridge.ts`（`AbortSignal` → 终止子进程）
//!
//! **本层不重复实现**断点续传、多镜像回退、SHA-256 校验与 `.partial` 清理：这些全部
//! 由 too-core 的 `download` 子命令负责（`--url` 可重复传入多个镜像；续传由同名
//! `<目标>.partial` 自动完成；校验失败由核心删除断点）。这里只做：
//!
//! 1. 由 [`models::plan_downloads`] 生成任务队列（[`plan_seed`]）；
//! 2. 逐项启动 `too-core download`，逐行解析 NDJSON 进度（已下载/总字节/速度/阶段）；
//! 3. 维护 [`DownloadState`]（Idle / Planning / Running / Paused / Failed / Done +
//!    当前项 + 汇总进度），供设置屏直接渲染；
//! 4. 取消：杀掉当前子进程（断点保留），下一次「继续下载」由核心自动续传；
//! 5. 失败重试：失败项不阻断后续项（与上游一致），点「重试」重新按就绪状态生成计划；
//! 6. 下载完成后的落位：对话模型写 `models/llm/selected.json`；压缩包调用
//!    `too-core import` 放进 `models/<kind>/` 后删除 `.downloads/` 里的包。
//!
//! 单测默认**不启动子进程**（与 `logic/core.rs` 同一约定）：设 `TOO_TEST_SPAWN_CORE=1`
//! 后才允许拉起 `too-core.exe`；真实网络用例另需 `TOO_TEST_REAL_DOWNLOAD=1`，且标记
//! `#[ignore]`，避免 CI 的 `--include-ignored` 依赖外网。

use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

use super::core::{self, CoreError, ParsedLine};
use super::models::{self, DownloadPlan, LocalModelItem, ModelKind};

/// 每 1 GiB 的字节数（与上游 `size()` / `planDownloads()` 同一口径）。
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
/// 窗口启动子进程不弹控制台（等价 `windowsHide: true`）。
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 进度通知（设置屏传入 `egui::Context::request_repaint`，跨线程安全）。
pub type Notify = Arc<dyn Fn() + Send + Sync>;

// ---------------------------------------------------------------------------
// 进度事件（contract）
// ---------------------------------------------------------------------------

/// too-core `download` 进度阶段（`native/too-core/README.md` §1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProgressPhase {
    /// `downloading`：正在接收字节（含多镜像重试/断点续传）。
    #[default]
    Downloading,
    /// `verifying`：正在校验大小与 SHA-256。
    Verifying,
    /// `moving`：校验通过后把 `.partial` 改名为目标文件。
    Moving,
}

impl ProgressPhase {
    fn parse(value: &str) -> Self {
        match value {
            "verifying" => Self::Verifying,
            "moving" => Self::Moving,
            _ => Self::Downloading,
        }
    }
}

/// 一条 `{"progress":{…}}` 事件（只取本层展示需要的字段）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DownloadProgress {
    /// 阶段。
    pub phase: ProgressPhase,
    /// 已下载字节。
    pub completed_bytes: u64,
    /// 当前项总字节（核心回填）。
    pub total_bytes: u64,
    /// 平滑后的速度（字节/秒，核心约 300 ms 一条）。
    pub bytes_per_second: u64,
}

/// 解析 `progress` 对象（宽松：缺字段按 0 / `downloading`，非数字忽略）。
pub fn parse_progress(value: &Value) -> DownloadProgress {
    let phase = value
        .get("phase")
        .and_then(Value::as_str)
        .map(ProgressPhase::parse)
        .unwrap_or_default();
    DownloadProgress {
        phase,
        completed_bytes: number(value.get("completedBytes")),
        total_bytes: number(value.get("totalBytes")),
        bytes_per_second: number(value.get("bytesPerSecond")),
    }
}

/// serde_json 数字 → u64（整数直接取；浮点截断；负数/缺失为 0）。
fn number(value: Option<&Value>) -> u64 {
    match value {
        Some(value) => value
            .as_u64()
            .or_else(|| value.as_f64().map(|raw| raw.max(0.0) as u64))
            .unwrap_or(0),
        None => 0,
    }
}

// ---------------------------------------------------------------------------
// 计划
// ---------------------------------------------------------------------------

/// 一次下载计划：推荐项 + 逐文件大小/磁盘余量（`models::plan_downloads` 的结果）。
#[derive(Debug, Clone, PartialEq)]
pub struct DownloadSeed {
    /// 模型根目录（`models/`）。
    pub models_dir: PathBuf,
    /// 推荐下载的文件（顺序即下载顺序）。
    pub items: Vec<LocalModelItem>,
    /// 与 [`items`](Self::items) 逐项对应的计划。
    pub plan: DownloadPlan,
}

/// 按「当前显存 + 已就绪类别」生成推荐计划（`recommendedDownloads` + `planDownloads`）。
///
/// `ready` 来自 [`models::Inventory::ready_kinds`]；显存取 too-core `hardware` 的
/// `vramGb`（拿不到按 0 处理，与上游 `hardware.vramGb ?? 0` 一致）。
pub fn plan_seed(models_dir: &Path, vram_gb: f64, ready: &[ModelKind]) -> DownloadSeed {
    let items = models::recommended_items(vram_gb, ready, models::catalog());
    let plan = models::plan_downloads(models_dir, &items);
    DownloadSeed {
        models_dir: models_dir.to_path_buf(),
        items,
        plan,
    }
}

/// 磁盘空间不足时的中文提示（逐字同 `tuling-chat.ts` 的 `tuling_download` 错误）。
pub fn disk_short_message(plan: &DownloadPlan) -> String {
    format!(
        "磁盘空间不够：还要 {}，模型所在磁盘只剩 {}。清出空间后再点「开始下载」",
        format_gb_one(plan.need_bytes),
        format_gb_one(plan.free_bytes.unwrap_or(0))
    )
}

/// 一位小数 GB（上游 `gb()`：`(n / 1024 ** 3).toFixed(1) + ' GB'`）。
fn format_gb_one(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / GIB)
}

// ---------------------------------------------------------------------------
// 文案格式化（逐条对应 `model-guide.tsx` 的 size / duration / downloadNames）
// ---------------------------------------------------------------------------

/// 文件大小：≥1 GiB → 一位小数 GB；否则整数 MB（最小 1 MB）。
pub fn format_size(bytes: u64) -> String {
    let mib = 1024.0 * 1024.0;
    if bytes as f64 >= GIB {
        format!("{:.1} GB", bytes as f64 / GIB)
    } else {
        format!("{} MB", ((bytes as f64) / mib).round().max(1.0) as u64)
    }
}

/// 下载速度：按量级显示 GB/s / MB/s / KB/s（上游没有速度文案，本层补齐）。
pub fn format_speed(bytes_per_second: u64) -> String {
    let mib = 1024.0 * 1024.0;
    if bytes_per_second as f64 >= GIB {
        format!("{:.1} GB/s", bytes_per_second as f64 / GIB)
    } else if bytes_per_second as f64 >= mib {
        format!("{} MB/s", ((bytes_per_second as f64) / mib).round() as u64)
    } else if bytes_per_second >= 1024 {
        format!("{} KB/s", bytes_per_second / 1024)
    } else {
        format!("{bytes_per_second} B/s")
    }
}

/// 时长：<90 s「不到 2 分钟」；<90 min「约 N 分钟」；否则「约 X.X 小时」。
pub fn format_duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 90.0 {
        "不到 2 分钟".to_string()
    } else if seconds < 5400.0 {
        format!("约 {} 分钟", (seconds / 60.0).round() as u64)
    } else {
        format!("约 {:.1} 小时", seconds / 3600.0)
    }
}

/// 下载进度里的模型短名（`downloadNames`；vad/wake 理论上不会进推荐列表）。
pub fn short_name(kind: ModelKind) -> &'static str {
    match kind {
        ModelKind::Llm => "对话",
        ModelKind::Asr => "听懂你说话",
        ModelKind::Tts => "TA 的声音",
        ModelKind::Voice => "备用声音",
        ModelKind::Image => "生图",
        ModelKind::Vad | ModelKind::Wake => "语音",
    }
}

/// 队列里出现的类别（按首次出现顺序去重）拼成上游的一行摘要。
pub fn kinds_summary(rows: &[DownloadRow]) -> String {
    let mut seen: Vec<ModelKind> = Vec::new();
    for row in rows {
        if !seen.contains(&row.kind) {
            seen.push(row.kind);
        }
    }
    seen.iter()
        .map(|kind| short_name(*kind))
        .collect::<Vec<_>>()
        .join("、")
}

// ---------------------------------------------------------------------------
// 错误文案（`downloadFailure`）
// ---------------------------------------------------------------------------

/// 把一个 too-core 失败翻译成第一次使用的人能照着做的中文（逐条同上游）。
pub fn download_failure(error: &CoreError, item: &LocalModelItem) -> String {
    let text = &error.message;
    if error.code == "disk_full" || text.contains("磁盘空间") || text.contains("ENOSPC") {
        return "磁盘空间不够，清出空间后点「继续下载」".to_string();
    }
    // 缺少组件是安装损坏，重试下载修不好，不能落进「解压」分支。
    if mentions_missing_component(text) {
        return "应用缺少必需的组件，这一项没能装好，请重新安装应用后再试".to_string();
    }
    if text.contains("解压") || text.contains("压缩包") || text.contains("认不出") {
        return "下载好了但没能解压，点「重试」重新下载这一项".to_string();
    }
    // 只有官方 GitHub release 的项（上游 R048「C 只放 GitHub」）：说清楚，打字聊天不受影响。
    if !item.urls.is_empty()
        && item
            .urls
            .iter()
            .all(|url| host_of(url).ends_with("github.com"))
    {
        let what = match item.kind {
            ModelKind::Asr => "语音识别",
            ModelKind::Voice => "备用声音",
            _ => "这一项",
        };
        return format!("{what}暂时下不了（连不上 GitHub），可以先打字聊天；网络好了点「重试」");
    }
    "网络断了或太慢，已下的部分会保留，点「重试」接着下".to_string()
}

/// `缺少[^，。]{0,6}组件` / `组件[^，。]{0,6}(缺失|不全|损坏)` 的等价判定。
fn mentions_missing_component(text: &str) -> bool {
    text.contains("组件")
        && ["缺少", "缺失", "不全", "损坏"]
            .iter()
            .any(|word| text.contains(word))
}

/// URL 的 hostname（只处理契约里的 `https://host/...`，不引第三方解析）。
fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split('/').next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or(authority);
    host.split(':').next().unwrap_or(host).to_ascii_lowercase()
}

// ---------------------------------------------------------------------------
// 导入（too-core `import`）
// ---------------------------------------------------------------------------

/// 导入结果（`{"imported":[{name,kind}],"skipped":[{name,reason}]}`）。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
pub struct ImportResult {
    /// 已放好的文件。
    #[serde(default)]
    pub imported: Vec<ImportedEntry>,
    /// 跳过/失败的文件。
    #[serde(default)]
    pub skipped: Vec<SkippedEntry>,
}

/// 一个已导入项。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ImportedEntry {
    /// 文件名。
    pub name: String,
    /// 归入的类别（`llm`/`asr`/…）。
    #[serde(default)]
    pub kind: String,
}

/// 一个被跳过的项。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SkippedEntry {
    /// 文件名。
    pub name: String,
    /// 面向用户的中文原因（too-core 已本地化）。
    #[serde(default)]
    pub reason: String,
}

/// 一条导入进度（`{"name","stage","progress"}`）。
#[derive(Debug, Clone, PartialEq)]
pub struct ImportProgress {
    /// 文件名。
    pub name: String,
    /// 阶段文案（如「正在解压：对话模型」）。
    pub stage: String,
    /// 0..1。
    pub progress: f64,
}

/// 解析 import 的进度对象；缺字段时返回 `None`（不打断导入）。
pub fn parse_import_progress(value: &Value) -> Option<ImportProgress> {
    let name = value.get("name").and_then(Value::as_str)?.to_string();
    let stage = value
        .get("stage")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let progress = value
        .get("progress")
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);
    Some(ImportProgress {
        name,
        stage,
        progress,
    })
}

/// 解析 import 的最终 `data`；结构不符按「底层核心没有返回结果」处理。
pub fn parse_import_result(data: &Value) -> Result<ImportResult, CoreError> {
    serde_json::from_value(data.clone())
        .map_err(|_| CoreError::new(core::CODE_CORE_NO_RESULT, core::MSG_CORE_NO_RESULT))
}

/// 导入结果摘要（逐字同 `model-guide.tsx` 的导入结果区）：
/// `已导入：a、b` / `未导入 x：reason`，多条用「；」连接。
pub fn import_summary(result: &ImportResult) -> Option<String> {
    let mut parts = Vec::new();
    if !result.imported.is_empty() {
        // 与上游 `new Set(...)` 一致：按首次出现顺序去重。
        let mut names: Vec<&str> = Vec::new();
        for entry in &result.imported {
            if !names.contains(&entry.name.as_str()) {
                names.push(&entry.name);
            }
        }
        parts.push(format!("已导入：{}", names.join("、")));
    }
    for skipped in &result.skipped {
        parts.push(format!("未导入 {}：{}", skipped.name, skipped.reason));
    }
    (!parts.is_empty()).then(|| parts.join("；"))
}

/// 用 rfd 选择模型文件（同步 API；调用方负责放到后台线程，避免卡住 UI）。
pub fn pick_model_files() -> Option<Vec<PathBuf>> {
    rfd::FileDialog::new()
        .set_title("选择下载好的模型文件")
        .add_filter("模型文件", &["gguf", "onnx", "bz2", "gz", "tgz", "zip"])
        .pick_files()
}

/// 调 too-core `import` 把用户选中的文件/压缩包放进 `models/`。
///
/// 与上游 `model-import` 同一路径：分类、解压、整目录替换、写 `selected.json` 都由
/// 核心负责；本层只转交进度与结果（`imported` / `skipped`）。
pub fn import_files<F>(
    paths: &[PathBuf],
    models_dir: &Path,
    mut progress: F,
    timeout: Duration,
) -> Result<ImportResult, CoreError>
where
    F: FnMut(ImportProgress),
{
    if paths.is_empty() {
        return Ok(ImportResult::default());
    }
    let mut args: Vec<String> = Vec::with_capacity(paths.len() * 2 + 2);
    for path in paths {
        args.push("--file".to_string());
        args.push(path.to_string_lossy().into_owned());
    }
    args.push("--models".to_string());
    args.push(models_dir.to_string_lossy().into_owned());
    let mut sink = |value: &Value| {
        if let Some(item) = parse_import_progress(value) {
            progress(item);
        }
    };
    let data = core::run("import", &args, &mut sink, timeout)?;
    parse_import_result(&data)
}

// ---------------------------------------------------------------------------
// 下载状态机（纯数据；单测注入假事件流）
// ---------------------------------------------------------------------------

/// 一键下载的整体阶段（设置屏进度区按它切换标题/按钮）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DownloadPhase {
    /// 参考图默认态，没有下载任务。
    #[default]
    Idle,
    /// 已生成队列，等待开始（「准备中 x / y」）。
    Planning,
    /// 正在逐项下载/校验/安装。
    Running,
    /// 用户暂停（子进程已终止，断点保留）。
    Paused,
    /// 至少一项失败（其余项继续跑完）。
    Failed,
    /// 全部完成（或计划为空：本地模型都装好了）。
    Done,
}

impl DownloadPhase {
    /// 是否正在跑（Planning 也算，防止重复点击）。
    pub fn is_active(self) -> bool {
        matches!(self, Self::Planning | Self::Running)
    }
}

/// 单项阶段（`LocalModelDownloads` 的 row.state）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowPhase {
    /// 排队中。
    Waiting,
    /// 正在下载（速度可能还是 0 = 正在连接）。
    Downloading,
    /// 正在校验大小/SHA-256。
    Verifying,
    /// 压缩包正在 import（解压/放入）。
    Installing,
    /// 已完成。
    Done,
    /// 失败（文案见 [`DownloadRow::message`]）。
    Failed,
}

/// 计划里的一项及其实时进度。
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
    /// 许可（与上游行数据一致，便于后续展示）。
    pub license: String,
    /// 首个下载源 hostname。
    pub source: String,
    /// 当前阶段。
    pub phase: RowPhase,
    /// 失败时的用户文案。
    pub message: Option<String>,
    /// import 阶段文案（「正在解压：…」「正在放入：…」）。
    pub stage: Option<String>,
}

/// 一键下载状态快照（设置屏每帧复制一份渲染）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadState {
    /// 整体阶段。
    pub phase: DownloadPhase,
    /// 逐文件队列。
    pub rows: Vec<DownloadRow>,
    /// 计划总字节。
    pub total_bytes: u64,
    /// 已下载/已就绪字节（逐项 `have` 之和）。
    pub completed_bytes: u64,
    /// 当前项速度（字节/秒）。
    pub bytes_per_second: u64,
    /// 当前项下标。
    pub current: Option<usize>,
    /// 第一条失败文案（失败态的进度行）。
    pub error: Option<String>,
    /// 计划文件数（「准备中 x / y」的 y）。
    pub planned_files: usize,
    /// 计划里已经完整就位的文件数（「准备中 x / y」的 x）。
    pub prepared_files: usize,
}

impl DownloadState {
    /// 空闲态（参考图默认态；绘制像素与接真实下载前完全一致）。
    pub fn idle() -> Self {
        Self {
            phase: DownloadPhase::Idle,
            rows: Vec::new(),
            total_bytes: 0,
            completed_bytes: 0,
            bytes_per_second: 0,
            current: None,
            error: None,
            planned_files: 0,
            prepared_files: 0,
        }
    }

    /// 由下载计划生成 Planning 态队列（含已有 `.partial` 字节）。
    pub fn from_plan(plan: &DownloadPlan) -> Self {
        let rows: Vec<DownloadRow> = plan
            .rows
            .iter()
            .map(|row| DownloadRow {
                id: row.id.clone(),
                kind: row.kind,
                file: row.file.clone(),
                bytes: row.bytes,
                have: row.have.min(row.bytes),
                license: row.license.clone(),
                source: row.source.clone(),
                phase: RowPhase::Waiting,
                message: None,
                stage: None,
            })
            .collect();
        let planned_files = rows.len();
        let prepared_files = rows.iter().filter(|row| row.have == row.bytes).count();
        let completed_bytes = rows.iter().map(|row| row.have).sum();
        Self {
            phase: DownloadPhase::Planning,
            rows,
            total_bytes: plan.total_bytes,
            completed_bytes,
            bytes_per_second: 0,
            current: None,
            error: None,
            planned_files,
            prepared_files,
        }
    }

    /// 计划阶段结束，开始执行。
    pub fn begin_running(&mut self) {
        self.phase = DownloadPhase::Running;
        self.error = None;
        self.bytes_per_second = 0;
        self.current = None;
    }

    /// 整体失败（磁盘不足等，未进入逐项下载）。
    pub fn fail_plan(&mut self, message: impl Into<String>) {
        self.phase = DownloadPhase::Failed;
        self.error = Some(message.into());
        self.bytes_per_second = 0;
        self.current = None;
    }

    /// 当前项开始下载。
    pub fn start_row(&mut self, index: usize) {
        if let Some(row) = self.rows.get_mut(index) {
            row.phase = RowPhase::Downloading;
            row.message = None;
            row.stage = None;
            self.current = Some(index);
            self.bytes_per_second = 0;
            self.phase = DownloadPhase::Running;
        }
        self.recompute();
    }

    /// 应用一条 `download` 进度事件。
    ///
    /// `verifying` / `moving` 的 `completedBytes` 是核心的**校验/改名进度**（从 0 重新计），
    /// 不是下载字节；进入这两个阶段说明 `.partial` 已完整，故把 `have` 记为满，
    /// 避免进度条从「已下载 7 MB」回落到 0。
    pub fn apply_progress(&mut self, index: usize, progress: &DownloadProgress) {
        let Some(row) = self.rows.get_mut(index) else {
            return;
        };
        match progress.phase {
            ProgressPhase::Downloading => {
                row.have = progress.completed_bytes.min(row.bytes);
                row.phase = RowPhase::Downloading;
                self.bytes_per_second = progress.bytes_per_second;
            }
            ProgressPhase::Verifying | ProgressPhase::Moving => {
                row.have = row.bytes;
                row.phase = RowPhase::Verifying;
                self.bytes_per_second = 0;
            }
        }
        self.current = Some(index);
        self.recompute();
    }

    /// 压缩包下载完成，进入 import 阶段。
    pub fn mark_installing(&mut self, index: usize, stage: impl Into<String>) {
        if let Some(row) = self.rows.get_mut(index) {
            row.have = row.bytes;
            row.phase = RowPhase::Installing;
            row.stage = Some(stage.into());
            self.current = Some(index);
        }
        self.recompute();
    }

    /// 更新 import 阶段文案。
    pub fn set_stage(&mut self, index: usize, stage: impl Into<String>) {
        if let Some(row) = self.rows.get_mut(index) {
            row.stage = Some(stage.into());
        }
    }

    /// 单项完成。
    pub fn mark_done(&mut self, index: usize) {
        if let Some(row) = self.rows.get_mut(index) {
            row.have = row.bytes;
            row.phase = RowPhase::Done;
            row.stage = None;
            row.message = None;
        }
        self.current = None;
        self.bytes_per_second = 0;
        self.recompute();
    }

    /// 单项失败（继续下一项）；`have` 保留断点字节。
    pub fn mark_failed(&mut self, index: usize, message: impl Into<String>, have: u64) {
        let message = message.into();
        if let Some(row) = self.rows.get_mut(index) {
            row.have = have.min(row.bytes);
            row.phase = RowPhase::Failed;
            row.message = Some(message.clone());
            row.stage = None;
        }
        if self.error.is_none() {
            self.error = Some(message);
        }
        self.current = None;
        self.bytes_per_second = 0;
        self.recompute();
    }

    /// 单项被暂停（断点保留，等待「继续下载」重新计划）。
    pub fn mark_paused(&mut self, index: usize, have: u64) {
        if let Some(row) = self.rows.get_mut(index) {
            row.have = have.min(row.bytes);
            row.phase = RowPhase::Waiting;
            row.stage = None;
        }
        self.current = None;
        self.bytes_per_second = 0;
        self.recompute();
    }

    /// 整轮结束：暂停 / 有失败 / 全部完成。
    pub fn finish(&mut self, cancelled: bool) {
        self.phase = if cancelled {
            DownloadPhase::Paused
        } else if self.rows.iter().any(|row| row.phase == RowPhase::Failed) {
            DownloadPhase::Failed
        } else {
            DownloadPhase::Done
        };
        if cancelled {
            for row in &mut self.rows {
                if matches!(
                    row.phase,
                    RowPhase::Downloading | RowPhase::Verifying | RowPhase::Installing
                ) {
                    row.phase = RowPhase::Waiting;
                }
                row.stage = None;
            }
        }
        if self.phase != DownloadPhase::Failed {
            self.error = None;
        }
        self.current = None;
        self.bytes_per_second = 0;
        self.recompute();
    }

    /// 重新汇总逐项 `have`。
    fn recompute(&mut self) {
        self.completed_bytes = self.rows.iter().map(|row| row.have.min(row.bytes)).sum();
        self.planned_files = self.rows.len();
        self.prepared_files = self.rows.iter().filter(|row| row.have == row.bytes).count();
    }

    /// 0..1 汇总进度（总字节为 0 时为 0）。
    pub fn ratio(&self) -> f32 {
        if self.total_bytes == 0 {
            return 0.0;
        }
        (self.completed_bytes as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32
    }

    /// 当前下载项。
    pub fn current_row(&self) -> Option<&DownloadRow> {
        self.current.and_then(|index| self.rows.get(index))
    }

    /// 已完成项数。
    pub fn done_files(&self) -> usize {
        self.rows
            .iter()
            .filter(|row| row.phase == RowPhase::Done)
            .count()
    }
}

// ---------------------------------------------------------------------------
// 执行器（后台线程 + 可取消子进程）
// ---------------------------------------------------------------------------

struct Shared {
    state: Mutex<DownloadState>,
    child: Mutex<Option<Child>>,
    cancel: AtomicBool,
    active: AtomicBool,
    notify: Mutex<Option<Notify>>,
}

/// 一键下载执行器（进程内单例由 [`downloads`] 提供；单测可各建各的）。
pub struct Downloader {
    shared: Arc<Shared>,
}

impl Default for Downloader {
    fn default() -> Self {
        Self::new()
    }
}

impl Downloader {
    /// 新建一个执行器（测试用；UI 走 [`downloads`] 单例）。
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(DownloadState::idle()),
                child: Mutex::new(None),
                cancel: AtomicBool::new(false),
                active: AtomicBool::new(false),
                notify: Mutex::new(None),
            }),
        }
    }

    /// 当前状态快照。
    pub fn state(&self) -> DownloadState {
        lock(&self.shared.state).clone()
    }

    /// 后台线程是否还在跑（含收尾）。
    pub fn active(&self) -> bool {
        self.shared.active.load(Ordering::SeqCst)
    }

    /// 启动一轮下载：立即进入 Planning，后台线程逐项执行。
    ///
    /// `notify` 在每个状态变化时调用（UI 请求重绘）；`finished` 在整轮结束时调用
    /// （设置屏用它重新扫描模型状态，0/7 → N/7）。
    pub fn start(
        &self,
        seed: DownloadSeed,
        notify: Notify,
        finished: Notify,
    ) -> Result<(), String> {
        if self.shared.active.swap(true, Ordering::SeqCst) {
            return Err("下载还在进行，请先暂停或等待完成".to_string());
        }
        {
            let mut state = lock(&self.shared.state);
            *state = DownloadState::from_plan(&seed.plan);
        }
        self.shared.cancel.store(false, Ordering::SeqCst);
        *lock(&self.shared.notify) = Some(notify);
        let shared = Arc::clone(&self.shared);
        let spawn = std::thread::Builder::new()
            .name("too-model-download".to_string())
            .spawn(move || run(shared, seed, finished));
        if let Err(error) = spawn {
            self.shared.active.store(false, Ordering::SeqCst);
            *lock(&self.shared.notify) = None;
            let mut state = lock(&self.shared.state);
            state.fail_plan("下载没能启动，请重试");
            return Err(format!("下载线程启动失败: {error}"));
        }
        Ok(())
    }

    /// 暂停：置取消标记并终止当前子进程；断点保留，状态由后台线程收尾为 Paused。
    pub fn pause(&self) {
        if !self.shared.active.load(Ordering::SeqCst) {
            return;
        }
        self.shared.cancel.store(true, Ordering::SeqCst);
        kill_child(&self.shared);
        notify(&self.shared);
    }

    /// 不在下载中时，把一条用户可读的提示显示到一键下载卡（例如「正在放入模型…」）。
    ///
    /// 与上游 `model-download` 的 `AppError` 行为一致：提示进红色错误行，按钮变「重试」。
    pub fn note_error(&self, message: impl Into<String>) {
        if self.shared.active.load(Ordering::SeqCst) {
            return;
        }
        {
            let mut state = lock(&self.shared.state);
            state.fail_plan(message);
        }
        notify(&self.shared);
    }
}

/// 进程内单例（设置屏「开始下载」）。
pub fn downloads() -> &'static Downloader {
    static DOWNLOADS: OnceLock<Downloader> = OnceLock::new();
    DOWNLOADS.get_or_init(Downloader::new)
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn notify(shared: &Shared) {
    let callback = lock(&shared.notify).clone();
    if let Some(callback) = callback {
        callback();
    }
}

fn mutate(shared: &Shared, change: impl FnOnce(&mut DownloadState)) {
    {
        let mut state = lock(&shared.state);
        change(&mut state);
    }
    notify(shared);
}

fn cancelled(shared: &Shared) -> bool {
    shared.cancel.load(Ordering::SeqCst)
}

fn kill_child(shared: &Shared) {
    if let Some(child) = lock(&shared.child).as_mut() {
        let _ = child.kill();
    }
}

/// 等待子进程退出；结果行已到但进程卡住时最多再等 3 s，然后强杀。
///
/// 先把手柄移出共享槽再等待：`pause()` 只做一次极短的加锁（不阻塞 UI）；取消标记
/// 在这里每 10 ms 检查一次（暂停发生在收尾窗口里也能落成 Paused）。
fn reap_child(shared: &Shared) {
    let taken = {
        let mut slot = lock(&shared.child);
        slot.take()
    };
    let Some(mut child) = taken else {
        return;
    };
    let grace = Instant::now() + Duration::from_secs(3);
    loop {
        if cancelled(shared) {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) if Instant::now() < grace => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        }
    }
}

/// 后台执行一整轮下载。
fn run(shared: Arc<Shared>, seed: DownloadSeed, finished: Notify) {
    let DownloadSeed {
        models_dir,
        items,
        plan,
    } = seed;
    if !plan.enough {
        let message = disk_short_message(&plan);
        mutate(&shared, |state| state.fail_plan(message));
        finish_round(&shared, finished);
        return;
    }
    if plan.rows.is_empty() {
        mutate(&shared, |state| state.finish(false));
        finish_round(&shared, finished);
        return;
    }
    if items.len() != plan.rows.len() {
        mutate(&shared, |state| state.fail_plan("下载计划不完整，请重试"));
        finish_round(&shared, finished);
        return;
    }

    mutate(&shared, DownloadState::begin_running);
    for (index, item) in items.iter().enumerate() {
        if cancelled(&shared) {
            break;
        }
        let target = models::download_target(&models_dir, item);
        mutate(&shared, |state| state.start_row(index));
        let outcome = download_one(&shared, index, item, &target);
        match outcome {
            ItemOutcome::Cancelled => {
                let have = have_on_disk(&target, item.bytes);
                mutate(&shared, |state| state.mark_paused(index, have));
                break;
            }
            ItemOutcome::Failed(error) => {
                let message = download_failure(&error, item);
                let have = have_on_disk(&target, item.bytes);
                mutate(&shared, |state| state.mark_failed(index, message, have));
                continue;
            }
            ItemOutcome::Succeeded(_) => {}
        }

        if item.archive {
            mutate(&shared, |state| {
                state.mark_installing(index, "正在解压…");
            });
            match run_import(&shared, index, &target, &models_dir) {
                ItemOutcome::Succeeded(_) => {
                    let _ = fs::remove_file(&target);
                    mutate(&shared, |state| state.mark_done(index));
                }
                ItemOutcome::Cancelled => {
                    let have = have_on_disk(&target, item.bytes);
                    mutate(&shared, |state| state.mark_paused(index, have));
                    break;
                }
                ItemOutcome::Failed(error) => {
                    let message = download_failure(&error, item);
                    mutate(&shared, |state| {
                        state.mark_failed(index, message, item.bytes)
                    });
                }
            }
        } else if item.kind == ModelKind::Llm {
            match select_llm(&models_dir, &item.file) {
                Ok(()) => mutate(&shared, |state| state.mark_done(index)),
                Err(_) => mutate(&shared, |state| {
                    state.mark_failed(
                        index,
                        "模型已下载，但没能设为当前使用的模型，请重试",
                        item.bytes,
                    );
                }),
            }
        } else {
            mutate(&shared, |state| state.mark_done(index));
        }
    }

    let was_cancelled = cancelled(&shared);
    mutate(&shared, |state| state.finish(was_cancelled));
    finish_round(&shared, finished);
}

/// 收尾：放开 active（此后可开新一轮），通知末态，再调用业务回调（重扫模型状态）。
///
/// **不清 `notify`**：`finished` 回调可能耗时（too-core hardware + 目录扫描），
/// 期间用户若已点「继续下载」，本轮不应把新一轮注册的回调清掉。
fn finish_round(shared: &Shared, finished: Notify) {
    shared.active.store(false, Ordering::SeqCst);
    notify(shared);
    finished();
}

/// 下载单个文件的 NDJSON 子进程。
fn download_one(
    shared: &Shared,
    index: usize,
    item: &LocalModelItem,
    target: &Path,
) -> ItemOutcome {
    if item.urls.is_empty() {
        return ItemOutcome::Failed(CoreError::new(
            "bad_args",
            "没有可用的下载地址，请重新安装应用后再试",
        ));
    }
    let mut args: Vec<OsString> = vec![
        "--out".into(),
        target.as_os_str().to_os_string(),
        "--bytes".into(),
        item.bytes.to_string().into(),
        "--sha256".into(),
        item.sha256.clone().into(),
    ];
    for url in &item.urls {
        args.push("--url".into());
        args.push(url.clone().into());
    }
    run_core_stream(shared, "download", &args, |value| {
        let progress = parse_progress(value);
        mutate(shared, |state| state.apply_progress(index, &progress));
    })
}

/// 下载完成后调用 `too-core import`，把压缩包放进 `models/<kind>/`。
fn run_import(shared: &Shared, index: usize, target: &Path, models_dir: &Path) -> ItemOutcome {
    let args: Vec<OsString> = vec![
        "--file".into(),
        target.as_os_str().to_os_string(),
        "--models".into(),
        models_dir.as_os_str().to_os_string(),
    ];
    let outcome = run_core_stream(shared, "import", &args, |value| {
        if let Some(progress) = parse_import_progress(value) {
            mutate(shared, |state| state.set_stage(index, progress.stage));
        }
    });
    let ItemOutcome::Succeeded(data) = outcome else {
        return outcome;
    };
    let result = match parse_import_result(&data) {
        Ok(result) => result,
        Err(error) => return ItemOutcome::Failed(error),
    };
    if result.imported.is_empty() {
        let reason = result
            .skipped
            .first()
            .map(|entry| entry.reason.clone())
            .unwrap_or_default();
        return ItemOutcome::Failed(CoreError::new(
            "import_failed",
            format!("解压没有成功：{reason}"),
        ));
    }
    ItemOutcome::Succeeded(Value::Null)
}

/// 子进程结果：成功 / 业务失败 / 被取消。
enum ItemOutcome {
    Succeeded(Value),
    Failed(CoreError),
    Cancelled,
}

/// 跑一个 too-core 子命令：逐行解析 NDJSON，进度回调实时更新状态；可被 [`Downloader::pause`]
/// 跨线程终止（子进程句柄放在共享槽里）。
fn run_core_stream(
    shared: &Shared,
    op: &str,
    args: &[OsString],
    mut progress: impl FnMut(&Value),
) -> ItemOutcome {
    // 测试默认不启动真实子进程（安全软件的行为引擎会把「测试二进制拉起子进程」当成投放器特征）。
    #[cfg(test)]
    if std::env::var_os("TOO_TEST_SPAWN_CORE").is_none() {
        return ItemOutcome::Failed(CoreError::new(
            core::CODE_CORE_MISSING,
            core::MSG_CORE_MISSING,
        ));
    }
    let Some(exe) = core::core_path() else {
        return ItemOutcome::Failed(CoreError::new(
            core::CODE_CORE_MISSING,
            core::MSG_CORE_MISSING,
        ));
    };
    let mut command = Command::new(&exe);
    command
        .arg(op)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for arg in args {
        command.arg(arg);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(_) => {
            return ItemOutcome::Failed(CoreError::new(
                core::CODE_CORE_MISSING,
                core::MSG_CORE_MISSING,
            ))
        }
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return ItemOutcome::Failed(CoreError::new(
            core::CODE_CORE_NO_RESULT,
            core::MSG_CORE_NO_RESULT,
        ));
    };
    *lock(&shared.child) = Some(child);
    if cancelled(shared) {
        kill_child(shared);
    }

    let mut outcome: Option<Result<Value, CoreError>> = None;
    for line in BufReader::new(stdout).lines() {
        if cancelled(shared) {
            break;
        }
        let Ok(line) = line else {
            break;
        };
        match core::parse_line(&line) {
            Some(ParsedLine::Progress(value)) => progress(&value),
            Some(ParsedLine::Success {
                op: result_op,
                data,
            }) => {
                outcome = Some(match result_op {
                    Some(result_op) if result_op != op => Err(CoreError::new(
                        core::CODE_CORE_NO_RESULT,
                        core::MSG_CORE_NO_RESULT,
                    )),
                    _ => Ok(data),
                });
                break;
            }
            Some(ParsedLine::Failure { error, .. }) => {
                outcome = Some(Err(error));
                break;
            }
            None => {}
        }
    }
    let was_cancelled = cancelled(shared);
    if was_cancelled {
        kill_child(shared);
    }
    reap_child(shared);
    let was_cancelled = was_cancelled || cancelled(shared);
    if was_cancelled {
        return ItemOutcome::Cancelled;
    }
    match outcome {
        Some(Ok(data)) => ItemOutcome::Succeeded(data),
        Some(Err(error)) => ItemOutcome::Failed(error),
        None => ItemOutcome::Failed(CoreError::new(
            core::CODE_CORE_NO_RESULT,
            core::MSG_CORE_NO_RESULT,
        )),
    }
}

/// 本地已有字节：完整目标文件算全部，否则用 `<目标>.partial` 的续传进度。
fn have_on_disk(target: &Path, bytes: u64) -> u64 {
    if fs::metadata(target)
        .map(|meta| meta.is_file() && meta.len() == bytes)
        .unwrap_or(false)
    {
        return bytes;
    }
    let mut partial = target.as_os_str().to_os_string();
    partial.push(".partial");
    fs::metadata(PathBuf::from(partial))
        .map(|meta| meta.len().min(bytes))
        .unwrap_or(0)
}

/// 对话模型下载完成后写 `models/llm/selected.json`（`{"file":"<名称>"}`）。
fn select_llm(models_dir: &Path, file: &str) -> std::io::Result<()> {
    let path = models::selected_path(models_dir);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let body = serde_json::json!({ "file": file }).to_string();
    fs::write(path, body)
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "download-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, AtomicOrdering::Relaxed)
            ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_item(id: &str, kind: ModelKind, bytes: u64) -> LocalModelItem {
        LocalModelItem {
            id: id.to_string(),
            kind,
            file: format!("{id}.bin"),
            bytes,
            sha256: "a".repeat(64),
            license: "MIT".to_string(),
            urls: vec!["https://example.com/file".to_string()],
            archive: false,
            min_vram_gb: None,
        }
    }

    fn seed(models_dir: &Path, items: Vec<LocalModelItem>) -> DownloadSeed {
        let plan = models::plan_downloads(models_dir, &items);
        DownloadSeed {
            models_dir: models_dir.to_path_buf(),
            items,
            plan,
        }
    }

    fn noop() -> Notify {
        Arc::new(|| {})
    }

    #[test]
    fn format_helpers_match_upstream_wording() {
        assert_eq!(format_size(21_545_024_048), "20.1 GB");
        assert_eq!(format_size(1_317_656_544), "1.2 GB");
        assert_eq!(format_size(167_006_755), "159 MB");
        assert_eq!(format_size(0), "1 MB");
        assert_eq!(format_duration(0.0), "不到 2 分钟");
        assert_eq!(format_duration(89.0), "不到 2 分钟");
        assert_eq!(format_duration(120.0), "约 2 分钟");
        assert_eq!(format_duration(5399.0), "约 90 分钟");
        assert_eq!(format_duration(5400.0), "约 1.5 小时");
        assert!(!format_duration(f64::INFINITY).is_empty());
        assert_eq!(format_speed(0), "0 B/s");
        assert_eq!(format_speed(900), "900 B/s");
        assert_eq!(format_speed(2048), "2 KB/s");
        assert_eq!(format_speed(10 * 1024 * 1024), "10 MB/s");
        assert_eq!(format_speed(3 * 1024 * 1024 * 1024), "3.0 GB/s");
        assert_eq!(short_name(ModelKind::Llm), "对话");
        assert_eq!(short_name(ModelKind::Asr), "听懂你说话");
        assert_eq!(short_name(ModelKind::Tts), "TA 的声音");
        assert_eq!(short_name(ModelKind::Voice), "备用声音");
        assert_eq!(short_name(ModelKind::Image), "生图");
    }

    #[test]
    fn progress_parser_reads_contract_fields_and_tolerates_missing() {
        let parsed = parse_progress(&serde_json::json!({
            "phase": "downloading",
            "completedBytes": 42,
            "totalBytes": 100,
            "bytesPerSecond": 7
        }));
        assert_eq!(
            parsed,
            DownloadProgress {
                phase: ProgressPhase::Downloading,
                completed_bytes: 42,
                total_bytes: 100,
                bytes_per_second: 7,
            }
        );
        assert_eq!(
            parse_progress(&serde_json::json!({"phase": "verifying", "completedBytes": 100})),
            DownloadProgress {
                phase: ProgressPhase::Verifying,
                completed_bytes: 100,
                total_bytes: 0,
                bytes_per_second: 0,
            }
        );
        assert_eq!(
            parse_progress(&serde_json::json!({"phase": "moving"})).phase,
            ProgressPhase::Moving
        );
        assert_eq!(
            parse_progress(&serde_json::json!({"bytesPerSecond": 1.9})).bytes_per_second,
            1
        );
        assert_eq!(
            parse_progress(&serde_json::json!({})),
            DownloadProgress::default()
        );
    }

    #[test]
    fn plan_seed_uses_recommended_tiers_and_disk_formula() {
        let root = temp_dir("plan");
        let seed = plan_seed(&root, 15.7, &[]);
        assert_eq!(seed.plan.rows.len(), 8, "参考机推荐 8 个文件");
        assert_eq!(
            seed.plan.rows.iter().map(|row| row.bytes).sum::<u64>(),
            21_545_024_048,
            "参考机一键下载总量（20.1 GB）"
        );
        assert!(seed
            .items
            .iter()
            .any(|item| item.id == "llm-9b" && item.kind == ModelKind::Llm));
        assert!(!seed.items.iter().any(|item| item.id == "voice"));
        // 已就绪的类别会被排除。
        let ready = plan_seed(&root, 15.7, &[ModelKind::Llm, ModelKind::Asr]);
        assert!(!ready.items.iter().any(|item| item.kind == ModelKind::Llm));
        assert!(!ready.items.iter().any(|item| item.kind == ModelKind::Asr));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn state_machine_applies_fake_progress_events() {
        let root = temp_dir("state");
        let items = vec![
            test_item("llm", ModelKind::Llm, 100),
            test_item("tts", ModelKind::Tts, 200),
        ];
        let seed = seed(&root, items);
        let mut state = DownloadState::from_plan(&seed.plan);
        assert_eq!(state.phase, DownloadPhase::Planning);
        assert_eq!((state.planned_files, state.prepared_files), (2, 0));
        assert_eq!((state.total_bytes, state.completed_bytes), (300, 0));

        state.begin_running();
        assert_eq!(state.phase, DownloadPhase::Running);

        state.start_row(0);
        assert_eq!(state.current, Some(0));
        state.apply_progress(
            0,
            &DownloadProgress {
                phase: ProgressPhase::Downloading,
                completed_bytes: 40,
                total_bytes: 100,
                bytes_per_second: 10,
            },
        );
        assert_eq!(state.completed_bytes, 40);
        assert_eq!(state.bytes_per_second, 10);
        assert!((state.ratio() - 40.0 / 300.0).abs() < 1e-6);
        assert_eq!(
            state.current_row().map(|row| row.phase),
            Some(RowPhase::Downloading)
        );

        state.apply_progress(
            0,
            &DownloadProgress {
                phase: ProgressPhase::Verifying,
                completed_bytes: 0,
                total_bytes: 100,
                bytes_per_second: 999,
            },
        );
        assert_eq!(
            state.current_row().map(|row| row.phase),
            Some(RowPhase::Verifying)
        );
        assert_eq!(
            state.current_row().map(|row| row.have),
            Some(100),
            "进入校验说明断点已完整，进度不能回落到 0"
        );
        assert_eq!(state.bytes_per_second, 0, "校验阶段不显示下载速度");
        state.mark_done(0);
        assert_eq!(state.done_files(), 1);
        assert_eq!(state.completed_bytes, 100);
        assert_eq!(state.current, None);

        state.start_row(1);
        state.apply_progress(
            1,
            &DownloadProgress {
                phase: ProgressPhase::Downloading,
                completed_bytes: 50,
                total_bytes: 200,
                bytes_per_second: 20,
            },
        );
        state.mark_failed(1, "网络断了或太慢，已下的部分会保留，点「重试」接着下", 50);
        assert_eq!(
            state.error.as_deref(),
            Some("网络断了或太慢，已下的部分会保留，点「重试」接着下")
        );
        state.finish(false);
        assert_eq!(state.phase, DownloadPhase::Failed);
        assert_eq!(state.completed_bytes, 150);
        assert_eq!(state.current, None);
        assert_eq!(state.bytes_per_second, 0);
        assert_eq!(state.rows[0].phase, RowPhase::Done);
        assert_eq!(state.rows[1].phase, RowPhase::Failed);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn state_counts_partial_files_and_pauses_cleanly() {
        let root = temp_dir("partial");
        let item = test_item("llm", ModelKind::Llm, 100);
        fs::create_dir_all(root.join("llm")).unwrap();
        fs::write(root.join("llm/llm.bin.partial"), &[0u8; 40][..]).unwrap();
        let seed = seed(&root, vec![item]);
        let mut state = DownloadState::from_plan(&seed.plan);
        assert_eq!(state.completed_bytes, 40, ".partial 计入已下载");
        assert_eq!(state.prepared_files, 0);

        state.begin_running();
        state.start_row(0);
        state.apply_progress(
            0,
            &DownloadProgress {
                phase: ProgressPhase::Downloading,
                completed_bytes: 70,
                total_bytes: 100,
                bytes_per_second: 5,
            },
        );
        state.mark_paused(0, 70);
        state.finish(true);
        assert_eq!(state.phase, DownloadPhase::Paused);
        assert_eq!(state.rows[0].phase, RowPhase::Waiting);
        assert_eq!(state.completed_bytes, 70);
        assert_eq!(state.bytes_per_second, 0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn state_marks_installing_stage_and_done() {
        let root = temp_dir("install");
        let archive = LocalModelItem {
            archive: true,
            ..test_item("asr", ModelKind::Asr, 100)
        };
        let mut state = DownloadState::from_plan(&seed(&root, vec![archive]).plan);
        state.begin_running();
        state.start_row(0);
        state.apply_progress(
            0,
            &DownloadProgress {
                phase: ProgressPhase::Moving,
                completed_bytes: 100,
                total_bytes: 100,
                bytes_per_second: 0,
            },
        );
        state.mark_installing(0, "正在解压…");
        assert_eq!(state.rows[0].phase, RowPhase::Installing);
        state.set_stage(0, "正在放入：语音识别");
        assert_eq!(state.rows[0].stage.as_deref(), Some("正在放入：语音识别"));
        assert_eq!(state.completed_bytes, 100);
        state.mark_done(0);
        assert_eq!(state.phase, DownloadPhase::Running);
        state.finish(false);
        assert_eq!(state.phase, DownloadPhase::Done);
        assert_eq!(state.rows[0].stage, None);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failure_messages_match_upstream() {
        let asr = LocalModelItem {
            kind: ModelKind::Asr,
            urls: vec!["https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models".into()],
            ..test_item("asr", ModelKind::Asr, 10)
        };
        let normal = test_item("llm", ModelKind::Llm, 10);
        let case =
            |code: &str, message: &str| download_failure(&CoreError::new(code, message), &normal);
        assert_eq!(
            case("disk_full", "磁盘空间不够"),
            "磁盘空间不够，清出空间后点「继续下载」"
        );
        assert_eq!(
            case("core_missing", core::MSG_CORE_MISSING),
            "应用缺少必需的组件，这一项没能装好，请重新安装应用后再试"
        );
        assert_eq!(
            case("bad_archive", "压缩包已损坏或格式不支持"),
            "下载好了但没能解压，点「重试」重新下载这一项"
        );
        assert_eq!(
            case("checksum_mismatch", "文件校验不一致"),
            "网络断了或太慢，已下的部分会保留，点「重试」接着下"
        );
        assert_eq!(
            download_failure(&CoreError::new("download_failed", "下载失败"), &asr),
            "语音识别暂时下不了（连不上 GitHub），可以先打字聊天；网络好了点「重试」"
        );
    }

    #[test]
    fn disk_short_message_uses_one_decimal_gb() {
        let plan = DownloadPlan {
            rows: Vec::new(),
            total_bytes: 0,
            remaining_bytes: 0,
            need_bytes: 2 * 1024 * 1024 * 1024,
            free_bytes: Some(1024 * 1024 * 1024),
            enough: false,
            folder: PathBuf::from("C:/"),
        };
        assert_eq!(
            disk_short_message(&plan),
            "磁盘空间不够：还要 2.0 GB，模型所在磁盘只剩 1.0 GB。清出空间后再点「开始下载」"
        );
    }

    #[test]
    fn import_result_parses_and_summarizes_like_upstream() {
        let data = serde_json::json!({
            "imported": [
                {"name": "model.gguf", "kind": "llm"},
                {"name": "model.gguf", "kind": "llm"}
            ],
            "skipped": [
                {"name": "mmproj-x.gguf", "reason": "这是图片理解用的附加文件，聊天不需要"}
            ]
        });
        let result = parse_import_result(&data).expect("合法结果");
        assert_eq!(result.imported.len(), 2);
        assert_eq!(
            import_summary(&result).as_deref(),
            Some("已导入：model.gguf；未导入 mmproj-x.gguf：这是图片理解用的附加文件，聊天不需要")
        );
        assert_eq!(
            parse_import_result(&serde_json::json!({"bad": 1})),
            Ok(ImportResult::default())
        );
    }

    #[test]
    fn import_progress_parser_is_tolerant() {
        let progress = parse_import_progress(&serde_json::json!({
            "name": "a.tar.bz2",
            "stage": "正在解压：语音识别",
            "progress": 0.5
        }))
        .expect("进度");
        assert_eq!(progress.name, "a.tar.bz2");
        assert_eq!(progress.stage, "正在解压：语音识别");
        assert!((progress.progress - 0.5).abs() < 1e-9);
        assert!(parse_import_progress(&serde_json::json!({"stage": "x"})).is_none());
    }

    #[test]
    fn select_llm_writes_selected_json() {
        let root = temp_dir("select");
        select_llm(&root, "Qwen3.5-9B-Q4_K_M.gguf").expect("写 selected.json");
        let raw = fs::read_to_string(models::selected_path(&root)).unwrap();
        let value: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(value["file"], "Qwen3.5-9B-Q4_K_M.gguf");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn downloader_without_core_fails_and_pause_is_safe_when_idle() {
        // 本用例依赖「测试默认不 spawn」守卫；显式开启真实子进程时跳过，避免真发网络请求。
        if std::env::var_os("TOO_TEST_SPAWN_CORE").is_some() {
            eprintln!("[skip] TOO_TEST_SPAWN_CORE 已设置，跳过无核心回归用例");
            return;
        }
        let root = temp_dir("no-core");
        let downloader = Downloader::new();
        downloader.pause(); // 空闲态暂停必须是空操作
        assert!(!downloader.active());
        downloader
            .start(
                seed(&root, vec![test_item("llm", ModelKind::Llm, 10)]),
                noop(),
                noop(),
            )
            .expect("首轮可以启动");
        let deadline = Instant::now() + Duration::from_secs(10);
        while downloader.active() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!downloader.active(), "测试守卫会让子进程立即失败并收尾");
        let state = downloader.state();
        assert_eq!(state.phase, DownloadPhase::Failed, "{state:?}");
        assert!(
            state
                .error
                .as_deref()
                .is_some_and(|text| text.contains("组件")),
            "core_missing 应映射到安装损坏文案: {state:?}"
        );
        // 导入互斥等提示复用同一红色错误行。
        downloader.note_error("正在放入模型，请等这一批完成");
        let state = downloader.state();
        assert_eq!(state.phase, DownloadPhase::Failed);
        assert_eq!(state.error.as_deref(), Some("正在放入模型，请等这一批完成"));
        let _ = fs::remove_dir_all(root);
    }

    // ---- 真实链路（默认不跑；需显式开关 + 网络）----

    fn real_gate() -> bool {
        if std::env::var_os("TOO_TEST_REAL_DOWNLOAD").is_none() {
            eprintln!("[skip] 真实下载用例需要 TOO_TEST_REAL_DOWNLOAD=1");
            return false;
        }
        std::env::set_var("TOO_TEST_SPAWN_CORE", "1");
        if core::core_path().is_none() {
            eprintln!("[skip] 找不到 too-core.exe（先构建 native/too-core）");
            return false;
        }
        true
    }

    fn real_item(sha256: &str) -> LocalModelItem {
        LocalModelItem {
            id: "real-readme".to_string(),
            // 用 asr（「目录里有非空文件即就绪」）验证「下载完成 → 扫描就绪」的真实变化；
            // 对话模型需要 ≥1 GiB 的 GGUF 魔数文件，不适合做小样本。
            kind: ModelKind::Asr,
            file: "rust-readme.bin".to_string(),
            bytes: 10_671,
            sha256: sha256.to_string(),
            license: "MIT".to_string(),
            urls: vec![
                "https://raw.githubusercontent.com/rust-lang/rust/1.75.0/README.md".to_string(),
            ],
            archive: false,
            min_vram_gb: None,
        }
    }

    const REAL_SHA: &str = "94b2bd7adc9a0d4166c0fa9fd1131ee1d16fcdc1e352c0f3542b9edd9782a1b5";

    fn wait_terminal(downloader: &Downloader, seconds: u64) -> DownloadState {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        loop {
            let state = downloader.state();
            if matches!(
                state.phase,
                DownloadPhase::Done | DownloadPhase::Failed | DownloadPhase::Paused
            ) {
                return state;
            }
            if Instant::now() >= deadline {
                panic!("等待下载结束超时: {state:?}");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn partial_path(target: &Path) -> PathBuf {
        let mut partial = target.as_os_str().to_os_string();
        partial.push(".partial");
        PathBuf::from(partial)
    }

    fn sha256_file(path: &Path) -> String {
        use sha2::{Digest, Sha256};
        let mut file = fs::File::open(path).expect("打开下载文件");
        let mut hasher = Sha256::new();
        std::io::copy(&mut file, &mut hasher).expect("计算 SHA-256");
        format!("{:x}", hasher.finalize())
    }

    #[test]
    #[ignore = "真实 too-core import 子进程（无网络）；本地有 too-core.exe 时运行"]
    fn real_import_places_vad_and_reports_skips() {
        std::env::set_var("TOO_TEST_SPAWN_CORE", "1");
        if core::core_path().is_none() {
            eprintln!("[skip] 找不到 too-core.exe（先构建 native/too-core）");
            return;
        }
        let root = temp_dir("real-import");
        let source = root.join("silero_vad.onnx");
        fs::write(&source, b"onnx").unwrap();
        let models_dir = root.join("models");
        let mut stages = Vec::new();
        let result = import_files(
            std::slice::from_ref(&source),
            &models_dir,
            |progress| stages.push(progress.stage),
            Duration::from_secs(120),
        )
        .expect("import 应返回结果行");
        assert!(
            result
                .imported
                .iter()
                .any(|entry| entry.kind == "vad" && entry.name == "silero_vad.onnx"),
            "{result:?}"
        );
        assert!(models_dir.join("vad/silero_vad.onnx").is_file());
        assert!(!stages.is_empty(), "import 应给出阶段文案");
        assert!(import_summary(&result)
            .as_deref()
            .is_some_and(|text| text.contains("已导入：silero_vad.onnx")));

        // 不存在的文件只进 skipped（上游显示「未导入 …：…」），不 panic。
        let missing = import_files(
            &[root.join("missing.onnx")],
            &models_dir,
            |_| {},
            Duration::from_secs(60),
        )
        .expect("单条失败仍是结果行");
        assert!(missing.imported.is_empty());
        assert!(!missing.skipped.is_empty());
        assert!(import_summary(&missing)
            .as_deref()
            .is_some_and(|text| text.starts_with("未导入 missing.onnx：")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[ignore = "真实网络下载；设 TOO_TEST_REAL_DOWNLOAD=1 且已有 too-core.exe 时运行"]
    fn real_download_resumes_partial_verifies_and_retries_checksum() {
        if !real_gate() {
            return;
        }
        let root = temp_dir("real");
        let item = real_item(REAL_SHA);
        let target = models::download_target(&root, &item);

        // 1) 首次完整下载 + SHA-256 校验。
        let downloader = Downloader::new();
        downloader
            .start(seed(&root, vec![item.clone()]), noop(), noop())
            .unwrap();
        let state = wait_terminal(&downloader, 120);
        assert_eq!(state.phase, DownloadPhase::Done, "{state:?}");
        assert_eq!(sha256_file(&target), REAL_SHA);
        // 下载完成 → 模型状态真实变化（设置屏完成回调同源的重扫）。
        let inventory = models::scan_models(&root, None);
        assert!(inventory.is_ready(ModelKind::Asr), "{inventory:?}");
        assert_eq!(inventory.ready, 1);

        // 2) 预置 3/4 的 .partial：计划按续传字节计 have，核心用 Range 续传后仍校验通过。
        let content = fs::read(&target).unwrap();
        fs::remove_file(&target).unwrap();
        let cut = content.len() * 3 / 4;
        fs::write(partial_path(&target), &content[..cut]).unwrap();
        let resume_seed = seed(&root, vec![item.clone()]);
        assert_eq!(
            resume_seed.plan.rows[0].have, cut as u64,
            "计划读取断点字节"
        );
        let downloader = Downloader::new();
        downloader.start(resume_seed, noop(), noop()).unwrap();
        assert!(
            downloader.state().completed_bytes >= cut as u64,
            "续传起点应从断点开始"
        );
        let state = wait_terminal(&downloader, 120);
        assert_eq!(state.phase, DownloadPhase::Done, "{state:?}");
        assert_eq!(sha256_file(&target), REAL_SHA, "续传后文件完整");

        // 3) 错误 SHA-256：核心报「文件校验不一致」并删除 .partial（本层翻译成可重试文案）。
        fs::remove_file(&target).unwrap();
        let bad = real_item(&"0".repeat(64));
        let downloader = Downloader::new();
        downloader
            .start(seed(&root, vec![bad]), noop(), noop())
            .unwrap();
        let state = wait_terminal(&downloader, 120);
        assert_eq!(state.phase, DownloadPhase::Failed, "{state:?}");
        assert!(
            state
                .error
                .as_deref()
                .is_some_and(|text| text.contains("重试")),
            "失败文案应面向用户: {state:?}"
        );
        assert!(!target.exists(), "校验失败不应留下目标文件");
        assert!(
            !partial_path(&target).exists(),
            "too-core 校验失败会删除 .partial"
        );

        // 4) 失败后重试：正确的计划重新下载并完成（验证「重试」链路）。
        let downloader = Downloader::new();
        downloader
            .start(seed(&root, vec![real_item(REAL_SHA)]), noop(), noop())
            .unwrap();
        let state = wait_terminal(&downloader, 120);
        assert_eq!(state.phase, DownloadPhase::Done, "{state:?}");
        assert_eq!(sha256_file(&target), REAL_SHA);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[ignore = "真实网络慢速流；设 TOO_TEST_REAL_DOWNLOAD=1 且已有 too-core.exe 时运行"]
    fn real_download_pause_kills_child_and_marks_paused() {
        if !real_gate() {
            return;
        }
        let root = temp_dir("pause");
        let item = LocalModelItem {
            id: "slow".to_string(),
            kind: ModelKind::Llm,
            file: "slow.bin".to_string(),
            bytes: 1000,
            sha256: "0".repeat(64),
            license: "MIT".to_string(),
            urls: vec!["https://httpbin.org/drip?duration=20&numbytes=1000".to_string()],
            archive: false,
            min_vram_gb: None,
        };
        let downloader = Downloader::new();
        downloader
            .start(seed(&root, vec![item]), noop(), noop())
            .unwrap();
        // 等到核心进程确实在跑（速度/进度可能尚未出现）。
        let deadline = Instant::now() + Duration::from_secs(10);
        while downloader.state().phase == DownloadPhase::Planning && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!(
            downloader.state().phase,
            DownloadPhase::Running,
            "慢速流应处于下载中: {:?}",
            downloader.state()
        );
        downloader.pause();
        let state = wait_terminal(&downloader, 20);
        assert_eq!(state.phase, DownloadPhase::Paused, "{state:?}");
        assert!(!downloader.active());
        let _ = fs::remove_dir_all(root);
    }
}
