//! AI 创作逻辑层（P5b）：工程模型、节点图编译、生成后端接口与状态机。
//!
//! 规范来源（逐条对照）：
//! - `packages/contracts/index.ts:137-215`：工程/节点/边/任务/运行时状态契约；
//! - `packages/generation/project.ts`：`compileH3Project`、`orderedGenerationInputs`；
//! - `packages/generation/graph.ts`：连接校验/批量连接/复制分支/能力切换；
//! - `packages/generation/comfy-workflow.ts` / `settings.ts`：H3 工作流编译、画布尺寸、帧数；
//! - `packages/generation/service.ts`：队列/状态机/取消/进度与活动监听；
//! - `packages/generation/scheduled-backend.ts`：推理资源串行调度；
//! - `packages/integrations/comfyui-generation.ts`：ComfyUI 环回 HTTP 后端；
//! - `packages/generation/{setup,runtime-installer,model-repository}.ts` 与
//!   `config/h3-{runtime,models}.json`：H3 运行时/权重仓库目录布局与状态；
//! - `packages/core/store.ts:420-450`：`generation_projects` / `generation_jobs` 落盘。
//!
//! # 边界（P5b）
//!
//! - **只做逻辑层**：不启动/监督 ComfyUI 进程，不执行 H3 运行时/权重下载，不做视频合成；
//!   这些在 [`runtime`] / [`comfyui`] 的文档里明确标注为后续项。
//! - **默认测试不 spawn 子进程**：ComfyUI 协议用同进程 `TcpListener` 假服务器验证；
//!   真实环回用例 `#[ignore]`，没有环境时记录跳过。
//! - **不改 Store schema**：沿用既有的 `generation_projects` / `generation_jobs` 两表
//!   （DDL 与 TS 逐字相同），只新增读写方法（`logic::store::generation`）。
//! - 不新增第三方依赖：环回 HTTP 用 `std::net::TcpStream` 手写，避免 tokio 全家桶。

pub mod backend;
pub mod comfyui;
pub mod graph;
pub mod job;
pub mod project;
pub mod runtime;
pub mod service;
pub mod workflow;

use std::path::{Component, Path, PathBuf};

use crate::logic::store::StoreError;

/// 参数/图校验失败（TS 里是普通 `Error`，应用层映射为 `invalid_request`）。
pub const CODE_INVALID_REQUEST: &str = "invalid_request";
/// 有任务正在生成（`AppError('busy', ...)`）。
pub const CODE_BUSY: &str = "busy";
/// 应用正在退出。
pub const CODE_CLOSING: &str = "closing";
/// 用户取消。
pub const CODE_CANCELLED: &str = "cancelled";
/// H3 创作模块没有启用（`h3_unavailable`）。
pub const CODE_H3_UNAVAILABLE: &str = "h3_unavailable";
/// 尚未安装本地 H3 生成包（`h3_runtime_missing`）。
pub const CODE_H3_RUNTIME_MISSING: &str = "h3_runtime_missing";
/// H3 运行环境错误（`h3_runtime_error`）。
pub const CODE_H3_RUNTIME_ERROR: &str = "h3_runtime_error";
/// 当前生成包不支持所选能力（`h3_workflow_missing`）。
pub const CODE_H3_WORKFLOW_MISSING: &str = "h3_workflow_missing";
/// 所选 H3 模型未安装（`h3_model_missing`）。
pub const CODE_H3_MODEL_MISSING: &str = "h3_model_missing";
/// 使用前需要接受 MiniMax H3 社区许可（`h3_license_required`）。
pub const CODE_H3_LICENSE_REQUIRED: &str = "h3_license_required";
/// 当前版本没有 H3 组件安装器（`h3_setup_unavailable`）。
pub const CODE_H3_SETUP_UNAVAILABLE: &str = "h3_setup_unavailable";
/// P5b 只产出安装计划，不执行下载（安装动作后置）。
pub const CODE_H3_INSTALL_DEFERRED: &str = "h3_install_deferred";
/// 生成任务不存在（`generation_job_missing`）。
pub const CODE_GENERATION_JOB_MISSING: &str = "generation_job_missing";
/// AI 创作项目不存在（`generation_project_missing`）。
pub const CODE_GENERATION_PROJECT_MISSING: &str = "generation_project_missing";
/// 本地文件读写失败。
pub const CODE_IO_ERROR: &str = "io_error";
/// 本地 ComfyUI 协议/连接失败（后端内部错误）。
pub const CODE_H3_ENGINE: &str = "h3_engine_error";

