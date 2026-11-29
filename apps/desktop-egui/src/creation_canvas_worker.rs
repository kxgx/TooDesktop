//! 「AI 创作画布」↔ 生成域的适配 + 单 worker 串行命令队列（P5c 第一增量）。
//!
//! 画布屏本身是 Skia 绘制（[`crate::creation_canvas`] 静态复刻 + [`crate::creation_canvas_live`]
//! 交互层）。本模块只负责把**生成域里真实存在的创作工程**取出来、把用户的编辑命令送回
//! 生成域，并在独立 worker 线程里串行执行（与 `task_center_worker` / `show_editor_worker`
//! 同一模式）：UI 线程只 `enqueue` 命令、非阻塞 `try_recv` 事件。
//!
//! # 数据源（不新造）
//!
//! - 工程：`store.generation_projects()`（`packages/core/store.ts:420-450`，`ORDER BY
//!   updated_at DESC`，即上游 `snapshot.generationProjects`）；
//! - 当前工程：上游 `GenerationCanvas` 的 `records.find(r => r.project.id === open?.id)
//!   ?.project || records[0]?.project || createGenerationProject()`；
//!   无工程时自动新建默认工程并落盘（上游 `useGenerationSave` 的自动保存，参考图正是这个
//!   状态：`新的创作` + `已保存`）；
//! - 上次选择：`<data>/generation/canvas-ui.json`（本模块自有的 UI 状态，不写 Store schema）；
//!   工程不存在时回落到 `updated_at` 最新的一条；节点选择回落到上游默认（第一个视频生成）；
//! - 任务：`store.generation_jobs()`（任务中心同一数据源）；提交/取消走
//!   [`GenerationRuntime::submit`] / [`GenerationRuntime::cancel`]，因此任务天然出现在任务中心。
//!
//! # 命令语义（逐条对照上游）
//!
//! | 屏上操作 | 生成域调用 | 上游来源 |
//! |---|---|---|
//! | 拖动节点 | 校验位置后 `save` | `onNodesChange`（position change） |
//! | 删除节点 | 过滤 nodes/edges 后 `save` | `removeNow` |
//! | 添加节点 | [`new_generation_node`]（+ 可选连接） | `add` / `newGenerationNode` |
//! | 编辑参数 | 节点字段更新后 `save` | `GenerationControls` / `GenerationParameters` |
//! | 切换能力 | [`change_generation_capability`] | `changeGenerationCapability` |
//! | 连线 / 断开 | [`connection_error`] + [`new_connection_role`] | `connect` / `disconnect` |
//! | 变体 | [`duplicate_generation_branch`] | `duplicateGenerationBranch` |
//! | 提交生成 | [`GenerationRuntime::submit`] | `generation.start` |
//! | 取消提交 | [`GenerationRuntime::cancel`] | `generation.cancel` |
//! | 保存 | [`GenerationRuntime::save`] | `generation.project.save` |
//!
//! **失败回滚**：每条编辑先在 `current` 的克隆上执行；只有生成域 `save` 成功才替换
//! `current`。保存失败时 `current` 保持原值（不产生半写工程），屏上保存状态变
//! `保存失败` 并显示错误文案。
//!
//! # 线程边界
//!
//! ```text
//! UI 线程                               worker 线程
//! ───────                               ───────────
//! enqueue(CanvasCommand) ──mpsc────────> 串行：Store + GenerationRuntime
//! try_recv()             <──mpsc──────── 事件（工程快照 + 操作结果）
//! ```
//!
//! 默认不 spawn：`CanvasWorker::new` 只保存工厂，首次 `enqueue` 才创建线程；测试通过
//! [`CanvasBackend`] 注入假后端，不打开 Store、不碰真实数据目录。

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::logic::generation::graph::{AssetRef, GenerationResolver};
use crate::logic::generation::job::{GenerationJob, GenerationJobState};
use crate::logic::generation::project::{
    CanvasPosition, EdgeRole, GenerationEdge, GenerationNode, GenerationNodeKind,
    GenerationProject, GenerationProjectRecord, H3NodeParams, H3Variant, MAX_DURATION_SECONDS,
    MAX_EDGES, MAX_NAME, MAX_NODES, MAX_NODE_TEXT, MAX_SEED, MIN_DURATION_SECONDS,
};
use crate::logic::generation::runtime::{
    H3RuntimeState, H3RuntimeStatus, H3SetupState, ModelProfileStatus,
};
use crate::logic::generation::{
    change_generation_capability, compile_h3_project, connection_error, create_generation_project,
    duplicate_generation_branch, new_connection_role, new_generation_node, ordered_inputs,
    reference_role, GenerationError, GenerationRuntime,
};
use crate::logic::models::data_dir;
use crate::logic::store::Store;
use crate::logic::store::StoreError;

// ---------------------------------------------------------------------------
// 文案（上游逐字或生成域既有文案；测试保证）
// ---------------------------------------------------------------------------

/// 提交成功（上游 `request({type:'generation.start'}, 'H3 任务已加入本地队列')`）。
pub const MSG_TASK_QUEUED: &str = "H3 任务已加入本地队列";
/// 上游 `disconnect` 的成功文案。
pub const MSG_DISCONNECTED: &str = "已断开引用 · 可撤销";
/// 上游 `connect` 的成功文案。
pub const MSG_CONNECTED: &str = "已连接 · 参考输入已同步";
/// 上游 `add(kind, position, source)` 的成功文案。
pub const MSG_ADD_DOWNSTREAM: &str = "已创建下游节点，参考输入已连接";
/// 上游 `branch` 的成功文案。
pub const MSG_VARIANT_CREATED: &str = "变体已创建，保留原有输入。可修改描述后生成。";
/// 上游 `changeCapability` 的成功文案。
pub const MSG_CAPABILITY_CHANGED: &str = "生成能力已切换，当前节点的参考用途已同步";
/// 上游 `pickAsset` 的成功文案（不含素材选择器）。
pub const MSG_REFERENCE_ADDED: &str = "参考已添加，连线与输入已同步";
/// 上游 `batchCheck` 的忙碌文案。
pub const MSG_BUSY_INPUT: &str = "生成中的输入已锁定，请等待完成或取消任务";
/// 上游 `connect` 的忙碌文案。
pub const MSG_BUSY_INPUT_SHORT: &str = "生成中的输入已锁定";
/// 上游 `disconnect` 的忙碌文案。
pub const MSG_BUSY_REFERENCE: &str = "生成中的引用已锁定";
/// 上游 `remove` 的引用忙碌文案。
pub const MSG_NODE_REFERENCED: &str = "这个节点正被其他生成任务引用，请先取消相关任务";
/// 上游 `add` 的数量上限文案。
pub const MSG_NODE_OR_EDGE_LIMIT: &str = "当前画布已达到节点或连线数量上限";
/// 上游 `connect` 的连线数量上限文案。
pub const MSG_EDGE_LIMIT: &str = "当前画布已达到连线数量上限";
/// 上游 `choose`（切换工程）保存失败文案。
pub const MSG_SAVE_FIRST: &str = "当前项目保存失败，请先重试保存";
/// 节点已不存在（生成域同款文案）。
pub const MSG_NODE_MISSING: &str = "所选节点已不存在";
/// 连线已不存在（本模块补充）。
pub const MSG_EDGE_MISSING: &str = "连线已不存在";
/// 选择错误类型。
pub const MSG_PICK_PROMPT: &str = "请选择文字输入节点";
/// 选择错误类型。
pub const MSG_PICK_GENERATOR: &str = "请选择视频生成节点";
/// 文字节点长度（`maxLength={12000}`）。
pub const MSG_TEXT_TOO_LONG: &str = "文字内容最多 12000 个字符";
/// 生成节点描述长度（`maxLength={12000}`）。
pub const MSG_PROMPT_TOO_LONG: &str = "描述最多 12000 个字符";
/// 工程名长度（`maxLength={120}`）。
pub const MSG_NAME_TOO_LONG: &str = "项目名最多 120 个字符";
/// 保存成功文案（`useGenerationSave` 的状态位）。
pub const MSG_SAVED: &str = "已保存";
/// 生成任务数据不可用前缀（与任务中心同款）。
pub const MSG_DATA_UNAVAILABLE: &str = "生成任务数据不可用：";

/// 节点种类 → 屏上标题（上游 `generation-workspace.tsx:21` 的 `labels`）。
pub const fn kind_label(kind: GenerationNodeKind) -> &'static str {
    match kind {
        GenerationNodeKind::Prompt => "文字输入",
        GenerationNodeKind::ImageReference => "图片",
        GenerationNodeKind::VideoReference => "视频",
        GenerationNodeKind::AudioReference => "音频",
        GenerationNodeKind::H3Generate => "视频生成",
        GenerationNodeKind::Output => "生成结果",
    }
}

/// 提交按钮「生成」文案（运行时就绪时）。
pub const T_GENERATE: &str = "生成";
/// 提交按钮「查看安装」（安装中）。
pub const T_VIEW_INSTALL: &str = "查看安装";
/// 提交按钮「检查环境」（运行时错误）。
pub const T_CHECK_ENV: &str = "检查环境";
/// 提交按钮「准备模型」（未就绪）。
pub const T_PREPARE_MODEL: &str = "准备模型";
/// 能力未安装后缀（`GenerationCapability` 的 `${label} · 待安装`）。
pub const T_NOT_INSTALLED: &str = " · 待安装";
/// 生成节点描述为空时的合成器提示（`compileH3Project` 缺描述）。
pub const MSG_EMPTY_PROMPT: &str = "请填写生成描述，或连接已填写的文字节点";
/// 输入已修改提示（上游 `inputStatus`）。
pub const MSG_INPUT_CHANGED: &str = "输入已修改，重新生成后更新结果";
/// 未命名工程（上游项目列表回落文案）。
pub const T_UNTITLED: &str = "未命名作品";
/// 默认工程名（`createGenerationProject`）。
pub const T_DEFAULT_PROJECT: &str = "新的创作";

// ---------------------------------------------------------------------------
// 视图模型（worker → UI；纯数据，可直接单测）
// ---------------------------------------------------------------------------

/// 保存状态（上游 `useGenerationSave` 的 status）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SaveState {
    /// 还没有写入过（上游初始 `等待保存`）。
    #[default]
    Waiting,
    /// 正在写（UI 在命令在途时显示）。
    Saving,
    /// 已保存。
    Saved,
    /// 保存失败（附可直接展示的文案）。
    Failed(String),
}

impl SaveState {
    /// 屏上静态文案。
    pub fn label(&self) -> &str {
        match self {
            Self::Waiting => "等待保存",
            Self::Saving => "保存中",
            Self::Saved => MSG_SAVED,
            Self::Failed(_) => "保存失败",
        }
    }

    /// 是否保存失败。
    pub fn error(&self) -> Option<&str> {
        match self {
            Self::Failed(message) => Some(message),
            _ => None,
        }
    }
}

/// 屏上提示（成功/错误同一条通道；上游 `.canvas-status`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// 自增 id（UI 用它重置 4.5 s 自动消失计时）。
    pub id: u64,
    /// 文案（可直接展示）。
    pub text: String,
    /// 是否为错误（红色）。
    pub error: bool,
}

/// 工程列表项（侧栏「项目」）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSummary {
    /// 工程 id。
    pub id: String,
    /// 展示名（空 → [`T_UNTITLED`]）。
    pub name: String,
    /// 更新时间（ISO-8601，排序用）。
    pub updated_at: String,
}

/// 一条连线的视图。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeView {
    /// 连线 id。
    pub id: String,
    /// 源节点 id。
    pub source: String,
    /// 目标节点 id。
    pub target: String,
    /// 用途（首/尾帧）。
    pub role: Option<EdgeRole>,
}

/// 生成任务视图（只保留屏上需要的字段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobView {
    /// 任务 id。
    pub id: String,
    /// 状态。
    pub state: GenerationJobState,
    /// 进度百分比 0–100（上游 `Math.round(job.progress * 100)`）。
    pub percent: u32,
    /// 阶段文案。
    pub stage: String,
    /// 失败文案。
    pub error: Option<String>,
    /// 更新时间（排序/展示）。
    pub updated_at: String,
}

impl JobView {
    /// 是否进行中（可取消）。
    pub fn is_active(&self) -> bool {
        self.state.is_active()
    }

    /// 是否已请求取消。
    pub fn cancelling(&self) -> bool {
        self.state == GenerationJobState::Cancelling
    }
}

/// 生成节点参数 + 运行时标签。
#[derive(Debug, Clone, PartialEq)]
pub struct H3View {
    /// 能力。
    pub variant: H3Variant,
    /// 时长 4–15 秒。
    pub duration_seconds: i64,
    /// 画幅。
    pub aspect_ratio: crate::logic::generation::project::AspectRatio,
    /// 分辨率。
    pub resolution: Option<crate::logic::generation::project::Resolution>,
    /// 种子。
    pub seed: i64,
    /// 运行时是否就绪（按钮可提交）。
    pub ready: bool,
    /// 该能力对应的模型是否就绪（决定 ` · 待安装`）。
    pub variant_ready: bool,
    /// 能力标签（`首尾帧` / `首尾帧 · 待安装`）。
    pub capability_label: String,
    /// 提交按钮文案（`生成` / `准备模型` / `查看安装` / `检查环境`）。
    pub submit_label: String,
}

/// 生成节点的直接输入（合成器缩略图）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefView {
    /// 连线 id（断开用）。
    pub edge_id: String,
    /// 源节点 id。
    pub source_id: String,
    /// 源节点种类。
    pub kind: GenerationNodeKind,
    /// 用途（首/尾帧）。
    pub role: EdgeRole,
    /// 缩略图标签（`动作描述` / `首帧` / `图片 1` …）。
    pub label: String,
    /// 是否有可展示的素材（本增量不加载缩略图，只决定标签）。
    pub has_asset: bool,
}

/// 一个画布节点。
#[derive(Debug, Clone, PartialEq)]
pub struct NodeView {
    /// id。
    pub id: String,
    /// 种类。
    pub kind: GenerationNodeKind,
    /// 标题（`name` 或 `视频 01` / `文字输入` …）。
    pub title: String,
    /// 画布位置（flow 坐标）。
    pub position: CanvasPosition,
    /// 文字节点的文本。
    pub text: Option<String>,
    /// 生成节点自己的描述。
    pub prompt: Option<String>,
    /// 生成节点参数。
    pub h3: Option<H3View>,
    /// 直接输入。
    pub refs: Vec<RefView>,
    /// 参考节点是否已绑定素材（本增量不加载缩略图，只决定空态文案）。
    pub has_asset: bool,
    /// 进行中的任务。
    pub job: Option<JobView>,
    /// 最近一次成功的任务。
    pub result: Option<JobView>,
    /// 输入提示（上游 `inputStatus`；`None` = 无提示）。
    pub input_hint: Option<String>,
    /// 是否选中。
    pub selected: bool,
}

impl NodeView {
    /// 参考数量（上游 `footer` 的 `N 个参考`）。
    pub fn reference_count(&self) -> usize {
        self.refs.len()
    }

    /// 是否进行中。
    pub fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(JobView::is_active)
    }

    /// 节点主体是否生成中（进度/阶段文案）。
    pub fn working(&self) -> bool {
        self.job.as_ref().is_some_and(JobView::is_active)
    }
}

/// 当前工程的绘制视图。
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectView {
    /// 工程 id。
    pub id: String,
    /// 工程名。
    pub name: String,
    /// 节点。
    pub nodes: Vec<NodeView>,
    /// 连线。
    pub edges: Vec<EdgeView>,
}

