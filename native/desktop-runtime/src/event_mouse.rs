use super::*;
use windows_sys::Win32::{UI::Input::KeyboardAndMouse::*, Graphics::Gdi::*};

#[derive(Clone,Deserialize,Serialize,Debug)]
#[serde(deny_unknown_fields)]
pub struct Point { pub ms:u64, pub x:f64, pub y:f64, pub buttons:u8 }
pub fn validate(actions:&[Action],duration:u64,locked:bool)->Result<(),String> {
    let mut end=0;let mut count=0;
    for a in actions.iter().filter(|a|matches!(a.kind,Kind::MouseSequence)) {
        if !locked{return Err("鼠标操作需要启用演出输入保护".into())}
        let points=a.points.as_deref().ok_or("invalid_mouse_points")?;
        let span=a.duration_ms.ok_or("invalid_mouse_duration")?;
        count+=points.len();
        if span<200 || !(2..=2048).contains(&points.len()) || count>4096 || a.at_ms<end || span>duration.saturating_sub(a.at_ms) {return Err("invalid_mouse_timeline".into())}
        if points[0].ms!=0 || points[0].buttons!=0 || points.last().unwrap().buttons!=0 {return Err("invalid_mouse_button_balance".into())}
        let mut previous=0;
        for p in points {if p.ms<previous || p.ms>span || p.buttons>3 || !p.x.is_finite() || !p.y.is_finite() || !(0.0..=1.0).contains(&p.x) || !(0.0..=1.0).contains(&p.y) {return Err("invalid_mouse_points".into())}previous=p.ms;}
        end=a.at_ms+span;
    }
    Ok(())
}
pub fn marker()->usize {
    use std::hash::BuildHasher;
    // Windows can truncate injected extra information to 32 bits before the
    // low-level hook, even in a 64-bit process. Keep both sides in that range.
    // Per-session discriminator, not an authentication / security boundary.
    (std::collections::hash_map::RandomState::new().hash_one((std::process::id(),std::time::SystemTime::now())) as u32 | 1) as usize
}
fn button_events(from:u8,to:u8,tag:usize)->Vec<INPUT> {
    let mut events=vec![];
    // Release independently before pressing newly held buttons. Recorded chords
    // retain separate points, including zero-time edges.
    for (bit,flag) in [(1,MOUSEEVENTF_LEFTUP),(2,MOUSEEVENTF_RIGHTUP)] {if from&bit!=0 && to&bit==0 {events.push(packet(0,0,flag,tag));}}
    for (bit,flag) in [(1,MOUSEEVENTF_LEFTDOWN),(2,MOUSEEVENTF_RIGHTDOWN)] {if from&bit==0 && to&bit!=0 {events.push(packet(0,0,flag,tag));}}
    events
}
fn packet(dx:i32,dy:i32,flags:u32,tag:usize)->INPUT {INPUT{r#type:INPUT_MOUSE,Anonymous:INPUT_0{mi:MOUSEINPUT{dx,dy,dwFlags:flags,dwExtraInfo:tag,..Default::default()}}}}
fn send(events:&[INPUT])->Result<(),String> {
    if events.is_empty(){return Ok(())}
    let checkpoint=input::delivery_checkpoint(unsafe{events[0].Anonymous.mi.dwExtraInfo});
    let sent=unsafe{SendInput(events.len() as u32,events.as_ptr(),size_of::<INPUT>() as i32)};
    if sent!=events.len() as u32{return Err(format!("Windows 未接受全部鼠标操作，演出已停止 (mouse_send_input: sent={sent}, expected={}, win32={})",events.len(),unsafe{GetLastError()}))}
    if let Some(checkpoint)=checkpoint {input::wait_delivery(checkpoint,events.len())?;}
    Ok(())
}
pub fn release(buttons:u8,tag:usize)->Result<(),String> {send(&button_events(buttons,0,tag))}
fn save_buttons(path:&PathBuf,buttons:u8,tag:usize)->Result<(),String> {
    let mut j:Journal=serde_json::from_slice(&fs::read(path).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    j.mouse_buttons=buttons;j.input_tag=tag;event_window::save(path,&j)
}
pub fn release_journal(j:&Journal)->Result<(),String> {release(j.mouse_buttons,j.input_tag)}
pub fn clear_journal(path:&PathBuf)->Result<(),String> {save_buttons(path,0,0)}
pub fn drag_starts(points:&[Point],width:i32,height:i32)->Vec<usize> {
    let mut result=vec![];
    for i in 1..points.len() {for button in [1,2] {
        if points[i].buttons&button==0 || points[i-1].buttons&button!=0 {continue}
        for p in &points[i+1..] {
            if ((p.x-points[i].x)*width as f64).hypot((p.y-points[i].y)*height as f64)>=4.0 {result.push(i);break}
            if p.buttons&button==0 {break}
        }
    }}
    result.sort_unstable();result.dedup();result
}
pub struct Driver {at:u64,end:u64,points:Vec<Point>,next:usize,held:u8,possible:u8,tag:usize,screen:[i32;4],drags:Vec<usize>,last_ms:f64,last_position:Option<(i32,i32)>}
impl Driver {
    pub fn new(action:&Action,tag:usize)->Self {
        let points=action.points.clone().unwrap();
        let screen=unsafe{[GetSystemMetrics(SM_XVIRTUALSCREEN),GetSystemMetrics(SM_YVIRTUALSCREEN),GetSystemMetrics(SM_CXVIRTUALSCREEN),GetSystemMetrics(SM_CYVIRTUALSCREEN)]};
        let drags=drag_starts(&points,screen[2],screen[3]);
        Self{at:action.at_ms,end:action.at_ms+action.duration_ms.unwrap(),points,next:0,held:0,possible:0,tag,screen,drags,last_ms:0.0,last_position:None}
    }
    fn position(&self,p:&Point)->(i32,i32) {(self.screen[0]+(p.x*(self.screen[2]-1) as f64).round() as i32,self.screen[1]+(p.y*(self.screen[3]-1) as f64).round() as i32)}
    fn target(&self,p:&Point,blank:bool)->Result<(),String> {unsafe{
        let (x,y)=self.position(p);let point=POINT{x,y};
        let monitor=MonitorFromPoint(point,MONITOR_DEFAULTTONULL);let mut info:MONITORINFO=zeroed();info.cbSize=size_of::<MONITORINFO>() as u32;
        if monitor.is_null() || GetMonitorInfoW(monitor,&mut info)==0 || x<info.rcWork.left || x>=info.rcWork.right || y<info.rcWork.top || y>=info.rcWork.bottom {return Err("鼠标按键目标不在桌面工作区内".into())}
        if !input::desktop_target(WindowFromPoint(point)){return Err("鼠标目标被窗口遮挡；请在剧本中先添加“显示桌面”或移动遮挡窗口".into())}
        if blank && !desktop_icons::blank_at(x,y)? {return Err("框选起点覆盖了真实桌面图标，已停止演出；请从空白处重新录制".into())}
        Ok(())
    }}
    fn move_to(&mut self,p:&Point)->Result<(),String> {
        let position=self.position(p);
        if self.last_position==Some(position){return Ok(())}
        // Use pixel centres in 0..65535 absolute virtual-screen coordinates.
        let dx=(((position.0-self.screen[0]) as i64*65536+32768)/self.screen[2] as i64).clamp(0,65535) as i32;
        let dy=(((position.1-self.screen[1]) as i64*65536+32768)/self.screen[3] as i64).clamp(0,65535) as i32;
        send(&[packet(dx,dy,MOUSEEVENTF_MOVE|MOUSEEVENTF_ABSOLUTE|MOUSEEVENTF_VIRTUALDESK,self.tag)])?;
        self.last_position=Some(position);Ok(())
    }
    pub fn confirm(&mut self,time:u64,path:&PathBuf)->Result<bool,String> {
        let ms=time.saturating_sub(self.at);
        while self.next<self.points.len() && self.points[self.next].ms<=ms {
            let p=self.points[self.next].clone();
            if p.buttons!=self.held {
                if unsafe{[VK_CONTROL,VK_MENU,VK_SHIFT,VK_LWIN,VK_RWIN].iter().any(|key|GetAsyncKeyState(*key as i32)<0)} {return Err("检测到修饰键按下，演出已结束以避免改变鼠标操作含义".into())}
                if p.buttons & !self.held != 0 {self.target(&p,self.drags.contains(&self.next))?;}
                // Persist the union before SendInput; a partial send or killed
                // process can always release every potentially held button.
                self.possible=self.held|p.buttons;
                save_buttons(path,self.possible,self.tag)?;
                self.move_to(&p)?;send(&button_events(self.held,p.buttons,self.tag))?;
                self.held=p.buttons;self.last_ms=p.ms as f64;
                save_buttons(path,self.held,self.tag)?;
                self.possible=self.held;
            }
            self.next+=1;
        }
        self.animate(time as f64)?;
        Ok(time>=self.end && self.held==0)
    }
    pub fn animate(&mut self,time:f64)->Result<(),String> {
        let actual=unsafe{[GetSystemMetrics(SM_XVIRTUALSCREEN),GetSystemMetrics(SM_YVIRTUALSCREEN),GetSystemMetrics(SM_CXVIRTUALSCREEN),GetSystemMetrics(SM_CYVIRTUALSCREEN)]};
        if actual!=self.screen{return Err("屏幕布局发生变化，鼠标演出已停止，请刷新桌面后重试".into())}
        let (ms,p)=self.sample(time);
        if self.held!=0 {self.target(&p,false)?;}
        self.move_to(&p)?;self.last_ms=ms;Ok(())
    }
    fn sample(&self,time:f64)->(f64,Point) {
        let ms=(time-self.at as f64).max(self.last_ms).min((self.end-self.at) as f64);
        // Never predict across a button edge, even if the next video report is late.
        let barrier=self.points.iter().skip(self.next).find(|p|p.buttons!=self.held).map_or(ms,|p|p.ms as f64);
        let ms=ms.min(barrier);
        let upper=self.points.partition_point(|p|p.ms as f64<=ms);
        let a=&self.points[upper.saturating_sub(1)];let b=self.points.get(upper).unwrap_or(a);
        let t=if b.ms>a.ms {((ms-a.ms as f64)/(b.ms-a.ms) as f64).clamp(0.0,1.0)} else {0.0};
        let p=Point{ms:ms as u64,x:a.x+(b.x-a.x)*t,y:a.y+(b.y-a.y)*t,buttons:self.held};
        (ms,p)
    }
    pub fn release(&mut self)->Result<(),String> {release(self.possible,self.tag)?;self.possible=0;Ok(())}
}
impl Drop for Driver {fn drop(&mut self){let _=self.release();}}

#[cfg(test)] mod tests {
    use super::*;
    fn point(ms:u64,x:f64,buttons:u8)->Point {Point{ms,x,y:0.5,buttons}}
    #[test]fn chords_release_independently_and_empty_origin_is_required_for_every_drag(){
        let p=vec![point(0,0.1,0),point(10,0.1,1),point(20,0.2,3),point(30,0.3,2),point(40,0.4,0)];
        assert_eq!(drag_starts(&p,1000,800),vec![1,2]);
        let flags=|from,to|button_events(from,to,42).iter().map(|e|unsafe{e.Anonymous.mi.dwFlags}).collect::<Vec<_>>();
        assert_eq!(flags(1,3),vec![MOUSEEVENTF_RIGHTDOWN]);assert_eq!(flags(3,2),vec![MOUSEEVENTF_LEFTUP]);assert_eq!(flags(2,0),vec![MOUSEEVENTF_RIGHTUP]);
    }
    #[test]fn exclusive_policy_blocks_physical_and_foreign_injection_but_allows_session(){
        for moving in [false,true] {for desktop in [false,true] {
            assert!(input::filter_mouse(true,42,false,42,moving,desktop));
            assert!(input::filter_mouse(true,42,true,41,moving,desktop));
            assert!(!input::filter_mouse(true,42,true,42,moving,desktop));
        }}
    }
    fn action()->Action {serde_json::from_value(json!({"id":"mouse-test","kind":"mouse-sequence","atMs":100,"durationMs":1000,"points":[point(0,0.1,0),point(200,0.2,1),point(400,0.8,1),point(450,0.9,0),point(700,0.9,0)]})).unwrap()}
    #[test]fn prediction_waits_at_button_edges_and_never_rewinds(){
        let mut driver=Driver::new(&action(),42);
        let (ms,p)=driver.sample(900.0);assert_eq!(ms,200.0);assert_eq!(p.x,0.2);assert_eq!(p.buttons,0);
        driver.next=2;driver.held=1;driver.last_ms=400.0;
        let (ms,p)=driver.sample(350.0);assert_eq!(ms,400.0);assert_eq!(p.x,0.8);
        let (ms,p)=driver.sample(900.0);assert_eq!(ms,450.0);assert_eq!(p.buttons,1);
        // No injection: only sample planning runs, possible remains zero.
    }
    #[test]fn accepts_long_mouse_stream_and_refuses_overflow(){
        let mut a=action();a.at_ms=3_600_000;a.duration_ms=Some(120_000);a.points.as_mut().unwrap().last_mut().unwrap().ms=120_000;
        assert!(validate(&[a.clone()],7_200_000,true).is_ok());a.duration_ms=Some(u64::MAX);assert!(validate(&[a],7_200_000,true).is_err());
    }
    #[test]fn native_boundary_rejects_unbalanced_overlap_and_unprotected_input(){
        let a=action();assert!(validate(&[a.clone()],2000,true).is_ok());
        assert!(validate(&[a.clone()],2000,false).is_err());
        assert!(validate(&[a.clone(),a.clone()],2000,true).is_err());
        let mut unbalanced=a.clone();unbalanced.points.as_mut().unwrap().last_mut().unwrap().buttons=1;
        assert!(validate(&[unbalanced],2000,true).is_err());
        let mut malformed=a;malformed.points.as_mut().unwrap()[1].ms=900;
        assert!(validate(&[malformed],2000,true).is_err());
    }
}
