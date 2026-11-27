# 图零零桌面 TooDesktop（开源版）

[![CI](https://github.com/kxgx/TooDesktop/actions/workflows/ci.yml/badge.svg)](https://github.com/kxgx/TooDesktop/actions/workflows/ci.yml)
[![Release](https://github.com/kxgx/TooDesktop/actions/workflows/release.yml/badge.svg)](https://github.com/kxgx/TooDesktop/actions/workflows/release.yml)

TooDesktop 是一款 Windows 桌面应用：动态壁纸、会动的桌面角色、聊天陪伴，以及在本机运行的 AI 创作。它原本是为数字少女「图零零」做的桌面，这个仓库是它的开源版本。

- **桌面**：普通壁纸（图片 / 视频轮播）和「图零零桌面」（按装扮轮播日常视频、互动演出、音乐模式、石头剪刀布）。
- **衣橱**：每套装扮有自己的日常视频、互动演出和打碟视频；可以用自己的图片新建装扮，给装扮添加自己的视频。
- **演出编辑器**：多段视频的时间线，配合窗口移动 / 缩放、桌面图标物理效果、鼠标动作，做成一段在真实桌面上播放的演出。
- **聊天陪伴**：主窗口里的视频聊天页和桌面上的悬浮球，支持文字和语音（唤醒词、本地语音识别和合成、声音克隆）、长期记忆和人设。
- **角色**：内置角色图零零，也可以创建自己的角色（人设、立绘、三视图、声音），导入导出 `.toochar` 角色包。
- **AI 创作**：节点画布，用本地的 MiniMax H3 生成视频；创建角色和换装时用本地生图（Qwen-Image + stable-diffusion.cpp）。
- **运行方式**：「本地」（在本机运行开源模型，不联网、不花钱）或「自定义在线」（填自己的 OpenAI 兼容服务的 API Key）。

## 和完整版的区别

| | 完整版 | 开源版 |
| --- | --- | --- |
| 运行方式 | 本地 / 零零云 / 自定义在线 | 本地 / 自定义在线 |
| 账号、充值、云端生图生视频 | 有（零零云） | 没有 |
| 自动更新 | 有 | 没有（代码已整块去掉） |
| 图零零的形象、视频、声音 | 随包附带 | 不附带 |
| 其余功能 | | 相同 |

## 关于图零零的素材

图零零的形象（装扮图片、应用图标原画）、视频（日常、互动演出、打碟、猜拳、聊天视频）和声音**不开源，也不在本仓库里**。仓库只保留了它们的目录文件（装扮名称、视频清单、哈希、编排），这样代码可以原样运行。

没有素材时软件照常运行：

- 应用图标换成了一个中性的占位图标（`resources/branding`，可用 `pnpm brand:icons` 重新生成）。
- 衣橱里的内置装扮显示一个占位人形；它们没有自带视频。可以在「本套内容 → 添加视频」里给任何一套装扮放自己的视频，然后「设为桌面」。也可以在衣橱点「添加」，用自己的图片新建装扮。
- 内置演出、打碟和猜拳没有视频：「设置 → 关于与诊断」显示「内置演出 · 未安装」，点猜拳会提示没有猜拳视频。演出可以用演出编辑器自己做。
- 聊天页没有图零零的聊天视频时显示角色的立绘或头像；图零零的声音用本地语音合成的默认音色。
- 想要完全自定义，直接创建自己的角色，并把它设为当前角色。

如果你有授权的图零零素材包，把文件按各目录 README 说明的位置放进去即可（`resources/builtin-events`、`resources/rps-game`、`resources/tuling-chat`、`resources/characters/outfits`、`resources/voice/reference.wav`）。

## 系统要求

- Windows 10 22H2 或 Windows 11，x64。（代码里保留了 Windows ARM64 的打包脚本，开源版没有在 ARM64 上验证。）
- 开发：Node.js 24（`>=24.15.0 <25`）、pnpm 11、Git。
- 本地模型：建议有 8 GB 以上显存的显卡（Vulkan）。对话模型按显存自动选 4B / 9B / 35B；本地生图和 H3 视频生成需要更大的显存。没有合适显卡时用「自定义在线」。

## 快速开始

```powershell
git clone <你的仓库地址> TooDesktop
cd TooDesktop
corepack enable            # 或者：npm install -g pnpm@11
pnpm install
pnpm build
pnpm dev                   # 开发模式启动
```

国内网络可以先设置镜像再安装：

```powershell
$env:npm_config_registry = 'https://registry.npmmirror.com/'
$env:ELECTRON_MIRROR = 'https://npmmirror.com/mirrors/electron/'
pnpm install
```

检查和测试：

```powershell
pnpm typecheck
pnpm test                  # 全部单测；电脑较慢时可用 pnpm test -- --maxWorkers=2
pnpm ui:check              # 界面样式规则（build 时也会跑）
```

部分单测会启动真实的 Pi 助手进程，需要先 `pnpm build` 并准备好 `.runtime/node`（见下一节的 `pnpm agent:prepare`）。依赖图零零素材的几项检查在没有素材时自动跳过。

`scripts/dev.cmd <命令>` 是同一套命令的包装：它会找到本机的 Node / pnpm 并沿用系统代理，例如 `.\scripts\dev.cmd build`。

## 运行组件

只跑界面、改代码时上面的步骤就够了。要让壁纸、语音、本地模型真正工作，还需要下面这些组件。它们都放在 `.runtime/`、`.tools/` 里（已在 `.gitignore` 中），不进仓库。

| 组件 | 准备方法 | 用于 |
| --- | --- | --- |
| Lively Wallpaper + .NET 9 | `scripts\download-runtime.ps1 lively`、`dotnet`、`dotnet-desktop`（下载官方文件并按 `config/runtimes.json` 校验）；把 Lively 安装包解出到 `.runtime\lively`（`Lively.exe` 在这个目录下） | 壁纸和桌面视频播放 |
| 桌面原生运行器（Rust） | `scripts\download-runtime.ps1 rustup`，`scripts\setup-native.ps1`，然后 `pnpm native:build` | 桌面图标、窗口、鼠标、桌面层窗口 |
| too-core 底层核心（Rust） | 随 `pnpm native:build` 一同构建（`native\too-core`，也可在该目录下 `cargo build --release`） | 下载、校验、解压、模型导入、硬件检测 |
| 本地语音引擎（.NET） | 装 .NET 9 SDK 后 `pnpm voice:build`（找不到 `dotnet` 时设置环境变量 `DOTNET`） | 唤醒词、语音识别、语音合成 |
| 语音小模型 | 见 `resources/voice/bundled-models/README.md`（记忆检索的 embedding 模型为可选增强，缺失时该功能降级） | 语音检测、唤醒词、记忆检索 |
| llama.cpp | 下载 llama.cpp 官方 release `b12318` 的 `llama-b12318-bin-win-vulkan-x64.zip`，解压到 `.runtime\llama`（`llama-server.exe` 在这个目录下） | 本地对话、本地语音合成 |
| stable-diffusion.cpp | `node scripts/prepare-sdcpp.mjs` | 本地生图 |
| Node（助手进程） | `pnpm agent:prepare` | 悬浮球和聊天背后的 Pi 进程 |
| MiniMax H3（可选） | 应用里「设置 → 模型」，或 `pnpm h3:runtime:install`、`pnpm h3:model:install` | AI 创作的本地视频生成 |

## 本地模型怎么下

在应用里打开「设置 → 模型」，点「开始下载」。程序会按显卡显存挑合适的一档，下载到数据目录的 `models` 文件夹，并逐个校验大小和 SHA-256。清单在 `config/local-models.json`，文件来自 ModelScope 和 sherpa-onnx 的官方 GitHub release：

| 用途 | 文件 | 大小 |
| --- | --- | --- |
| 对话 | Qwen3.5-4B / Qwen3.5-9B / Qwen3.6-35B-A3B（Q4_K_M GGUF，三选一） | 2.6 / 5.3 / 20.6 GB |
| 语音识别 | sherpa-onnx FunASR Nano | 1.2 GB |
| 语音合成（声音克隆） | Qwen3-TTS-12Hz-1.7B-Base Q8_0 + mmproj | 2.1 GB |
| 备用语音合成 | MeloTTS（sherpa-onnx） | 0.2 GB |
| 本地生图 | Qwen-Image-2.1 Turbo GGUF + Qwen3-VL-8B + VAE（按显存选一档） | 约 10–17 GB |

也可以自己下载这些文件，在「设置 → 模型」里点「导入」选中它们。首次启动的配置向导里选「本地」也会带你到这一页。

注意：本地生图模型 Qwen-Image-2.1 使用 Qwen Research License，**只能个人非商业使用**。

## 自定义在线怎么配

「设置 → 运行方式 → 自定义在线」：

1. 选服务商：硅基流动（国内可用）或 OpenAI。
2. 粘贴 API Key，点「一键配好并测试」。程序会同时配置对话、语音识别和语音合成，并逐项测试。

用其他服务时展开「高级：分别设置对话、语音识别与语音合成」：

- **对话**：「添加在线模型」，填 OpenAI 兼容接口的地址（必须是 HTTPS，例如 `https://api.example.com/v1`）、模型名和 API Key。
- **语音识别**：OpenAI 兼容的 `/audio/transcriptions` 接口。
- **语音合成**：OpenAI 兼容的 `/audio/speech` 接口，要能返回 WAV。

API Key 用 Windows 的系统密钥保护（Electron safeStorage）加密后存在本机，不会发回界面，也不写进诊断日志。本地模式只能聊天；想让角色帮你操作电脑（开游戏、换壁纸、处理文件），要用自定义在线，并在「TA 能做多少事」里放开权限。

## 打包免安装版

```powershell
pnpm package:portable
```

会依次构建原生运行器、语音引擎、助手进程和界面，检查运行组件是否齐全，压缩内置视频（没有素材时跳过），然后用 electron-builder 输出 `release\TooDesktop-Portable-<版本>-x64.zip`。上一节的运行组件都要先准备好。用户解压后运行 `TooDesktop.exe`，数据放在程序旁的 `data` 文件夹。开源版没有自动更新。

## 目录结构

```
apps/desktop/main        Electron 主进程（窗口、权限、各服务的组装）
apps/desktop/preload     渲染进程能调用的唯一接口
apps/desktop/renderer    React 界面
packages/contracts       进程之间的数据格式（zod 校验）
packages/core            桌面、衣橱、角色、聊天、记忆等核心逻辑
packages/events          演出：编辑、物理、播放
packages/ai              本地 / 在线模型、语音、本地生图
packages/agent           Pi 助手进程
packages/generation      AI 创作画布和 H3 生成
packages/integrations    Lively 等外部程序的接入
native/desktop-runtime   Rust 写的桌面原生运行器
native/voice-engine      .NET 写的本地语音引擎
resources                图标、目录文件、许可、语音小模型
config                   运行组件、模型、生成模板的固定清单
docs                     设计和接口文档
```

更多设计说明从 [docs/README.md](docs/README.md) 开始。

## 许可

代码以 [MIT](LICENSE) 许可发布。第三方组件、字体和模型各有自己的许可，见 [THIRD_PARTY.md](THIRD_PARTY.md)。「图零零」的名称、形象、视频和声音不在 MIT 许可范围内。
