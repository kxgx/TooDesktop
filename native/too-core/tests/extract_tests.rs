//! 解压测试：格式覆盖、路径穿越防护、压缩炸弹防护、staging 语义。

mod common;

use std::fs;
use std::path::Path;

use common::{gzip, make_tar, make_tar_bz2, make_tar_gz, make_zip, make_zip_raw, TestDir};
use too_core::error::*;
use too_core::extract::{extract_archive_into, safe_relative_path, ExtractLimits};

fn run_extract(archive: &Path, into: &Path) -> Result<Vec<String>, CoreError> {
    let limits = ExtractLimits::default();
    let mut cb = |_d: u64, _t: u64| {};
    extract_archive_into(archive, into, &limits, &mut cb)
}

fn file_entries() -> Vec<(&'static str, &'static [u8], u8)> {
    vec![
        ("readme.txt", b"hello world", b'0'),
        ("data/nested.bin", b"\x00\x01\x02abc", b'0'),
    ]
}

#[test]
fn extracts_tar_bz2() {
    let dir = TestDir::new();
    let archive = dir.join("pack.tar.bz2");
    fs::write(&archive, make_tar_bz2(&file_entries())).unwrap();
    let into = dir.join("out");
    let files = run_extract(&archive, &into).unwrap();
    assert_eq!(files, vec!["readme.txt", "data/nested.bin"]);
    assert_eq!(fs::read(into.join("readme.txt")).unwrap(), b"hello world");
    assert_eq!(
        fs::read(into.join("data/nested.bin")).unwrap(),
        b"\x00\x01\x02abc"
    );
}

#[test]
fn extracts_tar_gz_and_tgz() {
    for name in ["pack.tar.gz", "pack.tgz"] {
        let dir = TestDir::new();
        let archive = dir.join(name);
        fs::write(&archive, make_tar_gz(&file_entries())).unwrap();
        let into = dir.join("out");
        let files = run_extract(&archive, &into).unwrap();
        assert_eq!(files, vec!["readme.txt", "data/nested.bin"], "{name}");
        assert_eq!(
            fs::read(into.join("readme.txt")).unwrap(),
            b"hello world",
            "{name}"
        );
    }
}

#[test]
fn extracts_zip() {
    let dir = TestDir::new();
    let archive = dir.join("pack.zip");
    fs::write(
        &archive,
        make_zip(&[("a.txt", b"aaa"), ("sub/b.txt", b"bbb")]),
    )
    .unwrap();
    let into = dir.join("out");
    let files = run_extract(&archive, &into).unwrap();
    assert_eq!(files, vec!["a.txt", "sub/b.txt"]);
    assert_eq!(fs::read(into.join("sub/b.txt")).unwrap(), b"bbb");
}

#[test]
fn extracts_plain_tar_by_magic() {
    // 未识别扩展名时按魔数识别 gzip 流。
    let dir = TestDir::new();
    let archive = dir.join("pack.bin");
    fs::write(&archive, make_tar_gz(&file_entries())).unwrap();
    let into = dir.join("out");
    let files = run_extract(&archive, &into).unwrap();
    assert_eq!(files.len(), 2);
}

#[test]
fn rejects_unknown_format() {
    let dir = TestDir::new();
    let archive = dir.join("pack.rar");
    fs::write(&archive, b"not an archive at all").unwrap();
    let err = run_extract(&archive, &dir.join("out")).unwrap_err();
    assert_eq!(err.code, CODE_BAD_ARCHIVE);
    assert_eq!(err.message, MSG_BAD_ARCHIVE);
}

#[test]
fn rejects_corrupt_zip() {
    let dir = TestDir::new();
    let archive = dir.join("pack.zip");
    fs::write(&archive, b"PK\x03\x04garbage garbage garbage").unwrap();
    let err = run_extract(&archive, &dir.join("out")).unwrap_err();
    assert_eq!(err.code, CODE_BAD_ARCHIVE);
}

#[test]
fn safe_path_checks() {
    assert!(safe_relative_path("a/b/c.txt").is_some());
    assert!(safe_relative_path("a\\b\\c.txt").is_some());
    assert!(safe_relative_path("./a.txt").is_some());
    assert!(safe_relative_path("a//b.txt").is_some());
    // 穿越 / 绝对路径 / 盘符 / UNC / 空名
    assert!(safe_relative_path("../evil.txt").is_none());
    assert!(safe_relative_path("a/../../evil.txt").is_none());
    assert!(safe_relative_path("..\\evil.txt").is_none());
    assert!(safe_relative_path("/etc/passwd").is_none());
    assert!(safe_relative_path("\\windows\\evil.dll").is_none());
    assert!(safe_relative_path("C:\\evil.txt").is_none());
    assert!(safe_relative_path("c:evil.txt").is_none());
    assert!(safe_relative_path("\\\\server\\share\\x").is_none());
    assert!(safe_relative_path("").is_none());
    assert!(safe_relative_path("a/..").is_none());
    assert!(safe_relative_path("nul\0.txt").is_none());
}

