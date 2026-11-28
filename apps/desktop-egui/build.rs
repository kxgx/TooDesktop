//! 把原版品牌图标嵌入 `too-desktop-egui.exe` 的 Win32 资源。
//!
//! 图标源固定为仓库根 `resources/branding/TooDesktop.ico`——与 Electron 版
//! `electron-builder.yml` 的 `win.icon`、主窗口 `icon` 指向同一个文件，
//! 不复制、不重新生成。资源编译器由 `embed-resource` 自动定位
//! （Windows MSVC 为 Windows SDK 的 `rc.exe`）。
//!
//! 只给 `too-desktop-egui` 这一个 bin 链接图标，`pxdiff` 等辅助 bin 不带资源。
//!
//! 字标/勾选符号用到的微软系统字体（Segoe UI Variable / Segoe UI Bold / Segoe UI Symbol）
//! **不嵌入、不入库**：它们在运行时从用户自己的 `%WINDIR%\Fonts` 读取（见
//! `src/skia_painter/fonts.rs` 的 `system_font`）。这样仓库与发行包都不包含这些
//! 许可禁止再分发的字体数据；缺失时回退开源字体。

use std::env;

fn main() {
    // .rc 与 .ico 任一变化都重新编译资源；路径相对于 crate 根（apps/desktop-egui）。
    println!("cargo:rerun-if-changed=icon.rc");
    println!("cargo:rerun-if-changed=../../resources/branding/TooDesktop.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    match embed_resource::compile_for("icon.rc", ["too-desktop-egui"], embed_resource::NONE) {
        embed_resource::CompilationResult::Ok => {}
        embed_resource::CompilationResult::NotWindows => {}
        // 非 Windows 之外的失败（找不到 rc.exe / 资源编译失败 / 未尝试）
        // 必须让构建失败，避免静默产出没有图标的 exe。
        other => panic!("嵌入 resources/branding/TooDesktop.ico 失败: {other}"),
    }
}
