//! 主题引擎：从 `docs/theme.json` 解析 colors/typography/spacing/radii/shadows/motion，
//! 全局应用到 egui（视觉、字体、字号、间距）。
//!
//! - `docs/theme.json` 由同事生成；本模块定义解析结构并内置一份最小占位 JSON
//!   （[BUILTIN_THEME_JSON]，即 `theme.sample.json`）保证编译与离线可用。
//! - 字体路径由 theme.json 的 `typography.fonts.sans/mono` 指定，支持 ttf/otf 与
//!   woff2（自动解压为 ttf）；找不到可用字体时回退到内置中文字体候选
//!   （[BUILTIN_FONT_FALLBACKS]，如 Windows 的 `simhei.ttf` / `msyh.ttc`）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// 颜色
// ---------------------------------------------------------------------------

/// 不透明/带透明度颜色，JSON 中以 `"#RRGGBB"` / `"#RRGGBBAA"` 表示。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub fn to_egui(self) -> egui::Color32 {
        egui::Color32::from_rgba_unmultiplied(self.r, self.g, self.b, self.a)
    }

    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        }
    }
}

impl Default for Rgba {
    fn default() -> Self {
        Self::new(0, 0, 0, 255)
    }
}

/// 解析 `"#RGB"` / `"#RRGGBB"` / `"#RRGGBBAA"`（大小写不敏感，允许无 `#`）。
pub fn parse_hex_color(s: &str) -> Result<Rgba, String> {
    let t = s.trim();
    let t = t.strip_prefix('#').unwrap_or(t);
    let digits = t.len();
    let mut vals = [0u8; 4];
    vals[3] = 255;
    let parse_pair = |i: usize| -> Result<u8, String> {
        u8::from_str_radix(&t[i * 2..i * 2 + 2], 16).map_err(|_| format!("非法颜色: {s:?}"))
    };
    match digits {
        3 => {
            let expand = |i: usize| -> Result<u8, String> {
                let c = t[i..i + 1].repeat(2);
                u8::from_str_radix(&c, 16).map_err(|_| format!("非法颜色: {s:?}"))
            };
            vals[0] = expand(0)?;
            vals[1] = expand(1)?;
            vals[2] = expand(2)?;
        }
        4 => {
            for i in 0..4 {
                let c = t[i..i + 1].repeat(2);
                vals[i] = u8::from_str_radix(&c, 16).map_err(|_| format!("非法颜色: {s:?}"))?;
            }
        }
        6 | 8 => {
            for i in 0..digits / 2 {
                vals[i] = parse_pair(i)?;
            }
        }
        _ => return Err(format!("非法颜色: {s:?}（需要 #RRGGBB 或 #RRGGBBAA）")),
    }
    Ok(Rgba::new(vals[0], vals[1], vals[2], vals[3]))
}

fn de_rgba<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Rgba, D::Error> {
    let s = String::deserialize(d)?;
    parse_css_color(&s).ok_or_else(|| serde::de::Error::custom(format!("非法颜色: {s:?}")))
}

fn se_rgba<S: serde::Serializer>(c: &Rgba, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&c.to_hex())
}

/// 解析 CSS 风格颜色：`#RGB/#RGBA/#RRGGBB/#RRGGBBAA`、`rgb()`/`rgba()`。
/// `color-mix()`/`var()` 等无法求值的写法返回 None。
pub fn parse_css_color(s: &str) -> Option<Rgba> {
    let t = s.trim();
    if let Ok(c) = parse_hex_color(t) {
        return Some(c);
    }
    let lower = t.to_ascii_lowercase();
    let inner = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<&str> = inner.split(',').map(|p| p.trim()).collect();
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }
    let channel = |p: &str| -> Option<u8> {
        if let Some(pct) = p.strip_suffix('%') {
            let f: f32 = pct.trim().parse().ok()?;
            Some((f.clamp(0.0, 100.0) * 2.55).round() as u8)
        } else {
            p.trim()
                .parse::<f32>()
                .ok()
                .map(|f| f.clamp(0.0, 255.0) as u8)
        }
    };
    let alpha = |p: &str| -> Option<u8> {
        if let Some(pct) = p.strip_suffix('%') {
            let f: f32 = pct.trim().parse().ok()?;
            Some((f.clamp(0.0, 100.0) * 2.55).round() as u8)
        } else {
            let f: f32 = p.trim().parse().ok()?;
            Some((f.clamp(0.0, 1.0) * 255.0).round() as u8)
        }
    };
    Some(Rgba::new(
        channel(parts[0])?,
        channel(parts[1])?,
        channel(parts[2])?,
        match parts.get(3) {
            Some(a) => alpha(a)?,
            None => 255,
        },
    ))
}

/// 宽松数值：`12` / `12.5` / `"12px"` / `"12.5pt"` / `"50%"` → f32。
pub fn parse_lenient_f32(s: &str) -> Result<f32, String> {
    let t = s.trim();
    let t = t
        .strip_suffix("px")
        .or_else(|| t.strip_suffix("pt"))
        .or_else(|| t.strip_suffix("ms"))
        .or_else(|| t.strip_suffix('%'))
        .unwrap_or(t);
    t.trim()
        .parse::<f32>()
        .map_err(|_| format!("非法数值: {s:?}"))
}

fn f32_from_value(v: &serde_json::Value) -> Result<f32, String> {
    match v {
        serde_json::Value::Number(n) => n
            .as_f64()
            .map(|f| f as f32)
            .ok_or_else(|| format!("非法数值: {v}")),
        serde_json::Value::String(s) => parse_lenient_f32(s),
        _ => Err(format!("非法数值: {v}")),
    }
}

/// 宽松时长（毫秒）：`220` / `"220ms"` / `"0.25s"` / `".12s"` → u32 ms。
pub fn parse_lenient_ms(s: &str) -> Result<u32, String> {
    let t = s.trim();
    if let Some(v) = t.strip_suffix("ms") {
        return v
            .trim()
            .parse::<f32>()
            .map(|f| f.max(0.0) as u32)
            .map_err(|_| format!("非法时长: {s:?}"));
    }
    if let Some(v) = t.strip_suffix('s') {
        return v
            .trim()
            .parse::<f32>()
            .map(|f| (f.max(0.0) * 1000.0).round() as u32)
            .map_err(|_| format!("非法时长: {s:?}"));
    }
    t.parse::<f32>()
        .map(|f| f.max(0.0) as u32)
        .map_err(|_| format!("非法时长: {s:?}"))
}

fn u32_from_value(v: &serde_json::Value) -> Result<u32, String> {
    match v {
        serde_json::Value::Number(n) => n
            .as_f64()
            .map(|f| f.max(0.0) as u32)
            .ok_or_else(|| format!("非法时长: {v}")),
        serde_json::Value::String(s) => parse_lenient_ms(s),
        _ => Err(format!("非法时长: {v}")),
    }
}

fn de_f32_lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    f32_from_value(&v).map_err(serde::de::Error::custom)
}

fn de_u32_ms<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    u32_from_value(&v).map_err(serde::de::Error::custom)
}

