//! 系统托盘（Windows 通知区域）：图标 / tooltip / 菜单 / 点击行为。
//!
//! 原版行为来源 `apps/desktop/main/index.ts`：
//!
//! - `:588` 图标 `nativeImage.createFromPath(join(branding, 'icon-32.png'))`；
//! - `:589` `tray.setToolTip('TooDesktop')` + 右键菜单
//!   「打开 TooDesktop / 结束当前演出 / ─ / 退出」；
//! - `:590` `tray.on('double-click', () => main.show())`（原版**没有**注册左键单击）。
//! - `:282` 退出顺序：先关服务/运行时，`tray?.destroy()`，最后 `app.exit()`。
//!
//! 新栈用 `tray-icon` 0.25（菜单来自它自带的 `muda` 0.20 依赖）。Windows 上
//! tray-icon 在**创建线程**建一个隐藏消息窗口；eframe 的 winit 消息泵在同一线程，
//! 所以全局事件处理器（[`TrayIconEvent`] / [`MenuEvent`]）也在 UI 线程被调用。
//! 托盘在交互模式**首帧**创建（事件循环已启动，与 tray-icon 对 winit 的
//! `StartCause::Init` 建议一致）。处理器只做两件事：把 [`TrayAction`] 投进
//! `mpsc` 队列、调用 `egui::Context::request_repaint()` 唤醒事件循环；
//! `ShellApp::logic` 每帧 `drain()` 后执行动作。这样不依赖 eframe 不转出的 winit
//! `EventLoopProxy`，回调里也不碰 App 状态。
//!
//! 左键单击：原版只响应双击（`main.show()`）；本栈按任务要求把**左键单击**也
//! 接成「显示/置前主窗口」（[`click_action`] 把左键抬起与左键双击都映射到
//! [`TrayAction::OpenMainWindow`]）。右键仍是弹出菜单，与原版一致。
//!
//! 图标一致性：托盘图标在编译期 `include_bytes!` 原版同一个
//! `resources/branding/icon-32.png`，解码后按原尺寸 32×32 交给 tray-icon。
//! Electron 对 PNG 图标的 `Tray::SetImage` 也是
//! `GetHICON(GetSystemMetrics(SM_CXSMICON))` → `IconUtil::CreateHICONFromSkBitmap`
//! （PNG 的 `hicon_path_` 为空，不会重采样），即两边给 Windows 的都是同一张
//! 32×32 位图构造的 32bpp HICON；通知区域缩放由 shell 完成。数值验证见
//! [`icon_parity`]：`LoadImageW` / `ExtractIconExW` 从原版 `TooDesktop.ico`
//! 取 32/16 帧，与同族 PNG 做 `pxdiff`。

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// 原版 `resources/branding/icon-32.png`（`index.ts:588` 的托盘图标源文件）。
pub const BRAND_ICON_32_PNG: &[u8] = include_bytes!("../../../resources/branding/icon-32.png");

/// 托盘 tooltip（`index.ts:589` `tray.setToolTip('TooDesktop')`）。
pub const TRAY_TOOLTIP: &str = "TooDesktop";

/// 托盘菜单/点击触发的命令。由 `ShellApp::logic` 每帧取出执行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    /// 显示/置前主窗口：取消最小化 + `ViewportCommand::Focus`（原版 `main.show()`，
    /// 另按任务要求补取消最小化）。
    OpenMainWindow,
    /// 显示/隐藏桌面悬浮球（任务要求的联动入口；写 `interactionWidget.enabled`）。
    ToggleFloatBall,
    /// 结束当前演出：原版 `core.events.cancel()`（`index.ts:589`）。
    CancelShow,
    /// 退出：保存必需状态后关闭窗口（原版 `app.quit()` + `before-quit` 清理链）。
    Quit,
}

/// 菜单项规格：纯数据，构建原生菜单与单测共用。
///
/// 顺序/文案逐项对应 `index.ts:589` 的
/// `Menu.buildFromTemplate([...])`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayMenuEntry {
    /// 可点击项：稳定 id（菜单事件回传）+ 文案 + 动作。
    Item {
        /// `muda` 的菜单 id；菜单事件按它回查动作。
        id: &'static str,
        /// 菜单文案（与上游逐字一致）。
        label: &'static str,
        /// 点击后派发的命令。
        action: TrayAction,
    },
    /// 分隔符（上游模板里的 `{ type: 'separator' }`）。
    Separator,
}

/// 原版托盘菜单模板（`index.ts:589`）。
pub const TRAY_MENU: &[TrayMenuEntry] = &[
    TrayMenuEntry::Item {
        id: "tray.open",
        label: "打开 TooDesktop",
        action: TrayAction::OpenMainWindow,
    },
    TrayMenuEntry::Item {
        id: "tray.cancel-show",
        label: "结束当前演出",
        action: TrayAction::CancelShow,
    },
    TrayMenuEntry::Separator,
    TrayMenuEntry::Item {
        id: "tray.quit",
        label: "退出",
        action: TrayAction::Quit,
    },
];

/// 托盘菜单里「显示/隐藏桌面悬浮球」的动态项 id。
pub const FLOATBALL_MENU_ID: &str = "tray.floatball";

/// 动态项文案：悬浮球可见时提供「隐藏悬浮球」，隐藏时提供「显示悬浮球」。
pub fn floatball_menu_label(visible: bool) -> &'static str {
    if visible {
        "隐藏悬浮球"
    } else {
        "显示悬浮球"
    }
}

/// 菜单 id → 动作；未知 id 返回 `None`（防御其它 tray/menu 实现的事件）。
pub fn action_for_menu_id(id: &str) -> Option<TrayAction> {
    if id == FLOATBALL_MENU_ID {
        return Some(TrayAction::ToggleFloatBall);
    }
    TRAY_MENU.iter().find_map(|entry| match entry {
        TrayMenuEntry::Item {
            id: item_id,
            action,
            ..
        } if *item_id == id => Some(*action),
        _ => None,
    })
}

