//! 「演出编辑器」异步 worker + 编辑域适配。
//!
//! 本模块把屏幕交互（打开/新建草稿、添加视频、删除片段、调整顺序、保存、另存为）
//! 接到 P5a 的编辑域上，并把所有读库/解包/导入/写包放在**独立 worker 线程**：
//!
//! ```text
//! UI 线程（main.rs）                         worker 线程（本模块）
//! ──────────────────                         ────────────────────
//! enqueue(EditorCommand) ─── mpsc ──────────> 单线程串行：
//! try_recv() <────────────── mpsc ──────────   Store（草稿/发布/素材）
//!   │                                             ├─ logic::editing::{timeline,video,action}
//!   ├─ 只更新 ShowEditorLive（选择/播放头/缩放）   ├─ logic::assets::AssetService（导入）
//!   └─ 绘制仍走 show_editor::{draw,draw_live}    └─ logic::archive（.too-event 导入/导出）
//! ```
//!
//! 规范来源（上游）：
//! - `apps/desktop/renderer/src/editor.tsx`（`normalizeTimeline` 打开、`addVideoAsset`、
//!   `deleteVideo`/`reorderVideo`、`useDraftSave`、`save/leave`）；
//! - `apps/desktop/renderer/src/event-library.tsx`（`createEvent` 新建演出、最近编辑排序/文案、
//!   无作品空态「还没有作品。点击加号新建，或导入已有作品包。」）；
//! - `apps/desktop/renderer/src/editor-timeline.tsx`（`适合窗口`、`1×/2×/4×/8×` 缩放）；
//! - `packages/core/application.ts`（`draft.save` / `draft.delete` / `assets.import` /
//!   `event.package.export|import` 命令语义），Rust 侧对应 `logic/desktop.rs` 的
//!   `Application` 命令分支与 `logic/archive.rs`；
//! - 编辑操作本身一律复用 `src/logic/editing/**`（P5a 已与 TS 逐函数对齐），不新造规则。
//!
//! 失败语义：每条命令只在全部编辑步骤成功后才 `store.save_draft`（`INSERT OR REPLACE`，
//! 单事务）；任何一步失败都直接返回上游文案并保持 worker 内当前草稿不变——不会留下
//! 半写的草稿。素材导入成功后若编辑校验失败，只会留下一条未被引用的素材（与上游
//! `assets.import` 后再插入片段的顺序一致），不会改动草稿。
//!
//! 测试默认不弹 rfd、不 spawn ffprobe：worker 队列用注入的假后端；编辑域适配用临时
//! `Store` 目录 + 预置素材行（`[`PackageEditorBackend::for_data_dir`]`），对话框路径由
//! 内部 `import_package_at` / `export_as_to` 直接给路径覆盖。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::logic::archive::{self, ImportOutcome, NoopObserver, PackageSource};
use crate::logic::assets::AssetService;
use crate::logic::editing::action::{
    action_name, action_span, create_action, motion_preset_name, order_name, sorted_actions,
    style_name,
};
use crate::logic::editing::mouse::mouse_action_name;
use crate::logic::editing::timeline::{group_name, normalize_timeline};
use crate::logic::editing::video::{
    delete_video_clip, insert_video_clip, reorder_video_clip, video_clips, video_end, video_issues,
};
use crate::logic::store::contracts::{
    new_uuid, spec_id, spec_name, validate_draft_spec, DraftRecord,
};
use crate::logic::store::Store;

/// 本模块对应的屏幕 id（与 `screens::SCREENS` 一致）。
pub const SCREEN_ID: &str = "show-editor";

/// 保存成功文案（`editor.tsx:196`：`草稿已保存，可随时回来继续编辑。`）。
pub const MSG_SAVED: &str = "草稿已保存，可随时回来继续编辑。";
/// 上游 `createEvent` 的默认作品名（`event-library.tsx:34`）。
pub const DEFAULT_DRAFT_NAME: &str = "新的桌面演出";
/// 上游「最近编辑」无作品时的空态（`event-library.tsx:27`）。
pub const MSG_NO_WORKS: &str = "还没有作品。点击加号新建，或导入已有作品包。";
/// 当前没有可编辑的草稿（Rust 侧补充文案；上游编辑器不存在这个状态）。
pub const MSG_NO_DRAFT: &str = "请先新建或打开一场演出";
/// 新建草稿的默认时长（`createEvent`：`max(500, asset?.durationMs || 8000)`）。
pub const DEFAULT_DURATION_MS: f64 = 8000.0;
/// 草稿列表最多展示的「最近编辑」条数（`event-library.tsx:11`：`slice(0, 8)`）。
pub const RECENT_LIMIT: usize = 8;

// ---------------------------------------------------------------------------
// 快照数据（worker → UI；全部 Send + Sync，绘制可以直接克隆进 Skia 回调）
// ---------------------------------------------------------------------------

/// 「最近编辑」的一条作品（草稿或只有发布版本的作品）。
#[derive(Debug, Clone, PartialEq)]
pub struct DraftEntry {
    /// 作品 id。
    pub id: String,
    /// 展示名（空名回退「未命名演出」）。
    pub name: String,
    /// ISO 更新时间（草稿 `updatedAt` / 发布版本 `publishedAt`）。
    pub updated_at: String,
    /// 本地时间文案（`M/D HH:mm`，与上游 `toLocaleString('zh-CN')` 对齐）。
    pub updated_text: String,
    /// `草稿` / `已发布`。
    pub status: &'static str,
    /// 动作数量。
    pub action_count: usize,
    /// 演出时长（毫秒）。
    pub duration_ms: f64,
}

/// 视频片段视图（时间线绘制用）。
#[derive(Debug, Clone, PartialEq)]
pub struct ClipView {
    /// 片段 id。
    pub id: String,
    /// 素材 id。
    pub asset_id: String,
    /// 素材展示名（缺素材时「素材缺失」）。
    pub asset_name: String,
    /// 时间线起点（毫秒）。
    pub at_ms: f64,
    /// 源入点（毫秒）。
    pub in_ms: f64,
    /// 片段时长（毫秒）。
    pub duration_ms: f64,
}

/// 图标物理参数视图（选中 `icons-fall` 时展示到状态行）。
#[derive(Debug, Clone, PartialEq)]
pub struct PhysicsView {
    /// 运动预设名（`motionPresetName`）。
    pub preset_name: &'static str,
    /// 运动质感名（`styleNames`）。
    pub style_name: &'static str,
    /// 出场顺序名（`orderNames`）。
    pub order_name: &'static str,
    /// 图标间隔（毫秒）。
    pub stagger_ms: f64,
    /// 效果强度（`strength`）。
    pub strength: f64,
    /// 是否落在桌面底部。
    pub settle_at_bottom: bool,
    /// 目标区域（0..1，x/y/width/height）。
    pub region: [f64; 4],
    /// 坐标空间（`primary` / `desktop`）。
    pub coordinate_space: String,
}

/// 力场参数视图。
#[derive(Debug, Clone, PartialEq)]
pub struct ForceView {
    /// `forceFieldNames[forceType]`。
    pub name: &'static str,
    /// 强度。
    pub strength: f64,
    /// 目标区域（0..1）。
    pub region: [f64; 4],
}

/// 窗口动作参数视图。
#[derive(Debug, Clone, PartialEq)]
pub struct WindowView {
    /// 目标范围（0..1，x/y/width/height）。
    pub bounds: [f64; 4],
    /// 缓动（`smooth` / `linear`）。
    pub easing: String,
}

/// 时间线上一个动作的视图。
#[derive(Debug, Clone, PartialEq)]
pub struct ActionView {
    /// 动作 id。
    pub id: String,
    /// 动作类型（`kind`）。
    pub kind: String,
    /// 展示名（上游时间线片段文字）。
    pub label: String,
    /// 起点（毫秒）。
    pub at_ms: f64,
    /// 时间窗（`actionSpan`；`0` = 瞬时动作）。
    pub span_ms: f64,
    /// 是否瞬时动作（画菱形）。
    pub instant: bool,
    /// 所在轨道 id。
    pub track_id: Option<String>,
    /// 所在轨道在 `tracks` 里的下标（`None` = 无轨道/越界）。
    pub track_index: Option<usize>,
    /// 图标物理参数（`icons-fall`）。
    pub physics: Option<PhysicsView>,
    /// 力场参数（`force-field`）。
    pub force: Option<ForceView>,
    /// 窗口参数（`window-*`）。
    pub window: Option<WindowView>,
    /// 鼠标关键点数量（`mouse-sequence`）。
    pub mouse_points: usize,
}

/// 轨道视图。
#[derive(Debug, Clone, PartialEq)]
pub struct TrackView {
    /// 轨道 id。
    pub id: String,
    /// 分组 id（`field`/`mouse`/`windows`/`this-pc`/`icons`/`animation`）。
    pub group: String,
    /// 分组展示名（`trackGroups[group].name`）。
    pub group_name: &'static str,
    /// 轨道名（`spec.tracks[].name`）。
    pub name: String,
    /// 是否锁定。
    pub locked: bool,
}

