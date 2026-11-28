//! 屏幕注册表与占位路由壳：列出各目标屏幕，逐屏渲染占位骨架或像素级复刻屏。
//!
//! 迁移状态（见 `docs/skia-screen-migration-guide.md`）：
//! - `skia: Some(...)` 的屏幕**整屏由 Skia GPU 画笔绘制**（egui 只负责窗口/布局/输入/
//!   `PaintCallback` 挂载）；
//! - `skia: None` 的屏幕仍是 egui 画笔（目前只剩占位骨架屏）。
//!
//! 截图对比基建阶段只做「空壳路由」：每个屏幕渲染稳定的占位骨架
//! （标题条 + 分区占位块 + 主题令牌色卡），保证逐像素对比有确定性内容。

use crate::skia_painter::live::{ScreenDraw, SkiaHost};
use crate::theme::{corner_radius, margin, Theme, ThemeApplyReport};

/// 屏幕定义。
///
/// 只对 `id` 实现 `PartialEq`（函数指针不参与比较，见 `unpredictable_function_pointer_comparisons`）。
#[derive(Debug, Clone, Copy)]
pub struct ScreenDef {
    /// 路由 id（`--screen` 参数取值）。
    pub id: &'static str,
    /// 中文名称（开发面板显示）。
    pub label: &'static str,
    /// 一句话说明。
    pub note: &'static str,
    /// Skia 整屏绘制函数（`None` = 仍用 egui 画笔）。
    pub skia: Option<ScreenDraw>,
    /// 像素验收参考图（仓库根相对路径；`None` = 无参考图）。
    pub reference: Option<&'static str>,
}

impl PartialEq for ScreenDef {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for ScreenDef {}

/// 全部目标屏幕（顺序即开发面板顺序）。
pub const SCREENS: &[ScreenDef] = &[
    ScreenDef {
        id: "chat",
        label: "主窗口聊天",
        note: "会话列表 + 消息流 + 输入区的主窗口壳",
        skia: Some(crate::chat::draw),
        reference: Some("docs/pixel-ref/chat-dark.png"),
    },
    ScreenDef {
        id: "wardrobe",
        label: "衣橱",
        note: "装扮图库 + 姿态预览 + 小物搭配壳",
        skia: Some(crate::wardrobe::draw),
        reference: Some("docs/pixel-ref/wardrobe-dark.png"),
    },
    ScreenDef {
        id: "show-editor",
        label: "演出编辑器",
        note: "时间线 + 舞台预览 + 素材轨道壳",
        skia: Some(crate::show_editor::draw),
        reference: Some("docs/pixel-ref/show-editor-dark.png"),
    },
    ScreenDef {
        id: "creation-canvas",
        label: "创作画布",
        note: "AI 创作：节点画布 + 生成合成器 + 缩放工具",
        skia: Some(crate::creation_canvas::draw),
        reference: Some("docs/pixel-ref/creation-canvas-dark.png"),
    },
    ScreenDef {
        id: "settings-models",
        label: "设置-模型",
        note: "模型列表 + 导入/校验 + 硬件占用壳",
        skia: Some(crate::settings_models::draw),
        reference: Some("docs/pixel-ref/settings-models-dark.png"),
    },
    ScreenDef {
        id: "settings-runtime",
        label: "设置-运行方式",
        note: "运行模式 + 启动项 + 诊断壳",
        skia: Some(crate::runtime_settings::draw),
        reference: Some("docs/pixel-ref/settings-runtime-dark.png"),
    },
    ScreenDef {
        id: "wizard",
        label: "向导",
        note: "首次启动分步引导壳",
        skia: Some(crate::wizard::draw),
        reference: Some("docs/pixel-ref/wizard-dark.png"),
    },
    ScreenDef {
        id: "floating-ball",
        label: "悬浮球",
        note: "桌面悬浮球展开态（球 + 聊聊面板，右下默认位）",
        skia: Some(crate::floating_ball::draw),
        reference: Some("docs/pixel-ref/floating-ball-dark.png"),
    },
    ScreenDef {
        id: "rps",
        label: "猜拳",
        note: "石头剪刀布游戏屏（控件窗 + 视频窗底色，默认开局态）",
        skia: Some(crate::rps::draw),
        reference: Some("docs/pixel-ref/rps-dark.png"),
    },
    ScreenDef {
        id: "music-mode",
        label: "音乐模式",
        note: "角色主页 + 音乐模式弹窗（默认态，无外部音频）",
        skia: Some(crate::music_mode::draw),
        reference: Some("docs/pixel-ref/music-mode-dark.png"),
    },
    ScreenDef {
        id: "wallpaper-library",
        label: "我的壁纸",
        note: "桌面壁纸库：类型筛选 + 搜索 + 内置壁纸缩略图网格",
        skia: Some(crate::wallpaper_library::draw),
        reference: Some("docs/pixel-ref/wallpaper-library-dark.png"),
    },
    ScreenDef {
        id: "task-center",
        label: "任务中心",
        note: "覆盖在聊天页之上的右侧任务抽屉（空任务默认态）",
        skia: Some(crate::task_center::draw),
        reference: Some("docs/pixel-ref/task-center-dark.png"),
    },
];

/// 按 id 查找屏幕（大小写不敏感，允许下划线/下划线连字符互换）。
pub fn find_screen(id: &str) -> Option<&'static ScreenDef> {
    let norm = |s: &str| s.trim().to_ascii_lowercase().replace('_', "-");
    let want = norm(id);
    SCREENS.iter().find(|s| norm(s.id) == want)
}

