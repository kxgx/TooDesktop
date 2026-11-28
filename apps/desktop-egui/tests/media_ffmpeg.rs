//! 媒体层集成测试（所有用例都会启动真实 ffmpeg/ffprobe 子进程）。
//!
//! 默认 `cargo test` **不会**运行这里：这些用例统一 `#[ignore]`，避免杀软行为引擎
//! 对“测试二进制启动子进程”误报隔离。CI/本地显式验证：
//!
//! ```powershell
//! $env:TOO_FFMPEG_DIR='C:\ffmpeg\bin'   # 或 PATH 上已有 ffmpeg/ffprobe
//! cargo test --test media_ffmpeg -- --include-ignored --nocapture
//! ```
//!
//! fixture 与 `native/media-spike/fixtures` 同源（小文件，随 crate 提交，保证自包含）：
//! - `tiny-320x180.mp4`：H.264，320×180@10fps，1 s；
//! - `alpha-vp9-720p.webm`：VP9 + alpha（`alpha_mode=1`），1280×720@30fps，4 s；
//! - `alpha-prores4444-640x360.mov`：ProRes 4444 + alpha，640×360@30fps，2 s。

use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use too_desktop_egui::logic::media::{
    bench_decode, locate_ffmpeg, probe, thumbnail, PlayerOptions, VideoPlayer,
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn tiny() -> PathBuf {
    fixture("tiny-320x180.mp4")
}

fn alpha_vp9() -> PathBuf {
    fixture("alpha-vp9-720p.webm")
}

fn alpha_prores() -> PathBuf {
    fixture("alpha-prores4444-640x360.mov")
}

fn wait_for_presented(player: &mut VideoPlayer, count: u64, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let _ = player.tick();
        if player.status().frames_presented >= count {
            return true;
        }
        thread::sleep(Duration::from_millis(4));
    }
    false
}

#[test]
#[ignore = "会启动真实 ffprobe 子进程；CI 用 --include-ignored 运行"]
fn locates_ffmpeg_and_reports_version() {
    if skip_without_ffmpeg() {
        return;
    }
    let tools = locate_ffmpeg().expect("应定位到 ffmpeg/ffprobe");
    let version = tools.version().expect("ffmpeg -version 应成功");
    assert!(
        version.to_ascii_lowercase().contains("ffmpeg version"),
        "version 行异常: {version}"
    );
    assert!(tools.ffmpeg.is_file());
    assert!(tools.ffprobe.is_file());
    eprintln!(
        "tools: ffmpeg={} ffprobe={} source={} version={}",
        tools.ffmpeg.display(),
        tools.ffprobe.display(),
        tools.source.label(),
        version
    );
}

#[test]
#[ignore = "会启动真实 ffprobe 子进程；CI 用 --include-ignored 运行"]
fn probes_h264_metadata_and_vp9_alpha_flag() {
    let h264 = probe(&tiny()).expect("探测 tiny mp4");
    assert_eq!((h264.width, h264.height), (320, 180));
    assert_eq!(h264.codec, "h264");
    assert!(!h264.has_alpha);
    assert!((h264.fps - 10.0).abs() < 0.01, "fps={}", h264.fps);
    assert_eq!(h264.duration_ms, 1000);
    assert_eq!(h264.nb_frames, Some(10));

    let vp9 = probe(&alpha_vp9()).expect("探测 alpha webm");
    assert_eq!((vp9.width, vp9.height), (1280, 720));
    assert_eq!(vp9.codec, "vp9");
    assert!(vp9.has_alpha, "VP9 alpha_mode=1 必须被识别");
    assert_eq!(vp9.duration_ms, 4000);

    let prores = probe(&alpha_prores()).expect("探测 ProRes 4444");
    assert_eq!((prores.width, prores.height), (640, 360));
    assert!(prores.has_alpha, "yuva444p 必须被识别");
    eprintln!("probe ok: {h264:?} / {vp9:?} / {prores:?}");
}

