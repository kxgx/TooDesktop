//! 「衣橱 / 角色主页」交互层：装扮选择、设为桌面、添加视频、本套内容面板。
//!
//! 静态底图仍是 [`crate::wardrobe::draw`]（12 屏像素基线的 wardrobe，逐像素复刻）。
//! 本模块只在**有真实交互状态**时用 Skia 画笔在底图之上补画：
//!
//! - 选中的装扮（舞台标题、装扮格底部粉条与名称色）；
//! - 应用 dock 的真实按钮态（`设为桌面` / `正在设为桌面…` / `已设为桌面`）与说明；
//! - 「本套内容」面板（日常列表 + 「添加视频」入口）；
//! - 成功/错误提示。
//!
//! 约束与 `chat_live` 相同：**空闲态零新像素**——`WardrobeLive::engaged()` 为 false 时
//! 主窗口仍走 `screens::render_screen` 的静态屏，不挂
//! [`crate::skia_painter::live::SkiaHost::paint_with`] 回调；单测
//! `idle_snapshot_draws_exactly_the_static_screen` 用 CPU 光栅逐字节守住这一点。
//!
//! # 上游语义
//!
//! - 「设为桌面」= `desktop.outfit.apply`：把本套装扮的日常（`outfitAssignments`）按
//!   资产顺序替换图零零播放列表，`timing=duration`、`autoPlay=true`，第一条立即播放；
//! - 日常为空 → `empty_outfit`「这套装扮暂无日常壁纸，当前播放列表已保留」，按钮禁用；
//! - 「添加视频」= 选文件 → `assets.import` → `desktop.outfit.assign` 绑定当前装扮 →
//!   重新解析日常列表；成功提示「已加入当前装扮（{name}）」。

use crate::logic::assets::{MediaItem, MediaKind};
use crate::logic::store::MSG_EMPTY_OUTFIT;
use crate::pixels::{rect_px, HAIR};
use crate::skia_painter::fonts::Weight;
use crate::skia_painter::painter::{Corners, Painter, RectF};
use crate::wardrobe as screen;

/// 装扮格可见页对应的内置装扮 id（顺序与 `wardrobe::TILE_NAMES` 一一对应）。
///
/// 参考帧 9 格：默认皮肤 / 衬衣 / 晴日学园 / 森野漫游 / 旧街来信 / 初雪来访 /
/// 灯下新岁 / 晨露精灵 / 轻羽时刻。测试保证它们都出现在
/// [`BUILTIN_OUTFIT_IDS`]（`character-catalog.ts:70` 的可见内置装扮）里。
pub const TILE_IDS: [&str; 9] = [
    "original-4k-v1",
    "shirt-v1",
    "academy-v1",
    "forest-v1",
    "retro-v1",
    "winter-v1",
    "festival-v1",
    "fairy-v1",
    "badminton-v1",
];

/// 默认选中格（衬衣，参考帧状态）。
pub const DEFAULT_SELECTED: usize = 1;

/// 选中了非视频文件时的提示（rfd 已按视频过滤；这是防御分支）。
pub const MSG_VIDEO_ONLY: &str = "请选择视频文件（MP4、WebM、MOV）";

/// 卡片/dock 操作（主窗口执行）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WardrobeAction {
    /// 选中第 `index` 套装扮（只改浏览选择）。
    Select(usize),
    /// 把当前装扮的日常设为桌面。
    Apply,
    /// 打开文件选择器给当前装扮添加视频。
    AddVideo,
    /// 打开「本套内容」面板。
    OpenContent,
    /// 回到「衣橱」面板。
    CloseContent,
}

/// 一条成功/错误提示。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// 屏上文案。
    pub text: String,
    /// 是否为错误（红色）。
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

/// 当前装扮的日常/应用状态（由 Store 解析，见 `desktop_media`）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OutfitStatus {
    /// 本套装扮的日常素材（按素材表顺序；上游 `desktop-playback.ts:115`）。
    pub dailies: Vec<MediaItem>,
    /// 当前图零零桌面是否正在播放这套日常。
    pub applied: bool,
    /// 当前桌面内容归属的装扮 id（没有桌面内容时为 `None`）。
    pub active_outfit: Option<String>,
}

/// 衣橱交互所需的后端端口（生产实现见 [`crate::desktop_media`]；测试注入假实现）。
pub trait WardrobePort {
    /// 读取持久化的浏览选中装扮（`desktop.outfit.select` 的结果）。
    fn selected_outfit(&mut self) -> Result<Option<String>, String>;
    /// 当前装扮的日常 + 应用状态。
    fn status(&mut self, outfit_id: &str) -> Result<OutfitStatus, String>;
    /// 切换浏览选中装扮。
    fn select_outfit(&mut self, outfit_id: &str) -> Result<(), String>;
    /// `desktop.outfit.apply`：替换图零零日常列表并交给播放宿主。
    fn apply_outfit(&mut self, outfit_id: &str) -> Result<(), String>;
    /// 导入视频并绑定到装扮（`assets.import` + `desktop.outfit.assign`）。
    fn import_and_bind(
        &mut self,
        outfit_id: &str,
        paths: &[String],
    ) -> Result<Vec<MediaItem>, String>;
}

