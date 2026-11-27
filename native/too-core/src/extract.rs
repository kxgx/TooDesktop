//! `extract`：安全解压 .tar.bz2 / .tar.gz / .tgz / .zip。
//!
//! 安全策略：
//! - 拒绝路径穿越（`..`、绝对路径、盘符前缀、UNC 前缀、反斜杠技巧）；
//! - 拒绝符号链接 / 硬链接等特殊条目；
//! - 防压缩炸弹：单文件、总大小、条目数都有上限（总展开默认 ≤ 64 GiB）；
//! - 解压到本地 staging 目录，完整后再流式移动到目标目录。

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{json, Value};

use crate::error::*;
use crate::fsutil::{self, StagingGuard};
use crate::output::{Meter, Sink};

/// 解压上限（防压缩炸弹）。
#[derive(Debug, Clone, Copy)]
pub struct ExtractLimits {
    pub max_total_bytes: u64,
    pub max_file_bytes: u64,
    pub max_entries: u64,
}

impl Default for ExtractLimits {
    fn default() -> Self {
        ExtractLimits {
            max_total_bytes: 64 * 1024 * 1024 * 1024,
            max_file_bytes: 64 * 1024 * 1024 * 1024,
            max_entries: 200_000,
        }
    }
}

pub struct ExtractArgs<'a> {
    pub archive: &'a str,
    pub into: &'a str,
    pub temp: Option<&'a str>,
}

/// 归档格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    TarBz2,
    TarGz,
    Zip,
}

/// 执行解压命令：解压到本地 staging，再流式移动到目标目录。
pub fn run(a: &ExtractArgs, sink: &Sink) -> Result<Value, CoreError> {
    let archive = Path::new(a.archive);
    if !archive.is_file() {
        return Err(CoreError::new(CODE_FILE_NOT_FOUND, MSG_FILE_NOT_FOUND));
    }
    let format = detect_format(archive).ok_or(CoreError::new(CODE_BAD_ARCHIVE, MSG_BAD_ARCHIVE))?;
    let limits = ExtractLimits::default();
    let root = fsutil::temp_root(a.temp);
    let guard = StagingGuard::new(&root, "too-extract").map_err(|e| CoreError::from_io(&e))?;
    let staging = guard.0.clone();

    let mut meter = Meter::new(sink);
    let extracted = {
        let mut cb = |done: u64, total: u64| {
            meter.report("extracting", done, total, done == 0);
        };
        extract_format(format, archive, &staging, &limits, &mut cb)
    };
    let (files, total_bytes) = extracted?;

    // 完整解压后，流式移动到目标目录。
    let into = Path::new(a.into);
    fs::create_dir_all(into).map_err(|e| CoreError::from_io(&e))?;
    {
        let mut cb = |done: u64| meter.report("moving", done, total_bytes, done == 0);
        cb(0);
        for entry in fs::read_dir(&staging).map_err(|e| CoreError::from_io(&e))? {
            let entry = entry.map_err(|e| CoreError::from_io(&e))?;
            let src = entry.path();
            let dst = into.join(entry.file_name());
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                fsutil::move_tree(&src, &dst).map_err(|e| CoreError::from_io(&e))?;
            } else {
                fsutil::stream_move(&src, &dst, &mut |d| cb(d))
                    .map_err(|e| CoreError::from_io(&e))?;
            }
        }
        cb(total_bytes);
    }
    meter.report("moving", total_bytes, total_bytes, true);
    guard.finish();
    Ok(json!({ "files": files, "count": files.len() }))
}

/// 解压一个归档到 `staging`（供 import 复用），返回相对路径列表（`/` 分隔）。
pub fn extract_archive_into(
    archive: &Path,
    staging: &Path,
    limits: &ExtractLimits,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<Vec<String>, CoreError> {
    let format = detect_format(archive).ok_or(CoreError::new(CODE_BAD_ARCHIVE, MSG_BAD_ARCHIVE))?;
    fs::create_dir_all(staging).map_err(|e| CoreError::from_io(&e))?;
    let (files, _) = extract_format(format, archive, staging, limits, on_progress)?;
    Ok(files)
}

/// 按扩展名识别格式，未知时用魔数兜底。
pub fn detect_format(archive: &Path) -> Option<Format> {
    let name = archive
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.ends_with(".tar.bz2") || name.ends_with(".tbz2") {
        return Some(Format::TarBz2);
    }
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        return Some(Format::TarGz);
    }
    if name.ends_with(".zip") {
        return Some(Format::Zip);
    }
    let mut head = [0u8; 4];
    let n = File::open(archive).ok()?.read(&mut head).ok()?;
    if n >= 3 && &head[..3] == b"BZh" {
        return Some(Format::TarBz2);
    }
    if n >= 2 && head[0] == 0x1f && head[1] == 0x8b {
        return Some(Format::TarGz);
    }
    if n >= 4 && &head[..2] == b"PK" {
        return Some(Format::Zip);
    }
    None
}

