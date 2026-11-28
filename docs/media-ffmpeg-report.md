# TooDesktop ffmpeg 媒体层落地报告（播放 / 探测 / 缩略图 / alpha）

- 日期：2026-11-28
- 机器：Windows 11 x64，AMD Ryzen 7 7840U（8C/16T，Radeon 780M），RTX 4070 Ti SUPER（未使用），显示缩放 125%
- 代码：`apps/desktop-egui/src/logic/media.rs` + `src/logic/media/{runtime,probe,thumbnail,player}.rs`、`src/media_demo.rs`
- 决策依据：`native/media-spike/REPORT.md`（实测：ffmpeg 1080p60 约 58 fps、VP9 alpha 保留、探测 249 ms、SMB 可运行）；
  `docs/rust-port-plan.md` §2.5 方案 B、§P3 `AssetService`/播放
- 体积决策：**体积不限**，媒体面采用 ffmpeg CLI 子进程（不链接 libav）
- 证据：`docs/media-evidence/`（bench/demo/SMB/回归日志、alpha 截图）

---

## 0. 结论

1. **四个交付面全部落地**：运行时定位、`probe`、`thumbnail`、`VideoPlayer`（真实 PTS 帧时钟、seek、暂停、循环、丢帧）、`--media-demo` 演示、`--media-bench` 基准。
2. **性能达到 spike 的 ffmpeg 水平**：release 纯解码 1080p60 **126.7 fps**、1440p30 **59.0 fps**、4K30 **18.9 fps**；
   实际窗口呈递 1080p60 **60.08 fps**、1440p30 **30.09 fps**、1080p30 **29.90 fps**、720p30 **30.10 fps**，均无持续掉帧。
3. **alpha 正确**：VP9/VP8 WebM（`libvpx-vp9` / `libvpx`）与 ProRes 4444（原生 `prores`）经 `format=rgba` 保留
   alpha；截图 `media-evidence/alpha-vp9-demo.png`、`alpha-prores4444-demo.png` 中棋盘格透过透明区。H.264 正常不透明。
4. **SMB 可直接读**：`X:` 上 1080p60 呈递 60.09 fps、启动 0.54 s；VP9 alpha 30.0 fps；纯解码 112.5 fps（本机 126.7，-11%）。
5. **体积按“不限”处理**：官方静态全功能构建 `ffmpeg.exe + ffprobe.exe` 共 **404.61 MiB**；若后续要收体积，
   spike 记录的 gpl-shared 最小解码集为 **187.21 MiB**（清单见 §2.3）。两者均需按 GPL 合规处理。
6. **默认测试零子进程**：`cargo test` 全绿且不 spawn；启动 ffmpeg/ffprobe 的 10 个集成用例全部 `#[ignore]`，
   CI 用 `cargo test --test media_ffmpeg -- --include-ignored`，实测 **10 passed / 5.0 s**。
7. **无像素基线退化**：`--skia-card` 差异 **912**（与既有基线一致）；10 屏离屏逐项与基线一致（settings-runtime 0.1577%，其余见 §5.3）。
8. **主要遗留**：音频、编码/导出、硬件解码、4K60 实时、循环/seek 的子进程重启间隙、HDR/旋转元数据、AV1 实测、
   超长/特殊路径、分发许可与自裁剪构建（详见 §6）。

---

## 1. 实现

### 1.1 模块/API

