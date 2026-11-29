//! too-desktop-egui 库：主题引擎、屏幕注册表、截图采集、逐像素对比（pxdiff）。
//!
//! bin 入口：
//! - `too-desktop-egui`（`src/main.rs`）：egui 桌面壳，支持 `--screenshot` 采集。
//! - `pxdiff`（`src/bin/pxdiff.rs`）：逐像素截图对比工具。

pub mod capture;
pub mod chat;
pub mod chat_live;
pub mod creation_canvas;
pub mod creation_canvas_live;
pub mod creation_canvas_worker;
pub mod desktop_media;
pub mod egui_pen;
pub mod events_demo;
pub mod floating_ball;
pub mod floating_ball_window;
#[cfg(test)]
mod galley_debug;
pub mod logic;
pub mod media_demo;
pub mod media_worker;
pub mod mem_profile;
pub mod model_worker;
pub mod music_mode;
pub mod overlay;
pub mod overlay_demo;
pub mod pixels;
pub mod pxdiff;
pub mod rps;
pub mod runtime_settings;
pub mod screens;
pub mod settings_models;
pub mod shell_nav;
pub mod show_editor;
pub mod show_editor_live;
pub mod show_editor_worker;
pub mod skia_painter;
pub mod task_center;
pub mod task_center_live;
pub mod task_center_worker;
pub mod theme;
pub mod tray;
pub mod wallpaper_library;
pub mod wallpaper_live;
pub mod wardrobe;
pub mod wardrobe_live;
pub mod window;
pub mod wizard;
