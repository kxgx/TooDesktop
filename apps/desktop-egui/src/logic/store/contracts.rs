//! 核心 Store 的持久化契约（P2 子集）。
//!
//! 规范来源（逐项对照）：
//! - `packages/contracts/index.ts:94-120`：`Settings` / `DesktopState` / 播放列表 / 装扮。
//! - `packages/contracts/index.ts:216`：`Snapshot`（P2 只实现桌面/素材/草稿/发布/设置子集）。
//! - `packages/contracts/index.ts:230-301`：命令子集（见 `logic::desktop::Command`）。
//! - `packages/core/store.ts:52-70`：`desktopState()` 默认值与 `saveDesktopState` 约束。
//!
//! 与 zod 的对应关系：
//! - `.strict()` → `#[serde(deny_unknown_fields)]`；缺失可选字段用 `#[serde(default)]`
//!   （对应 zod `.default(...)`）。
//! - `.trim()` → 写入前用 [`DesktopState::normalize`] / 命令层 `trim` 归一化（zod 的 transform）。
//! - `.uuid()` 用 [`is_uuid`] 实现（zod v4 的 RFC 9562 语义，含全 0 / 全 f 特例）。
//! - 时间戳 [`now_iso`] 固定输出 `YYYY-MM-DDTHH:MM:SS.sssZ`（同 `new Date().toISOString()`）。
//!
//! **P2 边界**：`draftSchema` / `eventSpecSchema` 的完整校验（动作几何、鼠标轨迹、窗口时序）
//! 属 P5；这里只做结构化校验（顶层字段、时间线、动作 ID/素材引用），细节见
//! [`validate_draft_spec`] / [`validate_event_spec`] 的文档。

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use super::StoreError;

/// 与 zod `CODE_INVALID_REQUEST` 对齐：命令结构不合法时应用层返回 `invalid_request`。
pub const CODE_INVALID_REQUEST: &str = "invalid_request";
/// 默认装扮（`desktopStateSchema.selectedOutfitId` 的默认值）。
pub const DEFAULT_OUTFIT_ID: &str = "shirt-v1";
/// 默认角色（`customOutfits[].characterId` 的默认值）。
pub const DEFAULT_CHARACTER_ID: &str = "tuling";
/// 播放列表最多个数（`desktopProfileSchema`）。
pub const MAX_PLAYLISTS: usize = 30;
/// 单个播放列表最多个条目。
pub const MAX_PLAYLIST_ITEMS: usize = 200;
/// 收藏装扮上限。
pub const MAX_FAVORITE_OUTFITS: usize = 2000;
/// 自己添加的装扮上限。
pub const MAX_CUSTOM_OUTFITS: usize = 200;
/// 装扮归属记录上限。
pub const MAX_OUTFIT_ASSIGNMENTS: usize = 2000;
/// 图零零日常素材上限。
pub const MAX_CHARACTER_ASSETS: usize = 1000;

// ---------------------------------------------------------------------------
// UUID / 时间戳 / 文本（与 zod / JS 的语义逐条对齐）
// ---------------------------------------------------------------------------

/// `z.string().uuid()`（zod v4）判等实现。
///
/// zod v4 的正则：`8-4-4-4-12` 十六进制，版本位 `[1-8]`、变体位 `[89ab]`；
/// 另有 `00000000-0000-0000-0000-000000000000` 与全 `f` 两个特例。
pub fn is_uuid(value: &str) -> bool {
    if value.eq_ignore_ascii_case("00000000-0000-0000-0000-000000000000")
        || value.eq_ignore_ascii_case("ffffffff-ffff-ffff-ffff-ffffffffffff")
    {
        return true;
    }
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        match index {
            8 | 13 | 18 | 23 => {
                if *byte != b'-' {
                    return false;
                }
            }
            14 => {
                if !(b'1'..=b'8').contains(byte) {
                    return false;
                }
            }
            19 => {
                if !matches!(byte.to_ascii_lowercase(), b'8' | b'9' | b'a' | b'b') {
                    return false;
                }
            }
            _ => {
                if !byte.is_ascii_hexdigit() {
                    return false;
                }
            }
        }
    }
    true
}

/// 随机 v4 UUID（`crypto.randomUUID()` 等价）。
pub fn new_uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// `new Date().toISOString()` 等价：`YYYY-MM-DDTHH:MM:SS.sssZ`（UTC、固定毫秒）。
pub fn now_iso() -> String {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = duration.as_secs() as i64;
    let millis = duration.subsec_millis();
    let (year, month, day, hour, minute, second) = civil_from_unix(seconds);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

/// Unix 秒 → UTC 公历日期（Howard Hinnant 的 `civil_from_days` 算法）。
fn civil_from_unix(seconds: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    (
        year,
        month as u32,
        day as u32,
        (rest / 3_600) as u32,
        ((rest % 3_600) / 60) as u32,
        (rest % 60) as u32,
    )
}

/// zod `.trim()`：去掉首尾 Unicode 空白。
pub fn trim(value: &str) -> &str {
    value.trim()
}

fn invalid(detail: impl Into<String>) -> StoreError {
    StoreError::new(
        CODE_INVALID_REQUEST,
        format!("请求参数不正确：{}", detail.into()),
    )
}

fn require_uuid(value: &str, field: &str) -> Result<(), StoreError> {
    if is_uuid(value) {
        Ok(())
    } else {
        Err(invalid(format!("{field} 不是有效的 UUID")))
    }
}

fn require_text(value: &str, field: &str, min: usize, max: usize) -> Result<(), StoreError> {
    let len = value.chars().count();
    if len < min || len > max {
        Err(invalid(format!("{field} 长度需在 {min}–{max} 之间")))
    } else {
        Ok(())
    }
}

fn require_trimmed_text(value: &str, field: &str, max: usize) -> Result<(), StoreError> {
    let trimmed = trim(value);
    if trimmed.is_empty() || trimmed.chars().count() > max {
        Err(invalid(format!("{field} 需为 1–{max} 个字符")))
    } else {
        Ok(())
    }
}

fn require_number_range(value: f64, min: f64, max: f64, field: &str) -> Result<(), StoreError> {
    if value.is_finite() && value >= min && value <= max {
        Ok(())
    } else {
        Err(invalid(format!("{field} 需在 {min}–{max} 之间")))
    }
}

// ---------------------------------------------------------------------------
// Settings（`settingsSchema`，contracts/index.ts:94-105）
// ---------------------------------------------------------------------------

/// 壁纸排布（`wallpaperLayoutSchema`：single / duplicate / span / per-display）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WallpaperLayout {
    /// 单屏。
    Single,
    /// 所有屏幕复制同一张。
    Duplicate,
    /// 跨屏铺开。
    Span,
    /// 每屏独立。
    PerDisplay,
}

