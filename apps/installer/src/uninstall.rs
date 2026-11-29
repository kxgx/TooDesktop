//! 卸载流程：先删安装文件，成功后再删除快捷方式与 HKCU 卸载项；默认保留 `<install>\data`。
//!
//! 顺序是刻意的：文件删除失败（占用/权限）时卸载注册项仍然存在、卸载器仍在，
//! 用户修复后可以重新运行卸载；只有文件删除成功后才清理快捷方式与注册项。
//! 若注册项删除失败且卸载器自身仍在安装目录内，则**保留**安装目录与卸载器
//! （不启动自删除 cleanup），便于重试。
//!
//! 卸载器自身正在运行，不能删除自己的 exe：先删其它文件，再由 cleanup 子进程
//! （见 [`crate::win::spawn_self_cleanup`]）在父进程退出后删剩余文件与目录。
//! 删除前有安全边界：目标必须「像安装目录」（含 `TooDesktop.exe` 或卸载器 exe），
//! 且遍历不进入 junction / 符号链接（见 [`crate::fs::remove_tree`]）。

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::fs::{self as fsops, FileOps, RealFileOps, RemoveTreeOptions};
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
    /// 安装目录本身是符号链接/junction：拒绝递归删除。
    ReparsePoint,
    Io(String),
}

