//! 时间线轨道分配与吸附（`packages/events/timeline.ts`）。
//!
//! 轨道只影响编辑布局：`overlaps` 判断同一时刻是否必须换行，`placeAction` 找到
//! 可复用的空闲轨道（或新建一条），`normalizeTimeline` 在打开旧草稿时一次性把
//! 缺失/错误轨道的动作安置好。之后的时间编辑不再重排轨道（“Old drafts are allocated
//! once on opening”）。
//!
//! `actionCandidates` 依赖图标物理场景（P5b），不在本文件实现。

use serde_json::{json, Value};

use super::action::{action_span, sorted_actions};
use super::layout::DesktopLayout;
use super::{at_ms, track_id, EditError};

/// 轨道分组定义（`timeline.ts:trackGroups`）。
pub struct TrackGroupDefinition {
    /// 分组 id。
    pub id: &'static str,
    /// 展示名。
    pub name: &'static str,
    /// 包含的动作类型。
    pub kinds: &'static [&'static str],
}

/// 全部轨道分组（键顺序与 TS 对象一致）。
pub const TRACK_GROUPS: [TrackGroupDefinition; 6] = [
    TrackGroupDefinition {
        id: "field",
        name: "区域力场",
        kinds: &["force-field"],
    },
    TrackGroupDefinition {
        id: "mouse",
        name: "鼠标操作",
        kinds: &["mouse-sequence"],
    },
    TrackGroupDefinition {
        id: "windows",
        name: "桌面窗口",
        kinds: &["show-desktop", "restore-windows"],
    },
    TrackGroupDefinition {
        id: "this-pc",
        name: "此电脑",
        kinds: &[
            "window-open",
            "window-close",
            "window-move",
            "window-minimize",
            "window-maximize",
            "window-restore",
        ],
    },
    TrackGroupDefinition {
        id: "icons",
        name: "图标显隐",
        kinds: &["show-icons", "hide-icons"],
    },
    TrackGroupDefinition {
        id: "animation",
        name: "图标效果",
        kinds: &["icons-fall"],
    },
];

/// 分组展示名（`trackGroups[group].name`）。
pub fn group_name(group: &str) -> &'static str {
    TRACK_GROUPS
        .iter()
        .find(|candidate| candidate.id == group)
        .map(|candidate| candidate.name)
        .unwrap_or("")
}

/// `groupFor(action)`：动作属于哪个轨道分组。
pub fn group_for(action: &Value) -> &'static str {
    let kind = super::kind(action);
    TRACK_GROUPS
        .iter()
        .find(|group| group.kinds.contains(&kind))
        .map(|group| group.id)
        .unwrap_or("icons")
}

/// `overlaps(a, b, desktop)`：两个动作的可视区间是否重叠。
pub fn overlaps(left: &Value, right: &Value, desktop: Option<&DesktopLayout>) -> bool {
    at_ms(left) < at_ms(right) + 1.0f64.max(action_span(right, desktop))
        && at_ms(right) < at_ms(left) + 1.0f64.max(action_span(left, desktop))
}

/// 轨道是否是某分组下可用的空闲轨道。
fn is_free(
    draft: &Value,
    track: &Value,
    action: &Value,
    group: &str,
    desktop: Option<&DesktopLayout>,
) -> bool {
    if track.get("group").and_then(Value::as_str) != Some(group)
        || track
            .get("locked")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        return false;
    }
    let track_id = track.get("id").and_then(Value::as_str).unwrap_or_default();
    let action_id = action.get("id").and_then(Value::as_str).unwrap_or_default();
    !draft
        .get("actions")
        .and_then(Value::as_array)
        .map(|actions| {
            actions.iter().any(|other| {
                other.get("id").and_then(Value::as_str) != Some(action_id)
                    && other.get("trackId").and_then(Value::as_str) == Some(track_id)
                    && overlaps(action, other, desktop)
            })
        })
        .unwrap_or(false)
}

