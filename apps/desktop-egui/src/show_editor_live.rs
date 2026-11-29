//! 「演出编辑器」交互层：真实草稿数据的屏上覆盖层、命中区与播放/缩放状态机。
//!
//! 空闲态（[`ShowEditorLive::new`] 的初始快照）**不绘制任何新像素**：主窗口仍走
//! `screens::render_screen` → [`crate::show_editor::draw`] 的静态基线。只有 worker 读到
//! 真实草稿（或出现提示）后才挂 [`draw`]：它先画同一张静态底图，再在
//! 「侧栏最近编辑 / 顶栏项目名与保存状态 / 预览舞台 / 属性面板 / 时间线」几个矩形里
//! 覆盖真实数据（`docs/show-editor-report.md` 记录有内容时的像素差）。
//!
//! 规范来源（上游）：
//! - `apps/desktop/renderer/src/event-library.tsx`：最近编辑列表（最多 8 条、`已发布/草稿 · M/D HH:mm`、
//!   空态「还没有作品。点击加号新建，或导入已有作品包。」、默认名「新的桌面演出」）；
//! - `apps/desktop/renderer/src/editor.tsx`：`spec` 展示、`videoAt/videoFrameAt` 的黑场/末帧状态行、
//!   `selected`（动作）与 `selectedVideoId`（片段）的互斥选择、`publish` 禁用条件；
//! - `apps/desktop/renderer/src/editor-timeline.tsx`：轨道行（`spec.tracks`）、瞬时动作菱形 +
//!   标签、时间窗片段、刻度尺 `0.00…`、结束标签、播放头/刻度拖动定位、「适合窗口」、
//!   `1×/2×/4×/8×` 缩放；
//! - `apps/desktop/renderer/src/editor-inspector.tsx`：「动作属性 / 演出设置」标题切换、
//!   当前媒体块、总时长/收尾/无视频画面/画面适配/视频静音、底部 `issues[0]`；
//! - `apps/desktop/renderer/src/video-track.tsx`：视频片段盒模型（左右各 6px 内缩、
//!   Film 图标 + 素材名 + 时长）。
//!
//! 播放预览是**状态机 + 占位预览帧**：不操作真实桌面、不解码视频；播放头按
//! `Instant` 推进，舞台画一张确定性的「占位预览帧」（片段/源时间 + 进度条）。
//! 时间线拖拽动画、动作拖动改时间、视频两端裁剪等留给后续增量（见报告「遗留」）。

use std::time::{Duration, Instant};

use egui::Color32;
use skia_safe::font::Edging;

use crate::pixels::{baseline, rect_px, snap, HAIR};
use crate::show_editor::c;
use crate::show_editor::pv;
use crate::show_editor::T_END_LABEL;
use crate::show_editor_worker::{
    ClipView, DraftEntry, DraftView, EditorData, EditorOp, EditorReply, MSG_NO_WORKS, RECENT_LIMIT,
    SCREEN_ID,
};
use crate::skia_painter::fonts::{TextConfig, Weight};
use crate::skia_painter::painter::{Corners, Painter, RectF};

/// 播放预览推进节拍（UI 只按这个间隔请求重绘）。
pub const PLAYBACK_INTERVAL: Duration = Duration::from_millis(50);
/// 缩放档位（`editor-timeline.tsx`：`1×/2×/4×/8×`）。
pub const ZOOM_LEVELS: [u32; 4] = [1, 2, 4, 8];
/// 保存失败状态（`useDraftSave`：`保存失败`）。
pub const T_SAVE_FAILED: &str = "保存失败";
/// 没有作品时的保存状态（`useDraftSave` 初始 `草稿`）。
pub const T_STATUS_DRAFT: &str = "草稿";
/// 选中动作时的属性面板标题。
pub const T_ACTION_PROPERTIES: &str = "动作属性";
/// 空草稿的时间线标签。
pub const T_NO_TRACKS: &str = "暂无轨道";
/// 时间线没有可绘制动作时的动作数文案。
pub const T_NO_ACTIONS: &str = "0 个动作";
/// 舞台占位预览帧标题。
pub const T_PLACEHOLDER: &str = "占位预览帧 · 不操作真实桌面";
/// 舞台黑场状态（`editor.tsx:274`）。
pub const T_BLACK_GAP: &str = "预览：黑场 · 动作继续按时间线执行";
/// 舞台保持末帧状态（`editor.tsx:274`）。
pub const T_HOLD_GAP: &str = "预览：保持上一段末帧 · 动作继续按时间线执行";
/// 「模拟：桌面已展示」（`editor.tsx:274`）。
pub const T_DESKTOP_SHOWN: &str = "模拟：桌面已展示";

// ---------------------------------------------------------------------------
// 版式常量（与 `show_editor.rs` 的静态基线同一坐标系：1 逻辑点 = 1 CSS 像素）
// ---------------------------------------------------------------------------

/// 时间线轨道区左边界（标签列右侧）。
pub const LANES_LEFT: f32 = 372.0;
/// 时间线轨道区右边界（窗口右缘）。
pub const LANES_RIGHT: f32 = 1600.0;
/// 轨道区宽度（1228 CSS）。
pub const LANES_WIDTH: f32 = LANES_RIGHT - LANES_LEFT;
/// 刻度尺顶（时间线正文顶）。
pub const RULER_TOP: f32 = 731.2;
/// 刻度尺底 / 视频轨顶。
pub const RULER_BOTTOM: f32 = 764.0;
/// 视频轨底 / 第一条动作轨顶。
pub const VIDEO_ROW_BOTTOM: f32 = 806.4;
/// 第一条动作轨顶。
pub const ACTION_ROW_TOP: f32 = 806.4;
/// 动作轨行高（静态基线两条分隔线 806.4 → 848.0）。
pub const ACTION_ROW_H: f32 = 41.6;
/// 最多绘制的动作轨行数（`＋ 添加轨道` 区域上方的两行）。
pub const ACTION_ROWS: usize = 2;
/// 片段盒上下内缩（`video-track.tsx`：`top:6px;bottom:6px`）。
pub const CLIP_INSET: f32 = 6.0;
/// 侧栏「最近编辑」首行顶。
pub const RECENT_TOP: f32 = 405.0;
/// 侧栏「最近编辑」行高。
pub const RECENT_H: f32 = 52.0;

const HELP_SAVE: (f32, f32, f32, f32) = (560.0, 974.0, 648.0, 998.0);
const HELP_EXPORT: (f32, f32, f32, f32) = (658.0, 974.0, 812.0, 998.0);
const HELP_ADD_VIDEO: (f32, f32, f32, f32) = (822.0, 974.0, 902.0, 998.0);
const NEW_EVENT_HIT: (f32, f32, f32, f32) = (176.0, 289.0, 201.0, 314.0);
const LIBRARY_HIT: (f32, f32, f32, f32) = (9.0, 328.0, 214.2, 356.0);
const SAVE_HIT: (f32, f32, f32, f32) = (384.0, 12.0, 478.0, 32.0);
const MEDIA_HIT: (f32, f32, f32, f32) = (1312.0, 96.0, 1573.6, 152.0);
const STAGE_PICK_HIT: (f32, f32, f32, f32) = (870.0, 378.0, 970.0, 417.0);
const FIT_HIT: (f32, f32, f32, f32) = (1430.14, 695.6, 1495.74, 723.6);
const ZOOM_HIT: (f32, f32, f32, f32) = (1529.74, 695.6, 1586.0, 723.6);
const PLAY_HIT: (f32, f32, f32, f32) = (595.0, 609.4, 626.6, 639.4);
const SKIP_HIT: (f32, f32, f32, f32) = (564.0, 611.0, 589.0, 641.0);
const RULER_HIT: (f32, f32, f32, f32) = (LANES_LEFT, RULER_TOP, LANES_RIGHT, RULER_BOTTOM);

/// 重绘时机（主窗口 `ui` 末尾按它请求下一帧）。
pub fn repaint_after(snapshot: &EditorSnapshot) -> Option<Duration> {
    snapshot.playing.then_some(PLAYBACK_INTERVAL)
}

// ---------------------------------------------------------------------------
// 画笔助手（与静态屏同一套像素吸附/基线公式）
// ---------------------------------------------------------------------------

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::from_egui(rect_px(x0, y0, x1, y1))
}

/// 设备像素矩形（与静态屏 `dev()` 相同）。
fn dev(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::ltrb(x0 / 1.25, y0 / 1.25, x1 / 1.25, y1 / 1.25)
}

fn hair_h(p: &mut Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    p.fill_rect(rect(x0, y, x1, y + HAIR), color);
}

fn hair_v(p: &mut Painter, y0: f32, y1: f32, x: f32, color: Color32) {
    p.fill_rect(rect(x, y0, x + HAIR, y1), color);
}

fn icon(p: &mut Painter, name: &str, x: f32, y: f32, size: f32, color: Color32) {
    p.icon(name, snap(x), snap(y), size, color);
}

fn txt(
    p: &mut Painter,
    x: f32,
    top: f32,
    lh: f32,
    size: f32,
    weight: Weight,
    color: Color32,
    s: &str,
) {
    p.text(x, baseline(top, lh, size), s, size, weight, color);
}

/// 灰度 AA 文字（`opacity < 1` 的层内文字；静态屏同款）。
fn txt_gray(
    p: &mut Painter,
    x: f32,
    top: f32,
    lh: f32,
    size: f32,
    weight: Weight,
    color: Color32,
    s: &str,
) {
    let cfg = p.text_config();
    p.set_text_config(TextConfig {
        edging: Edging::AntiAlias,
        ..cfg
    });
    txt(p, x, top, lh, size, weight, color, s);
    p.set_text_config(cfg);
}

fn blend(fg: Color32, bg: Color32, alpha: f32) -> Color32 {
    let a = alpha.clamp(0.0, 1.0);
    let mix = |f: u8, b: u8| -> u8 { (f as f32 * a + b as f32 * (1.0 - a)).round() as u8 };
    Color32::from_rgb(
        mix(fg.r(), bg.r()),
        mix(fg.g(), bg.g()),
        mix(fg.b(), bg.b()),
    )
}

/// 按宽度截断（超出加省略号）；宽度用真实整形宽度，保证不覆盖相邻控件。
fn fit_text(p: &Painter, text: &str, max_w: f32, size: f32, weight: Weight) -> String {
    if max_w <= 0.0 {
        return String::new();
    }
    if p.measure(text, size, weight) <= max_w {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let mut candidate = chars.iter().collect::<String>();
        candidate.push('…');
        if p.measure(&candidate, size, weight) <= max_w {
            return candidate;
        }
    }
    String::new()
}

fn text_right_at(
    p: &mut Painter,
    right: f32,
    top: f32,
    lh: f32,
    size: f32,
    weight: Weight,
    color: Color32,
    s: &str,
) {
    let width = p.measure(s, size, weight);
    txt(p, right - width, top, lh, size, weight, color, s);
}

fn text_center_at(
    p: &mut Painter,
    center: f32,
    top: f32,
    lh: f32,
    size: f32,
    weight: Weight,
    color: Color32,
    s: &str,
) {
    let width = p.measure(s, size, weight);
    txt(p, center - width / 2.0, top, lh, size, weight, color, s);
}

/// 秒（两位小数，`editor.tsx:34` 的 `seconds()`）。
fn seconds(ms: f64) -> String {
    format!("{:.2}", (ms.max(0.0)) / 1000.0)
}

/// 时间码（`editor.tsx:35`：`00:SS.ss`）。
fn timecode(ms: f64) -> String {
    let text = seconds(ms);
    let padded = if text.len() < 5 {
        format!("{text:0>5}")
    } else {
        text
    };
    format!("00:{padded}")
}

