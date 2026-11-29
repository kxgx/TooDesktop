//! Win32 生产实现：IShellLink 快捷方式、HKCU 卸载项、运行中实例探测、清理器。
//!
//! 约束（任务要求）：快捷方式不用 PowerShell，直接 `IShellLinkW` COM；
//! 卸载项写 `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\TooDesktop`；
//! 运行中检测优先命名互斥体（与主程序 `Local\TooDesktop.SingleInstance.v1` 同名），
//! 再枚举 `TooDesktop.exe` 进程兜底。

/// cleanup 自删除失败的内部重试次数；仍失败时保留临时副本，可重新运行 `--cleanup`。
#[cfg(windows)]
const CLEANUP_ATTEMPTS: usize = 3;
#[cfg(windows)]
const CLEANUP_RETRY_DELAY_MS: u64 = 300;

/// 反复执行删除动作，吸收父进程刚退出时的短暂句柄释放延迟。
#[cfg(windows)]
fn retry_cleanup<F>(
    attempts: usize,
    delay: std::time::Duration,
    mut action: F,
) -> Result<(), String>
where
    F: FnMut() -> Result<(), String>,
{
    let attempts = attempts.max(1);
    let mut last_error = String::new();
    for attempt in 0..attempts {
        match action() {
            Ok(()) => return Ok(()),
            Err(error) => {
                last_error = error;
                if attempt + 1 < attempts && !delay.is_zero() {
                    std::thread::sleep(delay);
                }
            }
        }
    }
    Err(last_error)
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::path::{Path, PathBuf};

    use windows::core::{Interface, GUID, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, E_ACCESSDENIED,
    };
    use windows::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegOpenKeyExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
    };
    use windows::Win32::System::SystemInformation::GetLocalTime;
    use windows::Win32::System::Threading::{
        CreateMutexW, OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
    };

    use crate::install::{KnownFolders, RegValue, ShortcutSpec, SystemOps, UninstallEntry};

    /// `CLSID_ShellLink`（Windows 经典 Shell 链接对象）。
    const CLSID_SHELL_LINK: GUID = GUID::from_u128(0x00021401_0000_0000_c000_000000000046);
    /// `ERROR_FILE_NOT_FOUND`
    const ERROR_FILE_NOT_FOUND: u32 = 2;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    #[derive(Debug, Clone, Copy)]
    pub struct RealSystem;

    impl SystemOps for RealSystem {
        fn running_instance(&self) -> Result<Option<String>, String> {
            running_instance()
        }

        fn today(&self) -> String {
            let time = unsafe { GetLocalTime() };
            format!("{:04}{:02}{:02}", time.wYear, time.wMonth, time.wDay)
        }

        fn create_shortcut(&self, shortcut: &ShortcutSpec) -> Result<(), String> {
            unsafe {
                // 安装 worker 是新线程；已初始化（RPC_E_CHANGED_MODE）时忽略返回值。
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let link: IShellLinkW =
                    CoCreateInstance(&CLSID_SHELL_LINK, None, CLSCTX_INPROC_SERVER)
                        .map_err(|e| format!("CoCreateInstance(IShellLinkW) 失败: {e}"))?;
                link.SetPath(&HSTRING::from(shortcut.target.to_string_lossy().as_ref()))
                    .map_err(|e| format!("IShellLink::SetPath 失败: {e}"))?;
                link.SetWorkingDirectory(&HSTRING::from(
                    shortcut.working_dir.to_string_lossy().as_ref(),
                ))
                .map_err(|e| format!("IShellLink::SetWorkingDirectory 失败: {e}"))?;
                link.SetDescription(&HSTRING::from(shortcut.description.as_str()))
                    .map_err(|e| format!("IShellLink::SetDescription 失败: {e}"))?;
                link.SetIconLocation(&HSTRING::from(shortcut.icon.to_string_lossy().as_ref()), 0)
                    .map_err(|e| format!("IShellLink::SetIconLocation 失败: {e}"))?;
                if let Some(parent) = shortcut.path.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("创建快捷方式目录 {} 失败: {e}", parent.display()))?;
                }
                let persist: IPersistFile = link
                    .cast()
                    .map_err(|e| format!("IShellLink → IPersistFile 失败: {e}"))?;
                persist
                    .Save(
                        &HSTRING::from(shortcut.path.to_string_lossy().as_ref()),
                        true,
                    )
                    .map_err(|e| format!("IPersistFile::Save 失败: {e}"))?;
            }
            Ok(())
        }

        fn write_uninstall_entry(&self, entry: &UninstallEntry) -> Result<(), String> {
            write_uninstall_entry(entry)
        }

        fn delete_shortcut(&self, path: &Path) -> Result<bool, String> {
            match std::fs::remove_file(path) {
                Ok(()) => Ok(true),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(format!("删除快捷方式 {} 失败: {e}", path.display())),
            }
        }

        fn delete_uninstall_entry(&self) -> Result<(), String> {
            delete_uninstall_entry()
        }

        fn uninstall_entry_exists(&self) -> Result<bool, String> {
            uninstall_entry_exists()
        }
    }

    pub fn running_instance() -> Result<Option<String>, String> {
        if mutex_exists()? {
            return Ok(Some(format!("命名互斥体 {}", crate::MUTEX_NAME)));
        }
        if let Some(pid) = too_desktop_process()? {
            return Ok(Some(format!("进程 TooDesktop.exe（PID {pid}）")));
        }
        Ok(None)
    }

    fn mutex_exists() -> Result<bool, String> {
        unsafe {
            match CreateMutexW(None, false, &HSTRING::from(crate::MUTEX_NAME)) {
                Ok(handle) => {
                    let already = GetLastError() == ERROR_ALREADY_EXISTS;
                    let _ = CloseHandle(handle);
                    Ok(already)
                }
                // 既有互斥体可能带有当前受限令牌打不开的 DACL；无法确认时按「运行中」
                // 处理（宁可阻止安装，也不要与正在运行的主程序抢文件）。
                Err(error) if error.code() == E_ACCESSDENIED => Ok(true),
                Err(error) => Err(format!("CreateMutexW({}) 失败: {error}", crate::MUTEX_NAME)),
            }
        }
    }

    fn too_desktop_process() -> Result<Option<u32>, String> {
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
            .map_err(|e| format!("CreateToolhelp32Snapshot 失败: {e}"))?;
        let result = (|| {
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if unsafe { Process32FirstW(snapshot, &mut entry) }.is_err() {
                return Ok(None);
            }
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                if entry.th32ProcessID != 0
                    && entry.th32ProcessID != std::process::id()
                    && is_too_desktop_process_name(&name)
                {
                    return Ok(Some(entry.th32ProcessID));
                }
                if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
                    break;
                }
            }
            Ok(None)
        })();
        unsafe {
            let _ = CloseHandle(snapshot);
        }
        result
    }

    pub fn is_too_desktop_process_name(name: &str) -> bool {
        name.eq_ignore_ascii_case("TooDesktop.exe")
    }

    fn write_uninstall_entry(entry: &UninstallEntry) -> Result<(), String> {
        unsafe {
            let mut key = HKEY::default();
            let status = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &HSTRING::from(entry.subkey.as_str()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut key,
                None,
            );
            if status.0 != 0 {
                return Err(format!(
                    "RegCreateKeyExW(HKCU\\{}) 失败: Win32 {}",
                    entry.subkey, status.0
                ));
            }
            let mut result = Ok(());
            for (name, value) in &entry.values {
                if let Err(error) = set_registry_value(key, name, value) {
                    result = Err(error);
                    break;
                }
            }
            let _ = RegCloseKey(key);
            result
        }
    }

    unsafe fn set_registry_value(key: HKEY, name: &str, value: &RegValue) -> Result<(), String> {
        let name = HSTRING::from(name);
        let status = match value {
            RegValue::Sz(text) => {
                let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                let bytes = std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2);
                RegSetValueExW(key, &name, None, REG_SZ, Some(bytes))
            }
            RegValue::Dword(number) => {
                RegSetValueExW(key, &name, None, REG_DWORD, Some(&number.to_le_bytes()))
            }
        };
        if status.0 != 0 {
            return Err(format!("RegSetValueExW({name}) 失败: Win32 {}", status.0));
        }
        Ok(())
    }

    fn delete_uninstall_entry() -> Result<(), String> {
        let status =
            unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(crate::UNINSTALL_SUBKEY)) };
        if status.0 == 0 || status.0 == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(format!(
                "RegDeleteKeyW(HKCU\\{}) 失败: Win32 {}",
                crate::UNINSTALL_SUBKEY,
                status.0
            ))
        }
    }

    /// 读取卸载键是否存在（覆盖安装回滚时避免误删旧项的卸载入口）。
    fn uninstall_entry_exists() -> Result<bool, String> {
        unsafe {
            let mut key = HKEY::default();
            let status = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                &HSTRING::from(crate::UNINSTALL_SUBKEY),
                None,
                KEY_READ,
                &mut key,
            );
            if status.0 == 0 {
                let _ = RegCloseKey(key);
                Ok(true)
            } else if status.0 == ERROR_FILE_NOT_FOUND {
                Ok(false)
            } else {
                Err(format!(
                    "RegOpenKeyExW(HKCU\\{}) 失败: Win32 {}",
                    crate::UNINSTALL_SUBKEY,
                    status.0
                ))
            }
        }
    }

    pub struct KnownFoldersResolver;

    impl KnownFoldersResolver {
        pub fn real() -> KnownFolders {
            let profile = std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .unwrap_or_default();
            let appdata = std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| profile.join("AppData/Roaming"));
            let desktop = known_folder(&FOLDERID_Desktop, profile.join("Desktop"));
            let programs = known_folder(
                &FOLDERID_Programs,
                appdata.join("Microsoft/Windows/Start Menu/Programs"),
            );
            KnownFolders::new(desktop, programs)
        }
    }

    fn known_folder(id: &GUID, fallback: PathBuf) -> PathBuf {
        unsafe {
            match SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) {
                Ok(ptr) => {
                    let text = ptr.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(ptr.0 as *const c_void));
                    if text.is_empty() {
                        fallback
                    } else {
                        PathBuf::from(text)
                    }
                }
                Err(_) => fallback,
            }
        }
    }

    /// 磁盘可用字节（路径不存在时取最近已存在祖先）。
    pub fn free_space(path: &Path) -> Option<u64> {
        let mut dir = path;
        while !dir.exists() {
            dir = dir.parent()?;
        }
        let mut free = 0u64;
        unsafe {
            GetDiskFreeSpaceExW(
                &HSTRING::from(dir.to_string_lossy().as_ref()),
                Some(&mut free),
                None,
                None,
            )
            .ok()?;
        }
        Some(free)
    }

    /// 复制当前卸载器到 TEMP 并启动 cleanup 子进程（等待当前进程退出后删除安装目录）。
    ///
    /// 卸载器自己正在运行，无法删除自己的 exe；自复制到 TEMP 由 cleanup 进程完成收尾。
    pub fn spawn_self_cleanup(install_dir: &Path, keep_data: bool) -> Result<PathBuf, String> {
        use std::os::windows::process::CommandExt;
        let current = std::env::current_exe().map_err(|e| format!("读取卸载器路径失败: {e}"))?;
        let temp =
            std::env::temp_dir().join(format!("TooDesktop-uninstall-{}.exe", std::process::id()));
        std::fs::copy(&current, &temp)
            .map_err(|e| format!("复制卸载器到 {} 失败: {e}", temp.display()))?;
        let mut command = std::process::Command::new(&temp);
        command
            .arg("--cleanup")
            .arg("--dir")
            .arg(install_dir)
            .arg("--parent")
            .arg(std::process::id().to_string())
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        command.arg(if keep_data {
            "--keep-data"
        } else {
            "--delete-data"
        });
        command
            .spawn()
            .map_err(|e| format!("启动卸载清理进程失败: {e}"))?;
        Ok(temp)
    }

    /// cleanup 子进程：等父进程退出 → 删除安装目录（短暂失败重试）→ 安排自身删除。
    pub fn run_cleanup(
        install_dir: &Path,
        keep_data: bool,
        parent_pid: Option<u32>,
    ) -> Result<(), String> {
        if let Some(pid) = parent_pid {
            wait_for_pid(pid, 15_000);
        }
        super::retry_cleanup(
            super::CLEANUP_ATTEMPTS,
            std::time::Duration::from_millis(super::CLEANUP_RETRY_DELAY_MS),
            || {
                crate::uninstall::remove_install_tree(install_dir, !keep_data).map(|_| ())
            },
        )
        .map_err(|error| {
            format!(
                "清理安装目录 {} 失败（已重试 {} 次；临时卸载器会保留，可重新运行其 --cleanup 命令）：{error}",
                install_dir.display(),
                super::CLEANUP_ATTEMPTS
            )
        })?;
        // 自身在 TEMP，无法立即删除；注册重启删除，避免残留（不阻塞卸载完成）。
        if let Ok(current) = std::env::current_exe() {
            unsafe {
                let _ = MoveFileExW(
                    &HSTRING::from(current.to_string_lossy().as_ref()),
                    PCWSTR::null(),
                    MOVEFILE_DELAY_UNTIL_REBOOT,
                );
            }
        }
        Ok(())
    }

    fn wait_for_pid(pid: u32, timeout_ms: u32) {
        unsafe {
            let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
                return;
            };
            let _ = WaitForSingleObject(handle, timeout_ms);
            let _ = CloseHandle(handle);
        }
    }
}

