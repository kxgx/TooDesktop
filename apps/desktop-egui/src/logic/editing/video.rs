//! 视频时间线编辑（`packages/events/video.ts` + `video-editing.ts`）。
//!
//! 所有函数都是“不可变编辑”：输入 `EventDraft` JSON 不被修改，返回新对象；ID 由调用
//! 方/new_uuid 生成。`commitVideoEdit` 是唯一的原子提交点——它按源帧关联重算动作时间、
//! 检查锁定轨道、重算演出时长，最后用 `draftSchema` 级别的校验（[`super::validate`]）
//! 拒绝非法结果，并优先返回与 TS 相同的第一条错误文案。

use serde_json::{json, Value};

use super::action::action_span;
use super::layout::DesktopLayout;
use super::mouse::mouse_sequence_issues;
use super::validate::validate_draft;
use super::{at_ms, number, track_id, EditError};

/// 片间空档填充方式（`videoEditingSchema.gapFill`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GapFill {
    /// 保持上一段末帧。
    Hold,
    /// 黑场。
    Black,
}

impl GapFill {
    /// 字符串形式。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hold => "hold",
            Self::Black => "black",
        }
    }

    /// 解析。
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "hold" => Some(Self::Hold),
            "black" => Some(Self::Black),
            _ => None,
        }
    }
}

/// 视频编辑设置（`videoEditing`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoEditing {
    /// 自动衔接（删除/插入片段时平移后续片段）。
    pub auto_join: bool,
    /// 内容结束后的收尾时间。
    pub tail_ms: i64,
    /// 空档画面。
    pub gap_fill: GapFill,
}

impl VideoEditing {
    /// 默认值（`videoEditing(spec)` 的缺省）。
    pub const fn default_settings() -> Self {
        Self {
            auto_join: true,
            tail_ms: 0,
            gap_fill: GapFill::Hold,
        }
    }

    /// 写成 JSON。
    pub fn to_json(self) -> Value {
        json!({
            "autoJoin": self.auto_join,
            "tailMs": self.tail_ms,
            "gapFill": self.gap_fill.as_str(),
        })
    }
}

/// `videoEditing(spec)`：读取或返回默认值。
pub fn video_editing(spec: &Value) -> VideoEditing {
    let Some(editing) = spec.get("videoEditing").and_then(Value::as_object) else {
        return VideoEditing::default_settings();
    };
    VideoEditing {
        auto_join: editing
            .get("autoJoin")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        tail_ms: editing.get("tailMs").and_then(Value::as_i64).unwrap_or(0),
        gap_fill: editing
            .get("gapFill")
            .and_then(Value::as_str)
            .and_then(GapFill::parse)
            .unwrap_or(GapFill::Hold),
    }
}

/// 显式片段数组（`spec.videoClips` 原样，未排序）。
fn explicit_clips(spec: &Value) -> Vec<Value> {
    spec.get("videoClips")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// `videoClips(spec)`：显式 `videoClips`（按 `atMs` 稳定排序）或旧版单 `assetId`。
pub fn video_clips(spec: &Value) -> Vec<Value> {
    if spec.get("videoClips").is_some() {
        let mut clips = explicit_clips(spec)
            .into_iter()
            .enumerate()
            .collect::<Vec<_>>();
        clips.sort_by(|(left_index, left), (right_index, right)| {
            super::num(left.get("atMs").unwrap_or(&Value::Null))
                .unwrap_or_default()
                .partial_cmp(
                    &super::num(right.get("atMs").unwrap_or(&Value::Null)).unwrap_or_default(),
                )
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(left_index.cmp(right_index))
        });
        return clips.into_iter().map(|(_, clip)| clip).collect();
    }
    let Some(asset_id) = spec.get("assetId").and_then(Value::as_str) else {
        return Vec::new();
    };
    vec![json!({
        "id": spec.get("id").cloned().unwrap_or(Value::Null),
        "assetId": asset_id,
        "atMs": 0,
        "inMs": 0,
        "durationMs": spec.get("durationMs").cloned().unwrap_or(Value::from(0)),
    })]
}

/// `videoAssetIds(spec)`：按片段顺序去重的素材 id。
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

/// 片段的结束时间（`atMs + durationMs`）。
fn clip_end(clip: &Value) -> f64 {
    at_ms(clip)
        + clip
            .get("durationMs")
            .and_then(Value::as_f64)
            .unwrap_or_default()
}

/// 片段入点。
fn clip_in(clip: &Value) -> f64 {
    clip.get("inMs").and_then(Value::as_f64).unwrap_or_default()
}

/// 片段 id。
fn clip_id(clip: &Value) -> &str {
    clip.get("id").and_then(Value::as_str).unwrap_or_default()
}

/// 片段在时间线上持续到哪（与 `videoClips(spec)` 相同的语义）。
pub fn video_end(spec: &Value) -> f64 {
    video_clips(spec)
        .iter()
        .map(clip_end)
        .fold(0.0f64, f64::max)
}

/// `contentEnd(spec, desktop)`。
pub fn content_end(spec: &Value, desktop: Option<&DesktopLayout>) -> f64 {
    let mut end = 500.0f64.max(video_end(spec));
    for action in spec
        .get("actions")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        end = end.max(at_ms(action) + 1.0f64.max(action_span(action, desktop)));
    }
    end
}

