# TooDesktop 新栈（egui + Skia GPU + ffmpeg + too-core）跨平台可移植性分析（草案）

> **性质**：只读分析 + **新增本文件**。未修改任何现有代码/文档，未执行 git 操作。本文件是《跨平台可移植性复查报告》的**新栈取材稿**。
> **对象**：`apps/desktop-egui`（eframe/egui 0.37.0 + winit 0.30.13 + skia-safe 0.153.3 + rustybuzz 0.20.1）、`native/too-core`、`native/launcher`、`native/text-spike`、`native/media-spike`，以及 `scripts/*`、`.github/workflows/*`。
> **不重复旧内容**：旧 Electron 栈的 134 条平台绑定见 `docs/portability-inventory.md`；本文凡涉旧栈只引用其编号（E*/R*/V*/C*/L*/N*/S*/D*），不复述。
> **证据格式**：仓库相对路径:行号（多行写作 `起始-结束`）。外部事实在行内给出「外部·版本」+ URL（检索日 2026-11-28），并在 §7 汇总。
> **读法**：`✅ 直接支持/已实测` · `🟡 需平台后端或构建分支` · `❌ 无等价物，或与参考基线原理冲突` · `❓ 待实机验证`（验证方法见 §6）。
> **判定粒度**：只针对该行条目，不等于整个能力域；例如「Skia GPU 后端」在 macOS 判 🟡（换 Metal 即可），但「文字像素一致性」在 macOS 判 ❌（原理性，见 §3）。

---

## 文首：三个最重阻碍 + 一句话结论

### 三个最重阻碍

**B1（原理级）· 文字像素承诺无法跨平台成立。**
Windows 参考基线由「Skia m152/m153 + DirectWrite `SkScalerContext_DW` 标量器 + ClearType 3×1 LCD 覆盖度 + `text contrast=1.0 / gamma=0` LUT + 125% DPI」共同定义（`native/text-spike/REPORT.md:54-72`、`docs/skia-canvas-report.md:206-209`、`docs/pixel-baseline.md:5-11`）。macOS 自 Mojave 起系统级关闭亚像素 AA（灰度覆盖度），Chromium 也改为尊重该设置；Linux 的 FreeType 亚像素/hinting/LCD filter 由 fontconfig 决定。**换平台 = 换覆盖度生成器 = 像素不可能相等**，这不是工期问题。→ 结论：像素归零只是 **Windows 单平台验收门**。

**B2（工程级）· Skia GPU 后端与预编译包必须按平台/架构分叉，且 eframe 的 feature 裁剪已把 Linux 窗口后端关掉。**
现状是 Windows 专属的 Ganesh **GL/WGL** 路径：隐藏窗口 + `wglCreateContext`（`apps/desktop-egui/src/skia_painter/gl.rs:12-26,134-144`）、`gpu::interfaces::make_win()`（`src/skia_painter/gpu.rs:33`）、预编译包 `skia-binaries-…-x86_64-pc-windows-msvc-ganesh-gl-…`（`docs/skia-canvas-report.md:53-55`）。macOS 必须换 **Ganesh/Metal**（GL 自 macOS 10.14 弃用），Linux 要 **GL(X11/EGL) 或 Vulkan**；feature key 变化 → 预编译包也随之变化。同时 `apps/desktop-egui/Cargo.toml:26` 用 `default-features=false` 只开 `glow/default_fonts/clipboard/links`，而 eframe 0.37 的默认 feature 才包含 `x11`/`wayland`（外部·crates.io eframe 0.37.0），winit 0.30.13 的默认 feature 同样才含 `x11`/`wayland`（外部·crates.io winit 0.30.13）→ **当前 Cargo 配置在 Linux 上连窗口后端都不会编进去**。

**B3（缺口级）· UI 之外的四个平台面在新栈里没有实现，且 `too-core` 让非 Windows 第一步就编译不过。**
媒体（MF spike 结论：100 MB 内存不可行、alpha 丢失，`native/media-spike/REPORT.md:13-18,217-224`）、音频（「音频完全未验证」，`native/media-spike/REPORT.md:325`）、硬件检测（egui 侧目前是常量文案 `apps/desktop-egui/src/settings_models.rs:107`，未接 too-core）、便携启动器（纯 Win32：`native/launcher/Cargo.toml:15-22`、`native/launcher/src/main.rs:17,29-39`）。而 `native/too-core/Cargo.toml:24-30` 把 `windows` 作为**无条件依赖**，`native/too-core/src/lib.rs:11` 无条件导出 `hardware`，`src/hardware.rs:100-136` 直接调 DXGI/`GlobalMemoryStatusEx` → macOS/Linux 连 `cargo build` 都过不去。

### 一句话结论

**新栈可以跨平台，但不能跨平台共用一套像素基线：Windows 保住「pxdiff 容差 0 + 0.52% 版本级残差」的验收门；macOS/Linux 只能承诺「平台内自洽（对本地 Chromium 原版）+ 结构一致（几何/色值/图标/排版）」，工程量集中在三套 GPU 后端、媒体/音频面与 `too-core` 的 `cfg` 拆分。**

---

## 1. 新栈平台依赖清单

> 五列固定为【组件】【Windows 现状】【macOS】【Linux】【判定】。判定见文首读法。

### 1.1 壳与窗口（eframe 0.37.0 / winit 0.30.13 / glutin 0.32.3）

| 组件 | Windows 现状 | macOS | Linux | 判定 |
|---|---|---|---|---|
| eframe 0.37.0（glow） | `apps/desktop-egui/Cargo.toml:26` 只开 `glow/default_fonts/clipboard/links`；`Cargo.lock:530-531` 锁 0.37.0；GL 走 glutin→WGL，本机实测可跑（`docs/skia-canvas-report.md:74-83`） | glutin→CGL 可用，但 GL 自 10.14 弃用（外部·Apple）；eframe 0.37 默认后端是 **wgpu**，glow 为可选（外部·crates.io） | glutin→GLX/EGL；**必须显式开 `x11`/`wayland`**，否则 winit 无窗口后端（外部·crates.io winit 0.30.13 默认 features） | 🟡（三平台各一套窗口/GL 上下文） |
| winit 0.30.13 事件循环 | 原生 Win32 后端（`Cargo.lock:3067-3068`） | `NSApplication` 后端；主线程约束（winit 文档：macOS 只能在主线程做 UI） | X11/Wayland 二选一；Wayland 无绝对定位（`set_outer_position`/`outer_position` 返回 NotSupported，外部·winit 0.30 文档） | 🟡 |
| 窗口句柄（`raw-window-handle 0.6`，`Cargo.toml:40`） | `HWND`，用于截图/图标安装（`src/icon.rs:41-70`、`src/capture.rs:205-259`） | `NSView*`/`NSWindow*`（与旧栈 E14 同类问题） | X11 `XID`；Wayland `wl_surface`（无法当窗口 ID 用） | 🟡 |
| 无边框/透明/置顶 | `with_transparent` + 去装饰 + `WS_EX_TOPMOST`；透明窗端到端**未验证**（`native/media-spike/REPORT.md:326`） | `NSWindow` level/`collectionBehavior`；透明可做，「桌面图标之下」不可做（旧清单 Q11） | X11 可（override-redirect + EWMH）；Wayland 无客户端定位/层级 | 🟡 |
| 托盘 | egui/eframe 无托盘；需 `tray-icon`（旧栈 E12 的对等物） | 菜单栏项需 `NSStatusItem` | StatusNotifier（需 libappindicator） | 🟡（新栈尚未实现，三平台都要写） |
| 截图采集（像素验收管线） | `PrintWindow(PW_CLIENTONLY\|PW_RENDERFULLCONTENT)` → `BitBlt` 回退（`src/capture.rs:257-264`）；非 Windows 直接返回错误（`src/capture.rs:199-202`、`apps/desktop-egui/README.md:106`） | 需 `CGWindowListCreateImage`/`screencapture -l`（另写） | X11 `xwd`/`import`；Wayland 只能走 portal 交互式授权 | 🟡（**每平台都要重写采集端，否则验收管线断裂**） |
| 窗口/任务栏图标 | exe 内嵌 ico + `LoadImageW` 取帧（`src/icon.rs:41-70,116-143`） | `.icns`/Dock 图标，路径完全不同 | `.desktop` + PNG | 🟡 |
| 高 DPI | 125%（2000×1250 设备像素）为标定值（`docs/skia-canvas-report.md:7`、`native/text-spike/REPORT.md:5`） | Retina 常见 2.0 → 同逻辑尺寸设备像素 **2.56×** | 常见 1.0/1.25/1.5，且分数缩放行为随 DE | 🟡（**基线坐标是 DPI 相关的**，见 §3.1） |