#[cfg(windows)]
pub use imp::{
    free_space, is_too_desktop_process_name, run_cleanup, running_instance, spawn_self_cleanup,
    KnownFoldersResolver, RealSystem,
};

#[cfg(not(windows))]
mod imp_stub {
    use std::path::{Path, PathBuf};

    use crate::install::{KnownFolders, ShortcutSpec, SystemOps, UninstallEntry};

    #[derive(Debug, Clone, Copy)]
    pub struct RealSystem;

    impl SystemOps for RealSystem {
        fn running_instance(&self) -> Result<Option<String>, String> {
            Err("仅支持 Windows".into())
        }
        fn today(&self) -> String {
            "19700101".into()
        }
        fn create_shortcut(&self, _shortcut: &ShortcutSpec) -> Result<(), String> {
            Err("仅支持 Windows".into())
        }
        fn write_uninstall_entry(&self, _entry: &UninstallEntry) -> Result<(), String> {
            Err("仅支持 Windows".into())
        }
        fn delete_shortcut(&self, _path: &Path) -> Result<bool, String> {
            Err("仅支持 Windows".into())
        }
        fn delete_uninstall_entry(&self) -> Result<(), String> {
            Err("仅支持 Windows".into())
        }
        fn uninstall_entry_exists(&self) -> Result<bool, String> {
            Err("仅支持 Windows".into())
        }
    }