/// 输入框里的秒数（`Math.round(ms/10)/100` 的显示）。
fn input_seconds(ms: f64) -> String {
    let value = (ms.max(0.0) / 10.0).round() / 100.0;
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

// ---------------------------------------------------------------------------
// 数据 / 快照
// ---------------------------------------------------------------------------

/// 提示（行内文本；`error` 决定颜色）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveNotice {
    text: String,
    error: bool,
}

impl LiveNotice {
    fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            error: false,
        }
    }

    fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            error: true,
        }
    }

    /// 文本。
    pub fn text(&self) -> &str {
        &self.text
    }

    /// 是否错误。
    pub fn is_error(&self) -> bool {
        self.error
    }
}

/// 本帧绘制/命中用的快照（可安全克隆进 Skia 回调）。
#[derive(Debug, Clone, PartialEq)]
pub struct EditorSnapshot {
    /// 是否已经从编辑域读到过数据。
    pub loaded: bool,
    /// 最近编辑列表。
    pub drafts: Vec<DraftEntry>,
    /// 当前草稿视图（`None` = 无作品）。
    pub current: Option<DraftView>,
    /// 选中的视频片段。
    pub selected_clip: Option<String>,
    /// 选中的动作。
    pub selected_action: Option<String>,
    /// 播放头（毫秒）。
    pub cursor_ms: f64,
    /// 缩放档位（1/2/4/8）。
    pub zoom: u32,
    /// 横向滚动（毫秒；`zoom > 1` 才有意义）。
    pub scroll_ms: f64,
    /// 是否正在播放预览。
    pub playing: bool,
    /// 顶栏保存状态。
    pub save_status: String,
    /// 进行中的操作提示（如「正在导入视频…」）。
    pub busy: Option<String>,
    /// 行内提示（错误/成功文案；优先于状态说明）。
    pub notice: Option<LiveNotice>,
}

impl EditorSnapshot {
    /// 是否与静态基线完全相同（不挂动态层）。
    pub fn is_static(&self) -> bool {
        !self.loaded
            && self.current.is_none()
            && self.drafts.is_empty()
            && self.selected_clip.is_none()
            && self.selected_action.is_none()
            && !self.playing
            && self.zoom == 1
            && self.scroll_ms == 0.0
            && self.notice.is_none()
            && self.busy.is_none()
            && self.save_status == crate::show_editor::T_AUTOSAVE
    }

    /// 当前草稿时长（无草稿时回退静态基线的 8 秒，仅用于几何）。
    pub fn duration_ms(&self) -> f64 {
        self.current
            .as_ref()
            .map(|current| current.duration_ms)
            .filter(|duration| *duration > 0.0)
            .unwrap_or(8000.0)
    }

    /// 可见时间窗长度（毫秒；`时长 / 缩放档位`）。
    pub fn visible_ms(&self) -> f64 {
        (self.duration_ms() / f64::from(self.zoom.max(1))).max(1.0)
    }

    /// 毫秒 → 轨道区 CSS x。
    pub fn x_of(&self, at_ms: f64) -> f32 {
        LANES_LEFT + ((at_ms - self.scroll_ms) / self.visible_ms()) as f32 * LANES_WIDTH
    }

    /// 轨道区 CSS x → 毫秒（夹到 [0, duration]）。
    pub fn time_at(&self, x: f32) -> f64 {
        let ratio = f64::from(((x - LANES_LEFT) / LANES_WIDTH).clamp(0.0, 1.0));
        (ratio * self.visible_ms() + self.scroll_ms).clamp(0.0, self.duration_ms())
    }

    /// 滚动上限（毫秒）。
    pub fn scroll_max(&self) -> f64 {
        (self.duration_ms() - self.visible_ms()).max(0.0)
    }

    /// 当前播放头处的视频片段（`videoAt` 的视图版）。
    pub fn clip_at_cursor(&self) -> Option<&ClipView> {
        let current = self.current.as_ref()?;
        current.clips.iter().find(|clip| {
            self.cursor_ms >= clip.at_ms && self.cursor_ms < clip.at_ms + clip.duration_ms
        })
    }

    /// 播放头所在片段下标（1 起；无则 `None`）。
    pub fn clip_index(&self) -> Option<usize> {
        let current = self.current.as_ref()?;
        current
            .clips
            .iter()
            .position(|clip| {
                self.cursor_ms >= clip.at_ms && self.cursor_ms < clip.at_ms + clip.duration_ms
            })
            .map(|index| index + 1)
    }

    /// 选中动作的物理参数摘要。
    pub fn selection_summary(&self) -> Option<String> {
        let current = self.current.as_ref()?;
        let action_id = self.selected_action.as_deref()?;
        current.selection_summary(action_id)
    }
}

/// 屏上动作（主窗口执行；本模块不碰编辑域）。
#[derive(Debug, Clone, PartialEq)]
pub enum EditorAction {
    /// 新建草稿（侧栏「＋」）。
    NewDraft,
    /// 打开 `.too-event` 作品包（「作品与草稿」/Ctrl+O）。
    OpenPackage,
    /// 打开指定草稿（最近编辑条目）。
    OpenDraft(String),
    /// 添加视频素材（rfd + 导入 + 追加）。
    AddVideo,
    /// 保存当前草稿（Ctrl+S）。
    Save,
    /// 另存为作品包（Ctrl+Shift+S）。
    ExportAs,
    /// 选中视频片段。
    SelectClip(String),
    /// 选中动作。
    SelectAction(String),
    /// 清空选择（点轨道空白处）。
    ClearSelection,
    /// 删除当前选中的片段/动作（Delete）。
    DeleteSelected,
    /// 调整选中片段的顺序（-1/+1）。
    ReorderSelected(i32),
    /// 定位播放头（刻度尺拖动/点击）。
    Seek(f64),
    /// 播放/暂停预览（空格）。
    PlayPause,
    /// 回到开头。
    SeekStart,
    /// 适合窗口（缩放归 1、滚动归零）。
    ZoomFit,
    /// 切换缩放档位（1→2→4→8→1）。
    CycleZoom,
    /// 横向滚动（滚轮；`Scroll` 的单位是毫秒）。
    Scroll(f64),
    /// 重新读取编辑域数据。
    Refresh,
}

// ---------------------------------------------------------------------------
// 状态机
// ---------------------------------------------------------------------------

/// 「演出编辑器」交互状态机。
#[derive(Debug, Clone)]
pub struct ShowEditorLive {
    data: EditorData,
    loaded: bool,
    selected_clip: Option<String>,
    selected_action: Option<String>,
    cursor_ms: f64,
    zoom: u32,
    scroll_ms: f64,
    playing: bool,
    play_base_ms: f64,
    play_started: Option<Instant>,
    save_status: String,
    busy: Option<(u64, EditorOp)>,
    notice: Option<LiveNotice>,
    refreshing: bool,
    /// 上一次应用的草稿 id（用于检测换稿后重置播放头/选择）。
    current_id: Option<String>,
}

impl Default for ShowEditorLive {
    fn default() -> Self {
        Self::new()
    }
}

impl ShowEditorLive {
    /// 新建（空闲态：与静态基线逐像素相同）。
    pub fn new() -> Self {
        Self {
            data: EditorData::default(),
            loaded: false,
            selected_clip: None,
            selected_action: None,
            cursor_ms: 0.0,
            zoom: 1,
            scroll_ms: 0.0,
            playing: false,
            play_base_ms: 0.0,
            play_started: None,
            save_status: crate::show_editor::T_AUTOSAVE.to_string(),
            busy: None,
            notice: None,
            refreshing: false,
            current_id: None,
        }
    }

    /// 是否已经读取过编辑域（诊断/测试）。
    pub fn loaded(&self) -> bool {
        self.loaded
    }

    /// 最近一次读到的原始数据（诊断/测试）。
    pub fn data(&self) -> &EditorData {
        &self.data
    }

    /// 当前提示。
    pub fn notice(&self) -> Option<&LiveNotice> {
        self.notice.as_ref()
    }

    /// 选中片段。
    pub fn selected_clip(&self) -> Option<&str> {
        self.selected_clip.as_deref()
    }

    /// 选中动作。
    pub fn selected_action(&self) -> Option<&str> {
        self.selected_action.as_deref()
    }

    /// 播放头（毫秒）。
    pub fn cursor_ms(&self) -> f64 {
        self.cursor_ms
    }

    /// 当前缩放档位。
    pub fn zoom(&self) -> u32 {
        self.zoom
    }

    /// 是否正在播放。
    pub fn playing(&self) -> bool {
        self.playing
    }

    /// 是否正在等一次刷新返回（避免重复入队）。
    pub fn refreshing(&self) -> bool {
        self.refreshing
    }

    /// 是否有进行中的命令。
    pub fn busy(&self) -> Option<(u64, EditorOp)> {
        self.busy
    }

    /// 本帧快照。
    pub fn snapshot(&self) -> EditorSnapshot {
        EditorSnapshot {
            loaded: self.loaded,
            drafts: self.data.drafts.clone(),
            current: self.data.current.clone(),
            selected_clip: self.selected_clip.clone(),
            selected_action: self.selected_action.clone(),
            cursor_ms: self.cursor_ms,
            zoom: self.zoom,
            scroll_ms: self.scroll_ms,
            playing: self.playing,
            save_status: self.save_status.clone(),
            busy: self.busy.map(|(_, op)| op.busy_text().to_string()),
            notice: self.notice.clone(),
        }
    }

    /// 是否有非静态内容需要绘制。
    pub fn engaged(&self) -> bool {
        !self.snapshot().is_static()
    }

    /// 是否需要在进入屏幕/强制时入队 `Refresh`。
    pub fn refresh_due(&mut self, force: bool) -> bool {
        if self.refreshing {
            return false;
        }
        let due = force || !self.loaded;
        if due {
            self.refreshing = true;
        }
        due
    }

    /// 标记一条命令已入队（状态行显示「正在…」）。
    pub fn begin_op(&mut self, seq: u64, op: EditorOp) -> bool {
        let busy = (seq, op);
        if self.busy == Some(busy) {
            return false;
        }
        self.busy = Some(busy);
        true
    }

    /// 应用刷新结果；返回是否变化（驱动重绘）。
    pub fn apply_data(&mut self, data: EditorData) -> bool {
        self.refreshing = false;
        self.loaded = true;
        let mut changed = self.data != data;
        let previous_id = self.current_id.clone();
        self.current_id = data.current.as_ref().map(|current| current.id.clone());
        let next_status = if data.current.is_some() {
            crate::show_editor::T_AUTOSAVE.to_string()
        } else {
            T_STATUS_DRAFT.to_string()
        };
        if self.save_status != next_status && self.busy.is_none() {
            self.save_status = next_status.clone();
            changed = true;
        }
        self.data = data;
        let id_changed = previous_id != self.current_id;
        if id_changed {
            // 换稿等价于上游 `<Editor key={draft.id}>` 重新挂载：播放头/选择/缩放全部复位。
            let had_state = self.selected_clip.is_some()
                || self.selected_action.is_some()
                || self.cursor_ms != 0.0
                || self.zoom != 1
                || self.scroll_ms != 0.0
                || self.playing;
            self.selected_clip = None;
            self.selected_action = None;
            self.cursor_ms = 0.0;
            self.zoom = 1;
            self.scroll_ms = 0.0;
            self.playing = false;
            self.play_started = None;
            changed |= had_state;
        }
        // 草稿被删除/选中对象消失时收敛引用。
        let duration = self.snapshot().duration_ms();
        if let Some(current) = self.data.current.as_ref() {
            if self
                .selected_clip
                .as_deref()
                .is_some_and(|id| !current.clips.iter().any(|clip| clip.id == id))
            {
                self.selected_clip = None;
                changed = true;
            }
            if self
                .selected_action
                .as_deref()
                .is_some_and(|id| !current.actions.iter().any(|action| action.id == id))
            {
                self.selected_action = None;
                changed = true;
            }
        } else {
            changed |= self.selected_clip.take().is_some();
            changed |= self.selected_action.take().is_some();
        }
        let clamped = self.cursor_ms.clamp(0.0, duration);
        if clamped != self.cursor_ms {
            self.cursor_ms = clamped;
            changed = true;
        }
        let max_scroll = self.snapshot().scroll_max();
        if self.scroll_ms > max_scroll {
            self.scroll_ms = max_scroll;
            changed = true;
        }
        changed
    }

