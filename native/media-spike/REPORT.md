# TooDesktop 媒体面可行性 Spike 报告（Electron `<video>` → Rust/egui）

- 日期：2026-11-28
- 机器：Windows 11 x64，AMD Ryzen 7 7840U（8C/16T，Radeon 780M），RTX 4070 Ti SUPER 独显（本 spike 未使用），显示缩放 125%
- Rust：1.100.0 stable-msvc；egui/eframe 0.37（与 `apps/desktop-egui` 同代）；windows crate 0.62.2
- 工作目录：`native/media-spike/`（独立 crate，无 git 操作，未改其他目录）
- 证据目录：`evidence/`（JSON、CSV、截图、ffprobe 摘要）；复现脚本：`scripts/`

## 0. 结论

**按 100 MB 内存 + 50 MB 体积双目标：不可行，属“需取舍”。**

- **Media Foundation（零体积）**：1080p30/1440p30 可实时播放（present 29.7 / 27.25 fps，0 掉帧），但内存 **320 MB（1080p30）/ 446 MB（1440p30）**；1080p60 只到 22.9 fps，4K30 仅 13.4 fps 解码且 bench 内存 **740 MB**。50 MB 体积通过（exe 5.66 MiB），100 MB 内存不可能。
- **ffmpeg CLI**：性能最好（1080p60 present 58.6 fps、1440p30 67 fps 解码），alpha/HEVC/AV1/MKV 覆盖最好；但 app 自身 **134–165 MB**，再加 ffmpeg 子进程 **237–396 MB**，合计 **372–558 MB**；最小分发 **187.21 MiB**（gpl-shared，去掉 ffplay/ffprobe），静态单文件 211.95 MiB。体积/内存均大幅超目标。
- **基线本身已顶到 100 MB**：空闲 egui app WorkingSet **94.5–94.6 MB**（3 次重复），只剩 ~5 MB 余量；任何 720p 以上视频都会突破。
- **透明视频**：MF 能解码 VP9/VP8 WebM 但**丢弃 alpha**；ffmpeg（libvpx 解码器）和 ProRes 4444 路线 alpha 正确。chroma 键控回退实测可用，但 1080p 解码 53.2→37.5 fps（-29.5%），且只是硬边/单色键。
- **SMB**：`X:`（`\\192.168.2.2\AI`）可运行；1080p30 播放 30 fps、0 掉帧，启动 ~0.71–0.73 s，网络读 ~128 MB/s，直接从 SMB 启动 exe 也可行。
- **可行路径**：若保留 100 MB，需要 GPU YUV 零拷贝纹理 + 硬件解码 + 预分配帧池（本 spike 的 RGB32/RGBA 中间层是主要内存来源）；若接受 ~450 MB 内存，MF 零体积路线可覆盖现有 **1440p30 MP4** 主体内容，但 60 fps、4K、alpha、HEVC 仍需额外方案。ffmpeg CLI 只能作为过渡/兜底，不能作为 50 MB 基础包组件。

---

## 1. 需要验证的既有能力（源码证据）

| 能力 | 现有实现 | 关键约束 |
| --- | --- | --- |
| 桌面演出 overlay | `apps/desktop/main/index.ts:242-280` 创建 `transparent:true, frame:false, skipTaskbar:true` 的 BrowserWindow；`apps/desktop/renderer/src/main.tsx:26-32` 的 `OverlaySurface` 用 `<video>`/`SequenceVideo` 播放 | 窗口透明；视频层 z=1、图标 z=3；无边框、不抢输入 |
| 壁纸视频 | 同上 + Lively/WebView2；`DesktopPlayback` 只传状态，媒体仍由媒体面播放 | 全屏、切列表、音量、暂停 |
| 多段连续/定位 | `sequence-video.tsx` 单 `<video>` + 全局剧本时钟；`packages/events/video.ts` 最多 32 段、`inMs/durationMs/atMs`、gapFill=hold/black；正式 overlay 不承诺无缝转场（`docs/contracts/event-video-v1.md`） | seek、跨片段、停帧、max 32 段 |
| 素材探测 | `index.ts:224-240` 隐藏 renderer 读 `videoWidth/videoHeight/duration` 并 `canvas.toDataURL('image/png')`；`main.tsx:36-51` 先 seek 到 1e9 处理无限时长 | 640px 缩略图 PNG、尺寸/时长 |
| 截帧/裁图 | `media-edit-surface.tsx:25-30`：`canvas.toBlob(...,'image/png')` | PNG |
| 视频剪辑导出 | `media-edit-surface.tsx:32-47`：`captureStream()` + `MediaRecorder`，优先 `video/webm;codecs=vp9,opus`，其次 vp8/opus，12 Mbps；上限 30 s / 256 MB；`media-edit.ts:20` 落盘 `.webm` | **WebM VP9/VP8 + Opus**（不是 MP4） |
| 内置素材格式 | `resources/builtin-events/catalog.json` 98 条、`resources/rps-game/catalog.json` 140 条，全部 `.mp4`；2560×1440 221 条、3840×2160 17 条；时长 6.05–27.35 s；单文件 1.96–109.3 MiB | 仓库/便携包均**不含** MP4；README 明确“视频本身不在开源仓库” |