impl ProjectView {
    /// 按 id 找节点。
    pub fn node(&self, id: &str) -> Option<&NodeView> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// 当前选中节点（单选）。
    pub fn single_selected(&self) -> Option<&NodeView> {
        let mut selected = self.nodes.iter().filter(|node| node.selected);
        let first = selected.next()?;
        selected.next().is_none().then_some(first)
    }

    /// 生成节点按画布顺序编号（`视频 01`）。
    pub fn generator_ordinal(&self, id: &str) -> Option<usize> {
        self.nodes
            .iter()
            .filter(|node| node.kind == GenerationNodeKind::H3Generate)
            .position(|node| node.id == id)
    }
}

/// 一次读取的完整画布数据（UI 只持有它 + 本地交互状态）。
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasData {
    /// 工程列表（侧栏）。
    pub projects: Vec<ProjectSummary>,
    /// 当前工程（加载后必然存在：无工程时 worker 已自动新建默认工程）。
    pub current: ProjectView,
    /// 选中节点。
    pub selection: Vec<String>,
    /// 选中连线。
    pub selected_edge: Option<String>,
    /// 保存状态。
    pub save: SaveState,
    /// 屏上提示。
    pub notice: Option<Notice>,
    /// 与已保存工程不同（正常情况下保存是同步的，恒为 false；失败/在途时用于提示）。
    pub dirty: bool,
}

impl CanvasData {
    /// 当前工程名（空名回落「未命名作品」）。
    pub fn project_name(&self) -> &str {
        if self.current.name.is_empty() {
            T_UNTITLED
        } else {
            &self.current.name
        }
    }
}

// ---------------------------------------------------------------------------
// 编辑命令（UI → worker；纯数据、可单测）
// ---------------------------------------------------------------------------

/// 一条画布编辑（全部在 worker 里对工程副本执行 + 保存）。
#[derive(Debug, Clone, PartialEq)]
pub enum CanvasMutation {
    /// 改工程名。
    RenameProject {
        /// 新名称（trim 后 ≤120）。
        name: String,
    },
    /// 移动节点（flow 坐标，夹到 ±50000）。
    MoveNode {
        /// 节点 id。
        id: String,
        /// x。
        x: f64,
        /// y。
        y: f64,
    },
    /// 添加节点；`source` 存在时同时连线（上游「连接到新节点」，新节点是目标）。
    AddNode {
        /// 种类。
        kind: GenerationNodeKind,
        /// x。
        x: f64,
        /// y。
        y: f64,
        /// 源节点 id。
        source: Option<String>,
    },
    /// 添加图片参考节点并连接到生成节点（上游素材选择器的最小实现）。
    AddReference {
        /// 生成节点 id。
        target: String,
        /// x。
        x: f64,
        /// y。
        y: f64,
    },
    /// 删除节点（连带删除其连线）。
    DeleteNode {
        /// 节点 id。
        id: String,
    },
    /// 复制为变体（保留输入）。
    DuplicateNode {
        /// 节点 id。
        id: String,
    },
    /// 改文字节点内容。
    SetText {
        /// 节点 id。
        id: String,
        /// 新文本（≤12000）。
        text: String,
    },
    /// 改生成节点描述。
    SetPrompt {
        /// 节点 id。
        id: String,
        /// 新描述（≤12000）。
        prompt: String,
    },
    /// 改时长（夹到 4–15）。
    SetDuration {
        /// 节点 id。
        id: String,
        /// 秒。
        seconds: i64,
    },
    /// 改画幅。
    SetAspect {
        /// 节点 id。
        id: String,
        /// 画幅。
        aspect: crate::logic::generation::project::AspectRatio,
    },
    /// 改分辨率。
    SetResolution {
        /// 节点 id。
        id: String,
        /// 分辨率（None = 自动）。
        resolution: Option<crate::logic::generation::project::Resolution>,
    },
    /// 改种子（夹到 0–2147483647）。
    SetSeed {
        /// 节点 id。
        id: String,
        /// 种子。
        seed: i64,
    },
    /// 切换生成能力。
    ChangeCapability {
        /// 节点 id。
        id: String,
        /// 新能力。
        variant: H3Variant,
    },
    /// 连线（源 → 目标生成节点）。
    Connect {
        /// 源节点。
        source: String,
        /// 目标生成节点。
        target: String,
    },
    /// 断开连线。
    Disconnect {
        /// 连线 id。
        edge_id: String,
    },
    /// 改连线用途（首帧/尾帧/参考）。
    SetEdgeRole {
        /// 连线 id。
        edge_id: String,
        /// 新用途。
        role: EdgeRole,
    },
}

impl CanvasMutation {
    /// 诊断日志用名称。
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::RenameProject { .. } => "rename-project",
            Self::MoveNode { .. } => "move-node",
            Self::AddNode { .. } => "add-node",
            Self::AddReference { .. } => "add-reference",
            Self::DeleteNode { .. } => "delete-node",
            Self::DuplicateNode { .. } => "duplicate-node",
            Self::SetText { .. } => "set-text",
            Self::SetPrompt { .. } => "set-prompt",
            Self::SetDuration { .. } => "set-duration",
            Self::SetAspect { .. } => "set-aspect",
            Self::SetResolution { .. } => "set-resolution",
            Self::SetSeed { .. } => "set-seed",
            Self::ChangeCapability { .. } => "change-capability",
            Self::Connect { .. } => "connect",
            Self::Disconnect { .. } => "disconnect",
            Self::SetEdgeRole { .. } => "set-edge-role",
        }
    }
}

// ---------------------------------------------------------------------------
// 纯命令语义（先克隆 → 修改 → 校验；保存前绝不改动 current）
// ---------------------------------------------------------------------------

/// 一条编辑的结果：新工程 + 可选成功提示（失败返回可直接展示的文案）。
///
/// 参数编辑/移动/改名不产生提示（上游同样不设置 `.canvas-status` 文案）。
pub type MutationResult = Result<(GenerationProject, Option<String>), String>;

fn is_busy(jobs: &[GenerationJob], project_id: &str, node_id: &str) -> bool {
    jobs.iter()
        .any(|job| job.project_id == project_id && job.node_id == node_id && job.state.is_active())
}

fn node_with_position(node: &GenerationNode, position: CanvasPosition) -> GenerationNode {
    let mut next = node.clone();
    match &mut next {
        GenerationNode::Prompt {
            position: value, ..
        }
        | GenerationNode::ImageReference {
            position: value, ..
        }
        | GenerationNode::VideoReference {
            position: value, ..
        }
        | GenerationNode::AudioReference {
            position: value, ..
        }
        | GenerationNode::H3Generate {
            position: value, ..
        }
        | GenerationNode::Output {
            position: value, ..
        } => *value = position,
    }
    next
}

fn node_with_text(node: &GenerationNode, text: &str) -> GenerationNode {
    match node {
        GenerationNode::Prompt {
            id,
            position,
            name,
            result_job_id,
            ..
        } => GenerationNode::Prompt {
            id: id.clone(),
            position: *position,
            name: name.clone(),
            result_job_id: result_job_id.clone(),
            text: text.to_string(),
        },
        other => other.clone(),
    }
}

fn node_with_prompt(node: &GenerationNode, prompt: Option<String>) -> GenerationNode {
    match node {
        GenerationNode::H3Generate {
            id,
            position,
            name,
            result_job_id,
            variant,
            duration_seconds,
            aspect_ratio,
            resolution,
            seed,
            ..
        } => GenerationNode::H3Generate {
            id: id.clone(),
            position: *position,
            name: name.clone(),
            result_job_id: result_job_id.clone(),
            prompt: prompt.clone(),
            variant: *variant,
            duration_seconds: *duration_seconds,
            aspect_ratio: *aspect_ratio,
            resolution: *resolution,
            seed: *seed,
        },
        other => other.clone(),
    }
}

fn node_with_params(node: &GenerationNode, params: H3NodeParams<'_>) -> GenerationNode {
    match node {
        GenerationNode::H3Generate {
            id,
            position,
            name,
            result_job_id,
            ..
        } => GenerationNode::H3Generate {
            id: id.clone(),
            position: *position,
            name: name.clone(),
            result_job_id: result_job_id.clone(),
            prompt: params.prompt.map(str::to_string),
            variant: params.variant,
            duration_seconds: params.duration_seconds,
            aspect_ratio: params.aspect_ratio,
            resolution: params.resolution,
            seed: params.seed,
        },
        other => other.clone(),
    }
}

fn node_with_result_job(node: &GenerationNode, result: Option<String>) -> GenerationNode {
    let mut next = node.clone();
    match &mut next {
        GenerationNode::Prompt { result_job_id, .. }
        | GenerationNode::ImageReference { result_job_id, .. }
        | GenerationNode::VideoReference { result_job_id, .. }
        | GenerationNode::AudioReference { result_job_id, .. }
        | GenerationNode::H3Generate { result_job_id, .. }
        | GenerationNode::Output { result_job_id, .. } => *result_job_id = result,
    }
    next
}

/// 对工程副本执行一条编辑（**不落盘**）。
///
/// 纯函数：只依赖工程与任务列表，单测可直接覆盖每一条命令的语义与错误文案。
pub fn apply_mutation(
    project: &GenerationProject,
    mutation: &CanvasMutation,
    jobs: &[GenerationJob],
) -> MutationResult {
    let project_id = project.id.as_str();
    match mutation {
        CanvasMutation::RenameProject { name } => {
            let trimmed = name.trim();
            if trimmed.chars().count() > MAX_NAME {
                return Err(MSG_NAME_TOO_LONG.to_string());
            }
            let mut next = project.clone();
            next.name = trimmed.to_string();
            Ok((next, None))
        }
        CanvasMutation::MoveNode { id, x, y } => {
            let node = project
                .node(id)
                .ok_or_else(|| MSG_NODE_MISSING.to_string())?;
            let position = CanvasPosition::clamped(*x, *y);
            let mut next = project.clone();
            next.nodes
                .iter_mut()
                .find(|item| item.id() == id)
                .map(|item| *item = node_with_position(node, position))
                .ok_or_else(|| MSG_NODE_MISSING.to_string())?;
            Ok((next, None))
        }
        CanvasMutation::AddNode { kind, x, y, source } => {
            if project.nodes.len() >= MAX_NODES
                || (source.is_some() && project.edges.len() >= MAX_EDGES)
            {
                return Err(MSG_NODE_OR_EDGE_LIMIT.to_string());
            }
            let node = new_generation_node(*kind, CanvasPosition::clamped(*x, *y));
            let mut next = project.clone();
            next.nodes.push(node.clone());
            if let Some(source_id) = source {
                let source_node = next
                    .node(source_id)
                    .ok_or_else(|| MSG_NODE_MISSING.to_string())?
                    .id()
                    .to_string();
                let role = new_connection_role(&next, &source_node, node.id());
                if let Some(error) = connection_error(&next, &source_node, node.id(), role, true) {
                    return Err(error);
                }
                let mut edge = GenerationEdge::new(source_node, node.id());
                edge.role = role;
                next.edges.push(edge);
            }
            let message = if source.is_some() {
                MSG_ADD_DOWNSTREAM.to_string()
            } else {
                format!("已添加{}", kind_label(*kind))
            };
            Ok((next, Some(message)))
        }
        CanvasMutation::AddReference { target, x, y } => {
            if project.nodes.len() >= MAX_NODES || project.edges.len() >= MAX_EDGES {
                return Err(MSG_NODE_OR_EDGE_LIMIT.to_string());
            }
            if project.generator(target).is_none() {
                return Err(MSG_PICK_GENERATOR.to_string());
            }
            if is_busy(jobs, project_id, target) {
                return Err(MSG_BUSY_INPUT.to_string());
            }
            let node = new_generation_node(
                GenerationNodeKind::ImageReference,
                CanvasPosition::clamped(*x, *y),
            );
            let mut next = project.clone();
            next.nodes.push(node.clone());
            let role = new_connection_role(&next, node.id(), target);
            if let Some(error) = connection_error(&next, node.id(), target, role, true) {
                return Err(error);
            }
            let mut edge = GenerationEdge::new(node.id(), target);
            edge.role = role;
            next.edges.push(edge);
            Ok((next, Some(MSG_REFERENCE_ADDED.to_string())))
        }
        CanvasMutation::DeleteNode { id } => {
            let node = project
                .node(id)
                .ok_or_else(|| MSG_NODE_MISSING.to_string())?;
            let busy = is_busy(jobs, project_id, id)
                || project.edges.iter().any(|edge| {
                    edge.source == *id
                        && edge.target != *id
                        && is_busy(jobs, project_id, &edge.target)
                });
            if busy {
                return Err(MSG_NODE_REFERENCED.to_string());
            }
            let mut next = project.clone();
            next.nodes.retain(|item| item.id() != node.id());
            next.edges
                .retain(|edge| edge.source != *id && edge.target != *id);
            Ok((next, None))
        }
        CanvasMutation::DuplicateNode { id } => {
            let (next, _) =
                duplicate_generation_branch(project, id).map_err(|error| error.message)?;
            Ok((next, Some(MSG_VARIANT_CREATED.to_string())))
        }
        CanvasMutation::SetText { id, text } => {
            let node = project
                .node(id)
                .ok_or_else(|| MSG_NODE_MISSING.to_string())?;
            if node.kind() != GenerationNodeKind::Prompt {
                return Err(MSG_PICK_PROMPT.to_string());
            }
            if text.chars().count() > MAX_NODE_TEXT {
                return Err(MSG_TEXT_TOO_LONG.to_string());
            }
            let mut next = project.clone();
            replace_node(&mut next, node_with_text(node, text));
            Ok((next, None))
        }
        CanvasMutation::SetPrompt { id, prompt } => {
            let node = project
                .node(id)
                .ok_or_else(|| MSG_NODE_MISSING.to_string())?;
            if node.kind() != GenerationNodeKind::H3Generate {
                return Err(MSG_PICK_GENERATOR.to_string());
            }
            if is_busy(jobs, project_id, id) {
                return Err(MSG_BUSY_INPUT.to_string());
            }
            if prompt.chars().count() > MAX_NODE_TEXT {
                return Err(MSG_PROMPT_TOO_LONG.to_string());
            }
            let value = (!prompt.trim().is_empty()).then(|| prompt.to_string());
            let mut next = project.clone();
            replace_node(&mut next, node_with_prompt(node, value));
            Ok((next, None))
        }
        CanvasMutation::SetDuration { id, seconds } => {
            let node = generator(project, id, jobs, project_id)?;
            let params = node.h3_params().expect("generator 已过滤 H3 节点");
            let mut next = project.clone();
            replace_node(
                &mut next,
                node_with_params(
                    node,
                    H3NodeParams {
                        duration_seconds: (*seconds)
                            .clamp(MIN_DURATION_SECONDS, MAX_DURATION_SECONDS),
                        ..params
                    },
                ),
            );
            Ok((next, None))
        }
        CanvasMutation::SetAspect { id, aspect } => {
            let node = generator(project, id, jobs, project_id)?;
            let params = node.h3_params().expect("generator 已过滤 H3 节点");
            let mut next = project.clone();
            replace_node(
                &mut next,
                node_with_params(
                    node,
                    H3NodeParams {
                        aspect_ratio: *aspect,
                        ..params
                    },
                ),
            );
            Ok((next, None))
        }
        CanvasMutation::SetResolution { id, resolution } => {
            let node = generator(project, id, jobs, project_id)?;
            let params = node.h3_params().expect("generator 已过滤 H3 节点");
            let mut next = project.clone();
            replace_node(
                &mut next,
                node_with_params(
                    node,
                    H3NodeParams {
                        resolution: *resolution,
                        ..params
                    },
                ),
            );
            Ok((next, None))
        }
        CanvasMutation::SetSeed { id, seed } => {
            let node = generator(project, id, jobs, project_id)?;
            let params = node.h3_params().expect("generator 已过滤 H3 节点");
            let mut next = project.clone();
            replace_node(
                &mut next,
                node_with_params(
                    node,
                    H3NodeParams {
                        seed: (*seed).clamp(0, MAX_SEED),
                        ..params
                    },
                ),
            );
            Ok((next, None))
        }
        CanvasMutation::ChangeCapability { id, variant } => {
            if project.generator(id).is_none() {
                return Err(MSG_PICK_GENERATOR.to_string());
            }
            if is_busy(jobs, project_id, id) {
                return Err(MSG_BUSY_INPUT.to_string());
            }
            let next = change_generation_capability(project, id, *variant)
                .map_err(|error: GenerationError| error.message)?;
            Ok((next, Some(MSG_CAPABILITY_CHANGED.to_string())))
        }
        CanvasMutation::Connect { source, target } => {
            if is_busy(jobs, project_id, target) {
                return Err(MSG_BUSY_INPUT.to_string());
            }
            if project.edges.len() >= MAX_EDGES {
                return Err(MSG_EDGE_LIMIT.to_string());
            }
            let role = new_connection_role(project, source, target);
            if let Some(error) = connection_error(project, source, target, role, true) {
                return Err(error);
            }
            let mut next = project.clone();
            let mut edge = GenerationEdge::new(source, target);
            edge.role = role;
            next.edges.push(edge);
            Ok((next, Some(MSG_CONNECTED.to_string())))
        }
        CanvasMutation::Disconnect { edge_id } => {
            let edge = project
                .edges
                .iter()
                .find(|edge| edge.id == *edge_id)
                .ok_or_else(|| MSG_EDGE_MISSING.to_string())?;
            if is_busy(jobs, project_id, &edge.target) {
                return Err(MSG_BUSY_REFERENCE.to_string());
            }
            let mut next = project.clone();
            next.edges.retain(|item| item.id != *edge_id);
            Ok((next, Some(MSG_DISCONNECTED.to_string())))
        }
        CanvasMutation::SetEdgeRole { edge_id, role } => {
            let edge = project
                .edges
                .iter()
                .find(|edge| edge.id == *edge_id)
                .cloned()
                .ok_or_else(|| MSG_EDGE_MISSING.to_string())?;
            if is_busy(jobs, project_id, &edge.target) {
                return Err(MSG_BUSY_REFERENCE.to_string());
            }
            let previous = reference_role(project, &edge);
            let mut next = project.clone();
            for item in &mut next.edges {
                if item.id == *edge_id {
                    item.role = Some(*role);
                } else if item.target == edge.target
                    && *role != EdgeRole::Reference
                    && reference_role(project, item) == *role
                {
                    // 上游：占用同一输入位置的另一条边换到原用途。
                    item.role = Some(previous);
                }
            }
            Ok((next, None))
        }
    }
}

