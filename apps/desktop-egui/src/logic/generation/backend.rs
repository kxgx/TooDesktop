//! 生成后端接口（P5b）：`GenerationBackend`、取消令牌、输入/进度/结果与推理资源调度。
//!
//! 对应 TS：
//! - `packages/generation/backend.ts`：`GenerationBackend` / `GenerationInput` /
//!   `GenerationProgress` / `GenerationResult` / `GenerationCleanupError`；
//! - `packages/generation/scheduled-backend.ts`：`ScheduledGenerationBackend`
//!   （`InferenceResources.run('h3', signal, ...)` 的串行资源租约）。
//!
//! Rust 没有 AbortSignal：取消用可克隆的 [`CancelToken`]（`Arc<AtomicBool>`）。
//! 后端实现必须在阻塞等待/轮询之间调用 [`CancelToken::check`]。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::logic::generation::project::{
    AspectRatio, EdgeRole, H3GenerationRequest, H3Reference, H3Variant, ReferenceKind, Resolution,
};
use crate::logic::generation::runtime::{H3RuntimeStatus, H3SetupStatus};
use crate::logic::generation::{GenerationError, CODE_BUSY};

/// 取消令牌（`AbortSignal` 的最小等价物，可跨线程克隆）。
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    /// 新令牌。
    pub fn new() -> Self {
        Self::default()
    }

    /// 请求取消（幂等）。
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    /// 是否已取消。
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    /// 已取消 → `Err(cancelled)`；否则 `Ok(())`。
    pub fn check(&self) -> Result<(), GenerationError> {
        if self.is_cancelled() {
            Err(GenerationError::cancelled())
        } else {
            Ok(())
        }
    }

    /// 分片睡眠（≤100ms/片），期间可被取消。
    pub fn sleep(&self, duration: Duration) -> Result<(), GenerationError> {
        let deadline = Instant::now() + duration;
        loop {
            self.check()?;
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(());
            }
            std::thread::sleep(remaining.min(Duration::from_millis(100)));
        }
    }
}

/// 运行期参考素材（`GenerationInput.references[]`：契约字段 + 本机路径）。
#[derive(Debug, Clone, PartialEq)]
pub struct GenerationReference {
    /// 素材种类。
    pub kind: ReferenceKind,
    /// 素材 id。
    pub asset_id: String,
    /// 用途。
    pub role: Option<EdgeRole>,
    /// Store 中的素材文件路径。
    pub path: PathBuf,
}

/// 一次生成的完整输入（`h3InputSchema` + 本机文件路径）。
#[derive(Debug, Clone, PartialEq)]
pub struct GenerationInput {
    /// 工程 id。
    pub project_id: String,
    /// 生成节点 id。
    pub node_id: String,
    /// 合并后的描述。
    pub prompt: String,
    /// 能力。
    pub variant: H3Variant,
    /// 时长 4–15 秒。
    pub duration_seconds: i64,
    /// 画幅比例。
    pub aspect_ratio: AspectRatio,
    /// 分辨率。
    pub resolution: Option<Resolution>,
    /// 随机种子。
    pub seed: i64,
    /// 参考素材。
    pub references: Vec<GenerationReference>,
}

impl GenerationInput {
    /// 由任务输入快照 + 素材路径解析构造（`service.ts:121`）。
    pub fn from_request(
        request: &H3GenerationRequest,
        resolve_path: impl Fn(&str) -> Result<PathBuf, GenerationError>,
    ) -> Result<Self, GenerationError> {
        let mut references = Vec::with_capacity(request.references.len());
        for reference in &request.references {
            references.push(GenerationReference {
                kind: reference.kind,
                asset_id: reference.asset_id.clone(),
                role: reference.role,
                path: resolve_path(&reference.asset_id)?,
            });
        }
        Ok(Self {
            project_id: request.project_id.clone(),
            node_id: request.node_id.clone(),
            prompt: request.prompt.clone(),
            variant: request.variant,
            duration_seconds: request.duration_seconds,
            aspect_ratio: request.aspect_ratio,
            resolution: request.resolution,
            seed: request.seed,
            references,
        })
    }

