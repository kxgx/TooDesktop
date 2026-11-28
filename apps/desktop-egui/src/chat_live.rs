//! 聊天屏的输入/流式/确认层（P8）。
//!
//! 静态底图仍是 [`crate::chat::draw`]（12 屏像素基线的 chat 屏，逐像素复刻）。本模块只在
//! **有输入/有对话/有确认**时，用 Skia 画笔在底图之上补画：
//!
//! - 输入框文字 + 光标 + 发送按钮激活态；
//! - 「TA 能做多少事」胶囊（非「只聊天」时）与三档菜单；
//! - 流式回复气泡（`AgentState::partial`）与最终消息（`AgentState::messages`）；
//! - 工具进度（「正在更换桌面壁纸…」/「已放到桌面」）、提示与错误；
//! - 「可以让我{label}吗？」确认卡片（好的/不要）。
//!
//! 约束：**空闲态零新像素**——`ChatLive::engaged()` 为 false 时主窗口仍调用
//! `screens::render_screen` 的静态屏，不挂 [`crate::skia_painter::live::SkiaHost::paint_with`]
//! 回调；单测 `idle_snapshot_draws_exactly_the_static_screen` 用 CPU 光栅逐字节守住这一点。
//! 输入态/对话态的变化像素数量在 `typing_changes_only_the_composer` 等用例里记录
//! （见 `docs/agent-service-report.md` §5）。
//!
//! 键盘：点击输入框聚焦后接管 `egui::Event::Text/Key/Paste`（不挂原生 TextEdit，
//! 避免在 Skia 屏上叠一层字体/布局不同的 egui 文本）。Enter 发送、Shift+Enter 换行、
//! Backspace/Delete/方向键/Home/End 编辑、Esc 失焦；中文输入法的提交文本走 `Event::Text`。

use egui::Color32;

use crate::chat::{self, c};
use crate::logic::agent_service::{
    self, AgentRole, AgentState, AgentStatus, CharacterPermission, MSG_NOT_READY,
};
use crate::pixels::{baseline, rect_px, HAIR};
use crate::skia_painter::fonts::Weight;
use crate::skia_painter::painter::{Corners, Painter, RectF};

// ---------------------------------------------------------------------------
// 几何（与 chat.rs 的绘制常数同一坐标系；1 CSS px = 1 点）
// ---------------------------------------------------------------------------

/// 对话面板内边（消息区左右）。
const PANEL_X0: f32 = 1165.2;
const PANEL_X1: f32 = 1583.0;
/// 配置横条下沿（消息区顶）。
const MESSAGES_TOP: f32 = 190.4;
/// 消息区底（合成器顶 898.1 之前）。
const MESSAGES_BOTTOM: f32 = 893.0;
/// 有确认卡片时的消息区底。
const MESSAGES_BOTTOM_CONFIRM: f32 = 786.0;
/// 气泡最大宽（参考图里两行气泡 304.5）。
const BUBBLE_MAX_W: f32 = 304.5;
/// 气泡内边距。
const BUBBLE_PAD_X: f32 = 14.0;
const BUBBLE_PAD_Y: f32 = 9.0;
/// 气泡行高 / 字号（与 chat.rs 消息一致）。
const BUBBLE_LINE_H: f32 = 23.1;
const BUBBLE_FONT: f32 = 14.0;
/// 气泡间距。
const BUBBLE_GAP: f32 = 6.0;
/// 助手头像 x / 气泡 x。
const AVATAR_X: f32 = 1178.8;
const ASSISTANT_X: f32 = 1218.8;
/// 用户气泡右缘。
const USER_RIGHT: f32 = 1571.2;

/// 合成器矩形（与 `chat::draw_composer` 完全一致；左/上/右/下）。
const COMPOSER: (f32, f32, f32, f32) = (1176.8, 898.1, 1571.2, 948.7);
/// 输入文字起点/行盒（DOM 实测 x=1191.6、baseline 由 912.9 行盒推出）。
const INPUT_X: f32 = 1191.6;
const INPUT_TOP: f32 = 912.9;
const INPUT_LINE_H: f32 = 21.0;
const INPUT_FONT: f32 = 14.0;
/// 输入文字最大宽（麦克风图标 1498.4 之前留 12px）。
const INPUT_MAX_W: f32 = 292.0;
/// 发送圆钮中心/半径（参考图实测）。
const SEND_CX: f32 = 1546.8;
const SEND_CY: f32 = 923.6;
const SEND_R: f32 = 18.0;

/// 权限胶囊矩形（与 `chat::draw_chat_header` 一致）。
const PERMISSION_RECT: (f32, f32, f32, f32) = (1404.6, 86.8, 1495.2, 114.8);
/// 权限菜单矩形。
const MENU_RECT: (f32, f32, f32, f32) = (1284.0, 120.0, 1500.0, 252.0);
/// 确认卡片矩形。
const CONFIRM_RECT: (f32, f32, f32, f32) = (1176.8, 792.0, 1571.2, 884.0);
/// 确认卡片按钮。
const CONFIRM_DENY: (f32, f32, f32, f32) = (1376.0, 840.0, 1436.0, 872.0);
const CONFIRM_ALLOW: (f32, f32, f32, f32) = (1448.0, 840.0, 1508.0, 872.0);
/// 页脚状态行基线（`baseline(870, 21, 12)`）与错误行。
const FOOTER_BASELINE: f32 = 878.0;
/// 错误行基线。
const ERROR_BASELINE: f32 = 852.0;