**真实素材缺口（必须先说）**：我在本机 `resources/builtin-events`、`resources/rps-game`、`resources/tuling-chat`、`C:\Users\26959\文档\部署测试\TooDesktop\.data\app\assets`、`X:\TooDesktop*`（含 `TooDesktop-Portable-0.1.1-x64`、`0.1.2-review`、`__accept-012`、`__test-012`、两个便携 zip）中都只找到 catalog/JSON/README，没有任何 MP4/WebM/MOV 实际文件。因此**无法对 TooDesktop 真实素材执行 ffprobe**；下文的“真实素材清单”分为“catalog 记录（无文件）”与“本机其它真实视频（可 ffprobe，但不是 TooDesktop 资产）”，测试播放使用 ffmpeg 生成的 fixtures。

`catalog-media-summary.json` 摘要：

| catalog | 条目 | 容器 | 分辨率 | 单文件 | 时长 |
| --- | ---: | --- | --- | --- | --- |
| builtin-events | 98 | 100% .mp4 | 91×2560×1440，7×3840×2160 | 1.96–109.3 MiB | 13.06–27.35 s |
| rps-game | 140 | 100% .mp4 | 130×2560×1440，10×3840×2160 | 2.01–49.99 MiB | 6.05–14.0 s |

> catalog 没有 codec 字段，实际文件又缺失，所以“内置素材是 H.264”只能作为工作假设，不能算实测。下面的 H.264 数据用本机真实 1440p H.264 视频与生成 fixtures 共同验证。

---

## 2. 方法与环境

### 2.1 spike 形态

同一 crate、同一套解码 worker/播放 UI，通过 `--backend mf|ffmpeg` 切换：

- **A（MF）**：`IMFSourceReader` + `MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING`，请求 `MFVideoFormat_RGB32`；`IMF2DBuffer` 取真实 stride/负 pitch，转 premultiplied `Color32`。`MFStartup` 进程级一次；seek 用 `GUID_NULL` 时间格式（传 NULL 会 0xC0000005 崩溃）。
- **B（ffmpeg）**：`ffmpeg.exe` 子进程输出 `rawvideo rgba`，`-fps_mode passthrough`；1080p 以上走“直接读进 `Vec<Color32>`”的零转换路径；VP9 alpha 强制 `-c:v libvpx-vp9`（原生 VP9 解码器丢 alpha）。
- **C**：alpha 保留（ffmpeg/libvpx、ProRes 4444）与 chroma key（MF/ffmpeg 均可，1080p 实测用 MF）。
- **D**：MF 进程内探测/首帧/PNG；ffprobe CLI；ffmpeg CLI 缩略图。
- **UI**：egui 纹理上传、aspect-fit、播放/暂停、seek slider、上一段/下一段、`--clip-seconds` 切换、stats JSON、`--screenshot` 窗口截图。

### 2.2 指标口径

- **内存**：PowerShell `Get-Process` 的 `WorkingSet64`（不是 Private Bytes）。播放类在 3 s warmup 后每 250 ms 采样 5 s，表里给 min/mean/max 或多次运行均值；ffmpeg 子进程**单独**用 `Get-Process ffmpeg` 求和，因为它是独立进程。`conhost` 等系统子进程不计。**Windows 上 WorkingSet 包含共享 DLL 代码页**，这是任务指定的口径。
- **CPU**：进程 `TotalProcessorTime` 在采样窗口内的增量 ÷ 墙钟，给“占单核 %”；该机 16 逻辑核，除以 16 即整机占用。
- **启动**：进程 `main` 到第一帧纹理呈现（`startup_ms`，由程序自己记录）。空闲模式记录第一个 egui update。不是“窗口出现”的 OS 计时。
- **present fps**：实际上屏的新纹理数 / 首末帧时间跨度；**decode fps**：worker 收到的帧数 / 同跨度；`--bench` 是不开窗、不节流的纯解码吞吐。
- **切换间隙**：上一段最后呈现到下一段第一帧呈现（`switch_gap_ms`），由程序打点。
- 125% 缩放：1280×720 逻辑窗口 = 1600×900 物理像素；`pixels_per_point=1.25`；截图 1600×900。

### 2.3 测试素材

