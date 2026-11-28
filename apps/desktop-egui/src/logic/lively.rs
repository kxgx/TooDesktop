//! Lively 壁纸后端（P4a）：公开 CLI 控制、playlist 快照、看门狗与退出恢复。
//!
//! 规范来源：
//! - `packages/integrations/lively.ts`（`ensure/apply/stop/settings/close`）；
//! - `packages/integrations/lively-process.ts`（进程探测、12 s 就绪、`--shutdown true`）；
//! - `packages/integrations/lively-profile.ts`（后台配置 `SysTrayIcon/Startup/IsFirstRun`）；
//! - `docs/contracts/wallpaper-v1.md`、`docs/architecture.md:110,138-141`。
//!
//! 行为：
//! - 只通过**参数数组**调用公开 CLI（`setwp` / `closewp` / `app` / `screenshot` /
//!   `setprop`），不拼 Shell；
//! - 启动/复用引擎后等待 gRPC 命名管道就绪（12 s），再隐藏界面；
//! - 应用壁纸前后核对 `WallpaperLayout.json` 并截图确认（不能把 CLI 返回当画面已显示）；
//! - 看门狗每秒检查一次引擎进程；进程退出 → 记录 `Crashed`、清空应用计划、恢复系统桌面；
//! - 退出产品 `close()` → `closewp` → `app --shutdown true` → 等待进程退出；
//! - **缺 Lively 时优雅降级**：`ensure/apply/settings` 返回 `backend_unavailable`
//!   （文案 `找不到 Lively 壁纸引擎，请先运行环境安装`），`health` 为 `Missing`，
//!   `stop/close` 不 panic。
//!
//! 测试约定：默认 `cargo test` 不启动任何进程；命令序列/看门狗/降级都注入
//! [`LivelyRunner`] 假实现。真实 Lively 用例需要本机安装（本机 `.runtime/lively` 为空，
//! 见 `docs/p4a-native-playback-report.md` 的遗留项）。

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;
use uuid::Uuid;

use super::playback::{BackendHealth, PlaylistState, WallpaperBackend, WallpaperPlan};
use super::store::StoreError;
use super::{current_exe, repo_root};

/// 覆盖 Lively 路径（直接生效）。
pub const ENV_LIVELY: &str = "TOO_LIVELY_EXE";
/// 引擎启动就绪上限（`lively-process.ts:12`：12 s）。
pub const STARTUP_TIMEOUT_MS: u64 = 12_000;
/// 单次 CLI 调用上限（`lively-process.ts:24`：8 s）。
pub const COMMAND_TIMEOUT_MS: u64 = 8_000;
/// 关闭引擎等待上限（`lively-process.ts:63`：40 × 200 ms）。
pub const SHUTDOWN_TIMEOUT_MS: u64 = 8_000;
/// 看门狗检查间隔。
pub const WATCHDOG_INTERVAL_MS: u64 = 1_000;
/// 截图确认尝试次数（`lively.ts:189`：12 次）。
pub const VERIFY_ATTEMPTS: u32 = 12;
/// 截图确认间隔（`lively.ts:190`：700 ms）。
pub const VERIFY_DELAY_MS: u64 = 700;
/// 旧布局清空等待次数（`lively.ts:89`：30 × 100 ms）。
pub const LAYOUT_ATTEMPTS: u32 = 30;
/// 旧布局清空间隔。
pub const LAYOUT_DELAY_MS: u64 = 100;

/// 缺 Lively 的文案（`lively.ts:33` 逐字）。
pub const MSG_LIVELY_MISSING: &str = "找不到 Lively 壁纸引擎，请先运行环境安装";
/// 他人 Lively 占用（`lively-process.ts:19` 逐字）。
pub const MSG_LIVELY_CONFLICT: &str = "电脑上另一个 Lively 壁纸程序正在运行，TooDesktop 用不了壁纸。请在任务栏右下角找到 Lively 图标，右键退出后再试";
/// 空计划（`lively.ts:150` 逐字）。
pub const MSG_NO_TARGETS: &str = "没有可用的壁纸目标屏幕";
/// 旧布局未关闭（`lively.ts:101` 逐字）。
pub const MSG_LAYOUT_BUSY: &str = "旧壁纸未能及时关闭，未应用新的显示布局";
/// 未返回画面（`lively.ts:196` 逐字）。
pub const MSG_NO_FRAME: &str = "引擎未返回壁纸画面，当前选择尚未保存";
/// 引擎提前退出（`lively-process.ts:52` 逐字）。
pub const MSG_ENGINE_EXIT: &str = "壁纸引擎启动后提前退出";
/// 关闭超时（`lively-process.ts:67` 逐字）。
pub const MSG_SHUTDOWN_TIMEOUT: &str = "壁纸引擎未在退出期限内关闭";

/// Lively 公开 CLI 的屏幕适配 scaler（`lively.ts:170`）。
pub fn scaler_for(fit: super::store::contracts::WallpaperFit) -> i64 {
    use super::store::contracts::WallpaperFit;
    match fit {
        WallpaperFit::Center => 0,
        WallpaperFit::Stretch => 1,
        WallpaperFit::Contain => 2,
        WallpaperFit::Cover => 3,
    }
}

/// 定位 `Lively.exe`：`TOO_LIVELY_EXE` → 打包 → 开发 `.runtime/lively`。
pub fn lively_path() -> Option<PathBuf> {
    lively_path_for(
        &current_exe(),
        std::env::var_os(ENV_LIVELY).as_deref(),
        repo_root().as_deref(),
    )
}

