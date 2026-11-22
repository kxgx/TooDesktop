//! Read-only Shell layout and transparent icon extraction. Never moves Shell items.
use std::{mem::{size_of, zeroed}, ptr::null_mut};
use base64::Engine;
use serde_json::{json, Value};
use windows::{core::Interface, Win32::{Foundation::SIZE, Graphics::Gdi::*, System::{Com::*, Variant::VARIANT}, UI::Shell::*}};

struct Com;
impl Drop for Com { fn drop(&mut self) { unsafe { CoUninitialize(); } } }
struct Pidl(*mut Common::ITEMIDLIST);
impl Drop for Pidl { fn drop(&mut self) { unsafe { CoTaskMemFree(Some(self.0.cast())); } } }
struct Bitmap(HBITMAP);
impl Drop for Bitmap { fn drop(&mut self) { unsafe { let _ = DeleteObject(self.0.into()); } } }

fn physical_icon_size(logical:i32,dpi:u32)->i32 { ((logical.clamp(16,256) as i64*dpi.max(96) as i64+48)/96).clamp(16,512) as i32 }

unsafe extern "system" fn collect_display(monitor: windows_sys::Win32::Graphics::Gdi::HMONITOR, _dc: windows_sys::Win32::Graphics::Gdi::HDC, _rect: *mut windows_sys::Win32::Foundation::RECT, data: windows_sys::Win32::Foundation::LPARAM) -> i32 {
    unsafe {
        use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
        let mut info: MONITORINFO = zeroed(); info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 { return 1; }
        let bounds = info.rcMonitor; let work = info.rcWork;
        let displays = &mut *(data as *mut Vec<Value>);
        displays.push(json!({
            "bounds":{"x":bounds.left,"y":bounds.top,"width":bounds.right-bounds.left,"height":bounds.bottom-bounds.top},
            "workArea":{"x":work.left,"y":work.top,"width":work.right-work.left,"height":work.bottom-work.top},
            "primary":info.dwFlags & 1 != 0
        }));
        1
    }
}

fn png(bitmap: HBITMAP) -> Result<String, String> {
    unsafe {
        let mut object: BITMAP = zeroed();
        if GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some((&mut object as *mut BITMAP).cast())) == 0 { return Err("icon_bitmap_unavailable".into()); }
        let (width, height) = (object.bmWidth, object.bmHeight.abs());
        if width <= 0 || height <= 0 || width > 512 || height > 512 { return Err("invalid_icon_size".into()); }
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width; info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1; info.bmiHeader.biBitCount = 32; info.bmiHeader.biCompression = BI_RGB.0;
        let dc = GetDC(None); let mut rgba = vec![0u8; (width * height * 4) as usize];
        let copied = GetDIBits(dc, bitmap, 0, height as u32, Some(rgba.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        if copied != height { return Err("icon_pixels_unavailable".into()); }
        for pixel in rgba.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            // Shell's ARGB bitmap is premultiplied; PNG uses straight alpha.
            if pixel[3] > 0 && pixel[3] < 255 { for i in 0..3 { pixel[i] = ((pixel[i] as u32 * 255) / pixel[3] as u32).min(255) as u8; } }
        }
        let mut bytes = vec![];
        { let mut encoder = png::Encoder::new(&mut bytes, width as u32, height as u32); encoder.set_color(png::ColorType::Rgba); encoder.set_depth(png::BitDepth::Eight); let mut writer = encoder.write_header().map_err(|e| e.to_string())?; writer.write_image_data(&rgba).map_err(|e| e.to_string())?; }
        Ok(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
    }
}

pub fn capture() -> Result<Value, String> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().map_err(|e| e.to_string())?; }
    let _com = Com;
    unsafe { capture_inner().map_err(|e| format!("desktop_layout_unavailable:{e}")) }
}

