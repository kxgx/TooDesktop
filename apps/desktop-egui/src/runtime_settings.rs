//! 「设置 → 运行方式」屏幕的像素级复刻（`SettingsPage section='companion'` +
//! `TulingSettings part='way'`）。
//!
//! 规范来源：`docs/ui-spec.md` §3.3（几何 + 逐字文案）与 `docs/theme.json`（深色令牌）；
//! 几何/文案逐项对照 Electron 原版实测（参考图 `docs/pixel-ref/settings-runtime-dark.png`，
//! DOM/样式快照 `apps/desktop-egui/out/reference-geometry-runtime.json`）。
//!
//! **画笔：Skia GPU（Ganesh/GL）**。绘制全部由 [`draw`] 完成，egui 只负责窗口/布局与
//! `PaintCallback` 挂载（见 `skia_painter::live`）。坐标系：1 逻辑点 = 1 CSS 像素；
//! 窗口 1600×1000 CSS，125% DPI 下 2000×1250 设备像素。
//!
//! 与「设置 → 模型」共享的壳（顶栏 / 侧栏 / 设置导航 / 卡片）按同一套像素常数重新绘制：
//! 两屏参考图在这些区域逐像素一致（已用 pxdiff 复核），所以常数直接沿用
//! `settings_models.rs`（迁移指南 §1 映射表；文字 x 不吸附、图标 paint offset 吸附）。
//!
//! 本屏特有：
//! - 方式选择两张卡（选中态 = `--accent-line` 边 + `--accent-wash` 底）；
//! - `.model-summary`（`grid 20px 1fr auto`，`--field` 底）；
//! - 高级折叠行（closed `<details>`，只画 summary + 三角）；
//! - 权限三选按钮：本地模式下后两项 `disabled`（整元素 `opacity:.38` → 用 Skia
//!   `saveLayer` 组透明度复刻；Chromium 在这种层里会关掉 LCD 亚像素，Skia 默认同样处理）。

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use egui::Color32;

use crate::logic::runtime::{Permission, RuntimeScreenData, Way};
use crate::logic::upstream_import::{ImportState, ImportUi};
use crate::logic::voice::{self, EnginePhase, ListenOptions, VoiceClient, VoiceHealth, VoicePaths};
use crate::pixels::{baseline, rect_px, snap, HAIR};
use crate::skia_painter::fonts::Weight;
use crate::skia_painter::painter::{Corners, Painter, RectF};

// ---------------------------------------------------------------------------
// 设计令牌（docs/theme.json colors.dark；测试 `palette_matches_theme_json` 守卫）
// ---------------------------------------------------------------------------

/// 深色主题令牌常量（本屏用到的子集）。
#[allow(missing_docs)]
pub mod c {
    use egui::Color32;
    /// `--shell`
    pub const SHELL: Color32 = Color32::from_rgb(0x14, 0x14, 0x16);
    /// `--canvas`
    pub const CANVAS: Color32 = Color32::from_rgb(0x1b, 0x1b, 0x1e);
    /// `--panel`
    pub const PANEL: Color32 = Color32::from_rgb(0x24, 0x24, 0x27);
    /// `--field`
    pub const FIELD: Color32 = Color32::from_rgb(0x29, 0x29, 0x2d);
    /// `--text`
    pub const TEXT: Color32 = Color32::from_rgb(0xed, 0xed, 0xf0);
    /// `--text-secondary`
    pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xc4, 0xc4, 0xce);
    /// `--text-muted`
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(0xa1, 0xa1, 0xad);
    /// `--text-faint`
    pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x92, 0x92, 0x9d);
    /// `--line`
    pub const LINE: Color32 = Color32::from_rgb(0x30, 0x30, 0x34);
    /// `--line-strong`
    pub const LINE_STRONG: Color32 = Color32::from_rgb(0x41, 0x41, 0x49);
    /// `--accent-text`
    pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0xf5, 0xa3, 0xbc);
    /// `--accent-line`
    pub const ACCENT_LINE: Color32 = Color32::from_rgb(0xa1, 0x63, 0x79);
    /// `--accent-wash`
    pub const ACCENT_WASH: Color32 = Color32::from_rgb(0x35, 0x25, 0x2e);
    /// `--pink`
    pub const PINK: Color32 = Color32::from_rgb(0xe8, 0x71, 0x91);
    /// `--focus`（= `--blue-text`）
    pub const FOCUS: Color32 = Color32::from_rgb(0x7e, 0xce, 0xf4);
    /// `--warning`
    pub const WARNING: Color32 = Color32::from_rgb(0xf3, 0xd1, 0x5a);
}

// ---------------------------------------------------------------------------
// 文案（逐字来自 docs/ui-spec.md §3.3；测试保证逐字一致）
// ---------------------------------------------------------------------------

/// 顶栏字标。
pub const T_WORDMARK: &str = "TooDesktop";
/// 面包屑。
pub const T_BREADCRUMB: &str = "设置";
/// 侧栏导航（label）。
pub const SIDEBAR_NAV: &[&str] = &["角色", "聊天", "我的壁纸", "AI 创作", "演出工作室"];
/// 侧栏底栏按钮。
pub const SIDEBAR_BOTTOM: &[&str] = &["任务中心", "设置"];
/// 设置导航（label, hint）。
pub const SETTINGS_NAV: &[(&str, &str)] = &[
    ("运行方式", "本地或自定义在线"),
    ("语音与设备", "麦克风、扬声器、唤醒词"),
    ("悬浮球", "桌面悬浮球与打开游戏"),
    ("模型", "下载哪些模型、放在哪里"),
    ("外观", "浅色、深色或跟随系统"),
    ("关于与诊断", "版本、运行状态和日志"),
];

/// 设置导航 h1。
pub const T_H1: &str = "设置";
/// 内容 h2。
pub const T_H2: &str = "运行方式";
/// 页头说明。
pub const T_SUB: &str = "选择本地或自定义在线，修改即时生效。";
/// 卡片内标题右侧文本按钮。
pub const T_RESET: &str = "重新运行配置向导";
/// 方式卡：本地。
pub const T_LOCAL: &str = "本地";
/// 方式卡：本地说明。
pub const T_LOCAL_HINT: &str = "在本机运行，不联网，无使用费用；需下载模型";
/// 方式卡：自定义在线。
pub const T_ONLINE: &str = "自定义在线";
/// 方式卡：自定义在线说明。
pub const T_ONLINE_HINT: &str = "使用自己的在线服务，需自行申请 API Key";
/// `.model-summary` 主行：`本地模型 {n} / {m} 已就绪`（实测 6 项、0 项就绪）。
pub const T_READY: &str = "本地模型 0 / 6 已就绪";
/// `.model-summary` 次行：`未就绪：{名}`（逐字来自 ui-spec §3.3）。
pub const T_MISSING: &str = "未就绪：对话模型、语音识别、语音端点检测、唤醒词、角色语音、备用语音";
/// `.model-summary` 按钮。
pub const T_MANAGE: &str = "下载与导入";
/// 高级折叠行 summary。
pub const T_ADVANCED: &str = "高级：分别设置对话、语音识别与语音合成";
/// 权限区 h3。
pub const T_PERM_H3: &str = "TA 能做多少事";
/// 权限区说明。
pub const T_PERM_NOTE: &str =
    "让 TA 帮你操作电脑时，要不要先问你。每个角色各自设置，这里改的是当前角色。";
/// 权限项：只聊天。
pub const T_PERM_CHAT: &str = "只聊天";
/// 权限项：只聊天说明。
pub const T_PERM_CHAT_HINT: &str = "只陪你聊天，不碰电脑";
/// 权限项：每次先问我。
pub const T_PERM_CONFIRM: &str = "每次先问我";
/// 权限项：每次先问我说明。
pub const T_PERM_CONFIRM_HINT: &str = "换壁纸、开游戏、整理文件前先问你";
/// 权限项：放手做。
pub const T_PERM_FULL: &str = "放手做";
/// 权限项：放手做说明。
pub const T_PERM_FULL_HINT: &str = "按你的话直接去做，不再询问";
/// 本地模式提示。
pub const T_LOCAL_ONLY: &str = "本地模式仅支持对话；操作电脑需使用自定义在线。";

// 语音与设备面板（点击设置导航第二项「语音与设备」后才绘制；空闲态不画任何像素）。
/// 面板标题。
pub const T_VOICE_PANEL: &str = "语音与设备";
/// 面板关闭按钮。
pub const T_VOICE_CLOSE: &str = "关闭";
/// 唤醒词开关标题。
pub const T_VOICE_WAKE: &str = "唤醒词";
/// 唤醒词开关说明。
pub const T_VOICE_WAKE_HINT: &str = "开启后先说唤醒词，TA 才开始听";
/// 开始监听。
pub const T_VOICE_START: &str = "开始监听";
/// 停止监听。
pub const T_VOICE_STOP: &str = "停止监听";
/// 朗读测试。
pub const T_VOICE_TEST: &str = "朗读测试";
/// 打断。
pub const T_VOICE_INTERRUPT: &str = "打断";
/// 最近事件前缀。
pub const T_VOICE_EVENT: &str = "最近事件：";
/// 没有事件。
pub const T_VOICE_NO_EVENT: &str = "暂无";
/// 面板底部说明（降级不阻塞主流程）。
pub const T_VOICE_DEGRADE: &str = "引擎或模型缺失时，文字聊天照常可用。";

// 「关于与诊断 → 从原版导入对话配置」面板（点设置导航第六项后才绘制；空闲态零像素）。
/// 面板标题。
pub const T_DIAG_PANEL: &str = "关于与诊断";
/// 面板版本行。
pub const T_DIAG_VERSION: &str = "TooDesktop 0.1.7 · Rust 预览版";
/// 面板关闭按钮。
pub const T_DIAG_CLOSE: &str = "关闭";
/// 导入小节标题。
pub const T_IMPORT_H3: &str = "从原版导入对话配置";
/// 未导入。
pub const T_IMPORT_NONE: &str = "尚未从原版导入对话配置。";
/// 风险说明（逐行；不换行宽，固定 12px）。
pub const T_IMPORT_RISK: &[&str] = &[
    "将从原版 TooDesktop 的数据目录读取在线模型与在线语音的 API 密钥。",
    "这些密钥由 Windows DPAPI 按当前用户加密；导入时在本机内存中解密一次，",
    "随后立即用本应用的 DPAPI 重新加密保存。",
    "不联网、不上传、不写回原版目录；不保存明文、不写日志。",
    "换 Windows 用户/换电脑后原密文无法解密，需要重新填写。",
    "同一 Windows 用户下的其它程序与管理员仍可能读取该用户的数据。",
];
/// 同意勾选。
pub const T_IMPORT_AGREE: &str = "我已了解以上风险，并同意只在本机读取一次";
/// 取消。
pub const T_IMPORT_CANCEL: &str = "取消";
/// 同意并导入。
pub const T_IMPORT_START: &str = "同意并导入";
/// 导入中。
pub const T_IMPORT_BUSY: &str = "正在读取原版配置并在本机内存中解密…";
/// 取消导入。
pub const T_IMPORT_CANCEL_BUSY: &str = "取消导入";
/// 重新导入。
pub const T_IMPORT_REIMPORT: &str = "重新导入…";
/// 清除。
pub const T_IMPORT_CLEAR: &str = "清除已导入配置";
/// 重试。
pub const T_IMPORT_RETRY: &str = "重试";
/// 安全说明（结果页）。
pub const T_IMPORT_SAFE: &str = "密钥只以本应用 DPAPI 密文保存在本机；不会上传。";
/// 读取范围。
pub const T_IMPORT_SCOPE: &str = "仅读取 ai/models.json 与 tuling/voice-keys.json。";

