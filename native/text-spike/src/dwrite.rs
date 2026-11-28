//! DirectWrite interop: load a font file, get glyph advances, render ClearType
//! coverage (3x1) and draw through `IDWriteBitmapRenderTarget`.
//!
//! Two paths are exposed because Chromium uses both layers in different places:
//!
//! 1. `render_glyph_coverage` calls `IDWriteGlyphRunAnalysis` /
//!    `CreateAlphaTexture(DWRITE_TEXTURE_CLEARTYPE_3x1)`, exactly what Skia's
//!    `SkScalerContext_DW` consumes before applying its own gamma LUT and
//!    `blend_lcd16_opaque`.
//! 2. `render_native_bitmap` uses `IDWriteBitmapRenderTarget` +
//!    `IDWriteRenderingParams`, i.e. DirectWrite's own ClearType compositing.

#![cfg(windows)]

use anyhow::{bail, Context, Result};
use std::ffi::OsStr;
use std::mem::ManuallyDrop;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

/// RAII COM apartment for the process.
pub struct Apartment;

impl Apartment {
    /// Initializes an MTA. Idempotent enough for a short-lived CLI.
    pub fn new() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .context("CoInitializeEx")?;
        }
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

/// Rendering mode choices relevant to Chromium's font stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// `DWRITE_RENDERING_MODE_NATURAL` (ClearType with subpixel positioning).
    Natural,
    /// `DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC` (Chromium's choice for this
    /// font, because its gasp table requests symmetric smoothing).
    NaturalSymmetric,
    /// `DWRITE_RENDERING_MODE_GDI_CLASSIC`.
    GdiClassic,
    /// `DWRITE_RENDERING_MODE_GDI_NATURAL`.
    GdiNatural,
}

impl Mode {
    /// All modes swept by the experiment.
    pub const ALL: [Mode; 4] = [
        Mode::Natural,
        Mode::NaturalSymmetric,
        Mode::GdiClassic,
        Mode::GdiNatural,
    ];

    /// DWrite enum value.
    pub fn dwrite(self) -> DWRITE_RENDERING_MODE {
        match self {
            Mode::Natural => DWRITE_RENDERING_MODE_NATURAL,
            Mode::NaturalSymmetric => DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
            Mode::GdiClassic => DWRITE_RENDERING_MODE_GDI_CLASSIC,
            Mode::GdiNatural => DWRITE_RENDERING_MODE_GDI_NATURAL,
        }
    }

    /// Stable name for CSV/report output.
    pub fn name(self) -> &'static str {
        match self {
            Mode::Natural => "natural",
            Mode::NaturalSymmetric => "natural-symmetric",
            Mode::GdiClassic => "gdi-classic",
            Mode::GdiNatural => "gdi-natural",
        }
    }
}

/// How the fractional part of a glyph pen position is quantized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhaseMode {
    /// Pass the exact fractional device-pixel position to DirectWrite.
    Exact,
    /// Round to the nearest 1/4 px (Skia's LCD subpixel grid).
    Quarter,
    /// Floor to 1/4 px.
    QuarterFloor,
    /// Round to the nearest 1/8 px.
    Eighth,
}

impl PhaseMode {
    /// All phase modes swept by the experiment.
    pub const ALL: [PhaseMode; 4] = [
        PhaseMode::Exact,
        PhaseMode::Quarter,
        PhaseMode::QuarterFloor,
        PhaseMode::Eighth,
    ];

    /// Stable name for CSV/report output.
    pub fn name(self) -> &'static str {
        match self {
            PhaseMode::Exact => "exact",
            PhaseMode::Quarter => "quarter",
            PhaseMode::QuarterFloor => "quarter-floor",
            PhaseMode::Eighth => "eighth",
        }
    }

    /// Quantizes a device-pixel x coordinate.
    pub fn apply(self, x: f32) -> f32 {
        match self {
            PhaseMode::Exact => x,
            PhaseMode::Quarter => (x * 4.0).round() / 4.0,
            PhaseMode::QuarterFloor => (x * 4.0).floor() / 4.0,
            PhaseMode::Eighth => (x * 8.0).round() / 8.0,
        }
    }
}

