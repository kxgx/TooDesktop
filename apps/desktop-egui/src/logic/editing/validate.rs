//! 契约校验（`packages/contracts/index.ts` 的 zod schema 逐项移植）。
//!
//! 与 P2 的 `store::contracts::validate_draft_spec` 相比，这里补齐了 P5 才有的
//! **动作子结构**（region / windowBounds / iconMotion / 鼠标点 / force-field 参数）、
//! 事件时序 refine（`windowTimelineIssues`、`mouseSequenceIssues`、源帧关联）以及
//! `icons-fall` 的 zod 默认值注入。作品包导入解析 manifest 时也走这一套，因此 Rust
//! 拒绝/接受的包与 TS 一致。
//!
//! 错误文案：结构错误用可读中文（与 zod 的 `unrecognized_keys` 等不是逐字相同），
//! 业务 refine 的文案与 TS **逐字一致**（编辑器/命令层直接展示）。

use serde_json::{Map, Value};

use super::action::{window_timeline_issues, MotionPreset};
use super::mouse::mouse_sequence_issues;
use super::{at_ms, duration_ms, kind, EditError};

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

/// `draftSchema` 的 Rust 实现：结构 + 动作子结构（不含事件级 refine）。
pub fn validate_draft(spec: &Value) -> Result<(), EditError> {
    let object = spec
        .as_object()
        .ok_or_else(|| EditError::invalid("草稿需为对象"))?;
    check_keys(object, DRAFT_KEYS, "草稿")?;
    let id = require_str(object, "id", "草稿")?;
    if !crate::logic::store::contracts::is_uuid(id) {
        return Err(EditError::invalid("草稿 id 不是有效的 UUID"));
    }
    let name = require_str(object, "name", "草稿")?;
    if name.trim().chars().count() > 120 {
        return Err(EditError::invalid("name 最多 120 字"));
    }
    match object.get("assetId") {
        Some(Value::Null) => {}
        Some(Value::String(asset_id)) => {
            if !crate::logic::store::contracts::is_uuid(asset_id) {
                return Err(EditError::invalid("草稿 assetId 不是有效的 UUID"));
            }
        }
        _ => return Err(EditError::invalid("草稿 assetId 需为 UUID 或 null")),
    }
    if !object
        .get("durationMs")
        .is_some_and(|value| super::int(value).is_some_and(|duration| duration >= 500))
    {
        return Err(EditError::invalid("durationMs 需为不小于 500 的整数"));
    }
    let actions = object
        .get("actions")
        .and_then(Value::as_array)
        .ok_or_else(|| EditError::invalid("草稿缺少 actions"))?;
    if actions.len() > 64 {
        return Err(EditError::invalid("actions 最多 64 个"));
    }
    let mut action_ids = std::collections::HashSet::new();
    for action in actions {
        validate_action(action)?;
        let action_id = action.get("id").and_then(Value::as_str).unwrap_or_default();
        if !action_ids.insert(action_id.to_string()) {
            return Err(EditError::invalid("动作 ID 重复"));
        }
    }
    if let Some(clips) = object.get("videoClips") {
        let clips = clips
            .as_array()
            .ok_or_else(|| EditError::invalid("videoClips 需为数组"))?;
        if clips.len() > 32 {
            return Err(EditError::invalid("videoClips 最多 32 个"));
        }
        let mut clip_ids = std::collections::HashSet::new();
        for clip in clips {
            let clip = clip
                .as_object()
                .ok_or_else(|| EditError::invalid("视频片段需为对象"))?;
            check_keys(
                clip,
                &["id", "assetId", "atMs", "inMs", "durationMs"],
                "视频片段",
            )?;
            let clip_id = require_str(clip, "id", "视频片段")?;
            if !crate::logic::store::contracts::is_uuid(clip_id) {
                return Err(EditError::invalid("视频片段 id 不是有效的 UUID"));
            }
            if !clip_ids.insert(clip_id.to_string()) {
                return Err(EditError::invalid("视频片段 ID 重复"));
            }
            let asset_id = require_str(clip, "assetId", "视频片段")?;
            if !crate::logic::store::contracts::is_uuid(asset_id) {
                return Err(EditError::invalid("视频片段 assetId 不是有效的 UUID"));
            }
            if !clip
                .get("atMs")
                .is_some_and(|value| super::int(value).is_some_and(|at| at >= 0))
                || !clip
                    .get("inMs")
                    .is_some_and(|value| super::int(value).is_some_and(|in_ms| in_ms >= 0))
                || !clip
                    .get("durationMs")
                    .is_some_and(|value| super::int(value).is_some_and(|duration| duration >= 100))
            {
                return Err(EditError::invalid(
                    "视频片段的时间需为非负整数，片段至少 0.1 秒",
                ));
            }
        }
    }
    if let Some(editing) = object.get("videoEditing") {
        let editing = editing
            .as_object()
            .ok_or_else(|| EditError::invalid("videoEditing 需为对象"))?;
        check_keys(editing, &["autoJoin", "tailMs", "gapFill"], "videoEditing")?;
        if !editing.get("autoJoin").is_some_and(Value::is_boolean) {
            return Err(EditError::invalid("videoEditing.autoJoin 需为布尔值"));
        }
        if !editing
            .get("tailMs")
            .is_some_and(|value| super::int(value).is_some_and(|tail| tail >= 0))
        {
            return Err(EditError::invalid("videoEditing.tailMs 需为非负整数"));
        }
        if !matches!(
            editing.get("gapFill").and_then(Value::as_str),
            Some("hold" | "black")
        ) {
            return Err(EditError::invalid(
                "videoEditing.gapFill 需为 hold 或 black",
            ));
        }
    }
    if let Some(links) = object.get("actionLinks") {
        let links = links
            .as_array()
            .ok_or_else(|| EditError::invalid("actionLinks 需为数组"))?;
        if links.len() > 64 {
            return Err(EditError::invalid("actionLinks 最多 64 个"));
        }
        let mut link_ids = std::collections::HashSet::new();
        for link in links {
            let link = link
                .as_object()
                .ok_or_else(|| EditError::invalid("动作关联需为对象"))?;
            check_keys(link, &["actionId", "clipId", "sourceMs"], "动作关联")?;
            let action_id = require_str(link, "actionId", "动作关联")?;
            if !crate::logic::store::contracts::is_uuid(action_id) {
                return Err(EditError::invalid("动作关联 actionId 不是有效的 UUID"));
            }
            if !link_ids.insert(action_id.to_string()) {
                return Err(EditError::invalid("动作关联重复"));
            }
            let clip_id = require_str(link, "clipId", "动作关联")?;
            if !crate::logic::store::contracts::is_uuid(clip_id) {
                return Err(EditError::invalid("动作关联 clipId 不是有效的 UUID"));
            }
            if !link
                .get("sourceMs")
                .is_some_and(|value| super::int(value).is_some_and(|source| source >= 0))
            {
                return Err(EditError::invalid("动作关联 sourceMs 需为非负整数"));
            }
        }
    }
    if let Some(tracks) = object.get("tracks") {
        let tracks = tracks
            .as_array()
            .ok_or_else(|| EditError::invalid("tracks 需为数组"))?;
        if tracks.len() > 128 {
            return Err(EditError::invalid("tracks 最多 128 条"));
        }
        let mut track_ids = std::collections::HashSet::new();
        for track in tracks {
            let track = track
                .as_object()
                .ok_or_else(|| EditError::invalid("轨道需为对象"))?;
            check_keys(track, &["id", "group", "name", "locked"], "轨道")?;
            let track_id = require_str(track, "id", "轨道")?;
            if track_id.is_empty() || track_id.chars().count() > 80 {
                return Err(EditError::invalid("轨道 id 长度需在 1–80 之间"));
            }
            if !track_ids.insert(track_id.to_string()) {
                return Err(EditError::invalid("轨道 id 重复"));
            }
            if !matches!(
                track.get("group").and_then(Value::as_str),
                Some("windows" | "this-pc" | "icons" | "animation" | "mouse" | "field")
            ) {
                return Err(EditError::invalid("轨道 group 不合法"));
            }
            let name = require_str(track, "name", "轨道")?;
            let trimmed = name.trim().chars().count();
            if trimmed < 1 || trimmed > 60 {
                return Err(EditError::invalid("轨道 name 长度需在 1–60 之间"));
            }
            if !track.get("locked").is_some_and(Value::is_boolean) {
                return Err(EditError::invalid("轨道 locked 需为布尔值"));
            }
        }
    }
    if !matches!(
        object.get("fit").and_then(Value::as_str),
        Some("cover" | "contain")
    ) {
        return Err(EditError::invalid("fit 需为 cover 或 contain"));
    }
    if !object.get("muted").is_some_and(Value::is_boolean) {
        return Err(EditError::invalid("muted 需为布尔值"));
    }
    Ok(())
}