/// 当前草稿的绘制视图（全部由编辑域推导，UI 不解析原始 spec）。
#[derive(Debug, Clone, PartialEq)]
pub struct DraftView {
    /// 草稿 id。
    pub id: String,
    /// 作品名。
    pub name: String,
    /// 演出时长（毫秒）。
    pub duration_ms: f64,
    /// 画面适配（`cover` / `contain`）。
    pub fit: String,
    /// 视频静音。
    pub muted: bool,
    /// 无视频时的画面（`hold` / `black`；缺省按上游属性面板回退 `black`）。
    pub gap_fill: String,
    /// 收尾时间（毫秒）。
    pub tail_ms: i64,
    /// 首段素材 id（`spec.assetId`）。
    pub asset_id: Option<String>,
    /// 首段素材展示名。
    pub asset_name: Option<String>,
    /// 片段（按 `atMs` 排序）。
    pub clips: Vec<ClipView>,
    /// 动作（`sortedActions`）。
    pub actions: Vec<ActionView>,
    /// 轨道（`spec.tracks` 原顺序）。
    pub tracks: Vec<TrackView>,
    /// 编辑域问题（`videoIssues` + `sequenceIssues`，上游文案）。
    pub issues: Vec<String>,
    /// 视频内容结束（`videoEnd`）。
    pub video_end_ms: f64,
    /// 是否有「显示桌面」动作。
    pub has_reveal: bool,
    /// 第一个「显示桌面」动作的起点。
    pub reveal_at_ms: Option<f64>,
    /// 是否已发布（同一 id 存在发布版本）。
    pub published: bool,
}

impl DraftView {
    /// 选中动作的物理/目标参数摘要（状态行用；无参数返回 `None`）。
    pub fn selection_summary(&self, action_id: &str) -> Option<String> {
        let action = self.actions.iter().find(|action| action.id == action_id)?;
        if let Some(physics) = &action.physics {
            return Some(format!(
                "图标动画 · {} · {} · 间隔 {:.2}s · 强度 {}× · 区域 {:.0}%,{:.0}% {:.0}%×{:.0}%",
                physics.preset_name,
                physics.style_name,
                physics.stagger_ms / 1000.0,
                physics.strength,
                physics.region[0] * 100.0,
                physics.region[1] * 100.0,
                physics.region[2] * 100.0,
                physics.region[3] * 100.0
            ));
        }
        if let Some(force) = &action.force {
            return Some(format!(
                "区域力场 · {} · 强度 {} · 区域 {:.0}%,{:.0}% {:.0}%×{:.0}%",
                force.name,
                force.strength,
                force.region[0] * 100.0,
                force.region[1] * 100.0,
                force.region[2] * 100.0,
                force.region[3] * 100.0
            ));
        }
        if let Some(window) = &action.window {
            return Some(format!(
                "窗口动作 · {} · 目标范围 {:.0}%,{:.0}% {:.0}%×{:.0}% · {}",
                action.label,
                window.bounds[0] * 100.0,
                window.bounds[1] * 100.0,
                window.bounds[2] * 100.0,
                window.bounds[3] * 100.0,
                if window.easing == "linear" {
                    "匀速移动"
                } else {
                    "平滑起停"
                }
            ));
        }
        if action.kind == "mouse-sequence" {
            return Some(format!(
                "鼠标操作 · {} · {} 个关键点 · {:.2}s",
                action.label,
                action.mouse_points,
                action.span_ms / 1000.0
            ));
        }
        None
    }
}

/// worker 一次读取的完整编辑域数据。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EditorData {
    /// 「最近编辑」条目（已按更新时间倒序，最多 [`RECENT_LIMIT`] 条）。
    pub drafts: Vec<DraftEntry>,
    /// 当前打开的草稿（`None` = 没有作品/还没打开）。
    pub current: Option<DraftView>,
}

impl EditorData {
    /// 是否与静态基线同态（没有任何真实数据）。
    pub fn is_empty(&self) -> bool {
        self.drafts.is_empty() && self.current.is_none()
    }
}

/// 编辑命令的成功回执。
#[derive(Debug, Clone, PartialEq)]
pub struct EditorReply {
    /// 最新数据。
    pub data: EditorData,
    /// 可直接展示的成功提示（`None` = 安静成功/用户取消）。
    pub message: Option<String>,
    /// 建议选中的片段（删除片段后选中后续片段）。
    pub select_clip: Option<String>,
    /// 建议的播放头位置（删除片段后跳转）。
    pub seek_ms: Option<f64>,
}

impl EditorReply {
    /// 只有数据、无提示。
    pub fn quiet(data: EditorData) -> Self {
        Self {
            data,
            message: None,
            select_clip: None,
            seek_ms: None,
        }
    }

    /// 带成功提示。
    pub fn with_message(data: EditorData, message: impl Into<String>) -> Self {
        Self {
            data,
            message: Some(message.into()),
            select_clip: None,
            seek_ms: None,
        }
    }
}

// ---------------------------------------------------------------------------
// 编辑域适配（纯函数，UI 与 worker 共用测试入口）
// ---------------------------------------------------------------------------

/// `friendlyAssetName` 的简化版：去掉扩展名（上游的机器名替换见报告「遗留」）。
pub fn friendly_asset_name(name: &str) -> String {
    match name.rfind('.') {
        Some(index) if index > 0 => name[..index].to_string(),
        _ => name.to_string(),
    }
}

fn number_of(value: &Value, key: &str) -> f64 {
    value.get(key).and_then(Value::as_f64).unwrap_or_default()
}

fn string_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// `forceFieldNames[forceType]`（`packages/events/force-fields.ts`）。
pub fn force_field_name(force_type: &str) -> &'static str {
    match force_type {
        "attract" => "向心吸引",
        "repel" => "向外排斥",
        _ => "定向推力",
    }
}

fn region_of(action: &Value) -> [f64; 4] {
    let region = action.get("region").unwrap_or(&Value::Null);
    [
        number_of(region, "x"),
        number_of(region, "y"),
        number_of(region, "width"),
        number_of(region, "height"),
    ]
}

fn bounds_of(action: &Value) -> [f64; 4] {
    let bounds = action.get("bounds").unwrap_or(&Value::Null);
    [
        number_of(bounds, "x"),
        number_of(bounds, "y"),
        number_of(bounds, "width"),
        number_of(bounds, "height"),
    ]
}

/// 时间线片段的展示名（`editor-timeline.tsx:104-109` 同一优先级）。
pub fn action_label(action: &Value) -> String {
    let kind = string_of(action, "kind");
    match kind {
        "force-field" => force_field_name(string_of(action, "forceType")).to_string(),
        "icons-fall" => {
            motion_preset_name(action.get("motion").unwrap_or(&Value::Null)).to_string()
        }
        "mouse-sequence" => mouse_action_name(action).to_string(),
        _ => {
            let name = action_name(kind);
            if name.is_empty() {
                kind.to_string()
            } else {
                name.to_string()
            }
        }
    }
}

fn physics_of(action: &Value) -> Option<PhysicsView> {
    if string_of(action, "kind") != "icons-fall" {
        return None;
    }
    let motion = action.get("motion").unwrap_or(&Value::Null);
    Some(PhysicsView {
        preset_name: motion_preset_name(motion),
        style_name: style_name(string_of(action, "style")),
        order_name: order_name(string_of(action, "order")),
        stagger_ms: number_of(action, "staggerMs"),
        strength: number_of(action, "strength"),
        settle_at_bottom: action
            .get("settleAtBottom")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        region: region_of(action),
        coordinate_space: match string_of(action, "coordinateSpace") {
            "primary" => "primary".to_string(),
            _ => "desktop".to_string(),
        },
    })
}

fn force_of(action: &Value) -> Option<ForceView> {
    if string_of(action, "kind") != "force-field" {
        return None;
    }
    Some(ForceView {
        name: force_field_name(string_of(action, "forceType")),
        strength: number_of(action, "strength"),
        region: region_of(action),
    })
}

fn window_of(action: &Value) -> Option<WindowView> {
    if !string_of(action, "kind").starts_with("window-") {
        return None;
    }
    Some(WindowView {
        bounds: bounds_of(action),
        easing: match string_of(action, "easing") {
            "linear" => "linear".to_string(),
            _ => "smooth".to_string(),
        },
    })
}

/// 动作数组 → 视图（`tracks` 下标用于时间线分行）。
fn actions_of(spec: &Value, tracks: &[TrackView]) -> Vec<ActionView> {
    let track_index = |track_id: Option<&str>| {
        track_id.and_then(|track_id| tracks.iter().position(|track| track.id == track_id))
    };
    let actions = spec
        .get("actions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    sorted_actions(&actions)
        .into_iter()
        .map(|action| {
            let kind = string_of(&action, "kind").to_string();
            let span = action_span(&action, None);
            let track_id = action
                .get("trackId")
                .and_then(Value::as_str)
                .map(str::to_string);
            ActionView {
                id: string_of(&action, "id").to_string(),
                label: action_label(&action),
                kind,
                at_ms: number_of(&action, "atMs"),
                span_ms: span,
                instant: span <= 0.0,
                track_index: track_index(track_id.as_deref()),
                track_id,
                physics: physics_of(&action),
                force: force_of(&action),
                window: window_of(&action),
                mouse_points: action
                    .get("points")
                    .and_then(Value::as_array)
                    .map(Vec::len)
                    .unwrap_or(0),
            }
        })
        .collect()
}

fn tracks_of(spec: &Value) -> Vec<TrackView> {
    spec.get("tracks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|track| {
            let group = string_of(&track, "group").to_string();
            TrackView {
                id: string_of(&track, "id").to_string(),
                group_name: group_name(&group),
                group,
                name: string_of(&track, "name").to_string(),
                locked: track
                    .get("locked")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            }
        })
        .collect()
}