// Read current Shell item cells immediately before a drag, without extracting
// images or trusting renderer coordinates. Conservatively include label space.
pub fn blank_at(x:i32,y:i32)->Result<bool,String> {
    use windows_sys::Win32::{UI::WindowsAndMessaging as wm, Graphics::Gdi as gdi, Foundation::POINT};
    unsafe {
        let list=crate::icons();if list.is_null(){return Err("desktop_icons_unavailable".into())}
        if wm::IsWindowVisible(list)==0{return Ok(true)}
        CoInitializeEx(None,COINIT_APARTMENTTHREADED).ok().map_err(|e|e.to_string())?;let _com=Com;
        let get=||->windows::core::Result<bool>{
            let shell:IShellWindows=CoCreateInstance(&ShellWindows,None,CLSCTX_LOCAL_SERVER)?;
            let mut hwnd=0;let location=VARIANT::from(CSIDL_DESKTOP as i32);
            let dispatch=shell.FindWindowSW(&location,&VARIANT::default(),SWC_DESKTOP,&mut hwnd,SWFO_NEEDDISPATCH)?;
            let provider:IServiceProvider=dispatch.cast()?;let browser:IShellBrowser=provider.QueryService(&SID_STopLevelBrowser)?;
            let view:IFolderView2=browser.QueryActiveShellView()?.cast()?;
            let count=view.ItemCount(SVGIO_ALLVIEW)?;
            if count>4096{return Ok(false)}
            let mut mode=FOLDERVIEWMODE::default();let mut size=48;view.GetViewModeAndIconSize(&mut mode,&mut size)?;
            let size=physical_icon_size(size,windows_sys::Win32::UI::HiDpi::GetDpiForWindow(list));
            let mut spacing=windows::Win32::Foundation::POINT::default();view.GetSpacing(&mut spacing)?;
            let mut origin=POINT{x:0,y:0};gdi::MapWindowPoints(list,null_mut(),&mut origin,1);
            for i in 0..count {
                let item=Pidl(view.Item(i)?);let p=view.GetItemPosition(item.0)?;
                let width=spacing.x.max(size+16);let height=spacing.y.max(size+28);
                let left=p.x+origin.x;let top=p.y+origin.y;
                if x>=left && x<=left+width && y>=top && y<=top+height{return Ok(false)}
            }
            Ok(true)
        };
        get().map_err(|e|format!("无法确认框选空白起点：{e}"))
    }
}
unsafe fn capture_inner() -> Result<Value, String> {
    use windows_sys::Win32::{UI::WindowsAndMessaging as wm, Graphics::Gdi as gdi, Foundation::POINT};
    unsafe {
        let list = crate::icons(); if list.is_null() { return Err("desktop_icons_unavailable".into()); }
        let shell: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER).map_err(|e| e.to_string())?;
        let location = VARIANT::from(CSIDL_DESKTOP as i32); let empty = VARIANT::default(); let mut hwnd = 0;
        let dispatch = shell.FindWindowSW(&location, &empty, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH).map_err(|e| e.to_string())?;
        let provider: IServiceProvider = dispatch.cast().map_err(|e| e.to_string())?;
        let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser).map_err(|e| e.to_string())?;
        let view: IFolderView2 = browser.QueryActiveShellView().and_then(|v| v.cast()).map_err(|e| e.to_string())?;
        let folder: IShellFolder = view.GetFolder().map_err(|e| e.to_string())?;
        let absolute_parent = Pidl(folder.cast::<IPersistFolder2>().and_then(|v| v.GetCurFolder()).map_err(|e| e.to_string())?);
        let count = view.ItemCount(SVGIO_ALLVIEW).map_err(|e| e.to_string())?;
        if count > 512 { return Err("桌面图标超过 512 个，请缩减后再使用图标动画".into()); }
        let mut mode = FOLDERVIEWMODE::default(); let mut image_size = 48;
        view.GetViewModeAndIconSize(&mut mode, &mut image_size).map_err(|e| e.to_string())?;
        // FolderView reports the 96-DPI icon setting, while Shell item positions
        // and spacing are physical on a per-monitor-aware desktop. Never shrink
        // the extracted sprite by using that logical setting as physical pixels.
        image_size = physical_icon_size(image_size,windows_sys::Win32::UI::HiDpi::GetDpiForWindow(list));
        let mut spacing = windows::Win32::Foundation::POINT::default();
        view.GetSpacing(&mut spacing).map_err(|e| e.to_string())?;
        let mut origin = POINT { x: 0, y: 0 }; gdi::MapWindowPoints(list, null_mut(), &mut origin, 1);
        let bx = wm::GetSystemMetrics(wm::SM_XVIRTUALSCREEN); let by = wm::GetSystemMetrics(wm::SM_YVIRTUALSCREEN);
        let bw = wm::GetSystemMetrics(wm::SM_CXVIRTUALSCREEN); let bh = wm::GetSystemMetrics(wm::SM_CYVIRTUALSCREEN);
        let mut displays: Vec<Value> = vec![];
        gdi::EnumDisplayMonitors(null_mut(), std::ptr::null(), Some(collect_display), &mut displays as *mut Vec<Value> as isize);
        if displays.is_empty() { displays.push(json!({"bounds":{"x":bx,"y":by,"width":bw,"height":bh},"workArea":{"x":bx,"y":by,"width":bw,"height":bh},"primary":true})); }
        let mut result = vec![];
        for index in 0..count {
            let item_id = Pidl(view.Item(index).map_err(|e| e.to_string())?);
            let position = view.GetItemPosition(item_id.0).map_err(|e| e.to_string())?;
            let absolute = Pidl(ILCombine(Some(absolute_parent.0), Some(item_id.0)));
            let item: IShellItem = SHCreateItemFromIDList(absolute.0).map_err(|e| e.to_string())?;
            let label = item.GetDisplayName(SIGDN_NORMALDISPLAY).map_err(|e| e.to_string())?;
            let name = label.to_string().unwrap_or_default(); CoTaskMemFree(Some(label.0.cast()));
            let factory: IShellItemImageFactory = item.cast().map_err(|e| e.to_string())?;
            let bitmap = Bitmap(factory.GetImage(SIZE { cx: image_size, cy: image_size }, SIIGBF_ICONONLY | SIIGBF_RESIZETOFIT).map_err(|e| e.to_string())?);
            let image = png(bitmap.0)?;
            // Folder view positions identify the item cell, not its centred image.
            let width = spacing.x.max(image_size + 16); let height = spacing.y.max(image_size + 28);
            result.push(json!({"id":format!("shell-{index}"),"name":name,"x":position.x + origin.x - bx,"y":position.y + origin.y - by+2,"width":width,"height":height,"imageSize":image_size,"image":image}));
        }
        Ok(json!({"bounds":{"x":bx,"y":by,"width":bw,"height":bh},"primary":{"x":0,"y":0,"width":wm::GetSystemMetrics(wm::SM_CXSCREEN),"height":wm::GetSystemMetrics(wm::SM_CYSCREEN)},"displays":displays,"iconsVisible":wm::IsWindowVisible(list)!=0,"icons":result}))
    }
}

#[cfg(test)]mod tests {
    #[test]fn shell_icon_setting_maps_to_physical_display_size(){
        assert_eq!(super::physical_icon_size(48,96),48);
        assert_eq!(super::physical_icon_size(48,168),84);
        assert_eq!(super::physical_icon_size(48,144),72);
        assert_eq!(super::physical_icon_size(48,192),96);
        assert_eq!(super::physical_icon_size(256,384),512);
    }
}
