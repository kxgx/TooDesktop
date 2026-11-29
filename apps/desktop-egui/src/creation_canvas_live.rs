//! 「AI 创作画布」交互层：真实工程 → 节点/连线/合成器绘制 + 命中区 + 内联编辑。
//!
//! 静态底图仍是 [`crate::creation_canvas::draw`]（12 屏像素基线里的 creation-canvas 空闲态，
//! 逐像素不变）。本模块只在**数据与静态默认态不同**（或打开菜单/正在编辑/有提示）时，用同一
//! Skia 画笔重画舞台内容：
//!
//! 1. 先画静态整屏（外壳 + 目标屏幕基线）；
//! 2. [`CanvasSnapshot::is_default_view`] 为真时到此为止（与静态屏逐字节相同）；
//! 3. 否则用 [`crate::creation_canvas::draw_stage`] 清掉舞台里的静态节点/合成器、重画
//!    浮层工具条，再按 [`CanvasData`] 画真实工程的连线/节点/节点工具条/合成器；
//! 4. 顶栏工程名/保存状态、侧栏工程列表按真实数据覆盖；提示条画在舞台顶。
//!
//! 数据来源与命令语义见 [`crate::creation_canvas_worker`]；本模块**不碰** Store/生成域、
//! 不做文件 I/O，只把用户操作翻译成 [`CanvasAction`] 交给主窗口入队。
//!
//! # 与上游的差异（记录在 `docs/creation-canvas-report.md`）
//!
//! - 节点/连线的拖动是即时的（跟随指针），**没有** React Flow 的惯性/吸附动画；
//! - 画布固定 100%、不平移不缩放（上游 viewport 持久化与 `fitView` 不在本增量）；
//! - 文本编辑用 egui 事件接管（与聊天屏同一做法）：Enter 提交、Esc 取消、点击别处提交；
//! - 素材缩略图/结果预览不加载（需要素材解码，本增量只显示状态文案）；
//! - 下拉选择器用「点击循环下一个值」代替原生 `<select>` 弹出层；
//! - 高级设置用一个轻量面板承载「随机种子」（上游是模态框）；
//! - 撤销/重做、框选、批量连接、素材选择器、诊断复制不在本增量。

use std::time::{Duration, Instant};

use egui::Color32;

use crate::creation_canvas::{c, draw_stage, draw_toolbars};
use crate::creation_canvas_worker::{
    CanvasData, CanvasMutation, EdgeView, NodeView, Notice, ProjectView, SaveState,
    MSG_EMPTY_PROMPT, T_DEFAULT_PROJECT,
};
use crate::logic::generation::project::{
    AspectRatio, CanvasPosition, EdgeRole, GenerationNodeKind, H3Variant, Resolution,
};
use crate::pixels::{baseline, rect_px, snap, HAIR};
use crate::skia_painter::fonts::Weight;
use crate::skia_painter::painter::{Corners, Painter, RectF};

// ---------------------------------------------------------------------------
// 屏 id / 文案（逐字来自上游 `generation-workspace.tsx`）
// ---------------------------------------------------------------------------

/// 屏幕 id（主窗口按它挂交互层）。
pub const SCREEN_ID: &str = "creation-canvas";
/// 添加上下文菜单标题。
pub const T_ADD_MENU: &str = "添加到画布";
/// 从节点拖线到空白处的菜单标题。
pub const T_CONNECT_MENU: &str = "连接到新节点";
/// 高级面板标题。
pub const T_ADVANCED_TITLE: &str = "高级生成设置";
/// 种子字段标签。
pub const T_SEED: &str = "随机种子";
/// 重新生成种子按钮。
pub const T_RANDOM_SEED: &str = "随机种子";
/// 完成按钮。
pub const T_DONE: &str = "完成";
/// 取消提交按钮。
pub const T_CANCEL: &str = "取消";
/// 取消中（上游 `job.state === 'cancelling' ? '取消中' : '取消'`）。
pub const T_CANCELLING: &str = "取消中";
/// 文字输入节点合成器副标题（上游 `连接后作为动作描述`）。
pub const T_TEXT_COMPOSER_HINT: &str = "连接后作为动作描述";
/// 参考节点合成器占位（上游 `从素材库选择，或导入本地文件。`）。
pub const T_REF_HINT: &str = "从素材库选择，或导入本地文件。";
/// 参考节点合成器按钮。
pub const T_PICK_ASSET: &str = "选择素材";
/// 参考节点空态（上游 `选择本地素材`）。
pub const T_PICK_LOCAL: &str = "选择本地素材";
/// 已有素材的参考节点（本增量不显示缩略图）。
pub const T_LOCAL_ASSET: &str = "本地素材";
/// 输出节点已完成（上游显示视频缩略图；本增量显示状态）。
pub const T_OUTPUT_READY: &str = "生成完成";
/// 输出节点失败。
pub const T_OUTPUT_FAILED: &str = "生成失败";
/// 未生成。
pub const T_EMPTY: &str = "未生成";
/// 文字节点 placeholder。
pub const T_TEXT_EMPTY: &str = "描述人物、动作和镜头";
/// 文字节点合成器 placeholder（上游 `描述人物、动作与镜头`）。
pub const T_TEXT_COMPOSER_EMPTY: &str = "描述人物、动作与镜头";
/// 视频生成描述 placeholder（fl2va）。
pub const T_PROMPT_EMPTY: &str = "描述画面、人物动作和镜头运动…";
/// 视频生成描述 placeholder（ref2va）。
pub const T_PROMPT_EMPTY_FULL: &str = "描述你想生成的画面，已连接的素材会自动作为参考…";
/// 参考空态（上游 `可添加参考，或直接描述画面`）。
pub const T_REFERENCE_EMPTY: &str = "可添加参考，或直接描述画面";
/// 首帧按钮。
pub const T_FIRST_FRAME: &str = "首帧";
/// 尾帧按钮。
pub const T_LAST_FRAME: &str = "尾帧";
/// 全参考的添加入口。
pub const T_ADD_REFERENCE: &str = "添加参考";
/// 删除节点工具条按钮。
pub const T_VARIANT: &str = "变体";
/// 缩放限制提示。
pub const T_ZOOM_LIMIT: &str = "画布缩放/适应节点不在本增量范围（固定 100%）";
/// 撤销限制提示。
pub const T_UNDO_LIMIT: &str = "撤销/重做不在本增量范围";
/// 帮助提示。
pub const T_HELP: &str = "拖动节点移动 · Delete 删除 · 空格平移未接入（本增量固定 100%）";
/// 素材选择限制提示。
pub const T_PICK_LIMIT: &str = "素材选择不在本增量范围：请先连接画布上已有节点";
/// 搜索/框选限制提示。
pub const T_SELECT_LIMIT: &str = "框选/多选不在本增量范围";
/// 保存成功（与 worker 的 `MSG_SAVED` 同字）。
pub const T_SAVED: &str = "已保存";
/// 保存中。
pub const T_SAVING: &str = "保存中";
/// 等待保存。
pub const T_WAITING: &str = "等待保存";
/// 保存失败。
pub const T_SAVE_FAILED: &str = "保存失败";

// 静态屏里已有的文案（逐字复用，避免两处漂移）。
pub use crate::creation_canvas::{T_OUTPUT, T_PROMPT, T_REFERENCES, T_VIDEO_GEN};

// ---------------------------------------------------------------------------
// 几何常量（CSS 像素；来源：`docs/pixel-ref/creation-canvas-report.md` §4 的 DOM 坐标）
// ---------------------------------------------------------------------------

/// 舞台左上角（`.generation-stage`）。
pub const STAGE: (f32, f32, f32, f32) = (224.0, 44.0, 1600.0, 976.0);
/// 节点 header 高度（`.generation-node>header{height:28px}`）。
pub const HEADER_H: f32 = 28.0;
/// 生成/输出节点 footer 高度（`footer{height:24px}`）。
pub const FOOTER_H: f32 = 24.0;
/// 节点工具条高度（`--canvas-node-tools`：25 按钮 + 3 padding + 2 边框 = 31.2）。
pub const NODE_TOOLBAR_H: f32 = 31.2;
/// 节点工具条与节点顶部的间距（NodeToolbar `position=top offset=8`）。
pub const NODE_TOOLBAR_GAP: f32 = 8.0;
/// 合成器与节点底部的间距（NodeToolbar `position=bottom offset=12` + 边框）。
pub const COMPOSER_GAP: f32 = 12.3;
/// 生成节点合成器宽度（`.canvas-composer:has(.composer-mode){width:480px}` 的 border-box）。
pub const COMPOSER_W: f32 = 479.2;
/// 生成节点合成器高度（实测 342.4）。
pub const COMPOSER_H: f32 = 342.4;
/// 文字输入节点合成器高度（padding 14×2 + header 18 + gap 12 + textarea 76）。
pub const TEXT_COMPOSER_H: f32 = 134.0;
/// 文字输入节点合成器宽度。
pub const TEXT_COMPOSER_W: f32 = 480.0;
/// 参考节点合成器宽度（`.reference-composer{width:360px}`）。
pub const REF_COMPOSER_W: f32 = 360.0;
/// 参考节点合成器高度。
pub const REF_COMPOSER_H: f32 = 92.0;
/// 提交按钮尺寸（`.canvas-submit{width:90px;height:32px}`）。
pub const SUBMIT_W: f32 = 89.6;
/// 提交按钮高度。
pub const SUBMIT_H: f32 = 32.0;
/// 合成器左内边距。
pub const COMPOSER_PAD_X: f32 = 16.4;
/// 添加节点菜单宽度（`.canvas-add-menu{width:200px}`）。
pub const MENU_W: f32 = 200.0;
/// 菜单项高度（`min-height:34px`）。
pub const MENU_ITEM_H: f32 = 34.0;
/// 菜单内边距。
pub const MENU_PAD: f32 = 5.0;
/// 菜单标题高度。
pub const MENU_HEADER_H: f32 = 30.0;
/// 高级面板尺寸。
pub const ADVANCED_W: f32 = 260.0;
/// 高级面板高度。
pub const ADVANCED_H: f32 = 96.0;
/// 侧栏工程列表行高（静态屏单行 324..357）。
pub const PROJECT_ROW_H: f32 = 33.0;
/// 侧栏工程列表顶。
pub const PROJECT_ROW_TOP: f32 = 324.0;
/// 侧栏工程列表底（底栏按钮之前）。
pub const PROJECT_ROW_BOTTOM: f32 = 900.0;
/// 有进行中任务时的轮询间隔。
pub const POLL_INTERVAL: Duration = Duration::from_secs(1);
/// 成功提示自动消失时间（上游 `setTimeout(() => setMessage(''), 4500)`）。
pub const NOTICE_TTL: Duration = Duration::from_millis(4500);
/// 连线命中半宽。
pub const EDGE_HIT_HALF: f32 = 8.0;

/// 错误提示色（`--error-text`，与任务中心同源）。
pub const ERROR_TEXT: Color32 = Color32::from_rgb(0xf2, 0xb0, 0x9a);

/// 节点尺寸（宽 × 高；来源 `studio.css:212` 与参考图 DOM）。
pub fn node_size(kind: GenerationNodeKind) -> (f32, f32) {
    match kind {
        GenerationNodeKind::Prompt => (184.0, 125.6),
        GenerationNodeKind::ImageReference
        | GenerationNodeKind::VideoReference
        | GenerationNodeKind::AudioReference => (184.0, 132.4),
        GenerationNodeKind::H3Generate => (240.0, 187.7),
        GenerationNodeKind::Output => (208.0, 169.7),
    }
}

/// 节点 footer 高度（None = 没有 footer）。
pub fn node_footer(kind: GenerationNodeKind) -> f32 {
    match kind {
        GenerationNodeKind::H3Generate | GenerationNodeKind::Output => FOOTER_H,
        _ => 0.0,
    }
}

/// 节点 body 高度。
pub fn node_body_height(kind: GenerationNodeKind) -> f32 {
    node_size(kind).1 - HEADER_H - node_footer(kind)
}

/// 节点种类图标（上游 `icons`；`AudioLines` 未收录时用 `Video` 代替）。
pub fn node_icon(kind: GenerationNodeKind) -> &'static str {
    match kind {
        GenerationNodeKind::Prompt => "Type",
        GenerationNodeKind::ImageReference => "Image",
        GenerationNodeKind::VideoReference => "Video",
        GenerationNodeKind::AudioReference => "Video",
        GenerationNodeKind::H3Generate => "Film",
        GenerationNodeKind::Output => "Video",
    }
}

// ---------------------------------------------------------------------------
// 交互快照（每帧由主窗口取一次；绘制与命中用同一份数据）
// ---------------------------------------------------------------------------

/// 拖动中的节点（内存态，松手才写回工程）。
#[derive(Debug, Clone, PartialEq)]
pub struct DragView {
    /// 节点 id。
    pub node_id: String,
    /// 相对原位置的 CSS 偏移。
    pub dx: f32,
    /// 相对原位置的 CSS 偏移。
    pub dy: f32,
}

/// 正在编辑的文本字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditField {
    /// 顶栏工程名。
    ProjectName,
    /// 文字节点正文。
    NodeText,
    /// 生成节点描述。
    NodePrompt,
}

impl EditField {
    /// 诊断/测试用名称。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProjectName => "project-name",
            Self::NodeText => "node-text",
            Self::NodePrompt => "node-prompt",
        }
    }
}

/// 内联编辑状态（缓冲区 + 光标；提交时才发命令）。
#[derive(Debug, Clone, PartialEq)]
pub struct EditView {
    /// 字段。
    pub field: EditField,
    /// 字段所属节点（工程名没有节点）。
    pub node_id: Option<String>,
    /// 缓冲区。
    pub text: String,
    /// 光标字节下标（UTF-8 边界）。
    pub caret: usize,
    /// 输入框矩形（点击到框外即提交）。
    pub rect: (f32, f32, f32, f32),
}

/// 添加节点菜单。
#[derive(Debug, Clone, PartialEq)]
pub struct MenuView {
    /// 屏幕坐标（CSS）。
    pub x: f32,
    /// 屏幕坐标（CSS）。
    pub y: f32,
    /// 新节点的画布坐标（flow）。
    pub position: CanvasPosition,
    /// 从哪个节点拖线过来（`Some` = 「连接到新节点」）。
    pub source: Option<String>,
}

/// 从节点右侧 + 拖出的连线（内存态）。
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectDrag {
    /// 源节点 id。
    pub source: String,
    /// 当前指针位置（CSS）。
    pub pointer: (f32, f32),
}

/// 本帧绘制/命中共用快照。
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasSnapshot {
    /// worker 快照（未加载时为 None → 纯静态屏）。
    pub data: Option<CanvasData>,
    /// 本地选中节点（点击立即生效，worker 回执确认）。
    pub selection: Vec<String>,
    /// 本地选中连线。
    pub selected_edge: Option<String>,
    /// 屏上提示。
    pub notice: Option<Notice>,
    /// 保存状态（在途时 `Saving`）。
    pub save: SaveState,
    /// 是否有写命令在途。
    pub pending: bool,
    /// 拖动中节点。
    pub drag: Option<DragView>,
    /// 正在编辑的字段。
    pub edit: Option<EditView>,
    /// 添加节点菜单。
    pub menu: Option<MenuView>,
    /// 从节点右侧 + 拖出的连线（内存态；松手才发 Connect）。
    pub connect_drag: Option<ConnectDrag>,
    /// 高级面板是否展开。
    pub advanced: bool,
    /// 是否平移模式（本增量只影响光标/提示）。
    pub hand: bool,
    /// 是否显示连线。
    pub show_edges: bool,
}

impl CanvasSnapshot {
    /// 是否与静态默认态完全一致（`draw` 到此为止 → 像素零差异）。
    pub fn is_default_view(&self) -> bool {
        self.default_view_mismatch().is_none()
    }

