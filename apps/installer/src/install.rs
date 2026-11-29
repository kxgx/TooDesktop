//! 安装计划与安装流程（纯逻辑 + 可注入的 Win32 副作用）。
//!
//! `SystemOps` 把快捷方式 / 卸载注册表 / 运行中实例检测抽象出来：
//! - 生产实现见 [`crate::win::RealSystem`]（IShellLink COM + HKCU + 互斥体/进程）；
//! - 测试用假实现，默认不 spawn、不写真实注册表。
//!
//! 安装是**事务式**的：payload 先解压到目标目录旁的暂存目录，卸载器也写入暂存目录；
//! 快捷方式与卸载注册项在提交前创建。只有全部成功后才把暂存目录重命名（同一卷内
//! 原子操作）为最终安装目录。覆盖安装时先把旧目录整体改名为备份、把 `data/` 迁入
//! 新目录；提交失败则把 `data/` 与旧目录原样恢复。任一阶段失败都会逆序清理本次已
//! 完成的步骤，并保留 `<install>\data`；清理失败会写入错误信息/告警，不静默掩盖。
//!
//! 快捷方式属于可选步骤：创建失败时清理该次失败残留并降级为**明确的部分状态**
//! （`InstallReport::partial_state`，GUI/静默输出均展示），而不是只记一条警告；
//! 卸载注册项是必需步骤，写入失败会回滚整个安装。

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::args::InstallerArgs;
use crate::fs::{self as fsops, FileOps, RealFileOps, RemoveTreeOptions};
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
    /// 卸载注册项是否已存在。覆盖安装失败回滚时据此避免删除旧版本的卸载项。
    fn uninstall_entry_exists(&self) -> Result<bool, String>;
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
    /// 安装成功但存在明确的部分状态（目前为快捷方式创建失败后已清理残留）。
    pub partial_state: Option<String>,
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

    /// 文件/注册表类错误在回滚完成后可安全重试；安装包/参数错误不可重试。
    pub fn retryable(&self) -> bool {
        matches!(self, InstallError::Io(_) | InstallError::Registry(_))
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

const STAGING_PREFIX: &str = ".tds-staging-";
const BACKUP_PREFIX: &str = ".tds-old-";
const TEMP_NAME_ATTEMPTS: u32 = 1000;

#[derive(Debug, Default)]
struct RollbackReport {
    done: Vec<String>,
    failed: Vec<String>,
}

impl RollbackReport {
    fn done(&mut self, text: impl Into<String>) {
        self.done.push(text.into());
    }

    fn failed(&mut self, text: impl Into<String>) {
        self.failed.push(text.into());
    }

    /// 把回滚结果附加到错误信息；清理失败必须如实返回给调用方/用户。
    fn finish(self, error: InstallError) -> InstallError {
        let mut context = String::new();
        if !self.done.is_empty() {
            context.push_str(&format!("；已回滚：{}", self.done.join("；")));
        }
        if self.failed.is_empty() {
            if !context.is_empty() {
                context.push_str("（可重试）");
            }
        } else {
            context.push_str(&format!(
                "；回滚未完成：{}；请按上述路径手动清理后重试",
                self.failed.join("；")
            ));
        }
        match error {
            InstallError::Io(message) => InstallError::Io(format!("{message}{context}")),
            InstallError::Registry(message) => {
                InstallError::Registry(format!("{message}{context}"))
            }
            other => other,
        }
    }
}

fn with_warnings(mut error: InstallError, warnings: &[String]) -> InstallError {
    if warnings.is_empty() {
        return error;
    }
    let suffix = format!("；期间告警：{}", warnings.join("；"));
    match &mut error {
        InstallError::Io(message) | InstallError::Registry(message) => message.push_str(&suffix),
        _ => {}
    }
    error
}

fn create_staging_dir(fs: &dyn FileOps, install_dir: &Path) -> Result<PathBuf, String> {
    let parent = install_dir
        .parent()
        .ok_or_else(|| format!("安装目录 {} 没有父目录", install_dir.display()))?;
    fs.create_dir_all(parent)
        .map_err(|error| format!("创建安装父目录 {} 失败：{error}", parent.display()))?;
    for attempt in 0..TEMP_NAME_ATTEMPTS {
        let candidate = parent.join(format!(
            "{}{}-{}",
            STAGING_PREFIX,
            std::process::id(),
            attempt
        ));
        if fs.try_symlink_metadata(&candidate)?.is_some() {
            continue;
        }
        match fs.create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) => {
                return Err(format!(
                    "创建暂存目录 {} 失败：{error}",
                    candidate.display()
                ));
            }
        }
    }
    Err(format!("在 {} 中找不到可用的暂存目录名", parent.display()))
}

