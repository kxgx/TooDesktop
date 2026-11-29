//! 卸载流程：删除快捷方式、HKCU 卸载项与安装目录文件；默认保留 `<install>\data`。
//!
//! 卸载器自身正在运行，不能删除自己的 exe：先删其它文件，再由 cleanup 子进程
//! （见 [`crate::win::spawn_self_cleanup`]）在父进程退出后删剩余文件与目录。
//! 删除前有安全边界：目标必须「像安装目录」（含 `TooDesktop.exe` 或卸载器 exe）。

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::install::{KnownFolders, SystemOps};
use crate::paths::{self, PathProblem, SystemDirs};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UninstallConfig {
    pub install_dir: PathBuf,
    pub delete_data: bool,
    pub silent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UninstallReport {
    pub install_dir: PathBuf,
    pub files_removed: u64,
    pub bytes_freed: u64,
    pub data_preserved: bool,
    pub shortcuts_removed: usize,
    pub registry_removed: bool,
    /// 卸载器 exe 位于安装目录：需要 cleanup 子进程收尾。
    pub needs_cleanup: bool,
    pub warnings: Vec<String>,
    pub elapsed_ms: u128,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UninstallError {
    InvalidPath(PathProblem),
    AlreadyRunning(String),
    NotAnInstallDir,
    Io(String),
}

impl UninstallError {
    pub fn exit_code(&self) -> i32 {
        match self {
            UninstallError::AlreadyRunning(_) => 3,
            UninstallError::InvalidPath(_) | UninstallError::NotAnInstallDir => 4,
            UninstallError::Io(_) => 6,
        }
    }
}

impl std::fmt::Display for UninstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UninstallError::InvalidPath(e) => write!(f, "卸载路径不可用：{e}"),
            UninstallError::AlreadyRunning(what) => {
                write!(f, "TooDesktop 正在运行（{what}），请先退出后再卸载")
            }
            UninstallError::NotAnInstallDir => write!(
                f,
                "目标目录不像 TooDesktop 安装目录，已拒绝删除（缺少 TooDesktop.exe / 卸载器）"
            ),
            UninstallError::Io(e) => write!(f, "卸载失败：{e}"),
        }
    }
}

impl std::error::Error for UninstallError {}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemovalReport {
    pub files_removed: u64,
    pub bytes_freed: u64,
    pub data_preserved: bool,
    pub dir_removed: bool,
}

/// 删除安装目录内容；`delete_data=false` 时完整保留顶层 `data/`。
pub fn remove_install_tree(dir: &Path, delete_data: bool) -> Result<RemovalReport, String> {
    remove_install_tree_excluding(dir, delete_data, &[])
}

/// 同 [`remove_install_tree`]，但跳过 `skip` 中的路径（卸载器自身 exe）。
pub fn remove_install_tree_excluding(
    dir: &Path,
    delete_data: bool,
    skip: &[PathBuf],
) -> Result<RemovalReport, String> {
    if !dir.exists() {
        return Ok(RemovalReport {
            dir_removed: true,
            ..Default::default()
        });
    }
    if !dir.is_dir() {
        return Err(format!("{} 不是目录", dir.display()));
    }
    let mut report = RemovalReport::default();
    let mut first_error: Option<String> = None;
    let skip_norm: Vec<String> = skip.iter().map(|p| paths::normalize(p)).collect();
    let root_norm = paths::normalize(dir);

    fn walk(
        dir: &Path,
        root_norm: &str,
        delete_data: bool,
        skip_norm: &[String],
        report: &mut RemovalReport,
        first_error: &mut Option<String>,
    ) {
        let is_install_root = paths::normalize(dir) == root_norm;
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) => {
                first_error
                    .get_or_insert_with(|| format!("读取目录 {} 失败: {error}", dir.display()));
                return;
            }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            // 只保留安装根目录下的 `data/`；依赖包内部的 `.../data/` 必须照常删除。
            if !delete_data && is_install_root && name.to_string_lossy() == "data" {
                report.data_preserved = true;
                continue;
            }
            if skip_norm
                .iter()
                .any(|skip| *skip == paths::normalize(&path))
            {
                continue;
            }
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => {
                    walk(
                        &path,
                        root_norm,
                        delete_data,
                        skip_norm,
                        report,
                        first_error,
                    );
                    if !path.exists() {
                        continue;
                    }
                    // 目录可能还有被跳过/保留的内容；只删空目录。
                    match std::fs::remove_dir(&path) {
                        Ok(()) => {}
                        Err(_) => {}
                    }
                }
                Ok(kind) if kind.is_file() => {
                    let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    match std::fs::remove_file(&path) {
                        Ok(()) => {
                            report.files_removed += 1;
                            report.bytes_freed += size;
                        }
                        Err(error) => {
                            first_error.get_or_insert_with(|| {
                                format!("删除 {} 失败: {error}", path.display())
                            });
                        }
                    }
                }
                _ => {}
            }
        }
    }

    walk(
        dir,
        &root_norm,
        delete_data,
        &skip_norm,
        &mut report,
        &mut first_error,
    );

    // data 被保留时目录继续存在；否则尝试删除空目录。
    if !report.data_preserved && dir.exists() {
        match std::fs::remove_dir(dir) {
            Ok(()) => report.dir_removed = true,
            Err(_) => report.dir_removed = false,
        }
    }
    if let Some(error) = first_error {
        return Err(error);
    }
    report.dir_removed = !dir.exists();
    Ok(report)
}

