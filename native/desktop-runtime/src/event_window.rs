use super::*;
use windows::{core::Interface, Win32::{System::{Com::*, Variant::VARIANT}, UI::Shell::{IShellWindows, IWebBrowser2, IShellFolderViewDual, Folder2, ShellWindows}}};

#[derive(Serialize, Deserialize, Clone)]
pub struct OwnedWindow { pub hwnd: usize, pub pid: u32, pub marker: String }
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Bounds { pub x:f64, pub y:f64, pub width:f64, pub height:f64 }
impl Bounds {
    pub fn valid(&self)->bool { [self.x,self.y,self.width,self.height].iter().all(|v|v.is_finite()) && self.x>=0. && self.y>=0. && self.width>=0.2 && self.height>=0.2 && self.x+self.width<=1.000001 && self.y+self.height<=1.000001 }
    pub fn pixels(&self)->[i32;4] { unsafe {
        use windows_sys::Win32::Graphics::Gdi::*;
        let mut info:MONITORINFO=zeroed();info.cbSize=size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromPoint(POINT{x:0,y:0},MONITOR_DEFAULTTOPRIMARY),&mut info);
        let r=info.rcWork;let w=(r.right-r.left) as f64;let h=(r.bottom-r.top) as f64;
        [r.left+(self.x*w).round() as i32,r.top+(self.y*h).round() as i32,(self.width*w).round() as i32,(self.height*h).round() as i32]
    } }
}
struct Com;
impl Drop for Com { fn drop(&mut self){unsafe{CoUninitialize()}} }
unsafe extern "system" fn collect_handles(hwnd:HWND,data:LPARAM)->i32 { unsafe {(&mut *(data as *mut Vec<usize>)).push(hwnd as usize);} 1 }
fn browsers()->Result<Vec<IWebBrowser2>,String> { unsafe {
    let shell:IShellWindows=CoCreateInstance(&ShellWindows,None,CLSCTX_ALL).map_err(|e|e.to_string())?;
    Ok((0..shell.Count().map_err(|e|e.to_string())?).filter_map(|i|shell.Item(&VARIANT::from(i)).ok()?.cast::<IWebBrowser2>().ok()).collect())
} }
pub fn valid(window:&OwnedWindow)->bool { window_identity_valid(window.hwnd,window.pid) && unsafe {GetPropW(window.hwnd as HWND,wide(&window.marker).as_ptr()) as usize == 1} }
// A successful script hands the surviving window back to Windows.
// Only remove our identity property; never show, hide, move or activate it.
pub fn release(window:&OwnedWindow)->Result<(),String> { if valid(window) { window_visual::recover(window)?; unsafe {RemovePropW(window.hwnd as HWND,wide(&window.marker).as_ptr());} } Ok(()) }
pub fn close(window:&OwnedWindow)->Result<(),String> {
    if !valid(window) {return Ok(())}
    window_visual::recover(window)?;
    unsafe { if PostMessageW(window.hwnd as HWND,WM_CLOSE,0,0)==0 {return Err("event_window_close_failed".into())} }
    for _ in 0..20 {if !valid(window){return Ok(())} thread::sleep(Duration::from_millis(50));}
    Err("event_window_close_unconfirmed".into())
}
pub fn prepare(path:&PathBuf)->Result<OwnedWindow,String> {
    unsafe{CoInitializeEx(None,COINIT_APARTMENTTHREADED).ok().map_err(|e|e.to_string())?;}
    let _com=Com;
    let mut before=vec![];unsafe{EnumWindows(Some(collect_handles),&mut before as *mut Vec<usize> as isize);}
    let marker=format!("TooDesktop-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
    let folder=std::env::temp_dir().join(&marker);fs::create_dir(&folder).map_err(|e|e.to_string())?;
    let mut journal:Journal=serde_json::from_slice(&fs::read(path).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    journal.launch_folder=Some(folder.to_string_lossy().into_owned());journal.launch_before=before.clone();save(path,&journal)?;
    let explorer=PathBuf::from(std::env::var_os("WINDIR").ok_or("windows_directory_unavailable")?).join("explorer.exe");
    Command::new(explorer).arg("/n,").arg(&folder).creation_flags(CREATE_NO_WINDOW).spawn().map_err(|e|e.to_string())?;
    for _ in 0..80 {
        for browser in browsers()? { unsafe {
            let Ok(handle)=browser.HWND() else{continue};let hwnd=handle.0 as usize;
            let url=browser.LocationURL().map(|u|u.to_string()).unwrap_or_default();
            if before.contains(&hwnd) || !url.ends_with(&marker) || window_class(hwnd as HWND)!="CabinetWClass" {continue}
            let owned=OwnedWindow{hwnd,pid:pid(hwnd as HWND),marker:marker.clone()};
            if SetPropW(hwnd as HWND,wide(&marker).as_ptr(),1usize as HANDLE)==0 {return Err("event_window_identity_failed".into())}
            journal.owned_window=Some(owned.clone());save(path,&journal)?;
            ShowWindowAsync(hwnd as HWND,SW_HIDE);
            let empty=VARIANT::default();
            browser.Navigate2(&VARIANT::from("shell:MyComputerFolder"),Some(&empty),Some(&empty),Some(&empty),Some(&empty)).map_err(|e|format!("event_window_navigate:{e}"))?;
            for _ in 0..20 {
                ShowWindowAsync(hwnd as HWND,SW_HIDE);
                let location=browser.Document().and_then(|d|d.cast::<IShellFolderViewDual>()).and_then(|d|d.Folder()).and_then(|f|f.cast::<Folder2>()).and_then(|f|f.Self_()).and_then(|f|f.Path());
                if location.is_ok_and(|p|p.to_string().eq_ignore_ascii_case("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}")){return Ok(owned)}
                thread::sleep(Duration::from_millis(100));
            }
            return Err("event_window_navigation_unconfirmed".into())
        } }
        thread::sleep(Duration::from_millis(100));
    }
    Err("event_window_open_timeout".into())
}
pub fn save(path:&PathBuf,journal:&Journal)->Result<(),String>{let tmp=path.with_extension("pending");fs::write(&tmp,serde_json::to_vec(journal).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;fs::rename(tmp,path).map_err(|e|e.to_string())}
pub fn cleanup_launch(journal:&Journal) {
    let Some(folder)=&journal.launch_folder else{return}; let path=PathBuf::from(folder);
    if path.parent()!=Some(std::env::temp_dir().as_path()) || !path.file_name().unwrap_or_default().to_string_lossy().starts_with("TooDesktop-"){return}
    if journal.owned_window.is_none() { unsafe {
        if CoInitializeEx(None,COINIT_APARTMENTTHREADED).is_ok(){
            let _com=Com;
            for _ in 0..80 {
                let mut found=false;
                if let Ok(items)=browsers(){for browser in items{
                    let hwnd=browser.HWND().map(|h|h.0 as usize).unwrap_or(0);
                    let marker=path.file_name().unwrap_or_default().to_string_lossy();
                    if hwnd!=0 && !journal.launch_before.contains(&hwnd) && browser.LocationURL().is_ok_and(|u|u.to_string().ends_with(marker.as_ref())){let _=browser.Quit();found=true;}
                }}
                if found{break}
                // Explorer may register after its requesting process has already exited.
                thread::sleep(Duration::from_millis(100));
            }
        }
    } }
    // Empty staging directory only; never recursively delete Shell contents.
    let _=fs::remove_dir(path);
}
pub struct Motion { pub at:u64,pub duration:u64,pub from:[i32;4],pub to:[i32;4],pub smooth:bool, last_time:f64, last_rect:Option<[i32;4]>, visual:Option<window_visual::Visual> }
impl Motion {
    pub fn new(at:u64,duration:u64,from:[i32;4],to:[i32;4],smooth:bool)->Self {
        Self { at,duration,from,to,smooth,last_time:at as f64,last_rect:None,visual:None }
    }
    pub fn begin(&mut self,window:&OwnedWindow)->Result<(),String> {
        if self.from[2..]!=self.to[2..] {self.visual=Some(window_visual::Visual::new(window,self.from)?);}
        Ok(())
    }
    pub fn finish_visual(&mut self)->Result<(),String> {
        if let Some(visual)=self.visual.take(){visual.finish(self.last_rect.unwrap_or(self.from))?;}
        Ok(())
    }
    fn sample(&mut self,time:f64)->[i32;4] {
        // IPC jitter must never pull a window backwards within the same motion.
        self.last_time=time.max(self.last_time).min((self.at+self.duration) as f64);
        let mut t=((self.last_time-self.at as f64)/self.duration as f64).clamp(0.,1.);
        if self.smooth { t=t*t*(3.-2.*t); }
        std::array::from_fn(|i|(self.from[i] as f64+(self.to[i]-self.from[i]) as f64*t).round() as i32)
    }
}
pub fn rect(window:&OwnedWindow)->Result<[i32;4],String>{unsafe{let mut r:RECT=zeroed();if !valid(window)||GetWindowRect(window.hwnd as HWND,&mut r)==0{return Err("event_window_unavailable".into())}Ok([r.left,r.top,r.right-r.left,r.bottom-r.top])}}
pub fn target_bounds(window:&OwnedWindow,bounds:&Bounds)->Result<[i32;4],String>{unsafe {
    if !valid(window){return Err("event_window_unavailable".into())}
    let mut limits:MINMAXINFO=zeroed();
    limits.ptMinTrackSize=POINT{x:GetSystemMetrics(SM_CXMINTRACK),y:GetSystemMetrics(SM_CYMINTRACK)};
    limits.ptMaxTrackSize=POINT{x:GetSystemMetrics(SM_CXMAXTRACK),y:GetSystemMetrics(SM_CYMAXTRACK)};
    let mut result=0;
    if SendMessageTimeoutW(window.hwnd as HWND,WM_GETMINMAXINFO,0,&mut limits as *mut MINMAXINFO as isize,SMTO_ABORTIFHUNG|SMTO_BLOCK,500,&mut result)==0{return Err("event_window_size_limits_unavailable".into())}
    let mut r=bounds.pixels();
    r[2]=r[2].clamp(limits.ptMinTrackSize.x.max(1),limits.ptMaxTrackSize.x.max(limits.ptMinTrackSize.x).max(1));
    r[3]=r[3].clamp(limits.ptMinTrackSize.y.max(1),limits.ptMaxTrackSize.y.max(limits.ptMinTrackSize.y).max(1));
    let work=Bounds{x:0.,y:0.,width:1.,height:1.}.pixels();
    r[0]=r[0].min(work[0]+work[2]-r[2]).max(work[0]);r[1]=r[1].min(work[1]+work[3]-r[3]).max(work[1]);
    Ok(r)
} }
pub fn place(window:&OwnedWindow,r:[i32;4])->Result<(),String>{
    let current=rect(window)?;
    if current==r { return Ok(()); }
    let mut flags=SWP_NOZORDER|SWP_NOACTIVATE|SWP_NOOWNERZORDER|SWP_DEFERERASE;
    if current[2..]==r[2..] { flags|=SWP_NOSIZE; }
    if current[..2]==r[..2] { flags|=SWP_NOMOVE; }
    unsafe{if SetWindowPos(window.hwnd as HWND,null_mut(),r[0],r[1],r[2],r[3],flags)==0{return Err(format!("event_window_move_failed:{}",GetLastError()))}}
    Ok(())
}
pub fn advance(window:&OwnedWindow,motion:&mut Motion,time:f64)->Result<bool,String>{
    if !valid(window){return Err("event_window_unavailable".into())}
    let r=motion.sample(time);
    // Skip duplicate integer positions, including sizes constrained by Explorer.
    if motion.last_rect!=Some(r) {if let Some(visual)=&motion.visual{visual.place(r)?;}else{place(window,r)?;} motion.last_rect=Some(r); }
    let finished=motion.last_time >= (motion.at+motion.duration) as f64;
    if finished{motion.finish_visual()?;}
    Ok(finished)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn motion_keeps_moving_forward_and_finishes_at_the_exact_bounds() {
        let mut motion=Motion::new(1000,1000,[0,0,800,600],[1000,500,1200,900],false);
        assert_eq!(motion.sample(1250.),[250,125,900,675]);
        assert_eq!(motion.sample(1240.),[250,125,900,675]);
        assert_eq!(motion.sample(1500.),[500,250,1000,750]);
        assert_eq!(motion.sample(2200.),[1000,500,1200,900]);
        let mut smooth=Motion::new(0,1000,[0,0,800,600],[1000,500,1200,900],true);
        assert_eq!(smooth.sample(250.),[156,78,863,647]);
        assert_eq!(smooth.sample(1000.),[1000,500,1200,900]);
    }
}