生成脚本：`scripts/generate-fixtures.ps1`（ffmpeg 9.0）。保留在 `fixtures/` 的小文件：`tiny-320x180.mp4`（集成测试用）、`alpha-vp9-720p.webm`、`chroma-green-1080p.mp4`、`alpha-prores4444-640x360.mov`；大文件可一键重生成。

| fixture | 容器/编码 | 分辨率/帧率/时长 | 大小 |
| --- | --- | --- | ---: |
| tiny-320x180.mp4 | MP4 / H.264 High | 320×180 / 10 / 1 s | 12 KiB |
| clip-720p30.mp4 | MP4 / H.264 High | 1280×720 / 30 / 6 s | 1.9 MiB |
| clip-1080p30.mp4 | MP4 / H.264 High | 1920×1080 / 30 / 8 s | 7.05 MiB |
| clip-1080p60.mp4 | MP4 / H.264 High | 1920×1080 / 60 / 6 s | 5.95 MiB |
| clip-1440p30.mp4 | MP4 / H.264 High | 2560×1440 / 30 / 8 s | 10.08 MiB |
| clip-4k30.mp4 | MP4 / H.264 High | 3840×2160 / 30 / 6 s | 10.5 MiB |
| alpha-vp9-720p.webm | WebM / VP9 alpha (`alpha_mode=1`) | 1280×720 / 30 / 4 s | 135 KiB |
| chroma-green-1080p.mp4 | MP4 / H.264 High，绿幕 | 1920×1080 / 30 / 6 s | 123 KiB |
| alpha-prores4444-640x360.mov | MOV / ProRes 4444，`yuva444p12le` | 640×360 / 30 / 2 s | 459 KiB |

### 2.4 本机其它真实视频（ffprobe，只读）

`evidence/real-video-inventory.json`。这些不是 TooDesktop 资产，但能覆盖真实世界编码：

| 文件 | codec | 分辨率 | pix_fmt | fps | 时长 | 大小 |
| --- | --- | --- | --- | ---: | ---: | ---: |
| 0030-0707.mp4 | AV1 High | 3840×2160 | yuv444p | 30 | 0.2 s | 14.4 MiB |
| 绝区零 2025-11-29 10-02-06.mp4 | H.264 Main | 2560×1440 | yuv420p | 27.29 | 8.8 s | 18.9 MiB |
| 卡拉彼丘 2024-12-03 17-29-38.mp4 | H.264 Main | 2560×1440 | yuv420p | 27.65 | 15.3 s | 17.6 MiB |
| 202310112219.mp4 | H.264 Main | 1920×1080 | yuv420p | 60 | 54.4 s | 12.6 MiB |
| 原神 2026-01-16 22-53-44.mp4 | H.264 Main | 2560×1440 | yuv420p | 29.97 | 104 s | 169.7 MiB |
| xgx5624_…0815.mp4 | VP8 | 2560×1440 | yuv420p | 0/0（异常） | 0 s | 1.4 MiB |
| 下载和功能演示.mp4 | HEVC Main | 3840×2160 | yuv420p | 60 | 149.1 s | 454.3 MiB |
| 南宫羽_病名为爱.mp4 | HEVC Main | 3840×2160 | yuv420p | 60 | 79.2 s | 309 MiB |
| 2023-10-11 22-03-11.mkv | H.264 Main | 1920×1080 | yuvj420p | 60 | 73.3 s | 87.5 MiB |
| 2026-11-05 22-19-31.mkv / 2026-11-25 20-31-36.mkv / video_2025-04-17 07-29-32.avi | MKV/AVI 样本 | — | — | — | — | — |

实测用的“真实 1440p”是 `绝区零 2025-11-29 10-02-06.mp4`（复制到 `fixtures/real-1440p.mp4` 后测量，报告完成后删除副本）。

---

## 3. 方案 A：Media Foundation

### 3.1 纯解码吞吐（`--bench`，无窗口）

| 输入 | 解码 fps | p50 / p95 ms | bench app WS | CPU（单核%） | open ms | 首帧 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 720p30 | 124.6 | 7.36 / 9.40 | 110 MB | 234 | 93 | 38 |
| 1080p30 | **53.2** | 16.97 / 22.68 | **215 MB** | 175 | 91 | 86 |
| 1080p60 | 54.5 | 16.55 / 21.08 | 214 MB | 185 | 86 | 102 |
| 1440p30 | **31.0** | 28.74 / 35.32 | **351 MB** | 195 | 88 | 146 |
| 4K30 | **13.4** | 65.04 / 81.06 | **740 MB** | 213 | 86 | 386 |
| 1080p30 + chroma | 37.5 | 24.70 / 29.67 | 203 MB | 154 | 84 | 108 |
| 720p VP9 alpha WebM | 134.7 | 6.86 / 9.43 | 32 MB | 123 | 68 | 11（alpha 被丢弃） |

