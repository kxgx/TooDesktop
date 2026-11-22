mod event_window;
mod event_clock;
mod window_visual;
mod input;
mod event_mouse;
mod event_hint;
mod desktop_icons;
mod archive;
mod music_audio;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, io::{self, BufRead, Read, Write}, mem::{size_of, zeroed}, os::windows::{process::CommandExt, io::AsRawHandle, fs::OpenOptionsExt}, path::PathBuf, process::{Command, Stdio}, ptr::null_mut, sync::{mpsc, Arc, Mutex, OnceLock}, thread, time::{Duration, Instant}};
use windows_sys::Win32::{Foundation::*, System::{Threading::*, StationsAndDesktops::*}, UI::WindowsAndMessaging::*};

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }
static OUTPUT: OnceLock<Mutex<Box<dyn Write + Send>>> = OnceLock::new();
fn emit(value: Value) {
    let mut output=OUTPUT.get_or_init(||Mutex::new(Box::new(io::stdout()))).lock().unwrap();
    let _=writeln!(output,"{}",value);let _=output.flush();
}
fn reply(id: &str, result: Result<Value, String>) { match result { Ok(data) => emit(json!({"v":1,"id":id,"ok":true,"data":data})), Err(error) => emit(json!({"v":1,"id":id,"ok":false,"error":error})) } }
// Windows synchronous file handles serialize reads and writes even after clone.
// Separate OVERLAPPED operations keep command reads from blocking acknowledgments.
#[derive(Clone)]
struct Pipe(Arc<fs::File>);
impl Pipe {
    unsafe fn transfer(&self,buffer:*mut u8,length:usize,writing:bool)->io::Result<usize> {
        use windows_sys::Win32::{Storage::FileSystem::{ReadFile,WriteFile},System::IO::{OVERLAPPED,GetOverlappedResult}};
        unsafe {
            let event=CreateEventW(std::ptr::null(),1,0,std::ptr::null());
            if event.is_null() { return Err(io::Error::last_os_error()); }
            let mut operation:OVERLAPPED=zeroed();operation.hEvent=event;
            let handle=self.0.as_raw_handle() as HANDLE;let mut transferred=0;
            let result=if writing { WriteFile(handle,buffer,length.min(u32::MAX as usize) as u32,&mut transferred,&mut operation) } else { ReadFile(handle,buffer,length.min(u32::MAX as usize) as u32,&mut transferred,&mut operation) };
            let mut error=if result!=0 { 0 } else { GetLastError() };
            if error==ERROR_IO_PENDING { error=if GetOverlappedResult(handle,&operation,&mut transferred,1)!=0 {0} else {GetLastError()}; }
            CloseHandle(event);
            if error==0 {Ok(transferred as usize)} else if !writing && error==ERROR_BROKEN_PIPE {Ok(0)} else {Err(io::Error::from_raw_os_error(error as i32))}
        }
    }
}
impl Read for Pipe { fn read(&mut self,buffer:&mut [u8])->io::Result<usize> { unsafe {self.transfer(buffer.as_mut_ptr(),buffer.len(),false)} } }
impl Write for Pipe { fn write(&mut self,buffer:&[u8])->io::Result<usize> { unsafe {self.transfer(buffer.as_ptr().cast_mut(),buffer.len(),true)} } fn flush(&mut self)->io::Result<()> {Ok(())} }
unsafe extern "system" fn find_icons(hwnd: HWND, parameter: LPARAM) -> i32 {
    unsafe {
        let view = FindWindowExW(hwnd, null_mut(), wide("SHELLDLL_DefView").as_ptr(), std::ptr::null());
        if !view.is_null() {
            let icons = FindWindowExW(view, null_mut(), wide("SysListView32").as_ptr(), std::ptr::null());
            if !icons.is_null() { *(parameter as *mut usize) = icons as usize; return 0; }
        }
        1
    }
}
fn icons() -> HWND { let mut result: usize = 0; unsafe { EnumWindows(Some(find_icons), &mut result as *mut usize as isize); } result as HWND }
fn pid(hwnd: HWND) -> u32 { let mut value = 0; unsafe { GetWindowThreadProcessId(hwnd, &mut value); } value }
fn window_identity_valid(hwnd: usize, expected_pid: u32) -> bool {
    hwnd != 0 && unsafe { IsWindow(hwnd as HWND) != 0 } && pid(hwnd as HWND) == expected_pid
}
fn parent_pid(target:u32)->Option<u32> {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot,Process32FirstW,Process32NextW,PROCESSENTRY32W,TH32CS_SNAPPROCESS};
    unsafe {
        let snapshot=CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0);if snapshot==INVALID_HANDLE_VALUE {return None;}
        let mut entry:PROCESSENTRY32W=zeroed();entry.dwSize=size_of::<PROCESSENTRY32W>() as u32;let mut found=None;
        if Process32FirstW(snapshot,&mut entry)!=0 { loop { if entry.th32ProcessID==target {found=Some(entry.th32ParentProcessID);break;} if Process32NextW(snapshot,&mut entry)==0 {break;} } }
        CloseHandle(snapshot);found
    }
}
fn image_path(target:u32)->Option<String> {
    unsafe {
        let process=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,target);if process.is_null() {return None;}
        let mut name=[0u16;1024];let mut size=name.len() as u32;
        let ok=QueryFullProcessImageNameW(process,PROCESS_NAME_WIN32,name.as_mut_ptr(),&mut size);CloseHandle(process);
        if ok==0 {None} else {Some(String::from_utf16_lossy(&name[..size as usize]).to_lowercase())}
    }
}
/// The authenticated controller may attach its own windows or those of the desktop host it started
/// (docs/contracts/desktop-host-v1.md): a direct child process running the same executable.
fn surface_owner_allowed(owner:u32,controller:u32)->bool {
    if controller==0 || owner==0 {return false;}
    if owner==controller {return true;}
    parent_pid(owner)==Some(controller) && matches!((image_path(owner),image_path(controller)),(Some(a),Some(b)) if a==b)
}
fn window_class(hwnd:HWND)->String { unsafe {let mut name=[0u16;256];let n=GetClassNameW(hwnd,name.as_mut_ptr(),256);String::from_utf16_lossy(&name[..n.max(0) as usize])} }
unsafe extern "system" fn find_wallpaper_host(hwnd:HWND,parameter:LPARAM)->i32 {
    unsafe {
        if !FindWindowExW(hwnd,null_mut(),wide("SHELLDLL_DefView").as_ptr(),std::ptr::null()).is_null() {
            // Raised Windows 11 desktops keep DefView and WorkerW under Progman.
            // Our layered child must sit directly below DefView, above the wallpaper.
            if window_class(hwnd)=="Progman" && GetWindowLongPtrW(hwnd,GWL_EXSTYLE)&WS_EX_NOREDIRECTIONBITMAP as isize!=0 {
                let worker=FindWindowExW(hwnd,null_mut(),wide("WorkerW").as_ptr(),std::ptr::null());
                if !worker.is_null() && pid(worker)==pid(hwnd) {*(parameter as *mut usize)=hwnd as usize;return 0;}
            }
            let worker=FindWindowExW(null_mut(),hwnd,wide("WorkerW").as_ptr(),std::ptr::null());
            if !worker.is_null() {*(parameter as *mut usize)=worker as usize;return 0;}
        }
        1
    }
}
fn wallpaper_host(create:bool)->HWND {
    let find=||{let mut result=0usize;unsafe {EnumWindows(Some(find_wallpaper_host),&mut result as *mut usize as isize);}result as HWND};
    let found=find();if !found.is_null() || !create {return found;}
    unsafe {
        let progman=FindWindowW(wide("Progman").as_ptr(),std::ptr::null());
        if progman.is_null() {return null_mut();}
        let mut result=0;SendMessageTimeoutW(progman,0x052C,0xD,1,SMTO_ABORTIFHUNG,1000,&mut result);
    }
    find()
}
fn inspect_window(hwnd:HWND)->Result<Value,String> {
    unsafe {
        if IsWindow(hwnd)==0 {return Err("window_unavailable".into());}
        let parent=GetParent(hwnd);let root=GetAncestor(hwnd,GA_ROOT);let mut rect:RECT=zeroed();GetWindowRect(hwnd,&mut rect);
        let mut client:RECT=zeroed();GetClientRect(hwnd,&mut client);
        let mut gui:GUITHREADINFO=zeroed();gui.cbSize=size_of::<GUITHREADINFO>() as u32;
        GetGUIThreadInfo(GetWindowThreadProcessId(hwnd,null_mut()),&mut gui);
        let mut above=vec![];let mut sibling=GetWindow(hwnd,GW_HWNDPREV);
        while !sibling.is_null() && above.len()<16 {above.push(json!({"hwnd":sibling as usize,"class":window_class(sibling),"pid":pid(sibling),"visible":IsWindowVisible(sibling)!=0}));sibling=GetWindow(sibling,GW_HWNDPREV);}
        Ok(json!({"hwnd":hwnd as usize,"pid":pid(hwnd),"parent":parent as usize,"parentClass":window_class(parent),"root":root as usize,"rootClass":window_class(root),"foreground":GetForegroundWindow() as usize,"keyboardFocus":gui.hwndFocus as usize,"keyboardFocusPid":pid(gui.hwndFocus),"minimized":IsIconic(hwnd)!=0,"maximized":IsZoomed(hwnd)!=0,"topmost":GetWindowLongPtrW(hwnd,GWL_EXSTYLE)&WS_EX_TOPMOST as isize!=0,"child":GetWindowLongPtrW(hwnd,GWL_STYLE)&WS_CHILD as isize!=0,"visible":IsWindowVisible(hwnd)!=0,"rect":[rect.left,rect.top,rect.right,rect.bottom],"client":[client.left,client.top,client.right,client.bottom],"above":above}))
    }
}
fn attach_wallpaper(hwnd:HWND,owner:u32,controller:u32,virtual_desktop:bool)->Result<Value,String> {
    if !window_identity_valid(hwnd as usize,owner) || (controller!=0 && !surface_owner_allowed(owner,controller)) || !window_class(hwnd).starts_with("Chrome_WidgetWin_") {return Err("surface_owner_mismatch".into());}
    let host=wallpaper_host(true);if host.is_null() {return Err("wallpaper_layer_unavailable".into());}
    unsafe {
        use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint,GetMonitorInfoW,MONITORINFO,MONITOR_DEFAULTTOPRIMARY};
        let mut monitor:MONITORINFO=zeroed();monitor.cbSize=size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromPoint(POINT{x:0,y:0},MONITOR_DEFAULTTOPRIMARY),&mut monitor)==0 {return Err("surface_bounds_unavailable".into());}
        let rect=if virtual_desktop { let x=GetSystemMetrics(SM_XVIRTUALSCREEN);let y=GetSystemMetrics(SM_YVIRTUALSCREEN); RECT{left:x,top:y,right:x+GetSystemMetrics(SM_CXVIRTUALSCREEN),bottom:y+GetSystemMetrics(SM_CYVIRTUALSCREEN)} } else {monitor.rcMonitor};
        let mut origin=POINT{x:rect.left,y:rect.top};windows_sys::Win32::Graphics::Gdi::MapWindowPoints(null_mut(),host,&mut origin,1);
        let old_style=GetWindowLongPtrW(hwnd,GWL_STYLE);let old_ex=GetWindowLongPtrW(hwnd,GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd,GWL_STYLE,(old_style & !(WS_POPUP as isize)) | WS_CHILD as isize);
        SetWindowPos(hwnd,HWND_NOTOPMOST,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE);
        let raised=window_class(host)=="Progman" && GetWindowLongPtrW(host,GWL_EXSTYLE)&WS_EX_NOREDIRECTIONBITMAP as isize!=0;
        let defview=if raised {FindWindowExW(host,null_mut(),wide("SHELLDLL_DefView").as_ptr(),std::ptr::null())} else {null_mut()};
        if raised && defview.is_null() {return Err("wallpaper_layer_unavailable".into());}
        SetWindowLongPtrW(hwnd,GWL_EXSTYLE,(old_ex & !(WS_EX_TOPMOST as isize)) | if raised {WS_EX_LAYERED as isize} else {0});
        if raised && SetLayeredWindowAttributes(hwnd,0,255,LWA_ALPHA)==0 {return Err(format!("surface_alpha_failed:{}",GetLastError()));}
        SetLastError(0);let previous=SetParent(hwnd,host);let error=GetLastError();
        if previous.is_null() && error!=0 {SetWindowLongPtrW(hwnd,GWL_STYLE,old_style);return Err(format!("surface_attach_failed:{error}"));}
        if SetWindowPos(hwnd,if raised {defview} else {HWND_TOP},origin.x,origin.y,rect.right-rect.left,rect.bottom-rect.top,SWP_NOACTIVATE|SWP_FRAMECHANGED|SWP_SHOWWINDOW)==0 {return Err(format!("surface_position_failed:{}",GetLastError()));}
        if GetParent(hwnd)!=host || GetWindowLongPtrW(hwnd,GWL_EXSTYLE)&WS_EX_TOPMOST as isize!=0 {return Err("surface_layer_mismatch".into());}
    }
    inspect_window(hwnd)
}

