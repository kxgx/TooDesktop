//! 任务中心 ↔ 生成域的读取/命令适配 + 单 worker 串行命令队列。
//!
//! 「任务中心」屏本身是纯绘制（[`crate::task_center`]，与 12 屏像素基线逐字节一致）；
//! 本模块只负责把**生成域里真实存在的任务**取出来给交互层，并把用户的取消/重试/打开
//! 结果命令送回生成域。读取与命令都在**独立 worker 线程**执行，UI 线程只 `enqueue`
//! 命令、非阻塞 `try_recv` 事件，与 `media_worker` / `model_worker` 同一模式。
//!
//! # 数据源（不新造）
//!
//! - 任务列表：`store.generation_jobs()`（`packages/core/store.ts:420-450` 的
//!   `generationJobs()`，`ORDER BY updated_at DESC`，即 Electron 版
//!   `snapshot.generationJobs`）；
//! - 任务标题：`store.generation_projects()` 里同 `projectId` 的 `project.name`
//!   （上游 `TaskCenter` 的 `snapshot.generationProjects.find(...)`，空名回落「生成任务」）；
//! - 结果引用：`job.output_asset_id` → `store.asset(id)` + `store.asset_path(id)`
//!   （上游 `snapshot.assets.find(item => item.id === job.outputAssetId)`）；文件/行缺失时
//!   保留上游 `asset_missing` 文案（`素材文件不存在，请重新导入` / `素材不存在`）；
//! - 恢复：首次打开生成域时调用 `store.fail_interrupted_generation_jobs()`，与上游
//!   `GenerationService` 构造函数里的 `store.failInterruptedGenerationJobs()` 同一时点
//!   （`packages/generation/service.ts:26`）：上次退出时未结束的任务标为失败，阶段
//!   「上次运行被中断」、错误「TooDesktop 在生成完成前退出，请重新生成」。
//!
//! # 操作语义（对齐上游命令）
//!
//! | 屏上操作 | 生成域命令 | 上游来源 |
//! |---|---|---|
//! | 取消生成（进行中） | `GenerationService::cancel` | `generation.cancel`（`application.ts:241`） |
//! | 重试（失败） | `GenerationService::submit`（同工程同节点再提交） | `generation.start`（画布「生成」按钮） |
//! | 查看结果（系统打开） | `store.asset` + `store.asset_path` + shell 打开 | 上游 `onPreview`（素材查看器）的本地替身 |
//! | 回到画布 | 纯导航（`creation-canvas`），不经 worker | 上游 `onCanvas` |
//!
//! 失败文案直接取 [`crate::logic::generation::GenerationError`] /
//! [`crate::logic::store::StoreError`] 的 `message`（与上游 `AppError` 文案逐字相同，
//! 例如 `生成任务不存在`、`AI 创作项目不存在`、`尚未安装本地 H3 生成包；画布项目已经保存`）。
//!
//! # 线程边界
//!
//! ```text
//! UI 线程                               worker 线程
//! ───────                               ───────────
//! enqueue(TaskCommand) ──mpsc──────────> 串行执行：Store + GenerationRuntime
//! try_recv()           <──mpsc────────── 事件（任务快照 + 操作结果）
//! ```
//!
//! 默认不 spawn：`TaskWorker::new` 只保存工厂，首次 `enqueue` 才创建线程；测试通过
//! [`TaskBackend`] 注入假后端，不打开 Store、不碰真实数据目录。
//!
//! # 边界
//!
//! 本进程**不执行**生成任务（P5b 边界：egui 壳不启动/监督 ComfyUI）。「重试」按上游
//! 语义写入一条 `queued` 任务；它由下次启动的生成域继续处理，本进程只负责入队与展示。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::logic::generation::job::{GenerationJob, GenerationJobState};
use crate::logic::generation::{
    GenerationRuntime, MSG_JOB_MISSING as DOMAIN_MSG_JOB_MISSING,
    MSG_PROJECT_MISSING as DOMAIN_MSG_PROJECT_MISSING,
};
use crate::logic::models::data_dir;
use crate::logic::store::Store;

// ---------------------------------------------------------------------------
// 文案（上游逐字；测试保证）
// ---------------------------------------------------------------------------

/// 结果缺失时的兜底文案（`store.ts:76`，`asset_missing`）。
pub const MSG_ASSET_MISSING: &str = "素材文件不存在，请重新导入";
/// 任务不存在（`service.ts:207`）。
pub const MSG_JOB_MISSING: &str = DOMAIN_MSG_JOB_MISSING;
/// 工程不存在（`store.ts:426`）。
pub const MSG_PROJECT_MISSING: &str = DOMAIN_MSG_PROJECT_MISSING;
/// 已完成任务没有结果引用时的防御文案（UI 不会提供该入口）。
pub const MSG_NO_RESULT: &str = "生成任务没有可查看的结果";

// ---------------------------------------------------------------------------
// 数据模型（屏幕只读这些纯数据，不接触 Store/生成域类型）
// ---------------------------------------------------------------------------

/// 生成任务状态（`generationJobSchema.state` 的镜像；`as_str` 与 JSON 字面量一致）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JobState {
    /// 排队中。
    Queued,
    /// 准备本地生成。
    Preparing,
    /// 正在生成。
    Running,
    /// 已请求取消，等待引擎清理。
    Cancelling,
    /// 成功。
    Succeeded,
    /// 已取消。
    Cancelled,
    /// 失败。
    Failed,
}

impl JobState {
    /// 从生成域状态映射（1:1，不丢状态）。
    pub const fn from_domain(state: GenerationJobState) -> Self {
        match state {
            GenerationJobState::Queued => Self::Queued,
            GenerationJobState::Preparing => Self::Preparing,
            GenerationJobState::Running => Self::Running,
            GenerationJobState::Cancelling => Self::Cancelling,
            GenerationJobState::Succeeded => Self::Succeeded,
            GenerationJobState::Cancelled => Self::Cancelled,
            GenerationJobState::Failed => Self::Failed,
        }
    }

    /// JSON 字面量（与生成域一致）。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Preparing => "preparing",
            Self::Running => "running",
            Self::Cancelling => "cancelling",
            Self::Succeeded => "succeeded",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }

    /// 是否进行中（`queued/preparing/running/cancelling`）。
    pub const fn is_active(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Preparing | Self::Running | Self::Cancelling
        )
    }

    /// 是否已完成（上游 `complete = new Set(['succeeded','failed','cancelled'])`）。
    pub const fn is_complete(self) -> bool {
        matches!(self, Self::Succeeded | Self::Cancelled | Self::Failed)
    }
}

/// 任务输入摘要（`job.input` 的展示子集；上游 `.job-input-summary` 的四个 `span`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskInput {
    /// 能力（`首尾帧` / `全参考`）。
    pub variant: String,
    /// 时长（秒）。
    pub duration_seconds: i64,
    /// 画幅比例（`16:9` 等）。
    pub aspect_ratio: String,
    /// 参考素材数量。
    pub references: usize,
}

impl TaskInput {
    /// 单行摘要（上游用 `·` 分隔的 span 行：`首尾帧 · 6s · 16:9 · 2 个参考`）。
    pub fn summary(&self) -> String {
        format!(
            "{} · {}s · {} · {} 个参考",
            self.variant, self.duration_seconds, self.aspect_ratio, self.references
        )
    }
}

/// 任务结果引用状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskResult {
    /// 没有结果（进行中 / 已取消）。
    None,
    /// 结果素材可用（素材行与文件都在）。
    Ready {
        /// 素材名。
        name: String,
    },
    /// 结果素材缺失（行或文件已不在）：`message` 是上游 `asset_missing` 文案。
    Missing {
        /// 上游错误文案。
        message: String,
    },
}

