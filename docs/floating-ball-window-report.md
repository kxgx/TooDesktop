# 桌面悬浮球 · 真实独立窗口报告

> 实现：`apps/desktop-egui/src/floating_ball_window/`（新模块，约 2,250 行含单测）
> 接线：`src/main.rs`、`src/tray.rs`、`src/window.rs`、`src/lib.rs`、`Cargo.toml`
> 像素证据：`apps/desktop-egui/out/floating-ball-window/`
> 结论：**真实独立 Win32 分层窗口可创建/拖动/点击/右键菜单/记忆位置/降级不崩溃；
> `--floatball-shot` 与 `--skia-screen floating-ball` 的球区域裁剪 0 差异（4900/4900 同像素）；
> 12 屏 `--skia-screen` 输出逐字节不变、`--skia-card` 912、`cargo fmt --check` 0。**

---

## 1. 上游规格与行为对照

### 1.1 来源

- `apps/desktop/main/index.ts:578`：球窗口 `surfaceWindow({width:56,height:56,
  focusable:false,frame:false,thickFrame:false,transparent:true,resizable:false,
  skipTaskbar:true,hasShadow:false,show:false,title:'TooDesktop · 桌面互动'})`。
- `packages/core/interaction-geometry.ts`：默认右下 24px、归一化保存
  `(x/workArea.width-56, y/workArea.height-56)`、`clampBall` 越界夹取。
- `apps/desktop/main/interaction-launcher.ts`：独立窗口 + 主窗口互不影响；
  `drag-interaction` 以 4 CSS px 阈值区分点击/拖动；`showInactive` 不抢焦点；
  `SetShape` 只把球（圆行条带）纳入输入区域。
- `apps/desktop/renderer/src/interaction-surface.tsx`：`interaction-orb` 56×56 圆形；
  `drag-start/drag-end`；点击打开/关闭面板；`打开 TooDesktop` / `隐藏悬浮球`。
- `docs/ui-spec.md` §3.8：球/轨道环/品牌弧/人物图的像素规格；设置页
  `显示桌面悬浮球` / `拖动可调整位置，点击打开对话与互动。`。

### 1.2 对照表

| 行为 | 上游 Electron | 本实现 |
|---|---|---|
| 窗口 | 独立透明 `BrowserWindow`，`show:false` 后 `showInactive` | 独立 Win32 顶层窗口，`CreateWindowExW(WS_POPUP)` + `UpdateLayeredWindow`，`ShowWindow(SW_SHOWNOACTIVATE)` |
| 无边框 | `frame:false, thickFrame:false` | `WS_POPUP`，`WS_EX_TOOLWINDOW` |
| 透明 | `transparent:true` + 逐像素 alpha | `WS_EX_LAYERED` + `UpdateLayeredWindow(ULW_ALPHA)`，BGRA 预乘 |
| 置顶 | 原生 helper `attach-interaction` + 顶层 | `WS_EX_TOPMOST` + 每次显示 `SetWindowPos(HWND_TOPMOST)` |
| 任务栏 | `skipTaskbar:true` | `WS_EX_TOOLWINDOW` |
| 不抢焦点 | `focusable:false` | `WS_EX_NOACTIVATE` + `WM_MOUSEACTIVATE → MA_NOACTIVATE` |
| 输入范围 | `SetShape(interactionShape)` 的 56 行圆条带 | `SetWindowRgn` 的 `shape_rows(56,56)` 圆条带（实测 `GetWindowRgn` 类型 3 = COMPLEXREGION） |
| 尺寸 | create 参数 56×56 CSS；原生 attach 会为「球+面板」预留 400×548 并集 | **56×56 CSS 球本体**（100% DPI 实测 56×56；125% 目标 70×70）；面板窗口不在本移植内，见 §6 |
| 内容 | `interaction-orb` + 轨道环/品牌弧/人物图 | 同一套 Skia 指令（球底/人物图/轨道环/品牌弧）只画球，透明底 |
| 默认位置 | 工作区右下内缩 24 CSS | `resolve_ball(None)`：240 px→24 CSS，按 DPI 缩放 |
| 拖动 | 原生 helper 每刷新移动一次窗口；4 CSS px 阈值 | `SetCapture` + `GetCursorPos` 增量 + `SetWindowPos`；4×scale 阈值；`ReleaseCapture` 结束 |
| 位置记忆 | `saveBall` 归一化 + displayId 写 Store | 拖动结束/退出写 `interactionWidget.position`（同公式） |
| 点击 | 切换球面板开合 | 按任务要求：打开/唤回主窗口（复用托盘/二次启动的 `Restore+Visible+Focus` 路径） |
| 右键 | 无（上游没有右键菜单） | 任务扩展：Win32 原生菜单「隐藏悬浮球 / 打开主窗口 / ─ / 退出」 |
| 隐藏 | 面板底部「隐藏悬浮球」→ `enabled:false` | 右键菜单第一项 → `EnabledChanged(false)` → Store `enabled=false` |
| 主窗口关闭到托盘 | launcher 与主窗口独立，继续显示 | 实测：主窗口隐藏到托盘后球仍可见（`apps/desktop-egui/out/floating-ball-window/smoke/close-to-tray.log`） |
| 退出保存 | `before-quit` 保存状态 | `save_required_state` 先取线程最新归一化位置 → 写 Store → 停窗口线程 |
| 降级 | `failed()` → 通知主窗口，不创建球 | 窗口/分层/渲染失败 → `Unavailable(reason)`；不创建、不崩溃；设置面板显示原因 |