/// 每帧传给 Skia 回调的快照（`Send + Sync`）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WardrobeSnapshot {
    /// 选中格下标（0–8）。
    pub selected: usize,
    /// 本套装扮日常。
    pub dailies: Vec<MediaItem>,
    /// 是否正在播放本套日常。
    pub applied: bool,
    /// 提示。
    pub notice: Option<Notice>,
    /// 「本套内容」面板是否打开。
    pub content_open: bool,
    /// 正在应用/导入。
    pub busy: bool,
}

impl WardrobeSnapshot {
    /// 是否与静态基线完全相同（不画任何覆盖层）。
    pub fn is_idle(&self) -> bool {
        self.selected == DEFAULT_SELECTED
            && self.dailies.is_empty()
            && !self.applied
            && self.notice.is_none()
            && !self.content_open
            && !self.busy
    }
}

/// 衣橱交互状态机。
#[derive(Debug, Clone)]
pub struct WardrobeLive {
    selected: usize,
    dailies: Vec<MediaItem>,
    applied: bool,
    notice: Option<Notice>,
    content_open: bool,
    busy: bool,
}

impl Default for WardrobeLive {
    fn default() -> Self {
        Self::new()
    }
}

impl WardrobeLive {
    /// 新建（空闲态 = 参考帧的「衬衣、无日常、未应用」）。
    pub fn new() -> Self {
        Self {
            selected: DEFAULT_SELECTED,
            dailies: Vec::new(),
            applied: false,
            notice: None,
            content_open: false,
            busy: false,
        }
    }

    /// 从后端刷新（进入屏幕/动作完成后调用）。
    pub fn sync(&mut self, port: &mut dyn WardrobePort) {
        if let Ok(Some(selected)) = port.selected_outfit() {
            if let Some(index) = TILE_IDS.iter().position(|id| *id == selected) {
                self.selected = index;
            }
        }
        self.refresh(port);
    }

    /// 只刷新当前装扮的日常/应用状态（保留选择、提示与面板）。
    fn refresh(&mut self, port: &mut dyn WardrobePort) {
        match port.status(self.outfit_id()) {
            Ok(status) => {
                self.dailies = status.dailies;
                self.applied = status.applied;
            }
            Err(error) => self.notice = Some(Notice::error(error)),
        }
    }

