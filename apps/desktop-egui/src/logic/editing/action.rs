//! 动作/时间线编辑（`packages/events/editing.ts`、`animation.ts` 的编辑子集、
//! `window-preview.ts` 以及 `apps/desktop/renderer/src/editor.tsx` 的纯编辑事务）。
//!
//! 这里的“编辑事务”指编辑器里一次完整的修改（新增/复制/删除/改字段/改运动预设）：
//! 它们只依赖草稿 JSON 与桌面布局，返回新草稿或与 TS 相同的中文错误，不涉及 React、
//! 历史栈或落盘。UI 只需要把返回值写回状态。
//!
//! 图标物理（`animation.ts` 的 `createIconScenePlayer` / `rigid-scene.ts`）属 P5b，
//! 本文件只实现与编辑有关的几何选中（[`selected_icons`]）与时间跨度（[`action_span`]）。

use serde_json::{json, Map, Value};

use super::layout::{DesktopIcon, DesktopLayout};
use super::mouse::{create_mouse_tool, mouse_sequence_issues, MouseTool};
use super::region::{initial_region, view_region, Region};
use super::video::fit_content;
use super::{at_ms, number, track_id, EditError};

// ---------------------------------------------------------------------------
// 文案表（`animation.ts` / `editing.ts`）
// ---------------------------------------------------------------------------

/// 动作类型 → 名称（`actionNames`）。
pub fn action_name(kind: &str) -> &'static str {
    match kind {
        "force-field" => "区域力场",
        "mouse-sequence" => "鼠标操作",
        "show-desktop" => "显示桌面",
        "restore-windows" => "恢复窗口",
        "hide-icons" => "隐藏桌面图标",
        "show-icons" => "显示桌面图标",
        "icons-fall" => "图标掉落",
        "window-open" => "打开此电脑",
        "window-close" => "关闭此电脑",
        "window-move" => "移动 / 缩放窗口",
        "window-minimize" => "最小化此电脑",
        "window-maximize" => "最大化此电脑",
        "window-restore" => "还原此电脑",
        _ => "",
    }
}

/// 动作帮助（`editing.ts:actionHelp`）。
pub fn action_help(kind: &str) -> &'static str {
    match kind {
        "force-field" => "在区域内持续施力；进入范围的图标会受影响，离开或结束后保持惯性。",
        "mouse-sequence" => "按轨迹移动、点击或框选。直接调整目标和关键点，也可以在预览里录制。",
        "window-open" => "打开本次演出专用的此电脑窗口；需要关闭时添加关闭动作。",
        "window-close" => "关闭本次演出的此电脑，不影响原有文件夹。",
        "window-move" => "把此电脑窗口移动并缩放到目标范围，可调整持续时间与缓动。",
        "window-minimize" => "把本次演出的此电脑收进任务栏。",
        "window-maximize" => "把本次演出的此电脑最大化到主屏工作区。",
        "window-restore" => "从最大化或最小化还原到此前的位置和尺寸。",
        "show-desktop" => "收起应用窗口，让桌面上的视频露出来。",
        "restore-windows" => "把收起的应用窗口恢复到演出前的状态。",
        "hide-icons" => "图标立即消失，不包含掉落动画。",
        "show-icons" => "让桌面图标回到原来的位置。",
        "icons-fall" => "让选中的图标按预设获得初始动量，并在重力、阻力和碰撞作用下运动。",
        _ => "",
    }
}

/// 图标动画风格名（`styleNames`）。
pub fn style_name(style: &str) -> &'static str {
    match style {
        "gravity" => "稳定移动",
        "tumble" => "持续翻滚",
        "float" => "左右漂移",
        "bounce" => "增强反弹",
        "dissolve" => "缩散消失",
        _ => "",
    }
}

/// 图标顺序名（`orderNames`）。
pub fn order_name(order: &str) -> &'static str {
    match order {
        "left-to-right" => "从左到右",
        "right-to-left" => "从右到左",
        "top-to-bottom" => "从上到下",
        "bottom-to-top" => "从下到上",
        "random" => "随机顺序",
        "center-out" => "中心向外",
        _ => "",
    }
}

// ---------------------------------------------------------------------------
// 初始动量预设（`animation.ts:motionPresets`）
// ---------------------------------------------------------------------------

/// 运动预设 id（`iconMotionSchema.preset`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionPreset {
    /// 经典掉落（旧作品兼容）。
    Legacy,
    /// 自由落体。
    Drop,
    /// 向外炸开。
    Explode,
    /// 冲击震落。
    Shockwave,
    /// 横风吹散。
    Wind,
    /// 失重漂浮。
    Float,
    /// 自定义物理。
    Custom,
}

impl MotionPreset {
    /// 全部可选预设（前端下拉顺序，不含 `custom`）。
    pub const ORDER: [MotionPreset; 6] = [
        MotionPreset::Legacy,
        MotionPreset::Drop,
        MotionPreset::Explode,
        MotionPreset::Shockwave,
        MotionPreset::Wind,
        MotionPreset::Float,
    ];

    /// 字符串形式。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::Drop => "drop",
            Self::Explode => "explode",
            Self::Shockwave => "shockwave",
            Self::Wind => "wind",
            Self::Float => "float",
            Self::Custom => "custom",
        }
    }

    /// 解析。
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "legacy" => Self::Legacy,
            "drop" => Self::Drop,
            "explode" => Self::Explode,
            "shockwave" => Self::Shockwave,
            "wind" => Self::Wind,
            "float" => Self::Float,
            "custom" => Self::Custom,
            _ => return None,
        })
    }
}

/// 发射方式（`iconMotionSchema.emitter`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Emitter {
    /// 定向。
    Directional,
    /// 从图标群中心放射。
    Radial,
    /// 从中心向左右冲击。
    HorizontalRadial,
}

impl Emitter {
    /// 字符串形式。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Directional => "directional",
            Self::Radial => "radial",
            Self::HorizontalRadial => "horizontal-radial",
        }
    }

    /// 解析。
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "directional" => Self::Directional,
            "radial" => Self::Radial,
            "horizontal-radial" => Self::HorizontalRadial,
            _ => return None,
        })
    }
}

/// 初始动量与物理参数（`IconMotion`）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IconMotion {
    /// 预设名。
    pub preset: MotionPreset,
    /// 发射方式。
    pub emitter: Emitter,
    /// 初速度（按显示器高度归一化）。
    pub speed: f64,
    /// 角度（0° 向右、90° 向下）。
    pub angle_deg: f64,
    /// 确定性随机散布。
    pub spread_deg: f64,
    /// 重力。
    pub gravity: f64,
    /// 线性空气阻力。
    pub drag: f64,
    /// 角速度。
    pub spin: f64,
    /// 碰撞恢复系数。
    pub restitution: f64,
}

