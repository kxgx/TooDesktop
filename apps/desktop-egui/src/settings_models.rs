//! 「设置 → 模型」屏幕的像素级复刻（`SettingsPage section='models'` + `ModelGuide`）。
//!
//! 规范来源：`docs/ui-spec.md` §3.2（★最高优先）与 `docs/theme.json`（取 Studio v6 后最终值，
//! 见风险点 R1）；几何/文案逐项对照 Electron 原版实测
//! （`apps/desktop-egui/out/reference-geometry.json`，参考图 `docs/pixel-ref/settings-models-dark.png`）。
//!
//! **画笔：Skia GPU（Ganesh/GL）**。本屏是本工程第一块迁移到 Skia 的屏幕：
//! 绘制全部由 [`draw`] 完成（Skia `Painter`），egui 只负责窗口/布局/输入与
//! `PaintCallback` 挂载（见 `skia_painter::live`）。旧的 egui 画笔实现已删除，
//! 避免同一屏维护两套绘制代码；egui 画笔只剩历史对照（`crate::egui_pen`，已无屏幕使用）。
//!
//! 坐标系：**1 逻辑点 = 1 CSS 像素**（窗口 1600×1000 点，125% DPI 下 1 点 = 1.25 物理像素）。
//! 矩形/边框边缘吸附到物理像素网格（Chromium 的像素吸附）；文字基线按 Blink 行盒公式
//! `baseline = top + (line_height - 1.2em)/2 + ascent`（ascent = 1em，hhea 度量）吸附整物理像素；
//! **文字 x 不吸附**（Chromium 保留分数设备像素，Skia 逐字形量化到 1/64 设备像素，
//! 这是文字逐像素归零的关键，见 `docs/skia-canvas-report.md` §3.3）。
//!
//! 字重：`assets/fonts/` 由 `tools/build-fonts.py` 把 TooDesktopSans.woff2 按 400/500/600/650
//! 实例化（Skia 与 rustybuzz 共用同一份 ttf，见 `skia_painter::fonts`）。
//! 图标为 lucide（`tools/extract-icons.mjs` 抽出的 SVG 路径，stroke-width 1.65，圆头圆角）；
//! Skia 侧用 `Path::from_svg` 原样解析（与 Chromium 的 SVG 渲染同语义）。

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use egui::Color32;

use crate::logic::download::{self, DownloadPhase, RowPhase};
use crate::logic::{core, models};
use crate::pixels::{baseline, rect_px, snap, HAIR};
use crate::skia_painter::fonts::Weight;
use crate::skia_painter::painter::{Corners, Painter, RectF};

// ---------------------------------------------------------------------------
// 设计令牌（docs/theme.json colors.dark，Studio v6 后最终值）
// ---------------------------------------------------------------------------

/// 深色主题令牌常量。测试 `palette_matches_theme_json` 保证与 docs/theme.json 一致。
#[allow(missing_docs)]
pub mod c {
    use egui::Color32;
    /// `--shell`
    pub const SHELL: Color32 = Color32::from_rgb(0x14, 0x14, 0x16);
    /// `--canvas`
    pub const CANVAS: Color32 = Color32::from_rgb(0x1b, 0x1b, 0x1e);
    /// `--panel`
    pub const PANEL: Color32 = Color32::from_rgb(0x24, 0x24, 0x27);
    /// `--text`
    pub const TEXT: Color32 = Color32::from_rgb(0xed, 0xed, 0xf0);
    /// `--text-secondary`
    pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xc4, 0xc4, 0xce);
    /// `--text-muted`
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(0xa1, 0xa1, 0xad);
    /// `--line`
    pub const LINE: Color32 = Color32::from_rgb(0x30, 0x30, 0x34);
    /// `--line-strong`
    pub const LINE_STRONG: Color32 = Color32::from_rgb(0x41, 0x41, 0x49);
    /// `--primary-bg`
    pub const PRIMARY_BG: Color32 = Color32::from_rgb(0xf0, 0x8a, 0xa8);
    /// `--primary-text`
    pub const PRIMARY_TEXT: Color32 = Color32::from_rgb(0x2a, 0x15, 0x20);
    /// `--accent-text`
    pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0xf5, 0xa3, 0xbc);
    /// `--accent-wash`
    pub const ACCENT_WASH: Color32 = Color32::from_rgb(0x35, 0x25, 0x2e);
    /// `--pink`
    pub const PINK: Color32 = Color32::from_rgb(0xe8, 0x71, 0x91);
    /// `--focus`（= --blue-text）
    pub const FOCUS: Color32 = Color32::from_rgb(0x7e, 0xce, 0xf4);
    /// `--warning`
    pub const WARNING: Color32 = Color32::from_rgb(0xf3, 0xd1, 0x5a);
}

// ---------------------------------------------------------------------------
// 文案（逐字来自 docs/ui-spec.md §3.2/§3.0；测试保证逐字一致）
// ---------------------------------------------------------------------------

/// 顶栏字标。
pub const T_WORDMARK: &str = "TooDesktop";
/// 面包屑（pageTitles.settings）。
pub const T_BREADCRUMB: &str = "设置";

/// 侧栏导航项（label）。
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

/// 导航 h1。
pub const T_H1: &str = "设置";
/// 内容 h2。
pub const T_H2: &str = "模型";
/// 页头说明（原样两行，换行位置与原版排版一致；拼接后逐字等于 ui-spec 文案）。
pub const HEADER_P: &[&str] = &[
    "本地运行所需的模型。导入模型包可一次完成配置，也可按清单逐项下载。模型包：语音（约 6.5 GB）、对话与语音（约 27 GB）、本",
    "地视频生成 H3、全部模型；后两者仅适用于 x64 + NVIDIA。",
];

/// ModelGuide 头：`{n} / {m} 已就绪` 的参考快照（本机 7 项、0 项就绪）。
///
/// 绘制时用真实数据（[`ModelScreenData::ready_line`]），这个常量用于测试/无数据降级对照；
/// 参考机（采集机）上两者逐字相同，因此像素基线不变。
pub const T_READY: &str = "0 / 7 已就绪";
/// 硬件行参考快照：`本机：{gpu} · {vram} GB 显存 · {ram} GB 内存`（采集机实测数据）。
///
/// 绘制时用 too-core `hardware` 的真实结果（[`HardwareView::line`]）；无显卡时降级为
/// `本机：未检测到可用显卡 · {ram} GB 内存`（`docs/ui-spec.md:450`）。
pub const T_HW: &str = "本机：NVIDIA GeForce RTX 4070 Ti SUPER · 15.7 GB 显存 · 59.8 GB 内存";
/// 头部按钮。
pub const T_OPEN_FOLDER: &str = "打开模型文件夹";
pub const T_RECHECK: &str = "重新检测";

