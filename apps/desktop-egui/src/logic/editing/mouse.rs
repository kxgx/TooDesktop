//! 鼠标动作编辑（`packages/events/mouse-editing.ts` + `mouse.ts` 的编辑部分）。
//!
//! 鼠标动作以“按键状态序列”保存（`buttons` 位：1 左、2 右、3 组合），不是点击列表，
//! 因此同一毫秒的按下/松开顺序可以完整重建。这里负责：工具模板、动作命名、
//! 锚点移动/插点、整体调速、拖拽起始判定与契约时序检查。

use serde_json::{json, Map, Value};

use super::layout::DesktopLayout;
use super::{number, track_id, EditError};

/// 鼠标工具（`mouseTools`；顺序与前端一致）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseTool {
    /// 移动鼠标。
    Move,
    /// 左键单击。
    Left,
    /// 右键单击。
    Right,
    /// 左键双击。
    Double,
    /// 框选拖动。
    Drag,
    /// 左右键组合。
    Chord,
}

impl MouseTool {
    /// 全部工具（前端下拉顺序）。
    pub const ALL: [MouseTool; 6] = [
        MouseTool::Move,
        MouseTool::Left,
        MouseTool::Right,
        MouseTool::Double,
        MouseTool::Drag,
        MouseTool::Chord,
    ];

    /// 工具 id（`MouseTool`）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::Left => "left",
            Self::Right => "right",
            Self::Double => "double",
            Self::Drag => "drag",
            Self::Chord => "chord",
        }
    }

    /// 中文名（`mouseTools[].name`）。
    pub fn name(self) -> &'static str {
        match self {
            Self::Move => "移动鼠标",
            Self::Left => "左键点击",
            Self::Right => "右键点击",
            Self::Double => "左键双击",
            Self::Drag => "框选拖动",
            Self::Chord => "组合按键",
        }
    }

    /// 解析工具 id。
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "move" => Self::Move,
            "left" => Self::Left,
            "right" => Self::Right,
            "double" => Self::Double,
            "drag" => Self::Drag,
            "chord" => Self::Chord,
            _ => return None,
        })
    }

    /// 是否为单击类工具（时长上限 400 ms，否则 1000 ms）。
    fn is_click(self) -> bool {
        matches!(self, Self::Left | Self::Right | Self::Double)
    }
}

/// 单个鼠标采样点。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// 相对片段起点的毫秒。
    pub ms: f64,
    /// 归一化 x。
    pub x: f64,
    /// 归一化 y。
    pub y: f64,
    /// 按键状态（0..3）。
    pub buttons: u8,
}

impl Point {
    /// 写成 JSON（`{ms,x,y,buttons}`）。
    pub fn to_json(self) -> Value {
        json!({
            "ms": number(self.ms),
            "x": number(self.x),
            "y": number(self.y),
            "buttons": self.buttons,
        })
    }

    /// 从 JSON 读取（缺失字段按 0）。
    pub fn from_json(value: &Value) -> Self {
        Self {
            ms: value.get("ms").and_then(Value::as_f64).unwrap_or_default(),
            x: value.get("x").and_then(Value::as_f64).unwrap_or_default(),
            y: value.get("y").and_then(Value::as_f64).unwrap_or_default(),
            buttons: value
                .get("buttons")
                .and_then(Value::as_u64)
                .unwrap_or_default()
                .min(3) as u8,
        }
    }
}

/// 解析动作的鼠标点（非数组 → 空）。
pub fn points(action: &Value) -> Vec<Point> {
    action
        .get("points")
        .and_then(Value::as_array)
        .map(|points| points.iter().map(Point::from_json).collect())
        .unwrap_or_default()
}

/// 把鼠标点写回动作 JSON 的 `points` 字段。
pub fn set_points(action: &mut Value, next: &[Point]) {
    super::object_mut(action).insert(
        "points".into(),
        Value::Array(next.iter().map(|point| point.to_json()).collect()),
    );
}