/// `placeAction(draft, action, desktop, preferred, forceNew)`：把动作放进空闲轨道。
pub fn place_action(
    draft: &Value,
    action: &Value,
    desktop: Option<&DesktopLayout>,
    preferred: Option<&str>,
    force_new: bool,
) -> Value {
    let mut tracks = draft
        .get("tracks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let group = group_for(action);
    let chosen = if force_new {
        None
    } else {
        tracks
            .iter()
            .find(|track| {
                track.get("id").and_then(Value::as_str) == preferred
                    && is_free(draft, track, action, group, desktop)
            })
            .or_else(|| {
                tracks
                    .iter()
                    .find(|track| is_free(draft, track, action, group, desktop))
            })
            .and_then(|track| track.get("id").and_then(Value::as_str).map(str::to_string))
    };
    let track_id = match chosen {
        Some(track_id) => track_id,
        None => {
            let number = tracks
                .iter()
                .filter(|track| track.get("group").and_then(Value::as_str) == Some(group))
                .count()
                + 1;
            let track_id = crate::logic::store::contracts::new_uuid();
            tracks.push(json!({
                "id": track_id,
                "group": group,
                "name": format!("{} {number}", group_name(group)),
                "locked": false,
            }));
            track_id
        }
    };
    let mut placed = action.clone();
    super::object_mut(&mut placed).insert("trackId".into(), Value::from(track_id));
    let existing = draft
        .get("actions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let actions = if existing.iter().any(|action| {
        action.get("id").and_then(Value::as_str) == placed.get("id").and_then(Value::as_str)
    }) {
        existing
            .into_iter()
            .map(|action| {
                if action.get("id").and_then(Value::as_str)
                    == placed.get("id").and_then(Value::as_str)
                {
                    placed.clone()
                } else {
                    action
                }
            })
            .collect()
    } else {
        let mut actions = existing;
        actions.push(placed);
        actions
    };
    let mut result = draft.clone();
    let object = super::object_mut(&mut result);
    object.insert("tracks".into(), Value::Array(tracks));
    object.insert("actions".into(), Value::Array(actions));
    result
}

/// `normalizeTimeline(draft, desktop)`：打开草稿时一次性分配轨道。
pub fn normalize_timeline(draft: &Value, desktop: Option<&DesktopLayout>) -> Value {
    let mut seen = std::collections::HashSet::new();
    let tracks = draft
        .get("tracks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|track| {
            let id = track
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            seen.insert(id)
        })
        .collect::<Vec<_>>();
    let mut result = draft.clone();
    {
        let object = super::object_mut(&mut result);
        object.insert("tracks".into(), Value::Array(tracks.clone()));
        object.insert("actions".into(), Value::Array(Vec::new()));
    }
    let original_actions = draft
        .get("actions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for action in sorted_actions(&original_actions) {
        let valid = tracks.iter().any(|track| {
            track.get("id").and_then(Value::as_str) == track_id(&action)
                && track.get("group").and_then(Value::as_str) == Some(group_for(&action))
        });
        if valid {
            let mut actions = result
                .get("actions")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            actions.push(action);
            super::object_mut(&mut result).insert("actions".into(), Value::Array(actions));
        } else {
            result = place_action(&result, &action, desktop, None, false);
        }
    }
    // 保持原始数组顺序（同一时刻的动作顺序不能因轨道分配改变）。
    let assigned = result
        .get("actions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let ordered = original_actions
        .iter()
        .map(|action| {
            assigned
                .iter()
                .find(|candidate| {
                    candidate.get("id").and_then(Value::as_str)
                        == action.get("id").and_then(Value::as_str)
                })
                .cloned()
                .unwrap_or_else(|| action.clone())
        })
        .collect::<Vec<_>>();
    super::object_mut(&mut result).insert("actions".into(), Value::Array(ordered));
    result
}

/// 吸附结果（`snapTime`）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Snap {
    /// 吸附后（或原值）的整数毫秒。
    pub value: f64,
    /// 命中的时间边缘（没有命中 → `None`）。
    pub target: Option<f64>,
}

/// `snapTime(value, edges, threshold)`：吸附到最近的时间边缘。
pub fn snap_time(value: f64, edges: &[f64], threshold: f64) -> Snap {
    let mut distance = threshold;
    let mut target: Option<f64> = None;
    for edge in edges {
        let delta = (edge - value).abs();
        if delta <= distance {
            distance = delta;
            target = Some(*edge);
        }
    }
    Snap {
        value: super::round(target.unwrap_or(value)),
        target,
    }
}