结论：MF 的 RGB32 路径在 1080p 有 53 fps 余量、1440p 仅 31 fps、4K 无法 30 fps；内存随像素数线性增长（约 100 B/px），且 `--max-width 1280` 不能降低（video processor 内部仍按源分辨率分配）。

### 3.2 GUI 播放（外部 PowerShell 采样）

| 场景 | app WS（min/mean/max） | 子进程 | 总 WS | CPU 单核 | present fps | decode fps | 掉帧 | 启动 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 空闲（无视频） | 94.5 / 94.5 / 95.0 | 0 | 94.5 | 1.4–2.1% | — | — | — | 364–388 ms（3 次） |
| MF 1080p30 | 319.8 / 320.3 / 325.9 | 0 | 320.3 | 101–111% | **29.74** | 29.93 | 0 | 681–724 ms |
| MF 真实 1440p（27.29 fps） | 446.0 / 447.1 / 459.8 | 0 | 447.1 | 154–164% | **27.25** | 27.37 | 0 | 688–773 ms |
| MF 1080p60（内部采样） | 312–315 | 0 | ~315 | ~209%（推算） | **22.9** | 49.0 | 214 | 648–716 ms |
| MF 1080p30 + chroma 1080p（截图） | ~326 | 0 | ~326 | — | 30.1 | 30.4 | 0 | 722 ms |

MF 能跟上 1080p30/1440p30（0 掉帧），但 **1080p60 只呈现 22.9 fps、掉 214 帧**；即使 `--vsync off` 也只有 22.0 fps，说明瓶颈在解码+RGB32/egui 上传组合，不是 vsync 上限。

### 3.3 格式覆盖与兼容

| 真实文件 | MF 结果 |
| --- | --- |
| H.264 MP4 2560×1440（27.3 fps） | 可播，27.25 fps，446 MB |
| H.264 MP4 1080p60（60 fps） | 可解，1080p60 present 22.9 fps |
| VP8 MP4 1440p | 可解，27.6 fps，65 MB（VP8 路径分配明显低于 H.264） |
| VP9 WebM（alpha） | 可解，但 **无 alpha**，UI 显示完整不透明渐变；MF 报 15 fps（源 30），fps 元数据不可靠，实际仍按帧 PTS 播放 |
| AV1 4K 444 | 可解，7.7 fps，557 MB |
| HEVC 4K60 | **失败**：`0xC00D5212 未找到合适的转换来编码或解码内容`（本机未安装 HEVC 扩展） |
| ProRes 4444 MOV | **失败**（无解码器） |
| MKV H.264 1080p60 | 可解，38.3 fps |

### 3.4 启动 / seek / 切换 / SMB

- seek：`SetCurrentPosition(GUID_NULL, 100ns)` 可用；**传 NULL 时间格式会 access violation**，已在代码中固定为 `GUID_NULL`，并有集成测试覆盖。
- 多段切换（720p 两段、每段 2 s、循环）：present 29.13 fps、0 掉帧；**切换间隙 94.1–100.7 ms**（重建 SourceReader）。
- SMB：1080p30 播放 **30.06 fps、0 掉帧、启动 730 ms**，app WS 320 MB；probe 222 ms；bench 52.8 fps（本机盘 53.2）；从 SMB 直接运行 exe 的 probe 总耗时 166 ms / 进程墙钟 0.47 s。

---

## 4. 方案 B：ffmpeg CLI

### 4.1 纯解码吞吐（gpl-shared，直接 exe；无窗口）

| 输入 | 解码 fps | p50 / p95 ms | bench app WS | CPU（单核%） | open ms | 首帧 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 720p30 | 279.9 | 2.57 / 3.30 | 18 MB | 78 | 119 | 128 |
| 1080p30 | **137.5** | 6.18 / 7.34 | **27 MB** | 88 | 127 | 131 |
| 1080p60 | 135.2 | 6.20 / 7.09 | 27 MB | 86 | 130 | 126 |
| 1440p30 | **67.3** | 12.77 / 14.01 | **39 MB** | 88 | 129 | 162 |
| 4K30 | **18.6** | 46.05 / 52.31 | **74 MB** | 91 | 147 | 342 |
| VP9 alpha 720p | 214.1 | 3.29 / 3.82 | 15 MB | 78 | 111 | 75 |
| ProRes 4444 640×360 | 372.4 | 0.78 / 1.15 | 13 MB | 29 | 119 | 76 |

- `--hwaccel d3d11va` 实测 **没有改善**：4K 16.2 fps（软件 18.6），1080p 83.6（软件 137.5），1440p 49.7（软件 67.3）。在 rawvideo 回读 + 缩放管线下，硬件解码不是瓶颈，或 hwaccel 未真正生效；本 spike 不把这个当可行路线。
- 4K 30 fps 不达标（18.6 fps）；4K 若能用硬件解码+GPU 直出，才可能补上。

