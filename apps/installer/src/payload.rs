//! 内嵌 payload（便携包 zip）的清单校验与解压。
//!
//! 构建期由 `build.rs` 把 `TOO_INSTALLER_PAYLOAD` 复制到 `OUT_DIR/payload.zip`，
//! 再 `include_bytes!` 进安装器。未设置环境变量时嵌入 0 字节占位，运行期给出
//! 「安装包不完整」而不是崩溃。
//!
//! 校验遵循 `package-egui.mjs` 的清单格式：
//! - `package-manifest.json` 的 `version` 必须等于安装器版本；
//! - 清单中每个具体文件必须存在且字节数一致（如 `TooDesktop.exe`）；
//! - 目录聚合项（`files` 字段）的文件数必须与 zip 实际一致；
//! - 总文件数 = 清单文件数 + `package-manifest.json` + `使用说明.txt` + `licenses/` 文件数；
//! - 必需组件（主程序 / too-core / 运行器 / ffmpeg / Node / 语音 / 主题 / 许可）齐全。
//!
//! payload 顶层可能带 `TooDesktop-Portable-<ver>-x64/` 目录（Compress-Archive 的产物），
//! 解压时自动剥掉；也兼容无顶层目录的 zip。

use std::collections::{BTreeSet, HashMap};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use zip::ZipArchive;

/// 构建期嵌入的 payload zip 字节（未设置环境变量时为空 slice）。
pub static PAYLOAD_ZIP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.zip"));
/// 构建期嵌入的卸载器 exe 字节（未设置环境变量时为空 slice）。
pub static UNINSTALLER_EXE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/uninstaller.exe"));
/// payload 是否真实嵌入（build.rs 的 `TOO_INSTALLER_PAYLOAD_PRESENT`）。
pub fn payload_embedded() -> bool {
    env!("TOO_INSTALLER_PAYLOAD_PRESENT") == "1"
}

/// 卸载器是否真实嵌入（build.rs 的 `TOO_INSTALLER_UNINSTALLER_PRESENT`）。
pub fn uninstaller_embedded() -> bool {
    env!("TOO_INSTALLER_UNINSTALLER_PRESENT") == "1"
}

/// 必需的主程序/组件（相对 payload 根目录）。
pub const REQUIRED_ENTRIES: &[&str] = &[
    "TooDesktop.exe",
    "resources/too-core/too-core.exe",
    "native/too-desktop-runtime.exe",
    "resources/ffmpeg/ffmpeg.exe",
    "resources/node/node.exe",
    "resources/voice-engine/too-voice.exe",
    "docs/theme.json",
    "LICENSE",
    "THIRD_PARTY.md",
];

