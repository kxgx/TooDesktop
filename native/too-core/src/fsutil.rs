//! 文件移动与拷贝工具：支持网络盘（UNC / 映射盘）与跨卷流式移动。
//!
//! - `atomic_replace`：同卷原子改名（Windows 用 MoveFileExW，可覆盖已存在目标）。
//! - `stream_copy`：固定缓冲流式复制，绝不整文件驻留内存。
//! - `stream_move`：先尝试同卷改名；失败（跨卷）则流式复制 + 删除源。
//! - `move_tree`：整目录移动（跨卷 = 递归流式复制 + 删除源）。

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// 复制缓冲大小（4 MiB）。
pub const COPY_BUF: usize = 4 * 1024 * 1024;

/// 同卷原子替换：把 `from` 改名为 `to`（覆盖已存在目标）。跨卷会失败，由调用方回退。
pub fn atomic_replace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING};

        let from_w: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
        let to_w: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe {
            MoveFileExW(
                PCWSTR(from_w.as_ptr()),
                PCWSTR(to_w.as_ptr()),
                MOVEFILE_REPLACE_EXISTING,
            )
        }
        .map_err(|e| io::Error::other(e.to_string()))
    }
    #[cfg(not(windows))]
    {
        let _ = fs::remove_file(to);
        fs::rename(from, to)
    }
}

/// 流式复制 `from` → `to`（覆盖写），返回复制字节数。`on_progress` 收到累计字节数。
pub fn stream_copy(from: &Path, to: &Path, on_progress: &mut dyn FnMut(u64)) -> io::Result<u64> {
    if let Some(parent) = to.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut reader = File::open(from)?;
    let mut writer = File::create(to)?;
    let mut buf = vec![0u8; COPY_BUF];
    let mut done: u64 = 0;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        done += n as u64;
        on_progress(done);
    }
    writer.flush()?;
    writer.sync_all()?;
    Ok(done)
}

/// 流式移动单个文件：同卷原子改名；跨卷流式复制后删除源。
pub fn stream_move(from: &Path, to: &Path, on_progress: &mut dyn FnMut(u64)) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    if atomic_replace(from, to).is_ok() {
        let size = fs::metadata(to).map(|m| m.len()).unwrap_or(0);
        on_progress(size);
        return Ok(());
    }
    stream_copy(from, to, on_progress)?;
    let _ = fs::remove_file(from);
    Ok(())
}

/// 整目录移动：同卷直接改名；跨卷递归流式复制后删除源。
pub fn move_tree(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let src = entry.path();
        let dst = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            move_tree(&src, &dst)?;
        } else {
            stream_move(&src, &dst, &mut |_| {})?;
        }
    }
    fs::remove_dir_all(from)
}

/// 递归复制目录（用于目录导入）。
pub fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let src = entry.path();
        let dst = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&src, &dst)?;
        } else {
            let tmp = dst.partial();
            stream_copy(&src, &tmp, &mut |_| {})?;
            atomic_replace(&tmp, &dst)?;
        }
    }
    Ok(())
}

trait PartialPath {
    fn partial(&self) -> PathBuf;
}

impl PartialPath for Path {
    fn partial(&self) -> PathBuf {
        let mut s = self.as_os_str().to_os_string();
        s.push(".partial");
        PathBuf::from(s)
    }
}

/// 删除目录下所有条目（保留目录本身）。
pub fn clear_dir(dir: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// 本地临时目录：显式 `--temp` 优先，否则系统临时目录。
pub fn temp_root(explicit: Option<&str>) -> PathBuf {
    explicit
        .map(|s| PathBuf::from(s))
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(std::env::temp_dir)
}

static STAMP: AtomicU64 = AtomicU64::new(0);

/// 在 `root` 下创建唯一 staging 目录（前缀如 `too-extract`）。
pub fn make_staging_dir(root: &Path, prefix: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(root)?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let seq = STAMP.fetch_add(1, Ordering::Relaxed);
    for i in 0..1000u64 {
        let dir = root.join(format!(
            "{prefix}-{}-{nanos}-{}",
            std::process::id(),
            seq.wrapping_add(i)
        ));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("无法创建临时目录"))
}

/// staging 目录保护：出错时自动清理。
pub struct StagingGuard(pub PathBuf);

impl StagingGuard {
    pub fn new(root: &Path, prefix: &str) -> io::Result<Self> {
        Ok(StagingGuard(make_staging_dir(root, prefix)?))
    }

    /// 成功后手动调用（清空残留并删除）。
    pub fn finish(mut self) {
        let _ = fs::remove_dir_all(&self.0);
        self.0 = PathBuf::new();
    }
}

impl Drop for StagingGuard {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