    /// 去掉本机路径后的契约快照（写进 `generation_jobs.input`）。
    pub fn request(&self) -> H3GenerationRequest {
        H3GenerationRequest {
            project_id: self.project_id.clone(),
            node_id: self.node_id.clone(),
            prompt: self.prompt.clone(),
            variant: self.variant,
            duration_seconds: self.duration_seconds,
            aspect_ratio: self.aspect_ratio,
            resolution: self.resolution,
            seed: self.seed,
            references: self
                .references
                .iter()
                .map(|reference| H3Reference {
                    kind: reference.kind,
                    asset_id: reference.asset_id.clone(),
                    role: reference.role,
                })
                .collect(),
        }
    }

    /// 各参考素材的本机路径（后端复制到 ComfyUI 输入目录）。
    pub fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.references.iter().map(|reference| &reference.path)
    }
}

/// 进度事件（`backend.ts:6`）。
#[derive(Debug, Clone, PartialEq)]
pub struct GenerationProgress {
    /// 进度 0–1。
    pub progress: f64,
    /// 阶段文案。
    pub stage: String,
    /// 观察到引擎真实计算进展（TS 里用于活动监听）。
    pub activity: bool,
    /// `Some(true)`：状态查询暂时不可用；`Some(false)`：恢复；`None`：普通进度。
    pub status_unavailable: Option<bool>,
}

impl GenerationProgress {
    /// 普通进度。
    pub fn new(progress: f64, stage: impl Into<String>) -> Self {
        Self {
            progress,
            stage: stage.into(),
            activity: false,
            status_unavailable: None,
        }
    }

    /// 活动信号（保留当前阶段/进度）。
    pub fn activity(progress: f64, stage: impl Into<String>) -> Self {
        Self {
            progress,
            stage: stage.into(),
            activity: true,
            status_unavailable: None,
        }
    }

    /// 状态查询不可用/恢复。
    pub fn unavailable(unavailable: bool, progress: f64, stage: impl Into<String>) -> Self {
        Self {
            progress,
            stage: stage.into(),
            activity: false,
            status_unavailable: Some(unavailable),
        }
    }
}

/// 一次生成的结果（`GenerationResult`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationResult {
    /// 结果视频路径。
    pub path: PathBuf,
    /// 导入素材库后是否可删除临时文件（`disposable`）。
    pub disposable: bool,
}

/// 生成后端（ComfyUI / H3 / 测试替身）。
///
/// `run` 是同步阻塞调用：实现方在轮询/等待之间必须检查 [`CancelToken`]，
/// 取消时尽快返回 `Err(cancelled)`。默认测试不启动任何外部进程。
pub trait GenerationBackend: Send {
    /// 探测运行环境（`status()`）；只读本地目录 + 环回探测。
    fn status(&mut self) -> Result<H3RuntimeStatus, GenerationError>;
    /// 启用生成包（写 `active.json`）。
    fn activate(&mut self, package_id: &str) -> Result<H3RuntimeStatus, GenerationError>;
    /// 执行一次生成。
    fn run(
        &mut self,
        job_id: &str,
        input: &GenerationInput,
        on_progress: &mut dyn FnMut(GenerationProgress),
        cancel: &CancelToken,
    ) -> Result<GenerationResult, GenerationError>;
    /// 释放资源（P5b 的 ComfyUI 后端没有受管进程，`close` 只清状态）。
    fn close(&mut self) -> Result<(), GenerationError>;
    /// H3 组件安装状态（`GenerationService.submit` 的许可/模型门）。
    fn setup_status(&self) -> Option<H3SetupStatus> {
        None
    }
}

/// 推理资源租约（`InferenceResources` 的 `run('h3', ...)` 等价物）。
pub trait InferenceResource {
    /// 取得资源；取得失败则任务不能开始。
    fn acquire(&mut self, cancel: &CancelToken) -> Result<(), GenerationError>;
    /// 释放资源（必须幂等）。
    fn release(&mut self);
}

