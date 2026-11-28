//! Skia 字体：把工程内的 woff2 字重实例解压成 ttf 后从内存建立 `Typeface`。
//!
//! 字体来源与 egui 侧完全一致（`assets/fonts/TooDesktopSans-{400,500,600,650}.woff2`
//! + `segui-var-wordmark-600.ttf`），保证 Skia 与 Chromium 拿到同一份字形轮廓。
//!
//! 文字整形：Skia 的 `measure_str`/`draw_str` **不做 GPOS 字距**（实测 "TA" 的宽度
//! 等于 T+A 的宽度之和），而 Chromium/Blink 用 HarfBuzz 整形后再把逐字形位置交给 Skia。
//! 因此这里用纯 Rust 的 HarfBuzz 实现 [`rustybuzz`] 对同一份 ttf 整形，得到与 Blink
//! 相同的字形 ID 与前进量（含 GPOS kern），再交给 Skia 的 `draw_glyphs` 光栅化——
//! 既保留 `SubpixelAntiAlias` 的 LCD 3×1 亚像素光栅，也修正了混排正文的相位。

use std::path::Path;
use std::sync::OnceLock;

use rustybuzz::UnicodeBuffer;
use skia_safe::font::Edging;
use skia_safe::font_arguments::{variation_position::Coordinate, VariationPosition};
use skia_safe::{Data, Font, FontArguments, FontHinting, FontMgr, GlyphId, Typeface};

const FONT_400: &[u8] = include_bytes!("../../assets/fonts/TooDesktopSans-400.woff2");
const FONT_500: &[u8] = include_bytes!("../../assets/fonts/TooDesktopSans-500.woff2");
const FONT_600: &[u8] = include_bytes!("../../assets/fonts/TooDesktopSans-600.woff2");
const FONT_650: &[u8] = include_bytes!("../../assets/fonts/TooDesktopSans-650.woff2");
/// CSS `font-weight:550` 的变量字体插值实例（Chromium 对 100–900 变量字体按数值插值；
/// 只有设置屏等用 600/650 静态实例的屏不需要它）。实拍：演出编辑器屏「时间线」「演出设置」
/// 「动作」等 550 文本用 600 会整段偏重（逐像素残差 100+ 级），见 show-editor 报告。
const FONT_550: &[u8] = include_bytes!("../../assets/fonts/TooDesktopSans-550.woff2");
/// checkbox 的 "✓"（U+2713）：原版 `input[type=checkbox]:checked:after`
/// `{content:"✓";font-size:13px;font-weight:800}` 实际由 **Segoe UI Symbol** 渲染
/// （TooDesktopSans 虽含 U+2713，Chromium 的符号字形回退仍选了系统符号字体；
/// 参考图墨迹 8.54×9.69 CSS 与 Segoe UI Symbol 13px 完全一致）。
///
/// **许可**：Segoe UI Symbol 属微软系统字体，许可不允许随仓库/发行包再分发。
/// 因此仓库不放字体文件、exe 也不嵌入：运行时从**用户自己的** `%WINDIR%\Fonts` 读取；
/// 缺失时回退仓库内的开源 800 字重子集（OFL）。
const FONT_CHECK_FALLBACK: &[u8] = include_bytes!("../../assets/fonts/music-check800.ttf");

/// 系统字体读取缓存（只读一次、进程内常驻）。
///
/// 用 `Box::leak` 把读到的字节变成 `&'static [u8]`，与 `include_bytes!` 的用法一致
/// （`Weight::bytes()` 返回 `&'static [u8]`，Skia/rustybuzz 需要长生命周期）。
static WORDMARK_SYSTEM: std::sync::OnceLock<Option<&'static [u8]>> = std::sync::OnceLock::new();
static WORDMARK_BOLD_SYSTEM: std::sync::OnceLock<Option<&'static [u8]>> =
    std::sync::OnceLock::new();
static CHECK_SYMBOL_SYSTEM: std::sync::OnceLock<Option<&'static [u8]>> = std::sync::OnceLock::new();

