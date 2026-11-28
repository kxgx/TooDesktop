//! 截图采集：Windows API（PrintWindow / BitBlt）截取窗口客户区 PNG。
//!
//! 思路参考 `scripts/capture-motion-window.ps1`：先置 Per-Monitor V2 DPI 感知，
//! 定位主窗口句柄（按进程 pid 匹配），再把客户区绘制进 32 位 DIB 内存位图：
//! 1. 首选 `PrintWindow(hwnd, hdc, PW_CLIENTONLY | PW_RENDERFULLCONTENT)`（离屏/被遮挡也能采）；
//! 2. 失败时回退 `BitBlt(GetDC(hwnd), ..., SRCCOPY | CAPTUREBLT)`。
//!
//! GDI 输出的 alpha 通道恒为 0，落盘前统一置 255（不透明白底由 UI 自身提供）。

use image::RgbaImage;

/// 采集失败原因（字符串足够本场景使用）。
pub type CaptureResult<T> = Result<T, String>;

#[cfg(windows)]
mod win {
    #![allow(non_snake_case, non_camel_case_types, dead_code)]

    use std::ffi::c_void;

    pub type HWND = *mut c_void;
    pub type HDC = *mut c_void;
    pub type HBITMAP = *mut c_void;
    pub type HGDIOBJ = *mut c_void;
    pub type BOOL = i32;
    pub type DWORD = u32;
    pub type LONG = i32;
    pub type UINT = u32;
    pub type WPARAM = usize;
    pub type LPARAM = isize;
    pub type LRESULT = isize;

    pub const PW_CLIENTONLY: UINT = 0x1;
    pub const PW_RENDERFULLCONTENT: UINT = 0x2;
    pub const SRCCOPY: DWORD = 0x00CC_0020;
    pub const CAPTUREBLT: DWORD = 0x4000_0000;
    pub const BI_RGB: DWORD = 0;
    pub const DIB_RGB_COLORS: UINT = 0;

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct RECT {
        pub left: LONG,
        pub top: LONG,
        pub right: LONG,
        pub bottom: LONG,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct POINT {
        pub x: LONG,
        pub y: LONG,
    }

    #[repr(C)]
    pub struct BITMAPINFOHEADER {
        pub biSize: DWORD,
        pub biWidth: LONG,
        pub biHeight: LONG,
        pub biPlanes: u16,
        pub biBitCount: u16,
        pub biCompression: DWORD,
        pub biSizeImage: DWORD,
        pub biXPelsPerMeter: LONG,
        pub biYPelsPerMeter: LONG,
        pub biClrUsed: DWORD,
        pub biClrImportant: DWORD,
    }

    #[repr(C)]
    pub struct BITMAPINFO {
        pub bmiHeader: BITMAPINFOHEADER,
        pub bmiColors: [u32; 3],
    }

    pub type WNDENUMPROC = Option<unsafe extern "system" fn(HWND, LPARAM) -> BOOL>;

    #[link(name = "user32")]
    extern "system" {
        pub fn EnumWindows(lpEnumFunc: WNDENUMPROC, lParam: LPARAM) -> BOOL;
        pub fn GetWindowThreadProcessId(hWnd: HWND, lpdwProcessId: *mut DWORD) -> DWORD;
        pub fn IsWindowVisible(hWnd: HWND) -> BOOL;
        pub fn GetClientRect(hWnd: HWND, lpRect: *mut RECT) -> BOOL;
        pub fn GetDC(hWnd: HWND) -> HDC;
        pub fn ReleaseDC(hWnd: HWND, hDC: HDC) -> i32;
        pub fn PrintWindow(hWnd: HWND, hdcBlt: HDC, nFlags: UINT) -> BOOL;
        pub fn SetProcessDpiAwarenessContext(value: *mut c_void) -> BOOL;
    }

    #[link(name = "gdi32")]
    extern "system" {
        pub fn CreateCompatibleDC(hdc: HDC) -> HDC;
        pub fn DeleteDC(hdc: HDC) -> BOOL;
        pub fn CreateDIBSection(
            hdc: HDC,
            pbmi: *const BITMAPINFO,
            iUsage: UINT,
            ppvBits: *mut *mut u8,
            hSection: *mut c_void,
            offset: DWORD,
        ) -> HBITMAP;
        pub fn SelectObject(hdc: HDC, h: HGDIOBJ) -> HGDIOBJ;
        pub fn DeleteObject(h: HGDIOBJ) -> BOOL;
        pub fn BitBlt(
            hdcDst: HDC,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            hdcSrc: HDC,
            x1: i32,
            y1: i32,
            rop: DWORD,
        ) -> BOOL;
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetCurrentProcessId() -> DWORD;
    }
}

/// 客户区尺寸（像素，物理坐标）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientSize {
    pub width: u32,
    pub height: u32,
}

/// 找到本进程主窗口句柄（可见 + 有客户区的顶层窗口）。
#[cfg(windows)]
pub fn find_main_window() -> Option<isize> {
    use std::sync::atomic::{AtomicIsize, Ordering};
    static FOUND: AtomicIsize = AtomicIsize::new(0);
    FOUND.store(0, Ordering::SeqCst);

    unsafe extern "system" fn enum_proc(hwnd: win::HWND, lparam: win::LPARAM) -> win::BOOL {
        let want_pid = lparam as win::DWORD;
        let mut pid: win::DWORD = 0;
        win::GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == want_pid && win::IsWindowVisible(hwnd) != 0 {
            let mut rc = win::RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if win::GetClientRect(hwnd, &mut rc) != 0 && rc.right - rc.left > 0 {
                FOUND.store(hwnd as isize, std::sync::atomic::Ordering::SeqCst);
                return 0; // 停止枚举
            }
        }
        1
    }

    let pid = unsafe { win::GetCurrentProcessId() };
    unsafe {
        win::EnumWindows(Some(enum_proc), pid as win::LPARAM);
    }
    let hwnd = FOUND.load(std::sync::atomic::Ordering::SeqCst);
    if hwnd == 0 {
        None
    } else {
        Some(hwnd)
    }
}

