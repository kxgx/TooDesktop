//! Win32 独立悬浮球窗口：分层 alpha、圆形窗口区域、拖动、右键菜单与消息循环。
//!
//! 这里刻意不经过 winit/eframe 的视口循环：悬浮球是**独立顶层窗口**，和主窗口
//! （eframe）并行存在。线程内创建普通 Win32 窗口 + `UpdateLayeredWindow`，用
//! `WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST` 达到
//! 上游 Electron `BrowserWindow` 的透明/无边框/置顶/任务栏不显示/不抢焦点语义。
//!
//! 注意：窗口线程不再自建 WGL/Ganesh 上下文；默认把帧渲染请求交给主窗口的
//! Skia 渲染线程（同一个 GL 上下文），见 [`super::OrbBridge`]。GPU 不可用或主窗口
//! 暂时不渲染时回退 CPU raster（远程桌面/最小化等环境）。

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, SIZE, TRUE, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    CombineRgn, CreateCompatibleDC, CreateDIBSection, CreateRectRgn, DeleteDC, DeleteObject, GetDC,
    ReleaseDC, SelectObject, SetWindowRgn, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, RGN_OR,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, LoadCursorW, PeekMessageW,
    PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, SetWindowTextW, ShowWindow, TrackPopupMenu, TranslateMessage,
    UpdateLayeredWindow, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HWND_TOPMOST,
    IDC_HAND, MA_NOACTIVATE, MF_SEPARATOR, MF_STRING, MSG, PM_NOREMOVE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    ULW_ALPHA, WM_APP, WM_CAPTURECHANGED, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCCREATE,
    WM_NULL, WM_RBUTTONUP, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use super::render::{OrbFrame, OrbRenderer};
use super::{
    ball_size_px, clamp_ball, context_menu, display_from_monitor, drag_moved, normalize_ball,
    resolve_ball, shape_rows, ContextAction, DisplayInfo, FloatBallEvent, FloatBallOptions,
    OrbBridge, WorkArea, CMD_HIDE, CMD_REFRESH, CMD_SHOW, CMD_STOP,
};
use crate::logic::store::contracts::InteractionPosition;

/// 自定义消息：主窗口投递的命令（`wparam` = CMD_*）。
const WM_APP_HOST: u32 = WM_APP + 0x51;
/// 宿主（`FloatBallHost`）投递命令时使用的窗口消息号。
pub(crate) const HOST_MESSAGE: u32 = WM_APP_HOST;
/// 自定义消息：显示右键菜单（在消息循环里调用 TrackPopupMenu，避免 WndProc 重入）。
const WM_APP_CONTEXT: u32 = WM_APP + 0x52;
/// 自定义消息：DPI/显示器/任务栏变化后重绘。
const WM_APP_REDRAW: u32 = WM_APP + 0x53;
/// `WM_SETTINGCHANGE`（任务栏/工作区变化）。
const WM_SETTINGCHANGE: u32 = 0x001A;

const CLASS_NAME: &str = "TooDesktop.FloatingBall.v1";

/// 启动窗口线程。
pub(crate) fn spawn(
    options: FloatBallOptions,
    events: Sender<FloatBallEvent>,
    hwnd_slot: Arc<AtomicIsize>,
    pending: Arc<Mutex<Vec<u32>>>,
    latest: Arc<Mutex<Option<InteractionPosition>>>,
    exit_tx: Sender<()>,
    wake: egui::Context,
    bridge: Arc<OrbBridge>,
) -> Result<JoinHandle<()>, String> {
    std::thread::Builder::new()
        .name("too-desktop-floatball".into())
        .spawn(move || {
            let result = run(
                options,
                &events,
                hwnd_slot.clone(),
                pending,
                latest,
                &wake,
                &bridge,
            );
            if let Err(error) = result {
                emit(&events, &wake, FloatBallEvent::Unavailable(error));
            }
            emit(&events, &wake, FloatBallEvent::Stopped);
            let _ = exit_tx.send(());
        })
        .map_err(|error| format!("悬浮球窗口线程创建失败: {error}"))
}

