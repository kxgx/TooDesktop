//! GUI 模块：安装器（Skia 自绘）与卸载器（egui 控件）两个 eframe 应用。

pub mod installer_app;
pub mod uninstall_app;

pub use installer_app::run_installer;
pub use uninstall_app::run_uninstaller;

use std::path::PathBuf;

/// 安装器启动参数（由 bin 解析后传入）。
#[derive(Debug, Clone)]
pub struct InstallerStart {
    pub initial_dir: PathBuf,
    pub initial_options: crate::ui::UiOptions,
}

impl InstallerStart {
    pub fn new(initial_dir: PathBuf) -> Self {
        Self {
            initial_dir,
            initial_options: crate::ui::UiOptions::default(),
        }
    }
}

/// 卸载器启动参数。
#[derive(Debug, Clone)]
pub struct UninstallerStart {
    pub install_dir: PathBuf,
}
