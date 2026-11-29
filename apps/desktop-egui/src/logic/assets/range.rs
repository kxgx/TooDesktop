//! `too-asset` 等价的本地素材字节服务：URL 解析 + HTTP Range 语义。
//!
//! 规范来源：`apps/desktop/main/index.ts:293-311`（Electron `protocol.handle('too-asset')`）。
//! Rust 侧不注册自定义协议，而是给 UI/播放层提供同一套语义：
//!
//! - [`parse_too_asset_url`]：`too-asset://media/UUID 标识[/thumb]` → 素材 id / 是否缩略图；
//! - [`decide_range`]：`Range: bytes=start-end` → 200 全量 / 206 局部 / 416 越界；
//! - [`TooAssetServer::serve`]：直接返回 `{status, headers, body}`，字节读自本地
//!   `assets/<file>`，**不启动任何服务/子进程**；
//! - [`TooAssetServer::read_range`]：`range(start,end) → bytes`，供解码/播放按需读取。
//!
//! 与 Electron 版一致的行为：`Accept-Ranges: bytes`、`Access-Control-Allow-Origin: *`、
//! `Cache-Control: private, max-age=3600`、`Content-Type` 按扩展名、416 只带
//! `Content-Range: bytes */<size>`、非法 URL/文件不存在 → 404 空响应。
//!
//! 差异：文件大小为 0 时返回 `Content-Length: 0`（Electron 的
//! `Math.max(0,size-1)` 会算出 1，但流实际是空）；正常导入的素材不会为 0 字节。

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::logic::store::{Store, StoreError, CODE_ASSET_MISSING, MSG_ASSET_NOT_FOUND};

/// 自定义协议名（Electron：`protocol.registerSchemesAsPrivileged(['too-asset',…])`）。
pub const TOO_ASSET_SCHEME: &str = "too-asset";
/// 协议主机名（固定 `media`）。
pub const TOO_ASSET_HOST: &str = "media";
/// 缓存头（`index.ts:299`）。
pub const CACHE_CONTROL: &str = "private, max-age=3600";
/// CORS 头（`index.ts:299`；渲染层 WebGL 直接取用素材需要）。
pub const ACCESS_CONTROL_ALLOW_ORIGIN: &str = "*";
/// 全量响应头 `Accept-Ranges`（`index.ts:299`）。
pub const ACCEPT_RANGES: &str = "bytes";

/// `too-asset` URL 解析结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TooAssetTarget {
    /// 素材 id（大小写保留；数据库里通常是 v4 小写）。
    pub id: String,
    /// `true` = `/thumb`。
    pub thumbnail: bool,
}

impl TooAssetTarget {
    /// 对应的 `too-asset://` URL。
    pub fn url(&self) -> String {
        build_url(&self.id, self.thumbnail)
    }
}

/// 生成素材 URL（`too-asset://media/<id>`）。
pub fn asset_url(id: &str) -> String {
    build_url(id, false)
}

/// 生成缩略图 URL（`too-asset://media/<id>/thumb`）。
pub fn thumbnail_url(id: &str) -> String {
    build_url(id, true)
}

fn build_url(id: &str, thumbnail: bool) -> String {
    if thumbnail {
        format!("{TOO_ASSET_SCHEME}://{TOO_ASSET_HOST}/{id}/thumb")
    } else {
        format!("{TOO_ASSET_SCHEME}://{TOO_ASSET_HOST}/{id}")
    }
}

/// 解析 `too-asset://media/<36 位 id>[/thumb][?query]`。
///
/// 与 Electron 的 `/^\/([a-f0-9-]{36})(\/thumb)?$/i` + `url.hostname === 'media'` 对齐：
/// 查询串/片段忽略（探测窗口用 `?probe=<random>` 防缓存），大小写不敏感。
pub fn parse_too_asset_url(url: &str) -> Option<TooAssetTarget> {
    let scheme_prefix = url.get(..10)?;
    if !scheme_prefix.eq_ignore_ascii_case("too-asset:") {
        return None;
    }
    let rest = url.get(10..)?.strip_prefix("//")?;
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if !authority.eq_ignore_ascii_case(TOO_ASSET_HOST) {
        return None;
    }
    let after_authority = &rest[authority_end..];
    let path_end = after_authority
        .find(['?', '#'])
        .unwrap_or(after_authority.len());
    let path = &after_authority[..path_end];
    let path = path.strip_prefix('/')?;
    let (id, thumbnail) = match path.strip_suffix("/thumb") {
        Some(id) => (id, true),
        None => (path, false),
    };
    if id.len() != 36
        || !id
            .bytes()
            .all(|byte| byte == b'-' || byte.is_ascii_hexdigit())
    {
        return None;
    }
    Some(TooAssetTarget {
        id: id.to_string(),
        thumbnail,
    })
}

