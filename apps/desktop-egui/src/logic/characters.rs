//! 角色库（P6）：`packages/core/characters.ts` 的 1:1 移植。
//!
//! - 数据：`<data>/characters/characters.v2.json`（v1 `characters.json` 只读迁移，
//!   一次性备份到 `backup-r027/`；坏文件改名 `.unreadable-<ts>`）；
//! - schema：字段/默认值/严格性/上限与 `packages/contracts/characters.ts` 一致，
//!   序列化顺序与 TS `JSON.stringify` 相同，可与 Electron 版互读；
//! - 头像/立绘：`avatarAssetId` / `portraitAssetId` / `turnaroundAssetId` 指向共享
//!   `assets` 表；保存时按素材种类校验（图片 / 视频 / WAV 参考录音）；
//! - `.toochar`：ZIP 导入导出在 `characters/package.rs`（`character.json` 清单 +
//!   `media/*`，dailies / chatIdle / 每角色设置；导出会给 `disclaimerAccepted` 清零、
//!   丢掉缺失素材引用）；
//! - 装扮：`DesktopState.customOutfits` / `outfitAssignments`（经 [`OutfitPort`]，
//!   Application 用播放状态机接线，测试可用内存端口）；内置装扮 id 只保留
//!   `character-catalog.ts:70` 的 14 套可见装扮（完整目录是衣橱页的事）。
//!
//! 不做：AI 写人设/外观、本地生图、视频工程提交（`character.draft/appearance/
//! image/generation` 由 Node 侧车与 P7 接线，本模块返回明确的 `unavailable`）。

mod package;

pub use package::{
    export_character, import_characters, package_contains, package_version, read_manifest,
    ExportOutcome, NoCharacterDialog,
};

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::logic::assets::{Asset, AssetKind, AssetService, ImportOptions};
use crate::logic::store::contracts::{is_uuid, new_uuid, now_iso};
use crate::logic::store::StoreError;

// ---------------------------------------------------------------------------
// 常量
// ---------------------------------------------------------------------------

/// 内置角色（`BUILTIN_CHARACTER`）。
pub const BUILTIN_CHARACTER: &str = "tuling";
/// 最多 100 个用户角色（`MAX_CHARACTERS`）。
pub const MAX_CHARACTERS: usize = 100;
/// v1 文件（只读迁移用）。
pub const CHARACTERS_V1: &str = "characters.json";
/// v2 文件。
pub const CHARACTERS_V2: &str = "characters.v2.json";
/// R027 升级前的一次性备份目录。
pub const CHARACTERS_BACKUP: &str = "backup-r027";
/// 每种生成图片最多保留的候选数（`CHARACTER_CANDIDATES`）。
pub const CHARACTER_CANDIDATES: usize = 4;
/// 角色包单个文件上限（4 GiB，`MAX_PACKAGE_ENTRY`）。
pub const MAX_PACKAGE_ENTRY: u64 = 4 * 1024 * 1024 * 1024;
/// `character.json` 上限（2 MB）。
pub const MAX_MANIFEST_BYTES: u64 = 2_000_000;
/// 角色包最多条目数。
pub const MAX_PACKAGE_ENTRIES: usize = 500;
/// 角色包格式名。
pub const PACKAGE_FORMAT: &str = "toodesktop-character";

/// 六种表情（`characterMoods`）。
pub const CHARACTER_MOODS: [&str; 6] = ["happy", "shy", "sad", "angry", "surprised", "thinking"];
/// 表情中文名（`characterMoodNames`）。
pub fn mood_name(mood: CharacterMood) -> &'static str {
    match mood {
        CharacterMood::Happy => "开心",
        CharacterMood::Shy => "害羞",
        CharacterMood::Sad => "难过",
        CharacterMood::Angry => "生气",
        CharacterMood::Surprised => "惊讶",
        CharacterMood::Thinking => "思考",
    }
}
/// 生成图片种类（`characterImageKinds`）。
pub const CHARACTER_IMAGE_KINDS: [&str; 4] = ["turnaround", "cover", "avatar", "outfit"];

/// 图零零可见的内置装扮（`character-catalog.ts:70` 的 `visibleCharacterOutfitIds`）。
pub const BUILTIN_OUTFIT_IDS: [&str; 14] = [
    "original-4k-v1",
    "shirt-v1",
    "academy-v1",
    "forest-v1",
    "retro-v1",
    "winter-v1",
    "festival-v1",
    "fairy-v1",
    "badminton-v1",
    "chef-v1",
    "equestrian-v1",
    "chess-v1",
    "neko-v1",
    "rabbit-v1",
];

const CODE_INVALID_REQUEST: &str = "invalid_request";
const CODE_INVALID_MEDIA: &str = "invalid_media";
const CODE_ASSET_MISSING: &str = "asset_missing";
const CODE_LIMIT: &str = "limit";
const CODE_INVALID_PACKAGE: &str = "invalid_package";
const CODE_UNAVAILABLE: &str = "unavailable";
const CODE_IO_ERROR: &str = "io_error";

/// 角色 id（`characterIdSchema`）。
static CHARACTER_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:tuling|char-[a-f0-9-]{36})$").expect("内置正则"));
/// 语音 preset 名（`voice.preset`）。
static PRESET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9._-]{1,64}$").expect("内置正则"));
/// 唤醒词（2–8 个汉字）。
static HAN_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\p{Script=Han}{2,8}$").expect("内置正则"));
/// 文件名里不能出现的字符（`[\\/:*?"<>|\u0000-\u001f]`）。
static BAD_FILE_CHARS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[\\/:*?"<>|\x00-\x1f]"#).expect("内置正则"));
/// 扩展名（`\.[a-z0-9]{1,6}$`，大小写不敏感）。
static EXTENSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\.[a-z0-9]{1,6}$").expect("内置正则"));

// ---------------------------------------------------------------------------
// 契约类型（`packages/contracts/characters.ts`）
// ---------------------------------------------------------------------------

/// 表情（`characterMoods` 的字面量联合）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CharacterMood {
    /// 开心。
    Happy,
    /// 害羞。
    Shy,
    /// 难过。
    Sad,
    /// 生气。
    Angry,
    /// 惊讶。
    Surprised,
    /// 思考。
    Thinking,
}

impl CharacterMood {
    /// 小写名。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Happy => "happy",
            Self::Shy => "shy",
            Self::Sad => "sad",
            Self::Angry => "angry",
            Self::Surprised => "surprised",
            Self::Thinking => "thinking",
        }
    }

    /// 由小写名解析。
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "happy" => Some(Self::Happy),
            "shy" => Some(Self::Shy),
            "sad" => Some(Self::Sad),
            "angry" => Some(Self::Angry),
            "surprised" => Some(Self::Surprised),
            "thinking" => Some(Self::Thinking),
            _ => None,
        }
    }
}

/// 角色状态（`status`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CharacterStatus {
    /// 创建步骤还没走完。
    Draft,
    /// 可用。
    Ready,
}

/// 示例对话（`characterCardSchema.examples`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterExample {
    /// 用户的话（trim 后 1–200）。
    pub user: String,
    /// 她的回答（trim 后 1–400）。
    pub reply: String,
}

/// 人设卡（`characterCardSchema`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterCard {
    /// 她是谁：背景、性格、说话方式（第二人称「你是……」）。
    #[serde(default)]
    pub persona: String,
    /// 空对话时的第一句。
    #[serde(default)]
    pub greeting: String,
    /// 示例对话（最多 4 组）。
    #[serde(default)]
    pub examples: Vec<CharacterExample>,
}

impl Default for CharacterCard {
    fn default() -> Self {
        Self {
            persona: String::new(),
            greeting: String::new(),
            examples: Vec::new(),
        }
    }
}

/// 用户的起点（`source`）：参考图 / 描述。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterSource {
    /// 参考图（素材 id）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_asset_id: Option<String>,
    /// 描述（最多 2000 字）。
    #[serde(default)]
    pub description: String,
}

/// 一个动作视频（`clips.actions[]`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterClipAction {
    /// 视频素材。
    pub asset_id: String,
    /// 标签（trim 后 1–12）。
    pub label: String,
}

/// 聊天舞台视频（`clips`）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterClips {
    /// 待机循环（最多 12）。
    #[serde(default)]
    pub idle: Vec<String>,
    /// 命名动作（最多 24）。
    #[serde(default)]
    pub actions: Vec<CharacterClipAction>,
}

/// 一种表情的素材（`characterExpressionSchema`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterExpression {
    /// 表情。
    pub mood: CharacterMood,
    /// 表情视频。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_asset_id: Option<String>,
    /// 这一句用的声音。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_asset_id: Option<String>,
}

/// 她的声音（`voice`）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterVoice {
    /// 本地声音克隆用的参考录音（3–30 秒 WAV）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_asset_id: Option<String>,
    /// 在线声音的名字。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub online: Option<String>,
    /// 其他版本做过的角色包留下的预设（本版不用）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
}

/// 联网查到的资料（`sources[]`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterSourceItem {
    /// 标题（trim 后 1–200）。
    pub title: String,
    /// 站点（trim 后最多 200）。
    #[serde(default)]
    pub site: String,
}

/// 一个角色（`characterSchema`，strict）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Character {
    /// `tuling` 或 `char-UUID 标识`。
    pub id: String,
    /// 名字（trim 后 1–20）。
    pub name: String,
    /// 创建时间（ISO-8601，最多 40 字）。
    pub created_at: String,
    /// 起点。
    #[serde(default)]
    pub source: CharacterSource,
    /// 人设卡。
    #[serde(default)]
    pub card: CharacterCard,
    /// 舞台立绘。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portrait_asset_id: Option<String>,
    /// 头像。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_asset_id: Option<String>,
    /// 聊天舞台视频。
    #[serde(default)]
    pub clips: CharacterClips,
    /// 表情。
    #[serde(default)]
    pub expressions: Vec<CharacterExpression>,
    /// 声音。
    #[serde(default)]
    pub voice: CharacterVoice,
    /// 用户确认了使用声明。
    #[serde(default)]
    pub disclaimer_accepted: bool,
    /// 草稿 / 可用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<CharacterStatus>,
    /// 联网查到的资料（最多 20）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<CharacterSourceItem>>,
    /// 三视图。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turnaround_asset_id: Option<String>,
}

impl Character {
    /// zod `.trim()` 归一化（name / card.examples / clips.actions.label / sources / voice.online）。
    pub fn normalize(&mut self) {
        self.name = self.name.trim().to_string();
        for example in &mut self.card.examples {
            example.user = example.user.trim().to_string();
            example.reply = example.reply.trim().to_string();
        }
        for action in &mut self.clips.actions {
            action.label = action.label.trim().to_string();
        }
        if let Some(sources) = &mut self.sources {
            for source in sources {
                source.title = source.title.trim().to_string();
                source.site = source.site.trim().to_string();
            }
        }
        if let Some(online) = &mut self.voice.online {
            *online = online.trim().to_string();
        }
    }

