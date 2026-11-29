//! P9 真实链路验收（默认 `#[ignore]`）：壁纸库应用/停止 + 衣橱添加视频/设为桌面。
//!
//! **默认测试不 spawn**：本文件只有一个 `#[ignore]` 用例。手动运行：
//!
//! ```powershell
//! $env:SKIA_BINARIES_URL="file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz"
//! cargo test --test p9_wallpaper_wardrobe -- --ignored --nocapture
//! ```
//!
//! 缺 Lively 壁纸引擎或原生交互运行器时打印 `skip:` 后返回（与 P4a 的
//! `#[ignore]` 真机用例同一口径）。视频由本机 ffmpeg 现场生成；没有 ffmpeg 时
//! 跳过衣橱视频段，但仍验证壁纸应用/停止与装扮日常的应用。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use too_desktop_egui::desktop_media::DesktopMedia;
use too_desktop_egui::logic::assets::AssetService;
use too_desktop_egui::logic::store::contracts::DesktopMode;
use too_desktop_egui::logic::{lively, native};
use too_desktop_egui::wallpaper_live::WallpaperPort;
use too_desktop_egui::wardrobe_live::WardrobePort;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("仓库根目录")
}

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-tmp")
        .join(format!("p9-real-{tag}-{}-{stamp}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn sample_png() -> Option<PathBuf> {
    let dir = repo_root().join("resources").join("samples");
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
        })
}

fn make_video(path: &Path) -> bool {
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x2a2a2e:s=320x180:d=0.5",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(path)
        .status();
    matches!(status, Ok(status) if status.success()) && path.is_file()
}

#[test]
#[ignore = "真实 DesktopMedia 失败链路（本机无 Lively 时验证上游文案与回滚）"]
fn real_backend_without_lively_reports_upstream_text_and_rolls_back() {
    let Some(sample) = sample_png() else {
        eprintln!("skip: resources/samples 下没有 PNG 样张");
        return;
    };
    if lively::lively_path().is_some() {
        eprintln!("skip: 本机存在 Lively，失败链路请用 TOO_LIVELY_EXE 指向不存在路径复验");
        return;
    }
    let root = temp_root("missing-lively");
    let mut media = DesktopMedia::open(&root).expect("打开真实媒体后端");
    let imported = AssetService::new(media.store())
        .import_file(&sample)
        .expect("导入壁纸样张");
    let error = media.apply(&imported.id).expect_err("缺 Lively 必须失败");
    assert_eq!(error, "找不到 Lively 壁纸引擎，请先运行环境安装");
    assert_eq!(
        media.store().desktop_state().unwrap().active_mode,
        None,
        "失败必须回滚持久化状态"
    );
    assert!(media.current().unwrap().is_none());
    media.close();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[ignore = "真实 Lively + 原生运行器链路；缺运行器/ffmpeg 时跳过"]
fn real_wallpaper_and_wardrobe_chain() {
    if lively::lively_path().is_none() {
        eprintln!("skip: 找不到 Lively 壁纸引擎（.runtime/lively 为空或未安装）");
        return;
    }
    if native::runtime_path().is_none() {
        eprintln!("skip: 找不到原生交互运行器 too-desktop-runtime.exe");
        return;
    }
    let Some(sample) = sample_png() else {
        eprintln!("skip: resources/samples 下没有 PNG 样张");
        return;
    };

    let root = temp_root("chain");
    let mut media = DesktopMedia::open(&root).expect("打开真实媒体后端");

    // 1) 壁纸库：导入样张 → 应用 → Store/宿主回读 → 停止恢复。
    let imported = AssetService::new(media.store())
        .import_file(&sample)
        .expect("导入壁纸样张");
    eprintln!("[p9] 已导入壁纸 {}", imported.id);
    media.apply(&imported.id).expect("真实应用壁纸");
    let current = media
        .current()
        .expect("回读当前壁纸")
        .expect("应有当前壁纸");
    assert_eq!(current.id, imported.id, "Store 中的当前壁纸");
    assert_eq!(
        media.store().desktop_state().unwrap().active_mode,
        Some(DesktopMode::Wallpaper)
    );
    media.stop().expect("停止壁纸");
    assert!(media.current().expect("回读当前壁纸").is_none());
    assert_eq!(media.store().desktop_state().unwrap().active_mode, None);

    // 2) 衣橱：导入视频 → 绑定衬衣 → 设为桌面（日常轮播）→ 停止。
    let video = root.join("daily.mp4");
    if make_video(&video) {
        let videos = media
            .import_and_bind("shirt-v1", &[video.to_string_lossy().into_owned()])
            .expect("导入并绑定日常视频");
        assert_eq!(videos.len(), 1);
        let status = media.status("shirt-v1").expect("日常状态");
        assert_eq!(status.dailies.len(), 1);
        assert!(!status.applied);
        media.apply_outfit("shirt-v1").expect("真实设为桌面");
        let status = media.status("shirt-v1").expect("应用后的日常状态");
        assert!(status.applied, "图零零桌面正在播放本套日常");
        assert_eq!(
            media.store().desktop_state().unwrap().active_mode,
            Some(DesktopMode::Tuling)
        );
        media.stop().expect("停止图零零桌面");
    } else {
        eprintln!("skip: 本机没有可用的 ffmpeg，跳过衣橱视频段（壁纸链路已验证）");
    }

    media.close();
    let _ = std::fs::remove_dir_all(root);
}
