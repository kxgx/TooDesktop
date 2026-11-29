//! 核心 Store（P2）：`too-desktop.sqlite` schema 7 的读写。
//!
//! 规范来源：`packages/core/store.ts`（schema/门/默认值/事务边界/错误文案逐条对照）
//! 与 `packages/contracts/index.ts:94-120`（`Settings` / `DesktopState`）。
//!
//! # 与 TS 的一致性
//!
//! - **同一文件、同一 schema**：`too-desktop.sqlite`，6 张表 DDL 与 `store.ts:27-33` 逐字相同；
//!   `meta.schema` 永远写 `7`，不升版本（旧 Electron 版可打开）。
//! - **schema 门**：`meta.schema` 只接受 `1`–`7`，否则抛 `database_version`
//!   「数据版本比当前应用新，请使用新版应用打开」；旧库升级前 `VACUUM INTO`
//!   `too-desktop.before-schema7.sqlite`（已存在则不覆盖）。
//! - **事务**：`saveDesktopState` / `publish` 用 `BEGIN IMMEDIATE` + 提交/回滚。
//! - **默认值**：`settings()` 缺失返回 `defaultSettings`；`desktopState()` 缺失按
//!   `store.ts:55-63` 生成两套列表（内置演出目录属 P4/P6，`characterAssetIds` 先为空）。
//! - **受控写**：写入前做与 zod 同义的结构校验（[`contracts`]）与素材文件存在性预检；
//!   `wallpaper` 列表不得含互动演出。
//! - **元键保留**：本模块只读写 `schema` / `settings` / `desktop-playback:v1`，其余键
//!   （`retired-content:v1`、`builtin-*`、外壳窗口状态 `window-bounds:v1` 等）原样保留，
//!   不删除；窗口状态由 `crate::window` 经 `meta_get`/`meta_set` 维护。
//!
//! # 迁移期开关
//!
//! `Store::open` 默认写主库；`TOO_STORE_WRITE=copy`（或 [`StoreOptions::copy`]）先写同目录的
//! `too-desktop.p2-copy.sqlite`（首次从主库 `VACUUM INTO` 快照），验证通过后再切主库：
//!
//! ```text
//! TOO_STORE_WRITE=copy   写副本（主库只读快照，安全）
//! TOO_STORE_WRITE=primary（默认）写主库
//! ```
//!
//! 本模块不启动子进程、不写 `.exe`（安全软件行为引擎会误报测试二进制）。

#[cfg(test)]
use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::Value;

pub mod contracts;
mod generation;

use contracts::{
    asset_duration_ms, asset_id, asset_kind, now_iso, spec_id, spec_name, validate_draft_spec,
    validate_event_spec, video_asset_ids, video_clips, AssetUsage, DesktopState, DraftRecord,
    ItemKind, PublishedEvent, Settings, Snapshot,
};

/// 主库文件名（`store.ts:26`）。
pub const PRIMARY_DB_FILE: &str = "too-desktop.sqlite";
/// 迁移期验证副本（`TOO_STORE_WRITE=copy`）。
pub const COPY_DB_FILE: &str = "too-desktop.p2-copy.sqlite";
/// schema < 7 时的升级前备份（`store.ts:37`）。
pub const SCHEMA_BACKUP_FILE: &str = "too-desktop.before-schema7.sqlite";
/// 当前 schema（`store.ts:40`）。
pub const SCHEMA_VERSION: &str = "7";
/// 可接受的旧 schema（`store.ts:35`）。
pub const VALID_SCHEMA_VERSIONS: &[&str] = &["1", "2", "3", "4", "5", "6", "7"];
/// 设置所在的 meta 键。
pub const SETTINGS_KEY: &str = "settings";
/// 桌面状态所在的 meta 键。
pub const DESKTOP_STATE_KEY: &str = "desktop-playback:v1";
/// 内置内容退役清单的 meta 键。
pub const RETIRED_KEY: &str = "retired-content:v1";
/// 副本开关的环境变量。
pub const WRITE_TARGET_ENV: &str = "TOO_STORE_WRITE";

/// 契约错误码（与 `AppError.code` / `contracts/index.ts:303` 一致）。
pub const CODE_DATABASE_VERSION: &str = "database_version";
/// SQLite 自身失败。
pub const CODE_DATABASE_ERROR: &str = "database_error";
/// 数据文件格式（JSON）损坏。
pub const CODE_INVALID_DATA: &str = "invalid_request";
/// 素材行不存在或素材文件不存在。
pub const CODE_ASSET_MISSING: &str = "asset_missing";
/// 播放列表不合法。
pub const CODE_INVALID_PLAYLIST: &str = "invalid_playlist";
/// 播放列表不存在。
pub const CODE_PLAYLIST_MISSING: &str = "playlist_missing";
/// 至少保留一个列表。
pub const CODE_PLAYLIST_REQUIRED: &str = "playlist_required";
/// 列表为空。
pub const CODE_EMPTY_PLAYLIST: &str = "empty_playlist";
/// 演出未发布/不存在。
pub const CODE_EVENT_MISSING: &str = "event_missing";
/// 媒体种类不适用。
pub const CODE_INVALID_MEDIA: &str = "invalid_media";
/// 演出时长/裁剪越界。
pub const CODE_INVALID_DURATION: &str = "invalid_duration";
/// 装扮不存在。
pub const CODE_OUTFIT_MISSING: &str = "outfit_missing";
/// 数量上限。
pub const CODE_LIMIT: &str = "limit";
/// 桌面正在使用/切换中。
pub const CODE_BUSY: &str = "busy";
/// 装扮暂无日常。
pub const CODE_EMPTY_OUTFIT: &str = "empty_outfit";

/// 与 `store.ts:35` 逐字相同的用户文案。
pub const MSG_DATABASE_VERSION: &str = "数据版本比当前应用新，请使用新版应用打开";
/// `store.ts:76`
pub const MSG_ASSET_MISSING: &str = "素材文件不存在，请重新导入";
/// `store.ts:117`
pub const MSG_INVALID_ASSET_ID: &str = "无效素材 ID";
/// `store.ts:122`
pub const MSG_ASSET_NOT_FOUND: &str = "素材不存在";
/// `store.ts:67`
pub const MSG_WALLPAPER_PLAYLIST_EVENT: &str = "普通壁纸列表不能包含互动演出";
/// `desktop-playback.ts:94`
pub const MSG_EVENT_TULING_ONLY: &str = "互动演出只能放在图零零桌面";
/// `desktop-playback.ts:262`
pub const MSG_PLAYLIST_MISSING: &str = "播放列表不存在";
/// `desktop-playback.ts:263`
pub const MSG_PLAYLIST_REQUIRED: &str = "至少保留一个播放列表";
/// `desktop-playback.ts:126,212`
pub const MSG_EMPTY_PLAYLIST: &str = "播放列表为空，请先添加内容";
/// `desktop-playback.ts:94`
pub const MSG_EVENT_MISSING: &str = "这场演出尚未发布或已移除";
/// `store.ts:395`
pub const MSG_REVISION_MISSING: &str = "发布版本不存在";
/// `desktop-playback.ts:93`
pub const MSG_WALLPAPER_NEEDS_MEDIA: &str = "壁纸需要图片或视频";
/// `desktop-playback.ts:236`
pub const MSG_OUTFIT_IMAGE: &str = "装扮需要一张图片";
/// `desktop-playback.ts:91`
pub const MSG_OUTFIT_MISSING: &str = "这套装扮不存在，请刷新后重试";
/// `desktop-playback.ts:238`
pub const MSG_OUTFIT_DELETED: &str = "这套装扮已删除";
/// `desktop-playback.ts:239`
pub const MSG_OUTFIT_LIMIT: &str = "自己添加的装扮最多 200 套";
/// `desktop-playback.ts:246`
pub const MSG_OUTFIT_PLAYING: &str = "这套装扮正在桌面上播放，先换一套再删除";
/// `desktop-playback.ts:116`
pub const MSG_EMPTY_OUTFIT: &str = "这套装扮暂无日常壁纸，当前播放列表已保留";
/// `store.ts:403`
pub const MSG_VIDEO_ONLY: &str = "触发壁纸需要视频素材";
/// `store.ts:404`
pub const MSG_INVALID_DURATION: &str = "演出时长或视频裁剪范围不能超过源视频时长";

