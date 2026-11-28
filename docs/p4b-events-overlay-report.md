# P4b 演出协调器 + 透明 alpha 视频覆盖层报告

> 日期：2026-11-28（logic-p4b，DSH 子代理）
> 工作目录：`C:\Users\26959\文档\部署测试\TooDesktop-Rust`
> 范围：`apps/desktop-egui/src/overlay.rs`、`logic/events.rs`、`overlay_demo.rs`、`events_demo.rs`、
> `main.rs`/`lib.rs`/`logic/mod.rs` 的演示接线、`Cargo.toml` 的 `winit` 直接依赖，以及 `docs/`。
> **未改** `packages/**`、工作流、`native/**`、`too-core`、屏幕绘制代码、Store DDL/schema；
> 未做 Git 操作；未改 P4a 的 `logic/{native,playback,lively}.rs` 与 `logic/desktop.rs` 内容。

---

## 1. 先看结论

| 项 | 结果 |
|---|---|
| EventCoordinator 移植 | `publish` / `trigger_revision` / `trigger_spec` / `tick` / `stop`，`preparing → running → idle/failed` 状态机；事件从 Store `revisions` **只读**读取 |
| 时间线 v2 | `show-desktop` / `restore-windows` / `hide-icons` / `show-icons` / `icons-fall` / `force-field` / `window-*` / `mouse-sequence` 全类型解析、稳定排序、跨度计算、约束校验、逐 tick 动作序列 |
| 透明覆盖窗口 | **winit 第二窗口**：无边框、不激活、不占任务栏、置顶、`WS_EX_LAYERED` + `UpdateLayeredWindow` 逐像素 alpha；点击穿透可运行时切换 |
| 视频/渲染 | `VideoPlayer`（VP9/VP8/ProRes alpha）驱动；Skia raster（BGRA8888 Premul）绘制 + letterbox + 鼠标提示 → DIB → 分层窗口，alpha 保留 |
| 多屏/窗口矩形 | 物理像素显示器枚举（含负数副屏/工作区）、工作区/浮动/显式矩形三种摆放、`contain`/`cover`、归一化鼠标 → 物理坐标；纯函数单测 15 个 |
| 演示 | `--overlay-demo <视频>`（透明窗口 + 桌面合成截图/对比）；`--events-demo`（从 Store 读已发布演出跑完整时间线） |
| 音乐/猜拳接线点 | `TriggerKind::{Music,Rps}`、`MusicPresentation/MusicPulse`、`RpsPresentation/RpsState`、`Overlay::{music_pulse,rps_state}`、`Coordinator::{music_pulse,rps_state}`；游戏模式禁止桌面动作（`invalid_game`） |
| 默认测试 | **`cargo test` 全绿**：lib **296 passed / 4 ignored / 0 failed** + bin 2 passed；13 个媒体/素材集成用例 `#[ignore]`；其中 P4b 新增 28 个（27 默认 + 1 ignored）；`cargo fmt --check` 通过 |
| 真实 alpha 实测 | `#[ignore]` 透明窗口 + VP9 alpha 实测通过：覆盖区域 **20.05% 像素变化**（视频）、**79.95% 保持不变**（透明区透出桌面）；alpha 帧透明占比 80.0% |
| 像素基线 | `--skia-card` = **912**（容差 0，与既有基线一致）；10 屏离屏回归全部 PASS，差异像素与 P3/P4a 逐项相同（见 §4.5） |
| 遗留 | 原生桌面代理（图标动画/窗口编排/鼠标注入）、GPU/DComp 覆盖合成、音频、片段间空档等，见 §6 |

---

## 2. 实现

### 2.1 `src/logic/events.rs` — EventCoordinator / 时间线

