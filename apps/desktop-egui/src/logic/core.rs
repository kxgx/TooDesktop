//! too-core CLI 桥（`native/too-core/README.md`、`packages/ai/core-bridge.ts`）。
//!
//! 每次子命令起一个进程：stdout 是 NDJSON，先有若干行 `{"progress":{…}}`，最后一行是
//! `{"ok":true,"op":"…","data":{…}}` 或 `{"ok":false,"op":"…","error":{"code","message"}}`。
//! `error.message` 已经是面向用户的中文，原样上抛；`error.code` 沿用契约错误码
//!（`file_not_found`、`checksum_mismatch`、`disk_full`、`hardware_failed` 等）。
//!
//! 属于桥自身（不是 too-core 业务）的三种失败另有错误码：
//! `core_missing`（找不到/起不了 exe）、`core_timeout`（超时）、`core_no_result`（没有结果行）。
//!
//! 开发态 exe：`native/too-core/target/release/too-core.exe`；打包态：
//! `<exeDir>/resources/too-core/too-core.exe`（electron-builder `extraResources` 的布局），
//! 也接受 `<exeDir>/too-core/too-core.exe`。可用 `TOO_CORE_EXE` 显式覆盖（测试/排障）。

use std::ffi::OsStr;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

use super::{current_exe, repo_root};

/// 找不到 too-core.exe（或无法启动）。
pub const CODE_CORE_MISSING: &str = "core_missing";
/// 子进程超过超时时间仍未给出结果行。
pub const CODE_CORE_TIMEOUT: &str = "core_timeout";
/// 子进程退出但没有给出 `{"ok":…}` 结果行。
pub const CODE_CORE_NO_RESULT: &str = "core_no_result";

/// 缺少底层核心组件（与 `core-bridge.ts:49` 同一句用户文案）。
pub const MSG_CORE_MISSING: &str = "缺少底层核心组件，请重新安装应用后再试";
/// 底层核心超时。
pub const MSG_CORE_TIMEOUT: &str = "底层核心处理超时，请重试";
/// 底层核心没有返回结果（与 `core-bridge.ts:54` 同一句用户文案）。
pub const MSG_CORE_NO_RESULT: &str = "底层核心没有返回结果，请重新安装应用后再试";
/// 核心报告了失败但没给文案时的兜底（与 `core-bridge.ts:53` 同一句）。
pub const MSG_OPERATION_FAILED: &str = "操作没有完成，请重试";

/// 默认子进程超时：`hardware` 正常 <100 ms；给慢机器/杀毒扫描留足余量。
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Windows 启动子进程不弹控制台（等价 `windowsHide: true`）。
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// too-core 调用失败：保留契约错误码 + 已本地化的用户文案。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreError {
    /// 机器码（契约错误码，或桥自身的 `core_*`）。
    pub code: String,
    /// 可直接展示给用户的中文文案。
    pub message: String,
}

impl CoreError {
    /// 构造一个错误。
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    fn missing() -> Self {
        Self::new(CODE_CORE_MISSING, MSG_CORE_MISSING)
    }

    fn timeout() -> Self {
        Self::new(CODE_CORE_TIMEOUT, MSG_CORE_TIMEOUT)
    }

    fn no_result() -> Self {
        Self::new(CODE_CORE_NO_RESULT, MSG_CORE_NO_RESULT)
    }
}

impl std::fmt::Display for CoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CoreError {}

/// `hardware` 子命令的结果（`native/too-core/README.md:60-72`）。
///
/// 字段可选，保持与 `packages/ai/hardware.ts` 的宽松类型一致：老版本核心缺字段时不崩。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    /// 显卡名称（DXGI Description）。
    #[serde(default)]
    pub gpu: Option<String>,
    /// 显存 GB（独显按独立显存，核显按共享显存，一位小数）。
    #[serde(default)]
    pub vram_gb: Option<f64>,
    /// 物理内存 GB（一位小数）。
    #[serde(default)]
    pub ram_gb: f64,
    /// 选中的是不是独显；全核显时 `false`。
    #[serde(default)]
    pub dedicated: Option<bool>,
    /// 数据来源（当前为 `dxgi`）。
    #[serde(default)]
    pub source: Option<String>,
    /// `--llama-server` 存在时的交叉参考；本屏不传。
    #[serde(default)]
    pub llama_devices: Vec<Value>,
}