| 模块 | 公开 API / 类型 | 作用 |
|---|---|---|
| `logic::media` | `locate_ffmpeg() -> FfmpegTools`；`MediaError`/`MediaResult` | 定位、错误、共享工具（`parse_ratio`、`pix_fmt_has_alpha`、`scale_dims`、`rgba_to_color_image`） |
| `logic::media::runtime` | `FfmpegTools { ffmpeg, ffprobe, source }`、`FfmpegTools::version()` | `TOO_FFMPEG_DIR` → `resources/ffmpeg` → `.runtime/ffmpeg` → `PATH`；只检查文件，不启动进程 |
| `logic::media::probe` | `probe(path) -> MediaProbe`、`probe_with_tools` | ffprobe JSON：时长/宽高/编码/profile/pix_fmt/帧率/alpha/容器/码率/帧数 |
| `logic::media::thumbnail` | `thumbnail(path, at_ms) -> RgbaFrame`、`thumbnail_with_options` | 首帧/指定时刻单帧 RGBA；可选 `max_width` 等比偶数缩放；保留 alpha |
| `logic::media::player` | `VideoPlayer::{open,play,pause,toggle_playback,seek_ms,set_looping,tick,status}`；`PlayerOptions`/`PlayerStatus`/`VideoFrame`；`bench_decode` | 常驻 ffmpeg 解码 + 有界队列 + PTS 时钟 + 丢帧/追赶 + seek/loop |
| `media_demo` | `DemoOptions`、`run(path, options)`、`MediaDemoApp` | `--media-demo` 窗口、状态行、seek/循环控件、自动截图/统计 |

`VideoPlayer::tick()` 返回 `Option<Arc<egui::ColorImage>>`；`TextureHandle::set(frame.image.clone(), …)` 直接
接受 `Arc<ColorImage>`（`ImageData::Color(Arc<ColorImage>)`），CPU 侧不做二次深拷贝。

### 1.2 进程/线程模型

```text
UI 线程 (tick/status)
  │  Command::Seek / SetLooping / Stop
  ▼
decoder worker 线程
  │  spawn / kill       ┌─────────────────────────────┐
  ├─────────────────────►│ ffmpeg.exe                  │
  │                      │  stdout: rawvideo rgba      │
  │  ◄── read frames ────│  stderr: showinfo pts_time  │
  │                      └─────────────────────────────┘
  │  SyncSender<WorkerEvent>（容量 = 2~3 帧，按帧字节数）
  ▼
UI 有界队列 → 到期才呈递 / 晚帧丢弃或追赶
```

- **单帧数据路径**：ffmpeg `-vf format=rgba,scale=W:H:flags=bilinear,showinfo` → stdout raw RGBA →
  worker 转 premultiplied `ColorImage` → `Arc` 经有界 `sync_channel` 交给 UI。
- **内存控制**：队列容量按帧字节数 `lookahead_frames()`：≤10 MiB/帧 3 帧、≤20 MiB 2 帧、更大 1 帧；
  1080p 约 3×8.3 MB、4K 约 1×33 MB（另加 UI pending/纹理一帧）。
- **子进程安全**：Windows `CREATE_NO_WINDOW` + `-nostdin`；stdout/stderr 均 pipe，stderr 独立线程按行解析
  `pts_time:`；`Child` 句柄存 `Arc<Mutex<Option<Child>>>`，`Drop` 先 kill 子进程再 join worker，避免
  阻塞在 stdout 读上。worker 结束的 `Stopped` 用 `try_send`（**不能用阻塞 send**：Drop join 时 receiver 仍存活，
  队列满会互等——集成测试曾因此挂死，已修复并有回归）。
- **seek / 循环**：杀进程 + `-ss` 重启（帧精确）。每次重启 `epoch+1`，UI 用新 epoch 首帧重新锚定时钟；
  seek 用独立 `generation` 丢弃旧进程残留帧。代价是一次子进程启动（本机约 0.15–0.3 s，与 spike 一致）。
- **PTS 基准**：不同容器在 `-ss` 后可能把 PTS 重置为 0，也可能保留绝对时间；worker 以“本进程首帧 PTS”为基准，
  再减基准 + 加回 seek 目标，两种行为都得到源时间轴绝对毫秒。VFR 素材因此按真实 PTS 呈递，而不是按帧号。
- **PTS 回退**：showinfo 行缺失/解析超时（20 ms）/队列溢出时，本进程改用 `帧号 / 源 fps` 合成时钟并清空
  迟到 PTS，避免时间轴错位；`PlayerStatus.pts_fallback_frames` 可观测（本次全部为 0）。
- **丢帧/追赶**：UI 时钟落后 >80 ms 时优先用队列里更新的帧替换；若队列已空（解码慢于实时，如 4K），
  则呈递“最新可用帧”，按解码速率播放，而不是永远冻结在第一帧。`frames_dropped/dropped_late` 可观测。