/// 从系统字体目录读一个字体文件（候选名逐个尝试）；读不到返回 `None`。
///
/// 目录优先 `TOO_SYSTEM_FONTS_DIR`（便于非标准 Windows 镜像/测试），其次
/// `%WINDIR%\Fonts`。读到的字节泄漏为 `'static` 并缓存。
fn system_font(
    cache: &'static std::sync::OnceLock<Option<&'static [u8]>>,
    candidates: &[&str],
) -> Option<&'static [u8]> {
    *cache.get_or_init(|| {
        let dir = std::env::var_os("TOO_SYSTEM_FONTS_DIR")
            .map(std::path::PathBuf::from)
            .filter(|dir| dir.is_dir())
            .or_else(|| {
                std::env::var_os("WINDIR")
                    .map(std::path::PathBuf::from)
                    .map(|windir| windir.join("Fonts"))
                    .filter(|dir| dir.is_dir())
            })?;
        for name in candidates {
            let path = dir.join(name);
            match std::fs::read(&path) {
                Ok(bytes) => {
                    crate::mem_profile::log(&format!("skia system font {name} {}", bytes.len()));
                    return Some(&*Box::leak(bytes.into_boxed_slice()));
                }
                Err(_) => continue,
            }
        }
        None
    })
}

/// 设置屏字标：原版 "Segoe UI Variable Display" 600（系统字体，运行时读取）。
fn wordmark_font() -> &'static [u8] {
    system_font(&WORDMARK_SYSTEM, &["SegUIVar.ttf", "segUIVar.ttf"]).unwrap_or(FONT_600)
}

/// 「配置向导」顶栏字标：原版 "Segoe UI" 的 **SegoeUI-Bold** 静态字面。
fn wordmark_bold_font() -> &'static [u8] {
    system_font(&WORDMARK_BOLD_SYSTEM, &["segoeuib.ttf"]).unwrap_or(FONT_650)
}

/// checkbox 的 "✓"：Segoe UI Symbol（系统字体，运行时读取），缺失时用开源子集。
fn check_symbol_font() -> &'static [u8] {
    system_font(&CHECK_SYMBOL_SYSTEM, &["seguisym.ttf"]).unwrap_or(FONT_CHECK_FALLBACK)
}

/// 字标字体字节（供历史 egui 画笔 `egui_pen` 复用同一份运行时读取逻辑）。
pub(crate) fn wordmark_bytes() -> &'static [u8] {
    wordmark_font()
}

/// 与 `settings_models::Weight` 一一对应的字重档位。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    Regular,
    Medium,
    SemiBold,
    /// CSS `font-weight:550`（变量字体插值实例；其他屏未用到）。
    SemiBold550,
    /// `✓`（U+2713）的 800 字重子集字体（checkbox 对勾）。
    Check800,
    Title,
    Wordmark,
    /// "Segoe UI" Bold（静态字面，设置屏字标用的是 Variable Display 600）。
    WordmarkBold,
}

impl Weight {
    fn index(self) -> usize {
        match self {
            Weight::Regular => 0,
            Weight::Medium => 1,
            Weight::SemiBold => 2,
            Weight::SemiBold550 => 3,
            Weight::Check800 => 4,
            Weight::Title => 5,
            Weight::Wordmark => 6,
            Weight::WordmarkBold => 7,
        }
    }

    fn bytes(self) -> &'static [u8] {
        match self {
            Weight::Regular => FONT_400,
            Weight::Medium => FONT_500,
            Weight::SemiBold => FONT_600,
            Weight::SemiBold550 => FONT_550,
            Weight::Check800 => check_symbol_font(),
            Weight::Title => FONT_650,
            Weight::Wordmark => wordmark_font(),
            Weight::WordmarkBold => wordmark_bold_font(),
        }
    }
}