/// 校验归档内的条目名：只允许安全的相对路径，否则拒绝。
pub fn safe_relative_path(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains('\0') || name.contains(':') {
        return None;
    }
    if name.starts_with('/') || name.starts_with('\\') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return None,
            p => parts.push(p),
        }
    }
    if parts.is_empty() {
        return None;
    }
    let mut path = PathBuf::new();
    for p in &parts {
        path.push(p);
    }
    Some(path)
}

/// 相对路径的统一显示形式（`/` 分隔）。
fn display_path(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn extract_format(
    format: Format,
    archive: &Path,
    staging: &Path,
    limits: &ExtractLimits,
    cb: &mut dyn FnMut(u64, u64),
) -> Result<(Vec<String>, u64), CoreError> {
    let mut files = Vec::new();
    let mut total: u64 = 0;
    match format {
        Format::TarBz2 => {
            let file = File::open(archive).map_err(|e| CoreError::from_io(&e))?;
            extract_tar(
                bzip2::read::BzDecoder::new(file),
                staging,
                limits,
                0,
                &mut files,
                &mut total,
                cb,
            )?;
        }
        Format::TarGz => {
            let file = File::open(archive).map_err(|e| CoreError::from_io(&e))?;
            extract_tar(
                flate2::read::GzDecoder::new(file),
                staging,
                limits,
                0,
                &mut files,
                &mut total,
                cb,
            )?;
        }
        Format::Zip => {
            let file = File::open(archive).map_err(|e| CoreError::from_io(&e))?;
            extract_zip(file, staging, limits, &mut files, &mut total, cb)?;
        }
    }
    Ok((files, total))
}

fn write_limited(
    reader: &mut dyn Read,
    dst: &Path,
    declared: u64,
    limits: &ExtractLimits,
    total: &mut u64,
) -> Result<u64, CoreError> {
    if declared > limits.max_file_bytes {
        return Err(CoreError::new(CODE_TOO_LARGE, MSG_TOO_LARGE));
    }
    let mut out = File::create(dst).map_err(|e| CoreError::from_io(&e))?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut written: u64 = 0;
    loop {
        let n = reader.read(&mut buf).map_err(|e| CoreError::from_io(&e))?;
        if n == 0 {
            break;
        }
        written += n as u64;
        if written > limits.max_file_bytes || total.saturating_add(written) > limits.max_total_bytes
        {
            drop(out);
            let _ = fs::remove_file(dst);
            return Err(CoreError::new(CODE_TOO_LARGE, MSG_TOO_LARGE));
        }
        use std::io::Write;
        out.write_all(&buf[..n])
            .map_err(|e| CoreError::from_io(&e))?;
    }
    *total += written;
    Ok(written)
}

fn extract_tar<R: Read>(
    reader: R,
    staging: &Path,
    limits: &ExtractLimits,
    known_total: u64,
    files: &mut Vec<String>,
    total: &mut u64,
    cb: &mut dyn FnMut(u64, u64),
) -> Result<(), CoreError> {
    let mut archive = tar::Archive::new(reader);
    let entries = archive
        .entries()
        .map_err(|_| CoreError::new(CODE_BAD_ARCHIVE, MSG_BAD_ARCHIVE))?;
    let mut count: u64 = 0;
    for entry in entries {
        let mut entry = entry.map_err(|_| CoreError::new(CODE_BAD_ARCHIVE, MSG_BAD_ARCHIVE))?;
        count += 1;
        if count > limits.max_entries {
            return Err(CoreError::new(CODE_TOO_MANY_FILES, MSG_TOO_MANY_FILES));
        }
        let raw = entry
            .path()
            .map_err(|_| CoreError::new(CODE_BAD_ARCHIVE, MSG_BAD_ARCHIVE))?
            .to_string_lossy()
            .into_owned();
        let etype = entry.header().entry_type();
        let rel = match safe_relative_path(&raw) {
            Some(rel) => rel,
            None => return Err(CoreError::new(CODE_UNSAFE_PATH, MSG_UNSAFE_PATH)),
        };
        let dst = staging.join(&rel);
        match etype {
            tar::EntryType::Directory => {
                fs::create_dir_all(&dst).map_err(|e| CoreError::from_io(&e))?;
            }
            tar::EntryType::Regular | tar::EntryType::Continuous => {
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent).map_err(|e| CoreError::from_io(&e))?;
                }
                let declared = entry.header().size().unwrap_or(0);
                write_limited(&mut entry, &dst, declared, limits, total)?;
                files.push(display_path(&rel));
                cb(*total, known_total);
            }
            tar::EntryType::XGlobalHeader | tar::EntryType::XHeader => {}
            _ => return Err(CoreError::new(CODE_UNSAFE_LINK, MSG_UNSAFE_LINK)),
        }
    }
    Ok(())
}

