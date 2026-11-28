//! 生成编排（P5b）：任务队列、状态机、进度/注意事件、取消与关闭。
//!
//! 规范来源：`packages/generation/service.ts`（225 行）与
//! `packages/generation/activity-watch.ts`。这一层是**同步纯逻辑**：
//!
//! - `submit` 只入队（写 `generation_jobs`，状态 `queued`），返回任务；
//! - `run_next` 同步执行队列里最早的一条，通过 [`GenerationEvent`] 汇报状态；
//! - `cancel` 对排队任务直接取消；对正在运行的任务请求取消（`CancelToken`），
//!   `run_next` 结束时落盘为 `cancelled`；
//! - 进度事件包含活动/状态查询不可用语义（[`GenerationActivityWatch`] 的移植），
//!   长时间无进展时产生 [`GenerationAttention`]。
//!
//! 应用层不启动后台线程（P5b 边界）：UI/命令层可在自己的节拍上调用
//! `run_next`，或用 [`GenerationService::active_cancel_token`] 在别的线程取消。

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::Serialize;

use crate::logic::assets::{AssetService, AssetSource, ImportOptions};
use crate::logic::generation::backend::{
    CancelToken, GenerationBackend, GenerationInput, GenerationProgress,
    ScheduledGenerationBackend, SerialInferenceResource,
};
use crate::logic::generation::comfyui::{ComfyUIBackend, Endpoint};
use crate::logic::generation::graph::{compile_h3_project, AssetRef, GenerationResolver};
use crate::logic::generation::job::{
    GenerationAttention, GenerationAttentionReason, GenerationJob, GenerationJobState,
    GenerationPackageRef,
};
use crate::logic::generation::project::{
    GenerationNode, GenerationProject, GenerationProjectRecord, H3Variant, ReferenceKind,
};
use crate::logic::generation::runtime::{H3RuntimeStatus, H3SetupStatus};
use crate::logic::generation::{
    GenerationError, GenerationPaths, CODE_GENERATION_JOB_MISSING, CODE_H3_LICENSE_REQUIRED,
    CODE_H3_MODEL_MISSING, CODE_H3_RUNTIME_ERROR, CODE_H3_RUNTIME_MISSING,
    CODE_H3_WORKFLOW_MISSING, MSG_JOB_MISSING,
};
use crate::logic::store::contracts::{asset_kind, asset_name, now_iso};
use crate::logic::store::Store;

/// 队列里等待最久的任务（按 `createdAt` 升序，同刻按 id）。
fn next_queued(store: &Store) -> Result<Option<GenerationJob>, GenerationError> {
    let mut jobs = store
        .generation_jobs()?
        .into_iter()
        .filter(|job| job.state == GenerationJobState::Queued)
        .collect::<Vec<_>>();
    jobs.sort_by(|left, right| {
        left.created_at
            .cmp(&right.created_at)
            .then(left.id.cmp(&right.id))
    });
    Ok(jobs.into_iter().next())
}

/// 素材导入端口（生成结果 → 素材库）。
pub trait OutputImport {
    /// 导入一个结果文件，返回素材 id。
    fn import(&self, path: &Path, cancel: &CancelToken) -> Result<String, GenerationError>;
}

/// 默认导入：走 P3 的 [`AssetService`]（`source = generated`）。
pub struct DefaultOutputImport<'a> {
    /// Store（素材行与文件登记）。
    pub store: &'a Store,
}

impl OutputImport for DefaultOutputImport<'_> {
    fn import(&self, path: &Path, _cancel: &CancelToken) -> Result<String, GenerationError> {
        let asset = AssetService::new(self.store).import(
            path,
            &ImportOptions::default().with_source(AssetSource::Generated),
        )?;
        Ok(asset.id)
    }
}

/// 服务层事件（`changed()` 的增量版本；P5b 不落 UI）。
#[derive(Debug, Clone, PartialEq)]
pub enum GenerationEvent {
    /// 任务状态整体更新（排队/完成/失败/取消/进度节流后的快照）。
    Job(GenerationJob),
    /// 进度变化（已节流）。
    Progress {
        /// 任务 id。
        job_id: String,
        /// 状态。
        state: GenerationJobState,
        /// 进度。
        progress: f64,
        /// 阶段。
        stage: String,
        /// 是否是活动信号（未节流）。
        activity: bool,
    },
    /// 引擎状态查询不可用/恢复。
    StatusUnavailable {
        /// 任务 id。
        job_id: String,
        /// 是否不可用。
        unavailable: bool,
    },
    /// 长时间没有进展。
    Attention(GenerationAttention),
    /// 注意事件已清除（恢复进展/用户继续等待）。
    AttentionCleared {
        /// 任务 id。
        job_id: String,
    },
    /// 运行环境状态变化。
    Runtime(H3RuntimeStatus),
}

/// 快照（`GenerationService.snapshot()` 的 P5b 子集）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerationSnapshot {
    /// 工程。
    pub projects: Vec<GenerationProjectRecord>,
    /// 任务。
    pub jobs: Vec<GenerationJob>,
    /// 运行环境。
    pub runtime: H3RuntimeStatus,
    /// 注意事件。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attention: Option<GenerationAttention>,
}

/// 正在运行的任务。
#[derive(Debug, Clone)]
struct ActiveJob {
    job_id: String,
    cancel: CancelToken,
}

/// 活动/注意监听（`GenerationActivityWatch` 的移植；时钟注入便于测试）。
#[derive(Debug, Clone)]
pub(crate) struct GenerationActivityWatch {
    job_id: String,
    last_activity: i64,
    remind_after: i64,
    detailed: bool,
    signature: String,
    stage: String,
    pending: Option<GenerationAttention>,
    status_unavailable: bool,
}

