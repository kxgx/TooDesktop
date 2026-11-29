//! 「我的壁纸」交互层：真实应用 / 停止 / 导入 + 当前壁纸反映。
//!
//! 静态底图仍是 [`crate::wallpaper_library::draw`]（12 屏像素基线的 wallpaper-library，
//! 逐像素复刻）。本模块只在**有真实交互状态**时用 Skia 画笔在底图之上补画：
//!
//! - 右上「未启用 / 正在使用」状态；
//! - 当前壁纸卡（4 列网格的第 4 格；静态基线里为空）；
//! - 当前封面上的「使用中」角标；
//! - 播放条左侧的真实状态与错误/成功提示；
//! - 「停止」按钮。
//!
//! 约束与 `chat_live` 相同：**空闲态零新像素**——`WallpaperLive::engaged()` 为 false 时主
//! 窗口仍走 `screens::render_screen` 的静态屏，不挂 [`crate::skia_painter::live::SkiaHost::paint_with`]
//! 回调；单测 `idle_snapshot_draws_exactly_the_static_screen` 用 CPU 光栅逐字节守住这一点。
//!
//! # 卡片 → 真实素材
//!
//! 参考帧里的 3 张封面是内置样张（`source:'sample'`，上游 `desktop-library.tsx:48` 在
//! 「我的壁纸」里过滤掉）。Rust 屏保留这 3 张烘焙底图作为静态基线；交互时第 i 张卡的
//! 「设为桌面」应用到真实素材库的第 i 个素材（不足时回落到第一个），并在屏上显示真实
//! 当前壁纸。素材映射只发生在点击动作里，不改静态像素。

use crate::logic::assets::MediaItem;
use crate::pixels::{rect_px, HAIR};
use crate::skia_painter::fonts::Weight;
use crate::skia_painter::painter::{Corners, Painter, RectF};
use crate::wallpaper_library as screen;

/// 空素材库时与上游空状态一致的文案（`desktop-library.tsx:84`）。
pub const MSG_EMPTY_LIBRARY: &str = "还没有内容。点击右上角“导入壁纸”，添加图片或视频。";
/// `desktop.stop` 成功后的上游状态文案（`desktop-playback.ts:158`）。
pub const MSG_STOPPED: &str = "已恢复系统桌面";
/// 导入成功后的提示（上游 `importWallpapers` 的 notice 由主进程给出，这里用等价中文）。
pub const MSG_IMPORTED: &str = "已导入";

/// 卡片操作（主窗口执行）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallpaperAction {
    /// 应用真实素材库第 `index` 张壁纸（不足 3 张时回落到第一张）。
    Apply(usize),
    /// 停止并恢复系统桌面。
    Stop,
    /// 打开文件选择器导入图片/视频。
    Import,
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

/// 壁纸应用/停止/导入所需的后端端口（生产实现见 [`crate::desktop_media`]；测试注入假实现）。
pub trait WallpaperPort {
    /// 真实素材库（非音频、非内置样张，与上游 `desktop-library.tsx:48` 一致）。
    fn library(&mut self) -> Result<Vec<MediaItem>, String>;
    /// 当前壁纸；未启用/当前内容不是可播放素材时为 `None`。
    fn current(&mut self) -> Result<Option<MediaItem>, String>;
    /// 应用一张壁纸（持久化到 Store + 交给播放宿主）。
    fn apply(&mut self, asset_id: &str) -> Result<(), String>;
    /// 停止并恢复系统桌面。
    fn stop(&mut self) -> Result<(), String>;
    /// 导入文件（rfd 选择在窗口层完成）。
    fn import(&mut self, paths: &[String]) -> Result<Vec<MediaItem>, String>;
}

/// 每帧传给 Skia 回调的快照（`Send + Sync`）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WallpaperSnapshot {
    /// 当前壁纸。
    pub current: Option<MediaItem>,
    /// 当前壁纸在素材库中的下标（不在库里时为 `None`）。
    pub current_index: Option<usize>,
    /// 素材库数量。
    pub library_len: usize,
    /// 提示。
    pub notice: Option<Notice>,
    /// 正在应用/导入。
    pub busy: bool,
}

impl WallpaperSnapshot {
    /// 是否与静态基线完全相同（不画任何覆盖层）。
    pub fn is_idle(&self) -> bool {
        self.current.is_none() && self.notice.is_none() && !self.busy
    }
}