/// [`lively_path`] 的可注入版本（纯候选表 + 存在性选择）。
pub(crate) fn lively_path_for(
    exe: &Path,
    env_override: Option<&std::ffi::OsStr>,
    repo: Option<&Path>,
) -> Option<PathBuf> {
    // `TOO_LIVELY_EXE` 直接生效（不校验存在性；缺失时 `ensure` 报找不到）。
    if let Some(raw) = env_override.filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(raw));
    }
    lively_candidates(exe, None, repo)
        .into_iter()
        .find(|path| path.is_file())
}

/// 候选路径（按优先级；不碰文件系统）。
pub(crate) fn lively_candidates(
    exe: &Path,
    env_override: Option<&std::ffi::OsStr>,
    repo: Option<&Path>,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(raw) = env_override.filter(|value| !value.is_empty()) {
        candidates.push(PathBuf::from(raw));
        return candidates;
    }
    if let Some(dir) = exe.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        candidates.push(dir.join("resources").join("lively").join("Lively.exe"));
        candidates.push(dir.join("lively").join("Lively.exe"));
    }
    if let Some(root) = repo {
        candidates.push(root.join(".runtime").join("lively").join("Lively.exe"));
        candidates.push(root.join("resources").join("lively").join("Lively.exe"));
    }
    candidates
}

/// `%LOCALAPPDATA%/Lively Wallpaper`（可用构造参数覆盖）。
pub fn default_profile_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("Lively Wallpaper")
}

// ---------------------------------------------------------------------------
// 命令执行器（可注入假实现）
// ---------------------------------------------------------------------------

/// Lively CLI / 进程探测端口。
pub trait LivelyRunner: Send {
    /// 执行一次 CLI（成功 = 退出码 0）。
    fn run(
        &mut self,
        executable: &Path,
        args: &[String],
        timeout_ms: u64,
    ) -> Result<(), StoreError>;
    /// 启动引擎并返回 PID。
    fn launch(&mut self, executable: &Path) -> Result<u32, StoreError>;
    /// 进程是否存活。
    fn is_alive(&mut self, pid: u32) -> bool;
    /// 查找同会话的 `Lively.exe`；发现**别的安装路径**返回 `backend_conflict`。
    fn find_process(&mut self, executable: &Path) -> Result<Option<u32>, StoreError>;
    /// 等待 gRPC 命名管道就绪。
    fn wait_ready(
        &mut self,
        executable: &Path,
        pid: u32,
        timeout_ms: u64,
    ) -> Result<(), StoreError>;
    /// 等待进程退出。
    fn wait_exit(&mut self, pid: u32, timeout_ms: u64) -> bool;
}

/// 真实执行器：`CREATE_NO_WINDOW` 子进程 + Windows 进程/命名管道探测。
#[derive(Debug, Default)]
pub struct SystemRunner;

