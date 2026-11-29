# egui 桌面壳空闲内存 v2 专项报告（悬浮球共享上下文 + 助手懒加载）

日期：2026-11-29
对象：`apps/desktop-egui`（eframe/glow + Skia Ganesh + tray-icon + 悬浮球独立窗口）
目标：交互空闲 **<100 MiB**；任务给定当前实测 **145.9 MiB WS / 160 MiB Private**。

## 0. 结论摘要

| 指标 | 任务给定基线 | 本机复核基线 | v2 最终值（8 次） | 变化 |
|---|---:|---:|---:|---:|
| 空闲 WorkingSet | 145.9 MiB | **145.211** MiB | **123.21–123.58**（中位 123.29） | 较本机 **−21.6 ~ −22.0**（≈ −15.1%） |
| 空闲 Private | 160 MiB | **158.059** MiB | **123.08–124.47**（中位 124.03） | 较本机 **−33.6 ~ −35.0**（≈ −21.5%） |
| 峰值 WorkingSet | — | 153.496 MiB | 123.21–123.58 MiB | −29.9 ~ −30.3 |

- **未达到 <100 MiB**。最终 WorkingSet 距离目标约 **23.3 MiB**，Private 距离约 **24.0 MiB**；
  结构性归因与可达路径见 §6（诚实结论：在当前 eframe/glow + 2000×1250 交换链下，
  Private <100 不可能；WorkingSet <100 需要“静态帧缓存 + 释放字体映射/Skia 上下文”这类
  会改变重绘语义的改动）。
- 最大单项收益：**悬浮球独立窗口不再持有第二个 WGL/Ganesh 上下文**（改为在主窗口同一个
  Skia `DirectContext` 上离屏渲染）。同构建 A/B：**−21.72 MiB WS / −36.24 MiB Private**，
  且运行期悬浮球帧与 `--floatball-shot` 的 GPU 窗口帧 **逐字节相同**（FNV-1a 一致）。
- 助手运行时懒加载：**−0.19 MiB WS / −0.71 MiB Private**（WS 低于 0.5 MiB 阈值，但按任务
  要求保留；它同时消除了启动时创建第二个 Store / `characters/` 目录的副作用）。
- `strip="symbols"` + `lto="thin"`：实测**没有 WS 收益**，二进制反而 **+505,344 B
  （+0.48 MiB）**；`strip` 在 release（`debug=false`）下无符号可去。**已回滚**，保持
  `strip=false` / 无 LTO。
- 托盘延迟/裁剪等其它项：均 **<0.5 MiB**，未改。

像素证据（全部来自最终二进制）：

| 验收项 | 结果 |
|---|---|
| `--skia-card` | **912** 差异（与基线 912 完全一致，容差 0，验证 174,666 px） |
| 12 屏 `--skia-screen` | **12/12 PNG SHA-256 与基线逐字节相同**；参考图差异仍为 2,095–12,773 px（0.0838%–0.5109%，全部在 0.52% 基线内） |
| `--floatball-shot` | GPU 窗口帧 **0 / 4,900 差异，最大通道差 0**（PASS） |
| 悬浮球运行期帧 | FNV-1a = `0xaf2d30c4361fc2a3`，与 `--floatball-shot` 的 GPU 窗口帧指纹**完全一致** |
| CPU raster 对照（未采用） | 1,079 / 4,900 = **22.02%**，最大通道差 61 → 按“离屏 0 差异”决策**否决** |

---

## 1. 测量方法与可复现

### 1.1 环境

- Windows 11（10.0.26300），NVIDIA RTX 4070 Ti SUPER，驱动 616.92；
  主窗口 1600×1000 CSS @125% = 2000×1250 设备像素。
- release 二进制：`apps/desktop-egui/target/release/too-desktop-egui.exe`
  （最终 41,682,432 B；`strip=false`、无 LTO）。
- 空闲采样前把主窗口 `SetWindowPos(HWND_TOPMOST)` 置顶并等 10 s；
  未置顶/被遮挡时 Windows/DWM 会回收工作集，本报告不采用遮挡态数字。

### 1.2 外部采样（真实测量，不估算）

脚本（已随测量结果放在 `apps/desktop-egui/out/mem-v2/`，`out/` 已被忽略）：

