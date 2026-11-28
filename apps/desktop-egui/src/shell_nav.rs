//! 应用外壳导航：侧栏切屏 + 标题栏窗口三键的命中测试。
//!
//! 只做**命中**，不绘制任何东西：所有矩形都来自各屏 `draw_sidebar` / 顶栏的既有
//! 几何常数（见下方常量注释），切屏后重绘目标屏，10 屏像素零变化。
//!
//! # 坐标系
//!
//! 与 Skia 屏幕绘制一致：**1 逻辑点 = 1 CSS 像素**，原点在窗口客户区左上角
//! （1600×1000 CSS；125% DPI 下 2000×1250 设备像素）。egui 的指针坐标也是窗口
//! 逻辑点，因此命中区可以直接用这套绝对坐标做 `Ui::interact`。
//!
//! # 侧栏几何
//!
//! 与 `chat` / `wardrobe` / `show-editor` / `creation-canvas` / `settings-models` /
//! `settings-runtime` 六个外壳屏的绘制逐点一致（`docs/ui-spec.md` §3.0）：
//!
//! - 侧栏内容盒 x = 9.0 .. 214.2（224 宽 − 左右 padding 9 − 右边框 0.8）；
//! - 主导航行高 38，起点 y = 58（顶栏 44 + padding-top 14），行距 42（38 + gap 4）；
//! - 底栏两个 33 高的按钮：任务中心 898..931、设置 931..964
//!   （1000 − 侧栏 padding-bottom 12 − 底栏 padding-bottom 24）。
//!
//! 激活行的绘制矩形（`rect(9.0, y, 214.2, y + 38.0)`、`rect(9.0, 931.0, 214.2, 964.0)`）
//! 与这里返回的命中矩形**完全相同**。
//!
//! # 标题栏窗口三键
//!
//! 原版 Electron 用 `titleBarStyle:'hidden'` + `titleBarOverlay:{height:44}`：Windows
//! 把最小化/最大化/关闭三键画在**页面顶栏右上角**（宽 3×46 = 138 CSS，高 44）之上，
//! 页面本身不画它们（所以 `docs/pixel-ref/*.png` 里看不到）。egui 版窗口保留原生
//! 标题栏（原生三键照常可用），这里在**同一保留条带**（x = 1462..1600，y = 0..44）
//! 加不可见命中区，复刻原版「顶栏三键」的点击语义；不新增任何像素。

use crate::screens;

/// 参考窗口逻辑宽度（CSS 像素）。
pub const WINDOW_W: f32 = 1600.0;
/// 参考窗口逻辑高度（CSS 像素）。
pub const WINDOW_H: f32 = 1000.0;

/// 侧栏命中区左缘（`padding-left: 9px`）。
pub const SIDEBAR_X0: f32 = 9.0;
/// 侧栏命中区右缘（224 − 9 − 0.8 边框 = 214.2）。
pub const SIDEBAR_X1: f32 = 214.2;
/// 主导航行盒顶（顶栏 44 + 侧栏 padding-top 14）。
pub const NAV_TOP: f32 = 58.0;
/// 主导航行距（行高 38 + gap 4）。
pub const NAV_PITCH: f32 = 42.0;
/// 主导航单项高度（`min-height:38px`）。
pub const NAV_H: f32 = 38.0;
/// 主导航项数。
pub const NAV_COUNT: usize = 5;
/// 侧栏底栏第一个按钮顶（1000 − padding-bottom 12 − 24 − 2×33）。
pub const BOTTOM_TOP: f32 = 898.0;
/// 侧栏底栏按钮高度。
pub const BOTTOM_H: f32 = 33.0;

/// 顶栏（`--titlebar-height`）高度。
pub const TITLEBAR_H: f32 = 44.0;
/// 原版 `titleBarOverlay` 单个窗口按钮宽度（Windows 默认 46 CSS）。
pub const WINDOW_BUTTON_W: f32 = 46.0;
/// 三键总宽度（138 CSS）。
pub const WINDOW_BUTTONS_W: f32 = WINDOW_BUTTON_W * 3.0;
/// 三键条带左缘（1600 − 138 = 1462）。
pub const WINDOW_BUTTONS_X0: f32 = WINDOW_W - WINDOW_BUTTONS_W;

/// 有侧栏外壳的屏幕（其余屏没有可点击侧栏）。
pub const SIDEBAR_SCREENS: &[&str] = &[
    "wardrobe",
    "chat",
    "show-editor",
    "creation-canvas",
    "settings-models",
    "settings-runtime",
    "wallpaper-library",
    "task-center",
];