/// `eventSpecSchema`：在 [`validate_draft`] 之上做事件级 refine（顺序与 zod 一致）。
pub fn validate_event_spec(spec: &Value) -> Result<(), EditError> {
    validate_draft(spec)?;
    let object = spec.as_object().expect("validate_draft 已确认对象");
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if name.is_empty() {
        return Err(EditError::invalid("请为事件命名"));
    }
    let has_video_clips = object.get("videoClips").is_some();
    let has_asset = object
        .get("assetId")
        .and_then(Value::as_str)
        .is_some_and(|asset| !asset.is_empty());
    let clips = super::video::video_clips(spec);
    if if has_video_clips {
        clips.is_empty()
    } else {
        !has_asset
    } {
        return Err(EditError::invalid("请向时间线添加视频片段"));
    }
    let duration = object
        .get("durationMs")
        .and_then(Value::as_f64)
        .unwrap_or_default();
    if has_video_clips {
        let mut sorted = clips.clone();
        sorted.sort_by(|left, right| {
            at_ms(left)
                .partial_cmp(&at_ms(right))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut ids = std::collections::HashSet::new();
        for clip in &sorted {
            let id = clip.get("id").and_then(Value::as_str).unwrap_or_default();
            if !ids.insert(id.to_string()) {
                return Err(EditError::invalid("视频片段 ID 重复"));
            }
        }
        for (index, clip) in sorted.iter().enumerate() {
            let at = at_ms(clip);
            let in_ms = clip.get("inMs").and_then(Value::as_f64).unwrap_or_default();
            let clip_duration = clip
                .get("durationMs")
                .and_then(Value::as_f64)
                .unwrap_or_default();
            if !super::video::is_safe_integer(at + clip_duration)
                || !super::video::is_safe_integer(in_ms + clip_duration)
            {
                return Err(EditError::invalid("视频时间超出可精确表示的范围"));
            }
            if at + clip_duration > duration {
                return Err(EditError::invalid("视频片段超出演出时长"));
            }
            if index > 0 {
                let previous = &sorted[index - 1];
                if at_ms(previous)
                    + previous
                        .get("durationMs")
                        .and_then(Value::as_f64)
                        .unwrap_or_default()
                    > at
                {
                    return Err(EditError::invalid("同一视频轨道的片段不能重叠"));
                }
            }
        }
    }
    let actions = object
        .get("actions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut action_ids = std::collections::HashSet::new();
    for action in &actions {
        let id = action.get("id").and_then(Value::as_str).unwrap_or_default();
        if !action_ids.insert(id.to_string()) {
            return Err(EditError::invalid("动作 ID 重复"));
        }
    }
    let links = object
        .get("actionLinks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut link_ids = std::collections::HashSet::new();
    for link in &links {
        let action_id = link
            .get("actionId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !link_ids.insert(action_id.to_string()) {
            return Err(EditError::invalid("动作关联重复"));
        }
    }
    for link in &links {
        let action_id = link
            .get("actionId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let clip_id = link
            .get("clipId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let source = link
            .get("sourceMs")
            .and_then(Value::as_f64)
            .unwrap_or_default();
        let action = actions
            .iter()
            .find(|action| action.get("id").and_then(Value::as_str) == Some(action_id));
        let clip = clips
            .iter()
            .find(|clip| clip.get("id").and_then(Value::as_str) == Some(clip_id));
        let (Some(action), Some(clip)) = (action, clip) else {
            return Err(EditError::invalid(
                "动作与关联视频的时间不一致，请重新关联或改为整场时间",
            ));
        };
        let in_ms = clip.get("inMs").and_then(Value::as_f64).unwrap_or_default();
        let clip_duration = clip
            .get("durationMs")
            .and_then(Value::as_f64)
            .unwrap_or_default();
        let clip_at = at_ms(clip);
        let expected = clip_at + source - in_ms;
        if source < in_ms || source >= in_ms + clip_duration || at_ms(action) != expected {
            return Err(EditError::invalid(
                "动作与关联视频的时间不一致，请重新关联或改为整场时间",
            ));
        }
    }
    for action in &actions {
        if at_ms(action) >= duration {
            return Err(EditError::invalid("动作必须位于演出时长内"));
        }
    }
    if let Some(issue) = window_timeline_issues(&actions)
        .into_iter()
        .chain(mouse_sequence_issues(&actions, duration))
        .next()
    {
        return Err(EditError::invalid(issue));
    }
    for action in &actions {
        if let Some(action_duration) = duration_ms(action) {
            if !super::video::is_safe_integer(at_ms(action) + action_duration) {
                return Err(EditError::invalid("动作时间超出可精确表示的范围"));
            }
        }
    }
    for action in &actions {
        if kind(action) == "force-field"
            && at_ms(action) + duration_ms(action).unwrap_or_default() > duration
        {
            return Err(EditError::invalid("力场超出演出范围"));
        }
    }
    for action in &actions {
        if kind(action) == "window-move"
            && at_ms(action) + duration_ms(action).unwrap_or_default() > duration
        {
            return Err(EditError::invalid("窗口移动超出演出范围"));
        }
    }
    for action in &actions {
        if kind(action) == "icons-fall"
            && at_ms(action) + duration_ms(action).unwrap_or_default() > duration
        {
            return Err(EditError::invalid("图标动画的单图标时长超出演出范围"));
        }
    }
    Ok(())
}

/// `icons-fall` / `settleAtBottom` / `motion` 的 zod `.default()` 注入。
///
/// TS 的 `eventPackageSchema.parse` 会把这些默认值写进解析结果，导入后的草稿因此
/// 显式带上它们；Rust 导入走同一语义，保证两边落库数据一致。
pub fn apply_draft_defaults(spec: &Value) -> Value {
    let mut next = spec.clone();
    let Some(actions) = next.get_mut("actions").and_then(Value::as_array_mut) else {
        return next;
    };
    let legacy = json_motion_legacy();
    for action in actions {
        if kind(action) != "icons-fall" {
            continue;
        }
        let object = super::object_mut(action);
        object
            .entry("settleAtBottom")
            .or_insert_with(|| Value::from(false));
        object.entry("motion").or_insert_with(|| legacy.clone());
    }
    next
}

fn json_motion_legacy() -> Value {
    super::action::motion_preset(MotionPreset::Legacy)
        .map(|definition| definition.motion.to_json())
        .unwrap_or(Value::Null)
}

// ---------------------------------------------------------------------------
// 动作子结构
// ---------------------------------------------------------------------------

/// 校验一个动作（`actionSchema`，strict）。
pub fn validate_action(action: &Value) -> Result<(), EditError> {
    let object = action
        .as_object()
        .ok_or_else(|| EditError::invalid("动作需为对象"))?;
    let id = require_str(object, "id", "动作")?;
    if !crate::logic::store::contracts::is_uuid(id) {
        return Err(EditError::invalid("动作 id 不是有效的 UUID"));
    }
    let at = object
        .get("atMs")
        .and_then(super::int)
        .filter(|at| *at >= 0)
        .ok_or_else(|| EditError::invalid("动作 atMs 需为非负整数"))?;
    let _ = at;
    if let Some(track) = object.get("trackId") {
        let track = track
            .as_str()
            .ok_or_else(|| EditError::invalid("动作 trackId 需为字符串"))?;
        let length = track.chars().count();
        if !(1..=80).contains(&length) {
            return Err(EditError::invalid("动作 trackId 长度需在 1–80 之间"));
        }
    }
    let kind = require_str(object, "kind", "动作")?;
    match kind {
        "hide-icons" | "show-icons" | "show-desktop" | "restore-windows" => {
            check_keys(object, &["id", "atMs", "trackId", "kind"], "动作")?;
        }
        "icons-fall" => {
            check_keys(
                object,
                &[
                    "id",
                    "atMs",
                    "trackId",
                    "kind",
                    "region",
                    "coordinateSpace",
                    "durationMs",
                    "staggerMs",
                    "order",
                    "style",
                    "direction",
                    "strength",
                    "seed",
                    "settleAtBottom",
                    "motion",
                ],
                "图标动画",
            )?;
            validate_region(object.get("region"), "图标动画")?;
            validate_coordinate_space(object)?;
            int_range(object.get("durationMs"), 200, 10_000, "图标动画 durationMs")?;
            int_range(object.get("staggerMs"), 0, 2_000, "图标动画 staggerMs")?;
            enum_field(
                object.get("order"),
                &[
                    "left-to-right",
                    "right-to-left",
                    "top-to-bottom",
                    "bottom-to-top",
                    "random",
                    "center-out",
                ],
                "图标动画 order",
            )?;
            enum_field(
                object.get("style"),
                &["gravity", "tumble", "float", "bounce", "dissolve"],
                "图标动画 style",
            )?;
            enum_field(
                object.get("direction"),
                &["down", "left", "right"],
                "图标动画 direction",
            )?;
            number_range(object.get("strength"), 0.2, 3.0, "图标动画 strength")?;
            int_range(object.get("seed"), 0, 2_147_483_647, "图标动画 seed")?;
            if let Some(settle) = object.get("settleAtBottom") {
                if !settle.is_boolean() {
                    return Err(EditError::invalid("settleAtBottom 需为布尔值"));
                }
            }
            if let Some(motion) = object.get("motion") {
                validate_motion(motion)?;
            }
        }
        "force-field" => {
            check_keys(
                object,
                &[
                    "id",
                    "atMs",
                    "trackId",
                    "kind",
                    "durationMs",
                    "region",
                    "coordinateSpace",
                    "shape",
                    "forceType",
                    "strength",
                    "angleDeg",
                    "center",
                    "feather",
                    "damping",
                ],
                "力场",
            )?;
            let duration = object
                .get("durationMs")
                .and_then(super::int)
                .filter(|duration| *duration >= 200)
                .ok_or_else(|| EditError::invalid("力场 durationMs 至少 200"))?;
            let _ = duration;
            validate_region(object.get("region"), "力场")?;
            validate_coordinate_space(object)?;
            enum_field(object.get("shape"), &["rectangle", "ellipse"], "力场 shape")?;
            enum_field(
                object.get("forceType"),
                &["directional", "attract", "repel"],
                "力场 forceType",
            )?;
            number_range(object.get("strength"), 0.0, 8.0, "力场 strength")?;
            number_range(object.get("angleDeg"), -180.0, 180.0, "力场 angleDeg")?;
            number_range(object.get("feather"), 0.0, 1.0, "力场 feather")?;
            number_range(object.get("damping"), 0.0, 12.0, "力场 damping")?;
            let center = object
                .get("center")
                .and_then(Value::as_object)
                .ok_or_else(|| EditError::invalid("力场 center 需为对象"))?;
            check_keys(center, &["x", "y"], "力场 center")?;
            number_range(center.get("x"), 0.0, 1.0, "center.x")?;
            number_range(center.get("y"), 0.0, 1.0, "center.y")?;
        }
        "window-open" | "window-close" | "window-move" | "window-minimize" | "window-maximize"
        | "window-restore" => {
            check_keys(
                object,
                &[
                    "id",
                    "atMs",
                    "trackId",
                    "kind",
                    "target",
                    "bounds",
                    "durationMs",
                    "easing",
                ],
                "窗口动作",
            )?;
            if object.get("target").and_then(Value::as_str) != Some("this-pc") {
                return Err(EditError::invalid("窗口动作 target 需为 this-pc"));
            }
            validate_window_bounds(object.get("bounds"))?;
            int_range(object.get("durationMs"), 200, 10_000, "窗口动作 durationMs")?;
            enum_field(
                object.get("easing"),
                &["linear", "smooth"],
                "窗口动作 easing",
            )?;
        }
        "mouse-sequence" => {
            check_keys(
                object,
                &["id", "atMs", "trackId", "kind", "durationMs", "points"],
                "鼠标动作",
            )?;
            if !object
                .get("durationMs")
                .and_then(super::int)
                .is_some_and(|duration| duration >= 200)
            {
                return Err(EditError::invalid("鼠标动作 durationMs 至少 200"));
            }
            let points = object
                .get("points")
                .and_then(Value::as_array)
                .ok_or_else(|| EditError::invalid("鼠标动作缺少 points"))?;
            if !(2..=2048).contains(&points.len()) {
                return Err(EditError::invalid("鼠标动作 points 需为 2–2048 个"));
            }
            for point in points {
                let point = point
                    .as_object()
                    .ok_or_else(|| EditError::invalid("鼠标点需为对象"))?;
                check_keys(point, &["ms", "x", "y", "buttons"], "鼠标点")?;
                int_range(point.get("ms"), 0, i64::MAX, "鼠标点 ms")?;
                number_range(point.get("x"), 0.0, 1.0, "鼠标点 x")?;
                number_range(point.get("y"), 0.0, 1.0, "鼠标点 y")?;
                int_range(point.get("buttons"), 0, 3, "鼠标点 buttons")?;
            }
        }
        _ => return Err(EditError::invalid(format!("未知动作类型 {kind}"))),
    }
    Ok(())
}

fn validate_motion(motion: &Value) -> Result<(), EditError> {
    let object = motion
        .as_object()
        .ok_or_else(|| EditError::invalid("motion 需为对象"))?;
    check_keys(
        object,
        &[
            "preset",
            "emitter",
            "speed",
            "angleDeg",
            "spreadDeg",
            "gravity",
            "drag",
            "spin",
            "restitution",
        ],
        "motion",
    )?;
    enum_field(
        object.get("preset"),
        &[
            "legacy",
            "drop",
            "explode",
            "shockwave",
            "wind",
            "float",
            "custom",
        ],
        "motion preset",
    )?;
    enum_field(
        object.get("emitter"),
        &["directional", "radial", "horizontal-radial"],
        "motion emitter",
    )?;
    number_range(object.get("speed"), 0.0, 3.0, "motion speed")?;
    number_range(object.get("angleDeg"), -180.0, 180.0, "motion angleDeg")?;
    number_range(object.get("spreadDeg"), 0.0, 180.0, "motion spreadDeg")?;
    number_range(object.get("gravity"), 0.0, 4.0, "motion gravity")?;
    number_range(object.get("drag"), 0.0, 4.0, "motion drag")?;
    number_range(object.get("spin"), 0.0, 4.0, "motion spin")?;
    number_range(object.get("restitution"), 0.0, 0.9, "motion restitution")?;
    Ok(())
}

fn validate_coordinate_space(object: &Map<String, Value>) -> Result<(), EditError> {
    if let Some(space) = object.get("coordinateSpace") {
        enum_field(Some(space), &["primary", "desktop"], "coordinateSpace")?;
    }
    Ok(())
}

/// 校验归一化区域（`regionSchema`）。
pub fn validate_region(value: Option<&Value>, what: &str) -> Result<(), EditError> {
    let region = value
        .and_then(Value::as_object)
        .ok_or_else(|| EditError::invalid(format!("{what}缺少 region")))?;
    check_keys(region, &["x", "y", "width", "height"], "region")?;
    number_range(region.get("x"), 0.0, 1.0, "region.x")?;
    number_range(region.get("y"), 0.0, 1.0, "region.y")?;
    number_range(region.get("width"), 0.0, 1.0, "region.width")?;
    number_range(region.get("height"), 0.0, 1.0, "region.height")?;
    let number = |key: &str| region.get(key).and_then(Value::as_f64).unwrap_or_default();
    if number("width") <= 0.0 || number("height") <= 0.0 {
        return Err(EditError::invalid("region 宽高需为正数"));
    }
    if number("x") + number("width") > 1.000001 || number("y") + number("height") > 1.000001 {
        return Err(EditError::invalid("区域超出桌面"));
    }
    Ok(())
}

/// 校验主屏工作区归一化窗口矩形（`windowBoundsSchema`）。
pub fn validate_window_bounds(value: Option<&Value>) -> Result<(), EditError> {
    let bounds = value
        .and_then(Value::as_object)
        .ok_or_else(|| EditError::invalid("窗口动作缺少 bounds"))?;
    check_keys(bounds, &["x", "y", "width", "height"], "bounds")?;
    number_range(bounds.get("x"), 0.0, 0.95, "bounds.x")?;
    number_range(bounds.get("y"), 0.0, 0.95, "bounds.y")?;
    number_range(bounds.get("width"), 0.2, 1.0, "bounds.width")?;
    number_range(bounds.get("height"), 0.2, 1.0, "bounds.height")?;
    let number = |key: &str| bounds.get(key).and_then(Value::as_f64).unwrap_or_default();
    if number("x") + number("width") > 1.000001 || number("y") + number("height") > 1.000001 {
        return Err(EditError::invalid("窗口超出主屏工作区"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 小工具
// ---------------------------------------------------------------------------

fn check_keys(object: &Map<String, Value>, allowed: &[&str], what: &str) -> Result<(), EditError> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(EditError::invalid(format!("{what}包含未知字段 {key}")));
        }
    }
    Ok(())
}

fn require_str<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<&'a str, EditError> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| EditError::invalid(format!("{what}缺少 {key}")))
}

fn number_range(value: Option<&Value>, min: f64, max: f64, field: &str) -> Result<(), EditError> {
    let number = value
        .and_then(Value::as_f64)
        .ok_or_else(|| EditError::invalid(format!("{field} 需为数字")))?;
    if !number.is_finite() || number < min || number > max {
        return Err(EditError::invalid(format!("{field} 需在 {min}–{max} 之间")));
    }
    Ok(())
}

fn int_range(value: Option<&Value>, min: i64, max: i64, field: &str) -> Result<(), EditError> {
    let number = value
        .and_then(super::int)
        .ok_or_else(|| EditError::invalid(format!("{field} 需为整数")))?;
    if number < min || number > max {
        return Err(EditError::invalid(format!("{field} 超出允许范围")));
    }
    Ok(())
}

fn enum_field(value: Option<&Value>, allowed: &[&str], field: &str) -> Result<(), EditError> {
    let text = value
        .and_then(Value::as_str)
        .ok_or_else(|| EditError::invalid(format!("{field} 需为字符串")))?;
    if !allowed.contains(&text) {
        return Err(EditError::invalid(format!("{field} 不合法")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spec() -> Value {
        json!({
            "id": "11111111-2222-4333-8444-555555555555",
            "name": "测试",
            "assetId": "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
            "durationMs": 8000,
            "actions": [
                { "id": "66666666-7777-4888-8999-aaaaaaaaaaaa", "kind": "show-desktop", "atMs": 0 }
            ],
            "fit": "cover",
            "muted": true
        })
    }

    #[test]
    fn draft_accepts_valid_spec_and_rejects_unknown_fields() {
        assert!(validate_draft(&spec()).is_ok());
        let mut invalid = spec();
        invalid["extra"] = json!(1);
        assert!(validate_draft(&invalid).is_err());
        let mut short = spec();
        short["durationMs"] = json!(499);
        assert!(validate_draft(&short).is_err());
    }

    #[test]
    fn action_substructure_is_enforced() {
        let mut fall = spec();
        fall["actions"] = json!([{
            "id": "66666666-7777-4888-8999-aaaaaaaaaaaa",
            "kind": "icons-fall", "atMs": 0, "durationMs": 900, "staggerMs": 70,
            "order": "top-to-bottom", "style": "gravity", "direction": "down",
            "strength": 1, "seed": 42,
            "region": { "x": 0, "y": 0, "width": 1, "height": 1 }
        }]);
        // 缺失 settleAtBottom / motion 在 zod 里有默认值 → 通过。
        assert!(validate_draft(&fall).is_ok());
        let defaults = apply_draft_defaults(&fall);
        assert_eq!(defaults["actions"][0]["settleAtBottom"], json!(false));
        assert_eq!(defaults["actions"][0]["motion"]["preset"], json!("legacy"));
        // 区域越界被拒绝。
        fall["actions"][0]["region"] = json!({ "x": 0.6, "y": 0, "width": 0.5, "height": 1 });
        assert!(validate_draft(&fall).is_err());
    }

    #[test]
    fn event_spec_reports_first_business_issue() {
        let mut no_name = spec();
        no_name["name"] = json!("");
        assert_eq!(
            validate_event_spec(&no_name).unwrap_err().message,
            "请为事件命名"
        );
        let mut window = spec();
        window["actions"] = json!([
            { "id": "66666666-7777-4888-8999-aaaaaaaaaaaa", "kind": "window-close", "atMs": 0, "target": "this-pc", "durationMs": 200, "easing": "linear", "bounds": { "x": 0, "y": 0, "width": 0.5, "height": 0.5 } }
        ]);
        assert_eq!(
            validate_event_spec(&window).unwrap_err().message,
            "窗口动作需要先添加一次“打开此电脑”。"
        );
    }

    #[test]
    fn clips_and_links_are_cross_checked() {
        let mut linked = spec();
        let clip = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
        linked["assetId"] = Value::Null;
        linked["videoClips"] = json!([{ "id": clip, "assetId": "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee", "atMs": 1000, "inMs": 0, "durationMs": 3000 }]);
        linked["actions"] = json!([{ "id": "66666666-7777-4888-8999-aaaaaaaaaaaa", "kind": "hide-icons", "atMs": 1500 }]);
        linked["actionLinks"] = json!([{ "actionId": "66666666-7777-4888-8999-aaaaaaaaaaaa", "clipId": clip, "sourceMs": 500 }]);
        assert!(validate_event_spec(&linked).is_ok());
        linked["actionLinks"][0]["sourceMs"] = json!(600);
        assert_eq!(
            validate_event_spec(&linked).unwrap_err().message,
            "动作与关联视频的时间不一致，请重新关联或改为整场时间"
        );
        // 引用片段必须在 videoClips 里。
        linked["actionLinks"] = json!([{ "actionId": "66666666-7777-4888-8999-aaaaaaaaaaaa", "clipId": "bbbbbbbb-bbbb-4ccc-8ddd-eeeeeeeeeeee", "sourceMs": 500 }]);
        assert!(validate_event_spec(&linked).is_err());
    }
}