impl GenerationActivityWatch {
    /// 新建（`new GenerationActivityWatch(jobId, clock)`）。
    pub(crate) fn new(job_id: impl Into<String>, now: i64) -> Self {
        Self {
            job_id: job_id.into(),
            last_activity: now,
            remind_after: 0,
            detailed: false,
            signature: String::new(),
            stage: "准备本地生成".to_string(),
            pending: None,
            status_unavailable: false,
        }
    }

    /// 当前注意事件。
    pub(crate) fn attention(&self) -> Option<&GenerationAttention> {
        self.pending.as_ref()
    }

    /// 观察一条进展；返回「注意事件被清除」。
    pub(crate) fn observe(
        &mut self,
        now: i64,
        stage: &str,
        signature: &str,
        detailed: bool,
    ) -> bool {
        if !detailed && signature == self.signature {
            return false;
        }
        if stage != self.stage {
            self.detailed = false;
        }
        self.stage = stage.to_string();
        self.signature = signature.to_string();
        self.detailed |= detailed;
        self.last_activity = now;
        if self.status_unavailable {
            return false;
        }
        self.remind_after = 0;
        let cleared = self.pending.is_some();
        if cleared {
            self.pending = None;
        }
        cleared
    }

    /// 检查是否该产生注意事件（10 分钟普通 / 3 分钟详细进度）。
    pub(crate) fn check(&mut self, now: i64) -> bool {
        let threshold = if self.detailed { 180_000 } else { 600_000 };
        if self.pending.is_some()
            || now < self.remind_after
            || (!self.status_unavailable && now - self.last_activity < threshold)
        {
            return false;
        }
        self.pending = Some(GenerationAttention {
            job_id: self.job_id.clone(),
            detected_at: iso_from_millis(now),
            last_activity_at: iso_from_millis(self.last_activity),
            stage: self.stage.clone(),
            reason: if self.status_unavailable {
                GenerationAttentionReason::StatusUnavailable
            } else {
                GenerationAttentionReason::NoProgress
            },
        });
        true
    }

    /// 状态查询不可用/恢复；返回「注意事件被清除」。
    pub(crate) fn connection(&mut self, now: i64, unavailable: bool) -> bool {
        self.status_unavailable = unavailable;
        if !unavailable
            && self.pending.as_ref().is_some_and(|attention| {
                attention.reason == GenerationAttentionReason::StatusUnavailable
            })
        {
            self.pending = None;
            return true;
        }
        if unavailable {
            self.check(now);
        }
        false
    }

    /// 用户选择继续等待：仅推迟提醒，不重置真实最后活动时间。
    pub(crate) fn continue_waiting(&mut self, now: i64, detected_at: &str) -> bool {
        if self
            .pending
            .as_ref()
            .map(|attention| attention.detected_at.as_str())
            != Some(detected_at)
        {
            return false;
        }
        self.pending = None;
        self.remind_after = now + 600_000;
        true
    }
}

/// `SystemTime` 毫秒 → ISO-8601（`new Date(ms).toISOString()` 等价）。
fn iso_from_millis(millis: i64) -> String {
    let seconds = millis.div_euclid(1_000);
    let sub = millis.rem_euclid(1_000);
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
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{sub:03}Z",
        rest / 3_600,
        (rest % 3_600) / 60,
        rest % 60
    )
}

/// 生成编排服务。
pub struct GenerationService<B: GenerationBackend> {
    backend: B,
    runtime: H3RuntimeStatus,
    closing: bool,
    submitting: HashSet<String>,
    active: Option<ActiveJob>,
    active_watch: Arc<Mutex<Option<GenerationActivityWatch>>>,
    clock: Box<dyn Fn() -> i64 + Send + Sync>,
}