### 4.2 GUI 播放（外部采样，含 ffmpeg 子进程）

| 场景 | app WS mean | ffmpeg 子进程 WS | 总 WS | CPU 单核（app / 合计） | present fps | decode fps | 掉帧 | 启动 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ffmpeg 1080p30 | **134.6** | **237.7** | **372.3** | 35–38% / 76–78% | **29.46** | 29.65 | 0 | 669–775 ms |
| ffmpeg 真实 1440p | **163.6** | **389.4** | **552.9** | 59% / 123–133% | **27.27** | 27.38 | 0 | 769–869 ms |
| ffmpeg 1080p60 | 135.8 | 250.8 | 387.4 | 57% / 149% | **58.55** | 58.64 | 0 | 705 ms |
| ffmpeg 1080p30 + VP9 alpha 720p | 129.2 | 未单采 | — | — | 29.99 | 30.62 | 0 | 809 ms |
| ffmpeg ProRes alpha 640×360 | 119.7 | 未单采 | — | — | 29.99 | 30.50 | 0 | 682 ms |

要点：ffmpeg 的 app 自身已经 134–165 MB；**不能忽略子进程**。即使把子进程排除在外，100 MB 也已破。

### 4.3 分发体积（`evidence/ffmpeg-distribution.json`）

BtbN `ffmpeg-master-latest-win64-gpl-shared` bin：

| 文件 | MiB |
| --- | ---: |
| avcodec-63.dll | 117.26 |
| avfilter-12.dll | 36.41 |
| avformat-63.dll | 22.21 |
| avdevice-63.dll | 4.72 |
| avutil-61.dll | 2.92 |
| swscale-10.dll | 2.41 |
| swresample-7.dll | 0.72 |
| ffmpeg.exe | 0.55 |
| ffprobe.exe | 0.27 |
| ffplay.exe（不需要） | 23.52 |
| **全 bin** | **211.00** |
| **解码所需最小集（去 ffplay/ffprobe）** | **187.21** |

- 本机 scoop 静态 `ffmpeg.exe` 211.95 MiB，`ffprobe.exe` 211.76 MiB；Electron 自带的 `ffmpeg.dll` 3.1 MiB 是 Chromium 内部库，不是 CLI，不能直接当解码器用。
- 对比 50 MB 目标：**187.21 MiB ≈ 3.74×**，静态 211.95 MiB ≈ 4.24×。自研裁剪（只留 H.264/VP9 + WebM/MP4 demux）可能降到 50–80 MB，但需要自建分发链路，不在本 spike 实测范围。

### 4.4 切换 / seek / SMB

- 多段切换（每段 2 s）：present 27.61 fps、0 掉帧；**切换间隙 231.9–279.8 ms**（重启 ffmpeg 子进程 + 首帧）。比 MF 的 ~95 ms 更明显。
- seek 同样是“杀进程 + `-ss` 重启”，代价约等于一次切换。
- SMB：1080p30 播放 **30.08 fps、0 掉帧、启动 707 ms**，app WS 134 MB；bench 115.8 fps（本机 137.5，-16%），仍满足 30 fps。

---

## 5. 方案 C：透明 / alpha

| 路线 | 素材 | 结果 | 实测 |
| --- | --- | --- | --- |
| MF RGB32 | VP9 alpha 720p WebM | **alpha 丢失**：解码成功，`has_alpha=false`，画面为完整不透明渐变；截图 `evidence/gui-alpha-mf.png` | present 30.0 fps，app WS 132.6 MB，p50 6.9 ms |
| ffmpeg + libvpx-vp9 | VP9 alpha 720p WebM | **alpha 正确**：透明圆盘、checkerboard 透出；截图 `evidence/gui-alpha-ffmpeg.png` | present 30.0 fps，app WS 129.2 MB，p50 3.9 ms；需 `-c:v libvpx-vp9`（原生 VP9 解码器丢 alpha） |
| ffmpeg | ProRes 4444 640×360 | **alpha 正确**；截图 `evidence/gui-alpha-prores.png` | 372 fps 解码，app WS 119.7 MB；MF 不支持 ProRes |
| MF chroma 键控回退 | 绿幕 H.264 1080p | **可用**：白色圆形主体键出，checkerboard 透出，无明显绿边；截图 `evidence/gui-chroma-mf.png` | 解码 37.5 fps（普通 1080p 53.2，-29.5%），p50 24.7 ms，app WS ~326 MB；默认 tolerance 0.18 / softness 0.12 / despill 0.65 |
| 双路蒙版合成 | 未实现 | 备选方案；需两路解码 + shader 合成，成本高于 chroma，不建议在 100 MB 下做 | — |

