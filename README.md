# TooDesktop（Rust 重构分支）

[![CI](https://github.com/kxgx/TooDesktop/actions/workflows/ci.yml/badge.svg)](https://github.com/kxgx/TooDesktop/actions/workflows/ci.yml)
[![Release](https://github.com/kxgx/TooDesktop/actions/workflows/release.yml/badge.svg)](https://github.com/kxgx/TooDesktop/actions/workflows/release.yml)
[![Release (egui)](https://github.com/kxgx/TooDesktop/actions/workflows/release-egui.yml/badge.svg)](https://github.com/kxgx/TooDesktop/actions/workflows/release-egui.yml)

> **本仓库是 [tootxxg-crypto/TooDesktop](https://github.com/tootxxg-crypto/TooDesktop) 的 Rust 重构分支。**
> 上游是 Electron（TypeScript）实现；本分支用 **Rust 重写了界面与逻辑**（egui + Skia GPU + ffmpeg），两条线并行维护、互不替代。
> **上游没有 CI 自动发版**（由维护者手工打包发布）；本仓库的 CI 与发布流水线是分叉后追加的：Rust 新栈用标签 `next-vX.Y.Z`，另保留一条 Electron 旧栈的 `vX.Y.Z` 流水线做对照。
> 界面按上游 Windows 版逐像素复刻；数据与协议与上游完全兼容（同一个 SQLite、同一套 JSON/作品包/角色包，可双向互读）。

TooDesktop 是一款 Windows 桌面应用：动态壁纸、会动的桌面角色、聊天陪伴，以及在本机运行的 AI 创作。它原本是为数字少女「图零零」做的桌面。

## 功能

- **桌面**：普通壁纸（图片 / 视频轮播）和「图零零桌面」（按装扮轮播日常视频、互动演出、音乐模式、石头剪刀布）。
- **衣橱**：每套装扮有自己的日常视频、互动演出和打碟视频；可以用自己的图片新建装扮，给装扮添加自己的视频。
- **演出编辑器**：多段视频的时间线，配合窗口移动 / 缩放、桌面图标物理效果、鼠标动作，做成一段在真实桌面上播放的演出。
- **聊天陪伴**：主窗口里的视频聊天页和桌面上的悬浮球，长期记忆和人设（语音、声音克隆等见下方「当前完成度」）。
- **角色**：内置角色图零零，也可以创建自己的角色（人设、立绘、三视图、声音），导入导出 `.toochar` 角色包。
- **AI 创作**：节点画布，用本地的 MiniMax H3 生成视频；创建角色和换装时用本地生图（Qwen-Image + stable-diffusion.cpp）。
- **运行方式**：「本地」（在本机运行开源模型，不联网、不花钱）或「自定义在线」（填自己的 OpenAI 兼容服务的 API Key）。

## 当前完成度（Rust 分支）

界面与逻辑已按上游迁移，但**部分能力尚未在 Rust 分支接入**，使用前请留意：

| 能力 | Rust 分支现状 |
| --- | --- |
| 12 个界面 | ✅ 已完成（逐像素复刻上游 Windows 版；Win11 基线，Win10 字标回退差异见许可小节） |
| 数据/作品包/角色包/记忆/聊天记录 | ✅ 已完成（与上游双向互读） |
| 本机模型下载/校验/导入、硬件检测 | ✅ 已完成（too-core；含断点续传、暂停/继续、失败重试、完成后导入） |
| 视频播放/探测/缩略图（含透明通道） | ✅ 已完成（随包 ffmpeg） |
| 桌面运行器协议、播放状态机、演出覆盖层 | ✅ 逻辑已移植；界面级交互仍在接线 |
| **系统托盘** | ✅ Windows 通知区域（图标与上游同源；菜单「打开/结束演出/退出」；托盘不可用的环境自动降级为关闭即退出） |
| **窗口生命周期** | ✅ 单实例、关闭到托盘、窗口位置/大小记忆与多屏回退 |
| **语音**（唤醒词 / 识别 / 合成 / 克隆） | 🚧 **语音引擎已随包**（self-contained，免装 .NET）；「设置 → 运行方式 → 语音与设备」面板已接入；仍**需在「设置 → 模型」下载语音模型**；无模型时显示降级文案，正向音频链路未实测 |
| 桌面悬浮球 | ✅ 独立分层窗口（56×56、拖动/位置记忆/点击唤回主窗口/右键菜单/托盘联动；离屏像素 0 差异） |
| **助手执行电脑操作** | 🚧 **原版 Pi 助手宿主与 Node 运行时已随包**；侧车/工具分发/权限门限/聊天流式已接入；**在线模型桥已实现**（设置 →「从原版导入对话配置」：显式同意后 DPAPI 只读导入，Store 仅存密文；OpenAI 兼容/Ollama 流式）；未导入配置时显示上游降级文案；语音密钥导入已保存但在线 ASR/TTS 未接 |
| 屏幕按钮的真实交互 | 🚧 设置页（下载/导入/检测）、壁纸库（应用/停止/导入）、衣橱（选装/设为桌面/添加视频）、聊天发送、任务中心（真实任务/取消/重试/查看结果）已接真实逻辑；其余屏继续。壁纸缩略图仍为参考帧、多显示器仅主屏、内置装扮默认无日常；失败回滚只恢复状态，不自动恢复旧壁纸 |

## 两条实现怎么选

| | 上游（Electron 版） | 本分支（Rust 版） |
| --- | --- | --- |
| 界面 | React + 自定义 CSS | **egui + Skia GPU**，逐像素复刻上游界面 |
| 逻辑 | TypeScript（Node） | **Rust**：Store/素材/媒体/演出/编辑/生成/角色/记忆/聊天/助手/本机 API/诊断 |
| 媒体 | Chromium `<video>` | **ffmpeg**（H.264 / HEVC / VP9 / VP8 / ProRes 4444，含透明通道） |
| 进程模型 | 多进程 Chromium | 原生主进程 + 按需子进程（ffmpeg / 桌面运行器 / 助手侧车），无 Chromium、无沙箱限制；**可直接从网络共享盘运行** |
| 资源占用 | 多进程、数百 MB | 空闲约 **123 MiB**（WorkingSet，1600×1000 窗口，Windows 11；Private 约 124 MiB；不作为硬性指标） |
| 数据 | — | 与上游共用同一套数据文件，**双向互读** |

## 和完整版的区别

| | 完整版 | 开源版 |
| --- | --- | --- |
| 运行方式 | 本地 / 零零云 / 自定义在线 | 本地 / 自定义在线 |
| 账号、充值、云端生图生视频 | 有（零零云） | 没有 |
| 自动更新 | 有 | 没有 |
| 图零零的形象、视频、声音 | 随包附带 | 不附带 |
| 其余功能 | | 相同（Rust 分支的未接入项见上一节「当前完成度」） |

## 关于图零零的素材

图零零的形象（装扮图片、应用图标原画）、视频（日常、互动演出、打碟、猜拳、聊天视频）和声音**不开源，也不在本仓库里**。仓库只保留它们的目录文件（装扮名称、视频清单、哈希、编排），这样代码可以原样运行。

没有素材时软件照常运行：

- 应用图标是一个中性的占位图标（`resources/branding`）。
- 衣橱里的内置装扮显示占位人形；可以在「本套内容 → 添加视频」里给任何装扮放自己的视频并「设为桌面」，或点「添加」用图片新建装扮。
- 内置演出、打碟和猜拳没有视频：「设置 → 关于与诊断」显示「内置演出 · 未安装」，猜拳会提示没有视频；演出可用演出编辑器自己做。
- 聊天页没有聊天视频时显示角色立绘或头像（语音引擎已随包，语音模型需在设置中下载，见「当前完成度」）。

若你有授权的图零零素材包，按各目录 README 说明的位置放入即可（`resources/builtin-events`、`resources/rps-game`、`resources/tuling-chat`、`resources/characters/outfits`、`resources/voice/reference.wav`）。

## 系统要求

- Windows 10 22H2 或 Windows 11，x64。（代码保留 Windows ARM64 构建能力；上游未在 ARM64 真机验证，本分支已交叉构建通过、真机待验证。）
- **本分支（Rust 版）**：Rust stable（`rustup`）+ Visual Studio 2022 的 C++ 桌面开发工具集；运行需要系统自带的 Segoe UI 字体（Win11 完整字标；Win10 缺少 Segoe UI Variable，会回退开源字体，字标像素与参考图有差异——验收口径见下）。
- **上游（Electron 版）**：Node.js 24（`>=24.15.0 <25`）、pnpm 11、Git。
- 本地模型：建议 8 GB 以上显存的显卡（Vulkan）。对话模型按显存自动选 4B / 9B / 35B；本地生图和 H3 视频生成需要更大显存。没有合适显卡时用「自定义在线」。

## 快速开始

### 直接运行（推荐）

从 [Releases](https://github.com/kxgx/TooDesktop/releases) 下载 `next-v*` 标签下的产物，任选其一：

- **安装器**：`TooDesktop-Setup-*-x64.exe` —— 双击按向导安装，可选择安装路径、创建快捷方式、写入卸载项；静默安装为 `TooDesktop-Setup-*.exe /S /D=<安装目录>`。安装器未签名，SmartScreen 可能提示。
- **便携包**：`TooDesktop-Portable-*-x64.zip` —— 解压到任意目录（本地磁盘或网络共享盘均可），双击 `TooDesktop.exe`。

两种方式都需要系统已安装 **Microsoft Visual C++ 2015-2022 Redistributable (x64)**（`VCRUNTIME140.dll` / `MSVCP140.dll`）；多数系统已自带，缺失时程序无法启动。首次保存设置或下载模型时会在程序目录生成 `data/` 文件夹；卸载/删除程序默认保留该目录。

### 从源码构建（Rust 版）

```powershell
cd apps/desktop-egui
cargo build --release
# 产物：apps/desktop-egui/target/release/too-desktop-egui.exe
```

测试与验收：

```powershell
cargo test                      # 单元 + 集成（默认集）
cargo test -- --include-ignored # 真实链路：SMB/原生运行器缺环境会自动跳过；ffmpeg 用例需要 ffmpeg/ffprobe（缺失会失败）
```

像素验收：`too-desktop-egui.exe --skia-screen <输出.png> --screen <屏名>` 渲染屏幕，再用 `pxdiff` 与基线图比较（基线图属开发期资料，不随仓库分发）。

组装便携包：

```powershell
node scripts/package-egui.mjs   # 需要 ffmpeg/ffprobe，可用 TOO_FFMPEG_DIR 指定目录
```

### 从源码构建（上游 Electron 版，对照）

```powershell
corepack enable            # 或 npm install -g pnpm@11
pnpm install
pnpm build
pnpm dev                   # 开发模式启动
```

国内网络可先设镜像：

```powershell
$env:npm_config_registry = 'https://registry.npmmirror.com/'
$env:ELECTRON_MIRROR = 'https://npmmirror.com/mirrors/electron/'
pnpm install
```

检查与测试：`pnpm typecheck`、`pnpm test`、`pnpm ui:check`。部分单测会启动真实 Pi 助手进程（需先 `pnpm build` 并准备 `.runtime/node`）。`scripts/dev.cmd <命令>` 是同一套命令的包装。

## 运行组件

**Rust 版**的运行时组件（便携包已内置；另需系统的 VC++ 运行库，见上）：

| 组件 | 来源 | 用于 |
| --- | --- | --- |
| too-core（Rust） | `native/too-core` 构建（打包时放入 `resources/too-core`） | 下载、校验、解压、模型导入、硬件检测 |
| 桌面原生运行器（Rust） | `native/desktop-runtime` 构建（`native/too-desktop-runtime.exe`） | 桌面图标、窗口、鼠标、桌面层窗口 |
| ffmpeg / ffprobe | 随包 `resources/ffmpeg` | 视频播放/探测/缩略图（含透明通道） |

**上游 Electron 版**还需要以下组件（放在 `.runtime/`、`.tools/`，不进仓库）：

| 组件 | 准备方法 | 用于 |
| --- | --- | --- |
| Lively Wallpaper + .NET 9 | `scripts\download-runtime.ps1 lively` + 安装包解出到 `.runtime\lively` | 壁纸和桌面视频播放 |
| 桌面原生运行器（Rust） | `scripts\download-runtime.ps1 rustup`、`scripts\setup-native.ps1`、`pnpm native:build` | 桌面图标、窗口、鼠标、桌面层窗口 |
| too-core（Rust） | `pnpm native:build`（或 `native\too-core` 下 `cargo build --release`） | 下载、校验、解压、模型导入、硬件检测 |
| 本地语音引擎（.NET） | 装 .NET 9 SDK 后 `pnpm voice:build` | 唤醒词、语音识别、语音合成 |
| 语音小模型 | 见 `resources/voice/bundled-models/README.md` | 语音检测、唤醒词、记忆检索 |
| llama.cpp | 官方 release `b12318`（win-vulkan-x64）解压到 `.runtime\llama` | 本地对话、本地语音合成 |
| stable-diffusion.cpp | `node scripts/prepare-sdcpp.mjs` | 本地生图 |
| Node（助手进程） | `pnpm agent:prepare` | 悬浮球和聊天背后的 Pi 进程 |
| MiniMax H3（可选） | 应用内「设置 → 模型」，或 `pnpm h3:runtime:install`、`pnpm h3:model:install` | AI 创作的本地视频生成 |

## 本地模型怎么下

在应用里打开「设置 → 模型」，点「开始下载」：程序按显卡显存挑合适的一档，下载到数据目录的 `models` 文件夹，并逐个校验大小和 SHA-256。清单在 `config/local-models.json`，文件来自 ModelScope 和 sherpa-onnx 的官方 GitHub release：

| 用途 | 文件 | 大小 |
| --- | --- | --- |
| 对话 | Qwen3.5-4B / Qwen3.5-9B / Qwen3.6-35B-A3B（Q4_K_M GGUF，三选一） | 2.6 / 5.3 / 20.6 GB |
| 语音识别 | sherpa-onnx FunASR Nano | 1.2 GB |
| 语音合成（声音克隆） | Qwen3-TTS-12Hz-1.7B-Base Q8_0 + mmproj | 2.1 GB |
| 备用语音合成 | MeloTTS（sherpa-onnx） | 0.2 GB |
| 本地生图 | Qwen-Image-2.1 Turbo GGUF + Qwen3-VL-8B + VAE（按显存选一档） | 约 10–17 GB |

也可以自己下载这些文件，在「设置 → 模型」里点「导入」选中。首次启动的配置向导里选「本地」也会带到这一页。

注意：本地生图模型 Qwen-Image-2.1 使用 Qwen Research License，**只能个人非商业使用**。

## 自定义在线怎么配

> 本节描述的是产品完整能力；**Rust 分支目前只能配对话服务**，语音识别/合成（以及 API Key 的系统级加密）仍由上游 Electron 版提供。

「设置 → 运行方式 → 自定义在线」：

1. 选服务商：硅基流动（国内可用）或 OpenAI。
2. 粘贴 API Key，点「一键配好并测试」（上游版会同时配置对话、语音识别和语音合成并逐项测试）。

用其他服务时展开「高级：分别设置对话、语音识别与语音合成」：

- **对话**：「添加在线模型」，填 OpenAI 兼容接口地址（必须 HTTPS，例如 `https://api.example.com/v1`）、模型名和 API Key。
- **语音识别**（上游版）：OpenAI 兼容的 `/audio/transcriptions` 接口。
- **语音合成**（上游版）：OpenAI 兼容的 `/audio/speech` 接口，需返回 WAV。

API Key 在上游 Electron 版里用 Windows 系统密钥加密保存（Electron `safeStorage`/DPAPI）；**Rust 分支目前只做本机 API 的令牌文件权限收窄（DACL），尚未接入 DPAPI 加密**。本地模式只能聊天；要让角色帮你操作电脑（开游戏、换壁纸、处理文件），需用自定义在线并在「TA 能做多少事」里放开权限。

## 打包免安装版

**Rust 版**：

```powershell
node scripts/package-egui.mjs
# 产出 dist-egui/TooDesktop-Portable-<版本>-x64.zip
```

包内包含 `TooDesktop.exe`、`resources/too-core`、`native/too-desktop-runtime.exe`、`resources/ffmpeg`、`docs/theme.json`、使用说明、`LICENSE`、`THIRD_PARTY.md` 与 `licenses/`（全部第三方许可文本）。用户解压后双击运行，数据放在程序旁的 `data` 文件夹。

**上游 Electron 版**：`pnpm package:portable`（依次构建原生运行器、语音引擎、助手进程和界面，检查运行组件后由 electron-builder 输出 `release\TooDesktop-Portable-<版本>-x64.zip`）。

## 目录结构

```
apps/desktop-egui           Rust 新界面（egui + Skia GPU，逐像素复刻；本分支主线）
apps/desktop/main           Electron 主进程（上游实现，保留对照）
apps/desktop/preload        渲染进程可调用的唯一接口（上游）
apps/desktop/renderer       React 界面（上游）
packages/contracts          进程之间的数据格式（zod 校验）
packages/core               桌面、衣橱、角色、聊天、记忆等核心逻辑
packages/events             演出：编辑、物理、播放
packages/ai                 本地 / 在线模型、语音、本地生图
packages/agent              Pi 助手进程
packages/generation         AI 创作画布和 H3 生成
packages/integrations       Lively 等外部程序的接入
native/too-core             Rust 底层核心：下载/校验/解压/模型导入/硬件检测
native/desktop-runtime      Rust 桌面原生运行器（图标/窗口/鼠标/桌面层）
native/launcher             Rust 启动器（旧栈网络盘兼容，可选）
native/voice-engine         .NET 本地语音引擎（上游）
resources                   图标、目录文件、许可、语音小模型
config                      运行组件、模型、生成模板的固定清单
docs                        设计、接口与验收文档（从 docs/README.md 开始）
scripts                     构建、打包、发布脚本
.github/workflows           本分支追加的 CI 与发布流水线（Electron 旧栈 vX.Y.Z / Rust 新栈 next-vX.Y.Z）
```

## 发版

- 本分支（Rust 新栈）：打 `next-vX.Y.Z` 标签（版本需与 `package.json`、`apps/desktop-egui/Cargo.toml` 一致）→ `Release (egui)` 自动质量检查、构建三组件、组装便携包、校验并发布。
- 本分支（Electron 旧栈对照）：打 `vX.Y.Z` 标签 → `Release` 流水线；这条流水线是分叉后为对照/兼容保留的，可按需使用。
- **上游没有 CI 发版**：上游由维护者手工打包发布，本仓库不改变上游这一做法。

## 许可

- 本仓库代码：**MIT**（见 [LICENSE](LICENSE)，与上游一致）。
- 第三方组件、字体、随包程序：见 [THIRD_PARTY.md](THIRD_PARTY.md)；便携包内附 `licenses/` 全部许可全文。
  要点：
  - **当前分支 tip 与发行物不含微软系统字体**（Segoe UI 系列）：渲染时读取用户系统字体，缺失回退开源字体。历史提交里仍含这些字体文件的 blob（处理方法见 THIRD_PARTY.md 末尾说明）。
  - Win10 22H2 没有 Segoe UI Variable，回退态的字标像素与参考图有差异：像素门按窗口路径（±2）验收，`--skia-screen` 容差 0 下 show-editor 约 0.5338%，略超 Windows 11 的 0.52% 基线（其余 11 屏仍在基线内）。
  - 便携包随附的 ffmpeg 为 GPL 构建，遵循其许可；源码获取方式见 THIRD_PARTY.md（GPLv3 §6 的书面要约/同源获取说明）。
  - 随附中文字体子集来自 Noto Sans SC（SIL OFL-1.1）。
- 「图零零」的名称、形象、视频和声音不在 MIT 许可范围内。