fn de_f32_arr<'de, const N: usize, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<[f32; N], D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    let arr = v
        .as_array()
        .ok_or_else(|| serde::de::Error::custom(format!("需要长度 {N} 的数组: {v}")))?;
    if arr.len() != N {
        return Err(serde::de::Error::custom(format!(
            "需要长度 {N} 的数组，实际 {}",
            arr.len()
        )));
    }
    let mut out = [0.0f32; N];
    for (i, item) in arr.iter().enumerate() {
        out[i] = f32_from_value(item).map_err(serde::de::Error::custom)?;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 令牌结构
// ---------------------------------------------------------------------------

/// 调色板。缺失字段走默认值（解析结构对同事的 JSON 容错）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Colors {
    #[serde(deserialize_with = "de_rgba", serialize_with = "se_rgba")]
    pub background: Rgba,
    #[serde(deserialize_with = "de_rgba", serialize_with = "se_rgba")]
    pub surface: Rgba,
    #[serde(deserialize_with = "de_rgba", serialize_with = "se_rgba")]
    pub surface_alt: Rgba,
    #[serde(deserialize_with = "de_rgba", serialize_with = "se_rgba")]
    pub primary: Rgba,
    #[serde(deserialize_with = "de_rgba", serialize_with = "se_rgba")]
    pub primary_hover: Rgba,
    #[serde(deserialize_with = "de_rgba", serialize_with = "se_rgba")]
    pub accent: Rgba,
    #[serde(deserialize_with = "de_rgba", serialize_with = "se_rgba")]
    pub text_primary: Rgba,
    #[serde(deserialize_with = "de_rgba", serialize_with = "se_rgba")]
    pub text_secondary: Rgba,
    #[serde(deserialize_with = "de_rgba", serialize_with = "se_rgba")]
    pub text_muted: Rgba,
    #[serde(deserialize_with = "de_rgba", serialize_with = "se_rgba")]
    pub border: Rgba,
    #[serde(deserialize_with = "de_rgba", serialize_with = "se_rgba")]
    pub danger: Rgba,
    #[serde(deserialize_with = "de_rgba", serialize_with = "se_rgba")]
    pub warning: Rgba,
    #[serde(deserialize_with = "de_rgba", serialize_with = "se_rgba")]
    pub success: Rgba,
    #[serde(deserialize_with = "de_rgba", serialize_with = "se_rgba")]
    pub info: Rgba,
    #[serde(deserialize_with = "de_rgba", serialize_with = "se_rgba")]
    pub overlay: Rgba,
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            background: Rgba::new(0x0F, 0x11, 0x15, 255),
            surface: Rgba::new(0x17, 0x1A, 0x21, 255),
            surface_alt: Rgba::new(0x1E, 0x22, 0x2B, 255),
            primary: Rgba::new(0x4F, 0x8C, 0xFF, 255),
            primary_hover: Rgba::new(0x6B, 0xA1, 0xFF, 255),
            accent: Rgba::new(0x9A, 0x6B, 0xFF, 255),
            text_primary: Rgba::new(0xF2, 0xF4, 0xF8, 255),
            text_secondary: Rgba::new(0xB7, 0xBF, 0xCC, 255),
            text_muted: Rgba::new(0x7A, 0x83, 0x94, 255),
            border: Rgba::new(0x2C, 0x33, 0x40, 255),
            danger: Rgba::new(0xE5, 0x4D, 0x4D, 255),
            warning: Rgba::new(0xE8, 0xA3, 0x3D, 255),
            success: Rgba::new(0x3D, 0xC0, 0x7C, 255),
            info: Rgba::new(0x59, 0xB0, 0xE8, 255),
            overlay: Rgba::new(0x00, 0x00, 0x00, 0x80),
        }
    }
}

/// 字体文件路径（theme.json 中指定，支持 ttf/otf/woff2；相对路径基于 theme.json 所在目录）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FontsSpec {
    pub sans: Vec<String>,
    pub mono: Vec<String>,
}