/// 「我的壁纸」交互状态机。
#[derive(Debug, Clone, Default)]
pub struct WallpaperLive {
    library: Vec<MediaItem>,
    current: Option<MediaItem>,
    current_index: Option<usize>,
    notice: Option<Notice>,
    busy: bool,
    loaded: bool,
}

impl WallpaperLive {
    /// 新建（空闲态：与静态基线逐像素相同）。
    pub fn new() -> Self {
        Self::default()
    }

    /// 从后端刷新素材库与当前壁纸（进入屏幕/动作完成后调用）。
    pub fn sync(&mut self, port: &mut dyn WallpaperPort) {
        match port.library() {
            Ok(library) => self.library = library,
            Err(error) => self.notice = Some(Notice::error(error)),
        }
        match port.current() {
            Ok(current) => self.current = current,
            Err(error) => self.notice = Some(Notice::error(error)),
        }
        self.reindex();
        self.loaded = true;
    }

    /// 是否已经同步过（诊断/测试）。
    pub fn loaded(&self) -> bool {
        self.loaded
    }

    /// 当前壁纸（测试/诊断）。
    pub fn current(&self) -> Option<&MediaItem> {
        self.current.as_ref()
    }

    /// 素材库数量（测试/诊断）。
    pub fn library_len(&self) -> usize {
        self.library.len()
    }

    /// 提示（测试/诊断）。
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    /// 是否有非静态内容需要绘制。
    pub fn engaged(&self) -> bool {
        !self.snapshot().is_idle()
    }

    /// 取本帧快照。
    pub fn snapshot(&self) -> WallpaperSnapshot {
        WallpaperSnapshot {
            current: self.current.clone(),
            current_index: self.current_index,
            library_len: self.library.len(),
            notice: self.notice.clone(),
            busy: self.busy,
        }
    }

    /// 主窗口在打开文件选择器前调用（避免重复点击/覆盖提示）。
    pub fn set_picking(&mut self) {
        self.busy = true;
        self.notice = Some(Notice::info("正在打开文件选择器…"));
    }

    /// 取消选择（用户关掉对话框）。
    pub fn cancel_picking(&mut self) {
        self.busy = false;
        self.notice = None;
    }

    /// 后端打开失败等主窗口级错误。
    pub fn set_error(&mut self, message: impl Into<String>) {
        self.busy = false;
        self.notice = Some(Notice::error(message));
    }

    /// 主窗口把操作交给 worker 后调用：只更新屏上「进行中」状态，**不访问后端**。
    pub fn begin_remote(&mut self, message: impl Into<String>) {
        self.busy = true;
        self.notice = Some(Notice::info(message));
    }