/// 建表语句：与 `store.ts:27-33` 的 6 张表逐字相同（顺序也相同）。
const CREATE_TABLES: &str = "CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS assets(id TEXT PRIMARY KEY, file TEXT NOT NULL, data TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS drafts(id TEXT PRIMARY KEY, data TEXT NOT NULL, updated_at TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS revisions(id TEXT PRIMARY KEY, event_id TEXT NOT NULL, revision INTEGER NOT NULL, data TEXT NOT NULL, published_at TEXT NOT NULL, UNIQUE(event_id,revision));
  CREATE TABLE IF NOT EXISTS generation_projects(id TEXT PRIMARY KEY, data TEXT NOT NULL, updated_at TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS generation_jobs(id TEXT PRIMARY KEY, data TEXT NOT NULL, updated_at TEXT NOT NULL);";

/// Store 失败：契约错误码 + 可直接展示的中文文案（`AppError` 等价）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError {
    /// 机器码（`Reply.code`）。
    pub code: String,
    /// 用户文案（`Reply.error`）。
    pub message: String,
}

impl StoreError {
    /// 构造一个错误。
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    /// `database_version`：数据版本过新（`store.ts:35`）。
    pub fn database_version() -> Self {
        Self::new(CODE_DATABASE_VERSION, MSG_DATABASE_VERSION)
    }

    /// SQLite 失败（保留底层描述，便于诊断）。
    pub fn database(error: impl std::fmt::Display) -> Self {
        Self::new(CODE_DATABASE_ERROR, format!("数据读写失败：{error}"))
    }

    /// 数据文件里的 JSON/结构损坏。
    pub fn invalid_data(error: impl std::fmt::Display) -> Self {
        Self::new(
            CODE_INVALID_DATA,
            format!("数据文件里的内容格式不正确：{error}"),
        )
    }
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for StoreError {}

/// 写目标：主库或迁移期验证副本。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteTarget {
    /// `too-desktop.sqlite`（默认；切主库后的正式目标）。
    Primary,
    /// `too-desktop.p2-copy.sqlite`（先写副本验证）。
    Copy,
}

impl WriteTarget {
    /// 环境变量解析：`copy`（不区分大小写）→ 副本，其它/缺失 → 主库。
    pub fn from_value(value: Option<&str>) -> Self {
        match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("copy") => WriteTarget::Copy,
            _ => WriteTarget::Primary,
        }
    }

    /// `TOO_STORE_WRITE` 环境变量解析。
    pub fn from_env() -> Self {
        Self::from_value(std::env::var(WRITE_TARGET_ENV).ok().as_deref())
    }
}

/// 打开 Store 的选项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreOptions {
    /// 写主库还是写副本。
    pub target: WriteTarget,
    /// 副本文件名（相对数据根）。
    pub copy_file: String,
    /// 丢弃已有副本，重新从主库做一次快照。
    pub refresh_copy: bool,
}

impl Default for StoreOptions {
    fn default() -> Self {
        Self {
            target: WriteTarget::from_env(),
            copy_file: COPY_DB_FILE.to_string(),
            refresh_copy: false,
        }
    }
}

impl StoreOptions {
    /// 写主库。
    pub fn primary() -> Self {
        Self {
            target: WriteTarget::Primary,
            ..Self::default()
        }
    }

    /// 写验证副本。
    pub fn copy() -> Self {
        Self {
            target: WriteTarget::Copy,
            ..Self::default()
        }
    }

    /// 指定副本文件名。
    pub fn with_copy_file(mut self, name: impl Into<String>) -> Self {
        self.copy_file = name.into();
        self
    }

    /// 重新快照副本。
    pub fn with_refresh_copy(mut self, refresh: bool) -> Self {
        self.refresh_copy = refresh;
        self
    }
}

/// `too-desktop.sqlite` 的最小读写层（与 `packages/core/store.ts` 同库同语义）。
pub struct Store {
    root: PathBuf,
    db: Connection,
    path: PathBuf,
    target: WriteTarget,
    /// 测试注入：在事务内写完 settings 后失败，用于验证回滚。
    #[cfg(test)]
    fail_after_settings_write: Cell<bool>,
}

impl Store {
    /// 打开数据根下的库（写目标由 `TOO_STORE_WRITE` 决定，默认主库）。
    pub fn open(root: impl AsRef<Path>) -> Result<Self, StoreError> {
        Self::open_with(root, StoreOptions::default())
    }

    /// 按显式选项打开。
    pub fn open_with(root: impl AsRef<Path>, options: StoreOptions) -> Result<Self, StoreError> {
        let root = root.as_ref().to_path_buf();
        std::fs::create_dir_all(root.join("assets"))
            .map_err(|error| StoreError::new("io_error", format!("无法创建数据目录：{error}")))?;
        let path = match options.target {
            WriteTarget::Primary => root.join(PRIMARY_DB_FILE),
            WriteTarget::Copy => {
                let copy = root.join(&options.copy_file);
                ensure_copy(&root, &copy, options.refresh_copy)?;
                copy
            }
        };
        let db = Connection::open(&path).map_err(StoreError::database)?;
        db.busy_timeout(Duration::from_secs(5))
            .map_err(StoreError::database)?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")
            .map_err(StoreError::database)?;
        db.execute_batch(CREATE_TABLES)
            .map_err(StoreError::database)?;

        // schema 门（`store.ts:34-40`）：先建表再判版本，与 TS 的副作用顺序一致。
        let version: Option<String> = db
            .query_row("SELECT value FROM meta WHERE key='schema'", [], |row| {
                row.get(0)
            })
            .optional()
            .map_err(StoreError::database)?;
        if let Some(version) = &version {
            if !VALID_SCHEMA_VERSIONS.contains(&version.as_str()) {
                return Err(StoreError::database_version());
            }
            if version != SCHEMA_VERSION {
                let backup = root.join(SCHEMA_BACKUP_FILE);
                if !backup.exists() {
                    db.execute("VACUUM INTO ?1", [path_text(&backup)])
                        .map_err(StoreError::database)?;
                }
            }
        }
        db.execute(
            "INSERT OR REPLACE INTO meta VALUES ('schema', ?1)",
            [SCHEMA_VERSION],
        )
        .map_err(StoreError::database)?;

        Ok(Self {
            root,
            db,
            path,
            target: options.target,
            #[cfg(test)]
            fail_after_settings_write: Cell::new(false),
        })
    }

    /// 数据根。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 实际打开的数据库文件（副本模式下是副本）。
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 当前写目标。
    pub fn write_target(&self) -> WriteTarget {
        self.target
    }

    /// 测试注入：下一次 `save_desktop_state` 在事务内写完 settings 后失败。
    #[cfg(test)]
    pub fn fail_next_state_write(&self) {
        self.fail_after_settings_write.set(true);
    }

    // -----------------------------------------------------------------
    // meta
    // -----------------------------------------------------------------

    /// 全部 meta 键（升序）。
    pub fn meta_keys(&self) -> Result<Vec<String>, StoreError> {
        let mut statement = self
            .db
            .prepare("SELECT key FROM meta ORDER BY key")
            .map_err(StoreError::database)?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(StoreError::database)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(StoreError::database)
    }

    /// 全部 meta 键值（升序；兼容性证据用）。
    pub fn meta_rows(&self) -> Result<BTreeMap<String, String>, StoreError> {
        let mut statement = self
            .db
            .prepare("SELECT key, value FROM meta ORDER BY key")
            .map_err(StoreError::database)?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(StoreError::database)?;
        let mut values = BTreeMap::new();
        for row in rows {
            let (key, value) = row.map_err(StoreError::database)?;
            values.insert(key, value);
        }
        Ok(values)
    }

    /// 读一个 meta 值。
    pub fn meta_get(&self, key: &str) -> Result<Option<String>, StoreError> {
        self.db
            .query_row("SELECT value FROM meta WHERE key=?1", [key], |row| {
                row.get(0)
            })
            .optional()
            .map_err(StoreError::database)
    }

    /// 写一个 meta 值（保留其它键）。
    pub fn meta_set(&self, key: &str, value: &str) -> Result<(), StoreError> {
        self.db
            .execute(
                "INSERT OR REPLACE INTO meta VALUES (?1, ?2)",
                params![key, value],
            )
            .map_err(StoreError::database)?;
        Ok(())
    }

