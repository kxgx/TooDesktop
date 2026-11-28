//! 桌面能力端口的生产实现：`Store` + `logic::playback`（P8）。
//!
//! 这是 `packages/agent/service.ts:465-485` 里 `desktop_status` / `assets_search` /
//! `wallpaper_apply` / `generation_status` 的 Rust 版：
//!
//! - **桌面状态**：Store 的壁纸设置 + 单主屏兜底（`playback::FallbackDisplays`，
//!   与 TS `fallbackDisplay` 同语义；真实多屏枚举在窗口层，聊天页暂时只看到主屏）；
//! - **素材搜索**：`store.assets(false)` 里按名称做大小写不敏感包含匹配，排除音频，
//!   最多 24 条（`service.ts:466-469`）；
//! - **换壁纸**：先按 TS `desktop-playback.ts:138-142` 的规则改 settings
//!   （layout/fit/display/assignments），再走 [`PlaybackController::play`]（P2 状态机
//!   落盘 + `MediaRuntime` 应用壁纸），最后回读校验；失败按上游口径报错；
//! - **生成任务**：Rust 生成运行时尚未暴露任务列表，返回空列表并在文案里说明，
//!   不伪造任务。
//!
//! 默认单测不打开数据库、不 spawn：本模块的纯函数（`scope_layout` / `fit_of` /
//! `assignments_after`）单独测试；构造 [`StoreDesktop`] 只打开 Store（WAL），
//! 真正 spawn 发生在 `wallpaper_apply` 走媒体层时。

use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Value};

use super::{DesktopPort, ToolOutcome};
use crate::logic::assets::AssetService;
use crate::logic::lively::LivelyBackend;
use crate::logic::native::NativeClientFactory;
use crate::logic::playback::{
    Display, DisplayProvider, FallbackDisplays, MediaRuntime, PlaceholderVideoSurface,
    PlaybackController, SystemClock,
};
use crate::logic::store::contracts::{
    DesktopItem, DesktopMode, ItemKind, SettingsPatch, WallpaperAssignment, WallpaperFit,
    WallpaperLayout,
};
use crate::logic::store::{Store, StoreError, StoreOptions};

/// 桌面端口生产实现。
pub struct StoreDesktop {
    store: Store,
    playback: PlaybackController,
    displays: Vec<Display>,
}

impl StoreDesktop {
    /// 打开数据根并接线真实媒体宿主（不 spawn；与 `Application::open_media` 同组合）。
    pub fn open(data_root: impl AsRef<Path>) -> Result<Self, StoreError> {
        let store = Store::open_with(data_root, StoreOptions::primary())?;
        let root = store.root().to_path_buf();
        let runtime = MediaRuntime::new(
            Box::new(NativeClientFactory::discover()),
            Box::new(LivelyBackend::discover(&root)),
            Box::new(PlaceholderVideoSurface::default()),
            Arc::new(SystemClock),
        );
        let playback = PlaybackController::new(
            crate::logic::desktop::DesktopPlayback::new(),
            Box::new(runtime),
        );
        let displays = FallbackDisplays.displays();
        Ok(Self {
            store,
            playback,
            displays,
        })
    }

    /// Store（诊断/测试）。
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// 显示器（当前 = 单主屏兜底）。
    pub fn displays(&self) -> &[Display] {
        &self.displays
    }

    fn display_name(display: &Display) -> String {
        if display.primary {
            "主屏".to_string()
        } else {
            format!("显示器 {}", display.index)
        }
    }

    fn display_json(&self) -> Vec<Value> {
        self.displays
            .iter()
            .map(|display| {
                json!({
                    "id": display.id,
                    "name": Self::display_name(display),
                    "primary": display.primary,
                })
            })
            .collect()
    }

    /// `desktop_status` 的结果负载（`AssistantPayload.kind = 'desktop'`）。
    fn status_payload(&self) -> Result<Value, String> {
        let state = self.store.desktop_state().map_err(|error| error.message)?;
        let settings = state.profiles.wallpaper.settings.clone();
        let settings_value = serde_json::to_value(&settings)
            .map_err(|error| format!("序列化壁纸设置失败：{error}"))?;
        let mut displays = self.display_json();
        for item in displays.iter_mut() {
            let id = item.get("id").and_then(Value::as_str).unwrap_or("");
            let assigned = if settings.wallpaper_layout == WallpaperLayout::PerDisplay {
                settings
                    .wallpaper_assignments
                    .iter()
                    .find(|assignment| assignment.display_id == id)
                    .map(|assignment| assignment.asset_id.clone())
            } else {
                settings.wallpaper_id.clone()
            };
            if let Some(asset_id) = assigned {
                if let Ok(asset) = self.asset(&asset_id) {
                    item["wallpaper"] = asset_reference(&asset);
                }
            }
        }
        Ok(json!({
            "kind": "desktop",
            "displays": displays,
            "settings": settings_value,
            "layout": settings.wallpaper_layout.as_str(),
            "fit": settings.wallpaper_fit,
            "paused": settings.paused,
            "status": "桌面壁纸设置可用",
        }))
    }