impl SystemRunner {
    fn run_output(
        &mut self,
        executable: &Path,
        args: &[String],
        timeout_ms: u64,
    ) -> Result<std::process::Output, StoreError> {
        let mut command = Command::new(executable);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn().map_err(|error| {
            StoreError::new("backend_unavailable", format!("壁纸引擎调用失败：{error}"))
        })?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => {
                    let output = child.wait_with_output().map_err(|error| {
                        StoreError::new("backend_unavailable", format!("壁纸引擎调用失败：{error}"))
                    })?;
                    return Ok(output);
                }
                Ok(None) => {}
                Err(error) => {
                    return Err(StoreError::new(
                        "backend_unavailable",
                        format!("壁纸引擎调用失败：{error}"),
                    ))
                }
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(StoreError::new(
                    "backend_unavailable",
                    "壁纸引擎调用失败：命令超时",
                ));
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

impl LivelyRunner for SystemRunner {
    fn run(
        &mut self,
        executable: &Path,
        args: &[String],
        timeout_ms: u64,
    ) -> Result<(), StoreError> {
        let output = self.run_output(executable, args, timeout_ms)?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        let code = output
            .status
            .code()
            .map(|code| code.to_string())
            .unwrap_or_else(|| "unknown".to_string());
        let detail = stderr.trim();
        let message = if detail.is_empty() {
            format!("壁纸引擎调用失败：命令退出码 {code}")
        } else {
            format!("壁纸引擎调用失败：命令退出码 {code}: {detail}")
        };
        Err(StoreError::new("backend_unavailable", message))
    }

    fn launch(&mut self, executable: &Path) -> Result<u32, StoreError> {
        let mut command = Command::new(executable);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let child: Child = command.spawn().map_err(|error| {
            StoreError::new(
                "backend_unavailable",
                format!("壁纸引擎进程启动失败：{error}"),
            )
        })?;
        Ok(child.id())
    }

    fn is_alive(&mut self, pid: u32) -> bool {
        process_alive(pid)
    }

    fn find_process(&mut self, executable: &Path) -> Result<Option<u32>, StoreError> {
        // 与 `lively-process.ts:15` 同一 PowerShell 查询（同会话、按可执行路径区分）。
        let script = "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new(); $taskSessionId = (Get-Process -Id $PID).SessionId; ConvertTo-Json -Compress -InputObject @(Get-CimInstance Win32_Process -Filter \"name = 'Lively.exe'\" | Where-Object { $_.SessionId -eq $taskSessionId } | Select-Object ProcessId, ExecutablePath)";
        let output = match self.run_output(
            Path::new("powershell.exe"),
            &[
                "-NoProfile".to_string(),
                "-NonInteractive".to_string(),
                "-Command".to_string(),
                script.to_string(),
            ],
            COMMAND_TIMEOUT_MS,
        ) {
            Ok(output) if output.status.success() => output,
            // 没有 PowerShell / 查询失败：按「未发现引擎」处理，启动新进程。
            _ => return Ok(None),
        };
        let text = String::from_utf8_lossy(&output.stdout);
        let text = text.trim_start_matches('\u{feff}');
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return Ok(None);
        };
        let entries = match value {
            Value::Array(entries) => entries,
            Value::Object(_) => vec![value],
            _ => Vec::new(),
        };
        let mut first = None;
        for entry in entries {
            let pid = entry.get("ProcessId").and_then(Value::as_u64).unwrap_or(0) as u32;
            let path = entry.get("ExecutablePath").and_then(Value::as_str);
            let same = path
                .map(|path| same_path(Path::new(path), executable))
                .unwrap_or(false);
            if !same {
                return Err(StoreError::new("backend_conflict", MSG_LIVELY_CONFLICT));
            }
            if pid != 0 && first.is_none() {
                first = Some(pid);
            }
        }
        Ok(first)
    }

    fn wait_ready(
        &mut self,
        _executable: &Path,
        pid: u32,
        timeout_ms: u64,
    ) -> Result<(), StoreError> {
        let username = std::env::var("USERNAME").unwrap_or_default();
        let pipe = format!("Grpc_LIVELY:DESKTOPWALLPAPERSYSTEM{username}");
        let attempts = (timeout_ms / 200).max(1);
        for _ in 0..attempts {
            if !self.is_alive(pid) {
                return Err(StoreError::new("backend_unavailable", MSG_ENGINE_EXIT));
            }
            if pipe_exists(&pipe) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Err(startup_timeout_error(timeout_ms))
    }

    fn wait_exit(&mut self, pid: u32, timeout_ms: u64) -> bool {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            if !self.is_alive(pid) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    let normalize = |path: &Path| {
        path.canonicalize()
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .to_lowercase()
    };
    normalize(left) == normalize(right)
}

/// 启动就绪超时文案（`lively-process.ts:56`：秒数）。
fn startup_timeout_error(timeout_ms: u64) -> StoreError {
    StoreError::new(
        "backend_unavailable",
        format!("壁纸引擎在 {} 秒内未完成启动", timeout_ms.div_ceil(1000)),
    )
}

#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return false;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code) != 0;
        CloseHandle(handle);
        ok && code == STILL_ACTIVE as u32
    }
}

#[cfg(not(windows))]
fn process_alive(pid: u32) -> bool {
    pid != 0
}

fn pipe_exists(name: &str) -> bool {
    let target = name.to_lowercase();
    std::fs::read_dir(r"\\.\pipe\")
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .any(|entry| entry.file_name().to_string_lossy().to_lowercase() == target)
        })
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// 后端
// ---------------------------------------------------------------------------

/// Lively 壁纸后端。
pub struct LivelyBackend {
    runner: Box<dyn LivelyRunner>,
    executable: PathBuf,
    profile_dir: PathBuf,
    evidence_dir: PathBuf,
    check_executable: bool,
    pid: Option<u32>,
    closing: bool,
    applied: Option<WallpaperPlan>,
    transport: Option<(bool, i64)>,
    health: BackendHealth,
    owned_engine: bool,
    config_written: bool,
    watchdog_interval_ms: u64,
    last_watchdog_ms: u64,
    verify_attempts: u32,
    verify_delay_ms: u64,
    layout_attempts: u32,
    layout_delay_ms: u64,
}

impl LivelyBackend {
    /// 按 [`lively_path`] 定位；`evidence_dir` 放截图证据。
    pub fn discover(evidence_dir: impl Into<PathBuf>) -> Self {
        let executable = lively_path().unwrap_or_default();
        let health = if executable.is_file() {
            BackendHealth::Ready
        } else {
            BackendHealth::Missing
        };
        Self {
            runner: Box::new(SystemRunner),
            executable,
            profile_dir: default_profile_dir(),
            evidence_dir: evidence_dir.into(),
            check_executable: true,
            pid: None,
            closing: false,
            applied: None,
            transport: None,
            health,
            owned_engine: false,
            config_written: false,
            watchdog_interval_ms: WATCHDOG_INTERVAL_MS,
            last_watchdog_ms: 0,
            verify_attempts: VERIFY_ATTEMPTS,
            verify_delay_ms: VERIFY_DELAY_MS,
            layout_attempts: LAYOUT_ATTEMPTS,
            layout_delay_ms: LAYOUT_DELAY_MS,
        }
    }

    /// 显式路径（诊断/测试）。
    pub fn with_paths(
        executable: impl Into<PathBuf>,
        profile_dir: impl Into<PathBuf>,
        evidence_dir: impl Into<PathBuf>,
    ) -> Self {
        let executable = executable.into();
        let health = if executable.is_file() {
            BackendHealth::Ready
        } else {
            BackendHealth::Missing
        };
        Self {
            runner: Box::new(SystemRunner),
            executable,
            profile_dir: profile_dir.into(),
            evidence_dir: evidence_dir.into(),
            check_executable: true,
            pid: None,
            closing: false,
            applied: None,
            transport: None,
            health,
            owned_engine: false,
            config_written: false,
            watchdog_interval_ms: WATCHDOG_INTERVAL_MS,
            last_watchdog_ms: 0,
            verify_attempts: VERIFY_ATTEMPTS,
            verify_delay_ms: VERIFY_DELAY_MS,
            layout_attempts: LAYOUT_ATTEMPTS,
            layout_delay_ms: LAYOUT_DELAY_MS,
        }
    }