fn attach_interaction(hwnd:HWND,owner:u32,controller:u32,rect:&Value,show:bool)->Result<Value,String> {
    // Only the authenticated Electron owner can attach its own small interaction surface.
    if !surface_owner_allowed(owner,controller) || !window_identity_valid(hwnd as usize,owner) || !window_class(hwnd).starts_with("Chrome_WidgetWin_") {return Err("surface_owner_mismatch".into());}
    let number=|key:&str|rect[key].as_i64().filter(|n|n.abs()<=131072).map(|n|n as i32).ok_or_else(||"invalid_surface_bounds".to_string());
    let x=number("x")?;let y=number("y")?;let width=number("width")?;let height=number("height")?;
    if width<1 || height<1 || width>2048 || height>2048 {return Err("invalid_surface_bounds".into());}
    let icon_view=icons();if icon_view.is_null(){return Err("desktop_layer_unavailable".into());}
    unsafe {
        let host=GetParent(icon_view);if host.is_null() || window_class(host)!="SHELLDLL_DefView" {return Err("desktop_layer_unavailable".into());}
        let style=GetWindowLongPtrW(hwnd,GWL_STYLE);
        SetWindowLongPtrW(hwnd,GWL_STYLE,(style & !((WS_POPUP|WS_CAPTION|WS_THICKFRAME) as isize)) | WS_CHILD as isize);
        SetWindowPos(hwnd,HWND_NOTOPMOST,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE);
        SetWindowLongPtrW(hwnd,GWL_EXSTYLE,(GetWindowLongPtrW(hwnd,GWL_EXSTYLE) & !(WS_EX_TOPMOST as isize)) | WS_EX_TOOLWINDOW as isize);
        if GetParent(hwnd)!=host {
            SetLastError(0);let previous=SetParent(hwnd,host);let error=GetLastError();
            if previous.is_null() && error!=0 {SetWindowLongPtrW(hwnd,GWL_STYLE,style);return Err(format!("surface_attach_failed:{error}"));}
        }
        let mut origin=POINT{x,y};windows_sys::Win32::Graphics::Gdi::MapWindowPoints(null_mut(),host,&mut origin,1);
        // Electron publishes Chromium with showInactive only after parenting. This command
        // also repairs that call's top-level coordinates without activating Explorer.
        if SetWindowPos(hwnd,HWND_TOP,origin.x,origin.y,width,height,SWP_NOACTIVATE|SWP_FRAMECHANGED|if show {SWP_SHOWWINDOW}else{0})==0 {return Err(format!("surface_position_failed:{}",GetLastError()));}
        if GetParent(hwnd)!=host || GetWindowLongPtrW(hwnd,GWL_EXSTYLE)&WS_EX_TOPMOST as isize!=0 {return Err("surface_layer_mismatch".into());}
    }
    inspect_window(hwnd)
}

