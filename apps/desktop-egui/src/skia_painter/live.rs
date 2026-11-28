//! 把 Skia GPU（Ganesh/GL）整屏绘制接进 eframe/glow 的帧循环。
//!
//! 挂法（`docs/skia-canvas-report.md` §6.2）：复用 eframe 已创建的 GL 上下文（不新建窗口），
//! 每帧用 **FBO 0** 包一个 `SkSurface`，在 egui 的 [`egui::PaintCallback`] 里画完整屏，
//! 画完 `flush_and_submit()` 并把 GL 纹理绑定交还 egui。egui 仍负责窗口/输入/布局与
//! `PaintCallback` 的裁剪矩形（本屏没有可交互控件，布局就是整窗）。
//!
//! 关键点：
//! 1. **GL 状态**：egui_glow 每帧会改 viewport/scissor/blend/纹理绑定；Skia 侧每帧画之前
//!    用 `DirectContext::reset(None)` 让 Ganesh 丢弃缓存的 GL 状态，画完
//!    `reset_gl_texture_bindings()`（见 §6.2 要点 1）。
//! 2. **坐标系**：FBO 0 是 GL 的 bottom-left 原点；`SurfaceOrigin::BottomLeft` 让 Skia 的
//!    y 向下与 egui 一致（`canvas_y=0` 在窗口顶部）。
//! 3. **DPI**：`Painter` 的 dpi = `pixels_per_point`（125% = 1.25），几何仍用 CSS px。
//! 4. **回退**：`make_gl` 失败时记录错误后不再尝试（屏幕保持空白），错误可由调用方读取；
//!    不使用 egui 画笔兜底（避免同一屏两套绘制）。
//! 5. **线程与 Drop 顺序**：`egui_glow::CallbackFn` 要求 `Send + Sync`，而 skia-safe 0.153 的
//!    `DirectContext` **不是 Send**。因此 `SkiaLive` 不放 `Mutex`，而是放在**渲染线程的
//!    thread-local 会话表**里，回调只捕获 `u64` 会话 id（满足 Send+Sync，且结构上保证
//!    Skia 对象只在拥有 GL 上下文的那个线程被碰）。会话在
//!    [`SkiaHost::shutdown`]（eframe `on_exit` / `Drop`）里显式销毁——`DirectContext`
//!    必须先于 GL 上下文析构（否则 Ganesh 释放纹理时没有 current context，进程会挂死）。

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use eframe::egui;
use eframe::egui_glow;
use skia_safe::{gpu, AlphaType, ColorType, ImageInfo, SurfaceProps};

use super::painter::Painter;

/// 一屏的 Skia 绘制函数：入参是绑好画布/DPI 的画笔，内部一律用逻辑像素（CSS px）。
pub type ScreenDraw = for<'a, 'b> fn(&'a mut Painter<'b>);

/// 复用 eframe GL 上下文的 Skia 绘制会话（每帧一个 `SkSurface`）。
pub struct SkiaLive {
    ctx: gpu::DirectContext,
    props: SurfaceProps,
    frames: u64,
}

impl SkiaLive {
    /// 用当前线程的 WGL 上下文建 `GrDirectContext`（必须在 GL 上下文 current 时调用）。
    pub fn new() -> Result<Self, String> {
        crate::mem_profile::log("SkiaLive::new begin");
        let interface = gpu::interfaces::make_win()
            .or_else(gpu::gl::Interface::new_native)
            .ok_or_else(|| {
                "Skia GL 接口创建失败（wglGetProcAddress/opengl32 加载失败）".to_string()
            })?;
        if !interface.validate() {
            return Err("Skia GL 接口 validate() 失败（当前上下文缺少必需的 GL 入口）".into());
        }
        let options = gl_context_options();
        let ctx = gpu::direct_contexts::make_gl(interface, options.as_ref())
            .ok_or_else(|| "GrDirectContext::MakeGL 失败（Skia 拒绝该 GL 上下文）".to_string())?;
        crate::mem_profile::log("SkiaLive::new done (DirectContext)");
        Ok(Self {
            ctx,
            props: super::gpu::surface_props(),
            frames: 0,
        })
    }

