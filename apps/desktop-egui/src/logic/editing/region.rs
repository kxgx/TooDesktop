//! 可视化区域编辑（`packages/events/region-editing.ts`）。
//!
//! 区域一律是**轮廓归一化**坐标（`{x,y,width,height}`，0..1）；`viewRegion` 负责把
//! 物理像素的“可见范围”换算成归一化区域，`initialRegion` 生成包含第一个可见图标的
//! 初始框，`transformRegion` 处理移动与八个缩放手柄（带最小尺寸与越界夹取）。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::layout::{DesktopLayout, Rect};
use super::{number, EditError};

/// 归一化矩形（`regionSchema`；`x/y` 0..1，`width/height` 正数且不超界）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Region {
    /// 左。
    pub x: f64,
    /// 上。
    pub y: f64,
    /// 宽。
    pub width: f64,
    /// 高。
    pub height: f64,
}

impl Region {
    /// 构造。
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// 全屏区域（`createAction` 的默认值）。
    pub const fn full() -> Self {
        Self::new(0.0, 0.0, 1.0, 1.0)
    }

    /// 区域右边缘。
    pub fn right(&self) -> f64 {
        self.x + self.width
    }

    /// 区域下边缘。
    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }

    /// 从 JSON 解析（缺失/类型错误 → `Err`）。
    pub fn from_json(value: &Value) -> Result<Self, EditError> {
        let object = value
            .as_object()
            .ok_or_else(|| EditError::invalid("区域需为对象"))?;
        let read = |key: &str| {
            object
                .get(key)
                .and_then(Value::as_f64)
                .ok_or_else(|| EditError::invalid(format!("区域缺少 {key}")))
        };
        Ok(Self {
            x: read("x")?,
            y: read("y")?,
            width: read("width")?,
            height: read("height")?,
        })
    }

    /// 写成 JSON（整数值写法与 `JSON.stringify` 一致）。
    pub fn to_json(self) -> Value {
        serde_json::json!({
            "x": number(self.x),
            "y": number(self.y),
            "width": number(self.width),
            "height": number(self.height),
        })
    }

    /// 是否满足 `regionSchema` 的数值/越界约束（含 `1.000001` 容差）。
    pub fn is_valid(self) -> bool {
        let finite = |value: f64| value.is_finite();
        if !(finite(self.x) && finite(self.y) && finite(self.width) && finite(self.height)) {
            return false;
        }
        if !(0.0..=1.0).contains(&self.x) || !(0.0..=1.0).contains(&self.y) {
            return false;
        }
        if self.width <= 0.0 || self.width > 1.0 || self.height <= 0.0 || self.height > 1.0 {
            return false;
        }
        self.right() <= 1.000001 && self.bottom() <= 1.000001
    }
}

/// `clamp(n, min, max)`。
fn clamp(value: f64, min: f64, max: f64) -> f64 {
    max.min(value.max(min))
}

/// 区域缩放手柄（`'move' | 'n' | 's' | 'e' | 'w' | 'nw' | 'ne' | 'sw' | 'se'`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionHandle {
    /// 整体移动。
    Move,
    /// 上边。
    North,
    /// 下边。
    South,
    /// 右边。
    East,
    /// 左边。
    West,
    /// 左上。
    NorthWest,
    /// 右上。
    NorthEast,
    /// 左下。
    SouthWest,
    /// 右下。
    SouthEast,
}

impl RegionHandle {
    /// 全部手柄（顺序与 TS 联合类型一致）。
    pub const ALL: [RegionHandle; 9] = [
        RegionHandle::Move,
        RegionHandle::North,
        RegionHandle::South,
        RegionHandle::East,
        RegionHandle::West,
        RegionHandle::NorthWest,
        RegionHandle::NorthEast,
        RegionHandle::SouthWest,
        RegionHandle::SouthEast,
    ];

    /// 字符串形式（与前端 `RegionHandle` 一致）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::North => "n",
            Self::South => "s",
            Self::East => "e",
            Self::West => "w",
            Self::NorthWest => "nw",
            Self::NorthEast => "ne",
            Self::SouthWest => "sw",
            Self::SouthEast => "se",
        }
    }

    /// 解析（未知 → `None`）。
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "move" => Self::Move,
            "n" => Self::North,
            "s" => Self::South,
            "e" => Self::East,
            "w" => Self::West,
            "nw" => Self::NorthWest,
            "ne" => Self::NorthEast,
            "sw" => Self::SouthWest,
            "se" => Self::SouthEast,
            _ => return None,
        })
    }

    /// `handle.includes('w')` 等价（只对多字符手柄有意义）。
    fn includes_w(self) -> bool {
        matches!(self, Self::West | Self::NorthWest | Self::SouthWest)
    }

    /// `handle.includes('e')` 等价。
    fn includes_e(self) -> bool {
        matches!(self, Self::East | Self::NorthEast | Self::SouthEast)
    }

    /// `handle.includes('n')` 等价。
    fn includes_n(self) -> bool {
        matches!(self, Self::North | Self::NorthWest | Self::NorthEast)
    }

    /// `handle.includes('s')` 等价。
    fn includes_s(self) -> bool {
        matches!(self, Self::South | Self::SouthWest | Self::SouthEast)
    }
}

/// `viewRegion(bounds, view)`：把物理可见范围换算成相对虚拟桌面的归一化区域。
pub fn view_region(bounds: Rect, view: Rect) -> Region {
    Region::new(
        (view.x - bounds.x) as f64 / bounds.width_f(),
        (view.y - bounds.y) as f64 / bounds.height_f(),
        view.width as f64 / bounds.width_f(),
        view.height as f64 / bounds.height_f(),
    )
}

