//! `.toochar` 角色包（P6）：与 `packages/core/characters.ts:49-60,477-584` 互读。
//!
//! 包 = ZIP：`character.json`（严格清单）+ `media/<assetId><ext>`。
//! v2 还带每套装扮的聊天形象与角色自己的设置（只有怎么说话/唤醒，不含权限、
//! 用户卡和记忆）。版本 1 的包仍可导入。
//!
//! 与 TS 的口径：
//! - `character.json` 用 deflate；`.mp4/.webm/.mov/.png/.jpg/.jpeg/.webp/.mp3/.m4a/
//!   .aac/.ogg/.flac` 媒体用 stored（`yazl` 的 `compress:false`），其余（如 `.wav`）
//!   用 deflate；
//! - 导出把 `disclaimerAccepted` 清零、丢掉找不到文件的引用；
//! - 导入重新分配角色 id 与素材 id、同名角色加「（导入）」、恢复设置与装扮；
//! - 包内单个文件上限 4 GiB、`character.json` 上限 2 MB、条目上限 500。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::{
    character_asset_ids, invalid_package, safe_stem, Character, CharacterChatLook,
    CharacterLibrary, CharacterPrefs, CharacterVoice, LibraryAssets, OutfitPort, MAX_CHARACTERS,
    MAX_MANIFEST_BYTES, MAX_PACKAGE_ENTRIES, MAX_PACKAGE_ENTRY, PACKAGE_FORMAT,
};
use crate::logic::assets::AssetKind;
use crate::logic::store::contracts::{is_uuid, new_uuid, now_iso};
use crate::logic::store::StoreError;

/// 媒体扩展名（这些用 stored；`yazl` 的 `compress:false` 列表）。
const STORED_MEDIA: [&str; 12] = [
    "mp4", "webm", "mov", "png", "jpg", "jpeg", "webp", "mp3", "m4a", "aac", "ogg", "flac",
];

/// 包内媒体文件路径（`media/UUID 标识<ext>`）。
static MEDIA_FILE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"^media/[a-f0-9-]{36}\.[a-z0-9]{1,6}$").expect("内置正则")
});

// ---------------------------------------------------------------------------
// 清单（`packageSchema`）
// ---------------------------------------------------------------------------

/// 一套装扮（`outfits[]`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PackageOutfit {
    /// 名字（trim 后 1–30）。
    pub name: String,
    /// 展示图。
    pub asset_id: String,
    /// 日常素材（最多 50）。
    pub dailies: Vec<String>,
    /// 聊天形象。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_idle: Option<Vec<String>>,
}

/// 角色自己的设置（`packagePrefsSchema`：只保留说话/唤醒相关的五个键）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PackagePrefs {
    /// 唤醒词开关。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_wake: Option<bool>,
    /// 唤醒词。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake_words: Option<Vec<String>>,
    /// 用户自己选的唤醒词。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake_custom: Option<bool>,
    /// 说话开关。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speak: Option<bool>,
    /// 主动打招呼。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub greetings: Option<bool>,
}

impl PackagePrefs {
    /// 从角色设置里截取五个键（`pick`）。
    pub fn from_prefs(prefs: &CharacterPrefs) -> Self {
        Self {
            use_wake: prefs.use_wake,
            wake_words: prefs.wake_words.clone(),
            wake_custom: prefs.wake_custom,
            speak: prefs.speak,
            greetings: prefs.greetings,
        }
    }

    /// 转成完整设置（缺省键不写）。
    pub fn to_prefs(&self) -> CharacterPrefs {
        CharacterPrefs {
            use_wake: self.use_wake,
            wake_words: self.wake_words.clone(),
            wake_custom: self.wake_custom,
            speak: self.speak,
            greetings: self.greetings,
            ..CharacterPrefs::default()
        }
    }

    fn validate(&self) -> Result<(), StoreError> {
        let mut prefs = self.to_prefs();
        prefs.normalize();
        prefs.validate()
    }

    /// 是否一个键都没有。
    pub fn is_empty(&self) -> bool {
        self.use_wake.is_none()
            && self.wake_words.is_none()
            && self.wake_custom.is_none()
            && self.speak.is_none()
            && self.greetings.is_none()
    }
}