/// 默认串行资源：同一时刻只允许一个 H3 生成占用本地推理。
#[derive(Debug, Default)]
pub struct SerialInferenceResource {
    busy: bool,
}

impl SerialInferenceResource {
    /// 是否正在使用。
    pub fn busy(&self) -> bool {
        self.busy
    }
}

impl InferenceResource for SerialInferenceResource {
    fn acquire(&mut self, cancel: &CancelToken) -> Result<(), GenerationError> {
        cancel.check()?;
        if self.busy {
            return Err(GenerationError::new(
                CODE_BUSY,
                "本地推理资源正被占用，请等待当前任务结束后重试",
            ));
        }
        self.busy = true;
        Ok(())
    }

    fn release(&mut self) {
        self.busy = false;
    }
}

/// `ScheduledGenerationBackend`：在 `run` 前后取得/释放推理资源。
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduledGenerationBackend<B, R> {
    backend: B,
    resource: R,
}

impl<B, R> ScheduledGenerationBackend<B, R> {
    /// 组合后端与资源。
    pub fn new(backend: B, resource: R) -> Self {
        Self { backend, resource }
    }

    /// 内层后端。
    pub fn backend(&self) -> &B {
        &self.backend
    }

    /// 内层后端（可变）。
    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    /// 资源租约。
    pub fn resource(&self) -> &R {
        &self.resource
    }

    /// 资源租约（可变）。
    pub fn resource_mut(&mut self) -> &mut R {
        &mut self.resource
    }
}