    /// 已绘制的帧数（截图模式等确定性/进度诊断用）。
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// 把一帧画进窗口默认帧缓冲（FBO 0）。
    ///
    /// `width_px`/`height_px` 为窗口客户区设备像素；`dpi` = `pixels_per_point`。
    /// 屏幕绘制函数使用**绝对 CSS 坐标**（画布就是整窗），不做任何画布平移。
    pub fn draw_frame<F>(
        &mut self,
        width_px: i32,
        height_px: i32,
        dpi: f32,
        draw: F,
    ) -> Result<(), String>
    where
        F: FnOnce(&mut Painter),
    {
        if width_px <= 0 || height_px <= 0 {
            return Err(format!("窗口设备像素尺寸非法: {width_px}x{height_px}"));
        }
        let first = self.frames == 0;
        if first {
            crate::mem_profile::log("draw_frame begin");
        }
        // egui_glow 改过 GL 状态：让 Ganesh 下一帧重新设置（viewport/scissor/blend/纹理）。
        self.ctx.reset(None);

        let info = gpu::gl::FramebufferInfo {
            fboid: 0,
            format: gpu::gl::Format::RGBA8.into(),
            protected: gpu::Protected::No,
        };
        let rt = gpu::backend_render_targets::make_gl((width_px, height_px), 0, 0, info);
        let mut surface = gpu::surfaces::wrap_backend_render_target(
            &mut self.ctx,
            &rt,
            gpu::SurfaceOrigin::BottomLeft,
            ColorType::RGBA8888,
            None,
            Some(&self.props),
        )
        .ok_or_else(|| format!("wrap_backend_render_target 失败（{width_px}x{height_px}）"))?;
        {
            let canvas = surface.canvas();
            let mut p = Painter::new(canvas, dpi);
            draw(&mut p);
        }
        self.ctx.flush_and_submit();
        // 交还 GL 纹理绑定：下一段 egui 绘制会 bind 自己的纹理。
        self.ctx.reset_gl_texture_bindings();
        self.frames += 1;
        if first {
            let usage = self.ctx.resource_cache_usage();
            crate::mem_profile::log(&format!(
                "draw_frame done (resource cache {} res / {:.2} MiB, purgeable {:.2} MiB; font cache {:.2} MiB / {} glyphs)",
                usage.resource_count,
                usage.resource_bytes as f64 / (1024.0 * 1024.0),
                self.ctx.resource_cache_purgeable_bytes() as f64 / (1024.0 * 1024.0),
                skia_safe::graphics::font_cache_used() as f64 / (1024.0 * 1024.0),
                skia_safe::graphics::font_cache_count_used()
            ));
        }
        Ok(())
    }

    /// 在**同一个** Ganesh `DirectContext` 上离屏渲染悬浮球帧（RGBA premultiplied）。
    ///
    /// 只由主窗口渲染线程的 `PaintCallback` 调用（GL 上下文 current）。`size` 是设备像素
    /// 边长，`dpi` 用于把 56 CSS 球的几何放大到物理像素。渲染完恢复 GL 纹理绑定，
    /// 不干扰后续 egui 绘制。
    pub fn render_orb_offscreen(
        &mut self,
        size: i32,
        dpi: f32,
    ) -> Result<(u32, u32, Vec<u8>), String> {
        if size <= 0 {
            return Err(format!("悬浮球帧尺寸非法: {size}"));
        }
        crate::mem_profile::log("floatball orb offscreen begin");
        self.ctx.reset(None);
        let info = ImageInfo::new((size, size), ColorType::RGBA8888, AlphaType::Premul, None);
        let mut surface = gpu::surfaces::render_target(
            &mut self.ctx,
            gpu::Budgeted::Yes,
            &info,
            0,
            gpu::SurfaceOrigin::TopLeft,
            Some(&self.props),
            None,
            None,
        )
        .ok_or_else(|| format!("悬浮球离屏 render_target 创建失败（{size}x{size}）"))?;
        crate::mem_profile::log("floatball orb offscreen surface ready");
        crate::floating_ball_window::render::draw_orb_window(surface.canvas(), dpi, None);
        self.ctx.flush_and_submit();
        crate::mem_profile::log("floatball orb offscreen drawn");
        let (width, height, rgba) = super::gpu::read_rgba(&mut surface)?;
        crate::mem_profile::log("floatball orb offscreen read back");
        drop(surface);
        self.ctx.reset_gl_texture_bindings();
        Ok((width as u32, height as u32, rgba))
    }
}

