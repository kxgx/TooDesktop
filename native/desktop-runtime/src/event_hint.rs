//! The emergency affordance is above applications; the performance remains in WorkerW.
use super::*;
use windows_sys::Win32::Graphics::Gdi::*;
unsafe extern "system" fn procedure(hwnd:HWND,msg:u32,w:WPARAM,l:LPARAM)->LRESULT { unsafe {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as isize,
        WM_MOUSEACTIVATE => MA_NOACTIVATEANDEAT as isize,
        WM_PAINT => {
            let mut paint:PAINTSTRUCT=zeroed(); let dc=BeginPaint(hwnd,&mut paint);
            let mut rect:RECT=zeroed();GetClientRect(hwnd,&mut rect);
            let brush=CreateSolidBrush(0x00222222);FillRect(dc,&rect,brush);DeleteObject(brush);
            SetBkMode(dc,TRANSPARENT as i32);SetTextColor(dc,0x00FFFFFF);
            let dpi=windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96);
            let font=CreateFontW(-((14*dpi/96) as i32),0,0,0,400,0,0,0,DEFAULT_CHARSET as u32,0,0,CLEARTYPE_QUALITY as u32,0,wide("Segoe UI").as_ptr());
            let old=SelectObject(dc,font); let mut label=wide("演出中 · 鼠标由剧本控制 · Ctrl + Alt + Esc 紧急退出");
            DrawTextW(dc,label.as_mut_ptr(),(label.len()-1) as i32,&mut rect,DT_CENTER|DT_VCENTER|DT_SINGLELINE);
            SelectObject(dc,old);DeleteObject(font);EndPaint(hwnd,&paint);0
        },
        _=>DefWindowProcW(hwnd,msg,w,l)
    }
} }
pub struct Hint(HWND);
impl Hint {
    pub fn show()->Result<Self,String> { unsafe {
        let class=wide("TooDesktopEmergencyHint");
        let registration=WNDCLASSW{lpszClassName:class.as_ptr(),lpfnWndProc:Some(procedure),..zeroed()};
        if RegisterClassW(&registration)==0 && GetLastError()!=ERROR_CLASS_ALREADY_EXISTS {return Err("无法显示紧急退出提示，演出未开始".into())}
        let monitor=MonitorFromPoint(POINT{x:0,y:0},MONITOR_DEFAULTTOPRIMARY);
        let mut info:MONITORINFO=zeroed();info.cbSize=size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor,&mut info)==0{return Err("无法读取紧急退出提示的屏幕位置".into())}
        let r=info.rcWork;let width=(r.right-r.left-24).min(720);let height=44;
        let hwnd=CreateWindowExW(WS_EX_TOPMOST|WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE|WS_EX_LAYERED|WS_EX_TRANSPARENT,class.as_ptr(),wide("TooDesktop 紧急退出").as_ptr(),WS_POPUP,r.left+(r.right-r.left-width)/2,r.bottom-height-12,width,height,null_mut(),null_mut(),null_mut(),std::ptr::null());
        if hwnd.is_null(){return Err("无法显示紧急退出提示，演出未开始".into())}
        let result=Self(hwnd);
        if SetLayeredWindowAttributes(hwnd,0,255,LWA_ALPHA)==0{return Err("无法显示紧急退出提示".into())}
        let dpi=windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96);
        let width=(r.right-r.left-24).min((720*dpi/96) as i32);let height=(44*dpi/96) as i32;
        if SetWindowPos(hwnd,HWND_TOPMOST,r.left+(r.right-r.left-width)/2,r.bottom-height-12,width,height,SWP_NOACTIVATE|SWP_SHOWWINDOW)==0{return Err("无法定位紧急退出提示".into())}
        UpdateWindow(hwnd);Ok(result)
    } }
}
impl Drop for Hint {fn drop(&mut self){unsafe{DestroyWindow(self.0);}}}

#[cfg(test)] mod tests {
    use super::*;
    #[test] fn hint_is_nonactivating_clickthrough_and_destroyed_without_input_lock() {unsafe{
        let hint=Hint::show().unwrap();let hwnd=hint.0;
        let styles=GetWindowLongPtrW(hwnd,GWL_EXSTYLE) as u32;
        assert_ne!(styles&WS_EX_TOPMOST,0);assert_ne!(styles&WS_EX_NOACTIVATE,0);assert_ne!(styles&WS_EX_TRANSPARENT,0);
        assert_ne!(GetForegroundWindow(),hwnd);
        let mut r:RECT=zeroed();assert_ne!(GetWindowRect(hwnd,&mut r),0);assert!(r.right>r.left && r.bottom>r.top);
        assert_ne!(WindowFromPoint(POINT{x:(r.left+r.right)/2,y:(r.top+r.bottom)/2}),hwnd);
        drop(hint);assert_eq!(IsWindow(hwnd),0);
    }}
}