impl<B: GenerationBackend, R: InferenceResource + Send> GenerationBackend
    for ScheduledGenerationBackend<B, R>
{
    fn status(&mut self) -> Result<H3RuntimeStatus, GenerationError> {
        self.backend.status()
    }

    fn activate(&mut self, package_id: &str) -> Result<H3RuntimeStatus, GenerationError> {
        self.backend.activate(package_id)
    }

    fn setup_status(&self) -> Option<H3SetupStatus> {
        self.backend.setup_status()
    }

    fn run(
        &mut self,
        job_id: &str,
        input: &GenerationInput,
        on_progress: &mut dyn FnMut(GenerationProgress),
        cancel: &CancelToken,
    ) -> Result<GenerationResult, GenerationError> {
        self.resource.acquire(cancel)?;
        let result = self.backend.run(job_id, input, on_progress, cancel);
        self.resource.release();
        result
    }

    fn close(&mut self) -> Result<(), GenerationError> {
        self.resource.release();
        self.backend.close()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::generation::project::{AspectRatio, H3Variant, Resolution};
    use crate::logic::generation::runtime::H3RuntimeStatus;
    use crate::logic::generation::GenerationError;
    use std::sync::atomic::Ordering;

    #[derive(Default)]
    struct FakeBackend {
        status_calls: u64,
        run_calls: u64,
        fail: bool,
    }

    impl GenerationBackend for FakeBackend {
        fn status(&mut self) -> Result<H3RuntimeStatus, GenerationError> {
            self.status_calls += 1;
            Ok(H3RuntimeStatus::missing())
        }

        fn activate(&mut self, _package_id: &str) -> Result<H3RuntimeStatus, GenerationError> {
            Ok(H3RuntimeStatus::missing())
        }

        fn run(
            &mut self,
            _job_id: &str,
            _input: &GenerationInput,
            on_progress: &mut dyn FnMut(GenerationProgress),
            cancel: &CancelToken,
        ) -> Result<GenerationResult, GenerationError> {
            self.run_calls += 1;
            on_progress(GenerationProgress::new(0.5, "executing"));
            cancel.check()?;
            if self.fail {
                return Err(GenerationError::engine("boom"));
            }
            Ok(GenerationResult {
                path: PathBuf::from("result.mp4"),
                disposable: true,
            })
        }

        fn close(&mut self) -> Result<(), GenerationError> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeResource {
        acquire: u64,
        release: u64,
        fail: bool,
    }

    impl InferenceResource for FakeResource {
        fn acquire(&mut self, cancel: &CancelToken) -> Result<(), GenerationError> {
            cancel.check()?;
            if self.fail {
                return Err(GenerationError::new(CODE_BUSY, "busy"));
            }
            self.acquire += 1;
            Ok(())
        }

        fn release(&mut self) {
            self.release += 1;
        }
    }

    fn input() -> GenerationInput {
        GenerationInput {
            project_id: "77777777-7777-4777-8777-777777777777".into(),
            node_id: "22222222-2222-4222-8222-222222222222".into(),
            prompt: "一只猫".into(),
            variant: H3Variant::Ref2va,
            duration_seconds: 6,
            aspect_ratio: AspectRatio::Ratio16x9,
            resolution: Some(Resolution::P768),
            seed: 1,
            references: vec![GenerationReference {
                kind: ReferenceKind::Image,
                asset_id: "66666666-6666-4666-8666-666666666666".into(),
                role: None,
                path: PathBuf::from("asset.png"),
            }],
        }
    }

    #[test]
    fn cancel_token_is_shared_and_checked() {
        let token = CancelToken::new();
        let clone = token.clone();
        assert!(!token.is_cancelled());
        clone.cancel();
        assert!(token.is_cancelled());
        assert_eq!(token.check().unwrap_err().code, "cancelled");
        let cancelled = CancelToken::new();
        cancelled.cancel();
        assert!(cancelled.sleep(Duration::from_millis(10)).is_err());
        CancelToken::new().sleep(Duration::from_millis(5)).unwrap();
    }

    #[test]
    fn scheduled_backend_acquires_and_releases_resource() {
        let mut scheduled =
            ScheduledGenerationBackend::new(FakeBackend::default(), FakeResource::default());
        let progress = std::sync::atomic::AtomicU64::new(0);
        let mut on_progress = |_progress: GenerationProgress| {
            progress.fetch_add(1, Ordering::Relaxed);
        };
        let result = scheduled
            .run("job", &input(), &mut on_progress, &CancelToken::new())
            .unwrap();
        assert_eq!(result.path, PathBuf::from("result.mp4"));
        assert_eq!(scheduled.resource().acquire, 1);
        assert_eq!(scheduled.resource().release, 1);
        assert_eq!(progress.load(Ordering::Relaxed), 1);
        assert_eq!(scheduled.backend().run_calls, 1);
    }

    #[test]
    fn scheduled_backend_releases_on_failure_and_skips_when_acquire_fails() {
        let mut scheduled = ScheduledGenerationBackend::new(
            FakeBackend {
                fail: true,
                ..Default::default()
            },
            FakeResource::default(),
        );
        let mut sink = |_progress: GenerationProgress| {};
        assert!(scheduled
            .run("job", &input(), &mut sink, &CancelToken::new())
            .is_err());
        assert_eq!(scheduled.resource().release, 1);

        let mut scheduled = ScheduledGenerationBackend::new(
            FakeBackend::default(),
            FakeResource {
                fail: true,
                ..Default::default()
            },
        );
        let mut sink = |_progress: GenerationProgress| {};
        assert!(scheduled
            .run("job", &input(), &mut sink, &CancelToken::new())
            .is_err());
        assert_eq!(scheduled.backend().run_calls, 0);

        let mut scheduled =
            ScheduledGenerationBackend::new(FakeBackend::default(), FakeResource::default());
        scheduled.close().unwrap();
        assert_eq!(scheduled.resource().release, 1);
    }

    #[test]
    fn input_request_round_trips_without_paths() {
        let input = input();
        let request = input.request();
        assert_eq!(request.references[0].asset_id, input.references[0].asset_id);
        let rebuilt = GenerationInput::from_request(&request, |id| {
            assert_eq!(id, input.references[0].asset_id);
            Ok(PathBuf::from("asset.png"))
        })
        .unwrap();
        assert_eq!(rebuilt, input);
        assert_eq!(input.paths().count(), 1);
    }
}