/// woff2 解码后的 ttf 字节（进程内常驻，`rustybuzz::Face` 借用它）。
///
/// **按字重懒加载**：每个字重只在首次真正被绘制用到时才解压 woff2 + 建 `Typeface`
/// （此前是全量 8 个字重一起解码，chat 屏只用 5 个，白发 3 个 ≈ 30 MiB + 30 MiB 副本）。
fn ttf(weight: Weight) -> Option<&'static [u8]> {
    *slot(weight).ttf.get_or_init(|| {
        // 系统字体（运行时从 `%WINDIR%\Fonts` 读取的 ttf）本身就是 ttf 字节：
        // 直接复用已泄漏的 'static 缓冲，不再复制、也不写字体缓存。
        // 但**回退字体**是仓库里的 woff2（开源字体），Skia 不认 woff2，必须先解压。
        if matches!(
            weight,
            Weight::Wordmark | Weight::WordmarkBold | Weight::Check800
        ) {
            let bytes = weight.bytes();
            if bytes.starts_with(b"wOF2") {
                return match crate::theme::decode_font_bytes(bytes) {
                    Ok(decoded) => {
                        crate::mem_profile::log(&format!(
                            "skia font {weight:?} fallback woff2 decoded"
                        ));
                        Some(Box::leak(decoded.into_boxed_slice()))
                    }
                    Err(error) => {
                        eprintln!("[skia] 字体 {weight:?} 回退解码失败: {error}");
                        None
                    }
                };
            }
            return Some(bytes);
        }
        // 默认走「解压后落盘 + 文件映射」；`TOO_FONT_MMAP_DISABLE=1` 退回堆常驻，便于对比。
        if !crate::mem_profile::flag("TOO_FONT_MMAP_DISABLE") {
            if let Some(bytes) = mmap_font(weight) {
                crate::mem_profile::log(&format!("skia font {weight:?} mmap"));
                return Some(bytes);
            }
        }
        let size = weight.bytes().len();
        match crate::theme::decode_font_bytes(weight.bytes()) {
            Ok(bytes) => {
                // 故意泄漏成 `'static`：`rustybuzz::Face` 与 Skia `Data`（`new_bytes`，
                // 不复制）共用同一份 ttf 字节，进程生命周期内只保留一份。
                let bytes: &'static [u8] = Box::leak(bytes.into_boxed_slice());
                if crate::mem_profile::enabled() {
                    eprintln!(
                        "[mem] skia font {:<12} woff2={:.2} MiB ttf={:.2} MiB (lazy)",
                        format!("{weight:?}"),
                        size as f64 / (1024.0 * 1024.0),
                        bytes.len() as f64 / (1024.0 * 1024.0)
                    );
                }
                crate::mem_profile::log(&format!("skia font {weight:?} decoded"));
                Some(bytes)
            }
            Err(e) => {
                eprintln!("[skia] 字体 {weight:?} 解码失败: {e}");
                None
            }
        }
    })
}

/// 进程内字体缓存目录：解压后的 ttf 落盘后按**文件映射**读取。
///
/// 这样 40 MiB 的 CJK ttf 不再常驻私有堆，而是按页从磁盘（系统文件缓存）读入，
/// 只有实际用到的 cmap/GPOS/hmtx/glyf 页常驻。首次运行会解压并写缓存（≈40 MiB），
/// 之后启动直接映射。
fn font_cache_dir() -> std::path::PathBuf {
    static DIR: OnceLock<std::path::PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        // 诊断/便携场景可显式指定缓存目录（沙箱内 TEMP 不可写时用）。
        if let Ok(dir) = std::env::var("TOO_FONT_CACHE_DIR") {
            return std::path::PathBuf::from(dir);
        }
        let mut candidates = Vec::new();
        #[cfg(windows)]
        if let Some(base) = std::env::var_os("LOCALAPPDATA") {
            candidates.push(
                std::path::PathBuf::from(base)
                    .join("TooDesktop")
                    .join("fontcache-v1"),
            );
        }
        candidates.push(std::env::temp_dir().join("too-desktop-egui-fontcache-v1"));
        candidates.push(
            std::env::current_dir()
                .unwrap_or_default()
                .join(".fontcache-v1"),
        );
        for dir in candidates {
            if cache_dir_writable(&dir) {
                return dir;
            }
        }
        std::env::temp_dir().join("too-desktop-egui-fontcache-v1")
    })
    .clone()
}

/// 缓存目录是否可写（仅用于选目录；实际写入失败时回退堆常驻）。
fn cache_dir_writable(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".write-test-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"ok").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

fn font_cache_path(weight: Weight) -> Option<std::path::PathBuf> {
    // FNV-1a 指纹：内嵌 woff2 变化时自动换缓存文件。
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in weight.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let dir = font_cache_dir();
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join(format!("{weight:?}-{hash:016x}.ttf")))
}

fn mmap_font(weight: Weight) -> Option<&'static [u8]> {
    let path = font_cache_path(weight)?;
    if !path.is_file() {
        let decoded = crate::theme::decode_font_bytes(weight.bytes()).ok()?;
        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
        if std::fs::write(&tmp, &decoded).is_ok() {
            if std::fs::rename(&tmp, &path).is_err() {
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::rename(&tmp, &path);
            }
            crate::mem_profile::log(&format!("skia font {weight:?} decoded to cache"));
        } else {
            let _ = std::fs::remove_file(&tmp);
            // 缓存目录不可写：退回堆常驻，行为与未启用映射一致。
            return Some(Box::leak(decoded.into_boxed_slice()));
        }
    }
    map_file(&path)
}

