//! 测试共享的假 Win32 实现：不 spawn、不写真实注册表、不创建真实快捷方式。

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use crate::install::{KnownFolders, ShortcutSpec, SystemOps, UninstallEntry};
use crate::paths::SystemDirs;

#[derive(Default)]
pub struct FakeOps {
    pub running: Option<String>,
    pub shortcuts: RefCell<Vec<ShortcutSpec>>,
    pub deleted_shortcuts: RefCell<Vec<PathBuf>>,
    pub registry: RefCell<Option<UninstallEntry>>,
    pub registry_deleted: RefCell<bool>,
    pub fail_shortcut: Option<String>,
    pub fail_registry: Option<String>,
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
        self.deleted_shortcuts.borrow_mut().push(path.to_path_buf());
        Ok(true)
    }

    fn delete_uninstall_entry(&self) -> Result<(), String> {
        *self.registry_deleted.borrow_mut() = true;
        Ok(())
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