    /// 删除一个 meta 键（从原版导入的配置「清除」用；其它键不动）。
    pub fn meta_remove(&self, key: &str) -> Result<(), StoreError> {
        self.db
            .execute("DELETE FROM meta WHERE key=?1", [key])
            .map_err(StoreError::database)?;
        Ok(())
    }

    /// 当前 schema 文本。
    pub fn schema_version(&self) -> Result<Option<String>, StoreError> {
        self.meta_get("schema")
    }

    /// `PRAGMA integrity_check`（关闭/验收时的一致性检查）。
    pub fn integrity_check(&self) -> Result<String, StoreError> {
        self.db
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .map_err(StoreError::database)
    }

    // -----------------------------------------------------------------
    // settings
    // -----------------------------------------------------------------

    /// 读取设置（缺失 → `defaultSettings`；与 `store.ts:43-46`）。
    pub fn settings(&self) -> Result<Settings, StoreError> {
        let Some(raw) = self.meta_get(SETTINGS_KEY)? else {
            return Ok(Settings::default());
        };
        let value: Value = serde_json::from_str(&raw).map_err(StoreError::invalid_data)?;
        let settings: Settings = serde_json::from_value(value).map_err(StoreError::invalid_data)?;
        settings.validate()?;
        Ok(settings)
    }

    /// 保存设置（先校验素材存在，再写 `meta.settings`；与 `store.ts:47-51`）。
    pub fn save_settings(&self, settings: &Settings) -> Result<(), StoreError> {
        self.save_settings_on(&self.db, settings)
    }

    fn save_settings_on(
        &self,
        connection: &Connection,
        settings: &Settings,
    ) -> Result<(), StoreError> {
        settings.validate()?;
        for id in settings.asset_ids() {
            self.asset_on(connection, &id)?;
        }
        let json = serde_json::to_string(settings).map_err(StoreError::invalid_data)?;
        connection
            .execute(
                "INSERT OR REPLACE INTO meta VALUES (?1, ?2)",
                params![SETTINGS_KEY, json],
            )
            .map_err(StoreError::database)?;
        Ok(())
    }

    // -----------------------------------------------------------------
    // assets
    // -----------------------------------------------------------------

    /// 素材列表（`store.ts:73`；`ORDER BY rowid DESC`，默认过滤已退役内容）。
    pub fn assets(&self, include_retired: bool) -> Result<Vec<Value>, StoreError> {
        let retired = if include_retired {
            HashSet::new()
        } else {
            self.retired()?.assets
        };
        let mut statement = self
            .db
            .prepare("SELECT data FROM assets ORDER BY rowid DESC")
            .map_err(StoreError::database)?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(StoreError::database)?;
        let mut assets = Vec::new();
        for row in rows {
            let raw = row.map_err(StoreError::database)?;
            let value: Value = serde_json::from_str(&raw).map_err(StoreError::invalid_data)?;
            if asset_id(&value).is_some_and(|id| retired.contains(id)) {
                continue;
            }
            assets.push(value);
        }
        Ok(assets)
    }

    /// 单个素材（行存在 + 素材文件存在；与 `store.ts:74-78`）。
    pub fn asset(&self, id: &str) -> Result<Value, StoreError> {
        self.asset_on(&self.db, id)
    }