/// `generation.service.ts:206` 的文案。
pub const MSG_JOB_MISSING: &str = "生成任务不存在";
/// `store.ts:426` 的文案。
pub const MSG_PROJECT_MISSING: &str = "AI 创作项目不存在";
/// 默认受管端口（`comfyui-generation.ts:21`）。
pub const MANAGED_PORT: u16 = 8189;
/// 默认环回地址（`service.ts:14`）。
pub const DEFAULT_ENDPOINT: &str = "http://127.0.0.1:8189";

/// 逻辑层失败：契约错误码 + 可直接展示的中文文案（`AppError` 等价）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationError {
    /// 机器码（`Reply.code`）。
    pub code: String,
    /// 用户文案（`Reply.error`）。
    pub message: String,
}

impl GenerationError {
    /// 构造一个错误。
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    /// 参数/图校验失败（`invalid_request`，文案原样展示）。
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(CODE_INVALID_REQUEST, message)
    }

    /// 有任务正在运行（`busy`）。
    pub fn busy(message: impl Into<String>) -> Self {
        Self::new(CODE_BUSY, message)
    }

    /// 用户取消（`cancelled`）。
    pub fn cancelled() -> Self {
        Self::new(CODE_CANCELLED, "已取消生成")
    }

    /// 本地文件读写失败。
    pub fn io(error: impl std::fmt::Display) -> Self {
        Self::new(CODE_IO_ERROR, format!("文件读写失败：{error}"))
    }

    /// 本地 ComfyUI 连接/协议失败。
    pub fn engine(message: impl Into<String>) -> Self {
        Self::new(CODE_H3_ENGINE, message)
    }
}

impl std::fmt::Display for GenerationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for GenerationError {}

impl From<StoreError> for GenerationError {
    fn from(error: StoreError) -> Self {
        Self::new(error.code, error.message)
    }
}

impl From<GenerationError> for StoreError {
    fn from(error: GenerationError) -> Self {
        StoreError::new(error.code, error.message)
    }
}

/// `data/generation` 下的目录布局（`index.ts:319`、`comfyui-generation.ts:58-61`）。
///
/// 只计算路径，**不建目录、不写盘**；安装动作（后置）才 [`GenerationPaths::ensure_layout`]。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationPaths {
    root: PathBuf,
}

impl GenerationPaths {
    /// `<dataDir>/generation`。
    pub fn new(data_root: impl AsRef<Path>) -> Self {
        Self {
            root: data_root.as_ref().join("generation"),
        }
    }

    /// 生成数据根。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 已安装的 ComfyUI 引擎。
    pub fn engines(&self) -> PathBuf {
        self.root.join("engines")
    }

    /// 已安装的 H3 工作流包。
    pub fn packages(&self) -> PathBuf {
        self.root.join("packages")
    }

    /// 共享权重仓库（`model-repository.ts` 的 `models`）。
    pub fn models(&self) -> PathBuf {
        self.root.join("models")
    }

    /// 许可/校验回执。
    pub fn receipts(&self) -> PathBuf {
        self.root.join("receipts")
    }

    /// 生成结果（导入素材库前的临时落点）。
    pub fn results(&self) -> PathBuf {
        self.root.join("results")
    }

    /// 运行时/核心下载缓存。
    pub fn downloads(&self) -> PathBuf {
        self.root.join("downloads")
    }

    /// 引擎日志。
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }

    /// ComfyUI 输入共享目录（`exchange/input`）。
    pub fn exchange_input(&self) -> PathBuf {
        self.root.join("exchange").join("input")
    }

    /// ComfyUI 输出共享目录（`exchange/output`）。
    pub fn exchange_output(&self) -> PathBuf {
        self.root.join("exchange").join("output")
    }

    /// ComfyUI 用户目录（`user`）。
    pub fn user(&self) -> PathBuf {
        self.root.join("user")
    }

    /// 共享权重路径配置（`shared-model-paths.yaml`）。
    pub fn shared_model_paths(&self) -> PathBuf {
        self.root.join("shared-model-paths.yaml")
    }

    /// 当前启用的引擎/生成包（`active.json`）。
    pub fn active_file(&self) -> PathBuf {
        self.root.join("active.json")
    }

    /// 引擎安装根：`engines/<id>`。
    pub fn engine_root(&self, id: &str) -> PathBuf {
        self.engines().join(id)
    }

    /// 引擎安装回执：`engines/<id>/runtime-receipt.json`。
    pub fn engine_receipt(&self, id: &str) -> PathBuf {
        self.engine_root(id).join("runtime-receipt.json")
    }

    /// 生成包安装根：`packages/<id>`。
    pub fn package_root(&self, id: &str) -> PathBuf {
        self.packages().join(id)
    }

    /// 模型配置回执：`receipts/<profileId>.json`。
    pub fn model_receipt(&self, profile_id: &str) -> PathBuf {
        self.receipts().join(format!("{profile_id}.json"))
    }

    /// MiniMax H3 社区许可接受回执。
    pub fn license_receipt(&self) -> PathBuf {
        self.receipts().join("minimax-h3-license.json")
    }

    /// 建齐安装/运行需要的目录（安装动作/后端运行时才调用；测试默认不写）。
    pub fn ensure_layout(&self) -> Result<(), GenerationError> {
        for directory in [
            self.engines(),
            self.packages(),
            self.models(),
            self.receipts(),
            self.results(),
            self.downloads(),
            self.logs(),
            self.exchange_input(),
            self.exchange_output(),
            self.user(),
        ] {
            std::fs::create_dir_all(&directory).map_err(GenerationError::io)?;
        }
        for folder in ["diffusion_models", "text_encoders", "vae", "loras"] {
            std::fs::create_dir_all(self.models().join(folder)).map_err(GenerationError::io)?;
        }
        Ok(())
    }
}

