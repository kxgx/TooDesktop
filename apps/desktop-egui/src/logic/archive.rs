//! P5a：作品包（`.toodesktop.zip`）导入/导出（`packages/events/archive.ts` 的移植）。
//!
//! 规范来源：`docs/contracts/event-package-v1.md`、`packages/events/archive.ts`、
//! `packages/contracts/index.ts`（`eventPackageSchema` / `eventPackageV2Schema`）。
//!
//! # 与 Electron 的双向兼容
//!
//! - 导出：v1（没有 `videoClips` 的旧稿）或 v2（显式片段），ZIP 条目名、清单字段、
//!   `media`/`preview` 命名、SHA-256 都与 yazl 产物一致；媒体/预览以 Store 的方式
//!   直存（不重复压缩），清单用 deflate；TS 的 yauzl + zod 能直接导入。
//! - 导入：yauzl/yazl 或 Rust 写出的包都能读；直接拒绝路径穿越、绝对路径、重复项、
//!   目录/符号链接/加密/未知压缩方式、额外文件、缺失引用、未知版本、超限大小。
//!
//! # 边界
//!
//! - 与 TS 一样流式读写，不把 8 GB 媒体整体读入内存；先写同目录唯一 `.partial`
//!   文件，成功后 rename，失败清理。
//! - 导入先在 `<数据根>/event-packages/import-UUID 标识/` 校验全部素材（声明长度 +
//!   实际字节 + SHA-256 双重校验），再逐素材探测/生成缩略图，最后用一个
//!   `BEGIN IMMEDIATE` 事务提交素材行 + 草稿 +（published）版本 1，失败回滚并清理。
//! - 内置媒体升级（`importBuiltin`/`upgradeBuiltin`）与首次启动目录准备不在 P5a；
//!   见报告遗留项（P6 角色/内置目录）。
//! - 探测通过 [`PackageProbe`] 端口注入：默认 [`SystemProbe`] 会调用 ffprobe/ffmpeg，
//!   测试注入假探测，默认 `cargo test` 不 spawn 子进程。

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::logic::assets::{self, asset_url, thumbnail_url, AssetKind, ProbeInfo};
use crate::logic::editing::coordinates::repair_builtin_coordinates;
use crate::logic::editing::validate::{validate_draft, validate_event_spec};
use crate::logic::editing::video::{video_asset_ids, video_clips};
use crate::logic::store::contracts::{is_uuid, new_uuid, now_iso, spec_id, spec_name};
use crate::logic::store::{Store, StoreError};

/// 清单/预览单文件上限（16 MiB，`archive.ts:14`）。
pub const MAX_SMALL: u64 = 16 * 1024 * 1024;
/// 单个媒体上限（8 GiB）。
pub const MAX_MEDIA: u64 = 8 * 1024 * 1024 * 1024;
/// ZIP 内最多条目数（清单 + 32 份视频与预览）。
pub const MAX_ENTRIES: usize = 65;
/// 整个包最多媒体数（32）。
pub const MAX_MEDIA_ITEMS: usize = 32;
/// 包文件上限（`MAX_MEDIA + MAX_SMALL * 33`）。
pub const MAX_PACKAGE_BYTES: u64 = MAX_MEDIA + MAX_SMALL * 33;
/// 作品包错误码（`archive.ts:15`）。
pub const CODE_INVALID_PACKAGE: &str = "invalid_event_package";
/// 作品包操作失败（`archive.ts:97`）。
pub const CODE_PACKAGE_FAILED: &str = "event_package_failed";
/// 素材不存在/缺失（`store.ts`）。
pub const CODE_ASSET_MISSING: &str = "asset_missing";
/// 发布/裁剪时长不一致（`store.ts:404`）。
pub const CODE_INVALID_DURATION: &str = "invalid_duration";
/// 触发壁纸需要视频素材（`store.ts:403`）。
pub const CODE_INVALID_MEDIA: &str = "invalid_media";
/// 已存在同 id 草稿（`store.ts:162`）。
pub const CODE_EVENT_EXISTS: &str = "event_exists";

/// 直接写进清单的 `appVersion`（`app.getVersion()` 的位置；只作来源标记）。
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

const MEDIA_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "mp4", "webm", "mov", "wav", "mp3", "flac", "m4a", "aac", "ogg",
];

// ---------------------------------------------------------------------------
// 错误
// ---------------------------------------------------------------------------

/// 作品包错误：机器码 + 中文文案。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveError {
    /// 机器码。
    pub code: String,
    /// 可直接展示的中文文案。
    pub message: String,
}

impl ArchiveError {
    /// 构造。
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    /// 作品包约束失败（`invalid()`）。
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(CODE_INVALID_PACKAGE, message)
    }

    /// 当前阶段失败（`run()` 的 `event_package_failed` 文案）。
    pub fn failed(stage: &str, error: impl std::fmt::Display) -> Self {
        Self::new(CODE_PACKAGE_FAILED, format!("{stage}失败：{error}"))
    }

    /// 转成 `StoreError`（命令层）。
    pub fn into_store(self) -> StoreError {
        StoreError::new(self.code, self.message)
    }
}

impl std::fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ArchiveError {}

impl From<StoreError> for ArchiveError {
    fn from(error: StoreError) -> Self {
        Self::new(error.code, error.message)
    }
}

impl From<crate::logic::editing::EditError> for ArchiveError {
    fn from(error: crate::logic::editing::EditError) -> Self {
        Self::new(error.code, error.message)
    }
}

impl From<io::Error> for ArchiveError {
    fn from(error: io::Error) -> Self {
        Self::failed("读写作品包", error)
    }
}

// ---------------------------------------------------------------------------
// 清单
// ---------------------------------------------------------------------------

/// 清单来源（`source: 'draft' | 'published'`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageSource {
    /// 草稿。
    Draft,
    /// 已发布版本。
    Published,
}

impl PackageSource {
    /// 字符串形式。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Published => "published",
        }
    }

    /// 解析。
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "draft" => Some(Self::Draft),
            "published" => Some(Self::Published),
            _ => None,
        }
    }
}

/// 一份打包素材的清单记录（v2 的 `media[]` 项；v1 没有 `preview` 字段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageMedia {
    /// 素材 id（清单内的 id，导入后重建）。
    pub id: String,
    /// 展示名。
    pub name: String,
    /// 媒体文件名。
    pub file: String,
    /// 预览文件名（v1 固定 `preview.png`）。
    pub preview: String,
    /// 媒体字节数。
    pub bytes: u64,
    /// 媒体 SHA-256（小写十六进制）。
    pub sha256: String,
    /// 预览字节数。
    pub preview_bytes: u64,
    /// 预览 SHA-256。
    pub preview_sha256: String,
}

/// 作品清单（`manifest.json`）。
#[derive(Debug, Clone, PartialEq)]
pub struct PackageManifest {
    /// 格式版本（1 或 2）。
    pub version: u8,
    /// 导出端应用版本（只作来源标记）。
    pub app_version: String,
    /// 导出时间（ISO-8601 UTC）。
    pub exported_at: String,
    /// 来源。
    pub source: PackageSource,
    /// 演出草稿（zod 解析后的值，含默认字段）。
    pub spec: Value,
    /// 素材记录（v1：0 或 1；v2：数组）。
    pub media: Vec<PackageMedia>,
}

impl PackageManifest {
    /// 由导出信息构造。
    pub fn new(
        version: u8,
        source: PackageSource,
        spec: Value,
        media: Vec<PackageMedia>,
        app_version: &str,
        exported_at: &str,
    ) -> Self {
        Self {
            version,
            app_version: app_version.to_string(),
            exported_at: exported_at.to_string(),
            source,
            spec,
            media,
        }
    }