impl Default for FontsSpec {
    fn default() -> Self {
        Self {
            sans: Vec::new(),
            mono: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TypeSizes {
    #[serde(deserialize_with = "de_f32_lenient")]
    pub xs: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub sm: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub md: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub lg: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub xl: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub display: f32,
}

impl Default for TypeSizes {
    fn default() -> Self {
        Self {
            xs: 11.0,
            sm: 12.5,
            md: 14.5,
            lg: 18.0,
            xl: 24.0,
            display: 32.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LineHeights {
    #[serde(deserialize_with = "de_f32_lenient")]
    pub tight: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub normal: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub relaxed: f32,
}

impl Default for LineHeights {
    fn default() -> Self {
        Self {
            tight: 1.2,
            normal: 1.5,
            relaxed: 1.75,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Weights {
    pub regular: u32,
    pub medium: u32,
    pub bold: u32,
}

impl Default for Weights {
    fn default() -> Self {
        Self {
            regular: 400,
            medium: 500,
            bold: 700,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Typography {
    pub fonts: FontsSpec,
    /// 内置回退字体路径（theme.json 未提供可用字体时按序尝试）。
    pub fallbacks: Vec<String>,
    pub sizes: TypeSizes,
    pub line_heights: LineHeights,
    pub weights: Weights,
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            fonts: FontsSpec::default(),
            fallbacks: builtin_font_fallbacks(),
            sizes: TypeSizes::default(),
            line_heights: LineHeights::default(),
            weights: Weights::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Spacing {
    #[serde(deserialize_with = "de_f32_lenient")]
    pub xs: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub sm: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub md: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub lg: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub xl: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub xxl: f32,
}

impl Default for Spacing {
    fn default() -> Self {
        Self {
            xs: 4.0,
            sm: 8.0,
            md: 12.0,
            lg: 16.0,
            xl: 24.0,
            xxl: 32.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Radii {
    #[serde(deserialize_with = "de_f32_lenient")]
    pub none: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub sm: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub md: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub lg: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub pill: f32,
}

impl Default for Radii {
    fn default() -> Self {
        Self {
            none: 0.0,
            sm: 3.0,
            md: 6.0,
            lg: 10.0,
            pill: 999.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ShadowToken {
    #[serde(deserialize_with = "de_rgba", serialize_with = "se_rgba")]
    pub color: Rgba,
    #[serde(deserialize_with = "de_f32_arr")]
    pub offset: [f32; 2],
    #[serde(deserialize_with = "de_f32_lenient")]
    pub blur: f32,
    #[serde(deserialize_with = "de_f32_lenient")]
    pub spread: f32,
}

impl Default for ShadowToken {
    fn default() -> Self {
        Self {
            color: Rgba::new(0, 0, 0, 0x66),
            offset: [0.0, 4.0],
            blur: 12.0,
            spread: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Shadows {
    pub sm: ShadowToken,
    pub md: ShadowToken,
    pub lg: ShadowToken,
}

impl Default for Shadows {
    fn default() -> Self {
        Self {
            sm: ShadowToken {
                offset: [0.0, 1.0],
                blur: 4.0,
                ..Default::default()
            },
            md: ShadowToken {
                offset: [0.0, 4.0],
                blur: 12.0,
                ..Default::default()
            },
            lg: ShadowToken {
                offset: [0.0, 12.0],
                blur: 32.0,
                ..Default::default()
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MotionDuration {
    #[serde(deserialize_with = "de_u32_ms")]
    pub instant: u32,
    #[serde(deserialize_with = "de_u32_ms")]
    pub fast: u32,
    #[serde(deserialize_with = "de_u32_ms")]
    pub normal: u32,
    #[serde(deserialize_with = "de_u32_ms")]
    pub slow: u32,
}

impl Default for MotionDuration {
    fn default() -> Self {
        Self {
            instant: 0,
            fast: 120,
            normal: 220,
            slow: 400,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MotionEasing {
    /// 贝塞尔曲线 [x1, y1, x2, y2]。
    #[serde(deserialize_with = "de_f32_arr")]
    pub standard: [f32; 4],
    #[serde(deserialize_with = "de_f32_arr")]
    pub decelerate: [f32; 4],
    #[serde(deserialize_with = "de_f32_arr")]
    pub accelerate: [f32; 4],
}

impl Default for MotionEasing {
    fn default() -> Self {
        Self {
            standard: [0.2, 0.0, 0.0, 1.0],
            decelerate: [0.0, 0.0, 0.0, 1.0],
            accelerate: [0.6, 0.0, 1.0, 1.0],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Motion {
    pub duration: MotionDuration,
    pub easing: MotionEasing,
    /// "respect-system" | "always" | "never"：是否尊重系统「减少动态效果」。
    pub reduced_motion: String,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            duration: MotionDuration::default(),
            easing: MotionEasing::default(),
            reduced_motion: "respect-system".to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// 主题整体
// ---------------------------------------------------------------------------

/// 主题令牌总表。所有分组缺失时回落到默认值，未知字段忽略（向前兼容）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Theme {
    pub name: String,
    pub colors: Colors,
    pub typography: Typography,
    pub spacing: Spacing,
    pub radii: Radii,
    pub shadows: Shadows,
    pub motion: Motion,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            name: "TooDesktop Default".to_string(),
            colors: Colors::default(),
            typography: Typography::default(),
            spacing: Spacing::default(),
            radii: Radii::default(),
            shadows: Shadows::default(),
            motion: Motion::default(),
        }
    }
}

/// 内置最小占位主题 JSON（编译期内嵌，同时作为 `theme.sample.json` 文档样例）。
pub const BUILTIN_THEME_JSON: &str = include_str!("../theme.sample.json");

/// 内置中文字体回退候选（按序取第一个可解析的）。
pub const BUILTIN_FONT_FALLBACKS: &[&str] = &[
    r"C:\Windows\Fonts\Deng.ttf",
    r"C:\Windows\Fonts\simhei.ttf",
    r"C:\Windows\Fonts\msyh.ttc",
    r"C:\Windows\Fonts\simsun.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
];

fn builtin_font_fallbacks() -> Vec<String> {
    BUILTIN_FONT_FALLBACKS
        .iter()
        .map(|s| s.to_string())
        .collect()
}

impl Theme {
    /// 从 JSON 文本解析主题（容错：缺省字段用默认值，未知字段忽略；数值接受
    /// `12` / `"12px"` / `"0.25s"` 等宽松写法）。同时支持两种结构：
    /// - 扁平结构（[BUILTIN_THEME_JSON] / theme.sample.json）；
    /// - `docs/theme.json` 设计令牌结构（`colors.dark/light/fixed`、CSS 字符串），
    ///   见 [adapt_design_tokens]。
    pub fn from_json_str(text: &str) -> Result<Theme, String> {
        Self::from_json_str_lossy(text).map(|(t, _)| t)
    }

    /// 同 [Self::from_json_str]，额外返回映射告警（无法求值的取值回落默认）。
    pub fn from_json_str_lossy(text: &str) -> Result<(Theme, Vec<String>), String> {
        let v: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("theme.json 解析失败: {e}"))?;
        if is_design_token_doc(&v) {
            adapt_design_tokens(&v)
        } else {
            serde_json::from_value::<Theme>(v)
                .map(|t| (t, Vec::new()))
                .map_err(|e| format!("theme.json 解析失败: {e}"))
        }
    }

    /// 内置占位主题。
    pub fn builtin() -> Theme {
        Theme::from_json_str(BUILTIN_THEME_JSON).expect("内置主题 JSON 必须可解析")
    }

    /// 序列化回 JSON（调试/导出用）。
    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).expect("主题序列化失败")
    }

    /// 主题字体文件清单（相对路径基于 `base_dir` 解析）。
    pub fn font_specs(&self, base_dir: Option<&Path>) -> Vec<(FontRole, PathBuf)> {
        let mut out = Vec::new();
        for p in &self.typography.fonts.sans {
            out.push((FontRole::Sans, resolve_path(p, base_dir)));
        }
        for p in &self.typography.fonts.mono {
            out.push((FontRole::Mono, resolve_path(p, base_dir)));
        }
        out
    }

    /// 加载并校验字体（woff2 自动解压为 ttf；解析失败的字体跳过并记录告警）。
    /// 相对路径依次尝试：theme.json 所在目录 → 其父目录（仓库根）→ 当前目录。
    /// 主题未提供任何可用字体时按 `typography.fallbacks` → 内置候选回退（取第一个可用）。
    pub fn load_fonts(&self, base_dir: Option<&Path>) -> FontLoadReport {
        let mut report = FontLoadReport::default();
        let mut decls: Vec<(FontRole, &str)> = Vec::new();
        for p in &self.typography.fonts.sans {
            decls.push((FontRole::Sans, p.as_str()));
        }
        for p in &self.typography.fonts.mono {
            decls.push((FontRole::Mono, p.as_str()));
        }
        for (role, decl) in decls {
            let candidates = font_candidates(decl, base_dir);
            let mut last_err = format!("字体读取失败: {decl}");
            let mut loaded = false;
            for cand in &candidates {
                match load_one_font(cand) {
                    Ok(data) => {
                        report.fonts.push(LoadedFont {
                            role,
                            name: cand.display().to_string(),
                            bytes: data,
                        });
                        loaded = true;
                        break;
                    }
                    Err(e) => last_err = e,
                }
            }
            if !loaded {
                report.warnings.push(last_err);
            }
        }
        if report.fonts.is_empty() {
            let fallbacks = self
                .typography
                .fallbacks
                .iter()
                .map(|s| s.clone())
                .chain(BUILTIN_FONT_FALLBACKS.iter().map(|s| s.to_string()));
            for p in fallbacks {
                match load_one_font(&Path::new(&p)) {
                    Ok(data) => {
                        report.fonts.push(LoadedFont {
                            role: FontRole::Sans,
                            name: p.clone(),
                            bytes: data,
                        });
                        report.warnings.push(format!("使用回退字体: {p}"));
                        break;
                    }
                    Err(w) => report.warnings.push(w),
                }
            }
        }
        if report.fonts.is_empty() {
            report
                .warnings
                .push("未找到任何可用中文字体，中文将显示为缺字方块".to_string());
        }
        report
    }

    /// 全局应用主题：字体 + 视觉 + 字号/间距样式。
    pub fn apply(&self, ctx: &egui::Context, base_dir: Option<&Path>) -> ThemeApplyReport {
        let font_warnings = self.apply_fonts(ctx, base_dir);
        self.apply_visuals(ctx);
        ThemeApplyReport {
            font_warnings,
            theme_name: self.name.clone(),
        }
    }

    /// 注册字体（ttf/otf/woff2），并重建 sans/mono 字体族。
    pub fn apply_fonts(&self, ctx: &egui::Context, base_dir: Option<&Path>) -> Vec<String> {
        let report = self.load_fonts(base_dir);
        if crate::mem_profile::enabled() {
            let total: usize = report.fonts.iter().map(|f| f.bytes.len()).sum();
            eprintln!(
                "[mem] theme fonts loaded: {} file(s), {:.2} MiB decoded",
                report.fonts.len(),
                total as f64 / (1024.0 * 1024.0)
            );
            for f in &report.fonts {
                eprintln!(
                    "[mem]   theme font {:?} {:.2} MiB  {}",
                    f.role,
                    f.bytes.len() as f64 / (1024.0 * 1024.0),
                    f.name
                );
            }
        }
        let mut defs = egui::FontDefinitions::default();

        let mut sans: Vec<String> = Vec::new();
        let mut mono: Vec<String> = Vec::new();
        for (i, font) in report.fonts.iter().enumerate() {
            let key = format!("too-font-{i}");
            defs.font_data.insert(
                key.clone(),
                std::sync::Arc::new(egui::FontData::from_owned(font.bytes.clone())),
            );
            match font.role {
                FontRole::Sans => sans.push(key),
                FontRole::Mono => mono.push(key),
            }
        }

        // 回退链：中文字体优先（含拉丁），egui 内置字体兜底。
        // 族列表中放的是「字体数据名」（如 "Hack"），用 font_data 判存在性。
        let has = |name: &str| defs.font_data.contains_key(name);
        let mut sans_chain: Vec<String> = sans.clone();
        for name in [
            "Ubuntu-Light",
            "egui-icons",
            "NotoEmoji-Regular",
            "emoji-icon-font",
            "Hack",
        ] {
            if has(name) {
                sans_chain.push(name.to_string());
            }
        }
        let mut mono_chain: Vec<String> = mono;
        if has("Hack") {
            mono_chain.push("Hack".to_string());
        }
        // 等宽上下文中的中文/拉丁回退到主题字体，再兜底内置字体
        mono_chain.extend(sans);
        for name in ["Ubuntu-Light", "egui-icons", "Hack"] {
            if has(name) && !mono_chain.iter().any(|m| m == name) {
                mono_chain.push(name.to_string());
            }
        }
        defs.families
            .insert(egui::FontFamily::Proportional, sans_chain);
        defs.families
            .insert(egui::FontFamily::Monospace, mono_chain);
        ctx.set_fonts(defs);
        crate::mem_profile::log("theme ctx.set_fonts");
        report.warnings
    }

    /// 视觉与样式：颜色、圆角、字号、间距全局应用。
    pub fn apply_visuals(&self, ctx: &egui::Context) {
        let c = &self.colors;
        let mut v = egui::Visuals::dark();
        v.panel_fill = c.background.to_egui();
        v.window_fill = c.surface.to_egui();
        v.extreme_bg_color = c.surface_alt.to_egui();
        v.faint_bg_color = c.surface_alt.to_egui();
        v.override_text_color = Some(c.text_primary.to_egui());
        v.selection.bg_fill = c.primary.to_egui();
        v.selection.stroke = egui::Stroke::new(1.0, c.text_primary.to_egui());
        v.hyperlink_color = c.info.to_egui();
        v.warn_fg_color = c.warning.to_egui();
        v.error_fg_color = c.danger.to_egui();
        v.window_corner_radius = corner_radius(self.radii.md);
        v.menu_corner_radius = corner_radius(self.radii.md);
        v.window_shadow = shadow(&self.shadows.md);
        v.popup_shadow = shadow(&self.shadows.sm);

        v.widgets.noninteractive.bg_fill = c.surface.to_egui();
        v.widgets.noninteractive.weak_bg_fill = c.surface.to_egui();
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, c.border.to_egui());
        v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, c.text_secondary.to_egui());
        v.widgets.noninteractive.corner_radius = corner_radius(self.radii.sm);

        v.widgets.inactive.bg_fill = c.surface_alt.to_egui();
        v.widgets.inactive.weak_bg_fill = c.surface_alt.to_egui();
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, c.border.to_egui());
        v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, c.text_secondary.to_egui());
        v.widgets.inactive.corner_radius = corner_radius(self.radii.sm);

        v.widgets.hovered.bg_fill = c.primary_hover.to_egui();
        v.widgets.hovered.weak_bg_fill = c.primary_hover.to_egui();
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, c.primary.to_egui());
        v.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, c.text_primary.to_egui());
        v.widgets.hovered.corner_radius = corner_radius(self.radii.sm);

        v.widgets.active.bg_fill = c.primary.to_egui();
        v.widgets.active.weak_bg_fill = c.primary.to_egui();
        v.widgets.active.bg_stroke = egui::Stroke::new(1.0, c.primary_hover.to_egui());
        v.widgets.active.fg_stroke = egui::Stroke::new(1.0, c.text_primary.to_egui());
        v.widgets.active.corner_radius = corner_radius(self.radii.sm);

        v.widgets.open.bg_fill = c.surface_alt.to_egui();
        v.widgets.open.weak_bg_fill = c.surface_alt.to_egui();
        v.widgets.open.bg_stroke = egui::Stroke::new(1.0, c.primary.to_egui());
        v.widgets.open.fg_stroke = egui::Stroke::new(1.0, c.text_primary.to_egui());
        v.widgets.open.corner_radius = corner_radius(self.radii.sm);

        // 强制暗色主题以匹配主题令牌，再把 visuals/style 应用到该主题。
        ctx.set_theme(egui::ThemePreference::Dark);
        let egui_theme = ctx.theme();
        ctx.set_visuals_of(egui_theme, v);

        let mut text_styles = BTreeMap::new();
        text_styles.insert(
            egui::TextStyle::Heading,
            egui::FontId::new(self.typography.sizes.xl, egui::FontFamily::Proportional),
        );
        text_styles.insert(
            egui::TextStyle::Body,
            egui::FontId::new(self.typography.sizes.md, egui::FontFamily::Proportional),
        );
        text_styles.insert(
            egui::TextStyle::Button,
            egui::FontId::new(self.typography.sizes.md, egui::FontFamily::Proportional),
        );
        text_styles.insert(
            egui::TextStyle::Small,
            egui::FontId::new(self.typography.sizes.xs, egui::FontFamily::Proportional),
        );
        text_styles.insert(
            egui::TextStyle::Monospace,
            egui::FontId::new(self.typography.sizes.sm, egui::FontFamily::Monospace),
        );

        let s = self.spacing.clone();
        ctx.style_mut_of(egui_theme, move |style| {
            style.spacing.item_spacing = egui::vec2(s.md, s.sm);
            style.spacing.window_margin = margin(s.lg);
            style.spacing.button_padding = egui::vec2(s.md, s.sm);
            style.spacing.interact_size = egui::vec2(s.xxl * 1.5, s.xl);
            style.text_styles = text_styles;
        });
    }

    /// 动效时长（毫秒）。
    pub fn motion_ms(&self, kind: MotionKind) -> u32 {
        match kind {
            MotionKind::Instant => self.motion.duration.instant,
            MotionKind::Fast => self.motion.duration.fast,
            MotionKind::Normal => self.motion.duration.normal,
            MotionKind::Slow => self.motion.duration.slow,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionKind {
    Instant,
    Fast,
    Normal,
    Slow,
}

/// egui 0.37：圆角为 u8 整数（CornerRadius），主题 f32 值收敛后转换。
pub fn corner_radius(r: f32) -> egui::CornerRadius {
    egui::CornerRadius::same(r.clamp(0.0, 255.0) as u8)
}

/// egui 0.37：Margin 为 i8 整数。
pub fn margin(v: f32) -> egui::Margin {
    egui::Margin::same(v.clamp(0.0, 127.0) as i8)
}

/// 主题阴影令牌 → egui Shadow。
pub fn shadow(token: &ShadowToken) -> egui::Shadow {
    egui::Shadow {
        offset: [
            token.offset[0].clamp(-127.0, 127.0) as i8,
            token.offset[1].clamp(-127.0, 127.0) as i8,
        ],
        blur: token.blur.clamp(0.0, 255.0) as u8,
        spread: token.spread.clamp(0.0, 255.0) as u8,
        color: token.color.to_egui(),
    }
}

// ---------------------------------------------------------------------------
// docs/theme.json 设计令牌结构适配（colors.dark/light/fixed、CSS 字符串值）
// ---------------------------------------------------------------------------

type JsonMap = serde_json::Map<String, serde_json::Value>;

/// 识别 `docs/theme.json` 的设计令牌结构（含 `$meta` 或 `colors.dark/light`）。
pub fn is_design_token_doc(v: &serde_json::Value) -> bool {
    if v.get("$meta").is_some() {
        return true;
    }
    v.get("colors")
        .and_then(|c| c.as_object())
        .map_or(false, |m| {
            m.get("dark").map_or(false, |x| x.is_object())
                || m.get("light").map_or(false, |x| x.is_object())
        })
}

/// 把设计令牌结构映射为 [Theme]（dark 分支优先，与强制暗色视觉一致）。
/// 无法求值的取值（如 `color-mix()`）回落默认值并记入告警。
pub fn adapt_design_tokens(v: &serde_json::Value) -> Result<(Theme, Vec<String>), String> {
    let obj = v.as_object().ok_or("theme.json 顶层需要是对象")?;
    let mut warnings: Vec<String> = Vec::new();
    let mut theme = Theme::default();

    if let Some(name) = obj
        .get("$meta")
        .and_then(|m| m.get("name"))
        .and_then(|x| x.as_str())
    {
        theme.name = name.to_string();
    }

    // ---- colors（dark → fixed → aliases 逐层解析） ----
    let colors = obj.get("colors").and_then(|x| x.as_object());
    if let Some(colors) = colors {
        let dark = colors.get("dark").and_then(|x| x.as_object());
        let fixed = colors.get("fixed").and_then(|x| x.as_object());
        let aliases = colors.get("aliases").and_then(|x| x.as_object());
        if let Some(dark) = dark {
            let mut map_color = |slot: &str, key: &str, target: &mut Rgba| {
                let raw = dark.get(key).or_else(|| fixed.and_then(|f| f.get(key)));
                if let Some(raw) = raw {
                    match resolve_token_color(raw, dark, fixed, aliases, 0) {
                        Some(c) => *target = c,
                        None => warnings.push(format!("colors.{key} 无法求值: {raw}，保留默认")),
                    }
                } else {
                    let _ = slot; // 槽位名仅作文档
                }
            };
            map_color("background", "shell", &mut theme.colors.background);
            map_color("surface", "panel", &mut theme.colors.surface);
            map_color("surfaceAlt", "field", &mut theme.colors.surface_alt);
            map_color("primary", "primaryBg", &mut theme.colors.primary);
            map_color(
                "primaryHover",
                "primaryHover",
                &mut theme.colors.primary_hover,
            );
            map_color("accent", "pink", &mut theme.colors.accent);
            map_color("textPrimary", "text", &mut theme.colors.text_primary);
            map_color(
                "textSecondary",
                "textSecondary",
                &mut theme.colors.text_secondary,
            );
            map_color("textMuted", "textMuted", &mut theme.colors.text_muted);
            map_color("border", "line", &mut theme.colors.border);
            map_color("danger", "errorText", &mut theme.colors.danger);
            map_color("warning", "warning", &mut theme.colors.warning);
            map_color("success", "generationSuccess", &mut theme.colors.success);
            map_color("info", "focus", &mut theme.colors.info);
            map_color("overlay", "scrim", &mut theme.colors.overlay);
        }
    }

    // ---- typography ----
    if let Some(typo) = obj.get("typography").and_then(|x| x.as_object()) {
        // fontFace.src（string | []）→ 中文/主字体文件（支持 woff2）
        if let Some(srcs) = typo.get("fontFace").and_then(|f| f.get("src")) {
            let list: Vec<String> = match srcs {
                serde_json::Value::String(s) => vec![s.clone()],
                serde_json::Value::Array(a) => a
                    .iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect(),
                _ => Vec::new(),
            };
            if !list.is_empty() {
                theme.typography.fonts.sans = list;
            }
        }

        let px = |key: &str| -> Option<f32> {
            typo.get(key)
                .and_then(|x| x.as_str())
                .and_then(|s| parse_lenient_f32(s).ok())
        };
        let num =
            |key: &str| -> Option<f32> { typo.get(key).and_then(|x| x.as_f64()).map(|f| f as f32) };

        let body = px("fontBody")
            .or(px("rootFontSize"))
            .unwrap_or(theme.typography.sizes.md);
        if let Some(v) = px("fontMeta") {
            theme.typography.sizes.xs = v;
        }
        if let Some(v) = px("fontLabel") {
            theme.typography.sizes.sm = v;
        }
        theme.typography.sizes.md = body;
        theme.typography.sizes.lg = body * 1.25;
        theme.typography.sizes.xl = body * 1.7;
        theme.typography.sizes.display = body * 2.2;

        if let Some(v) = num("rootLineHeight") {
            theme.typography.line_heights.normal = v;
        }
        if let Some(v) = num("rootFontWeight").or(px("rootFontWeight")) {
            theme.typography.weights.regular = v as u32;
        }
        if let Some(v) = num("headingWeight").or(px("headingWeight")) {
            theme.typography.weights.medium = v as u32;
        }
        if let Some(v) = typo
            .get("wordmark")
            .and_then(|w| w.get("weight"))
            .and_then(|x| x.as_f64())
        {
            theme.typography.weights.bold = v as u32;
        }
    }

    // ---- spacing：space1..space8 → xs..xxl ----
    if let Some(sp) = obj.get("spacing").and_then(|x| x.as_object()) {
        for (from, slot) in [
            ("space1", "xs"),
            ("space2", "sm"),
            ("space3", "md"),
            ("space4", "lg"),
            ("space6", "xl"),
            ("space8", "xxl"),
        ] {
            if let Some(val) = sp.get(from) {
                match f32_from_value(val) {
                    Ok(f) => match slot {
                        "xs" => theme.spacing.xs = f,
                        "sm" => theme.spacing.sm = f,
                        "md" => theme.spacing.md = f,
                        "lg" => theme.spacing.lg = f,
                        "xl" => theme.spacing.xl = f,
                        _ => theme.spacing.xxl = f,
                    },
                    Err(e) => warnings.push(format!("spacing.{from}: {e}")),
                }
            }
        }
    }

    // ---- radii：control/card/panel/pill ----
    if let Some(rd) = obj.get("radii").and_then(|x| x.as_object()) {
        for (from, slot) in [
            ("control", "sm"),
            ("card", "md"),
            ("panel", "lg"),
            ("pill", "pill"),
        ] {
            if let Some(val) = rd.get(from) {
                let is_percent = val.as_str().map_or(false, |s| s.trim().ends_with('%'));
                match f32_from_value(val) {
                    Ok(f) => {
                        let f = if is_percent { 999.0 } else { f };
                        match slot {
                            "sm" => theme.radii.sm = f,
                            "md" => theme.radii.md = f,
                            "lg" => theme.radii.lg = f,
                            _ => theme.radii.pill = f,
                        }
                    }
                    Err(e) => warnings.push(format!("radii.{from}: {e}")),
                }
            }
        }
    }

    // ---- shadows：boxShadow（"none" 或简写 box-shadow 串） ----
    if let Some(sh) = obj.get("shadows").and_then(|x| x.as_object()) {
        if let Some(raw) = sh.get("boxShadow").and_then(|x| x.as_str()) {
            match parse_box_shadow(raw) {
                Ok(None) => {
                    let none = ShadowToken {
                        color: Rgba::new(0, 0, 0, 0),
                        offset: [0.0, 0.0],
                        blur: 0.0,
                        spread: 0.0,
                    };
                    theme.shadows.sm = none.clone();
                    theme.shadows.md = none.clone();
                    theme.shadows.lg = none;
                }
                Ok(Some(tok)) => {
                    theme.shadows.sm = tok.clone();
                    theme.shadows.md = tok.clone();
                    theme.shadows.lg = tok;
                }
                Err(e) => warnings.push(format!("shadows.boxShadow: {e}")),
            }
        }
    }

    // ---- motion：CSS 时长/贝塞尔/reduced-motion ----
    if let Some(mo) = obj.get("motion") {
        let mut durations: Vec<u32> = Vec::new();
        let mut bezier: Option<[f32; 4]> = None;
        let mut reduced = false;
        collect_motion_tokens(mo, &mut durations, &mut bezier, &mut reduced);
        if !durations.is_empty() {
            durations.sort_unstable();
            theme.motion.duration.instant = 0;
            theme.motion.duration.fast = *durations.first().unwrap();
            theme.motion.duration.slow = *durations.last().unwrap();
            theme.motion.duration.normal = durations
                .iter()
                .copied()
                .min_by_key(|d| d.abs_diff(250))
                .unwrap_or(250);
        }
        if let Some(b) = bezier {
            theme.motion.easing.standard = b;
        }
        if reduced {
            theme.motion.reduced_motion = "respect-system".to_string();
        }
    }

    Ok((theme, warnings))
}

/// 解析令牌颜色值：CSS 颜色，或指向其他令牌名（别名链，最多 8 层）。
fn resolve_token_color(
    raw: &serde_json::Value,
    dark: &JsonMap,
    fixed: Option<&JsonMap>,
    aliases: Option<&JsonMap>,
    depth: u8,
) -> Option<Rgba> {
    if depth > 8 {
        return None;
    }
    let s = raw.as_str()?;
    if let Some(c) = parse_css_color(s) {
        return Some(c);
    }
    // 别名/引用：值为另一个令牌名
    let next = dark
        .get(s)
        .or_else(|| fixed.and_then(|f| f.get(s)))
        .or_else(|| aliases.and_then(|a| a.get(s)));
    if let Some(next) = next {
        if let Some(c) = resolve_token_color(next, dark, fixed, aliases, depth + 1) {
            return Some(c);
        }
        if let Some(name) = next.as_str() {
            let direct = dark
                .get(name)
                .or_else(|| fixed.and_then(|f| f.get(name)))
                .or_else(|| aliases.and_then(|a| a.get(name)));
            if let Some(direct) = direct {
                return resolve_token_color(direct, dark, fixed, aliases, depth + 1);
            }
        }
    }
    None
}

/// 解析简写 box-shadow："x y blur [spread] color"；"none" → Ok(None)。
pub fn parse_box_shadow(s: &str) -> Result<Option<ShadowToken>, String> {
    let t = s.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    // drop-shadow(x y blur color) → 内层
    let t = t
        .strip_prefix("drop-shadow(")
        .and_then(|x| x.strip_suffix(')'))
        .unwrap_or(t)
        .trim();

    // 括号内的 rgb()/rgba() 作为整体（颜色 token 从空白边界起算）
    let (shadow_part, color_str) = if let Some(open) = t.find('(') {
        let end = t.rfind(')').ok_or("box-shadow 括号不匹配")?;
        let start = t[..open].rfind(' ').map(|i| i + 1).unwrap_or(0);
        let color_part = t[start..=end].trim();
        let head = t[..start].trim();
        (head.to_string(), Some(color_part.to_string()))
    } else {
        let mut parts: Vec<&str> = t.split_whitespace().collect();
        let last = parts.pop().unwrap_or("");
        if parse_css_color(last).is_some() {
            (parts.join(" "), Some(last.to_string()))
        } else {
            (t.to_string(), None)
        }
    };

    let nums: Vec<f32> = shadow_part
        .split_whitespace()
        .map(|p| parse_lenient_f32(p).map_err(|e| format!("box-shadow 数值非法: {e}")))
        .collect::<Result<_, _>>()?;
    if nums.len() < 2 || nums.len() > 4 {
        return Err(format!("box-shadow 无法解析: {s:?}"));
    }
    let color = match color_str {
        Some(cs) => parse_css_color(&cs).ok_or(format!("box-shadow 颜色非法: {cs:?}"))?,
        None => Rgba::new(0, 0, 0, 0x66),
    };
    Ok(Some(ShadowToken {
        color,
        offset: [nums[0], nums[1]],
        blur: *nums.get(2).unwrap_or(&0.0),
        spread: *nums.get(3).unwrap_or(&0.0),
    }))
}

/// 递归收集 motion 里的时长（"0.25s"/"160ms"）、cubic-bezier 与 reduced-motion 标记。
fn collect_motion_tokens(
    v: &serde_json::Value,
    durations: &mut Vec<u32>,
    bezier: &mut Option<[f32; 4]>,
    reduced: &mut bool,
) {
    match v {
        serde_json::Value::String(s) => {
            let lower = s.to_ascii_lowercase();
            if lower.contains("prefers-reduced-motion") || lower.contains("reduce") {
                *reduced = true;
            }
            if bezier.is_none() {
                if let Some(b) = extract_cubic_bezier(&lower) {
                    *bezier = Some(b);
                }
            }
            for token in lower.split_whitespace() {
                if let Some(ms) = duration_token_ms(token) {
                    durations.push(ms);
                }
            }
        }
        serde_json::Value::Array(a) => {
            for item in a {
                collect_motion_tokens(item, durations, bezier, reduced);
            }
        }
        serde_json::Value::Object(m) => {
            for (_, item) in m {
                collect_motion_tokens(item, durations, bezier, reduced);
            }
        }
        _ => {}
    }
}

/// 从形如 `transform .4s` / `opacity 160ms` 的 token 中取时长。
fn duration_token_ms(token: &str) -> Option<u32> {
    let t = token.trim_matches(|c: char| c == ',' || c == ')');
    let t = t.strip_prefix('(').unwrap_or(t);
    if t.ends_with("ms") {
        t[..t.len() - 2].parse::<f32>().ok().map(|f| f as u32)
    } else if t.ends_with('s') && !t.ends_with("steps") {
        t[..t.len() - 1]
            .parse::<f32>()
            .ok()
            .map(|f| (f * 1000.0) as u32)
    } else {
        None
    }
}

/// 提取 `cubic-bezier(a,b,c,d)`。
fn extract_cubic_bezier(s: &str) -> Option<[f32; 4]> {
    let start = s.find("cubic-bezier(")? + "cubic-bezier(".len();
    let end = s[start..].find(')')? + start;
    let nums: Vec<f32> = s[start..end]
        .split(',')
        .filter_map(|p| p.trim().parse::<f32>().ok())
        .collect();
    if nums.len() == 4 {
        Some([nums[0], nums[1], nums[2], nums[3]])
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// 字体加载
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontRole {
    Sans,
    Mono,
}

#[derive(Debug, Clone)]
pub struct LoadedFont {
    pub role: FontRole,
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct FontLoadReport {
    pub fonts: Vec<LoadedFont>,
    pub warnings: Vec<String>,
}

/// 加载单个字体文件：woff2 解压为 ttf；用 ab_glyph 校验可解析性。
pub fn load_one_font(path: &Path) -> Result<Vec<u8>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("字体读取失败 {}: {e}", path.display()))?;
    let decoded =
        decode_font_bytes(&bytes).map_err(|e| format!("字体解码失败 {}: {e}", path.display()))?;
    if !font_bytes_valid(&decoded) {
        return Err(format!(
            "字体无法被 egui/ab_glyph 解析（仅支持 ttf/otf，ttc 集合可能失败）: {}",
            path.display()
        ));
    }
    Ok(decoded)
}

/// woff2 自动解压为 ttf；其余字节原样返回。
pub fn decode_font_bytes(bytes: &[u8]) -> Result<Vec<u8>, String> {
    // woff2 签名 "wOF2"
    if bytes.starts_with(b"wOF2") {
        woff2_patched::convert_woff2_to_ttf(&mut &bytes[..])
            .map_err(|e| format!("woff2 解压失败: {e}"))
    } else {
        Ok(bytes.to_vec())
    }
}

/// 校验字体字节能否被 ab_glyph（egui 的解析器）解析。
pub fn font_bytes_valid(bytes: &[u8]) -> bool {
    ab_glyph::FontRef::try_from_slice(bytes).is_ok()
}

fn resolve_path(p: &str, base_dir: Option<&Path>) -> PathBuf {
    let path = Path::new(p);
    if path.is_absolute() {
        path.to_path_buf()
    } else if let Some(base) = base_dir {
        base.join(path)
    } else {
        path.to_path_buf()
    }
}

/// 字体相对路径的候选根：theme.json 所在目录 → 其父目录（仓库根）→ 当前目录。
fn font_candidates(decl: &str, base_dir: Option<&Path>) -> Vec<PathBuf> {
    let path = Path::new(decl);
    if path.is_absolute() {
        return vec![path.to_path_buf()];
    }
    let mut out = Vec::new();
    if let Some(base) = base_dir {
        out.push(base.join(path));
        if let Some(parent) = base.parent() {
            out.push(parent.join(path));
        }
    }
    out.push(path.to_path_buf());
    out
}

// ---------------------------------------------------------------------------
// 主题查找/加载
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeSource {
    Builtin,
    File(PathBuf),
}

#[derive(Debug)]
pub struct LoadedTheme {
    pub theme: Theme,
    pub source: ThemeSource,
    pub warnings: Vec<String>,
}

impl LoadedTheme {
    pub fn base_dir(&self) -> Option<&Path> {
        match &self.source {
            ThemeSource::File(p) => p.parent(),
            ThemeSource::Builtin => None,
        }
    }
}

/// 查找并加载 `docs/theme.json`：
/// `explicit` → 环境变量 `TOO_THEME_JSON` → cwd 及其祖先的 `docs/theme.json`
/// → 可执行文件目录的祖先 → 内置占位主题。
pub fn load_theme(explicit: Option<&Path>) -> LoadedTheme {
    let mut warnings = Vec::new();
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = explicit {
        candidates.push(p.to_path_buf());
    }
    if let Ok(p) = std::env::var("TOO_THEME_JSON") {
        if !p.is_empty() {
            candidates.push(PathBuf::from(p));
        }
    }
    for base in std::env::current_dir().ok().into_iter().chain(
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf())),
    ) {
        let mut dir = base;
        for _ in 0..6 {
            candidates.push(dir.join("docs").join("theme.json"));
            if !dir.pop() {
                break;
            }
        }
    }

    for cand in &candidates {
        if !cand.is_file() {
            continue;
        }
        // 候选可能重复（cwd 与 exe 目录共享祖先），去重避免重复告警
        if candidates
            .iter()
            .take_while(|c| *c != cand)
            .any(|c| c == cand)
        {
            continue;
        }
        match std::fs::read_to_string(cand) {
            Ok(text) => match Theme::from_json_str_lossy(&text) {
                Ok((theme, mut warns)) => {
                    warnings.append(&mut warns);
                    return LoadedTheme {
                        theme,
                        source: ThemeSource::File(cand.clone()),
                        warnings,
                    };
                }
                Err(e) => {
                    warnings.push(format!("{}：{e}；回退内置主题", cand.display()));
                }
            },
            Err(e) => warnings.push(format!("{}：{e}；继续查找", cand.display())),
        }
    }
    LoadedTheme {
        theme: Theme::builtin(),
        source: ThemeSource::Builtin,
        warnings,
    }
}

#[derive(Debug)]
pub struct ThemeApplyReport {
    pub theme_name: String,
    pub font_warnings: Vec<String>,
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_builtin_placeholder_theme() {
        let theme = Theme::from_json_str(BUILTIN_THEME_JSON).expect("占位 JSON 必须可解析");
        assert_eq!(theme.name, "TooDesktop Placeholder");
        assert_eq!(theme.colors.primary, Rgba::new(0x4F, 0x8C, 0xFF, 255));
        assert_eq!(theme.spacing.md, 12.0);
        assert_eq!(theme.radii.md, 6.0);
        assert_eq!(theme.motion.duration.normal, 220);
        assert_eq!(theme.motion.reduced_motion, "respect-system");
        assert!(!theme.typography.fallbacks.is_empty());
    }

    #[test]
    fn partial_json_falls_back_to_defaults() {
        let theme =
            Theme::from_json_str(r##"{"name":"Partial","colors":{"primary":"#FF000080"}}"##)
                .expect("部分 JSON 应可解析");
        assert_eq!(theme.name, "Partial");
        assert_eq!(theme.colors.primary, Rgba::new(255, 0, 0, 0x80));
        // 缺省字段回落默认值
        assert_eq!(theme.colors.background, Colors::default().background);
        assert_eq!(theme.spacing, Spacing::default());
        assert_eq!(theme.typography.sizes.md, TypeSizes::default().md);
    }

    #[test]
    fn empty_json_is_all_defaults() {
        let theme = Theme::from_json_str("{}").unwrap();
        assert_eq!(theme, Theme::default());
    }

    #[test]
    fn parses_hex_colors() {
        assert_eq!(
            parse_hex_color("#4F8CFF").unwrap(),
            Rgba::new(0x4F, 0x8C, 0xFF, 255)
        );
        assert_eq!(
            parse_hex_color("4f8cff").unwrap(),
            Rgba::new(0x4F, 0x8C, 0xFF, 255)
        );
        assert_eq!(
            parse_hex_color("#abc").unwrap(),
            Rgba::new(0xAA, 0xBB, 0xCC, 255)
        );
        assert_eq!(
            parse_hex_color("#FF000080").unwrap(),
            Rgba::new(255, 0, 0, 0x80)
        );
        assert!(parse_hex_color("#12").is_err());
        assert!(parse_hex_color("#GGGGGG").is_err());
        assert!(parse_hex_color("").is_err());
    }

    #[test]
    fn rejects_invalid_json_and_invalid_color() {
        assert!(Theme::from_json_str("{oops").is_err());
        assert!(Theme::from_json_str(r#"{"colors":{"primary":"zzz"}}"#).is_err());
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let theme = Theme::from_json_str(r##"{"future":{"x":1},"colors":{"futureColor":"#fff"}}"##)
            .unwrap();
        assert_eq!(theme, Theme::default());
    }

    #[test]
    fn font_specs_resolve_relative_to_base_dir() {
        let mut theme = Theme::default();
        theme.typography.fonts.sans = vec!["assets/fonts/a.ttf".into()];
        let specs = theme.font_specs(Some(Path::new(r"C:\theme\dir")));
        assert_eq!(
            specs[0].1,
            PathBuf::from(r"C:\theme\dir\assets\fonts\a.ttf")
        );
    }

    #[test]
    fn font_decode_passthrough_and_invalid_woff2() {
        // 非 woff2 字节原样返回
        let ttf_like = b"\x00\x01\x00\x00garbage";
        assert_eq!(decode_font_bytes(ttf_like).unwrap(), ttf_like.to_vec());
        // 伪造 woff2 魔数（wOF2）应报解码错误而非 panic
        let fake = b"wOF2\0\0\0\0garbage-bytes-here";
        assert!(decode_font_bytes(fake).is_err());
        // 明显非法的字体应被校验拒绝
        assert!(!font_bytes_valid(b"not a font"));
    }

    #[test]
    fn builtin_fallbacks_listed_for_windows_and_linux() {
        assert!(BUILTIN_FONT_FALLBACKS
            .iter()
            .any(|p| p.ends_with("simhei.ttf")));
        assert!(BUILTIN_FONT_FALLBACKS.iter().any(|p| p.starts_with('/')));
    }

    #[test]
    fn px_and_time_strings_parse_in_flat_schema() {
        let theme = Theme::from_json_str(
            r#"{"spacing":{"md":"12px","lg":"16px"},"radii":{"pill":"999px"},
                "motion":{"duration":{"fast":"120ms","normal":"0.25s","slow":"400ms"}}}"#,
        )
        .unwrap();
        assert_eq!(theme.spacing.md, 12.0);
        assert_eq!(theme.spacing.lg, 16.0);
        assert_eq!(theme.radii.pill, 999.0);
        assert_eq!(theme.motion.duration.fast, 120);
        assert_eq!(theme.motion.duration.normal, 250);
        assert_eq!(theme.motion.duration.slow, 400);
    }

    #[test]
    fn css_colors_parse() {
        assert_eq!(
            parse_css_color("rgba(232,113,145,0.33)").unwrap(),
            Rgba::new(0xE8, 0x71, 0x91, 84)
        );
        assert_eq!(
            parse_css_color("rgb(255, 0, 128)").unwrap(),
            Rgba::new(255, 0, 128, 255)
        );
        assert_eq!(parse_css_color("#0008").unwrap(), Rgba::new(0, 0, 0, 0x88));
        assert!(parse_css_color("color-mix(in srgb, #7ecef4 18%, transparent)").is_none());
    }

    #[test]
    fn parses_box_shadow() {
        assert_eq!(parse_box_shadow("none").unwrap(), None);
        let tok = parse_box_shadow("0 4px 12px rgba(0,0,0,.4)")
            .unwrap()
            .unwrap();
        assert_eq!(tok.offset, [0.0, 4.0]);
        assert_eq!(tok.blur, 12.0);
        assert_eq!(tok.color.a, 102); // 0.4 × 255
        assert!(parse_box_shadow("bogus").is_err());
    }

    #[test]
    fn adapts_design_token_doc_from_docs_theme_json() {
        let json = r##"{
          "$meta": { "name": "Tokens" },
          "colors": {
            "dark": {
              "shell": "#141416", "panel": "#242427", "field": "#29292d",
              "primaryBg": "#f08aa8", "primaryHover": "#f5a3bc", "pink": "#e87191",
              "text": "#ededf0", "textSecondary": "#c4c4ce", "textMuted": "#a1a1ad",
              "line": "#303034", "errorText": "#f2b09a", "warning": "#f3d15a",
              "generationSuccess": "#73b88a", "focus": "color-mix(in srgb, #7ecef4 18%, transparent)",
              "scrim": "#0008"
            },
            "fixed": { "brandPink": "#e87191" },
            "aliases": { "paper": "text" }
          },
          "typography": {
            "fontFace": { "family": "TooDesktop Sans", "src": "apps/desktop/renderer/src/fonts/TooDesktopSans.woff2" },
            "rootFontSize": "13px", "fontBody": "13px", "fontLabel": "12px", "fontMeta": "11px",
            "rootLineHeight": 1.5, "rootFontWeight": 400, "headingWeight": 500,
            "wordmark": { "size": "13px", "weight": 600 }
          },
          "spacing": { "space1": "4px", "space2": "8px", "space3": "12px", "space4": "16px", "space6": "24px", "space8": "32px" },
          "radii": { "control": "8px", "card": "12px", "panel": "16px", "pill": "999px", "circle": "50%" },
          "shadows": { "boxShadow": "none" },
          "motion": {
            "buttonTransition": "color .12s, background-color .12s",
            "wardrobeDrawer": "transform .4s cubic-bezier(.2,.8,.2,1)",
            "reducedMotion": "prefers-reduced-motion:reduce → all transition/animation none"
          }
        }"##;
        let (theme, warnings) = Theme::from_json_str_lossy(json).unwrap();
        assert_eq!(theme.name, "Tokens");
        assert_eq!(theme.colors.background, Rgba::new(0x14, 0x14, 0x16, 255));
        assert_eq!(theme.colors.primary, Rgba::new(0xF0, 0x8A, 0xA8, 255));
        assert_eq!(theme.colors.accent, Rgba::new(0xE8, 0x71, 0x91, 255));
        assert_eq!(theme.colors.overlay, Rgba::new(0, 0, 0, 0x88)); // "#0008"
                                                                    // color-mix 不可求值 → 保留默认 + 告警
        assert_eq!(theme.colors.info, Colors::default().info);
        assert!(warnings.iter().any(|w| w.contains("colors.focus")));

        assert_eq!(theme.spacing.xs, 4.0);
        assert_eq!(theme.spacing.md, 12.0);
        assert_eq!(theme.spacing.xxl, 32.0);
        assert_eq!(theme.radii.sm, 8.0);
        assert_eq!(theme.radii.lg, 16.0);
        assert_eq!(theme.radii.pill, 999.0);

        assert_eq!(theme.typography.sizes.xs, 11.0);
        assert_eq!(theme.typography.sizes.sm, 12.0);
        assert_eq!(theme.typography.sizes.md, 13.0);
        assert_eq!(
            theme.typography.fonts.sans,
            vec!["apps/desktop/renderer/src/fonts/TooDesktopSans.woff2".to_string()]
        );
        assert_eq!(theme.typography.weights.regular, 400);
        assert_eq!(theme.typography.weights.medium, 500);
        assert_eq!(theme.typography.weights.bold, 600);

        // motion：最短 .12s → fast=120；最长 .4s → slow=400；首个贝塞尔 → standard
        assert_eq!(theme.motion.duration.fast, 120);
        assert_eq!(theme.motion.duration.slow, 400);
        assert_eq!(theme.motion.easing.standard, [0.2, 0.8, 0.2, 1.0]);
        assert_eq!(theme.motion.reduced_motion, "respect-system");

        // boxShadow "none" → 无阴影
        assert_eq!(theme.shadows.md.color.a, 0);
    }
}