impl IconMotion {
    /// 写成 JSON（整数按 `JSON.stringify` 写成整数）。
    pub fn to_json(self) -> Value {
        json!({
            "preset": self.preset.as_str(),
            "emitter": self.emitter.as_str(),
            "speed": number(self.speed),
            "angleDeg": number(self.angle_deg),
            "spreadDeg": number(self.spread_deg),
            "gravity": number(self.gravity),
            "drag": number(self.drag),
            "spin": number(self.spin),
            "restitution": number(self.restitution),
        })
    }

    /// 从 JSON 读取（缺失字段按 0 / legacy 处理）。
    pub fn from_json(value: &Value) -> Self {
        let read = |key: &str| value.get(key).and_then(Value::as_f64).unwrap_or_default();
        Self {
            preset: value
                .get("preset")
                .and_then(Value::as_str)
                .and_then(MotionPreset::parse)
                .unwrap_or(MotionPreset::Legacy),
            emitter: value
                .get("emitter")
                .and_then(Value::as_str)
                .and_then(Emitter::parse)
                .unwrap_or(Emitter::Directional),
            speed: read("speed"),
            angle_deg: read("angleDeg"),
            spread_deg: read("spreadDeg"),
            gravity: read("gravity"),
            drag: read("drag"),
            spin: read("spin"),
            restitution: read("restitution"),
        }
    }
}

/// 预设定义（`motionPresets[preset]`）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionPresetDefinition {
    /// 预设。
    pub preset: MotionPreset,
    /// 展示名。
    pub name: &'static str,
    /// 说明。
    pub description: &'static str,
    /// 默认物理参数。
    pub motion: IconMotion,
}

/// 全部运动预设（与 `motionPresets` 逐项一致）。
pub fn motion_presets() -> [MotionPresetDefinition; 6] {
    [
        MotionPresetDefinition {
            preset: MotionPreset::Legacy,
            name: "经典掉落",
            description: "沿指定方向平滑移出画面",
            motion: IconMotion {
                preset: MotionPreset::Legacy,
                emitter: Emitter::Directional,
                speed: 0.0,
                angle_deg: 90.0,
                spread_deg: 0.0,
                gravity: 1.0,
                drag: 0.0,
                spin: 0.0,
                restitution: 0.2,
            },
        },
        MotionPresetDefinition {
            preset: MotionPreset::Drop,
            name: "自由落体",
            description: "轻微初速，随后受重力加速",
            motion: IconMotion {
                preset: MotionPreset::Drop,
                emitter: Emitter::Directional,
                speed: 0.08,
                angle_deg: 90.0,
                spread_deg: 8.0,
                gravity: 1.65,
                drag: 0.08,
                spin: 0.18,
                restitution: 0.18,
            },
        },
        MotionPresetDefinition {
            preset: MotionPreset::Explode,
            name: "向外炸开",
            description: "从图标群中心向四周抛射",
            motion: IconMotion {
                preset: MotionPreset::Explode,
                emitter: Emitter::Radial,
                speed: 0.65,
                angle_deg: 0.0,
                spread_deg: 60.0,
                gravity: 1.35,
                drag: 0.16,
                spin: 1.4,
                restitution: 0.46,
            },
        },
        MotionPresetDefinition {
            preset: MotionPreset::Shockwave,
            name: "冲击震落",
            description: "向左右迸开，再被重力拉下",
            motion: IconMotion {
                preset: MotionPreset::Shockwave,
                emitter: Emitter::HorizontalRadial,
                speed: 0.85,
                angle_deg: 0.0,
                spread_deg: 34.0,
                gravity: 2.05,
                drag: 0.22,
                spin: 1.05,
                restitution: 0.32,
            },
        },
        MotionPresetDefinition {
            preset: MotionPreset::Wind,
            name: "横风吹散",
            description: "向右抛出并缓慢下沉",
            motion: IconMotion {
                preset: MotionPreset::Wind,
                emitter: Emitter::Directional,
                speed: 0.72,
                angle_deg: 8.0,
                spread_deg: 28.0,
                gravity: 0.48,
                drag: 0.25,
                spin: 0.72,
                restitution: 0.2,
            },
        },
        MotionPresetDefinition {
            preset: MotionPreset::Float,
            name: "失重漂浮",
            description: "低重力下缓慢散开",
            motion: IconMotion {
                preset: MotionPreset::Float,
                emitter: Emitter::Radial,
                speed: 0.38,
                angle_deg: 0.0,
                spread_deg: 60.0,
                gravity: 0.08,
                drag: 0.12,
                spin: 0.28,
                restitution: 0.12,
            },
        },
    ]
}

/// 单个预设（`motionPresets[preset]`；`custom` 不在表里 → `None`）。
pub fn motion_preset(preset: MotionPreset) -> Option<MotionPresetDefinition> {
    motion_presets()
        .into_iter()
        .find(|definition| definition.preset == preset)
}

/// `motionPresetName(motion)`。
pub fn motion_preset_name(motion: &Value) -> &'static str {
    let preset = motion
        .get("preset")
        .and_then(Value::as_str)
        .unwrap_or("custom");
    if preset == "custom" {
        return "自定义物理";
    }
    MotionPreset::parse(preset)
        .and_then(motion_preset)
        .map(|definition| definition.name)
        .unwrap_or("自定义物理")
}

// ---------------------------------------------------------------------------
// 稳定排序 / 随机 / 图标选中 / 时间跨度
// ---------------------------------------------------------------------------

/// `sortedActions(actions)`：按 `atMs` 稳定排序（同一时间保持数组顺序）。
pub fn sorted_actions(actions: &[Value]) -> Vec<Value> {
    let mut indexed = actions.iter().cloned().enumerate().collect::<Vec<_>>();
    indexed.sort_by(|(left_index, left), (right_index, right)| {
        at_ms(left)
            .partial_cmp(&at_ms(right))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(left_index.cmp(right_index))
    });
    indexed.into_iter().map(|(_, action)| action).collect()
}

/// `animation.ts:random(seed, id)`：确定性伪随机（0..1）。
pub fn random(seed: i64, id: &str) -> f64 {
    let mut hash = seed as i32;
    for character in id.chars() {
        let code = character as u32 as i32;
        hash = (hash ^ code).wrapping_mul(16_777_619);
    }
    hash = (hash ^ (((hash as u32) >> 16) as i32)).wrapping_mul(0x85eb_ca6b_u32 as i32);
    hash = (hash ^ (((hash as u32) >> 13) as i32)).wrapping_mul(0xc2b2_ae35_u32 as i32);
    let result = (hash ^ (((hash as u32) >> 16) as i32)) as u32;
    result as f64 / 4_294_967_296.0
}