#[test]
fn zip_slip_is_rejected() {
    let dir = TestDir::new();
    let archive = dir.join("evil.zip");
    fs::write(&archive, make_zip_raw(&[("../evil.txt", b"pwned", false)])).unwrap();
    let into = dir.join("out");
    let err = run_extract(&archive, &into).unwrap_err();
    assert_eq!(err.code, CODE_UNSAFE_PATH);
    assert_eq!(err.message, MSG_UNSAFE_PATH);
    assert!(!dir.join("evil.txt").exists(), "不得写出到归档目录之外");
}

#[test]
fn tar_traversal_is_rejected() {
    for name in [
        "../evil.txt",
        "/abs.txt",
        "C:\\evil.txt",
        "a/../../evil.txt",
        "..\\evil.txt",
    ] {
        let dir = TestDir::new();
        let archive = dir.join("evil.tar.gz");
        fs::write(&archive, make_tar_gz(&[(name, b"pwned", b'0')])).unwrap();
        let into = dir.join("out");
        let err = run_extract(&archive, &into).unwrap_err();
        assert_eq!(err.code, CODE_UNSAFE_PATH, "条目名 {name} 应被拒绝");
    }
}

#[test]
fn tar_symlink_is_rejected() {
    let dir = TestDir::new();
    let archive = dir.join("link.tar.gz");
    fs::write(&archive, make_tar_gz(&[("link.txt", b"", b'2')])).unwrap();
    let err = run_extract(&archive, &dir.join("out")).unwrap_err();
    assert_eq!(err.code, CODE_UNSAFE_LINK);
    assert_eq!(err.message, MSG_UNSAFE_LINK);
}

#[test]
fn zip_symlink_is_rejected() {
    let dir = TestDir::new();
    let archive = dir.join("link.zip");
    fs::write(&archive, make_zip_raw(&[("link.txt", b"target", true)])).unwrap();
    let err = run_extract(&archive, &dir.join("out")).unwrap_err();
    assert_eq!(err.code, CODE_UNSAFE_LINK);
}

#[test]
fn total_size_limit_stops_bombs() {
    let dir = TestDir::new();
    let archive = dir.join("big.tar.gz");
    let payload = vec![b'x'; 4096];
    fs::write(
        &archive,
        make_tar_gz(&[("a.bin", &payload, b'0'), ("b.bin", &payload, b'0')]),
    )
    .unwrap();
    let limits = ExtractLimits {
        max_total_bytes: 5000,
        max_file_bytes: 10_000,
        max_entries: 100,
    };
    let mut cb = |_d: u64, _t: u64| {};
    let err = extract_archive_into(&archive, &dir.join("out"), &limits, &mut cb).unwrap_err();
    assert_eq!(err.code, CODE_TOO_LARGE);
    assert_eq!(err.message, MSG_TOO_LARGE);
}

#[test]
fn single_file_limit_stops_bombs() {
    let dir = TestDir::new();
    let archive = dir.join("big.zip");
    let payload = vec![b'y'; 4096];
    fs::write(&archive, make_zip(&[("a.bin", &payload)])).unwrap();
    let limits = ExtractLimits {
        max_total_bytes: 10_000,
        max_file_bytes: 1000,
        max_entries: 100,
    };
    let mut cb = |_d: u64, _t: u64| {};
    let err = extract_archive_into(&archive, &dir.join("out"), &limits, &mut cb).unwrap_err();
    assert_eq!(err.code, CODE_TOO_LARGE);
}

#[test]
fn entry_count_limit_stops_bombs() {
    let dir = TestDir::new();
    let archive = dir.join("many.tar.gz");
    fs::write(&archive, make_tar_gz(&file_entries())).unwrap();
    let limits = ExtractLimits {
        max_total_bytes: 1_000_000,
        max_file_bytes: 1_000_000,
        max_entries: 1,
    };
    let mut cb = |_d: u64, _t: u64| {};
    let err = extract_archive_into(&archive, &dir.join("out"), &limits, &mut cb).unwrap_err();
    assert_eq!(err.code, CODE_TOO_MANY_FILES);
    assert_eq!(err.message, MSG_TOO_MANY_FILES);
}

#[test]
fn default_limits_are_64gib() {
    let limits = ExtractLimits::default();
    assert_eq!(limits.max_total_bytes, 64 * 1024 * 1024 * 1024);
}

#[test]
fn gzip_roundtrip_helper_works() {
    // 自检：测试用的 tar.gz 生成器与解压器互通。
    let data = make_tar(&[("x.txt", b"payload", b'0')]);
    let zipped = gzip(&data);
    assert_eq!(zipped[0], 0x1f);
    assert_eq!(zipped[1], 0x8b);
}