    /// 严格校验（等价 `characterSchema.parse`）。
    pub fn validate(&self) -> Result<(), StoreError> {
        if !CHARACTER_ID.is_match(&self.id) {
            return Err(invalid("角色 id 不正确"));
        }
        validate_text(&self.name, 1, 20, "角色名")?;
        if self.created_at.chars().count() > 40 {
            return Err(invalid("创建时间最多 40 个字符"));
        }
        if self.source.description.chars().count() > 2000 {
            return Err(invalid("角色描述最多 2000 个字符"));
        }
        if let Some(id) = &self.source.image_asset_id {
            require_uuid(id, "source.imageAssetId")?;
        }
        if self.card.persona.chars().count() > 4000 {
            return Err(invalid("角色设定最多 4000 个字符"));
        }
        if self.card.greeting.chars().count() > 300 {
            return Err(invalid("开场白最多 300 个字符"));
        }
        if self.card.examples.len() > 4 {
            return Err(invalid("示例对话最多 4 组"));
        }
        for example in &self.card.examples {
            validate_text(&example.user, 1, 200, "示例里用户的话")?;
            validate_text(&example.reply, 1, 400, "示例里她的回答")?;
        }
        for id in [
            self.portrait_asset_id.as_deref(),
            self.avatar_asset_id.as_deref(),
            self.turnaround_asset_id.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            require_uuid(id, "角色图片")?;
        }
        if self.clips.idle.len() > 12 {
            return Err(invalid("待机视频最多 12 个"));
        }
        for id in &self.clips.idle {
            require_uuid(id, "clips.idle")?;
        }
        if self.clips.actions.len() > 24 {
            return Err(invalid("动作视频最多 24 个"));
        }
        for action in &self.clips.actions {
            require_uuid(&action.asset_id, "clips.actions.assetId")?;
            validate_text(&action.label, 1, 12, "动作名")?;
        }
        if self.expressions.len() > CHARACTER_MOODS.len() {
            return Err(invalid("表情最多 6 组"));
        }
        let mut moods = BTreeSet::new();
        for expression in &self.expressions {
            if !moods.insert(expression.mood.as_str()) {
                return Err(invalid("每种表情只能有一组"));
            }
            if let Some(id) = &expression.clip_asset_id {
                require_uuid(id, "expressions.clipAssetId")?;
            }
            if let Some(id) = &expression.voice_asset_id {
                require_uuid(id, "expressions.voiceAssetId")?;
            }
        }
        if let Some(id) = &self.voice.reference_asset_id {
            require_uuid(id, "voice.referenceAssetId")?;
        }
        if let Some(online) = &self.voice.online {
            if online.chars().count() > 200 {
                return Err(invalid("在线声音名最多 200 个字符"));
            }
        }
        if let Some(preset) = &self.voice.preset {
            if !PRESET.is_match(preset) {
                return Err(invalid("声音预设名不正确"));
            }
        }
        if let Some(sources) = &self.sources {
            if sources.len() > 20 {
                return Err(invalid("角色出处最多 20 条"));
            }
            for source in sources {
                validate_text(&source.title, 1, 200, "出处标题")?;
                if source.site.chars().count() > 200 {
                    return Err(invalid("出处站点最多 200 个字符"));
                }
            }
        }
        Ok(())
    }

    /// 解析 + 归一化 + 校验。
    pub fn from_value(value: &Value) -> Result<Self, StoreError> {
        let mut character: Self =
            serde_json::from_value(value.clone()).map_err(|error| invalid(error.to_string()))?;
        character.normalize();
        character.validate()?;
        Ok(character)
    }
}

/// 可编辑的角色（`characterDraftSchema`）：id / createdAt 由角色库拥有。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterDraft {
    /// 编辑已有角色时的 id。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// 名字。
    pub name: String,
    /// 起点。
    #[serde(default)]
    pub source: CharacterSource,
    /// 人设卡。
    #[serde(default)]
    pub card: CharacterCard,
    /// 立绘。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portrait_asset_id: Option<String>,
    /// 头像。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_asset_id: Option<String>,
    /// 舞台视频。
    #[serde(default)]
    pub clips: CharacterClips,
    /// 表情。
    #[serde(default)]
    pub expressions: Vec<CharacterExpression>,
    /// 声音。
    #[serde(default)]
    pub voice: CharacterVoice,
    /// 使用声明。
    #[serde(default)]
    pub disclaimer_accepted: bool,
    /// 草稿 / 可用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<CharacterStatus>,
    /// 出处。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<CharacterSourceItem>>,
    /// 三视图。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turnaround_asset_id: Option<String>,
}

impl CharacterDraft {
    /// 变成完整角色（已有角色保留 id / createdAt）。
    pub fn into_character(self, existing: Option<&Character>) -> Character {
        let id = existing
            .map(|character| character.id.clone())
            .unwrap_or_else(|| format!("char-{}", new_uuid()));
        let created_at = existing
            .map(|character| character.created_at.clone())
            .unwrap_or_else(now_iso);
        Character {
            id,
            name: self.name,
            created_at,
            source: self.source,
            card: self.card,
            portrait_asset_id: self.portrait_asset_id,
            avatar_asset_id: self.avatar_asset_id,
            clips: self.clips,
            expressions: self.expressions,
            voice: self.voice,
            disclaimer_accepted: self.disclaimer_accepted,
            status: self.status,
            sources: self.sources,
            turnaround_asset_id: self.turnaround_asset_id,
        }
    }
}

/// 每个角色的设置（`tulingCharacterPrefsSchema`，全部可选、strict）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterPrefs {
    /// 唤醒词开关。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_wake: Option<bool>,
    /// 唤醒词（1–8 个，每个 2–8 个汉字）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake_words: Option<Vec<String>>,
    /// 用户自己选了唤醒词。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake_custom: Option<bool>,
    /// 说话开关。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speak: Option<bool>,
    /// 她能做多少事。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<CharacterPermission>,
    /// 称呼。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_name: Option<String>,
    /// 关于用户。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_profile: Option<String>,
    /// 主动打招呼。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub greetings: Option<bool>,
    /// 人设预设。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persona: Option<CharacterPersona>,
    /// 自定义人设。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_persona: Option<String>,
    /// 教她的动作。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_actions: Option<Vec<CustomAction>>,
}

impl CharacterPrefs {
    /// 归一化（zod `.trim()`）。
    pub fn normalize(&mut self) {
        if let Some(words) = &mut self.wake_words {
            for word in words {
                *word = word.trim().to_string();
            }
        }
        if let Some(value) = &mut self.user_name {
            *value = value.trim().to_string();
        }
        if let Some(value) = &mut self.user_profile {
            *value = value.trim().to_string();
        }
        if let Some(actions) = &mut self.custom_actions {
            for action in actions {
                action.label = action.label.trim().to_string();
            }
        }
    }

    /// 严格校验（等价 `tulingCharacterPrefsSchema.parse`）。
    pub fn validate(&self) -> Result<(), StoreError> {
        if let Some(words) = &self.wake_words {
            if words.is_empty() || words.len() > 8 {
                return Err(invalid("唤醒词需要 1–8 个"));
            }
            for word in words {
                let length = word.chars().count();
                if !(2..=8).contains(&length) || !HAN_WORD.is_match(word) {
                    return Err(invalid("唤醒词需为 2–8 个汉字"));
                }
            }
        }
        if let Some(name) = &self.user_name {
            if name.chars().count() > 12 {
                return Err(invalid("称呼最多 12 个字符"));
            }
        }
        if let Some(profile) = &self.user_profile {
            if profile.chars().count() > 300 {
                return Err(invalid("关于用户最多 300 个字符"));
            }
        }
        if let Some(persona) = &self.custom_persona {
            if persona.chars().count() > 4000 {
                return Err(invalid("自定义人设最多 4000 个字符"));
            }
        }
        if let Some(actions) = &self.custom_actions {
            if actions.len() > 24 {
                return Err(invalid("教她的动作最多 24 个"));
            }
            for action in actions {
                require_uuid(&action.id, "customActions.id")?;
                require_uuid(&action.asset_id, "customActions.assetId")?;
                validate_text(&action.label, 1, 12, "动作名")?;
            }
        }
        Ok(())
    }

    /// 合并（命令层：只覆盖给出的键，与 TS `{...existing, ...prefs}` 一致）。
    pub fn merged(&self, next: &CharacterPrefs) -> CharacterPrefs {
        let mut out = self.clone();
        if next.use_wake.is_some() {
            out.use_wake = next.use_wake;
        }
        if next.wake_words.is_some() {
            out.wake_words = next.wake_words.clone();
        }
        if next.wake_custom.is_some() {
            out.wake_custom = next.wake_custom;
        }
        if next.speak.is_some() {
            out.speak = next.speak;
        }
        if next.permission.is_some() {
            out.permission = next.permission;
        }
        if next.user_name.is_some() {
            out.user_name = next.user_name.clone();
        }
        if next.user_profile.is_some() {
            out.user_profile = next.user_profile.clone();
        }
        if next.greetings.is_some() {
            out.greetings = next.greetings;
        }
        if next.persona.is_some() {
            out.persona = next.persona;
        }
        if next.custom_persona.is_some() {
            out.custom_persona = next.custom_persona.clone();
        }
        if next.custom_actions.is_some() {
            out.custom_actions = next.custom_actions.clone();
        }
        out
    }
}

/// 她能做多少事（`permission`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CharacterPermission {
    /// 只聊天。
    Chat,
    /// 每次先问。
    Confirm,
    /// 放手做。
    Full,
}

/// 人设预设（`persona`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CharacterPersona {
    /// 图零零。
    Tuling,
    /// 温柔陪伴。
    Gentle,
    /// 元气搭子。
    Buddy,
    /// 毒舌损友。
    Tease,
    /// 专注助手。
    Focus,
    /// 傲娇小姐。
    Tsundere,
    /// 知性学姐。
    Senpai,
    /// 中二魔法少女。
    Chuuni,
    /// 故事大王。
    Storyteller,
    /// 自定义。
    Custom,
}

/// 用户教的动作（`customActions[]`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CustomAction {
    /// 动作 id。
    pub id: String,
    /// 视频。
    pub asset_id: String,
    /// 标签。
    pub label: String,
}

/// 聊天形象（`characterChatLookSchema`）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterChatLook {
    /// 待机视频（最多 12）。
    #[serde(default)]
    pub idle: Vec<String>,
}

