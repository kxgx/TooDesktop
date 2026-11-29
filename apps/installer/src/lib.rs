//! TooDesktop Windows 安装器 / 卸载器核心库。
//!
//! - 安装器页面与主程序同源：`Theme` 令牌来自内嵌 `docs/theme.json`，绘制走
//!   `too_desktop_egui::skia_painter::Painter`，字体/字标/图标与主程序同一份资产。
//! - 本库只做纯逻辑与 Win32 封装；GUI 在 `gui` 模块，两个 bin 分别是安装器与卸载器。
//! - `--setup-shot` 用与窗口帧完全相同的 `ui::draw_page` 离屏渲染，作为风格证据。

pub mod args;
pub mod fs;
pub mod gui;
pub mod install;
pub mod paths;
pub mod payload;
pub mod theme_embed;
pub mod ui;
pub mod uninstall;
pub mod win;

#[cfg(test)]
mod test_support;

/// 产品名（显示名、快捷方式、卸载项）。
pub const PRODUCT_NAME: &str = "TooDesktop";
/// 与主程序 crate 版本一致（打包脚本/CI 校验）。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// 主程序单实例命名互斥体（`src/window.rs`）。安装/卸载前用它探测运行中实例。
pub const MUTEX_NAME: &str = too_desktop_egui::window::MUTEX_NAME;
/// 卸载注册表项（HKCU）。
pub const UNINSTALL_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\TooDesktop";
/// 安装目录内卸载器文件名。
pub const UNINSTALLER_FILE_NAME: &str = "too-desktop-uninstall.exe";
/// 安装目录内主程序文件名。
pub const APP_FILE_NAME: &str = "TooDesktop.exe";

/// CI / 报告用的嵌入标记：在检查 Setup exe 字节时搜索。
pub const INSTALLER_MARKER: &str = concat!("TOODESKTOP-INSTALLER-V", env!("CARGO_PKG_VERSION"));
/// payload 嵌入标记（版本与安装器一致）。
pub const PAYLOAD_MARKER: &str = concat!("TOODESKTOP-SETUP-PAYLOAD-V", env!("CARGO_PKG_VERSION"));
/// 卸载器嵌入标记。
pub const UNINSTALLER_MARKER: &str = concat!("TOODESKTOP-UNINSTALLER-V", env!("CARGO_PKG_VERSION"));
