# TooDesktop 平台绑定现状盘点（可移植性基线）

> **性质**：只读盘点。未修改任何现有文件，未执行 git 操作。本文件是后续《跨平台可移植性复查报告》的输入基线。
> **对象**：`C:\Users\26959\文档\部署测试\TooDesktop-Rust`，`package.json` 版本 0.1.2（`package.json:3`）。
> **证据格式**：`仓库相对路径:行号`；多行绑定写作 `起始-结束`。行号对应盘点时的文件内容。
> **外部依据**：Electron 44 的平台标记（如 `setShape` 仅 Windows/Linux）只作补充；仓库内的使用位置一律给出。
> **读法**：`✅ 直接支持` / `🟡 需平台后端` / `❌ 不可行或无等价物` / `❓ 待验证`（验证方法见 2.1）。
> 每条的「判定」只针对**该条绑定**，不等于整个功能域可行：例如「壁纸引擎路径」判为不可行，但普通静态壁纸的播放调度本身是可移植的。

## 0. 摘要

- 产品现状是**单一 Windows 目标**：`README.md:6`、`README.md:42`（Windows 10 22H2/11 x64）、`electron-builder.yml:149-153`（仅 `--win zip`）。代码里没有 macOS/Linux 的产品分支，只有少量用于选择进程/工具的平台判断（`packages/agent/host.ts:205`、`packages/ai/voice.ts:34`、`packages/core/game-launcher.ts:10`）。
- 平台绑定分成三层：**Electron 主进程的桌面层编排**（`apps/desktop/main/*`）、**Rust Win32 原生运行器**（`native/desktop-runtime`）、**外部 Windows 程序/运行时**（Lively、.NET 语音、Ollama/llama.cpp/sd-cli/ComfyUI 的 Windows 构建）。业务状态机、编辑器、素材与生成编排在 `packages/*` 里基本是平台无关的。
- 决定可移植性上限的不是「窗口能不能显示」，而是 **Windows 桌面层级**：把 Chromium 窗口 `SetParent` 进 `WorkerW/Progman`（`native/desktop-runtime/src/main.rs:121-167`）在 macOS 没有公开等价物，在 Linux 只有 X11 可用、Wayland 不可用。
- 壁纸/装扮/音乐/游戏/演出 五类「桌面级」能力都建立在这个层级上（`packages/events/coordinator.ts:92-110` 统一走 `attach-wallpaper` / `attach-desktop-visual`）。因此它们不是「换一个 API」的问题，而是**换一套桌面集成模型**。
- 语音与硬件检测属于「需平台后端但路线明确」：sherpa-onnx 本身跨平台（`native/voice-engine/TooVoice.csproj:24`），Windows 专属的是 `net9.0-windows` + NAudio（`TooVoice.csproj:7,25-26`）；DXGI 换 Metal/Vulkan 即可复用现有选择规则（`native/too-core/src/hardware.rs:30-61`）。
- 规模（按行数粗估，含注释；不含 `apps/desktop-egui` 原型、`tests/`、`scripts/`）：业务与界面 TS/TSX 24,859 行，Rust 原生 4,660 行，C# 语音 821 行；其中约 **6.3k 行（约 21%）** 与平台强绑定或直接调用 Windows API/二进制，**约 79% 的源码可跨平台复用**（口径见 4.1）。

---

## 1. 平台绑定 API 清单

### 1.1 Electron 主进程与原生层（`apps/desktop/main/*`）

| 编号 | 位置 | 用途 | 功能域 | macOS / Linux 对应物 | 判定 |
| --- | --- | --- | --- | --- | --- |
| E1 | `apps/desktop/main/index.ts:108` | 定位并启动 `too-core.exe`（下载/导入/硬件检测） | 下载、模型、硬件 | 同一 Rust 程序按平台命名（macOS/Linux 无 `.exe` 后缀） | 直译 |
| E2 | `apps/desktop/main/index.ts:312` | 定位 `lively/Lively.exe`（壁纸引擎） | 壁纸 | **无**：Lively 是 Windows 专用 .NET/WPF 程序；macOS 无等价外部引擎 | 不可行 |
| E3 | `apps/desktop/main/index.ts:313` | 定位随包的 .NET 桌面运行时（供 Lively） | 壁纸 | **无**：`Microsoft.WindowsDesktop.App` 不存在于 macOS/Linux | 不可行 |
| E4 | `apps/desktop/main/index.ts:314-316` | 拼 `x86_64-pc-windows-gnullvm` 三元组、`node.exe`、`too-desktop-runtime.exe` | 桌面层、助手侧车 | 三元组换 `aarch64-apple-darwin` / `x86_64-unknown-linux-gnu`；可执行文件名按平台 | 直译 |
| E5 | `apps/desktop/main/index.ts:90-92` | `reg query HKCU\Network\<盘符>` 判断映射网络盘，启动前禁用 Chromium 沙箱 | 启动兼容 | macOS：`statfs`/`mount` 判 `MNT_LOCAL`；Linux：`/proc/mounts` 判 `cifs/nfs` | 需平台后端 |
| E6 | `apps/desktop/main/index.ts:116` | `%LOCALAPPDATA%\Lively Wallpaper` 作为 Lively 配置目录 | 壁纸 | macOS：`~/Library/Application Support`；Linux：`~/.config` | 直译 |
| E7 | `apps/desktop/main/index.ts:417`（测试用同款 `apps/desktop/main/assistant-check.ts:6,76`） | `safeStorage` 加密/解密 API Key 与语音密钥（Windows 上是 DPAPI） | 模型、语音密钥 | Electron 已抽象：macOS Keychain、Linux libsecret/kwallet；Linux 无 keyring 时需验证降级行为 | 需平台后端 |
| E8 | `apps/desktop/main/index.ts:494` | 定位 `too-voice.exe`（本地语音引擎） | 语音 | 需按新平台重新发布 .NET 引擎或改用跨平台运行时 | 需平台后端 |
| E9 | `apps/desktop/main/index.ts:496` | 定位 `llama-server.exe`（本地 LLM/声音克隆） | 对话、语音 | 官方有 macOS（Metal）与 Linux（Vulkan/CUDA）构建 | 直译 |
| E10 | `apps/desktop/main/index.ts:500` | 定位 `sd-cli.exe`（stable-diffusion.cpp Vulkan，本地生图） | AI 创作 | macOS 无官方 Metal 构建；Linux 可自编 Vulkan | 需平台后端 |
| E11 | `apps/desktop/main/index.ts:541` | `titleBarStyle:'hidden'` + `titleBarOverlay` + `TooDesktop.ico` 自定义标题栏 | 界面 | macOS：`titleBarStyle:'hiddenInset'` + 红绿灯留白；Linux：`titleBarOverlay` 受 DE 支持程度影响 | 直译 |
| E12 | `apps/desktop/main/index.ts:588-590` | 托盘图标、菜单、双击恢复 | 界面/后台 | macOS：菜单栏项；Linux：StatusNotifier（需 libappindicator） | 直译 |
| E13 | `apps/desktop/main/index.ts:245-251` | 演出/游戏浮层透明窗口；`win.setShape()` 限定 RPS 控制面板可点区域 | 演出、游戏 | `setShape` 文档标注仅 Windows/Linux（实验性），macOS 无此 API；Linux Wayland 不可靠 | 需平台后端 |
| E14 | `apps/desktop/main/index.ts:261`（另见 `:385`） | `getNativeWindowHandle().readBigUInt64LE()` 当 HWND 传给原生；`screen.dipToScreenRect()` 做 DIP→物理像素 | 桌面层、悬浮球 | macOS：句柄是 `NSView*`；`dipToScreenRect/screenToDipRect` 文档标注**仅 Windows**；Linux：X11 XID，Wayland 不支持 | 需平台后端 |
| E15 | `apps/desktop/main/taskbar-preview.ts:5-7` | `desktopCapturer` 截屏幕缩略图，按 `desktop.layout` 裁剪任务栏条带 | 桌面布局预览 | macOS：无任务栏概念（Dock/菜单栏），且需屏幕录制权限；Linux：PipeWire portal，DE 差异大 | 需平台后端 |
| E16 | `apps/desktop/main/image-decode.ts:8-11,24,44-54` | 用 PowerShell + WPF/WIC 解码 TIFF/HEIC（`nativeImage` 只认 PNG/JPEG） | 素材导入 | macOS：ImageIO/`sips`；Linux：libheif/ImageMagick | 需平台后端 |
| E17 | `apps/desktop/main/desktop-host-client.ts:132,155`（协议见 `desktop-host-wire.ts:3`） | `\\.\pipe\too-desktop-host-<uuid>` 命名管道 + 子进程承载全部桌面层窗口 | 桌面层隔离 | macOS/Linux：Unix domain socket / socketpair；macOS 需处理 104 字节路径上限 | 需平台后端 |
| E18 | `apps/desktop/main/desktop-host.ts:20,74,91` | 校验管道路径；把子进程窗口 HWND 回传主进程；代理 `setShape` 等调用 | 桌面层 | 同 E17；句柄语义见 E14 | 需平台后端 |
| E19 | `apps/desktop/main/interaction-launcher.ts:94,128-134,169-171,179` | 悬浮球：命名管道 + HWND + `attach-interaction`（挂桌面并改父窗口）+ `setShape` + 原生拖动 | 悬浮球 | macOS：窗口可做，但「挂到桌面图标之下」无公开 API；Linux：仅 X11 | 需平台后端（macOS 贴桌面部分不可行） |
| E20 | `apps/desktop/main/desktop-loading.ts:32,67,79-80` | 启动/切换壁纸时的桌面加载覆盖层：DIP→物理矩形 + `attach-desktop-loading` | 桌面层 | 同 E19 的桌面挂载问题 | 需平台后端 |
| E21 | `apps/desktop/main/index.ts:97` | `app.setAppUserModelId('app.toodesktop.windows')`（通知/任务栏分组） | 通知 | macOS：bundle id（Info.plist）；Linux：`.desktop` 文件 | 直译 |
| E22 | `apps/desktop/main/index.ts:95-96,169-176` | 网络盘环境禁用 Chromium 沙箱，失败时自动重启 | 启动 | macOS/Linux 的沙箱机制与故障模式不同，这段可整体条件化或删除 | 需平台后端 |
| E23 | `apps/desktop/main/index.ts:371,644` | 诊断信息里写 `process.getSystemVersion()`（Windows 版本号） | 诊断 | macOS：`sw_vers`；Linux：`/etc/os-release` | 直译 |

