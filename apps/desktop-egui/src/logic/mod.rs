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

pub mod agent_service;
pub mod api;
pub mod archive;
pub mod assets;
pub mod characters;
pub mod chat;
pub mod core;
pub mod desktop;
pub mod diagnostics;
pub mod download;
pub mod editing;
pub mod events;
pub mod generation;
pub mod job;
pub mod lively;
pub mod media;
pub mod memory;
pub mod model_bridge;
pub mod models;
pub mod native;
pub mod playback;
pub mod runtime;
pub mod sidecar;
pub mod store;
pub mod upstream_import;
pub mod voice;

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
///
/// 比较用 [`normalize_path`]：`canonicalize` 在路径不存在时会退化为原样返回，Windows 上
/// 还能带/不带 `\\?\` 前缀（CI 上测试用的 target 内路径不存在时就会）。直接比较 canonical
/// 结果会因此产生假阴性，所以统一去前缀、换分隔符、转小写后再按组件比较。
pub(crate) fn exe_in_repo(exe: &Path, root: Option<&Path>) -> bool {
    let Some(root) = root else {
        return false;
    };
    let target = normalize_path(&root.join("apps").join("desktop-egui").join("target"));
    normalize_path(exe).starts_with(target)
}

/// 规范化路径用于「同一路径」比较：能 canonicalize 就 canonicalize，然后去掉 Windows
/// `\\?\` 前缀、统一 `\` 分隔符并转小写（Windows 路径大小写不敏感）。
pub(crate) fn normalize_path(path: &Path) -> PathBuf {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let text = resolved.to_string_lossy();
    let stripped = text.strip_prefix("\\\\?\\").unwrap_or(&text);
    PathBuf::from(stripped.replace('/', "\\").to_lowercase())
}

/// 测试专用：把已打开的文件标记为 NTFS 稀疏文件并设置逻辑长度。
///
/// `File::set_len` 在 NTFS 上**不会**自动标稀疏，按真实模型大小造测试文件会实际分配
/// 磁盘（实测一次 `cargo test` 写了 79 GB，把 14 GB 的 CI runner 撑爆）。
/// 先发 `FSCTL_SET_SPARSE`，之后长度只是逻辑字节数，磁盘占用可忽略。
#[cfg(test)]
pub(crate) fn sparse_len(file: &std::fs::File, bytes: u64) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn DeviceIoControl(
                handle: *mut std::ffi::c_void,
                code: u32,
                in_buffer: *mut std::ffi::c_void,
                in_length: u32,
                out_buffer: *mut std::ffi::c_void,
                out_length: u32,
                returned: *mut u32,
                overlapped: *mut std::ffi::c_void,
            ) -> i32;
        }
        const FSCTL_SET_SPARSE: u32 = 0x0009_00C4;
        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle() as *mut _,
                FSCTL_SET_SPARSE,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    file.set_len(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_detection_does_not_require_the_exe_to_exist() {
        // CI 上测试用的 target 内发布产物不一定存在；dev 判定不能依赖文件存在。
        let root = Path::new(r"C:\repo");
        assert!(exe_in_repo(
            &root.join("apps/desktop-egui/target/release/too-desktop-egui.exe"),
            Some(root)
        ));
        assert!(exe_in_repo(
            &root.join("apps/desktop-egui/target/debug/deps/too_desktop_egui-abc.exe"),
            Some(root)
        ));
        assert!(!exe_in_repo(
            &root.join("install/TooDesktop.exe"),
            Some(root)
        ));
        assert!(!exe_in_repo(
            &root.join("apps/desktop-egui/target/release/x.exe"),
            None
        ));
    }

    #[test]
    fn normalize_path_strips_windows_prefix_and_case() {
        let normalized = normalize_path(Path::new(r"C:\Repo\Apps\Desktop-Egui\Target"));
        assert_eq!(
            normalized,
            PathBuf::from(r"c:\repo\apps\desktop-egui\target")
        );
    }
}