### 1.2 Skia GPU 后端（Ganesh / Graphite）

| 组件 | Windows 现状 | macOS | Linux | 判定 |
|---|---|---|---|---|
| 后端选型 | **Ganesh GL（WGL）已实测**：隐藏窗口 + `ChoosePixelFormat` + `wglCreateContext`（`src/skia_painter/gl.rs:134-144`）、`gpu::interfaces::make_win()`（`src/skia_painter/gpu.rs:33`） | 应改 **Ganesh/Metal**（`metal` feature）；GL 亦可走 CGL 但已被 Apple 弃用。预编译资产里 macOS 同时带 `gl`+`metal`（外部·skia-binaries 0.153.3 assets） | **GL（GLX/EGL）或 Vulkan**（`vulkan` feature）；GL 需同时具备 X11/Wayland 支持（外部·rust-skia README：Linux 上 `gl` 例需 `x11` feature） | 🟡 |
| `DirectContext` 创建 | `make_gl` 已实测（`gpu.rs:41-42`） | `make_metal`（需先有 `MTLDevice`/`CAMetalLayer`） | `make_gl` 或 `make_vulkan`（需 `VkInstance`/`VkDevice`） | 🟡 |
| `SurfaceProps` / LCD 参数 | `PixelGeometry::RGBH` + `text_contrast=1.0` + `text_gamma=0.0` + 无 MSAA（`gpu.rs:48-64`、`docs/skia-canvas-report.md:80`） | **LCD 参数在 macOS 无意义**：系统不给亚像素覆盖度，`RGB_H` 路径退化（见 §3.2） | 取决于 FreeType/fontconfig 是否开 LCD；同一组常量不适用 | 🟡（Windows 专属标定值） |
| 读回/确定性 | `read_pixels(RGBA8888)` → PNG，两次运行 SHA-256 相同（`docs/skia-canvas-report.md:224`） | 同 API，但 Metal 的 sRGB/格式选择需重标 | 同 API，GL/Vulkan 的 swizzle 不同 | ✅（API 层可移植） |
| 备选：Graphite | 未使用 | 预编译有 `graphite-…-metal` 包（外部·skia-binaries assets）；Chromium 152 是否已走 Graphite 存疑（`docs/skia-canvas-report.md:529-531`） | 有 `graphite`+`vulkan` 组合的可能（未核实） | ❓ |
| 离线 CLI 上下文（`--skia-card`） | 自建 WGL 上下文（`gl.rs`，仅 Windows） | 需 CGL 或 Metal 离屏（另写） | 需 GLX/EGL 或 Vulkan 离屏（另写） | 🟡（**`gl` 模块目前无条件编译**，见 1.9） |

### 1.3 skia-safe 0.153.3 预编译包可用性（x64 / arm64）

> 预编译包来自 `rust-skia/skia-binaries`，文件名由 `target + feature key` 决定；feature 一变就要换包（`docs/skia-canvas-report.md:53-61`）。官方支持矩阵见 rust-skia README「Platform Support, Build Targets, and Prebuilt Binaries」（外部·rust-skia master README）。

| 组件（target） | Windows 现状 | macOS | Linux | 判定 |
|---|---|---|---|---|
| skia-binaries（**x64**） | `x86_64-pc-windows-msvc` ✅，本仓库用的就是 `…-x86_64-pc-windows-msvc-ganesh-gl-jpegd-jpege-pdf.tar.gz`（7,896,336 B，`docs/skia-canvas-report.md:53-55`） | `x86_64-apple-darwin` ✅（README 列出） | `x86_64-unknown-linux-gnu` ✅；要求 glibc ≥ 2.31、libstdc++ ≥ GLIBCXX_3.4.28 | ✅ |
| skia-binaries（**arm64**） | `aarch64-pc-windows-msvc` ✅ 存在，但**用 VS2026 工具集（MSVC 14.5x）构建**，链接需 VS2026+；VS2022 必须自编（外部·rust-skia README） | `aarch64-apple-darwin` ✅，已见 `…-aarch64-apple-darwin-ganesh-gl-jpegd-jpege-metal-pdf.tar.gz`（4.72 MB）等资产（外部·skia-binaries 0.153.3 assets） | `aarch64-unknown-linux-gnu` ✅（同一 glibc 约束） | 🟡（Windows ARM64 有工具链硬门槛） |
| feature key 差异 | 现用 key = `ganesh-gl-jpegd-jpege-pdf` | macOS 需 `metal`（≥ `ganesh-…-metal`）→ **包名/体积都变** | Linux 视后端需要 `vulkan`（或 `gl`+系统 GL） | 🟡（**三个平台三套包**） |
| 不存在的目标 | 无 `*-gnullvm`、无 musl 预编译 → 只能 MSVC（旧栈 `scripts/native.ps1:9` 的 gnullvm 路线在新栈不可用） | — | 无 musl 预编译（Alpine 需自编） | ❌（gnullvm/musl） |
| `textlayout` 取舍 | 明确不启用（避免 SkShaper 整行 blob 与 Blink 不一致，`Cargo.toml:50-60`） | 同样不启用 | 同样不启用 | ✅（一致） |
| 获取方式 | 目前靠 `SKIA_BINARIES_URL=file://本地 skia-binaries 缓存/…` 本地缓存（`docs/skia-canvas-report.md:334-339`）；**CI 未配置**（`.github/workflows/*` 无 skia/desktop-egui 任务） | 需可下载的远端 URL 或缓存 | 同 | 🟡（构建可复现性） |

### 1.4 文字：DirectWrite → CoreText / FontConfig 的重标定成本