/// 把文件映射成进程生命周期内的只读字节（Windows：`CreateFileMapping` + `MapViewOfFile`）。
#[cfg(windows)]
fn map_file(path: &Path) -> Option<&'static [u8]> {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileMappingW(
            h_file: isize,
            attributes: *const core::ffi::c_void,
            protect: u32,
            max_high: u32,
            max_low: u32,
            name: *const u16,
        ) -> isize;
        fn MapViewOfFile(
            mapping: isize,
            access: u32,
            offset_high: u32,
            offset_low: u32,
            bytes: usize,
        ) -> *mut core::ffi::c_void;
    }
    const PAGE_READONLY: u32 = 0x02;
    const FILE_MAP_READ: u32 = 0x0004;

    let file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len() as usize;
    if len == 0 {
        return None;
    }
    // SAFETY: 文件句柄有效；映射只读；映射对象与视图故意不关闭（进程生命周期内复用）。
    let mapping = unsafe {
        CreateFileMappingW(
            file.as_raw_handle() as isize,
            std::ptr::null(),
            PAGE_READONLY,
            0,
            0,
            std::ptr::null(),
        )
    };
    if mapping == 0 {
        return None;
    }
    let ptr = unsafe { MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0) };
    if ptr.is_null() {
        return None;
    }
    std::mem::forget(file);
    // SAFETY: 视图长度 = 文件长度，映射常驻；只读切片不与 Rust 可变别名冲突。
    Some(unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) })
}

#[cfg(not(windows))]
fn map_file(path: &Path) -> Option<&'static [u8]> {
    let bytes = std::fs::read(path).ok()?;
    Some(Box::leak(bytes.into_boxed_slice()))
}

/// 单个字重的懒加载槽：ttf 原始字节、Skia `Typeface`、rustybuzz 整形面。
struct FontSlot {
    ttf: OnceLock<Option<&'static [u8]>>,
    typeface: OnceLock<Option<Typeface>>,
    face: OnceLock<Option<rustybuzz::Face<'static>>>,
}

impl FontSlot {
    const fn new() -> Self {
        Self {
            ttf: OnceLock::new(),
            typeface: OnceLock::new(),
            face: OnceLock::new(),
        }
    }
}

fn slot(weight: Weight) -> &'static FontSlot {
    static SLOTS: OnceLock<[FontSlot; 8]> = OnceLock::new();
    &SLOTS.get_or_init(|| std::array::from_fn(|_| FontSlot::new()))[weight.index()]
}

/// 字标字体所用变量轴：原仓库子集是**预实例化**的 "Segoe UI Variable Display 600"
/// （wght=600、opsz=36）。运行时读取系统里的完整变量字体时必须显式设轴，
/// 否则按默认实例（wght=400）渲染，字标会明显偏细。
const WORDMARK_AXES: [Coordinate; 2] = [
    Coordinate {
        axis: Coordinate::wght,
        value: 600.0,
    },
    Coordinate {
        axis: Coordinate::opsz,
        value: 36.0,
    },
];

/// 给字标 typeface 应用变量轴（其余字重是静态字体，不受影响）。
fn with_wordmark_variations(base: Option<Typeface>) -> Option<Typeface> {
    let base = base?;
    let position = VariationPosition {
        coordinates: &WORDMARK_AXES,
    };
    let arguments = FontArguments::new().set_variation_design_position(position);
    base.clone_with_arguments(&arguments).or(Some(base))
}

/// 取某字重的 Skia `Typeface`（进程内只解析一次）。
///
/// `Data::new_bytes` 复用上面的 `'static` ttf 字节，**不复制**（此前 `Data::new_copy`
/// 让 8 个字重各多占一份 ≈ 50 MiB 常驻）。
pub fn typeface(weight: Weight) -> Option<Typeface> {
    slot(weight)
        .typeface
        .get_or_init(|| {
            let bytes = ttf(weight)?;
            // SAFETY: `bytes` 由 `ttf()` 泄漏成 `'static`，一定比 `Data`/`Typeface` 活得久。
            let data = unsafe { Data::new_bytes(bytes) };
            crate::mem_profile::log(&format!("skia typeface {weight:?} begin"));
            // `FontMgr` 不是 Sync，不能放进 static；每个字重建一次（只在首次绘制该字重时）。
            let tf = FontMgr::new().new_from_data(data, None);
            let tf = if weight == Weight::Wordmark {
                with_wordmark_variations(tf)
            } else {
                tf
            };
            crate::mem_profile::log(&format!("skia typeface {weight:?} done"));
            tf
        })
        .clone()
}