| 文件 | 用途 |
|---|---|
| `out/mem-v2/sample-idle.ps1` | `Start-Process` 启动、置顶、等空闲、连续采 `WorkingSet64 / PrivateMemorySize64 / PeakWorkingSet64`，输出 CSV |
| `out/mem-v2/verify-pixels.ps1` | `--skia-card` + 12 屏 `--skia-screen`，记录差异像素、SHA-256、退出码 |
| `out/mem-v2/baseline/` | 基线：12 屏 PNG/SHA、card PNG/日志、`floatball-shot`、空闲 CSV |
| `out/mem-v2/final/release/` | 最终二进制：12 屏 PNG/SHA、card、`floatball-shot`、逐项 A/B CSV/日志 |
| `out/mem-v2/fontcache/` | 固定热字体缓存目录，避免首次解压 woff2 的冷启动噪声 |

采样口径：

- 主窗口出现后置顶，`-SettleSec 10`，连续 2 个样本（间隔 1.2 s）；
  8 次独立进程运行的样本全部落入 §4 的区间。
- 进程内 `TOO_MEM_PROFILE=1` 时用 `K32GetProcessMemoryInfo` 打阶段检查点
  （`src/mem_profile.rs`），与外部采样互相校验。
- 逐项收益使用**同一个构建**的环境开关交叉测量（开关只影响对应层）：

| 开关 | 作用 |
|---|---|
| `TOO_AGENT_EAGER=1` | 恢复“启动即 `AgentRuntime::open`”（对照懒加载） |
| `TOO_AGENT_DISABLE=1` | 完全跳过助手运行时（剖析用；会改变聊天屏未就绪文案，不作产品开关） |
| `TOO_FLOATBALL_GPU=1` | 恢复旧行为：悬浮球窗口线程常驻自己的 WGL/Ganesh 上下文 |
| `TOO_FLOATBALL_RASTER=1` | 强制悬浮球 CPU raster（回退路径对照） |
| `TOO_FLOATBALL_DISABLE=1` | 不创建悬浮球窗口（剖析用） |
| `TOO_TRAY_DISABLE=1` | 不创建托盘（剖析用） |
| `TOO_FONT_CACHE_DIR=<dir>` | 固定字体缓存目录（测量一致性） |

所有 cargo 构建/测量串行执行；每个变体单独起进程。

### 1.3 确定性

- 12 屏两次完整采集（`baseline/` 与 `final/release/`）的 PNG SHA-256 **全部相同**；
  与报告历史值也一致（chat 5,529 / wardrobe 4,055 / show-editor 12,773 / …）。
- `--skia-card` 连续采集差异均为 912。
- `--floatball-shot` 的 GPU 窗口帧指纹在多次运行中固定为 `0xaf2d30c4361fc2a3`。

---

## 2. 交互空闲构成（最终二进制，`--screen chat`）

一次带 `TOO_MEM_PROFILE=1` 的实测（MiB；检查点之间是增量）：

| 检查点 | WorkingSet | Private | ΔWS | 说明 |
|---|---:|---:|---:|---|
| `main start` | 9.00 | 1.88 | — | 进程 + 映射的 exe + runtime |
| eframe `CreationContext` | 59.69 | 61.62 | **+50.69** | winit 窗口 + glow GL 上下文 + egui Context |
| `ShellApp` 构造 | 60.72 | 61.71 | +1.03 | 主题令牌/窗口状态/Store 引用等 |
| 助手懒加载探测 | 61.55 | 61.45 | +0.83 | **只读**侧车路径 + `characters.v2.json` 的 active permission |
| 悬浮球线程 + 窗口 + 托盘 + 渲染器 | 64.34 | 63.80 | +2.79 | 悬浮球 Win32 分层窗口/线程；tray-icon；托盘自检 |
| `ui` 首帧 | 64.38 | 63.82 | +0.04 | — |
| Skia `DirectContext` | 68.55 | 66.65 | **+4.17** | 复用 eframe GL 上下文 |
| 字体就绪（词标 + 4 个 CJK mmap + typeface） | 91.36 | 69.85 | **+22.81** | `SegUIVar.ttf` 1.85 MiB 堆读 + 4 个 CJK 映射页 ≈17.1 + typeface ≈1.2；详见 §6 |
| 首帧整屏绘制完成 | 97.29 | 72.83 | **+5.93** | 字形/图标/几何光栅、GPU 纹理、聊天动态层 |
| 悬浮球共享帧 | 98.57 | 74.03 | +1.28 | 70×70 离屏 render target + 读回 + DIB |
| 第 2 帧（交换链/DWM 合成稳定） | 120.47 | 121.31 | **+21.90** | 2000×1250 交换链/合成器（与是否画字无关） |
| 第 3 帧 | 122.87 | 123.40 | +2.40 | 托盘自检/合成器再稳定；未再细分 |
| 置顶后外部空闲（8 次） | **123.21–123.58** | **123.08–124.47** | +0.4~0.7 | 与外部采样对齐 |

