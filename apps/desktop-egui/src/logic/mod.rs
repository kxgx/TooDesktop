//! 本机真实逻辑（P1）：too-core 桥 + 模型目录/状态。
//!
//! 这一层只做「读 + 调本机进程」，不持有 UI 状态；屏幕层（`settings_models`）负责
//! 首次加载、重新检测与按钮动作。规范来源：
//!
//! - too-core CLI：`native/too-core/README.md`、`packages/ai/core-bridge.ts`
//! - 模型清单/推荐/磁盘公式：`packages/ai/model-download.ts`、`config/local-models.json`
//! - 就绪检查与 `selected.json`：`packages/ai/{small-llm,voice-clone,local-image,model-import}.ts`
//! - 路径：`apps/desktop/main/index.ts`（开发态 `<repo>/.data/app`，打包态 `<exeDir>/data`）
//! - 桌面播放/壁纸/原生运行器：`packages/core/desktop-playback.ts`、
//!   `packages/integrations/{native,lively}.ts`（P4a：`native.rs`/`playback.rs`/`lively.rs`）

pub mod api;
pub mod archive;
pub mod assets;
pub mod characters;
pub mod chat;
pub mod core;
pub mod desktop;
pub mod diagnostics;
pub mod editing;
pub mod events;
pub mod generation;
pub mod lively;
pub mod media;
pub mod memory;
pub mod models;
pub mod native;
pub mod playback;
pub mod runtime;
pub mod sidecar;
pub mod store;

use std::path::{Path, PathBuf};

/// 仓库根（编译期 `CARGO_MANIFEST_DIR` 上两级）。打包后的机器上没有这个目录 → `None`。
pub(crate) fn repo_root() -> Option<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    root.is_dir().then_some(root)
}

/// 当前可执行文件路径（拿不到时返回空路径，后续按打包态处理）。
pub(crate) fn current_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

/// `exe` 是否是开发构建（位于 `<repo>/apps/desktop-egui/target/`，`cargo run` / `cargo test`）。
///
/// 只有开发构建才把数据目录放到 `<repo>/.data/app`；复制到仓库内 `install/` 或安装目录的
/// 发行版 exe 都按 `<exeDir>/data` 解析（与 Electron 打包态 `appDir/data` 一致）。
pub(crate) fn exe_in_repo(exe: &Path, root: Option<&Path>) -> bool {
    let Some(root) = root else {
        return false;
    };
    let canonical = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let target = canonical(&root.join("apps").join("desktop-egui").join("target"));
    canonical(exe).starts_with(target)
}