/// Dragging the orb: the surface is already a child of the desktop view, so only its position changes.
fn move_interaction(hwnd:HWND,owner:u32,controller:u32,rect:&Value)->Result<Value,String> {
    if !surface_owner_allowed(owner,controller) || !window_identity_valid(hwnd as usize,owner) || !window_class(hwnd).starts_with("Chrome_WidgetWin_") {return Err("surface_owner_mismatch".into());}
    let number=|key:&str|rect[key].as_i64().filter(|n|n.abs()<=131072).map(|n|n as i32).ok_or_else(||"invalid_surface_bounds".to_string());
    let x=number("x")?;let y=number("y")?;
    unsafe {
        let host=GetParent(hwnd);if host.is_null() || window_class(host)!="SHELLDLL_DefView" {return Err("surface_not_attached".into());}
        let mut origin=POINT{x,y};windows_sys::Win32::Graphics::Gdi::MapWindowPoints(null_mut(),host,&mut origin,1);
        if SetWindowPos(hwnd,null_mut(),origin.x,origin.y,0,0,SWP_NOACTIVATE|SWP_NOZORDER|SWP_NOSIZE)==0 {return Err("surface_position_failed".into());}
    }
    Ok(json!({}))
}

/// Dragging the orb, done the way native widgets do it: once the button is down the whole drag runs here, on
/// its own thread, following the cursor once per display refresh (DwmFlush) until the button is released. No
/// message per mouse move crosses to the app, so the orb stays under the finger. Replies {moved, ball} at the end.
fn drag_interaction(id:String,hwnd:HWND,owner:u32,controller:u32,ball:&Value,threshold:i64)->Result<(),String> {
    if !surface_owner_allowed(owner,controller) || !window_identity_valid(hwnd as usize,owner) || !window_class(hwnd).starts_with("Chrome_WidgetWin_") {return Err("surface_owner_mismatch".into());}
    let number=|key:&str|ball[key].as_i64().filter(|n|n.abs()<=131072).map(|n|n as i32).ok_or_else(||"invalid_surface_bounds".to_string());
    let (bx,by,bw,bh)=(number("x")?,number("y")?,number("width")?.max(1),number("height")?.max(1));
    let host=unsafe{GetParent(hwnd)};if host.is_null() || window_class(host)!="SHELLDLL_DefView" {return Err("surface_not_attached".into());}
    let (window,host)=(hwnd as usize,host as usize);let threshold=threshold.clamp(1,64) as i32;
    thread::spawn(move||reply(&id,drag_loop(window as HWND,host as HWND,(bx,by,bw,bh),threshold)));
    Ok(())
}
fn drag_loop(hwnd:HWND,host:HWND,ball:(i32,i32,i32,i32),threshold:i32)->Result<Value,String> { unsafe {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState,VK_LBUTTON,VK_RBUTTON};
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint,GetMonitorInfoW,MONITORINFO,MONITOR_DEFAULTTONEAREST,MapWindowPoints};
    let (bx,by,bw,bh)=ball;
    let mut start:POINT=zeroed();if GetCursorPos(&mut start)==0 {return Err("cursor_unavailable".into());}
    let mut win:RECT=zeroed();if GetWindowRect(hwnd,&mut win)==0 {return Err("surface_gone".into());}
    let (ox,oy)=(bx-win.left,by-win.top);   // where the orb sits inside its window
    let button=if GetSystemMetrics(SM_SWAPBUTTON)!=0 {VK_RBUTTON} else {VK_LBUTTON};
    let began=std::time::Instant::now();let (mut moved,mut last)=(false,(bx,by));
    while (GetAsyncKeyState(button as i32) as u16)&0x8000!=0 && began.elapsed()<std::time::Duration::from_secs(120) {
        if IsWindow(hwnd)==0 {return Err("surface_gone".into());}
        let mut p:POINT=zeroed();GetCursorPos(&mut p);
        let (dx,dy)=(p.x-start.x,p.y-start.y);
        if !moved && dx*dx+dy*dy<threshold*threshold {thread::sleep(std::time::Duration::from_millis(4));continue;}
        moved=true;
        // Keep the whole orb on the work area of the screen the cursor is on (it can cross screens).
        let mut info:MONITORINFO=zeroed();info.cbSize=size_of::<MONITORINFO>() as u32;
        let (mut x,mut y)=(bx+dx,by+dy);
        if GetMonitorInfoW(MonitorFromPoint(p,MONITOR_DEFAULTTONEAREST),&mut info)!=0 {
            let w=info.rcWork;x=x.clamp(w.left,(w.right-bw).max(w.left));y=y.clamp(w.top,(w.bottom-bh).max(w.top));
        }
        if (x,y)!=last {
            let mut origin=POINT{x:x-ox,y:y-oy};MapWindowPoints(null_mut(),host,&mut origin,1);
            SetWindowPos(hwnd,null_mut(),origin.x,origin.y,0,0,SWP_NOACTIVATE|SWP_NOZORDER|SWP_NOSIZE|SWP_ASYNCWINDOWPOS);
            last=(x,y);
        }
        if windows_sys::Win32::Graphics::Dwm::DwmFlush()<0 {thread::sleep(std::time::Duration::from_millis(8));}
    }
    Ok(json!({"moved":moved,"ball":{"x":last.0,"y":last.1,"width":bw,"height":bh}}))
}}

