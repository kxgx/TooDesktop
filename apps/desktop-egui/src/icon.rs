//! 品牌图标：窗口 / 任务栏图标（原版 PNG 直引 + Windows 从同一 ico 取帧）。
//!
//! 原版来源（apps/desktop/main/index.ts）：
//! - exe 图标：electron-builder `win.icon: resources/branding/TooDesktop.ico`；
//! - 主窗口图标：`:541` `icon: join(branding, 'TooDesktop.ico')`；
//! - 托盘图标：`:588` `nativeImage.createFromPath(join(branding, 'icon-32.png'))`
//!   （egui 尚无托盘，列为后续项）。
//!
//! `TooDesktop.ico` 的 256×256 帧与 `icon-256.png` 逐像素相同，16–128 帧是
//! 256 帧的 Lanczos3 缩小。eframe 的 `with_icon` 只接受单张 RGBA：按任务要求
//! 用 `icon-256.png` 解码出 `IconData`。但 eframe 会用 image crate 的 Lanczos3
//! 再缩到系统尺寸，与 Electron 让 Windows 从多尺寸 ico 取帧的结果在非 1× DPI
//! 下不是逐像素相同；因此另有 Windows `LoadImageW` 覆盖层（exe 内嵌同一
//! ico），见本文件后半。逐像素验收见 `docs/pixel-ref/icon-parity-report.md`。

/// 原版 `resources/branding/icon-256.png`（== `TooDesktop.ico` 的 256 帧）。
pub const BRAND_ICON_256_PNG: &[u8] = include_bytes!("../../../resources/branding/icon-256.png");

/// 原版 `resources/branding/icon-32.png`（原版托盘图标来源，egui 尚无托盘）。
/// 仅在测试里解码，锁定后续托盘接入时使用的源资产；生产路径暂不引用。
#[cfg(test)]
const BRAND_ICON_32_PNG: &[u8] = include_bytes!("../../../resources/branding/icon-32.png");

/// 视口图标：解码原版 256×256 PNG 为 egui RGBA（未预乘 alpha）。
pub fn viewport_icon() -> egui::IconData {
    decode(BRAND_ICON_256_PNG)
}

// ---------------------------------------------------------------------------
// Windows 原生窗口图标：与 Electron 相同的 Windows 图标加载路径
// ---------------------------------------------------------------------------
//
// eframe 的 `ViewportBuilder::with_icon` 会把单张 PNG 用 image crate 的
// Lanczos3 缩放到系统图标尺寸（SM_CXICON/SM_CXSMICON），而 Electron 是让
// Windows 直接从多尺寸 `TooDesktop.ico` 里按系统尺寸取帧。两者源图相同，
// 但 125% DPI 等非 1× 缩放下的边缘采样不同。这里保留 with_icon（PNG 路径），
// 再用 exe 内嵌的同一份 TooDesktop.ico 资源，经 Windows `LoadImageW` 取
// ICON_BIG/ICON_SMALL，`WM_SETICON` 到 egui 窗口——与 Electron 逐像素一致。
// 逐像素证据见 `docs/pixel-ref/icon-parity-report.md`。

#[cfg(windows)]
mod win32 {
    use core::ffi::{c_int, c_void};

    pub type HICON = isize;

    pub const IMAGE_ICON: u32 = 1;
    pub const WM_SETICON: u32 = 0x0080;
    pub const WM_GETICON: u32 = 0x007F;
    pub const ICON_SMALL: usize = 0;
    pub const ICON_BIG: usize = 1;
    pub const SM_CXICON: c_int = 11;
    pub const SM_CYICON: c_int = 12;
    pub const SM_CXSMICON: c_int = 49;
    pub const SM_CYSMICON: c_int = 50;

    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn LoadImageW(
            hinst: *mut c_void,
            name: *const u16,
            ty: u32,
            cx: c_int,
            cy: c_int,
            flags: u32,
        ) -> HICON;
        pub fn SendMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
        pub fn GetSystemMetrics(index: c_int) -> c_int;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    }
}

/// Windows 原生窗口图标：持有从 exe 资源 ID 1 加载的 big/small HICON。
///
/// eframe 的 icon setter 在窗口首次激活时也会设置图标；`ensure` 每帧检查
/// `WM_GETICON`，一旦被 eframe 的 Lanczos3 版本覆盖就重新装回 Windows 取帧
/// 版本，保证最终显示与 Electron 一致。
#[cfg(windows)]
pub struct ExactWindowIcon {
    hwnd: isize,
    big: isize,
    small: isize,
}