/// One glyph with its device-pixel pen position.
#[derive(Clone, Debug)]
pub struct PositionedGlyph {
    /// Glyph id in the loaded face.
    pub id: u16,
    /// Absolute device-pixel pen x.
    pub x: f32,
}

/// A loaded font face plus the metrics needed for layout.
pub struct Face {
    factory: IDWriteFactory,
    factory2: Option<IDWriteFactory2>,
    face: IDWriteFontFace,
    metrics: DWRITE_FONT_METRICS,
}

impl Face {
    /// Loads a TrueType/OpenType file and creates a DirectWrite font face.
    pub fn load(path: &Path) -> Result<Self> {
        let (factory, factory2) = create_factory()?;
        let file = load_file(&factory, path)?;
        let face = unsafe {
            factory
                .CreateFontFace(
                    DWRITE_FONT_FACE_TYPE_TRUETYPE,
                    &[Some(file)],
                    0,
                    DWRITE_FONT_SIMULATIONS_NONE,
                )
                .context("CreateFontFace")?
        };
        Ok(finish(factory, factory2, face))
    }

    /// Loads a variable font and instantiates it at `weight` via DWrite's axis
    /// API. Chromium uses the variable webfont with `font-weight: 650`; this
    /// path checks whether DWrite's interpolation differs from the fontTools
    /// static instances in `assets/fonts`.
    pub fn load_variable(path: &Path, weight: f32) -> Result<Self> {
        let (factory, factory2) = create_factory()?;
        let file = load_file(&factory, path)?;
        let factory6 = factory
            .cast::<IDWriteFactory6>()
            .context("IDWriteFactory6 unavailable")?;
        let axes = [DWRITE_FONT_AXIS_VALUE {
            axisTag: DWRITE_FONT_AXIS_TAG_WEIGHT,
            value: weight,
        }];
        let reference = unsafe {
            factory6
                .CreateFontFaceReference(&file, 0, DWRITE_FONT_SIMULATIONS_NONE, &axes)
                .context("CreateFontFaceReference(axis values)")?
        };
        let face3 = unsafe { reference.CreateFontFace().context("CreateFontFace(axis)")? };
        let face: IDWriteFontFace = face3.cast().context("cast IDWriteFontFace3")?;
        Ok(finish(factory, factory2, face))
    }

    /// Units per em from `DWRITE_FONT_METRICS`.
    pub fn units_per_em(&self) -> u16 {
        self.metrics.designUnitsPerEm
    }

    /// hhea ascent in font units.
    pub fn ascent_units(&self) -> u16 {
        self.metrics.ascent
    }

    /// hhea descent in font units (positive below baseline).
    pub fn descent_units(&self) -> u16 {
        self.metrics.descent
    }

    /// Maps a string to glyph ids and advances at `em` device pixels.
    ///
    /// This is a one-glyph-per-char cmap lookup without kerning/GPOS. The three
    /// measured samples are CJK + digits, where Chromium's HarfBuzz shaping
    /// yields exactly these advances (verified against the DOM rect widths in
    /// `docs/.../reference-geometry-chat.json`).
    pub fn layout(&self, text: &str, em: f32) -> Result<Vec<PositionedGlyph>> {
        let codepoints: Vec<u32> = text.chars().map(u32::from).collect();
        let mut ids = vec![0u16; codepoints.len()];
        unsafe {
            self.face
                .GetGlyphIndices(
                    codepoints.as_ptr(),
                    codepoints.len() as u32,
                    ids.as_mut_ptr(),
                )
                .context("GetGlyphIndices")?;
        }
        let mut metrics = vec![DWRITE_GLYPH_METRICS::default(); ids.len()];
        unsafe {
            self.face
                .GetDesignGlyphMetrics(ids.as_ptr(), ids.len() as u32, metrics.as_mut_ptr(), false)
                .context("GetDesignGlyphMetrics")?;
        }
        let scale = em / f32::from(self.metrics.designUnitsPerEm);
        let mut pen = 0.0f32;
        let mut out = Vec::with_capacity(ids.len());
        for (id, m) in ids.into_iter().zip(metrics) {
            out.push(PositionedGlyph { id, x: pen });
            pen += m.advanceWidth as f32 * scale;
        }
        Ok(out)
    }