- **音频**：显式 `-an`，媒体层只做视频；音量/音画同步是遗留项（§6）。

### 1.3 alpha 路径

| 素材 | 解码器 | 结果 |
|---|---|---|
| VP9 WebM (`alpha_mode=1`, pix_fmt yuv420p) | 强制 `-c:v libvpx-vp9` | `format=rgba` 保留 alpha；透明 739262 px / 不透明 179533 px（1280×720 测帧） |
| VP8 WebM (`alpha_mode=1`) | 强制 `-c:v libvpx` | 保留 alpha；`VideoPlayer.has_alpha=true`，截图见 `media-evidence` |
| ProRes 4444 MOV (`yuva444p12le`) | 原生 `prores` | 保留 alpha；缩略图透明/不透明像素均 >0 |
| H.264 / HEVC / AV1 yuv* | 原生解码器 | 无 alpha（`format=rgba` 时 A=255） |

`MediaProbe.has_alpha` = `pix_fmt` 含 alpha **或** stream tag `alpha_mode=1`；`alpha_decoder()` 只对
带 alpha 的 VP9/VP8 强制 libvpx（ffmpeg 原生 VP9 解码器会丢 WebM alpha side data）。

---

## 2. 运行时定位与分发

### 2.1 定位顺序（`logic/media/runtime.rs`）

| 优先级 | 来源 | 具体候选 |
|---|---|---|
| 1 | `TOO_FFMPEG_DIR` | 目录本身或 `<dir>/bin`；变量指向文件时取其父目录 |
| 2 | 打包态 `resources/ffmpeg/` | `<exeDir>/resources/ffmpeg`、`<exeDir>/../resources/ffmpeg`、`<exeDir>/ffmpeg`、开发态仓库根 `resources/ffmpeg` |
| 3 | `.runtime/ffmpeg/` | 仓库根、当前目录、exe 目录及其最多 5 级祖先 |
| 4 | `PATH` | `PATH` 每一项 |

同一目录必须同时存在 `ffmpeg` 与 `ffprobe` 才算命中（`bin/` 子目录也支持）；不启动任何进程，找不到时报错会
列出前 12 个已搜索位置和 PATH 条目数。`FfmpegTools::version()` 才启动 `ffmpeg -version`（演示/诊断用）。

### 2.2 本次测试运行时（已记录来源/大小/版本）

本机 PATH 上已有 scoop 安装的官方静态构建，无需联网下载；为满足 ASCII 测试路径，已硬链接到 `C:\ffmpeg\bin`：

| 文件 | 大小 | 备注 |
|---|---:|---|
| `C:\ffmpeg\bin\ffmpeg.exe` | 222,248,960 B（211.95 MiB） | 硬链接自 `%USERPROFILE%\scoop\apps\ffmpeg\current\bin\ffmpeg.exe` |
| `C:\ffmpeg\bin\ffprobe.exe` | 222,044,160 B（211.76 MiB） | 同上 |
| 合计 | **424,293,120 B（404.61 MiB）** | 静态全功能构建，无外部 DLL |

- 版本：`ffmpeg version 9.0-full_build-www.gyan.dev`，GCC 16.1.0；libavutil 61.1.100 / libavcodec 63.1.100 /
  libavformat 63.1.100 / libavdevice 63.1.100 / libavfilter 12.1.100 / libswscale 10.1.100 / libswresample 7.1.100。
- 来源：gyan.dev 官方 Windows 构建页（`https://www.gyan.dev/ffmpeg/builds/`）；scoop manifest 的下载 URL 为
  `https://github.com/GyanD/codexffmpeg/releases/download/9.0/ffmpeg-9.0-full_build.7z`；许可证 **GPLv3**
  （`--enable-gpl --enable-version3 --enable-static`）。
- SHA256：`ffmpeg.exe` `05F4251B…C2FC740`；`ffprobe.exe` `51E0780C…B158896B`（完整哈希可作为固定版本校验）。
- 测试时通过 `TOO_FFMPEG_DIR=C:\ffmpeg\bin` 验证 `EnvDir` 优先级；另用 PATH/临时目录单测覆盖文件系统布局顺序。

### 2.3 分发方式