### 1.3 为什么最终窗口是 56×56 而不是 400×548

上游球窗口在 `create` 时是 56×56，随后原生 `attach-interaction` 为了「面板展开时
不拉伸透明 HWND」把它扩成球+面板并集（默认 1600×1000 下 400×548，球在并集内
(344,492)）。本移植没有第二个面板窗口，且任务要求「点击打开/唤回主窗口」而不是
展开面板，所以真实窗口按球本体 56×56 创建——`--floatball-shot` 的验收裁剪也正好是
`--skia-screen floating-ball` 中的球区域，而不是包含面板的并集。该选择在 §6 作为
偏差记录。

---

## 2. 实现

### 2.1 新模块 `floating_ball_window`

| 文件 | 职责 |
|---|---|
| `mod.rs` | 纯逻辑：尺寸/DPI、默认位置、saved position 解析、`clampBall`、归一化、圆命中、拖动阈值、可见性决策、右键菜单项、线程事件/状态、`--floatball-shot` |
| `render.rs` | 与 `floating_ball::draw_orb` 同一套 Skia 指令（平移到窗口原点）；Ganesh GPU 渲染；无 GPU 时 CPU raster；BGRA 预乘帧；屏幕裁剪/合成/差异 |
| `win.rs` | Win32 窗口线程：类注册、`CreateWindowExW`、`UpdateLayeredWindow`、DIB、`SetWindowRgn`、消息循环、拖动/菜单/DPI/显示器变化 |

默认测试不创建真实窗口；Win32 代码全部在 `src/win.rs` 且 `#[cfg(windows)]`。

### 2.2 窗口细节

- 窗口类 `TooDesktop.FloatingBall.v1`，标题逐字 `TooDesktop · 桌面互动`。
- 扩展样式实测 `0x8080088` = `WS_EX_LAYERED (0x80000)` + `WS_EX_TOOLWINDOW (0x80)`
  + `WS_EX_TOPMOST (0x8)` + `WS_EX_NOACTIVATE (0x8000000)`。
- 先 `UpdateLayeredWindow` 画好首帧、设好圆区域，再 `ShowWindow(SW_SHOWNOACTIVATE)`，
  避免黑框/抢焦点。
- 圆区域用 56/70/84 行条带 `CombineRgn`（与上游 `circleRows` 同公式），窗口外方角
  不接收点击。
- `WM_DPICHANGED / WM_DISPLAYCHANGE / WM_SETTINGCHANGE` → 自定义消息重排；
  `GetDpiForWindow` 重新计算 56 CSS 的物理尺寸，保持归一化位置。
- 所有命令（Show/Hide/Stop/Refresh）经 `PostMessageW` 投递；窗口未创建前命令先入队，
  线程创建后按序执行，避免首帧竞态。
- 退出由主窗口 `save_required_state` 调 `FloatBallHost::stop()`（PostMessage Stop +
  `DestroyWindow` + 消息循环退出）；最多等 1.5 s，超时脱离 join 由进程退出兜底。

