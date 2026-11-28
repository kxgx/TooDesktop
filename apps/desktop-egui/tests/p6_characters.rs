//! P6 角色域：schema 与 zod fixture 对照、真实库只读副本、TS 写出的 v2/`.toochar`
//! 互读、CRUD/素材关联/声音/删除清理、命令接线。
//!
//! 默认测试不 spawn、不联网（不导入视频素材：那需要 ffprobe）。

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value};
use too_desktop_egui::logic::assets::AssetService;
use too_desktop_egui::logic::characters::{
    package_contains, read_manifest, Character, CharacterDialogPort, CharacterLibrary,
    MemoryOutfits, OutfitPort,
};
use too_desktop_egui::logic::desktop::{Application, Reply};
use too_desktop_egui::logic::store::{Store, StoreOptions};

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-tmp")
        .join(format!(
            "p6-characters-it-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("p6")
}

fn ok(reply: Reply) -> Value {
    assert!(reply.ok, "命令失败：{reply:?}");
    reply.data.unwrap_or(Value::Null)
}

fn open_app(dir: &Path) -> Application {
    Application::open_with(dir, StoreOptions::primary()).unwrap()
}

/// 固定对话框：保存到 `<dir>/export/<suggested>`，打开返回预设路径。
struct FixedDialog {
    out: PathBuf,
    open: Vec<PathBuf>,
}

impl CharacterDialogPort for FixedDialog {
    fn save(&self, suggested_name: &str) -> Option<PathBuf> {
        std::fs::create_dir_all(&self.out).unwrap();
        Some(self.out.join(suggested_name))
    }

    fn open(&self) -> Vec<PathBuf> {
        self.open.clone()
    }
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

fn write_png(path: &Path, width: u32, height: u32) {
    std::fs::write(path, png_bytes(width, height)).unwrap();
}

/// 6 秒 PCM WAV（16 kHz、单声道、16-bit）。
fn wav_bytes(seconds: f64) -> Vec<u8> {
    let data_len = (seconds * 32_000.0) as u32;
    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&16_000u32.to_le_bytes());
    bytes.extend_from_slice(&32_000u32.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    bytes.resize(44 + data_len as usize, 0);
    bytes
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let a = chunk[0] as u32;
        let b = chunk.get(1).copied().unwrap_or(0) as u32;
        let c = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (a << 16) | (b << 8) | c;
        out.push(ALPHABET[(triple >> 18) as usize & 63] as char);
        out.push(ALPHABET[(triple >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(triple >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[triple as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// 导入一张图片素材，返回素材 id。
fn import_png(app: &Application, dir: &Path, name: &str) -> String {
    let path = dir.join(name);
    write_png(&path, 8, 8);
    AssetService::new(app.store())
        .import_file(&path)
        .unwrap()
        .id
}

/// 以指定 id 放一张图片素材（真实库副本里的引用用固定 id）。
fn seed_image_with_id(store: &Store, id: &str) {
    std::fs::write(
        store.root().join("assets").join(format!("{id}.png")),
        png_bytes(4, 4),
    )
    .unwrap();
    let asset = json!({
        "id": id,
        "name": "图零零.png",
        "kind": "image",
        "bytes": 4,
        "width": 4,
        "height": 4,
        "durationMs": null,
        "createdAt": "2026-11-28T10:00:00.000Z",
        "url": format!("too-asset://media/{id}"),
        "thumbnail": format!("too-asset://media/{id}/thumb"),
        "source": "import"
    });
    let connection = rusqlite::Connection::open(store.path()).unwrap();
    connection
        .execute(
            "INSERT OR REPLACE INTO assets VALUES (?1, ?2, ?3)",
            rusqlite::params![
                id,
                format!("{id}.png"),
                serde_json::to_string(&asset).unwrap()
            ],
        )
        .unwrap();
}

/// 以指定 id 放一个视频素材行（文件是假的；导出不探测，所以不 spawn）。
fn seed_video_with_id(store: &Store, id: &str) {
    std::fs::write(
        store.root().join("assets").join(format!("{id}.mp4")),
        b"fake video",
    )
    .unwrap();
    let asset = json!({
        "id": id,
        "name": "动作.mp4",
        "kind": "video",
        "bytes": 10,
        "width": 640,
        "height": 360,
        "durationMs": 3000,
        "createdAt": "2026-11-28T10:00:00.000Z",
        "url": format!("too-asset://media/{id}"),
        "thumbnail": format!("too-asset://media/{id}/thumb"),
        "source": "import"
    });
    let connection = rusqlite::Connection::open(store.path()).unwrap();
    connection
        .execute(
            "INSERT OR REPLACE INTO assets VALUES (?1, ?2, ?3)",
            rusqlite::params![
                id,
                format!("{id}.mp4"),
                serde_json::to_string(&asset).unwrap()
            ],
        )
        .unwrap();
}

fn draft(name: &str, portrait: &str, avatar: &str) -> Value {
    json!({
        "name": name,
        "portraitAssetId": portrait,
        "avatarAssetId": avatar,
        "card": {
            "persona": "你是小满，喜欢猫。",
            "greeting": "你来啦。",
            "examples": [{"user": "在吗", "reply": "在呀。"}]
        },
        "disclaimerAccepted": true
    })
}

#[test]
fn crud_assets_voice_and_removal_cleanup() {
    let data = temp_dir("crud");
    let mut app = open_app(&data);
    // 首次 snapshot：空白 v2 + backup-r027 一次备份。
    let state = ok(app.handle_json(&json!({"type": "character.snapshot"})));
    assert_eq!(state["list"][0]["id"], "tuling");
    assert_eq!(state["list"][0]["builtin"], true);
    assert_eq!(state["list"].as_array().unwrap().len(), 1);
    assert!(data.join("characters/characters.v2.json").exists());
    assert!(data.join("characters/backup-r027/README.txt").exists());

    let portrait = import_png(&app, &data, "小满.png");
    let avatar = import_png(&app, &data, "小满头像.png");
    let avatar2 = import_png(&app, &data, "小满头像2.png");
    let video = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    seed_video_with_id(app.store(), video);

    // 使用声明必填。
    let mut no_disclaimer = draft("小满", &portrait, &avatar);
    no_disclaimer["disclaimerAccepted"] = json!(false);
    let reply = app.handle_json(&json!({"type": "character.save", "character": no_disclaimer}));
    assert!(!reply.ok);
    assert_eq!(reply.code.as_deref(), Some("invalid_request"));
    assert!(reply.error.unwrap().contains("使用声明"));
    // 内置角色不能改。
    let mut builtin = draft("图零零", &portrait, &avatar);
    builtin["id"] = json!("tuling");
    assert!(
        !app.handle_json(&json!({"type": "character.save", "character": builtin}))
            .ok
    );
    // 素材种类不对。
    let mut wrong_kind = draft("小满", &video, &avatar);
    wrong_kind["disclaimerAccepted"] = json!(true);
    let reply = app.handle_json(&json!({"type": "character.save", "character": wrong_kind}));
    assert!(!reply.ok);
    assert_eq!(reply.code.as_deref(), Some("invalid_media"));

    // 保存 + 读取（名字 trim）。
    let saved = ok(app.handle_json(
        &json!({"type": "character.save", "character": draft(" 小满 ", &portrait, &avatar)}),
    ));
    let id = saved["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("char-"));
    let state = ok(app.handle_json(&json!({"type": "character.snapshot"})));
    assert_eq!(state["characters"][0]["name"], "小满");
    assert_eq!(state["characters"][0]["disclaimerAccepted"], true);
    assert_eq!(state["list"][1]["name"], "小满");
    assert_eq!(state["list"][1]["builtin"], false);
    assert_eq!(state["list"][1]["greeting"], "你来啦。");
    assert_eq!(state["list"][1]["ready"]["persona"], true);
    assert_eq!(state["list"][1]["ready"]["portrait"], true);
    assert!(state["list"][1]["portrait"]
        .as_str()
        .unwrap()
        .starts_with("too-asset://media/"));

    // 更新同一个角色（id 不变、createdAt 保留）。
    let created = state["characters"][0]["createdAt"]
        .as_str()
        .unwrap()
        .to_string();
    let mut update = draft("小满二号", &portrait, &avatar);
    update["id"] = json!(id);
    ok(app.handle_json(&json!({"type": "character.save", "character": update})));
    let state = ok(app.handle_json(&json!({"type": "character.snapshot"})));
    assert_eq!(state["characters"].as_array().unwrap().len(), 1);
    assert_eq!(state["characters"][0]["name"], "小满二号");
    assert_eq!(state["characters"][0]["createdAt"], created);

    // 激活 + 设置（当前角色的设置只能从聊天设置改）。
    ok(app.handle_json(&json!({"type": "character.activate", "id": id})));
    assert_eq!(
        ok(app.handle_json(&json!({"type": "character.snapshot"})))["active"],
        id
    );
    let prefs = json!({
        "useWake": true,
        "wakeWords": ["小满", "你好小满"],
        "wakeCustom": false,
        "speak": true,
        "permission": "confirm",
        "userName": "",
        "userProfile": "",
        "greetings": true,
        "persona": "gentle",
        "customPersona": "",
        "customActions": []
    });
    let reply = app.handle_json(&json!({"type": "character.prefs", "id": id, "prefs": prefs}));
    assert!(!reply.ok);
    assert!(reply.error.unwrap().contains("当前角色的设置"));
    ok(app.handle_json(
        &json!({"type": "character.prefs", "id": "tuling", "prefs": {
            "useWake": false,
            "wakeWords": ["图零零"],
            "wakeCustom": true,
            "speak": false,
            "permission": "chat",
            "userName": "",
            "userProfile": "",
            "greetings": false,
            "persona": "tuling",
            "customPersona": "",
            "customActions": []
        }}),
    ));
    let state = ok(app.handle_json(&json!({"type": "character.snapshot"})));
    assert_eq!(state["prefs"]["tuling"]["useWake"], false);

    // 装扮（桌面状态里）→ 聊天形象。
    let outfit_reply = app.handle_json(&json!({
        "type": "desktop.outfit.custom.save",
        "name": "默认服装",
        "assetId": portrait,
        "characterId": id
    }));
    assert!(outfit_reply.ok, "{outfit_reply:?}");
    let outfit_id = app.store().desktop_state().unwrap().custom_outfits[0]
        .id
        .clone();
    ok(app.handle_json(&json!({
        "type": "character.outfit.look",
        "id": id,
        "outfitId": outfit_id,
        "look": {"idle": [video]}
    })));
    let state = ok(app.handle_json(&json!({"type": "character.snapshot"})));
    assert_eq!(state["outfitLooks"][outfit_id.as_str()]["idle"][0], video);
    assert_eq!(state["list"][1]["outfits"], 1);
    // 别人的装扮不能设。
    assert!(
        !app.handle_json(&json!({
            "type": "character.outfit.look",
            "id": "tuling",
            "outfitId": "not-mine",
            "look": {"idle": []}
        }))
        .ok
    );

    // 使用生成图片：头像换成第二张。
    ok(app.handle_json(
        &json!({"type": "character.image.use", "id": id, "kind": "avatar", "assetId": avatar2}),
    ));
    let state = ok(app.handle_json(&json!({"type": "character.snapshot"})));
    assert_eq!(state["characters"][0]["avatarAssetId"], avatar2);

    // 声音：6 秒 WAV。
    let wav = wav_bytes(6.0);
    let voice = ok(app.handle_json(&json!({
        "type": "character.voice.save",
        "id": id,
        "wav": base64(&wav),
        "name": "小满声音",
        "consent": true
    })));
    let voice_asset = voice["assetId"].as_str().unwrap().to_string();
    let seconds = voice["seconds"].as_f64().unwrap();
    assert!((seconds - 6.0).abs() < 0.01);
    let state = ok(app.handle_json(&json!({"type": "character.snapshot"})));
    assert_eq!(
        state["characters"][0]["voice"]["referenceAssetId"],
        voice_asset
    );
    assert_eq!(state["list"][1]["hasVoice"], true);
    let asset = AssetService::new(app.store()).asset(&voice_asset).unwrap();
    assert_eq!(asset.kind.as_str(), "audio");
    assert_eq!(asset.duration_ms, Some(6000));
    // 太短 / 未确认。
    let short = app.handle_json(&json!({
        "type": "character.voice.save",
        "id": id,
        "wav": base64(&wav_bytes(1.0)),
        "name": "短",
        "consent": true
    }));
    assert!(!short.ok);
    assert_eq!(short.code.as_deref(), Some("invalid_media"));
    assert!(
        !app.handle_json(&json!({
            "type": "character.voice.save",
            "id": id,
            "wav": base64(&wav),
            "name": "小满声音",
            "consent": false
        }))
        .ok
    );

    // 角色/聊天形象用着的素材不能删。
    for asset in [portrait.clone(), video.to_string()] {
        let reply = app.handle_json(&json!({"type": "assets.delete", "id": asset.as_str()}));
        assert!(!reply.ok, "素材 {asset} 应被角色占用拒绝");
        assert_eq!(reply.code.as_deref(), Some("asset_in_use"));
        assert!(reply
            .error
            .unwrap()
            .starts_with("角色“小满二号”正在使用这个素材"));
    }

    // 删除角色：会话指针、显示层消息、记忆一并清理。
    ok(app.handle_json(&json!({"type": "memory.add", "character": id, "text": "我喜欢猫"})));
    let session = "123e4567-e89b-42d3-a456-426614174000";
    ok(app.handle_json(&json!({
        "type": "chat.session.attach",
        "characterId": id,
        "sessionId": session
    })));
    ok(app.handle_json(&json!({
        "type": "chat.session.append",
        "characterId": id,
        "message": {"role": "user", "text": "你好"}
    })));
    assert!(data.join(format!("tuling/session-{id}.json")).exists());
    assert!(data.join(format!("tuling/memory/{id}.json")).exists());
    ok(app.handle_json(&json!({"type": "character.remove", "id": id})));
    let state = ok(app.handle_json(&json!({"type": "character.snapshot"})));
    assert_eq!(state["characters"], json!([]));
    assert_eq!(state["active"], "tuling");
    assert!(!data.join(format!("tuling/session-{id}.json")).exists());
    assert!(!data.join(format!("tuling/memory/{id}.json")).exists());
    assert!(!data.join(format!("tuling/chat/{id}.jsonl")).exists());
    assert!(data.join("characters/characters.v2.json").exists());
    let state = ok(app.handle_json(&json!({"type": "character.snapshot"})));
    assert_eq!(state["characters"], json!([]));
    assert_eq!(state["list"].as_array().unwrap().len(), 1);
    // 内置角色不能删；删不存在的角色是幂等的。
    assert!(
        !app.handle_json(&json!({"type": "character.remove", "id": "tuling"}))
            .ok
    );
    ok(app.handle_json(
        &json!({"type": "character.remove", "id": "char-00000000-0000-4000-8000-000000000000"}),
    ));
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn export_import_round_trip_and_ts_package_interop() {
    let data = temp_dir("export");
    let mut app = open_app(&data);
    let portrait = import_png(&app, &data, "封面.png");
    let avatar = import_png(&app, &data, "头像.png");
    let outfit_art = import_png(&app, &data, "服装.png");
    let saved = ok(app.handle_json(
        &json!({"type": "character.save", "character": draft("小满", &portrait, &avatar)}),
    ));
    let id = saved["id"].as_str().unwrap().to_string();
    ok(app.handle_json(&json!({
        "type": "character.prefs",
        "id": id,
        "prefs": {
            "useWake": true,
            "wakeWords": ["小满", "你好小满"],
            "wakeCustom": false,
            "speak": true,
            "permission": "confirm",
            "userName": "",
            "userProfile": "",
            "greetings": true,
            "persona": "gentle",
            "customPersona": "",
            "customActions": []
        }
    })));
    ok(app.handle_json(&json!({
        "type": "desktop.outfit.custom.save",
        "name": "默认服装",
        "assetId": outfit_art,
        "characterId": id
    })));
    ok(app.handle_json(&json!({
        "type": "character.voice.save",
        "id": id,
        "wav": base64(&wav_bytes(6.0)),
        "name": "小满声音",
        "consent": true
    })));

    // 默认没有对话框：导出返回取消。
    assert_eq!(
        ok(app.handle_json(&json!({"type": "character.export", "id": id})))["cancelled"],
        true
    );
    let out = data.join("export");
    app.set_character_dialog(Arc::new(FixedDialog {
        out: out.clone(),
        open: Vec::new(),
    }));
    let exported = ok(app.handle_json(&json!({"type": "character.export", "id": id})));
    assert_eq!(exported["cancelled"], false);
    let package_path = PathBuf::from(exported["path"].as_str().unwrap());
    assert!(package_path.ends_with("小满.toochar"));
    assert_eq!(exported["files"], 4);
    assert!(package_path.exists());
    assert!(package_contains(&package_path, "character.json"));
    let manifest = read_manifest(&package_path).unwrap();
    assert_eq!(manifest.format, "toodesktop-character");
    assert_eq!(manifest.version, 2);
    assert_eq!(manifest.character.name, "小满");
    assert_eq!(manifest.character.disclaimer_accepted, false);
    assert!(manifest.prefs.as_ref().unwrap().wake_words.is_some());
    assert_eq!(manifest.outfits.len(), 1);
    assert_eq!(manifest.media.len(), 4);
    assert!(manifest
        .media
        .iter()
        .any(|media| media.file.ends_with(".wav")));
    // 内置角色不能导出。
    let reply = app.handle_json(&json!({"type": "character.export", "id": "tuling"}));
    assert!(!reply.ok);
    assert_eq!(reply.code.as_deref(), Some("invalid_request"));

    // 导入到另一个数据根。
    let imported_data = temp_dir("imported");
    let mut imported = open_app(&imported_data);
    imported.set_character_dialog(Arc::new(FixedDialog {
        out: imported_data.join("export"),
        open: vec![package_path.clone()],
    }));
    let added = ok(imported.handle_json(&json!({"type": "character.import"})));
    assert_eq!(added["added"], json!(["小满"]));
    let state = ok(imported.handle_json(&json!({"type": "character.snapshot"})));
    let character = &state["characters"][0];
    assert_ne!(character["id"], json!(id), "导入的 id 要重新分配");
    assert_eq!(character["name"], "小满");
    assert_eq!(character["card"]["persona"], "你是小满，喜欢猫。");
    assert_eq!(character["disclaimerAccepted"], true);
    assert_eq!(character["voice"]["referenceAssetId"].is_string(), true);
    // 包里的设置恢复（包只带说话/唤醒相关键；不跟随名字的唤出词按 TS 规则丢掉）。
    assert_eq!(
        state["prefs"][character["id"].as_str().unwrap()]["useWake"],
        true
    );
    assert_eq!(
        state["prefs"][character["id"].as_str().unwrap()]["speak"],
        true
    );
    assert_eq!(
        state["prefs"][character["id"].as_str().unwrap()]["greetings"],
        true
    );
    assert!(
        state["prefs"][character["id"].as_str().unwrap()]["wakeWords"].is_null(),
        "wakeCustom=false 时唤出词不随包导入"
    );
    assert_eq!(state["list"][1]["outfits"], 1);
    assert_eq!(state["list"][1]["hasVoice"], true);
    assert_eq!(
        AssetService::new(imported.store()).assets().unwrap().len(),
        4
    );
    let voice_id = character["voice"]["referenceAssetId"].as_str().unwrap();
    let voice = AssetService::new(imported.store()).asset(voice_id).unwrap();
    assert_eq!(voice.kind.as_str(), "audio");
    assert_eq!(voice.duration_ms, Some(6000));
    assert_eq!(
        imported
            .store()
            .asset_path(voice_id)
            .unwrap()
            .extension()
            .and_then(|ext| ext.to_str()),
        Some("wav")
    );
    // 同名再导入加「（导入）」。
    let again = ok(imported.handle_json(
        &json!({"type": "character.import", "paths": [package_path.to_string_lossy()]}),
    ));
    assert_eq!(again["added"], json!(["小满（导入）"]));
    // 坏包。
    let junk = imported_data.join("junk.toochar");
    std::fs::write(&junk, b"not a zip").unwrap();
    let reply = imported
        .handle_json(&json!({"type": "character.import", "paths": [junk.to_string_lossy()]}));
    assert!(!reply.ok);
    assert_eq!(reply.code.as_deref(), Some("invalid_package"));

    // TS 真实导出的包。
    let ts_package = fixtures().join("characters/ts-exported.toochar");
    assert!(ts_package.exists(), "先运行 tools/p6-fixtures.mjs");
    let ts_data = temp_dir("ts-package");
    let mut ts_app = open_app(&ts_data);
    let ts_added = ok(ts_app.handle_json(&json!({
        "type": "character.import",
        "paths": [ts_package.to_string_lossy()]
    })));
    assert_eq!(ts_added["added"], json!(["小满"]));
    let state = ok(ts_app.handle_json(&json!({"type": "character.snapshot"})));
    assert_eq!(state["characters"][0]["status"], "ready");
    assert_eq!(state["characters"][0]["card"]["greeting"], "你来啦。");
    assert_eq!(state["characters"][0]["sources"][0]["title"], "角色设定");
    assert_eq!(
        state["prefs"][state["characters"][0]["id"].as_str().unwrap()]["useWake"],
        true
    );
    assert_eq!(state["list"][1]["outfits"], 1);
    let media_count = AssetService::new(ts_app.store()).assets().unwrap().len();
    assert!(
        media_count >= 3,
        "TS 包里的图片/录音都应导入：{media_count}"
    );
    let _ = std::fs::remove_dir_all(imported_data);
    let _ = std::fs::remove_dir_all(ts_data);
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn validation_matches_zod_and_ts_files_round_trip() {
    // zod oracle：接受/拒绝 + 归一化结果逐字段一致。
    let raw = std::fs::read_to_string(fixtures().join("characters/validation.json")).unwrap();
    let validation: Value = serde_json::from_str(&raw).unwrap();
    for case in validation["cases"].as_array().unwrap() {
        let accepted = case["expected"].as_str().unwrap() == "accept";
        let parsed = serde_json::from_value::<Character>(case["value"].clone());
        let actual = match parsed {
            Err(_) => false,
            Ok(mut character) => {
                character.normalize();
                if character.validate().is_err() {
                    false
                } else {
                    assert_eq!(
                        serde_json::to_value(&character).unwrap(),
                        case["normalized"],
                        "{}",
                        case["name"]
                    );
                    true
                }
            }
        };
        assert_eq!(actual, accepted, "{}", case["name"]);
    }

    // 本机真实库的只读副本：读 → 写逐字节一致。
    let legacy = fixtures().join("characters/legacy-characters.v2.json");
    assert!(
        legacy.exists(),
        "先运行 tools/p6-fixtures.mjs（真实库副本）"
    );
    let root = temp_dir("legacy");
    let characters_root = root.join("characters");
    std::fs::create_dir_all(&characters_root).unwrap();
    let library = CharacterLibrary::new(&characters_root);
    std::fs::copy(&legacy, library.file()).unwrap();
    let data = library.load().unwrap();
    assert_eq!(data.version, 2);
    assert_eq!(data.active, "tuling");
    assert!(data.prefs.contains_key("tuling"));
    library.write(&data).unwrap();
    assert_eq!(
        std::fs::read(library.file()).unwrap(),
        std::fs::read(&legacy).unwrap(),
        "真实库副本应能逐字节回写"
    );
    // 坏文件改名，v1 数据仍可迁移。
    std::fs::write(library.file(), "{ broken").unwrap();
    let data = library.load().unwrap();
    assert_eq!(data.characters.len(), 0);
    let renamed = std::fs::read_dir(&characters_root)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("characters.v2.json.unreadable-")
        });
    assert!(renamed, "坏文件要留作诊断");
    assert!(characters_root.join("backup-r027/README.txt").exists());

    // TS 真实写出的 v2：读 → 写逐字节一致。
    let ts_library = fixtures().join("characters/ts-library/characters.v2.json");
    let ts_root = temp_dir("ts-library");
    let ts_characters = ts_root.join("characters");
    std::fs::create_dir_all(&ts_characters).unwrap();
    std::fs::copy(&ts_library, ts_characters.join("characters.v2.json")).unwrap();
    let ts = CharacterLibrary::new(&ts_characters);
    let data = ts.load().unwrap();
    assert_eq!(data.characters.len(), 1);
    assert_eq!(data.characters[0].name, "小满");
    assert_eq!(
        data.characters[0].status,
        Some(too_desktop_egui::logic::characters::CharacterStatus::Ready)
    );
    assert!(data.prefs.values().next().unwrap().wake_words.is_some());
    ts.write(&data).unwrap();
    assert_eq!(
        std::fs::read(ts.file()).unwrap(),
        std::fs::read(&ts_library).unwrap(),
        "TS 写出的 v2 应能逐字节回写"
    );

    // ensureDefaultOutfits：模拟 R027 之前的数据（未标记 done、没有装扮）。
    let mut data = ts.load().unwrap();
    data.default_outfits_done.clear();
    data.default_outfits.clear();
    ts.write(&data).unwrap();
    let store_dir = temp_dir("ensure-store");
    let store = Store::open_with(&store_dir, StoreOptions::primary()).unwrap();
    let portrait = data.characters[0].portrait_asset_id.clone().unwrap();
    seed_image_with_id(&store, &portrait);
    let mut outfits = MemoryOutfits::default();
    let made = ts.ensure_default_outfits(&store, &mut outfits).unwrap();
    assert_eq!(made, 1);
    let data = ts.load().unwrap();
    let character_id = data.characters[0].id.clone();
    let created = outfits.list(&character_id).unwrap();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].asset_id, portrait);
    assert_eq!(created[0].name, "默认服装");
    assert_eq!(
        data.default_outfits.get(&character_id),
        Some(&created[0].id),
        "默认装扮指向新建的那套"
    );
    // 第二次不会再建。
    assert_eq!(ts.ensure_default_outfits(&store, &mut outfits).unwrap(), 0);
    assert_eq!(outfits.list(&character_id).unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(ts_root);
    let _ = std::fs::remove_dir_all(store_dir);
}