    /// 写成 `manifest.json` 的 JSON（v1 使用单对象/`null`，且不带 `preview`）。
    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        object.insert("format".into(), Value::from("toodesktop-event"));
        object.insert("version".into(), Value::from(self.version));
        object.insert("appVersion".into(), Value::from(self.app_version.clone()));
        object.insert("exportedAt".into(), Value::from(self.exported_at.clone()));
        object.insert("source".into(), Value::from(self.source.as_str()));
        object.insert("spec".into(), self.spec.clone());
        let media = if self.version == 1 {
            match self.media.first() {
                Some(media) => {
                    let mut record = Map::new();
                    record.insert("id".into(), Value::from(media.id.clone()));
                    record.insert("name".into(), Value::from(media.name.clone()));
                    record.insert("file".into(), Value::from(media.file.clone()));
                    record.insert("bytes".into(), Value::from(media.bytes));
                    record.insert("sha256".into(), Value::from(media.sha256.clone()));
                    record.insert("previewBytes".into(), Value::from(media.preview_bytes));
                    record.insert(
                        "previewSha256".into(),
                        Value::from(media.preview_sha256.clone()),
                    );
                    Value::Object(record)
                }
                None => Value::Null,
            }
        } else {
            Value::Array(
                self.media
                    .iter()
                    .map(|media| {
                        json!({
                            "id": media.id,
                            "name": media.name,
                            "file": media.file,
                            "preview": media.preview,
                            "bytes": media.bytes,
                            "sha256": media.sha256,
                            "previewBytes": media.preview_bytes,
                            "previewSha256": media.preview_sha256,
                        })
                    })
                    .collect(),
            )
        };
        object.insert("media".into(), media);
        Value::Object(object)
    }

    /// 解析 `manifest.json`（JSON 值；含 zod 默认值注入）。
    pub fn from_json(value: &Value) -> Result<Self, ArchiveError> {
        let Some(object) = value.as_object() else {
            return Err(ArchiveError::invalid("请选择从 TooDesktop 导出的作品 ZIP"));
        };
        if object.get("format").and_then(Value::as_str) != Some("toodesktop-event") {
            return Err(ArchiveError::invalid("请选择从 TooDesktop 导出的作品 ZIP"));
        }
        let version = object
            .get("version")
            .and_then(|version| crate::logic::editing::int(version))
            .filter(|version| *version == 1 || *version == 2)
            .ok_or_else(|| ArchiveError::invalid("作品包格式版本不受支持，请更新 TooDesktop"))?
            as u8;
        Self::from_object(object, version)
            .map_err(|_| ArchiveError::invalid("作品清单中的编排或素材信息无效"))
    }

    fn from_object(object: &Map<String, Value>, version: u8) -> Result<Self, ArchiveError> {
        check_keys(
            object,
            &[
                "format",
                "version",
                "appVersion",
                "exportedAt",
                "source",
                "spec",
                "media",
            ],
            "作品清单",
        )?;
        let app_version = object
            .get("appVersion")
            .and_then(Value::as_str)
            .filter(|version| version.chars().count() <= 80)
            .ok_or_else(|| ArchiveError::invalid("appVersion 不合法"))?
            .to_string();
        let exported_at = object
            .get("exportedAt")
            .and_then(Value::as_str)
            .filter(|value| is_iso_datetime(value))
            .ok_or_else(|| ArchiveError::invalid("exportedAt 不合法"))?
            .to_string();
        let source = object
            .get("source")
            .and_then(Value::as_str)
            .and_then(PackageSource::parse)
            .ok_or_else(|| ArchiveError::invalid("source 不合法"))?;
        let spec = object
            .get("spec")
            .ok_or_else(|| ArchiveError::invalid("缺少 spec"))?;
        validate_draft(spec)?;
        let spec = crate::logic::editing::validate::apply_draft_defaults(spec);
        let media = match version {
            1 => parse_v1_media(object.get("media"), &spec)?,
            _ => parse_v2_media(object.get("media"), &spec)?,
        };
        Ok(Self {
            version,
            app_version,
            exported_at,
            source,
            spec,
            media,
        })
    }

    /// 清单占用的 ZIP 条目（`manifest.json` + 每份素材的 file/preview）。
    pub fn expected_entries(&self) -> Vec<String> {
        let mut names = vec!["manifest.json".to_string()];
        for media in &self.media {
            names.push(media.file.clone());
            names.push(media.preview.clone());
        }
        names
    }
}

fn parse_v1_media(value: Option<&Value>, spec: &Value) -> Result<Vec<PackageMedia>, ArchiveError> {
    let media = match value {
        None | Some(Value::Null) => None,
        Some(Value::Object(object)) => {
            check_keys(
                object,
                &[
                    "id",
                    "name",
                    "file",
                    "bytes",
                    "sha256",
                    "previewBytes",
                    "previewSha256",
                ],
                "media",
            )?;
            Some(PackageMedia {
                id: required_uuid(object.get("id"), "media.id")?,
                name: required_name(object.get("name"))?,
                file: required_media_file(object.get("file"), true)?,
                preview: "preview.png".to_string(),
                bytes: required_bytes(object.get("bytes"), MAX_MEDIA)?,
                sha256: required_sha256(object.get("sha256"))?,
                preview_bytes: required_bytes(object.get("previewBytes"), MAX_SMALL)?,
                preview_sha256: required_sha256(object.get("previewSha256"))?,
            })
        }
        Some(_) => return Err(ArchiveError::invalid("media 需为对象或 null")),
    };
    match (spec.get("assetId").and_then(Value::as_str), &media) {
        (Some(asset_id), Some(media)) if media.id == asset_id => Ok(vec![media.clone()]),
        (None, None) => Ok(Vec::new()),
        _ => Err(ArchiveError::invalid("作品包引用的素材不完整")),
    }
}

fn parse_v2_media(value: Option<&Value>, spec: &Value) -> Result<Vec<PackageMedia>, ArchiveError> {
    let media = value
        .and_then(Value::as_array)
        .ok_or_else(|| ArchiveError::invalid("media 需为数组"))?;
    if media.len() > MAX_MEDIA_ITEMS {
        return Err(ArchiveError::invalid("media 最多 32 份"));
    }
    let mut records = Vec::with_capacity(media.len());
    for item in media {
        let item = item
            .as_object()
            .ok_or_else(|| ArchiveError::invalid("media 项需为对象"))?;
        check_keys(
            item,
            &[
                "id",
                "name",
                "file",
                "preview",
                "bytes",
                "sha256",
                "previewBytes",
                "previewSha256",
            ],
            "media",
        )?;
        records.push(PackageMedia {
            id: required_uuid(item.get("id"), "media.id")?,
            name: required_name(item.get("name"))?,
            file: required_media_file(item.get("file"), false)?,
            preview: required_preview_file(item.get("preview"))?,
            bytes: required_bytes(item.get("bytes"), MAX_MEDIA)?,
            sha256: required_sha256(item.get("sha256"))?,
            preview_bytes: required_bytes(item.get("previewBytes"), MAX_SMALL)?,
            preview_sha256: required_sha256(item.get("previewSha256"))?,
        });
    }
    let refs = video_asset_ids(spec);
    let ids = records
        .iter()
        .map(|media| media.id.clone())
        .collect::<Vec<_>>();
    let unique = ids.iter().collect::<std::collections::HashSet<_>>().len() == ids.len();
    if !unique
        || records.len() != refs.len()
        || records
            .iter()
            .any(|media| !refs.iter().any(|id| id == &media.id))
    {
        return Err(ArchiveError::invalid("作品包素材引用不完整或重复"));
    }
    let mut names = std::collections::HashSet::new();
    for media in &records {
        if !names.insert(media.file.as_str()) || !names.insert(media.preview.as_str()) {
            return Err(ArchiveError::invalid("作品包文件名重复"));
        }
    }
    let total = records.iter().map(|media| media.bytes).sum::<u64>();
    if total > MAX_MEDIA {
        return Err(ArchiveError::invalid("作品包媒体总量超过8GB"));
    }
    Ok(records)
}

// ---------------------------------------------------------------------------
// 文件名/路径安全
// ---------------------------------------------------------------------------

/// `manifest.json` 之外的条目名是否合法（`archive.ts:57` 的正则）。
pub fn is_allowed_entry_name(name: &str) -> bool {
    if name == "manifest.json" {
        return true;
    }
    if let Some(rest) = name.strip_prefix("preview") {
        if let Some(rest) = rest.strip_suffix(".png") {
            if rest.is_empty() {
                return true;
            }
            return rest
                .strip_prefix('-')
                .is_some_and(|uuid| uuid.len() == 36 && uuid.bytes().all(is_hex_or_dash));
        }
        return false;
    }
    if let Some(rest) = name.strip_prefix("media") {
        let (uuid_part, extension) = match rest.find('.') {
            Some(index) => (&rest[..index], &rest[index + 1..]),
            None => return false,
        };
        if !extension.is_empty() && !MEDIA_EXTENSIONS.iter().any(|allowed| *allowed == extension) {
            return false;
        }
        if extension.is_empty() {
            return false;
        }
        if uuid_part.is_empty() {
            return true;
        }
        return uuid_part
            .strip_prefix('-')
            .is_some_and(|uuid| uuid.len() == 36 && uuid.bytes().all(is_hex_or_dash));
    }
    false
}

fn is_hex_or_dash(byte: u8) -> bool {
    byte == b'-' || byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

/// 条目名是否绝对路径/包含穿越（防御性检查，正常已被白名单拦下）。
fn has_unsafe_path(name: &str) -> bool {
    if name.is_empty()
        || name.starts_with('/')
        || name.starts_with('\\')
        || name.contains('\\')
        || name.contains(':')
        || name.contains('\0')
    {
        return true;
    }
    name.split('/')
        .any(|segment| segment == ".." || segment == "." || segment.is_empty())
}

fn extension_with_dot(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| format!(".{}", extension.to_ascii_lowercase()))
        .unwrap_or_default()
}

/// `dir/name` 的扩展名（小写、带点；没有扩展名为空串）。
pub fn media_extension(path: &Path) -> String {
    extension_with_dot(path)
}