| 组件 | Windows 现状 | macOS | Linux | 判定 |
|---|---|---|---|---|
| 字形标量器 | DirectWrite：`SkScalerContext_DW`，由字体 `gasp` 表定 `NATURAL_SYMMETRIC`、gridfit off（`native/text-spike/REPORT.md:54-56`） | **CoreText**（Skia 的 mac 标量器）；字形轮廓来自同一份 ttf，但覆盖率由 CoreText 生成 | **FreeType**（Skia 的 fontconfig/Freetype 标量器） | 🟡（换标量器=重新标定） |
| 抗锯齿模型 | ClearType 3×1 **LCD 彩色覆盖度**（`Font.setEdging(SubpixelAntiAlias)` 缺了差异 ×3，`docs/skia-canvas-report.md:119-123,162`） | **灰度覆盖度**：macOS 10.14 起系统默认关闭亚像素 AA（可用 `CGFontRenderingFontSmoothingDisabled` 覆盖）；Chromium M86 起尊重该设置（外部·Chromium issue 40129927 / Apple 论坛） | FreeType 可开 LCD，但 `fontconfig` 的 `rgba`/`hintstyle`/`lcdfilter` 决定行为，且随发行版/用户配置变化（外部·fontconfig 文档） | ❌（跨平台）/ 🟡（平台内） |
| γ/contrast LUT | 反推标定为 `contrast=1.0, gamma=0(sRGB)`，且**依赖 Chromium/Electron 版本**（`native/text-spike/REPORT.md:58-72,274-275`） | 灰度路径基本不走 `SkTMaskGamma` 的 LCD LUT → 该标定值作废 | 由 FreeType filter 决定，与 Skia LUT 不是同一模型 | ❌（标定不可继承） |
| 亚像素相位/网格 | 1/4 设备像素相位 + 逐字形原点量化到 **1/64 设备像素**（`docs/skia-canvas-report.md:168-171,452-457`） | 相位模型同上但无 LCD 收益；`hinting` 无意义 | 取决于 hinting（开 hint 会改 advance/ink） | 🟡 |
| 字体来源 | **随包 woff2 → ttf 内存加载**（`src/skia_painter/fonts.rs:18-22,64-86`）→ 三平台字形轮廓相同（这是好消息） | 同左 | 同左 | ✅ |
| 系统回退（emoji/缺字） | `theme.rs:614-621` 只列 4 个 Windows 字体 + 2 个 Linux 路径，**没有 macOS**（旧清单 D9） | 需补 `PingFang.ttc`/`Hiragino Sans GB`/Apple Color Emoji | 需补 Noto CJK/Noto Color Emoji，且发行版路径不一 | 🟡（小改，但影响回退像素） |
| rustybuzz 0.20.1 整形 | 纯 Rust HarfBuzz 实现，修掉 Skia 不做 GPOS 字距的问题（`fonts.rs:6-10,122-147`；`Cargo.lock:2115-2116`） | 同（与平台无关） | 同 | ✅（**这是新栈最强的可移植资产**） |
| skrifa / fontations | 当前未用（用 `ab_glyph 0.2.32` 做 egui 侧解析，`Cargo.toml:37`） | 可选替代：纯 Rust 的字体读取/实例化，跨平台一致 | 同 | 🟡（可选优化，非阻塞） |

**重标定成本（结论）**：macOS 需在 Metal 后端上重跑 `--skia-sweep`/`--skia-card`（2–4 周，且目标从「对 Windows 基线」改为「对 macOS 原版基线」）；Linux 需固定 FreeType/fontconfig 镜像后重跑（2–3 周）。**Windows 的 `contrast=1.0 / gamma=0` 标定值在两个平台都不可继承**（`native/text-spike/REPORT.md:274-275` 已把「随版本/机器变化」列为风险，跨平台是同一风险的更强形式）。

### 1.5 媒体：视频解码 / 透明 / 音频 / ffmpeg 分发

| 组件 | Windows 现状 | macOS | Linux | 判定 |
|---|---|---|---|---|
| 系统解码后端 | Media Foundation：`IMFSourceReader` + `MFVideoFormat_RGB32`（`native/media-spike/REPORT.md:53`） | AVFoundation / VideoToolbox（`AVAssetReader`） | VA-API / NVDEC（GStreamer 或 ffmpeg） | 🟡（每平台一套） |
| 播放可行性 | 1440p30 实时（27.25 fps，0 掉帧）但内存 446 MB；1080p60 只 22.9 fps；4K 13.4 fps（`REPORT.md:121-131`） | 未测；VideoToolbox 硬解 H.264/HEVC 通常优于 Win 软解路径 | 未测；X11 下可用，Wayland 需 GPU 直出 | 🟡 |
| 透明视频（alpha） | MF **丢弃 alpha**（VP9 WebM 实测 `has_alpha=false`）；chroma key 可用但 -29.5% 解码（`REPORT.md:217-224`） | AVFoundation 对 ProRes 4444 有原生支持（未实测）；VP9 alpha 需 ffmpeg/libvpx | 同 ffmpeg/libvpx | 🟡（内置素材是 MP4，不依赖 alpha；用户导入才需要） |
| 音频（播放/音量） | 新栈**完全未实现**（`REPORT.md:325`）；旧栈是 MF SAR / Electron `<video>` | CoreAudio/AVAudioEngine | ALSA/PulseAudio/PipeWire | 🟡（三平台都要写） |
| 系统音频采集（音乐模式） | WASAPI loopback + GSMTC（旧栈 R23，未迁移） | ScreenCaptureKit/CoreAudio tap（需授权）+ Now Playing | PipeWire monitor + MPRIS | 🟡（旧清单判「大」） |
| ffmpeg 子进程（兜底） | BtbN `win64-gpl-shared`，最小集 **187.21 MiB**（`REPORT.md:185-203`）；`--hwaccel d3d11va` 实测无改善（同 `:168-169`） | 无 ffmpeg.org 官方二进制：x64 用 evermeet.cx、arm64 用 osxexperts.net（外部·ffmpeg-static README）；或 brew 自编 | BtbN 有 `linux64`/`linuxarm64` 构建（外部·BtbN releases 目录分组） | 🟡（体积/许可两项都超目标） |
| 硬件解码接口 | D3D11VA/DXVA2 | VideoToolbox | VA-API/VDPAU/NVDEC | 🟡（外部·ffmpeg HWAccelIntro） |
| 分发/许可 | GPL 构建 → 分发需履行 GPL；LGPL 构建或自编可规避（需法务确认） | 同 | 同 | ❌（50 MB 基础包 + 闭源假设下不可行，只能做可选组件） |
| 媒体探测（尺寸/时长/缩略图） | MF 进程内最优（1080p 0.31 s、4K 0.43 s，`REPORT.md:229-249`） | AVAsset + `AVAssetImageGenerator`（可进程内，零体积） | ffprobe（187 MiB 工具链）或 GStreamer | 🟡 |

### 1.6 too-core（DXGI 等 Windows 专属）

