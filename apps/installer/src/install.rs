//! 安装计划与安装流程（纯逻辑 + 可注入的 Win32 副作用）。
//!
//! `SystemOps` 把快捷方式 / 卸载注册表 / 运行中实例检测抽象出来：
//! - 生产实现见 [`crate::win::RealSystem`]（IShellLink COM + HKCU + 互斥体/进程）；
//! - 测试用假实现，默认不 spawn、不写真实注册表。
//!
//! 覆盖安装时绝不触碰 `<install>\data`：payload 里的 `data/` 条目也会被跳过。

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::args::InstallerArgs;
use crate::paths::{self, PathProblem, SystemDirs};
use crate::payload;

/// 安装配置。`silent` 只影响是否在完成后自动启动（静默模式固定不启动）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallConfig {
    pub install_dir: PathBuf,
    pub desktop_shortcut: bool,
    pub start_menu_shortcut: bool,
    pub launch_on_finish: bool,
    pub silent: bool,
}

impl InstallConfig {
    /// 静默安装配置：默认创建桌面/开始菜单快捷方式，不自动启动（供 CI/部署）。
    pub fn from_silent(dir: PathBuf, args: &InstallerArgs) -> Self {
        Self {
            install_dir: dir,
            desktop_shortcut: !args.no_desktop,
            start_menu_shortcut: !args.no_start_menu,
            launch_on_finish: args.launch,
            silent: true,
        }
    }

    /// GUI 配置（默认创建快捷方式，不自动启动）。
    pub fn for_gui(install_dir: PathBuf, desktop: bool, start_menu: bool, launch: bool) -> Self {
        Self {
            install_dir,
            desktop_shortcut: desktop,
            start_menu_shortcut: start_menu,
            launch_on_finish: launch,
            silent: false,
        }
    }
}

/// 用户快捷方式目录（测试可注入；生产从 SHGetKnownFolderPath 读取）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownFolders {
    pub desktop: PathBuf,
    pub programs: PathBuf,
}

impl KnownFolders {
    pub fn new(desktop: PathBuf, programs: PathBuf) -> Self {
        Self { desktop, programs }
    }

    pub fn desktop_shortcut(&self) -> PathBuf {
        self.desktop.join("TooDesktop.lnk")
    }