fn unique_backup_path(fs: &dyn FileOps, install_dir: &Path) -> Result<PathBuf, String> {
    let parent = install_dir
        .parent()
        .ok_or_else(|| format!("安装目录 {} 没有父目录", install_dir.display()))?;
    for attempt in 0..TEMP_NAME_ATTEMPTS {
        let candidate = parent.join(format!(
            "{}{}-{}",
            BACKUP_PREFIX,
            std::process::id(),
            attempt
        ));
        if fs.try_symlink_metadata(&candidate)?.is_none() {
            return Ok(candidate);
        }
    }
    Err(format!(
        "在 {} 中找不到可用的旧版本备份目录名",
        parent.display()
    ))
}

fn remove_staging(fs: &dyn FileOps, staging: &Path, rollback: &mut RollbackReport) {
    match fs.try_symlink_metadata(staging) {
        Ok(None) => {}
        Ok(Some(_)) => {
            match fsops::remove_tree(
                fs,
                staging,
                RemoveTreeOptions {
                    delete_top_data: true,
                    skip: &[],
                },
            ) {
                Ok(removal) if removal.dir_removed => rollback.done("清理暂存目录"),
                Ok(_) => rollback.failed(format!("暂存目录 {} 未完全删除", staging.display())),
                Err(error) => rollback.failed(format!(
                    "清理暂存目录 {} 失败：{}",
                    staging.display(),
                    error.message
                )),
            }
        }
        Err(error) => rollback.failed(format!(
            "读取暂存目录 {} 元数据失败：{error}",
            staging.display()
        )),
    }
}

fn rollback_shortcuts(ops: &dyn SystemOps, shortcuts: &[PathBuf], rollback: &mut RollbackReport) {
    let mut removed = 0usize;
    for path in shortcuts.iter().rev() {
        match ops.delete_shortcut(path) {
            Ok(true) => removed += 1,
            Ok(false) => {}
            Err(error) => rollback.failed(format!("删除快捷方式 {} 失败：{error}", path.display())),
        }
    }
    if removed > 0 {
        rollback.done(format!("删除本次创建的快捷方式 {removed} 个"));
    }
}

fn rollback_registry(
    ops: &dyn SystemOps,
    touched: bool,
    preexisting: bool,
    rollback: &mut RollbackReport,
) {
    if !touched {
        return;
    }
    if preexisting {
        rollback.done("保留安装前已存在的卸载注册项（未删除；本次写入可能已部分更新）");
        return;
    }
    match ops.delete_uninstall_entry() {
        Ok(()) => rollback.done("删除本次写入的卸载注册项"),
        Err(error) => rollback.failed(format!("删除卸载注册项失败：{error}")),
    }
}

struct CommitOutcome {
    backup: Option<PathBuf>,
}

struct CommitFailure {
    message: String,
    rollback: RollbackReport,
}