/// `selectedIcons(action, desktop)`：区域内的图标按顺序策略排序。
pub fn selected_icons(action: &Value, desktop: &DesktopLayout) -> Vec<DesktopIcon> {
    let Ok(region) = super::coordinates::desktop_region(action, desktop) else {
        return Vec::new();
    };
    let width = desktop.bounds.width_f();
    let height = desktop.bounds.height_f();
    let mut icons = desktop
        .icons
        .iter()
        .filter(|icon| {
            let x = icon.center_x() / width;
            let y = icon.center_y() / height;
            x >= region.x
                && x <= region.x + region.width
                && y >= region.y
                && y <= region.y + region.height
        })
        .cloned()
        .collect::<Vec<_>>();
    let order = action
        .get("order")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let seed = action.get("seed").and_then(Value::as_i64).unwrap_or(0);
    let center_x = (region.x + region.width / 2.0) * width;
    let center_y = (region.y + region.height / 2.0) * height;
    let key = |icon: &DesktopIcon| -> f64 {
        match order {
            "left-to-right" => icon.x * height + icon.y,
            "right-to-left" => -icon.x * height + icon.y,
            "top-to-bottom" => icon.y * width + icon.x,
            "bottom-to-top" => -icon.y * width + icon.x,
            "random" => random(seed, &icon.id),
            "center-out" => (icon.center_x() - center_x).hypot(icon.center_y() - center_y),
            _ => 0.0,
        }
    };
    icons.sort_by(|left, right| {
        key(left)
            .partial_cmp(&key(right))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.id.cmp(&right.id))
    });
    icons
}

/// `actionSpan(action, desktop)`：动作在时间线上的可见跨度。
pub fn action_span(action: &Value, desktop: Option<&DesktopLayout>) -> f64 {
    let duration = action
        .get("durationMs")
        .and_then(Value::as_f64)
        .unwrap_or_default();
    match super::kind(action) {
        "force-field" | "window-move" | "mouse-sequence" => duration,
        "icons-fall" => {
            let count = match desktop {
                Some(desktop) => selected_icons(action, desktop).len(),
                None => 1,
            };
            let stagger = action
                .get("staggerMs")
                .and_then(Value::as_f64)
                .unwrap_or_default();
            duration + ((count as f64 - 1.0).max(0.0)) * stagger
        }
        _ => 0.0,
    }
}

// ---------------------------------------------------------------------------
// 创建动作（`createAction` / `fitNewAction` / `starterActions`）
// ---------------------------------------------------------------------------

/// `createAction(kind, atMs)`：按类型给默认字段。
pub fn create_action(kind: &str, at_ms: f64) -> Value {
    let id = crate::logic::store::contracts::new_uuid();
    match kind {
        "force-field" => json!({
            "id": id,
            "atMs": number(at_ms),
            "kind": "force-field",
            "durationMs": 2000,
            "region": Region::full().to_json(),
            "shape": "rectangle",
            "forceType": "directional",
            "strength": 2,
            "angleDeg": 0,
            "center": { "x": 0.5, "y": 0.5 },
            "feather": 0.2,
            "damping": 4,
        }),
        "mouse-sequence" => json!({
            "id": id,
            "atMs": number(at_ms),
            "kind": "mouse-sequence",
            "durationMs": 1000,
            "points": [
                { "ms": 0, "x": 0.5, "y": 0.5, "buttons": 0 },
                { "ms": 1000, "x": 0.7, "y": 0.5, "buttons": 0 },
            ],
        }),
        "window-open" | "window-close" | "window-move" | "window-minimize" | "window-maximize"
        | "window-restore" => json!({
            "id": id,
            "atMs": number(at_ms),
            "kind": kind,
            "target": "this-pc",
            "bounds": { "x": 0.2, "y": 0.15, "width": 0.6, "height": 0.65 },
            "durationMs": 1000,
            "easing": "smooth",
        }),
        "icons-fall" => json!({
            "id": id,
            "atMs": number(at_ms),
            "kind": "icons-fall",
            "region": Region::full().to_json(),
            "durationMs": 900,
            "staggerMs": 70,
            "order": "top-to-bottom",
            "style": "gravity",
            "direction": "down",
            "strength": 1,
            "seed": 42,
            "settleAtBottom": false,
            "motion": motion_preset(MotionPreset::Drop)
                .map(|definition| definition.motion.to_json())
                .unwrap_or(Value::Null),
        }),
        _ => json!({ "id": id, "atMs": number(at_ms), "kind": kind }),
    }
}

/// 需要至少 200 ms 空隙才能放置的动作类型（`fitNewAction`）。
fn needs_room(kind: &str) -> bool {
    matches!(
        kind,
        "force-field" | "icons-fall" | "window-move" | "mouse-sequence"
    )
}

