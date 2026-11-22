//! Output-only WASAPI analysis. PCM is consumed in memory and never persisted.
use std::{collections::{HashMap,HashSet},sync::{Arc,atomic::{AtomicBool,Ordering}},thread,time::{Duration,Instant}};
use windows::{core::Interface,Media::Control::*,Win32::{Media::{Audio::*,Audio::Endpoints::IAudioMeterInformation,Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT},System::Com::*}};
use serde_json::json;

pub struct Monitor(Arc<AtomicBool>);
impl Monitor {
 pub fn start(owner:u32)->Self {let stop=Arc::new(AtomicBool::new(false));let flag=stop.clone();thread::spawn(move||{unsafe{let _=CoInitializeEx(None,COINIT_MULTITHREADED);}while !flag.load(Ordering::Relaxed){if let Err(e)=capture(owner,&flag){super::emit(json!({"v":1,"event":"audio-state","status":"unavailable","error":format!("{e}")}));}for _ in 0..20{if flag.load(Ordering::Relaxed){break}thread::sleep(Duration::from_millis(100));}}unsafe{CoUninitialize()}});Self(stop)}
}
impl Drop for Monitor {fn drop(&mut self){self.0.store(true,Ordering::Relaxed)}}
fn excluded(owner:u32)->(HashSet<u32>,HashSet<u32>){
 // Parent identity comes from the authenticated controller; exclude its entire tree,
 // including Lively/WebView2. Never trigger on our own wallpapers or previews.
 let script=unsafe{windows_sys::Win32::System::Diagnostics::ToolHelp::CreateToolhelp32Snapshot(windows_sys::Win32::System::Diagnostics::ToolHelp::TH32CS_SNAPPROCESS,0)};
 let mut map=HashMap::new();if script!=windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE{unsafe{use windows_sys::Win32::System::Diagnostics::ToolHelp::*;let mut row:PROCESSENTRY32W=std::mem::zeroed();row.dwSize=std::mem::size_of::<PROCESSENTRY32W>() as u32;if Process32FirstW(script,&mut row)!=0{loop{map.insert(row.th32ProcessID,row.th32ParentProcessID);if Process32NextW(script,&mut row)==0{break}}}windows_sys::Win32::Foundation::CloseHandle(script);}}
 let mut out=HashSet::from([owner,std::process::id()]);for p in map.keys(){let mut id=*p;for _ in 0..32{if out.contains(&id){out.insert(*p);break}match map.get(&id){Some(parent) if *parent!=id=>id=*parent,_=>break}}}(out,map.keys().copied().collect())
}
#[derive(Default)]struct Track{song:String,artist:String,source:String,music:bool}
fn track(manager:&Option<GlobalSystemMediaTransportControlsSessionManager>)->Track{
 let Some(manager)=manager else{return Track::default()};
 let result=(||->windows::core::Result<Track>{let sessions=manager.GetSessions()?;for i in 0..sessions.Size()?{let s=sessions.GetAt(i)?;if s.GetPlaybackInfo()?.PlaybackStatus()?!=GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing{continue}let source=s.SourceAppUserModelId()?.to_string();let lower=source.to_lowercase();if ["electron","toodesktop","lively"].iter().any(|v|lower.contains(v)){continue}let pending=s.TryGetMediaPropertiesAsync()?;let waiting=Instant::now();while pending.Status()?.0==0{if waiting.elapsed()>Duration::from_millis(300){let _=pending.Cancel();return Ok(Track::default())}thread::sleep(Duration::from_millis(5))}let properties=pending.GetResults()?;let artist=properties.Artist()?.to_string();let song=properties.Title()?.to_string();let music=properties.PlaybackType().and_then(|p|p.Value()).is_ok_and(|v|v==windows::Media::MediaPlaybackType::Music)||!artist.is_empty();return Ok(Track{song:song.chars().take(120).collect(),artist:artist.chars().take(100).collect(),source:source.chars().take(120).collect(),music})}Ok(Track::default())})();result.unwrap_or_default()
}
fn device_id(device:&IMMDevice)->windows::core::Result<String>{unsafe{let id=device.GetId()?;let s=id.to_string();CoTaskMemFree(Some(id.0.cast()));Ok(s?)}}
fn capture(owner:u32,stop:&AtomicBool)->windows::core::Result<()> {unsafe{
 let devices:IMMDeviceEnumerator=CoCreateInstance(&MMDeviceEnumerator,None,CLSCTX_ALL)?;
 let device=devices.GetDefaultAudioEndpoint(eRender,eMultimedia)?;let id=device_id(&device)?;
 let audio:IAudioClient=device.Activate(CLSCTX_ALL,None)?;let format=audio.GetMixFormat()?;
 let f=std::ptr::read_unaligned(format);let channels=f.nChannels as usize;let rate=f.nSamplesPerSec as f64;let bits=f.wBitsPerSample as usize;let align=f.nBlockAlign as usize;
 let float=f.wFormatTag==3 || (f.wFormatTag==65534&&f.cbSize>=22&&{let subtype=std::ptr::read_unaligned(format.cast::<WAVEFORMATEXTENSIBLE>()).SubFormat;subtype==KSDATAFORMAT_SUBTYPE_IEEE_FLOAT});
 if channels==0||channels>32||rate<8000.0||rate>384000.0||align<channels*(bits/8)||!(bits==16||bits==24||bits==32)||float&&bits!=32 {CoTaskMemFree(Some(format.cast()));return Err(windows::core::Error::from_hresult(windows::core::HRESULT(0x80070032u32 as i32)))}
 let initialized=audio.Initialize(AUDCLNT_SHAREMODE_SHARED,AUDCLNT_STREAMFLAGS_LOOPBACK,2_000_000,0,format,None);CoTaskMemFree(Some(format.cast()));initialized?;
 let packets:IAudioCaptureClient=audio.GetService()?;let sessions:IAudioSessionManager2=device.Activate(CLSCTX_ALL,None)?;audio.Start()?;
 super::emit(json!({"v":1,"event":"audio-state","status":"ready"}));
 let manager=GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|p|{let waiting=Instant::now();while p.Status()?.0==0{if waiting.elapsed()>Duration::from_millis(500){let _=p.Cancel();return Err(windows::core::Error::from_hresult(windows::core::HRESULT(0x800705b4u32 as i32)))}thread::sleep(Duration::from_millis(5))}p.GetResults()}).ok();let start=Instant::now();let mut posted=Instant::now();let mut checked=Instant::now()-Duration::from_secs(2);let mut song_checked=checked;
 let mut track=Track::default();let mut last_external=Instant::now()-Duration::from_secs(5);let mut external=false;let mut source=String::new();let mut sequence=0u64;let(mut own,mut known)=excluded(owner);let mut tree_at=Instant::now();let(mut low,mut slow)=(0.0f64,0.0f64);let(mut sum,mut bass,mut peak,mut count)=(0.0f64,0.0f64,0.0f64,0usize);
 let fast=1.0-(-std::f64::consts::TAU*180.0/rate).exp();let sub=1.0-(-std::f64::consts::TAU*35.0/rate).exp();
 let result=(||->windows::core::Result<()>{while !stop.load(Ordering::Relaxed){
  if checked.elapsed()>Duration::from_millis(400){checked=Instant::now();if device_id(&devices.GetDefaultAudioEndpoint(eRender,eMultimedia)?)?!=id{break}external=last_external.elapsed()<Duration::from_millis(1500);if !external{source.clear();}let list=sessions.GetSessionEnumerator()?;for i in 0..list.GetCount()?{let session=list.GetSession(i)?;let control:IAudioSessionControl2=session.cast()?;let pid=control.GetProcessId().unwrap_or(0);if pid!=0&&!known.contains(&pid)||tree_at.elapsed()>Duration::from_secs(5){(own,known)=excluded(owner);tree_at=Instant::now();}if pid==0||own.contains(&pid){continue}if let Ok(meter)=session.cast::<IAudioMeterInformation>(){if meter.GetPeakValue().unwrap_or(0.0)>0.0005{last_external=Instant::now();external=true;source=control.GetDisplayName().ok().map(|n|{let value=n.to_string().unwrap_or_default();CoTaskMemFree(Some(n.0.cast()));value}).unwrap_or_default().chars().take(120).collect();}}}}
  if song_checked.elapsed()>Duration::from_secs(2){song_checked=Instant::now();track=track_fn(&manager)}
  while packets.GetNextPacketSize()?>0{let(mut data,mut frames,mut flags)=(std::ptr::null_mut(),0u32,0u32);packets.GetBuffer(&mut data,&mut frames,&mut flags,None,None)?;
   // Our own sound (wallpapers, her voice) is excluded anyway; only analyse while another app plays.
   if external&&!data.is_null()&&flags&AUDCLNT_BUFFERFLAGS_SILENT.0 as u32==0{let bytes=std::slice::from_raw_parts(data,frames as usize*align);for frame in bytes.chunks_exact(align){let mut value=0.0;for c in 0..channels{let offset=c*(bits/8);let b=&frame[offset..offset+bits/8];value+=if float{f32::from_le_bytes(b.try_into().unwrap()) as f64}else if bits==16{i16::from_le_bytes(b.try_into().unwrap()) as f64/32768.0}else if bits==24{((i32::from_le_bytes([b[0],b[1],b[2],0])<<8)>>8) as f64/8388608.0}else{i32::from_le_bytes(b.try_into().unwrap()) as f64/2147483648.0};}value=(value/channels as f64).clamp(-1.0,1.0);if !value.is_finite(){continue}low+=fast*(value-low);slow+=sub*(value-slow);sum+=value*value;bass+=(low-slow).powi(2);peak=peak.max(value.abs());count+=1;}}
   packets.ReleaseBuffer(frames)?;
  }
  if posted.elapsed()>Duration::from_millis(if external{33}else{500}){posted=Instant::now();sequence+=1;let n=count.max(1) as f64;super::emit(json!({"v":1,"event":"audio-frame","sequence":sequence,"rms":if external{(sum/n).sqrt()}else{0.0},"bass":if external{(bass/n).sqrt()}else{0.0},"peak":if external{peak}else{0.0},"external":external,"song":if track.music{&track.song}else{""},"artist":if track.music{&track.artist}else{""},"source":if track.source.is_empty(){&source}else{&track.source},"mediaMusic":track.music}));sum=0.0;bass=0.0;peak=0.0;count=0;}
  // Quiet desktop: wake 25×/s and send a 2 Hz heartbeat instead of 125 wakes and 30 frames per second.
  thread::sleep(Duration::from_millis(if external{8}else{40}));
 }Ok(())})();let _=audio.Stop();let _=start;result
}}
fn track_fn(manager:&Option<GlobalSystemMediaTransportControlsSessionManager>)->Track{track(manager)}