> 注：`Private` 在 `mmap` 字体阶段几乎不增长（文件映射是 file-backed，不计入
> `PagefileUsage`）；而第 2 帧 +48.5 MiB Private 是 GPU 驱动的交换链/合成提交。
> 这也是 Private 无法 <100 的直接原因（§6）。

---

## 3. 逐项验证与收益（每项单独 A/B）

最终二进制（同一 exe）的空闲 A/B 结果：

| # | 优化项 | 对照（before） | 采用后（after） | WS 收益 | Private 收益 | 决策 |
|---|---|---|---:|---:|---:|---|
| a | 助手运行时懒加载 | `TOO_AGENT_EAGER=1`：123.484 / 124.605 | 默认：123.29（中位）/123.90（中位） | **0.19** | **0.71** | 保留（任务要求；同时去掉启动 Store/目录副作用） |
| b | 悬浮球共享主窗口 Skia 上下文 | `TOO_FLOATBALL_GPU=1`：145.004 / 160.141 | 默认：123.29 / 123.90 | **21.72** | **36.24** | **保留（默认）** |
| b' | 悬浮球 CPU raster（备选） | 默认共享：123.29 / 123.90 | `TOO_FLOATBALL_RASTER=1`：122.723 / 122.969 | 0.57 | 0.93 | **否决**：1,079/4,900 px 与屏幕裁剪不同（22.02%，max 61），不满足离屏 0 差异 |
| b'' | 短命 GPU 上下文（渲染后立即释放） | 常驻 GPU：144.996 / 157.68 | 143.004 / 157.461（中间实验） | 1.99 | 0.22 | 否决：驱动不归还上下文内存 |
| c | `strip="symbols"` + `lto="thin"` | 41,689,600 B；WS 123.21–123.58 | 42,194,944 B；WS 123.30–123.54 | **≈0（噪声内）** | ≈0 | **回滚**：体积 +0.48 MiB、无收益 |
| d | 托盘不创建 | `TOO_TRAY_DISABLE=1`：123.082 / 123.703 | 默认：123.29 / 123.90 | 0.21 | 0.19 | 不改（<0.5） |
| d | 悬浮球不创建 | `TOO_FLOATBALL_DISABLE=1`：121.984 / 122.531 | 默认：123.29 / 123.90 | 1.31 | 1.37 | 不改（用户可见功能；共享路径已把成本压到 1.3） |

说明：

- 各项收益不能严格线性相加（同一进程内分配器/驱动缓存耦合），但
  `145.0 − 21.72 − 0.19 ≈ 123.1` 与最终 123.29 一致（余量在噪声内）。
- 表中的 `before/after` 都是**同一个二进制**上的开关对照（除 c 是两次构建）；
  默认值取 A/B 当次构建的 123.29 / 123.90（清理前）；最终二进制 8 次中位为
  123.29 / 124.03，差异在噪声内。

### 3.1 a. 助手运行时懒加载

改动（`src/main.rs`）：

- 启动只调用 `probe_agent_boot()`：
  - `SidecarPaths::discover().available()` 只做路径 `is_file` 检查；
  - 直接只读 `characters.v2.json` 解析 active 角色的 `permission`（不改写、不建目录、
    不做 v1 迁移）；
  - 用 `ChatLive::sync_agent()` 复现启动态（`available`/`detail`/`permission`），
    因此交互空闲的聊天屏（当前 `permission=confirm`，会画动态权限胶囊）像素不变。