    /// 与静态默认态的差异原因（诊断/像素证据用；`None` = 完全同态）。
    pub fn default_view_mismatch(&self) -> Option<&'static str> {
        if self.pending {
            return Some("有命令在途");
        }
        if self.drag.is_some()
            || self.connect_drag.is_some()
            || self.edit.is_some()
            || self.menu.is_some()
            || self.advanced
        {
            return Some("交互态已打开");
        }
        if !self.show_edges {
            return Some("连线被隐藏");
        }
        if self.notice.is_some() {
            return Some("有屏上提示");
        }
        let Some(data) = &self.data else {
            return Some("没有数据");
        };
        if data.save != SaveState::Saved || data.dirty || data.notice.is_some() {
            return Some("保存状态不是「已保存」");
        }
        if data.projects.len() != 1 || data.projects[0].id != data.current.id {
            return Some("工程列表不是单一默认工程");
        }
        if data.current.name != T_DEFAULT_PROJECT {
            return Some("工程名不是「新的创作」");
        }
        let nodes = &data.current.nodes;
        let edges = &data.current.edges;
        if nodes.len() != 3 || edges.len() != 2 {
            return Some("节点/连线数量不是默认 3/2");
        }
        let [prompt, generator, output] = [&nodes[0], &nodes[1], &nodes[2]];
        if prompt.kind != GenerationNodeKind::Prompt
            || generator.kind != GenerationNodeKind::H3Generate
            || output.kind != GenerationNodeKind::Output
        {
            return Some("节点种类顺序不是默认 文字/生成/结果");
        }
        if prompt.position != CanvasPosition::new(60.0, 110.0)
            || generator.position != CanvasPosition::new(350.0, 76.0)
            || output.position != CanvasPosition::new(680.0, 100.0)
        {
            return Some("节点位置不是默认值");
        }
        if prompt.text.as_deref() != Some("") {
            return Some("文字节点非空");
        }
        if prompt.title != "文字输入" || generator.title != "视频 01" || output.title != T_OUTPUT
        {
            return Some("节点标题不是默认值");
        }
        if prompt.job.is_some()
            || prompt.result.is_some()
            || generator.job.is_some()
            || generator.result.is_some()
            || output.job.is_some()
            || output.result.is_some()
        {
            return Some("节点有任务/结果");
        }
        let Some(h3) = generator.h3.as_ref() else {
            return Some("生成节点缺少参数");
        };
        if h3.variant != H3Variant::Fl2va
            || h3.duration_seconds != 6
            || h3.aspect_ratio != AspectRatio::Ratio16x9
            || h3.resolution != Some(Resolution::P768)
        {
            return Some("生成参数不是默认值");
        }
        // 静态屏对应「H3 未安装」状态：能力带 ` · 待安装`、提交按钮 `准备模型`。
        if h3.capability_label != "首尾帧 · 待安装" || h3.submit_label != "准备模型" {
            return Some("运行时标签与参考图状态不同");
        }
        if generator.input_hint.as_deref() != Some(MSG_EMPTY_PROMPT) {
            return Some("合成器提示与参考图不同");
        }
        if generator.refs.len() != 1 || generator.refs[0].label != "动作描述" {
            return Some("生成节点参考与参考图不同");
        }
        if !prompt.refs.is_empty() || output.refs.len() != 1 {
            return Some("参考数量与参考图不同");
        }
        // 连线：prompt → generator、generator → output，无 role。
        if edges[0].source != prompt.id
            || edges[0].target != generator.id
            || edges[1].source != generator.id
            || edges[1].target != output.id
            || edges[0].role.is_some()
            || edges[1].role.is_some()
        {
            return Some("连线拓扑与参考图不同");
        }
        if self.selection != [generator.id.clone()] || self.selected_edge.is_some() {
            return Some("选择与参考图不同");
        }
        None
    }

    /// 当前工程视图。
    pub fn project(&self) -> Option<&ProjectView> {
        self.data.as_ref().map(|data| &data.current)
    }

    /// 单选节点（合成器/节点工具条只在单选时出现）。
    pub fn single_selected(&self) -> Option<&NodeView> {
        if self.selection.len() != 1 {
            return None;
        }
        self.project()?.node(&self.selection[0])
    }

    /// 节点是否选中。
    pub fn is_selected(&self, id: &str) -> bool {
        self.selection.iter().any(|item| item == id)
    }

    /// 是否有进行中任务（轮询节拍用）。
    pub fn has_active_jobs(&self) -> bool {
        self.project()
            .map(|project| project.nodes.iter().any(|node| node.busy()))
            .unwrap_or(false)
    }

    /// 拖动偏移（绘制用）。
    fn drag_offset(&self, node_id: &str) -> (f32, f32) {
        match &self.drag {
            Some(drag) if drag.node_id == node_id => (drag.dx, drag.dy),
            _ => (0.0, 0.0),
        }
    }

    /// 节点屏幕矩形（含拖动偏移）。
    pub fn node_rect(&self, node: &NodeView) -> (f32, f32, f32, f32) {
        let (w, h) = node_size(node.kind);
        let (dx, dy) = self.drag_offset(&node.id);
        (
            STAGE.0 + node.position.x as f32 + dx,
            STAGE.1 + node.position.y as f32 + dy,
            STAGE.0 + node.position.x as f32 + dx + w,
            STAGE.1 + node.position.y as f32 + dy + h,
        )
    }
}

// ---------------------------------------------------------------------------
// 本地状态机
// ---------------------------------------------------------------------------

/// 屏上动作（主窗口执行；本模块不碰生成域）。
#[derive(Debug, Clone, PartialEq)]
pub enum CanvasAction {
    /// 只重绘（本地状态变化，例如打开菜单/开始编辑/提示）。
    Repaint,
    /// 重新读取数据。
    Refresh,
    /// 新建默认工程。
    NewProject,
    /// 打开指定工程。
    OpenProject(String),
    /// 显式保存。
    Save,
    /// 一条编辑。
    Apply(CanvasMutation),
    /// 提交生成。
    Submit(String),
    /// 取消生成。
    Cancel(String),
    /// 记住上次选择。
    RememberSelection {
        /// 工程 id。
        project_id: String,
        /// 节点。
        node_ids: Vec<String>,
        /// 连线。
        edge_id: Option<String>,
    },
}

impl CanvasAction {
    /// 是否产生 worker 事件（需要计入「保存中」）。
    pub fn writes(&self) -> bool {
        matches!(
            self,
            Self::NewProject | Self::OpenProject(_) | Self::Save | Self::Apply(_) | Self::Submit(_)
        )
    }

    /// 诊断名。
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Repaint => "repaint",
            Self::Refresh => "refresh",
            Self::NewProject => "new-project",
            Self::OpenProject(_) => "open-project",
            Self::Save => "save",
            Self::Apply(_) => "apply",
            Self::Submit(_) => "submit",
            Self::Cancel(_) => "cancel",
            Self::RememberSelection { .. } => "remember-selection",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct DragState {
    node_id: String,
    start: egui::Pos2,
    dx: f32,
    dy: f32,
}

#[derive(Debug, Clone, PartialEq)]
struct EditState {
    field: EditField,
    node_id: Option<String>,
    text: String,
    caret: usize,
    rect: (f32, f32, f32, f32),
}

/// 「AI 创作画布」交互状态机（主窗口长期持有）。
#[derive(Debug, Clone)]
pub struct CanvasLive {
    data: Option<CanvasData>,
    project_id: Option<String>,
    worker_selection: Vec<String>,
    worker_edge: Option<String>,
    last_data_notice: u64,
    selection: Vec<String>,
    selected_edge: Option<String>,
    notice: Option<Notice>,
    notice_at: Option<Instant>,
    next_local_notice: u64,
    save: SaveState,
    pending: u32,
    drag: Option<DragState>,
    edit: Option<EditState>,
    menu: Option<MenuView>,
    connect_drag: Option<ConnectDrag>,
    advanced: bool,
    hand: bool,
    show_edges: bool,
    last_refresh: Option<Instant>,
    last_instant: Instant,
}

impl Default for CanvasLive {
    fn default() -> Self {
        Self::new()
    }
}

impl CanvasLive {
    /// 新建（空闲态：没有数据 → 主窗口走静态屏）。
    pub fn new() -> Self {
        Self {
            data: None,
            project_id: None,
            worker_selection: Vec::new(),
            worker_edge: None,
            last_data_notice: 0,
            selection: Vec::new(),
            selected_edge: None,
            notice: None,
            notice_at: None,
            next_local_notice: 1_000_000,
            save: SaveState::Waiting,
            pending: 0,
            drag: None,
            edit: None,
            menu: None,
            connect_drag: None,
            advanced: false,
            hand: false,
            show_edges: true,
            last_refresh: None,
            last_instant: Instant::now(),
        }
    }

    /// 是否需要动态层（没有数据时仍可能只有一条提示）。
    pub fn engaged(&self) -> bool {
        self.data.is_some() || self.notice.is_some()
    }

    /// 是否有写命令在途。
    pub fn pending(&self) -> bool {
        self.pending > 0
    }

    /// 当前工程 id。
    pub fn project_id(&self) -> Option<&str> {
        self.project_id.as_deref()
    }

    /// 本帧快照。
    pub fn snapshot(&self) -> CanvasSnapshot {
        let mut notice = self.notice.clone();
        if let Some(notice_value) = &notice {
            if !notice_value.error {
                if let Some(at) = self.notice_at {
                    if self.last_instant.duration_since(at) >= NOTICE_TTL {
                        notice = None;
                    }
                }
            }
        }
        CanvasSnapshot {
            data: self.data.clone(),
            selection: self.selection.clone(),
            selected_edge: self.selected_edge.clone(),
            notice,
            save: if self.pending > 0 {
                SaveState::Saving
            } else {
                self.save.clone()
            },
            pending: self.pending > 0,
            drag: self.drag.as_ref().map(|drag| DragView {
                node_id: drag.node_id.clone(),
                dx: drag.dx,
                dy: drag.dy,
            }),
            edit: self.edit.as_ref().map(|edit| EditView {
                field: edit.field,
                node_id: edit.node_id.clone(),
                text: edit.text.clone(),
                caret: edit.caret,
                rect: edit.rect,
            }),
            menu: self.menu.clone(),
            connect_drag: self.connect_drag.as_ref().map(|drag| ConnectDrag {
                source: drag.source.clone(),
                pointer: drag.pointer,
            }),
            advanced: self.advanced,
            hand: self.hand,
            show_edges: self.show_edges,
        }
    }

    /// 应用 worker 快照；返回是否有可见变化。
    pub fn apply_data(&mut self, data: CanvasData) -> bool {
        let changed = self.data.as_ref() != Some(&data);
        let switched = self.project_id.as_deref() != Some(data.current.id.as_str());
        if switched {
            self.project_id = Some(data.current.id.clone());
            self.drag = None;
            self.connect_drag = None;
            self.edit = None;
            self.menu = None;
            self.advanced = false;
        }
        // 选择：worker 侧变化（删除/连线/切换工程）时采用；否则保留本地即时选择。
        let worker_changed =
            self.worker_selection != data.selection || self.worker_edge != data.selected_edge;
        self.worker_selection = data.selection.clone();
        self.worker_edge = data.selected_edge.clone();
        if switched || worker_changed {
            self.selection = data.selection.clone();
            self.selected_edge = data.selected_edge.clone();
        } else {
            // 节点/连线被删掉时收敛到 worker 的权威状态。
            let nodes_ok = self
                .selection
                .iter()
                .all(|id| data.current.node(id).is_some());
            let edge_ok = self
                .selected_edge
                .as_deref()
                .map(|id| data.current.edges.iter().any(|edge| edge.id == id))
                .unwrap_or(true);
            if !nodes_ok || !edge_ok {
                self.selection = data.selection.clone();
                self.selected_edge = data.selected_edge.clone();
            }
        }
        self.save = data.save.clone();
        if let Some(notice) = &data.notice {
            if self.last_data_notice != notice.id {
                self.last_data_notice = notice.id;
                self.notice = Some(notice.clone());
                self.notice_at = Some(self.last_instant);
            }
        }
        self.data = Some(data);
        changed || switched
    }

    /// 应用一条操作结果。
    pub fn apply_op(
        &mut self,
        _op: crate::creation_canvas_worker::CanvasOp,
        result: Result<(), String>,
        data: Result<CanvasData, String>,
    ) -> bool {
        self.pending = self.pending.saturating_sub(1);
        let mut changed = match data {
            Ok(data) => self.apply_data(data),
            Err(error) => self.set_notice(error, true),
        };
        if let Err(error) = result {
            changed |= self.set_notice(error, true);
        }
        changed
    }

    /// 致命错误（后端打不开等）。
    pub fn apply_error(&mut self, message: String) -> bool {
        self.pending = self.pending.saturating_sub(1);
        self.set_notice(message, true)
    }

    fn set_notice(&mut self, text: impl Into<String>, error: bool) -> bool {
        let id = self.next_local_notice;
        self.next_local_notice = self.next_local_notice.saturating_add(1);
        let notice = Notice {
            id,
            text: text.into(),
            error,
        };
        let changed = self.notice.as_ref() != Some(&notice);
        self.notice = Some(notice);
        self.notice_at = Some(self.last_instant);
        changed
    }

    /// 轮询节拍：进入屏幕强制一次；有进行中任务时按 1 s 刷新。
    pub fn refresh_due(&self, now: Instant, force: bool) -> bool {
        if force {
            return true;
        }
        match self.last_refresh {
            None => true,
            Some(last) => {
                self.snapshot().has_active_jobs()
                    && now.saturating_duration_since(last) >= POLL_INTERVAL
            }
        }
    }

    /// 记录一次刷新（供 `refresh_due` 计时）。
    pub fn mark_refreshed(&mut self, now: Instant) {
        self.last_refresh = Some(now);
        self.last_instant = now;
    }

    /// 距下一轮轮询的等待时间（没有进行中任务时 None）。
    pub fn next_poll(&self) -> Option<Duration> {
        self.snapshot().has_active_jobs().then_some(POLL_INTERVAL)
    }

    /// 记在途写命令（`保存中` 状态）；本地提示/重绘不计。
    fn finish(&mut self, action: Option<CanvasAction>) -> Option<CanvasAction> {
        if let Some(action) = &action {
            if action.writes() {
                self.pending = self.pending.saturating_add(1);
            }
        }
        action
    }

    /// 记住选择（选择变化时由主窗口入队）。
    fn remember_action(&self) -> Option<CanvasAction> {
        let data = self.data.as_ref()?;
        Some(CanvasAction::RememberSelection {
            project_id: data.current.id.clone(),
            node_ids: self.selection.clone(),
            edge_id: self.selected_edge.clone(),
        })
    }

    fn select_node(&mut self, id: &str) -> Option<CanvasAction> {
        let data = self.data.as_ref()?;
        if data.current.node(id).is_none() {
            return None;
        }
        let changed = self.selection != [id.to_string()] || self.selected_edge.is_some();
        self.selection = vec![id.to_string()];
        self.selected_edge = None;
        self.menu = None;
        if changed {
            self.remember_action()
        } else {
            Some(CanvasAction::Repaint)
        }
    }

    fn clear_selection(&mut self) -> Option<CanvasAction> {
        let changed = !self.selection.is_empty() || self.selected_edge.is_some();
        self.selection.clear();
        self.selected_edge = None;
        self.menu = None;
        self.advanced = false;
        if changed {
            self.remember_action()
        } else {
            Some(CanvasAction::Repaint)
        }
    }

    fn select_edge(&mut self, id: &str) -> Option<CanvasAction> {
        let data = self.data.as_ref()?;
        if !data.current.edges.iter().any(|edge| edge.id == id) {
            return None;
        }
        self.selection.clear();
        self.selected_edge = Some(id.to_string());
        self.remember_action()
    }

    /// 连线是否在点击容差内（点击空白处但靠近贝塞尔曲线时选中连线）。
    fn edge_near(&self, edge: &EdgeView, x: f32, y: f32) -> bool {
        let Some(data) = self.data.as_ref() else {
            return false;
        };
        let Some(source) = data.current.node(&edge.source) else {
            return false;
        };
        let Some(target) = data.current.node(&edge.target) else {
            return false;
        };
        let curve = edge_curve(&self.snapshot(), source, target);
        for step in 0..=24 {
            let t = step as f32 / 24.0;
            let (px, py) = bezier_point(
                curve.source.0,
                curve.source.1,
                curve.c1.0,
                curve.c1.1,
                curve.c2.0,
                curve.c2.1,
                curve.target.0,
                curve.target.1,
                t,
            );
            if (px - x).abs() <= EDGE_HIT_HALF && (py - y).abs() <= EDGE_HIT_HALF {
                return true;
            }
        }
        false
    }

    fn start_edit(
        &mut self,
        field: EditField,
        node_id: Option<String>,
        text: String,
        rect: (f32, f32, f32, f32),
    ) -> Option<CanvasAction> {
        if self.edit.is_some() {
            return Some(CanvasAction::Repaint);
        }
        let caret = text.len();
        self.edit = Some(EditState {
            field,
            node_id,
            text,
            caret,
            rect,
        });
        Some(CanvasAction::Repaint)
    }

    fn commit_edit(&mut self) -> Option<CanvasAction> {
        let Some(edit) = self.edit.take() else {
            return None;
        };
        let text = edit.text;
        match (edit.field, edit.node_id) {
            (EditField::ProjectName, _) => {
                let current = self.data.as_ref().map(|data| data.current.name.clone());
                if current.as_deref() == Some(text.as_str()) {
                    return Some(CanvasAction::Repaint);
                }
                Some(CanvasAction::Apply(CanvasMutation::RenameProject {
                    name: text,
                }))
            }
            (EditField::NodeText, Some(id)) => {
                let current = self
                    .data
                    .as_ref()
                    .and_then(|data| data.current.node(&id))
                    .and_then(|node| node.text.clone())
                    .unwrap_or_default();
                if current == text {
                    return Some(CanvasAction::Repaint);
                }
                Some(CanvasAction::Apply(CanvasMutation::SetText { id, text }))
            }
            (EditField::NodePrompt, Some(id)) => {
                let current = self
                    .data
                    .as_ref()
                    .and_then(|data| data.current.node(&id))
                    .and_then(|node| node.prompt.clone())
                    .unwrap_or_default();
                if current == text {
                    return Some(CanvasAction::Repaint);
                }
                Some(CanvasAction::Apply(CanvasMutation::SetPrompt {
                    id,
                    prompt: text,
                }))
            }
            _ => Some(CanvasAction::Repaint),
        }
    }

    fn cancel_edit(&mut self) -> Option<CanvasAction> {
        self.edit = None;
        Some(CanvasAction::Repaint)
    }

    // -- 命中处理 -------------------------------------------------------

