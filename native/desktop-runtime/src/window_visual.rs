use super::*;
use windows_sys::Win32::Graphics::{Dwm::*, Gdi::*};

fn check(hr:i32)->Result<(),String> {if hr<0{Err(format!("event_window_composition:{hr}"))}else{Ok(())}}
fn property(window:&event_window::OwnedWindow)->Vec<u16> {wide(&format!("{}-visual",window.marker))}
// The unique property is written before staging the source outside the monitor.
// Cancellation/crash closes that owned source through the durable journal;
// success positions it before the completed boundary is written.
pub fn recover(window:&event_window::OwnedWindow)->Result<(),String> {
    if !event_window::valid(window){return Ok(())}
    unsafe {
        if !GetPropW(window.hwnd as HWND,property(window).as_ptr()).is_null() {
            RemovePropW(window.hwnd as HWND,property(window).as_ptr());
        }
    }
    Ok(())
}
unsafe extern "system" fn procedure(hwnd:HWND,message:u32,w:WPARAM,l:LPARAM)->LRESULT {unsafe {
    match message {
        // A moving representation has no live controls. Eat its clicks without
        // focus changes instead of passing them to desktop icons underneath.
        WM_NCHITTEST => HTCLIENT as isize,
        WM_MOUSEACTIVATE => MA_NOACTIVATEANDEAT as isize,
        WM_ERASEBKGND => 1,
        WM_PAINT => {let mut paint:PAINTSTRUCT=zeroed();BeginPaint(hwnd,&mut paint);EndPaint(hwnd,&paint);0},
        _=>DefWindowProcW(hwnd,message,w,l)
    }
} }
pub fn pump() {unsafe {
    let mut message:MSG=zeroed();
    while PeekMessageW(&mut message,null_mut(),0,0,PM_REMOVE)!=0 {TranslateMessage(&message);DispatchMessageW(&message);}
} }

// A live DWM connection, not a bitmap capture. Only the event-owned Explorer is
// represented. This normal, nonactivating window occupies the source's Z slot.
pub struct Visual { window:event_window::OwnedWindow, hwnd:HWND, thumbnail:isize }
impl Visual {
    pub fn new(window:&event_window::OwnedWindow,r:[i32;4])->Result<Self,String> {unsafe {
        if !event_window::valid(window){return Err("event_window_unavailable".into())}
        let class=wide("TooDesktopWindowMotion");
        let mut registration:WNDCLASSW=zeroed();registration.lpszClassName=class.as_ptr();registration.lpfnWndProc=Some(procedure);
        if RegisterClassW(&registration)==0 && GetLastError()!=ERROR_CLASS_ALREADY_EXISTS {return Err("event_window_visual_class_failed".into())}
        let hwnd=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE,class.as_ptr(),wide("TooDesktop window motion").as_ptr(),WS_POPUP,r[0],r[1],r[2],r[3],null_mut(),null_mut(),null_mut(),std::ptr::null());
        if hwnd.is_null(){return Err("event_window_visual_unavailable".into())}
        let mut visual=Self{window:window.clone(),hwnd,thumbnail:0};
        check(DwmRegisterThumbnail(hwnd,window.hwnd as HWND,&mut visual.thumbnail))?;
        visual.place(r)?;
        // Preserve rollback authority before temporarily staging the source.
        if SetPropW(window.hwnd as HWND,property(window).as_ptr(),hwnd as HANDLE)==0{return Err("event_window_visual_identity_failed".into())}
        if SetWindowPos(hwnd,window.hwnd as HWND,r[0],r[1],r[2],r[3],SWP_NOACTIVATE|SWP_NOOWNERZORDER|SWP_SHOWWINDOW)==0{return Err("event_window_visual_position_failed".into())}
        // DWM cloaking is reserved for the owning process. Keep Explorer live at
        // its original size outside the virtual screen while DWM scales it.
        let x=GetSystemMetrics(SM_XVIRTUALSCREEN)-r[2]-64;
        if SetWindowPos(window.hwnd as HWND,null_mut(),x,r[1],0,0,SWP_NOSIZE|SWP_NOACTIVATE|SWP_NOZORDER|SWP_NOOWNERZORDER)==0{return Err("event_window_staging_failed".into())}
        emit(json!({"v":1,"event":"window-visual","hwnd":hwnd as usize,"source":window.hwnd,"active":true}));
        Ok(visual)
    } }
    pub fn place(&self,r:[i32;4])->Result<(),String> {unsafe {
        if !event_window::valid(&self.window){return Err("event_window_unavailable".into())}
        if SetWindowPos(self.hwnd,null_mut(),r[0],r[1],r[2],r[3],SWP_NOZORDER|SWP_NOACTIVATE|SWP_NOOWNERZORDER|SWP_DEFERERASE|SWP_NOCOPYBITS)==0{return Err("event_window_visual_position_failed".into())}
        let properties=DWM_THUMBNAIL_PROPERTIES{dwFlags:DWM_TNP_RECTDESTINATION|DWM_TNP_VISIBLE|DWM_TNP_OPACITY|DWM_TNP_SOURCECLIENTAREAONLY,rcDestination:RECT{left:0,top:0,right:r[2],bottom:r[3]},opacity:255,fVisible:1,fSourceClientAreaOnly:0,..zeroed()};
        check(DwmUpdateThumbnailProperties(self.thumbnail,&properties))
    } }
    pub fn finish(self,r:[i32;4])->Result<(),String> {
        // Reflow the real application once, then reveal it in the exact final
        // position. Keep the representation visible while that reflow happens.
        event_window::place(&self.window,r)?;
        recover(&self.window)
    }
}
impl Drop for Visual {fn drop(&mut self){unsafe {
    let _=recover(&self.window);
    if self.thumbnail!=0 {DwmUnregisterThumbnail(self.thumbnail);}
    DestroyWindow(self.hwnd);
    emit(json!({"v":1,"event":"window-visual","hwnd":self.hwnd as usize,"source":self.window.hwnd,"active":false}));
} } }