    /// worker 回传的最新素材库/当前壁纸（只替换纯数据，不改变 busy/notice）。
    pub fn apply_remote_state(&mut self, library: Vec<MediaItem>, current: Option<MediaItem>) {
        self.library = library;
        self.current = current;
        self.reindex();
        self.loaded = true;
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

    /// 是否正在等待 worker 的壁纸操作（含文件选择器打开期间）。
    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// 从已同步素材库解析「设为桌面」目标（越界回落到第一张；空库返回 `None`）。
    ///
    /// 这是纯数据选择，不访问 Store/媒体宿主；真正的应用由 worker 执行。
    pub fn resolve_apply(&self, index: usize) -> Option<MediaItem> {
        self.library
            .get(index)
            .or_else(|| self.library.first())
            .cloned()
    }

    /// 应用素材库第 `index` 张壁纸（越界回落到第一张，见模块文档）。
    pub fn apply(&mut self, index: usize, port: &mut dyn WallpaperPort) {
        if self.busy {
            return;
        }
        if self.library.is_empty() {
            match port.library() {
                Ok(library) => self.library = library,
                Err(error) => {
                    self.notice = Some(Notice::error(error));
                    return;
                }
            }
        }
        let Some(item) = self
            .library
            .get(index)
            .or_else(|| self.library.first())
            .cloned()
        else {
            self.notice = Some(Notice::error(MSG_EMPTY_LIBRARY));
            return;
        };
        self.busy = true;
        match port.apply(&item.id) {
            Ok(()) => {
                self.current = Some(item);
                self.notice = Some(Notice::info(format!("已设为桌面：{}", self.current_name())));
            }
            Err(error) => {
                self.notice = Some(Notice::error(error));
                // 失败时宿主会回滚持久化状态：以 Store 回读为准。
                if let Ok(current) = port.current() {
                    self.current = current;
                }
            }
        }
        self.reindex();
        self.busy = false;
    }

    /// 停止并恢复系统桌面。
    pub fn stop(&mut self, port: &mut dyn WallpaperPort) {
        if self.busy {
            return;
        }
        self.busy = true;
        match port.stop() {
            Ok(()) => {
                self.current = None;
                self.current_index = None;
                self.notice = Some(Notice::info(MSG_STOPPED));
            }
            Err(error) => {
                self.notice = Some(Notice::error(error));
                if let Ok(current) = port.current() {
                    self.current = current;
                }
                self.reindex();
            }
        }
        self.busy = false;
    }

    /// 导入文件（后台 rfd 选择完成后由主窗口调用）。
    pub fn import_paths(&mut self, paths: &[String], port: &mut dyn WallpaperPort) {
        if paths.is_empty() {
            self.busy = false;
            return;
        }
        self.busy = true;
        match port.import(paths) {
            Ok(imported) => {
                if let Ok(library) = port.library() {
                    self.library = library;
                }
                self.notice = Some(Notice::info(format!(
                    "{MSG_IMPORTED} {} 个文件",
                    imported.len()
                )));
            }
            Err(error) => self.notice = Some(Notice::error(error)),
        }
        if let Ok(current) = port.current() {
            self.current = current;
        }
        self.reindex();
        self.busy = false;
    }

    fn current_name(&self) -> String {
        self.current
            .as_ref()
            .map(|item| item.name.clone())
            .unwrap_or_default()
    }

    fn reindex(&mut self) {
        self.current_index = self
            .current
            .as_ref()
            .and_then(|current| self.library.iter().position(|item| item.id == current.id));
    }

    /// 本帧可点击的命中区（纯函数，供 `interact` 与单测共用）。
    pub fn hit_rect(action: WallpaperAction) -> (f32, f32, f32, f32) {
        match action {
            WallpaperAction::Apply(index) => {
                let left = screen::COVER_X[index.min(2)] + 226.0;
                (
                    left,
                    440.0,
                    screen::COVER_X[index.min(2)] + screen::COVER_W,
                    476.0,
                )
            }
            WallpaperAction::Stop => (1269.5, 417.5, 1361.5, 447.5),
            WallpaperAction::Import => (1251.4, 7.6, 1339.0, 35.6),
        }
    }

    /// 屏幕坐标 → 动作（`x`/`y` 为 CSS 像素）。未命中返回 `None`。
    pub fn hit_test(&self, x: f32, y: f32) -> Option<WallpaperAction> {
        let contains =
            |rect: (f32, f32, f32, f32)| x >= rect.0 && x < rect.2 && y >= rect.1 && y < rect.3;
        if contains(Self::hit_rect(WallpaperAction::Import)) {
            return Some(WallpaperAction::Import);
        }
        if self.current.is_some() && contains(Self::hit_rect(WallpaperAction::Stop)) {
            return Some(WallpaperAction::Stop);
        }
        for index in 0..3 {
            if contains(Self::hit_rect(WallpaperAction::Apply(index))) {
                return Some(WallpaperAction::Apply(index));
            }
        }
        None
    }
}

/// 注册不可见命中区并返回本帧动作。
///
/// 只在当前屏是 `wallpaper-library` 时由主窗口调用；不绘制任何 egui 图形（绘制全部由
/// Skia 完成）。
pub fn interact(live: &WallpaperLive, ui: &egui::Ui, screen_id: &str) -> Option<WallpaperAction> {
    if screen_id != "wallpaper-library" {
        return None;
    }
    let origin = ui.ctx().content_rect().min;
    let to_egui = |rect: (f32, f32, f32, f32)| {
        egui::Rect::from_min_max(
            origin + egui::vec2(rect.0, rect.1),
            origin + egui::vec2(rect.2, rect.3),
        )
    };
    let mut actions = vec![
        (WallpaperAction::Import, "too-wallpaper-import"),
        (WallpaperAction::Apply(0), "too-wallpaper-apply-0"),
        (WallpaperAction::Apply(1), "too-wallpaper-apply-1"),
        (WallpaperAction::Apply(2), "too-wallpaper-apply-2"),
    ];
    if live.current.is_some() {
        actions.push((WallpaperAction::Stop, "too-wallpaper-stop"));
    }
    for (action, id) in actions {
        let response = ui.interact(
            to_egui(WallpaperLive::hit_rect(action)),
            ui.scope_id().with(id),
            egui::Sense::click(),
        );
        if response.clicked() {
            return Some(action);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 绘制
// ---------------------------------------------------------------------------

/// 吸附后的逻辑矩形。
fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::from_egui(rect_px(x0, y0, x1, y1))
}

/// 与屏幕同一条文本基线公式（Range 行盒顶 + `usWinAscent`；10px 补 1 设备像素）。
fn text_base(top: f32, size: f32) -> f32 {
    let asc_dev = (1.16 * size * 1.25).round();
    let small = if (size - 10.0).abs() < 0.01 { 1.0 } else { 0.0 };
    ((top * 1.25).round() + asc_dev + small) / 1.25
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

/// 把静态壁纸库 + 交互层画进整窗（Skia 绝对 CSS 坐标）。
pub fn draw(p: &mut Painter, snapshot: &WallpaperSnapshot) {
    // 静态基线：与 `--skia-screen wallpaper-library` 完全同一份绘制。
    screen::draw(p);
    if snapshot.is_idle() {
        return;
    }

    if snapshot.current.is_some() {
        draw_mode_status(p);
        draw_active_badge(p, snapshot);
    }
    draw_current_card(p, snapshot);
    draw_player_status(p, snapshot);
}

/// 替换右上「未启用」为「正在使用」。
fn draw_mode_status(p: &mut Painter) {
    p.fill_rect(rect(1490.0, 91.0, 1572.0, 113.0), screen::c::CANVAS);
    p.text_right(
        1562.0,
        text_base(97.0, 11.0),
        "正在使用",
        11.0,
        Weight::Regular,
        screen::c::ACCENT_TEXT,
    );
}

/// 当前封面右上角「使用中」角标。
fn draw_active_badge(p: &mut Painter, snapshot: &WallpaperSnapshot) {
    let Some(index) = snapshot.current_index.filter(|index| *index < 3) else {
        return;
    };
    let x = screen::COVER_X[index] + screen::COVER_W - 78.0;
    let y = 241.5;
    p.fill_rrect(
        rect(x, y, x + 66.0, y + 20.0),
        Corners::all(10.0),
        screen::c::ACCENT_WASH,
    );
    p.icon("Check", x + 8.0, y + 4.5, 11.0, screen::c::ACCENT_TEXT);
    p.text(
        x + 23.0,
        text_base(y + 4.0, 10.0),
        "使用中",
        10.0,
        Weight::Medium,
        screen::c::ACCENT_TEXT,
    );
}

/// 4 列网格的第 4 格：当前桌面状态 + 停止按钮。
fn draw_current_card(p: &mut Painter, snapshot: &WallpaperSnapshot) {
    let x0 = screen::COVER_X[2] + screen::COVER_W + 18.0;
    let y0 = screen::COVER_IMAGE_TOP;
    let x1 = x0 + screen::COVER_W;
    let y1 = screen::COVER_LINE_Y + 1.6;
    p.fill_rrect(rect(x0, y0, x1, y1), Corners::all(12.0), screen::c::PANEL);
    p.stroke_rrect(
        rect(x0, y0, x1, y1),
        Corners::all(12.0),
        HAIR,
        screen::c::LINE_STRONG,
    );
    p.text(
        x0 + 16.0,
        text_base(246.0, 12.0),
        "当前桌面",
        12.0,
        Weight::Medium,
        screen::c::TEXT_SECONDARY,
    );

    match &snapshot.current {
        Some(current) => {
            // 使用中角标
            p.fill_rrect(
                rect(x1 - 86.0, 242.5, x1 - 16.0, 262.5),
                Corners::all(10.0),
                screen::c::ACCENT_WASH,
            );
            p.icon("Check", x1 - 78.0, 247.0, 11.0, screen::c::ACCENT_TEXT);
            p.text(
                x1 - 63.0,
                text_base(246.5, 10.0),
                "使用中",
                10.0,
                Weight::Medium,
                screen::c::ACCENT_TEXT,
            );
            let name = fit_text(
                p,
                &current.name,
                screen::COVER_W - 32.0,
                14.0,
                Weight::SemiBold,
            );
            p.text(
                x0 + 16.0,
                text_base(276.0, 14.0),
                &name,
                14.0,
                Weight::SemiBold,
                screen::c::TEXT,
            );
            let meta = format!(
                "{} · {} × {}",
                current.kind.label(),
                current.width,
                current.height
            );
            p.text(
                x0 + 16.0,
                text_base(302.0, 11.0),
                &meta,
                11.0,
                Weight::Regular,
                screen::c::TEXT_MUTED,
            );
            // 停止按钮（描边按钮，与播放条「互动」同一套 --line-strong/--hover）
            p.fill_rrect(
                rect(1269.5, 417.5, 1361.5, 447.5),
                Corners::all(8.0),
                screen::c::HOVER,
            );
            p.stroke_rrect(
                rect(1269.5, 417.5, 1361.5, 447.5),
                Corners::all(8.0),
                HAIR,
                screen::c::LINE_STRONG,
            );
            p.icon("Square", 1283.5, 424.6, 12.0, screen::c::TEXT_SECONDARY);
            p.text(
                1301.5,
                text_base(427.0, 12.0),
                "停止",
                12.0,
                Weight::Regular,
                screen::c::TEXT_SECONDARY,
            );
        }
        None => {
            p.text(
                x0 + 16.0,
                text_base(276.0, 13.0),
                "尚未启用桌面",
                13.0,
                Weight::Regular,
                screen::c::TEXT_SECONDARY,
            );
            p.text(
                x0 + 16.0,
                text_base(302.0, 11.0),
                "点击任意壁纸的「设为桌面」",
                11.0,
                Weight::Regular,
                screen::c::TEXT_MUTED,
            );
            let count = format!("库中 {} 个壁纸", snapshot.library_len);
            p.text(
                x0 + 16.0,
                text_base(326.0, 11.0),
                &count,
                11.0,
                Weight::Regular,
                screen::c::TEXT_FAINT,
            );
        }
    }
}

/// 播放条左侧：真实当前壁纸 / 提示。覆盖静态的「尚未启用桌面 + 我的壁纸列表已独立保存」。
fn draw_player_status(p: &mut Painter, snapshot: &WallpaperSnapshot) {
    p.fill_rect(rect(244.0, 946.0, 1006.0, 982.0), screen::c::PANEL);
    let title = if let Some(current) = &snapshot.current {
        let name = fit_text(p, &current.name, 520.0, 12.0, Weight::Medium);
        format!("正在使用「{name}」")
    } else {
        "尚未启用桌面".to_string()
    };
    p.text(
        248.0,
        text_base(951.9, 12.0),
        &title,
        12.0,
        Weight::Medium,
        screen::c::TEXT,
    );
    if let Some(notice) = &snapshot.notice {
        let text = fit_text(p, &notice.text, 740.0, 10.0, Weight::Regular);
        p.text(
            248.0,
            text_base(969.1, 10.0),
            &text,
            10.0,
            Weight::Regular,
            if notice.error {
                screen::c::PINK
            } else {
                screen::c::ACCENT_TEXT
            },
        );
    } else if let Some(current) = &snapshot.current {
        let meta = format!(
            "{} · {} × {} · 我的壁纸列表已独立保存",
            current.kind.label(),
            current.width,
            current.height
        );
        let text = fit_text(p, &meta, 740.0, 10.0, Weight::Regular);
        p.text(
            248.0,
            text_base(969.1, 10.0),
            &text,
            10.0,
            Weight::Regular,
            screen::c::TEXT_MUTED,
        );
    } else {
        p.text(
            248.0,
            text_base(969.1, 10.0),
            screen::T_DESKTOP_NOTE,
            10.0,
            Weight::Regular,
            screen::c::TEXT_MUTED,
        );
    }
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::assets::MediaKind;

    fn item(id: &str, name: &str, kind: MediaKind) -> MediaItem {
        MediaItem {
            id: id.to_string(),
            name: name.to_string(),
            kind,
            width: 1920,
            height: 1080,
        }
    }

    #[derive(Default)]
    struct FakePort {
        library: Vec<MediaItem>,
        current: Option<MediaItem>,
        applied: Vec<String>,
        stopped: usize,
        imports: Vec<Vec<String>>,
        imported: Vec<MediaItem>,
        fail_apply: Option<String>,
        fail_stop: Option<String>,
    }

    impl WallpaperPort for FakePort {
        fn library(&mut self) -> Result<Vec<MediaItem>, String> {
            Ok(self.library.clone())
        }

        fn current(&mut self) -> Result<Option<MediaItem>, String> {
            Ok(self.current.clone())
        }

        fn apply(&mut self, asset_id: &str) -> Result<(), String> {
            if let Some(error) = &self.fail_apply {
                return Err(error.clone());
            }
            self.applied.push(asset_id.to_string());
            self.current = self
                .library
                .iter()
                .find(|item| item.id == asset_id)
                .cloned();
            Ok(())
        }

        fn stop(&mut self) -> Result<(), String> {
            if let Some(error) = &self.fail_stop {
                return Err(error.clone());
            }
            self.stopped += 1;
            self.current = None;
            Ok(())
        }

        fn import(&mut self, paths: &[String]) -> Result<Vec<MediaItem>, String> {
            self.imports.push(paths.to_vec());
            self.library.extend(self.imported.clone());
            Ok(self.imported.clone())
        }
    }

    fn port() -> FakePort {
        FakePort {
            library: vec![
                item("image-1", "暮色.png", MediaKind::Image),
                item("video-1", "潮汐.mp4", MediaKind::Video),
            ],
            ..FakePort::default()
        }
    }

    /// 空闲态（无当前壁纸/提示/忙碌）必须与静态屏逐字节相同。
    #[test]
    fn idle_snapshot_draws_exactly_the_static_screen() {
        let static_rgba = raster(|p| screen::draw(p));
        let idle = WallpaperLive::new().snapshot();
        assert!(idle.is_idle());
        let live_rgba = raster(|p| draw(p, &idle));
        assert_eq!(live_rgba, static_rgba, "空闲态必须零新像素");
    }

    /// 已同步但有当前壁纸时，覆盖层只改播放条/第 4 格/角标，不动 3 张封面主体。
    #[test]
    fn active_snapshot_changes_player_and_fourth_card_only() {
        let mut live = WallpaperLive::new();
        live.sync(&mut port());
        live.apply(0, &mut port());
        let snapshot = live.snapshot();
        assert!(!snapshot.is_idle());
        let static_rgba = raster(|p| screen::draw(p));
        let active_rgba = raster(|p| draw(p, &snapshot));
        eprintln!(
            "[pixel] wallpaper applied state: {} px changed",
            diff_pixels(&static_rgba, &active_rgba)
        );
        let diff = diff_bbox(&static_rgba, &active_rgba).expect("应用后应有像素变化");
        assert!(diff.3 >= 946.0, "播放条状态必须变化，包围盒 {diff:?}");
        // 第 4 格（x≈1253.5..1568）与播放条都有变化。
        assert!(diff.2 >= 1253.0, "第 4 格必须变化，包围盒 {diff:?}");
        // 封面 0 的图区左侧（不含右上角「使用中」角标）保持 0 差异。
        assert_eq!(
            region_diff(&static_rgba, &active_rgba, 320, 380, 600, 590),
            0,
            "封面主体不应被覆盖层改动"
        );
    }

    #[test]
    fn hit_regions_match_card_actions_and_import() {
        let mut live = WallpaperLive::new();
        live.sync(&mut port());
        for index in 0..3 {
            let (x0, y0, x1, y1) = WallpaperLive::hit_rect(WallpaperAction::Apply(index));
            assert_eq!(
                live.hit_test((x0 + x1) / 2.0, (y0 + y1) / 2.0),
                Some(WallpaperAction::Apply(index))
            );
            assert!(
                x0 > screen::COVER_X[index] && x1 <= screen::COVER_X[index] + screen::COVER_W,
                "第 {index} 张卡的命中区必须落在卡内"
            );
        }
        let (x0, y0, x1, y1) = WallpaperLive::hit_rect(WallpaperAction::Import);
        assert_eq!(
            live.hit_test((x0 + x1) / 2.0, (y0 + y1) / 2.0),
            Some(WallpaperAction::Import)
        );
        assert_eq!(live.hit_test(700.0, 500.0), None);
        // 没有当前壁纸时「停止」不响应。
        let (x0, y0, x1, y1) = WallpaperLive::hit_rect(WallpaperAction::Stop);
        assert_eq!(live.hit_test((x0 + x1) / 2.0, (y0 + y1) / 2.0), None);
        let mut applied = WallpaperLive::new();
        applied.sync(&mut port());
        applied.apply(1, &mut port());
        assert_eq!(
            applied.hit_test((x0 + x1) / 2.0, (y0 + y1) / 2.0),
            Some(WallpaperAction::Stop)
        );
    }

    #[test]
    fn apply_uses_injected_backend_and_reflects_state() {
        let mut backend = port();
        let mut live = WallpaperLive::new();
        live.sync(&mut backend);
        assert!(!live.engaged(), "仅同步素材库不应改变静态像素");
        live.apply(1, &mut backend);
        assert_eq!(backend.applied, vec!["video-1"]);
        assert_eq!(live.current().map(|item| item.id.as_str()), Some("video-1"));
        assert_eq!(live.snapshot().current_index, Some(1));
        let notice = live.notice().expect("成功提示");
        assert!(!notice.error);
        assert!(notice.text.contains("潮汐.mp4"));
        assert!(live.engaged());
    }

    #[test]
    fn applying_out_of_range_falls_back_to_first_asset() {
        let mut backend = port();
        let mut live = WallpaperLive::new();
        live.sync(&mut backend);
        live.apply(9, &mut backend);
        assert_eq!(backend.applied, vec!["image-1"]);
    }

    #[test]
    fn empty_library_reports_upstream_empty_state() {
        let mut backend = FakePort::default();
        let mut live = WallpaperLive::new();
        live.sync(&mut backend);
        live.apply(0, &mut backend);
        assert!(backend.applied.is_empty());
        let notice = live.notice().expect("空状态提示");
        assert!(notice.error);
        assert_eq!(notice.text, MSG_EMPTY_LIBRARY);
    }

    #[test]
    fn apply_failure_keeps_previous_wallpaper_and_shows_exact_message() {
        let mut backend = port();
        let mut live = WallpaperLive::new();
        live.sync(&mut backend);
        live.apply(0, &mut backend);
        let before = live.current().cloned();
        backend.fail_apply = Some("找不到 Lively 壁纸引擎，请先运行环境安装".to_string());
        live.apply(1, &mut backend);
        assert_eq!(live.current().cloned(), before);
        let notice = live.notice().expect("错误提示");
        assert!(notice.error);
        assert_eq!(notice.text, "找不到 Lively 壁纸引擎，请先运行环境安装");
    }

    #[test]
    fn stop_calls_backend_and_clears_current() {
        let mut backend = port();
        let mut live = WallpaperLive::new();
        live.sync(&mut backend);
        live.apply(0, &mut backend);
        live.stop(&mut backend);
        assert_eq!(backend.stopped, 1);
        assert!(live.current().is_none());
        let notice = live.notice().expect("停止提示");
        assert!(!notice.error);
        assert_eq!(notice.text, MSG_STOPPED);
    }

    #[test]
    fn import_updates_library_and_notice() {
        let mut backend = FakePort::default();
        backend.imported = vec![item("new-1", "新的壁纸.png", MediaKind::Image)];
        let mut live = WallpaperLive::new();
        live.set_picking();
        assert!(live.engaged());
        live.import_paths(&["C:/壁纸.png".to_string()], &mut backend);
        assert_eq!(backend.imports.len(), 1);
        assert_eq!(live.library_len(), 1);
        let notice = live.notice().expect("导入提示");
        assert!(!notice.error);
        assert_eq!(notice.text, "已导入 1 个文件");
    }

    #[test]
    fn cancelling_picker_returns_to_idle() {
        let mut live = WallpaperLive::new();
        live.set_picking();
        assert!(live.engaged());
        live.cancel_picking();
        assert!(!live.engaged());
        assert!(live.snapshot().is_idle());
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

    /// 返回差异包围盒（CSS 像素，右/下为外边界）。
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
        let (w, _) = (2000usize, 1250usize);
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