    /// 按 id 找素材（排除音频）。走 `logic::assets` 的类型化素材层，与导入/删除同源。
    fn asset(&self, id: &str) -> Result<Value, String> {
        let asset = AssetService::new(&self.store)
            .asset(id)
            .map_err(|error| error.message)?;
        let value =
            serde_json::to_value(&asset).map_err(|error| format!("序列化素材失败：{error}"))?;
        if value.get("kind").and_then(Value::as_str) == Some("audio") {
            return Err("目标素材或显示器不存在，请重新查询".to_string());
        }
        Ok(value)
    }

    /// 全部可用素材（排除音频），走 `logic::assets`。
    fn assets(&self) -> Result<Vec<Value>, String> {
        let assets = AssetService::new(&self.store)
            .assets()
            .map_err(|error| error.message)?;
        let mut values = Vec::with_capacity(assets.len());
        for asset in assets {
            let value =
                serde_json::to_value(&asset).map_err(|error| format!("序列化素材失败：{error}"))?;
            if value.get("kind").and_then(Value::as_str) != Some("audio") {
                values.push(value);
            }
        }
        Ok(values)
    }
}

impl DesktopPort for StoreDesktop {
    fn status(&mut self) -> Result<ToolOutcome, String> {
        let payload = self.status_payload()?;
        let text = serde_json::to_string(&payload)
            .unwrap_or_else(|_| "{\"kind\":\"desktop\"}".to_string());
        Ok(ToolOutcome::new(text, payload))
    }

    fn assets_search(&mut self, query: &str) -> Result<ToolOutcome, String> {
        let needle = query.to_lowercase();
        let assets = self.assets()?;
        let matches: Vec<Value> = assets
            .into_iter()
            .filter(|asset| {
                asset
                    .get("name")
                    .and_then(Value::as_str)
                    .map(|name| name.to_lowercase().contains(&needle))
                    .unwrap_or(false)
            })
            .collect();
        let total = matches.len();
        let listed: Vec<Value> = matches.iter().take(24).map(asset_reference).collect();
        let payload = json!({
            "kind": "assets",
            "query": query,
            "total": total,
            "assets": listed,
        });
        let text = serde_json::to_string(&listed).unwrap_or_else(|_| "[]".to_string());
        Ok(ToolOutcome::new(text, payload))
    }

    fn wallpaper_apply(
        &mut self,
        asset_id: &str,
        display_id: &str,
        scope: &str,
        fit: &str,
    ) -> Result<ToolOutcome, String> {
        let asset = self.asset(asset_id)?;
        let name = asset
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("素材")
            .to_string();
        let display = self
            .displays
            .iter()
            .find(|display| display.id == display_id)
            .cloned()
            .ok_or_else(|| "目标素材或显示器不存在，请重新查询".to_string())?;
        let layout = scope_layout(scope)?;
        let fit = fit_of(fit)?;
        let before = self
            .store
            .desktop_state()
            .map_err(|error| error.message)?
            .profiles
            .wallpaper
            .settings
            .clone();
        let assignments = assignments_after(&before, &display, asset_id, scope);
        let patch = SettingsPatch {
            wallpaper_layout: Some(layout),
            wallpaper_fit: Some(fit),
            wallpaper_display_id: Some(Some(display.id.clone())),
            wallpaper_assignments: Some(assignments),
            paused: Some(false),
            ..SettingsPatch::default()
        };
        self.playback
            .machine_mut()
            .settings(&self.store, DesktopMode::Wallpaper, &patch)
            .map_err(|error| error.message)?;
        self.playback
            .play(
                &self.store,
                DesktopMode::Wallpaper,
                Some(DesktopItem {
                    kind: ItemKind::Asset,
                    id: asset_id.to_string(),
                }),
                Some(false),
            )
            .map_err(|error| error.message)?;
        // 回读校验（`service.ts:482-483`）：设置没落成即失败，不假装成功。
        let after = self
            .store
            .desktop_state()
            .map_err(|error| error.message)?
            .profiles
            .wallpaper
            .settings
            .clone();
        let applied = after.wallpaper_id.as_deref() == Some(asset_id);
        let layout_ok = after.wallpaper_layout == layout;
        let fit_ok = after.wallpaper_fit == fit;
        let display_ok = after.wallpaper_display_id.as_deref() == Some(display.id.as_str());
        if !(applied && layout_ok && fit_ok && display_ok) {
            return Err("壁纸设置未取得预期回读，请核对桌面".to_string());
        }
        let displays = self.display_json();
        let target_text = if scope == "display" {
            Self::display_name(&display)
        } else if scope == "span" {
            "跨屏桌面".to_string()
        } else {
            "全部屏幕".to_string()
        };
        let payload = json!({
            "kind": "wallpaper",
            "asset": asset_reference(&asset),
            "displays": displays,
            "scope": scope,
            "fit": fit,
            "status": "桌面壁纸已更新",
        });
        let text = format!(
            "已应用“{name}”到{target_text}，适配方式 {}。桌面壁纸已更新",
            fit_str(fit)
        );
        Ok(ToolOutcome::new(text, payload))
    }

