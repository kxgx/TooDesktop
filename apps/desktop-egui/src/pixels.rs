//! 像素几何基线：物理像素吸附 + Blink 行盒基线公式（与画笔实现无关）。
//!
//! 这些函数是「参考图几何」的唯一定义，egui 画笔（`src/egui_pen.rs`，历史对照，已无屏幕使用）
//! 与 Skia 画笔（`src/skia_painter/`，当前全部复刻屏）共用同一套数值，保证两套画笔的画布坐标一致。
//!
//! 坐标系：**1 逻辑点 = 1 CSS 像素**（窗口 1600×1000，125% DPI 下 1 点 = 1.25 物理像素）。

use egui::{Color32, Pos2, Rect};

/// 125% DPI：1 CSS 像素 = 1.25 物理像素。
pub const PHYS: f32 = 1.25;

/// 边框宽度（构建产物实测 0.8 CSS px = 1 物理像素）。
pub const HAIR: f32 = 0.8;

/// CSS 值 → 吸附到物理像素网格后的 CSS 值（Chromium 绘制背景/边框时的像素吸附）。
pub fn snap(v: f32) -> f32 {
    (v * PHYS).round() / PHYS
}

/// 吸附后的矩形（CSS 值进、egui 点出）。Skia 侧用 `RectF::from_egui` 转成逻辑矩形。
pub fn rect_px(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
    Rect::from_min_max(Pos2::new(snap(x0), snap(y0)), Pos2::new(snap(x1), snap(y1)))
}

/// 1 物理像素横线（`x0..x1` 为 CSS 坐标，y 为 CSS 线位置 [y, y+0.8]）。
pub fn hair_h(p: &egui::Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    p.rect_filled(rect_px(x0, y, x1, y + HAIR), 0.0, color);
}

/// 1 物理像素竖线。
pub fn hair_v(p: &egui::Painter, y0: f32, y1: f32, x: f32, color: Color32) {
    p.rect_filled(rect_px(x, y0, x + HAIR, y1), 0.0, color);
}

/// Blink 行盒基线（ascent=1em、descent=0.2em 的 hhea 度量）。
/// Chromium 先把行盒顶边吸附到整物理像素，再加上半行距与 ascent，最后取整物理像素
/// （与参考图实测一致：如页头说明行基线 164/190、dir 558、more 660）。
pub fn baseline(box_top: f32, line_height: f32, size: f32) -> f32 {
    let top_dev = (box_top * PHYS).round();
    let dev = top_dev + (line_height - 1.2 * size) * PHYS / 2.0 + size * PHYS;
    dev.round() / PHYS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_matches_physical_grid() {
        // 125% DPI：每个吸附结果 × 1.25 都是整数。
        for v in [
            0.0, 0.19, 11.1, 43.2, 174.6, 260.7, 546.8, 593.6, 1261.2, 1000.0,
        ] {
            let dev = snap(v) * PHYS;
            assert!(
                (dev - dev.round()).abs() < 1e-3,
                "{v} 吸附后 {dev} 不是整物理像素"
            );
        }
        assert_eq!(snap(546.8), 547.2); // 683.5 → 684 设备像素
        assert_eq!(snap(43.2), 43.2); // 54 设备像素
    }

    #[test]
    fn rect_px_edges_are_device_integers() {
        let r = rect_px(524.0, 174.6, 1284.0, 471.9);
        for v in [r.min.x, r.min.y, r.max.x, r.max.y] {
            let dev = v * PHYS;
            assert!((dev - dev.round()).abs() < 1e-3, "{dev} 不是整物理像素");
        }
    }

    #[test]
    fn baseline_matches_blink_line_box() {
        // Blink：行盒顶边吸附整物理像素后 + 半行距 + ascent(1em)，再取整物理像素。
        assert_eq!(baseline(115.0, 20.8, 13.0), 164.0 / 1.25); // header p 行 1（参考图实测 164）
        assert_eq!(baseline(135.8, 20.8, 13.0), 190.0 / 1.25); // header p 行 2（实测 190）
        assert_eq!(baseline(76.0, 33.0, 22.0), 127.0 / 1.25); // h2
        assert_eq!(baseline(433.1, 18.0, 12.0), 558.0 / 1.25); // dir（实测 558）
        assert_eq!(baseline(510.7, 22.5, 15.0), 660.0 / 1.25); // more summary（实测 660）
    }
}