/// `videoEditing(spec)` 的 `tailMs`（缺省 0）。
fn tail_ms_of(spec: &Value) -> i64 {
    spec.get("videoEditing")
        .and_then(|editing| editing.get("tailMs"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

/// 属性面板「无视频时的画面」：上游 `spec.videoEditing?.gapFill || 'black'`
/// （`editor-inspector.tsx:73`，缺省按黑场显示；与 `videoEditing()` 的 `hold` 默认不同）。
fn gap_fill_of(spec: &Value) -> String {
    match spec
        .get("videoEditing")
        .and_then(|editing| editing.get("gapFill"))
        .and_then(Value::as_str)
    {
        Some("hold") => "hold".to_string(),
        _ => "black".to_string(),
    }
}

/// 草稿 spec → 绘制视图（不读库、不 spawn；`assets` 为 `Store::assets` 的 JSON 行）。
pub fn draft_view(spec: &Value, assets: &[Value], published: bool) -> DraftView {
    let tracks = tracks_of(spec);
    let clips = video_clips(spec)
        .into_iter()
        .map(|clip| {
            let asset_id = string_of(&clip, "assetId").to_string();
            let asset = assets
                .iter()
                .find(|asset| asset.get("id").and_then(Value::as_str) == Some(&asset_id));
            let asset_name = asset
                .map(|asset| friendly_asset_name(string_of(asset, "name")))
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "素材缺失".to_string());
            ClipView {
                id: string_of(&clip, "id").to_string(),
                asset_id,
                asset_name,
                at_ms: number_of(&clip, "atMs"),
                in_ms: number_of(&clip, "inMs"),
                duration_ms: number_of(&clip, "durationMs"),
            }
        })
        .collect::<Vec<_>>();
    let actions = actions_of(spec, &tracks);
    let asset_id = spec
        .get("assetId")
        .and_then(Value::as_str)
        .map(str::to_string);
    let asset_name = asset_id.as_deref().and_then(|asset_id| {
        assets
            .iter()
            .find(|asset| asset.get("id").and_then(Value::as_str) == Some(asset_id))
            .map(|asset| friendly_asset_name(string_of(asset, "name")))
    });
    let reveal = actions
        .iter()
        .find(|action| action.kind == "show-desktop")
        .map(|action| action.at_ms);
    let mut issues = video_issues(spec, Some(assets));
    issues.extend(crate::logic::editing::action::sequence_issues(spec, None));
    DraftView {
        id: string_of(spec, "id").to_string(),
        name: spec_name(spec),
        duration_ms: number_of(spec, "durationMs"),
        fit: match string_of(spec, "fit") {
            "contain" => "contain".to_string(),
            _ => "cover".to_string(),
        },
        muted: spec.get("muted").and_then(Value::as_bool).unwrap_or(true),
        gap_fill: gap_fill_of(spec),
        tail_ms: tail_ms_of(spec),
        asset_id,
        asset_name,
        clips,
        actions,
        tracks,
        issues: crate::logic::editing::unique_strings(issues),
        video_end_ms: video_end(spec),
        has_reveal: reveal.is_some(),
        reveal_at_ms: reveal,
        published,
    }
}

/// 草稿记录 → 「最近编辑」条目。
pub fn draft_entry(record: &DraftRecord, published: bool) -> DraftEntry {
    let spec = &record.spec;
    DraftEntry {
        id: spec_id(spec).unwrap_or_default().to_string(),
        name: spec_name(spec),
        updated_at: record.updated_at.clone(),
        updated_text: crate::task_center_worker::format_created_at(&record.updated_at),
        status: if published { "已发布" } else { "草稿" },
        action_count: spec
            .get("actions")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0),
        duration_ms: number_of(spec, "durationMs"),
    }
}

/// 上游 `NewEventDialog` 的默认名：`新的桌面演出`、`新的桌面演出 2`、…
pub fn default_draft_name(existing: &[String]) -> String {
    if !existing.iter().any(|name| name == DEFAULT_DRAFT_NAME) {
        return DEFAULT_DRAFT_NAME.to_string();
    }
    let mut number = 2;
    loop {
        let candidate = format!("{DEFAULT_DRAFT_NAME} {number}");
        if !existing.iter().any(|name| *name == candidate) {
            return candidate;
        }
        number += 1;
    }
}

/// 上游 `createEvent` 的草稿对象（`event-library.tsx:32-46`）。
pub fn new_draft_spec(name: &str) -> Value {
    json!({
        "id": new_uuid(),
        "name": name,
        "assetId": Value::Null,
        "durationMs": DEFAULT_DURATION_MS as i64,
        "actions": [create_action("show-desktop", 0.0)],
        "fit": "cover",
        "muted": true,
    })
}

/// 草稿列表 + 当前草稿 → worker 回执数据。
fn editor_data(
    drafts: &[DraftRecord],
    published: &HashSet<String>,
    assets: &[Value],
    current: Option<&Value>,
) -> EditorData {
    let entries = drafts
        .iter()
        .take(RECENT_LIMIT)
        .map(|record| {
            let published = spec_id(&record.spec)
                .map(|id| published.contains(id))
                .unwrap_or(false);
            draft_entry(record, published)
        })
        .collect::<Vec<_>>();
    let current = current.map(|spec| {
        let published = spec_id(spec)
            .map(|id| published.contains(id))
            .unwrap_or(false);
        draft_view(spec, assets, published)
    });
    EditorData {
        drafts: entries,
        current,
    }
}

/// 读一次编辑域数据（草稿 / 发布 / 素材；`normalize_timeline` 打开草稿时一次性分配轨道）。
fn load_data(store: &Store, current: &mut Option<Value>) -> Result<EditorData, String> {
    let drafts = store.drafts(false).map_err(|error| error.message)?;
    let published = store
        .published(false)
        .map_err(|error| error.message)?
        .into_iter()
        .filter_map(|revision| spec_id(&revision.spec).map(str::to_string))
        .collect::<HashSet<_>>();
    let assets = store.assets(false).map_err(|error| error.message)?;
    if let Some(spec) = current.as_ref() {
        // 当前草稿已在别处删除 → 回到「无作品」状态（不展示过期数据）。
        if !drafts
            .iter()
            .any(|record| spec_id(&record.spec) == spec_id(spec))
        {
            *current = None;
        }
    }
    if current.is_none() {
        if let Some(record) = drafts.first() {
            *current = Some(normalize_timeline(&record.spec, None));
        }
    }
    Ok(editor_data(&drafts, &published, &assets, current.as_ref()))
}

// ---------------------------------------------------------------------------
// worker 后端接口
// ---------------------------------------------------------------------------

/// worker 独占的编辑域端口。
///
/// 生产实现是 [`PackageEditorBackend`]（`Store` + `logic::editing` + `logic::archive` 的
/// 唯一使用点）；单测注入假实现，**默认不打开 Store、不弹 rfd、不 spawn ffprobe**。
pub trait EditorBackend: Send {
    /// 读取草稿列表 + 当前草稿（打开最近草稿）。
    fn refresh(&mut self) -> Result<EditorData, String>;
    /// 新建并保存草稿（`createEvent`）。
    fn new_draft(&mut self) -> Result<EditorReply, String>;
    /// 打开指定草稿（不存在时返回上游文案）。
    fn open_draft(&mut self, id: &str) -> Result<EditorReply, String>;
    /// 导入 `.too-event` 作品包并打开导入后的草稿。
    fn import_package(&mut self) -> Result<EditorReply, String>;
    /// 添加视频：`paths = None` 时弹 rfd；`Some` 直接用给定文件（测试/拖放）。
    fn add_video(&mut self, paths: Option<Vec<String>>) -> Result<EditorReply, String>;
    /// 删除视频片段。
    fn delete_clip(&mut self, clip_id: &str) -> Result<EditorReply, String>;
    /// 删除动作。
    fn delete_action(&mut self, action_id: &str) -> Result<EditorReply, String>;
    /// 调整片段顺序（`direction` 为 -1/+1）。
    fn reorder_clip(&mut self, clip_id: &str, direction: i32) -> Result<EditorReply, String>;
    /// 保存当前草稿（`draft.save`）。
    fn save(&mut self) -> Result<EditorReply, String>;
    /// 另存为作品包（`.toodesktop.zip` / `.too-event`）。
    fn export_as(&mut self) -> Result<EditorReply, String>;
    /// 退出收尾。
    fn shutdown(&mut self) -> Result<(), String>;
}

/// 生产后端：真实 `Store` + 编辑域 + 作品包；只在 worker 线程持有。
pub struct PackageEditorBackend {
    root: PathBuf,
    store: Option<Store>,
    open_error: Option<String>,
    /// 当前编辑中的草稿（`normalizeTimeline` 后的编辑副本；保存成功后与库一致）。
    current: Option<Value>,
}

impl PackageEditorBackend {
    /// 按数据根构造（不打开 Store、不建目录；首次命令才打开）。
    pub fn for_data_dir(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
            store: None,
            open_error: None,
            current: None,
        }
    }

    /// 生产构造：应用数据目录。
    pub fn new() -> Self {
        Self::for_data_dir(crate::logic::models::data_dir())
    }

    /// 打开 Store（幂等；失败时缓存同一个错误，不重试）。
    fn ensure_store(&mut self) -> Result<(), String> {
        if self.store.is_some() {
            return Ok(());
        }
        if let Some(error) = &self.open_error {
            return Err(error.clone());
        }
        match Store::open(&self.root) {
            Ok(store) => {
                eprintln!(
                    "[show-editor] worker 已打开编辑域 Store：{}",
                    store.path().display()
                );
                self.store = Some(store);
                Ok(())
            }
            Err(error) => {
                let message = format!("编辑域数据不可用：{}", error.message);
                self.open_error = Some(message.clone());
                Err(message)
            }
        }
    }

    fn store_ref(&self) -> Result<&Store, String> {
        self.store.as_ref().ok_or_else(|| {
            self.open_error
                .clone()
                .unwrap_or_else(|| MSG_NO_DRAFT.into())
        })
    }

    fn current_spec(&self) -> Result<Value, String> {
        self.current.clone().ok_or_else(|| MSG_NO_DRAFT.to_string())
    }

    /// 读出当前编辑域数据。
    fn data(&mut self) -> Result<EditorData, String> {
        self.ensure_store()?;
        let store = self.store_ref()?;
        let mut current = self.current.clone();
        let data = load_data(store, &mut current)?;
        self.current = current;
        Ok(data)
    }

    /// 读草稿 + 素材（保存/导出前用）。
    fn read_state(&self) -> Result<(Vec<DraftRecord>, Vec<Value>), String> {
        let store = self.store_ref()?;
        let drafts = store.drafts(false).map_err(|error| error.message)?;
        let assets = store.assets(false).map_err(|error| error.message)?;
        Ok((drafts, assets))
    }

    /// 保存一个候选草稿：只有整份 `draft.save` 成功后才替换 worker 内当前草稿。
    ///
    /// 与上游编辑器一致，保存前先 `normalize_timeline`（打开旧草稿时一次性分配轨道；
    /// 之后时间编辑不再重排）。失败时内存与库都保持原样（`Store::save_draft` 为单条
    /// `INSERT OR REPLACE`，且先过 `validate_draft_spec`），因此不会出现半写草稿。
    fn commit(&mut self, next: Value) -> Result<(), String> {
        self.ensure_store()?;
        let next = normalize_timeline(&next, None);
        validate_draft_spec(&next).map_err(|error| error.message)?;
        let store = self.store_ref()?;
        store.save_draft(&next).map_err(|error| error.message)?;
        self.current = Some(next);
        Ok(())
    }

    fn reply(&mut self, message: Option<String>) -> Result<EditorReply, String> {
        let data = self.data()?;
        Ok(EditorReply {
            data,
            message,
            select_clip: None,
            seek_ms: None,
        })
    }

    /// 新建草稿对象（不保存）。
    fn fresh_draft(&self) -> Result<Value, String> {
        let (drafts, _) = self.read_state()?;
        let names = drafts
            .iter()
            .map(|record| spec_name(&record.spec))
            .collect::<Vec<_>>();
        Ok(new_draft_spec(&default_draft_name(&names)))
    }

    /// `import_package_at`：直接按路径导入作品包（对话框路径由调用方提供）。
    pub fn import_package_at(&mut self, path: &Path) -> Result<EditorReply, String> {
        self.ensure_store()?;
        let outcome = {
            let store = self.store_ref()?;
            archive::import_package(store, path, &archive::SystemProbe, &NoopObserver)
                .map_err(|error| error.message)?
        };
        match outcome {
            ImportOutcome::Cancelled => self.reply(None),
            ImportOutcome::Imported {
                source,
                name,
                draft_id,
                ..
            } => {
                let record = {
                    let store = self.store_ref()?;
                    store
                        .drafts(false)
                        .map_err(|error| error.message)?
                        .into_iter()
                        .find(|record| spec_id(&record.spec) == Some(draft_id.as_str()))
                        .ok_or_else(|| "作品或草稿不存在，请刷新列表".to_string())?
                };
                self.current = Some(normalize_timeline(&record.spec, None));
                let message = if source == PackageSource::Published {
                    format!("已导入“{name}”，可直接播放或继续编辑。")
                } else {
                    format!("已导入“{name}”，可在草稿中继续编辑。")
                };
                self.reply(Some(message))
            }
        }
    }

    /// `export_as_to`：保存草稿后把作品包写到指定路径。
    pub fn export_as_to(&mut self, destination: &Path) -> Result<EditorReply, String> {
        self.ensure_store()?;
        let spec = self.current_spec()?;
        let id = spec_id(&spec)
            .ok_or_else(|| MSG_NO_DRAFT.to_string())?
            .to_string();
        // 导出冻结的是库里的草稿 → 先写回，避免导出旧版本。
        self.commit(spec)?;
        let outcome = {
            let store = self.store_ref()?;
            archive::export_package(store, PackageSource::Draft, &id, destination, &NoopObserver)
                .map_err(|error| error.message)?
        };
        match outcome {
            archive::ExportOutcome::Cancelled => self.reply(None),
            archive::ExportOutcome::Exported { name, .. } => {
                let file = destination
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("作品包");
                eprintln!("[show-editor] 作品包已写出：{file}");
                self.reply(Some(format!("“{name}”已导出，作品包包含编排与引用素材。")))
            }
        }
    }
}