**推荐（体积不限决策下）**：把官方静态构建的 `ffmpeg.exe`、`ffprobe.exe` 放到打包资源
`resources/ffmpeg/`，安装包增加约 **404.61 MiB**；运行时定位器直接命中，无需 PATH/额外安装。  
优点：单文件、无 DLL 依赖、版本可锁死；缺点：体积大、ffmpeg 子进程内存高（见 §4.3），且 GPLv3 需要分发合规
（源码/许可/书面报价等）；若产品闭源，应改用 LGPL 构建并移除 x264/x265 等 GPL 组件（仅解码 H.264/VP9/AV1/
ProRes 的 LGPL 构建通常可行，但需重新验证 libvpx/HEVC 支持）。

**可选（收体积）**：spike 实测的 BtbN `ffmpeg-master-latest-win64-gpl-shared` bin 最小解码集（去掉
`ffplay.exe`，保留 `ffmpeg.exe`/`ffprobe.exe`）：

| 文件 | MiB |
|---|---:|
| `avcodec-63.dll` | 117.26 |
| `avfilter-12.dll` | 36.41 |
| `avformat-63.dll` | 22.21 |
| `avdevice-63.dll` | 4.72 |
| `avutil-61.dll` | 2.92 |
| `swscale-10.dll` | 2.41 |
| `swresample-7.dll` | 0.72 |
| `ffmpeg.exe` | 0.55 |
| `ffprobe.exe` | 0.27 |
| **合计** | **187.21** |

该目录整体放入 `resources/ffmpeg/` 即可，定位器同样支持（exe 与 DLL 同目录或 `bin/`）。自裁剪静态构建
（只留 H.264/VP9 + MP4/WebM demux）spike 估计可到 50–80 MiB，但需要自建构建链，未在本层实施。

**版本固定**：建议把版本号/哈希写入打包配置与 `THIRD_PARTY.md`，启动时通过 `FfmpegTools::version()` 记录到诊断；
不要依赖 PATH 上的任意 ffmpeg（找不到资源时 PATH 只是兜底，版本不可控）。

---

## 3. 能力矩阵

### 3.1 容器/编码/alpha

| 素材 | 探测 | 缩略图 | 播放 | alpha | 本层实测 |
|---|---|---|---|---|---|
| H.264 MP4（8-bit 4:2:0） | ✅ | ✅ | ✅ | ❌ | 720p30 解码 306.9 fps；1080p60 呈递 60.08 fps；1440p30 30.09 fps；4K30 解码 18.9 fps / 呈递 16.3 fps |
| HEVC MP4（8-bit） | ✅ | ✅ | ✅ | ❌ | 720p30 解码 263.6 fps、呈递 30.4 fps（4K60 未实时） |
| VP9 WebM + alpha | ✅（tag） | ✅ | ✅ | ✅ | 720p30 解码 284.5 fps、呈递 29.89 fps，透明像素正确 |
| VP8 WebM + alpha | ✅（tag） | ✅ | ✅ | ✅ | 320×180 解码 2046 fps、呈递 35.8 fps（1 s 短窗），透明像素正确 |
| ProRes 4444 MOV + alpha | ✅（pix_fmt） | ✅ | ✅ | ✅ | 640×360 解码 849.5 fps、呈递 30.9 fps，透明/不透明像素正确 |
| AV1（MP4/MKV） | ✅（ffprobe 通用） | ✅（通用路径） | 未单独实测 | 视 pix_fmt | 运行时含 libdav1d/原生 AV1 解码器；spike 的 4K AV1 仅 7.7 fps（MF）/未走本层 |
| MKV/AVI/MOV 等容器 | ✅ | ✅ | 通用路径 | 视编码 | 容器/轨道由 ffmpeg demux；本层不特殊处理 |
| HDR / 10-bit | ✅ 元数据 | ✅ | ⚠️ | — | 统一 `format=rgba` 8-bit，无 tone mapping/颜色管理，HDR 会截断 |
| 音频 | ❌ | ❌ | ❌（`-an`） | — | 未解码、未播放、无音量/音画同步 |
| 硬件解码 | — | — | ⚠️ 可开 | — | `PlayerOptions.hwaccel` 可传 `d3d11va`；默认关闭（spike 实测 rawvideo 回读无收益） |