/// 默认屏幕。
pub fn default_screen() -> &'static ScreenDef {
    &SCREENS[0]
}

/// 渲染指定屏幕：已迁移的屏幕整屏交给 Skia，其余仍走 egui 画笔。
pub fn render_screen(ui: &mut egui::Ui, theme: &Theme, screen: &ScreenDef, skia: &SkiaHost) {
    // 已迁移到 Skia GPU 画笔的屏幕：egui 只挂 PaintCallback（布局/输入/命中仍在 egui）。
    if let Some(draw) = screen.skia {
        crate::mem_profile::log(&format!("render_screen {}", screen.id));
        skia.paint(ui, draw);
        return;
    }
    let c = &theme.colors;

    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(screen.label)
                .size(theme.typography.sizes.xl)
                .color(c.text_primary.to_egui())
                .strong(),
        );
        ui.label(
            egui::RichText::new(screen.id)
                .size(theme.typography.sizes.sm)
                .color(c.text_muted.to_egui())
                .monospace(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(screen.note)
                    .size(theme.typography.sizes.sm)
                    .color(c.text_secondary.to_egui()),
            );
        });
    });
    ui.add_space(theme.spacing.md);
    ui.separator();
    ui.add_space(theme.spacing.sm);

    // 三栏占位骨架
    let cols = 3;
    let gap = theme.spacing.md;
    let width = (ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32;
    ui.horizontal_top(|ui| {
        for (i, title) in ["侧栏", "主区", "面板"].iter().enumerate() {
            if i > 0 {
                ui.add_space(gap);
            }
            ui.allocate_ui_with_layout(
                egui::vec2(width, ui.available_height() * 0.62),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    placeholder_block(ui, theme, title, 6);
                },
            );
        }
    });

    ui.add_space(theme.spacing.lg);
    placeholder_block(ui, theme, "底部工具区", 1);
    ui.add_space(theme.spacing.lg);
    theme_swatches(ui, theme);
}

/// 占位块：标题 + N 条占位行。
fn placeholder_block(ui: &mut egui::Ui, theme: &Theme, title: &str, rows: usize) {
    let c = &theme.colors;
    egui::Frame::new()
        .fill(c.surface.to_egui())
        .stroke(egui::Stroke::new(1.0, c.border.to_egui()))
        .corner_radius(corner_radius(theme.radii.md))
        .inner_margin(margin(theme.spacing.md))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(title)
                    .size(theme.typography.sizes.lg)
                    .color(c.text_primary.to_egui()),
            );
            ui.add_space(theme.spacing.sm);
            for i in 0..rows {
                let w = ui.available_width() * (0.4 + 0.1 * ((i % 3) as f32));
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(w, theme.spacing.lg), egui::Sense::hover());
                ui.painter().rect_filled(
                    rect,
                    corner_radius(theme.radii.sm),
                    c.surface_alt.to_egui(),
                );
                ui.add_space(theme.spacing.xs);
            }
        });
}