| 能力 | 实现要点 |
|---|---|
| 事件规格 | `EventSpec::parse(&Value)`：duration 500–30000ms、actions ≤ 64、fit `contain/cover`、旧版单 `assetId` 自动展开成一个 `videoClips`；保留原始 JSON（P5 的几何/物理字段原样可用） |
| 动作解析 | `Action::{parse,span_ms,mouse_frame}`；`ActionKind` 覆盖 `timeline-v2` 全部 13 种；`trackId/staggerMs/bounds/points` 保留；同时间按发布数组顺序执行（`sorted_actions` 稳定排序） |
| 约束（与 TS 对齐） | 动作必须在时长内、duration ≥200/≤10000（鼠标仅下限 200）、力场/窗口移动/图标动画不越界；窗口时间线必须恰好一次 `window-open` 且在最先、`window-close` 最后；鼠标片段不重叠、首点 `ms=0/buttons=0`、末点松开、末点 ≤ 片段时长、时刻单调、单段 ≤2048 点、全场 ≤4096 点 |
| 时间线推进 | `TimelineRunner::advance(ms)` 单调夹取；跨过动作起点即产生命令（同一 tick 内保持顺序）；鼠标片段在每个 tick 生成插值帧（含左键框选），跨段补 `MouseEnd/MouseStart`；到 `durationMs` 产生 `Finished` |
| 命令 | `ActionCommand::{ShowDesktop,RestoreWindows,HideIcons,ShowIcons,IconsFall,ForceField,Window,MouseStart,MouseFrame,MouseEnd,Finished}`；窗口归一化 bounds 映射到物理工作区（`WindowBounds::to_physical`） |
| 覆盖层抽象 | `Overlay`（play/close/load_clip/set_mouse/set_click_through/music_pulse/rps_state/screenshot）、`OverlayFactory`、`OverlayRequest`（spec/clips/window/desktop bounds/music/game）、默认 `VideoOverlayFactory`（透明窗口 + VideoPlayer） |
| 桌面副作用端口 | `DesktopHost`（`handle`/`finish`）；默认 `LoggingDesktopHost` 只记录；`WindowsDesktopHost` 真正最小化/恢复其它应用窗口（仅 `--events-demo-control-desktop` 启用） |
| 协调器 | `Coordinator::{publish,trigger_revision,trigger_spec,tick,tick_now,stop,elapsed_ms,set_click_through,overlay_window,screenshot,dispatched}`；`busy` 拒绝并发；`reveal_desktop` 注入 `show-desktop@0` 或返回 `timeline_limit`；猜拳 + 桌面动作返回 `invalid_game`；状态 `EventState`（phase/kind/name/revisionId/durationMs/currentMs/error/outcome）可直接 JSON 化 |
| Store 只读 | `trigger_revision` 走 `Store::revision(id)`（`revisions` 表）→ `resolve_clip_sources` 走 `Store::asset_path`；不写草稿/发布/桌面状态。`publish` 只是 `Store::publish` 的薄包装，演示不调用。注：`Store::open` 与 P2/P3 的读取路径一致会确保 schema/建表（`INSERT OR REPLACE meta.schema`），但本任务不写 `revisions`/`drafts`/`desktop-playback:v1` 任何行 |

### 2.2 `src/overlay.rs` — 透明 alpha 覆盖窗口