fn run(
    options: FloatBallOptions,
    events: &Sender<FloatBallEvent>,
    hwnd_slot: Arc<AtomicIsize>,
    pending: Arc<Mutex<Vec<u32>>>,
    latest: Arc<Mutex<Option<InteractionPosition>>>,
    wake: &egui::Context,
    bridge: &Arc<OrbBridge>,
) -> Result<(), String> {
    force_message_queue();
    crate::mem_profile::log("floatball thread start");
    let monitors = crate::overlay::enumerate_monitors()
        .map_err(|error| format!("枚举显示器失败（悬浮球无法定位）: {error}"))?;
    let displays: Vec<DisplayInfo> = monitors.iter().map(display_from_monitor).collect();
    if displays.is_empty() {
        return Err("没有可用显示器".into());
    }
    let scale_hint = (unsafe { GetDpiForSystem() } as f64 / 96.0).max(1.0);
    let size_hint = ball_size_px(scale_hint);
    let pos_hint = resolve_ball(&displays, options.saved.as_ref(), size_hint, scale_hint)
        .ok_or_else(|| "无法计算默认悬浮球位置".to_string())?;

    // 窗口类只注册一次；进程内第二个 host 会拿到「已存在」。
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let class = to_wide(CLASS_NAME);
    let wndclass = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: std::ptr::null_mut(),
        hCursor: unsafe { LoadCursorW(std::ptr::null_mut(), IDC_HAND) },
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class.as_ptr(),
    };
    if unsafe { RegisterClassW(&wndclass) } == 0 {
        let last = unsafe { GetLastError() };
        if last != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!("RegisterClassW 失败: Win32 错误 {last}"));
        }
    }

    let title = to_wide(super::WINDOW_TITLE);
    let cell: Box<RefCell<Runtime>> = Box::new(RefCell::new(Runtime::new(
        events.clone(),
        wake.clone(),
        latest.clone(),
        options.saved.clone(),
        displays,
        pos_hint,
        size_hint,
        scale_hint,
        bridge.clone(),
    )));
    let cell_ptr = &*cell as *const RefCell<Runtime>;
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            pos_hint.x,
            pos_hint.y,
            size_hint,
            size_hint,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            cell_ptr as *const c_void,
        )
    };
    if hwnd.is_null() {
        return Err(format!(
            "CreateWindowExW 失败（无边框透明悬浮球窗口无法创建）: Win32 错误 {}",
            unsafe { GetLastError() }
        ));
    }
    hwnd_slot.store(hwnd as isize, Ordering::Release);
    crate::mem_profile::log("floatball window created");
    // 某些合成/分层窗口在 CreateWindowEx 后 GetWindowText 读不到创建标题；
    // 显式再设一次，保证窗口标题（上游 `TooDesktop · 桌面互动`）可被诊断工具读到。
    unsafe {
        SetWindowTextW(hwnd, title.as_ptr());
    }

    let result = setup_and_loop(cell_ptr, hwnd, &options, events, wake, &pending);
    hwnd_slot.store(0, Ordering::Release);
    unsafe {
        DestroyWindow(hwnd);
    }
    drop(cell);
    result
}