/// 某角色未选中的生成图片（`candidates`）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterCandidates {
    /// 三视图候选。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turnaround: Option<Vec<String>>,
    /// 立绘候选。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<Vec<String>>,
    /// 头像候选。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<Vec<String>>,
    /// 新服装候选。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outfit: Option<Vec<String>>,
}

impl CharacterCandidates {
    fn get(&self, kind: &str) -> &[String] {
        match kind {
            "turnaround" => self.turnaround.as_deref().unwrap_or(&[]),
            "cover" => self.cover.as_deref().unwrap_or(&[]),
            "avatar" => self.avatar.as_deref().unwrap_or(&[]),
            _ => self.outfit.as_deref().unwrap_or(&[]),
        }
    }

    fn set(&mut self, kind: &str, list: Vec<String>) {
        match kind {
            "turnaround" => self.turnaround = Some(list),
            "cover" => self.cover = Some(list),
            "avatar" => self.avatar = Some(list),
            _ => self.outfit = Some(list),
        }
    }

    fn validate(&self) -> Result<(), StoreError> {
        for list in [&self.turnaround, &self.cover, &self.avatar, &self.outfit]
            .into_iter()
            .flatten()
        {
            if list.len() > CHARACTER_CANDIDATES {
                return Err(invalid("每种候选图片最多 4 张"));
            }
            for id in list {
                require_uuid(id, "candidates")?;
            }
        }
        Ok(())
    }
}

/// D014：正在 AI 创作里做的角色视频（`clipJobs[]`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClipJob {
    /// AI 创作工程 id。
    pub project_id: String,
    /// 角色 id。
    pub character_id: String,
    /// 用途。
    pub purpose: ClipJobPurpose,
    /// 表情（purpose=expression）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mood: Option<CharacterMood>,
    /// 提示词。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// 提交时间（ISO-8601）。
    pub at: String,
}

/// 视频用途（`clipJobs.purpose`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipJobPurpose {
    /// 待机。
    Idle,
    /// 动作。
    Action,
    /// 表情。
    Expression,
}

/// v1 迁移标记（`migratedFrom`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MigratedFrom {
    /// 固定 1。
    pub version: u8,
    /// 迁移时间。
    pub at: String,
}

/// `characters.v2.json`（`fileSchema`，strict）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterFile {
    /// 固定 2。
    pub version: u8,
    /// 当前角色 id。
    pub active: String,
    /// 用户角色（最多 100）。
    pub characters: Vec<Character>,
    /// 每个角色的设置。
    #[serde(default)]
    pub prefs: BTreeMap<String, CharacterPrefs>,
    /// 每个角色的默认装扮。
    #[serde(default)]
    pub default_outfits: BTreeMap<String, String>,
    /// 默认装扮已经确定过的角色。
    #[serde(default)]
    pub default_outfits_done: Vec<String>,
    /// 每套装扮的聊天形象。
    #[serde(default)]
    pub outfit_looks: BTreeMap<String, CharacterChatLook>,
    /// 未选中的生成图片。
    #[serde(default)]
    pub candidates: BTreeMap<String, CharacterCandidates>,
    /// 正在做的角色视频。
    #[serde(default)]
    pub clip_jobs: Vec<ClipJob>,
    /// v1 迁移标记。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub migrated_from: Option<MigratedFrom>,
}

impl CharacterFile {
    /// 空白文件（`characters.v2.json` 首次创建）。
    pub fn blank() -> Self {
        Self {
            version: 2,
            active: BUILTIN_CHARACTER.to_string(),
            characters: Vec::new(),
            prefs: BTreeMap::new(),
            default_outfits: BTreeMap::new(),
            default_outfits_done: Vec::new(),
            outfit_looks: BTreeMap::new(),
            candidates: BTreeMap::new(),
            clip_jobs: Vec::new(),
            migrated_from: None,
        }
    }

    /// 严格校验（等价 `fileSchema.parse`）。
    pub fn validate(&self) -> Result<(), StoreError> {
        if self.version != 2 {
            return Err(invalid("角色文件版本不是 2"));
        }
        if self.characters.len() > MAX_CHARACTERS {
            return Err(invalid(format!("最多 {MAX_CHARACTERS} 个角色")));
        }
        for character in &self.characters {
            character.validate()?;
        }
        if !self.active.is_empty() && !CHARACTER_ID.is_match(&self.active) {
            return Err(invalid("当前角色 id 不正确"));
        }
        for prefs in self.prefs.values() {
            prefs.validate()?;
        }
        if self.default_outfits_done.len() > MAX_CHARACTERS * 2 {
            return Err(invalid("默认装扮标记过多"));
        }
        for value in self.default_outfits.values() {
            if value.chars().count() > 80 {
                return Err(invalid("默认装扮 id 最多 80 个字符"));
            }
        }
        for look in self.outfit_looks.values() {
            if look.idle.len() > 12 {
                return Err(invalid("聊天形象最多 12 个视频"));
            }
            for id in &look.idle {
                require_uuid(id, "outfitLooks.idle")?;
            }
        }
        for candidates in self.candidates.values() {
            candidates.validate()?;
        }
        if self.clip_jobs.len() > 50 {
            return Err(invalid("角色视频任务最多 50 条"));
        }
        for job in &self.clip_jobs {
            require_uuid(&job.project_id, "clipJobs.projectId")?;
            if job.character_id.is_empty() || job.character_id.chars().count() > 80 {
                return Err(invalid("角色 id 需为 1–80 个字符"));
            }
            if let Some(hint) = &job.hint {
                if hint.chars().count() > 200 {
                    return Err(invalid("提示词最多 200 个字符"));
                }
            }
        }
        Ok(())
    }
}

/// v1 文件（`v1Schema`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterFileV1 {
    /// 固定 1。
    pub version: u8,
    /// 当前角色。
    pub active: String,
    /// 角色（最多 100）。
    pub characters: Vec<Character>,
}

// ---------------------------------------------------------------------------
// 状态（`CharactersState`）
// ---------------------------------------------------------------------------

/// 列表里的角色摘要（`CharacterSummary`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterSummary {
    /// id。
    pub id: String,
    /// 名字。
    pub name: String,
    /// 是不是内置的图零零。
    pub builtin: bool,
    /// 立绘 URL。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portrait: Option<String>,
    /// 头像 URL。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    /// 开场白。
    pub greeting: String,
    /// 装扮数。
    pub outfits: usize,
    /// 视频数。
    pub videos: usize,
    /// 有素材的表情数。
    pub expressions: usize,
    /// 有没有声音。
    pub has_voice: bool,
    /// 哪些东西已经就位。
    pub ready: CharacterReady,
}

/// 摘要里的就位标记。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterReady {
    /// 有设定。
    pub persona: bool,
    /// 有立绘。
    pub portrait: bool,
    /// 有视频。
    pub videos: bool,
    /// 有声音。
    pub voice: bool,
}

/// 角色页的状态（`CharactersState`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharactersState {
    /// 当前角色。
    pub active: String,
    /// 列表（图零零在第一个）。
    pub list: Vec<CharacterSummary>,
    /// 用户角色的完整记录。
    pub characters: Vec<Character>,
    /// 正在导入/导出时的提示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy: Option<String>,
    /// 每个角色的默认装扮。
    pub default_outfits: BTreeMap<String, String>,
    /// 每套装扮的聊天形象。
    pub outfit_looks: BTreeMap<String, CharacterChatLook>,
    /// 每个角色的设置。
    pub prefs: BTreeMap<String, CharacterPrefs>,
    /// 未选中的生成图片。
    pub candidates: BTreeMap<String, CharacterCandidates>,
}

/// 内置角色的计数（图零零的装扮/视频在别处）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuiltinInfo {
    /// 可见装扮数（不含用户新增，由库补上）。
    pub outfits: usize,
    /// 视频数（内置片段目录）。
    pub videos: usize,
    /// 可设置聊天形象的内置装扮 id。
    pub outfit_ids: Vec<String>,
}

impl BuiltinInfo {
    /// 默认：14 套可见装扮、0 个视频。
    pub fn visible() -> Self {
        Self {
            outfits: BUILTIN_OUTFIT_IDS.len(),
            videos: 0,
            outfit_ids: BUILTIN_OUTFIT_IDS.iter().map(|id| id.to_string()).collect(),
        }
    }
}

// ---------------------------------------------------------------------------
// 端口
// ---------------------------------------------------------------------------

/// 一套角色装扮（`CharacterOutfitRecord`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutfitRecord {
    /// `custom-UUID 标识`。
    pub id: String,
    /// 名字。
    pub name: String,
    /// 展示图。
    pub asset_id: String,
    /// 日常素材。
    pub dailies: Vec<String>,
}

/// 角色装扮端口（TS `CharacterLibraryOptions.outfits`）。
pub trait OutfitPort {
    /// 一个角色的装扮。
    fn list(&mut self, character_id: &str) -> Result<Vec<OutfitRecord>, StoreError>;
    /// 新增一套装扮（dailies 同时建立归属）。
    fn add(
        &mut self,
        character_id: &str,
        name: &str,
        asset_id: &str,
        dailies: &[String],
    ) -> Result<(), StoreError>;
    /// 删除一个角色的全部装扮。
    fn remove_all(&mut self, character_id: &str) -> Result<(), StoreError>;
    /// 给一套装扮换展示图。
    fn set_art(&mut self, outfit_id: &str, asset_id: &str) -> Result<(), StoreError>;
    /// 她此刻穿的那套（选中的是她的就返回选中，否则第一套）。
    fn selected(&mut self, character_id: &str) -> Result<Option<String>, StoreError>;
}

/// 只读内存装扮端口（测试）。
#[derive(Debug, Clone, Default)]
pub struct MemoryOutfits {
    /// 装扮记录。
    pub records: Vec<(String, OutfitRecord)>,
    /// 选中 id。
    pub selected: String,
}
impl OutfitPort for MemoryOutfits {
    fn list(&mut self, character_id: &str) -> Result<Vec<OutfitRecord>, StoreError> {
        Ok(self
            .records
            .iter()
            .filter(|(owner, _)| owner == character_id)
            .map(|(_, record)| record.clone())
            .collect())
    }

    fn add(
        &mut self,
        character_id: &str,
        name: &str,
        asset_id: &str,
        dailies: &[String],
    ) -> Result<(), StoreError> {
        let record = OutfitRecord {
            id: format!("custom-{}", new_uuid()),
            name: name.chars().take(30).collect(),
            asset_id: asset_id.to_string(),
            dailies: dailies.to_vec(),
        };
        self.records.push((character_id.to_string(), record));
        Ok(())
    }

    fn remove_all(&mut self, character_id: &str) -> Result<(), StoreError> {
        self.records.retain(|(owner, _)| owner != character_id);
        Ok(())
    }