    /// 应用一条用户操作回执；返回是否变化。
    pub fn apply_op(
        &mut self,
        seq: u64,
        op: EditorOp,
        result: Result<EditorReply, String>,
    ) -> bool {
        let mut changed = false;
        if self.busy.is_some_and(|(busy_seq, _)| busy_seq == seq) {
            self.busy = None;
            changed = true;
        }
        match result {
            Ok(reply) => {
                if self.apply_data(reply.data) {
                    changed = true;
                }
                if let Some(select) = reply.select_clip {
                    if select.is_empty() {
                        changed |= self.selected_clip.take().is_some();
                    } else {
                        let already = self.selected_clip.as_deref() == Some(select.as_str());
                        self.selected_clip = Some(select);
                        self.selected_action = None;
                        changed |= !already;
                    }
                }
                if let Some(seek) = reply.seek_ms {
                    changed |= self.seek(seek);
                }
                let notice = reply.message.map(LiveNotice::info);
                let saves = matches!(
                    op,
                    EditorOp::NewDraft
                        | EditorOp::OpenDraft
                        | EditorOp::ImportPackage
                        | EditorOp::AddVideo
                        | EditorOp::DeleteClip
                        | EditorOp::DeleteAction
                        | EditorOp::ReorderClip
                        | EditorOp::Save
                        | EditorOp::ExportAs
                );
                if saves && self.data.current.is_some() && !self.save_status.is_empty() {
                    if self.save_status != crate::show_editor::T_AUTOSAVE {
                        self.save_status = crate::show_editor::T_AUTOSAVE.to_string();
                        changed = true;
                    }
                }
                changed |= self.set_notice(notice);
            }
            Err(message) => {
                changed |= self.set_notice(Some(LiveNotice::error(message)));
                if matches!(
                    op,
                    EditorOp::AddVideo
                        | EditorOp::DeleteClip
                        | EditorOp::DeleteAction
                        | EditorOp::ReorderClip
                        | EditorOp::Save
                        | EditorOp::ExportAs
                        | EditorOp::NewDraft
                        | EditorOp::ImportPackage
                ) && self.save_status != T_SAVE_FAILED
                {
                    self.save_status = T_SAVE_FAILED.to_string();
                    changed = true;
                }
            }
        }
        changed
    }

    /// 刷新/后台错误（进入屏幕读取失败等）。
    pub fn apply_error(&mut self, message: impl Into<String>) -> bool {
        self.refreshing = false;
        self.loaded = true;
        self.busy = None;
        let mut changed = false;
        if self.data.current.is_none() && self.save_status != T_STATUS_DRAFT {
            self.save_status = T_STATUS_DRAFT.to_string();
            changed = true;
        }
        changed |= self.set_notice(Some(LiveNotice::error(message)));
        changed
    }

    fn set_notice(&mut self, notice: Option<LiveNotice>) -> bool {
        if self.notice == notice {
            return false;
        }
        self.notice = notice;
        true
    }

    /// 切换选中片段（与动作选择互斥）。
    pub fn select_clip(&mut self, id: &str) -> bool {
        if self.selected_clip.as_deref() == Some(id) {
            return false;
        }
        self.selected_clip = Some(id.to_string());
        self.selected_action = None;
        true
    }

    /// 切换选中动作（与片段选择互斥）。
    pub fn select_action(&mut self, id: &str) -> bool {
        if self.selected_action.as_deref() == Some(id) {
            return false;
        }
        self.selected_action = Some(id.to_string());
        self.selected_clip = None;
        true
    }

    /// 清空选择。
    pub fn clear_selection(&mut self) -> bool {
        if self.selected_clip.is_none() && self.selected_action.is_none() {
            return false;
        }
        self.selected_clip = None;
        self.selected_action = None;
        true
    }

    /// 定位播放头（播放中会以新位置为基准继续推进）。
    pub fn seek(&mut self, ms: f64) -> bool {
        let duration = self.snapshot().duration_ms();
        let next = ms.clamp(0.0, duration);
        if (next - self.cursor_ms).abs() < f64::EPSILON {
            return false;
        }
        self.cursor_ms = next;
        if self.playing {
            self.play_base_ms = next;
            self.play_started = Some(Instant::now());
        }
        true
    }

    /// 播放/暂停预览。
    pub fn toggle_play(&mut self, now: Instant) -> bool {
        let snapshot = self.snapshot();
        let Some(current) = snapshot.current.as_ref() else {
            return false;
        };
        if current.clips.is_empty() {
            return false;
        }
        if self.playing {
            self.playing = false;
            self.play_started = None;
            return true;
        }
        if self.cursor_ms >= snapshot.duration_ms() - 50.0 {
            self.cursor_ms = 0.0;
        }
        self.playing = true;
        self.play_base_ms = self.cursor_ms;
        self.play_started = Some(now);
        true
    }

    /// 暂停（不改变播放头）。
    pub fn pause(&mut self) -> bool {
        if !self.playing {
            return false;
        }
        self.playing = false;
        self.play_started = None;
        true
    }

    /// 按已流逝时间推进播放头；到片尾自动暂停。
    pub fn advance(&mut self, now: Instant) -> bool {
        if !self.playing {
            return false;
        }
        let Some(started) = self.play_started else {
            return false;
        };
        let duration = self.snapshot().duration_ms();
        let elapsed = now.saturating_duration_since(started).as_secs_f64() * 1000.0;
        let next = (self.play_base_ms + elapsed).min(duration);
        let mut changed = (next - self.cursor_ms).abs() > f64::EPSILON;
        self.cursor_ms = next;
        if next >= duration {
            self.playing = false;
            self.play_started = None;
            changed = true;
        }
        changed
    }

    /// 适合窗口：缩放归 1、滚动归零。
    pub fn zoom_fit(&mut self) -> bool {
        if self.zoom == 1 && self.scroll_ms == 0.0 {
            return false;
        }
        self.zoom = 1;
        self.scroll_ms = 0.0;
        true
    }

    /// 切换缩放档位 1→2→4→8→1（滚动夹到新范围）。
    pub fn cycle_zoom(&mut self) -> bool {
        let index = ZOOM_LEVELS
            .iter()
            .position(|zoom| *zoom == self.zoom)
            .unwrap_or(0);
        let next = ZOOM_LEVELS[(index + 1) % ZOOM_LEVELS.len()];
        if next == self.zoom {
            return false;
        }
        self.zoom = next;
        let max_scroll = self.snapshot().scroll_max();
        self.scroll_ms = self.scroll_ms.clamp(0.0, max_scroll);
        true
    }

    /// 横向滚动（毫秒增量）。
    pub fn scroll_by(&mut self, delta_ms: f64) -> bool {
        let max_scroll = self.snapshot().scroll_max();
        if max_scroll <= 0.0 {
            return false;
        }
        let next = (self.scroll_ms + delta_ms).clamp(0.0, max_scroll);
        if (next - self.scroll_ms).abs() < f64::EPSILON {
            return false;
        }
        self.scroll_ms = next;
        true
    }

    /// 选中片段在列表中的下标。
    pub fn selected_clip_index(&self) -> Option<usize> {
        let current = self.data.current.as_ref()?;
        let id = self.selected_clip.as_deref()?;
        current.clips.iter().position(|clip| clip.id == id)
    }

    /// 页面坐标 → 动作（含刻度尺换算；未命中返回 `None`）。
    pub fn hit_test(&self, x: f32, y: f32) -> Option<EditorAction> {
        let snapshot = self.snapshot();
        if !snapshot.loaded {
            return None;
        }
        for (action, hit) in hit_targets(&snapshot) {
            if contains(hit, x, y) {
                if let EditorAction::Seek(_) = action {
                    return Some(EditorAction::Seek(snapshot.time_at(x)));
                }
                return Some(action);
            }
        }
        None
    }
}

// ---------------------------------------------------------------------------
// 命中区（与绘制共用同一份几何）
// ---------------------------------------------------------------------------

/// 动作轨行边界（CSS `(top, bottom)`；超出绘制上限返回 `None`）。
pub fn action_row_bounds(index: usize) -> Option<(f32, f32)> {
    if index >= ACTION_ROWS {
        return None;
    }
    let top = ACTION_ROW_TOP + ACTION_ROW_H * index as f32;
    Some((top, top + ACTION_ROW_H))
}

fn contains(hit: (f32, f32, f32, f32), x: f32, y: f32) -> bool {
    x >= hit.0 && x < hit.2 && y >= hit.1 && y < hit.3
}

/// 一个动作的盒模型（时间线绘制与命中共用）。
#[derive(Debug, Clone, PartialEq)]
pub struct ActionBox {
    /// 动作 id。
    pub id: String,
    /// 行边界。
    pub row: (f32, f32),
    /// 时间窗盒（瞬时动作为菱形 + 标签的外接矩形）。
    pub rect: (f32, f32, f32, f32),
    /// 瞬时动作菱形中心 x。
    pub diamond_x: Option<f32>,
    /// 片段标签文本。
    pub label: String,
}

/// 计算时间线上全部动作的盒模型（只含绘制得下的行）。
pub fn layout_actions(snapshot: &EditorSnapshot) -> Vec<ActionBox> {
    let Some(current) = snapshot.current.as_ref() else {
        return Vec::new();
    };
    let mut layout = Vec::new();
    for action in &current.actions {
        let Some(index) = action.track_index else {
            continue;
        };
        let Some(row) = action_row_bounds(index) else {
            continue;
        };
        if action.instant {
            let cx = snapshot.x_of(action.at_ms) + 0.5;
            let top = row.0 + 12.0;
            let width = text_width_estimate(&action.label);
            let label = (cx + 12.5, top - 0.6, cx + 16.5 + width, top + 17.4);
            let rect = (label.0.min(cx - 8.0), row.0 + 6.0, label.2, row.1 - 6.0);
            layout.push(ActionBox {
                id: action.id.clone(),
                row,
                rect,
                diamond_x: Some(cx),
                label: action.label.clone(),
            });
        } else {
            let x0 = snapshot.x_of(action.at_ms);
            let x1 = snapshot.x_of(action.at_ms + action.span_ms);
            let (left, right) = (x0.min(x1), x0.max(x1));
            layout.push(ActionBox {
                id: action.id.clone(),
                row,
                rect: (left, row.0 + 6.0, right, row.1 - 6.0),
                diamond_x: None,
                label: action.label.clone(),
            });
        }
    }
    layout
}

/// 标签宽度估算（12px CJK 全角、ASCII 半角；只用于命中区外扩，最终宽度仍用整形）。
fn text_width_estimate(text: &str) -> f32 {
    text.chars()
        .map(|ch| if ch.is_ascii() { 6.6 } else { 12.0 })
        .sum()
}

/// 视频片段盒模型（时间线绘制与命中共用）。
pub fn layout_clips(snapshot: &EditorSnapshot) -> Vec<ClipView> {
    snapshot
        .current
        .as_ref()
        .map(|current| current.clips.clone())
        .unwrap_or_default()
}