/// 托盘点击 → 动作。
///
/// 原版只注册了 `double-click` → `main.show()`；任务要求左键单击也显示/置前。
/// 右键/中键不产生动作（右键留给菜单，与原版一致）。
pub fn click_action(
    button: MouseButton,
    button_state: MouseButtonState,
    double_click: bool,
) -> Option<TrayAction> {
    if button != MouseButton::Left {
        return None;
    }
    if double_click || button_state == MouseButtonState::Up {
        Some(TrayAction::OpenMainWindow)
    } else {
        None
    }
}

/// `tray-icon` 事件 → 动作。Windows 双击会先发 Click(Up) 再发 DoubleClick，
/// 两者都归一到 [`TrayAction::OpenMainWindow`]（幂等）。
pub fn action_for_tray_event(event: &TrayIconEvent) -> Option<TrayAction> {
    match event {
        TrayIconEvent::Click {
            button,
            button_state,
            ..
        } => click_action(*button, *button_state, false),
        TrayIconEvent::DoubleClick { button, .. } => {
            click_action(*button, MouseButtonState::Up, true)
        }
        _ => None,
    }
}

/// 托盘句柄：持有原生托盘图标与命令接收端。
///
/// `Drop` 时 `TrayIcon` 会 `Shell_NotifyIcon(NIM_DELETE)`，对应原版
/// `tray?.destroy()`（`index.ts:282`）。
pub struct Tray {
    /// 只用于保持托盘图标存活；字段名带 `_` 避免 dead_code。
    _icon: TrayIcon,
    commands: Receiver<TrayAction>,
    /// 「显示/隐藏悬浮球」动态菜单项（文案随设置更新）。
    floatball_item: MenuItem,
}

impl Tray {
    /// 创建系统托盘。
    ///
    /// 必须在 eframe 主线程、且事件循环已启动后调用（本栈在交互模式首帧
    /// `ShellApp::logic` 里调用）：Windows 上 tray-icon 的隐藏窗口建在调用线程，
    /// 只有该线程的消息泵在转，点击/菜单事件才会被派发。`ctx` 用于事件回调里
    /// `request_repaint()`。
    ///
    /// 失败只返回错误，不 panic：主窗口仍可正常使用（与原版托盘创建失败时
    /// 产品继续运行一致）。
    ///
    /// 注意：Windows 的通知区域由 Explorer 持有。若进程完整性级别低于 Explorer
    /// （例如 exe 位于带 Low mandatory label 的沙盒目录，进程会以 Low IL 运行），
    /// `Shell_NotifyIcon(NIM_ADD)` 会被 UIPI 挡住且 tray-icon 不报错——此时
    /// `install` 仍返回 `Ok`，但托盘不出现。正常安装路径（Program Files/AppData，
    /// Medium IL）不受影响；详见 `docs/tray-capability-report.md`。
    pub fn install(ctx: egui::Context, floatball_visible: bool) -> Result<Self, String> {
        let (menu, floatball_item) = build_menu_with_floatball(floatball_visible)?;
        let (rgba, width, height) =
            decode_icon(BRAND_ICON_32_PNG).map_err(|error| format!("托盘图标解码失败: {error}"))?;
        let icon = Icon::from_rgba(rgba, width, height)
            .map_err(|error| format!("托盘图标 HICON 创建失败: {error}"))?;
        let tray_icon = TrayIconBuilder::new()
            .with_icon(icon)
            .with_tooltip(TRAY_TOOLTIP)
            .with_menu(Box::new(menu))
            // 原版左键单击不是菜单（Electron 左键只触发 click 事件）；
            // tray-icon 默认 `menu_on_left_click = true`，必须关掉才能拿到左键点击。
            .with_menu_on_left_click(false)
            .build()
            .map_err(|error| format!("托盘图标创建失败: {error}"))?;
        let (sender, commands) = mpsc::channel();
        install_handlers(ctx, sender);
        Ok(Self {
            _icon: tray_icon,
            commands,
            floatball_item,
        })
    }

    /// 更新「显示/隐藏悬浮球」菜单文案（托盘菜单已打开时也生效）。
    pub fn set_floatball_visible(&self, visible: bool) {
        self.floatball_item.set_text(floatball_menu_label(visible));
    }

    /// 取出自上次调用以来累计的命令（非阻塞）。
    pub fn drain(&self) -> Vec<TrayAction> {
        self.commands.try_iter().collect()
    }

    /// 通知区域里该图标的矩形；`None` = 未注册/不可见。
    ///
    /// 用于启动后自检：Windows 下若进程完整性级别低于 Explorer（例如 exe 位于
    /// Low mandatory label 的沙盒目录），`Shell_NotifyIcon(NIM_ADD)` 会被 UIPI
    /// 挡掉而 tray-icon 不报错——此时启动自检能如实提示。
    pub fn rect(&self) -> Option<tray_icon::Rect> {
        self._icon.rect()
    }
}

/// 注册全局托盘/菜单事件处理器（进程内只能注册一次；eframe 只创建一个托盘）。
fn install_handlers(ctx: egui::Context, sender: Sender<TrayAction>) {
    let tray_sender = sender.clone();
    let tray_ctx = ctx.clone();
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if let Some(action) = action_for_tray_event(&event) {
            let _ = tray_sender.send(action);
            tray_ctx.request_repaint();
        }
    }));
    let menu_sender = sender;
    let menu_ctx = ctx;
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        if let Some(action) = action_for_menu_id(event.id.as_ref()) {
            let _ = menu_sender.send(action);
            menu_ctx.request_repaint();
        }
    }));
}

/// 按 [`TRAY_MENU`] 构建原生菜单（上游 4 项模板；单测与一致性对照用）。
#[cfg(test)]
fn build_menu() -> Result<Menu, String> {
    let menu = Menu::new();
    for entry in TRAY_MENU {
        append_entry(&menu, entry)?;
    }
    Ok(menu)
}

