//! 素材层（P3）：导入 / 探测 / 缩略图 / 删除 / 使用情况 + `too-asset` 字节服务。
//!
//! 规范来源：
//! - `packages/core/store.ts:79-148`：删除影响面、`assetPath`、`importFile`
//!   （复制到 `<id><ext>.partial` → 改名 → 探测 → 写 `<id>.thumb.png` → 落库）；
//! - `apps/desktop/main/index.ts:224-241,293-311,337-363`：图片/视频探测、缩略图尺寸、
//!   `too-asset` 协议与 Range、导入失败逐文件文案；
//! - `packages/contracts/index.ts:90,248-253`：`Asset` 字段、`assets.import/usage/delete` 命令。
//!
//! # 与 Electron 的兼容
//!
//! - 文件名仍是 `UUID 标识<ext>`、缩略图仍是 `UUID 标识.thumb.png`（没有改到 `assets/.thumbs`），
//!   旧 Electron 版可以直接读取 Rust 导入的素材，反之亦然；
//! - 素材行 JSON 的字段与对象字面量顺序与 TS `store.ts:140` 一致；
//! - 删除被占用素材的拒绝文案与 `store.ts:95-99` **逐字相同**；
//! - 删除时与 TS 一样先清理桌面状态引用，再删行，最后 `force` 删除文件/缩略图。
//!
//! # P3 边界
//!
//! - 图片支持 PNG/JPG/WebP（`storedPictureExtensions`）；音频导入尚未实现
//!   （已有音频素材行仍可读/删除）；GIF/BMP/AVIF/ICO/TIFF/HEIC 的转 PNG 属后续。
//! - 视频探测/缩略图直接复用 `logic::media`（ffmpeg），未重造解码器。
//! - 删除时的「角色正在使用」检查属 P6 角色域，本层没有角色目录。
//!
//! 默认 `cargo test` 不启动子进程：图片用例用 `image` crate 现造 PNG；
//! 视频/SMB 用例在 `tests/assets_*.rs` 中统一 `#[ignore]`。

mod probe;
mod range;

pub use probe::{
    probe, probe_image, probe_video, ProbeInfo, IMAGE_THUMBNAIL_WIDTH, MAX_IMAGE_PIXELS,
    MSG_IMAGE_DECODE, MSG_IMAGE_TOO_LARGE, MSG_INVALID_METADATA, MSG_MEDIA_UNAVAILABLE,
    MSG_VIDEO_DECODE, VIDEO_THUMBNAIL_BOX,
};
pub use range::{
    asset_url, content_type, decide_range, parse_too_asset_url, read_file, read_file_range,
    thumbnail_url, AssetResponse, ByteRange, LocalAsset, RangeDecision, TooAssetServer,
    TooAssetTarget, ACCEPT_RANGES, ACCESS_CONTROL_ALLOW_ORIGIN, CACHE_CONTROL, TOO_ASSET_HOST,
    TOO_ASSET_SCHEME,
};

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::logic::store::contracts::{is_uuid, now_iso, AssetUsage, ItemKind};
use crate::logic::store::{
    Store, StoreError, CODE_ASSET_MISSING, CODE_INVALID_MEDIA, MSG_ASSET_MISSING,
};

/// 单个素材大小上限（`store.ts:129`：8 GiB）。
pub const MAX_ASSET_BYTES: u64 = 8 * 1024 * 1024 * 1024;
/// 扩展名不支持（`unsupported_media`）。
pub const CODE_UNSUPPORTED_MEDIA: &str = "unsupported_media";
/// 素材正在演出/桌面播放中使用（`asset_in_use`）。
pub const CODE_ASSET_IN_USE: &str = "asset_in_use";
/// 内置素材不可删除（`builtin_asset`）。
pub const CODE_BUILTIN_ASSET: &str = "builtin_asset";
/// 多文件导入全部失败（`import_failed`，`index.ts:361`）。
pub const CODE_IMPORT_FAILED: &str = "import_failed";
/// 媒体运行时（ffmpeg/ffprobe）不可用。
pub const CODE_MEDIA_UNAVAILABLE: &str = "media_unavailable";

/// `store.ts:127` 的文案；P3 只支持图片与视频（音频导入留待后续）。
pub const MSG_UNSUPPORTED_MEDIA: &str = "支持 PNG、JPG、WebP、MP4、WebM、MOV 素材";
/// 空文件/超过 8 GB（`store.ts:129` 逐字）。
pub const MSG_EMPTY_OR_TOO_LARGE: &str = "素材为空或超过 8 GB";
/// 内置内容不可删除（`store.ts:95` 逐字）。
pub const MSG_BUILTIN_ASSET: &str = "内置内容不能删除";
/// 正在桌面播放（`store.ts:99` 逐字）。
pub const MSG_ASSET_PLAYING: &str = "这个视频正在桌面上播放，先换一个再删除";
/// 桌面状态/文件写入失败。
const CODE_IO_ERROR: &str = "io_error";

/// 素材种类（`contracts/index.ts:90` 的 `Asset['kind']`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetKind {
    /// 图片。
    Image,
    /// 视频。
    Video,
    /// 音频（P3 只读旧数据，不导入新文件）。
    Audio,
}