    /// 选中下标（测试/诊断）。
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// 当前装扮 id。
    pub fn outfit_id(&self) -> &'static str {
        TILE_IDS[self.selected.min(TILE_IDS.len() - 1)]
    }

    /// 当前装扮名。
    pub fn outfit_name(&self) -> &'static str {
        screen::TILE_NAMES[self.selected.min(screen::TILE_NAMES.len() - 1)]
    }

    /// 日常列表（测试/诊断）。
    pub fn dailies(&self) -> &[MediaItem] {
        &self.dailies
    }

    /// 是否正在播放本套日常（测试/诊断）。
    pub fn applied(&self) -> bool {
        self.applied
    }

    /// 提示（测试/诊断）。
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    /// 「本套内容」是否打开。
    pub fn content_open(&self) -> bool {
        self.content_open
    }

    /// 「设为桌面」是否可用（上游：有日常或已应用）。
    pub fn can_apply(&self) -> bool {
        self.applied || !self.dailies.is_empty()
    }

    /// 是否有非静态内容需要绘制。
    pub fn engaged(&self) -> bool {
        !self.snapshot().is_idle()
    }

    /// 取本帧快照。
    pub fn snapshot(&self) -> WardrobeSnapshot {
        WardrobeSnapshot {
            selected: self.selected,
            dailies: self.dailies.clone(),
            applied: self.applied,
            notice: self.notice.clone(),
            content_open: self.content_open,
            busy: self.busy,
        }
    }

    /// 主窗口打开文件选择器前调用。
    pub fn set_picking(&mut self) {
        self.busy = true;
        self.notice = Some(Notice::info("正在打开文件选择器…"));
    }

    /// 取消选择（用户关掉对话框）。
    pub fn cancel_picking(&mut self) {
        self.busy = false;
        self.notice = None;
    }

    /// 主窗口级错误（后端打不开、rfd 失败等）。
    pub fn set_error(&mut self, message: impl Into<String>) {
        self.busy = false;
        self.notice = Some(Notice::error(message));
    }

    /// 主窗口把操作交给 worker 后调用：只更新屏上「进行中」状态，**不访问后端**。
    pub fn begin_remote(&mut self, message: impl Into<String>) {
        self.busy = true;
        self.notice = Some(Notice::info(message));
    }

    /// worker 回传的最新衣橱状态（只替换纯数据，不改变 busy/notice）。
    pub fn apply_remote_state(
        &mut self,
        selected: Option<&str>,
        dailies: Vec<MediaItem>,
        applied: bool,
    ) {
        if let Some(selected) = selected {
            if let Some(index) = TILE_IDS.iter().position(|id| *id == selected) {
                self.selected = index;
            }
        }
        self.dailies = dailies;
        self.applied = applied;
    }

    /// 用户操作完成：清 busy 并写入最终提示（`None` = 清空提示）。
    pub fn finish_remote(&mut self, notice: Option<Notice>) {
        self.busy = false;
        self.notice = notice;
    }

    /// 只更新提示、不改变 busy（用于与用户操作并行的刷新失败）。
    pub fn set_remote_notice(&mut self, notice: Notice) {
        self.notice = Some(notice);
    }

    /// 是否正在等待 worker 的衣橱操作（含文件选择器打开期间）。
    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// 选中第 `index` 套装扮。
    pub fn select(&mut self, index: usize, port: &mut dyn WardrobePort) {
        if index >= TILE_IDS.len() || self.busy {
            return;
        }
        if index == self.selected {
            return;
        }
        match port.select_outfit(TILE_IDS[index]) {
            Ok(()) => {
                self.selected = index;
                self.notice = None;
                self.refresh(port);
            }
            Err(error) => self.notice = Some(Notice::error(error)),
        }
    }

    /// 把当前装扮的日常设为桌面。
    pub fn apply(&mut self, port: &mut dyn WardrobePort) {
        if self.busy {
            return;
        }
        if self.dailies.is_empty() {
            self.notice = Some(Notice::error(MSG_EMPTY_OUTFIT));
            return;
        }
        self.busy = true;
        match port.apply_outfit(self.outfit_id()) {
            Ok(()) => {
                self.applied = true;
                self.notice = Some(Notice::info(format!(
                    "已设为桌面：{} · {} 个日常",
                    self.outfit_name(),
                    self.dailies.len()
                )));
            }
            Err(error) => {
                self.notice = Some(Notice::error(error));
                self.refresh(port);
            }
        }
        self.busy = false;
    }

    /// 导入视频并绑定当前装扮（后台 rfd 选择完成后由主窗口调用）。
    pub fn import_videos(&mut self, paths: &[String], port: &mut dyn WardrobePort) {
        if paths.is_empty() {
            self.busy = false;
            return;
        }
        self.busy = true;
        match port.import_and_bind(self.outfit_id(), paths) {
            Ok(imported) => {
                self.notice = Some(Notice::info(format!(
                    "已加入当前装扮（{}）",
                    self.outfit_name()
                )));
                let _ = imported;
                self.refresh(port);
            }
            Err(error) => self.notice = Some(Notice::error(error)),
        }
        self.busy = false;
    }

    /// 打开「本套内容」面板。
    pub fn open_content(&mut self) {
        self.content_open = true;
    }

    /// 回到「衣橱」面板。
    pub fn close_content(&mut self) {
        self.content_open = false;
    }

    /// 本帧可点击的命中区（纯函数，供 `interact` 与单测共用）。
    pub fn hit_rect(action: WardrobeAction) -> (f32, f32, f32, f32) {
        match action {
            WardrobeAction::Select(index) => {
                let col = index.min(8) % 3;
                let row = index.min(8) / 3;
                (
                    screen::GRID_COLS_X[col],
                    screen::GRID_ROWS_Y[row],
                    screen::GRID_COLS_X[col] + screen::TILE_W,
                    screen::GRID_ROWS_Y[row] + screen::TILE_ART_H + 22.0,
                )
            }
            WardrobeAction::Apply => (827.0, 866.0, 967.0, 908.0),
            WardrobeAction::AddVideo => (1268.8, 726.0, 1428.8, 762.0),
            WardrobeAction::OpenContent => (1302.0, 118.0, 1375.0, 146.0),
            WardrobeAction::CloseContent => (1264.8, 118.0, 1301.0, 146.0),
        }
    }

    /// 屏幕坐标 → 动作（CSS 像素）。未命中返回 `None`。
    pub fn hit_test(&self, x: f32, y: f32) -> Option<WardrobeAction> {
        let contains =
            |rect: (f32, f32, f32, f32)| x >= rect.0 && x < rect.2 && y >= rect.1 && y < rect.3;
        if self.content_open {
            if contains(Self::hit_rect(WardrobeAction::AddVideo)) {
                return Some(WardrobeAction::AddVideo);
            }
            if contains(Self::hit_rect(WardrobeAction::CloseContent)) {
                return Some(WardrobeAction::CloseContent);
            }
            if contains(Self::hit_rect(WardrobeAction::Apply)) && self.can_apply() {
                return Some(WardrobeAction::Apply);
            }
            return None;
        }
        if contains(Self::hit_rect(WardrobeAction::OpenContent))
            || (x >= 1125.0 && x < 1210.0 && y >= 154.0 && y < 180.0)
        {
            return Some(WardrobeAction::OpenContent);
        }
        if contains(Self::hit_rect(WardrobeAction::Apply)) {
            return self.can_apply().then_some(WardrobeAction::Apply);
        }
        for index in 0..TILE_IDS.len() {
            if contains(Self::hit_rect(WardrobeAction::Select(index))) {
                return Some(WardrobeAction::Select(index));
            }
        }
        None
    }
}