/// 导出文件名（`archive.ts:110` 的清洗：非法字符 → `_`、去尾部 `. `、截 100 字）。
pub fn package_file_name(name: &str) -> String {
    let sanitized = name
        .chars()
        .map(|character| {
            if matches!(
                character,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
            ) || (character as u32) < 0x20
            {
                '_'
            } else {
                character
            }
        })
        .collect::<String>();
    sanitized
        .trim_end_matches(['.', ' '])
        .chars()
        .take(100)
        .collect()
}

fn is_iso_datetime(value: &str) -> bool {
    // `new Date().toISOString()`：`YYYY-MM-DDTHH:MM:SS.sssZ`（zod 的 UTC datetime）。
    let bytes = value.as_bytes();
    if bytes.len() < 20 || bytes.len() > 30 {
        return false;
    }
    let digits = |range: std::ops::Range<usize>| bytes[range].iter().all(u8::is_ascii_digit);
    if !(digits(0..4)
        && bytes[4] == b'-'
        && digits(5..7)
        && bytes[7] == b'-'
        && digits(8..10)
        && bytes[10] == b'T'
        && digits(11..13)
        && bytes[13] == b':'
        && digits(14..16)
        && bytes[16] == b':'
        && digits(17..19))
    {
        return false;
    }
    let mut rest = &value[19..];
    if let Some(fraction) = rest.strip_prefix('.') {
        let length = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if length == 0 {
            return false;
        }
        rest = &fraction[length..];
    }
    rest == "Z"
}

// ---------------------------------------------------------------------------
// 预读/校验 ZIP
// ---------------------------------------------------------------------------

/// ZIP 中的一个条目（校验通过后）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageEntry {
    /// 条目名。
    pub name: String,
    /// 声明解压大小。
    pub size: u64,
    /// 内部下标。
    pub index: usize,
}

/// 已通过全部结构校验的 ZIP（打开后可直接按名字解压）。
pub struct OpenedPackage {
    archive: ZipArchive<File>,
    entries: Vec<PackageEntry>,
    indexes: HashMap<String, usize>,
}

impl OpenedPackage {
    /// 全部条目（保持 ZIP 内顺序）。
    pub fn entries(&self) -> &[PackageEntry] {
        &self.entries
    }

    /// 按名字取条目。
    pub fn entry(&self, name: &str) -> Option<&PackageEntry> {
        self.indexes
            .get(name)
            .and_then(|index| self.entries.iter().find(|entry| entry.index == *index))
    }

    /// 读取一个条目到内存（调用方限制大小；清单/预览级别）。
    pub fn read_entry(&mut self, name: &str, limit: u64) -> Result<Vec<u8>, ArchiveError> {
        let index = *self
            .indexes
            .get(name)
            .ok_or_else(|| ArchiveError::invalid(format!("作品包缺少 {name}")))?;
        let mut entry = self
            .archive
            .by_index(index)
            .map_err(|error| ArchiveError::failed("解包作品包", error))?;
        let mut data = Vec::new();
        entry
            .by_ref()
            .take(limit.saturating_add(1))
            .read_to_end(&mut data)
            .map_err(|error| ArchiveError::failed("解包作品包", error))?;
        if data.len() as u64 > limit {
            return Err(ArchiveError::invalid("作品包文件超过允许大小"));
        }
        Ok(data)
    }

    /// 流式解压一个条目到 `writer`，同时统计字节数与 SHA-256。
    pub fn stream_entry(
        &mut self,
        name: &str,
        limit: u64,
        writer: impl Write,
    ) -> Result<Fingerprint, ArchiveError> {
        let index = *self
            .indexes
            .get(name)
            .ok_or_else(|| ArchiveError::invalid(format!("作品包缺少 {name}")))?;
        let mut entry = self
            .archive
            .by_index(index)
            .map_err(|error| ArchiveError::failed("解包作品包", error))?;
        let mut writer = MeterWriter::new(writer, limit);
        io::copy(&mut entry, &mut writer)
            .map_err(|_| ArchiveError::invalid("作品包文件超过允许大小"))?;
        writer.fingerprint()
    }
}

/// ZIP 中央目录中的一个条目（用于安全校验；`zip` crate 的 `IndexMap` 会把重名折叠，
/// 因此重复条目必须从中央目录原始字节里检测）。
#[derive(Debug, Clone)]
struct CentralEntry {
    name: String,
    flags: u16,
    method: u16,
    uncompressed: u64,
    external_attributes: u32,
}

/// 读取并解析中央目录（支持 ZIP64；最多读取 1024 个条目后放弃）。
fn read_central_directory(path: &Path) -> Result<Vec<CentralEntry>, ArchiveError> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = File::open(path).map_err(|error| ArchiveError::failed("检查作品包", error))?;
    let length = file
        .metadata()
        .map_err(|error| ArchiveError::failed("检查作品包", error))?
        .len();
    if length < 22 {
        return Err(ArchiveError::invalid("作品包损坏，无法读取"));
    }
    // 找到 EOCD（注释最长 65535 字节）。
    let search = length.min(22 + 65535);
    let start = length - search;
    let mut tail = vec![0u8; search as usize];
    file.seek(SeekFrom::Start(start))
        .map_err(|error| ArchiveError::failed("检查作品包", error))?;
    file.read_exact(&mut tail)
        .map_err(|error| ArchiveError::failed("检查作品包", error))?;
    let mut eocd = None;
    for index in (0..=tail.len().saturating_sub(22)).rev() {
        if tail[index..index + 4] == [0x50, 0x4b, 0x05, 0x06] {
            eocd = Some(index);
            break;
        }
    }
    let Some(eocd) = eocd else {
        return Err(ArchiveError::invalid("作品包损坏，无法读取"));
    };
    let read_u16 =
        |bytes: &[u8], at: usize| -> u16 { u16::from_le_bytes([bytes[at], bytes[at + 1]]) };
    let read_u32 = |bytes: &[u8], at: usize| -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    };
    let read_u64 = |bytes: &[u8], at: usize| -> u64 {
        u64::from_le_bytes([
            bytes[at],
            bytes[at + 1],
            bytes[at + 2],
            bytes[at + 3],
            bytes[at + 4],
            bytes[at + 5],
            bytes[at + 6],
            bytes[at + 7],
        ])
    };
    let mut count = read_u16(&tail, eocd + 10) as u64;
    let mut directory_offset = read_u32(&tail, eocd + 16) as u64;
    // ZIP64 定位器在 EOCD 前 20 字节。
    if count == u16::MAX as u64 || directory_offset == u32::MAX as u64 {
        if eocd < 20 || tail[eocd - 20..eocd - 16] != [0x50, 0x4b, 0x06, 0x07] {
            return Err(ArchiveError::invalid("作品包损坏，无法读取"));
        }
        let zip64_offset = read_u64(&tail, eocd - 12);
        file.seek(SeekFrom::Start(zip64_offset))
            .map_err(|error| ArchiveError::failed("检查作品包", error))?;
        let mut record = [0u8; 56];
        file.read_exact(&mut record)
            .map_err(|error| ArchiveError::failed("检查作品包", error))?;
        if record[0..4] != [0x50, 0x4b, 0x06, 0x06] {
            return Err(ArchiveError::invalid("作品包损坏，无法读取"));
        }
        count = read_u64(&record, 32);
        directory_offset = read_u64(&record, 48);
    }
    if count == 0 || count > 1024 {
        return Err(ArchiveError::invalid(
            "这不是 TooDesktop 作品包，或包含未支持的额外文件",
        ));
    }
    // 读取中央目录（每个条目至少 46 字节）。
    let mut directory_bytes = vec![0u8; (count as usize).saturating_mul(46).saturating_add(65536)];
    file.seek(SeekFrom::Start(directory_offset))
        .map_err(|error| ArchiveError::failed("检查作品包", error))?;
    let mut filled = 0usize;
    loop {
        let read = file
            .read(&mut directory_bytes[filled..])
            .map_err(|error| ArchiveError::failed("检查作品包", error))?;
        if read == 0 {
            break;
        }
        filled += read;
        if filled == directory_bytes.len() {
            directory_bytes.resize(directory_bytes.len() + 65536, 0);
        }
    }
    directory_bytes.truncate(filled);
    let mut entries = Vec::with_capacity(count as usize);
    let mut offset = 0usize;
    for _ in 0..count {
        if offset + 46 > directory_bytes.len() {
            return Err(ArchiveError::invalid("作品包损坏，无法读取"));
        }
        let slice = &directory_bytes[offset..];
        if slice[0..4] != [0x50, 0x4b, 0x01, 0x02] {
            return Err(ArchiveError::invalid("作品包损坏，无法读取"));
        }
        let flags = read_u16(slice, 8);
        let method = read_u16(slice, 10);
        let mut uncompressed = read_u32(slice, 24) as u64;
        let name_length = read_u16(slice, 28) as usize;
        let extra_length = read_u16(slice, 30) as usize;
        let comment_length = read_u16(slice, 32) as usize;
        let external_attributes = read_u32(slice, 38);
        let name_start = 46;
        let name_end = name_start + name_length;
        let extra_end = name_end + extra_length;
        let entry_end = extra_end + comment_length;
        if entry_end > slice.len() {
            return Err(ArchiveError::invalid("作品包损坏，无法读取"));
        }
        let name_bytes = &slice[name_start..name_end];
        let Ok(name) = std::str::from_utf8(name_bytes) else {
            // yauzl `strictFileNames: true` 同样拒绝非 UTF-8 文件名。
            return Err(ArchiveError::invalid("作品包包含不支持的文件路径"));
        };
        let name = name.to_string();
        // ZIP64 扩展字段（0x0001）：按“缺失的 0xFFFFFFFF 字段”顺序读取。
        if uncompressed == u32::MAX as u64 {
            let extra = &slice[name_end..extra_end];
            let mut cursor = 0usize;
            while cursor + 4 <= extra.len() {
                let header = read_u16(extra, cursor);
                let size = read_u16(extra, cursor + 2) as usize;
                let data_start = cursor + 4;
                if data_start + size > extra.len() {
                    break;
                }
                if header == 0x0001 && size >= 8 {
                    uncompressed = read_u64(extra, data_start);
                    break;
                }
                cursor = data_start + size;
            }
        }
        entries.push(CentralEntry {
            name,
            flags,
            method,
            uncompressed,
            external_attributes,
        });
        offset += entry_end;
    }
    Ok(entries)
}