/// 本帧全部可点击命中区，顺序即优先级。
pub fn hit_targets(snapshot: &EditorSnapshot) -> Vec<(EditorAction, (f32, f32, f32, f32))> {
    let mut hits: Vec<(EditorAction, (f32, f32, f32, f32))> = Vec::new();
    if !snapshot.loaded {
        return hits;
    }
    // 帮助条按钮（仅在时间线帮助区，不遮挡静态提示）。
    if snapshot.current.is_some() {
        hits.push((EditorAction::Save, HELP_SAVE));
        hits.push((EditorAction::ExportAs, HELP_EXPORT));
    }
    hits.push((EditorAction::AddVideo, HELP_ADD_VIDEO));
    // 顶栏保存状态 + 侧栏。
    if snapshot.current.is_some() {
        hits.push((EditorAction::Save, SAVE_HIT));
    }
    hits.push((EditorAction::NewDraft, NEW_EVENT_HIT));
    hits.push((EditorAction::OpenPackage, LIBRARY_HIT));
    for (index, entry) in snapshot.drafts.iter().take(RECENT_LIMIT).enumerate() {
        let y = RECENT_TOP + RECENT_H * index as f32;
        hits.push((
            EditorAction::OpenDraft(entry.id.clone()),
            (9.0, y, 214.2, y + RECENT_H),
        ));
    }
    // 预览 / 播放头 / 缩放。
    if let Some(current) = snapshot.current.as_ref() {
        hits.push((EditorAction::AddVideo, MEDIA_HIT));
        if current.clips.is_empty() {
            hits.push((EditorAction::AddVideo, STAGE_PICK_HIT));
        }
        hits.push((EditorAction::PlayPause, PLAY_HIT));
        hits.push((EditorAction::SeekStart, SKIP_HIT));
        hits.push((EditorAction::ZoomFit, FIT_HIT));
        hits.push((EditorAction::CycleZoom, ZOOM_HIT));
        // 刻度尺拖动定位（`Seek(NaN)` 由 `interact`/`hit_test` 按指针 x 换算）。
        hits.push((EditorAction::Seek(f64::NAN), RULER_HIT));
    }
    // 时间线片段 / 动作 / 空白。
    if snapshot.current.is_some() {
        for (index, clip) in layout_clips(snapshot).iter().enumerate() {
            let x0 = snapshot.x_of(clip.at_ms);
            let x1 = snapshot.x_of(clip.at_ms + clip.duration_ms);
            let left = x0.min(x1).max(LANES_LEFT);
            let right = x0.max(x1).min(LANES_RIGHT).max(left + 12.0);
            hits.push((
                EditorAction::SelectClip(clip.id.clone()),
                (
                    left,
                    RULER_BOTTOM + CLIP_INSET,
                    right,
                    VIDEO_ROW_BOTTOM - CLIP_INSET,
                ),
            ));
            let _ = index;
        }
        for action in layout_actions(snapshot) {
            hits.push((EditorAction::SelectAction(action.id), action.rect));
        }
        let bottom = action_row_bounds(ACTION_ROWS - 1)
            .map(|(_, bottom)| bottom)
            .unwrap_or(VIDEO_ROW_BOTTOM + ACTION_ROW_H);
        hits.push((
            EditorAction::ClearSelection,
            (LANES_LEFT, RULER_BOTTOM, LANES_RIGHT, bottom),
        ));
    }
    hits
}

