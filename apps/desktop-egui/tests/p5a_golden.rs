//! P5a 编辑纯逻辑的跨语言黄金测试（Rust ↔ TS）。
//!
//! 期望值由 `tools/p5a-event-package.mjs fixtures` 调用**仓库现有 TS 实现**
//! （`packages/events/{editing,mouse-editing,region-editing,coordinates,video,video-editing,timeline,window-preview,animation}.ts`
//! 与编辑器的纯逻辑组合）生成，写入 `tests/fixtures/p5a/editing-golden.json`。
//!
//! 本测试不 spawn 任何子进程：只读 fixture，逐组调用 Rust 实现并归一化比较
//! （新生成的 UUID → `<new>`，对象键无序，数字按数值比较）。

use std::collections::HashSet;

use serde_json::{json, Map, Value};
use too_desktop_egui::logic::editing::action::{self, MotionPreset, StageView, TimelineRow};
use too_desktop_egui::logic::editing::coordinates::{
    desktop_region, region_bounds, repair_builtin_coordinates, resolve_region_action,
};
use too_desktop_egui::logic::editing::layout::DesktopLayout;
use too_desktop_egui::logic::editing::mouse::{self, MouseTool, Point};
use too_desktop_egui::logic::editing::region::{
    initial_region, transform_region, view_region, Region, RegionHandle,
};
use too_desktop_egui::logic::editing::timeline::{
    group_for, normalize_timeline, overlaps, place_action, snap_time,
};
use too_desktop_egui::logic::editing::video::{self, ClipPatch};

fn fixture(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/p5a")
        .join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("读取 fixture {} 失败：{error}", path.display()));
    serde_json::from_str(&text).expect("fixture 需为合法 JSON")
}

fn uuid_like(text: &str) -> bool {
    let bytes = text.as_bytes();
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
            _ => {
                if !byte.is_ascii_hexdigit() {
                    return false;
                }
            }
        }
    }
    true
}

fn collect_uuids(value: &Value, into: &mut HashSet<String>) {
    match value {
        Value::String(text) => {
            if uuid_like(text) {
                into.insert(text.clone());
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_uuids(item, into);
            }
        }
        Value::Object(map) => {
            for item in map.values() {
                collect_uuids(item, into);
            }
        }
        _ => {}
    }
}

fn canonicalize(value: &Value, known: &HashSet<String>) -> Value {
    match value {
        Value::String(text) => {
            if uuid_like(text) && !known.contains(text) {
                Value::from("<new>")
            } else {
                value.clone()
            }
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| canonicalize(item, known)).collect())
        }
        Value::Object(map) => {
            let mut sorted = Map::new();
            let mut keys = map.keys().cloned().collect::<Vec<_>>();
            keys.sort();
            for key in keys {
                sorted.insert(key.clone(), canonicalize(&map[&key], known));
            }
            Value::Object(sorted)
        }
        _ => value.clone(),
    }
}

/// JSON 深度比较：对象键无关、数字按数值（JS 只有一种 number）。
fn json_diff(left: &Value, right: &Value, path: &str) -> Option<String> {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => {
            if left.as_f64() == right.as_f64() {
                None
            } else {
                Some(format!("{path}: {left} != {right}"))
            }
        }
        (Value::Array(left), Value::Array(right)) => {
            if left.len() != right.len() {
                return Some(format!("{path}: 长度 {} != {}", left.len(), right.len()));
            }
            for (index, (left, right)) in left.iter().zip(right.iter()).enumerate() {
                if let Some(diff) = json_diff(left, right, &format!("{path}[{index}]")) {
                    return Some(diff);
                }
            }
            None
        }
        (Value::Object(left), Value::Object(right)) => {
            if left.len() != right.len() {
                return Some(format!(
                    "{path}: 键数量 {} != {}（左侧 {:?}，右侧 {:?}）",
                    left.len(),
                    right.len(),
                    left.keys().collect::<Vec<_>>(),
                    right.keys().collect::<Vec<_>>()
                ));
            }
            for (key, value) in left {
                match right.get(key) {
                    None => return Some(format!("{path}.{key}: 右侧缺少该键")),
                    Some(other) => {
                        if let Some(diff) = json_diff(value, other, &format!("{path}.{key}")) {
                            return Some(diff);
                        }
                    }
                }
            }
            None
        }
        _ => {
            if left == right {
                None
            } else {
                Some(format!("{path}: {left} != {right}"))
            }
        }
    }
}