    fn handle_hit(
        &mut self,
        hit: &HitTarget,
        snapshot: &CanvasSnapshot,
        pointer: (f32, f32),
    ) -> Option<CanvasAction> {
        match hit {
            HitTarget::Stage => {
                // 靠近连线 → 选中连线；否则清空选择。
                let near = {
                    let data = self.data.as_ref()?;
                    data.current
                        .edges
                        .iter()
                        .find(|edge| self.edge_near(edge, pointer.0, pointer.1))
                        .map(|edge| edge.id.clone())
                };
                match near {
                    Some(id) => self.select_edge(&id),
                    None => self.clear_selection(),
                }
            }
            HitTarget::Node(id) => self.select_node(id),
            HitTarget::Edge(id) => self.select_edge(id),
            HitTarget::SourceHandle(id) => {
                // 单击 +：在指针处打开「连接到新节点」（上游 onConnectEnd）。
                let x = pointer.0.max(STAGE.0 + 12.0);
                let y = pointer.1.max(STAGE.1 + 48.0);
                self.menu = Some(MenuView {
                    x,
                    y,
                    position: CanvasPosition::clamped((x - STAGE.0) as f64, (y - STAGE.1) as f64),
                    source: Some(id.clone()),
                });
                Some(CanvasAction::Repaint)
            }
            HitTarget::TargetHandle(_) => Some(CanvasAction::Repaint),
            HitTarget::NodeVariant(id) => {
                Some(CanvasAction::Apply(CanvasMutation::DuplicateNode {
                    id: id.clone(),
                }))
            }
            HitTarget::NodeDelete(id) => Some(CanvasAction::Apply(CanvasMutation::DeleteNode {
                id: id.clone(),
            })),
            HitTarget::Capability(id) => {
                let node = snapshot.project()?.node(id)?;
                let current = node.h3.as_ref()?.variant;
                let next = if current == H3Variant::Fl2va {
                    H3Variant::Ref2va
                } else {
                    H3Variant::Fl2va
                };
                Some(CanvasAction::Apply(CanvasMutation::ChangeCapability {
                    id: id.clone(),
                    variant: next,
                }))
            }
            HitTarget::Aspect(id) => {
                let node = snapshot.project()?.node(id)?;
                let current = node.h3.as_ref()?.aspect_ratio;
                Some(CanvasAction::Apply(CanvasMutation::SetAspect {
                    id: id.clone(),
                    aspect: next_aspect(current),
                }))
            }
            HitTarget::Resolution(id) => {
                let node = snapshot.project()?.node(id)?;
                let current = node.h3.as_ref()?.resolution;
                Some(CanvasAction::Apply(CanvasMutation::SetResolution {
                    id: id.clone(),
                    resolution: next_resolution(current),
                }))
            }
            HitTarget::Duration { node_id, track } => {
                let value = duration_at_x(pointer.0, *track);
                Some(CanvasAction::Apply(CanvasMutation::SetDuration {
                    id: node_id.clone(),
                    seconds: value,
                }))
            }
            HitTarget::RefClose { edge_id, .. } => {
                Some(CanvasAction::Apply(CanvasMutation::Disconnect {
                    edge_id: edge_id.clone(),
                }))
            }
            HitTarget::AddReference(id, _role) => {
                let node = snapshot.project()?.node(id)?;
                let position =
                    CanvasPosition::clamped(node.position.x - 320.0, node.position.y + 10.0);
                Some(CanvasAction::Apply(CanvasMutation::AddReference {
                    target: id.clone(),
                    x: position.x,
                    y: position.y,
                }))
            }
            HitTarget::ComposerText(id) => {
                let node = snapshot.project()?.node(id)?;
                let rect = composer_layout(snapshot, node).textarea;
                match node.kind {
                    GenerationNodeKind::Prompt => self.start_edit(
                        EditField::NodeText,
                        Some(id.clone()),
                        node.text.clone().unwrap_or_default(),
                        rect,
                    ),
                    GenerationNodeKind::H3Generate => self.start_edit(
                        EditField::NodePrompt,
                        Some(id.clone()),
                        node.prompt.clone().unwrap_or_default(),
                        rect,
                    ),
                    _ => Some(CanvasAction::Repaint),
                }
            }
            HitTarget::Submit(id) => {
                let node = snapshot.project()?.node(id)?;
                if node.working() {
                    node.job
                        .as_ref()
                        .map(|job| CanvasAction::Cancel(job.id.clone()))
                } else {
                    Some(CanvasAction::Submit(id.clone()))
                }
            }
            HitTarget::Advanced => {
                self.advanced = !self.advanced;
                Some(CanvasAction::Repaint)
            }
            HitTarget::AdvancedRandom(id) => {
                let seed = random_seed();
                Some(CanvasAction::Apply(CanvasMutation::SetSeed {
                    id: id.clone(),
                    seed,
                }))
            }
            HitTarget::AdvancedDone => {
                self.advanced = false;
                Some(CanvasAction::Repaint)
            }
            HitTarget::AddNode => {
                let x = 244.0;
                let y: f32 = 698.2f32.max(STAGE.1 + 48.0);
                self.menu = Some(MenuView {
                    x,
                    y,
                    position: CanvasPosition::clamped(
                        (x - STAGE.0 + 6.0) as f64,
                        (y - STAGE.1 + 60.0) as f64,
                    ),
                    source: None,
                });
                Some(CanvasAction::Repaint)
            }
            HitTarget::SelectMode => {
                self.hand = false;
                self.set_notice(T_SELECT_LIMIT, false);
                Some(CanvasAction::Repaint)
            }
            HitTarget::HandMode => {
                self.hand = true;
                Some(CanvasAction::Repaint)
            }
            HitTarget::ToggleLines => {
                self.show_edges = !self.show_edges;
                Some(CanvasAction::Repaint)
            }
            HitTarget::Undo | HitTarget::Redo => {
                self.set_notice(T_UNDO_LIMIT, false);
                Some(CanvasAction::Repaint)
            }
            HitTarget::Help => {
                self.set_notice(T_HELP, false);
                Some(CanvasAction::Repaint)
            }
            HitTarget::ZoomIn | HitTarget::ZoomOut | HitTarget::ZoomFit => {
                self.set_notice(T_ZOOM_LIMIT, false);
                Some(CanvasAction::Repaint)
            }
            HitTarget::NewProject => Some(CanvasAction::NewProject),
            HitTarget::OpenProject(id) => {
                if self.data.as_ref().map(|data| data.current.id.as_str()) == Some(id.as_str()) {
                    Some(CanvasAction::Repaint)
                } else {
                    Some(CanvasAction::OpenProject(id.clone()))
                }
            }
            HitTarget::ProjectName => {
                let data = self.data.as_ref()?;
                let rect = (150.0, 6.0, 820.0, 38.0);
                self.start_edit(
                    EditField::ProjectName,
                    None,
                    data.current.name.clone(),
                    rect,
                )
            }
            HitTarget::SaveButton => Some(CanvasAction::Save),
            HitTarget::MenuAdd(kind) => {
                let menu = self.menu.clone()?;
                self.menu = None;
                Some(CanvasAction::Apply(CanvasMutation::AddNode {
                    kind: *kind,
                    x: menu.position.x,
                    y: menu.position.y,
                    source: menu.source,
                }))
            }
            HitTarget::MenuClose => {
                self.menu = None;
                Some(CanvasAction::Repaint)
            }
            HitTarget::RefPicker => {
                self.set_notice(T_PICK_LIMIT, false);
                Some(CanvasAction::Repaint)
            }
            HitTarget::TreeNode(_) => Some(CanvasAction::Repaint),
        }
    }

    // -- 文本编辑 -------------------------------------------------------

    fn process_edit_events(&mut self, ui: &egui::Ui) -> (Option<CanvasAction>, bool) {
        if self.edit.is_none() {
            return (None, false);
        }
        let mut changed = false;
        let events = ui.input(|input| input.events.clone());
        for event in events {
            match event {
                egui::Event::Text(text) => {
                    if let Some(edit) = self.edit.as_mut() {
                        insert_text(
                            &mut edit.text,
                            &mut edit.caret,
                            &text,
                            max_chars(edit.field),
                        );
                        changed = true;
                    }
                }
                egui::Event::Paste(text) => {
                    if let Some(edit) = self.edit.as_mut() {
                        insert_text(
                            &mut edit.text,
                            &mut edit.caret,
                            &text,
                            max_chars(edit.field),
                        );
                        changed = true;
                    }
                }
                egui::Event::Key {
                    key, pressed: true, ..
                } => {
                    if let Some(edit) = self.edit.as_mut() {
                        match key {
                            egui::Key::Enter => return (self.commit_edit(), true),
                            egui::Key::Escape => return (self.cancel_edit(), true),
                            egui::Key::Backspace => backspace(&mut edit.text, &mut edit.caret),
                            egui::Key::Delete => delete_forward(&mut edit.text, &mut edit.caret),
                            egui::Key::ArrowLeft => {
                                edit.caret = prev_boundary(&edit.text, edit.caret)
                            }
                            egui::Key::ArrowRight => {
                                edit.caret = next_boundary(&edit.text, edit.caret)
                            }
                            egui::Key::Home => edit.caret = 0,
                            egui::Key::End => edit.caret = edit.text.len(),
                            _ => continue,
                        }
                        changed = true;
                    }
                }
                _ => {}
            }
        }
        (None, changed)
    }
}

/// 编辑字段的最大字符数（上游 `maxLength`）。
pub fn max_chars(field: EditField) -> usize {
    match field {
        EditField::ProjectName => 120,
        EditField::NodeText | EditField::NodePrompt => 12_000,
    }
}

fn insert_text(text: &mut String, caret: &mut usize, input: &str, max: usize) {
    let filtered: String = input.chars().filter(|ch| !ch.is_control()).collect();
    if filtered.is_empty() {
        return;
    }
    let room = max.saturating_sub(text.chars().count());
    if room == 0 {
        return;
    }
    let take: String = filtered.chars().take(room).collect();
    let index = (*caret).min(text.len());
    let index = floor_boundary(text, index);
    text.insert_str(index, &take);
    *caret = index + take.len();
}

fn floor_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn prev_boundary(text: &str, caret: usize) -> usize {
    let mut index = floor_boundary(text, caret);
    if index == 0 {
        return 0;
    }
    index -= 1;
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn next_boundary(text: &str, caret: usize) -> usize {
    let mut index = floor_boundary(text, caret);
    if index >= text.len() {
        return text.len();
    }
    index += 1;
    while index < text.len() && !text.is_char_boundary(index) {
        index += 1;
    }
    index
}

fn backspace(text: &mut String, caret: &mut usize) {
    let start = prev_boundary(text, *caret);
    let end = floor_boundary(text, *caret);
    if start < end {
        text.replace_range(start..end, "");
        *caret = start;
    }
}

fn delete_forward(text: &mut String, caret: &mut usize) {
    let start = floor_boundary(text, *caret);
    let end = next_boundary(text, start);
    if start < end {
        text.replace_range(start..end, "");
        *caret = start;
    }
}

// ---------------------------------------------------------------------------
// 命中目标（几何 = 绘制用的同一份）
// ---------------------------------------------------------------------------

/// 一个可点击目标。
#[derive(Debug, Clone, PartialEq)]
pub enum HitTarget {
    /// 舞台空白（选择/清除/双击添加）。
    Stage,
    /// 节点（单击选中、拖动移动）。
    Node(String),
    /// 连线。
    Edge(String),
    /// 节点工具条「变体」。
    NodeVariant(String),
    /// 节点工具条「删除」。
    NodeDelete(String),
    /// 节点右侧 +（拖出连线；单击打开「连接到新节点」）。
    SourceHandle(String),
    /// 节点左侧目标连接点。
    TargetHandle(String),
    /// 合成器能力选择。
    Capability(String),
    /// 合成器画幅选择。
    Aspect(String),
    /// 合成器分辨率选择。
    Resolution(String),
    /// 合成器时长滑轨。
    Duration {
        /// 生成节点 id。
        node_id: String,
        /// 滑轨屏幕矩形。
        track: (f32, f32, f32, f32),
    },
    /// 断开某条输入。
    RefClose {
        /// 生成节点 id。
        node_id: String,
        /// 连线 id。
        edge_id: String,
    },
    /// 添加参考/首帧/尾帧（`EdgeRole` 只用于诊断）。
    AddReference(String, Option<EdgeRole>),
    /// 合成器文本区。
    ComposerText(String),
    /// 提交/取消按钮。
    Submit(String),
    /// 「高级」按钮。
    Advanced,
    /// 高级面板「随机种子」。
    AdvancedRandom(String),
    /// 高级面板「完成」。
    AdvancedDone,
    /// 画布工具条「添加节点」。
    AddNode,
    /// 「选择与框选」。
    SelectMode,
    /// 「平移画布」。
    HandMode,
    /// 「显示连线」。
    ToggleLines,
    /// 「撤销」。
    Undo,
    /// 「重做」。
    Redo,
    /// 「帮助」。
    Help,
    /// 放大。
    ZoomIn,
    /// 缩小。
    ZoomOut,
    /// 适应全部节点。
    ZoomFit,
    /// 新建工程。
    NewProject,
    /// 打开工程。
    OpenProject(String),
    /// 顶栏工程名。
    ProjectName,
    /// 保存按钮/状态。
    SaveButton,
    /// 菜单项。
    MenuAdd(GenerationNodeKind),
    /// 关闭菜单。
    MenuClose,
    /// 参考节点的「选择素材」。
    RefPicker,
    /// 侧栏树（保留）。
    TreeNode(String),
}

impl HitTarget {
    /// 诊断名。
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Stage => "stage",
            Self::Node(_) => "node",
            Self::Edge(_) => "edge",
            Self::NodeVariant(_) => "node-variant",
            Self::NodeDelete(_) => "node-delete",
            Self::SourceHandle(_) => "source-handle",
            Self::TargetHandle(_) => "target-handle",
            Self::Capability(_) => "capability",
            Self::Aspect(_) => "aspect",
            Self::Resolution(_) => "resolution",
            Self::Duration { .. } => "duration",
            Self::RefClose { .. } => "ref-close",
            Self::AddReference(..) => "add-reference",
            Self::ComposerText(_) => "composer-text",
            Self::Submit(_) => "submit",
            Self::Advanced => "advanced",
            Self::AdvancedRandom(_) => "advanced-random",
            Self::AdvancedDone => "advanced-done",
            Self::AddNode => "add-node",
            Self::SelectMode => "select-mode",
            Self::HandMode => "hand-mode",
            Self::ToggleLines => "toggle-lines",
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::Help => "help",
            Self::ZoomIn => "zoom-in",
            Self::ZoomOut => "zoom-out",
            Self::ZoomFit => "zoom-fit",
            Self::NewProject => "new-project",
            Self::OpenProject(_) => "open-project",
            Self::ProjectName => "project-name",
            Self::SaveButton => "save",
            Self::MenuAdd(_) => "menu-add",
            Self::MenuClose => "menu-close",
            Self::RefPicker => "ref-picker",
            Self::TreeNode(_) => "tree-node",
        }
    }
}

// ---------------------------------------------------------------------------
// 几何（绘制与命中同一份）
// ---------------------------------------------------------------------------

/// 节点 body 的屏幕矩形。
pub fn node_body_rect(snapshot: &CanvasSnapshot, node: &NodeView) -> (f32, f32, f32, f32) {
    let (x0, _, x1, y1) = snapshot.node_rect(node);
    let body_h = node_body_height(node.kind);
    (
        x0,
        y1 - node_footer(node.kind) - body_h,
        x1,
        y1 - node_footer(node.kind),
    )
}

/// 一条连线的贝塞尔参数（React Flow `getBezierPath`）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeCurve {
    /// 源手柄中心（源节点右缘 + 13.2）。
    pub source: (f32, f32),
    /// 目标手柄中心（目标节点左缘 - 13.2）。
    pub target: (f32, f32),
    /// 第一控制点。
    pub c1: (f32, f32),
    /// 第二控制点。
    pub c2: (f32, f32),
}

/// 连线两端锚点与贝塞尔控制点。
pub fn edge_curve(snapshot: &CanvasSnapshot, source: &NodeView, target: &NodeView) -> EdgeCurve {
    let (_, sy0, sx1, _) = snapshot.node_rect(source);
    let (tx0, ty0, _, _) = snapshot.node_rect(target);
    let source_y = sy0 + HEADER_H + node_body_height(source.kind) / 2.0;
    let target_y = ty0 + HEADER_H + node_body_height(target.kind) / 2.0;
    let source_point = (sx1 + 13.2, source_y);
    let target_point = (tx0 - 13.2, target_y);
    let distance = target_point.0 - source_point.0;
    EdgeCurve {
        source: source_point,
        target: target_point,
        c1: (source_point.0 + control_offset(distance), source_point.1),
        c2: (target_point.0 - control_offset(distance), target_point.1),
    }
}

/// React Flow `getBezierPath` 的控制点偏移（`calculateControlOffset`）。
pub fn control_offset(distance: f32) -> f32 {
    if distance >= 0.0 {
        0.5 * distance
    } else {
        0.25 * 25.0 * (-distance).sqrt()
    }
}

/// 三次贝塞尔上的点。
#[allow(clippy::too_many_arguments)]
pub fn bezier_point(
    x0: f32,
    y0: f32,
    c1x: f32,
    c1y: f32,
    c2x: f32,
    c2y: f32,
    x1: f32,
    y1: f32,
    t: f32,
) -> (f32, f32) {
    let mt = 1.0 - t;
    let a = mt * mt * mt;
    let b = 3.0 * mt * mt * t;
    let cc = 3.0 * mt * t * t;
    let d = t * t * t;
    (
        a * x0 + b * c1x + cc * c2x + d * x1,
        a * y0 + b * c1y + cc * c2y + d * y1,
    )
}

/// 连线采样点（绘制/命中）。
pub fn edge_points(
    snapshot: &CanvasSnapshot,
    source: &NodeView,
    target: &NodeView,
) -> Vec<(f32, f32)> {
    let curve = edge_curve(snapshot, source, target);
    (0..=24)
        .map(|step| {
            bezier_point(
                curve.source.0,
                curve.source.1,
                curve.c1.0,
                curve.c1.1,
                curve.c2.0,
                curve.c2.1,
                curve.target.0,
                curve.target.1,
                step as f32 / 24.0,
            )
        })
        .collect()
}