/// Ganesh GL 上下文选项：关闭 GPU 字形图集缓存。
///
/// 十个目标屏是**静态单帧**界面，一屏最多约 1000 个不同字形；Skia 默认会为
/// LCD 文本分配 8 MiB（可多张）字形图集纹理，在 125% DPI 下常驻约 16 MiB。
/// 把 `glyph_cache_texture_maximum_bytes` 设为 0 后 Skia 不再保留字形图集，
/// 实测内存少 16 MiB，而十个屏幕的截图与 `--skia-card` 逐像素不变
/// （见 `docs/memory-profile-report.md`）；代价是每次重绘重新光栅化字形。
///
/// `TOO_MEM_GLYPH_CACHE_MB=<n>` 可恢复图集上限（诊断/对比用）。
fn gl_context_options() -> Option<gpu::ContextOptions> {
    let glyph_mb = std::env::var("TOO_MEM_GLYPH_CACHE_MB")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    let mut options = gpu::ContextOptions::default();
    options.glyph_cache_texture_maximum_bytes = glyph_mb.saturating_mul(1024 * 1024);
    options.allow_multiple_glyph_cache_textures =
        skia_safe::gpu::ganesh::context_options::Enable::No;
    Some(options)
}

#[derive(Default)]
struct Session {
    live: Option<SkiaLive>,
    error: Option<String>,
    frames: u64,
}

thread_local! {
    /// 渲染线程的 Skia 会话表（`SkiaLive` 不是 Send，只能留在创建它的线程）。
    static SESSIONS: RefCell<HashMap<u64, Session>> = RefCell::new(HashMap::new());
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn with_session<R>(id: u64, f: impl FnOnce(&mut Session) -> R) -> Option<R> {
    SESSIONS.with(|s| s.borrow_mut().get_mut(&id).map(f))
}

/// 整屏 Skia 绘制的挂载点。
///
/// 只保存会话 id（`u64`）与「是否整窗」标志，因此 `Clone + Send + Sync`；真正的 `SkiaLive`
/// 在渲染线程的 thread-local 里（见模块文档第 5 点）。
#[derive(Clone, Debug)]
pub struct SkiaHost {
    id: u64,
    /// 截图模式（无开发面板）：回调矩形 = 整窗；否则 = 中央面板内容区。
    full_window: bool,
}

impl Default for SkiaHost {
    fn default() -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        SESSIONS.with(|s| {
            s.borrow_mut().insert(id, Session::default());
        });
        Self {
            id,
            full_window: false,
        }
    }
}

impl SkiaHost {
    /// 截图模式（无开发面板）用：`PaintCallback` 覆盖整窗，SKia 按绝对 CSS 坐标绘制。
    pub fn full_window() -> Self {
        Self {
            full_window: true,
            ..Self::default()
        }
    }
}

impl SkiaHost {
    /// 为当前帧挂一个覆盖整窗（截图模式）或中央内容区（交互模式）的 Skia 绘制回调。
    ///
    /// - 截图模式必须用 `ctx.content_rect()`：`CentralPanel` 有 8 点内边距，`ui.max_rect()` 是
    ///   `(8,8)-(WW-8,HH-8)`，拿它当回调矩形会把整屏内容平移 8 点（实测 2000×1250 截图整体
    ///   错位 +10 物理像素、pxdiff 9.12%）。屏幕绘制用**绝对 CSS 坐标**，回调矩形必须是整窗。
    /// - 交互模式用 `ui.max_rect()`：GL viewport 裁到开发面板之外的中央区，Skia 仍按绝对
    ///   CSS 坐标绘制（超出部分被 viewport 裁掉），与 egui 画笔版被 `clip_rect` 裁切的行为一致。
    pub fn paint(&self, ui: &mut egui::Ui, draw: ScreenDraw) {
        self.paint_with(ui, draw);
    }

    /// 同 [`paint`](Self::paint)，但绘制闭包可以携带 `Send + Sync` 的静态状态。
    ///
    /// 聊天页的输入/流式状态用它：每帧把一个小快照 [`Clone`] 进回调，
    /// 在 Skia 渲染线程按绝对 CSS 坐标补画在静态底图之上；空闲态不挂这个回调
    /// （仍走 [`paint`](Self::paint) 的静态屏，像素零变化）。
    pub fn paint_with<F>(&self, ui: &mut egui::Ui, draw: F)
    where
        F: for<'a, 'b> Fn(&'a mut Painter<'b>) + Send + Sync + 'static,
    {
        let rect = if self.full_window {
            ui.ctx().content_rect()
        } else {
            ui.max_rect()
        };
        let id = self.id;
        ui.painter().add(egui::PaintCallback {
            rect,
            callback: Arc::new(egui_glow::CallbackFn::new(move |info, _painter| {
                with_session(id, |st| {
                    if st.live.is_none() {
                        if st.error.is_some() {
                            return; // 已失败过：不再每帧重试
                        }
                        match SkiaLive::new() {
                            Ok(live) => st.live = Some(live),
                            Err(e) => {
                                eprintln!("[skia] Skia GPU 初始化失败，屏幕绘制不可用: {e}");
                                st.error = Some(e);
                                return;
                            }
                        }
                    }
                    let Some(live) = st.live.as_mut() else {
                        return;
                    };
                    let size = info.screen_size_px;
                    if let Err(e) = live.draw_frame(
                        size[0] as i32,
                        size[1] as i32,
                        info.pixels_per_point,
                        |p| draw(p),
                    ) {
                        eprintln!("[skia] 帧绘制失败: {e}");
                        st.error = Some(e);
                        st.live = None;
                        return;
                    }
                    st.frames += 1;
                });
            })),
        });
    }

