# 第三方许可清单

TooDesktop 自己的代码以 [MIT](LICENSE) 发布。下面这些第三方组件、字体和模型各自有自己的许可，使用和再分发时要分别遵守。

- 打进免安装包的组件，许可原文和说明在 [`resources/licenses/`](resources/licenses/)（总说明：[`THIRD-PARTY-NOTICES.txt`](resources/licenses/THIRD-PARTY-NOTICES.txt)），Rust 新栈的便携包把同样的许可文本放在包内 `licenses/` 目录（Electron 包为 `resources/licenses/`）。
- npm 依赖在 `pnpm install` 时从 npm 下载，不在仓库里。完整清单可以随时用 `pnpm licenses list` 查看；当前锁定版本共 747 个包，其中 MIT 561 个、Apache-2.0 62 个、ISC 50 个、BSD 44 个，其余为 BlueOak-1.0.0、MPL-2.0、0BSD、Unlicense、CC-BY-4.0 等。

## 仓库里自带的第三方文件

| 文件 | 来源 | 许可 |
| --- | --- | --- |
| `apps/desktop/renderer/src/fonts/TooDesktopSans.woff2` | Noto Sans SC Variable 的子集（界面字体，改名为 TooDesktop Sans，保留原版权信息） | SIL Open Font License 1.1（`resources/licenses/Noto-Sans-SC-OFL.txt`） |
| `native/voice-engine/third-party/kMandarin.txt` | pinyin-data（汉字拼音表，唤醒词转拼音用） | MIT（`native/voice-engine/third-party/pinyin-data-LICENSE.txt`） |

## 直接依赖（package.json）

| 包 | 版本 | 许可 |
| --- | --- | --- |
| `extract-zip` | 2.0.1 | BSD-2-Clause |
| `matter-js` | 0.20.0 | MIT |
| `pdfjs-dist` | 6.3.289 | Apache-2.0 |
| `yauzl` | 3.4.0 | MIT |
| `yazl` | 3.3.1 | MIT |
| `zod` | 4.5.4 | MIT |
| `@earendil-works/pi-ai`、`@earendil-works/pi-coding-agent` | 0.85.1 | MIT |
| `@xyflow/react` | 12.11.6 | MIT |
| `electron` | 44.1.1 | MIT |
| `electron-builder` | 26.15.3 | MIT |
| `electron-vite` | 5.0.0 | MIT |
| `lucide-react` | 1.39.0 | ISC |
| `npm` | 12.0.2 | Artistic-2.0 |
| `pixi.js` | 8.20.1 | MIT |
| `playwright-core` | 1.62.1 | Apache-2.0 |
| `react`、`react-dom` | 19.2.8 | MIT |
| `react-markdown` | 10.1.0 | MIT |
| `remark-gfm` | 4.0.1 | MIT |
| `three` | 0.180.0 | MIT |
| `typescript` | 7.0.2 | Apache-2.0 |
| `vite` | 7.3.6 | MIT |
| `vitest` | 4.1.11 | MIT |
| `yaml` | 2.9.0 | ISC |
| `@vitejs/plugin-react` 及各 `@types/*` | 见 package.json | MIT |

`runtimes/gateway` 固定了 `openclaw` 2026.8.2（MIT），它会传递引入少量许可不同的包（例如 `@anthropic-ai/claude-agent-sdk` 使用自己的商业条款），只在安装依赖时下载，不在仓库里。

## Rust（native/desktop-runtime）

`serde`、`serde_json`（MIT 或 Apache-2.0）、`windows`、`windows-sys`（MIT 或 Apache-2.0）、`png`（MIT 或 Apache-2.0）、`base64`（MIT 或 Apache-2.0）、`sevenz-rust2` 0.22.2（Apache-2.0）。精确版本见 `native/desktop-runtime/Cargo.lock`。编译出的程序依赖 Rust 工具链的 `libunwind.dll`（Apache-2.0 WITH LLVM-exception），许可原文在 `resources/licenses`。

## Rust（native/too-core）

`clap`（MIT 或 Apache-2.0）、`serde_json`（MIT 或 Apache-2.0）、`sha2`（MIT 或 Apache-2.0）、`reqwest`（MIT 或 Apache-2.0，TLS 用 `rustls`：Apache-2.0 OR ISC OR MIT）、`bzip2`（MIT）、`flate2`（MIT 或 Apache-2.0）、`tar`（MIT 或 Apache-2.0）、`zip`（MIT）、`windows` / `windows-sys`（MIT 或 Apache-2.0）。开发依赖 `tempfile`（MIT 或 Apache-2.0）。精确版本见 `native/too-core/Cargo.lock`。

## .NET（native/voice-engine）

`org.k2fsa.sherpa.onnx` 2.0.1（Apache-2.0，含 ONNX Runtime，MIT）、`NAudio.Wasapi` / `NAudio.WinMM` 2.2.1（MIT）、`SharpZipLib` 1.4.2（MIT）。

## 构建或运行时另外下载的组件（不在仓库里）

