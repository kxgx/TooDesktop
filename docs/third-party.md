# 第三方组件

2026-11-21 记忆按意思想起（R040 三期）：bge-small-zh-v1.5（智源 BAAI，MIT，ModelScope `BAAI/bge-small-zh-v1.5`），用 llama.cpp 的 convert_hf_to_gguf.py 转成 GGUF f16（约 48 MB），放在 resources/voice/bundled-models/embed 随应用发布（用户 11-21 选「B 打进安装包」，基础包里唯一的模型权重），由已附带的 llama.cpp 服务在 CPU 上算向量，记忆不离开电脑。许可在 resources/licenses/bge-small-zh-v1.5-MIT.txt（版权行发版前按上游 LICENSE 核对）。

0.34.0新增Windows ARM64分发：Electron44.1.1、Node24.19.0、Rust1.98.0桌面运行器/libunwind及clipboard/canvas匹配ARM64；Lively2.2.1.0与.NET9.0.19保留x64兼容运行。Rust版权及Apache/MIT原文、LLVM libunwind许可与例外条款已随resources/licenses分发。不将未迁移的模型推理视为完成。

0.27.0 新增 Matter.js 0.20.0（MIT，https://github.com/liabru/matter-js），预览与桌面共享图标刚体碰撞。固定版本和锁文件，原始许可证随包 resources/licenses/Matter-MIT.txt。@types/matter-js 0.19.8 仅开发使用。

2026-11-12 图零零语音/视频对话（x64）新增：sherpa-onnx 2.0.1（Apache-2.0，NuGet org.k2fsa.sherpa.onnx，含 onnxruntime MIT）与 NAudio 2.2.1（MIT）组成 native/voice-engine；pinyin-data kMandarin（MIT，mozillazg/pinyin-data，用于自定义唤醒词转拼音，原 LICENSE 随源码）；llama.cpp b12318 Vulkan 版（MIT，运行本地对话模型）。不附带、不自动下载任何模型权重：设置→模型逐项给出官方下载页与许可。推荐模型：Qwen3.6-35B-A3B（Apache-2.0）、Fun-ASR-Nano fp32（Apache-2.0）、Silero VAD（MIT）、zipformer wenetspeech KWS（Apache-2.0）、MeloTTS VITS zh_en（MIT）。不可用：ZipVoice 权重（CC-BY-NC）、讯飞唤醒 SDK（商业授权）。MiniMax H3 仅为可选，社区许可要求界面显示“MiniMax H3”且有地区与营收限制。

2026-11-13 图零零的声音：Qwen3-TTS-12Hz-1.7B-Base GGUF（Apache-2.0，ggml-org 转换，ModelScope / Hugging Face 同名仓库），由已附带的 llama.cpp 服务的 /tts 接口加载，用 resources/voice/reference.wav（用户提供的图零零原声片段）做声音克隆；权重不附带，用户放入 models/tts。没有该模型时回退 MeloTTS。

2026-11-13 模型导入：native/voice-engine 新增 SharpZipLib 1.4.2（MIT，NuGet），只用于解压用户自己下载的 sherpa-onnx 模型压缩包（.tar.bz2）；tar / gzip / zip 用 .NET 自带实现。小显存推荐模型 Qwen3.5-9B / Qwen3.5-4B GGUF（Apache-2.0，unsloth 转换，ModelScope / Hugging Face 同名仓库），同样不附带、不自动下载。

保留原组件的许可证与版权声明；模型与素材的许可单独记录。