// ---------------------------------------------------------------------------
// 状态
// ---------------------------------------------------------------------------

/// 聊天屏需要画的快照（`Send + Sync`，每帧克隆进 Skia 回调）。
#[derive(Debug, Clone, PartialEq)]
pub struct ChatSnapshot {
    /// 输入框文字。
    pub input: String,
    /// 光标字节位置。
    pub caret: usize,
    /// 输入框是否聚焦。
    pub focused: bool,
    /// 光标是否处于可见半周期（闪烁）。
    pub caret_on: bool,
    /// 当前权限档。
    pub permission: CharacterPermission,
    /// 权限菜单是否展开。
    pub permission_menu: bool,
    /// 助手状态（未接 AgentRuntime 时 `None`）。
    pub agent: Option<AgentState>,
    /// 状态短句（`助手组件未就绪` / `本地助手组件已就绪`）。
    pub detail: String,
    /// 侧车组件是否可用。
    pub available: bool,
    /// 是否有可用模型。
    pub model_available: bool,
    /// 本机错误（组件不可用/确认回答失败等）。
    pub local_error: Option<String>,
}

/// 交互返回的动作（主窗口执行）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatAction {
    /// 发送一条消息。
    Send(String),
    /// 打断当前回答。
    Cancel,
    /// 回答确认卡片（好的/不要）。
    Confirm(bool),
    /// 切换「TA 能做多少事」。
    SetPermission(CharacterPermission),
}

/// 聊天页输入/确认层状态机。
#[derive(Debug, Clone)]
pub struct ChatLive {
    input: String,
    caret: usize,
    focused: bool,
    permission_menu: bool,
    permission: CharacterPermission,
    agent: Option<AgentState>,
    detail: String,
    available: bool,
    model_available: bool,
    local_error: Option<String>,
}

impl Default for ChatLive {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatLive {
    /// 新建（权限默认「只聊天」，与截图基线一致）。
    pub fn new() -> Self {
        Self {
            input: String::new(),
            caret: 0,
            focused: false,
            permission_menu: false,
            permission: CharacterPermission::Chat,
            agent: None,
            detail: MSG_NOT_READY.to_string(),
            available: false,
            model_available: false,
            local_error: None,
        }
    }

    /// 输入框文字（测试/诊断）。
    pub fn input(&self) -> &str {
        &self.input
    }

    /// 权限档。
    pub fn permission(&self) -> CharacterPermission {
        self.permission
    }

    /// 是否聚焦。
    pub fn focused(&self) -> bool {
        self.focused
    }

    /// 权限菜单是否展开。
    pub fn permission_menu_open(&self) -> bool {
        self.permission_menu
    }

    /// 用服务状态刷新（每帧调用）。
    pub fn sync(&mut self, status: &AgentStatus, state: &AgentState) {
        self.sync_agent(
            state,
            status.available,
            status.model_available,
            &status.detail,
        );
    }

    /// `sync` 的显式字段版本（单测不构造完整 `AgentStatus`）。
    pub fn sync_agent(
        &mut self,
        state: &AgentState,
        available: bool,
        model_available: bool,
        detail: &str,
    ) {
        self.detail = detail.to_string();
        self.available = available;
        self.model_available = model_available;
        self.permission = state.permission;
        self.agent = Some(state.clone());
        if state.confirm.is_some() {
            self.permission_menu = false;
        }
        if state.error.is_none() {
            self.local_error = None;
        }
    }

    /// 组件不可用/发送失败时由主窗口写入。
    pub fn set_local_error(&mut self, message: impl Into<String>) {
        self.local_error = Some(message.into());
    }

    /// 消息已交给服务：清空输入框，保持聚焦。
    pub fn accept_sent(&mut self) {
        self.input.clear();
        self.caret = 0;
        self.local_error = None;
        self.permission_menu = false;
    }

    /// 是否有任何非静态内容需要绘制。
    pub fn engaged(&self) -> bool {
        if self.focused
            || !self.input.is_empty()
            || self.permission_menu
            || self.local_error.is_some()
            || !self.available
            || self.permission != CharacterPermission::Chat
        {
            return true;
        }
        self.agent.as_ref().is_some_and(|state| {
            !state.messages.is_empty()
                || !state.partial.is_empty()
                || state.busy
                || state.confirm.is_some()
                || state.error.is_some()
                || state.notice.is_some()
                || state.tool_status.is_some()
        })
    }

    /// 是否需要持续重绘（光标闪烁/流式/等待确认）。
    pub fn needs_animation(&self) -> bool {
        if self.focused || self.permission_menu {
            return true;
        }
        self.agent
            .as_ref()
            .is_some_and(|state| state.busy || state.confirm.is_some() || !state.partial.is_empty())
    }