impl<B: GenerationBackend> GenerationService<B> {
    /// 默认时钟（Unix 毫秒）。
    pub fn new(backend: B) -> Self {
        Self::with_clock(backend, || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_millis() as i64)
                .unwrap_or(0)
        })
    }

    /// 注入时钟（活动监听/时间戳测试）。
    pub fn with_clock(backend: B, clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        Self {
            backend,
            runtime: H3RuntimeStatus::missing(),
            closing: false,
            submitting: HashSet::new(),
            active: None,
            active_watch: Arc::new(Mutex::new(None)),
            clock: Box::new(clock),
        }
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    fn lock_watch(&self) -> MutexGuard<'_, Option<GenerationActivityWatch>> {
        self.active_watch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 内层后端。
    pub fn backend(&self) -> &B {
        &self.backend
    }

    /// 内层后端（可变）。
    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    /// 缓存的运行环境状态（`probe`/`activate`/任务结束后刷新）。
    pub fn runtime(&self) -> &H3RuntimeStatus {
        &self.runtime
    }

    /// 是否正在关闭。
    pub fn closing(&self) -> bool {
        self.closing
    }

    /// 当前任务 id。
    pub fn active_job(&self) -> Option<&str> {
        self.active.as_ref().map(|active| active.job_id.as_str())
    }

    /// 当前任务的取消令牌（可从其它线程取消）。
    pub fn active_cancel_token(&self) -> Option<CancelToken> {
        self.active.as_ref().map(|active| active.cancel.clone())
    }

    /// 注意事件（只在任务运行期间存在）。
    pub fn attention(&self) -> Option<GenerationAttention> {
        self.lock_watch()
            .as_ref()
            .and_then(|watch| watch.attention().cloned())
    }

    fn require_open(&self) -> Result<(), GenerationError> {
        if self.closing {
            Err(GenerationError::new(
                crate::logic::generation::CODE_CLOSING,
                "应用正在退出",
            ))
        } else {
            Ok(())
        }
    }

    /// 探测运行环境（`GenerationService.probe`）。
    pub fn probe(&mut self) -> Result<H3RuntimeStatus, GenerationError> {
        let status = self.backend.status()?;
        self.runtime = status.clone();
        Ok(status)
    }

    /// 切换生成包（`GenerationService.activate`）。
    pub fn activate(
        &mut self,
        store: &Store,
        package_id: &str,
    ) -> Result<H3RuntimeStatus, GenerationError> {
        let busy = self.active.is_some()
            || store
                .generation_jobs()?
                .iter()
                .any(|job| job.state.is_active());
        if busy {
            return Err(GenerationError::busy(
                "请等待当前生成任务结束后再切换生成包",
            ));
        }
        let status = self.backend.activate(package_id)?;
        self.runtime = status.clone();
        Ok(status)
    }

    /// 快照（`GenerationService.snapshot`）。
    pub fn snapshot(&self, store: &Store) -> Result<GenerationSnapshot, GenerationError> {
        Ok(GenerationSnapshot {
            projects: store.generation_projects()?,
            jobs: store.generation_jobs()?,
            runtime: self.runtime.clone(),
            attention: self.attention(),
        })
    }

    /// 保存工程（`GenerationService.save`）：进行中任务的输入被锁定。
    pub fn save(
        &mut self,
        store: &Store,
        project: &GenerationProject,
    ) -> Result<GenerationProjectRecord, GenerationError> {
        self.require_open()?;
        let jobs = store.generation_jobs()?;
        for job in jobs
            .iter()
            .filter(|job| job.project_id == project.id && job.state.is_active())
        {
            let previous = store.generation_project(&project.id)?;
            let before = previous.node(&job.node_id);
            let after = project.node(&job.node_id);
            let (Some(before), Some(after)) = (before, after) else {
                return Err(GenerationError::busy("请先取消生成任务，再删除对应节点"));
            };
            if before.kind() != crate::logic::generation::GenerationNodeKind::H3Generate
                || after.kind() != crate::logic::generation::GenerationNodeKind::H3Generate
            {
                return Err(GenerationError::busy("请先取消生成任务，再删除对应节点"));
            }
            if locked_parameters(before) != locked_parameters(after)
                || locked_references(&previous, &job.node_id)
                    != locked_references(project, &job.node_id)
            {
                return Err(GenerationError::busy(
                    "当前生成的输入已锁定，请在完成或取消后编辑",
                ));
            }
        }
        Ok(store.save_generation_project(project)?)
    }

    /// 删除工程（`GenerationService.delete`）。
    pub fn delete(&mut self, store: &Store, id: &str) -> Result<(), GenerationError> {
        self.require_open()?;
        let busy = store
            .generation_jobs()?
            .iter()
            .any(|job| job.project_id == id && job.state.is_active());
        if busy {
            return Err(GenerationError::busy("请先取消项目中的生成任务"));
        }
        store.delete_generation_project(id)?;
        Ok(())
    }

    /// 提交生成（`GenerationService.submit`）：保存工程、编译输入、入队。
    pub fn submit(
        &mut self,
        store: &Store,
        project: &GenerationProject,
        node_id: &str,
    ) -> Result<GenerationJob, GenerationError> {
        self.require_open()?;
        let key = format!("{}:{node_id}", project.id);
        let duplicate = self.submitting.contains(&key)
            || store.generation_jobs()?.iter().any(|job| {
                job.project_id == project.id && job.node_id == node_id && job.state.is_active()
            });
        if duplicate {
            return Err(GenerationError::busy(
                "这个节点已有生成任务，请等待完成或先取消",
            ));
        }
        self.submitting.insert(key.clone());
        let result = self.submit_inner(store, project, node_id);
        self.submitting.remove(&key);
        result
    }

    fn submit_inner(
        &mut self,
        store: &Store,
        project: &GenerationProject,
        node_id: &str,
    ) -> Result<GenerationJob, GenerationError> {
        let saved = store.save_generation_project(project)?;
        let resolver = StoreResolver {
            store,
            project_id: &saved.project.id,
        };
        let request = compile_h3_project(&saved.project, node_id, &resolver)?;
        if let Some(setup) = self.backend.setup_status() {
            check_setup(&setup, request.variant)?;
        }
        let runtime = self.backend.status()?;
        self.runtime = runtime.clone();
        match runtime.status {
            crate::logic::generation::H3RuntimeState::Missing => {
                return Err(GenerationError::new(
                    CODE_H3_RUNTIME_MISSING,
                    "尚未安装本地 H3 生成包；画布项目已经保存",
                ))
            }
            crate::logic::generation::H3RuntimeState::Error => {
                return Err(GenerationError::new(CODE_H3_RUNTIME_ERROR, runtime.detail))
            }
            _ => {}
        }
        let active_package = runtime.packages.iter().find(|package| package.active);
        let Some(active_package) = active_package else {
            return Err(GenerationError::new(
                CODE_H3_RUNTIME_MISSING,
                "尚未选择 H3 生成包；画布项目已经保存",
            ));
        };
        if !active_package.variants.contains(&request.variant) {
            return Err(GenerationError::new(
                CODE_H3_WORKFLOW_MISSING,
                format!("当前生成包不支持 {} 工作流", request.variant.label()),
            ));
        }
        // 输入里的本机路径在真正开始时才使用；这里先校验素材行存在。
        let _input = GenerationInput::from_request(&request, |asset_id| {
            store.asset_path(asset_id).map_err(GenerationError::from)
        })?;
        let waiting = self.active.is_some()
            || store
                .generation_jobs()?
                .iter()
                .any(|job| job.state.is_active());
        let stage = if waiting {
            "等待前一项生成"
        } else {
            "等待本地生成引擎"
        };
        let job = GenerationJob::queued(
            saved.project.id.clone(),
            node_id,
            request,
            GenerationPackageRef {
                id: active_package.id.clone(),
                version: active_package.version.clone(),
            },
            stage,
        );
        store.save_generation_job(&job)?;
        Ok(job)
    }

    /// 同步执行队列里最早的一条任务。
    pub fn run_next(
        &mut self,
        store: &Store,
        importer: &dyn OutputImport,
        sink: &mut dyn FnMut(GenerationEvent),
    ) -> Result<Option<GenerationJob>, GenerationError> {
        if self.closing {
            return Ok(None);
        }
        if self.active.is_some() {
            return Err(GenerationError::busy("已有生成任务正在运行"));
        }
        let Some(mut job) = next_queued(store)? else {
            return Ok(None);
        };
        let request = job
            .input
            .clone()
            .ok_or_else(|| GenerationError::invalid("生成任务缺少输入快照"))?;
        let input = GenerationInput::from_request(&request, |asset_id| {
            store.asset_path(asset_id).map_err(GenerationError::from)
        })?;
        let cancel = CancelToken::new();
        let watch = Arc::new(Mutex::new(Some(GenerationActivityWatch::new(
            job.id.clone(),
            self.now(),
        ))));
        self.active = Some(ActiveJob {
            job_id: job.id.clone(),
            cancel: cancel.clone(),
        });
        self.active_watch = watch.clone();
        job.transition(GenerationJobState::Preparing, "准备本地生成")?;
        job.set_progress(0.01, "准备本地生成")?;
        store.save_generation_job(&job)?;
        sink(GenerationEvent::Job(job.clone()));
        let executed = {
            let GenerationService { backend, clock, .. } = self;
            execute_job(
                backend,
                store,
                importer,
                &mut job,
                &input,
                &cancel,
                &watch,
                clock.as_ref(),
                sink,
            )
        };
        self.active = None;
        {
            let mut guard = self.lock_watch();
            *guard = None;
        }
        let final_job = match executed {
            Ok(output_asset_id) => {
                job.finish_succeeded(output_asset_id)?;
                job
            }
            Err(error) => {
                if cancel.is_cancelled() {
                    job.finish_cancelled()?;
                } else {
                    job.finish_failed(error.message.clone())?;
                }
                job
            }
        };
        store.save_generation_job(&final_job)?;
        sink(GenerationEvent::Job(final_job.clone()));
        if let Ok(status) = self.backend.status() {
            if status != self.runtime {
                self.runtime = status.clone();
                sink(GenerationEvent::Runtime(status));
            }
        }
        Ok(Some(final_job))
    }

    /// 取消任务（`GenerationService.cancel`）。
    pub fn cancel(
        &mut self,
        store: &Store,
        job_id: &str,
    ) -> Result<GenerationJob, GenerationError> {
        let mut job = store
            .generation_jobs()?
            .into_iter()
            .find(|job| job.id == job_id)
            .ok_or_else(|| GenerationError::new(CODE_GENERATION_JOB_MISSING, MSG_JOB_MISSING))?;
        if !job.state.is_active() {
            return Ok(job);
        }
        if self
            .active
            .as_ref()
            .is_some_and(|active| active.job_id == job_id)
        {
            if let Some(active) = &self.active {
                active.cancel.cancel();
            }
            job.transition(GenerationJobState::Cancelling, "正在取消，等待引擎清理")?;
            job.set_progress(job.progress, "正在取消，等待引擎清理")?;
            store.save_generation_job(&job)?;
            return Ok(job);
        }
        job.transition(GenerationJobState::Cancelled, "已取消")?;
        job.progress = 0.0;
        job.error = None;
        store.save_generation_job(&job)?;
        Ok(job)
    }

    /// 用户选择继续等待（`GenerationService.continueWaiting`）。
    pub fn continue_waiting(
        &self,
        job_id: &str,
        detected_at: &str,
    ) -> Result<bool, GenerationError> {
        if self.active.as_ref().map(|active| active.job_id.as_str()) != Some(job_id) {
            return Ok(false);
        }
        let mut guard = self.lock_watch();
        let Some(watch) = guard.as_mut() else {
            return Ok(false);
        };
        Ok(watch.continue_waiting(self.now(), detected_at))
    }

    /// 关闭服务（`GenerationService.close`）：排队任务取消、当前任务请求取消。
    pub fn close(&mut self, store: &Store) -> Result<(), GenerationError> {
        self.closing = true;
        for mut job in store
            .generation_jobs()?
            .into_iter()
            .filter(|job| job.state == GenerationJobState::Queued)
        {
            job.transition(GenerationJobState::Cancelled, "应用退出，任务已取消")?;
            job.progress = 0.0;
            job.error = None;
            store.save_generation_job(&job)?;
        }
        if let Some(active) = &self.active {
            active.cancel.cancel();
        }
        self.backend.close()?;
        Ok(())
    }
}