impl Default for PackageEditorBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorBackend for PackageEditorBackend {
    fn refresh(&mut self) -> Result<EditorData, String> {
        self.data()
    }

    fn new_draft(&mut self) -> Result<EditorReply, String> {
        self.ensure_store()?;
        let spec = self.fresh_draft()?;
        let draft_id = spec_id(&spec).unwrap_or_default().to_string();
        self.commit(spec.clone())?;
        let mut reply = self.reply(None)?;
        reply.select_clip = None;
        reply.seek_ms = Some(0.0);
        eprintln!("[show-editor] 新建草稿 {draft_id}");
        Ok(reply)
    }

    fn open_draft(&mut self, id: &str) -> Result<EditorReply, String> {
        self.ensure_store()?;
        let (drafts, _) = self.read_state()?;
        let record = drafts
            .into_iter()
            .find(|record| spec_id(&record.spec) == Some(id))
            .ok_or_else(|| "作品或草稿不存在，请刷新列表".to_string())?;
        self.current = Some(normalize_timeline(&record.spec, None));
        let mut reply = self.reply(None)?;
        reply.seek_ms = Some(0.0);
        Ok(reply)
    }

    fn import_package(&mut self) -> Result<EditorReply, String> {
        let Some(path) = rfd_pick_package() else {
            return self.reply(None);
        };
        self.import_package_at(&path)
    }

    fn add_video(&mut self, paths: Option<Vec<String>>) -> Result<EditorReply, String> {
        let picked = match paths {
            Some(paths) => paths,
            None => rfd_pick_videos().unwrap_or_default(),
        };
        if picked.is_empty() {
            return self.reply(None);
        }
        self.ensure_store()?;
        let imported = {
            let store = self.store_ref()?;
            AssetService::new(store)
                .import_files(&picked)
                .map_err(|error| error.message)?
        };
        let assets = {
            let store = self.store_ref()?;
            store.assets(false).map_err(|error| error.message)?
        };
        // 没有打开的草稿时先建一份（用户点的是编辑器里的「添加视频」）。
        let mut spec = match self.current.clone() {
            Some(spec) => spec,
            None => self.fresh_draft()?,
        };
        let mut added = 0usize;
        for asset in &imported {
            let value = serde_json::to_value(asset)
                .map_err(|error| format!("素材数据无法读取：{error}"))?;
            if value.get("kind").and_then(Value::as_str) != Some("video") {
                continue;
            }
            let result = insert_video_clip(&spec, &value, None, Some(&assets), None)
                .map_err(|error| error.message)?;
            spec = result.spec;
            added += 1;
        }
        if added == 0 {
            return Err("没有导入可用的视频素材".to_string());
        }
        self.commit(spec)?;
        let mut reply = self.reply(Some(format!("已添加 {added} 个视频片段")))?;
        reply.seek_ms = Some(0.0);
        Ok(reply)
    }

    fn delete_clip(&mut self, clip_id: &str) -> Result<EditorReply, String> {
        self.ensure_store()?;
        let spec = self.current_spec()?;
        let assets = {
            let store = self.store_ref()?;
            store.assets(false).map_err(|error| error.message)?
        };
        let result = delete_video_clip(&spec, clip_id, false, Some(&assets), None)
            .map_err(|error| error.message)?;
        self.commit(result.spec)?;
        let mut reply = self.reply(None)?;
        reply.select_clip = result.selected_id;
        reply.seek_ms = Some(result.seek_ms);
        Ok(reply)
    }

    fn delete_action(&mut self, action_id: &str) -> Result<EditorReply, String> {
        let spec = self.current_spec()?;
        let next = crate::logic::editing::action::delete_action(&spec, action_id, None)
            .map_err(|error| error.message)?;
        self.commit(next)?;
        self.reply(None)
    }

    fn reorder_clip(&mut self, clip_id: &str, direction: i32) -> Result<EditorReply, String> {
        self.ensure_store()?;
        let spec = self.current_spec()?;
        let clips = video_clips(&spec);
        let Some(index) = clips
            .iter()
            .position(|clip| string_of(clip, "id") == clip_id)
        else {
            return self.reply(None);
        };
        let target = index as i32 + direction;
        if target < 0 || target >= clips.len() as i32 {
            return self.reply(None);
        }
        let assets = {
            let store = self.store_ref()?;
            store.assets(false).map_err(|error| error.message)?
        };
        let next = reorder_video_clip(&spec, clip_id, target as usize, Some(&assets), None)
            .map_err(|error| error.message)?;
        self.commit(next)?;
        let mut reply = self.reply(None)?;
        reply.select_clip = Some(clip_id.to_string());
        Ok(reply)
    }