fn generator<'a>(
    project: &'a GenerationProject,
    id: &str,
    jobs: &[GenerationJob],
    project_id: &str,
) -> Result<&'a GenerationNode, String> {
    let node = project
        .generator(id)
        .ok_or_else(|| MSG_PICK_GENERATOR.to_string())?;
    if is_busy(jobs, project_id, id) {
        return Err(MSG_BUSY_INPUT.to_string());
    }
    Ok(node)
}

fn replace_node(project: &mut GenerationProject, node: GenerationNode) {
    if let Some(slot) = project.nodes.iter_mut().find(|item| item.id() == node.id()) {
        *slot = node;
    }
}

// ---------------------------------------------------------------------------
// 视图模型构建（纯函数；worker 只补上 Store 里读到的数据）
// ---------------------------------------------------------------------------

/// 屏上标题（上游 `generation-workspace.tsx:296` 的 `title`）。
pub fn node_title(project: &GenerationProject, node: &GenerationNode) -> String {
    if let Some(name) = node.name().filter(|name| !name.is_empty()) {
        return name.to_string();
    }
    if node.kind() == GenerationNodeKind::H3Generate {
        let ordinal = project
            .nodes
            .iter()
            .filter(|item| item.kind() == GenerationNodeKind::H3Generate)
            .position(|item| item.id() == node.id())
            .unwrap_or(0);
        return format!("视频 {:02}", ordinal + 1);
    }
    kind_label(node.kind()).to_string()
}

fn job_view(job: &GenerationJob) -> JobView {
    JobView {
        id: job.id.clone(),
        state: job.state,
        percent: (job.progress * 100.0).round().clamp(0.0, 100.0) as u32,
        stage: job.stage.clone(),
        error: job.error.clone(),
        updated_at: job.updated_at.clone(),
    }
}

fn latest_job<'a>(
    jobs: &'a [GenerationJob],
    project_id: &str,
    node_id: &str,
    filter: impl Fn(GenerationJobState) -> bool,
) -> Option<&'a GenerationJob> {
    jobs.iter()
        .find(|job| job.project_id == project_id && job.node_id == node_id && filter(job.state))
}

/// 运行时状态 →（就绪、能力就绪、能力标签、提交文案）。
///
/// 逐条对照上游 `generation-workspace.tsx:284-285` 与 `GenerationCapability`。
pub fn evaluate_runtime(
    runtime: &H3RuntimeStatus,
    variant: H3Variant,
) -> (bool, bool, String, String) {
    let setup = runtime.setup.as_ref();
    let variant_ready = setup
        .map(|setup| {
            setup
                .profiles
                .iter()
                .any(|profile: &ModelProfileStatus| profile.variant == variant && profile.ready)
        })
        .unwrap_or(false);
    let ready = match setup {
        Some(setup) => {
            setup.engine_ready
                && setup.license_accepted
                && runtime.status != H3RuntimeState::Error
                && variant_ready
        }
        None => runtime.status == H3RuntimeState::Ready,
    };
    let capability = if setup.is_some() && !variant_ready {
        format!("{}{T_NOT_INSTALLED}", variant.label())
    } else {
        variant.label().to_string()
    };
    let submit = if ready {
        T_GENERATE.to_string()
    } else if setup
        .map(|setup| setup.state == H3SetupState::Installing)
        .unwrap_or(false)
    {
        T_VIEW_INSTALL.to_string()
    } else if runtime.status == H3RuntimeState::Error {
        T_CHECK_ENV.to_string()
    } else {
        T_PREPARE_MODEL.to_string()
    };
    (ready, variant_ready, capability, submit)
}

/// 合成器缩略图标签（上游 `refs()` 的 `indexedLabel` / 用途标签）。
fn reference_label(
    project: &GenerationProject,
    edge: &GenerationEdge,
    source: &GenerationNode,
    target: &GenerationNode,
    image_index: usize,
    video_index: usize,
) -> String {
    let full_reference = target
        .h3_params()
        .map(|params| params.variant == H3Variant::Ref2va)
        .unwrap_or(false);
    let image_source = source.kind() == GenerationNodeKind::ImageReference;
    if full_reference && image_source {
        return format!("图片 {image_index}");
    }
    if full_reference
        && matches!(
            source.kind(),
            GenerationNodeKind::VideoReference
                | GenerationNodeKind::H3Generate
                | GenerationNodeKind::Output
        )
    {
        return format!("视频 {video_index}");
    }
    if source.kind() == GenerationNodeKind::Prompt {
        return "动作描述".to_string();
    }
    if image_source && target.kind() == GenerationNodeKind::H3Generate && !full_reference {
        return match reference_role(project, edge) {
            EdgeRole::Reference => "参考图",
            EdgeRole::FirstFrame => "首帧",
            EdgeRole::LastFrame => "尾帧",
        }
        .to_string();
    }
    kind_label(source.kind()).to_string()
}

/// 工程 + 任务 + 运行时 → 绘制视图（纯函数）。
pub fn project_view(
    project: &GenerationProject,
    jobs: &[GenerationJob],
    runtime: &H3RuntimeStatus,
    resolver: &dyn GenerationResolver,
    selection: &[String],
) -> ProjectView {
    let selected = |id: &str| selection.iter().any(|item| item == id);
    let nodes = project
        .nodes
        .iter()
        .map(|node| {
            let mut refs = Vec::new();
            let mut image_index = 0usize;
            let mut video_index = 0usize;
            for (edge, source) in ordered_inputs(project, node.id()) {
                if source.kind() == GenerationNodeKind::ImageReference {
                    image_index += 1;
                }
                if matches!(
                    source.kind(),
                    GenerationNodeKind::VideoReference
                        | GenerationNodeKind::H3Generate
                        | GenerationNodeKind::Output
                ) {
                    video_index += 1;
                }
                refs.push(RefView {
                    edge_id: edge.id.clone(),
                    source_id: source.id().to_string(),
                    kind: source.kind(),
                    role: reference_role(project, edge),
                    label: reference_label(project, edge, source, node, image_index, video_index),
                    has_asset: source.asset_id().is_some()
                        || source.kind() == GenerationNodeKind::Prompt
                        || matches!(
                            source.kind(),
                            GenerationNodeKind::H3Generate | GenerationNodeKind::Output
                        ),
                });
            }
            // 输出节点跟随其上游生成节点（上游 `owner()`）。
            let owner = if node.kind() == GenerationNodeKind::Output {
                project
                    .edges
                    .iter()
                    .find(|edge| edge.target == node.id())
                    .map(|edge| edge.source.as_str())
                    .unwrap_or(node.id())
            } else {
                node.id()
            };
            let job =
                latest_job(jobs, &project.id, owner, GenerationJobState::is_active).map(job_view);
            let result = latest_job(jobs, &project.id, owner, |state| {
                state == GenerationJobState::Succeeded
            })
            .map(job_view);
            let input_hint = if node.kind() == GenerationNodeKind::H3Generate {
                match compile_h3_project(project, node.id(), resolver) {
                    Ok(input) => {
                        let changed = latest_job(jobs, &project.id, node.id(), |state| {
                            state == GenerationJobState::Succeeded
                        })
                        .and_then(|job| job.input.clone())
                        .map(|previous| previous != input)
                        .unwrap_or(false);
                        changed.then(|| MSG_INPUT_CHANGED.to_string())
                    }
                    Err(error) => Some(error.message),
                }
            } else {
                None
            };
            let h3 = node.h3_params().map(|params| {
                let (ready, variant_ready, capability_label, submit_label) =
                    evaluate_runtime(runtime, params.variant);
                H3View {
                    variant: params.variant,
                    duration_seconds: params.duration_seconds,
                    aspect_ratio: params.aspect_ratio,
                    resolution: params.resolution,
                    seed: params.seed,
                    ready,
                    variant_ready,
                    capability_label,
                    submit_label,
                }
            });
            NodeView {
                id: node.id().to_string(),
                kind: node.kind(),
                title: node_title(project, node),
                position: node.position(),
                text: node.text().map(str::to_string),
                prompt: node
                    .h3_params()
                    .and_then(|params| params.prompt.map(str::to_string)),
                h3,
                refs,
                has_asset: node.asset_id().is_some(),
                job,
                result,
                input_hint,
                selected: selected(node.id()),
            }
        })
        .collect();
    let edges = project
        .edges
        .iter()
        .map(|edge| EdgeView {
            id: edge.id.clone(),
            source: edge.source.clone(),
            target: edge.target.clone(),
            role: edge.role,
        })
        .collect();
    ProjectView {
        id: project.id.clone(),
        name: project.name.clone(),
        nodes,
        edges,
    }
}

impl EdgeView {
    /// 是否当前选中。
    pub fn is_selected(&self, selected_edge: Option<&str>) -> bool {
        selected_edge == Some(self.id.as_str())
    }
}

/// 默认选择：第一个视频生成节点（上游 `selectedIds` 初始值）。
pub fn default_selection(project: &GenerationProject) -> Vec<String> {
    project
        .nodes
        .iter()
        .find(|node| node.kind() == GenerationNodeKind::H3Generate)
        .map(|node| vec![node.id().to_string()])
        .unwrap_or_default()
}

/// 只保留工程里仍存在的节点 id；为空时回落到默认选择。
pub fn sanitize_selection(project: &GenerationProject, ids: &[String]) -> Vec<String> {
    let kept: Vec<String> = ids
        .iter()
        .filter(|id| project.node(id).is_some())
        .cloned()
        .collect();
    if kept.is_empty() {
        default_selection(project)
    } else {
        kept
    }
}

// ---------------------------------------------------------------------------
// 上次选择（`<data>/generation/canvas-ui.json`）
// ---------------------------------------------------------------------------

/// 工程列表持久化在 Store；「上次打开哪个工程/选中哪些节点」属于 UI 状态，
/// 放在生成数据目录下的一个小 JSON 里（不改 Store schema）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CanvasUiState {
    /// 上次打开的工程 id。
    pub project_id: Option<String>,
    /// 上次选中的节点。
    pub node_ids: Vec<String>,
    /// 上次选中的连线。
    pub edge_id: Option<String>,
}

const UI_STATE_FILE: &str = "canvas-ui.json";

fn ui_state_path(root: &Path) -> PathBuf {
    root.join("generation").join(UI_STATE_FILE)
}

/// 读取上次选择（文件缺失/损坏 → 默认值，不报错）。
pub fn load_ui_state(root: &Path) -> CanvasUiState {
    let path = ui_state_path(root);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return CanvasUiState::default();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return CanvasUiState::default();
    };
    let project_id = value
        .get("projectId")
        .and_then(|value| value.as_str())
        .map(str::to_string);
    let node_ids = value
        .get("nodeIds")
        .and_then(|value| value.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let edge_id = value
        .get("edgeId")
        .and_then(|value| value.as_str())
        .map(str::to_string);
    CanvasUiState {
        project_id,
        node_ids,
        edge_id,
    }
}

/// 原子写上次选择（临时文件 + rename；失败返回 false，不影响屏上交互）。
pub fn save_ui_state(root: &Path, state: &CanvasUiState) -> bool {
    let path = ui_state_path(root);
    let Some(parent) = path.parent() else {
        return false;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return false;
    }
    let value = serde_json::json!({
        "version": 1,
        "projectId": state.project_id,
        "nodeIds": state.node_ids,
        "edgeId": state.edge_id,
    });
    let Ok(bytes) = serde_json::to_vec_pretty(&value) else {
        return false;
    };
    let tmp = path.with_extension("json.tmp");
    let _ = std::fs::remove_file(&tmp);
    if std::fs::write(&tmp, bytes).is_err() {
        return false;
    }
    let _ = std::fs::remove_file(&path);
    std::fs::rename(&tmp, &path).is_ok()
}

// ---------------------------------------------------------------------------
// worker 后端接口
// ---------------------------------------------------------------------------

/// 一次操作的结果：新快照 + 可展示错误（错误时快照仍是最新回滚后的状态）。
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasOutcome {
    /// UI 要应用的数据。
    pub data: CanvasData,
    /// 操作错误（`None` = 成功）。
    pub error: Option<String>,
}

impl CanvasOutcome {
    fn ok(data: CanvasData) -> Self {
        Self { data, error: None }
    }

    fn failed(data: CanvasData, error: impl Into<String>) -> Self {
        Self {
            data,
            error: Some(error.into()),
        }
    }
}

/// 离屏验收辅助（`--skia-screen --screen-live`，独立 CLI 进程，不是 UI 线程）：
/// 按数据根读一次真实画布数据（无工程时与上游一致，自动新建并落盘默认工程）。
pub fn load_evidence(data_root: &Path) -> Result<CanvasData, String> {
    let mut backend = GenerationCanvasBackend::for_data_dir(data_root);
    backend.snapshot().map(|outcome| outcome.data)
}