    fn set_art(&mut self, outfit_id: &str, asset_id: &str) -> Result<(), StoreError> {
        for (_, record) in &mut self.records {
            if record.id == outfit_id {
                record.asset_id = asset_id.to_string();
            }
        }
        Ok(())
    }

    fn selected(&mut self, character_id: &str) -> Result<Option<String>, StoreError> {
        let ids: Vec<String> = self
            .records
            .iter()
            .filter(|(owner, _)| owner == character_id)
            .map(|(_, record)| record.id.clone())
            .collect();
        if ids.is_empty() {
            return Ok(None);
        }
        if ids.contains(&self.selected) {
            Ok(Some(self.selected.clone()))
        } else {
            Ok(Some(ids[0].clone()))
        }
    }
}

/// 文件对话框端口（导出/导入；窗口层实现，默认不弹）。
pub trait CharacterDialogPort: Send + Sync {
    /// 保存对话框（返回目标路径；`None` = 取消）。
    fn save(&self, suggested_name: &str) -> Option<PathBuf>;
    /// 打开对话框（返回角色包路径；空 = 取消）。
    fn open(&self) -> Vec<PathBuf>;
}

/// 桌面状态机上的装扮端口（Application 的真实接线）。
///
/// `DesktopPlayback` 缓存着桌面状态；这里统一走它的 `with_state` / `read_state`，
/// 保证角色域写装扮后，播放命令看到的还是同一份状态。
pub struct DesktopOutfits<'a> {
    /// Store（装扮落在 `desktop-playback:v1` 的 `customOutfits` / `outfitAssignments`）。
    pub store: &'a crate::logic::store::Store,
    /// 播放状态机（缓存 + 提交）。
    pub playback: &'a mut crate::logic::desktop::DesktopPlayback,
}

impl OutfitPort for DesktopOutfits<'_> {
    fn list(&mut self, character_id: &str) -> Result<Vec<OutfitRecord>, StoreError> {
        self.playback.read_state(self.store, |state| {
            state
                .custom_outfits
                .iter()
                .filter(|outfit| outfit.character_id == character_id)
                .map(|outfit| OutfitRecord {
                    id: outfit.id.clone(),
                    name: outfit.name.clone(),
                    asset_id: outfit.asset_id.clone(),
                    dailies: state
                        .outfit_assignments
                        .iter()
                        .filter(|assignment| {
                            assignment.outfit_id.as_deref() == Some(outfit.id.as_str())
                                && assignment.item.kind
                                    == crate::logic::store::contracts::ItemKind::Asset
                        })
                        .map(|assignment| assignment.item.id.clone())
                        .collect(),
                })
                .collect()
        })
    }

    fn add(
        &mut self,
        character_id: &str,
        name: &str,
        asset_id: &str,
        dailies: &[String],
    ) -> Result<(), StoreError> {
        self.playback.with_state(self.store, |state| {
            if state.custom_outfits.len() >= crate::logic::store::contracts::MAX_CUSTOM_OUTFITS {
                return Err(StoreError::new(
                    crate::logic::store::CODE_LIMIT,
                    crate::logic::store::MSG_OUTFIT_LIMIT,
                ));
            }
            let id = format!("custom-{}", new_uuid());
            state
                .custom_outfits
                .push(crate::logic::store::contracts::CustomOutfit {
                    id: id.clone(),
                    name: name.chars().take(30).collect(),
                    asset_id: asset_id.to_string(),
                    character_id: character_id.to_string(),
                });
            for daily in dailies {
                state.outfit_assignments.retain(|assignment| {
                    !(assignment.item.kind == crate::logic::store::contracts::ItemKind::Asset
                        && assignment.item.id == *daily)
                });
                state
                    .outfit_assignments
                    .push(crate::logic::store::contracts::OutfitAssignment {
                        item: crate::logic::store::contracts::DesktopItem::asset(daily),
                        outfit_id: Some(id.clone()),
                    });
                if !state.character_asset_ids.iter().any(|id| id == daily) {
                    state.character_asset_ids.push(daily.clone());
                }
            }
            Ok(())
        })
    }

    fn remove_all(&mut self, character_id: &str) -> Result<(), StoreError> {
        self.playback.with_state(self.store, |state| {
            let gone: BTreeSet<String> = state
                .custom_outfits
                .iter()
                .filter(|outfit| outfit.character_id == character_id)
                .map(|outfit| outfit.id.clone())
                .collect();
            if gone.is_empty() {
                return Ok(());
            }
            state
                .custom_outfits
                .retain(|outfit| !gone.contains(&outfit.id));
            for assignment in &mut state.outfit_assignments {
                if assignment
                    .outfit_id
                    .as_deref()
                    .is_some_and(|id| gone.contains(id))
                {
                    assignment.outfit_id = None;
                }
            }
            state.favorite_outfit_ids.retain(|id| !gone.contains(id));
            if gone.contains(&state.selected_outfit_id) {
                state.selected_outfit_id =
                    crate::logic::store::contracts::DEFAULT_OUTFIT_ID.to_string();
            }
            Ok(())
        })
    }

    fn set_art(&mut self, outfit_id: &str, asset_id: &str) -> Result<(), StoreError> {
        self.playback.with_state(self.store, |state| {
            for outfit in &mut state.custom_outfits {
                if outfit.id == outfit_id {
                    outfit.asset_id = asset_id.to_string();
                }
            }
            Ok(())
        })
    }

    fn selected(&mut self, character_id: &str) -> Result<Option<String>, StoreError> {
        self.playback.read_state(self.store, |state| {
            let mut ids: Vec<String> = state
                .custom_outfits
                .iter()
                .filter(|outfit| outfit.character_id == character_id)
                .map(|outfit| outfit.id.clone())
                .collect();
            if character_id == BUILTIN_CHARACTER {
                ids.extend(BUILTIN_OUTFIT_IDS.iter().map(|id| id.to_string()));
            }
            if ids.is_empty() {
                return None;
            }
            if ids.iter().any(|id| id == &state.selected_outfit_id) {
                Some(state.selected_outfit_id.clone())
            } else {
                Some(ids[0].clone())
            }
        })
    }
}

// ---------------------------------------------------------------------------
// 素材助手
// ---------------------------------------------------------------------------

/// 角色库用到的素材操作（`CharacterLibraryOptions.assets` 的等价物）。
pub struct LibraryAssets<'a> {
    store: &'a crate::logic::store::Store,
}

impl<'a> LibraryAssets<'a> {
    /// 绑定 Store。
    pub fn new(store: &'a crate::logic::store::Store) -> Self {
        Self { store }
    }

    /// 素材行（文件必须存在，与 `store.ts:83` 相同）。
    pub fn get(&self, id: &str) -> Option<Asset> {
        AssetService::new(self.store).asset(id).ok()
    }

    /// 素材文件路径。
    pub fn path(&self, id: &str) -> Result<PathBuf, StoreError> {
        self.store.asset_path(id)
    }

    /// 导入图片/视频（走 P3 素材层：探测 + 缩略图 + 落库）。
    pub fn import_file(&self, path: &Path) -> Result<Asset, StoreError> {
        AssetService::new(self.store).import(path, &ImportOptions::default())
    }

    /// 导入一段 WAV 参考录音（P3 素材层暂不导入音频；这里只解析 WAV 头，不 spawn）。
    pub fn import_wav(&self, bytes: &[u8], name: &str) -> Result<Asset, StoreError> {
        let duration_ms = wav_seconds(bytes).map(|seconds| (seconds * 1000.0).round() as u64);
        let Some(duration_ms) = duration_ms else {
            return Err(invalid_media("WAV 录音格式不对"));
        };
        let id = new_uuid();
        let assets_dir = self.store.root().join("assets");
        fs::create_dir_all(&assets_dir).map_err(io_error)?;
        let file = format!("{id}.wav");
        let destination = assets_dir.join(&file);
        let thumbnail = assets_dir.join(format!("{id}.thumb.png"));
        let asset = Asset {
            id: id.clone(),
            name: name.to_string(),
            kind: AssetKind::Audio,
            bytes: bytes.len() as u64,
            width: 0,
            height: 0,
            duration_ms: Some(duration_ms),
            created_at: now_iso(),
            url: format!("too-asset://media/{id}"),
            thumbnail: format!("too-asset://media/{id}/thumb"),
            source: crate::logic::assets::AssetSource::Import,
            derivation: None,
        };
        let write = || -> Result<(), StoreError> {
            fs::write(&destination, bytes).map_err(io_error)?;
            fs::write(&thumbnail, tiny_png()).map_err(io_error)?;
            let data = serde_json::to_value(&asset).map_err(StoreError::invalid_data)?;
            self.store.insert_asset(&id, &file, &data)?;
            Ok(())
        };
        if let Err(error) = write() {
            let _ = fs::remove_file(&destination);
            let _ = fs::remove_file(&thumbnail);
            return Err(error);
        }
        Ok(asset)
    }

    /// 删除一个素材（与 TS 一样吞掉错误：候选图片允许已不存在）。
    pub fn remove(&self, id: &str) {
        let _ = AssetService::new(self.store).delete(id);
    }

    /// `expect(id, kind)`：素材必须存在且种类正确。
    pub fn expect(&self, id: &str, kind: AssetKind) -> Result<(), StoreError> {
        let Some(asset) = self.get(id) else {
            return Err(StoreError::new(
                CODE_ASSET_MISSING,
                "有素材已被删除，请重新选择",
            ));
        };
        if asset.kind != kind {
            let name = match kind {
                AssetKind::Image => "图片",
                AssetKind::Video => "视频",
                AssetKind::Audio => "音频",
            };
            return Err(invalid_media(format!("{} 不是{name}", asset.name)));
        }
        Ok(())
    }

    /// 声音参考：WAV、3–30 秒。
    pub fn expect_voice(&self, id: &str) -> Result<(), StoreError> {
        self.expect(id, AssetKind::Audio)?;
        let path = self.path(id)?;
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
            != Some("wav")
        {
            return Err(invalid_media("参考录音需为 WAV 格式"));
        }
        let seconds = self
            .get(id)
            .and_then(|asset| asset.duration_ms)
            .unwrap_or(0) as f64
            / 1000.0;
        if !(3.0..=30.0).contains(&seconds) {
            return Err(invalid_media("参考录音时长需在 3–30 秒之间"));
        }
        Ok(())
    }
}

/// 1×1 透明 PNG（音频素材的缩略图占位；P3 素材层不生成音频缩略图）。
fn tiny_png() -> Vec<u8> {
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    PNG.to_vec()
}

// ---------------------------------------------------------------------------
// 迁移备份
// ---------------------------------------------------------------------------

/// 一次性备份的额外内容（`CharacterLibraryOptions.backup`）。
#[derive(Debug, Clone, Default)]
pub struct BackupSpec {
    /// 除 `characters.json` 外还要复制的文件。
    pub files: Vec<PathBuf>,
    /// 以 JSON 存到备份目录的状态（名字, 值）。
    pub states: Vec<(String, Value)>,
}