**对 TooDesktop 的意义**：catalog 的 238 个内置文件全是 MP4，透明窗口只需要“视频外区域透明”，并不要求视频本身带 alpha；因此**内置演出/壁纸不依赖 alpha 视频**。需要 alpha 的是用户导入的 WebM/MOV（导入允许 `.webm`/`.mov`），这部分在 MF 路线下会静默变不透明，必须走 ffmpeg/libvpx 或预转码成 chroma。

---

## 6. 方案 D：缩略帧 / 探测（3 次中位数）

| 素材 | 后端 | open ms | 首帧 ms | 缩略图 ms | total ms | 缩略图 KB | has_alpha |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| 1080p30 | MF | 85.7 | 195.0 | 30.2 | **311.2** | 47.5 | false |
| 1080p30 | ffprobe | 158.3 | — | — | **158.3** | — | false |
| 1080p30 | ffmpeg CLI | 92.6 | 156.2 | 156.2 | 249.4 | 44.9 | false |
| 4K30 | MF | 95.7 | 282.4 | 50.3 | **428.6** | 55.1 | false |
| 4K30 | ffprobe | 155.0 | — | — | 155.0 | — | false |
| 4K30 | ffmpeg CLI | 102.2 | 249.2 | 249.2 | 352.0 | 47.2 | false |
| VP9 alpha 720p | MF | 70.8 | 11.5 | 19.1 | 101.8 | 191.8 | **false（错）** |
| VP9 alpha 720p | ffprobe | 134.4 | — | — | 134.4 | — | **true** |
| VP9 alpha 720p | ffmpeg CLI | 88.7 | 164.3 | 164.3 | 253.5 | 109.2 | true |
| ProRes 4444 | MF | — | — | — | **失败（无报告）** | — | — |
| ProRes 4444 | ffprobe | 131.2 | — | — | 131.2 | — | true |
| ProRes 4444 | ffmpeg CLI | 80.8 | 115.0 | 115.0 | 196.4 | 3.7 | true |
| 真实 1440p | MF | 101.0 | 145.1 | 36.1 | 282.6 | 220.0 | false |
| 真实 1440p | ffprobe | 230.6 | — | — | 230.6 | — | false |
| 真实 1440p | ffmpeg CLI | 175.2 | 299.6 | 299.6 | 475.5 | 163.1 | false |

- **MF 进程内 probe 是“体积/耗时最省”的方案**：无需额外二进制，1080p 全流程 0.31 s、4K 0.43 s；比 ffprobe（无缩略图）慢约 0.15 s，但直接带 PNG。
- ffprobe 只做元数据最快（0.13–0.23 s），但需要 187 MiB 工具链；ffmpeg 缩略图最慢（0.20–0.48 s）。
- **必须保留 ffmpeg/ffprobe 兜底**：MF 对 ProRes 直接失败，对 VP9 alpha 误报 `has_alpha=false`。生产探测应先 MF 快速路径，再按扩展名/失败回退 ffprobe。
- 计入进程启动的 wall time 为 total + 约 0.10–0.33 s（见 `evidence/probes/probe-summary.json` 的 `wall_ms`）。

---

## 7. 与 100 MB / 50 MB 目标的量化影响

### 7.1 100 MB 内存

| 方案/场景 | app WS | 子进程 | 合计 | 对 100 MB 的影响 |
| --- | ---: | ---: | ---: | --- |
| egui 空闲 | 94.5 | 0 | 94.5 | **已用 94.5%，余量 5.5 MB** |
| MF 1080p30 | 320.3 | 0 | 320.3 | **+225.8 MB，3.2×** |
| MF 1440p30 | 447.1 | 0 | 447.1 | **+352.6 MB，4.5×** |
| MF 4K30（bench） | 739.7 | 0 | 739.7 | **+645.2 MB，7.4×** |
| ffmpeg 1080p30 | 134.6 | 237.7 | 372.3 | **+277.8 MB，3.7×** |
| ffmpeg 1440p30 | 163.6 | 389.4 | 552.9 | **+458.4 MB，5.5×** |
| ffmpeg 1080p60 | 135.8 | 250.8 | 387.4 | **+292.9 MB，3.9×** |

拆解（1080p，MF）：空闲 94.5 + 解码器 RGB32 池/视频处理器 ~216 + 纹理/帧 ~10 ≈ 320 MB。ffmpeg：空闲 94.5 + 一帧 RGBA/Color32 + 纹理 ~40 = 134.6；子进程另有 237 MB（静态构建可到 307 MB）。**100 MB 目标下，连 idle 都只剩 5.5 MB；任何 1080p 帧（8.3 MB）都会超。**

### 7.2 50 MB 体积