/// 主题色卡：让截图对颜色令牌敏感，便于逐像素回归。
fn theme_swatches(ui: &mut egui::Ui, theme: &Theme) {
    let c = &theme.colors;
    ui.label(
        egui::RichText::new("主题色卡（颜色令牌回归用）")
            .size(theme.typography.sizes.sm)
            .color(c.text_secondary.to_egui()),
    );
    ui.add_space(theme.spacing.sm);
    ui.horizontal_wrapped(|ui| {
        let swatches = [
            ("background", c.background.to_egui()),
            ("surface", c.surface.to_egui()),
            ("surfaceAlt", c.surface_alt.to_egui()),
            ("primary", c.primary.to_egui()),
            ("primaryHover", c.primary_hover.to_egui()),
            ("accent", c.accent.to_egui()),
            ("border", c.border.to_egui()),
            ("danger", c.danger.to_egui()),
            ("warning", c.warning.to_egui()),
            ("success", c.success.to_egui()),
            ("info", c.info.to_egui()),
        ];
        for (name, color) in swatches {
            ui.vertical(|ui| {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(theme.spacing.xxl * 2.5, theme.spacing.xl),
                    egui::Sense::hover(),
                );
                ui.painter()
                    .rect_filled(rect, corner_radius(theme.radii.sm), color);
                ui.label(
                    egui::RichText::new(name)
                        .size(theme.typography.sizes.xs)
                        .color(c.text_muted.to_egui())
                        .monospace(),
                );
            });
        }
    });
}