/// `createMouseTool(tool, atMs, availableMs, desktop)`：按工具模板生成鼠标动作。
///
/// `availableMs` 是播放头到下一个鼠标片段/片尾的空隙；不足 200 ms 时与 TS 一样拒绝。
pub fn create_mouse_tool(
    tool: MouseTool,
    at_ms: f64,
    available_ms: f64,
    desktop: &DesktopLayout,
) -> Result<Value, EditError> {
    let duration_ms = available_ms.min(if tool.is_click() { 400.0 } else { 1000.0 });
    if duration_ms < 200.0 {
        return Err(EditError::invalid("此处没有足够时间放置鼠标动作。"));
    }
    let bounds = desktop.bounds;
    let work_area = desktop.work_area();
    // 与 TS 逐项一致：`(w.x - b.x + w.width * .6) / b.width`。
    let start = (
        ((work_area.x - bounds.x) as f64 + work_area.width_f() * 0.6) / bounds.width_f(),
        ((work_area.y - bounds.y) as f64 + work_area.height_f() * 0.3) / bounds.height_f(),
    );
    let end = (
        ((work_area.x - bounds.x) as f64 + work_area.width_f() * 0.8) / bounds.width_f(),
        ((work_area.y - bounds.y) as f64 + work_area.height_f() * 0.6) / bounds.height_f(),
    );
    let point = |fraction: f64, buttons: u8, position: (f64, f64)| Point {
        ms: super::round(fraction * duration_ms),
        x: position.0,
        y: position.1,
        buttons,
    };
    let points = match tool {
        MouseTool::Move => vec![point(0.0, 0, start), point(1.0, 0, end)],
        MouseTool::Left | MouseTool::Right => {
            let bit = if tool == MouseTool::Left { 1 } else { 2 };
            vec![
                point(0.0, 0, start),
                point(0.2, bit, start),
                point(0.5, 0, start),
                point(1.0, 0, start),
            ]
        }
        MouseTool::Double => vec![
            point(0.0, 0, start),
            point(0.15, 1, start),
            point(0.3, 0, start),
            point(0.5, 1, start),
            point(0.65, 0, start),
            point(1.0, 0, start),
        ],
        MouseTool::Drag => vec![
            point(0.0, 0, start),
            point(0.1, 1, start),
            point(0.9, 1, end),
            point(0.95, 0, end),
            point(1.0, 0, end),
        ],
        MouseTool::Chord => vec![
            point(0.0, 0, start),
            point(0.1, 1, start),
            point(0.2, 3, start),
            point(0.8, 3, end),
            point(0.85, 2, end),
            point(0.95, 0, end),
            point(1.0, 0, end),
        ],
    };
    let mut action = json!({
        "id": crate::logic::store::contracts::new_uuid(),
        "kind": "mouse-sequence",
        "atMs": number(at_ms),
        "durationMs": number(duration_ms),
    });
    let object = action.as_object_mut().expect("动作对象");
    object.insert(
        "points".into(),
        Value::Array(points.iter().map(|point| point.to_json()).collect()),
    );
    Ok(action)
}

/// `retimeMouse(action, durationMs)`：整体调速（点位按比例缩放）。
pub fn retime_mouse(action: &Value, duration_ms: f64) -> (f64, Vec<Point>) {
    let previous = action
        .get("durationMs")
        .and_then(Value::as_f64)
        .unwrap_or_default();
    let points = points(action)
        .into_iter()
        .map(|point| Point {
            ms: if previous > 0.0 {
                super::round(point.ms * duration_ms / previous)
            } else {
                0.0
            },
            ..point
        })
        .collect();
    (duration_ms, points)
}

/// `mouseActionName(action)`：按按键边沿与拖拽判定给出动作名。
pub fn mouse_action_name(action: &Value) -> &'static str {
    let points = points(action);
    let edges = points
        .iter()
        .enumerate()
        .filter(|(index, point)| *index > 0 && point.buttons != points[index - 1].buttons)
        .map(|(_, point)| point.buttons)
        .collect::<Vec<_>>();
    if edges.contains(&3) {
        return "组合按键";
    }
    if !drag_starts(&points, 2560.0, 1440.0).is_empty() {
        return "框选拖动";
    }
    if edges.is_empty() {
        return "移动鼠标";
    }
    let joined = edges
        .iter()
        .map(|buttons| buttons.to_string())
        .collect::<Vec<_>>()
        .join(",");
    match joined.as_str() {
        "1,0" => "左键点击",
        "2,0" => "右键点击",
        "1,0,1,0" => "左键双击",
        _ => "鼠标操作",
    }
}

/// `moveMouseAnchor(points, index, position)`：移动锚点以及与它同位置的静止按键边沿。
///
/// 单击不能因为改目标就变成拖拽，所以只改与锚点**完全同坐标**的点。
pub fn move_mouse_anchor(points: &[Value], index: usize, x: f64, y: f64) -> Vec<Value> {
    let Some(anchor) = points.get(index).map(Point::from_json) else {
        return points.to_vec();
    };
    points
        .iter()
        .map(|point| {
            let mut point = point.clone();
            let current = Point::from_json(&point);
            if current.x == anchor.x && current.y == anchor.y {
                let object = point.as_object_mut().expect("鼠标点对象");
                object.insert("x".into(), number(x));
                object.insert("y".into(), number(y));
            }
            point
        })
        .collect()
}

