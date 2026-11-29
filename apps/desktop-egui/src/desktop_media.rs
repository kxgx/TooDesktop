//! 壁纸库 / 衣橱两屏的生产后端：`Store` + [`PlaybackController`] + `MediaRuntime`。
//!
//! 组合方式与 `Application::open_media`（`logic/desktop.rs:1805`）和
//! `StoreDesktop::open`（`logic/agent_service/desktop.rs:48`）一致：
//!
//! - 持久化：同一个 `too-desktop.sqlite`（WAL），命令先落盘再应用媒体；
//! - 媒体宿主：[`MediaRuntime`] = `NativeClientFactory`（原生 JSON-lines 运行器）+
//!   `LivelyBackend`（壁纸引擎）+ `PlaceholderVideoSurface`（演出视频面在 P4b 之后接入）；
//! - 失败文案：Lively 缺失/冲突、Store 校验错误、原生运行器错误都沿用上游中文常量；
//! - **默认不 spawn**：`DesktopMedia::open` 只打开 Store 并装配宿主；真正的
//!   `NativeClient::open`/`Lively` 进程只在应用壁纸/演出时由 [`MediaRuntime`] 触发。
//!
//! 两屏的交互状态机只依赖 [`crate::wallpaper_live::WallpaperPort`] /
//! [`crate::wardrobe_live::WardrobePort`]，本模块是这两个端口的唯一生产实现；
//! 单测用 [`DesktopMedia::with_host`] 注入假宿主，不打开 Lively、不 spawn 原生运行器。

use std::path::Path;
use std::sync::Arc;

use crate::logic::assets::{Asset, AssetKind, AssetService, MediaItem};
use crate::logic::desktop::{ApplyTarget, DesktopPlayback};
use crate::logic::lively::LivelyBackend;
use crate::logic::native::NativeClientFactory;
use crate::logic::playback::{
    MediaRuntime, PlaceholderVideoSurface, PlaybackController, PlaybackHost, SystemClock,
};
use crate::logic::store::contracts::{DesktopItem, DesktopMode, ItemKind, PlaylistTiming};
use crate::logic::store::{Store, StoreError, StoreOptions};
use crate::wallpaper_live::WallpaperPort;
use crate::wardrobe_live::{OutfitStatus, WardrobePort, MSG_VIDEO_ONLY};

/// 单主屏兜底 id（与 `playback::FallbackDisplays` / `Application.fallbackDisplay` 一致）。
pub const PRIMARY_DISPLAY_ID: &str = "primary";

/// 两屏共用的桌面媒体后端。
pub struct DesktopMedia {
    store: Store,
    playback: PlaybackController,
}

impl DesktopMedia {
    /// 打开数据根并装配真实媒体宿主（不 spawn 原生运行器/壁纸引擎）。
    ///
    /// 与 `Application::open_media` 同组合：`NativeClientFactory::discover()` +
    /// `LivelyBackend::discover(store.root())` + `PlaceholderVideoSurface` + `SystemClock`。
    pub fn open(root: impl AsRef<Path>) -> Result<Self, StoreError> {
        let store = Store::open_with(root, StoreOptions::primary())?;
        let runtime = MediaRuntime::new(
            Box::new(NativeClientFactory::discover()),
            Box::new(LivelyBackend::discover(store.root())),
            Box::new(PlaceholderVideoSurface::default()),
            Arc::new(SystemClock),
        );
        Ok(Self {
            store,
            playback: PlaybackController::new(DesktopPlayback::new(), Box::new(runtime)),
        })
    }

    /// 测试/真实链路验收注入的媒体宿主（不打开 Lively、不 spawn）。
    pub fn with_host(
        root: impl AsRef<Path>,
        host: Box<dyn PlaybackHost>,
    ) -> Result<Self, StoreError> {
        let store = Store::open_with(root, StoreOptions::primary())?;
        Ok(Self {
            store,
            playback: PlaybackController::new(DesktopPlayback::new(), host),
        })
    }

    /// Store（诊断/测试）。
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// 播放控制器（诊断/测试）。
    pub fn playback(&self) -> &PlaybackController {
        &self.playback
    }

    /// 播放控制器（可变；装扮绑定等状态命令使用）。
    pub fn playback_mut(&mut self) -> &mut PlaybackController {
        &mut self.playback
    }

    /// 周期驱动：轮播推进、失败关闭自动播放。主窗口每秒调用一次。
    pub fn tick(&mut self) -> Result<(), StoreError> {
        self.playback.tick(&self.store)
    }