/// 默认生产组合：ComfyUI 后端 + 串行推理资源。
pub type DefaultGenerationBackend =
    ScheduledGenerationBackend<ComfyUIBackend, SerialInferenceResource>;
/// 应用层使用的生成服务。
pub type GenerationRuntime = GenerationService<DefaultGenerationBackend>;

impl GenerationRuntime {
    /// 按数据根构造默认服务（不启动进程、不建目录）。
    pub fn for_data_dir(data_root: impl AsRef<Path>) -> Self {
        let backend = ScheduledGenerationBackend::new(
            ComfyUIBackend::new(GenerationPaths::new(data_root)),
            SerialInferenceResource::default(),
        );
        Self::new(backend)
    }
}

fn check_setup(setup: &H3SetupStatus, variant: H3Variant) -> Result<(), GenerationError> {
    if !setup.license_accepted {
        return Err(GenerationError::new(
            CODE_H3_LICENSE_REQUIRED,
            "使用前请阅读并接受 MiniMax H3 社区许可",
        ));
    }
    if let Some(profile) = setup
        .profiles
        .iter()
        .find(|profile| profile.variant == variant)
    {
        if !profile.ready {
            return Err(GenerationError::new(
                CODE_H3_MODEL_MISSING,
                format!("请先安装{} H3 模型", variant.label()),
            ));
        }
    }
    Ok(())
}

