//! 主屏 ↔ 虚拟桌面坐标换算（`packages/events/coordinates.ts`）。
//!
//! 旧作品/内置作品允许动作使用 `coordinateSpace: 'primary'`（区域相对主屏归一化）；
//! 场景编译/图标筛选前用 [`resolve_region_action`] 一次性换算到虚拟桌面，之后所有
//! 计算都只认桌面坐标（与 TS 一致：“Convert once at scene compilation”）。
//!
//! `builtin-coordinates.ts` 的旧内置作品修复也在这里：只匹配三套已批准 V1 包的
//! 精确动作载荷（`id`/`trackId` 之外字段全等），绝不猜测任意用户作品的来源。

use serde_json::Value;

use super::layout::{DesktopLayout, Rect};
use super::region::Region;
use super::EditError;

/// 空间动作（`FallAction | ForceFieldAction`）的坐标空间。
pub fn coordinate_space(action: &Value) -> Option<&str> {
    action.get("coordinateSpace").and_then(Value::as_str)
}

/// `regionBounds(action, desktop)`：动作坐标空间对应的物理边界。
pub fn region_bounds(action: &Value, desktop: &DesktopLayout) -> Rect {
    if coordinate_space(action) == Some("primary") {
        desktop.primary
    } else {
        desktop.bounds
    }
}

/// `desktopRegion(action, desktop)`：主屏归一化区域 → 虚拟桌面归一化区域。
pub fn desktop_region(action: &Value, desktop: &DesktopLayout) -> Result<Region, EditError> {
    let region = Region::from_json(action.get("region").unwrap_or(&Value::Null))?;
    if coordinate_space(action) != Some("primary") {
        return Ok(region);
    }
    let bounds = desktop.bounds;
    let primary = desktop.primary;
    // 与 TS 的运算顺序逐项一致（先乘后除，避免浮点结果不同）。
    Ok(Region::new(
        ((primary.x - bounds.x) as f64 + region.x * primary.width_f()) / bounds.width_f(),
        ((primary.y - bounds.y) as f64 + region.y * primary.height_f()) / bounds.height_f(),
        region.width * primary.width_f() / bounds.width_f(),
        region.height * primary.height_f() / bounds.height_f(),
    ))
}

/// `resolveRegionAction(action, desktop)`：把 `primary` 空间动作改写为 `desktop`。
///
/// 非 `primary` 动作原样返回（保持输入对象不变）。
pub fn resolve_region_action(action: &Value, desktop: &DesktopLayout) -> Value {
    if coordinate_space(action) != Some("primary") {
        return action.clone();
    }
    let Ok(region) = desktop_region(action, desktop) else {
        return action.clone();
    };
    let mut resolved = action.clone();
    let object = super::object_mut(&mut resolved);
    object.insert("coordinateSpace".into(), Value::from("desktop"));
    object.insert("region".into(), region.to_json());
    resolved
}

// ---------------------------------------------------------------------------
// 旧内置作品坐标修复（`builtin-coordinates.ts`）
// ---------------------------------------------------------------------------

/// 一套已批准 V1 内置作品的动作载荷（`originals`）。
struct BuiltinOriginal {
    /// 作品 id（V1 包里的 id）。
    id: &'static str,
    /// 该包的规范动作 JSON（数组；`39550603…` 为空）。
    actions: &'static str,
}

/// 三套已批准 V1 包（与 `builtin-coordinates.ts` 的 `originals` 逐字一致）。
const BUILTIN_ORIGINALS: &[BuiltinOriginal] = &[
    BuiltinOriginal {
        id: "8f7330c1-6669-45c4-b5bf-4fa35ac0d3c3",
        actions: include_str!("builtin_originals/8f7330c1.json"),
    },
    BuiltinOriginal {
        id: "50cae988-7b70-441d-9484-e08df837dd59",
        actions: include_str!("builtin_originals/50cae988.json"),
    },
    BuiltinOriginal {
        id: "39550603-81b5-4566-8dc7-18a7b77bda54",
        actions: "[]",
    },
];

/// `signature(action)`：去掉 `id` 与 `trackId` 的动作载荷。
fn signature(action: &Value) -> Value {
    let mut signature = action.as_object().cloned().unwrap_or_default();
    signature.remove("id");
    signature.remove("trackId");
    Value::Object(signature)
}

/// 深比较（`isDeepStrictEqual` 的子集：对象键顺序无关）。
pub fn deep_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(left), Value::Bool(right)) => left == right,
        // JS 只有一种 number：`0 === 0.0`，因此按数值比较。
        (Value::Number(left), Value::Number(right)) => match (left.as_f64(), right.as_f64()) {
            (Some(left), Some(right)) => left == right,
            _ => false,
        },
        (Value::String(left), Value::String(right)) => left == right,
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|(left, right)| deep_equal(left, right))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left.iter().all(|(key, value)| {
                    right
                        .get(key)
                        .map(|other| deep_equal(value, other))
                        .unwrap_or(false)
                })
        }
        _ => false,
    }
}