| 能力 | 实现要点 |
|---|---|
| 第二窗口 | `winit` 0.30（与 eframe 同版本，直接依赖）在专用线程建窗口：`decorations(false)`、`resizable(false)`、`active(false)`、`skip_taskbar(true)`、`WindowLevel::AlwaysOnTop`；`EventLoopBuilderExtWindows::any_thread` 允许窗口线程独立消息循环 |
| 逐像素 alpha | Win32 样式 `WS_EX_LAYERED \| WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE`；每帧 `UpdateLayeredWindow(..., ULW_ALPHA, AC_SRC_OVER/AC_SRC_ALPHA)` 提交 32 位 BGRA **premultiplied** DIB。透明区域不绘制，桌面/壁纸/其它窗口原样透出 |
| Skia 渲染 | Skia raster surface（`BGRA8888`/`Premul`）：`clear(TRANSPARENT)` → 视频帧（`RGBA8888/Premul`）按 `contain/cover` 绘制 → 鼠标十字/框选 → `readPixels` 写入 `CreateDIBSection` 内存。选择 raster 而非 Ganesh：`wrap_backend_render_target` 绑定 GL 帧缓冲，而分层窗口必须提交 CPU 位图；GPU 零拷贝需要 DirectComposition（§6） |
| 播放 | `VideoPlayer::{open_with_tools,tick,status}`；`looping/start_ms/max_width` 透传；`OverlayHandle::{set_click_through,set_mouse,load_video,screenshot,stop,wait}` 跨线程命令 |
| 窗口/裁剪 | `PhysicalRect`（负坐标/并集/交集/夹取）；`OverlayPlacement::{WorkArea,Floating{width,margin,anchor},Rect}`；`plan_overlay_rect` 计算窗口 + 内容矩形；`fit_content` 的 `contain/cover`；显式矩形夹到虚拟桌面 |
| 多屏 | `enumerate_monitors`（`EnumDisplayMonitors` + `MONITORINFOEXW`，按 x/y 稳定排序）；完整边界与工作区，主屏标记；`monitor_at` 支持负坐标缝隙回退最近中心 |
| 鼠标映射 | `normalized_to_screen`（归一化 0..1 → 物理像素，支持负原点/越界夹取）；`MouseOverlay::from_normalized`（光标 + 框选） |
| 证据 | `capture_screen_rect`（`BitBlt(GetDC(NULL))` 桌面合成像素 → PNG）；`alpha_stats`（透明/不透明/半透明/可见包围盒）；`compare_captures`（覆盖前后差异）；`OverlayReport`/`ScreenshotReport` JSON |
| 退出 | `play_for` 自动退出、`Stop` 命令、Esc/窗口关闭；退出前自动截桌面合成图 + 带 alpha 当前帧 PNG（straight alpha） |

### 2.3 演示入口

```powershell
# 透明覆盖窗口播放 alpha 视频（480×270 浮动在副屏右上，点击穿透，2s 后退出）
too-desktop-egui.exe --overlay-demo .\tests\fixtures\alpha-vp9-720p.webm `
  --overlay-width 480 --overlay-margin 40 --overlay-exit-secs 2 `
  --overlay-baseline-shot ..\..\docs\media-evidence\overlay-demo-before.png `
  --overlay-shot ..\..\docs\media-evidence\overlay-demo-composed.png

# 从 Store revisions 读取一场已发布演出并跑完整时间线（默认只记录桌面动作）
too-desktop-egui.exe --events-demo --events-demo-data-dir .\target\p4b-events-demo-data `
  --events-demo-shot ..\..\docs\media-evidence\events-demo-composed.png
```

`--overlay-rect x,y,w,h`（物理像素，允许负数）可替代浮动布局；`--overlay-screen n` 选择显示器；
`--overlay-click-through off` 让窗口接收点击（猜拳操作面板的接线基础）；`--overlay-fit cover`
切换裁剪方式。`--events-demo-control-desktop` 才真正执行 `show-desktop/restore-windows`。

---

## 3. 与 TS/Electron 的对应与差异

| TS/Electron | P4b Rust | 说明 |
|---|---|---|
| `EventCoordinator.trigger` 20s 准备/34s 恢复守护、native JSON-lines | `Coordinator::{trigger_revision,stop}` + `DesktopHost` | 原生协议/守护进程属 P4a `NativeClient`/P4 后续；P4b 只做显示基础与时间线执行 |
| Electron `BrowserWindow` transparent + `setIgnoreMouseEvents` | winit 第二窗口 + `WS_EX_LAYERED`/`WS_EX_TRANSPARENT` | 分层窗口逐像素 alpha 更直接；置顶而非挂 WorkerW（真实演出需要桌面子窗口，属原生代理） |
| renderer `<video>` | `VideoPlayer`（ffmpeg） | 无 Chromium；VP9/VP8/ProRes alpha 已由媒体层验证 |
| overlay DOM 图标/鼠标合成 | 覆盖层只画视频帧 + 鼠标提示 | 图标掉落/力场/窗口编排的视觉合成属 P5（`animation`/`rigid-scene`）与原生桌面代理 |
| `MusicPulse`/`RpsState` 事件 | `Overlay::{music_pulse,rps_state}` + `Coordinator` 转发 | 只在对应模式转发，避免事件模式收到游戏状态 |
| `revealDesktop` 注入 show-desktop | 同语义（`timeline_limit`/动作上限） | 已单测 |
| `publish`（Store 写 revisions） | `Coordinator::publish` 薄包装 | 演示只读；发布仍由 Store P2 事务负责 |