// ---------------------------------------------------------------------------
// 角色库
// ---------------------------------------------------------------------------

/// 用户角色库（`CharacterLibrary` 的数据部分）。
pub struct CharacterLibrary {
    root: PathBuf,
}

impl CharacterLibrary {
    /// 打开 `<data>/characters`（不存在时创建；IO 失败留到读写时报告）。
    pub fn new(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref().to_path_buf();
        let _ = fs::create_dir_all(&root);
        Self { root }
    }

    /// 数据目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `characters.v2.json` 路径。
    pub fn file(&self) -> PathBuf {
        self.root.join(CHARACTERS_V2)
    }

    /// 读文件（含 v1 迁移、一次性备份、坏文件改名）。
    pub fn load(&self) -> Result<CharacterFile, StoreError> {
        self.load_with_backup(&BackupSpec::default())
    }

    /// 读文件（第一次建 v2 时同时备份 `backup.files` / `backup.states`）。
    pub fn load_with_backup(&self, backup: &BackupSpec) -> Result<CharacterFile, StoreError> {
        let file = self.file();
        let mut fresh = false;
        let mut data = if file.exists() {
            match fs::read_to_string(&file) {
                Ok(raw) => match serde_json::from_str::<Value>(&raw) {
                    Ok(value) => match CharacterFile::from_value(&value) {
                        Ok(file) => Some(file),
                        Err(_) => {
                            self.rename_unreadable(&file);
                            None
                        }
                    },
                    Err(_) => {
                        self.rename_unreadable(&file);
                        None
                    }
                },
                Err(_) => {
                    self.rename_unreadable(&file);
                    None
                }
            }
        } else {
            None
        };
        let mut data = match data.take() {
            Some(data) => data,
            None => {
                fresh = true;
                self.backup_once(backup)?;
                let v1 = self.root.join(CHARACTERS_V1);
                let old = if v1.exists() {
                    match fs::read_to_string(&v1)
                        .ok()
                        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                        .and_then(|value| CharacterFileV1::from_value(&value).ok())
                    {
                        Some(old) => Some(old),
                        None => {
                            // 留一份副本做诊断；v1 本身永远不改。
                            let _ = fs::copy(&v1, self.root.join(unreadable_name(&v1)));
                            None
                        }
                    }
                } else {
                    None
                };
                match old {
                    Some(old) => CharacterFile {
                        version: 2,
                        active: old.active,
                        characters: old.characters,
                        migrated_from: Some(MigratedFrom {
                            version: 1,
                            at: now_iso(),
                        }),
                        ..CharacterFile::blank()
                    },
                    None => CharacterFile::blank(),
                }
            }
        };
        if data.active != BUILTIN_CHARACTER
            && !data
                .characters
                .iter()
                .any(|character| character.id == data.active)
        {
            data.active = BUILTIN_CHARACTER.to_string();
        }
        if fresh {
            self.write(&data)?;
        }
        Ok(data)
    }

    /// 写文件（`JSON.stringify(data, null, 2)` 的等价物；原子写）。
    pub fn write(&self, data: &CharacterFile) -> Result<(), StoreError> {
        fs::create_dir_all(&self.root).map_err(io_error)?;
        let file = self.file();
        let mut partial = file.clone().into_os_string();
        partial.push(".partial");
        let partial = PathBuf::from(partial);
        let json =
            serde_json::to_string_pretty(data).map_err(|error| StoreError::invalid_data(error))?;
        fs::write(&partial, json).map_err(io_error)?;
        fs::rename(&partial, &file).map_err(io_error)?;
        Ok(())
    }

    /// R027 升级前的一次性备份（已存在则不动）。
    fn backup_once(&self, backup: &BackupSpec) -> Result<(), StoreError> {
        let directory = self.root.join(CHARACTERS_BACKUP);
        if directory.exists() {
            return Ok(());
        }
        let partial = self.root.join(format!("{CHARACTERS_BACKUP}.partial"));
        let _ = fs::remove_dir_all(&partial);
        fs::create_dir_all(&partial).map_err(io_error)?;
        let mut files = vec![self.root.join(CHARACTERS_V1)];
        files.extend(backup.files.iter().cloned());
        for (index, file) in files.iter().enumerate() {
            if !file.exists() {
                continue;
            }
            let name = file
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("file");
            let _ = fs::copy(file, partial.join(format!("{index}-{name}")));
        }
        for (name, state) in &backup.states {
            let json = serde_json::to_string_pretty(state).unwrap_or_default();
            let _ = fs::write(partial.join(format!("{name}.json")), json);
        }
        let _ = fs::write(
            partial.join("README.txt"),
            format!(
                "R027 升级前的角色、设置和桌面状态（{}）。\n回到旧数据：退出 TooDesktop，删除 {}；旧的 {} 一直保留、没有改过。\n",
                now_iso(),
                CHARACTERS_V2,
                CHARACTERS_V1
            ),
        );
        fs::rename(&partial, &directory).map_err(io_error)
    }

    fn rename_unreadable(&self, file: &Path) {
        let _ = fs::rename(file, self.root.join(unreadable_name(file)));
    }