/// 本屏用到的全部图标（测试保证 `assets/icons.json` 里存在且可被 Skia 解析）。
pub const ICONS_USED: &[&str] = &[
    "CircleHelp",
    "Moon",
    "Settings2",
    "UsersRound",
    "MessageCircleHeart",
    "Monitor",
    "Workflow",
    "Clapperboard",
    "ListChecks",
    "Cloud",
    "Mic",
    "CircleDot",
    "Cpu",
    "Sun",
    "Info",
    "RotateCcw",
    "CircleDashed",
    "ArrowRight",
];

// ---------------------------------------------------------------------------
// 几何常量（CSS 像素；来源 reference-geometry-runtime.json @125%）
// ---------------------------------------------------------------------------

/// 设置导航左边距/宽度（与「设置 → 模型」同壳）。
const NAV_X: f32 = 240.0;
const NAV_Y0: f32 = 127.0;
const NAV_STEP: f32 = 65.0;
const NAV_W: f32 = 227.2;
const NAV_H: f32 = 61.0;
/// 内容区左缘（`.settings-content` 的 32/? padding 后的 section 起点）。
const CONTENT_X: f32 = 524.0;
/// 卡片内容左缘（524 + 0.8 边框 + 22 内边距 = 546.8）。
const INNER_X: f32 = 546.8;

// ---------------------------------------------------------------------------
// 品牌图标（resources/branding/icon-128.png → 26 设备像素；与设置-模型屏同参数）
// ---------------------------------------------------------------------------

/// 品牌图标 26×26 设备像素位图（RGBA8，非预乘）。
pub(crate) fn brand_icon_rgba() -> &'static (u32, u32, Vec<u8>) {
    static ICON: std::sync::OnceLock<(u32, u32, Vec<u8>)> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let img = image::load_from_memory(include_bytes!("../assets/brand-icon-128.png"))
            .expect("品牌图标可解析")
            .to_rgba8();
        let small = image::imageops::resize(&img, 26, 26, image::imageops::FilterType::Triangle);
        (26, 26, small.into_raw())
    })
}

// ---------------------------------------------------------------------------
// Skia 画笔助手（与 `docs/skia-canvas-report.md` §6.3 映射表一一对应）
// ---------------------------------------------------------------------------

/// 吸附后的逻辑矩形（CSS 值进；Skia 侧再 × DPI 得到设备像素）。
fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> RectF {
    RectF::from_egui(rect_px(x0, y0, x1, y1))
}

/// 1 物理像素横线。
fn hair_h(p: &mut Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    p.fill_rect(rect(x0, y, x1, y + HAIR), color);
}

/// 1 物理像素竖线。
fn hair_v(p: &mut Painter, y0: f32, y1: f32, x: f32, color: Color32) {
    p.fill_rect(rect(x, y0, x + HAIR, y1), color);
}

/// lucide 图标：paint offset 吸附到整设备像素（Chromium 对 SVG 的吸附）。
fn icon(p: &mut Painter, name: &str, x: f32, y: f32, size: f32, color: Color32) {
    p.icon(name, snap(x), snap(y), size, color);
}

/// 卡片 = 不透明填充 + 1 物理像素内边框（Chromium 的两次覆盖绘制顺序）。
fn card(
    p: &mut Painter,
    rect: RectF,
    corners: Corners,
    width: f32,
    border: Color32,
    fill: Color32,
) {
    p.border_rrect_over(rect, corners, width, border, fill);
}

/// `<details>` 折叠三角（实心右指）。
///
/// **不做物理像素吸附**：左缘落在半设备像素（546.9 CSS = 683.625 设备像素），
/// 顶点按参考图逐行覆盖率反解（左缘 x=683.63、尖端 x=693.71、上 y=562.6、
/// 下 y=575.1、尖端 y=568.5 设备像素；上/下不对称，尖端低于几何中心 0.3 CSS）。
fn summary_triangle(p: &mut Painter) {
    p.fill_polygon(
        &[(546.9, 450.08), (546.9, 460.08), (554.97, 454.8)],
        c::TEXT,
    );
}

/// CSS `opacity` 组透明度：把一段绘制放进 Skia 图层，再按 alpha 合成。
///
/// 语义与 Chromium 的 `opacity` 相同（先光栅化子树、再整体乘 alpha），
/// 因此 `disabled` 按钮的底色+文字叠加不会被逐图元 alpha 重复衰减。
/// 非 1.0 alpha 的图层里 Skia 默认关闭 LCD 亚像素，与 Chromium 对 opacity 层的处理一致。
fn group_alpha(p: &mut Painter, r: RectF, opacity: f32, draw: impl FnOnce(&mut Painter)) {
    let dpi = p.dpi();
    let bounds =
        skia_safe::Rect::from_ltrb(r.x * dpi, r.y * dpi, (r.x + r.w) * dpi, (r.y + r.h) * dpi);
    p.canvas().save_layer_alpha_f(Some(bounds), opacity);
    draw(p);
    p.canvas().restore();
}

// ---------------------------------------------------------------------------
// 屏幕绘制（Skia GPU；1600×1000 逻辑像素）
// ---------------------------------------------------------------------------

/// 本屏数据（首次绘制时读真实设置/模型目录，只读）。
///
/// 参考机（本机）真实数据 = 参考快照（`local` + `confirm` + 0/6），所以像素基线不变；
/// 设置文件/模型目录变化时下一次启动生效（P2 只做只读接线，不提供本屏交互）。
fn screen_data() -> &'static std::sync::Mutex<RuntimeScreenData> {
    static DATA: std::sync::OnceLock<std::sync::Mutex<RuntimeScreenData>> =
        std::sync::OnceLock::new();
    DATA.get_or_init(|| std::sync::Mutex::new(RuntimeScreenData::load()))
}

fn lock_data() -> std::sync::MutexGuard<'static, RuntimeScreenData> {
    screen_data()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

/// 当前真实数据快照（诊断/测试用）。
pub fn current_data() -> RuntimeScreenData {
    lock_data().clone()
}

/// 重新读取真实设置/模型目录（为 P2b 的交互预留；当前没有调用方）。
pub fn refresh_data() {
    *lock_data() = RuntimeScreenData::load();
}

// ---------------------------------------------------------------------------
// 语音与设备（P8 接线：真实引擎状态/开关/最近事件）
// ---------------------------------------------------------------------------
//
// 只点「语音与设备」导航后才出现一张卡；空闲态 `VOICE.open == false`，`draw()` 不画
// 任何新像素，12 屏参考图逐字节不变。面板数据来自 `logic::voice` 的真实状态；模型/
// 引擎缺失时只显示降级文案与入口，不启动进程、不阻塞文字聊天。

/// 语音面板的实时 UI 状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoicePanel {
    /// 是否展开（点导航第二项后为 true）。
    pub open: bool,
    /// 唤醒词开关（`listen` 的 `wake`；当前只保存在本次运行内）。
    pub use_wake: bool,
    /// 后台启动/停止中。
    pub busy: bool,
    /// 引擎+模型健康状态（只读文件系统）。
    pub health: VoiceHealth,
    /// 引擎阶段。
    pub engine: EnginePhase,
    /// 是否正在监听。
    pub listening: bool,
    /// 麦克风名称。
    pub device: Option<String>,
    /// 最近事件的一行中文。
    pub last_event: Option<String>,
    /// 最近错误（启动失败/引擎故障）。
    pub error: Option<String>,
}

impl Default for VoicePanel {
    fn default() -> Self {
        Self {
            open: false,
            use_wake: true,
            busy: false,
            health: VoiceHealth::unavailable(PathBuf::new()),
            engine: EnginePhase::Missing,
            listening: false,
            device: None,
            last_event: None,
            error: None,
        }
    }
}

fn voice_state() -> &'static Mutex<VoicePanel> {
    static STATE: OnceLock<Mutex<VoicePanel>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(VoicePanel::default()))
}

fn lock_voice() -> std::sync::MutexGuard<'static, VoicePanel> {
    voice_state()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

fn voice_client() -> &'static Mutex<Option<Arc<VoiceClient>>> {
    static CLIENT: OnceLock<Mutex<Option<Arc<VoiceClient>>>> = OnceLock::new();
    CLIENT.get_or_init(|| Mutex::new(None))
}

/// 当前语音面板状态（诊断/测试）。
pub fn current_voice_panel() -> VoicePanel {
    lock_voice().clone()
}

/// 应用退出：停掉真实引擎（Job Object 也会在进程结束时级联，但先给引擎 3 s 收尾）。
pub fn shutdown_voice() {
    let client = voice_client().lock().ok().and_then(|mut slot| slot.take());
    if let Some(client) = client {
        client.stop();
    }
}

/// 把正在运行的客户端状态同步进面板（不启动/不阻塞）。
fn sync_from_client() {
    let snapshot = voice_client()
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(|client| client.snapshot()));
    let Some(status) = snapshot else {
        return;
    };
    let mut panel = lock_voice();
    panel.engine = status.phase;
    panel.listening = status.listening;
    panel.device = status.device;
    if let Some(event) = status.last_event {
        panel.last_event = Some(truncate_text(&event.display_text(), 56));
    }
    if status.phase == EnginePhase::Faulted {
        if let Some(error) = status.last_error {
            panel.error = Some(error);
        }
    }
}

/// 只读探测引擎/模型（`VoicePaths::health` 不 spawn、不建目录）。
fn refresh_voice_health() {
    let health = VoicePaths::discover().health();
    let client_phase = voice_client()
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(|client| client.snapshot().phase));
    let mut panel = lock_voice();
    panel.health = health.clone();
    panel.engine = client_phase.unwrap_or(if health.engine_ready() {
        EnginePhase::Stopped
    } else {
        EnginePhase::Missing
    });
    if !health.engine_ready() || !health.models_ready() {
        panel.listening = false;
    }
}