/// 顶栏覆盖三键的屏幕：六个外壳屏 + 我的壁纸 + 任务中心（弹层后面仍是同一外壳）
/// + 向导（`setup-head`）+ 音乐模式（弹窗后面仍是同一外壳，原版三键由 Windows
/// 覆盖在页面之上，模态不拦截）。
pub const TITLEBAR_SCREENS: &[&str] = &[
    "wardrobe",
    "chat",
    "show-editor",
    "creation-canvas",
    "settings-models",
    "settings-runtime",
    "wizard",
    "music-mode",
    "wallpaper-library",
    "task-center",
];

/// 一个 CSS 像素矩形（左闭右开，边界外不命中）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitRect {
    /// 左缘。
    pub x0: f32,
    /// 上缘。
    pub y0: f32,
    /// 右缘（不含）。
    pub x1: f32,
    /// 下缘（不含）。
    pub y1: f32,
}

impl HitRect {
    /// 构造矩形。
    pub const fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    /// 点是否在矩形内（左/上闭、右/下开）。
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }

    /// 矩形中心（命中测试用）。
    pub fn center(&self) -> (f32, f32) {
        ((self.x0 + self.x1) / 2.0, (self.y0 + self.y1) / 2.0)
    }

    /// 宽。
    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    /// 高。
    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }

    /// 转成 egui 矩形（`origin` = 窗口客户区左上角在 egui 点坐标中的位置）。
    pub fn to_egui(self, origin: egui::Pos2) -> egui::Rect {
        egui::Rect::from_min_max(
            origin + egui::vec2(self.x0, self.y0),
            origin + egui::vec2(self.x1, self.y1),
        )
    }
}

/// 侧栏导航项（顺序与绘制一致：5 个主导航 + 2 个底栏按钮）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavItem {
    /// 角色（→ wardrobe）。
    Characters,
    /// 聊天（→ chat）。
    Chat,
    /// 我的壁纸（→ wallpaper-library：桌面壁纸库页面）。
    Wallpapers,
    /// AI 创作（→ creation-canvas）。
    Creation,
    /// 演出工作室（→ show-editor）。
    ShowEditor,
    /// 任务中心（原版是覆盖在当前页之上的右侧抽屉；本工程按屏幕渲染）。
    Tasks,
    /// 设置（→ settings-models）。
    Settings,
}

impl NavItem {
    /// 全部 7 项（绘制/命中顺序）。
    pub const ALL: [Self; 7] = [
        Self::Characters,
        Self::Chat,
        Self::Wallpapers,
        Self::Creation,
        Self::ShowEditor,
        Self::Tasks,
        Self::Settings,
    ];

    /// 主导航 5 项。
    pub const NAV: [Self; NAV_COUNT] = [
        Self::Characters,
        Self::Chat,
        Self::Wallpapers,
        Self::Creation,
        Self::ShowEditor,
    ];

    /// 底栏 2 项。
    pub const BOTTOM: [Self; 2] = [Self::Tasks, Self::Settings];

    /// 逐字同各屏 `SIDEBAR_NAV` / `SIDEBAR_BOTTOM` 的绘制文案。
    pub fn label(self) -> &'static str {
        match self {
            Self::Characters => "角色",
            Self::Chat => "聊天",
            Self::Wallpapers => "我的壁纸",
            Self::Creation => "AI 创作",
            Self::ShowEditor => "演出工作室",
            Self::Tasks => "任务中心",
            Self::Settings => "设置",
        }
    }

    /// 点击后要切换到的屏幕 id；`None` = 本轮基线里没有对应屏幕。
    pub fn screen_id(self) -> Option<&'static str> {
        match self {
            Self::Characters => Some("wardrobe"),
            Self::Chat => Some("chat"),
            Self::Wallpapers => Some("wallpaper-library"),
            Self::Creation => Some("creation-canvas"),
            Self::ShowEditor => Some("show-editor"),
            // 原版是覆盖在当前页之上的右侧抽屉；本工程按屏幕渲染（底图为聊天页）。
            Self::Tasks => Some("task-center"),
            Self::Settings => Some("settings-models"),
        }
    }

    /// 没有对应屏幕时的产品原因（开发面板回执用）。当前 7 项都有目标屏。
    pub fn unavailable_reason(self) -> Option<&'static str> {
        None
    }

    /// 命中矩形（与各屏绘制几何一致）。
    pub fn rect(self) -> HitRect {
        if let Some(index) = Self::NAV.iter().position(|item| *item == self) {
            let y = NAV_TOP + NAV_PITCH * index as f32;
            return HitRect::new(SIDEBAR_X0, y, SIDEBAR_X1, y + NAV_H);
        }
        let index = Self::BOTTOM
            .iter()
            .position(|item| *item == self)
            .expect("NavItem 必属于主导航或底栏");
        let y = BOTTOM_TOP + BOTTOM_H * index as f32;
        HitRect::new(SIDEBAR_X0, y, SIDEBAR_X1, y + BOTTOM_H)
    }
}