/// 打开并做结构校验（等价 `openArchive`）。
pub fn open_package(path: &Path) -> Result<OpenedPackage, ArchiveError> {
    let metadata = fs::metadata(path).map_err(|error| {
        ArchiveError::invalid(format!(
            "作品包为空、不是文件或超过 8 GB 素材限制（{error}）"
        ))
    })?;
    if !metadata.is_file() || metadata.len() > MAX_PACKAGE_BYTES {
        return Err(ArchiveError::invalid(
            "作品包为空、不是文件或超过 8 GB 素材限制",
        ));
    }
    let central = read_central_directory(path)?;
    if central.is_empty() || central.len() > MAX_ENTRIES {
        return Err(ArchiveError::invalid(
            "这不是 TooDesktop 作品包，或包含未支持的额外文件",
        ));
    }
    let mut entries = Vec::with_capacity(central.len());
    let mut indexes = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for (index, entry) in central.into_iter().enumerate() {
        let name = entry.name;
        if !seen.insert(name.clone()) {
            return Err(ArchiveError::invalid("作品包包含重复、加密或非普通文件"));
        }
        if entry.flags & 0x1 != 0 {
            return Err(ArchiveError::invalid("作品包包含重复、加密或非普通文件"));
        }
        if !matches!(entry.method, 0 | 8) {
            return Err(ArchiveError::invalid("作品包包含重复、加密或非普通文件"));
        }
        // MS-DOS 目录位 + Unix 文件类型（允许 0 或普通文件 0o100000）。
        if entry.external_attributes & 0x10 != 0 {
            return Err(ArchiveError::invalid("作品包包含重复、加密或非普通文件"));
        }
        let mode = ((entry.external_attributes >> 16) & 0xffff) & 0o170000;
        if mode != 0 && mode != 0o100000 {
            return Err(ArchiveError::invalid("作品包包含重复、加密或非普通文件"));
        }
        if name.ends_with('/') || has_unsafe_path(&name) || !is_allowed_entry_name(&name) {
            return Err(ArchiveError::invalid("作品包包含不支持的文件路径"));
        }
        let limit = if name.starts_with("media") {
            MAX_MEDIA
        } else {
            MAX_SMALL
        };
        if entry.uncompressed > limit {
            return Err(ArchiveError::invalid("作品包解压内容超过允许大小"));
        }
        indexes.insert(name.clone(), index);
        entries.push(PackageEntry {
            name,
            size: entry.uncompressed,
            index,
        });
    }
    let file = File::open(path).map_err(|error| ArchiveError::failed("检查作品包", error))?;
    let archive = ZipArchive::new(file)
        .map_err(|error| ArchiveError::invalid(format!("作品包损坏，无法读取（{error}）")))?;
    Ok(OpenedPackage {
        archive,
        entries,
        indexes,
    })
}

// ---------------------------------------------------------------------------
// SHA-256 / 计量写入
// ---------------------------------------------------------------------------

/// 一段字节的指纹（`meter().result()`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    /// 字节数。
    pub bytes: u64,
    /// SHA-256 小写十六进制。
    pub sha256: String,
}

/// 边写边计量/哈希（超过上限立即失败）。
struct MeterWriter<W: Write> {
    inner: W,
    limit: u64,
    bytes: u64,
    hasher: Sha256,
}

impl<W: Write> MeterWriter<W> {
    fn new(inner: W, limit: u64) -> Self {
        Self {
            inner,
            limit,
            bytes: 0,
            hasher: Sha256::new(),
        }
    }

    fn fingerprint(self) -> Result<Fingerprint, ArchiveError> {
        Ok(Fingerprint {
            bytes: self.bytes,
            sha256: hex(&self.hasher.finalize()),
        })
    }
}

impl<W: Write> Write for MeterWriter<W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.bytes + buffer.len() as u64 > self.limit {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                "作品包文件超过允许大小",
            ));
        }
        self.hasher.update(buffer);
        let written = self.inner.write(buffer)?;
        self.bytes += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// 只统计字节数（导出包总量上限）。
struct CountingWriter<W: Write> {
    inner: W,
    limit: u64,
    bytes: u64,
}

impl<W: Write> CountingWriter<W> {
    fn new(inner: W, limit: u64) -> Self {
        Self {
            inner,
            limit,
            bytes: 0,
        }
    }

    fn into_inner(self) -> W {
        self.inner
    }
}