/// 屏上的一张任务卡（纯数据；由 [`crate::task_center_live`] 排版/绘制）。
#[derive(Debug, Clone, PartialEq)]
pub struct TaskJob {
    /// 任务 id（uuid）。
    pub id: String,
    /// 工程名（空/缺失时屏幕回落「生成任务」）。
    pub project_name: Option<String>,
    /// 创建时间（ISO-8601 UTC，与 `job.createdAt` 相同）。
    pub created_at: String,
    /// 阶段文案（`job.stage`）。
    pub stage: String,
    /// 状态。
    pub state: JobState,
    /// 进度（0–1）。
    pub progress: f64,
    /// 失败文案（`job.error`）。
    pub error: Option<String>,
    /// 输入摘要。
    pub input: Option<TaskInput>,
    /// 结果引用。
    pub result: TaskResult,
}

impl TaskJob {
    /// 卡片标题：工程名，空/缺失回落「生成任务」（上游 `|| '生成任务'`）。
    pub fn title(&self) -> &str {
        match self.project_name.as_deref() {
            Some(name) if !name.trim().is_empty() => name,
            _ => "生成任务",
        }
    }

    /// 进度百分比（上游 `Math.round(job.progress * 100)`）。
    pub fn percent(&self) -> u32 {
        (self.progress * 100.0).round() as u32
    }
}

/// 一次读取的任务列表快照（`snapshot.generationJobs` 的映射结果）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TaskCenterData {
    /// 任务（生成域顺序：`updated_at DESC`；屏幕再按上游规则排序）。
    pub jobs: Vec<TaskJob>,
}

impl TaskCenterData {
    /// 按 id 找任务。
    pub fn job(&self, id: &str) -> Option<&TaskJob> {
        self.jobs.iter().find(|job| job.id == id)
    }

    /// 是否有进行中的任务（决定是否需要继续轮询）。
    pub fn has_active(&self) -> bool {
        self.jobs.iter().any(|job| job.state.is_active())
    }
}

/// 生成域任务 → 屏上任务卡（纯函数；单测直接喂生成域类型）。
pub fn map_job(job: &GenerationJob, project_name: Option<&str>, result: TaskResult) -> TaskJob {
    TaskJob {
        id: job.id.clone(),
        project_name: project_name.map(str::to_string),
        created_at: job.created_at.clone(),
        stage: job.stage.clone(),
        state: JobState::from_domain(job.state),
        progress: job.progress,
        error: job.error.clone(),
        input: job.input.as_ref().map(|input| TaskInput {
            variant: input.variant.label().to_string(),
            duration_seconds: input.duration_seconds,
            aspect_ratio: input.aspect_ratio.as_str().to_string(),
            references: input.references.len(),
        }),
        result,
    }
}

/// 结果素材行/文件状态（缺失时不报错，保留上游文案）。
fn result_state(store: &Store, asset_id: &str) -> TaskResult {
    match store.asset(asset_id) {
        Ok(value) => TaskResult::Ready {
            name: value
                .get("name")
                .and_then(|name| name.as_str())
                .unwrap_or_default()
                .to_string(),
        },
        Err(error) => TaskResult::Missing {
            message: error.message,
        },
    }
}

// ---------------------------------------------------------------------------
// 时间文案（上游 `new Date(createdAt).toLocaleString('zh-CN', {...})`）
// ---------------------------------------------------------------------------

/// 上游 `toLocaleString('zh-CN', {month:'numeric',day:'numeric',hour:'2-digit',minute:'2-digit'})`
/// 的输出格式：`M/d HH:mm`（本地时区、24 小时制、月/日不补零、时/分补零）。
///
/// 实测（Node 22 / ICU，zh-CN）：`2026-11-29T04:02:31Z` → `11/29 12:02`，
/// `2026-01-05T16:05:00Z` → `1/6 00:05`，`2026-11-29T01:07:00Z` → `11/29 09:07`。
pub fn local_text(month: u32, day: u32, hour: u32, minute: u32) -> String {
    format!("{month}/{day} {hour:02}:{minute:02}")
}

/// 任务卡右上角时间（本地时区）。
pub fn format_created_at(iso: &str) -> String {
    let Some(millis) = parse_iso_millis(iso) else {
        return iso.to_string();
    };
    let local = millis.saturating_add(local_offset_ms());
    let (_, month, day, hour, minute, _) = civil_from_unix(local.div_euclid(1_000));
    local_text(month, day, hour, minute)
}

/// 解析 `YYYY-MM-DDTHH:MM:SS.sssZ`（生成域 `now_iso` 的固定格式）。
fn parse_iso_millis(iso: &str) -> Option<i64> {
    let bytes = iso.as_bytes();
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes[bytes.len() - 1] != b'Z'
    {
        return None;
    }
    let number =
        |range: std::ops::Range<usize>| -> Option<i64> { iso.get(range)?.parse::<i64>().ok() };
    let year = number(0..4)?;
    let month = number(5..7)?;
    let day = number(8..10)?;
    let hour = number(11..13)?;
    let minute = number(14..16)?;
    let second = number(17..19)?;
    let millis = if bytes.get(19) == Some(&b'.') {
        number(20..23)?
    } else {
        0
    };
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let days = days_from_civil(year, month as u32, day as u32);
    Some(days * 86_400_000 + hour * 3_600_000 + minute * 60_000 + second * 1_000 + millis)
}

/// Unix 秒 → `(年, 月, 日, 时, 分, 秒)`（Howard Hinnant 的 civil_from_days；
/// 与 `logic::generation::service` 的 ISO 生成同一公式）。
fn civil_from_unix(seconds: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    (
        year,
        month as u32,
        day as u32,
        (rest / 3_600) as u32,
        ((rest % 3_600) / 60) as u32,
        (rest % 60) as u32,
    )
}

/// 公历年月日 → 1970 起的日数（`days_from_civil`）。
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = (month + 9) % 12;
    let day_of_year = (153 * month_prime as i64 + 2) / 5 + day as i64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// 本地时区相对 UTC 的偏移（毫秒；取「现在」的偏移，**量化到整分钟**）。
///
/// 与 `logic::memory::local_offset_ms` 同一做法（`kernel32!GetLocalTime`），只为本屏
/// 时间文案保留一份最小实现，避免改动生成域/记忆模块。
///
/// 量化到整分钟是必要的：`GetLocalTime` 与 `SystemTime::now` 是两次独立读取，直接相减
/// 会带 ~1 ms 抖动；恰好落在整分钟边界的任务时间（`createdAt` 都是 ISO 毫秒）会因此
/// 在「18:00」和「17:59」之间跳动（实测同一快照连画 5 帧出现 222/658 px 抖动）。
/// 真实时区偏移都是整分钟（含 +05:30/+05:45），量化不损失精度。
fn local_offset_ms() -> i64 {
    #[cfg(windows)]
    {
        let parts = local_parts();
        let local = days_from_civil(
            i64::from(parts.year),
            u32::from(parts.month),
            u32::from(parts.day),
        ) * 86_400_000
            + i64::from(parts.hour) * 3_600_000
            + i64::from(parts.minute) * 60_000
            + i64::from(parts.second) * 1_000
            + i64::from(parts.milliseconds);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0);
        let raw = local - now;
        (raw as f64 / 60_000.0).round() as i64 * 60_000
    }
    #[cfg(not(windows))]
    {
        0
    }
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct LocalTimeParts {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(time: *mut LocalTimeParts);
}

#[cfg(windows)]
fn local_parts() -> LocalTimeParts {
    let mut parts = LocalTimeParts::default();
    // SAFETY: GetLocalTime 只写这个 POD 结构，指针来自栈上的可变引用。
    unsafe { GetLocalTime(&mut parts) };
    parts
}

// ---------------------------------------------------------------------------
// 系统打开（查看结果）
// ---------------------------------------------------------------------------

/// 用系统默认程序打开文件（`ShellExecuteW`；失败文案由调用方包装）。
#[cfg(windows)]
fn shell_open(path: &Path) -> Result<(), String> {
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
        Err(format!("结果文件打开失败（ShellExecute {result}）"))
    }
}

