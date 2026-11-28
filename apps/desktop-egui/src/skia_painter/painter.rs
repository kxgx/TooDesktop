//! 图元画笔：把「逻辑像素（CSS px）+ DPI」翻译成 Skia 的设备像素绘制调用。
//!
//! 单位约定：**所有入参是逻辑像素**（1600×1000 的参考窗口），内部乘 `dpi`（125% → 1.25）
//! 得到设备像素（2000×1250）。这与参考图 `docs/pixel-ref/*.png` 的比例一致：
//! 逻辑 1600×1000 × 1.25 = 设备 2000×1250。
//!
//! 与 Chromium（Blink）语义对齐的部分：
//! - 圆角矩形支持 4 个角独立半径（CSS `border-radius` 四值）；
//! - 描边为**内描边**（CSS `border` 是 border-box 内侧），用「外 rrect − 内 rrect」的
//!   even-odd 环带实现，1 物理像素边即 1px 环带；
//! - 文字按基线绘制（Blink 的 `baseline` 公式由 [`Painter::text_block`] 复用
//!   `settings_models::baseline`），支持字号/字重/颜色/左中右对齐/行高/字距；
//! - 文字逐字形定位（亚像素 x 交给 Skia 量化到 1/4），与 Chromium GPU 文本一致。
//!
//! 保存/裁剪是显式的 Skia 风格（`save`/`restore`/`clip_*`），屏幕迁移时与
//! egui 的 `painter.with_clip_rect` 一一对应（映射表见报告）。

use egui::Color32;
use skia_safe::{
    Canvas, ClipOp, Color, Data, GlyphId, ImageInfo, Paint, PaintCap, PaintJoin, PaintStyle, Path,
    PathBuilder, PathDirection, PathFillType, Point, RRect, Rect, Vector,
};

use super::fonts::{self, TextConfig, Weight};

/// 逻辑像素矩形。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub fn xywh(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// 左上 / 右下（CSS 常用的 ltrb 写法，`right`/`bottom` 为开区间边界）。
    pub fn ltrb(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            x: left,
            y: top,
            w: right - left,
            h: bottom - top,
        }
    }

    pub fn from_egui(r: egui::Rect) -> Self {
        Self::ltrb(r.min.x, r.min.y, r.max.x, r.max.y)
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    fn dev(&self, dpi: f32) -> Rect {
        Rect::from_xywh(self.x * dpi, self.y * dpi, self.w * dpi, self.h * dpi)
    }
}

/// 四角独立半径（逻辑像素；CSS 顺序：左上、右上、右下、左下）。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Corners {
    pub tl: f32,
    pub tr: f32,
    pub br: f32,
    pub bl: f32,
}

impl Corners {
    pub fn all(r: f32) -> Self {
        Self {
            tl: r,
            tr: r,
            br: r,
            bl: r,
        }
    }

    /// `border-radius: 999px` 的等价：取短边一半（胶囊）。
    pub fn capsule(rect: RectF) -> Self {
        Self::all(rect.w.min(rect.h) / 2.0)
    }

    fn scaled(&self, dpi: f32) -> [f32; 4] {
        [self.tl * dpi, self.tr * dpi, self.br * dpi, self.bl * dpi]
    }
}

fn to_skia_color(c: Color32) -> Color {
    Color::from_argb(c.a(), c.r(), c.g(), c.b())
}