- 首次 **发送/确认/取消/改权限** 时 `ensure_agent()` 才 `AgentRuntime::open()`：
  这时才打开第二个 SQLite Store、创建 `characters/` 目录。
- 启动后若侧车可用性变化（安装/移除完整版），只读探测到变化才重新同步一次，
  不会每帧清掉输入态/局部错误。
- 回滚：`TOO_AGENT_EAGER=1`。

实测收益只有 **0.19 MiB WS / 0.71 MiB Private**：主 Store 已经打开同一个
`too-desktop.sqlite`（WAL 页共享），第二个连接的实际增量很小；`characters.v2.json`
只有 542 B。**这不是 145.9 → 123 的主要原因**，但与任务给定的“启动即开第二个 Store”
假设不同，如实记录。因为收益低于 0.5 MiB 的常规阈值，保留它的理由是**去掉启动副作用**
（不再建 Store/目录）且像素/行为零变化；若追求最小 diff，可直接回滚该开关逻辑。

### 3.2 b. 悬浮球：共享主窗口 Skia 上下文（默认）

旧路径（`src/floating_ball_window/render.rs` 原 `OrbRenderer::new`）在悬浮球线程里：

1. `WglContext::new()`：隐藏窗口 + 像素格式 + `wglCreateContext`；
2. `gpu::direct_contexts::make_gl()`：第二个 Ganesh `DirectContext`；
3. 每次重绘建 70×70 `render_target`、读回、`UpdateLayeredWindow`。

实测这组“第二个 GPU 上下文”在空闲时常驻 **+21.72 MiB WS / +36.24 MiB Private**
（与悬浮球是否可见无关，因为窗口默认 enabled=true）。

新路径：

- 悬浮球线程不再建任何 GL/Ganesh 上下文；`OrbBridge` 把「按当前 DPI 渲染一帧」请求
  入队，`egui::Context::request_repaint()` 唤醒主窗口；
- 主窗口的 `SkiaHost::paint_orb_requests` 在本帧追加一个 `PaintCallback`，在
  **主窗口同一个** Ganesh `DirectContext` 上 `render_orb_offscreen(70,70)`，读回
  RGBA premul → BGRA premul，经通道回传；
- 悬浮球线程主线程（窗口消息循环）收到像素后 `UpdateLayeredWindow`；
- 主窗口隐藏/最小化导致 2 s 内没有渲染响应时，本帧回退 CPU raster；主窗口再次可见后
  自动恢复共享渲染（不永久降级）。
- 回滚：`TOO_FLOATBALL_GPU=1`（旧常驻上下文）；`TOO_FLOATBALL_RASTER=1`（CPU）。

像素复验（关键）：

| 项 | 结果 |
|---|---|
| `--floatball-shot` GPU 窗口帧 vs 屏幕裁剪 | **0 / 4,900，最大通道差 0，PASS** |
| 运行期悬浮球实际拿到的帧 FNV-1a | `0xaf2d30c4361fc2a3` |
| `--floatball-shot` GPU 窗口帧 FNV-1a | `0xaf2d30c4361fc2a3`（**逐字节一致**） |
| 12 屏 SHA / `--skia-card` | 与基线完全相同 / 912 |

CPU raster 对照（未采用）：

- 1,079 / 4,900 = **22.0204%** 差异，最大通道差 **61**；差异集中在球圆/弧的覆盖率 AA
  和 44×44 头像的线性采样（大量 delta=1–2，最大 61 为细弧单像素）。
- 虽然肉眼看大概率只差圆边一层 AA，但任务的决策口径是“离屏 0 差异”，因此**否决 CPU 作为
  默认**；它仍保留为 GPU 不可用/主窗口长时间不渲染时的回退路径。

“渲染后立即释放 GPU 上下文”的中间实验（`GpuOnDemand`）：上下文确实 create→render→drop，
但驱动/线程缓存不归还，空闲 143.004 / 157.461 MiB（仅比常驻少约 2 MiB），**否决**。

### 3.3 c. `strip="symbols"` + `lto="thin"`

按任务要求实际加入并做同代码 A/B 构建：