| 组件 | Windows 现状 | macOS | Linux | 判定 |
|---|---|---|---|---|
| `windows` crate | **无条件依赖**（`native/too-core/Cargo.toml:24-30`，含 DXGI/FileSystem/Console/SystemInformation） | 需 `[target.'cfg(windows)'.dependencies]` 拆分 | 同 | 🟡（编译门槛） |
| `hardware` 模块导出 | `src/lib.rs:11` 无条件 `pub mod hardware;` | 需 `#[cfg(windows)]` 或抽象成 trait | 同 | 🟡 |
| GPU 枚举 | DXGI `CreateDXGIFactory1`/`EnumAdapters1`/`GetDesc1`（`src/hardware.rs:100-125`） | Metal（`MTLCopyAllDevices`） | Vulkan（`vkEnumeratePhysicalDevices`）或 DRM sysfs | 🟡 |
| 物理内存 | `GlobalMemoryStatusEx`（`src/hardware.rs:128-136`） | `sysctl hw.memsize` | `/proc/meminfo` | 🟡（小改动） |
| 选择规则 | `choose_adapter` 纯函数（`src/hardware.rs:30-61`，8 项测试） | **可原样复用** | 同 | ✅ |
| 原子替换 | `MoveFileExW`（`src/fsutil.rs:19-35`） | `fsync`+rename 已有 `#[cfg(not(windows))]` 分支（`fsutil.rs:36-40`） | 同（同一分支） | ✅ |
| 控制台编码 | `SetConsoleOutputCP(65001)` 仅在 `#[cfg(windows)]`（`src/output.rs:17-23`） | 无需 | 无需 | ✅ |
| 下载/校验/解压/导入 | `reqwest(rustls-tls)`（`Cargo.toml:19`，无 OpenSSL）、`sha2`、`zip`/`tar`/`flate2`/`bzip2`（`Cargo.toml:18-23`） | 纯 Rust 为主，理论可编译；C 依赖（bzip2/flate2 后端）需各平台工具链 | 同 | 🟡（拆分后基本可用；`bzip2` 后端需确认） |

### 1.7 便携启动器（launcher）

| 组件 | Windows 现状 | macOS | Linux | 判定 |
|---|---|---|---|---|
| 载体 | 纯 Win32：`windows` crate + `GetDriveTypeW`/`CreateProcessW`/Job Object/`MessageBoxW`（`native/launcher/Cargo.toml:15-22`、`src/main.rs:17,29-39,97-101`） | 不存在 | 不存在 | ❌（平台专属，按现状保留） |
| 目的 | 解决 **Chromium 沙箱在 SMB 网络盘上无法派生子进程**，网络盘自动加 `--no-sandbox`（`src/main.rs:3-15,44`） | 无 Chromium → 无此需求；对应问题是 macOS 隔离与公证（Gatekeeper） | 无 Chromium → 无此需求 | ✅（新栈**不需要**移植启动器） |
| 归属 | 保留为 Windows 便携包外壳；启动目标需从 `TooDesktop-app.exe`（`src/main.rs:44`）换成 `too-desktop-egui.exe` | 用 `.app` + `Info.plist` 取代 | 用 `.desktop`/AppImage 取代 | 🟡（改常量 + 平台打包） |

### 1.8 硬件检测 / 媒体探测的替代方案（结论性）

| 组件 | Windows 现状 | macOS | Linux | 判定 |
|---|---|---|---|---|
| 显存/内存检测 | DXGI `DedicatedVideoMemory`/`SharedSystemMemory` + `GlobalMemoryStatusEx`（`hardware.rs:100-136`） | `MTLCopyAllDevices` + `recommendedMaxWorkingSetSize`；**统一内存**下「独显」语义要改文案（旧清单 Q10） | Vulkan `VkPhysicalDeviceMemoryProperties` 的 `DEVICE_LOCAL` 堆；兜底 `/sys/class/drm/card*/device/mem_info_vram_total`（amdgpu） | 🟡（中成本，2–3 周） |
| 跨平台兜底 | — | 可先用 `wgpu::Instance::enumerate_adapters` 拿 **名称/设备类型**（无显存容量，外部·wgpu 现状），再用平台 API 补容量 | 同 | 🟡 |
| 媒体探测 | MF 进程内（耗时最优，`REPORT.md:229-249`） | AVFoundation 进程内 | ffprobe 子进程 / GStreamer | 🟡（抽象成 `MediaProbe` trait + 平台实现 + ffprobe 回退） |
| 媒体播放 | MF（内存超预算，需 GPU 零拷贝重做，`REPORT.md:309`） | AVFoundation + Metal 合成 | VA-API + GBM/DMABUF（Wayland）或 GLX | 🟡→❌（预算内暂不可行，需产品取舍） |

### 1.9 构建 / 打包 / CI（新栈目前几乎是空白）

| 组件 | Windows 现状 | macOS | Linux | 判定 |
|---|---|---|---|---|
| 非 Windows 可编译性 | `lib.rs:14` 无条件 `pub mod skia_painter;`，`skia_painter/mod.rs:15` 无条件 `pub mod gl;`，而 `gl.rs:12` 用 `std::os::windows`、`gpu.rs:16` 直接用 `WglContext`，`windows-sys` 又只在 `Cargo.toml:62-72` 的 `cfg(windows)` 下 → **非 Windows 编译失败**（与 `apps/desktop-egui/README.md:106`「非 Windows 能编译」的说法已不一致） | 同（需 `#[cfg]` 门控 + Metal 实现） | 同 | 🟡（小改，但必须先做） |
| eframe feature | `Cargo.toml:26` 未开 `x11`/`wayland` | 不需要 | **必须开**，否则无窗口后端 | 🟡（1 行改动 + 系统库） |
| Skia 预编译包获取 | 本地 `SKIA_BINARIES_URL`（`docs/skia-canvas-report.md:334-339`） | 需远端/缓存 | 同 | 🟡 |
| MSVC vs gnullvm | 旧栈 desktop-runtime 用 `x86_64-pc-windows-gnullvm`（`scripts/native.ps1:9`），too-core 用 MSVC + `+crt-static`（`scripts/native.ps1:43-55`）；**新栈只能用 MSVC**（skia 预编译无 gnullvm） | — | — | 🟡（工具链统一到 MSVC） |
| CI | `.github/workflows/ci.yml:22,27` 与 `release.yml:33,143,239,556` 全为 `windows-latest`；**没有任何 job 编译 `apps/desktop-egui`**（grep 无命中） | 需 macOS runner + 公证 | 需 ubuntu runner + X11/Wayland 头文件 | 🟡（1–2 周） |
| ARM64 打包 | `scripts/package-arm64.mjs:13-34` 只覆盖 Electron/voice/llama 的 ARM64 链，未覆盖 egui 产物 | universal2 方案（lipo） | aarch64 交叉（`cross`/qemu） | 🟡 |

---

## 2. 新栈三平台矩阵（Windows / macOS / Linux × x64 / arm64）

> 判定口径：**✅** 现有代码/已验证路径即可达成；**🟡** 需新增平台后端或构建分支、工程可控；**❌** 与参考基线（Windows 像素）或产品目标（50 MB / 100 MB）原理冲突，不能只靠移植解决。
> 空白格不省略：每个平台/架构都给出结论；括号内为关键依据。