fn loading_rect(x:i32,y:i32,width:i32,height:i32,desktop:RECT)->Result<RECT,String> {
    // Electron DIP conversion may round a fractional-scale display outward by a
    // few pixels. Windows' physical desktop bounds are authoritative.
    let right=x+width;let bottom=y+height;
    if width<1 || height<1 || width>32768 || height>32768 || x<desktop.left-8 || y<desktop.top-8 || right>desktop.right+8 || bottom>desktop.bottom+8 {return Err("invalid_surface_bounds".into());}
    let value=RECT{left:x.max(desktop.left),top:y.max(desktop.top),right:right.min(desktop.right),bottom:bottom.min(desktop.bottom)};
    if value.right<=value.left || value.bottom<=value.top {return Err("invalid_surface_bounds".into());}
    Ok(value)
}
fn attach_desktop_loading(hwnd:HWND,owner:u32,controller:u32,rect:&Value)->Result<Value,String> {
    if !surface_owner_allowed(owner,controller) || !window_identity_valid(hwnd as usize,owner) || !window_class(hwnd).starts_with("Chrome_WidgetWin_") {return Err("surface_owner_mismatch".into());}
    let number=|key:&str|rect[key].as_i64().filter(|n|n.abs()<=131072).map(|n|n as i32).ok_or_else(||"invalid_surface_bounds".to_string());
    let x=number("x")?;let y=number("y")?;let width=number("width")?;let height=number("height")?;
    unsafe {
        let vx=GetSystemMetrics(SM_XVIRTUALSCREEN);let vy=GetSystemMetrics(SM_YVIRTUALSCREEN);
        let bounds=loading_rect(x,y,width,height,RECT{left:vx,top:vy,right:vx+GetSystemMetrics(SM_CXVIRTUALSCREEN),bottom:vy+GetSystemMetrics(SM_CYVIRTUALSCREEN)})?;
        let (x,y,width,height)=(bounds.left,bounds.top,bounds.right-bounds.left,bounds.bottom-bounds.top);
        // Cover the icon view visually without modifying Explorer's icon visibility.
        // This desktop child remains below application windows and the taskbar.
        let icon_view=icons();if icon_view.is_null(){return Err("desktop_layer_unavailable".into());}
        let host=GetParent(icon_view);if host.is_null() || window_class(host)!="SHELLDLL_DefView" {return Err("desktop_layer_unavailable".into());}
        let style=GetWindowLongPtrW(hwnd,GWL_STYLE);
        let fresh=GetParent(hwnd)!=host;
        if fresh {
            SetWindowLongPtrW(hwnd,GWL_STYLE,(style & !((WS_POPUP | WS_CAPTION | WS_THICKFRAME) as isize)) | WS_CHILD as isize);
            SetWindowPos(hwnd,HWND_NOTOPMOST,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE);
            SetWindowLongPtrW(hwnd,GWL_EXSTYLE,(GetWindowLongPtrW(hwnd,GWL_EXSTYLE) & !(WS_EX_TOPMOST as isize)) | WS_EX_TOOLWINDOW as isize);
            SetLastError(0);let previous=SetParent(hwnd,host);let error=GetLastError();
            if previous.is_null() && error!=0 {SetWindowLongPtrW(hwnd,GWL_STYLE,style);return Err(format!("surface_attach_failed:{error}"));}
        }
        let mut current:RECT=zeroed();GetWindowRect(hwnd,&mut current);
        if fresh || current.left!=x || current.top!=y || current.right!=x+width || current.bottom!=y+height {
            let mut origin=POINT{x,y};windows_sys::Win32::Graphics::Gdi::MapWindowPoints(null_mut(),host,&mut origin,1);
            if SetWindowPos(hwnd,HWND_TOP,origin.x,origin.y,width,height,SWP_NOACTIVATE|SWP_FRAMECHANGED|SWP_SHOWWINDOW)==0 {return Err(format!("surface_position_failed:{}",GetLastError()));}
        } else if GetWindow(hwnd,GW_HWNDPREV)!=null_mut() || IsWindowVisible(hwnd)==0 {
            // Keep this temporary cover above desktop children without reflow/repaint.
            SetWindowPos(hwnd,HWND_TOP,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE|SWP_SHOWWINDOW);
        }
        if GetParent(hwnd)!=host || GetWindowLongPtrW(hwnd,GWL_EXSTYLE)&WS_EX_TOPMOST as isize!=0 {return Err("surface_layer_mismatch".into());}
    }
    inspect_window(hwnd)
}