fn locked_parameters(node: &GenerationNode) -> Option<String> {
    node.h3_params().map(|params| {
        serde_json::json!([
            params.prompt.unwrap_or(""),
            params.variant,
            params.duration_seconds,
            params.aspect_ratio.as_str(),
            params.resolution.map(|resolution| resolution.as_str()),
            params.seed
        ])
        .to_string()
    })
}

fn locked_references(project: &GenerationProject, node_id: &str) -> String {
    let mut references = project
        .edges
        .iter()
        .filter(|edge| edge.target == node_id)
        .map(|edge| {
            (
                edge.source.clone(),
                edge.role
                    .map(|role| role.as_str())
                    .unwrap_or("")
                    .to_string(),
            )
        })
        .collect::<Vec<_>>();
    references.sort_by(|left, right| left.0.cmp(&right.0));
    serde_json::to_string(&references).unwrap_or_default()
}

/// 执行一条任务：后端运行 + 进度事件 + 结果导入。
#[allow(clippy::too_many_arguments)]
fn execute_job<B: GenerationBackend>(
    backend: &mut B,
    store: &Store,
    importer: &dyn OutputImport,
    job: &mut GenerationJob,
    input: &GenerationInput,
    cancel: &CancelToken,
    watch: &Arc<Mutex<Option<GenerationActivityWatch>>>,
    clock: &(dyn Fn() -> i64 + Send + Sync),
    sink: &mut dyn FnMut(GenerationEvent),
) -> Result<String, GenerationError> {
    let job_id = job.id.clone();
    let mut last_write = 0i64;
    let mut last_stage = String::new();
    let mut last_unavailable: Option<bool> = None;
    let mut last_attention = String::new();
    let mut report = |progress: GenerationProgress| {
        if cancel.is_cancelled() {
            return;
        }
        let now = clock();
        let mut attention: Option<GenerationAttention> = None;
        let mut cleared = false;
        let mut unavailable_event = None;
        {
            let mut guard = watch
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(watch) = guard.as_mut() {
                if let Some(unavailable) = progress.status_unavailable {
                    let changed = watch.connection(now, unavailable);
                    if last_unavailable != Some(unavailable) {
                        last_unavailable = Some(unavailable);
                        unavailable_event = Some(unavailable);
                    }
                    if changed {
                        cleared = true;
                    }
                } else {
                    let signature = format!("{}:{}", progress.stage, progress.progress);
                    if watch.observe(now, &progress.stage, &signature, progress.activity) {
                        cleared = true;
                    }
                    watch.check(now);
                }
                attention = watch.attention().cloned();
            }
        }
        if let Some(unavailable) = unavailable_event {
            sink(GenerationEvent::StatusUnavailable {
                job_id: job_id.clone(),
                unavailable,
            });
        }
        if cleared {
            last_attention.clear();
            sink(GenerationEvent::AttentionCleared {
                job_id: job_id.clone(),
            });
        }
        if let Some(attention) = attention {
            if last_attention != attention.detected_at {
                last_attention = attention.detected_at.clone();
                sink(GenerationEvent::Attention(attention));
            }
        }
        if progress.status_unavailable.is_some() || progress.activity {
            return;
        }
        if progress.stage == last_stage && progress.progress < 1.0 && now - last_write < 300 {
            return;
        }
        last_write = now;
        last_stage = progress.stage.clone();
        if progress.progress >= 0.1 && job.state == GenerationJobState::Preparing {
            let _ = job.transition(GenerationJobState::Running, &progress.stage);
        }
        if job.set_progress(progress.progress, &progress.stage).is_ok() {
            let _ = store.save_generation_job(job);
            sink(GenerationEvent::Progress {
                job_id: job_id.clone(),
                state: job.state,
                progress: job.progress,
                stage: job.stage.clone(),
                activity: false,
            });
        }
    };
    let result = backend.run(&job_id, input, &mut report, cancel);
    drop(report);
    let result = result?;
    cancel.check()?;
    if let Ok(mut guard) = watch.lock() {
        if let Some(watch) = guard.as_mut() {
            watch.observe(clock(), "校验并保存视频", "import", false);
        }
    }
    job.set_progress(0.97, "校验并保存视频")?;
    store.save_generation_job(job)?;
    sink(GenerationEvent::Job(job.clone()));
    let asset_id = importer.import(&result.path, cancel)?;
    if result.disposable {
        std::fs::remove_file(&result.path).ok();
    }
    Ok(asset_id)
}

/// Store 支持的素材/上游输出解析（`GenerationService.latestOutput` + `store.asset`）。
struct StoreResolver<'a> {
    store: &'a Store,
    project_id: &'a str,
}