fn extract_zip(
    file: File,
    staging: &Path,
    limits: &ExtractLimits,
    files: &mut Vec<String>,
    total: &mut u64,
    cb: &mut dyn FnMut(u64, u64),
) -> Result<(), CoreError> {
    let bad = CoreError::new(CODE_BAD_ARCHIVE, MSG_BAD_ARCHIVE);
    let mut archive = zip::ZipArchive::new(file).map_err(|_| bad)?;
    let mut count: u64 = 0;
    let mut known_total: u64 = 0;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|_| bad)?;
        known_total = known_total.saturating_add(entry.size());
    }
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|_| bad)?;
        count += 1;
        if count > limits.max_entries {
            return Err(CoreError::new(CODE_TOO_MANY_FILES, MSG_TOO_MANY_FILES));
        }
        if entry.enclosed_name().is_none() {
            return Err(CoreError::new(CODE_UNSAFE_PATH, MSG_UNSAFE_PATH));
        }
        let name = entry.name().to_string();
        if let Some(mode) = entry.unix_mode() {
            if mode & 0o170000 == 0o120000 {
                return Err(CoreError::new(CODE_UNSAFE_LINK, MSG_UNSAFE_LINK));
            }
        }
        let rel = match safe_relative_path(&name) {
            Some(rel) => rel,
            None => return Err(CoreError::new(CODE_UNSAFE_PATH, MSG_UNSAFE_PATH)),
        };
        let dst = staging.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&dst).map_err(|e| CoreError::from_io(&e))?;
            continue;
        }
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(|e| CoreError::from_io(&e))?;
        }
        let declared = entry.size();
        write_limited(&mut entry, &dst, declared, limits, total)?;
        files.push(display_path(&rel));
        cb(*total, known_total);
    }
    Ok(())
}

/// 供 import 使用的节流进度助手（约 300ms 一次）。
pub struct Throttle {
    last: Instant,
}

impl Throttle {
    pub fn new() -> Self {
        Throttle {
            last: Instant::now(),
        }
    }

    pub fn should_emit(&mut self) -> bool {
        if self.last.elapsed().as_millis() >= 300 {
            self.last = Instant::now();
            true
        } else {
            false
        }
    }
}

impl Default for Throttle {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_paths_are_accepted() {
        for name in ["a.txt", "dir/sub/file.bin", "./x", "a//b", "dir\\win\\file"] {
            assert!(safe_relative_path(name).is_some(), "{name} 应被接受");
        }
    }

    #[test]
    fn traversal_and_absolute_paths_are_rejected() {
        for name in [
            "../x",
            "a/../../x",
            "..\\x",
            "/abs",
            "\\abs",
            "C:\\x",
            "c:x",
            "\\\\server\\share",
            "a/b/../../../x",
            "",
            ".",
            "nul\0.txt",
        ] {
            assert!(safe_relative_path(name).is_none(), "{name:?} 应被拒绝");
        }
    }

    #[test]
    fn default_limits_cover_64gib() {
        assert_eq!(ExtractLimits::default().max_total_bytes, 64 << 30);
    }

    #[test]
    fn detects_formats_by_extension_and_magic() {
        assert_eq!(detect_format(Path::new("a.tar.bz2")), Some(Format::TarBz2));
        assert_eq!(detect_format(Path::new("A.TAR.GZ")), Some(Format::TarGz));
        assert_eq!(detect_format(Path::new("a.tgz")), Some(Format::TarGz));
        assert_eq!(detect_format(Path::new("a.zip")), Some(Format::Zip));
        assert_eq!(detect_format(Path::new("a.rar")), None);
    }
}