/// 非 Windows：不提供 shell 打开。
#[cfg(not(windows))]
fn shell_open(_path: &Path) -> Result<(), String> {
    Err("当前平台不支持打开结果文件".to_string())
}

// ---------------------------------------------------------------------------
// worker 后端接口
// ---------------------------------------------------------------------------

/// worker 独占的生成域端口。
///
/// 生产实现是 [`GenerationTaskBackend`]（`Store` + `GenerationRuntime` 的唯一使用点）；
/// 单测注入假实现，**默认不打开 Store、不 spawn ComfyUI**。
pub trait TaskBackend: Send {
    /// 读取任务列表（生成域持久化数据）。
    fn snapshot(&mut self) -> Result<TaskCenterData, String>;
    /// 取消任务（`generation.cancel`）。
    fn cancel(&mut self, job_id: &str) -> Result<(), String>;
    /// 重试任务（同工程同节点再提交一条 `queued`）。
    fn retry(&mut self, job_id: &str) -> Result<(), String>;
    /// 用系统默认程序打开任务结果。
    fn open_result(&mut self, job_id: &str) -> Result<(), String>;
    /// 退出收尾。
    fn shutdown(&mut self) -> Result<(), String>;
}

type Opener = Box<dyn Fn(&Path) -> Result<(), String> + Send>;

/// 生产后端：真实 `Store` + `GenerationRuntime`，只在 worker 线程持有。
pub struct GenerationTaskBackend {
    root: PathBuf,
    store: Option<Store>,
    service: Option<GenerationRuntime>,
    open_error: Option<String>,
    opener: Opener,
}

impl GenerationTaskBackend {
    /// 按数据根构造（不打开 Store、不建目录；首次命令才打开）。
    pub fn for_data_dir(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
            store: None,
            service: None,
            open_error: None,
            opener: Box::new(shell_open),
        }
    }

    /// 生产构造：应用数据目录。
    pub fn new() -> Self {
        Self::for_data_dir(data_dir())
    }

    /// 注入「打开结果」实现（单测用，避免真的启动外部程序）。
    #[cfg(test)]
    fn with_opener(
        mut self,
        opener: impl Fn(&Path) -> Result<(), String> + Send + 'static,
    ) -> Self {
        self.opener = Box::new(opener);
        self
    }

    /// 打开 Store + 生成域（幂等；失败时缓存同一个错误，不每帧重试打开）。
    ///
    /// 打开成功时按上游 `GenerationService` 构造函数的时点调用一次
    /// `fail_interrupted_generation_jobs`（上次退出未结束的任务 → 失败）。
    fn ensure_open(&mut self) -> Result<(), String> {
        if self.store.is_some() {
            return Ok(());
        }
        if let Some(error) = &self.open_error {
            return Err(error.clone());
        }
        let opened = (|| -> Result<(), String> {
            let store = Store::open(&self.root).map_err(|error| error.message)?;
            store
                .fail_interrupted_generation_jobs()
                .map_err(|error| error.message)?;
            self.service = Some(GenerationRuntime::for_data_dir(&self.root));
            self.store = Some(store);
            Ok(())
        })();
        if let Err(error) = &opened {
            self.open_error = Some(format!("生成任务数据不可用：{error}"));
            return Err(self.open_error.clone().unwrap_or_default());
        }
        eprintln!(
            "[task-center] worker 已打开生成域（Store + GenerationRuntime）：{}",
            self.root.display()
        );
        Ok(())
    }

    /// 在已打开的 Store/生成域上执行一段闭包（借用不逃逸到 `self` 之外）。
    fn with_open<T>(
        &mut self,
        action: impl FnOnce(&Store, &mut GenerationRuntime) -> Result<T, String>,
    ) -> Result<T, String> {
        self.ensure_open()?;
        let store = self.store.as_ref().expect("store 已打开");
        let service = self.service.as_mut().expect("service 已打开");
        action(store, service)
    }

    fn job_by_id(store: &Store, job_id: &str) -> Result<GenerationJob, String> {
        store
            .generation_jobs()
            .map_err(|error| error.message)?
            .into_iter()
            .find(|job| job.id == job_id)
            .ok_or_else(|| MSG_JOB_MISSING.to_string())
    }
}

impl Default for GenerationTaskBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskBackend for GenerationTaskBackend {
    fn snapshot(&mut self) -> Result<TaskCenterData, String> {
        self.with_open(|store, _| {
            let jobs = store.generation_jobs().map_err(|error| error.message)?;
            let projects = store.generation_projects().map_err(|error| error.message)?;
            let names: HashMap<String, String> = projects
                .into_iter()
                .map(|record| (record.project.id.clone(), record.project.name.clone()))
                .collect();
            let mapped = jobs
                .iter()
                .map(|job| {
                    let name = names
                        .get(&job.project_id)
                        .map(|name| name.trim().to_string())
                        .filter(|name| !name.is_empty());
                    let result = match &job.output_asset_id {
                        Some(asset_id) => result_state(store, asset_id),
                        None => TaskResult::None,
                    };
                    map_job(job, name.as_deref(), result)
                })
                .collect();
            Ok(TaskCenterData { jobs: mapped })
        })
    }

    fn cancel(&mut self, job_id: &str) -> Result<(), String> {
        self.with_open(|store, service| {
            service
                .cancel(store, job_id)
                .map(|_| ())
                .map_err(|error| error.message)
        })
    }

    fn retry(&mut self, job_id: &str) -> Result<(), String> {
        self.with_open(|store, service| {
            let job = Self::job_by_id(store, job_id)?;
            let project = store
                .generation_project(&job.project_id)
                .map_err(|error| error.message)?;
            service
                .submit(store, &project, &job.node_id)
                .map(|_| ())
                .map_err(|error| error.message)
        })
    }

    fn open_result(&mut self, job_id: &str) -> Result<(), String> {
        let path = self.with_open(|store, _| {
            let job = Self::job_by_id(store, job_id)?;
            let Some(asset_id) = job.output_asset_id.clone() else {
                return Err(MSG_NO_RESULT.to_string());
            };
            // 先按上游 `store.asset(id)` 的顺序校验行与文件（缺失 → `asset_missing` 文案）。
            store.asset(&asset_id).map_err(|error| error.message)?;
            store.asset_path(&asset_id).map_err(|error| error.message)
        })?;
        (self.opener)(&path)
    }

    fn shutdown(&mut self) -> Result<(), String> {
        // 不取消队列：本进程不执行生成任务，排队任务由下次启动的中断恢复标记失败
        // （上游 `close()` 只在应用退出时取消排队任务；这里退出的是任务中心 worker）。
        self.store = None;
        self.service = None;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// worker（命令队列 + 事件）
// ---------------------------------------------------------------------------

/// UI → worker 的命令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskCommand {
    /// 重新读取任务列表（进入屏幕/不活动时轮询/操作后）。
    Refresh,
    /// 取消进行中的任务（`generation.cancel`）。
    Cancel {
        /// 任务 id。
        job_id: String,
    },
    /// 重试失败的任务（同工程同节点再提交）。
    Retry {
        /// 任务 id。
        job_id: String,
    },
    /// 用系统默认程序打开结果。
    OpenResult {
        /// 任务 id。
        job_id: String,
    },
    /// 退出收尾。
    Shutdown,
}

/// 用户操作类型（事件里回传，UI 用来标记/文案）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskOp {
    /// 取消。
    Cancel,
    /// 重试。
    Retry,
    /// 打开结果。
    OpenResult,
}

impl TaskOp {
    /// 诊断日志用名称。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cancel => "cancel",
            Self::Retry => "retry",
            Self::OpenResult => "open-result",
        }
    }
}