/// 供 main.rs 打印的诊断信息。
pub fn describe_theme_report(report: &ThemeApplyReport, source: &str) -> String {
    format!(
        "主题: {}（来源: {}）；字体告警: {}",
        report.theme_name,
        source,
        if report.font_warnings.is_empty() {
            "无".to_string()
        } else {
            report.font_warnings.join("；")
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_target_screens_registered() {
        assert_eq!(SCREENS.len(), 12);
        let ids: Vec<&str> = SCREENS.iter().map(|s| s.id).collect();
        for expect in [
            "chat",
            "wardrobe",
            "show-editor",
            "creation-canvas",
            "settings-models",
            "settings-runtime",
            "wizard",
            "floating-ball",
            "rps",
            "music-mode",
            "wallpaper-library",
            "task-center",
        ] {
            assert!(ids.contains(&expect), "缺少屏幕 {expect}");
        }
    }

    #[test]
    fn find_screen_normalizes_case_and_separators() {
        assert_eq!(find_screen("Chat").unwrap().id, "chat");
        assert_eq!(find_screen("show_editor").unwrap().id, "show-editor");
        assert_eq!(find_screen(" MUSIC-MODE ").unwrap().id, "music-mode");
        assert!(find_screen("nope").is_none());
    }

    /// 「设置 → 模型」是本工程第一块迁移到 Skia GPU 画笔的屏幕：
    /// 必须有整屏绘制函数与像素验收参考图（`--skia-screen` 依赖它）。
    #[test]
    fn settings_models_is_skia_migrated() {
        let def = find_screen("settings-models").expect("settings-models 已注册");
        assert!(def.skia.is_some(), "settings-models 必须有 Skia 绘制函数");
        assert_eq!(
            def.reference,
            Some("docs/pixel-ref/settings-models-dark.png"),
            "settings-models 必须有像素验收参考图"
        );
    }

    /// 「主窗口聊天」是第二块迁移到 Skia GPU 画笔的屏幕（先例 settings-models）。
    #[test]
    fn chat_is_skia_migrated() {
        let def = find_screen("chat").expect("chat 已注册");
        assert!(def.skia.is_some(), "chat 必须有 Skia 绘制函数");
        assert_eq!(
            def.reference,
            Some("docs/pixel-ref/chat-dark.png"),
            "chat 必须有像素验收参考图"
        );
    }

    /// 「设置 → 运行方式」同样整屏由 Skia 绘制（与「设置 → 模型」同壳）。
    #[test]
    fn settings_runtime_is_skia_migrated() {
        let def = find_screen("settings-runtime").expect("settings-runtime 已注册");
        assert!(def.skia.is_some(), "settings-runtime 必须有 Skia 绘制函数");
        assert_eq!(
            def.reference,
            Some("docs/pixel-ref/settings-runtime-dark.png"),
            "settings-runtime 必须有像素验收参考图"
        );
    }

    /// 「衣橱 / 角色主页」整屏由 Skia 绘制（含三维舞台单帧位图与活动入口海报卡）。
    #[test]
    fn wardrobe_is_skia_migrated() {
        let def = find_screen("wardrobe").expect("wardrobe 已注册");
        assert!(def.skia.is_some(), "wardrobe 必须有 Skia 绘制函数");
        assert_eq!(
            def.reference,
            Some("docs/pixel-ref/wardrobe-dark.png"),
            "wardrobe 必须有像素验收参考图"
        );
    }

    /// 「首次启动配置向导」首屏由 Skia 绘制（`settings.setupDone=false` 时才出现）。
    #[test]
    fn wizard_is_skia_migrated() {
        let def = find_screen("wizard").expect("wizard 已注册");
        assert!(def.skia.is_some(), "wizard 必须有 Skia 绘制函数");
        assert_eq!(
            def.reference,
            Some("docs/pixel-ref/wizard-dark.png"),
            "wizard 必须有像素验收参考图"
        );
    }

    /// 「AI 创作画布」整屏由 Skia 绘制（React Flow 点阵/节点/连线 + 生成合成器）。
    #[test]
    fn creation_canvas_is_skia_migrated() {
        let def = find_screen("creation-canvas").expect("creation-canvas 已注册");
        assert!(def.skia.is_some(), "creation-canvas 必须有 Skia 绘制函数");
        assert_eq!(
            def.reference,
            Some("docs/pixel-ref/creation-canvas-dark.png"),
            "creation-canvas 必须有像素验收参考图"
        );
    }

    /// 「音乐模式」弹窗（角色主页上的 `MusicPanel` 默认态）由 Skia 绘制。
    #[test]
    fn music_mode_is_skia_migrated() {
        let def = find_screen("music-mode").expect("music-mode 已注册");
        assert!(def.skia.is_some(), "music-mode 必须有 Skia 绘制函数");
        assert_eq!(
            def.reference,
            Some("docs/pixel-ref/music-mode-dark.png"),
            "music-mode 必须有像素验收参考图"
        );
    }

    /// 「桌面悬浮球」整屏由 Skia 绘制（独立分层窗口：球 + 聊聊面板；桌面底色为合成用 --shell）。
    #[test]
    fn floating_ball_is_skia_migrated() {
        let def = find_screen("floating-ball").expect("floating-ball 已注册");
        assert!(def.skia.is_some(), "floating-ball 必须有 Skia 绘制函数");
        assert_eq!(
            def.reference,
            Some("docs/pixel-ref/floating-ball-dark.png"),
            "floating-ball 必须有像素验收参考图"
        );
    }

    /// 「石头剪刀布」游戏屏由 Skia 绘制（控件窗 252×336 + 视频窗底色，默认开局态）。
    #[test]
    fn rps_is_skia_migrated() {
        let def = find_screen("rps").expect("rps 已注册");
        assert!(def.skia.is_some(), "rps 必须有 Skia 绘制函数");
        assert_eq!(
            def.reference,
            Some("docs/pixel-ref/rps-dark.png"),
            "rps 必须有像素验收参考图"
        );
    }

    /// 「任务中心」抽屉由 Skia 绘制（聊天页底图 + 遮罩 + 右侧 390px 面板空任务态）。
    #[test]
    fn task_center_is_skia_migrated() {
        let def = find_screen("task-center").expect("task-center 已注册");
        assert!(def.skia.is_some(), "task-center 必须有 Skia 绘制函数");
        assert_eq!(
            def.reference,
            Some("docs/pixel-ref/task-center-dark.png"),
            "task-center 必须有像素验收参考图"
        );
    }

    /// 「我的壁纸」库页由 Skia 绘制（内置壁纸缩略图网格 + 类型筛选/搜索 + 播放条）。
    #[test]
    fn wallpaper_library_is_skia_migrated() {
        let def = find_screen("wallpaper-library").expect("wallpaper-library 已注册");
        assert!(def.skia.is_some(), "wallpaper-library 必须有 Skia 绘制函数");
        assert_eq!(
            def.reference,
            Some("docs/pixel-ref/wallpaper-library-dark.png"),
            "wallpaper-library 必须有像素验收参考图"
        );
    }

    /// 迁移进度守卫：其余屏幕尚未迁移时不得悄悄挂上 Skia 绘制函数（避免半成品进屏）。
    #[test]
    fn only_migrated_screens_are_skia_for_now() {
        for def in SCREENS {
            if !matches!(
                def.id,
                "settings-models"
                    | "chat"
                    | "settings-runtime"
                    | "wardrobe"
                    | "wizard"
                    | "creation-canvas"
                    | "show-editor"
                    | "music-mode"
                    | "floating-ball"
                    | "rps"
                    | "wallpaper-library"
                    | "task-center"
            ) {
                assert!(def.skia.is_none(), "{} 尚未迁移到 Skia 画笔", def.id);
            }
        }
    }

    /// 参考图是**本地验收基线**：发布仓库已按「测试用文件清理」移除 `docs/pixel-ref`，
    /// 因此只有在仓库里存在该目录时才校验路径有效（开发机保留基线）。
    #[test]
    fn reference_images_exist() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        if !root.join("docs/pixel-ref").is_dir() {
            eprintln!("跳过：docs/pixel-ref 不在仓库中（发布仓库已移除验收基线）");
            return;
        }
        for def in SCREENS {
            if let Some(rel) = def.reference {
                assert!(root.join(rel).is_file(), "{} 的参考图 {rel} 不存在", def.id);
            }
        }
    }
}