/// rustybuzz 的整形面（与 Skia `Typeface` 共用同一份 ttf 字节）。
fn face(weight: Weight) -> Option<&'static rustybuzz::Face<'static>> {
    slot(weight)
        .face
        .get_or_init(|| {
            let bytes = ttf(weight)?;
            let mut face = rustybuzz::Face::from_slice(bytes, 0)?;
            if weight == Weight::Wordmark {
                // 整形也必须用同一组变量轴，否则前进量/字距会按默认 400 计算。
                face.set_variations(&[
                    rustybuzz::Variation {
                        tag: rustybuzz::ttf_parser::Tag::from_bytes(b"wght"),
                        value: 600.0,
                    },
                    rustybuzz::Variation {
                        tag: rustybuzz::ttf_parser::Tag::from_bytes(b"opsz"),
                        value: 36.0,
                    },
                ]);
            }
            Some(face)
        })
        .as_ref()
}

/// 整形后的单个字形：Skia 字形 ID + 相对行首的设备像素位置。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapedGlyph {
    pub glyph: GlyphId,
    /// 相对行首（origin）的 x 偏移（设备像素，含 GPOS 字距与 letter-spacing）。
    pub x: f32,
    /// 相对基线的 y 偏移（设备像素；横排为 0）。
    pub y: f32,
}

/// 整形结果：逐字形位置 + 整行前进量（设备像素）。
#[derive(Debug, Clone, PartialEq)]
pub struct ShapedText {
    pub glyphs: Vec<ShapedGlyph>,
    pub width: f32,
}

/// 用 rustybuzz（HarfBuzz 的纯 Rust 实现）整形一行文本，返回逐字形设备像素位置。
///
/// `size_dev` 为设备像素字号；`letter_spacing_dev` 为设备像素字距（CSS
/// `letter-spacing` 语义：每个字符簇后累加一次，含最后一个字符）。
pub fn shape(
    weight: Weight,
    size_dev: f32,
    text: &str,
    letter_spacing_dev: f32,
) -> Option<ShapedText> {
    let face = face(weight)?;
    let upem = face.units_per_em() as f32;
    let scale = size_dev / upem;
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    let shaped = rustybuzz::shape(face, &[], buffer);

    let mut glyphs = Vec::with_capacity(shaped.len());
    let mut pen_x = 0.0f32;
    let mut last_cluster = u32::MAX;
    let mut cluster_index = -1i32;
    for (info, pos) in shaped
        .glyph_infos()
        .iter()
        .zip(shaped.glyph_positions().iter())
    {
        if info.cluster != last_cluster {
            last_cluster = info.cluster;
            cluster_index += 1;
        }
        let spacing = cluster_index as f32 * letter_spacing_dev;
        glyphs.push(ShapedGlyph {
            glyph: info.glyph_id as GlyphId,
            x: pen_x + pos.x_offset as f32 * scale + spacing,
            y: pos.y_offset as f32 * scale,
        });
        pen_x += pos.x_advance as f32 * scale;
    }
    let width = pen_x + cluster_index as f32 * letter_spacing_dev;
    Some(ShapedText { glyphs, width })
}

/// 字形推进量的取整策略（Chromium 的亚像素定位模式标定用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapGlyphX {
    /// 不取整：每个字形按精确的分数设备像素绘制，由 Skia 量化到 1/4 相位。
    None,
    /// 每个字形原点取整到整设备像素（推进量仍为分数）。
    Origin,
    /// 每个字形原点与推进量都取整到整设备像素。
    Advance,
}

impl SnapGlyphX {
    pub fn to_round(self, v: f32) -> f32 {
        match self {
            SnapGlyphX::None => v,
            SnapGlyphX::Origin | SnapGlyphX::Advance => v.round(),
        }
    }

    /// 是否为「推进量也取整」模式。
    pub fn rounds_advance(self) -> bool {
        self == SnapGlyphX::Advance
    }
}