/// worker → UI 的事件。
#[derive(Debug, Clone, PartialEq)]
pub enum TaskEvent {
    /// 纯刷新：任务列表（`seq` 对应 `Refresh`）。
    Snapshot {
        /// 命令序号。
        seq: u64,
        /// 读取结果（错误为可直接展示的中文文案）。
        data: Result<TaskCenterData, String>,
    },
    /// 用户操作结果 + 操作后的任务列表。
    Op {
        /// 命令序号。
        seq: u64,
        /// 操作类型。
        op: TaskOp,
        /// 操作的任务 id。
        job_id: String,
        /// 操作结果。
        result: Result<(), String>,
        /// 操作后重新读取的任务列表。
        data: Result<TaskCenterData, String>,
    },
    /// 命令无法执行（后端打开失败等）。
    Error {
        /// 命令序号。
        seq: u64,
        /// 错误文案。
        message: String,
    },
    /// worker 已处理 `Shutdown`。
    Shutdown {
        /// 命令序号。
        seq: u64,
        /// 关闭错误。
        error: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkerMessage {
    seq: u64,
    command: TaskCommand,
}

type BackendFactory = Box<dyn FnOnce() -> Result<Box<dyn TaskBackend>, String> + Send>;
type Wake = Box<dyn Fn() + Send + Sync>;

/// 单 worker 句柄：UI 线程只持有它。
pub struct TaskWorker {
    sender: Option<Sender<WorkerMessage>>,
    events: Option<Receiver<TaskEvent>>,
    handle: Option<JoinHandle<()>>,
    factory: Option<BackendFactory>,
    wake: Option<Wake>,
    next_seq: u64,
    shutdown_sent: bool,
}

impl TaskWorker {
    /// 生产构造：首次 `enqueue` 时在 worker 线程打开生成域。
    ///
    /// `wake` 在 worker 产生事件时调用（主窗口传 `egui::Context::request_repaint` 的克隆），
    /// 保证窗口隐藏/最小化时也能被事件唤醒。
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::with_factory(
            Box::new(|| Ok(Box::new(GenerationTaskBackend::new()) as Box<dyn TaskBackend>)),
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
    /// 首次调用启动 worker 线程（只 spawn 线程；Store/生成域在 worker 里打开）。
    /// 本调用只做一次 mpsc send：不打开 Store、不读数据库、不做文件 I/O。
    pub fn enqueue(&mut self, command: TaskCommand) -> Result<u64, String> {
        self.ensure_started()?;
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        let sent = {
            let sender = self
                .sender
                .as_ref()
                .ok_or_else(|| "任务中心 worker 未启动".to_string())?;
            sender.send(WorkerMessage { seq, command })
        };
        match sent {
            Ok(()) => Ok(seq),
            Err(_) => {
                self.sender = None;
                Err("任务中心 worker 已退出".to_string())
            }
        }
    }

    /// 非阻塞读取一条事件（UI 每帧调用）。
    pub fn try_recv(&mut self) -> Option<TaskEvent> {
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
    pub fn shutdown_bounded(&mut self, timeout: Duration) -> bool {
        if !self.shutdown_sent {
            self.shutdown_sent = true;
            if let Some(sender) = self.sender.as_ref() {
                let seq = self.next_seq;
                self.next_seq = self.next_seq.saturating_add(1);
                let _ = sender.send(WorkerMessage {
                    seq,
                    command: TaskCommand::Shutdown,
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
            return Err("任务中心 worker 已关闭".to_string());
        }
        let Some(factory) = self.factory.take() else {
            return Err("任务中心 worker 已启动".to_string());
        };
        let Some(wake) = self.wake.take() else {
            return Err("任务中心 worker 已启动".to_string());
        };
        let (command_tx, command_rx) = mpsc::channel::<WorkerMessage>();
        let (event_tx, event_rx) = mpsc::channel::<TaskEvent>();
        let handle = thread::Builder::new()
            .name("too-task-center-worker".to_string())
            .spawn(move || worker_main(command_rx, event_tx, factory, wake))
            .map_err(|error| format!("任务中心 worker 启动失败：{error}"))?;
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

/// 待执行命令队列：刷新只留最新一条，重复操作去重，Shutdown 清空队列。
#[derive(Debug, Default)]
struct CommandQueue {
    pending: Vec<WorkerMessage>,
    shutdown: Option<u64>,
}

impl CommandQueue {
    /// 入队；返回是否接受。
    fn push(&mut self, message: WorkerMessage) -> bool {
        if self.shutdown.is_some() {
            return false;
        }
        match &message.command {
            TaskCommand::Shutdown => {
                self.pending.clear();
                self.shutdown = Some(message.seq);
                true
            }
            TaskCommand::Refresh => {
                self.pending
                    .retain(|pending| !matches!(pending.command, TaskCommand::Refresh));
                self.pending.push(message);
                true
            }
            TaskCommand::Cancel { .. }
            | TaskCommand::Retry { .. }
            | TaskCommand::OpenResult { .. } => {
                if self
                    .pending
                    .iter()
                    .any(|pending| pending.command == message.command)
                {
                    return false;
                }
                self.pending.push(message);
                true
            }
        }
    }

    fn pop(&mut self) -> Option<WorkerMessage> {
        if self.pending.is_empty() {
            None
        } else {
            Some(self.pending.remove(0))
        }
    }

    fn take_shutdown(&mut self) -> Option<u64> {
        self.shutdown.take()
    }
}

fn worker_main(
    command_rx: Receiver<WorkerMessage>,
    event_tx: Sender<TaskEvent>,
    factory: BackendFactory,
    wake: Wake,
) {
    let mut backend: Option<Box<dyn TaskBackend>> = None;
    let mut factory = Some(factory);
    let mut open_failure: Option<String> = None;
    let mut queue = CommandQueue::default();

    loop {
        let mut disconnected = false;
        while !disconnected {
            match command_rx.try_recv() {
                Ok(message) => {
                    queue.push(message);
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
            send_event(&event_tx, &wake, TaskEvent::Shutdown { seq, error });
            return;
        }
        if disconnected {
            if let Some(backend) = backend.as_mut() {
                let _ = backend.shutdown();
            }
            return;
        }

        let Some(message) = queue.pop() else {
            match command_rx.recv() {
                Ok(message) => {
                    queue.push(message);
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

        let seq = message.seq;
        if backend.is_none() {
            // 工厂只会尝试一次：失败后所有命令都用同一条错误回复（不自动重试打开）。
            let failure = match factory.take() {
                Some(open) => match open() {
                    Ok(opened) => {
                        backend = Some(opened);
                        None
                    }
                    Err(error) => Some(format!("生成任务数据不可用：{error}")),
                },
                None => Some(
                    open_failure
                        .clone()
                        .unwrap_or_else(|| "生成任务数据不可用".to_string()),
                ),
            };
            if let Some(message) = failure {
                open_failure = Some(message.clone());
                send_event(&event_tx, &wake, TaskEvent::Error { seq, message });
                continue;
            }
        }

        if let Some(backend) = backend.as_mut() {
            execute(backend.as_mut(), message, &event_tx, &wake);
        }
    }
}

fn execute(
    backend: &mut dyn TaskBackend,
    message: WorkerMessage,
    event_tx: &Sender<TaskEvent>,
    wake: &Wake,
) {
    let seq = message.seq;
    match message.command {
        TaskCommand::Refresh => {
            let data = backend.snapshot();
            send_event(event_tx, wake, TaskEvent::Snapshot { seq, data });
        }
        TaskCommand::Cancel { job_id } => {
            let result = backend.cancel(&job_id);
            let data = backend.snapshot();
            send_event(
                event_tx,
                wake,
                TaskEvent::Op {
                    seq,
                    op: TaskOp::Cancel,
                    job_id,
                    result,
                    data,
                },
            );
        }
        TaskCommand::Retry { job_id } => {
            let result = backend.retry(&job_id);
            let data = backend.snapshot();
            send_event(
                event_tx,
                wake,
                TaskEvent::Op {
                    seq,
                    op: TaskOp::Retry,
                    job_id,
                    result,
                    data,
                },
            );
        }
        TaskCommand::OpenResult { job_id } => {
            let result = backend.open_result(&job_id);
            let data = backend.snapshot();
            send_event(
                event_tx,
                wake,
                TaskEvent::Op {
                    seq,
                    op: TaskOp::OpenResult,
                    job_id,
                    result,
                    data,
                },
            );
        }
        TaskCommand::Shutdown => {}
    }
}

fn send_event(event_tx: &Sender<TaskEvent>, wake: &Wake, event: TaskEvent) {
    if event_tx.send(event).is_ok() {
        (wake)();
    }
}

// ---------------------------------------------------------------------------
// 测试（默认不 spawn ComfyUI、不碰真实数据目录）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::generation::job::GenerationPackageRef;
    use crate::logic::generation::project::{
        create_generation_project, H3GenerationRequest, H3Reference, H3Variant, ReferenceKind,
    };
    use crate::logic::generation::{
        AspectRatio, CanvasPosition, GenerationEdge, GenerationNode, GenerationNodeKind,
        GenerationProject, GenerationProjectRecord, Resolution,
    };
    use crate::logic::store::StoreOptions;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    // -- 测试夹具 --------------------------------------------------------

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "task-center-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn open_store(root: &Path) -> Store {
        Store::open_with(root, StoreOptions::primary()).unwrap()
    }

    fn image_asset_id() -> String {
        "77777777-7777-4777-8777-777777777777".to_string()
    }

    /// 视频结果素材（`out.mp4`，`source = generated`）。
    fn seed_asset(store: &Store) -> String {
        let id = crate::logic::store::contracts::new_uuid();
        std::fs::write(store.root().join("assets").join("out.mp4"), b"mp4").unwrap();
        store
            .insert_asset(
                &id,
                "out.mp4",
                &json!({
                    "id": id, "name": "out.mp4", "kind": "video", "bytes": 3,
                    "width": 1280, "height": 720, "durationMs": 6000,
                    "createdAt": "2026-11-28T10:00:00.000Z",
                    "url": format!("too-asset://media/{id}"),
                    "thumbnail": format!("too-asset://media/{id}/thumb"),
                    "source": "generated"
                }),
            )
            .unwrap();
        id
    }

    /// 图片参考素材（`cat.png`，生成节点的输入参考）。
    fn seed_image_asset(store: &Store) -> String {
        let id = crate::logic::store::contracts::new_uuid();
        std::fs::write(store.root().join("assets").join("cat.png"), b"png").unwrap();
        store
            .insert_asset(
                &id,
                "cat.png",
                &json!({
                    "id": id, "name": "cat.png", "kind": "image", "bytes": 3,
                    "width": 1, "height": 1, "durationMs": null,
                    "createdAt": "2026-11-28T10:00:00.000Z",
                    "url": format!("too-asset://media/{id}"),
                    "thumbnail": format!("too-asset://media/{id}/thumb"),
                    "source": "import"
                }),
            )
            .unwrap();
        id
    }

    /// 可提交的工程：文字节点 + 一张参考图 + H3 生成节点（全参考）。
    fn project(store: &Store, name: &str) -> GenerationProject {
        let mut project = create_generation_project(name);
        let image = crate::logic::generation::new_generation_node(
            GenerationNodeKind::ImageReference,
            CanvasPosition::new(10.0, 10.0),
        );
        let image_id = image.id().to_string();
        project.nodes.push(image);
        if let Some(GenerationNode::ImageReference { asset_id: slot, .. }) =
            project.nodes.last_mut()
        {
            *slot = Some(seed_image_asset(store));
        }
        let generator = project
            .nodes
            .iter()
            .find(|node| node.kind() == GenerationNodeKind::H3Generate)
            .unwrap()
            .id()
            .to_string();
        project.edges.push(GenerationEdge {
            id: crate::logic::store::contracts::new_uuid(),
            source: image_id,
            target: generator.clone(),
            role: None,
        });
        // 文字节点填入描述、生成节点切到「全参考」（单图参考即可编译）。
        for node in &mut project.nodes {
            match node {
                GenerationNode::Prompt { text, .. } => *text = "一只猫".into(),
                GenerationNode::H3Generate { variant, .. } => *variant = H3Variant::Ref2va,
                _ => {}
            }
        }
        project
    }

    fn generator_id(project: &GenerationProject) -> String {
        project
            .nodes
            .iter()
            .find(|node| node.kind() == GenerationNodeKind::H3Generate)
            .unwrap()
            .id()
            .to_string()
    }

    fn request(project_id: &str, node_id: &str) -> H3GenerationRequest {
        H3GenerationRequest {
            project_id: project_id.into(),
            node_id: node_id.into(),
            prompt: "一只猫".into(),
            variant: H3Variant::Ref2va,
            duration_seconds: 6,
            aspect_ratio: AspectRatio::Ratio16x9,
            resolution: Some(Resolution::P768),
            seed: 7,
            references: vec![H3Reference {
                kind: ReferenceKind::Image,
                asset_id: image_asset_id(),
                role: None,
            }],
        }
    }

    fn job(project_id: &str, node_id: &str) -> GenerationJob {
        GenerationJob::queued(
            project_id,
            node_id,
            request(project_id, node_id),
            GenerationPackageRef {
                id: "minimax-h3-native".into(),
                version: "1.0.7".into(),
            },
            "等待本地生成引擎",
        )
    }

    /// 排队任务推进到「正在生成」（状态机只允许 queued→preparing→running）。
    fn running_job(project_id: &str, node_id: &str) -> GenerationJob {
        let mut job = job(project_id, node_id);
        job.transition(GenerationJobState::Preparing, "准备本地生成")
            .unwrap();
        job.transition(GenerationJobState::Running, "引擎正在生成")
            .unwrap();
        job
    }

    /// 已完成任务（带结果素材）：`running → succeeded`。
    fn succeeded_job(store: &Store, project: &GenerationProject) -> GenerationJob {
        let mut job = running_job(&project.id, &generator_id(project));
        job.finish_succeeded(seed_asset(store)).unwrap();
        job
    }

    /// 写入一个失败任务（上游失败任务：阶段 `· 失败`、保留 error）。
    fn seed_failed_job(store: &Store, project: &GenerationProject) -> GenerationJob {
        let mut failed = running_job(&project.id, &generator_id(project));
        failed.set_progress(0.4, "引擎正在生成").unwrap();
        failed.finish_failed("生成引擎返回 HTTP 500：boom").unwrap();
        store.save_generation_job(&failed).unwrap();
        failed
    }

    // -- 映射 / 状态机 ---------------------------------------------------

    #[test]
    fn job_state_mirror_covers_every_domain_state() {
        for state in [
            GenerationJobState::Queued,
            GenerationJobState::Preparing,
            GenerationJobState::Running,
            GenerationJobState::Cancelling,
            GenerationJobState::Succeeded,
            GenerationJobState::Cancelled,
            GenerationJobState::Failed,
        ] {
            let mapped = JobState::from_domain(state);
            assert_eq!(mapped.as_str(), state.as_str());
            assert_eq!(mapped.is_active(), state.is_active());
            assert_eq!(mapped.is_complete(), state.is_terminal());
        }
        assert_eq!(JobState::Cancelling.as_str(), "cancelling");
        assert!(JobState::is_complete(JobState::Succeeded));
        assert!(!JobState::is_complete(JobState::Queued));
    }

    #[test]
    fn maps_generation_job_into_task_card_data() {
        let root = temp_dir("map");
        let store = open_store(&root);
        let project = project(&store, "猫咪短片");
        let failed = seed_failed_job(&store, &project);

        let mapped = map_job(
            &failed,
            Some("猫咪短片"),
            TaskResult::Missing {
                message: MSG_ASSET_MISSING.to_string(),
            },
        );
        assert_eq!(mapped.id, failed.id);
        assert_eq!(mapped.title(), "猫咪短片");
        assert_eq!(mapped.state, JobState::Failed);
        assert_eq!(mapped.stage, failed.stage);
        assert_eq!(mapped.created_at, failed.created_at);
        assert_eq!(mapped.error.as_deref(), Some("生成引擎返回 HTTP 500：boom"));
        assert_eq!(mapped.percent(), 40);
        let input = mapped.input.as_ref().expect("输入摘要");
        assert_eq!(input.variant, "全参考");
        assert_eq!(input.duration_seconds, 6);
        assert_eq!(input.aspect_ratio, "16:9");
        assert_eq!(input.references, 1);
        assert_eq!(input.summary(), "全参考 · 6s · 16:9 · 1 个参考");
        assert!(matches!(mapped.result, TaskResult::Missing { .. }));
        // 空/缺失工程名回落「生成任务」（上游 `|| '生成任务'`）。
        assert_eq!(map_job(&failed, None, TaskResult::None).title(), "生成任务");
        assert_eq!(
            map_job(&failed, Some("  "), TaskResult::None).title(),
            "生成任务"
        );
    }

    #[test]
    fn created_at_text_matches_upstream_zh_cn_format() {
        // 上游实测（Node 22/ICU zh-CN）：月/日不补零、时/分两位、空格分隔。
        assert_eq!(local_text(11, 29, 9, 7), "11/29 09:07");
        assert_eq!(local_text(1, 6, 0, 5), "1/6 00:05");
        assert_eq!(local_text(12, 31, 13, 30), "12/31 13:30");
        assert_eq!(
            parse_iso_millis("2026-11-29T04:02:31.000Z"),
            Some(1_795_924_951_000)
        );
        assert_eq!(parse_iso_millis("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(
            parse_iso_millis("2026-01-05T16:05:00.000Z"),
            Some(1_767_629_100_000)
        );
        assert_eq!(parse_iso_millis("坏数据"), None);
        // 本地时间 = UTC + 本机偏移；只断言格式与「不是原样返回」。
        let text = format_created_at("2026-11-29T04:02:31.000Z");
        assert_eq!(text.len(), "11/29 12:02".len(), "时间文案 {text}");
        assert!(text.contains('/') && text.contains(':'));
        assert_eq!(format_created_at("坏数据"), "坏数据");
    }

    /// 同一时间戳反复换算必须稳定（整分钟边界不能被偏移抖动带偏 —— 屏上同一快照
    /// 连画多帧时曾出现 1 分钟跳变，表现为 222/658 px 的随机像素差）。
    #[test]
    fn created_at_text_is_stable_across_calls() {
        for iso in [
            "2026-11-29T10:00:00.000Z",
            "2026-11-29T10:00:00.500Z",
            "2026-11-29T04:02:31.000Z",
            "2026-01-05T16:05:00.000Z",
        ] {
            let first = format_created_at(iso);
            for _ in 0..200 {
                assert_eq!(format_created_at(iso), first, "时间文案抖动：{iso}");
            }
        }
    }

    // -- 真实 Store 适配（重启恢复 / 上游文案） ---------------------------

    #[test]
    fn backend_reads_persisted_jobs_after_restart() {
        let root = temp_dir("restart");
        {
            let store = open_store(&root);
            let project = project(&store, "猫咪短片");
            store.save_generation_project(&project).unwrap();
            let succeeded = succeeded_job(&store, &project);
            store.save_generation_job(&succeeded).unwrap();
        }
        // 「重启」：新后端（新 Store 连接）读取同一份持久化数据。
        let mut backend = GenerationTaskBackend::for_data_dir(&root);
        let data = backend.snapshot().expect("读取任务列表");
        assert_eq!(data.jobs.len(), 1);
        assert_eq!(data.jobs[0].state, JobState::Succeeded);
        assert_eq!(data.jobs[0].title(), "猫咪短片");
        assert_eq!(data.jobs[0].stage, "已加入素材库");
        match &data.jobs[0].result {
            TaskResult::Ready { name } => assert_eq!(name, "out.mp4"),
            other => panic!("结果应为可用素材：{other:?}"),
        }
        assert!(!data.has_active());
    }

    #[test]
    fn backend_open_marks_interrupted_jobs_failed_like_upstream() {
        let root = temp_dir("interrupted");
        let (queued_id, running_id) = {
            let store = open_store(&root);
            let project = project(&store, "猫咪短片");
            store.save_generation_project(&project).unwrap();
            let queued = job(&project.id, &generator_id(&project));
            store.save_generation_job(&queued).unwrap();
            let mut running = running_job(&project.id, &generator_id(&project));
            running.set_progress(0.5, "引擎正在生成").unwrap();
            store.save_generation_job(&running).unwrap();
            (queued.id, running.id)
        };
        let mut backend = GenerationTaskBackend::for_data_dir(&root);
        let data = backend.snapshot().expect("读取任务列表");
        for id in [&queued_id, &running_id] {
            let job = data.job(id).unwrap_or_else(|| panic!("缺少任务 {id}"));
            assert_eq!(job.state, JobState::Failed);
            assert_eq!(job.stage, "上次运行被中断");
            assert_eq!(
                job.error.as_deref(),
                Some("TooDesktop 在生成完成前退出，请重新生成")
            );
            assert!(job.progress <= 0.99);
        }
    }

    #[test]
    fn backend_keeps_domain_job_identity() {
        let root = temp_dir("identity");
        let store = open_store(&root);
        let project = project(&store, "工程");
        let failed = seed_failed_job(&store, &project);
        let records: Vec<GenerationProjectRecord> = store.generation_projects().unwrap();
        assert!(records.is_empty(), "本夹具不写工程行");
        let mapped = map_job(&failed, None, TaskResult::None);
        assert_eq!(mapped.id, failed.id);
        assert_eq!(mapped.created_at, failed.created_at);
        assert_eq!(MSG_JOB_MISSING, "生成任务不存在");
        assert_eq!(MSG_PROJECT_MISSING, "AI 创作项目不存在");
    }

    #[test]
    fn backend_cancel_uses_upstream_text_for_missing_job() {
        let root = temp_dir("cancel-missing");
        let mut backend = GenerationTaskBackend::for_data_dir(&root);
        let error = backend
            .cancel("11111111-1111-4111-8111-111111111111")
            .unwrap_err();
        assert_eq!(error, "生成任务不存在");
    }

    #[test]
    fn backend_cancel_queued_job_marks_cancelled_with_zero_progress() {
        let root = temp_dir("cancel-queued");
        let mut backend = GenerationTaskBackend::for_data_dir(&root);
        // 先打开生成域：上游 `GenerationService` 构造时会把「上次运行被中断」的任务
        // 标记失败；本用例要取消的是**本次会话里新排队的**任务，所以在打开后再写入。
        backend.snapshot().expect("首次读取");
        let job_id = {
            let store = open_store(&root);
            let project = project(&store, "工程");
            store.save_generation_project(&project).unwrap();
            let queued = job(&project.id, &generator_id(&project));
            store.save_generation_job(&queued).unwrap();
            queued.id
        };
        backend.cancel(&job_id).expect("取消排队任务");
        let data = backend.snapshot().expect("读取任务列表");
        let job = data.job(&job_id).expect("任务仍在列表里");
        assert_eq!(job.state, JobState::Cancelled);
        assert_eq!(job.stage, "已取消");
        assert_eq!(job.progress, 0.0);
        assert_eq!(job.error, None);
    }

    #[test]
    fn backend_retry_reports_upstream_missing_project_text() {
        let root = temp_dir("retry-missing-project");
        let job_id = {
            let store = open_store(&root);
            let project = project(&store, "工程");
            // 不写工程行 → `generation_project(id)` 报 `generation_project_missing`。
            seed_failed_job(&store, &project).id
        };
        let mut backend = GenerationTaskBackend::for_data_dir(&root);
        assert_eq!(backend.retry(&job_id).unwrap_err(), "AI 创作项目不存在");
    }

    #[test]
    fn backend_retry_without_runtime_keeps_project_and_reports_upstream_text() {
        let root = temp_dir("retry-runtime");
        let job_id = {
            let store = open_store(&root);
            let project = project(&store, "工程");
            store.save_generation_project(&project).unwrap();
            seed_failed_job(&store, &project).id
        };
        let mut backend = GenerationTaskBackend::for_data_dir(&root);
        let error = backend.retry(&job_id).unwrap_err();
        // 临时数据目录里没有接受 H3 社区许可的回执：`submit` 先过 `check_setup`，
        // 文案与上游 `h3_license_required` 一致。
        assert_eq!(error, "使用前请阅读并接受 MiniMax H3 社区许可");
        let store = open_store(&root);
        assert_eq!(
            store.generation_projects().unwrap().len(),
            1,
            "重试先保存工程（上游 `generation.start` 同语义）"
        );
        assert_eq!(
            store.generation_jobs().unwrap().len(),
            1,
            "编译/环境校验失败时不应新建任务"
        );
    }

    #[test]
    fn backend_open_result_reports_upstream_asset_missing_text() {
        let root = temp_dir("open-missing");
        let job_id = {
            let store = open_store(&root);
            let project = project(&store, "工程");
            store.save_generation_project(&project).unwrap();
            let mut succeeded = running_job(&project.id, &generator_id(&project));
            succeeded
                .finish_succeeded("22222222-2222-4222-8222-222222222222")
                .unwrap();
            store.save_generation_job(&succeeded).unwrap();
            succeeded.id
        };
        let opened = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
        let probe = opened.clone();
        let mut backend = GenerationTaskBackend::for_data_dir(&root).with_opener(move |path| {
            probe.lock().unwrap().push(path.to_path_buf());
            Ok(())
        });
        let error = backend.open_result(&job_id).unwrap_err();
        assert_eq!(error, "素材文件不存在，请重新导入");
        assert!(opened.lock().unwrap().is_empty(), "缺失结果不应调用打开器");

        // 文件被清理但行仍在 → 同一条上游 `asset_missing` 文案。
        let store = open_store(&root);
        let project = project(&store, "工程");
        store.save_generation_project(&project).unwrap();
        let succeeded = succeeded_job(&store, &project);
        store.save_generation_job(&succeeded).unwrap();
        std::fs::remove_file(store.root().join("assets").join("out.mp4")).unwrap();
        let error = backend.open_result(&succeeded.id).unwrap_err();
        assert_eq!(error, "素材文件不存在，请重新导入");
        assert!(
            opened.lock().unwrap().is_empty(),
            "行在但文件缺失也不应打开"
        );
    }

    #[test]
    fn backend_open_result_hands_present_asset_path_to_opener() {
        let root = temp_dir("open-ready");
        let job_id = {
            let store = open_store(&root);
            let project = project(&store, "工程");
            store.save_generation_project(&project).unwrap();
            let succeeded = succeeded_job(&store, &project);
            store.save_generation_job(&succeeded).unwrap();
            succeeded.id
        };
        let opened = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
        let probe = opened.clone();
        let mut backend = GenerationTaskBackend::for_data_dir(&root).with_opener(move |path| {
            probe.lock().unwrap().push(path.to_path_buf());
            Ok(())
        });
        backend.open_result(&job_id).expect("结果可打开");
        let paths = opened.lock().unwrap().clone();
        assert_eq!(paths.len(), 1);
        assert_eq!(
            paths[0].file_name().and_then(|name| name.to_str()),
            Some("out.mp4")
        );
        assert!(paths[0].is_file());
    }

    #[test]
    fn backend_reports_missing_result_job_without_output_asset() {
        let root = temp_dir("no-result");
        let job_id = {
            let store = open_store(&root);
            let project = project(&store, "工程");
            let queued = job(&project.id, &generator_id(&project));
            store.save_generation_job(&queued).unwrap();
            queued.id
        };
        let mut backend = GenerationTaskBackend::for_data_dir(&root);
        assert_eq!(backend.open_result(&job_id).unwrap_err(), MSG_NO_RESULT);
    }

    // -- 假后端：worker 语义 ---------------------------------------------

    #[derive(Default)]
    struct FakeState {
        jobs: Vec<TaskJob>,
        calls: Vec<String>,
        error: Option<String>,
        delay: Duration,
        shutdown_calls: usize,
        open_failures: usize,
    }

    struct FakeBackend {
        state: Arc<Mutex<FakeState>>,
    }

    impl FakeBackend {
        fn state(&self) -> std::sync::MutexGuard<'_, FakeState> {
            self.state.lock().unwrap_or_else(|error| error.into_inner())
        }
    }

    impl TaskBackend for FakeBackend {
        fn snapshot(&mut self) -> Result<TaskCenterData, String> {
            let delay = self.state().delay;
            if delay > Duration::ZERO {
                thread::sleep(delay);
            }
            let state = self.state();
            if let Some(error) = state.error.clone() {
                return Err(error);
            }
            Ok(TaskCenterData {
                jobs: state.jobs.clone(),
            })
        }

        fn cancel(&mut self, job_id: &str) -> Result<(), String> {
            self.state().calls.push(format!("cancel:{job_id}"));
            let error = self.state().error.clone();
            match error {
                Some(error) => Err(error),
                None => Ok(()),
            }
        }

        fn retry(&mut self, job_id: &str) -> Result<(), String> {
            self.state().calls.push(format!("retry:{job_id}"));
            Ok(())
        }

        fn open_result(&mut self, job_id: &str) -> Result<(), String> {
            self.state().calls.push(format!("open:{job_id}"));
            Ok(())
        }

        fn shutdown(&mut self) -> Result<(), String> {
            self.state().shutdown_calls += 1;
            Ok(())
        }
    }

    fn fake_worker(configure: impl FnOnce(&mut FakeState)) -> (TaskWorker, Arc<Mutex<FakeState>>) {
        let state = Arc::new(Mutex::new(FakeState::default()));
        configure(&mut state.lock().unwrap_or_else(|error| error.into_inner()));
        let backend_state = state.clone();
        let worker = TaskWorker::with_factory(
            Box::new(move || {
                Ok(Box::new(FakeBackend {
                    state: backend_state,
                }) as Box<dyn TaskBackend>)
            }),
            Box::new(|| {}),
        );
        (worker, state)
    }

    fn wait_event(worker: &mut TaskWorker, timeout: Duration) -> TaskEvent {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(event) = worker.try_recv() {
                return event;
            }
            assert!(Instant::now() < deadline, "等待 worker 事件超时");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn sample_job(id: &str, state: JobState) -> TaskJob {
        TaskJob {
            id: id.to_string(),
            project_name: Some("工程".into()),
            created_at: "2026-11-29T04:02:31.000Z".into(),
            stage: "引擎正在生成".into(),
            state,
            progress: 0.5,
            error: None,
            input: None,
            result: TaskResult::None,
        }
    }

    #[test]
    fn worker_returns_snapshot_before_slow_backend_finishes() {
        let (mut worker, probe) = fake_worker(|state| {
            state.delay = Duration::from_millis(250);
            state.jobs = vec![sample_job("job-a", JobState::Running)];
        });
        let started = Instant::now();
        let seq = worker.enqueue(TaskCommand::Refresh).expect("入队刷新");
        let enqueue_elapsed = started.elapsed();
        assert!(
            enqueue_elapsed < Duration::from_millis(100),
            "UI 入队不应等待生成域读取，实测 {enqueue_elapsed:?}"
        );
        let event = wait_event(&mut worker, Duration::from_secs(3));
        assert!(
            started.elapsed() >= Duration::from_millis(200),
            "慢读取应在 worker 线程耗时"
        );
        match event {
            TaskEvent::Snapshot {
                seq: event_seq,
                data,
            } => {
                assert_eq!(event_seq, seq);
                let data = data.expect("任务列表");
                assert_eq!(data.jobs.len(), 1);
                assert!(data.has_active());
            }
            other => panic!("意外事件: {other:?}"),
        }
        let calls = probe.lock().unwrap().calls.clone();
        assert!(calls.is_empty(), "刷新不应触发操作命令：{calls:?}");
        assert!(worker.shutdown_bounded(Duration::from_secs(1)));
    }

    #[test]
    fn worker_executes_ops_serially_and_reports_fresh_data() {
        let (mut worker, probe) = fake_worker(|state| {
            state.jobs = vec![sample_job("job-a", JobState::Failed)];
        });
        let cancel = worker
            .enqueue(TaskCommand::Cancel {
                job_id: "job-a".into(),
            })
            .expect("入队取消");
        let retry = worker
            .enqueue(TaskCommand::Retry {
                job_id: "job-a".into(),
            })
            .expect("入队重试");
        for expected_seq in [cancel, retry] {
            match wait_event(&mut worker, Duration::from_secs(3)) {
                TaskEvent::Op {
                    seq,
                    op,
                    job_id,
                    result,
                    data,
                } => {
                    assert_eq!(seq, expected_seq);
                    assert_eq!(job_id, "job-a");
                    assert!(result.is_ok(), "result = {result:?}");
                    assert!(data.is_ok());
                    assert!(matches!(op, TaskOp::Cancel | TaskOp::Retry));
                }
                other => panic!("意外事件: {other:?}"),
            }
        }
        let calls = probe.lock().unwrap().calls.clone();
        assert_eq!(calls, vec!["cancel:job-a", "retry:job-a"]);
        assert!(worker.shutdown_bounded(Duration::from_secs(1)));
    }

    #[test]
    fn worker_reports_backend_error_text_verbatim() {
        let (mut worker, _) = fake_worker(|state| {
            state.error = Some("生成任务不存在".into());
        });
        worker
            .enqueue(TaskCommand::Cancel {
                job_id: "job-x".into(),
            })
            .expect("入队取消");
        match wait_event(&mut worker, Duration::from_secs(3)) {
            TaskEvent::Op { result, data, .. } => {
                assert_eq!(result.unwrap_err(), "生成任务不存在");
                assert_eq!(data.unwrap_err(), "生成任务不存在");
            }
            other => panic!("意外事件: {other:?}"),
        }
        assert!(worker.shutdown_bounded(Duration::from_secs(1)));
    }

    #[test]
    fn worker_reports_backend_open_failure_once_and_keeps_running() {
        let state = Arc::new(Mutex::new(FakeState::default()));
        let worker_state = state.clone();
        let mut worker = TaskWorker::with_factory(
            Box::new(move || {
                worker_state.lock().unwrap().open_failures += 1;
                Err("Store 打不开".to_string())
            }),
            Box::new(|| {}),
        );
        worker.enqueue(TaskCommand::Refresh).expect("入队刷新");
        match wait_event(&mut worker, Duration::from_secs(3)) {
            TaskEvent::Error { message, .. } => {
                assert_eq!(message, "生成任务数据不可用：Store 打不开");
            }
            other => panic!("意外事件: {other:?}"),
        }
        // 第二次命令沿用同一条错误（不重复尝试打开）。
        worker
            .enqueue(TaskCommand::Cancel {
                job_id: "job-a".into(),
            })
            .expect("入队取消");
        match wait_event(&mut worker, Duration::from_secs(3)) {
            TaskEvent::Error { message, .. } => {
                assert_eq!(message, "生成任务数据不可用：Store 打不开")
            }
            other => panic!("意外事件: {other:?}"),
        }
        assert_eq!(state.lock().unwrap().open_failures, 1);
        assert!(worker.shutdown_bounded(Duration::from_secs(1)));
    }

    #[test]
    fn worker_shutdown_joins_and_closes_backend() {
        let (mut worker, state) = fake_worker(|_| {});
        worker.enqueue(TaskCommand::Refresh).expect("入队刷新");
        assert!(worker.started());
        let _ = wait_event(&mut worker, Duration::from_secs(3));
        assert!(worker.shutdown_bounded(Duration::from_secs(1)));
        assert_eq!(state.lock().unwrap().shutdown_calls, 1);
        // 关闭后的命令被拒绝。
        assert!(worker.enqueue(TaskCommand::Refresh).is_err());
    }

    // -- 命令队列 --------------------------------------------------------

    fn message(seq: u64, command: TaskCommand) -> WorkerMessage {
        WorkerMessage { seq, command }
    }

    #[test]
    fn queue_keeps_only_latest_refresh() {
        let mut queue = CommandQueue::default();
        assert!(queue.push(message(1, TaskCommand::Refresh)));
        assert!(queue.push(message(2, TaskCommand::Refresh)));
        assert!(queue.push(message(3, TaskCommand::Refresh)));
        assert_eq!(queue.pop().map(|queued| queued.seq), Some(3));
        assert!(queue.pop().is_none());
    }

    #[test]
    fn queue_dedupes_identical_ops_but_keeps_distinct_ones() {
        let mut queue = CommandQueue::default();
        let cancel = TaskCommand::Cancel {
            job_id: "job-a".into(),
        };
        assert!(queue.push(message(1, cancel.clone())));
        assert!(!queue.push(message(2, cancel.clone())), "重复取消应被丢弃");
        assert!(!queue.push(message(3, cancel)));
        assert!(queue.push(message(
            4,
            TaskCommand::Retry {
                job_id: "job-a".into()
            }
        )));
        assert!(queue.push(message(
            5,
            TaskCommand::OpenResult {
                job_id: "job-a".into()
            }
        )));
        assert!(queue.push(message(
            6,
            TaskCommand::Retry {
                job_id: "job-b".into()
            }
        )));
        let seqs: Vec<u64> = std::iter::from_fn(|| queue.pop().map(|queued| queued.seq)).collect();
        assert_eq!(seqs, vec![1, 4, 5, 6]);
    }

    #[test]
    fn queue_keeps_ops_ahead_of_a_later_refresh() {
        let mut queue = CommandQueue::default();
        assert!(queue.push(message(
            1,
            TaskCommand::Cancel {
                job_id: "job-a".into()
            }
        )));
        assert!(queue.push(message(2, TaskCommand::Refresh)));
        let seqs: Vec<u64> = std::iter::from_fn(|| queue.pop().map(|queued| queued.seq)).collect();
        assert_eq!(seqs, vec![1, 2], "操作不能被刷新挤出队列");
    }

    #[test]
    fn queue_shutdown_clears_pending_and_rejects_late_commands() {
        let mut queue = CommandQueue::default();
        assert!(queue.push(message(1, TaskCommand::Refresh)));
        assert!(queue.push(message(2, TaskCommand::Shutdown)));
        assert!(!queue.push(message(3, TaskCommand::Refresh)));
        assert_eq!(queue.take_shutdown(), Some(2));
        assert!(queue.pop().is_none());
    }

    // -- UI 线程静态守护 --------------------------------------------------

    #[test]
    fn ui_thread_source_never_calls_synchronous_generation_apis() {
        let main = include_str!("main.rs");
        for needle in [
            "GenerationRuntime",
            "GenerationService",
            "GenerationTaskBackend",
            "generation_jobs(",
            "generation_projects(",
            "logic::generation",
            "fail_interrupted_generation_jobs",
            "task_center_worker::GenerationTaskBackend",
            "TaskWorker::new(logic",
        ] {
            assert!(
                !main.contains(needle),
                "UI 线程源码仍出现同步生成域调用/类型 `{needle}`；\
                 任务读取与取消/重试必须只经 task_center_worker 入队"
            );
        }
        // 只允许经 worker 的命令类型接线。
        for needle in ["TaskCommand::Refresh", "TaskCommand::Cancel", "task_worker"] {
            assert!(main.contains(needle), "UI 线程缺少 worker 接线 `{needle}`");
        }
    }
}