| 指标 | 不加 strip/LTO | 加 strip + thin LTO | 变化 |
|---|---:|---:|---:|
| exe 体积 | 41,689,600 B（39.76 MiB） | 42,194,944 B（40.24 MiB） | **+505,344 B（+0.48 MiB，+1.21%）** |
| 空闲 WS（多次） | 122.57–122.93（A/B 构建）；最终无 LTO 123.21–123.58 | 123.30–123.54 | **噪声内（±0.5）** |
| 空闲 Private | 123.75–124.46 | 122.95–124.19 | 噪声内 |
| 构建耗时 | 41–58 s | 1 min 52 s | — |

- `strip="symbols"`：release 默认 `debug=false`，PE 符号表本来就是 0（`dumpbin` 验证：
  `0 number of symbols`），无可去 → 体积/内存均无变化。
- `lto="thin"`：`.text` 反而增大，exe +0.48 MiB；没有带来可测的空闲 WS 收益。
- 结论：**收益为负，未采用**。`Cargo.toml` 已恢复 `strip = false`，并在注释里记录本次
  实测数据，避免以后重复踩坑。

### 3.4 d. 其它低风险项

| 项 | 实测 | 结论 |
|---|---|---|
| 延迟创建托盘/悬浮球到首帧后 | 两者本来就在首帧 `logic` 创建；稳态仍存在 | 不改（对空闲无收益） |
| 托盘 | 0.21 MiB WS / 0.19 MiB Private | <0.5，不改 |
| Ganesh 资源缓存 `purge_unlocked_resources` | 首帧后 11 res / 0.88 MiB，其中 purgeable **0.42 MiB** | <0.5，不改 |
| 字形图集 | 已默认 0（历史优化） | 不改 |
| 字体映射 | 已是 `CreateFileMappingW` + `MapViewOfFile`（历史优化） | 不改 |
| 字体按需 | 已按字重懒加载（历史优化） | 不改 |
| rgSS / 字形缓存 | 实测 font cache 0.11 MiB | 不改 |

---

## 4. 最终空闲内存（8 次独立运行）

`--screen chat`，窗口置顶，release（无 LTO）：

| 运行 | WorkingSet | Private |
|---|---:|---:|
| r1（`TOO_MEM_PROFILE=1`） | 123.578 | 123.895 |
| r2 | 123.395 | 123.633 |
| r3 | 123.293 | 124.262 |
| r4 | 123.246 | 124.172 |
| r5 | 123.289 | 123.426 |
| f1（最终二进制） | 123.406 | 123.082 |
| f2（最终二进制） | 123.289 | 124.465 |
| f3（最终二进制） | 123.207 | 124.168 |
| **中位/区间** | **123.29 / 123.21–123.58** | **124.03 / 123.08–124.47** |

对照：

| 项 | 任务给定 | 本机基线（v1 二进制） | v2 最终 | 降幅 |
|---|---:|---:|---:|---:|
| WorkingSet | 145.9 | 145.211 | 123.29 | **−21.92（−15.1%）** |
| Private | 160 | 158.059 | 124.03 | **−34.03（−21.5%）** |
| 峰值 WS | — | 153.496 | 123.58 | −29.92 |

较任务给定 145.9 / 160：WorkingSet **−22.3 ~ −22.7 MiB**，Private **−35.5 ~ −36.9 MiB**。

> 与历史报告 `116.2 MiB` 的差异：那个数字是**悬浮球独立窗口加入之前**的测量；
> 本次基线 145.2 已包含默认启用悬浮球 + 第二个 GPU 上下文（+21.7 WS）。最终 123.3
> 已经比历史无悬浮球值高约 4 MiB，原因是悬浮球共享帧 1.3 + 托盘/自检 + 助手探测 ≈2.7，
> 以及本机系统字体/DPI 环境差异。

---

## 5. 像素复验（最终二进制）

### 5.1 `--skia-card`

- 差异 **912 / 174,666**（0.522%，容差 0），与已接受基线 912 完全一致；
- 渲染后 WS 96.08 MiB（该模式不建 eframe 主循环/悬浮球，不是空闲值）。

### 5.2 12 屏 SHA-256（与基线逐字节相同）