/// 生成包标识规则（`identifier = /^[a-z0-9][a-z0-9._-]{0,79}$/i`）。
pub fn is_identifier(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 80 {
        return false;
    }
    let first = bytes[0];
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    bytes
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// 包内相对文件路径（`relativeFile`）：非空、≤300、非绝对、无 `..`。
pub fn is_relative_file(value: &str) -> bool {
    if value.is_empty() || value.len() > 300 {
        return false;
    }
    let path = Path::new(value);
    if path.is_absolute() {
        return false;
    }
    path.components().all(|component| match component {
        Component::Normal(part) => !part.is_empty(),
        _ => false,
    })
}

/// `within(root, relative)`（`comfyui-generation.ts:40-44`）：只允许 root 内的相对路径。
pub fn within(root: &Path, relative: &str) -> Result<PathBuf, GenerationError> {
    if relative.is_empty() || relative.len() > 300 || relative.contains('\0') {
        return Err(GenerationError::invalid("生成包路径不合法"));
    }
    let path = Path::new(relative);
    if path.is_absolute() {
        return Err(GenerationError::invalid("生成包路径超出安装目录"));
    }
    let mut depth = 0i32;
    for component in path.components() {
        match component {
            Component::Normal(_) => depth += 1,
            _ => return Err(GenerationError::invalid("生成包路径超出安装目录")),
        }
    }
    if depth == 0 {
        return Err(GenerationError::invalid("生成包路径不合法"));
    }
    Ok(root.join(path))
}

pub use backend::{
    CancelToken, GenerationBackend, GenerationInput, GenerationProgress, GenerationReference,
    GenerationResult, InferenceResource, ScheduledGenerationBackend, SerialInferenceResource,
};
pub use comfyui::{ComfyUIBackend, ComfyUIBackendOptions, ComfyUIClient, Endpoint};
pub use graph::{
    change_generation_capability, compile_h3_project, compile_plan, connect_generation_nodes,
    connection_error, duplicate_generation_branch, new_connection_role, ordered_inputs,
    plan_generation_connections, reference_role, topological_sort, upstream_closure, AssetRef,
    ConnectionPlan, GenerationPlan, GenerationResolver, GenerationStep, PlanOutput, PlanReference,
    PlannedConnection,
};
pub use job::{
    GenerationAttention, GenerationAttentionReason, GenerationJob, GenerationJobState,
    GenerationPackageRef, PreparationRecord,
};
pub use project::{
    create_generation_project, new_generation_node, AspectRatio, CanvasPosition, EdgeRole,
    GenerationEdge, GenerationNode, GenerationNodeKind, GenerationProject, GenerationProjectRecord,
    H3GenerationRequest, H3Reference, H3Variant, ReferenceKind, Resolution, Viewport,
};
pub use runtime::{
    h3_model_catalog, h3_runtime_catalog, CliTooCore, DownloadRequest, EngineStatus, H3InstallPlan,
    H3InstallStep, H3Installation, H3ModelArtifact, H3ModelCatalog, H3ModelProfile,
    H3RuntimeArchive, H3RuntimeCatalog, H3RuntimeState, H3RuntimeStatus, H3SetupState,
    H3SetupStatus, ModelProfileStatus, TooCoreBridge, VerifyRequest,
};
pub use service::{
    DefaultGenerationBackend, DefaultOutputImport, GenerationEvent, GenerationRuntime,
    GenerationService, GenerationSnapshot, OutputImport,
};
pub use workflow::{
    compile_comfy_h3_workflow, h3_canvas_for_ratio, h3_frames, ComfyPrompt, ComfyPromptNode,
    GenerationFiles,
};

/// 生成任务 id（`crypto.randomUUID()` 等价）。
pub fn new_job_id() -> String {
    crate::logic::store::contracts::new_uuid()
}