### 2.3 拖动 / 位置

纯函数（有单测）：

- `ball_size_px(scale) = round(56×scale)`（1.0→56、1.25→70、1.5→84）。
- `default_ball(work,size,scale)`：右下 `24×scale`，夹进工作区。
- `resolve_ball(displays,saved,size,scale)`：
  saved.displayId 仍存在 → `work.x + round(norm.x×(work.width-size))`；
  否则主显示器右下默认位（与 `interactionBall` 一致）。
- `clamp_ball`：左/上含、右/下不含；与 `clampBall` 一致。
- `normalize_ball`：`(x-work.x)/(work.width-size)`，夹到 0..1；
  物理归一化与上游 DIP 归一化在等比缩放下数值相同。
- `drag_moved(dx,dy,scale)`：欧氏距离 > 4 CSS px；未超过仍是点击。
- 拖动期间每次移动只 `SetWindowPos`，不重绘；`SetCapture` 保证移出窗口后仍收
  `WM_MOUSEMOVE`/`WM_LBUTTONUP`；结束后写一次 Store。
- 退出兜底：线程在每次移动时更新 `latest` 归一化值，主窗口退出时取回写盘
  （即使正在拖动中退出也不丢最后位置）。

### 2.4 点击 / 右键 / 可见性

- 左键按下→释放且位移 ≤ 阈值：`FloatBallEvent::OpenMainWindow`；主窗口执行
  `Minimized(false) + Visible(true) + Focus`（与托盘/二次启动同一路径，实测把
  最小化主窗口唤回）。
- 右键：原生 `TrackPopupMenu`（`TPM_RETURNCMD|TPM_RIGHTBUTTON|TPM_NONOTIFY`）。
  菜单打开时实测出现 `#32768` 菜单窗口（`menu_windows=1`）。
  - 第一项：`隐藏悬浮球` → 隐藏窗口 + `enabled=false` 写 Store + 托盘文案变
    `显示悬浮球`；再次显示由托盘/F1 设置切换。
  - 第二项 `打开主窗口`、第三项 `退出`（走主窗口 `begin_exit`）。
- Store 字段 `interactionWidget.enabled/position`：
  - 启动读设置；`enabled=false` 且无 `--floatball-show` → 不创建窗口（实测只有主窗口）；
  - `--floatball-show` 仅本次强制显示，不覆盖 `enabled`（冒烟；用户手动切换后
    `force_show` 解除并写回设置）；
  - 托盘菜单新增动态项「显示/隐藏悬浮球」→ `TrayAction::ToggleFloatBall`；
  - 主窗口 F1 开发面板 + 「设置 · 悬浮球」小窗提供同一开关、状态与位置。
- 关闭主窗口到托盘：只隐藏主窗口，不停止球线程（上游 launcher 独立）；实测托盘
  `Ready` 时 `WM_CLOSE` 主窗口后 `main_visible=false`、`ball_visible=true`、进程存活。
- 退出：保存位置/开关 → 移除托盘 → 停止球线程 → 关闭主窗口。

### 2.5 降级与设置状态

- 任一步失败（`CreateWindowExW`、`SetWindowRgn`、`UpdateLayeredWindow`、GPU/raster
  渲染、显示器枚举）→ 线程发 `Unavailable(reason)` 后退出；主窗口不 panic、不创建球。
- `FloatBallStatus` 七态：`Disabled / Starting / Running / Hidden / Unavailable / Stopped`，
  在 F1 开发面板与「设置 · 悬浮球」小窗展示（`summary()` 含尺寸、位置、显示器、
  hwnd 或具体失败原因）。
- 环境降级没有物理模拟（无 RDP/无 WGL 的机器），由失败分支 + 单测覆盖；真实窗口冒烟
  走的是完整成功路径。

### 2.6 CLI

```text
--floatball-shot <png>   离屏渲染球窗口透明帧（70×70 @1.25x）；同尺寸裁剪
                         --skia-screen floating-ball 的球区域（1900,1150 起）并逐像素比较；
                         另写 <stem>-screen.png / <stem>-composited.png / <stem>-diff.png
--floatball-show         交互模式真实创建独立悬浮球窗口（强制显示，冒烟）
--floatball-exit-secs <秒> 与 --floatball-show 联用，到点自动退出（冒烟证据用）
```