| 能力 | Win x64 | Win arm64 | mac x64 | mac arm64 | Linux x64 | Linux arm64 |
|---|---|---|---|---|---|---|
| 界面渲染（eframe+Skia） | ✅ 已实测（`docs/skia-canvas-report.md:1-44`） | 🟡 预编译存在但需 VS2026 工具链；WGL 在 ARM64 驱动上待验证 | 🟡 需 Metal 后端 + CoreText 字体管理 | 🟡 同左（`aarch64-apple-darwin` 包已存在） | 🟡 需开 `x11`/`wayland` + GL/Vulkan 后端 | 🟡 同左（`aarch64-unknown-linux-gnu` 包已存在） |
| 文字像素一致性（对 Windows 参考图） | ✅ 文字 10 样本 8 个 0、整卡 912/174,666（`docs/pixel-baseline.md:11-21`） | 🟡 同 DirectWrite 路径，未实测 | ❌ 灰度 AA，原理不可达（§3.2） | ❌ 同左 | ❌ FreeType 覆盖度模型不同（§3.3） | ❌ 同左 |
| 视频播放 | 🟡 MF 可播 1440p30 但 446 MB、alpha 丢失（`media-spike:121-131,217-224`） | 🟡 MF 可用；ffmpeg `winarm64` 构建存在（外部·BtbN） | 🟡 需 AVFoundation 后端（未测） | 🟡 同左 | 🟡 需 VA-API + X11；Wayland 需 GPU 直出 | 🟡 硬解生态弱，1440p 软解余量未验证 |
| 透明窗 / overlay | 🟡 透明窗可做，「挂桌面层」不在新栈范围；端到端未验证（`media-spike:326`） | 🟡 同左 | 🟡 透明可做；桌面层不可做（旧清单 Q11） | 🟡 同左 | 🟡 X11 可；Wayland 无定位/层级 | 🟡 同左 |
| 音频 | 🟡 新栈零实现（`media-spike:325`），需 WASAPI | 🟡 同左 | 🟡 需 CoreAudio | 🟡 同左 | 🟡 需 ALSA/Pulse/PipeWire | 🟡 同左 |
| 硬件检测 | ✅ too-core DXGI + `choose_adapter`（`hardware.rs:30-136`） | 🟡 API 等价，未在 ARM64 构建/验证 | 🟡 需 Metal 后端 + 统一内存语义 | 🟡 同左 | 🟡 需 Vulkan/sysfs 后端 | 🟡 同左 |
| 模型下载 / 管理 | ✅ `too-core`（下载/解压/导入 + 101 测试，`too-core/README.md`） | ✅ `aarch64-pc-windows-msvc` 已在 `scripts/native.ps1:44` 覆盖 | 🟡 需 `cfg` 拆分后编译 | 🟡 同左 | 🟡 同左 | 🟡 同左 |
| 性能 / 内存 | 🟡 Skia 空闲 51.7 MiB / 峰值 178.8 MiB、全卡 823 ms（`skia-canvas-report:222-223`）；exe 45.89 MB 逼近 50 MB 目标 | 🟡 未测；ARM64 核显驱动差异大 | 🟡 Retina 2× → 像素面积 2.56×，Metal 内存未测 | 🟡 同左 | 🟡 未测；GL/Vulkan 上下文开销不同 | 🟡 同左 |

**矩阵读法（三条不变式）**
1. **只有 Windows 列出现 ✅ 的「文字像素一致性」**——这是唯一与基线定义同构的平台。
2. arm64 列没有 ❌ 但普遍 🟡：预编译包基本都在（Windows 除外有工具链门槛），缺的是**验证**。
3. 「界面渲染」全列 🟡 而「视频/音频」也全列 🟡，二者的性质不同：前者是**换后端**（可控），后者是**从零实现**（见 §5 成本）。

---

## 3. 「像素级复刻」的跨平台现实

### 3.1 参考基线隐含了四个前提（缺一不可）

`docs/pixel-baseline.md:5-11` 的 912/174,666 基线，本质是「四个前提同时成立」的产物：

| # | 前提 | 出处 |
|---|---|---|
| P1 | 光栅器同源且版本最接近：Chromium 内嵌 Skia **m152** vs 本机 **m153**（这正是 0.52% 残差的来源；m152 无预编译包） | `docs/skia-canvas-report.md:206-209,418-437` |
| P2 | 同一字形标量器：**DirectWrite**（`NATURAL_SYMMETRIC`、gridfit off） | `native/text-spike/REPORT.md:54-56` |
| P3 | 同一 AA 模型：**ClearType 3×1 LCD 覆盖度** + `contrast=1.0/gamma=0` + `RGB_H` | `text-spike:58-72`、`skia-canvas-report:80,119-123` |
| P4 | 同一 DPI：**125%**（1600×1000 CSS → 2000×1250 设备像素） | `skia-canvas-report:7`、`text-spike:5` |

跨平台时 P2/P3 必然破，P4 通常也破（Retina 2.0 → 同逻辑尺寸设备像素 2.56 倍）。**P1 甚至可以跨平台保留（都用 skia-safe 0.153.3），但 P2/P3 一破，逐像素相等就没有物理基础。**

### 3.2 为什么 macOS 上「不可能」而不是「很难」

1. **覆盖度信息量不同**：Windows 参考图的文字边缘是 RGB 三通道各自独立的覆盖率（LCD 3×1），macOS 参考图是单通道灰度覆盖率。两者不是「同一张图差几个色阶」，而是**每个彩色边缘像素的三通道关系不同**——`text-spike` §4.4 已经证明连 Chromium 自己的 CPU/GPU 两条路径都差 526/46,875（max 39），换标量器只会更大（`text-spike:154-178`）。
2. **系统级关闭**：macOS 10.14 起默认关闭亚像素 AA，Chromium M86 起 `RespectMacLCDTextSetting`（外部·Chromium issue 40129927；Apple 论坛确认 10.14 deprecated/关闭）。即便强行开 `CGFontRenderingFontSmoothingDisabled=NO`，也只是回到「历史机型行为」，与 ClearType 的 3×1 相位/滤波仍不同。
3. **Gamma/contrast 标定作废**：`contrast=1.0 / gamma=0` 是对 Chromium-Windows 的 LCD LUT 反推（`text-spike:58-72`），无 LCD 时这条路径根本不走。
4. **DPI 不同**：Retina 2.0 下同一逻辑布局是 2.56 倍像素面积，参考图裁剪坐标无法复用。

→ 结论：**macOS 的「与 Windows 参考图逐像素 0」在原理上不可达，任何工期估算都不成立。** 可承诺的是「与 **macOS 上的 Electron 原版**逐像素一致」——但前提是我们先有 macOS 版原版作为 oracle（当前没有）。

### 3.3 Linux：可变但可收敛

- Skia 在 Linux 走 **FreeType + fontconfig**；`rgba`/`hintstyle`/`lcdfilter`/`antialias` 都是可配置项（外部·fontconfig 文档）。同一份二进制在不同发行版/用户配置下像素不同。
- 可控变量：Freetype 版本、fontconfig 配置、DPI、字体文件（我们随包带 woff2，`fonts.rs:18-22`，这点与 Windows 相同）。
- 因此 Linux 的合理目标不是「对 Windows 一致」，而是「**在固定镜像（固定 FreeType/fontconfig/DPI）下与本地 Chromium 原版一致**」；跨发行版只承诺结构一致。
- 另有一层硬约束：**Wayland 下截图/定位受限**（winit 的 `set_outer_position` 不支持；portal 授权式截图），像素验收管线在 Wayland 上无法自动化。

### 3.4 两个定义（本报告建议的术语）