/// 一键下载卡：`一键下载本地模型`。
pub const T_DOWNLOAD: &str = "一键下载本地模型";
/// 下载中标题（ui-spec §3.2）。
pub const T_RUNNING: &str = "正在下载";
/// 暂停标题。
pub const T_PAUSED: &str = "已暂停";
/// 有失败项标题。
pub const T_FAILED: &str = "有几项没下好";
/// 全部完成标题。
pub const T_DONE: &str = "本地模型都装好了";
/// 无速度时的运行中说明（上游 `正在连接…`）。
pub const T_CONNECTING: &str = "正在连接…";
/// 主按钮：暂停。
pub const T_PAUSE: &str = "暂停";
/// 主按钮：继续下载。
pub const T_CONTINUE: &str = "继续下载";
/// 主按钮：失败后重试。
pub const T_RETRY: &str = "重试";
/// 主按钮：计划计算中。
pub const T_PREPARING: &str = "准备中…";
/// 暂停态的说明行。
pub const T_CONTINUE_HINT: &str = "点「继续下载」接着下";
/// 下载失败兜底文案（与 `downloadFailure` 的通用分支一致）。
pub const T_NETWORK_FAILED: &str = "网络断了或太慢，已下的部分会保留，点「重试」接着下";
/// 手动导入：选择文件对话框标题。
pub const T_PICK_MODEL_FILE: &str = "选择下载好的模型文件";
/// 手动导入：文件选择中。
pub const T_PICKING: &str = "正在选择文件…";
/// 手动导入：开始放入。
pub const T_PUTTING: &str = "正在放入模型…";
/// 下载进行中不允许同时导入（避免两边写同一个 models/）。
pub const T_IMPORT_BUSY: &str = "正在下载模型，先暂停下载再导入";
/// 一键下载行（原样两行，拼接后逐字等于 ui-spec 模板实参）。
pub const DOWNLOAD_LINE: &[&str] = &[
    "对话、听懂你说话、TA 的声音、生图 · 共 20.1 GB · 约 34 分钟 · 存到模型文件夹 · 生图模",
    "型仅限个人非商业使用",
];
/// 主按钮 `开始下载`。
pub const T_START: &str = "开始下载";
/// 手动区 summary。
pub const T_MANUAL: &str = "自己下载、拖入文件（已经下好了文件时用）";
/// 底注。
pub const T_DIR: &str = "模型文件夹：软件数据 / models";
/// H3 折叠卡 summary。
pub const T_MORE: &str = "更多：本地视频生成 · MiniMax H3";

// ---------------------------------------------------------------------------
// 真实数据（P1）：too-core 硬件 + 模型目录扫描 + 下载/导入状态
// ---------------------------------------------------------------------------

/// 硬件行视图：有 GPU 时 `本机：{gpu} · {vram} GB 显存 · {ram} GB 内存`，
/// 无 GPU 时 `本机：未检测到可用显卡 · {ram} GB 内存`（`docs/ui-spec.md:450`）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HardwareView {
    /// 显卡名称（DXGI）。
    pub gpu: Option<String>,
    /// 显存 GB。
    pub vram_gb: Option<f64>,
    /// 物理内存 GB。
    pub ram_gb: Option<f64>,
}

impl HardwareView {
    /// 从 too-core 结果构造；拿不到显卡时仍保留物理内存（降级态）。
    fn from_core(hardware: Option<&core::Hardware>) -> Self {
        let gpu = hardware
            .and_then(|hardware| hardware.gpu.clone())
            .filter(|gpu| !gpu.is_empty());
        let vram_gb = hardware
            .and_then(|hardware| hardware.vram_gb)
            .filter(|vram| *vram > 0.0);
        let ram_gb = hardware
            .map(|hardware| hardware.ram_gb)
            .filter(|ram| *ram > 0.0)
            .or_else(core::total_ram_gb);
        Self {
            gpu,
            vram_gb,
            ram_gb,
        }
    }

    /// 参考图里的整行文案（换机器时按真实硬件变化）。
    pub fn line(&self) -> String {
        let Some(gpu) = self.gpu.as_deref().filter(|gpu| !gpu.is_empty()) else {
            return match self.ram_gb {
                Some(ram) => format!("本机：未检测到可用显卡 · {} GB 内存", format_gb(ram)),
                None => "本机：未检测到可用显卡".to_string(),
            };
        };
        let mut line = format!("本机：{gpu}");
        if let Some(vram) = self.vram_gb {
            line.push_str(&format!(" · {} GB 显存", format_gb(vram)));
        }
        if let Some(ram) = self.ram_gb {
            line.push_str(&format!(" · {} GB 内存", format_gb(ram)));
        }
        line
    }
}

/// 一键下载的实时状态（逻辑层 [`download::DownloadState`] 的别名）。
///
/// 空闲态与参考图逐像素一致（不画进度条、按钮仍是「开始下载」）；只有真正开始
/// 下载/暂停/失败/完成后才改变标题、说明行、按钮与进度条。
pub type DownloadView = download::DownloadState;

/// 「设置 → 模型」一帧所需的真实数据。
#[derive(Debug, Clone, PartialEq)]
pub struct ModelScreenData {
    /// 硬件行。
    pub hardware: HardwareView,
    /// 已就绪模型数。
    pub ready: usize,
    /// 清单总项数（参考机 7）。
    pub total: usize,
    /// 逐项状态（模型清单；参考图折叠态不显示，展开后使用）。
    pub models: Vec<models::ModelStatus>,
    /// 当前在用的对话模型文件名。
    pub chat_model: Option<String>,
    /// 一键下载状态（`draw` 每帧从 [`download::downloads`] 取实时值）。
    pub download: DownloadView,
}

impl ModelScreenData {
    /// 读本机真实数据：too-core 硬件 + `models/**` 扫描。
    ///
    /// 硬件检测失败不走 panic：保留物理内存，显示「未检测到可用显卡」降级态；
    /// 模型目录缺失/为空时全部模型为未就绪（参考图就是 0 / 7）。
    pub fn load() -> Self {
        let hardware = core::hardware().ok();
        let inventory = models::scan_models(&models::models_dir(), hardware.as_ref());
        Self {
            hardware: HardwareView::from_core(hardware.as_ref()),
            ready: inventory.ready,
            total: inventory.total,
            models: inventory.models,
            chat_model: inventory.chat_model,
            download: DownloadView::idle(),
        }
    }

    /// 头部计数行：`{n} / {m} 已就绪`（逐字同 `model-guide.tsx:131`）。
    pub fn ready_line(&self) -> String {
        format!("{} / {} 已就绪", self.ready, self.total)
    }

    /// 硬件行（逐字同 `model-guide.tsx:132`）。
    pub fn hardware_line(&self) -> String {
        self.hardware.line()
    }