#[derive(Debug, Clone, Deserialize)]
pub struct PackageManifest {
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub files: Vec<ManifestFile>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ManifestFile {
    pub path: String,
    pub bytes: u64,
    /// 目录聚合项：该目录下的文件数。具体文件没有此字段。
    #[serde(default)]
    pub files: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayloadFile {
    /// 相对 payload 根目录，统一 `/` 分隔。
    pub path: String,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct PayloadLayout {
    /// 顶层目录前缀（以 `/` 结尾；无顶层目录时为空）。
    pub root: String,
    pub manifest: PackageManifest,
    /// zip 内全部文件（不含目录项，已剥掉 root）。
    pub files: Vec<PayloadFile>,
    pub file_count: usize,
    pub total_bytes: u64,
    pub license_files: usize,
    /// 清单声明的文件数（具体文件 + 目录聚合计数）。
    pub expected_files: u64,
}

impl PayloadLayout {
    pub fn has(&self, path: &str) -> bool {
        self.files.iter().any(|f| f.path == path)
    }

    pub fn size_of(&self, path: &str) -> Option<u64> {
        self.files.iter().find(|f| f.path == path).map(|f| f.size)
    }
}

/// 检查安装包是否可用于安装；用于 GUI 首屏与静默模式。
pub fn embedded_problem() -> Option<String> {
    if !payload_embedded() {
        return Some(
            "安装包不完整：安装器未内嵌 payload（构建时缺少 TOO_INSTALLER_PAYLOAD）".into(),
        );
    }
    if PAYLOAD_ZIP.is_empty() {
        return Some("安装包不完整：内嵌 payload 为空".into());
    }
    if !uninstaller_embedded() || UNINSTALLER_EXE.is_empty() {
        return Some(
            "安装包不完整：安装器未内嵌卸载器（构建时缺少 TOO_INSTALLER_UNINSTALLER_EXE）".into(),
        );
    }
    None
}

/// 校验并索引内嵌 payload（安装器版本 = `VERSION`）。
pub fn inspect_embedded() -> Result<PayloadLayout, String> {
    if let Some(problem) = embedded_problem() {
        return Err(problem);
    }
    inspect(PAYLOAD_ZIP, crate::VERSION)
}

/// 校验并索引任意 payload 字节。
pub fn inspect(zip_bytes: &[u8], expected_version: &str) -> Result<PayloadLayout, String> {
    if zip_bytes.is_empty() {
        return Err("安装包不完整：payload 为空".into());
    }
    let mut archive = ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|e| format!("payload 不是有效 zip：{e}"))?;

    let names: Vec<String> = (0..archive.len())
        .map(|i| archive.by_index(i).map(|f| f.name().to_string()))
        .collect::<Result<_, _>>()
        .map_err(|e| format!("读取 payload 目录失败：{e}"))?;

    let manifest_name = names
        .iter()
        .map(|n| normalize_entry(n))
        .filter(|n| n.ends_with("package-manifest.json"))
        .min_by_key(|n| n.matches('/').count())
        .ok_or_else(|| "安装包不完整：payload 缺少 package-manifest.json".to_string())?;

    let root = manifest_name
        .strip_suffix("package-manifest.json")
        .unwrap_or("")
        .trim_end_matches('/')
        .to_string();
    let root_prefix = if root.is_empty() {
        String::new()
    } else {
        format!("{root}/")
    };

    let manifest_text = {
        let mut entry = archive
            .by_name(&manifest_name)
            .map_err(|e| format!("读取 package-manifest.json 失败：{e}"))?;
        if entry.size() > 4 * 1024 * 1024 {
            return Err("package-manifest.json 异常过大".into());
        }
        let mut text = String::new();
        entry
            .read_to_string(&mut text)
            .map_err(|e| format!("package-manifest.json 不是 UTF-8：{e}"))?;
        text
    };
    let manifest: PackageManifest = serde_json::from_str(&manifest_text)
        .map_err(|e| format!("package-manifest.json 解析失败：{e}"))?;

    if manifest.version != expected_version {
        return Err(format!(
            "payload 版本不一致：安装器 {expected_version} / 安装包 {}",
            manifest.version
        ));
    }
    if !manifest.name.starts_with("TooDesktop-Portable-")
        || !manifest.name.contains(&manifest.version)
    {
        return Err(format!(
            "payload 名称异常：{}（期望 TooDesktop-Portable-<version>-x64）",
            manifest.name
        ));
    }
    if manifest.files.is_empty() {
        return Err("package-manifest.json 的 files 为空".into());
    }

    let mut actual: HashMap<String, u64> = HashMap::new();
    let mut files: Vec<PayloadFile> = Vec::new();
    let mut total_bytes = 0u64;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| format!("读取 payload 第 {i} 项失败：{e}"))?;
        let raw = normalize_entry(entry.name());
        if entry.is_dir() || raw.ends_with('/') {
            continue;
        }
        let Some(relative) = strip_root(&raw, &root_prefix) else {
            return Err(format!(
                "payload 顶层目录不一致：{raw}（清单根目录 {root:?}）"
            ));
        };
        if !safe_relative_path(relative) {
            return Err(format!("payload 包含不安全路径：{raw}"));
        }
        if actual.insert(relative.to_string(), entry.size()).is_some() {
            return Err(format!("payload 包含重复文件：{relative}"));
        }
        total_bytes += entry.size();
        files.push(PayloadFile {
            path: relative.to_string(),
            size: entry.size(),
        });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));

    for required in REQUIRED_ENTRIES {
        if !actual.contains_key(*required) {
            return Err(format!("安装包不完整：payload 缺少 {required}"));
        }
    }
    if !files.iter().any(|f| f.path.starts_with("licenses/")) {
        return Err("安装包不完整：payload 缺少 licenses/ 许可文本".into());
    }

    let mut expected_files = 0u64;
    let mut aggregate_paths: Vec<(&str, u64)> = Vec::new();
    for entry in &manifest.files {
        let path = normalize_entry(&entry.path)
            .trim_end_matches('/')
            .to_string();
        if path.is_empty() || !safe_relative_path(&path) {
            return Err(format!("清单包含不安全路径：{:?}", entry.path));
        }
        match entry.files {
            Some(count) => aggregate_paths.push((&entry.path, count)),
            None => {
                expected_files += 1;
                let Some(actual_size) = actual.get(&path) else {
                    return Err(format!("安装包不完整：清单文件缺失 {path}"));
                };
                if *actual_size != entry.bytes {
                    return Err(format!(
                        "文件大小不一致：{path} 清单 {} / payload {}",
                        entry.bytes, actual_size
                    ));
                }
            }
        }
    }
    for (prefix, declared) in aggregate_paths {
        let normalized = normalize_entry(prefix).trim_end_matches('/').to_string();
        let prefix_with_slash = format!("{normalized}/");
        let count = actual
            .keys()
            .filter(|path| path.starts_with(&prefix_with_slash))
            .count() as u64;
        if count != declared {
            return Err(format!(
                "文件数不一致：{normalized}/ 清单 {declared} / payload {count}"
            ));
        }
        expected_files += declared;
    }

    let license_files = actual.keys().filter(|p| p.starts_with("licenses/")).count();
    let has_readme = actual.contains_key("使用说明.txt");
    let accepted_total = expected_files + 1 + u64::from(has_readme) + license_files as u64;
    let file_count = actual.len() as u64;
    if file_count != accepted_total {
        return Err(format!(
            "payload 文件数校验失败：清单 {expected_files} + 清单文件 1 + 使用说明 {} + 许可 {license_files} = {accepted_total}，实际 {file_count}",
            u64::from(has_readme)
        ));
    }

    Ok(PayloadLayout {
        root: root_prefix,
        manifest,
        file_count: files.len(),
        files,
        total_bytes,
        license_files,
        expected_files,
    })
}