    /// Total advance of `text` at `em` device pixels.
    pub fn measure(&self, text: &str, em: f32) -> Result<f32> {
        let g = self.layout(text, em)?;
        let mut last = 0.0;
        for glyph in &g {
            last = glyph.x;
        }
        // Recompute because `x` is the pen start; get the advance from metrics.
        let codepoints: Vec<u32> = text.chars().map(u32::from).collect();
        let mut ids = vec![0u16; codepoints.len()];
        unsafe {
            self.face.GetGlyphIndices(
                codepoints.as_ptr(),
                codepoints.len() as u32,
                ids.as_mut_ptr(),
            )?;
        }
        let mut metrics = vec![DWRITE_GLYPH_METRICS::default(); ids.len()];
        unsafe {
            self.face.GetDesignGlyphMetrics(
                ids.as_ptr(),
                ids.len() as u32,
                metrics.as_mut_ptr(),
                false,
            )?;
        }
        let scale = em / f32::from(self.metrics.designUnitsPerEm);
        let total: f32 = metrics.iter().map(|m| m.advanceWidth as f32 * scale).sum();
        if last.is_nan() {
            bail!("invalid layout");
        }
        Ok(total)
    }
}

/// Creates the shared DirectWrite factory and its factory2 view.
fn create_factory() -> Result<(IDWriteFactory, Option<IDWriteFactory2>)> {
    let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
        .context("DWriteCreateFactory")?;
    let factory2 = factory.cast::<IDWriteFactory2>().ok();
    Ok((factory, factory2))
}

/// Creates an `IDWriteFontFile` for a local path.
fn load_file(factory: &IDWriteFactory, path: &Path) -> Result<IDWriteFontFile> {
    let wide: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        factory
            .CreateFontFileReference(PCWSTR(wide.as_ptr()), None)
            .with_context(|| format!("CreateFontFileReference({})", path.display()))
    }
}

/// Common tail of both face constructors.
fn finish(
    factory: IDWriteFactory,
    factory2: Option<IDWriteFactory2>,
    face: IDWriteFontFace,
) -> Face {
    let mut metrics = DWRITE_FONT_METRICS::default();
    unsafe { face.GetMetrics(&mut metrics) };
    Face {
        factory,
        factory2,
        face,
        metrics,
    }
}

/// A DirectWrite ClearType coverage texture.
#[derive(Clone, Debug, Default)]
pub struct Coverage {
    /// Left edge in the coordinate space of the baseline origin.
    pub left: i32,
    /// Top edge in the coordinate space of the baseline origin.
    pub top: i32,
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// `width * height * 3` bytes, RGB coverage per pixel.
    pub data: Vec<u8>,
}

impl Coverage {
    /// Number of set pixels (any channel > 0).
    pub fn ink_pixels(&self) -> usize {
        self.data
            .chunks_exact(3)
            .filter(|p| p.iter().any(|&v| v > 0))
            .count()
    }
}