#[cfg(not(windows))]
pub fn find_main_window() -> Option<isize> {
    None
}

/// 读取客户区尺寸。
#[cfg(windows)]
pub fn client_size(hwnd: isize) -> CaptureResult<ClientSize> {
    unsafe {
        win::SetProcessDpiAwarenessContext((-4isize) as *mut std::ffi::c_void); // PER_MONITOR_AWARE_V2
        let mut rc = win::RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if win::GetClientRect(hwnd as win::HWND, &mut rc) == 0 {
            return Err("GetClientRect 失败".into());
        }
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
        if w <= 0 || h <= 0 {
            return Err(format!("客户区尺寸非法: {w}x{h}"));
        }
        Ok(ClientSize {
            width: w as u32,
            height: h as u32,
        })
    }
}

#[cfg(not(windows))]
pub fn client_size(_hwnd: isize) -> CaptureResult<ClientSize> {
    Err("截图采集仅支持 Windows".into())
}

/// 截取窗口客户区为 RGBA 图像。
#[cfg(windows)]
pub fn capture_client_area(hwnd: isize) -> CaptureResult<RgbaImage> {
    use win::*;

    let size = client_size(hwnd)?;
    let (w, h) = (size.width as i32, size.height as i32);

    unsafe {
        // 32 位顶向下 DIB
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as DWORD,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [0; 3],
        };

        let hdc_screen = GetDC(std::ptr::null_mut());
        if hdc_screen.is_null() {
            return Err("GetDC 失败".into());
        }
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        if hdc_mem.is_null() {
            ReleaseDC(std::ptr::null_mut(), hdc_screen);
            return Err("CreateCompatibleDC 失败".into());
        }

        let mut bits: *mut u8 = std::ptr::null_mut();
        let hbmp = CreateDIBSection(
            hdc_mem,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if hbmp.is_null() || bits.is_null() {
            DeleteDC(hdc_mem);
            ReleaseDC(std::ptr::null_mut(), hdc_screen);
            return Err("CreateDIBSection 失败".into());
        }
        let old = SelectObject(hdc_mem, hbmp);

        // 1) 首选 PrintWindow（PW_CLIENTONLY | PW_RENDERFULLCONTENT）
        let hwnd = hwnd as HWND;
        let mut ok = PrintWindow(hwnd, hdc_mem, PW_CLIENTONLY | PW_RENDERFULLCONTENT);

        // 2) 回退 BitBlt（含层叠窗口合成）
        if ok == 0 {
            ok = BitBlt(hdc_mem, 0, 0, w, h, hdc_screen, 0, 0, SRCCOPY | CAPTUREBLT);
        }

        let mut img = RgbaImage::new(size.width, size.height);
        if ok != 0 {
            let stride = size.width as usize * 4;
            for y in 0..size.height as usize {
                let row = std::slice::from_raw_parts(bits.add(y * stride), stride);
                for x in 0..size.width as usize {
                    let b = row[x * 4];
                    let g = row[x * 4 + 1];
                    let r = row[x * 4 + 2];
                    // GDI 采集的 alpha 恒为 0，统一置不透明
                    img.put_pixel(x as u32, y as u32, image::Rgba([r, g, b, 255]));
                }
            }
        }

        SelectObject(hdc_mem, old);
        DeleteObject(hbmp);
        DeleteDC(hdc_mem);
        ReleaseDC(std::ptr::null_mut(), hdc_screen);

        if ok == 0 {
            return Err("PrintWindow 与 BitBlt 均失败".into());
        }
        Ok(img)
    }
}

#[cfg(not(windows))]
pub fn capture_client_area(_hwnd: isize) -> CaptureResult<RgbaImage> {
    Err("截图采集仅支持 Windows".into())
}

/// 一步采集：定位主窗口 → 截取客户区 → 落盘 PNG，返回图像尺寸。
pub fn capture_main_window_png(path: &std::path::Path) -> CaptureResult<ClientSize> {
    let hwnd = find_main_window().ok_or("未找到可见主窗口句柄")?;
    let img = capture_client_area(hwnd)?;
    let size = ClientSize {
        width: img.width(),
        height: img.height(),
    };
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建输出目录失败 {}: {e}", parent.display()))?;
        }
    }
    img.save(path)
        .map_err(|e| format!("PNG 写出失败 {}: {e}", path.display()))?;
    Ok(size)
}

#[cfg(test)]
mod tests {
    #[test]
    fn client_size_result_shape() {
        // 纯逻辑测试：非 Windows/无句柄时给出可读错误，不 panic。
        let r = super::client_size(0);
        assert!(r.is_err());
        let r = super::capture_client_area(0);
        assert!(r.is_err());
    }

    #[test]
    fn capture_main_window_rejects_missing_window_gracefully() {
        let out = std::env::temp_dir().join("too-desktop-egui-test-capture-missing.png");
        let _ = std::fs::remove_file(&out);
        // Windows 上窗口可能不存在（测试环境无主窗口），错误即可，绝不能 panic；
        // 若恰好存在主窗口则允许成功。
        let _ = super::capture_main_window_png(&out);
    }
}
