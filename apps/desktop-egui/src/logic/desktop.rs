//! 桌面播放状态机 + `Application` 命令子集（P2），P4a 起 `desktop.play/stop/next`
//! 由 [`super::playback::PlaybackController`] 接到真实媒体宿主。
//!
//! 规范来源：
//! - `packages/core/desktop-playback.ts`：模式互斥、列表切换、设置轮播、装扮归属
//!   （P2 的持久化子集；真实壁纸/演出由 `playback.rs` 在 P4a 接入）。
//! - `packages/core/application.ts:142-259`：命令分发与错误码/文案；
//!   `packages/contracts/index.ts:230-301` 的命令字段。
//!
//! 状态机：`Idle → Preparing → Running → Restoring → Idle`，失败进 `Failed`。
//! `desktop.play`/`desktop.stop`/`desktop.next`/`desktop.autoplay` 与装扮应用都会经过
//! 同一组「先校验/归一化 → `BEGIN IMMEDIATE` 提交 → 成功后更新内存状态」边界。
//!
//! **与 TS 的差异（P2 边界，全部在 `docs/p2-store-report.md` 记录）**：
//! - 没有显示器服务：`wallpaperDisplayId`/布局只保存渲染进程给出的值，不校验屏幕是否存在
//!   （P4a 的 [`super::playback::DisplayProvider`] 默认一块主屏）；
//! - 没有角色目录：装扮 id 只做长度/格式校验，未知 id 不按 `outfit_missing` 拒绝；
//! - **默认无媒体宿主**：`Application::open` 用 `StateOnlyHost` 只持久化；真实桌面用
//!   `Application::open_media`（Lively + 原生运行器 + 视频面占位）；
//! - `desktop.settings` / `desktop.outfit.apply` 的媒体重应用仍在窗口层接线（P4b）；
//! - 启动恢复沿用 TS 的「不恢复自动播放/不重放互动演出」规则（`desktop-playback.ts:28-40`）。

use std::path::Path;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::api::{ApiOptions, LocalApi};
use super::assets::AssetService;
use super::characters::{
    BuiltinInfo, CharacterAppearanceArgs, CharacterDialogPort, CharacterDraftArgs,
    CharacterEnsureDefaultsArgs, CharacterGenerationArgs, CharacterIdArgs, CharacterImageArgs,
    CharacterImageUseArgs, CharacterImportArgs, CharacterLibrary, CharacterOutfitLookArgs,
    CharacterPrefsArgs, CharacterSaveArgs, CharacterVoiceSaveArgs, DesktopOutfits, LibraryAssets,
    NoCharacterDialog, MSG_REMOTE_UNAVAILABLE,
};
use super::chat::{
    self as chat_logic, ChatSessionAppendArgs, ChatSessionAttachArgs, ChatSessionCharacterArgs,
    ChatSessionListArgs, ChatSessionMessagesArgs,
};
use super::diagnostics::{collect_environment, DiagnosticLevel, DiagnosticLog, DiagnosticOptions};
use super::generation::{
    DefaultOutputImport, GenerationEvent, GenerationJob, GenerationProject, GenerationRuntime,
};
use super::memory::{
    self as memory_logic, MemoryAddArgs, MemoryApplyArgs, MemoryCharacterArgs, MemoryDiaryArgs,
    MemoryEditArgs, MemoryIdArgs, MemoryListArgs, MemoryOptionsArgs, MemoryOverviewArgs,
    MemoryPinArgs, MemoryRelationshipArgs, MemoryRestoreArgs, MemorySearchArgs, MemoryStore,
    MemoryTidyArgs, MemoryUndoArgs, MemoryUsedArgs, MemoryVectorsArgs, MemoryVectorsSaveArgs,
};
use super::playback::{MediaRuntime, PlaceholderVideoSurface, PlaybackController, SystemClock};
use super::sidecar::{
    SidecarClient, SidecarError, SidecarObserver, SidecarOptions, MAX_MESSAGE_UTF16,
};
use super::store::contracts::CODE_INVALID_REQUEST;
use super::store::contracts::{
    is_custom_outfit_id, is_uuid, spec_id, trim, CustomOutfit, DesktopItem, DesktopMode,
    DesktopPlaylist, DesktopState, ItemKind, OutfitAssignment, PlaylistOrder, PlaylistTiming,
    SettingsPatch, WallpaperAssignment, WallpaperLayout,
};
use super::store::{
    Store, StoreError, StoreOptions, CODE_BUSY, CODE_EMPTY_OUTFIT, CODE_EMPTY_PLAYLIST,
    CODE_EVENT_MISSING, CODE_INVALID_MEDIA, CODE_INVALID_PLAYLIST, CODE_LIMIT, CODE_OUTFIT_MISSING,
    CODE_PLAYLIST_MISSING, CODE_PLAYLIST_REQUIRED, MSG_EMPTY_OUTFIT, MSG_EMPTY_PLAYLIST,
    MSG_EVENT_MISSING, MSG_EVENT_TULING_ONLY, MSG_OUTFIT_DELETED, MSG_OUTFIT_IMAGE,
    MSG_OUTFIT_LIMIT, MSG_OUTFIT_PLAYING, MSG_PLAYLIST_MISSING, MSG_PLAYLIST_REQUIRED,
    MSG_WALLPAPER_NEEDS_MEDIA,
};

/// 默认装扮 id（删除自定义装扮后回到它，`desktop-playback.ts:251`）。
const DEFAULT_OUTFIT: &str = "shirt-v1";
/// 图零零列表的固定名（`desktop-playback.ts` 的「· 日常」命名）。
const DAILY_SUFFIX: &str = " · 日常";

/// 播放状态机的阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// 没有启用任何桌面。
    Idle,
    /// 正在准备切换（校验/写入前）。
    Preparing,
    /// 已启用一套桌面（P2 只持久化状态）。
    Running,
    /// 正在恢复系统桌面。
    Restoring,
    /// 上次切换失败（状态保持切换前）。
    Failed,
}

/// 桌面播放状态机（无媒体）。
#[derive(Debug, Default)]
pub struct DesktopPlayback {
    phase: Option<Phase>,
    state: Option<DesktopState>,
}

impl DesktopPlayback {
    /// 新建（首次命令时从库里加载并清洗）。
    pub fn new() -> Self {
        Self::default()
    }

    /// 当前阶段（未初始化时 `None`）。
    pub fn phase(&self) -> Option<Phase> {
        self.phase
    }

    /// 当前活动模式。
    pub fn active_mode(&self) -> Option<DesktopMode> {
        self.state.as_ref().and_then(|state| state.active_mode)
    }

    /// 当前内容（活动模式的那一套）。
    pub fn current(&self) -> Option<&DesktopItem> {
        let state = self.state.as_ref()?;
        state
            .active_mode
            .and_then(|mode| state.profiles.get(mode).current.as_ref())
    }

    /// 首次使用时加载并清洗状态（`desktop-playback.ts:28-40`）：
    /// 重启后不恢复自动播放、不重放互动演出；已保存的日常壁纸仍恢复。
    pub fn init(&mut self, store: &Store) -> Result<(), StoreError> {
        if self.state.is_some() {
            return Ok(());
        }
        let mut state = store.desktop_state()?;
        for profile in [&mut state.profiles.wallpaper, &mut state.profiles.tuling] {
            profile.auto_play = false;
            if profile
                .current
                .as_ref()
                .is_some_and(|item| item.kind == ItemKind::Event)
            {
                profile.current = profile
                    .settings
                    .wallpaper_id
                    .as_ref()
                    .map(|id| DesktopItem::asset(id.clone()));
            }
        }
        let saved = store.save_desktop_state(&state)?;
        self.phase = Some(if saved.active_mode.is_some() {
            Phase::Running
        } else {
            Phase::Idle
        });
        self.state = Some(saved);
        Ok(())
    }

    /// 初始化后的内存状态（测试/诊断用）。
    pub fn state(&self) -> Option<&DesktopState> {
        self.state.as_ref()
    }

    fn require_state(&self) -> Result<DesktopState, StoreError> {
        self.state
            .clone()
            .ok_or_else(|| StoreError::new(CODE_INVALID_REQUEST, "桌面状态尚未初始化"))
    }

    fn commit(&mut self, store: &Store, state: DesktopState) -> Result<DesktopState, StoreError> {
        let saved = store.save_desktop_state(&state)?;
        self.state = Some(saved.clone());
        Ok(saved)
    }

    /// 在桌面状态上读一次（首次调用先加载；不落盘）。
    ///
    /// 角色库（P6）的装扮端口用它与播放命令共享同一份缓存状态。
    pub fn read_state<R>(
        &mut self,
        store: &Store,
        read: impl FnOnce(&DesktopState) -> R,
    ) -> Result<R, StoreError> {
        self.init(store)?;
        let state = self
            .state
            .as_ref()
            .ok_or_else(|| StoreError::new(CODE_INVALID_REQUEST, "桌面状态尚未初始化"))?;
        Ok(read(state))
    }

    /// 在桌面状态上改一次并提交（成功才落盘；返回归一化后的状态值）。
    ///
    /// 角色库（P6）的装扮增删走这里，避免与播放状态机的内存缓存分叉。
    pub fn with_state<R>(
        &mut self,
        store: &Store,
        change: impl FnOnce(&mut DesktopState) -> Result<R, StoreError>,
    ) -> Result<R, StoreError> {
        self.init(store)?;
        let mut state = self.require_state()?;
        let outcome = change(&mut state)?;
        self.commit(store, state)?;
        Ok(outcome)
    }

    /// `desktop.play`（`desktop-playback.ts:107-154`；不含媒体）：
    /// 校验内容 → 切换活动模式 → 设当前项/壁纸字段/自动播放 → 事务提交。
    pub fn play(
        &mut self,
        store: &Store,
        mode: DesktopMode,
        item: Option<DesktopItem>,
        auto_play: Option<bool>,
    ) -> Result<(), StoreError> {
        self.init(store)?;
        let mut state = self.require_state()?;
        let before_mode = state.active_mode;
        let chosen = match item {
            Some(item) => Some(item),
            None => {
                let profile = state.profiles.get(mode);
                let list = profile.playlist(&profile.selected_playlist_id);
                list.and_then(|playlist| playlist.items.first().cloned())
                    .or_else(|| profile.current.clone())
            }
        };
        let Some(chosen) = chosen else {
            return Err(StoreError::new(CODE_EMPTY_PLAYLIST, MSG_EMPTY_PLAYLIST));
        };
        validate_item(store, mode, &chosen)?;
        state.active_mode = Some(mode);
        if let Some(previous) = before_mode.filter(|previous| *previous != mode) {
            state.profiles.get_mut(previous).auto_play = false;
        }
        let is_asset = chosen.kind == ItemKind::Asset;
        {
            let profile = state.profiles.get_mut(mode);
            profile.auto_play = auto_play.unwrap_or(profile.auto_play);
            profile.current = Some(chosen.clone());
            if is_asset {
                // `desktop-playback.ts:142`：壁纸项会同步旧 settings 字段。
                profile.settings.paused = false;
                profile.settings.wallpaper_id = Some(chosen.id.clone());
            }
        }
        if mode == DesktopMode::Tuling
            && is_asset
            && !state.character_asset_ids.iter().any(|id| id == &chosen.id)
        {
            state.character_asset_ids.push(chosen.id.clone());
        }
        self.phase = Some(Phase::Preparing);
        match self.commit(store, state) {
            Ok(_) => {
                self.phase = Some(Phase::Running);
                Ok(())
            }
            Err(error) => {
                self.phase = Some(Phase::Failed);
                Err(error)
            }
        }
    }

    /// `desktop.stop`（`desktop-playback.ts:158`）：清活动模式与两套自动播放。
    pub fn stop(&mut self, store: &Store) -> Result<(), StoreError> {
        self.init(store)?;
        let mut state = self.require_state()?;
        self.phase = Some(Phase::Restoring);
        state.active_mode = None;
        for profile in [&mut state.profiles.wallpaper, &mut state.profiles.tuling] {
            profile.auto_play = false;
        }
        match self.commit(store, state) {
            Ok(_) => {
                self.phase = Some(Phase::Idle);
                Ok(())
            }
            Err(error) => {
                self.phase = Some(Phase::Failed);
                Err(error)
            }
        }
    }

    /// `desktop.next`（`desktop-playback.ts:210-216`）。
    pub fn next(
        &mut self,
        store: &Store,
        mode: DesktopMode,
        direction: NextDirection,
    ) -> Result<(), StoreError> {
        let (item, auto_play) = self.next_target(store, mode, direction)?;
        self.play(store, mode, Some(item), Some(auto_play))
    }

    /// `desktop.next` 的目标项与自动播放状态（不含媒体；命令层在选完目标后再走完整 `play`）。
    pub fn next_target(
        &mut self,
        store: &Store,
        mode: DesktopMode,
        direction: NextDirection,
    ) -> Result<(DesktopItem, bool), StoreError> {
        self.init(store)?;
        let state = self.require_state()?;
        let profile = state.profiles.get(mode);
        let list = profile
            .playlist(&profile.selected_playlist_id)
            .ok_or_else(|| StoreError::new(CODE_PLAYLIST_MISSING, MSG_PLAYLIST_MISSING))?;
        let len = list.items.len() as i64;
        if len == 0 {
            return Err(StoreError::new(CODE_EMPTY_PLAYLIST, MSG_EMPTY_PLAYLIST));
        }
        let index = profile
            .current
            .as_ref()
            .and_then(|current| list.items.iter().position(|item| item.same(current)))
            .map(|index| index as i64)
            .unwrap_or(-1);
        let target = match direction {
            NextDirection::Previous => {
                if index < 0 {
                    len - 1
                } else {
                    (index - 1 + len) % len
                }
            }
            NextDirection::Next => {
                if index < 0 {
                    0
                } else if list.order == PlaylistOrder::Shuffle && len > 1 {
                    // TS 用 Math.random()；这里用 v4 UUID 的低位作为随机源。
                    let random = uuid::Uuid::new_v4().as_u128() as i64;
                    (index + 1 + random.rem_euclid(len - 1)) % len
                } else {
                    (index + 1) % len
                }
            }
        };
        let item = list.items[target as usize].clone();
        let auto_play = profile.auto_play;
        Ok((item, auto_play))
    }

    /// 用一份已清洗的桌面状态覆盖内存/持久化状态（媒体失败回滚用，TS `rollback`）。
    pub fn restore_state(&mut self, store: &Store, state: DesktopState) -> Result<(), StoreError> {
        let saved = store.save_desktop_state(&state)?;
        self.phase = Some(if saved.active_mode.is_some() {
            Phase::Running
        } else {
            Phase::Idle
        });
        self.state = Some(saved);
        Ok(())
    }

    /// `desktop.settings`（`desktop-playback.ts:192-209`）。
    pub fn settings(
        &mut self,
        store: &Store,
        mode: DesktopMode,
        patch: &SettingsPatch,
    ) -> Result<(), StoreError> {
        self.init(store)?;
        let mut state = self.require_state()?;
        {
            let profile = state.profiles.get_mut(mode);
            let mut settings = profile.settings.clone();
            settings.apply_patch(patch);
            settings.validate()?;
            // TS 在这里调用 `validate(mode,{kind:'asset',id})`：素材必须存在且不是音频。
            for id in settings.rotation_ids.iter().chain(
                settings
                    .wallpaper_assignments
                    .iter()
                    .map(|item| &item.asset_id),
            ) {
                validate_item(store, mode, &DesktopItem::asset(id.clone()))?;
            }
            if settings.wallpaper_layout == WallpaperLayout::PerDisplay
                && settings.wallpaper_id.is_some()
                && settings.wallpaper_assignments.is_empty()
            {
                // `desktop-playback.ts:197`：分屏且未指定时用目标屏（或主屏）补一条。
                // P2 没有显示器服务：只有显式 wallpaperDisplayId 时才能补齐（P4 接入主屏）。
                if let Some(display) = &settings.wallpaper_display_id {
                    settings.wallpaper_assignments = vec![WallpaperAssignment {
                        display_id: display.clone(),
                        asset_id: settings.wallpaper_id.clone().unwrap_or_default(),
                    }];
                }
            }
            profile.settings = settings;
            if patch.rotation_ids.is_some() || patch.rotation_minutes.is_some() {
                let selected = profile.selected_playlist_id.clone();
                let settings = profile.settings.clone();
                let items = settings
                    .rotation_ids
                    .iter()
                    .map(|id| DesktopItem::asset(id.clone()))
                    .collect::<Vec<_>>();
                let interval = if settings.rotation_minutes > 0.0 {
                    ((settings.rotation_minutes * 60.0).round() as i64).max(5)
                } else {
                    300
                };
                if let Some(list) = profile.playlist_mut(&selected) {
                    list.items = items;
                    list.interval_seconds = interval;
                    list.timing = PlaylistTiming::Interval;
                }
                profile.auto_play = settings.rotation_minutes > 0.0;
            }
            if profile.settings.paused {
                profile.auto_play = false;
            }
        }
        self.commit(store, state)?;
        Ok(())
    }

