//! 素材探测：图片走 `image` crate，视频复用 `logic::media`（ffmpeg/ffprobe）。
//!
//! 与 Electron 的对应关系（`apps/desktop/main/index.ts:224-241`）：
//!
//! - 图片：`nativeImage.getSize()` → 原尺寸；缩略图按固定宽度 640 生成 PNG；
//! - 视频：隐藏窗口 `<video>` 探测 → 原尺寸 + 时长 + 首帧缩略图（最长边约 640）。
//!
//! Rust 侧图片解码不依赖 Chromium；视频探测/缩略图直接复用已就绪的
//! [`crate::logic::media`]（`ffprobe` JSON + `ffmpeg -frames:v 1` rawvideo）。
//!
//! **默认 `cargo test` 不启动任何子进程**：本模块的单元测试只用纯图片字节；
//! 真正启动 ffmpeg 的用例在 `tests/assets_ffmpeg.rs`，统一 `#[ignore]`。

use std::io::Cursor;
use std::path::Path;

use image::{DynamicImage, ImageFormat, RgbaImage};

use crate::logic::media::{self, MediaError, MediaProbe, ThumbnailOptions};
use crate::logic::store::{StoreError, CODE_INVALID_MEDIA};

use super::{AssetKind, CODE_MEDIA_UNAVAILABLE};

/// 视频缩略图缩放框（Electron：`Math.min(640/w, 640/h)`，最长边约 640）。
pub const VIDEO_THUMBNAIL_BOX: u32 = 640;
/// 图片缩略图宽度（Electron `image.resize({width:640})`）。
pub const IMAGE_THUMBNAIL_WIDTH: u32 = 640;
/// 图片像素上限（对齐 `apps/desktop/main/image-decode.ts:18` 的 4000 万像素）。
pub const MAX_IMAGE_PIXELS: u64 = 40_000_000;
/// 图片过大时给用户的提示（`image-decode.ts:25`，去掉文件名前缀）。
pub const MSG_IMAGE_TOO_LARGE: &str = "图片超过 4000 万像素，请缩小后再导入";
/// 尺寸/时长读不出来（`store.ts:137` 的逐字文案）。
pub const MSG_INVALID_METADATA: &str = "无法读取媒体尺寸或时长";
/// 图片无法解码时的通用原因（`image-decode.ts:26`，去掉文件名前缀）。
pub const MSG_IMAGE_DECODE: &str =
    "图片打不开，可能已损坏，或不是支持的格式（支持 PNG、JPG、WebP）";
/// 视频无法解码时的通用原因（`index.ts:357`，去掉文件名前缀）。
pub const MSG_VIDEO_DECODE: &str = "视频打不开，可能已损坏或编码不受支持";
/// 媒体运行时（ffmpeg/ffprobe）不可用。
pub const MSG_MEDIA_UNAVAILABLE: &str = "媒体组件（ffmpeg/ffprobe）不可用";

/// 一次成功探测的结果（对应 Electron `MediaInfo`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeInfo {
    /// 原始宽度。
    pub width: u32,
    /// 原始高度。
    pub height: u32,
    /// 视频/音频时长；图片为 `None`（JSON `null`）。
    pub duration_ms: Option<u64>,
    /// 缩略图 PNG 字节（写入 `<id>.thumb.png`）。
    pub thumbnail_png: Vec<u8>,
}

/// 按素材种类探测（图片 / 视频；音频在 P3 不导入，明确拒绝）。
pub fn probe(path: &Path, kind: AssetKind) -> Result<ProbeInfo, StoreError> {
    match kind {
        AssetKind::Image => probe_image(path),
        AssetKind::Video => probe_video(path),
        AssetKind::Audio => Err(StoreError::new(
            super::CODE_UNSUPPORTED_MEDIA,
            "P3 暂不支持音频素材导入（已有音频素材仍可读取/删除）",
        )),
    }
}

/// 图片探测 + 640 宽 PNG 缩略图。
pub fn probe_image(path: &Path) -> Result<ProbeInfo, StoreError> {
    let (width, height) = image_dimensions(path)?;
    if width == 0 || height == 0 {
        return Err(invalid_metadata());
    }
    if u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS {
        return Err(StoreError::new(CODE_INVALID_MEDIA, MSG_IMAGE_TOO_LARGE));
    }
    let image = decode_image(path)?;
    let thumbnail_png = image_thumbnail_png(&image);
    Ok(ProbeInfo {
        width,
        height,
        duration_ms: None,
        thumbnail_png,
    })
}