### 1.2 原生桌面运行器（`native/desktop-runtime`，Rust + windows-rs）

> 该 crate 全量依赖 `windows` / `windows-sys`（`native/desktop-runtime/Cargo.toml:9,13`），没有 `#[cfg(windows)]` 兜底；非 Windows 目标当前不可编译。

| 编号 | 位置 | 用途 | 功能域 | macOS / Linux 对应物 | 判定 |
| --- | --- | --- | --- | --- | --- |
| R1 | `native/desktop-runtime/src/main.rs:44-54` | `EnumWindows` + `FindWindowExW("SHELLDLL_DefView"/"SysListView32")` 找桌面图标列表窗口 | 图标探测、图标演出 | macOS：Finder 桌面图标无公开枚举 API；Linux：无标准（GNOME 默认不画桌面图标） | 不可行 |
| R2 | `native/desktop-runtime/src/desktop_icons.rs:57-139` | `IShellWindows`/`IFolderView2`/`IShellItemImageFactory` 枚举桌面图标并取 32bpp 位图转 PNG | 图标探测、图标演出 | 无等价 Shell 视图/图标工厂 | 不可行 |
| R3 | `native/desktop-runtime/src/desktop_icons.rs:16-30` | `EnumDisplayMonitors`/`GetMonitorInfoW` 取显示器物理矩形与工作区 | 桌面布局 | macOS：`NSScreen.frame/visibleFrame`；Linux：xrandr/Wayland output | 需平台后端 |
| R4 | `native/desktop-runtime/src/main.rs:84-108` | 找/唤起 `WorkerW`/`Progman` 作为壁纸宿主（`0x052C` 消息） | 壁纸、桌面层 | macOS：Finder 不开放桌面父窗口；Linux：X11 EWMH `_NET_WM_WINDOW_TYPE_DESKTOP` | 不可行（Linux X11 需平台后端） |
| R5 | `native/desktop-runtime/src/main.rs:121-167`（`SetParent` 在 `:138`） | 把 Chromium 窗口 `SetParent` 进壁纸宿主，改 `WS_EX_LAYERED`/`TOOLWINDOW`，非置顶 | 桌面层、壁纸 | macOS：无公开 API 把第三方窗口放到桌面图标下方 | 不可行 |
| R6 | `native/desktop-runtime/src/main.rs:146-167` | `attach-interaction`：悬浮球/面板挂桌面层并校验父窗口 | 悬浮球 | 同 R5 | 不可行（Linux X11 需平台后端） |
| R7 | `native/desktop-runtime/src/main.rs:237-266` | `attach-desktop-loading`：桌面加载覆盖层挂载 | 桌面层 | 同 R5 | 不可行（Linux X11 需平台后端） |
| R8 | `native/desktop-runtime/src/main.rs:188-220` | 悬浮球原生拖动：按刷新率跟随光标移动窗口 | 悬浮球 | macOS：定时器 + `screen.getCursorScreenPoint`（Wayland 不支持）；Linux：X11 可 | 需平台后端 |
| R9 | `native/desktop-runtime/src/main.rs:109-118` | `inspect-window`：HWND/类名/Z 序/前台窗口/DPI 诊断（自检与验收用） | 桌面层自检 | 无统一窗口模型可查 | 需平台后端 |
| R10 | `native/desktop-runtime/src/main.rs:271-287,481-503` | 守护子进程：`OpenProcess`/`WaitForSingleObject`/`TerminateProcess`，父进程死亡后恢复桌面 | 演出恢复 | macOS：dispatch source/kqueue；Linux：pidfd 或父进程轮询 | 需平台后端 |
| R11 | `native/desktop-runtime/src/main.rs:293-330` | `EnumWindows`+`GetWindowPlacement`/`SetWindowPlacement`/`SetForegroundWindow` 保存并恢复所有窗口 | 演出（显示桌面/恢复） | macOS：AXUIElement（需辅助功能权限）语义不同；Linux：X11 EWMH | 需平台后端 |
| R12 | `native/desktop-runtime/src/main.rs:389-416` | `ShowWindowAsync` 最小化/最大化/显示/隐藏；桌面图标 `SW_HIDE/SW_SHOWNA` | 演出动作 | macOS：NSWindow/`osascript`；Linux：EWMH（X11） | 需平台后端 |
| R13 | `native/desktop-runtime/src/main.rs:504-506` | `OpenInputDesktop` 判断当前是否可交互的「default」桌面（锁屏/切换桌面即中止演出） | 演出安全 | macOS：`CGSessionCopyCurrentDictionary`；Linux：X11 可 | 需平台后端 |
| R14 | `native/desktop-runtime/src/main.rs:509-512` + `archive.rs:3-8` | `--extract-7z` 用 `sevenz-rust2` 解压 ComfyUI 运行时 | 模型/运行时安装 | 纯 Rust 库，三平台可用 | 直译 |
| R15 | `native/desktop-runtime/src/main.rs:513-515` | `SetProcessDpiAwarenessContext` 每显示器 DPI 感知 | 界面/坐标 | macOS：系统自动 Retina；Linux：X11 DPI | 直译 |
| R16 | `native/desktop-runtime/src/main.rs:520-529` | 命名管道鉴权：`GetNamedPipeServerProcessId` 校验父进程 + nonce | 桌面层 IPC | macOS：`getpeereid`；Linux：`SO_PEERCRED` | 需平台后端 |
| R17 | `native/desktop-runtime/src/input.rs:37-79,94-100` | 低层鼠标/键盘钩子：演出期间独占鼠标、拦截桌面按键、`Ctrl+Alt+Esc` 紧急退出、`GetAsyncKeyState` | 演出输入接管 | macOS：CGEventTap + 辅助功能授权；Linux：X11 抓取；Wayland 不可行 | 需平台后端 |
| R18 | `native/desktop-runtime/src/event_mouse.rs:29-43` | `SendInput` 注入鼠标动画（`dwExtraInfo` 标记 + 送达确认） | 演出鼠标动画 | macOS：`CGEventPost`；Linux：XTest/uinput（Wayland 不可） | 需平台后端 |
| R19 | `native/desktop-runtime/src/event_window.rs:23-59` | `ShellWindows` COM 打开「此电脑」Explorer 窗口，`CabinetWClass` + `SetPropW` 标记所有权，`Navigate2` 到 `shell:MyComputerFolder` | 演出（窗口动作） | macOS：Finder 窗口需 AppleScript/Accessibility，语义不同；Linux：无标准文件管理器 API | 不可行 |
| R20 | `native/desktop-runtime/src/event_window.rs:114-135` | `GetWindowRect`/`WM_GETMINMAXINFO` 查询尺寸约束、`SetWindowPos` 移动真实窗口 | 演出窗口动作 | macOS：AXUIElement；Linux：EWMH（X11） | 需平台后端 |
| R21 | `native/desktop-runtime/src/window_visual.rs:43-60` | DWM 缩略图（`DwmRegisterThumbnail`）做动画中的实时窗口表示 | 演出窗口动作 | 无 DWM 等价；只能自绘（ScreenCaptureKit/合成器） | 不可行 |
| R22 | `native/desktop-runtime/src/event_hint.rs:32-38` | 顶置透明提示窗（紧急退出提示，`WS_EX_TRANSPARENT`） | 演出 | 普通 always-on-top 窗口即可 | 直译 |
| R23 | `native/desktop-runtime/src/music_audio.rs:24-49` | WASAPI loopback 抓系统输出做频谱；`GlobalSystemMediaTransportControlsSessionManager` 读歌名/歌手 | 音乐模式 | macOS：ScreenCaptureKit/CoreAudio tap + Now Playing（私有 API）；Linux：PipeWire monitor + MPRIS | 需平台后端 |

### 1.3 本地语音引擎（`native/voice-engine`，.NET）