impl<W: Write> Write for CountingWriter<W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.bytes + buffer.len() as u64 > self.limit {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                "作品包文件超过允许大小",
            ));
        }
        let written = self.inner.write(buffer)?;
        self.bytes += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<W: Write + io::Seek> io::Seek for CountingWriter<W> {
    fn seek(&mut self, position: io::SeekFrom) -> io::Result<u64> {
        self.inner.seek(position)
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

/// 计算文件指纹（`fingerprint(path, limit)`）。
pub fn fingerprint_file(path: &Path, limit: u64) -> Result<Fingerprint, ArchiveError> {
    let file = File::open(path).map_err(|error| {
        ArchiveError::failed("读取素材", format!("{}：{error}", path.display()))
    })?;
    let mut reader = MeterWriter::new(io::sink(), limit);
    let mut file = file;
    io::copy(&mut file, &mut reader)
        .map_err(|_| ArchiveError::invalid("作品包文件超过允许大小"))?;
    reader.fingerprint()
}

// ---------------------------------------------------------------------------
// 进度/取消/探测端口
// ---------------------------------------------------------------------------

/// 作品包操作观察者（阶段 + 进度 + 取消）。
pub trait PackageObserver {
    /// 阶段变化/进度更新（0..1）。
    fn stage(&self, stage: &str, progress: f64);
    /// 是否已请求取消。
    fn cancelled(&self) -> bool {
        false
    }
}

/// 不做任何事的观察者。
pub struct NoopObserver;

impl PackageObserver for NoopObserver {
    fn stage(&self, _stage: &str, _progress: f64) {}
}

/// 媒体探测端口（Electron 的 `EventPackagePort.probe`）。
pub trait PackageProbe {
    /// 探测已落盘的素材文件。
    fn probe(&self, path: &Path, kind: AssetKind) -> Result<ProbeInfo, StoreError>;
}

/// 真实探测（图片用 `image`，视频用 ffprobe/ffmpeg；会 spawn 子进程）。
pub struct SystemProbe;

impl PackageProbe for SystemProbe {
    fn probe(&self, path: &Path, kind: AssetKind) -> Result<ProbeInfo, StoreError> {
        assets::probe(path, kind)
    }
}

// ---------------------------------------------------------------------------
// 导出
// ---------------------------------------------------------------------------

/// 导出结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportOutcome {
    /// 用户在文件对话框取消。
    Cancelled,
    /// 已写出作品包。
    Exported {
        /// 来源。
        source: PackageSource,
        /// 作品名（未清洗的 `spec.name`，空名回退「未命名演出」）。
        name: String,
        /// 草稿 id（= spec.id）。
        draft_id: String,
    },
}

impl ExportOutcome {
    /// 契约 JSON（`EventPackageResult`）。
    pub fn to_json(&self) -> Value {
        match self {
            Self::Cancelled => json!({ "cancelled": true }),
            Self::Exported {
                source,
                name,
                draft_id,
            } => json!({
                "cancelled": false,
                "source": source.as_str(),
                "name": name,
                "draftId": draft_id,
            }),
        }
    }
}

/// 导出作品包到 `destination`（先写同目录唯一 partial，成功后 rename）。
pub fn export_package(
    store: &Store,
    source: PackageSource,
    id: &str,
    destination: &Path,
    observer: &dyn PackageObserver,
) -> Result<ExportOutcome, ArchiveError> {
    observer.stage("选择文件", 0.0);
    let spec = freeze_spec(store, source, id)?;
    let version = if spec.get("videoClips").is_some_and(Value::is_array) {
        2
    } else {
        1
    };
    let name = spec_name(&spec);
    let asset_ids = video_asset_ids(&spec);
    let mut records = Vec::with_capacity(asset_ids.len());
    let mut total_bytes = 0u64;
    for (index, asset_id) in asset_ids.iter().enumerate() {
        observer.stage("校验素材", 0.05 * (index + 1) as f64);
        let asset = store.asset(asset_id)?;
        let asset_name = asset
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let file = store.asset_path(asset_id)?;
        let preview = store.thumbnail_path(asset_id)?;
        let data = fingerprint_file(&file, MAX_MEDIA)?;
        let thumbnail = fingerprint_file(&preview, MAX_SMALL)?;
        total_bytes += data.bytes;
        if total_bytes > MAX_MEDIA {
            return Err(ArchiveError::invalid("作品包媒体总量超过8GB"));
        }
        let extension = extension_with_dot(&file);
        let (file_name, preview_name) = if version == 2 {
            (
                format!("media-{asset_id}{extension}"),
                format!("preview-{asset_id}.png"),
            )
        } else {
            (format!("media{extension}"), "preview.png".to_string())
        };
        records.push(PackageMedia {
            id: asset_id.clone(),
            name: asset_name,
            file: file_name,
            preview: preview_name,
            bytes: data.bytes,
            sha256: data.sha256,
            preview_bytes: thumbnail.bytes,
            preview_sha256: thumbnail.sha256,
        });
    }
    let manifest = PackageManifest::new(
        version,
        source,
        spec.clone(),
        records,
        APP_VERSION,
        &now_iso(),
    );
    let json = serde_json::to_vec_pretty(&manifest.to_json())
        .map_err(|error| ArchiveError::failed("生成作品清单", error))?;
    if json.len() as u64 > MAX_SMALL {
        return Err(ArchiveError::invalid("作品编排数据过大"));
    }
    observer.stage("正在导出作品包", 0.2);
    if observer.cancelled() {
        return Ok(ExportOutcome::Cancelled);
    }
    write_package(store, &manifest, destination, &json, observer, total_bytes)?;
    if observer.cancelled() {
        return Ok(ExportOutcome::Cancelled);
    }
    observer.stage("正在导出作品包", 1.0);
    Ok(ExportOutcome::Exported {
        source,
        name,
        draft_id: spec_id(&spec).unwrap_or(id).to_string(),
    })
}

/// 冻结所选版本（published → `revision(id).spec`；draft → 已保存草稿）。
fn freeze_spec(store: &Store, source: PackageSource, id: &str) -> Result<Value, ArchiveError> {
    match source {
        PackageSource::Published => Ok(store.revision(id)?.spec),
        PackageSource::Draft => store
            .drafts(false)?
            .into_iter()
            .find(|draft| spec_id(&draft.spec) == Some(id))
            .map(|draft| draft.spec)
            .ok_or_else(|| ArchiveError::new("event_missing", "作品或草稿不存在，请刷新列表")),
    }
}

/// 导出对话框的默认文件名（`${清洗后的作品名}.toodesktop.zip`，`archive.ts:110-111`）。
pub fn export_file_name(
    store: &Store,
    source: PackageSource,
    id: &str,
) -> Result<String, ArchiveError> {
    let spec = freeze_spec(store, source, id)?;
    Ok(format!(
        "{}.toodesktop.zip",
        package_file_name(&spec_name(&spec))
    ))
}

fn write_package(
    store: &Store,
    manifest: &PackageManifest,
    destination: &Path,
    manifest_json: &[u8],
    observer: &dyn PackageObserver,
    media_bytes: u64,
) -> Result<bool, ArchiveError> {
    let directory = destination.parent().unwrap_or_else(|| Path::new("."));
    let file_name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("作品.toodesktop.zip");
    let partial = directory.join(format!(".{file_name}.{}.partial", new_uuid()));
    let result = (|| -> Result<bool, ArchiveError> {
        let file =
            File::create(&partial).map_err(|error| ArchiveError::failed("创建作品包", error))?;
        let writer = CountingWriter::new(BufWriter::new(file), MAX_PACKAGE_BYTES);
        let mut zip = ZipWriter::new(writer);
        let total = media_bytes + manifest_json.len() as u64 + 1024;
        let mut written = 0u64;
        for media in &manifest.media {
            for (name, path, limit) in [
                (media.file.as_str(), store.asset_path(&media.id)?, MAX_MEDIA),
                (
                    media.preview.as_str(),
                    store.thumbnail_path(&media.id)?,
                    MAX_SMALL,
                ),
            ] {
                if observer.cancelled() {
                    return Ok(false);
                }
                let metadata = fs::metadata(&path).map_err(|error| {
                    ArchiveError::failed("校验素材", format!("{}：{error}", path.display()))
                })?;
                let options = SimpleFileOptions::default()
                    .compression_method(CompressionMethod::Stored)
                    .large_file(metadata.len() > u32::MAX as u64);
                zip.start_file(name, options)
                    .map_err(|error| ArchiveError::failed("写入作品包", error))?;
                let mut reader = File::open(&path).map_err(|error| {
                    ArchiveError::failed("校验素材", format!("{}：{error}", path.display()))
                })?;
                io::copy(&mut reader, &mut zip).map_err(|error| {
                    if error.to_string().contains("作品包文件超过允许大小") {
                        ArchiveError::invalid("作品包文件超过允许大小")
                    } else {
                        ArchiveError::failed("写入作品包", error)
                    }
                })?;
                written += metadata.len().min(limit);
                observer.stage(
                    "正在导出作品包",
                    0.2 + 0.79 * (written.min(total)) as f64 / total as f64,
                );
            }
        }
        zip.start_file(
            "manifest.json",
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .map_err(|error| ArchiveError::failed("写入作品包", error))?;
        zip.write_all(manifest_json)
            .map_err(|error| ArchiveError::failed("写入作品包", error))?;
        let writer = zip.finish().map_err(|error| {
            if error.to_string().contains("作品包文件超过允许大小") {
                ArchiveError::invalid("作品包文件超过允许大小")
            } else {
                ArchiveError::failed("写入作品包", error)
            }
        })?;
        let mut file = writer.into_inner();
        file.flush()
            .map_err(|error| ArchiveError::failed("写入作品包", error))?;
        Ok(true)
    })();
    match result {
        Ok(true) => {
            if observer.cancelled() {
                let _ = fs::remove_file(&partial);
                return Ok(false);
            }
            fs::rename(&partial, destination)
                .map_err(|error| ArchiveError::failed("保存作品包", error))?;
            Ok(true)
        }
        Ok(false) => {
            let _ = fs::remove_file(&partial);
            Ok(false)
        }
        Err(error) => {
            let _ = fs::remove_file(&partial);
            Err(error)
        }
    }
}

// ---------------------------------------------------------------------------
// 导入
// ---------------------------------------------------------------------------

/// 导入结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportOutcome {
    /// 用户在文件对话框取消。
    Cancelled,
    /// 已导入（published 包同时生成版本 1）。
    Imported {
        /// 来源。
        source: PackageSource,
        /// 作品名（`spec.name`，空名回退「未命名演出」）。
        name: String,
        /// 新草稿 id。
        draft_id: String,
        /// 新发布版本 id（仅 published）。
        revision_id: Option<String>,
    },
}

impl ImportOutcome {
    /// 契约 JSON（`EventPackageResult`）。
    pub fn to_json(&self) -> Value {
        match self {
            Self::Cancelled => json!({ "cancelled": true }),
            Self::Imported {
                source,
                name,
                draft_id,
                revision_id,
            } => {
                let mut value = json!({
                    "cancelled": false,
                    "source": source.as_str(),
                    "name": name,
                    "draftId": draft_id,
                });
                if let Some(revision_id) = revision_id {
                    value["revisionId"] = json!(revision_id);
                }
                value
            }
        }
    }
}

/// 导入作品包。
pub fn import_package(
    store: &Store,
    archive_path: &Path,
    probe: &dyn PackageProbe,
    observer: &dyn PackageObserver,
) -> Result<ImportOutcome, ArchiveError> {
    observer.stage("检查作品包", 0.02);
    let mut package = open_package(archive_path)?;
    if observer.cancelled() {
        return Ok(ImportOutcome::Cancelled);
    }
    // 1. 清单
    let raw = package
        .read_entry("manifest.json", MAX_SMALL)
        .map_err(|_| ArchiveError::invalid("压缩包中缺少 TooDesktop 作品清单"))?;
    let json: Value = serde_json::from_slice(&raw)
        .map_err(|_| ArchiveError::invalid("作品清单损坏，无法读取"))?;
    let manifest = PackageManifest::from_json(&json)?;
    // 2. 素材引用 / 发布校验 / 文件集合
    let refs = video_asset_ids(&manifest.spec);
    if refs.len() != manifest.media.len()
        || manifest
            .media
            .iter()
            .any(|media| !refs.iter().any(|id| id == &media.id))
    {
        return Err(ArchiveError::invalid("作品包缺少视频片段引用的素材"));
    }
    if manifest.source == PackageSource::Published && validate_event_spec(&manifest.spec).is_err() {
        return Err(ArchiveError::invalid("已发布作品的动作编排无效"));
    }
    let expected = manifest.expected_entries();
    if package.entries().len() != expected.len()
        || expected.iter().any(|name| package.entry(name).is_none())
    {
        return Err(ArchiveError::invalid("作品包缺少素材，或包含未引用的文件"));
    }
    // 3. 临时目录
    let root = store.root().join("event-packages");
    fs::create_dir_all(&root).map_err(|error| ArchiveError::failed("创建作品包临时目录", error))?;
    let root_metadata = fs::symlink_metadata(&root)
        .map_err(|error| ArchiveError::failed("检查作品包临时目录", error))?;
    if root_metadata.file_type().is_symlink() {
        return Err(ArchiveError::invalid("作品包临时目录无效"));
    }
    let temporary = root.join(format!("import-{}", new_uuid()));
    fs::create_dir(&temporary)
        .map_err(|error| ArchiveError::failed("创建作品包临时目录", error))?;
    let result = (|| -> Result<ImportOutcome, ArchiveError> {
        // 4. 解包并逐份校验（声明长度 + 实际字节 + SHA-256）
        for (index, media) in manifest.media.iter().enumerate() {
            for (name, bytes, hash) in [
                (media.file.as_str(), media.bytes, media.sha256.as_str()),
                (
                    media.preview.as_str(),
                    media.preview_bytes,
                    media.preview_sha256.as_str(),
                ),
            ] {
                observer.stage(
                    "解包并校验素材",
                    0.1 + 0.6 * (index as f64 + 0.5) / manifest.media.len().max(1) as f64,
                );
                let Some(entry) = package.entry(name) else {
                    return Err(ArchiveError::invalid("作品包缺少素材，或包含未引用的文件"));
                };
                if entry.size != bytes {
                    return Err(ArchiveError::invalid("作品包素材长度与清单不一致"));
                }
                if observer.cancelled() {
                    return Ok(ImportOutcome::Cancelled);
                }
                let target = temporary.join(name);
                let file = File::create(&target)
                    .map_err(|error| ArchiveError::failed("解包素材", error))?;
                let actual = package.stream_entry(name, bytes, file)?;
                if actual.bytes != bytes || actual.sha256 != hash {
                    return Err(ArchiveError::invalid("作品包素材校验失败，文件可能已损坏"));
                }
            }
        }
        if observer.cancelled() {
            return Ok(ImportOutcome::Cancelled);
        }
        // 5. 修复旧内置坐标 + 重建动作/轨道/片段/素材 ID
        let spec = repair_builtin_coordinates(&manifest.spec);
        let spec = remap_spec_ids(&spec);
        observer.stage("导入素材与编排", 0.8);
        let mut files = Vec::with_capacity(manifest.media.len());
        for media in &manifest.media {
            let staged = temporary.join(&media.file);
            files.push(StagedMedia {
                source_id: media.id.clone(),
                name: media.name.clone(),
                path: staged,
            });
        }
        let imported = import_media_and_commit(store, &spec, manifest.source, &files, probe)?;
        observer.stage("导入素材与编排", 1.0);
        Ok(ImportOutcome::Imported {
            source: manifest.source,
            name: spec_name(&imported.spec),
            draft_id: imported.draft_id,
            revision_id: imported.revision_id,
        })
    })();
    let _ = fs::remove_dir_all(&temporary);
    result
}

/// 待导入的素材（临时目录里的文件）。
struct StagedMedia {
    source_id: String,
    name: String,
    path: PathBuf,
}

/// 重建作品/轨道/动作/关联 id（`archive.ts:197-205`）。
pub fn remap_spec_ids(spec: &Value) -> Value {
    let mut next = spec.clone();
    let new_id = new_uuid();
    object_insert(&mut next, "id", Value::from(new_id));
    let mut track_ids: HashMap<String, String> = HashMap::new();
    let tracks = next
        .get("tracks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for track in &tracks {
        if let Some(id) = track.get("id").and_then(Value::as_str) {
            track_ids.entry(id.to_string()).or_insert_with(new_uuid);
        }
    }
    let actions = next
        .get("actions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for action in &actions {
        if let Some(track) = action.get("trackId").and_then(Value::as_str) {
            track_ids.entry(track.to_string()).or_insert_with(new_uuid);
        }
    }
    if next.get("tracks").is_some() {
        let remapped = tracks
            .iter()
            .map(|track| {
                let mut track = track.clone();
                if let Some(id) = track.get("id").and_then(Value::as_str) {
                    if let Some(replacement) = track_ids.get(id) {
                        object_insert(&mut track, "id", Value::from(replacement.clone()));
                    }
                }
                track
            })
            .collect::<Vec<_>>();
        object_insert(&mut next, "tracks", Value::Array(remapped));
    }
    let mut action_ids: HashMap<String, String> = HashMap::new();
    for action in &actions {
        if let Some(id) = action.get("id").and_then(Value::as_str) {
            action_ids.entry(id.to_string()).or_insert_with(new_uuid);
        }
    }
    let mut links = next
        .get("actionLinks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if next.get("actionLinks").is_some() {
        for link in &mut links {
            if let Some(id) = link.get("actionId").and_then(Value::as_str) {
                if let Some(replacement) = action_ids.get(id) {
                    object_insert(link, "actionId", Value::from(replacement.clone()));
                }
            }
        }
        object_insert(&mut next, "actionLinks", Value::Array(links));
    }
    let remapped_actions = actions
        .iter()
        .map(|action| {
            let mut action = action.clone();
            if let Some(id) = action.get("id").and_then(Value::as_str) {
                if let Some(replacement) = action_ids.get(id) {
                    object_insert(&mut action, "id", Value::from(replacement.clone()));
                }
            }
            if let Some(track) = action.get("trackId").and_then(Value::as_str) {
                if let Some(replacement) = track_ids.get(track) {
                    object_insert(&mut action, "trackId", Value::from(replacement.clone()));
                }
            }
            action
        })
        .collect::<Vec<_>>();
    object_insert(&mut next, "actions", Value::Array(remapped_actions));
    next
}

/// 已落库的新素材（对应 `{asset, file}`）。
struct ImportedAsset {
    asset: Value,
    file: String,
}

struct ImportedEvent {
    spec: Value,
    draft_id: String,
    revision_id: Option<String>,
}

/// 探测 + 复制素材 → 事务提交（`importEventFiles`）。
fn import_media_and_commit(
    store: &Store,
    spec: &Value,
    source: PackageSource,
    files: &[StagedMedia],
    probe: &dyn PackageProbe,
) -> Result<ImportedEvent, ArchiveError> {
    let assets_dir = store.root().join("assets");
    fs::create_dir_all(&assets_dir).map_err(|error| ArchiveError::failed("创建素材目录", error))?;
    let mut imported: Vec<ImportedAsset> = Vec::new();
    let mut asset_ids: HashMap<String, String> = HashMap::new();
    let mut created: Vec<PathBuf> = Vec::new();
    let result = (|| -> Result<ImportedEvent, ArchiveError> {
        for media in files {
            let extension = media_extension(&media.path);
            let Some(kind) = AssetKind::from_extension(extension.trim_start_matches('.')) else {
                return Err(ArchiveError::new(
                    "unsupported_media",
                    "支持 PNG、JPG、WebP、MP4、WebM、MOV、WAV、MP3、FLAC、M4A、AAC 和 OGG 素材",
                ));
            };
            let id = new_uuid();
            let file = format!("{id}{extension}");
            let destination = assets_dir.join(&file);
            let temporary = assets_dir.join(format!("{file}.partial"));
            let thumbnail = assets_dir.join(format!("{id}.thumb.png"));
            created.extend([temporary.clone(), destination.clone(), thumbnail.clone()]);
            fs::copy(&media.path, &temporary)
                .map_err(|error| ArchiveError::failed("导入素材", error))?;
            fs::rename(&temporary, &destination)
                .map_err(|error| ArchiveError::failed("导入素材", error))?;
            let info = probe.probe(&destination, kind).map_err(|error| {
                ArchiveError::failed("导入素材", format!("{}：{}", media.name, error.message))
            })?;
            if (kind != AssetKind::Audio && (info.width < 1 || info.height < 1))
                || (kind != AssetKind::Image
                    && !info.duration_ms.is_some_and(|duration| duration > 0))
            {
                return Err(ArchiveError::new("invalid_media", "无法读取媒体尺寸或时长"));
            }
            fs::write(&thumbnail, &info.thumbnail_png)
                .map_err(|error| ArchiveError::failed("写入缩略图", error))?;
            let bytes = fs::metadata(&destination)
                .map_err(|error| ArchiveError::failed("读取素材", error))?
                .len();
            let asset = json!({
                "id": id,
                "name": media.name,
                "kind": kind.as_str(),
                "bytes": bytes,
                "width": info.width,
                "height": info.height,
                "durationMs": info.duration_ms,
                "createdAt": now_iso(),
                "url": asset_url(&id),
                "thumbnail": thumbnail_url(&id),
                "source": "import",
            });
            asset_ids.insert(media.source_id.clone(), id.clone());
            imported.push(ImportedAsset { asset, file });
        }
        // 重建片段/素材 id（`store.ts:178-181`）
        let mut next = spec.clone();
        let explicit_clips = spec
            .get("videoClips")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut clip_ids = HashMap::new();
        for clip in &explicit_clips {
            if let Some(id) = clip.get("id").and_then(Value::as_str) {
                clip_ids.entry(id.to_string()).or_insert_with(new_uuid);
            }
        }
        let mut new_links = next
            .get("actionLinks")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if next.get("actionLinks").is_some() {
            for link in &mut new_links {
                if let Some(id) = link.get("clipId").and_then(Value::as_str) {
                    if let Some(replacement) = clip_ids.get(id) {
                        object_insert(link, "clipId", Value::from(replacement.clone()));
                    }
                }
            }
            object_insert(&mut next, "actionLinks", Value::Array(new_links));
        }
        let remap_asset = |asset: &Value| -> Value {
            asset
                .as_str()
                .and_then(|id| asset_ids.get(id))
                .map(|id| Value::from(id.clone()))
                .unwrap_or(Value::Null)
        };
        if let Some(asset_id) = next.get("assetId").cloned() {
            object_insert(&mut next, "assetId", remap_asset(&asset_id));
        }
        if next.get("videoClips").is_some() {
            let remapped = explicit_clips
                .iter()
                .map(|clip| {
                    let mut clip = clip.clone();
                    if let Some(id) = clip.get("id").and_then(Value::as_str) {
                        if let Some(replacement) = clip_ids.get(id) {
                            object_insert(&mut clip, "id", Value::from(replacement.clone()));
                        }
                    }
                    let asset = clip.get("assetId").cloned().unwrap_or(Value::Null);
                    object_insert(&mut clip, "assetId", remap_asset(&asset));
                    clip
                })
                .collect::<Vec<_>>();
            object_insert(&mut next, "videoClips", Value::Array(remapped));
        }
        if next.get("videoClips").is_some() {
            let first = video_clips(&next)
                .first()
                .and_then(|clip| clip.get("assetId").cloned())
                .filter(|asset| !asset.is_null())
                .unwrap_or(Value::Null);
            object_insert(&mut next, "assetId", first);
        }
        // 校验（published 还要检查素材类型/时长）
        if source == PackageSource::Published {
            validate_event_spec(&next)?;
            for clip in video_clips(&next) {
                let asset_id = clip
                    .get("assetId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let asset = imported
                    .iter()
                    .find(|item| item.asset.get("id").and_then(Value::as_str) == Some(asset_id))
                    .map(|item| item.asset.clone())
                    .ok_or_else(|| ArchiveError::invalid("作品包缺少视频片段引用的素材"))?;
                if asset.get("kind").and_then(Value::as_str) != Some("video") {
                    return Err(ArchiveError::new(
                        CODE_INVALID_MEDIA,
                        "触发壁纸需要视频素材",
                    ));
                }
                let duration = asset
                    .get("durationMs")
                    .and_then(Value::as_u64)
                    .unwrap_or_default();
                let in_ms = clip.get("inMs").and_then(Value::as_u64).unwrap_or_default();
                let clip_duration = clip
                    .get("durationMs")
                    .and_then(Value::as_u64)
                    .unwrap_or_default();
                if in_ms + clip_duration > duration + 100 {
                    return Err(ArchiveError::new(
                        CODE_INVALID_DURATION,
                        "演出时长或视频裁剪范围不能超过源视频时长",
                    ));
                }
            }
        } else {
            validate_draft(&next)?;
        }
        commit_import(store, &next, source, &imported)
    })();
    match result {
        Ok(imported_event) => Ok(imported_event),
        Err(error) => {
            for path in created {
                let _ = fs::remove_file(path);
            }
            Err(error)
        }
    }
}

/// 单个事务写入素材行 + 草稿 +（published）版本 1（`importEvent`）。
fn commit_import(
    store: &Store,
    spec: &Value,
    source: PackageSource,
    media: &[ImportedAsset],
) -> Result<ImportedEvent, ArchiveError> {
    let draft_id = spec_id(spec)
        .ok_or_else(|| ArchiveError::invalid("作品清单缺少 spec.id"))?
        .to_string();
    let connection = Connection::open(store.path())
        .map_err(|error| ArchiveError::failed("打开数据库", error))?;
    connection
        .busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|error| ArchiveError::failed("打开数据库", error))?;
    connection
        .execute_batch("BEGIN IMMEDIATE")
        .map_err(|error| ArchiveError::failed("写入作品", error))?;
    let result = (|| -> Result<ImportedEvent, ArchiveError> {
        let existing: Option<String> = connection
            .query_row("SELECT data FROM drafts WHERE id=?1", [&draft_id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(|error| ArchiveError::failed("读取草稿", error))?;
        if existing.is_some() {
            return Err(ArchiveError::new(CODE_EVENT_EXISTS, "导入作品 ID 已存在"));
        }
        for item in media {
            let json = serde_json::to_string(&item.asset)
                .map_err(|error| ArchiveError::failed("序列化素材", error))?;
            connection
                .execute(
                    "INSERT INTO assets VALUES (?1, ?2, ?3)",
                    rusqlite::params![
                        item.asset
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default(),
                        item.file,
                        json
                    ],
                )
                .map_err(|error| ArchiveError::failed("写入素材", error))?;
        }
        let json = serde_json::to_string(spec)
            .map_err(|error| ArchiveError::failed("序列化作品", error))?;
        connection
            .execute(
                "INSERT OR REPLACE INTO drafts VALUES (?1, ?2, ?3)",
                rusqlite::params![&draft_id, &json, now_iso()],
            )
            .map_err(|error| ArchiveError::failed("写入草稿", error))?;
        let revision_id = if source == PackageSource::Published {
            let revision_id = new_uuid();
            connection
                .execute(
                    "INSERT INTO revisions VALUES (?1, ?2, ?3, ?4, ?5)",
                    rusqlite::params![&revision_id, &draft_id, 1i64, &json, now_iso()],
                )
                .map_err(|error| ArchiveError::failed("写入发布版本", error))?;
            Some(revision_id)
        } else {
            None
        };
        Ok(ImportedEvent {
            spec: spec.clone(),
            draft_id: draft_id.clone(),
            revision_id,
        })
    })();
    match result {
        Ok(outcome) => {
            connection
                .execute_batch("COMMIT")
                .map_err(|error| ArchiveError::failed("提交作品", error))?;
            Ok(outcome)
        }
        Err(error) => {
            let _ = connection.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

// ---------------------------------------------------------------------------
// 小工具
// ---------------------------------------------------------------------------

/// 插入/覆盖一个 JSON 字段。
fn object_insert(value: &mut Value, key: &str, new_value: Value) {
    crate::logic::editing::object_mut(value).insert(key.to_string(), new_value);
}

fn check_keys(
    object: &Map<String, Value>,
    allowed: &[&str],
    what: &str,
) -> Result<(), ArchiveError> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(ArchiveError::invalid(format!("{what}包含未知字段 {key}")));
        }
    }
    Ok(())
}

fn required_uuid(value: Option<&Value>, field: &str) -> Result<String, ArchiveError> {
    let text = value
        .and_then(Value::as_str)
        .filter(|text| is_uuid(text))
        .ok_or_else(|| ArchiveError::invalid(format!("{field} 需为 UUID")))?;
    Ok(text.to_string())
}

fn required_name(value: Option<&Value>) -> Result<String, ArchiveError> {
    let text = value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty() && text.chars().count() <= 255)
        .ok_or_else(|| ArchiveError::invalid("media.name 需为 1–255 个字符"))?;
    Ok(text.to_string())
}

fn required_media_file(value: Option<&Value>, version_one: bool) -> Result<String, ArchiveError> {
    let text = value
        .and_then(Value::as_str)
        .ok_or_else(|| ArchiveError::invalid("media.file 需为字符串"))?;
    let allowed = if version_one {
        let Some(extension) = text.strip_prefix("media.") else {
            return Err(ArchiveError::invalid("media.file 不合法"));
        };
        MEDIA_EXTENSIONS.contains(&extension)
    } else {
        is_allowed_entry_name(text)
            && text.starts_with("media-")
            && !text.starts_with("media-preview")
    };
    if !allowed {
        return Err(ArchiveError::invalid("media.file 不合法"));
    }
    Ok(text.to_string())
}

fn required_preview_file(value: Option<&Value>) -> Result<String, ArchiveError> {
    let text = value
        .and_then(Value::as_str)
        .ok_or_else(|| ArchiveError::invalid("media.preview 需为字符串"))?;
    let valid = text
        .strip_prefix("preview-")
        .and_then(|rest| rest.strip_suffix(".png"))
        .is_some_and(|uuid| uuid.len() == 36 && uuid.bytes().all(is_hex_or_dash));
    if !valid {
        return Err(ArchiveError::invalid("media.preview 不合法"));
    }
    Ok(text.to_string())
}

fn required_bytes(value: Option<&Value>, max: u64) -> Result<u64, ArchiveError> {
    let number = value
        .and_then(crate::logic::editing::int)
        .filter(|number| *number > 0 && (*number as u64) <= max)
        .ok_or_else(|| ArchiveError::invalid("media 字节数不合法"))?;
    Ok(number as u64)
}

fn required_sha256(value: Option<&Value>) -> Result<String, ArchiveError> {
    let text = value
        .and_then(Value::as_str)
        .filter(|text| {
            text.len() == 64
                && text
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
        .ok_or_else(|| ArchiveError::invalid("media.sha256 不合法"))?;
    Ok(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowed_entry_names_match_archive_ts() {
        for name in [
            "manifest.json",
            "preview.png",
            "preview-aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee.png",
            "media.mp4",
            "media.png",
            "media-aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee.webm",
            "media-aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee.flac",
        ] {
            assert!(is_allowed_entry_name(name), "{name}");
        }
        for name in [
            "../ghost.json",
            "/abs.json",
            "media.webp2",
            "media/../../x.png",
            "preview-aa.png",
            "Media.mp4",
            "manifest.json ",
            "media-.mp4",
        ] {
            assert!(!is_allowed_entry_name(name), "{name}");
        }
        assert!(has_unsafe_path("../ghost.json"));
        assert!(!has_unsafe_path(
            "media-aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee.mp4"
        ));
    }

    #[test]
    fn package_name_is_sanitized_like_ts() {
        assert_eq!(package_file_name("人物/拉动:桌面*?"), "人物_拉动_桌面__");
        assert_eq!(package_file_name("作品. . "), "作品");
        assert_eq!(package_file_name(""), "");
        let long = "a".repeat(150);
        assert_eq!(package_file_name(&long).chars().count(), 100);
    }

    #[test]
    fn iso_datetime_accepts_to_iso_string() {
        assert!(is_iso_datetime("2026-11-28T11:00:00.123Z"));
        assert!(is_iso_datetime("2026-11-28T11:00:00Z"));
        assert!(!is_iso_datetime("2026-11-28 11:00:00Z"));
        assert!(!is_iso_datetime("2026-11-28T11:00:00+08:00"));
        assert!(!is_iso_datetime(""));
    }

    #[test]
    fn manifest_round_trips_v1_and_v2() {
        let spec = json!({
            "id": "11111111-2222-4333-8444-555555555555",
            "name": "测试",
            "assetId": "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
            "durationMs": 8000,
            "actions": [],
            "fit": "cover",
            "muted": true
        });
        let media = PackageMedia {
            id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".into(),
            name: "视频.mp4".into(),
            file: "media.mp4".into(),
            preview: "preview.png".into(),
            bytes: 10,
            sha256: "0".repeat(64),
            preview_bytes: 5,
            preview_sha256: "1".repeat(64),
        };
        let manifest = PackageManifest::new(
            1,
            PackageSource::Draft,
            spec.clone(),
            vec![media.clone()],
            "0.1.2",
            "2026-11-28T11:00:00.000Z",
        );
        let parsed = PackageManifest::from_json(&manifest.to_json()).unwrap();
        assert_eq!(parsed, manifest);
        assert_eq!(
            parsed.expected_entries(),
            vec!["manifest.json", "media.mp4", "preview.png"]
        );

        // v2：文件名带素材 id，媒体数组。
        let v2_media = PackageMedia {
            file: format!("media-{}.mp4", media.id),
            preview: format!("preview-{}.png", media.id),
            ..media
        };
        let spec_v2 = {
            let mut spec = spec;
            spec["assetId"] = Value::Null;
            spec["videoClips"] = json!([{ "id": "bbbbbbbb-bbbb-4ccc-8ddd-eeeeeeeeeeee", "assetId": "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee", "atMs": 0, "inMs": 0, "durationMs": 8000 }]);
            spec
        };
        let manifest = PackageManifest::new(
            2,
            PackageSource::Published,
            spec_v2,
            vec![v2_media],
            "0.1.2",
            "2026-11-28T11:00:00.000Z",
        );
        let parsed = PackageManifest::from_json(&manifest.to_json()).unwrap();
        assert_eq!(parsed, manifest);
    }

    #[test]
    fn manifest_rejects_wrong_format_version_and_refs() {
        let spec = json!({
            "id": "11111111-2222-4333-8444-555555555555",
            "name": "测试",
            "assetId": null,
            "durationMs": 8000,
            "actions": [],
            "fit": "cover",
            "muted": true
        });
        let base = json!({
            "format": "toodesktop-event", "version": 2, "appVersion": "0.1.2",
            "exportedAt": "2026-11-28T11:00:00.000Z", "source": "draft",
            "spec": spec, "media": []
        });
        assert!(PackageManifest::from_json(&base).is_ok());
        let mut wrong_format = base.clone();
        wrong_format["format"] = json!("other");
        assert_eq!(
            PackageManifest::from_json(&wrong_format)
                .unwrap_err()
                .message,
            "请选择从 TooDesktop 导出的作品 ZIP"
        );
        let mut wrong_version = base.clone();
        wrong_version["version"] = json!(99);
        assert_eq!(
            PackageManifest::from_json(&wrong_version)
                .unwrap_err()
                .message,
            "作品包格式版本不受支持，请更新 TooDesktop"
        );
        // 素材引用与 spec 不一致。
        let mut missing_ref = base.clone();
        missing_ref["media"] = json!([{
            "id": "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee", "name": "a.mp4",
            "file": "media-aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee.mp4",
            "preview": "preview-aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee.png",
            "bytes": 1, "sha256": "0".repeat(64), "previewBytes": 1, "previewSha256": "1".repeat(64)
        }]);
        assert!(PackageManifest::from_json(&missing_ref).is_err());
        // v1：assetId 为 null 但带 media → 引用不完整。
        let mut v1 = base.clone();
        v1["version"] = json!(1);
        v1["media"] = json!({
            "id": "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee", "name": "a.mp4", "file": "media.mp4",
            "bytes": 1, "sha256": "0".repeat(64), "previewBytes": 1, "previewSha256": "1".repeat(64)
        });
        assert_eq!(
            PackageManifest::from_json(&v1).unwrap_err().message,
            "作品清单中的编排或素材信息无效"
        );
    }

    #[test]
    fn remap_rebuilds_all_ids_and_keeps_references() {
        let spec = json!({
            "id": "11111111-2222-4333-8444-555555555555",
            "name": "测试",
            "assetId": null,
            "durationMs": 8000,
            "actions": [
                { "id": "66666666-7777-4888-8999-aaaaaaaaaaaa", "kind": "hide-icons", "atMs": 0, "trackId": "track-a" }
            ],
            "tracks": [{ "id": "track-a", "group": "icons", "name": "图标 1", "locked": false }],
            "actionLinks": [{ "actionId": "66666666-7777-4888-8999-aaaaaaaaaaaa", "clipId": "bbbbbbbb-bbbb-4ccc-8ddd-eeeeeeeeeeee", "sourceMs": 10 }],
            "fit": "cover",
            "muted": true
        });
        let remapped = remap_spec_ids(&spec);
        assert_ne!(remapped["id"], spec["id"]);
        assert_ne!(remapped["actions"][0]["id"], spec["actions"][0]["id"]);
        assert_ne!(remapped["tracks"][0]["id"], spec["tracks"][0]["id"]);
        assert_eq!(
            remapped["actions"][0]["trackId"],
            remapped["tracks"][0]["id"]
        );
        assert_eq!(
            remapped["actionLinks"][0]["actionId"],
            remapped["actions"][0]["id"]
        );
        assert_eq!(
            remapped["actionLinks"][0]["clipId"],
            spec["actionLinks"][0]["clipId"]
        );
    }
}

