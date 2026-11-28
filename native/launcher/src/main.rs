//! TooDesktop 便携版应急启动器。
//!
//! 问题背景：Electron/Chromium 沙箱无法从 SMB 网络盘派生子进程，
//! 直接双击网络盘上的 `TooDesktop.exe` 会在 GPU/渲染进程 launch-failed
//! 后 FATAL 退出。本启动器负责：
//!
//! 1. 判定自身所在位置是否网络盘（UNC 前缀或 `GetDriveTypeW == DRIVE_REMOTE`）；
//! 2. 网络盘：以 `--no-sandbox` + 过滤重复开关后的原始参数启动同目录
//!    `TooDesktop-app.exe`；本地盘：参数原样透传（保留沙箱）；
//! 3. 透传工作目录与环境变量，等待子进程并透传退出码；
//! 4. 通过 Job Object 保证本启动器退出/被杀时子进程一并终止；
//! 5. `TooDesktop-app.exe` 缺失时弹出简明中文消息框并以非零码退出。
//!
//! 打包约定：发布时真正的 Electron 主程序改名为 `TooDesktop-app.exe`，
//! 本启动器命名为 `TooDesktop.exe`。

#![cfg_attr(not(test), windows_subsystem = "windows")]

mod logic;

use std::env;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::process::exit;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Threading::{
    CreateProcessW, GetExitCodeProcess, ResumeThread, WaitForSingleObject, CREATE_SUSPENDED,
    INFINITE, PROCESS_INFORMATION, STARTUPINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

use logic::DriveKind;

/// 打包约定：真正的 Electron 主程序名。
const APP_EXE_NAME: &str = "TooDesktop-app.exe";

/// 退出码：缺文件。
const EXIT_MISSING_APP: i32 = 2;
/// 退出码：拉起子进程失败。
const EXIT_SPAWN_FAILED: i32 = 3;
/// 退出码：启动器自身运行环境异常。
const EXIT_INTERNAL: i32 = 4;

const MSG_CAPTION: &str = "TooDesktop";
const MSG_MISSING_APP: &str = "无法启动 TooDesktop。\n\
    缺少程序文件 TooDesktop-app.exe。\n\
    请检查程序所在文件夹是否完整，或重新解压便携包后重试。";
const MSG_GENERIC: &str = "无法启动 TooDesktop。\n\
    程序启动失败，请重新解压便携包或重新启动电脑后重试。";

fn main() {
    // argv[0] 之后的原始命令行参数（非法 Unicode 以替换字符兜底，绝不 panic）。
    let raw_args: Vec<String> = env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

    let exe: PathBuf = match env::current_exe() {
        Ok(p) => p,
        Err(_) => {
            show_error(MSG_GENERIC);
            exit(EXIT_INTERNAL);
        }
    };

    let dir: &Path = exe.parent().unwrap_or_else(|| Path::new("."));
    let app_path = dir.join(APP_EXE_NAME);
    if !app_path.is_file() {
        show_error(MSG_MISSING_APP);
        exit(EXIT_MISSING_APP);
    }

    let exe_str = exe.to_string_lossy().into_owned();
    let network = logic::is_network_path(&exe_str, &probe_drive_kind);
    let launch_args = logic::build_args(&raw_args, network);

    let app_str = app_path.to_string_lossy().into_owned();
    match launch(&app_str, &launch_args) {
        Ok(code) => exit(code as i32),
        Err(()) => {
            show_error(MSG_GENERIC);
            exit(EXIT_SPAWN_FAILED);
        }
    }
}

/// 生产探测器：调用 `GetDriveTypeW` 判定盘符根目录类型。
fn probe_drive_kind(root: &str) -> DriveKind {
    let wide = to_wide(root);
    let raw = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
    DriveKind::from_win32(drive_type_raw(raw))
}

/// `GetDriveTypeW` 返回类型在不同 windows crate 版本中可能是
/// `u32` 或 `DRIVE_TYPE` 新类型；统一取其数值。
#[allow(clippy::unnecessary_cast)]
fn drive_type_raw(raw: u32) -> u32 {
    raw as u32
}

/// 拉起 `TooDesktop-app.exe` 并等待退出。
///
/// - 子进程继承本启动器的环境变量与工作目录（`lpEnvironment` /
///   `lpCurrentDirectory` 传 NULL）；
/// - 进程创建后先挂起，纳入 Job Object（`KILL_ON_JOB_CLOSE`）再恢复，
///   保证本启动器退出时子进程被终止；
/// - 返回子进程退出码。
fn launch(app: &str, args: &[String]) -> Result<u32, ()> {
    let cmdline = logic::build_command_line(app, args);
    // CreateProcessW 可能原地改写命令行缓冲区，缓冲区本身必须可写；
    // Vec 的堆内存满足要求（绑定无需 mut）。
    let cmdline_w = to_wide(&cmdline);
    let app_w = to_wide(app);

    unsafe {
        let job = create_kill_on_close_job();

        let mut si: STARTUPINFOW = zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = zeroed();

        let created = CreateProcessW(
            PCWSTR(app_w.as_ptr()),
            Some(PWSTR(cmdline_w.as_ptr() as *mut u16)),
            None,
            None,
            false.into(),
            CREATE_SUSPENDED,
            None,
            PCWSTR::null(),
            &si,
            &mut pi,
        );

        if created.is_err() {
            if let Some(job) = job {
                let _ = CloseHandle(job);
            }
            return Err(());
        }

        // 尽最大努力纳入 Job Object；失败不阻塞启动（降级为不自动清理）。
        if let Some(job) = job {
            let _ = AssignProcessToJobObject(job, pi.hProcess);
        }

        let _ = ResumeThread(pi.hThread);
        let _ = CloseHandle(pi.hThread);

        WaitForSingleObject(pi.hProcess, INFINITE);

        let mut code: u32 = 1;
        let _ = GetExitCodeProcess(pi.hProcess, &mut code);
        let _ = CloseHandle(pi.hProcess);
        if let Some(job) = job {
            let _ = CloseHandle(job);
        }
        Ok(code)
    }
}

/// 创建「关闭即杀」的 Job Object；失败返回 `None`（降级运行）。
fn create_kill_on_close_job() -> Option<HANDLE> {
    unsafe {
        let job = CreateJobObjectW(None, PCWSTR::null()).ok()?;
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION as *const c_void,
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if ok.is_err() {
            let _ = CloseHandle(job);
            return None;
        }
        Some(job)
    }
}

/// 弹出简明错误消息框（无控制台 GUI 程序的唯一提示通道）。
fn show_error(text: &str) {
    let text_w = to_wide(text);
    let caption_w = to_wide(MSG_CAPTION);
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(text_w.as_ptr()),
            PCWSTR(caption_w.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// 转 NUL 结尾的 UTF-16 宽字符串。
fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