fn ensure_voice_client(paths: &VoicePaths) -> Arc<VoiceClient> {
    let mut slot = voice_client()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if let Some(client) = slot.as_ref() {
        if client.paths().exe == paths.exe {
            return Arc::clone(client);
        }
        // 覆盖路径变了（测试/排障）：先停掉旧引擎再换。
        client.stop();
    }
    let client = Arc::new(VoiceClient::new(paths.clone()));
    *slot = Some(Arc::clone(&client));
    client
}

fn truncate_text(text: &str, limit: usize) -> String {
    let mut truncated: String = text.chars().take(limit).collect();
    if text.chars().count() > limit {
        truncated.push('…');
    }
    truncated
}

/// 开始监听：后台启动引擎 + `listen`，不阻塞 UI。
fn start_voice(ctx: egui::Context) {
    let (use_wake, health) = {
        let mut panel = lock_voice();
        if panel.busy {
            return;
        }
        panel.health = VoicePaths::discover().health();
        panel.busy = true;
        panel.error = None;
        (panel.use_wake, panel.health.clone())
    };
    if !health.can_start() {
        let mut panel = lock_voice();
        panel.busy = false;
        panel.error = Some(format!("{}：{}", health.status_text(), health.hint()));
        drop(panel);
        ctx.request_repaint();
        return;
    }
    ctx.request_repaint();
    std::thread::spawn(move || {
        let paths = VoicePaths::discover();
        let client = ensure_voice_client(&paths);
        let result = client.start().and_then(|_| {
            client.start_listening(&ListenOptions {
                wake: use_wake,
                ..ListenOptions::default()
            })
        });
        {
            let mut panel = lock_voice();
            panel.busy = false;
            match result {
                Ok(result) => {
                    panel.engine = EnginePhase::Ready;
                    panel.listening = true;
                    panel.device = result.device;
                    panel.error = None;
                }
                Err(error) => {
                    panel.engine = client.snapshot().phase;
                    panel.error = Some(error.message);
                }
            }
        }
        ctx.request_repaint();
    });
}

/// 停止监听（引擎进程保留，方便再次开始）。
fn stop_voice(ctx: egui::Context) {
    let client = voice_client()
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(Arc::clone));
    let Some(client) = client else {
        lock_voice().listening = false;
        ctx.request_repaint();
        return;
    };
    if client.snapshot().phase != EnginePhase::Ready {
        lock_voice().listening = false;
        ctx.request_repaint();
        return;
    }
    std::thread::spawn(move || {
        let result = client.stop_listening();
        {
            let mut panel = lock_voice();
            panel.listening = false;
            if let Err(error) = result {
                panel.error = Some(error.message);
            }
        }
        ctx.request_repaint();
    });
}

/// 唤醒词开关：记住选择；正在监听时重启一次 `listen` 让引擎生效。
fn toggle_voice_wake(ctx: egui::Context) {
    let (use_wake, listening) = {
        let mut panel = lock_voice();
        panel.use_wake = !panel.use_wake;
        (panel.use_wake, panel.listening)
    };
    if !listening {
        ctx.request_repaint();
        return;
    }
    let client = voice_client()
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(Arc::clone));
    let Some(client) = client else {
        ctx.request_repaint();
        return;
    };
    std::thread::spawn(move || {
        let result = client.stop_listening().and_then(|_| {
            client.start_listening(&ListenOptions {
                wake: use_wake,
                ..ListenOptions::default()
            })
        });
        {
            let mut panel = lock_voice();
            match result {
                Ok(result) => {
                    panel.listening = true;
                    panel.device = result.device;
                    panel.error = None;
                }
                Err(error) => panel.error = Some(error.message),
            }
        }
        ctx.request_repaint();
    });
}

/// 朗读测试：走真实 `synthesize`（与聊天里调用同一条指令）。
fn synthesize_voice(ctx: egui::Context) {
    let can_start = lock_voice().health.can_start();
    if !can_start {
        ctx.request_repaint();
        return;
    }
    std::thread::spawn(move || {
        let paths = VoicePaths::discover();
        let client = ensure_voice_client(&paths);
        let result = client
            .start()
            .and_then(|_| client.synthesize("你好，我是图零零。"));
        {
            let mut panel = lock_voice();
            match result {
                Ok(speech) => {
                    panel.last_event = Some(format!("朗读测试：已生成语音 {}", speech.id));
                    panel.error = None;
                }
                Err(error) => panel.error = Some(error.message),
            }
        }
        ctx.request_repaint();
    });
}

/// 打断当前语音（停止监听并恢复麦克风）。
fn interrupt_voice(ctx: egui::Context) {
    let client = voice_client()
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(Arc::clone));
    let Some(client) = client else {
        return;
    };
    if client.snapshot().phase != EnginePhase::Ready {
        return;
    }
    std::thread::spawn(move || {
        let _ = client.interrupt();
        lock_voice().listening = false;
        ctx.request_repaint();
    });
}

// 面板几何（与 `draw_voice_panel` / `interact` 共用）。
const VOICE_TOP: f32 = 702.0;
const VOICE_H: f32 = 240.0;
const VOICE_BUTTON_Y: f32 = VOICE_TOP + 126.0;
const VOICE_NAV_HIT: (f32, f32, f32, f32) = (NAV_X, NAV_Y0 + NAV_STEP, NAV_W, NAV_H);
const VOICE_CLOSE_HIT: (f32, f32, f32, f32) =
    (CONTENT_X + 760.0 - 62.0, VOICE_TOP + 10.0, 52.0, 30.0);
const VOICE_WAKE_HIT: (f32, f32, f32, f32) = (1152.0, VOICE_TOP + 84.0, 60.0, 36.0);
const VOICE_START_HIT: (f32, f32, f32, f32) = (INNER_X, VOICE_BUTTON_Y, 112.0, 32.0);
const VOICE_TEST_HIT: (f32, f32, f32, f32) = (INNER_X + 124.0, VOICE_BUTTON_Y, 112.0, 32.0);
const VOICE_INTERRUPT_HIT: (f32, f32, f32, f32) = (INNER_X + 248.0, VOICE_BUTTON_Y, 84.0, 32.0);
const VOICE_LINK_HIT: (f32, f32, f32, f32) =
    (CONTENT_X + 760.0 - 166.0, VOICE_TOP + 56.0, 152.0, 30.0);

// 「关于与诊断 / 从原版导入」面板几何（只在打开时绘制；与命中区共用）。
const DIAG_NAV_HIT: (f32, f32, f32, f32) = (NAV_X, NAV_Y0 + NAV_STEP * 5.0, NAV_W, NAV_H);
const DIAG_TOP: f32 = 127.0;
const DIAG_W: f32 = 760.0;
const DIAG_H: f32 = 560.0;
const DIAG_CLOSE_HIT: (f32, f32, f32, f32) =
    (CONTENT_X + DIAG_W - 62.0, DIAG_TOP + 10.0, 52.0, 30.0);
const IMPORT_CHECK_HIT: (f32, f32, f32, f32) = (INNER_X, DIAG_TOP + 310.0, 360.0, 26.0);
const IMPORT_CANCEL_HIT: (f32, f32, f32, f32) = (INNER_X, DIAG_TOP + DIAG_H - 50.0, 84.0, 32.0);
const IMPORT_START_HIT: (f32, f32, f32, f32) =
    (INNER_X + 96.0, DIAG_TOP + DIAG_H - 50.0, 128.0, 32.0);
const IMPORT_RETRY_HIT: (f32, f32, f32, f32) = (INNER_X, DIAG_TOP + DIAG_H - 50.0, 84.0, 32.0);
const IMPORT_REIMPORT_HIT: (f32, f32, f32, f32) = (INNER_X, DIAG_TOP + DIAG_H - 50.0, 112.0, 32.0);
const IMPORT_CLEAR_HIT: (f32, f32, f32, f32) =
    (INNER_X + 124.0, DIAG_TOP + DIAG_H - 50.0, 148.0, 32.0);
const IMPORT_CLOSE_HIT: (f32, f32, f32, f32) =
    (INNER_X + 284.0, DIAG_TOP + DIAG_H - 50.0, 72.0, 32.0);