/// 连线包围盒（命中区）。
pub fn edge_rect(
    snapshot: &CanvasSnapshot,
    source: &NodeView,
    target: &NodeView,
) -> (f32, f32, f32, f32) {
    let points = edge_points(snapshot, source, target);
    let mut x0 = f32::MAX;
    let mut y0 = f32::MAX;
    let mut x1 = f32::MIN;
    let mut y1 = f32::MIN;
    for (x, y) in points {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    (
        x0 - EDGE_HIT_HALF,
        y0 - EDGE_HIT_HALF,
        x1 + EDGE_HIT_HALF,
        y1 + EDGE_HIT_HALF,
    )
}

/// 连线拖动松手时的目标节点（生成/结果节点，取中心最近；`None` = 空白处）。
pub fn connect_target(
    snapshot: &CanvasSnapshot,
    source: &str,
    pointer: (f32, f32),
) -> Option<String> {
    let project = snapshot.project()?;
    let mut best: Option<(f32, String)> = None;
    for node in &project.nodes {
        if node.id == source {
            continue;
        }
        if !matches!(
            node.kind,
            GenerationNodeKind::H3Generate | GenerationNodeKind::Output
        ) {
            continue;
        }
        let (x0, y0, x1, y1) = snapshot.node_rect(node);
        let margin = 8.0;
        let inside = pointer.0 >= x0 - margin
            && pointer.0 <= x1 + margin
            && pointer.1 >= y0 - margin
            && pointer.1 <= y1 + margin;
        if !inside {
            continue;
        }
        let distance = ((x0 + x1) / 2.0 - pointer.0).abs() + ((y0 + y1) / 2.0 - pointer.1).abs();
        if best
            .as_ref()
            .map(|(best, _)| distance < *best)
            .unwrap_or(true)
        {
            best = Some((distance, node.id.clone()));
        }
    }
    best.map(|(_, id)| id)
}

/// 合成器各控件矩形（绘制与命中同一份）。
#[derive(Debug, Clone, PartialEq)]
pub struct ComposerLayout {
    /// 外框。
    pub rect: (f32, f32, f32, f32),
    /// 能力选择。
    pub capability: (f32, f32, f32, f32),
    /// 「高级」按钮。
    pub advanced: (f32, f32, f32, f32),
    /// 缩略图（每个 64×64）。
    pub refs: Vec<(f32, f32, f32, f32)>,
    /// 首帧/参考添加按钮。
    pub add_primary: (f32, f32, f32, f32),
    /// 尾帧添加按钮（ref2va 时与 `add_primary` 合并）。
    pub add_secondary: Option<(f32, f32, f32, f32)>,
    /// 文本区。
    pub textarea: (f32, f32, f32, f32),
    /// 画幅选择。
    pub aspect: (f32, f32, f32, f32),
    /// 分辨率选择。
    pub resolution: (f32, f32, f32, f32),
    /// 时长滑轨。
    pub duration: (f32, f32, f32, f32),
    /// 提交/取消按钮。
    pub submit: (f32, f32, f32, f32),
}

/// 合成器左边界的视口夹取（上游 `FloatingComposer`：`max(bounds.left+12, min(left, bounds.right-width-12))`）。
pub fn clamp_composer_left(left: f32, width: f32) -> f32 {
    let min = STAGE.0 + 12.0;
    let max = (STAGE.2 - 12.0 - width).max(min);
    left.clamp(min, max)
}

/// 合成器几何（只对生成/文字节点有意义）。
pub fn composer_layout(snapshot: &CanvasSnapshot, node: &NodeView) -> ComposerLayout {
    let (x0, _, x1, y1) = snapshot.node_rect(node);
    let center = (x0 + x1) / 2.0;
    let bottom = y1 + COMPOSER_GAP;
    match node.kind {
        GenerationNodeKind::H3Generate => {
            let left = clamp_composer_left(center - COMPOSER_W / 2.0, COMPOSER_W);
            let top = bottom;
            let right = left + COMPOSER_W;
            let mut refs = Vec::new();
            let ref_count = node.refs.len().min(5);
            for index in 0..ref_count {
                let rx = left + COMPOSER_PAD_X + 72.0 * index as f32;
                refs.push((rx, top + 54.8, rx + 64.0, top + 118.8));
            }
            let add_x = left + COMPOSER_PAD_X + 72.0 * ref_count as f32;
            let add_primary = (add_x, top + 54.8, add_x + 64.0, top + 118.8);
            let add_secondary = (add_x + 72.0, top + 54.8, add_x + 136.0, top + 118.8);
            ComposerLayout {
                rect: (left, top, right, top + COMPOSER_H),
                capability: (left + 66.0, top + 13.0, left + 210.0, top + 40.0),
                advanced: (left + 400.0, top + 12.0, right - 8.0, top + 40.0),
                refs,
                add_primary,
                add_secondary: Some(add_secondary),
                textarea: (
                    left + COMPOSER_PAD_X,
                    top + 138.8,
                    right - COMPOSER_PAD_X,
                    top + 222.8,
                ),
                aspect: (left + 205.0, top + 256.0, left + 285.0, top + 296.0),
                resolution: (left + 285.0, top + 256.0, left + 356.0, top + 296.0),
                duration: (left + 96.4, top + 304.0, left + 438.8, top + 322.0),
                submit: (
                    right - COMPOSER_PAD_X - SUBMIT_W,
                    top + 260.0,
                    right - COMPOSER_PAD_X,
                    top + 260.0 + SUBMIT_H,
                ),
            }
        }
        GenerationNodeKind::Prompt => {
            let left = clamp_composer_left(center - TEXT_COMPOSER_W / 2.0, TEXT_COMPOSER_W);
            let top = bottom;
            let right = left + TEXT_COMPOSER_W;
            ComposerLayout {
                rect: (left, top, right, top + TEXT_COMPOSER_H),
                capability: (left, top, left, top),
                advanced: (left, top, left, top),
                refs: Vec::new(),
                add_primary: (left, top, left, top),
                add_secondary: None,
                textarea: (left + 16.4, top + 44.0, right - 16.4, top + 120.0),
                aspect: (left, top, left, top),
                resolution: (left, top, left, top),
                duration: (left, top, left, top),
                submit: (left, top, left, top),
            }
        }
        _ => {
            let left = clamp_composer_left(center - REF_COMPOSER_W / 2.0, REF_COMPOSER_W);
            let top = bottom;
            let right = left + REF_COMPOSER_W;
            ComposerLayout {
                rect: (left, top, right, top + REF_COMPOSER_H),
                capability: (left, top, left, top),
                advanced: (left, top, left, top),
                refs: Vec::new(),
                add_primary: (right - 88.0, top + 8.0, right - 12.0, top + 32.0),
                add_secondary: None,
                textarea: (left, top, left, top),
                aspect: (left, top, left, top),
                resolution: (left, top, left, top),
                duration: (left, top, left, top),
                submit: (left, top, left, top),
            }
        }
    }
}

/// 下一个画幅（`h3Ratios` 顺序循环）。
pub fn next_aspect(current: AspectRatio) -> AspectRatio {
    match current {
        AspectRatio::Ratio21x9 => AspectRatio::Ratio16x9,
        AspectRatio::Ratio16x9 => AspectRatio::Ratio4x3,
        AspectRatio::Ratio4x3 => AspectRatio::Ratio1x1,
        AspectRatio::Ratio1x1 => AspectRatio::Ratio3x4,
        AspectRatio::Ratio3x4 => AspectRatio::Ratio9x16,
        AspectRatio::Ratio9x16 => AspectRatio::Ratio21x9,
    }
}

/// 下一个分辨率（`h3Resolutions` 顺序循环；自动 → 512p）。
pub fn next_resolution(current: Option<Resolution>) -> Option<Resolution> {
    match current {
        None => Some(Resolution::P512),
        Some(Resolution::P512) => Some(Resolution::P768),
        Some(Resolution::P768) => Some(Resolution::P1024),
        Some(Resolution::P1024) => None,
    }
}

/// 时长滑轨上某点的取值（4–15 秒；滑轨内 5px 滑块内缩）。
pub fn duration_at_x(x: f32, track: (f32, f32, f32, f32)) -> i64 {
    let (left, _, right, _) = track;
    let inner_left = left + 5.0;
    let inner_right = right - 5.0;
    let width = (inner_right - inner_left).max(1.0);
    let fraction = ((x - inner_left) / width).clamp(0.0, 1.0);
    let value = 4.0 + fraction * 11.0;
    value.round().clamp(4.0, 15.0) as i64
}

/// 时长对应的滑块中心 x。
pub fn duration_thumb_x(seconds: i64, track: (f32, f32, f32, f32)) -> f32 {
    let (left, _, right, _) = track;
    let inner_left = left + 5.0;
    let inner_right = right - 5.0;
    let fraction = ((seconds.clamp(4, 15) - 4) as f32) / 11.0;
    inner_left + fraction * (inner_right - inner_left)
}

fn random_seed() -> i64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos())
        .unwrap_or(0) as i64;
    let mixed = (nanos.wrapping_mul(1_103_515_245).wrapping_add(12_345)) & 0x7fff_ffff;
    mixed.max(1)
}

// ---------------------------------------------------------------------------
// 命中区列表（绘制/命中共用；顺序 = 注册顺序 = 叠放顺序）
// ---------------------------------------------------------------------------

/// 本帧全部可点击矩形（自下而上）。
pub fn hit_targets(snapshot: &CanvasSnapshot) -> Vec<(HitTarget, (f32, f32, f32, f32))> {
    let mut hits: Vec<(HitTarget, (f32, f32, f32, f32))> = Vec::new();
    // 顶栏 / 侧栏（不在舞台内）。
    hits.push((HitTarget::ProjectName, (150.0, 6.0, 820.0, 38.0)));
    hits.push((HitTarget::SaveButton, (382.0, 6.0, 520.0, 38.0)));
    hits.push((HitTarget::NewProject, (178.0, 290.0, 206.0, 314.0)));
    if let Some(data) = &snapshot.data {
        let max_rows = ((PROJECT_ROW_BOTTOM - PROJECT_ROW_TOP) / PROJECT_ROW_H) as usize;
        for (index, project) in data.projects.iter().take(max_rows).enumerate() {
            let top = PROJECT_ROW_TOP + index as f32 * PROJECT_ROW_H;
            hits.push((
                HitTarget::OpenProject(project.id.clone()),
                (9.0, top, 214.2, top + PROJECT_ROW_H),
            ));
        }
    }
    // 画布内浮层工具条（在舞台之上）。
    hits.push((HitTarget::AddNode, (247.8, 928.2, 275.8, 956.2)));
    hits.push((HitTarget::SelectMode, (286.8, 928.2, 314.8, 956.2)));
    hits.push((HitTarget::HandMode, (316.8, 928.2, 344.8, 956.2)));
    hits.push((HitTarget::Undo, (355.8, 928.2, 383.8, 956.2)));
    hits.push((HitTarget::Redo, (385.8, 928.2, 413.8, 956.2)));
    hits.push((HitTarget::ToggleLines, (415.8, 928.2, 443.8, 956.2)));
    hits.push((HitTarget::Help, (454.8, 928.2, 482.8, 956.2)));
    hits.push((HitTarget::ZoomOut, (1446.2, 929.2, 1474.2, 957.2)));
    hits.push((HitTarget::ZoomIn, (1514.2, 929.2, 1542.2, 957.2)));
    hits.push((HitTarget::ZoomFit, (1553.2, 929.2, 1581.2, 957.2)));
    // 舞台：整块空白（节点/合成器随后注册 → 盖在它上面）。
    hits.push((HitTarget::Stage, STAGE));
    // 连线。
    if snapshot.show_edges {
        if let Some(project) = snapshot.project() {
            for edge in &project.edges {
                if let (Some(source), Some(target)) =
                    (project.node(&edge.source), project.node(&edge.target))
                {
                    hits.push((
                        HitTarget::Edge(edge.id.clone()),
                        edge_rect(snapshot, source, target),
                    ));
                }
            }
            // 节点 + 连接柄（右侧 + 拖线；左侧目标点）。
            for node in &project.nodes {
                let (x0, y0, x1, _) = snapshot.node_rect(node);
                let center_y = y0 + HEADER_H + node_body_height(node.kind) / 2.0;
                hits.push((HitTarget::Node(node.id.clone()), snapshot.node_rect(node)));
                hits.push((
                    HitTarget::SourceHandle(node.id.clone()),
                    (x1 + 6.2, center_y - 7.0, x1 + 20.2, center_y + 7.0),
                ));
                if matches!(
                    node.kind,
                    GenerationNodeKind::H3Generate | GenerationNodeKind::Output
                ) {
                    hits.push((
                        HitTarget::TargetHandle(node.id.clone()),
                        (x0 - 17.7, center_y - 4.5, x0 - 8.7, center_y + 4.5),
                    ));
                }
            }
        }
    } else if let Some(project) = snapshot.project() {
        for node in &project.nodes {
            let (x0, y0, x1, _) = snapshot.node_rect(node);
            let center_y = y0 + HEADER_H + node_body_height(node.kind) / 2.0;
            hits.push((HitTarget::Node(node.id.clone()), snapshot.node_rect(node)));
            hits.push((
                HitTarget::SourceHandle(node.id.clone()),
                (x1 + 6.2, center_y - 7.0, x1 + 20.2, center_y + 7.0),
            ));
            if matches!(
                node.kind,
                GenerationNodeKind::H3Generate | GenerationNodeKind::Output
            ) {
                hits.push((
                    HitTarget::TargetHandle(node.id.clone()),
                    (x0 - 17.7, center_y - 4.5, x0 - 8.7, center_y + 4.5),
                ));
            }
        }
    }
    // 选中节点的工具条 + 合成器。
    if let Some(node) = snapshot.single_selected() {
        let (x0, y0, x1, _) = snapshot.node_rect(node);
        let center = (x0 + x1) / 2.0;
        let toolbar_top = y0 - NODE_TOOLBAR_GAP - NODE_TOOLBAR_H;
        let toolbar_left = center - 44.4;
        hits.push((
            HitTarget::NodeVariant(node.id.clone()),
            (
                toolbar_left + 4.0,
                toolbar_top + 3.0,
                toolbar_left + 54.0,
                toolbar_top + NODE_TOOLBAR_H - 3.0,
            ),
        ));
        hits.push((
            HitTarget::NodeDelete(node.id.clone()),
            (
                toolbar_left + 56.0,
                toolbar_top + 3.0,
                toolbar_left + 84.8,
                toolbar_top + NODE_TOOLBAR_H - 3.0,
            ),
        ));
        let layout = composer_layout(snapshot, node);
        match node.kind {
            GenerationNodeKind::H3Generate => {
                hits.push((HitTarget::Capability(node.id.clone()), layout.capability));
                hits.push((HitTarget::Advanced, layout.advanced));
                for (index, rect) in layout.refs.iter().enumerate() {
                    let close = (rect.2 - 20.0, rect.1 + 2.0, rect.2 - 2.0, rect.1 + 22.0);
                    if let Some(reference) = node.refs.get(index) {
                        // 缩略图先注册（选中素材预览不在本增量），关闭按钮盖在上面。
                        hits.push((HitTarget::ComposerText(node.id.clone()), *rect));
                        hits.push((
                            HitTarget::RefClose {
                                node_id: node.id.clone(),
                                edge_id: reference.edge_id.clone(),
                            },
                            close,
                        ));
                    }
                }
                if let Some(secondary) = layout.add_secondary {
                    let first_role =
                        if node.h3.as_ref().map(|h3| h3.variant) == Some(H3Variant::Ref2va) {
                            None
                        } else {
                            Some(EdgeRole::FirstFrame)
                        };
                    hits.push((
                        HitTarget::AddReference(node.id.clone(), first_role),
                        layout.add_primary,
                    ));
                    if first_role.is_some() {
                        hits.push((
                            HitTarget::AddReference(node.id.clone(), Some(EdgeRole::LastFrame)),
                            secondary,
                        ));
                    }
                }
                hits.push((HitTarget::ComposerText(node.id.clone()), layout.textarea));
                hits.push((HitTarget::Aspect(node.id.clone()), layout.aspect));
                hits.push((HitTarget::Resolution(node.id.clone()), layout.resolution));
                hits.push((
                    HitTarget::Duration {
                        node_id: node.id.clone(),
                        track: layout.duration,
                    },
                    layout.duration,
                ));
                hits.push((HitTarget::Submit(node.id.clone()), layout.submit));
                if snapshot.advanced {
                    let left = layout.rect.0;
                    let top = layout.rect.1 - ADVANCED_H - 8.0;
                    hits.push((
                        HitTarget::AdvancedRandom(node.id.clone()),
                        (left + 12.0, top + 56.0, left + 112.0, top + 86.0),
                    ));
                    hits.push((
                        HitTarget::AdvancedDone,
                        (
                            left + ADVANCED_W - 76.0,
                            top + 56.0,
                            left + ADVANCED_W - 12.0,
                            top + 86.0,
                        ),
                    ));
                }
            }
            GenerationNodeKind::Prompt => {
                hits.push((HitTarget::ComposerText(node.id.clone()), layout.textarea));
            }
            _ => {
                hits.push((HitTarget::RefPicker, layout.add_primary));
            }
        }
    }
    // 添加节点菜单（最上层）。
    if let Some(menu) = &snapshot.menu {
        let kinds: &[GenerationNodeKind] = if menu.source.is_some() {
            &[GenerationNodeKind::H3Generate]
        } else {
            &[
                GenerationNodeKind::H3Generate,
                GenerationNodeKind::Prompt,
                GenerationNodeKind::ImageReference,
                GenerationNodeKind::VideoReference,
                GenerationNodeKind::AudioReference,
            ]
        };
        hits.push((
            HitTarget::MenuClose,
            (
                menu.x + MENU_W - 26.0,
                menu.y + 4.0,
                menu.x + MENU_W - 6.0,
                menu.y + 24.0,
            ),
        ));
        for (index, kind) in kinds.iter().enumerate() {
            let top = menu.y + MENU_HEADER_H + MENU_PAD + MENU_ITEM_H * index as f32;
            hits.push((
                HitTarget::MenuAdd(*kind),
                (
                    menu.x + MENU_PAD,
                    top,
                    menu.x + MENU_W - MENU_PAD,
                    top + MENU_ITEM_H,
                ),
            ));
        }
    }
    hits
}

// ---------------------------------------------------------------------------
// 绘制
// ---------------------------------------------------------------------------

/// 把「静态创作画布 + 真实工程覆盖层」画进整窗（Skia 绝对 CSS 坐标）。
pub fn draw(p: &mut Painter, snapshot: &CanvasSnapshot) {
    // 静态基线：与 `--skia-screen creation-canvas` 完全同一份绘制（空闲态到此为止）。
    crate::creation_canvas::draw(p);
    if snapshot.data.is_none() {
        draw_notice(p, snapshot);
        return;
    }
    if snapshot.is_default_view() {
        return;
    }
    // 清掉舞台里的静态节点/合成器，保留浮层工具条与外壳。
    draw_stage(p);
    draw_toolbars(p);
    p.save();
    p.clip_rect(RectF::ltrb(STAGE.0, STAGE.1, STAGE.2, STAGE.3));
    draw_edges(p, snapshot);
    if let Some(project) = snapshot.project() {
        for node in &project.nodes {
            draw_node(p, snapshot, node, project);
        }
    }
    if let Some(node) = snapshot.single_selected() {
        draw_node_toolbar(p, snapshot, node);
        match node.kind {
            GenerationNodeKind::H3Generate => draw_composer(p, snapshot, node),
            GenerationNodeKind::Prompt => draw_text_composer(p, snapshot, node),
            _ => draw_ref_composer(p, snapshot, node),
        }
    }
    if snapshot.advanced {
        if let Some(node) = snapshot.single_selected() {
            draw_advanced(p, snapshot, node);
        }
    }
    draw_connect_drag(p, snapshot);
    if snapshot.menu.is_some() {
        draw_menu(p, snapshot);
    }
    if let Some(edit) = &snapshot.edit {
        if edit.field != EditField::ProjectName {
            if snapshot.single_selected().is_some() {
                draw_inline_caret(p, snapshot, edit);
            }
        }
    }
    p.restore();
    draw_shell_overrides(p, snapshot);
    draw_notice(p, snapshot);
}

