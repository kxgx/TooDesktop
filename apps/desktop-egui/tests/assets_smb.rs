//! SMB/映射盘上的大文件导入（复制 → `.partial` → 改名 → 缩略图 → 删除）。
//!
//! 只在显式请求时运行（`#[ignore]`），且只使用 `TOO_TEST_SMB_DIR` 下新建的独立临时目录，
//! 不读取/修改任何用户数据。数据根也放在 SMB 上，用来验证 R9（SMB 复制/改名）：
//!
//! ```powershell
//! cargo test --test assets_smb -- --include-ignored --nocapture
//! ```
//!
//! 未设置 `TOO_TEST_SMB_DIR`（或目录不存在）时打印跳过原因并成功返回（不阻塞 CI）。

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use too_desktop_egui::logic::assets::AssetService;
use too_desktop_egui::logic::store::{Store, StoreOptions};

/// 网络盘测试目录由环境变量提供（不写死任何环境路径）。
fn smb_root() -> Option<PathBuf> {
    std::env::var_os("TOO_TEST_SMB_DIR").map(PathBuf::from)
}

/// 生成 ~36 MB 的 PNG（3000x3000 RGBA，伪随机像素几乎不可压缩）。
const LARGE_SIDE: u32 = 3000;

/// 无论测试成功失败都清掉自己建的临时目录。
struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn large_png(width: u32, height: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((width as usize) * (height as usize) * 4);
    let mut state = 0x1234_5678u32;
    for _ in 0..(width as usize * height as usize) {
        // 简单 LCG：让 PNG 压缩器几乎压不动，得到真实的大文件。
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let value = state.to_le_bytes();
        pixels.extend_from_slice(&[value[0], value[1], value[2], 0xff]);
    }
    let image = image::RgbaImage::from_raw(width, height, pixels).unwrap();
    let mut cursor = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .unwrap();
    cursor.into_inner()
}

#[test]
#[ignore = "需要 TOO_TEST_SMB_DIR 指向网络盘；会写大文件（只用自己的临时目录）"]
fn smb_large_png_import_copies_renames_and_deletes() {
    let Some(smb_root) = smb_root() else {
        eprintln!("跳过：未设置 TOO_TEST_SMB_DIR");
        return;
    };
    if !smb_root.is_dir() {
        eprintln!("跳过：TOO_TEST_SMB_DIR 不存在");
        return;
    }
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let base = smb_root.join(format!("too-p3-assets-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&base).unwrap();
    let _cleanup = Cleanup(base.clone());
    let data_root = base.join("data");
    std::fs::create_dir_all(&data_root).unwrap();

    let png = large_png(LARGE_SIDE, LARGE_SIDE);
    let source = base.join("大图 3000x3000.png");
    std::fs::write(&source, &png).unwrap();
    let source_size = std::fs::metadata(&source).unwrap().len();
    assert!(
        source_size >= 16 * 1024 * 1024,
        "大文件样本应 ≥16MB，实际 {source_size}"
    );

    let store = Store::open_with(&data_root, StoreOptions::primary()).unwrap();
    let service = AssetService::new(&store);
    let started = Instant::now();
    let asset = service.import_file(&source).expect("SMB 大文件导入");
    let elapsed = started.elapsed();
    assert_eq!(asset.bytes, source_size);
    assert_eq!((asset.width, asset.height), (LARGE_SIDE, LARGE_SIDE));

    let media = data_root.join("assets").join(format!("{}.png", asset.id));
    let thumbnail = data_root
        .join("assets")
        .join(format!("{}.thumb.png", asset.id));
    assert!(media.is_file(), "复制后的素材应在数据根下");
    assert_eq!(std::fs::metadata(&media).unwrap().len(), source_size);
    // 抽查首尾字节，确认不是截断/空文件（不把 36MB 再整体读一遍做比较）。
    let copied = std::fs::read(&media).unwrap();
    assert_eq!(&copied[..4096], &png[..4096]);
    assert_eq!(&copied[copied.len() - 4096..], &png[png.len() - 4096..]);
    assert!(thumbnail.is_file(), "缩略图应写到 SMB 数据根");
    let thumbnail = image::open(&thumbnail).unwrap();
    assert_eq!(thumbnail.width(), 640);
    let partials: Vec<_> = std::fs::read_dir(data_root.join("assets"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".partial"))
        .collect();
    assert!(partials.is_empty(), "改名后不应残留 .partial");

    service.delete(&asset.id).expect("SMB 删除");
    assert!(!media.exists());
    assert!(!thumbnail_path(&data_root, &asset.id).exists());
    assert!(service.assets().unwrap().is_empty());
    eprintln!(
        "SMB 通过：{} bytes, 复制+改名+缩略图+删除 {:?}（{:.1} MB/s）",
        source_size,
        elapsed,
        source_size as f64 / 1024.0 / 1024.0 / elapsed.as_secs_f64().max(0.001)
    );
}

fn thumbnail_path(data_root: &Path, id: &str) -> PathBuf {
    data_root.join("assets").join(format!("{id}.thumb.png"))
}