    /// 注入命令执行器（测试；默认不校验 exe 存在性）。
    pub fn with_runner(
        runner: Box<dyn LivelyRunner>,
        executable: impl Into<PathBuf>,
        profile_dir: impl Into<PathBuf>,
        evidence_dir: impl Into<PathBuf>,
    ) -> Self {
        let executable = executable.into();
        Self {
            runner,
            executable,
            profile_dir: profile_dir.into(),
            evidence_dir: evidence_dir.into(),
            check_executable: false,
            pid: None,
            closing: false,
            applied: None,
            transport: None,
            health: BackendHealth::Ready,
            owned_engine: false,
            config_written: false,
            watchdog_interval_ms: WATCHDOG_INTERVAL_MS,
            last_watchdog_ms: 0,
            verify_attempts: 1,
            verify_delay_ms: 0,
            layout_attempts: 1,
            layout_delay_ms: 0,
        }
    }

    #[cfg(test)]
    fn fast_timings(mut self) -> Self {
        self.verify_attempts = 1;
        self.verify_delay_ms = 0;
        self.layout_attempts = 1;
        self.layout_delay_ms = 0;
        self
    }

    #[cfg(test)]
    fn set_watchdog_interval(mut self, millis: u64) -> Self {
        self.watchdog_interval_ms = millis;
        self
    }

    /// 已应用的播放列表快照（playlist 同步）。
    pub fn playlist(&self) -> Option<&PlaylistState> {
        self.applied.as_ref()?.playlist.as_ref()
    }

    /// 最近一次应用的计划（诊断/测试）。
    pub fn applied_plan(&self) -> Option<&WallpaperPlan> {
        self.applied.as_ref()
    }

    /// 引擎 PID（诊断/测试）。
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// 是否由本后端启动引擎。
    pub fn owned_engine(&self) -> bool {
        self.owned_engine
    }

    /// 组合命令：`setwp` / `closewp` / `app` / `screenshot` / `setprop`。
    fn command(&mut self, args: &[&str]) -> Result<(), StoreError> {
        let owned = args
            .iter()
            .map(|value| value.to_string())
            .collect::<Vec<_>>();
        self.runner
            .run(&self.executable, &owned, COMMAND_TIMEOUT_MS)
    }

    fn command_strings(&mut self, args: Vec<String>) -> Result<(), StoreError> {
        self.runner.run(&self.executable, &args, COMMAND_TIMEOUT_MS)
    }

    /// 合并后台偏好 `SysTrayIcon=false, Startup=false, IsFirstRun=false`（`lively-profile.ts:8`）。
    fn configure_profile(&mut self) -> Result<(), StoreError> {
        if self.config_written || self.profile_dir.as_os_str().is_empty() {
            return Ok(());
        }
        let settings = self.profile_dir.join("Settings.json");
        let raw = match std::fs::read(&settings) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // 首次运行由 Lively 自己写配置；没有旧配置就不创建，避免破坏其迁移。
                self.config_written = true;
                return Ok(());
            }
            Err(error) => {
                return Err(StoreError::new(
                    "backend_unavailable",
                    format!("无法读取壁纸引擎配置：{error}"),
                ))
            }
        };
        let text = String::from_utf8_lossy(&raw);
        let text = text.trim_start_matches('\u{feff}');
        let mut value: Value = serde_json::from_str(text).map_err(|error| {
            StoreError::new(
                "backend_unavailable",
                format!("无法读取壁纸引擎配置：{error}"),
            )
        })?;
        let Some(object) = value.as_object_mut() else {
            return Err(StoreError::new(
                "backend_unavailable",
                "无法读取壁纸引擎配置：配置不是对象",
            ));
        };
        let mut changed = false;
        for (key, wanted) in [
            ("SysTrayIcon", false),
            ("Startup", false),
            ("IsFirstRun", false),
        ] {
            if object.get(key).and_then(Value::as_bool) != Some(wanted) {
                object.insert(key.to_string(), Value::Bool(wanted));
                changed = true;
            }
        }
        if changed {
            let backup = self.profile_dir.join("Settings.before-too-desktop.json");
            if !backup.exists() {
                let _ = std::fs::write(&backup, &raw);
            }
            if let Some(parent) = settings.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(
                &settings,
                serde_json::to_vec_pretty(&value).map_err(StoreError::invalid_data)?,
            )
            .map_err(|error| {
                StoreError::new(
                    "backend_unavailable",
                    format!("无法写入壁纸引擎配置：{error}"),
                )
            })?;
        }
        self.config_written = true;
        Ok(())
    }

    /// 清掉旧播放器并确认布局清空。
    fn clear_players(&mut self, monitors: &[u32]) -> Result<(), StoreError> {
        for monitor in monitors {
            self.command(&["closewp", "--monitor", &monitor.to_string()])?;
        }
        self.command(&["closewp", "--monitor", "-1"])?;
        self.wait_for_empty_layout()
    }

    fn wait_for_empty_layout(&mut self) -> Result<(), StoreError> {
        let path = self.profile_dir.join("WallpaperLayout.json");
        for _ in 0..self.layout_attempts {
            let empty = std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .map(|value| value.as_array().is_some_and(|list| list.is_empty()))
                .unwrap_or(true);
            if empty {
                return Ok(());
            }
            if self.layout_delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(self.layout_delay_ms));
            }
        }
        Err(StoreError::new("backend_unavailable", MSG_LAYOUT_BUSY))
    }

    fn verify_frames(&mut self, plan: &WallpaperPlan) -> Result<(), StoreError> {
        if self.verify_attempts == 0 {
            return Ok(());
        }
        let monitors: Vec<Option<u32>> = match plan.layout {
            super::playback::LivelyLayout::Span => vec![None],
            super::playback::LivelyLayout::Duplicate => {
                plan.monitors.iter().copied().map(Some).collect()
            }
            super::playback::LivelyLayout::Per => {
                plan.targets.iter().map(|target| target.monitor).collect()
            }
        };
        if monitors.is_empty() {
            return Ok(());
        }
        let _ = std::fs::create_dir_all(&self.evidence_dir);
        let frames = monitors
            .iter()
            .map(|_| {
                self.evidence_dir
                    .join(format!("wallpaper-{}.jpg", Uuid::new_v4()))
            })
            .collect::<Vec<_>>();
        let result = (|| {
            for _ in 0..self.verify_attempts {
                for (index, frame) in frames.iter().enumerate() {
                    let mut args = vec![
                        "screenshot".to_string(),
                        "--file".to_string(),
                        frame.to_string_lossy().into_owned(),
                    ];
                    if let Some(Some(monitor)) = monitors.get(index) {
                        args.push("--monitor".to_string());
                        args.push(monitor.to_string());
                    }
                    // 截图失败是「还没画出来」，继续重试；最终仍失败才报错。
                    let _ = self.command_strings(args);
                }
                if self.verify_delay_ms > 0 {
                    std::thread::sleep(Duration::from_millis(self.verify_delay_ms));
                }
                let all_ready = frames.iter().all(|frame| {
                    std::fs::metadata(frame)
                        .map(|metadata| metadata.len() > 100)
                        .unwrap_or(false)
                });
                if all_ready {
                    return Ok(());
                }
            }
            Err(StoreError::new("backend_unavailable", MSG_NO_FRAME))
        })();
        for frame in frames {
            let _ = std::fs::remove_file(frame);
        }
        result
    }
}