/// 命中/未命中 `too-asset` 的本地文件定位结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalAsset {
    /// 素材 id。
    pub id: String,
    /// 是否缩略图。
    pub thumbnail: bool,
    /// 本地文件路径（`<data>/assets/...`）。
    pub path: PathBuf,
    /// 文件字节数。
    pub size: u64,
    /// 响应 `Content-Type`（`index.ts:298`）。
    pub content_type: &'static str,
}

/// 一个 Range 请求的判定结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeDecision {
    /// 200：整个文件（无 `Range` 或格式不认识——与 Electron 的静默忽略一致）。
    Full,
    /// 206：闭区间 `[start, end]`。
    Partial(ByteRange),
    /// 416：`Content-Range: bytes */<size>`。
    Unsatisfiable,
}

/// 闭区间字节范围（`start <= end`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteRange {
    /// 起始偏移（含）。
    pub start: u64,
    /// 结束偏移（含）。
    pub end: u64,
}

impl ByteRange {
    /// 区间字节数。
    pub fn len(&self) -> u64 {
        self.end - self.start + 1
    }

    /// 是否为空区间（本类型不允许出现，保留给 API 完整性）。
    pub fn is_empty(&self) -> bool {
        false
    }
}

/// HTTP 语义的响应（不涉及真实 socket）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetResponse {
    /// 状态码：200/206/404/416。
    pub status: u16,
    /// 响应头（保持 Electron 的写入顺序）。
    pub headers: Vec<(String, String)>,
    /// 响应体（Range 时只含该区间）。
    pub body: Vec<u8>,
}

impl AssetResponse {
    /// 按名字（大小写不敏感）取响应头。
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// 扩展名 → `Content-Type`（`index.ts:298` 的同一张表）。
pub fn content_type(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "ogg" => "audio/ogg",
        _ => "application/octet-stream",
    }
}

/// 判定 `Range` 头（语义与 `index.ts:300-306` 相同）。
///
/// - 没有头，或头不匹配 `bytes=<digits>-<digits?>` → [`RangeDecision::Full`]；
/// - 数字越界/`start > end`/`start >= size` → [`RangeDecision::Unsatisfiable`]；
/// - 其余 → [`RangeDecision::Partial`]（`end` 夹到 `size-1`）。
pub fn decide_range(header: Option<&str>, size: u64) -> RangeDecision {
    let Some(header) = header else {
        return RangeDecision::Full;
    };
    let Some(rest) = header.strip_prefix("bytes=").or_else(|| {
        // 只接受 `bytes=` 前缀，大小写不敏感（HTTP 头值本身通常由客户端按小写写出）。
        header
            .get(..6)
            .filter(|prefix| prefix.eq_ignore_ascii_case("bytes="))
            .map(|_| &header[6..])
    }) else {
        return RangeDecision::Full;
    };
    let Some((start_text, end_text)) = rest.split_once('-') else {
        return RangeDecision::Full;
    };
    if start_text.is_empty()
        || !start_text.bytes().all(|byte| byte.is_ascii_digit())
        || !end_text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return RangeDecision::Full;
    }
    let Ok(start) = start_text.parse::<u64>() else {
        return RangeDecision::Unsatisfiable;
    };
    let end = if end_text.is_empty() {
        size.saturating_sub(1)
    } else {
        match end_text.parse::<u64>() {
            Ok(end) => end.min(size.saturating_sub(1)),
            Err(_) => return RangeDecision::Unsatisfiable,
        }
    };
    if size == 0 || start > end || start >= size {
        return RangeDecision::Unsatisfiable;
    }
    RangeDecision::Partial(ByteRange { start, end })
}