/// 包里的一个媒体文件（`media[]`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PackageMedia {
    /// 素材 id（导出时是导出库里的 id）。
    pub id: String,
    /// 包内路径 `media/<id><ext>`。
    pub file: String,
    /// 展示名（最多 255）。
    pub name: String,
}

/// `character.json`（`packageSchema`，strict）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterPackage {
    /// 固定 `toodesktop-character`。
    pub format: String,
    /// 1 或 2。
    pub version: u8,
    /// 导出时间（ISO-8601，最多 40 字）。
    pub exported_at: String,
    /// 角色。
    pub character: Character,
    /// 装扮（最多 50）。
    pub outfits: Vec<PackageOutfit>,
    /// 她自己的设置（v2）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefs: Option<PackagePrefs>,
    /// 媒体（最多 400）。
    pub media: Vec<PackageMedia>,
}

impl CharacterPackage {
    /// 严格解析 + 校验（等价 `packageSchema.parse`）。
    pub fn from_value(value: &Value) -> Result<Self, StoreError> {
        let package: Self = serde_json::from_value(value.clone())
            .map_err(|error| invalid_package(format!("角色包格式不正确或版本不兼容：{error}")))?;
        package.validate()?;
        Ok(package)
    }

    fn validate(&self) -> Result<(), StoreError> {
        if self.format != PACKAGE_FORMAT {
            return Err(invalid_package("不是有效的角色包"));
        }
        if !matches!(self.version, 1 | 2) {
            return Err(invalid_package("角色包格式不正确或版本不兼容"));
        }
        if self.exported_at.chars().count() > 40 {
            return Err(invalid_package("角色包格式不正确或版本不兼容"));
        }
        let mut character = self.character.clone();
        character.normalize();
        character.validate()?;
        if self.outfits.len() > 50 {
            return Err(invalid_package("角色包格式不正确或版本不兼容"));
        }
        for outfit in &self.outfits {
            let name = outfit.name.trim();
            let length = name.chars().count();
            if length == 0 || length > 30 {
                return Err(invalid_package("角色包格式不正确或版本不兼容"));
            }
            if !is_uuid(&outfit.asset_id) || outfit.dailies.len() > 50 {
                return Err(invalid_package("角色包格式不正确或版本不兼容"));
            }
            for daily in &outfit.dailies {
                if !is_uuid(daily) {
                    return Err(invalid_package("角色包格式不正确或版本不兼容"));
                }
            }
            if let Some(idle) = &outfit.chat_idle {
                if idle.len() > 12 || idle.iter().any(|id| !is_uuid(id)) {
                    return Err(invalid_package("角色包格式不正确或版本不兼容"));
                }
            }
        }
        if let Some(prefs) = &self.prefs {
            prefs.validate()?;
        }
        if self.media.len() > 400 {
            return Err(invalid_package("角色包格式不正确或版本不兼容"));
        }
        for media in &self.media {
            if !is_uuid(&media.id) || media.name.chars().count() > 255 {
                return Err(invalid_package("角色包格式不正确或版本不兼容"));
            }
            if !MEDIA_FILE.is_match(&media.file) {
                return Err(invalid_package("角色包格式不正确或版本不兼容"));
            }
        }
        Ok(())
    }

    /// 清单里媒体 id 的集合（诊断）。
    #[allow(dead_code)]
    fn media_ids(&self) -> BTreeSet<&str> {
        self.media.iter().map(|media| media.id.as_str()).collect()
    }
}

// ---------------------------------------------------------------------------
// 对话框端口
// ---------------------------------------------------------------------------

/// 没有窗口层对话框时的默认端口（导出返回取消，导入为空）。
pub struct NoCharacterDialog;

impl super::CharacterDialogPort for NoCharacterDialog {
    fn save(&self, _suggested_name: &str) -> Option<PathBuf> {
        None
    }

    fn open(&self) -> Vec<PathBuf> {
        Vec::new()
    }
}

/// 导出结果（`CharacterExportResult`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportOutcome {
    /// 用户取消。
    Cancelled,
    /// 已写出。
    Exported {
        /// 包文件。
        path: PathBuf,
        /// 媒体文件数。
        files: usize,
    },
}