    /// 在主窗口渲染线程处理悬浮球帧请求：复用**同一个** Ganesh `DirectContext`，
    /// 离屏渲染 70×70 帧后把 BGRA 像素回传给悬浮球窗口线程（见
    /// [`crate::floating_ball_window::OrbBridge`]）。
    ///
    /// 回调只在本帧有请求时挂载；空闲时不增加任何绘制或分配。
    pub fn paint_orb_requests(
        &self,
        ui: &mut egui::Ui,
        bridge: Arc<crate::floating_ball_window::OrbBridge>,
    ) {
        if !bridge.has_pending() {
            return;
        }
        let id = self.id;
        ui.painter().add(egui::PaintCallback {
            rect: ui.ctx().content_rect(),
            callback: Arc::new(egui_glow::CallbackFn::new(move |_info, _painter| {
                for request in bridge.take() {
                    crate::mem_profile::log("floatball orb request callback begin");
                    let result = with_session(
                        id,
                        |st| -> Result<crate::floating_ball_window::render::OrbFrame, String> {
                            if st.live.is_none() {
                                if let Some(error) = st.error.clone() {
                                    return Err(error);
                                }
                                match SkiaLive::new() {
                                    Ok(live) => st.live = Some(live),
                                    Err(error) => {
                                        st.error = Some(error.clone());
                                        return Err(error);
                                    }
                                }
                            }
                            let live = st
                                .live
                                .as_mut()
                                .ok_or_else(|| "主窗口 Skia 会话尚未建立".to_string())?;
                            let (width, height, rgba) =
                                live.render_orb_offscreen(request.size, request.dpi)?;
                            Ok(crate::floating_ball_window::render::OrbFrame {
                                width,
                                height,
                                bgra_premul:
                                    crate::floating_ball_window::render::rgba_premul_to_bgra(&rgba),
                            })
                        },
                    )
                    .unwrap_or_else(|| Err("主窗口 Skia 会话尚未建立".to_string()));
                    let _ = request.reply.send(result);
                    crate::mem_profile::log("floatball orb request callback done");
                }
            })),
        });
    }

    /// 初始化/绘制错误（一旦出现即停止尝试；`--screenshot` 用它判定成败）。
    pub fn error(&self) -> Option<String> {
        with_session(self.id, |s| s.error.clone()).flatten()
    }

    /// 已成功绘制的帧数。
    pub fn frames(&self) -> u64 {
        with_session(self.id, |s| s.frames).unwrap_or(0)
    }

    /// 销毁 Skia 会话（必须在 GL 上下文仍 current 时调用，例如 eframe `on_exit`）。
    ///
    /// 幂等；之后的绘制回调成为空操作。**不实现 `Drop`**：`SkiaHost` 会被每个
    /// `PaintCallback` 闭包 clone 一份，若在 `Drop` 里销毁，第一帧结束就会把会话删掉。
    pub fn shutdown(&self) {
        let session = SESSIONS.with(|s| s.borrow_mut().remove(&self.id));
        drop(session); // DirectContext 在此析构（GL 仍存活）
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 没有 GL 上下文时 `SkiaLive::new()` 必须返回可读错误而不是 panic。
    #[test]
    fn new_without_gl_context_reports_error() {
        // 测试进程没有 WGL current context：允许成功（若恰好有）但绝不能 panic。
        let r = SkiaLive::new();
        if let Err(e) = r {
            assert!(!e.is_empty());
        }
    }

    #[test]
    fn host_lifecycle_is_idempotent() {
        let host = SkiaHost::default();
        assert_eq!(host.frames(), 0);
        assert!(host.error().is_none());
        host.shutdown();
        host.shutdown(); // 幂等
        assert_eq!(host.frames(), 0);
    }

    #[test]
    fn host_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<SkiaHost>();
    }
}