### 3.2 运维能力

| 能力 | 状态 |
|---|---|
| 本机盘/Unicode 路径 | ✅（集成测试 `透明 视频 测试.mp4`） |
| SMB / UNC 路径 | ✅（`X:\media-ffmpeg-test` 实测，见 §4.4） |
| seek | ✅ 帧精确（输入 `-ss` + 重启），代价 ~0.15–0.3 s |
| 暂停/播放 | ✅ UI 侧暂停；worker 因有界队列停止解码 |
| 循环 | ✅ 进程重启；循环间隙 = ffmpeg 重启（~0.15–0.3 s，末帧保持） |
| 丢帧策略 | ✅ 落后 >80 ms 且队列有更新帧则丢；队列空时呈递最新帧（慢解码不冻结） |
| 播放速率 | 仅 1.0x；无变速/倒放 |
| 字幕/多音轨/章节 | ❌ 只 `-map 0:v:0`，`-sn -dn -an` |
| 旋转元数据 | ⚠️ `-noautorotate` 固定关闭；probe 宽高与输出一致，竖屏视频不会自动转正（见 §6） |

---

## 4. 性能数据

### 4.1 纯解码基准（release，`--media-bench`，含 RGBA→ColorImage 转换）

| 输入 | 分辨率 | 帧数 | probe ms | open ms | 首帧 ms | 解码 fps | p50 / p95 ms | app WS / peak MiB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| H.264 720p30 | 1280×720 | 180 | 104.1 | 28.8 | 239.8 | **306.9** | 2.99 / 3.80 | 9.7 / 16.7 |
| H.264 1080p30 | 1920×1080 | 240 | 106.5 | 30.7 | 295.9 | **121.3** | 7.84 / 9.33 | 9.7 / 25.5 |
| H.264 1080p60 | 1920×1080 | 360 | 94.8 | 31.1 | 266.6 | **126.7** | 7.44 / 8.78 | 9.7 / 25.5 |
| H.264 1440p30 | 2560×1440 | 240 | 104.8 | 27.9 | 325.2 | **59.0** | 16.16 / 18.88 | 9.7 / 37.8 |
| H.264 4K30 | 3840×2160 | 120 | 114.5 | 39.2 | 480.0 | **18.9** | 51.25 / 58.27 | 26.6 / 90.0 |
| HEVC 720p30 | 1280×720 | 60 | 109.0 | 30.4 | 253.8 | **263.6** | 3.53 / 4.79 | 9.7 / 16.8 |
| VP9 alpha 720p | 1280×720 | 120 | 98.7 | 30.0 | 218.8 | **284.5** | 3.24 / 4.27 | 32.5 / 39.6 |
| VP8 alpha 320×180 | 320×180 | 30 | 87.1 | 29.7 | 190.5 | **2046.4** | 0.22 / 0.36 | 9.9 / 10.2 |
| ProRes 4444 640×360 | 640×360 | 60 | 96.5 | 28.7 | 212.2 | **849.5** | 0.94 / 1.60 | 33.4 / 34.4 |

- 表中 app WS 是基准进程本身（**不含** ffmpeg 子进程），用于说明本层队列/纹理开销；
- 与 spike 的 gpl-shared 结果对比：720p 279.9→306.9、1080p60 135.2→126.7、1440p 67.3→59.0、4K 18.6→18.9，
  同一量级；差异来自构建/量测窗口/ColorImage 转换。
- 4K30 低于实时（18.9 < 30）：窗口播放按 §1.2 晚帧策略以约 16 fps 呈递最新帧，不冻结；不适合作为 4K30 实时方案。

### 4.2 窗口播放（release，`--media-demo`，1280×800 窗口，3 s 稳定窗）

