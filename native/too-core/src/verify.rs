//! `verify`：大小 + SHA-256 校验。

use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::error::*;

pub struct VerifyArgs<'a> {
    pub file: &'a str,
    pub bytes: u64,
    pub sha256: &'a str,
}

/// 校验一个文件：大小与 SHA-256 都匹配才算通过。
pub fn run(a: &VerifyArgs) -> Result<Value, CoreError> {
    let path = Path::new(a.file);
    let meta = std::fs::metadata(path)
        .map_err(|_| CoreError::new(CODE_FILE_NOT_FOUND, MSG_FILE_NOT_FOUND))?;
    if !meta.is_file() {
        return Err(CoreError::new(CODE_FILE_NOT_FOUND, MSG_FILE_NOT_FOUND));
    }
    if meta.len() != a.bytes {
        return Err(CoreError::new(CODE_SIZE_MISMATCH, MSG_CHECKSUM));
    }
    let digest = hash_file(path).map_err(|e| CoreError::from_io(&e))?;
    if !digest.eq_ignore_ascii_case(a.sha256) {
        return Err(CoreError::new(CODE_CHECKSUM_MISMATCH, MSG_CHECKSUM));
    }
    Ok(json!({ "path": a.file, "bytes": meta.len() }))
}

/// 流式计算文件 SHA-256（十六进制小写）。
pub fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; crate::fsutil::COPY_BUF];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

/// 十六进制小写。
pub fn hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(char::from_digit((b >> 4) as u32, 16).unwrap_or('0'));
        s.push(char::from_digit((b & 15) as u32, 16).unwrap_or('0'));
    }
    s
}

/// 校验十六进制 SHA-256 参数格式。
pub fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
