//! Exclusive mouse ownership during bounded performances. No global BlockInput.
use std::{ptr::null_mut, sync::{Arc, atomic::{AtomicBool, AtomicUsize, Ordering}, mpsc}, thread, time::Duration};
use windows_sys::Win32::{Foundation::*, UI::{WindowsAndMessaging::*, Input::KeyboardAndMouse::*}};

pub static CANCEL: AtomicBool = AtomicBool::new(false);
static EXCLUSIVE: AtomicBool = AtomicBool::new(false);
static TAG: AtomicUsize = AtomicUsize::new(0);
static LIVE: AtomicBool = AtomicBool::new(false);
static DELIVERED: AtomicUsize = AtomicUsize::new(0);
static REJECTED: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)] static OBSERVE_ONLY: AtomicBool = AtomicBool::new(false);
#[cfg(test)] static TEST_TARGET: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)] static TEST_DESKTOP_FILTER: AtomicBool = AtomicBool::new(false);
pub struct Delivery { delivered:usize, rejected:usize }
pub fn delivery_checkpoint(tag:usize)->Option<Delivery> {
    (tag!=0 && LIVE.load(Ordering::Acquire) && TAG.load(Ordering::Relaxed)==tag)
        .then(||Delivery{delivered:DELIVERED.load(Ordering::Acquire),rejected:REJECTED.load(Ordering::Acquire)})
}
pub fn wait_delivery(before:Delivery,count:usize)->Result<(),String> {
    let deadline=std::time::Instant::now()+Duration::from_millis(100);
    loop {
        let delivered=DELIVERED.load(Ordering::Acquire).saturating_sub(before.delivered);
        if REJECTED.load(Ordering::Acquire)!=before.rejected {return Err("鼠标指令被输入拦截器阻止，演出已停止 (mouse_delivery_rejected)".into())}
        if delivered>=count {return Ok(())}
        if !LIVE.load(Ordering::Acquire) || std::time::Instant::now()>=deadline {return Err(format!("未确认鼠标指令送达，演出已停止 (mouse_delivery_timeout: received={delivered}, expected={count})"))}
        thread::sleep(Duration::from_millis(1));
    }
}
pub fn filter_mouse(exclusive:bool, tag:usize, injected:bool, extra:usize, moving:bool, desktop:bool)->bool {
    if exclusive { !(tag != 0 && injected && extra == tag) } else { !moving && desktop }
}
pub fn desktop_target(hwnd: HWND) -> bool {
    if hwnd.is_null() { return false; }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    matches!(crate::window_class(root).as_str(), "WorkerW" | "Progman")
}
unsafe extern "system" fn mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 {
            let event = &*(data as *const MSLLHOOKSTRUCT);
            #[cfg(test)] tests::observe(event);
            let exclusive=EXCLUSIVE.load(Ordering::Relaxed);
            let tag=TAG.load(Ordering::Relaxed);
            let injected=event.flags & LLMHF_INJECTED != 0;
            // Recognize truncated packets for diagnostics too, but never use
            // that relaxed comparison to grant input ownership.
            let ours=tag!=0 && injected && event.dwExtraInfo as u32==tag as u32;
            let blocked=filter_mouse(exclusive,tag,injected,event.dwExtraInfo,message as u32==WM_MOUSEMOVE,!exclusive && desktop_target(WindowFromPoint(event.pt)));
            #[cfg(test)] let blocked=if OBSERVE_ONLY.load(Ordering::Relaxed) {ours && TEST_DESKTOP_FILTER.load(Ordering::Relaxed) && blocked} else {blocked};
            // Never let a test's injected press land outside its owned window
            // if the user moves their still-free pointer during verification.
            #[cfg(test)] let blocked=blocked || (OBSERVE_ONLY.load(Ordering::Relaxed) && ours
                && ![WM_LBUTTONUP,WM_RBUTTONUP].contains(&(message as u32))
                && WindowFromPoint(event.pt) as usize!=TEST_TARGET.load(Ordering::Relaxed));
            let result=if blocked {1} else {CallNextHookEx(null_mut(),code,message,data)};
            if ours {if result==0 {DELIVERED.fetch_add(1,Ordering::Release);} else {REJECTED.fetch_add(1,Ordering::Release);}}
            return result;
        }
        CallNextHookEx(null_mut(), code, message, data)
    }
}
unsafe extern "system" fn keyboard(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    unsafe {
        #[cfg(test)] if OBSERVE_ONLY.load(Ordering::Relaxed) {return CallNextHookEx(null_mut(),code,message,data)}
        if code >= 0 {
            let event = &*(data as *const KBDLLHOOKSTRUCT);
            if event.vkCode == VK_ESCAPE as u32 && GetAsyncKeyState(VK_CONTROL as i32) < 0 && GetAsyncKeyState(VK_MENU as i32) < 0 {
                CANCEL.store(true, Ordering::Relaxed);
                return 1;
            }
            let key = event.vkCode as u16;
            let navigation = [VK_LWIN, VK_RWIN, VK_CONTROL, VK_LCONTROL, VK_RCONTROL, VK_MENU, VK_LMENU, VK_RMENU, VK_SHIFT, VK_LSHIFT, VK_RSHIFT].contains(&key)
                || GetAsyncKeyState(VK_LWIN as i32) < 0 || GetAsyncKeyState(VK_RWIN as i32) < 0
                || (key == VK_TAB && GetAsyncKeyState(VK_MENU as i32) < 0);
            if !navigation && desktop_target(GetForegroundWindow()) { return 1; }
        }
        CallNextHookEx(null_mut(), code, message, data)
    }
}
pub struct Guard { stop: Arc<AtomicBool>, thread: Option<thread::JoinHandle<()>> }
impl Guard {
    pub fn start(exclusive:bool, tag:usize) -> Result<Self, String> {
        #[cfg(test)] OBSERVE_ONLY.store(false,Ordering::Relaxed);
        Self::install(exclusive,tag)
    }
    #[cfg(test)] fn test_scope(tag:usize,target:HWND,desktop_filter:bool)->Result<Self,String> {
        // Tests exercise real delivery to owned windows; physical user input
        // and all keyboard input remain completely unfiltered.
        OBSERVE_ONLY.store(true,Ordering::Relaxed);
        TEST_TARGET.store(target as usize,Ordering::Relaxed);
        TEST_DESKTOP_FILTER.store(desktop_filter,Ordering::Relaxed);
        Self::install(false,tag)
    }
    fn install(exclusive:bool,tag:usize)->Result<Self,String> {
        if exclusive && unsafe { [VK_LBUTTON,VK_RBUTTON,VK_MBUTTON,VK_XBUTTON1,VK_XBUTTON2,VK_CONTROL,VK_MENU,VK_SHIFT].iter().any(|key|GetAsyncKeyState(*key as i32)<0) } {return Err("请松开鼠标按键及 Ctrl / Alt / Shift 后再开始演出".into())}
        EXCLUSIVE.store(exclusive,Ordering::Relaxed);TAG.store(tag,Ordering::Relaxed);
        DELIVERED.store(0,Ordering::Relaxed);REJECTED.store(0,Ordering::Relaxed);
        CANCEL.store(false, Ordering::Relaxed);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        let worker = thread::spawn(move || unsafe {
            let mouse_hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), null_mut(), 0);
            let key_hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), null_mut(), 0);
            let ok = !mouse_hook.is_null() && !key_hook.is_null();
            LIVE.store(ok,Ordering::Release);
            let _ = tx.send(ok);
            let mut msg: MSG = std::mem::zeroed();
            while ok && !flag.load(Ordering::Relaxed) {
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 { TranslateMessage(&msg); DispatchMessageW(&msg); }
                thread::sleep(Duration::from_millis(2));
            }
            if !mouse_hook.is_null() { UnhookWindowsHookEx(mouse_hook); }
            if !key_hook.is_null() { UnhookWindowsHookEx(key_hook); }
            LIVE.store(false,Ordering::Release);
        });
        let mut guard = Self { stop, thread: Some(worker) };
        if rx.recv_timeout(Duration::from_secs(2)) != Ok(true) { guard.close(); return Err("desktop_input_unavailable".into()); }
        Ok(guard)
    }
    fn close(&mut self) { self.stop.store(true, Ordering::Relaxed); if let Some(worker) = self.thread.take() { let _ = worker.join(); } }
}
impl Drop for Guard { fn drop(&mut self) { self.close(); } }