`--floatball-shot` 在单实例锁/eframe/托盘之前处理，不创建任何窗口；
`--floatball-show` 加入一次性模式豁免，避免与常驻实例抢单实例锁。
既有 `--skia-screen / --skia-card / --screenshot / --screen / --media-*` 行为不变。

---

## 3. 像素验收

### 3.1 方法

`--floatball-shot`：

1. 用 Ganesh/GL 在 70×70（56 CSS @1.25）透明 surface 上只画球（同一套
   `draw_orb` 指令、同一 `Painter` DPI、同一 `RGB_H`/contrast=1/gamma=0 props）；
2. 用同一 GPU 画 2000×1250 `floating_ball::draw` 整屏（与 `--skia-screen` 同一函数），
   在设备像素 `(1900,1150)` 裁 70×70；
3. 透明窗口帧按 `--shell` 底色合成。合成严格按 Skia 预乘 8 位取整：
   `round(src·a/255) + round(bg·(255−a)/255)`；直接按直通色一次取整会产生 80 px /
   max 1 的舍入残差，已修正；
4. 容差 0 逐像素比较，写热力图。

### 3.2 结果

| 项 | 数值 |
|---|---|
| 窗口帧 | 70×70 RGBA，透明背景 |
| 合成帧 vs 屏幕裁剪 | **差异 0 / 4900（0.0000%），最大通道差 0，包围盒无** |
| 不透明帧（同一 Skia 路径）vs 屏幕裁剪 | **0 px**（区分合成舍入） |
| `floatball-window-composited.png` SHA-256 | `C1CF98B7…9489AE09` |
| `floatball-window-screen.png` SHA-256 | `C1CF98B7…9489AE09`（与合成帧逐字节相同） |
| 透明窗口帧 SHA-256 | `3973A023…E44455` |
| `--skia-screen floating-ball` SHA-256 | `D2967CF7…9376F7`（与改动前基线完全相同） |

证据：`apps/desktop-egui/out/floating-ball-window/floatball-window.png`、
`floatball-window-screen.png`、`floatball-window-composited.png`、
`floatball-window-diff.png`、`shot.out.txt`、`pixel-evidence.txt`。

### 3.3 既有基线

- `--skia-screen` 12 屏全部与改动前逐字节相同（表见
  `apps/desktop-egui/out/floating-ball-window/skia-screen-sha256.txt`）：

| 屏 | SHA-256 | 与基线一致 |
|---|---|---|
| chat | FE02E6C4…0EFC43 | 是 |
| wardrobe | AD805932…81326C | 是 |
| show-editor | 13775FC1…B9AD782 | 是 |
| creation-canvas | 65C585DE…1C0FA2 | 是 |
| settings-models | E7E40ADF…A7DF63 | 是 |
| settings-runtime | 6532ACDE…7FC690 | 是 |
| wizard | 784FA038…2D919A | 是 |
| floating-ball | D2967CF7…9376F7 | 是 |
| rps | 2997C14E…47CE9A | 是 |
| music-mode | 134E7E4D…83A99C | 是 |
| wallpaper-library | 24C7AFA1…35AB0 | 是 |
| task-center | 95C812F0…4FA45 | 是 |

- `--skia-card`：**912 / 174,666**（已接受基线 912，未退化；exit 0）。
- `--screenshot --screen floating-ball`：SHA-256 与 `--skia-screen floating-ball`
  完全相同（`D2967CF7…9376F7`），证明截图通道未受本改动影响。
- `--screenshot --screen chat` 与 `--skia-screen chat` 仅 **2 px / max 1** 通道舍入差
  （chat 基线本身没有 screenshot 逐字节基线；本改动不触碰截图/绘制路径，
  仅新增交互模式字段与 UI，故不影响一次性截图模式）。

---

## 4. 真实窗口冒烟

环境：Windows 11、2 台显示器（工作区 2560×1440 @100%）、NVIDIA RTX 4070 Ti SUPER；
真实窗口测试数据目录为 `target/fbw-smoke-data-*` 副本；
托盘/关闭到托盘测试用 `%TEMP%\fbw-tray-smoke\too-desktop-egui.exe` 副本（Medium IL，
托盘图标成功注册）。