    /// 参考机默认态（0 / 7 + 采集机硬件）：测试夹具与基线对照。
    #[cfg(test)]
    fn reference_fixture() -> Self {
        Self {
            hardware: HardwareView {
                gpu: Some("NVIDIA GeForce RTX 4070 Ti SUPER".to_string()),
                vram_gb: Some(15.7),
                ram_gb: Some(59.8),
            },
            ready: 0,
            total: 7,
            models: Vec::new(),
            chat_model: None,
            download: DownloadView::idle(),
        }
    }
}

/// 全屏数据：首次绘制时读真机，之后「重新检测」/「开始下载」原地更新。
fn screen_data() -> &'static Mutex<ModelScreenData> {
    static DATA: OnceLock<Mutex<ModelScreenData>> = OnceLock::new();
    DATA.get_or_init(|| Mutex::new(ModelScreenData::load()))
}

fn lock_data() -> std::sync::MutexGuard<'static, ModelScreenData> {
    screen_data()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

/// 当前真实数据快照（诊断/测试用）。
pub fn current_data() -> ModelScreenData {
    lock_data().clone()
}

/// 手动导入区的瞬时状态（文件选择中 / 导入进度 / 结果或错误）。
///
/// 与 [`ModelScreenData`] 分开存放：导入是用户动作的一次性反馈，不参与模型扫描，
/// 空闲时为空 → 绘制路径与参考图逐像素一致。
#[derive(Debug, Clone, Default, PartialEq)]
struct ImportView {
    /// 是否正在选择/导入。
    busy: bool,
    /// too-core 的阶段文案（「正在解压：…」「正在放入：…」）。
    stage: String,
    /// 当前文件名。
    name: String,
    /// 0..1。
    progress: f64,
    /// 结果摘要（`已导入：…` / `未导入 …：…`）或错误文案。
    message: Option<String>,
    /// `message` 是否为错误（红色）。
    error: bool,
}

fn import_view() -> &'static Mutex<ImportView> {
    static VIEW: OnceLock<Mutex<ImportView>> = OnceLock::new();
    VIEW.get_or_init(|| Mutex::new(ImportView::default()))
}

fn lock_import() -> std::sync::MutexGuard<'static, ImportView> {
    import_view()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

/// GB 文案：保留一位小数，整数不带 `.0`（`15.7`、`59.8`、`8`）。
fn format_gb(value: f64) -> String {
    let rounded = core::round1(value);
    if (rounded - rounded.trunc()).abs() < 1e-9 {
        format!("{rounded:.0}")
    } else {
        format!("{rounded:.1}")
    }
}

/// 本屏用到的全部图标（测试保证 `assets/icons.json` 里存在）。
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
    "FolderOpen",
    "RefreshCw",
    "Download",
];

// ---------------------------------------------------------------------------
// 几何常量（CSS 像素；来源 reference-geometry.json + 规范 §3.2）
// ---------------------------------------------------------------------------

/// 页头说明第 1 行的分段绘制（x 为 CSS 坐标）。
///
/// Chromium 对全角右括号「）」应用 -0.5em 的前进宽度压缩（`GB）、` 实测压缩 8px），
/// rustybuzz 不应用该 GPOS 调整；为保证行内每个字与参考图同位，
/// 以参考图实测的分段起点绘制。三段拼接后逐字等于 [HEADER_P] 第一行。
///
/// 第三段 x：egui 版是 1252.8（吸附到整物理像素 1566）；Skia 不吸附文字 x，
/// 按参考图墨迹质心反推为 **1253.1**（+0.3 设备像素，尾段最大差 93 → 69）。
pub const HEADER_P_L1_RUNS: &[(f32, &str)] = &[
    (
        524.0,
        "本地运行所需的模型。导入模型包可一次完成配置，也可按清单逐项下载。模型包：语音（约 6.5 GB）",
    ),
    (1104.8, "、对话与语音（约 27 GB）"),
    (1253.1, "、本"),
];

// ---------------------------------------------------------------------------
// 品牌图标（resources/branding/icon-128.png，缩放到 26 物理像素绘制）
// ---------------------------------------------------------------------------

/// 品牌图标 26×26 设备像素位图（RGBA8，非预乘）。
///
/// Chromium 把 `<img>`（21×21 CSS = 26.25 设备像素）的绘制矩形吸附成整设备像素
/// (38,14)-(64,40)，即 26×26；离线对比缩放核（128→26）实测**双线性族**最接近参考图
/// （`>2` 色阶像素 454→288、最大差 33→17，对比 egui 版用的 Lanczos3），
/// 故用 `FilterType::Triangle` 预缩放到 26×26 后按 1:1 设备像素绘制。
/// 实际渲染的位图残差 386 px（max 42；>`2` 263 px），是 Chromium GPU 图像采样核的
/// 不可精确复现部分（质心偏差 <0.1 设备像素，非位移）。
pub(crate) fn brand_icon_rgba() -> &'static (u32, u32, Vec<u8>) {
    static ICON: OnceLock<(u32, u32, Vec<u8>)> = OnceLock::new();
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

/// 1 物理像素横线（`x0..x1` 为 CSS 坐标，y 为 CSS 线位置 [y, y+HAIR]）。
fn hair_h(p: &mut Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    p.fill_rect(rect(x0, y, x1, y + HAIR), color);
}

/// 1 物理像素竖线。
fn hair_v(p: &mut Painter, y0: f32, y1: f32, x: f32, color: Color32) {
    p.fill_rect(rect(x, y0, x + HAIR, y1), color);
}

/// lucide 图标：Chromium 对 SVG 的 paint offset 做整设备像素吸附（验证卡实测更准）。
fn icon(p: &mut Painter, name: &str, x: f32, y: f32, size: f32, color: Color32) {
    p.icon(name, snap(x), snap(y), size, color);
}

/// 卡片 = 不透明填充 + 1 物理像素内边框。
///
/// 用「先填边框色、再填内圆角」的两次覆盖（与 Chromium 对不透明背景的 box 绘制顺序一致），
/// 实测比 even-odd 环带更接近参考图（圆弧处）。仅描边无填充的按钮用 [`Painter::stroke_rrect`]。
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

/// `<details>` 折叠三角（实心右指，垂直居中于 `y0..y1`）。
///
/// **不做物理像素吸附**：参考图实测左缘落在半设备像素上（683.5 = 546.8 CSS × 1.25），
/// 整列覆盖率恰为 50%；吸附到 683.0 会让整个标记错半个物理像素（逐像素差 139 级）。
/// 顶点按参考图覆盖率反解（16×16 超采样拟合，覆盖率误差 1.0）。
fn triangle(p: &mut Painter, x: f32, y0: f32, x_tip: f32, y1: f32, color: Color32) {
    let mid = (y0 + y1) / 2.0;
    p.fill_polygon(&[(x, y0), (x, y1), (x_tip, mid)], color);
}

// ---------------------------------------------------------------------------
// 屏幕绘制（Skia GPU；1600×1000 逻辑像素）
// ---------------------------------------------------------------------------