/// 标题栏窗口三键（从左到右：最小化 / 最大化(还原) / 关闭）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowControl {
    /// 最小化。
    Minimize,
    /// 最大化 / 还原（按当前窗口状态切换）。
    MaximizeRestore,
    /// 关闭。
    Close,
}

impl WindowControl {
    /// 三键顺序（与 Windows 原生覆盖条一致）。
    pub const ALL: [Self; 3] = [Self::Minimize, Self::MaximizeRestore, Self::Close];

    /// 无障碍/开发面板文案。
    pub fn label(self) -> &'static str {
        match self {
            Self::Minimize => "最小化",
            Self::MaximizeRestore => "最大化 / 还原",
            Self::Close => "关闭",
        }
    }

    /// 命中矩形（原版 `titleBarOverlay` 的 3×46×44 条带）。
    pub fn rect(self) -> HitRect {
        let x0 = WINDOW_BUTTONS_X0 + WINDOW_BUTTON_W * self as usize as f32;
        HitRect::new(x0, 0.0, x0 + WINDOW_BUTTON_W, TITLEBAR_H)
    }
}

/// 外壳命中结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellHit {
    /// 侧栏导航项。
    Sidebar(NavItem),
    /// 标题栏窗口按钮。
    Window(WindowControl),
}

/// 是否是有侧栏的屏幕。
pub fn screen_has_sidebar(screen_id: &str) -> bool {
    SIDEBAR_SCREENS.contains(&screen_id)
}

/// 是否是顶栏三键可用的屏幕。
pub fn screen_has_titlebar(screen_id: &str) -> bool {
    TITLEBAR_SCREENS.contains(&screen_id)
}

/// 侧栏命中（不考虑屏幕）。
pub fn sidebar_at(x: f32, y: f32) -> Option<NavItem> {
    NavItem::ALL
        .iter()
        .copied()
        .find(|item| item.rect().contains(x, y))
}

/// 标题栏三键命中（不考虑屏幕）。
pub fn window_control_at(x: f32, y: f32) -> Option<WindowControl> {
    WindowControl::ALL
        .iter()
        .copied()
        .find(|control| control.rect().contains(x, y))
}

/// 纯命中测试：窗口三键优先，其次侧栏（两块区域不重叠）。
pub fn hit_test(x: f32, y: f32) -> Option<ShellHit> {
    if let Some(control) = window_control_at(x, y) {
        return Some(ShellHit::Window(control));
    }
    sidebar_at(x, y).map(ShellHit::Sidebar)
}

/// 带屏幕门控的命中测试：当前屏没有对应外壳时返回 `None`。
pub fn hit_test_for_screen(screen_id: &str, x: f32, y: f32) -> Option<ShellHit> {
    match hit_test(x, y)? {
        ShellHit::Sidebar(_) if !screen_has_sidebar(screen_id) => None,
        ShellHit::Window(_) if !screen_has_titlebar(screen_id) => None,
        hit => Some(hit),
    }
}

/// 把命中区注册成**不可见**的 egui 点击控件，返回本帧点击到的动作。
///
/// 只在交互模式由 `main.rs` 调用；截图模式没有点击事件。命中区矩形与屏幕上已经
/// 画好的侧栏/顶栏几何共用同一组常量，不绘制任何东西。
///
/// 调用方需要保证 `ui` 的裁剪矩形覆盖整窗（`CentralPanel` 默认有 8pt 内边距，
/// 交互模式的 `main.rs` 会显式 `set_clip_rect` 到整窗），否则贴边的按钮会被裁掉。
pub fn interact(ui: &egui::Ui, screen_id: &str) -> Option<ShellHit> {
    let origin = ui.ctx().content_rect().min;
    let mut clicked = None;

    let mut register = |rect: HitRect, id: egui::Id, hit: ShellHit| {
        let response = ui
            .interact(rect.to_egui(origin), id, egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            clicked = Some(hit);
        }
    };

    if screen_has_sidebar(screen_id) {
        for item in NavItem::ALL {
            register(
                item.rect(),
                ui.scope_id().with(("too-shell-sidebar", item.label())),
                ShellHit::Sidebar(item),
            );
        }
    }
    if screen_has_titlebar(screen_id) {
        for control in WindowControl::ALL {
            register(
                control.rect(),
                ui.scope_id().with(("too-shell-window", control.label())),
                ShellHit::Window(control),
            );
        }
    }
    clicked
}