### 4.1 窗口属性（debug 构建，`apps/desktop-egui/out/floating-ball-window/smoke/window-report.json`）

```text
class = TooDesktop.FloatingBall.v1
title = TooDesktop · 桌面互动 (17 chars)
rect  = 2480,1360 56×56
ex    = 0x8080088  (LAYERED | TOOLWINDOW | TOPMOST | NOACTIVATE)
region_type = 3    (COMPLEXREGION：圆条带输入区域)
visible = true
```

桌面截图（透明角透出桌面壁纸）：`apps/desktop-egui/out/floating-ball-window/smoke/ball-desktop.png`
（56×56；球圆、轨道环、品牌弧、人物图均正确，方角为桌面）。

![真实独立悬浮球窗口（桌面取色 56×56）](../apps/desktop-egui/out/floating-ball-window/smoke/ball-desktop.png)

### 4.2 行为结果

| 动作 | 结果 |
|---|---|
| 启动/显示首帧 | 球 hwnd ≠ 前台窗口（`ball_is_foreground=False`）；无用户输入 |
| 主窗口最小化后左键点击球 | `iconic=false, visible=true`，主窗口被唤回 |
| 按住球拖动 (-120,-90) | 窗口 2480,1360 → 2360,1270 |
| 拖动结束 | 日志 `归一化=(0.94249,0.91467)`，Store 写入同值 |
| 右键球 | 枚举到 1 个 `#32768` 菜单窗口；前台=球 hwnd |
| 菜单第一项（Down+Enter） | 球 `visible=false`；日志 `enabled=false`；主窗口仍可见 |
| 用同一数据目录重启 + `--floatball-show` | 球恢复到 **2360,1270**（位置记忆） |
| 同一数据目录、`enabled=false`、不带 `--floatball-show` | 进程只有主窗口，无球窗口 |
| 主窗口 `WM_CLOSE`（托盘 Ready） | 主窗口隐藏、球仍可见、进程存活（关闭到托盘保留） |
| `--floatball-exit-secs` 到点 | 保存设置/位置、停止球线程、移除托盘、退出码 0 |

日志：`apps/desktop-egui/out/floating-ball-window/smoke/window-smoke.log`、
`close-to-tray.log`、`position-memory.log`、`disabled-no-window.log`、`focus-check.txt`。

---

## 5. 测试 / 格式 / 构建

- `cargo test --lib`：**589 passed / 0 failed / 10 ignored**（8.90 s，最终一轮）。
  首轮全量并行运行时 `logic::api::tests::body_limit_is_exactly_64_kibibytes`
  （与本任务无关的 API 测试）曾因响应体为空失败；单独重跑该测试与随后全量均通过，
  按既有并行测试偶发处理，如实记录。
  本模块新增 **12** 个纯逻辑单测（尺寸/默认位/saved 显示器/夹取/归一化往返/
  圆命中/拖动阈值/可见性矩阵/右键菜单/圆条带/状态文案）。默认不创建真实窗口。
- `cargo test --lib floating_ball_window::`：12 passed。
- `cargo fmt --check`：**0 diff**。
- `cargo check --release --bin too-desktop-egui`：通过；`cargo build --release` 通过。
- 测试环境：`TEMP/TMP=target/av-temp`；沿用现有 `target/` 构建（测试二进制实际可运行，
  未被安全软件拦截，因此未触发新 `CARGO_TARGET_DIR` 方案；该约束的备用命令已记录在
  本节）。

---

## 6. 偏差与遗留

1. **窗口尺寸 56×56 vs 上游并集 400×548**：上游为面板预留透明并集；本移植没有第二个
   面板窗口，点击按任务要求打开主窗口，所以只创建球本体 56×56。若后续接入真实面板
   窗口，可按 `interactionWindow()` 扩为并集，`floating_ball_window` 的尺寸常量与
   `--floatball-shot` 裁剪需同步调整。
2. **点击语义**：任务要求点击打开/唤回主窗口；上游是切换球面板。这里没有面板，
   行为按任务执行；底部「打开 TooDesktop」/「隐藏悬浮球」像素屏内容未接入真实窗口。