/// 视频探测（复用 `logic::media`）+ 首帧 PNG 缩略图。
///
/// 这是唯一会启动 `ffprobe`/`ffmpeg` 的素材函数；`import_file` 的视频分支会用到它。
/// 默认测试不覆盖它，`tests/assets_ffmpeg.rs` 的 `#[ignore]` 用例覆盖真实链路。
pub fn probe_video(path: &Path) -> Result<ProbeInfo, StoreError> {
    let tools = media::locate_ffmpeg().map_err(map_media_error)?;
    let probe = media::probe_with_tools(path, &tools).map_err(map_media_error)?;
    if probe.width == 0 || probe.height == 0 || probe.duration_ms == 0 {
        // `store.ts:137`：非图片要求 width/height ≥ 1 且 durationMs 非 0。
        return Err(invalid_metadata());
    }
    let options = ThumbnailOptions::with_max_width(video_thumbnail_width(&probe));
    let frame =
        media::thumbnail_with_tools(path, 0, &options, &probe, &tools).map_err(map_media_error)?;
    let thumbnail_png = encode_rgba_png(frame.width, frame.height, &frame.pixels)?;
    Ok(ProbeInfo {
        width: probe.width,
        height: probe.height,
        duration_ms: Some(probe.duration_ms),
        thumbnail_png,
    })
}

/// 视频缩略图的宽度上限：让最长边落在 640（Electron `Math.min(640/w,640/h)`）。
///
/// `logic::media::thumbnail` 只缩小不放大（`scale_dims`），所以小于 640 的视频缩略图
/// 保持原尺寸；Electron 的 canvas 会放大。差异只影响缩略图像素，不影响素材内容。
pub(crate) fn video_thumbnail_width(probe: &MediaProbe) -> u32 {
    if probe.height == 0 || probe.width >= probe.height {
        return VIDEO_THUMBNAIL_BOX;
    }
    let width = (f64::from(VIDEO_THUMBNAIL_BOX) * f64::from(probe.width) / f64::from(probe.height))
        .round() as u32;
    width.max(2)
}

/// 图片 → 固定宽度 640 的 PNG（高度等比；与 `nativeImage.resize({width:640})` 同义）。
pub(crate) fn image_thumbnail_png(image: &DynamicImage) -> Vec<u8> {
    /// 极端长宽比（如 1x40000）按 640 宽会生成超高缩略图；这里回退到 640x10000 内等比缩放。
    const MAX_THUMBNAIL_HEIGHT: u32 = 10_000;
    let source_width = image.width().max(1);
    let source_height = image.height().max(1);
    let height = ((u64::from(source_height) * u64::from(IMAGE_THUMBNAIL_WIDTH)
        + u64::from(source_width) / 2)
        / u64::from(source_width))
    .max(1) as u32;
    let resized = if height > MAX_THUMBNAIL_HEIGHT {
        image.resize(
            IMAGE_THUMBNAIL_WIDTH,
            MAX_THUMBNAIL_HEIGHT,
            image::imageops::FilterType::Lanczos3,
        )
    } else if (source_width, source_height) == (IMAGE_THUMBNAIL_WIDTH, height) {
        image.clone()
    } else {
        image.resize_exact(
            IMAGE_THUMBNAIL_WIDTH,
            height,
            image::imageops::FilterType::Lanczos3,
        )
    };
    encode_png(&resized)
}

/// straight RGBA 帧 → PNG 字节（透明通道原样保留）。
pub(crate) fn encode_rgba_png(
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<Vec<u8>, StoreError> {
    let image = RgbaImage::from_raw(width, height, pixels.to_vec()).ok_or_else(|| {
        StoreError::new(
            CODE_INVALID_MEDIA,
            format!("缩略图像素尺寸不匹配：{width}x{height}"),
        )
    })?;
    Ok(encode_png(&DynamicImage::ImageRgba8(image)))
}

fn encode_png(image: &DynamicImage) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    // PNG 编码器不会失败到需要用户处理的程度；失败时退化为空缩略图由调用方写盘失败暴露。
    let _ = image.write_to(&mut cursor, ImageFormat::Png);
    cursor.into_inner()
}

/// 先读头部拿尺寸（避免超大图片先解码占内存），再按内容解码。
fn image_dimensions(path: &Path) -> Result<(u32, u32), StoreError> {
    let reader = image::ImageReader::open(path)
        .and_then(image::ImageReader::with_guessed_format)
        .map_err(|_| invalid_metadata())?;
    reader.into_dimensions().map_err(|_| invalid_metadata())
}