/// 动作所在轨道是否锁定。
fn locked_track(spec: &Value, track: Option<&str>) -> bool {
    let Some(track) = track else {
        return false;
    };
    spec.get("tracks")
        .and_then(Value::as_array)
        .map(|tracks| {
            tracks.iter().any(|candidate| {
                candidate.get("id").and_then(Value::as_str) == Some(track)
                    && candidate
                        .get("locked")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

/// `fitNewAction(kind, cursor, duration, desktop)`：把新动作放进剩余时间窗。
pub fn fit_new_action(
    kind: &str,
    cursor: f64,
    duration: f64,
    desktop: Option<&DesktopLayout>,
) -> Result<Value, EditError> {
    let at_ms = super::round(cursor);
    let remaining = duration - at_ms;
    if at_ms < 0.0 || remaining < if needs_room(kind) { 200.0 } else { 1.0 } {
        return Err(EditError::invalid(
            "此处没有足够时间，请把播放头放在片尾之前。",
        ));
    }
    let mut action = create_action(kind, at_ms);
    if super::kind(&action) == "icons-fall" {
        let icon_count = match desktop {
            Some(desktop) => selected_icons(&action, desktop).len(),
            None => 9,
        };
        let duration_ms = action
            .get("durationMs")
            .and_then(Value::as_f64)
            .unwrap_or_default()
            .min(remaining.max(200.0));
        super::object_mut(&mut action).insert("durationMs".into(), number(duration_ms));
        let stagger = action
            .get("staggerMs")
            .and_then(Value::as_f64)
            .unwrap_or_default()
            .min(((remaining - duration_ms) / (icon_count.max(1) as f64 - 1.0).max(1.0)).floor())
            .max(0.0);
        super::object_mut(&mut action).insert("staggerMs".into(), number(stagger));
    }
    if super::kind(&action) == "mouse-sequence" {
        let duration_ms = action
            .get("durationMs")
            .and_then(Value::as_f64)
            .unwrap_or_default()
            .min(remaining);
        let object = super::object_mut(&mut action);
        object.insert("durationMs".into(), number(duration_ms));
        if let Some(points) = object.get_mut("points").and_then(Value::as_array_mut) {
            if let Some(second) = points.get_mut(1) {
                *second = json!({ "ms": number(duration_ms), "x": 0.7, "y": 0.5, "buttons": 0 });
            }
        }
    }
    if matches!(super::kind(&action), "window-move" | "force-field") {
        let duration_ms = action
            .get("durationMs")
            .and_then(Value::as_f64)
            .unwrap_or_default()
            .min(remaining.max(200.0));
        super::object_mut(&mut action).insert("durationMs".into(), number(duration_ms));
    }
    Ok(action)
}

/// `starterActions(durationMs, desktop)`：快速开始的示例编排。
pub fn starter_actions(duration_ms: f64, desktop: Option<&DesktopLayout>) -> Vec<Value> {
    let start = super::round(duration_ms.min(800.0).min(duration_ms * 0.15));
    let single = 200.0f64.max(super::round(
        duration_ms.min(1200.0).min(duration_ms * 0.32),
    ));
    let mut fall = create_action("icons-fall", start);
    let object = super::object_mut(&mut fall);
    object.insert("durationMs".into(), number(single));
    object.insert("style".into(), Value::from("tumble"));
    let count = desktop
        .map(|desktop| desktop.icons.len())
        .filter(|count| *count > 0)
        .unwrap_or(9);
    let stagger = (0.0f64).max(100.0f64.min(
        ((duration_ms * 0.8 - start - single) / (count.max(1) as f64 - 1.0).max(1.0)).floor(),
    ));
    object.insert("staggerMs".into(), number(stagger));
    vec![
        create_action("show-desktop", 0.0),
        create_action("show-icons", 0.0),
        fall,
        create_action("show-icons", super::round(duration_ms * 0.86)),
        create_action("restore-windows", super::round(duration_ms * 0.94)),
    ]
}

// ---------------------------------------------------------------------------
// 时间线分组（`editing.ts:timelineRows`）
// ---------------------------------------------------------------------------

/// 时间线分组（`timelineGroups`）。
pub struct TimelineGroup {
    /// 分组 id。
    pub id: &'static str,
    /// 分组名。
    pub label: &'static str,
    /// 轨道前缀（F/M/W/PC/I/A）。
    pub prefix: &'static str,
    /// 包含的动作类型。
    pub kinds: &'static [&'static str],
}

/// 全部分组（顺序与 `timelineGroups` 一致）。
pub const TIMELINE_GROUPS: [TimelineGroup; 6] = [
    TimelineGroup {
        id: "field",
        label: "区域力场",
        prefix: "F",
        kinds: &["force-field"],
    },
    TimelineGroup {
        id: "mouse",
        label: "鼠标操作",
        prefix: "M",
        kinds: &["mouse-sequence"],
    },
    TimelineGroup {
        id: "windows",
        label: "窗口",
        prefix: "W",
        kinds: &["show-desktop", "restore-windows"],
    },
    TimelineGroup {
        id: "this-pc",
        label: "此电脑",
        prefix: "PC",
        kinds: &[
            "window-open",
            "window-close",
            "window-move",
            "window-minimize",
            "window-maximize",
            "window-restore",
        ],
    },
    TimelineGroup {
        id: "icons",
        label: "图标显隐",
        prefix: "I",
        kinds: &["hide-icons", "show-icons"],
    },
    TimelineGroup {
        id: "animation",
        label: "图标动画",
        prefix: "A",
        kinds: &["icons-fall"],
    },
];

/// 时间线一行（`TimelineRow`）。
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineRow {
    /// 行 id（`<group>-<n>`）。
    pub id: String,
    /// 分组 id。
    pub group: String,
    /// 展示名（`<label> <prefix><n>`）。
    pub label: String,
    /// 分组包含的动作类型。
    pub kinds: Vec<String>,
    /// 本行动作（按时间排序）。
    pub actions: Vec<Value>,
}

impl TimelineRow {
    /// 写成 JSON。
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "group": self.group,
            "label": self.label,
            "kinds": self.kinds,
            "actions": self.actions,
        })
    }
}

/// `timelineRows(actions, desktop)`：按分组做区间分配（并行轨道只影响编辑布局）。
pub fn timeline_rows(actions: &[Value], desktop: Option<&DesktopLayout>) -> Vec<TimelineRow> {
    let sorted = sorted_actions(actions);
    let mut rows = Vec::new();
    for group in TIMELINE_GROUPS.iter() {
        let mut lanes: Vec<(f64, Vec<Value>)> = Vec::new();
        for action in sorted
            .iter()
            .filter(|action| group.kinds.contains(&super::kind(action)))
        {
            let end = at_ms(action) + 240.0f64.max(action_span(action, desktop));
            if let Some(lane) = lanes
                .iter_mut()
                .find(|(lane_end, _)| *lane_end <= at_ms(action))
            {
                lane.1.push(action.clone());
                lane.0 = end;
            } else {
                lanes.push((end, vec![action.clone()]));
            }
        }
        if lanes.is_empty() {
            lanes.push((0.0, Vec::new()));
        }
        for (index, (_, lane_actions)) in lanes.into_iter().enumerate() {
            rows.push(TimelineRow {
                id: format!("{}-{}", group.id, index + 1),
                group: group.id.to_string(),
                label: format!("{} {}{}", group.label, group.prefix, index + 1),
                kinds: group.kinds.iter().map(|kind| kind.to_string()).collect(),
                actions: lane_actions,
            });
        }
    }
    rows
}

// ---------------------------------------------------------------------------
// 时序问题（`windowTimelineIssues` / `sequenceIssues`）
// ---------------------------------------------------------------------------

/// `windowTimelineIssues(actions)`：此电脑窗口动作的打开/关闭顺序。
pub fn window_timeline_issues(actions: &[Value]) -> Vec<String> {
    let mut windows = actions
        .iter()
        .enumerate()
        .filter(|(_, action)| super::kind(action).starts_with("window-"))
        .collect::<Vec<_>>();
    if windows.is_empty() {
        return Vec::new();
    }
    windows.sort_by(|(left_index, left), (right_index, right)| {
        at_ms(left)
            .partial_cmp(&at_ms(right))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(left_index.cmp(right_index))
    });
    let opens = windows
        .iter()
        .filter(|(_, action)| super::kind(action) == "window-open")
        .count();
    if opens != 1 || super::kind(windows[0].1) != "window-open" {
        return vec!["窗口动作需要先添加一次“打开此电脑”。".to_string()];
    }
    let close = windows
        .iter()
        .position(|(_, action)| super::kind(action) == "window-close");
    if close.is_some_and(|close| close != windows.len() - 1) {
        return vec!["关闭此电脑之后不能继续操作该窗口，请把关闭动作移到最后。".to_string()];
    }
    Vec::new()
}

/// `sequenceIssues(spec, desktop)`：整场演出的时序问题（去重、保持顺序）。
pub fn sequence_issues(spec: &Value, desktop: Option<&DesktopLayout>) -> Vec<String> {
    let actions = spec
        .get("actions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let duration = spec
        .get("durationMs")
        .and_then(Value::as_f64)
        .unwrap_or_default();
    let mut issues = window_timeline_issues(&actions);
    issues.extend(mouse_sequence_issues(&actions, duration));
    for action in &actions {
        if at_ms(action) >= duration || at_ms(action) + action_span(action, desktop) > duration {
            issues.push("有动作超出演出结束时间，请向前移动片段或缩短动画。".to_string());
        }
    }
    let mut icons_visible = desktop.map(|desktop| desktop.icons_visible).unwrap_or(true);
    for action in sorted_actions(&actions) {
        match super::kind(&action) {
            "show-icons" => icons_visible = true,
            "hide-icons" => icons_visible = false,
            "icons-fall" if !icons_visible => {
                issues.push("掉落开始时图标已隐藏，请先添加“显示桌面图标”。".to_string());
            }
            _ => {}
        }
    }
    super::unique_strings(issues)
}

// ---------------------------------------------------------------------------
// 窗口预览编排（`window-preview.ts`）
// ---------------------------------------------------------------------------

/// 窗口预览结果（`windowPreview(actions, time)`）。
#[derive(Debug, Clone, PartialEq)]
pub struct WindowPreview {
    /// 是否可见。
    pub visible: bool,
    /// `normal` / `minimized` / `maximized`。
    pub mode: &'static str,
    /// 主屏工作区归一化矩形。
    pub bounds: Region,
}

impl WindowPreview {
    /// 写成 JSON。
    pub fn to_json(&self) -> Value {
        json!({
            "visible": self.visible,
            "mode": self.mode,
            "bounds": self.bounds.to_json(),
        })
    }
}

/// `windowPreview(actions, time)`：按时间推进窗口状态与移动/缩放插值。
pub fn window_preview(actions: &[Value], time: f64) -> WindowPreview {
    let mut visible = false;
    let mut mode = "normal";
    let mut rect = Region::new(0.2, 0.15, 0.6, 0.65);
    let mut normal = rect;
    let mut motion: Option<(Region, Value)> = None;
    fn advance(motion: &Option<(Region, Value)>, rect: &mut Region, normal: &mut Region, ms: f64) {
        let Some((from, action)) = motion else {
            return;
        };
        let at = at_ms(action);
        let duration = action
            .get("durationMs")
            .and_then(Value::as_f64)
            .unwrap_or_default();
        let mut t = ((ms - at) / duration).clamp(0.0, 1.0);
        if action.get("easing").and_then(Value::as_str) == Some("smooth") {
            t = t * t * (3.0 - 2.0 * t);
        }
        let bounds = action.get("bounds").cloned().unwrap_or(Value::Null);
        let read = |key: &str| bounds.get(key).and_then(Value::as_f64).unwrap_or_default();
        *rect = Region::new(
            from.x + (read("x") - from.x) * t,
            from.y + (read("y") - from.y) * t,
            from.width + (read("width") - from.width) * t,
            from.height + (read("height") - from.height) * t,
        );
        *normal = *rect;
    }
    let ordered = sorted_actions(actions);
    for action in ordered {
        if at_ms(&action) > time {
            break;
        }
        if !super::kind(&action).starts_with("window-") {
            continue;
        }
        advance(&motion, &mut rect, &mut normal, at_ms(&action));
        motion = None;
        match super::kind(&action) {
            "window-open" => {
                visible = true;
                mode = "normal";
                rect = action
                    .get("bounds")
                    .map(|bounds| Region::from_json(bounds).unwrap_or(rect))
                    .unwrap_or(rect);
                normal = rect;
            }
            "window-close" => visible = false,
            "window-minimize" => {
                visible = false;
                mode = "minimized";
            }
            "window-maximize" => {
                visible = true;
                mode = "maximized";
                rect = Region::new(0.0, 0.0, 1.0, 1.0);
            }
            "window-restore" => {
                visible = true;
                mode = "normal";
                rect = normal;
            }
            "window-move" => {
                visible = true;
                if mode != "normal" {
                    rect = normal;
                }
                mode = "normal";
                motion = Some((rect, action));
            }
            _ => {}
        }
    }
    advance(&motion, &mut rect, &mut normal, time);
    WindowPreview {
        visible,
        mode,
        bounds: rect,
    }
}

// ---------------------------------------------------------------------------
// 编辑事务（`editor.tsx:update / actionUpdate / duplicate / add`）
// ---------------------------------------------------------------------------

/// 舞台视图（`stageView`）：只显示主屏或整个虚拟桌面。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageView {
    /// 主屏。
    Primary,
    /// 整个虚拟桌面。
    All,
}

/// `update(patch)`：合并补丁，修剪悬空的源帧关联，必要时重算时长。
///
/// 与 TS 一致：动作时间移动后若离开关联片段，抛“动作移出了关联视频”错误。
pub fn update_spec(
    spec: &Value,
    patch: &Value,
    desktop: Option<&DesktopLayout>,
) -> Result<Value, EditError> {
    let patch = patch
        .as_object()
        .ok_or_else(|| EditError::invalid("补丁需为对象"))?;
    let mut next = spec.clone();
    {
        let object = super::object_mut(&mut next);
        for (key, value) in patch {
            object.insert(key.clone(), value.clone());
        }
    }
    if patch.contains_key("actions") {
        let actions = next
            .get("actions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if next.get("actionLinks").is_some_and(Value::is_array) {
            let old_actions = spec
                .get("actions")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut links = Vec::new();
            for link in next
                .get("actionLinks")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
            {
                let action_id = link
                    .get("actionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let Some(action) = actions
                    .iter()
                    .find(|action| action.get("id").and_then(Value::as_str) == Some(&action_id))
                else {
                    // 悬空关联：修剪。
                    continue;
                };
                let old = old_actions
                    .iter()
                    .find(|action| action.get("id").and_then(Value::as_str) == Some(&action_id));
                let clip = super::video::video_clips(&next).into_iter().find(|clip| {
                    clip.get("id").and_then(Value::as_str)
                        == link.get("clipId").and_then(Value::as_str)
                });
                let (Some(old), Some(clip)) = (old, clip) else {
                    links.push(link);
                    continue;
                };
                if at_ms(old) == at_ms(action) {
                    links.push(link);
                    continue;
                }
                let at = at_ms(action);
                let clip_at = at_ms(&clip);
                let clip_duration = clip
                    .get("durationMs")
                    .and_then(Value::as_f64)
                    .unwrap_or_default();
                if at < clip_at || at >= clip_at + clip_duration {
                    return Err(EditError::invalid(
                        "动作移出了关联视频，请先将时间关联改为整场时间",
                    ));
                }
                let in_ms = clip.get("inMs").and_then(Value::as_f64).unwrap_or_default();
                let mut link = link;
                super::object_mut(&mut link)
                    .insert("sourceMs".into(), number(in_ms + at - clip_at));
                links.push(link);
            }
            super::object_mut(&mut next).insert("actionLinks".into(), Value::Array(links));
        }
        if next.get("videoEditing").is_some_and(Value::is_object) {
            next = fit_content(&next, desktop)?;
        }
    }
    Ok(next)
}

/// `actionUpdate(id, patch)`：改一个动作（鼠标改时长时整体调速；锁定轨道静默忽略）。
pub fn action_update(
    spec: &Value,
    id: &str,
    patch: &Value,
    desktop: Option<&DesktopLayout>,
) -> Result<Value, EditError> {
    let original = spec
        .get("actions")
        .and_then(Value::as_array)
        .and_then(|actions| {
            actions
                .iter()
                .find(|action| action.get("id").and_then(Value::as_str) == Some(id))
        })
        .cloned();
    let Some(original) = original else {
        return Ok(spec.clone());
    };
    // 锁定轨道：编辑器静默忽略本次修改。
    if locked_track(spec, track_id(&original)) {
        return Ok(spec.clone());
    }
    let mut patch = patch
        .as_object()
        .cloned()
        .ok_or_else(|| EditError::invalid("补丁需为对象"))?;
    if super::kind(&original) == "mouse-sequence" {
        if let Some(duration) = patch.get("durationMs").and_then(Value::as_f64) {
            let (duration, points) = super::mouse::retime_mouse(&original, duration);
            let mut retimed = Map::new();
            retimed.insert("durationMs".into(), number(duration));
            retimed.insert(
                "points".into(),
                Value::Array(points.iter().map(|point| point.to_json()).collect()),
            );
            for (key, value) in retimed {
                patch.insert(key, value);
            }
        }
    }
    let actions = spec
        .get("actions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|action| {
            if action.get("id").and_then(Value::as_str) != Some(id) {
                return action;
            }
            let mut patched = action.clone();
            let object = super::object_mut(&mut patched);
            for (key, value) in &patch {
                object.insert(key.clone(), value.clone());
            }
            patched
        })
        .collect::<Vec<_>>();
    let duration = spec
        .get("durationMs")
        .and_then(Value::as_f64)
        .unwrap_or_default();
    if let Some(issue) = mouse_sequence_issues(&actions, duration).first() {
        return Err(EditError::invalid(issue.clone()));
    }
    update_spec(spec, &json!({ "actions": actions }), desktop)
}

/// `deleteAction()`：删除一个动作（悬空关联一并修剪）。
pub fn delete_action(
    spec: &Value,
    id: &str,
    desktop: Option<&DesktopLayout>,
) -> Result<Value, EditError> {
    let actions = spec
        .get("actions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|action| action.get("id").and_then(Value::as_str) != Some(id))
        .collect::<Vec<_>>();
    update_spec(spec, &json!({ "actions": actions }), desktop)
}

/// `duplicateAction()`：复制一个动作（鼠标动作放到后方空档；无空档时返回错误）。
///
/// 选中不存在/轨道锁定/动作已满时与编辑器一致：静默返回原草稿。
pub fn duplicate_action(
    spec: &Value,
    id: &str,
    desktop: Option<&DesktopLayout>,
) -> Result<Value, EditError> {
    let actions = spec
        .get("actions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(selected) = actions
        .iter()
        .find(|action| action.get("id").and_then(Value::as_str) == Some(id))
        .cloned()
    else {
        return Ok(spec.clone());
    };
    let locked = locked_track(spec, track_id(&selected));
    if locked || actions.len() >= crate::logic::events::MAX_ACTIONS {
        return Ok(spec.clone());
    }
    let mut clone = selected.clone();
    let clone_id = crate::logic::store::contracts::new_uuid();
    super::object_mut(&mut clone).insert("id".into(), Value::from(clone_id.clone()));
    if super::kind(&clone) == "mouse-sequence" {
        let clone_duration = clone
            .get("durationMs")
            .and_then(Value::as_f64)
            .unwrap_or_default();
        let mut at = at_ms(&clone) + clone_duration;
        for action in sorted_actions(&actions)
            .iter()
            .filter(|action| super::kind(action) == "mouse-sequence")
        {
            let duration = action
                .get("durationMs")
                .and_then(Value::as_f64)
                .unwrap_or_default();
            if at_ms(action) + duration > at && at_ms(action) < at + clone_duration {
                at = at_ms(action) + duration;
            }
        }
        super::object_mut(&mut clone).insert("atMs".into(), number(at));
        let mut with_clone = actions.clone();
        with_clone.push(clone.clone());
        let duration = spec
            .get("durationMs")
            .and_then(Value::as_f64)
            .unwrap_or_default();
        if !mouse_sequence_issues(&with_clone, duration).is_empty() {
            return Err(EditError::invalid("后方没有足够空闲时间复制这段鼠标操作。"));
        }
    }
    let placed = super::timeline::place_action(spec, &clone, desktop, None, false);
    super::video::link_new_action(&placed, &clone_id)
}

/// 新增动作的结果（`{spec, shortened}`）。
pub struct AddActionResult {
    /// 新草稿。
    pub spec: Value,
    /// 动作时间窗是否被片尾缩短（编辑器据此提示）。
    pub shortened: bool,
}

/// `add(kind, at, preset, track, stage)`：新建动作 → 自动关联 → 放入可用轨道。
pub fn add_action(
    spec: &Value,
    kind: &str,
    at: f64,
    preset: Option<&str>,
    track: Option<&str>,
    stage: StageView,
    desktop: Option<&DesktopLayout>,
) -> Result<AddActionResult, EditError> {
    let existing = spec
        .get("actions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if existing.len() >= crate::logic::events::MAX_ACTIONS {
        return Ok(AddActionResult {
            spec: spec.clone(),
            shortened: false,
        });
    }
    let duration = spec
        .get("durationMs")
        .and_then(Value::as_f64)
        .unwrap_or_default();
    let mut action = fit_new_action(kind, at, duration, desktop)?;
    if super::kind(&action) == "mouse-sequence" {
        let Some(desktop) = desktop else {
            return Err(EditError::invalid("请先刷新桌面，再放置鼠标动作。"));
        };
        let tool = preset.and_then(MouseTool::parse).unwrap_or(MouseTool::Move);
        let at = super::round(at);
        let next_clip = existing
            .iter()
            .filter(|action| super::kind(action) == "mouse-sequence" && at_ms(action) > at)
            .min_by(|left, right| {
                at_ms(left)
                    .partial_cmp(&at_ms(right))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(at_ms)
            .unwrap_or(duration);
        let available = duration.min(next_clip) - at;
        action = create_mouse_tool(tool, at, available, desktop)?;
        let mut with_action = existing.clone();
        with_action.push(action.clone());
        if let Some(issue) = mouse_sequence_issues(&with_action, duration).first() {
            return Err(EditError::invalid(issue.clone()));
        }
    }
    if matches!(super::kind(&action), "icons-fall" | "force-field") {
        if let Some(desktop) = desktop {
            let view = match stage {
                StageView::Primary => desktop.primary,
                StageView::All => desktop.bounds,
            };
            let region = initial_region(desktop, view);
            let object = super::object_mut(&mut action);
            if stage == StageView::Primary {
                let primary = view_region(desktop.bounds, desktop.primary);
                object.insert("coordinateSpace".into(), Value::from("primary"));
                object.insert(
                    "region".into(),
                    Region::new(
                        (region.x - primary.x) / primary.width,
                        (region.y - primary.y) / primary.height,
                        region.width / primary.width,
                        region.height / primary.height,
                    )
                    .to_json(),
                );
            } else {
                object.insert("coordinateSpace".into(), Value::from("desktop"));
                object.insert("region".into(), region.to_json());
            }
        }
    }
    if super::kind(&action) == "force-field"
        && matches!(preset, Some("directional" | "attract" | "repel"))
    {
        super::object_mut(&mut action).insert(
            "forceType".into(),
            Value::from(preset.unwrap_or("directional")),
        );
    }
    if super::kind(&action) == "icons-fall" {
        if let Some(preset) = preset {
            let parsed = MotionPreset::parse(preset);
            let definition = if preset == "custom" {
                motion_preset(MotionPreset::Drop)
            } else {
                parsed.and_then(motion_preset)
            };
            if let Some(definition) = definition {
                let object = super::object_mut(&mut action);
                let mut motion = definition.motion.to_json();
                if preset == "custom" {
                    super::object_mut(&mut motion).insert("preset".into(), Value::from("custom"));
                }
                object.insert("motion".into(), motion);
                object.insert(
                    "style".into(),
                    Value::from(match preset {
                        "explode" => "tumble",
                        "float" => "float",
                        _ => "gravity",
                    }),
                );
                if preset == "explode" {
                    object.insert("order".into(), Value::from("center-out"));
                    object.insert("staggerMs".into(), Value::from(0));
                }
            }
        }
    }
    let action_id = action
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let placed =
        super::timeline::place_action(spec, &action, desktop, track, track == Some("__new__"));
    let linked = super::video::link_new_action(&placed, &action_id)?;
    let shortened = action
        .get("durationMs")
        .and_then(Value::as_f64)
        .is_some_and(|duration| duration < if kind == "window-move" { 1000.0 } else { 900.0 });
    Ok(AddActionResult {
        spec: linked,
        shortened,
    })
}

/// `applyMotionPreset(preset)`：把某个图标动画动作切换成预设（含风格/错开/顺序）。
pub fn apply_motion_preset(
    spec: &Value,
    id: &str,
    preset: MotionPreset,
    desktop: Option<&DesktopLayout>,
) -> Result<Value, EditError> {
    let Some(definition) = motion_preset(preset) else {
        return Ok(spec.clone());
    };
    let Some(fall) = spec
        .get("actions")
        .and_then(Value::as_array)
        .and_then(|actions| {
            actions
                .iter()
                .find(|action| action.get("id").and_then(Value::as_str) == Some(id))
        })
        .cloned()
    else {
        return Ok(spec.clone());
    };
    let style = match preset {
        MotionPreset::Explode => "tumble",
        MotionPreset::Shockwave => "bounce",
        MotionPreset::Wind | MotionPreset::Float => "float",
        MotionPreset::Legacy => fall
            .get("style")
            .and_then(Value::as_str)
            .unwrap_or("gravity"),
        _ => "gravity",
    };
    let stagger = match preset {
        MotionPreset::Explode => json!(0),
        MotionPreset::Shockwave => json!(25),
        MotionPreset::Wind | MotionPreset::Float => json!(40),
        _ => fall.get("staggerMs").cloned().unwrap_or(json!(0)),
    };
    let order = match preset {
        MotionPreset::Explode | MotionPreset::Shockwave | MotionPreset::Float => {
            json!("center-out")
        }
        _ => fall.get("order").cloned().unwrap_or(json!("top-to-bottom")),
    };
    let patch = json!({
        "motion": definition.motion.to_json(),
        "style": style,
        "staggerMs": stagger,
        "order": order,
    });
    action_update(spec, id, &patch, desktop)
}

/// `updateMotion(patch)`：在现有物理参数上改一项（预设变为 `custom`）。
pub fn update_motion(
    spec: &Value,
    id: &str,
    patch: &Value,
    desktop: Option<&DesktopLayout>,
) -> Result<Value, EditError> {
    let Some(fall) = spec
        .get("actions")
        .and_then(Value::as_array)
        .and_then(|actions| {
            actions
                .iter()
                .find(|action| action.get("id").and_then(Value::as_str) == Some(id))
        })
        .cloned()
    else {
        return Ok(spec.clone());
    };
    let mut motion = fall
        .get("motion")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let Some(patch) = patch.as_object() {
        for (key, value) in patch {
            motion.insert(key.clone(), value.clone());
        }
    }
    motion.insert("preset".into(), Value::from("custom"));
    action_update(spec, id, &json!({ "motion": motion }), desktop)
}

/// 动作候选的占位说明：图标物理场景（`actionCandidates`）属 P5b。
///
/// TS 的 `actionCandidates` 需要 `createIconScenePlayer` 的物理姿态；P5a 只实现
/// 几何选中（[`selected_icons`]），因此保留该说明而不伪造结果。
pub const ACTION_CANDIDATES_DEFERRED: &str =
    "actionCandidates 依赖 P5b 的图标物理场景播放器（animation.ts/rigid-scene.ts）";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::editing::layout::Rect;

    fn layout() -> DesktopLayout {
        DesktopLayout {
            bounds: Rect::new(-1920, 0, 4480, 1440),
            primary: Rect::new(0, 0, 2560, 1440),
            displays: Vec::new(),
            icons_visible: true,
            icons: vec![
                DesktopIcon {
                    id: "a".into(),
                    name: "a".into(),
                    x: 100.0,
                    y: 100.0,
                    width: 64.0,
                    height: 80.0,
                    image_size: 48.0,
                },
                DesktopIcon {
                    id: "b".into(),
                    name: "b".into(),
                    x: 2000.0,
                    y: 100.0,
                    width: 64.0,
                    height: 80.0,
                    image_size: 48.0,
                },
            ],
        }
    }

    #[test]
    fn create_action_defaults_match_contract() {
        let action = create_action("icons-fall", 500.0);
        assert_eq!(action["durationMs"], json!(900));
        assert_eq!(action["staggerMs"], json!(70));
        assert_eq!(action["order"], json!("top-to-bottom"));
        assert_eq!(action["style"], json!("gravity"));
        assert_eq!(action["motion"]["preset"], json!("drop"));
        assert_eq!(action["region"]["width"], json!(1));
        let mouse = create_action("mouse-sequence", 0.0);
        assert_eq!(mouse["durationMs"], json!(1000));
        assert_eq!(mouse["points"][1]["ms"], json!(1000));
        let window = create_action("window-move", 0.0);
        assert_eq!(window["target"], json!("this-pc"));
        assert_eq!(window["bounds"]["width"], json!(0.6));
        assert_eq!(style_name("tumble"), "持续翻滚");
    }

    #[test]
    fn selected_icons_follow_order_and_region() {
        let desktop = layout();
        let mut action = json!({
            "kind": "icons-fall",
            "order": "left-to-right",
            "seed": 42,
            "region": { "x": 0, "y": 0, "width": 1, "height": 1 },
        });
        let icons = selected_icons(&action, &desktop);
        assert_eq!(
            icons
                .iter()
                .map(|icon| icon.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "b"]
        );
        action["region"] = json!({ "x": 0.4, "y": 0, "width": 0.6, "height": 1 });
        let icons = selected_icons(&action, &desktop);
        assert_eq!(
            icons
                .iter()
                .map(|icon| icon.id.as_str())
                .collect::<Vec<_>>(),
            vec!["b"]
        );
        // 主屏坐标：主屏左半区（虚拟桌面 0.4286..0.7143）只包含 b。
        let mut primary = action.clone();
        primary["region"] = json!({ "x": 0, "y": 0, "width": 0.5, "height": 1 });
        primary["coordinateSpace"] = json!("primary");
        let icons = selected_icons(&primary, &desktop);
        assert_eq!(
            icons
                .iter()
                .map(|icon| icon.id.as_str())
                .collect::<Vec<_>>(),
            vec!["b"]
        );
    }

    #[test]
    fn timeline_rows_allocate_parallel_lanes() {
        let desktop = layout();
        let actions = vec![
            json!({ "id": "1", "kind": "window-open", "atMs": 0, "durationMs": 1000 }),
            json!({ "id": "2", "kind": "hide-icons", "atMs": 0 }),
            json!({ "id": "3", "kind": "show-icons", "atMs": 100 }),
        ];
        let rows = timeline_rows(&actions, Some(&desktop));
        let windows = rows.iter().find(|row| row.id == "this-pc-1").unwrap();
        assert_eq!(windows.actions.len(), 1);
        let icons = rows
            .iter()
            .filter(|row| row.group == "icons")
            .collect::<Vec<_>>();
        assert_eq!(icons.len(), 2);
        assert_eq!(icons[0].label, "图标显隐 I1");
        assert_eq!(icons[1].label, "图标显隐 I2");
    }

    #[test]
    fn window_timeline_requires_open_first_and_close_last() {
        let open = json!({ "id": "1", "kind": "window-open", "atMs": 0 });
        let close = json!({ "id": "2", "kind": "window-close", "atMs": 100 });
        let move_action =
            json!({ "id": "3", "kind": "window-move", "atMs": 50, "durationMs": 100 });
        assert!(window_timeline_issues(&[open.clone()]).is_empty());
        // 排序后第一个窗口动作不是 open。
        assert_eq!(
            window_timeline_issues(&[
                json!({ "id": "3", "kind": "window-move", "atMs": 0, "durationMs": 100 }),
                json!({ "id": "1", "kind": "window-open", "atMs": 100 }),
            ]),
            vec!["窗口动作需要先添加一次“打开此电脑”。"]
        );
        // 关闭之后还有窗口动作 → 关闭必须在最后。
        assert_eq!(
            window_timeline_issues(&[
                open.clone(),
                close.clone(),
                json!({ "id": "3", "kind": "window-move", "atMs": 200, "durationMs": 100 }),
            ]),
            vec!["关闭此电脑之后不能继续操作该窗口，请把关闭动作移到最后。"]
        );
        // 打开 → 移动 → 关闭：合法。
        assert!(window_timeline_issues(&[open, move_action, close]).is_empty());
    }

    #[test]
    fn starter_actions_fit_duration() {
        let desktop = layout();
        let actions = starter_actions(10000.0, Some(&desktop));
        assert_eq!(actions.len(), 5);
        assert_eq!(actions[2]["durationMs"], json!(1200));
        assert_eq!(actions[2]["staggerMs"], json!(100));
        assert_eq!(actions[4]["atMs"], json!(9400));
    }

    #[test]
    fn fit_new_action_shortens_near_the_end() {
        let desktop = layout();
        let action = fit_new_action("icons-fall", 9500.0, 10000.0, Some(&desktop)).unwrap();
        assert_eq!(action["durationMs"], json!(500));
        assert!(fit_new_action("icons-fall", 9900.0, 10000.0, Some(&desktop)).is_err());
        assert!(fit_new_action("show-icons", 9999.0, 10000.0, None).is_ok());
    }

    #[test]
    fn window_preview_interpolates_smooth_move() {
        let open = json!({ "id": "1", "kind": "window-open", "atMs": 0, "durationMs": 1000, "bounds": { "x": 0.2, "y": 0.15, "width": 0.6, "height": 0.65 }, "easing": "smooth", "target": "this-pc" });
        let move_action = json!({ "id": "2", "kind": "window-move", "atMs": 1000, "durationMs": 1000, "bounds": { "x": 0.4, "y": 0.15, "width": 0.6, "height": 0.65 }, "easing": "smooth", "target": "this-pc" });
        let preview = window_preview(&[open, move_action], 1500.0);
        assert!(preview.visible);
        assert_eq!(preview.mode, "normal");
        // smoothstep(0.5) = 0.5 → x = 0.2 + (0.4-0.2)*.5 = 0.3
        assert!((preview.bounds.x - 0.3).abs() < 1e-12);
        let closed = window_preview(
            &[
                json!({ "id": "1", "kind": "window-open", "atMs": 0, "bounds": { "x": 0.2, "y": 0.15, "width": 0.6, "height": 0.65 } }),
                json!({ "id": "2", "kind": "window-close", "atMs": 500 }),
            ],
            600.0,
        );
        assert!(!closed.visible);
    }
}