3. **设置页**：上游「设置 → 悬浮球」页在本移植中尚未逐像素迁移（只有像素导航项）。
   本实现的开关/状态在 F1 开发面板与主窗口内「设置 · 悬浮球」egui 小窗提供，
   读写的是同一 `interactionWidget.enabled/position`。
4. **displayId 格式**：上游 Electron 用数字显示器 id；本实现用
   `MONITORINFOEXW.szDevice`（如 `\\.\DISPLAY7`）。同一应用内位置记忆正确；
   与 Electron 原版共用 Store 时，原版会因 id 不匹配回退默认位（本实现读原版数字 id
   同理）。需要跨栈严格互读时应改成同一 HMONITOR/索引编码。
5. **可见性门控**：上游还要求有装扮/音乐邀请、且不在 preparing/running/restoring；
   本移植没有桌面演出运行时，可见性只由 `enabled && 环境可用 && 未退出` 决定。
6. **动画/状态**：球处于静态 idle（轨道环+品牌弧）；hover/active scale、状态环、
   播放态旋转、语音电平未接入（与像素屏默认态一致）。
7. **托盘菜单扩展**：上游托盘 4 项；本实现多一个动态「显示/隐藏悬浮球」项。
   托盘图标/菜单文案的既有 4 项顺序与逐字文案未变（单测仍锁 4 项模板）。
8. **右键菜单是扩展**：上游没有右键菜单；本实现用 Win32 原生菜单。右键菜单打开时
   `SetForegroundWindow` 会让球成为前台窗口（用户主动交互；不是显示时抢焦点）。
9. **降级未物理模拟**：没有 RDP/无 WGL 机器可复现；失败路径由代码分支与
   `Unavailable` 状态单测覆盖，真实冒烟为成功路径。
10. **125% 运行时 DPI 未实机冒烟**：本机显示器 100%，真实窗口实测 56×56；125% 只在
    离屏 `--floatball-shot`（70×70）验证。`adopt_geometry` 在显示前无条件
    `SetWindowPos` 最终几何，避免系统 DPI 猜测与实际显示器 DPI 不一致时窗口尺寸不更新。
11. **`--floatball-exit-secs`** 是为冒烟新增的诊断参数（不属于上游），仅与
    `--floatball-show` 联用。

---

## 7. 变更文件与复现命令

新增：

- `apps/desktop-egui/src/floating_ball_window/mod.rs`
- `apps/desktop-egui/src/floating_ball_window/render.rs`
- `apps/desktop-egui/src/floating_ball_window/win.rs`
- `docs/floating-ball-window-report.md`

修改：

- `apps/desktop-egui/src/lib.rs`（注册模块）
- `apps/desktop-egui/src/main.rs`（CLI、ShellApp 字段/启动/事件/设置 UI/退出）
- `apps/desktop-egui/src/tray.rs`（`ToggleFloatBall` + 动态菜单项 + 单测）
- `apps/desktop-egui/src/window.rs`（一次性模式豁免新 CLI）
- `apps/desktop-egui/Cargo.toml`（`windows-sys` 增加 `Win32_UI_HiDpi`、
  `Win32_UI_Input_KeyboardAndMouse` 两个 feature；无新 crate）

复现：

```powershell
cd apps/desktop-egui
$env:SKIA_BINARIES_URL = 'file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
$env:TEMP = (Resolve-Path 'target\av-temp').Path
$env:TMP = $env:TEMP

cargo build --release --bin too-desktop-egui
cargo test --lib
cargo fmt --check

# 像素验收（0 差异）
.\target\release\too-desktop-egui.exe --floatball-shot out\floating-ball-window\floatball-window.png

# 真实窗口（自动退出冒烟）
$env:TOO_DATA_DIR = (Resolve-Path 'target\fbw-smoke-data').Path
.\target\release\too-desktop-egui.exe --floatball-show --floatball-exit-secs 8
```

证据目录：`apps/desktop-egui/out/floating-ball-window/`。
> **时效说明**：本报告完成于 `deacdb1` 前后；其后 `d55042d` 修复了捕获模块的 DPI 状态污染与成果排序，最终实测 lib **630 passed**、全仓 **657 passed**（本报告 §5 的 589 为当时快照）。