/// 渲染「设置 → 模型」整屏（1600×1000 CSS 点 → 2000×1250 设备像素）。
///
/// 数据来自本机真实逻辑（首次调用读 too-core `hardware` + 扫描 `models/**`，之后
/// 「重新检测」/「开始下载」原地更新）；一键下载状态每帧从 [`download::downloads`] 取
/// 实时值，因此后台线程推进时本屏只负责重绘。空闲态与参考图逐像素一致。
/// 由 `skia_painter::live::SkiaHost` 在 eframe 的 `PaintCallback` 里调用；
/// 离屏验收入口是 `too-desktop-egui --skia-screen <out.png> --screen settings-models`。
pub fn draw(p: &mut Painter) {
    let mut data = lock_data().clone();
    data.download = download::downloads().state();
    let import = lock_import().clone();
    draw_with_import(p, &data, &import);
}

/// 用给定数据绘制整屏（测试夹具用；导入区按空闲态绘制）。
pub fn draw_with(p: &mut Painter, data: &ModelScreenData) {
    draw_with_import(p, data, &ImportView::default());
}

/// 真实数据 + 导入瞬时状态绘制（[`draw`] 与测试共用的唯一像素路径）。
fn draw_with_import(p: &mut Painter, data: &ModelScreenData, import: &ImportView) {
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
    draw_content(p, data, import);
}

/// 顶栏：wordmark + 面包屑 + 右侧工具组（问号/主题/运行状态）。
fn draw_appbar(p: &mut Painter) {
    // wordmark：图标 21×21 + 字标 + 4×4 粉点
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

    // 面包屑
    p.text(
        164.0,
        baseline(11.1, 21.0, 14.0),
        T_BREADCRUMB,
        14.0,
        Weight::SemiBold,
        c::TEXT,
    );

    // 工具组分隔竖线 + 三个图标按钮
    hair_v(p, 13.6, 29.6, 1347.0, c::LINE);
    icon(p, "CircleHelp", 1365.5, 14.1, 15.0, c::TEXT_MUTED);
    icon(p, "Moon", 1398.0, 14.6, 14.0, c::TEXT_MUTED);
    icon(p, "Settings2", 1430.0, 14.6, 14.0, c::TEXT_MUTED);
    // 运行状态点（3.2×2.4 CSS = 4×3 物理像素，warning = 有需要处理的问题）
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
    // 底栏：任务中心
    icon(p, "ListChecks", 19.0, 898.0 + 9.0, 15.0, c::TEXT_SECONDARY);
    p.text(
        44.0,
        baseline(898.0 + 7.5, 18.0, 12.0),
        SIDEBAR_BOTTOM[0],
        12.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );
    // 底栏：设置（active）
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
    // 异常点：参考图实测圆心 (250.5, 1184.5) 设备像素 = (200.4, 947.6) CSS、r=3.5
    // （egui 版的 snap(947.2) 会把圆心落到 1184.0，差半个设备像素 → 用未吸附值）。
    p.fill_circle(200.4, 947.6, 3.5, c::WARNING);
}

/// 设置页左导航（6 项，模型项 active + 焦点环；关于与诊断带异常点）。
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
        let y = 127.0 + 65.0 * i as f32;
        let active = i == 3;
        if active {
            p.fill_rrect(
                rect(240.0, y, 467.2, y + 61.0),
                Corners::all(12.0),
                c::ACCENT_WASH,
            );
            // 焦点环（outline: 2px solid var(--focus)，offset 2px）。
            // Chromium 把环带像素吸附为恰好 2 物理像素（实测外缘在边框外 3.2px 处）。
            let ring = rect(236.8, y - 3.2, 470.4, y + 64.4);
            p.stroke_rrect(ring, Corners::all(14.8), 1.6, c::FOCUS);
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
            // 参考图实测圆心 (564.5, 603.5) 设备像素 = (451.6, 482.8) CSS、r=3.5。
            p.fill_circle(451.6, 482.8, 3.5, c::WARNING);
        }
    }
}

/// 头部「打开模型文件夹」按钮几何（CSS px；绘制与命中区共用）。
const BTN_OPEN: (f32, f32, f32, f32) = (1034.0, 204.8, 126.6, 32.0);
/// 头部「重新检测」按钮几何。
const BTN_RECHECK: (f32, f32, f32, f32) = (1170.6, 204.8, 90.6, 32.0);
/// 一键下载卡主按钮（开始下载 / 暂停 / 继续下载 / 重试）几何。
const BTN_START: (f32, f32, f32, f32) = (1154.8, 304.8, 89.6, 32.0);
/// 手动区 summary 行命中区（不新增绘制：点它打开文件选择器导入模型）。
const BTN_IMPORT: (f32, f32, f32, f32) = (524.0, 380.0, 760.0, 28.0);
/// 导入状态/结果行（summary 与底注之间）的行盒顶边。
const IMPORT_LINE_TOP: f32 = 408.6;

/// 整体阶段 → 一键下载卡标题。
fn download_title(phase: DownloadPhase) -> &'static str {
    match phase {
        DownloadPhase::Idle => T_DOWNLOAD,
        DownloadPhase::Planning | DownloadPhase::Running => T_RUNNING,
        DownloadPhase::Paused => T_PAUSED,
        DownloadPhase::Failed => T_FAILED,
        DownloadPhase::Done => T_DONE,
    }
}

/// 主按钮文案；`None` 表示全部装好（上游完成态不显示按钮）。
fn download_button(phase: DownloadPhase) -> Option<&'static str> {
    match phase {
        DownloadPhase::Idle => Some(T_START),
        DownloadPhase::Planning => Some(T_PREPARING),
        DownloadPhase::Running => Some(T_PAUSE),
        DownloadPhase::Paused => Some(T_CONTINUE),
        DownloadPhase::Failed => Some(T_RETRY),
        DownloadPhase::Done => None,
    }
}

/// 是否画进度条：参考图空闲态与完成态都不画（空闲态保持既有像素）。
fn shows_download_progress(phase: DownloadPhase) -> bool {
    !matches!(phase, DownloadPhase::Idle | DownloadPhase::Done)
}