/// 设置屏交互（只在交互模式调用；截图模式没有点击事件）。
///
/// 点设置导航第二项「语音与设备」展开/收起语音面板；面板里的开关、监听、朗读、
/// 打断都走真实引擎。返回 `Some("settings-models")` 表示用户点了「去设置 → 模型」。
pub fn interact(ui: &mut egui::Ui, screen_id: &str) -> Option<&'static str> {
    if screen_id != "settings-runtime" {
        return None;
    }
    sync_from_client();
    let origin = ui.ctx().content_rect().min;
    let clicked = |ui: &mut egui::Ui, geom: (f32, f32, f32, f32), id: &'static str| -> bool {
        let rect = egui::Rect::from_min_size(
            origin + egui::vec2(geom.0, geom.1),
            egui::vec2(geom.2, geom.3),
        );
        ui.interact(rect, ui.scope_id().with(id), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    };
    let mut target = None;

    // 设置导航第六项：关于与诊断；「从原版导入对话配置」入口在这里（默认不读取）。
    if clicked(ui, DIAG_NAV_HIT, "settings-runtime-diag-nav") {
        let mut slot = crate::logic::upstream_import::shared_ui();
        if let Some(import) = slot.as_mut() {
            import.toggle();
            if import.open {
                lock_voice().open = false;
            }
            ui.ctx().request_repaint();
        }
    }

    if clicked(ui, VOICE_NAV_HIT, "settings-runtime-voice-nav") {
        let opening = {
            let mut panel = lock_voice();
            panel.open = !panel.open;
            panel.open
        };
        if opening {
            if let Some(import) = crate::logic::upstream_import::shared_ui().as_mut() {
                import.open = false;
            }
            refresh_voice_health();
        }
        ui.ctx().request_repaint();
    }

    // 导入面板打开时优先处理它的按钮；语音面板不再同时绘制。
    if crate::logic::upstream_import::has_ui() {
        let mut slot = crate::logic::upstream_import::shared_ui();
        if let Some(import) = slot.as_mut() {
            if import.open {
                if import.poll() {
                    ui.ctx().request_repaint();
                }
                let busy = matches!(
                    import.state,
                    crate::logic::upstream_import::ImportState::Busy
                );
                if clicked(ui, DIAG_CLOSE_HIT, "settings-runtime-diag-close") {
                    import.toggle();
                    ui.ctx().request_repaint();
                    return target;
                }
                if busy {
                    if clicked(ui, IMPORT_CANCEL_HIT, "settings-runtime-import-cancel-busy") {
                        import.cancel();
                        ui.ctx().request_repaint();
                    }
                    ui.ctx().request_repaint_after(Duration::from_millis(120));
                    return target;
                }
                let consent_visible = import.summary.is_none() || import.show_consent;
                match &import.state {
                    crate::logic::upstream_import::ImportState::Failed(_) => {
                        if clicked(ui, IMPORT_RETRY_HIT, "settings-runtime-import-retry") {
                            import.show_consent();
                            ui.ctx().request_repaint();
                        }
                        if clicked(ui, IMPORT_CLOSE_HIT, "settings-runtime-import-close-failed") {
                            import.hide_consent();
                            ui.ctx().request_repaint();
                        }
                    }
                    crate::logic::upstream_import::ImportState::Done(_) => {
                        if clicked(ui, IMPORT_CLEAR_HIT, "settings-runtime-import-clear-done") {
                            if import.clear().is_err() {
                                // 错误会通过 Store 失败文案进入状态；这里只触发重绘。
                            }
                            ui.ctx().request_repaint();
                        }
                        if clicked(ui, IMPORT_CLOSE_HIT, "settings-runtime-import-close-done") {
                            import.toggle();
                            ui.ctx().request_repaint();
                        }
                    }
                    _ if consent_visible => {
                        if clicked(ui, IMPORT_CHECK_HIT, "settings-runtime-import-agree") {
                            import.set_agreed(!import.agreed);
                            ui.ctx().request_repaint();
                        }
                        if clicked(ui, IMPORT_CANCEL_HIT, "settings-runtime-import-cancel") {
                            if import.summary.is_some() {
                                import.hide_consent();
                            } else {
                                import.toggle();
                            }
                            ui.ctx().request_repaint();
                        }
                        if import.agreed
                            && clicked(ui, IMPORT_START_HIT, "settings-runtime-import-start")
                        {
                            let _ = import.begin();
                            ui.ctx().request_repaint();
                        }
                    }
                    _ => {
                        if clicked(ui, IMPORT_REIMPORT_HIT, "settings-runtime-import-reimport") {
                            import.show_consent();
                            ui.ctx().request_repaint();
                        }
                        if clicked(ui, IMPORT_CLEAR_HIT, "settings-runtime-import-clear") {
                            if import.clear().is_err() {
                                // 失败时状态已由 Store 错误收敛；保持面板可见。
                            }
                            ui.ctx().request_repaint();
                        }
                        if clicked(ui, IMPORT_CLOSE_HIT, "settings-runtime-import-close") {
                            import.toggle();
                            ui.ctx().request_repaint();
                        }
                    }
                }
                return target;
            }
        }
    }

    let open = lock_voice().open;
    if !open {
        return target;
    }

    if clicked(ui, VOICE_CLOSE_HIT, "settings-runtime-voice-close") {
        lock_voice().open = false;
        ui.ctx().request_repaint();
        return target;
    }
    if clicked(ui, VOICE_WAKE_HIT, "settings-runtime-voice-wake") {
        toggle_voice_wake(ui.ctx().clone());
    }
    if clicked(ui, VOICE_START_HIT, "settings-runtime-voice-start") {
        if lock_voice().listening {
            stop_voice(ui.ctx().clone());
        } else {
            start_voice(ui.ctx().clone());
        }
    }
    if clicked(ui, VOICE_TEST_HIT, "settings-runtime-voice-test") {
        synthesize_voice(ui.ctx().clone());
    }
    if clicked(ui, VOICE_INTERRUPT_HIT, "settings-runtime-voice-interrupt") {
        interrupt_voice(ui.ctx().clone());
    }
    if !lock_voice().health.models_ready()
        && clicked(ui, VOICE_LINK_HIT, "settings-runtime-voice-models")
    {
        target = Some("settings-models");
    }
    // 事件/状态由后台线程推进；面板打开时定时刷新。
    ui.ctx().request_repaint_after(Duration::from_millis(250));
    target
}

/// 语音面板的引擎状态行（缺失时直接是降级文案）。
fn voice_engine_line(panel: &VoicePanel) -> String {
    if !panel.health.engine_ready() {
        return voice::MSG_ENGINE_MISSING.to_string();
    }
    let state = match panel.engine {
        EnginePhase::Ready => "运行中",
        EnginePhase::Starting => "启动中…",
        EnginePhase::Faulted => "出错",
        EnginePhase::Missing => "未安装",
        EnginePhase::Stopped => "未启动",
    };
    format!("语音引擎：{state}")
}

/// 语音面板的模型状态行。
fn voice_models_line(panel: &VoicePanel) -> String {
    if panel.health.models_ready() {
        return "语音模型：已就绪".to_string();
    }
    let detail = panel
        .health
        .missing_models
        .iter()
        .map(|part| part.label())
        .collect::<Vec<_>>()
        .join("、");
    truncate_text(&format!("{}：{}", voice::MSG_MODELS_MISSING, detail), 40)
}