    /// 每套装扮的聊天形象。
    pub fn chat_idle(
        &self,
        data: &CharacterFile,
        assets: &LibraryAssets,
        outfits: &mut dyn OutfitPort,
        character_id: &str,
    ) -> Result<Vec<String>, StoreError> {
        let selected = outfits.selected(character_id)?;
        let own = selected
            .and_then(|outfit| data.outfit_looks.get(&outfit))
            .map(|look| {
                look.idle
                    .iter()
                    .filter(|id| {
                        assets
                            .get(id)
                            .map(|asset| asset.kind == AssetKind::Video)
                            .unwrap_or(false)
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if !own.is_empty() {
            return Ok(own);
        }
        if character_id == BUILTIN_CHARACTER {
            return Ok(Vec::new());
        }
        Ok(data
            .characters
            .iter()
            .find(|character| character.id == character_id)
            .map(|character| character.clips.idle.clone())
            .unwrap_or_default())
    }

    /// 她仍然在用的素材（删除素材前询问，`usedBy`）。
    pub fn used_by(
        &self,
        data: &CharacterFile,
        outfits: &mut dyn OutfitPort,
        asset_id: &str,
    ) -> Result<Vec<String>, StoreError> {
        let mut names: Vec<String> = data
            .characters
            .iter()
            .filter(|character| {
                character_asset_ids(character)
                    .iter()
                    .any(|id| id == asset_id)
            })
            .map(|character| character.name.clone())
            .collect();
        for (outfit, look) in &data.outfit_looks {
            if !look.idle.iter().any(|id| id == asset_id) {
                continue;
            }
            let owner = data.characters.iter().find(|character| {
                outfits
                    .list(&character.id)
                    .map(|list| list.iter().any(|record| &record.id == outfit))
                    .unwrap_or(false)
            });
            names.push(
                owner
                    .map(|character| character.name.clone())
                    .unwrap_or_else(|| "图零零".to_string()),
            );
        }
        let mut seen = BTreeSet::new();
        names.retain(|name| seen.insert(name.clone()));
        Ok(names)
    }

    /// 角色页状态（`snapshot`）。
    pub fn snapshot(
        &self,
        data: &CharacterFile,
        assets: &LibraryAssets,
        outfits: &mut dyn OutfitPort,
        builtin: &BuiltinInfo,
    ) -> Result<CharactersState, StoreError> {
        let custom_builtin = outfits.list(BUILTIN_CHARACTER)?.len();
        let tuling = CharacterSummary {
            id: BUILTIN_CHARACTER.to_string(),
            name: "图零零".to_string(),
            builtin: true,
            portrait: None,
            avatar: None,
            greeting: String::new(),
            outfits: builtin.outfits + custom_builtin,
            videos: builtin.videos,
            expressions: 0,
            has_voice: true,
            ready: CharacterReady {
                persona: true,
                portrait: true,
                videos: true,
                voice: true,
            },
        };
        let mut list = Vec::with_capacity(data.characters.len() + 1);
        for character in &data.characters {
            let outfit_list = outfits.list(&character.id)?;
            let videos = character.clips.idle.len() + character.clips.actions.len();
            let expressions = character
                .expressions
                .iter()
                .filter(|expression| {
                    expression.clip_asset_id.is_some() || expression.voice_asset_id.is_some()
                })
                .count();
            let has_voice = character.voice.reference_asset_id.is_some()
                || character
                    .voice
                    .online
                    .as_deref()
                    .is_some_and(|online| !online.is_empty());
            let portrait = assets
                .get(character.portrait_asset_id.as_deref().unwrap_or(""))
                .or_else(|| assets.get(character.source.image_asset_id.as_deref().unwrap_or("")))
                .map(|asset| asset.url);
            let avatar = character
                .avatar_asset_id
                .as_deref()
                .and_then(|id| assets.get(id))
                .map(|asset| asset.url);
            list.push(CharacterSummary {
                id: character.id.clone(),
                name: character.name.clone(),
                builtin: false,
                portrait: portrait.clone(),
                avatar,
                greeting: character.card.greeting.clone(),
                outfits: outfit_list.len(),
                videos,
                expressions,
                has_voice,
                ready: CharacterReady {
                    persona: !character.card.persona.trim().is_empty(),
                    portrait: character.portrait_asset_id.is_some()
                        || character.source.image_asset_id.is_some(),
                    videos: videos > 0,
                    voice: has_voice,
                },
            });
        }
        list.insert(0, tuling);
        Ok(CharactersState {
            active: data.active.clone(),
            list,
            characters: data.characters.clone(),
            busy: None,
            default_outfits: data.default_outfits.clone(),
            outfit_looks: data.outfit_looks.clone(),
            prefs: data.prefs.clone(),
            candidates: data.candidates.clone(),
        })
    }

    /// 内置角色 id（含用户给她加的装扮）。
    pub fn builtin_outfit_ids(
        &self,
        outfits: &mut dyn OutfitPort,
        builtin: &BuiltinInfo,
    ) -> Result<Vec<String>, StoreError> {
        let mut ids = builtin.outfit_ids.clone();
        for record in outfits.list(BUILTIN_CHARACTER)? {
            if !ids.contains(&record.id) {
                ids.push(record.id);
            }
        }
        Ok(ids)
    }

    /// 一套装扮是否属于这个角色（`outfitOwned`）。
    pub fn outfit_owned(
        &self,
        outfits: &mut dyn OutfitPort,
        builtin: &BuiltinInfo,
        character_id: &str,
        outfit_id: &str,
    ) -> Result<bool, StoreError> {
        if outfits
            .list(character_id)?
            .iter()
            .any(|record| record.id == outfit_id)
        {
            return Ok(true);
        }
        if character_id != BUILTIN_CHARACTER {
            return Ok(false);
        }
        Ok(BUILTIN_OUTFIT_IDS.contains(&outfit_id)
            || self
                .builtin_outfit_ids(outfits, builtin)?
                .iter()
                .any(|id| id == outfit_id))
    }

    /// 每个角色都有默认装扮（R027；`ensureDefaultOutfits`）。
    pub fn ensure_default_outfits(
        &self,
        store: &crate::logic::store::Store,
        outfits: &mut dyn OutfitPort,
    ) -> Result<usize, StoreError> {
        let mut data = self.load()?;
        let assets = LibraryAssets::new(store);
        let mut made = 0;
        let mut changed = false;
        for character in &data.characters {
            if data
                .default_outfits_done
                .iter()
                .any(|id| id == &character.id)
            {
                continue;
            }
            let mut list = outfits.list(&character.id)?;
            let picture = character
                .portrait_asset_id
                .clone()
                .or_else(|| character.source.image_asset_id.clone());
            if list.is_empty() {
                if let Some(picture) = picture {
                    if assets
                        .get(&picture)
                        .map(|asset| asset.kind == AssetKind::Image)
                        .unwrap_or(false)
                    {
                        outfits.add(&character.id, "默认服装", &picture, &[])?;
                        list = outfits.list(&character.id)?;
                        made += 1;
                    }
                }
            }
            if let Some(first) = list.first() {
                data.default_outfits
                    .insert(character.id.clone(), first.id.clone());
            }
            data.default_outfits_done.push(character.id.clone());
            changed = true;
        }
        if changed {
            self.write(&data)?;
        }
        Ok(made)
    }

    /// 每个角色的设置（`prefs`）。
    pub fn prefs(&self, id: &str) -> Result<Option<CharacterPrefs>, StoreError> {
        Ok(self.load()?.prefs.get(id).cloned())
    }

    /// 写设置（`setPrefs`；不存在的用户角色忽略）。
    pub fn set_prefs(&self, id: &str, prefs: &CharacterPrefs) -> Result<bool, StoreError> {
        let mut data = self.load()?;
        if id != BUILTIN_CHARACTER && !data.characters.iter().any(|character| character.id == id) {
            return Ok(false);
        }
        let mut prefs = prefs.clone();
        prefs.normalize();
        prefs.validate()?;
        if serde_json::to_value(&prefs).ok() == serde_json::to_value(data.prefs.get(id)).ok() {
            return Ok(false);
        }
        data.prefs.insert(id.to_string(), prefs);
        self.write(&data)?;
        Ok(true)
    }

    /// 命令层的设置修改（active 角色的设置属于聊天页）。
    pub fn update_prefs(&self, id: &str, patch: &CharacterPrefs) -> Result<(), StoreError> {
        let mut data = self.load()?;
        if id != BUILTIN_CHARACTER && !data.characters.iter().any(|character| character.id == id) {
            return Err(invalid("这个角色已被删除"));
        }
        if data.active == id {
            return Err(invalid("当前角色的设置请在聊天设置中修改"));
        }
        let existing = data.prefs.get(id).cloned().unwrap_or_default();
        let merged = existing.merged(patch);
        let mut merged = merged;
        merged.normalize();
        merged.validate()?;
        if serde_json::to_value(&merged).ok() == serde_json::to_value(data.prefs.get(id)).ok() {
            return Ok(());
        }
        data.prefs.insert(id.to_string(), merged);
        self.write(&data)
    }

    /// 当前用户角色（`active`；`None` = 图零零）。
    pub fn active(&self) -> Result<Option<Character>, StoreError> {
        let data = self.load()?;
        Ok(data
            .characters
            .iter()
            .find(|character| character.id == data.active)
            .cloned())
    }

    /// 读一个角色。
    pub fn get(&self, id: &str) -> Result<Option<Character>, StoreError> {
        Ok(self
            .load()?
            .characters
            .iter()
            .find(|character| character.id == id)
            .cloned())
    }

    /// 保存（`character.save`）：返回保存后的角色。
    pub fn save(
        &self,
        draft: &CharacterDraft,
        store: &crate::logic::store::Store,
    ) -> Result<Character, StoreError> {
        if !draft.disclaimer_accepted {
            return Err(invalid("请先确认使用声明"));
        }
        let mut data = self.load()?;
        let existing = draft
            .id
            .as_deref()
            .and_then(|id| data.characters.iter().find(|character| character.id == id))
            .cloned();
        if draft.id.as_deref() == Some(BUILTIN_CHARACTER)
            || (draft.id.is_some() && existing.is_none())
        {
            return Err(invalid("这个角色不能修改或已被删除"));
        }
        if existing.is_none() && data.characters.len() >= MAX_CHARACTERS {
            return Err(StoreError::new(
                CODE_LIMIT,
                format!("最多 {MAX_CHARACTERS} 个角色"),
            ));
        }
        let mut next = draft.clone().into_character(existing.as_ref());
        next.normalize();
        next.validate()?;
        let assets = LibraryAssets::new(store);
        for id in [
            draft.source.image_asset_id.as_deref(),
            draft.portrait_asset_id.as_deref(),
            draft.avatar_asset_id.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            assets.expect(id, AssetKind::Image)?;
        }
        for id in draft
            .clips
            .idle
            .iter()
            .chain(draft.clips.actions.iter().map(|action| &action.asset_id))
            .chain(
                draft
                    .expressions
                    .iter()
                    .filter_map(|e| e.clip_asset_id.as_ref()),
            )
        {
            assets.expect(id, AssetKind::Video)?;
        }
        for id in std::iter::once(draft.voice.reference_asset_id.as_ref())
            .flatten()
            .chain(
                draft
                    .expressions
                    .iter()
                    .filter_map(|expression| expression.voice_asset_id.as_ref()),
            )
        {
            assets.expect_voice(id)?;
        }
        match &existing {
            Some(existing) => {
                for character in &mut data.characters {
                    if character.id == existing.id {
                        *character = next.clone();
                    }
                }
            }
            None => {
                data.default_outfits_done.push(next.id.clone());
                data.characters.push(next.clone());
            }
        }
        self.write(&data)?;
        Ok(next)
    }

    /// 删除（`character.remove`）：返回删除前的角色 + 是否本来是她。
    pub fn remove(
        &self,
        store: &crate::logic::store::Store,
        outfits: &mut dyn OutfitPort,
        id: &str,
    ) -> Result<Option<RemovedCharacter>, StoreError> {
        if id == BUILTIN_CHARACTER {
            return Err(invalid("内置角色不能删除"));
        }
        let mut data = self.load()?;
        let Some(position) = data
            .characters
            .iter()
            .position(|character| character.id == id)
        else {
            return Ok(None);
        };
        let was_active = data.active == id;
        let character = data.characters.remove(position);
        if was_active {
            data.active = BUILTIN_CHARACTER.to_string();
        }
        for outfit in outfits.list(id)? {
            data.outfit_looks.remove(&outfit.id);
        }
        let leftovers: Vec<String> = CHARACTER_IMAGE_KINDS
            .iter()
            .flat_map(|kind| {
                data.candidates
                    .get(id)
                    .map(|candidates| candidates.get(kind).to_vec())
                    .unwrap_or_default()
            })
            .collect();
        data.prefs.remove(id);
        data.default_outfits.remove(id);
        data.candidates.remove(id);
        data.default_outfits_done.retain(|done| done != id);
        outfits.remove_all(id)?;
        self.write(&data)?;
        let assets = LibraryAssets::new(store);
        for old in leftovers {
            if self.used_by(&data, outfits, &old)?.is_empty() {
                assets.remove(&old);
            }
        }
        Ok(Some(RemovedCharacter {
            character,
            was_active,
        }))
    }

    /// 切换角色（`character.activate`）：返回是否真的换了。
    pub fn activate(&self, id: &str) -> Result<bool, StoreError> {
        let mut data = self.load()?;
        if id != BUILTIN_CHARACTER && !data.characters.iter().any(|character| character.id == id) {
            return Err(invalid("这个角色已被删除"));
        }
        if data.active == id {
            return Ok(false);
        }
        data.active = id.to_string();
        self.write(&data)?;
        Ok(true)
    }

    /// 保存录音为她的声音参考（`character.voice.save`；5–30 秒 WAV）。
    pub fn voice_save(
        &self,
        store: &crate::logic::store::Store,
        id: &str,
        wav: &[u8],
        name: &str,
    ) -> Result<VoiceResult, StoreError> {
        let mut data = self.load()?;
        let Some(position) = data
            .characters
            .iter()
            .position(|character| character.id == id)
        else {
            return Err(invalid(if id == BUILTIN_CHARACTER {
                "图零零的声音是内置的"
            } else {
                "这个角色已被删除"
            }));
        };
        let seconds =
            wav_seconds(wav).ok_or_else(|| invalid_media("录音格式不对，请换一段重试"))?;
        if seconds < 5.0 {
            return Err(invalid_media("录音太短了，请录 5 秒以上"));
        }
        if seconds > 30.5 {
            return Err(invalid_media("录音太长了，请控制在 30 秒以内"));
        }
        let file_name = format!("{}.wav", safe_stem(name, 50, false));
        let assets = LibraryAssets::new(store);
        let asset = assets.import_wav(wav, &file_name)?;
        let character = &mut data.characters[position];
        character.voice.reference_asset_id = Some(asset.id.clone());
        let changed_active = data.active == id;
        self.write(&data)?;
        Ok(VoiceResult {
            asset_id: asset.id,
            seconds,
            changed_active,
        })
    }

    /// 设置一套装扮的聊天形象（`character.outfit.look`）；空列表 = 删除。
    pub fn outfit_look(
        &self,
        id: &str,
        outfit_id: &str,
        look: &CharacterChatLook,
        outfits: &mut dyn OutfitPort,
        builtin: &BuiltinInfo,
        assets: &LibraryAssets,
    ) -> Result<bool, StoreError> {
        let mut data = self.load()?;
        if id != BUILTIN_CHARACTER && !data.characters.iter().any(|character| character.id == id) {
            return Err(invalid("这个角色已被删除"));
        }
        if !self.outfit_owned(outfits, builtin, id, outfit_id)? {
            return Err(StoreError::new(
                "outfit_missing",
                "这套装扮不属于这个角色，请刷新后重试",
            ));
        }
        for asset in &look.idle {
            require_uuid(asset, "outfitLooks.idle")?;
            assets.expect(asset, AssetKind::Video)?;
        }
        if look.idle.len() > 12 {
            return Err(invalid("聊天形象最多 12 个视频"));
        }
        if look.idle.is_empty() {
            data.outfit_looks.remove(outfit_id);
        } else {
            data.outfit_looks
                .insert(outfit_id.to_string(), look.clone());
        }
        let changed_active = data.active == id;
        self.write(&data)?;
        Ok(changed_active)
    }

    /// 一套装扮加入新的聊天形象（R027 第四期，`addOutfitIdle`）。
    pub fn add_outfit_idle(
        &self,
        store: &crate::logic::store::Store,
        outfits: &mut dyn OutfitPort,
        builtin: &BuiltinInfo,
        character_id: &str,
        outfit_id: &str,
        asset_id: &str,
    ) -> Result<bool, StoreError> {
        if !self.outfit_owned(outfits, builtin, character_id, outfit_id)? {
            return Ok(false);
        }
        LibraryAssets::new(store).expect(asset_id, AssetKind::Video)?;
        let mut data = self.load()?;
        let mut idle = data
            .outfit_looks
            .get(outfit_id)
            .map(|look| look.idle.clone())
            .unwrap_or_default();
        idle.retain(|id| id != asset_id);
        idle.push(asset_id.to_string());
        if idle.len() > 12 {
            let drop = idle.len() - 12;
            idle.drain(0..drop);
        }
        data.outfit_looks
            .insert(outfit_id.to_string(), CharacterChatLook { idle });
        let changed_active = data.active == character_id;
        self.write(&data)?;
        Ok(changed_active)
    }

    /// 使用一张生成图片（`character.image.use`）。
    pub fn image_use(
        &self,
        store: &crate::logic::store::Store,
        outfits: &mut dyn OutfitPort,
        id: &str,
        kind: &str,
        asset_id: &str,
    ) -> Result<bool, StoreError> {
        let mut data = self.load()?;
        let assets = LibraryAssets::new(store);
        if id == BUILTIN_CHARACTER && kind == "outfit" {
            if let Some(candidates) = data.candidates.get_mut(id) {
                if let Some(outfit) = &mut candidates.outfit {
                    outfit.retain(|item| item != asset_id);
                }
            }
            self.write(&data)?;
            return Ok(false);
        }
        let Some(position) = data
            .characters
            .iter()
            .position(|character| character.id == id)
        else {
            return Err(invalid("这个角色已被删除"));
        };
        assets.expect(asset_id, AssetKind::Image)?;
        {
            let character = &mut data.characters[position];
            match kind {
                "turnaround" => character.turnaround_asset_id = Some(asset_id.to_string()),
                "cover" => character.portrait_asset_id = Some(asset_id.to_string()),
                "avatar" => character.avatar_asset_id = Some(asset_id.to_string()),
                _ => {}
            }
        }
        if let Some(candidates) = data.candidates.get_mut(id) {
            let mut list = candidates.get(kind).to_vec();
            list.retain(|item| item != asset_id);
            candidates.set(kind, list);
        }
        if kind == "cover" {
            let own = outfits.list(id)?;
            let default = data.default_outfits.get(id).cloned();
            let first = own
                .iter()
                .find(|record| default.as_deref() == Some(record.id.as_str()))
                .or_else(|| own.first())
                .cloned();
            match first {
                None => {
                    outfits.add(id, "默认服装", asset_id, &[])?;
                    if let Some(made) = outfits.list(id)?.first() {
                        data.default_outfits.insert(id.to_string(), made.id.clone());
                    }
                }
                Some(first) => {
                    if first.asset_id != asset_id {
                        outfits.set_art(&first.id, asset_id)?;
                    }
                }
            }
        }
        let changed_active = data.active == id;
        self.write(&data)?;
        Ok(changed_active)
    }

    /// 未选中的候选（`candidates`）。
    pub fn candidates(&self, id: &str) -> Result<Option<CharacterCandidates>, StoreError> {
        Ok(self.load()?.candidates.get(id).cloned())
    }
}

/// 删除结果（Application 处理聊天/记忆清理与激活通知）。
#[derive(Debug, Clone, PartialEq)]
pub struct RemovedCharacter {
    /// 删除前的角色。
    pub character: Character,
    /// 本来是她。
    pub was_active: bool,
}

/// 声音保存结果。
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceResult {
    /// 新素材 id。
    pub asset_id: String,
    /// 录音秒数。
    pub seconds: f64,
    /// 恰好是当前角色（声音从下一句起生效）。
    pub changed_active: bool,
}

// ---------------------------------------------------------------------------
// 纯函数
// ---------------------------------------------------------------------------

impl CharacterFile {
    /// 解析 + 归一化 + 校验（`fileSchema.parse` 的等价物）。
    pub fn from_value(value: &Value) -> Result<Self, StoreError> {
        let raw: Value = value.clone();
        let mut file: Self =
            serde_json::from_value(raw).map_err(|error| invalid(error.to_string()))?;
        file.characters.iter_mut().for_each(Character::normalize);
        file.validate()?;
        Ok(file)
    }
}

impl CharacterFileV1 {
    fn from_value(value: &Value) -> Result<Self, StoreError> {
        let mut file: Self =
            serde_json::from_value(value.clone()).map_err(|error| invalid(error.to_string()))?;
        file.characters.iter_mut().for_each(Character::normalize);
        if file.version != 1 {
            return Err(invalid("角色文件版本不是 1"));
        }
        if file.characters.len() > MAX_CHARACTERS {
            return Err(invalid("角色过多"));
        }
        for character in &file.characters {
            character.validate()?;
        }
        Ok(file)
    }
}

/// 一个角色用到的全部素材（导出、占用检查；顺序与 TS `characterAssetIds` 一致）。
pub fn character_asset_ids(character: &Character) -> Vec<String> {
    let mut ids = Vec::new();
    for value in [
        &character.source.image_asset_id,
        &character.portrait_asset_id,
        &character.avatar_asset_id,
        &character.turnaround_asset_id,
        &character.voice.reference_asset_id,
    ] {
        if let Some(value) = value {
            ids.push(value.clone());
        }
    }
    ids.extend(character.clips.idle.iter().cloned());
    ids.extend(
        character
            .clips
            .actions
            .iter()
            .map(|action| action.asset_id.clone()),
    );
    for expression in &character.expressions {
        if let Some(value) = &expression.clip_asset_id {
            ids.push(value.clone());
        }
        if let Some(value) = &expression.voice_asset_id {
            ids.push(value.clone());
        }
    }
    ids
}

/// PCM WAV 的秒数（RIFF/WAVE + fmt/data；`wavSeconds`）。
pub fn wav_seconds(buffer: &[u8]) -> Option<f64> {
    if buffer.len() < 44
        || &buffer[0..4] != b"RIFF".as_slice()
        || &buffer[8..12] != b"WAVE".as_slice()
    {
        return None;
    }
    let mut at = 12usize;
    let mut byte_rate = 0u32;
    let mut data = 0u32;
    while at + 8 <= buffer.len() {
        let id = &buffer[at..at + 4];
        let size = u32::from_le_bytes(buffer[at + 4..at + 8].try_into().ok()?);
        if id == b"fmt ".as_slice() {
            if at + 10 > buffer.len() {
                return None;
            }
            let format = u16::from_le_bytes(buffer[at + 8..at + 10].try_into().ok()?);
            if format != 1 || at + 20 > buffer.len() {
                return None;
            }
            byte_rate = u32::from_le_bytes(buffer[at + 16..at + 20].try_into().ok()?);
        }
        if id == b"data".as_slice() {
            data = size.min((buffer.len() - at - 8) as u32);
            break;
        }
        at = at.checked_add(8 + size as usize + (size as usize % 2))?;
    }
    if byte_rate > 0 && data > 0 {
        Some(data as f64 / byte_rate as f64)
    } else {
        None
    }
}

/// 文件名主体：去扩展名、替换 Windows 不允许的字符、截断（TS 同款；`trim` = 去首尾空白）。
pub fn safe_stem(name: &str, max: usize, trim: bool) -> String {
    let stripped = EXTENSION.replace(name, "");
    let replaced = BAD_FILE_CHARS.replace_all(&stripped, "_");
    let value = if trim {
        replaced.trim()
    } else {
        replaced.as_ref()
    };
    if value.is_empty() {
        "media".to_string()
    } else {
        value.chars().take(max).collect()
    }
}

/// 一行命令里的角色 id 校验。
pub fn require_character_id(value: &str) -> Result<(), StoreError> {
    if CHARACTER_ID.is_match(value) {
        Ok(())
    } else {
        Err(invalid("角色 id 不正确"))
    }
}

fn unreadable_name(file: &Path) -> String {
    format!(
        "{}.unreadable-{}",
        file.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("characters"),
        now_millis()
    )
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn validate_text(value: &str, min: usize, max: usize, field: &str) -> Result<(), StoreError> {
    let length = value.chars().count();
    if length < min || length > max {
        Err(invalid(format!("{field}需为 {min}–{max} 个字符")))
    } else {
        Ok(())
    }
}

fn require_uuid(value: &str, field: &str) -> Result<(), StoreError> {
    if is_uuid(value) {
        Ok(())
    } else {
        Err(invalid(format!("{field} 不是有效的 UUID")))
    }
}

fn invalid(message: impl Into<String>) -> StoreError {
    StoreError::new(CODE_INVALID_REQUEST, message.into())
}

fn invalid_media(message: impl Into<String>) -> StoreError {
    StoreError::new(CODE_INVALID_MEDIA, message.into())
}

fn io_error(error: std::io::Error) -> StoreError {
    StoreError::new(CODE_IO_ERROR, format!("角色文件读写失败：{error}"))
}

/// 生成/模型相关命令的明确拒绝文案（Node 侧车与 P7 接线）。
pub const MSG_REMOTE_UNAVAILABLE: &str =
    "这个功能由 Node 侧车（Pi/本地模型）执行，Rust 侧只保存数据；P7 接线后可用的按钮会出现在页面上";

/// 角色包解析错误码（package.rs 用）。
pub(crate) fn invalid_package(message: impl Into<String>) -> StoreError {
    StoreError::new(CODE_INVALID_PACKAGE, message.into())
}

/// 不可用错误码（package.rs / Application 用）。
pub(crate) fn unavailable(message: impl Into<String>) -> StoreError {
    StoreError::new(CODE_UNAVAILABLE, message.into())
}

// ---------------------------------------------------------------------------
// 命令参数（契约字段 camelCase；`character.*`）
// ---------------------------------------------------------------------------

/// `character.save`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterSaveArgs {
    /// 可编辑的角色。
    pub character: CharacterDraft,
}

/// `character.remove` / `character.activate` / `character.export`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterIdArgs {
    /// 角色 id。
    pub id: String,
}

/// `character.import`。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterImportArgs {
    /// 角色包路径（缺省 = 打开文件对话框）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<String>>,
}

/// `character.prefs`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterPrefsArgs {
    /// 角色 id。
    pub id: String,
    /// 只给出要改的键。
    pub prefs: CharacterPrefs,
}

/// `character.outfit.look`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterOutfitLookArgs {
    /// 角色 id。
    pub id: String,
    /// 装扮 id。
    pub outfit_id: String,
    /// 聊天形象（空 = 删除）。
    pub look: CharacterChatLook,
}

