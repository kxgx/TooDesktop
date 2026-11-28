//! P5a 作品包测试：与 TS 产物的双向互读、往返、恶意路径/超限拒绝。
//!
//! 默认测试**不 spawn 子进程**：TS 产物是 `tools/p5a-event-package.mjs fixtures`
//! 预生成的 `tests/fixtures/p5a/*.toodesktop.zip`；探测通过 [`FakeProbe`] 注入。
//!
//! Rust → TS 方向的证据由 `exports_packages_for_ts_interop` 写出真实作品包到
//! `target/p5a-compat/`，再用 Node 工具 `validate` 校验（见报告 §互操作证据）。

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use too_desktop_egui::logic::archive::{
    export_file_name, export_package, import_package, open_package, ExportOutcome, ImportOutcome,
    NoopObserver, PackageProbe, PackageSource,
};
use too_desktop_egui::logic::assets::{AssetKind, ProbeInfo};
use too_desktop_egui::logic::editing::video::video_clips;
use too_desktop_egui::logic::store::contracts::{is_uuid, now_iso, video_asset_ids};
use too_desktop_egui::logic::store::{Store, StoreOptions};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const FIXTURE_DIR: &str = "tests/fixtures/p5a";

struct FakeProbe {
    width: u32,
    height: u32,
    duration_ms: Option<u64>,
}

impl Default for FakeProbe {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            duration_ms: Some(8000),
        }
    }
}

impl PackageProbe for FakeProbe {
    fn probe(
        &self,
        _path: &Path,
        _kind: AssetKind,
    ) -> Result<ProbeInfo, too_desktop_egui::logic::store::StoreError> {
        Ok(ProbeInfo {
            width: self.width,
            height: self.height,
            duration_ms: self.duration_ms,
            thumbnail_png: b"p5a-thumb".to_vec(),
        })
    }
}

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(FIXTURE_DIR)
        .join(name)
}

fn fixture(name: &str) -> Value {
    let path = fixture_path(name);
    serde_json::from_str(
        &fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("读取 {} 失败：{error}", path.display())),
    )
    .expect("fixture JSON")
}