impl AssetKind {
    /// 小写名字（与 JSON 一致）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
        }
    }

    /// 已存储素材的扩展名 → 种类（含音频，用于读取旧库）。
    pub fn from_extension(extension: &str) -> Option<Self> {
        match extension.to_ascii_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "webp" => Some(Self::Image),
            "mp4" | "webm" | "mov" => Some(Self::Video),
            "wav" | "mp3" | "flac" | "m4a" | "aac" | "ogg" => Some(Self::Audio),
            _ => None,
        }
    }

    /// P3 可导入的扩展名（图片/视频；音频暂不导入）。
    pub fn from_import_extension(extension: &str) -> Option<Self> {
        match Self::from_extension(extension) {
            Some(Self::Image) => Some(Self::Image),
            Some(Self::Video) => Some(Self::Video),
            _ => None,
        }
    }
}

/// 素材来源（`Asset['source']`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetSource {
    /// 用户导入。
    #[default]
    Import,
    /// 内置样例。
    Sample,
    /// AI 生成。
    Generated,
}

/// 交互屏使用的可播放素材视图（壁纸库 / 衣橱）。
///
/// 只保留命中、文案与状态判断需要的字段，避免把整份 [`Asset`]（含 URL/派生信息）
/// 复制进每帧的 Skia 快照。由 [`MediaItem::from_asset`] 从 [`Asset`] 转换。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaItem {
    /// 素材 id（v4 UUID）。
    pub id: String,
    /// 展示名。
    pub name: String,
    /// 图片或视频（音频被过滤）。
    pub kind: MediaKind,
    /// 原始宽度。
    pub width: u32,
    /// 原始高度。
    pub height: u32,
}

/// 交互屏可播放的素材种类（音频不在两屏的可应用范围内）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    /// 静态图片。
    Image,
    /// 动态视频。
    Video,
}

impl MediaKind {
    /// 与 `Asset.kind` 相同的英文键（诊断/日志用）。
    pub fn as_str(self) -> &'static str {
        match self {
            MediaKind::Image => "image",
            MediaKind::Video => "video",
        }
    }

    /// 中文类型角标（壁纸库/衣橱的屏上文案）。
    pub fn label(self) -> &'static str {
        match self {
            MediaKind::Image => "静态壁纸",
            MediaKind::Video => "动态壁纸",
        }
    }
}

impl MediaItem {
    /// 从素材转换；音频或未知类型返回 `None`。
    pub fn from_asset(asset: &Asset) -> Option<Self> {
        let kind = match asset.kind {
            AssetKind::Image => MediaKind::Image,
            AssetKind::Video => MediaKind::Video,
            AssetKind::Audio => return None,
        };
        Some(Self {
            id: asset.id.clone(),
            name: asset.name.clone(),
            kind,
            width: asset.width,
            height: asset.height,
        })
    }
}

/// 素材（`contracts/index.ts:90`；字段顺序与 `store.ts:140` 的对象字面量一致）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    /// 素材 id（v4 UUID）。
    pub id: String,
    /// 展示名（导入时为源文件名）。
    pub name: String,
    /// 种类。
    pub kind: AssetKind,
    /// 文件字节数。
    pub bytes: u64,
    /// 原始宽度。
    pub width: u32,
    /// 原始高度。
    pub height: u32,
    /// 时长（图片为 `null`）。
    pub duration_ms: Option<u64>,
    /// 创建时间（`Date.toISOString()` 等价）。
    pub created_at: String,
    /// 播放 URL（`too-asset://media/<id>`）。
    pub url: String,
    /// 缩略图 URL。
    pub thumbnail: String,
    /// 来源。
    pub source: AssetSource,
    /// 派生信息（P5 媒体编辑写入；P3 导入没有该字段）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derivation: Option<Value>,
}

impl Asset {
    /// 由导入信息构造素材对象（`store.ts:140`）。
    fn imported(
        id: &str,
        name: String,
        kind: AssetKind,
        bytes: u64,
        info: &ProbeInfo,
        source: AssetSource,
        derivation: Option<Value>,
    ) -> Self {
        Self {
            id: id.to_string(),
            name,
            kind,
            bytes,
            width: info.width,
            height: info.height,
            duration_ms: info.duration_ms,
            created_at: now_iso(),
            url: asset_url(id),
            thumbnail: thumbnail_url(id),
            source,
            derivation,
        }
    }
}

/// 导入选项（派生素材/AI 生成会用到；P3 默认只导入）。
#[derive(Clone, Debug, Default)]
pub struct ImportOptions {
    /// 来源（默认 `import`）。
    pub source: AssetSource,
    /// 覆盖展示名（默认源文件名）。
    pub name: Option<String>,
    /// 派生信息（P5）。
    pub derivation: Option<Value>,
}

impl ImportOptions {
    /// 指定来源。
    pub fn with_source(mut self, source: AssetSource) -> Self {
        self.source = source;
        self
    }

    /// 指定展示名。
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }
}

/// 素材服务：绑定一个 [`Store`]，负责文件与 `assets` 表的一致性。
pub struct AssetService<'a> {
    store: &'a Store,
}

impl<'a> AssetService<'a> {
    /// 绑定 Store。
    pub fn new(store: &'a Store) -> Self {
        Self { store }
    }