/// `character.voice.save`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterVoiceSaveArgs {
    /// 角色 id。
    pub id: String,
    /// WAV 的 base64。
    pub wav: String,
    /// 展示名。
    pub name: String,
    /// 用户确认（只接受 true）。
    pub consent: bool,
}

/// `character.image.use`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterImageUseArgs {
    /// 角色 id。
    pub id: String,
    /// 图片种类。
    pub kind: CharacterImageKind,
    /// 选中的图片。
    pub asset_id: String,
}

/// 生成图片种类（`characterImageKinds`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CharacterImageKind {
    /// 三视图。
    Turnaround,
    /// 立绘 / 默认装扮。
    Cover,
    /// 头像。
    Avatar,
    /// 新服装。
    Outfit,
}

impl CharacterImageKind {
    /// 小写名。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Turnaround => "turnaround",
            Self::Cover => "cover",
            Self::Avatar => "avatar",
            Self::Outfit => "outfit",
        }
    }
}

/// `character.draft`（需要 LLM，Rust 侧不执行）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterDraftArgs {
    /// 名字。
    pub name: String,
    /// 描述。
    pub description: String,
    /// 参考图。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_asset_id: Option<String>,
}

/// `character.appearance`（需要 LLM）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterAppearanceArgs {
    /// 名字。
    pub name: String,
    /// 简介。
    pub intro: String,
    /// 设定。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persona: Option<String>,
}

