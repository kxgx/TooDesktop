//! 安装器页面：与主程序同源的主题令牌 + Skia 画笔离屏/窗口共用同一份绘制。
//!
//! - `layout()` 纯计算命中区（单测可验证），窗口输入与绘制都只用它；
//! - `draw_page()` 的坐标/颜色全部来自 `docs/theme.json` 的深色令牌；
//! - `render_setup_shots()` 用 `SkiaGpu` 离屏渲染 760×520 @1.25 DPI（950×650）
//!   的每页 PNG，作为 `--setup-shot` 与风格证据。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use egui::Color32;
use too_desktop_egui::skia_painter::fonts::Weight;
use too_desktop_egui::skia_painter::painter::{Corners, Painter, RectF};

use crate::args::SetupShot;
use crate::install::InstallStage;
use crate::theme_embed::{self, FIELD_HOVER, LINE_STRONG, PRIMARY_INK};

/// 原版 `resources/branding/icon-256.png`（与主程序 exe/窗口图标同源）。
pub const BRAND_ICON_256_PNG: &[u8] = include_bytes!("../../../resources/branding/icon-256.png");

/// 窗口/页面 header 图标：解码原版 256×256 PNG 为 egui RGBA（未预乘）。
pub fn viewport_icon() -> egui::IconData {
    static ICON: OnceLock<egui::IconData> = OnceLock::new();
    ICON.get_or_init(|| {
        let image =
            image::load_from_memory(BRAND_ICON_256_PNG).expect("内嵌 icon-256.png 必须可解码");
        let rgba = image.to_rgba8();
        let (width, height) = rgba.dimensions();
        egui::IconData {
            rgba: rgba.into_raw(),
            width,
            height,
        }
    })
    .clone()
}

pub const WIDTH: f32 = 760.0;
pub const HEIGHT: f32 = 520.0;
/// `--setup-shot` 的 DPI（与主程序 125% 参考图一致）。
pub const SHOT_DPI: f32 = 1.25;
const MARGIN: f32 = 24.0;
const CARD_TOP: f32 = 76.0;
const CARD_H: f32 = 360.0;
const CONTENT_X: f32 = 216.0;
const CONTENT_RIGHT: f32 = 712.0;
const CONTENT_W: f32 = CONTENT_RIGHT - CONTENT_X;
const FOOTER_Y: f32 = 456.0;
const FOOTER_H: f32 = 36.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Welcome,
    Path,
    Options,
    Progress,
    Done,
}