impl WallpaperLayout {
    /// 小写/短横线 id。
    pub const fn as_str(self) -> &'static str {
        match self {
            WallpaperLayout::Single => "single",
            WallpaperLayout::Duplicate => "duplicate",
            WallpaperLayout::Span => "span",
            WallpaperLayout::PerDisplay => "per-display",
        }
    }
}

/// 壁纸适配（`wallpaperFitSchema`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WallpaperFit {
    /// 填满并裁切。
    Cover,
    /// 完整显示。
    Contain,
    /// 拉伸。
    Stretch,
    /// 原始像素居中。
    Center,
}

/// 单屏壁纸分配（`wallpaperAssignmentSchema`，strict）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WallpaperAssignment {
    /// 显示器 id。
    pub display_id: String,
    /// 素材 id（uuid）。
    pub asset_id: String,
}

/// 壁纸设置（`settingsSchema`，strict；默认值与 `defaultSettings` 一致）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    /// 当前壁纸素材（uuid 或 null）。
    pub wallpaper_id: Option<String>,
    /// 排布（缺失时默认 single）。
    #[serde(default = "default_layout")]
    pub wallpaper_layout: WallpaperLayout,
    /// 适配（缺失时默认 cover）。
    #[serde(default = "default_fit")]
    pub wallpaper_fit: WallpaperFit,
    /// 目标显示器 id（可空）。
    #[serde(default)]
    pub wallpaper_display_id: Option<String>,
    /// 每屏素材分配。
    #[serde(default)]
    pub wallpaper_assignments: Vec<WallpaperAssignment>,
    /// 暂停自动轮播。
    pub paused: bool,
    /// 音量 0-100。
    pub volume: i64,
    /// 轮播素材（最多 100）。
    pub rotation_ids: Vec<String>,
    /// 轮播间隔（分钟，0-1440）。
    ///
    /// 整数值按 `0` 而不是 `0.0` 写出（与 `JSON.stringify` 的数字格式一致）。
    #[serde(serialize_with = "serialize_js_number")]
    pub rotation_minutes: f64,
    /// 减少动态效果。
    pub reduce_motion: bool,
}

fn default_layout() -> WallpaperLayout {
    WallpaperLayout::Single
}

fn default_fit() -> WallpaperFit {
    WallpaperFit::Cover
}

/// `JSON.stringify` 的数字格式：有限整数写 `0`/`5`，其它写小数（`0.5`）。
///
/// 仅用于 `rotationMinutes`（zod `.number()` 接受两种写法；写成整数更贴近 TS 落盘）。
fn serialize_js_number<S>(value: &f64, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    if value.is_finite() && value.fract() == 0.0 && *value >= -9e15 && *value <= 9e15 {
        serializer.serialize_i64(*value as i64)
    } else {
        serializer.serialize_f64(*value)
    }
}

impl Default for Settings {
    /// `defaultSettings`（contracts/index.ts:118）。
    fn default() -> Self {
        Self {
            wallpaper_id: None,
            wallpaper_layout: WallpaperLayout::Single,
            wallpaper_fit: WallpaperFit::Cover,
            wallpaper_display_id: None,
            wallpaper_assignments: Vec::new(),
            paused: false,
            volume: 0,
            rotation_ids: Vec::new(),
            rotation_minutes: 0.0,
            reduce_motion: false,
        }
    }
}

impl Settings {
    /// 全部被引用的素材 id（`saveSettings` 的预检顺序同 `store.ts:49`）。
    pub fn asset_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        ids.extend(self.rotation_ids.iter().cloned());
        ids.extend(
            self.wallpaper_assignments
                .iter()
                .map(|item| item.asset_id.clone()),
        );
        if let Some(id) = &self.wallpaper_id {
            ids.push(id.clone());
        }
        ids
    }

    /// 逐项校验（对应 `settingsSchema.parse` 的数值/长度/ID 约束）。
    pub fn validate(&self) -> Result<(), StoreError> {
        if let Some(id) = &self.wallpaper_id {
            require_uuid(id, "wallpaperId")?;
        }
        if let Some(id) = &self.wallpaper_display_id {
            require_text(id, "wallpaperDisplayId", 1, 100)?;
        }
        if self.wallpaper_assignments.len() > 32 {
            return Err(invalid("wallpaperAssignments 最多 32 项"));
        }
        for assignment in &self.wallpaper_assignments {
            require_text(&assignment.display_id, "displayId", 1, 100)?;
            require_uuid(&assignment.asset_id, "assetId")?;
        }
        if !(0..=100).contains(&self.volume) {
            return Err(invalid("volume 需在 0–100 之间"));
        }
        if self.rotation_ids.len() > 100 {
            return Err(invalid("rotationIds 最多 100 项"));
        }
        for id in &self.rotation_ids {
            require_uuid(id, "rotationIds")?;
        }
        require_number_range(self.rotation_minutes, 0.0, 1440.0, "rotationMinutes")?;
        Ok(())
    }

    /// 应用 `desktop.settings` / `wallpaper.settings` 的 patch（字段缺省 = 不改）。
    pub fn apply_patch(&mut self, patch: &SettingsPatch) {
        if let Some(value) = patch.wallpaper_layout {
            self.wallpaper_layout = value;
        }
        if let Some(value) = patch.wallpaper_fit {
            self.wallpaper_fit = value;
        }
        if let Some(value) = &patch.wallpaper_display_id {
            self.wallpaper_display_id = value.clone();
        }
        if let Some(value) = &patch.wallpaper_assignments {
            self.wallpaper_assignments = value.clone();
        }
        if let Some(value) = patch.paused {
            self.paused = value;
        }
        if let Some(value) = patch.volume {
            self.volume = value;
        }
        if let Some(value) = &patch.rotation_ids {
            self.rotation_ids = value.clone();
        }
        if let Some(value) = patch.rotation_minutes {
            self.rotation_minutes = value;
        }
        if let Some(value) = patch.reduce_motion {
            self.reduce_motion = value;
        }
    }
}

/// `settingsPatchSchema`（contracts/index.ts:217-227）：全部字段可选、strict。
///
/// `wallpaperDisplayId` 允许显式 `null`（清空）与缺省（不改）两种情况，
/// 因此用 `Option<Option<String>>` + [`deserialize_double_option`] 区分。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsPatch {
    /// 排布。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallpaper_layout: Option<WallpaperLayout>,
    /// 适配。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallpaper_fit: Option<WallpaperFit>,
    /// 目标显示器（缺省不改，null 清空）。
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub wallpaper_display_id: Option<Option<String>>,
    /// 每屏分配。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallpaper_assignments: Option<Vec<WallpaperAssignment>>,
    /// 暂停。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
    /// 音量。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<i64>,
    /// 轮播素材。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_ids: Option<Vec<String>>,
    /// 轮播间隔（分钟）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_minutes: Option<f64>,
    /// 减少动态效果。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reduce_motion: Option<bool>,
}

fn deserialize_double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