/// `character.image`（需要本地生图）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterImageArgs {
    /// 角色 id。
    pub id: String,
    /// 图片种类。
    pub kind: CharacterImageKind,
    /// 外观描述。
    pub appearance: String,
    /// 模型覆盖。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// 动漫风格。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anime: Option<bool>,
    /// 衣服参考图（outfit）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_asset_id: Option<String>,
}

/// 视频用途（`characterGenerationPurposes`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CharacterGenerationPurpose {
    /// 待机。
    Idle,
    /// 动作。
    Action,
    /// 表情。
    Expression,
    /// 日常。
    Daily,
}

/// `character.generation`（需要 AI 创作）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterGenerationArgs {
    /// 角色 id。
    pub id: String,
    /// 用途。
    pub purpose: CharacterGenerationPurpose,
    /// 表情。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mood: Option<CharacterMood>,
    /// 提示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// `character.ensureDefaults`（Rust 侧维护命令：给旧角色补默认装扮）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterEnsureDefaultsArgs {}

/// 标准 base64 解码（`Buffer.from(text, 'base64')` 的宽松等价：忽略空白，遇到非法字符停止）。
pub fn decode_base64(text: &str) -> Option<Vec<u8>> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut values: Vec<u8> = Vec::with_capacity(text.len() * 3 / 4 + 3);
    let mut buffer = 0u32;
    let mut bits = 0u8;
    for byte in text.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if byte == b'=' {
            break;
        }
        let Some(index) = ALPHABET.iter().position(|value| *value == byte) else {
            return None;
        };
        buffer = (buffer << 6) | index as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            values.push(((buffer >> bits) & 0xFF) as u8);
        }
    }
    Some(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "p6-characters-unit-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn wav(seconds: f64) -> Vec<u8> {
        let data_len = (seconds * 32_000.0) as u32;
        let mut bytes = Vec::new();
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

    #[test]
    fn wav_seconds_matches_ts() {
        assert!((wav_seconds(&wav(6.0)).unwrap() - 6.0).abs() < 0.0001);
        assert!(wav_seconds(b"not a wav").is_none());
        assert!(wav_seconds(&[]).is_none());
        // 浮点格式（非 PCM）不被接受。
        let mut float = wav(1.0);
        float[20] = 3;
        assert!(wav_seconds(&float).is_none());
        // 截断的 data 按实际长度算。
        let mut short = wav(2.0);
        short.truncate(44 + 32_000);
        assert!((wav_seconds(&short).unwrap() - 1.0).abs() < 0.0001);
    }

    #[test]
    fn safe_filename_matches_ts() {
        assert_eq!(safe_stem("小满.wav", 50, false), "小满");
        assert_eq!(safe_stem("a:b*c?.wav", 50, false), "a_b_c_");
        assert_eq!(safe_stem(" 小满 ", 50, true), "小满");
        assert_eq!(safe_stem(" 小满 ", 50, false), " 小满 ");
        assert_eq!(safe_stem("", 80, true), "media");
        assert_eq!(safe_stem("一二三四五", 3, true), "一二三");
        // 扩展名大小写不敏感。
        assert_eq!(safe_stem("小满.WAV", 50, false), "小满");
    }

    #[test]
    fn base64_decode_is_lenient_like_buffer() {
        assert_eq!(decode_base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(decode_base64("aGVs\nbG8=").unwrap(), b"hello");
        assert_eq!(decode_base64("").unwrap(), Vec::<u8>::new());
        assert!(decode_base64("!!!!").is_none());
        assert!(
            decode_base64("a").is_some(),
            "不足 4 位也按 Buffer 的宽松行为解码"
        );
    }

    #[test]
    fn asset_ids_follow_ts_order() {
        let value = json!({
            "id": "char-11111111-1111-4111-8111-111111111111",
            "name": "小满",
            "createdAt": "2026-11-28T10:00:00.000Z",
            "source": {"imageAssetId": "aaaaaaaa-bbbb-4ccc-8ddd-000000000001", "description": ""},
            "portraitAssetId": "aaaaaaaa-bbbb-4ccc-8ddd-000000000002",
            "avatarAssetId": "aaaaaaaa-bbbb-4ccc-8ddd-000000000003",
            "turnaroundAssetId": "aaaaaaaa-bbbb-4ccc-8ddd-000000000004",
            "clips": {
                "idle": ["aaaaaaaa-bbbb-4ccc-8ddd-000000000005"],
                "actions": [{"assetId": "aaaaaaaa-bbbb-4ccc-8ddd-000000000006", "label": "招手"}]
            },
            "expressions": [{"mood": "happy", "clipAssetId": "aaaaaaaa-bbbb-4ccc-8ddd-000000000007", "voiceAssetId": "aaaaaaaa-bbbb-4ccc-8ddd-000000000008"}],
            "voice": {"referenceAssetId": "aaaaaaaa-bbbb-4ccc-8ddd-000000000009"}
        });
        let mut character = Character::from_value(&value).unwrap();
        character.normalize();
        let ids = character_asset_ids(&character);
        assert_eq!(
            ids,
            vec![
                "aaaaaaaa-bbbb-4ccc-8ddd-000000000001",
                "aaaaaaaa-bbbb-4ccc-8ddd-000000000002",
                "aaaaaaaa-bbbb-4ccc-8ddd-000000000003",
                "aaaaaaaa-bbbb-4ccc-8ddd-000000000004",
                "aaaaaaaa-bbbb-4ccc-8ddd-000000000009",
                "aaaaaaaa-bbbb-4ccc-8ddd-000000000005",
                "aaaaaaaa-bbbb-4ccc-8ddd-000000000006",
                "aaaaaaaa-bbbb-4ccc-8ddd-000000000007",
                "aaaaaaaa-bbbb-4ccc-8ddd-000000000008",
            ]
        );
    }

    #[test]
    fn file_schema_is_strict_and_bounded() {
        let root = temp_dir("file");
        let library = CharacterLibrary::new(&root);
        let mut data = CharacterFile::blank();
        assert!(library.write(&data).is_ok());
        assert!(library.load().is_ok());
        // 未知字段拒绝。
        let mut value = serde_json::to_value(&data).unwrap();
        value["unknown"] = json!(1);
        assert!(CharacterFile::from_value(&value).is_err());
        value.as_object_mut().unwrap().remove("unknown");
        // 装扮形象最多 12 个。
        data.outfit_looks.insert(
            "shirt-v1".into(),
            CharacterChatLook {
                idle: (0..13)
                    .map(|index| format!("aaaaaaaa-bbbb-4ccc-8ddd-{index:012}"))
                    .collect(),
            },
        );
        assert!(data.validate().is_err());
        data.outfit_looks.clear();
        // 角色上限 100。
        data.characters = Vec::new();
        for index in 0..101 {
            data.characters.push(Character {
                id: format!("char-aaaaaaaa-bbbb-4ccc-8ddd-{index:012}"),
                name: format!("角色{index}"),
                created_at: now_iso(),
                source: CharacterSource::default(),
                card: CharacterCard::default(),
                portrait_asset_id: None,
                avatar_asset_id: None,
                clips: CharacterClips::default(),
                expressions: Vec::new(),
                voice: CharacterVoice::default(),
                disclaimer_accepted: false,
                status: None,
                sources: None,
                turnaround_asset_id: None,
            });
        }
        assert!(data.validate().is_err());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn v1_migration_and_active_fallback() {
        let root = temp_dir("v1");
        let library = CharacterLibrary::new(&root);
        let id = "char-bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
        fs::write(
            root.join(CHARACTERS_V1),
            json!({
                "version": 1,
                "active": "char-cccccccc-cccc-4ccc-8ccc-cccccccccccc",
                "characters": [{
                    "id": id,
                    "name": "小满",
                    "createdAt": "2026-11-01T10:00:00.000Z",
                    "source": {"description": ""},
                    "card": {"persona": "", "greeting": "", "examples": []},
                    "clips": {"idle": [], "actions": []},
                    "expressions": [],
                    "voice": {},
                    "disclaimerAccepted": true
                }]
            })
            .to_string(),
        )
        .unwrap();
        let data = library.load().unwrap();
        assert_eq!(data.version, 2);
        assert_eq!(data.characters.len(), 1);
        assert_eq!(
            data.active, BUILTIN_CHARACTER,
            "active 指向不存在的角色时回退到图零零"
        );
        assert_eq!(data.migrated_from.as_ref().unwrap().version, 1);
        assert!(root.join(CHARACTERS_BACKUP).join("README.txt").exists());
        assert!(root
            .join(CHARACTERS_BACKUP)
            .join("0-characters.json")
            .exists());
        assert!(root.join(CHARACTERS_V1).exists(), "v1 文件保持不动");
        // 第一个 v2 文件写出后再次读取不重复迁移。
        let again = library.load().unwrap();
        assert_eq!(again.characters.len(), 1);
        assert_eq!(again.migrated_from.as_ref().unwrap().at.len(), 24);
        let _ = fs::remove_dir_all(root);
    }
}