/// 提交安装目录：旧目录 → 备份，data → 新目录，暂存目录 → 正式目录。
///
/// 失败时恢复旧目录与 data；若 data 无法迁回，保留暂存目录并在错误里给出路径，
/// 绝不删除可能含用户数据的目录。
fn commit_install(
    fs: &dyn FileOps,
    staging: &Path,
    install_dir: &Path,
    had_install: bool,
    data_preserved: bool,
) -> Result<CommitOutcome, CommitFailure> {
    if !had_install {
        return match fs.rename(staging, install_dir) {
            Ok(()) => Ok(CommitOutcome { backup: None }),
            Err(error) => {
                let mut rollback = RollbackReport::default();
                remove_staging(fs, staging, &mut rollback);
                Err(CommitFailure {
                    message: format!("启用安装目录失败：{error}"),
                    rollback,
                })
            }
        };
    }

    let backup = match unique_backup_path(fs, install_dir) {
        Ok(path) => path,
        Err(error) => {
            let mut rollback = RollbackReport::default();
            remove_staging(fs, staging, &mut rollback);
            return Err(CommitFailure {
                message: error,
                rollback,
            });
        }
    };
    if let Err(error) = fs.rename(install_dir, &backup) {
        let mut rollback = RollbackReport::default();
        remove_staging(fs, staging, &mut rollback);
        return Err(CommitFailure {
            message: format!(
                "无法暂存现有安装目录（可能正被占用）{}：{error}",
                install_dir.display()
            ),
            rollback,
        });
    }

    let mut rollback = RollbackReport::default();
    if data_preserved {
        let from = backup.join("data");
        let to = staging.join("data");
        if let Err(error) = fs.rename(&from, &to) {
            match fs.rename(&backup, install_dir) {
                Ok(()) => rollback.done("恢复原安装目录"),
                Err(restore) => rollback.failed(format!(
                    "恢复原安装目录 {} 失败：{restore}；原目录位于 {}",
                    install_dir.display(),
                    backup.display()
                )),
            }
            remove_staging(fs, staging, &mut rollback);
            return Err(CommitFailure {
                message: format!("迁移 data 目录失败：{error}"),
                rollback,
            });
        }
        rollback.done("data 已迁入新目录");
    }

    match fs.rename(staging, install_dir) {
        Ok(()) => Ok(CommitOutcome {
            backup: Some(backup),
        }),
        Err(error) => {
            let mut data_stranded = false;
            if data_preserved {
                let from = staging.join("data");
                let to = backup.join("data");
                match fs.rename(&from, &to) {
                    Ok(()) => rollback.done("data 已恢复到原目录"),
                    Err(restore) => {
                        data_stranded = true;
                        rollback.failed(format!(
                            "data 恢复失败，仍位于 {}：{restore}",
                            from.display()
                        ));
                    }
                }
            }
            if data_stranded {
                rollback.failed(format!(
                    "暂存目录 {} 含用户数据，已保留未删除",
                    staging.display()
                ));
            } else {
                remove_staging(fs, staging, &mut rollback);
            }
            match fs.rename(&backup, install_dir) {
                Ok(()) => rollback.done("恢复原安装目录"),
                Err(restore) => rollback.failed(format!(
                    "恢复原安装目录 {} 失败：{restore}；原目录位于 {}",
                    install_dir.display(),
                    backup.display()
                )),
            }
            Err(CommitFailure {
                message: format!("启用新安装目录失败：{error}"),
                rollback,
            })
        }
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
    install_with_fs(
        zip_bytes,
        uninstaller,
        config,
        folders,
        dirs,
        probe,
        ops,
        progress,
        &RealFileOps,
    )
}

/// 同 [`install_with`]，但文件操作走可注入实现（回滚测试使用）。
#[allow(clippy::too_many_arguments)]
pub fn install_with_fs(
    zip_bytes: &[u8],
    uninstaller: &[u8],
    config: &InstallConfig,
    folders: &KnownFolders,
    dirs: &SystemDirs,
    probe: &dyn Fn(&Path) -> Result<(), String>,
    ops: &dyn SystemOps,
    progress: &mut dyn FnMut(InstallProgress),
    fs: &dyn FileOps,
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
    let had_install = fs
        .try_symlink_metadata(&install_dir)
        .map_err(InstallError::Io)?
        .map(|entry| entry.is_dir)
        .unwrap_or(false);
    let data_preserved = fs
        .try_symlink_metadata(&install_dir.join("data"))
        .map_err(InstallError::Io)?
        .map(|entry| entry.is_dir)
        .unwrap_or(false);
    let registry_preexisting = ops
        .uninstall_entry_exists()
        .map_err(|error| InstallError::Registry(format!("读取现有卸载信息失败：{error}")))?;

    let staging = create_staging_dir(fs, &install_dir).map_err(InstallError::Io)?;
    let files_total = layout.file_count as u64;
    let bytes_total = layout.total_bytes;

    // 阶段 1：解压到暂存目录（跳过 data/）。
    progress(InstallProgress::new(
        InstallStage::Extract,
        files_total,
        bytes_total,
    ));
    let extract_report =
        match payload::extract_with(fs, zip_bytes, &layout, &staging, &mut |p, name| {
            progress(InstallProgress {
                stage: InstallStage::Extract,
                files_done: p.files_done,
                files_total: p.files_total,
                bytes_done: p.bytes_done,
                bytes_total: p.bytes_total,
                current: name.to_string(),
            });
        }) {
            Ok(report) => report,
            Err(error) => {
                let mut rollback = RollbackReport::default();
                remove_staging(fs, &staging, &mut rollback);
                return Err(rollback.finish(InstallError::Io(format!(
                    "解压安装包到暂存目录失败：{error}"
                ))));
            }
        };

    // 阶段 2：卸载器写入暂存目录。
    progress(InstallProgress {
        stage: InstallStage::Uninstaller,
        files_done: files_total,
        files_total,
        bytes_done: bytes_total,
        bytes_total,
        current: crate::UNINSTALLER_FILE_NAME.to_string(),
    });
    let uninstaller_path = staging.join(crate::UNINSTALLER_FILE_NAME);
    if let Err(error) = fsops::write_file(fs, &uninstaller_path, uninstaller) {
        let mut rollback = RollbackReport::default();
        remove_staging(fs, &staging, &mut rollback);
        return Err(rollback.finish(InstallError::Io(format!(
            "写入卸载器 {} 失败：{error}",
            uninstaller_path.display()
        ))));
    }

    // 提交前确认关键文件确实在暂存目录，避免注入/异常实现静默丢写。
    for required in [crate::APP_FILE_NAME, crate::UNINSTALLER_FILE_NAME] {
        let present = fs
            .try_symlink_metadata(&staging.join(required))
            .map_err(InstallError::Io)?
            .map(|entry| entry.is_file)
            .unwrap_or(false);
        if !present {
            let mut rollback = RollbackReport::default();
            remove_staging(fs, &staging, &mut rollback);
            return Err(rollback.finish(InstallError::Io(format!(
                "暂存目录缺少必需文件：{}",
                staging.join(required).display()
            ))));
        }
    }

    // 阶段 3：快捷方式（可选；失败 → 清理该次残留并记录明确的部分状态）。
    let mut warnings = Vec::new();
    let mut created_shortcuts = Vec::new();
    let mut shortcut_failures = Vec::new();
    let shortcuts = shortcut_plan(&install_dir, folders, config);
    for shortcut in &shortcuts {
        progress(InstallProgress {
            stage: InstallStage::Shortcuts,
            files_done: files_total,
            files_total,
            bytes_done: bytes_total,
            bytes_total,
            current: shortcut.path.display().to_string(),
        });
        match ops.create_shortcut(shortcut) {
            Ok(()) => created_shortcuts.push(shortcut.path.clone()),
            Err(error) => {
                let message = format!("创建快捷方式 {} 失败：{error}", shortcut.path.display());
                eprintln!("[install] {message}");
                warnings.push(message);
                shortcut_failures.push(shortcut.path.display().to_string());
                if let Err(cleanup) = ops.delete_shortcut(&shortcut.path) {
                    let cleanup_message = format!(
                        "清理失败快捷方式 {} 失败：{cleanup}",
                        shortcut.path.display()
                    );
                    eprintln!("[install] {cleanup_message}");
                    warnings.push(cleanup_message);
                }
            }
        }
    }
    let partial_state = if shortcut_failures.is_empty() {
        None
    } else {
        Some(format!(
            "快捷方式未全部创建（失败：{}）；程序文件与卸载信息已就绪，可重新运行安装器重试",
            shortcut_failures.join("、")
        ))
    };

    // 阶段 4：卸载注册项（必需；失败回滚全部已完成步骤）。
    progress(InstallProgress {
        stage: InstallStage::Registry,
        files_done: files_total,
        files_total,
        bytes_done: bytes_total,
        bytes_total,
        current: crate::UNINSTALL_SUBKEY.to_string(),
    });
    let entry = uninstall_entry_plan(&install_dir, extract_report.bytes_written, &ops.today());
    let registry_touched = true;
    if let Err(error) = ops.write_uninstall_entry(&entry) {
        let mut rollback = RollbackReport::default();
        rollback_shortcuts(ops, &created_shortcuts, &mut rollback);
        rollback_registry(ops, registry_touched, registry_preexisting, &mut rollback);
        remove_staging(fs, &staging, &mut rollback);
        return Err(rollback.finish(with_warnings(InstallError::Registry(error), &warnings)));
    }

    // 提交：暂存目录 → 最终目录（覆盖安装同时迁移 data/）。
    progress(InstallProgress {
        stage: InstallStage::Registry,
        files_done: files_total,
        files_total,
        bytes_done: bytes_total,
        bytes_total,
        current: "提交安装目录".to_string(),
    });
    match commit_install(fs, &staging, &install_dir, had_install, data_preserved) {
        Ok(outcome) => {
            if let Some(backup) = outcome.backup {
                match fsops::remove_tree(
                    fs,
                    &backup,
                    RemoveTreeOptions {
                        delete_top_data: true,
                        skip: &[],
                    },
                ) {
                    Ok(removal) if removal.dir_removed => {}
                    Ok(_) => warnings.push(format!(
                        "旧版本程序备份目录 {} 未完全清理，可手动删除",
                        backup.display()
                    )),
                    Err(error) => warnings.push(format!(
                        "旧版本程序备份目录 {} 清理失败：{}；可手动删除",
                        backup.display(),
                        error.message
                    )),
                }
            }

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
                shortcuts: created_shortcuts,
                uninstall_key: crate::UNINSTALL_SUBKEY.to_string(),
                partial_state,
                warnings,
                elapsed_ms: started.elapsed().as_millis(),
            })
        }
        Err(failure) => {
            let mut rollback = failure.rollback;
            rollback_shortcuts(ops, &created_shortcuts, &mut rollback);
            rollback_registry(ops, registry_touched, registry_preexisting, &mut rollback);
            Err(rollback.finish(with_warnings(InstallError::Io(failure.message), &warnings)))
        }
    }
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
    use crate::test_support::{dirs, folders, temp_dir, FakeFs, FakeOps, RenameFailure};

    fn temp_install_dir(tag: &str) -> PathBuf {
        temp_dir(&format!("install-{tag}"))
    }

    /// 独立的父目录，便于断言暂存/备份目录无残留。
    fn temp_install_root(tag: &str) -> (PathBuf, PathBuf) {
        let root = temp_dir(&format!("install-{tag}"));
        std::fs::create_dir_all(&root).unwrap();
        let install = root.join("TooDesktop");
        (root, install)
    }

    fn config(path: &Path) -> InstallConfig {
        InstallConfig::for_gui(path.to_path_buf(), true, true, false)
    }

    fn temp_names(root: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(root)
            .unwrap()
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.starts_with(".tds-"))
            .collect();
        names.sort();
        names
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
        let (root, dir) = temp_install_root("full");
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
        assert!(report.partial_state.is_none());
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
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
        assert!(temp_names(&root).is_empty(), "{:?}", temp_names(&root));
        let _ = std::fs::remove_dir_all(&root);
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
    fn shortcut_failure_is_explicit_partial_state_with_cleanup() {
        let zip = payload::test_payload_zip(crate::VERSION);
        let (root, dir) = temp_install_root("shortcut-warn");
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
        let partial = report.partial_state.as_deref().unwrap();
        assert!(partial.contains("快捷方式未全部创建"), "{partial}");
        assert!(report.shortcuts.is_empty());
        assert_eq!(
            ops.deleted_shortcuts.borrow().len(),
            2,
            "失败快捷方式应清理"
        );
        assert!(dir.join(crate::UNINSTALLER_FILE_NAME).is_file());
        assert!(ops.registry.borrow().is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn extract_failure_leaves_no_residue() {
        let zip = payload::test_payload_zip(crate::VERSION);
        let (root, dir) = temp_install_root("extract-fail");
        let fs = FakeFs {
            fail_create_file_suffix: vec!["too-core.exe".to_string()],
            ..Default::default()
        };
        let ops = FakeOps::default();
        let error = install_with_fs(
            &zip,
            b"MZ fake uninstaller",
            &config(&dir),
            &folders(),
            &dirs(),
            &|_| Ok(()),
            &ops,
            &mut |_| {},
            &fs,
        )
        .unwrap_err();
        assert!(error.retryable());
        assert!(error.to_string().contains("已回滚"), "{error}");
        assert!(!dir.exists(), "解压失败不得留下安装目录");
        assert!(temp_names(&root).is_empty(), "{:?}", temp_names(&root));
        assert!(ops.shortcuts.borrow().is_empty());
        assert!(ops.registry.borrow().is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn uninstaller_write_failure_rolls_back_staging() {
        let zip = payload::test_payload_zip(crate::VERSION);
        let (root, dir) = temp_install_root("uninstaller-fail");
        let fs = FakeFs {
            fail_create_file_suffix: vec![crate::UNINSTALLER_FILE_NAME.to_string()],
            ..Default::default()
        };
        let ops = FakeOps::default();
        let error = install_with_fs(
            &zip,
            b"MZ fake uninstaller",
            &config(&dir),
            &folders(),
            &dirs(),
            &|_| Ok(()),
            &ops,
            &mut |_| {},
            &fs,
        )
        .unwrap_err();
        assert!(error.retryable());
        assert!(error.to_string().contains("卸载器"), "{error}");
        assert!(!dir.exists());
        assert!(temp_names(&root).is_empty(), "{:?}", temp_names(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn registry_failure_rolls_back_shortcuts_and_preserves_data() {
        let zip = payload::test_payload_zip(crate::VERSION);
        let (root, dir) = temp_install_root("registry-fail");
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("data/keep.txt"), b"keep").unwrap();
        std::fs::write(dir.join(crate::APP_FILE_NAME), b"old-app").unwrap();
        let ops = FakeOps {
            fail_registry: Some("拒绝访问".to_string()),
            ..Default::default()
        };
        let error = install_with(
            &zip,
            b"MZ fake uninstaller",
            &config(&dir),
            &folders(),
            &dirs(),
            &|_| Ok(()),
            &ops,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(error, InstallError::Registry(_)));
        assert!(error.to_string().contains("已回滚"), "{error}");
        assert_eq!(
            std::fs::read(dir.join(crate::APP_FILE_NAME)).unwrap(),
            b"old-app",
            "覆盖安装失败必须恢复原文件"
        );
        assert_eq!(std::fs::read(dir.join("data/keep.txt")).unwrap(), b"keep");
        assert!(!dir.join("LICENSE").exists(), "新安装文件不得残留");
        assert_eq!(ops.shortcuts.borrow().len(), 2);
        assert_eq!(ops.deleted_shortcuts.borrow().len(), 2);
        assert!(ops.registry.borrow().is_none());
        assert!(*ops.registry_deleted.borrow());
        assert!(temp_names(&root).is_empty(), "{:?}", temp_names(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn registry_failure_keeps_preexisting_uninstall_entry() {
        let zip = payload::test_payload_zip(crate::VERSION);
        let (root, dir) = temp_install_root("registry-preexisting");
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join(crate::APP_FILE_NAME), b"old-app").unwrap();
        let ops = FakeOps {
            fail_registry: Some("拒绝访问".to_string()),
            ..Default::default()
        };
        *ops.registry.borrow_mut() = Some(uninstall_entry_plan(&dir, 1, "20260101"));
        let error = install_with(
            &zip,
            b"MZ fake uninstaller",
            &config(&dir),
            &folders(),
            &dirs(),
            &|_| Ok(()),
            &ops,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("保留安装前已存在的卸载注册项"),
            "{error}"
        );
        assert!(ops.registry.borrow().is_some(), "不得删除旧版本卸载入口");
        assert!(!*ops.registry_deleted.borrow());
        assert_eq!(ops.deleted_shortcuts.borrow().len(), 2);
        assert!(temp_names(&root).is_empty(), "{:?}", temp_names(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rollback_cleanup_failure_is_reported_in_error() {
        let zip = payload::test_payload_zip(crate::VERSION);
        let (root, dir) = temp_install_root("rollback-fail");
        let ops = FakeOps {
            fail_registry: Some("拒绝访问".to_string()),
            fail_delete_shortcut: Some("快捷方式被占用".to_string()),
            ..Default::default()
        };
        let error = install_with(
            &zip,
            b"MZ fake uninstaller",
            &config(&dir),
            &folders(),
            &dirs(),
            &|_| Ok(()),
            &ops,
            &mut |_| {},
        )
        .unwrap_err();
        let text = error.to_string();
        assert!(text.contains("回滚未完成"), "{text}");
        assert!(text.contains("删除快捷方式"), "{text}");
        assert!(!dir.exists(), "暂存/目标目录仍应清理");
        assert!(temp_names(&root).is_empty(), "{:?}", temp_names(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn overwrite_commit_failure_restores_original_tree() {
        let zip = payload::test_payload_zip(crate::VERSION);
        let (root, dir) = temp_install_root("commit-fail");
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("data/keep.txt"), b"keep").unwrap();
        std::fs::write(dir.join(crate::APP_FILE_NAME), b"old-app").unwrap();
        std::fs::write(dir.join("old-only.txt"), b"old-only").unwrap();
        let fs = FakeFs {
            fail_renames: vec![RenameFailure {
                from_contains: STAGING_PREFIX.to_string(),
                to: dir.clone(),
            }],
            ..Default::default()
        };
        let ops = FakeOps::default();
        let error = install_with_fs(
            &zip,
            b"MZ fake uninstaller",
            &config(&dir),
            &folders(),
            &dirs(),
            &|_| Ok(()),
            &ops,
            &mut |_| {},
            &fs,
        )
        .unwrap_err();
        assert!(error.retryable());
        assert!(error.to_string().contains("启用新安装目录失败"), "{error}");
        assert!(error.to_string().contains("恢复原安装目录"), "{error}");
        assert_eq!(
            std::fs::read(dir.join(crate::APP_FILE_NAME)).unwrap(),
            b"old-app"
        );
        assert_eq!(
            std::fs::read(dir.join("old-only.txt")).unwrap(),
            b"old-only"
        );
        assert_eq!(std::fs::read(dir.join("data/keep.txt")).unwrap(), b"keep");
        assert!(!dir.join("LICENSE").exists());
        assert_eq!(ops.deleted_shortcuts.borrow().len(), 2);
        assert!(ops.registry.borrow().is_none());
        assert!(*ops.registry_deleted.borrow());
        assert!(temp_names(&root).is_empty(), "{:?}", temp_names(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn repeated_install_preserves_data_and_leaves_no_temp_dirs() {
        let zip = payload::test_payload_zip(crate::VERSION);
        let (root, dir) = temp_install_root("repeat");
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("data/keep.txt"), b"keep").unwrap();
        for round in 0..2 {
            let ops = FakeOps::default();
            let report = install_with(
                &zip,
                b"MZ fake uninstaller",
                &config(&dir),
                &folders(),
                &dirs(),
                &|_| Ok(()),
                &ops,
                &mut |_| {},
            )
            .unwrap_or_else(|error| panic!("第 {round} 次安装失败：{error}"));
            assert_eq!(report.files_written, 13);
            assert!(report.data_preserved);
            assert_eq!(report.shortcuts.len(), 2);
            assert_eq!(std::fs::read(dir.join("data/keep.txt")).unwrap(), b"keep");
            assert!(temp_names(&root).is_empty(), "{:?}", temp_names(&root));
        }
        assert!(dir.join(crate::APP_FILE_NAME).is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn backup_cleanup_failure_is_reported_not_masked() {
        let zip = payload::test_payload_zip(crate::VERSION);
        let (root, dir) = temp_install_root("backup-warn");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(crate::APP_FILE_NAME), b"old-app").unwrap();
        std::fs::write(dir.join("old-only.txt"), b"old-only").unwrap();
        let fs = FakeFs {
            fail_remove_file_suffix: vec!["old-only.txt".to_string()],
            ..Default::default()
        };
        let ops = FakeOps::default();
        let report = install_with_fs(
            &zip,
            b"MZ fake uninstaller",
            &config(&dir),
            &folders(),
            &dirs(),
            &|_| Ok(()),
            &ops,
            &mut |_| {},
            &fs,
        )
        .unwrap();
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("旧版本程序备份目录")),
            "{:?}",
            report.warnings
        );
        assert!(!temp_names(&root).is_empty(), "备份目录应保留并如实告警");
        let _ = std::fs::remove_dir_all(&root);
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