    fn save(&mut self) -> Result<EditorReply, String> {
        let spec = self.current_spec()?;
        self.commit(spec)?;
        self.reply(Some(MSG_SAVED.to_string()))
    }

    fn export_as(&mut self) -> Result<EditorReply, String> {
        self.ensure_store()?;
        let spec = self.current_spec()?;
        let id = spec_id(&spec)
            .ok_or_else(|| MSG_NO_DRAFT.to_string())?
            .to_string();
        // 先按当前编辑内容保存，再冻结导出（两处代码路径一致）。
        self.commit(spec)?;
        let suggested = {
            let store = self.store_ref()?;
            archive::export_file_name(store, PackageSource::Draft, &id)
                .map_err(|error| error.message)?
        };
        let Some(destination) = rfd_save_package(&suggested) else {
            return self.reply(None);
        };
        self.export_as_to(&destination)
    }

    fn shutdown(&mut self) -> Result<(), String> {
        // rusqlite 连接在 Drop 时关闭；worker 线程退出前释放即可。
        self.store = None;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 文件对话框（只在 worker 线程调用，UI 不阻塞）
// ---------------------------------------------------------------------------

/// 选择 `.too-event` / `.toodesktop.zip` 作品包。
fn rfd_pick_package() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("导入作品包")
        .add_filter("TooDesktop 作品包", &["zip", "too-event"])
        .pick_file()
}

/// 选择要添加的视频素材（可多选）。
fn rfd_pick_videos() -> Option<Vec<String>> {
    let files = rfd::FileDialog::new()
        .set_title("选择视频素材")
        .add_filter("视频", &["mp4", "webm", "mov"])
        .pick_files()?;
    Some(
        files
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
    )
}

/// 另存为作品包。
fn rfd_save_package(suggested_name: &str) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("另存为作品包")
        .set_file_name(suggested_name)
        .add_filter("TooDesktop 作品包", &["zip"])
        .save_file()
}

// ---------------------------------------------------------------------------
// worker（命令队列 + 事件）
// ---------------------------------------------------------------------------

/// 用户操作类型（事件里回传，UI 用来标记/文案）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorOp {
    /// 新建草稿。
    NewDraft,
    /// 打开草稿。
    OpenDraft,
    /// 导入作品包。
    ImportPackage,
    /// 添加视频。
    AddVideo,
    /// 删除片段。
    DeleteClip,
    /// 删除动作。
    DeleteAction,
    /// 调整片段顺序。
    ReorderClip,
    /// 保存草稿。
    Save,
    /// 另存为作品包。
    ExportAs,
}

impl EditorOp {
    /// 诊断日志用名称。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NewDraft => "new-draft",
            Self::OpenDraft => "open-draft",
            Self::ImportPackage => "import-package",
            Self::AddVideo => "add-video",
            Self::DeleteClip => "delete-clip",
            Self::DeleteAction => "delete-action",
            Self::ReorderClip => "reorder-clip",
            Self::Save => "save",
            Self::ExportAs => "export-as",
        }
    }

    /// 进行中的中文提示（UI 状态行）。
    pub const fn busy_text(self) -> &'static str {
        match self {
            Self::NewDraft => "正在新建演出…",
            Self::OpenDraft => "正在打开草稿…",
            Self::ImportPackage => "正在导入作品包…",
            Self::AddVideo => "正在导入视频…",
            Self::DeleteClip => "正在删除片段…",
            Self::DeleteAction => "正在删除动作…",
            Self::ReorderClip => "正在调整顺序…",
            Self::Save => "正在保存…",
            Self::ExportAs => "正在导出作品包…",
        }
    }
}

/// UI → worker 的命令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorCommand {
    /// 重新读取草稿列表 + 打开最近草稿（进入屏幕）。
    Refresh,
    /// 新建并保存草稿（`createEvent`）。
    NewDraft,
    /// 打开指定草稿。
    OpenDraft {
        /// 草稿 id。
        id: String,
    },
    /// 导入 `.too-event` 作品包。
    ImportPackage,
    /// 添加视频（`paths = None` 时由 worker 弹 rfd）。
    AddVideo {
        /// 显式文件路径（测试/拖放；UI 传 `None`）。
        paths: Option<Vec<String>>,
    },
    /// 删除视频片段。
    DeleteClip {
        /// 片段 id。
        clip_id: String,
    },
    /// 删除动作。
    DeleteAction {
        /// 动作 id。
        action_id: String,
    },
    /// 调整片段顺序（-1 上移 / +1 下移）。
    ReorderClip {
        /// 片段 id。
        clip_id: String,
        /// 方向。
        direction: i32,
    },
    /// 保存当前草稿。
    Save,
    /// 另存为作品包。
    ExportAs,
    /// 退出收尾。
    Shutdown,
}

impl EditorCommand {
    /// 对应的用户操作（`Refresh`/`Shutdown` 无）。
    pub const fn op(&self) -> Option<EditorOp> {
        match self {
            Self::Refresh | Self::Shutdown => None,
            Self::NewDraft => Some(EditorOp::NewDraft),
            Self::OpenDraft { .. } => Some(EditorOp::OpenDraft),
            Self::ImportPackage => Some(EditorOp::ImportPackage),
            Self::AddVideo { .. } => Some(EditorOp::AddVideo),
            Self::DeleteClip { .. } => Some(EditorOp::DeleteClip),
            Self::DeleteAction { .. } => Some(EditorOp::DeleteAction),
            Self::ReorderClip { .. } => Some(EditorOp::ReorderClip),
            Self::Save => Some(EditorOp::Save),
            Self::ExportAs => Some(EditorOp::ExportAs),
        }
    }
}

/// worker → UI 的事件。
#[derive(Debug, Clone, PartialEq)]
pub enum EditorEvent {
    /// 纯刷新结果。
    Snapshot {
        /// 命令序号。
        seq: u64,
        /// 读取结果（错误为可直接展示的中文文案）。
        data: Result<EditorData, String>,
    },
    /// 用户操作结果（成功回执里带最新数据与提示）。
    Op {
        /// 命令序号。
        seq: u64,
        /// 操作类型。
        op: EditorOp,
        /// 操作结果。
        result: Result<EditorReply, String>,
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
    command: EditorCommand,
}

type BackendFactory = Box<dyn FnOnce() -> Result<Box<dyn EditorBackend>, String> + Send>;
type Wake = Box<dyn Fn() + Send + Sync>;

/// 单 worker 句柄：UI 线程只持有它。
pub struct EditorWorker {
    sender: Option<Sender<WorkerMessage>>,
    events: Option<Receiver<EditorEvent>>,
    handle: Option<JoinHandle<()>>,
    factory: Option<BackendFactory>,
    wake: Option<Wake>,
    next_seq: u64,
    shutdown_sent: bool,
}

impl EditorWorker {
    /// 生产构造：首次 `enqueue` 时在 worker 线程打开编辑域。
    ///
    /// `wake` 在 worker 产生事件时调用（主窗口传 `egui::Context::request_repaint` 的克隆），
    /// 保证窗口隐藏/最小化时也能被事件唤醒。
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::with_factory(
            Box::new(|| Ok(Box::new(PackageEditorBackend::new()) as Box<dyn EditorBackend>)),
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
    /// 首次调用启动 worker 线程（只 spawn 线程；Store/编辑域在 worker 里打开）。
    /// 本调用只做一次 mpsc send：不打开 Store、不弹对话框、不读数据库。
    pub fn enqueue(&mut self, command: EditorCommand) -> Result<u64, String> {
        self.ensure_started()?;
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        let sent = {
            let sender = self
                .sender
                .as_ref()
                .ok_or_else(|| "演出编辑器 worker 未启动".to_string())?;
            sender.send(WorkerMessage { seq, command })
        };
        match sent {
            Ok(()) => Ok(seq),
            Err(_) => {
                self.sender = None;
                Err("演出编辑器 worker 已退出".to_string())
            }
        }
    }

    /// 非阻塞读取一条事件（UI 每帧调用）。
    pub fn try_recv(&mut self) -> Option<EditorEvent> {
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
                    command: EditorCommand::Shutdown,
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
            return Err("演出编辑器 worker 已关闭".to_string());
        }
        let Some(factory) = self.factory.take() else {
            return Err("演出编辑器 worker 已启动".to_string());
        };
        let Some(wake) = self.wake.take() else {
            return Err("演出编辑器 worker 已启动".to_string());
        };
        let (command_tx, command_rx) = mpsc::channel::<WorkerMessage>();
        let (event_tx, event_rx) = mpsc::channel::<EditorEvent>();
        let handle = thread::Builder::new()
            .name("too-show-editor-worker".to_string())
            .spawn(move || worker_main(command_rx, event_tx, factory, wake))
            .map_err(|error| format!("演出编辑器 worker 启动失败：{error}"))?;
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

/// 待执行命令队列：刷新只留最新一条，重复保存去重，Shutdown 清空队列。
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
            EditorCommand::Shutdown => {
                self.pending.clear();
                self.shutdown = Some(message.seq);
                true
            }
            EditorCommand::Refresh => {
                self.pending
                    .retain(|pending| !matches!(pending.command, EditorCommand::Refresh));
                self.pending.push(message);
                true
            }
            EditorCommand::Save => {
                if self
                    .pending
                    .iter()
                    .any(|pending| matches!(pending.command, EditorCommand::Save))
                {
                    return false;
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
    event_tx: Sender<EditorEvent>,
    factory: BackendFactory,
    wake: Wake,
) {
    let mut backend: Option<Box<dyn EditorBackend>> = None;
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
            send_event(&event_tx, &wake, EditorEvent::Shutdown { seq, error });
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
                    Err(error) => Some(format!("演出编辑器后台不可用：{error}")),
                },
                None => Some(
                    open_failure
                        .clone()
                        .unwrap_or_else(|| "演出编辑器后台不可用".to_string()),
                ),
            };
            if let Some(message) = failure {
                open_failure = Some(message.clone());
                send_event(&event_tx, &wake, EditorEvent::Error { seq, message });
                continue;
            }
        }