/// 读文件的闭区间 `[start, end]`（含两端）。
pub fn read_file_range(path: &Path, range: ByteRange) -> std::io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(range.start))?;
    let mut buffer = vec![0u8; range.len() as usize];
    file.read_exact(&mut buffer)?;
    Ok(buffer)
}

/// 读整个文件（`file://` 等价的内存读取）。
pub fn read_file(path: &Path) -> std::io::Result<Vec<u8>> {
    fs::read(path)
}

/// `too-asset` 字节服务：把 URL + Range 变成响应，或直接读字节。
pub struct TooAssetServer<'a> {
    store: &'a Store,
}

impl<'a> TooAssetServer<'a> {
    /// 绑定一个 Store（数据根/素材文件名都来自它）。
    pub fn new(store: &'a Store) -> Self {
        Self { store }
    }

    /// 解析 URL 并定位本地文件（不存在/非法 id → `asset_missing`）。
    pub fn resolve(&self, url: &str) -> Result<LocalAsset, StoreError> {
        let target = parse_too_asset_url(url)
            .ok_or_else(|| StoreError::new(CODE_ASSET_MISSING, MSG_ASSET_NOT_FOUND))?;
        let path = if target.thumbnail {
            self.store.thumbnail_path(&target.id)?
        } else {
            self.store.asset_path(&target.id)?
        };
        let metadata = fs::metadata(&path)
            .map_err(|_| StoreError::new(CODE_ASSET_MISSING, MSG_ASSET_NOT_FOUND))?;
        if !metadata.is_file() {
            return Err(StoreError::new(CODE_ASSET_MISSING, MSG_ASSET_NOT_FOUND));
        }
        Ok(LocalAsset {
            id: target.id,
            thumbnail: target.thumbnail,
            content_type: content_type(&path),
            size: metadata.len(),
            path,
        })
    }

    /// 完整 HTTP 语义响应。任何 URL/文件错误都按 Electron 的 404 空响应处理。
    pub fn serve(&self, url: &str, range_header: Option<&str>) -> AssetResponse {
        let Ok(local) = self.resolve(url) else {
            return not_found();
        };
        match decide_range(range_header, local.size) {
            RangeDecision::Unsatisfiable => AssetResponse {
                status: 416,
                headers: vec![(
                    "Content-Range".to_string(),
                    format!("bytes */{}", local.size),
                )],
                body: Vec::new(),
            },
            RangeDecision::Full => {
                let Ok(body) = read_file(&local.path) else {
                    return not_found();
                };
                let mut headers = base_headers(local.content_type);
                headers.push(("Content-Length".to_string(), local.size.to_string()));
                AssetResponse {
                    status: 200,
                    headers,
                    body,
                }
            }
            RangeDecision::Partial(range) => {
                let Ok(body) = read_file_range(&local.path, range) else {
                    return not_found();
                };
                let mut headers = base_headers(local.content_type);
                headers.push((
                    "Content-Range".to_string(),
                    format!("bytes {}-{}/{}", range.start, range.end, local.size),
                ));
                headers.push(("Content-Length".to_string(), range.len().to_string()));
                AssetResponse {
                    status: 206,
                    headers,
                    body,
                }
            }
        }
    }

    /// 读整个素材文件。
    pub fn read_all(&self, url: &str) -> Result<Vec<u8>, StoreError> {
        let local = self.resolve(url)?;
        read_file(&local.path).map_err(|error| {
            StoreError::new(
                CODE_ASSET_MISSING,
                format!("{MSG_ASSET_NOT_FOUND}：{error}"),
            )
        })
    }

    /// `range(start,end) → bytes`：闭区间，`end` 夹到文件末尾；越界返回 `asset_missing`。
    pub fn read_range(&self, url: &str, start: u64, end: u64) -> Result<Vec<u8>, StoreError> {
        let local = self.resolve(url)?;
        if start > end || start >= local.size {
            return Err(StoreError::new(
                CODE_ASSET_MISSING,
                format!("素材读取范围越界：{start}-{end}/{}", local.size),
            ));
        }
        let range = ByteRange {
            start,
            end: end.min(local.size - 1),
        };
        read_file_range(&local.path, range).map_err(|error| {
            StoreError::new(
                CODE_ASSET_MISSING,
                format!("{MSG_ASSET_NOT_FOUND}：{error}"),
            )
        })
    }