/// 卸载流程（快捷方式/注册表可注入假实现；文件删除在临时目录里可测试）。
pub fn uninstall_with(
    config: &UninstallConfig,
    folders: &KnownFolders,
    dirs: &SystemDirs,
    ops: &dyn SystemOps,
    progress: &mut dyn FnMut(&str),
) -> Result<UninstallReport, UninstallError> {
    let started = Instant::now();
    let install_dir = config.install_dir.clone();

    if let Some(what) = ops.running_instance().map_err(UninstallError::Io)? {
        return Err(UninstallError::AlreadyRunning(what));
    }

    let exists = install_dir.exists();
    if exists {
        paths::validate_uninstall_path(&install_dir, dirs).map_err(UninstallError::InvalidPath)?;
        if !paths::looks_like_install_dir(&install_dir) {
            return Err(UninstallError::NotAnInstallDir);
        }
    }

    let mut warnings = Vec::new();
    progress("删除快捷方式");
    let mut shortcuts_removed = 0usize;
    for shortcut in [folders.desktop_shortcut(), folders.start_menu_shortcut()] {
        match ops.delete_shortcut(&shortcut) {
            Ok(true) => shortcuts_removed += 1,
            Ok(false) => {}
            Err(error) => warnings.push(error),
        }
    }

    progress("删除卸载注册信息");
    let registry_removed = match ops.delete_uninstall_entry() {
        Ok(()) => true,
        Err(error) => {
            warnings.push(error);
            false
        }
    };

    progress("删除安装文件");
    let current_exe = std::env::current_exe().ok();
    let skip: Vec<PathBuf> = current_exe
        .iter()
        .filter(|exe| paths::normalize(exe).starts_with(&(paths::normalize(&install_dir) + r"\")))
        .cloned()
        .collect();
    let needs_cleanup = !skip.is_empty();
    let removal = if exists {
        remove_install_tree_excluding(&install_dir, config.delete_data, &skip)
            .map_err(UninstallError::Io)?
    } else {
        RemovalReport {
            dir_removed: true,
            ..Default::default()
        }
    };
    progress("清理完成");

    Ok(UninstallReport {
        install_dir,
        files_removed: removal.files_removed,
        bytes_freed: removal.bytes_freed,
        data_preserved: removal.data_preserved,
        shortcuts_removed,
        registry_removed,
        needs_cleanup,
        warnings,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

/// 生产环境卸载入口：真实 Win32 副作用 + 当前系统目录。
pub fn uninstall_real(
    config: &UninstallConfig,
    progress: &mut dyn FnMut(&str),
) -> Result<UninstallReport, UninstallError> {
    let dirs = SystemDirs::from_env();
    let folders = crate::win::KnownFoldersResolver::real();
    let ops = crate::win::RealSystem;
    uninstall_with(config, &folders, &dirs, &ops, progress)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{dirs, folders, temp_dir, FakeOps};

    fn install_config(dir: &Path, delete_data: bool) -> UninstallConfig {
        UninstallConfig {
            install_dir: dir.to_path_buf(),
            delete_data,
            silent: true,
        }
    }

    fn fake_install(tag: &str) -> PathBuf {
        let dir = temp_dir(&format!("uninstall-{tag}"));
        std::fs::create_dir_all(dir.join("data/models")).unwrap();
        std::fs::create_dir_all(dir.join("resources")).unwrap();
        std::fs::write(dir.join("TooDesktop.exe"), b"app").unwrap();
        std::fs::write(dir.join(crate::UNINSTALLER_FILE_NAME), b"uninstaller").unwrap();
        std::fs::write(dir.join("resources/x.dat"), b"resource").unwrap();
        std::fs::write(dir.join("data/models/a.bin"), b"user data").unwrap();
        dir
    }

    #[test]
    fn uninstall_preserves_data_by_default() {
        let dir = fake_install("keep");
        let ops = FakeOps::default();
        let report = uninstall_with(
            &install_config(&dir, false),
            &folders(),
            &dirs(),
            &ops,
            &mut |_| {},
        )
        .unwrap();
        assert!(report.data_preserved);
        assert_eq!(
            report.files_removed, 3,
            "TooDesktop.exe / 卸载器 / resources/x.dat"
        );
        assert!(dir.join("data/models/a.bin").is_file());
        assert!(!dir.join("TooDesktop.exe").exists());
        assert_eq!(ops.deleted_shortcuts.borrow().len(), 2);
        assert!(*ops.registry_deleted.borrow());
        assert!(report.registry_removed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn uninstall_delete_data_removes_everything() {
        let dir = fake_install("delete");
        let ops = FakeOps::default();
        let report = uninstall_with(
            &install_config(&dir, true),
            &folders(),
            &dirs(),
            &ops,
            &mut |_| {},
        )
        .unwrap();
        assert!(!report.data_preserved);
        assert!(!dir.exists(), "delete_data 后目录应删除");
        assert_eq!(report.files_removed, 4);
    }

    #[test]
    fn uninstall_refuses_foreign_directory() {
        let dir = temp_dir("uninstall-foreign");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("important.txt"), b"do not delete").unwrap();
        let ops = FakeOps::default();
        let error = uninstall_with(
            &install_config(&dir, false),
            &folders(),
            &dirs(),
            &ops,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(error, UninstallError::NotAnInstallDir));
        assert_eq!(error.exit_code(), 4);
        assert!(dir.join("important.txt").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn uninstall_blocks_when_instance_running() {
        let dir = fake_install("running");
        let ops = FakeOps {
            running: Some("命名互斥体".into()),
            ..Default::default()
        };
        let error = uninstall_with(
            &install_config(&dir, false),
            &folders(),
            &dirs(),
            &ops,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(error, UninstallError::AlreadyRunning(_)));
        assert!(dir.join("TooDesktop.exe").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_tree_skips_current_uninstaller_exe() {
        let dir = fake_install("skip");
        let uninstaller = dir.join(crate::UNINSTALLER_FILE_NAME);
        let report = remove_install_tree_excluding(&dir, false, &[uninstaller.clone()]).unwrap();
        assert!(uninstaller.is_file());
        assert!(dir.join("data/models/a.bin").is_file());
        assert!(!dir.join("TooDesktop.exe").exists());
        assert_eq!(report.files_removed, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_top_level_data_is_preserved() {
        let dir = fake_install("nested-data");
        let nested = dir.join("resources/agent/node_modules/pkg/dist/providers/data");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("anthropic.json"), b"{}").unwrap();
        let report = remove_install_tree(&dir, false).unwrap();
        assert!(report.data_preserved);
        assert!(dir.join("data/models/a.bin").is_file(), "顶层 data 保留");
        assert!(!nested.exists(), "依赖包内部 data/ 必须删除");
        assert!(!dir.join("resources/agent").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_tree_handles_missing_dir() {
        let dir = temp_dir("uninstall-missing");
        let report = remove_install_tree(&dir, false).unwrap();
        assert!(report.dir_removed);
        assert_eq!(report.files_removed, 0);
    }
}