#[derive(Debug, Deserialize)]
struct WireError {
    code: String,
    message: String,
}

#[derive(Debug, Deserialize)]
struct WireMessage {
    #[serde(default)]
    progress: Option<Value>,
    #[serde(default)]
    ok: Option<bool>,
    #[serde(default)]
    op: Option<String>,
    #[serde(default)]
    data: Option<Value>,
    #[serde(default)]
    error: Option<WireError>,
}

/// 一行 NDJSON 的解析结果（只在桥内部/测试使用）。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ParsedLine {
    /// 下载/解压/校验进度（`progress` 对象）。
    Progress(Value),
    /// 最终成功行。
    Success {
        /// 结果行自带的子命令名（应与请求一致）。
        op: Option<String>,
        /// `data` 字段（缺失时 `null`）。
        data: Value,
    },
    /// 最终失败行。
    Failure {
        /// 结果行自带的子命令名。
        op: Option<String>,
        /// 契约错误码 + 用户文案。
        error: CoreError,
    },
}

/// 解析一行 NDJSON；空行/非 JSON/没有 `progress`/`ok` 的行按噪声忽略（与 TS 桥一致）。
pub(crate) fn parse_line(line: &str) -> Option<ParsedLine> {
    let text = line.trim();
    if text.is_empty() {
        return None;
    }
    let message: WireMessage = serde_json::from_str(text).ok()?;
    if let Some(progress) = message.progress {
        return Some(ParsedLine::Progress(progress));
    }
    match message.ok? {
        true => Some(ParsedLine::Success {
            op: message.op,
            data: message.data.unwrap_or(Value::Null),
        }),
        false => {
            let op = message.op;
            let (code, message) = match message.error {
                Some(error) => (
                    error.code,
                    if error.message.is_empty() {
                        MSG_OPERATION_FAILED.to_string()
                    } else {
                        error.message
                    },
                ),
                None => (
                    CODE_CORE_NO_RESULT.to_string(),
                    MSG_CORE_NO_RESULT.to_string(),
                ),
            };
            Some(ParsedLine::Failure {
                op,
                error: CoreError::new(code, message),
            })
        }
    }
}

/// 定位 too-core.exe（`TOO_CORE_EXE` → 打包态 exe 同级 → 开发态仓库 → exe 祖先目录）。
pub fn core_path() -> Option<PathBuf> {
    core_path_for(
        &current_exe(),
        std::env::var_os("TOO_CORE_EXE").as_deref(),
        repo_root().as_deref(),
    )
}

/// [`core_path`] 的可注入版本（路径解析单测用）。
///
/// `TOO_CORE_EXE` 覆盖按原语义**直接生效**（不校验文件存在性，便于用户在排障时
/// 指向任意路径并看到真实错误）；其余候选按优先级取第一个存在的文件。
pub(crate) fn core_path_for(
    exe: &Path,
    env_override: Option<&OsStr>,
    repo: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(raw) = env_override.filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(raw));
    }
    core_candidates(exe, None, repo)
        .into_iter()
        .find(|path| path.is_file())
}