    /// 打开文件（后续播放/解码可自行 seek/read，避免整文件进内存）。
    pub fn open(&self, url: &str) -> Result<File, StoreError> {
        let local = self.resolve(url)?;
        File::open(&local.path).map_err(|error| {
            StoreError::new(
                CODE_ASSET_MISSING,
                format!("{MSG_ASSET_NOT_FOUND}：{error}"),
            )
        })
    }
}

fn base_headers(content_type: &'static str) -> Vec<(String, String)> {
    vec![
        ("Accept-Ranges".to_string(), ACCEPT_RANGES.to_string()),
        (
            "Access-Control-Allow-Origin".to_string(),
            ACCESS_CONTROL_ALLOW_ORIGIN.to_string(),
        ),
        ("Content-Type".to_string(), content_type.to_string()),
        ("Cache-Control".to_string(), CACHE_CONTROL.to_string()),
    ]
}

fn not_found() -> AssetResponse {
    AssetResponse {
        status: 404,
        headers: Vec::new(),
        body: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::store::{Store, StoreOptions};
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    const ID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "assets-range-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seed(store: &Store, file: &str, bytes: &[u8], thumb: Option<&[u8]>) {
        let path = store.root().join("assets").join(file);
        std::fs::write(&path, bytes).unwrap();
        if let Some(thumb) = thumb {
            // 与 TS `assetPath(id,true)` 相同：把行里的文件名扩展名换成 `.thumb.png`。
            let thumbnail = file.rsplit_once('.').map_or_else(
                || format!("{file}.thumb.png"),
                |(stem, _)| format!("{stem}.thumb.png"),
            );
            std::fs::write(store.root().join("assets").join(thumbnail), thumb).unwrap();
        }
        let asset = json!({
            "id": ID,
            "name": file,
            "kind": "image",
            "bytes": bytes.len(),
            "width": 10,
            "height": 10,
            "durationMs": null,
            "createdAt": "2026-11-28T10:00:00.000Z",
            "url": asset_url(ID),
            "thumbnail": thumbnail_url(ID),
            "source": "import"
        });
        store.insert_asset(ID, file, &asset).expect("素材行写入");
    }

    #[test]
    fn parses_too_asset_urls_and_rejects_traversal() {
        let target = parse_too_asset_url(&format!("too-asset://media/{ID}?probe=abc")).unwrap();
        assert_eq!((target.id.as_str(), target.thumbnail), (ID, false));
        let target = parse_too_asset_url(&format!("TOO-ASSET://MEDIA/{ID}/thumb")).unwrap();
        assert!(target.thumbnail);
        assert!(parse_too_asset_url(&format!("too-asset://media/{ID}/")).is_none());
        assert!(parse_too_asset_url(&format!("too-asset://evil/{ID}")).is_none());
        assert!(parse_too_asset_url("too-asset://media/../../secret").is_none());
        assert!(parse_too_asset_url("https://media/foo").is_none());
        assert_eq!(target.url(), thumbnail_url(ID));
    }

    #[test]
    fn range_header_semantics_match_electron() {
        assert_eq!(decide_range(None, 26), RangeDecision::Full);
        assert_eq!(
            decide_range(Some("bytes=0-9"), 26),
            RangeDecision::Partial(ByteRange { start: 0, end: 9 })
        );
        assert_eq!(
            decide_range(Some("bytes=10-"), 26),
            RangeDecision::Partial(ByteRange { start: 10, end: 25 })
        );
        assert_eq!(
            decide_range(Some("Bytes=20-999"), 26),
            RangeDecision::Partial(ByteRange { start: 20, end: 25 })
        );
        assert_eq!(
            decide_range(Some("bytes=26-"), 26),
            RangeDecision::Unsatisfiable
        );
        assert_eq!(
            decide_range(Some("bytes=5-3"), 26),
            RangeDecision::Unsatisfiable
        );
        assert_eq!(decide_range(Some("bytes=0-1,3-4"), 26), RangeDecision::Full);
        assert_eq!(decide_range(Some("items=0-1"), 26), RangeDecision::Full);
        assert_eq!(
            decide_range(Some("bytes=-5"), 26),
            RangeDecision::Full,
            "后缀范围不支持（同 Electron）"
        );
        assert_eq!(
            decide_range(Some("bytes=0-"), 0),
            RangeDecision::Unsatisfiable
        );
        assert_eq!(
            decide_range(Some("bytes=99999999999999999999999-"), 26),
            RangeDecision::Unsatisfiable
        );
    }

    #[test]
    fn content_types_match_electron_table() {
        for (name, expected) in [
            ("a.png", "image/png"),
            ("a.JPG", "image/jpeg"),
            ("a.webp", "image/webp"),
            ("a.mp4", "video/mp4"),
            ("a.webm", "video/webm"),
            ("a.mov", "video/quicktime"),
            ("a.wav", "audio/wav"),
            ("a.ogg", "audio/ogg"),
            ("a.bin", "application/octet-stream"),
        ] {
            assert_eq!(content_type(Path::new(name)), expected, "{name}");
        }
    }

    #[test]
    fn serves_full_partial_and_unsatisfiable_ranges() {
        let root = temp_dir("serve");
        let store = Store::open_with(&root, StoreOptions::primary()).unwrap();
        let bytes: Vec<u8> = (0..26).collect();
        seed(&store, "a.png", &bytes, Some(b"thumb-bytes"));
        let server = TooAssetServer::new(&store);
        let url = asset_url(ID);

        let full = server.serve(&url, None);
        assert_eq!(full.status, 200);
        assert_eq!(full.body, bytes);
        assert_eq!(full.header("Accept-Ranges"), Some("bytes"));
        assert_eq!(full.header("Access-Control-Allow-Origin"), Some("*"));
        assert_eq!(full.header("Content-Type"), Some("image/png"));
        assert_eq!(full.header("Cache-Control"), Some(CACHE_CONTROL));
        assert_eq!(full.header("Content-Length"), Some("26"));

        let partial = server.serve(&url, Some("bytes=5-9"));
        assert_eq!(partial.status, 206);
        assert_eq!(partial.body, bytes[5..=9]);
        assert_eq!(partial.header("Content-Range"), Some("bytes 5-9/26"));
        assert_eq!(partial.header("Content-Length"), Some("5"));

        let out = server.serve(&url, Some("bytes=100-200"));
        assert_eq!(out.status, 416);
        assert!(out.body.is_empty());
        assert_eq!(out.header("Content-Range"), Some("bytes */26"));

        let thumb = server.serve(&thumbnail_url(ID), None);
        assert_eq!(thumb.status, 200);
        assert_eq!(thumb.body, b"thumb-bytes");
        assert_eq!(thumb.header("Content-Type"), Some("image/png"));

        let missing = server.serve(&asset_url("123e4567-e89b-42d3-a456-426614174000"), None);
        assert_eq!(missing.status, 404);
        assert!(missing.headers.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn read_range_helper_clips_and_reads_bytes() {
        let root = temp_dir("read");
        let store = Store::open_with(&root, StoreOptions::primary()).unwrap();
        let bytes: Vec<u8> = (0..26).collect();
        seed(&store, "a.png", &bytes, None);
        let server = TooAssetServer::new(&store);
        let url = asset_url(ID);
        assert_eq!(server.read_range(&url, 3, 5).unwrap(), bytes[3..=5]);
        assert_eq!(
            server.read_range(&url, 20, 999).unwrap(),
            bytes[20..=25],
            "end 夹到文件末尾"
        );
        assert!(server.read_range(&url, 5, 3).is_err());
        assert!(server.read_range(&url, 26, 30).is_err());
        assert_eq!(server.read_all(&url).unwrap(), bytes);
        let mut file = server.open(&url).unwrap();
        let mut first = [0u8; 2];
        file.read_exact(&mut first).unwrap();
        assert_eq!(first, [0, 1]);
        let _ = std::fs::remove_dir_all(root);
    }
}