/// lucide 图标 SVG 路径表（与 egui 侧共用 `assets/icons.json`）。
fn icon_svg(name: &str) -> Option<&'static str> {
    static ICONS: std::sync::OnceLock<std::collections::HashMap<String, String>> =
        std::sync::OnceLock::new();
    let map = ICONS.get_or_init(|| {
        let value: serde_json::Value =
            serde_json::from_str(include_str!("../../assets/icons.json"))
                .expect("icons.json 必须可解析");
        let mut out = std::collections::HashMap::new();
        for (name, paths) in value.as_object().expect("icons.json 顶层为对象") {
            // 一个图标可能由多条子路径组成（lucide 的 `__iconNode` 是多个 <path>）。
            // 每条 <path> 在 SVG 里都是**独立的当前点 (0,0)**，而 icons.json 把它们的 `d`
            // 拼成一个字符串交给 Skia `Path::from_svg`（单一当前点）。若某条 `d` 以相对
            // `m` 开头（如 lucide Download 的 `m7 10 5 5 5-5`），拼接后会相对上一条路径
            // 的终点偏移——实测箭头被移到托盘下方。这里在每条子路径前插入绝对 `M0 0`
            // 复位当前点，等价于独立 <path> 语义。
            let d = paths
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|p| p["d"].as_str())
                        .collect::<Vec<_>>()
                        .join(" M0 0 ")
                })
                .unwrap_or_default();
            out.insert(name.clone(), d);
        }
        out
    });
    if crate::mem_profile::enabled() {
        let bytes: usize = map.iter().map(|(k, v)| k.len() + v.len()).sum();
        eprintln!(
            "[mem] icon svg table: {} icons, ~{:.2} MiB strings",
            map.len(),
            bytes as f64 / (1024.0 * 1024.0)
        );
    }
    map.get(name).map(|s| s.as_str())
}

/// 圆角矩形 → Skia `RRect`（设备像素，半径按短边一半夹取，与 CSS 一致）。
fn rrect(rect: Rect, radii: [f32; 4]) -> RRect {
    let max_r = rect.width().min(rect.height()) / 2.0;
    let [tl, tr, br, bl] = radii.map(|r| r.clamp(0.0, max_r));
    let v = |r: f32| Vector::new(r, r);
    RRect::new_rect_radii(rect, &[v(tl), v(tr), v(br), v(bl)])
}

/// Skia 画笔（一次绘制会话绑定一个 `SkCanvas`；Skia 的 `Canvas` 是内部可变句柄）。
pub struct Painter<'a> {
    canvas: &'a Canvas,
    dpi: f32,
    text_cfg: TextConfig,
    opacity: f32,
    depth: usize,
}

impl<'a> Painter<'a> {
    pub fn new(canvas: &'a Canvas, dpi: f32) -> Self {
        Self {
            canvas,
            dpi,
            text_cfg: TextConfig::from_env(),
            opacity: 1.0,
            depth: 0,
        }
    }

    /// 覆盖文字渲染参数（验证卡用来扫描 hinting/edging/相位）。
    pub fn with_text_config(mut self, cfg: TextConfig) -> Self {
        self.text_cfg = cfg;
        self
    }

    pub fn text_config(&self) -> TextConfig {
        self.text_cfg
    }

    pub fn set_text_config(&mut self, cfg: TextConfig) {
        self.text_cfg = cfg;
    }

    pub fn dpi(&self) -> f32 {
        self.dpi
    }

    pub fn canvas(&self) -> &Canvas {
        self.canvas
    }

    /// 铺满矩形（不透明色）。GPU surface 一般以 `clear` 开始一帧。
    pub fn clear(&mut self, color: Color32) {
        self.canvas.clear(to_skia_color(color));
    }

    // ---- 状态 ----

    pub fn save(&mut self) {
        self.canvas.save();
        self.depth += 1;
    }

    pub fn restore(&mut self) {
        if self.depth > 0 {
            self.canvas.restore();
            self.depth -= 1;
        }
    }

    /// 设置后续绘制的整体不透明度（0..=1，乘到每个图元的 alpha 上）。
    pub fn set_opacity(&mut self, opacity: f32) {
        self.opacity = opacity.clamp(0.0, 1.0);
    }

    pub fn opacity(&self) -> f32 {
        self.opacity
    }

    fn paint(&self, color: Color32, style: PaintStyle) -> Paint {
        let mut p = Paint::default();
        p.set_anti_alias(true);
        p.set_style(style);
        let a = (color.a() as f32 * self.opacity).round().clamp(0.0, 255.0) as u8;
        p.set_color(to_skia_color(Color32::from_rgba_unmultiplied(
            color.r(),
            color.g(),
            color.b(),
            a,
        )));
        p
    }