| 组件 | 用途 | 许可 |
| --- | --- | --- |
| Lively Wallpaper 2.2.1.0 | 普通壁纸和桌面视频的播放引擎，作为独立进程运行 | GPL-3.0（`resources/licenses/Lively-GPL-3.0.txt`；分发打包好的程序时要同时提供 Lively 的源码获取方式，见 THIRD-PARTY-NOTICES） |
| .NET Runtime / Windows Desktop Runtime 9.0.19 | Lively 和本地语音引擎的运行时 | MIT |
| Node.js 24.19.0 | 助手 / 悬浮球的 Pi 进程 | MIT 等（随包附 LICENSE） |
| llama.cpp（b12318，Vulkan x64） | 本地对话模型、本地语音合成、记忆向量 | MIT |
| stable-diffusion.cpp | 本地生图 | MIT |
| ComfyUI 及其依赖 | AI 创作的本地视频生成引擎 | GPL-3.0 |
| Ollama 0.33.2（可选） | 旧版助手的托管模型 | MIT |

## 模型（用户在应用里下载，不在仓库里）

| 模型 | 用途 | 许可 |
| --- | --- | --- |
| Qwen3.5 / Qwen3.6 GGUF（unsloth 转换） | 本地对话 | Apache-2.0 |
| Qwen3-TTS-12Hz-1.7B-Base GGUF（ggml-org 转换） | 本地语音合成（声音克隆） | Apache-2.0 |
| sherpa-onnx FunASR Nano、MeloTTS | 本地语音识别、备用语音合成 | Apache-2.0 / MIT |
| Silero VAD、sherpa-onnx 唤醒词模型、bge-small-zh-v1.5 | 语音检测、唤醒词、记忆检索（打包时随程序附带） | MIT / Apache-2.0 / MIT |
| Qwen-Image-2.1 Turbo（GGUF）及其 VAE | 本地生图 | **Qwen Research License：仅限个人非商业使用** |
| Qwen3-VL-8B-Instruct（GGUF） | 本地生图的文本 / 视觉编码器 | Apache-2.0 |
| MiniMax H3 | AI 创作的本地视频生成 | MiniMax H3 社区许可（`resources/licenses/MiniMax-H3-COMMUNITY-LICENSE.txt`），使用前在应用里确认 |

## 不开源的内容

「图零零」的名称、形象、装扮图片、视频和声音不在本仓库里，也不在 MIT 许可范围内。仓库里只保留了它们的目录和校验信息（`resources/builtin-events`、`resources/rps-game`、`resources/music`、`resources/tuling-chat`、`resources/characters`），没有这些素材时软件照常运行，详见 [README](README.md#关于图零零的素材)。

---

## 本分支（Rust 重构）新增的第三方组件

| 组件 | 用途 | 许可 | 说明 |
| --- | --- | --- | --- |
| Skia | GPU 2D 渲染（文字/图形光栅化，与上游 Chromium 同源） | BSD-3-Clause | 通过 `skia-safe` 静态链接 |
| rust-skia / skia-safe | Skia 的 Rust 绑定 | MIT | 预编译二进制由官方发布 |
| egui / eframe / epaint | 窗口、交互与布局 | MIT / Apache-2.0 | — |
| rustybuzz | 文字整形（GPOS 字距，对齐上游排版） | MIT | — |
| rusqlite + SQLite | 本地数据库 | MIT + Public Domain | 与上游共用同一数据库文件 |
| lucide 图标 | 界面图标路径数据 | ISC | 几何数据随源码使用 |
| tray-icon | Windows 系统托盘 | MIT / Apache-2.0 | 托盘图标与上游同源（`resources/branding/icon-32.png`） |
| muda | 托盘菜单 | MIT / Apache-2.0 | 由 tray-icon 引入 |
| rfd | 本机文件选择对话框 | MIT | 模型导入 |
| log | 日志门面 | MIT / Apache-2.0 | 上述 crate 的传递依赖 |

## 随发行包分发的 ffmpeg

| 程序 | 版本/构建 | 许可 | 说明 |
| --- | --- | --- | --- |
| ffmpeg / ffprobe | 官方 Windows 静态构建（发布流程使用 gyan.dev 的 full build） | **GPL v3** | 作为独立可执行程序随包分发、通过子进程调用。GPL 要求分发者提供对应源码：本仓库在包内提供 GPLv3 全文（`licenses/ffmpeg-GPL-3.0.txt`），并可按 GPLv3 §6(b) 的书面要约索取对应 ffmpeg 版本的源码归档（要约有效期不少于三年，可通过仓库 Issue 或 Releases 页面联系维护者获取）；也可从 <https://www.gyan.dev/ffmpeg/builds/> 或 <https://ffmpeg.org/download.html> 获取上游源码。若不愿承担该义务，可在打包时用 `TOO_FFMPEG_DIR` 指向 LGPL 构建目录。 |

## 运行时读取、不再分发的系统字体

界面字标与勾选符号使用 Windows 自带的 **Segoe UI Variable Display / Segoe UI Bold / Segoe UI Symbol**（微软专有许可，禁止再分发）。本分支**不把这些字体放入仓库或发行包**，而是在运行时从用户自己的 `%WINDIR%\Fonts` 读取；系统缺少时回退到仓库内的开源字体（像素略有差异）。上游 Electron 版曾把这些字体的子集放进仓库，本分支已修正。

## 开发期验收资料

逐像素验收使用的参考截图（上游 Windows 版渲染结果）属于开发期基线，已按「发布前移除测试用文件」的策略从仓库移除，不属于本软件或其分发物。

> **关于 git 历史**：在提交 `2afc1d1` 之前的历史提交里仍包含上述微软字体文件的 blob（例如 `d698c98:apps/desktop-egui/assets/fonts/`）。当前分支 tip 与全部发行物均不含这些字体；若你需要严格合规的历史，请从 tip 导出新仓库（`git archive`）或使用 `git filter-repo` 重写历史后再公开。