/// worker 独占的生成域端口。
///
/// 生产实现是 [`GenerationCanvasBackend`]（`Store` + [`GenerationRuntime`] 的唯一使用点）；
/// 单测注入假实现，**默认不打开 Store、不弹 rfd、不 spawn ComfyUI**。
pub trait CanvasBackend: Send {
    /// 读取当前工程快照（首次调用时加载工程 + 运行时状态）。
    fn snapshot(&mut self) -> Result<CanvasOutcome, String>;
    /// 新建默认工程（先保存当前工程，失败时不切换）。
    fn new_project(&mut self) -> Result<CanvasOutcome, String>;
    /// 打开工程（先保存当前工程，失败时不切换）。
    fn open_project(&mut self, id: &str) -> Result<CanvasOutcome, String>;
    /// 显式保存。
    fn save(&mut self) -> Result<CanvasOutcome, String>;
    /// 执行一条编辑（失败回滚）。
    fn apply(&mut self, mutation: CanvasMutation) -> Result<CanvasOutcome, String>;
    /// 提交生成（任务进入任务中心）。
    fn submit(&mut self, node_id: &str) -> Result<CanvasOutcome, String>;
    /// 取消进行中的生成。
    fn cancel(&mut self, job_id: &str) -> Result<CanvasOutcome, String>;
    /// 记住上次选择（不产生事件）。
    fn remember_selection(&mut self, project_id: &str, node_ids: &[String], edge_id: Option<&str>);
    /// 退出收尾。
    fn shutdown(&mut self) -> Result<(), String>;
}

/// 生成域里解析素材/上游输出的解析器（`compile_h3_project` 的 `inputStatus` 用）。
struct StoreResolver<'a> {
    store: &'a Store,
    project_id: &'a str,
}

impl GenerationResolver for StoreResolver<'_> {
    fn asset(&self, asset_id: &str) -> Option<AssetRef> {
        let asset = self.store.asset(asset_id).ok()?;
        let kind = match crate::logic::store::contracts::asset_kind(&asset)? {
            "image" => crate::logic::generation::ReferenceKind::Image,
            "video" => crate::logic::generation::ReferenceKind::Video,
            "audio" => crate::logic::generation::ReferenceKind::Audio,
            _ => return None,
        };
        Some(AssetRef {
            kind,
            asset_id: asset_id.to_string(),
            name: crate::logic::store::contracts::asset_name(&asset)
                .unwrap_or_default()
                .to_string(),
        })
    }

    fn output(&self, generator_id: &str) -> Option<AssetRef> {
        let jobs = self.store.generation_jobs().ok()?;
        let job = jobs.iter().find(|job| {
            job.project_id == self.project_id
                && job.node_id == generator_id
                && job.state == GenerationJobState::Succeeded
                && job.output_asset_id.is_some()
        })?;
        let asset_id = job.output_asset_id.clone()?;
        let asset = self.store.asset(&asset_id).ok()?;
        let kind = match crate::logic::store::contracts::asset_kind(&asset)? {
            "image" => crate::logic::generation::ReferenceKind::Image,
            "video" => crate::logic::generation::ReferenceKind::Video,
            "audio" => crate::logic::generation::ReferenceKind::Audio,
            _ => return None,
        };
        Some(AssetRef {
            kind,
            asset_id,
            name: crate::logic::store::contracts::asset_name(&asset)
                .unwrap_or_default()
                .to_string(),
        })
    }
}

/// 生产后端：真实 `Store` + `GenerationRuntime`，只在 worker 线程持有。
pub struct GenerationCanvasBackend {
    root: PathBuf,
    store: Option<Store>,
    service: Option<GenerationRuntime>,
    open_error: Option<String>,
    loaded: bool,
    current: Option<GenerationProject>,
    saved: Option<GenerationProject>,
    runtime: H3RuntimeStatus,
    runtime_error: Option<String>,
    selection: Vec<String>,
    selected_edge: Option<String>,
    save_state: SaveState,
    notice: Option<Notice>,
    next_notice: u64,
    ui_state: CanvasUiState,
    #[cfg(test)]
    fail_next_save: Option<String>,
}

impl GenerationCanvasBackend {
    /// 按数据根构造（不打开 Store、不建目录；首次命令才打开）。
    pub fn for_data_dir(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
            store: None,
            service: None,
            open_error: None,
            loaded: false,
            current: None,
            saved: None,
            runtime: H3RuntimeStatus::missing(),
            runtime_error: None,
            selection: Vec::new(),
            selected_edge: None,
            save_state: SaveState::Waiting,
            notice: None,
            next_notice: 1,
            ui_state: CanvasUiState::default(),
            #[cfg(test)]
            fail_next_save: None,
        }
    }

    /// 生产构造：应用数据目录。
    pub fn new() -> Self {
        Self::for_data_dir(data_dir())
    }

    /// 测试注入：下一条保存失败（验证「失败回滚不产生半写工程」）。
    #[cfg(test)]
    fn fail_next_save(&mut self, message: &str) {
        self.fail_next_save = Some(message.to_string());
    }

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
            self.open_error = Some(format!("{MSG_DATA_UNAVAILABLE}{error}"));
            return Err(self.open_error.clone().unwrap_or_default());
        }
        eprintln!(
            "[creation-canvas] worker 已打开生成域（Store + GenerationRuntime）：{}",
            self.root.display()
        );
        Ok(())
    }

    fn store(&self) -> Result<&Store, String> {
        self.store
            .as_ref()
            .ok_or_else(|| "生成域尚未打开".to_string())
    }

    fn notify(&mut self, text: impl Into<String>, error: bool) {
        let id = self.next_notice;
        self.next_notice = self.next_notice.saturating_add(1);
        self.notice = Some(Notice {
            id,
            text: text.into(),
            error,
        });
    }

    fn ensure_loaded(&mut self) -> Result<(), String> {
        if self.loaded {
            return Ok(());
        }
        self.ensure_open()?;
        // 运行时状态只探测一次（只读路径检查；已安装引擎时才做环回探测）。
        if let Some(service) = self.service.as_mut() {
            match service.probe() {
                Ok(status) => self.runtime = status,
                Err(error) => self.runtime_error = Some(error.message),
            }
        }
        self.ui_state = load_ui_state(&self.root);
        let projects = self.store()?.generation_projects().map_err(store_error)?;
        if projects.is_empty() {
            self.create_default_project();
        } else {
            let chosen = self
                .ui_state
                .project_id
                .as_deref()
                .and_then(|id| projects.iter().find(|record| record.project.id == id))
                .unwrap_or(&projects[0]);
            self.enter(chosen.clone(), true);
        }
        self.loaded = true;
        Ok(())
    }

    /// 无工程时自动新建默认工程并落盘（上游 `createGenerationProject()` + 自动保存）。
    fn create_default_project(&mut self) {
        let project = create_generation_project(T_DEFAULT_PROJECT);
        self.selection = default_selection(&project);
        self.selected_edge = None;
        self.save_state = SaveState::Saved;
        match self.save_project(&project) {
            Ok(record) => {
                self.current = Some(record.project.clone());
                self.saved = Some(record.project);
                self.remember_now();
            }
            Err(error) => {
                // 保存失败：仍在内存里显示默认工程（静态基线就是它），保存状态标失败。
                self.current = Some(project);
                self.saved = None;
                self.save_state = SaveState::Failed(error.clone());
                self.notify(error, true);
            }
        }
    }

    fn enter(&mut self, record: GenerationProjectRecord, restore_selection: bool) {
        let project = record.project;
        self.selection =
            if restore_selection && self.ui_state.project_id.as_deref() == Some(&project.id) {
                sanitize_selection(&project, &self.ui_state.node_ids)
            } else {
                default_selection(&project)
            };
        self.selected_edge = if restore_selection
            && self.ui_state.project_id.as_deref() == Some(&project.id)
            && self
                .ui_state
                .edge_id
                .as_deref()
                .is_some_and(|id| project.edges.iter().any(|edge| edge.id == id))
        {
            self.ui_state.edge_id.clone()
        } else {
            None
        };
        self.current = Some(project.clone());
        self.saved = Some(project);
        self.save_state = SaveState::Saved;
        self.notify_clear();
    }

    fn notify_clear(&mut self) {
        self.notice = None;
    }

    /// 生成域保存当前工程（`GenerationService::save`：进行中任务的输入被锁定）。
    fn save_project(
        &mut self,
        project: &GenerationProject,
    ) -> Result<GenerationProjectRecord, String> {
        #[cfg(test)]
        if let Some(message) = self.fail_next_save.take() {
            return Err(message);
        }
        self.ensure_open()?;
        let Some(service) = self.service.as_mut() else {
            return Err("生成域尚未打开".to_string());
        };
        let store = self
            .store
            .as_ref()
            .ok_or_else(|| "生成域尚未打开".to_string())?;
        service.save(store, project).map_err(generation_message)
    }

    /// 提交/编辑：保存成功才替换 `current`；失败保持原工程（回滚）并标保存失败。
    fn commit(&mut self, next: GenerationProject, message: Option<String>) -> Result<(), String> {
        match self.save_project(&next) {
            Ok(record) => {
                self.current = Some(record.project.clone());
                self.saved = Some(record.project);
                self.save_state = SaveState::Saved;
                if let Some(message) = message {
                    self.notify(message, false);
                }
                Ok(())
            }
            Err(error) => {
                self.save_state = SaveState::Failed(error.clone());
                self.notify(error.clone(), true);
                Err(error)
            }
        }
    }

    fn is_dirty(&self) -> bool {
        match (&self.current, &self.saved) {
            (Some(current), Some(saved)) => current != saved,
            (Some(_), None) => true,
            _ => false,
        }
    }

    fn data(&mut self) -> Result<CanvasData, String> {
        let store = self.store()?;
        let projects = store.generation_projects().map_err(store_error)?;
        let jobs = store.generation_jobs().map_err(store_error)?;
        let current = self
            .current
            .as_ref()
            .ok_or_else(|| "画布工程尚未加载".to_string())?;
        let resolver = StoreResolver {
            store,
            project_id: &current.id,
        };
        let projects = projects
            .into_iter()
            .map(|record| ProjectSummary {
                name: if record.project.name.is_empty() {
                    T_UNTITLED.to_string()
                } else {
                    record.project.name.clone()
                },
                id: record.project.id,
                updated_at: record.updated_at,
            })
            .collect();
        let view = project_view(current, &jobs, &self.runtime, &resolver, &self.selection);
        Ok(CanvasData {
            projects,
            current: view,
            selection: self.selection.clone(),
            selected_edge: self.selected_edge.clone(),
            save: self.save_state.clone(),
            notice: self.notice.clone(),
            dirty: self.is_dirty(),
        })
    }

    fn outcome(&mut self, error: Option<String>) -> Result<CanvasOutcome, String> {
        let data = self.data()?;
        Ok(match error {
            Some(error) => CanvasOutcome::failed(data, error),
            None => CanvasOutcome::ok(data),
        })
    }

    fn remember_now(&mut self) {
        let Some(current) = self.current.as_ref() else {
            return;
        };
        let next = CanvasUiState {
            project_id: Some(current.id.clone()),
            node_ids: self.selection.clone(),
            edge_id: self.selected_edge.clone(),
        };
        if next != self.ui_state {
            self.ui_state = next.clone();
            let _ = save_ui_state(&self.root, &next);
        }
    }

    /// 切换工程前先保存当前工程（上游 `choose()` 的 `await save.flush()`）。
    fn flush_before_switch(&mut self) -> Result<(), String> {
        if !self.is_dirty() {
            return Ok(());
        }
        let Some(current) = self.current.clone() else {
            return Ok(());
        };
        match self.save_project(&current) {
            Ok(record) => {
                self.current = Some(record.project.clone());
                self.saved = Some(record.project);
                self.save_state = SaveState::Saved;
                Ok(())
            }
            Err(error) => {
                self.save_state = SaveState::Failed(error.clone());
                Err(MSG_SAVE_FIRST.to_string())
            }
        }
    }

    /// 提交后把节点 `resultJobId` 清掉（上游 `generate()` 的行为）。
    fn clear_result_job(&mut self, node_id: &str) -> Option<GenerationProject> {
        let current = self.current.clone()?;
        let node = current.node(node_id)?.clone();
        let mut next = current;
        replace_node(&mut next, node_with_result_job(&node, None));
        Some(next)
    }
}

fn store_error(error: StoreError) -> String {
    error.message
}

fn generation_message(error: GenerationError) -> String {
    error.message
}

impl Default for GenerationCanvasBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl CanvasBackend for GenerationCanvasBackend {
    fn snapshot(&mut self) -> Result<CanvasOutcome, String> {
        self.ensure_loaded()?;
        if let Some(error) = self.runtime_error.clone() {
            let message = format!("运行环境不可用：{error}");
            let same = self
                .notice
                .as_ref()
                .map(|notice| notice.text == message)
                .unwrap_or(false);
            if !same {
                self.notify(message, true);
            }
        }
        self.outcome(None)
    }

    fn new_project(&mut self) -> Result<CanvasOutcome, String> {
        self.ensure_loaded()?;
        if let Err(message) = self.flush_before_switch() {
            self.notify(message.clone(), true);
            return self.outcome(Some(message));
        }
        let project = create_generation_project(T_DEFAULT_PROJECT);
        match self.save_project(&project) {
            Ok(record) => {
                self.enter(record, false);
                self.remember_now();
                self.outcome(None)
            }
            Err(error) => {
                self.save_state = SaveState::Failed(error.clone());
                self.notify(error.clone(), true);
                self.outcome(Some(error))
            }
        }
    }

    fn open_project(&mut self, id: &str) -> Result<CanvasOutcome, String> {
        self.ensure_loaded()?;
        if self.current.as_ref().map(|project| project.id.as_str()) == Some(id) {
            self.remember_now();
            return self.outcome(None);
        }
        if let Err(message) = self.flush_before_switch() {
            self.notify(message.clone(), true);
            return self.outcome(Some(message));
        }
        let record = match self.store()?.generation_project(id) {
            Ok(project) => GenerationProjectRecord {
                project,
                updated_at: crate::logic::store::contracts::now_iso(),
            },
            Err(error) => {
                let message = error.message;
                self.notify(message.clone(), true);
                return self.outcome(Some(message));
            }
        };
        self.enter(record, true);
        self.remember_now();
        self.outcome(None)
    }

    fn save(&mut self) -> Result<CanvasOutcome, String> {
        self.ensure_loaded()?;
        let Some(current) = self.current.clone() else {
            return self.outcome(Some("画布工程尚未加载".to_string()));
        };
        match self.save_project(&current) {
            Ok(record) => {
                self.current = Some(record.project.clone());
                self.saved = Some(record.project);
                self.save_state = SaveState::Saved;
                self.notify(MSG_SAVED, false);
                self.outcome(None)
            }
            Err(error) => {
                self.save_state = SaveState::Failed(error.clone());
                self.notify(error.clone(), true);
                self.outcome(Some(error))
            }
        }
    }