/// `initialRegion(desktop, view)`：给新插入的动作一个包含第一个可见图标的明显区域；
/// 已有草稿保持作者写好的区域不变。
pub fn initial_region(desktop: &DesktopLayout, view: Rect) -> Region {
    let visible = view_region(desktop.bounds, view);
    let mut icons = desktop
        .icons
        .iter()
        .filter(|icon| {
            let x = icon.normalized_center_x(desktop);
            let y = icon.normalized_center_y(desktop);
            x >= visible.x
                && x <= visible.x + visible.width
                && y >= visible.y
                && y <= visible.y + visible.height
        })
        .collect::<Vec<_>>();
    // `sort((a, b) => a.x - b.x || a.y - b.y)`：稳定排序。
    icons.sort_by(|left, right| {
        left.x
            .partial_cmp(&right.x)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(
                left.y
                    .partial_cmp(&right.y)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
    });
    let width = visible.width * 0.32;
    let height = visible.height * 0.76;
    let (x, y) = match icons.first() {
        Some(first) => (
            first.normalized_center_x(desktop) - visible.width * 0.035,
            first.normalized_center_y(desktop) - visible.height * 0.06,
        ),
        None => (
            visible.x + visible.width * 0.12,
            visible.y + visible.height * 0.12,
        ),
    };
    Region::new(
        clamp(x, visible.x, visible.x + visible.width - width),
        clamp(y, visible.y, visible.y + visible.height - height),
        width,
        height,
    )
}

/// `transformRegion(region, handle, dx, dy, minWidth, minHeight)`：移动或缩放并夹取。
pub fn transform_region(
    region: Region,
    handle: RegionHandle,
    dx: f64,
    dy: f64,
    min_width: f64,
    min_height: f64,
) -> Region {
    if handle == RegionHandle::Move {
        return Region::new(
            clamp(region.x + dx, 0.0, 1.0 - region.width),
            clamp(region.y + dy, 0.0, 1.0 - region.height),
            region.width,
            region.height,
        );
    }
    let min_width = region.width.min(min_width);
    let min_height = region.height.min(min_height);
    let mut left = region.x;
    let mut right = left + region.width;
    let mut top = region.y;
    let mut bottom = top + region.height;
    if handle.includes_w() {
        left = clamp(left + dx, 0.0, right - min_width);
    }
    if handle.includes_e() {
        right = clamp(right + dx, left + min_width, 1.0);
    }
    if handle.includes_n() {
        top = clamp(top + dy, 0.0, bottom - min_height);
    }
    if handle.includes_s() {
        bottom = clamp(bottom + dy, top + min_height, 1.0);
    }
    Region::new(left, top, right - left, bottom - top)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::editing::layout::{DesktopIcon, Display};

    fn layout() -> DesktopLayout {
        DesktopLayout {
            bounds: Rect::new(-1920, 0, 4480, 1440),
            primary: Rect::new(0, 0, 2560, 1440),
            displays: vec![
                Display {
                    bounds: Rect::new(-1920, 0, 1920, 1440),
                    work_area: Rect::new(-1920, 0, 1920, 1400),
                    primary: false,
                },
                Display {
                    bounds: Rect::new(0, 0, 2560, 1440),
                    work_area: Rect::new(0, 0, 2560, 1400),
                    primary: true,
                },
            ],
            icons_visible: true,
            icons: vec![DesktopIcon {
                id: "first".into(),
                name: "first".into(),
                x: 1940.0,
                y: 20.0,
                width: 70.0,
                height: 80.0,
                image_size: 48.0,
            }],
        }
    }

    #[test]
    fn view_region_maps_primary_after_negative_secondary() {
        let bounds = Rect::new(-1920, -200, 4480, 1640);
        let primary = Rect::new(0, 0, 2560, 1440);
        let region = view_region(bounds, primary);
        // 归一化坐标映回虚拟桌面后应等于主屏位置。
        assert!((region.x * 4480.0 + (-1920.0) - 0.0).abs() < 1e-9);
        assert!((region.y * 1640.0 + (-200.0) - 0.0).abs() < 1e-9);
        assert!((region.width * 4480.0 - 2560.0).abs() < 1e-9);
        assert!(region.is_valid());
    }

    #[test]
    fn initial_region_contains_first_visible_icon() {
        let desktop = layout();
        let region = initial_region(&desktop, desktop.primary);
        let x = 1975.0 / 4480.0;
        let y = 60.0 / 1440.0;
        assert!(x >= region.x && x <= region.right());
        assert!(y >= region.y && y <= region.bottom());
        assert!(region.width < 2560.0 / 4480.0);
        assert!(region.is_valid());
    }

    #[test]
    fn move_clamps_without_resizing() {
        let moved = transform_region(
            Region::new(0.2, 0.3, 0.4, 0.5),
            RegionHandle::Move,
            2.0,
            -2.0,
            0.001,
            0.001,
        );
        assert_eq!(moved, Region::new(0.6, 0.0, 0.4, 0.5));
    }

    #[test]
    fn all_handles_stay_positive_and_inside() {
        let region = Region::new(0.2, 0.3, 0.4, 0.5);
        for handle in RegionHandle::ALL {
            for delta in [-2.0, 2.0] {
                let next = transform_region(region, handle, delta, delta, 0.02, 0.02);
                assert!(next.is_valid(), "{handle:?} {delta} -> {next:?}");
                assert!(next.width >= 0.02 - 1e-9);
                assert!(next.height >= 0.02 - 1e-9);
            }
        }
    }
}