/// 解压进度（文件计数与字节计数）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtractProgress {
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractReport {
    pub files_written: u64,
    pub bytes_written: u64,
    pub skipped_data_entries: u64,
}

/// 把 payload 解压到 `install_dir`，跳过 `data/`（覆盖安装保留用户数据）。
pub fn extract(
    zip_bytes: &[u8],
    layout: &PayloadLayout,
    install_dir: &Path,
    progress: &mut dyn FnMut(ExtractProgress, &str),
) -> Result<ExtractReport, String> {
    extract_with(
        &crate::fs::RealFileOps,
        zip_bytes,
        layout,
        install_dir,
        progress,
    )
}

/// 同 [`extract`]，但文件写入走可注入的 [`crate::fs::FileOps`]（安装事务/测试）。
pub fn extract_with(
    fs: &dyn crate::fs::FileOps,
    zip_bytes: &[u8],
    layout: &PayloadLayout,
    install_dir: &Path,
    progress: &mut dyn FnMut(ExtractProgress, &str),
) -> Result<ExtractReport, String> {
    let mut archive = ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|e| format!("payload 不是有效 zip：{e}"))?;
    fs.create_dir_all(install_dir)
        .map_err(|e| format!("创建安装目录 {} 失败：{e}", install_dir.display()))?;

    let files_total = layout.file_count as u64;
    let bytes_total = layout.total_bytes;
    let mut files_done = 0u64;
    let mut bytes_done = 0u64;
    let mut skipped_data_entries = 0u64;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("读取 payload 第 {i} 项失败：{e}"))?;
        let raw = normalize_entry(entry.name());
        if entry.is_dir() || raw.ends_with('/') {
            continue;
        }
        let Some(relative) = strip_root(&raw, &layout.root) else {
            return Err(format!("payload 顶层目录不一致：{raw}"));
        };
        if !safe_relative_path(relative) {
            return Err(format!("payload 包含不安全路径：{raw}"));
        }
        if relative == "data" || relative.starts_with("data/") {
            skipped_data_entries += 1;
            continue;
        }
        let dest: PathBuf = relative
            .split('/')
            .fold(install_dir.to_path_buf(), |p, part| p.join(part));
        if let Some(parent) = dest.parent() {
            fs.create_dir_all(parent)
                .map_err(|e| format!("创建目录 {} 失败：{e}", parent.display()))?;
        }
        let mut out = fs
            .create_file(&dest)
            .map_err(|e| format!("写入 {} 失败：{e}", dest.display()))?;
        let written = std::io::copy(&mut entry, &mut out)
            .map_err(|e| format!("写入 {} 失败：{e}", dest.display()))?;
        out.flush()
            .map_err(|e| format!("刷新 {} 失败：{e}", dest.display()))?;
        if written != entry.size() {
            return Err(format!(
                "写入 {} 字节数不一致：写入 {written} / 清单 {}",
                dest.display(),
                entry.size()
            ));
        }
        files_done += 1;
        bytes_done += written;
        progress(
            ExtractProgress {
                files_done,
                files_total,
                bytes_done,
                bytes_total,
            },
            relative,
        );
    }

    Ok(ExtractReport {
        files_written: files_done,
        bytes_written: bytes_done,
        skipped_data_entries,
    })
}