impl WallpaperBackend for LivelyBackend {
    fn ensure(&mut self) -> Result<(), StoreError> {
        if self.closing {
            return Err(StoreError::new("closing", "壁纸引擎正在退出"));
        }
        if self.check_executable && !self.executable.is_file() {
            self.health = BackendHealth::Missing;
            return Err(StoreError::new("backend_unavailable", MSG_LIVELY_MISSING));
        }
        if self.pid.is_some_and(|pid| self.runner.is_alive(pid)) {
            return Ok(());
        }
        let existing = self.runner.find_process(&self.executable)?;
        if let Some(pid) = existing {
            self.pid = Some(pid);
            self.owned_engine = false;
            self.health = BackendHealth::Ready;
        } else {
            self.configure_profile()?;
            let pid = self.runner.launch(&self.executable)?;
            self.pid = Some(pid);
            self.owned_engine = true;
            if let Err(error) = self
                .runner
                .wait_ready(&self.executable, pid, STARTUP_TIMEOUT_MS)
            {
                self.health = BackendHealth::Crashed(error.message.clone());
                return Err(error);
            }
            self.command(&["app", "--showApp", "false", "--startup", "false"])?;
        }
        self.health = BackendHealth::Ready;
        Ok(())
    }

    fn apply(&mut self, plan: &WallpaperPlan) -> Result<(), StoreError> {
        if plan.targets.is_empty() {
            return Err(StoreError::new("invalid_request", MSG_NO_TARGETS));
        }
        self.ensure()?;
        self.clear_players(&plan.monitors)?;
        self.command(&["app", "--layout", plan.layout.as_str()])?;
        for target in &plan.targets {
            let mut args = vec![
                "setwp".to_string(),
                "--file".to_string(),
                target.path.to_string_lossy().into_owned(),
            ];
            if let Some(monitor) = target.monitor {
                args.push("--monitor".to_string());
                args.push(monitor.to_string());
            }
            self.command_strings(args)?;
        }
        let scaler = scaler_for(plan.fit);
        let property_monitors: Vec<Option<u32>> = match plan.layout {
            super::playback::LivelyLayout::Span => vec![None],
            super::playback::LivelyLayout::Duplicate => {
                plan.monitors.iter().copied().map(Some).collect()
            }
            super::playback::LivelyLayout::Per => {
                plan.targets.iter().map(|target| target.monitor).collect()
            }
        };
        for monitor in property_monitors {
            let mut args = vec!["setprop".to_string()];
            if let Some(monitor) = monitor {
                args.push("--monitor".to_string());
                args.push(monitor.to_string());
            }
            args.push("--property".to_string());
            args.push(format!("scaler={scaler}"));
            self.command_strings(args)?;
        }
        self.verify_frames(plan)?;
        self.transport = None;
        self.applied = Some(plan.clone());
        self.last_watchdog_ms = 0;
        self.health = BackendHealth::Ready;
        Ok(())
    }

    fn settings(&mut self, paused: bool, volume: i64) -> Result<(), StoreError> {
        self.ensure()?;
        // 与 `lively.ts:201-208` 相同：第一次（没有 transport）写音量；暂停状态变化才写播放。
        let volume_changed = self.transport.is_none();
        let paused_changed = self.transport.map(|(paused, _)| paused) != Some(paused);
        if volume_changed {
            self.command(&["app", "--volume", &volume.to_string()])?;
        }
        if paused_changed {
            self.command(&["app", "--play", if paused { "false" } else { "true" }])?;
        }
        self.transport = Some((paused, volume));
        Ok(())
    }