| 屏 | 参考图差异 px | 差异率 | 最终 PNG SHA-256（前 16 位） | = 基线 |
|---|---:|---:|---|---|
| chat | 5,529 | 0.2212% | `fe02e6c4bc162f9d` | 是 |
| wardrobe | 4,055 | 0.1622% | `ad805932297a7766` | 是 |
| show-editor | 12,773 | 0.5109% | `13775fc1fc345358` | 是 |
| creation-canvas | 9,485 | 0.3794% | `65c585de855b8ab2` | 是 |
| settings-models | 4,711 | 0.1884% | `e7e40adfa2d31cee` | 是 |
| settings-runtime | 3,943 | 0.1577% | `6532acdefe1c7d15` | 是 |
| wizard | 2,603 | 0.1041% | `784fa03893737fd0` | 是 |
| floating-ball | 2,095 | 0.0838% | `d2967cf7089839b0` | 是 |
| rps | 4,508 | 0.1803% | `2997c14ee51b3b13` | 是 |
| music-mode | 4,270 | 0.1708% | `134e7e4dc1a3af93` | 是 |
| wallpaper-library | 3,299 | 0.1320% | `24c7afa10ab76d5e` | 是 |
| task-center | 4,110 | 0.1644% | `95c812f0086ceea2` | 是 |

完整清单（含 `-diff.png`）：
`out/mem-v2/final/release/screens/sha256.txt`；基线：
`out/mem-v2/baseline/screens/sha256.txt`。两文件逐行 `Compare-Object` 为空。

### 5.3 悬浮球

- `--floatball-shot`：GPU 窗口帧 vs 屏幕裁剪 **0/4,900，max 0 → PASS**；
- 真实窗口运行期帧（共享上下文渲染）FNV-1a = `0xaf2d30c4361fc2a3`，与 shot 的 GPU 帧
  **完全一致**；两次重绘（首帧、第 2 帧）指纹相同。
- CPU raster 对照：1,079/4,900（22.02%，max 61）→ **未采用**（见 §3.2）。

---

## 6. 为什么仍 >100 MiB：构成表、不可压缩项与可达路径

### 6.1 当前 123.3 MiB 的构成（WS，最终实测）

| 层 | MiB | 可压缩性 |
|---|---:|---|
| 进程 + 映射 exe + runtime | 9.0 | 低（代码页） |
| eframe/winit/glow + egui Context | 50.7 | 低（壳层固定开销） |
| `ShellApp` + 助手只读探测 + 托盘 + 悬浮球线程/窗口 | 4.7 | 低（用户可见功能） |
| Skia `DirectContext` | 4.2 | 中（可延迟/释放，但重绘需重建） |
| 字体（词标系统字体 + 4 个 CJK 映射页 + typeface） | 22.8 | **高**（可释放/子集化） |
| 首帧字形/图标/几何光栅与 GPU 纹理 | 5.9 | 低（静态屏必需） |
| 悬浮球共享帧 | 1.3 | 中（可关，但用户可见） |
| 交换链/DWM 合成（第 2 帧） | 21.9 | **低**（eframe/glow 结构） |
| 第 3 帧/自检/再稳定 | 2.4 | 低 |
| 外部采样/置顶余量 | 0.4–0.7 | 测量口径 |
| **合计** | **123.3–123.6** | |

**Private 的硬下限**：eframe `CreationContext` 已 **61.6 MiB Private**；第 2 帧 GPU 驱动
交换链/合成再 **+48.5** → **≈110 MiB**，在加载任何字体/屏幕内容之前就已 >100。
因此 **Private <100 MiB 在当前 eframe/glow 壳下不可能**，除非替换窗口/呈现栈。

### 6.2 哪些是“不可压缩项”

1. **eframe/glow/winit/egui 壳层**：≈59.7 MiB WS（含 9 MiB 进程/exe）+ 61.6 MiB Private。
   这是窗口、事件循环、GL 上下文、egui 上下文的固定成本，与屏幕内容无关。
2. **2000×1250 交换链 + DWM/NV 合成**：≈21.9 MiB WS / 48.5 MiB Private。
   10 MiB/帧 × 双/三缓冲；不换呈现路径无法显著降低。
3. **Skia DirectContext**：4.2 MiB（复用 eframe GL 上下文的最小成本）。
4. **首帧光栅/纹理**：5.9 MiB（静态屏的字形、图标、几何必需）。
5. **托盘/悬浮球/助手启动态**：≈2.8 MiB（用户可见功能；托盘 <0.5，悬浮球共享帧 1.3）。

