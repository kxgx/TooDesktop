//! 屏幕注册表与占位路由壳：列出各目标屏幕，逐屏渲染占位骨架。
//!
//! 截图对比基建阶段只做「空壳路由」：每个屏幕渲染稳定的占位骨架
//! （标题条 + 分区占位块 + 主题令牌色卡），保证逐像素对比有确定性内容。

use crate::theme::{corner_radius, margin, Theme, ThemeApplyReport};

/// 屏幕定义。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenDef {
    /// 路由 id（`--screen` 参数取值）。
    pub id: &'static str,
    /// 中文名称（开发面板显示）。
    pub label: &'static str,
    /// 一句话说明。
    pub note: &'static str,
}

/// 全部目标屏幕（顺序即开发面板顺序）。
pub const SCREENS: &[ScreenDef] = &[
    ScreenDef {
        id: "chat",
        label: "主窗口聊天",
        note: "会话列表 + 消息流 + 输入区的主窗口壳",
    },
    ScreenDef {
        id: "wardrobe",
        label: "衣橱",
        note: "装扮图库 + 姿态预览 + 小物搭配壳",
    },
    ScreenDef {
        id: "show-editor",
        label: "演出编辑器",
        note: "时间线 + 舞台预览 + 素材轨道壳",
    },
    ScreenDef {
        id: "creation-canvas",
        label: "创作画布",
        note: "无限画布 + 图层 + 工具条壳",
    },
    ScreenDef {
        id: "settings-models",
        label: "设置-模型",
        note: "模型列表 + 导入/校验 + 硬件占用壳",
    },
    ScreenDef {
        id: "settings-runtime",
        label: "设置-运行方式",
        note: "运行模式 + 启动项 + 诊断壳",
    },
    ScreenDef {
        id: "wizard",
        label: "向导",
        note: "首次启动分步引导壳",
    },
    ScreenDef {
        id: "floating-ball",
        label: "悬浮球",
        note: "桌面悬浮球展开态壳",
    },
    ScreenDef {
        id: "rps",
        label: "猜拳",
        note: "石头剪刀布小游戏壳",
    },
    ScreenDef {
        id: "music-mode",
        label: "音乐模式",
        note: "播放器 + 可视化 + 队列壳",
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

/// 渲染指定屏幕的占位骨架。
pub fn render_screen(ui: &mut egui::Ui, theme: &Theme, screen: &ScreenDef) {
    // 「主窗口聊天」为像素级复刻屏（★最高优先），整屏由专用模块绘制。
    if screen.id == "chat" {
        crate::chat::render(ui);
        return;
    }
    // 「设置 → 模型」为像素级复刻屏（★最高优先），整屏由专用模块绘制。
    if screen.id == "settings-models" {
        crate::settings_models::render(ui);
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
    fn ten_target_screens_registered() {
        assert_eq!(SCREENS.len(), 10);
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
}