/// 相对路径安全校验：拒绝绝对路径、盘符、`..`、空段与 Windows 保留标点。
pub fn safe_relative_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.starts_with('\\') {
        return false;
    }
    if path.contains(':') || path.contains('\0') || path.contains('\\') {
        return false;
    }
    if path
        .chars()
        .any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return false;
    }
    path.split('/').all(|part| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && !part.ends_with(' ')
            && !part.ends_with('.')
    })
}

fn normalize_entry(name: &str) -> String {
    name.replace('\\', "/")
}

fn strip_root<'a>(path: &'a str, root_prefix: &str) -> Option<&'a str> {
    if root_prefix.is_empty() {
        Some(path)
    } else {
        path.strip_prefix(root_prefix)
    }
}

/// 安装器需要写入安装目录的卸载器字节。
pub fn uninstaller_bytes() -> Result<&'static [u8], String> {
    if !uninstaller_embedded() || UNINSTALLER_EXE.is_empty() {
        return Err("安装包不完整：缺少卸载器".into());
    }
    Ok(UNINSTALLER_EXE)
}

/// 供报告/帮助展示的 payload 摘要。
pub fn summary(layout: &PayloadLayout) -> String {
    format!(
        "{} · {} 个文件 · {} · 许可 {} 份",
        layout.manifest.version,
        layout.file_count,
        crate::paths::format_bytes(layout.total_bytes),
        layout.license_files
    )
}

/// 验证所有清单路径集合（供测试/报告引用）。
pub fn manifest_paths(layout: &PayloadLayout) -> BTreeSet<&str> {
    layout.files.iter().map(|f| f.path.as_str()).collect()
}

#[cfg(test)]
pub fn test_payload_zip(version: &str) -> Vec<u8> {
    test_payload_zip_with(version, &[])
}

#[cfg(test)]
pub fn test_payload_zip_with(version: &str, extra: &[(&str, &[u8])]) -> Vec<u8> {
    build_test_payload(version, extra, true)
}

