//! 桌面布局快照（`contracts/index.ts:307` 的 `desktopLayoutSchema` 子集）。
//!
//! 只保留编辑纯逻辑用得到的几何字段：虚拟桌面边界、主屏边界、各显示器边界/工作区、
//! 图标可见性以及图标的位置/尺寸。`image`/`taskbars` 等绘制字段不参与计算，不在此层。
//! 坐标单位与 TS 一致：整数物理像素；图标坐标相对虚拟桌面左上角。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::EditError;

/// 物理像素矩形（`boundsSchema` 的整数子集）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rect {
    /// 左（可为负；多屏时虚拟桌面原点可能不在主屏）。
    pub x: i32,
    /// 上。
    pub y: i32,
    /// 宽（正数）。
    pub width: u32,
    /// 高（正数）。
    pub height: u32,
}

impl Rect {
    /// 构造。
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// `bounds.x + bounds.width`。
    pub fn right(self) -> i32 {
        self.x.saturating_add(self.width as i32)
    }

    /// `bounds.y + bounds.height`。
    pub fn bottom(self) -> i32 {
        self.y.saturating_add(self.height as i32)
    }

    /// 宽（浮点，方便与归一化坐标相乘）。
    pub fn width_f(self) -> f64 {
        self.width as f64
    }

    /// 高（浮点）。
    pub fn height_f(self) -> f64 {
        self.height as f64
    }
}

/// 单台显示器（`displaySchema`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Display {
    /// 物理边界。
    pub bounds: Rect,
    /// 工作区（不含任务栏）。
    pub work_area: Rect,
    /// 是否主屏。
    pub primary: bool,
}

/// 一个桌面图标（`desktopLayoutSchema.icons`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopIcon {
    /// 图标 id（用于按种子取随机数、结果去重）。
    pub id: String,
    /// 显示名。
    pub name: String,
    /// 相对虚拟桌面的左/上/宽/高（像素）。
    pub x: f64,
    /// 上。
    pub y: f64,
    /// 宽。
    pub width: f64,
    /// 高。
    pub height: f64,
    /// 图标图片边长（落地堆叠用）。
    pub image_size: f64,
}

impl DesktopIcon {
    /// 中心 x。
    pub fn center_x(&self) -> f64 {
        self.x + self.width / 2.0
    }

    /// 中心 y。
    pub fn center_y(&self) -> f64 {
        self.y + self.height / 2.0
    }

    /// 归一化中心 x（相对虚拟桌面宽）。
    pub fn normalized_center_x(&self, desktop: &DesktopLayout) -> f64 {
        self.center_x() / desktop.bounds.width_f()
    }

    /// 归一化中心 y（相对虚拟桌面高）。
    pub fn normalized_center_y(&self, desktop: &DesktopLayout) -> f64 {
        self.center_y() / desktop.bounds.height_f()
    }
}

/// 桌面布局快照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopLayout {
    /// 虚拟桌面边界（所有显示器并集）。
    pub bounds: Rect,
    /// 主屏边界。
    pub primary: Rect,
    /// 各显示器。
    pub displays: Vec<Display>,
    /// 桌面图标当前是否可见。
    pub icons_visible: bool,
    /// 图标列表。
    pub icons: Vec<DesktopIcon>,
}

impl DesktopLayout {
    /// 编辑测试/无布局时使用的默认值（`emptyDesktop`，编辑器在桌面刷新前的占位）。
    pub fn empty() -> Self {
        Self {
            bounds: Rect::new(0, 0, 1920, 1080),
            primary: Rect::new(0, 0, 1920, 1080),
            displays: Vec::new(),
            icons_visible: true,
            icons: Vec::new(),
        }
    }

    /// 主屏工作区（`desktop.displays.find(d => d.primary)?.workArea || desktop.primary`）。
    pub fn work_area(&self) -> Rect {
        self.displays
            .iter()
            .find(|display| display.primary)
            .map(|display| display.work_area)
            .unwrap_or(self.primary)
    }

    /// 从契约 JSON 解析（`desktop.layout` 快照；缺省字段按 schema 默认）。
    pub fn from_json(value: &Value) -> Result<Self, EditError> {
        let object = value
            .as_object()
            .ok_or_else(|| EditError::invalid("桌面布局需为对象"))?;
        let bounds =
            rect(object.get("bounds")).ok_or_else(|| EditError::invalid("桌面布局缺少 bounds"))?;
        let primary = rect(object.get("primary"))
            .ok_or_else(|| EditError::invalid("桌面布局缺少 primary"))?;
        let mut displays = Vec::new();
        for display in object
            .get("displays")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let display = display
                .as_object()
                .ok_or_else(|| EditError::invalid("显示器需为对象"))?;
            displays.push(Display {
                bounds: rect(display.get("bounds"))
                    .ok_or_else(|| EditError::invalid("显示器缺少 bounds"))?,
                work_area: rect(display.get("workArea"))
                    .ok_or_else(|| EditError::invalid("显示器缺少 workArea"))?,
                primary: display
                    .get("primary")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            });
        }
        let mut icons = Vec::new();
        for icon in object
            .get("icons")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let icon = icon
                .as_object()
                .ok_or_else(|| EditError::invalid("图标需为对象"))?;
            icons.push(DesktopIcon {
                id: icon
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| EditError::invalid("图标缺少 id"))?
                    .to_string(),
                name: icon
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                x: number_field(icon.get("x"))?,
                y: number_field(icon.get("y"))?,
                width: number_field(icon.get("width"))?,
                height: number_field(icon.get("height"))?,
                image_size: number_field(icon.get("imageSize"))?,
            });
        }
        Ok(Self {
            bounds,
            primary,
            displays,
            icons_visible: object
                .get("iconsVisible")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            icons,
        })
    }
}

fn rect(value: Option<&Value>) -> Option<Rect> {
    let value = value?.as_object()?;
    Some(Rect::new(
        value.get("x")?.as_i64()? as i32,
        value.get("y")?.as_i64()? as i32,
        value.get("width")?.as_i64()? as u32,
        value.get("height")?.as_i64()? as u32,
    ))
}

fn number_field(value: Option<&Value>) -> Result<f64, EditError> {
    value
        .and_then(Value::as_f64)
        .ok_or_else(|| EditError::invalid("图标坐标需为数字"))
}