    fn stop(&mut self) -> Result<(), StoreError> {
        self.applied = None;
        self.transport = None;
        if self.pid.is_some_and(|pid| self.runner.is_alive(pid)) {
            self.command(&["closewp", "--monitor", "-1"])?;
        }
        Ok(())
    }

    fn close(&mut self) {
        if self.closing {
            return;
        }
        self.closing = true;
        self.applied = None;
        self.transport = None;
        let Some(pid) = self.pid.take() else {
            return;
        };
        if !self.runner.is_alive(pid) {
            return;
        }
        let _ = self.command(&["closewp", "--monitor", "-1"]);
        let shutdown = self.command(&["app", "--shutdown", "true"]);
        if shutdown.is_err() || !self.runner.wait_exit(pid, SHUTDOWN_TIMEOUT_MS) {
            self.health = BackendHealth::Crashed(MSG_SHUTDOWN_TIMEOUT.to_string());
        }
    }

    fn health(&self) -> BackendHealth {
        if self.check_executable && !self.executable.is_file() {
            return BackendHealth::Missing;
        }
        self.health.clone()
    }

    fn tick(&mut self, now_ms: u64) {
        if self.closing || self.applied.is_none() {
            return;
        }
        if self.last_watchdog_ms != 0
            && now_ms.saturating_sub(self.last_watchdog_ms) < self.watchdog_interval_ms
        {
            return;
        }
        self.last_watchdog_ms = now_ms.max(1);
        let Some(pid) = self.pid else {
            return;
        };
        if self.runner.is_alive(pid) {
            return;
        }
        // 引擎进程退出：Lively 关闭时 Windows 自动露出原壁纸；清空计划并报告看门狗事件。
        self.pid = None;
        self.applied = None;
        self.transport = None;
        self.health = BackendHealth::Crashed("壁纸引擎已退出，桌面已恢复".to_string());
    }
}

impl Drop for LivelyBackend {
    fn drop(&mut self) {
        self.close();
    }
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::playback::{LivelyLayout, WallpaperTarget};
    use crate::logic::store::contracts::WallpaperFit;
    use std::sync::{Arc, Mutex};

    #[derive(Debug)]
    struct FakeState {
        commands: Vec<Vec<String>>,
        alive: bool,
        launched: u32,
        pid: u32,
        existing: Option<u32>,
        fail: Option<StoreError>,
        screenshot: bool,
    }

    impl Default for FakeState {
        fn default() -> Self {
            Self {
                commands: Vec::new(),
                alive: true,
                launched: 0,
                pid: 4242,
                existing: None,
                fail: None,
                screenshot: true,
            }
        }
    }

    struct FakeRunner {
        state: Arc<Mutex<FakeState>>,
    }

    impl FakeRunner {
        fn new() -> (Self, Arc<Mutex<FakeState>>) {
            let state = Arc::new(Mutex::new(FakeState::default()));
            (
                Self {
                    state: state.clone(),
                },
                state,
            )
        }
    }

    impl LivelyRunner for FakeRunner {
        fn run(
            &mut self,
            _executable: &Path,
            args: &[String],
            _timeout_ms: u64,
        ) -> Result<(), StoreError> {
            let mut state = self.state.lock().unwrap();
            state.commands.push(args.to_vec());
            if let Some(error) = &state.fail {
                return Err(error.clone());
            }
            if state.screenshot && args.first().map(String::as_str) == Some("screenshot") {
                if let Some(index) = args.iter().position(|value| value == "--file") {
                    if let Some(file) = args.get(index + 1) {
                        let _ = std::fs::write(file, vec![0u8; 256]);
                    }
                }
            }
            Ok(())
        }

        fn launch(&mut self, _executable: &Path) -> Result<u32, StoreError> {
            let mut state = self.state.lock().unwrap();
            state.launched += 1;
            state.alive = true;
            Ok(state.pid)
        }

        fn is_alive(&mut self, _pid: u32) -> bool {
            self.state.lock().unwrap().alive
        }

        fn find_process(&mut self, _executable: &Path) -> Result<Option<u32>, StoreError> {
            Ok(self.state.lock().unwrap().existing)
        }

        fn wait_ready(
            &mut self,
            _executable: &Path,
            _pid: u32,
            _timeout_ms: u64,
        ) -> Result<(), StoreError> {
            Ok(())
        }

        fn wait_exit(&mut self, _pid: u32, _timeout_ms: u64) -> bool {
            self.state.lock().unwrap().alive = false;
            true
        }
    }

    fn backend(dir: &Path) -> (LivelyBackend, Arc<Mutex<FakeState>>) {
        let (runner, state) = FakeRunner::new();
        std::fs::create_dir_all(dir.join("profile")).unwrap();
        // 布局文件默认为空，避免「旧壁纸未关闭」重试。
        let layout = dir.join("profile/WallpaperLayout.json");
        if !layout.exists() {
            std::fs::write(layout, b"[]").unwrap();
        }
        (
            LivelyBackend::with_runner(
                Box::new(runner),
                dir.join("Lively.exe"),
                dir.join("profile"),
                dir.join("evidence"),
            )
            .fast_timings()
            .set_watchdog_interval(0),
            state,
        )
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "p4a-lively-{tag}-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn plan(dir: &Path) -> WallpaperPlan {
        WallpaperPlan {
            layout: LivelyLayout::Per,
            fit: WallpaperFit::Cover,
            monitors: vec![1],
            targets: vec![WallpaperTarget {
                path: dir.join("wallpaper.png"),
                monitor: Some(1),
            }],
            paused: false,
            volume: 42,
            playlist: Some(PlaylistState {
                items: vec![dir.join("a.png"), dir.join("b.png")],
                index: 1,
                interval_ms: 60_000,
            }),
            hold_ms: 60_000,
        }
    }

