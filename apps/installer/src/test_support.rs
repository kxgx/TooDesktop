//! 测试共享的假 Win32 实现：不 spawn、不写真实注册表、不创建真实快捷方式。
//!
//! `FakeFs` 包装真实 `std::fs`，只在测试指定的路径上注入失败，用于覆盖
//! 「解压失败 / 卸载器写入失败 / 提交重命名失败 / 删除失败」等回滚分支。

use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::fs::{FileOps, FsEntry, RealFileOps};
use crate::install::{KnownFolders, ShortcutSpec, SystemOps, UninstallEntry};
use crate::paths::{self, SystemDirs};

#[derive(Default)]
pub struct FakeOps {
    pub running: Option<String>,
    pub shortcuts: RefCell<Vec<ShortcutSpec>>,
    pub deleted_shortcuts: RefCell<Vec<PathBuf>>,
    pub registry: RefCell<Option<UninstallEntry>>,
    pub registry_deleted: RefCell<bool>,
    pub fail_shortcut: Option<String>,
    pub fail_registry: Option<String>,
    pub fail_delete_shortcut: Option<String>,
    pub fail_delete_registry: Option<String>,
}

impl SystemOps for FakeOps {
    fn running_instance(&self) -> Result<Option<String>, String> {
        Ok(self.running.clone())
    }

    fn today(&self) -> String {
        "20260101".to_string()
    }

    fn create_shortcut(&self, shortcut: &ShortcutSpec) -> Result<(), String> {
        if let Some(error) = &self.fail_shortcut {
            return Err(error.clone());
        }
        self.shortcuts.borrow_mut().push(shortcut.clone());
        Ok(())
    }

    fn write_uninstall_entry(&self, entry: &UninstallEntry) -> Result<(), String> {
        if let Some(error) = &self.fail_registry {
            return Err(error.clone());
        }
        *self.registry.borrow_mut() = Some(entry.clone());
        Ok(())
    }

    fn delete_shortcut(&self, path: &Path) -> Result<bool, String> {
        if let Some(error) = &self.fail_delete_shortcut {
            return Err(error.clone());
        }
        self.deleted_shortcuts.borrow_mut().push(path.to_path_buf());
        Ok(true)
    }

    fn delete_uninstall_entry(&self) -> Result<(), String> {
        if let Some(error) = &self.fail_delete_registry {
            return Err(error.clone());
        }
        *self.registry_deleted.borrow_mut() = true;
        *self.registry.borrow_mut() = None;
        Ok(())
    }

    fn uninstall_entry_exists(&self) -> Result<bool, String> {
        Ok(self.registry.borrow().is_some())
    }
}

pub fn folders() -> KnownFolders {
    KnownFolders::new(
        PathBuf::from(r"C:\Users\tester\Desktop"),
        PathBuf::from(r"C:\Users\tester\AppData\Roaming\Microsoft\Windows\Start Menu\Programs"),
    )
}

pub fn dirs() -> SystemDirs {
    SystemDirs {
        windows: Some(PathBuf::from(r"C:\Windows")),
        program_files: Some(PathBuf::from(r"C:\Program Files")),
        program_files_x86: Some(PathBuf::from(r"C:\Program Files (x86)")),
        program_data: Some(PathBuf::from(r"C:\ProgramData")),
        user_profile: Some(PathBuf::from(r"C:\Users\tester")),
        local_app_data: Some(PathBuf::from(r"C:\Users\tester\AppData\Local")),
        app_data: Some(PathBuf::from(r"C:\Users\tester\AppData\Roaming")),
        temp: Some(PathBuf::from(r"C:\Users\tester\AppData\Local\Temp")),
        system_drive: Some(PathBuf::from(r"C:\")),
    }
}

/// 测试临时目录：放在 crate 的 `target/test-tmp` 下（workspace 内可写，
/// 避免本机安全软件/会话沙箱对 `%TEMP%` 未签名子进程的写入拦截）。
pub fn temp_dir(tag: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-tmp");
    std::fs::create_dir_all(&root).expect("创建测试临时目录");
    root.join(format!(
        "too-desktop-test-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

/// 重命名失败注入：`from` 包含 `from_contains` 且目标等于 `to` 时失败。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameFailure {
    pub from_contains: String,
    pub to: PathBuf,
}

/// 包装真实文件系统、按后缀注入失败的测试实现。
#[derive(Default)]
pub struct FakeFs {
    pub fail_create_file_suffix: Vec<String>,
    pub fail_renames: Vec<RenameFailure>,
    pub fail_remove_file_suffix: Vec<String>,
    pub fail_remove_dir_suffix: Vec<String>,
}

impl FakeFs {
    fn matches(path: &Path, suffixes: &[String]) -> bool {
        let text = path.to_string_lossy().replace('/', "\\");
        suffixes
            .iter()
            .any(|suffix| text.ends_with(&suffix.replace('/', "\\")))
    }
}

impl FileOps for FakeFs {
    fn create_dir(&self, path: &Path) -> Result<(), String> {
        RealFileOps.create_dir(path)
    }

    fn create_dir_all(&self, path: &Path) -> Result<(), String> {
        RealFileOps.create_dir_all(path)
    }

    fn create_file(&self, path: &Path) -> Result<Box<dyn Write>, String> {
        if Self::matches(path, &self.fail_create_file_suffix) {
            return Err(format!("注入失败：写入 {} 被拒绝", path.display()));
        }
        RealFileOps.create_file(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<(), String> {
        let from_text = from.to_string_lossy();
        let to_norm = paths::normalize(to);
        if self.fail_renames.iter().any(|failure| {
            from_text.contains(&failure.from_contains) && paths::normalize(&failure.to) == to_norm
        }) {
            return Err(format!(
                "注入失败：重命名 {} → {} 被拒绝",
                from.display(),
                to.display()
            ));
        }
        RealFileOps.rename(from, to)
    }

    fn remove_file(&self, path: &Path) -> Result<(), String> {
        if Self::matches(path, &self.fail_remove_file_suffix) {
            return Err(format!("注入失败：删除 {} 被拒绝", path.display()));
        }
        RealFileOps.remove_file(path)
    }

    fn remove_dir(&self, path: &Path) -> Result<(), String> {
        if Self::matches(path, &self.fail_remove_dir_suffix) {
            return Err(format!("注入失败：删除目录 {} 被拒绝", path.display()));
        }
        RealFileOps.remove_dir(path)
    }

    fn read_dir(&self, path: &Path) -> Result<Vec<FsEntry>, String> {
        RealFileOps.read_dir(path)
    }

    fn try_symlink_metadata(&self, path: &Path) -> Result<Option<FsEntry>, String> {
        RealFileOps.try_symlink_metadata(path)
    }
}
