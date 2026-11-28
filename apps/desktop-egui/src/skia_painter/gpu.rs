//! Skia Ganesh（GL 后端）离屏渲染环境：`DirectContext` + 2000×1250 级 GPU `Surface`
//! + RGBA8 读回。
//!
//! 关键参数（与 `native/text-spike/REPORT.md` 的结论一致，勿随意改）：
//! - `SkSurfaceProps`：`PixelGeometry::RGBH`（LCD 亚像素条为 RGB 水平排列）+ 默认 flags；
//!   Chromium 在 Windows/125% DPI 下就是 `kRGB_H`，缺了它文字会退化成灰度 AA。
//! - `ImageInfo`：RGBA8888 / Premul / **无 color space**（与 Chromium 的 8888 画布相同：
//!   合成在 sRGB 编码值上做，而不是线性空间）。
//! - `SurfaceOrigin::TopLeft`：读回行序与 PNG 一致，避免上下翻转。
//! - 不做 MSAA（`sample_count = 0`）：Chromium 的形状/文字 AA 来自 Skia 覆盖率，不是 MSAA。

use skia_safe::{
    gpu, AlphaType, ColorType, ImageInfo, PixelGeometry, Surface, SurfaceProps, SurfacePropsFlags,
};

use super::gl::WglContext;

/// Skia-Ganesh 上下文 + 其挂载的 WGL 上下文。
///
/// **字段顺序必须是 `ctx` 在前、`gl` 在后**：Rust 按声明顺序 Drop，Skia 的 Ganesh 上下文
/// 释放时要调用 GL（删除纹理/FBO），必须还有 current context；否则在某些驱动上会挂死。
pub struct SkiaGpu {
    ctx: gpu::DirectContext,
    gl: WglContext,
    /// GL_VENDOR / GL_RENDERER / GL_VERSION，报告与日志用。
    pub gl_info: (String, String, String),
}

impl SkiaGpu {
    pub fn new() -> Result<Self, String> {
        let gl = WglContext::new()?;
        let gl_info = gl.gl_info();
        let interface = gpu::interfaces::make_win()
            .or_else(gpu::gl::Interface::new_native)
            .ok_or_else(|| {
                "Skia GL 接口创建失败（wglGetProcAddress/opengl32 加载失败）".to_string()
            })?;
        if !interface.validate() {
            return Err("Skia GL 接口 validate() 失败（当前上下文缺少必需的 GL 入口）".into());
        }
        let ctx = gpu::direct_contexts::make_gl(interface, None)
            .ok_or_else(|| "GrDirectContext::MakeGL 失败（Skia 拒绝该 GL 上下文）".to_string())?;
        Ok(Self { gl, ctx, gl_info })
    }

    /// 设备像素尺寸的 GPU 离屏 surface（RGBA8 premul，TopLeft，RGB_H，无 MSAA）。
    pub fn surface(&mut self, width: i32, height: i32) -> Result<Surface, String> {
        let info = ImageInfo::new(
            (width, height),
            ColorType::RGBA8888,
            AlphaType::Premul,
            None,
        );
        let props = surface_props();
        gpu::surfaces::render_target(
            &mut self.ctx,
            gpu::Budgeted::Yes,
            &info,
            0,
            gpu::SurfaceOrigin::TopLeft,
            Some(&props),
            None,
            None,
        )
        .ok_or_else(|| format!("Skia GPU render_target 创建失败（{width}x{height}）"))
    }

    /// 强制把 Ganesh 命令提交到 GL（读回前调用，保证可见性；`readPixels` 自身也会 sync）。
    pub fn flush(&mut self) {
        self.ctx.flush_and_submit();
    }

    /// 释放 GPU 上的缓存资源（字形 atlas / 纹理），报告里的内存测量用。
    pub fn purge(&mut self) {
        self.ctx
            .purge_unlocked_resources(gpu::PurgeResourceOptions::AllResources);
    }

    pub fn gl(&self) -> &WglContext {
        &self.gl
    }
}

/// 把 GPU surface 读回成 RGBA8 premultiplied 字节。
pub fn read_rgba(surface: &mut Surface) -> Result<(i32, i32, Vec<u8>), String> {
    let (w, h) = (surface.width(), surface.height());
    let row_bytes = (w * 4) as usize;
    let info = ImageInfo::new((w, h), ColorType::RGBA8888, AlphaType::Premul, None);
    let mut pixels = vec![0u8; row_bytes * h as usize];
    if !surface.read_pixels(&info, &mut pixels, row_bytes, (0, 0)) {
        return Err("SkSurface::readPixels 失败".into());
    }
    Ok((w, h, pixels))
}

/// GPU 表面的 Skia surface props。
///
/// 默认：`RGB_H`（LCD 亚像素条为 RGB 水平）+ **text contrast=1.0、gamma=0（sRGB）**。
/// 后者不是 Skia 的编译默认值（默认是 0.5 / 0），而是 125% DPI 下与 Chromium GPU
/// 参考图逐像素对齐的标定值（与 `native/text-spike/REPORT.md` §2.2 的反推一致：
/// contrast=1.0、gamma=sRGB）。标定用环境变量 `SKIA_TEXT_CONTRAST` / `SKIA_TEXT_GAMMA`
/// 可覆盖。
///
/// 共用方：离屏 surface（[`SkiaGpu::surface`]）与窗口帧缓冲（`skia_painter::live`，
/// FBO 0）必须用**同一套** props，否则文字 LCD 光栅会不一致。
pub(crate) fn surface_props() -> SurfaceProps {
    let contrast = std::env::var("SKIA_TEXT_CONTRAST")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(1.0);
    let gamma = std::env::var("SKIA_TEXT_GAMMA")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(0.0);
    SurfaceProps::new_with_text_properties(
        SurfacePropsFlags::default(),
        PixelGeometry::RGBH,
        contrast,
        gamma,
    )
}

/// RGBA8 premultiplied（本基座所有 surface 均为不透明，premul == straight）→ PNG。
pub fn write_png(
    path: &std::path::Path,
    width: i32,
    height: i32,
    rgba: &[u8],
) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("创建目录失败 {}: {e}", dir.display()))?;
        }
    }
    let img = image::RgbaImage::from_raw(width as u32, height as u32, rgba.to_vec())
        .ok_or_else(|| "RGBA 缓冲区尺寸与画布不一致".to_string())?;
    img.save(path)
        .map_err(|e| format!("PNG 写入失败 {}: {e}", path.display()))
}

/// 进程内存：(当前工作集 MiB, 峰值工作集 MiB)。Windows 专用，其他平台返回 (0,0)。
pub fn process_memory_mib() -> (f64, f64) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            let mib = |b: usize| b as f64 / (1024.0 * 1024.0);
            return (mib(pmc.WorkingSetSize), mib(pmc.PeakWorkingSetSize));
        }
        (0.0, 0.0)
    }
    #[cfg(not(windows))]
    {
        (0.0, 0.0)
    }
}

/// 进程私有提交字节（MiB，`PROCESS_MEMORY_COUNTERS::PagefileUsage`）。Windows 专用。
pub fn process_private_mib() -> f64 {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            return pmc.PagefileUsage as f64 / (1024.0 * 1024.0);
        }
        0.0
    }
    #[cfg(not(windows))]
    {
        0.0
    }
}