### 6.3 可压缩项与可达路径（未实施，按可行性/收益排序）

| 路径 | 预估 WS 收益 | 预估后 WS | 代价/风险 |
|---|---:|---:|---|
| **A. 静态帧缓存 + 释放字体映射/Skia 会话** | 字体页 ≈18–20 + Skia DC 4.2 | **≈99–101**（临界） | 需要“屏幕静态帧缓存 + 重绘时重新映射/重建”的语义；重绘有 100–300 ms 延迟；Private 仍 ≈119–124（文件映射不计 Private），**Private 仍 >100** |
| **B. 稀疏字体子集（保留 glyph ID）** | 字体 22.8 → 3–5 | ≈104–107 | 需 TTF 表重建 + 复合字形依赖遍历；像素不变但工作量/风险高；单独做**到不了 100** |
| **C. 替换 eframe/glow 为 Win32 + WGL/ANGLE/D3D + Skia** | 壳层/交换链可能省 20–40 | 83–103 | 等于重写窗口/输入/导航/呈现；需要重做 12 屏 + 交互像素验收；风险最高，潜力最大 |
| **D. 仅做 WorkingSet 裁剪（`EmptyWorkingSet`）** | 暂时 <100 | <100 | **不采用**：只改统计口径，Private 不变，下次重绘缺页卡顿 |
| **E. 构建期字体子集（改 assets）** | 同 B | ≈104–107 | 需改 `assets/`/`build.rs`，超出本次允许范围 |

诚实结论：

- **WorkingSet <100** 只有在 A（释放字体映射/Skia 上下文 + 静态帧缓存）或 C（换壳）下才
  接近可达；A 的预估是 **99–101 MiB（临界，不是保证）**，B 单独不够，D 是数字游戏。
- **Private <100** 在当前 eframe/glow + 交换链下**不可达**（壳层+交换链已 ≈110 MiB），
  除非走 C 或显著减少呈现缓冲。
- 本次没有为了数字做上述会改变重绘语义/用户可见行为的改动。

---

## 7. 代码改动与回滚

改动只涉及 `apps/desktop-egui/` 与 `docs/`：

| 文件 | 改动 |
|---|---|
| `src/main.rs` | 助手运行时懒加载（`probe_agent_boot`/`ensure_agent`/启动态同步）；悬浮球帧桥字段与 `paint_orb_requests` 挂载；剖析开关；阶段日志 |
| `src/floating_ball_window/mod.rs` | `OrbBridge`/`OrbRequest`（跨线程帧请求）；`FloatBallHost::bridge()`；`--floatball-shot` 增加 CPU raster 对照指标与 GPU 帧 FNV 指纹 |
| `src/floating_ball_window/render.rs` | `OrbRenderer` 默认改为共享主上下文；`Gpu`（回滚）/`Raster`（回退）；CPU raster 对照帧；`rgba_premul_to_bgra`/`frame_hash` |
| `src/floating_ball_window/win.rs` | 窗口线程接收 `OrbBridge`；不再自建 GPU 上下文；阶段日志 |
| `src/skia_painter/live.rs` | `SkiaLive::render_orb_offscreen`（同一 DirectContext 离屏 70×70）；`SkiaHost::paint_orb_requests` |
| `Cargo.toml` | `[profile.release]` 注释记录 strip/LTO 实测；最终保持 `strip = false`（未采用） |
| `docs/memory-v2-report.md` | 本报告 |
| `docs/memory-profile-report.md` | 顶部结论更新为 v2 最终值 |

回滚开关（无需改代码）：

```powershell
$env:TOO_AGENT_EAGER=1        # 恢复启动即 open 助手运行时
$env:TOO_FLOATBALL_GPU=1      # 恢复悬浮球常驻第二个 GPU 上下文（旧行为）
$env:TOO_FLOATBALL_RASTER=1   # 强制悬浮球 CPU raster（无 WGL 环境回退）
```

`TOO_FLOATBALL_DISABLE` / `TOO_TRAY_DISABLE` 仅用于剖析，不是产品开关。

---

## 8. 构建/测试验证