fn json_equal(left: &Value, right: &Value) -> bool {
    json_diff(left, right, "$").is_none()
}

fn capture(result: Result<Value, String>) -> Value {
    match result {
        Ok(value) => json!({ "ok": true, "value": value }),
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

fn cases(input: &Value) -> Vec<Value> {
    input
        .get("cases")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn desktop_of(case: &Value) -> Option<DesktopLayout> {
    case.get("desktop")
        .filter(|desktop| !desktop.is_null())
        .and_then(|desktop| DesktopLayout::from_json(desktop).ok())
}

fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    value.get(key).unwrap_or(&Value::Null)
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn number(value: &Value, key: &str) -> f64 {
    value.get(key).and_then(Value::as_f64).unwrap_or_default()
}

fn optional_number(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(Value::as_f64)
}

fn array(value: &Value, key: &str) -> Vec<Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn assets_of(case: &Value) -> Option<Vec<Value>> {
    case.get("assets").and_then(Value::as_array).cloned()
}

fn run_case(function: &str, input: &Value) -> Result<Value, String> {
    let cases = cases(input);
    let mut output = Vec::with_capacity(cases.len());
    for case in &cases {
        output.push(run_one(function, case)?);
    }
    Ok(Value::Array(output))
}

fn run_one(function: &str, case: &Value) -> Result<Value, String> {
    Ok(match function {
        "region_bounds" => {
            let desktop = desktop_of(case).ok_or("缺少 desktop")?;
            serde_json::to_value(region_bounds(field(case, "action"), &desktop))
                .map_err(|error| error.to_string())?
        }
        "desktop_region" => {
            let desktop = desktop_of(case).ok_or("缺少 desktop")?;
            desktop_region(field(case, "action"), &desktop)
                .map_err(|error| error.message)?
                .to_json()
        }
        "resolve_region_action" => {
            let desktop = desktop_of(case).ok_or("缺少 desktop")?;
            resolve_region_action(field(case, "action"), &desktop)
        }
        "repair_builtin_coordinates" => repair_builtin_coordinates(field(case, "spec")),
        "view_region" => {
            let bounds: too_desktop_egui::logic::editing::layout::Rect =
                serde_json::from_value(field(case, "bounds").clone())
                    .map_err(|error| error.to_string())?;
            let view: too_desktop_egui::logic::editing::layout::Rect =
                serde_json::from_value(field(case, "view").clone())
                    .map_err(|error| error.to_string())?;
            view_region(bounds, view).to_json()
        }
        "initial_region" => {
            let desktop = desktop_of(case).ok_or("缺少 desktop")?;
            let view: too_desktop_egui::logic::editing::layout::Rect =
                serde_json::from_value(field(case, "view").clone())
                    .map_err(|error| error.to_string())?;
            initial_region(&desktop, view).to_json()
        }
        "transform_region" => {
            let region: Region = serde_json::from_value(field(case, "region").clone())
                .map_err(|error| error.to_string())?;
            let handle = RegionHandle::parse(&text(case, "handle"))
                .ok_or_else(|| format!("未知手柄 {}", text(case, "handle")))?;
            transform_region(
                region,
                handle,
                number(case, "dx"),
                number(case, "dy"),
                number(case, "minWidth"),
                number(case, "minHeight"),
            )
            .to_json()
        }
        "mouse_action_name" => Value::from(mouse::mouse_action_name(field(case, "action"))),
        "move_mouse_anchor" => {
            let points = array(case, "points");
            Value::Array(mouse::move_mouse_anchor(
                &points,
                number(case, "index") as usize,
                number(case, "x"),
                number(case, "y"),
            ))
        }
        "insert_mouse_point" => Value::Array(mouse::insert_mouse_point(
            field(case, "action"),
            number(case, "index") as usize,
        )),
        "retime_mouse" => {
            let (duration, points) =
                mouse::retime_mouse(field(case, "action"), number(case, "durationMs"));
            json!({
                "durationMs": too_desktop_egui::logic::editing::number(duration),
                "points": points.iter().map(|point| point.to_json()).collect::<Vec<_>>(),
            })
        }
        "drag_starts" => {
            let points = array(case, "points")
                .iter()
                .map(Point::from_json)
                .collect::<Vec<_>>();
            Value::Array(
                mouse::drag_starts(&points, number(case, "width"), number(case, "height"))
                    .into_iter()
                    .map(|index| Value::from(index as i64))
                    .collect(),
            )
        }
        "mouse_sequence_issues" => Value::Array(
            mouse::mouse_sequence_issues(&array(case, "actions"), number(case, "durationMs"))
                .into_iter()
                .map(Value::from)
                .collect(),
        ),
        "sorted_actions" => Value::Array(action::sorted_actions(&array(case, "actions"))),
        "selected_icons" => {
            let desktop = desktop_of(case).ok_or("缺少 desktop")?;
            Value::Array(
                action::selected_icons(field(case, "action"), &desktop)
                    .into_iter()
                    .map(|icon| Value::from(icon.id))
                    .collect(),
            )
        }
        "action_span" => too_desktop_egui::logic::editing::number(action::action_span(
            field(case, "action"),
            desktop_of(case).as_ref(),
        )),
        "timeline_rows" => Value::Array(
            action::timeline_rows(&array(case, "actions"), desktop_of(case).as_ref())
                .into_iter()
                .map(|row: TimelineRow| row.to_json())
                .collect(),
        ),
        "starter_actions" => Value::Array(action::starter_actions(
            number(case, "durationMs"),
            desktop_of(case).as_ref(),
        )),
        "fit_new_action" => capture(
            action::fit_new_action(
                &text(case, "kind"),
                number(case, "cursor"),
                number(case, "duration"),
                desktop_of(case).as_ref(),
            )
            .map_err(|error| error.message),
        ),
        "sequence_issues" => Value::Array(
            action::sequence_issues(field(case, "spec"), desktop_of(case).as_ref())
                .into_iter()
                .map(Value::from)
                .collect(),
        ),
        "window_timeline_issues" => Value::Array(
            action::window_timeline_issues(&array(case, "actions"))
                .into_iter()
                .map(Value::from)
                .collect(),
        ),
        "window_preview" => {
            action::window_preview(&array(case, "actions"), number(case, "time")).to_json()
        }
        "overlaps" => Value::Bool(overlaps(
            field(case, "a"),
            field(case, "b"),
            desktop_of(case).as_ref(),
        )),
        "group_for" => Value::from(group_for(field(case, "action"))),
        "place_action" => place_action(
            field(case, "draft"),
            field(case, "action"),
            desktop_of(case).as_ref(),
            case.get("preferred").and_then(Value::as_str),
            case.get("forceNew")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        ),
        "normalize_timeline" => normalize_timeline(field(case, "draft"), desktop_of(case).as_ref()),
        "snap_time" => {
            let edges = case
                .get("edges")
                .and_then(Value::as_array)
                .map(|edges| edges.iter().filter_map(Value::as_f64).collect::<Vec<_>>())
                .unwrap_or_default();
            let snap = snap_time(number(case, "value"), &edges, number(case, "threshold"));
            json!({
                "value": too_desktop_egui::logic::editing::number(snap.value),
                "target": snap.target.map(too_desktop_egui::logic::editing::number).unwrap_or(Value::Null),
            })
        }
        "create_action" => action::create_action(&text(case, "kind"), number(case, "atMs")),
        "create_mouse_tool" => capture({
            let tool = MouseTool::parse(&text(case, "tool"))
                .ok_or_else(|| format!("未知鼠标工具 {}", text(case, "tool")))?;
            let desktop = desktop_of(case).ok_or("缺少 desktop")?;
            mouse::create_mouse_tool(
                tool,
                number(case, "atMs"),
                number(case, "availableMs"),
                &desktop,
            )
            .map_err(|error| error.message)
        }),
        "video_clips" => Value::Array(video::video_clips(field(case, "spec"))),
        "video_asset_ids" => Value::Array(
            video::video_asset_ids(field(case, "spec"))
                .into_iter()
                .map(Value::from)
                .collect(),
        ),
        "video_editing" => video::video_editing(field(case, "spec")).to_json(),
        "video_end" => {
            too_desktop_egui::logic::editing::number(video::video_end(field(case, "spec")))
        }
        "content_end" => too_desktop_egui::logic::editing::number(video::content_end(
            field(case, "spec"),
            desktop_of(case).as_ref(),
        )),
        "fit_content" => capture(
            video::fit_content(field(case, "spec"), desktop_of(case).as_ref())
                .map_err(|error| error.message),
        ),
        "with_video_clips" => video::with_video_clips(field(case, "spec"), &array(case, "clips")),
        "video_at" => match video::video_at(field(case, "spec"), number(case, "ms")) {
            Some(at) => {
                json!({ "clip": at.clip, "sourceMs": too_desktop_egui::logic::editing::number(at.source_ms) })
            }
            None => Value::Null,
        },
        "video_frame_at" => match video::video_frame_at(field(case, "spec"), number(case, "ms")) {
            Some(frame) => json!({
                "clip": frame.clip,
                "sourceMs": too_desktop_egui::logic::editing::number(frame.source_ms),
                "hold": frame.hold,
            }),
            None => Value::Null,
        },
        "video_issues" => Value::Array(
            video::video_issues(field(case, "spec"), assets_of(case).as_deref())
                .into_iter()
                .map(Value::from)
                .collect(),
        ),
        "link_action" => capture(
            video::link_action(
                field(case, "spec"),
                &text(case, "actionId"),
                case.get("clipId").and_then(Value::as_str),
            )
            .map_err(|error| error.message),
        ),
        "link_new_action" => capture(
            video::link_new_action(field(case, "spec"), &text(case, "actionId"))
                .map_err(|error| error.message),
        ),
        "commit_video_edit" => capture(
            video::commit_video_edit(
                field(case, "before"),
                field(case, "next"),
                assets_of(case).as_deref(),
                desktop_of(case).as_ref(),
            )
            .map_err(|error| error.message),
        ),
        "delete_video_clip" => capture((|| {
            let result = video::delete_video_clip(
                field(case, "spec"),
                &text(case, "id"),
                case.get("leaveGap")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                assets_of(case).as_deref(),
                desktop_of(case).as_ref(),
            )
            .map_err(|error| error.message)?;
            Ok(json!({
                "spec": result.spec,
                "seekMs": too_desktop_egui::logic::editing::number(result.seek_ms),
                "selectedId": result.selected_id.map(Value::from).unwrap_or(Value::Null),
            }))
        })()),
        "reorder_video_clip" => capture(
            video::reorder_video_clip(
                field(case, "spec"),
                &text(case, "id"),
                number(case, "index") as usize,
                assets_of(case).as_deref(),
                desktop_of(case).as_ref(),
            )
            .map_err(|error| error.message),
        ),
        "change_video_clip" => capture({
            let patch = field(case, "patch");
            video::change_video_clip(
                field(case, "spec"),
                &text(case, "id"),
                ClipPatch {
                    at_ms: optional_number(patch, "atMs"),
                    in_ms: optional_number(patch, "inMs"),
                    duration_ms: optional_number(patch, "durationMs"),
                },
                assets_of(case).as_deref(),
                desktop_of(case).as_ref(),
            )
            .map_err(|error| error.message)
        }),
        "insert_video_clip" => capture((|| {
            let result = video::insert_video_clip(
                field(case, "spec"),
                field(case, "asset"),
                optional_number(case, "atMs"),
                assets_of(case).as_deref(),
                desktop_of(case).as_ref(),
            )
            .map_err(|error| error.message)?;
            Ok(json!({ "clip": result.clip, "spec": result.spec }))
        })()),
        "split_video_clip" => capture((|| {
            let result = video::split_video_clip(
                field(case, "spec"),
                &text(case, "id"),
                number(case, "atMs"),
                assets_of(case).as_deref(),
                desktop_of(case).as_ref(),
            )
            .map_err(|error| error.message)?;
            Ok(json!({ "clip": result.clip, "spec": result.spec }))
        })()),
        "replace_video_clip" => capture(
            video::replace_video_clip(
                field(case, "spec"),
                &text(case, "id"),
                field(case, "asset"),
                assets_of(case).as_deref(),
                desktop_of(case).as_ref(),
            )
            .map_err(|error| error.message),
        ),
        "add_video" => capture((|| {
            let (spec, clip) = video::add_video(
                field(case, "spec"),
                field(case, "asset"),
                optional_number(case, "atMs"),
            )
            .map_err(|error| error.message)?;
            Ok(json!({ "spec": spec, "clip": clip }))
        })()),
        "update_spec" => capture(
            action::update_spec(
                field(case, "spec"),
                field(case, "patch"),
                desktop_of(case).as_ref(),
            )
            .map_err(|error| error.message),
        ),
        "action_update" => capture(
            action::action_update(
                field(case, "spec"),
                &text(case, "id"),
                field(case, "patch"),
                desktop_of(case).as_ref(),
            )
            .map_err(|error| error.message),
        ),
        "delete_action" => capture(
            action::delete_action(
                field(case, "spec"),
                &text(case, "id"),
                desktop_of(case).as_ref(),
            )
            .map_err(|error| error.message),
        ),
        "duplicate_action" => capture(
            action::duplicate_action(
                field(case, "spec"),
                &text(case, "id"),
                desktop_of(case).as_ref(),
            )
            .map_err(|error| error.message),
        ),
        "add_action" => capture((|| {
            let stage = match text(case, "stage").as_str() {
                "all" => StageView::All,
                _ => StageView::Primary,
            };
            let result = action::add_action(
                field(case, "spec"),
                &text(case, "kind"),
                number(case, "at"),
                case.get("preset").and_then(Value::as_str),
                case.get("track").and_then(Value::as_str),
                stage,
                desktop_of(case).as_ref(),
            )
            .map_err(|error| error.message)?;
            Ok(json!({ "spec": result.spec, "shortened": result.shortened }))
        })()),
        "apply_motion_preset" => capture({
            let preset = MotionPreset::parse(&text(case, "preset"))
                .ok_or_else(|| format!("未知预设 {}", text(case, "preset")))?;
            action::apply_motion_preset(
                field(case, "spec"),
                &text(case, "id"),
                preset,
                desktop_of(case).as_ref(),
            )
            .map_err(|error| error.message)
        }),
        "update_motion" => capture(
            action::update_motion(
                field(case, "spec"),
                &text(case, "id"),
                field(case, "patch"),
                desktop_of(case).as_ref(),
            )
            .map_err(|error| error.message),
        ),
        other => return Err(format!("golden 中有未实现的函数 {other}")),
    })
}

#[test]
fn ts_editing_golden_matches_rust() {
    let golden = fixture("editing-golden.json");
    let cases = golden
        .get("cases")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(
        cases.len() >= 50,
        "黄金用例太少（{}）；请先运行 tools/p5a-event-package.mjs fixtures",
        cases.len()
    );
    let mut failures = Vec::new();
    for case in &cases {
        let function = case.get("fn").and_then(Value::as_str).unwrap_or_default();
        let input = case.get("input").cloned().unwrap_or(Value::Null);
        let expected = case.get("output").cloned().unwrap_or(Value::Null);
        let mut known = HashSet::new();
        collect_uuids(&input, &mut known);
        let actual = match run_case(function, &input) {
            Ok(value) => canonicalize(&value, &known),
            Err(error) => {
                failures.push(format!("{function}: Rust 执行失败：{error}"));
                continue;
            }
        };
        if !json_equal(&actual, &expected) {
            failures.push(format!(
                "{function}: 与 TS 不一致（{}）\n  期望: {}\n  实际: {}\n",
                json_diff(&expected, &actual, "$").unwrap_or_default(),
                serde_json::to_string(&expected).unwrap_or_default(),
                serde_json::to_string(&actual).unwrap_or_default()
            ));
        }
    }
    if !failures.is_empty() {
        panic!(
            "{} / {} 组黄金用例不一致：\n{}",
            failures.len(),
            cases.len(),
            failures.join("\n")
        );
    }
}