    fn generation_status(&mut self) -> Result<ToolOutcome, String> {
        let payload = json!({
            "kind": "generation",
            "jobs": [],
            "note": "Rust 生成运行时尚未暴露任务列表",
        });
        Ok(ToolOutcome::new(
            "最近的视频任务：没有正在进行的任务。",
            payload,
        ))
    }
}

/// 素材 → `AssistantAsset` 形状（`contracts/assistant.ts:49`）。
pub fn asset_reference(asset: &Value) -> Value {
    let mut out = json!({
        "id": asset.get("id").cloned().unwrap_or(Value::Null),
        "name": asset.get("name").cloned().unwrap_or(Value::Null),
        "kind": asset.get("kind").cloned().unwrap_or(Value::Null),
    });
    for key in ["width", "height", "durationMs"] {
        if let Some(value) = asset.get(key) {
            out[key] = value.clone();
        }
    }
    if let Some(thumbnail) = asset.get("thumbnail") {
        out["thumbnail"] = thumbnail.clone();
    }
    out
}

/// `wallpaper.apply` 的 scope → 壁纸排布（`desktop-playback.ts:140`）。
pub fn scope_layout(scope: &str) -> Result<WallpaperLayout, String> {
    match scope {
        "display" => Ok(WallpaperLayout::PerDisplay),
        "duplicate" => Ok(WallpaperLayout::Duplicate),
        "span" => Ok(WallpaperLayout::Span),
        _ => Err("壁纸作用范围无效".to_string()),
    }
}

/// `wallpaper.apply` 的 fit → 壁纸适配。
pub fn fit_of(fit: &str) -> Result<WallpaperFit, String> {
    match fit {
        "cover" => Ok(WallpaperFit::Cover),
        "contain" => Ok(WallpaperFit::Contain),
        "stretch" => Ok(WallpaperFit::Stretch),
        "center" => Ok(WallpaperFit::Center),
        _ => Err("壁纸适配方式无效".to_string()),
    }
}

/// 适配方式 → 上游中文（`service.ts:485` 用 `after.settings.wallpaperFit` 原样英文）。
fn fit_str(fit: WallpaperFit) -> &'static str {
    match fit {
        WallpaperFit::Cover => "cover",
        WallpaperFit::Contain => "contain",
        WallpaperFit::Stretch => "stretch",
        WallpaperFit::Center => "center",
    }
}