    /// 是否还需要每秒调度（运行/准备/恢复中；停止或纯空闲后不再唤醒窗口）。
    pub fn needs_tick(&self) -> bool {
        matches!(
            self.playback.phase(),
            Some(crate::logic::desktop::Phase::Preparing)
                | Some(crate::logic::desktop::Phase::Running)
                | Some(crate::logic::desktop::Phase::Restoring)
        )
    }

    /// 关闭媒体宿主（退出产品时调用；会停止/恢复桌面）。
    pub fn close(&mut self) {
        self.playback.close();
    }

    /// 退出收尾（worker 线程内调用）：停止媒体宿主，并保证 Store 的 `activeMode`
    /// 被清理——即使 `Host::stop` 失败也不把「正在使用桌面」留在持久化状态里。
    ///
    /// 复审 P2：旧 `on_exit` 直接 `DesktopMedia::close()`，媒体宿主 `stop` 失败时
    /// `PlaybackController::stop` 不会走到 `machine.stop`，`activeMode` 残留。
    pub fn shutdown(&mut self) -> Result<(), StoreError> {
        self.playback.shutdown(&self.store)
    }

    /// 原生交互运行器是否存在（壁纸/日常视频本身不需要它；互动演出才需要）。
    pub fn native_runner_available(&self) -> bool {
        NativeClientFactory::discover().executable().is_some()
    }

    fn assets(&self) -> Result<Vec<Asset>, String> {
        AssetService::new(&self.store)
            .assets()
            .map_err(|error| error.message)
    }

    /// 我的壁纸素材库：过滤音频与内置样张（`desktop-library.tsx:48`）。
    fn wallpaper_library(&self) -> Result<Vec<MediaItem>, String> {
        Ok(self
            .assets()?
            .iter()
            .filter(|asset| {
                asset.kind != AssetKind::Audio
                    && asset.source != crate::logic::assets::AssetSource::Sample
            })
            .filter_map(MediaItem::from_asset)
            .collect())
    }

    /// 当前普通壁纸（未启用/当前不是素材时为 `None`）。
    fn current_wallpaper(&self) -> Result<Option<MediaItem>, String> {
        let state = self.store.desktop_state().map_err(|error| error.message)?;
        if state.active_mode != Some(DesktopMode::Wallpaper) {
            return Ok(None);
        }
        let Some(item) = state.profiles.wallpaper.current.as_ref() else {
            return Ok(None);
        };
        if item.kind != ItemKind::Asset {
            return Ok(None);
        }
        let asset = AssetService::new(&self.store)
            .asset(&item.id)
            .map_err(|error| error.message)?;
        Ok(MediaItem::from_asset(&asset))
    }

    /// 一套装扮的日常素材（按素材表顺序，与上游 `this.store.assets().filter(...)` 一致）。
    fn dailies(
        &self,
        outfit_id: &str,
        state: &crate::logic::store::contracts::DesktopState,
    ) -> Result<Vec<MediaItem>, String> {
        let owned: Vec<&str> = state
            .outfit_assignments
            .iter()
            .filter(|assignment| {
                assignment.outfit_id.as_deref() == Some(outfit_id)
                    && assignment.item.kind == ItemKind::Asset
            })
            .map(|assignment| assignment.item.id.as_str())
            .collect();
        Ok(self
            .assets()?
            .iter()
            .filter(|asset| owned.iter().any(|id| *id == asset.id))
            .filter_map(MediaItem::from_asset)
            .collect())
    }

    /// 装扮的日常/应用状态。
    fn outfit_status(&self, outfit_id: &str) -> Result<OutfitStatus, String> {
        let state = self.store.desktop_state().map_err(|error| error.message)?;
        let dailies = self.dailies(outfit_id, &state)?;
        let daily_items: Vec<DesktopItem> = dailies
            .iter()
            .map(|item| DesktopItem::asset(&item.id))
            .collect();
        let profile = &state.profiles.tuling;
        let list_ok = profile
            .playlist(&profile.selected_playlist_id)
            .is_some_and(|list| {
                list.timing == PlaylistTiming::Duration && list.items == daily_items
            });
        let current_ok = profile
            .current
            .as_ref()
            .is_some_and(|current| daily_items.iter().any(|item| item.same(current)));
        let applied = !daily_items.is_empty()
            && state.active_mode == Some(DesktopMode::Tuling)
            && list_ok
            && current_ok;
        let active_outfit = profile.current.as_ref().and_then(|current| {
            state
                .outfit_assignments
                .iter()
                .find(|assignment| assignment.item.same(current))
                .and_then(|assignment| assignment.outfit_id.clone())
        });
        Ok(OutfitStatus {
            dailies,
            applied,
            active_outfit,
        })
    }
}