/// 注册不可见命中区并返回本帧动作。
pub fn interact(live: &WardrobeLive, ui: &egui::Ui, screen_id: &str) -> Option<WardrobeAction> {
    if screen_id != "wardrobe" {
        return None;
    }
    let origin = ui.ctx().content_rect().min;
    let to_egui = |rect: (f32, f32, f32, f32)| {
        egui::Rect::from_min_max(
            origin + egui::vec2(rect.0, rect.1),
            origin + egui::vec2(rect.2, rect.3),
        )
    };
    let mut actions = Vec::new();
    if live.content_open {
        actions.push((WardrobeAction::AddVideo, "too-wardrobe-add-video"));
        actions.push((WardrobeAction::CloseContent, "too-wardrobe-close-content"));
    } else {
        actions.push((WardrobeAction::OpenContent, "too-wardrobe-open-content"));
        actions.push((WardrobeAction::CloseContent, "too-wardrobe-tab"));
        for index in 0..TILE_IDS.len() {
            actions.push((WardrobeAction::Select(index), "too-wardrobe-outfit"));
        }
    }
    if live.can_apply() {
        actions.push((WardrobeAction::Apply, "too-wardrobe-apply"));
    }
    for (action, _) in actions {
        let response = ui.interact(
            to_egui(WardrobeLive::hit_rect(action)),
            ui.scope_id().with(("too-wardrobe", tag(action))),
            egui::Sense::click(),
        );
        if response.clicked() {
            return Some(action);
        }
    }
    if !live.content_open {
        // 舞台右上「本套内容 →」peek（DOM 1137.2,161.75；与 tab 同一动作）。
        let peek = ui.interact(
            to_egui((1125.0, 154.0, 1210.0, 180.0)),
            ui.scope_id().with("too-wardrobe-peek"),
            egui::Sense::click(),
        );
        if peek.clicked() {
            return Some(WardrobeAction::OpenContent);
        }
    }
    None
}

fn tag(action: WardrobeAction) -> u16 {
    match action {
        WardrobeAction::Select(index) => index as u16,
        WardrobeAction::Apply => 100,
        WardrobeAction::AddVideo => 101,
        WardrobeAction::OpenContent => 102,
        WardrobeAction::CloseContent => 103,
    }
}

// ---------------------------------------------------------------------------
// 绘制
// ---------------------------------------------------------------------------

/// 吸附后的逻辑矩形。
fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::from_egui(rect_px(x0, y0, x1, y1))
}

/// 与屏幕同一条文本基线公式。
fn text_base(top: f32, size: f32) -> f32 {
    let asc_dev = (1.16 * size * 1.25).round();
    ((top * 1.25).round() + asc_dev) / 1.25
}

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

/// 把静态衣橱 + 交互层画进整窗（Skia 绝对 CSS 坐标）。
pub fn draw(p: &mut Painter, snapshot: &WardrobeSnapshot) {
    screen::draw(p);
    if snapshot.is_idle() {
        return;
    }
    if !snapshot.content_open && snapshot.selected != DEFAULT_SELECTED {
        draw_selected_outfit(p, snapshot.selected);
    }
    draw_dock(p, snapshot);
    if snapshot.content_open {
        draw_content_panel(p, snapshot);
    }
    draw_notice(p, snapshot);
}

/// 选中装扮后的舞台标题 / 粉条 / 格名颜色。
fn draw_selected_outfit(p: &mut Painter, selected: usize) {
    // 舞台标题：覆盖静态「衬衣」，写选中装扮名。
    p.fill_rect(rect(250.0, 150.0, 900.0, 207.0), screen::c::ROOM_ROSE);
    p.text_spaced(
        252.0,
        text_base(156.5, 30.0),
        screen::TILE_NAMES[selected],
        30.0,
        Weight::Medium,
        screen::c::TEXT,
        -0.5,
    );

    // 旧选中格（衬衣）的粉条与名字恢复成未选中。
    restore_tile_bar(p, DEFAULT_SELECTED);
    restore_tile_name(p, DEFAULT_SELECTED);
    // 新选中格画粉条 + accent 名字。
    let col = selected % 3;
    let row = selected / 3;
    let x = screen::GRID_COLS_X[col];
    let y = screen::GRID_ROWS_Y[row] + screen::TILE_ART_H - 1.763;
    p.fill_rect(raw_rect(x, y, x + screen::TILE_W, y + 1.6), screen::c::PINK);
    p.text(
        x,
        text_base(screen::TEXT_TILE_NAMES[selected].top, 13.0),
        screen::TILE_NAMES[selected],
        13.0,
        Weight::Medium,
        screen::c::ACCENT_TEXT,
    );
}

/// 把某格的底部粉条恢复成配色板 room 色。
fn restore_tile_bar(p: &mut Painter, index: usize) {
    let col = index % 3;
    let row = index / 3;
    let x = screen::GRID_COLS_X[col];
    let y = screen::GRID_ROWS_Y[row] + 144.4;
    p.fill_rect(
        raw_rect(x, y, x + screen::TILE_W, y + 2.0),
        screen::TILE_PALETTES[index].room(),
    );
}