/// 画语音面板（只在展开时调用；不展开时这条路径完全不执行）。
fn draw_voice_panel(p: &mut Painter, panel: &VoicePanel) {
    let card_rect = rect(CONTENT_X, VOICE_TOP, CONTENT_X + 760.0, VOICE_TOP + VOICE_H);
    card(p, card_rect, Corners::all(16.0), HAIR, c::LINE, c::PANEL);
    p.text(
        INNER_X,
        baseline(VOICE_TOP + 18.0, 22.5, 15.0),
        T_VOICE_PANEL,
        15.0,
        Weight::SemiBold,
        c::TEXT,
    );
    p.text_right(
        CONTENT_X + 760.0 - 14.0,
        baseline(VOICE_TOP + 20.0, 18.0, 12.0),
        T_VOICE_CLOSE,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    let dot = if !panel.health.engine_ready() || !panel.health.models_ready() {
        c::WARNING
    } else if panel.engine == EnginePhase::Ready {
        c::PINK
    } else {
        c::TEXT_MUTED
    };
    p.fill_circle(INNER_X + 5.0, VOICE_TOP + 50.0, 3.5, dot);
    p.text(
        INNER_X + 16.0,
        baseline(VOICE_TOP + 41.0, 21.0, 14.0),
        &voice_engine_line(panel),
        14.0,
        Weight::SemiBold,
        c::TEXT,
    );
    p.text(
        INNER_X + 16.0,
        baseline(VOICE_TOP + 65.0, 18.0, 12.0),
        &voice_models_line(panel),
        12.0,
        Weight::Regular,
        if panel.health.models_ready() {
            c::TEXT_MUTED
        } else {
            c::WARNING
        },
    );
    if !panel.health.engine_ready() {
        p.text_right(
            CONTENT_X + 760.0 - 14.0,
            baseline(VOICE_TOP + 65.0, 18.0, 12.0),
            voice::MSG_ENGINE_HINT,
            12.0,
            Weight::Regular,
            c::TEXT_FAINT,
        );
    } else if !panel.health.models_ready() {
        p.text_right(
            CONTENT_X + 760.0 - 14.0,
            baseline(VOICE_TOP + 65.0, 18.0, 12.0),
            voice::MSG_MODELS_HINT,
            12.0,
            Weight::Regular,
            c::ACCENT_TEXT,
        );
    }

    // 唤醒词开关。
    p.text(
        INNER_X,
        baseline(VOICE_TOP + 87.0, 21.0, 14.0),
        T_VOICE_WAKE,
        14.0,
        Weight::Medium,
        c::TEXT,
    );
    p.text(
        INNER_X,
        baseline(VOICE_TOP + 105.0, 18.0, 12.0),
        T_VOICE_WAKE_HINT,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    let switch = rect(1152.0, VOICE_TOP + 92.0, 1212.0, VOICE_TOP + 116.0);
    let on = panel.use_wake;
    p.fill_rrect(
        switch,
        Corners::all(12.0),
        if on { c::ACCENT_LINE } else { c::LINE_STRONG },
    );
    p.fill_circle(
        if on { 1202.0 } else { 1162.0 },
        VOICE_TOP + 104.0,
        8.0,
        if on { c::TEXT } else { c::TEXT_FAINT },
    );

    // 三个按钮：开始/停止、朗读测试、打断。
    let enabled = panel.health.can_start() && !panel.busy;
    let start_label = if panel.listening {
        T_VOICE_STOP
    } else {
        T_VOICE_START
    };
    voice_button(
        p,
        VOICE_START_HIT,
        start_label,
        enabled,
        true,
        c::ACCENT_TEXT,
    );
    voice_button(p, VOICE_TEST_HIT, T_VOICE_TEST, enabled, false, c::TEXT);
    voice_button(
        p,
        VOICE_INTERRUPT_HIT,
        T_VOICE_INTERRUPT,
        panel.listening,
        false,
        c::TEXT,
    );

    if let Some(error) = panel.error.as_deref() {
        p.text(
            INNER_X,
            baseline(VOICE_TOP + 166.0, 18.0, 12.0),
            &truncate_text(error, 64),
            12.0,
            Weight::Regular,
            c::WARNING,
        );
    }
    p.text(
        INNER_X,
        baseline(VOICE_TOP + 188.0, 18.0, 12.0),
        &format!(
            "{T_VOICE_EVENT}{}",
            panel.last_event.as_deref().unwrap_or(T_VOICE_NO_EVENT)
        ),
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    p.text(
        INNER_X,
        baseline(VOICE_TOP + 210.0, 18.0, 12.0),
        T_VOICE_DEGRADE,
        12.0,
        Weight::Regular,
        c::TEXT_FAINT,
    );
}

/// 面板按钮（描边矩形 + 居中文本；禁用时只画灰边灰字）。
fn voice_button(
    p: &mut Painter,
    geom: (f32, f32, f32, f32),
    label: &str,
    enabled: bool,
    primary: bool,
    color: Color32,
) {
    let button = rect(geom.0, geom.1, geom.0 + geom.2, geom.1 + geom.3);
    if enabled {
        if primary {
            p.fill_rrect(button, Corners::all(8.0), c::ACCENT_WASH);
        } else {
            p.fill_rrect(button, Corners::all(8.0), c::FIELD);
        }
        p.stroke_rrect(
            button,
            Corners::all(8.0),
            HAIR,
            if primary {
                c::ACCENT_LINE
            } else {
                c::LINE_STRONG
            },
        );
    } else {
        p.stroke_rrect(button, Corners::all(8.0), HAIR, c::LINE);
    }
    p.text_centered(
        geom.0 + geom.2 / 2.0,
        baseline(geom.1 + 7.0, 18.0, 12.0),
        label,
        12.0,
        Weight::Regular,
        if enabled { color } else { c::TEXT_FAINT },
    );
}

/// 画「关于与诊断 / 从原版导入对话配置」面板（只在用户点开过导航第六项后调用）。
///
/// 像素边界：面板打开前这条路径完全不执行；`--skia-screen`（无交互）不会创建
/// 导入状态，所以 12 屏基线逐字节不变。打开后的确认框/结果面板像素变化记录在
/// `docs/model-bridge-report.md`。
fn draw_import_overlay(p: &mut Painter) {
    let slot = crate::logic::upstream_import::shared_ui();
    if let Some(import) = slot.as_ref() {
        if import.open {
            draw_import_panel(p, import);
        }
    }
}

/// [`draw_import_overlay`] 的纯绘制部分（单测注入状态，不碰全局 Store）。
fn draw_import_panel(p: &mut Painter, import: &ImportUi) {
    let x0 = CONTENT_X;
    let y0 = DIAG_TOP;
    let x1 = x0 + DIAG_W;
    let y1 = y0 + DIAG_H;
    p.fill_rect(rect(x0, y0, x1, y1), c::PANEL);
    p.stroke_rrect(rect(x0, y0, x1, y1), Corners::all(16.0), HAIR, c::LINE);
    p.text(
        INNER_X,
        baseline(y0 + 18.0, 22.5, 15.0),
        T_DIAG_PANEL,
        15.0,
        Weight::SemiBold,
        c::TEXT,
    );
    p.text_right(
        x1 - 14.0,
        baseline(y0 + 20.0, 18.0, 12.0),
        T_DIAG_CLOSE,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    p.text(
        INNER_X,
        baseline(y0 + 48.0, 18.0, 12.0),
        T_DIAG_VERSION,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    hair_h(p, INNER_X, x1 - 22.0, y0 + 76.0, c::LINE);
    p.text(
        INNER_X,
        baseline(y0 + 92.0, 21.0, 14.0),
        T_IMPORT_H3,
        14.0,
        Weight::SemiBold,
        c::TEXT,
    );
    p.text(
        INNER_X,
        baseline(y0 + 118.0, 18.0, 12.0),
        T_IMPORT_SCOPE,
        12.0,
        Weight::Regular,
        c::TEXT_FAINT,
    );

    let busy = matches!(import.state, ImportState::Busy);
    let failed = matches!(import.state, ImportState::Failed(_));
    let done = matches!(import.state, ImportState::Done(_));
    let consent_visible = import.summary.is_none() || import.show_consent;

    if busy {
        p.text(
            INNER_X,
            baseline(y0 + 168.0, 20.0, 13.0),
            T_IMPORT_BUSY,
            13.0,
            Weight::Regular,
            c::TEXT_SECONDARY,
        );
        p.text(
            INNER_X,
            baseline(y0 + 196.0, 18.0, 12.0),
            "导入在后台线程完成；失败时不会改动已有配置。",
            12.0,
            Weight::Regular,
            c::TEXT_FAINT,
        );
        voice_button(
            p,
            IMPORT_CANCEL_HIT,
            T_IMPORT_CANCEL_BUSY,
            true,
            false,
            c::TEXT,
        );
        return;
    }

    if let ImportState::Failed(message) = &import.state {
        p.text(
            INNER_X,
            baseline(y0 + 164.0, 21.0, 13.0),
            "导入未完成",
            13.0,
            Weight::SemiBold,
            c::WARNING,
        );
        p.text(
            INNER_X,
            baseline(y0 + 192.0, 20.0, 12.0),
            &truncate_text(message, 58),
            12.0,
            Weight::Regular,
            c::TEXT_SECONDARY,
        );
        p.text(
            INNER_X,
            baseline(y0 + 218.0, 18.0, 12.0),
            "未写入任何内容；已导入的旧配置保持不变。",
            12.0,
            Weight::Regular,
            c::TEXT_FAINT,
        );
        voice_button(p, IMPORT_RETRY_HIT, T_IMPORT_RETRY, true, false, c::TEXT);
        voice_button(p, IMPORT_CLOSE_HIT, T_DIAG_CLOSE, true, false, c::TEXT);
        return;
    }

    if consent_visible && !failed && !done {
        // 未勾选前不读任何文件；文案逐字写清读取范围、DPAPI 边界与同用户边界。
        let mut top = y0 + 158.0;
        for line in T_IMPORT_RISK {
            p.text(
                INNER_X,
                baseline(top, 20.0, 12.0),
                line,
                12.0,
                Weight::Regular,
                c::TEXT_SECONDARY,
            );
            top += 22.0;
        }
        let (check_x, check_y, _, _) = IMPORT_CHECK_HIT;
        let box_rect = rect(check_x, check_y, check_x + 16.0, check_y + 16.0);
        if import.agreed {
            p.fill_rrect(box_rect, Corners::all(4.0), c::ACCENT_LINE);
            p.line(
                check_x + 3.5,
                check_y + 8.0,
                check_x + 7.0,
                check_y + 11.5,
                1.6,
                c::TEXT,
            );
            p.line(
                check_x + 7.0,
                check_y + 11.5,
                check_x + 12.5,
                check_y + 5.0,
                1.6,
                c::TEXT,
            );
        } else {
            p.stroke_rrect(box_rect, Corners::all(4.0), HAIR, c::LINE_STRONG);
        }
        p.text(
            check_x + 24.0,
            baseline(check_y - 1.0, 20.0, 12.0),
            T_IMPORT_AGREE,
            12.0,
            Weight::Regular,
            c::TEXT,
        );
        p.text(
            INNER_X,
            baseline(check_y + 26.0, 18.0, 12.0),
            "未勾选前不会读取原版目录。",
            12.0,
            Weight::Regular,
            c::TEXT_FAINT,
        );
        voice_button(p, IMPORT_CANCEL_HIT, T_IMPORT_CANCEL, true, false, c::TEXT);
        voice_button(
            p,
            IMPORT_START_HIT,
            T_IMPORT_START,
            import.agreed,
            true,
            c::ACCENT_TEXT,
        );
        return;
    }

    // 已导入 / 刚完成。
    let report = match &import.state {
        ImportState::Done(report) => Some(report.clone()),
        _ => import.summary.clone(),
    };
    if let Some(report) = report {
        let line = match &import.state {
            ImportState::Done(_) => format!(
                "已导入 {} 条模型配置、{} 个密钥。",
                report.models, report.keys
            ),
            _ => format!(
                "已导入 {} 条模型配置、{} 个密钥（{}）。",
                report.models, report.keys, report.imported_local
            ),
        };
        p.text(
            INNER_X,
            baseline(y0 + 164.0, 21.0, 13.0),
            &line,
            13.0,
            Weight::SemiBold,
            c::TEXT,
        );
        let names = if report.names.is_empty() {
            "未导入服务".to_string()
        } else {
            report.names.join("；")
        };
        let mut top = y0 + 192.0;
        for chunk in names.chars().collect::<Vec<_>>().chunks(56).take(4) {
            let text: String = chunk.iter().collect();
            p.text(
                INNER_X,
                baseline(top, 19.0, 12.0),
                &text,
                12.0,
                Weight::Regular,
                c::TEXT_MUTED,
            );
            top += 20.0;
        }
        p.text(
            INNER_X,
            baseline(top + 8.0, 18.0, 12.0),
            T_IMPORT_SAFE,
            12.0,
            Weight::Regular,
            c::TEXT_FAINT,
        );
        voice_button(
            p,
            IMPORT_REIMPORT_HIT,
            T_IMPORT_REIMPORT,
            true,
            false,
            c::TEXT,
        );
        voice_button(p, IMPORT_CLEAR_HIT, T_IMPORT_CLEAR, true, false, c::TEXT);
        voice_button(p, IMPORT_CLOSE_HIT, T_DIAG_CLOSE, true, false, c::TEXT);
        return;
    }

    // 理论上到不了：Idle + 无摘要 已在 consent 分支。
    p.text(
        INNER_X,
        baseline(y0 + 164.0, 20.0, 13.0),
        T_IMPORT_NONE,
        13.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );
    voice_button(p, IMPORT_CLOSE_HIT, T_DIAG_CLOSE, true, false, c::TEXT);
}

/// 渲染「设置 → 运行方式」整屏（1600×1000 CSS 点 → 2000×1250 设备像素）。
///
/// 数据来自真实设置（只读）；布局与像素和参考快照完全同一条绘制代码。
/// 由 `skia_painter::live::SkiaHost` 在 eframe 的 `PaintCallback` 里调用；
/// 离屏验收入口是 `too-desktop-egui --skia-screen <out.png> --screen settings-runtime`。
pub fn draw(p: &mut Painter) {
    sync_from_client();
    let data = current_data();
    let panel = lock_voice().clone();
    draw_with_voice(p, &data, &panel);
    // 导入面板只在用户点开过「关于与诊断」后才存在；离屏验收进程从不创建它。
    if crate::logic::upstream_import::has_ui() {
        draw_import_overlay(p);
    }
}

/// 用给定数据绘制整屏（真实数据与测试夹具共用，保证像素路径唯一）。
///
/// 不读全局语音状态：测试/离屏验收入口始终是空闲态（与改动前逐字节一致）。
pub fn draw_with(p: &mut Painter, data: &RuntimeScreenData) {
    draw_with_voice(p, data, &VoicePanel::default());
}

fn draw_with_voice(p: &mut Painter, data: &RuntimeScreenData, panel: &VoicePanel) {
    // ---- 背景 ----
    p.fill_rect(rect(0.0, 0.0, 1600.0, 1000.0), c::CANVAS);
    p.fill_rect(rect(0.0, 0.0, 1600.0, 44.0), c::SHELL);
    p.fill_rect(rect(0.0, 44.0, 224.0, 1000.0), c::SHELL);

    // ---- 分隔线（0.8px = 1 物理像素） ----
    hair_h(p, 0.0, 1600.0, 43.2, c::LINE); // 顶栏底边
    hair_v(p, 44.0, 1000.0, 223.2, c::LINE); // 侧栏右边
    hair_v(p, 44.0, 1000.0, 483.2, c::LINE); // 设置导航右边

    draw_appbar(p);
    draw_sidebar(p);
    draw_settings_nav(p);
    draw_content(p, data);

    // 语音面板只在用户点开后才画；空闲态不产生任何像素。
    if panel.open {
        draw_voice_panel(p, panel);
    }
}

/// 顶栏：wordmark + 面包屑 + 右侧工具组（与「设置 → 模型」同壳）。
fn draw_appbar(p: &mut Painter) {
    let (tw, th, rgba) = brand_icon_rgba();
    p.image_rgba(rect(30.19, 11.1, 51.19, 32.1), *tw, *th, rgba, 1.0);
    p.text_spaced(
        58.19,
        baseline(15.1, 13.0, 13.0),
        T_WORDMARK,
        13.0,
        Weight::Wordmark,
        c::TEXT,
        -0.4,
    );
    p.fill_rect(rect(127.8, 24.1, 131.8, 28.1), c::PINK);

    p.text(
        164.0,
        baseline(11.1, 21.0, 14.0),
        T_BREADCRUMB,
        14.0,
        Weight::SemiBold,
        c::TEXT,
    );

    hair_v(p, 13.6, 29.6, 1347.0, c::LINE);
    icon(p, "CircleHelp", 1365.5, 14.1, 15.0, c::TEXT_MUTED);
    icon(p, "Moon", 1398.0, 14.6, 14.0, c::TEXT_MUTED);
    icon(p, "Settings2", 1430.0, 14.6, 14.0, c::TEXT_MUTED);
    p.fill_rect(rect(1444.0, 11.6, 1447.0, 14.6), c::WARNING);
}

/// 左侧栏：主导航 5 项 + 底栏（任务中心/设置）。
fn draw_sidebar(p: &mut Painter) {
    let icons = [
        "UsersRound",
        "MessageCircleHeart",
        "Monitor",
        "Workflow",
        "Clapperboard",
    ];
    for (i, label) in SIDEBAR_NAV.iter().enumerate() {
        let y = 58.0 + 42.0 * i as f32;
        icon(p, icons[i], 19.0, y + 11.0, 16.0, c::TEXT_SECONDARY);
        p.text(
            45.0,
            baseline(y + 9.25, 19.5, 13.0),
            label,
            13.0,
            Weight::Regular,
            c::TEXT_SECONDARY,
        );
    }
    icon(p, "ListChecks", 19.0, 898.0 + 9.0, 15.0, c::TEXT_SECONDARY);
    p.text(
        44.0,
        baseline(898.0 + 7.5, 18.0, 12.0),
        SIDEBAR_BOTTOM[0],
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );
    p.fill_rrect(
        rect(9.0, 931.0, 214.2, 964.0),
        Corners::all(8.0),
        c::ACCENT_WASH,
    );
    icon(p, "Settings2", 19.0, 931.0 + 9.0, 15.0, c::ACCENT_TEXT);
    p.text(
        44.0,
        baseline(931.0 + 7.5, 18.0, 12.0),
        SIDEBAR_BOTTOM[1],
        12.0,
        Weight::Regular,
        c::ACCENT_TEXT,
    );
    // 异常点：参考图质心 (200.4, 947.6) CSS、r=3.5（不吸附，落在半设备像素）。
    p.fill_circle(200.4, 947.6, 3.5, c::WARNING);
}

/// 设置页左导航（6 项；本屏 active = 运行方式；参考图无焦点环；关于与诊断带异常点）。
fn draw_settings_nav(p: &mut Painter) {
    p.text(
        248.0,
        baseline(72.0, 33.0, 22.0),
        T_H1,
        22.0,
        Weight::Title,
        c::TEXT,
    );
    let icons = ["Cloud", "Mic", "CircleDot", "Cpu", "Sun", "Info"];
    for (i, (label, hint)) in SETTINGS_NAV.iter().enumerate() {
        let y = NAV_Y0 + NAV_STEP * i as f32;
        let active = i == 0;
        if active {
            p.fill_rrect(
                rect(NAV_X, y, NAV_X + NAV_W, y + NAV_H),
                Corners::all(12.0),
                c::ACCENT_WASH,
            );
            // 参考图里 active 项没有焦点环：唯一产生它的是全局
            // `button:focus-visible { outline: 2px solid var(--focus); outline-offset: 3px }`
            // （键盘焦点态），采集时焦点已 blur。这里不复刻焦点态，避免整块 1,561 px 的环带差异。
        }
        let strong_c = if active { c::ACCENT_TEXT } else { c::TEXT };
        icon(p, icons[i], 252.0, y + 22.5, 16.0, strong_c);
        p.text(
            280.0,
            baseline(y + 10.0, 21.0, 14.0),
            label,
            14.0,
            Weight::SemiBold,
            strong_c,
        );
        p.text(
            280.0,
            baseline(y + 33.0, 18.0, 12.0),
            hint,
            12.0,
            Weight::Regular,
            c::TEXT_MUTED,
        );
        if i == 5 {
            // 参考图质心 (451.6, 482.8) CSS、r=3.5。
            p.fill_circle(451.6, 482.8, 3.5, c::WARNING);
        }
    }
}

/// 方式卡（选中 = `--accent-line` 边 + `--accent-wash` 底 + `--accent-text` 文）。
///
/// 几何取自参考图（两列各 351.2×118，左缘 `INNER_X` / 910.0）。
fn draw_way_card(
    p: &mut Painter,
    x: f32,
    icon_name: &str,
    title: &str,
    hint: &str,
    selected: bool,
) {
    let card_rect = rect(x, 218.6, x + 351.2, 218.6 + 118.0);
    if selected {
        card(
            p,
            card_rect,
            Corners::all(12.0),
            HAIR,
            c::ACCENT_LINE,
            c::ACCENT_WASH,
        );
    } else {
        p.stroke_rrect(card_rect, Corners::all(12.0), HAIR, c::LINE);
    }
    let strong = if selected { c::ACCENT_TEXT } else { c::TEXT };
    let text_x = x + 0.8 + 10.0;
    icon(p, icon_name, text_x, 235.75, 22.0, strong);
    p.text(
        text_x,
        baseline(267.75, 22.5, 15.0),
        title,
        15.0,
        Weight::Medium,
        strong,
    );
    p.text(
        text_x,
        baseline(300.25, 19.2, 12.0),
        hint,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
}

/// 右侧内容：页头 + 运行方式卡 + 权限区。
fn draw_content(p: &mut Painter, data: &RuntimeScreenData) {
    // ---- 页头 ----
    p.text(
        CONTENT_X,
        baseline(76.0, 33.0, 22.0),
        T_H2,
        22.0,
        Weight::Title,
        c::TEXT,
    );
    p.text(
        CONTENT_X,
        baseline(115.0, 20.8, 13.0),
        T_SUB,
        13.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // ---- settings-card（16 圆角 / 1px --line / --panel 底）----
    let card_rect = rect(CONTENT_X, 153.8, CONTENT_X + 760.0, 153.8 + 533.8);
    card(p, card_rect, Corners::all(16.0), HAIR, c::LINE, c::PANEL);

    // 卡片内标题行：h3 15/600 + 右侧 text-button（RotateCcw 13 + 12px 文本）
    p.text(
        INNER_X,
        baseline(174.6 + (32.0 - 22.5) / 2.0, 22.5, 15.0),
        T_H2,
        15.0,
        Weight::SemiBold,
        c::TEXT,
    );
    icon(p, "RotateCcw", 1139.4, 184.1, 13.0, c::TEXT_SECONDARY);
    p.text(
        1156.4,
        baseline(181.6, 18.0, 12.0),
        T_RESET,
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );

    // ---- 方式选择（两列 grid，gap 12）----
    // 真实设置决定选中项；参考机（`local`）与参考图相同。
    draw_way_card(
        p,
        INNER_X,
        "Cpu",
        T_LOCAL,
        T_LOCAL_HINT,
        data.way == Way::Local,
    );
    draw_way_card(
        p,
        910.0,
        "Cloud",
        T_ONLINE,
        T_ONLINE_HINT,
        data.way == Way::Online,
    );

    // ---- .model-summary（grid 20px 1fr auto / gap 12 / padding 14 16 / --field 底）----
    let summary = rect(INNER_X, 352.6, INNER_X + 714.4, 352.6 + 71.6);
    card(p, summary, Corners::all(12.0), HAIR, c::LINE, c::FIELD);
    icon(p, "CircleDashed", 563.6, 379.4, 18.0, c::TEXT_FAINT);
    p.text(
        595.6,
        baseline(367.4, 21.0, 14.0),
        &data.ready_line(),
        14.0,
        Weight::SemiBold,
        c::TEXT,
    );
    p.text(
        595.6,
        baseline(391.4, 18.0, 12.0),
        &data.summary_line(),
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    // 「下载与导入」描边按钮（102×32，文本在左、ArrowRight 在右）
    let manage = rect(1142.8, 372.4, 1142.8 + 101.6, 372.4 + 32.0);
    p.stroke_rrect(manage, Corners::all(8.0), HAIR, c::LINE_STRONG);
    p.text(
        1153.6,
        baseline(379.4, 18.0, 12.0),
        T_MANAGE,
        12.0,
        Weight::Regular,
        c::TEXT,
    );
    icon(p, "ArrowRight", 1219.6, 381.4, 14.0, c::TEXT);

    // ---- 高级折叠行（closed <details>，只画 summary + 三角）----
    // summary 内容盒 y=442.2；三角按参考图覆盖率反解（见 `summary_triangle`）。
    summary_triangle(p);
    p.text(
        561.5,
        baseline(442.2, 22.5, 15.0),
        T_ADVANCED,
        15.0,
        Weight::SemiBold,
        c::TEXT,
    );

    // ---- 权限区 ----
    p.text(
        INNER_X,
        baseline(490.7, 22.5, 15.0),
        T_PERM_H3,
        15.0,
        Weight::SemiBold,
        c::TEXT,
    );
    p.text(
        INNER_X,
        baseline(525.2, 20.8, 13.0),
        T_PERM_NOTE,
        13.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // 三选按钮（2 列 gap 10 → 本屏 3 列）：真实 `permission` 决定选中项；
    // 本地模式下「只聊天」以外的权限 disabled。参考机 `confirm` 与参考图相同。
    // 列宽 = (714.4 - 2*10) / 3 = 231.466…；这里用实测 CSS 坐标。
    let cols = [(INNER_X, 231.46), (788.26, 231.46), (1029.72, 231.48)];
    let permissions = [
        (Permission::Chat, T_PERM_CHAT, T_PERM_CHAT_HINT),
        (Permission::Confirm, T_PERM_CONFIRM, T_PERM_CONFIRM_HINT),
        (Permission::Full, T_PERM_FULL, T_PERM_FULL_HINT),
    ];
    for (idx, (x, w)) in cols.iter().enumerate() {
        let r = rect(*x, 560.0, x + w, 632.0);
        let (permission, title, hint) = permissions[idx];
        let selected = data.permission == permission;
        let disabled = data.way == Way::Local && permission != Permission::Chat;
        if selected {
            // 选中态：accent-line 边 + accent-wash 底，整元素 opacity .38（本地 disabled）。
            group_alpha(p, r, 0.38, |p| {
                card(
                    p,
                    r,
                    Corners::all(12.0),
                    HAIR,
                    c::ACCENT_LINE,
                    c::ACCENT_WASH,
                );
                p.text(
                    x + 0.8 + 14.0,
                    baseline(574.5, 21.0, 14.0),
                    title,
                    14.0,
                    Weight::Medium,
                    c::ACCENT_TEXT,
                );
                p.text(
                    x + 0.8 + 14.0,
                    baseline(599.5, 18.0, 12.0),
                    hint,
                    12.0,
                    Weight::Regular,
                    c::TEXT_MUTED,
                );
            });
        } else if disabled {
            // 未选中 + disabled：只画 --line 边框与灰化的两行文本，整元素 opacity .38。
            group_alpha(p, r, 0.38, |p| {
                p.stroke_rrect(r, Corners::all(12.0), HAIR, c::LINE);
                p.text(
                    x + 0.8 + 14.0,
                    baseline(574.5, 21.0, 14.0),
                    title,
                    14.0,
                    Weight::Medium,
                    c::TEXT,
                );
                p.text(
                    x + 0.8 + 14.0,
                    baseline(599.5, 18.0, 12.0),
                    hint,
                    12.0,
                    Weight::Regular,
                    c::TEXT_MUTED,
                );
            });
        } else {
            p.stroke_rrect(r, Corners::all(12.0), HAIR, c::LINE);
            p.text(
                x + 0.8 + 14.0,
                baseline(574.5, 21.0, 14.0),
                title,
                14.0,
                Weight::Medium,
                c::TEXT,
            );
            p.text(
                x + 0.8 + 14.0,
                baseline(599.5, 18.0, 12.0),
                hint,
                12.0,
                Weight::Regular,
                c::TEXT_MUTED,
            );
        }
    }

    p.text(
        INNER_X,
        baseline(632.0, 20.8, 13.0),
        T_LOCAL_ONLY,
        13.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn palette_matches_theme_json() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/theme.json");
        let raw = std::fs::read_to_string(path).expect("读取 docs/theme.json");
        let v: serde_json::Value = serde_json::from_str(&raw).expect("theme.json 可解析");
        let dark = &v["colors"]["dark"];
        let expect = |key: &str| -> Color32 {
            let s = dark[key].as_str().unwrap_or("");
            crate::theme::parse_hex_color(s)
                .unwrap_or_default()
                .to_egui()
        };
        for (key, got) in [
            ("shell", c::SHELL),
            ("canvas", c::CANVAS),
            ("panel", c::PANEL),
            ("field", c::FIELD),
            ("text", c::TEXT),
            ("textSecondary", c::TEXT_SECONDARY),
            ("textMuted", c::TEXT_MUTED),
            ("textFaint", c::TEXT_FAINT),
            ("line", c::LINE),
            ("lineStrong", c::LINE_STRONG),
            ("accentText", c::ACCENT_TEXT),
            ("accentLine", c::ACCENT_LINE),
            ("accentWash", c::ACCENT_WASH),
            ("pink", c::PINK),
            ("focus", c::FOCUS),
            ("warning", c::WARNING),
        ] {
            assert_eq!(
                got,
                expect(key),
                "令牌 {key} 与 docs/theme.json 不一致（R1）"
            );
        }
    }

    #[test]
    fn text_is_verbatim_from_spec() {
        // ui-spec §3.3 逐字文案。
        assert_eq!(T_H1, "设置");
        assert_eq!(T_H2, "运行方式");
        assert_eq!(T_SUB, "选择本地或自定义在线，修改即时生效。");
        assert_eq!(T_RESET, "重新运行配置向导");
        assert_eq!(T_LOCAL, "本地");
        assert_eq!(T_LOCAL_HINT, "在本机运行，不联网，无使用费用；需下载模型");
        assert_eq!(T_ONLINE, "自定义在线");
        assert_eq!(T_ONLINE_HINT, "使用自己的在线服务，需自行申请 API Key");
        assert_eq!(
            T_MISSING,
            "未就绪：对话模型、语音识别、语音端点检测、唤醒词、角色语音、备用语音"
        );
        assert_eq!(T_MANAGE, "下载与导入");
        assert_eq!(T_ADVANCED, "高级：分别设置对话、语音识别与语音合成");
        assert_eq!(T_PERM_H3, "TA 能做多少事");
        assert_eq!(
            T_PERM_NOTE,
            "让 TA 帮你操作电脑时，要不要先问你。每个角色各自设置，这里改的是当前角色。"
        );
        assert_eq!(
            (T_PERM_CHAT, T_PERM_CHAT_HINT),
            ("只聊天", "只陪你聊天，不碰电脑")
        );
        assert_eq!(
            (T_PERM_CONFIRM, T_PERM_CONFIRM_HINT),
            ("每次先问我", "换壁纸、开游戏、整理文件前先问你")
        );
        assert_eq!(
            (T_PERM_FULL, T_PERM_FULL_HINT),
            ("放手做", "按你的话直接去做，不再询问")
        );
        assert_eq!(
            T_LOCAL_ONLY,
            "本地模式仅支持对话；操作电脑需使用自定义在线。"
        );
        // 设置导航文案与「设置 → 模型」同壳。
        assert_eq!(SETTINGS_NAV[0], ("运行方式", "本地或自定义在线"));
        assert_eq!(SETTINGS_NAV[3], ("模型", "下载哪些模型、放在哪里"));
        assert_eq!(SETTINGS_NAV[5], ("关于与诊断", "版本、运行状态和日志"));
    }

    #[test]
    fn icons_present_and_parse() {
        let raw = include_str!("../assets/icons.json");
        let value: serde_json::Value = serde_json::from_str(raw).expect("icons.json 必须可解析");
        let map = value.as_object().expect("icons.json 顶层为对象");
        for name in ICONS_USED {
            let paths = map
                .get(*name)
                .unwrap_or_else(|| panic!("缺少图标 {name}"))
                .as_array()
                .expect("图标为路径数组");
            assert!(!paths.is_empty(), "图标 {name} 没有路径");
            for p in paths {
                let d = p["d"].as_str().expect("路径有 d");
                assert!(
                    skia_safe::Path::from_svg(d).is_some(),
                    "图标 {name} 的 SVG 路径无法被 Skia 解析"
                );
            }
        }
    }

    /// 无 GPU 的布局冒烟：CPU 光栅 1:1 跑完整屏，检查关键色块落点。
    ///
    /// 用参考夹具（`local` + `confirm` + 0/6）而不是读真机，保证不同用户数据下断言稳定；
    /// 真实数据 ↔ 参考夹具的等价性由 [`real_data_is_consistent_with_reference_conditions`] 覆盖。
    /// CPU/GPU 的圆弧/文字 AA 不同，但**实心色块**必须完全一致，所以只断言纯色区域。
    #[test]
    fn draw_smoke_on_raster_canvas() {
        let mut surface = skia_safe::surfaces::raster_n32_premul((2000, 1250)).expect("CPU 画布");
        {
            let canvas = surface.canvas();
            let mut p = Painter::new(canvas, 1.25);
            draw_with(&mut p, &RuntimeScreenData::reference());
        }
        let img = surface.image_snapshot();
        let (w, h) = (img.width(), img.height());
        assert_eq!((w, h), (2000, 1250));
        let mut pix = vec![0u8; (w * h * 4) as usize];
        let info = skia_safe::ImageInfo::new(
            (w, h),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Premul,
            None,
        );
        assert!(img.read_pixels(
            &info,
            &mut pix,
            (w * 4) as usize,
            (0, 0),
            skia_safe::image::CachingHint::Allow,
        ));
        let at = |x: usize, y: usize| -> [u8; 3] {
            let i = (y * w as usize + x) * 4;
            [pix[i], pix[i + 1], pix[i + 2]]
        };
        // 纯色采样点（设备像素）：避开文字/图标/边框。
        assert_eq!(at(5, 5), [0x14, 0x14, 0x16], "顶栏 SHELL");
        assert_eq!(at(5, 800), [0x14, 0x14, 0x16], "侧栏 SHELL");
        assert_eq!(at(1500, 1000), [0x1b, 0x1b, 0x1e], "内容区 CANVAS");
        assert_eq!(at(1500, 400), [0x24, 0x24, 0x27], "卡片 PANEL");
        assert_eq!(at(1000, 490), [0x29, 0x29, 0x2d], "model-summary FIELD");
        assert_eq!(at(700, 290), [0x35, 0x25, 0x2e], "选中方式卡 ACCENT_WASH");
    }

    /// CPU 光栅渲染一整屏并返回 RGBA 像素（测试夹具/真实数据共用）。
    fn render_rgba(data: &RuntimeScreenData) -> Vec<u8> {
        let mut surface = skia_safe::surfaces::raster_n32_premul((2000, 1250)).expect("CPU 画布");
        {
            let canvas = surface.canvas();
            let mut p = Painter::new(canvas, 1.25);
            draw_with(&mut p, data);
        }
        let img = surface.image_snapshot();
        let (w, h) = (img.width(), img.height());
        let mut pix = vec![0u8; (w * h * 4) as usize];
        let info = skia_safe::ImageInfo::new(
            (w, h),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Premul,
            None,
        );
        assert!(img.read_pixels(
            &info,
            &mut pix,
            (w * 4) as usize,
            (0, 0),
            skia_safe::image::CachingHint::Allow,
        ));
        pix
    }

    /// 参考机条件下（本机）：真实数据应与参考夹具逐字相同 → 同一像素路径渲染相同。
    ///
    /// 不满足参考机条件（用户改成在线/装了模型）时只校验数据自洽，避免测试依赖本机数据。
    #[test]
    fn real_data_is_consistent_with_reference_conditions() {
        let data = current_data();
        assert_eq!(data.total, 6, "运行方式摘要固定 6 项（不含生图）");
        assert_eq!(data.ready + data.missing.len(), data.total);
        assert_eq!(
            data.ready_line(),
            format!("本地模型 {} / {} 已就绪", data.ready, data.total)
        );
        eprintln!(
            "真实运行方式数据：{data:?}（{} / {}）",
            data.ready_line(),
            data.summary_line()
        );
        if data != RuntimeScreenData::reference() {
            eprintln!("非参考机数据，跳过像素等价断言");
            return;
        }
        assert_eq!(data.ready_line(), T_READY);
        assert_eq!(data.summary_line(), T_MISSING);
        assert_eq!(
            render_rgba(&data),
            render_rgba(&RuntimeScreenData::reference())
        );
    }

    /// 语音面板的 CPU 光栅渲染（测试夹具；与真实 `draw()` 共用同一绘制函数）。
    fn render_rgba_panel(data: &RuntimeScreenData, panel: &VoicePanel) -> Vec<u8> {
        let mut surface = skia_safe::surfaces::raster_n32_premul((2000, 1250)).expect("CPU 画布");
        {
            let canvas = surface.canvas();
            let mut p = Painter::new(canvas, 1.25);
            draw_with_voice(&mut p, data, panel);
        }
        let img = surface.image_snapshot();
        let (w, h) = (img.width(), img.height());
        let mut pix = vec![0u8; (w * h * 4) as usize];
        let info = skia_safe::ImageInfo::new(
            (w, h),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Premul,
            None,
        );
        assert!(img.read_pixels(
            &info,
            &mut pix,
            (w * 4) as usize,
            (0, 0),
            skia_safe::image::CachingHint::Allow,
        ));
        pix
    }

    fn pixel_diff(left: &[u8], right: &[u8]) -> usize {
        left.iter().zip(right).filter(|(a, b)| a != b).count()
    }

    #[test]
    fn voice_texts_are_verbatim_degradation_wording() {
        assert_eq!(T_VOICE_PANEL, "语音与设备");
        assert_eq!(T_VOICE_WAKE, "唤醒词");
        assert_eq!(T_VOICE_START, "开始监听");
        assert_eq!(T_VOICE_STOP, "停止监听");
        assert_eq!(T_VOICE_TEST, "朗读测试");
        assert_eq!(T_VOICE_INTERRUPT, "打断");
        assert_eq!(T_VOICE_EVENT, "最近事件：");
        assert_eq!(voice::MSG_ENGINE_MISSING, "语音引擎未安装");
        assert_eq!(voice::MSG_MODELS_MISSING, "语音模型未下载");
        assert_eq!(voice::MSG_MODELS_HINT, "去「设置 → 模型」下载");
    }

    #[test]
    fn voice_panel_is_invisible_until_opened() {
        let reference = RuntimeScreenData::reference();
        let closed = render_rgba(&reference);
        let explicit_closed = render_rgba_panel(&reference, &VoicePanel::default());
        assert_eq!(closed, explicit_closed, "空闲态打开/关闭必须同一条像素路径");

        let opened = VoicePanel {
            open: true,
            health: VoiceHealth::unavailable(PathBuf::from("C:/missing-models")),
            ..VoicePanel::default()
        };
        let diff = pixel_diff(&closed, &render_rgba_panel(&reference, &opened));
        assert!(diff > 1_000, "展开语音面板应画出可见卡片，实际差异 {diff}");
    }

    #[test]
    fn import_panel_is_invisible_until_opened_and_consent_gate_draws() {
        let reference = RuntimeScreenData::reference();
        let closed = render_rgba(&reference);

        let consent = ImportUi::fixture(None, ImportState::Idle);
        let opened = render_rgba_import(&reference, &consent);
        let diff = pixel_diff(&closed, &opened);
        eprintln!("[import-panel] 确认框相对静态屏差异像素：{diff}");
        assert!(
            diff > 20_000,
            "确认框必须画出可见面板与风险说明，实际差异 {diff}"
        );

        let report = crate::logic::upstream_import::ImportReport {
            models: 2,
            keys: 2,
            names: vec!["在线服务（api.example.com）".to_string()],
            imported_local: "2026-11-29 13:00".to_string(),
            skipped: 0,
        };
        let done = ImportUi::fixture(Some(report.clone()), ImportState::Done(report));
        let done_pixels = render_rgba_import(&reference, &done);
        let done_diff = pixel_diff(&opened, &done_pixels);
        eprintln!("[import-panel] 结果页相对确认框差异像素：{done_diff}");
        assert!(done_diff > 1_000, "结果面板应有可见变化，实际 {done_diff}");
        // 结果文案不含密钥；只显示数量/服务名。
        assert!(T_IMPORT_SAFE.contains("DPAPI"));
    }

    fn render_rgba_import(data: &RuntimeScreenData, import: &ImportUi) -> Vec<u8> {
        let mut surface = skia_safe::surfaces::raster_n32_premul((2000, 1250)).expect("CPU 画布");
        {
            let canvas = surface.canvas();
            let mut p = Painter::new(canvas, 1.25);
            draw_with(&mut p, data);
            draw_import_panel(&mut p, import);
        }
        let img = surface.image_snapshot();
        let (w, h) = (img.width(), img.height());
        let mut pix = vec![0u8; (w * h * 4) as usize];
        let info = skia_safe::ImageInfo::new(
            (w, h),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Premul,
            None,
        );
        assert!(img.read_pixels(
            &info,
            &mut pix,
            (w * 4) as usize,
            (0, 0),
            skia_safe::image::CachingHint::Allow,
        ));
        pix
    }

    #[test]
    fn import_texts_are_verbatim_user_facing() {
        assert_eq!(T_IMPORT_H3, "从原版导入对话配置");
        assert_eq!(T_IMPORT_AGREE, "我已了解以上风险，并同意只在本机读取一次");
        assert_eq!(T_IMPORT_START, "同意并导入");
        assert_eq!(T_IMPORT_CLEAR, "清除已导入配置");
        assert!(T_IMPORT_RISK.iter().any(|line| line.contains("DPAPI")));
        assert!(T_IMPORT_RISK.iter().any(|line| line.contains("不上传")));
        assert!(T_IMPORT_RISK
            .iter()
            .any(|line| line.contains("同一 Windows 用户")));
    }

    #[test]
    fn voice_panel_states_draw_without_panicking() {
        let reference = RuntimeScreenData::reference();
        let base = render_rgba(&reference);
        let mut states = Vec::new();
        states.push(VoicePanel {
            open: true,
            ..VoicePanel::default()
        });
        states.push(VoicePanel {
            open: true,
            health: VoiceHealth {
                engine: Some(PathBuf::from("C:/app/too-voice.exe")),
                missing_models: vec![
                    voice::VoiceModelPart::Asr,
                    voice::VoiceModelPart::Wake,
                    voice::VoiceModelPart::Tts,
                ],
                models_root: PathBuf::from("C:/data/models"),
            },
            engine: EnginePhase::Stopped,
            ..VoicePanel::default()
        });
        states.push(VoicePanel {
            open: true,
            use_wake: false,
            busy: false,
            health: VoiceHealth {
                engine: Some(PathBuf::from("C:/app/too-voice.exe")),
                missing_models: Vec::new(),
                models_root: PathBuf::from("C:/data/models"),
            },
            engine: EnginePhase::Ready,
            listening: true,
            device: Some("麦克风 (USB)".into()),
            last_event: Some("听到唤醒词「图零零」".into()),
            error: None,
        });
        states.push(VoicePanel {
            open: true,
            health: VoiceHealth::unavailable(PathBuf::from("C:/missing-models")),
            engine: EnginePhase::Faulted,
            error: Some("本地语音组件已停止（3）".into()),
            ..VoicePanel::default()
        });
        for (index, state) in states.iter().enumerate() {
            let rendered = render_rgba_panel(&reference, state);
            assert_eq!(rendered.len(), base.len(), "状态 {index} 画布尺寸");
            assert!(
                pixel_diff(&base, &rendered) > 1_000,
                "状态 {index} 应画出面板"
            );
        }
    }

    /// 视觉验收：把展开态落盘成 PNG（默认不跑；手动 `--ignored` 检查排版）。
    #[test]
    #[ignore = "把语音面板展开态写成 PNG，供人工检查排版"]
    fn render_voice_panel_snapshot() {
        let reference = RuntimeScreenData::reference();
        let missing = VoicePanel {
            open: true,
            health: VoiceHealth {
                engine: Some(PathBuf::from("C:/app/resources/voice-engine/too-voice.exe")),
                missing_models: vec![voice::VoiceModelPart::Asr, voice::VoiceModelPart::Tts],
                models_root: PathBuf::from("C:/data/models"),
            },
            engine: EnginePhase::Stopped,
            last_event: Some("等待唤醒".into()),
            ..VoicePanel::default()
        };
        let ready = VoicePanel {
            open: true,
            use_wake: true,
            health: VoiceHealth {
                engine: Some(PathBuf::from("C:/app/resources/voice-engine/too-voice.exe")),
                missing_models: Vec::new(),
                models_root: PathBuf::from("C:/data/models"),
            },
            engine: EnginePhase::Ready,
            listening: true,
            device: Some("麦克风 (USB Audio)".into()),
            last_event: Some("识别：今天天气怎么样？".into()),
            ..VoicePanel::default()
        };
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("out");
        std::fs::create_dir_all(&dir).unwrap();
        for (name, panel) in [
            ("voice-panel-missing.png", &missing),
            ("voice-panel-ready.png", &ready),
        ] {
            let pixels = render_rgba_panel(&reference, panel);
            let image = image::RgbaImage::from_raw(2000, 1250, pixels).expect("RGBA 尺寸");
            let path = dir.join(name);
            image.save(&path).expect("写 PNG");
            eprintln!("语音面板快照 → {}", path.display());
        }
    }

    #[test]
    fn voice_panel_lines_match_health_and_phase() {
        let mut panel = VoicePanel::default();
        assert_eq!(voice_engine_line(&panel), "语音引擎未安装");
        assert!(voice_models_line(&panel).starts_with("语音模型未下载："));

        panel.health = VoiceHealth {
            engine: Some(PathBuf::from("C:/app/too-voice.exe")),
            missing_models: Vec::new(),
            models_root: PathBuf::from("C:/data/models"),
        };
        panel.engine = EnginePhase::Stopped;
        assert_eq!(voice_engine_line(&panel), "语音引擎：未启动");
        assert_eq!(voice_models_line(&panel), "语音模型：已就绪");

        panel.engine = EnginePhase::Ready;
        assert_eq!(voice_engine_line(&panel), "语音引擎：运行中");
        panel.engine = EnginePhase::Faulted;
        assert_eq!(voice_engine_line(&panel), "语音引擎：出错");
    }

    #[test]
    fn truncate_text_keeps_room_for_ellipsis() {
        assert_eq!(truncate_text("短", 4), "短");
        assert_eq!(truncate_text("一二三四五", 4), "一二三四…");
    }

    /// 数据接线生效：在线 + 放手做会改变选中卡/权限卡的绘制（像素差异 > 0）。
    #[test]
    fn online_and_full_permission_change_pixels() {
        let reference = RuntimeScreenData::reference();
        let changed = RuntimeScreenData {
            way: Way::Online,
            permission: Permission::Full,
            ..reference.clone()
        };
        let base = render_rgba(&reference);
        let other = render_rgba(&changed);
        assert_eq!(base.len(), other.len());
        let diff = base
            .iter()
            .zip(other.iter())
            .filter(|(left, right)| left != right)
            .count();
        assert!(
            diff > 10_000,
            "切换方式/权限应造成明显像素变化，实际 {diff}"
        );
    }
}