| 编号 | 位置 | 用途 | 功能域 | macOS / Linux 对应物 | 判定 |
| --- | --- | --- | --- | --- | --- |
| V1 | `native/voice-engine/TooVoice.csproj:7` | `net9.0-windows` 目标框架 | 语音 | 改 `net9.0`；去掉 Windows 专属 API 后即可跨平台发布 | 需平台后端 |
| V2 | `native/voice-engine/TooVoice.csproj:25-26` | `NAudio.Wasapi` / `NAudio.WinMM`（WASAPI/WinMM 音频） | 语音采集 | macOS：CoreAudio/AVAudioEngine；Linux：ALSA/PulseAudio/PipeWire | 需平台后端 |
| V3 | `native/voice-engine/Microphone.cs:16-18,22-33` | `MMDeviceEnumerator` 枚举麦克风、`WasapiCapture` 采集 16kHz 单声道 | 语音唤醒/识别 | 平台音频后端替换；设备命名规则随系统 | 需平台后端 |
| V4 | `native/voice-engine/TooVoice.csproj:24` + `Program.cs:4` | sherpa-onnx 2.0.1 做 VAD/唤醒/识别/合成 | 语音 | 官方提供 osx-arm64/osx-x64/linux-x64 原生库，换 RID 即可 | 直译 |
| V5 | `native/voice-engine/Program.cs:79-85` + `Archive.cs:1-26` | SharpZipLib 解压 `.tar.bz2/.tar.gz/.zip` 模型包 | 模型管理 | 纯托管库，跨平台 | 直译 |
| V6 | `native/voice-engine/TooVoice.csproj:8` | `RuntimeIdentifiers` 仅 `win-x64;win-arm64` | 打包 | 增补 `osx-arm64;osx-x64;linux-x64` | 直译 |

### 1.4 底层核心（`native/too-core`，Rust）

| 编号 | 位置 | 用途 | 功能域 | macOS / Linux 对应物 | 判定 |
| --- | --- | --- | --- | --- | --- |
| C1 | `native/too-core/Cargo.toml:24-30` | `windows` crate 为无条件依赖（DXGI、内存、文件系统、控制台） | 全部核心 | 需 `[target.'cfg(windows)'.dependencies]` + `#[cfg]` 分支，否则 macOS/Linux 不可编译 | 需平台后端（构建门槛） |
| C2 | `native/too-core/src/hardware.rs:100-125` | `CreateDXGIFactory1`/`EnumAdapters1`/`GetDesc1` 枚举显卡与显存 | 硬件检测 | macOS：`MTLCopyAllDevices` + `recommendedMaxWorkingSetSize`；Linux：Vulkan `vkEnumeratePhysicalDevices` + `VkPhysicalDeviceMemoryProperties`（或 DRM/sysfs） | 需平台后端 |
| C3 | `native/too-core/src/hardware.rs:128-136` | `GlobalMemoryStatusEx` 取物理内存 | 硬件检测 | macOS：`sysctl hw.memsize`；Linux：`/proc/meminfo` | 需平台后端 |
| C4 | `native/too-core/src/hardware.rs:30-61` | `choose_adapter`：按独立显存优先、核显回退共享显存的选择规则（纯函数） | 硬件检测 | 三平台通用，可直接复用 | 直译 |
| C5 | `native/too-core/src/download.rs:160-170,585-587`、`extract.rs`、`import.rs`、`fsutil.rs` | 断点续传/SHA-256/安全解压/整目录替换/原子改名；磁盘满已同时识别 28/39/112 | 下载、模型导入 | 已按 POSIX + Windows 双写，跨平台 | 直译 |

> `native/too-core/README.md:66,157` 把「DXGI」写进了对外契约与实现说明，换后端时需同步改文档（不影响代码判定）。

### 1.5 便携启动器（`native/launcher`，Rust）