| 组成 | 体积 | 对 50 MB |
| --- | ---: | --- |
| spike exe（release，strip） | 5.66 MiB | 通过（11.3%） |
| MF 系统 DLL | 0（随 Windows） | 通过 |
| ffmpeg gpl-shared 最小集 | 187.21 MiB | **3.74×** |
| ffmpeg gpl-shared 全 bin | 211.00 MiB | **4.22×** |
| ffmpeg 静态单文件 | 211.95 MiB | **4.24×** |

**“50 MB 基础包 + ffmpeg”不成立**；若选 ffmpeg，只能做“可选组件/按需下载”，这会破坏“媒体面开箱即用”和离线/SMB 部署假设（除非首次启动下载）。

### 7.3 SMB 网络盘

| 测试 | 结果 |
| --- | --- |
| 7.1 MiB 文件复制到 `X:` | 0.05 s，128.3 MB/s |
| SMB 1080p30 MF 播放 | 30.06 fps，0 掉帧，启动 730 ms，app 320 MB |
| SMB 1080p30 ffmpeg 播放 | 30.08 fps，0 掉帧，启动 707 ms，app 134 MB |
| SMB MF probe | 222 ms（本机 229 ms 量级） |
| SMB ffmpeg bench 1080p | 115.8 fps（本机盘 137.5，-16%） |
| 从 SMB 直接跑 exe（probe） | 167 ms / 0.47 s 墙钟，可运行 |

SMB 本身**不是阻碍**；大小/内存问题与本地盘相同。

---

## 8. 可行性与建议

### 8.1 判断

- **A（MF，零体积）**：体积合格；**1440p30 H.264 主体内容可实时播放（27.25 fps / 0 掉帧）**，这是最重要的正面结论。但 100 MB 内存不达标；1080p60 只有 22.9 fps；4K 13.4 fps；alpha/ProRes/HEVC 缺失。适合“接受 ~450 MB、只保证 1440p30 以内 H.264”的降级路线。
- **B（ffmpeg）**：性能、alpha、格式覆盖最好；1080p60/1440p30 都能实时，4K 仍不够。但 app+子进程 372–558 MB，分发包 187 MiB，双目标都破。只适合作为编辑/兼容兜底的可选组件。
- **C（alpha）**：内置素材不需要视频 alpha；用户 alpha 素材只能走 ffmpeg/libvpx 或 chroma。chroma 可用但硬边、单色、1080p 掉 29.5% 解码余量。
- **D（probe）**：MF 进程内最优，零体积；但需 ffmpeg/ffprobe 兜底 ProRes/alpha 探测。
- **导出**：现有 renderer 是 **WebM VP9/VP8 + Opus**（MediaRecorder），本 spike **未实现编码**。MF 没有保证的 WebM VP9 编码器；ffmpeg 可做，但体积/内存已超。这是比播放更难的未决项。

### 8.2 若继续推进的优先顺序

1. **先做“媒体面专用合成器”而不是把视频塞进 egui 纹理**：MF/D3D11 解码到 GPU 纹理 + 直接 D3D11/DWM 合成（或 egui 自定义 shader 采样 NV12/P010），避免 CPU RGB32/Color32 每帧 8–33 MB 的拷贝。按 1080p 估算可把 app 内存从 320 MB 压到 ~120–150 MB；仍高于 100 MB，但接近。
2. **硬件解码**：MF DXVA/D3D11 manager 或 ffmpeg d3d11va + GPU 直出，是 4K30/60 fps 的唯一现实路径。本 spike 的 d3d11va+rawvideo 回读实测无效，必须避免回读。
3. **100 MB 预算要重新谈判**：仅 egui/GL 空闲就 94.5 MB（含 Radeon 驱动共享页），任何视频都超。要么把目标调到 ~150–200 MB（GPU 合成后），要么换更轻的窗口/合成层（原生 D3D11 窗口 + 不带 egui 的媒体子进程）。
4. **ffmpeg 只做可选组件**：按需下载/校验；基础包保持 MF 零体积。alpha/HEVC/4K/导出走可选 ffmpeg 包，接受 187 MiB 与 240–400 MB 子进程。
5. **保留 Chromium 媒体宿主作为保底**：它解决 alpha/WebM/HEVC/编码/音频，但内存（Electron 多进程）同样破 100 MB；在双目标下都不成立。

### 8.3 明确不建议

- 不建议把 ffmpeg CLI 打进 50 MB 基础包（最小 187 MiB）。
- 不建议在 100 MB 目标下用当前 RGB32/RGBA egui 纹理路径播放 1080p 以上视频（MF 320 MB / ffmpeg 372 MB 起）。
- 不建议用 chroma 作为通用 alpha 替代（只适合已知绿幕/单色背景的受控素材）。

---

## 9. 遗留风险 / 未验证