| 输入 | 呈递 fps | 解码 fps | dropped | 首帧启动 ms | app WS / peak MiB |
|---|---:|---:|---:|---:|---:|
| H.264 720p30 | **30.10** | 26.1 | 3 | 634.9 | 148.3 / 152.7 |
| H.264 1080p30 | **29.90** | 26.9 | 3 | 524.0 | 173.0 / 181.3 |
| H.264 1080p60 | **60.08** | 51.3 | 3 | 600.6 | 171.9 / 180.9 |
| H.264 1440p30 | **30.09** | 25.9 | 2 | 619.8 | 196.1 / 211.4 |
| H.264 4K30 | **16.31**（非实时） | 14.2 | 0 | 649.3 | 215.6 / 242.9 |
| VP9 alpha 720p | **29.89** | 25.7 | 3 | 527.9 | 151.8 / 152.8 |
| ProRes 4444 640×360 | **30.93** | 26.2 | 5 | 508.8 | 131.3 / 133.2 |
| H.264 320×180（基线） | 11.00 | 10.7 | 2 | 517.2 | 129.7 / 129.7 |

- 启动 ms 是 `VideoPlayer::open` 到首帧呈递的墙钟；包含 ffprobe（~0.1 s）、ffmpeg 启动（~0.03 s）、首帧解码
  （~0.2–0.5 s）和窗口/主题初始化（demo 独有）。spike 对应场景 0.67–0.87 s，本层快约 0.1–0.3 s。
- 窗口表的 `decode fps` 是 worker 已收帧 / 墙钟，受呈递节流（队列满就停）影响，**不是纯解码吞吐**；纯吞吐看 §4.1。
- 4K 的 `decode fps` 是测量窗内均值（含启动），bench 稳定值 18.9 fps；窗口只能约 16 fps。

### 4.3 内存（含 ffmpeg 子进程；3 s 稳定后 PowerShell 采样）

| 场景 | app WS MiB | ffmpeg 子进程 WS MiB | 合计 MiB |
|---|---:|---:|---:|
| 1080p60 | 182.5 | 275.0 | **457.5** |
| 1440p30 | 214.9 | 461.3 | **676.1** |
| 4K30 | 209.0 | 991.3 | **1200.3** |

Static 全功能 ffmpeg 子进程内存明显高于 spike 的 gpl-shared（1080p 237 MB）；这是“体积不限 + 官方全功能静态构建”
的直接代价。100 MB 内存目标在本媒体面下不成立（spike 已给出同结论）。

### 4.4 SMB（`X:` = `\\192.168.2.2\AI`）

| 项目 | 结果 |
|---|---|
| 复制 6.15 MiB（2 个小文件） | 0.069 s，**88.8 MB/s** |
| 1080p60 纯解码 | **112.5 fps**（本机盘 126.7，-11%）；probe 116.2 ms，首帧 291.9 ms |
| 1080p60 窗口播放 | **60.09 fps**，dropped 2，启动 543.6 ms，app WS 173.0 MiB |
| VP9 alpha 720p 窗口播放 | **30.02 fps**，dropped 4，启动 516.8 ms，alpha 正确 |

ffmpeg 直接以 SMB 路径为输入，无需先复制到本地；与 spike 的“SMB 不是阻碍”结论一致。

### 4.5 探测/缩略图

| 操作 | 实测（release） |
|---|---|
| `probe()`（VP9 alpha 720p，3 次） | 98.6 / 104.6 / 104.2 ms |
| `thumbnail()`（同素材 @500 ms，含内部 probe，3 次） | 229.8 / 230.7 / 230.4 ms |
| 首帧（bench，按素材） | 190.5–480.0 ms（小文件/ProRes 约 0.19–0.21 s，4K 0.48 s） |

`thumbnail` 每次独立 probe；批量场景可复用 `MediaProbe` + `thumbnail_with_tools` 省掉 ~0.1 s/张。
与 spike 的 249 ms（1080p CLI）同量级。

---

## 5. 用法、测试与回归

### 5.1 命令行

```powershell
# 演示（播放/暂停/seek/循环；状态行含 fps/分辨率/alpha/丢帧）
.\target\release\too-desktop-egui.exe --media-demo .\clip.mp4

# 取窗口截图 + JSON 统计（首帧后 3 s 自动退出；也可显式 --media-exit-secs）
.\target\release\too-desktop-egui.exe --media-demo .\alpha.webm --media-shot .\out\alpha.png

# 纯解码基准 JSON
.\target\release\too-desktop-egui.exe --media-bench .\clip-1080p60.mp4 --media-bench-frames 360

# 运行时覆盖（否则按 resources/ffmpeg → .runtime/ffmpeg → PATH 查找）
$env:TOO_FFMPEG_DIR = 'C:\ffmpeg\bin'
```