/// 校验 `place_action` 需要的草稿形状（测试/命令层前置检查）。
pub fn require_draft(spec: &Value) -> Result<(), EditError> {
    if !spec.is_object() {
        return Err(EditError::invalid("草稿需为对象"));
    }
    if spec
        .get("actions")
        .map(|actions| !actions.is_array())
        .unwrap_or(false)
    {
        return Err(EditError::invalid("actions 需为数组"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::editing::layout::{DesktopIcon, Rect};
    use serde_json::json;

    fn desktop() -> DesktopLayout {
        DesktopLayout {
            bounds: Rect::new(0, 0, 1000, 1000),
            primary: Rect::new(0, 0, 1000, 1000),
            displays: Vec::new(),
            icons_visible: true,
            icons: vec![DesktopIcon {
                id: "a".into(),
                name: "a".into(),
                x: 10.0,
                y: 10.0,
                width: 64.0,
                height: 80.0,
                image_size: 48.0,
            }],
        }
    }

    #[test]
    fn overlapping_actions_take_parallel_tracks() {
        let draft = json!({
            "id": "s", "durationMs": 8000, "fit": "cover", "muted": true, "assetId": null,
            "actions": []
        });
        let first = place_action(
            &draft,
            &json!({ "id": "a", "kind": "hide-icons", "atMs": 0 }),
            Some(&desktop()),
            None,
            false,
        );
        assert_eq!(first["tracks"].as_array().unwrap().len(), 1);
        // 与 a 同一时刻（可视区间重叠）→ 新建并行轨道（`overlaps` 用 max(1, span)）。
        let second = place_action(
            &first,
            &json!({ "id": "b", "kind": "show-icons", "atMs": 0 }),
            Some(&desktop()),
            None,
            false,
        );
        assert_eq!(second["tracks"].as_array().unwrap().len(), 2);
        assert_eq!(second["actions"].as_array().unwrap().len(), 2);
        // 500 ms 处不与 a 重叠 → 复用第一条轨道。
        let third = place_action(
            &second,
            &json!({ "id": "c", "kind": "hide-icons", "atMs": 500 }),
            Some(&desktop()),
            None,
            false,
        );
        assert_eq!(third["tracks"].as_array().unwrap().len(), 2);
        let track_of = |value: &Value, id: &str| {
            value["actions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|action| action["id"] == json!(id))
                .unwrap()["trackId"]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert_eq!(track_of(&third, "c"), track_of(&third, "a"));
    }

    #[test]
    fn normalize_timeline_moves_actions_with_legacy_tracks() {
        let draft = json!({
            "id": "s", "durationMs": 8000, "fit": "cover", "muted": true, "assetId": null,
            "tracks": [{ "id": "legacy", "group": "windows", "name": "旧轨", "locked": false }],
            "actions": [
                { "id": "a", "kind": "hide-icons", "atMs": 300, "trackId": "legacy" },
                { "id": "b", "kind": "show-icons", "atMs": 100 },
                { "id": "c", "kind": "show-desktop", "atMs": 0, "trackId": "legacy" }
            ]
        });
        let normalized = normalize_timeline(&draft, Some(&desktop()));
        // 顺序保持原数组顺序，且各动作落入分组正确的轨道。
        assert_eq!(normalized["actions"][0]["id"], json!("a"));
        assert_eq!(normalized["actions"][2]["id"], json!("c"));
        let tracks = normalized["tracks"].as_array().unwrap();
        let track_of = |id: &str| {
            let action = normalized["actions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|action| action["id"] == json!(id))
                .unwrap();
            action["trackId"].as_str().unwrap().to_string()
        };
        let group_of = |id: &str| {
            tracks
                .iter()
                .find(|track| track["id"] == json!(id))
                .unwrap()["group"]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert_eq!(group_of(&track_of("a")), "icons");
        assert_eq!(group_of(&track_of("c")), "windows");
        // `c` 的旧轨分组正确 → 原样保留（锁定不影响已合法轨道）。
        assert_eq!(track_of("c"), "legacy");
    }

    #[test]
    fn snap_time_prefers_nearest_edge() {
        assert_eq!(snap_time(97.0, &[0.0, 100.0, 240.0], 8.0).value, 100.0);
        assert_eq!(
            snap_time(97.0, &[0.0, 100.0, 240.0], 8.0).target,
            Some(100.0)
        );
        assert_eq!(
            snap_time(50.0, &[0.0, 100.0], 8.0),
            Snap {
                value: 50.0,
                target: None
            }
        );
        // 距离相同取后面的边缘（<= 比较）。
        assert_eq!(snap_time(50.0, &[40.0, 60.0], 10.0).target, Some(60.0));
    }
}