    pub fn start_menu_shortcut(&self) -> PathBuf {
        self.programs.join("TooDesktop.lnk")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutSpec {
    pub path: PathBuf,
    pub target: PathBuf,
    pub working_dir: PathBuf,
    pub icon: PathBuf,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegValue {
    Sz(String),
    Dword(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UninstallEntry {
    pub subkey: String,
    pub values: Vec<(&'static str, RegValue)>,
}

impl UninstallEntry {
    pub fn value(&self, name: &str) -> Option<&RegValue> {
        self.values.iter().find(|(n, _)| *n == name).map(|(_, v)| v)
    }
}

/// Win32 副作用（快捷方式/注册表/运行中检测/安装日期）。
pub trait SystemOps {
    fn running_instance(&self) -> Result<Option<String>, String>;
    fn today(&self) -> String;
    fn create_shortcut(&self, shortcut: &ShortcutSpec) -> Result<(), String>;
    fn write_uninstall_entry(&self, entry: &UninstallEntry) -> Result<(), String>;
    /// 返回是否真的删除了文件（不存在 → `Ok(false)`）。
    fn delete_shortcut(&self, path: &Path) -> Result<bool, String>;
    fn delete_uninstall_entry(&self) -> Result<(), String>;
}

/// 安装阶段（进度页四步 + 完成）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum InstallStage {
    Extract = 0,
    Uninstaller = 1,
    Shortcuts = 2,
    Registry = 3,
    Done = 4,
}

impl InstallStage {
    pub const ALL: [InstallStage; 4] = [
        InstallStage::Extract,
        InstallStage::Uninstaller,
        InstallStage::Shortcuts,
        InstallStage::Registry,
    ];

    pub fn label(self) -> &'static str {
        match self {
            InstallStage::Extract => "解压程序文件",
            InstallStage::Uninstaller => "写入卸载程序",
            InstallStage::Shortcuts => "创建快捷方式",
            InstallStage::Registry => "注册卸载信息",
            InstallStage::Done => "完成",
        }
    }

    pub fn index(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallProgress {
    pub stage: InstallStage,
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current: String,
}

impl InstallProgress {
    pub fn new(stage: InstallStage, files_total: u64, bytes_total: u64) -> Self {
        Self {
            stage,
            files_done: 0,
            files_total,
            bytes_done: 0,
            bytes_total,
            current: stage.label().to_string(),
        }
    }

    pub fn percent(&self) -> f32 {
        // 四个阶段各占 25%，解压阶段按字节再细分 0..25%。
        let base = self.stage.index() as f32 * 25.0;
        let stage_fraction = if self.stage == InstallStage::Extract && self.bytes_total > 0 {
            (self.bytes_done as f32 / self.bytes_total as f32).clamp(0.0, 1.0)
        } else {
            1.0
        };
        (base + stage_fraction * 25.0).clamp(0.0, 100.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallReport {
    pub install_dir: PathBuf,
    pub version: String,
    pub files_written: u64,
    pub bytes_written: u64,
    pub data_preserved: bool,
    pub shortcuts: Vec<PathBuf>,
    pub uninstall_key: String,
    pub warnings: Vec<String>,
    pub elapsed_ms: u128,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallError {
    Payload(String),
    AlreadyRunning(String),
    InvalidPath(PathProblem),
    UninstallerMissing,
    Io(String),
    Registry(String),
}

impl InstallError {
    /// 静默模式进程退出码。
    pub fn exit_code(&self) -> i32 {
        match self {
            InstallError::Payload(_) => 2,
            InstallError::AlreadyRunning(_) => 3,
            InstallError::InvalidPath(_) => 4,
            InstallError::UninstallerMissing => 2,
            InstallError::Io(_) | InstallError::Registry(_) => 5,
        }
    }
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InstallError::Payload(e) => write!(f, "安装包校验失败：{e}"),
            InstallError::AlreadyRunning(what) => {
                write!(f, "TooDesktop 正在运行（{what}），请先退出后再安装")
            }
            InstallError::InvalidPath(e) => write!(f, "安装路径不可用：{e}"),
            InstallError::UninstallerMissing => {
                write!(f, "安装包不完整：缺少卸载器")
            }
            InstallError::Io(e) => write!(f, "安装失败：{e}"),
            InstallError::Registry(e) => write!(f, "写入卸载信息失败：{e}"),
        }
    }
}

impl std::error::Error for InstallError {}

impl From<PathProblem> for InstallError {
    fn from(value: PathProblem) -> Self {
        InstallError::InvalidPath(value)
    }
}

/// 快捷方式计划（桌面 / 开始菜单）。
pub fn shortcut_plan(
    install_dir: &Path,
    folders: &KnownFolders,
    config: &InstallConfig,
) -> Vec<ShortcutSpec> {
    let target = install_dir.join(crate::APP_FILE_NAME);
    let mut out = Vec::new();
    let mut push = |path: PathBuf| {
        if out.iter().any(|s: &ShortcutSpec| s.path == path) {
            return;
        }
        out.push(ShortcutSpec {
            path,
            target: target.clone(),
            working_dir: install_dir.to_path_buf(),
            icon: target.clone(),
            description: crate::PRODUCT_NAME.to_string(),
        });
    };
    if config.desktop_shortcut {
        push(folders.desktop_shortcut());
    }
    if config.start_menu_shortcut {
        push(folders.start_menu_shortcut());
    }
    out
}

/// 卸载注册表项计划（HKCU Uninstall）。
pub fn uninstall_entry_plan(
    install_dir: &Path,
    size_bytes: u64,
    install_date: &str,
) -> UninstallEntry {
    let app = install_dir.join(crate::APP_FILE_NAME);
    let uninstaller = install_dir.join(crate::UNINSTALLER_FILE_NAME);
    let quoted = |path: &Path| format!("\"{}\"", path.display());
    let estimated_kb = (size_bytes / 1024).clamp(1, u32::MAX as u64) as u32;
    UninstallEntry {
        subkey: crate::UNINSTALL_SUBKEY.to_string(),
        values: vec![
            ("DisplayName", RegValue::Sz(crate::PRODUCT_NAME.to_string())),
            ("DisplayVersion", RegValue::Sz(crate::VERSION.to_string())),
            ("DisplayIcon", RegValue::Sz(format!("{},0", quoted(&app)))),
            (
                "InstallLocation",
                RegValue::Sz(install_dir.display().to_string()),
            ),
            ("UninstallString", RegValue::Sz(quoted(&uninstaller))),
            (
                "QuietUninstallString",
                RegValue::Sz(format!("{} /S", quoted(&uninstaller))),
            ),
            ("Publisher", RegValue::Sz(crate::PRODUCT_NAME.to_string())),
            ("EstimatedSize", RegValue::Dword(estimated_kb)),
            ("InstallDate", RegValue::Sz(install_date.to_string())),
            ("NoModify", RegValue::Dword(1)),
            ("NoRepair", RegValue::Dword(1)),
        ],
    }
}

/// 安装流程。`probe` 用于可写性探测（测试注入假实现）。
#[allow(clippy::too_many_arguments)]
pub fn install_with(
    zip_bytes: &[u8],
    uninstaller: &[u8],
    config: &InstallConfig,
    folders: &KnownFolders,
    dirs: &SystemDirs,
    probe: &dyn Fn(&Path) -> Result<(), String>,
    ops: &dyn SystemOps,
    progress: &mut dyn FnMut(InstallProgress),
) -> Result<InstallReport, InstallError> {
    let started = Instant::now();

    if let Some(what) = ops.running_instance().map_err(InstallError::Io)? {
        return Err(InstallError::AlreadyRunning(what));
    }
    paths::validate_for_install(&config.install_dir, dirs, probe)?;
    if uninstaller.is_empty() {
        return Err(InstallError::UninstallerMissing);
    }
    let layout = payload::inspect(zip_bytes, crate::VERSION).map_err(InstallError::Payload)?;

    let install_dir = config.install_dir.clone();
    let data_preserved = install_dir.join("data").is_dir();
    let files_total = layout.file_count as u64;
    let bytes_total = layout.total_bytes;

    // 阶段 1：解压（跳过 data/）。
    progress(InstallProgress::new(
        InstallStage::Extract,
        files_total,
        bytes_total,
    ));
    let extract_report = payload::extract(zip_bytes, &layout, &install_dir, &mut |p, name| {
        progress(InstallProgress {
            stage: InstallStage::Extract,
            files_done: p.files_done,
            files_total: p.files_total,
            bytes_done: p.bytes_done,
            bytes_total: p.bytes_total,
            current: name.to_string(),
        });
    })
    .map_err(InstallError::Io)?;

    // 阶段 2：卸载器。
    progress(InstallProgress {
        stage: InstallStage::Uninstaller,
        files_done: files_total,
        files_total,
        bytes_done: bytes_total,
        bytes_total,
        current: crate::UNINSTALLER_FILE_NAME.to_string(),
    });
    let uninstaller_path = install_dir.join(crate::UNINSTALLER_FILE_NAME);
    std::fs::write(&uninstaller_path, uninstaller).map_err(|e| {
        InstallError::Io(format!(
            "写入卸载器 {} 失败：{e}",
            uninstaller_path.display()
        ))
    })?;

    // 阶段 3：快捷方式（失败只告警，不阻断安装）。
    let mut warnings = Vec::new();
    let shortcuts = shortcut_plan(&install_dir, folders, config);
    for (i, shortcut) in shortcuts.iter().enumerate() {
        progress(InstallProgress {
            stage: InstallStage::Shortcuts,
            files_done: files_total,
            files_total,
            bytes_done: bytes_total,
            bytes_total,
            current: shortcut.path.display().to_string(),
        });
        if let Err(error) = ops.create_shortcut(shortcut) {
            let warning = format!("创建快捷方式 {} 失败：{error}", shortcut.path.display());
            eprintln!("[install] {warning}");
            warnings.push(warning);
        }
        let _ = i;
    }

    // 阶段 4：卸载注册表项（失败视为安装失败，卸载器还能从安装目录运行）。
    progress(InstallProgress {
        stage: InstallStage::Registry,
        files_done: files_total,
        files_total,
        bytes_done: bytes_total,
        bytes_total,
        current: crate::UNINSTALL_SUBKEY.to_string(),
    });
    let entry = uninstall_entry_plan(&install_dir, extract_report.bytes_written, &ops.today());
    if let Err(error) = ops.write_uninstall_entry(&entry) {
        let mut message = error;
        if !warnings.is_empty() {
            message.push_str("；同时存在告警：");
            message.push_str(&warnings.join("；"));
        }
        return Err(InstallError::Registry(message));
    }

    // 完成。
    let mut done = InstallProgress::new(InstallStage::Done, files_total, bytes_total);
    done.files_done = files_total;
    done.bytes_done = bytes_total;
    done.current = "安装完成".to_string();
    progress(done);

    Ok(InstallReport {
        install_dir,
        version: crate::VERSION.to_string(),
        files_written: extract_report.files_written,
        bytes_written: extract_report.bytes_written,
        data_preserved,
        shortcuts: shortcuts.into_iter().map(|s| s.path).collect(),
        uninstall_key: crate::UNINSTALL_SUBKEY.to_string(),
        warnings,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

/// 生产环境安装入口：真实 Win32 副作用 + 内嵌 payload/卸载器。
pub fn install_real(
    config: &InstallConfig,
    progress: &mut dyn FnMut(InstallProgress),
) -> Result<InstallReport, InstallError> {
    let uninstaller = payload::uninstaller_bytes().map_err(InstallError::Payload)?;
    let dirs = SystemDirs::from_env();
    let folders = crate::win::KnownFoldersResolver::real();
    let ops = crate::win::RealSystem;
    install_with(
        payload::PAYLOAD_ZIP,
        uninstaller,
        config,
        &folders,
        &dirs,
        &paths::probe_writable,
        &ops,
        progress,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{dirs, folders, temp_dir, FakeOps};

    fn temp_install_dir(tag: &str) -> PathBuf {
        temp_dir(&format!("install-{tag}"))
    }

    fn config(path: &Path) -> InstallConfig {
        InstallConfig::for_gui(path.to_path_buf(), true, true, false)
    }

    #[test]
    fn shortcut_plan_respects_options_and_dedups() {
        let path = Path::new(r"C:\Temp\TooDesktop");
        let all = shortcut_plan(
            path,
            &folders(),
            &InstallConfig::for_gui(path.to_path_buf(), true, true, false),
        );
        assert_eq!(all.len(), 2);
        assert_eq!(
            all[0].target,
            PathBuf::from(r"C:\Temp\TooDesktop\TooDesktop.exe")
        );
        assert_eq!(all[0].working_dir, path);
        assert_eq!(all[0].icon, all[0].target);
        assert!(all[0].path.ends_with("TooDesktop.lnk"));
        let only_desktop = shortcut_plan(
            path,
            &folders(),
            &InstallConfig::for_gui(path.to_path_buf(), true, false, false),
        );
        assert_eq!(only_desktop.len(), 1);
        assert_eq!(only_desktop[0].path, folders().desktop_shortcut());
        let none = shortcut_plan(
            path,
            &folders(),
            &InstallConfig::for_gui(path.to_path_buf(), false, false, false),
        );
        assert!(none.is_empty());
    }

    #[test]
    fn uninstall_entry_has_expected_values() {
        let entry = uninstall_entry_plan(
            Path::new(r"D:\Apps\Too Desktop"),
            123 * 1024 * 1024,
            "20261129",
        );
        assert_eq!(
            entry.subkey,
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\TooDesktop"
        );
        assert_eq!(
            entry.value("DisplayName"),
            Some(&RegValue::Sz("TooDesktop".to_string()))
        );
        assert_eq!(
            entry.value("DisplayVersion"),
            Some(&RegValue::Sz(crate::VERSION.to_string()))
        );
        assert_eq!(
            entry.value("DisplayIcon"),
            Some(&RegValue::Sz(
                r#""D:\Apps\Too Desktop\TooDesktop.exe",0"#.to_string()
            ))
        );
        assert_eq!(
            entry.value("InstallLocation"),
            Some(&RegValue::Sz(r"D:\Apps\Too Desktop".to_string()))
        );
        assert_eq!(
            entry.value("UninstallString"),
            Some(&RegValue::Sz(
                r#""D:\Apps\Too Desktop\too-desktop-uninstall.exe""#.to_string()
            ))
        );
        assert_eq!(
            entry.value("QuietUninstallString"),
            Some(&RegValue::Sz(
                r#""D:\Apps\Too Desktop\too-desktop-uninstall.exe" /S"#.to_string()
            ))
        );
        assert_eq!(
            entry.value("EstimatedSize"),
            Some(&RegValue::Dword(123 * 1024))
        );
        assert_eq!(
            entry.value("InstallDate"),
            Some(&RegValue::Sz("20261129".to_string()))
        );
        assert_eq!(entry.value("NoModify"), Some(&RegValue::Dword(1)));
        assert_eq!(entry.value("NoRepair"), Some(&RegValue::Dword(1)));
    }

    #[test]
    fn silent_config_defaults_to_shortcuts_without_launch() {
        let args = crate::args::parse_installer_args(&[
            "--silent".to_string(),
            "--dir".to_string(),
            r"C:\Temp\TooDesktop".to_string(),
        ])
        .unwrap();
        let config = InstallConfig::from_silent(PathBuf::from(r"C:\Temp\TooDesktop"), &args);
        assert!(config.silent);
        assert!(config.desktop_shortcut);
        assert!(config.start_menu_shortcut);
        assert!(!config.launch_on_finish);

        let args = crate::args::parse_installer_args(&[
            "--silent".to_string(),
            "--no-desktop".to_string(),
            "--no-start-menu".to_string(),
            "--launch".to_string(),
        ])
        .unwrap();
        let config = InstallConfig::from_silent(PathBuf::from(r"C:\Temp\TooDesktop"), &args);
        assert!(!config.desktop_shortcut);
        assert!(!config.start_menu_shortcut);
        assert!(config.launch_on_finish);
    }

    #[test]
    fn full_install_writes_files_shortcuts_registry_and_preserves_data() {
        let zip = payload::test_payload_zip(crate::VERSION);
        let uninstaller = b"MZ fake uninstaller";
        let dir = temp_install_dir("full");
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("data/keep.txt"), b"keep").unwrap();
        let ops = FakeOps::default();
        let mut events = Vec::new();
        let report = install_with(
            &zip,
            uninstaller,
            &config(&dir),
            &folders(),
            &dirs(),
            &|_| Ok(()),
            &ops,
            &mut |p| events.push(p),
        )
        .unwrap();
        assert!(report.data_preserved);
        assert_eq!(report.files_written, 13);
        assert_eq!(report.shortcuts.len(), 2);
        assert_eq!(ops.shortcuts.borrow().len(), 2);
        assert!(dir.join("TooDesktop.exe").is_file());
        assert_eq!(
            std::fs::read(dir.join(crate::UNINSTALLER_FILE_NAME)).unwrap(),
            uninstaller
        );
        assert_eq!(std::fs::read(dir.join("data/keep.txt")).unwrap(), b"keep");
        let registry = ops.registry.borrow().clone().unwrap();
        assert_eq!(
            registry.value("InstallDate"),
            Some(&RegValue::Sz("20260101".to_string()))
        );
        assert!(events.iter().any(|p| p.stage == InstallStage::Done));
        assert!(events.last().unwrap().percent() == 100.0);
        assert!(report.elapsed_ms < 60_000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn running_instance_blocks_install_before_writing() {
        let zip = payload::test_payload_zip(crate::VERSION);
        let dir = temp_install_dir("running");
        let ops = FakeOps {
            running: Some("测试互斥体".to_string()),
            ..Default::default()
        };
        let error = install_with(
            &zip,
            b"x",
            &config(&dir),
            &folders(),
            &dirs(),
            &|_| Ok(()),
            &ops,
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(error.exit_code(), 3);
        assert!(matches!(error, InstallError::AlreadyRunning(_)));
        assert!(!dir.exists());
    }

    #[test]
    fn invalid_path_blocks_install() {
        let zip = payload::test_payload_zip(crate::VERSION);
        let ops = FakeOps::default();
        let error = install_with(
            &zip,
            b"x",
            &InstallConfig::for_gui(PathBuf::from(r"C:\Windows\TooDesktop"), true, true, false),
            &folders(),
            &dirs(),
            &|_| Ok(()),
            &ops,
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(error.exit_code(), 4);
        assert!(matches!(error, InstallError::InvalidPath(_)));
    }

    #[test]
    fn shortcut_failure_is_warning_not_fatal() {
        let zip = payload::test_payload_zip(crate::VERSION);
        let dir = temp_install_dir("shortcut-warn");
        let ops = FakeOps {
            fail_shortcut: Some("桌面被重定向".to_string()),
            ..Default::default()
        };
        let report = install_with(
            &zip,
            b"x",
            &config(&dir),
            &folders(),
            &dirs(),
            &|_| Ok(()),
            &ops,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(report.warnings.len(), 2);
        assert!(report.warnings[0].contains("创建快捷方式"));
        assert!(dir.join(crate::UNINSTALLER_FILE_NAME).is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn version_mismatch_payload_is_error_code_2() {
        let zip = payload::test_payload_zip("9.9.9");
        let dir = temp_install_dir("version");
        let ops = FakeOps::default();
        let error = install_with(
            &zip,
            b"x",
            &config(&dir),
            &folders(),
            &dirs(),
            &|_| Ok(()),
            &ops,
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(error.exit_code(), 2);
        assert!(matches!(error, InstallError::Payload(_)));
    }
}