    fn asset_on(&self, connection: &Connection, id: &str) -> Result<Value, StoreError> {
        // 与 `store.ts:74-77` 同顺序：先看行，再看文件（行缺失 → 「素材文件不存在」）。
        let row: Option<String> = connection
            .query_row("SELECT data FROM assets WHERE id=?1", [id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(StoreError::database)?;
        let Some(raw) = row else {
            return Err(StoreError::new(CODE_ASSET_MISSING, MSG_ASSET_MISSING));
        };
        let path = self.asset_path_on(connection, id, false)?;
        if !path.exists() {
            return Err(StoreError::new(CODE_ASSET_MISSING, MSG_ASSET_MISSING));
        }
        serde_json::from_str(&raw).map_err(StoreError::invalid_data)
    }

    /// 素材文件路径（`store.ts:116-124`）。
    pub fn asset_path(&self, id: &str) -> Result<PathBuf, StoreError> {
        self.asset_path_on(&self.db, id, false)
    }

    /// 缩略图路径（`UUID 标识.thumb.png`）。
    pub fn thumbnail_path(&self, id: &str) -> Result<PathBuf, StoreError> {
        self.asset_path_on(&self.db, id, true)
    }

    fn asset_path_on(
        &self,
        connection: &Connection,
        id: &str,
        thumbnail: bool,
    ) -> Result<PathBuf, StoreError> {
        if !is_asset_id(id) {
            return Err(StoreError::new(CODE_ASSET_MISSING, MSG_INVALID_ASSET_ID));
        }
        let row: Option<String> = connection
            .query_row("SELECT file FROM assets WHERE id=?1", [id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(StoreError::database)?;
        let Some(file) = row else {
            if thumbnail {
                return Ok(self.root.join("assets").join(format!("{id}.thumb.png")));
            }
            return Err(StoreError::new(CODE_ASSET_MISSING, MSG_ASSET_NOT_FOUND));
        };
        if Path::new(&file).file_name().and_then(OsStr::to_str) != Some(file.as_str()) {
            return Err(StoreError::new(CODE_ASSET_MISSING, MSG_ASSET_NOT_FOUND));
        }
        let name = if thumbnail {
            thumbnail_name(&file)
        } else {
            file
        };
        Ok(self.root.join("assets").join(name))
    }

    /// 素材使用面（`store.ts:79-87`，`assets.usage` 命令）。
    pub fn asset_usage(&self, id: &str) -> Result<AssetUsage, StoreError> {
        let published = self.published(false)?;
        let drafts = self.drafts(false)?;
        let state = self.desktop_state()?;
        let mut events = Vec::new();
        for revision in &published {
            if video_asset_ids(&revision.spec)
                .iter()
                .any(|asset| asset == id)
            {
                let name = spec_name(&revision.spec);
                if !events.contains(&name) {
                    events.push(name);
                }
            }
        }
        let mut draft_names = Vec::new();
        for draft in &drafts {
            if video_asset_ids(&draft.spec).iter().any(|asset| asset == id) {
                let name = spec_name(&draft.spec);
                if !draft_names.contains(&name) {
                    draft_names.push(name);
                }
            }
        }
        let has = |mode: contracts::DesktopMode| {
            let profile = state.profiles.get(mode);
            profile.playlists.iter().any(|playlist| {
                playlist
                    .items
                    .iter()
                    .any(|item| item.kind == ItemKind::Asset && item.id == id)
            }) || profile
                .current
                .as_ref()
                .is_some_and(|item| item.kind == ItemKind::Asset && item.id == id)
        };
        let playing = match state.active_mode {
            Some(mode) => {
                let profile = state.profiles.get(mode);
                profile
                    .current
                    .as_ref()
                    .is_some_and(|item| item.kind == ItemKind::Asset && item.id == id)
                    || profile.settings.wallpaper_id.as_deref() == Some(id)
            }
            None => false,
        };
        let tuling = has(contracts::DesktopMode::Tuling)
            || state.character_asset_ids.iter().any(|asset| asset == id);
        Ok(AssetUsage {
            events,
            drafts: draft_names,
            wallpaper: has(contracts::DesktopMode::Wallpaper),
            tuling,
            playing,
        })
    }

    /// 写入一条素材行（`store.ts:142` 的 `INSERT INTO assets`）。
    ///
    /// 素材文件/缩略图由 `logic::assets::AssetService` 负责；这里只碰 `assets` 表。
    pub fn insert_asset(&self, id: &str, file: &str, data: &Value) -> Result<(), StoreError> {
        let json = serde_json::to_string(data).map_err(StoreError::invalid_data)?;
        self.db
            .execute(
                "INSERT INTO assets VALUES (?1, ?2, ?3)",
                params![id, file, json],
            )
            .map_err(StoreError::database)?;
        Ok(())
    }

    /// 删除一条素材行（`store.ts:113`；文件/缩略图由 `AssetService` 删除）。
    pub fn delete_asset_row(&self, id: &str) -> Result<(), StoreError> {
        self.db
            .execute("DELETE FROM assets WHERE id=?1", [id])
            .map_err(StoreError::database)?;
        Ok(())
    }

    // -----------------------------------------------------------------
    // drafts / revisions
    // -----------------------------------------------------------------

    /// 草稿列表（`ORDER BY updated_at DESC`；默认过滤已退役）。
    pub fn drafts(&self, include_retired: bool) -> Result<Vec<DraftRecord>, StoreError> {
        let retired = if include_retired {
            HashSet::new()
        } else {
            self.retired()?.drafts
        };
        let mut statement = self
            .db
            .prepare("SELECT data,updated_at FROM drafts ORDER BY updated_at DESC")
            .map_err(StoreError::database)?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(StoreError::database)?;
        let mut drafts = Vec::new();
        for row in rows {
            let (raw, updated_at) = row.map_err(StoreError::database)?;
            let spec: Value = serde_json::from_str(&raw).map_err(StoreError::invalid_data)?;
            if spec_id(&spec).is_some_and(|id| retired.contains(id)) {
                continue;
            }
            drafts.push(DraftRecord { spec, updated_at });
        }
        Ok(drafts)
    }

    /// 保存草稿（`store.ts:150-155`；结构化校验 + 素材预检）。
    pub fn save_draft(&self, spec: &Value) -> Result<(), StoreError> {
        self.save_draft_on(&self.db, spec)
    }

    fn save_draft_on(&self, connection: &Connection, spec: &Value) -> Result<(), StoreError> {
        validate_draft_spec(spec)?;
        if let Some(asset) = spec.get("assetId").and_then(Value::as_str) {
            self.asset_on(connection, asset)?;
        }
        for id in video_asset_ids(spec) {
            self.asset_on(connection, &id)?;
        }
        let id = spec_id(spec).ok_or_else(|| StoreError::invalid_data("草稿缺少 id"))?;
        let json = serde_json::to_string(spec).map_err(StoreError::invalid_data)?;
        connection
            .execute(
                "INSERT OR REPLACE INTO drafts VALUES (?1, ?2, ?3)",
                params![id, json, now_iso()],
            )
            .map_err(StoreError::database)?;
        Ok(())
    }

    /// 删除草稿（`store.ts:156`；不存在也不报错）。
    pub fn delete_draft(&self, id: &str) -> Result<(), StoreError> {
        self.db
            .execute("DELETE FROM drafts WHERE id=?1", [id])
            .map_err(StoreError::database)?;
        Ok(())
    }

    /// 已发布版本（`ORDER BY rowid DESC`；默认过滤已退役）。
    pub fn published(&self, include_retired: bool) -> Result<Vec<PublishedEvent>, StoreError> {
        let retired = if include_retired {
            HashSet::new()
        } else {
            self.retired()?.events
        };
        let mut statement = self
            .db
            .prepare("SELECT id,revision,data,published_at FROM revisions ORDER BY rowid DESC")
            .map_err(StoreError::database)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(StoreError::database)?;
        let mut published = Vec::new();
        for row in rows {
            let (revision_id, revision, raw, published_at) = row.map_err(StoreError::database)?;
            let spec: Value = serde_json::from_str(&raw).map_err(StoreError::invalid_data)?;
            if spec_id(&spec).is_some_and(|id| retired.contains(id)) {
                continue;
            }
            published.push(PublishedEvent {
                revision_id,
                revision,
                spec,
                published_at,
            });
        }
        Ok(published)
    }

    /// 取一个发布版本（`store.ts:393-398`；P2 不做 validateEvent 细节，P5 补）。
    pub fn revision(&self, id: &str) -> Result<PublishedEvent, StoreError> {
        self.published(false)?
            .into_iter()
            .find(|revision| revision.revision_id == id)
            .ok_or_else(|| StoreError::new(CODE_EVENT_MISSING, MSG_REVISION_MISSING))
    }

    /// 发布（`store.ts:408-419`）：先存草稿，再取 `MAX(revision)+1` 写不可变版本。
    pub fn publish(&self, spec: &Value) -> Result<PublishedEvent, StoreError> {
        validate_event_spec(spec)?;
        let id = spec_id(spec)
            .ok_or_else(|| StoreError::invalid_data("演出缺少 id"))?
            .to_string();
        let clips = video_clips(spec);
        for asset_id in video_asset_ids(spec) {
            let asset = self.asset(&asset_id)?;
            if asset_kind(&asset) != Some("video") {
                return Err(StoreError::new(CODE_INVALID_MEDIA, MSG_VIDEO_ONLY));
            }
            let duration = asset_duration_ms(&asset);
            if let Some(duration) = duration {
                for clip in clips.iter().filter(|clip| {
                    clip.get("assetId").and_then(Value::as_str) == Some(asset_id.as_str())
                }) {
                    let in_ms = clip.get("inMs").and_then(Value::as_i64).unwrap_or(0);
                    let clip_duration = clip.get("durationMs").and_then(Value::as_i64).unwrap_or(0);
                    if in_ms.saturating_add(clip_duration) > duration as i64 + 100 {
                        return Err(StoreError::new(CODE_INVALID_DURATION, MSG_INVALID_DURATION));
                    }
                }
            }
        }
        let revision_id = contracts::new_uuid();
        let published_at = now_iso();
        let result = self.with_immediate(|connection| {
            self.save_draft_on(connection, spec)?;
            let next: i64 = connection
                .query_row(
                    "SELECT COALESCE(MAX(revision),0)+1 AS next FROM revisions WHERE event_id=?1",
                    [&id],
                    |row| row.get(0),
                )
                .map_err(StoreError::database)?;
            let json = serde_json::to_string(spec).map_err(StoreError::invalid_data)?;
            connection
                .execute(
                    "INSERT INTO revisions VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![&revision_id, &id, next, &json, &published_at],
                )
                .map_err(StoreError::database)?;
            Ok(PublishedEvent {
                revision_id: revision_id.clone(),
                revision: next,
                spec: spec.clone(),
                published_at: published_at.clone(),
            })
        })?;
        Ok(result)
    }

    // -----------------------------------------------------------------
    // desktop state（`store.ts:52-70`）
    // -----------------------------------------------------------------

    /// 读取版本化桌面状态；没有时按 TS 默认值生成（不落盘）。
    pub fn desktop_state(&self) -> Result<DesktopState, StoreError> {
        let settings = self.settings()?;
        let Some(raw) = self.meta_get(DESKTOP_STATE_KEY)? else {
            return Ok(DesktopState::default_for(
                settings,
                contracts::new_uuid(),
                contracts::new_uuid(),
            ));
        };
        let mut value: Value = serde_json::from_str(&raw).map_err(StoreError::invalid_data)?;
        // 迁移期清理：移除已删除测试功能的遗留字段（`store.ts:54`）。
        if let Some(widget) = value
            .get_mut("interactionWidget")
            .and_then(Value::as_object_mut)
        {
            widget.remove("idleAssetIds");
        }
        let mut state: DesktopState =
            serde_json::from_value(value).map_err(StoreError::invalid_data)?;
        state.normalize();
        state.validate()?;
        // 普通设置以独立 `meta.settings` 为准（`store.ts:54` 的最后一步）。
        state.profiles.wallpaper.settings = settings;
        Ok(state)
    }

    /// 保存桌面状态（`BEGIN IMMEDIATE`：先写 settings，再写状态；失败整体回滚）。
    ///
    /// 返回归一化后的状态（zod `.trim()` 后的值），便于调用方更新内存缓存。
    pub fn save_desktop_state(&self, state: &DesktopState) -> Result<DesktopState, StoreError> {
        let mut state = state.clone();
        state.normalize();
        state.validate()?;
        if !state.wallpaper_playlists_are_items_only() {
            return Err(StoreError::new(
                CODE_INVALID_PLAYLIST,
                MSG_WALLPAPER_PLAYLIST_EVENT,
            ));
        }
        let json = serde_json::to_string(&state).map_err(StoreError::invalid_data)?;
        self.with_immediate(|connection| {
            self.save_settings_on(connection, &state.profiles.wallpaper.settings)?;
            #[cfg(test)]
            if self.fail_after_settings_write.replace(false) {
                return Err(StoreError::new("test_failure", "注入的事务失败"));
            }
            connection
                .execute(
                    "INSERT OR REPLACE INTO meta VALUES (?1, ?2)",
                    params![DESKTOP_STATE_KEY, json],
                )
                .map_err(StoreError::database)?;
            Ok(())
        })?;
        Ok(state)
    }

    /// P2 快照子集（`Snapshot`）。
    pub fn snapshot(&self) -> Result<Snapshot, StoreError> {
        let settings = self.settings()?;
        Ok(Snapshot {
            desktop: self.desktop_state()?,
            assets: self.assets(false)?,
            drafts: self.drafts(false)?,
            published: self.published(false)?,
            settings,
        })
    }

    // -----------------------------------------------------------------
    // 内部
    // -----------------------------------------------------------------

    /// 退役清单（`store.ts:72`）。
    fn retired(&self) -> Result<RetiredContent, StoreError> {
        let Some(raw) = self.meta_get(RETIRED_KEY)? else {
            return Ok(RetiredContent::default());
        };
        let value: Value = serde_json::from_str(&raw).map_err(StoreError::invalid_data)?;
        let read = |key: &str| -> HashSet<String> {
            value
                .get(key)
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        };
        Ok(RetiredContent {
            assets: read("assets"),
            events: read("events"),
            drafts: read("drafts"),
        })
    }

    /// `BEGIN IMMEDIATE` + 提交/回滚（`store.ts` 的显式事务写法）。
    fn with_immediate<T>(
        &self,
        work: impl FnOnce(&Connection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        self.db
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(StoreError::database)?;
        match work(&self.db) {
            Ok(value) => match self.db.execute_batch("COMMIT") {
                Ok(()) => Ok(value),
                Err(error) => {
                    let _ = self.db.execute_batch("ROLLBACK");
                    Err(StoreError::database(error))
                }
            },
            Err(error) => {
                let _ = self.db.execute_batch("ROLLBACK");
                Err(error)
            }
        }
    }
}

/// 已退役内容（`retired-content:v1`）。
#[derive(Debug, Default)]
struct RetiredContent {
    assets: HashSet<String>,
    events: HashSet<String>,
    drafts: HashSet<String>,
}

/// `assets` 行 id 的宽松规则：`/^[a-f0-9-]{36}$/i`（`store.ts:117`）。
fn is_asset_id(id: &str) -> bool {
    id.len() == 36
        && id
            .bytes()
            .all(|byte| byte == b'-' || byte.is_ascii_hexdigit())
}

/// 缩略图文件名：`foo.mp4` → `foo.thumb.png`（同 `file.replace(/\.[^.]+$/, '.thumb.png')`）。
fn thumbnail_name(file: &str) -> String {
    match file.rfind('.') {
        Some(index) if index > 0 && index + 1 < file.len() && !file[index + 1..].contains('.') => {
            format!("{}.thumb.png", &file[..index])
        }
        _ => file.to_string(),
    }
}

/// 路径转 SQLite 文本（Windows 路径按 UTF-8 传递；无法表示时退回 `to_string_lossy`）。
fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// 副本模式：首次打开时从主库做一致性快照（`VACUUM INTO`，含 WAL 已提交内容）。
fn ensure_copy(root: &Path, copy: &Path, refresh: bool) -> Result<(), StoreError> {
    if copy.exists() && !refresh {
        return Ok(());
    }
    if copy.exists() {
        std::fs::remove_file(copy)
            .map_err(|error| StoreError::new("io_error", format!("无法重建验证副本：{error}")))?;
        for suffix in ["-wal", "-shm"] {
            let side = PathBuf::from(format!("{}{suffix}", copy.display()));
            let _ = std::fs::remove_file(side);
        }
    }
    let primary = root.join(PRIMARY_DB_FILE);
    if !primary.exists() {
        return Ok(());
    }
    let source = Connection::open_with_flags(&primary, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(StoreError::database)?;
    source
        .execute("VACUUM INTO ?1", [path_text(copy)])
        .map_err(StoreError::database)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use contracts::DesktopItem;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "store-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn open_primary(root: &Path) -> Store {
        Store::open_with(root, StoreOptions::primary()).unwrap()
    }

    fn video_id() -> String {
        "123e4567-e89b-12d3-a456-426614174000".to_string()
    }

    fn image_id() -> String {
        "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".to_string()
    }

    /// 写一个真实存在的素材文件 + assets 行（与 TS `importFile` 落库后的形状一致）。
    fn seed_asset(
        store: &Store,
        id: &str,
        file: &str,
        kind: &str,
        name: &str,
        duration_ms: Option<i64>,
    ) {
        std::fs::write(store.root().join("assets").join(file), b"fake-media").unwrap();
        let asset = json!({
            "id": id,
            "name": name,
            "kind": kind,
            "createdAt": "2026-11-28T10:00:00.000Z",
            "bytes": 10,
            "width": if kind == "audio" { 0 } else { 1920 },
            "height": if kind == "audio" { 0 } else { 1080 },
            "durationMs": duration_ms,
            "url": format!("too-asset://media/{id}"),
            "thumbnail": format!("too-asset://media/{id}/thumb"),
            "source": "import"
        });
        let connection = Connection::open(store.path()).unwrap();
        connection
            .execute(
                "INSERT OR REPLACE INTO assets VALUES (?1, ?2, ?3)",
                params![id, file, serde_json::to_string(&asset).unwrap()],
            )
            .unwrap();
    }

    fn minimal_event(asset: &str) -> Value {
        json!({
            "id": "cccccccc-dddd-4eee-8fff-aaaaaaaaaaaa",
            "name": "测试演出",
            "assetId": asset,
            "durationMs": 3000,
            "actions": [],
            "fit": "cover",
            "muted": true
        })
    }

    fn wallpapers_state(store: &Store) -> DesktopState {
        let mut state = store.desktop_state().unwrap();
        state.profiles.wallpaper.playlists[0].name = "我的壁纸（P2）".into();
        state
    }

    #[test]
    fn schema_gate_accepts_1_to_7_and_writes_7_with_backup() {
        for version in ["1", "2", "3", "4", "5", "6"] {
            let root = temp_dir(&format!("schema-old-{version}"));
            {
                let connection = Connection::open(root.join(PRIMARY_DB_FILE)).unwrap();
                connection
                    .execute_batch("CREATE TABLE meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);")
                    .unwrap();
                connection
                    .execute("INSERT INTO meta VALUES ('schema', ?1)", [version])
                    .unwrap();
                connection
                    .execute("INSERT INTO meta VALUES ('custom','keep')", [])
                    .unwrap();
            }
            let store = open_primary(&root);
            assert_eq!(store.meta_get("schema").unwrap().as_deref(), Some("7"));
            assert_eq!(store.meta_get("custom").unwrap().as_deref(), Some("keep"));
            let backup = root.join(SCHEMA_BACKUP_FILE);
            assert!(backup.exists(), "旧库升级前应有备份（schema={version}）");
            let backup_db = Connection::open(&backup).unwrap();
            let backed: String = backup_db
                .query_row("SELECT value FROM meta WHERE key='schema'", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(&backed, version, "备份保留升级前版本");
            drop(store);
            let _ = std::fs::remove_dir_all(root);
        }

        let root = temp_dir("schema-7");
        {
            let store = open_primary(&root);
            assert_eq!(store.meta_get("schema").unwrap().as_deref(), Some("7"));
            drop(store);
        }
        assert!(
            !root.join(SCHEMA_BACKUP_FILE).exists(),
            "已是最新版本不写备份"
        );
        let _ = std::fs::remove_dir_all(root);

        let root = temp_dir("schema-missing");
        {
            let store = open_primary(&root);
            assert_eq!(store.meta_get("schema").unwrap().as_deref(), Some("7"));
            drop(store);
        }
        assert!(
            !root.join(SCHEMA_BACKUP_FILE).exists(),
            "没有版本行时按新建库处理，不写备份"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn schema_gate_rejects_0_8_and_garbage_with_ts_message() {
        for version in ["0", "8", "99", "abc", "", "7.0"] {
            let root = temp_dir(&format!(
                "schema-bad-{}",
                version.replace(|c: char| !c.is_ascii_alphanumeric(), "_")
            ));
            {
                let connection = Connection::open(root.join(PRIMARY_DB_FILE)).unwrap();
                connection
                    .execute_batch("CREATE TABLE meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);")
                    .unwrap();
                connection
                    .execute("INSERT INTO meta VALUES ('schema', ?1)", [version])
                    .unwrap();
            }
            let error = match Store::open_with(&root, StoreOptions::primary()) {
                Ok(_) => panic!("schema={version:?} 应被拒绝"),
                Err(error) => error,
            };
            assert_eq!(error.code, CODE_DATABASE_VERSION, "schema={version:?}");
            assert_eq!(error.message, MSG_DATABASE_VERSION);
            // 被拒绝时不能改写原值（TS 在写 7 之前抛错）。
            let connection = Connection::open(root.join(PRIMARY_DB_FILE)).unwrap();
            let stored: String = connection
                .query_row("SELECT value FROM meta WHERE key='schema'", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(stored, version);
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn settings_round_trip_and_asset_preflight() {
        let root = temp_dir("settings");
        let store = open_primary(&root);
        assert_eq!(store.settings().unwrap(), Settings::default());

        seed_asset(&store, &image_id(), "image.png", "image", "图片", None);
        let mut settings = Settings::default();
        settings.volume = 37;
        settings.rotation_ids = vec![image_id()];
        settings.rotation_minutes = 5.0;
        settings.reduce_motion = true;
        store.save_settings(&settings).unwrap();
        assert_eq!(store.settings().unwrap(), settings);

        let mut missing = settings.clone();
        missing.wallpaper_id = Some(video_id());
        let error = store.save_settings(&missing).unwrap_err();
        assert_eq!(error.code, CODE_ASSET_MISSING);
        assert_eq!(error.message, MSG_ASSET_MISSING);
        // 失败不写入：仍是上一份设置。
        assert_eq!(store.settings().unwrap(), settings);

        let mut invalid = settings.clone();
        invalid.volume = 101;
        assert!(store.save_settings(&invalid).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn default_desktop_state_matches_store_ts() {
        let root = temp_dir("state-default");
        let store = open_primary(&root);
        let state = store.desktop_state().unwrap();
        assert_eq!(state.version, 1);
        assert_eq!(state.catalog_version, 0);
        assert_eq!(state.active_mode, None);
        assert_eq!(state.selected_outfit_id, "shirt-v1");
        assert!(state.interaction_widget.enabled);
        assert!(state.interaction_widget.position.is_none());
        assert_eq!(state.profiles.wallpaper.playlists.len(), 1);
        assert_eq!(state.profiles.wallpaper.playlists[0].name, "我的壁纸");
        assert_eq!(state.profiles.tuling.playlists[0].name, "衬衣 · 日常");
        assert!(contracts::is_uuid(
            &state.profiles.wallpaper.playlists[0].id
        ));
        assert!(contracts::is_uuid(&state.profiles.tuling.playlists[0].id));
        // 读取默认状态不落盘（TS 也是这样；`DesktopPlayback.snapshot()` 才保存）。
        assert!(store.meta_get(DESKTOP_STATE_KEY).unwrap().is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn desktop_round_trip_and_wallpaper_playlist_constraint() {
        let root = temp_dir("state-roundtrip");
        let store = open_primary(&root);
        seed_asset(&store, &image_id(), "image.png", "image", "图片", None);
        let mut state = wallpapers_state(&store);
        state.profiles.wallpaper.playlists[0]
            .items
            .push(DesktopItem::asset(image_id()));
        state.profiles.wallpaper.playlists[0].name = "  我的壁纸（P2）  ".into();
        state.favorite_outfit_ids.push("shirt-v1".into());
        state.outfit_assignments.push(contracts::OutfitAssignment {
            item: DesktopItem::asset(image_id()),
            outfit_id: Some("custom-09e16749-ca97-49c8-9927-30273277291b".into()),
        });
        state.character_asset_ids.push(image_id());
        let saved = store.save_desktop_state(&state).unwrap();
        assert_eq!(saved.profiles.wallpaper.playlists[0].name, "我的壁纸（P2）");
        assert_eq!(store.settings().unwrap().wallpaper_id, None);

        let loaded = store.desktop_state().unwrap();
        assert_eq!(
            loaded.profiles.wallpaper.playlists[0].name,
            "我的壁纸（P2）"
        );
        assert_eq!(loaded.profiles.wallpaper.playlists[0].items.len(), 1);
        assert_eq!(loaded.favorite_outfit_ids, vec!["shirt-v1"]);
        assert_eq!(loaded.character_asset_ids, vec![image_id()]);
        assert_eq!(store.meta_get(SETTINGS_KEY).unwrap().is_some(), true);

        let mut illegal = loaded.clone();
        illegal.profiles.wallpaper.playlists[0]
            .items
            .push(DesktopItem {
                kind: ItemKind::Event,
                id: video_id(),
            });
        let before = store.meta_rows().unwrap();
        let error = store.save_desktop_state(&illegal).unwrap_err();
        assert_eq!(error.code, CODE_INVALID_PLAYLIST);
        assert_eq!(error.message, MSG_WALLPAPER_PLAYLIST_EVENT);
        assert_eq!(store.meta_rows().unwrap(), before, "拒绝时整体不写入");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn desktop_state_drops_legacy_idle_asset_ids() {
        let root = temp_dir("legacy");
        let store = open_primary(&root);
        let mut state = store.desktop_state().unwrap();
        let mut value = serde_json::to_value(&state).unwrap();
        value["interactionWidget"]["idleAssetIds"] = json!([image_id()]);
        store
            .meta_set(DESKTOP_STATE_KEY, &serde_json::to_string(&value).unwrap())
            .unwrap();
        let loaded = store.desktop_state().unwrap();
        assert_eq!(loaded.interaction_widget, state.interaction_widget);
        // 落盘时清理后的结构被保留（回到 save 后不再有 idleAssetIds）。
        state.profiles.wallpaper.playlists[0].name = "x".into();
        store.save_desktop_state(&state).unwrap();
        let saved: Value =
            serde_json::from_str(&store.meta_get(DESKTOP_STATE_KEY).unwrap().unwrap()).unwrap();
        assert!(saved["interactionWidget"].get("idleAssetIds").is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn transaction_rolls_back_settings_when_state_write_fails() {
        let root = temp_dir("rollback");
        let store = open_primary(&root);
        let mut state = store.desktop_state().unwrap();
        state.profiles.wallpaper.settings.volume = 55;
        state.profiles.wallpaper.playlists[0].name = "回滚前".into();
        let before = store.meta_rows().unwrap();
        store.fail_next_state_write();
        let error = store.save_desktop_state(&state).unwrap_err();
        assert_eq!(error.code, "test_failure");
        let after = store.meta_rows().unwrap();
        assert_eq!(after, before, "settings 与 desktop 状态都必须回滚");
        // 再保存一次成功，说明连接没有卡在事务里。
        state.profiles.wallpaper.playlists[0].name = "回滚后".into();
        store.save_desktop_state(&state).unwrap();
        assert_eq!(
            store.desktop_state().unwrap().profiles.wallpaper.playlists[0].name,
            "回滚后"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn meta_keys_are_all_preserved_across_writes() {
        let root = temp_dir("meta-keys");
        let store = open_primary(&root);
        for (key, value) in [
            ("builtin-event:abc", "installed"),
            ("builtin-final-current", "{\"release\":\"r1\"}"),
            ("builtin-choreography:default-skin-r618-v2", "{}"),
            (
                "retired-content:v1",
                "{\"assets\":[],\"events\":[],\"drafts\":[]}",
            ),
            ("replace-final-content-request:v1", "{\"release\":\"r1\"}"),
        ] {
            store.meta_set(key, value).unwrap();
        }
        let before = store.meta_keys().unwrap();
        let state = wallpapers_state(&store);
        store.save_desktop_state(&state).unwrap();
        let after = store.meta_keys().unwrap();
        for key in &before {
            assert!(after.contains(key), "meta 键 {key} 必须保留");
        }
        let mut expected = before.clone();
        expected.push(SETTINGS_KEY.to_string());
        expected.push(DESKTOP_STATE_KEY.to_string());
        expected.sort();
        expected.dedup();
        assert_eq!(after, expected, "只新增 settings / desktop-playback:v1");
        assert_eq!(
            store.meta_get("builtin-event:abc").unwrap().as_deref(),
            Some("installed")
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn draft_save_delete_and_publish_revision_numbers() {
        let root = temp_dir("publish");
        let store = open_primary(&root);
        seed_asset(
            &store,
            &video_id(),
            "video.mp4",
            "video",
            "视频",
            Some(5000),
        );
        let spec = minimal_event(&video_id());
        store.save_draft(&spec).unwrap();
        let drafts = store.drafts(false).unwrap();
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0].spec, spec);

        let first = store.publish(&spec).unwrap();
        assert_eq!(first.revision, 1);
        assert!(contracts::is_uuid(&first.revision_id));
        assert_eq!(first.published_at.len(), 24);
        let mut renamed = spec.clone();
        renamed["name"] = json!("测试演出 2");
        let second = store.publish(&renamed).unwrap();
        assert_eq!(second.revision, 2);
        // 最新在前（rowid DESC）。
        let published = store.published(false).unwrap();
        assert_eq!(published.len(), 2);
        assert_eq!(published[0].revision, 2);
        assert_eq!(published[0].spec["name"], "测试演出 2");
        // 版本不可变：第一条仍是第一次发布的内容。
        assert_eq!(published[1].revision, 1);
        assert_eq!(published[1].spec["name"], "测试演出");
        assert_eq!(store.revision(&first.revision_id).unwrap().revision, 1);
        let missing = store.revision(&contracts::new_uuid()).unwrap_err();
        assert_eq!(missing.code, CODE_EVENT_MISSING);
        assert_eq!(missing.message, MSG_REVISION_MISSING);

        store.delete_draft(&first.revision_id).unwrap(); // 不存在也算成功
        let id = spec["id"].as_str().unwrap();
        store.delete_draft(id).unwrap();
        assert!(store.drafts(false).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn publish_rejects_non_video_and_missing_asset() {
        let root = temp_dir("publish-reject");
        let store = open_primary(&root);
        seed_asset(&store, &image_id(), "image.png", "image", "图片", None);
        let mut spec = minimal_event(&image_id());
        let error = store.publish(&spec).unwrap_err();
        assert_eq!(error.code, CODE_INVALID_MEDIA);
        assert_eq!(error.message, MSG_VIDEO_ONLY);
        spec["assetId"] = json!(video_id());
        let error = store.publish(&spec).unwrap_err();
        assert_eq!(error.code, CODE_ASSET_MISSING);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn asset_usage_reports_lists_current_and_playing() {
        let root = temp_dir("usage");
        let store = open_primary(&root);
        seed_asset(&store, &image_id(), "image.png", "image", "图片", None);
        seed_asset(
            &store,
            &video_id(),
            "video.mp4",
            "video",
            "视频",
            Some(5000),
        );
        let spec = minimal_event(&video_id());
        store.save_draft(&spec).unwrap();
        store.publish(&spec).unwrap();

        let mut state = wallpapers_state(&store);
        state.profiles.wallpaper.playlists[0]
            .items
            .push(DesktopItem::asset(image_id()));
        state.profiles.tuling.current = Some(DesktopItem::asset(video_id()));
        state.active_mode = Some(contracts::DesktopMode::Wallpaper);
        state.profiles.wallpaper.current = Some(DesktopItem::asset(image_id()));
        state.character_asset_ids.push(image_id());
        store.save_desktop_state(&state).unwrap();

        let image = store.asset_usage(&image_id()).unwrap();
        assert!(image.events.is_empty());
        assert!(image.drafts.is_empty());
        assert!(image.wallpaper);
        assert!(image.tuling, "日常素材/图零零当前内容都算使用");
        assert!(image.playing);

        let video = store.asset_usage(&video_id()).unwrap();
        assert_eq!(video.events, vec!["测试演出"]);
        assert_eq!(video.drafts, vec!["测试演出"]);
        assert!(!video.wallpaper);
        assert!(video.tuling);
        assert!(!video.playing, "非活动模式的内容不算正在播放");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn retired_content_is_filtered_but_kept_in_include_retired() {
        let root = temp_dir("retired");
        let store = open_primary(&root);
        seed_asset(
            &store,
            &video_id(),
            "video.mp4",
            "video",
            "视频",
            Some(5000),
        );
        let spec = minimal_event(&video_id());
        store.save_draft(&spec).unwrap();
        store.publish(&spec).unwrap();
        store
            .meta_set(
                RETIRED_KEY,
                &json!({"assets":[video_id()],"events":[spec["id"]],"drafts":[spec["id"]]})
                    .to_string(),
            )
            .unwrap();
        assert!(store.assets(false).unwrap().is_empty());
        assert_eq!(store.assets(true).unwrap().len(), 1);
        assert!(store.drafts(false).unwrap().is_empty());
        assert_eq!(store.drafts(true).unwrap().len(), 1);
        assert!(store.published(false).unwrap().is_empty());
        assert_eq!(store.published(true).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn copy_target_is_isolated_from_primary() {
        let root = temp_dir("copy-target");
        {
            let store = open_primary(&root);
            let mut settings = Settings::default();
            settings.volume = 11;
            store.save_settings(&settings).unwrap();
            drop(store);
        }
        let primary_bytes = std::fs::read(root.join(PRIMARY_DB_FILE)).unwrap();
        {
            let copy = Store::open_with(&root, StoreOptions::copy()).unwrap();
            assert_eq!(copy.write_target(), WriteTarget::Copy);
            assert!(root.join(COPY_DB_FILE).exists());
            assert_eq!(copy.settings().unwrap().volume, 11);
            let mut settings = Settings::default();
            settings.volume = 22;
            copy.save_settings(&settings).unwrap();
            drop(copy);
            let reopened = Store::open_with(&root, StoreOptions::copy()).unwrap();
            assert_eq!(reopened.settings().unwrap().volume, 22);
        }
        // 主库未被动过（逐字节相同）。
        assert_eq!(
            std::fs::read(root.join(PRIMARY_DB_FILE)).unwrap(),
            primary_bytes
        );
        let primary = open_primary(&root);
        assert_eq!(primary.settings().unwrap().volume, 11);
        drop(primary);
        // 刷新副本后回到主库内容。
        let refreshed =
            Store::open_with(&root, StoreOptions::copy().with_refresh_copy(true)).unwrap();
        assert_eq!(refreshed.settings().unwrap().volume, 11);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn write_target_env_switch_parsing() {
        assert_eq!(WriteTarget::from_value(None), WriteTarget::Primary);
        assert_eq!(WriteTarget::from_value(Some("")), WriteTarget::Primary);
        assert_eq!(
            WriteTarget::from_value(Some("primary")),
            WriteTarget::Primary
        );
        assert_eq!(WriteTarget::from_value(Some("COPY")), WriteTarget::Copy);
        assert_eq!(WriteTarget::from_value(Some(" copy ")), WriteTarget::Copy);
        assert_eq!(WriteTarget::from_value(Some("other")), WriteTarget::Primary);
    }

    #[test]
    fn snapshot_has_p2_shape() {
        let root = temp_dir("snapshot");
        let store = open_primary(&root);
        seed_asset(&store, &image_id(), "image.png", "image", "图片", None);
        let state = wallpapers_state(&store);
        store.save_desktop_state(&state).unwrap();
        let snapshot = store.snapshot().unwrap();
        let value = serde_json::to_value(&snapshot).unwrap();
        let mut keys = value
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        keys.sort();
        assert_eq!(
            keys,
            vec!["assets", "desktop", "drafts", "published", "settings"]
        );
        assert_eq!(value["desktop"]["version"], 1);
        assert_eq!(value["settings"]["wallpaperLayout"], "single");
        let _ = std::fs::remove_dir_all(root);
    }

    /// 真实库路径：`<repo>/../TooDesktop/.data/app/too-desktop.sqlite`。
    fn real_database() -> Option<PathBuf> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .join("TooDesktop/.data/app")
            .join(PRIMARY_DB_FILE);
        path.is_file().then_some(path)
    }

    fn copy_real_database(root: &Path) -> bool {
        let Some(source) = real_database() else {
            eprintln!("跳过：没有找到真实库样本（只读语料）");
            return false;
        };
        std::fs::copy(source, root.join(PRIMARY_DB_FILE)).unwrap();
        true
    }

    #[test]
    fn round_trip_real_database_copy_read_all_tables_write_and_reread() {
        let root = temp_dir("real-roundtrip");
        if !copy_real_database(&root) {
            let _ = std::fs::remove_dir_all(root);
            return;
        }
        let source_meta = {
            let source = Connection::open(root.join(PRIMARY_DB_FILE)).unwrap();
            let mut statement = source.prepare("SELECT key FROM meta ORDER BY key").unwrap();
            statement
                .query_map([], |row| row.get::<_, String>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        let before = {
            let store = open_primary(&root);
            let before = store.meta_rows().unwrap();
            // 读全部表：空表也应成功。
            assert!(store.assets(true).unwrap().len() >= store.assets(false).unwrap().len());
            store.drafts(true).unwrap();
            store.published(true).unwrap();
            assert_eq!(store.integrity_check().unwrap(), "ok");
            seed_asset(&store, &image_id(), "image.png", "image", "图片", None);
            seed_asset(
                &store,
                &video_id(),
                "video.mp4",
                "video",
                "视频",
                Some(5000),
            );
            before
        };

        let store = open_primary(&root);
        let mut settings = store.settings().unwrap();
        settings.volume = 42;
        settings.rotation_ids = vec![image_id()];
        settings.rotation_minutes = 10.0;
        settings.reduce_motion = true;
        store.save_settings(&settings).unwrap();

        let mut state = store.desktop_state().unwrap();
        state.profiles.wallpaper.playlists[0].name = "我的壁纸（P2 round-trip）".into();
        state.profiles.wallpaper.playlists[0]
            .items
            .push(DesktopItem::asset(image_id()));
        state.profiles.wallpaper.settings = settings.clone();
        state.favorite_outfit_ids = vec!["shirt-v1".into()];
        state.custom_outfits.push(contracts::CustomOutfit {
            id: "custom-09e16749-ca97-49c8-9927-30273277291b".into(),
            name: " 自定义装扮 ".into(),
            asset_id: image_id(),
            character_id: "tuling".into(),
        });
        state.selected_outfit_id = "custom-09e16749-ca97-49c8-9927-30273277291b".into();
        state.outfit_assignments.push(contracts::OutfitAssignment {
            item: DesktopItem::asset(image_id()),
            outfit_id: Some("custom-09e16749-ca97-49c8-9927-30273277291b".into()),
        });
        state.character_asset_ids = vec![image_id()];
        let saved = store.save_desktop_state(&state).unwrap();
        assert_eq!(saved.custom_outfits[0].name, "自定义装扮");

        let spec = minimal_event(&video_id());
        store.save_draft(&spec).unwrap();
        let published = store.publish(&spec).unwrap();
        let usage = store.asset_usage(&image_id()).unwrap();
        assert!(usage.wallpaper);
        drop(store);

        // 重开再读：设置/列表/装扮归属/草稿/发布版本都还在。
        let store = open_primary(&root);
        assert_eq!(store.settings().unwrap().volume, 42);
        let state = store.desktop_state().unwrap();
        assert_eq!(
            state.profiles.wallpaper.playlists[0].name,
            "我的壁纸（P2 round-trip）"
        );
        assert_eq!(state.profiles.wallpaper.playlists[0].items.len(), 1);
        assert_eq!(
            state.profiles.wallpaper.playlists[0].items[0],
            DesktopItem::asset(image_id())
        );
        assert_eq!(
            state.selected_outfit_id,
            "custom-09e16749-ca97-49c8-9927-30273277291b"
        );
        assert_eq!(state.outfit_assignments.len(), 1);
        assert_eq!(state.custom_outfits[0].name, "自定义装扮");
        assert_eq!(store.drafts(false).unwrap().len(), 1);
        assert_eq!(store.published(false).unwrap().len(), 1);
        assert_eq!(
            store.published(false).unwrap()[0].revision_id,
            published.revision_id
        );
        assert_eq!(store.schema_version().unwrap().as_deref(), Some("7"));
        // meta 键全保留（schema 值由门升级，但键集合不变）。
        let after_keys = store.meta_keys().unwrap();
        for key in &source_meta {
            assert!(after_keys.contains(key), "meta 键 {key} 必须保留");
        }
        let after = store.meta_rows().unwrap();
        // 只有 schema（门升级）与本轮明确写入的 settings / desktop 状态允许变化；
        // 其它旧键（含内置内容标记）必须逐值保留。
        let rewritten = ["schema", SETTINGS_KEY, DESKTOP_STATE_KEY];
        for (key, value) in &before {
            if rewritten.contains(&key.as_str()) {
                continue;
            }
            assert_eq!(after.get(key), Some(value), "meta 键 {key} 值必须保留");
        }
        assert_eq!(store.integrity_check().unwrap(), "ok");
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    /// 供外部 Node（旧 Electron 的 `node:sqlite` + TS zod 契约）读取的写后数据库。
    ///
    /// 运行方式（需要显式打开，避免普通 `cargo test` 写测试产物）：
    /// `TOO_P2_FIXTURE_DIR=<dir> cargo test -- --ignored write_compat_fixture`
    #[test]
    #[ignore = "兼容性证据：设置 TOO_P2_FIXTURE_DIR 后由外部 node 读取"]
    fn write_compat_fixture() {
        let Ok(dir) = std::env::var("TOO_P2_FIXTURE_DIR") else {
            eprintln!("未设置 TOO_P2_FIXTURE_DIR，跳过");
            return;
        };
        let root = PathBuf::from(dir);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        // 真实库存在时复制一份作为 `source.sqlite`（兼容性脚本对比 meta 键）；否则从空库开始。
        let source = real_database();
        if let Some(source) = &source {
            std::fs::copy(source, root.join("source.sqlite")).unwrap();
            std::fs::copy(source, root.join(PRIMARY_DB_FILE)).unwrap();
        }

        let store = open_primary(&root);
        seed_asset(&store, &image_id(), "image.png", "image", "图片", None);
        seed_asset(
            &store,
            &video_id(),
            "video.mp4",
            "video",
            "视频",
            Some(5000),
        );
        let mut settings = store.settings().unwrap();
        settings.volume = 37;
        settings.rotation_ids = vec![image_id()];
        settings.rotation_minutes = 12.0;
        settings.reduce_motion = true;
        store.save_settings(&settings).unwrap();
        let mut state = store.desktop_state().unwrap();
        state.profiles.wallpaper.playlists[0].name = "我的壁纸（Rust 写入）".into();
        state.profiles.wallpaper.playlists[0]
            .items
            .push(DesktopItem::asset(image_id()));
        state.profiles.wallpaper.settings = settings;
        state.favorite_outfit_ids = vec!["shirt-v1".into()];
        state.custom_outfits.push(contracts::CustomOutfit {
            id: "custom-09e16749-ca97-49c8-9927-30273277291b".into(),
            name: "Rust 自定义装扮".into(),
            asset_id: image_id(),
            character_id: "tuling".into(),
        });
        state.selected_outfit_id = "custom-09e16749-ca97-49c8-9927-30273277291b".into();
        state.outfit_assignments.push(contracts::OutfitAssignment {
            item: DesktopItem::asset(image_id()),
            outfit_id: Some("custom-09e16749-ca97-49c8-9927-30273277291b".into()),
        });
        state.character_asset_ids = vec![image_id()];
        store.save_desktop_state(&state).unwrap();
        let spec = minimal_event(&video_id());
        store.save_draft(&spec).unwrap();
        store.publish(&spec).unwrap();
        let details = json!({
            "source": source.as_ref().map(|path| path.display().to_string()),
            "written": root.join(PRIMARY_DB_FILE).display().to_string(),
            "assetId": image_id(),
            "videoAssetId": video_id(),
            "draftId": spec["id"],
            "volume": 37,
            "playlistName": "我的壁纸（Rust 写入）",
            "customOutfitId": "custom-09e16749-ca97-49c8-9927-30273277291b",
            "customOutfitName": "Rust 自定义装扮",
            "favoriteOutfitIds": state.favorite_outfit_ids,
        });
        std::fs::write(
            root.join("fixture.json"),
            serde_json::to_string_pretty(&details).unwrap(),
        )
        .unwrap();
        drop(store);
        eprintln!("兼容性夹具已写入 {}", root.display());
    }
}