#[test]
#[ignore = "会启动真实 ffprobe/ffmpeg 子进程；CI 用 --include-ignored 运行"]
fn probe_handles_unicode_path() {
    if skip_without_ffmpeg() {
        return;
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("test-tmp")
        .join(format!("media-unicode-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let copy = dir.join("透明 视频 测试.mp4");
    std::fs::copy(tiny(), &copy).unwrap();
    let result = probe(&copy).expect("Unicode 路径应可探测");
    assert_eq!((result.width, result.height), (320, 180));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "会启动真实 ffmpeg 子进程；CI 用 --include-ignored 运行"]
fn thumbnails_decode_first_frame_and_preserve_alpha() {
    if skip_without_ffmpeg() {
        return;
    }
    let first = thumbnail(&tiny(), 0).expect("tiny 首帧");
    assert_eq!((first.width, first.height), (320, 180));
    assert_eq!(first.pixels.len(), 320 * 180 * 4);
    assert!(
        first.pixels.chunks_exact(4).all(|px| px[3] == 255),
        "H.264 无 alpha，缩略图应完全不透明"
    );

    let alpha = thumbnail(&alpha_vp9(), 500).expect("VP9 alpha 缩略图");
    assert_eq!((alpha.width, alpha.height), (1280, 720));
    let min_alpha = alpha.pixels.chunks_exact(4).map(|px| px[3]).min().unwrap();
    let max_alpha = alpha.pixels.chunks_exact(4).map(|px| px[3]).max().unwrap();
    assert_eq!(min_alpha, 0, "透明圆盘外部应保留 alpha=0");
    assert_eq!(max_alpha, 255, "主体应仍是完全不透明");
    eprintln!(
        "thumbnail alpha min={min_alpha} max={max_alpha} at={}ms",
        alpha.at_ms
    );
}

#[test]
#[ignore = "会启动真实 ffmpeg 子进程；CI 用 --include-ignored 运行"]
fn thumbnail_scales_and_keeps_prores_alpha() {
    if skip_without_ffmpeg() {
        return;
    }
    let scaled = too_desktop_egui::logic::media::thumbnail_with_options(
        &alpha_vp9(),
        1000,
        &too_desktop_egui::logic::media::ThumbnailOptions::with_max_width(320),
    )
    .expect("缩放缩略图");
    assert_eq!((scaled.width, scaled.height), (320, 180));
    assert_eq!(scaled.pixels.len(), 320 * 180 * 4);

    let prores = thumbnail(&alpha_prores(), 0).expect("ProRes 4444 首帧");
    assert_eq!((prores.width, prores.height), (640, 360));
    let transparent = prores
        .pixels
        .chunks_exact(4)
        .filter(|px| px[3] == 0)
        .count();
    let opaque = prores
        .pixels
        .chunks_exact(4)
        .filter(|px| px[3] == 255)
        .count();
    assert!(
        transparent > 0 && opaque > 0,
        "ProRes alpha 应同时有透明/不透明像素"
    );
}

#[test]
#[ignore = "会启动真实 ffprobe/ffmpeg 子进程；CI 用 --include-ignored 运行"]
fn probe_and_thumbnail_latency() {
    if skip_without_ffmpeg() {
        return;
    }
    let path = alpha_vp9();
    let _ = locate_ffmpeg().expect("ffmpeg 工具链");
    let mut probe_ms = Vec::new();
    let mut thumb_ms = Vec::new();
    for _ in 0..3 {
        let started = Instant::now();
        let meta = probe(&path).expect("探测 alpha webm");
        probe_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        assert!(meta.has_alpha);
        let started = Instant::now();
        let frame = thumbnail(&path, 500).expect("缩略图");
        thumb_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        assert_eq!((frame.width, frame.height), (1280, 720));
    }
    eprintln!("latency: probe_ms={probe_ms:?} thumbnail_ms={thumb_ms:?}");
}

#[test]
#[ignore = "会启动真实 ffprobe/ffmpeg 子进程；CI 用 --include-ignored 运行"]
fn player_presents_paced_frames_and_loops() {
    if skip_without_ffmpeg() {
        return;
    }
    let mut player = VideoPlayer::open(
        &tiny(),
        PlayerOptions {
            looping: true,
            ..PlayerOptions::default()
        },
    )
    .expect("打开 tiny");
    assert_eq!((player.width(), player.height()), (320, 180));
    assert!(!player.has_alpha());

    let start = Instant::now();
    let mut presented = 0u64;
    while start.elapsed() < Duration::from_millis(1500) {
        if player.tick().is_some() {
            presented += 1;
        }
        thread::sleep(Duration::from_millis(4));
    }
    let status = player.status();
    eprintln!(
        "player tiny status: presented={presented} status={status:?} frame_drops={}",
        status.frames_dropped
    );
    assert!(
        status.frames_presented >= 8,
        "1.5s 内至少应呈现 8 帧（10fps + loop），实际 {}",
        status.frames_presented
    );
    // 1.5 s @10 fps ≈ 15 帧；慢机器允许掉一些，但不能掉一半以上。
    assert!(
        status.frames_dropped <= status.frames_presented,
        "掉帧 {} 不应超过呈现 {}",
        status.frames_dropped,
        status.frames_presented
    );
    assert!(status.startup_ms.is_some());
}

#[test]
#[ignore = "会启动真实 ffprobe/ffmpeg 子进程；CI 用 --include-ignored 运行"]
fn player_seek_reanchors_clock() {
    if skip_without_ffmpeg() {
        return;
    }
    let mut player = VideoPlayer::open(
        &tiny(),
        PlayerOptions {
            start_paused: true,
            ..PlayerOptions::default()
        },
    )
    .expect("打开 tiny");
    assert!(
        wait_for_presented(&mut player, 1, Duration::from_secs(5)),
        "首帧超时"
    );

    player.seek_ms(500);
    let before = player.status().frames_presented;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut new_frame = false;
    while Instant::now() < deadline {
        if player.tick().is_some() {
            new_frame = true;
            break;
        }
        thread::sleep(Duration::from_millis(4));
    }
    assert!(new_frame, "seek 后应有新帧");
    let status = player.status();
    assert!(status.frames_presented > before, "seek 后呈现数应增加");
    assert!(
        (400.0..=700.0).contains(&status.position_ms),
        "seek 后位置应接近 500ms，实际 {}",
        status.position_ms
    );
}

#[test]
#[ignore = "会启动真实 ffprobe/ffmpeg 子进程；CI 用 --include-ignored 运行"]
fn player_preserves_vp9_alpha_pixels() {
    let mut player = VideoPlayer::open(
        &alpha_vp9(),
        PlayerOptions {
            start_paused: true,
            ..PlayerOptions::default()
        },
    )
    .expect("打开 VP9 alpha");
    assert!(player.has_alpha());
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut transparent = 0usize;
    let mut opaque = 0usize;
    while Instant::now() < deadline && transparent == 0 {
        if let Some(image) = player.tick() {
            assert_eq!(image.size, [1280, 720]);
            transparent = image.pixels.iter().filter(|pixel| pixel.a() == 0).count();
            opaque = image.pixels.iter().filter(|pixel| pixel.a() == 255).count();
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(transparent > 0, "解码后的 ColorImage 应有透明像素");
    assert!(opaque > 0, "解码后的 ColorImage 应有不透明主体");
    eprintln!("alpha frame: transparent={transparent} opaque={opaque}");

    let status = player.status();
    assert_eq!(status.pts_fallback_frames, 0, "showinfo PTS 解析不应回退");
}

#[test]
#[ignore = "会启动真实 ffprobe/ffmpeg 子进程；CI 用 --include-ignored 运行"]
fn bench_decode_reports_throughput() {
    if skip_without_ffmpeg() {
        return;
    }
    let report = bench_decode(&tiny(), Some(5)).expect("tiny 基准");
    assert_eq!(report.frames, 5);
    assert_eq!((report.width, report.height), (320, 180));
    assert!(
        report.decode_fps > 10.0,
        "解码应快于实时: {}",
        report.decode_fps
    );
    assert!(report.first_frame_ms > 0.0);
    assert_eq!(report.pts_fallback_frames, 0);
    eprintln!("bench: {}", serde_json::to_string(&report).unwrap());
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