    fn apply(&mut self, mutation: CanvasMutation) -> Result<CanvasOutcome, String> {
        self.ensure_loaded()?;
        let Some(current) = self.current.clone() else {
            return self.outcome(Some("画布工程尚未加载".to_string()));
        };
        let jobs = self.store()?.generation_jobs().map_err(store_error)?;
        let outcome = match apply_mutation(&current, &mutation, &jobs) {
            Ok((next, message)) => match self.commit(next, message) {
                Ok(()) => self.outcome(None),
                Err(error) => self.outcome(Some(error)),
            },
            Err(error) => {
                self.notify(error.clone(), true);
                self.outcome(Some(error))
            }
        }?;
        if outcome.error.is_none() {
            // 选择跟随上游：添加/变体选中新节点、连线选中目标、删除清空。
            match &mutation {
                CanvasMutation::AddNode { .. } | CanvasMutation::DuplicateNode { .. } => {
                    if let Some(node) = self
                        .current
                        .as_ref()
                        .and_then(|project| project.nodes.last())
                        .map(|node| node.id().to_string())
                    {
                        self.selection = vec![node];
                        self.selected_edge = None;
                        self.remember_now();
                    }
                }
                CanvasMutation::Connect { target, .. } => {
                    self.selection = vec![target.clone()];
                    self.selected_edge = None;
                    self.remember_now();
                }
                CanvasMutation::DeleteNode { .. } => {
                    self.selection.clear();
                    self.selected_edge = None;
                    self.remember_now();
                }
                CanvasMutation::Disconnect { edge_id } => {
                    if self.selected_edge.as_deref() == Some(edge_id.as_str()) {
                        self.selected_edge = None;
                    }
                    self.remember_now();
                }
                _ => {}
            }
        }
        Ok(outcome)
    }

    fn submit(&mut self, node_id: &str) -> Result<CanvasOutcome, String> {
        self.ensure_loaded()?;
        let Some(current) = self.current.clone() else {
            return self.outcome(Some("画布工程尚未加载".to_string()));
        };
        if current.generator(node_id).is_none() {
            let message = MSG_PICK_GENERATOR.to_string();
            self.notify(message.clone(), true);
            return self.outcome(Some(message));
        }
        let jobs = self.store()?.generation_jobs().map_err(store_error)?;
        if is_busy(&jobs, &current.id, node_id) {
            let message = MSG_BUSY_INPUT.to_string();
            self.notify(message.clone(), true);
            return self.outcome(Some(message));
        }
        let next = self.clear_result_job(node_id).unwrap_or(current);
        // 先落盘本次编辑（上游 generate() 先 `save.flush()`）；保存失败不提交。
        let next = match self.save_project(&next) {
            Ok(record) => {
                self.current = Some(record.project.clone());
                self.saved = Some(record.project.clone());
                self.save_state = SaveState::Saved;
                record.project
            }
            Err(error) => {
                self.save_state = SaveState::Failed(error.clone());
                self.notify(error.clone(), true);
                return self.outcome(Some(error));
            }
        };
        let result = {
            let service = self
                .service
                .as_mut()
                .ok_or_else(|| "生成域尚未打开".to_string())?;
            let store = self
                .store
                .as_ref()
                .ok_or_else(|| "生成域尚未打开".to_string())?;
            service.submit(store, &next, node_id)
        };
        match result {
            Ok(_job) => {
                self.current = Some(next.clone());
                self.saved = Some(next);
                self.save_state = SaveState::Saved;
                self.notify(MSG_TASK_QUEUED, false);
                self.outcome(None)
            }
            Err(error) => {
                // 生成域在编译前就保存了工程：把这条事实同步回内存，避免 UI 显示为未保存。
                match self.save_project(&next) {
                    Ok(record) => {
                        self.current = Some(record.project.clone());
                        self.saved = Some(record.project);
                        self.save_state = SaveState::Saved;
                    }
                    Err(save_error) => {
                        self.save_state = SaveState::Failed(save_error.clone());
                    }
                }
                self.notify(error.message.clone(), true);
                self.outcome(Some(error.message))
            }
        }
    }

    fn cancel(&mut self, job_id: &str) -> Result<CanvasOutcome, String> {
        self.ensure_loaded()?;
        let result = {
            let service = self
                .service
                .as_mut()
                .ok_or_else(|| "生成域尚未打开".to_string())?;
            let store = self
                .store
                .as_ref()
                .ok_or_else(|| "生成域尚未打开".to_string())?;
            service.cancel(store, job_id)
        };
        match result {
            Ok(_) => self.outcome(None),
            Err(error) => {
                self.notify(error.message.clone(), true);
                self.outcome(Some(error.message))
            }
        }
    }

    fn remember_selection(&mut self, project_id: &str, node_ids: &[String], edge_id: Option<&str>) {
        let next = CanvasUiState {
            project_id: Some(project_id.to_string()),
            node_ids: node_ids.to_vec(),
            edge_id: edge_id.map(str::to_string),
        };
        if next == self.ui_state {
            return;
        }
        self.ui_state = next.clone();
        if self.current.as_ref().map(|project| project.id.as_str()) == Some(project_id) {
            self.selection = node_ids.to_vec();
            self.selected_edge = edge_id.map(str::to_string);
        }
        let _ = save_ui_state(&self.root, &next);
    }

    fn shutdown(&mut self) -> Result<(), String> {
        self.store = None;
        self.service = None;
        self.loaded = false;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// worker（命令队列 + 事件）
// ---------------------------------------------------------------------------

/// UI → worker 的命令。
#[derive(Debug, Clone, PartialEq)]
pub enum CanvasCommand {
    /// 重新读取画布数据（进入屏幕 / 操作后 / 轮询）。
    Refresh,
    /// 新建默认工程。
    NewProject,
    /// 打开指定工程。
    OpenProject {
        /// 工程 id。
        id: String,
    },
    /// 显式保存。
    Save,
    /// 执行一条编辑。
    Apply(CanvasMutation),
    /// 提交生成。
    Submit {
        /// 生成节点 id。
        node_id: String,
    },
    /// 取消生成。
    Cancel {
        /// 任务 id。
        job_id: String,
    },
    /// 记住上次选择（不产生事件）。
    RememberSelection {
        /// 工程 id。
        project_id: String,
        /// 选中节点。
        node_ids: Vec<String>,
        /// 选中连线。
        edge_id: Option<String>,
    },
    /// 退出收尾。
    Shutdown,
}

/// 操作类型（事件里回传，UI 用来标记状态行/在途状态）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasOp {
    /// 新建。
    New,
    /// 打开。
    Open,
    /// 保存。
    Save,
    /// 编辑。
    Apply,
    /// 提交。
    Submit,
    /// 取消。
    Cancel,
}

impl CanvasOp {
    /// 诊断日志用名称。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Open => "open",
            Self::Save => "save",
            Self::Apply => "apply",
            Self::Submit => "submit",
            Self::Cancel => "cancel",
        }
    }

    /// 该操作是否改变工程（在途时显示「保存中」）。
    pub const fn writes(self) -> bool {
        !matches!(self, Self::Cancel)
    }
}

/// worker → UI 的事件。
#[derive(Debug, Clone, PartialEq)]
pub enum CanvasEvent {
    /// 纯刷新：画布数据。
    Snapshot {
        /// 命令序号。
        seq: u64,
        /// 数据（错误为可直接展示的中文文案）。
        data: Result<CanvasData, String>,
    },
    /// 用户操作结果 + 操作后的画布数据。
    Op {
        /// 命令序号。
        seq: u64,
        /// 操作类型。
        op: CanvasOp,
        /// 操作结果。
        result: Result<(), String>,
        /// 操作后重新读取的数据（失败时也是回滚后的状态）。
        data: Result<CanvasData, String>,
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

#[derive(Debug, Clone, PartialEq)]
struct WorkerMessage {
    seq: u64,
    command: CanvasCommand,
}

type BackendFactory = Box<dyn FnOnce() -> Result<Box<dyn CanvasBackend>, String> + Send>;
type Wake = Box<dyn Fn() + Send + Sync>;

/// 单 worker 句柄：UI 线程只持有它。
pub struct CanvasWorker {
    sender: Option<Sender<WorkerMessage>>,
    events: Option<Receiver<CanvasEvent>>,
    handle: Option<JoinHandle<()>>,
    factory: Option<BackendFactory>,
    wake: Option<Wake>,
    next_seq: u64,
    shutdown_sent: bool,
}

impl CanvasWorker {
    /// 生产构造：首次 `enqueue` 时在 worker 线程打开生成域。
    ///
    /// `wake` 在 worker 产生事件时调用（主窗口传 `egui::Context::request_repaint` 的克隆）。
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::with_factory(
            Box::new(|| Ok(Box::new(GenerationCanvasBackend::new()) as Box<dyn CanvasBackend>)),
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
    pub fn enqueue(&mut self, command: CanvasCommand) -> Result<u64, String> {
        self.ensure_started()?;
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        let sent = {
            let sender = self
                .sender
                .as_ref()
                .ok_or_else(|| "创作画布 worker 未启动".to_string())?;
            sender.send(WorkerMessage { seq, command })
        };
        match sent {
            Ok(()) => Ok(seq),
            Err(_) => {
                self.sender = None;
                Err("创作画布 worker 已退出".to_string())
            }
        }
    }

    /// 非阻塞读取一条事件（UI 每帧调用）。
    pub fn try_recv(&mut self) -> Option<CanvasEvent> {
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
                    command: CanvasCommand::Shutdown,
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
            return Err("创作画布 worker 已关闭".to_string());
        }
        let Some(factory) = self.factory.take() else {
            return Err("创作画布 worker 已启动".to_string());
        };
        let Some(wake) = self.wake.take() else {
            return Err("创作画布 worker 已启动".to_string());
        };
        let (command_tx, command_rx) = mpsc::channel::<WorkerMessage>();
        let (event_tx, event_rx) = mpsc::channel::<CanvasEvent>();
        let handle = thread::Builder::new()
            .name("too-creation-canvas-worker".to_string())
            .spawn(move || worker_main(command_rx, event_tx, factory, wake))
            .map_err(|error| format!("创作画布 worker 启动失败：{error}"))?;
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

/// 待执行命令队列：刷新/选择只留最新一条，连续同节点拖动合并，Shutdown 清空队列。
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
            CanvasCommand::Shutdown => {
                self.pending.clear();
                self.shutdown = Some(message.seq);
                true
            }
            CanvasCommand::Refresh => {
                self.pending
                    .retain(|pending| !matches!(pending.command, CanvasCommand::Refresh));
                self.pending.push(message);
                true
            }
            CanvasCommand::RememberSelection { .. } => {
                self.pending.retain(|pending| {
                    !matches!(pending.command, CanvasCommand::RememberSelection { .. })
                });
                self.pending.push(message);
                true
            }
            CanvasCommand::Apply(CanvasMutation::MoveNode { id, .. }) => {
                // 同一节点的拖动连续入队时只保留最后一条（最终位置）。
                if let Some(last) = self.pending.last_mut() {
                    if matches!(&last.command, CanvasCommand::Apply(CanvasMutation::MoveNode {
                        id: pending_id, ..
                    }) if pending_id == id)
                    {
                        *last = message;
                        return true;
                    }
                }
                self.pending.push(message);
                true
            }
            _ => {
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
    event_tx: Sender<CanvasEvent>,
    factory: BackendFactory,
    wake: Wake,
) {
    let mut backend: Option<Box<dyn CanvasBackend>> = None;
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
            send_event(&event_tx, &wake, CanvasEvent::Shutdown { seq, error });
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
                    Err(error) => Some(format!("{MSG_DATA_UNAVAILABLE}{error}")),
                },
                None => Some(
                    open_failure
                        .clone()
                        .unwrap_or_else(|| MSG_DATA_UNAVAILABLE.to_string()),
                ),
            };
            if let Some(message) = failure {
                open_failure = Some(message.clone());
                send_event(&event_tx, &wake, CanvasEvent::Error { seq, message });
                continue;
            }
        }

        if let Some(backend) = backend.as_mut() {
            execute(backend.as_mut(), message, &event_tx, &wake);
        }
    }
}

fn execute(
    backend: &mut dyn CanvasBackend,
    message: WorkerMessage,
    event_tx: &Sender<CanvasEvent>,
    wake: &Wake,
) {
    let seq = message.seq;
    match message.command {
        CanvasCommand::Refresh => match backend.snapshot() {
            Ok(outcome) => send_event(
                event_tx,
                wake,
                CanvasEvent::Snapshot {
                    seq,
                    data: Ok(outcome.data),
                },
            ),
            Err(error) => send_event(
                event_tx,
                wake,
                CanvasEvent::Snapshot {
                    seq,
                    data: Err(error),
                },
            ),
        },
        CanvasCommand::RememberSelection {
            project_id,
            node_ids,
            edge_id,
        } => {
            backend.remember_selection(&project_id, &node_ids, edge_id.as_deref());
        }
        CanvasCommand::NewProject => {
            send_op(event_tx, wake, seq, CanvasOp::New, backend.new_project());
        }
        CanvasCommand::OpenProject { id } => {
            send_op(
                event_tx,
                wake,
                seq,
                CanvasOp::Open,
                backend.open_project(&id),
            );
        }
        CanvasCommand::Save => {
            send_op(event_tx, wake, seq, CanvasOp::Save, backend.save());
        }
        CanvasCommand::Apply(mutation) => {
            send_op(
                event_tx,
                wake,
                seq,
                CanvasOp::Apply,
                backend.apply(mutation),
            );
        }
        CanvasCommand::Submit { node_id } => {
            send_op(
                event_tx,
                wake,
                seq,
                CanvasOp::Submit,
                backend.submit(&node_id),
            );
        }
        CanvasCommand::Cancel { job_id } => {
            send_op(
                event_tx,
                wake,
                seq,
                CanvasOp::Cancel,
                backend.cancel(&job_id),
            );
        }
        CanvasCommand::Shutdown => {}
    }
}

fn send_op(
    event_tx: &Sender<CanvasEvent>,
    wake: &Wake,
    seq: u64,
    op: CanvasOp,
    outcome: Result<CanvasOutcome, String>,
) {
    let event = match outcome {
        Ok(CanvasOutcome { data, error }) => CanvasEvent::Op {
            seq,
            op,
            result: match &error {
                Some(message) => Err(message.clone()),
                None => Ok(()),
            },
            data: Ok(data),
        },
        Err(error) => CanvasEvent::Op {
            seq,
            op,
            result: Err(error.clone()),
            data: Err(error),
        },
    };
    send_event(event_tx, wake, event);
}

fn send_event(event_tx: &Sender<CanvasEvent>, wake: &Wake, event: CanvasEvent) {
    if event_tx.send(event).is_ok() {
        (wake)();
    }
}

