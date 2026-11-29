//! 「任务中心」交互层：真实生成任务 → 筛选/排序 → 任务卡绘制 + 命中区。
//!
//! 静态底图仍是 [`crate::task_center::draw`]（12 屏像素基线里的 task-center 空闲态，
//! 逐像素不变）。本模块只在**有任务 / 有筛选 / 有提示**时，用同一 Skia 画笔在底图
//! 之上补画任务卡与筛选选中态：
//!
//! - 数据来源是 [`crate::task_center_worker::TaskCenterData`]（生成域持久化的真实任务）；
//! - 筛选（最近/进行中/完成/失败/已取消）与排序规则逐条对照上游
//!   `apps/desktop/renderer/src/task-center.tsx:10-11`；
//! - 任务卡排版对照 `studio.css` 的 `.studio-job`（`border-top:1px --line`、
//!   `padding:18px 0`、标题 13px/500、时间 11px muted、阶段 12px textSecondary
//!   `margin:6px 0`、输入摘要 11px muted、进度条 3px `--pink`、按钮 35 高 8px 圆角）；
//! - 空态文案与上游一致：`最近` 无任务 → 「还没有生成任务」，其它筛选 → 「没有这类任务」；
//! - **空闲态零新像素**：[`TaskCenterSnapshot::is_idle`] 为真时 `draw` 与
//!   `crate::task_center::draw` 完全同一份绘制（单测逐字节守住）；
//! - 操作（取消/重试/查看结果/回到画布/筛选/关闭）只经 [`TaskAction`] 交给主窗口，
//!   由主窗口入队 [`crate::task_center_worker::TaskCommand`] 或导航——本模块**不碰**
//!   Store、生成域与文件系统。
//!
//! # 与上游的差异（记录在 `docs/task-center-report.md`）
//!
//! - 上游是覆盖在**当前页**上的抽屉，这里是一个屏幕；「关闭 X」= 回聊天页。
//! - 上游失败卡有「复制诊断」、成功卡有「做成演出」：诊断复制/演出编辑不在本次范围，
//!   屏上改为「重试 + 回到画布」（失败）与「查看结果 + 回到画布」（成功）。
//! - 「查看结果」用系统默认程序打开结果文件（上游是应用内素材查看器）。
//! - 任务卡不在参考图里（参考图是空任务默认态），因此**卡片像素没有像素基线**：
//!   只做「空闲态 0 差异 + 有任务时差异数量/包围盒」的记录（见报告 §像素）。

use std::time::{Duration, Instant};

use egui::Color32;

use crate::pixels::{baseline, rect_px, snap, HAIR};
use crate::skia_painter::fonts::Weight;
use crate::skia_painter::painter::{Corners, Painter, RectF};
use crate::task_center::{
    c, CONTENT_X, EMPTY_BTN, EMPTY_BTN_ICON, EMPTY_BTN_TEXT, EMPTY_ICON, EMPTY_NOTE, EMPTY_TITLE,
    FILTERS, FILTER_BTNS, FILTER_BTN_H, FILTER_BTN_TOP, FILTER_TEXT_TOP, FILTER_TEXT_X, PANEL,
    T_EMPTY_ACTION, T_EMPTY_NOTE, T_EMPTY_TITLE, T_FILTERS,
};
use crate::task_center_worker::{format_created_at, JobState, TaskCenterData, TaskJob, TaskResult};

// ---------------------------------------------------------------------------
// 文案（上游逐字；测试保证）
// ---------------------------------------------------------------------------

/// 非「最近」筛选下的空态标题（`task-center.tsx:18`）。
pub const T_EMPTY_TITLE_FILTERED: &str = "没有这类任务";
/// 已取消任务卡的尾部小字（`task-center.tsx:16` 的 `<small>已取消</small>`）。
pub const T_CANCELLED: &str = "已取消";
/// 取消按钮（进行中）。
pub const T_CANCEL: &str = "取消生成";
/// 取消按钮（已请求取消、等待引擎清理；上游禁用同款按钮）。
pub const T_CANCELLING: &str = "正在取消";
/// 失败卡重试按钮（上游失败卡此处是「复制诊断」；重试是本屏的生成域操作）。
pub const T_RETRY: &str = "重试";
/// 成功卡查看结果按钮（上游 `查看结果`）。
pub const T_OPEN_RESULT: &str = "查看结果";
/// 回到画布（上游失败/成功卡都有）。
pub const T_CANVAS: &str = "回到画布";

// ---------------------------------------------------------------------------
// 令牌（docs/theme.json colors.dark；测试与 task_center 的令牌一起校验）
// ---------------------------------------------------------------------------

/// `--text-secondary`（任务卡阶段文案）。
const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xc4, 0xc4, 0xce);
/// `--error-text`（失败卡错误、屏上错误提示）。
const ERROR_TEXT: Color32 = Color32::from_rgb(0xf2, 0xb0, 0x9a);
/// `--pink`（进度条已完成段）。
const PINK: Color32 = Color32::from_rgb(0xe8, 0x71, 0x91);

// ---------------------------------------------------------------------------
// 几何（CSS 像素；来源见模块文档的 CSS 行）
// ---------------------------------------------------------------------------

/// 卡片区顶 = 静态空态区顶（筛选器 `margin:18px 0` 之后）。
pub const CARDS_TOP: f32 = crate::task_center::EMPTY_TOP;
/// 卡片上下 padding（`.studio-job{padding:18px 0}`）。
pub const CARD_PAD: f32 = 18.0;
/// 标题字号/行高（`.studio-job h3{font-size:13px}`，根行高 1.5）。
pub const TITLE_SIZE: f32 = 13.0;
/// 标题行高。
pub const TITLE_LINE: f32 = 19.5;
/// 时间/百分比/摘要字号（`.studio-job time,.studio-job small,.studio-job>div>span`）。
pub const META_SIZE: f32 = 11.0;
/// 时间/百分比/摘要行高。
pub const META_LINE: f32 = 16.5;
/// 阶段与错误文案字号（`.studio-job p{font-size:12px}`）。
pub const STAGE_SIZE: f32 = 12.0;
/// 阶段与错误文案行高。
pub const STAGE_LINE: f32 = 18.0;
/// `p` 的上下外边距（`.studio-job p{margin:6px 0}`）。
pub const BLOCK_MARGIN: f32 = 6.0;
/// 进度条高度（`.studio-job progress{height:3px}`）。
pub const PROGRESS_H: f32 = 3.0;
/// 按钮高度（`button{min-height:35px}`）。
pub const BUTTON_H: f32 = 35.0;
/// 按钮字号（`.studio-job button{font-size:11px}`）。
pub const BUTTON_FONT: f32 = 11.0;
/// 按钮图标与文字的间距（`button{gap:8px}`）。
pub const BUTTON_GAP: f32 = 8.0;
/// 普通按钮左右内边距（`button{padding:7px 13px}`）。
pub const BUTTON_PAD: f32 = 13.0;
/// `.text-button` 左右内边距（`button.text-button{padding:6px 8px}`）。
pub const TEXT_BUTTON_PAD: f32 = 8.0;
/// 按钮圆角（`--radius-control: 8px`）。
pub const BUTTON_RADIUS: f32 = 8.0;
/// 卡片图标尺寸：`X size={12}`（取消）。
pub const ICON_CANCEL: f32 = 12.0;
/// 卡片图标尺寸：`ArrowRight`/`Film`/`Copy` 都是 13（用到 13 的按钮）。
pub const ICON_LABEL: f32 = 13.0;
/// 关闭按钮命中区（X 图标 16px + `.icon-button` 5px padding + 30×30 最小尺寸）。
pub const CLOSE_HIT: (f32, f32, f32, f32) = (1549.0, 54.6, 1579.0, 84.6);
/// 有进行中任务时的轮询间隔（上游靠主进程 `changed()` 推送；本工程按帧轮询）。
pub const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// 屏幕 id（主窗口按它切交互层）。
pub const SCREEN_ID: &str = "task-center";

// ---------------------------------------------------------------------------
// 数据 / 状态
// ---------------------------------------------------------------------------

/// 任务筛选（顺序与 `T_FILTERS` 一致）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TaskFilter {
    /// 最近：除「已取消」以外的全部任务。
    #[default]
    Recent,
    /// 进行中：`queued/preparing/running/cancelling`。
    Active,
    /// 完成。
    Succeeded,
    /// 失败。
    Failed,
    /// 已取消。
    Cancelled,
}