    /// `desktop.playlist.save`（`desktop-playback.ts:258-261`）。
    pub fn playlist_save(
        &mut self,
        store: &Store,
        mode: DesktopMode,
        playlist: &DesktopPlaylist,
    ) -> Result<(), StoreError> {
        self.init(store)?;
        let mut playlist = playlist.clone();
        playlist.name = trim(&playlist.name).to_string();
        playlist.validate()?;
        for item in &playlist.items {
            validate_item(store, mode, item)?;
        }
        let mut state = self.require_state()?;
        let profile = state.profiles.get_mut(mode);
        match profile
            .playlists
            .iter()
            .position(|existing| existing.id == playlist.id)
        {
            Some(index) => profile.playlists[index] = playlist.clone(),
            None => {
                if profile.playlists.len() >= super::store::contracts::MAX_PLAYLISTS {
                    return Err(StoreError::new(
                        CODE_INVALID_REQUEST,
                        "播放列表数量需在 1–30 之间",
                    ));
                }
                profile.playlists.push(playlist.clone());
                profile.selected_playlist_id = playlist.id.clone();
                profile.auto_play = false;
            }
        }
        if playlist.items.is_empty() && profile.selected_playlist_id == playlist.id {
            profile.auto_play = false;
        }
        self.commit(store, state)?;
        Ok(())
    }

    /// `desktop.playlist.select`。
    pub fn playlist_select(
        &mut self,
        store: &Store,
        mode: DesktopMode,
        id: &str,
    ) -> Result<(), StoreError> {
        require_uuid(id, "id")?;
        self.init(store)?;
        let mut state = self.require_state()?;
        let profile = state.profiles.get_mut(mode);
        if !profile.playlists.iter().any(|list| list.id == id) {
            return Err(StoreError::new(CODE_PLAYLIST_MISSING, MSG_PLAYLIST_MISSING));
        }
        profile.selected_playlist_id = id.to_string();
        profile.auto_play = false;
        self.commit(store, state)?;
        Ok(())
    }

    /// `desktop.playlist.delete`。
    pub fn playlist_delete(
        &mut self,
        store: &Store,
        mode: DesktopMode,
        id: &str,
    ) -> Result<(), StoreError> {
        require_uuid(id, "id")?;
        self.init(store)?;
        let mut state = self.require_state()?;
        let profile = state.profiles.get_mut(mode);
        if profile.playlists.len() == 1 {
            return Err(StoreError::new(
                CODE_PLAYLIST_REQUIRED,
                MSG_PLAYLIST_REQUIRED,
            ));
        }
        profile.playlists.retain(|list| list.id != id);
        if profile.selected_playlist_id == id {
            profile.selected_playlist_id = profile.playlists[0].id.clone();
            profile.auto_play = false;
        }
        self.commit(store, state)?;
        Ok(())
    }

    /// `desktop.autoplay`（`desktop-playback.ts:264`）。
    pub fn autoplay(
        &mut self,
        store: &Store,
        mode: DesktopMode,
        enabled: bool,
    ) -> Result<(), StoreError> {
        self.init(store)?;
        if enabled {
            let state = self.require_state()?;
            let profile = state.profiles.get(mode);
            let in_list = profile.current.as_ref().is_some_and(|current| {
                profile
                    .playlist(&profile.selected_playlist_id)
                    .is_some_and(|list| list.items.iter().any(|item| item.same(current)))
            });
            let item = if in_list {
                profile.current.clone()
            } else {
                None
            };
            return self.play(store, mode, item, Some(true));
        }
        let mut state = self.require_state()?;
        state.profiles.get_mut(mode).auto_play = false;
        self.commit(store, state)?;
        Ok(())
    }

    /// `desktop.outfit.favorite`（`desktop-playback.ts:234`）。
    pub fn outfit_favorite(
        &mut self,
        store: &Store,
        outfit_id: &str,
        favorite: bool,
    ) -> Result<(), StoreError> {
        require_outfit_id(outfit_id)?;
        self.init(store)?;
        let mut state = self.require_state()?;
        state
            .favorite_outfit_ids
            .retain(|id| id.as_str() != outfit_id);
        if favorite {
            state.favorite_outfit_ids.push(outfit_id.to_string());
        }
        self.commit(store, state)?;
        Ok(())
    }

    /// `desktop.outfit.custom.save`（`desktop-playback.ts:235-242`）。
    pub fn outfit_custom_save(
        &mut self,
        store: &Store,
        outfit_id: Option<&str>,
        name: &str,
        asset_id: &str,
        character_id: Option<&str>,
    ) -> Result<(), StoreError> {
        let name = trim(name).to_string();
        if name.is_empty() || name.chars().count() > 30 {
            return Err(StoreError::new(
                CODE_INVALID_REQUEST,
                "装扮名需要 1–30 个字符",
            ));
        }
        if let Some(id) = outfit_id {
            if !is_custom_outfit_id(id) {
                return Err(StoreError::new(
                    CODE_INVALID_REQUEST,
                    "outfitId 需为 custom-UUID 标识",
                ));
            }
        }
        require_uuid(asset_id, "assetId")?;
        let asset = store.asset(asset_id)?;
        if super::store::contracts::asset_kind(&asset) != Some("image") {
            return Err(StoreError::new(CODE_INVALID_MEDIA, MSG_OUTFIT_IMAGE));
        }
        self.init(store)?;
        let mut state = self.require_state()?;
        if let Some(id) = outfit_id {
            if !state.custom_outfits.iter().any(|outfit| outfit.id == id) {
                return Err(StoreError::new(CODE_OUTFIT_MISSING, MSG_OUTFIT_DELETED));
            }
            for outfit in &mut state.custom_outfits {
                if outfit.id == id {
                    outfit.name = name.clone();
                    outfit.asset_id = asset_id.to_string();
                }
            }
        } else {
            if state.custom_outfits.len() >= super::store::contracts::MAX_CUSTOM_OUTFITS {
                return Err(StoreError::new(CODE_LIMIT, MSG_OUTFIT_LIMIT));
            }
            let id = format!("custom-{}", super::store::contracts::new_uuid());
            state.custom_outfits.push(CustomOutfit {
                id: id.clone(),
                name,
                asset_id: asset_id.to_string(),
                character_id: character_id
                    .filter(|value| !value.is_empty())
                    .unwrap_or(super::store::contracts::DEFAULT_CHARACTER_ID)
                    .to_string(),
            });
            state.selected_outfit_id = id;
        }
        self.commit(store, state)?;
        Ok(())
    }

    /// `desktop.outfit.custom.remove`（`desktop-playback.ts:244-252`）。
    pub fn outfit_custom_remove(
        &mut self,
        store: &Store,
        outfit_id: &str,
    ) -> Result<(), StoreError> {
        if !is_custom_outfit_id(outfit_id) {
            return Err(StoreError::new(
                CODE_INVALID_REQUEST,
                "outfitId 需为 custom-UUID 标识",
            ));
        }
        self.init(store)?;
        let mut state = self.require_state()?;
        if !state
            .custom_outfits
            .iter()
            .any(|outfit| outfit.id == outfit_id)
        {
            return Ok(());
        }
        if state.active_mode == Some(DesktopMode::Tuling) && active_outfit_id(&state) == outfit_id {
            return Err(StoreError::new(CODE_BUSY, MSG_OUTFIT_PLAYING));
        }
        state.custom_outfits.retain(|outfit| outfit.id != outfit_id);
        // 内容留在素材库，只是不再归属这套装扮。
        for assignment in &mut state.outfit_assignments {
            if assignment.outfit_id.as_deref() == Some(outfit_id) {
                assignment.outfit_id = None;
            }
        }
        state
            .favorite_outfit_ids
            .retain(|id| id.as_str() != outfit_id);
        if state.selected_outfit_id == outfit_id {
            state.selected_outfit_id = DEFAULT_OUTFIT.to_string();
        }
        self.commit(store, state)?;
        Ok(())
    }

    /// `desktop.outfit.select`。
    pub fn outfit_select(&mut self, store: &Store, outfit_id: &str) -> Result<(), StoreError> {
        require_outfit_id(outfit_id)?;
        self.init(store)?;
        let mut state = self.require_state()?;
        state.selected_outfit_id = outfit_id.to_string();
        self.commit(store, state)?;
        Ok(())
    }

    /// `desktop.outfit.assign`（`desktop-playback.ts:255`）。
    pub fn outfit_assign(
        &mut self,
        store: &Store,
        item: &DesktopItem,
        outfit_id: Option<&str>,
    ) -> Result<(), StoreError> {
        validate_item(store, DesktopMode::Tuling, item)?;
        if let Some(outfit) = outfit_id {
            require_outfit_id(outfit)?;
        }
        self.init(store)?;
        let mut state = self.require_state()?;
        state
            .outfit_assignments
            .retain(|assignment| !assignment.item.same(item));
        state.outfit_assignments.push(OutfitAssignment {
            item: item.clone(),
            outfit_id: outfit_id.map(str::to_string),
        });
        if item.kind == ItemKind::Asset
            && !state.character_asset_ids.iter().any(|id| id == &item.id)
        {
            state.character_asset_ids.push(item.id.clone());
        }
        self.commit(store, state)?;
        Ok(())
    }

    /// `desktop.outfit.apply`（`desktop-playback.ts:112-124,155-157`；P2 只提交状态）。
    ///
    /// 日常素材按显式归属解析（`outfitAssignments`）。内置装扮的默认归属需要角色目录，
    /// 属 P4/P6；P2 对没有显式归属的装扮返回 `empty_outfit`（不破坏当前列表）。
    pub fn outfit_apply(
        &mut self,
        store: &Store,
        outfit_id: &str,
        target: &ApplyTarget,
    ) -> Result<(), StoreError> {
        require_outfit_id(outfit_id)?;
        if let ApplyTarget::Single { display_id } = target {
            require_text(display_id, 1, 100, "displayId")?;
        }
        self.init(store)?;
        let mut state = self.require_state()?;
        // 解析本套装扮的日常：显式归属 + 非音频素材（`desktop-playback.ts:115`）。
        let mut daily = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for asset in store.assets(false)? {
            let Some(id) = super::store::contracts::asset_id(&asset) else {
                continue;
            };
            if !seen.insert(id.to_string()) {
                continue;
            }
            if super::store::contracts::asset_kind(&asset) == Some("audio") {
                continue;
            }
            let owned = state.outfit_assignments.iter().any(|assignment| {
                assignment.item.kind == ItemKind::Asset
                    && assignment.item.id == id
                    && assignment.outfit_id.as_deref() == Some(outfit_id)
            });
            if !owned {
                continue;
            }
            validate_item(store, DesktopMode::Tuling, &DesktopItem::asset(id))?;
            daily.push(DesktopItem::asset(id));
        }
        if daily.is_empty() {
            return Err(StoreError::new(CODE_EMPTY_OUTFIT, MSG_EMPTY_OUTFIT));
        }
        let outfit_name = state
            .custom_outfits
            .iter()
            .find(|outfit| outfit.id == outfit_id)
            .map(|outfit| outfit.name.clone());
        let profile = state.profiles.get_mut(DesktopMode::Tuling);
        let selected = profile.selected_playlist_id.clone();
        if let Some(list) = profile.playlist_mut(&selected) {
            if let Some(name) = outfit_name {
                list.name = format!("{name}{DAILY_SUFFIX}");
            }
            list.items = daily.clone();
            list.order = PlaylistOrder::Sequence;
            list.timing = PlaylistTiming::Duration;
        }
        profile.settings.wallpaper_layout = match target {
            ApplyTarget::Single { .. } => WallpaperLayout::Single,
            ApplyTarget::Duplicate => WallpaperLayout::Duplicate,
        };
        if let ApplyTarget::Single { display_id } = target {
            profile.settings.wallpaper_display_id = Some(display_id.clone());
        }
        profile.settings.wallpaper_assignments = Vec::new();
        profile.settings.rotation_ids = Vec::new();
        profile.settings.rotation_minutes = 0.0;
        profile.auto_play = true;
        profile.current = daily.first().cloned();
        state.active_mode = Some(DesktopMode::Tuling);
        state.profiles.get_mut(DesktopMode::Wallpaper).auto_play = false;
        if let Some(first) = daily.first() {
            if !state.character_asset_ids.iter().any(|id| id == &first.id) {
                state.character_asset_ids.push(first.id.clone());
            }
        }
        self.phase = Some(Phase::Preparing);
        match self.commit(store, state) {
            Ok(_) => {
                self.phase = Some(Phase::Running);
                Ok(())
            }
            Err(error) => {
                self.phase = Some(Phase::Failed);
                Err(error)
            }
        }
    }
}

/// `desktop.next` 的方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NextDirection {
    /// 下一项。
    Next,
    /// 上一项。
    Previous,
}

/// `desktop.outfit.apply` 的目标（`contracts/index.ts:268-271`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "lowercase")]
pub enum ApplyTarget {
    /// 指定一块屏幕。
    Single {
        /// 显示器 id。
        #[serde(rename = "displayId")]
        display_id: String,
    },
    /// 复制到全部屏幕。
    Duplicate,
}

fn require_uuid(value: &str, field: &str) -> Result<(), StoreError> {
    if is_uuid(value) {
        Ok(())
    } else {
        Err(StoreError::new(
            CODE_INVALID_REQUEST,
            format!("请求参数不正确：{field} 不是有效的 UUID"),
        ))
    }
}

fn require_text(value: &str, min: usize, max: usize, field: &str) -> Result<(), StoreError> {
    let length = value.chars().count();
    if length < min || length > max {
        Err(StoreError::new(
            CODE_INVALID_REQUEST,
            format!("请求参数不正确：{field} 长度需在 {min}–{max} 之间"),
        ))
    } else {
        Ok(())
    }
}

fn require_outfit_id(value: &str) -> Result<(), StoreError> {
    require_text(value, 1, 80, "outfitId")
}

/// 校验列表/当前内容（`desktop-playback.ts:92-95`）：素材存在且非音频；演出已发布且只在图零零。
fn validate_item(store: &Store, mode: DesktopMode, item: &DesktopItem) -> Result<(), StoreError> {
    match item.kind {
        ItemKind::Asset => {
            let asset = store.asset(&item.id)?;
            if super::store::contracts::asset_kind(&asset) == Some("audio") {
                return Err(StoreError::new(
                    CODE_INVALID_MEDIA,
                    MSG_WALLPAPER_NEEDS_MEDIA,
                ));
            }
            Ok(())
        }
        ItemKind::Event => {
            if mode != DesktopMode::Tuling {
                return Err(StoreError::new(
                    CODE_INVALID_PLAYLIST,
                    MSG_EVENT_TULING_ONLY,
                ));
            }
            let published = store.published(false)?;
            if !published
                .iter()
                .any(|revision| spec_id(&revision.spec) == Some(item.id.as_str()))
            {
                return Err(StoreError::new(CODE_EVENT_MISSING, MSG_EVENT_MISSING));
            }
            Ok(())
        }
    }
}

/// 当前活动模式下内容的显式装扮归属（`outfitForItem` 的显式子集）。
fn active_outfit_id(state: &DesktopState) -> &str {
    let Some(mode) = state.active_mode else {
        return "";
    };
    let Some(current) = &state.profiles.get(mode).current else {
        return "";
    };
    state
        .outfit_assignments
        .iter()
        .find(|assignment| assignment.item.same(current))
        .and_then(|assignment| assignment.outfit_id.as_deref())
        .unwrap_or("")
}

// ---------------------------------------------------------------------------
// 命令子集（`contracts/index.ts:230-301`；serde `tag="type"` 与之一一对应）
// ---------------------------------------------------------------------------

/// `desktop.play`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopPlayArgs {
    /// 模式。
    pub mode: DesktopMode,
    /// 内容（缺省 = 当前列表第一项/当前项）。
    #[serde(default)]
    pub item: Option<DesktopItem>,
    /// 自动播放（缺省 = 保持）。
    #[serde(default)]
    pub auto_play: Option<bool>,
}

/// `desktop.next`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopNextArgs {
    /// 模式。
    pub mode: DesktopMode,
    /// 方向。
    pub direction: NextDirection,
}

/// `desktop.settings`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopSettingsArgs {
    /// 模式。
    pub mode: DesktopMode,
    /// 设置 patch。
    pub patch: SettingsPatch,
}

/// `desktop.playlist.save`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopPlaylistSaveArgs {
    /// 模式。
    pub mode: DesktopMode,
    /// 完整列表。
    pub playlist: DesktopPlaylist,
}

/// `desktop.playlist.select` / `desktop.playlist.delete`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopPlaylistIdArgs {
    /// 模式。
    pub mode: DesktopMode,
    /// 列表 id。
    pub id: String,
}

/// `desktop.autoplay`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopAutoplayArgs {
    /// 模式。
    pub mode: DesktopMode,
    /// 开关。
    pub enabled: bool,
}

/// `desktop.outfit.favorite`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopOutfitFavoriteArgs {
    /// 装扮 id。
    pub outfit_id: String,
    /// 是否收藏。
    pub favorite: bool,
}

/// `desktop.outfit.custom.save`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopOutfitCustomSaveArgs {
    /// 编辑已有自定义装扮时传入。
    #[serde(default)]
    pub outfit_id: Option<String>,
    /// 名称（trim 后 1-30）。
    pub name: String,
    /// 展示图素材。
    pub asset_id: String,
    /// 属于哪个角色（缺省图零零）。
    #[serde(default)]
    pub character_id: Option<String>,
}

/// `desktop.outfit.custom.remove`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopOutfitCustomRemoveArgs {
    /// `custom-UUID 标识`。
    pub outfit_id: String,
}

/// `desktop.outfit.select`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopOutfitSelectArgs {
    /// 装扮 id。
    pub outfit_id: String,
}

/// `desktop.outfit.apply`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopOutfitApplyArgs {
    /// 装扮 id。
    pub outfit_id: String,
    /// 目标屏幕。
    pub target: ApplyTarget,
}