fn setup_and_loop(
    cell: *const RefCell<Runtime>,
    hwnd: HWND,
    options: &FloatBallOptions,
    events: &Sender<FloatBallEvent>,
    wake: &egui::Context,
    pending: &Arc<Mutex<Vec<u32>>>,
) -> Result<(), String> {
    // SAFETY: 窗口线程独占 Runtime；try_borrow_mut 防止同步重入消息造成别名。
    let (ready, display) = unsafe {
        let mut runtime = (*cell)
            .try_borrow_mut()
            .map_err(|_| "悬浮球运行时内部借用失败".to_string())?;
        runtime.hwnd = hwnd;
        runtime.adopt_geometry(hwnd, options)?;
        if options.enabled || options.force_show {
            runtime.show(hwnd)?;
        }
        let area = monitor_work_area(&runtime.displays, runtime.pos);
        (
            super::FloatBallEvent::Ready {
                hwnd: hwnd as isize,
                width: runtime.size as u32,
                height: runtime.size as u32,
                x: runtime.pos.x,
                y: runtime.pos.y,
                display: runtime.display_id_for(area),
            },
            runtime.display_id_for(area),
        )
    };
    emit(events, wake, ready);
    let (width, height, x, y) = match unsafe { (*cell).try_borrow() } {
        Ok(runtime) => (
            runtime.size as u32,
            runtime.size as u32,
            runtime.pos.x,
            runtime.pos.y,
        ),
        Err(_) => (0, 0, 0, 0),
    };
    eprintln!(
        "[floatball] 独立窗口已创建 hwnd=0x{:x} {width}×{height} @({x},{y}) · {display}；\
         layered=1 toolwindow=1 noactivate=1 topmost=1 透明背景",
        hwnd as usize,
    );

    // 窗口创建前主窗口可能已投递 Show/Hide/Stop；按序执行。
    let codes = pending
        .lock()
        .map(|mut value| std::mem::take(&mut *value))
        .unwrap_or_default();
    for code in codes {
        let mut runtime = unsafe {
            (*cell)
                .try_borrow_mut()
                .map_err(|_| "悬浮球运行时内部借用失败".to_string())?
        };
        runtime.command(hwnd, code)?;
        if runtime.finished {
            return Ok(());
        }
    }

    unsafe { message_loop(cell, hwnd) }
}

fn force_message_queue() {
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    unsafe {
        PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
    }
}