impl TaskFilter {
    /// 五个筛选项（顺序 = 上游 `[['recent','最近'],['active','进行中'],...]`）。
    pub const ALL: [Self; 5] = [
        Self::Recent,
        Self::Active,
        Self::Succeeded,
        Self::Failed,
        Self::Cancelled,
    ];

    /// 屏上序号（0..5，与 [`FILTER_BTNS`] 对应）。
    pub const fn index(self) -> usize {
        match self {
            Self::Recent => 0,
            Self::Active => 1,
            Self::Succeeded => 2,
            Self::Failed => 3,
            Self::Cancelled => 4,
        }
    }

    /// 屏上文案（复用静态屏的逐字常量）。
    pub fn label(self) -> &'static str {
        T_FILTERS[self.index()]
    }

    /// 上游筛选表达式（`task-center.tsx:10`）：
    /// `recent` → `state !== 'cancelled'`；`active` → `!complete`；其余精确匹配。
    pub const fn matches(self, state: JobState) -> bool {
        match self {
            Self::Recent => !matches!(state, JobState::Cancelled),
            Self::Active => !state.is_complete(),
            Self::Succeeded => matches!(state, JobState::Succeeded),
            Self::Failed => matches!(state, JobState::Failed),
            Self::Cancelled => matches!(state, JobState::Cancelled),
        }
    }
}

/// 屏上提示（操作失败=错误色；目前只有错误提示）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// 文案（上游错误文案逐字）。
    pub text: String,
    /// 是否错误色。
    pub error: bool,
}

impl Notice {
    /// 成功提示。
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            error: false,
        }
    }

    /// 错误提示。
    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            error: true,
        }
    }
}

/// 本帧绘制/命中用的快照（筛选后的任务列表 + 选中项 + 提示）。
#[derive(Debug, Clone, PartialEq)]
pub struct TaskCenterSnapshot {
    /// 已按上游规则筛选并排序的任务。
    pub jobs: Vec<TaskJob>,
    /// 当前筛选。
    pub filter: TaskFilter,
    /// 提示。
    pub notice: Option<Notice>,
    /// 是否已经从生成域读到过数据。
    pub loaded: bool,
}

impl TaskCenterSnapshot {
    /// 是否与静态基线完全相同（不画任何覆盖层）。
    pub fn is_idle(&self) -> bool {
        self.jobs.is_empty() && self.filter == TaskFilter::Recent && self.notice.is_none()
    }

    /// 空态标题（`最近` → 还没有生成任务；其余 → 没有这类任务）。
    pub fn empty_title(&self) -> &'static str {
        if self.filter == TaskFilter::Recent {
            T_EMPTY_TITLE
        } else {
            T_EMPTY_TITLE_FILTERED
        }
    }
}

/// 屏上动作（主窗口执行；本模块不碰生成域）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskAction {
    /// 关闭抽屉（回聊天页）。
    Close,
    /// 切换筛选（纯屏上状态）。
    Filter(TaskFilter),
    /// 取消进行中的任务。
    Cancel(String),
    /// 重试失败的任务。
    Retry(String),
    /// 打开任务结果（系统默认程序）。
    OpenResult(String),
    /// 打开创作画布（空态按钮 / 卡片的「回到画布」）。
    OpenCanvas,
}

/// 「任务中心」交互状态机。
#[derive(Debug, Clone)]
pub struct TaskCenterLive {
    data: TaskCenterData,
    loaded: bool,
    filter: TaskFilter,
    notice: Option<Notice>,
    refreshing: bool,
    last_refresh: Option<Instant>,
}

impl Default for TaskCenterLive {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskCenterLive {
    /// 新建（空闲态：与静态基线逐像素相同）。
    pub fn new() -> Self {
        Self {
            data: TaskCenterData::default(),
            loaded: false,
            filter: TaskFilter::Recent,
            notice: None,
            refreshing: false,
            last_refresh: None,
        }
    }

    /// 是否已经读取过生成域（诊断/测试）。
    pub fn loaded(&self) -> bool {
        self.loaded
    }

    /// 当前筛选。
    pub fn filter(&self) -> TaskFilter {
        self.filter
    }

    /// 当前提示。
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    /// 最近一次从生成域读到的原始数据（诊断/测试）。
    pub fn data(&self) -> &TaskCenterData {
        &self.data
    }

    /// 生成域里是否有进行中的任务（决定轮询）。
    pub fn has_active(&self) -> bool {
        self.data.has_active()
    }

    /// 本帧要绘制的任务（筛选 + 上游排序）。
    pub fn jobs(&self) -> Vec<TaskJob> {
        let mut jobs: Vec<TaskJob> = self
            .data
            .jobs
            .iter()
            .filter(|job| self.filter.matches(job.state))
            .cloned()
            .collect();
        // 上游：`Number(complete.has(a.state)) - Number(complete.has(b.state))
        //        || b.createdAt.localeCompare(a.createdAt)` —— 未完成在前，其余按创建时间倒序。
        jobs.sort_by(|left, right| {
            left.state
                .is_complete()
                .cmp(&right.state.is_complete())
                .then_with(|| right.created_at.cmp(&left.created_at))
        });
        jobs
    }

    /// 取本帧快照。
    pub fn snapshot(&self) -> TaskCenterSnapshot {
        TaskCenterSnapshot {
            jobs: self.jobs(),
            filter: self.filter,
            notice: self.notice.clone(),
            loaded: self.loaded,
        }
    }

    /// 是否有非静态内容需要绘制。
    pub fn engaged(&self) -> bool {
        !self.snapshot().is_idle()
    }

    /// 切换筛选；返回是否有变化。
    pub fn set_filter(&mut self, filter: TaskFilter) -> bool {
        if self.filter == filter {
            return false;
        }
        self.filter = filter;
        true
    }

    /// 是否需要在本帧入队 `Refresh`（并记录本次刷新时刻）。
    ///
    /// - `force`：刚进入屏幕 / 刚从操作返回；
    /// - 未读过数据时总是刷新；
    /// - 有进行中任务时按 [`POLL_INTERVAL`] 轮询；
    /// - 一次只允许一条刷新在途（`refreshing`）。
    pub fn refresh_due(&mut self, now: Instant, force: bool) -> bool {
        if self.refreshing {
            return false;
        }
        let due = force
            || !self.loaded
            || (self.has_active()
                && self
                    .last_refresh
                    .is_none_or(|last| now.saturating_duration_since(last) >= POLL_INTERVAL));
        if due {
            self.refreshing = true;
            self.last_refresh = Some(now);
        }
        due
    }

    /// 下一次建议的重绘等待（`None` = 不主动重绘）。
    pub fn next_poll(&self) -> Option<Duration> {
        if self.refreshing {
            return Some(POLL_INTERVAL);
        }
        if !self.loaded {
            return Some(Duration::ZERO);
        }
        if self.has_active() {
            return Some(self.last_refresh.map_or(Duration::ZERO, |last| {
                POLL_INTERVAL.saturating_sub(last.elapsed())
            }));
        }
        None
    }

    /// 刷新结果：只替换纯数据，返回是否有变化（驱动重绘）。
    pub fn apply_data(&mut self, data: TaskCenterData) -> bool {
        self.refreshing = false;
        self.loaded = true;
        if self.data == data {
            return false;
        }
        self.data = data;
        true
    }

    /// 读取失败（上游请求失败会弹 toast；这里在抽屉底部一行错误）。
    pub fn apply_error(&mut self, message: impl Into<String>) -> bool {
        self.refreshing = false;
        self.loaded = true;
        let notice = Notice::error(message);
        if self.notice.as_ref() == Some(&notice) {
            return false;
        }
        self.notice = Some(notice);
        true
    }

    /// 用户操作结果：错误进提示（上游文案逐字），成功只应用新数据。
    pub fn apply_op_result(
        &mut self,
        _op: crate::task_center_worker::TaskOp,
        result: Result<(), String>,
        data: Result<TaskCenterData, String>,
    ) -> bool {
        self.refreshing = false;
        let mut changed = false;
        match data {
            Ok(data) => changed |= self.apply_data(data),
            Err(error) => changed |= self.apply_error(error),
        }
        if let Err(error) = result {
            changed |= self.set_notice(Notice::error(error));
        }
        changed
    }

    /// 设置提示；返回是否有变化。
    fn set_notice(&mut self, notice: Notice) -> bool {
        if self.notice.as_ref() == Some(&notice) {
            return false;
        }
        self.notice = Some(notice);
        true
    }