        if let Some(backend) = backend.as_mut() {
            execute(backend.as_mut(), message, &event_tx, &wake);
        }
    }
}

fn execute(
    backend: &mut dyn EditorBackend,
    message: WorkerMessage,
    event_tx: &Sender<EditorEvent>,
    wake: &Wake,
) {
    let seq = message.seq;
    match message.command {
        EditorCommand::Refresh => {
            let data = backend.refresh();
            send_event(event_tx, wake, EditorEvent::Snapshot { seq, data });
        }
        EditorCommand::Shutdown => {}
        command => {
            let Some(op) = command.op() else {
                return;
            };
            let result = match command {
                EditorCommand::NewDraft => backend.new_draft(),
                EditorCommand::OpenDraft { id } => backend.open_draft(&id),
                EditorCommand::ImportPackage => backend.import_package(),
                EditorCommand::AddVideo { paths } => backend.add_video(paths),
                EditorCommand::DeleteClip { clip_id } => backend.delete_clip(&clip_id),
                EditorCommand::DeleteAction { action_id } => backend.delete_action(&action_id),
                EditorCommand::ReorderClip { clip_id, direction } => {
                    backend.reorder_clip(&clip_id, direction)
                }
                EditorCommand::Save => backend.save(),
                EditorCommand::ExportAs => backend.export_as(),
                EditorCommand::Refresh | EditorCommand::Shutdown => unreachable!("已在上方处理"),
            };
            send_event(event_tx, wake, EditorEvent::Op { seq, op, result });
        }
    }
}

fn send_event(event_tx: &Sender<EditorEvent>, wake: &Wake, event: EditorEvent) {
    if event_tx.send(event).is_ok() {
        (wake)();
    }
}