    /// 取本帧快照。
    pub fn snapshot(&self, caret_on: bool) -> ChatSnapshot {
        ChatSnapshot {
            input: self.input.clone(),
            caret: self.caret,
            focused: self.focused,
            caret_on,
            permission: self.permission,
            permission_menu: self.permission_menu,
            agent: self.agent.clone(),
            detail: self.detail.clone(),
            available: self.available,
            model_available: self.model_available,
            local_error: self.local_error.clone(),
        }
    }

    // -- 文本编辑 --------------------------------------------------------

    fn insert(&mut self, text: &str) {
        let filtered: String = text
            .chars()
            .filter(|ch| *ch == '\n' || !ch.is_control())
            .collect();
        if filtered.is_empty() {
            return;
        }
        self.caret = clamp_boundary(&self.input, self.caret);
        self.input.insert_str(self.caret, &filtered);
        self.caret += filtered.len();
    }

    fn backspace(&mut self) {
        if self.caret == 0 {
            return;
        }
        let prev = self.input[..self.caret]
            .char_indices()
            .last()
            .map(|(index, _)| index)
            .unwrap_or(0);
        self.input.replace_range(prev..self.caret, "");
        self.caret = prev;
    }

    fn delete(&mut self) {
        if self.caret >= self.input.len() {
            return;
        }
        let next = self.input[self.caret..]
            .char_indices()
            .nth(1)
            .map(|(index, _)| self.caret + index)
            .unwrap_or(self.input.len());
        self.input.replace_range(self.caret..next, "");
    }

    fn move_left(&mut self) {
        if let Some((index, _)) = self.input[..self.caret.min(self.input.len())]
            .char_indices()
            .last()
        {
            self.caret = index;
        }
    }

    fn move_right(&mut self) {
        if let Some((offset, ch)) = self.input[self.caret.min(self.input.len())..]
            .char_indices()
            .next()
        {
            self.caret = self.caret + offset + ch.len_utf8();
        }
    }

    // -- 命中/键盘 -------------------------------------------------------

    /// 注册不可见命中区并处理键盘，返回本帧动作。
    ///
    /// 只在当前屏是 `chat` 时由主窗口调用；不绘制任何 egui 图形（绘制全部由 Skia 完成）。
    pub fn interact(&mut self, ui: &egui::Ui, screen_id: &str) -> Option<ChatAction> {
        if screen_id != "chat" {
            if self.focused || self.permission_menu {
                self.focused = false;
                self.permission_menu = false;
            }
            return None;
        }
        let origin = ui.ctx().content_rect().min;
        let to_egui = |rect: RectF| {
            egui::Rect::from_min_max(
                origin + egui::vec2(rect.x, rect.y),
                origin + egui::vec2(rect.right(), rect.bottom()),
            )
        };
        let mut action = None;
        let mut hit = false;

        // 合成器：聚焦。
        let composer = ui.interact(
            to_egui(area(COMPOSER)),
            ui.scope_id().with("too-chat-composer"),
            egui::Sense::click(),
        );
        if composer.clicked() {
            hit = true;
            self.focused = true;
        }

        // 发送/打断圆钮。
        let send_rect = RectF::ltrb(
            SEND_CX - SEND_R,
            SEND_CY - SEND_R,
            SEND_CX + SEND_R,
            SEND_CY + SEND_R,
        );
        let send = ui.interact(
            to_egui(send_rect),
            ui.scope_id().with("too-chat-send"),
            egui::Sense::click(),
        );
        if send.clicked() {
            hit = true;
            let busy = self.agent.as_ref().is_some_and(|state| state.busy);
            if busy {
                action = Some(ChatAction::Cancel);
            } else {
                let text = self.input.trim().to_string();
                if !text.is_empty() {
                    action = Some(ChatAction::Send(text));
                }
            }
        }

        // 权限胶囊与菜单。
        let pill = ui.interact(
            to_egui(area(PERMISSION_RECT)),
            ui.scope_id().with("too-chat-permission"),
            egui::Sense::click(),
        );
        if pill.clicked() {
            hit = true;
            self.permission_menu = !self.permission_menu;
        }
        if self.permission_menu {
            let menu = ui.interact(
                to_egui(area(MENU_RECT)),
                ui.scope_id().with("too-chat-permission-menu"),
                egui::Sense::hover(),
            );
            hit |= menu.contains_pointer();
            for (index, (permission, _, _)) in agent_service::PERMISSION_TEXT.iter().enumerate() {
                let top = MENU_RECT.1 + 6.0 + 40.0 * index as f32;
                let row = RectF::ltrb(MENU_RECT.0 + 6.0, top, MENU_RECT.2 - 6.0, top + 38.0);
                let response = ui.interact(
                    to_egui(row),
                    ui.scope_id()
                        .with(("too-chat-permission-row", *permission as u8)),
                    egui::Sense::click(),
                );
                if response.clicked() {
                    hit = true;
                    self.permission_menu = false;
                    action = Some(ChatAction::SetPermission(*permission));
                }
            }
        }

        // 确认卡片按钮。
        let confirm = self.agent.as_ref().and_then(|state| state.confirm.clone());
        if confirm.is_some() {
            for (rect, allow, tag) in [
                (area(CONFIRM_DENY), false, "too-chat-confirm-deny"),
                (area(CONFIRM_ALLOW), true, "too-chat-confirm-allow"),
            ] {
                let response =
                    ui.interact(to_egui(rect), ui.scope_id().with(tag), egui::Sense::click());
                if response.clicked() {
                    hit = true;
                    action = Some(ChatAction::Confirm(allow));
                }
            }
        }

        // 键盘（聚焦时接管）。
        if self.focused {
            if let Some(keyboard) = self.keyboard(ui) {
                action = Some(keyboard);
            }
        }

        // 点空白处失焦（不吞掉其它命中）。
        if !hit && ui.input(|input| input.pointer.any_click()) {
            self.focused = false;
            self.permission_menu = false;
        }
        action
    }