/// Renders a single glyph's ClearType 3x1 coverage at `(pen_x, baseline_y)`.
///
/// The returned `left`/`top` are absolute integer device-pixel coordinates in
/// the same space as `pen_x`/`baseline_y` (well, relative to the run origin:
/// the caller adds the origin when compositing). DirectWrite returns integer
/// bounds via `GetAlphaTextureBounds`.
#[allow(clippy::too_many_arguments)]
pub fn render_glyph_coverage(
    face: &Face,
    glyph: u16,
    em: f32,
    pen_x: f32,
    baseline_y: f32,
    mode: Mode,
    gridfit: bool,
    antialias: bool,
) -> Result<Coverage> {
    let advance = 0.0f32;
    let offset = DWRITE_GLYPH_OFFSET::default();
    let glyph_run = DWRITE_GLYPH_RUN {
        fontFace: ManuallyDrop::new(Some(face.face.clone())),
        fontEmSize: em,
        glyphCount: 1,
        glyphIndices: &glyph,
        glyphAdvances: &advance,
        glyphOffsets: &offset,
        isSideways: false.into(),
        bidiLevel: 0,
    };
    let analysis = if let (Some(factory2), true) = (face.factory2.as_ref(), antialias) {
        // The factory2 path exposes grid fit + antialias explicitly, which is
        // what Skia uses for grayscale and for gridfit-disabled rendering.
        unsafe {
            factory2.CreateGlyphRunAnalysis(
                &glyph_run,
                None,
                mode.dwrite(),
                DWRITE_MEASURING_MODE_NATURAL,
                if gridfit {
                    DWRITE_GRID_FIT_MODE_ENABLED
                } else {
                    DWRITE_GRID_FIT_MODE_DISABLED
                },
                DWRITE_TEXT_ANTIALIAS_MODE_CLEARTYPE,
                pen_x,
                baseline_y,
            )
        }
    } else if gridfit {
        unsafe {
            face.factory.CreateGlyphRunAnalysis(
                &glyph_run,
                1.0,
                None,
                mode.dwrite(),
                DWRITE_MEASURING_MODE_NATURAL,
                pen_x,
                baseline_y,
            )
        }
    } else {
        // No factory2: fall back to the factory1 call; gridfit cannot be
        // disabled without IDWriteFactory2.
        unsafe {
            face.factory.CreateGlyphRunAnalysis(
                &glyph_run,
                1.0,
                None,
                DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                DWRITE_MEASURING_MODE_NATURAL,
                pen_x,
                baseline_y,
            )
        }
    }
    .context("CreateGlyphRunAnalysis")?;

    let bounds: RECT = unsafe {
        analysis
            .GetAlphaTextureBounds(DWRITE_TEXTURE_CLEARTYPE_3x1)
            .context("GetAlphaTextureBounds")?
    };
    let width = (bounds.right - bounds.left).max(0) as usize;
    let height = (bounds.bottom - bounds.top).max(0) as usize;
    if width == 0 || height == 0 {
        return Ok(Coverage {
            left: bounds.left,
            top: bounds.top,
            ..Coverage::default()
        });
    }
    let mut data = vec![0u8; width * height * 3];
    unsafe {
        analysis
            .CreateAlphaTexture(DWRITE_TEXTURE_CLEARTYPE_3x1, &bounds, &mut data)
            .context("CreateAlphaTexture")?;
    }
    Ok(Coverage {
        left: bounds.left,
        top: bounds.top,
        width,
        height,
        data,
    })
}

/// Native DirectWrite ClearType drawing parameters.
#[derive(Clone, Copy, Debug)]
pub struct NativeParams {
    /// `IDWriteRenderingParams::GetGamma`.
    pub gamma: f32,
    /// `IDWriteRenderingParams::GetEnhancedContrast`.
    pub enhanced_contrast: f32,
    /// `IDWriteRenderingParams::GetClearTypeLevel`.
    pub cleartype_level: f32,
    /// Display subpixel order.
    pub pixel_geometry: DWRITE_PIXEL_GEOMETRY,
}

impl Default for NativeParams {
    fn default() -> Self {
        Self {
            gamma: 1.8,
            enhanced_contrast: 0.5,
            cleartype_level: 1.0,
            pixel_geometry: DWRITE_PIXEL_GEOMETRY_RGB,
        }
    }
}