    fn position(commands: &[Vec<String>], wanted: &[&str]) -> usize {
        commands
            .iter()
            .position(|args| args.iter().map(String::as_str).eq(wanted.iter().copied()))
            .unwrap_or_else(|| panic!("缺少命令 {wanted:?}，实际 {commands:?}"))
    }

    #[test]
    fn lively_path_candidates_follow_env_packaged_and_development_order() {
        let exe = Path::new("C:/install/TooDesktop/too-desktop-egui.exe");
        let repo = Path::new("C:/repo");
        let candidates = lively_candidates(exe, None, Some(repo));
        assert_eq!(
            candidates[0],
            PathBuf::from("C:/install/TooDesktop/resources/lively/Lively.exe")
        );
        assert_eq!(
            candidates[1],
            PathBuf::from("C:/install/TooDesktop/lively/Lively.exe")
        );
        assert!(candidates.contains(&PathBuf::from("C:/repo/.runtime/lively/Lively.exe")));
        assert_eq!(
            lively_candidates(
                exe,
                Some(std::ffi::OsStr::new("D:/Lively/Lively.exe")),
                Some(repo)
            ),
            vec![PathBuf::from("D:/Lively/Lively.exe")]
        );
        assert_eq!(
            lively_path_for(
                exe,
                Some(std::ffi::OsStr::new("D:/Lively/Lively.exe")),
                Some(repo)
            ),
            Some(PathBuf::from("D:/Lively/Lively.exe"))
        );
    }

    #[test]
    fn missing_lively_degrades_with_exact_message_and_never_panics() {
        let mut missing = LivelyBackend::with_paths(
            "Z:/definitely-missing/Lively.exe",
            "Z:/missing-profile",
            "Z:/missing-evidence",
        );
        let error = missing.ensure().expect_err("缺 Lively 必须报错");
        assert_eq!(error.code, "backend_unavailable");
        assert_eq!(error.message, MSG_LIVELY_MISSING);
        assert_eq!(missing.health(), BackendHealth::Missing);
        assert_eq!(
            missing
                .apply(&plan(Path::new("Z:/missing")))
                .unwrap_err()
                .message,
            MSG_LIVELY_MISSING
        );
        assert_eq!(
            missing.settings(false, 30).unwrap_err().message,
            MSG_LIVELY_MISSING
        );
        assert!(missing.stop().is_ok(), "缺 Lively 时停止是幂等空操作");
        missing.tick(1_000);
        missing.close();
        assert_eq!(missing.health(), BackendHealth::Missing);
    }