// ---------------------------------------------------------------------------
// DesktopState（contracts/index.ts:107-117）
// ---------------------------------------------------------------------------

/// 桌面模式（`desktopModeSchema`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DesktopMode {
    /// 普通壁纸。
    Wallpaper,
    /// 图零零桌面。
    Tuling,
}

impl DesktopMode {
    /// 小写 id（= JSON 字面量）。
    pub const fn as_str(self) -> &'static str {
        match self {
            DesktopMode::Wallpaper => "wallpaper",
            DesktopMode::Tuling => "tuling",
        }
    }

    /// 另一套模式（互斥切换时停它的自动播放）。
    pub const fn other(self) -> DesktopMode {
        match self {
            DesktopMode::Wallpaper => DesktopMode::Tuling,
            DesktopMode::Tuling => DesktopMode::Wallpaper,
        }
    }
}

/// 列表条目种类（`desktopItemSchema.kind`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    /// 素材。
    Asset,
    /// 已发布演出。
    Event,
}

/// 桌面条目（`desktopItemSchema`，strict）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopItem {
    /// 种类。
    pub kind: ItemKind,
    /// 素材/演出 id（uuid）。
    pub id: String,
}

impl DesktopItem {
    /// 资产条目。
    pub fn asset(id: impl Into<String>) -> Self {
        Self {
            kind: ItemKind::Asset,
            id: id.into(),
        }
    }

    /// 同一条目（`sameItem`）。
    pub fn same(&self, other: &DesktopItem) -> bool {
        self.kind == other.kind && self.id == other.id
    }

    /// 校验（uuid）。
    pub fn validate(&self) -> Result<(), StoreError> {
        require_uuid(&self.id, "item.id")
    }
}

/// 播放顺序（`desktopPlaylistSchema.order`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaylistOrder {
    /// 顺序。
    Sequence,
    /// 随机。
    Shuffle,
}

/// 切换时机（`desktopPlaylistSchema.timing`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaylistTiming {
    /// 按视频时长。
    Duration,
    /// 按固定间隔。
    Interval,
}

/// 桌面播放列表（`desktopPlaylistSchema`，strict + 去重 refine）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopPlaylist {
    /// 列表 id（uuid）。
    pub id: String,
    /// 名称（trim 后 1-60 字）。
    pub name: String,
    /// 条目（最多 200，按 kind:id 去重）。
    pub items: Vec<DesktopItem>,
    /// 顺序/随机。
    pub order: PlaylistOrder,
    /// 间隔秒数（5-86400 整数）。
    pub interval_seconds: i64,
    /// 切换时机。
    pub timing: PlaylistTiming,
}

impl DesktopPlaylist {
    /// 校验（对应 `desktopPlaylistSchema.parse`）。
    pub fn validate(&self) -> Result<(), StoreError> {
        require_uuid(&self.id, "playlist.id")?;
        require_trimmed_text(&self.name, "playlist.name", 60)?;
        if self.items.len() > MAX_PLAYLIST_ITEMS {
            return Err(invalid("列表最多 200 项内容"));
        }
        let mut seen = std::collections::HashSet::new();
        for item in &self.items {
            item.validate()?;
            if !seen.insert((item.kind, item.id.as_str())) {
                return Err(invalid("列表不能重复添加同一内容"));
            }
        }
        if !(5..=86_400).contains(&self.interval_seconds) {
            return Err(invalid("intervalSeconds 需在 5–86400 之间"));
        }
        Ok(())
    }
}

/// 一套桌面（壁纸/图零零）的 profile（`desktopProfileSchema`，strict + refine）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopProfile {
    /// 本套设置。
    pub settings: Settings,
    /// 命名列表（1-30）。
    pub playlists: Vec<DesktopPlaylist>,
    /// 当前列表 id。
    pub selected_playlist_id: String,
    /// 当前内容。
    pub current: Option<DesktopItem>,
    /// 自动播放。
    pub auto_play: bool,
}

impl DesktopProfile {
    /// 校验 profile 与其中每个列表。
    pub fn validate(&self) -> Result<(), StoreError> {
        self.settings.validate()?;
        if self.playlists.is_empty() || self.playlists.len() > MAX_PLAYLISTS {
            return Err(invalid("播放列表数量需在 1–30 之间"));
        }
        let mut ids = std::collections::HashSet::new();
        for playlist in &self.playlists {
            playlist.validate()?;
            if !ids.insert(playlist.id.as_str()) {
                return Err(invalid("播放列表 id 重复"));
            }
        }
        require_uuid(&self.selected_playlist_id, "selectedPlaylistId")?;
        if !self
            .playlists
            .iter()
            .any(|playlist| playlist.id == self.selected_playlist_id)
        {
            return Err(invalid("播放列表不存在或重复"));
        }
        if let Some(current) = &self.current {
            current.validate()?;
        }
        Ok(())
    }

    /// 按 id 找列表。
    pub fn playlist(&self, id: &str) -> Option<&DesktopPlaylist> {
        self.playlists.iter().find(|playlist| playlist.id == id)
    }

    /// 按 id 找可变列表。
    pub fn playlist_mut(&mut self, id: &str) -> Option<&mut DesktopPlaylist> {
        self.playlists.iter_mut().find(|playlist| playlist.id == id)
    }
}

/// 悬浮球位置（`interactionPositionSchema`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InteractionPosition {
    /// 显示器 id。
    pub display_id: String,
    /// 归一化 x（0-1）。
    pub x: f64,
    /// 归一化 y（0-1）。
    pub y: f64,
}

/// 悬浮球状态（`interactionWidgetSchema`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InteractionWidget {
    /// 显示开关。
    pub enabled: bool,
    /// 位置（可空）。
    pub position: Option<InteractionPosition>,
}

impl Default for InteractionWidget {
    fn default() -> Self {
        Self {
            enabled: true,
            position: None,
        }
    }
}

/// 用户自己添加的装扮（`desktopStateSchema.customOutfits`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CustomOutfit {
    /// `custom-UUID 标识`。
    pub id: String,
    /// 名称（trim 后 1-30 字）。
    pub name: String,
    /// 展示图素材（uuid）。
    pub asset_id: String,
    /// 属于哪个角色（默认图零零）。
    #[serde(default = "default_character")]
    pub character_id: String,
}

fn default_character() -> String {
    DEFAULT_CHARACTER_ID.to_string()
}