/// `desktop.outfit.assign`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopOutfitAssignArgs {
    /// 内容。
    pub item: DesktopItem,
    /// 装扮 id（null = 取消归属）。
    pub outfit_id: Option<String>,
}

/// `assets.usage`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssetsUsageArgs {
    /// 素材 id。
    pub id: String,
}

/// `assets.import` 的用途（`contracts/index.ts:248` 的 enum）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetsImportPurpose {
    /// 壁纸/素材库。
    Wallpaper,
    /// AI 创作参考素材。
    Generation,
}

/// `assets.import`（`contracts/index.ts:248`）。
///
/// `paths` 缺省时 Electron 会弹文件选择器；逻辑层没有 UI，因此这里返回
/// `invalid_request`（选择器在 P4 的窗口层接）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssetsImportArgs {
    /// 用途（P3 对图片/视频是同一套导入；`generation` 的音频参考素材留待后续）。
    pub purpose: Option<AssetsImportPurpose>,
    /// 文件路径（1-50 个，每个 3-1024 字符；`contracts/index.ts:248` 的 zod 约束）。
    pub paths: Option<Vec<String>>,
}

/// `assets.delete`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssetsDeleteArgs {
    /// 素材 id。
    pub id: String,
}

/// `draft.save`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DraftSaveArgs {
    /// 草稿（EventDraft）。
    pub spec: Value,
}

/// `draft.delete`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DraftDeleteArgs {
    /// 草稿 id。
    pub id: String,
}

/// `event.publish`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EventPublishArgs {
    /// 演出（EventDraft）。
    pub spec: Value,
}

/// `generation.project.save`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerationProjectSaveArgs {
    /// AI 创作工程（`generationProjectSchema`）。
    pub project: GenerationProject,
}

/// `generation.project.delete`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerationProjectDeleteArgs {
    /// 工程 id（uuid）。
    pub id: String,
}

/// `generation.generate`（TS 里叫 `generation.start`，P5b 两个名字都接受）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerationStartArgs {
    /// 工程。
    pub project: GenerationProject,
    /// 生成节点 id（uuid）。
    pub node_id: String,
}

/// `generation.cancel`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerationCancelArgs {
    /// 任务 id（uuid）。
    pub job_id: String,
}

/// `event.package.export`（P5a）：只允许来源 + 作品/版本 id，路径由主进程对话框决定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EventPackageExportArgs {
    /// 来源（`draft` / `published`）。
    pub source: super::archive::PackageSource,
    /// 作品 id 或发布版本 id。
    pub id: String,
}

/// `assistant.request`（P7）：把一条宿主请求转给 Node 侧车（GUI-only）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssistantRequestArgs {
    /// `control` / `native-tool` / `run` / `history` / `steer` / `fork`。
    #[serde(rename = "type")]
    pub request_type: super::sidecar::RequestType,
    /// 会话 id（uuid）。
    pub session_id: String,
    /// 任务 id（uuid；`control`/`history` 可省略）。
    #[serde(default)]
    pub task_id: Option<String>,
    /// 宿主负载（由宿主 zod 校验）。
    #[serde(default)]
    pub data: Option<Value>,
    /// 单请求超时（毫秒；缺省 10 分钟）。
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// `assistant.cancel`（P7）：只发不等回复。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssistantCancelArgs {
    /// 会话 id（uuid）。
    pub session_id: String,
    /// 任务 id（uuid）。
    pub task_id: String,
}

/// `assistant.events`（P7）：取走宿主事件（默认 200，最多 1000）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssistantEventsArgs {
    /// 本次最多取走多少条。
    #[serde(default)]
    pub limit: Option<usize>,
}

/// `diagnostics.log`（P7）：GUI 主动写一条结构化诊断。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DiagnosticsLogArgs {
    /// 级别。
    pub level: super::diagnostics::DiagnosticLevel,
    /// 模块名。
    pub scope: String,
    /// 事件文案。
    pub message: String,
    /// 有限上下文。
    #[serde(default)]
    pub details: Option<Value>,
}

// ---------------------------------------------------------------------------
// 作品包端口（P5a）
// ---------------------------------------------------------------------------

/// 作品包的文件选择与素材探测端口（Electron `EventPackagePort` 的等价物）。
///
/// 文件对话框属于窗口/主进程层；逻辑层只接受返回值。默认实现
/// [`NoDialogPackagePort`] 不弹对话框（返回 `None` → 命令返回 `{cancelled:true}`），
/// 但探测仍走真实 ffprobe/ffmpeg，供打包好的应用使用。
pub trait PackagePort: Send + Sync {
    /// 保存对话框：返回目标路径（`None` = 用户取消）。
    fn save(&self, suggested_name: &str) -> Option<std::path::PathBuf>;
    /// 打开对话框：返回包路径（`None` = 用户取消）。
    fn open(&self) -> Option<std::path::PathBuf>;
    /// 探测已落盘的素材（导入时生成尺寸/时长/缩略图）。
    fn probe(
        &self,
        path: &Path,
        kind: super::assets::AssetKind,
    ) -> Result<super::assets::ProbeInfo, StoreError>;
}

/// 默认端口：没有窗口层对话框；探测用真实媒体组件。
pub struct NoDialogPackagePort;

impl PackagePort for NoDialogPackagePort {
    fn save(&self, _suggested_name: &str) -> Option<std::path::PathBuf> {
        None
    }

    fn open(&self) -> Option<std::path::PathBuf> {
        None
    }

    fn probe(
        &self,
        path: &Path,
        kind: super::assets::AssetKind,
    ) -> Result<super::assets::ProbeInfo, StoreError> {
        super::assets::probe(path, kind)
    }
}

impl PackagePort for std::sync::Arc<dyn PackagePort> {
    fn save(&self, suggested_name: &str) -> Option<std::path::PathBuf> {
        (**self).save(suggested_name)
    }

    fn open(&self) -> Option<std::path::PathBuf> {
        (**self).open()
    }

    fn probe(
        &self,
        path: &Path,
        kind: super::assets::AssetKind,
    ) -> Result<super::assets::ProbeInfo, StoreError> {
        (**self).probe(path, kind)
    }
}

/// 把 [`PackagePort`] 适配成 archive 的探测端口。
struct PackagePortProbe<'a> {
    port: &'a dyn PackagePort,
}

impl super::archive::PackageProbe for PackagePortProbe<'_> {
    fn probe(
        &self,
        path: &Path,
        kind: super::assets::AssetKind,
    ) -> Result<super::assets::ProbeInfo, StoreError> {
        self.port.probe(path, kind)
    }
}