1. **音频完全未验证**：现有 `<video>` 有音量、RPS/图零零视频可能有对白/音效。本 spike 不解码/播放音频；MF SAR 与 ffmpeg 音频都需要另做，且会加内存/延迟。
2. **透明窗口未端到端验证**：alpha 只在 egui 窗口内用 checkerboard 证明；eframe 的透明 viewport + DWM 合成（无边框透明窗口覆盖桌面）未做真实桌面截图验收。
3. **无硬件解码**：MF 未接 D3D11 manager；ffmpeg `--hwaccel d3d11va` + rawvideo 无提升。4K/60 fps 结论只对软件路径成立，不能外推到硬件路径。
4. **4K/60 fps/HEVC 真实素材覆盖不足**：内置 4K 只占 17/238，未拿到实际文件；HEVC 用本机其它 4K60 文件测试，MF 直接失败。
5. **NV12 实验失败**：`SetCurrentMediaType(NV12)` 返回 `0xC00D36B4`；未继续尝试 `IMF2DBuffer2`/D3D11 纹理路径。RGB32 的 215–740 MB 不是 MF 的唯一可能，但本 spike 只证明了这条路径。
6. **ffmpeg 子进程内存随构建/循环波动**：静态构建 1080p 可达 307 MB；gpl-shared 237 MB（1080p）/389 MB（1440p）。表里用 5 s 稳态；初次启动/循环切换会短暂更高（峰值见 `samples.csv`）。
7. **导出/裁剪完全未实现**：WebM VP9/VP8 + Opus 编码、30 s/256 MB 限制、帧/裁图 PNG 都未在 Rust 侧重做；ffmpeg 能做但不在当前体积/内存预算内。
8. **4K 真实 30 fps 未跑 GUI**：只测了解码 bench（18.6 fps）；按内存趋势（>700 MB）不可能满足 100 MB。
9. **Windows 版本/驱动差异**：MF 解码器、VP9/AV1/HEVC 扩展、GL 驱动占用都与机器强相关；本报告所有数字仅代表这台 7840U + Radeon 780M + Win11 + 125% 缩放。
10. **SMB 临时目录清理**：测试视频已删除；目录内最后一个 `media-spike.exe` 被 SMB 服务端锁定（本机删除/改名/截断均返回 Access denied），若仍可见请手动删除 `X:\media-spike-tmp`；不影响测试结论。

---

## 10. 复现

预构建 demo（release，6.0 MB，独立于 `target/`）：`bin/media-spike.exe`。

```powershell
cd native/media-spike
cargo test
cargo fmt --check
cargo build --release
powershell -ExecutionPolicy Bypass -File scripts/generate-fixtures.ps1
powershell -ExecutionPolicy Bypass -File scripts/probe-matrix.ps1
```

关键命令（完整见 `README.md`）：

```powershell
# 纯解码基准
.\target\release\media-spike.exe --bench --backend mf --media fixtures\clip-1440p30.mp4 --frames 120
.\target\release\media-spike.exe --bench --backend ffmpeg --ffmpeg <ffmpeg.exe> --media fixtures\clip-4k30.mp4 --frames 60

# GUI + 外部采样
powershell -ExecutionPolicy Bypass -File scripts\measure.ps1 -Name mf-1440p `
  -AppArgs "--backend mf --media fixtures\clip-1440p30.mp4 --loop --window 1280x720" `
  -WarmupSec 3 -SampleSec 5 -Reps 2

# alpha / chroma
.\target\release\media-spike.exe --backend ffmpeg --ffmpeg <ffmpeg.exe> `
  --media fixtures\alpha-vp9-720p.webm --auto-exit-secs 4 --screenshot evidence\alpha.png
.\target\release\media-spike.exe --backend mf --media fixtures\chroma-green-1080p.mp4 `
  --alpha chroma --chroma 00b140 --auto-exit-secs 4 --screenshot evidence\chroma.png
```

## 11. 证据索引

- 解码：`evidence/bench-final-*.json`
- 播放外部采样：`evidence/samples/<case>-summary.json` + `<case>-repN/{samples.csv,stats.json}`
- alpha/chroma 截图：`evidence/gui-alpha-*.png`、`gui-chroma-mf.png`
- 探测：`evidence/probes/probe-summary.json`、`probes/thumb-*.png`
- 分发：`evidence/ffmpeg-distribution.json`
- 真实素材：`evidence/catalog-media-summary.json`、`evidence/real-video-inventory.json`、`evidence/ffprobe-real-1440p.json`
- SMB：`evidence/gui-smb-*.json`、`bench-smb-*.json`、`probe-smb-*.json`
- 运行器：`scripts/measure.ps1`、`scripts/probe-matrix.ps1`、`scripts/generate-fixtures.ps1`