    // ---- 裁剪 ----

    pub fn clip_rect(&mut self, rect: RectF) {
        self.canvas
            .clip_rect(rect.dev(self.dpi), ClipOp::Intersect, true);
    }

    /// 以**设备像素**裁剪（验证卡的 tile 边界是整设备像素，必须精确对齐、不做 AA）。
    pub fn clip_rect_device(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) {
        self.canvas.clip_rect(
            Rect::from_ltrb(x0 as f32, y0 as f32, x1 as f32, y1 as f32),
            ClipOp::Intersect,
            false,
        );
    }

    pub fn clip_rrect(&mut self, rect: RectF, corners: Corners) {
        let rr = rrect(rect.dev(self.dpi), corners.scaled(self.dpi));
        self.canvas.clip_rrect(rr, ClipOp::Intersect, true);
    }

    // ---- 形状 ----

    pub fn fill_rect(&mut self, rect: RectF, color: Color32) {
        let p = self.paint(color, PaintStyle::Fill);
        self.canvas.draw_rect(rect.dev(self.dpi), &p);
    }

    pub fn fill_rrect(&mut self, rect: RectF, corners: Corners, color: Color32) {
        let p = self.paint(color, PaintStyle::Fill);
        self.canvas
            .draw_rrect(rrect(rect.dev(self.dpi), corners.scaled(self.dpi)), &p);
    }

    /// 内描边圆角矩形（CSS `border` 语义：描边完全落在 border-box 内侧）。
    pub fn stroke_rrect(&mut self, rect: RectF, corners: Corners, width: f32, color: Color32) {
        let dpi = self.dpi;
        let outer = rect.dev(dpi);
        let w = width * dpi;
        if w <= 0.0 || outer.is_empty() {
            return;
        }
        let inner = Rect::from_ltrb(
            outer.left + w,
            outer.top + w,
            outer.right - w,
            outer.bottom - w,
        );
        if inner.width() <= 0.0 || inner.height() <= 0.0 {
            self.fill_rrect(rect, corners, color);
            return;
        }
        let outer_rr = rrect(outer, corners.scaled(dpi));
        let inner_rr = rrect(inner, corners.scaled(dpi).map(|r| (r - w).max(0.0)));
        let mut builder = PathBuilder::new();
        builder.add_rrect(&outer_rr, PathDirection::CW, None);
        builder.add_rrect(&inner_rr, PathDirection::CW, None);
        let mut path = builder.detach();
        path.set_fill_type(PathFillType::EvenOdd);
        let p = self.paint(color, PaintStyle::Fill);
        self.canvas.draw_path(&path, &p);
    }

    pub fn stroke_rect(&mut self, rect: RectF, width: f32, color: Color32) {
        self.stroke_rrect(rect, Corners::default(), width, color);
    }

    /// 内描边的另一种实现（标定用）：先用边框色填满整个 border-box，再用 `inner_fill`
    /// 填充内圆角矩形。等价于「不透明背景 + 边框」在 Chromium 里的两次覆盖绘制，
    /// 圆弧处的覆盖率舍入与 even-odd 环带不同。
    pub fn border_rrect_over(
        &mut self,
        rect: RectF,
        corners: Corners,
        width: f32,
        border: Color32,
        inner_fill: Color32,
    ) {
        self.fill_rrect(rect, corners, border);
        let w = width;
        let inner = RectF::ltrb(rect.x + w, rect.y + w, rect.right() - w, rect.bottom() - w);
        if inner.w <= 0.0 || inner.h <= 0.0 {
            return;
        }
        let inner_corners = Corners {
            tl: (corners.tl - w).max(0.0),
            tr: (corners.tr - w).max(0.0),
            br: (corners.br - w).max(0.0),
            bl: (corners.bl - w).max(0.0),
        };
        self.fill_rrect(inner, inner_corners, inner_fill);
    }