impl Page {
    pub const ALL: [Page; 5] = [
        Page::Welcome,
        Page::Path,
        Page::Options,
        Page::Progress,
        Page::Done,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Page::Welcome => "welcome",
            Page::Path => "path",
            Page::Options => "options",
            Page::Progress => "progress",
            Page::Done => "done",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Page::Welcome => "欢迎",
            Page::Path => "安装位置",
            Page::Options => "安装选项",
            Page::Progress => "正在安装",
            Page::Done => "完成",
        }
    }

    fn index(self) -> usize {
        match self {
            Page::Welcome => 0,
            Page::Path => 1,
            Page::Options => 2,
            Page::Progress => 3,
            Page::Done => 4,
        }
    }

    pub fn from_shot(page: crate::args::ShotPage) -> Self {
        match page {
            crate::args::ShotPage::Welcome => Page::Welcome,
            crate::args::ShotPage::Path => Page::Path,
            crate::args::ShotPage::Options => Page::Options,
            crate::args::ShotPage::Progress => Page::Progress,
            crate::args::ShotPage::Done => Page::Done,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Cancel,
    Continue,
    Back,
    Browse,
    Install,
    Retry,
    Finish,
    OpenFolder,
    FocusPath,
    ToggleDesktop,
    ToggleStartMenu,
    ToggleLaunch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Danger,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ButtonLayout {
    pub rect: RectF,
    pub label: &'static str,
    pub action: Action,
    pub kind: ButtonKind,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CheckboxLayout {
    pub rect: RectF,
    pub action: Action,
    pub checked: bool,
    pub label: &'static str,
    pub hint: &'static str,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    pub card: RectF,
    pub buttons: Vec<ButtonLayout>,
    pub input: Option<RectF>,
    pub browse: Option<RectF>,
    pub checkboxes: Vec<CheckboxLayout>,
    pub hits: Vec<(RectF, Action)>,
}

impl Layout {
    pub fn hit_test(&self, x: f32, y: f32) -> Option<Action> {
        self.hits
            .iter()
            .rev()
            .find(|(rect, _)| point_in(*rect, x, y))
            .map(|(_, action)| *action)
    }
}

fn point_in(rect: RectF, x: f32, y: f32) -> bool {
    x >= rect.x && x <= rect.right() && y >= rect.y && y <= rect.bottom()
}

/// 主题令牌 → 页面颜色（深色 `colors.dark`，与主程序一致）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub background: Color32,
    pub panel: Color32,
    pub field: Color32,
    pub hover: Color32,
    pub text: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub line: Color32,
    pub line_strong: Color32,
    pub primary: Color32,
    pub primary_hover: Color32,
    pub primary_ink: Color32,
    pub accent: Color32,
    pub accent_wash: Color32,
    pub info: Color32,
    pub danger: Color32,
    pub success: Color32,
    pub warning: Color32,
}

impl Palette {
    pub fn from_theme(theme: &too_desktop_egui::theme::Theme) -> Self {
        let c = &theme.colors;
        Self {
            background: c.background.to_egui(),
            panel: c.surface.to_egui(),
            field: c.surface_alt.to_egui(),
            hover: FIELD_HOVER,
            text: c.text_primary.to_egui(),
            text_secondary: c.text_secondary.to_egui(),
            text_muted: c.text_muted.to_egui(),
            line: c.border.to_egui(),
            line_strong: LINE_STRONG,
            primary: c.primary.to_egui(),
            primary_hover: c.primary_hover.to_egui(),
            primary_ink: PRIMARY_INK,
            accent: c.accent.to_egui(),
            accent_wash: theme_embed::ACCENT_WASH,
            info: c.info.to_egui(),
            danger: c.danger.to_egui(),
            success: c.success.to_egui(),
            warning: c.warning.to_egui(),
        }
    }
}

/// 页面调色板（进程内只解析一次主题 JSON）。
pub fn palette() -> &'static Palette {
    static PALETTE: OnceLock<Palette> = OnceLock::new();
    PALETTE.get_or_init(|| Palette::from_theme(theme_embed::embedded_theme()))
}

fn app_icon() -> &'static egui::IconData {
    static ICON: OnceLock<egui::IconData> = OnceLock::new();
    ICON.get_or_init(viewport_icon)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiOptions {
    pub desktop_shortcut: bool,
    pub start_menu_shortcut: bool,
    pub launch_on_finish: bool,
}

impl Default for UiOptions {
    fn default() -> Self {
        Self {
            desktop_shortcut: true,
            start_menu_shortcut: true,
            launch_on_finish: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgressView {
    pub stage: InstallStage,
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current: String,
    pub error: Option<String>,
}

impl Default for ProgressView {
    fn default() -> Self {
        Self {
            stage: InstallStage::Extract,
            files_done: 0,
            files_total: 0,
            bytes_done: 0,
            bytes_total: 0,
            current: String::new(),
            error: None,
        }
    }
}

impl ProgressView {
    pub fn percent(&self) -> f32 {
        let base = self.stage.index() as f32 * 25.0;
        let fraction = if self.stage == InstallStage::Extract && self.bytes_total > 0 {
            (self.bytes_done as f32 / self.bytes_total as f32).clamp(0.0, 1.0)
        } else {
            1.0
        };
        (base + fraction * 25.0).clamp(0.0, 100.0)
    }

    pub fn from_progress(progress: &crate::install::InstallProgress) -> Self {
        Self {
            stage: progress.stage,
            files_done: progress.files_done,
            files_total: progress.files_total,
            bytes_done: progress.bytes_done,
            bytes_total: progress.bytes_total,
            current: progress.current.clone(),
            error: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoneView {
    pub install_dir: PathBuf,
    pub data_preserved: bool,
    pub files: u64,
    pub bytes: u64,
    pub shortcuts: usize,
    pub launched: bool,
    pub launch_error: Option<String>,
    /// 安装成功但存在明确的部分状态/清理告警（例如快捷方式未全部创建）。
    pub notice: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UiSnapshot {
    pub page: Page,
    pub version: String,
    pub install_dir: String,
    pub path_focused: bool,
    pub path_caret: usize,
    pub path_error: Option<String>,
    pub path_note: Option<String>,
    pub free_space: Option<u64>,
    pub required_bytes: Option<u64>,
    pub options: UiOptions,
    pub progress: ProgressView,
    pub done: Option<DoneView>,
    pub hover: Option<Action>,
    pub caret_on: bool,
    pub payload_error: Option<String>,
    pub running_warning: Option<String>,
}

/// 离屏截图/演示用的安装路径：不包含真实开发机用户名或本机路径。
pub const DEMO_INSTALL_DIR: &str = r"C:\Apps\TooDesktop";

/// 演示路径解析：显式覆盖优先，否则固定使用 [`DEMO_INSTALL_DIR`]。
pub fn demo_install_dir(override_dir: Option<&Path>) -> PathBuf {
    override_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(DEMO_INSTALL_DIR))
}

impl UiSnapshot {
    /// 截图/演示快照：可见文本使用演示安装路径，不含真实用户目录。
    pub fn sample(page: Page) -> Self {
        Self::sample_with_install_dir(page, PathBuf::from(DEMO_INSTALL_DIR))
    }

    /// 指定显示路径的快照（`--setup-shot-dir` / `TOO_INSTALLER_DEMO_DIR`）。
    pub fn sample_with_install_dir(page: Page, install_dir: PathBuf) -> Self {
        let install_dir = install_dir.display().to_string();
        Self {
            page,
            version: crate::VERSION.to_string(),
            install_dir: install_dir.clone(),
            path_focused: matches!(page, Page::Path),
            path_caret: install_dir.chars().count(),
            path_error: None,
            path_note: None,
            free_space: Some(64 * 1024 * 1024 * 1024),
            // 0.1.7 完整便携包实际解压后约 779 MB，加上卸载器约 801 MB。
            required_bytes: Some(801_196_023),
            options: UiOptions {
                desktop_shortcut: true,
                start_menu_shortcut: true,
                launch_on_finish: true,
            },
            progress: ProgressView {
                stage: InstallStage::Shortcuts,
                files_done: 9000,
                files_total: 10639,
                bytes_done: 700 * 1024 * 1024,
                bytes_total: 779_286_007,
                current: "resources/voice-engine/too-voice.exe".to_string(),
                error: None,
            },
            done: matches!(page, Page::Done).then(|| DoneView {
                install_dir: PathBuf::from(install_dir),
                data_preserved: true,
                files: 10639,
                bytes: 779_286_007,
                shortcuts: 2,
                launched: true,
                launch_error: None,
                notice: None,
            }),
            hover: None,
            caret_on: true,
            payload_error: None,
            running_warning: None,
        }
    }
}

fn button_width(label: &str) -> f32 {
    (44.0 + label.chars().count() as f32 * 14.0).max(96.0)
}

fn footer_buttons(specs: Vec<(&'static str, Action, ButtonKind, bool)>) -> Vec<ButtonLayout> {
    let mut right = WIDTH - MARGIN;
    let mut out = Vec::new();
    for (label, action, kind, enabled) in specs.into_iter().rev() {
        let width = button_width(label);
        let rect = RectF::xywh(right - width, FOOTER_Y, width, FOOTER_H);
        out.push(ButtonLayout {
            rect,
            label,
            action,
            kind,
            enabled,
        });
        right = rect.x - 12.0;
    }
    out.reverse();
    out
}

/// 纯布局：页面命中区（窗口输入与离屏/GPU 绘制共用）。
pub fn layout(snapshot: &UiSnapshot) -> Layout {
    let card = RectF::xywh(MARGIN, CARD_TOP, WIDTH - MARGIN * 2.0, CARD_H);
    let payload_ok = snapshot.payload_error.is_none();
    let running_ok = snapshot.running_warning.is_none();
    let mut out = Layout {
        card,
        ..Default::default()
    };
    match snapshot.page {
        Page::Welcome => {
            out.buttons = footer_buttons(vec![
                ("取消", Action::Cancel, ButtonKind::Secondary, true),
                ("继续", Action::Continue, ButtonKind::Primary, payload_ok),
            ]);
        }
        Page::Path => {
            let input = RectF::xywh(CONTENT_X, 208.0, CONTENT_W - 112.0, 38.0);
            let browse = RectF::xywh(input.right() + 12.0, 208.0, 100.0, 38.0);
            out.input = Some(input);
            out.browse = Some(browse);
            out.buttons = footer_buttons(vec![
                ("返回", Action::Back, ButtonKind::Secondary, true),
                (
                    "继续",
                    Action::Continue,
                    ButtonKind::Primary,
                    payload_ok && snapshot.path_error.is_none(),
                ),
            ]);
        }
        Page::Options => {
            for (i, (action, checked, label, hint)) in [
                (
                    Action::ToggleDesktop,
                    snapshot.options.desktop_shortcut,
                    "创建桌面快捷方式",
                    "在当前用户的桌面放置 TooDesktop 快捷方式。",
                ),
                (
                    Action::ToggleStartMenu,
                    snapshot.options.start_menu_shortcut,
                    "创建开始菜单快捷方式",
                    "在开始菜单的「程序」中放置 TooDesktop 快捷方式。",
                ),
                (
                    Action::ToggleLaunch,
                    snapshot.options.launch_on_finish,
                    "安装完成后启动 TooDesktop",
                    "安装成功后立即打开主程序。",
                ),
            ]
            .into_iter()
            .enumerate()
            {
                out.checkboxes.push(CheckboxLayout {
                    rect: RectF::xywh(CONTENT_X, 190.0 + i as f32 * 46.0, CONTENT_W, 40.0),
                    action,
                    checked,
                    label,
                    hint,
                });
            }
            out.buttons = footer_buttons(vec![
                ("返回", Action::Back, ButtonKind::Secondary, true),
                (
                    "安装",
                    Action::Install,
                    ButtonKind::Primary,
                    payload_ok && running_ok && snapshot.path_error.is_none(),
                ),
            ]);
        }
        Page::Progress => {
            if snapshot.progress.error.is_some() {
                out.buttons = footer_buttons(vec![
                    ("返回修改", Action::Back, ButtonKind::Secondary, true),
                    ("重试", Action::Retry, ButtonKind::Primary, true),
                ]);
            }
        }
        Page::Done => {
            out.buttons = footer_buttons(vec![
                (
                    "打开安装目录",
                    Action::OpenFolder,
                    ButtonKind::Secondary,
                    true,
                ),
                ("完成", Action::Finish, ButtonKind::Primary, true),
            ]);
        }
    }
    for button in &out.buttons {
        if button.enabled {
            out.hits.push((button.rect, button.action));
        }
    }
    if let Some(input) = out.input {
        out.hits.push((input, Action::FocusPath));
    }
    if let Some(browse) = out.browse {
        out.hits.push((browse, Action::Browse));
    }
    for checkbox in &out.checkboxes {
        out.hits.push((checkbox.rect, checkbox.action));
    }
    out
}

// ---------------------------------------------------------------------------
// 绘制
// ---------------------------------------------------------------------------

pub fn draw_page(painter: &mut Painter, snapshot: &UiSnapshot) {
    let palette = *palette();
    painter.clear(palette.background);
    draw_header(painter, snapshot, &palette);
    let computed = layout(snapshot);
    painter.fill_rrect(computed.card, Corners::all(16.0), palette.panel);
    painter.stroke_rrect(computed.card, Corners::all(16.0), 1.0, palette.line);
    draw_steps(painter, snapshot, &palette);
    painter.line(192.0, 96.0, 192.0, 416.0, 1.0, palette.line);
    match snapshot.page {
        Page::Welcome => draw_welcome(painter, snapshot, &palette),
        Page::Path => draw_path(painter, snapshot, &computed, &palette),
        Page::Options => draw_options(painter, snapshot, &computed, &palette),
        Page::Progress => draw_progress(painter, snapshot, &palette),
        Page::Done => draw_done(painter, snapshot, &palette),
    }
    draw_footer(painter, snapshot, &computed, &palette);
}

fn draw_header(painter: &mut Painter, snapshot: &UiSnapshot, palette: &Palette) {
    let icon = app_icon();
    painter.image_rgba(
        RectF::xywh(MARGIN, 20.0, 34.0, 34.0),
        icon.width,
        icon.height,
        &icon.rgba,
        1.0,
    );
    painter.text(
        70.0,
        44.0,
        "TooDesktop",
        20.0,
        Weight::Wordmark,
        palette.text,
    );
    let word_w = painter.measure("TooDesktop", 20.0, Weight::Wordmark);
    painter.text(
        70.0 + word_w + 12.0,
        43.0,
        "安装程序",
        12.0,
        Weight::Medium,
        palette.text_muted,
    );
    painter.text_right(
        WIDTH - MARGIN,
        38.0,
        &format!("v{}", snapshot.version),
        11.0,
        Weight::Regular,
        palette.text_muted,
    );
    painter.text_right(
        WIDTH - MARGIN,
        54.0,
        "与主程序同一主题令牌",
        10.5,
        Weight::Regular,
        palette.text_muted,
    );
}

fn draw_steps(painter: &mut Painter, snapshot: &UiSnapshot, palette: &Palette) {
    let active = snapshot.page.index();
    let labels = ["欢迎", "安装位置", "安装选项", "正在安装", "完成"];
    for (i, label) in labels.iter().enumerate() {
        let cy = 110.0 + i as f32 * 54.0;
        let (fill, ink) = if i < active {
            (palette.accent, palette.primary_ink)
        } else if i == active {
            (palette.primary, palette.primary_ink)
        } else {
            (palette.field, palette.text_muted)
        };
        painter.fill_circle(48.0, cy, 11.0, fill);
        if i < active {
            painter.icon("Check", 42.0, cy - 6.0, 12.0, ink);
        } else {
            painter.text_centered(
                48.0,
                cy + 4.5,
                &format!("{}", i + 1),
                11.0,
                Weight::Medium,
                ink,
            );
        }
        if i > 0 {
            painter.line(48.0, cy - 13.0, 48.0, cy - 41.0, 1.0, palette.line);
        }
        let label_color = if i == active {
            palette.text
        } else if i < active {
            palette.text_secondary
        } else {
            palette.text_muted
        };
        painter.text(
            68.0,
            cy + 4.5,
            label,
            13.0,
            if i == active {
                Weight::Medium
            } else {
                Weight::Regular
            },
            label_color,
        );
    }
}

fn draw_welcome(painter: &mut Painter, snapshot: &UiSnapshot, palette: &Palette) {
    painter.text(
        CONTENT_X,
        124.0,
        "欢迎使用 TooDesktop",
        22.0,
        Weight::Title,
        palette.text,
    );
    painter.text(
        CONTENT_X,
        152.0,
        "这是一套本地 AI 桌面与助手。安装包已包含运行所需组件。",
        13.0,
        Weight::Regular,
        palette.text_secondary,
    );

    let card = RectF::xywh(CONTENT_X, 176.0, CONTENT_W, 186.0);
    painter.fill_rrect(card, Corners::all(12.0), palette.field);
    painter.stroke_rrect(card, Corners::all(12.0), 1.0, palette.line);
    painter.text(
        CONTENT_X + 18.0,
        204.0,
        "许可摘要",
        14.0,
        Weight::SemiBold,
        palette.text,
    );
    let body = [
        "主程序：MIT 许可。",
        "随包组件：ffmpeg（GPL）、Node.js、Pi 助手、.NET 运行时、字体与 Skia 等。",
        "完整许可文本随安装包分发，安装后位于 THIRD_PARTY.md 与 licenses/。",
        "继续安装表示你已阅读并同意以上许可条款。",
    ];
    let mut y = 222.0;
    for line in body {
        for wrapped in wrap_text(painter, line, 12.5, Weight::Regular, CONTENT_W - 36.0) {
            painter.text(
                CONTENT_X + 18.0,
                y + 10.0,
                &wrapped,
                12.5,
                Weight::Regular,
                palette.text_secondary,
            );
            y += 19.0;
        }
    }

    if let Some(error) = &snapshot.payload_error {
        painter.fill_rrect(
            RectF::xywh(CONTENT_X, 374.0, CONTENT_W, 48.0),
            Corners::all(8.0),
            palette.field,
        );
        painter.stroke_rrect(
            RectF::xywh(CONTENT_X, 374.0, CONTENT_W, 48.0),
            Corners::all(8.0),
            1.0,
            palette.danger,
        );
        for (i, line) in wrap_text(painter, error, 11.5, Weight::Regular, CONTENT_W - 28.0)
            .into_iter()
            .take(2)
            .enumerate()
        {
            painter.text(
                CONTENT_X + 14.0,
                393.0 + i as f32 * 16.0,
                &line,
                11.5,
                Weight::Regular,
                palette.danger,
            );
        }
    }
}

fn draw_path(painter: &mut Painter, snapshot: &UiSnapshot, computed: &Layout, palette: &Palette) {
    painter.text(
        CONTENT_X,
        124.0,
        "选择安装位置",
        22.0,
        Weight::Title,
        palette.text,
    );
    painter.text(
        CONTENT_X,
        152.0,
        "安装器会把程序文件写入该目录，无需管理员权限。",
        13.0,
        Weight::Regular,
        palette.text_secondary,
    );
    painter.text(
        CONTENT_X,
        190.0,
        "安装目录",
        12.0,
        Weight::Medium,
        palette.text_muted,
    );

    if let Some(input) = computed.input {
        let border = if snapshot.path_focused {
            palette.info
        } else {
            palette.line_strong
        };
        painter.fill_rrect(input, Corners::all(8.0), palette.field);
        painter.stroke_rrect(input, Corners::all(8.0), 1.0, border);
        let inner = RectF::ltrb(
            input.x + 12.0,
            input.y + 10.0,
            input.right() - 8.0,
            input.bottom() - 8.0,
        );
        painter.save();
        painter.clip_rect(inner);
        let text = snapshot.install_dir.as_str();
        if text.is_empty() {
            painter.text(
                input.x + 12.0,
                input.y + 24.0,
                "例如 C:\\Apps\\TooDesktop",
                13.0,
                Weight::Regular,
                palette.text_muted,
            );
        } else {
            let caret_prefix: String = text.chars().take(snapshot.path_caret).collect();
            let caret_x = painter.measure(&caret_prefix, 13.0, Weight::Regular);
            let avail = input.w - 24.0;
            let offset = if snapshot.path_focused && caret_x > avail {
                caret_x - avail
            } else {
                0.0
            };
            painter.text(
                input.x + 12.0 - offset,
                input.y + 24.0,
                text,
                13.0,
                Weight::Regular,
                palette.text,
            );
            if snapshot.path_focused && snapshot.caret_on {
                painter.line(
                    input.x + 12.0 + caret_x - offset,
                    input.y + 10.0,
                    input.x + 12.0 + caret_x - offset,
                    input.y + 28.0,
                    1.0,
                    palette.info,
                );
            }
        }
        painter.restore();
    }
    if let Some(browse) = computed.browse {
        draw_button(
            painter,
            ButtonLayout {
                rect: browse,
                label: "浏览…",
                action: Action::Browse,
                kind: ButtonKind::Secondary,
                enabled: true,
            },
            snapshot.hover == Some(Action::Browse),
            palette,
        );
    }

    if let Some(error) = &snapshot.path_error {
        for (i, line) in wrap_text(painter, error, 12.0, Weight::Regular, CONTENT_W)
            .into_iter()
            .take(2)
            .enumerate()
        {
            painter.text(
                CONTENT_X,
                262.0 + i as f32 * 18.0,
                &line,
                12.0,
                Weight::Regular,
                palette.danger,
            );
        }
    } else if let Some(note) = &snapshot.path_note {
        painter.text(
            CONTENT_X,
            262.0,
            &ellipsize(painter, note, 12.0, Weight::Regular, CONTENT_W),
            12.0,
            Weight::Regular,
            palette.info,
        );
    }

    let need = snapshot
        .required_bytes
        .map(crate::paths::format_bytes)
        .unwrap_or_else(|| "未知".to_string());
    let free = snapshot
        .free_space
        .map(|bytes| format!("可用空间 {}", crate::paths::format_bytes(bytes)));
    let mut detail = format!("需要约 {need}");
    if let Some(free) = free {
        detail.push_str(" · ");
        detail.push_str(&free);
    }
    painter.text(
        CONTENT_X,
        288.0,
        &detail,
        11.5,
        Weight::Regular,
        palette.text_muted,
    );
    painter.text(
        CONTENT_X,
        320.0,
        "提示：覆盖安装会保留已有 data 文件夹（模型、聊天记录等）。",
        11.5,
        Weight::Regular,
        palette.text_muted,
    );
    if let Some(warning) = &snapshot.running_warning {
        painter.fill_rrect(
            RectF::xywh(CONTENT_X, 344.0, CONTENT_W, 42.0),
            Corners::all(8.0),
            palette.field,
        );
        painter.stroke_rrect(
            RectF::xywh(CONTENT_X, 344.0, CONTENT_W, 42.0),
            Corners::all(8.0),
            1.0,
            palette.danger,
        );
        painter.text(
            CONTENT_X + 12.0,
            369.0,
            &ellipsize(painter, warning, 11.5, Weight::Regular, CONTENT_W - 24.0),
            11.5,
            Weight::Regular,
            palette.danger,
        );
    }
}

fn draw_options(
    painter: &mut Painter,
    snapshot: &UiSnapshot,
    computed: &Layout,
    palette: &Palette,
) {
    painter.text(
        CONTENT_X,
        124.0,
        "安装选项",
        22.0,
        Weight::Title,
        palette.text,
    );
    painter.text(
        CONTENT_X,
        152.0,
        "选择快捷方式与安装完成后的动作。",
        13.0,
        Weight::Regular,
        palette.text_secondary,
    );
    for checkbox in &computed.checkboxes {
        let hovered = snapshot.hover == Some(checkbox.action);
        draw_checkbox(painter, checkbox, hovered, palette);
    }

    let info = RectF::xywh(CONTENT_X, 344.0, CONTENT_W, 74.0);
    painter.fill_rrect(info, Corners::all(12.0), palette.field);
    painter.stroke_rrect(info, Corners::all(12.0), 1.0, palette.line);
    painter.text(
        CONTENT_X + 16.0,
        366.0,
        "安装目录",
        11.0,
        Weight::Regular,
        palette.text_muted,
    );
    painter.text(
        CONTENT_X + 16.0,
        386.0,
        &ellipsize(
            painter,
            &snapshot.install_dir,
            12.5,
            Weight::Regular,
            CONTENT_W - 32.0,
        ),
        12.5,
        Weight::Regular,
        palette.text,
    );
    let need = snapshot
        .required_bytes
        .map(crate::paths::format_bytes)
        .unwrap_or_else(|| "未知".to_string());
    painter.text(
        CONTENT_X + 16.0,
        404.0,
        &format!("版本 {} · 需要空间约 {need}", snapshot.version),
        11.0,
        Weight::Regular,
        palette.text_muted,
    );
    if let Some(warning) = &snapshot.running_warning {
        painter.text(
            CONTENT_X,
            430.0,
            &ellipsize(painter, warning, 11.0, Weight::Regular, CONTENT_W),
            11.0,
            Weight::Regular,
            palette.danger,
        );
    }
}

fn draw_checkbox(
    painter: &mut Painter,
    checkbox: &CheckboxLayout,
    hovered: bool,
    palette: &Palette,
) {
    let box_rect = RectF::xywh(checkbox.rect.x, checkbox.rect.y + 7.0, 18.0, 18.0);
    let (fill, border) = if checkbox.checked {
        (palette.primary, palette.primary)
    } else {
        (
            palette.panel,
            if hovered {
                palette.primary
            } else {
                palette.line_strong
            },
        )
    };
    painter.fill_rrect(box_rect, Corners::all(5.0), fill);
    painter.stroke_rrect(box_rect, Corners::all(5.0), 1.0, border);
    if checkbox.checked {
        painter.icon(
            "Check",
            box_rect.x + 2.0,
            box_rect.y + 2.0,
            14.0,
            palette.primary_ink,
        );
    }
    painter.text(
        checkbox.rect.x + 30.0,
        checkbox.rect.y + 20.0,
        checkbox.label,
        13.0,
        Weight::Medium,
        palette.text,
    );
    painter.text(
        checkbox.rect.x + 30.0,
        checkbox.rect.y + 36.0,
        checkbox.hint,
        11.0,
        Weight::Regular,
        palette.text_muted,
    );
}

fn draw_progress(painter: &mut Painter, snapshot: &UiSnapshot, palette: &Palette) {
    let failed = snapshot.progress.error.is_some();
    painter.text(
        CONTENT_X,
        124.0,
        if failed {
            "安装失败"
        } else {
            "正在安装"
        },
        22.0,
        Weight::Title,
        if failed { palette.danger } else { palette.text },
    );
    painter.text(
        CONTENT_X,
        152.0,
        if failed {
            "安装过程中出现问题，请查看下面的错误信息。"
        } else {
            "正在把 TooDesktop 写入目标目录，请不要关闭窗口。"
        },
        13.0,
        Weight::Regular,
        palette.text_secondary,
    );

    if let Some(error) = &snapshot.progress.error {
        let box_rect = RectF::xywh(CONTENT_X, 180.0, CONTENT_W, 196.0);
        painter.fill_rrect(box_rect, Corners::all(12.0), palette.field);
        painter.stroke_rrect(box_rect, Corners::all(12.0), 1.0, palette.danger);
        painter.text(
            CONTENT_X + 16.0,
            210.0,
            "错误信息",
            12.0,
            Weight::Medium,
            palette.danger,
        );
        let mut y = 236.0;
        for line in wrap_text(painter, error, 12.0, Weight::Regular, CONTENT_W - 32.0)
            .into_iter()
            .take(7)
        {
            painter.text(
                CONTENT_X + 16.0,
                y,
                &line,
                12.0,
                Weight::Regular,
                palette.text_secondary,
            );
            y += 19.0;
        }
        return;
    }

    let active = snapshot.progress.stage.index() as usize;
    for (i, stage) in InstallStage::ALL.iter().enumerate() {
        let top = 188.0 + i as f32 * 46.0;
        let cy = top + 10.0;
        let done = i < active;
        let running = i == active;
        let (fill, border, ink) = if done {
            (palette.accent, palette.accent, palette.primary_ink)
        } else if running {
            (palette.primary, palette.primary, palette.primary_ink)
        } else {
            (palette.field, palette.line_strong, palette.text_muted)
        };
        painter.fill_circle(232.0, cy, 11.0, fill);
        painter.stroke_circle(232.0, cy, 11.0, 1.0, border);
        if done {
            painter.icon("Check", 226.0, cy - 6.0, 12.0, ink);
        } else {
            painter.text_centered(
                232.0,
                cy + 4.5,
                &format!("{}", i + 1),
                11.0,
                Weight::Medium,
                ink,
            );
        }
        painter.text(
            258.0,
            cy + 4.5,
            stage.label(),
            13.0,
            if running {
                Weight::Medium
            } else {
                Weight::Regular
            },
            if i <= active {
                palette.text
            } else {
                palette.text_muted
            },
        );
        let status = if done {
            "完成"
        } else if running {
            "进行中"
        } else {
            "等待"
        };
        painter.text_right(
            CONTENT_RIGHT,
            cy + 4.5,
            status,
            11.0,
            Weight::Regular,
            if done {
                palette.success
            } else if running {
                palette.info
            } else {
                palette.text_muted
            },
        );
        if running && !snapshot.progress.current.is_empty() {
            painter.text(
                258.0,
                cy + 22.0,
                &ellipsize(
                    painter,
                    &snapshot.progress.current,
                    10.5,
                    Weight::Regular,
                    CONTENT_RIGHT - 258.0 - 80.0,
                ),
                10.5,
                Weight::Regular,
                palette.text_muted,
            );
        }
    }

    let percent = snapshot.progress.percent();
    let track = RectF::xywh(CONTENT_X, 382.0, CONTENT_W, 8.0);
    painter.fill_rrect(track, Corners::all(4.0), palette.field);
    if percent > 0.0 {
        painter.fill_rrect(
            RectF::xywh(track.x, track.y, track.w * percent / 100.0, track.h),
            Corners::all(4.0),
            palette.primary,
        );
    }
    painter.text(
        CONTENT_X,
        416.0,
        &format!("{:.0}%", percent),
        15.0,
        Weight::SemiBold,
        palette.text,
    );
    if snapshot.progress.files_total > 0 {
        painter.text_right(
            CONTENT_RIGHT,
            416.0,
            &format!(
                "已写入 {} / {} 个文件",
                snapshot.progress.files_done, snapshot.progress.files_total
            ),
            11.0,
            Weight::Regular,
            palette.text_muted,
        );
    }
}

fn draw_done(painter: &mut Painter, snapshot: &UiSnapshot, palette: &Palette) {
    let center_x = (CONTENT_X + CONTENT_RIGHT) / 2.0;
    painter.fill_circle(center_x, 190.0, 30.0, palette.success);
    painter.icon("Check", center_x - 14.0, 176.0, 28.0, palette.background);
    painter.text_centered(
        center_x,
        258.0,
        "安装完成",
        22.0,
        Weight::Title,
        palette.text,
    );
    let Some(done) = &snapshot.done else {
        return;
    };
    painter.text_centered(
        center_x,
        282.0,
        &format!("TooDesktop {} 已安装到", snapshot.version),
        13.0,
        Weight::Regular,
        palette.text_secondary,
    );
    let path_rect = RectF::xywh(CONTENT_X, 296.0, CONTENT_W, 38.0);
    painter.fill_rrect(path_rect, Corners::all(8.0), palette.field);
    painter.stroke_rrect(path_rect, Corners::all(8.0), 1.0, palette.line);
    painter.text_centered(
        center_x,
        320.0,
        &ellipsize(
            painter,
            &done.install_dir.display().to_string(),
            12.5,
            Weight::Regular,
            CONTENT_W - 28.0,
        ),
        12.5,
        Weight::Regular,
        palette.text,
    );
    painter.text_centered(
        center_x,
        358.0,
        &format!(
            "已写入 {} 个文件 · {} · 快捷方式 {} 个",
            done.files,
            crate::paths::format_bytes(done.bytes),
            done.shortcuts
        ),
        12.0,
        Weight::Regular,
        palette.text_secondary,
    );
    let data_text = if done.data_preserved {
        "已保留原有 data 用户数据"
    } else if snapshot.options.launch_on_finish {
        "安装完成"
    } else {
        "未检测到原有 data 用户数据"
    };
    painter.text_centered(
        center_x,
        380.0,
        data_text,
        11.5,
        Weight::Regular,
        palette.text_muted,
    );
    if let Some(error) = &done.launch_error {
        painter.text_centered(
            center_x,
            404.0,
            &ellipsize(
                painter,
                &format!("自动启动失败：{error}"),
                11.0,
                Weight::Regular,
                CONTENT_W,
            ),
            11.0,
            Weight::Regular,
            palette.danger,
        );
    } else if done.launched {
        painter.text_centered(
            center_x,
            404.0,
            "已启动 TooDesktop",
            11.0,
            Weight::Regular,
            palette.success,
        );
    }
    if let Some(notice) = &done.notice {
        painter.text_centered(
            center_x,
            422.0,
            &ellipsize(
                painter,
                &format!("注意：{notice}"),
                10.5,
                Weight::Regular,
                CONTENT_W,
            ),
            10.5,
            Weight::Regular,
            palette.danger,
        );
    }
    let _ = snapshot.options;
}

fn draw_footer(painter: &mut Painter, snapshot: &UiSnapshot, computed: &Layout, palette: &Palette) {
    let note = if snapshot.page == Page::Progress && snapshot.progress.error.is_none() {
        "正在安装，请不要关闭窗口…".to_string()
    } else {
        format!(
            "安装器 {} · 与主程序同一主题令牌 / 字体 / 图标",
            snapshot.version
        )
    };
    painter.text(
        MARGIN,
        480.0,
        &note,
        10.5,
        Weight::Regular,
        palette.text_muted,
    );
    for button in &computed.buttons {
        draw_button(
            painter,
            *button,
            snapshot.hover == Some(button.action),
            palette,
        );
    }
}

fn draw_button(painter: &mut Painter, button: ButtonLayout, hovered: bool, palette: &Palette) {
    let (fill, border, ink) = if !button.enabled {
        (palette.field, palette.line, palette.text_muted)
    } else {
        match button.kind {
            ButtonKind::Primary => (
                if hovered {
                    palette.primary_hover
                } else {
                    palette.primary
                },
                palette.primary,
                palette.primary_ink,
            ),
            ButtonKind::Secondary => (
                if hovered {
                    palette.hover
                } else {
                    palette.field
                },
                palette.line_strong,
                palette.text,
            ),
            ButtonKind::Danger => (
                if hovered {
                    palette.danger
                } else {
                    palette.accent
                },
                palette.danger,
                palette.primary_ink,
            ),
        }
    };
    painter.fill_rrect(button.rect, Corners::all(8.0), fill);
    painter.stroke_rrect(button.rect, Corners::all(8.0), 1.0, border);
    painter.text_centered(
        button.rect.x + button.rect.w / 2.0,
        button.rect.y + 23.0,
        button.label,
        13.0,
        Weight::Medium,
        ink,
    );
}

fn wrap_text(
    painter: &Painter,
    text: &str,
    size: f32,
    weight: Weight,
    max_width: f32,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        let mut candidate = current.clone();
        candidate.push(ch);
        if !current.is_empty() && painter.measure(&candidate, size, weight) > max_width {
            lines.push(std::mem::take(&mut current));
            if ch == ' ' {
                continue;
            }
        }
        current.push(ch);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn ellipsize(painter: &Painter, text: &str, size: f32, weight: Weight, max_width: f32) -> String {
    if painter.measure(text, size, weight) <= max_width {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let candidate: String = chars.iter().collect::<String>() + "…";
        if painter.measure(&candidate, size, weight) <= max_width {
            return candidate;
        }
    }
    "…".to_string()
}

// ---------------------------------------------------------------------------
// 离屏截图
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShotOutput {
    pub page: Page,
    pub path: PathBuf,
    pub width: i32,
    pub height: i32,
    /// 页面背景 / 卡片 / 主按钮中心的 sRGB 采样（风格证据）。
    pub background_rgb: [u8; 3],
    pub card_rgb: [u8; 3],
    pub accent_rgb: [u8; 3],
}

/// `--setup-shot`：按页面渲染 PNG。
///
/// `demo_dir` 只影响页面上的可见安装路径（默认 [`DEMO_INSTALL_DIR`]），
/// 不会改变真实默认安装目录，也不会触发任何安装副作用。
pub fn render_setup_shots(
    shot: &SetupShot,
    demo_dir: Option<&Path>,
) -> Result<Vec<ShotOutput>, String> {
    let (width, height) = (
        (WIDTH * SHOT_DPI).round() as i32,
        (HEIGHT * SHOT_DPI).round() as i32,
    );
    let demo = demo_install_dir(demo_dir);
    let mut gpu = too_desktop_egui::skia_painter::gpu::SkiaGpu::new()?;
    let mut surface = gpu.surface(width, height)?;
    let pages: Vec<Page> = match shot.page {
        Some(page) => vec![Page::from_shot(page)],
        None => Page::ALL.to_vec(),
    };
    let out_is_dir = shot.page.is_none()
        || shot.out.is_dir()
        || shot.out.to_string_lossy().ends_with('/')
        || shot.out.to_string_lossy().ends_with('\\');
    if out_is_dir {
        std::fs::create_dir_all(&shot.out)
            .map_err(|e| format!("创建截图目录 {} 失败: {e}", shot.out.display()))?;
    }
    let mut outputs = Vec::new();
    for page in pages {
        let target = if out_is_dir {
            shot.out.join(format!("setup-{}.png", page.id()))
        } else {
            shot.out.clone()
        };
        {
            let canvas = surface.canvas();
            let mut painter = Painter::new(canvas, SHOT_DPI);
            draw_page(
                &mut painter,
                &UiSnapshot::sample_with_install_dir(page, demo.clone()),
            );
        }
        gpu.flush();
        let (w, h, pixels) = too_desktop_egui::skia_painter::gpu::read_rgba(&mut surface)?;
        too_desktop_egui::skia_painter::gpu::write_png(&target, w, h, &pixels)?;
        let sample = |css_x: f32, css_y: f32| -> [u8; 3] {
            let x = (css_x * SHOT_DPI).round().clamp(0.0, (w - 1) as f32) as usize;
            let y = (css_y * SHOT_DPI).round().clamp(0.0, (h - 1) as f32) as usize;
            let index = (y * w as usize + x) * 4;
            [pixels[index], pixels[index + 1], pixels[index + 2]]
        };
        let layout = layout(&UiSnapshot::sample_with_install_dir(page, demo.clone()));
        let accent = layout
            .buttons
            .iter()
            .find(|button| button.kind == ButtonKind::Primary)
            .map(|button| {
                sample(
                    button.rect.x + button.rect.w / 2.0,
                    button.rect.y + button.rect.h / 2.0,
                )
            })
            .unwrap_or_else(|| sample(CONTENT_X + 60.0, 386.0));
        outputs.push(ShotOutput {
            page,
            path: target,
            width: w,
            height: h,
            background_rgb: sample(4.0, 4.0),
            card_rgb: sample(30.0, 96.0),
            accent_rgb: accent,
        });
    }
    Ok(outputs)
}

/// 主程序主题令牌核对用的颜色名（报告/测试引用）。
pub fn token_colors() -> [(&'static str, Color32, Color32); 6] {
    let palette = palette();
    [
        (
            "background/shell",
            palette.background,
            Color32::from_rgb(0x14, 0x14, 0x16),
        ),
        ("panel", palette.panel, Color32::from_rgb(0x24, 0x24, 0x27)),
        ("field", palette.field, Color32::from_rgb(0x29, 0x29, 0x2d)),
        (
            "primaryBg",
            palette.primary,
            Color32::from_rgb(0xf0, 0x8a, 0xa8),
        ),
        ("line", palette.line, Color32::from_rgb(0x30, 0x30, 0x34)),
        ("text", palette.text, Color32::from_rgb(0xed, 0xed, 0xf0)),
    ]
}

/// 安装目录展示/截图路径（供调用方构造快照）。
pub fn dir_display(path: &Path) -> String {
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_matches_theme_tokens() {
        for (name, got, expected) in token_colors() {
            assert_eq!(got, expected, "{name}");
        }
        let palette = palette();
        assert_eq!(palette.primary_ink, Color32::from_rgb(0x2a, 0x15, 0x20));
        assert_eq!(palette.line_strong, Color32::from_rgb(0x41, 0x41, 0x49));
        assert_eq!(palette.info, Color32::from_rgb(0x7e, 0xce, 0xf4));
        assert_eq!(palette.danger, Color32::from_rgb(0xf2, 0xb0, 0x9a));
        assert_eq!(palette.success, Color32::from_rgb(0x73, 0xb8, 0x8a));
    }

    #[test]
    fn layout_buttons_are_inside_window_and_hit_testable() {
        for page in Page::ALL {
            let snapshot = UiSnapshot::sample(page);
            let computed = layout(&snapshot);
            assert_eq!(computed.card, RectF::xywh(24.0, 76.0, 712.0, 360.0));
            for button in &computed.buttons {
                assert!(button.rect.x >= 0.0);
                assert!(button.rect.right() <= WIDTH);
                assert!(button.rect.y >= CARD_TOP);
                assert!(button.rect.bottom() <= HEIGHT);
                if button.enabled {
                    let cx = button.rect.x + button.rect.w / 2.0;
                    let cy = button.rect.y + button.rect.h / 2.0;
                    assert_eq!(computed.hit_test(cx, cy), Some(button.action), "{page:?}");
                }
            }
        }
    }

    #[test]
    fn welcome_has_continue_and_cancel_and_disables_continue_on_payload_error() {
        let mut snapshot = UiSnapshot::sample(Page::Welcome);
        let computed = layout(&snapshot);
        let actions: Vec<Action> = computed.buttons.iter().map(|b| b.action).collect();
        assert!(actions.contains(&Action::Continue));
        assert!(actions.contains(&Action::Cancel));
        snapshot.payload_error = Some("安装包不完整".into());
        let computed = layout(&snapshot);
        let continue_button = computed
            .buttons
            .iter()
            .find(|b| b.action == Action::Continue)
            .unwrap();
        assert!(!continue_button.enabled);
        assert!(computed
            .hit_test(continue_button.rect.x + 2.0, continue_button.rect.y + 2.0)
            .is_none());
    }

    #[test]
    fn path_page_has_input_browse_and_validation_state() {
        let snapshot = UiSnapshot::sample(Page::Path);
        let computed = layout(&snapshot);
        assert!(computed.input.is_some());
        assert!(computed.browse.is_some());
        let input = computed.input.unwrap();
        assert_eq!(
            computed.hit_test(input.x + 4.0, input.y + 4.0),
            Some(Action::FocusPath)
        );
        let browse = computed.browse.unwrap();
        assert_eq!(
            computed.hit_test(browse.x + 4.0, browse.y + 4.0),
            Some(Action::Browse)
        );
        let mut invalid = snapshot;
        invalid.path_error = Some("不可写".into());
        let computed = layout(&invalid);
        assert!(
            computed
                .buttons
                .iter()
                .find(|b| b.action == Action::Continue)
                .unwrap()
                .enabled
                == false
        );
    }

    #[test]
    fn options_page_has_three_checkboxes() {
        let snapshot = UiSnapshot::sample(Page::Options);
        let computed = layout(&snapshot);
        assert_eq!(computed.checkboxes.len(), 3);
        let actions: Vec<Action> = computed.checkboxes.iter().map(|c| c.action).collect();
        assert!(actions.contains(&Action::ToggleDesktop));
        assert!(actions.contains(&Action::ToggleStartMenu));
        assert!(actions.contains(&Action::ToggleLaunch));
        for checkbox in &computed.checkboxes {
            assert!(checkbox.checked);
            assert_eq!(
                computed.hit_test(checkbox.rect.x + 10.0, checkbox.rect.y + 10.0),
                Some(checkbox.action)
            );
        }
    }

    #[test]
    fn progress_sample_percent_is_in_stage_band() {
        let snapshot = UiSnapshot::sample(Page::Progress);
        assert!(snapshot.progress.percent() >= 50.0);
        assert!(snapshot.progress.percent() <= 75.0);
        let computed = layout(&snapshot);
        assert!(computed.buttons.is_empty(), "进行中不应有可点击按钮");
        let mut failed = snapshot;
        failed.progress.error = Some("磁盘已满".into());
        let computed = layout(&failed);
        assert!(computed.buttons.iter().any(|b| b.action == Action::Back));
        assert!(computed.buttons.iter().any(|b| b.action == Action::Retry));
    }

    #[test]
    fn done_page_has_open_folder_and_finish() {
        let snapshot = UiSnapshot::sample(Page::Done);
        let computed = layout(&snapshot);
        assert!(computed
            .buttons
            .iter()
            .any(|b| b.action == Action::OpenFolder));
        assert!(computed.buttons.iter().any(|b| b.action == Action::Finish));
        assert!(snapshot.done.is_some());
    }

    #[test]
    fn demo_snapshots_do_not_contain_real_user_paths() {
        for page in Page::ALL {
            let snapshot = UiSnapshot::sample(page);
            assert_eq!(snapshot.install_dir, DEMO_INSTALL_DIR);
            assert_eq!(snapshot.version, crate::VERSION);
            assert!(
                !snapshot.install_dir.contains(r"Users\"),
                "截图参数不得包含真实用户目录：{}",
                snapshot.install_dir
            );
            assert!(
                !snapshot
                    .install_dir
                    .to_ascii_lowercase()
                    .contains(r"appdata\local\programs"),
                "截图参数不得包含本机默认路径：{}",
                snapshot.install_dir
            );
            if let Some(done) = &snapshot.done {
                assert_eq!(done.install_dir, PathBuf::from(DEMO_INSTALL_DIR));
                assert!(done.notice.is_none());
            }
        }
        let overridden =
            UiSnapshot::sample_with_install_dir(Page::Path, PathBuf::from(r"D:\Demo\TooDesktop"));
        assert_eq!(overridden.install_dir, r"D:\Demo\TooDesktop");
        assert_eq!(
            demo_install_dir(Some(Path::new(r"E:\Demo"))),
            PathBuf::from(r"E:\Demo")
        );
    }

    #[test]
    fn snapshot_samples_cover_all_pages() {
        for page in Page::ALL {
            let snapshot = UiSnapshot::sample(page);
            assert_eq!(snapshot.page, page);
            assert_eq!(snapshot.version, crate::VERSION);
            assert!(!snapshot.install_dir.is_empty());
        }
    }

    #[test]
    fn page_ids_match_shot_page_ids() {
        for page in Page::ALL {
            assert_eq!(
                crate::args::ShotPage::parse(page.id()),
                Some(shot_page(page))
            );
        }
    }

    fn shot_page(page: Page) -> crate::args::ShotPage {
        match page {
            Page::Welcome => crate::args::ShotPage::Welcome,
            Page::Path => crate::args::ShotPage::Path,
            Page::Options => crate::args::ShotPage::Options,
            Page::Progress => crate::args::ShotPage::Progress,
            Page::Done => crate::args::ShotPage::Done,
        }
    }
}