/// 新壁纸条目（`desktop-playback.ts:141-142`）：
///
/// - `display`：切到分屏，只替换目标屏幕，保留其它屏幕的既有素材；
/// - `duplicate` / `span`：保持原有每屏分配不动（TS 原样保留 `s.wallpaperAssignments`）。
pub fn assignments_after(
    before: &crate::logic::store::contracts::Settings,
    display: &Display,
    asset_id: &str,
    scope: &str,
) -> Vec<WallpaperAssignment> {
    if scope != "display" {
        return before.wallpaper_assignments.clone();
    }
    let mut prior = if before.wallpaper_layout == WallpaperLayout::PerDisplay {
        before.wallpaper_assignments.clone()
    } else {
        // 从单屏/复制/延展切到分屏：旧壁纸在所有屏幕上生效过，先铺成每屏一份。
        let mut list = Vec::new();
        if let Some(id) = &before.wallpaper_id {
            // 显示器集合由调用方传入；这里用 before.wallpaper_display_id 无法枚举其它屏幕，
            // 因此保守地只在目标屏幕上继承旧壁纸（见 docs/agent-service-report.md 遗留 3）。
            if before.wallpaper_display_id.as_deref() == Some(display.id.as_str())
                || before.wallpaper_display_id.is_none()
            {
                list.push(WallpaperAssignment {
                    display_id: display.id.clone(),
                    asset_id: id.clone(),
                });
            }
        }
        list
    };
    prior.retain(|assignment| assignment.display_id != display.id);
    prior.push(WallpaperAssignment {
        display_id: display.id.clone(),
        asset_id: asset_id.to_string(),
    });
    prior
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::store::contracts::Settings;

    fn display() -> Display {
        Display {
            id: "primary".to_string(),
            index: 1,
            primary: true,
        }
    }

    #[test]
    fn scope_and_fit_match_upstream_contract() {
        assert_eq!(
            scope_layout("display").unwrap(),
            WallpaperLayout::PerDisplay
        );
        assert_eq!(
            scope_layout("duplicate").unwrap(),
            WallpaperLayout::Duplicate
        );
        assert_eq!(scope_layout("span").unwrap(), WallpaperLayout::Span);
        assert!(scope_layout("nope").is_err());
        assert_eq!(fit_of("cover").unwrap(), WallpaperFit::Cover);
        assert_eq!(fit_of("contain").unwrap(), WallpaperFit::Contain);
        assert_eq!(fit_of("stretch").unwrap(), WallpaperFit::Stretch);
        assert_eq!(fit_of("center").unwrap(), WallpaperFit::Center);
        assert!(fit_of("fill").is_err());
    }

    #[test]
    fn assignments_follow_ts_per_display_rule() {
        let mut settings = Settings::default();
        settings.wallpaper_id = Some("old".to_string());
        settings.wallpaper_layout = WallpaperLayout::Single;
        settings.wallpaper_display_id = Some("primary".to_string());
        let assignments = assignments_after(&settings, &display(), "new", "display");
        assert_eq!(assignments.len(), 1);
        assert_eq!(assignments[0].display_id, "primary");
        assert_eq!(assignments[0].asset_id, "new");

        // 已经是分屏：替换目标屏，保留其它屏。
        let other = WallpaperAssignment {
            display_id: "second".to_string(),
            asset_id: "second-asset".to_string(),
        };
        settings.wallpaper_layout = WallpaperLayout::PerDisplay;
        settings.wallpaper_assignments = vec![other.clone()];
        let assignments = assignments_after(&settings, &display(), "new", "display");
        assert_eq!(assignments.len(), 2);
        assert!(assignments.iter().any(|item| item == &other));
        assert!(assignments
            .iter()
            .any(|item| item.display_id == "primary" && item.asset_id == "new"));
    }

    #[test]
    fn duplicate_and_span_keep_assignments() {
        let mut settings = Settings::default();
        settings.wallpaper_assignments = vec![WallpaperAssignment {
            display_id: "second".to_string(),
            asset_id: "x".to_string(),
        }];
        assert_eq!(
            assignments_after(&settings, &display(), "new", "duplicate"),
            settings.wallpaper_assignments
        );
        assert_eq!(
            assignments_after(&settings, &display(), "new", "span"),
            settings.wallpaper_assignments
        );
    }

    #[test]
    fn asset_reference_has_contract_fields() {
        let asset = json!({
            "id": "asset-1", "name": "晚霞.png", "kind": "image",
            "width": 1920, "height": 1080, "thumbnail": "too-asset://media/asset-1/thumb",
            "url": "too-asset://media/asset-1", "bytes": 10
        });
        let reference = asset_reference(&asset);
        assert_eq!(reference["id"], "asset-1");
        assert_eq!(reference["name"], "晚霞.png");
        assert_eq!(reference["kind"], "image");
        assert_eq!(reference["width"], 1920);
        assert_eq!(reference["height"], 1080);
        assert!(
            reference.get("url").is_none(),
            "上游 AssistantAsset 不含 url"
        );
        assert!(
            reference.get("bytes").is_none(),
            "上游 AssistantAsset 不含 bytes"
        );
    }
}