/// 文本区内的光标（按换行后的行/列定位；几何与对应合成器一致）。
fn draw_inline_caret(p: &mut Painter, snapshot: &CanvasSnapshot, edit: &EditView) {
    let Some(node) = snapshot.single_selected() else {
        return;
    };
    let layout = composer_layout(snapshot, node);
    if edit.field == EditField::NodePrompt {
        draw_caret_at(
            p,
            edit,
            layout.textarea.0,
            layout.textarea.1,
            22.1,
            13.0,
            layout.textarea.2 - layout.textarea.0,
        );
    } else if edit.field == EditField::NodeText {
        draw_caret_at(
            p,
            edit,
            layout.textarea.0,
            layout.textarea.1,
            23.4,
            13.0,
            layout.textarea.2 - layout.textarea.0,
        );
    }
}

/// 1 物理像素横线（画布内）。
fn hair_h(p: &mut Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    p.fill_rect(RectF::ltrb(x0, y, x1, y + HAIR), color);
}

/// 1 物理像素竖线（画布内）。
fn hair_v(p: &mut Painter, y0: f32, y1: f32, x: f32, color: Color32) {
    p.fill_rect(RectF::ltrb(x, y0, x + HAIR, y1), color);
}

/// 行盒顶 → 基线。
fn txt(
    p: &mut Painter,
    x: f32,
    line_top: f32,
    line_height: f32,
    s: &str,
    size: f32,
    weight: Weight,
    color: Color32,
) {
    if s.is_empty() {
        return;
    }
    p.text(
        x,
        baseline(line_top, line_height, size),
        s,
        size,
        weight,
        color,
    );
}

/// 单行截断（超出加省略号）。
fn fit_text(p: &Painter, text: &str, max_w: f32, size: f32, weight: Weight) -> String {
    if p.measure(text, size, weight) <= max_w {
        return text.to_string();
    }
    let ellipsis = "…";
    let ellipsis_w = p.measure(ellipsis, size, weight);
    let mut out = String::new();
    let mut width = 0.0;
    for ch in text.chars() {
        let mut buf = [0u8; 4];
        let piece = ch.encode_utf8(&mut buf);
        let advance = p.measure(piece, size, weight);
        if width + advance + ellipsis_w > max_w {
            break;
        }
        out.push(ch);
        width += advance;
    }
    out.push_str(ellipsis);
    out
}