/// 自定义装扮 id 规则：`/^custom-[a-f0-9-]{36}$/`（zod 未强制 UUID 布局）。
pub fn is_custom_outfit_id(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("custom-") else {
        return false;
    };
    rest.len() == 36
        && rest
            .bytes()
            .all(|byte| byte == b'-' || byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// 条目归属某套装扮（`desktopStateSchema.outfitAssignments`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OutfitAssignment {
    /// 内容。
    pub item: DesktopItem,
    /// 装扮 id（null = 未分配）。
    pub outfit_id: Option<String>,
}

/// 版本化桌面状态（`desktopStateSchema`，strict）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopState {
    /// 固定 1。
    pub version: u8,
    /// 目录版本（0/1）。
    #[serde(default)]
    pub catalog_version: u8,
    /// 活动模式。
    pub active_mode: Option<DesktopMode>,
    /// 悬浮球。
    #[serde(default)]
    pub interaction_widget: InteractionWidget,
    /// 收藏装扮。
    #[serde(default)]
    pub favorite_outfit_ids: Vec<String>,
    /// 自己添加的装扮。
    #[serde(default)]
    pub custom_outfits: Vec<CustomOutfit>,
    /// 浏览选中装扮。
    #[serde(default = "default_outfit")]
    pub selected_outfit_id: String,
    /// 内容归属。
    #[serde(default)]
    pub outfit_assignments: Vec<OutfitAssignment>,
    /// 属于图零零的素材。
    pub character_asset_ids: Vec<String>,
    /// 两套桌面。
    pub profiles: Profiles,
}

fn default_outfit() -> String {
    DEFAULT_OUTFIT_ID.to_string()
}

/// 两套桌面（strict `wallpaper` / `tuling`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profiles {
    /// 普通壁纸。
    pub wallpaper: DesktopProfile,
    /// 图零零桌面。
    pub tuling: DesktopProfile,
}

impl Profiles {
    /// 取一套。
    pub fn get(&self, mode: DesktopMode) -> &DesktopProfile {
        match mode {
            DesktopMode::Wallpaper => &self.wallpaper,
            DesktopMode::Tuling => &self.tuling,
        }
    }

    /// 取一套（可写）。
    pub fn get_mut(&mut self, mode: DesktopMode) -> &mut DesktopProfile {
        match mode {
            DesktopMode::Wallpaper => &mut self.wallpaper,
            DesktopMode::Tuling => &mut self.tuling,
        }
    }
}

impl DesktopState {
    /// 新建 profile（与 `Store.desktopState()` 默认值一致）。
    pub fn default_profile(
        settings: Settings,
        playlist_id: String,
        name: &str,
        items: Vec<DesktopItem>,
        timing: PlaylistTiming,
        interval_seconds: i64,
        auto_play: bool,
    ) -> DesktopProfile {
        DesktopProfile {
            settings,
            playlists: vec![DesktopPlaylist {
                id: playlist_id.clone(),
                name: name.to_string(),
                items,
                order: PlaylistOrder::Sequence,
                interval_seconds,
                timing,
            }],
            selected_playlist_id: playlist_id,
            current: None,
            auto_play,
        }
    }

    /// `Store.desktopState()` 在没有任何 `desktop-playback:v1` 时的默认状态
    ///（`store.ts:55-63`；内置演出目录在 P4/P6 接入，这里 `characterAssetIds` 为空）。
    pub fn default_for(settings: Settings, wallpaper_list: String, tuling_list: String) -> Self {
        let rotation_items = settings
            .rotation_ids
            .iter()
            .map(|id| DesktopItem::asset(id.clone()))
            .collect::<Vec<_>>();
        // `Math.max(5, rotationMinutes*60 || 300)`（store.ts:61）：0 分钟 → 300 秒。
        let interval = if settings.rotation_minutes > 0.0 {
            ((settings.rotation_minutes * 60.0).round() as i64).max(5)
        } else {
            300
        };
        let wallpaper_auto = settings.rotation_minutes > 0.0;
        let active_mode =
            if settings.wallpaper_id.is_some() || !settings.wallpaper_assignments.is_empty() {
                Some(DesktopMode::Wallpaper)
            } else {
                None
            };
        Self {
            version: 1,
            catalog_version: 0,
            active_mode,
            interaction_widget: InteractionWidget::default(),
            favorite_outfit_ids: Vec::new(),
            custom_outfits: Vec::new(),
            selected_outfit_id: DEFAULT_OUTFIT_ID.to_string(),
            outfit_assignments: Vec::new(),
            character_asset_ids: Vec::new(),
            profiles: Profiles {
                wallpaper: Self::default_profile(
                    settings.clone(),
                    wallpaper_list,
                    "我的壁纸",
                    rotation_items,
                    PlaylistTiming::Interval,
                    interval,
                    wallpaper_auto,
                ),
                tuling: Self::default_profile(
                    Settings::default(),
                    tuling_list,
                    "衬衣 · 日常",
                    Vec::new(),
                    PlaylistTiming::Duration,
                    300,
                    false,
                ),
            },
        }
    }

    /// zod `.trim()` 归一化：播放列表名、自定义装扮名。
    pub fn normalize(&mut self) {
        for profile in [&mut self.profiles.wallpaper, &mut self.profiles.tuling] {
            for playlist in &mut profile.playlists {
                playlist.name = trim(&playlist.name).to_string();
            }
        }
        for outfit in &mut self.custom_outfits {
            outfit.name = trim(&outfit.name).to_string();
        }
    }

    /// 校验（`desktopStateSchema.parse` 的结构 + refine）。
    pub fn validate(&self) -> Result<(), StoreError> {
        if self.version != 1 {
            return Err(invalid("version 必须为 1"));
        }
        if self.catalog_version > 1 {
            return Err(invalid("catalogVersion 需为 0 或 1"));
        }
        if self.favorite_outfit_ids.len() > MAX_FAVORITE_OUTFITS {
            return Err(invalid("收藏装扮最多 2000 套"));
        }
        for id in &self.favorite_outfit_ids {
            require_text(id, "favoriteOutfitIds", 1, 80)?;
        }
        if self.custom_outfits.len() > MAX_CUSTOM_OUTFITS {
            return Err(invalid("自己添加的装扮最多 200 套"));
        }
        for outfit in &self.custom_outfits {
            if !is_custom_outfit_id(&outfit.id) {
                return Err(invalid("customOutfits.id 需为 custom-UUID 标识"));
            }
            require_trimmed_text(&outfit.name, "customOutfits.name", 30)?;
            require_uuid(&outfit.asset_id, "customOutfits.assetId")?;
            require_text(&outfit.character_id, "customOutfits.characterId", 0, 60)?;
        }
        require_text(&self.selected_outfit_id, "selectedOutfitId", 1, 80)?;
        if self.outfit_assignments.len() > MAX_OUTFIT_ASSIGNMENTS {
            return Err(invalid("装扮归属最多 2000 条"));
        }
        for assignment in &self.outfit_assignments {
            assignment.item.validate()?;
            if let Some(outfit) = &assignment.outfit_id {
                require_text(outfit, "outfitAssignments.outfitId", 1, 80)?;
            }
        }
        if self.character_asset_ids.len() > MAX_CHARACTER_ASSETS {
            return Err(invalid("图零零素材最多 1000 个"));
        }
        for id in &self.character_asset_ids {
            require_uuid(id, "characterAssetIds")?;
        }
        let position = &self.interaction_widget;
        if let Some(position) = &position.position {
            require_text(&position.display_id, "position.displayId", 1, 100)?;
            require_number_range(position.x, 0.0, 1.0, "position.x")?;
            require_number_range(position.y, 0.0, 1.0, "position.y")?;
        }
        self.profiles.wallpaper.validate()?;
        self.profiles.tuling.validate()?;
        Ok(())
    }