| 编号 | 位置 | 用途 | 功能域 | macOS / Linux 对应物 | 判定 |
| --- | --- | --- | --- | --- | --- |
| L1 | `native/launcher/src/main.rs:99` | `GetDriveTypeW` 判断自身是否在网络盘 | 启动 | 无盘符概念：macOS `statfs.f_flags & MNT_LOCAL`；Linux `/proc/mounts` fstype | 需平台后端 |
| L2 | `native/launcher/src/logic.rs:42-78` | UNC/盘符/`\\?\` 路径归一化与网络盘判定（纯逻辑） | 启动 | 仅 Windows 语义；POSIX 下可整体省去 | 直译 |
| L3 | `native/launcher/src/main.rs:125-166` | `CreateProcessW` 拉起 `TooDesktop-app.exe`，Job Object `KILL_ON_JOB_CLOSE` 保证随启动器退出 | 启动 | macOS：`posix_spawn` + kqueue；Linux：`fork/exec` + `PR_SET_PDEATHSIG` 或 cgroup | 需平台后端 |
| L4 | `native/launcher/src/main.rs:196-202` | `MessageBoxW` 弹缺少程序/启动失败提示 | 启动 | macOS：NSAlert/`osascript`；Linux：zenity/GTK；更简单是交给 Electron 自己提示 | 不可行 |

### 1.6 Node/TS 业务与适配层（`packages/*` 与主进程适配）

| 编号 | 位置 | 用途 | 功能域 | macOS / Linux 对应物 | 判定 |
| --- | --- | --- | --- | --- | --- |
| N1 | `packages/integrations/native.ts:39`（同 `:55-58`） | `\\.\pipe\too-desktop-<pid>-<uuid>` 服务端 + `--pipe` 拉起原生运行器 | 桌面层、音乐、游戏 | Unix domain socket / socketpair；注意路径长度 | 需平台后端 |
| N2 | `packages/integrations/native.ts:104-106` | 注释与实现依赖「Windows 命名管道无半关闭」：退出时直接 destroy 句柄 | 桌面层 | POSIX：`shutdown`/`close` 语义不同 | 需平台后端 |
| N3 | `packages/integrations/native.ts:30,58` | `spawn(..., {windowsHide:true})` | 进程 | Node 在 POSIX 忽略该选项 | 直译 |
| N4 | `packages/integrations/lively.ts:30` | `LOCALAPPDATA` 下 Lively 配置目录 | 壁纸 | 对象不存在（见 E2） | 不可行 |
| N5 | `packages/integrations/lively.ts:88-102` | 读 `WallpaperLayout.json`/`Settings.json`，等待播放器清空 | 壁纸 | Lively 私有数据格式，无等价 | 不可行 |
| N6 | `packages/integrations/lively.ts:136-144` | 生成 Lively 工程目录与 `LivelyInfo.json`，用 WebView2 播放本地页 | 壁纸（装扮） | WebView2 仅 Windows | 不可行 |
| N7 | `packages/integrations/lively.ts:179-180` | 注释：raised Windows 桌面上 Lively CLI 截图可能失败 | 壁纸 | 无此问题/无此对象 | 不可行 |
| N8 | `packages/integrations/lively-process.ts:15-21` | PowerShell `Get-CimInstance Win32_Process` 查 `Lively.exe` 与会话 | 壁纸 | 若换自研引擎，用 `ps`/`pgrep`；但对象是 Lively | 不可行 |
| N9 | `packages/integrations/lively-process.ts:49-53` | 等待命名管道 `Grpc_LIVELY:DESKTOPWALLPAPERSYSTEM<user>` 出现 | 壁纸 | 无等价（Lively 专属 IPC） | 不可行 |
| N10 | `packages/integrations/lively-profile.ts:98,113` | 用 `symlink(..., 'junction')` 接管 Lively 配置目录 | 壁纸 | Windows junction；POSIX 需 `rename` 方案 | 不可行 |
| N11 | `packages/integrations/dotnet-runtime.ts:24-26` | 校验 `hostfxr`/`coreclr`/`PresentationFramework`（WindowsDesktop） | 壁纸 | 无 WindowsDesktop 运行时 | 不可行 |
| N12 | `packages/integrations/outfit-player.ts:49-52` | WebView2 本地页 origin = `SHA1(folder)` 前 8 字节 + `.localhost` | 壁纸（装扮） | Lively/WebView2 专属映射 | 不可行 |
| N13 | `packages/integrations/outfit-player.ts:1-132` | 本地 HTTP 播放页 + SSE 回执 + 逐屏媒体确认（逻辑本身与平台无关） | 壁纸（装扮） | 可原样复用，换宿主窗口即可 | 直译 |
| N14 | `packages/core/game-launcher.ts:9-13` | Steam 安装目录：`C:/Program Files*` + `reg.exe query HKCU/HKLM\...\Valve\Steam` + `libraryfolders.vdf` | 游戏 | macOS：`~/Library/Application Support/Steam`；Linux：`~/.steam/steam` + `libraryfolders.vdf` | 需平台后端 |
| N15 | `packages/core/game-launcher.ts:6` | `steam://rungameid/<appid>` 启动游戏 | 游戏 | 三平台 Steam 均支持该 URI | 直译 |
| N16 | `packages/agent/workspaces.ts:39-41` | 工作区路径安全：拒绝 `con/prn/aux/nul/com1-9/lpt1-9`、尖括号/引号/冒号/问号/星号/竖线、控制字符、尾随点或空格、ADS | 助手工作区 | macOS 仅 `/`（及历史 `:`）非法、Linux 仅 `/`+NUL：当前规则在非 Windows **过度拒绝**合法文件名 | 直译（需按平台收放） |
| N17 | `packages/agent/workspaces.ts:12` | `process.platform==='win32' ? '\\' : '/'` 拼接越界判断 | 助手工作区 | 已是跨平台写法 | 直译 |
| N18 | `packages/integrations/local-model.ts:49` | 定位并启动 `ollama.exe` | 本地模型 | 官方 macOS/Linux 二进制（`ollama`） | 直译 |
| N19 | `packages/integrations/local-model.ts:33-39,63` | 子进程环境变量白名单：`SystemRoot/PATH/APPDATA/LOCALAPPDATA/ProgramData/COMSPEC/PATHEXT/USERPROFILE` | 本地模型 | POSIX：`HOME`/`XDG_*`/`TMPDIR`；白名单需改写 | 直译 |
| N20 | `packages/integrations/local-model.ts:96-111` | `taskkill /PID <pid> /T /F` 结束 Ollama 进程树 | 进程治理 | POSIX：`process.kill(-pgid)` 或 `pkill -P` | 需平台后端 |
| N21 | `packages/ai/llama-process.ts:79-88` | `tasklist /FI "PID eq"` 确认陈旧 PID 仍是 llama-server 后再杀 | 对话、语音 | macOS：`ps -p <pid> -o comm=`；Linux：`/proc/<pid>/comm` | 需平台后端 |
| N22 | `packages/ai/installation.ts:21,32,40` | 用 `ollama.exe` 校验/启动本地理解引擎 | 本地模型 | 换二进制名即可 | 直译 |
| N23 | `packages/integrations/flash-next-runtime.ts:41,74-78` | `llama-server.exe` + CUDA DLL，启动/结束时 `taskkill` | 对话（Flash-Next） | 需 macOS Metal / Linux CUDA-Vulkan 资产与进程治理 | 需平台后端 |
| N24 | `packages/ai/flash-next-installation.ts:18` | 校验 `llama-server.exe` + `cuda*.dll` 完整性 | 对话 | 资产列表随平台变化 | 需平台后端 |
| N25 | `packages/ai/core-bridge.ts:29-30` | `too-core.exe` 路径（打包/开发两套） | 下载、硬件 | 换文件名 | 直译 |
| N26 | `packages/ai/local-image.ts:119-136,185` | `sd-cli.exe`（Vulkan）本地生图，8GB 显存门槛 | AI 创作 | macOS：无官方 Metal 构建；Linux：需自编 Vulkan 版 | 需平台后端 |
| N27 | `packages/generation/runtime-installer.ts:19` | 运行时目录 schema 把平台写死为 `'win32-x64-nvidia'` | AI 创作（H3） | 需扩为 `darwin-arm64-mps` / `linux-x64-nvidia` 等 | 需平台后端 |
| N28 | `packages/generation/runtime-installer.ts:72`、`packages/integrations/comfyui-generation.ts:425` | `taskkill /PID /T /F` 结束 Python/ComfyUI 进程树 | AI 创作 | POSIX 进程组 | 需平台后端 |
| N29 | `packages/integrations/comfyui-generation.ts:171,190` | `python`（standalone-env）+ `main.py` 启动 ComfyUI，`windowsHide` | AI 创作 | 需各平台 standalone env / 自带解释器 | 需平台后端 |
| N30 | `packages/ai/too-voice.ts:35` | `spawn(too-voice.exe)` 并注入 `DOTNET_ROOT`、`DOTNET_MULTILEVEL_LOOKUP` | 语音 | 引擎重发布后路径/运行时变量随之变化 | 需平台后端 |
| N31 | `packages/ai/voice.ts:19,34,46` | 旧版 Python 语音：`python/python.exe`；`process.platform!=='win32'` 直接抛错；`taskkill` | 语音（悬浮球旧链路） | Python embeddable 仅 Windows；macOS/Linux 需 venv/系统 Python + 平台音频 | 不可行（保留 Windows 专属） |
| N32 | `packages/agent/tools.ts:16,37-39` | 助手工具集含 PowerShell 工具，系统提示写「当前在 Windows 运行」 | 助手侧车 | Pi 自带 `bash` 工具（`packages/agent/pi-runtime.ts:8`）；提示词按平台改写 | 直译 |
| N33 | `packages/agent/client.ts:26` | 给 agent 子进程注入 `HOME/USERPROFILE/APPDATA/LOCALAPPDATA` 等 | 助手侧车 | POSIX：`HOME`+XDG；多余变量无害 | 直译 |
| N34 | `packages/update/windows-pe.ts:1-11` | 解析 PE 头判断 x64/ARM64 | 打包、更新 | macOS：Mach-O；Linux：ELF；需新实现 | 需平台后端 |
| N35 | `packages/core/store.ts:26` | SQLite 库放在数据目录（WAL 模式，`store.ts:27`） | 数据 | `node:sqlite` 三平台可用 | 直译 |
| N36 | `packages/core/diagnostics.ts:36`（同 `:74-80`） | 脱敏 `%USERPROFILE%`；读取 Lively 日志 | 诊断 | macOS/Linux：`HOME`；Lively 日志项随 E2 消失 | 直译 |
| N37 | `apps/desktop/renderer/src/audio-devices.ts:2-3,13-14` | 麦克风/扬声器按 Windows 设备名存储，供 NAudio 与 Chromium 两侧匹配 | 设置、语音 | macOS：CoreAudio 名称；Linux：PulseAudio/PipeWire 名称；Chromium label 需重新映射 | 需平台后端 |
| N38 | `apps/desktop/main/visual-check.ts:18,29` | 验收脚本用固定 Python 路径 + `PIL.ImageGrab(all_screens=True)` 截全桌面 | 验收 | macOS：`screencapture`；Linux：ImageMagick/portal | 需平台后端 |
| N39 | `apps/desktop/main/reference-reader.ts:39` | 用 H3 运行时自带 Python + PyAV 抽参考视频帧 | AI 创作 | 需各平台 Python 环境（或改用 ffmpeg 抽帧） | 需平台后端 |

### 1.7 脚本与 CI（`scripts/*`、`.github/workflows`）

| 编号 | 位置 | 用途 | 功能域 | macOS / Linux 对应物 | 判定 |
| --- | --- | --- | --- | --- | --- |
| S1 | `.github/workflows/ci.yml:22,27` | 默认 shell `pwsh`，`runs-on: windows-latest` | CI | 需 `matrix: [windows, macos, ubuntu]` + `bash` | 需平台后端 |
| S2 | `.github/workflows/release.yml:33,143,239,556` | 四个 job 全部 `windows-latest` | 发布 | 分平台 job + 签名/公证 | 需平台后端 |
| S3 | `.github/workflows/release.yml:271-276,317-320` | `setup-dotnet`、`choco install ffmpeg/innoextract` | 发布 | macOS：brew；Linux：apt | 直译 |
| S4 | `.github/workflows/release.yml:279-308` | `download-runtime.ps1` 拉 rustup/dotnet/dotnet-desktop/lively | 发布 | Lively/WindowsDesktop 无对应；其余换平台资产 | 需平台后端 |
| S5 | `.github/workflows/release.yml:331-332` | llama.cpp `win-vulkan-x64` 资产 | 发布 | macOS：Metal 构建；Linux：Vulkan/CUDA | 直译 |
| S6 | `.github/workflows/release.yml:404` | `electron-builder --win zip` | 打包 | `--mac`（dmg/zip + notarize）、`--linux`（AppImage/deb） | 直译 |
| S7 | `scripts/native.ps1:3-30,32-65` | PowerShell 构建：gnullvm/MSVC 三元组、`libunwind.dll`、`-C target-feature=+crt-static` | 构建 | macOS：`cargo build --target aarch64-apple-darwin`；Linux：`cargo build` | 需平台后端 |
| S8 | `scripts/dev.ps1:4-27` | 开发脚本：`USERPROFILE`、`.cache\codex-runtimes`、`pnpm.cmd`、HKCU 代理 | 开发 | macOS/Linux：重写为 `.sh`/`justfile` | 直译 |
| S9 | `TooDesktop.cmd:2`、`scripts/dev.cmd:2` | `cmd` + `powershell.exe -File` 入口 | 启动 | macOS：`.command`/`.sh`；Linux：`.sh`/`.desktop` | 直译 |
| S10 | `scripts/create-shortcut.ps1:3-10` | `WScript.Shell` 创建 `TooDesktop.lnk` | 快捷方式 | macOS：替身/`.app`；Linux：`.desktop` | 不可行 |
| S11 | `scripts/download-runtime.ps1:19` | 读 `HKCU\...\Internet Settings` 代理 | 构建 | macOS：`scutil --proxy`；Linux：环境变量 | 直译 |
| S12 | `scripts/setup-native.ps1:6` | 读注册表代理 + 安装 gnullvm 工具链 | 构建 | 无需 gnullvm | 需平台后端 |
| S13 | `scripts/prepare-sdcpp.mjs:1-3,10-12,30-33` | 下载 Windows Vulkan `sd-cli.exe`，用 `tar.exe` 解压 | 打包、AI 创作 | macOS：无官方包；Linux：自编 + `tar` | 需平台后端 |
| S14 | `scripts/prepare-llama-arm64.mjs:9,25-28`、`scripts/package-arm64.mjs:13-17` | Windows ARM64 专用打包链（llama win-vulkan-arm64、PowerShell、voice `--arch=arm64`） | 打包（ARM64） | 与 macOS/Linux 无关，保留为 Windows ARM64 分支即可 | 不可行（平台专属） |
| S15 | `scripts/voice-build.mjs:11-19` | `dotnet publish -r win-<arch>`，产物 `too-voice.exe` | 构建、语音 | 新增 `osx-*/linux-*` RID 与产物校验 | 需平台后端 |
| S16 | `scripts/windows-target.mjs:1-7` | Windows 三元组/目录约定 | 构建 | 换三元组映射 | 需平台后端 |
| S17 | `scripts/release-preflight.mjs:21,29,38-58` | 预检清单：`node.exe`、`too-desktop-runtime.exe`、`Lively.exe`、`PresentationFramework.dll`、`too-core.exe` | 发布 | 需按平台重写清单 | 需平台后端 |
| S18 | `scripts/verify-release.mjs:38-57` | 解包校验 `TooDesktop.exe`、`libunwind.dll`、`sd-cli.exe`、`clipboard-win32-arm64` 等 | 发布 | 需按平台重写 | 需平台后端 |
| S19 | `scripts/verify-native.mjs:7`、`verify-desktop-restore.mjs:7`、`verify-window-motion.mjs:10,46`、`verify-wallpaper.mjs:36-37,58-61`、`verify-background-engine.mjs:11-13`、`verify-event-window.mjs:4` | 验收脚本直接依赖 Windows 原生 exe / Lively / HWND / PowerShell 截图 | 验收 | macOS 无对象；Linux 仅 X11 部分可重写 | 不可行 |
| S20 | `scripts/capture-motion-window.ps1:14,46` | PowerShell P/Invoke `user32!EnumWindows` 截取真实窗口 | 验收 | macOS：`screencapture -l`；Linux：`import`/`xwd` | 不可行 |
| S21 | `scripts/inspect-lively-ui.ps1:14,46` | 枚举 Lively 窗口与进程做诊断 | 验收（Lively） | 对象不存在 | 不可行 |
| S22 | `scripts/compact-release.mjs:5,15,21` | 调 `ffmpeg`（`TOO_FFMPEG` 或 PATH）压缩内置视频 | 发布 | 三平台均可安装 ffmpeg | 直译 |

### 1.8 资源、数据与打包

| 编号 | 位置 | 用途 | 功能域 | macOS / Linux 对应物 | 判定 |
| --- | --- | --- | --- | --- | --- |
| D1 | `electron-builder.yml:1` | `appId: app.toodesktop.windows` | 打包 | macOS：bundle id；Linux：desktop entry id | 直译 |
| D2 | `electron-builder.yml:149-153` | `win.executableName`、`.ico`、`--win zip` 目标 | 打包 | macOS：`.icns` + dmg/zip；Linux：png + AppImage/deb | 直译 |
| D3 | `electron-builder.yml:40-45,50,62,100,127-146` | `extraResources` 全部是 Windows 产物（voice-engine win-x64、llama-server.exe、sd-cli.exe、node.exe、too-desktop-runtime.exe、too-core.exe、Lively、.NET） | 打包 | 需按平台裁剪/替换资源树 | 需平台后端 |
| D4 | `config/runtimes.json:4,13,22,30,38` | 运行时目录：ollama-windows-amd64、lively setup、dotnet win-x64、windowsdesktop win-x64、rustup win-msvc | 运行时下载 | 需 macOS/Linux 目录（ollama-darwin/linux、无 Lively） | 需平台后端 |
| D5 | `config/h3-runtime.json:6,28-30` | H3 运行时平台写死 `win32-x64-nvidia`，路径 `standalone-env/python.exe`、`uv.exe` | AI 创作 | 需平台化运行时包（macOS MPS / Linux CUDA） | 需平台后端 |
| D6 | `config/voice-runtime.json:4-5,138-145` | 旧语音环境：Windows embeddable Python + `win_amd64` torch/torchaudio wheel | 语音（旧） | macOS/Linux 无 embeddable 包；需 venv + 对应 wheel | 需平台后端 |
| D7 | `config/flash-next-runtime.json:5,14` | Flash-Next 引擎资产：`cudart/llama ... win-cuda-13.3-x64.zip` | 对话 | 换 macOS Metal / Linux CUDA 资产 | 需平台后端 |
| D8 | `apps/desktop/main/index.ts:109-110` | 数据目录策略：打包版放 exe 同级 `data`，并 `app.setPath('userData', ...)` | 数据 | Linux 可行；macOS `.app` 内不可写且影响签名，需改为 `~/Library/Application Support` | 直译 |
| D9 | `apps/desktop-egui/src/theme.rs:614-621` | egui 内置中文字体回退：4 个 Windows 字体 + 2 个 Linux 路径，**没有 macOS**；`theme.sample.json:26-29` 同 | egui 原型 | macOS：`/System/Library/Fonts/PingFang.ttc` 等 | 直译 |
| D10 | `apps/desktop/renderer/src/media.css:6` | 桌面图标字体族 `"Segoe UI","Microsoft YaHei UI"` | 界面 | macOS：`-apple-system`/`PingFang SC`；Linux：Noto Sans CJK | 直译 |
| D11 | `resources/voice/setup.py:1`、`resources/voice/worker.py:1`（环境见 D6） | 旧语音的安装器/工作进程（faster-whisper + Qwen-TTS） | 语音（旧） | 依赖平台 Python 与 wheel | 需平台后端 |
| D12 | `resources/branding/TooDesktop.ico`、`resources/licenses/Lively-GPL-3.0.txt`（见 `scripts/release-preflight.mjs:29`） | 图标与随包许可证 | 打包 | 需要 `.icns`；Lively 许可证随 Lively 一起移除 | 直译 |

### 1.9 清单统计

| 区域 | 条数 | 主要绑定面 |
| --- | --- | --- |
| E·Electron 主进程 | 23 | 外部程序路径、桌面层编排、safeStorage、命名管道、HWND/DIP 坐标 |
| R·桌面运行器（Rust） | 23 | WorkerW/SetParent、图标、鼠标注入、窗口/DWM、WASAPI、守护 |
| V·语音引擎（.NET） | 6 | `net9.0-windows`、NAudio、sherpa-onnx、RID |
| C·底层核心（Rust） | 5 | `windows` 依赖、DXGI、内存、选择规则、下载/解压 |
| L·便携启动器 | 4 | `GetDriveTypeW`、Job Object、`MessageBoxW` |
| N·Node/TS 适配 | 39 | Lively、Steam、进程治理、Python 运行时、PE、保留字 |
| S·脚本与 CI | 22 | PowerShell、GitHub Actions、Windows 验收脚本 |
| D·资源与打包 | 12 | electron-builder、运行时目录、字体、旧语音环境 |
| **合计** | **134** | |

| 判定 | 条数 | 备注 |
| --- | --- | --- |
| 直译 | 43 | 多为路径/命名/开关级改动；真正的零改动复用见 4.1 |
| 需平台后端 | 65 | 集中在桌面挂载、输入注入、音频、GPU、进程治理、打包 |
| 不可行 | 26 | Lively 壁纸/装扮体系 11（E2、E3、N4-N12）；桌面层与图标/窗口/DWM 8（R1、R2、R4-R7、R19、R21）；`.lnk`/Windows ARM64 专属/Windows 验收脚本 5（S10、S14、S19-S21）；启动器 `MessageBoxW` 1（L4）；旧 Python 语音 1（N31）。其中 R4、R6、R7 另注明「Linux X11 有平台后端路线」 |

### 1.10 与委托清单的对照（易误解点）

| 委托清单提到的绑定 | 实际所在位置 | 说明 |
| --- | --- | --- |
| PrintWindow / BitBlt | `apps/desktop-egui/src/capture.rs:257-263`；`scripts/capture-motion-window.ps1:14,46` | **不在** `apps/desktop/main`：主进程的屏幕像素来自 `desktopCapturer`（`taskbar-preview.ts:5-7`）；PrintWindow 只用于 egui 像素验收工具与 PowerShell 验收脚本 |
| Job Object | `native/launcher/src/main.rs:125-166` | 便携启动器，不在 Electron 主进程；桌面宿主的进程树清理走 `taskkill`（`desktop-host-client.ts:228`） |
| DPAPI / safeStorage | `apps/desktop/main/index.ts:417` | Electron `safeStorage` 封装；Windows 下即 DPAPI，macOS/Linux 由 Electron 换后端（E7） |
| 注册表读取 | `index.ts:92`（`HKCU\Network`）、`packages/core/game-launcher.ts:11`（Steam）、`scripts/native.ps1:18` 与 `scripts/dev.ps1:10`（代理） | 三处用途不同：网络盘探测（可换 statfs）、Steam 库定位（可换目录扫描）、开发代理（可换环境变量）；均不影响核心数据 |
| fsutil / `reg` spawn | `index.ts:92` 只有 `reg`；`fsutil` 指 `native/too-core/src/fsutil.rs`（Rust 模块，非系统命令） | 不要与 Windows 的 `fsutil.exe` 混淆 |
| 窗口层级 / desktop parenting | `native/desktop-runtime/src/main.rs:121-167,237-266` | 全部在 Rust 原生层；TS 层只传句柄与矩形（`coordinator.ts:92-110`） |
| LNK 快捷方式 | `scripts/create-shortcut.ps1:3-10` | 仅开发/本地便捷脚本，产品本身用 `.cmd` 启动（`TooDesktop.cmd:2`），不属于产品功能 |
| COM / WMI | COM：`native/desktop-runtime/src/event_window.rs:23`、`desktop_icons.rs:58-76`；WMI：`packages/integrations/lively-process.ts:15,28`（PowerShell CIM） | TS 层没有直接 COM/WMI 调用；都集中在原生层与 PowerShell 子进程 |

---

## 2. 功能 × 平台矩阵

> 判定以「**现状代码原样**跑到该平台」为准：`✅` 可直接用；`🟡` 需要平台后端/分支；`❌` 无等价物或与产品语义冲突；`❓` 需要实机验证（见 2.1）。
> 「现状证据」列只给关键锚点，完整绑定见第 1 节。

| 功能域 | Windows | macOS | Linux | 现状证据（关键） | 缺口说明 |
| --- | --- | --- | --- | --- | --- |
| 主界面（Electron + React） | ✅ | 🟡 | 🟡 | `apps/desktop/main/index.ts:541`；`apps/desktop/renderer/src/*` | 页面本体可复用；标题栏（`titleBarOverlay`）、`.ico`、`getSystemVersion`、`dipToScreenRect` 需平台分支。macOS 的 `dipToScreenRect` 属 Windows 专属 API，需重点验证（见 Q1/Q2） |
| 界面（egui/winit 原型） | 🟡 | 🟡 | 🟡 | `apps/desktop-egui/Cargo.toml:24`（eframe 0.37 + glow）；`README.md:13,102-106`；`src/capture.rs:199-201`；`src/theme.rs:614-621` | 仅是**空壳路由 + 像素验收工具**，不是产品 UI；eframe/winit 本身跨平台，但仓库内可见的缺口是：截图采集仅 Windows、字体回退缺 macOS；透明窗/托盘/IME/置顶等能力需另做 spike（Q18） |
| 下载 | ✅ | ✅ | ✅ | `packages/ai/core-bridge.ts:29-30`；`native/too-core/src/download.rs` | 代码可直译；需先解决 `too-core` 的 `windows` 无条件依赖（C1）才能编译 |
| 模型管理（导入/校验/切换） | ✅ | ✅ | ✅ | `packages/ai/installation.ts:21-40`；`native/too-core/src/import.rs` | 逻辑跨平台；Ollama/llama 二进制按平台替换（N18/N22/N23） |
| 硬件检测（GPU/显存/内存） | ✅ | 🟡 | 🟡 | `native/too-core/src/hardware.rs:100-136`；`packages/ai/hardware.ts:10-12` | 选择规则（C4）可复用；DXGI→Metal/Vulkan 是必须的新后端（成本中） |
| 图标探测（桌面图标枚举/取图） | ✅ | ❌ | ❌ | `native/desktop-runtime/src/desktop_icons.rs:57-139`；`main.rs:44-54` | macOS 无公开枚举 API；Linux 无标准桌面图标模型（GNOME 默认不显示） |
| 壁纸（静态/动态/多屏/Lively） | ✅ | ❌ | 🟡 | `apps/desktop/main/index.ts:312-317`；`packages/integrations/lively.ts:30-225` | Lively 是 Windows 专属外部程序（E2）；macOS 无等价引擎，Linux 只能 X11 自研宿主；Wayland 不可行 |
| 桌面层（窗口挂到 Explorer 桌面） | ✅ | ❌ | 🟡 | `native/desktop-runtime/src/main.rs:121-167,237-266`；`packages/events/coordinator.ts:92-110` | macOS 无「桌面图标之下」公开 API；Linux 仅 X11 `_NET_WM_WINDOW_TYPE_DESKTOP`；Wayland 无协议 |
| 悬浮球 | ✅ | 🟡 | 🟡 | `apps/desktop/main/interaction-launcher.ts:94-179` | 普通置顶透明窗可做；「贴桌面 + 非矩形可点区域 + 原生拖动」需平台后端；macOS `setShape` 不可用 |
| 语音-唤醒 | ✅ | 🟡 | 🟡 | `native/voice-engine/Microphone.cs:16-33`；`TooVoice.csproj:7,24-26` | sherpa KWS 可移植；音频采集与 TFM 是平台工作（成本中） |
| 语音-识别 | ✅ | 🟡 | 🟡 | `TooVoice.csproj:24`；`Program.cs:86-92` | 同上；识别模型与引擎本身跨平台 |
| 语音-合成 | ✅ | 🟡 | 🟡 | `TooVoice.csproj:24`；`packages/ai/voice-clone.ts`（llama-server） | sherpa VITS 可移植；llama-server 需平台二进制 |
| 演出 overlay（透明视频） | ✅ | ❌ | 🟡 | `apps/desktop/main/index.ts:242-280`；`coordinator.ts:92-110` | 透明窗口本身可做，但「挂到桌面」是演出语义的一部分；macOS 只能降级为普通置顶窗（❌ as-designed） |
| 演出动作（图标/鼠标/显示桌面/窗口） | ✅ | ❌ | 🟡 | `native/desktop-runtime/src/input.rs:37-79`；`event_mouse.rs:29-43`；`event_window.rs:23-135` | 图标与窗口动作用到 Shell/COM/DWM，macOS 无等价；鼠标注入 Linux 仅 X11 |
| 游戏（猜拳浮层） | ✅ | ❌ | 🟡 | `apps/desktop/main/index.ts:242-280`；`packages/core/rps-game.ts` | 依赖桌面挂载 + `setShape` + 原生窗口动作；逻辑（回合/计分）可复用 |
| 音乐模式 | ✅ | 🟡 | 🟡 | `native/desktop-runtime/src/music_audio.rs:24-49`；`packages/core/music-mode.ts:18` | WASAPI+GSMTC 需换 CoreAudio tap/Now Playing 或 PipeWire+MPRIS；桌面挂载同「桌面层」 |
| 助手侧车（Pi agent） | ✅ | ✅ | ✅ | `packages/agent/host.ts:205`；`packages/agent/tools.ts:16,39` | Node 侧车跨平台；工具集切 bash、提示词按平台改写即可 |
| 对话/本地推理（Ollama、llama.cpp） | ✅ | ✅ | ✅ | `packages/integrations/local-model.ts:49`；`apps/desktop/main/index.ts:496` | 官方有 macOS/Linux 构建；模型文件与 API 兼容 |
| AI 创作/生图（H3/ComfyUI/sd-cli） | ✅ | 🟡 | 🟡 | `config/h3-runtime.json:6,28-30`；`packages/ai/local-image.ts:119-185` | ComfyUI 可换 macOS MPS / Linux CUDA 运行时包（工程量大、性能未验证）；sd-cli 无官方 macOS 构建 → 本地生图在 macOS 基本 ❌ |
| 打包与更新 | ✅ | 🟡 | 🟡 | `electron-builder.yml:149-153`；`packages/update/windows-pe.ts:1-11` | electron-builder 能产出 mac/linux 包；但 PE 校验、zip 便携布局、原生程序切换式更新器都要重做 |

### 2.1 ❓ 待验证清单（附验证方法）

| 编号 | 待验证问题 | 验证方法 | 影响 |
| --- | --- | --- | --- |
| Q1 | macOS 上 `win.getNativeWindowHandle()` 返回 `NSView*`（而非窗口），`readBigUInt64LE()` 传给原生是否还有意义 | 在 macOS 跑 Electron 44 最小样例，打印句柄长度与 `NSView`/`NSWindow` 关系；对照原生侧 `getNativeWindowHandle` 文档 | 决定悬浮球/覆盖层能否复用「传句柄给原生」的协议（E14/N1） |
| Q2 | `screen.dipToScreenRect` 在 macOS 是抛错、返回原值还是未定义 | 在 macOS 调 `screen.dipToScreenRect(null,{x:0,y:0,width:100,height:100})`，记录返回值/异常 | 主界面显示器列表与所有物理坐标换算（E14） |
| Q3 | `win.setShape` 在 macOS 的行为（无操作/异常）；`setIgnoreMouseEvents(true,{forward:true})` 的平台支持 | macOS 实机：设置 shape 后点击透明区域；查 Electron 文档的平台标记 | 悬浮球与 RPS 控制面板的可点区域（E13/E19） |
| Q4 | Linux Wayland 下透明窗、置顶、`setBounds`/`setPosition`、`getCursorScreenPoint` 的实际可用性 | 在 GNOME/KDE Wayland 与 XWayland 各跑一遍悬浮球+overlay；记录 `--ozone-platform` 差异 | 决定 Linux 是否要求 X11 会话（矩阵中多个 🟡） |
| Q5 | Linux 无 keyring 时 `safeStorage.isEncryptionAvailable()` 与后端类型 | 在无 gnome-keyring/kwallet 的容器里跑 `safeStorage.getSelectedStorageBackend()` | API Key 是否落盘为 `basic_text`（E7） |
| Q6 | macOS/Linux 下 `Tray` 与 `titleBarOverlay` 的可用性（Linux 需 libappindicator；Wayland 标题栏） | 三平台最小样例：托盘创建、菜单、`setTitleBarOverlay` 返回值 | 界面「可直接用」的边界（E11/E12） |
| Q7 | `desktopCapturer` 在 macOS（屏幕录制权限）与 Linux（PipeWire portal）返回什么；任务栏裁剪是否还有意义 | 三平台跑 `getSources({types:['screen']})`，比较 `display_id` 与缩略图尺寸 | 桌面预览与「任务栏贴图」功能（E15） |
| Q8 | sherpa-onnx 2.0.1 的 osx-arm64/osx-x64/linux-x64 原生库是否与 .NET 9 + `net9.0` 目标兼容 | `dotnet publish -r osx-arm64` 与 `-r linux-x64` 各跑一次 `--selftest` | 语音引擎改造的第一道门槛（V4/V6） |
| Q9 | CoreAudio（macOS）与 PipeWire/ALSA（Linux）能否拿到与 NAudio 等价的 16kHz 单声道流与设备名 | 写最小采集器对比采样率/声道/设备名 | 语音设备选择与识别质量（V3/N37） |
| Q10 | Metal（`MTLCopyAllDevices` + `recommendedMaxWorkingSetSize`）与 Vulkan（`VkPhysicalDeviceMemoryProperties`）能否产出与 DXGI 可比的显存数值 | 同一台机器对比三平台报告的显存/内存；对照 `choose_adapter` 的输出 | 硬件检测与本地生图门槛（C2/C3/N26） |
| Q11 | macOS 能否用公开 API 把窗口放到 Finder 桌面图标之下 | 调研 NSWindow level（`kCGDesktopWindowLevel` 等）+ 实测是否被 Finder 覆盖；是否触发 App Store/公证限制 | 决定「桌面层/壁纸/演出」在 macOS 是否彻底 ❌（R4-R7） |
| Q12 | Linux X11 的 `_NET_WM_WINDOW_TYPE_DESKTOP` + override-redirect 能否达到 WorkerW 等价效果（多屏、Z 序、点击穿透） | 在 X11 写最小 EWMH 样例，验证窗口位于图标下方且可交互 | Linux 桌面层是否可行（R4-R7） |
| Q13 | macOS 辅助功能授权下 CGEventTap/CGEventPost 能否复现「独占鼠标 + 紧急退出 + 注入动画」 | 实机 TCC 授权后跑最小注入样例，测拦截与送达确认 | 演出鼠标动作与悬浮球拖动（R17/R18） |
| Q14 | macOS 是否有可用的窗口几何/还原 API（AXUIElement）覆盖 `GetWindowPlacement` 语义 | 用 Accessibility API 枚举/移动/最小化 Finder 与普通窗口 | 演出窗口动作的替代方案（R11/R19/R20） |
| Q15 | 进程树治理的等价物：macOS kqueue/`kill(-pgid)`、Linux pidfd/`PR_SET_PDEATHSIG` 能否覆盖 Chromium 子进程 | 在三平台杀父进程，检查子进程是否全部退出 | 守护/启动器/模型服务治理（R10/L3/N20/N21） |
| Q16 | Lively 的替代路线：自研「桌面窗口 + 视频播放 + 多屏」在 macOS/Linux 的可行性排序 | 先做 spike：X11 desktop-type 窗口播放视频；macOS 尝试 `kCGDesktopWindowLevel` | 壁纸/装扮的整个产品线（E2-R7） |
| Q17 | 各平台可用的本地生图运行时（stable-diffusion.cpp 的 Metal/Vulkan 构建、ComfyUI MPS）是否存在可维护的官方产物 | 查上游 release 矩阵并在 mac/Linux 各跑一次最小出图 | AI 创作在 macOS/Linux 的范围（N26/N27/D5） |
| Q18 | 若未来以 egui/winit 重写 UI：eframe 0.37（glow）在 macOS/Linux 的无边框透明窗、置顶、托盘、IME、字体渲染是否满足产品需求 | 用 `apps/desktop-egui` 在 mac/Linux 跑通，并追加最小透明窗/托盘试验；对照 `Cargo.toml:24` 的 feature 集 | 只影响「UI 技术栈另起炉灶」的路线，不改变本盘点对现状的判定 |

---

## 3. 改造成本分级

> 口径：**小** < 1 周；**中** 1–4 周；**大** 1–3 个月；**极大** > 3 个月或事实上不可行。人日为熟悉该模块的 1 名工程师的粗估，不含跨平台 QA 矩阵与发版审批。

### 3.1 成本表

| 改造项 | 分级 | 粗估 | 依据（仓库证据） | 主要工作 |
| --- | --- | --- | --- | --- |
| 可执行文件名/路径/`windowsHide`/`taskkill→进程组` 抽象 | 小 | 3–5 人日 | `packages/integrations/native.ts:30,58`；`local-model.ts:96-111`；`llama-process.ts:79-88`；`desktop-host-client.ts:228` | 统一 `platform.ts`：二进制名、进程树 kill、环境变量白名单 |
| 网络盘探测（`reg query` → statfs/mounts） | 小 | 1–2 人日 | `apps/desktop/main/index.ts:90-92`；`native/launcher/src/main.rs:99` | 平台实现 + 三平台自测 |
| 图像解码补齐（WIC → ImageIO/libheif） | 小 | 2–4 人日 | `apps/desktop/main/image-decode.ts:44-54` | 平台解码器 + 失败文案 |
| 标题栏/托盘/图标/诊断版本号平台分支 | 小 | 2–4 人日 | `index.ts:541,588-590,371`；`electron-builder.yml:149-153` | 每平台 UI 外壳差异 |
| 工作区保留字规则按平台收放 | 小 | 1 人日 | `packages/agent/workspaces.ts:39-41` | 条件化非法字符表（否则非 Windows 过度拒绝 `con` 等合法名） |
| 字体回退与 CSS 字体族补 macOS | 小 | 1–2 人日 | `apps/desktop-egui/src/theme.rs:614-621`；`renderer/src/media.css:6` | 补 `PingFang.ttc` 等 + 实测 |
| `too-core` 条件编译 + 跨平台构建 | 中 | 1–2 周 | `native/too-core/Cargo.toml:24-30`；`hardware.rs:100-136` | `cfg(windows)` 拆分、CI 构建矩阵 |
| GPU/内存检测后端（Metal/Vulkan/DRM） | 中 | 2–3 周 | `hardware.rs:100-136`；`packages/ai/hardware.ts:10-12` | 新后端 + 与 `choose_adapter` 对接 + 数值校准 |
| 进程治理与恢复守护（Job Object → pgid/pidfd/kqueue） | 中 | 1–2 周 | `native/launcher/src/main.rs:125-166`；`native/desktop-runtime/src/main.rs:271-287` | 三平台子进程树清理 + 崩溃恢复 |
| 语音引擎重定向（`net9.0` + CoreAudio/ALSA + RID） | 中 | 2–3 周 | `TooVoice.csproj:7,25-26`；`Microphone.cs:16-33` | 音频 I/O 抽象 + 设备枚举 + 发布脚本；sherpa 模型不动 |
| 本地推理/语音克隆运行时按平台发布 | 中 | 1–2 周 | `index.ts:496`；`packages/integrations/local-model.ts:49`；`config/runtimes.json:4` | 下载目录、校验、进程管理 |
| CI/发布工作流平台化 | 中 | 1–2 周 | `ci.yml:22,27`；`release.yml:33,404`；`scripts/native.ps1` | matrix、平台脚本、签名/公证 |
| 悬浮球/透明 overlay 平台后端 | 大 | 3–6 周 | `interaction-launcher.ts:94-179`；`index.ts:245-280` | 窗口层级、可点区域、拖动、坐标换算（macOS 需重设计） |
| 音乐模式平台后端 | 大 | 4–8 周 | `native/desktop-runtime/src/music_audio.rs:24-49`；`music-mode.ts:18` | CoreAudio tap/ScreenCaptureKit 或 PipeWire + MPRIS + 与演出同步 |
| AI 创作运行时平台化（ComfyUI/H3） | 大 | 1–2 个月 | `runtime-installer.ts:19`；`comfyui-generation.ts:171-190`；`config/h3-runtime.json:6` | macOS MPS/Linux CUDA 运行时包、体积与首启时间、性能验证 |
| 壁纸引擎替换（Lively → 自研） | 极大 | 2–4 个月 | `packages/integrations/lively.ts:22-225`；`lively-process.ts`；`lively-profile.ts:98-130`；`outfit-player.ts:49-52` | 桌面窗口宿主、多屏布局、播放器、配置/恢复、装扮协议全部重写 |
| 桌面层（`SetParent` → 各平台桌面窗口） | 极大 | macOS 不可行；Linux X11 1–2 个月 | `native/desktop-runtime/src/main.rs:121-167,237-266`；`coordinator.ts:92-110` | macOS 无公开 API（只能改产品语义）；Linux 需 EWMH + 多屏/Z 序/点击穿透验证 |
| 图标探测与图标演出 | 极大 | macOS 不可行；Linux 重写 | `desktop_icons.rs:57-139`；`main.rs:44-54`；`apps/desktop/renderer/src/icon-layer.tsx:77-79`（图标层） | 无 Shell 等价物；需要完全不同的「桌面装饰」实现 |
| 窗口演出（Explorer 窗口 / DWM 表示） | 极大 | macOS 不可行；Linux 重写 | `event_window.rs:23-135`；`window_visual.rs:43-60` | Finder/文件管理器差异大；DWM 实时表示无等价物 |
| 便携包 + 更新器（PE/zip/原生切换） | 大 | 4–8 周 | `packages/update/windows-pe.ts:1-11`；`README.md:42`；`electron-builder.yml:149-153` | macOS `.app` 签名/公证/原子更新；Linux 包格式与自动更新 |

### 3.2 四项重点改造的技术路线

**壁纸引擎（Lively）。** Lively 是独立的 Windows .NET/WPF 应用，TooDesktop 通过 CLI、`WallpaperLayout.json`、命名管道和 WebView2 本地页与其协作（`lively.ts:30-225`、`lively-process.ts:15-53`、`lively-profile.ts:98-130`、`outfit-player.ts:49-52`）。macOS 不存在可嵌入的等价物，唯一路线是**自研壁纸宿主**：每屏一个桌面级窗口 + 视频/网页渲染 + 多屏布局 + 播放状态回执（可复用 `outfit-player.ts` 的 SSE 回执与 `lively-layout.ts` 的布局算法）。Linux 可先支持 X11；Wayland 需要各合成器私有协议，按不可行处理。

**desktop-runtime 的 Win32 桌面层级。** 核心是 `WorkerW/Progman` 宿主 + `SetParent` + 非置顶子窗口（`main.rs:84-167`）。macOS 没有公开 API 能把第三方窗口放到 Finder 图标之下（见 Q11），因此「桌面层」在 macOS 上不是移植而是**产品语义变更**（改为桌面级浮动层/全屏层）。Linux X11 存在 `_NET_WM_WINDOW_TYPE_DESKTOP` 等 EWMH 机制，需要新后端并以 R4-R7 的验收口径（父窗口关系、Z 序、点击穿透、多屏）做 spike。

**.NET 语音引擎。** 引擎主体（sherpa-onnx 的 VAD/KWS/ASR/TTS）是跨平台的（`TooVoice.csproj:24`、`Program.cs:4`），Windows 专属的是 `net9.0-windows` 与 NAudio 音频 I/O（`TooVoice.csproj:7,25-26`、`Microphone.cs:16-33`）。两条路线：
1. **低成本**：改 `net9.0` + 每平台音频抽象（macOS CoreAudio、Linux ALSA/PulseAudio），保留 C#/sherpa；
2. **长期**：用 Rust（cpal + sherpa-onnx-rs）重写引擎，消除 .NET 运行时依赖（与 Lively 解耦后，`resources/dotnet` 也可移除）。
两种路线都必须先做 Q8 的发布 spike。

**DXGI → 各平台 GPU 枚举。** `choose_adapter` 的规则（独显优先、核显回退共享显存、软件适配器排除）是纯函数（`hardware.rs:30-61`），可原样复用。需要替换的只有「枚举」和「显存/内存」两处：
- macOS：`MTLCopyAllDevices` + `recommendedMaxWorkingSetSize`（注意统一内存架构下「显存」语义不同，需在 UI 文案上区分 `dedicated`）；
- Linux：Vulkan `vkEnumeratePhysicalDevices` + `VkPhysicalDeviceMemoryProperties`（`DEVICE_LOCAL` 堆），或 DRM/sysfs 兜底；
- 内存：macOS `sysctl hw.memsize`，Linux `/proc/meminfo`。也可评估 `sysinfo` 等跨平台 crate，但需确认显存字段的可用性。

### 3.3 建议顺序（按「先解耦、再分平台」）

1. **抽象层**（小）：`platform.ts`（二进制名/进程树/环境变量/路径）、资源目录按平台、CI matrix 骨架。
2. **可编译**（中）：`too-core` 条件编译 + too-core 跨平台构建；Electron 主进程去掉 Windows 专属调用（E5/E14/E15/E16 先做平台分支）。
3. **可运行**（中）：界面/下载/模型/对话/助手侧车在 macOS/Linux 跑通（不需要桌面层）。
4. **平台后端**（大）：语音、音乐、悬浮球、GPU 检测。
5. **桌面级能力**（极大）：先 Linux X11 的壁纸/覆盖层 spike，再决定 macOS 是否降级为「普通置顶层」。

---

## 4. 结论

### 4.1 可跨平台复用的最大份额

按源码行数粗估（不含 `apps/desktop-egui` 原型 3,956 行、`tests/`、`scripts/` 2,742 行）：

| 层 | 行数 | 其中平台绑定/需替换 | 说明 |
| --- | --- | --- | --- |
| Node/TS 业务与界面 | 24,859（`packages` 12,773 + `renderer` 7,300 + `main` 4,771 + `preload` 15） | 约 3.0k（桌面层编排 ~1.1k + 平台集成 ~1.9k） | React 界面、状态机、演出时间线、素材/生成编排、角色/对话、助手侧车均平台无关 |
| Rust 原生 | 4,660（desktop-runtime 1,648 + too-core 2,457 + launcher 555） | 约 2.5k（runtime 1,648 + launcher 555 + too-core `hardware.rs` 345） | too-core 其余 ~2.1k（下载/解压/导入/原子写）可直译；`choose_adapter` 可复用 |
| C# 语音 | 821 | 821（需重定向，但 sherpa 部分可复用） | 主要是音频 I/O 与 TFM；模型/推理逻辑跨平台 |
| **合计** | **30,340** | **约 6.3k（约 21%）** | **约 79% 的源码可在不改变产品语义的前提下复用** |

**最大可复用块**（按价值排序）：
1. **界面与业务状态机**：`apps/desktop/renderer/*`（React 19 + CSS）、`packages/core/*`（Store/SQLite、DesktopPlayback、MusicMode 编排、角色/衣橱、诊断）。
2. **演出与编辑器**：`packages/events/*`（时间线、坐标、力场、鼠标编辑、窗口预览、作品包）——除「执行端」外全是纯计算。
3. **模型/下载/生成编排**：`packages/ai/*`、`packages/generation/*`、`native/too-core`（除硬件检测）。
4. **助手侧车**：`packages/agent/*` + Pi 运行时（Node 已随包分发）。
5. **桌面层协议**：`desktop-host-*`、`coordinator` 的会话/恢复状态机、`NativeClient` 的 NDJSON 协议（传输层换 Unix socket 即可）。

### 4.2 必须按平台实现的部分

- **窗口/桌面集成**：桌面挂载、悬浮球定位与拖动、overlay 层级、窗口动作、图标动画执行端（`native/desktop-runtime` 整体 + `interaction-launcher`/`desktop-loading` 的宿主侧）。
- **音频采集与系统媒体信息**：语音引擎麦克风、音乐模式 loopback/Now Playing/MPRIS（`music_audio.rs`、`Microphone.cs`）。
- **GPU/内存检测**：DXGI/Metal/Vulkan 后端与显存语义（`hardware.rs`）。
- **进程与权限**：沙箱退化、进程树治理、守护/恢复、网络盘判定（`index.ts:90-96`、`launcher`、`taskkill` 系列）。
- **图像解码兜底、设备命名、打包/签名/更新器**（`image-decode.ts`、`audio-devices.ts`、`windows-pe.ts`、`electron-builder.yml`）。

### 4.3 只能在 Windows 存在的部分

1. **Lively 壁纸/装扮体系**：`Lively.exe`、`.NET WindowsDesktop`、`WallpaperLayout.json`、WebView2 本地页（E2/E3、N4-N12）。
2. **Windows 桌面层级**：`WorkerW/Progman` + `SetParent`（R4-R7），以及其上的**桌面加载层、演出 overlay、游戏浮层、音乐模式桌面层**（`coordinator.ts:92-110`）。
3. **桌面图标枚举/取图/动画**：`desktop_icons.rs`（R1/R2），直接决定「图标掉落/力场」等演出。
4. **Explorer 窗口演出与 DWM 实时表示**：`event_window.rs`、`window_visual.rs`（R19-R21）。
5. **旧版 Python 语音**（`voice.ts:34` 已硬性拒绝非 Windows）与 **Windows ARM64 打包链**（`package-arm64.mjs`、`prepare-llama-arm64.mjs`）。

### 4.4 「全平台」现实可达的范围

- **可承诺的跨平台基线（macOS + Linux X11）**：主界面、下载/模型管理、对话与本地推理（Ollama/llama.cpp 平台构建）、助手侧车、角色/衣橱/编辑器（编辑与预览）、简单悬浮球（普通置顶窗）、语音（若完成平台音频后端）、音乐模式的**可视化层**（音频采集换后端后）。
- **需要额外平台后端才可达**：GPU 检测（中）、语音（中）、音乐的音频/媒体信息（大）、AI 创作（大，macOS 需 MPS 运行时且性能未验证）。
- **只能在 Windows 保留**：壁纸/装扮的「桌面」语义、桌面层覆盖、图标演出、窗口演出、游戏浮层（按现状设计）。macOS 若要做「壁纸」只能降级为**全屏/桌面级浮动层**（不进入图标之下），这是产品决策而非移植。
- **Linux 的硬分叉**：X11 可争取「壁纸/覆盖层」；Wayland 下窗口定位、置顶、抓屏、`getCursorScreenPoint`、`dipToScreenPoint` 均受限（Q4），应按「仅 X11 支持」写进支持矩阵。
- **egui 路线**：当前 `apps/desktop-egui` 是空壳 + 像素验收工具（`apps/desktop-egui/README.md:13,102-106`），不能作为「天然跨平台」的证据；若未来以 egui/winit 重写 UI，需要重新评估透明窗、托盘、IME、字体、截图验收（winit 在 macOS/Linux 的能力缺口与本清单不同，属另一个工程）。

### 4.5 风险与前置 spike（建议在排期前完成）

1. **macOS 桌面层级**（Q11）：决定「桌面级产品线」是否在 macOS 彻底不可行。
2. **Linux X11 桌面窗口**（Q12）：决定 Linux 是否能保住壁纸/覆盖层。
3. **Electron 平台 API 缺口**（Q1/Q2/Q3）：决定现有「传 HWND + 物理坐标」协议能否原样复用。
4. **语音引擎跨平台发布**（Q8/Q9）：决定是「中」还是「大」。
5. **GPU 显存语义**（Q10）：决定本地生图门槛与硬件检测文案是否可信。
6. **Lively 替代**（Q16）：决定壁纸/装扮是「重写」还是「砍掉」。