    pub struct KnownFoldersResolver;

    impl KnownFoldersResolver {
        pub fn real() -> KnownFolders {
            let home = std::env::temp_dir();
            KnownFolders::new(home.join("Desktop"), home.join("Programs"))
        }
    }

    pub fn running_instance() -> Result<Option<String>, String> {
        Ok(None)
    }

    pub fn free_space(_path: &Path) -> Option<u64> {
        None
    }

    pub fn spawn_self_cleanup(_install_dir: &Path, _keep_data: bool) -> Result<PathBuf, String> {
        Err("仅支持 Windows".into())
    }

    pub fn run_cleanup(
        _install_dir: &Path,
        _keep_data: bool,
        _parent_pid: Option<u32>,
    ) -> Result<(), String> {
        Err("仅支持 Windows".into())
    }

    pub fn is_too_desktop_process_name(name: &str) -> bool {
        name.eq_ignore_ascii_case("TooDesktop.exe")
    }
}

#[cfg(not(windows))]
pub use imp_stub::{
    free_space, is_too_desktop_process_name, run_cleanup, running_instance, spawn_self_cleanup,
    KnownFoldersResolver, RealSystem,
};

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn process_name_matching_is_case_insensitive() {
        assert!(is_too_desktop_process_name("TooDesktop.exe"));
        assert!(is_too_desktop_process_name("toodesktop.EXE"));
        assert!(!is_too_desktop_process_name("too-desktop-installer.exe"));
        assert!(!is_too_desktop_process_name("TooDesktop.exe.bak"));
    }

    #[test]
    fn real_known_folders_are_absolute() {
        let folders = KnownFoldersResolver::real();
        assert!(
            folders.desktop.is_absolute(),
            "{}",
            folders.desktop.display()
        );
        assert!(
            folders.programs.is_absolute(),
            "{}",
            folders.programs.display()
        );
    }

    #[test]
    fn free_space_probe_returns_value_for_existing_dir() {
        assert!(free_space(&std::env::temp_dir()).unwrap_or(0) > 0);
    }

    #[test]
    fn cleanup_retry_succeeds_after_transient_failure() {
        let mut calls = 0;
        let result = retry_cleanup(3, std::time::Duration::ZERO, || {
            calls += 1;
            if calls < 3 {
                Err("文件仍被占用".to_string())
            } else {
                Ok(())
            }
        });
        assert!(result.is_ok());
        assert_eq!(calls, 3);
    }

    #[test]
    fn cleanup_retry_reports_last_error_after_exhaustion() {
        let mut calls = 0;
        let result = retry_cleanup(3, std::time::Duration::ZERO, || {
            calls += 1;
            Err(format!("第 {calls} 次仍被占用"))
        });
        assert_eq!(calls, 3);
        let error = result.unwrap_err();
        assert!(error.contains("第 3 次"), "{error}");
    }
}