/// Renders a whole glyph run through `IDWriteBitmapRenderTarget`.
///
/// The returned RGB image is `width * height * 3`; `background` is filled first
/// so DirectWrite's own ClearType blend can be compared directly with the
/// Chromium/Skia blend model.
#[allow(clippy::too_many_arguments)]
pub fn render_native_bitmap(
    face: &Face,
    text: &str,
    em: f32,
    baseline_x: f32,
    baseline_y: f32,
    width: u32,
    height: u32,
    background: [u8; 3],
    color: [u8; 3],
    params: NativeParams,
    mode: Mode,
) -> Result<Vec<u8>> {
    let codepoints: Vec<u32> = text.chars().map(u32::from).collect();
    let mut ids = vec![0u16; codepoints.len()];
    unsafe {
        face.face.GetGlyphIndices(
            codepoints.as_ptr(),
            codepoints.len() as u32,
            ids.as_mut_ptr(),
        )?;
    }
    let advances: Vec<f32> = {
        let mut metrics = vec![DWRITE_GLYPH_METRICS::default(); ids.len()];
        unsafe {
            face.face.GetDesignGlyphMetrics(
                ids.as_ptr(),
                ids.len() as u32,
                metrics.as_mut_ptr(),
                false,
            )?;
        }
        let scale = em / f32::from(face.metrics.designUnitsPerEm);
        metrics
            .iter()
            .map(|m| m.advanceWidth as f32 * scale)
            .collect()
    };
    let offsets = vec![DWRITE_GLYPH_OFFSET::default(); ids.len()];
    let glyph_run = DWRITE_GLYPH_RUN {
        fontFace: ManuallyDrop::new(Some(face.face.clone())),
        fontEmSize: em,
        glyphCount: ids.len() as u32,
        glyphIndices: ids.as_ptr(),
        glyphAdvances: advances.as_ptr(),
        glyphOffsets: offsets.as_ptr(),
        isSideways: false.into(),
        bidiLevel: 0,
    };
    let hdc: HDC = unsafe { CreateCompatibleDC(None) };
    if hdc.is_invalid() {
        bail!("CreateCompatibleDC failed");
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let dib = unsafe {
        CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .context("CreateDIBSection")?
    };
    if bits.is_null() {
        bail!("CreateDIBSection returned null bits");
    }
    let old = unsafe { SelectObject(hdc, dib.into()) };
    // Pre-fill the DIB with the background colour (BGRA byte order).
    unsafe {
        let px =
            std::slice::from_raw_parts_mut(bits as *mut u8, width as usize * height as usize * 4);
        for chunk in px.chunks_exact_mut(4) {
            chunk[0] = background[2];
            chunk[1] = background[1];
            chunk[2] = background[0];
            chunk[3] = 255;
        }
    }
    let result = (|| -> Result<()> {
        let gdi = unsafe { face.factory.GetGdiInterop() }.context("GetGdiInterop")?;
        let target = unsafe { gdi.CreateBitmapRenderTarget(Some(hdc), width, height) }
            .context("CreateBitmapRenderTarget")?;
        unsafe {
            target.SetPixelsPerDip(1.0)?;
            let rendering_params = face
                .factory
                .CreateCustomRenderingParams(
                    params.gamma,
                    params.enhanced_contrast,
                    params.cleartype_level,
                    params.pixel_geometry,
                    mode.dwrite(),
                )
                .context("CreateCustomRenderingParams")?;
            let colorref =
                COLORREF((color[0] as u32) | ((color[1] as u32) << 8) | ((color[2] as u32) << 16));
            target
                .DrawGlyphRun(
                    baseline_x,
                    baseline_y,
                    DWRITE_MEASURING_MODE_NATURAL,
                    &glyph_run,
                    &rendering_params,
                    colorref,
                    None,
                )
                .context("DrawGlyphRun")?;
        }
        Ok(())
    })();
    let mut out = vec![0u8; width as usize * height as usize * 3];
    if result.is_ok() {
        let px = unsafe {
            std::slice::from_raw_parts(bits as *const u8, width as usize * height as usize * 4)
        };
        for (i, o) in out.chunks_exact_mut(3).enumerate() {
            o[0] = px[i * 4 + 2];
            o[1] = px[i * 4 + 1];
            o[2] = px[i * 4];
        }
    }
    unsafe {
        SelectObject(hdc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(hdc);
    }
    result?;
    Ok(out)
}

/// Reads the system `IDWriteRenderingParams` (ClearType tuner values).
pub fn system_rendering_params() -> Result<NativeParams> {
    let (factory, _) = create_factory()?;
    let params = unsafe { factory.CreateRenderingParams() }.context("CreateRenderingParams")?;
    Ok(NativeParams {
        gamma: unsafe { params.GetGamma() },
        enhanced_contrast: unsafe { params.GetEnhancedContrast() },
        cleartype_level: unsafe { params.GetClearTypeLevel() },
        pixel_geometry: unsafe { params.GetPixelGeometry() },
    })
}