/// 说明行（两行 + 第一行颜色）：逐条沿用上游 `OneClickDownload` 的文案。
fn download_lines(data: &ModelScreenData) -> (String, String, Color32) {
    let state = &data.download;
    let done = download::format_size(state.completed_bytes);
    let total = download::format_size(state.total_bytes);
    match state.phase {
        DownloadPhase::Idle => (
            DOWNLOAD_LINE[0].to_string(),
            DOWNLOAD_LINE[1].to_string(),
            c::TEXT_SECONDARY,
        ),
        DownloadPhase::Planning => {
            let summary = if state.rows.is_empty() {
                "正在准备下载…".to_string()
            } else {
                format!(
                    "{} · 共 {}",
                    download::kinds_summary(&state.rows),
                    download::format_size(state.total_bytes)
                )
            };
            (
                format!("准备中 {} / {}", state.prepared_files, state.planned_files),
                summary,
                c::TEXT_SECONDARY,
            )
        }
        DownloadPhase::Running => {
            let row = state.current_row();
            match row.map(|row| row.phase) {
                Some(RowPhase::Verifying) => {
                    let kind = row.map(|row| row.kind);
                    (
                        format!(
                            "正在检查{}模型",
                            kind.map(download::short_name).unwrap_or("")
                        ),
                        format!("{done} / {total}"),
                        c::TEXT_SECONDARY,
                    )
                }
                Some(RowPhase::Installing) => {
                    let (kind, stage) = row
                        .map(|row| (row.kind, row.stage.clone()))
                        .unwrap_or((models::ModelKind::Llm, None));
                    (
                        format!("正在装好{}模型", download::short_name(kind)),
                        stage.unwrap_or_else(|| format!("{done} / {total}")),
                        c::TEXT_SECONDARY,
                    )
                }
                _ if state.bytes_per_second > 0 => {
                    let left = state.total_bytes.saturating_sub(state.completed_bytes);
                    (
                        format!("已下载 {done} / {total}"),
                        format!(
                            "速度 {} · 还要{}",
                            download::format_speed(state.bytes_per_second),
                            download::format_duration(left as f64 / state.bytes_per_second as f64)
                        ),
                        c::TEXT_SECONDARY,
                    )
                }
                _ => (
                    T_CONNECTING.to_string(),
                    format!(
                        "{} · 共 {}",
                        download::kinds_summary(&state.rows),
                        download::format_size(state.total_bytes)
                    ),
                    c::TEXT_SECONDARY,
                ),
            }
        }
        DownloadPhase::Paused => (
            format!("已下载 {done} / {total}"),
            T_CONTINUE_HINT.to_string(),
            c::TEXT_SECONDARY,
        ),
        DownloadPhase::Failed => (
            ellipsize(state.error.as_deref().unwrap_or(T_NETWORK_FAILED), 46),
            format!("已下载 {done} / {total}"),
            c::WARNING,
        ),
        DownloadPhase::Done => (
            format!("{} / {} 已就绪", data.ready, data.total),
            String::new(),
            c::TEXT_SECONDARY,
        ),
    }
}