/// 屏幕 id 是否在注册表里（测试/诊断用）。
pub fn screen_is_registered(screen_id: &str) -> bool {
    screens::find_screen(screen_id).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 已映射的侧栏项：中心点命中对应项，并路由到正确屏幕。
    #[test]
    fn mapped_sidebar_centers_route_to_target_screens() {
        let expected = [
            (NavItem::Characters, "wardrobe"),
            (NavItem::Chat, "chat"),
            (NavItem::Wallpapers, "wallpaper-library"),
            (NavItem::Creation, "creation-canvas"),
            (NavItem::ShowEditor, "show-editor"),
            (NavItem::Tasks, "task-center"),
            (NavItem::Settings, "settings-models"),
        ];
        for (item, target) in expected {
            let (x, y) = item.rect().center();
            assert_eq!(
                hit_test(x, y),
                Some(ShellHit::Sidebar(item)),
                "{} 中心点应命中",
                item.label()
            );
            assert_eq!(item.screen_id(), Some(target), "{} 的目标屏", item.label());
            assert!(
                screen_is_registered(target),
                "目标屏 {target} 未注册（--list-screens 对照）"
            );
        }
    }

    /// 我的壁纸已迁移为独立屏幕（与任务中心一样没有「无屏」项了）。
    #[test]
    fn every_sidebar_item_routes_to_a_screen() {
        assert_eq!(
            NavItem::Wallpapers.screen_id(),
            Some("wallpaper-library"),
            "我的壁纸应路由到壁纸库屏"
        );
        for item in NavItem::ALL {
            let (x, y) = item.rect().center();
            assert_eq!(hit_test(x, y), Some(ShellHit::Sidebar(item)));
            assert!(item.screen_id().is_some(), "{} 没有目标屏", item.label());
            assert!(item.unavailable_reason().is_none());
        }
    }

    /// 7 个侧栏项中心点全部可命中（含底栏两项）。
    #[test]
    fn every_sidebar_center_is_hit() {
        for item in NavItem::ALL {
            let (x, y) = item.rect().center();
            assert_eq!(hit_test(x, y), Some(ShellHit::Sidebar(item)));
        }
    }

    /// 侧栏边界外/行间隙不命中（命中矩形左闭右开）。
    #[test]
    fn sidebar_boundaries_do_not_hit() {
        assert_eq!(hit_test(SIDEBAR_X0 - 0.01, 60.0), None);
        assert_eq!(hit_test(SIDEBAR_X1, 60.0), None);
        assert_eq!(hit_test(100.0, NAV_TOP - 0.01), None);
        // 第一行 58..96，第二行 100..138：96..100 是 4px gap。
        assert_eq!(hit_test(100.0, 96.0), None);
        assert_eq!(hit_test(100.0, 99.99), None);
        assert_eq!(
            hit_test(100.0, 100.0),
            Some(ShellHit::Sidebar(NavItem::Chat))
        );
        // 主导航最后一行结束 264，底栏从 898 开始：中间是项目/演出列表区。
        assert_eq!(hit_test(100.0, 500.0), None);
        assert_eq!(hit_test(100.0, 897.99), None);
        assert_eq!(
            hit_test(100.0, 898.0),
            Some(ShellHit::Sidebar(NavItem::Tasks))
        );
        // 设置按钮结束于 964；底部 padding 不再命中。
        assert_eq!(
            hit_test(100.0, 963.99),
            Some(ShellHit::Sidebar(NavItem::Settings))
        );
        assert_eq!(hit_test(100.0, 964.0), None);
        assert_eq!(hit_test(100.0, WINDOW_H), None);
    }

    /// 三个窗口键中心点命中的顺序/语义与原生覆盖条一致。
    #[test]
    fn window_control_centers_hit_expected_buttons() {
        let expected = [
            (WindowControl::Minimize, "最小化"),
            (WindowControl::MaximizeRestore, "最大化 / 还原"),
            (WindowControl::Close, "关闭"),
        ];
        for (control, label) in expected {
            let (x, y) = control.rect().center();
            assert_eq!(hit_test(x, y), Some(ShellHit::Window(control)));
            assert_eq!(control.label(), label);
        }
    }

    /// 窗口键的精确几何：1462..1508 / 1508..1554 / 1554..1600，高 44。
    #[test]
    fn window_control_rects_match_titlebar_overlay_strip() {
        assert_eq!(
            WindowControl::Minimize.rect(),
            HitRect::new(1462.0, 0.0, 1508.0, 44.0)
        );
        assert_eq!(
            WindowControl::MaximizeRestore.rect(),
            HitRect::new(1508.0, 0.0, 1554.0, 44.0)
        );
        assert_eq!(
            WindowControl::Close.rect(),
            HitRect::new(1554.0, 0.0, 1600.0, 44.0)
        );
        assert_eq!(WINDOW_BUTTONS_X0, 1462.0);
        assert_eq!(WINDOW_BUTTONS_W, 138.0);
    }

    /// 窗口键边界外不命中：条带左边、右缘、下缘、y<0 都不能误触。
    #[test]
    fn window_control_boundaries_do_not_hit() {
        assert_eq!(hit_test(1461.99, 22.0), None);
        assert_eq!(
            hit_test(1462.0, 22.0),
            Some(ShellHit::Window(WindowControl::Minimize))
        );
        assert_eq!(
            hit_test(1507.99, 22.0),
            Some(ShellHit::Window(WindowControl::Minimize))
        );
        assert_eq!(
            hit_test(1508.0, 22.0),
            Some(ShellHit::Window(WindowControl::MaximizeRestore))
        );
        assert_eq!(
            hit_test(1554.0, 22.0),
            Some(ShellHit::Window(WindowControl::Close))
        );
        assert_eq!(
            hit_test(1599.99, 43.99),
            Some(ShellHit::Window(WindowControl::Close))
        );
        assert_eq!(hit_test(WINDOW_W, 22.0), None);
        assert_eq!(hit_test(1500.0, 44.0), None);
        assert_eq!(hit_test(1500.0, -0.1), None);
    }

    /// 侧栏与窗口键是互斥区域（顶部 y<44 只有窗口键；侧栏从 y=58 开始）。
    #[test]
    fn sidebar_and_window_controls_do_not_overlap() {
        for item in NavItem::ALL {
            let rect = item.rect();
            assert!(rect.y0 >= TITLEBAR_H, "{} 与顶栏重叠", item.label());
            assert!(rect.x1 <= 224.0);
        }
        for control in WindowControl::ALL {
            assert!(control.rect().x0 >= 1462.0);
            assert_eq!(control.rect().y1, TITLEBAR_H);
        }
    }

    /// 屏幕门控：只有画了侧栏的屏能点侧栏；只有画了 44px 顶栏的屏能点三键。
    #[test]
    fn hit_test_is_gated_by_screen() {
        let (sx, sy) = NavItem::Chat.rect().center();
        let (wx, wy) = WindowControl::Close.rect().center();

        assert_eq!(
            hit_test_for_screen("chat", sx, sy),
            Some(ShellHit::Sidebar(NavItem::Chat))
        );
        // 向导没有侧栏。
        assert_eq!(hit_test_for_screen("wizard", sx, sy), None);
        // 悬浮球/猜拳是独立窗口示意，没有主窗口三键。
        assert_eq!(hit_test_for_screen("floating-ball", wx, wy), None);
        assert_eq!(hit_test_for_screen("rps", wx, wy), None);
        // 向导/音乐模式仍有主窗口顶栏三键。
        assert_eq!(
            hit_test_for_screen("wizard", wx, wy),
            Some(ShellHit::Window(WindowControl::Close))
        );
        assert_eq!(
            hit_test_for_screen("music-mode", wx, wy),
            Some(ShellHit::Window(WindowControl::Close))
        );
        // 任务中心是聊天页之上的抽屉：底图仍是同一外壳，侧栏与顶栏三键都可用。
        assert_eq!(
            hit_test_for_screen("task-center", sx, sy),
            Some(ShellHit::Sidebar(NavItem::Chat))
        );
        assert_eq!(
            hit_test_for_screen("task-center", wx, wy),
            Some(ShellHit::Window(WindowControl::Close))
        );

        for def in screens::SCREENS {
            let want_sidebar = SIDEBAR_SCREENS.contains(&def.id);
            let want_titlebar = TITLEBAR_SCREENS.contains(&def.id);
            assert_eq!(
                screen_has_sidebar(def.id),
                want_sidebar,
                "{} 的侧栏门控",
                def.id
            );
            assert_eq!(
                screen_has_titlebar(def.id),
                want_titlebar,
                "{} 的顶栏门控",
                def.id
            );
        }
    }

    /// 命中文案必须逐字等于六块外壳屏绘制代码里的 `SIDEBAR_NAV` / `SIDEBAR_BOTTOM`。
    ///
    /// 这是「命中区域与已渲染几何一致」的文案侧守卫；几何常数见本模块文档与
    /// 各屏 `draw_sidebar` 的 `58.0 + 42.0 * i as f32` 等绘制式。
    #[test]
    fn labels_match_drawn_screen_constants() {
        let nav: Vec<&str> = NavItem::NAV.iter().map(|item| item.label()).collect();
        let bottom: Vec<&str> = NavItem::BOTTOM.iter().map(|item| item.label()).collect();
        // show-editor 的底栏文案是两个独立常量（没有 `SIDEBAR_BOTTOM` 数组）。
        let show_editor_bottom = [crate::show_editor::T_TASKS, crate::show_editor::T_SETTINGS];
        let cases: [(&str, &[&str], &[&str]); 7] = [
            (
                "chat",
                crate::chat::SIDEBAR_NAV,
                crate::chat::SIDEBAR_BOTTOM,
            ),
            (
                "wardrobe",
                crate::wardrobe::SIDEBAR_NAV,
                crate::wardrobe::SIDEBAR_BOTTOM,
            ),
            (
                "show-editor",
                crate::show_editor::SIDEBAR_NAV,
                &show_editor_bottom,
            ),
            (
                "creation-canvas",
                crate::creation_canvas::SIDEBAR_NAV,
                crate::creation_canvas::SIDEBAR_BOTTOM,
            ),
            (
                "settings-models",
                crate::settings_models::SIDEBAR_NAV,
                crate::settings_models::SIDEBAR_BOTTOM,
            ),
            (
                "settings-runtime",
                crate::runtime_settings::SIDEBAR_NAV,
                crate::runtime_settings::SIDEBAR_BOTTOM,
            ),
            (
                "wallpaper-library",
                crate::wallpaper_library::SIDEBAR_NAV,
                crate::wallpaper_library::SIDEBAR_BOTTOM,
            ),
        ];
        for (module, drawn_nav, drawn_bottom) in cases {
            assert_eq!(nav, drawn_nav, "{module} 的主导航文案与命中项不一致");
            assert_eq!(bottom, drawn_bottom, "{module} 的底栏文案与命中项不一致");
        }
    }

    /// 侧栏几何自洽：行距/行高/底栏位置都由绘制规格推出。
    #[test]
    fn sidebar_geometry_fits_shell() {
        // 224 宽侧栏：padding-left 9 + 内容 205.2 + 边框 0.8，右缘 214.2。
        assert_eq!(SIDEBAR_X0, 9.0);
        assert_eq!(SIDEBAR_X1, 224.0 - 9.0 - 0.8);
        // 顶栏 44 + 侧栏 padding-top 14。
        assert_eq!(NAV_TOP, TITLEBAR_H + 14.0);
        // 5 行 = 38 + 4×42，最后一行结束于 264（与绘制一致）。
        let last = NavItem::NAV[NAV_COUNT - 1].rect();
        assert_eq!(last.y0, 58.0 + 42.0 * 4.0);
        assert_eq!(last.y1, 264.0);
        // 底栏：1000 − 12（侧栏 padding-bottom）− 24（底栏 padding-bottom）− 2×33。
        assert_eq!(BOTTOM_TOP, WINDOW_H - 12.0 - 24.0 - 2.0 * BOTTOM_H);
        let settings = NavItem::Settings.rect();
        assert_eq!(settings.y1, 964.0);
        // 底栏按钮与设置 active 绘制块（rect(9,931,214.2,964)）完全一致。
        assert_eq!(settings, HitRect::new(9.0, 931.0, 214.2, 964.0));
        // 命中区不超过侧栏。
        for item in NavItem::ALL {
            assert_eq!(item.rect().x0, SIDEBAR_X0);
            assert_eq!(item.rect().x1, SIDEBAR_X1);
        }
    }
}