impl GenerationResolver for StoreResolver<'_> {
    fn asset(&self, asset_id: &str) -> Option<AssetRef> {
        let asset = self.store.asset(asset_id).ok()?;
        let kind = match asset_kind(&asset)? {
            "image" => ReferenceKind::Image,
            "video" => ReferenceKind::Video,
            "audio" => ReferenceKind::Audio,
            _ => return None,
        };
        Some(AssetRef {
            kind,
            asset_id: asset_id.to_string(),
            name: asset_name(&asset).unwrap_or_default().to_string(),
        })
    }

    fn output(&self, generator_id: &str) -> Option<AssetRef> {
        let jobs = self.store.generation_jobs().ok()?;
        let mut completed = jobs
            .iter()
            .filter(|job| {
                job.project_id == self.project_id
                    && job.node_id == generator_id
                    && job.state == GenerationJobState::Succeeded
                    && job.output_asset_id.is_some()
            })
            .collect::<Vec<_>>();
        completed.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
        let output = completed.first()?.output_asset_id.as_deref()?;
        let resolved = self.asset(output)?;
        (resolved.kind == ReferenceKind::Video).then_some(resolved)
    }
}

/// 测试/诊断：可注入的时钟单元。
#[derive(Debug, Default)]
pub struct TestClock {
    millis: AtomicI64,
}

impl TestClock {
    /// 新时钟。
    pub fn new(millis: i64) -> Arc<Self> {
        Arc::new(Self {
            millis: AtomicI64::new(millis),
        })
    }

    /// 当前毫秒。
    pub fn get(&self) -> i64 {
        self.millis.load(Ordering::SeqCst)
    }

    /// 前进。
    pub fn advance(&self, millis: i64) {
        self.millis.fetch_add(millis, Ordering::SeqCst);
    }
}

/// 端点辅助（Application 诊断用）。
pub fn default_endpoint() -> Endpoint {
    Endpoint::new_loopback(crate::logic::generation::MANAGED_PORT)
}