fn decode_image(path: &Path) -> Result<DynamicImage, StoreError> {
    let reader = image::ImageReader::open(path)
        .and_then(image::ImageReader::with_guessed_format)
        .map_err(|_| invalid_metadata())?;
    reader.decode().map_err(|_| invalid_metadata())
}

fn invalid_metadata() -> StoreError {
    StoreError::new(CODE_INVALID_MEDIA, MSG_INVALID_METADATA)
}

/// 媒体层错误 → 契约错误码：找不到运行时用 `media_unavailable`，其余按坏媒体处理。
pub(crate) fn map_media_error(error: MediaError) -> StoreError {
    match error {
        MediaError::NotConfigured(_) => {
            StoreError::new(CODE_MEDIA_UNAVAILABLE, MSG_MEDIA_UNAVAILABLE)
        }
        _ => StoreError::new(CODE_INVALID_MEDIA, MSG_VIDEO_DECODE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "assets-probe-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_png(path: &Path, width: u32, height: u32) -> Vec<u8> {
        let image = RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba([(x % 256) as u8, (y % 256) as u8, 0x40, 0xff])
        });
        let mut cursor = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image)
            .write_to(&mut cursor, ImageFormat::Png)
            .unwrap();
        let bytes = cursor.into_inner();
        std::fs::write(path, &bytes).unwrap();
        bytes
    }

    fn media_probe(width: u32, height: u32) -> MediaProbe {
        MediaProbe {
            path: PathBuf::from("C:/media/sample.mp4"),
            width,
            height,
            duration_ms: 2000,
            fps: 30.0,
            codec: "h264".into(),
            profile: None,
            pix_fmt: "yuv420p".into(),
            has_alpha: false,
            container: Some("mp4".into()),
            nb_frames: None,
            bit_rate: None,
        }
    }

    #[test]
    fn image_probe_reports_source_size_and_640_wide_thumbnail() {
        let dir = temp_dir("image");
        let path = dir.join("图片 800x600.png");
        write_png(&path, 800, 600);
        let info = probe_image(&path).unwrap();
        assert_eq!((info.width, info.height), (800, 600));
        assert_eq!(info.duration_ms, None);
        let thumbnail = image::load_from_memory(&info.thumbnail_png).unwrap();
        assert_eq!((thumbnail.width(), thumbnail.height()), (640, 480));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn image_thumbnail_upscales_to_640_like_native_image() {
        let dir = temp_dir("upscale");
        let path = dir.join("tiny.png");
        write_png(&path, 32, 24);
        let info = probe_image(&path).unwrap();
        let thumbnail = image::load_from_memory(&info.thumbnail_png).unwrap();
        assert_eq!((thumbnail.width(), thumbnail.height()), (640, 480));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_image_fails_with_metadata_message() {
        let dir = temp_dir("corrupt");
        let path = dir.join("broken.png");
        std::fs::write(&path, b"not a png at all").unwrap();
        let error = probe_image(&path).unwrap_err();
        assert_eq!(error.code, CODE_INVALID_MEDIA);
        assert_eq!(error.message, MSG_INVALID_METADATA);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn video_thumbnail_width_fits_longest_side() {
        assert_eq!(video_thumbnail_width(&media_probe(1920, 1080)), 640);
        assert_eq!(video_thumbnail_width(&media_probe(1080, 1920)), 360);
        assert_eq!(video_thumbnail_width(&media_probe(720, 720)), 640);
        assert_eq!(video_thumbnail_width(&media_probe(320, 180)), 640);
        assert_eq!(video_thumbnail_width(&media_probe(0, 0)), 640);
    }

    #[test]
    fn rgba_frame_encodes_to_png_with_alpha() {
        let pixels = [
            255, 0, 0, 255, // 不透明红
            0, 0, 0, 0, // 全透明
            0, 128, 255, 128, // 半透明
        ];
        let png = encode_rgba_png(3, 1, &pixels).unwrap();
        let image = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!((image.width(), image.height()), (3, 1));
        assert_eq!(image.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(image.get_pixel(1, 0).0, [0, 0, 0, 0]);
        assert_eq!(image.get_pixel(2, 0).0, [0, 128, 255, 128]);
    }

    #[test]
    fn audio_import_is_explicitly_unsupported() {
        let dir = temp_dir("audio");
        let path = dir.join("voice.wav");
        std::fs::write(&path, b"RIFF").unwrap();
        let error = probe(&path, AssetKind::Audio).unwrap_err();
        assert_eq!(error.code, super::super::CODE_UNSUPPORTED_MEDIA);
        let _ = std::fs::remove_dir_all(dir);
    }
}