    /// 普通壁纸列表不能包含互动演出（`store.ts:67`）。
    pub fn wallpaper_playlists_are_items_only(&self) -> bool {
        self.profiles.wallpaper.playlists.iter().all(|playlist| {
            playlist
                .items
                .iter()
                .all(|item| item.kind == ItemKind::Asset)
        })
    }
}

// ---------------------------------------------------------------------------
// 素材 / 草稿 / 发布 / 快照（只读视图）
// ---------------------------------------------------------------------------

/// 素材删除前的影响面（`store.ts:79-87`，`assets.usage` 命令）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetUsage {
    /// 用到它的已发布演出名（去重）。
    pub events: Vec<String>,
    /// 用到它的草稿名（去重）。
    pub drafts: Vec<String>,
    /// 普通壁纸列表/当前内容引用。
    pub wallpaper: bool,
    /// 图零零列表/当前内容/日常素材引用。
    pub tuling: bool,
    /// 是否正在桌面播放。
    pub playing: bool,
}

/// 草稿记录（`DraftRecord`；spec 原样保留以便回写/旧版读取）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftRecord {
    /// 草稿（EventDraft JSON）。
    pub spec: Value,
    /// 更新时间（ISO-8601）。
    pub updated_at: String,
}

/// 发布版本（`PublishedEvent`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishedEvent {
    /// 版本行的 id。
    pub revision_id: String,
    /// 版本号（1 起）。
    pub revision: i64,
    /// 发布（EventDraft JSON）。
    pub spec: Value,
    /// 发布时间（ISO-8601）。
    pub published_at: String,
}

/// 快照（`Snapshot` 的 P2 子集：桌面/素材/草稿/发布/设置）。
///
/// 完整 `Snapshot` 里的 `displays` / `event` / `health` / 生成任务等由 P3/P4 的服务补齐。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// 清洗并持久化后的桌面状态。
    pub desktop: DesktopState,
    /// 素材（完整 JSON 原样）。
    pub assets: Vec<Value>,
    /// 草稿。
    pub drafts: Vec<DraftRecord>,
    /// 已发布版本。
    pub published: Vec<PublishedEvent>,
    /// 旧 `meta.settings`（与 `desktop.profiles.wallpaper.settings` 相同）。
    pub settings: Settings,
}

// ---------------------------------------------------------------------------
// EventDraft / 素材 JSON 的只读助手
// ---------------------------------------------------------------------------

/// 素材 JSON 的 id。
pub fn asset_id(asset: &Value) -> Option<&str> {
    asset.get("id").and_then(Value::as_str)
}

/// 素材 JSON 的 kind（image/video/audio）。
pub fn asset_kind(asset: &Value) -> Option<&str> {
    asset.get("kind").and_then(Value::as_str)
}

/// 素材 JSON 的 name。
pub fn asset_name(asset: &Value) -> Option<&str> {
    asset.get("name").and_then(Value::as_str)
}

/// 素材 JSON 的 source（import/sample/generated）。
pub fn asset_source(asset: &Value) -> Option<&str> {
    asset.get("source").and_then(Value::as_str)
}

/// 素材 JSON 的 durationMs（视频/音频）。
pub fn asset_duration_ms(asset: &Value) -> Option<f64> {
    asset.get("durationMs").and_then(Value::as_f64)
}

/// `videoClips(spec)`（`packages/events/video.ts:4-6`）：优先 `videoClips`（按 atMs 稳定排序），
/// 否则旧版单 `assetId`。
pub fn video_clips(spec: &Value) -> Vec<Value> {
    if let Some(clips) = spec.get("videoClips").and_then(Value::as_array) {
        let mut indexed = clips.iter().cloned().enumerate().collect::<Vec<_>>();
        indexed.sort_by(|(left_index, left), (right_index, right)| {
            let left_at = number(left.get("atMs")).unwrap_or(0.0);
            let right_at = number(right.get("atMs")).unwrap_or(0.0);
            left_at
                .partial_cmp(&right_at)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(left_index.cmp(right_index))
        });
        return indexed.into_iter().map(|(_, clip)| clip).collect();
    }
    let Some(asset_id) = spec.get("assetId").and_then(Value::as_str) else {
        return Vec::new();
    };
    let id = spec.get("id").cloned().unwrap_or(Value::Null);
    serde_json::json!([{
        "id": id,
        "assetId": asset_id,
        "atMs": 0,
        "inMs": 0,
        "durationMs": spec.get("durationMs").cloned().unwrap_or(Value::from(0)),
    }])
    .as_array()
    .cloned()
    .unwrap_or_default()
}

fn number(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64)
}

fn integer(value: Option<&Value>) -> Option<i64> {
    value.and_then(Value::as_i64)
}

/// `videoAssetIds(spec)`：按 `videoClips` 顺序去重。
pub fn video_asset_ids(spec: &Value) -> Vec<String> {
    let mut ids = Vec::new();
    for clip in video_clips(spec) {
        if let Some(id) = clip.get("assetId").and_then(Value::as_str) {
            if !ids.iter().any(|existing| existing == id) {
                ids.push(id.to_string());
            }
        }
    }
    ids
}

/// 演出名（`store.ts:81` 的 `name() || '未命名演出'`）。
pub fn spec_name(spec: &Value) -> String {
    spec.get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .unwrap_or("未命名演出")
        .to_string()
}

/// 演出 id。
pub fn spec_id(spec: &Value) -> Option<&str> {
    spec.get("id").and_then(Value::as_str)
}

const DRAFT_KEYS: &[&str] = &[
    "id",
    "name",
    "assetId",
    "videoClips",
    "videoEditing",
    "actionLinks",
    "durationMs",
    "actions",
    "tracks",
    "fit",
    "muted",
];

const CLIP_KEYS: &[&str] = &["id", "assetId", "atMs", "inMs", "durationMs"];
const EDITING_KEYS: &[&str] = &["autoJoin", "tailMs", "gapFill"];
const LINK_KEYS: &[&str] = &["actionId", "clipId", "sourceMs"];
const TRACK_KEYS: &[&str] = &["id", "group", "name", "locked"];

const ACTION_KINDS: &[&str] = &[
    "hide-icons",
    "show-icons",
    "show-desktop",
    "restore-windows",
    "icons-fall",
    "force-field",
    "window-open",
    "window-close",
    "window-move",
    "window-minimize",
    "window-maximize",
    "window-restore",
    "mouse-sequence",
];