/// 额外文件**不**写入清单（用于文件数校验负例）。
#[cfg(test)]
pub fn test_payload_zip_with_unlisted(version: &str, extra: &[(&str, &[u8])]) -> Vec<u8> {
    build_test_payload(version, extra, false)
}

#[cfg(test)]
fn build_test_payload(version: &str, extra: &[(&str, &[u8])], extra_in_manifest: bool) -> Vec<u8> {
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    let mut files: Vec<(String, Vec<u8>)> = REQUIRED_ENTRIES
        .iter()
        .map(|path| (path.to_string(), format!("test:{path}").into_bytes()))
        .collect();
    files.push(("packages/optional.txt".to_string(), b"optional".to_vec()));
    files.push(("licenses/MIT.txt".to_string(), b"MIT".to_vec()));
    files.push(("使用说明.txt".to_string(), b"readme".to_vec()));
    let extra_paths: std::collections::HashSet<String> =
        extra.iter().map(|(path, _)| path.to_string()).collect();
    for (path, bytes) in extra {
        files.push((path.to_string(), bytes.to_vec()));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let manifest_files: Vec<serde_json::Value> = files
        .iter()
        .filter(|(path, _)| {
            let path = path.as_str();
            path != "licenses/MIT.txt" && path != "使用说明.txt" && !path.starts_with("licenses/")
        })
        .filter(|(path, _)| extra_in_manifest || !extra_paths.contains(path))
        .map(|(path, bytes)| serde_json::json!({ "path": path, "bytes": bytes.len() as u64 }))
        .collect();
    let manifest = serde_json::json!({
        "name": format!("TooDesktop-Portable-{version}-x64"),
        "version": version,
        "files": manifest_files,
    });

    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (path, bytes) in &files {
        writer.start_file(path, options).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.start_file("package-manifest.json", options).unwrap();
    writer
        .write_all(serde_json::to_string_pretty(&manifest).unwrap().as_bytes())
        .unwrap();
    writer.finish().unwrap().into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_payload_passes_validation() {
        let zip = test_payload_zip(crate::VERSION);
        let layout = inspect(&zip, crate::VERSION).unwrap();
        assert_eq!(layout.manifest.version, crate::VERSION);
        assert!(layout.has("TooDesktop.exe"));
        assert!(layout.has("licenses/MIT.txt"));
        assert_eq!(layout.license_files, 1);
        assert_eq!(layout.file_count as u64, layout.expected_files + 3);
        assert!(layout.total_bytes > 0);
    }

    #[test]
    fn root_prefixed_payload_is_stripped() {
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};
        let inner = test_payload_zip(crate::VERSION);
        // 读内层 zip 再写到带顶层目录的外层 zip。
        let mut inner = ZipArchive::new(Cursor::new(inner)).unwrap();
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let root = format!("TooDesktop-Portable-{}-x64/", crate::VERSION);
        for i in 0..inner.len() {
            let mut file = inner.by_index(i).unwrap();
            writer
                .start_file(format!("{root}{}", file.name()), options)
                .unwrap();
            std::io::copy(&mut file, &mut writer).unwrap();
        }
        let outer = writer.finish().unwrap().into_inner();
        let layout = inspect(&outer, crate::VERSION).unwrap();
        assert_eq!(layout.root, root);
        assert!(layout.has("TooDesktop.exe"));
        assert_eq!(
            layout
                .files
                .iter()
                .filter(|f| f.path == "TooDesktop.exe")
                .count(),
            1
        );
    }

    #[test]
    fn version_mismatch_is_rejected() {
        let zip = test_payload_zip("9.9.9");
        let error = inspect(&zip, crate::VERSION).unwrap_err();
        assert!(error.contains("版本不一致"), "{error}");
    }

    #[test]
    fn missing_required_component_is_rejected() {
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};
        let files = [
            ("TooDesktop.exe", b"x".as_slice()),
            ("LICENSE", b"x".as_slice()),
            ("THIRD_PARTY.md", b"x".as_slice()),
            ("licenses/MIT.txt", b"x".as_slice()),
            ("使用说明.txt", b"x".as_slice()),
        ];
        let manifest = serde_json::json!({
            "name": format!("TooDesktop-Portable-{}-x64", crate::VERSION),
            "version": crate::VERSION,
            "files": files.iter().filter(|(p, _)| !p.starts_with("licenses/") && *p != "使用说明.txt")
                .map(|(p, b)| serde_json::json!({"path": p, "bytes": b.len()})).collect::<Vec<_>>(),
        });
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (path, bytes) in files {
            writer.start_file(path, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.start_file("package-manifest.json", options).unwrap();
        writer
            .write_all(serde_json::to_string(&manifest).unwrap().as_bytes())
            .unwrap();
        let zip = writer.finish().unwrap().into_inner();
        let error = inspect(&zip, crate::VERSION).unwrap_err();
        assert!(error.contains("缺少 resources/too-core"), "{error}");
    }

    #[test]
    fn unsafe_entry_is_rejected() {
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let manifest = serde_json::json!({
            "name": format!("TooDesktop-Portable-{}-x64", crate::VERSION),
            "version": crate::VERSION,
            "files": [{"path": "TooDesktop.exe", "bytes": 1}],
        });
        writer.start_file("package-manifest.json", options).unwrap();
        writer
            .write_all(serde_json::to_string(&manifest).unwrap().as_bytes())
            .unwrap();
        writer.start_file("../escape.txt", options).unwrap();
        writer.write_all(b"x").unwrap();
        let zip = writer.finish().unwrap().into_inner();
        let error = inspect(&zip, crate::VERSION).unwrap_err();
        assert!(error.contains("不安全路径"), "{error}");
    }

    #[test]
    fn extra_unlisted_file_breaks_file_count() {
        let zip = test_payload_zip_with_unlisted(crate::VERSION, &[("unlisted.bin", b"x")]);
        let error = inspect(&zip, crate::VERSION).unwrap_err();
        assert!(
            error.contains("文件数校验失败") || error.contains("文件数"),
            "{error}"
        );
    }

    #[test]
    fn extract_writes_files_and_skips_data() {
        let zip = test_payload_zip_with(crate::VERSION, &[("bin/tool.dat", b"tool")]);
        let layout = inspect(&zip, crate::VERSION).unwrap();
        let root = crate::test_support::temp_dir("extract");
        std::fs::create_dir_all(root.join("data")).unwrap();
        std::fs::write(root.join("data/keep.txt"), b"keep me").unwrap();
        let mut updates = 0u64;
        let report = extract(&zip, &layout, &root, &mut |_p, _name| updates += 1).unwrap();
        assert_eq!(report.files_written as usize, layout.file_count);
        assert_eq!(
            std::fs::read(root.join("data/keep.txt")).unwrap(),
            b"keep me"
        );
        assert_eq!(
            std::fs::read(root.join("TooDesktop.exe")).unwrap(),
            b"test:TooDesktop.exe"
        );
        assert_eq!(std::fs::read(root.join("bin/tool.dat")).unwrap(), b"tool");
        assert!(updates > 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn safe_paths() {
        for path in [
            "TooDesktop.exe",
            "resources/node/node.exe",
            "licenses/中文 许可.txt",
        ] {
            assert!(safe_relative_path(path), "{path}");
        }
        for path in [
            "",
            "/abs.txt",
            r"\abs.txt",
            "../escape.txt",
            "a/../../b",
            r"C:\Windows\x",
            "a\\b",
            "Bad<Name>.txt",
        ] {
            assert!(!safe_relative_path(path), "{path}");
        }
    }

    #[test]
    fn embedded_problem_explains_missing_payload_or_uninstaller() {
        if !payload_embedded() {
            let problem = embedded_problem().unwrap();
            assert!(problem.contains("安装包不完整"));
            assert!(problem.contains("payload"));
        } else if !uninstaller_embedded() {
            assert!(embedded_problem().unwrap().contains("卸载器"));
        }
    }
}