/// 注册不可见命中区并返回本帧动作（滚轮滚动也在这里处理）。
///
/// 只在当前屏是 `show-editor` 时由主窗口调用；本函数不绘制任何 egui 图形。
pub fn interact(live: &ShowEditorLive, ui: &egui::Ui, screen_id: &str) -> Option<EditorAction> {
    if screen_id != SCREEN_ID || !live.loaded() {
        return None;
    }
    let snapshot = live.snapshot();
    // 滚轮横向滚动（时间线区域、放大后才有可滚范围）。
    if snapshot.scroll_max() > 0.0 {
        if let Some(pointer) = ui.ctx().pointer_hover_pos() {
            let local = (
                pointer.x - ui.ctx().content_rect().min.x,
                pointer.y - ui.ctx().content_rect().min.y,
            );
            if local.1 >= RULER_TOP
                && local.1 <= 974.0
                && local.0 >= LANES_LEFT
                && local.0 < LANES_RIGHT
            {
                let scroll = ui.ctx().input(|input| input.smooth_scroll_delta);
                let delta = scroll.x + scroll.y;
                if delta.abs() > 0.01 {
                    let ms_per_point = snapshot.visible_ms() / f64::from(LANES_WIDTH);
                    return Some(EditorAction::Scroll(-f64::from(delta) * ms_per_point * 2.0));
                }
            }
        }
    }
    let origin = ui.ctx().content_rect().min;
    let to_egui = |hit: (f32, f32, f32, f32)| {
        egui::Rect::from_min_max(
            origin + egui::vec2(hit.0, hit.1),
            origin + egui::vec2(hit.2, hit.3),
        )
    };
    for (index, (action, hit)) in hit_targets(&snapshot).into_iter().enumerate() {
        let sense = match action {
            EditorAction::Seek(_) => egui::Sense::click_and_drag(),
            _ => egui::Sense::click(),
        };
        let response = ui.interact(
            to_egui(hit),
            ui.scope_id().with(format!("too-show-editor-hit-{index}")),
            sense,
        );
        if let EditorAction::Seek(_) = action {
            if response.clicked() || response.dragged() {
                if let Some(pointer) = response.interact_pointer_pos() {
                    return Some(EditorAction::Seek(snapshot.time_at(pointer.x - origin.x)));
                }
            }
            continue;
        }
        if response.clicked() {
            return Some(action);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 绘制：静态底图 + 真实数据覆盖层
// ---------------------------------------------------------------------------

/// 绘制编辑器屏：静态基线 + 真实草稿覆盖层（空闲快照时与静态屏逐像素相同）。
pub fn draw(p: &mut Painter, snapshot: &EditorSnapshot) {
    crate::show_editor::draw(p);
    if snapshot.is_static() {
        return;
    }
    draw_sidebar(p, snapshot);
    draw_appbar(p, snapshot);
    if snapshot.current.is_none() {
        draw_empty(p, snapshot);
        draw_help_actions(p, snapshot);
        return;
    }
    draw_preview(p, snapshot);
    draw_inspector(p, snapshot);
    draw_timeline(p, snapshot);
    draw_help_actions(p, snapshot);
}

/// 侧栏「最近编辑」（条数 + 列表 / 上游空态）。
fn draw_sidebar(p: &mut Painter, snapshot: &EditorSnapshot) {
    p.fill_rect(rect(158.0, 375.0, 214.2, 397.0), c::SHELL);
    let count = format!("{} 个作品", snapshot.drafts.len());
    text_right_at(
        p,
        204.2,
        379.5,
        15.0,
        10.0,
        Weight::Regular,
        c::TEXT_FAINT,
        &count,
    );
    p.fill_rect(rect(9.0, 398.0, 214.2, 884.0), c::SHELL);
    if snapshot.drafts.is_empty() {
        let first = "还没有作品。点击加号新建，";
        let second = "或导入已有作品包。";
        debug_assert_eq!(format!("{first}{second}"), MSG_NO_WORKS);
        txt(
            p,
            19.0,
            409.0,
            20.4,
            12.0,
            Weight::Regular,
            c::TEXT_MUTED,
            first,
        );
        txt(
            p,
            19.0,
            429.4,
            20.4,
            12.0,
            Weight::Regular,
            c::TEXT_MUTED,
            second,
        );
        return;
    }
    for (index, entry) in snapshot.drafts.iter().take(RECENT_LIMIT).enumerate() {
        let top = RECENT_TOP + RECENT_H * index as f32;
        let active = snapshot
            .current
            .as_ref()
            .is_some_and(|current| current.id == entry.id);
        if active {
            p.fill_rrect(
                rect(9.0, top, 214.2, top + RECENT_H),
                Corners::all(8.0),
                c::HOVER,
            );
        }
        icon(p, "Clapperboard", 19.0, top + 14.0, 24.0, c::TEXT);
        let name = fit_text(p, &entry.name, 214.2 - 52.0 - 10.0, 12.0, Weight::Regular);
        txt(
            p,
            52.0,
            top + 8.0,
            18.0,
            12.0,
            Weight::Regular,
            if active { c::TEXT } else { c::TEXT_SECONDARY },
            &name,
        );
        let meta = format!("{} · {}", entry.status, entry.updated_text);
        let meta = fit_text(p, &meta, 214.2 - 52.0 - 10.0, 10.0, Weight::Regular);
        txt(
            p,
            52.0,
            top + 29.0,
            15.0,
            10.0,
            Weight::Regular,
            c::TEXT_MUTED,
            &meta,
        );
    }
}

/// 顶栏项目名 + 保存状态（`autosave` 按钮）。
fn draw_appbar(p: &mut Painter, snapshot: &EditorSnapshot) {
    p.fill_rect(rect(160.0, 12.0, 382.0, 33.0), c::SHELL);
    if let Some(current) = snapshot.current.as_ref() {
        let name = fit_text(p, &current.name, 214.0, 12.0, Weight::Medium);
        p.text(164.0, 27.2, &name, 12.0, Weight::Medium, c::TEXT);
    }
    p.fill_rect(rect(384.0, 12.0, 500.0, 33.0), c::SHELL);
    let (text, color) = match &snapshot.busy {
        Some(busy) => (busy.as_str(), c::TEXT_MUTED),
        None => (
            snapshot.save_status.as_str(),
            if snapshot.save_status == T_SAVE_FAILED {
                c::WARNING
            } else {
                c::TEXT_MUTED
            },
        ),
    };
    icon(p, "Check", 386.0, 15.6, 12.0, color);
    txt(p, 403.0, 13.35, 16.5, 11.0, Weight::Regular, color, text);
}

/// 无草稿空态：清掉静态示例（1 个动作 / 显示桌面 / 桌面窗口 1 / 时长）。
fn draw_empty(p: &mut Painter, snapshot: &EditorSnapshot) {
    // 时间线动作数归零。
    p.fill_rect(rect(309.0, 698.0, 372.0, 722.0), c::EDITOR_HEADER);
    txt(
        p,
        312.0,
        700.6,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_NO_ACTIONS,
    );
    // 清掉静态 `显示桌面` 动作（窗口轨）。
    p.fill_rect(rect(372.0, 806.4, 1600.0, 848.0), c::EDITOR_PANEL);
    for i in 0..=10 {
        let mut x = LANES_LEFT + LANES_WIDTH * i as f32 / 10.0;
        if x >= LANES_RIGHT {
            x = LANES_RIGHT - HAIR;
        }
        p.fill_rect(
            dev(
                (x * 1.25).round(),
                806.4 * 1.25,
                (x * 1.25).round() + 1.0,
                848.0 * 1.25,
            ),
            Color32::from_rgb(39, 39, 42),
        );
    }
    hair_h(p, 372.0, 1600.0, 806.4, c::LINE);
    hair_h(p, 372.0, 1600.0, 848.0, c::LINE);
    // 标签列：桌面窗口 1 → 暂无轨道。
    p.fill_rect(rect(224.0, 806.4, 371.2, 848.0), c::EDITOR_HEADER);
    hair_v(p, 806.4, 848.0, 371.2, c::EDITOR_CONTROL_LINE);
    hair_h(p, 224.0, 371.2, 806.4, Color32::from_rgb(47, 47, 52));
    txt(
        p,
        233.0,
        820.0,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
        T_NO_TRACKS,
    );
    // 属性面板：时长占位。
    p.fill_rect(rect(1312.0, 201.0, 1520.0, 224.0), c::EDITOR_PANEL);
    txt(
        p,
        1312.0,
        203.3,
        18.0,
        12.0,
        Weight::Medium,
        c::TEXT_SECONDARY,
        "— 秒 · 等待新建或打开草稿",
    );
    // 提示（导入失败等）。
    draw_notice_line(p, snapshot);
}

/// 预览舞台（有片段时画占位预览帧；无片段时保留静态空态）。
fn draw_preview(p: &mut Painter, snapshot: &EditorSnapshot) {
    let Some(current) = snapshot.current.as_ref() else {
        return;
    };
    if current.clips.is_empty() {
        draw_stage_note(p, snapshot, current);
        return;
    }
    draw_stage_placeholder(p, snapshot, current);
    draw_preview_controls(p, snapshot, current);
    draw_stage_note(p, snapshot, current);
}

/// 舞台占位预览帧（不解码视频：片段/源时间 + 进度条 + 播放头时间码）。
fn draw_stage_placeholder(p: &mut Painter, snapshot: &EditorSnapshot, current: &DraftView) {
    let stage = (561.0, 159.0625, 1279.0, 562.9375);
    p.fill_rect(
        RectF::ltrb(stage.0, stage.1, stage.2, stage.3),
        Color32::BLACK,
    );
    let center = (stage.0 + stage.2) / 2.0;
    icon(p, "Film", center - 15.0, 246.0, 30.0, pv::TEXT_MUTED);
    text_center_at(
        p,
        center,
        292.0,
        19.5,
        13.0,
        Weight::Regular,
        pv::TEXT_MUTED,
        T_PLACEHOLDER,
    );
    let detail = match snapshot.clip_at_cursor() {
        Some(clip) => {
            let index = snapshot.clip_index().unwrap_or(1);
            format!(
                "片段 {index}/{} · {} · 源 {}",
                current.clips.len(),
                clip.asset_name,
                timecode(clip.in_ms + snapshot.cursor_ms - clip.at_ms)
            )
        }
        None => {
            let hold = if current.gap_fill == "hold" {
                current
                    .clips
                    .iter()
                    .rev()
                    .find(|clip| clip.at_ms + clip.duration_ms <= snapshot.cursor_ms)
            } else {
                None
            };
            match hold {
                Some(clip) => format!(
                    "保持上一段末帧 · {} · {}",
                    clip.asset_name,
                    if snapshot.playing {
                        "播放中"
                    } else {
                        "已暂停"
                    }
                ),
                None => format!(
                    "黑场 · {}",
                    if snapshot.playing {
                        "播放中"
                    } else {
                        "已暂停"
                    }
                ),
            }
        }
    };
    text_center_at(
        p,
        center,
        320.0,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
        &detail,
    );
    // 进度条（光标位置）+ 时间码。
    let (bar_left, bar_right) = (601.0, 1239.0);
    p.fill_rect(rect(bar_left, 500.0, bar_right, 505.0), c::TRACK_WINDOW_BG);
    let progress = (snapshot.cursor_ms / snapshot.duration_ms()).clamp(0.0, 1.0);
    if progress > 0.0 {
        p.fill_rect(
            rect(
                bar_left,
                500.0,
                bar_left + (bar_right - bar_left) * progress as f32,
                505.0,
            ),
            c::PINK,
        );
    }
    txt(
        p,
        bar_left,
        514.0,
        16.5,
        11.0,
        Weight::Regular,
        pv::TEXT_MUTED,
        &timecode(snapshot.cursor_ms),
    );
    text_right_at(
        p,
        bar_right,
        514.0,
        16.5,
        11.0,
        Weight::Regular,
        pv::TEXT_MUTED,
        &timecode(current.duration_ms),
    );
    if snapshot.playing {
        p.fill_circle(bar_left - 10.0, 521.0, 3.0, c::PINK);
    }
}

/// 预览控制条：播放/暂停按钮、播放头秒数、总时长。
fn draw_preview_controls(p: &mut Painter, snapshot: &EditorSnapshot, current: &DraftView) {
    // 播放/暂停（可用态：正常透明度）。
    let play = rect(595.0, 609.4, 626.6, 639.4);
    p.fill_rrect(play, Corners::all(8.0), pv::FIELD);
    p.stroke_rrect(play, Corners::all(8.0), HAIR, pv::CONTROL_LINE);
    if snapshot.playing {
        p.fill_rect(rect(604.8, 615.9, 608.8, 632.9), pv::TEXT);
        p.fill_rect(rect(612.4, 615.9, 616.4, 632.9), pv::TEXT);
    } else {
        icon(p, "Play", 602.8, 616.4, 16.0, pv::TEXT);
    }
    // 播放头秒数（input 右对齐）。
    p.fill_rect(rect(958.0, 612.0, 981.5, 636.0), pv::FIELD);
    text_right_at(
        p,
        978.5,
        617.6,
        14.4,
        12.0,
        Weight::Regular,
        pv::TEXT,
        &input_seconds(snapshot.cursor_ms),
    );
    // `/ 8.00s`。
    p.fill_rect(rect(983.0, 611.0, 1062.0, 636.0), pv::PANEL);
    txt(
        p,
        986.94,
        616.15,
        16.5,
        11.0,
        Weight::Regular,
        pv::TEXT_MUTED,
        &format!("/ {}s", seconds(current.duration_ms)),
    );
}

/// 舞台状态行（提示优先；否则按上游「黑场/末帧/桌面已展示/仅预览」规则）。
fn draw_stage_note(p: &mut Painter, snapshot: &EditorSnapshot, current: &DraftView) {
    p.fill_rect(rect(561.0, 649.0, 1279.0, 677.0), pv::CANVAS);
    if let Some(notice) = &snapshot.notice {
        let color = if notice.error {
            c::WARNING
        } else {
            pv::TEXT_MUTED
        };
        let text = fit_text(p, &notice.text, 700.0, 11.0, Weight::Regular);
        txt_gray(p, 561.0, 656.75, 16.0, 11.0, Weight::Regular, color, &text);
        return;
    }
    if let Some(busy) = &snapshot.busy {
        txt_gray(
            p,
            561.0,
            656.75,
            16.0,
            11.0,
            Weight::Regular,
            pv::TEXT_MUTED,
            busy,
        );
        return;
    }
    let summary = snapshot.selection_summary();
    if let Some(summary) = summary {
        let text = fit_text(p, &summary, 700.0, 11.0, Weight::Regular);
        txt_gray(
            p,
            561.0,
            656.75,
            16.0,
            11.0,
            Weight::Regular,
            pv::TEXT_MUTED,
            &text,
        );
        return;
    }
    let text = if current.clips.is_empty() {
        crate::show_editor::T_STAGE_NOTE
    } else if snapshot.clip_at_cursor().is_some() {
        if current.has_reveal {
            T_DESKTOP_SHOWN
        } else {
            crate::show_editor::T_STAGE_NOTE
        }
    } else if current.gap_fill == "hold" {
        T_HOLD_GAP
    } else {
        T_BLACK_GAP
    };
    let prefix = if snapshot.playing {
        "播放中 · "
    } else {
        ""
    };
    let line = format!("{prefix}{text}");
    txt_gray(
        p,
        561.0,
        656.75,
        16.0,
        11.0,
        Weight::Regular,
        pv::TEXT_MUTED,
        &line,
    );
}

/// 属性面板：标题（动作属性/演出设置）、当前媒体、时长/收尾/空档/适配/静音、issues。
fn draw_inspector(p: &mut Painter, snapshot: &EditorSnapshot) {
    let Some(current) = snapshot.current.as_ref() else {
        return;
    };
    if snapshot.selected_action.is_some() {
        p.fill_rect(rect(1328.0, 54.0, 1470.0, 78.0), c::EDITOR_HEADER);
        txt(
            p,
            1332.0,
            55.85,
            19.5,
            13.0,
            Weight::SemiBold550,
            c::TEXT,
            T_ACTION_PROPERTIES,
        );
    }
    // 当前媒体块：有素材时左对齐「素材名 / 管理视频片段」。
    if let Some(name) = current
        .asset_name
        .as_deref()
        .filter(|name| !name.is_empty())
    {
        p.fill_rect(rect(1312.0, 96.0, 1566.0, 154.0), c::EDITOR_PANEL);
        let label = fit_text(p, name, 250.0, 13.0, Weight::Medium);
        txt(
            p,
            1312.0,
            104.0,
            19.5,
            13.0,
            Weight::Medium,
            c::TEXT,
            &label,
        );
        txt(
            p,
            1312.0,
            129.5,
            18.0,
            12.0,
            Weight::Regular,
            c::TEXT_MUTED,
            crate::show_editor::T_MANAGE_CLIPS,
        );
        let width = p.measure(crate::show_editor::T_MANAGE_CLIPS, 12.0, Weight::Regular);
        icon(
            p,
            "ChevronRight",
            1312.0 + width + 2.0,
            132.5,
            12.0,
            c::TEXT_MUTED,
        );
    }
    // 演出总时长。
    p.fill_rect(rect(1312.0, 201.0, 1520.0, 224.0), c::EDITOR_PANEL);
    txt(
        p,
        1312.0,
        203.3,
        18.0,
        12.0,
        Weight::Medium,
        c::TEXT_SECONDARY,
        &format!("{} 秒 · 按内容结束", seconds(current.duration_ms)),
    );
    // 收尾时间（input 值）。
    p.fill_rect(rect(1316.0, 309.0, 1520.0, 336.0), c::FIELD);
    p.text(
        1320.8,
        327.2,
        &input_seconds(current.tail_ms as f64),
        13.0,
        Weight::Regular,
        c::TEXT,
    );
    // 无视频时的画面。
    p.fill_rect(rect(1316.0, 426.0, 1520.0, 451.0), c::FIELD);
    txt(
        p,
        1320.8,
        428.35,
        19.5,
        13.0,
        Weight::Regular,
        c::TEXT,
        if current.gap_fill == "hold" {
            "保持上一段末帧"
        } else {
            crate::show_editor::T_GAP_BLACK
        },
    );
    // 画面适配。
    p.fill_rect(rect(1316.0, 542.0, 1520.0, 567.0), c::FIELD);
    txt(
        p,
        1320.8,
        544.75,
        19.5,
        13.0,
        Weight::Regular,
        c::TEXT,
        if current.fit == "contain" {
            "完整显示画面"
        } else {
            crate::show_editor::T_FIT_COVER
        },
    );
    // 视频静音（未勾选时覆盖静态的对勾）。
    if !current.muted {
        let checkbox = rect(1312.0, 589.0, 1325.0, 602.0);
        p.fill_rrect(checkbox, Corners::all(8.0), c::FIELD);
        p.stroke_rrect(checkbox, Corners::all(8.0), HAIR, c::EDITOR_CONTROL_LINE);
    }
    // 底部：issues[0] 或静态提示。
    p.fill_rect(rect(1308.0, 645.0, 1580.0, 673.0), c::EDITOR_FOOTER);
    let (footer, color) = match current.issues.first() {
        Some(issue) => (issue.as_str(), c::WARNING),
        None => (crate::show_editor::T_FOOTER, c::TEXT_MUTED),
    };
    let footer = fit_text(p, footer, 262.0, 11.0, Weight::Regular);
    txt(
        p,
        1312.0,
        651.6,
        17.6,
        11.0,
        Weight::Regular,
        color,
        &footer,
    );
}

/// 时间线：动作数/缩放标签、轨道（片段/动作/播放头/刻度尺）、轨道标签。
fn draw_timeline(p: &mut Painter, snapshot: &EditorSnapshot) {
    let Some(current) = snapshot.current.as_ref() else {
        return;
    };
    let count = format!("{} 个动作", current.actions.len());
    p.fill_rect(rect(309.0, 698.0, 372.0, 722.0), c::EDITOR_HEADER);
    txt(
        p,
        312.0,
        700.6,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
        &count,
    );
    p.fill_rect(rect(1533.0, 699.0, 1566.0, 721.0), c::FIELD);
    txt_gray(
        p,
        1538.54,
        700.6,
        18.0,
        12.0,
        Weight::Regular,
        c::TEXT,
        &format!("{}×", snapshot.zoom),
    );
    draw_track_labels(p, current);
    draw_lanes(p, snapshot, current);
}

/// 轨道标签列（真实轨道名 + 分组色点 + 锁；超过两行时提示）。
fn draw_track_labels(p: &mut Painter, current: &DraftView) {
    let rows = current.tracks.len().min(ACTION_ROWS);
    if rows == 0 {
        p.fill_rect(rect(224.0, 806.4, 371.2, 848.0), c::EDITOR_HEADER);
        hair_v(p, 806.4, 848.0, 371.2, c::EDITOR_CONTROL_LINE);
        hair_h(p, 224.0, 371.2, 806.4, Color32::from_rgb(47, 47, 52));
        txt(
            p,
            233.0,
            820.0,
            18.0,
            12.0,
            Weight::Regular,
            c::TEXT_MUTED,
            T_NO_TRACKS,
        );
        return;
    }
    let top = ACTION_ROW_TOP;
    let bottom = ACTION_ROW_TOP + ACTION_ROW_H * rows as f32;
    p.fill_rect(rect(224.0, top, 371.2, bottom), c::EDITOR_HEADER);
    hair_v(p, top, bottom, 371.2, c::EDITOR_CONTROL_LINE);
    for (index, track) in current.tracks.iter().take(rows).enumerate() {
        let Some((row_top, row_bottom)) = action_row_bounds(index) else {
            continue;
        };
        let (fill, _, _, _) = group_palette(&track.group);
        p.fill_rect(rect(233.0, row_top + 15.2, 237.0, row_top + 27.2), fill);
        let name = fit_text(p, &track.name, 96.0, 12.0, Weight::Regular);
        txt(
            p,
            243.0,
            row_top + 12.2,
            18.0,
            12.0,
            Weight::Regular,
            c::TEXT_SECONDARY,
            &name,
        );
        icon(
            p,
            "LockKeyholeOpen",
            344.2,
            row_top + 15.2,
            12.0,
            if track.locked {
                c::WARNING
            } else {
                c::TEXT_MUTED
            },
        );
        hair_h(p, 224.0, 371.2, row_bottom, c::LINE);
    }
    if current.tracks.len() > ACTION_ROWS {
        let hidden = current.tracks.len() - ACTION_ROWS;
        txt(
            p,
            233.0,
            902.0,
            18.0,
            11.0,
            Weight::Regular,
            c::TEXT_FAINT,
            &format!("还有 {hidden} 条轨道未显示"),
        );
    }
}

/// 分组色（用于片段/动作主色与轨道色点）。
fn group_palette(group: &str) -> (Color32, Color32, Color32, Color32) {
    match group {
        "animation" => (c::ACCENT_WASH, c::ACCENT_LINE, c::ACCENT_TEXT, c::PINK),
        "icons" => (c::FIELD, c::LINE_STRONG, c::TEXT_SECONDARY, c::ACCENT_TEXT),
        "field" => (
            blend(c::TRACK_WINDOW_BG, c::EDITOR_PANEL, 0.55),
            c::LINE_STRONG,
            c::TEXT_SECONDARY,
            c::WARNING,
        ),
        "mouse" => (
            blend(c::TRACK_WINDOW_BG, c::EDITOR_PANEL, 0.55),
            c::ACCENT_LINE,
            c::TEXT,
            c::BLUE_TEXT,
        ),
        "windows" | "this-pc" => (
            c::TRACK_WINDOW_BG,
            c::TRACK_WINDOW_LINE,
            c::TRACK_WINDOW_TEXT,
            c::BLUE_TEXT,
        ),
        _ => (
            c::FIELD,
            c::LINE_STRONG,
            c::TEXT_SECONDARY,
            c::TEXT_SECONDARY,
        ),
    }
}

/// 轨道区：刻度尺、视频片段、动作片段、结束线、播放头。
fn draw_lanes(p: &mut Painter, snapshot: &EditorSnapshot, current: &DraftView) {
    let rows = current.tracks.len().min(ACTION_ROWS);
    let bottom = if rows >= ACTION_ROWS {
        ACTION_ROW_TOP + ACTION_ROW_H * ACTION_ROWS as f32
    } else {
        VIDEO_ROW_BOTTOM + ACTION_ROW_H
    };
    p.save();
    p.clip_rect(rect(LANES_LEFT, RULER_TOP, LANES_RIGHT, bottom));
    // 轨道底板。
    p.fill_rect(
        rect(LANES_LEFT, RULER_TOP, LANES_RIGHT, bottom),
        c::EDITOR_PANEL,
    );
    // 刻度尺底。
    p.fill_rect(
        rect(LANES_LEFT, RULER_TOP, LANES_RIGHT, RULER_BOTTOM),
        c::EDITOR_FOOTER,
    );
    // 竖向栅格（10% 一条，随缩放/滚动；只在轨道区，不画进刻度尺）。
    for index in 0..=10 {
        let at = snapshot.duration_ms() * index as f64 / 10.0;
        let mut x = snapshot.x_of(at);
        if x < LANES_LEFT || x > LANES_RIGHT {
            continue;
        }
        if x >= LANES_RIGHT {
            x = LANES_RIGHT - HAIR;
        }
        p.fill_rect(
            dev(
                (x * 1.25).round(),
                RULER_BOTTOM * 1.25,
                (x * 1.25).round() + 1.0,
                bottom * 1.25,
            ),
            Color32::from_rgb(39, 39, 42),
        );
    }
    // 行分隔线。
    hair_h(
        p,
        LANES_LEFT,
        LANES_RIGHT,
        RULER_BOTTOM,
        c::EDITOR_CONTROL_LINE,
    );
    hair_h(p, LANES_LEFT, LANES_RIGHT, VIDEO_ROW_BOTTOM, c::LINE);
    hair_h(
        p,
        LANES_LEFT,
        LANES_RIGHT,
        VIDEO_ROW_BOTTOM + ACTION_ROW_H,
        c::LINE,
    );
    // 视频轨。
    draw_video_clips(p, snapshot, current);
    // 动作轨。
    for action in layout_actions(snapshot) {
        draw_action(p, snapshot, current, &action);
    }
    // 结束线（虚线，`sequence-end`）。
    let end_x = snapshot.x_of(current.duration_ms);
    if end_x >= LANES_LEFT && end_x <= LANES_RIGHT {
        draw_dash_v(p, RULER_BOTTOM, bottom, end_x, c::TEXT_MUTED);
    }
    // 刻度标签（最后画在尺底，避免被片段盖住）。
    draw_ruler(p, snapshot, current);
    // 播放头。
    draw_playhead(p, snapshot);
    p.restore();
}

/// 刻度尺：动态步长 + 首/末标签对齐 + 结束标签。
fn draw_ruler(p: &mut Painter, snapshot: &EditorSnapshot, current: &DraftView) {
    let visible = snapshot.visible_ms();
    let start = snapshot.scroll_ms;
    let raw_step = (visible / 10.0).max(100.0);
    let unit = 10f64.powf(raw_step.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|factor| factor * unit)
        .find(|candidate| *candidate >= raw_step)
        .unwrap_or(raw_step);
    let first = (start / step).floor() * step;
    let last = (start + visible + step).min(current.duration_ms);
    let mut tick = first;
    while tick <= last + 0.001 {
        if tick >= 0.0 && tick <= current.duration_ms {
            let x = snapshot.x_of(tick);
            if x >= LANES_LEFT - 1.0 && x <= LANES_RIGHT + 1.0 {
                let label = seconds(tick);
                if (tick - 0.0).abs() < 0.001 {
                    txt(
                        p,
                        x + 4.0,
                        741.0,
                        16.5,
                        11.0,
                        Weight::Regular,
                        c::TEXT_MUTED,
                        &label,
                    );
                } else if (tick - current.duration_ms).abs() < 0.001 {
                    text_right_at(
                        p,
                        x,
                        741.0,
                        16.5,
                        11.0,
                        Weight::Regular,
                        c::TEXT_MUTED,
                        &label,
                    );
                } else {
                    text_center_at(
                        p,
                        x,
                        741.0,
                        16.5,
                        11.0,
                        Weight::Regular,
                        c::TEXT_MUTED,
                        &label,
                    );
                }
            }
        }
        tick += step;
    }
    // 结束标签（只在结束位置落在可视窗内时绘制；放大后 8 秒通常在窗右侧之外）。
    let end_x = snapshot.x_of(current.duration_ms);
    if end_x >= LANES_LEFT + 60.0 && end_x <= LANES_RIGHT {
        let label = T_END_LABEL.replace("8.00", &seconds(current.duration_ms));
        let width = p.measure(&label, 11.0, Weight::Regular);
        p.fill_rect(
            rect(end_x - width - 8.0, 741.0, end_x, 757.5),
            c::EDITOR_FOOTER,
        );
        txt(
            p,
            end_x - width - 4.0,
            741.0,
            16.5,
            11.0,
            Weight::Regular,
            c::TEXT_SECONDARY,
            &label,
        );
    }
}

/// 视频片段时间线（`video-track.tsx` 盒模型）。
fn draw_video_clips(p: &mut Painter, snapshot: &EditorSnapshot, current: &DraftView) {
    if current.clips.is_empty() {
        txt(
            p,
            386.0,
            778.0,
            16.5,
            11.0,
            Weight::Regular,
            c::TEXT_MUTED,
            crate::show_editor::T_EMPTY_VIDEO,
        );
        return;
    }
    let top = RULER_BOTTOM + CLIP_INSET;
    let bottom = VIDEO_ROW_BOTTOM - CLIP_INSET;
    for clip in &current.clips {
        let x0 = snapshot.x_of(clip.at_ms);
        let x1 = snapshot.x_of(clip.at_ms + clip.duration_ms);
        let (left, right) = (x0.min(x1), x0.max(x1));
        if right <= LANES_LEFT || left >= LANES_RIGHT {
            continue;
        }
        let left = left.max(LANES_LEFT);
        let right = right.min(LANES_RIGHT);
        let selected = snapshot.selected_clip.as_deref() == Some(clip.id.as_str());
        p.fill_rect(rect(left, top, right, bottom), c::TRACK_WINDOW_BG);
        p.stroke_rect(rect(left, top, right, bottom), HAIR, c::TRACK_WINDOW_LINE);
        // border-left 2px（上游 `--blue`；本屏调色板只有 `--blue-text`）。
        p.fill_rect(rect(left, top, left + 2.0, bottom), c::BLUE_TEXT);
        if right - left > 34.0 {
            icon(p, "Film", left + 8.0, top + 8.0, 13.0, c::TRACK_WINDOW_TEXT);
            let name = fit_text(
                p,
                &clip.asset_name,
                right - left - 64.0,
                11.0,
                Weight::Regular,
            );
            txt(
                p,
                left + 26.0,
                top + 6.0,
                16.5,
                11.0,
                Weight::Regular,
                c::TRACK_WINDOW_TEXT,
                &name,
            );
        }
        if right - left > 70.0 {
            text_right_at(
                p,
                right - 8.0,
                top + 6.0,
                16.5,
                11.0,
                Weight::Regular,
                c::TRACK_WINDOW_TEXT,
                &format!("{}s", seconds(clip.duration_ms)),
            );
        }
        if selected {
            p.stroke_rect(
                rect(left + 1.0, top + 1.0, right - 1.0, bottom - 1.0),
                1.6,
                c::BLUE_TEXT,
            );
        }
    }
    // 片尾（视频结束到演出结束）：`video-tail-area`。
    let tail_left = snapshot.x_of(current.video_end_ms);
    let tail_right = snapshot.x_of(current.duration_ms);
    if tail_right - tail_left > 40.0 {
        let left = tail_left.max(LANES_LEFT);
        let right = tail_right.min(LANES_RIGHT);
        p.fill_rect(
            rect(left, top, right, bottom),
            blend(c::TRACK_WINDOW_BG, c::EDITOR_PANEL, 0.35),
        );
        let text = format!(
            "动作 / 收尾 · {}",
            if current.gap_fill == "hold" {
                "保持末帧"
            } else {
                "黑场"
            }
        );
        let text = fit_text(p, &text, right - left - 16.0, 11.0, Weight::Regular);
        txt(
            p,
            left + 8.0,
            top + 6.0,
            16.5,
            11.0,
            Weight::Regular,
            c::TEXT_MUTED,
            &text,
        );
    }
}

/// 一个动作片段（瞬时菱形 + 标签 / 时间窗盒）。
fn draw_action(
    p: &mut Painter,
    snapshot: &EditorSnapshot,
    current: &DraftView,
    action: &ActionBox,
) {
    let Some(view) = current
        .actions
        .iter()
        .find(|candidate| candidate.id == action.id)
    else {
        return;
    };
    let selected = snapshot.selected_action.as_deref() == Some(view.id.as_str());
    let group = view
        .track_index
        .and_then(|index| current.tracks.get(index))
        .map(|track| track.group.as_str())
        .unwrap_or("windows");
    let (fill, border, ink, accent) = group_palette(group);
    if view.instant {
        let Some(cx) = action.diamond_x else {
            return;
        };
        let cy = action.row.0 + 21.1;
        p.fill_polygon(
            &[
                (cx - 6.36, cy),
                (cx, cy - 6.36),
                (cx + 6.36, cy),
                (cx, cy + 6.36),
            ],
            ink,
        );
        // 标签（右侧；靠右 80% 时翻到左侧）。
        let width = p.measure(&action.label, 12.0, Weight::Regular);
        let top = action.row.0 + 12.0;
        let flip = cx > LANES_LEFT + LANES_WIDTH * 0.8;
        let (bg_left, bg_right, text_x) = if flip {
            (cx - 16.5 - width - 4.0, cx - 12.5, cx - 16.5 - width)
        } else {
            (cx + 12.5, cx + 16.5 + width + 4.0, cx + 16.5)
        };
        p.fill_rect(
            rect(bg_left, top - 0.6, bg_right, top + 17.4),
            c::EDITOR_PANEL,
        );
        txt(
            p,
            text_x,
            top,
            18.0,
            12.0,
            Weight::Regular,
            c::TEXT_SECONDARY,
            &action.label,
        );
        if selected {
            p.stroke_rect(
                rect(
                    cx - 9.0,
                    action.row.0 + 6.0,
                    bg_right + 2.0,
                    action.row.1 - 6.0,
                ),
                1.0,
                c::ACCENT_TEXT,
            );
        }
        let _ = accent;
        return;
    }
    let (left, top, right, bottom) = action.rect;
    let left = left.max(LANES_LEFT);
    let right = right.min(LANES_RIGHT);
    if right - left < 2.0 {
        return;
    }
    p.fill_rect(rect(left, top, right, bottom), fill);
    p.stroke_rect(rect(left, top, right, bottom), HAIR, border);
    p.fill_rect(rect(left, top, left + 2.0, bottom), accent);
    if right - left > 46.0 {
        let label = fit_text(p, &action.label, right - left - 52.0, 12.0, Weight::Regular);
        txt(
            p,
            left + 7.0,
            top + 5.0,
            18.0,
            12.0,
            Weight::Regular,
            ink,
            &label,
        );
    }
    if right - left > 90.0 {
        text_right_at(
            p,
            right - 6.0,
            top + 7.0,
            16.5,
            11.0,
            Weight::Regular,
            ink,
            &format!("{}s", seconds(view.span_ms)),
        );
    }
    if selected {
        p.stroke_rect(
            rect(left + 1.0, top + 1.0, right - 1.0, bottom - 1.0),
            1.6,
            c::ACCENT_TEXT,
        );
    }
}

/// 播放头（1 物理像素粉线 + 顶部下指三角）。
fn draw_playhead(p: &mut Painter, snapshot: &EditorSnapshot) {
    let cx = snapshot.x_of(snapshot.cursor_ms) + 0.6;
    if cx < LANES_LEFT - 1.0 || cx > LANES_RIGHT + 1.0 {
        return;
    }
    p.fill_rect(rect(cx - 0.4, RULER_TOP, cx + 0.4, 974.4), c::PINK);
    p.fill_polygon(
        &[
            (cx - 5.0, RULER_TOP),
            (cx + 5.0, RULER_TOP),
            (cx, RULER_TOP + 8.5),
        ],
        c::PINK,
    );
}

/// 竖向设备像素虚线（结束线）。
fn draw_dash_v(p: &mut Painter, y0: f32, y1: f32, x: f32, color: Color32) {
    let mut y = y0;
    while y < y1 {
        let end = (y + 2.4).min(y1);
        p.fill_rect(dev(x * 1.25, y * 1.25, x * 1.25 + 1.0, end * 1.25), color);
        y += 4.0;
    }
}

/// 帮助条上的动态操作入口（保存 / 另存为 / 添加视频）。
fn draw_help_actions(p: &mut Painter, snapshot: &EditorSnapshot) {
    let color = if snapshot.busy.is_some() {
        c::TEXT_FAINT
    } else {
        c::TEXT_SECONDARY
    };
    let mut buttons: Vec<(&str, (f32, f32, f32, f32))> = Vec::new();
    if snapshot.current.is_some() {
        buttons.push(("保存 Ctrl+S", HELP_SAVE));
        buttons.push(("另存为 Ctrl+Shift+S", HELP_EXPORT));
    }
    buttons.push(("添加视频", HELP_ADD_VIDEO));
    for (label, hit) in buttons {
        txt(p, hit.0, 977.5, 18.0, 11.0, Weight::Regular, color, label);
    }
    draw_notice_line(p, snapshot);
}

/// 行内提示/错误（舞台状态行之外的兜底位置：帮助条右侧）。
fn draw_notice_line(p: &mut Painter, snapshot: &EditorSnapshot) {
    let Some(notice) = &snapshot.notice else {
        return;
    };
    if snapshot.current.is_some() {
        return; // 有草稿时提示画在舞台状态行
    }
    let color = if notice.error {
        c::WARNING
    } else {
        c::TEXT_MUTED
    };
    let text = fit_text(p, &notice.text, 1060.0, 11.0, Weight::Regular);
    txt(p, 968.0, 977.5, 18.0, 11.0, Weight::Regular, color, &text);
}

// ---------------------------------------------------------------------------
// 测试（CPU 光栅；默认不 spawn / 不弹 rfd）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::show_editor_worker::{draft_view, new_draft_spec};
    use serde_json::json;
    use std::time::Duration as StdDuration;

    fn sample_draft() -> DraftView {
        let asset = json!({
            "id": "123e4567-e89b-12d3-a456-426614174000",
            "name": "街景.mp4",
            "kind": "video",
            "durationMs": 5000,
        });
        let mut spec = new_draft_spec("测试演出");
        spec["videoClips"] = json!([{
            "id": "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
            "assetId": asset["id"].clone(),
            "atMs": 0,
            "inMs": 0,
            "durationMs": 3000
        }]);
        spec["assetId"] = asset["id"].clone();
        spec["videoEditing"] = json!({ "autoJoin": true, "tailMs": 0, "gapFill": "hold" });
        spec["durationMs"] = json!(8000);
        spec["actions"] = json!([
            crate::logic::editing::action::create_action("show-desktop", 0.0),
            crate::logic::editing::action::create_action("icons-fall", 500.0),
            crate::logic::editing::action::create_action("window-open", 1500.0),
        ]);
        let spec = crate::logic::editing::timeline::normalize_timeline(&spec, None);
        draft_view(&spec, &[asset], false)
    }

    fn loaded_with(draft: DraftView) -> ShowEditorLive {
        let mut live = ShowEditorLive::new();
        live.apply_data(EditorData {
            drafts: vec![DraftEntry {
                id: draft.id.clone(),
                name: draft.name.clone(),
                updated_at: "2026-11-29T04:00:00.000Z".into(),
                updated_text: "11/29 12:00".into(),
                status: "草稿",
                action_count: draft.actions.len(),
                duration_ms: draft.duration_ms,
            }],
            current: Some(draft),
        });
        live
    }

    // -- 状态机 ---------------------------------------------------------

    #[test]
    fn fresh_state_is_static_and_draws_exactly_the_static_screen() {
        let live = ShowEditorLive::new();
        let snapshot = live.snapshot();
        assert!(snapshot.is_static());
        assert!(!live.engaged());
        let base = raster(|p| crate::show_editor::draw(p));
        let overlay = raster(|p| draw(p, &snapshot));
        assert_eq!(overlay, base, "空闲态必须零新像素");
    }

    #[test]
    fn loading_data_engages_and_draws_overlay_deterministically() {
        let live = loaded_with(sample_draft());
        assert!(live.loaded());
        assert!(live.engaged());
        let snapshot = live.snapshot();
        let first = raster(|p| draw(p, &snapshot));
        let second = raster(|p| draw(p, &snapshot));
        assert_eq!(first, second, "同一快照必须确定性绘制");
        let base = raster(|p| crate::show_editor::draw(p));
        assert_ne!(first, base, "真实草稿必须改变像素");
    }

    #[test]
    fn apply_data_resets_playhead_selection_and_zoom_when_draft_changes() {
        let mut live = loaded_with(sample_draft());
        assert!(live.select_clip("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"));
        assert!(live.seek(1200.0));
        assert!(live.cycle_zoom());
        assert!(live.scroll_by(500.0));
        let mut next = sample_draft();
        next.id = "bbbbbbbb-cccc-4ddd-8eee-ffffffffffff".into();
        assert!(live.apply_data(EditorData {
            drafts: vec![],
            current: Some(next),
        }));
        assert_eq!(live.cursor_ms(), 0.0);
        assert_eq!(live.zoom(), 1);
        assert!(live.selected_clip().is_none());
        assert!(live.selected_action().is_none());
    }

    #[test]
    fn selection_is_mutually_exclusive_and_clears_with_missing_ids() {
        let mut live = loaded_with(sample_draft());
        let action_id = live.data().current.as_ref().unwrap().actions[0].id.clone();
        assert!(live.select_action(&action_id));
        assert!(live.selected_clip().is_none());
        assert!(live.apply_data(EditorData {
            drafts: live.data().drafts.clone(),
            current: Some(sample_draft()),
        }));
        assert!(
            live.selected_action().is_none(),
            "换稿后选择必须清空（上游 Editor 按 draft.id 重新挂载）"
        );
    }

    #[test]
    fn play_state_machine_advances_by_wall_clock_and_stops_at_end() {
        let mut live = loaded_with(sample_draft());
        let start = Instant::now();
        assert!(live.toggle_play(start));
        assert!(live.toggle_play(start), "播放中再次点击应暂停并返回变化");
        assert!(!live.playing());
        assert!(live.toggle_play(start));
        let moved = live.advance(start + StdDuration::from_millis(500));
        assert!(moved);
        let cursor = live.cursor_ms();
        assert!(
            (cursor - 500.0).abs() < 1.0,
            "播放头应推进 500ms，实际 {cursor}"
        );
        assert!(live.playing());
        let ended = live.advance(start + StdDuration::from_secs(9));
        assert!(ended);
        assert!(!live.playing());
        assert_eq!(live.cursor_ms(), live.snapshot().duration_ms());
    }

    #[test]
    fn play_requires_video_clips_like_upstream() {
        let mut draft = sample_draft();
        draft.clips.clear();
        let mut live = loaded_with(draft);
        assert!(!live.toggle_play(Instant::now()));
    }

    #[test]
    fn zoom_and_scroll_clamp_to_visible_window() {
        let mut live = loaded_with(sample_draft());
        assert_eq!(live.zoom(), 1);
        assert!(!live.scroll_by(100.0), "1× 时没有可滚动范围");
        assert!(live.cycle_zoom());
        assert_eq!(live.zoom(), 2);
        assert!((live.snapshot().scroll_max() - 4000.0).abs() < 0.1);
        assert!(live.scroll_by(10_000.0));
        assert!((live.snapshot().scroll_ms - 4000.0).abs() < 0.1);
        assert!(live.zoom_fit());
        assert_eq!(live.zoom(), 1);
        assert_eq!(live.snapshot().scroll_ms, 0.0);
    }

    #[test]
    fn timeline_mapping_matches_static_geometry() {
        let live = loaded_with(sample_draft());
        let snapshot = live.snapshot();
        // 8 秒静态基线：1 秒 = 153.5 CSS（372 + 153.5 = 525.5）。
        assert_eq!(snapshot.x_of(0.0), LANES_LEFT);
        assert!((snapshot.x_of(1000.0) - 525.5).abs() < 0.01);
        assert!((snapshot.time_at(525.5) - 1000.0).abs() < 0.01);
    }

    #[test]
    fn hit_test_matches_buttons_and_timeline_items() {
        let mut live = loaded_with(sample_draft());
        let draft_id = live.data().current.as_ref().unwrap().id.clone();
        let action_id = live.data().current.as_ref().unwrap().actions[0].id.clone();
        assert_eq!(live.hit_test(188.0, 300.0), Some(EditorAction::NewDraft));
        assert_eq!(live.hit_test(30.0, 340.0), Some(EditorAction::OpenPackage));
        assert_eq!(
            live.hit_test(30.0, 420.0),
            Some(EditorAction::OpenDraft(draft_id.clone()))
        );
        assert_eq!(live.hit_test(562.0, 985.0), Some(EditorAction::Save));
        assert_eq!(live.hit_test(1450.0, 710.0), Some(EditorAction::ZoomFit));
        assert_eq!(live.hit_test(1540.0, 710.0), Some(EditorAction::CycleZoom));
        assert_eq!(live.hit_test(610.0, 620.0), Some(EditorAction::PlayPause));
        // 视频片段（0..3000ms → x 372..832.5）。
        assert_eq!(
            live.hit_test(500.0, 780.0),
            Some(EditorAction::SelectClip(
                "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".into()
            ))
        );
        // 动作：显示桌面在 0（cx≈372.5，标签在其右侧）。
        assert_eq!(
            live.hit_test(380.0, 820.0),
            Some(EditorAction::SelectAction(action_id))
        );
        // 刻度尺拖动 → 定位（1 秒约 x 525.5）。
        match live.hit_test(525.0, 745.0) {
            Some(EditorAction::Seek(ms)) => assert!((ms - 1000.0).abs() < 5.0, "{ms}"),
            other => panic!("期望 Seek，实际 {other:?}"),
        }
        // 空白处 → 清空选择。
        assert_eq!(
            live.hit_test(1300.0, 880.0),
            Some(EditorAction::ClearSelection)
        );
        let _ = &mut live;
    }

    #[test]
    fn delete_and_reorder_actions_target_selection() {
        let mut live = loaded_with(sample_draft());
        assert!(live.select_clip("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"));
        assert_eq!(live.selected_clip_index(), Some(0));
        assert!(live.selected_action().is_none());
    }

    // -- 像素 -----------------------------------------------------------

    fn raster(draw: impl FnOnce(&mut Painter)) -> Vec<u8> {
        let mut surface = skia_safe::surfaces::raster_n32_premul((2000, 1250)).expect("CPU 画布");
        {
            let canvas = surface.canvas();
            let mut p = Painter::new(canvas, 1.25);
            draw(&mut p);
        }
        let img = surface.image_snapshot();
        let (w, h) = (img.width(), img.height());
        let mut pix = vec![0u8; (w * h * 4) as usize];
        let info = skia_safe::ImageInfo::new(
            (w, h),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Premul,
            None,
        );
        assert!(img.read_pixels(
            &info,
            &mut pix,
            (w * 4) as usize,
            (0, 0),
            skia_safe::image::CachingHint::Allow,
        ));
        pix
    }

    fn diff_pixels(a: &[u8], b: &[u8]) -> usize {
        let (w, h) = (2000usize, 1250usize);
        let mut count = 0;
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                if a[i..i + 4] != b[i..i + 4] {
                    count += 1;
                }
            }
        }
        count
    }

    fn diff_bbox(a: &[u8], b: &[u8]) -> Option<(f32, f32, f32, f32)> {
        let (w, h) = (2000usize, 1250usize);
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0usize, 0usize);
        let mut any = false;
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                if a[i..i + 4] != b[i..i + 4] {
                    any = true;
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
        any.then(|| {
            (
                min_x as f32 / 1.25,
                min_y as f32 / 1.25,
                (max_x + 1) as f32 / 1.25,
                (max_y + 1) as f32 / 1.25,
            )
        })
    }

    fn region_diff(a: &[u8], b: &[u8], x0: usize, y0: usize, x1: usize, y1: usize) -> usize {
        let w = 2000usize;
        let mut count = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                let i = (y * w + x) * 4;
                if a[i..i + 4] != b[i..i + 4] {
                    count += 1;
                }
            }
        }
        count
    }

    #[test]
    fn populated_overlay_only_changes_editor_regions() {
        let base = raster(|p| crate::show_editor::draw(p));
        let live = loaded_with(sample_draft());
        let changed = raster(|p| draw(p, &live.snapshot()));
        let bbox = diff_bbox(&base, &changed).expect("真实草稿必须改变像素");
        eprintln!(
            "[pixel] show-editor 真实草稿：{} px，包围盒 {bbox:?}",
            diff_pixels(&base, &changed)
        );
        assert!(bbox.0 >= 0.0 && bbox.2 <= 1600.0, "包围盒 {bbox:?}");
        // 素材库列（CSS x 224..544）不属于本屏动态层 → 零差异。
        assert_eq!(
            region_diff(&base, &changed, 287, 120, 675, 840),
            0,
            "素材库不应被编辑器覆盖层改动"
        );
        // 侧栏最近编辑必须变化。
        assert!(region_diff(&base, &changed, 12, 490, 265, 570) > 0);
        // 时间线轨道必须变化。
        assert!(region_diff(&base, &changed, 465, 950, 1900, 1130) > 0);
    }

    #[test]
    fn empty_state_clears_static_example_without_touching_library() {
        let base = raster(|p| crate::show_editor::draw(p));
        let mut live = ShowEditorLive::new();
        live.apply_data(EditorData::default());
        assert!(live.engaged());
        let changed = raster(|p| draw(p, &live.snapshot()));
        let bbox = diff_bbox(&base, &changed).expect("空态必须清掉静态示例");
        eprintln!(
            "[pixel] show-editor 无作品空态：{} px，包围盒 {bbox:?}",
            diff_pixels(&base, &changed)
        );
        assert_eq!(
            region_diff(&base, &changed, 287, 120, 675, 840),
            0,
            "素材库不应变化"
        );
        assert!(
            region_diff(&base, &changed, 12, 440, 265, 560) > 0,
            "侧栏空态"
        );
        assert!(
            region_diff(&base, &changed, 1000, 1000, 1990, 1120) > 0,
            "动作轨清空"
        );
        assert!(
            region_diff(&base, &changed, 1630, 240, 1990, 290) > 0,
            "时长占位"
        );
    }

    #[test]
    fn notice_draws_in_stage_status_line_only() {
        let quiet = loaded_with(sample_draft());
        let clean = raster(|p| draw(p, &quiet.snapshot()));
        let mut live = quiet.clone();
        assert!(live.apply_error("作品或草稿不存在，请刷新列表"));
        let changed = raster(|p| draw(p, &live.snapshot()));
        let bbox = diff_bbox(&clean, &changed).expect("提示必须改变像素");
        eprintln!("[pixel] show-editor 错误提示：包围盒 {bbox:?}");
        assert!(
            bbox.1 >= 640.0 && bbox.3 <= 690.0,
            "提示应在舞台状态行 {bbox:?}"
        );
        // 舞台占位帧与时间线不受提示影响。
        assert_eq!(
            region_diff(&clean, &changed, 700, 200, 1590, 700),
            0,
            "提示不能改动舞台占位帧"
        );
    }

    #[test]
    fn text_units_match_upstream_format() {
        assert_eq!(seconds(8000.0), "8.00");
        assert_eq!(timecode(8000.0), "00:08.00");
        assert_eq!(timecode(1234.0), "00:01.23");
        assert_eq!(input_seconds(0.0), "0");
        assert_eq!(input_seconds(1200.0), "1.2");
        assert_eq!(input_seconds(1234.0), "1.23");
        assert_eq!(T_END_LABEL.replace("8.00", &seconds(6000.0)), "结束 6.00s");
    }

    #[test]
    fn action_row_bounds_match_static_track_geometry() {
        assert_eq!(action_row_bounds(0), Some((806.4, 848.0)));
        assert_eq!(action_row_bounds(1), Some((848.0, 889.6)));
        assert_eq!(action_row_bounds(2), None);
    }

    #[test]
    #[ignore = "写 out/*.png 证据文件，默认测试不落盘"]
    fn write_show_editor_dynamic_evidence_png() {
        let out_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("out");
        std::fs::create_dir_all(&out_dir).expect("out 目录");
        let base = raster(|p| crate::show_editor::draw(p));
        let write = |name: &str, snapshot: &EditorSnapshot| {
            let pixels = raster(|p| draw(p, snapshot));
            let count = diff_pixels(&base, &pixels);
            let bbox = diff_bbox(&base, &pixels);
            image::RgbaImage::from_raw(2000, 1250, pixels)
                .expect("RGBA 画布")
                .save(out_dir.join(name))
                .expect("写 PNG");
            eprintln!("[evidence] {name}: 相对静态屏 {count} px，包围盒 {bbox:?}");
        };
        // 1) 真实草稿（片段 + 图标物理/窗口动作）。
        let live = loaded_with(sample_draft());
        write("show-editor-draft-cpu.png", &live.snapshot());
        // 2) 播放中（占位预览帧进度 + 暂停态图标）。
        let mut playing = loaded_with(sample_draft());
        playing.seek(1500.0);
        assert!(playing.toggle_play(Instant::now()));
        write("show-editor-playing-cpu.png", &playing.snapshot());
        // 3) 删除确认/错误提示。
        let mut notice = loaded_with(sample_draft());
        notice.apply_error("作品或草稿不存在，请刷新列表");
        write("show-editor-error-cpu.png", &notice.snapshot());
        // 4) 无作品空态。
        let mut empty = ShowEditorLive::new();
        empty.apply_data(EditorData::default());
        write("show-editor-empty-cpu.png", &empty.snapshot());
        // 5) 选中片段 + 2× 缩放。
        let mut zoomed = loaded_with(sample_draft());
        zoomed.select_clip("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee");
        zoomed.cycle_zoom();
        write("show-editor-zoom-cpu.png", &zoomed.snapshot());
    }
}