/// 当前时间戳（服务测试/诊断用）。
pub fn timestamp() -> String {
    now_iso()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::generation::backend::{
        GenerationBackend, GenerationProgress, GenerationResult,
    };
    use crate::logic::generation::project::{
        create_generation_project, GenerationNodeKind, H3Variant,
    };
    use crate::logic::generation::runtime::{
        GenerationPackageInfo, H3RuntimeState, H3RuntimeStatus,
    };
    use crate::logic::store::{Store, StoreOptions};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    const ASSET: &str = "88888888-8888-4888-8888-888888888888";

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "generation-service-{tag}-{}-{}",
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

    fn ready_runtime() -> H3RuntimeStatus {
        H3RuntimeStatus {
            status: H3RuntimeState::Ready,
            label: "H3 本地生成已就绪".into(),
            detail: "test".into(),
            endpoint: "http://127.0.0.1:8189".into(),
            active_package_id: Some("minimax-h3-native".into()),
            packages: vec![GenerationPackageInfo {
                id: "minimax-h3-native".into(),
                name: "MiniMax H3".into(),
                version: "1.0.7".into(),
                model: "MiniMax-H3".into(),
                variants: vec![H3Variant::Fl2va, H3Variant::Ref2va],
                active: true,
            }],
            setup: None,
        }
    }

    struct FakeBackend {
        status: H3RuntimeStatus,
        progress: Vec<GenerationProgress>,
        outcome: FakeOutcome,
        clock: Option<Arc<TestClock>>,
        cancel_after_progress: Option<usize>,
        setup: Option<H3SetupStatus>,
    }

    enum FakeOutcome {
        Success,
        Failure,
    }

    impl FakeBackend {
        fn new() -> Self {
            Self {
                status: ready_runtime(),
                progress: vec![
                    GenerationProgress::new(0.2, "启动本地生成引擎"),
                    GenerationProgress::new(0.5, "引擎正在生成"),
                ],
                outcome: FakeOutcome::Success,
                clock: None,
                cancel_after_progress: None,
                setup: None,
            }
        }
    }

    impl GenerationBackend for FakeBackend {
        fn status(&mut self) -> Result<H3RuntimeStatus, GenerationError> {
            Ok(self.status.clone())
        }

        fn activate(&mut self, _package_id: &str) -> Result<H3RuntimeStatus, GenerationError> {
            Ok(self.status.clone())
        }

        fn setup_status(&self) -> Option<H3SetupStatus> {
            self.setup.clone()
        }

        fn run(
            &mut self,
            _job_id: &str,
            _input: &GenerationInput,
            on_progress: &mut dyn FnMut(GenerationProgress),
            cancel: &CancelToken,
        ) -> Result<GenerationResult, GenerationError> {
            for (index, progress) in self.progress.iter().enumerate() {
                on_progress(progress.clone());
                if let Some(clock) = &self.clock {
                    clock.advance(11 * 60 * 1000);
                }
                if self.cancel_after_progress == Some(index + 1) {
                    cancel.cancel();
                }
            }
            match self.outcome {
                FakeOutcome::Success => Ok(GenerationResult {
                    path: PathBuf::from("result.mp4"),
                    disposable: false,
                }),
                FakeOutcome::Failure => Err(GenerationError::engine("fake failure")),
            }
        }

        fn close(&mut self) -> Result<(), GenerationError> {
            Ok(())
        }
    }

    struct FakeImport {
        id: String,
    }

    impl OutputImport for FakeImport {
        fn import(&self, _path: &Path, _cancel: &CancelToken) -> Result<String, GenerationError> {
            Ok(self.id.clone())
        }
    }

    fn importer() -> FakeImport {
        FakeImport {
            id: ASSET.to_string(),
        }
    }

    fn project_with_prompt() -> GenerationProject {
        let mut project = create_generation_project("测试");
        if let Some(node) = project
            .nodes
            .iter_mut()
            .find(|node| node.kind() == GenerationNodeKind::Prompt)
        {
            if let crate::logic::generation::GenerationNode::Prompt { text, .. } = node {
                *text = "一只猫".into();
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

    #[test]
    fn submit_queues_and_run_next_succeeds() {
        let root = temp_dir("success");
        let store = open_store(&root);
        let mut service = GenerationService::new(FakeBackend::new());
        let project = project_with_prompt();
        let generator = generator_id(&project);
        let job = service.submit(&store, &project, &generator).unwrap();
        assert_eq!(job.state, GenerationJobState::Queued);
        assert_eq!(job.progress, 0.0);
        assert_eq!(job.stage, "等待本地生成引擎");
        assert!(job.input.is_some());
        assert_eq!(job.package.as_ref().unwrap().id, "minimax-h3-native");
        let stored = store.generation_jobs().unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].id, job.id);

        let mut events = Vec::new();
        let final_job = service
            .run_next(&store, &importer(), &mut |event| events.push(event))
            .unwrap()
            .unwrap();
        assert_eq!(final_job.id, job.id);
        assert_eq!(final_job.state, GenerationJobState::Succeeded);
        assert_eq!(final_job.progress, 1.0);
        assert_eq!(final_job.output_asset_id.as_deref(), Some(ASSET));
        assert_eq!(
            store.generation_jobs().unwrap()[0].state,
            GenerationJobState::Succeeded
        );
        assert!(events.iter().any(|event| matches!(
            event,
            GenerationEvent::Progress { stage, .. } if stage == "引擎正在生成"
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            GenerationEvent::Job(job) if job.state == GenerationJobState::Succeeded
        )));
        assert!(service
            .run_next(&store, &importer(), &mut |_| {})
            .unwrap()
            .is_none());
    }

    #[test]
    fn submit_rejects_duplicates_and_setup_gates() {
        let root = temp_dir("gates");
        let store = open_store(&root);
        let mut service = GenerationService::new(FakeBackend::new());
        let project = project_with_prompt();
        let generator = generator_id(&project);
        service.submit(&store, &project, &generator).unwrap();
        let error = service.submit(&store, &project, &generator).unwrap_err();
        assert_eq!(error.code, "busy");

        let mut setup_backend = FakeBackend::new();
        setup_backend.setup = Some(H3SetupStatus {
            state: crate::logic::generation::H3SetupState::Partial,
            stage: "请阅读并接受 MiniMax H3 社区许可".into(),
            progress: 0.0,
            completed_bytes: 0,
            total_bytes: 0,
            engine_ready: true,
            engine_name: "ComfyUI".into(),
            license_accepted: false,
            license_name: "license".into(),
            active_profile_id: None,
            profiles: Vec::new(),
            error: None,
        });
        let mut service = GenerationService::new(setup_backend);
        let other = project_with_prompt();
        let error = service
            .submit(&store, &other, &generator_id(&other))
            .unwrap_err();
        assert_eq!(error.code, "h3_license_required");

        let mut runtime = ready_runtime();
        runtime.status = H3RuntimeState::Missing;
        let mut backend = FakeBackend::new();
        backend.status = runtime;
        let mut service = GenerationService::new(backend);
        let other = project_with_prompt();
        let error = service
            .submit(&store, &other, &generator_id(&other))
            .unwrap_err();
        assert_eq!(error.code, "h3_runtime_missing");
    }

    #[test]
    fn cancel_queued_and_running_jobs() {
        let root = temp_dir("cancel");
        let store = open_store(&root);
        let mut service = GenerationService::new(FakeBackend::new());
        let project = project_with_prompt();
        let generator = generator_id(&project);
        let job = service.submit(&store, &project, &generator).unwrap();
        let cancelled = service.cancel(&store, &job.id).unwrap();
        assert_eq!(cancelled.state, GenerationJobState::Cancelled);
        assert_eq!(cancelled.progress, 0.0);
        assert!(service
            .run_next(&store, &importer(), &mut |_| {})
            .unwrap()
            .is_none());

        let job = service.submit(&store, &project, &generator).unwrap();
        let mut backend = FakeBackend::new();
        backend.cancel_after_progress = Some(1);
        let mut service = GenerationService::new(backend);
        let final_job = service
            .run_next(&store, &importer(), &mut |_| {})
            .unwrap()
            .unwrap();
        assert_eq!(final_job.id, job.id);
        assert_eq!(final_job.state, GenerationJobState::Cancelled);
        assert_eq!(final_job.progress, 0.0);
    }

    #[test]
    fn failure_is_persisted_with_stage_and_error() {
        let root = temp_dir("failure");
        let store = open_store(&root);
        let mut backend = FakeBackend::new();
        backend.outcome = FakeOutcome::Failure;
        let mut service = GenerationService::new(backend);
        let project = project_with_prompt();
        service
            .submit(&store, &project, &generator_id(&project))
            .unwrap();
        let final_job = service
            .run_next(&store, &importer(), &mut |_| {})
            .unwrap()
            .unwrap();
        assert_eq!(final_job.state, GenerationJobState::Failed);
        assert!(final_job.stage.ends_with("· 失败"));
        assert_eq!(final_job.error.as_deref(), Some("fake failure"));
        assert!((final_job.progress - 0.5).abs() < 1e-9);
    }

    #[test]
    fn input_is_locked_while_job_is_active() {
        let root = temp_dir("locked");
        let store = open_store(&root);
        let mut service = GenerationService::new(FakeBackend::new());
        let project = project_with_prompt();
        let generator = generator_id(&project);
        service.submit(&store, &project, &generator).unwrap();

        let mut modified = project.clone();
        if let Some(node) = modified
            .nodes
            .iter_mut()
            .find(|node| node.kind() == GenerationNodeKind::H3Generate)
        {
            if let crate::logic::generation::GenerationNode::H3Generate { prompt, .. } = node {
                *prompt = Some("改过的描述".into());
            }
        }
        let error = service.save(&store, &modified).unwrap_err();
        assert_eq!(error.code, "busy");
        assert!(error.message.contains("输入已锁定"), "{}", error.message);
        assert_eq!(
            service.delete(&store, &project.id).unwrap_err().code,
            "busy"
        );

        let mut renamed = project.clone();
        renamed.name = "改名".into();
        service.save(&store, &renamed).unwrap();
    }

    #[test]
    fn snapshot_and_attention_events() {
        let root = temp_dir("attention");
        let store = open_store(&root);
        let clock = TestClock::new(1_700_000_000_000);
        let mut backend = FakeBackend::new();
        // 同一阶段/进度的重复上报用于触发活动监听（真实后端在无 WebSocket 时会这样轮询）。
        backend.progress = vec![
            GenerationProgress::new(0.2, "启动本地生成引擎"),
            GenerationProgress::new(0.2, "启动本地生成引擎"),
            GenerationProgress::new(0.5, "引擎正在生成"),
        ];
        backend.clock = Some(clock.clone());
        let mut service = GenerationService::with_clock(backend, {
            let clock = clock.clone();
            move || clock.get()
        });
        let project = project_with_prompt();
        service
            .submit(&store, &project, &generator_id(&project))
            .unwrap();
        let mut attention = Vec::new();
        let mut cleared = 0;
        service
            .run_next(&store, &importer(), &mut |event| match event {
                GenerationEvent::Attention(value) => attention.push(value),
                GenerationEvent::AttentionCleared { .. } => cleared += 1,
                _ => {}
            })
            .unwrap();
        assert!(!attention.is_empty());
        assert_eq!(
            attention[0].reason,
            crate::logic::generation::GenerationAttentionReason::NoProgress
        );
        assert_eq!(attention[0].job_id, store.generation_jobs().unwrap()[0].id);
        assert!(cleared > 0);

        let snapshot = service.snapshot(&store).unwrap();
        assert_eq!(snapshot.projects.len(), 1);
        assert_eq!(snapshot.jobs.len(), 1);
        assert_eq!(snapshot.runtime.status, H3RuntimeState::Ready);
        assert!(snapshot.attention.is_none());
        assert!(serde_json::to_value(&snapshot).unwrap()["jobs"].is_array());
    }

    #[test]
    fn status_unavailable_creates_attention() {
        let root = temp_dir("unavailable");
        let store = open_store(&root);
        let mut backend = FakeBackend::new();
        backend.progress = vec![
            GenerationProgress::new(0.2, "启动本地生成引擎"),
            GenerationProgress::unavailable(true, 0.2, "暂时无法确认生成状态"),
        ];
        let mut service = GenerationService::new(backend);
        let project = project_with_prompt();
        service
            .submit(&store, &project, &generator_id(&project))
            .unwrap();
        let mut reasons = Vec::new();
        let mut unavailable_events = Vec::new();
        service
            .run_next(&store, &importer(), &mut |event| match event {
                GenerationEvent::Attention(value) => reasons.push(value.reason),
                GenerationEvent::StatusUnavailable { unavailable, .. } => {
                    unavailable_events.push(unavailable)
                }
                _ => {}
            })
            .unwrap();
        assert!(unavailable_events.contains(&true));
        assert_eq!(
            reasons,
            vec![crate::logic::generation::GenerationAttentionReason::StatusUnavailable]
        );
    }

    #[test]
    fn activity_watch_thresholds_and_continue_waiting() {
        let mut watch = GenerationActivityWatch::new("job", 0);
        assert!(!watch.check(599_999));
        assert!(watch.check(600_000));
        let attention = watch.attention().unwrap().clone();
        assert_eq!(
            attention.reason,
            crate::logic::generation::GenerationAttentionReason::NoProgress
        );
        assert!(!watch.continue_waiting(600_000, "wrong"));
        assert!(watch.continue_waiting(600_000, &attention.detected_at));
        assert!(watch.attention().is_none());
        assert!(!watch.check(1_199_999));
        assert!(watch.check(1_200_000));

        let mut detailed = GenerationActivityWatch::new("job", 0);
        assert!(!detailed.observe(0, "H3 采样 1 / 20", "1/20", true));
        assert!(detailed.check(180_000));

        let mut connection = GenerationActivityWatch::new("job", 0);
        assert!(!connection.connection(0, true));
        assert_eq!(
            connection.attention().unwrap().reason,
            crate::logic::generation::GenerationAttentionReason::StatusUnavailable
        );
        assert!(connection.connection(1, false));
        assert!(connection.attention().is_none());
        assert!(!connection.observe(0, "引擎正在生成", "x", false));
        assert!(!connection.check(599_999));
        assert!(connection.check(600_000));
    }

    #[test]
    fn close_cancels_queued_jobs() {
        let root = temp_dir("close");
        let store = open_store(&root);
        let mut service = GenerationService::new(FakeBackend::new());
        let project = project_with_prompt();
        service
            .submit(&store, &project, &generator_id(&project))
            .unwrap();
        service.close(&store).unwrap();
        let job = &store.generation_jobs().unwrap()[0];
        assert_eq!(job.state, GenerationJobState::Cancelled);
        assert_eq!(job.stage, "应用退出，任务已取消");
        assert!(service.closing());
        assert!(service
            .run_next(&store, &importer(), &mut |_| {})
            .unwrap()
            .is_none());
    }

    #[test]
    fn iso_from_millis_matches_javascript() {
        assert_eq!(iso_from_millis(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            iso_from_millis(1_700_000_000_123),
            "2023-11-14T22:13:20.123Z"
        );
    }

    #[test]
    fn project_helpers_remain_serializable() {
        let project = project_with_prompt();
        let value = serde_json::to_value(&project).unwrap();
        assert_eq!(value["name"], "测试");
        assert!(value["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| { node["kind"] == "h3-generate" && node["durationSeconds"] == 6 }));
    }
}
