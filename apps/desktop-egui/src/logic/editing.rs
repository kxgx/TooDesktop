//! P5a：时间线/动作编辑的纯逻辑（`packages/events/*-editing.ts` 的 Rust 移植）。
//!
//! 这一层只有函数，不持有 UI 状态、不落盘、不 spawn 子进程；输入输出都是
//! `serde_json::Value`（与 TS 的 `EventDraft` 朴素对象一一对应），因此未知字段、
//! 浮点写法与数组顺序都能原样保留，便于和 TS 产物逐函数比对。
//!
//! 规范来源：
//! - `packages/events/editing.ts`：`timelineRows` / `starterActions` / `fitNewAction` /
//!   `sequenceIssues`（分组、并行轨道、片尾适配）；
//! - `packages/events/mouse-editing.ts`、`mouse.ts`：鼠标工具动作、轨迹编辑、拖拽判定；
//! - `packages/events/region-editing.ts`、`coordinates.ts`：可视化区域与主屏坐标换算；
//! - `packages/events/timeline.ts`：轨道分配、吸附、`normalizeTimeline`；
//! - `packages/events/video-editing.ts`、`video.ts`：片段插入/切分/移动/调整/删除与
//!   源帧关联（`commitVideoEdit` 的原子校验）；
//! - `packages/events/builtin-coordinates.ts`：旧内置作品的主屏坐标修复；
//! - `packages/contracts/index.ts`、`contracts/mouse.ts`：`draftSchema` / `eventSpecSchema`
//!   的结构与时序校验（archive 导入清单也走同一套）。
//!
//! # 数值语义
//!
//! JS 只有一种 `number`。为了让 Rust 产物与 `JSON.stringify` 一致：
//! - 所有计算出的数值都经 [`number`] 归一化——整数值写成 JSON 整数（`240` 而不是
//!   `240.0`），非整数保持浮点；
//! - `Math.round` 用 [`round`]（等于 `floor(x + 0.5)`，处理负值也与 JS 相同）。
//!
//! # P5a 边界
//!
//! `timeline.ts:actionCandidates` 依赖图标物理场景播放器（`animation.ts` /
//! `rigid-scene.ts`，P5b），本层不实现；`icons-fall` 的选中图标筛选
//! （[`action::selected_icons`]）已按 TS 的几何/顺序语义实现。

pub mod action;
pub mod coordinates;
pub mod layout;
pub mod mouse;
pub mod region;
pub mod timeline;
pub mod validate;
pub mod video;

use serde_json::{Map, Value};

/// 编辑/校验错误：`code` 为机器码，`message` 为可直接展示的中文文案。
///
/// TS 编辑函数大多直接 `throw Error(中文文案)`；命令层统一归入 `invalid_request`
/// （与 P2 的 zod 失败一致），作品包归入 `invalid_event_package`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditError {
    /// 机器码。
    pub code: String,
    /// 中文文案（与 TS `Error.message` 逐字一致）。
    pub message: String,
}

impl EditError {
    /// 构造。
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    /// 编辑约束失败（`invalid_request`）。
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid_request", message)
    }

    /// 作品包约束失败（`invalid_event_package`，`archive.ts` 的 `invalid()`）。
    pub fn package(message: impl Into<String>) -> Self {
        Self::new("invalid_event_package", message)
    }
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for EditError {}

// ---------------------------------------------------------------------------
// JSON 数值/对象助手（JS number 语义）
// ---------------------------------------------------------------------------

/// `Math.round`：`floor(x + 0.5)`（与 JS 对负数/半整数的行为一致）。
pub fn round(value: f64) -> f64 {
    (value + 0.5).floor()
}

/// `Math.round` 后再取整（时间线毫秒）。
pub fn round_i64(value: f64) -> i64 {
    round(value) as i64
}

/// 把 JS number 写成 `JSON.stringify` 风格：整数值 → 整数，其余 → 浮点。
pub fn number(value: f64) -> Value {
    if value.is_finite() && value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_992.0 {
        Value::from(value as i64)
    } else {
        serde_json::Number::from_f64(value)
            .map(Value::Number)
            .unwrap_or(Value::Null)
    }
}

/// `z.number().int()`：接受 JSON 整数或整数值浮点（JS 只有一种 number）。
pub fn int(value: &Value) -> Option<i64> {
    if let Some(found) = value.as_i64() {
        return Some(found);
    }
    let number = value.as_f64()?;
    if number.is_finite()
        && number.fract() == 0.0
        && number >= -9_007_199_254_740_992.0
        && number <= 9_007_199_254_740_992.0
    {
        Some(number as i64)
    } else {
        None
    }
}

/// `z.number()`。
pub fn num(value: &Value) -> Option<f64> {
    value.as_f64()
}

/// 对象字段（`z.object` 拒绝非对象）。
pub fn object(value: &Value) -> Result<&Map<String, Value>, EditError> {
    value
        .as_object()
        .ok_or_else(|| EditError::invalid("需为对象"))
}

/// 动作类型（缺失返回空串，调用方按未知类型处理）。
pub fn kind(action: &Value) -> &str {
    action.get("kind").and_then(Value::as_str).unwrap_or("")
}

/// 动作起点（毫秒；非数字按 0）。
pub fn at_ms(action: &Value) -> f64 {
    action
        .get("atMs")
        .and_then(Value::as_f64)
        .unwrap_or_default()
}

/// 动作时长（没有该字段 → `None`）。
pub fn duration_ms(action: &Value) -> Option<f64> {
    action.get("durationMs").and_then(Value::as_f64)
}

/// 动作轨道 id。
pub fn track_id(action: &Value) -> Option<&str> {
    action.get("trackId").and_then(Value::as_str)
}

/// 对象字段值（缺省 → `Value::Null`）。
pub fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    value.get(key).unwrap_or(&Value::Null)
}

/// 深度克隆一个 JSON 值（`structuredClone` 的对象语义）。
pub fn clone_value(value: &Value) -> Value {
    value.clone()
}

/// 以 `Value::Object` 形式取出可变对象（不是对象时构造空对象）。
pub fn object_mut(value: &mut Value) -> &mut Map<String, Value> {
    if !value.is_object() {
        *value = Value::Object(Map::new());
    }
    value.as_object_mut().expect("已替换为对象")
}

/// 去重（保持首次出现顺序）。对应 `[...new Set(items)]`。
pub fn unique_strings(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut unique = Vec::new();
    for item in items {
        if !unique.contains(&item) {
            unique.push(item);
        }
    }
    unique
}