/// `insertMousePoint(action, index)`：在 `index` 与 `index+1` 之间插中点（上限 2048）。
pub fn insert_mouse_point(action: &Value, index: usize) -> Vec<Value> {
    let points = action
        .get("points")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(first) = points.get(index).map(Point::from_json) else {
        return points;
    };
    let Some(second) = points.get(index + 1).map(Point::from_json) else {
        return points;
    };
    if points.len() >= 2048 {
        return points;
    }
    let inserted = Point {
        ms: super::round((first.ms + second.ms) / 2.0),
        x: (first.x + second.x) / 2.0,
        y: (first.y + second.y) / 2.0,
        buttons: first.buttons,
    };
    let mut next = points.clone();
    next.insert(index + 1, inserted.to_json());
    next
}

/// `dragStarts(points, width, height)`：从哪几个点开始出现了 ≥4 px 的位移。
pub fn drag_starts(points: &[Point], width: f64, height: f64) -> Vec<usize> {
    let mut starts = Vec::new();
    for index in 1..points.len() {
        for button in [1u8, 2u8] {
            if points[index].buttons & button == 0 || points[index - 1].buttons & button != 0 {
                continue;
            }
            for next in (index + 1)..points.len() {
                let dx = (points[next].x - points[index].x) * width;
                let dy = (points[next].y - points[index].y) * height;
                if dx.hypot(dy) >= 4.0 {
                    starts.push(index);
                    break;
                }
                if points[next].buttons & button == 0 {
                    break;
                }
            }
        }
    }
    starts.sort_unstable();
    starts.dedup();
    starts
}