impl ExportOutcome {
    /// 命令回复（`{cancelled:true}` / `{cancelled:false,path,files}`）。
    pub fn to_json(&self) -> Value {
        match self {
            Self::Cancelled => serde_json::json!({ "cancelled": true }),
            Self::Exported { path, files } => serde_json::json!({
                "cancelled": false,
                "path": path.to_string_lossy(),
                "files": files,
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// 导出
// ---------------------------------------------------------------------------

/// 导出一个角色（`character.export`）。
pub fn export_character(
    library: &CharacterLibrary,
    store: &crate::logic::store::Store,
    outfits: &mut dyn OutfitPort,
    dialogs: &dyn super::CharacterDialogPort,
    id: &str,
) -> Result<ExportOutcome, StoreError> {
    let data = library.load()?;
    let Some(character) = data.characters.iter().find(|character| character.id == id) else {
        return Err(super::invalid(if id == super::BUILTIN_CHARACTER {
            "内置角色不能导出"
        } else {
            "这个角色已被删除"
        }));
    };
    let Some(target) = dialogs.save(&format!("{}.toochar", character.name)) else {
        return Ok(ExportOutcome::Cancelled);
    };
    let assets = LibraryAssets::new(store);
    let records = outfits.list(id)?;
    let looks = |outfit_id: &str| -> Vec<String> {
        data.outfit_looks
            .get(outfit_id)
            .map(|look| look.idle.clone())
            .unwrap_or_default()
    };
    let mut ids: BTreeSet<String> = character_asset_ids(character).into_iter().collect();
    for record in &records {
        ids.insert(record.asset_id.clone());
        ids.extend(record.dailies.iter().cloned());
        ids.extend(looks(&record.id));
    }
    let mut media: Vec<(String, String, String, PathBuf)> = Vec::new();
    for asset_id in &ids {
        let Some(asset) = assets.get(asset_id) else {
            continue;
        };
        let Ok(path) = assets.path(asset_id) else {
            continue;
        };
        if !path.exists() {
            continue;
        }
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| format!(".{}", extension.to_ascii_lowercase()))
            .unwrap_or_else(|| ".bin".to_string());
        media.push((
            asset_id.clone(),
            format!("media/{asset_id}{extension}"),
            asset.name.clone(),
            path,
        ));
    }
    let present: BTreeSet<&str> = media.iter().map(|(id, ..)| id.as_str()).collect();
    let keep = |value: &Option<String>| -> Option<String> {
        value
            .as_ref()
            .filter(|value| present.contains(value.as_str()))
            .cloned()
    };
    let exported = Character {
        disclaimer_accepted: false,
        source: super::CharacterSource {
            image_asset_id: keep(&character.source.image_asset_id),
            description: character.source.description.clone(),
        },
        portrait_asset_id: keep(&character.portrait_asset_id),
        avatar_asset_id: keep(&character.avatar_asset_id),
        turnaround_asset_id: keep(&character.turnaround_asset_id),
        voice: CharacterVoice {
            reference_asset_id: keep(&character.voice.reference_asset_id),
            online: character.voice.online.clone(),
            preset: character.voice.preset.clone(),
        },
        clips: super::CharacterClips {
            idle: character
                .clips
                .idle
                .iter()
                .filter(|id| present.contains(id.as_str()))
                .cloned()
                .collect(),
            actions: character
                .clips
                .actions
                .iter()
                .filter(|action| present.contains(action.asset_id.as_str()))
                .cloned()
                .collect(),
        },
        expressions: character
            .expressions
            .iter()
            .map(|expression| super::CharacterExpression {
                mood: expression.mood,
                clip_asset_id: keep(&expression.clip_asset_id),
                voice_asset_id: keep(&expression.voice_asset_id),
            })
            .collect(),
        ..character.clone()
    };
    let package = CharacterPackage {
        format: PACKAGE_FORMAT.to_string(),
        version: 2,
        exported_at: now_iso(),
        character: exported,
        outfits: records
            .iter()
            .filter(|record| present.contains(record.asset_id.as_str()))
            .map(|record| PackageOutfit {
                name: record.name.clone(),
                asset_id: record.asset_id.clone(),
                dailies: record
                    .dailies
                    .iter()
                    .filter(|id| present.contains(id.as_str()))
                    .cloned()
                    .collect(),
                chat_idle: {
                    let idle: Vec<String> = looks(&record.id)
                        .into_iter()
                        .filter(|id| present.contains(id.as_str()))
                        .collect();
                    (!idle.is_empty()).then_some(idle)
                },
            })
            .collect(),
        prefs: data
            .prefs
            .get(id)
            .map(PackagePrefs::from_prefs)
            .filter(|prefs| !prefs.is_empty()),
        media: media
            .iter()
            .map(|(id, file, name, _)| PackageMedia {
                id: id.clone(),
                file: file.clone(),
                name: name.clone(),
            })
            .collect(),
    };
    package.validate()?;
    let manifest =
        serde_json::to_vec_pretty(&package).map_err(|error| StoreError::invalid_data(error))?;
    write_package(&target, &manifest, &media)?;
    Ok(ExportOutcome::Exported {
        path: target,
        files: media.len(),
    })
}

fn write_package(
    target: &Path,
    manifest: &[u8],
    media: &[(String, String, String, PathBuf)],
) -> Result<(), StoreError> {
    let mut partial = target.to_path_buf().into_os_string();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    let result = (|| -> Result<(), StoreError> {
        let file = fs::File::create(&partial).map_err(|error| super::io_error(error))?;
        let mut zip = ZipWriter::new(std::io::BufWriter::new(file));
        zip.start_file(
            "character.json",
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .map_err(|error| invalid_package(format!("无法写出角色包：{error}")))?;
        zip.write_all(manifest)
            .map_err(|error| invalid_package(format!("无法写出角色包：{error}")))?;
        for (_, file_name, _, path) in media {
            let extension = Path::new(file_name)
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let stored = STORED_MEDIA.contains(&extension.as_str());
            let options = SimpleFileOptions::default()
                .compression_method(if stored {
                    CompressionMethod::Stored
                } else {
                    CompressionMethod::Deflated
                })
                .large_file(
                    fs::metadata(path)
                        .map(|metadata| metadata.len() > u32::MAX as u64)
                        .unwrap_or(false),
                );
            zip.start_file(file_name.clone(), options)
                .map_err(|error| invalid_package(format!("无法写出角色包：{error}")))?;
            let mut reader = fs::File::open(path).map_err(|error| super::io_error(error))?;
            std::io::copy(&mut reader, &mut zip)
                .map_err(|error| invalid_package(format!("无法写出角色包：{error}")))?;
        }
        let mut writer = zip
            .finish()
            .map_err(|error| invalid_package(format!("无法写出角色包：{error}")))?;
        writer.flush().map_err(|error| super::io_error(error))?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            fs::rename(&partial, target).map_err(|error| super::io_error(error))?;
            Ok(())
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

/// 导入角色包（`character.import`）：返回导入后的角色名。
pub fn import_characters(
    library: &CharacterLibrary,
    store: &crate::logic::store::Store,
    outfits: &mut dyn OutfitPort,
    dialogs: &dyn super::CharacterDialogPort,
    paths: Option<&[String]>,
) -> Result<Vec<String>, StoreError> {
    let selected: Vec<PathBuf> = match paths.filter(|paths| !paths.is_empty()) {
        Some(paths) => paths.iter().map(PathBuf::from).collect(),
        None => dialogs.open(),
    };
    let mut added = Vec::new();
    for path in selected {
        added.push(import_one(library, store, outfits, &path)?);
    }
    Ok(added)
}

fn import_one(
    library: &CharacterLibrary,
    store: &crate::logic::store::Store,
    outfits: &mut dyn OutfitPort,
    path: &Path,
) -> Result<String, StoreError> {
    let mut data = library.load()?;
    if data.characters.len() >= MAX_CHARACTERS {
        return Err(StoreError::new(
            crate::logic::store::CODE_LIMIT,
            format!("最多 {MAX_CHARACTERS} 个角色"),
        ));
    }
    let temp = library.root().join(format!("import-{}", new_uuid()));
    let mut imported: Vec<String> = Vec::new();
    let result = (|| -> Result<String, StoreError> {
        let file = fs::File::open(path).map_err(|_| invalid_package("角色包读取失败"))?;
        let mut archive = ZipArchive::new(file).map_err(|_| invalid_package("不是有效的角色包"))?;
        if archive.len() > MAX_PACKAGE_ENTRIES {
            return Err(invalid_package("角色包内容过多"));
        }
        let manifest = {
            let mut entry = archive
                .by_name("character.json")
                .map_err(|_| invalid_package("不是有效的角色包"))?;
            if entry.size() > MAX_MANIFEST_BYTES {
                return Err(invalid_package("不是有效的角色包"));
            }
            let mut bytes = Vec::new();
            entry
                .read_to_end(&mut bytes)
                .map_err(|_| invalid_package("角色包读取失败"))?;
            let value: Value = serde_json::from_slice(&bytes)
                .map_err(|_| invalid_package("角色包格式不正确或版本不兼容"))?;
            CharacterPackage::from_value(&value)?
        };
        let assets = LibraryAssets::new(store);
        let mut map: BTreeMap<String, String> = BTreeMap::new();
        for media in &manifest.media {
            let mut entry = match archive.by_name(&media.file) {
                Ok(entry) => entry,
                Err(_) => continue,
            };
            if entry.size() > MAX_PACKAGE_ENTRY {
                return Err(invalid_package("角色包里有过大的文件"));
            }
            let extension = Path::new(&media.file)
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or("bin")
                .to_ascii_lowercase();
            let base = safe_stem(&media.name, 80, true);
            let directory = temp.join(&media.id);
            fs::create_dir_all(&directory).map_err(|error| super::io_error(error))?;
            let file_path = directory.join(format!("{base}.{extension}"));
            // 逐个条目流式写盘（不把大视频读进内存）。
            let mut output =
                fs::File::create(&file_path).map_err(|error| super::io_error(error))?;
            std::io::copy(&mut entry, &mut output)
                .map_err(|_| invalid_package("角色包读取失败"))?;
            drop(output);
            let asset = match AssetKind::from_import_extension(&extension) {
                Some(_) => assets.import_file(&file_path),
                None => match AssetKind::from_extension(&extension) {
                    Some(AssetKind::Audio) => {
                        let bytes = fs::read(&file_path).map_err(|error| super::io_error(error))?;
                        assets.import_wav(&bytes, &format!("{base}.{extension}"))
                    }
                    Some(_) => assets.import_file(&file_path),
                    None => Err(StoreError::new(
                        crate::logic::assets::CODE_UNSUPPORTED_MEDIA,
                        crate::logic::assets::MSG_UNSUPPORTED_MEDIA,
                    )),
                },
            }?;
            imported.push(asset.id.clone());
            map.insert(media.id.clone(), asset.id);
        }
        let remap = |value: &Option<String>| -> Option<String> {
            value.as_ref().and_then(|id| map.get(id).cloned())
        };
        let source = &manifest.character;
        let duplicate = data
            .characters
            .iter()
            .any(|character| character.name == source.name);
        let name = if duplicate {
            format!(
                "{}（导入）",
                source.name.chars().take(16).collect::<String>()
            )
        } else {
            source.name.clone()
        };
        let mut character = Character {
            id: format!("char-{}", new_uuid()),
            name,
            created_at: now_iso(),
            source: super::CharacterSource {
                image_asset_id: remap(&source.source.image_asset_id),
                description: source.source.description.clone(),
            },
            card: source.card.clone(),
            portrait_asset_id: remap(&source.portrait_asset_id),
            avatar_asset_id: remap(&source.avatar_asset_id),
            clips: super::CharacterClips {
                idle: source
                    .clips
                    .idle
                    .iter()
                    .filter_map(|id| map.get(id).cloned())
                    .collect(),
                actions: source
                    .clips
                    .actions
                    .iter()
                    .filter_map(|action| {
                        map.get(&action.asset_id)
                            .map(|asset_id| super::CharacterClipAction {
                                asset_id: asset_id.clone(),
                                label: action.label.clone(),
                            })
                    })
                    .collect(),
            },
            expressions: source
                .expressions
                .iter()
                .map(|expression| super::CharacterExpression {
                    mood: expression.mood,
                    clip_asset_id: remap(&expression.clip_asset_id),
                    voice_asset_id: remap(&expression.voice_asset_id),
                })
                .filter(|expression| {
                    expression.clip_asset_id.is_some() || expression.voice_asset_id.is_some()
                })
                .collect(),
            voice: CharacterVoice {
                reference_asset_id: remap(&source.voice.reference_asset_id),
                online: source.voice.online.clone(),
                preset: source.voice.preset.clone(),
            },
            disclaimer_accepted: true,
            status: source.status,
            sources: source.sources.clone(),
            turnaround_asset_id: remap(&source.turnaround_asset_id),
        };
        character.normalize();
        character.validate()?;
        data.characters.push(character.clone());
        data.default_outfits_done.push(character.id.clone());
        if let Some(package_prefs) = &manifest.prefs {
            let mut prefs = package_prefs.to_prefs();
            // 唤醒词只是跟着名字起的：换名字后从新名字开始。
            if !prefs.wake_custom.unwrap_or(false) {
                prefs.wake_words = None;
                prefs.wake_custom = None;
            }
            if serde_json::to_value(&prefs)
                .map(|value| value.as_object().is_some_and(|object| !object.is_empty()))
                .unwrap_or(false)
            {
                prefs.normalize();
                prefs.validate()?;
                data.prefs.insert(character.id.clone(), prefs);
            }
        }
        library.write(&data)?;
        for package_outfit in &manifest.outfits {
            let Some(outfit_asset) = map.get(&package_outfit.asset_id) else {
                continue;
            };
            let dailies: Vec<String> = package_outfit
                .dailies
                .iter()
                .filter_map(|id| map.get(id).cloned())
                .collect();
            outfits.add(&character.id, &package_outfit.name, outfit_asset, &dailies)?;
            let idle: Vec<String> = package_outfit
                .chat_idle
                .clone()
                .unwrap_or_default()
                .iter()
                .filter_map(|id| map.get(id).cloned())
                .collect();
            if !idle.is_empty() {
                if let Some(added) = outfits.list(&character.id)?.last() {
                    data.outfit_looks
                        .insert(added.id.clone(), CharacterChatLook { idle });
                }
            }
        }
        if let Some(first) = outfits.list(&character.id)?.first() {
            data.default_outfits
                .insert(character.id.clone(), first.id.clone());
        }
        library.write(&data)?;
        Ok(character.name)
    })();
    let _ = fs::remove_dir_all(&temp);
    match result {
        Ok(name) => Ok(name),
        Err(error) => {
            let assets = LibraryAssets::new(store);
            for asset_id in imported {
                assets.remove(&asset_id);
            }
            Err(error)
        }
    }
}

/// 读清单（测试/诊断用；不导入）。
pub fn read_manifest(path: &Path) -> Result<CharacterPackage, StoreError> {
    let file = fs::File::open(path).map_err(|_| invalid_package("角色包读取失败"))?;
    let mut archive = ZipArchive::new(file).map_err(|_| invalid_package("不是有效的角色包"))?;
    let mut entry = archive
        .by_name("character.json")
        .map_err(|_| invalid_package("不是有效的角色包"))?;
    let mut bytes = Vec::new();
    entry
        .read_to_end(&mut bytes)
        .map_err(|_| invalid_package("角色包读取失败"))?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| invalid_package("角色包格式不正确或版本不兼容"))?;
    CharacterPackage::from_value(&value)
}

/// 包里的文件（`zip` 路径）是否有这个条目（诊断）。
pub fn package_contains(path: &Path, name: &str) -> bool {
    match fs::File::open(path) {
        Ok(file) => match ZipArchive::new(file) {
            Ok(mut archive) => archive.by_name(name).is_ok(),
            Err(_) => false,
        },
        Err(_) => false,
    }
}

/// v1/v2 清单的导入兼容（诊断：v1 包没有 prefs）。
pub fn package_version(path: &Path) -> Option<u8> {
    read_manifest(path).ok().map(|package| package.version)
}