// ---------------------------------------------------------------------------
// 测试（默认不 spawn ffprobe、不弹 rfd；作品包错误路径不写草稿）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    fn temp_dir(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "show-editor-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn backend(tag: &str) -> PackageEditorBackend {
        PackageEditorBackend::for_data_dir(temp_dir(tag))
    }

    /// 已打开 Store 的后端（测试直接读库校验，不经过 rfd）。
    fn backend_with_store(tag: &str) -> PackageEditorBackend {
        let mut backend = backend(tag);
        backend.ensure_store().unwrap();
        backend
    }

    fn video_asset(store: &Store, id: &str, name: &str, duration_ms: u64) {
        // 与真实导入一样把素材文件放到位（`Store::save_draft` 会做素材预检）。
        let assets = store.root().join("assets");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::write(assets.join("video.mp4"), b"fake-video").unwrap();
        store
            .insert_asset(
                id,
                "video.mp4",
                &json!({
                    "id": id,
                    "name": name,
                    "kind": "video",
                    "bytes": 1024,
                    "width": 1280,
                    "height": 720,
                    "durationMs": duration_ms,
                    "createdAt": "2026-11-29T04:00:00.000Z",
                    "url": format!("too-asset://media/{id}"),
                    "thumbnail": format!("too-asset://thumb/{id}"),
                    "source": "import"
                }),
            )
            .unwrap();
    }

    fn draft_with_clip(store: &Store, name: &str, asset_id: &str) -> Value {
        let clip = json!({
            "id": new_uuid(),
            "assetId": asset_id,
            "atMs": 0,
            "inMs": 0,
            "durationMs": 3000,
        });
        let spec = json!({
            "id": new_uuid(),
            "name": name,
            "assetId": asset_id,
            "videoClips": [clip],
            "videoEditing": { "autoJoin": true, "tailMs": 0, "gapFill": "hold" },
            "durationMs": 3000,
            "actions": [create_action("show-desktop", 0.0)],
            "fit": "cover",
            "muted": true,
        });
        let spec = normalize_timeline(&spec, None);
        store.save_draft(&spec).unwrap();
        spec
    }

    // -- 编辑域适配（纯函数） --------------------------------------------

    #[test]
    fn default_draft_name_matches_upstream_numbering() {
        assert_eq!(default_draft_name(&[]), "新的桌面演出");
        assert_eq!(
            default_draft_name(&["别的作品".into(), "新的桌面演出".into()]),
            "新的桌面演出 2"
        );
        assert_eq!(
            default_draft_name(&[
                "新的桌面演出".into(),
                "新的桌面演出 2".into(),
                "新的桌面演出 3".into()
            ]),
            "新的桌面演出 4"
        );
    }

    #[test]
    fn new_draft_spec_matches_upstream_create_event() {
        let spec = new_draft_spec("新的桌面演出");
        assert_eq!(spec["durationMs"], json!(8000));
        assert_eq!(spec["fit"], json!("cover"));
        assert_eq!(spec["muted"], json!(true));
        assert_eq!(spec["assetId"], Value::Null);
        assert_eq!(spec["actions"].as_array().unwrap().len(), 1);
        assert_eq!(spec["actions"][0]["kind"], json!("show-desktop"));
        validate_draft_spec(&spec).expect("上游 createEvent 草稿必须通过 draftSchema");
    }

    #[test]
    fn draft_view_derives_timeline_and_physics_from_edit_domain() {
        let asset = json!({
            "id": "123e4567-e89b-12d3-a456-426614174000",
            "name": "街景.mp4",
            "kind": "video",
            "durationMs": 5000
        });
        let mut spec = new_draft_spec("测试演出");
        let clips = json!([{
            "id": new_uuid(),
            "assetId": asset["id"].clone(),
            "atMs": 0,
            "inMs": 0,
            "durationMs": 2500
        }]);
        spec["videoClips"] = clips;
        spec["assetId"] = asset["id"].clone();
        spec["durationMs"] = json!(5000);
        spec["actions"] = json!([create_action("icons-fall", 500.0)]);
        let spec = normalize_timeline(&spec, None);
        let view = draft_view(&spec, &[asset], true);
        assert_eq!(view.name, "测试演出");
        assert_eq!(view.clips.len(), 1);
        assert_eq!(view.clips[0].asset_name, "街景");
        assert_eq!(view.actions.len(), 1);
        let action = &view.actions[0];
        assert_eq!(action.label, "自由落体");
        assert!(action.span_ms > 0.0);
        let physics = action.physics.as_ref().expect("icons-fall 必须有物理参数");
        assert_eq!(physics.preset_name, "自由落体");
        assert_eq!(physics.style_name, "稳定移动");
        assert_eq!(physics.order_name, "从上到下");
        assert!(view.published);
        assert!(view.issues.is_empty(), "{:?}", view.issues);
    }

    #[test]
    fn draft_view_falls_back_to_black_gap_fill_like_inspector() {
        let spec = new_draft_spec("新的桌面演出");
        let view = draft_view(&spec, &[], false);
        assert_eq!(view.gap_fill, "black", "属性面板缺省按黑场显示");
        let mut with_hold = spec.clone();
        with_hold["videoEditing"] = json!({ "autoJoin": true, "tailMs": 0, "gapFill": "hold" });
        assert_eq!(draft_view(&with_hold, &[], false).gap_fill, "hold");
    }

    #[test]
    fn selection_summary_reports_window_and_force_parameters() {
        let mut spec = new_draft_spec("参数");
        spec["actions"] = json!([
            create_action("window-open", 0.0),
            create_action("force-field", 100.0)
        ]);
        let spec = normalize_timeline(&spec, None);
        let view = draft_view(&spec, &[], false);
        let window_id = view
            .actions
            .iter()
            .find(|action| action.kind == "window-open")
            .unwrap()
            .id
            .clone();
        let summary = view.selection_summary(&window_id).expect("窗口动作摘要");
        assert!(summary.contains("窗口动作"), "{summary}");
        assert!(summary.contains("20%,15%"), "{summary}");
        let force_id = view
            .actions
            .iter()
            .find(|action| action.kind == "force-field")
            .unwrap()
            .id
            .clone();
        let force = view.selection_summary(&force_id).expect("力场摘要");
        assert!(force.contains("定向推力"), "{force}");
    }

    #[test]
    fn friendly_asset_name_strips_extension_only() {
        assert_eq!(friendly_asset_name("街景.mp4"), "街景");
        assert_eq!(friendly_asset_name("没有扩展名"), "没有扩展名");
    }

    // -- 生产后端（临时 Store，无对话框） --------------------------------

    #[test]
    fn new_draft_saves_and_opens_normalized_timeline() {
        let mut backend = backend_with_store("new");
        let reply = backend.new_draft().unwrap();
        let current = reply.data.current.expect("新建后应打开草稿");
        assert_eq!(current.name, "新的桌面演出");
        assert_eq!(current.duration_ms, 8000.0);
        assert_eq!(current.actions.len(), 1);
        assert_eq!(current.actions[0].label, "显示桌面");
        assert_eq!(current.tracks.len(), 1, "normalizeTimeline 分配窗口轨道");
        assert_eq!(reply.data.drafts.len(), 1);
        assert_eq!(reply.data.drafts[0].status, "草稿");
        // 再建一份：名称递增（上游 NewEventDialog 的命名规则）。
        let second = backend.new_draft().unwrap();
        assert_eq!(second.data.current.unwrap().name, "新的桌面演出 2");
        assert_eq!(second.data.drafts.len(), 2);
    }

    #[test]
    fn refresh_opens_most_recent_draft_and_marks_published() {
        let mut backend = backend_with_store("refresh");
        let video_id = "123e4567-e89b-12d3-a456-426614174000";
        {
            let store = backend.store_ref().unwrap();
            video_asset(store, video_id, "街景.mp4", 5000);
            draft_with_clip(store, "已发布的作品", video_id);
        }
        let spec = backend
            .store_ref()
            .unwrap()
            .drafts(false)
            .unwrap()
            .remove(0)
            .spec;
        backend.store_ref().unwrap().publish(&spec).unwrap();
        let data = backend.refresh().unwrap();
        assert_eq!(data.drafts.len(), 1);
        assert_eq!(data.drafts[0].status, "已发布");
        assert_eq!(data.drafts[0].action_count, 1);
        let current = data.current.expect("刷新后应打开最近草稿");
        assert!(current.published);
        assert_eq!(current.clips.len(), 1);
    }

    #[test]
    fn open_unknown_draft_reports_upstream_text() {
        let mut backend = backend_with_store("open-missing");
        let error = backend
            .open_draft("123e4567-e89b-12d3-a456-426614174000")
            .unwrap_err();
        assert_eq!(error, "作品或草稿不存在，请刷新列表");
    }

    #[test]
    fn delete_clip_saves_and_reports_next_selection() {
        let mut backend = backend_with_store("delete-clip");
        let video_id = "123e4567-e89b-12d3-a456-426614174000";
        {
            let store = backend.store_ref().unwrap();
            video_asset(store, video_id, "街景.mp4", 5000);
            draft_with_clip(store, "带片段", video_id);
        }
        let data = backend.refresh().unwrap();
        let current = data.current.expect("刷新应打开草稿");
        let clip_id = current.clips[0].id.clone();
        let reply = backend.delete_clip(&clip_id).unwrap();
        let current = reply.data.current.expect("删除后仍有草稿");
        assert!(current.clips.is_empty());
        assert_eq!(reply.seek_ms, Some(0.0));
        // 库里的草稿同样已删除（保存成功）。
        let stored = backend
            .store_ref()
            .unwrap()
            .drafts(false)
            .unwrap()
            .remove(0);
        assert_eq!(
            stored.spec["videoClips"].as_array().map(Vec::len),
            Some(0),
            "删除片段必须写回库"
        );
    }

    #[test]
    fn reorder_clip_swaps_and_saves() {
        let mut backend = backend_with_store("reorder");
        let video_id = "123e4567-e89b-12d3-a456-426614174000";
        backend.ensure_store().unwrap();
        {
            let store = backend.store_ref().unwrap();
            video_asset(store, video_id, "街景.mp4", 8000);
            let spec = json!({
                "id": new_uuid(),
                "name": "两段",
                "assetId": video_id,
                "videoClips": [
                    { "id": new_uuid(), "assetId": video_id, "atMs": 0, "inMs": 0, "durationMs": 1000 },
                    { "id": new_uuid(), "assetId": video_id, "atMs": 1000, "inMs": 1000, "durationMs": 2000 }
                ],
                "videoEditing": { "autoJoin": true, "tailMs": 0, "gapFill": "hold" },
                "durationMs": 3000,
                "actions": [create_action("show-desktop", 0.0)],
                "fit": "cover",
                "muted": true,
            });
            let spec = normalize_timeline(&spec, None);
            store.save_draft(&spec).unwrap();
        }
        let data = backend.refresh().unwrap();
        let clips = data.current.unwrap().clips;
        let first_id = clips[0].id.clone();
        let first_asset_duration = clips[0].duration_ms;
        let reply = backend.reorder_clip(&first_id, 1).unwrap();
        let reordered = reply.data.current.unwrap().clips;
        assert_eq!(reordered.len(), 2);
        assert_eq!(reordered[1].id, first_id, "方向 +1 应移到第二段");
        assert_eq!(reordered[1].duration_ms, first_asset_duration);
        let stored = backend
            .store_ref()
            .unwrap()
            .drafts(false)
            .unwrap()
            .remove(0);
        assert_eq!(stored.spec["videoClips"][1]["id"], json!(first_id));
    }

    #[test]
    fn delete_action_saves_via_edit_domain() {
        let mut backend = backend_with_store("delete-action");
        backend.new_draft().unwrap();
        let current = backend.current_spec().unwrap();
        let action_id = current["actions"][0]["id"].as_str().unwrap().to_string();
        let reply = backend.delete_action(&action_id).unwrap();
        let current = reply.data.current.unwrap();
        assert!(current.actions.is_empty());
        assert_eq!(
            current.duration_ms, 8000.0,
            "没有 videoEditing 时不重算时长"
        );
        let stored = backend
            .store_ref()
            .unwrap()
            .drafts(false)
            .unwrap()
            .remove(0);
        assert_eq!(stored.spec["actions"].as_array().map(Vec::len), Some(0));
    }

    #[test]
    fn save_writes_current_draft_and_returns_upstream_message() {
        let mut backend = backend_with_store("save");
        backend.new_draft().unwrap();
        let reply = backend.save().unwrap();
        assert_eq!(reply.message.as_deref(), Some(MSG_SAVED));
        assert_eq!(reply.data.drafts.len(), 1);
    }

    #[test]
    fn broken_package_import_leaves_no_draft_behind() {
        let mut backend = backend_with_store("broken-package");
        backend.ensure_store().unwrap();
        let path = backend.root.join("broken.zip");
        std::fs::write(&path, b"not a zip").unwrap();
        let error = backend.import_package_at(&path).unwrap_err();
        assert!(!error.is_empty());
        let drafts = backend.store_ref().unwrap().drafts(false).unwrap();
        assert!(drafts.is_empty(), "导入失败不得写入半份草稿");
    }

    #[test]
    fn failed_save_keeps_previous_draft_and_in_memory_state() {
        let mut backend = backend_with_store("rollback");
        let video_id = "123e4567-e89b-12d3-a456-426614174000";
        {
            let store = backend.store_ref().unwrap();
            video_asset(store, video_id, "街景.mp4", 5000);
            draft_with_clip(store, "不可半写", video_id);
        }
        backend.refresh().unwrap();
        let before = backend.current_spec().unwrap();
        let action_id = before["actions"][0]["id"].as_str().unwrap().to_string();
        // 删掉素材文件：下一次 `draft.save` 的素材预检会失败（写库不会发生）。
        std::fs::remove_file(backend.root.join("assets").join("video.mp4")).unwrap();
        let error = backend.delete_action(&action_id).unwrap_err();
        assert!(!error.is_empty());
        assert_eq!(
            backend.current_spec().unwrap()["actions"]
                .as_array()
                .map(Vec::len),
            Some(1),
            "保存失败后内存中的当前草稿必须保持原样"
        );
        let stored = backend
            .store_ref()
            .unwrap()
            .drafts(false)
            .unwrap()
            .remove(0);
        assert_eq!(
            stored.spec["actions"].as_array().map(Vec::len),
            Some(1),
            "保存失败后库里不得出现半写草稿"
        );
    }

    #[test]
    fn export_as_writes_package_and_reports_upstream_message() {
        let mut backend = backend_with_store("export");
        let video_id = "123e4567-e89b-12d3-a456-426614174000";
        backend.ensure_store().unwrap();
        {
            let store = backend.store_ref().unwrap();
            video_asset(store, video_id, "街景.mp4", 5000);
            draft_with_clip(store, "导出我", video_id);
        }
        // 素材文件与缩略图必须存在（导出会做 SHA-256 与尺寸校验）。
        let assets_dir = backend.root.join("assets");
        let videos_dir = temp_dir("export-media");
        std::fs::write(videos_dir.join("video.mp4"), b"fake-video").unwrap();
        let thumbnail = videos_dir.join("thumb.png");
        let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]));
        image.save(&thumbnail).unwrap();
        std::fs::create_dir_all(&assets_dir).unwrap();
        std::fs::copy(videos_dir.join("video.mp4"), assets_dir.join("video.mp4")).unwrap();
        std::fs::copy(&thumbnail, assets_dir.join("video.thumb.png")).unwrap();
        let data = backend.refresh().unwrap();
        assert_eq!(data.drafts.len(), 1);
        let destination = backend.root.join("out.toodesktop.zip");
        let reply = backend.export_as_to(&destination).unwrap();
        let message = reply.message.expect("导出成功提示");
        assert!(message.contains("已导出"), "{message}");
        let bytes = std::fs::read(&destination).unwrap();
        assert!(bytes.starts_with(b"PK"), "必须写出 ZIP 作品包");
    }

    // -- worker（注入假后端） --------------------------------------------

    #[derive(Default)]
    struct FakeState {
        calls: Vec<String>,
        data: EditorData,
        delay: Duration,
        error: Option<String>,
        shutdown_calls: usize,
    }

    struct FakeBackend {
        state: Arc<Mutex<FakeState>>,
    }

    impl FakeBackend {
        fn state(&self) -> std::sync::MutexGuard<'_, FakeState> {
            self.state.lock().unwrap_or_else(|error| error.into_inner())
        }

        fn reply(&self) -> Result<EditorReply, String> {
            let state = self.state();
            if let Some(error) = state.error.clone() {
                return Err(error);
            }
            Ok(EditorReply::quiet(state.data.clone()))
        }
    }

    impl EditorBackend for FakeBackend {
        fn refresh(&mut self) -> Result<EditorData, String> {
            let delay = self.state().delay;
            if delay > Duration::ZERO {
                std::thread::sleep(delay);
            }
            self.state().calls.push("refresh".into());
            let state = self.state();
            if let Some(error) = state.error.clone() {
                return Err(error);
            }
            Ok(state.data.clone())
        }

        fn new_draft(&mut self) -> Result<EditorReply, String> {
            self.state().calls.push("new".into());
            self.reply()
        }

        fn open_draft(&mut self, id: &str) -> Result<EditorReply, String> {
            self.state().calls.push(format!("open:{id}"));
            self.reply()
        }

        fn import_package(&mut self) -> Result<EditorReply, String> {
            self.state().calls.push("import".into());
            self.reply()
        }

        fn add_video(&mut self, paths: Option<Vec<String>>) -> Result<EditorReply, String> {
            self.state().calls.push(format!(
                "add-video:{}",
                paths.map(|paths| paths.len()).unwrap_or(0)
            ));
            self.reply()
        }

        fn delete_clip(&mut self, clip_id: &str) -> Result<EditorReply, String> {
            self.state().calls.push(format!("delete-clip:{clip_id}"));
            self.reply()
        }

        fn delete_action(&mut self, action_id: &str) -> Result<EditorReply, String> {
            self.state()
                .calls
                .push(format!("delete-action:{action_id}"));
            self.reply()
        }

        fn reorder_clip(&mut self, clip_id: &str, direction: i32) -> Result<EditorReply, String> {
            self.state()
                .calls
                .push(format!("reorder:{clip_id}:{direction}"));
            self.reply()
        }

        fn save(&mut self) -> Result<EditorReply, String> {
            self.state().calls.push("save".into());
            self.reply()
        }

        fn export_as(&mut self) -> Result<EditorReply, String> {
            self.state().calls.push("export".into());
            self.reply()
        }

        fn shutdown(&mut self) -> Result<(), String> {
            self.state().shutdown_calls += 1;
            Ok(())
        }
    }

    fn fake_worker(
        configure: impl FnOnce(&mut FakeState),
    ) -> (EditorWorker, Arc<Mutex<FakeState>>) {
        let state = Arc::new(Mutex::new(FakeState::default()));
        configure(&mut state.lock().unwrap_or_else(|error| error.into_inner()));
        let backend_state = state.clone();
        let worker = EditorWorker::with_factory(
            Box::new(move || {
                Ok(Box::new(FakeBackend {
                    state: backend_state,
                }) as Box<dyn EditorBackend>)
            }),
            Box::new(|| {}),
        );
        (worker, state)
    }

    fn wait_event(worker: &mut EditorWorker, timeout: Duration) -> EditorEvent {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(event) = worker.try_recv() {
                return event;
            }
            assert!(Instant::now() < deadline, "等待 worker 事件超时");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn sample_data() -> EditorData {
        EditorData {
            drafts: vec![DraftEntry {
                id: "123e4567-e89b-12d3-a456-426614174000".into(),
                name: "新的桌面演出".into(),
                updated_at: "2026-11-29T04:00:00.000Z".into(),
                updated_text: "11/29 12:00".into(),
                status: "草稿",
                action_count: 1,
                duration_ms: 8000.0,
            }],
            current: None,
        }
    }

    #[test]
    fn worker_returns_before_slow_backend_finishes() {
        let (mut worker, probe) = fake_worker(|state| {
            state.delay = Duration::from_millis(250);
            state.data = sample_data();
        });
        let started = Instant::now();
        worker.enqueue(EditorCommand::Refresh).expect("入队刷新");
        let enqueue_elapsed = started.elapsed();
        assert!(
            enqueue_elapsed < Duration::from_millis(100),
            "UI 入队不应等待编辑域读取，实测 {enqueue_elapsed:?}"
        );
        let event = wait_event(&mut worker, Duration::from_secs(3));
        assert!(started.elapsed() >= Duration::from_millis(200));
        match event {
            EditorEvent::Snapshot { data, .. } => {
                assert_eq!(data.unwrap().drafts.len(), 1);
            }
            other => panic!("期望 Snapshot，实际 {other:?}"),
        }
        assert_eq!(probe.lock().unwrap().calls, vec!["refresh"]);
    }

    #[test]
    fn worker_executes_commands_serially_in_order() {
        let (mut worker, probe) = fake_worker(|state| state.data = sample_data());
        worker
            .enqueue(EditorCommand::NewDraft)
            .expect("新建草稿入队");
        worker
            .enqueue(EditorCommand::DeleteClip {
                clip_id: "clip-a".into(),
            })
            .expect("删除片段入队");
        worker
            .enqueue(EditorCommand::ReorderClip {
                clip_id: "clip-a".into(),
                direction: -1,
            })
            .expect("调序入队");
        worker.enqueue(EditorCommand::Save).expect("保存入队");
        let mut ops = Vec::new();
        while ops.len() < 4 {
            match wait_event(&mut worker, Duration::from_secs(3)) {
                EditorEvent::Op { op, result, .. } => {
                    assert!(result.is_ok());
                    ops.push(op);
                }
                other => panic!("期望 Op，实际 {other:?}"),
            }
        }
        assert_eq!(
            ops,
            vec![
                EditorOp::NewDraft,
                EditorOp::DeleteClip,
                EditorOp::ReorderClip,
                EditorOp::Save
            ]
        );
        assert_eq!(
            probe.lock().unwrap().calls,
            vec!["new", "delete-clip:clip-a", "reorder:clip-a:-1", "save"]
        );
    }

    #[test]
    fn worker_reports_backend_error_text_verbatim() {
        let (mut worker, _) =
            fake_worker(|state| state.error = Some("作品或草稿不存在，请刷新列表".into()));
        worker
            .enqueue(EditorCommand::OpenDraft {
                id: "123e4567-e89b-12d3-a456-426614174000".into(),
            })
            .expect("打开入队");
        match wait_event(&mut worker, Duration::from_secs(3)) {
            EditorEvent::Op { result, .. } => {
                assert_eq!(result.unwrap_err(), "作品或草稿不存在，请刷新列表");
            }
            other => panic!("期望 Op，实际 {other:?}"),
        }
    }

    #[test]
    fn worker_shutdown_joins_and_closes_backend() {
        let (mut worker, probe) = fake_worker(|state| state.data = sample_data());
        worker.enqueue(EditorCommand::Refresh).expect("刷新");
        let _ = wait_event(&mut worker, Duration::from_secs(3));
        assert!(worker.started());
        assert!(worker.shutdown_bounded(Duration::from_secs(2)));
        assert_eq!(probe.lock().unwrap().shutdown_calls, 1);
    }

    #[test]
    fn queue_coalesces_refresh_and_save_but_keeps_dialogs() {
        let mut queue = CommandQueue::default();
        assert!(queue.push(WorkerMessage {
            seq: 1,
            command: EditorCommand::Refresh
        }));
        assert!(queue.push(WorkerMessage {
            seq: 2,
            command: EditorCommand::Refresh
        }));
        assert_eq!(queue.pop().map(|m| m.seq), Some(2));
        assert!(queue.pop().is_none());
        assert!(queue.push(WorkerMessage {
            seq: 3,
            command: EditorCommand::Save
        }));
        assert!(!queue.push(WorkerMessage {
            seq: 4,
            command: EditorCommand::Save
        }));
        assert!(queue.push(WorkerMessage {
            seq: 5,
            command: EditorCommand::AddVideo { paths: None }
        }));
        assert!(queue.push(WorkerMessage {
            seq: 6,
            command: EditorCommand::AddVideo { paths: None }
        }));
        assert_eq!(queue.pop().map(|m| m.seq), Some(3));
        assert_eq!(queue.pop().map(|m| m.seq), Some(5));
        assert_eq!(queue.pop().map(|m| m.seq), Some(6));
    }

    #[test]
    fn queue_shutdown_clears_pending_and_rejects_late_commands() {
        let mut queue = CommandQueue::default();
        assert!(queue.push(WorkerMessage {
            seq: 1,
            command: EditorCommand::Refresh
        }));
        assert!(queue.push(WorkerMessage {
            seq: 2,
            command: EditorCommand::Shutdown
        }));
        assert!(!queue.push(WorkerMessage {
            seq: 3,
            command: EditorCommand::Save
        }));
        assert_eq!(queue.take_shutdown(), Some(2));
        assert!(queue.pop().is_none());
    }

    // -- UI 线程静态守护 --------------------------------------------------

    #[test]
    fn ui_thread_source_never_calls_synchronous_editor_domain_apis() {
        let main = include_str!("main.rs");
        for needle in [
            "PackageEditorBackend",
            "AssetService",
            "Store::save_draft",
            "store.save_draft",
            "archive::import_package",
            "archive::export_package",
            "normalize_timeline",
            "insert_video_clip",
            "delete_video_clip",
            "reorder_video_clip",
            "logic::archive",
            "logic::assets",
        ] {
            assert!(
                !main.contains(needle),
                "UI 线程源码仍出现同步编辑域调用/类型 `{needle}`；\
                 草稿/素材/作品包操作必须只经 show_editor_worker 入队"
            );
        }
        for needle in [
            "SHOW_EDITOR_SCREEN_ID",
            "EditorCommand::Refresh",
            "show_editor_worker",
        ] {
            assert!(main.contains(needle), "UI 线程缺少 worker 接线 `{needle}`");
        }
    }
}