/// 候选 too-core 路径（按优先级）；纯路径计算，不碰文件系统。
///
/// 拆成纯函数是为了让路径优先级可以被单测覆盖：真实定位测试若为了造「文件存在」
/// 而写出 `.exe` 文件，会被安全软件的行为引擎当成投放器特征（实测火绒因此隔离
/// 测试二进制），所以文件存在性只做「不存在即 None」的负向验证。
pub(crate) fn core_candidates(
    exe: &Path,
    env_override: Option<&OsStr>,
    repo: Option<&Path>,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(raw) = env_override.filter(|value| !value.is_empty()) {
        candidates.push(PathBuf::from(raw));
        return candidates;
    }
    let core_name = "too-core.exe";
    if let Some(dir) = exe.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        // electron-builder extraResources → <exeDir>/resources/too-core/too-core.exe。
        candidates.push(dir.join("resources").join("too-core").join(core_name));
        candidates.push(dir.join("too-core").join(core_name));
        // 兜底：有些部署把 exe 放进仓库子目录里直接运行。
        for ancestor in dir.ancestors().skip(1).take(8) {
            candidates.push(
                ancestor
                    .join("native")
                    .join("too-core")
                    .join("target")
                    .join("release")
                    .join(core_name),
            );
        }
    }
    if let Some(root) = repo {
        candidates.push(
            root.join("native")
                .join("too-core")
                .join("target")
                .join("release")
                .join(core_name),
        );
    }
    candidates
}

/// 检测本机显卡与内存（too-core `hardware`）。
///
/// 没有可用显卡时返回 `hardware_failed`（文案「没有检测到可用的显卡信息」）；
/// 调用方应展示降级态而不是把整屏判为失败。
pub fn hardware() -> Result<Hardware, CoreError> {
    let data = run("hardware", &[], &mut |_| {}, DEFAULT_TIMEOUT)?;
    let mut hardware: Hardware =
        serde_json::from_value(data).map_err(|_| CoreError::no_result())?;
    if hardware.ram_gb <= 0.0 {
        if let Some(ram) = total_ram_gb() {
            hardware.ram_gb = ram;
        }
    }
    Ok(hardware)
}

/// 跑一次 too-core 子命令并返回最终 `data`。
///
/// `progress` 会按到达顺序收到每个 `progress` 对象；只保留第一个最终结果行。
pub(crate) fn run(
    op: &str,
    args: &[String],
    progress: &mut dyn FnMut(&Value),
    timeout: Duration,
) -> Result<Value, CoreError> {
    let exe = core_path().ok_or_else(CoreError::missing)?;
    run_exe(&exe, op, args, progress, timeout)
}

fn run_exe(
    exe: &Path,
    op: &str,
    args: &[String],
    progress: &mut dyn FnMut(&Value),
    timeout: Duration,
) -> Result<Value, CoreError> {
    // 测试默认不启动真实子进程：安全软件的行为引擎会把「测试二进制写 .exe 并拉起
    // 子进程」当成投放器特征（实测火绒隔离了 5 个测试二进制）。需要跑真实链路时设
    // TOO_TEST_SPAWN_CORE=1，并把 #[ignore] 的集成用例带 --include-ignored 运行。
    #[cfg(test)]
    if std::env::var_os("TOO_TEST_SPAWN_CORE").is_none() {
        return Err(CoreError::missing());
    }
    let mut command = Command::new(exe);
    command
        .arg(op)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(|_| CoreError::missing())?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(CoreError::no_result());
    };

    // 读 stdout 必须与等待结果并行：管道写满时子进程会阻塞，不能在主线程里同步读。
    let (lines_tx, lines_rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            let Ok(line) = line else { break };
            if lines_tx.send(line).is_err() {
                break;
            }
        }
    });

    let deadline = Instant::now() + timeout;
    let mut outcome: Option<Result<Value, CoreError>> = None;
    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        match lines_rx.recv_timeout(deadline - now) {
            Ok(line) => {
                let Some(parsed) = parse_line(&line) else {
                    continue;
                };
                match parsed {
                    ParsedLine::Progress(value) => progress(&value),
                    ParsedLine::Success {
                        op: result_op,
                        data,
                    } => {
                        outcome = Some(match result_op {
                            Some(result_op) if result_op != op => Err(CoreError::no_result()),
                            _ => Ok(data),
                        });
                        break;
                    }
                    ParsedLine::Failure { error, .. } => {
                        outcome = Some(Err(error));
                        break;
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    let timed_out = Instant::now() >= deadline && outcome.is_none();
    if timed_out {
        let _ = child.kill();
    }
    reap(&mut child);

    match outcome {
        Some(result) => result,
        None if timed_out => Err(CoreError::timeout()),
        None => Err(CoreError::no_result()),
    }
}

/// 等待子进程退出；结果行已到但进程卡住时最多再等 3 秒，然后强杀。
fn reap(child: &mut Child) {
    let grace = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) if Instant::now() < grace => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        }
    }
}