| 术语 | 定义 | 判定对象 | 可达性 |
|---|---|---|---|
| **A 类：平台内自洽** | 在平台 P 上，新栈渲染 vs **同平台 Chromium 原版**（同 OS/同 DPI/同字体设置/同 Chromium 版本），逐像素差 ≤ 该平台的版本级残差（Windows 已定为 0.52%，文字 0） | 新栈 vs 本地 oracle | Windows ✅ 已达成；macOS 🟡（需先做 oracle + 重标定，预期可接近 0，因为两者都用 CoreText+灰度）；Linux 🟡（需锁 FreeType/fontconfig，可控镜像内可达） |
| **B 类：跨平台一致** | 同一张 PNG 在 Windows/macOS/Linux 之间逐像素相等 | 平台 vs 平台 | ❌ **不可能**（P2/P3/P4 全破） |
| **C 类：结构一致**（B 的替代物） | 布局盒/颜色/图标路径/字号/行高/断行/命中区域/文本内容一致；允许 AA 与覆盖度差异 | 布局与语义层 | ✅ 可行，且应作为跨平台发布门 |

### 3.5 像素归零承诺的适用范围（建议写进验收文档）

| 平台 | 对 Windows 参考图（912 px 基线） | 平台内自洽（A 类） | 结构一致（C 类） | 说明 |
|---|---|---|---|---|
| Windows x64 | ✅ **承诺适用**：文字 0、几何 0、AA 残差 ≤ 0.52% | ✅ | ✅ | 基线文件 `docs/pixel-baseline.md` 原文不动 |
| Windows arm64 | ❓ 不承诺（未验证） | 🟡 待验证 | ✅ | 同一 DirectWrite 路径，理论上可复用基线 |
| macOS x64/arm64 | ❌ **承诺不适用** | 🟡 需 macOS oracle + 重标定 | ✅ | 灰度 AA；DPI 常为 2.0 |
| Linux x64/arm64（X11） | ❌ **承诺不适用** | 🟡 固定镜像内可达 | ✅ | FreeType/fontconfig 可控 |
| Linux（Wayland） | ❌ | ❌（截图不可自动化） | ✅ | 只做结构/手工验收 |

**一句话**：像素归零 = **Windows 单平台的验收门**，不是跨平台发布门；跨平台发布门应为「**C 类结构一致 + 每平台 A 类自洽（在已有 oracle 的平台）**」。

### 3.6 建议的三层验收门（可直接落进 CI）

1. **结构门（三平台全绿）**：用 `apps/desktop-egui/out/dom-*.json` 这类 DOM 几何快照做逐元素对照（x/y/w/h、字号、颜色、图标名），阈值 0。
2. **平台自洽门（Windows 必过，mac/Linux 有条件过）**：`--skia-card`/`--screenshot` + `pxdiff`，容差 0；文字单独统计（Windows 已 8/10 样本 0）。
3. **跨平台门**：只比「结构 + 调色板 + 蒙版轮廓」，不比 RGB 覆盖率；任何「整块位移/缺字/图标错位」直接 fail。

---

## 4. arm64

### 4.1 skia-safe / ffmpeg / rustybuzz 的 aarch64 支持

| 依赖 | aarch64 现状 | 注意点 |
|---|---|---|
| skia-safe / skia-bindings 0.153.3 | 三平台 arm64 预编译都有：`aarch64-pc-windows-msvc`、`aarch64-apple-darwin`、`aarch64-unknown-linux-gnu`（外部·rust-skia README） | **Windows ARM64 的预编译用 VS2026 工具集（MSVC 14.5x）**，VS2022 链接不了，必须自编或升级工具链（外部·rust-skia README）。macOS arm64 资产已见 `ganesh-…-metal` 组合（4.72 MB 级）。Linux arm64 与 x64 同 glibc≥2.31 约束 |
| ffmpeg | 官方站无 arm64 Windows/macOS 包；BtbN 提供 `winarm64` 与 `linuxarm64`（外部·BtbN releases/ Scoop 清单里的 `ffmpeg-…-winarm64-gpl-shared.zip`）；macOS arm64 用 osxexperts.net（外部·ffmpeg-static README） | arm64 上 ffmpeg 的 `d3d11va`/`vaapi` 可用性差，基本只能软解；1440p 实时余量未验证 |
| rustybuzz 0.20.1 | 纯 Rust，无平台代码，aarch64 直接可用（`Cargo.lock:2115-2116`） | 无注意点；这是三平台最稳的一块 |
| eframe/winit/glutin | 三平台 aarch64 均支持 | Windows ARM64 的 **WGL/OpenGL** 驱动能力需实机验证；必要时改 wgpu(DX12) 或 Skia D3D12 后端 |
| too-core | Windows ARM64 已由 `scripts/native.ps1:44` 覆盖（`aarch64-pc-windows-msvc` + 静态 CRT） | macOS/Linux arm64 需 `cfg` 拆分后才可编译 |

### 4.2 Windows ARM64 打包链（引用现有脚本）

现状（`scripts/package-arm64.mjs`）：

1. 锁 Electron 44.1.1（`:12`），准备 ARM64 Electron 发行包（`:13`）；
2. `scripts/native.ps1 build -Architecture arm64`（`:14`）→ desktop-runtime 用 **`aarch64-pc-windows-gnullvm`**（`scripts/native.ps1:9`）+ 复制 `libunwind.dll`（`:26-28`）；too-core 用 **`aarch64-pc-windows-msvc`** + `+crt-static`（`:44,54`）；
3. `scripts/voice-build.mjs --arch=arm64`（`:16`）、llama Vulkan ARM64（`:17`）；
4. 改写 `extraResources` 的路径（`.runtime/node-arm64`、`target/aarch64-pc-windows-gnullvm`、`voice-engine/bin/publish/win-arm64`、`.runtime/llama-arm64`），并**过滤掉 `sdcpp`**（`:29-36`，SD 无 Windows ARM64 构建）；
5. `electron-builder --win --arm64`（`:40`）+ `verify-release.mjs --arch=arm64`（`:41`）。

对新栈的影响：

- 新栈**不能沿用 gnullvm**（skia 预编译只有 MSVC）→ egui 产物必须 `aarch64-pc-windows-msvc`，且**链接需要 VS2026**（外部·rust-skia README）。这与 `scripts/native.ps1:9` 的 gnullvm 约定冲突，需要把「新栈 = MSVC 系」写成显式规则。
- `package-arm64.mjs` 目前只处理 Electron 侧的 `extraResources`；新增 `too-desktop-egui.exe` 时要在 `:29-34` 的映射表里加一条，并在 `release-preflight.mjs`/`verify-release.mjs` 的清单里加校验项（旧清单 S14/S17/S18 已覆盖同类改动）。
- **ARM64 Windows 的 GPU 路径优先选 D3D12 或 wgpu(DX12)，不要默认 GL**：WoA 设备厂商 GL 驱动通常只到兼容级别，而 skia-binaries 是否提供 `d3d` feature 组合需查（§6 Q4）。

### 4.3 新栈产物的交叉编译方案（建议）

| 目标 | 做法 | 关键点 |
|---|---|---|
| `x86_64-pc-windows-msvc` | 现状 | 已通；`SKIA_BINARIES_URL` 指向 `ganesh-gl-jpegd-jpege-pdf` |
| `aarch64-pc-windows-msvc` | 在 x64 主机 `rustup target add aarch64-pc-windows-msvc` + VS2026 ARM64 工具链；skia 预编译包换 target（feature key 不变的话仍是 `ganesh-gl-…`） | 链接器需 VS2026（MSVC 14.5x）；`+crt-static` 仍可用 |
| `aarch64-apple-darwin` / `x86_64-apple-darwin` | 在 Apple Silicon 上原生构建，或 x64 上交叉 + `lipo -create` 出 universal2 | 需 `metal` feature → 换包；签名/公证链路另算 |
| `x86_64-unknown-linux-gnu` | 原生构建（GLIBC 2.31+ 基线） | 需系统 `libgl1-mesa-dev`、`libxkbcommon-dev`、X11/Wayland 头 |
| `aarch64-unknown-linux-gnu` | `cross`/docker+qemu 或原生 ARM 机 | 与 x64 同 glibc 约束；无 musl 预编译 |