`--media-demo` 的自动退出会打印一行 `media-demo: {...}`，包含 `present_fps/decode_fps/dropped/startup_ms/
working_set_mib/...`；`--media-shot` 失败时退出码 3，文件不存在退出码 2，ffmpeg 打开失败退出码 3。

### 5.2 测试策略与结果

- **默认 `cargo test`（不 spawn）**：lib 194 passed / 2 ignored、bin 2 passed、`media_ffmpeg` 9→10 ignored；
  媒体相关纯测试覆盖：ffprobe JSON（H.264/VP9 tag/VP8 tag/ProRes/缺流/坏 JSON/时长回退/帧率回退）、
  定位顺序（env→packaged→runtime→PATH、`bin/`、半套工具）、缩略图参数/seek 夹取、
  showinfo PTS 解析、stderr 队列溢出、解码命令参数、`lookahead`/缩放/alpha 判定/ColorImage 转换。
- **集成测试（`#[ignore]`）**：`apps/desktop-egui/tests/media_ffmpeg.rs` 10 个用例，实测
  `cargo test --test media_ffmpeg -- --include-ignored --test-threads=1` → **10 passed / 5.02 s**：
  工具定位与版本、H.264/VP9/ProRes 探测、Unicode 路径、首帧/指定时刻缩略图与 alpha、缩放、
  PTS 帧序与循环、seek 重新锚定、VP9 alpha 像素、解码吞吐、probe/thumbnail 延迟。
  测试素材为 `tests/fixtures/` 的三个小文件（12 KiB MP4、138 KiB VP9 alpha、470 KiB ProRes 4444），自包含。
- **不要并发跑两个 cargo**：本机实测两个 `cargo test` 同时链接 `media_ffmpeg-*.exe` 会触发 LNK1104；
  这是共享 target 的互相干扰，不是媒体代码问题。DSH 下也建议 `TMP/TEMP=target\test-tmp\cargo-temp`
  （bundled SQLite 的 cl.exe 需要可写临时目录）。

### 5.3 像素基线回归（release，media 落地后）

| 检查 | 结果 |
|---|---|
| `--skia-card` | 差异 **912**（容差 0，验证像素 174666）；与既有基线一致（该卡按设计 exit 1） |
| `--skia-screen chat` | 5529 / 2,500,000 = 0.2212% PASS |
| `--skia-screen wardrobe` | 4055 / 2,500,000 = 0.1622% PASS |
| `--skia-screen show-editor` | 12773 / 2,500,000 = 0.5109% PASS |
| `--skia-screen creation-canvas` | 9485 / 2,500,000 = 0.3794% PASS |
| `--skia-screen settings-models` | 4711 / 2,500,000 = 0.1884% PASS |
| `--skia-screen settings-runtime` | 3943 / 2,500,000 = 0.1577% PASS（与改动前 0 差异） |
| `--skia-screen wizard / floating-ball / rps / music-mode` | 2603 / 2095 / 4508 / 4270，均 PASS |

媒体层没有接入现有屏幕路由，`media_demo` 是独立 eframe App，因此不影响 Skia 屏基线。
完整日志：`media-evidence/regression.txt`。

### 5.4 证据索引

- 性能矩阵：`media-evidence/bench-matrix.jsonl`
- 窗口演示：`media-evidence/demo-matrix.log`、`1080p60-demo.png`、`4k30-demo.png`
- alpha：`media-evidence/alpha-vp9-demo.png`、`alpha-vp8-demo.png`、`alpha-prores4444-demo.png`（棋盘格 = 透明）
- 其它编码：`media-evidence/hevc-720p-demo.png`；4K 晚帧策略：`4k30-demo.png`
- SMB：`media-evidence/smb-results.jsonl`
- 内存：`media-evidence/memory.txt`
- 集成测试：`media-evidence/integration-tests.log`
- 回归：`media-evidence/regression.txt`