    pub fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, color: Color32) {
        let p = self.paint(color, PaintStyle::Fill);
        self.canvas
            .draw_circle(Point::new(cx * self.dpi, cy * self.dpi), r * self.dpi, &p);
    }

    /// 内描边圆（描边在圆内侧，对应 CSS 圆形元素的 border）。
    pub fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, width: f32, color: Color32) {
        let w = width * self.dpi;
        if w <= 0.0 || r * self.dpi <= w / 2.0 {
            return;
        }
        let mut p = self.paint(color, PaintStyle::Stroke);
        p.set_stroke_width(w);
        self.canvas.draw_circle(
            Point::new(cx * self.dpi, cy * self.dpi),
            r * self.dpi - w / 2.0,
            &p,
        );
    }

    /// 胶囊（`border-radius: 999px`）。
    pub fn fill_capsule(&mut self, rect: RectF, color: Color32) {
        self.fill_rrect(rect, Corners::capsule(rect), color);
    }

    pub fn stroke_capsule(&mut self, rect: RectF, width: f32, color: Color32) {
        self.stroke_rrect(rect, Corners::capsule(rect), width, color);
    }

    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, color: Color32) {
        let mut p = self.paint(color, PaintStyle::Stroke);
        p.set_stroke_width(width * self.dpi);
        p.set_stroke_cap(PaintCap::Butt);
        self.canvas.draw_line(
            Point::new(x0 * self.dpi, y0 * self.dpi),
            Point::new(x1 * self.dpi, y1 * self.dpi),
            &p,
        );
    }

    /// 填充多边形（对应 egui 的 `Shape::convex_polygon`，如头像剪影）。
    pub fn fill_polygon(&mut self, points: &[(f32, f32)], color: Color32) {
        if points.len() < 3 {
            return;
        }
        let mut builder = PathBuilder::new();
        builder.move_to((points[0].0 * self.dpi, points[0].1 * self.dpi));
        for (x, y) in &points[1..] {
            builder.line_to((x * self.dpi, y * self.dpi));
        }
        builder.close();
        let path = builder.detach();
        let p = self.paint(color, PaintStyle::Fill);
        self.canvas.draw_path(&path, &p);
    }

    /// 圆头折线/路径描边（lucide 图标：圆头圆角，线宽 1.65×scale）。
    pub fn stroke_polyline(&mut self, points: &[(f32, f32)], width: f32, color: Color32) {
        if points.len() < 2 {
            return;
        }
        let mut p = self.paint(color, PaintStyle::Stroke);
        p.set_stroke_width(width * self.dpi);
        p.set_stroke_cap(PaintCap::Round);
        p.set_stroke_join(PaintJoin::Round);
        let mut builder = PathBuilder::new();
        builder.move_to((points[0].0 * self.dpi, points[0].1 * self.dpi));
        for (x, y) in &points[1..] {
            builder.line_to((x * self.dpi, y * self.dpi));
        }
        let path = builder.detach();
        self.canvas.draw_path(&path, &p);
    }

    // ---- 图标（lucide SVG 路径，同 Chromium 的 SVG 语义）----

    /// 绘制 lucide 图标：`x`/`y` 为 24×24 viewBox 的左上角（逻辑像素），
    /// `size` 为 CSS 尺寸，`stroke-width` 固定 1.65（与 egui 侧、参考图一致）。
    ///
    /// 与 egui 侧的「折线 + 顶点圆」不同，这里把 SVG `d` 原样解析成 Skia `Path`
    /// 并按 SVG 变换（viewBox 24 → size）描边——与 Chromium 渲染 lucide SVG 的路径完全同源。
    pub fn icon(&mut self, name: &str, x: f32, y: f32, size: f32, color: Color32) {
        self.icon_stroked(name, x, y, size, 1.65, color);
    }

    /// 与 [`Painter::icon`] 相同，但可指定 SVG 用户单位的描边宽度（标定用）。
    ///
    /// Chromium 对 lucide SVG 的 CSS 计算值是 `stroke-width: 1.65px`（用户单位，
    /// 随 24→size 的 viewBox 变换缩放）；1.65 是正常绘制值。
    pub fn icon_stroked(
        &mut self,
        name: &str,
        x: f32,
        y: f32,
        size: f32,
        stroke_width: f32,
        color: Color32,
    ) {
        let Some(d) = icon_svg(name) else {
            return;
        };
        let Some(path) = Path::from_svg(d) else {
            return;
        };
        let mut p = self.paint(color, PaintStyle::Stroke);
        // 线宽写在 local（24 单位）坐标系里，随 CTM 一起缩放（SVG stroke-width 语义）。
        p.set_stroke_width(stroke_width);
        p.set_stroke_cap(PaintCap::Round);
        p.set_stroke_join(PaintJoin::Round);
        let scale = size * self.dpi / 24.0;
        self.canvas.save();
        self.canvas.translate((x * self.dpi, y * self.dpi));
        self.canvas.scale((scale, scale));
        self.canvas.draw_path(&path, &p);
        self.canvas.restore();
    }

    // ---- 图片 ----

    /// 绘制 RGBA8（非预乘）位图。`rect` 为目标矩形，按 1:1 设备像素绘制
    /// （`image_w`/`image_h` 为源图尺寸；非 1:1 时由 Skia 采样）。
    pub fn image_rgba(
        &mut self,
        rect: RectF,
        image_w: u32,
        image_h: u32,
        rgba: &[u8],
        opacity: f32,
    ) {
        let info = ImageInfo::new(
            (image_w as i32, image_h as i32),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Unpremul,
            None,
        );
        let row_bytes = image_w as usize * 4;
        let Some(image) =
            skia_safe::images::raster_from_data(&info, Data::new_copy(rgba), row_bytes)
        else {
            return;
        };
        let mut p = Paint::default();
        p.set_anti_alias(true);
        let a = (opacity * self.opacity * 255.0).round().clamp(0.0, 255.0) as u8;
        p.set_alpha(a);
        p.set_blend_mode(skia_safe::BlendMode::SrcOver);
        self.canvas
            .draw_image_rect(image, None, rect.dev(self.dpi), &p);
    }

    // ---- 文字 ----

    fn font(&self, size: f32, weight: Weight) -> Option<skia_safe::Font> {
        fonts::font(weight, size * self.dpi, self.text_cfg)
    }

    fn text_paint(&self, color: Color32) -> Paint {
        self.paint(color, PaintStyle::Fill)
    }

    /// 单行文字宽度（逻辑像素），与 [`Painter::text`] 的整形前进量一致
    /// （含 GPOS 字距，见 [`super::fonts::shape`]）。
    pub fn measure(&self, s: &str, size: f32, weight: Weight) -> f32 {
        match super::fonts::shape(weight, size * self.dpi, s, 0.0) {
            Some(shaped) => shaped.width / self.dpi,
            None => 0.0,
        }
    }

    /// 基线处左对齐绘制单行文本（`x` 为左边界，逻辑像素）。
    pub fn text(
        &mut self,
        x: f32,
        baseline: f32,
        s: &str,
        size: f32,
        weight: Weight,
        color: Color32,
    ) {
        self.text_spaced(x, baseline, s, size, weight, color, 0.0);
    }

    /// 带字距（CSS `letter-spacing`，逻辑像素）的基线文本。
    ///
    /// 先用 rustybuzz 整形（HarfBuzz 同源的 GPOS 字距/位置），再逐字形交给 Skia
    /// `draw_glyphs` 光栅化：x 保留分数像素（Skia 量化到 1/4 相位），LCD 边缘不变。
    /// 与 Chromium 的「HarfBuzz 整形 + Skia 绘制」管线一致；实测混排正文的逐字位置
    /// 与参考 DOM 完全吻合（`fonts::shaping_matches_blink_layout`）。
    ///
    /// `SKIA_TEXT_SNAP` 标定模式（`SnapGlyphX::Origin/Advance`）下退回旧的逐字符
    /// `draw_str` 路径，保留标定工具（`--skia-sweep`）的历史行为。
    pub fn text_spaced(
        &mut self,
        x: f32,
        baseline: f32,
        s: &str,
        size: f32,
        weight: Weight,
        color: Color32,
        letter_spacing: f32,
    ) {
        let Some(font) = self.font(size, weight) else {
            return;
        };
        let paint = self.text_paint(color);
        let dpi = self.dpi;
        let y = baseline * dpi;
        if self.text_cfg.snap_glyph_x == fonts::SnapGlyphX::None {
            if let Some(shaped) = fonts::shape(weight, size * dpi, s, letter_spacing * dpi) {
                if shaped.glyphs.is_empty() {
                    return;
                }
                let glyphs: Vec<GlyphId> = shaped.glyphs.iter().map(|g| g.glyph).collect();
                // Blink 把逐字形原点量化到 1/64 **设备像素**（参考图 DOM 实测：所有
                // 字符 x×1.25 都是 1/64 的整数倍）。不量化时连续位置会在 1/8 相位
                // 边界上偶发翻转（时间「:」、长混排个别字）；量化后与 Chromium 同相位。
                const GRID: f32 = 64.0;
                let origin_x = x * dpi;
                let positions: Vec<Point> = shaped
                    .glyphs
                    .iter()
                    .map(|g| {
                        // 量化到 1/64 设备像素（Blink 布局/字形位置的设备网格）。
                        let q = ((origin_x + g.x) * GRID).round() / GRID;
                        Point::new(q - origin_x, g.y)
                    })
                    .collect();
                self.canvas.draw_glyphs_at(
                    &glyphs,
                    positions.as_slice(),
                    (origin_x, y),
                    &font,
                    &paint,
                );
                return;
            }
        }
        // 兼容路径：逐字符 `draw_str`（只用于 `--skia-sweep` 的取整相位扫描）。
        let mut pen = x * dpi;
        let spacing = letter_spacing * dpi;
        let mut buf = [0u8; 4];
        for ch in s.chars() {
            let rs: &str = ch.encode_utf8(&mut buf);
            if !rs.is_empty() {
                let draw_x = self.text_cfg.snap_glyph_x.to_round(pen);
                self.canvas.draw_str(rs, (draw_x, y), &font, &paint);
                let mut adv = font.measure_str(rs, None).0;
                if self.text_cfg.snap_glyph_x.rounds_advance() {
                    adv = adv.round();
                }
                pen += adv + spacing;
            }
        }
    }

    /// 以 `center_x` 为中点居中对齐（时间分隔等）。
    pub fn text_centered(
        &mut self,
        center_x: f32,
        baseline: f32,
        s: &str,
        size: f32,
        weight: Weight,
        color: Color32,
    ) {
        let w = self.measure(s, size, weight);
        self.text(center_x - w / 2.0, baseline, s, size, weight, color);
    }

    /// 以 `right_x` 为右边界右对齐。
    pub fn text_right(
        &mut self,
        right_x: f32,
        baseline: f32,
        s: &str,
        size: f32,
        weight: Weight,
        color: Color32,
    ) {
        let w = self.measure(s, size, weight);
        self.text(right_x - w, baseline, s, size, weight, color);
    }

    /// 多行文本块：`box_top` 为行盒顶（逻辑像素），基线按 Blink 行盒公式逐行推进
    /// （复用 `settings_models::baseline`，含 125% DPI 整像素吸附）。
    pub fn text_block(
        &mut self,
        x: f32,
        box_top: f32,
        line_height: f32,
        lines: &[&str],
        size: f32,
        weight: Weight,
        color: Color32,
    ) {
        for (i, line) in lines.iter().enumerate() {
            let top = box_top + line_height * i as f32;
            let baseline = crate::pixels::baseline(top, line_height, size);
            self.text(x, baseline, line, size, weight, color);
        }
    }
}