---

## 4. 测试

### 4.1 默认 `cargo test`（不 spawn、不开窗）

- `cargo test`（最终树，默认目标目录）：lib **296 passed / 4 ignored / 0 failed**；bin 2 passed；
  素材/媒体集成 13 个 `#[ignore]`；doc-tests 0。无 warning。
- P4b 新增 **28** 个用例：
  - `logic::events::tests` 13 个：稳定排序/旧版单素材、未知类型/越界、鼠标契约（首末点/单调/重叠/点数）、窗口时间线顺序、鼠标插值与框选、动作命令序列（同时间顺序/Finished）、图标跨度、窗口 bounds 物理映射、`reveal_desktop` 注入、`invalid_game`、完整时间线（fake overlay/host）、busy/stop、音乐/猜拳转发隔离。
  - `overlay::tests` 15 个（14 默认 + 1 ignored）：负坐标多屏并集、主屏/点查询、浮动布局/夹取/宽高比、工作区 letterbox、cover 裁剪、显式矩形夹取、归一化鼠标映射（负原点）、alpha 统计、覆盖前后差异、矩形 helper、配置默认值。
- `cargo fmt --check`：通过（0 diff）。
- 无子进程/无窗口：默认测试只跑纯函数，不启动 ffmpeg、不创建窗口。

### 4.2 `#[ignore]` 真实透明窗口 + alpha 视频

```powershell
cargo test --lib overlay_alpha_composites_on_desktop -- --ignored --nocapture
```

实测（2026-11-28，VP9 alpha 720p，480×270 窗口，主屏右上）：

| 指标 | 数值 |
|---|---|
| 结果 | **1 passed / 0 failed / 1.92 s** |
| 覆盖窗口 | 480×270 @ (2040, 88)，显示器 `\\.\DISPLAY7`，点击穿透 on |
| 呈递 | 29 帧，22.1 fps（测试只等 0.9s 采样） |
| 桌面合成差异 | **changed 25,989 / 129,600 = 20.05%**（视频区域）／**unchanged 79.95%**（透明区域） |
| 帧 alpha | transparent **80.0%**、opaque 19.3%、translucent 0.8%；可见包围盒 181×181 |
| 证据 | `docs/media-evidence/overlay-alpha-before.png`、`overlay-alpha-composed.png`、`overlay-alpha-live.png`、`overlay-alpha-live-frame.png` |

`overlay-alpha-composed.png` 中渐变球为覆盖层视频，球外桌面图标/壁纸与 `overlay-alpha-before.png`
逐像素一致（窗口矩形内 79.95% 像素未变），证明透明区没有黑底/色块；`overlay-alpha-live-frame.png`
是带 straight alpha 的当前帧（PNG alpha 通道 80% 透明）。

### 4.3 `--overlay-demo` 实拍

```text
[overlay-demo] 显示器 2 台（主屏 \\.\DISPLAY7），窗口 480x270+2040+88，视频 1280x720 vp9
overlay-demo: {"alpha":{"transparentRatio":0.7995,"opaqueRatio":0.1922,"translucentRatio":0.0083},
"changedPixels":25981,"changedRatio":0.2005,"unchangedRatio":0.7995,"meanDelta":64.41,
"codec":"vp9","has_alpha":true,"frames_presented":61,"present_fps":29.72,"window":{...}}
```

证据：`overlay-demo-before.png`（覆盖前）、`overlay-demo-composed.png`（覆盖后）、
`overlay-demo-composed-frame.png`（带 alpha 帧）、`overlay-demo.log`。release 下 61 帧 / 2 s，
呈递 29.72 fps（720p alpha 源 30 fps）。