fn start_guardian(path: &PathBuf, executable: &std::path::Path) -> Result<(), String> {
    let ready = path.with_extension("ready");
    let mut child = match Command::new(executable).arg("--guardian").arg(path).creation_flags(0x08000000).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        Ok(child) => child,
        Err(error) => { let _=fs::remove_file(path); return Err(format!("guardian_unavailable:{error}")); }
    };
    let deadline=Instant::now()+Duration::from_secs(2);
    while !ready.exists() {
        if Instant::now()>=deadline || child.try_wait().map_err(|e|e.to_string())?.is_some() {
            let _=fs::remove_file(path); let _=fs::remove_file(&ready);
            return Err("guardian_unavailable:startup_timeout_or_exit".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    let _=fs::remove_file(ready);
    Ok(())
}
#[derive(Serialize, Deserialize, Clone)]
struct SavedWindow { hwnd: usize, pid: u32, flags: u32, show: u32, min: [i32;2], max: [i32;2], rect: [i32;4] }
#[derive(Serialize, Deserialize)]
struct Journal { #[serde(default)] duration_ms:Option<u64>, #[serde(default)] mouse_buttons:u8, #[serde(default)] input_tag:usize, #[serde(default)] completed: bool, #[serde(default)] owned_window: Option<event_window::OwnedWindow>, #[serde(default)] launch_folder: Option<String>, #[serde(default)] launch_before: Vec<usize>, #[serde(default)] window_preparation: bool, parent: u32, icons: usize, icons_pid: u32, icons_visible: bool, windows: Vec<SavedWindow>, foreground: usize, foreground_pid: u32 }
struct Capture { exclude_pid: u32, windows: Vec<SavedWindow> }
unsafe extern "system" fn collect(hwnd: HWND, parameter: LPARAM) -> i32 {
    unsafe {
        let capture = &mut *(parameter as *mut Capture);
        let mut class = [0u16;256]; let count = GetClassNameW(hwnd, class.as_mut_ptr(), 256);
        let class = String::from_utf16_lossy(&class[..count.max(0) as usize]);
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 || pid(hwnd) == capture.exclude_pid || pid(hwnd) == std::process::id() || ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"].contains(&class.as_str()) || GetWindowLongPtrW(hwnd,GWL_EXSTYLE) & WS_EX_TOOLWINDOW as isize != 0 { return 1; }
        let mut placement: WINDOWPLACEMENT = zeroed(); placement.length = size_of::<WINDOWPLACEMENT>() as u32;
        if GetWindowPlacement(hwnd, &mut placement) != 0 {
            capture.windows.push(SavedWindow { hwnd: hwnd as usize, pid: pid(hwnd), flags: placement.flags, show: placement.showCmd, min:[placement.ptMinPosition.x,placement.ptMinPosition.y], max:[placement.ptMaxPosition.x,placement.ptMaxPosition.y], rect:[placement.rcNormalPosition.left,placement.rcNormalPosition.top,placement.rcNormalPosition.right,placement.rcNormalPosition.bottom] });
        }
        1
    }
}
fn restore(journal: &Journal) -> Vec<String> {
    let mut errors = vec![];
    if let Err(error)=event_mouse::release_journal(journal){errors.push(error)}
    if let Some(window)=&journal.owned_window {
        if journal.completed { if let Err(error)=event_window::release(window){errors.push(error);} }
        else if let Err(error)=event_window::close(window){errors.push(error)}
    }
    event_window::cleanup_launch(journal);
    unsafe {
        let hwnd = journal.icons as HWND;
        if !hwnd.is_null() && IsWindow(hwnd) != 0 && pid(hwnd) == journal.icons_pid { ShowWindowAsync(hwnd, if journal.icons_visible { SW_SHOWNA } else { SW_HIDE }); }
        for w in journal.windows.iter().filter(|_| !journal.completed) {
            let hwnd = w.hwnd as HWND;
            if IsWindow(hwnd) == 0 || pid(hwnd) != w.pid { continue; }
            let mut placement: WINDOWPLACEMENT = zeroed(); placement.length = size_of::<WINDOWPLACEMENT>() as u32;
            placement.flags = w.flags | WPF_ASYNCWINDOWPLACEMENT; placement.showCmd = w.show;
            placement.ptMinPosition = POINT { x:w.min[0], y:w.min[1] }; placement.ptMaxPosition = POINT { x:w.max[0], y:w.max[1] };
            placement.rcNormalPosition = RECT { left:w.rect[0],top:w.rect[1],right:w.rect[2],bottom:w.rect[3] };
            if SetWindowPlacement(hwnd,&placement) == 0 { errors.push(format!("window_restore:{}",w.hwnd)); }
        }
        let foreground = journal.foreground as HWND;
        if !journal.completed && IsWindow(foreground) != 0 && pid(foreground) == journal.foreground_pid { SetForegroundWindow(foreground); }
    }
    errors
}
#[derive(Deserialize, Clone)]
#[serde(rename_all="kebab-case")]
enum Kind { MouseSequence, HideIcons, ShowIcons, ShowDesktop, RestoreWindows, IconsFall, WindowOpen, WindowClose, WindowMove, WindowMinimize, WindowMaximize, WindowRestore }
#[derive(Deserialize, Clone)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
struct Action { #[serde(default)] points:Option<Vec<event_mouse::Point>>, id: String, at_ms: u64, kind: Kind, #[serde(default)] target:Option<String>, #[serde(default)] bounds:Option<event_window::Bounds>, #[serde(default)] duration_ms:Option<u64>, #[serde(default)] easing:Option<String> }
#[derive(Deserialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
struct Start { duration_ms: u64, actions: Vec<Action>, exclude_pid: u32, lock_desktop: bool }
struct Session { mouse:Option<event_mouse::Driver>, hint:Option<event_hint::Hint>, input_tag:usize, start: Instant, heartbeat: Instant, media_tick: Instant, clock:event_clock::MediaClock, next_frame:Instant, current_ms:u64, duration:u64, actions:Vec<Action>, done:Vec<String>, journal:Journal, path:PathBuf, input:Option<input::Guard>, window:Option<event_window::OwnedWindow>, motion:Option<event_window::Motion> }
impl Session {
    fn start(mut spec: Start) -> Result<Self,String> {
        if !(500..=9_007_199_254_740_991).contains(&spec.duration_ms) || spec.actions.len() > 64 || spec.actions.iter().any(|a| a.at_ms >= spec.duration_ms) { return Err("invalid_timeline".into()); }
        if !active_desktop() { return Err("desktop_unavailable".into()); }
        spec.actions.sort_by_key(|action|action.at_ms);
        if spec.actions.iter().map(|a|&a.id).collect::<std::collections::HashSet<_>>().len()!=spec.actions.len(){return Err("duplicate_action_id".into())}
        event_mouse::validate(&spec.actions,spec.duration_ms,spec.lock_desktop)?;
        let window_actions:Vec<_>=spec.actions.iter().filter(|a|matches!(a.kind,Kind::WindowOpen|Kind::WindowClose|Kind::WindowMove|Kind::WindowMinimize|Kind::WindowMaximize|Kind::WindowRestore)).collect();
        if !window_actions.is_empty() {
            if window_actions.iter().filter(|a|matches!(a.kind,Kind::WindowOpen)).count()!=1 || !matches!(window_actions[0].kind,Kind::WindowOpen) {return Err("window_open_required".into())}
            for (i,a) in window_actions.iter().enumerate(){if a.target.as_deref()!=Some("this-pc") || !a.bounds.as_ref().is_some_and(|b|b.valid()) || !a.duration_ms.is_some_and(|d|(200..=10000).contains(&d)) || !matches!(a.easing.as_deref(),Some("linear"|"smooth")) || matches!(a.kind,Kind::WindowClose)&&i+1!=window_actions.len() || matches!(a.kind,Kind::WindowMove)&&a.at_ms+a.duration_ms.unwrap()>spec.duration_ms{return Err("invalid_window_timeline".into())}}
        }
        let icon_hwnd = icons();
        if spec.actions.iter().any(|a| matches!(a.kind,Kind::HideIcons | Kind::ShowIcons | Kind::IconsFall)) && icon_hwnd.is_null() { return Err("desktop_icons_unavailable".into()); }
        let foreground = unsafe { GetForegroundWindow() };
        let mut capture = Capture { exclude_pid:spec.exclude_pid, windows:vec![] };
        if spec.actions.iter().any(|a| matches!(a.kind,Kind::ShowDesktop | Kind::RestoreWindows)) { unsafe { EnumWindows(Some(collect), &mut capture as *mut Capture as isize); } }
        let journal = Journal { duration_ms:Some(spec.duration_ms), mouse_buttons:0,input_tag:0,completed:false, owned_window:None, launch_folder:None, launch_before:vec![], window_preparation:false, parent:std::process::id(), icons:icon_hwnd as usize, icons_pid:pid(icon_hwnd), icons_visible: unsafe { IsWindowVisible(icon_hwnd) != 0 }, windows:capture.windows, foreground:foreground as usize, foreground_pid:pid(foreground) };
        let nonce=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("too-desktop-event-{}-{}.json",std::process::id(),nonce));
        let empty=Journal { duration_ms:Some(spec.duration_ms), mouse_buttons:0,input_tag:0,completed:false, owned_window:None, launch_folder:None, launch_before:vec![], window_preparation:!window_actions.is_empty(), parent:journal.parent,icons:0,icons_pid:0,icons_visible:false,windows:vec![],foreground:if window_actions.is_empty(){0}else{journal.foreground},foreground_pid:if window_actions.is_empty(){0}else{journal.foreground_pid} };
        fs::write(&path,serde_json::to_vec(&empty).unwrap()).map_err(|e| e.to_string())?;
        emit(json!({"v":1,"event":"journal","path":path}));
        start_guardian(&path, &std::env::current_exe().map_err(|e|e.to_string())?)?;
        let window=if !window_actions.is_empty(){match event_window::prepare(&path){Ok(window)=>Some(window),Err(error)=>{if let Ok(bytes)=fs::read(&path){if let Ok(j)=serde_json::from_slice::<Journal>(&bytes){restore(&j);}}let _=fs::remove_file(&path);return Err(error)}}}else{None};
        let input_tag=event_mouse::marker();
        let hint=if spec.lock_desktop {match event_hint::Hint::show(){Ok(hint)=>Some(hint),Err(error)=>{if let Ok(bytes)=fs::read(&path){if let Ok(j)=serde_json::from_slice::<Journal>(&bytes){restore(&j);}}let _=fs::remove_file(&path);return Err(error)}}}else{None};
        let input = if spec.lock_desktop { match input::Guard::start(true,input_tag) { Ok(guard)=>Some(guard), Err(error)=>{if let Ok(bytes)=fs::read(&path){if let Ok(j)=serde_json::from_slice::<Journal>(&bytes){restore(&j);}}let _=fs::remove_file(&path);return Err(error);} } } else { None };
        Ok(Self { mouse:None,hint,input_tag,start:Instant::now(), heartbeat:Instant::now(), media_tick:Instant::now(), clock:event_clock::MediaClock::new(Instant::now()), next_frame:Instant::now(), current_ms:0, duration:spec.duration_ms, actions:spec.actions, done:vec![], journal, path, input, window, motion:None })
    }
    fn tick(&mut self, time:u64) -> Result<(),String> {
        if time < self.current_ms || time > self.duration + 500 { return Err("invalid_media_clock".into()); }
        if time > self.current_ms { self.media_tick=Instant::now(); }
        self.current_ms=time;
        self.clock.confirm(time,Instant::now());
        for action in &self.actions {
            if action.at_ms > time || self.done.contains(&action.id) { continue; }
            if let Some(mouse)=&mut self.mouse {if mouse.confirm(action.at_ms,&self.path)?{self.mouse=None;}}
            // Persist only the state this action is about to change, before touching Windows.
            let mut touched:Journal=serde_json::from_slice(&fs::read(&self.path).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
            match action.kind {
                Kind::HideIcons | Kind::ShowIcons | Kind::IconsFall => { touched.icons=self.journal.icons; touched.icons_pid=self.journal.icons_pid; touched.icons_visible=self.journal.icons_visible; },
                Kind::ShowDesktop | Kind::RestoreWindows => { touched.windows=self.journal.windows.clone(); touched.foreground=self.journal.foreground; touched.foreground_pid=self.journal.foreground_pid; },
                _ => {}
            }
            let temporary=self.path.with_extension("pending");
            fs::write(&temporary,serde_json::to_vec(&touched).unwrap()).map_err(|e|e.to_string())?;
            fs::rename(&temporary,&self.path).map_err(|e|e.to_string())?;
            match action.kind {
                Kind::MouseSequence=>{self.mouse=Some(event_mouse::Driver::new(action,self.input_tag));self.next_frame=Instant::now();},
                Kind::WindowOpen|Kind::WindowMove|Kind::WindowClose|Kind::WindowMinimize|Kind::WindowMaximize|Kind::WindowRestore=>{
                    if let (Some(window),Some(motion))=(&self.window,&mut self.motion){event_window::advance(window,motion,action.at_ms as f64)?;}
                    if let Some(motion)=&mut self.motion {motion.finish_visual()?;}
                    self.motion=None;
                    let window=self.window.as_ref().ok_or("event_window_unavailable")?;
                    if !event_window::valid(window){return Err("event_window_unavailable".into())}
                    let hwnd=window.hwnd as HWND;
                    match action.kind {
                        Kind::WindowOpen=>{event_window::place(window,action.bounds.as_ref().unwrap().pixels())?;unsafe{ShowWindowAsync(hwnd,SW_SHOWNOACTIVATE);}},
                        Kind::WindowMove=>{
                            unsafe{if IsIconic(hwnd)!=0 || IsZoomed(hwnd)!=0 {ShowWindow(hwnd,SW_SHOWNOACTIVATE);}}
                            let mut motion=event_window::Motion::new(action.at_ms,action.duration_ms.unwrap(),event_window::rect(window)?,event_window::target_bounds(window,action.bounds.as_ref().unwrap())?,action.easing.as_deref()==Some("smooth"));
                            motion.begin(window)?;self.motion=Some(motion);
                            self.next_frame=Instant::now();
                        },
                        Kind::WindowClose=>{event_window::close(window)?;},
                        Kind::WindowMinimize=>unsafe{ShowWindowAsync(hwnd,SW_SHOWMINNOACTIVE);},
                        Kind::WindowMaximize=>unsafe{ShowWindowAsync(hwnd,SW_MAXIMIZE);},
                        Kind::WindowRestore=>unsafe{ShowWindowAsync(hwnd,SW_SHOWNOACTIVATE);},
                        _=>{}
                    }
                },
                Kind::HideIcons | Kind::IconsFall => unsafe { ShowWindowAsync(self.journal.icons as HWND,SW_HIDE); },
                Kind::ShowIcons => unsafe { ShowWindowAsync(self.journal.icons as HWND,SW_SHOWNA); },
                Kind::RestoreWindows => { let mut windows_only:Journal=serde_json::from_value(serde_json::to_value(&self.journal).unwrap()).unwrap();windows_only.icons=0;let errors=restore(&windows_only);if !errors.is_empty() {return Err(errors.join(";"));} },
                Kind::ShowDesktop => for window in &self.journal.windows { unsafe { let hwnd=window.hwnd as HWND; if IsWindow(hwnd)!=0 && pid(hwnd)==window.pid { ShowWindowAsync(hwnd,SW_FORCEMINIMIZE); } } }
            }
            if matches!(action.kind,Kind::RestoreWindows) {
                touched.windows.clear(); touched.foreground=0; touched.foreground_pid=0;
                fs::write(&temporary,serde_json::to_vec(&touched).unwrap()).map_err(|e|e.to_string())?;
                fs::rename(&temporary,&self.path).map_err(|e|e.to_string())?;
            }
            self.done.push(action.id.clone());
            emit(json!({"v":1,"event":"action","id":action.id,"atMs":time}));
        }
        if let Some(mouse)=&mut self.mouse {if mouse.confirm(time,&self.path)?{self.mouse=None;}}
        // A confirmed end must commit the exact last position before ownership is
        // released, even if the final media report arrived between native frames.
        if time>=self.duration {if let (Some(window),Some(motion))=(&self.window,&mut self.motion){event_window::advance(window,motion,time as f64)?;}}
        Ok(())
    }
    fn animate(&mut self,now:Instant)->Result<(),String> {
        if now<self.next_frame || self.motion.is_none() && self.mouse.is_none() {return Ok(())}
        let barrier=self.actions.iter().find(|a| !self.done.contains(&a.id) && matches!(a.kind,Kind::WindowOpen|Kind::WindowMove|Kind::WindowClose|Kind::WindowMinimize|Kind::WindowMaximize|Kind::WindowRestore)).map_or(self.duration,|a|a.at_ms);
        if let (Some(window),Some(motion))=(&self.window,&mut self.motion) {
            if event_window::advance(window,motion,self.clock.sample(now,barrier))? {self.motion=None;}
        }
        if let Some(mouse)=&mut self.mouse {
            let barrier=self.actions.iter().find(|a|!self.done.contains(&a.id)).map_or(self.duration,|a|a.at_ms);
            mouse.animate(self.clock.sample(now,barrier))?;
        }
        self.next_frame+=event_clock::FRAME_INTERVAL;
        // Skip missed deadlines rather than queueing old window positions.
        let elapsed=Instant::now().saturating_duration_since(self.next_frame);
        if !elapsed.is_zero() {self.next_frame+=event_clock::FRAME_INTERVAL*((elapsed.as_nanos()/event_clock::FRAME_INTERVAL.as_nanos()) as u32+1);}
        Ok(())
    }
    fn finish(&mut self, reason:&str) {
        let input_error=self.mouse.as_mut().and_then(|mouse|mouse.release().err());
        self.mouse.take();
        self.motion.take();
        let actual = fs::read(&self.path).ok().and_then(|bytes|serde_json::from_slice::<Journal>(&bytes).ok());
        let mut errors = match actual {
            Some(mut actual) => {
                // Durable success boundary: even a guardian racing process exit must
                // preserve the script's final window state after this write.
                if reason == "completed" { actual.completed=true; }
                match event_window::save(&self.path,&actual) {
                    Ok(()) => {
                        let mut errors=vec![];
                        if let Err(e)=event_mouse::release_journal(&actual){errors.push(e)}
                        else {
                            actual.mouse_buttons=0;actual.input_tag=0;
                            if let Err(e)=event_mouse::clear_journal(&self.path){errors.push(e)}
                        }
                        errors.extend(restore(&actual));errors
                    },
                    Err(error) => vec![format!("completion_journal:{error}")]
                }
            },
            None => vec!["recovery_journal_unavailable".into()]
        };
        if let Some(error)=input_error {errors.push(error);}
        self.input.take();self.hint.take();
        if errors.is_empty(){let _=fs::remove_file(&self.path);}
        let _=fs::remove_file(self.path.with_extension("pulse"));
        emit(json!({"v":1,"event":"restored","reason":reason,"errors":errors}));
    }
}
fn guardian_limit_ms(journal:&Journal)->u64 { journal.duration_ms.unwrap_or(30_000).saturating_add(if journal.window_preparation {16_000} else {4_000}) }
fn guardian(path:PathBuf) {
    let Ok(bytes)=fs::read(&path) else { return; };
    let Ok(journal)=serde_json::from_slice::<Journal>(&bytes) else { return; };
    unsafe {
        let process=OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE,0,journal.parent);
        if process.is_null() { return; }
        if fs::write(path.with_extension("ready"), b"ready").is_err() { CloseHandle(process); return; }
        let start=Instant::now();
        loop {
            if !path.exists() { break; }
            let died=process.is_null() || WaitForSingleObject(process,100)==WAIT_OBJECT_0;
            let stale=journal.duration_ms.is_some() && match fs::metadata(path.with_extension("pulse")).and_then(|m|m.modified()) { Ok(at)=>at.elapsed().is_ok_and(|age|age>Duration::from_secs(3)),Err(_)=>start.elapsed()>Duration::from_secs(18) };
            if died || stale || start.elapsed()>Duration::from_millis(guardian_limit_ms(&journal)) {
                if !died { TerminateProcess(process,124); WaitForSingleObject(process,1000); }
                // The OS removes desktop input hooks when their owner thread exits.
                if let Ok(bytes)=fs::read(&path) { if let Ok(latest)=serde_json::from_slice::<Journal>(&bytes) { if restore(&latest).is_empty(){let _=fs::remove_file(&path);} } }
                break;
            }
        }
        let _=fs::remove_file(path.with_extension("pulse"));
        if !process.is_null() { CloseHandle(process); }
    }
}
fn active_desktop() -> bool {
    unsafe { let handle=OpenInputDesktop(0,0,DESKTOP_READOBJECTS); if handle.is_null() { return false; } let mut name=[0u16;128]; let mut needed=0; let ok=GetUserObjectInformationW(handle,UOI_NAME,name.as_mut_ptr().cast(),256,&mut needed); CloseDesktop(handle); ok!=0 && String::from_utf16_lossy(&name[..name.iter().position(|&c|c==0).unwrap_or(128)]).eq_ignore_ascii_case("default") }
}
fn main() {
    let args:Vec<_>=std::env::args_os().collect();
    if args.len()==4 && args[1]=="--extract-7z" {
        if let Err(error)=archive::extract_7z(PathBuf::from(&args[2]),PathBuf::from(&args[3])) { eprintln!("{error}"); std::process::exit(1); }
        return;
    }
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if args.len()==3 && args[1]=="--guardian" { guardian(PathBuf::from(&args[2])); return; }
    let mut ready=json!({"v":1,"event":"ready","pid":std::process::id(),"iconsAvailable":!icons().is_null()});
    let mut controller=0;
    let input:Box<dyn Read+Send>=if args.len()==5 && args[1]=="--pipe" {
        let name=args[2].to_string_lossy();let nonce=args[3].to_string_lossy();
        let expected_parent=args[4].to_string_lossy().parse::<u32>().unwrap_or(0);
        if !name.starts_with(r"\\.\pipe\too-desktop-") || nonce.len()!=64 || !nonce.bytes().all(|c|c.is_ascii_hexdigit()) || expected_parent==0 { return; }
        let Ok(pipe)=fs::OpenOptions::new().read(true).write(true).custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OVERLAPPED).open(name.as_ref()) else { return; };
        let mut actual_parent=0;
        if unsafe { windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId(pipe.as_raw_handle() as HANDLE,&mut actual_parent) }==0 || actual_parent!=expected_parent { return; }
        controller=expected_parent;
        let pipe=Pipe(Arc::new(pipe));let _=OUTPUT.set(Mutex::new(Box::new(pipe.clone())));
        ready["nonce"]=json!(nonce);Box::new(pipe)
    } else if args.len()==1 { Box::new(io::stdin()) } else { return; };
    let (tx,rx)=mpsc::sync_channel(128);
    let waiter=match event_clock::Waiter::new(){Ok(waiter)=>waiter,Err(error)=>{eprintln!("{error}");return}};
    let wake=waiter.wake.clone();
    thread::spawn(move || { for line in io::BufReader::new(input).lines() { match line { Ok(line) if line.len()<=524288 => { if tx.send(line).is_err() { break; } wake.notify(); }, _=>break } } drop(tx);wake.notify(); });
    emit(ready);
    let mut session:Option<Session>=None;
    let mut audio_monitor:Option<music_audio::Monitor>=None;
    loop {
        window_visual::pump();
        let mut message=rx.try_recv();
        if matches!(message,Err(mpsc::TryRecvError::Empty)) {
            let deadline=session.as_ref().filter(|s|s.motion.is_some() || s.mouse.is_some()).map(|s|s.next_frame);
            if let Err(error)=waiter.wait(deadline) {if let Some(mut s)=session.take(){s.finish(&error);}else{eprintln!("{error}");}break;}
            message=rx.try_recv();
        }
        let mut finish:Option<String>=None;
        match message {
            Ok(line) => {
                let Ok(msg)=serde_json::from_str::<Value>(&line) else { continue; };
                let id=msg["id"].as_str().unwrap_or("");
                if msg["v"]!=1 { reply(id,Err("invalid_version".into())); continue; }
                match msg["type"].as_str().unwrap_or("") {
                    "audio-start" => {let owner=msg["ownerPid"].as_u64().unwrap_or(0) as u32;if owner==0 || controller!=0&&owner!=controller{reply(id,Err("audio_owner_invalid".into()));}else{audio_monitor.take();audio_monitor=Some(music_audio::Monitor::start(owner));reply(id,Ok(json!({"started":true})));}},
                    "audio-stop" => {audio_monitor.take();reply(id,Ok(json!({"stopped":true})));},
                    "attach-wallpaper" => reply(id,attach_wallpaper(msg["hwnd"].as_u64().unwrap_or(0) as HWND,msg["ownerPid"].as_u64().unwrap_or(0) as u32,controller,msg["virtualDesktop"].as_bool().unwrap_or(false))),
                    "drag-interaction" => if let Err(error)=drag_interaction(id.to_string(),msg["hwnd"].as_u64().unwrap_or(0) as HWND,msg["ownerPid"].as_u64().unwrap_or(0) as u32,controller,&msg["ball"],msg["threshold"].as_i64().unwrap_or(4)) {reply(id,Err(error));},
                    "move-interaction" => reply(id,move_interaction(msg["hwnd"].as_u64().unwrap_or(0) as HWND,msg["ownerPid"].as_u64().unwrap_or(0) as u32,controller,&msg["rect"])),
                    "attach-interaction" => reply(id,attach_interaction(msg["hwnd"].as_u64().unwrap_or(0) as HWND,msg["ownerPid"].as_u64().unwrap_or(0) as u32,controller,&msg["rect"],msg["show"].as_bool().unwrap_or(false))),
                    "attach-desktop-loading" => reply(id,attach_desktop_loading(msg["hwnd"].as_u64().unwrap_or(0) as HWND,msg["ownerPid"].as_u64().unwrap_or(0) as u32,controller,&msg["rect"])),
                    "attach-desktop-visual" => reply(id,attach_desktop_loading(msg["hwnd"].as_u64().unwrap_or(0) as HWND,msg["ownerPid"].as_u64().unwrap_or(0) as u32,controller,&msg["rect"])),
                    "inspect-window" => reply(id,inspect_window(msg["hwnd"].as_u64().unwrap_or(0) as HWND)),
                    "desktop-layout" => reply(id,desktop_icons::capture()),
                    "probe" => reply(id,Ok(json!({"iconsAvailable":!icons().is_null(),"iconsVisible":unsafe { IsWindowVisible(icons())!=0 },"desktopActive":active_desktop(),"desktopLocked":session.as_ref().is_some_and(|s|s.input.is_some()),"wallpaperParent":window_class(wallpaper_host(false)),"virtualDesktop":unsafe{[GetSystemMetrics(SM_XVIRTUALSCREEN),GetSystemMetrics(SM_YVIRTUALSCREEN),GetSystemMetrics(SM_CXVIRTUALSCREEN),GetSystemMetrics(SM_CYVIRTUALSCREEN)]}}))),
                    "start" => {
                        if session.is_some() { reply(id,Err("busy".into())); continue; }
                        let result=serde_json::from_value::<Start>(msg["spec"].clone()).map_err(|e|e.to_string()).and_then(Session::start);
                        match result { Ok(s)=>{ session=Some(s); reply(id,Ok(json!({"started":true}))); }, Err(e)=>reply(id,Err(e)) }
                    },
                    "heartbeat" => if let Some(s)=&mut session { s.heartbeat=Instant::now(); if fs::write(s.path.with_extension("pulse"),b"1").is_err(){finish=Some("guardian_pulse_failed".into());} },
                    "progress" => if let Some(s)=&mut session { if let Err(e)=s.tick(msg["currentMs"].as_u64().unwrap_or(u64::MAX)) { finish=Some(e); } else if s.current_ms>=s.duration { finish=Some("completed".into()); } },
                    "cancel" => { if session.is_none() { emit(json!({"v":1,"event":"restored","reason":"cancelled","errors":[]})); } else { finish=Some("cancelled".into()); } reply(id,Ok(json!({}))); },
                    _=>reply(id,Err("unknown_command".into()))
                }
            },
            Err(mpsc::TryRecvError::Disconnected)=>{ if let Some(mut s)=session.take() { s.finish("parent_lost"); } break; },
            Err(mpsc::TryRecvError::Empty)=>{}
        }
        if let Some(s)=&session {
            if s.input.is_some() && input::CANCEL.load(std::sync::atomic::Ordering::Relaxed) { finish=Some("cancelled".into()); }
            else if s.start.elapsed()>Duration::from_millis(s.duration.saturating_add(1000)) { finish=Some("timeout".into()); }
            else if s.heartbeat.elapsed()>Duration::from_millis(1500) { finish=Some("heartbeat_lost".into()); }
            else if s.media_tick.elapsed()>Duration::from_millis(1800) { finish=Some("media_stalled".into()); }
            else if !active_desktop() { finish=Some("desktop_switched".into()); }
            else if s.journal.icons!=0 && (!window_identity_valid(s.journal.icons,s.journal.icons_pid) || icons() as usize!=s.journal.icons) { finish=Some("desktop_restarted".into()); }
        }
        if finish.is_none() {if let Some(s)=&mut session {if let Err(error)=s.animate(Instant::now()) {finish=Some(error);}}}
        if let Some(reason)=finish { if let Some(mut s)=session.take() { s.finish(&reason); } }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn loading_physical_bounds_tolerate_fractional_dpi_but_reject_outside_desktop() {
        let desktop=super::RECT{left:0,top:0,right:2560,bottom:1600};
        let r=super::loading_rect(0,0,2561,1602,desktop).unwrap();
        assert_eq!((r.left,r.top,r.right,r.bottom),(0,0,2560,1600));
        assert!(super::loading_rect(0,0,2569,1600,desktop).is_err());
        assert!(super::loading_rect(0,0,0,1600,desktop).is_err());
        let r=super::loading_rect(-1921,0,1921,1080,super::RECT{left:-1920,top:0,right:2560,bottom:1600}).unwrap();
        assert_eq!((r.left,r.right),(-1920,0));
        assert!(super::loading_rect(-2000,0,100,100,desktop).is_err());
    }
    #[test]fn guardian_deadline_tracks_duration_with_legacy_recovery(){
        let mut j:super::Journal=serde_json::from_value(serde_json::json!({"parent":1,"icons":0,"icons_pid":0,"icons_visible":false,"windows":[],"foreground":0,"foreground_pid":0})).unwrap();
        assert_eq!(super::guardian_limit_ms(&j),34_000);j.window_preparation=true;assert_eq!(super::guardian_limit_ms(&j),46_000);j.duration_ms=Some(7_200_000);assert_eq!(super::guardian_limit_ms(&j),7_216_000);
    }
    use super::*;
    #[test]
    fn guardian_launch_failure_does_not_leave_an_active_journal() {
        let path=std::env::temp_dir().join(format!("too-desktop-guard-test-{}.json",std::process::id()));
        fs::write(&path,b"{}").unwrap();
        assert!(start_guardian(&path,&path.with_extension("missing-exe")).is_err());
        assert!(!path.exists());
    }
    #[test]
    fn restores_only_valid_saved_windows_and_is_repeatable() {
        unsafe {
            // A test-owned off-screen tool window; no user's windows are minimized.
            let hwnd=CreateWindowExW(WS_EX_TOOLWINDOW,wide("STATIC").as_ptr(),wide("too desktop restore fixture").as_ptr(),WS_OVERLAPPEDWINDOW | WS_VISIBLE,-20000,-20000,320,180,null_mut(),null_mut(),null_mut(),std::ptr::null());
            assert!(!hwnd.is_null());
            assert!(window_identity_valid(hwnd as usize,pid(hwnd)));
            assert!(!window_identity_valid(hwnd as usize,u32::MAX));
            let mut original:WINDOWPLACEMENT=zeroed();original.length=size_of::<WINDOWPLACEMENT>() as u32;
            assert_ne!(GetWindowPlacement(hwnd,&mut original),0);
            let saved=SavedWindow { hwnd:hwnd as usize,pid:pid(hwnd),flags:original.flags,show:original.showCmd,min:[original.ptMinPosition.x,original.ptMinPosition.y],max:[original.ptMaxPosition.x,original.ptMaxPosition.y],rect:[original.rcNormalPosition.left,original.rcNormalPosition.top,original.rcNormalPosition.right,original.rcNormalPosition.bottom] };
            ShowWindow(hwnd,SW_MINIMIZE);assert_ne!(IsIconic(hwnd),0);
            let mut vanished=saved.clone();vanished.hwnd=0;
            let mut journal=Journal { duration_ms:None, mouse_buttons:0,input_tag:0,completed:true, owned_window:None,launch_folder:None,launch_before:vec![],window_preparation:false,parent:std::process::id(),icons:0,icons_pid:0,icons_visible:false,windows:vec![vanished,saved],foreground:0,foreground_pid:0};
            // Successful completion is replayable by the guardian without restoring
            // the original windows. Cancellation still restores the captured state.
            let marker="TooDesktop-success-fixture".to_string();
            SetPropW(hwnd,wide(&marker).as_ptr(),1usize as HANDLE);
            journal.owned_window=Some(event_window::OwnedWindow{hwnd:hwnd as usize,pid:pid(hwnd),marker:marker.clone()});
            assert!(restore(&journal).is_empty());
            assert_ne!(IsWindow(hwnd),0); assert_ne!(IsIconic(hwnd),0);
            assert!(GetPropW(hwnd,wide(&marker).as_ptr()).is_null());
            assert!(restore(&journal).is_empty()); assert_ne!(IsIconic(hwnd),0);
            journal.completed=false; journal.owned_window=None;
            assert!(restore(&journal).is_empty());
            assert_eq!(IsIconic(hwnd),0);
            let mut actual:WINDOWPLACEMENT=zeroed();actual.length=size_of::<WINDOWPLACEMENT>() as u32;GetWindowPlacement(hwnd,&mut actual);
            assert_eq!(actual.showCmd,original.showCmd);
            assert_eq!(actual.rcNormalPosition.left,original.rcNormalPosition.left);
            assert_eq!(actual.rcNormalPosition.right,original.rcNormalPosition.right);
            assert!(restore(&journal).is_empty());
            DestroyWindow(hwnd);
            assert!(!window_identity_valid(hwnd as usize,std::process::id()));
        }
    }
}
