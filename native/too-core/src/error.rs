//! 错误码与用户可见文案。
//!
//! **文案规范（强制）**：所有用户可见文本必须通用、简洁、易懂；
//! 禁止出现本机绝对路径、盘符、用户名、开发命令。文案集中定义在本文件，
//! 并由测试 `tests/cli_tests.rs` 统一自查。

use std::fmt;

// ---- 机器码 ----
pub const CODE_BAD_ARGS: &str = "bad_args";
pub const CODE_FILE_NOT_FOUND: &str = "file_not_found";
pub const CODE_DOWNLOAD_FAILED: &str = "download_failed";
pub const CODE_INSECURE_URL: &str = "insecure_url";
pub const CODE_CHECKSUM_MISMATCH: &str = "checksum_mismatch";
pub const CODE_SIZE_MISMATCH: &str = "size_mismatch";
pub const CODE_BAD_ARCHIVE: &str = "bad_archive";
pub const CODE_UNSAFE_PATH: &str = "unsafe_path";
pub const CODE_UNSAFE_LINK: &str = "unsafe_link";
pub const CODE_TOO_LARGE: &str = "too_large";
pub const CODE_TOO_MANY_FILES: &str = "too_many_files";
pub const CODE_DISK_FULL: &str = "disk_full";
pub const CODE_IO: &str = "io_error";
pub const CODE_HARDWARE: &str = "hardware_failed";

// ---- 用户文案 ----
pub const MSG_BAD_ARGS: &str = "参数不正确";
pub const MSG_FILE_NOT_FOUND: &str = "找不到要处理的文件";
pub const MSG_DOWNLOAD_FAILED: &str = "下载失败，已保留下载进度，请稍后重试";
pub const MSG_INSECURE_URL: &str = "下载地址不安全";
pub const MSG_CHECKSUM: &str = "文件校验不一致";
pub const MSG_BAD_ARCHIVE: &str = "压缩包已损坏或格式不支持";
pub const MSG_UNSAFE_PATH: &str = "压缩包里包含不安全的文件路径，已停止解压";
pub const MSG_UNSAFE_LINK: &str = "压缩包里包含不安全的链接文件，已停止解压";
pub const MSG_TOO_LARGE: &str = "解压内容太大，已停止解压";
pub const MSG_TOO_MANY_FILES: &str = "压缩包里的文件太多，已停止解压";
pub const MSG_DISK_FULL: &str = "磁盘空间不够";
pub const MSG_IO: &str = "文件读写失败，请稍后重试";
pub const MSG_HARDWARE: &str = "没有检测到可用的显卡信息";

/// 全部用户可见文案（错误文案 + 导入跳过提示 + 进度阶段样例），供文案规范自查用。
pub fn user_texts() -> Vec<String> {
    let mut v: Vec<String> = vec![
        MSG_BAD_ARGS,
        MSG_FILE_NOT_FOUND,
        MSG_DOWNLOAD_FAILED,
        MSG_INSECURE_URL,
        MSG_CHECKSUM,
        MSG_BAD_ARCHIVE,
        MSG_UNSAFE_PATH,
        MSG_UNSAFE_LINK,
        MSG_TOO_LARGE,
        MSG_TOO_MANY_FILES,
        MSG_DISK_FULL,
        MSG_IO,
        MSG_HARDWARE,
    ]
    .into_iter()
    .map(|s| s.to_string())
    .collect();
    for reason in crate::import::REASON_ALL {
        v.push((*reason).to_string());
    }
    v.extend(crate::import::stage_samples());
    v
}

/// 业务错误：机器码 + 用户文案。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreError {
    pub code: &'static str,
    pub message: &'static str,
}

impl CoreError {
    pub const fn new(code: &'static str, message: &'static str) -> Self {
        CoreError { code, message }
    }

    pub const fn bad_args() -> Self {
        Self::new(CODE_BAD_ARGS, MSG_BAD_ARGS)
    }

    /// 把 IO 错误映射为用户文案（磁盘满单独提示，其余统一文案）。
    pub fn from_io(e: &std::io::Error) -> Self {
        if is_disk_full(e) {
            Self::new(CODE_DISK_FULL, MSG_DISK_FULL)
        } else {
            Self::new(CODE_IO, MSG_IO)
        }
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message)
    }
}

/// 识别磁盘满：Windows ERROR_DISK_FULL(112) / ERROR_HANDLE_DISK_FULL(39)，类 Unix ENOSPC(28)。
pub fn is_disk_full(e: &std::io::Error) -> bool {
    if e.kind() == std::io::ErrorKind::StorageFull {
        return true;
    }
    matches!(e.raw_os_error(), Some(28) | Some(39) | Some(112))
}