impl WallpaperPort for DesktopMedia {
    fn library(&mut self) -> Result<Vec<MediaItem>, String> {
        self.wallpaper_library()
    }

    fn current(&mut self) -> Result<Option<MediaItem>, String> {
        self.current_wallpaper()
    }

    fn apply(&mut self, asset_id: &str) -> Result<(), String> {
        self.playback
            .play(
                &self.store,
                DesktopMode::Wallpaper,
                Some(DesktopItem::asset(asset_id)),
                Some(false),
            )
            .map_err(|error| error.message)
    }

    fn stop(&mut self) -> Result<(), String> {
        self.playback
            .stop(&self.store)
            .map_err(|error| error.message)
    }

    fn import(&mut self, paths: &[String]) -> Result<Vec<MediaItem>, String> {
        let imported = AssetService::new(&self.store)
            .import_files(paths)
            .map_err(|error| error.message)?;
        Ok(imported.iter().filter_map(MediaItem::from_asset).collect())
    }
}

impl WardrobePort for DesktopMedia {
    fn selected_outfit(&mut self) -> Result<Option<String>, String> {
        let state = self.store.desktop_state().map_err(|error| error.message)?;
        Ok(Some(state.selected_outfit_id))
    }

    fn status(&mut self, outfit_id: &str) -> Result<OutfitStatus, String> {
        self.outfit_status(outfit_id)
    }

    fn select_outfit(&mut self, outfit_id: &str) -> Result<(), String> {
        self.playback
            .machine_mut()
            .outfit_select(&self.store, outfit_id)
            .map_err(|error| error.message)
    }

    fn apply_outfit(&mut self, outfit_id: &str) -> Result<(), String> {
        self.playback
            .apply_outfit(
                &self.store,
                outfit_id,
                &ApplyTarget::Single {
                    display_id: PRIMARY_DISPLAY_ID.to_string(),
                },
            )
            .map_err(|error| error.message)
    }

    fn import_and_bind(
        &mut self,
        outfit_id: &str,
        paths: &[String],
    ) -> Result<Vec<MediaItem>, String> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        // rfd 已按视频过滤；这里再校验一次，避免把图片绑成「日常视频」。
        let all_videos = paths.iter().all(|path| {
            Path::new(path)
                .extension()
                .and_then(|extension| extension.to_str())
                .and_then(AssetKind::from_import_extension)
                == Some(AssetKind::Video)
        });
        if !all_videos {
            return Err(MSG_VIDEO_ONLY.to_string());
        }
        let imported = AssetService::new(&self.store)
            .import_files(paths)
            .map_err(|error| error.message)?;
        for asset in &imported {
            if asset.kind != AssetKind::Video {
                continue;
            }
            self.playback
                .machine_mut()
                .outfit_assign(&self.store, &DesktopItem::asset(&asset.id), Some(outfit_id))
                .map_err(|error| error.message)?;
        }
        Ok(imported.iter().filter_map(MediaItem::from_asset).collect())
    }
}