    /// 当前 Store。
    pub fn store(&self) -> &'a Store {
        self.store
    }

    /// 导入一个文件（复制 → 改名 → 探测 → 缩略图 → 落库；失败时清理半成品）。
    pub fn import_file(&self, path: impl AsRef<Path>) -> Result<Asset, StoreError> {
        self.import(path.as_ref(), &ImportOptions::default())
    }

    /// 带选项导入（`source`/`name`/`derivation`）。
    pub fn import(&self, path: &Path, options: &ImportOptions) -> Result<Asset, StoreError> {
        let extension = source_extension(path).ok_or_else(unsupported_media)?;
        let kind = AssetKind::from_import_extension(&extension).ok_or_else(unsupported_media)?;
        let metadata = fs::metadata(path).map_err(|error| {
            StoreError::new(CODE_IO_ERROR, format!("无法读取素材文件：{error}"))
        })?;
        if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_ASSET_BYTES {
            return Err(StoreError::new(CODE_INVALID_MEDIA, MSG_EMPTY_OR_TOO_LARGE));
        }
        let name = match &options.name {
            Some(name) => name.clone(),
            None => source_name(path),
        };

        let assets_dir = self.store.root().join("assets");
        fs::create_dir_all(&assets_dir).map_err(|error| {
            StoreError::new(CODE_IO_ERROR, format!("无法创建素材目录：{error}"))
        })?;
        let (id, file, destination, temporary, thumbnail) =
            allocate_destination(&assets_dir, &extension)?;

        // 与 TS 的 catch 一致：任何一步失败都删除 `<id><ext>.partial`、成品与缩略图。
        let mut guard = ImportGuard::new(temporary, destination, thumbnail);
        guard.temporary_exists = true;
        fs::copy(path, &guard.temporary)
            .map_err(|error| StoreError::new(CODE_IO_ERROR, format!("无法复制素材：{error}")))?;
        fs::rename(&guard.temporary, &guard.destination)
            .map_err(|error| StoreError::new(CODE_IO_ERROR, format!("无法改名素材：{error}")))?;
        guard.temporary_exists = false;
        guard.destination_exists = true;

        let info = probe::probe(&guard.destination, kind)?;
        guard.thumbnail_exists = true;
        fs::write(&guard.thumbnail, &info.thumbnail_png)
            .map_err(|error| StoreError::new(CODE_IO_ERROR, format!("无法写入缩略图：{error}")))?;

        let asset = Asset::imported(
            &id,
            name,
            kind,
            metadata.len(),
            &info,
            options.source,
            options.derivation.clone(),
        );
        let data = serde_json::to_value(&asset).map_err(StoreError::invalid_data)?;
        self.store.insert_asset(&id, &file, &data)?;
        guard.keep = true;
        Ok(asset)
    }

    /// 多文件导入（与 `index.ts:341-363` 同语义：逐文件收集错误，
    /// 全部失败才返回 `import_failed`；部分成功返回成功的素材）。
    pub fn import_files(&self, paths: &[String]) -> Result<Vec<Asset>, StoreError> {
        let mut imported = Vec::new();
        let mut errors = Vec::new();
        for path in paths {
            let target = Path::new(path);
            let name = source_name(target);
            if !target.exists() {
                errors.push(format!("{name}：找不到这个文件"));
                continue;
            }
            let extension = source_extension(target);
            let Some(kind) = extension
                .as_deref()
                .and_then(AssetKind::from_import_extension)
            else {
                errors.push(format!("{name}：不是支持的图片或视频格式"));
                continue;
            };
            match self.import_file(target) {
                Ok(asset) => imported.push(asset),
                Err(error) => errors.push(per_file_error(&name, kind, &error)),
            }
        }
        if imported.is_empty() && !errors.is_empty() {
            return Err(StoreError::new(CODE_IMPORT_FAILED, errors.join("\n")));
        }
        Ok(imported)
    }

    /// 全部素材（过滤已退役内容；旧库里的音频素材也能读出）。
    pub fn assets(&self) -> Result<Vec<Asset>, StoreError> {
        self.store
            .assets(false)?
            .into_iter()
            .map(|value| serde_json::from_value(value).map_err(StoreError::invalid_data))
            .collect()
    }

    /// 单个素材（行 + 文件都必须存在，`store.ts:74-78`）。
    pub fn asset(&self, id: &str) -> Result<Asset, StoreError> {
        serde_json::from_value(self.store.asset(id)?).map_err(StoreError::invalid_data)
    }

    /// 素材使用面（`assets.usage`，`store.ts:79-87`）。
    pub fn usage(&self, id: &str) -> Result<AssetUsage, StoreError> {
        self.store.asset_usage(id)
    }

    /// 缩略图文件路径。
    pub fn thumbnail_path(&self, id: &str) -> Result<PathBuf, StoreError> {
        self.store.thumbnail_path(id)
    }

    /// 读缩略图字节。
    pub fn thumbnail(&self, id: &str) -> Result<Vec<u8>, StoreError> {
        let path = self.store.thumbnail_path(id)?;
        fs::read(&path).map_err(|_| StoreError::new(CODE_ASSET_MISSING, MSG_ASSET_MISSING))
    }

    /// 删除素材（`store.ts:93-115`）：
    ///
    /// 1. 内置内容拒绝；
    /// 2. 正在演出（已发布或草稿）→ 拒绝；
    /// 3. 正在桌面播放 → 拒绝；
    /// 4. 从两套桌面的列表/当前项/旧 settings/角色素材/内容归属里移除；
    /// 5. 提交桌面状态 → 删 `assets` 行 → `force` 删文件与缩略图。
    pub fn delete(&self, id: &str) -> Result<(), StoreError> {
        let raw = self.store.asset(id)?;
        if raw.get("source").and_then(Value::as_str) == Some("sample") {
            return Err(StoreError::new(CODE_BUILTIN_ASSET, MSG_BUILTIN_ASSET));
        }
        let usage = self.store.asset_usage(id)?;
        if let Some(event) = usage.events.first().or_else(|| usage.drafts.first()) {
            return Err(StoreError::new(CODE_ASSET_IN_USE, in_event_message(event)));
        }
        if usage.playing {
            return Err(StoreError::new(CODE_ASSET_IN_USE, MSG_ASSET_PLAYING));
        }

        let mut state = self.store.desktop_state()?;
        for profile in [&mut state.profiles.wallpaper, &mut state.profiles.tuling] {
            for playlist in &mut profile.playlists {
                playlist
                    .items
                    .retain(|item| !(item.kind == ItemKind::Asset && item.id == id));
            }
            if profile
                .current
                .as_ref()
                .is_some_and(|item| item.kind == ItemKind::Asset && item.id == id)
            {
                profile.current = None;
            }
            if profile.settings.wallpaper_id.as_deref() == Some(id) {
                profile.settings.wallpaper_id = None;
            }
            profile.settings.rotation_ids.retain(|value| value != id);
            profile
                .settings
                .wallpaper_assignments
                .retain(|assignment| assignment.asset_id != id);
        }
        state.character_asset_ids.retain(|value| value != id);
        state.outfit_assignments.retain(|assignment| {
            !(assignment.item.kind == ItemKind::Asset && assignment.item.id == id)
        });
        // 与 TS 一样先保存桌面状态（会一并写 meta.settings），再删行。
        self.store.save_desktop_state(&state)?;
        let file = self.store.asset_path(id)?;
        let thumbnail = self.store.thumbnail_path(id)?;
        self.store.delete_asset_row(id)?;
        let _ = fs::remove_file(&file);
        let _ = fs::remove_file(&thumbnail);
        Ok(())
    }
}