/// `fitContent(spec, desktop)`：按内容结束 + 收尾时间重算演出时长。
pub fn fit_content(spec: &Value, desktop: Option<&DesktopLayout>) -> Result<Value, EditError> {
    let settings = video_editing(spec);
    let duration_ms = content_end(spec, desktop) + settings.tail_ms as f64;
    if !is_safe_integer(duration_ms) {
        return Err(EditError::invalid("演出时间超出可精确表示的范围"));
    }
    let mut next = spec.clone();
    let object = super::object_mut(&mut next);
    object.insert("videoEditing".into(), settings.to_json());
    object.insert("durationMs".into(), number(duration_ms));
    Ok(next)
}

/// `Number.isSafeInteger`。
pub fn is_safe_integer(value: f64) -> bool {
    value.is_finite() && value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_991.0
}

/// 动作 JSON 数组（`spec.actions`）。
fn actions(spec: &Value) -> Vec<Value> {
    spec.get("actions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// 轨道 JSON 数组（`spec.tracks`）。
fn tracks(spec: &Value) -> Vec<Value> {
    spec.get("tracks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// 某个轨道是否锁定（`spec.tracks?.some(t => t.id===id && t.locked)`）。
fn track_locked(spec: &Value, track: Option<&str>) -> bool {
    let Some(track) = track else {
        return false;
    };
    tracks(spec).iter().any(|candidate| {
        candidate.get("id").and_then(Value::as_str) == Some(track)
            && candidate
                .get("locked")
                .and_then(Value::as_bool)
                .unwrap_or(false)
    })
}

/// 把 `videoClips` 写成排序好的数组，并同步 `assetId`/`durationMs`（`withVideoClips`）。
pub fn with_video_clips(spec: &Value, clips: &[Value]) -> Value {
    let mut sorted = clips.to_vec();
    sorted.sort_by(|left, right| {
        at_ms(left)
            .partial_cmp(&at_ms(right))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut next = spec.clone();
    let object = super::object_mut(&mut next);
    let asset_id = sorted
        .first()
        .and_then(|clip| clip.get("assetId").cloned())
        .unwrap_or(Value::Null);
    object.insert("assetId".into(), asset_id);
    let duration = sorted.iter().map(clip_end).fold(
        spec.get("durationMs")
            .and_then(Value::as_f64)
            .unwrap_or_default(),
        f64::max,
    );
    object.insert("videoClips".into(), Value::Array(sorted));
    object.insert("durationMs".into(), number(duration));
    next
}

/// 时间点上的片段与源时间（`videoAt`）。
pub struct VideoAt {
    /// 片段。
    pub clip: Value,
    /// 源视频位置。
    pub source_ms: f64,
}

/// 时间点上的帧（`videoFrameAt`）。
pub struct VideoFrame {
    /// 片段。
    pub clip: Value,
    /// 源视频位置。
    pub source_ms: f64,
    /// 是否为空隙保持帧。
    pub hold: bool,
}

/// `videoAt(spec, ms)`。
pub fn video_at(spec: &Value, ms: f64) -> Option<VideoAt> {
    let clips = video_clips(spec);
    let duration = spec
        .get("durationMs")
        .and_then(Value::as_f64)
        .unwrap_or_default();
    let time = ms.max(0.0).min((duration - 0.01).max(0.0));
    let clip = clips
        .iter()
        .find(|clip| time >= at_ms(clip) && time < clip_end(clip))?;
    Some(VideoAt {
        clip: clip.clone(),
        source_ms: clip_in(clip) + time - at_ms(clip),
    })
}

/// `videoFrameAt(spec, ms)`：空隙按 `gapFill: 'hold'` 保持上一段末帧。
pub fn video_frame_at(spec: &Value, ms: f64) -> Option<VideoFrame> {
    if let Some(at) = video_at(spec, ms) {
        return Some(VideoFrame {
            clip: at.clip,
            source_ms: at.source_ms,
            hold: false,
        });
    }
    if spec
        .get("videoEditing")
        .and_then(|editing| editing.get("gapFill"))
        .and_then(Value::as_str)
        != Some("hold")
    {
        return None;
    }
    let clip = video_clips(spec)
        .into_iter()
        .rev()
        .find(|clip| clip_end(clip) <= ms)?;
    let duration = clip
        .get("durationMs")
        .and_then(Value::as_f64)
        .unwrap_or_default();
    Some(VideoFrame {
        clip: clip.clone(),
        source_ms: clip_in(&clip) + (duration - 40.0).max(0.0),
        hold: true,
    })
}

/// `videoIssues(spec, assets)`（去重、保持顺序）。
pub fn video_issues(spec: &Value, assets: Option<&[Value]>) -> Vec<String> {
    let clips = video_clips(spec);
    let duration = spec
        .get("durationMs")
        .and_then(Value::as_f64)
        .unwrap_or_default();
    let mut issues = Vec::new();
    if clips.len() > 32 {
        issues.push("每场演出最多32个视频片段".to_string());
    }
    for (index, clip) in clips.iter().enumerate() {
        let at = at_ms(clip);
        let in_ms = clip_in(clip);
        let clip_duration = clip
            .get("durationMs")
            .and_then(Value::as_f64)
            .unwrap_or_default();
        if at < 0.0
            || in_ms < 0.0
            || clip_duration < 100.0
            || !is_safe_integer(at + clip_duration)
            || !is_safe_integer(in_ms + clip_duration)
        {
            issues.push("视频时间须为非负有效毫秒数，片段至少0.1秒".to_string());
        }
        if at + clip_duration > duration {
            issues.push("视频片段超出演出时长，请延长演出或裁短片段".to_string());
        }
        if index > 0 {
            let previous = &clips[index - 1];
            if clip_end(previous) > at {
                issues.push("该位置已有视频，请移至空白处或片段末尾".to_string());
            }
        }
        if let Some(assets) = assets {
            let asset = assets.iter().find(|asset| {
                asset.get("id").and_then(Value::as_str)
                    == clip.get("assetId").and_then(Value::as_str)
            });
            let within = asset
                .filter(|asset| asset.get("kind").and_then(Value::as_str) == Some("video"))
                .map(|asset| {
                    in_ms + clip_duration
                        <= asset
                            .get("durationMs")
                            .and_then(Value::as_f64)
                            .unwrap_or_default()
                            + 100.0
                })
                .unwrap_or(false);
            if !within {
                issues.push("视频裁剪范围超出源素材时长".to_string());
            }
        }
    }
    super::unique_strings(issues)
}

/// `addVideo(spec, asset, atMs)`：在空白处追加片段（先校验空档）。
pub fn add_video(
    spec: &Value,
    asset: &Value,
    at_position: Option<f64>,
) -> Result<(Value, Value), EditError> {
    let clips = video_clips(spec);
    let at = match at_position {
        Some(value) => super::round(value),
        None => clips.iter().map(clip_end).fold(0.0f64, f64::max).max(0.0),
    };
    let next = clips.iter().find(|clip| at_ms(clip) >= at);
    let duration = super::round(
        (asset
            .get("durationMs")
            .and_then(Value::as_f64)
            .unwrap_or_default())
        .min(next.map(|next| at_ms(next) - at).unwrap_or(f64::INFINITY)),
    );
    let occupied = clips
        .iter()
        .any(|clip| at >= at_ms(clip) && at < clip_end(clip));
    if occupied || duration < 100.0 {
        return Err(EditError::invalid(
            "此处没有空闲视频时间，请移至片段末尾或先裁短片段",
        ));
    }
    let clip = json!({
        "id": crate::logic::store::contracts::new_uuid(),
        "assetId": asset.get("id").cloned().unwrap_or(Value::Null),
        "atMs": number(at),
        "inMs": 0,
        "durationMs": number(duration),
    });
    let mut list = clips.clone();
    list.push(clip.clone());
    let result = with_video_clips(spec, &list);
    let issues = video_issues(&result, None);
    if let Some(issue) = issues.first() {
        return Err(EditError::invalid(issue.clone()));
    }
    Ok((result, clip))
}

/// `linkAction(spec, actionId, clipId)`：动作与源帧关联（`clipId = None` 表示取消关联）。
pub fn link_action(
    spec: &Value,
    action_id: &str,
    clip_id: Option<&str>,
) -> Result<Value, EditError> {
    let Some(action) = actions(spec)
        .iter()
        .find(|action| action.get("id").and_then(Value::as_str) == Some(action_id))
        .cloned()
    else {
        return Err(EditError::invalid("动作不存在"));
    };
    if track_locked(spec, track_id(&action)) {
        return Err(EditError::invalid("请先解锁动作所在轨道"));
    }
    let mut links = spec
        .get("actionLinks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    links.retain(|link| link.get("actionId").and_then(Value::as_str) != Some(action_id));
    if let Some(clip_id) = clip_id {
        let clips = video_clips(spec);
        // TS 在找不到片段时按“取消关联”处理（不报错），这里保持一致。
        if let Some(clip) = clips
            .iter()
            .find(|clip| clip.get("id").and_then(Value::as_str) == Some(clip_id))
        {
            let at = at_ms(&action);
            if at < at_ms(clip) || at >= clip_end(clip) {
                return Err(EditError::invalid(
                    "动作开始时间不在这段视频内，请先移动动作再关联",
                ));
            }
            links.push(json!({
                "actionId": action_id,
                "clipId": clip_id,
                "sourceMs": number(clip_in(clip) + at - at_ms(clip)),
            }));
        }
    }
    let mut next = spec.clone();
    let object = super::object_mut(&mut next);
    object.insert("videoClips".into(), Value::Array(video_clips(spec)));
    object.insert("actionLinks".into(), Value::Array(links));
    Ok(next)
}

/// `linkNewAction(spec, actionId)`：新动作落在某段视频内时自动关联源帧。
pub fn link_new_action(spec: &Value, action_id: &str) -> Result<Value, EditError> {
    let Some(action) = actions(spec)
        .iter()
        .find(|action| action.get("id").and_then(Value::as_str) == Some(action_id))
        .cloned()
    else {
        return Ok(spec.clone());
    };
    let kind = super::kind(&action);
    if kind == "show-desktop" || kind == "restore-windows" {
        return Ok(spec.clone());
    }
    let at = at_ms(&action);
    let clip = video_clips(spec)
        .into_iter()
        .find(|clip| at >= at_ms(clip) && at < clip_end(clip));
    match clip {
        Some(clip) => link_action(spec, action_id, clip.get("id").and_then(Value::as_str)),
        None => Ok(spec.clone()),
    }
}

/// `commitVideoEdit(before, next, assets, desktop)`：原子提交一次视频编辑。
pub fn commit_video_edit(
    before: &Value,
    next: &Value,
    assets: Option<&[Value]>,
    desktop: Option<&DesktopLayout>,
) -> Result<Value, EditError> {
    let clips = video_clips(next);
    let next_actions = actions(next);
    let mut links = next
        .get("actionLinks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    links.retain(|link| {
        let action_id = link.get("actionId").and_then(Value::as_str);
        next_actions
            .iter()
            .any(|action| action.get("id").and_then(Value::as_str) == action_id)
    });
    let mut actions = Vec::with_capacity(next_actions.len());
    for action in next_actions {
        let action_id = action.get("id").and_then(Value::as_str).unwrap_or_default();
        let Some(link) = links
            .iter()
            .find(|link| link.get("actionId").and_then(Value::as_str) == Some(action_id))
        else {
            actions.push(action);
            continue;
        };
        let clip = clips.iter().find(|clip| {
            clip.get("id").and_then(Value::as_str) == link.get("clipId").and_then(Value::as_str)
        });
        let source = link
            .get("sourceMs")
            .and_then(Value::as_f64)
            .unwrap_or_default();
        let Some(clip) = clip else {
            return Err(EditError::invalid(
                "裁剪会移除关联动作的画面，请先移动动作或改为整场时间",
            ));
        };
        if source < clip_in(clip)
            || source
                >= clip_in(clip)
                    + clip
                        .get("durationMs")
                        .and_then(Value::as_f64)
                        .unwrap_or_default()
        {
            return Err(EditError::invalid(
                "裁剪会移除关联动作的画面，请先移动动作或改为整场时间",
            ));
        }
        let mut action = action.clone();
        let object = super::object_mut(&mut action);
        object.insert("atMs".into(), number(at_ms(clip) + source - clip_in(clip)));
        actions.push(action);
    }
    // 锁定轨道：任何关联动作被移动（或删除）都拒绝。
    for action in actions_before(before) {
        let action_id = action.get("id").and_then(Value::as_str);
        let after = actions
            .iter()
            .find(|candidate| candidate.get("id").and_then(Value::as_str) == action_id);
        let unchanged = after
            .map(|after| at_ms(after) == at_ms(&action))
            .unwrap_or(false);
        if !unchanged && track_locked(before, track_id(&action)) {
            return Err(EditError::invalid(
                "此修改会影响锁定轨道中的关联动作，请先解锁",
            ));
        }
    }
    let mut result = next.clone();
    let object = super::object_mut(&mut result);
    object.insert("actions".into(), Value::Array(actions.clone()));
    object.insert("actionLinks".into(), Value::Array(links.clone()));
    let result = with_video_clips(&result, &clips);
    let result = fit_content(&result, desktop)?;

    let prior = super::unique_strings(
        mouse_sequence_issues(&actions_before(before), duration(before))
            .into_iter()
            .chain(super::action::window_timeline_issues(&actions_before(
                before,
            ))),
    );
    let result_duration = duration(&result);
    let mut errors = video_issues(&result, assets);
    errors.extend(
        mouse_sequence_issues(&actions, result_duration)
            .into_iter()
            .filter(|issue| !prior.contains(issue)),
    );
    errors.extend(
        super::action::window_timeline_issues(&actions)
            .into_iter()
            .filter(|issue| !prior.contains(issue)),
    );
    // 同轨重叠：只有“本次编辑新引入”的重叠才报错。
    for (left_index, left) in actions.iter().enumerate() {
        for right in actions.iter().skip(left_index + 1) {
            let left_id = left.get("id").and_then(Value::as_str).unwrap_or_default();
            let right_id = right.get("id").and_then(Value::as_str).unwrap_or_default();
            let same_track = track_id(left).is_some() && track_id(left) == track_id(right);
            if left_id >= right_id || !same_track {
                continue;
            }
            if !super::timeline::overlaps(left, right, desktop) {
                continue;
            }
            let old_left = find_action(before, left_id);
            let old_right = find_action(before, right_id);
            let old_overlaps = old_left
                .zip(old_right)
                .map(|(left, right)| super::timeline::overlaps(&left, &right, desktop))
                .unwrap_or(false);
            if !old_overlaps {
                errors.push("关联动作移动后发生同轨重叠，请先调整动作轨道".to_string());
            }
        }
    }
    if let Some(issue) = errors.first() {
        return Err(EditError::invalid(issue.clone()));
    }
    validate_draft(&result)?;
    Ok(result)
}

/// 删除片段的结果（`{spec, seekMs, selectedId}`）。
pub struct DeleteClipResult {
    /// 新草稿。
    pub spec: Value,
    /// 建议跳转的时间（毫秒）。
    pub seek_ms: f64,
    /// 建议选中的片段 id。
    pub selected_id: Option<String>,
}

/// `deleteVideoClip(spec, id, leaveGap, assets, desktop)`。
pub fn delete_video_clip(
    spec: &Value,
    id: &str,
    leave_gap: bool,
    assets: Option<&[Value]>,
    desktop: Option<&DesktopLayout>,
) -> Result<DeleteClipResult, EditError> {
    let clips = video_clips(spec);
    let Some(clip) = clips
        .iter()
        .find(|clip| clip.get("id").and_then(Value::as_str) == Some(id))
        .cloned()
    else {
        return Err(EditError::invalid("视频片段不存在"));
    };
    let linked = spec
        .get("actionLinks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|link| link.get("clipId").and_then(Value::as_str) == Some(id))
        .filter_map(|link| {
            link.get("actionId")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect::<Vec<_>>();
    let join = video_editing(spec).auto_join && !leave_gap;
    let remaining = clips
        .iter()
        .filter(|candidate| candidate.get("id").and_then(Value::as_str) != Some(id))
        .map(|candidate| {
            if join && at_ms(candidate) >= clip_end(&clip) {
                let mut shifted = candidate.clone();
                super::object_mut(&mut shifted).insert(
                    "atMs".into(),
                    number(
                        at_ms(candidate)
                            - clip
                                .get("durationMs")
                                .and_then(Value::as_f64)
                                .unwrap_or_default(),
                    ),
                );
                shifted
            } else {
                candidate.clone()
            }
        })
        .collect::<Vec<_>>();
    let mut next = spec.clone();
    let object = super::object_mut(&mut next);
    object.insert("videoClips".into(), Value::Array(remaining));
    object.insert(
        "actions".into(),
        Value::Array(
            actions(spec)
                .into_iter()
                .filter(|action| {
                    !linked
                        .iter()
                        .any(|id| action.get("id").and_then(Value::as_str) == Some(id))
                })
                .collect(),
        ),
    );
    let links = spec
        .get("actionLinks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|link| link.get("clipId").and_then(Value::as_str) != Some(id))
        .collect::<Vec<_>>();
    object.insert("actionLinks".into(), Value::Array(links));
    if leave_gap {
        let mut editing = video_editing(spec);
        editing.tail_ms = (duration(spec) - content_end(&next, desktop))
            .max(0.0)
            .round() as i64;
        super::object_mut(&mut next).insert("videoEditing".into(), editing.to_json());
    }
    let next = commit_video_edit(spec, &next, assets, desktop)?;
    let clips = video_clips(&next);
    let following = clips
        .iter()
        .find(|candidate| at_ms(candidate) >= at_ms(&clip));
    let last = clips.last();
    let seek_ms = following.map(at_ms).unwrap_or_else(|| {
        last.map(|last| at_ms(last).max(clip_end(last) - 40.0))
            .unwrap_or(0.0)
    });
    let selected_id = following
        .or(last)
        .and_then(|clip| clip.get("id").and_then(Value::as_str).map(str::to_string));
    Ok(DeleteClipResult {
        spec: next,
        seek_ms,
        selected_id,
    })
}

/// `reposition(spec, order)`：按旧片段间的空隙重新排布（内部使用）。
fn reposition(spec: &Value, order: &[Value]) -> Vec<Value> {
    let old = video_clips(spec);
    let mut at = old.first().map(at_ms).unwrap_or(0.0);
    let mut result = Vec::with_capacity(order.len());
    for (index, clip) in order.iter().enumerate() {
        if index > 0 {
            at +=
                (at_ms(&old[index]) - at_ms(&old[index - 1]) - clip_end(&old[index - 1])).max(0.0);
        }
        let mut placed = clip.clone();
        super::object_mut(&mut placed).insert("atMs".into(), number(at));
        at += clip
            .get("durationMs")
            .and_then(Value::as_f64)
            .unwrap_or_default();
        result.push(placed);
    }
    result
}

/// `reorderVideoClip(spec, id, index, assets, desktop)`。
pub fn reorder_video_clip(
    spec: &Value,
    id: &str,
    index: usize,
    assets: Option<&[Value]>,
    desktop: Option<&DesktopLayout>,
) -> Result<Value, EditError> {
    let mut clips = video_clips(spec);
    let Some(current) = clips
        .iter()
        .position(|clip| clip.get("id").and_then(Value::as_str) == Some(id))
    else {
        return Ok(spec.clone());
    };
    let clip = clips.remove(current);
    let index = index.min(clips.len());
    clips.insert(index, clip);
    let mut next = spec.clone();
    super::object_mut(&mut next)
        .insert("videoClips".into(), Value::Array(reposition(spec, &clips)));
    commit_video_edit(spec, &next, assets, desktop)
}

/// 片段补丁（`Partial<VideoClip>`；`None` 表示不修改）。
#[derive(Debug, Clone, Copy, Default)]
pub struct ClipPatch {
    /// `atMs`。
    pub at_ms: Option<f64>,
    /// `inMs`。
    pub in_ms: Option<f64>,
    /// `durationMs`。
    pub duration_ms: Option<f64>,
}

/// `changeVideoClip(spec, id, patch, assets, desktop)`。
pub fn change_video_clip(
    spec: &Value,
    id: &str,
    patch: ClipPatch,
    assets: Option<&[Value]>,
    desktop: Option<&DesktopLayout>,
) -> Result<Value, EditError> {
    let clips = video_clips(spec);
    let Some(clip) = clips
        .iter()
        .find(|clip| clip.get("id").and_then(Value::as_str) == Some(id))
        .cloned()
    else {
        return Err(EditError::invalid("视频片段不存在"));
    };
    let settings = video_editing(spec);
    if settings.auto_join
        && patch.at_ms.is_some()
        && patch.in_ms.is_none()
        && patch.duration_ms.is_none()
    {
        let target = patch.at_ms.unwrap_or_default();
        let index = clips
            .iter()
            .filter(|candidate| candidate.get("id").and_then(Value::as_str) != Some(id))
            .filter(|candidate| {
                target
                    >= at_ms(candidate)
                        + candidate
                            .get("durationMs")
                            .and_then(Value::as_f64)
                            .unwrap_or_default()
                            / 2.0
            })
            .count();
        return reorder_video_clip(spec, id, index, assets, desktop);
    }
    let mut changed = clip.clone();
    let object = super::object_mut(&mut changed);
    if let Some(at) = patch.at_ms {
        object.insert("atMs".into(), number(at));
    }
    if let Some(in_ms) = patch.in_ms {
        object.insert("inMs".into(), number(in_ms));
    }
    if let Some(duration) = patch.duration_ms {
        object.insert("durationMs".into(), number(duration));
    }
    if settings.auto_join && patch.in_ms.is_some() && patch.at_ms.is_some() {
        object.insert("atMs".into(), number(at_ms(&clip)));
    }
    let delta = at_ms(&changed)
        + changed
            .get("durationMs")
            .and_then(Value::as_f64)
            .unwrap_or_default()
        - at_ms(&clip)
        - clip
            .get("durationMs")
            .and_then(Value::as_f64)
            .unwrap_or_default();
    let next_clips = clips
        .iter()
        .map(|candidate| {
            if candidate.get("id").and_then(Value::as_str) == Some(id) {
                changed.clone()
            } else if settings.auto_join && at_ms(candidate) >= clip_end(&clip) {
                let mut shifted = candidate.clone();
                super::object_mut(&mut shifted)
                    .insert("atMs".into(), number(at_ms(candidate) + delta));
                shifted
            } else {
                candidate.clone()
            }
        })
        .collect::<Vec<_>>();
    let mut next = spec.clone();
    super::object_mut(&mut next).insert("videoClips".into(), Value::Array(next_clips));
    commit_video_edit(spec, &next, assets, desktop)
}

/// 插入片段的结果（`{clip, spec}`）。
pub struct InsertClipResult {
    /// 新片段。
    pub clip: Value,
    /// 新草稿。
    pub spec: Value,
}

/// `insertVideoClip(spec, asset, atMs, assets, desktop)`。
pub fn insert_video_clip(
    spec: &Value,
    asset: &Value,
    at_position: Option<f64>,
    assets: Option<&[Value]>,
    desktop: Option<&DesktopLayout>,
) -> Result<InsertClipResult, EditError> {
    let clips = video_clips(spec);
    let auto_join = video_editing(spec).auto_join;
    if clips.len() >= 32 {
        return Err(EditError::invalid("每场演出最多32个视频片段"));
    }
    let mut at = match at_position {
        Some(value) => super::round(value),
        None => video_end(spec),
    };
    let mut index = clips.len();
    if auto_join && at_position.is_some() {
        index = clips
            .iter()
            .filter(|candidate| {
                at >= at_ms(candidate)
                    + candidate
                        .get("durationMs")
                        .and_then(Value::as_f64)
                        .unwrap_or_default()
                        / 2.0
            })
            .count();
        at = if index < clips.len() {
            at_ms(&clips[index])
        } else {
            video_end(spec)
        };
    }
    let next = clips.iter().find(|clip| at_ms(clip) >= at);
    let room = if auto_join {
        f64::INFINITY
    } else {
        next.map(|next| at_ms(next) - at).unwrap_or(f64::INFINITY)
    };
    let duration = super::round(
        asset
            .get("durationMs")
            .and_then(Value::as_f64)
            .unwrap_or_default()
            .min(room),
    );
    if duration < 100.0 {
        return Err(EditError::invalid(
            "此处的空隙不足0.1秒，请调整位置或开启自动衔接",
        ));
    }
    let clip = json!({
        "id": crate::logic::store::contracts::new_uuid(),
        "assetId": asset.get("id").cloned().unwrap_or(Value::Null),
        "atMs": number(at),
        "inMs": 0,
        "durationMs": number(duration),
    });
    let mut list = clips
        .iter()
        .enumerate()
        .map(|(position, candidate)| {
            if auto_join && position >= index {
                let mut shifted = candidate.clone();
                super::object_mut(&mut shifted)
                    .insert("atMs".into(), number(at_ms(candidate) + duration));
                shifted
            } else {
                candidate.clone()
            }
        })
        .collect::<Vec<_>>();
    list.push(clip.clone());
    let mut next = spec.clone();
    super::object_mut(&mut next).insert("videoClips".into(), Value::Array(list));
    Ok(InsertClipResult {
        clip,
        spec: commit_video_edit(spec, &next, assets, desktop)?,
    })
}

/// 切分片段的结果（`{clip: 右半段, spec}`）。
pub struct SplitClipResult {
    /// 右半段（新片段）。
    pub clip: Value,
    /// 新草稿。
    pub spec: Value,
}

/// `splitVideoClip(spec, id, atMs, assets, desktop)`。
pub fn split_video_clip(
    spec: &Value,
    id: &str,
    at_position: f64,
    assets: Option<&[Value]>,
    desktop: Option<&DesktopLayout>,
) -> Result<SplitClipResult, EditError> {
    let clips = video_clips(spec);
    let Some(clip) = clips
        .iter()
        .find(|clip| clip.get("id").and_then(Value::as_str) == Some(id))
        .cloned()
    else {
        return Err(EditError::invalid("请先选择视频"));
    };
    let offset = super::round(at_position - at_ms(&clip));
    let clip_duration = clip
        .get("durationMs")
        .and_then(Value::as_f64)
        .unwrap_or_default();
    if offset < 100.0 || offset > clip_duration - 100.0 || clips.len() >= 32 {
        return Err(EditError::invalid(
            "请在片段内部进行分割，每段至少0.1秒，最多32段",
        ));
    }
    let mut right = clip.clone();
    let object = super::object_mut(&mut right);
    object.insert(
        "id".into(),
        Value::from(crate::logic::store::contracts::new_uuid()),
    );
    object.insert("atMs".into(), number(at_ms(&clip) + offset));
    object.insert("inMs".into(), number(clip_in(&clip) + offset));
    object.insert("durationMs".into(), number(clip_duration - offset));
    let mut left = clip.clone();
    super::object_mut(&mut left).insert("durationMs".into(), number(offset));
    let next_clips = clips
        .iter()
        .flat_map(|candidate| {
            if candidate.get("id").and_then(Value::as_str) == Some(id) {
                vec![left.clone(), right.clone()]
            } else {
                vec![candidate.clone()]
            }
        })
        .collect::<Vec<_>>();
    let right_in = clip_in(&right);
    let right_id = clip_id(&right).to_string();
    let links = spec
        .get("actionLinks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|link| {
            if link.get("clipId").and_then(Value::as_str) == Some(id)
                && link
                    .get("sourceMs")
                    .and_then(Value::as_f64)
                    .unwrap_or_default()
                    >= right_in
            {
                let mut moved = link;
                super::object_mut(&mut moved)
                    .insert("clipId".into(), Value::from(right_id.clone()));
                moved
            } else {
                link
            }
        })
        .collect::<Vec<_>>();
    let mut next = spec.clone();
    let object = super::object_mut(&mut next);
    object.insert("videoClips".into(), Value::Array(next_clips));
    object.insert("actionLinks".into(), Value::Array(links));
    Ok(SplitClipResult {
        clip: right,
        spec: commit_video_edit(spec, &next, assets, desktop)?,
    })
}

/// `replaceVideoClip(spec, id, asset, assets, desktop)`：只替换选中片段的源素材。
pub fn replace_video_clip(
    spec: &Value,
    id: &str,
    asset: &Value,
    assets: Option<&[Value]>,
    desktop: Option<&DesktopLayout>,
) -> Result<Value, EditError> {
    let clips = video_clips(spec);
    let Some(clip) = clips
        .iter()
        .find(|clip| clip.get("id").and_then(Value::as_str) == Some(id))
        .cloned()
    else {
        return Err(EditError::invalid("请先选择片段"));
    };
    let available = asset
        .get("durationMs")
        .and_then(Value::as_f64)
        .unwrap_or_default();
    let clip_duration = clip
        .get("durationMs")
        .and_then(Value::as_f64)
        .unwrap_or_default();
    if available < clip_duration {
        return Err(EditError::invalid("新视频短于当前片段，请先裁短片段再替换"));
    }
    let next_clips = clips
        .iter()
        .map(|candidate| {
            if candidate.get("id").and_then(Value::as_str) == Some(id) {
                let mut replaced = candidate.clone();
                let object = super::object_mut(&mut replaced);
                object.insert(
                    "assetId".into(),
                    asset.get("id").cloned().unwrap_or(Value::Null),
                );
                object.insert("inMs".into(), Value::from(0));
                replaced
            } else {
                candidate.clone()
            }
        })
        .collect::<Vec<_>>();
    let in_ms = clip_in(&clip);
    let links = spec
        .get("actionLinks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|link| {
            if link.get("clipId").and_then(Value::as_str) == Some(id) {
                let mut moved = link;
                let source = super::object_mut(&mut moved)
                    .get("sourceMs")
                    .and_then(Value::as_f64)
                    .unwrap_or_default();
                super::object_mut(&mut moved).insert("sourceMs".into(), number(source - in_ms));
                moved
            } else {
                link
            }
        })
        .collect::<Vec<_>>();
    let mut next = spec.clone();
    let object = super::object_mut(&mut next);
    object.insert("videoClips".into(), Value::Array(next_clips));
    object.insert("actionLinks".into(), Value::Array(links));
    commit_video_edit(spec, &next, assets, desktop)
}

fn actions_before(spec: &Value) -> Vec<Value> {
    actions(spec)
}

fn duration(spec: &Value) -> f64 {
    spec.get("durationMs")
        .and_then(Value::as_f64)
        .unwrap_or_default()
}

fn find_action(spec: &Value, id: &str) -> Option<Value> {
    actions(spec)
        .into_iter()
        .find(|action| action.get("id").and_then(Value::as_str) == Some(id))
}