/// 文字渲染参数（Chromium/Blink 在 Windows 上的组合；标定见 text-spike REPORT §3）。
#[derive(Debug, Clone, Copy)]
pub struct TextConfig {
    /// 亚像素定位（Skia 把 x 量化到 1/4 像素；Chromium GPU 文本开启）。
    pub subpixel: bool,
    /// hinting：字体无 hint（Noto Sans SC），Chromium 用 none。
    pub hinting: FontHinting,
    /// 边缘模式：`SubpixelAntiAlias` = ClearType 3×1 LCD（参考图有彩色亚像素边）。
    pub edging: Edging,
    /// 是否使用线性度量（Chromium 不用）。
    pub linear_metrics: bool,
    /// 字形 x 取整策略（标定用，默认不取整）。
    pub snap_glyph_x: SnapGlyphX,
}

impl Default for TextConfig {
    fn default() -> Self {
        Self {
            subpixel: true,
            hinting: FontHinting::None,
            edging: Edging::SubpixelAntiAlias,
            linear_metrics: false,
            snap_glyph_x: SnapGlyphX::None,
        }
    }
}

impl TextConfig {
    /// 从环境变量读取标定开关（`SKIA_TEXT_SNAP`、`SKIA_TEXT_HINT`）。
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        cfg.snap_glyph_x = match std::env::var("SKIA_TEXT_SNAP").ok().as_deref() {
            Some("1") => SnapGlyphX::Origin,
            Some("2") => SnapGlyphX::Advance,
            _ => SnapGlyphX::None,
        };
        // 字重/字体文件的 hinting 标定（仅标定用；默认 none，与 Chromium 的
        // Noto Sans SC 一致）。`SKIA_TEXT_HINT=1|2|3` → slight/normal/full。
        cfg.hinting = match std::env::var("SKIA_TEXT_HINT").ok().as_deref() {
            Some("1") => FontHinting::Slight,
            Some("2") => FontHinting::Normal,
            Some("3") => FontHinting::Full,
            _ => cfg.hinting,
        };
        cfg
    }
}

/// 建立指定字重/字号的 Skia `Font`（字号单位 = 设备像素）。
pub fn font(weight: Weight, size_dev: f32, cfg: TextConfig) -> Option<Font> {
    let typeface = typeface(weight)?;
    let mut font = Font::from_typeface(typeface, size_dev);
    font.set_subpixel(cfg.subpixel);
    font.set_hinting(cfg.hinting);
    font.set_edging(cfg.edging);
    font.set_linear_metrics(cfg.linear_metrics);
    font.set_embedded_bitmaps(true);
    Some(font)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 混排长正文的整形位置必须与 Blink 参考图布局一致（DOM 逐字符 x）：
    /// 「对话、听懂你说话、TA 的声音…」13px/400，第 10 个字符 A 相对行首
    /// 124.163 CSS px（T 的 7.787 前进量 + GPOS “TA” 字距 -0.624），
    /// 第 12 个字（的）相对行首 134.975 CSS px。Skia 自身测量不含字距（+0.624 偏差），
    /// 这正是 2.2k 像素差异的根因。
    #[test]
    fn shaping_matches_blink_layout() {
        let text = "对话、听懂你说话、TA 的声音、生图 · 共 20.1 GB";
        let dpi = 1.25;
        let shaped = shape(Weight::Regular, 13.0 * dpi, text, 0.0).expect("整形失败");
        let xs: Vec<f32> = shaped.glyphs.iter().map(|g| g.x / dpi).collect();
        assert!(
            (xs[10] - 124.163).abs() < 0.01,
            "A 的位置 {} 与 Blink 不符",
            xs[10]
        );
        assert!(
            (xs[12] - 134.975).abs() < 0.02,
            "的 的位置 {} 与 Blink 不符",
            xs[12]
        );
        // 不带字距的朴素累加会多出 0.624 CSS px，这里必须已修正。
        let naive: f32 = text
            .chars()
            .take(10)
            .map(|c| {
                font(Weight::Regular, 13.0 * dpi, TextConfig::default())
                    .unwrap()
                    .measure_str(c.to_string(), None)
                    .0
                    / dpi
            })
            .sum();
        assert!(xs[10] < naive - 0.5, "rustybuzz 整形未应用 GPOS 字距");
    }
}