// ---------------------------------------------------------------------------
// 测试（默认不 spawn ComfyUI、不碰真实数据目录以外的路径）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::generation::project::{AspectRatio, Resolution, MAX_INPUT_PROMPT};
    use crate::logic::store::StoreOptions;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "creation-canvas-{tag}-{}-{}",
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

    fn generator_id(project: &GenerationProject) -> String {
        project
            .nodes
            .iter()
            .find(|node| node.kind() == GenerationNodeKind::H3Generate)
            .unwrap()
            .id()
            .to_string()
    }

    fn prompt_id(project: &GenerationProject) -> String {
        project
            .nodes
            .iter()
            .find(|node| node.kind() == GenerationNodeKind::Prompt)
            .unwrap()
            .id()
            .to_string()
    }

    fn output_id(project: &GenerationProject) -> String {
        project
            .nodes
            .iter()
            .find(|node| node.kind() == GenerationNodeKind::Output)
            .unwrap()
            .id()
            .to_string()
    }

    fn queued_job(project: &GenerationProject) -> GenerationJob {
        queued_job_for(project, &generator_id(project))
    }

    fn queued_job_for(project: &GenerationProject, node_id: &str) -> GenerationJob {
        GenerationJob::queued(
            project.id.clone(),
            node_id,
            crate::logic::generation::H3GenerationRequest {
                project_id: project.id.clone(),
                node_id: node_id.to_string(),
                prompt: "一只猫".to_string(),
                variant: H3Variant::Fl2va,
                duration_seconds: 6,
                aspect_ratio: AspectRatio::Ratio16x9,
                resolution: Some(Resolution::P768),
                seed: 7,
                references: Vec::new(),
            },
            crate::logic::generation::job::GenerationPackageRef {
                id: "minimax-h3".to_string(),
                version: "1.0.0".to_string(),
            },
            "等待本地生成引擎",
        )
    }

    // -- 纯命令语义 ------------------------------------------------------

    #[test]
    fn move_node_clamps_to_canvas_limit() {
        let project = create_generation_project("新的创作");
        let id = prompt_id(&project);
        let (next, _) = apply_mutation(
            &project,
            &CanvasMutation::MoveNode {
                id: id.clone(),
                x: 99_999.0,
                y: -99_999.0,
            },
            &[],
        )
        .unwrap();
        let node = next.node(&id).unwrap();
        assert_eq!(node.position().x, 50_000.0);
        assert_eq!(node.position().y, -50_000.0);
        // 原工程不变（纯函数）。
        assert_eq!(
            project.node(&id).unwrap().position(),
            CanvasPosition::new(60.0, 110.0)
        );
    }

    #[test]
    fn add_node_connects_from_existing_source() {
        let project = create_generation_project("新的创作");
        let source = prompt_id(&project);
        let (next, message) = apply_mutation(
            &project,
            &CanvasMutation::AddNode {
                kind: GenerationNodeKind::H3Generate,
                x: 10.0,
                y: 20.0,
                source: Some(source.clone()),
            },
            &[],
        )
        .unwrap();
        assert_eq!(message.as_deref(), Some(MSG_ADD_DOWNSTREAM));
        assert_eq!(next.nodes.len(), project.nodes.len() + 1);
        assert_eq!(next.edges.len(), project.edges.len() + 1);
        let added = next.nodes.last().unwrap();
        assert_eq!(added.kind(), GenerationNodeKind::H3Generate);
        assert!(next
            .edges
            .iter()
            .any(|edge| edge.source == source && edge.target == added.id()));
    }

    #[test]
    fn add_reference_connects_image_to_generator() {
        let project = create_generation_project("新的创作");
        let generator = generator_id(&project);
        let (next, message) = apply_mutation(
            &project,
            &CanvasMutation::AddReference {
                target: generator.clone(),
                x: 60.0,
                y: 60.0,
            },
            &[],
        )
        .unwrap();
        assert_eq!(message.as_deref(), Some(MSG_REFERENCE_ADDED));
        assert_eq!(next.nodes.len(), project.nodes.len() + 1);
        let image = next.nodes.last().unwrap();
        assert_eq!(image.kind(), GenerationNodeKind::ImageReference);
        let edge = next
            .edges
            .iter()
            .find(|edge| edge.source == image.id() && edge.target == generator)
            .expect("参考节点必须连接到生成节点");
        // 首尾帧能力下第一条图片输入占用首帧。
        assert_eq!(edge.role, Some(EdgeRole::FirstFrame));
        // 第二条图片输入进入尾帧。
        let (next, _) = apply_mutation(
            &next,
            &CanvasMutation::AddReference {
                target: generator.clone(),
                x: 20.0,
                y: 60.0,
            },
            &[],
        )
        .unwrap();
        let second = next.nodes.last().unwrap();
        let edge = next
            .edges
            .iter()
            .find(|edge| edge.source == second.id())
            .unwrap();
        assert_eq!(edge.role, Some(EdgeRole::LastFrame));
    }

    #[test]
    fn add_node_hits_node_limit_message() {
        let mut project = create_generation_project("新的创作");
        while project.nodes.len() < MAX_NODES {
            project.nodes.push(new_generation_node(
                GenerationNodeKind::Prompt,
                CanvasPosition::new(0.0, 0.0),
            ));
        }
        project.edges.clear();
        let error = apply_mutation(
            &project,
            &CanvasMutation::AddNode {
                kind: GenerationNodeKind::Prompt,
                x: 0.0,
                y: 0.0,
                source: None,
            },
            &[],
        )
        .unwrap_err();
        assert_eq!(error, MSG_NODE_OR_EDGE_LIMIT);
    }

    #[test]
    fn delete_node_removes_connected_edges() {
        let project = create_generation_project("新的创作");
        let output = output_id(&project);
        let (next, _) = apply_mutation(
            &project,
            &CanvasMutation::DeleteNode { id: output.clone() },
            &[],
        )
        .unwrap();
        assert!(next.node(&output).is_none());
        assert!(next.edges.iter().all(|edge| edge.target != output));
        assert_eq!(next.edges.len(), project.edges.len() - 1);
    }

    #[test]
    fn delete_node_with_active_job_is_rejected_like_upstream() {
        let project = create_generation_project("新的创作");
        let generator = generator_id(&project);
        let jobs = vec![queued_job(&project)];
        let error = apply_mutation(
            &project,
            &CanvasMutation::DeleteNode {
                id: generator.clone(),
            },
            &jobs,
        )
        .unwrap_err();
        assert_eq!(error, MSG_NODE_REFERENCED);
        // 删除正在被生成任务引用的上游节点也拒绝。
        let prompt = prompt_id(&project);
        let error = apply_mutation(&project, &CanvasMutation::DeleteNode { id: prompt }, &jobs)
            .unwrap_err();
        assert_eq!(error, MSG_NODE_REFERENCED);
    }

    #[test]
    fn prompt_text_and_limits_follow_upstream() {
        let project = create_generation_project("新的创作");
        let prompt = prompt_id(&project);
        let (next, _) = apply_mutation(
            &project,
            &CanvasMutation::SetText {
                id: prompt.clone(),
                text: "一只猫".to_string(),
            },
            &[],
        )
        .unwrap();
        assert_eq!(next.node(&prompt).unwrap().text(), Some("一只猫"));
        let too_long = "猫".repeat(MAX_NODE_TEXT + 1);
        let error = apply_mutation(
            &project,
            &CanvasMutation::SetText {
                id: prompt,
                text: too_long,
            },
            &[],
        )
        .unwrap_err();
        assert_eq!(error, MSG_TEXT_TOO_LONG);
        // 对生成节点用 SetText 会被拒绝。
        let generator = generator_id(&project);
        assert_eq!(
            apply_mutation(
                &project,
                &CanvasMutation::SetText {
                    id: generator,
                    text: "x".to_string(),
                },
                &[],
            )
            .unwrap_err(),
            MSG_PICK_PROMPT
        );
    }

    #[test]
    fn generator_params_are_clamped_and_written_back() {
        let project = create_generation_project("新的创作");
        let generator = generator_id(&project);
        let (next, _) = apply_mutation(
            &project,
            &CanvasMutation::SetDuration {
                id: generator.clone(),
                seconds: 99,
            },
            &[],
        )
        .unwrap();
        let params = next.node(&generator).unwrap().h3_params().unwrap();
        assert_eq!(params.duration_seconds, MAX_DURATION_SECONDS);
        let (next, _) = apply_mutation(
            &next,
            &CanvasMutation::SetDuration {
                id: generator.clone(),
                seconds: -3,
            },
            &[],
        )
        .unwrap();
        assert_eq!(
            next.node(&generator)
                .unwrap()
                .h3_params()
                .unwrap()
                .duration_seconds,
            MIN_DURATION_SECONDS
        );
        let (next, _) = apply_mutation(
            &next,
            &CanvasMutation::SetAspect {
                id: generator.clone(),
                aspect: AspectRatio::Ratio9x16,
            },
            &[],
        )
        .unwrap();
        assert_eq!(
            next.node(&generator)
                .unwrap()
                .h3_params()
                .unwrap()
                .aspect_ratio,
            AspectRatio::Ratio9x16
        );
        let (next, _) = apply_mutation(
            &next,
            &CanvasMutation::SetResolution {
                id: generator.clone(),
                resolution: Some(Resolution::P1024),
            },
            &[],
        )
        .unwrap();
        assert_eq!(
            next.node(&generator)
                .unwrap()
                .h3_params()
                .unwrap()
                .resolution,
            Some(Resolution::P1024)
        );
        let (next, _) = apply_mutation(
            &next,
            &CanvasMutation::SetSeed {
                id: generator.clone(),
                seed: i64::MAX,
            },
            &[],
        )
        .unwrap();
        assert_eq!(
            next.node(&generator).unwrap().h3_params().unwrap().seed,
            MAX_SEED
        );
        let (next, _) = apply_mutation(
            &next,
            &CanvasMutation::SetPrompt {
                id: generator.clone(),
                prompt: "在窗边".to_string(),
            },
            &[],
        )
        .unwrap();
        assert_eq!(
            next.node(&generator).unwrap().h3_params().unwrap().prompt,
            Some("在窗边")
        );
    }

    #[test]
    fn busy_generator_rejects_parameter_and_prompt_edits() {
        let project = create_generation_project("新的创作");
        let generator = generator_id(&project);
        let jobs = vec![queued_job(&project)];
        for mutation in [
            CanvasMutation::SetPrompt {
                id: generator.clone(),
                prompt: "x".to_string(),
            },
            CanvasMutation::SetDuration {
                id: generator.clone(),
                seconds: 6,
            },
            CanvasMutation::SetAspect {
                id: generator.clone(),
                aspect: AspectRatio::Ratio1x1,
            },
            CanvasMutation::SetResolution {
                id: generator.clone(),
                resolution: None,
            },
            CanvasMutation::SetSeed {
                id: generator.clone(),
                seed: 1,
            },
            CanvasMutation::ChangeCapability {
                id: generator.clone(),
                variant: H3Variant::Ref2va,
            },
        ] {
            assert_eq!(
                apply_mutation(&project, &mutation, &jobs).unwrap_err(),
                MSG_BUSY_INPUT,
                "{mutation:?}"
            );
        }
        // 未处于任务中时可以切换能力（首尾帧 → 全参考）。
        let (next, message) = apply_mutation(
            &project,
            &CanvasMutation::ChangeCapability {
                id: generator.clone(),
                variant: H3Variant::Ref2va,
            },
            &[],
        )
        .unwrap();
        assert_eq!(message.as_deref(), Some(MSG_CAPABILITY_CHANGED));
        assert_eq!(
            next.node(&generator).unwrap().h3_params().unwrap().variant,
            H3Variant::Ref2va
        );
    }

    #[test]
    fn connect_uses_domain_validation_and_roles() {
        let project = create_generation_project("新的创作");
        let prompt = prompt_id(&project);
        let generator = generator_id(&project);
        // 已连接的节点再连一次 → 生成域文案。
        let error = apply_mutation(
            &project,
            &CanvasMutation::Connect {
                source: prompt.clone(),
                target: generator.clone(),
            },
            &[],
        )
        .unwrap_err();
        assert_eq!(error, "这两个节点已经连接");
        // 结果节点只能连视频生成。
        let output = output_id(&project);
        assert_eq!(
            apply_mutation(
                &project,
                &CanvasMutation::Connect {
                    source: prompt.clone(),
                    target: output,
                },
                &[],
            )
            .unwrap_err(),
            "结果节点只能连接视频生成"
        );
        // 自连拒绝。
        assert_eq!(
            apply_mutation(
                &project,
                &CanvasMutation::Connect {
                    source: generator.clone(),
                    target: generator.clone(),
                },
                &[],
            )
            .unwrap_err(),
            "请选择另一个节点"
        );
        // 新增图片节点 → 首尾帧能力下自动分配首帧。
        let (with_image, _) = apply_mutation(
            &project,
            &CanvasMutation::AddNode {
                kind: GenerationNodeKind::ImageReference,
                x: 0.0,
                y: 0.0,
                source: None,
            },
            &[],
        )
        .unwrap();
        let image = with_image.nodes.last().unwrap().id().to_string();
        let (next, message) = apply_mutation(
            &with_image,
            &CanvasMutation::Connect {
                source: image.clone(),
                target: generator.clone(),
            },
            &[],
        )
        .unwrap();
        assert_eq!(message.as_deref(), Some(MSG_CONNECTED));
        let edge = next
            .edges
            .iter()
            .find(|edge| edge.source == image && edge.target == generator)
            .unwrap();
        assert_eq!(edge.role, Some(EdgeRole::FirstFrame));
        // 断开。
        let (next, message) = apply_mutation(
            &next,
            &CanvasMutation::Disconnect {
                edge_id: edge.id.clone(),
            },
            &[],
        )
        .unwrap();
        assert_eq!(message.as_deref(), Some(MSG_DISCONNECTED));
        let removed = edge.id.clone();
        assert!(next.edges.iter().all(|edge| edge.id != removed));
    }

    #[test]
    fn disconnect_busy_target_is_locked() {
        let project = create_generation_project("新的创作");
        let edge = project
            .edges
            .iter()
            .find(|edge| edge.target == generator_id(&project))
            .unwrap()
            .clone();
        let jobs = vec![queued_job(&project)];
        assert_eq!(
            apply_mutation(
                &project,
                &CanvasMutation::Disconnect { edge_id: edge.id },
                &jobs,
            )
            .unwrap_err(),
            MSG_BUSY_REFERENCE
        );
    }

    #[test]
    fn edge_role_swap_moves_other_edge_to_previous_role() {
        let project = create_generation_project("新的创作");
        let generator = generator_id(&project);
        // 造两条图片输入边：首帧 + 尾帧。
        let mut project = project;
        for _ in 0..2 {
            let node = new_generation_node(
                GenerationNodeKind::ImageReference,
                CanvasPosition::new(100.0, 100.0),
            );
            let id = node.id().to_string();
            project.nodes.push(node);
            let mut edge = GenerationEdge::new(id, generator.clone());
            edge.role = Some(EdgeRole::Reference);
            project.edges.push(edge);
        }
        let edges: Vec<GenerationEdge> = project
            .edges
            .iter()
            .filter(|edge| edge.target == generator)
            .filter(|edge| {
                project
                    .node(&edge.source)
                    .map(|node| node.kind() == GenerationNodeKind::ImageReference)
                    .unwrap_or(false)
            })
            .cloned()
            .collect();
        let first = edges[0].id.clone();
        let second = edges[1].id.clone();
        let (next, _) = apply_mutation(
            &project,
            &CanvasMutation::SetEdgeRole {
                edge_id: first.clone(),
                role: EdgeRole::FirstFrame,
            },
            &[],
        )
        .unwrap();
        let (next, _) = apply_mutation(
            &next,
            &CanvasMutation::SetEdgeRole {
                edge_id: second.clone(),
                role: EdgeRole::FirstFrame,
            },
            &[],
        )
        .unwrap();
        let role_of = |id: &str| {
            next.edges
                .iter()
                .find(|edge| edge.id == id)
                .and_then(|edge| edge.role)
        };
        assert_eq!(role_of(&second), Some(EdgeRole::FirstFrame));
        assert_eq!(role_of(&first), Some(EdgeRole::Reference));
    }

    #[test]
    fn duplicate_branch_keeps_inputs() {
        let project = create_generation_project("新的创作");
        let generator = generator_id(&project);
        let (next, message) = apply_mutation(
            &project,
            &CanvasMutation::DuplicateNode {
                id: generator.clone(),
            },
            &[],
        )
        .unwrap();
        assert_eq!(message.as_deref(), Some(MSG_VARIANT_CREATED));
        assert_eq!(next.nodes.len(), project.nodes.len() + 1);
        let copy = next.nodes.last().unwrap();
        assert_eq!(copy.kind(), GenerationNodeKind::H3Generate);
        assert!(copy.name().unwrap_or_default().contains("变体"));
        // 输入边被复制到新节点。
        assert!(next
            .edges
            .iter()
            .any(|edge| edge.target == copy.id() && edge.source == prompt_id(&project)));
    }

    #[test]
    fn rename_trims_and_rejects_overlong_names() {
        let project = create_generation_project("新的创作");
        let (next, _) = apply_mutation(
            &project,
            &CanvasMutation::RenameProject {
                name: "  猫咪短片  ".to_string(),
            },
            &[],
        )
        .unwrap();
        assert_eq!(next.name, "猫咪短片");
        assert_eq!(
            apply_mutation(
                &project,
                &CanvasMutation::RenameProject {
                    name: "长".repeat(MAX_NAME + 1),
                },
                &[],
            )
            .unwrap_err(),
            MSG_NAME_TOO_LONG
        );
    }

    // -- 视图模型 --------------------------------------------------------

    #[test]
    fn project_view_titles_params_and_refs_match_upstream() {
        let project = create_generation_project("新的创作");
        let generator = generator_id(&project);
        let view = project_view(
            &project,
            &[],
            &H3RuntimeStatus::missing(),
            &crate::logic::generation::graph::NoAssets,
            &[generator.clone()],
        );
        assert_eq!(view.name, "新的创作");
        assert_eq!(view.nodes.len(), 3);
        let prompt = view
            .nodes
            .iter()
            .find(|node| node.kind == GenerationNodeKind::Prompt)
            .unwrap();
        assert_eq!(prompt.title, "文字输入");
        assert_eq!(prompt.text.as_deref(), Some(""));
        let generator_view = view.node(&generator).unwrap();
        assert_eq!(generator_view.title, "视频 01");
        assert!(generator_view.selected);
        assert_eq!(generator_view.reference_count(), 1);
        assert_eq!(generator_view.refs[0].label, "动作描述");
        let h3 = generator_view.h3.as_ref().unwrap();
        assert_eq!(h3.variant, H3Variant::Fl2va);
        assert_eq!(h3.duration_seconds, 6);
        assert_eq!(h3.aspect_ratio, AspectRatio::Ratio16x9);
        assert_eq!(h3.resolution, Some(Resolution::P768));
        assert_eq!(h3.submit_label, T_PREPARE_MODEL);
        assert_eq!(h3.capability_label, "首尾帧");
        // 默认工程缺描述 → 合成器提示与静态屏逐字一致。
        assert_eq!(generator_view.input_hint.as_deref(), Some(MSG_EMPTY_PROMPT));
        let output = view
            .nodes
            .iter()
            .find(|node| node.kind == GenerationNodeKind::Output)
            .unwrap();
        assert_eq!(output.title, "生成结果");
    }

    #[test]
    fn runtime_evaluation_matches_upstream() {
        let missing = H3RuntimeStatus::missing();
        let (ready, variant_ready, capability, submit) =
            evaluate_runtime(&missing, H3Variant::Fl2va);
        assert!(!ready && !variant_ready);
        assert_eq!(capability, "首尾帧");
        assert_eq!(submit, T_PREPARE_MODEL);

        let mut setup = H3RuntimeStatus::missing();
        setup.status = H3RuntimeState::Ready;
        setup.setup = Some(crate::logic::generation::H3SetupStatus {
            state: H3SetupState::Partial,
            stage: "安装中".to_string(),
            progress: 0.5,
            completed_bytes: 1,
            total_bytes: 2,
            engine_ready: true,
            engine_name: "ComfyUI".to_string(),
            license_accepted: true,
            license_name: "MiniMax H3".to_string(),
            active_profile_id: None,
            profiles: vec![ModelProfileStatus {
                id: "fl2va".to_string(),
                name: "首尾帧".to_string(),
                variant: H3Variant::Fl2va,
                ready: false,
                installed_bytes: 0,
                total_bytes: 1,
            }],
            error: None,
        });
        let (ready, variant_ready, capability, submit) = evaluate_runtime(&setup, H3Variant::Fl2va);
        assert!(!ready && !variant_ready);
        assert_eq!(capability, "首尾帧 · 待安装");
        assert_eq!(submit, T_PREPARE_MODEL);
        // 只装好另一个能力：本能力仍显示待安装。
        let (_, variant_ready, capability, _) = evaluate_runtime(&setup, H3Variant::Ref2va);
        assert!(!variant_ready);
        assert_eq!(capability, "全参考 · 待安装");
        // 全就绪。
        if let Some(status) = setup.setup.as_mut() {
            status.state = H3SetupState::Ready;
            status.profiles[0].ready = true;
        }
        let (ready, variant_ready, capability, submit) = evaluate_runtime(&setup, H3Variant::Fl2va);
        assert!(ready && variant_ready);
        assert_eq!(capability, "首尾帧");
        assert_eq!(submit, T_GENERATE);
        // 安装中 → 查看安装。
        if let Some(status) = setup.setup.as_mut() {
            status.state = H3SetupState::Installing;
            status.profiles[0].ready = false;
        }
        assert_eq!(evaluate_runtime(&setup, H3Variant::Fl2va).3, T_VIEW_INSTALL);
        // 运行时错误（且已不在安装中）→ 检查环境。
        let mut error = setup.clone();
        error.status = H3RuntimeState::Error;
        if let Some(status) = error.setup.as_mut() {
            status.state = H3SetupState::Failed;
        }
        assert_eq!(evaluate_runtime(&error, H3Variant::Fl2va).3, T_CHECK_ENV);
    }

    #[test]
    fn project_view_maps_jobs_and_input_change_hint() {
        let project = create_generation_project("新的创作");
        let generator = generator_id(&project);
        let job = queued_job(&project);
        let view = project_view(
            &project,
            &[job.clone()],
            &H3RuntimeStatus::missing(),
            &crate::logic::generation::graph::NoAssets,
            &[generator.clone()],
        );
        let node = view.node(&generator).unwrap();
        assert!(node.busy());
        assert_eq!(node.job.as_ref().unwrap().id, job.id);
        assert_eq!(node.job.as_ref().unwrap().stage, "等待本地生成引擎");
        let output = view
            .nodes
            .iter()
            .find(|node| node.kind == GenerationNodeKind::Output)
            .unwrap();
        // 输出节点跟随上游生成节点的任务。
        assert_eq!(
            output.job.as_ref().map(|job| job.id.as_str()),
            Some(job.id.as_str())
        );
    }

    #[test]
    fn selection_helpers_follow_upstream_defaults() {
        let project = create_generation_project("新的创作");
        let generator = generator_id(&project);
        assert_eq!(default_selection(&project), vec![generator.clone()]);
        assert_eq!(
            sanitize_selection(&project, &["missing".to_string()]),
            vec![generator.clone()]
        );
        assert_eq!(
            sanitize_selection(&project, &[generator.clone()]),
            vec![generator.clone()]
        );
    }

    // -- last selection 文件 -------------------------------------------------

    #[test]
    fn ui_state_roundtrips_and_ignores_broken_files() {
        let root = temp_dir("ui-state");
        assert_eq!(load_ui_state(&root), CanvasUiState::default());
        let state = CanvasUiState {
            project_id: Some("p".to_string()),
            node_ids: vec!["n1".to_string(), "n2".to_string()],
            edge_id: Some("e".to_string()),
        };
        assert!(save_ui_state(&root, &state));
        assert_eq!(load_ui_state(&root), state);
        std::fs::write(ui_state_path(&root), b"not json").unwrap();
        assert_eq!(load_ui_state(&root), CanvasUiState::default());
    }

    // -- 生产后端（临时 Store；不 spawn 引擎） ----------------------------

    #[test]
    fn backend_auto_creates_default_project_like_upstream() {
        let root = temp_dir("auto-create");
        let mut backend = GenerationCanvasBackend::for_data_dir(&root);
        let data = backend.snapshot().expect("加载画布").data;
        assert_eq!(data.projects.len(), 1);
        assert_eq!(data.projects[0].name, T_DEFAULT_PROJECT);
        assert_eq!(data.current.name, T_DEFAULT_PROJECT);
        assert_eq!(data.current.nodes.len(), 3);
        assert_eq!(data.current.edges.len(), 2);
        assert_eq!(data.save, SaveState::Saved);
        assert_eq!(data.selection, default_selection_of_view(&data.current));
        // 真的落盘了（重启后读到同一工程）。
        let store = open_store(&root);
        assert_eq!(store.generation_projects().unwrap().len(), 1);
        drop(store);
        let mut restarted = GenerationCanvasBackend::for_data_dir(&root);
        let again = restarted.snapshot().expect("重启加载").data;
        assert_eq!(again.current.id, data.current.id);
        assert_eq!(again.projects.len(), 1);
        assert_eq!(again.current.name, T_DEFAULT_PROJECT);
    }

    fn default_selection_of_view(view: &ProjectView) -> Vec<String> {
        view.nodes
            .iter()
            .find(|node| node.kind == GenerationNodeKind::H3Generate)
            .map(|node| vec![node.id.clone()])
            .unwrap_or_default()
    }

    #[test]
    fn backend_mutations_are_persisted_and_reload_cleanly() {
        let root = temp_dir("persist");
        let mut backend = GenerationCanvasBackend::for_data_dir(&root);
        let data = backend.snapshot().unwrap().data;
        let generator = data
            .current
            .nodes
            .iter()
            .find(|node| node.kind == GenerationNodeKind::H3Generate)
            .unwrap()
            .id
            .clone();
        let outcome = backend
            .apply(CanvasMutation::SetDuration {
                id: generator.clone(),
                seconds: 9,
            })
            .unwrap();
        assert!(outcome.error.is_none());
        assert_eq!(outcome.data.save, SaveState::Saved);
        assert_eq!(
            outcome
                .data
                .current
                .node(&generator)
                .unwrap()
                .h3
                .as_ref()
                .unwrap()
                .duration_seconds,
            9
        );
        let mut restarted = GenerationCanvasBackend::for_data_dir(&root);
        let again = restarted.snapshot().unwrap().data;
        assert_eq!(
            again
                .current
                .node(&generator)
                .unwrap()
                .h3
                .as_ref()
                .unwrap()
                .duration_seconds,
            9
        );
    }

    #[test]
    fn backend_rolls_back_when_save_fails() {
        let root = temp_dir("rollback");
        let mut backend = GenerationCanvasBackend::for_data_dir(&root);
        let data = backend.snapshot().unwrap().data;
        let generator = data
            .current
            .nodes
            .iter()
            .find(|node| node.kind == GenerationNodeKind::H3Generate)
            .unwrap()
            .id
            .clone();
        backend.fail_next_save("测试注入的保存失败");
        let outcome = backend
            .apply(CanvasMutation::SetDuration {
                id: generator.clone(),
                seconds: 12,
            })
            .unwrap();
        assert_eq!(outcome.error.as_deref(), Some("测试注入的保存失败"));
        assert!(matches!(outcome.data.save, SaveState::Failed(_)));
        // 内存工程与磁盘工程都保持原值（没有半写）。
        assert_eq!(
            outcome
                .data
                .current
                .node(&generator)
                .unwrap()
                .h3
                .as_ref()
                .unwrap()
                .duration_seconds,
            6
        );
        drop(backend);
        let store = open_store(&root);
        let projects = store.generation_projects().unwrap();
        let params = projects[0]
            .project
            .node(&generator)
            .unwrap()
            .h3_params()
            .unwrap();
        assert_eq!(params.duration_seconds, 6);
    }

    #[test]
    fn backend_rejects_invalid_edit_and_keeps_project() {
        let root = temp_dir("invalid");
        let mut backend = GenerationCanvasBackend::for_data_dir(&root);
        let data = backend.snapshot().unwrap().data;
        let prompt = data
            .current
            .nodes
            .iter()
            .find(|node| node.kind == GenerationNodeKind::Prompt)
            .unwrap()
            .id
            .clone();
        let before = backend.current.clone().unwrap();
        let outcome = backend
            .apply(CanvasMutation::Connect {
                source: prompt.clone(),
                target: prompt.clone(),
            })
            .unwrap();
        assert_eq!(outcome.error.as_deref(), Some("请选择另一个节点"));
        assert!(outcome.data.notice.as_ref().unwrap().error);
        assert_eq!(backend.current.as_ref().unwrap(), &before);
    }

    #[test]
    fn backend_submit_reports_domain_error_and_keeps_project_saved() {
        let root = temp_dir("submit");
        let mut backend = GenerationCanvasBackend::for_data_dir(&root);
        let data = backend.snapshot().unwrap().data;
        let generator = data
            .current
            .nodes
            .iter()
            .find(|node| node.kind == GenerationNodeKind::H3Generate)
            .unwrap()
            .id
            .clone();
        // 空描述 → 生成域编译错误（与合成器提示同一条）。
        let outcome = backend.submit(&generator).unwrap();
        assert_eq!(outcome.error.as_deref(), Some(MSG_EMPTY_PROMPT));
        assert_eq!(outcome.data.save, SaveState::Saved);
        // 填写描述后 → 运行环境/许可检查（本机未安装 H3）。
        backend
            .apply(CanvasMutation::SetPrompt {
                id: generator.clone(),
                prompt: "一只猫".to_string(),
            })
            .unwrap();
        let outcome = backend.submit(&generator).unwrap();
        let error = outcome.error.expect("未安装 H3 时应报错");
        assert!(
            error.contains("许可") || error.contains("模型") || error.contains("生成包"),
            "提交错误应对齐生成域文案：{error}"
        );
        // 提交失败不会产生任务。
        let store = open_store(&root);
        assert!(store.generation_jobs().unwrap().is_empty());
    }

    #[test]
    fn backend_new_and_open_project_switch_with_persisted_selection() {
        let root = temp_dir("switch");
        let mut backend = GenerationCanvasBackend::for_data_dir(&root);
        let first = backend.snapshot().unwrap().data;
        let second = backend.new_project().unwrap().data;
        assert_ne!(first.current.id, second.current.id);
        assert_eq!(second.projects.len(), 2);
        // 记住第二个工程的节点选择 → 重启后恢复。
        let generator = second
            .current
            .nodes
            .iter()
            .find(|node| node.kind == GenerationNodeKind::H3Generate)
            .unwrap()
            .id
            .clone();
        backend.remember_selection(&second.current.id, std::slice::from_ref(&generator), None);
        backend.open_project(&first.current.id).unwrap();
        assert_eq!(
            backend.snapshot().unwrap().data.current.id,
            first.current.id
        );
        backend.open_project(&second.current.id).unwrap();
        drop(backend);
        let mut restarted = GenerationCanvasBackend::for_data_dir(&root);
        let data = restarted.snapshot().unwrap().data;
        assert_eq!(data.current.id, second.current.id);
        assert_eq!(data.selection, vec![generator]);
    }

    #[test]
    fn backend_new_project_keeps_previous_when_save_fails() {
        let root = temp_dir("switch-fail");
        let mut backend = GenerationCanvasBackend::for_data_dir(&root);
        let first = backend.snapshot().unwrap().data.current.id;
        // 制造未保存状态：一条成功编辑后手动把内存工程改脏，再注入保存失败。
        backend.fail_next_save("保存失败");
        backend.current.as_mut().unwrap().name = "改脏的名字".to_string();
        let outcome = backend.new_project().unwrap();
        assert_eq!(outcome.error.as_deref(), Some(MSG_SAVE_FIRST));
        assert_eq!(backend.snapshot().unwrap().data.current.id, first);
    }

    // -- worker 事件 / 队列 -------------------------------------------------

    struct FakeBackend {
        data: CanvasData,
        calls: Arc<Mutex<Vec<String>>>,
        fail_next: bool,
    }

    impl FakeBackend {
        fn new(project: ProjectView) -> (Self, Arc<Mutex<Vec<String>>>) {
            let calls = Arc::new(Mutex::new(Vec::new()));
            (
                Self {
                    data: CanvasData {
                        projects: vec![ProjectSummary {
                            id: project.id.clone(),
                            name: project.name.clone(),
                            updated_at: "2026-11-29T00:00:00.000Z".to_string(),
                        }],
                        current: project,
                        selection: Vec::new(),
                        selected_edge: None,
                        save: SaveState::Saved,
                        notice: None,
                        dirty: false,
                    },
                    calls: calls.clone(),
                    fail_next: false,
                },
                calls,
            )
        }

        fn outcome(&self) -> CanvasOutcome {
            CanvasOutcome::ok(self.data.clone())
        }
    }

    impl CanvasBackend for FakeBackend {
        fn snapshot(&mut self) -> Result<CanvasOutcome, String> {
            self.calls.lock().unwrap().push("snapshot".to_string());
            Ok(self.outcome())
        }
        fn new_project(&mut self) -> Result<CanvasOutcome, String> {
            self.calls.lock().unwrap().push("new".to_string());
            Ok(self.outcome())
        }
        fn open_project(&mut self, id: &str) -> Result<CanvasOutcome, String> {
            self.calls.lock().unwrap().push(format!("open:{id}"));
            Ok(self.outcome())
        }
        fn save(&mut self) -> Result<CanvasOutcome, String> {
            self.calls.lock().unwrap().push("save".to_string());
            Ok(self.outcome())
        }
        fn apply(&mut self, mutation: CanvasMutation) -> Result<CanvasOutcome, String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("apply:{}", mutation.as_str()));
            if self.fail_next {
                self.fail_next = false;
                return Ok(CanvasOutcome::failed(self.data.clone(), "注入失败"));
            }
            Ok(self.outcome())
        }
        fn submit(&mut self, node_id: &str) -> Result<CanvasOutcome, String> {
            self.calls.lock().unwrap().push(format!("submit:{node_id}"));
            Ok(self.outcome())
        }
        fn cancel(&mut self, job_id: &str) -> Result<CanvasOutcome, String> {
            self.calls.lock().unwrap().push(format!("cancel:{job_id}"));
            Ok(self.outcome())
        }
        fn remember_selection(
            &mut self,
            project_id: &str,
            node_ids: &[String],
            edge_id: Option<&str>,
        ) {
            self.calls.lock().unwrap().push(format!(
                "remember:{project_id}:{}:{edge_id:?}",
                node_ids.join(",")
            ));
        }
        fn shutdown(&mut self) -> Result<(), String> {
            self.calls.lock().unwrap().push("shutdown".to_string());
            Ok(())
        }
    }

    fn fake_project() -> ProjectView {
        let project = create_generation_project("新的创作");
        let generator = generator_id(&project);
        project_view(
            &project,
            &[],
            &H3RuntimeStatus::missing(),
            &crate::logic::generation::graph::NoAssets,
            &[generator],
        )
    }

    fn fake_worker() -> (CanvasWorker, Arc<Mutex<Vec<String>>>) {
        let (backend, calls) = FakeBackend::new(fake_project());
        let backend = Arc::new(Mutex::new(backend));
        let backend_for_factory = backend.clone();
        let worker = CanvasWorker::with_factory(
            Box::new(move || {
                Ok(Box::new(FakeLockBackend(backend_for_factory)) as Box<dyn CanvasBackend>)
            }),
            Box::new(|| {}),
        );
        (worker, calls)
    }

    /// 把 `Arc<Mutex<FakeBackend>>` 适配成 trait 对象（工厂只能返回一个所有者）。
    struct FakeLockBackend(Arc<Mutex<FakeBackend>>);

    impl CanvasBackend for FakeLockBackend {
        fn snapshot(&mut self) -> Result<CanvasOutcome, String> {
            self.0.lock().unwrap().snapshot()
        }
        fn new_project(&mut self) -> Result<CanvasOutcome, String> {
            self.0.lock().unwrap().new_project()
        }
        fn open_project(&mut self, id: &str) -> Result<CanvasOutcome, String> {
            self.0.lock().unwrap().open_project(id)
        }
        fn save(&mut self) -> Result<CanvasOutcome, String> {
            self.0.lock().unwrap().save()
        }
        fn apply(&mut self, mutation: CanvasMutation) -> Result<CanvasOutcome, String> {
            self.0.lock().unwrap().apply(mutation)
        }
        fn submit(&mut self, node_id: &str) -> Result<CanvasOutcome, String> {
            self.0.lock().unwrap().submit(node_id)
        }
        fn cancel(&mut self, job_id: &str) -> Result<CanvasOutcome, String> {
            self.0.lock().unwrap().cancel(job_id)
        }
        fn remember_selection(
            &mut self,
            project_id: &str,
            node_ids: &[String],
            edge_id: Option<&str>,
        ) {
            self.0
                .lock()
                .unwrap()
                .remember_selection(project_id, node_ids, edge_id)
        }
        fn shutdown(&mut self) -> Result<(), String> {
            self.0.lock().unwrap().shutdown()
        }
    }

    fn wait_event(worker: &mut CanvasWorker) -> CanvasEvent {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(event) = worker.try_recv() {
                return event;
            }
            assert!(Instant::now() < deadline, "等待 worker 事件超时");
            thread::sleep(Duration::from_millis(3));
        }
    }

    #[test]
    fn worker_executes_commands_in_order_and_emits_events() {
        let (mut worker, calls) = fake_worker();
        let seq = worker.enqueue(CanvasCommand::Refresh).unwrap();
        match wait_event(&mut worker) {
            CanvasEvent::Snapshot { seq: got, data } => {
                assert_eq!(got, seq);
                assert!(data.is_ok());
            }
            other => panic!("期望 Snapshot：{other:?}"),
        }
        let seq = worker.enqueue(CanvasCommand::Save).unwrap();
        match wait_event(&mut worker) {
            CanvasEvent::Op {
                seq: got,
                op,
                result,
                data,
            } => {
                assert_eq!(got, seq);
                assert_eq!(op, CanvasOp::Save);
                assert!(result.is_ok());
                assert!(data.is_ok());
            }
            other => panic!("期望 Op：{other:?}"),
        }
        // 未知命令不产生事件的一条：记住选择。
        worker
            .enqueue(CanvasCommand::RememberSelection {
                project_id: "p".to_string(),
                node_ids: vec!["n".to_string()],
                edge_id: None,
            })
            .unwrap();
        worker.enqueue(CanvasCommand::Refresh).unwrap();
        wait_event(&mut worker);
        let calls_snapshot = calls.lock().unwrap().clone();
        assert_eq!(
            calls_snapshot,
            vec!["snapshot", "save", "remember:p:n:None", "snapshot",]
        );
        assert!(worker.shutdown_bounded(Duration::from_secs(2)));
        let calls_snapshot = calls.lock().unwrap().clone();
        assert_eq!(calls_snapshot.last().map(String::as_str), Some("shutdown"));
    }

    #[test]
    fn worker_reports_operation_error_with_rollback_data() {
        let (mut backend, _calls) = FakeBackend::new(fake_project());
        backend.fail_next = true;
        let backend = Arc::new(Mutex::new(backend));
        let backend_for_factory = backend.clone();
        let mut worker = CanvasWorker::with_factory(
            Box::new(move || {
                Ok(Box::new(FakeLockBackend(backend_for_factory)) as Box<dyn CanvasBackend>)
            }),
            Box::new(|| {}),
        );
        worker.enqueue(CanvasCommand::Refresh).unwrap();
        wait_event(&mut worker);
        worker
            .enqueue(CanvasCommand::Apply(CanvasMutation::MoveNode {
                id: "n".to_string(),
                x: 1.0,
                y: 2.0,
            }))
            .unwrap();
        match wait_event(&mut worker) {
            CanvasEvent::Op { result, data, .. } => {
                assert_eq!(result.unwrap_err(), "注入失败");
                assert!(data.is_ok(), "失败事件仍应带回落滚后的数据");
            }
            other => panic!("期望 Op：{other:?}"),
        }
    }

    #[test]
    fn worker_open_failure_is_reported_once_per_command() {
        let mut worker =
            CanvasWorker::with_factory(Box::new(|| Err("打不开".to_string())), Box::new(|| {}));
        worker.enqueue(CanvasCommand::Refresh).unwrap();
        match wait_event(&mut worker) {
            CanvasEvent::Error { message, .. } => {
                assert_eq!(message, format!("{MSG_DATA_UNAVAILABLE}打不开"));
            }
            other => panic!("期望 Error：{other:?}"),
        }
        worker.enqueue(CanvasCommand::Save).unwrap();
        match wait_event(&mut worker) {
            CanvasEvent::Error { message, .. } => {
                assert_eq!(message, format!("{MSG_DATA_UNAVAILABLE}打不开"));
            }
            other => panic!("期望 Error：{other:?}"),
        }
    }

    #[test]
    fn queue_keeps_latest_refresh_and_coalesces_moves() {
        let mut queue = CommandQueue::default();
        assert!(queue.push(WorkerMessage {
            seq: 1,
            command: CanvasCommand::Refresh
        }));
        assert!(queue.push(WorkerMessage {
            seq: 2,
            command: CanvasCommand::Refresh
        }));
        assert_eq!(queue.pop().unwrap().seq, 2);

        assert!(queue.push(WorkerMessage {
            seq: 3,
            command: CanvasCommand::Apply(CanvasMutation::MoveNode {
                id: "a".to_string(),
                x: 1.0,
                y: 1.0,
            })
        }));
        assert!(queue.push(WorkerMessage {
            seq: 4,
            command: CanvasCommand::Apply(CanvasMutation::MoveNode {
                id: "a".to_string(),
                x: 9.0,
                y: 9.0,
            })
        }));
        let popped = queue.pop().unwrap();
        assert_eq!(popped.seq, 4);
        assert_eq!(
            popped.command,
            CanvasCommand::Apply(CanvasMutation::MoveNode {
                id: "a".to_string(),
                x: 9.0,
                y: 9.0,
            })
        );
        assert!(queue.pop().is_none());

        assert!(queue.push(WorkerMessage {
            seq: 5,
            command: CanvasCommand::RememberSelection {
                project_id: "p".to_string(),
                node_ids: vec![],
                edge_id: None,
            }
        }));
        assert!(queue.push(WorkerMessage {
            seq: 6,
            command: CanvasCommand::RememberSelection {
                project_id: "p".to_string(),
                node_ids: vec!["n".to_string()],
                edge_id: None,
            }
        }));
        assert_eq!(queue.pop().unwrap().seq, 6);
    }

    #[test]
    fn queue_shutdown_clears_pending_and_rejects_late_commands() {
        let mut queue = CommandQueue::default();
        assert!(queue.push(WorkerMessage {
            seq: 1,
            command: CanvasCommand::Refresh
        }));
        assert!(queue.push(WorkerMessage {
            seq: 2,
            command: CanvasCommand::Shutdown
        }));
        assert!(!queue.push(WorkerMessage {
            seq: 3,
            command: CanvasCommand::Refresh
        }));
        assert_eq!(queue.take_shutdown(), Some(2));
        assert!(queue.pop().is_none());
    }

    // -- 文案 ------------------------------------------------------------

    #[test]
    fn domain_error_messages_are_verbatim() {
        assert_eq!(MSG_TASK_QUEUED, "H3 任务已加入本地队列");
        assert_eq!(MSG_DISCONNECTED, "已断开引用 · 可撤销");
        assert_eq!(MSG_CONNECTED, "已连接 · 参考输入已同步");
        assert_eq!(
            MSG_VARIANT_CREATED,
            "变体已创建，保留原有输入。可修改描述后生成。"
        );
        assert_eq!(
            MSG_CAPABILITY_CHANGED,
            "生成能力已切换，当前节点的参考用途已同步"
        );
        assert_eq!(MSG_BUSY_INPUT, "生成中的输入已锁定，请等待完成或取消任务");
        assert_eq!(MSG_BUSY_INPUT_SHORT, "生成中的输入已锁定");
        assert_eq!(MSG_BUSY_REFERENCE, "生成中的引用已锁定");
        assert_eq!(
            MSG_NODE_REFERENCED,
            "这个节点正被其他生成任务引用，请先取消相关任务"
        );
        assert_eq!(MSG_NODE_OR_EDGE_LIMIT, "当前画布已达到节点或连线数量上限");
        assert_eq!(MSG_EDGE_LIMIT, "当前画布已达到连线数量上限");
        assert_eq!(MSG_SAVE_FIRST, "当前项目保存失败，请先重试保存");
        assert_eq!(MSG_NODE_MISSING, "所选节点已不存在");
        assert_eq!(MSG_PICK_PROMPT, "请选择文字输入节点");
        assert_eq!(MSG_PICK_GENERATOR, "请选择视频生成节点");
        assert_eq!(MSG_TEXT_TOO_LONG, "文字内容最多 12000 个字符");
        assert_eq!(MSG_PROMPT_TOO_LONG, "描述最多 12000 个字符");
        assert_eq!(MSG_NAME_TOO_LONG, "项目名最多 120 个字符");
        assert_eq!(MSG_SAVED, "已保存");
        assert_eq!(MSG_EMPTY_PROMPT, "请填写生成描述，或连接已填写的文字节点");
        assert_eq!(MSG_INPUT_CHANGED, "输入已修改，重新生成后更新结果");
        assert_eq!(T_GENERATE, "生成");
        assert_eq!(T_VIEW_INSTALL, "查看安装");
        assert_eq!(T_CHECK_ENV, "检查环境");
        assert_eq!(T_PREPARE_MODEL, "准备模型");
        assert_eq!(T_DEFAULT_PROJECT, "新的创作");
        assert_eq!(T_UNTITLED, "未命名作品");
        assert!(MAX_INPUT_PROMPT > MAX_NODE_TEXT);
    }

    #[test]
    fn template_json_shape_matches_project_schema() {
        // 防回归：worker 只用生成域既有类型构造 JSON，字段名与上游契约一致。
        let project = create_generation_project("新的创作");
        let value: serde_json::Value = serde_json::to_value(&project).unwrap();
        let node = &value["nodes"][1];
        assert_eq!(node["kind"], json!("h3-generate"));
        assert_eq!(node["durationSeconds"], json!(6));
        assert_eq!(node["aspectRatio"], json!("16:9"));
        assert_eq!(node["resolution"], json!("768p"));
        assert!(node.get("prompt").is_none());
        assert_eq!(value["edges"][0]["source"], value["nodes"][0]["id"]);
    }

    // -- UI 线程静态守护 --------------------------------------------------

    #[test]
    fn ui_thread_source_never_calls_synchronous_generation_apis() {
        let main = include_str!("main.rs");
        for needle in [
            "GenerationRuntime",
            "GenerationService",
            "GenerationCanvasBackend",
            "generation_projects(",
            "generation_jobs(",
            "save_generation_project",
            "logic::generation",
            "fail_interrupted_generation_jobs",
            "CanvasBackend",
        ] {
            assert!(
                !main.contains(needle),
                "UI 线程源码仍出现同步生成域调用/类型 `{needle}`；\
                 创作画布的读写必须只经 creation_canvas_worker 入队"
            );
        }
        for needle in [
            "CREATION_CANVAS_SCREEN_ID",
            "CanvasCommand::Refresh",
            "CanvasCommand::Submit",
            "creation_canvas_worker",
        ] {
            assert!(main.contains(needle), "UI 线程缺少 worker 接线 `{needle}`");
        }
    }

    #[test]
    fn live_layer_never_touches_persistence_or_domain_services() {
        let live = include_str!("creation_canvas_live.rs");
        for needle in [
            "logic::store",
            "GenerationRuntime",
            "generation_projects",
            "generation_jobs",
            "save_generation_project",
            "GenerationCanvasBackend",
            "std::fs",
            "Store::",
        ] {
            assert!(
                !live.contains(needle),
                "交互层源码出现 `{needle}`；UI 线程不得直接碰 Store/生成域"
            );
        }
    }
}