### 4.4 arm64 注意点清单

1. **Windows ARM64 的 Skia 依赖 VS2026**：这是当前 CI 无法满足的（runner 是 `windows-latest`，`ci.yml:27`），要么升级 runner 镜像，要么在 ARM64 上自编 Skia（需要 LLVM，`docs/skia-canvas-report.md:58` 记录本机无 LLVM 时不可行）。
2. **ARM64 上不要假设 GL**：WGL 在 WoA 的可用性、以及 `make_win()` 能否拿到完整 GL 入口，都要实测（§6 Q5）。
3. **Apple Silicon 的 universal2**：Skia 是**静态库**，`lipo` 只能合最终二进制；x64/arm64 两份 skia 静态库都要能拿到（都有预编译）。
4. **内存口径**：ARM64 笔记本多为统一内存，`dedicated:false` 的比例会上升，UI 文案要跟着改（旧清单 Q10 已提）。
5. **性能基线不可复用**：823 ms 全卡渲染、51.7/178.8 MiB 内存都是 x64+NVIDIA 的数（`skia-canvas-report:222-223`），arm64 要重测。

---

## 5. 改造成本分级

> 口径同旧清单：**小** < 1 周；**中** 1–4 周；**大** 1–3 个月；**极大** > 3 个月或事实不可行。人日为 1 名熟悉该模块工程师的粗估，不含跨平台 QA 矩阵与发版审批。

| 改造项 | 分级 | 粗估 | 依据（仓库证据） | 主要工作 |
|---|---|---|---|---|
| 非 Windows 可编译（`cfg` 门控 `skia_painter::gl/gpu`、补 Metal 离屏、eframe 开 `x11`/`wayland`） | 小 | 3–5 人日 | `skia_painter/mod.rs:15`、`gpu.rs:16,33`、`gl.rs:12`、`Cargo.toml:26,62-72` | 条件编译 + Linux 系统库 + CI 冒烟 |
| 字体回退补 macOS（PingFang/Apple Emoji） | 小 | 1–2 人日 | `theme.rs:614-621`（无 macOS 路径），旧清单 D9 | 补路径 + 实机验证 |
| 截图采集三平台化（macOS `CGWindowList`、Linux `xwd`/portal） | 小 | 3–5 人日 | `capture.rs:199-202,205-264` | 每平台一个实现 + 失败文案 |
| Windows ARM64 新栈打包（MSVC + VS2026 + 映射表） | 中 | 1–2 周 | `scripts/package-arm64.mjs:13-34`、`scripts/native.ps1:9,44` | 脚本扩展 + 预检清单 + 实机验证 |
| Skia 预编译包三平台化 + CI 缓存 | 中 | 1 周 | `docs/skia-canvas-report.md:334-339`；`.github/workflows/*` 无 skia 任务 | 远端 URL/缓存、按 target 分派、SHA 校验 |
| too-core `cfg` 拆分 + 跨平台构建（含 bzip2/flate2 C 依赖） | 中 | 1–2 周 | `too-core/Cargo.toml:24-30`、`lib.rs:11`、`hardware.rs:100-136` | target 依赖拆分、模块门控、三平台编译 |
| GPU/内存检测后端（Metal/Vulkan/sysfs） | 中 | 2–3 周 | `hardware.rs:30-61,100-136` | 新后端 + `choose_adapter` 对接 + 语义文案 |
| macOS Skia **Metal** 后端 + CoreText 重标定 | 中 | 2–4 周 | `skia_painter/gpu.rs:33`、`fonts.rs:81`、`docs/pixel-baseline.md:5-11` | `make_metal`、`MTLDevice`/layer、重跑 sweep/card 标定 |
| Linux Skia GL/Vulkan + FreeType 重标定 | 中 | 2–3 周 | 同上 + fontconfig 依赖 | GLX/EGL 或 Vulkan、固定 fontconfig 镜像 |
| 每平台像素基线重建（A 类 oracle：在 mac/Linux 跑 Electron 原版取参考图） | 中 | 2–3 周/平台 | `docs/pixel-baseline.md`、`apps/desktop-egui/README.md:23-45` | 原版构建 + 采集 + 逐屏基线 + 容差裁定 |
| 音频（播放 + 采集；cpal/CoreAudio/ALSA） | 中 | 2–4 周 | `native/media-spike/REPORT.md:325`（新栈零实现） | 三平台 I/O + 音量/时钟同步 |
| 应用内视频解码后端（AVFoundation / VA-API） | 大 | 1–3 月 | `media-spike:13-18,121-131,309-313` | 平台解码 + GPU 零拷贝（否则内存超预算） |
| ffmpeg 三平台分发（可选组件、许可、体积） | 大 | 1–2 月 | `media-spike:185-203,280-281` | 裁剪构建、按需下载、GPL/LGPL 决策 |
| 音乐模式（loopback + Now Playing/MPRIS） | 大 | 4–8 周 | 旧清单 R23（未迁移） | 三平台采集与媒体信息 |
| 桌面层/壁纸/演出（挂桌面） | 极大 | macOS 不可行；Linux X11 1–2 月 | 旧清单 R4-R7、Q11/Q12 | 属旧栈结论，新栈沿用 |

---

## 6. 验证问题清单（每项给验证方法）