/// 作品包操作观察者：阶段透传 + 取消标志（`event.package.cancel`）。
struct PackageCancelObserver {
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl super::archive::PackageObserver for PackageCancelObserver {
    fn stage(&self, _stage: &str, _progress: f64) {}

    fn cancelled(&self) -> bool {
        self.cancel.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// 作品包操作的互斥守卫（Drop 时清空 busy 标志）。
struct PackageBusyGuard(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Drop for PackageBusyGuard {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// P2 命令子集（字段与 `contracts/index.ts:230-301` 对应）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type")]
pub enum Command {
    /// 全量快照。
    #[serde(rename = "snapshot")]
    Snapshot,
    /// 播放一项。
    #[serde(rename = "desktop.play")]
    DesktopPlay(DesktopPlayArgs),
    /// 恢复系统桌面。
    #[serde(rename = "desktop.stop")]
    DesktopStop,
    /// 上一项/下一项。
    #[serde(rename = "desktop.next")]
    DesktopNext(DesktopNextArgs),
    /// 修改一套桌面的设置。
    #[serde(rename = "desktop.settings")]
    DesktopSettings(DesktopSettingsArgs),
    /// 保存列表。
    #[serde(rename = "desktop.playlist.save")]
    DesktopPlaylistSave(DesktopPlaylistSaveArgs),
    /// 选中列表。
    #[serde(rename = "desktop.playlist.select")]
    DesktopPlaylistSelect(DesktopPlaylistIdArgs),
    /// 删除列表。
    #[serde(rename = "desktop.playlist.delete")]
    DesktopPlaylistDelete(DesktopPlaylistIdArgs),
    /// 自动播放开关。
    #[serde(rename = "desktop.autoplay")]
    DesktopAutoplay(DesktopAutoplayArgs),
    /// 收藏装扮。
    #[serde(rename = "desktop.outfit.favorite")]
    DesktopOutfitFavorite(DesktopOutfitFavoriteArgs),
    /// 新增/修改自定义装扮。
    #[serde(rename = "desktop.outfit.custom.save")]
    DesktopOutfitCustomSave(DesktopOutfitCustomSaveArgs),
    /// 删除自定义装扮。
    #[serde(rename = "desktop.outfit.custom.remove")]
    DesktopOutfitCustomRemove(DesktopOutfitCustomRemoveArgs),
    /// 浏览选中装扮。
    #[serde(rename = "desktop.outfit.select")]
    DesktopOutfitSelect(DesktopOutfitSelectArgs),
    /// 应用整套日常（P2 只提交状态）。
    #[serde(rename = "desktop.outfit.apply")]
    DesktopOutfitApply(DesktopOutfitApplyArgs),
    /// 内容归属装扮。
    #[serde(rename = "desktop.outfit.assign")]
    DesktopOutfitAssign(DesktopOutfitAssignArgs),
    /// 素材使用面。
    #[serde(rename = "assets.usage")]
    AssetsUsage(AssetsUsageArgs),
    /// 导入素材（图片/视频）。
    #[serde(rename = "assets.import")]
    AssetsImport(AssetsImportArgs),
    /// 删除素材（被占用时拒绝）。
    #[serde(rename = "assets.delete")]
    AssetsDelete(AssetsDeleteArgs),
    /// 保存草稿。
    #[serde(rename = "draft.save")]
    DraftSave(DraftSaveArgs),
    /// 删除草稿。
    #[serde(rename = "draft.delete")]
    DraftDelete(DraftDeleteArgs),
    /// 发布演出。
    #[serde(rename = "event.publish")]
    EventPublish(EventPublishArgs),
    /// 导出作品包（P5a）。
    #[serde(rename = "event.package.export")]
    EventPackageExport(EventPackageExportArgs),
    /// 导入作品包（P5a）。
    #[serde(rename = "event.package.import")]
    EventPackageImport,
    /// 取消当前作品包操作（P5a）。
    #[serde(rename = "event.package.cancel")]
    EventPackageCancel,
    /// 保存 AI 创作工程。
    #[serde(rename = "generation.project.save")]
    GenerationProjectSave(GenerationProjectSaveArgs),
    /// 删除 AI 创作工程。
    #[serde(rename = "generation.project.delete")]
    GenerationProjectDelete(GenerationProjectDeleteArgs),
    /// 列出 AI 创作工程。
    #[serde(rename = "generation.project.list")]
    GenerationProjectList,
    /// 提交生成任务（TS 名为 `generation.start`）。
    #[serde(rename = "generation.generate")]
    GenerationGenerate(GenerationStartArgs),
    /// 取消生成任务。
    #[serde(rename = "generation.cancel")]
    GenerationCancel(GenerationCancelArgs),
    /// 角色页状态（P6；Rust 侧补充，字段同 `CharactersState`）。
    #[serde(rename = "character.snapshot")]
    CharacterSnapshot,
    /// 保存角色（P6）。
    #[serde(rename = "character.save")]
    CharacterSave(CharacterSaveArgs),
    /// 删除角色（P6）。
    #[serde(rename = "character.remove")]
    CharacterRemove(CharacterIdArgs),
    /// 切换当前角色（P6）。
    #[serde(rename = "character.activate")]
    CharacterActivate(CharacterIdArgs),
    /// 导出 `.toochar`（P6）。
    #[serde(rename = "character.export")]
    CharacterExport(CharacterIdArgs),
    /// 导入 `.toochar`（P6）。
    #[serde(rename = "character.import")]
    CharacterImport(CharacterImportArgs),
    /// 改一个非当前角色的设置（P6）。
    #[serde(rename = "character.prefs")]
    CharacterPrefs(CharacterPrefsArgs),
    /// 一套装扮的聊天形象（P6）。
    #[serde(rename = "character.outfit.look")]
    CharacterOutfitLook(CharacterOutfitLookArgs),
    /// 保存声音参考录音（P6）。
    #[serde(rename = "character.voice.save")]
    CharacterVoiceSave(CharacterVoiceSaveArgs),
    /// 使用一张生成图片（P6）。
    #[serde(rename = "character.image.use")]
    CharacterImageUse(CharacterImageUseArgs),
    /// 给旧角色补默认装扮（P6，Rust 侧维护命令）。
    #[serde(rename = "character.ensureDefaults")]
    CharacterEnsureDefaults(CharacterEnsureDefaultsArgs),
    /// 写人设（需要 LLM；P7 接线）。
    #[serde(rename = "character.draft")]
    CharacterDraft(CharacterDraftArgs),
    /// 写外观（需要 LLM；P7 接线）。
    #[serde(rename = "character.appearance")]
    CharacterAppearance(CharacterAppearanceArgs),
    /// 生成图片（需要本地生图；P7 接线）。
    #[serde(rename = "character.image")]
    CharacterImage(CharacterImageArgs),
    /// 提交角色视频工程（需要 AI 创作；P7 接线）。
    #[serde(rename = "character.generation")]
    CharacterGeneration(CharacterGenerationArgs),
    /// 最近会话（P6）。
    #[serde(rename = "chat.session.list")]
    ChatSessionList(ChatSessionListArgs),
    /// 当前会话与最近一页（P6）。
    #[serde(rename = "chat.session.get")]
    ChatSessionGet(ChatSessionCharacterArgs),
    /// 会话消息分页（P6）。
    #[serde(rename = "chat.session.messages")]
    ChatSessionMessages(ChatSessionMessagesArgs),
    /// 追加本机显示层消息（P6）。
    #[serde(rename = "chat.session.append")]
    ChatSessionAppend(ChatSessionAppendArgs),
    /// 回写 Pi 会话指针（P6）。
    #[serde(rename = "chat.session.attach")]
    ChatSessionAttach(ChatSessionAttachArgs),
    /// 清空会话指针（P6）。
    #[serde(rename = "chat.session.clear")]
    ChatSessionClear(ChatSessionCharacterArgs),
    /// 删除一个角色的会话文件（P6；角色删除时调用）。
    #[serde(rename = "chat.session.forget")]
    ChatSessionForget(ChatSessionCharacterArgs),
    /// 记忆列表（P6）。
    #[serde(rename = "memory.list")]
    MemoryList(MemoryListArgs),
    /// 聊天记忆状态（P6）。
    #[serde(rename = "memory.overview")]
    MemoryOverview(MemoryOverviewArgs),
    /// 用户自己写一条（P6）。
    #[serde(rename = "memory.add")]
    MemoryAdd(MemoryAddArgs),
    /// 改一条（P6）。
    #[serde(rename = "memory.edit")]
    MemoryEdit(MemoryEditArgs),
    /// 删一条（P6）。
    #[serde(rename = "memory.remove")]
    MemoryRemove(MemoryIdArgs),
    /// 放回刚删的一条（P6）。
    #[serde(rename = "memory.restore")]
    MemoryRestore(MemoryRestoreArgs),
    /// 一定记住（P6）。
    #[serde(rename = "memory.pin")]
    MemoryPin(MemoryPinArgs),
    /// 撤销一次「TA 记住了…」（P6）。
    #[serde(rename = "memory.undo")]
    MemoryUndo(MemoryUndoArgs),
    /// 清空全部记忆（P6）。
    #[serde(rename = "memory.clear")]
    MemoryClear(MemoryCharacterArgs),
    /// 删除角色的记忆文件（P6）。
    #[serde(rename = "memory.forget")]
    MemoryForget(MemoryCharacterArgs),
    /// 记忆开关（P6）。
    #[serde(rename = "memory.options")]
    MemoryOptions(MemoryOptionsArgs),
    /// TA 眼中的你（P6）。
    #[serde(rename = "memory.relationship")]
    MemoryRelationship(MemoryRelationshipArgs),
    /// 应用侧车回顾结果（P6）。
    #[serde(rename = "memory.apply")]
    MemoryApply(MemoryApplyArgs),
    /// 写一段日记 / 推进标记（P6）。
    #[serde(rename = "memory.diary")]
    MemoryDiary(MemoryDiaryArgs),
    /// 应用每日整理（P6）。
    #[serde(rename = "memory.tidy")]
    MemoryTidy(MemoryTidyArgs),
    /// 又一条用户消息（P6）。
    #[serde(rename = "memory.counted")]
    MemoryCounted(MemoryCharacterArgs),
    /// 检索记忆（P6）。
    #[serde(rename = "memory.search")]
    MemorySearch(MemorySearchArgs),
    /// 读向量缓存（P6）。
    #[serde(rename = "memory.vectors")]
    MemoryVectors(MemoryVectorsArgs),
    /// 写向量缓存（P6）。
    #[serde(rename = "memory.vectors.save")]
    MemoryVectorsSave(MemoryVectorsSaveArgs),
    /// 记下这次召回用到的记忆（P6）。
    #[serde(rename = "memory.used")]
    MemoryUsed(MemoryUsedArgs),
    /// 助手侧车是否可用/在运行（P7）。
    #[serde(rename = "assistant.status")]
    AssistantStatus,
    /// 启动助手宿主并等待 ready（P7；幂等）。
    #[serde(rename = "assistant.start")]
    AssistantStart,
    /// 一条宿主请求（P7；GUI-only）。
    #[serde(rename = "assistant.request")]
    AssistantRequest(AssistantRequestArgs),
    /// 取消一个助手任务（P7；只发不等回复）。
    #[serde(rename = "assistant.cancel")]
    AssistantCancel(AssistantCancelArgs),
    /// 关闭助手宿主（P7）。
    #[serde(rename = "assistant.close")]
    AssistantClose,
    /// 取走宿主事件（P7）。
    #[serde(rename = "assistant.events")]
    AssistantEvents(AssistantEventsArgs),
    /// 启动本机 HTTP API（P7）。
    #[serde(rename = "api.start")]
    ApiStart,
    /// 本机 HTTP API 状态（P7）。
    #[serde(rename = "api.status")]
    ApiStatus,
    /// 写一条结构化诊断（P7；GUI-only）。
    #[serde(rename = "diagnostics.log")]
    DiagnosticsLog(DiagnosticsLogArgs),
    /// 生成并落盘诊断报告（P7；GUI-only）。
    #[serde(rename = "diagnostics.report")]
    DiagnosticsReport,
}

impl Command {
    /// 从契约 JSON 解析（`zod` 的 strict 语义：未知命令/未知字段/缺字段都按
    /// `invalid_request` 处理）。
    pub fn from_json(value: &Value) -> Result<Self, StoreError> {
        let Value::Object(mut map) = value.clone() else {
            return Err(invalid_request("命令必须是 JSON 对象"));
        };
        let Some(Value::String(kind)) = map.remove("type") else {
            return Err(invalid_request("命令缺少 type"));
        };
        macro_rules! args {
            ($ty:ty) => {
                parse_args::<$ty>(map)?
            };
        }
        match kind.as_str() {
            "snapshot" => {
                require_no_extra(&map, "snapshot")?;
                Ok(Command::Snapshot)
            }
            "desktop.play" => Ok(Command::DesktopPlay(args!(DesktopPlayArgs))),
            "desktop.stop" => {
                require_no_extra(&map, "desktop.stop")?;
                Ok(Command::DesktopStop)
            }
            "desktop.next" => Ok(Command::DesktopNext(args!(DesktopNextArgs))),
            "desktop.settings" => Ok(Command::DesktopSettings(args!(DesktopSettingsArgs))),
            "desktop.playlist.save" => {
                Ok(Command::DesktopPlaylistSave(args!(DesktopPlaylistSaveArgs)))
            }
            "desktop.playlist.select" => {
                Ok(Command::DesktopPlaylistSelect(args!(DesktopPlaylistIdArgs)))
            }
            "desktop.playlist.delete" => {
                Ok(Command::DesktopPlaylistDelete(args!(DesktopPlaylistIdArgs)))
            }
            "desktop.autoplay" => Ok(Command::DesktopAutoplay(args!(DesktopAutoplayArgs))),
            "desktop.outfit.favorite" => Ok(Command::DesktopOutfitFavorite(args!(
                DesktopOutfitFavoriteArgs
            ))),
            "desktop.outfit.custom.save" => Ok(Command::DesktopOutfitCustomSave(args!(
                DesktopOutfitCustomSaveArgs
            ))),
            "desktop.outfit.custom.remove" => Ok(Command::DesktopOutfitCustomRemove(args!(
                DesktopOutfitCustomRemoveArgs
            ))),
            "desktop.outfit.select" => {
                Ok(Command::DesktopOutfitSelect(args!(DesktopOutfitSelectArgs)))
            }
            "desktop.outfit.apply" => {
                Ok(Command::DesktopOutfitApply(args!(DesktopOutfitApplyArgs)))
            }
            "desktop.outfit.assign" => {
                Ok(Command::DesktopOutfitAssign(args!(DesktopOutfitAssignArgs)))
            }
            "assets.usage" => Ok(Command::AssetsUsage(args!(AssetsUsageArgs))),
            "assets.import" => Ok(Command::AssetsImport(args!(AssetsImportArgs))),
            "assets.delete" => Ok(Command::AssetsDelete(args!(AssetsDeleteArgs))),
            "draft.save" => Ok(Command::DraftSave(args!(DraftSaveArgs))),
            "draft.delete" => Ok(Command::DraftDelete(args!(DraftDeleteArgs))),
            "event.publish" => Ok(Command::EventPublish(args!(EventPublishArgs))),
            "event.package.export" => {
                Ok(Command::EventPackageExport(args!(EventPackageExportArgs)))
            }
            "event.package.import" => {
                require_no_extra(&map, "event.package.import")?;
                Ok(Command::EventPackageImport)
            }
            "event.package.cancel" => {
                require_no_extra(&map, "event.package.cancel")?;
                Ok(Command::EventPackageCancel)
            }
            "generation.project.save" => Ok(Command::GenerationProjectSave(args!(
                GenerationProjectSaveArgs
            ))),
            "generation.project.delete" => Ok(Command::GenerationProjectDelete(args!(
                GenerationProjectDeleteArgs
            ))),
            "generation.project.list" => {
                require_no_extra(&map, "generation.project.list")?;
                Ok(Command::GenerationProjectList)
            }
            "generation.generate" | "generation.start" => {
                Ok(Command::GenerationGenerate(args!(GenerationStartArgs)))
            }
            "generation.cancel" => Ok(Command::GenerationCancel(args!(GenerationCancelArgs))),
            "character.snapshot" => {
                require_no_extra(&map, "character.snapshot")?;
                Ok(Command::CharacterSnapshot)
            }
            "character.save" => Ok(Command::CharacterSave(args!(CharacterSaveArgs))),
            "character.remove" => Ok(Command::CharacterRemove(args!(CharacterIdArgs))),
            "character.activate" => Ok(Command::CharacterActivate(args!(CharacterIdArgs))),
            "character.export" => Ok(Command::CharacterExport(args!(CharacterIdArgs))),
            "character.import" => Ok(Command::CharacterImport(args!(CharacterImportArgs))),
            "character.prefs" => Ok(Command::CharacterPrefs(args!(CharacterPrefsArgs))),
            "character.outfit.look" => {
                Ok(Command::CharacterOutfitLook(args!(CharacterOutfitLookArgs)))
            }
            "character.voice.save" => {
                Ok(Command::CharacterVoiceSave(args!(CharacterVoiceSaveArgs)))
            }
            "character.image.use" => Ok(Command::CharacterImageUse(args!(CharacterImageUseArgs))),
            "character.ensureDefaults" => {
                require_no_extra(&map, "character.ensureDefaults")?;
                Ok(Command::CharacterEnsureDefaults(
                    CharacterEnsureDefaultsArgs {},
                ))
            }
            "character.draft" => Ok(Command::CharacterDraft(args!(CharacterDraftArgs))),
            "character.appearance" => {
                Ok(Command::CharacterAppearance(args!(CharacterAppearanceArgs)))
            }
            "character.image" => Ok(Command::CharacterImage(args!(CharacterImageArgs))),
            "character.generation" => {
                Ok(Command::CharacterGeneration(args!(CharacterGenerationArgs)))
            }
            "chat.session.list" => {
                require_no_extra(&map, "chat.session.list")?;
                Ok(Command::ChatSessionList(ChatSessionListArgs {}))
            }
            "chat.session.get" => Ok(Command::ChatSessionGet(args!(ChatSessionCharacterArgs))),
            "chat.session.messages" => {
                Ok(Command::ChatSessionMessages(args!(ChatSessionMessagesArgs)))
            }
            "chat.session.append" => Ok(Command::ChatSessionAppend(args!(ChatSessionAppendArgs))),
            "chat.session.attach" => Ok(Command::ChatSessionAttach(args!(ChatSessionAttachArgs))),
            "chat.session.clear" => Ok(Command::ChatSessionClear(args!(ChatSessionCharacterArgs))),
            "chat.session.forget" => {
                Ok(Command::ChatSessionForget(args!(ChatSessionCharacterArgs)))
            }
            "memory.list" => Ok(Command::MemoryList(args!(MemoryListArgs))),
            "memory.overview" => Ok(Command::MemoryOverview(args!(MemoryOverviewArgs))),
            "memory.add" => Ok(Command::MemoryAdd(args!(MemoryAddArgs))),
            "memory.edit" => Ok(Command::MemoryEdit(args!(MemoryEditArgs))),
            "memory.remove" => Ok(Command::MemoryRemove(args!(MemoryIdArgs))),
            "memory.restore" => Ok(Command::MemoryRestore(args!(MemoryRestoreArgs))),
            "memory.pin" => Ok(Command::MemoryPin(args!(MemoryPinArgs))),
            "memory.undo" => Ok(Command::MemoryUndo(args!(MemoryUndoArgs))),
            "memory.clear" => Ok(Command::MemoryClear(args!(MemoryCharacterArgs))),
            "memory.forget" => Ok(Command::MemoryForget(args!(MemoryCharacterArgs))),
            "memory.options" => Ok(Command::MemoryOptions(args!(MemoryOptionsArgs))),
            "memory.relationship" => Ok(Command::MemoryRelationship(args!(MemoryRelationshipArgs))),
            "memory.apply" => Ok(Command::MemoryApply(args!(MemoryApplyArgs))),
            "memory.diary" => Ok(Command::MemoryDiary(args!(MemoryDiaryArgs))),
            "memory.tidy" => Ok(Command::MemoryTidy(args!(MemoryTidyArgs))),
            "memory.counted" => Ok(Command::MemoryCounted(args!(MemoryCharacterArgs))),
            "memory.search" => Ok(Command::MemorySearch(args!(MemorySearchArgs))),
            "memory.vectors" => Ok(Command::MemoryVectors(args!(MemoryVectorsArgs))),
            "memory.vectors.save" => Ok(Command::MemoryVectorsSave(args!(MemoryVectorsSaveArgs))),
            "memory.used" => Ok(Command::MemoryUsed(args!(MemoryUsedArgs))),
            "assistant.status" => {
                require_no_extra(&map, "assistant.status")?;
                Ok(Command::AssistantStatus)
            }
            "assistant.start" => {
                require_no_extra(&map, "assistant.start")?;
                Ok(Command::AssistantStart)
            }
            "assistant.request" => Ok(Command::AssistantRequest(args!(AssistantRequestArgs))),
            "assistant.cancel" => Ok(Command::AssistantCancel(args!(AssistantCancelArgs))),
            "assistant.close" => {
                require_no_extra(&map, "assistant.close")?;
                Ok(Command::AssistantClose)
            }
            "assistant.events" => Ok(Command::AssistantEvents(args!(AssistantEventsArgs))),
            "api.start" => {
                require_no_extra(&map, "api.start")?;
                Ok(Command::ApiStart)
            }
            "api.status" => {
                require_no_extra(&map, "api.status")?;
                Ok(Command::ApiStatus)
            }
            "diagnostics.log" => Ok(Command::DiagnosticsLog(args!(DiagnosticsLogArgs))),
            "diagnostics.report" => {
                require_no_extra(&map, "diagnostics.report")?;
                Ok(Command::DiagnosticsReport)
            }
            other => Err(invalid_request(&format!("不支持的命令 {other}"))),
        }
    }
}

fn invalid_request(message: &str) -> StoreError {
    StoreError::new(CODE_INVALID_REQUEST, format!("请求参数不正确：{message}"))
}

fn require_no_extra(map: &Map<String, Value>, kind: &str) -> Result<(), StoreError> {
    match map.keys().next() {
        Some(key) => Err(invalid_request(&format!("{kind} 不接受字段 {key}"))),
        None => Ok(()),
    }
}

fn parse_args<T: DeserializeOwned>(map: Map<String, Value>) -> Result<T, StoreError> {
    serde_json::from_value(Value::Object(map)).map_err(|error| invalid_request(&error.to_string()))
}

/// `Reply = {ok:true,data?} | {ok:false,error,code}`（`contracts/index.ts:303`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    /// 是否成功。
    pub ok: bool,
    /// 成功数据。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    /// 失败文案。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// 失败码。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

impl Reply {
    /// 成功。
    pub fn ok(data: Value) -> Self {
        Self {
            ok: true,
            data: Some(data),
            error: None,
            code: None,
        }
    }

    /// 失败（保留 `StoreError` 的 code/message）。
    pub fn error(error: &StoreError) -> Self {
        Self {
            ok: false,
            data: None,
            error: Some(error.message.clone()),
            code: Some(error.code.clone()),
        }
    }
}

/// 应用服务：Store + P2 桌面状态机 + P4 媒体宿主（命令接线）。
pub struct Application {
    store: Store,
    playback: PlaybackController,
    /// AI 创作生成服务（P5b：队列/后端/运行时状态）。
    generation: GenerationRuntime,
    /// 作品包文件对话框/探测端口（P5a）。
    package_port: std::sync::Arc<dyn PackagePort>,
    /// 当前作品包操作的取消标志。
    package_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 同一时间只允许一个作品包操作。
    package_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 用户角色库（P6）。
    characters: CharacterLibrary,
    /// 角色长期记忆（P6，`<data>/tuling/memory`）。
    memory: MemoryStore,
    /// 聊天会话根（P6，`<data>/tuling`；Pi 正文在 `agent/sessions`）。
    chat_root: std::path::PathBuf,
    /// 角色包文件对话框端口（窗口层实现，默认不弹）。
    character_dialog: std::sync::Arc<dyn CharacterDialogPort>,
    /// 结构化诊断端口（P7；`<data>/logs`，脱敏/轮转/报告）。
    diagnostics: Arc<DiagnosticLog>,
    /// 助手 Node 侧车客户端（P7；惰性 spawn）。
    sidecar: SidecarClient,
    /// 本机 HTTP API（P7；`api.start` 后存在）。
    api: Option<LocalApi>,
    /// API 选项（测试可注入短超时）。
    api_options: ApiOptions,
}

impl Application {
    /// 打开数据根（写目标由 `TOO_STORE_WRITE` 决定；无媒体宿主，保持 P2 行为）。
    pub fn open(root: impl AsRef<Path>) -> Result<Self, StoreError> {
        Self::open_with(root, StoreOptions::default())
    }

    /// 按显式选项打开（无媒体宿主）。
    pub fn open_with(root: impl AsRef<Path>, options: StoreOptions) -> Result<Self, StoreError> {
        let store = Store::open_with(root, options)?;
        Ok(Self::with_playback(store, PlaybackController::state_only()))
    }

    /// 打开数据根并接线真实媒体宿主（Lively 壁纸 + 原生运行器；P4a）。
    pub fn open_media(root: impl AsRef<Path>) -> Result<Self, StoreError> {
        Self::open_media_with(root, StoreOptions::default())
    }

    /// 按显式选项打开并接线真实媒体宿主。
    pub fn open_media_with(
        root: impl AsRef<Path>,
        options: StoreOptions,
    ) -> Result<Self, StoreError> {
        let store = Store::open_with(root, options)?;
        let runtime = MediaRuntime::new(
            Box::new(super::native::NativeClientFactory::discover()),
            Box::new(super::lively::LivelyBackend::discover(store.root())),
            Box::new(PlaceholderVideoSurface::default()),
            std::sync::Arc::new(SystemClock),
        );
        Ok(Self::with_playback(
            store,
            PlaybackController::new(DesktopPlayback::new(), Box::new(runtime)),
        ))
    }

    /// 用现成 Store 构造（无媒体宿主）。
    pub fn with_store(store: Store) -> Self {
        Self::with_playback(store, PlaybackController::state_only())
    }

    /// 用现成 Store + 播放命令层构造（测试注入假宿主）。
    pub fn with_playback(store: Store, playback: PlaybackController) -> Self {
        let generation = GenerationRuntime::for_data_dir(store.root());
        let characters = CharacterLibrary::new(store.root().join("characters"));
        let memory = MemoryStore::new(store.root().join("tuling").join("memory"));
        let chat_root = store.root().join("tuling");
        let diagnostics = Arc::new(DiagnosticLog::new(
            store.root(),
            env!("CARGO_PKG_VERSION"),
            default_lively_profile(store.root()),
            default_app_paths(),
            DiagnosticOptions::default(),
        ));
        let sidecar = SidecarClient::discover(
            store.root().join(super::sidecar::ASSISTANT_DIR),
            SidecarOptions::default(),
            Arc::new(DiagnosticSidecarObserver {
                diagnostics: diagnostics.clone(),
            }),
        );
        Self {
            store,
            playback,
            generation,
            package_port: std::sync::Arc::new(NoDialogPackagePort),
            package_cancel: Default::default(),
            package_busy: Default::default(),
            characters,
            memory,
            chat_root,
            character_dialog: std::sync::Arc::new(NoCharacterDialog),
            diagnostics,
            sidecar,
            api: None,
            api_options: ApiOptions::default(),
        }
    }

    /// 注入角色包文件对话框端口（窗口层 / 测试假端口）。
    pub fn with_character_dialog(mut self, port: std::sync::Arc<dyn CharacterDialogPort>) -> Self {
        self.character_dialog = port;
        self
    }

    /// 替换角色包文件对话框端口。
    pub fn set_character_dialog(&mut self, port: std::sync::Arc<dyn CharacterDialogPort>) {
        self.character_dialog = port;
    }

    /// 角色库（测试/诊断）。
    pub fn characters(&self) -> &CharacterLibrary {
        &self.characters
    }

    /// 角色记忆（测试/诊断）。
    pub fn memory(&self) -> &MemoryStore {
        &self.memory
    }

    /// 聊天会话根（`<data>/tuling`）。
    pub fn chat_root(&self) -> &Path {
        &self.chat_root
    }

    /// 命令里可省略的角色 id → 实际角色（缺省 = 当前角色，图零零兜底）。
    fn resolve_character(&self, argument: Option<&str>) -> Result<String, StoreError> {
        if let Some(id) = argument {
            super::characters::require_character_id(id)?;
            return Ok(id.to_string());
        }
        Ok(self
            .characters
            .active()?
            .map(|character| character.id)
            .unwrap_or_else(|| super::characters::BUILTIN_CHARACTER.to_string()))
    }

    /// 角色页状态（`character.snapshot`）。
    fn character_snapshot(&mut self) -> Result<super::characters::CharactersState, StoreError> {
        let backup = super::characters::BackupSpec {
            files: vec![self.store.root().join("tuling").join("settings.json")],
            states: vec![(
                "desktop".to_string(),
                serde_json::to_value(self.store.desktop_state()?)
                    .map_err(StoreError::invalid_data)?,
            )],
        };
        let Application {
            store,
            playback,
            characters,
            ..
        } = self;
        let data = characters.load_with_backup(&backup)?;
        let assets = LibraryAssets::new(store);
        let mut outfits = DesktopOutfits {
            store,
            playback: playback.machine_mut(),
        };
        characters.snapshot(&data, &assets, &mut outfits, &BuiltinInfo::visible())
    }

    /// 角色名表（最近会话标题用）。
    fn character_names(&self) -> Result<std::collections::BTreeMap<String, String>, StoreError> {
        let mut names = std::collections::BTreeMap::new();
        names.insert(
            super::characters::BUILTIN_CHARACTER.to_string(),
            "图零零".to_string(),
        );
        for character in self.characters.load()?.characters {
            names.insert(character.id, character.name);
        }
        Ok(names)
    }

    /// 注入生成服务（测试用假后端）。
    pub fn with_generation(
        store: Store,
        playback: PlaybackController,
        generation: GenerationRuntime,
    ) -> Self {
        let mut application = Self::with_playback(store, playback);
        application.generation = generation;
        application
    }

    /// 注入作品包端口（窗口层文件对话框 / 测试假端口）。
    pub fn with_package_port(mut self, port: std::sync::Arc<dyn PackagePort>) -> Self {
        self.package_port = port;
        self
    }

    /// 替换作品包端口。
    pub fn set_package_port(&mut self, port: std::sync::Arc<dyn PackagePort>) {
        self.package_port = port;
    }

    /// Store（测试/诊断）。
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// P2 状态机（阶段/当前项）。
    pub fn playback(&self) -> &DesktopPlayback {
        self.playback.machine()
    }

    /// P2 状态机（可变；测试/诊断）。
    pub fn playback_mut(&mut self) -> &mut DesktopPlayback {
        self.playback.machine_mut()
    }

    /// 播放命令层（媒体宿主阶段/诊断）。
    pub fn controller(&self) -> &PlaybackController {
        &self.playback
    }

    /// 播放命令层（可变）。
    pub fn controller_mut(&mut self) -> &mut PlaybackController {
        &mut self.playback
    }

    /// AI 创作生成服务（P5b）。
    pub fn generation(&self) -> &GenerationRuntime {
        &self.generation
    }

    /// AI 创作生成服务（可变）。
    pub fn generation_mut(&mut self) -> &mut GenerationRuntime {
        &mut self.generation
    }

    /// 同步执行下一条排队生成任务（P5b 不启动后台线程；UI 可在自己的节拍调用）。
    pub fn generation_pump(
        &mut self,
        sink: &mut dyn FnMut(GenerationEvent),
    ) -> Result<Option<GenerationJob>, super::generation::GenerationError> {
        let Application {
            store, generation, ..
        } = self;
        let importer = DefaultOutputImport { store };
        generation.run_next(store, &importer, sink)
    }

    /// 当前阶段（首次命令前为 `None`）。
    pub fn phase(&self) -> Option<Phase> {
        self.playback.phase()
    }

    /// 诊断日志（P7）。
    pub fn diagnostics(&self) -> &DiagnosticLog {
        &self.diagnostics
    }

    /// 助手侧车客户端（P7；状态/事件轮询）。
    pub fn sidecar(&self) -> &SidecarClient {
        &self.sidecar
    }

    /// 本机 HTTP API（P7；未启动为 `None`）。
    pub fn api(&self) -> Option<&LocalApi> {
        self.api.as_ref()
    }

    /// 注入 API 选项（测试缩短读取/命令超时）。
    pub fn with_api_options(mut self, options: ApiOptions) -> Self {
        self.api_options = options;
        self
    }

    /// 处理本机 API 排队的命令（UI 节拍调用）。返回本次执行条数。
    pub fn api_pump(&mut self) -> usize {
        let mut pending = Vec::new();
        if let Some(api) = self.api.as_ref() {
            while let Some(command) = api.next_command() {
                pending.push(command);
            }
        }
        let count = pending.len();
        for item in pending {
            let reply = self.handle(&item.command);
            item.reply(reply);
        }
        count
    }

    /// 写一条诊断（失败静默，不影响主流程）。
    fn diagnostic(
        &self,
        level: DiagnosticLevel,
        scope: &str,
        message: &str,
        details: Option<Value>,
    ) {
        self.diagnostics.record(level, scope, message, details);
    }

    /// `api.start`：启动本机 HTTP API（幂等）。
    fn api_start(&mut self) -> Result<Value, StoreError> {
        if let Some(api) = self.api.as_ref() {
            return Ok(serde_json::json!({
                "running": true,
                "endpoint": api.endpoint(),
                "port": api.port(),
                "protocol": super::api::PROTOCOL,
                "status": api.status(),
            }));
        }
        let root = self.store.root().to_path_buf();
        match LocalApi::start(&root, self.api_options.clone()) {
            Ok(api) => {
                let status = api.status();
                let endpoint = api.endpoint().to_string();
                let port = api.port();
                self.diagnostic(
                    DiagnosticLevel::Info,
                    "api",
                    "本机接口已启动",
                    Some(serde_json::json!({
                        "endpoint": status.endpoint.clone(),
                        "port": status.port,
                        "tokenFile": status.token_file.clone(),
                        "tokenFileSecured": status.token_file_secured,
                    })),
                );
                self.api = Some(api);
                Ok(serde_json::json!({
                    "running": true,
                    "endpoint": endpoint,
                    "port": port,
                    "protocol": super::api::PROTOCOL,
                    "status": status,
                }))
            }
            Err(error) => {
                self.diagnostic(
                    DiagnosticLevel::Error,
                    "api",
                    "本机接口启动失败",
                    Some(serde_json::json!({ "error": error.to_string() })),
                );
                Err(StoreError::new(
                    "api_error",
                    format!("本机接口启动失败：{error}"),
                ))
            }
        }
    }

    /// `api.status`：未启动时返回 `{running:false,protocol:1}`。
    fn api_status_json(&self) -> Value {
        match self.api.as_ref() {
            Some(api) => serde_json::to_value(api.status()).unwrap_or_else(
                |_| serde_json::json!({ "running": false, "protocol": super::api::PROTOCOL }),
            ),
            None => serde_json::json!({
                "running": false,
                "protocol": super::api::PROTOCOL,
            }),
        }
    }

    /// 执行一条命令（失败返回契约 `Reply`，不 panic）。
    pub fn handle(&mut self, command: &Command) -> Reply {
        match self.execute(command) {
            Ok(data) => Reply::ok(data),
            Err(error) => {
                self.diagnostic(
                    DiagnosticLevel::Warn,
                    "application",
                    "命令执行失败",
                    Some(serde_json::json!({
                        "code": error.code,
                        "error": error.message,
                    })),
                );
                Reply::error(&error)
            }
        }
    }

    /// 从契约 JSON 执行（结构错误也是 `Reply`）。
    pub fn handle_json(&mut self, value: &Value) -> Reply {
        match Command::from_json(value) {
            Ok(command) => self.handle(&command),
            Err(error) => Reply::error(&error),
        }
    }

    /// 快照（先按状态机规则清洗桌面状态）。
    pub fn snapshot(&mut self) -> Result<super::store::contracts::Snapshot, StoreError> {
        self.playback.machine_mut().init(&self.store)?;
        self.store.snapshot()
    }

    fn execute(&mut self, command: &Command) -> Result<Value, StoreError> {
        match command {
            Command::Snapshot => {
                Ok(serde_json::to_value(self.snapshot()?).map_err(StoreError::invalid_data)?)
            }
            Command::DesktopPlay(args) => {
                self.playback
                    .play(&self.store, args.mode, args.item.clone(), args.auto_play)?;
                Ok(Value::Null)
            }
            Command::DesktopStop => {
                self.playback.stop(&self.store)?;
                Ok(Value::Null)
            }
            Command::DesktopNext(args) => {
                self.playback.next(&self.store, args.mode, args.direction)?;
                Ok(Value::Null)
            }
            Command::DesktopSettings(args) => {
                self.playback
                    .machine_mut()
                    .settings(&self.store, args.mode, &args.patch)?;
                Ok(Value::Null)
            }
            Command::DesktopPlaylistSave(args) => {
                self.playback.machine_mut().playlist_save(
                    &self.store,
                    args.mode,
                    &args.playlist,
                )?;
                Ok(Value::Null)
            }
            Command::DesktopPlaylistSelect(args) => {
                self.playback
                    .machine_mut()
                    .playlist_select(&self.store, args.mode, &args.id)?;
                Ok(Value::Null)
            }
            Command::DesktopPlaylistDelete(args) => {
                self.playback
                    .machine_mut()
                    .playlist_delete(&self.store, args.mode, &args.id)?;
                Ok(Value::Null)
            }
            Command::DesktopAutoplay(args) => {
                self.playback
                    .autoplay(&self.store, args.mode, args.enabled)?;
                Ok(Value::Null)
            }
            Command::DesktopOutfitFavorite(args) => {
                self.playback.machine_mut().outfit_favorite(
                    &self.store,
                    &args.outfit_id,
                    args.favorite,
                )?;
                Ok(Value::Null)
            }
            Command::DesktopOutfitCustomSave(args) => {
                self.playback.machine_mut().outfit_custom_save(
                    &self.store,
                    args.outfit_id.as_deref(),
                    &args.name,
                    &args.asset_id,
                    args.character_id.as_deref(),
                )?;
                Ok(Value::Null)
            }
            Command::DesktopOutfitCustomRemove(args) => {
                self.playback
                    .machine_mut()
                    .outfit_custom_remove(&self.store, &args.outfit_id)?;
                Ok(Value::Null)
            }
            Command::DesktopOutfitSelect(args) => {
                self.playback
                    .machine_mut()
                    .outfit_select(&self.store, &args.outfit_id)?;
                Ok(Value::Null)
            }
            Command::DesktopOutfitApply(args) => {
                self.playback.machine_mut().outfit_apply(
                    &self.store,
                    &args.outfit_id,
                    &args.target,
                )?;
                Ok(Value::Null)
            }
            Command::DesktopOutfitAssign(args) => {
                self.playback.machine_mut().outfit_assign(
                    &self.store,
                    &args.item,
                    args.outfit_id.as_deref(),
                )?;
                Ok(Value::Null)
            }
            Command::AssetsUsage(args) => {
                require_uuid(&args.id, "id")?;
                Ok(
                    serde_json::to_value(AssetService::new(&self.store).usage(&args.id)?)
                        .map_err(StoreError::invalid_data)?,
                )
            }
            Command::AssetsImport(args) => {
                let paths = args
                    .paths
                    .as_deref()
                    .filter(|paths| !paths.is_empty())
                    .ok_or_else(|| {
                        invalid_request("assets.import 需要提供文件路径（文件选择器在窗口层）")
                    })?;
                if paths.len() > 50 {
                    return Err(invalid_request("assets.import 一次最多导入 50 个文件"));
                }
                for path in paths {
                    let length = path.chars().count();
                    if !(3..=1024).contains(&length) {
                        return Err(invalid_request(
                            "assets.import 的文件路径长度需在 3–1024 之间",
                        ));
                    }
                }
                let imported = AssetService::new(&self.store).import_files(paths)?;
                Ok(serde_json::to_value(imported).map_err(StoreError::invalid_data)?)
            }
            Command::AssetsDelete(args) => {
                require_uuid(&args.id, "id")?;
                // P6：角色/聊天形象还在用的素材不能删（与 `application.ts:204` 同文案）。
                let character_names = {
                    let Application {
                        store,
                        playback,
                        characters,
                        ..
                    } = self;
                    let data = characters.load()?;
                    let mut outfits = DesktopOutfits {
                        store,
                        playback: playback.machine_mut(),
                    };
                    characters.used_by(&data, &mut outfits, &args.id)?
                };
                if let Some(name) = character_names.first() {
                    return Err(StoreError::new(
                        "asset_in_use",
                        format!("角色“{name}”正在使用这个素材，请先在角色页更换"),
                    ));
                }
                AssetService::new(&self.store).delete(&args.id)?;
                Ok(Value::Null)
            }
            Command::DraftSave(args) => {
                self.store.save_draft(&args.spec)?;
                Ok(args.spec.clone())
            }
            Command::DraftDelete(args) => {
                require_uuid(&args.id, "id")?;
                self.store.delete_draft(&args.id)?;
                Ok(Value::Null)
            }
            Command::EventPublish(args) => {
                let published = self.store.publish(&args.spec)?;
                Ok(serde_json::to_value(published).map_err(StoreError::invalid_data)?)
            }
            Command::EventPackageExport(args) => self.package_export(args.source, &args.id),
            Command::EventPackageImport => self.package_import(),
            Command::EventPackageCancel => {
                self.package_cancel
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(Value::Null)
            }
            Command::GenerationProjectSave(args) => {
                let record = self.generation.save(&self.store, &args.project)?;
                Ok(serde_json::to_value(record).map_err(StoreError::invalid_data)?)
            }
            Command::GenerationProjectDelete(args) => {
                require_uuid(&args.id, "id")?;
                self.generation.delete(&self.store, &args.id)?;
                Ok(Value::Null)
            }
            Command::GenerationProjectList => {
                Ok(serde_json::to_value(self.store.generation_projects()?)
                    .map_err(StoreError::invalid_data)?)
            }
            Command::GenerationGenerate(args) => {
                require_uuid(&args.node_id, "nodeId")?;
                let job = self
                    .generation
                    .submit(&self.store, &args.project, &args.node_id)?;
                Ok(serde_json::to_value(job).map_err(StoreError::invalid_data)?)
            }
            Command::GenerationCancel(args) => {
                require_uuid(&args.job_id, "jobId")?;
                let job = self.generation.cancel(&self.store, &args.job_id)?;
                Ok(serde_json::to_value(job).map_err(StoreError::invalid_data)?)
            }
            Command::CharacterSnapshot => Ok(serde_json::to_value(self.character_snapshot()?)
                .map_err(StoreError::invalid_data)?),
            Command::CharacterSave(args) => {
                let character = self.characters.save(&args.character, &self.store)?;
                Ok(serde_json::json!({ "id": character.id }))
            }
            Command::CharacterRemove(args) => {
                let Application {
                    store,
                    playback,
                    characters,
                    chat_root,
                    memory,
                    ..
                } = self;
                let removed = {
                    let mut outfits = DesktopOutfits {
                        store,
                        playback: playback.machine_mut(),
                    };
                    characters.remove(store, &mut outfits, &args.id)?
                };
                if let Some(removed) = removed {
                    chat_logic::forget_character(chat_root, &removed.character.id)?;
                    memory.forget(&removed.character.id)?;
                }
                Ok(Value::Null)
            }
            Command::CharacterActivate(args) => {
                self.characters.activate(&args.id)?;
                Ok(Value::Null)
            }
            Command::CharacterExport(args) => {
                let Application {
                    store,
                    playback,
                    characters,
                    character_dialog,
                    ..
                } = self;
                let outcome = {
                    let mut outfits = DesktopOutfits {
                        store,
                        playback: playback.machine_mut(),
                    };
                    super::characters::export_character(
                        characters,
                        store,
                        &mut outfits,
                        character_dialog.as_ref(),
                        &args.id,
                    )?
                };
                Ok(outcome.to_json())
            }
            Command::CharacterImport(args) => {
                if let Some(paths) = &args.paths {
                    if paths.len() > 10 {
                        return Err(invalid_request("最多一次导入 10 个角色包"));
                    }
                    for path in paths {
                        let length = path.chars().count();
                        if !(3..=1024).contains(&length) {
                            return Err(invalid_request("角色包路径长度需在 3–1024 之间"));
                        }
                    }
                }
                let Application {
                    store,
                    playback,
                    characters,
                    character_dialog,
                    ..
                } = self;
                let added = {
                    let mut outfits = DesktopOutfits {
                        store,
                        playback: playback.machine_mut(),
                    };
                    super::characters::import_characters(
                        characters,
                        store,
                        &mut outfits,
                        character_dialog.as_ref(),
                        args.paths.as_deref(),
                    )?
                };
                Ok(serde_json::json!({ "added": added }))
            }
            Command::CharacterPrefs(args) => {
                self.characters.update_prefs(&args.id, &args.prefs)?;
                Ok(Value::Null)
            }
            Command::CharacterOutfitLook(args) => {
                let Application {
                    store,
                    playback,
                    characters,
                    ..
                } = self;
                let assets = LibraryAssets::new(store);
                let mut outfits = DesktopOutfits {
                    store,
                    playback: playback.machine_mut(),
                };
                characters.outfit_look(
                    &args.id,
                    &args.outfit_id,
                    &args.look,
                    &mut outfits,
                    &BuiltinInfo::visible(),
                    &assets,
                )?;
                Ok(Value::Null)
            }
            Command::CharacterVoiceSave(args) => {
                if !args.consent {
                    return Err(invalid_request(
                        "请先确认这是你的声音，或已获得说话人的同意",
                    ));
                }
                let name = trim(&args.name);
                if name.is_empty() || name.chars().count() > 60 {
                    return Err(invalid_request("录音名需为 1–60 个字符"));
                }
                if args.wav.chars().count() < 100 || args.wav.chars().count() > 4_000_000 {
                    return Err(invalid_request("录音数据需为 100 B–4 MB 的 base64"));
                }
                let wav = super::characters::decode_base64(&args.wav)
                    .ok_or_else(|| invalid_request("录音数据不正确"))?;
                let result = self
                    .characters
                    .voice_save(&self.store, &args.id, &wav, name)?;
                Ok(serde_json::json!({
                    "assetId": result.asset_id,
                    "seconds": result.seconds,
                }))
            }
            Command::CharacterImageUse(args) => {
                let Application {
                    store,
                    playback,
                    characters,
                    ..
                } = self;
                let mut outfits = DesktopOutfits {
                    store,
                    playback: playback.machine_mut(),
                };
                characters.image_use(
                    store,
                    &mut outfits,
                    &args.id,
                    args.kind.as_str(),
                    &args.asset_id,
                )?;
                Ok(Value::Null)
            }
            Command::CharacterEnsureDefaults(_) => {
                let Application {
                    store,
                    playback,
                    characters,
                    ..
                } = self;
                let made = {
                    let mut outfits = DesktopOutfits {
                        store,
                        playback: playback.machine_mut(),
                    };
                    characters.ensure_default_outfits(store, &mut outfits)?
                };
                Ok(serde_json::json!({ "made": made }))
            }
            Command::CharacterDraft(_)
            | Command::CharacterAppearance(_)
            | Command::CharacterImage(_)
            | Command::CharacterGeneration(_) => {
                Err(super::characters::unavailable(MSG_REMOTE_UNAVAILABLE))
            }
            Command::ChatSessionList(_) => {
                let names = self.character_names()?;
                Ok(
                    serde_json::to_value(chat_logic::recent_sessions(&self.chat_root, &names)?)
                        .map_err(StoreError::invalid_data)?,
                )
            }
            Command::ChatSessionGet(args) => {
                let character = self.resolve_character(args.character_id.as_deref())?;
                let session = chat_logic::read_session_id(&self.chat_root, Some(&character))?;
                Ok(serde_json::to_value(chat_logic::session_state(
                    &self.chat_root,
                    Some(&character),
                    session,
                    chat_logic::DEFAULT_PAGE_LIMIT,
                )?)
                .map_err(StoreError::invalid_data)?)
            }
            Command::ChatSessionMessages(args) => {
                let character = self.resolve_character(args.character_id.as_deref())?;
                let session = match &args.session_id {
                    Some(session) => {
                        chat_logic::validate_session_id(session)?;
                        Some(session.clone())
                    }
                    None => chat_logic::read_session_id(&self.chat_root, Some(&character))?,
                };
                let messages =
                    chat_logic::history(&self.chat_root, Some(&character), session.as_deref())?;
                let offset = args.offset.unwrap_or(0);
                let limit = args.limit.unwrap_or(chat_logic::DEFAULT_PAGE_LIMIT);
                Ok(
                    serde_json::to_value(chat_logic::page(&messages, offset, limit))
                        .map_err(StoreError::invalid_data)?,
                )
            }
            Command::ChatSessionAppend(args) => {
                let character = self.resolve_character(args.character_id.as_deref())?;
                let message = chat_logic::message_from_input(&args.message);
                let stored = chat_logic::append_message(
                    &self.chat_root,
                    &chat_logic::character_key(Some(&character)),
                    &message,
                )?;
                Ok(serde_json::to_value(stored).map_err(StoreError::invalid_data)?)
            }
            Command::ChatSessionAttach(args) => {
                let character = self.resolve_character(args.character_id.as_deref())?;
                chat_logic::write_session_id(&self.chat_root, Some(&character), &args.session_id)?;
                Ok(Value::Null)
            }
            Command::ChatSessionClear(args) => {
                let character = self.resolve_character(args.character_id.as_deref())?;
                chat_logic::clear_session(&self.chat_root, Some(&character))?;
                Ok(Value::Null)
            }
            Command::ChatSessionForget(args) => {
                let character = self.resolve_character(args.character_id.as_deref())?;
                if character == super::characters::BUILTIN_CHARACTER {
                    return Err(invalid_request("内置角色不能删除"));
                }
                chat_logic::forget_character(&self.chat_root, &character)?;
                Ok(Value::Null)
            }
            Command::MemoryList(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                let mut items = self.memory.list(&character)?;
                items.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
                let memories: Vec<memory_logic::TulingMemory> =
                    items.iter().map(memory_logic::memory_view).collect();
                let relationship = memory_logic::for_user(&self.memory.relationship(&character)?);
                Ok(serde_json::json!({
                    "memories": memories,
                    "relationship": relationship,
                }))
            }
            Command::MemoryOverview(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                let overview = self.memory.overview(&character, args.since)?;
                let notes = memory_logic::notes_view(&overview);
                Ok(serde_json::json!({
                    "count": overview.count,
                    "enabled": overview.enabled,
                    "receipts": overview.receipts,
                    "introduced": overview.introduced,
                    "intro": overview.enabled && !overview.introduced,
                    "notes": notes,
                }))
            }
            Command::MemoryAdd(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                let now = memory_logic::Moment::now();
                let added = self.memory.add(&character, &args.text, &now)?;
                Ok(match added {
                    Some(memory) => serde_json::to_value(memory_logic::memory_view(&memory))
                        .map_err(StoreError::invalid_data)?,
                    None => Value::Null,
                })
            }
            Command::MemoryEdit(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                let changed = self.memory.edit(&character, &args.id, &args.text)?;
                Ok(serde_json::json!({ "changed": changed }))
            }
            Command::MemoryRemove(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                require_uuid(&args.id, "id")?;
                let removed = self.memory.remove(&character, &args.id)?;
                Ok(serde_json::json!({ "memory": removed }))
            }
            Command::MemoryRestore(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                self.memory.restore(&character, &args.memory)?;
                Ok(Value::Null)
            }
            Command::MemoryPin(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                require_uuid(&args.id, "id")?;
                let changed = self.memory.pin(&character, &args.id, args.pinned)?;
                Ok(serde_json::json!({ "changed": changed }))
            }
            Command::MemoryUndo(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                require_uuid(&args.note, "note")?;
                let changed = self.memory.undo(&character, &args.note)?;
                Ok(serde_json::json!({ "changed": changed }))
            }
            Command::MemoryClear(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                self.memory.clear(&character)?;
                Ok(Value::Null)
            }
            Command::MemoryForget(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                self.memory.forget(&character)?;
                Ok(Value::Null)
            }
            Command::MemoryOptions(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                if args.introduced == Some(false) {
                    return Err(invalid_request("introduced 只接受 true"));
                }
                self.memory.configure(
                    &character,
                    &memory_logic::MemoryOptions {
                        enabled: args.enabled,
                        receipts: args.receipts,
                        introduced: args.introduced,
                    },
                )?;
                Ok(serde_json::to_value(self.memory.options(&character)?)
                    .map_err(StoreError::invalid_data)?)
            }
            Command::MemoryRelationship(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                let stored = memory_logic::from_user(args.text.trim());
                self.memory.set_relationship(&character, &stored)?;
                Ok(serde_json::json!({
                    "relationship": memory_logic::for_user(&self.memory.relationship(&character)?),
                }))
            }
            Command::MemoryApply(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                let mut ops = args.ops.clone();
                memory_logic::normalize_ops(&mut ops)?;
                let via = args.via.unwrap_or(memory_logic::MemoryVia::Chat);
                let now = match args.at {
                    Some(millis) => memory_logic::Moment::from_millis(millis),
                    None => memory_logic::Moment::now(),
                };
                let note = self
                    .memory
                    .apply(&character, &ops, &args.refs, via, &now, args.quiet)?;
                Ok(serde_json::json!({ "note": note }))
            }
            Command::MemoryDiary(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                self.memory
                    .add_diary(&character, args.text.as_deref(), args.until)?;
                Ok(serde_json::json!({
                    "diaryUpTo": self.memory.diary_up_to(&character)?,
                }))
            }
            Command::MemoryTidy(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                let mut ops = args.ops.clone();
                memory_logic::normalize_ops(&mut ops)?;
                let today = args.today.clone().unwrap_or_else(memory_logic::day_of);
                let changed =
                    self.memory
                        .tidy(&character, &ops, &args.refs, &args.relationship, &today)?;
                Ok(serde_json::json!({ "changed": changed }))
            }
            Command::MemoryCounted(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                let due = self.memory.counted(&character)?;
                Ok(serde_json::json!({ "due": due }))
            }
            Command::MemorySearch(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                let items = self.memory.list(&character)?;
                let query = memory_logic::MemoryQuery {
                    kinds: args.kinds.clone(),
                    via: args.via,
                    pinned: args.pinned,
                    query: args.query.clone(),
                    limit: args.limit,
                };
                let found: Vec<memory_logic::TulingMemory> = memory_logic::search(&items, &query)
                    .iter()
                    .map(memory_logic::memory_view)
                    .collect();
                Ok(serde_json::to_value(found).map_err(StoreError::invalid_data)?)
            }
            Command::MemoryVectors(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                let items = self.memory.vectors(&character, &args.model)?;
                Ok(serde_json::json!({ "model": args.model, "items": items }))
            }
            Command::MemoryVectorsSave(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                self.memory
                    .save_vectors(&character, &args.model, &args.items)?;
                Ok(Value::Null)
            }
            Command::MemoryUsed(args) => {
                let character = self.resolve_character(args.character.as_deref())?;
                for id in &args.ids {
                    require_uuid(id, "ids")?;
                }
                self.memory.used(
                    &character,
                    &args.ids,
                    &memory_logic::iso_from_millis(memory_logic::now_ms()),
                )?;
                Ok(Value::Null)
            }
            Command::AssistantStatus => Ok(
                serde_json::to_value(self.sidecar.status()).map_err(StoreError::invalid_data)?
            ),
            Command::AssistantStart => {
                let ready = self.sidecar.start().map_err(sidecar_error)?;
                Ok(serde_json::json!({
                    "ready": ready,
                    "status": self.sidecar.status(),
                }))
            }
            Command::AssistantRequest(args) => {
                require_uuid(&args.session_id, "sessionId")?;
                if let Some(task_id) = &args.task_id {
                    require_uuid(task_id, "taskId")?;
                }
                if let Some(timeout_ms) = args.timeout_ms {
                    if !(1..=3_600_000).contains(&timeout_ms) {
                        return Err(invalid_request("timeoutMs 需在 1–3600000 之间"));
                    }
                }
                if let Some(data) = &args.data {
                    let size = serde_json::to_string(data)
                        .map(|text| text.encode_utf16().count())
                        .unwrap_or(usize::MAX);
                    if size > MAX_MESSAGE_UTF16 {
                        return Err(invalid_request("助手请求超过大小限制"));
                    }
                }
                let timeout = args.timeout_ms.map(std::time::Duration::from_millis);
                let data = self
                    .sidecar
                    .request(
                        args.request_type,
                        &args.session_id,
                        args.task_id.as_deref(),
                        args.data.clone(),
                        timeout,
                    )
                    .map_err(sidecar_error)?;
                Ok(data)
            }
            Command::AssistantCancel(args) => {
                require_uuid(&args.session_id, "sessionId")?;
                require_uuid(&args.task_id, "taskId")?;
                let cancelled = self
                    .sidecar
                    .cancel(&args.session_id, &args.task_id)
                    .map_err(sidecar_error)?;
                Ok(serde_json::json!({ "cancelled": cancelled }))
            }
            Command::AssistantClose => {
                self.sidecar.close();
                Ok(
                    serde_json::to_value(self.sidecar.status())
                        .map_err(StoreError::invalid_data)?,
                )
            }
            Command::AssistantEvents(args) => {
                let limit = args.limit.unwrap_or(200);
                if !(1..=1000).contains(&limit) {
                    return Err(invalid_request("limit 需在 1–1000 之间"));
                }
                let events = self.sidecar.take_events(limit);
                Ok(serde_json::json!({
                    "events": events,
                    "remaining": self.sidecar.status().events,
                }))
            }
            Command::ApiStart => self.api_start(),
            Command::ApiStatus => Ok(self.api_status_json()),
            Command::DiagnosticsLog(args) => {
                if args.scope.trim().is_empty() || args.scope.chars().count() > 100 {
                    return Err(invalid_request("scope 需为 1–100 字"));
                }
                if args.message.chars().count() > 4000 {
                    return Err(invalid_request("message 最多 4000 字"));
                }
                if let Some(details) = &args.details {
                    let size = serde_json::to_string(details)
                        .map(|text| text.chars().count())
                        .unwrap_or(usize::MAX);
                    if size > 16 * 1024 {
                        return Err(invalid_request("details 最多 16 KiB"));
                    }
                }
                self.diagnostic(args.level, &args.scope, &args.message, args.details.clone());
                Ok(Value::Null)
            }
            Command::DiagnosticsReport => {
                let snapshot = self.snapshot()?;
                let environment = collect_environment(self.store.root());
                let report = self
                    .diagnostics
                    .create_report(&snapshot, environment)
                    .map_err(|error| {
                        StoreError::new("diagnostics_error", format!("诊断报告生成失败：{error}"))
                    })?;
                Ok(serde_json::json!({
                    "report": self.diagnostics.report_path().display().to_string(),
                    "characters": report.chars().count(),
                }))
            }
        }
    }

    /// 占用作品包操作槽（同一时间只允许一个）。
    fn begin_package_operation(&self) -> Result<PackageBusyGuard, StoreError> {
        if self
            .package_busy
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(StoreError::new(
                CODE_BUSY,
                "请等待当前作品包操作完成，或先取消",
            ));
        }
        self.package_cancel
            .store(false, std::sync::atomic::Ordering::SeqCst);
        Ok(PackageBusyGuard(self.package_busy.clone()))
    }

    /// `event.package.export`：对话框 → 冻结版本 → 写包。
    fn package_export(
        &self,
        source: super::archive::PackageSource,
        id: &str,
    ) -> Result<Value, StoreError> {
        require_uuid(id, "id")?;
        let _guard = self.begin_package_operation()?;
        let suggested = super::archive::export_file_name(&self.store, source, id)
            .map_err(|error| error.into_store())?;
        let Some(destination) = self.package_port.save(&suggested) else {
            return Ok(serde_json::json!({ "cancelled": true }));
        };
        let observer = PackageCancelObserver {
            cancel: self.package_cancel.clone(),
        };
        let outcome =
            super::archive::export_package(&self.store, source, id, &destination, &observer)
                .map_err(|error| error.into_store())?;
        Ok(outcome.to_json())
    }

    /// `event.package.import`：对话框 → 解包校验 → 事务导入。
    fn package_import(&self) -> Result<Value, StoreError> {
        let _guard = self.begin_package_operation()?;
        let Some(path) = self.package_port.open() else {
            return Ok(serde_json::json!({ "cancelled": true }));
        };
        let observer = PackageCancelObserver {
            cancel: self.package_cancel.clone(),
        };
        let probe = PackagePortProbe {
            port: self.package_port.as_ref(),
        };
        let outcome = super::archive::import_package(&self.store, &path, &probe, &observer)
            .map_err(|error| error.into_store())?;
        Ok(outcome.to_json())
    }
}

/// 侧车错误 → 契约错误（保留 TS 文案，code 由错误分类决定）。
fn sidecar_error(error: SidecarError) -> StoreError {
    StoreError::new(error.code(), error.message)
}

/// 侧车诊断观察者：宿主生命周期/失败写进同一诊断链路（P7）。
struct DiagnosticSidecarObserver {
    diagnostics: Arc<DiagnosticLog>,
}

impl SidecarObserver for DiagnosticSidecarObserver {
    fn record(&self, level: DiagnosticLevel, scope: &str, message: &str, details: Value) {
        self.diagnostics
            .record(level, scope, message, Some(details));
    }
}

/// Lively 配置目录：`TOO_LIVELY_PROFILE` → `%LOCALAPPDATA%/Lively Wallpaper` → `<data>/lively`。
fn default_lively_profile(data_root: &Path) -> std::path::PathBuf {
    if let Some(raw) = std::env::var_os("TOO_LIVELY_PROFILE") {
        if !raw.is_empty() {
            return std::path::PathBuf::from(raw);
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let path = std::path::PathBuf::from(local).join("Lively Wallpaper");
        if path.is_dir() {
            return path;
        }
    }
    data_root.join("lively")
}

/// 诊断脱敏的额外路径（exe 目录/仓库根；与 TS `[appDir, resourceRoot]` 对应）。
fn default_app_paths() -> Vec<std::path::PathBuf> {
    let mut paths = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            paths.push(dir.to_path_buf());
        }
        paths.push(exe);
    }
    if let Some(root) = super::repo_root() {
        paths.push(root);
    }
    paths
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::store::contracts::{is_uuid, DesktopItem, PlaylistTiming};
    use crate::logic::store::{Store, StoreOptions, DESKTOP_STATE_KEY, SETTINGS_KEY};
    use rusqlite::{params, Connection};
    use serde_json::json;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "desktop-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn image_id() -> String {
        "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".to_string()
    }

    fn second_image_id() -> String {
        "bbbbbbbb-cccc-4ddd-8eee-ffffffffffff".to_string()
    }

    fn video_id() -> String {
        "123e4567-e89b-12d3-a456-426614174000".to_string()
    }

    fn seed_asset(store: &Store, id: &str, file: &str, kind: &str, duration_ms: Option<i64>) {
        std::fs::write(store.root().join("assets").join(file), b"fake").unwrap();
        let asset = json!({
            "id": id,
            "name": file,
            "kind": kind,
            "createdAt": "2026-11-28T10:00:00.000Z",
            "bytes": 4,
            "width": if kind == "audio" { 0 } else { 640 },
            "height": if kind == "audio" { 0 } else { 480 },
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

    fn event_spec(video: &str) -> Value {
        json!({
            "id": "cccccccc-dddd-4eee-8fff-aaaaaaaaaaaa",
            "name": "测试演出",
            "assetId": video,
            "durationMs": 3000,
            "actions": [],
            "fit": "cover",
            "muted": true
        })
    }

    fn ok(reply: Reply) -> Value {
        assert!(reply.ok, "命令失败：{:?}", reply);
        reply.data.unwrap_or(Value::Null)
    }

    #[test]
    fn open_clears_autoplay_and_interactive_current() {
        let root = temp_dir("init");
        {
            let store = Store::open_with(&root, StoreOptions::primary()).unwrap();
            seed_asset(&store, &image_id(), "image.png", "image", None);
            let mut state = store.desktop_state().unwrap();
            state.profiles.wallpaper.settings.wallpaper_id = Some(image_id());
            state.profiles.wallpaper.current = Some(DesktopItem::asset(image_id()));
            state.profiles.wallpaper.auto_play = true;
            state.profiles.tuling.current = Some(DesktopItem {
                kind: ItemKind::Event,
                id: video_id(),
            });
            state.profiles.tuling.auto_play = true;
            store.save_desktop_state(&state).unwrap();
        }
        let mut app = Application::open(&root).unwrap();
        ok(app.handle_json(&json!({"type":"snapshot"})));
        let state = app.playback().state().unwrap();
        assert!(!state.profiles.wallpaper.auto_play);
        assert!(!state.profiles.tuling.auto_play);
        assert_eq!(
            state.profiles.wallpaper.current,
            Some(DesktopItem::asset(image_id()))
        );
        assert!(state.profiles.tuling.current.is_none(), "互动演出不恢复");
        // 清洗结果已落盘。
        let persisted = app.store().desktop_state().unwrap();
        assert!(!persisted.profiles.wallpaper.auto_play);
        assert!(persisted.profiles.tuling.current.is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn play_stop_phase_machine_and_persistence() {
        let root = temp_dir("play-stop");
        let mut app = Application::open(&root).unwrap();
        seed_asset(app.store(), &image_id(), "image.png", "image", None);
        ok(app.handle_json(&json!({
            "type": "desktop.play",
            "mode": "wallpaper",
            "item": {"kind": "asset", "id": image_id()},
            "autoPlay": true
        })));
        assert_eq!(app.phase(), Some(Phase::Running));
        let state = app.store().desktop_state().unwrap();
        assert_eq!(state.active_mode, Some(DesktopMode::Wallpaper));
        assert_eq!(
            state.profiles.wallpaper.current,
            Some(DesktopItem::asset(image_id()))
        );
        assert_eq!(
            state.profiles.wallpaper.settings.wallpaper_id,
            Some(image_id())
        );
        assert!(state.profiles.wallpaper.auto_play);

        ok(app.handle_json(&json!({"type": "desktop.stop"})));
        assert_eq!(app.phase(), Some(Phase::Idle));
        let state = app.store().desktop_state().unwrap();
        assert_eq!(state.active_mode, None);
        assert!(!state.profiles.wallpaper.auto_play);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn settings_patch_updates_rotation_playlist_and_autoplay() {
        let root = temp_dir("settings");
        let mut app = Application::open(&root).unwrap();
        seed_asset(app.store(), &image_id(), "a.png", "image", None);
        seed_asset(app.store(), &second_image_id(), "b.png", "image", None);
        ok(app.handle_json(&json!({
            "type": "desktop.settings",
            "mode": "wallpaper",
            "patch": {"rotationIds": [image_id(), second_image_id()], "rotationMinutes": 5, "volume": 30}
        })));
        let state = app.store().desktop_state().unwrap();
        let list = &state.profiles.wallpaper.playlists[0];
        assert_eq!(list.items.len(), 2);
        assert_eq!(list.interval_seconds, 300);
        assert_eq!(list.timing, PlaylistTiming::Interval);
        assert!(state.profiles.wallpaper.auto_play);
        assert_eq!(state.profiles.wallpaper.settings.volume, 30);
        assert_eq!(app.store().settings().unwrap().volume, 30);

        ok(app.handle_json(
            &json!({"type":"desktop.settings","mode":"wallpaper","patch":{"paused":true}}),
        ));
        let state = app.store().desktop_state().unwrap();
        assert!(!state.profiles.wallpaper.auto_play);
        assert!(state.profiles.wallpaper.settings.paused);

        // 不存在的素材被拒绝，且不改动设置。
        let reply = app.handle_json(&json!({
            "type": "desktop.settings",
            "mode": "wallpaper",
            "patch": {"rotationIds": [video_id()]}
        }));
        assert!(!reply.ok);
        assert_eq!(
            reply.code.as_deref(),
            Some(crate::logic::store::CODE_ASSET_MISSING)
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn playlist_save_select_delete_and_constraints() {
        let root = temp_dir("playlists");
        let mut app = Application::open(&root).unwrap();
        seed_asset(app.store(), &image_id(), "a.png", "image", None);
        let new_list = json!({
            "id": "dddddddd-eeee-4fff-8aaa-bbbbbbbbbbbb",
            "name": "  周末壁纸  ",
            "items": [{"kind": "asset", "id": image_id()}],
            "order": "sequence",
            "intervalSeconds": 600,
            "timing": "interval"
        });
        ok(app.handle_json(&json!({
            "type": "desktop.playlist.save",
            "mode": "wallpaper",
            "playlist": new_list.clone()
        })));
        let state = app.store().desktop_state().unwrap();
        let saved = state
            .profiles
            .wallpaper
            .playlist("dddddddd-eeee-4fff-8aaa-bbbbbbbbbbbb")
            .unwrap();
        assert_eq!(saved.name, "周末壁纸");
        assert_eq!(state.profiles.wallpaper.selected_playlist_id, saved.id);
        assert!(!state.profiles.wallpaper.auto_play);

        let event_list = json!({
            "id": "eeeeeeee-ffff-4aaa-8bbb-cccccccccccc",
            "name": "演出",
            "items": [{"kind": "event", "id": video_id()}],
            "order": "sequence",
            "intervalSeconds": 600,
            "timing": "duration"
        });
        let reply = app.handle_json(&json!({
            "type": "desktop.playlist.save",
            "mode": "wallpaper",
            "playlist": event_list
        }));
        assert_eq!(reply.code.as_deref(), Some(CODE_INVALID_PLAYLIST));
        assert_eq!(reply.error.as_deref(), Some(MSG_EVENT_TULING_ONLY));

        ok(app.handle_json(&json!({
            "type": "desktop.playlist.select",
            "mode": "wallpaper",
            "id": "dddddddd-eeee-4fff-8aaa-bbbbbbbbbbbb"
        })));
        ok(app.handle_json(&json!({
            "type": "desktop.playlist.delete",
            "mode": "wallpaper",
            "id": "dddddddd-eeee-4fff-8aaa-bbbbbbbbbbbb"
        })));
        let state = app.store().desktop_state().unwrap();
        assert_eq!(state.profiles.wallpaper.playlists.len(), 1);
        let last = state.profiles.wallpaper.playlists[0].id.clone();
        let reply = app.handle_json(&json!({
            "type": "desktop.playlist.delete",
            "mode": "wallpaper",
            "id": last
        }));
        assert_eq!(reply.code.as_deref(), Some(CODE_PLAYLIST_REQUIRED));
        assert_eq!(reply.error.as_deref(), Some(MSG_PLAYLIST_REQUIRED));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn outfit_ownership_round_trip() {
        let root = temp_dir("outfit-ownership");
        let custom_id = {
            let mut app = Application::open(&root).unwrap();
            seed_asset(app.store(), &image_id(), "outfit.png", "image", None);
            ok(app.handle_json(&json!({
                "type": "desktop.outfit.custom.save",
                "name": " 我的装扮 ",
                "assetId": image_id()
            })));
            let state = app.store().desktop_state().unwrap();
            assert_eq!(state.custom_outfits.len(), 1);
            let outfit = &state.custom_outfits[0];
            assert!(is_custom_outfit_id(&outfit.id));
            assert_eq!(outfit.name, "我的装扮");
            assert_eq!(state.selected_outfit_id, outfit.id);
            let id = outfit.id.clone();
            ok(app.handle_json(&json!({
                "type": "desktop.outfit.assign",
                "item": {"kind": "asset", "id": image_id()},
                "outfitId": id
            })));
            ok(app.handle_json(&json!({
                "type": "desktop.outfit.favorite",
                "outfitId": id,
                "favorite": true
            })));
            let state = app.store().desktop_state().unwrap();
            assert_eq!(state.outfit_assignments.len(), 1);
            assert!(state.character_asset_ids.contains(&image_id()));
            assert_eq!(state.favorite_outfit_ids, vec![id.clone()]);
            id
        };
        // 重开：归属/收藏/自定义装扮都还在。
        let mut app = Application::open(&root).unwrap();
        ok(app.handle_json(&json!({"type":"snapshot"})));
        let state = app.store().desktop_state().unwrap();
        assert_eq!(state.custom_outfits.len(), 1);
        assert_eq!(
            state.outfit_assignments[0].outfit_id.as_deref(),
            Some(custom_id.as_str())
        );
        assert_eq!(state.favorite_outfit_ids, vec![custom_id.clone()]);

        // 删除：归属变 null、收藏移除、选中回衬衣，素材记录保留。
        ok(app.handle_json(&json!({
            "type": "desktop.outfit.custom.remove",
            "outfitId": custom_id
        })));
        let state = app.store().desktop_state().unwrap();
        assert!(state.custom_outfits.is_empty());
        assert!(state.outfit_assignments[0].outfit_id.is_none());
        assert!(state.favorite_outfit_ids.is_empty());
        assert_eq!(state.selected_outfit_id, "shirt-v1");
        assert_eq!(app.store().assets(false).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn outfit_apply_replaces_playlist_with_explicit_dailies() {
        let root = temp_dir("outfit-apply");
        let mut app = Application::open(&root).unwrap();
        seed_asset(app.store(), &image_id(), "daily.png", "image", None);
        ok(app.handle_json(&json!({
            "type": "desktop.outfit.custom.save",
            "name": "日常套装",
            "assetId": image_id()
        })));
        let id = app.store().desktop_state().unwrap().custom_outfits[0]
            .id
            .clone();
        ok(app.handle_json(&json!({
            "type": "desktop.outfit.assign",
            "item": {"kind": "asset", "id": image_id()},
            "outfitId": id
        })));
        ok(app.handle_json(&json!({
            "type": "desktop.outfit.apply",
            "outfitId": id,
            "target": {"scope": "duplicate"}
        })));
        assert_eq!(app.phase(), Some(Phase::Running));
        let state = app.store().desktop_state().unwrap();
        assert_eq!(state.active_mode, Some(DesktopMode::Tuling));
        let profile = &state.profiles.tuling;
        assert!(profile.auto_play);
        assert_eq!(profile.current, Some(DesktopItem::asset(image_id())));
        assert_eq!(profile.playlists[0].name, "日常套装 · 日常");
        assert_eq!(profile.playlists[0].timing, PlaylistTiming::Duration);
        assert_eq!(
            profile.settings.wallpaper_layout,
            WallpaperLayout::Duplicate
        );

        // 没有显式日常的装扮：拒绝且保留当前列表。
        let before = app.store().desktop_state().unwrap();
        let reply = app.handle_json(&json!({
            "type": "desktop.outfit.apply",
            "outfitId": "shirt-v1",
            "target": {"scope": "duplicate"}
        }));
        assert_eq!(reply.code.as_deref(), Some(CODE_EMPTY_OUTFIT));
        assert_eq!(reply.error.as_deref(), Some(MSG_EMPTY_OUTFIT));
        assert_eq!(app.store().desktop_state().unwrap(), before);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn autoplay_starts_first_item_and_disable_persists() {
        let root = temp_dir("autoplay");
        let mut app = Application::open(&root).unwrap();
        seed_asset(app.store(), &image_id(), "a.png", "image", None);
        let list_id = app
            .store()
            .desktop_state()
            .unwrap()
            .profiles
            .wallpaper
            .playlists[0]
            .id
            .clone();
        ok(app.handle_json(&json!({
            "type": "desktop.playlist.save",
            "mode": "wallpaper",
            "playlist": {
                "id": list_id,
                "name": "我的壁纸",
                "items": [{"kind":"asset","id": image_id()}],
                "order": "sequence",
                "intervalSeconds": 300,
                "timing": "interval"
            }
        })));
        ok(app.handle_json(&json!({"type":"desktop.autoplay","mode":"wallpaper","enabled":true})));
        assert_eq!(app.phase(), Some(Phase::Running));
        let state = app.store().desktop_state().unwrap();
        assert!(state.profiles.wallpaper.auto_play);
        assert_eq!(
            state.profiles.wallpaper.current,
            Some(DesktopItem::asset(image_id()))
        );

        ok(app.handle_json(&json!({"type":"desktop.autoplay","mode":"wallpaper","enabled":false})));
        assert!(
            !app.store()
                .desktop_state()
                .unwrap()
                .profiles
                .wallpaper
                .auto_play
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn next_and_previous_cycle_through_playlist() {
        let root = temp_dir("next");
        let mut app = Application::open(&root).unwrap();
        seed_asset(app.store(), &image_id(), "a.png", "image", None);
        seed_asset(app.store(), &second_image_id(), "b.png", "image", None);
        let list_id = app
            .store()
            .desktop_state()
            .unwrap()
            .profiles
            .wallpaper
            .playlists[0]
            .id
            .clone();
        ok(app.handle_json(&json!({
            "type": "desktop.playlist.save",
            "mode": "wallpaper",
            "playlist": {
                "id": list_id,
                "name": "我的壁纸",
                "items": [{"kind":"asset","id": image_id()}, {"kind":"asset","id": second_image_id()}],
                "order": "sequence",
                "intervalSeconds": 300,
                "timing": "duration"
            }
        })));
        ok(app.handle_json(&json!({"type":"desktop.play","mode":"wallpaper"})));
        let state = app.store().desktop_state().unwrap();
        assert_eq!(
            state.profiles.wallpaper.current,
            Some(DesktopItem::asset(image_id()))
        );
        ok(app.handle_json(&json!({"type":"desktop.next","mode":"wallpaper","direction":"next"})));
        let state = app.store().desktop_state().unwrap();
        assert_eq!(
            state.profiles.wallpaper.current,
            Some(DesktopItem::asset(second_image_id()))
        );
        ok(app.handle_json(
            &json!({"type":"desktop.next","mode":"wallpaper","direction":"previous"}),
        ));
        let state = app.store().desktop_state().unwrap();
        assert_eq!(
            state.profiles.wallpaper.current,
            Some(DesktopItem::asset(image_id()))
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn draft_and_publish_commands_round_trip() {
        let root = temp_dir("drafts");
        let mut app = Application::open(&root).unwrap();
        seed_asset(app.store(), &video_id(), "video.mp4", "video", Some(5000));
        let spec = event_spec(&video_id());
        let reply = app.handle_json(&json!({"type":"draft.save","spec": spec}));
        assert_eq!(ok(reply), spec);
        let reply = app.handle_json(&json!({"type":"event.publish","spec": spec}));
        let published = ok(reply);
        assert_eq!(published["revision"], 1);
        assert!(published["revisionId"].as_str().is_some_and(is_uuid));
        let snapshot = app.snapshot().unwrap();
        assert_eq!(snapshot.drafts.len(), 1);
        assert_eq!(snapshot.published.len(), 1);
        ok(app.handle_json(&json!({"type":"draft.delete","id": spec["id"]})));
        assert!(app.store().drafts(false).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn assets_usage_command_returns_contract_fields() {
        let root = temp_dir("usage");
        let mut app = Application::open(&root).unwrap();
        seed_asset(app.store(), &image_id(), "a.png", "image", None);
        seed_asset(app.store(), &video_id(), "video.mp4", "video", Some(5000));
        let spec = event_spec(&video_id());
        ok(app.handle_json(&json!({"type":"draft.save","spec": spec})));
        ok(app.handle_json(&json!({"type":"event.publish","spec": spec})));
        let usage = ok(app.handle_json(&json!({"type":"assets.usage","id": video_id()})));
        assert_eq!(usage["events"], json!(["测试演出"]));
        assert_eq!(usage["drafts"], json!(["测试演出"]));
        assert_eq!(usage["wallpaper"], false);
        assert_eq!(usage["tuling"], false);
        assert_eq!(usage["playing"], false);
        let reply = app.handle_json(&json!({"type":"assets.usage","id":"not-a-uuid"}));
        assert_eq!(reply.code.as_deref(), Some(CODE_INVALID_REQUEST));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn command_json_is_strict_like_zod() {
        assert!(Command::from_json(&json!({"type":"snapshot"})).is_ok());
        assert!(Command::from_json(&json!({
            "type": "desktop.settings",
            "mode": "wallpaper",
            "patch": {"volume": 10}
        }))
        .is_ok());
        // 未知字段（zod `.strict()`）。
        assert!(Command::from_json(&json!({"type":"snapshot","extra":true})).is_err());
        assert!(Command::from_json(&json!({
            "type": "desktop.settings",
            "mode": "wallpaper",
            "patch": {"unknown": true}
        }))
        .is_err());
        // 未知命令 / 缺字段。
        assert!(Command::from_json(&json!({"type":"desktop.wat"})).is_err());
        assert!(Command::from_json(&json!({"type":"desktop.settings"})).is_err());
        // patch 的显式 null 与缺省要能区分。
        let command = Command::from_json(&json!({
            "type": "desktop.settings",
            "mode": "wallpaper",
            "patch": {"wallpaperDisplayId": null}
        }))
        .unwrap();
        match command {
            Command::DesktopSettings(args) => {
                assert_eq!(args.patch.wallpaper_display_id, Some(None));
            }
            other => panic!("应解析为 desktop.settings：{other:?}"),
        }
        let command = Command::from_json(&json!({
            "type": "desktop.settings",
            "mode": "wallpaper",
            "patch": {}
        }))
        .unwrap();
        match command {
            Command::DesktopSettings(args) => assert_eq!(args.patch.wallpaper_display_id, None),
            other => panic!("应解析为 desktop.settings：{other:?}"),
        }
    }

    #[test]
    fn snapshot_has_p2_subset_and_persists_state_key() {
        let root = temp_dir("snapshot");
        let mut app = Application::open(&root).unwrap();
        seed_asset(app.store(), &image_id(), "a.png", "image", None);
        let snapshot = ok(app.handle_json(&json!({"type":"snapshot"})));
        for key in ["desktop", "assets", "drafts", "published", "settings"] {
            assert!(snapshot.get(key).is_some(), "快照缺少 {key}");
        }
        assert_eq!(snapshot["desktop"]["version"], 1);
        assert!(app.store().meta_get(DESKTOP_STATE_KEY).unwrap().is_some());
        assert!(app.store().meta_get(SETTINGS_KEY).unwrap().is_some());
        let _ = std::fs::remove_dir_all(root);
    }

    /// 现造一张 PNG（默认测试不 spawn、不依赖外部图片）。
    fn write_test_png(path: &Path, width: u32, height: u32) {
        let image =
            image::RgbaImage::from_pixel(width, height, image::Rgba([0x30, 0x60, 0x90, 0xff]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        std::fs::write(path, cursor.into_inner()).unwrap();
    }

    #[test]
    fn assets_import_usage_delete_commands_round_trip() {
        let root = temp_dir("assets-commands");
        let mut app = Application::open(&root).unwrap();
        let source = root.join("导入 图片.png");
        write_test_png(&source, 200, 100);

        let imported = ok(app.handle_json(&json!({
            "type": "assets.import",
            "purpose": "wallpaper",
            "paths": [source.to_string_lossy()]
        })));
        let assets = imported.as_array().unwrap();
        assert_eq!(assets.len(), 1);
        let asset = &assets[0];
        let id = asset["id"].as_str().unwrap().to_string();
        assert!(is_uuid(&id));
        assert_eq!(asset["name"], "导入 图片.png");
        assert_eq!(asset["kind"], "image");
        assert_eq!(asset["width"], 200);
        assert_eq!(asset["height"], 100);
        assert_eq!(asset["durationMs"], Value::Null);
        assert_eq!(asset["source"], "import");
        assert_eq!(asset["url"], format!("too-asset://media/{id}"));
        assert_eq!(asset["thumbnail"], format!("too-asset://media/{id}/thumb"));

        let usage = ok(app.handle_json(&json!({"type": "assets.usage", "id": id})));
        assert_eq!(
            usage,
            json!({"events":[],"drafts":[],"wallpaper":false,"tuling":false,"playing":false})
        );
        let media = root.join("assets").join(format!("{id}.png"));
        let thumbnail = root.join("assets").join(format!("{id}.thumb.png"));
        assert!(media.exists() && thumbnail.exists());

        ok(app.handle_json(&json!({"type": "assets.delete", "id": id})));
        assert!(!media.exists());
        assert!(!thumbnail.exists());
        assert!(app.store().assets(false).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn assets_import_and_delete_argument_validation() {
        let root = temp_dir("assets-args");
        let mut app = Application::open(&root).unwrap();
        // 没有 paths（窗口层弹选择器；逻辑层明确拒绝）。
        let reply = app.handle_json(&json!({"type": "assets.import"}));
        assert_eq!(reply.code.as_deref(), Some(CODE_INVALID_REQUEST));
        let reply = app.handle_json(&json!({"type": "assets.import", "paths": []}));
        assert_eq!(reply.code.as_deref(), Some(CODE_INVALID_REQUEST));
        // zod：最多 50 个、每个 3-1024 字符。
        let too_many: Vec<String> = (0..51)
            .map(|index| format!("C:/media/{index}.png"))
            .collect();
        let reply = app.handle_json(&json!({"type": "assets.import", "paths": too_many}));
        assert_eq!(reply.code.as_deref(), Some(CODE_INVALID_REQUEST));
        let reply = app.handle_json(&json!({"type": "assets.import", "paths": ["C:/a.png", "ab"]}));
        assert_eq!(reply.code.as_deref(), Some(CODE_INVALID_REQUEST));
        // 未知 purpose（zod enum）。
        assert!(Command::from_json(&json!({
            "type": "assets.import",
            "purpose": "other",
            "paths": ["C:/media/a.png"]
        }))
        .is_err());
        // 全部失败 → import_failed（逐文件中文原因）。
        let missing = root.join("missing.png");
        let reply = app.handle_json(&json!({
            "type": "assets.import",
            "paths": [missing.to_string_lossy()]
        }));
        assert_eq!(reply.code.as_deref(), Some("import_failed"));
        assert!(reply
            .error
            .as_deref()
            .is_some_and(|text| text.contains("missing.png：找不到这个文件")));
        // 删除 id 必须是 uuid（zod）。
        let reply = app.handle_json(&json!({"type": "assets.delete", "id": "not-a-uuid"}));
        assert_eq!(reply.code.as_deref(), Some(CODE_INVALID_REQUEST));
        // 删除不存在的素材 → asset_missing。
        let reply = app.handle_json(&json!({
            "type": "assets.delete",
            "id": "123e4567-e89b-42d3-a456-426614174000"
        }));
        assert_eq!(reply.code.as_deref(), Some("asset_missing"));
        let _ = std::fs::remove_dir_all(root);
    }

    /// P4a 命令接线：`desktop.play/stop/next` 必须走到媒体宿主。
    struct HostProbe {
        calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        phase: crate::logic::playback::Phase,
    }

    impl crate::logic::playback::PlaybackHost for HostProbe {
        fn phase(&self) -> crate::logic::playback::Phase {
            self.phase
        }

        fn apply(
            &mut self,
            _store: &Store,
            mode: DesktopMode,
            _state: &DesktopState,
            item: &DesktopItem,
            _revision: Option<&crate::logic::store::contracts::PublishedEvent>,
            auto_play: bool,
        ) -> Result<(), StoreError> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("apply:{mode:?}:{}:{auto_play}", item.id));
            self.phase = crate::logic::playback::Phase::Running;
            Ok(())
        }

        fn stop(&mut self) -> Result<(), StoreError> {
            self.calls.lock().unwrap().push("stop".to_string());
            self.phase = crate::logic::playback::Phase::Idle;
            Ok(())
        }

        fn tick(&mut self) -> Vec<crate::logic::playback::RuntimeEvent> {
            Vec::new()
        }

        fn close(&mut self) {
            self.phase = crate::logic::playback::Phase::Idle;
        }
    }

    #[test]
    fn desktop_commands_route_through_the_media_host() {
        use crate::logic::playback::PlaybackController;
        let root = temp_dir("command-wiring");
        let store = Store::open_with(&root, StoreOptions::primary()).unwrap();
        seed_asset(&store, &image_id(), "a.png", "image", None);
        seed_asset(&store, &second_image_id(), "b.png", "image", None);
        let mut state = store.desktop_state().unwrap();
        state.profiles.wallpaper.playlists[0].items = vec![
            DesktopItem::asset(image_id()),
            DesktopItem::asset(second_image_id()),
        ];
        state.profiles.wallpaper.playlists[0].timing = PlaylistTiming::Interval;
        state.profiles.wallpaper.playlists[0].interval_seconds = 300;
        store.save_desktop_state(&state).unwrap();
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let host = HostProbe {
            calls: calls.clone(),
            phase: crate::logic::playback::Phase::Idle,
        };
        let mut app = Application::with_playback(
            store,
            PlaybackController::new(DesktopPlayback::new(), Box::new(host)),
        );
        ok(app.handle_json(&json!({
            "type": "desktop.play",
            "mode": "wallpaper",
            "item": {"kind": "asset", "id": image_id()},
            "autoPlay": true
        })));
        assert_eq!(app.phase(), Some(Phase::Running));
        ok(app.handle_json(&json!({"type":"desktop.next","mode":"wallpaper","direction":"next"})));
        assert_eq!(
            app.store()
                .desktop_state()
                .unwrap()
                .profiles
                .wallpaper
                .current,
            Some(DesktopItem::asset(second_image_id())),
            "next 走状态机选目标"
        );
        ok(app.handle_json(&json!({"type": "desktop.stop"})));
        assert_eq!(app.phase(), Some(Phase::Idle));
        assert_eq!(app.store().desktop_state().unwrap().active_mode, None);
        let calls = calls.lock().unwrap();
        assert_eq!(
            calls
                .iter()
                .filter(|call| call.starts_with("apply:"))
                .count(),
            2
        );
        assert!(calls.iter().any(|call| call == "stop"));
        drop(calls);
        let _ = std::fs::remove_dir_all(root);
    }

    // ------------------------------------------------------------------
    // P5a：作品包命令（虚拟文件对话框端口 + 假探测）
    // ------------------------------------------------------------------

    /// 测试用作品包端口：固定保存/打开路径 + 假媒体探测。
    struct FakePackagePort {
        save: PathBuf,
        open: PathBuf,
        probe: crate::logic::assets::ProbeInfo,
    }

    impl PackagePort for FakePackagePort {
        fn save(&self, _suggested_name: &str) -> Option<PathBuf> {
            Some(self.save.clone())
        }

        fn open(&self) -> Option<PathBuf> {
            Some(self.open.clone())
        }

        fn probe(
            &self,
            _path: &Path,
            _kind: crate::logic::assets::AssetKind,
        ) -> Result<crate::logic::assets::ProbeInfo, StoreError> {
            Ok(self.probe.clone())
        }
    }

    /// 取消对话框的端口（`save`/`open` 返回 `None`）。
    struct CancelledPackagePort;

    impl PackagePort for CancelledPackagePort {
        fn save(&self, _suggested_name: &str) -> Option<PathBuf> {
            None
        }

        fn open(&self) -> Option<PathBuf> {
            None
        }

        fn probe(
            &self,
            _path: &Path,
            _kind: crate::logic::assets::AssetKind,
        ) -> Result<crate::logic::assets::ProbeInfo, StoreError> {
            unreachable!("取消对话框不会探测")
        }
    }

    fn video_asset_row(store: &Store, id: &str, name: &str) {
        let file = format!("{id}.mp4");
        let path = store.root().join("assets").join(&file);
        std::fs::create_dir_all(store.root().join("assets")).unwrap();
        std::fs::write(&path, format!("P5A-{name}-{}", "y".repeat(512))).unwrap();
        std::fs::write(
            store.root().join("assets").join(format!("{id}.thumb.png")),
            b"P5A-THUMB",
        )
        .unwrap();
        store
            .insert_asset(
                id,
                &file,
                &json!({
                    "id": id,
                    "name": name,
                    "kind": "video",
                    "bytes": 512 + name.len() + 5,
                    "width": 1280,
                    "height": 720,
                    "durationMs": 8000,
                    "createdAt": crate::logic::store::contracts::now_iso(),
                    "url": format!("too-asset://media/{id}"),
                    "thumbnail": format!("too-asset://media/{id}/thumb"),
                    "source": "import",
                }),
            )
            .unwrap();
    }

    #[test]
    fn event_package_commands_export_and_import_through_archive() {
        let root = temp_dir("p5a-package");
        let package = root.join("作品.toodesktop.zip");
        let port = std::sync::Arc::new(FakePackagePort {
            save: package.clone(),
            open: package.clone(),
            probe: crate::logic::assets::ProbeInfo {
                width: 1280,
                height: 720,
                duration_ms: Some(8000),
                thumbnail_png: b"P5A-IMPORTED-THUMB".to_vec(),
            },
        });
        let source = Store::open_with(
            root.join("source"),
            StoreOptions {
                refresh_copy: true,
                ..StoreOptions::default()
            },
        )
        .unwrap();
        video_asset_row(&source, &image_id(), "P5a 命令素材.mp4");
        let spec = json!({
            "id": "cccccccc-dddd-4eee-8fff-aaaaaaaaaaaa",
            "name": "P5a 命令导出",
            "assetId": image_id(),
            "durationMs": 6000,
            "fit": "contain",
            "muted": true,
            "actions": [
                { "id": "dddddddd-dddd-4eee-8fff-aaaaaaaaaaaa", "kind": "show-desktop", "atMs": 0 }
            ],
        });
        let published = source.publish(&spec).unwrap();
        let mut exporting = Application::with_store(source).with_package_port(port.clone());
        let reply = exporting.handle_json(&json!({
            "type": "event.package.export",
            "source": "published",
            "id": published.revision_id,
        }));
        assert!(reply.ok, "{:?}", reply.error);
        let data = reply.data.unwrap();
        assert_eq!(data["cancelled"], json!(false));
        assert_eq!(data["source"], json!("published"));
        assert_eq!(data["name"], json!("P5a 命令导出"));
        assert_eq!(
            data["draftId"],
            json!("cccccccc-dddd-4eee-8fff-aaaaaaaaaaaa")
        );
        assert!(package.is_file());
        drop(exporting);

        // 导入到同一数据根下的新库。
        let target = Store::open_with(
            root.join("target"),
            StoreOptions {
                refresh_copy: true,
                ..StoreOptions::default()
            },
        )
        .unwrap();
        let mut importing = Application::with_store(target).with_package_port(port);
        let reply = importing.handle_json(&json!({ "type": "event.package.import" }));
        assert!(reply.ok, "{:?}", reply.error);
        let data = reply.data.unwrap();
        assert_eq!(data["cancelled"], json!(false));
        assert_eq!(data["source"], json!("published"));
        assert!(is_uuid(data["draftId"].as_str().unwrap()));
        assert!(is_uuid(data["revisionId"].as_str().unwrap()));
        assert_ne!(
            data["draftId"],
            json!("cccccccc-dddd-4eee-8fff-aaaaaaaaaaaa")
        );
        assert_eq!(importing.store().drafts(false).unwrap().len(), 1);
        assert_eq!(importing.store().published(false).unwrap().len(), 1);
        assert_eq!(importing.store().assets(false).unwrap().len(), 1);
        // 命令结构严格：不接受渲染进程传路径。
        let rejected = importing.handle_json(&json!({
            "type": "event.package.export",
            "source": "published",
            "id": "cccccccc-dddd-4eee-8fff-aaaaaaaaaaaa",
            "path": "C:/private",
        }));
        assert!(!rejected.ok);
        assert_eq!(rejected.code.as_deref(), Some("invalid_request"));
        assert!(
            importing
                .handle_json(&json!({ "type": "event.package.cancel" }))
                .ok
        );
        // 取消对话框 → `{cancelled:true}`，不是错误。
        let cancel_store = Store::open_with(
            root.join("cancel"),
            StoreOptions {
                refresh_copy: true,
                ..StoreOptions::default()
            },
        )
        .unwrap();
        let mut cancelled = Application::with_store(cancel_store)
            .with_package_port(std::sync::Arc::new(CancelledPackagePort));
        let reply = cancelled.handle_json(&json!({ "type": "event.package.import" }));
        assert!(reply.ok);
        assert_eq!(reply.data.unwrap()["cancelled"], json!(true));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn event_package_busy_and_missing_event_errors() {
        let root = temp_dir("p5a-package-busy");
        let package = root.join("作品.toodesktop.zip");
        let mut app = Application::open_with(
            root.join("source"),
            StoreOptions {
                refresh_copy: true,
                ..StoreOptions::default()
            },
        )
        .unwrap();
        app.set_package_port(std::sync::Arc::new(FakePackagePort {
            save: package,
            open: root.join("missing.toodesktop.zip"),
            probe: crate::logic::assets::ProbeInfo {
                width: 1,
                height: 1,
                duration_ms: Some(1),
                thumbnail_png: Vec::new(),
            },
        }));
        let reply = app.handle_json(&json!({
            "type": "event.package.export",
            "source": "draft",
            "id": "cccccccc-dddd-4eee-8fff-aaaaaaaaaaaa",
        }));
        assert!(!reply.ok);
        assert_eq!(reply.code.as_deref(), Some("event_missing"));
        let reply = app.handle_json(&json!({ "type": "event.package.import" }));
        assert!(!reply.ok);
        assert_eq!(reply.code.as_deref(), Some("invalid_event_package"));
        let _ = std::fs::remove_dir_all(root);
    }
}