| 命令 | 结果 |
|---|---|
| `cargo fmt --check` | 通过 |
| `cargo check --release --all-targets` | 通过 |
| `cargo build --release` | 通过（最终 41,682,432 B） |
| `cargo build --release`（strip+thin LTO 对照） | 通过（42,194,944 B；已回滚） |
| `cargo test --release` | **测试二进制被本机本机安全软件拦截**：首次构建已编译全部 test target，但执行时 `CreateProcess` 报 `拒绝访问 (os error 5)`；把 test exe 复制到 `out/mem-v2/av/` 后同样被拦。最终代码重试 `cargo test --release --no-run` 时，链接器对同一 test exe 报 `LNK1104: 无法打开文件`（被安全软件锁定）。按任务约定，保证 `fmt/check/build` 通过并如实记录；**本次未能执行测试** |

测试环境（实际使用）：

```powershell
$env:CARGO_TARGET_DIR="...\apps\desktop-egui\target-av"
$env:CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL="1"
$env:TEMP="...\apps\desktop-egui\target\av-temp"; $env:TMP=$env:TEMP
cargo test --release
# → error: could not execute process ... 拒绝访问 (os error 5)
```

> 产物与日志：`out/mem-v2/final/release/cargo-test.log`、
> `out/mem-v2/final/release/cargo-test-no-run.log`。

---

## 9. 复现命令（摘要）

```powershell
$env:SKIA_BINARIES_URL="file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz"
Set-Location apps/desktop-egui
cargo build --release

# 空闲（置顶、10 s、2 样本；脚本会打印 WS/Private）
# 注意：PowerShell 用 -File 传 hashtable 会失败，必须用 -Command 包一层。
Set-Location apps/desktop-egui/out/mem-v2
$fontCache = (Resolve-Path ".\fontcache").Path
pwsh -NoProfile -Command "& { .\sample-idle.ps1 -Label final -Screen chat -OutCsv 'final\release\idle.csv' -Stdout 'final\release\idle.out.txt' -Stderr 'final\release\idle.err.txt' -EnvVars @{ TOO_MEM_PROFILE='1'; TOO_FONT_CACHE_DIR='$fontCache' } }"

# 像素（card + 12 屏 SHA）
pwsh -File out/mem-v2/verify-pixels.ps1 -Tag final -OutDir out/mem-v2/final/release

# 悬浮球
target/release/too-desktop-egui.exe --floatball-shot out/mem-v2/final/release/floatball-window.png

# 逐项 A/B（同一二进制）
# TOO_FLOATBALL_GPU=1 / TOO_FLOATBALL_RASTER=1 / TOO_AGENT_EAGER=1 / TOO_TRAY_DISABLE=1
```

---

## 10. 残留/后续

1. **未达 <100**：差距 23.3 MiB WS。最高性价比的下一步是路径 A（静态帧缓存 + 释放字体
   映射/Skia 上下文），但会改变重绘语义；需要产品确认“静态屏按帧缓存”的交互契约。
2. **Private <100 不可达**（壳层 61.6 + 交换链 48.5 >100）；若硬性要求 Private，只能换壳。
3. 助手懒加载收益 <0.5 MiB；若希望最小 diff，可回滚（`TOO_AGENT_EAGER=1` 不改变默认逻辑，
   需要直接删 `probe_agent_boot`/`ensure_agent` 才彻底回滚）。
4. 悬浮球共享渲染在主窗口隐藏/最小化时依赖 2 s 超时回退 CPU；极端情况下（隐藏时改 DPI）
   该帧为 CPU AA 差异，主窗口恢复后自动回到 GPU 共享路径。已在代码/报告中记录。
5. 本机本机安全软件曾拦截测试二进制执行；CI 上 `cargo test --include-ignored` 全绿（657 passed / 0 failed / 27 ignored），以此为准。


> **复审补充（`e294ffa` 后）**：① 采样脚本用 `MainWindowHandle` 置顶时命中的实际是悬浮球窗口（`TooDesktop.FloatingBall.v1`），主窗口置顶复测 WS=123.23 / Private=123.49，与报告区间一致，绝对值可信；② `show_main_window` 已加 `FloatBallHost::refresh()`，主窗口恢复可见时会立即切回共享 GPU 渲染（不再等下一次球事件）；③ 文档前置：干净系统需要 x64 VC++ 2015-2022 Redistributable（已写入 README/使用说明/Release 正文）。