| 编号 | 待验证问题 | 验证方法 | 影响 |
|---|---|---|---|
| Q1 | macOS 上 skia-safe 0.153.3 的 Metal 后端能否建 `DirectContext` 并渲染 `--skia-card` | 把 `--skia-card` 的离屏路径改成 `ganesh+metal`（`MTLCreateSystemDefaultDevice` + `CAMetalLayer` 或 offscreen texture），在 Apple Silicon 上跑通并落 PNG；`cargo build --features metal` 走 `aarch64-apple-darwin` 包 | 决定 macOS 是否复用现有画笔/验收工具（**B2 的第一块**） |
| Q2 | macOS 上 `Font.setEdging(SubpixelAntiAlias)` 实际产出灰度还是 LCD | 用同一文字样本渲染后检查**同一像素 R/G/B 是否相等**（灰度则相等）；分别在 `CGFontRenderingFontSmoothingDisabled=YES/NO` 下各跑一次 | 决定 §3.2 的「不可达」结论是否需修正；决定是否保留 LCD 参数分支 |
| Q3 | macOS 的 A 类自洽能达到什么水平（vs macOS 原版 Chromium） | 先在 macOS 构建 Electron 原版，用 `tools/chromium` 同款页面截参考图，再跑 `--skia-sweep`（±1px，1/4 步长）与 `pxdiff` | 决定 macOS 的像素门是「文字 0」还是「容差 ±1」 |
| Q4 | `aarch64-pc-windows-msvc` 是否有本仓库需要的 feature 组合（`ganesh-gl` 或 `d3d`） | 在 skia-binaries 0.153.3 release 资产列表按 target 过滤；再在 ARM64 机器上 `cargo build --target aarch64-pc-windows-msvc` 实跑 | 决定 Windows ARM64 的渲染后端（GL vs D3D12）与工具链（VS2026） |
| Q5 | Windows ARM64 上 WGL/OpenGL 是否可用、`make_win()` 是否拿到完整 GL 入口 | 在 WoA 机器跑 `--skia-probe`，打印 `GL_VENDOR/RENDERER/VERSION`；失败则改 wgpu(DX12) 或 Skia D3D12 | 决定 Win ARM64 是否需要第二套 GPU 后端（成本翻倍） |
| Q6 | Linux 加 `x11`/`wayland` feature 后，透明/置顶/定位在 X11 与 Wayland 的实际差异 | 同一最小窗在 GNOME/KDE 的 Wayland 与 XWayland 各跑一次，记录 `outer_position` 返回值、置顶效果、截图方式 | 决定 Linux 是否只支持 X11（旧清单 Q4 的新栈翻版） |
| Q7 | Linux 固定镜像下文字能否收敛到「文字 0」 | 固定 FreeType 版本 + fontconfig（`rgba=none` 与 `rgb` 各一套）+ 125% DPI，跑 `--skia-sweep`/`pxdiff` | 决定 Linux 的门槛与镜像要求 |
| Q8 | `too-core` 拆分后三平台功能是否等价 | `cargo test`（现 101 项）+ 同一份模型/包在 mac/Linux 做「下载→校验→解压→导入→`selected.json`」全流程，比对文件树与 SHA | 决定「模型下载/管理」在矩阵中能否从 🟡 升 ✅ |
| Q9 | Metal/Vulkan 报出的显存数值与 DXGI 是否可比 | 同一台机器三平台各跑硬件检测；统一内存机器上确认 `dedicated` 语义；与 `llama-server --list-devices` 交叉核对 | 影响显存分档推荐与 UI 文案（旧清单 Q10） |
| Q10 | 三平台视频/透明端到端（含音频） | 用 `native/media-spike/fixtures/`（H.264 1440p30、VP9 alpha、ProRes 4444、绿幕）在 mac/Linux 各跑「播放 + 首帧 + 缩略图 + alpha」；用真实桌面截图验证透明窗 | 决定「视频播放/透明」是 🟡 还是 ❌（预算内） |
| Q11 | 三平台 Exe/包体积能否守住 50 MB | 各平台 release 构建 `too-desktop-egui`（含 skia 静态 + 4 个 woff2 字体），统计大小；再叠加 ffmpeg 可选组件验证「基础包 + 按需」是否成立 | Windows 现状 45.89 MB（`skia-canvas-report:218`）已接近上限；macOS universal2 会更大 |
| Q12 | Retina/分数缩放下的像素基线是否可定义 | 同屏在 100%/125%/200% 三档采集，比较布局盒与字形 ink bbox；确认基线只对「同 DPI」有效 | 决定 §3.5 的「仅同 DPI 内承诺」写法 |
| Q13 | 打包链扩展后 `verify-release`/`release-preflight` 能否覆盖新栈产物 | 在 `scripts/package-arm64.mjs` 加 too-desktop-egui 映射后跑 `--dir` 构建，检查 `verify-release.mjs` 是否报缺件 | 决定 ARM64 打包是「中」还是「大」 |
| Q14 | `SKIA_BINARIES_URL` 的远端可得性（三平台六 target） | 在 CI 上做一次干净构建（无本地缓存），记录下载耗时/失败回退（回退=全量 C++ 需要 LLVM，`skia-canvas-report:58`） | 决定 CI 可复现性（B2 的隐性阻塞） |

---

## 7. 外部事实索引

| 事实 | 来源（检索日 2026-11-28） |
|---|---|
| skia-binaries 预编译目标：Windows `x86_64/aarch64-pc-windows-msvc`、macOS `x86_64/aarch64-apple-darwin`、Linux `x86_64/aarch64-unknown-linux-gnu`（glibc ≥ 2.31）；Windows ARM64 用 VS2026 工具集；支持 Metal/Vulkan/GL/D3D 后端 | https://github.com/rust-skia/rust-skia （README「Platform Support, Build Targets, and Prebuilt Binaries」） |
| 0.153.3 资产命名（含 `aarch64-apple-darwin-ganesh-gl-…-metal-…`、`graphite-…-metal` 等） | https://github.com/rust-skia/skia-binaries/releases/expanded_assets/0.153.3 |
| eframe 0.37.0 于 2026-10-15 发布，默认 feature 含 `wgpu`/`x11`/`wayland`/`system_fonts`；`glow` 为可选 | https://crates.io/crates/eframe |
| winit 0.30.13 默认 feature 含 `x11`/`wayland` | https://crates.io/crates/winit/0.30.13 |
| macOS 10.14 起默认关闭亚像素 AA；Chromium M86 起尊重该设置（`RespectMacLCDTextSetting`） | https://issues.chromium.org/issues/40129927 ；https://developer.apple.com/forums/thread/694866 |
| OpenGL 自 macOS 10.14 弃用，Apple 建议 Metal | https://developer.apple.com/forums/thread/694866 |
| fontconfig 的 `rgba`/`hintstyle`/`lcdfilter` 为用户/发行版可配置项 | https://www.freedesktop.org/software/fontconfig/fontconfig-user.html |
| ffmpeg 硬件解码后端：D3D11VA/DXVA2（Win）、VideoToolbox（mac）、VA-API/NVDEC（Linux） | https://trac.ffmpeg.org/wiki/HWAccelIntro |
| BtbN FFmpeg-Builds 提供 `win64`/`winarm64`/`linux64`/`linuxarm64` 构建 | https://github.com/BtbN/FFmpeg-Builds/releases |
| macOS 无 ffmpeg 官方二进制：x64 走 evermeet.cx、arm64 走 osxexperts.net | https://github.com/eugeneware/ffmpeg-static （README） |
| Rust 目标层级：`aarch64-pc-windows-msvc` 为 Tier 2，`aarch64-apple-darwin`/`aarch64-unknown-linux-gnu` 为 Tier 1 | https://doc.rust-lang.org/nightly/rustc/platform-support.html |

---

## 8. 结论与建议顺序

1. **先做「能编译 + 能验证」的减法**（小/中）：`cfg` 门控 + eframe feature + too-core 拆分 + 三平台 CI 骨架。没有这层，后面所有矩阵都只是纸面判定。
2. **再决定 macOS 的 GPU 后端**（Q1/Q2）：Metal 是唯一长期路线；GL 在 macOS 只能当过渡。macOS 的像素目标应立刻从「对 Windows 基线」改成「对 macOS 原版基线」。
3. **Linux 按「固定镜像 + X11 优先」写进支持矩阵**；Wayland 只承诺结构一致（截图/定位不可自动化）。
4. **媒体/音频面单独排期**，不要混在「UI 可移植」里：它们的成本主要来自「从零实现 + 许可/体积取舍」，不是「换 API」。
5. **像素承诺的对外表述**：Windows 保留 `docs/pixel-baseline.md` 原文；macOS/Linux 明确写「平台内自洽 + 结构一致」，并说明「与 Windows 参考图逐像素一致」不在范围内（§3.5）。