/// 单行省略（Painter 不做自动换行；CJK 每字约 1em，按字符数截断）。
fn ellipsize(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// 右侧内容：页头 + 模型卡 + H3 折叠卡。
///
/// 模型条目清单在 `<details>` 折叠内容里（参考图折叠态），本屏保持折叠；
/// 真实逐项状态由 [`ModelScreenData::models`] 提供。
fn draw_content(p: &mut Painter, data: &ModelScreenData, import: &ImportView) {
    let ready_line = data.ready_line();
    let hardware_line = data.hardware_line();
    // 页头
    p.text(
        524.0,
        baseline(76.0, 33.0, 22.0),
        T_H2,
        22.0,
        Weight::Title,
        c::TEXT,
    );
    let p1 = baseline(115.0, 20.8, 13.0);
    for (x, s) in HEADER_P_L1_RUNS {
        p.text(*x, p1, s, 13.0, Weight::Regular, c::TEXT_MUTED);
    }
    p.text(
        524.0,
        baseline(135.8, 20.8, 13.0),
        HEADER_P[1],
        13.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // 模型卡（settings-card）
    let card_rect = rect(524.0, 174.6, 1284.0, 471.9);
    card(p, card_rect, Corners::all(16.0), HAIR, c::LINE, c::PANEL);

    // ModelGuide 头（真实计数/硬件；参考机上与静态快照逐字相同）
    p.text(
        546.8,
        baseline(195.4, 22.5, 15.0),
        &ready_line,
        15.0,
        Weight::Medium,
        c::TEXT,
    );
    icon(p, "Cpu", 546.8, 229.8, 13.0, c::TEXT_MUTED);
    p.text(
        564.8,
        baseline(225.9, 20.8, 13.0),
        &hardware_line,
        13.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );
    button(
        p,
        BTN_OPEN.0,
        BTN_OPEN.1,
        BTN_OPEN.2,
        "FolderOpen",
        15.0,
        T_OPEN_FOLDER,
    );
    button(
        p,
        BTN_RECHECK.0,
        BTN_RECHECK.1,
        BTN_RECHECK.2,
        "RefreshCw",
        15.0,
        T_RECHECK,
    );
    hair_h(p, 546.8, 1261.2, 260.7, c::LINE); // 头下边框

    // 一键下载卡：标题/说明/按钮/进度随真实 DownloadState 切换；
    // Idle 分支与参考图逐像素一致（不画进度条，说明行原文案、按钮「开始下载」）。
    let phase = data.download.phase;
    let dl = rect(546.8, 273.5, 1261.2, 367.6);
    card(
        p,
        dl,
        Corners::all(12.0),
        HAIR,
        c::ACCENT_TEXT,
        c::ACCENT_WASH,
    );
    icon(p, "Download", 563.6, 311.55, 18.0, c::ACCENT_TEXT);
    p.text(
        593.6,
        baseline(288.3, 22.5, 15.0),
        download_title(phase),
        15.0,
        Weight::Medium,
        c::TEXT,
    );
    let (line1, line2, line1_color) = download_lines(data);
    p.text(
        593.6,
        baseline(313.8, 19.5, 13.0),
        &line1,
        13.0,
        Weight::Regular,
        line1_color,
    );
    if !line2.is_empty() {
        p.text(
            593.6,
            baseline(333.3, 19.5, 13.0),
            &line2,
            13.0,
            Weight::Regular,
            c::TEXT_SECONDARY,
        );
    }
    // 主按钮（内容纵向位置实测对齐：比常规按钮内容高 1 物理像素）
    if let Some(label) = download_button(phase) {
        let btn = rect(
            BTN_START.0,
            BTN_START.1,
            BTN_START.0 + BTN_START.2,
            BTN_START.1 + BTN_START.3,
        );
        p.fill_rrect(btn, Corners::all(8.0), c::PRIMARY_BG);
        icon(p, "Download", 1165.6, 313.55, 14.0, c::PRIMARY_TEXT);
        p.text(
            1185.6,
            baseline(311.0, 18.0, 12.0),
            label,
            12.0,
            Weight::Medium,
            c::PRIMARY_TEXT,
        );
    }
    // 进度条：参考图空闲态不画；运行/暂停/失败显示底轨 + 真实汇总进度。
    if shows_download_progress(phase) {
        let track = rect(593.6, 345.6, 1244.4, 349.6);
        p.fill_rrect(track, Corners::all(2.0), c::LINE);
        let ratio = f64::from(data.download.ratio());
        if ratio > 0.0 {
            let filled = rect(593.6, 345.6, 593.6 + 650.8 * ratio as f32, 349.6);
            p.fill_rrect(filled, Corners::all(2.0), c::ACCENT_TEXT);
        }
    }

    // 手动区 summary（折叠）+ 三角标记；导入中把 summary 换成真实阶段文案。
    triangle(p, 546.8, 392.24, 554.16, 400.8, c::TEXT_SECONDARY);
    let manual = if import.busy && !import.stage.is_empty() {
        ellipsize(&import.stage, 44)
    } else {
        T_MANUAL.to_string()
    };
    // 文本 x 实测对齐参考图（Chromium summary 文本略偏左）
    p.text(
        559.55,
        baseline(385.6, 19.5, 13.0),
        &manual,
        13.0,
        Weight::Regular,
        c::TEXT_SECONDARY,
    );
    // 导入进度/结果（无导入时不画 → 空闲态像素不变）。
    if import.busy {
        if !import.name.is_empty() {
            let line = format!(
                "{}（{:.0}%）",
                ellipsize(&import.name, 40),
                import.progress * 100.0
            );
            p.text(
                546.8,
                baseline(IMPORT_LINE_TOP, 18.0, 12.0),
                &line,
                12.0,
                Weight::Regular,
                c::TEXT_MUTED,
            );
        }
    } else if let Some(message) = &import.message {
        p.text(
            546.8,
            baseline(IMPORT_LINE_TOP, 18.0, 12.0),
            &ellipsize(message, 58),
            12.0,
            Weight::Regular,
            if import.error {
                c::WARNING
            } else {
                c::TEXT_MUTED
            },
        );
    }

    // 底注
    p.text(
        546.8,
        baseline(433.1, 18.0, 12.0),
        T_DIR,
        12.0,
        Weight::Regular,
        c::TEXT_MUTED,
    );

    // H3 折叠卡
    let more = rect(524.0, 489.9, 1284.0, 554.0);
    card(p, more, Corners::all(16.0), HAIR, c::LINE, c::PANEL);
    triangle(p, 546.8, 517.87, 554.88, 527.73, c::TEXT);
    p.text(
        561.6,
        baseline(510.7, 22.5, 15.0),
        T_MORE,
        15.0,
        Weight::SemiBold,
        c::TEXT,
    );
}

/// 通用描边按钮（icon 15 + 6px gap + 12px 文本；`打开模型文件夹`/`重新检测`）。
fn button(p: &mut Painter, x: f32, y: f32, w: f32, icon_name: &str, icon_size: f32, label: &str) {
    let r = rect(x, y, x + w, y + 32.0);
    p.stroke_rrect(r, Corners::all(8.0), HAIR, c::LINE_STRONG);
    icon(p, icon_name, x + 10.8, y + 8.5, icon_size, c::TEXT);
    p.text(
        x + 10.8 + icon_size + 6.0,
        baseline(y + 7.0, 18.0, 12.0),
        label,
        12.0,
        Weight::Regular,
        c::TEXT,
    );
}

// ---------------------------------------------------------------------------
// 交互（四个命中区；仅供桌面壳调用）
// ---------------------------------------------------------------------------

/// 主按钮点击后的动作（把阶段映射拆成纯函数，便于单测）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartAction {
    /// 暂停（当前项子进程会被终止，断点保留）。
    Pause,
    /// 生成新计划并启动（开始 / 继续 / 重试）。
    Start,
    /// 计划中或已全部完成：忽略点击。
    Ignore,
}

fn start_action(phase: DownloadPhase) -> StartAction {
    match phase {
        DownloadPhase::Running => StartAction::Pause,
        DownloadPhase::Planning | DownloadPhase::Done => StartAction::Ignore,
        DownloadPhase::Idle | DownloadPhase::Paused | DownloadPhase::Failed => StartAction::Start,
    }
}

/// 命中测试与动作：打开模型文件夹 / 重新检测 / 开始（暂停/继续/重试）下载 / 手动导入。
///
/// 只在交互模式由 `main.rs` 调用；截图模式没有点击事件。命中区域与 [`draw_content`]
/// 的几何共用常量，不额外绘制任何东西（空闲态参考图像素不受影响）。
pub fn interact(ui: &mut egui::Ui, screen_id: &str) {
    if screen_id != "settings-models" {
        return;
    }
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
    if clicked(ui, BTN_OPEN, "settings-models-open") {
        if let Err(error) = models::open_models_folder() {
            eprintln!("[settings-models] {error}");
        }
    }
    if clicked(ui, BTN_RECHECK, "settings-models-recheck") {
        *lock_data() = ModelScreenData::load();
        ui.ctx().request_repaint();
    }
    if clicked(ui, BTN_START, "settings-models-start") {
        match start_action(download::downloads().state().phase) {
            StartAction::Pause => download::downloads().pause(),
            StartAction::Start => start_download(ui.ctx().clone()),
            StartAction::Ignore => {}
        }
        ui.ctx().request_repaint();
    }
    if clicked(ui, BTN_IMPORT, "settings-models-import") {
        start_import(ui.ctx().clone());
        ui.ctx().request_repaint();
    }
}

/// `开始下载` / `继续下载` / `重试`：用屏幕快照的真实硬件+就绪状态生成计划并启动后台下载。
/// 完成后（`finished`）重新扫描 `models/**` 并重绘，头部 `0 / 7` 会变成真实的 `N / 7`。
fn start_download(ctx: egui::Context) {
    if lock_import().busy {
        // 与上游 `model-download` 的导入互斥提示一致：红色错误行进下载卡。
        download::downloads().note_error(T_IMPORT_BUSY);
        ctx.request_repaint();
        return;
    }
    let snapshot = lock_data().clone();
    let vram = snapshot.hardware.vram_gb.unwrap_or(0.0);
    let ready: Vec<models::ModelKind> = snapshot
        .models
        .iter()
        .filter(|model| model.ready)
        .map(|model| model.kind)
        .collect();
    let seed = download::plan_seed(&models::models_dir(), vram, &ready);
    let notify_ctx = ctx.clone();
    let notify: download::Notify = Arc::new(move || notify_ctx.request_repaint());
    let finished_ctx = ctx.clone();
    let finished: download::Notify = Arc::new(move || {
        // 下载/安装改动了 models/**：完成后自动重扫（0/7 → N/7）。
        let loaded = ModelScreenData::load();
        *lock_data() = loaded;
        finished_ctx.request_repaint();
    });
    if let Err(error) = download::downloads().start(seed, notify, finished) {
        eprintln!("[settings-models] {error}");
    }
    ctx.request_repaint();
}

/// `导入模型包…`：后台线程弹 rfd 文件选择器，再用 too-core `import` 放进 `models/`。
///
/// 取消（关掉对话框）保持安静（上游 `paths.length === 0` 直接返回）；失败显示核心的
/// 中文文案；结果按上游格式显示「已导入：…」「未导入 …：…」。
fn start_import(ctx: egui::Context) {
    {
        let mut view = lock_import();
        if view.busy {
            return;
        }
        if download::downloads().state().phase.is_active() {
            view.message = Some(T_IMPORT_BUSY.to_string());
            view.error = true;
            drop(view);
            ctx.request_repaint();
            return;
        }
        *view = ImportView {
            busy: true,
            stage: T_PICKING.to_string(),
            ..ImportView::default()
        };
    }
    ctx.request_repaint();
    std::thread::spawn(move || {
        let Some(paths) = download::pick_model_files().filter(|paths| !paths.is_empty()) else {
            *lock_import() = ImportView::default();
            ctx.request_repaint();
            return;
        };
        {
            let mut view = lock_import();
            view.stage = T_PUTTING.to_string();
            view.name.clear();
            view.message = None;
        }
        ctx.request_repaint();
        let models_dir = models::models_dir();
        let progress_ctx = ctx.clone();
        let result = download::import_files(
            &paths,
            &models_dir,
            move |progress| {
                let mut view = lock_import();
                view.stage = progress.stage;
                view.name = progress.name;
                view.progress = progress.progress;
                drop(view);
                progress_ctx.request_repaint();
            },
            IMPORT_TIMEOUT,
        );
        // 先刷新模型状态（data 锁），再写导入视图（import 锁）：与 draw 的加锁顺序一致。
        let loaded = ModelScreenData::load();
        *lock_data() = loaded;
        {
            let mut view = lock_import();
            view.busy = false;
            view.stage.clear();
            view.name.clear();
            view.progress = 0.0;
            match result {
                Ok(result) => {
                    view.message = download::import_summary(&result);
                    view.error = false;
                }
                Err(error) => {
                    view.message = Some(error.message);
                    view.error = true;
                }
            }
        }
        ctx.request_repaint();
    });
}

/// 手动导入的超时上限（大压缩包在慢盘上解压可能很久；不做更细的看护）。
const IMPORT_TIMEOUT: Duration = Duration::from_secs(6 * 60 * 60);

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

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
            ("text", c::TEXT),
            ("textSecondary", c::TEXT_SECONDARY),
            ("textMuted", c::TEXT_MUTED),
            ("line", c::LINE),
            ("lineStrong", c::LINE_STRONG),
            ("primaryBg", c::PRIMARY_BG),
            ("primaryText", c::PRIMARY_TEXT),
            ("accentText", c::ACCENT_TEXT),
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
        // 页头说明：两行拼接后逐字等于 ui-spec §3.2 本页头部文案。
        let joined = HEADER_P.join("");
        assert!(joined.starts_with("本地运行所需的模型。导入模型包可一次完成配置，也可按清单逐项下载。模型包：语音（约 6.5 GB）、对话与语音（约 27 GB）、本地视频生成 H3、全部模型；后两者仅适用于 x64 + NVIDIA。"));
        // 分段绘制的行 1 拼接后逐字等于原行。
        let l1: String = HEADER_P_L1_RUNS.iter().map(|(_, s)| *s).collect();
        assert_eq!(l1, HEADER_P[0]);
        // 一键下载行：拼接后逐字等于 ui-spec §3.2 一键下载行模板实参。
        let line = DOWNLOAD_LINE.join("");
        assert_eq!(
            line,
            "对话、听懂你说话、TA 的声音、生图 · 共 20.1 GB · 约 34 分钟 · 存到模型文件夹 · 生图模型仅限个人非商业使用"
        );
        // 导航文案逐字（ui-spec §3.2 文案清单）。
        assert_eq!(SETTINGS_NAV[3], ("模型", "下载哪些模型、放在哪里"));
        assert_eq!(T_MANUAL, "自己下载、拖入文件（已经下好了文件时用）");
        assert_eq!(T_MORE, "更多：本地视频生成 · MiniMax H3");
        assert_eq!(T_DIR, "模型文件夹：软件数据 / models");
        assert_eq!(T_H1, "设置");
        assert_eq!(T_H2, "模型");
        // 一键下载各阶段文案（`docs/ui-spec.md` §3.2）。
        assert_eq!(T_DOWNLOAD, "一键下载本地模型");
        assert_eq!(T_RUNNING, "正在下载");
        assert_eq!(T_PAUSED, "已暂停");
        assert_eq!(T_FAILED, "有几项没下好");
        assert_eq!(T_DONE, "本地模型都装好了");
        assert_eq!(T_START, "开始下载");
        assert_eq!(T_PAUSE, "暂停");
        assert_eq!(T_CONTINUE, "继续下载");
        assert_eq!(T_RETRY, "重试");
        assert_eq!(T_CONNECTING, "正在连接…");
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

    /// 无 GPU 的布局冒烟：用 CPU 光栅画布 1:1 跑完整屏，检查关键色块落点。
    ///
    /// CPU/GPU 的圆弧/文字 AA 不同，但**实心色块**必须完全一致，所以这里只断言纯色区域。
    #[test]
    fn draw_smoke_on_raster_canvas() {
        let mut surface = skia_safe::surfaces::raster_n32_premul((2000, 1250)).expect("CPU 画布");
        {
            let canvas = surface.canvas();
            let mut p = Painter::new(canvas, 1.25);
            draw_with(&mut p, &ModelScreenData::reference_fixture());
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
        assert_eq!(at(1500, 800), [0x1b, 0x1b, 0x1e], "内容区 CANVAS");
        assert_eq!(at(1500, 500), [0x24, 0x24, 0x27], "模型卡 PANEL");
        assert_eq!(at(1500, 415), [0xf0, 0x8a, 0xa8], "主按钮 PRIMARY_BG");
        assert_eq!(at(700, 356), [0x35, 0x25, 0x2e], "下载卡 ACCENT_WASH");
    }

    /// 参考机真实数据的格式化必须与参考快照逐字一致（本屏像素基线不变的前提）。
    #[test]
    fn data_lines_match_reference_snapshot() {
        let data = ModelScreenData::reference_fixture();
        assert_eq!(data.ready_line(), T_READY);
        assert_eq!(data.hardware_line(), T_HW);
        assert_eq!(format_gb(15.7), "15.7");
        assert_eq!(format_gb(59.8), "59.8");
        assert_eq!(format_gb(8.0), "8");
    }

    /// 无显卡/无模型文件时是参考一致的降级态：保留内存、计数 0 / 7。
    #[test]
    fn degraded_hardware_and_models_keep_reference_shape() {
        let hardware = HardwareView {
            gpu: None,
            vram_gb: None,
            ram_gb: Some(59.8),
        };
        assert_eq!(hardware.line(), "本机：未检测到可用显卡 · 59.8 GB 内存");
        assert_eq!(HardwareView::default().line(), "本机：未检测到可用显卡");
        let data = ModelScreenData {
            hardware,
            ready: 0,
            total: 7,
            models: Vec::new(),
            chat_model: None,
            download: DownloadView::idle(),
        };
        assert_eq!(data.ready_line(), "0 / 7 已就绪");
    }

    /// 本机真实数据：计数与逐项状态自洽；若正好是采集机（RTX 4070 Ti SUPER、0 / 7），
    /// 则必须逐字等于参考快照（像素验收的守卫）。
    #[test]
    fn real_data_is_consistent_and_matches_reference_machine() {
        let data = ModelScreenData::load();
        assert_eq!(data.total, data.models.len());
        assert_eq!(
            data.ready,
            data.models.iter().filter(|model| model.ready).count()
        );
        if data.hardware.gpu.as_deref() == Some("NVIDIA GeForce RTX 4070 Ti SUPER")
            && data.ready == 0
            && data.total == 7
        {
            assert_eq!(data.ready_line(), T_READY, "真实计数应与参考图逐字相同");
            assert_eq!(
                data.hardware_line(),
                T_HW,
                "too-core 真实硬件行应与参考图逐字相同"
            );
        }
    }

    /// 主按钮在各阶段的行为：运行中暂停、暂停/失败/空闲开始、计划中与完成态忽略。
    #[test]
    fn start_button_action_follows_phase() {
        assert_eq!(start_action(DownloadPhase::Idle), StartAction::Start);
        assert_eq!(start_action(DownloadPhase::Planning), StartAction::Ignore);
        assert_eq!(start_action(DownloadPhase::Running), StartAction::Pause);
        assert_eq!(start_action(DownloadPhase::Paused), StartAction::Start);
        assert_eq!(start_action(DownloadPhase::Failed), StartAction::Start);
        assert_eq!(start_action(DownloadPhase::Done), StartAction::Ignore);
        for (phase, label) in [
            (DownloadPhase::Idle, Some(T_START)),
            (DownloadPhase::Planning, Some(T_PREPARING)),
            (DownloadPhase::Running, Some(T_PAUSE)),
            (DownloadPhase::Paused, Some(T_CONTINUE)),
            (DownloadPhase::Failed, Some(T_RETRY)),
            (DownloadPhase::Done, None),
        ] {
            assert_eq!(download_button(phase), label);
        }
    }

    /// 一键下载进度态（准备中/下载中/暂停/失败/完成）都走同一条绘制路径，不 panic。
    #[test]
    fn download_states_draw_without_panicking() {
        let item = models::LocalModelItem {
            id: "llm-9b".to_string(),
            kind: models::ModelKind::Llm,
            file: "Qwen3.5-9B-Q4_K_M.gguf".to_string(),
            bytes: 21_545_024_048,
            sha256: "a".repeat(64),
            license: "Apache-2.0".to_string(),
            urls: vec!["https://modelscope.cn/models/x/files".to_string()],
            archive: false,
            min_vram_gb: Some(8.0),
        };
        let plan = models::DownloadPlan {
            rows: vec![models::DownloadRow {
                id: item.id.clone(),
                kind: item.kind,
                file: item.file.clone(),
                bytes: item.bytes,
                have: 0,
                license: item.license.clone(),
                source: "modelscope.cn".to_string(),
            }],
            total_bytes: item.bytes,
            remaining_bytes: item.bytes,
            need_bytes: item.bytes,
            free_bytes: None,
            enough: true,
            folder: PathBuf::from("C:/"),
        };
        let mut states = Vec::new();
        states.push(DownloadView::from_plan(&plan)); // Planning
        let mut running = DownloadView::from_plan(&plan);
        running.begin_running();
        running.start_row(0);
        running.apply_progress(
            0,
            &download::DownloadProgress {
                phase: download::ProgressPhase::Downloading,
                completed_bytes: 21_000_000_000,
                total_bytes: item.bytes,
                bytes_per_second: 10 * 1024 * 1024,
            },
        );
        states.push(running);
        let mut paused = DownloadView::from_plan(&plan);
        paused.begin_running();
        paused.start_row(0);
        paused.mark_paused(0, 1024);
        paused.finish(true);
        states.push(paused);
        let mut failed = DownloadView::from_plan(&plan);
        failed.begin_running();
        failed.start_row(0);
        failed.mark_failed(0, T_NETWORK_FAILED, 0);
        failed.finish(false);
        states.push(failed);
        let mut done = DownloadView::from_plan(&plan);
        done.begin_running();
        done.start_row(0);
        done.mark_done(0);
        done.finish(false);
        states.push(done);

        for state in states {
            let mut data = ModelScreenData::reference_fixture();
            data.download = state;
            let mut surface =
                skia_safe::surfaces::raster_n32_premul((2000, 1250)).expect("CPU 画布");
            let canvas = surface.canvas();
            let mut p = Painter::new(canvas, 1.25);
            draw_with(&mut p, &data);
        }
    }

    /// 各阶段说明行逐字沿用上游（`model-guide.tsx` 的 `OneClickDownload`）。
    #[test]
    fn download_lines_follow_upstream_wording() {
        let mut data = ModelScreenData::reference_fixture();
        assert_eq!(download_title(data.download.phase), T_DOWNLOAD);
        let (line1, line2, _) = download_lines(&data);
        assert_eq!(line1, DOWNLOAD_LINE[0]);
        assert_eq!(line2, DOWNLOAD_LINE[1]);
        assert_eq!(download_button(data.download.phase), Some(T_START));

        let item = models::LocalModelItem {
            id: "asr".to_string(),
            kind: models::ModelKind::Asr,
            file: "asr.tar.bz2".to_string(),
            bytes: 100,
            sha256: "a".repeat(64),
            license: "Apache-2.0".to_string(),
            urls: vec!["https://example.com/a".to_string()],
            archive: true,
            min_vram_gb: None,
        };
        let plan = models::DownloadPlan {
            rows: vec![models::DownloadRow {
                id: item.id.clone(),
                kind: item.kind,
                file: item.file.clone(),
                bytes: item.bytes,
                have: 0,
                license: item.license.clone(),
                source: "example.com".to_string(),
            }],
            total_bytes: 100,
            remaining_bytes: 100,
            need_bytes: 100,
            free_bytes: None,
            enough: true,
            folder: PathBuf::from("C:/"),
        };
        let mut state = DownloadView::from_plan(&plan);
        data.download = state.clone();
        assert_eq!(download_title(data.download.phase), T_RUNNING);
        let (line1, _, _) = download_lines(&data);
        assert_eq!(line1, "准备中 0 / 1");

        state.begin_running();
        state.start_row(0);
        data.download = state.clone();
        let (line1, _, _) = download_lines(&data);
        assert_eq!(line1, T_CONNECTING);

        state.apply_progress(
            0,
            &download::DownloadProgress {
                phase: download::ProgressPhase::Downloading,
                completed_bytes: 50,
                total_bytes: 100,
                bytes_per_second: 10,
            },
        );
        data.download = state;
        let (line1, line2, _) = download_lines(&data);
        assert_eq!(line1, "已下载 1 MB / 1 MB");
        assert!(line2.starts_with("速度 10 B/s · 还要"), "{line2}");
    }
}