/// 构建带「显示/隐藏悬浮球」动态项的原生菜单（返回菜单与动态项句柄）。
///
/// 上游 `index.ts:589` 的托盘模板只有 4 项；悬浮球联动是任务新增的扩展：
/// 动态项紧跟在「打开 TooDesktop」之后，其余顺序/文案与上游一致。
fn build_menu_with_floatball(visible: bool) -> Result<(Menu, MenuItem), String> {
    let menu = Menu::new();
    let mut floatball_item = None;
    for entry in TRAY_MENU {
        append_entry(&menu, entry)?;
        if matches!(
            entry,
            TrayMenuEntry::Item {
                id: "tray.open",
                ..
            }
        ) {
            let item =
                MenuItem::with_id(FLOATBALL_MENU_ID, floatball_menu_label(visible), true, None);
            menu.append(&item)
                .map_err(|error| format!("托盘菜单项「悬浮球」创建失败: {error}"))?;
            floatball_item = Some(item);
        }
    }
    let floatball_item = floatball_item
        .ok_or_else(|| "托盘菜单缺少「打开 TooDesktop」，无法插入悬浮球项".to_string())?;
    Ok((menu, floatball_item))
}

fn append_entry(menu: &Menu, entry: &TrayMenuEntry) -> Result<(), String> {
    match entry {
        TrayMenuEntry::Item { id, label, .. } => {
            menu.append(&MenuItem::with_id(*id, *label, true, None))
                .map_err(|error| format!("托盘菜单项「{label}」创建失败: {error}"))?;
        }
        TrayMenuEntry::Separator => {
            menu.append(&PredefinedMenuItem::separator())
                .map_err(|error| format!("托盘分隔符创建失败: {error}"))?;
        }
    }
    Ok(())
}

/// PNG → 未预乘 RGBA + 尺寸。托盘图标必须能解码，否则视为打包错误。
fn decode_icon(png: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let image = image::load_from_memory(png)
        .map_err(|error| format!("PNG 解码失败: {error}"))?
        .to_rgba8();
    let (width, height) = image.dimensions();
    Ok((image.into_raw(), width, height))
}

/// 仓库内 `resources/branding/` 目录（测试/验证用；发布物不依赖该路径）。
pub fn branding_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources/branding")
}

/// `include_bytes!` 与仓库文件的一致性结果（源资产证明）。
#[derive(Debug, Clone)]
pub struct EmbeddedIconCheck {
    /// 仓库内 `icon-32.png` 的路径。
    pub path: PathBuf,
    /// 文件字节数。
    pub bytes: usize,
    /// `include_bytes!` 与文件是否逐字节相同。
    pub identical: bool,
    /// 编译期嵌入字节的 SHA-256。
    pub sha256_embedded: String,
    /// 仓库文件字节的 SHA-256。
    pub sha256_file: String,
}