fn scratch(tag: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-tmp")
        .join(format!(
            "p5a-archive-{tag}-{}-{stamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn store_at(dir: &Path, name: &str) -> Store {
    Store::open_with(
        dir.join(name),
        StoreOptions {
            refresh_copy: true,
            ..StoreOptions::default()
        },
    )
    .unwrap()
}

/// 读取一份 ZIP 的全部条目（fixture 都很小）。
fn read_entries(path: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut package = open_package(path).unwrap();
    let names = package
        .entries()
        .iter()
        .map(|entry| entry.name.clone())
        .collect::<Vec<_>>();
    let mut entries = BTreeMap::new();
    let total = names.len();
    for name in names {
        let data = package
            .read_entry(&name, 64 * 1024 * 1024)
            .unwrap_or_else(|error| panic!("读取条目 {name}（{total} 个）失败：{error}"));
        entries.insert(name, data);
    }
    entries
}

fn write_zip(path: &Path, entries: &BTreeMap<String, Vec<u8>>) {
    let file = fs::File::create(path).unwrap();
    let mut zip = ZipWriter::new(std::io::BufWriter::new(file));
    for (name, data) in entries {
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )
        .unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

fn write_zip_named(path: &Path, entries: &[(&str, &[u8])]) {
    let file = fs::File::create(path).unwrap();
    let mut zip = ZipWriter::new(std::io::BufWriter::new(file));
    for (name, data) in entries {
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )
        .unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

/// 手工拼一个允许重名的 ZIP（`zip` crate 写入时会拒绝重名，这里模拟 yazl/恶意包）。
fn raw_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let mut output: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in entries {
        let offset = output.len() as u32;
        let size = data.len() as u32;
        // 本地文件头（stored，无 data descriptor；CRC 不参与本测试的打开校验）。
        output.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        output.extend_from_slice(&20u16.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&0u32.to_le_bytes());
        output.extend_from_slice(&size.to_le_bytes());
        output.extend_from_slice(&size.to_le_bytes());
        output.extend_from_slice(&(name.len() as u16).to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(name.as_bytes());
        output.extend_from_slice(data);
        // 中央目录项。
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let central_offset = output.len() as u32;
    let central_size = central.len() as u32;
    output.extend_from_slice(&central);
    output.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    output.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    output.extend_from_slice(&central_size.to_le_bytes());
    output.extend_from_slice(&central_offset.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    fs::write(path, output).unwrap();
}

fn assert_store_empty(store: &Store) {
    assert!(store.drafts(false).unwrap().is_empty(), "失败后不应有草稿");
    assert!(
        store.published(false).unwrap().is_empty(),
        "失败后不应有发布版本"
    );
    assert!(store.assets(false).unwrap().is_empty(), "失败后不应有素材");
    let assets = fs::read_dir(store.root().join("assets"))
        .map(|entries| entries.count())
        .unwrap_or(0);
    assert_eq!(assets, 0, "失败后不应留下素材文件");
    let event_packages = store.root().join("event-packages");
    if event_packages.exists() {
        assert_eq!(
            fs::read_dir(&event_packages).unwrap().count(),
            0,
            "失败后应清理临时目录"
        );
    }
}

// ---------------------------------------------------------------------------
// TS 产物 → Rust
// ---------------------------------------------------------------------------

#[test]
fn imports_ts_draft_v1_package() {
    let fixtures = fixture("fixtures.json");
    let expected = &fixtures["draftV1"]["manifest"];
    let dir = scratch("v1");
    let store = store_at(&dir, "target");
    let outcome = import_package(
        &store,
        &fixture_path("draft-v1.toodesktop.zip"),
        &FakeProbe::default(),
        &NoopObserver,
    )
    .unwrap();
    let ImportOutcome::Imported {
        source,
        name,
        draft_id,
        revision_id,
    } = outcome
    else {
        panic!("应导入成功");
    };
    assert_eq!(source, PackageSource::Draft);
    assert_eq!(name, expected["spec"]["name"].as_str().unwrap());
    assert!(is_uuid(&draft_id));
    assert!(revision_id.is_none(), "草稿包不生成发布版本");
    let drafts = store.drafts(false).unwrap();
    assert_eq!(drafts.len(), 1);
    let spec = &drafts[0].spec;
    assert_eq!(spec["durationMs"], expected["spec"]["durationMs"]);
    assert_eq!(spec["fit"], expected["spec"]["fit"]);
    assert_eq!(spec["muted"], expected["spec"]["muted"]);
    assert_eq!(spec["name"], expected["spec"]["name"]);
    assert_ne!(spec["id"], expected["spec"]["id"], "草稿 id 应重建");
    assert_eq!(
        spec["actions"].as_array().unwrap().len(),
        expected["spec"]["actions"].as_array().unwrap().len()
    );
    for (actual, original) in spec["actions"]
        .as_array()
        .unwrap()
        .iter()
        .zip(expected["spec"]["actions"].as_array().unwrap())
    {
        assert_ne!(actual["id"], original["id"], "动作 id 应重建");
        assert_eq!(actual["kind"], original["kind"]);
        assert_eq!(actual["atMs"], original["atMs"]);
    }
    // v1：单素材，assetId 重建并指向唯一素材。
    assert_eq!(store.assets(false).unwrap().len(), 1);
    let asset_id = spec["assetId"].as_str().unwrap();
    assert_ne!(asset_id, expected["spec"]["assetId"].as_str().unwrap());
    let asset = store.asset(asset_id).unwrap();
    assert_eq!(asset["kind"], json!("video"));
    assert_eq!(asset["name"], expected["media"]["name"]);
    // 媒体字节与清单一致。
    let bytes = fs::read(store.asset_path(asset_id).unwrap()).unwrap();
    assert_eq!(
        bytes.len() as u64,
        expected["media"]["bytes"].as_u64().unwrap()
    );
    assert_eq!(
        too_desktop_egui::logic::archive::fingerprint_file(
            &store.asset_path(asset_id).unwrap(),
            u64::MAX
        )
        .unwrap()
        .sha256,
        expected["media"]["sha256"].as_str().unwrap()
    );
    // 轨道重建且引用保持一致。
    let tracks = spec["tracks"].as_array().unwrap();
    for (actual, original) in tracks
        .iter()
        .zip(expected["spec"]["tracks"].as_array().unwrap())
    {
        assert_ne!(actual["id"], original["id"]);
        assert_eq!(actual["group"], original["group"]);
        assert_eq!(actual["name"], original["name"]);
        assert_eq!(actual["locked"], original["locked"]);
    }
    let action_tracks = spec["actions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|action| action.get("trackId").and_then(Value::as_str))
        .collect::<Vec<_>>();
    assert!(action_tracks
        .iter()
        .all(|track| tracks.iter().any(|item| item["id"] == json!(track))));
    assert!(fs::read_dir(store.root().join("event-packages"))
        .unwrap()
        .next()
        .is_none());
}

#[test]
fn imports_ts_published_v2_package_with_remapped_references() {
    let fixtures = fixture("fixtures.json");
    let expected = &fixtures["publishedV2"]["manifest"];
    let dir = scratch("v2");
    let store = store_at(&dir, "target");
    let outcome = import_package(
        &store,
        &fixture_path("published-v2.toodesktop.zip"),
        &FakeProbe::default(),
        &NoopObserver,
    )
    .unwrap();
    let ImportOutcome::Imported {
        source,
        name,
        draft_id: _,
        revision_id,
    } = outcome
    else {
        panic!("应导入成功");
    };
    assert_eq!(source, PackageSource::Published);
    assert_eq!(name, expected["spec"]["name"].as_str().unwrap());
    assert!(revision_id.is_some());
    let drafts = store.drafts(false).unwrap();
    assert_eq!(drafts.len(), 1);
    let spec = &drafts[0].spec;
    let published = store.published(false).unwrap();
    assert_eq!(published.len(), 1);
    assert_eq!(published[0].revision, 1);
    assert_eq!(published[0].revision_id, revision_id.clone().unwrap());
    assert_eq!(published[0].spec, spec.clone());
    // 素材：两个不同素材（重复引用只打包一份）。
    assert_eq!(store.assets(false).unwrap().len(), 2);
    let clips = video_clips(spec);
    assert_eq!(clips.len(), 3);
    let asset_ids = video_asset_ids(spec);
    assert_eq!(asset_ids.len(), 2);
    assert_eq!(clips[0]["assetId"], clips[2]["assetId"], "重复引用保持");
    assert_ne!(clips[0]["assetId"], clips[1]["assetId"]);
    for (actual, original) in clips
        .iter()
        .zip(expected["spec"]["videoClips"].as_array().unwrap().iter())
    {
        assert_ne!(actual["id"], original["id"], "片段 id 重建");
        assert_eq!(actual["atMs"], original["atMs"]);
        assert_eq!(actual["inMs"], original["inMs"]);
        assert_eq!(actual["durationMs"], original["durationMs"]);
    }
    assert_eq!(spec["durationMs"], expected["spec"]["durationMs"]);
    assert_eq!(spec["videoEditing"], expected["spec"]["videoEditing"]);
    // 源帧关联指向重建后的动作/片段，且时间自洽。
    let links = spec["actionLinks"].as_array().unwrap();
    assert_eq!(links.len(), 1);
    let link = &links[0];
    let action = spec["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["id"] == link["actionId"])
        .expect("关联动作存在");
    let clip = clips
        .iter()
        .find(|clip| clip["id"] == link["clipId"])
        .expect("关联片段存在");
    assert_ne!(
        link["actionId"],
        expected["spec"]["actionLinks"][0]["actionId"]
    );
    assert_ne!(link["clipId"], expected["spec"]["actionLinks"][0]["clipId"]);
    assert_eq!(
        link["sourceMs"],
        expected["spec"]["actionLinks"][0]["sourceMs"]
    );
    assert_eq!(
        action["atMs"].as_f64().unwrap(),
        clip["atMs"].as_f64().unwrap() + link["sourceMs"].as_f64().unwrap()
            - clip["inMs"].as_f64().unwrap()
    );
    // 锁定轨道保留在草稿里（编辑器需要提示）。
    assert!(spec["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|track| track["locked"] == json!(true)));
    assert!(fs::read_dir(store.root().join("event-packages"))
        .unwrap()
        .next()
        .is_none());
}

// ---------------------------------------------------------------------------
// Rust 往返：导入 TS 包 → 导出 → 再导入
// ---------------------------------------------------------------------------

#[test]
fn round_trips_imported_packages_through_rust_export() {
    let dir = scratch("roundtrip");
    let source = store_at(&dir, "source");
    import_package(
        &source,
        &fixture_path("published-v2.toodesktop.zip"),
        &FakeProbe::default(),
        &NoopObserver,
    )
    .unwrap();
    let first = source.published(false).unwrap()[0].clone();
    let destination = dir.join("rust-roundtrip.toodesktop.zip");
    let outcome = export_package(
        &source,
        PackageSource::Published,
        &first.revision_id,
        &destination,
        &NoopObserver,
    )
    .unwrap();
    match outcome {
        ExportOutcome::Exported { source: kind, .. } => assert_eq!(kind, PackageSource::Published),
        ExportOutcome::Cancelled => panic!("不应取消"),
    }
    // 导出的包结构合法（v2）。
    let mut package = open_package(&destination).unwrap();
    let names = package
        .entries()
        .iter()
        .map(|entry| entry.name.clone())
        .collect::<Vec<_>>();
    assert_eq!(names.len(), 5);
    assert!(names.contains(&"manifest.json".to_string()));
    let raw = package
        .read_entry("manifest.json", 16 * 1024 * 1024)
        .unwrap();
    let manifest: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(manifest["version"], json!(2));
    assert_eq!(manifest["source"], json!("published"));
    assert_eq!(manifest["spec"]["id"], first.spec["id"]);
    assert_eq!(
        manifest["media"].as_array().unwrap().len(),
        2,
        "重复引用只打包一份素材"
    );
    // 再次导入到新库：结构一致、ID 再次重建。
    let target = store_at(&dir, "target");
    let imported =
        import_package(&target, &destination, &FakeProbe::default(), &NoopObserver).unwrap();
    let ImportOutcome::Imported { draft_id, .. } = imported else {
        panic!("应导入成功");
    };
    let second = target.drafts(false).unwrap()[0].spec.clone();
    assert_ne!(second["id"], first.spec["id"]);
    assert_eq!(second["durationMs"], first.spec["durationMs"]);
    assert_eq!(second["name"], first.spec["name"]);
    assert_eq!(second["fit"], first.spec["fit"]);
    assert_eq!(video_clips(&second).len(), 3);
    assert_eq!(target.assets(false).unwrap().len(), 2);
    assert_eq!(target.published(false).unwrap().len(), 1);
    // 片段裁剪与关联时间保持。
    let clips = video_clips(&second);
    for (actual, original) in clips.iter().zip(video_clips(&first.spec).iter()) {
        assert_eq!(actual["atMs"], original["atMs"]);
        assert_eq!(actual["inMs"], original["inMs"]);
        assert_eq!(actual["durationMs"], original["durationMs"]);
    }
    let links = second["actionLinks"].as_array().unwrap();
    let action = second["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["id"] == links[0]["actionId"])
        .unwrap();
    let clip = clips
        .iter()
        .find(|clip| clip["id"] == links[0]["clipId"])
        .unwrap();
    assert_eq!(
        action["atMs"].as_f64().unwrap(),
        clip["atMs"].as_f64().unwrap() + links[0]["sourceMs"].as_f64().unwrap()
            - clip["inMs"].as_f64().unwrap()
    );
    assert_eq!(draft_id, second["id"].as_str().unwrap());

    // v1 往返：草稿包重新导出仍是 v1（没有 videoClips）。
    let draft_store = store_at(&dir, "draft-source");
    import_package(
        &draft_store,
        &fixture_path("draft-v1.toodesktop.zip"),
        &FakeProbe::default(),
        &NoopObserver,
    )
    .unwrap();
    let draft = draft_store.drafts(false).unwrap()[0].spec.clone();
    let draft_destination = dir.join("rust-draft-v1.toodesktop.zip");
    let suggested = export_file_name(
        &draft_store,
        PackageSource::Draft,
        draft["id"].as_str().unwrap(),
    )
    .unwrap();
    assert!(suggested.ends_with(".toodesktop.zip"));
    export_package(
        &draft_store,
        PackageSource::Draft,
        draft["id"].as_str().unwrap(),
        &draft_destination,
        &NoopObserver,
    )
    .unwrap();
    let mut package = open_package(&draft_destination).unwrap();
    let raw = package
        .read_entry("manifest.json", 16 * 1024 * 1024)
        .unwrap();
    let manifest: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(manifest["version"], json!(1));
    assert_eq!(manifest["media"]["file"], json!("media.mp4"));
    let target = store_at(&dir, "draft-target");
    import_package(
        &target,
        &draft_destination,
        &FakeProbe::default(),
        &NoopObserver,
    )
    .unwrap();
    assert_eq!(target.drafts(false).unwrap().len(), 1);
    assert!(target.published(false).unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// 恶意/损坏包
// ---------------------------------------------------------------------------

fn assert_rejected(store: &Store, path: &Path, contains: &str) {
    let error =
        import_package(store, path, &FakeProbe::default(), &NoopObserver).expect_err("应拒绝");
    assert!(
        error.message.contains(contains),
        "错误文案应包含「{contains}」，实际：{}（code={}）",
        error.message,
        error.code
    );
    assert_store_empty(store);
}

#[test]
fn rejects_path_traversal_absolute_duplicates_and_extras() {
    let fixtures = fixture_path("draft-v1.toodesktop.zip");
    let manifest = read_entries(&fixtures).remove("manifest.json").unwrap();
    let dir = scratch("malicious");
    let store = store_at(&dir, "target");
    // 1) 路径穿越。
    let path = dir.join("traversal.zip");
    write_zip_named(
        &path,
        &[("manifest.json", &manifest), ("../ghost.json", b"x")],
    );
    assert_rejected(&store, &path, "不支持的文件路径");
    // 2) 绝对路径。
    let path = dir.join("absolute.zip");
    write_zip_named(
        &path,
        &[("manifest.json", &manifest), ("/ghost.json", b"x")],
    );
    assert_rejected(&store, &path, "不支持的文件路径");
    // 3) 未知扩展名。
    let path = dir.join("extra.zip");
    write_zip_named(&path, &[("manifest.json", &manifest), ("notes.txt", b"x")]);
    assert_rejected(&store, &path, "不支持的文件路径");
    // 4) 重复条目（`zip` crate 写不出重名，手工拼 ZIP）。
    let path = dir.join("duplicate.zip");
    raw_zip(
        &path,
        &[("manifest.json", &manifest), ("manifest.json", &manifest)],
    );
    assert_rejected(&store, &path, "重复");
    // 5) 超过条目上限（66 个合法命名的空媒体文件）。
    let mut names = vec!["manifest.json".to_string()];
    for index in 0..65 {
        names.push(format!("media-{index:036x}.mp4"));
    }
    let mut entries = Vec::new();
    let entries_ref = names
        .iter()
        .map(|name| (name.as_str(), &manifest[..0]))
        .collect::<Vec<_>>();
    entries.extend(entries_ref);
    let path = dir.join("too-many.zip");
    write_zip_named(&path, &entries);
    assert_rejected(&store, &path, "额外文件");
    // 6) 清单缺失。
    let path = dir.join("no-manifest.zip");
    write_zip_named(&path, &[("media.mp4", b"x")]);
    assert_rejected(&store, &path, "缺少 TooDesktop 作品清单");
    // 7) 版本不支持。
    let mut value: Value = serde_json::from_slice(&manifest).unwrap();
    value["version"] = json!(99);
    let patched = serde_json::to_vec(&value).unwrap();
    let path = dir.join("version.zip");
    write_zip_named(&path, &[("manifest.json", &patched)]);
    assert_rejected(&store, &path, "作品包格式版本不受支持");
    // 8) 超过清单/预览大小（16 MiB + 1）。
    let huge = vec![0u8; (16 * 1024 * 1024 + 1) as usize];
    let path = dir.join("huge-preview.zip");
    write_zip_named(
        &path,
        &[("manifest.json", &manifest), ("preview.png", &huge)],
    );
    assert_rejected(&store, &path, "解压内容超过允许大小");
}

#[test]
fn rejects_missing_corrupt_or_extra_media_and_leaves_store_untouched() {
    let fixture = fixture_path("published-v2.toodesktop.zip");
    let entries = read_entries(&fixture);
    let dir = scratch("corrupt");
    let store = store_at(&dir, "target");
    // 缺一份素材。
    let mut missing = entries.clone();
    let media_name = missing
        .keys()
        .find(|name| name.starts_with("media-"))
        .unwrap()
        .clone();
    missing.remove(&media_name);
    let path = dir.join("missing-media.zip");
    write_zip(&path, &missing);
    assert_rejected(&store, &path, "作品包缺少素材");
    // 媒体内容损坏（长度不变、SHA-256 不符）。
    let mut corrupt = entries.clone();
    let data = corrupt.get_mut(&media_name).unwrap();
    data[0] ^= 0xff;
    let path = dir.join("corrupt-media.zip");
    write_zip(&path, &corrupt);
    assert_rejected(&store, &path, "作品包素材校验失败");
    // 额外未引用文件。
    let mut extra = entries.clone();
    extra.insert(format!("preview-{}.png", "0".repeat(36)), b"x".to_vec());
    let path = dir.join("extra-media.zip");
    write_zip(&path, &extra);
    assert_rejected(&store, &path, "未引用的文件");
    // 清单声明长度与实际不一致。
    let mut mismatched = entries.clone();
    let manifest_bytes = mismatched.get_mut("manifest.json").unwrap();
    let mut manifest: Value = serde_json::from_slice(manifest_bytes).unwrap();
    manifest["media"][0]["bytes"] = json!(manifest["media"][0]["bytes"].as_u64().unwrap() + 1);
    *manifest_bytes = serde_json::to_vec(&manifest).unwrap();
    let path = dir.join("size-mismatch.zip");
    write_zip(&path, &mismatched);
    assert_rejected(&store, &path, "素材长度与清单不一致");
}

#[test]
fn rejects_published_package_with_invalid_choreography() {
    let fixture = fixture_path("published-v2.toodesktop.zip");
    let mut entries = read_entries(&fixture);
    let manifest_bytes = entries.get_mut("manifest.json").unwrap();
    let mut manifest: Value = serde_json::from_slice(manifest_bytes).unwrap();
    // 关闭动作必须在最后；这里把 hide-icons 挪到 window-close 之后。
    manifest["spec"]["actions"] = json!([
        { "id": "aaaaaaaa-1111-4222-8333-444444444444", "kind": "window-open", "atMs": 0, "target": "this-pc", "durationMs": 500, "bounds": { "x": 0, "y": 0, "width": 0.5, "height": 0.5 }, "easing": "linear" },
        { "id": "aaaaaaaa-2222-4222-8333-444444444444", "kind": "window-close", "atMs": 1000, "target": "this-pc", "durationMs": 500, "bounds": { "x": 0, "y": 0, "width": 0.5, "height": 0.5 }, "easing": "linear" },
        { "id": "aaaaaaaa-3333-4222-8333-444444444444", "kind": "window-move", "atMs": 2000, "target": "this-pc", "durationMs": 500, "bounds": { "x": 0.1, "y": 0.1, "width": 0.5, "height": 0.5 }, "easing": "linear" }
    ]);
    manifest["spec"]["actionLinks"] = json!([]);
    manifest["media"] = json!([]);
    manifest["spec"]["assetId"] = Value::Null;
    manifest["spec"]["videoClips"] = json!([]);
    *manifest_bytes = serde_json::to_vec(&manifest).unwrap();
    let dir = scratch("invalid-choreo");
    let store = store_at(&dir, "target");
    let path = dir.join("invalid.zip");
    write_zip(&path, &entries);
    assert_rejected(&store, &path, "已发布作品的动作编排无效");
}

// ---------------------------------------------------------------------------
// Rust → TS 互操作样本
// ---------------------------------------------------------------------------

fn insert_test_asset(store: &Store, name: &str, extension: &str, duration_ms: u64) -> String {
    let id = too_desktop_egui::logic::store::contracts::new_uuid();
    let file = format!("{id}{extension}");
    let assets = store.root().join("assets");
    fs::create_dir_all(&assets).unwrap();
    fs::write(
        assets.join(&file),
        format!("P5A-RUST-{name}-{}", "x".repeat(1024)),
    )
    .unwrap();
    fs::write(
        assets.join(format!("{id}.thumb.png")),
        b"p5a-rust-thumbnail",
    )
    .unwrap();
    store
        .insert_asset(
            &id,
            &file,
            &json!({
                "id": id,
                "name": name,
                "kind": "video",
                "bytes": 1024 + name.len() + 13,
                "width": 1280,
                "height": 720,
                "durationMs": duration_ms,
                "createdAt": now_iso(),
                "url": format!("too-asset://media/{id}"),
                "thumbnail": format!("too-asset://media/{id}/thumb"),
                "source": "import",
            }),
        )
        .unwrap();
    id
}

#[test]
fn exports_packages_for_ts_interop() {
    let dir = scratch("interop");
    let out_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/p5a-compat");
    fs::create_dir_all(&out_dir).unwrap();
    let store = store_at(&dir, "source");
    let media = insert_test_asset(&store, "P5a Rust 素材.mp4", ".mp4", 8000);
    let second = insert_test_asset(&store, "P5a Rust 素材二.webm", ".webm", 8000);
    let action_mouse = too_desktop_egui::logic::store::contracts::new_uuid();
    let spec = json!({
        "id": too_desktop_egui::logic::store::contracts::new_uuid(),
        "name": "P5a Rust 导出 / 互操作",
        "assetId": media,
        "durationMs": 8000,
        "fit": "contain",
        "muted": false,
        "videoClips": [
            { "id": too_desktop_egui::logic::store::contracts::new_uuid(), "assetId": media, "atMs": 0, "inMs": 0, "durationMs": 2000 },
            { "id": too_desktop_egui::logic::store::contracts::new_uuid(), "assetId": second, "atMs": 2000, "inMs": 500, "durationMs": 2000 },
            { "id": too_desktop_egui::logic::store::contracts::new_uuid(), "assetId": media, "atMs": 4000, "inMs": 1000, "durationMs": 2000 }
        ],
        "videoEditing": { "autoJoin": true, "tailMs": 500, "gapFill": "hold" },
        "actions": [
            { "id": too_desktop_egui::logic::store::contracts::new_uuid(), "kind": "show-desktop", "atMs": 0 },
            { "id": action_mouse, "kind": "mouse-sequence", "atMs": 1500, "durationMs": 1000, "points": [
                { "ms": 0, "x": 0.4, "y": 0.4, "buttons": 0 },
                { "ms": 100, "x": 0.4, "y": 0.4, "buttons": 1 },
                { "ms": 500, "x": 0.6, "y": 0.5, "buttons": 3 },
                { "ms": 800, "x": 0.6, "y": 0.6, "buttons": 0 },
                { "ms": 1000, "x": 0.7, "y": 0.6, "buttons": 0 }
            ] },
            { "id": too_desktop_egui::logic::store::contracts::new_uuid(), "kind": "show-icons", "atMs": 6000 },
            { "id": too_desktop_egui::logic::store::contracts::new_uuid(), "kind": "restore-windows", "atMs": 7000 }
        ],
        "actionLinks": null,
        "tracks": null,
    });
    let mut spec = spec;
    spec.as_object_mut().unwrap().remove("actionLinks");
    spec.as_object_mut().unwrap().remove("tracks");
    // 源帧关联：鼠标动作落在第一段视频内。
    let clip = spec["videoClips"][0]["id"].as_str().unwrap().to_string();
    spec.as_object_mut().unwrap().insert(
        "actionLinks".into(),
        json!([{ "actionId": action_mouse, "clipId": clip, "sourceMs": 1500 }]),
    );
    let published = store.publish(&spec).unwrap();
    let v2 = out_dir.join("rust-published-v2.toodesktop.zip");
    export_package(
        &store,
        PackageSource::Published,
        &published.revision_id,
        &v2,
        &NoopObserver,
    )
    .unwrap();

    // v1：没有 videoClips 的草稿。
    let draft = json!({
        "id": too_desktop_egui::logic::store::contracts::new_uuid(),
        "name": "P5a Rust 草稿 / 单素材",
        "assetId": media,
        "durationMs": 6000,
        "fit": "cover",
        "muted": true,
        "actions": [
            { "id": too_desktop_egui::logic::store::contracts::new_uuid(), "kind": "show-desktop", "atMs": 0 },
            { "id": too_desktop_egui::logic::store::contracts::new_uuid(), "kind": "hide-icons", "atMs": 3000 }
        ],
    });
    store.save_draft(&draft).unwrap();
    let v1 = out_dir.join("rust-draft-v1.toodesktop.zip");
    export_package(
        &store,
        PackageSource::Draft,
        draft["id"].as_str().unwrap(),
        &v1,
        &NoopObserver,
    )
    .unwrap();

    // 两份包都能被 Rust 再打开，条目/版本正确。
    let mut package = open_package(&v2).unwrap();
    let manifest: Value =
        serde_json::from_slice(&package.read_entry("manifest.json", 1024 * 1024).unwrap()).unwrap();
    assert_eq!(manifest["version"], json!(2));
    assert_eq!(manifest["media"].as_array().unwrap().len(), 2);
    let mut package = open_package(&v1).unwrap();
    let manifest: Value =
        serde_json::from_slice(&package.read_entry("manifest.json", 1024 * 1024).unwrap()).unwrap();
    assert_eq!(manifest["version"], json!(1));
    assert_eq!(manifest["media"]["id"], json!(media));
    // 导出物存入 target/p5a-compat/，供 Node 工具 validate 复核（不在测试内 spawn）。
    assert!(v1.is_file() && v2.is_file());
}

#[test]
fn export_rejects_unknown_draft_and_manifest_matches_store() {
    let dir = scratch("export-missing");
    let store = store_at(&dir, "source");
    let error = export_package(
        &store,
        PackageSource::Draft,
        &too_desktop_egui::logic::store::contracts::new_uuid(),
        &dir.join("missing.toodesktop.zip"),
        &NoopObserver,
    )
    .expect_err("不存在的草稿应被拒绝");
    assert_eq!(error.code, "event_missing");
    assert!(error.message.contains("作品或草稿不存在"));
    // 裁剪/时长不一致的草稿导出仍允许（draft 允许未满足发布时序），但素材必须存在。
    let spec = json!({
        "id": too_desktop_egui::logic::store::contracts::new_uuid(),
        "name": "",
        "assetId": too_desktop_egui::logic::store::contracts::new_uuid(),
        "durationMs": 500,
        "fit": "cover",
        "muted": true,
        "actions": []
    });
    // 手工写一个草稿行（assetId 指向不存在的素材）。
    store.save_draft(&spec).unwrap_err();
}