// SAFETY: 调用方保证 cell 指向本线程窗口线程内仍存活的 Runtime。
unsafe fn message_loop(cell: *const RefCell<Runtime>, hwnd: HWND) -> Result<(), String> {
    let mut msg: MSG = std::mem::zeroed();
    loop {
        let ret = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
        if ret == -1 {
            return Err(format!("GetMessageW 失败: Win32 错误 {}", GetLastError()));
        }
        if ret == 0 {
            return Ok(());
        }
        match msg.message {
            WM_APP_CONTEXT => show_context_menu(cell, hwnd),
            WM_APP_REDRAW => {
                let mut runtime = (*cell)
                    .try_borrow_mut()
                    .map_err(|_| "悬浮球运行时内部借用失败".to_string())?;
                runtime.refresh(hwnd)?;
            }
            WM_APP_HOST => {
                let mut runtime = (*cell)
                    .try_borrow_mut()
                    .map_err(|_| "悬浮球运行时内部借用失败".to_string())?;
                runtime.command(hwnd, msg.wParam as u32)?;
                if runtime.finished {
                    return Ok(());
                }
            }
            _ => {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let create = lparam as *const CREATESTRUCTW;
        if !create.is_null() {
            let cell = (*create).lpCreateParams as *const RefCell<Runtime>;
            if !cell.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, cell as isize);
                return TRUE as LRESULT;
            }
        }
        return 0;
    }
    // 关闭/销毁不依赖 Runtime 状态：放在借用之前，保证 DestroyWindow 发出的
    // 同步 WM_DESTROY 一定能 PostQuitMessage（避免消息循环无窗口且不退出）。
    if msg == WM_CLOSE {
        DestroyWindow(hwnd);
        return 0;
    }
    if msg == WM_DESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        PostQuitMessage(0);
        return 0;
    }
    let cell = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Runtime>;
    if !cell.is_null() {
        // 只用 try_borrow_mut：Windows 的同步重入消息（如 ReleaseCapture 发出的
        // WM_CAPTURECHANGED）在借用期间会失败并被安全忽略，避免 &mut 别名 UB。
        if let Ok(mut runtime) = (*cell).try_borrow_mut() {
            match msg {
                WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
                WM_ERASEBKGND => return 1,
                WM_LBUTTONDOWN => {
                    runtime.press(hwnd);
                    return 0;
                }
                WM_MOUSEMOVE => {
                    runtime.motion(hwnd);
                    return 0;
                }
                WM_LBUTTONUP => {
                    runtime.release();
                    return 0;
                }
                WM_CAPTURECHANGED => {
                    runtime.capture_lost();
                    return 0;
                }
                WM_RBUTTONUP => {
                    if runtime.visible {
                        PostMessageW(hwnd, WM_APP_CONTEXT, 0, 0);
                    }
                    return 0;
                }
                WM_DPICHANGED | WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
                    PostMessageW(hwnd, WM_APP_REDRAW, 0, 0);
                    return 0;
                }
                _ => {}
            }
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn show_context_menu(cell: *const RefCell<Runtime>, hwnd: HWND) {
    let visible = match (*cell).try_borrow() {
        Ok(runtime) => runtime.visible,
        Err(_) => return,
    };
    if !visible {
        return;
    }
    let mut point = POINT { x: 0, y: 0 };
    if GetCursorPos(&mut point) == 0 {
        return;
    }
    SetForegroundWindow(hwnd);
    SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
    );
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let items = context_menu(visible);
    let labels: Vec<Vec<u16>> = items.iter().map(|(_, label)| to_wide(label)).collect();
    for (index, label) in labels.iter().enumerate() {
        AppendMenuW(menu, MF_STRING, index + 1, label.as_ptr());
        if index == 0 {
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        }
    }
    let command = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
        point.x,
        point.y,
        0,
        hwnd,
        std::ptr::null(),
    ) as u32;
    DestroyMenu(menu);
    // 菜单关闭后恢复前台窗口的消息处理（Win32 托盘菜单的标准收尾）。
    PostMessageW(hwnd, WM_NULL, 0, 0);
    if command == 0 {
        return;
    }
    if let Ok(mut runtime) = (*cell).try_borrow_mut() {
        match items.get(command as usize - 1).map(|item| item.0) {
            Some(ContextAction::ToggleVisibility) => runtime.toggle_visibility(hwnd),
            Some(ContextAction::OpenMainWindow) => runtime.emit(FloatBallEvent::OpenMainWindow),
            Some(ContextAction::Quit) => runtime.emit(FloatBallEvent::Quit),
            None => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Runtime
// ---------------------------------------------------------------------------

struct Runtime {
    hwnd: HWND,
    events: Sender<FloatBallEvent>,
    wake: egui::Context,
    displays: Vec<DisplayInfo>,
    saved: Option<InteractionPosition>,
    scale: f64,
    size: i32,
    pos: super::BallRect,
    visible: bool,
    finished: bool,
    renderer: OrbRenderer,
    bridge: Arc<OrbBridge>,
    frame: Option<LayeredFrame>,
    dragging: Option<DragState>,
    /// 拖动中收到 DPI/显示器变化：拖动结束后补一次 refresh。
    pending_refresh: bool,
    latest: Arc<Mutex<Option<InteractionPosition>>>,
}

struct DragState {
    cursor: (i32, i32),
    window: (i32, i32),
    moved: bool,
}

impl Runtime {
    fn new(
        events: Sender<FloatBallEvent>,
        wake: egui::Context,
        latest: Arc<Mutex<Option<InteractionPosition>>>,
        saved: Option<InteractionPosition>,
        displays: Vec<DisplayInfo>,
        pos: super::BallRect,
        size: i32,
        scale: f64,
        bridge: Arc<OrbBridge>,
    ) -> Self {
        Self {
            hwnd: std::ptr::null_mut(),
            events,
            wake,
            displays,
            saved,
            scale,
            size,
            pos,
            visible: false,
            finished: false,
            renderer: OrbRenderer::new(),
            bridge,
            frame: None,
            dragging: None,
            pending_refresh: false,
            latest,
        }
    }

    fn adopt_geometry(&mut self, hwnd: HWND, options: &FloatBallOptions) -> Result<(), String> {
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let scale = if dpi == 0 {
            self.scale
        } else {
            dpi as f64 / 96.0
        };
        let size = ball_size_px(scale);
        let pos = resolve_ball(&self.displays, options.saved.as_ref(), size, scale)
            .or_else(|| resolve_ball(&self.displays, self.saved.as_ref(), size, scale))
            .ok_or_else(|| "无法计算悬浮球位置".to_string())?;
        self.scale = scale;
        self.size = size;
        self.pos = pos;
        // `refresh` 只在几何与上次记录不同时才 SetWindowPos；这里先无条件把窗口
        // 放到最终位置/尺寸（高 DPI 显示器与系统 DPI 不一致时，提示几何只是猜测）。
        unsafe {
            SetWindowPos(hwnd, HWND_TOPMOST, pos.x, pos.y, size, size, SWP_NOACTIVATE);
        }
        self.refresh(hwnd)
    }

    fn refresh(&mut self, hwnd: HWND) -> Result<(), String> {
        if self.dragging.is_some() {
            self.pending_refresh = true;
            return Ok(());
        }
        if let Ok(monitors) = crate::overlay::enumerate_monitors() {
            if !monitors.is_empty() {
                self.displays = monitors.iter().map(display_from_monitor).collect();
            }
        }
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let scale = if dpi == 0 {
            self.scale
        } else {
            dpi as f64 / 96.0
        };
        let new_size = ball_size_px(scale);
        let area = monitor_work_area(&self.displays, self.pos);
        let (nx, ny) = normalize_ball(self.pos, area);
        let travel_x = (area.width - new_size).max(0) as f64;
        let travel_y = (area.height - new_size).max(0) as f64;
        let pos = clamp_ball(
            super::BallRect {
                x: area.x + (nx * travel_x).round() as i32,
                y: area.y + (ny * travel_y).round() as i32,
                width: new_size,
                height: new_size,
            },
            area,
        );
        let size = new_size;
        if size != self.size || pos != self.pos {
            unsafe {
                SetWindowPos(hwnd, HWND_TOPMOST, pos.x, pos.y, size, size, SWP_NOACTIVATE);
            }
        }
        self.scale = scale;
        self.size = size;
        self.pos = pos;
        let recreate = self
            .frame
            .as_ref()
            .map(|frame| frame.width != size || frame.height != size)
            .unwrap_or(true);
        if recreate {
            self.frame = Some(LayeredFrame::new(size, size)?);
        }
        let frame = self.renderer.render(scale, &self.bridge)?;
        self.frame
            .as_ref()
            .expect("分层帧已创建")
            .present(hwnd, pos.x, pos.y, &frame)?;
        apply_shape(hwnd, size, size)?;
        crate::mem_profile::log("floatball layered present done");
        if let Some(position) = self.normalized_for_pos(area) {
            if let Ok(mut latest) = self.latest.lock() {
                *latest = Some(position);
            }
        }
        Ok(())
    }

    fn show(&mut self, hwnd: HWND) -> Result<(), String> {
        self.refresh(hwnd)?;
        unsafe {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                self.pos.x,
                self.pos.y,
                self.size,
                self.size,
                SWP_NOACTIVATE,
            );
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        self.visible = true;
        Ok(())
    }

    fn hide(&mut self, hwnd: HWND) {
        if self.dragging.is_some() {
            unsafe {
                ReleaseCapture();
            }
            self.dragging = None;
        }
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
        self.visible = false;
    }

    fn toggle_visibility(&mut self, hwnd: HWND) {
        if self.visible {
            self.hide(hwnd);
            self.emit(FloatBallEvent::EnabledChanged(false));
        } else if self.show(hwnd).is_ok() {
            self.emit(FloatBallEvent::EnabledChanged(true));
        }
    }

    fn command(&mut self, hwnd: HWND, code: u32) -> Result<(), String> {
        match code {
            CMD_SHOW => self.show(hwnd),
            CMD_HIDE => {
                self.hide(hwnd);
                Ok(())
            }
            CMD_REFRESH => self.refresh(hwnd),
            CMD_STOP => {
                self.finished = true;
                unsafe {
                    DestroyWindow(hwnd);
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn press(&mut self, hwnd: HWND) {
        if !self.visible || self.dragging.is_some() {
            return;
        }
        let mut point = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut point) } == 0 {
            return;
        }
        unsafe {
            SetCapture(hwnd);
        }
        self.dragging = Some(DragState {
            cursor: (point.x, point.y),
            window: (self.pos.x, self.pos.y),
            moved: false,
        });
    }

    fn motion(&mut self, hwnd: HWND) {
        let Some(drag) = self.dragging.as_ref() else {
            return;
        };
        let start_cursor = drag.cursor;
        let start_window = drag.window;
        let already_moved = drag.moved;
        let mut point = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut point) } == 0 {
            return;
        }
        let dx = point.x - start_cursor.0;
        let dy = point.y - start_cursor.1;
        if !already_moved && !drag_moved(dx, dy, self.scale) {
            return;
        }
        if let Some(drag) = self.dragging.as_mut() {
            drag.moved = true;
        }
        let target_x = start_window.0 + dx;
        let target_y = start_window.1 + dy;
        let target_area = monitor_area_at(
            &self.displays,
            target_x + self.size / 2,
            target_y + self.size / 2,
        );
        let pos = clamp_ball(
            super::BallRect {
                x: target_x,
                y: target_y,
                width: self.size,
                height: self.size,
            },
            target_area,
        );
        if pos != self.pos {
            unsafe {
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    pos.x,
                    pos.y,
                    self.size,
                    self.size,
                    SWP_NOACTIVATE,
                );
            }
            self.pos = pos;
        }
        if let Some(position) = self.normalized_for_pos(target_area) {
            if let Ok(mut latest) = self.latest.lock() {
                *latest = Some(position);
            }
        }
    }

    fn release(&mut self) {
        let Some(drag) = self.dragging.take() else {
            return;
        };
        unsafe {
            ReleaseCapture();
        }
        if std::mem::take(&mut self.pending_refresh) {
            let _ = self.refresh(self.hwnd);
        }
        if drag.moved {
            let area = monitor_work_area(&self.displays, self.pos);
            if let Some(position) = self.normalized_for_pos(area) {
                self.emit(FloatBallEvent::Moved {
                    position,
                    x: self.pos.x,
                    y: self.pos.y,
                    display: self.display_id_for(area),
                });
            }
        } else {
            self.emit(FloatBallEvent::OpenMainWindow);
        }
    }

    fn capture_lost(&mut self) {
        let Some(drag) = self.dragging.take() else {
            return;
        };
        if std::mem::take(&mut self.pending_refresh) {
            let _ = self.refresh(self.hwnd);
        }
        if drag.moved {
            let area = monitor_work_area(&self.displays, self.pos);
            if let Some(position) = self.normalized_for_pos(area) {
                self.emit(FloatBallEvent::Moved {
                    position,
                    x: self.pos.x,
                    y: self.pos.y,
                    display: self.display_id_for(area),
                });
            }
        }
    }

    fn normalized_for_pos(&self, area: WorkArea) -> Option<InteractionPosition> {
        let (x, y) = normalize_ball(self.pos, area);
        Some(InteractionPosition {
            display_id: self.display_id_for(area),
            x,
            y,
        })
    }

    fn display_id_for(&self, area: WorkArea) -> String {
        self.displays
            .iter()
            .find(|display| display.work_area == area)
            .map(|display| display.id.clone())
            .or_else(|| {
                self.displays
                    .iter()
                    .find(|display| display.primary)
                    .or_else(|| self.displays.first())
                    .map(|display| display.id.clone())
            })
            .unwrap_or_default()
    }

    fn emit(&self, event: FloatBallEvent) {
        let _ = self.events.send(event);
        self.wake.request_repaint();
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.frame = None;
    }
}

fn monitor_work_area(displays: &[DisplayInfo], ball: super::BallRect) -> WorkArea {
    let (cx, cy) = ball.center();
    monitor_area_at(displays, cx, cy)
}

fn monitor_area_at(displays: &[DisplayInfo], x: i32, y: i32) -> WorkArea {
    let fallback = displays
        .iter()
        .find(|display| display.primary)
        .or_else(|| displays.first())
        .map(|display| display.work_area)
        .unwrap_or(WorkArea {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        });
    displays
        .iter()
        .map(|display| &display.work_area)
        .find(|area| area.contains(x, y))
        .copied()
        .or_else(|| {
            displays
                .iter()
                .map(|display| &display.work_area)
                .min_by_key(|area| {
                    let cx = area.x as i64 + area.width as i64 / 2;
                    let cy = area.y as i64 + area.height as i64 / 2;
                    (cx - x as i64).pow(2) + (cy - y as i64).pow(2)
                })
                .copied()
        })
        .unwrap_or(fallback)
}

/// 分层窗口的 DIB 帧。
struct LayeredFrame {
    width: i32,
    height: i32,
    screen: HDC,
    memory: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
}

impl LayeredFrame {
    fn new(width: i32, height: i32) -> Result<Self, String> {
        let width = width.max(1);
        let height = height.max(1);
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            if screen.is_null() {
                return Err("GetDC(NULL) 失败".into());
            }
            let memory = CreateCompatibleDC(screen);
            if memory.is_null() {
                ReleaseDC(std::ptr::null_mut(), screen);
                return Err("CreateCompatibleDC 失败".into());
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(
                memory,
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            );
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(memory);
                ReleaseDC(std::ptr::null_mut(), screen);
                return Err("CreateDIBSection 失败".into());
            }
            let old = SelectObject(memory, bitmap);
            Ok(Self {
                width,
                height,
                screen,
                memory,
                bitmap,
                old,
                bits: bits as *mut u8,
            })
        }
    }

    fn present(&self, hwnd: HWND, x: i32, y: i32, frame: &OrbFrame) -> Result<(), String> {
        if frame.width as i32 != self.width || frame.height as i32 != self.height {
            return Err(format!(
                "分层帧尺寸不一致: {}×{} vs {}×{}",
                frame.width, frame.height, self.width, self.height
            ));
        }
        let row_bytes = self.width as usize * 4;
        let total = row_bytes * self.height as usize;
        if frame.bgra_premul.len() < total {
            return Err("BGRA 缓冲区小于分层位图".into());
        }
        unsafe {
            std::ptr::copy_nonoverlapping(frame.bgra_premul.as_ptr(), self.bits, total);
        }
        let point = POINT { x, y };
        let size = SIZE {
            cx: self.width,
            cy: self.height,
        };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let ok = unsafe {
            UpdateLayeredWindow(
                hwnd,
                self.screen,
                &point,
                &size,
                self.memory,
                &src,
                0,
                &blend,
                ULW_ALPHA,
            )
        };
        if ok == 0 {
            return Err(format!(
                "UpdateLayeredWindow 失败（远程桌面/合成器可能不支持逐像素 alpha）: Win32 错误 {}",
                unsafe { GetLastError() }
            ));
        }
        Ok(())
    }
}

impl Drop for LayeredFrame {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.memory, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.memory);
            ReleaseDC(std::ptr::null_mut(), self.screen);
        }
    }
}

fn apply_shape(hwnd: HWND, width: i32, height: i32) -> Result<(), String> {
    unsafe {
        let region = CreateRectRgn(0, 0, 0, 0);
        if region.is_null() {
            return Err("CreateRectRgn 失败".into());
        }
        for (x, y, w) in shape_rows(width, height) {
            let row = CreateRectRgn(x, y, x + w, y + 1);
            if row.is_null() {
                DeleteObject(region);
                return Err("CreateRectRgn（圆行）失败".into());
            }
            CombineRgn(region, region, row, RGN_OR);
            DeleteObject(row);
        }
        if SetWindowRgn(hwnd, region, 1) == 0 {
            DeleteObject(region);
            return Err(format!("SetWindowRgn 失败: Win32 错误 {}", GetLastError()));
        }
    }
    Ok(())
}

fn emit(events: &Sender<FloatBallEvent>, wake: &egui::Context, event: FloatBallEvent) {
    let _ = events.send(event);
    wake.request_repaint();
}

fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}