/// ① 证明托盘图标 `include_bytes!` 与 `resources/branding/icon-32.png` 同源。
pub fn embedded_icon_check() -> Result<EmbeddedIconCheck, String> {
    let path = branding_dir().join("icon-32.png");
    let file =
        std::fs::read(&path).map_err(|error| format!("读取 {} 失败: {error}", path.display()))?;
    Ok(EmbeddedIconCheck {
        bytes: file.len(),
        identical: file == BRAND_ICON_32_PNG,
        sha256_embedded: sha256_hex(BRAND_ICON_32_PNG),
        sha256_file: sha256_hex(&file),
        path,
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

// ---------------------------------------------------------------------------
// ICO 帧提取与逐像素对比（Windows）
// ---------------------------------------------------------------------------

#[cfg(windows)]
pub mod icon_parity {
    //! ② 从原版 `TooDesktop.ico` 提取 32×32 / 16×16 帧，与同族 PNG 做 pxdiff。
    //!
    //! 复用 `src/icon.rs` 的抽取思路（`LoadImageW` 从文件而非 exe 资源取帧），
    //! 再经 `GetIconInfo`/`GetDIBits` 读回 RGBA；另用 `ExtractIconExW` 交叉验证
    //! Windows 能提供的 large(32)/small(16) 帧尺寸。

    use std::ffi::c_void;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};

    use super::{branding_dir, EmbeddedIconCheck, BRAND_ICON_32_PNG};
    use crate::pxdiff;

    const IMAGE_ICON: u32 = 1;
    const LR_LOADFROMFILE: u32 = 0x0010;
    const DIB_RGB_COLORS: u32 = 0;
    const BI_RGB: u32 = 0;

    /// 原版 exe 图标文件（与 `icon.rs` 的 `embed-resource` 同一文件）。
    pub const ICO_FILE: &str = "TooDesktop.ico";
    /// 32×32 品牌 PNG（原版托盘同源）。
    pub const ICON_32: &str = "icon-32.png";
    /// 16×16 品牌 PNG（ICO 小帧同族校验）。
    pub const ICON_16: &str = "icon-16.png";

    #[repr(C)]
    #[derive(Default)]
    #[allow(dead_code)] // 字段由 Win32 写入/读取，Rust 侧只取颜色位图句柄。
    struct IconInfo {
        f_icon: i32,
        x_hotspot: u32,
        y_hotspot: u32,
        hbm_mask: isize,
        hbm_color: isize,
    }

    #[repr(C)]
    #[derive(Default)]
    #[allow(dead_code)] // Win32 BITMAP 布局；只读 bm_width/bm_height/bm_bits_pixel。
    struct Bitmap {
        bm_type: i32,
        bm_width: i32,
        bm_height: i32,
        bm_width_bytes: i32,
        bm_planes: u16,
        bm_bits_pixel: u16,
        bm_bits: *mut c_void,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct BitmapInfoHeader {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    #[allow(dead_code)] // BITMAPINFO 尾部 RGBQUAD 占位（32bpp 不使用调色板）。
    struct RgbQuad {
        blue: u8,
        green: u8,
        red: u8,
        reserved: u8,
    }

    #[repr(C)]
    struct BitmapInfo {
        header: BitmapInfoHeader,
        colors: [RgbQuad; 1],
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn LoadImageW(
            hinst: *mut c_void,
            name: *const u16,
            ty: u32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> isize;
        fn GetIconInfo(hicon: isize, info: *mut IconInfo) -> i32;
        fn DestroyIcon(hicon: isize) -> i32;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ExtractIconExW(
            file: *const u16,
            index: i32,
            large: *mut isize,
            small: *mut isize,
            icons: u32,
        ) -> u32;
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        // 与 `capture.rs` 的同类声明保持同一签名，避免 `clashing_extern_declarations`。
        fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
        fn DeleteDC(hdc: *mut c_void) -> i32;
        fn GetObjectW(handle: isize, count: i32, out: *mut c_void) -> i32;
        fn GetDIBits(
            hdc: *mut c_void,
            hbm: isize,
            start: u32,
            lines: u32,
            bits: *mut c_void,
            info: *mut BitmapInfo,
            usage: u32,
        ) -> i32;
        fn DeleteObject(handle: *mut c_void) -> i32;
    }

    /// 从 ICO 取出的位图帧（未预乘 RGBA，行序自上而下）。
    #[derive(Debug, Clone)]
    pub struct IconFrame {
        /// 宽（像素）。
        pub width: u32,
        /// 高（像素）。
        pub height: u32,
        /// RGBA8，长度 = width × height × 4。
        pub rgba: Vec<u8>,
        /// alpha 来源：`dib-alpha`（32bpp 位图自带 alpha）/ `and-mask`（回退）。
        pub alpha_source: &'static str,
    }

    impl IconFrame {
        /// 转 `image::RgbaImage`（供 pxdiff）。
        pub fn to_image(&self) -> image::RgbaImage {
            image::RgbaImage::from_raw(self.width, self.height, self.rgba.clone())
                .expect("帧 RGBA 长度与尺寸一致")
        }
    }

    /// 一组 PNG ↔ ICO 帧的 pxdiff 结果。
    #[derive(Debug, Clone)]
    pub struct FrameCheck {
        /// 帧来源（`LoadImageW 32x32` / `ExtractIconExW large` 等）。
        pub label: String,
        /// 对比的 PNG 路径。
        pub png: PathBuf,
        /// PNG 尺寸。
        pub png_size: (u32, u32),
        /// ICO 帧尺寸。
        pub ico_size: (u32, u32),
        /// ICO 帧 alpha 来源。
        pub alpha_source: &'static str,
        /// 容差 0 的差异像素数。
        pub diff_pixels: u64,
        /// 总像素数。
        pub total_pixels: u64,
        /// 容差 0 的差异占比（0.0 ~ 1.0）。
        pub diff_ratio: f64,
        /// 全通道最大绝对差。
        pub max_channel_delta: u8,
        /// 容差 ±2 的差异像素数。
        pub diff_pixels_threshold2: u64,
        /// PNG alpha ≥ 16 的差异像素数（排除近乎透明的边缘/隐藏像素）。
        pub diff_pixels_alpha_ge16: u64,
        /// PNG alpha ≥ 16 的像素上的全通道最大绝对差。
        pub max_channel_delta_alpha_ge16: u8,
        /// PNG 完全不透明（alpha = 255）的差异像素数。
        pub diff_pixels_opaque: u64,
        /// PNG 完全不透明像素上的全通道最大绝对差。
        pub max_channel_delta_opaque: u8,
        /// alpha 通道不同的像素数。
        pub alpha_diff_pixels: u64,
    }

    impl FrameCheck {
        /// 单行报告（数值给 docs/tray-capability-report.md 引用）。
        pub fn summary(&self) -> String {
            format!(
                "{} vs {}: png={}x{} ico={}x{} alpha={} diff={}/{} ({:.2}%) max_delta={} diff_thr2={} | alpha>=16: diff={} max_delta={} | alpha=255: diff={} max_delta={} | alpha_diff={}",
                self.label,
                self.png.file_name().and_then(|name| name.to_str()).unwrap_or("?"),
                self.png_size.0,
                self.png_size.1,
                self.ico_size.0,
                self.ico_size.1,
                self.alpha_source,
                self.diff_pixels,
                self.total_pixels,
                self.diff_ratio * 100.0,
                self.max_channel_delta,
                self.diff_pixels_threshold2,
                self.diff_pixels_alpha_ge16,
                self.max_channel_delta_alpha_ge16,
                self.diff_pixels_opaque,
                self.max_channel_delta_opaque,
                self.alpha_diff_pixels,
            )
        }
    }

    struct OwnedIcon(isize);

    impl Drop for OwnedIcon {
        fn drop(&mut self) {
            if self.0 != 0 {
                // SAFETY: 句柄由本结构独占，来自 LoadImageW/ExtractIconExW。
                unsafe { DestroyIcon(self.0) };
            }
        }
    }

    struct OwnedBitmap(isize);

    impl Drop for OwnedBitmap {
        fn drop(&mut self) {
            if self.0 != 0 {
                // SAFETY: 句柄由本结构独占，来自 GetIconInfo（调用方负责删除）。
                unsafe { DeleteObject(self.0 as *mut c_void) };
            }
        }
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn last_error() -> std::io::Error {
        std::io::Error::last_os_error()
    }

    /// `LoadImageW(IMAGE_ICON, cx, cy, LR_LOADFROMFILE)` 从 .ico 文件取指定尺寸帧。
    ///
    /// 与 `src/icon.rs` 的 `LoadImageW` 相同机制，只是资源从 exe 内嵌改为文件路径
    /// （`LR_LOADFROMFILE`）；`icon.rs` 的生产路径不因此改动。
    pub fn load_ico_frame(ico: &Path, width: u32, height: u32) -> Result<IconFrame, String> {
        if !ico.is_file() {
            return Err(format!("ICO 文件不存在: {}", ico.display()));
        }
        let path = wide(ico);
        // SAFETY: 宽字符串以 NUL 结尾；HICON 立即交给 OwnedIcon。
        let hicon = unsafe {
            LoadImageW(
                std::ptr::null_mut(),
                path.as_ptr(),
                IMAGE_ICON,
                width as i32,
                height as i32,
                LR_LOADFROMFILE,
            )
        };
        if hicon == 0 {
            return Err(format!(
                "LoadImageW({}x{}) 失败: {}",
                width,
                height,
                last_error()
            ));
        }
        let icon = OwnedIcon(hicon);
        let frame = hicon_to_frame(icon.0, &format!("LoadImageW {width}x{height}"))?;
        if (frame.width, frame.height) != (width, height) {
            return Err(format!(
                "LoadImageW 返回 {}x{}，期望 {width}x{height}",
                frame.width, frame.height
            ));
        }
        Ok(frame)
    }

    /// `ExtractIconExW` 从 .ico 取 Windows 的 large(32) / small(16) 帧。
    pub fn extract_icon_ex(ico: &Path) -> Result<(IconFrame, IconFrame), String> {
        if !ico.is_file() {
            return Err(format!("ICO 文件不存在: {}", ico.display()));
        }
        let path = wide(ico);
        let mut large: isize = 0;
        let mut small: isize = 0;
        // SAFETY: 两个 isize 是可写的 HICON 出参；成功后由 OwnedIcon 接管。
        let count = unsafe { ExtractIconExW(path.as_ptr(), 0, &mut large, &mut small, 1) };
        if count == 0 {
            return Err(format!("ExtractIconExW 未提取到图标: {}", last_error()));
        }
        if large == 0 || small == 0 {
            if large != 0 {
                unsafe { DestroyIcon(large) };
            }
            if small != 0 {
                unsafe { DestroyIcon(small) };
            }
            return Err("ExtractIconExW 返回空句柄".into());
        }
        let large_icon = OwnedIcon(large);
        let small_icon = OwnedIcon(small);
        let large_frame = hicon_to_frame(large_icon.0, "ExtractIconExW large")?;
        let small_frame = hicon_to_frame(small_icon.0, "ExtractIconExW small")?;
        Ok((large_frame, small_frame))
    }

    /// HICON → RGBA（`GetIconInfo` + `GetObjectW` + `GetDIBits` 32bpp BI_RGB）。
    ///
    /// 32bpp 图标自带 alpha 时直接用；若 DDB 路径把 alpha 清零，退回用 AND mask
    /// 还原透明位（1 = 透明），并在 `alpha_source` 里如实标注。
    fn hicon_to_frame(hicon: isize, source: &str) -> Result<IconFrame, String> {
        if hicon == 0 {
            return Err(format!("{source}: HICON 为空"));
        }
        let mut info = IconInfo::default();
        // SAFETY: info 是可写出参；hicon 有效（调用方持有）。
        if unsafe { GetIconInfo(hicon, &mut info) } == 0 {
            return Err(format!("{source}: GetIconInfo 失败: {}", last_error()));
        }
        if info.hbm_color == 0 {
            return Err(format!("{source}: 图标没有颜色位图"));
        }
        // hbmMask/hbmColor 由 GetIconInfo 返回，调用方负责 DeleteObject。
        let mask = OwnedBitmap(info.hbm_mask);
        let _color = OwnedBitmap(info.hbm_color);

        let mut bitmap = Bitmap::default();
        // SAFETY: BITMAP 出参大小正确；句柄来自 GetIconInfo。
        let got = unsafe {
            GetObjectW(
                info.hbm_color,
                size_of::<Bitmap>() as i32,
                &mut bitmap as *mut Bitmap as *mut c_void,
            )
        };
        if got == 0 {
            return Err(format!("{source}: GetObjectW 失败: {}", last_error()));
        }
        let (width, height) = (bitmap.bm_width, bitmap.bm_height);
        if width <= 0 || height <= 0 {
            return Err(format!("{source}: 位图尺寸非法 {width}x{height}"));
        }
        if bitmap.bm_bits_pixel != 32 {
            return Err(format!(
                "{source}: 位深 {} != 32，无法按 32bpp 读回",
                bitmap.bm_bits_pixel
            ));
        }

        let mut rgba = read_color_bits(info.hbm_color, width, height, source)?;
        let alpha_source = if rgba.chunks_exact(4).all(|pixel| pixel[3] == 0) {
            apply_mask_alpha(mask.0, &mut rgba, width as usize, height as usize, source)?;
            "and-mask"
        } else {
            "dib-alpha"
        };

        Ok(IconFrame {
            width: width as u32,
            height: height as u32,
            rgba,
            alpha_source,
        })
    }

    /// 32bpp BI_RGB → RGBA（GetDIBits 返回 BGRA、自上而下）。
    fn read_color_bits(
        hbm: isize,
        width: i32,
        height: i32,
        source: &str,
    ) -> Result<Vec<u8>, String> {
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let mut bmi = BitmapInfo {
            header: BitmapInfoHeader {
                bi_size: size_of::<BitmapInfoHeader>() as u32,
                bi_width: width,
                bi_height: -height, // 负高度 = 自上而下，和 PNG 行序一致
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: BI_RGB,
                ..BitmapInfoHeader::default()
            },
            colors: [RgbQuad::default()],
        };
        let dc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
        if dc.is_null() {
            return Err(format!(
                "{source}: CreateCompatibleDC 失败: {}",
                last_error()
            ));
        }
        let lines = unsafe {
            GetDIBits(
                dc,
                hbm,
                0,
                height as u32,
                pixels.as_mut_ptr() as *mut c_void,
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        unsafe { DeleteDC(dc) };
        if lines != height {
            return Err(format!(
                "{source}: GetDIBits 返回 {lines} 行，期望 {height}"
            ));
        }
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2); // BGRA → RGBA
        }
        Ok(pixels)
    }

    /// AND mask（1bpp，1 = 透明）→ alpha 0/255。仅在 32bpp alpha 全零时兜底。
    fn apply_mask_alpha(
        hbm_mask: isize,
        rgba: &mut [u8],
        width: usize,
        height: usize,
        source: &str,
    ) -> Result<(), String> {
        let stride = width.div_ceil(32) * 4;
        let mut mask = vec![0u8; stride * height];
        let mut bmi = BitmapInfo {
            header: BitmapInfoHeader {
                bi_size: size_of::<BitmapInfoHeader>() as u32,
                bi_width: width as i32,
                bi_height: -(height as i32),
                bi_planes: 1,
                bi_bit_count: 1,
                bi_compression: BI_RGB,
                ..BitmapInfoHeader::default()
            },
            colors: [RgbQuad::default()],
        };
        let dc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
        if dc.is_null() {
            return Err(format!("{source}: CreateCompatibleDC(mask) 失败"));
        }
        let lines = unsafe {
            GetDIBits(
                dc,
                hbm_mask,
                0,
                height as u32,
                mask.as_mut_ptr() as *mut c_void,
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        unsafe { DeleteDC(dc) };
        if lines != height as i32 {
            return Err(format!("{source}: mask GetDIBits 返回 {lines} 行"));
        }
        for y in 0..height {
            for x in 0..width {
                let byte = mask[y * stride + x / 8];
                let transparent = (byte >> (7 - (x % 8))) & 1 == 1;
                rgba[(y * width + x) * 4 + 3] = if transparent { 0 } else { 255 };
            }
        }
        Ok(())
    }

    fn png_path(name: &str) -> PathBuf {
        branding_dir().join(name)
    }

    fn load_png(name: &str) -> Result<image::RgbaImage, String> {
        let path = png_path(name);
        image::open(&path)
            .map_err(|error| format!("读取 PNG {} 失败: {error}", path.display()))
            .map(|image| image.to_rgba8())
    }

    fn compare_frame(
        label: impl Into<String>,
        png_name: &str,
        frame: &IconFrame,
    ) -> Result<FrameCheck, String> {
        let png = load_png(png_name)?;
        let frame_image = frame.to_image();
        if png.dimensions() != frame_image.dimensions() {
            return Err(format!(
                "{}: PNG {} {}x{} vs ICO 帧 {}x{}",
                label.into(),
                png_name,
                png.width(),
                png.height(),
                frame.width,
                frame.height
            ));
        }
        let exact = pxdiff::compare(&png, &frame_image, 0).map_err(|error| error.to_string())?;
        let tolerance2 =
            pxdiff::compare(&png, &frame_image, 2).map_err(|error| error.to_string())?;
        // 透明/近乎透明的边缘像素隐藏 RGB 不显示，按 PNG alpha 分档统计，
        // 避免把 255 的 max_delta（alpha ≤ 15 的像素）误读成可见差异。
        let mut diff_pixels_alpha_ge16 = 0u64;
        let mut max_channel_delta_alpha_ge16 = 0u8;
        let mut diff_pixels_opaque = 0u64;
        let mut max_channel_delta_opaque = 0u8;
        let mut alpha_diff_pixels = 0u64;
        for (source, frame) in png.pixels().zip(frame_image.pixels()) {
            let source = source.0;
            let frame = frame.0;
            if source[3] != frame[3] {
                alpha_diff_pixels += 1;
            }
            let mut max_delta = 0u8;
            for channel in 0..4 {
                max_delta = max_delta.max(source[channel].abs_diff(frame[channel]));
            }
            if source[3] >= 16 && max_delta > 0 {
                diff_pixels_alpha_ge16 += 1;
                max_channel_delta_alpha_ge16 = max_channel_delta_alpha_ge16.max(max_delta);
            }
            if source[3] == 255 && max_delta > 0 {
                diff_pixels_opaque += 1;
                max_channel_delta_opaque = max_channel_delta_opaque.max(max_delta);
            }
        }
        Ok(FrameCheck {
            label: label.into(),
            png: png_path(png_name),
            png_size: (png.width(), png.height()),
            ico_size: (frame.width, frame.height),
            alpha_source: frame.alpha_source,
            diff_pixels: exact.diff_pixels,
            total_pixels: exact.total_pixels,
            diff_ratio: exact.diff_ratio,
            max_channel_delta: exact.max_channel_delta,
            diff_pixels_threshold2: tolerance2.diff_pixels,
            diff_pixels_alpha_ge16,
            max_channel_delta_alpha_ge16,
            diff_pixels_opaque,
            max_channel_delta_opaque,
            alpha_diff_pixels,
        })
    }

    /// `LoadImageW` 32×32 / 16×16 帧 vs 同族 PNG 的 pxdiff 数值。
    pub fn frame_checks() -> Result<Vec<FrameCheck>, String> {
        let ico = branding_dir().join(ICO_FILE);
        let frames = [
            ("LoadImageW 32x32", ICON_32, 32u32),
            ("LoadImageW 16x16", ICON_16, 16u32),
        ];
        frames
            .into_iter()
            .map(|(label, png, size)| {
                let frame = load_ico_frame(&ico, size, size)?;
                compare_frame(label, png, &frame)
            })
            .collect()
    }

    /// `ExtractIconExW` large/small 帧 vs 同族 PNG 的 pxdiff 数值。
    pub fn extract_icon_ex_checks() -> Result<Vec<FrameCheck>, String> {
        let ico = branding_dir().join(ICO_FILE);
        let (large, small) = extract_icon_ex(&ico)?;
        let mut checks = Vec::new();
        if (large.width, large.height) == (32, 32) {
            checks.push(compare_frame("ExtractIconExW large", ICON_32, &large)?);
        } else {
            return Err(format!(
                "ExtractIconExW large 帧 {}x{}（期望 32x32）",
                large.width, large.height
            ));
        }
        if (small.width, small.height) == (16, 16) {
            checks.push(compare_frame("ExtractIconExW small", ICON_16, &small)?);
        } else {
            return Err(format!(
                "ExtractIconExW small 帧 {}x{}（期望 16x16）",
                small.width, small.height
            ));
        }
        Ok(checks)
    }

    /// 完整图标一致性报告（纯文本）。任何一步失败即返回错误（不伪造数值）。
    pub fn report_text() -> Result<String, String> {
        let embedded = super::embedded_icon_check()?;
        let mut lines = vec![
            "# 托盘图标一致性（Windows · LoadImageW / ExtractIconExW）".to_string(),
            format!(
                "embedded include_bytes!: bytes={} identical_to_file={} sha256={}",
                embedded.bytes, embedded.identical, embedded.sha256_embedded
            ),
            format!(
                "repo {}: sha256={}",
                embedded.path.display(),
                embedded.sha256_file
            ),
        ];
        let mut checks = frame_checks()?;
        checks.extend(extract_icon_ex_checks()?);
        for check in &checks {
            lines.push(check.summary());
        }
        Ok(lines.join("\n") + "\n")
    }

    /// 把图标一致性报告写到文件（CLI `--tray-icon-parity <out.txt>`）。
    pub fn write_report(path: &Path) -> Result<(), String> {
        let text = report_text()?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("创建报告目录 {} 失败: {error}", parent.display()))?;
            }
        }
        std::fs::write(path, text).map_err(|error| format!("写入 {} 失败: {error}", path.display()))
    }

    /// 供测试/报告引用：内嵌字节一致性（同 [`super::embedded_icon_check`]）。
    pub fn embedded_check() -> Result<EmbeddedIconCheck, String> {
        super::embedded_icon_check()
    }

    /// 内嵌源 PNG（避免调用方重新 `include_bytes!`）。
    pub fn embedded_png() -> &'static [u8] {
        BRAND_ICON_32_PNG
    }
}

#[cfg(not(windows))]
pub mod icon_parity {
    //! 非 Windows 没有 Win32 ICO 帧提取；报告入口返回明确错误。

    use std::path::Path;

    /// 非 Windows：返回「仅 Windows」错误。
    pub fn report_text() -> Result<String, String> {
        Err("ICO 帧提取对比仅 Windows 可用".into())
    }

    /// 非 Windows：返回「仅 Windows」错误。
    pub fn write_report(_path: &Path) -> Result<(), String> {
        report_text().map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item_labels() -> Vec<Option<&'static str>> {
        TRAY_MENU
            .iter()
            .map(|entry| match entry {
                TrayMenuEntry::Item { label, .. } => Some(*label),
                TrayMenuEntry::Separator => None,
            })
            .collect()
    }

    #[test]
    fn tooltip_matches_original() {
        // index.ts:589 `tray.setToolTip('TooDesktop')`
        assert_eq!(TRAY_TOOLTIP, "TooDesktop");
    }

    #[test]
    fn menu_matches_original_tray_template() {
        // index.ts:589：打开 TooDesktop / 结束当前演出 / ─ / 退出
        assert_eq!(
            item_labels(),
            vec![
                Some("打开 TooDesktop"),
                Some("结束当前演出"),
                None,
                Some("退出"),
            ]
        );
        assert_eq!(TRAY_MENU.len(), 4);
    }

    #[test]
    fn menu_ids_are_unique_and_map_to_expected_actions() {
        let mut ids = Vec::new();
        for entry in TRAY_MENU {
            if let TrayMenuEntry::Item { id, action, .. } = entry {
                assert!(!ids.contains(id), "菜单 id 重复: {id}");
                ids.push(*id);
                assert_eq!(action_for_menu_id(id), Some(*action));
            }
        }
        assert_eq!(
            action_for_menu_id("tray.open"),
            Some(TrayAction::OpenMainWindow)
        );
        assert_eq!(
            action_for_menu_id("tray.cancel-show"),
            Some(TrayAction::CancelShow)
        );
        assert_eq!(action_for_menu_id("tray.quit"), Some(TrayAction::Quit));
        assert_eq!(action_for_menu_id("tray.unknown"), None);
    }

    #[test]
    fn floatball_menu_is_dynamic_extension_next_to_open() {
        // 任务要求「托盘菜单可切换悬浮球显示」；文案与右侧悬浮球面板/设置一致。
        assert_eq!(floatball_menu_label(true), "隐藏悬浮球");
        assert_eq!(floatball_menu_label(false), "显示悬浮球");
        assert_eq!(
            action_for_menu_id(FLOATBALL_MENU_ID),
            Some(TrayAction::ToggleFloatBall)
        );
        let (menu, item) = build_menu_with_floatball(true).expect("菜单可构建（无窗口）");
        assert_eq!(item.text(), "隐藏悬浮球");
        let (menu_hidden, item_hidden) =
            build_menu_with_floatball(false).expect("菜单可构建（无窗口）");
        assert_eq!(item_hidden.text(), "显示悬浮球");
        item.set_text(floatball_menu_label(false));
        assert_eq!(item.text(), "显示悬浮球");
        drop(menu);
        drop(menu_hidden);
    }

    #[test]
    fn click_mapping_matches_original_and_task_requirement() {
        use MouseButton::{Left, Middle, Right};
        use MouseButtonState::{Down, Up};

        // 左键单击（抬起）→ 显示/置前（任务要求；原版左键无动作）。
        assert_eq!(
            click_action(Left, Up, false),
            Some(TrayAction::OpenMainWindow)
        );
        // 左键双击 → 显示/置前（原版 `tray.on('double-click')`）。
        assert_eq!(
            click_action(Left, Up, true),
            Some(TrayAction::OpenMainWindow)
        );
        // 按下边沿不重复触发；右键/中键不动作（右键留给菜单）。
        assert_eq!(click_action(Left, Down, false), None);
        assert_eq!(click_action(Right, Up, false), None);
        assert_eq!(click_action(Right, Up, true), None);
        assert_eq!(click_action(Middle, Up, false), None);
    }

    #[test]
    fn embedded_tray_icon_is_byte_identical_to_repo_asset() {
        let check = embedded_icon_check().expect("仓库内 resources/branding/icon-32.png 可读");
        assert!(
            check.identical,
            "include_bytes! 与 icon-32.png 必须逐字节相同"
        );
        assert_eq!(check.sha256_embedded, check.sha256_file);
        assert_eq!(check.bytes, BRAND_ICON_32_PNG.len());
        assert!(!check.sha256_embedded.is_empty());
    }

    #[test]
    fn tray_icon_decodes_to_original_32x32_rgba() {
        let (rgba, width, height) = decode_icon(BRAND_ICON_32_PNG).expect("托盘图标 PNG 可解码");
        assert_eq!((width, height), (32, 32));
        assert_eq!(rgba.len(), 32 * 32 * 4);
        // 品牌图不是空图：存在完全不透明与完全透明像素。
        assert!(rgba.chunks_exact(4).any(|pixel| pixel[3] == 255));
        assert!(rgba.chunks_exact(4).any(|pixel| pixel[3] == 0));
    }

    #[test]
    fn tray_icon_hicon_is_constructible_from_decoded_png() {
        // 走与 `Tray::install` 相同的 `Icon::from_rgba` 路径（只创建 HICON，不建托盘、不弹窗）。
        let (rgba, width, height) = decode_icon(BRAND_ICON_32_PNG).unwrap();
        let icon = Icon::from_rgba(rgba, width, height);
        assert!(icon.is_ok(), "32×32 RGBA 必须能创建托盘 HICON");
    }

    #[cfg(windows)]
    #[test]
    fn native_menu_builds_upstream_items() {
        // 只 CreatePopupMenu/AppendMenu，不弹出、不创建窗口。
        let menu = build_menu().expect("托盘菜单可创建");
        let items = menu.items();
        assert_eq!(items.len(), 4);
        assert_eq!(
            items[0].as_menuitem().map(|item| item.text()),
            Some("打开 TooDesktop".to_string())
        );
        assert_eq!(
            items[1].as_menuitem().map(|item| item.text()),
            Some("结束当前演出".to_string())
        );
        assert!(
            items[2].as_predefined_menuitem().is_some(),
            "第三项是分隔符"
        );
        assert_eq!(
            items[3].as_menuitem().map(|item| item.text()),
            Some("退出".to_string())
        );
    }

    #[cfg(windows)]
    #[test]
    fn ico_frames_match_brand_pngs_within_measured_baseline() {
        let checks = icon_parity::frame_checks().expect("ICO 帧可提取");
        println!("{}", icon_parity::report_text().expect("报告可生成"));
        assert_eq!(checks.len(), 2);

        let wide = &checks[0];
        assert_eq!(wide.ico_size, (32, 32));
        assert_eq!(wide.png_size, (32, 32));
        // ICO 32 帧与独立 icon-32.png 都是 256 帧的 Lanczos3 缩小；既有实测
        // docs/pixel-ref/icon-parity-report.md 为 269/1024。给出回归上界。
        // 完全不透明像素最大只差 2/通道（重采样舍入），无结构性差异。
        assert!(
            wide.diff_pixels <= 320,
            "32 帧差异 {} 超出实测上界（{}）",
            wide.diff_pixels,
            wide.summary()
        );
        assert!(wide.diff_ratio < 0.35, "{}", wide.summary());
        assert!(
            wide.diff_pixels_opaque <= 180 && wide.max_channel_delta_opaque <= 2,
            "32 帧不透明区差异超出实测上界（{}）",
            wide.summary()
        );
        assert!(
            wide.diff_pixels_alpha_ge16 <= 270 && wide.max_channel_delta_alpha_ge16 <= 24,
            "32 帧 alpha>=16 区差异超出实测上界（{}）",
            wide.summary()
        );

        let small = &checks[1];
        assert_eq!(small.ico_size, (16, 16));
        assert_eq!(small.png_size, (16, 16));
        assert!(
            small.diff_pixels <= 120,
            "16 帧差异 {} 超出实测上界（{}）",
            small.diff_pixels,
            small.summary()
        );
        assert!(
            small.diff_pixels_opaque <= 60 && small.max_channel_delta_opaque <= 1,
            "16 帧不透明区差异超出实测上界（{}）",
            small.summary()
        );
        assert!(
            small.max_channel_delta_alpha_ge16 <= 14,
            "16 帧 alpha>=16 最大差超出实测上界（{}）",
            small.summary()
        );
    }

    #[cfg(windows)]
    #[test]
    fn extract_icon_ex_frames_are_32_and_16() {
        let checks = icon_parity::extract_icon_ex_checks().expect("ExtractIconExW 帧可提取");
        assert_eq!(checks.len(), 2);
        assert_eq!(checks[0].ico_size, (32, 32));
        assert_eq!(checks[1].ico_size, (16, 16));
        assert!(checks[0].diff_pixels <= 320, "{}", checks[0].summary());
        assert!(checks[1].diff_pixels <= 120, "{}", checks[1].summary());
        // 两种 API 从同一 ICO 取出的帧必须逐像素一致（提取路径自洽）。
        let loadimage = icon_parity::frame_checks().expect("LoadImageW 帧可提取");
        for (extract, load) in checks.iter().zip(loadimage.iter()) {
            assert_eq!(extract.diff_pixels, load.diff_pixels);
            assert_eq!(extract.max_channel_delta, load.max_channel_delta);
            assert_eq!(extract.alpha_diff_pixels, load.alpha_diff_pixels);
        }
    }
}
