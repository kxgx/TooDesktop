//! 素材层 + 真实 ffmpeg 的集成测试（全部 `#[ignore]`）。
//!
//! 默认 `cargo test` 不运行：这里会启动 `ffmpeg`/`ffprobe` 子进程，安全软件行为引擎
//! 可能对测试二进制产生误报。显式运行：
//!
//! ```powershell
//! $env:TOO_FFMPEG_DIR='C:\ffmpeg\bin'   # 或 PATH 上已有 ffmpeg/ffprobe
//! cargo test --test assets_ffmpeg -- --include-ignored --nocapture
//! ```
//!
//! 用 ffmpeg 的 `testsrc2` 现造视频（不往仓库塞二进制夹具），覆盖：
//! 视频导入 → 探测（宽高/时长）→ 首帧缩略图 → Range 读取 → 删除。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use too_desktop_egui::logic::assets::{
    asset_url, thumbnail_url, AssetKind, AssetService, TooAssetServer,
};
use too_desktop_egui::logic::media::{locate_ffmpeg, FfmpegTools};
use too_desktop_egui::logic::store::{Store, StoreOptions};

fn fixture_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-tmp")
        .join(format!(
            "assets-ffmpeg-{tag}-{}-{stamp}",
            std::process::id()
        ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 优先 `C:\ffmpeg\bin`（任务约定），否则按媒体层顺序在 PATH/打包目录定位。
fn tools() -> FfmpegTools {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        let bundled = Path::new("C:\\ffmpeg\\bin");
        if bundled.join("ffmpeg.exe").is_file() && bundled.join("ffprobe.exe").is_file() {
            std::env::set_var("TOO_FFMPEG_DIR", bundled);
        }
    });
    locate_ffmpeg().expect("应定位到 ffmpeg/ffprobe（C:\\ffmpeg\\bin 或 PATH）")
}

fn make_synthetic_video(tools: &FfmpegTools, destination: &Path) {
    let status = Command::new(&tools.ffmpeg)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=10:duration=2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(destination)
        .status()
        .expect("启动 ffmpeg 合成视频");
    assert!(status.success(), "ffmpeg 合成视频失败：{status:?}");
}

#[test]
#[ignore = "会启动真实 ffmpeg/ffprobe 子进程；用 --include-ignored 运行"]
fn imports_probes_thumbnails_and_deletes_synthetic_video() {
    if skip_without_ffmpeg() {
        return;
    }
    let tools = tools();
    let dir = fixture_dir("video");
    let source = dir.join("合成 视频.mp4");
    make_synthetic_video(&tools, &source);
    let source_bytes = std::fs::read(&source).unwrap();
    assert!(!source_bytes.is_empty());

    let root = dir.join("data");
    let store = Store::open_with(&root, StoreOptions::primary()).unwrap();
    let service = AssetService::new(&store);
    let asset = service.import_file(&source).expect("导入合成视频");

    assert_eq!(asset.kind, AssetKind::Video);
    assert_eq!((asset.width, asset.height), (320, 180));
    assert!(
        (1900..=2100).contains(&asset.duration_ms.unwrap()),
        "时长应约 2s，实际 {:?}",
        asset.duration_ms
    );
    assert_eq!(asset.bytes, source_bytes.len() as u64);
    assert_eq!(asset.name, "合成 视频.mp4");
    assert_eq!(asset.url, asset_url(&asset.id));

    let media_path = root.join("assets").join(format!("{}.mp4", asset.id));
    assert_eq!(std::fs::read(&media_path).unwrap(), source_bytes);
    let thumbnail_path = root.join("assets").join(format!("{}.thumb.png", asset.id));
    let thumbnail = image::open(&thumbnail_path).expect("缩略图应是有效 PNG");
    // 媒体层的缩略图只缩小不放大（320x180 视频 → 原尺寸）；Electron 会放大到 640x360。
    assert_eq!((thumbnail.width(), thumbnail.height()), (320, 180));

    // too-asset 字节服务：全量 + Range。
    let server = TooAssetServer::new(&store);
    let url = asset_url(&asset.id);
    let full = server.serve(&url, None);
    assert_eq!(full.status, 200);
    assert_eq!(full.body, source_bytes);
    assert_eq!(full.header("Content-Type"), Some("video/mp4"));
    let partial = server.serve(&url, Some("bytes=0-99"));
    assert_eq!(partial.status, 206);
    assert_eq!(partial.body, source_bytes[..100]);
    let expected_range = format!("bytes 0-99/{}", source_bytes.len());
    assert_eq!(
        partial.header("Content-Range"),
        Some(expected_range.as_str())
    );
    let head = server.read_range(&url, 0, 7).expect("range(0,7)");
    assert_eq!(head, source_bytes[..8]);
    assert_eq!(
        server.serve(&thumbnail_url(&asset.id), None).status,
        200,
        "缩略图也可通过 too-asset 读取"
    );

    service.delete(&asset.id).expect("删除合成视频");
    assert!(!media_path.exists());
    assert!(!thumbnail_path.exists());
    assert!(service.assets().unwrap().is_empty());
    assert!(std::fs::read_dir(root.join("assets"))
        .unwrap()
        .next()
        .is_none());
    eprintln!(
        "视频链路通过：{} 字节，{}x{}，{:?}ms",
        asset.bytes, asset.width, asset.height, asset.duration_ms
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
#[ignore = "会启动真实 ffprobe 子进程；用 --include-ignored 运行"]
fn corrupt_video_import_is_rejected_without_leftovers() {
    if skip_without_ffmpeg() {
        return;
    }
    let tools = tools();
    let _ = tools;
    let dir = fixture_dir("corrupt-video");
    let source = dir.join("broken.mp4");
    std::fs::write(&source, b"not a video").unwrap();
    let root = dir.join("data");
    let store = Store::open_with(&root, StoreOptions::primary()).unwrap();
    let service = AssetService::new(&store);
    let error = service.import_file(&source).unwrap_err();
    assert_eq!(error.code, "invalid_media");
    assert!(
        error.message.contains("视频打不开") || error.message.contains("无法读取媒体"),
        "错误应说明视频无法解码：{}",
        error.message
    );
    assert!(std::fs::read_dir(root.join("assets"))
        .unwrap()
        .next()
        .is_none());
    assert!(service.assets().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// 真实链路测试需要 ffmpeg/ffprobe；定位失败时跳过（CI 未装或路径不在 PATH 上不应判失败）。
fn skip_without_ffmpeg() -> bool {
    match locate_ffmpeg() {
        Ok(_) => false,
        Err(error) => {
            eprintln!("跳过：未定位到 ffmpeg/ffprobe（{error}）");
            true
        }
    }
}