/// 导入半成品清理（RAII）：成功时 `keep = true` 跳过。
struct ImportGuard {
    temporary: PathBuf,
    destination: PathBuf,
    thumbnail: PathBuf,
    temporary_exists: bool,
    destination_exists: bool,
    thumbnail_exists: bool,
    keep: bool,
}

impl ImportGuard {
    fn new(temporary: PathBuf, destination: PathBuf, thumbnail: PathBuf) -> Self {
        Self {
            temporary,
            destination,
            thumbnail,
            temporary_exists: false,
            destination_exists: false,
            thumbnail_exists: false,
            keep: false,
        }
    }
}

impl Drop for ImportGuard {
    fn drop(&mut self) {
        if self.keep {
            return;
        }
        if self.temporary_exists {
            let _ = fs::remove_file(&self.temporary);
        }
        if self.destination_exists {
            let _ = fs::remove_file(&self.destination);
        }
        if self.thumbnail_exists {
            let _ = fs::remove_file(&self.thumbnail);
        }
    }
}

fn source_extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase)
}

fn source_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "素材".to_string())
}

fn unsupported_media() -> StoreError {
    StoreError::new(CODE_UNSUPPORTED_MEDIA, MSG_UNSUPPORTED_MEDIA)
}

/// 与 `store.ts:98` 逐字相同。
fn in_event_message(event: &str) -> String {
    format!("这个视频正用在演出“{event}”里，请先在演出工作室换掉视频或删除那场演出")
}

fn per_file_error(name: &str, kind: AssetKind, error: &StoreError) -> String {
    match kind {
        AssetKind::Image => {
            if error.message == MSG_IMAGE_TOO_LARGE {
                format!("{name}：{MSG_IMAGE_TOO_LARGE}")
            } else {
                format!("{name}：{MSG_IMAGE_DECODE}")
            }
        }
        AssetKind::Video => {
            if error.code == CODE_MEDIA_UNAVAILABLE {
                format!("{name}：{MSG_MEDIA_UNAVAILABLE}")
            } else {
                format!("{name}：{MSG_VIDEO_DECODE}")
            }
        }
        AssetKind::Audio => format!("{name}：{}", error.message),
    }
}

fn allocate_destination(
    assets_dir: &Path,
    extension: &str,
) -> Result<(String, String, PathBuf, PathBuf, PathBuf), StoreError> {
    allocate_destination_with(assets_dir, extension, || {
        crate::logic::store::contracts::new_uuid()
    })
}