    /// 屏幕坐标 → 动作（`x`/`y` 为 CSS 像素）。未命中返回 `None`。
    pub fn hit_test(&self, x: f32, y: f32) -> Option<TaskAction> {
        let contains =
            |rect: (f32, f32, f32, f32)| x >= rect.0 && x < rect.2 && y >= rect.1 && y < rect.3;
        if contains(CLOSE_HIT) {
            return Some(TaskAction::Close);
        }
        for (index, (bx, bw)) in FILTER_BTNS.iter().enumerate() {
            if contains((*bx, FILTER_BTN_TOP, bx + bw, FILTER_BTN_TOP + FILTER_BTN_H)) {
                return Some(TaskAction::Filter(TaskFilter::ALL[index]));
            }
        }
        let jobs = self.jobs();
        if jobs.is_empty() {
            return contains(EMPTY_BTN).then_some(TaskAction::OpenCanvas);
        }
        for card in layout_cards(&jobs) {
            for button in &card.buttons {
                if button.disabled || !contains(button.rect) {
                    continue;
                }
                return match button.button {
                    CardButton::Cancel => Some(TaskAction::Cancel(card.job_id.clone())),
                    CardButton::Retry => Some(TaskAction::Retry(card.job_id.clone())),
                    CardButton::OpenResult => Some(TaskAction::OpenResult(card.job_id.clone())),
                    CardButton::Canvas => Some(TaskAction::OpenCanvas),
                };
            }
        }
        None
    }
}

/// 本帧全部可点击命中区（关闭 / 筛选 / 空态按钮 / 卡片按钮），顺序即注册顺序。
///
/// 绘制与命中共用同一份几何（[`layout_cards`]），保证「画在哪就点在哪」。
pub fn hit_targets(live: &TaskCenterLive) -> Vec<(TaskAction, (f32, f32, f32, f32))> {
    let mut hits: Vec<(TaskAction, (f32, f32, f32, f32))> = vec![(TaskAction::Close, CLOSE_HIT)];
    for (index, (bx, bw)) in FILTER_BTNS.iter().enumerate() {
        hits.push((
            TaskAction::Filter(TaskFilter::ALL[index]),
            (*bx, FILTER_BTN_TOP, bx + bw, FILTER_BTN_TOP + FILTER_BTN_H),
        ));
    }
    let jobs = live.jobs();
    if jobs.is_empty() {
        hits.push((TaskAction::OpenCanvas, EMPTY_BTN));
        return hits;
    }
    for card in layout_cards(&jobs) {
        for button in &card.buttons {
            if button.disabled {
                continue;
            }
            let action = match button.button {
                CardButton::Cancel => TaskAction::Cancel(card.job_id.clone()),
                CardButton::Retry => TaskAction::Retry(card.job_id.clone()),
                CardButton::OpenResult => TaskAction::OpenResult(card.job_id.clone()),
                CardButton::Canvas => TaskAction::OpenCanvas,
            };
            hits.push((action, button.rect));
        }
    }
    hits
}

/// 注册不可见命中区并返回本帧动作。
///
/// 只在当前屏是 `task-center` 时由主窗口调用；不绘制任何 egui 图形（绘制全部由
/// Skia 完成，空闲态与静态基线逐像素相同）。
pub fn interact(live: &TaskCenterLive, ui: &egui::Ui, screen_id: &str) -> Option<TaskAction> {
    if screen_id != SCREEN_ID {
        return None;
    }
    let origin = ui.ctx().content_rect().min;
    let to_egui = |rect: (f32, f32, f32, f32)| {
        egui::Rect::from_min_max(
            origin + egui::vec2(rect.0, rect.1),
            origin + egui::vec2(rect.2, rect.3),
        )
    };
    for (index, (action, rect)) in hit_targets(live).into_iter().enumerate() {
        let response = ui.interact(
            to_egui(rect),
            ui.scope_id().with(format!("too-task-hit-{index}")),
            egui::Sense::click(),
        );
        if response.clicked() {
            return Some(action);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 卡片排版（绘制与命中同一份几何）
// ---------------------------------------------------------------------------

/// 卡片上的按钮。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardButton {
    /// 取消生成 / 正在取消。
    Cancel,
    /// 重试。
    Retry,
    /// 查看结果。
    OpenResult,
    /// 回到画布。
    Canvas,
}

/// 一个按钮的矩形（CSS；`disabled` 时不接受命中）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ButtonBox {
    /// 按钮种类。
    pub button: CardButton,
    /// border-box（x0,y0,x1,y1）。
    pub rect: (f32, f32, f32, f32),
    /// 禁用（上游 `state === 'cancelling'` 时取消按钮不可点）。
    pub disabled: bool,
}

/// 一张任务卡的排版结果（行盒顶 + 各块位置 + 按钮矩形）。
#[derive(Debug, Clone, PartialEq)]
pub struct CardLayout {
    /// 任务 id。
    pub job_id: String,
    /// 卡片 border-box 顶（border-top 所在行）。
    pub top: f32,
    /// 卡片 border-box 底（下一张卡的顶）。
    pub bottom: f32,
    /// 标题行盒顶。
    pub title_line: f32,
    /// 时间行盒顶（与标题行垂直居中）。
    pub time_line: f32,
    /// 阶段行盒顶。
    pub stage_line: f32,
    /// 输入摘要行盒顶。
    pub input_line: Option<f32>,
    /// 进度条（top/bottom）。
    pub progress: Option<(f32, f32)>,
    /// 百分比行盒顶。
    pub percent_line: Option<f32>,
    /// 错误文案行盒顶。
    pub error_line: Option<f32>,
    /// 「已取消」小字行盒顶。
    pub small_line: Option<f32>,
    /// 按钮。
    pub buttons: Vec<ButtonBox>,
}

/// 11px 中文按钮文案宽度（CJK 前进宽度 = 1em；本屏按钮文案全是中文）。
fn label_width(label: &str) -> f32 {
    label.chars().count() as f32 * BUTTON_FONT
}

/// 按钮 border-box 宽度：`2×边框 + 2×padding + 图标 + gap + 文案`。
fn button_width(padding: f32, icon: f32, label: &str) -> f32 {
    let gap = if icon > 0.0 { BUTTON_GAP } else { 0.0 };
    2.0 * HAIR + 2.0 * padding + icon + gap + label_width(label)
}

/// 取消按钮宽度（文案随状态变成「正在取消」）。
fn cancel_width(state: JobState) -> f32 {
    let label = if state == JobState::Cancelling {
        T_CANCELLING
    } else {
        T_CANCEL
    };
    button_width(TEXT_BUTTON_PAD, ICON_CANCEL, label)
}

/// 按上游 `.studio-job` 的盒模型顺序排出全部卡片（从 [`CARDS_TOP`] 开始，允许超出抽屉底）。
pub fn layout_cards(jobs: &[TaskJob]) -> Vec<CardLayout> {
    let mut cards = Vec::with_capacity(jobs.len());
    let mut cursor = CARDS_TOP;
    for job in jobs {
        let top = cursor;
        let mut y = top + HAIR + CARD_PAD;
        let title_line = y;
        let time_line = y + (TITLE_LINE - META_LINE) / 2.0;
        y += TITLE_LINE;
        let stage_line = y + BLOCK_MARGIN;
        y = stage_line + STAGE_LINE + BLOCK_MARGIN;
        let mut input_line = None;
        if job.input.is_some() {
            input_line = Some(y);
            y += META_LINE;
        }
        let mut progress = None;
        let mut percent_line = None;
        let mut error_line = None;
        let mut small_line = None;
        let mut buttons = Vec::new();
        if !job.state.is_complete() {
            progress = Some((y, y + PROGRESS_H));
            y += PROGRESS_H;
            let row_top = y;
            percent_line = Some(row_top + (BUTTON_H - META_LINE) / 2.0);
            let width = cancel_width(job.state);
            buttons.push(ButtonBox {
                button: CardButton::Cancel,
                rect: (
                    CONTENT_X.1 - width,
                    row_top,
                    CONTENT_X.1,
                    row_top + BUTTON_H,
                ),
                disabled: job.state == JobState::Cancelling,
            });
            y = row_top + BUTTON_H;
        } else if job.state == JobState::Failed {
            error_line = Some(y + BLOCK_MARGIN);
            y = error_line.unwrap_or(y) + STAGE_LINE + BLOCK_MARGIN;
            let row_top = y;
            buttons.push(ButtonBox {
                button: CardButton::Retry,
                rect: (
                    CONTENT_X.0,
                    row_top,
                    CONTENT_X.0 + button_width(TEXT_BUTTON_PAD, ICON_LABEL, T_RETRY),
                    row_top + BUTTON_H,
                ),
                disabled: false,
            });
            let canvas = button_width(BUTTON_PAD, ICON_LABEL, T_CANVAS);
            buttons.push(ButtonBox {
                button: CardButton::Canvas,
                rect: (
                    CONTENT_X.1 - canvas,
                    row_top,
                    CONTENT_X.1,
                    row_top + BUTTON_H,
                ),
                disabled: false,
            });
            y = row_top + BUTTON_H;
        } else if job.state == JobState::Succeeded {
            match &job.result {
                TaskResult::Ready { .. } => {
                    let row_top = y;
                    buttons.push(ButtonBox {
                        button: CardButton::OpenResult,
                        rect: (
                            CONTENT_X.0,
                            row_top,
                            CONTENT_X.0 + button_width(TEXT_BUTTON_PAD, ICON_LABEL, T_OPEN_RESULT),
                            row_top + BUTTON_H,
                        ),
                        disabled: false,
                    });
                    let canvas = button_width(BUTTON_PAD, ICON_LABEL, T_CANVAS);
                    buttons.push(ButtonBox {
                        button: CardButton::Canvas,
                        rect: (
                            CONTENT_X.1 - canvas,
                            row_top,
                            CONTENT_X.1,
                            row_top + BUTTON_H,
                        ),
                        disabled: false,
                    });
                    y = row_top + BUTTON_H;
                }
                TaskResult::Missing { .. } => {
                    // 结果已过期/被清理：与失败卡同一结构，只保留「回到画布」。
                    error_line = Some(y + BLOCK_MARGIN);
                    y = error_line.unwrap_or(y) + STAGE_LINE + BLOCK_MARGIN;
                    let row_top = y;
                    let canvas = button_width(BUTTON_PAD, ICON_LABEL, T_CANVAS);
                    buttons.push(ButtonBox {
                        button: CardButton::Canvas,
                        rect: (
                            CONTENT_X.1 - canvas,
                            row_top,
                            CONTENT_X.1,
                            row_top + BUTTON_H,
                        ),
                        disabled: false,
                    });
                    y = row_top + BUTTON_H;
                }
                TaskResult::None => {
                    small_line = Some(y);
                    y += META_LINE;
                }
            }
        } else {
            small_line = Some(y);
            y += META_LINE;
        }
        cards.push(CardLayout {
            job_id: job.id.clone(),
            top,
            bottom: y + CARD_PAD,
            title_line,
            time_line,
            stage_line,
            input_line,
            progress,
            percent_line,
            error_line,
            small_line,
            buttons,
        });
        cursor = y + CARD_PAD;
    }
    cards
}

// ---------------------------------------------------------------------------
// 绘制助手
// ---------------------------------------------------------------------------

/// 吸附后的逻辑矩形。
fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::from_egui(rect_px(x0, y0, x1, y1))
}

/// 1 物理像素横线。
fn hair_h(p: &mut Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    p.fill_rect(rect(x0, y, x1, y + HAIR), color);
}

/// 行盒顶 → 基线（与静态屏同一 Blink 公式）。
fn txt(
    p: &mut Painter,
    x: f32,
    top: f32,
    line_height: f32,
    text: &str,
    size: f32,
    weight: Weight,
    color: Color32,
) {
    p.text(
        x,
        baseline(top, line_height, size),
        text,
        size,
        weight,
        color,
    );
}

/// 单行截断到 `max_w`（超出加省略号）。
fn fit_text(p: &Painter, text: &str, max_w: f32, size: f32, weight: Weight) -> String {
    if p.measure(text, size, weight) <= max_w {
        return text.to_string();
    }
    let mut out = String::new();
    for ch in text.chars() {
        let mut candidate = out.clone();
        candidate.push(ch);
        candidate.push('…');
        if p.measure(&candidate, size, weight) > max_w {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}

// ---------------------------------------------------------------------------
// 绘制
// ---------------------------------------------------------------------------

/// 把静态任务中心 + 真实任务卡画进整窗（Skia 绝对 CSS 坐标）。
pub fn draw(p: &mut Painter, snapshot: &TaskCenterSnapshot) {
    // 静态基线：与 `--skia-screen task-center` 完全同一份绘制（空闲态到此为止）。
    crate::task_center::draw(p);
    if snapshot.is_idle() {
        return;
    }
    if snapshot.filter != TaskFilter::Recent {
        draw_filters(p, snapshot.filter);
    }
    // 任务区：先覆盖静态空态区（抽屉底色），再画卡片或改字后的空态。
    p.fill_rect(rect(CONTENT_X.0, CARDS_TOP, CONTENT_X.1, PANEL.3), c::PANEL);
    if snapshot.jobs.is_empty() {
        draw_empty(p, snapshot.empty_title());
    } else {
        p.save();
        p.clip_rect(rect(CONTENT_X.0, CARDS_TOP, CONTENT_X.1, PANEL.3));
        draw_cards(p, &snapshot.jobs);
        p.restore();
    }
    if let Some(notice) = &snapshot.notice {
        draw_notice(p, notice);
    }
}

/// 筛选器：选中项跟随状态（与静态屏同一几何，只换选中项）。
fn draw_filters(p: &mut Painter, filter: TaskFilter) {
    let (x0, y0, x1, y1) = FILTERS;
    p.fill_rect(rect(x0, y0, x1, y1), c::FIELD);
    for (index, label) in T_FILTERS.iter().enumerate() {
        let (bx, bw) = FILTER_BTNS[index];
        let by = FILTER_BTN_TOP;
        if index == filter.index() {
            p.border_rrect_over(
                rect(bx, by, bx + bw, by + FILTER_BTN_H),
                Corners::all(8.0),
                HAIR,
                c::LINE_STRONG,
                c::PANEL,
            );
        }
        txt(
            p,
            FILTER_TEXT_X[index],
            FILTER_TEXT_TOP,
            18.0,
            label,
            12.0,
            Weight::Regular,
            c::TEXT,
        );
    }
}

/// 空态（筛选无结果时标题换成「没有这类任务」；其余元素与静态屏逐像素相同）。
fn draw_empty(p: &mut Painter, title: &str) {
    let (ix, iy, size) = EMPTY_ICON;
    p.icon("ListChecks", snap(ix), snap(iy), size, c::TEXT_MUTED);

    let (_, title_top, title_line, title_size) = EMPTY_TITLE;
    let center = (CONTENT_X.0 + CONTENT_X.1) / 2.0;
    let width = p.measure(title, title_size, Weight::Medium);
    txt(
        p,
        center - width / 2.0,
        title_top,
        title_line,
        title,
        title_size,
        Weight::Medium,
        c::TEXT_MUTED,
    );

    let (nx, note_top, note_line, note_size) = EMPTY_NOTE;
    txt(
        p,
        nx,
        note_top,
        note_line,
        T_EMPTY_NOTE,
        note_size,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    let (bx0, by0, bx1, by1) = EMPTY_BTN;
    p.stroke_rrect(
        rect(bx0, by0, bx1, by1),
        Corners::all(8.0),
        HAIR,
        c::LINE_STRONG,
    );
    let (tx, ttop, tline, tsize) = EMPTY_BTN_TEXT;
    txt(
        p,
        tx,
        ttop,
        tline,
        T_EMPTY_ACTION,
        tsize,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    let (ax, ay, asize) = EMPTY_BTN_ICON;
    p.icon("ArrowRight", snap(ax), snap(ay), asize, c::TEXT_MUTED);
}

/// 任务卡列表（已按顺序排好；超出抽屉的内容不画）。
fn draw_cards(p: &mut Painter, jobs: &[TaskJob]) {
    for (card, job) in layout_cards(jobs).iter().zip(jobs.iter()) {
        if card.top >= PANEL.3 {
            break;
        }
        draw_card(p, job, card);
    }
}

/// 单张任务卡。
fn draw_card(p: &mut Painter, job: &TaskJob, card: &CardLayout) {
    // `.studio-job{border-top:1px solid var(--line)}`
    hair_h(p, CONTENT_X.0, CONTENT_X.1, card.top, c::LINE);

    // 标题（h3 13px/500）+ 时间（11px muted，右对齐）。
    let time = format_created_at(&job.created_at);
    let time_w = p.measure(&time, META_SIZE, Weight::Regular);
    let title = fit_text(
        p,
        job.title(),
        (CONTENT_X.1 - CONTENT_X.0) - time_w - 12.0,
        TITLE_SIZE,
        Weight::Medium,
    );
    txt(
        p,
        CONTENT_X.0,
        card.title_line,
        TITLE_LINE,
        &title,
        TITLE_SIZE,
        Weight::Medium,
        c::TEXT,
    );
    p.text_right(
        CONTENT_X.1,
        baseline(card.time_line, META_LINE, META_SIZE),
        &time,
        META_SIZE,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // 阶段（`<p>{job.stage}</p>`，12px textSecondary）。
    let stage = fit_text(
        p,
        &job.stage,
        CONTENT_X.1 - CONTENT_X.0,
        STAGE_SIZE,
        Weight::Regular,
    );
    txt(
        p,
        CONTENT_X.0,
        card.stage_line,
        STAGE_LINE,
        &stage,
        STAGE_SIZE,
        Weight::Regular,
        TEXT_SECONDARY,
    );

    // 输入摘要（`首尾帧 · 6s · 16:9 · 2 个参考`）。
    if let (Some(line), Some(input)) = (card.input_line, job.input.as_ref()) {
        let summary = fit_text(
            p,
            &input.summary(),
            CONTENT_X.1 - CONTENT_X.0,
            META_SIZE,
            Weight::Regular,
        );
        txt(
            p,
            CONTENT_X.0,
            line,
            META_LINE,
            &summary,
            META_SIZE,
            Weight::Regular,
            c::TEXT_MUTED,
        );
    }

    // 进度条（3px；已完成部分 `--pink`，轨道 `--line-strong`）。
    if let Some((top, bottom)) = card.progress {
        let track = rect(CONTENT_X.0, top, CONTENT_X.1, bottom);
        p.fill_rect(track, c::LINE_STRONG);
        let fraction = job.progress.clamp(0.0, 1.0) as f32;
        if fraction > 0.0 {
            p.fill_rect(
                rect(
                    CONTENT_X.0,
                    top,
                    CONTENT_X.0 + (CONTENT_X.1 - CONTENT_X.0) * fraction,
                    bottom,
                ),
                PINK,
            );
        }
    }

    // 百分比（`<span>{Math.round(job.progress * 100)}%</span>`）。
    if let Some(line) = card.percent_line {
        txt(
            p,
            CONTENT_X.0,
            line,
            META_LINE,
            &format!("{}%", job.percent()),
            META_SIZE,
            Weight::Regular,
            c::TEXT_MUTED,
        );
    }

    // 错误文案（失败卡；结果过期也用同一行）。上游 `<p class="error">{job.error}</p>`。
    if let Some(line) = card.error_line {
        let message = match (&job.state, &job.result) {
            (JobState::Succeeded, TaskResult::Missing { message }) => message.clone(),
            _ => job.error.clone().unwrap_or_default(),
        };
        let message = fit_text(
            p,
            &message,
            CONTENT_X.1 - CONTENT_X.0,
            STAGE_SIZE,
            Weight::Regular,
        );
        txt(
            p,
            CONTENT_X.0,
            line,
            STAGE_LINE,
            &message,
            STAGE_SIZE,
            Weight::Regular,
            ERROR_TEXT,
        );
    }

    // 「已取消」小字（已完成但没有结果：上游 `<small>已取消</small>`）。
    if let Some(line) = card.small_line {
        txt(
            p,
            CONTENT_X.0,
            line,
            META_LINE,
            T_CANCELLED,
            META_SIZE,
            Weight::Regular,
            c::TEXT_MUTED,
        );
    }

    for button in &card.buttons {
        draw_button(p, job.state, button);
    }
}

/// 卡片按钮（`.text-button` 无边框；普通按钮 1px `--line-strong` + 8px 圆角）。
fn draw_button(p: &mut Painter, state: JobState, button: &ButtonBox) {
    let (x0, y0, x1, y1) = button.rect;
    let (label, icon) = match button.button {
        CardButton::Cancel => (
            if state == JobState::Cancelling {
                T_CANCELLING
            } else {
                T_CANCEL
            },
            Some(("X", ICON_CANCEL)),
        ),
        CardButton::Retry => (T_RETRY, Some(("RotateCcw", ICON_LABEL))),
        CardButton::OpenResult => (T_OPEN_RESULT, Some(("Eye", ICON_LABEL))),
        CardButton::Canvas => (T_CANVAS, Some(("ArrowRight", ICON_LABEL))),
    };
    let bordered = button.button == CardButton::Canvas;
    let padding = if bordered {
        BUTTON_PAD
    } else {
        TEXT_BUTTON_PAD
    };
    let text_color = if bordered { c::TEXT } else { TEXT_SECONDARY };
    let ink = if button.disabled {
        // 上游 `button:disabled{opacity:.38}`：按 38% 与面板底混合。
        blend(text_color, c::PANEL, 0.38)
    } else {
        text_color
    };
    if bordered {
        p.border_rrect_over(
            rect(x0, y0, x1, y1),
            Corners::all(BUTTON_RADIUS),
            HAIR,
            c::LINE_STRONG,
            c::PANEL,
        );
    }
    let mut x = x0 + HAIR + padding;
    let center_y = (y0 + y1) / 2.0;
    if let Some((name, size)) = icon {
        let icon_top = center_y - size / 2.0;
        let icon_color = if button.disabled { ink } else { c::TEXT_MUTED };
        p.icon(name, snap(x), snap(icon_top), size, icon_color);
        x += size + BUTTON_GAP;
    }
    let line_top = y0 + (BUTTON_H - BUTTON_FONT * 1.5) / 2.0;
    txt(
        p,
        x,
        line_top,
        BUTTON_FONT * 1.5,
        label,
        BUTTON_FONT,
        Weight::Regular,
        ink,
    );
}

/// 屏上提示：抽屉底部一行（上游是窗口级 toast；这里放抽屉内，避免遮挡任务卡）。
fn draw_notice(p: &mut Painter, notice: &Notice) {
    let top = PANEL.3 - 24.0 - 18.0;
    let color = if notice.error {
        ERROR_TEXT
    } else {
        c::TEXT_MUTED
    };
    let text = fit_text(
        p,
        &notice.text,
        CONTENT_X.1 - CONTENT_X.0,
        STAGE_SIZE,
        Weight::Regular,
    );
    txt(
        p,
        CONTENT_X.0,
        top,
        STAGE_LINE,
        &text,
        STAGE_SIZE,
        Weight::Regular,
        color,
    );
}

/// 两色按 `alpha` 混合（禁用态仿真 `opacity`）。
fn blend(foreground: Color32, background: Color32, alpha: f32) -> Color32 {
    let mix = |a: u8, b: u8| -> u8 {
        (a as f32 * alpha + b as f32 * (1.0 - alpha))
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(
        mix(foreground.r(), background.r()),
        mix(foreground.g(), background.g()),
        mix(foreground.b(), background.b()),
    )
}

// ---------------------------------------------------------------------------
// 测试（默认不 spawn；注入假生成数据，像素对比用 CPU 光栅）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task_center::{EMPTY_BTN, EMPTY_TITLE, T_FILTERS};
    use crate::task_center_worker::{TaskInput, TaskOp};

    // -- 夹具 ------------------------------------------------------------

    fn input() -> TaskInput {
        TaskInput {
            variant: "首尾帧".into(),
            duration_seconds: 6,
            aspect_ratio: "16:9".into(),
            references: 2,
        }
    }

    fn job(id: &str, state: JobState, created: &str) -> TaskJob {
        TaskJob {
            id: id.to_string(),
            project_name: Some("猫咪短片".into()),
            created_at: created.to_string(),
            stage: "引擎正在生成".into(),
            state,
            progress: 0.5,
            error: None,
            input: Some(input()),
            result: TaskResult::None,
        }
    }

    fn ready_job(id: &str, created: &str) -> TaskJob {
        let mut job = job(id, JobState::Succeeded, created);
        job.progress = 1.0;
        job.stage = "已加入素材库".into();
        job.result = TaskResult::Ready {
            name: "out.mp4".into(),
        };
        job
    }

    fn failed_job(id: &str, created: &str) -> TaskJob {
        let mut job = job(id, JobState::Failed, created);
        job.stage = "引擎正在生成 · 失败".into();
        job.error = Some("生成引擎返回 HTTP 500：boom".into());
        job
    }

    fn data(jobs: Vec<TaskJob>) -> TaskCenterData {
        TaskCenterData { jobs }
    }

    fn loaded(jobs: Vec<TaskJob>) -> TaskCenterLive {
        let mut live = TaskCenterLive::new();
        live.apply_data(data(jobs));
        live
    }

    /// CPU 光栅整屏（2000×1250，125% DPI），返回 RGBA。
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

    // -- 令牌 / 文案 / 状态机 ---------------------------------------------

    #[test]
    fn palette_tokens_match_theme_json() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/theme.json");
        let raw = std::fs::read_to_string(path).expect("读取 docs/theme.json");
        let value: serde_json::Value = serde_json::from_str(&raw).expect("theme.json 可解析");
        let dark = &value["colors"]["dark"];
        let expect = |key: &str| -> Color32 {
            crate::theme::parse_hex_color(dark[key].as_str().unwrap_or(""))
                .unwrap_or_default()
                .to_egui()
        };
        for (key, got) in [
            ("textSecondary", TEXT_SECONDARY),
            ("errorText", ERROR_TEXT),
            ("pink", PINK),
        ] {
            assert_eq!(got, expect(key), "令牌 {key} 与 docs/theme.json 不一致");
        }
    }

    #[test]
    fn text_is_verbatim_from_upstream() {
        assert_eq!(T_EMPTY_TITLE_FILTERED, "没有这类任务");
        assert_eq!(T_CANCELLED, "已取消");
        assert_eq!(T_CANCEL, "取消生成");
        assert_eq!(T_CANCELLING, "正在取消");
        assert_eq!(T_OPEN_RESULT, "查看结果");
        assert_eq!(T_CANVAS, "回到画布");
        assert_eq!(TaskFilter::ALL[0].label(), "最近");
        assert_eq!(TaskFilter::ALL[4].label(), "已取消");
        // 筛选器文案与静态屏逐字常量同源。
        for (index, filter) in TaskFilter::ALL.iter().enumerate() {
            assert_eq!(filter.index(), index);
            assert_eq!(filter.label(), T_FILTERS[index]);
        }
    }

    #[test]
    fn filter_semantics_match_upstream() {
        let all = [
            JobState::Queued,
            JobState::Preparing,
            JobState::Running,
            JobState::Cancelling,
            JobState::Succeeded,
            JobState::Cancelled,
            JobState::Failed,
        ];
        for state in all {
            // 上游 `recent`：`state !== 'cancelled'`。
            assert_eq!(
                TaskFilter::Recent.matches(state),
                state != JobState::Cancelled,
                "recent / {state:?}"
            );
            // 上游 `active`：`!complete.has(state)`。
            assert_eq!(
                TaskFilter::Active.matches(state),
                !state.is_complete(),
                "active / {state:?}"
            );
            assert_eq!(
                TaskFilter::Succeeded.matches(state),
                state == JobState::Succeeded
            );
            assert_eq!(TaskFilter::Failed.matches(state), state == JobState::Failed);
            assert_eq!(
                TaskFilter::Cancelled.matches(state),
                state == JobState::Cancelled
            );
        }
    }

    #[test]
    fn sort_puts_active_first_then_created_at_desc() {
        let live = loaded(vec![
            ready_job("succeeded-old", "2026-11-28T10:00:00.000Z"),
            job("running", JobState::Running, "2026-11-27T10:00:00.000Z"),
            failed_job("failed-new", "2026-11-30T10:00:00.000Z"),
            job("cancelled", JobState::Cancelled, "2026-11-26T10:00:00.000Z"),
        ]);
        let sorted = live.jobs();
        let ids: Vec<&str> = sorted.iter().map(|job| job.id.as_str()).collect();
        // 进行中在前；其余按 createdAt 倒序；「已取消」不在「最近」里。
        assert_eq!(ids, vec!["running", "failed-new", "succeeded-old"]);
        // 切到「已取消」只剩取消任务。
        let mut live = live;
        assert!(live.set_filter(TaskFilter::Cancelled));
        let sorted = live.jobs();
        let ids: Vec<&str> = sorted.iter().map(|job| job.id.as_str()).collect();
        assert_eq!(ids, vec!["cancelled"]);
    }

    #[test]
    fn empty_title_matches_upstream_per_filter() {
        let mut live = TaskCenterLive::new();
        live.apply_data(TaskCenterData::default());
        assert_eq!(live.snapshot().empty_title(), "还没有生成任务");
        for filter in TaskFilter::ALL {
            live.set_filter(filter);
            let expect = if filter == TaskFilter::Recent {
                "还没有生成任务"
            } else {
                "没有这类任务"
            };
            assert_eq!(live.snapshot().empty_title(), expect, "{filter:?}");
        }
    }

    // -- 轮询 / 数据变化 --------------------------------------------------

    #[test]
    fn refresh_due_gates_by_interval_and_active_jobs() {
        let start = Instant::now();
        let mut live = TaskCenterLive::new();
        // 未读过数据 → 立即刷新；一次只允许一条在途。
        assert!(live.refresh_due(start, false));
        assert!(!live.refresh_due(start, false));
        assert_eq!(live.next_poll(), Some(POLL_INTERVAL));
        // 读到没有进行中任务的数据 → 不再轮询。
        assert!(live.apply_data(data(vec![ready_job("done", "2026-11-29T10:00:00.000Z")])));
        assert!(!live.refresh_due(start, false));
        assert_eq!(live.next_poll(), None);
        // 出现进行中任务 → 按 POLL_INTERVAL 轮询。
        assert!(live.apply_data(data(vec![job(
            "running",
            JobState::Running,
            "2026-11-29T10:00:00.000Z"
        )])));
        assert!(live.has_active());
        assert!(!live.refresh_due(start + Duration::from_millis(200), false));
        assert!(live.refresh_due(start + POLL_INTERVAL, false));
        assert_eq!(live.next_poll(), Some(POLL_INTERVAL));
        // 进入屏幕/操作返回的强制刷新（在途时会被忽略，避免堆积）。
        live.apply_data(TaskCenterData::default());
        assert!(live.refresh_due(start, true));
    }

    #[test]
    fn apply_data_reports_change_only_when_tasks_differ() {
        let mut live = loaded(vec![job(
            "a",
            JobState::Running,
            "2026-11-29T10:00:00.000Z",
        )]);
        // 同样的数据（同一批任务）不应触发重绘。
        assert!(
            !live.apply_data(data(live.data().jobs.clone())),
            "同样数据不应重绘"
        );
        // 任务列表不同 → 必须重绘。
        assert!(
            live.apply_data(data(vec![ready_job("b", "2026-11-29T10:00:00.000Z")])),
            "不同任务必须重绘"
        );
        // 空列表 → 空列表（无变化）。
        let mut live = loaded(Vec::new());
        assert!(!live.apply_data(TaskCenterData::default()));
        assert!(live.apply_data(data(vec![job(
            "a",
            JobState::Running,
            "2026-11-29T10:00:00.000Z"
        )])));
        // 进度变化（其它字段相同）也算变化。
        let mut progressed = live.data().jobs.clone();
        progressed[0].progress = 0.75;
        assert!(live.apply_data(data(progressed)));
    }

    #[test]
    fn apply_op_result_surfaces_upstream_error_text() {
        let mut live = loaded(vec![job(
            "job-a",
            JobState::Running,
            "2026-11-29T10:00:00.000Z",
        )]);
        assert!(live.apply_op_result(
            TaskOp::Cancel,
            Err("生成任务不存在".into()),
            Ok(live.data().clone())
        ));
        assert_eq!(
            live.notice().map(|notice| notice.text.as_str()),
            Some("生成任务不存在")
        );
        assert!(live.notice().is_some_and(|notice| notice.error));
        // 同样的错误不重复重绘。
        assert!(!live.apply_op_result(
            TaskOp::Cancel,
            Err("生成任务不存在".into()),
            Ok(live.data().clone())
        ));
        // 成功的「查看结果」不新增提示（外部程序本身就是反馈）。
        let mut live = loaded(vec![ready_job("job-b", "2026-11-29T10:00:00.000Z")]);
        assert!(!live.apply_op_result(TaskOp::OpenResult, Ok(()), Ok(live.data().clone())));
        assert!(live.notice().is_none());
    }

    // -- 排版 -------------------------------------------------------------

    #[test]
    fn layout_cards_follows_studio_job_box_model() {
        let jobs = vec![
            job("running", JobState::Running, "2026-11-29T10:00:00.000Z"),
            job(
                "cancelling",
                JobState::Cancelling,
                "2026-11-29T09:00:00.000Z",
            ),
            failed_job("failed", "2026-11-29T08:00:00.000Z"),
            ready_job("succeeded", "2026-11-29T07:00:00.000Z"),
            job("cancelled", JobState::Cancelled, "2026-11-29T06:00:00.000Z"),
        ];
        let cards = layout_cards(&jobs);
        assert_eq!(cards.len(), 5);
        // 卡片连续排布，第一张顶 = 静态空态区顶。
        assert!((cards[0].top - CARDS_TOP).abs() < 1e-3);
        for pair in cards.windows(2) {
            assert!((pair[0].bottom - pair[1].top).abs() < 1e-3, "卡片必须连续");
        }
        // 进行中：进度条 + 百分比 + 取消按钮（右对齐）。
        let running = &cards[0];
        let progress = running.progress.expect("进度条");
        assert!((progress.1 - progress.0 - PROGRESS_H).abs() < 1e-3);
        assert!(running.percent_line.is_some());
        assert_eq!(running.buttons.len(), 1);
        assert_eq!(running.buttons[0].button, CardButton::Cancel);
        assert!(!running.buttons[0].disabled);
        assert!((running.buttons[0].rect.2 - CONTENT_X.1).abs() < 1e-3);
        // 取消中：同名按钮禁用，文案换成「正在取消」（与「取消生成」同为 4 个 CJK 字，
        // 因此 border-box 宽度相同，只有文案/禁用态变化）。
        let cancelling = &cards[1];
        assert!(cancelling.buttons[0].disabled);
        assert_eq!(
            cancelling.buttons[0].rect.2 - cancelling.buttons[0].rect.0,
            running.buttons[0].rect.2 - running.buttons[0].rect.0
        );
        assert_eq!(T_CANCELLING.chars().count(), T_CANCEL.chars().count());
        // 失败：错误行 + 重试（左）+ 回到画布（右）。
        let failed = &cards[2];
        assert!(failed.error_line.is_some());
        assert_eq!(failed.percent_line, None);
        let kinds: Vec<CardButton> = failed.buttons.iter().map(|button| button.button).collect();
        assert_eq!(kinds, vec![CardButton::Retry, CardButton::Canvas]);
        assert!((failed.buttons[0].rect.0 - CONTENT_X.0).abs() < 1e-3);
        assert!((failed.buttons[1].rect.2 - CONTENT_X.1).abs() < 1e-3);
        // 成功 + 结果可用：查看结果（左）+ 回到画布（右）。
        let succeeded = &cards[3];
        let kinds: Vec<CardButton> = succeeded
            .buttons
            .iter()
            .map(|button| button.button)
            .collect();
        assert_eq!(kinds, vec![CardButton::OpenResult, CardButton::Canvas]);
        // 已取消：「已取消」小字，没有按钮。
        let cancelled = &cards[4];
        assert!(cancelled.small_line.is_some());
        assert!(cancelled.buttons.is_empty());
        // 所有按钮都在内容盒内、互不重叠。
        for card in &cards {
            for button in &card.buttons {
                assert!(button.rect.0 >= CONTENT_X.0 - 1e-3);
                assert!(button.rect.2 <= CONTENT_X.1 + 1e-3);
                assert!(button.rect.1 >= card.top);
                assert!(button.rect.3 <= card.bottom + 1e-3);
                assert!((button.rect.3 - button.rect.1 - BUTTON_H).abs() < 1e-3);
            }
            for (left, right) in card.buttons.iter().zip(card.buttons.iter().skip(1)) {
                assert!(
                    left.rect.2 <= right.rect.0 + 1e-3,
                    "按钮重叠 {left:?} {right:?}"
                );
            }
        }
    }

    #[test]
    fn missing_result_card_shows_upstream_text_without_open_button() {
        let mut job = ready_job("expired", "2026-11-29T10:00:00.000Z");
        job.result = TaskResult::Missing {
            message: "素材文件不存在，请重新导入".into(),
        };
        let cards = layout_cards(std::slice::from_ref(&job));
        assert!(cards[0].error_line.is_some());
        let kinds: Vec<CardButton> = cards[0]
            .buttons
            .iter()
            .map(|button| button.button)
            .collect();
        assert_eq!(kinds, vec![CardButton::Canvas], "过期结果不提供查看入口");
    }

    // -- 命中区 -----------------------------------------------------------

    #[test]
    fn hit_test_matches_every_drawn_button() {
        let jobs = vec![
            job("running", JobState::Running, "2026-11-29T10:00:00.000Z"),
            job(
                "cancelling",
                JobState::Cancelling,
                "2026-11-29T09:00:00.000Z",
            ),
            failed_job("failed", "2026-11-29T08:00:00.000Z"),
            ready_job("succeeded", "2026-11-29T07:00:00.000Z"),
        ];
        let live = loaded(jobs.clone());
        let cards = layout_cards(&live.jobs());
        let mut seen = 0;
        for card in &cards {
            for button in &card.buttons {
                let cx = (button.rect.0 + button.rect.2) / 2.0;
                let cy = (button.rect.1 + button.rect.3) / 2.0;
                let got = live.hit_test(cx, cy);
                let expect = match button.button {
                    CardButton::Cancel => TaskAction::Cancel(card.job_id.clone()),
                    CardButton::Retry => TaskAction::Retry(card.job_id.clone()),
                    CardButton::OpenResult => TaskAction::OpenResult(card.job_id.clone()),
                    CardButton::Canvas => TaskAction::OpenCanvas,
                };
                if button.disabled {
                    assert_eq!(got, None, "禁用按钮不应接受命中：{button:?}");
                } else {
                    assert_eq!(got, Some(expect), "按钮中心必须命中：{button:?}");
                    seen += 1;
                }
            }
        }
        assert_eq!(seen, 5, "四个任务的 6 个按钮里 1 个禁用");
        // 命中表与绘制共用几何。
        let targets = hit_targets(&live);
        assert_eq!(targets.len(), 1 + 5 + 5);
    }

    #[test]
    fn hit_test_filters_close_and_empty_action() {
        let live = TaskCenterLive::new();
        for (index, (bx, bw)) in FILTER_BTNS.iter().enumerate() {
            let cx = bx + bw / 2.0;
            let cy = FILTER_BTN_TOP + FILTER_BTN_H / 2.0;
            assert_eq!(
                live.hit_test(cx, cy),
                Some(TaskAction::Filter(TaskFilter::ALL[index]))
            );
        }
        assert_eq!(
            live.hit_test(
                (CLOSE_HIT.0 + CLOSE_HIT.2) / 2.0,
                (CLOSE_HIT.1 + CLOSE_HIT.3) / 2.0
            ),
            Some(TaskAction::Close)
        );
        // 没有任务时点空态按钮 = 打开创作画布。
        assert_eq!(
            live.hit_test(
                (EMPTY_BTN.0 + EMPTY_BTN.2) / 2.0,
                (EMPTY_BTN.1 + EMPTY_BTN.3) / 2.0
            ),
            Some(TaskAction::OpenCanvas)
        );
        // 抽屉外的空白区域不命中。
        assert_eq!(live.hit_test(700.0, 600.0), None);
        // 有任务时空态按钮不存在（同一坐标不再返回 OpenCanvas）。
        let live = loaded(vec![job(
            "a",
            JobState::Running,
            "2026-11-29T10:00:00.000Z",
        )]);
        assert_ne!(
            live.hit_test(
                (EMPTY_BTN.0 + EMPTY_BTN.2) / 2.0,
                (EMPTY_BTN.1 + EMPTY_BTN.3) / 2.0
            ),
            Some(TaskAction::OpenCanvas)
        );
    }

    // -- 像素 -------------------------------------------------------------

    #[test]
    fn idle_snapshot_draws_exactly_the_static_screen() {
        let static_rgba = raster(|p| crate::task_center::draw(p));
        let idle = TaskCenterLive::new().snapshot();
        assert!(idle.is_idle());
        let live_rgba = raster(|p| draw(p, &idle));
        assert_eq!(live_rgba, static_rgba, "空闲态必须零新像素");
        // 读到「只有已取消任务」的数据 + 默认「最近」筛选 → 仍是静态空态。
        let live = loaded(vec![job(
            "cancelled",
            JobState::Cancelled,
            "2026-11-29T10:00:00.000Z",
        )]);
        let snapshot = live.snapshot();
        assert!(snapshot.is_idle(), "最近筛选下已取消任务不显示");
        assert_eq!(raster(|p| draw(p, &snapshot)), static_rgba);
    }

    #[test]
    fn filter_without_tasks_changes_only_the_filter_and_empty_title() {
        let base = raster(|p| crate::task_center::draw(p));
        let mut live = loaded(Vec::new());
        live.set_filter(TaskFilter::Failed);
        let snapshot = live.snapshot();
        assert!(!snapshot.is_idle());
        let changed = raster(|p| draw(p, &snapshot));
        let count = diff_pixels(&base, &changed);
        let bbox = diff_bbox(&base, &changed).expect("筛选选中态与标题必须变化");
        eprintln!("[pixel] task-center 空态筛选（没有这类任务）：{count} px，包围盒 {bbox:?}");
        assert!(count > 0);
        // 差异只有两块：筛选器选中态（设备行 228..272）与空态标题文字。
        assert!(bbox.1 >= 180.0 && bbox.3 <= 350.0, "包围盒 {bbox:?}");
        assert!(bbox.0 >= FILTER_BTNS[0].0 - 1.0, "包围盒 {bbox:?}");
        assert!(bbox.2 <= CONTENT_X.1 + 1.0, "包围盒 {bbox:?}");
        // 空态图标 / 说明 / 按钮逐像素不变（红线下：这些区域必须 0 差异）。
        assert_eq!(
            region_diff(&base, &changed, 1540, 350, 1970, 400),
            0,
            "空态图标区不应变化"
        );
        assert_eq!(
            region_diff(&base, &changed, 1540, 445, 1970, 540),
            0,
            "空态说明与按钮不应变化"
        );
    }

    #[test]
    fn cards_draw_new_pixels_deterministically() {
        let jobs = vec![
            job("running", JobState::Running, "2026-11-29T10:00:00.000Z"),
            failed_job("failed", "2026-11-29T09:00:00.000Z"),
            ready_job("succeeded", "2026-11-29T08:00:00.000Z"),
        ];
        let live = loaded(jobs);
        let snapshot = live.snapshot();
        assert!(!snapshot.is_idle());
        let base = raster(|p| crate::task_center::draw(p));
        let cards = raster(|p| draw(p, &snapshot));
        let again = raster(|p| draw(p, &snapshot));
        let repeat = diff_pixels(&cards, &again);
        assert_eq!(
            repeat,
            0,
            "同一快照必须确定性绘制：{repeat} px 不同，包围盒 {:?}",
            diff_bbox(&cards, &again)
        );
        let count = diff_pixels(&base, &cards);
        let bbox = diff_bbox(&base, &cards).expect("任务卡必须改变像素");
        eprintln!("[pixel] task-center 3 张任务卡：{count} px，包围盒 {bbox:?}");
        assert!(count > 500, "任务卡应有可观像素，实测 {count}");
        // 只在抽屉内容盒内（空态被覆盖、不越界）。
        assert!(bbox.0 >= CONTENT_X.0 - 1.0, "包围盒 {bbox:?}");
        assert!(bbox.2 <= CONTENT_X.1 + 1.0, "包围盒 {bbox:?}");
        assert!(bbox.1 >= CARDS_TOP - 1.0, "包围盒 {bbox:?}");
        assert!(bbox.3 <= PANEL.3, "包围盒 {bbox:?}");
        // 抽屉左侧（聊天底图 + 遮罩）零差异。
        assert_eq!(
            region_diff(&base, &cards, 0, 0, 1500, 1249),
            0,
            "抽屉外不应变化"
        );
    }

    #[test]
    fn notice_draws_at_drawer_bottom_only() {
        let base = raster(|p| crate::task_center::draw(p));
        let mut live = loaded(Vec::new());
        live.apply_op_result(
            TaskOp::Cancel,
            Err("生成任务不存在".into()),
            Ok(data(Vec::new())),
        );
        let snapshot = live.snapshot();
        let changed = raster(|p| draw(p, &snapshot));
        let bbox = diff_bbox(&base, &changed).expect("提示必须改变像素");
        eprintln!("[pixel] task-center 错误提示：包围盒 {bbox:?}");
        assert!(bbox.1 >= PANEL.3 - 60.0, "提示应在抽屉底部 {bbox:?}");
        assert!(bbox.0 >= CONTENT_X.0 - 1.0 && bbox.2 <= CONTENT_X.1 + 1.0);
        // 空态区（标题/说明/按钮）保持 0 差异。
        assert_eq!(
            region_diff(&base, &changed, 1240, 250, 1570, 560),
            0,
            "提示不能动空态"
        );
    }

    /// 空态标题居中公式与参考图几何一致（EMP_TITLE 是居中文字的行盒矩形）。
    #[test]
    fn empty_title_centering_matches_reference_geometry() {
        let mut surface = skia_safe::surfaces::raster_n32_premul((2000, 1250)).expect("CPU 画布");
        let canvas = surface.canvas();
        let p = Painter::new(canvas, 1.25);
        let center = (CONTENT_X.0 + CONTENT_X.1) / 2.0;
        let width = p.measure(crate::task_center::T_EMPTY_TITLE, 15.0, Weight::Medium);
        assert!(
            (center - width / 2.0 - EMPTY_TITLE.0).abs() < 0.6,
            "标题左缘 {} != 参考 {}",
            center - width / 2.0,
            EMPTY_TITLE.0
        );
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

    // -- 证据 PNG（默认不跑：`cargo test --lib task_center_live -- --ignored --nocapture`）--

    /// 把三种动态态落盘成 PNG（报告 §像素 证据）：任务卡 / 筛选空态 / 错误提示。
    ///
    /// 用 CPU 光栅（与单测同一路径）；GPU 通道的 AA 差见 `docs/pixel-baseline.md`。
    #[test]
    #[ignore = "写 out/*.png 证据文件，默认测试不落盘"]
    fn write_task_center_dynamic_evidence_png() {
        let out_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("out");
        std::fs::create_dir_all(&out_dir).expect("out 目录");
        let base = raster(|p| crate::task_center::draw(p));
        let write = |name: &str, snapshot: &TaskCenterSnapshot| {
            let pixels = raster(|p| draw(p, snapshot));
            let count = diff_pixels(&base, &pixels);
            let bbox = diff_bbox(&base, &pixels);
            image::RgbaImage::from_raw(2000, 1250, pixels)
                .expect("RGBA 画布")
                .save(out_dir.join(name))
                .expect("写 PNG");
            eprintln!("[evidence] {name}: 相对静态屏 {count} px，包围盒 {bbox:?}");
        };

        // 1) 真实任务卡：进行中 / 失败 / 完成（「最近」筛选，已取消默认不显示）。
        let mut cards = loaded(vec![
            job("running", JobState::Running, "2026-11-29T10:00:00.000Z"),
            failed_job("failed", "2026-11-29T09:00:00.000Z"),
            ready_job("succeeded", "2026-11-29T08:00:00.000Z"),
            job("cancelled", JobState::Cancelled, "2026-11-29T07:00:00.000Z"),
        ]);
        let snapshot = cards.snapshot();
        assert_eq!(snapshot.jobs.len(), 3, "「最近」不显示已取消任务");
        write("task-center-tasks-cpu.png", &snapshot);

        // 2) 「已取消」筛选：取消任务卡（「已取消」小字、无按钮）。
        cards.set_filter(TaskFilter::Cancelled);
        write("task-center-cancelled-cpu.png", &cards.snapshot());

        // 3) 筛选无结果的空态：没有这类任务 + 选中「失败」。
        let mut empty = loaded(Vec::new());
        empty.set_filter(TaskFilter::Failed);
        write("task-center-filter-empty-cpu.png", &empty.snapshot());

        // 4) 操作失败的提示行（上游错误文案逐字）。
        let mut notice = loaded(Vec::new());
        notice.apply_op_result(
            TaskOp::Cancel,
            Err("生成任务不存在".into()),
            Ok(data(Vec::new())),
        );
        write("task-center-notice-cpu.png", &notice.snapshot());
    }
}