| 组件 | 来源 | 用途 |
|---|---|---|
| Electron | https://github.com/electron/electron | 桌面外壳 |
| electron-builder | https://github.com/electron-userland/electron-builder | Windows x64 免安装 ZIP 打包 |
| extract-zip | https://github.com/maxogden/extract-zip | 已校验更新 ZIP 的本地解压 |
| yazl 3.3.1 / yauzl 3.4.0 | https://github.com/thejoshwolfe/yazl / https://github.com/thejoshwolfe/yauzl | 演出作品包流式ZIP写入/读取；MIT；发行保留两个原始LICENSE |
| React | https://github.com/facebook/react | 界面 |
| Three.js 0.180.0 | https://github.com/mrdoob/three.js | 衣橱实体背板、深度遮挡与光影；MIT，本地随应用构建；@types/three 0.180.0 仅开发使用 |
| React Flow | https://github.com/xyflow/xyflow | AI 创作节点画布；MIT |
| sevenz-rust2 / lzma-rust2 | https://github.com/hasenbanck/sevenz-rust2 | 自带原生 7z/LZMA 解压能力，用于经校验的 ComfyUI 运行时；Apache-2.0 |
| PixiJS | https://github.com/pixijs/pixijs | 二维渲染 |
| npm 12.0.2 | https://github.com/npm/cli | Pi扩展包安装；Artistic-2.0，随包保留LICENSE和依赖声明 |
| Pi 0.85.1 | https://github.com/earendil-works/pi | 本地助手会话SDK，MIT；用户已选择替代旧OpenClaw预选 |
| PDF.js 6.3.289 | https://github.com/mozilla/pdf.js | Worker内提取PDF文字，Apache-2.0；包内LICENSE原样保存 |
| remark-gfm 4.0.1 | https://github.com/remarkjs/remark-gfm | 只读Markdown表格解析，MIT |
| Ollama | https://github.com/ollama/ollama | 本地推理 |
| Qwen3.8-27B | https://huggingface.co/Qwen/Qwen3.8-27B | 共用本地文字 / 视觉理解，当前用于 H3 自动生成准备；Apache-2.0；Ollama Q4_K_M 包 |
| ComfyUI | https://github.com/Comfy-Org/ComfyUI | 本地视频工作流；GPL-3.0 |
| Lively | https://github.com/rocksdanister/lively | 独立壁纸后端；GPL-3.0 |
| .NET 9.0.19 Runtime / Windows Desktop Runtime | https://dotnet.microsoft.com/download/dotnet/9.0 | Lively 的 x64 随包运行环境；Microsoft .NET Library 条款及随包第三方声明 |
| H3 | https://github.com/MiniMax-AI/MiniMax-H3 | 模型权重；MiniMax H3 社区许可，安装前显示并记录用户接受 |
| windows-rs | https://github.com/microsoft/windows-rs | Windows API |
| png 0.18.0 | https://github.com/image-rs/image-png | 本地图标透明 PNG 编码 |
| base64 0.22.1 | https://github.com/marshallpierce/rust-base64 | 本地图标数据传输编码 |

当前测试免安装包携带未修改的 Lively 2.2.1.0、其所需的 .NET 9.0.19 x64 基础与桌面运行时，不携带 ComfyUI。.NET 目录原样包含微软许可证与 ThirdPartyNotices；发行资源包含 GPLv3 全文与 Lively 对应标签的源码地址。公开下载页仍须在二进制旁提供清楚的 Lively 源码取得方式。用户尚未决定 TooDesktop 最终发行许可，不能假定全部组件都可以闭源再分发。

用户要求使用自己的 UI。TooDesktop 壁纸库、事件管理与编辑器为自主实现，Lively 2.2.1.0 作为独立进程通过官方 CLI 接入。GPL 并不禁止商业使用或自建 UI；若分发 Lively 二进制及其修改版，须履行对应版权、许可证与源码提供义务。独立进程是技术边界，不是“整个组合肯定可以闭源”的法律结论。

Rust gnullvm 运行器携带官方工具链 libunwind.dll；发行时还需带上该运行时适用的许可说明。当前资源目录中的图片/视频由 scripts/create-samples.cjs 的原创程序化绘制生成，用于开发验证，不来自 Lively 自带素材，也不标为 AI 生成。

本地语音使用 qwen-tts0.1.1 / Qwen3-TTS-12Hz-0.6B-Base（Apache-2.0，原许可在resources/licenses/Qwen3-TTS-Apache-2.0.txt）、faster-whisper1.2.1及Systran faster-whisper-small（MIT）。Python3.12.10、Torch/torchaudio2.8.0+cpu及依赖保留各自随运行时许可；模型和环境独立安装，不随源代码分发权重。音色原片由用户提供并授权本地复刻。