/// 把某格名字恢复成未选中色（覆盖 PANEL 底后重绘）。
fn restore_tile_name(p: &mut Painter, index: usize) {
    let col = index % 3;
    let x = screen::GRID_COLS_X[col];
    let top = screen::TEXT_TILE_NAMES[index].top;
    p.fill_rect(
        rect(x, top - 2.0, x + screen::TILE_W, top + 24.0),
        screen::c::PANEL,
    );
    p.text(
        x,
        text_base(top, 13.0),
        screen::TILE_NAMES[index],
        13.0,
        Weight::Medium,
        screen::c::TEXT,
    );
}

/// 应用 dock：启用的按钮态 + 说明。
fn draw_dock(p: &mut Painter, snapshot: &WardrobeSnapshot) {
    let enabled = snapshot.applied || !snapshot.dailies.is_empty();
    if enabled {
        p.fill_rrect(
            rect(827.0, 866.0, 967.0, 908.0),
            Corners::all(7.0),
            screen::c::APPLY_BG,
        );
        let label = if snapshot.applied {
            "已设为桌面"
        } else {
            "设为桌面"
        };
        p.text(
            841.8,
            text_base(877.25, 13.0),
            label,
            13.0,
            Weight::SemiBold,
            screen::c::WHITE,
        );
        if snapshot.applied {
            p.icon("Check", 937.2, 879.5, 15.0, screen::c::WHITE);
        } else {
            p.icon("ArrowUpRight", 937.2, 879.5, 15.0, screen::c::WHITE);
        }
    }

    let note = if snapshot.applied {
        Some("当前正在播放这套装扮的日常。".to_string())
    } else if !snapshot.dailies.is_empty() {
        Some(format!(
            "将本套 {} 个日常加入播放列表，替换原来的日常。",
            snapshot.dailies.len()
        ))
    } else {
        None
    };
    if let Some(note) = note {
        p.fill_rect(rect(494.0, 908.0, 1000.0, 932.0), screen::c::ROOM_ROSE);
        let text = fit_text(p, &note, 480.0, 10.0, Weight::Regular);
        p.text(
            501.0,
            text_base(914.8, 10.0),
            &text,
            10.0,
            Weight::Regular,
            screen::c::TEXT_MUTED,
        );
    }
}

/// 「本套内容」面板：日常列表 + 添加视频。
fn draw_content_panel(p: &mut Painter, snapshot: &WardrobeSnapshot) {
    // 抽屉 tab 的粉 underline 从「衣橱」移到「本套内容」。
    p.fill_rect(raw_rect(1264.8, 168.0, 1291.2, 170.4), screen::c::PANEL);
    p.fill_rect(raw_rect(1312.8, 168.0, 1357.0, 170.4), screen::c::PINK);
    let x0 = 1252.8;
    let x1 = 1584.0;
    let y0 = 178.0;
    let y1 = 800.0;
    p.fill_rrect(rect(x0, y0, x1, y1), Corners::all(12.0), screen::c::PANEL);
    p.stroke_rrect(
        rect(x0, y0, x1, y1),
        Corners::all(12.0),
        HAIR,
        screen::c::LINE_STRONG,
    );
    p.text(
        x0 + 16.0,
        text_base(192.0, 14.0),
        "本套内容",
        14.0,
        Weight::SemiBold,
        screen::c::TEXT,
    );
    p.text(
        x0 + 16.0,
        text_base(216.0, 11.0),
        screen::TILE_NAMES[snapshot.selected],
        11.0,
        Weight::Regular,
        screen::c::TEXT_SECONDARY,
    );
    let count = format!("{} 个日常", snapshot.dailies.len());
    p.text(
        x0 + 16.0,
        text_base(238.0, 11.0),
        &count,
        11.0,
        Weight::Regular,
        screen::c::TEXT_FAINT,
    );

    if snapshot.dailies.is_empty() {
        p.text(
            x0 + 16.0,
            text_base(296.0, 13.0),
            "暂无日常壁纸",
            13.0,
            Weight::Medium,
            screen::c::TEXT,
        );
        p.text(
            x0 + 16.0,
            text_base(322.0, 11.0),
            "添加电脑里的视频，或分配已有素材。",
            11.0,
            Weight::Regular,
            screen::c::TEXT_MUTED,
        );
    } else {
        let max_rows = 9usize;
        for (row, item) in snapshot.dailies.iter().take(max_rows).enumerate() {
            let top = 262.0 + 50.0 * row as f32;
            p.fill_rrect(
                rect(x0 + 12.0, top, x1 - 12.0, top + 44.0),
                Corners::all(8.0),
                screen::c::FIELD,
            );
            let icon = match item.kind {
                MediaKind::Image => "Image",
                MediaKind::Video => "Film",
            };
            p.icon(icon, x0 + 24.0, top + 15.0, 14.0, screen::c::TEXT_MUTED);
            let name = fit_text(p, &item.name, 230.0, 12.0, Weight::Regular);
            p.text(
                x0 + 46.0,
                text_base(top + 8.0, 12.0),
                &name,
                12.0,
                Weight::Regular,
                screen::c::TEXT,
            );
            let meta = format!("{} · {} × {}", item.kind.label(), item.width, item.height);
            p.text(
                x0 + 46.0,
                text_base(top + 26.0, 10.0),
                &meta,
                10.0,
                Weight::Regular,
                screen::c::TEXT_MUTED,
            );
        }
        if snapshot.dailies.len() > max_rows {
            p.text(
                x0 + 16.0,
                text_base(262.0 + 50.0 * max_rows as f32 + 4.0, 10.0),
                &format!("还有 {} 个日常", snapshot.dailies.len() - max_rows),
                10.0,
                Weight::Regular,
                screen::c::TEXT_FAINT,
            );
        }
    }

    // 添加视频（text-button + Plus，与上游 character-wardrobe.tsx:68 同文案）
    p.fill_rrect(
        rect(1268.8, 726.0, 1428.8, 762.0),
        Corners::all(8.0),
        screen::c::ACCENT_WASH,
    );
    p.stroke_rrect(
        rect(1268.8, 726.0, 1428.8, 762.0),
        Corners::all(8.0),
        HAIR,
        screen::c::ACCENT_LINE,
    );
    p.icon("Plus", 1282.8, 735.6, 13.0, screen::c::ACCENT_TEXT);
    p.text(
        1301.8,
        text_base(735.0, 12.0),
        "添加视频",
        12.0,
        Weight::Regular,
        screen::c::ACCENT_TEXT,
    );
    p.text(
        x0 + 16.0,
        text_base(776.0, 10.0),
        "点击「衣橱」返回装扮列表",
        10.0,
        Weight::Regular,
        screen::c::TEXT_FAINT,
    );
}