### 4.4 `--events-demo` 完整时间线

对 scratch Store（`target/p4b-events-demo-data`，从空库复制 schema 后由测试脚本注入 1 个 alpha
素材 + 1 个 revision；**不改主库**）运行：

```text
[events-demo] 选择「P4b 内置演示：透明覆盖层」修订 536d098b-…（rev 1，5 个动作，1 段视频，4000 ms）
events-demo: {"actions":5,"clips":1,"currentMs":4000.0,"durationMs":4000,"phase":"idle",
"outcome":"completed","window":{"height":1392,"width":2560,"x":0,"y":48},"error":null}
```

5 个动作（show-desktop@0 → hide-icons@1000 → mouse-sequence@1800–2600 → show-icons@3000 →
restore-windows@3600）全部派发，媒体时间到 4000ms 后进入 `completed/idle`。`controlDesktop:false`
时不触碰用户窗口；`events-demo-composed.png`（2560×1392）显示视频覆盖在真实应用窗口之上、
透明区透出应用界面。日志：`events-demo.log`。

### 4.5 构建/像素基线（release，最终树）

| 检查 | 结果 |
|---|---|
| `--skia-card` | 差异 **912** / 174,666（容差 0，与基线一致；工具按设计 exit 1） |
| `--skia-screen chat` | 5529 / 2,500,000 = **0.2212%** PASS |
| `--skia-screen wardrobe` | 4055 / 2,500,000 = **0.1622%** PASS |
| `--skia-screen show-editor` | 12773 / 2,500,000 = **0.5109%** PASS |
| `--skia-screen creation-canvas` | 9485 / 2,500,000 = **0.3794%** PASS |
| `--skia-screen settings-models` | 4711 / 2,500,000 = **0.1884%** PASS |
| `--skia-screen settings-runtime` | 3943 / 2,500,000 = **0.1577%** PASS |
| `--skia-screen wizard` | 2603 / 2,500,000 = **0.1041%** PASS |
| `--skia-screen floating-ball` | 2095 / 2,500,000 = **0.0838%** PASS |
| `--skia-screen rps` | 4508 / 2,500,000 = **0.1803%** PASS |
| `--skia-screen music-mode` | 4270 / 2,500,000 = **0.1708%** PASS |

- 10 屏差异像素与 `docs/media-ffmpeg-report.md` §5.3 的数值**逐项相同**（P4a 报告同值），
  说明 P4b 没有接入屏幕绘制/未动 Skia 屏代码。
- release exe：**37,537,792 字节**，SHA-256 `9783829478BACA7ACE1E08F9AA05C8246E073A269055A8C1F350B72E7105A8A3`。
- 日志：`docs/media-evidence/p4b-baseline.log`；离屏 PNG/热力图：`apps/desktop-egui/out/p4b-baseline/`。

---

## 5. 复现

```powershell
cd apps\desktop-egui
$env:SKIA_BINARIES_URL = 'file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
$tmp = Join-Path (Get-Location) 'target\test-tmp\cargo-temp'; New-Item -ItemType Directory -Force $tmp | Out-Null
$env:TMP = $tmp; $env:TEMP = $tmp

cargo fmt --check
cargo test                    # 默认：lib 296 passed / 4 ignored + bin 2，不 spawn
cargo test --lib overlay_alpha_composites_on_desktop -- --ignored --nocapture   # 真实桌面/alpha
cargo build --release
.\target\release\too-desktop-egui.exe --overlay-demo .\tests\fixtures\alpha-vp9-720p.webm --overlay-exit-secs 2 --overlay-shot ..\..\docs\media-evidence\overlay-demo-composed.png
.\target\release\too-desktop-egui.exe --events-demo --events-demo-data-dir .\target\p4b-events-demo-data
```