impl UninstallError {
    pub fn exit_code(&self) -> i32 {
        match self {
            UninstallError::AlreadyRunning(_) => 3,
            UninstallError::InvalidPath(_)
            | UninstallError::NotAnInstallDir
            | UninstallError::ReparsePoint => 4,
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
            UninstallError::ReparsePoint => write!(
                f,
                "目标目录是链接/重解析点，已拒绝递归删除（防止删除安装目录之外的内容）"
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

impl From<fsops::TreeRemoval> for RemovalReport {
    fn from(value: fsops::TreeRemoval) -> Self {
        Self {
            files_removed: value.files_removed,
            bytes_freed: value.bytes_freed,
            data_preserved: value.top_data_preserved,
            dir_removed: value.dir_removed,
        }
    }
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
    remove_install_tree_excluding_with(&RealFileOps, dir, delete_data, skip)
}

/// 同 [`remove_install_tree_excluding`]，文件操作可注入（测试）。
pub fn remove_install_tree_excluding_with(
    fs: &dyn FileOps,
    dir: &Path,
    delete_data: bool,
    skip: &[PathBuf],
) -> Result<RemovalReport, String> {
    fsops::remove_tree(
        fs,
        dir,
        RemoveTreeOptions {
            delete_top_data: delete_data,
            skip,
        },
    )
    .map(RemovalReport::from)
    .map_err(|error| error.message)
}

fn looks_like_install_dir_with(fs: &dyn FileOps, dir: &Path) -> Result<bool, String> {
    let is_file = |name: &str| -> Result<bool, String> {
        Ok(fs
            .try_symlink_metadata(&dir.join(name))?
            .map(|entry| entry.is_file)
            .unwrap_or(false))
    };
    Ok(is_file(crate::APP_FILE_NAME)? || is_file(crate::UNINSTALLER_FILE_NAME)?)
}

/// 卸载流程（快捷方式/注册表可注入假实现；文件删除在临时目录里可测试）。
pub fn uninstall_with(
    config: &UninstallConfig,
    folders: &KnownFolders,
    dirs: &SystemDirs,
    ops: &dyn SystemOps,
    progress: &mut dyn FnMut(&str),
) -> Result<UninstallReport, UninstallError> {
    uninstall_with_fs(config, folders, dirs, ops, progress, &RealFileOps)
}

/// 同 [`uninstall_with`]，文件操作可注入（失败回滚测试）。
pub fn uninstall_with_fs(
    config: &UninstallConfig,
    folders: &KnownFolders,
    dirs: &SystemDirs,
    ops: &dyn SystemOps,
    progress: &mut dyn FnMut(&str),
    fs: &dyn FileOps,
) -> Result<UninstallReport, UninstallError> {
    let started = Instant::now();
    let install_dir = config.install_dir.clone();

    if let Some(what) = ops.running_instance().map_err(UninstallError::Io)? {
        return Err(UninstallError::AlreadyRunning(what));
    }

    let install_meta = fs
        .try_symlink_metadata(&install_dir)
        .map_err(UninstallError::Io)?;
    let exists = install_meta.is_some();
    if let Some(meta) = &install_meta {
        if meta.is_reparse {
            return Err(UninstallError::ReparsePoint);
        }
        if !meta.is_dir {
            return Err(UninstallError::NotAnInstallDir);
        }
        paths::validate_uninstall_path(&install_dir, dirs).map_err(UninstallError::InvalidPath)?;
        if !looks_like_install_dir_with(fs, &install_dir).map_err(UninstallError::Io)? {
            return Err(UninstallError::NotAnInstallDir);
        }
    }

    let current_exe = std::env::current_exe().ok();
    let skip: Vec<PathBuf> = current_exe
        .iter()
        .filter(|exe| paths::normalize(exe).starts_with(&(paths::normalize(&install_dir) + r"\")))
        .cloned()
        .collect();

    // 先删文件：失败时保留快捷方式与卸载注册项，卸载仍可重试。
    let removal = if exists {
        progress("删除安装文件");
        match remove_install_tree_excluding_with(fs, &install_dir, config.delete_data, &skip) {
            Ok(report) => report,
            Err(error) => {
                return Err(UninstallError::Io(format!(
                    "{error}；快捷方式与卸载注册信息已保留，可修复占用/权限后重试"
                )));
            }
        }
    } else {
        RemovalReport {
            dir_removed: true,
            ..Default::default()
        }
    };

    let dir_still_exists = fs
        .try_symlink_metadata(&install_dir)
        .map_err(UninstallError::Io)?
        .is_some();
    let mut needs_cleanup = !skip.is_empty() && dir_still_exists;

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
    if needs_cleanup && !registry_removed {
        // 注册项仍指向卸载器：不能启动自删除，否则卸载入口会失效。
        warnings
            .push("卸载注册信息未删除：已保留安装目录与卸载器，可重新运行卸载器重试".to_string());
        needs_cleanup = false;
    }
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
    use crate::test_support::{dirs, folders, temp_dir, FakeFs, FakeOps};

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
    fn uninstall_file_removal_failure_keeps_registry_and_shortcuts() {
        let dir = fake_install("locked");
        std::fs::write(dir.join("keep.lock"), b"locked").unwrap();
        let fs = FakeFs {
            fail_remove_file_suffix: vec!["keep.lock".to_string()],
            ..Default::default()
        };
        let ops = FakeOps::default();
        let mut statuses = Vec::new();
        let error = uninstall_with_fs(
            &install_config(&dir, false),
            &folders(),
            &dirs(),
            &ops,
            &mut |status| statuses.push(status.to_string()),
            &fs,
        )
        .unwrap_err();
        assert!(matches!(error, UninstallError::Io(_)));
        assert!(
            error.to_string().contains("快捷方式与卸载注册信息已保留"),
            "{error}"
        );
        assert!(
            ops.deleted_shortcuts.borrow().is_empty(),
            "不得先删快捷方式"
        );
        assert!(!*ops.registry_deleted.borrow(), "不得先删注册项");
        assert!(dir.join("keep.lock").is_file());
        assert!(
            !dir.join(crate::APP_FILE_NAME).exists(),
            "其它文件应尽力删除，便于重试时缩小范围"
        );
        assert!(statuses.iter().any(|status| status == "删除安装文件"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn uninstall_registry_failure_is_reported_as_warning() {
        let dir = fake_install("registry-warn");
        let ops = FakeOps {
            fail_delete_registry: Some("拒绝访问".into()),
            ..Default::default()
        };
        let report = uninstall_with(
            &install_config(&dir, true),
            &folders(),
            &dirs(),
            &ops,
            &mut |_| {},
        )
        .unwrap();
        assert!(!report.registry_removed);
        assert!(report
            .warnings
            .iter()
            .any(|warning| warning.contains("拒绝访问")));
        assert!(!dir.exists(), "文件删除已成功，目录应移除");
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

    #[cfg(windows)]
    #[test]
    fn uninstall_refuses_reparse_root_without_touching_target() {
        let root = temp_dir("uninstall-reparse");
        let outside = root.join("outside");
        let link = root.join("install");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), b"secret").unwrap();
        std::fs::write(outside.join("TooDesktop.exe"), b"app").unwrap();
        if !make_junction(&link, &outside) {
            eprintln!("跳过：当前环境无法创建 junction");
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let ops = FakeOps::default();
        let error = uninstall_with(
            &install_config(&link, true),
            &folders(),
            &dirs(),
            &ops,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(error, UninstallError::ReparsePoint));
        assert_eq!(error.exit_code(), 4);
        assert!(outside.join("secret.txt").is_file());
        assert!(outside.join("TooDesktop.exe").is_file());
        assert!(ops.deleted_shortcuts.borrow().is_empty());
        assert!(!*ops.registry_deleted.borrow());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    fn make_junction(link: &Path, target: &Path) -> bool {
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return true;
        }
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
}