/// 物理内存总量（GB，一位小数）。too-core 的 `ramGb` 缺失时兜底。
pub fn total_ram_gb() -> Option<f64> {
    total_ram_bytes().map(|bytes| round1(bytes as f64 / 1024_f64.powi(3)))
}

#[cfg(windows)]
fn total_ram_bytes() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    (ok != 0).then_some(status.ullTotalPhys)
}

#[cfg(not(windows))]
fn total_ram_bytes() -> Option<u64> {
    None
}

/// 磁盘可用字节（模型所在卷）；拿不到时返回 `None`。
#[cfg(windows)]
pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let dir = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()?.to_path_buf()
    };
    let wide: Vec<u16> = dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut available = 0u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(available)
}

/// 磁盘可用字节；非 Windows 不提供。
#[cfg(not(windows))]
pub fn free_bytes(_path: &Path) -> Option<u64> {
    None
}

/// 保留一位小数（与 too-core 的 `vramGb`/`ramGb` 序列化口径一致）。
pub fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ndjson_progress_then_success() {
        assert_eq!(
            parse_line(r#"{"progress":{"phase":"downloading","completedBytes":42}}"#),
            Some(ParsedLine::Progress(serde_json::json!({
                "phase": "downloading",
                "completedBytes": 42
            })))
        );
        assert_eq!(
            parse_line(r#"{"ok":true,"op":"hardware","data":{"gpu":"X","ramGb":8}}"#),
            Some(ParsedLine::Success {
                op: Some("hardware".into()),
                data: serde_json::json!({"gpu": "X", "ramGb": 8}),
            })
        );
    }

    #[test]
    fn ndjson_failure_keeps_contract_code_and_message() {
        assert_eq!(
            parse_line(
                r#"{"ok":false,"op":"verify","error":{"code":"checksum_mismatch","message":"文件校验不一致"}}"#
            ),
            Some(ParsedLine::Failure {
                op: Some("verify".into()),
                error: CoreError::new("checksum_mismatch", "文件校验不一致"),
            })
        );
    }

    #[test]
    fn ndjson_noise_and_malformed_lines_are_ignored() {
        for line in [
            "",
            "   ",
            "not json",
            "[]",
            r#"{"op":"hardware"}"#,
            r#"{"data":{}}"#,
        ] {
            assert!(parse_line(line).is_none(), "应忽略: {line:?}");
        }
    }

    #[test]
    fn ndjson_failure_without_error_object_still_reports() {
        let parsed = parse_line(r#"{"ok":false,"op":"hardware"}"#).expect("仍是最终行");
        match parsed {
            ParsedLine::Failure { error, .. } => {
                assert_eq!(error.code, CODE_CORE_NO_RESULT);
                assert_eq!(error.message, MSG_CORE_NO_RESULT);
            }
            other => panic!("应为 Failure: {other:?}"),
        }
    }

    #[test]
    fn ndjson_failure_with_empty_message_uses_plain_fallback() {
        let parsed =
            parse_line(r#"{"ok":false,"op":"verify","error":{"code":"io_error","message":""}}"#)
                .expect("仍是最终行");
        match parsed {
            ParsedLine::Failure { error, .. } => {
                assert_eq!(error.code, "io_error");
                assert_eq!(error.message, MSG_OPERATION_FAILED);
            }
            other => panic!("应为 Failure: {other:?}"),
        }
    }

    #[test]
    fn core_path_env_override_wins() {
        let got = core_path_for(
            Path::new("C:/app/too-desktop-egui.exe"),
            Some(OsStr::new("D:/custom/too-core.exe")),
            None,
        );
        assert_eq!(got, Some(PathBuf::from("D:/custom/too-core.exe")));
    }

    #[test]
    fn core_path_candidates_follow_priority_order() {
        let exe = Path::new("C:/app/TooDesktop.exe");
        let repo = Path::new("C:/repo");
        let got = core_candidates(exe, None, Some(repo));
        assert_eq!(
            got[0],
            PathBuf::from("C:/app/resources/too-core/too-core.exe"),
            "打包态优先"
        );
        assert_eq!(
            got[1],
            PathBuf::from("C:/app/too-core/too-core.exe"),
            "exe 同目录次之"
        );
        assert!(
            got.contains(&PathBuf::from(
                "C:/repo/native/too-core/target/release/too-core.exe"
            )),
            "开发态仓库路径在候选里"
        );
        // 祖先兜底也要覆盖（exe 位于仓库子目录时）。
        assert!(
            got.contains(&PathBuf::from(
                "C:/native/too-core/target/release/too-core.exe"
            )),
            "祖先目录兜底"
        );
    }

    #[test]
    fn core_path_env_override_is_the_only_candidate() {
        let got = core_candidates(
            Path::new("C:/app/TooDesktop.exe"),
            Some(OsStr::new("D:/custom/too-core.exe")),
            Some(Path::new("C:/repo")),
        );
        assert_eq!(got, vec![PathBuf::from("D:/custom/too-core.exe")]);
    }

    #[test]
    fn core_path_returns_none_when_nothing_exists() {
        // 不创建任何文件、也不写临时目录：本机 DSH 沙箱只允许测试进程写工作区，
        // `%TEMP%` 的 create_dir_all 会返回 PermissionDenied（安全软件/沙箱环境）。
        // 用不存在的卷/目录做纯路径检查，语义不变：没有可执行文件 → None。
        let missing = Path::new("Z:/too-core-missing/TooDesktop.exe");
        for candidate in core_candidates(missing, None, None) {
            assert!(!candidate.is_file(), "不存在的路径不应命中外层候选");
        }
        assert_eq!(core_path_for(missing, None, None), None);
        // 空路径没有父目录/祖先候选 → 恒为 None（不触碰文件系统）。
        assert_eq!(core_path_for(Path::new(""), None, None), None);
    }

    #[test]
    #[ignore = "会启动真实 too-core 子进程；CI 用 --include-ignored 运行"]
    fn hardware_bridge_is_tolerant_without_core_or_gpu() {
        // 有 exe 就真正调一次（本机 GPU 会拿到结果）；没有 exe / 没有显卡时只要求
        // 返回契约错误而不是 panic/挂死。
        let result = hardware();
        match result {
            Ok(hw) => {
                assert!(hw.gpu.as_deref().is_some_and(|gpu| !gpu.is_empty()));
                assert!(hw.vram_gb.unwrap_or(0.0) > 0.0);
            }
            Err(error) => {
                assert!(
                    !error.code.is_empty() && !error.message.is_empty(),
                    "错误应带 code/message"
                );
            }
        }
    }

    #[test]
    fn memory_and_disk_probes_return_sane_values() {
        if let Some(ram) = total_ram_gb() {
            assert!(ram > 0.0, "物理内存应为正数");
        }
        if cfg!(windows) {
            let free =
                free_bytes(Path::new(env!("CARGO_MANIFEST_DIR"))).expect("Windows 能读磁盘余量");
            assert!(free > 0, "磁盘余量应为正数");
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "core-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