const TRACK_GROUPS: &[&str] = &["windows", "this-pc", "icons", "animation", "mouse", "field"];

fn check_keys(object: &Map<String, Value>, allowed: &[&str], what: &str) -> Result<(), StoreError> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(invalid(format!("{what} 包含未知字段 {key}")));
        }
    }
    Ok(())
}

fn as_object<'a>(value: &'a Value, what: &str) -> Result<&'a Map<String, Value>, StoreError> {
    value
        .as_object()
        .ok_or_else(|| invalid(format!("{what} 需为对象")))
}

/// `draftSchema` 的结构化校验（P2 子集）。
///
/// 覆盖：顶层字段白名单、id/uuid、name 长度、assetId、durationMs、actions/tracks/
/// videoClips/actionLinks/videoEditing 的类型与数量、片段与动作 ID 去重。
/// **不覆盖**：每个 action 的几何约束（fall/force-field/window/mouse 子 schema）与
/// 窗口/鼠标时序 refine —— 属 P5（见 `docs/p2-store-report.md` 遗留项）。
pub fn validate_draft_spec(spec: &Value) -> Result<(), StoreError> {
    let object = as_object(spec, "草稿")?;
    check_keys(object, DRAFT_KEYS, "草稿")?;
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("草稿缺少 id"))?;
    require_uuid(id, "草稿 id")?;
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("草稿缺少 name"))?;
    if trim(name).chars().count() > 120 {
        return Err(invalid("name 最多 120 字"));
    }
    if !object.contains_key("assetId") {
        return Err(invalid("草稿缺少 assetId"));
    }
    if let Some(asset_id) = object.get("assetId").and_then(Value::as_str) {
        require_uuid(asset_id, "草稿 assetId")?;
    } else if !object.get("assetId").is_some_and(Value::is_null) {
        return Err(invalid("草稿 assetId 需为 UUID 或 null"));
    }
    let duration = integer(object.get("durationMs")).filter(|duration| *duration >= 500);
    if duration.is_none() {
        return Err(invalid("durationMs 需为不小于 500 的整数"));
    }
    let actions = object
        .get("actions")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("草稿缺少 actions"))?;
    if actions.len() > 64 {
        return Err(invalid("actions 最多 64 个"));
    }
    let mut action_ids = std::collections::HashSet::new();
    for action in actions {
        let action = as_object(action, "动作")?;
        let action_id = action
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("动作缺少 id"))?;
        require_uuid(action_id, "动作 id")?;
        if !action_ids.insert(action_id.to_string()) {
            return Err(invalid("动作 ID 重复"));
        }
        let kind = action
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("动作缺少 kind"))?;
        if !ACTION_KINDS.contains(&kind) {
            return Err(invalid(format!("未知动作类型 {kind}")));
        }
        if !integer(action.get("atMs")).is_some_and(|at| at >= 0) {
            return Err(invalid("动作 atMs 需为非负整数"));
        }
        if let Some(track) = action.get("trackId") {
            let track = track
                .as_str()
                .ok_or_else(|| invalid("动作 trackId 需为字符串"))?;
            require_text(track, "动作 trackId", 1, 80)?;
        }
        if matches!(
            kind,
            "icons-fall"
                | "force-field"
                | "window-open"
                | "window-close"
                | "window-move"
                | "window-minimize"
                | "window-maximize"
                | "window-restore"
                | "mouse-sequence"
        ) {
            let duration =
                integer(action.get("durationMs")).ok_or_else(|| invalid("动作缺少 durationMs"))?;
            let min = 200;
            let max = if kind == "force-field" || kind == "mouse-sequence" {
                i64::MAX
            } else {
                10_000
            };
            if duration < min || duration > max {
                return Err(invalid("动作 durationMs 超出允许范围"));
            }
        }
    }
    if let Some(clips) = object.get("videoClips") {
        let clips = clips
            .as_array()
            .ok_or_else(|| invalid("videoClips 需为数组"))?;
        if clips.len() > 32 {
            return Err(invalid("videoClips 最多 32 个"));
        }
        let mut clip_ids = std::collections::HashSet::new();
        for clip in clips {
            let clip = as_object(clip, "视频片段")?;
            check_keys(clip, CLIP_KEYS, "视频片段")?;
            let clip_id = clip
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("视频片段缺少 id"))?;
            require_uuid(clip_id, "视频片段 id")?;
            if !clip_ids.insert(clip_id.to_string()) {
                return Err(invalid("视频片段 ID 重复"));
            }
            let asset_id = clip
                .get("assetId")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("视频片段缺少 assetId"))?;
            require_uuid(asset_id, "视频片段 assetId")?;
            if !integer(clip.get("atMs")).is_some_and(|at| at >= 0)
                || !integer(clip.get("inMs")).is_some_and(|in_ms| in_ms >= 0)
                || !integer(clip.get("durationMs")).is_some_and(|duration| duration >= 100)
            {
                return Err(invalid("视频片段的时间需为非负整数，片段至少 0.1 秒"));
            }
        }
    }
    if let Some(editing) = object.get("videoEditing") {
        let editing = as_object(editing, "videoEditing")?;
        check_keys(editing, EDITING_KEYS, "videoEditing")?;
        if !editing.get("autoJoin").is_some_and(Value::is_boolean) {
            return Err(invalid("videoEditing.autoJoin 需为布尔值"));
        }
        if !integer(editing.get("tailMs")).is_some_and(|tail| tail >= 0) {
            return Err(invalid("videoEditing.tailMs 需为非负整数"));
        }
        if !matches!(
            editing.get("gapFill").and_then(Value::as_str),
            Some("hold" | "black")
        ) {
            return Err(invalid("videoEditing.gapFill 需为 hold 或 black"));
        }
    }
    if let Some(links) = object.get("actionLinks") {
        let links = links
            .as_array()
            .ok_or_else(|| invalid("actionLinks 需为数组"))?;
        if links.len() > 64 {
            return Err(invalid("actionLinks 最多 64 个"));
        }
        let mut link_ids = std::collections::HashSet::new();
        for link in links {
            let link = as_object(link, "动作关联")?;
            check_keys(link, LINK_KEYS, "动作关联")?;
            let action_id = link
                .get("actionId")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("动作关联缺少 actionId"))?;
            require_uuid(action_id, "动作关联 actionId")?;
            if !link_ids.insert(action_id.to_string()) {
                return Err(invalid("动作关联重复"));
            }
            let clip_id = link
                .get("clipId")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("动作关联缺少 clipId"))?;
            require_uuid(clip_id, "动作关联 clipId")?;
            if !integer(link.get("sourceMs")).is_some_and(|source| source >= 0) {
                return Err(invalid("动作关联 sourceMs 需为非负整数"));
            }
        }
    }
    if let Some(tracks) = object.get("tracks") {
        let tracks = tracks
            .as_array()
            .ok_or_else(|| invalid("tracks 需为数组"))?;
        if tracks.len() > 128 {
            return Err(invalid("tracks 最多 128 条"));
        }
        let mut track_ids = std::collections::HashSet::new();
        for track in tracks {
            let track = as_object(track, "轨道")?;
            check_keys(track, TRACK_KEYS, "轨道")?;
            let track_id = track
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("轨道缺少 id"))?;
            require_text(track_id, "轨道 id", 1, 80)?;
            if !track_ids.insert(track_id.to_string()) {
                return Err(invalid("轨道 id 重复"));
            }
            if !matches!(
                track.get("group").and_then(Value::as_str),
                Some(group) if TRACK_GROUPS.contains(&group)
            ) {
                return Err(invalid("轨道 group 不合法"));
            }
            let name = track
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("轨道缺少 name"))?;
            require_trimmed_text(name, "轨道 name", 60)?;
            if !track.get("locked").is_some_and(Value::is_boolean) {
                return Err(invalid("轨道 locked 需为布尔值"));
            }
        }
    }
    if !matches!(
        object.get("fit").and_then(Value::as_str),
        Some("cover" | "contain")
    ) {
        return Err(invalid("fit 需为 cover 或 contain"));
    }
    if !object.get("muted").is_some_and(Value::is_boolean) {
        return Err(invalid("muted 需为布尔值"));
    }
    Ok(())
}