/// `repairBuiltinCoordinates(spec)`：三套旧内置作品的主屏区域换成桌面区域。
///
/// 只对 `icons-fall` / `force-field`、未显式声明 `coordinateSpace`、且载荷与该包
/// 规范动作完全一致的动作生效；返回新对象（无改动时返回输入克隆）。
pub fn repair_builtin_coordinates(spec: &Value) -> Value {
    let id = spec.get("id").and_then(Value::as_str).unwrap_or_default();
    let Some(original) = BUILTIN_ORIGINALS.iter().find(|entry| entry.id == id) else {
        return spec.clone();
    };
    let canonical: Vec<Value> = serde_json::from_str(original.actions).unwrap_or_default();
    let Some(actions) = spec.get("actions").and_then(Value::as_array) else {
        return spec.clone();
    };
    let mut changed = false;
    let repaired = actions
        .iter()
        .map(|action| {
            let kind = action
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if (kind != "icons-fall" && kind != "force-field")
                || action.get("coordinateSpace").is_some()
            {
                return action.clone();
            }
            let action_signature = signature(action);
            if !canonical
                .iter()
                .any(|candidate| deep_equal(&signature(candidate), &action_signature))
            {
                return action.clone();
            }
            let Ok(region) = Region::from_json(action.get("region").unwrap_or(&Value::Null)) else {
                return action.clone();
            };
            let left = ((region.x - 0.5) * 2.0).max(0.0);
            let right = ((region.x + region.width - 0.5) * 2.0).min(1.0);
            let mut repaired = action.clone();
            let object = super::object_mut(&mut repaired);
            object.insert("coordinateSpace".into(), Value::from("primary"));
            object.insert(
                "region".into(),
                Region::new(left, region.y, right - left, region.height).to_json(),
            );
            changed = true;
            repaired
        })
        .collect::<Vec<_>>();
    if !changed {
        return spec.clone();
    }
    let mut repaired_spec = spec.clone();
    super::object_mut(&mut repaired_spec).insert("actions".into(), Value::Array(repaired));
    repaired_spec
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::editing::layout::{Display, Rect};
    use serde_json::json;

    fn desktop() -> DesktopLayout {
        DesktopLayout {
            bounds: Rect::new(-1920, 0, 4480, 1440),
            primary: Rect::new(0, 0, 2560, 1440),
            displays: vec![Display {
                bounds: Rect::new(-1920, 0, 1920, 1440),
                work_area: Rect::new(-1920, 0, 1920, 1400),
                primary: false,
            }],
            icons_visible: true,
            icons: Vec::new(),
        }
    }

    #[test]
    fn primary_region_maps_to_desktop_region() {
        let action = json!({ "region": { "x": 0.0, "y": 0.0, "width": 1.0, "height": 1.0 }, "coordinateSpace": "primary" });
        let region = desktop_region(&action, &desktop()).unwrap();
        assert_eq!(region.x, (0.0 - (-1920.0) + 0.0) / 4480.0);
        assert_eq!(region.width, 1.0 * 2560.0 / 4480.0);
        assert_eq!(region.height, 1.0 * 1440.0 / 1440.0);
        let resolved = resolve_region_action(&action, &desktop());
        assert_eq!(resolved["coordinateSpace"], json!("desktop"));
        assert_eq!(resolved["region"]["width"], json!(2560.0 / 4480.0));
    }

    #[test]
    fn desktop_action_is_untouched() {
        let action = json!({ "region": { "x": 0.1, "y": 0.2, "width": 0.3, "height": 0.4 } });
        assert_eq!(resolve_region_action(&action, &desktop()), action);
    }

    #[test]
    fn region_bounds_follows_coordinate_space() {
        let desktop = desktop();
        let primary = json!({ "coordinateSpace": "primary" });
        assert_eq!(region_bounds(&primary, &desktop), desktop.primary);
        assert_eq!(region_bounds(&json!({}), &desktop), desktop.bounds);
    }

    #[test]
    fn repairs_known_builtin_payload_only() {
        let action = json!({
            "id": "5f33f4f0-3572-4613-bcc2-e1d0cbbc16a9",
            "atMs": 4734,
            "trackId": "794b23a7-d75c-4340-a0d4-2ecb0a427109",
            "kind": "force-field",
            "durationMs": 1000,
            "region": { "x": 0.5, "y": 0.0, "width": 0.5, "height": 1.0 },
            "shape": "rectangle",
            "forceType": "repel",
            "strength": 4,
            "angleDeg": 0,
            "center": { "x": 0.5, "y": 0.5 },
            "feather": 0.2,
            "damping": 4
        });
        let spec = json!({
            "id": "8f7330c1-6669-45c4-b5bf-4fa35ac0d3c3",
            "actions": [action.clone()]
        });
        let repaired = repair_builtin_coordinates(&spec);
        assert_eq!(repaired["actions"][0]["coordinateSpace"], json!("primary"));
        assert_eq!(repaired["actions"][0]["region"]["x"], json!(0));
        assert_eq!(repaired["actions"][0]["region"]["width"], json!(1));

        // 不同 id 的作品 + 同载荷：不受影响。
        let untouched = repair_builtin_coordinates(&json!({ "id": "other", "actions": [action] }));
        assert!(untouched["actions"][0].get("coordinateSpace").is_none());

        // 同 id 但载荷被改过：不受影响。
        let edited = json!({
            "id": "8f7330c1-6669-45c4-b5bf-4fa35ac0d3c3",
            "actions": [{
                "id": "5f33f4f0-3572-4613-bcc2-e1d0cbbc16a9", "atMs": 4734,
                "kind": "force-field", "durationMs": 999,
                "region": { "x": 0.5, "y": 0.0, "width": 0.5, "height": 1.0 },
                "shape": "rectangle", "forceType": "repel", "strength": 4,
                "angleDeg": 0, "center": { "x": 0.5, "y": 0.5 }, "feather": 0.2, "damping": 4
            }]
        });
        assert!(repair_builtin_coordinates(&edited)["actions"][0]
            .get("coordinateSpace")
            .is_none());
    }
}