/// 舞台左下提示（成功/错误）。
fn draw_notice(p: &mut Painter, snapshot: &WardrobeSnapshot) {
    let (text, error) = if let Some(notice) = &snapshot.notice {
        (notice.text.clone(), notice.error)
    } else if snapshot.busy {
        ("正在打开文件选择器…".to_string(), false)
    } else {
        return;
    };
    let text = fit_text(p, &text, 236.0, 10.0, Weight::Regular);
    p.text(
        252.0,
        text_base(914.8, 10.0),
        &text,
        10.0,
        Weight::Regular,
        if error {
            screen::c::PINK
        } else {
            screen::c::ACCENT_TEXT
        },
    );
}

/// 不吸附的矩形（用于参考帧里亚像素的粉条）。
fn raw_rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::ltrb(x0, y0, x1, y1)
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::characters::BUILTIN_OUTFIT_IDS;

    fn item(id: &str, name: &str, kind: MediaKind) -> MediaItem {
        MediaItem {
            id: id.to_string(),
            name: name.to_string(),
            kind,
            width: 1080,
            height: 1920,
        }
    }

    #[derive(Default)]
    struct FakePort {
        selected: Option<String>,
        dailies: Vec<MediaItem>,
        applied: bool,
        selected_calls: Vec<String>,
        applied_calls: Vec<String>,
        imports: Vec<(String, Vec<String>)>,
        imported: Vec<MediaItem>,
        fail_apply: Option<String>,
        fail_import: Option<String>,
    }

    impl WardrobePort for FakePort {
        fn selected_outfit(&mut self) -> Result<Option<String>, String> {
            Ok(self.selected.clone())
        }

        fn status(&mut self, _outfit_id: &str) -> Result<OutfitStatus, String> {
            Ok(OutfitStatus {
                dailies: self.dailies.clone(),
                applied: self.applied,
                active_outfit: self
                    .applied
                    .then(|| self.selected.clone().unwrap_or_default()),
            })
        }

        fn select_outfit(&mut self, outfit_id: &str) -> Result<(), String> {
            self.selected_calls.push(outfit_id.to_string());
            self.selected = Some(outfit_id.to_string());
            self.dailies.clear();
            self.applied = false;
            Ok(())
        }

        fn apply_outfit(&mut self, outfit_id: &str) -> Result<(), String> {
            if let Some(error) = &self.fail_apply {
                return Err(error.clone());
            }
            self.applied_calls.push(outfit_id.to_string());
            self.applied = true;
            Ok(())
        }

        fn import_and_bind(
            &mut self,
            outfit_id: &str,
            paths: &[String],
        ) -> Result<Vec<MediaItem>, String> {
            if let Some(error) = &self.fail_import {
                return Err(error.clone());
            }
            self.imports.push((outfit_id.to_string(), paths.to_vec()));
            self.dailies.extend(self.imported.clone());
            Ok(self.imported.clone())
        }
    }

    #[test]
    fn tile_ids_are_builtin_and_match_names() {
        assert_eq!(TILE_IDS.len(), 9);
        assert_eq!(screen::TILE_NAMES.len(), 9);
        for id in TILE_IDS {
            assert!(
                BUILTIN_OUTFIT_IDS.contains(&id),
                "装扮 id {id} 不在内置可见装扮表里"
            );
        }
        assert_eq!(TILE_IDS[DEFAULT_SELECTED], "shirt-v1");
        assert_eq!(screen::TILE_NAMES[DEFAULT_SELECTED], "衬衣");
    }

    /// 空闲态（默认衬衣、无日常、未应用、无提示）必须与静态屏逐字节相同。
    #[test]
    fn idle_snapshot_draws_exactly_the_static_screen() {
        let static_rgba = raster(|p| screen::draw(p));
        let idle = WardrobeLive::new().snapshot();
        assert!(idle.is_idle());
        let live_rgba = raster(|p| draw(p, &idle));
        assert_eq!(live_rgba, static_rgba, "空闲态必须零新像素");
    }

    #[test]
    fn sync_default_store_stays_idle() {
        let mut backend = FakePort::default();
        let mut live = WardrobeLive::new();
        live.sync(&mut backend);
        assert!(!live.engaged());
        assert_eq!(live.selected(), DEFAULT_SELECTED);
        assert!(!live.can_apply());
    }

    #[test]
    fn hit_regions_cover_tabs_tiles_and_dock() {
        let mut backend = FakePort::default();
        let mut live = WardrobeLive::new();
        live.sync(&mut backend);
        let (x0, y0, x1, y1) = WardrobeLive::hit_rect(WardrobeAction::OpenContent);
        assert_eq!(
            live.hit_test((x0 + x1) / 2.0, (y0 + y1) / 2.0),
            Some(WardrobeAction::OpenContent)
        );
        let (x0, y0, x1, y1) = WardrobeLive::hit_rect(WardrobeAction::Select(2));
        assert_eq!(
            live.hit_test((x0 + x1) / 2.0, (y0 + y1) / 2.0),
            Some(WardrobeAction::Select(2))
        );
        // 没有日常时 dock 按钮不可点（上游 disabled）。
        let (x0, y0, x1, y1) = WardrobeLive::hit_rect(WardrobeAction::Apply);
        assert_eq!(live.hit_test((x0 + x1) / 2.0, (y0 + y1) / 2.0), None);

        backend.dailies = vec![item("video-1", "日常.mp4", MediaKind::Video)];
        live.sync(&mut backend);
        assert_eq!(
            live.hit_test((x0 + x1) / 2.0, (y0 + y1) / 2.0),
            Some(WardrobeAction::Apply)
        );
    }

    #[test]
    fn open_content_exposes_add_video_and_hides_tiles() {
        let mut live = WardrobeLive::new();
        live.open_content();
        assert!(live.engaged());
        assert!(live.content_open());
        let (x0, y0, x1, y1) = WardrobeLive::hit_rect(WardrobeAction::AddVideo);
        assert_eq!(
            live.hit_test((x0 + x1) / 2.0, (y0 + y1) / 2.0),
            Some(WardrobeAction::AddVideo)
        );
        let (x0, y0, x1, y1) = WardrobeLive::hit_rect(WardrobeAction::Select(0));
        assert_eq!(live.hit_test((x0 + x1) / 2.0, (y0 + y1) / 2.0), None);
        let (x0, y0, x1, y1) = WardrobeLive::hit_rect(WardrobeAction::CloseContent);
        assert_eq!(
            live.hit_test((x0 + x1) / 2.0, (y0 + y1) / 2.0),
            Some(WardrobeAction::CloseContent)
        );
    }

    #[test]
    fn selecting_outfit_calls_backend_and_switches_title() {
        let mut backend = FakePort::default();
        let mut live = WardrobeLive::new();
        live.sync(&mut backend);
        live.select(2, &mut backend);
        assert_eq!(backend.selected_calls, vec!["academy-v1"]);
        assert_eq!(live.selected(), 2);
        assert_eq!(live.outfit_name(), "晴日学园");
        assert!(live.engaged());
        let snapshot = live.snapshot();
        let static_rgba = raster(|p| screen::draw(p));
        let changed_rgba = raster(|p| draw(p, &snapshot));
        eprintln!(
            "[pixel] wardrobe selected state: {} px changed",
            diff_pixels(&static_rgba, &changed_rgba)
        );
        let (x0, y0, _, _) = diff_bbox(&static_rgba, &changed_rgba).expect("选中态应有变化");
        assert!(x0 <= 260.0 && y0 <= 170.0, "舞台标题应更新");
    }

    #[test]
    fn applied_state_changes_dock_and_note_only() {
        let mut backend = FakePort {
            dailies: vec![item("video-1", "日常.mp4", MediaKind::Video)],
            ..FakePort::default()
        };
        let mut live = WardrobeLive::new();
        live.sync(&mut backend);
        live.apply(&mut backend);
        let snapshot = live.snapshot();
        let static_rgba = raster(|p| screen::draw(p));
        let applied_rgba = raster(|p| draw(p, &snapshot));
        eprintln!(
            "[pixel] wardrobe applied state: {} px changed",
            diff_pixels(&static_rgba, &applied_rgba)
        );
        // 舞台主体（装扮格/角色条）不受应用态影响：dock 上方 1000 CSS 以内 0 差异。
        assert_eq!(
            region_diff(&static_rgba, &applied_rgba, 300, 130, 1500, 1050),
            0,
            "应用态只应改 dock + 舞台左下提示"
        );
        let (x0, y0, _, _) = diff_bbox(&static_rgba, &applied_rgba).expect("应有像素变化");
        assert!(x0 >= 240.0 && y0 >= 850.0, "变化应落在 dock 区: {x0},{y0}");
    }

    #[test]
    fn apply_with_dailies_uses_backend_and_reports_upstream_message() {
        let mut backend = FakePort {
            dailies: vec![
                item("video-1", "日常一.mp4", MediaKind::Video),
                item("image-1", "日常二.png", MediaKind::Image),
            ],
            ..FakePort::default()
        };
        let mut live = WardrobeLive::new();
        live.sync(&mut backend);
        live.apply(&mut backend);
        assert_eq!(backend.applied_calls, vec!["shirt-v1"]);
        assert!(live.applied());
        let notice = live.notice().expect("成功提示");
        assert!(!notice.error);
        assert_eq!(notice.text, "已设为桌面：衬衣 · 2 个日常");
        assert!(live.engaged());
    }

    #[test]
    fn apply_without_dailies_reports_exact_upstream_error() {
        let mut backend = FakePort::default();
        let mut live = WardrobeLive::new();
        live.sync(&mut backend);
        live.apply(&mut backend);
        assert!(backend.applied_calls.is_empty());
        let notice = live.notice().expect("错误提示");
        assert!(notice.error);
        assert_eq!(notice.text, MSG_EMPTY_OUTFIT);
        assert_eq!(notice.text, "这套装扮暂无日常壁纸，当前播放列表已保留");
    }

    #[test]
    fn apply_failure_keeps_not_applied_and_shows_backend_text() {
        let mut backend = FakePort {
            dailies: vec![item("video-1", "日常.mp4", MediaKind::Video)],
            fail_apply: Some("找不到 Lively 壁纸引擎，请先运行环境安装".to_string()),
            ..FakePort::default()
        };
        let mut live = WardrobeLive::new();
        live.sync(&mut backend);
        live.apply(&mut backend);
        assert!(!live.applied());
        assert_eq!(
            live.notice().map(|notice| notice.text.as_str()),
            Some("找不到 Lively 壁纸引擎，请先运行环境安装")
        );
    }

    #[test]
    fn import_video_binds_to_current_outfit_and_refreshes_dailies() {
        let mut backend = FakePort {
            imported: vec![item("video-9", "新日常.mp4", MediaKind::Video)],
            ..FakePort::default()
        };
        let mut live = WardrobeLive::new();
        live.sync(&mut backend);
        live.set_picking();
        assert!(live.engaged());
        live.import_videos(&["C:/新日常.mp4".to_string()], &mut backend);
        assert_eq!(backend.imports.len(), 1);
        assert_eq!(backend.imports[0].0, "shirt-v1");
        assert_eq!(backend.imports[0].1, vec!["C:/新日常.mp4"]);
        assert_eq!(live.dailies().len(), 1);
        assert!(live.can_apply());
        let notice = live.notice().expect("成功提示");
        assert!(!notice.error);
        assert_eq!(notice.text, "已加入当前装扮（衬衣）");
    }

    #[test]
    fn import_failure_shows_exact_backend_text() {
        let mut backend = FakePort {
            fail_import: Some("支持 PNG、JPG、WebP、MP4、WebM、MOV 素材".to_string()),
            ..FakePort::default()
        };
        let mut live = WardrobeLive::new();
        live.sync(&mut backend);
        live.import_videos(&["C:/坏文件.mp4".to_string()], &mut backend);
        let notice = live.notice().expect("错误提示");
        assert!(notice.error);
        assert_eq!(notice.text, "支持 PNG、JPG、WebP、MP4、WebM、MOV 素材");
    }

    #[test]
    fn cancelling_picker_returns_to_previous_state() {
        let mut backend = FakePort::default();
        let mut live = WardrobeLive::new();
        live.sync(&mut backend);
        live.set_picking();
        assert!(live.engaged());
        live.cancel_picking();
        assert!(!live.engaged());
    }

    #[test]
    fn content_panel_draws_only_when_open() {
        let mut live = WardrobeLive::new();
        live.open_content();
        let snapshot = live.snapshot();
        let static_rgba = raster(|p| screen::draw(p));
        let open_rgba = raster(|p| draw(p, &snapshot));
        let region = region_diff(&static_rgba, &open_rgba, 1566, 222, 1980, 1000);
        eprintln!(
            "[pixel] wardrobe content panel: {} px changed in drawer region",
            region
        );
        assert!(region > 0, "打开本套内容必须绘制面板");
        live.close_content();
        assert!(!live.engaged());
    }

    // -- CPU 光栅辅助 ----------------------------------------------------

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
}