/// 简单换行（按字符测宽；保留显式换行）。
fn wrap_lines(
    p: &Painter,
    text: &str,
    max_w: f32,
    size: f32,
    weight: Weight,
    max_lines: usize,
) -> Vec<String> {
    let mut lines = Vec::new();
    for raw in text.split('\n') {
        let mut line = String::new();
        let mut width = 0.0;
        for ch in raw.chars() {
            let mut buf = [0u8; 4];
            let piece = ch.encode_utf8(&mut buf);
            let advance = p.measure(piece, size, weight);
            if width + advance > max_w && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                width = 0.0;
                if lines.len() >= max_lines {
                    return lines;
                }
            }
            line.push(ch);
            width += advance;
        }
        lines.push(line);
        if lines.len() >= max_lines {
            return lines;
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// 连线（React Flow 贝塞尔；选中节点的入边是粉色）。
fn draw_edges(p: &mut Painter, snapshot: &CanvasSnapshot) {
    if !snapshot.show_edges {
        return;
    }
    let Some(project) = snapshot.project() else {
        return;
    };
    for edge in &project.edges {
        let (Some(source), Some(target)) = (project.node(&edge.source), project.node(&edge.target))
        else {
            continue;
        };
        let points = edge_points(snapshot, source, target);
        if points.len() < 2 {
            continue;
        }
        let pink = snapshot.is_selected(&edge.target)
            || snapshot.selected_edge.as_deref() == Some(edge.id.as_str());
        let color = if pink {
            c::GENERATION_HANDLE
        } else {
            c::GENERATION_EDGE
        };
        let width = if snapshot.selected_edge.as_deref() == Some(edge.id.as_str()) {
            2.0
        } else {
            1.0
        };
        p.stroke_polyline(&points, width, color);
    }
}

/// 一个节点（header + body + footer + 连接柄）。
fn draw_node(p: &mut Painter, snapshot: &CanvasSnapshot, node: &NodeView, _project: &ProjectView) {
    let (x0, y0, x1, _) = snapshot.node_rect(node);
    let selected = snapshot.is_selected(&node.id);
    let (w, _) = node_size(node.kind);
    let body_h = node_body_height(node.kind);
    let footer = node_footer(node.kind);
    let body_top = y0 + HEADER_H;
    let body_bottom = body_top + body_h;
    let border = if selected {
        c::GENERATION_HANDLE
    } else {
        c::LINE
    };
    let header_color = if selected { c::TEXT } else { c::TEXT_SECONDARY };

    // header：图标 + 标题（左对齐，超出省略）。
    let icon = node_icon(node.kind);
    p.icon(icon, x0, y0 + 7.5, 13.0, header_color);
    let title = fit_text(p, &node.title, w - 19.0 - 6.0, 12.0, Weight::Medium);
    txt(
        p,
        x0 + 19.0,
        y0 + 5.0,
        18.0,
        &title,
        12.0,
        Weight::Medium,
        header_color,
    );

    // body：填充 + 1px 边框（内填充同色，避免 AA 缝隙）。
    let body = RectF::ltrb(x0, body_top, x1, body_bottom);
    p.fill_rect(
        RectF::ltrb(x0 + HAIR, body_top + HAIR, x1 - HAIR, body_bottom - HAIR),
        c::GENERATION_NODE,
    );
    p.stroke_rect(body, HAIR, border);

    // body 内容。
    let center_x = (x0 + x1) / 2.0;
    let body_center = (body_top + body_bottom) / 2.0;
    match node.kind {
        GenerationNodeKind::Prompt => {
            let text = node.text.clone().unwrap_or_default();
            let lines = if text.trim().is_empty() {
                vec![T_TEXT_EMPTY.to_string()]
            } else {
                wrap_lines(p, &text, w - 28.0, 12.0, Weight::Regular, 4)
            };
            let color = if text.trim().is_empty() {
                c::TEXT_FAINT
            } else {
                c::TEXT
            };
            for (index, line) in lines.iter().enumerate() {
                txt(
                    p,
                    x0 + 14.8,
                    body_top + 13.8 + 22.2 * index as f32,
                    22.2,
                    line,
                    12.0,
                    Weight::Regular,
                    color,
                );
            }
        }
        GenerationNodeKind::ImageReference
        | GenerationNodeKind::VideoReference
        | GenerationNodeKind::AudioReference => {
            let label = if node.has_asset {
                T_LOCAL_ASSET
            } else {
                T_PICK_LOCAL
            };
            draw_empty_media(p, icon, center_x, body_center, label, c::TEXT_FAINT);
        }
        GenerationNodeKind::H3Generate | GenerationNodeKind::Output => {
            let label = if let Some(job) = node.job.as_ref() {
                if node.working() {
                    String::new()
                } else if job.state == crate::logic::generation::job::GenerationJobState::Failed {
                    T_OUTPUT_FAILED.to_string()
                } else {
                    T_EMPTY.to_string()
                }
            } else if node.result.is_some() {
                T_OUTPUT_READY.to_string()
            } else {
                T_EMPTY.to_string()
            };
            if node.working() {
                if let Some(job) = node.job.as_ref() {
                    let status = format!("{}% · {}", job.percent, job.stage);
                    let status = fit_text(p, &status, w - 24.0, 11.0, Weight::Regular);
                    p.text_centered(
                        center_x,
                        baseline(body_center - 8.25, 16.5, 11.0),
                        &status,
                        11.0,
                        Weight::Regular,
                        c::TEXT_FAINT,
                    );
                    // 进度条（body 底部 3px，`--field` 轨道 + `--pink` 进度）。
                    let progress = (job.percent as f32 / 100.0).clamp(0.0, 1.0);
                    p.fill_rect(
                        RectF::ltrb(x0 + HAIR, body_bottom - 3.0, x1 - HAIR, body_bottom - HAIR),
                        c::FIELD,
                    );
                    if progress > 0.0 {
                        p.fill_rect(
                            RectF::ltrb(
                                x0 + HAIR,
                                body_bottom - 3.0,
                                x0 + HAIR + (w - 2.0 * HAIR) * progress,
                                body_bottom - HAIR,
                            ),
                            c::PINK,
                        );
                    }
                }
            } else {
                let icon = if node.kind == GenerationNodeKind::H3Generate {
                    "Film"
                } else {
                    "Video"
                };
                draw_empty_media(p, icon, center_x, body_center, &label, c::TEXT_FAINT);
            }
        }
    }

    // footer：状态 + 参考数量。
    if footer > 0.0 {
        let footer_top = body_bottom;
        let status = match node.job.as_ref() {
            Some(job) if node.working() => format!("{}% · {}", job.percent, job.stage),
            Some(job) if job.state == crate::logic::generation::job::GenerationJobState::Failed => {
                T_OUTPUT_FAILED.to_string()
            }
            _ => String::new(),
        };
        let status = fit_text(p, &status, w - 80.0, 11.0, Weight::Regular);
        txt(
            p,
            x0 + 0.4,
            footer_top + 3.75,
            16.5,
            &status,
            11.0,
            Weight::Regular,
            if status.is_empty() {
                c::TEXT_FAINT
            } else {
                c::TEXT_FAINT
            },
        );
        if node.kind == GenerationNodeKind::H3Generate && !node.refs.is_empty() {
            let references = format!("{} 个参考", node.refs.len());
            p.text_right(
                x1 - 0.2,
                baseline(footer_top + 3.75, 16.5, 11.0),
                &references,
                11.0,
                Weight::Regular,
                c::TEXT_FAINT,
            );
        }
    }

    // 选中补角（body 右下 5×5 + 1px 边框）。
    if selected {
        let corner = RectF::ltrb(x1 - 4.6, body_bottom - 4.6, x1 + 2.2, body_bottom + 2.2);
        p.fill_rect(
            RectF::ltrb(
                corner.x + HAIR,
                corner.y + HAIR,
                corner.right() - HAIR,
                corner.bottom() - HAIR,
            ),
            c::GENERATION_NODE,
        );
        p.stroke_rect(corner, HAIR, c::GENERATION_HANDLE);
    }

    // 连接柄：左目标点（生成/输出）+ 右加号（除结果节点外都有；静态结果节点也有）。
    if matches!(
        node.kind,
        GenerationNodeKind::H3Generate | GenerationNodeKind::Output
    ) {
        let cy = body_center;
        let icon_box = RectF::ltrb(x0 - 17.7, cy - 4.5, x0 - 8.7, cy + 4.5);
        p.fill_rect(
            RectF::ltrb(
                icon_box.x + HAIR,
                icon_box.y + HAIR,
                icon_box.right() - HAIR,
                icon_box.bottom() - HAIR,
            ),
            c::GENERATION_CANVAS,
        );
        p.stroke_rect(icon_box, HAIR, c::GENERATION_EDGE);
    }
    let plus = RectF::ltrb(x1 + 6.2, body_center - 7.0, x1 + 20.2, body_center + 7.0);
    p.fill_rect(
        RectF::ltrb(
            plus.x + HAIR,
            plus.y + HAIR,
            plus.right() - HAIR,
            plus.bottom() - HAIR,
        ),
        c::GENERATION_CANVAS,
    );
    p.stroke_rect(plus, HAIR, c::GENERATION_EDGE);
    p.icon("Plus", plus.x + 0.8, plus.y + 0.8, 12.4, c::TEXT_MUTED);
}

/// 空态媒体块：居中 22px 图标 + 11px 标签。
fn draw_empty_media(
    p: &mut Painter,
    icon: &str,
    center_x: f32,
    body_center: f32,
    label: &str,
    color: Color32,
) {
    p.icon_stroked(icon, center_x - 11.0, body_center - 23.25, 22.0, 1.2, color);
    if !label.is_empty() {
        p.text_centered(
            center_x,
            baseline(body_center + 6.75, 16.5, 11.0),
            label,
            11.0,
            Weight::Regular,
            color,
        );
    }
}

/// 连线拖动中的临时线（从源节点右侧 + 到指针）。
fn draw_connect_drag(p: &mut Painter, snapshot: &CanvasSnapshot) {
    let Some(drag) = snapshot.connect_drag.as_ref() else {
        return;
    };
    let Some(project) = snapshot.project() else {
        return;
    };
    let Some(source) = project.node(&drag.source) else {
        return;
    };
    let (_, y0, x1, _) = snapshot.node_rect(source);
    let sy = y0 + HEADER_H + node_body_height(source.kind) / 2.0;
    p.line(
        x1 + 13.2,
        sy,
        drag.pointer.0,
        drag.pointer.1,
        1.25,
        c::GENERATION_HANDLE,
    );
}

/// 选中节点的浮动工具条（变体 / 删除）。
fn draw_node_toolbar(p: &mut Painter, snapshot: &CanvasSnapshot, node: &NodeView) {
    let (x0, y0, x1, _) = snapshot.node_rect(node);
    let center = (x0 + x1) / 2.0;
    let top = y0 - NODE_TOOLBAR_GAP - NODE_TOOLBAR_H;
    let left = center - 44.4;
    let rect = RectF::ltrb(left, top, left + 88.8, top + NODE_TOOLBAR_H);
    p.fill_rect(
        RectF::ltrb(
            rect.x + HAIR,
            rect.y + HAIR,
            rect.right() - HAIR,
            rect.bottom() - HAIR,
        ),
        c::PANEL,
    );
    p.stroke_rect(rect, HAIR, c::LINE);
    p.icon("CopyPlus", left + 10.4, top + 9.4, 13.0, c::TEXT);
    txt(
        p,
        left + 28.4,
        top + 7.65,
        16.5,
        T_VARIANT,
        11.0,
        Weight::Regular,
        c::TEXT,
    );
    p.icon("Trash2", left + 65.4, top + 9.4, 13.0, c::TEXT);
}

/// 生成节点合成器（480×342.4）。
fn draw_composer(p: &mut Painter, snapshot: &CanvasSnapshot, node: &NodeView) {
    let layout = composer_layout(snapshot, node);
    let (left, top, right, bottom) = layout.rect;
    // 外框。
    p.fill_rect(
        RectF::ltrb(left + HAIR, top + HAIR, right - HAIR, bottom - HAIR),
        c::PANEL,
    );
    p.stroke_rect(RectF::ltrb(left, top, right, bottom), HAIR, c::LINE_STRONG);

    // header。
    txt(
        p,
        left + 16.4,
        top + 19.8,
        18.0,
        T_VIDEO_GEN,
        12.0,
        Weight::Medium,
        c::TEXT,
    );
    hair_v(p, top + 14.8, top + 42.8, left + 71.4, c::LINE_STRONG);
    let capability = node
        .h3
        .as_ref()
        .map(|h3| h3.capability_label.clone())
        .unwrap_or_else(|| "首尾帧".to_string());
    txt(
        p,
        left + 87.0,
        top + 19.8,
        18.0,
        &capability,
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    let chevron_x = left + 87.0 + p.measure(&capability, 12.0, Weight::Regular) + 6.0;
    p.icon("ChevronDown", chevron_x, top + 22.8, 12.0, c::TEXT_MUTED);
    p.icon(
        "SlidersHorizontal",
        left + 418.0,
        top + 21.8,
        14.0,
        c::TEXT_SECONDARY,
    );
    txt(
        p,
        left + 438.0,
        top + 20.55,
        16.5,
        "高级",
        11.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );

    // 引用缩略图 + 添加入口。
    for (index, rect) in layout.refs.iter().enumerate() {
        let thumbnail = RectF::ltrb(rect.0, rect.1, rect.2, rect.3);
        p.fill_rect(
            RectF::ltrb(
                thumbnail.x + HAIR,
                thumbnail.y + HAIR,
                thumbnail.right() - HAIR,
                thumbnail.bottom() - HAIR,
            ),
            c::FIELD,
        );
        p.stroke_rect(thumbnail, HAIR, c::LINE);
        let reference = node.refs.get(index);
        let icon = reference
            .map(|reference| node_icon(reference.kind))
            .unwrap_or("Type");
        p.icon(icon, rect.0 + 22.0, rect.1 + 15.0, 20.0, c::TEXT_MUTED);
        // 标签底板 + 文字。
        p.fill_rect(
            RectF::ltrb(rect.0 + 3.8, rect.3 - 21.8, rect.2 - 3.8, rect.3 - 3.8),
            c::PANEL,
        );
        let label = reference
            .map(|reference| reference.label.as_str())
            .unwrap_or("");
        txt(
            p,
            rect.0 + 6.8,
            rect.3 - 20.8,
            16.0,
            label,
            11.0,
            Weight::Regular,
            c::TEXT,
        );
        // 关闭按钮。
        p.fill_rrect(
            RectF::ltrb(rect.2 - 20.0, rect.1 + 2.0, rect.2 - 2.0, rect.1 + 20.0),
            Corners::all(8.0),
            c::PANEL,
        );
        p.icon("X", rect.2 - 16.4, rect.1 + 5.6, 12.0, c::TEXT_SECONDARY);
    }
    let variant = node
        .h3
        .as_ref()
        .map(|h3| h3.variant)
        .unwrap_or(H3Variant::Fl2va);
    let add_buttons: Vec<(&str, (f32, f32, f32, f32))> = if variant == H3Variant::Ref2va {
        vec![(T_ADD_REFERENCE, layout.add_primary)]
    } else {
        let mut buttons = vec![(T_FIRST_FRAME, layout.add_primary)];
        if let Some(secondary) = layout.add_secondary {
            buttons.push((T_LAST_FRAME, secondary));
        }
        buttons
    };
    for (label, rect) in add_buttons {
        draw_dashed_button(p, rect);
        p.icon("Plus", rect.0 + 25.5, rect.1 + 15.0, 13.0, c::TEXT_MUTED);
        p.text_centered(
            (rect.0 + rect.2) / 2.0,
            baseline(rect.1 + 33.0, 16.5, 11.0),
            label,
            11.0,
            Weight::Regular,
            c::TEXT_MUTED,
        );
    }
    if node.refs.is_empty() {
        txt(
            p,
            left + 16.4,
            top + 61.0,
            16.5,
            T_REFERENCE_EMPTY,
            11.0,
            Weight::Regular,
            c::TEXT_FAINT,
        );
    }

    // 文本区（描述/占位）+ 光标。
    let textarea = layout.textarea;
    let prompt = node.prompt.clone().unwrap_or_default();
    let (content, color) = if prompt.trim().is_empty() {
        let placeholder = if variant == H3Variant::Ref2va {
            T_PROMPT_EMPTY_FULL
        } else {
            T_PROMPT_EMPTY
        };
        (placeholder.to_string(), c::TEXT_FAINT)
    } else {
        (prompt.clone(), c::TEXT)
    };
    let lines = wrap_lines(
        p,
        &content,
        textarea.2 - textarea.0,
        13.0,
        Weight::Regular,
        3,
    );
    for (index, line) in lines.iter().enumerate() {
        txt(
            p,
            textarea.0,
            textarea.1 + 22.1 * index as f32,
            22.1,
            line,
            13.0,
            Weight::Regular,
            color,
        );
    }

    // 提示行（上游 `composer-hint`）。
    let hint = match (node.working(), node.input_hint.as_deref()) {
        (true, _) => node
            .job
            .as_ref()
            .map(|job| format!("{} · 本次输入已锁定", job.stage))
            .unwrap_or_else(|| "正在提交 · 本次输入已锁定".to_string()),
        (false, Some(hint)) => hint.to_string(),
        (false, None) => String::new(),
    };
    let hint = fit_text(p, &hint, right - left - 32.8, 11.0, Weight::Regular);
    txt(
        p,
        left + 16.4,
        top + 224.8,
        18.0,
        &hint,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // 底栏：上边框 + 参数行。
    hair_h(p, left + 16.4, right - 16.4, top + 250.8, c::LINE);
    p.icon("Cpu", left + 21.2, top + 268.6, 14.0, c::TEXT_MUTED);
    txt(
        p,
        left + 39.2,
        top + 266.6,
        18.0,
        "MiniMax H3",
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    p.icon(
        "ChevronDown",
        left + 182.3,
        top + 269.6,
        12.0,
        c::TEXT_MUTED,
    );
    hair_v(p, top + 259.6, top + 291.6, left + 205.087, c::LINE);
    p.icon("Ratio", left + 216.7, top + 268.6, 14.0, c::TEXT_MUTED);
    let aspect = node
        .h3
        .as_ref()
        .map(|h3| h3.aspect_ratio.as_str())
        .unwrap_or("16:9");
    txt(
        p,
        left + 234.7,
        top + 266.6,
        18.0,
        aspect,
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    let aspect_end = left + 234.7 + p.measure(aspect, 12.0, Weight::Regular);
    p.icon(
        "ChevronDown",
        aspect_end + 8.0,
        top + 269.6,
        12.0,
        c::TEXT_MUTED,
    );
    let separator = (aspect_end + 22.0).max(left + 284.8);
    hair_v(p, top + 259.6, top + 291.6, separator, c::LINE);
    p.icon("Scan", separator + 11.6, top + 268.6, 14.0, c::TEXT_MUTED);
    let resolution = node
        .h3
        .as_ref()
        .and_then(|h3| h3.resolution)
        .map(|resolution| resolution.as_str().to_uppercase())
        .unwrap_or_else(|| "自动".to_string());
    txt(
        p,
        separator + 29.6,
        top + 266.6,
        18.0,
        &resolution,
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    let resolution_end = separator + 29.6 + p.measure(&resolution, 12.0, Weight::Regular);
    p.icon(
        "ChevronDown",
        resolution_end + 8.0,
        top + 269.6,
        12.0,
        c::TEXT_MUTED,
    );

    // 提交 / 取消按钮。
    let submit = layout.submit;
    p.fill_rrect(
        RectF::ltrb(submit.0, submit.1, submit.2, submit.3),
        Corners::all(8.0),
        c::PRIMARY_BG,
    );
    let label = match node.job.as_ref().filter(|job| job.state.is_active()) {
        Some(job) if job.state == crate::logic::generation::job::GenerationJobState::Cancelling => {
            T_CANCELLING
        }
        Some(_) => T_CANCEL,
        None => node
            .h3
            .as_ref()
            .map(|h3| h3.submit_label.as_str())
            .unwrap_or("准备模型"),
    };
    p.icon(
        "Settings2",
        submit.0 + 10.6,
        submit.1 + 8.6,
        14.0,
        c::PRIMARY_TEXT,
    );
    txt(
        p,
        submit.0 + 30.6,
        submit.1 + 6.6,
        18.0,
        label,
        12.0,
        Weight::Medium,
        c::PRIMARY_TEXT,
    );

    // 时长行。
    txt(
        p,
        left + 16.4,
        top + 304.4,
        16.5,
        "时长",
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    let duration = node.h3.as_ref().map(|h3| h3.duration_seconds).unwrap_or(6);
    let duration_text = duration.to_string();
    txt(
        p,
        left + 45.875,
        top + 303.6,
        18.0,
        &duration_text,
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    txt(
        p,
        left + 52.538,
        top + 304.4,
        16.5,
        " 秒",
        11.0,
        Weight::Regular,
        c::TEXT,
    );
    txt(
        p,
        left + 78.013,
        top + 304.35,
        16.5,
        "4s",
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    p.text_right(
        right - 16.4,
        baseline(top + 304.35, 16.5, 11.0),
        "15s",
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    let track = layout.duration;
    p.fill_rect(
        RectF::ltrb(track.0, top + 311.2, track.2, top + 314.4),
        c::LINE_STRONG,
    );
    let thumb = duration_thumb_x(duration, track);
    p.fill_rrect(
        RectF::ltrb(thumb - 5.2, top + 306.4, thumb + 5.2, top + 320.0),
        Corners::all(2.0),
        c::PINK,
    );
}

/// 文字输入节点合成器（header + 文本区）。
fn draw_text_composer(p: &mut Painter, snapshot: &CanvasSnapshot, node: &NodeView) {
    let layout = composer_layout(snapshot, node);
    let (left, top, right, bottom) = layout.rect;
    p.fill_rect(
        RectF::ltrb(left + HAIR, top + HAIR, right - HAIR, bottom - HAIR),
        c::PANEL,
    );
    p.stroke_rect(RectF::ltrb(left, top, right, bottom), HAIR, c::LINE_STRONG);
    txt(
        p,
        left + 16.4,
        top + 19.8,
        18.0,
        T_PROMPT,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    txt(
        p,
        left + 16.4 + p.measure(T_PROMPT, 11.0, Weight::Regular) + 8.0,
        top + 19.8,
        18.0,
        T_TEXT_COMPOSER_HINT,
        11.0,
        Weight::Regular,
        c::TEXT_FAINT,
    );
    let text = node.text.clone().unwrap_or_default();
    let (content, color) = if text.trim().is_empty() {
        (T_TEXT_COMPOSER_EMPTY.to_string(), c::TEXT_FAINT)
    } else {
        (text, c::TEXT)
    };
    let textarea = layout.textarea;
    let lines = wrap_lines(
        p,
        &content,
        textarea.2 - textarea.0,
        13.0,
        Weight::Regular,
        3,
    );
    for (index, line) in lines.iter().enumerate() {
        txt(
            p,
            textarea.0,
            textarea.1 + 23.4 * index as f32,
            23.4,
            line,
            13.0,
            Weight::Regular,
            color,
        );
    }
}

/// 参考节点合成器（header + 选择素材按钮 + 说明）。
fn draw_ref_composer(p: &mut Painter, snapshot: &CanvasSnapshot, node: &NodeView) {
    let layout = composer_layout(snapshot, node);
    let (left, top, right, bottom) = layout.rect;
    p.fill_rect(
        RectF::ltrb(left + HAIR, top + HAIR, right - HAIR, bottom - HAIR),
        c::PANEL,
    );
    p.stroke_rect(RectF::ltrb(left, top, right, bottom), HAIR, c::LINE_STRONG);
    txt(
        p,
        left + 16.4,
        top + 19.8,
        18.0,
        &node.title,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    let button = layout.add_primary;
    p.stroke_rrect(
        RectF::ltrb(button.0, button.1, button.2, button.3),
        Corners::all(8.0),
        HAIR,
        c::LINE_STRONG,
    );
    txt(
        p,
        button.0 + 10.0,
        button.1 + 6.6,
        18.0,
        T_PICK_ASSET,
        11.0,
        Weight::Regular,
        c::TEXT,
    );
    txt(
        p,
        left + 16.4,
        top + 48.0,
        18.0,
        T_REF_HINT,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
}

/// 高级面板（随机种子）。
fn draw_advanced(p: &mut Painter, snapshot: &CanvasSnapshot, node: &NodeView) {
    let layout = composer_layout(snapshot, node);
    let left = layout.rect.0;
    let top = layout.rect.1 - ADVANCED_H - 8.0;
    let rect = RectF::ltrb(left, top, left + ADVANCED_W, top + ADVANCED_H);
    p.fill_rect(
        RectF::ltrb(
            rect.x + HAIR,
            rect.y + HAIR,
            rect.right() - HAIR,
            rect.bottom() - HAIR,
        ),
        c::PANEL,
    );
    p.stroke_rect(rect, HAIR, c::LINE_STRONG);
    txt(
        p,
        left + 12.0,
        top + 10.0,
        18.0,
        T_ADVANCED_TITLE,
        12.0,
        Weight::Medium,
        c::TEXT,
    );
    txt(
        p,
        left + 12.0,
        top + 34.0,
        18.0,
        T_SEED,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    let seed = snapshot
        .single_selected()
        .and_then(|node| node.h3.as_ref())
        .map(|h3| h3.seed)
        .unwrap_or(0);
    txt(
        p,
        left + 72.0,
        top + 33.0,
        18.0,
        &seed.to_string(),
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    for (label, rect) in [
        (
            T_RANDOM_SEED,
            (left + 12.0, top + 56.0, left + 112.0, top + 86.0),
        ),
        (
            T_DONE,
            (
                left + ADVANCED_W - 76.0,
                top + 56.0,
                left + ADVANCED_W - 12.0,
                top + 86.0,
            ),
        ),
    ] {
        let button = RectF::ltrb(rect.0, rect.1, rect.2, rect.3);
        p.stroke_rrect(button, Corners::all(8.0), HAIR, c::LINE_STRONG);
        p.text_centered(
            (rect.0 + rect.2) / 2.0,
            baseline(rect.1 + 6.4, 16.5, 11.0),
            label,
            11.0,
            Weight::Regular,
            c::TEXT,
        );
    }
}

/// 添加节点菜单。
fn draw_menu(p: &mut Painter, snapshot: &CanvasSnapshot) {
    let Some(menu) = snapshot.menu.as_ref() else {
        return;
    };
    let kinds: &[GenerationNodeKind] = if menu.source.is_some() {
        &[GenerationNodeKind::H3Generate]
    } else {
        &[
            GenerationNodeKind::H3Generate,
            GenerationNodeKind::Prompt,
            GenerationNodeKind::ImageReference,
            GenerationNodeKind::VideoReference,
            GenerationNodeKind::AudioReference,
        ]
    };
    let height = MENU_HEADER_H + MENU_PAD + MENU_ITEM_H * kinds.len() as f32 + MENU_PAD;
    let panel = RectF::ltrb(menu.x, menu.y, menu.x + MENU_W, menu.y + height);
    p.fill_rect(
        RectF::ltrb(
            panel.x + HAIR,
            panel.y + HAIR,
            panel.right() - HAIR,
            panel.bottom() - HAIR,
        ),
        c::PANEL,
    );
    p.stroke_rect(panel, HAIR, c::LINE_STRONG);
    let title = if menu.source.is_some() {
        T_CONNECT_MENU
    } else {
        T_ADD_MENU
    };
    txt(
        p,
        menu.x + 10.0,
        menu.y + 8.0,
        18.0,
        title,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    p.icon(
        "X",
        menu.x + MENU_W - 24.0,
        menu.y + 7.0,
        12.0,
        c::TEXT_SECONDARY,
    );
    hair_h(
        p,
        menu.x + 6.0,
        menu.x + MENU_W - 6.0,
        menu.y + MENU_HEADER_H - 2.0,
        c::LINE,
    );
    for (index, kind) in kinds.iter().enumerate() {
        let top = menu.y + MENU_HEADER_H + MENU_PAD + MENU_ITEM_H * index as f32;
        if index > 0 {
            hair_h(p, menu.x + 6.0, menu.x + MENU_W - 6.0, top, c::LINE);
        }
        let color = if index == 0 { c::ACCENT_TEXT } else { c::TEXT };
        p.icon(node_icon(*kind), menu.x + 14.0, top + 10.5, 15.0, color);
        txt(
            p,
            menu.x + 38.0,
            top + 10.5,
            18.0,
            kind_label(*kind),
            12.0,
            Weight::Regular,
            color,
        );
    }
}

fn kind_label(kind: GenerationNodeKind) -> &'static str {
    crate::creation_canvas_worker::kind_label(kind)
}

/// 虚线圆角按钮（首帧/尾帧）。
fn draw_dashed_button(p: &mut Painter, rect: (f32, f32, f32, f32)) {
    use skia_safe::{
        Paint, PaintStyle, PathBuilder, PathDirection, PathEffect, RRect, Rect, Vector,
    };
    let dpi = p.dpi();
    let inset = 0.5;
    let radius = 8.0 * dpi - inset;
    let r = Rect::from_ltrb(
        rect.0 * dpi + inset,
        rect.1 * dpi + inset,
        rect.2 * dpi - inset,
        rect.3 * dpi - inset,
    );
    let max_r = r.width().min(r.height()) / 2.0;
    let v = Vector::new(radius.clamp(0.0, max_r), radius.clamp(0.0, max_r));
    let rr = RRect::new_rect_radii(r, &[v, v, v, v]);
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(1.0);
    paint.set_stroke_cap(skia_safe::PaintCap::Butt);
    paint.set_color(skia_safe::Color::from_argb(
        c::LINE_STRONG.a(),
        c::LINE_STRONG.r(),
        c::LINE_STRONG.g(),
        c::LINE_STRONG.b(),
    ));
    if let Some(effect) = PathEffect::dash(&[4.0, 1.0], 0.0) {
        paint.set_path_effect(effect);
    }
    let mut builder = PathBuilder::new();
    builder.add_rrect(&rr, PathDirection::CW, None);
    p.canvas().draw_path(&builder.detach(), &paint);
}

/// 顶栏工程名 / 保存状态 / 侧栏工程列表覆盖层。
fn draw_shell_overrides(p: &mut Painter, snapshot: &CanvasSnapshot) {
    let Some(data) = snapshot.data.as_ref() else {
        return;
    };
    // 工程名（静态屏是「新的创作」；重绘 SHELL 底色避免旧字残留）。
    p.fill_rect(RectF::ltrb(150.0, 6.0, 820.0, 38.0), c::SHELL);
    let editing_name = snapshot
        .edit
        .as_ref()
        .filter(|edit| edit.field == EditField::ProjectName);
    let name = match editing_name {
        Some(edit) => edit.text.clone(),
        None => data.project_name().to_string(),
    };
    let name = fit_text(p, &name, 640.0, 12.0, Weight::Medium);
    p.text(
        164.0,
        baseline(13.4, 18.0, 12.0),
        &name,
        12.0,
        Weight::Medium,
        c::TEXT,
    );
    if let Some(edit) = editing_name {
        // 输入框底线 + 光标（与静态屏输入框同一位置）。
        let caret_x = 164.0
            + p.measure(
                &edit.text[..floor_boundary(&edit.text, edit.caret)],
                12.0,
                Weight::Medium,
            );
        p.fill_rect(RectF::ltrb(caret_x, 14.4, caret_x + 1.2, 30.0), c::FOCUS);
    }
    // 保存状态。
    p.fill_rect(RectF::ltrb(382.0, 6.0, 560.0, 38.0), c::SHELL);
    let (label, color) = match &snapshot.save {
        SaveState::Saved => (T_SAVED, c::TEXT_MUTED),
        SaveState::Saving => (T_SAVING, c::TEXT_MUTED),
        SaveState::Waiting => (T_WAITING, c::TEXT_MUTED),
        SaveState::Failed(_) => (T_SAVE_FAILED, c::WARNING),
    };
    p.icon("Check", snap(387.0), snap(15.6), 12.0, color);
    txt(p, 405.0, 13.35, 16.5, label, 11.0, Weight::Regular, color);
    // 侧栏工程列表（静态屏只有一行；只重画列表区，保留 223.2 的侧栏边框）。
    p.fill_rect(
        RectF::ltrb(0.0, PROJECT_ROW_TOP - 8.0, 223.2, PROJECT_ROW_BOTTOM),
        c::SHELL,
    );
    let max_rows = ((PROJECT_ROW_BOTTOM - PROJECT_ROW_TOP) / PROJECT_ROW_H) as usize;
    for (index, project) in data.projects.iter().take(max_rows).enumerate() {
        let top = PROJECT_ROW_TOP + index as f32 * PROJECT_ROW_H;
        let active = project.id == data.current.id;
        if active {
            p.fill_rrect(
                RectF::from_egui(rect_px(9.0, top, 214.2, top + PROJECT_ROW_H)),
                Corners::all(8.0),
                c::HOVER,
            );
        }
        p.icon(
            "Workflow",
            snap(19.0),
            snap(top + 9.5),
            14.0,
            if active { c::TEXT } else { c::TEXT_SECONDARY },
        );
        let label = fit_text(p, &project.name, 160.0, 12.0, Weight::Regular);
        txt(
            p,
            43.0,
            top + 7.5,
            18.0,
            &label,
            12.0,
            Weight::Regular,
            if active { c::TEXT } else { c::TEXT_SECONDARY },
        );
    }
}

/// 屏上提示条（舞台左上；成功 4.5 s 后消失，错误保留到下一次操作）。
fn draw_notice(p: &mut Painter, snapshot: &CanvasSnapshot) {
    let Some(notice) = snapshot.notice.as_ref() else {
        return;
    };
    let width =
        (p.measure(&notice.text, 11.0, Weight::Regular) + 24.0).min(STAGE.2 - STAGE.0 - 40.0);
    let rect = RectF::ltrb(
        STAGE.0 + 16.0,
        STAGE.1 + 12.0,
        STAGE.0 + 16.0 + width,
        STAGE.1 + 38.0,
    );
    p.fill_rrect(rect, Corners::all(8.0), c::PANEL);
    p.stroke_rrect(rect, Corners::all(8.0), HAIR, c::LINE);
    let color = if notice.error {
        ERROR_TEXT
    } else {
        c::TEXT_SECONDARY
    };
    let text = fit_text(p, &notice.text, width - 24.0, 11.0, Weight::Regular);
    txt(
        p,
        rect.x + 12.0,
        rect.y + 6.0,
        16.5,
        &text,
        11.0,
        Weight::Regular,
        color,
    );
}

/// 文本区内的光标（按换行后的行/列定位）。
fn draw_caret_at(
    p: &mut Painter,
    edit: &EditView,
    x: f32,
    top: f32,
    line_height: f32,
    size: f32,
    max_w: f32,
) {
    let caret = floor_boundary(&edit.text, edit.caret);
    let prefix = &edit.text[..caret];
    let lines = wrap_lines(p, prefix, max_w, size, Weight::Regular, 16);
    let line_index = lines.len().saturating_sub(1);
    let line = lines.last().map(String::as_str).unwrap_or("");
    let cx = x + p.measure(line, size, Weight::Regular);
    let cy = top + line_height * line_index as f32;
    p.fill_rect(
        RectF::ltrb(cx, cy + 3.0, cx + 1.2, cy + line_height - 2.0),
        c::FOCUS,
    );
}

// ---------------------------------------------------------------------------
// 交互（egui 只注册不可见命中区；绘制全部由 Skia 完成）
// ---------------------------------------------------------------------------

impl CanvasLive {
    /// 注册不可见命中区并返回本帧动作。
    pub fn interact(&mut self, ui: &egui::Ui, screen_id: &str) -> Option<CanvasAction> {
        if screen_id != SCREEN_ID {
            return None;
        }
        let now = Instant::now();
        self.last_instant = now;
        let origin = ui.ctx().content_rect().min;
        let to_rect = |rect: (f32, f32, f32, f32)| {
            egui::Rect::from_min_max(
                origin + egui::vec2(rect.0, rect.1),
                origin + egui::vec2(rect.2, rect.3),
            )
        };
        let pointer = ui
            .ctx()
            .input(|input| input.pointer.interact_pos())
            .map(|pos| ((pos.x - origin.x), (pos.y - origin.y)));
        let clicked = ui.ctx().input(|input| input.pointer.any_click());

        // 1) 编辑中：先吃掉键盘事件（提交/取消），再处理「点击框外提交」。
        if self.edit.is_some() {
            let (action, changed) = self.process_edit_events(ui);
            if let Some(action) = action {
                return self.finish(Some(action));
            }
            // 点击编辑框外 → 提交（这次点击不再穿透到其它控件）。
            if clicked {
                if let (Some(pointer), Some(edit)) = (pointer, self.edit.as_ref()) {
                    let inside = pointer.0 >= edit.rect.0
                        && pointer.0 <= edit.rect.2
                        && pointer.1 >= edit.rect.1
                        && pointer.1 <= edit.rect.3;
                    if !inside {
                        let action = self.commit_edit();
                        return self.finish(action);
                    }
                }
            }
            // 仍在编辑：仅文本/光标有变化时重画（不常驻 60fps 重绘）。
            if self.edit.is_some() && changed {
                return Some(CanvasAction::Repaint);
            }
            return None;
        }
        {
            // 2) 键盘：Delete 删除选中节点；Esc 清空选择/关闭菜单。
            let (delete, escape) = ui.ctx().input(|input| {
                (
                    input.key_pressed(egui::Key::Delete),
                    input.key_pressed(egui::Key::Escape),
                )
            });
            if escape {
                if self.menu.is_some() || self.advanced {
                    self.menu = None;
                    self.advanced = false;
                    return Some(CanvasAction::Repaint);
                }
                if !self.selection.is_empty() || self.selected_edge.is_some() {
                    return self.clear_selection();
                }
            }
            if delete {
                if let Some(edge_id) = self.selected_edge.clone() {
                    return self.finish(Some(CanvasAction::Apply(CanvasMutation::Disconnect {
                        edge_id,
                    })));
                }
                if let Some(id) = self.selection.first().cloned() {
                    return self
                        .finish(Some(CanvasAction::Apply(CanvasMutation::DeleteNode { id })));
                }
            }
        }

        let snapshot = self.snapshot();
        // 连线拖动：从节点右侧 + 拖到目标生成/结果节点，松手才发 Connect；
        // 拖到空白 → 打开「连接到新节点」菜单（上游 onConnectEnd）。
        if let Some(connect) = self.connect_drag.clone() {
            let current = pointer.unwrap_or(connect.pointer);
            let released = ui.ctx().input(|input| !input.pointer.primary_down());
            if released {
                self.connect_drag = None;
                if let Some(target) = connect_target(&snapshot, &connect.source, current) {
                    return self.finish(Some(CanvasAction::Apply(CanvasMutation::Connect {
                        source: connect.source,
                        target,
                    })));
                }
                let x = current.0.max(STAGE.0 + 12.0);
                let y = current.1.max(STAGE.1 + 48.0);
                self.menu = Some(MenuView {
                    x,
                    y,
                    position: CanvasPosition::clamped((x - STAGE.0) as f64, (y - STAGE.1) as f64),
                    source: Some(connect.source),
                });
                return Some(CanvasAction::Repaint);
            }
            if let Some(drag) = self.connect_drag.as_mut() {
                drag.pointer = current;
            }
            return Some(CanvasAction::Repaint);
        }
        // 拖动中的指针位置（松开时写回目标位置）。
        if let (Some(drag), Some(pointer)) = (self.drag.clone(), pointer) {
            let dx = pointer.0 - drag.start.x;
            let dy = pointer.1 - drag.start.y;
            if let Some(drag_state) = self.drag.as_mut() {
                drag_state.dx = dx;
                drag_state.dy = dy;
            }
            let released = ui.ctx().input(|input| !input.pointer.primary_down());
            if released {
                self.drag = None;
                if dx.abs() > 0.5 || dy.abs() > 0.5 {
                    if let Some(node) = self
                        .data
                        .as_ref()
                        .and_then(|data| data.current.node(&drag.node_id))
                    {
                        let x = node.position.x as f32 + dx;
                        let y = node.position.y as f32 + dy;
                        return self.finish(Some(CanvasAction::Apply(CanvasMutation::MoveNode {
                            id: drag.node_id.clone(),
                            x: x as f64,
                            y: y as f64,
                        })));
                    }
                }
            }
        }

        for (index, (hit, rect)) in hit_targets(&snapshot).into_iter().enumerate() {
            let sense = if matches!(hit, HitTarget::Node(_) | HitTarget::SourceHandle(_)) {
                egui::Sense::click_and_drag()
            } else {
                egui::Sense::click()
            };
            let response = ui.interact(
                to_rect(rect),
                ui.scope_id().with(format!("too-canvas-hit-{index}")),
                sense,
            );
            if matches!(hit, HitTarget::SourceHandle(_)) {
                if response.drag_started() {
                    if let (Some(pointer), HitTarget::SourceHandle(id)) = (pointer, &hit) {
                        self.connect_drag = Some(ConnectDrag {
                            source: id.clone(),
                            pointer,
                        });
                        return Some(CanvasAction::Repaint);
                    }
                }
            }
            if matches!(hit, HitTarget::Node(_)) {
                if response.drag_started() {
                    if let Some(pointer) = pointer {
                        if let HitTarget::Node(id) = &hit {
                            self.selection = vec![id.clone()];
                            self.selected_edge = None;
                            self.drag = Some(DragState {
                                node_id: id.clone(),
                                start: egui::pos2(pointer.0, pointer.1),
                                dx: 0.0,
                                dy: 0.0,
                            });
                            return Some(CanvasAction::Repaint);
                        }
                    }
                }
            }
            if response.clicked() {
                if let Some(action) =
                    self.handle_hit(&hit, &snapshot, pointer.unwrap_or((0.0, 0.0)))
                {
                    return self.finish(Some(action));
                }
            }
        }
        None
    }
}

// ---------------------------------------------------------------------------
// 离屏像素证据（`--skia-screen <out.png> --screen creation-canvas --screen-live`，独立 CLI 进程，不是 UI 线程）
// ---------------------------------------------------------------------------

/// 纯静态屏快照（没有数据 → 主窗口走 `creation_canvas::draw`）。
pub fn static_view() -> CanvasSnapshot {
    CanvasSnapshot {
        data: None,
        selection: Vec::new(),
        selected_edge: None,
        notice: None,
        save: SaveState::Waiting,
        pending: false,
        drag: None,
        edit: None,
        menu: None,
        connect_drag: None,
        advanced: false,
        hand: false,
        show_edges: true,
    }
}

/// worker 数据 → 快照（离线渲染/测试用；选择按 worker 的权威值）。
pub fn snapshot_from(data: CanvasData) -> CanvasSnapshot {
    let selection = data.selection.clone();
    let selected_edge = data.selected_edge.clone();
    let save = data.save.clone();
    CanvasSnapshot {
        data: Some(data),
        selection,
        selected_edge,
        notice: None,
        save,
        pending: false,
        drag: None,
        edit: None,
        menu: None,
        connect_drag: None,
        advanced: false,
        hand: false,
        show_edges: true,
    }
}

/// 有内容态：把选择切到第一个文字输入节点（节点工具条/合成器换成它的），
/// 强制走动态层；没有文字节点时退回当前选择。
pub fn content_snapshot(data: CanvasData) -> CanvasSnapshot {
    let mut snapshot = snapshot_from(data);
    if let Some(prompt) = snapshot
        .project()
        .and_then(|project| {
            project
                .nodes
                .iter()
                .find(|node| node.kind == GenerationNodeKind::Prompt)
        })
        .map(|node| node.id.clone())
    {
        snapshot.selection = vec![prompt];
        snapshot.selected_edge = None;
    }
    snapshot
}

fn render_pixels(
    gpu: &mut crate::skia_painter::gpu::SkiaGpu,
    snapshot: &CanvasSnapshot,
) -> Result<Vec<u8>, String> {
    let mut surface = gpu.surface(2000, 1250)?;
    {
        let canvas = surface.canvas();
        let mut painter = Painter::new(canvas, 1.25);
        draw(&mut painter, snapshot);
    }
    gpu.flush();
    let (_, _, pixels) = crate::skia_painter::gpu::read_rgba(&mut surface)?;
    Ok(pixels)
}

fn write_pixels(path: &std::path::Path, pixels: &[u8]) -> Result<(), String> {
    crate::skia_painter::gpu::write_png(path, 2000, 1250, pixels)
}

fn diff_pixels(actual: &[u8], expected: &[u8]) -> Result<(u64, u8, Option<[u32; 4]>), String> {
    let actual = image::RgbaImage::from_raw(2000, 1250, actual.to_vec())
        .ok_or_else(|| "RGBA 缓冲区尺寸与画布不一致".to_string())?;
    let expected = image::RgbaImage::from_raw(2000, 1250, expected.to_vec())
        .ok_or_else(|| "RGBA 缓冲区尺寸与画布不一致".to_string())?;
    let stats = crate::pxdiff::compare(&actual, &expected, 0)
        .map_err(|error| format!("逐像素比较失败: {error}"))?;
    Ok((stats.diff_pixels, stats.max_channel_delta, stats.bbox))
}

/// 离屏渲染像素证据：静态屏 vs 真实工程默认态 vs 有内容态（选中文字节点）。
///
/// 写三张 PNG（`out`、`out-default.png`、`out-static.png`）与一张热力图（`out-diff.png`），
/// 并打印与静态屏的差异（容差 0）。用于 `docs/creation-canvas-report.md` 的像素记录。
pub fn evidence(out: &std::path::Path, data_root: &std::path::Path) -> Result<(), String> {
    let data = crate::creation_canvas_worker::load_evidence(data_root)?;
    let project_line = format!(
        "工程「{}」节点 {} / 连线 {}；保存状态 {}",
        data.project_name(),
        data.current.nodes.len(),
        data.current.edges.len(),
        data.save.label()
    );
    let default = snapshot_from(data.clone());
    let content = content_snapshot(data);
    let mut gpu = crate::skia_painter::gpu::SkiaGpu::new()?;
    let static_pixels = render_pixels(&mut gpu, &static_view())?;
    let default_pixels = render_pixels(&mut gpu, &default)?;
    let content_pixels = render_pixels(&mut gpu, &content)?;
    let stem = out
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "canvas-live".to_string());
    let dir = out.parent().unwrap_or_else(|| std::path::Path::new("."));
    let static_path = dir.join(format!("{stem}-static.png"));
    let default_path = dir.join(format!("{stem}-default.png"));
    write_pixels(&static_path, &static_pixels)?;
    write_pixels(&default_path, &default_pixels)?;
    write_pixels(out, &content_pixels)?;
    let (default_diff, default_max, default_bbox) = diff_pixels(&default_pixels, &static_pixels)?;
    let (content_diff, content_max, content_bbox) = diff_pixels(&content_pixels, &static_pixels)?;
    // 热力图（有内容态相对静态屏）。
    let actual = image::RgbaImage::from_raw(2000, 1250, content_pixels)
        .ok_or_else(|| "RGBA 缓冲区尺寸与画布不一致".to_string())?;
    let expected = image::RgbaImage::from_raw(2000, 1250, static_pixels)
        .ok_or_else(|| "RGBA 缓冲区尺寸与画布不一致".to_string())?;
    let diff_path = dir.join(format!("{stem}-diff.png"));
    if let Ok(heatmap) = crate::pxdiff::render_heatmap(&actual, &expected, 0) {
        let _ = heatmap.save(&diff_path);
    }
    println!("[canvas-live] {project_line}");
    println!(
        "[canvas-live] 默认态是否与静态屏同态：{}（{}）",
        if default.is_default_view() {
            "是"
        } else {
            "否"
        },
        default.default_view_mismatch().unwrap_or("完全同态")
    );
    println!(
        "[canvas-live] 静态屏 → {}；默认态 → {}；有内容态 → {}",
        static_path.display(),
        default_path.display(),
        out.display()
    );
    println!(
        "[canvas-live] 默认态 vs 静态屏（容差 0）：差异 {default_diff} / 2500000，最大通道差 {default_max}，包围盒 {}",
        default_bbox
            .map(|b| format!("({}, {})-({}, {})", b[0], b[1], b[2], b[3]))
            .unwrap_or_else(|| "无".into())
    );
    println!(
        "[canvas-live] 有内容态 vs 静态屏（容差 0）：差异 {content_diff} / 2500000，最大通道差 {content_max}，包围盒 {}，热力图 {}",
        content_bbox
            .map(|b| format!("({}, {})-({}, {})", b[0], b[1], b[2], b[3]))
            .unwrap_or_else(|| "无".into()),
        diff_path.display()
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::creation_canvas_worker::{
        default_selection, project_view, CanvasData, H3View, JobView, NodeView, ProjectSummary,
    };
    use crate::logic::generation::graph::NoAssets;
    use crate::logic::generation::job::GenerationJobState;
    use crate::logic::generation::project::create_generation_project;
    use crate::logic::generation::H3RuntimeStatus;
    use skia_safe::surfaces;

    fn reference_runtime() -> H3RuntimeStatus {
        // 参考图对应「H3 未安装」：setup 存在、能力未就绪、许可未接受。
        let mut runtime = H3RuntimeStatus::missing();
        runtime.setup = Some(crate::logic::generation::H3SetupStatus {
            state: crate::logic::generation::H3SetupState::Missing,
            stage: "尚未安装".to_string(),
            progress: 0.0,
            completed_bytes: 0,
            total_bytes: 1,
            engine_ready: false,
            engine_name: "ComfyUI".to_string(),
            license_accepted: false,
            license_name: "MiniMax H3".to_string(),
            active_profile_id: None,
            profiles: vec![
                crate::logic::generation::ModelProfileStatus {
                    id: "fl2va".to_string(),
                    name: "首尾帧".to_string(),
                    variant: H3Variant::Fl2va,
                    ready: false,
                    installed_bytes: 0,
                    total_bytes: 1,
                },
                crate::logic::generation::ModelProfileStatus {
                    id: "ref2va".to_string(),
                    name: "全参考".to_string(),
                    variant: H3Variant::Ref2va,
                    ready: false,
                    installed_bytes: 0,
                    total_bytes: 1,
                },
            ],
            error: None,
        });
        runtime
    }

    fn default_data() -> CanvasData {
        let project = create_generation_project(T_DEFAULT_PROJECT);
        let selection = default_selection(&project);
        let view = project_view(&project, &[], &reference_runtime(), &NoAssets, &selection);
        CanvasData {
            projects: vec![ProjectSummary {
                id: view.id.clone(),
                name: view.name.clone(),
                updated_at: "2026-11-29T00:00:00.000Z".to_string(),
            }],
            current: view,
            selection: selection.clone(),
            selected_edge: None,
            save: SaveState::Saved,
            notice: None,
            dirty: false,
        }
    }

    fn default_snapshot() -> CanvasSnapshot {
        let data = default_data();
        CanvasSnapshot {
            selection: data.selection.clone(),
            data: Some(data),
            selected_edge: None,
            notice: None,
            save: SaveState::Saved,
            pending: false,
            drag: None,
            edit: None,
            menu: None,
            connect_drag: None,
            advanced: false,
            hand: false,
            show_edges: true,
        }
    }

    fn raster(snapshot: &CanvasSnapshot) -> Vec<u8> {
        let mut surface = surfaces::raster_n32_premul((2000, 1250)).expect("CPU 画布");
        {
            let canvas = surface.canvas();
            let mut painter = Painter::new(canvas, 1.25);
            draw(&mut painter, snapshot);
        }
        let image = surface.image_snapshot();
        let (w, h) = (image.width(), image.height());
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let info = skia_safe::ImageInfo::new(
            (w, h),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Premul,
            None,
        );
        assert!(image.read_pixels(
            &info,
            &mut pixels,
            (w * 4) as usize,
            (0, 0),
            skia_safe::image::CachingHint::Allow,
        ));
        pixels
    }

    fn diff(base: &[u8], other: &[u8]) -> (u64, (usize, usize, usize, usize)) {
        let mut count = 0u64;
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for index in 0..base.len() / 4 {
            if base[index * 4..index * 4 + 4] != other[index * 4..index * 4 + 4] {
                count += 1;
                let x = index % 2000;
                let y = index / 2000;
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
        (count, (x0, y0, x1, y1))
    }

    // -- 默认态像素 ------------------------------------------------------

    #[test]
    fn default_view_is_byte_identical_to_static_screen() {
        let snapshot = default_snapshot();
        assert!(snapshot.is_default_view(), "默认工程必须识别为静态默认态");
        let live = raster(&snapshot);
        let mut surface = surfaces::raster_n32_premul((2000, 1250)).expect("CPU 画布");
        {
            let canvas = surface.canvas();
            let mut painter = Painter::new(canvas, 1.25);
            crate::creation_canvas::draw(&mut painter);
        }
        let image = surface.image_snapshot();
        let (w, h) = (image.width(), image.height());
        let mut static_pixels = vec![0u8; (w * h * 4) as usize];
        let info = skia_safe::ImageInfo::new(
            (w, h),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Premul,
            None,
        );
        assert!(image.read_pixels(
            &info,
            &mut static_pixels,
            (w * 4) as usize,
            (0, 0),
            skia_safe::image::CachingHint::Allow,
        ));
        let (count, bbox) = diff(&static_pixels, &live);
        assert_eq!(
            count, 0,
            "默认态动态层必须与静态屏逐字节相同，bbox={bbox:?}"
        );
    }

    #[test]
    fn content_snapshot_diff_is_recorded() {
        // 选中文字输入节点（默认态是选中生成节点）→ 有内容态：记录相对静态屏的差异。
        let mut snapshot = default_snapshot();
        let prompt = snapshot
            .project()
            .unwrap()
            .nodes
            .iter()
            .find(|node| node.kind == GenerationNodeKind::Prompt)
            .unwrap()
            .id
            .clone();
        snapshot.selection = vec![prompt.clone()];
        assert!(!snapshot.is_default_view());
        let live = raster(&snapshot);
        let static_pixels = raster(&static_view());
        let (count, bbox) = diff(&static_pixels, &live);
        eprintln!("[evidence] 选中文字节点相对静态屏差异：{count} px，包围盒 {bbox:?}");
        assert!(count > 0, "有内容态必须与静态屏有差异");
        assert!(count < 2_500_000 / 2, "差异不应覆盖过半屏幕：{count}");

        // 移动生成节点（拖动内存态）→ 差异记录。
        let mut moved = default_snapshot();
        let generator = moved.selection[0].clone();
        moved.drag = Some(DragView {
            node_id: generator,
            dx: 60.0,
            dy: 40.0,
        });
        let moved_pixels = raster(&moved);
        let (count, bbox) = diff(&static_pixels, &moved_pixels);
        eprintln!("[evidence] 拖动生成节点 (+60,+40) 相对静态屏差异：{count} px，包围盒 {bbox:?}");
        assert!(count > 0);
    }

    // -- 几何 / 命中 ------------------------------------------------------

    #[test]
    fn node_geometry_matches_reference_dom() {
        let close = |got: f32, want: f32| (got - want).abs() < 0.01;
        let snapshot = default_snapshot();
        let project = snapshot.project().unwrap();
        let prompt = project.node(&project.nodes[0].id).unwrap();
        let (x0, y0, x1, y1) = snapshot.node_rect(prompt);
        assert!(
            close(x0, 284.0) && close(y0, 154.0) && close(x1, 468.0) && close(y1, 279.6),
            "文字输入节点坐标必须与参考 DOM 一致：{:?}",
            (x0, y0, x1, y1)
        );
        let generator = project.node(&project.nodes[1].id).unwrap();
        let (gx0, gy0, gx1, gy1) = snapshot.node_rect(generator);
        assert!(
            close(gx0, 574.0) && close(gy0, 120.0) && close(gx1, 814.0) && close(gy1, 307.7),
            "视频生成节点坐标必须与参考 DOM 一致：{:?}",
            (gx0, gy0, gx1, gy1)
        );
        let output = project.node(&project.nodes[2].id).unwrap();
        let (ox0, oy0, ox1, oy1) = snapshot.node_rect(output);
        assert!(
            close(ox0, 904.0) && close(oy0, 144.0) && close(ox1, 1112.0) && close(oy1, 313.7),
            "生成结果节点坐标必须与参考 DOM 一致：{:?}",
            (ox0, oy0, ox1, oy1)
        );
        // 合成器位置（参考报告 §4：composer (454,320)、toolbar (650.2,81.4)）。
        let layout = composer_layout(&snapshot, generator);
        assert!(close(layout.rect.0, 454.4), "{:?}", layout.rect);
        assert!(close(layout.rect.1, 320.0), "{:?}", layout.rect);
        assert!(close(layout.submit.2, layout.rect.2 - COMPOSER_PAD_X));
        assert!(close(layout.submit.0, 827.6), "{:?}", layout.submit);
        assert!(close((gx0 + gx1) / 2.0 - 44.4, 649.6));
        assert!(close(gy0 - NODE_TOOLBAR_GAP - NODE_TOOLBAR_H, 80.8));
    }

    #[test]
    fn hit_targets_cover_nodes_toolbar_and_composer() {
        let snapshot = default_snapshot();
        let hits = hit_targets(&snapshot);
        let find =
            |predicate: &dyn Fn(&HitTarget) -> bool| hits.iter().find(|(hit, _)| predicate(hit));
        assert!(find(&|hit| matches!(hit, HitTarget::Stage)).is_some());
        assert!(find(&|hit| matches!(hit, HitTarget::Node(_))).is_some());
        let variant = find(&|hit| matches!(hit, HitTarget::NodeVariant(_))).unwrap();
        let delete = find(&|hit| matches!(hit, HitTarget::NodeDelete(_))).unwrap();
        assert!(variant.1 .0 < delete.1 .0, "变体在删除左侧");
        assert!(find(&|hit| matches!(hit, HitTarget::Capability(_))).is_some());
        assert!(find(&|hit| matches!(hit, HitTarget::Aspect(_))).is_some());
        assert!(find(&|hit| matches!(hit, HitTarget::Resolution(_))).is_some());
        assert!(find(&|hit| matches!(hit, HitTarget::Duration { .. })).is_some());
        assert!(find(&|hit| matches!(hit, HitTarget::Submit(_))).is_some());
        assert!(find(&|hit| matches!(hit, HitTarget::SaveButton)).is_some());
        assert!(find(&|hit| matches!(hit, HitTarget::ProjectName)).is_some());
        // 命中顺序：Stage 在节点之前（节点盖在舞台之上）。
        let stage_index = hits
            .iter()
            .position(|(hit, _)| matches!(hit, HitTarget::Stage))
            .unwrap();
        let node_index = hits
            .iter()
            .position(|(hit, _)| matches!(hit, HitTarget::Node(_)))
            .unwrap();
        assert!(stage_index < node_index);
    }

    #[test]
    fn menu_hits_switch_between_add_and_connect() {
        let mut snapshot = default_snapshot();
        snapshot.menu = Some(MenuView {
            x: 244.0,
            y: 698.0,
            position: CanvasPosition::new(20.0, 654.0),
            source: None,
        });
        let add_count = hit_targets(&snapshot)
            .iter()
            .filter(|(hit, _)| matches!(hit, HitTarget::MenuAdd(_)))
            .count();
        assert_eq!(add_count, 5, "添加上下文有 5 种节点");
        snapshot.menu = Some(MenuView {
            x: 244.0,
            y: 698.0,
            position: CanvasPosition::new(20.0, 654.0),
            source: Some("source".to_string()),
        });
        let add_count = hit_targets(&snapshot)
            .iter()
            .filter(|(hit, _)| matches!(hit, HitTarget::MenuAdd(_)))
            .count();
        assert_eq!(add_count, 1, "「连接到新节点」只提供视频生成");
    }

    #[test]
    fn connect_drag_resolves_target_and_handles_are_hittable() {
        let snapshot = default_snapshot();
        let project = snapshot.project().unwrap();
        let prompt = project.nodes[0].id.clone();
        let generator = project.nodes[1].id.clone();
        let hits = hit_targets(&snapshot);
        assert!(hits
            .iter()
            .any(|(hit, _)| matches!(hit, HitTarget::SourceHandle(id) if *id == prompt)));
        assert!(hits
            .iter()
            .any(|(hit, _)| matches!(hit, HitTarget::TargetHandle(id) if *id == generator)));
        // 拖到生成节点中心 → 该节点。
        let (x0, y0, x1, y1) = snapshot.node_rect(project.node(&generator).unwrap());
        assert_eq!(
            connect_target(&snapshot, &prompt, ((x0 + x1) / 2.0, (y0 + y1) / 2.0)),
            Some(generator.clone())
        );
        // 拖到空白 → 空白处（打开「连接到新节点」）。
        assert_eq!(connect_target(&snapshot, &prompt, (1200.0, 900.0)), None);
        // 拖到自己 → 不连。
        let (px0, py0, px1, py1) = snapshot.node_rect(project.node(&prompt).unwrap());
        assert_eq!(
            connect_target(&snapshot, &prompt, ((px0 + px1) / 2.0, (py0 + py1) / 2.0)),
            None
        );
    }

    // -- 参数循环 / 滑轨 -------------------------------------------------

    #[test]
    fn aspect_and_resolution_cycles_follow_upstream_lists() {
        assert_eq!(next_aspect(AspectRatio::Ratio16x9), AspectRatio::Ratio4x3);
        assert_eq!(next_aspect(AspectRatio::Ratio9x16), AspectRatio::Ratio21x9);
        assert_eq!(
            next_resolution(Some(Resolution::P768)),
            Some(Resolution::P1024)
        );
        assert_eq!(next_resolution(Some(Resolution::P1024)), None);
        assert_eq!(next_resolution(None), Some(Resolution::P512));
    }

    #[test]
    fn duration_track_maps_to_four_through_fifteen_seconds() {
        let track = (550.8, 631.2, 893.2, 634.4);
        assert_eq!(duration_at_x(track.0, track), 4);
        assert_eq!(duration_at_x(track.2, track), 15);
        assert_eq!(duration_at_x((track.0 + track.2) / 2.0, track), 10);
        // 默认 6 秒的滑块与参考图（610.8..621.2）一致。
        let center = duration_thumb_x(6, track);
        assert!((center - 616.0).abs() < 0.6, "compute {center}");
    }

    #[test]
    fn bezier_matches_reference_path() {
        let snapshot = default_snapshot();
        let project = snapshot.project().unwrap();
        let source = project.node(&project.nodes[0].id).unwrap();
        let target = project.node(&project.nodes[1].id).unwrap();
        let curve = edge_curve(&snapshot, source, target);
        assert!((curve.source.0 - 481.2).abs() < 0.01, "{:?}", curve.source);
        assert!((curve.source.1 - 230.8).abs() < 0.01, "{:?}", curve.source);
        assert!((curve.target.0 - 560.8).abs() < 0.01, "{:?}", curve.target);
        assert!((curve.target.1 - 215.85).abs() < 0.01, "{:?}", curve.target);
        assert!((curve.c1.0 - 521.0).abs() < 0.01 && (curve.c2.0 - 521.0).abs() < 0.01);
        let points = edge_points(&snapshot, source, target);
        assert_eq!(points.len(), 25);
        assert!((points[0].0 - 481.2).abs() < 0.01);
        assert!((points[24].0 - 560.8).abs() < 0.01);
    }

    // -- 编辑状态机 ------------------------------------------------------

    #[test]
    fn text_editing_respects_max_length_and_boundaries() {
        let mut text = String::from("猫咪");
        let mut caret = text.len();
        insert_text(&mut text, &mut caret, "短片", 120);
        assert_eq!(text, "猫咪短片");
        assert_eq!(caret, text.len());
        backspace(&mut text, &mut caret);
        assert_eq!(text, "猫咪短");
        let mut caret = 0;
        delete_forward(&mut text, &mut caret);
        assert_eq!(text, "咪短");
        // 多字节边界不会切碎字符。
        let mut caret = text.len();
        caret = prev_boundary(&text, caret);
        assert!(text.is_char_boundary(caret));
        // 超过上限时截断到上限。
        let mut text = String::new();
        let mut caret = 0;
        insert_text(&mut text, &mut caret, &"长".repeat(200), 120);
        assert_eq!(text.chars().count(), 120);
        assert_eq!(max_chars(EditField::ProjectName), 120);
        assert_eq!(max_chars(EditField::NodePrompt), 12_000);
    }

    #[test]
    fn selection_helpers_track_project_data() {
        let mut live = CanvasLive::new();
        let data = default_data();
        assert!(!live.engaged());
        assert!(live.apply_data(data.clone()));
        assert!(live.engaged());
        assert_eq!(live.project_id(), Some(data.current.id.as_str()));
        let prompt = data.current.nodes[0].id.clone();
        let action = live.select_node(&prompt);
        assert!(matches!(
            action,
            Some(CanvasAction::RememberSelection { .. })
        ));
        assert_eq!(live.snapshot().single_selected().unwrap().id, prompt);
        assert!(matches!(
            live.clear_selection(),
            Some(CanvasAction::RememberSelection { .. })
        ));
        assert!(live.snapshot().selection.is_empty());
    }

    #[test]
    fn pending_ops_show_saving_state() {
        let mut live = CanvasLive::new();
        live.apply_data(default_data());
        live.pending = 1;
        assert_eq!(live.snapshot().save, SaveState::Saving);
        let _ = live.apply_op(
            crate::creation_canvas_worker::CanvasOp::Apply,
            Ok(()),
            Ok(default_data()),
        );
        assert!(!live.pending());
        assert_eq!(live.snapshot().save, SaveState::Saved);
    }

    #[test]
    fn notice_ttl_hides_success_but_keeps_errors() {
        let mut live = CanvasLive::new();
        live.apply_data(default_data());
        live.set_notice("已保存", false);
        assert!(live.snapshot().notice.is_some(), "刚出现的成功提示可见");
        // 推进时钟超过 TTL（不依赖真实等待）：成功提示消失，错误提示保留。
        live.last_instant += NOTICE_TTL + Duration::from_millis(1);
        assert!(live.snapshot().notice.is_none(), "成功提示应自动消失");
        live.set_notice("保存失败", true);
        live.last_instant += NOTICE_TTL * 2;
        assert!(live.snapshot().notice.is_some(), "错误提示保留");
    }

    // -- 能力标签 --------------------------------------------------------

    #[test]
    fn default_view_rejects_runtime_or_selection_drift() {
        let mut snapshot = default_snapshot();
        assert!(snapshot.is_default_view());
        snapshot.selection.clear();
        assert!(!snapshot.is_default_view());
        let mut snapshot = default_snapshot();
        if let Some(node) = snapshot
            .data
            .as_mut()
            .and_then(|data| data.current.nodes.get_mut(1))
        {
            if let Some(h3) = node.h3.as_mut() {
                h3.submit_label = "生成".to_string();
            }
        }
        assert!(!snapshot.is_default_view());
        let mut snapshot = default_snapshot();
        snapshot.notice = Some(Notice {
            id: 1,
            text: "测试".to_string(),
            error: false,
        });
        assert!(!snapshot.is_default_view());
    }

    #[test]
    fn job_view_marks_node_working_and_blocks_default_view() {
        let mut data = default_data();
        let generator = data.selection[0].clone();
        let job = JobView {
            id: "job".to_string(),
            state: GenerationJobState::Running,
            percent: 42,
            stage: "采样中".to_string(),
            error: None,
            updated_at: "2026-11-29T00:00:01.000Z".to_string(),
        };
        if let Some(node) = data
            .current
            .nodes
            .iter_mut()
            .find(|node| node.id == generator)
        {
            node.job = Some(job);
        }
        let snapshot = CanvasSnapshot {
            selection: data.selection.clone(),
            data: Some(data),
            selected_edge: None,
            notice: None,
            save: SaveState::Saved,
            pending: false,
            drag: None,
            edit: None,
            menu: None,
            connect_drag: None,
            advanced: false,
            hand: false,
            show_edges: true,
        };
        assert!(!snapshot.is_default_view());
        assert!(snapshot.has_active_jobs());
        let _ = raster(&snapshot);
    }

    #[test]
    fn h3_node_view_maps_params_capability_and_hint() {
        // 直接复用 worker 的视图模型，确保绘制读取的字段与生成域一致。
        let project = create_generation_project(T_DEFAULT_PROJECT);
        let selection = default_selection(&project);
        let view = project_view(&project, &[], &reference_runtime(), &NoAssets, &selection);
        let generator = view.node(&selection[0]).unwrap();
        let h3: &H3View = generator.h3.as_ref().unwrap();
        assert_eq!(h3.capability_label, "首尾帧 · 待安装");
        assert_eq!(h3.submit_label, "准备模型");
        assert_eq!(generator.input_hint.as_deref(), Some(MSG_EMPTY_PROMPT));
        assert_eq!(generator.refs[0].label, "动作描述");
        let node: &NodeView = generator;
        assert_eq!(node.title, "视频 01");
    }
}