/// 分配不冲突的目标文件名：`UUID 标识<ext>`、`UUID 标识<ext>.partial`、`UUID 标识.thumb.png`
/// 任意一个已存在就换一个 id（v4 UUID 碰撞理论上不会发生，这里只是把冲突处理写死）。
fn allocate_destination_with(
    assets_dir: &Path,
    extension: &str,
    mut next_id: impl FnMut() -> String,
) -> Result<(String, String, PathBuf, PathBuf, PathBuf), StoreError> {
    for _ in 0..64 {
        let id = next_id();
        if !is_uuid(&id) {
            return Err(StoreError::new(CODE_IO_ERROR, "素材 id 生成失败"));
        }
        let file = format!("{id}.{extension}");
        let destination = assets_dir.join(&file);
        let temporary = with_suffix(&destination, ".partial");
        let thumbnail = assets_dir.join(format!("{id}.thumb.png"));
        if !destination.exists() && !temporary.exists() && !thumbnail.exists() {
            return Ok((id, file, destination, temporary, thumbnail));
        }
    }
    Err(StoreError::new(
        CODE_IO_ERROR,
        "无法分配素材文件名，请稍后重试",
    ))
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::media::MediaProbe;
    use crate::logic::store::contracts::{DesktopItem, OutfitAssignment, WallpaperAssignment};
    use crate::logic::store::{StoreOptions, DESKTOP_STATE_KEY, PRIMARY_DB_FILE};
    use rusqlite::{params, Connection};
    use serde_json::json;
    use std::io::Cursor;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    const IMAGE_ID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    const SECOND_ID: &str = "bbbbbbbb-cccc-4ddd-8eee-ffffffffffff";
    const VIDEO_ID: &str = "123e4567-e89b-42d3-a456-426614174000";

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "assets-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn png_bytes(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba([(x % 256) as u8, (y % 256) as u8, 0x80, 0xff])
        });
        let mut cursor = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        cursor.into_inner()
    }

    fn write_png(path: &Path, width: u32, height: u32) -> Vec<u8> {
        let bytes = png_bytes(width, height);
        std::fs::write(path, &bytes).unwrap();
        bytes
    }

    fn open_store(root: &Path) -> Store {
        Store::open_with(root, StoreOptions::primary()).unwrap()
    }

    fn seed_asset(
        store: &Store,
        id: &str,
        file: &str,
        kind: &str,
        source: &str,
        duration_ms: Option<u64>,
    ) {
        std::fs::write(store.root().join("assets").join(file), b"seeded-media").unwrap();
        let asset = json!({
            "id": id,
            "name": file,
            "kind": kind,
            "bytes": 12,
            "width": if kind == "audio" { 0 } else { 640 },
            "height": if kind == "audio" { 0 } else { 480 },
            "durationMs": duration_ms,
            "createdAt": "2026-11-28T10:00:00.000Z",
            "url": asset_url(id),
            "thumbnail": thumbnail_url(id),
            "source": source
        });
        store.insert_asset(id, file, &asset).unwrap();
    }

    fn event_spec(asset_id: &str) -> Value {
        json!({
            "id": "cccccccc-dddd-4eee-8fff-aaaaaaaaaaaa",
            "name": "测试演出",
            "assetId": asset_id,
            "durationMs": 3000,
            "actions": [],
            "fit": "cover",
            "muted": true
        })
    }

    #[test]
    fn imports_png_with_ts_asset_fields_and_thumbnail() {
        let root = temp_dir("import");
        let source = root.join("源图片 800x600.png");
        let source_bytes = write_png(&source, 800, 600);
        let store = open_store(&root);
        let service = AssetService::new(&store);
        let asset = service.import_file(&source).unwrap();

        assert!(is_uuid(&asset.id));
        assert_eq!(asset.name, "源图片 800x600.png");
        assert_eq!(asset.kind, AssetKind::Image);
        assert_eq!(asset.bytes, source_bytes.len() as u64);
        assert_eq!((asset.width, asset.height), (800, 600));
        assert_eq!(asset.duration_ms, None);
        assert_eq!(asset.source, AssetSource::Import);
        assert_eq!(asset.url, asset_url(&asset.id));
        assert_eq!(asset.thumbnail, thumbnail_url(&asset.id));
        assert!(asset.created_at.ends_with('Z'));
        assert!(asset.derivation.is_none());

        let media = store
            .root()
            .join("assets")
            .join(format!("{}.png", asset.id));
        assert_eq!(std::fs::read(&media).unwrap(), source_bytes);
        assert_eq!(std::fs::read(&source).unwrap(), source_bytes, "源文件不动");

        let thumbnail = store
            .root()
            .join("assets")
            .join(format!("{}.thumb.png", asset.id));
        let image = image::open(&thumbnail).unwrap();
        assert_eq!((image.width(), image.height()), (640, 480));

        // 落库 JSON 的字段集合与 TS 一致（导入没有 derivation）。
        let stored = service.assets().unwrap();
        assert_eq!(stored.len(), 1);
        let value = serde_json::to_value(&stored[0]).unwrap();
        let mut keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec![
                "bytes",
                "createdAt",
                "durationMs",
                "height",
                "id",
                "kind",
                "name",
                "source",
                "thumbnail",
                "url",
                "width"
            ]
        );
        assert_eq!(value["durationMs"], Value::Null);
        assert_eq!(value["source"], "import");
        assert_eq!(value["name"], "源图片 800x600.png");

        // 没有留下 `.partial`。
        let leftovers: Vec<_> = std::fs::read_dir(store.root().join("assets"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".partial"))
            .collect();
        assert!(leftovers.is_empty(), "不应留下半成品");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn imports_jpeg_and_generates_png_thumbnail() {
        let root = temp_dir("jpeg");
        let source = root.join("photo.JPG");
        let image = image::RgbImage::from_fn(320, 200, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 0x20])
        });
        let mut cursor = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut cursor, image::ImageFormat::Jpeg)
            .unwrap();
        std::fs::write(&source, cursor.into_inner()).unwrap();
        let store = open_store(&root);
        let service = AssetService::new(&store);
        let asset = service.import_file(&source).unwrap();
        assert_eq!(asset.kind, AssetKind::Image);
        assert!(store
            .root()
            .join("assets")
            .join(format!("{}.jpg", asset.id))
            .exists());
        let thumbnail = image::open(
            store
                .root()
                .join("assets")
                .join(format!("{}.thumb.png", asset.id)),
        )
        .unwrap();
        assert_eq!((thumbnail.width(), thumbnail.height()), (640, 400));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn rejects_unsupported_empty_oversize_and_corrupt_files_without_leftovers() {
        let root = temp_dir("rejects");
        let store = open_store(&root);
        let service = AssetService::new(&store);

        let text = root.join("note.txt");
        std::fs::write(&text, b"hello").unwrap();
        let error = service.import_file(&text).unwrap_err();
        assert_eq!(error.code, CODE_UNSUPPORTED_MEDIA);

        let empty = root.join("empty.png");
        std::fs::write(&empty, b"").unwrap();
        let error = service.import_file(&empty).unwrap_err();
        assert_eq!(error.code, CODE_INVALID_MEDIA);
        assert_eq!(error.message, MSG_EMPTY_OR_TOO_LARGE);

        let oversize = root.join("huge.png");
        let file = std::fs::File::create(&oversize).unwrap();
        // 稀疏化：8 GB 的逻辑长度，实际几乎不占磁盘（否则测试会写满 CI runner）。
        crate::logic::sparse_len(&file, MAX_ASSET_BYTES + 1).unwrap();
        drop(file);
        let error = service.import_file(&oversize).unwrap_err();
        assert_eq!(error.code, CODE_INVALID_MEDIA);
        assert_eq!(error.message, MSG_EMPTY_OR_TOO_LARGE);

        let corrupt = root.join("broken.png");
        std::fs::write(&corrupt, b"definitely not a png").unwrap();
        let error = service.import_file(&corrupt).unwrap_err();
        assert_eq!(error.code, CODE_INVALID_MEDIA);
        assert_eq!(error.message, MSG_INVALID_METADATA);

        let entries: Vec<_> = std::fs::read_dir(store.root().join("assets"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(entries.is_empty(), "失败导入不应留下文件：{entries:?}");
        assert!(service.assets().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn name_conflicts_allocate_a_new_id_without_touching_existing_file() {
        let root = temp_dir("conflict");
        let assets = root.join("assets");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::write(assets.join(format!("{IMAGE_ID}.png")), b"keep-me").unwrap();
        let ids = [IMAGE_ID.to_string(), SECOND_ID.to_string()];
        let mut index = 0;
        let (id, file, destination, temporary, thumbnail) =
            allocate_destination_with(&assets, "png", || {
                let id = ids[index].clone();
                index += 1;
                id
            })
            .unwrap();
        assert_eq!(id, SECOND_ID);
        assert_eq!(file, format!("{SECOND_ID}.png"));
        assert_eq!(destination, assets.join(&file));
        assert!(temporary.ends_with(format!("{SECOND_ID}.png.partial")));
        assert_eq!(thumbnail, assets.join(format!("{SECOND_ID}.thumb.png")));
        assert_eq!(
            std::fs::read(assets.join(format!("{IMAGE_ID}.png"))).unwrap(),
            b"keep-me"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn imports_multiple_files_and_reports_partial_errors_like_electron() {
        let root = temp_dir("multi");
        let store = open_store(&root);
        let service = AssetService::new(&store);
        let good = root.join("good.png");
        write_png(&good, 64, 48);
        let missing = root.join("missing.png");
        let text = root.join("note.txt");
        std::fs::write(&text, b"x").unwrap();
        let paths = vec![
            good.to_string_lossy().into_owned(),
            missing.to_string_lossy().into_owned(),
            text.to_string_lossy().into_owned(),
        ];
        let imported = service.import_files(&paths).unwrap();
        assert_eq!(imported.len(), 1, "部分成功返回成功项");
        assert!(service.assets().unwrap().len() == 1);

        let all_bad = vec![
            missing.to_string_lossy().into_owned(),
            text.to_string_lossy().into_owned(),
        ];
        let error = service.import_files(&all_bad).unwrap_err();
        assert_eq!(error.code, CODE_IMPORT_FAILED);
        assert!(error.message.contains("missing.png：找不到这个文件"));
        assert!(error.message.contains("note.txt：不是支持的图片或视频格式"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn delete_refuses_builtin_event_and_playing_assets_with_ts_text() {
        let root = temp_dir("delete-refuse");
        let store = open_store(&root);
        let service = AssetService::new(&store);

        seed_asset(&store, IMAGE_ID, "sample.png", "image", "sample", None);
        let error = service.delete(IMAGE_ID).unwrap_err();
        assert_eq!(error.code, CODE_BUILTIN_ASSET);
        assert_eq!(error.message, MSG_BUILTIN_ASSET);

        seed_asset(&store, VIDEO_ID, "event.mp4", "video", "import", Some(5000));
        let spec = event_spec(VIDEO_ID);
        store.save_draft(&spec).unwrap();
        store.publish(&spec).unwrap();
        let error = service.delete(VIDEO_ID).unwrap_err();
        assert_eq!(error.code, CODE_ASSET_IN_USE);
        assert_eq!(
            error.message,
            "这个视频正用在演出“测试演出”里，请先在演出工作室换掉视频或删除那场演出"
        );

        seed_asset(&store, SECOND_ID, "playing.png", "image", "import", None);
        let mut state = store.desktop_state().unwrap();
        state.active_mode = Some(crate::logic::store::contracts::DesktopMode::Wallpaper);
        state.profiles.wallpaper.current = Some(DesktopItem::asset(SECOND_ID));
        state.profiles.wallpaper.settings.wallpaper_id = Some(SECOND_ID.to_string());
        store.save_desktop_state(&state).unwrap();
        let error = service.delete(SECOND_ID).unwrap_err();
        assert_eq!(error.code, CODE_ASSET_IN_USE);
        assert_eq!(error.message, MSG_ASSET_PLAYING);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn delete_cleans_desktop_references_row_and_files() {
        let root = temp_dir("delete-clean");
        let source = root.join("壁纸.png");
        write_png(&source, 80, 60);
        let store = open_store(&root);
        let service = AssetService::new(&store);
        let asset = service.import_file(&source).unwrap();
        let id = asset.id.clone();
        let file = store.root().join("assets").join(format!("{id}.png"));
        let thumbnail = store.root().join("assets").join(format!("{id}.thumb.png"));

        let mut state = store.desktop_state().unwrap();
        state.profiles.wallpaper.playlists[0]
            .items
            .push(DesktopItem::asset(&id));
        state.profiles.wallpaper.current = Some(DesktopItem::asset(&id));
        state.profiles.wallpaper.settings.wallpaper_id = Some(id.clone());
        state.profiles.wallpaper.settings.rotation_ids = vec![id.clone()];
        state.profiles.wallpaper.settings.wallpaper_assignments = vec![WallpaperAssignment {
            display_id: "display-1".into(),
            asset_id: id.clone(),
        }];
        state.profiles.tuling.playlists[0]
            .items
            .push(DesktopItem::asset(&id));
        state.character_asset_ids.push(id.clone());
        state.outfit_assignments.push(OutfitAssignment {
            item: DesktopItem::asset(&id),
            outfit_id: Some("shirt-v1".into()),
        });
        store.save_desktop_state(&state).unwrap();

        let usage = service.usage(&id).unwrap();
        assert!(usage.wallpaper && usage.tuling && !usage.playing);
        assert!(!usage.events.iter().any(|event| event == "测试演出"));

        service.delete(&id).unwrap();
        assert!(!file.exists(), "素材文件应被删除");
        assert!(!thumbnail.exists(), "缩略图应被删除");
        assert!(service.asset(&id).is_err(), "素材行应被删除");
        let state = store.desktop_state().unwrap();
        assert!(state.profiles.wallpaper.current.is_none());
        assert!(state.profiles.tuling.current.is_none());
        assert!(state
            .profiles
            .wallpaper
            .playlists
            .iter()
            .all(|playlist| playlist.items.is_empty()));
        assert!(state
            .profiles
            .tuling
            .playlists
            .iter()
            .all(|playlist| playlist.items.is_empty()));
        assert!(state.profiles.wallpaper.settings.wallpaper_id.is_none());
        assert!(state.profiles.wallpaper.settings.rotation_ids.is_empty());
        assert!(state
            .profiles
            .wallpaper
            .settings
            .wallpaper_assignments
            .is_empty());
        assert!(state.character_asset_ids.is_empty());
        assert!(state.outfit_assignments.is_empty());
        assert!(service.assets().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    /// 真实库路径（同 P2）：`<repo>/../TooDesktop/.data/app/too-desktop.sqlite`。
    fn real_database() -> Option<PathBuf> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .join("TooDesktop/.data/app")
            .join(PRIMARY_DB_FILE);
        path.is_file().then_some(path)
    }

    #[test]
    fn legacy_database_copy_with_existing_assets_stays_readable() {
        let Some(real) = real_database() else {
            eprintln!("跳过：没有找到真实库样本（只读语料）");
            return;
        };
        let root = temp_dir("legacy");
        std::fs::copy(&real, root.join(PRIMARY_DB_FILE)).unwrap();
        let assets_dir = root.join("assets");
        std::fs::create_dir_all(&assets_dir).unwrap();

        // 模拟「旧 Electron 库已经有两张素材」：旧库 schema=1 只有 meta；按同一 DDL
        // 建 assets 表并写入 TS `store.ts:140` 形状的行（只写真实库的临时复制件）。
        let legacy_image = SECOND_ID;
        let legacy_sample = IMAGE_ID;
        let image_bytes = write_png(&assets_dir.join("legacy-photo.png"), 48, 32);
        let thumb_bytes = png_bytes(640, 427);
        // TS `assetPath(id,true)`：由行里的文件名推出缩略图名（`legacy-photo.thumb.png`）。
        std::fs::write(assets_dir.join("legacy-photo.thumb.png"), &thumb_bytes).unwrap();
        let sample_bytes = write_png(&assets_dir.join("legacy-sample.png"), 20, 20);
        let image_json = json!({
            "id": legacy_image,
            "name": "旧照片.png",
            "kind": "image",
            "bytes": image_bytes.len(),
            "width": 48,
            "height": 32,
            "durationMs": null,
            "createdAt": "2026-01-02T03:04:05.000Z",
            "url": asset_url(legacy_image),
            "thumbnail": thumbnail_url(legacy_image),
            "source": "import"
        });
        let sample_json = json!({
            "id": legacy_sample,
            "name": "内置样例.png",
            "kind": "image",
            "bytes": sample_bytes.len(),
            "width": 20,
            "height": 20,
            "durationMs": null,
            "createdAt": "2026-01-02T03:04:05.000Z",
            "url": asset_url(legacy_sample),
            "thumbnail": thumbnail_url(legacy_sample),
            "source": "sample"
        });
        {
            let connection = Connection::open(root.join(PRIMARY_DB_FILE)).unwrap();
            // 真实库可能是 schema 1（旧版）或 7（P2 迁移后）；升级备份断言按实际版本走。
            let schema_before: Option<String> = connection
                .query_row("SELECT value FROM meta WHERE key='schema'", [], |row| {
                    row.get(0)
                })
                .ok();
            connection
                .execute_batch(
                    "CREATE TABLE IF NOT EXISTS assets(id TEXT PRIMARY KEY, file TEXT NOT NULL, data TEXT NOT NULL);",
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO assets VALUES (?1, ?2, ?3)",
                    params![
                        legacy_image,
                        "legacy-photo.png",
                        serde_json::to_string(&image_json).unwrap()
                    ],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO assets VALUES (?1, ?2, ?3)",
                    params![
                        legacy_sample,
                        "legacy-sample.png",
                        serde_json::to_string(&sample_json).unwrap()
                    ],
                )
                .unwrap();
            assert!(
                schema_before.is_some(),
                "真实库副本应带 meta.schema（旧库或已迁移库）"
            );
            if schema_before.as_deref() != Some("7") {
                drop(connection);
                let store = open_store(&root);
                assert!(
                    root.join("too-desktop.before-schema7.sqlite").exists(),
                    "旧 schema 升级前应生成备份"
                );
                drop(store);
            }
        }

        // 打开：schema 门（1 → 7 时备份）后，素材行与文件都应原样可读。
        let store = open_store(&root);
        assert_eq!(store.meta_get("schema").unwrap().as_deref(), Some("7"));
        let service = AssetService::new(&store);
        let mut assets = service.assets().unwrap();
        assets.sort_by(|left, right| left.id.cmp(&right.id));
        assert_eq!(assets.len(), 2, "旧库素材应全部可读");
        let image = assets
            .iter()
            .find(|asset| asset.id == legacy_image)
            .unwrap();
        assert_eq!(image.name, "旧照片.png");
        assert_eq!((image.width, image.height), (48, 32));
        assert_eq!(image.duration_ms, None);
        assert_eq!(image.source, AssetSource::Import);
        assert_eq!(service.asset(legacy_image).unwrap(), *image);

        // too-asset 字节服务直接读旧文件/缩略图。
        let server = TooAssetServer::new(&store);
        let full = server.serve(&asset_url(legacy_image), None);
        assert_eq!(full.status, 200);
        assert_eq!(full.body, image_bytes);
        assert_eq!(full.header("Content-Type"), Some("image/png"));
        let thumb = server.serve(&thumbnail_url(legacy_image), None);
        assert_eq!(thumb.status, 200);
        assert_eq!(thumb.body, thumb_bytes);

        // 内置样例受保护；用户素材可以删除。
        let error = service.delete(legacy_sample).unwrap_err();
        assert_eq!(error.code, CODE_BUILTIN_ASSET);
        service.delete(legacy_image).unwrap();
        assert!(!assets_dir.join("legacy-photo.png").exists());
        assert!(!assets_dir.join("legacy-photo.thumb.png").exists());
        assert_eq!(service.assets().unwrap().len(), 1);
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    /// P2 兼容性夹具（`out/p2-compat`，由 P2 `write_compat_fixture` 生成）里的素材
    /// 仍可被 P3 读取；`out/` 不入库时自动跳过。
    #[test]
    fn p2_compat_fixture_assets_are_readable_when_present() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("out/p2-compat");
        let fixture_db = fixture.join(PRIMARY_DB_FILE);
        if !fixture_db.is_file() {
            eprintln!("跳过：没有 out/p2-compat 夹具");
            return;
        }
        let root = temp_dir("p2-fixture");
        std::fs::copy(&fixture_db, root.join(PRIMARY_DB_FILE)).unwrap();
        let assets_dir = root.join("assets");
        std::fs::create_dir_all(&assets_dir).unwrap();
        if let Ok(entries) = std::fs::read_dir(fixture.join("assets")) {
            for entry in entries.flatten() {
                if entry.path().is_file() {
                    std::fs::copy(entry.path(), assets_dir.join(entry.file_name())).unwrap();
                }
            }
        }
        let store = open_store(&root);
        let service = AssetService::new(&store);
        let mut assets = service.assets().unwrap();
        assets.sort_by(|left, right| left.id.cmp(&right.id));
        assert_eq!(assets.len(), 2, "P2 夹具里的两张旧素材都应可读");
        let image = service
            .asset("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee")
            .unwrap();
        assert_eq!(
            (image.name.as_str(), image.kind),
            ("图片", AssetKind::Image)
        );
        let video = service
            .asset("123e4567-e89b-12d3-a456-426614174000")
            .unwrap();
        assert_eq!(
            (video.name.as_str(), video.duration_ms),
            ("视频", Some(5000))
        );
        let server = TooAssetServer::new(&store);
        let served = server.serve(&asset_url(&image.id), None);
        assert_eq!(served.status, 200, "旧素材文件应可通过 too-asset 读取");
        assert_eq!(served.body.len(), 10);
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn video_probe_path_is_isolated_from_default_tests() {
        // 视频链路的纯逻辑部分（缩略图宽度）已在 `probe` 单测覆盖；
        // 真实探测/缩略图在 `tests/assets_ffmpeg.rs`（#[ignore]）。
        let probe = MediaProbe {
            path: PathBuf::from("C:/media/sample.mp4"),
            width: 1080,
            height: 1920,
            duration_ms: 2000,
            fps: 30.0,
            codec: "h264".into(),
            profile: None,
            pix_fmt: "yuv420p".into(),
            has_alpha: false,
            container: None,
            nb_frames: None,
            bit_rate: None,
        };
        assert_eq!(probe::video_thumbnail_width(&probe), 360);
    }

    #[test]
    fn desktop_state_constant_is_unchanged() {
        // 防止 P3 误改 P2 的 meta 键（schema 不变）。
        assert_eq!(DESKTOP_STATE_KEY, "desktop-playback:v1");
    }
}