---

## 6. 遗留与后续

1. **音频完全未实现**：`-an`，无音频解码、音量、音画同步；现有 Electron `<video>` 有音量/对白需求，需单独的音频路径
   （可先用 WASAPI + ffmpeg 音频管线，或保留媒体宿主）。
2. **编码/导出未实现**：现有 WebM VP9/VP8 + Opus 的 `MediaRecorder` 导出、裁剪/截帧 PNG 未在 Rust 侧重做；
   ffmpeg 可以补，但涉及编码参数、GPL、性能与任务取消。
3. **硬件解码未启用**：`PlayerOptions.hwaccel` 预留 `d3d11va`，但 rawvideo 回读会把帧拉回 CPU；spike 实测无收益。
   4K30/4K60 实时需要 GPU 零拷贝纹理或原生 D3D11 合成，不能靠本层 CLI 路径。
4. **4K30 不实时**（解码 18.9 fps、呈递 ~16 fps）；4K60/HEVC 4K60 未验证。内置 4K 素材占 17/238，仍要明确降级策略。
5. **seek/循环代价**：每次重启 ffmpeg 约 0.15–0.3 s，循环间隙末尾帧保持；无缝循环/多段连续播放需预热或双进程/内部
   `-stream_loop` 方案（会改变 PTS/时长语义，需要重新验证）。
6. **HDR/颜色管理/旋转**：统一 RGBA8，无 HDR tone mapping、颜色原色/范围转换策略；`-noautorotate` 使手机竖拍视频不会
   自动转正（probe 宽高与输出一致，避免尺寸错位）。需要产品确认后加旋转/色彩矩阵。
7. **探测/缩略图缓存**：每次 `thumbnail()` 都重新 probe；AssetService 接入时应缓存 `MediaProbe`、缩略图落盘并做
   in-flight 去重/取消。
8. **健壮性**：ffprobe/ffmpeg 无超时/取消（仅 seek/停止会杀进程）；损坏文件/网络中断会走 stderr 错误，但没有重试；
   SMB 断线时子进程可能长时间阻塞在 read（Drop 可杀，但 UI 无“正在加载”超时状态）。
9. **长路径/特殊路径**：Windows >260 字符路径、`\\?\` 前缀、文件名首尾空格未专项验证；ffmpeg 对 `\\?\` 支持有限。
10. **格式覆盖**：AV1/10-bit/HDR/字幕/多音轨/章节未在本层实测；HEVC 4K60、AV1 4K 需要真实素材与硬件路径。
11. **分发合规**：gyan.dev 9.0 full 为 GPLv3；随包分发需履行 GPL 源码/许可义务，闭源产品应改用 LGPL 构建并移除
    x264/x265 等 GPL 组件。最小集（187.21 MiB）仍是 GPL 构建；自裁剪 50–80 MiB 路线未实施。
12. **体积**：官方静态两文件 404.61 MiB（+ 应用本体）远超 50 MB 目标；本任务按“体积不限”接受，但产品打包需确认
    是否改为可选组件/首次下载。

---

## 7. 复现

```powershell
cd apps\desktop-egui
$env:SKIA_BINARIES_URL = 'file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
$tmp = Join-Path (Get-Location) 'target\test-tmp\cargo-temp'; New-Item -ItemType Directory -Force $tmp | Out-Null
$env:TMP = $tmp; $env:TEMP = $tmp

cargo test                     # 默认：不启动任何 ffmpeg/ffprobe
cargo fmt --check

# 媒体集成（启动真实子进程；CI 用 --include-ignored）
$env:TOO_FFMPEG_DIR = 'C:\ffmpeg\bin'
cargo test --test media_ffmpeg -- --include-ignored --test-threads=1
cargo build --release

# 演示 / 基准 / 回归
.\target\release\too-desktop-egui.exe --media-demo .\tests\fixtures\alpha-vp9-720p.webm --media-exit-secs 2 --media-shot out\alpha.png
.\target\release\too-desktop-egui.exe --media-bench .\out\media-fixtures\clip-1080p60.mp4 --media-bench-frames 360
.\target\release\too-desktop-egui.exe --skia-card out\card.png
```