#[cfg(test)]
mod tests {
    use super::*;
    use std::{mem::{size_of, zeroed}, sync::atomic::AtomicUsize, time::Instant};
    static CLICKS: AtomicUsize = AtomicUsize::new(0);
    static MOVES: AtomicUsize = AtomicUsize::new(0);
    static EDGES: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());
    static PROBE_TAG: AtomicUsize = AtomicUsize::new(0);
    static OBSERVED_TAG: AtomicUsize = AtomicUsize::new(0);
    static OBSERVED_FLAGS: AtomicUsize = AtomicUsize::new(0);
    static OBSERVED_POSITION: std::sync::Mutex<(i32,i32)> = std::sync::Mutex::new((0,0));
    pub(super) fn observe(event:&MSLLHOOKSTRUCT) {
        let expected=PROBE_TAG.load(Ordering::Relaxed);
        if expected!=0 && event.dwExtraInfo as u32==expected as u32 {
            OBSERVED_TAG.store(event.dwExtraInfo,Ordering::Relaxed);
            OBSERVED_FLAGS.store(event.flags as usize,Ordering::Relaxed);
            *OBSERVED_POSITION.lock().unwrap()=(event.pt.x,event.pt.y);
        }
    }
    unsafe extern "system" fn fixture_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg == WM_LBUTTONDOWN { CLICKS.fetch_add(1, Ordering::Relaxed); }
        if msg == WM_MOUSEMOVE { MOVES.fetch_add(1, Ordering::Relaxed); }
        if [WM_LBUTTONDOWN,WM_LBUTTONUP,WM_RBUTTONDOWN,WM_RBUTTONUP].contains(&msg) {EDGES.lock().unwrap().push(msg);}
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }
    unsafe fn pump() {
        let end = Instant::now() + Duration::from_millis(50);
        unsafe { let mut msg: MSG = zeroed(); while Instant::now() < end { while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 { TranslateMessage(&msg); DispatchMessageW(&msg); } thread::sleep(Duration::from_millis(2)); } }
    }
    #[test]
    fn real_hooks_allow_pointer_motion_and_app_clicks_but_filter_desktop_clicks() {
        // Mouse events target only small test-owned windows. No clicks are sent
        // to real files, Explorer or the user's app windows.
        struct Cleanup { windows: Vec<HWND>, cursor: POINT, foreground: HWND }
        impl Drop for Cleanup { fn drop(&mut self) { unsafe { for w in &self.windows { DestroyWindow(*w); } SetCursorPos(self.cursor.x, self.cursor.y); SetForegroundWindow(self.foreground); } } }
        unsafe {
            let mut point: POINT = zeroed(); GetCursorPos(&mut point);
            let mut cleanup = Cleanup { windows: vec![], cursor: point, foreground: GetForegroundWindow() };
            for (class, desktop) in [("TooDesktopInputFixture", false), ("WorkerW", true)] {
                let class_name = crate::wide(class);
                let wc = WNDCLASSW { lpfnWndProc: Some(fixture_proc), lpszClassName: class_name.as_ptr(), ..Default::default() };
                assert_ne!(RegisterClassW(&wc), 0);
                let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class_name.as_ptr(), crate::wide("too desktop input verification").as_ptr(), WS_POPUP | WS_VISIBLE, 160, 180, 180, 100, null_mut(), null_mut(), null_mut(), std::ptr::null());
                assert!(!hwnd.is_null()); cleanup.windows.push(hwnd);
                SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                assert_eq!(desktop_target(hwnd), desktop);
                SetCursorPos(200, 220); pump();
                assert_eq!(WindowFromPoint(POINT { x: 200, y: 220 }), hwnd);
                let tag=crate::event_mouse::marker();
                let guard=Guard::test_scope(tag,hwnd,true).expect("desktop hooks must install without elevation");
                let before_moves = MOVES.load(Ordering::Relaxed); let before_clicks = CLICKS.load(Ordering::Relaxed);
                let events = [
                    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: (220 - GetSystemMetrics(SM_XVIRTUALSCREEN)) * 65536 / GetSystemMetrics(SM_CXVIRTUALSCREEN), dy: (230 - GetSystemMetrics(SM_YVIRTUALSCREEN)) * 65536 / GetSystemMetrics(SM_CYVIRTUALSCREEN), dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, dwExtraInfo:tag, ..Default::default() } } },
                    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: MOUSEEVENTF_LEFTDOWN,dwExtraInfo:tag, ..Default::default() } } },
                    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: MOUSEEVENTF_LEFTUP,dwExtraInfo:tag, ..Default::default() } } }
                ];
                assert_eq!(SendInput(events.len() as u32, events.as_ptr(), size_of::<INPUT>() as i32), events.len() as u32); pump();
                let mut actual: POINT = zeroed(); GetCursorPos(&mut actual);
                assert!(actual.x != 200 || actual.y != 220, "mouse must remain movable: desktop={desktop}, position=({},{}), moves={}, clicks={}",actual.x,actual.y,MOVES.load(Ordering::Relaxed)-before_moves,CLICKS.load(Ordering::Relaxed)-before_clicks);
                assert!(MOVES.load(Ordering::Relaxed) > before_moves);
                assert_eq!(CLICKS.load(Ordering::Relaxed) - before_clicks, if desktop { 0 } else { 1 });
                if !desktop {
                    // Observe the production-sized session discriminator through
                    // the real Windows hook, without enabling exclusive input.
                    PROBE_TAG.store(tag,Ordering::Relaxed);
                    let tagged=INPUT{r#type:INPUT_MOUSE,Anonymous:INPUT_0{mi:MOUSEINPUT{dwFlags:MOUSEEVENTF_MOVE,dx:1,dwExtraInfo:tag,..Default::default()}}};
                    assert_eq!(SendInput(1,&tagged,size_of::<INPUT>() as i32),1);pump();
                    let observed=OBSERVED_TAG.load(Ordering::Relaxed);
                    assert!(!filter_mouse(true,tag,OBSERVED_FLAGS.load(Ordering::Relaxed) as u32 & LLMHF_INJECTED!=0,observed,true,false),"Windows round trip must pass production filter: sent={tag:#x}, received={observed:#x}");
                    PROBE_TAG.store(0,Ordering::Relaxed);
                    // Exercise the same release primitive used by normal cleanup
                    // and the crash guardian, targeting only this owned fixture.
                    struct Release(usize);
                    impl Drop for Release {fn drop(&mut self){let _=crate::event_mouse::release(3,self.0);}}
                    let release=Release(tag);
                    let down=INPUT{r#type:INPUT_MOUSE,Anonymous:INPUT_0{mi:MOUSEINPUT{dwFlags:MOUSEEVENTF_LEFTDOWN|MOUSEEVENTF_RIGHTDOWN,dwExtraInfo:tag,..Default::default()}}};
                    assert_eq!(SendInput(1,&down,size_of::<INPUT>() as i32),1);pump();
                    assert!(GetAsyncKeyState(VK_LBUTTON as i32)<0 && GetAsyncKeyState(VK_RBUTTON as i32)<0);
                    drop(release);pump();
                    assert!(GetAsyncKeyState(VK_LBUTTON as i32)>=0 && GetAsyncKeyState(VK_RBUTTON as i32)>=0);
                }
                ShowWindow(hwnd, SW_HIDE);
                drop(guard);
            }
            let tag=crate::event_mouse::marker();
            let hwnd=cleanup.windows[1];
            // A small owned WorkerW-shaped fixture lets the real driver retain
            // its desktop-target validation without clicking the user's Shell.
            let x=GetSystemMetrics(SM_CXSCREEN)-240;
            let y=GetSystemMetrics(SM_CYSCREEN)/2;
            SetWindowPos(hwnd,HWND_TOPMOST,x,y,180,100,SWP_NOACTIVATE|SWP_SHOWWINDOW);
            SetCursorPos(x+20,y+20);pump();
            let guard=Guard::test_scope(tag,hwnd,true).unwrap();
            let rejected=crate::event_mouse::release(1,tag).unwrap_err();
            assert!(rejected.contains("mouse_delivery_rejected"),"{rejected}");
            let timeout=wait_delivery(delivery_checkpoint(tag).unwrap(),1).unwrap_err();
            assert!(timeout.contains("mouse_delivery_timeout"),"{timeout}");
            drop(guard);
            let guard=Guard::test_scope(tag,hwnd,false).unwrap();
            PROBE_TAG.store(tag,Ordering::Relaxed);
            let (start_x,start_y)=(10..100).step_by(20).flat_map(|dx|(10..60).step_by(20).map(move|dy|(x+dx,y+dy)))
                .find(|(x,y)|crate::desktop_icons::blank_at(*x,*y).unwrap()).expect("fixture needs one verified blank origin");
            let end_x=start_x+40;let end_y=start_y+20;
            let normalized=|ms,px,py,buttons|crate::event_mouse::Point{ms,
                x:(px-GetSystemMetrics(SM_XVIRTUALSCREEN)) as f64/(GetSystemMetrics(SM_CXVIRTUALSCREEN)-1) as f64,
                y:(py-GetSystemMetrics(SM_YVIRTUALSCREEN)) as f64/(GetSystemMetrics(SM_CYVIRTUALSCREEN)-1) as f64,buttons};
            let points=vec![normalized(0,start_x,start_y,0),normalized(100,start_x,start_y,1),normalized(120,start_x,start_y,3),normalized(300,end_x,end_y,3),normalized(320,end_x,end_y,2),normalized(340,end_x,end_y,0),normalized(400,end_x,end_y,0)];
            let action:crate::Action=serde_json::from_value(serde_json::json!({"id":"fixture-gesture","kind":"mouse-sequence","atMs":0,"durationMs":400,"points":points})).unwrap();
            let path=std::env::temp_dir().join(format!("too-desktop-mouse-fixture-{}.json",std::process::id()));
            struct JournalFile(std::path::PathBuf);
            impl Drop for JournalFile {fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}
            let _journal_file=JournalFile(path.clone());
            std::fs::write(&path,serde_json::to_vec(&serde_json::json!({"parent":std::process::id(),"icons":0,"icons_pid":0,"icons_visible":false,"windows":[],"foreground":0,"foreground_pid":0})).unwrap()).unwrap();
            let mut driver=crate::event_mouse::Driver::new(&action,tag);
            EDGES.lock().unwrap().clear();
            let started=Instant::now();
            for (time,held) in [(0,0),(100,1),(120,3),(220,3),(300,3),(320,2),(340,0),(400,0)] {
                assert_eq!(driver.confirm(time,&path).unwrap(),time>=400);pump();
                assert_eq!(GetAsyncKeyState(VK_LBUTTON as i32)<0,held&1!=0);
                assert_eq!(GetAsyncKeyState(VK_RBUTTON as i32)<0,held&2!=0);
                let journal:crate::Journal=serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                assert_eq!(journal.mouse_buttons,held);
                if time==220 {let (px,_) = *OBSERVED_POSITION.lock().unwrap();assert!(px>start_x && px<end_x,"injected drag must interpolate: x={px}, start={start_x}, end={end_x}");}
            }
            assert_eq!(*OBSERVED_POSITION.lock().unwrap(),(end_x,end_y));
            assert_eq!(*EDGES.lock().unwrap(),vec![WM_LBUTTONDOWN,WM_RBUTTONDOWN,WM_LBUTTONUP,WM_RBUTTONUP]);
            eprintln!("real driver: tagged movement, left/right chord, drag, button journal and delivery verified in {}ms",started.elapsed().as_millis());
            drop(driver);
            // Driver Drop must release a partially played gesture too.
            let mut interrupted=crate::event_mouse::Driver::new(&action,tag);
            interrupted.confirm(120,&path).unwrap();pump();
            assert!(GetAsyncKeyState(VK_LBUTTON as i32)<0 && GetAsyncKeyState(VK_RBUTTON as i32)<0);
            drop(interrupted);pump();
            assert!(GetAsyncKeyState(VK_LBUTTON as i32)>=0 && GetAsyncKeyState(VK_RBUTTON as i32)>=0);
            drop(guard);
        }
    }
    #[test]
    fn application_windows_are_not_desktop_targets() {
        unsafe {
            let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, crate::wide("STATIC").as_ptr(), crate::wide("input fixture").as_ptr(), WS_OVERLAPPEDWINDOW, -20000, -20000, 200, 100, null_mut(), null_mut(), null_mut(), std::ptr::null());
            assert!(!hwnd.is_null()); assert!(!desktop_target(hwnd)); assert!(!desktop_target(null_mut()));
            DestroyWindow(hwnd);
        }
    }
}