    fn keyboard(&mut self, ui: &egui::Ui) -> Option<ChatAction> {
        let events = ui.ctx().input(|input| input.events.clone());
        for event in events {
            match event {
                egui::Event::Text(text) => self.insert(&text),
                egui::Event::Paste(text) => self.insert(&text),
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => match key {
                    egui::Key::Enter => {
                        if modifiers.shift {
                            self.insert("\n");
                        } else {
                            let text = self.input.trim().to_string();
                            if !text.is_empty() {
                                return Some(ChatAction::Send(text));
                            }
                        }
                    }
                    egui::Key::Backspace => self.backspace(),
                    egui::Key::Delete => self.delete(),
                    egui::Key::ArrowLeft => self.move_left(),
                    egui::Key::ArrowRight => self.move_right(),
                    egui::Key::Home => self.caret = 0,
                    egui::Key::End => self.caret = self.input.len(),
                    egui::Key::Escape => {
                        self.focused = false;
                        self.permission_menu = false;
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        None
    }
}

// ---------------------------------------------------------------------------
// 绘制
// ---------------------------------------------------------------------------

/// 把静态聊天屏 + 动态层画进整窗（Skia 绝对 CSS 坐标）。
pub fn draw(p: &mut Painter, snapshot: &ChatSnapshot) {
    // 静态基线：与 `--skia-screen chat` 完全同一份绘制。
    chat::draw(p);
    let state = snapshot.agent.as_ref();

    // 组件不可用：配置横条改成「助手组件未就绪」，不挡住聊天输入（发送时再报一次）。
    if !snapshot.available {
        draw_setup_not_ready(p, &snapshot.detail);
    }

    // 对话区：只在真有对话/流式/错误时覆盖静态示例消息。
    let has_conversation = state.is_some_and(|state| {
        !state.messages.is_empty()
            || !state.partial.is_empty()
            || state.error.is_some()
            || state.tool_status.is_some()
            || state.notice.is_some()
            || state.confirm.is_some()
    });
    if has_conversation {
        draw_conversation(p, snapshot, state.expect("has_conversation 蕴含 Some"));
    }

    // 「TA 能做多少事」胶囊/菜单。
    if snapshot.permission != CharacterPermission::Chat {
        draw_permission_pill(p, snapshot.permission);
    }
    if snapshot.permission_menu {
        draw_permission_menu(p, snapshot.permission);
    }

    // 确认卡片。
    if let Some(confirm) = state.and_then(|state| state.confirm.as_ref()) {
        draw_confirm(p, confirm);
    }

    // 输入框文字/光标/发送按钮态（回答中即使输入框失焦也要显示可打断的方钮）。
    let busy = state.is_some_and(|state| state.busy);
    if snapshot.focused || !snapshot.input.is_empty() || busy {
        draw_input(p, snapshot);
    }
}

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::from_egui(rect_px(x0, y0, x1, y1))
}

/// 常量矩形（左/上/右/下）→ 吸附后的 `RectF`。
fn area(bounds: (f32, f32, f32, f32)) -> RectF {
    let (x0, y0, x1, y1) = bounds;
    rect(x0, y0, x1, y1)
}

fn hair_h(p: &mut Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    p.fill_rect(rect(x0, y, x1, y + HAIR), color);
}

fn icon(p: &mut Painter, name: &str, x: f32, y: f32, size: f32, color: Color32) {
    p.icon(name, x, y, size, color);
}

fn draw_setup_not_ready(p: &mut Painter, detail: &str) {
    p.fill_rect(rect(1164.8, 141.6, 1583.2, 190.4), c::ACCENT_WASH);
    p.text(
        1178.8,
        baseline(156.6, 16.8, 12.0),
        detail,
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    p.text(
        1310.8,
        baseline(156.6, 16.8, 12.0),
        "请使用完整版本或运行 agent:prepare",
        12.0,
        Weight::Regular,
        c::ACCENT_TEXT,
    );
    hair_h(p, 1164.8, 1583.2, 189.6, c::ACCENT_LINE);
}

fn draw_conversation(p: &mut Painter, snapshot: &ChatSnapshot, state: &AgentState) {
    let bottom = if state.confirm.is_some() {
        MESSAGES_BOTTOM_CONFIRM
    } else if state.error.is_some() || snapshot.local_error.is_some() {
        ERROR_BASELINE - 18.0
    } else if state.tool_status.is_some() || state.notice.is_some() {
        FOOTER_BASELINE - 18.0
    } else {
        MESSAGES_BOTTOM
    };
    // 覆盖静态示例消息（面板底）。
    p.fill_rect(
        rect(PANEL_X0, MESSAGES_TOP + 1.6, PANEL_X1, MESSAGES_BOTTOM),
        c::PANEL,
    );

    let bubbles = layout_bubbles(p, state);
    let available = (bottom - MESSAGES_TOP - 8.0).max(0.0);
    let mut start = bubbles.len();
    let mut total = 0.0;
    while start > 0 {
        let height = bubbles[start - 1].height + BUBBLE_GAP;
        if total + height > available && start < bubbles.len() {
            break;
        }
        total += height;
        start -= 1;
    }
    let mut y = (bottom - total + BUBBLE_GAP).max(MESSAGES_TOP + 8.0);
    for bubble in &bubbles[start..] {
        draw_bubble(p, bubble, y, state.partial.is_empty() || !bubble.partial);
        y += bubble.height + BUBBLE_GAP;
    }

    // 页脚：错误 > 工具状态 > 提示。
    if state.confirm.is_none() {
        if let Some(error) = state.error.as_deref().or(snapshot.local_error.as_deref()) {
            let line = truncate_to_width(p, error, 360.0, 12.0);
            p.text(
                1182.8,
                ERROR_BASELINE,
                &line,
                12.0,
                Weight::Regular,
                c::WARNING,
            );
        }
        if let Some(status) = state.tool_status.as_deref() {
            let color = if status.starts_with('已') {
                c::GENERATION_SUCCESS
            } else {
                c::ACCENT_TEXT
            };
            let line = truncate_to_width(p, status, 380.0, 12.0);
            p.text(1182.8, FOOTER_BASELINE, &line, 12.0, Weight::Regular, color);
        } else if let Some(notice) = state.notice.as_deref() {
            let line = truncate_to_width(p, notice, 380.0, 12.0);
            p.text(
                1182.8,
                FOOTER_BASELINE,
                &line,
                12.0,
                Weight::Regular,
                c::TEXT_MUTED,
            );
        }
    }
}

struct LiveBubble {
    user: bool,
    lines: Vec<String>,
    width: f32,
    height: f32,
    partial: bool,
}

fn layout_bubbles(p: &Painter, state: &AgentState) -> Vec<LiveBubble> {
    let mut bubbles = Vec::new();
    for message in &state.messages {
        bubbles.push(make_bubble(
            p,
            message.role == AgentRole::User,
            &message.text,
            false,
        ));
    }
    if !state.partial.is_empty() {
        // 上游流式时隐藏还没到齐的表情标记（`character-prompt.ts` 的 withoutPartialTag）。
        let partial = crate::logic::chat::without_partial_tag(&state.partial);
        bubbles.push(make_bubble(p, false, &partial, true));
    }
    bubbles
}

fn make_bubble(p: &Painter, user: bool, text: &str, partial: bool) -> LiveBubble {
    let max_text = BUBBLE_MAX_W - BUBBLE_PAD_X * 2.0;
    let lines = wrap_text(p, text, max_text, BUBBLE_FONT);
    let measured = lines
        .iter()
        .map(|line| p.measure(line, BUBBLE_FONT, Weight::Regular))
        .fold(0.0f32, f32::max);
    let width = (measured + BUBBLE_PAD_X * 2.0)
        .max(60.0)
        .min(BUBBLE_MAX_W + 0.5);
    let height = lines.len() as f32 * BUBBLE_LINE_H + BUBBLE_PAD_Y * 2.0;
    LiveBubble {
        user,
        lines,
        width,
        height,
        partial,
    }
}

fn draw_bubble(p: &mut Painter, bubble: &LiveBubble, y: f32, show_caret: bool) {
    let (x, fill, text_color) = if bubble.user {
        (USER_RIGHT - bubble.width, c::PRIMARY_BG, c::PRIMARY_TEXT)
    } else {
        (ASSISTANT_X, c::FIELD, c::TEXT)
    };
    if !bubble.user {
        chat::avatar(p, AVATAR_X, y);
    }
    p.fill_rrect(
        rect(x, y, x + bubble.width, y + bubble.height),
        Corners::all(12.0),
        fill,
    );
    for (index, line) in bubble.lines.iter().enumerate() {
        p.text(
            x + BUBBLE_PAD_X,
            baseline(
                y + BUBBLE_PAD_Y + BUBBLE_LINE_H * index as f32,
                BUBBLE_LINE_H,
                BUBBLE_FONT,
            ),
            line,
            BUBBLE_FONT,
            Weight::Regular,
            text_color,
        );
    }
    if bubble.partial && show_caret {
        let line = bubble.lines.last().map(String::as_str).unwrap_or("");
        let caret_x = x + BUBBLE_PAD_X + p.measure(line, BUBBLE_FONT, Weight::Regular) + 1.0;
        let line_y =
            y + BUBBLE_PAD_Y + BUBBLE_LINE_H * (bubble.lines.len().saturating_sub(1)) as f32;
        p.fill_rect(
            RectF::ltrb(caret_x, line_y + 4.0, caret_x + 0.8, line_y + 20.0),
            c::TEXT,
        );
    }
}

fn draw_permission_pill(p: &mut Painter, permission: CharacterPermission) {
    let (x0, y0, x1, y1) = PERMISSION_RECT;
    // 覆盖基线「只聊天」胶囊底，再按当前档位重画。
    p.fill_rect(rect(x0, y0, x1, y1), c::PANEL);
    p.stroke_rrect(
        rect(x0, y0, x1, y1),
        Corners::capsule(rect(x0, y0, x1, y1)),
        HAIR,
        c::LINE_STRONG,
    );
    icon(p, "MessageCircle", 1415.4, 94.3, 13.0, c::ACCENT_TEXT);
    p.text(
        1432.4,
        baseline(91.8, 18.0, 12.0),
        agent_service::permission_name(permission),
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    icon(p, "ChevronDown", 1472.4, 94.8, 12.0, c::TEXT_MUTED);
}

fn draw_permission_menu(p: &mut Painter, current: CharacterPermission) {
    let (x0, y0, x1, _) = MENU_RECT;
    p.fill_rrect(area(MENU_RECT), Corners::all(12.0), c::PANEL);
    p.stroke_rrect(area(MENU_RECT), Corners::all(12.0), HAIR, c::LINE_STRONG);
    p.text(
        x0 + 14.0,
        baseline(y0 + 9.0, 18.0, 12.0),
        "TA 能做多少事",
        12.0,
        Weight::Medium,
        c::TEXT_MUTED,
    );
    for (index, (permission, name, hint)) in agent_service::PERMISSION_TEXT.iter().enumerate() {
        let top = y0 + 30.0 + 40.0 * index as f32;
        let row = RectF::ltrb(x0 + 6.0, top, x1 - 6.0, top + 38.0);
        if *permission == current {
            p.fill_rrect(row, Corners::all(8.0), c::HOVER);
        }
        p.text(
            row.x + 10.0,
            baseline(top + 5.0, 18.0, 13.0),
            name,
            13.0,
            Weight::Medium,
            if *permission == current {
                c::TEXT
            } else {
                c::TEXT_SECONDARY
            },
        );
        p.text(
            row.x + 10.0,
            baseline(top + 21.0, 16.0, 11.0),
            hint,
            11.0,
            Weight::Regular,
            c::TEXT_MUTED,
        );
    }
}

fn draw_confirm(p: &mut Painter, confirm: &agent_service::PendingConfirm) {
    let (x0, y0, x1, y1) = CONFIRM_RECT;
    p.fill_rrect(rect(x0, y0, x1, y1), Corners::all(14.0), c::ACCENT_WASH);
    p.stroke_rrect(
        rect(x0, y0, x1, y1),
        Corners::all(14.0),
        HAIR,
        c::ACCENT_LINE,
    );
    icon(p, "CircleHelp", x0 + 14.0, y0 + 14.0, 16.0, c::ACCENT_TEXT);
    p.text(
        x0 + 38.0,
        baseline(y0 + 11.0, 20.0, 13.0),
        &agent_service::confirm_question(&confirm.label),
        13.0,
        Weight::SemiBold,
        c::TEXT,
    );
    let summary = truncate_to_width(p, &confirm.summary, 300.0, 11.0);
    p.text(
        x0 + 38.0,
        baseline(y0 + 29.0, 17.0, 11.0),
        &summary,
        11.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    // 不要 / 好的（`tuling-permission.tsx:66-67`）。
    p.fill_rrect(
        area(CONFIRM_DENY),
        Corners::capsule(area(CONFIRM_DENY)),
        c::FIELD,
    );
    p.stroke_rrect(
        area(CONFIRM_DENY),
        Corners::capsule(area(CONFIRM_DENY)),
        HAIR,
        c::LINE_STRONG,
    );
    p.text(
        CONFIRM_DENY.0 + 14.0,
        baseline(CONFIRM_DENY.1 + 8.0, 16.0, 12.0),
        "不要",
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );
    p.fill_rrect(
        area(CONFIRM_ALLOW),
        Corners::capsule(area(CONFIRM_ALLOW)),
        c::PRIMARY_BG,
    );
    p.text(
        CONFIRM_ALLOW.0 + 14.0,
        baseline(CONFIRM_ALLOW.1 + 8.0, 16.0, 12.0),
        "好的",
        12.0,
        Weight::Medium,
        c::PRIMARY_TEXT,
    );
}

fn draw_input(p: &mut Painter, snapshot: &ChatSnapshot) {
    // 覆盖 placeholder 区域。
    p.fill_rect(rect(1180.6, 900.9, 1494.0, 945.9), c::CANVAS);

    let (visible, caret_offset) = visible_input(p, &snapshot.input, snapshot.caret, INPUT_MAX_W);
    if visible.is_empty() {
        p.text(
            INPUT_X,
            baseline(INPUT_TOP, INPUT_LINE_H, INPUT_FONT),
            chat::T_PLACEHOLDER,
            INPUT_FONT,
            Weight::Regular,
            c::PLACEHOLDER,
        );
    } else {
        p.text(
            INPUT_X,
            baseline(INPUT_TOP, INPUT_LINE_H, INPUT_FONT),
            &visible,
            INPUT_FONT,
            Weight::Regular,
            c::TEXT,
        );
    }
    if snapshot.focused && snapshot.caret_on {
        let x = INPUT_X + caret_offset;
        p.fill_rect(
            RectF::ltrb(x, INPUT_TOP + 2.6, x + 0.8, INPUT_TOP + 17.4),
            c::TEXT,
        );
    }

    // 发送按钮：有内容 / 正在回答时从 38% 底变成可用态。
    let busy = snapshot.agent.as_ref().is_some_and(|state| state.busy);
    let ready = busy || !snapshot.input.trim().is_empty();
    if ready {
        p.fill_circle(SEND_CX, SEND_CY, SEND_R, c::PRIMARY_BG);
        if busy {
            icon(p, "Square", 1540.8, 917.6, 12.0, c::PRIMARY_TEXT);
        } else {
            icon(p, "ArrowUp", 1538.4, 915.9, 16.0, c::PRIMARY_TEXT);
        }
    }
}

/// 输入框可见文本与光标偏移（超出宽度时以光标为中心裁剪）。
fn visible_input(p: &Painter, input: &str, caret: usize, max_width: f32) -> (String, f32) {
    let flat: String = input
        .chars()
        .map(|ch| if ch == '\n' { ' ' } else { ch })
        .collect();
    let chars: Vec<char> = flat.chars().collect();
    let caret_index = flat
        .char_indices()
        .take_while(|(index, _)| *index < caret.min(input.len()))
        .count()
        .min(chars.len());
    let widths: Vec<f32> = chars
        .iter()
        .map(|ch| p.measure(&ch.to_string(), INPUT_FONT, Weight::Regular))
        .collect();
    let total: f32 = widths.iter().sum();
    if total <= max_width {
        let offset: f32 = widths[..caret_index].iter().sum();
        return (flat, offset);
    }
    let mut begin = caret_index;
    let mut width = 0.0;
    while begin > 0 {
        let next = widths[begin - 1];
        if width + next > max_width - 8.0 {
            break;
        }
        width += next;
        begin -= 1;
    }
    let mut end = caret_index;
    while end < chars.len() {
        let next = widths[end];
        if width + next > max_width {
            break;
        }
        width += next;
        end += 1;
    }
    let visible: String = chars[begin..end].iter().collect();
    let offset: f32 = widths[begin..caret_index].iter().sum();
    (visible, offset)
}

fn wrap_text(p: &Painter, text: &str, max_width: f32, size: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        if paragraph.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut line = String::new();
        let mut width = 0.0;
        for ch in paragraph.chars() {
            let advance = p.measure(&ch.to_string(), size, Weight::Regular);
            if !line.is_empty() && width + advance > max_width {
                lines.push(std::mem::take(&mut line));
                width = 0.0;
            }
            line.push(ch);
            width += advance;
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn truncate_to_width(p: &Painter, text: &str, max_width: f32, size: f32) -> String {
    let mut out = String::new();
    let mut width = 0.0;
    let total = text.chars().count();
    for ch in text.chars() {
        let advance = p.measure(&ch.to_string(), size, Weight::Regular);
        if width + advance > max_width && !out.is_empty() {
            out.push('…');
            return out;
        }
        out.push(ch);
        width += advance;
    }
    if out.chars().count() < total {
        out.push('…');
    }
    out
}

fn clamp_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

// ---------------------------------------------------------------------------
// 测试：像素守卫 + 输入编辑
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::agent_service::{AgentMessage, AgentPhase};

    fn fake_state() -> AgentState {
        AgentState {
            messages: vec![
                AgentMessage {
                    id: "u1".into(),
                    role: AgentRole::User,
                    text: "帮我换个壁纸".into(),
                },
                AgentMessage {
                    id: "a1".into(),
                    role: AgentRole::Assistant,
                    text: "好呀，已经换好啦。".into(),
                },
            ],
            partial: String::new(),
            phase: AgentPhase::Idle,
            busy: false,
            error: None,
            notice: None,
            tool_status: Some("已放到桌面".into()),
            confirm: None,
            permission: CharacterPermission::Confirm,
            model_available: true,
        }
    }

    fn raster(render: impl Fn(&mut Painter)) -> (usize, usize, Vec<u8>) {
        let (w, h) = (2000, 1250);
        let mut surface = skia_safe::surfaces::raster_n32_premul((w, h)).expect("CPU 画布");
        {
            let canvas = surface.canvas();
            let mut painter = Painter::new(canvas, 1.25);
            render(&mut painter);
        }
        let image = surface.image_snapshot();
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
        (w as usize, h as usize, pixels)
    }

    fn diff_bbox(
        a: &[u8],
        b: &[u8],
        w: usize,
        h: usize,
    ) -> Option<(usize, usize, usize, usize, usize)> {
        let mut count = 0;
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                if a[i..i + 4] != b[i..i + 4] {
                    count += 1;
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
            }
        }
        (count > 0).then_some((count, x0, y0, x1, y1))
    }

    #[test]
    fn idle_snapshot_draws_exactly_the_static_screen() {
        // 组件可用、无输入、无对话：engaged=false → 主窗口走静态屏；即使误用动态绘制，
        // 快照也必须与静态屏逐字节相同。
        let mut live = ChatLive::new();
        live.sync_agent(
            &AgentState::new(CharacterPermission::Chat, false),
            true,
            false,
            "本地助手组件已就绪",
        );
        assert!(!live.engaged(), "空闲态不得绘制新像素");
        let snapshot = live.snapshot(false);
        let (w, h, base) = raster(|p| chat::draw(p));
        let (_, _, live_pixels) = raster(|p| draw(p, &snapshot));
        assert_eq!(
            diff_bbox(&base, &live_pixels, w, h),
            None,
            "空闲态动态层与静态屏逐字节相同"
        );
    }

    #[test]
    fn typing_changes_only_the_composer() {
        let mut live = ChatLive::new();
        live.sync_agent(
            &AgentState::new(CharacterPermission::Chat, false),
            true,
            false,
            "本地助手组件已就绪",
        );
        live.interact_for_tests_type("你好");
        assert!(live.engaged());
        let snapshot = live.snapshot(false);
        let (w, h, base) = raster(|p| chat::draw(p));
        let (_, _, typed) = raster(|p| draw(p, &snapshot));
        let (count, x0, y0, x1, y1) = diff_bbox(&base, &typed, w, h).expect("输入必有像素变化");
        eprintln!("输入态变化像素：{count}，bbox=({x0},{y0})-({x1},{y1})");
        assert!(count > 0);
        // 只允许动合成器区域（2×DPI 坐标：1160..1590 CSS → 1450..1988 设备像素）。
        assert!(x0 >= 1450 && x1 <= 1990, "输入变化越界: {x0}..{x1}");
        assert!(y0 >= 1115 && y1 <= 1190, "输入变化越界: {y0}..{y1}");
    }

    #[test]
    fn conversation_and_permission_stay_inside_chat_panel() {
        let mut live = ChatLive::new();
        let mut state = fake_state();
        state.permission = CharacterPermission::Confirm;
        live.sync_agent(&state, true, true, "本地助手组件已就绪");
        let snapshot = live.snapshot(false);
        let (w, h, base) = raster(|p| chat::draw(p));
        let (_, _, live_pixels) = raster(|p| draw(p, &snapshot));
        let (count, x0, y0, x1, y1) =
            diff_bbox(&base, &live_pixels, w, h).expect("对话态必须有变化");
        eprintln!("对话/权限态变化像素：{count}，bbox=({x0},{y0})-({x1},{y1})");
        assert!(count > 0);
        // 1164..1584 CSS → 1455..1980 设备；权限胶囊从 86.8 CSS → 108 设备起。
        assert!(x0 >= 1450 && x1 <= 1984, "对话变化越界: {x0}..{x1}");
        assert!(y0 >= 100 && y1 <= 1125, "对话变化越界: {y0}..{y1}");
    }

    #[test]
    fn not_ready_replaces_setup_bar_only() {
        let live = ChatLive::new();
        assert!(live.engaged(), "组件缺失时状态可见");
        let snapshot = live.snapshot(false);
        let (w, h, base) = raster(|p| chat::draw(p));
        let (_, _, live_pixels) = raster(|p| draw(p, &snapshot));
        let (count, x0, y0, x1, y1) =
            diff_bbox(&base, &live_pixels, w, h).expect("状态横条必须有变化");
        eprintln!("组件缺失态变化像素：{count}，bbox=({x0},{y0})-({x1},{y1})");
        assert!(count > 0);
        assert!(y0 >= 170 && y1 <= 245, "只允许改配置横条: {y0}..{y1}");
        assert!(x0 >= 1450 && x1 <= 1984);
    }

    #[test]
    fn keyboard_editing_and_send() {
        let mut live = ChatLive::new();
        live.focused = true;
        live.insert("你");
        live.insert("好");
        assert_eq!(live.input(), "你好");
        live.move_left();
        live.insert("！");
        assert_eq!(live.input(), "你！好");
        live.backspace();
        assert_eq!(live.input(), "你好");
        live.delete();
        assert_eq!(live.input(), "你");
        live.caret = live.input.len();
        live.insert("\n");
        assert_eq!(live.input(), "你\n");
        assert!(live.caret <= live.input.len());
    }

    #[test]
    fn visible_input_keeps_caret_inside_box() {
        let mut surface = skia_safe::surfaces::raster_n32_premul((2000, 1250)).expect("CPU 画布");
        let canvas = surface.canvas();
        let painter = Painter::new(canvas, 1.25);
        let text = "很长的消息".repeat(80);
        let (visible, offset) = visible_input(&painter, &text, text.len(), INPUT_MAX_W);
        assert!(!visible.is_empty());
        assert!(offset <= INPUT_MAX_W + 1.0, "光标越界：{offset}");
        assert!(visible.chars().count() < text.chars().count());
        assert!(visible.chars().last().is_some());
    }

    #[test]
    fn permission_texts_are_upstream() {
        assert_eq!(
            agent_service::permission_name(CharacterPermission::Confirm),
            "每次先问我"
        );
        assert_eq!(
            agent_service::permission_name(CharacterPermission::Full),
            "放手做"
        );
        assert_eq!(
            agent_service::confirm_question("更换桌面壁纸"),
            "可以让我更换桌面壁纸吗？"
        );
    }

    impl ChatLive {
        fn interact_for_tests_type(&mut self, text: &str) {
            self.focused = true;
            self.insert(text);
        }
    }
}