#[cfg(windows)]
impl ExactWindowIcon {
    pub fn new(hwnd: isize) -> Option<Self> {
        // 资源即 exe 里由 build.rs 嵌入的 resources/branding/TooDesktop.ico。
        let big = load_resource_icon(false);
        let small = load_resource_icon(true);
        if big == 0 || small == 0 {
            return None;
        }
        Some(Self { hwnd, big, small })
    }

    /// 若窗口当前图标不是 Windows 从 .ico 取的对应尺寸，则重新 `WM_SETICON`。
    pub fn ensure(&self) {
        // SAFETY: hwnd 是 eframe 当前窗口句柄；HICON 由本结构持有且进程存活期间有效。
        unsafe {
            if win32::SendMessageW(self.hwnd, win32::WM_GETICON, win32::ICON_BIG, 0) != self.big {
                win32::SendMessageW(self.hwnd, win32::WM_SETICON, win32::ICON_BIG, self.big);
            }
            if win32::SendMessageW(self.hwnd, win32::WM_GETICON, win32::ICON_SMALL, 0) != self.small
            {
                win32::SendMessageW(self.hwnd, win32::WM_SETICON, win32::ICON_SMALL, self.small);
            }
        }
    }
}

#[cfg(windows)]
fn load_resource_icon(small: bool) -> isize {
    // SAFETY: Win32 查询/加载函数；失败返回 0，由调用方回退到 eframe PNG 图标。
    unsafe {
        let (cx, cy) = if small {
            (
                win32::GetSystemMetrics(win32::SM_CXSMICON),
                win32::GetSystemMetrics(win32::SM_CYSMICON),
            )
        } else {
            (
                win32::GetSystemMetrics(win32::SM_CXICON),
                win32::GetSystemMetrics(win32::SM_CYICON),
            )
        };
        if cx <= 0 || cy <= 0 {
            return 0;
        }
        let hinst = win32::GetModuleHandleW(core::ptr::null());
        if hinst.is_null() {
            return 0;
        }
        // MAKEINTRESOURCE(1)：build.rs 写进 icon.rc 的资源 ID 1。
        win32::LoadImageW(hinst, 1usize as *const u16, win32::IMAGE_ICON, cx, cy, 0)
    }
}

#[cfg(windows)]
pub fn exact_window_icon_from(
    window: &impl raw_window_handle::HasWindowHandle,
) -> Option<ExactWindowIcon> {
    let handle = window.window_handle().ok()?;
    match handle.as_raw() {
        raw_window_handle::RawWindowHandle::Win32(win32_handle) => {
            ExactWindowIcon::new(win32_handle.hwnd.get())
        }
        _ => None,
    }
}

/// 非 Windows：没有 Win32 窗口图标概念，with_icon 的 PNG 路径即全部。
#[cfg(not(windows))]
pub struct ExactWindowIcon;

#[cfg(not(windows))]
impl ExactWindowIcon {
    pub fn ensure(&self) {}
}

#[cfg(not(windows))]
pub fn exact_window_icon_from(
    _window: &impl raw_window_handle::HasWindowHandle,
) -> Option<ExactWindowIcon> {
    None
}

/// PNG → `egui::IconData`。图片必须存在且可解码，否则属于打包错误，直接 panic。
fn decode(png: &[u8]) -> egui::IconData {
    let rgba = image::load_from_memory(png)
        .expect("品牌图标 PNG 可解码")
        .to_rgba8();
    let (width, height) = rgba.dimensions();
    egui::IconData {
        rgba: rgba.into_raw(),
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::{decode, BRAND_ICON_256_PNG, BRAND_ICON_32_PNG};

    #[test]
    fn brand_pngs_decode_to_original_dimensions() {
        let viewport = decode(BRAND_ICON_256_PNG);
        assert_eq!((viewport.width, viewport.height), (256, 256));
        assert_eq!(viewport.rgba.len(), 256 * 256 * 4, "RGBA 未预乘字节数");

        let tray = decode(BRAND_ICON_32_PNG);
        assert_eq!((tray.width, tray.height), (32, 32));
        assert_eq!(tray.rgba.len(), 32 * 32 * 4);
    }

    #[test]
    fn viewport_icon_uses_256_png_source() {
        let icon = super::viewport_icon();
        assert_eq!((icon.width, icon.height), (256, 256));
        assert!(!icon.rgba.is_empty());
        // 完全不透明像素应存在（品牌图标不是空图）。
        assert!(icon.rgba.chunks_exact(4).any(|p| p[3] == 255));
    }
}