    #[test]
    fn apply_uses_public_cli_parameter_arrays_and_verifies_frames() {
        let dir = temp_dir("apply");
        let (mut backend, state) = backend(&dir);
        backend.apply(&plan(&dir)).expect("应用成功");
        let commands = state.lock().unwrap().commands.clone();
        let launched = position(
            &commands,
            &["app", "--showApp", "false", "--startup", "false"],
        );
        let close_one = position(&commands, &["closewp", "--monitor", "1"]);
        let close_all = position(&commands, &["closewp", "--monitor", "-1"]);
        let layout = position(&commands, &["app", "--layout", "per"]);
        let setwp = position(
            &commands,
            &[
                "setwp",
                "--file",
                dir.join("wallpaper.png").to_string_lossy().as_ref(),
                "--monitor",
                "1",
            ],
        );
        let scaler = position(
            &commands,
            &["setprop", "--monitor", "1", "--property", "scaler=3"],
        );
        assert!(launched < close_one, "先启动引擎再清旧壁纸：{commands:?}");
        assert!(close_one < close_all);
        assert!(close_all < layout);
        assert!(layout < setwp);
        assert!(setwp < scaler);
        assert!(commands
            .iter()
            .any(|args| args.first().map(String::as_str) == Some("screenshot")));
        assert_eq!(backend.playlist().map(|playlist| playlist.index), Some(1));
        assert_eq!(backend.health(), BackendHealth::Ready);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn duplicate_and_span_commands_match_ts_mapping() {
        let dir = temp_dir("layout");
        let (mut backend, state) = backend(&dir);
        let mut duplicate = plan(&dir);
        duplicate.layout = LivelyLayout::Duplicate;
        duplicate.fit = WallpaperFit::Contain;
        duplicate.targets = vec![WallpaperTarget {
            path: dir.join("wallpaper.png"),
            monitor: None,
        }];
        duplicate.monitors = vec![1, 2];
        backend.apply(&duplicate).expect("复制布局");
        {
            let commands = state.lock().unwrap().commands.clone();
            assert!(commands
                .iter()
                .any(|args| args == &vec!["app", "--layout", "duplicate"]));
            let setwp = commands
                .iter()
                .find(|args| args.first().map(String::as_str) == Some("setwp"))
                .expect("setwp");
            assert!(!setwp.contains(&"--monitor".to_string()));
            assert!(commands
                .iter()
                .any(|args| args == &vec!["setprop", "--monitor", "1", "--property", "scaler=2"]));
            assert!(commands
                .iter()
                .any(|args| args == &vec!["setprop", "--monitor", "2", "--property", "scaler=2"]));
        }
        let mut span = duplicate.clone();
        span.layout = LivelyLayout::Span;
        span.fit = WallpaperFit::Stretch;
        backend.apply(&span).expect("延展布局");
        {
            let commands = state.lock().unwrap().commands.clone();
            assert!(commands
                .iter()
                .any(|args| args == &vec!["app", "--layout", "span"]));
            assert!(commands
                .iter()
                .any(|args| args == &vec!["setprop", "--property", "scaler=1"]));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn empty_targets_rejected_with_ts_message() {
        let dir = temp_dir("empty");
        let (mut backend, _) = backend(&dir);
        let mut plan = plan(&dir);
        plan.targets.clear();
        let error = backend.apply(&plan).unwrap_err();
        assert_eq!(error.code, "invalid_request");
        assert_eq!(error.message, MSG_NO_TARGETS);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn old_non_empty_layout_is_reported_with_ts_message() {
        let dir = temp_dir("layout-busy");
        let (mut backend, _) = backend(&dir);
        std::fs::write(dir.join("profile/WallpaperLayout.json"), b"[{\"x\":1}]").unwrap();
        let error = backend.apply(&plan(&dir)).unwrap_err();
        assert_eq!(error.code, "backend_unavailable");
        assert_eq!(error.message, MSG_LAYOUT_BUSY);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn settings_sends_volume_once_and_play_on_pause_change() {
        let dir = temp_dir("settings");
        let (mut backend, state) = backend(&dir);
        backend.settings(false, 55).unwrap();
        backend.settings(false, 55).unwrap();
        backend.settings(true, 55).unwrap();
        let commands = state.lock().unwrap().commands.clone();
        let volume = commands
            .iter()
            .filter(|args| args == &&vec!["app", "--volume", "55"])
            .count();
        assert_eq!(volume, 1, "相同音量只发一次：{commands:?}");
        let play = commands
            .iter()
            .filter(|args| {
                args.first().map(String::as_str) == Some("app")
                    && args.contains(&"--play".to_string())
            })
            .collect::<Vec<_>>();
        assert_eq!(play.len(), 2, "暂停切换会再发一次 --play：{commands:?}");
        assert_eq!(play[0], &vec!["app", "--play", "true"]);
        assert_eq!(play[1], &vec!["app", "--play", "false"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn watchdog_restores_when_engine_dies_and_reports_crash() {
        let dir = temp_dir("watchdog");
        let (mut backend, state) = backend(&dir);
        backend.apply(&plan(&dir)).unwrap();
        assert_eq!(backend.health(), BackendHealth::Ready);
        state.lock().unwrap().alive = false;
        backend.tick(10_000);
        assert!(matches!(backend.health(), BackendHealth::Crashed(_)));
        assert!(backend.applied_plan().is_none(), "崩溃后清空播放计划");
        assert!(backend.playlist().is_none());
        // 已崩溃 → 再次 tick 不重复报告、不 panic。
        backend.tick(20_000);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn close_shuts_down_owned_engine() {
        let dir = temp_dir("close");
        let (mut backend, state) = backend(&dir);
        backend.apply(&plan(&dir)).unwrap();
        backend.close();
        let commands = state.lock().unwrap().commands.clone();
        assert!(commands
            .iter()
            .any(|args| args == &vec!["app", "--shutdown", "true"]));
        assert!(backend.pid().is_none());
        backend.close(); // 幂等
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn profile_gets_background_preferences_with_backup() {
        let dir = temp_dir("profile");
        let (mut backend, state) = backend(&dir);
        std::fs::write(
            dir.join("profile/Settings.json"),
            br#"{"SysTrayIcon":true,"Startup":true,"IsFirstRun":true,"WallpaperDir":"D:/Wallpapers"}"#,
        )
        .unwrap();
        backend
            .command(&["app", "--showApp", "false"])
            .expect("fake command");
        let ensure = backend.ensure();
        assert!(ensure.is_ok(), "{ensure:?}");
        let settings: Value =
            serde_json::from_slice(&std::fs::read(dir.join("profile/Settings.json")).unwrap())
                .unwrap();
        assert_eq!(settings["SysTrayIcon"], false);
        assert_eq!(settings["Startup"], false);
        assert_eq!(settings["IsFirstRun"], false);
        assert_eq!(settings["WallpaperDir"], "D:/Wallpapers", "其它设置保留");
        assert!(dir
            .join("profile/Settings.before-too-desktop.json")
            .exists());
        assert_eq!(state.lock().unwrap().launched, 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn engine_ready_and_shutdown_error_texts_match_ts() {
        assert_eq!(MSG_ENGINE_EXIT, "壁纸引擎启动后提前退出");
        assert_eq!(MSG_SHUTDOWN_TIMEOUT, "壁纸引擎未在退出期限内关闭");
        assert!(MSG_LIVELY_CONFLICT.starts_with("电脑上另一个 Lively"));
        // 就绪超时文案使用秒数（`lively-process.ts:56`）。
        assert_eq!(
            startup_timeout_error(12_000).message,
            "壁纸引擎在 12 秒内未完成启动"
        );
        assert_eq!(
            startup_timeout_error(0).message,
            "壁纸引擎在 0 秒内未完成启动"
        );
        // PID 0 一定不存在 → 提前退出文案。
        let mut runner = SystemRunner;
        let error = runner
            .wait_ready(Path::new("Lively.exe"), 0, 0)
            .expect_err("不存在的 pid 必须提前退出");
        assert_eq!(error.code, "backend_unavailable");
        assert_eq!(error.message, MSG_ENGINE_EXIT);
    }
}