// ---------------------------------------------------------------------------
// 测试（注入假宿主，不打开 Lively、不 spawn 原生运行器）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    use serde_json::json;

    use super::*;
    use crate::logic::store::contracts::PublishedEvent;

    #[derive(Default)]
    struct HostState {
        applied: Vec<(DesktopMode, String, bool)>,
        stopped: usize,
        fail_apply: Option<StoreError>,
        fail_stop: Option<StoreError>,
    }

    struct FakeHost {
        state: Arc<Mutex<HostState>>,
    }

    impl PlaybackHost for FakeHost {
        fn phase(&self) -> crate::logic::playback::Phase {
            crate::logic::playback::Phase::Idle
        }

        fn apply(
            &mut self,
            _store: &Store,
            mode: DesktopMode,
            _state: &crate::logic::store::contracts::DesktopState,
            item: &DesktopItem,
            _revision: Option<&PublishedEvent>,
            auto_play: bool,
        ) -> Result<(), StoreError> {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(error) = &state.fail_apply {
                return Err(error.clone());
            }
            state.applied.push((mode, item.id.clone(), auto_play));
            Ok(())
        }

        fn stop(&mut self) -> Result<(), StoreError> {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            state.stopped += 1;
            if let Some(error) = &state.fail_stop {
                return Err(error.clone());
            }
            Ok(())
        }

        fn tick(&mut self) -> Vec<crate::logic::playback::RuntimeEvent> {
            Vec::new()
        }

        fn close(&mut self) {}
    }

    fn temp_root(tag: &str) -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "too-desktop-media-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seed_asset(
        store: &Store,
        id: &str,
        file: &str,
        kind: &str,
        width: u32,
        height: u32,
        source: &str,
    ) {
        std::fs::write(store.root().join("assets").join(file), b"fake").unwrap();
        let asset = json!({
            "id": id,
            "name": file,
            "kind": kind,
            "createdAt": "2026-11-29T10:00:00.000Z",
            "bytes": 4,
            "width": width,
            "height": height,
            "durationMs": if kind == "video" { Some(1000) } else { None },
            "url": format!("too-asset://media/{id}"),
            "thumbnail": format!("too-asset://media/{id}/thumb"),
            "source": source
        });
        store.insert_asset(id, file, &asset).expect("写入测试素材");
    }

    fn media(tag: &str) -> (DesktopMedia, Arc<Mutex<HostState>>, std::path::PathBuf) {
        let root = temp_root(tag);
        let probe = Arc::new(Mutex::new(HostState::default()));
        let media = DesktopMedia::with_host(
            &root,
            Box::new(FakeHost {
                state: probe.clone(),
            }),
        )
        .unwrap();
        (media, probe, root)
    }

    fn seed_standard(media: &DesktopMedia) {
        seed_asset(
            media.store(),
            "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
            "photo.png",
            "image",
            1920,
            1080,
            "import",
        );
        seed_asset(
            media.store(),
            "123e4567-e89b-12d3-a456-426614174000",
            "clip.mp4",
            "video",
            1280,
            720,
            "import",
        );
        seed_asset(
            media.store(),
            "bbbbbbbb-cccc-4ddd-8eee-ffffffffffff",
            "voice.mp3",
            "audio",
            0,
            0,
            "import",
        );
        seed_asset(
            media.store(),
            "cccccccc-dddd-4eee-8fff-000000000000",
            "sample.png",
            "image",
            640,
            360,
            "sample",
        );
    }

    #[test]
    fn library_filters_audio_and_builtin_samples() {
        let (mut media, _probe, root) = media("library");
        seed_standard(&media);
        let library = media.library().unwrap();
        let ids: Vec<&str> = library.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "123e4567-e89b-12d3-a456-426614174000",
                "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
            ],
            "素材表按 rowid DESC；音频/内置样张被过滤"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn apply_wallpaper_persists_and_host_receives_item() {
        let (mut media, probe, root) = media("apply");
        seed_standard(&media);
        media.apply("123e4567-e89b-12d3-a456-426614174000").unwrap();
        let state = media.store().desktop_state().unwrap();
        assert_eq!(state.active_mode, Some(DesktopMode::Wallpaper));
        assert_eq!(
            state.profiles.wallpaper.current,
            Some(DesktopItem::asset("123e4567-e89b-12d3-a456-426614174000"))
        );
        {
            let probe = probe.lock().unwrap_or_else(|error| error.into_inner());
            assert_eq!(probe.applied.len(), 1);
            assert_eq!(probe.applied[0].0, DesktopMode::Wallpaper);
            assert_eq!(probe.applied[0].1, "123e4567-e89b-12d3-a456-426614174000");
            assert!(!probe.applied[0].2, "单张壁纸不是自动轮播");
        }
        let current = media.current().unwrap().expect("当前壁纸");
        assert_eq!(current.name, "clip.mp4");
        assert_eq!(current.kind, crate::logic::assets::MediaKind::Video);
        assert!(media.needs_tick(), "运行中需要每秒调度");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn apply_failure_rolls_back_and_keeps_upstream_message() {
        let (mut media, probe, root) = media("apply-fail");
        seed_standard(&media);
        probe
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .fail_apply = Some(StoreError::new(
            "backend_unavailable",
            "找不到 Lively 壁纸引擎，请先运行环境安装",
        ));
        let error = media
            .apply("123e4567-e89b-12d3-a456-426614174000")
            .unwrap_err();
        assert_eq!(error, "找不到 Lively 壁纸引擎，请先运行环境安装");
        let state = media.store().desktop_state().unwrap();
        assert_eq!(state.active_mode, None, "媒体失败必须回滚持久化状态");
        assert!(media.current().unwrap().is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn stop_clears_current_and_calls_host_once() {
        let (mut media, probe, root) = media("stop");
        seed_standard(&media);
        media.apply("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee").unwrap();
        media.stop().unwrap();
        assert_eq!(
            probe
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .stopped,
            1
        );
        assert_eq!(media.store().desktop_state().unwrap().active_mode, None);
        assert!(media.current().unwrap().is_none());
        assert!(!media.needs_tick(), "停止后不再每秒唤醒窗口");
        let _ = std::fs::remove_dir_all(root);
    }

    fn bind(media: &mut DesktopMedia, id: &str, outfit_id: &str) {
        let DesktopMedia { store, playback } = media;
        playback
            .machine_mut()
            .outfit_assign(store, &DesktopItem::asset(id), Some(outfit_id))
            .unwrap();
    }

    #[test]
    fn outfit_status_tracks_assignments_and_applied_list() {
        let (mut media, probe, root) = media("outfit-status");
        seed_standard(&media);
        bind(
            &mut media,
            "123e4567-e89b-12d3-a456-426614174000",
            "shirt-v1",
        );
        bind(
            &mut media,
            "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
            "shirt-v1",
        );
        let status = media.status("shirt-v1").unwrap();
        assert_eq!(status.dailies.len(), 2);
        assert_eq!(status.dailies[0].id, "123e4567-e89b-12d3-a456-426614174000");
        assert!(!status.applied);
        assert_eq!(status.active_outfit, None);

        media.apply_outfit("shirt-v1").unwrap();
        let status = media.status("shirt-v1").unwrap();
        assert!(status.applied);
        assert_eq!(status.active_outfit.as_deref(), Some("shirt-v1"));
        let state = media.store().desktop_state().unwrap();
        assert_eq!(state.active_mode, Some(DesktopMode::Tuling));
        assert!(state.profiles.tuling.auto_play);
        let list = state
            .profiles
            .tuling
            .playlist(&state.profiles.tuling.selected_playlist_id)
            .unwrap();
        assert_eq!(list.timing, PlaylistTiming::Duration);
        assert_eq!(
            list.items,
            vec![
                DesktopItem::asset("123e4567-e89b-12d3-a456-426614174000"),
                DesktopItem::asset("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee")
            ]
        );
        {
            let probe = probe.lock().unwrap_or_else(|error| error.into_inner());
            assert_eq!(probe.applied.len(), 1);
            assert_eq!(probe.applied[0].0, DesktopMode::Tuling);
            assert!(probe.applied[0].2, "outfit.apply 自动播放");
        }

        // 再加一条日常：列表与当前项不变，但「已设为桌面」必须变为 false（内容已变）。
        bind(
            &mut media,
            "cccccccc-dddd-4eee-8fff-000000000000",
            "shirt-v1",
        );
        let status = media.status("shirt-v1").unwrap();
        assert_eq!(status.dailies.len(), 3);
        assert!(!status.applied);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn apply_outfit_without_dailies_reports_exact_upstream_text() {
        let (mut media, probe, root) = media("outfit-empty");
        seed_standard(&media);
        let error = media.apply_outfit("shirt-v1").unwrap_err();
        assert_eq!(error, "这套装扮暂无日常壁纸，当前播放列表已保留");
        assert!(probe
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .applied
            .is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn import_and_bind_rejects_non_video_before_touching_assets() {
        let (mut media, _probe, root) = media("import-image");
        let error = media
            .import_and_bind("shirt-v1", &["C:/图片.png".to_string()])
            .unwrap_err();
        assert_eq!(error, MSG_VIDEO_ONLY);
        assert!(media.store().assets(false).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn shutdown_clears_active_mode_even_when_host_stop_fails() {
        let (mut media, probe, root) = media("shutdown-p2");
        seed_standard(&media);
        media.apply("123e4567-e89b-12d3-a456-426614174000").unwrap();
        assert_eq!(
            media.store().desktop_state().unwrap().active_mode,
            Some(DesktopMode::Wallpaper)
        );
        probe
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .fail_stop = Some(StoreError::new("backend_unavailable", "壁纸引擎停止失败"));
        let error = media.shutdown().unwrap_err();
        assert_eq!(error.message, "壁纸引擎停止失败");
        assert_eq!(
            media.store().desktop_state().unwrap().active_mode,
            None,
            "退出时 Host::stop 失败也必须清理 Store 的 activeMode（复审 P2）"
        );
        assert!(
            probe
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .stopped
                >= 1
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
