//! Windows 上的离屏 OpenGL 上下文（`--skia-card` 无窗口模式用）。
//!
//! Skia 的 Ganesh GL 后端只要求「当前线程有一个 current WGL context」，不需要可见窗口：
//! 这里注册一个隐藏窗口类、创建 1×1 窗口与 32 位 RGBA 像素格式、`wglCreateContext` 后
//! `wglMakeCurrent`。真正的绘制目标是 Skia 自己分配的 FBO 纹理（`surfaces::render_target`），
//! 默认帧缓冲只作为 WGL 上下文的挂载点，不参与输出。
//!
//! 正式接入 eframe(glow) 后不需要本模块：直接复用 eframe 已建好的 GL 上下文
//! （见 `docs/skia-canvas-report.md` 的接入草案）。

use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::ptr;

use windows_sys::Win32::Foundation::{HINSTANCE, HWND};
use windows_sys::Win32::Graphics::Gdi::{GetDC, ReleaseDC, HDC};
use windows_sys::Win32::Graphics::OpenGL::{
    glGetString, wglCreateContext, wglDeleteContext, wglMakeCurrent, ChoosePixelFormat,
    SetPixelFormat, HGLRC, PFD_DOUBLEBUFFER, PFD_DRAW_TO_WINDOW, PFD_MAIN_PLANE,
    PFD_SUPPORT_OPENGL, PFD_TYPE_RGBA, PIXELFORMATDESCRIPTOR,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, CW_USEDEFAULT, WNDCLASSW,
    WS_OVERLAPPED,
};

const GL_VENDOR: u32 = 0x1F00;
const GL_RENDERER: u32 = 0x1F01;
const GL_VERSION: u32 = 0x1F02;

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// 隐藏窗口 + WGL 上下文。Drop 时释放全部 Win32 资源。
pub struct WglContext {
    hwnd: HWND,
    hdc: HDC,
    hglrc: HGLRC,
    class_name: Vec<u16>,
}

// SAFETY: Win32 句柄是进程内不透明值；本类型只允许在创建它的线程上通过
// `make_current` 使用（Skia 的 `DirectContext` 也在同一线程创建与使用）。
unsafe impl Send for WglContext {}

impl WglContext {
    /// 创建隐藏窗口并在其上建立 WGL 上下文，随后 `wglMakeCurrent` 到当前线程。
    pub fn new() -> Result<Self, String> {
        unsafe {
            let hinstance: HINSTANCE = GetModuleHandleW(ptr::null());
            if hinstance.is_null() {
                return Err("GetModuleHandleW 失败".into());
            }

            let class_name = wide("TooDesktopSkiaGaneshHost");
            let wndclass = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(DefWindowProcW),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: ptr::null_mut(),
                hCursor: ptr::null_mut(),
                hbrBackground: ptr::null_mut(),
                lpszMenuName: ptr::null(),
                lpszClassName: class_name.as_ptr(),
            };
            // 已注册（重复运行/多实例）不算失败。
            let atom = RegisterClassW(&wndclass);
            if atom == 0 {
                let err = std::io::Error::last_os_error();
                // ERROR_CLASS_ALREADY_EXISTS = 1410
                if err.raw_os_error() != Some(1410) {
                    return Err(format!("RegisterClassW 失败: {err}"));
                }
            }

            let title = wide("TooDesktopSkiaOffscreen");
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPED,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                1,
                1,
                ptr::null_mut(),
                ptr::null_mut(),
                hinstance,
                ptr::null_mut(),
            );
            if hwnd.is_null() {
                return Err(format!(
                    "CreateWindowExW 失败: {}",
                    std::io::Error::last_os_error()
                ));
            }

            let hdc = GetDC(hwnd);
            if hdc.is_null() {
                DestroyWindow(hwnd);
                return Err("GetDC 失败".into());
            }

            let mut pfd: PIXELFORMATDESCRIPTOR = std::mem::zeroed();
            pfd.nSize = size_of::<PIXELFORMATDESCRIPTOR>() as u16;
            pfd.nVersion = 1;
            pfd.dwFlags = PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER;
            pfd.iPixelType = PFD_TYPE_RGBA;
            pfd.cColorBits = 32;
            pfd.cAlphaBits = 8;
            pfd.cDepthBits = 24;
            pfd.cStencilBits = 8;
            pfd.iLayerType = PFD_MAIN_PLANE as u8;

            let format = ChoosePixelFormat(hdc, &pfd);
            if format == 0 {
                ReleaseDC(hwnd, hdc);
                DestroyWindow(hwnd);
                return Err("ChoosePixelFormat 失败（无可用的 OpenGL 像素格式）".into());
            }
            if SetPixelFormat(hdc, format, &pfd) == 0 {
                ReleaseDC(hwnd, hdc);
                DestroyWindow(hwnd);
                return Err("SetPixelFormat 失败".into());
            }

            let hglrc = wglCreateContext(hdc);
            if hglrc.is_null() {
                ReleaseDC(hwnd, hdc);
                DestroyWindow(hwnd);
                return Err("wglCreateContext 失败".into());
            }
            if wglMakeCurrent(hdc, hglrc) == 0 {
                wglDeleteContext(hglrc);
                ReleaseDC(hwnd, hdc);
                DestroyWindow(hwnd);
                return Err("wglMakeCurrent 失败".into());
            }

            Ok(Self {
                hwnd,
                hdc,
                hglrc,
                class_name,
            })
        }
    }

    /// GL_VENDOR / GL_RENDERER / GL_VERSION（报告用；无 current context 时返回空串）。
    pub fn gl_info(&self) -> (String, String, String) {
        let get = |name: u32| -> String {
            unsafe {
                let p = glGetString(name);
                if p.is_null() {
                    return String::new();
                }
                let mut len = 0usize;
                while *p.add(len) != 0 {
                    len += 1;
                }
                String::from_utf8_lossy(std::slice::from_raw_parts(p, len)).into_owned()
            }
        };
        (get(GL_VENDOR), get(GL_RENDERER), get(GL_VERSION))
    }
}

impl Drop for WglContext {
    fn drop(&mut self) {
        unsafe {
            let _ = wglMakeCurrent(self.hdc, ptr::null_mut());
            if !self.hglrc.is_null() {
                let _ = wglDeleteContext(self.hglrc);
            }
            if !self.hdc.is_null() {
                let _ = ReleaseDC(self.hwnd, self.hdc);
            }
            if !self.hwnd.is_null() {
                let _ = DestroyWindow(self.hwnd);
            }
            let _ = &self.class_name; // 类由进程退出统一回收
        }
    }
}