/// `mouseSequenceIssues(actions, durationMs)`：鼠标时间线约束（去重、保持顺序）。
pub fn mouse_sequence_issues(actions: &[Value], duration_ms: f64) -> Vec<String> {
    let mut clips = actions
        .iter()
        .filter(|action| super::kind(action) == "mouse-sequence")
        .enumerate()
        .collect::<Vec<_>>();
    // `[...clips].sort((a, b) => a.atMs - b.atMs)`：稳定排序。
    clips.sort_by(|(_, left), (_, right)| {
        super::at_ms(left)
            .partial_cmp(&super::at_ms(right))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut issues = Vec::new();
    let mut end = 0.0f64;
    let mut count = 0usize;
    for (_, action) in clips {
        let points = points(action);
        count += points.len();
        let at = super::at_ms(action);
        let duration = action
            .get("durationMs")
            .and_then(Value::as_f64)
            .unwrap_or_default();
        if at < end {
            issues.push("鼠标只有一个，鼠标操作片段不能同时播放。".to_string());
        }
        end = at + duration;
        if end > duration_ms {
            issues.push("鼠标操作超出演出结束时间。".to_string());
        }
        let invalid = points.len() < 2
            || points.first().map(|point| point.ms) != Some(0.0)
            || points.first().map(|point| point.buttons) != Some(0)
            || points.last().map(|point| point.buttons) != Some(0)
            || points
                .last()
                .map(|point| point.ms > duration)
                .unwrap_or(true)
            || points
                .iter()
                .enumerate()
                .any(|(index, point)| index > 0 && point.ms < points[index - 1].ms);
        if invalid {
            issues.push("鼠标录制顺序无效，必须以松开全部按键结束。".to_string());
        }
    }
    if count > 4096 {
        issues.push("鼠标轨迹过长，请减少录制片段。".to_string());
    }
    super::unique_strings(issues)
}

/// 鼠标动作的轨道 id（测试/调用方便捷访问）。
pub fn action_track_id(action: &Value) -> Option<&str> {
    track_id(action)
}

/// 构造一个鼠标动作（测试用；id 可指定）。
pub fn action_with_points(id: &str, at_ms: f64, duration_ms: f64, points: &[Point]) -> Value {
    let mut action = json!({
        "id": id,
        "kind": "mouse-sequence",
        "atMs": number(at_ms),
        "durationMs": number(duration_ms),
    });
    let object: &mut Map<String, Value> = action.as_object_mut().expect("动作对象");
    object.insert(
        "points".into(),
        Value::Array(points.iter().map(|point| point.to_json()).collect()),
    );
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::editing::layout::Rect;

    fn desktop() -> DesktopLayout {
        DesktopLayout {
            bounds: Rect::new(0, 0, 2560, 1440),
            primary: Rect::new(0, 0, 2560, 1440),
            displays: Vec::new(),
            icons_visible: true,
            icons: Vec::new(),
        }
    }

    #[test]
    fn click_tools_are_named_from_button_edges() {
        let left = create_mouse_tool(MouseTool::Left, 500.0, 4000.0, &desktop()).unwrap();
        assert_eq!(mouse_action_name(&left), "左键点击");
        let right = create_mouse_tool(MouseTool::Right, 500.0, 4000.0, &desktop()).unwrap();
        assert_eq!(mouse_action_name(&right), "右键点击");
        let double = create_mouse_tool(MouseTool::Double, 500.0, 4000.0, &desktop()).unwrap();
        assert_eq!(mouse_action_name(&double), "左键双击");
        let drag = create_mouse_tool(MouseTool::Drag, 500.0, 4000.0, &desktop()).unwrap();
        assert_eq!(mouse_action_name(&drag), "框选拖动");
        let chord = create_mouse_tool(MouseTool::Chord, 500.0, 4000.0, &desktop()).unwrap();
        assert_eq!(mouse_action_name(&chord), "组合按键");
        let moved = create_mouse_tool(MouseTool::Move, 500.0, 4000.0, &desktop()).unwrap();
        assert_eq!(mouse_action_name(&moved), "移动鼠标");
    }

    #[test]
    fn available_time_limits_and_rejects() {
        let click = create_mouse_tool(MouseTool::Left, 0.0, 300.0, &desktop()).unwrap();
        assert_eq!(click["durationMs"], json!(300));
        assert_eq!(super::points(&click).last().unwrap().ms, 300.0);
        let drag = create_mouse_tool(MouseTool::Drag, 0.0, 3000.0, &desktop()).unwrap();
        assert_eq!(drag["durationMs"], json!(1000));
        assert!(create_mouse_tool(MouseTool::Left, 0.0, 199.0, &desktop()).is_err());
    }

    #[test]
    fn anchor_move_keeps_stationary_edges_together() {
        let action = action_with_points(
            "id",
            0.0,
            1000.0,
            &[
                Point {
                    ms: 0.0,
                    x: 0.4,
                    y: 0.4,
                    buttons: 0,
                },
                Point {
                    ms: 100.0,
                    x: 0.4,
                    y: 0.4,
                    buttons: 1,
                },
                Point {
                    ms: 500.0,
                    x: 0.6,
                    y: 0.5,
                    buttons: 0,
                },
            ],
        );
        let points = action["points"].as_array().unwrap();
        let moved = move_mouse_anchor(points, 1, 0.5, 0.5);
        assert_eq!(moved[0]["x"], json!(0.5));
        assert_eq!(moved[1]["y"], json!(0.5));
        assert_eq!(moved[2]["x"], json!(0.6));
    }

    #[test]
    fn insert_point_midpoint_and_cap() {
        let action = action_with_points(
            "id",
            0.0,
            1000.0,
            &[
                Point {
                    ms: 0.0,
                    x: 0.2,
                    y: 0.4,
                    buttons: 0,
                },
                Point {
                    ms: 100.0,
                    x: 0.4,
                    y: 0.6,
                    buttons: 1,
                },
            ],
        );
        let points = insert_mouse_point(&action, 0);
        assert_eq!(points.len(), 3);
        assert_eq!(points[1]["ms"], json!(50));
        // 与 JS 一致：`(0.2 + 0.4) / 2` 的浮点结果是 0.30000000000000004。
        assert_eq!(points[1]["x"], json!(0.30000000000000004));
        assert_eq!(points[1]["buttons"], json!(0));
    }

    #[test]
    fn drag_starts_require_four_pixels() {
        let points = vec![
            Point {
                ms: 0.0,
                x: 0.1,
                y: 0.1,
                buttons: 0,
            },
            Point {
                ms: 10.0,
                x: 0.1,
                y: 0.1,
                buttons: 1,
            },
            Point {
                ms: 20.0,
                x: 0.101,
                y: 0.1,
                buttons: 1,
            },
            Point {
                ms: 30.0,
                x: 0.2,
                y: 0.1,
                buttons: 1,
            },
            Point {
                ms: 40.0,
                x: 0.2,
                y: 0.1,
                buttons: 0,
            },
        ];
        assert_eq!(drag_starts(&points, 2560.0, 1440.0), vec![1]);
    }

    #[test]
    fn overlap_and_out_of_bounds_are_reported_once() {
        let action = action_with_points(
            "a",
            500.0,
            1000.0,
            &[
                Point {
                    ms: 0.0,
                    x: 0.5,
                    y: 0.5,
                    buttons: 0,
                },
                Point {
                    ms: 1000.0,
                    x: 0.6,
                    y: 0.5,
                    buttons: 0,
                },
            ],
        );
        let second = action_with_points(
            "b",
            1000.0,
            1000.0,
            &[
                Point {
                    ms: 0.0,
                    x: 0.5,
                    y: 0.5,
                    buttons: 0,
                },
                Point {
                    ms: 1000.0,
                    x: 0.6,
                    y: 0.5,
                    buttons: 0,
                },
            ],
        );
        let issues = mouse_sequence_issues(&[action, second], 7000.0);
        assert_eq!(issues, vec!["鼠标只有一个，鼠标操作片段不能同时播放。"]);
    }
}