> 本机并发代理共用 `target/` 时出现过指纹串扰（另一代理的隔离目录复用同一目标目录，
> cargo 把相对 dep-info 解析到当前源码，导致 `fresh` 复用旧编译产物）。本次证据先在
> `CARGO_TARGET_DIR=target\p4b-verify` 独立目标目录验证；收尾时删除
> `target/debug/build/too-desktop-egui/` 的陈旧构建目录后，默认 `cargo test`/`cargo fmt --check`
> 在最终共享树上同样全绿。P4a 复核时如遇同类“已修用例仍失败”，优先清掉该 build 目录再跑。

---

## 6. 遗留与后续

1. **原生桌面代理**：`show-desktop/restore-windows` 已可真正执行（opt-in），但图标显隐/掉落、
   “此电脑”窗口动作、鼠标 SendInput 仍需原生进程（P4a `NativeClient`/P5 协议）；当前以
   `DesktopHost` 端口隔离，端口签名已按动作序列设计。
2. **覆盖层合成层级**：P4b 用 `WS_EX_LAYERED + UpdateLayeredWindow` 置顶；真实演出要求窗口挂在
   WorkerW/桌面子窗口且不置顶（`timeline-v2` §31），需原生 `attach-wallpaper` 之后切换窗口宿主。
   当前演示证明 alpha 桌面合成正确，但并不声称已完成 WorkerW 挂载。
3. **GPU 零拷贝**：分层窗口提交 CPU 位图，1080p60 每帧有一次 Skia 光栅 + memcpy；`readPixels`
   在窗口线程完成。若要 4K/HDR 或更低 CPU，需要 DirectComposition/D3D11 swap chain（或
   `WS_EX_NOREDIRECTIONBITMAP`）路径，属后续性能项。
4. **音频**：媒体层 `-an`，音量/对白仍未实现；音乐模式只接线 `music_pulse`，不驱动音频。
5. **多片段/空档**：`VideoOverlayFactory` 首帧用第一段视频；第一段 `atMs>0` 时会提前显示首帧，
   片段之间空档沿用上一帧（与 TS `gapFill: hold` 一致，但 `black` 未实现）。切段会重启 ffmpeg
   （约 0.15–0.3 s），事件演示只含单段。
6. **猜拳操作面板**：`set_click_through` 与 `RpsPresentation` 接线点已就绪，但独立的可交互面板
   窗口（`rps-controls`）与显示器断开检测在 P4a/RPS UI 侧完成。
7. **多覆盖层/并发**：Coordinator 单会话互斥；同时开多个覆盖窗口（猜拳主/控制面板）需把
   `OverlayFactory` 扩展为多窗口句柄列表。
8. **DPI/显示器变化**：物理坐标已按 Per-Monitor V2 处理，但演出中显示器断开/分辨率变化未监听
   （TS 会结束猜拳）；后续在窗口线程注册 winit monitor 事件并在变化时 `stop`。
9. **截图依赖交互桌面**：`BitBlt(GetDC(NULL))` 在锁屏/服务会话会返回黑屏；`#[ignore]` 用例需
   在交互桌面上执行（本机 2 屏 150% 缩放通过）。
10. **像素基线**：P4b 只新增独立窗口/演示入口，不接入屏幕绘制；验证卡与 10 屏结果应保持原值。

---

## 7. 证据索引

| 内容 | 路径 |
|---|---|
| 透明 alpha 覆盖前/后 | `docs/media-evidence/overlay-alpha-before.png`、`overlay-alpha-composed.png` |
| 透明 alpha 实拍/当前帧 | `docs/media-evidence/overlay-alpha-live.png`、`overlay-alpha-live-frame.png` |
| `--overlay-demo` 证据 | `docs/media-evidence/overlay-demo-before.png`、`overlay-demo-composed.png`、`overlay-demo-composed-frame.png`、`overlay-demo.log` |
| `--events-demo` 证据 | `docs/media-evidence/events-demo-composed.png`、`events-demo-composed-frame.png`、`events-demo.log` |
| 复现脚本/数据 | `apps/desktop-egui/target/p4b-events-demo-data/`（scratch Store；不提交、不碰主库） |
