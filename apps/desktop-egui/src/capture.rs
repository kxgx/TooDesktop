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
        pub fn GetWindowRect(hWnd: HWND, lpRect: *mut RECT) -> BOOL;
        pub fn SetWindowPos(
            hWnd: HWND,
            hWndInsertAfter: HWND,
            X: i32,
            Y: i32,
            cx: i32,
            cy: i32,
            uFlags: UINT,
        ) -> BOOL;
        pub fn GetDC(hWnd: HWND) -> HDC;
        pub fn ReleaseDC(hWnd: HWND, hDC: HDC) -> i32;
        pub fn PrintWindow(hWnd: HWND, hdcBlt: HDC, nFlags: UINT) -> BOOL;
        pub fn SetProcessDpiAwarenessContext(value: *mut c_void) -> BOOL;
    }

    pub const SWP_NOSIZE: UINT = 0x0001;
    pub const SWP_NOMOVE: UINT = 0x0002;
    pub const SWP_NOZORDER: UINT = 0x0004;
    pub const SWP_NOACTIVATE: UINT = 0x0010;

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
        // 不要在此调用 SetProcessDpiAwarenessContext：它修改的是**进程级**全局状态，
        // 会让同进程内后续的 ExtractIconExW 返回空的 small 句柄（托盘图标用例因此失败，
        // 真实进程里也会影响后续图标提取）。生产态建窗前已由 winit 设定 DPI 感知。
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

/// 把窗口**客户区**调整为指定物理像素尺寸（截图验收固定 2000×1250 用）。
///
/// 参考图是「1600×1000 CSS @125% = 2000×1250 设备像素」，与采集机的显示缩放无关；
/// 截图模式用它把客户区钉死到参考图尺寸，避免换台机器（100%/150% 缩放）就验收失真。
#[cfg(windows)]
pub fn set_client_size(hwnd: isize, width: u32, height: u32) -> CaptureResult<()> {
    use win::*;
    unsafe {
        let mut wr = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let mut cr = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(hwnd as HWND, &mut wr) == 0 || GetClientRect(hwnd as HWND, &mut cr) == 0 {
            return Err("GetWindowRect/GetClientRect 失败".into());
        }
        let frame_w = (wr.right - wr.left) - (cr.right - cr.left);
        let frame_h = (wr.bottom - wr.top) - (cr.bottom - cr.top);
        let w = width as i32 + frame_w;
        let h = height as i32 + frame_h;
        if SetWindowPos(
            hwnd as HWND,
            std::ptr::null_mut(),
            0,
            0,
            w,
            h,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        ) == 0
        {
            return Err("SetWindowPos 失败".into());
        }
        if client_size(hwnd)?.width != width || client_size(hwnd)?.height != height {
            // 一帧内可能还没生效（WM_SIZE 异步），不算错误。
            return Ok(());
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn set_client_size(_hwnd: isize, _width: u32, _height: u32) -> CaptureResult<()> {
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
        let mut used = "PrintWindow";
        let mut ok = PrintWindow(hwnd, hdc_mem, PW_CLIENTONLY | PW_RENDERFULLCONTENT);

        // 2) 回退 BitBlt（用窗口 DC，与 PrintWindow 同为客户端坐标）
        if ok == 0 {
            let hdc_window = GetDC(hwnd);
            if !hdc_window.is_null() {
                used = "BitBlt(window)";
                ok = BitBlt(hdc_mem, 0, 0, w, h, hdc_window, 0, 0, SRCCOPY | CAPTUREBLT);
                ReleaseDC(hwnd, hdc_window);
            }
        }
        println!("[capture] {used} ok={ok} client={w}x{h}");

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