/// `eventSpecSchema` 的结构化校验（P2 子集）：在 [`validate_draft_spec`] 之上补
/// 名称、视频存在性、片段时间线、动作时间范围与动作-片段关联。
///
/// 仍不覆盖：`windowTimelineIssues` / `mouseSequenceIssues` / 力场与窗口的越界
/// refine（P5）；素材引用与时长由 `Store::publish` 查询数据库后追加校验。
pub fn validate_event_spec(spec: &Value) -> Result<(), StoreError> {
    validate_draft_spec(spec)?;
    let object = as_object(spec, "演出")?;
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if trim(name).is_empty() {
        return Err(invalid("请为事件命名"));
    }
    let duration = integer(object.get("durationMs")).unwrap_or(0);
    let has_clips = object
        .get("videoClips")
        .and_then(Value::as_array)
        .is_some_and(|clips| !clips.is_empty());
    let has_asset = object.get("assetId").and_then(Value::as_str).is_some();
    if !has_clips && !has_asset {
        return Err(invalid("请向时间线添加视频片段"));
    }
    let clips = video_clips(spec);
    for (index, clip) in clips.iter().enumerate() {
        let at = integer(clip.get("atMs")).unwrap_or(0);
        let in_ms = integer(clip.get("inMs")).unwrap_or(0);
        let clip_duration = integer(clip.get("durationMs")).unwrap_or(0);
        let end = at.checked_add(clip_duration);
        if end.is_none() || in_ms.checked_add(clip_duration).is_none() {
            return Err(invalid("视频时间超出可精确表示的范围"));
        }
        if end.unwrap_or(i64::MAX) > duration {
            return Err(invalid("视频片段超出演出时长"));
        }
        if index > 0 {
            let previous = &clips[index - 1];
            let previous_at = integer(previous.get("atMs")).unwrap_or(0);
            let previous_duration = integer(previous.get("durationMs")).unwrap_or(0);
            if previous_at
                .checked_add(previous_duration)
                .is_some_and(|previous_end| previous_end > at)
            {
                return Err(invalid("同一视频轨道的片段不能重叠"));
            }
        }
    }
    let actions = object
        .get("actions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for action in &actions {
        let at = integer(action.get("atMs")).unwrap_or(0);
        if at >= duration {
            return Err(invalid("动作必须位于演出时长内"));
        }
    }
    for link in object
        .get("actionLinks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let action_id = link.get("actionId").and_then(Value::as_str).unwrap_or("");
        let clip_id = link.get("clipId").and_then(Value::as_str).unwrap_or("");
        let source = integer(link.get("sourceMs")).unwrap_or(0);
        let action = actions
            .iter()
            .find(|action| action.get("id").and_then(Value::as_str) == Some(action_id));
        let clip = clips
            .iter()
            .find(|clip| clip.get("id").and_then(Value::as_str) == Some(clip_id));
        let (Some(action), Some(clip)) = (action, clip) else {
            return Err(invalid(
                "动作与关联视频的时间不一致，请重新关联或改为整场时间",
            ));
        };
        let in_ms = integer(clip.get("inMs")).unwrap_or(0);
        let clip_duration = integer(clip.get("durationMs")).unwrap_or(0);
        let at = integer(action.get("atMs")).unwrap_or(0);
        let clip_end = in_ms.checked_add(clip_duration);
        let linked_at = clip
            .get("atMs")
            .and_then(Value::as_i64)
            .and_then(|clip_at| clip_at.checked_add(source))
            .and_then(|sum| sum.checked_sub(in_ms));
        if clip_end.is_none()
            || source < in_ms
            || clip_end.is_some_and(|end| source >= end)
            || linked_at != Some(at)
        {
            return Err(invalid(
                "动作与关联视频的时间不一致，请重新关联或改为整场时间",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_matches_zod_v4_semantics() {
        for accepted in [
            "09e16749-ca97-49c8-9927-30273277291b",
            "09E16749-CA97-49C8-9927-30273277291B",
            "00000000-0000-0000-0000-000000000000",
            "ffffffff-ffff-ffff-ffff-ffffffffffff",
            "123e4567-e89b-12d3-a456-426614174000",
        ] {
            assert!(is_uuid(accepted), "应接受 {accepted}");
        }
        for rejected in [
            "123e4567-e89b-02d3-a456-426614174000",
            "123e4567-e89b-12d3-7456-426614174000",
            "123e4567-e89b-92d3-a456-426614174000",
            "not-a-uuid",
            "",
        ] {
            assert!(!is_uuid(rejected), "应拒绝 {rejected}");
        }
    }

    #[test]
    fn iso_timestamp_has_fixed_millis_and_z() {
        let now = now_iso();
        assert_eq!(
            now.len(),
            24,
            "new Date().toISOString() 固定 24 字符：{now}"
        );
        assert!(now.ends_with('Z'));
        assert_eq!(&now[19..20], ".");
        let year: i64 = now[0..4].parse().unwrap();
        assert!((2020..2200).contains(&year), "年份合理：{now}");
        let month: u32 = now[5..7].parse().unwrap();
        let day: u32 = now[8..10].parse().unwrap();
        assert!((1..=12).contains(&month));
        assert!((1..=31).contains(&day));
    }

    #[test]
    fn settings_default_matches_js_default_settings() {
        let value = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "wallpaperId": null,
                "wallpaperLayout": "single",
                "wallpaperFit": "cover",
                "wallpaperDisplayId": null,
                "wallpaperAssignments": [],
                "paused": false,
                "volume": 0,
                "rotationIds": [],
                "rotationMinutes": 0,
                "reduceMotion": false
            })
        );
    }

    #[test]
    fn settings_accepts_missing_zod_defaults_but_keeps_required_fields_strict() {
        let minimal = serde_json::json!({
            "wallpaperId": null,
            "paused": false,
            "volume": 0,
            "rotationIds": [],
            "rotationMinutes": 0,
            "reduceMotion": false
        });
        let settings: Settings = serde_json::from_value(minimal).unwrap();
        assert_eq!(settings.wallpaper_layout, WallpaperLayout::Single);
        assert_eq!(settings.wallpaper_fit, WallpaperFit::Cover);
        assert!(settings.wallpaper_display_id.is_none());
        assert!(settings.wallpaper_assignments.is_empty());

        let missing_volume = serde_json::json!({
            "wallpaperId": null,
            "paused": false,
            "rotationIds": [],
            "rotationMinutes": 0,
            "reduceMotion": false
        });
        assert!(serde_json::from_value::<Settings>(missing_volume).is_err());
    }

    #[test]
    fn desktop_playlist_duplicate_and_length_rules() {
        let base = DesktopPlaylist {
            id: "09e16749-ca97-49c8-9927-30273277291b".into(),
            name: " 我的壁纸 ".into(),
            items: vec![DesktopItem::asset("09e16749-ca97-49c8-9927-30273277291b")],
            order: PlaylistOrder::Sequence,
            interval_seconds: 300,
            timing: PlaylistTiming::Interval,
        };
        base.validate().unwrap();
        let mut duplicate = base.clone();
        duplicate
            .items
            .push(DesktopItem::asset("09e16749-ca97-49c8-9927-30273277291b"));
        let error = duplicate.validate().unwrap_err();
        assert_eq!(error.code, CODE_INVALID_REQUEST);
        let mut short = base;
        short.interval_seconds = 4;
        assert!(short.validate().is_err());
    }

    #[test]
    fn custom_outfit_id_regex_matches_zod() {
        assert!(is_custom_outfit_id(
            "custom-09e16749-ca97-49c8-9927-30273277291b"
        ));
        assert!(!is_custom_outfit_id(
            "custom-09E16749-ca97-49c8-9927-30273277291b"
        ));
        assert!(!is_custom_outfit_id("custom-short"));
        assert!(!is_custom_outfit_id("09e16749-ca97-49c8-9927-30273277291b"));
    }

    #[test]
    fn default_wallpaper_list_uses_rotation_and_interval() {
        let mut settings = Settings::default();
        settings.rotation_ids = vec![
            "09e16749-ca97-49c8-9927-30273277291b".into(),
            "123e4567-e89b-12d3-a456-426614174000".into(),
        ];
        settings.rotation_minutes = 5.0;
        settings.wallpaper_id = Some("09e16749-ca97-49c8-9927-30273277291b".into());
        let state = DesktopState::default_for(
            settings,
            "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".into(),
            "bbbbbbbb-cccc-4ddd-8eee-ffffffffffff".into(),
        );
        assert_eq!(state.active_mode, Some(DesktopMode::Wallpaper));
        assert_eq!(state.profiles.wallpaper.playlists.len(), 1);
        let list = &state.profiles.wallpaper.playlists[0];
        assert_eq!(list.name, "我的壁纸");
        assert_eq!(list.items.len(), 2);
        assert_eq!(list.interval_seconds, 300);
        assert_eq!(list.timing, PlaylistTiming::Interval);
        assert!(state.profiles.wallpaper.auto_play);
        assert_eq!(state.profiles.tuling.playlists[0].name, "衬衣 · 日常");
        assert_eq!(
            state.profiles.tuling.playlists[0].timing,
            PlaylistTiming::Duration
        );
        state.validate().unwrap();
    }

    #[test]
    fn state_validation_rejects_event_in_wallpaper_lists_only_via_store() {
        let mut state = DesktopState::default_for(
            Settings::default(),
            "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".into(),
            "bbbbbbbb-cccc-4ddd-8eee-ffffffffffff".into(),
        );
        state.profiles.wallpaper.playlists[0]
            .items
            .push(DesktopItem {
                kind: ItemKind::Event,
                id: "123e4567-e89b-12d3-a456-426614174000".into(),
            });
        // zod 的 playlist schema 允许 event 条目；`store.saveDesktopState` 额外拒绝。
        state.validate().unwrap();
        assert!(!state.wallpaper_playlists_are_items_only());
    }

    #[test]
    fn video_helpers_match_ts_order_and_legacy_shape() {
        let legacy = serde_json::json!({
            "id": "123e4567-e89b-12d3-a456-426614174000",
            "assetId": "09e16749-ca97-49c8-9927-30273277291b",
            "durationMs": 3000
        });
        assert_eq!(
            video_asset_ids(&legacy),
            vec!["09e16749-ca97-49c8-9927-30273277291b"]
        );
        let modern = serde_json::json!({
            "assetId": null,
            "videoClips": [
                {"id":"aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee","assetId":"bbbbbbbb-cccc-4ddd-8eee-ffffffffffff","atMs":2000,"inMs":0,"durationMs":1000},
                {"id":"cccccccc-dddd-4eee-8fff-aaaaaaaaaaaa","assetId":"123e4567-e89b-12d3-a456-426614174000","atMs":0,"inMs":0,"durationMs":2000},
                {"id":"dddddddd-eeee-4fff-8aaa-bbbbbbbbbbbb","assetId":"bbbbbbbb-cccc-4ddd-8eee-ffffffffffff","atMs":3000,"inMs":0,"durationMs":1000}
            ]
        });
        assert_eq!(
            video_asset_ids(&modern),
            vec![
                "123e4567-e89b-12d3-a456-426614174000",
                "bbbbbbbb-cccc-4ddd-8eee-ffffffffffff"
            ]
        );
    }

    #[test]
    fn draft_validation_accepts_legacy_single_asset_and_rejects_unknown_keys() {
        let legacy = serde_json::json!({
            "id": "123e4567-e89b-12d3-a456-426614174000",
            "name": "测试",
            "assetId": "09e16749-ca97-49c8-9927-30273277291b",
            "durationMs": 3000,
            "actions": [],
            "fit": "cover",
            "muted": true
        });
        validate_event_spec(&legacy).unwrap();
        let mut unknown = legacy.clone();
        unknown["extra"] = Value::Bool(true);
        assert!(validate_draft_spec(&unknown).is_err());
        let mut bad_action = legacy;
        bad_action["actions"] = serde_json::json!([{
            "id": "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
            "atMs": 5000,
            "kind": "hide-icons"
        }]);
        // draftSchema 本身接受 atMs 越界；eventSpec 的 superRefine 拒绝。
        validate_draft_spec(&bad_action).unwrap();
        assert!(validate_event_spec(&bad_action).is_err());
    }
}

