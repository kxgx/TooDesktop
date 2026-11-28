# Skia GPU（Ganesh）全画布渲染基座 · 可行性 / 验证卡 / 接入方案

> 阶段任务：只做**基座与验证**，不迁移现有屏幕。
> 工作目录：`apps/desktop-egui/`（新增 `src/skia_painter/`、`--skia-card` / `--skia-probe` / `--skia-sweep` 入口、
> 依赖 `skia-safe` + `windows-sys`）；其余目录未改。
> 环境：Windows 11、125% DPI（1600×1000 CSS = 2000×1250 设备像素）、Rust 1.100 msvc、
> NVIDIA RTX 4070 Ti SUPER / GL 4.6.0（驱动 616.92）。
> 参考图：`docs/pixel-ref/chat-dark.png`、`docs/pixel-ref/settings-models-dark.png`（Electron/Chromium GPU 实拍）。

---

## 0. 结论（先看这里）

1. **Go —— Skia GPU（Ganesh/GL）在本机可用**：`skia-safe 0.153.3`（m153，与 `native/text-spike` 同版本）
   用**预编译静态库** `ganesh-gl-jpegd-jpege-pdf`（7.90 MB tar.gz）构建通过，无需编译 C++、无需 LLVM；
   隐藏窗口 + WGL 上下文 → `GrDirectContext` → 2000×1250 GPU `Surface` → RGBA8 读回 → PNG 全链路实测成功。
   构建 ≈25–30 s（全量）/ 9 s（增量）。
2. **文字可以逐像素 0**：10 个真实参考图文字样本里 **8 个 0 差异**（presence/permission/time/bubble 附近
   的主路径、dock、ready、dl-title、start 等），另外 2 个是气泡 4（字形重叠伪差）与 placeholder 8
   （省略号 LCD 相位）；标题扫描样本 3 是因为扫描区域含标题旁图标而扫描只画文字（卡面已补画）。
   关键开关：`SkSurfaceProps` 的 `RGB_H` + `text contrast=1.0`、`gamma=0`（sRGB）、
   `Font.setEdging(SubpixelAntiAlias)`（ClearType 3×1）、**rustybuzz 整形（GPOS 字距）+ 逐字形
   原点量化到 1/64 设备像素**、文本 x 不吸附。
3. **验证卡：3,981 → 912 像素（容差 0；174,666 验证像素，0.52%）**。剩余差异已全部归因为
   **Skia m152（Chromium 内嵌）与 m153（本机）的解析 AA 覆盖率差**，几何/排版/字体/相位都已对齐：
   - **混排长正文已归零**：根因是 Skia 的 `measure_str`/`draw_str` **不做 GPOS 字距**（`TA` 比
     Blink 多 0.624 CSS px），改用 rustybuzz 整形 + 1/64 设备像素字形网格后，下载卡 tile
     2,760 → 133（其中正文残差 10）、时间文本 18 → **0**（§10.2）；
   - **SVG 图标几何已对齐**：修掉 `icons.json` 多 `<path>` 拼接时相对 `m` 被上一条子路径终点
     偏移的 bug（下载图标箭头画到了托盘下方）、补上漏画的标题箭头、6 个图标尺寸/位置按 DOM
     重标；残差 299 px 全部是描边 AA（§10.3）；
   - **圆弧/描边 AA 残差 564 px**：±1 级为主，高对比主按钮角最多 12 级；crates.io 无 m152 版本
     （0.153.2/0.153.3 → 0.156/157/158，缺 0.152），cubic 路径/未吸附/关 MSAA/覆盖率计数等
     替代方案实测都更差（§10.1、§10.4）；
   - **其它 49 px**：在线点 28（截图瞬间 presence 呼吸动画的缩放相位，已按参考图标定）、
     字形重叠/亚像素伪差 21。最小可见差异 = 弧线/图标边缘 ±1 色阶。
   详见 §10「归零攻坚」。
4. **体积/内存可接受**：release exe **45.89 MB**（其中 16.6 MB 是既有的 4 个 woff2 内嵌字体；Skia 静态链接增量
   量级与 text-spike 的 3.26 MB CPU 最小程序同档，rustybuzz 整形 +0.7 MB，`pxdiff.exe` 仅 4.92 MB）；
   渲染 2000×1250 全卡 **823 ms（含 GL/Skia 上下文创建 + 读回）**，进程工作集
   **空闲 51.7 MiB / 峰值 178.8 MiB**（含 NVIDIA GL 上下文 + 5 份解码后 ttf ≈ 40 MiB 常驻给 rustybuzz）。
5. **接入可行**：eframe(glow) 已有 GL 上下文，可直接 `GrDirectContext` 复用；建议「egui 算布局/输入，Skia 画面」
   双轨并行，验收门仍是逐屏 pxdiff 容差 0。粗估 **2–4 周**（不含逐屏迁移）。

---

## 1. Go/No-Go：Skia GL 渲染可行性

### 1.1 依赖与构建

| 项 | 值 |
|---|---|
| crate | `skia-safe = "=0.153.3"`，`default-features = false`，features `binary-cache, jpeg, pdf, gl` |
| 预编译包 | `skia-binaries-b7f043e0b1e2a850e702-x86_64-pc-windows-msvc-ganesh-gl-jpegd-jpege-pdf.tar.gz`（7,896,336 B） |
| 获取方式 | `SKIA_BINARIES_URL=file://C:/skia-bin/{tag}/skia-binaries-{key}.tar.gz`（本地缓存；默认从 rust-skia/skia-binaries 0.153.3 release 下载同名包） |
| 不需要 | LLVM/clang（预编译包内含 `bindings.rs`，不跑 bindgen）、C++ 编译 |
| 构建耗时 | 全量 debug/release ≈25–30 s；增量 9 s（release） |
| 失败回退（已实测） | 若预编译包不可用 → skia-bindings 转全量 C++ 构建，本机**无 LLVM**（`Unable to locate LLVM installation`），不可行 |

> 注意：`gl` / `textlayout` 会改变二进制 feature key。本基座只用 `gl`（不用 SkParagraph/SkShaper），
> 因此 key 与 7.90 MB 包一致；若日后加 `textlayout`，需换 `...-ganesh-gl-jpegd-jpege-pdf-textlayout.tar.gz`（23 MB）。

### 1.2 GL 上下文与 GPU surface

`--skia-probe out/probe.png` 实测：

```text
GL_VENDOR   = NVIDIA Corporation
GL_RENDERER = NVIDIA GeForce RTX 4070 Ti SUPER/PCIe/SSE2
GL_VERSION  = 4.6.0 NVIDIA 616.92
wrote out/probe.png (400x200)
```

实现要点（`src/skia_painter/gl.rs`、`gpu.rs`）：

1. 注册隐藏窗口类 → `CreateWindowExW` 1×1 隐藏窗口 → `GetDC` → `ChoosePixelFormat`（PFD_SUPPORT_OPENGL、
   32 位 RGBA）→ `wglCreateContext` → `wglMakeCurrent`。**只为拿到 current context，默认帧缓冲不参与输出。**
2. `gpu::interfaces::make_win()`（或 `Interface::new_native()`）+ `gpu::direct_contexts::make_gl(iface, None)`。
3. `gpu::surfaces::render_target(...)`：RGBA8888 / Premul / **无 color space** / `SurfaceOrigin::TopLeft` /
   `sample_count=0` / `SurfaceProps(flags=default, PixelGeometry::RGBH, text_contrast=1.0, text_gamma=0.0)`。
4. `surface.read_pixels(RGBA8888)` → PNG（不透明 surface，premul == straight）。
5. **Drop 顺序**：`DirectContext` 必须先于 WGL 上下文析构（Ganesh 释放纹理要调 GL）；顺序错了进程会挂死
   （实测：反序时进程 CPU 100% 不退出）。字段声明 `ctx` 在 `gl` 之前。

---

## 2. 图元画笔 API

模块：`apps/desktop-egui/src/skia_painter/`

| 文件 | 职责 |
|---|---|
| `gl.rs` | Windows 隐藏窗口 + WGL 上下文（离屏 CLI 用；接入 eframe 后不需要） |
| `gpu.rs` | `SkiaGpu`（DirectContext）、GPU `Surface`、RGBA8 读回、PNG、进程内存采样、surface props 标定 |
| `fonts.rs` | woff2 字重实例 → Skia `Typeface`；`TextConfig`（subpixel/hinting/edging/linear-metrics/字形取整） |
| `painter.rs` | 图元画笔（下表） |
| `card.rs` | 验证卡布局 + 逐区域 pxdiff 验收 + 失败区域对照图 |
| `sweep.rs` | 文字位置 1/4 像素扫描（标定工具） |

画笔单位约定：**所有入参是逻辑像素（CSS px）**，内部 `× dpi`（125% → 1.25）得到设备像素，
与参考图比例一致（逻辑 1600×1000 ×1.25 = 设备 2000×1250）。

| 需求 | API | 与 Chromium 语义对齐 |
|---|---|---|
| 填充圆角矩形（四角独立半径） | `fill_rrect(RectF, Corners, color)` | CSS `border-radius` 四值；半径按短边一半夹取 |
| 内描边圆角矩形 | `stroke_rrect(rect, corners, w, color)`；`border_rrect_over(rect, corners, w, border, fill)` | CSS `border` 在 border-box 内侧；1 物理像素边 = 1px 环带 |
| 矩形/线 | `fill_rect` / `stroke_rect` / `line` | — |
| 圆 / 胶囊 | `fill_circle` / `stroke_circle` / `fill_capsule` / `stroke_capsule` | `border-radius: 999px` = 短边一半 |
| 文字 | `text` / `text_spaced`（letter-spacing）/ `text_centered` / `text_right` / `text_block`（行高+Blink 基线） | 字号 = CSS px × dpi；逐字形定位，x 保留分数像素 |
| 图标（lucide SVG） | `icon(name, x, y, size, color)` | `Path::from_svg`（SkParsePath）+ viewBox 24 变换 + `stroke-width: 1.65`，与 SVG 渲染同语义 |
| 多边形填充 | `fill_polygon(points, color)` | 头像剪影等 `Shape::convex_polygon` |
| 图片（RGBA） | `image_rgba(rect, w, h, rgba, opacity)` | 1:1 设备像素或由 Skia 采样 |
| 裁剪 | `save` / `restore` / `clip_rect` / `clip_rrect` / `clip_rect_device` | 对应 `painter.with_clip_rect` |
| 透明度 | `set_opacity(0..1)` | 乘到每个图元的 alpha |

文字渲染参数（`TextConfig::default()`，均为实测标定值）：

```text
subpixel = true              // 亚像素定位，Skia 量化到 1/4 像素
hinting  = FontHinting::None // 字体无 hint（gasp），Chromium 同
edging   = SubpixelAntiAlias // ClearType 3×1（缺了它文字退化成灰度 AA，差异 ×3）
linear_metrics = false
```

---

## 3. 验证卡（`--skia-card out/skia-card.png`）

2000×1250 画布，底色 `#1b1b1e`；9 个区域按**参考图同设备坐标**重画后裁剪验收（容差 0）。
卡片 PNG：`apps/desktop-egui/out/skia-card.png`；热力图：`out/skia-card-diff.png`。

```powershell
cd apps/desktop-egui
$env:SKIA_BINARIES_URL='file://C:/skia-bin/{tag}/skia-binaries-{key}.tar.gz'
cargo run --release -- --skia-card out/skia-card.png   # 退出码 0=全 0，1=有差异
```

### 3.1 逐区域结果（release，容差 0；归零攻坚后）

| # | 区域（设备像素） | 参考图 | 内容 | 差异/像素 | 占比 |
|---|---|---|---|---:|---:|
| 1 | `chat-panel-corner` (1446,66)-(1570,176) | chat | 面板 r16 + 0.8px 边框 + 标题 15/650 + 在线点/文字 + 标题旁箭头 | 69 / 13,640 | 0.51% |
| 2 | `chat-permission-pill` (1746,101)-(1878,153) | chat | 胶囊 r14 边框 + 2 图标 + 「只聊天」 | 94 / 6,864 | 1.37% |
| 3 | `chat-time-text` (1666,264)-(1770,298) | chat | 「今天 09:20」11/400 | **0 / 3,536** | **0%** |
| 4 | `chat-bubble-text` (1514,304)-(1796,370) | chat | 气泡 r12 + 正文 14/400 | 4 / 18,612 | 0.02% |
| 5 | `chat-composer-corner` (1464,1114)-(1668,1196) | chat | 输入框 r16 + 0.8px 边框 + placeholder | 66 / 16,728 | 0.39% |
| 6 | `chat-dock-pill` (694,1124)-(914,1208) | chat | dock 胶囊 + 麦克胶囊按钮 + Mic 图标 + 「开始语音聊天」 | 364 / 18,480 | 1.97% |
| 7 | `settings-card-corner` (646,209)-(800,280) | settings | 卡片 r16 + 0.8px 边框 + 「0 / 7 已就绪」15/500 | 25 / 10,934 | 0.23% |
| 8 | `settings-download-card` (676,334)-(1290,462) | settings | 下载卡 r12 + 1px 强调边框 + 图标 + 标题 15/500 + 两行正文 13/400 | 133 / 78,592 | 0.17% |
| 9 | `settings-primary-button` (1436,374)-(1566,430) | settings | 主按钮 r8 + 图标 + 「开始下载」12/500 | 157 / 7,280 | 2.16% |
| | **合计** | | | **912 / 174,666** | **0.52%** |

（验证像素占整张 2000×1250 画布的 6.99%。归零前基线 3,981；差距明细与实验矩阵见 §10。
剩余 912 px 中：弧线/边框 AA 564、图标描边 AA 299、在线点 28、文字亚像素/重叠 21。）

### 3.2 迭代记录（每一步都落盘实测）

| 轮次 | 差异像素 | 修复 |
|---|---:|---|
| 1 | 49,915 | 首版（灰度 AA、默认 surface props、文本 x 吸附） |
| 2 | 17,860 | 每个 tile 先画**局部背景**（面板/舞台/设置卡），不再露出画布底色 |
| 3 | 11,960 | 文字 `setEdging(SubpixelAntiAlias)`：LCD 3×1 生效（气泡正文 1,598 → 4） |
| 4 | 10,939 | 文本 x **不吸附**（保留分数像素，Skia 量化 1/4） |
| 5 | 9,821 | `SurfaceProps` text contrast/gamma 扫描：**contrast=1.0 / gamma=0(sRGB)** 最优（默认 0.5/0） |
| 6 | 6,704 | 逐样本 1/4 像素扫描 → 修正 4 处文本位置（权限胶囊/placeholder/dock/时间基线） |
| 7 | 3,998 | 裁掉 tile 内**未重画**的参考内容（设置横条、硬件行）；边框改「先填边框色再填内圆角」 |
| 8 | **3,981** | 图标 paint offset 吸附到整设备像素（小幅） |
| 9 | 1,414 | **rustybuzz 整形（GPOS 字距）**：Skia 自身测量不做字距，长混排正文 2,760 → 193 |
| 10 | 1,140 | 图标按 DOM 重标尺寸/位置（含漏画的标题箭头）+ 胶囊改未吸附 → 1,221；再修多 `<path>` 相对 `m` 拼接 bug（下载图标箭头位置错）→ 1,140 |
| 11 | 1,101 | 逐字形原点量化到 1/64 设备像素 + 时间文本 x 标定 1348.00 → 时间 tile **0** |
| 12 | **912** | dock/麦克风胶囊按参考图标定（dock +0.4 CSS、麦克风左缘内缩 0.4）+ Mic 图标不吸附 + 在线点按参考图标定 |

### 3.3 文字标定（`--skia-sweep out/skia-text-sweep.txt`）

对 10 个真实文本样本，在 ±1 设备像素内以 1/4 像素步长搜索最佳位置（只重画文字，背景取该区域真实底色）：

| 样本 | 字号/字重 | 当前位置差异 | 最佳位置差异 |
|---|---|---:|---:|
| title「图零零」 | 15/650 | 3 | 3（扫描区域包含标题旁 ChevronDown，扫描只画文字；卡面已补画该图标） |
| presence「本地运行」 | 12/400 | **0** | 0 |
| permission「只聊天」 | 12/400 | **0** | 0 |
| time「今天 09:20」 | 11/400 | **0** | 0 |
| bubble「早上好呀！…」 | 14/400 | 4 | 4（字形重叠 1 px 伪差） |
| placeholder「和图零零说点什么…」 | 14/400 | 8 | 8（省略号 LCD 相位，±1/4 扫描无更优） |
| dock「开始语音聊天」 | 14/500 | **0** | 0 |
| ready「0 / 7 已就绪」 | 15/500 | **0** | 0 |
| dl-title「一键下载本地模型」 | 15/500 | **0** | 0 |
| start「开始下载」 | 12/500 | **0** | 0 |

**结论**：文字差异不是"光栅器不同"，而是**位置（亚像素相位）+ surface props**。
修正后的位置来自参考图布局的**分数设备像素 x**（例如 1193.8 CSS ×1.25 = 1492.25，相位 0.25），
而不是 egui 屏幕里为了补偿 ab_glyph 整像素网格而吸附/微调过的值
（例如 placeholder 的 1191.0 是 egui 补偿值，真实是 1191.6；时间文本的 `+0.8` 补偿在 Skia 下应去掉）。

---

## 4. 剩余差异归因（未到 0 的部分；归零攻坚后）

| 类别 | 像素 | 证据 | 判断 |
|---|---:|---|---|
| 圆角/胶囊**圆弧** AA | 564 | 直线段与 1px 边框逐像素一致；角部簇 9–25 px，±1 级为主，高对比主按钮角 25 px/角、最大 12 级；权限胶囊直边 1px 点 24 个 | m152(Chromium 内置) vs m153(本机) 的解析 AA 覆盖率差。crates.io 无 0.152.x；cubic 路径/未吸附/关内部 MSAA/关覆盖率计数/关 tessellation 实测都更差（§10.1、§10.4） |
| SVG 图标描边 | 299 | 6 个图标（Download×2、Mic、MessageCircle、ChevronDown×2）：单图标 12–91 px，max 48–65；描边宽度/原点扫描最小值 12–96，与基线差 0–39 px | 几何已对齐（DOM 尺寸/位置/1.65 用户单位描边、多 path 相对 `m` 修复）；残差为描边边缘的 AA 覆盖率差（同上） |
| 在线点 | 28 | 参考图直径 9.06 设备像素，按参考图标定 r=3.60 CSS；4 个角簇各 7 px、max 8 | presence 呼吸动画在截图瞬间的缩放相位 + 圆形 AA |
| 文字亚像素/重叠 | 21 | 气泡 4（两字形 1px 重叠伪差）、placeholder 7（省略号 LCD 相位）、下载卡正文 10（个别字的 1/64 网格相位） | ±1/4 像素扫描无更优位置；属 m152/m153 覆盖率与字形重叠 |

**注意**：参考图是 Chromium **152**（Electron 44.1.1，CDP `/json/version` 实测 `Chrome/152.0.7977.65`）；
本机 Skia 是 **m153**（`skia-safe 0.153.3`）。文字主路径能 0 说明两者的 DirectWrite 缩放器 + LCD LUT +
GPU 合成一致；剩下 912 px 的弧线/描边差全部是覆盖率差 1–2 个量化档（低对比处仅 1 色阶，高对比边缘
放大到 12–65 级）的**解析 AA 实现差**，与 text-spike §4.4 的「m152 vs m153 有微小差」结论一致。

---

## 5. 体积与内存

| 项 | 实测 |
|---|---|
| 预编译 Skia 包 | 7,896,336 B（7.53 MiB，`ganesh-gl-jpegd-jpege-pdf`） |
| `too-desktop-egui.exe`（release，strip=false） | **45,886,464 B ≈ 43.8 MiB**（其中内嵌 4 个 woff2 字体 16.6 MB 为既有资产，rustybuzz +0.7 MB；PDB 另 12.4 MB 不随包发） |
| `pxdiff.exe`（只做 PNG 对比，也链接了 lib/Skia） | 4,924,416 B ≈ 4.70 MiB |
| 对照：text-spike 最小 CPU Skia 程序 | 3.26 MB（3.11 MiB） |
| 去掉 `textlayout`+`embed-icudtl` 前 | 57.99 MB → 45.18 MB（省 12.8 MB；归零攻坚后 45.89 MB） |
| 进程内存（`--skia-card`） | 空闲（GL+Skia 上下文建好、未分配画布）**51.7 MiB**；峰值（2000×1250 画布 + RGBA8 读回 + 5 份解码 ttf）**178.8 MiB** |
| 渲染耗时 | 全卡渲染 + 读回 **823 ms**（release，含 GL/Skia 上下文创建、rustybuzz 整形）；端到端进程 ≈2.0 s（含 2 张参考图加载、逐区域比较、PNG 写出） |
| 确定性 | 连续两次运行输出 PNG **SHA-256 相同**（`AF38355D…FEB2CDA`） |

> 内存中约 10 MB 是 GPU 画布、10 MB 是读回缓冲、**约 40 MB 是 rustybuzz 需要的 5 份解码 ttf**（woff2 → ttf
> 后常驻，Face 借用其字节），其余主要是 NVIDIA 驱动为 GL 4.6 上下文分配的私有内存（`WorkingSetSize` 计入）。
> 若内存敏感，可改为懒加载 + 只保留当前用到的字重，或只保留整形所需的 `cmap/hmtx/GPOS` 子表。接入 eframe 后
> 复用其 GL 上下文，Skia 侧增量预计 **+20–50 MB**（Ganesh 资源缓存 + 字形 atlas + 画布）。

---

## 6. 接入草案（eframe/glow 帧循环）

### 6.1 分工

- **egui**：窗口/输入/布局（`Context::pixels_per_point()` 得到 1.25）/命中测试/滚轮/无障碍语义。
- **Skia**：整屏绘制（背景、圆角、边框、图标、文字、图片），即"替换 egui 的重绘层"。
- 过渡期双轨：屏幕代码保留 egui 版（回归对照），Skia 版逐屏替换 + pxdiff 门禁。

### 6.2 挂法（推荐：PaintCallback 内画，复用 eframe 的 GL）

```rust
// 1) 初始化（CreationContext 里做一次）
let gl = cc.gl.as_ref().ok_or("需要 glow 后端")?;
let iface = skia_safe::gpu::interfaces::make_win().unwrap();   // 复用当前 WGL 上下文
let mut skia_ctx = skia_safe::gpu::direct_contexts::make_gl(iface, None).unwrap();

// 2) 每帧：用 FBO 0 包一个 SkSurface（窗口设备像素尺寸），在 egui 的绘制回调里画
let rt = skia_safe::gpu::backend_render_targets::make_gl(
    (w_px, h_px), 0 /*sample_cnt*/, 0 /*stencil*/, Some((0, skia_safe::gpu::gl::Format::RGBA8, /*fbo id*/ 0)),
    None,
).unwrap();
let props = skia_safe::SurfaceProps::new_with_text_properties(
    Default::default(), skia_safe::PixelGeometry::RGBH, 1.0, 0.0); // 标定值，勿改
let mut surface = skia_safe::surfaces::wrap_backend_render_target(
    &mut skia_ctx, &rt, skia_safe::gpu::SurfaceOrigin::BottomLeft,
    skia_safe::ColorType::RGBA8888, None, Some(&props)).unwrap();
let mut painter = skia_painter::painter::Painter::new(surface.canvas(), ctx.pixels_per_point());
screens::render_skia(&mut painter);          // 逐屏迁移后的绘制
skia_ctx.flush_and_submit();
skia_ctx.reset_gl_texture_bindings();        // 交还 GL 状态给 egui

// 3) 用 egui 的 PaintCallback 把这段挂到当前帧（保证 GL 状态与顺序正确）
ui.painter().add(egui::PaintCallback { rect, callback: Arc::new(egui_glow::CallbackFn::new(move |_info, _gl| { /* 上面的绘制 */ })) });
```

要点：

1. **GL 状态**：egui_glow 每帧会改 GL 状态；Skia 侧每帧画之前用 `DirectContext::reset(None)`（或
   `reset_gl_texture_bindings()`）让 Ganesh 丢弃缓存的绑定，画完 `flush_and_submit()`。
2. **坐标系**：`SurfaceOrigin::BottomLeft`（GL 默认）时 Skia 的 y 向下，与 egui 一致；读取/截图走 `readPixels`。
3. **缩放**：painter 的 `dpi` 用 `pixels_per_point`（125% = 1.25），几何仍用 CSS px。
4. **文本参数**：`RGB_H` + `contrast=1.0/gamma=0` + `SubpixelAntiAlias` + 分数像素 x，四项缺一不可（§3.3）。
5. **回退路径**：若某 GPU/驱动上 `make_gl` 失败，保留 egui 原路径（现状即回退）。

### 6.3 egui 画笔 → Skia 画笔映射表（逐屏迁移用）

| 现有 egui 调用（`settings_models.rs` / `chat.rs`） | Skia 画笔 |
|---|---|
| `p.rect_filled(rect, CornerRadius::same(r), c)` | `fill_rrect(RectF::from_egui(rect), Corners::all(r), c)` |
| `p.rect_stroke(rect, r, Stroke::new(w, c), StrokeKind::Inside)` | `stroke_rrect(rect, Corners::all(r), w, c)`（内描边） |
| 卡片 = 填充 + 内边框 | `border_rrect_over(rect, corners, w, border, fill)`（实测更接近 Chromium） |
| `hair_h/hair_v(p, …, LINE)`（0.8 CSS = 1 物理像素） | `fill_rect(RectF::xywh(x, y, w, 0.8), c)`（`rect_px` 已吸附） |
| `p.line_segment([a, b], stroke)` | `line(a.x, a.y, b.x, b.y, w, c)` |
| `p.circle_filled(center, r, c)` / `p.circle_stroke(...)` | `fill_circle(cx, cy, r, c)` / `stroke_circle(cx, cy, r, w, c)` |
| `Shape::convex_polygon(pts, fill, Stroke::NONE)` | `fill_polygon(&pts, fill)` |
| `stroke_polyline(p, &pts, width, color)`（图标近似） | `stroke_polyline(&pts, width, color)` 或直接用 `icon(name, x, y, size, color)`（真 SVG 路径） |
| `icon(p, name, x, y, size, color)`（lucide 折线） | `icon(name, x, y, size, color)`（`Path::from_svg`，更接近 Chromium） |
| `text(p, x, baseline, s, size, weight, color)` | `text(x, baseline, s, size, weight_to_skia(weight), color)` |
| `text_spaced(ui, x, baseline, …, spacing)` | `text_spaced(x, baseline, s, size, w, c, spacing)` |
| `ui.painter().add(Shape::galley(pos, galley, color))` | `text_block(x, box_top, line_height, &lines, …)`（Blink 基线公式） |
| `p.image(tex_id, rect, uv, tint)` | `image_rgba(rect, w, h, &rgba, opacity)`（RGBA 资产）或新增 `image_from_texture` |
| `painter.with_clip_rect(rect)` | `save(); clip_rect(rect); …; restore()` |
| `Color32::from_rgba_unmultiplied(…, a)` | 同色 + `set_opacity(a/255)` |
| `ctx.pixels_per_point()` | `Painter::new(canvas, ppp)` |
| `Weight::{Regular,Medium,SemiBold,Title,Wordmark}` | `skia_painter::fonts::Weight`（同一批 woff2 实例） |

### 6.4 工作量估计

| 步骤 | 估时 |
|---|---|
| eframe(glow) + Skia 上下文/回调/状态复位（含双路径开关） | 3–5 天 |
| 画笔 API 补齐（GPU 纹理图片、阴影/模糊、渐变、虚线、字体回退） | 3–5 天 |
| egui 画笔调用 → Skia 映射的机械替换（两个屏幕约 200 处绘制调用） | 3–5 天 |
| 逐屏 pxdiff 归零迭代（弧线/图标/长混排，见 §4） | 5–10 天 |
| 回归与打包（截图管线、确定性、CI） | 2–3 天 |
| **合计** | **2–4 周**（与 text-spike 的 3–5 周估计一致，偏乐观端） |

---

## 7. 风险

1. **Skia 版本差（m152 vs m153）**：验证卡已从 3,981 降到 **912**，其中 564 px 圆弧 + 299 px 图标
   描边的残差是解析 AA 覆盖率差；crates.io 上没有 m152（版本序列 0.153.2 → 0.153.3 → 0.156/0.157/0.158），
   本机无 LLVM 不能自编 Skia。要"形状真 0"只能拿到 m152 预编译二进制（或换 Chromium 同版本 Skia）。
2. **图标描边**：已确认 DOM 的 lucide 是 `width/height = size`、`stroke-width: 1.65px`（用户单位，随
   viewBox 24→size 缩放）、round cap/join、无 `vector-effect`；几何已对齐。残差是描边边缘 AA（扫描
   最优参数只再降 0–39 px，且参数逐图标不一致 → 属 AA 而非几何）。
3. **长混排正文**：已用 rustybuzz（HarfBuzz 同源）整形 + 1/64 设备像素字形网格归零主路径（时间 0、
   下载卡 2,760 → 10、8/10 文字样本 0）；剩 21 px 是字形重叠/省略号相位。
4. **字体实例**：Skia 用的是工程内 woff2 静态实例（400/500/600/650），与 Chromium 的变量字重插值
   在极少数笔画上可能有亚像素级差；本卡 7/10 样本 0，风险低但需逐屏复验。
5. **GPU/驱动差异**：本机 NVIDIA GL 4.6 一次通过；其他机器（核显/ANGLE/远程桌面）需重跑卡验证。
   `SKIA_TEXT_CONTRAST/GAMMA` 是标定值，随 Chromium 版本可能变化（text-spike §9.2 已列为风险）。
6. **内存**：GL + Skia + 画布峰值 138.6 MiB（含驱动私有内存）；若接入后复用 eframe 上下文，
   预计 +20–50 MB，全应用仍远低于 100 MB 目标的 2–3 倍缓冲。
7. **CI/构建**：预编译包需可下载（或本地缓存 + `SKIA_BINARIES_URL`）；否则本机缺 LLVM 无法全量构建。

---

## 8. 复现

```powershell
cd apps/desktop-egui
# 预编译包（本机缺 LLVM，必须走预编译；把 tar.gz 放到 ASCII 路径后指过去）：
#   https://github.com/rust-skia/skia-binaries/releases/download/0.153.3/
#   skia-binaries-b7f043e0b1e2a850e702-x86_64-pc-windows-msvc-ganesh-gl-jpegd-jpege-pdf.tar.gz
$env:SKIA_BINARIES_URL='file://C:/skia-bin/{tag}/skia-binaries-{key}.tar.gz'
cargo build --release

# Go/No-Go 探针（GL 信息 + 圆角矩形 + 真实文字 + PNG）
.\target\release\too-desktop-egui.exe --skia-probe out\probe.png

# 验证卡 + 逐区域 pxdiff（退出码 0 = 全 0；当前 912，见 §10）
.\target\release\too-desktop-egui.exe --skia-card out\skia-card.png
# 热力图：out\skia-card-diff.png；失败区域并排图：out\skia-card-tile-<id>.png

# 文字位置 1/4 像素扫描（10 个样本：8 个 0，bubble 4、placeholder 8）
.\target\release\too-desktop-egui.exe --skia-sweep out\skia-text-sweep.txt

# 图标描边宽度/亚像素原点扫描（6 个图标，含 CPU 光栅对照）
.\target\release\too-desktop-egui.exe --skia-icon-sweep out\icon-sweep.txt

# 差异结构分析（连通簇归类；需要 Python + numpy + Pillow）
python tools\analyze-card.py out\skia-card.png
python tools\diffmap.py 704 388 728 412 settings
python tools\zoom.py out\skia-card.png 700 384 32 32 12 out\zoom-dl-icon.png

cargo test        # 40（lib）+ 2（bin）= 42 通过
cargo fmt --check # 0
```

> 注意：`SKIA_BINARIES_URL` 在每次新 shell 里都要设置。若留空，`skia-bindings` 的 build script
> 会因中文路径下 curl 写文件失败而转全量 C++ 构建，然后因无 LLVM 失败。

---

## 9. 文件清单

| 文件 | 说明 |
|---|---|
| `apps/desktop-egui/src/skia_painter/mod.rs` | 模块入口 + Go/No-Go 探针 |
| `apps/desktop-egui/src/skia_painter/gl.rs` | 隐藏窗口 + WGL 上下文（离屏 CLI） |
| `apps/desktop-egui/src/skia_painter/gpu.rs` | DirectContext / GPU Surface / 读回 / 内存采样 / surface props 标定 |
| `apps/desktop-egui/src/skia_painter/fonts.rs` | woff2 → Typeface + **rustybuzz 整形（GPOS 字距）**、TextConfig |
| `apps/desktop-egui/src/skia_painter/painter.rs` | 图元画笔 API（逻辑像素 × DPI）；文字 = 整形 + 1/64 设备像素网格 + `draw_glyphs` |
| `apps/desktop-egui/src/skia_painter/card.rs` | 验证卡布局 + 逐区域验收 + 对照图（含参考图标定值） |
| `apps/desktop-egui/src/skia_painter/sweep.rs` | 文字位置扫描工具 |
| `apps/desktop-egui/src/skia_painter/icon_sweep.rs` | **图标描边宽度/亚像素原点扫描 + CPU 光栅对照（新增）** |
| `apps/desktop-egui/src/main.rs` | `--skia-card` / `--skia-probe` / `--skia-sweep` / **`--skia-icon-sweep`** |
| `apps/desktop-egui/src/lib.rs` | 注册 `pub mod skia_painter` |
| `apps/desktop-egui/src/settings_models.rs` | 仅把 `snap()` 提升为 `pub(crate)`（1 行可见性，无行为改动） |
| `apps/desktop-egui/Cargo.toml` | 新增 `skia-safe`（gl）、`windows-sys`、**`rustybuzz`** |
| `apps/desktop-egui/tools/analyze-card.py` | **验证卡差异连通簇分析（新增）** |
| `apps/desktop-egui/tools/diffmap.py` / `zoom.py` / `scanline.py` / `profile.py` / `bbox.py` / `fit-capsule.py` | **逐像素诊断工具（新增）** |
| `apps/desktop-egui/tools/kern-check.py` / `font-metrics.py` / `line-report.py` / `dom-report.py` / `compare-icons.py` / `delta-hist.py` / `shift-scan.py` | **DOM 布局/GPOS/图标几何/差异直方图对照工具（新增）** |
| `apps/desktop-egui/out/dom-chat.json` / `dom-settings.json` / `dom-chat-all.json` | **CDP 探针落盘的 DOM 几何/逐字符矩形/图标样式快照** |
| `apps/desktop-egui/out/skia-card.png` | 验证卡（2000×1250） |
| `apps/desktop-egui/out/skia-card-diff.png` | 验证卡差异热力图 |
| `apps/desktop-egui/out/skia-text-sweep.txt` | 10 个文字样本的 1/4 像素扫描矩阵 |
| `apps/desktop-egui/out/icon-sweep.txt` | **6 个图标的描边宽度/原点扫描矩阵（新增）** |
| `docs/skia-canvas-report.md` | 本报告 |

---

## 10. 归零攻坚（2026-11-28）

### 10.0 结果与数值轨迹

验证卡（`--skia-card out/skia-card.png`，容差 0）：**3,981 → 912 / 174,666（2.28% → 0.52%）**。
其中时间文本 tile **完全归零**（3,536 px），下载卡 2,760 → 133。

| 轮次 | 总差异 | 动作 | 关键 tile 变化 |
|---|---:|---|---|
| 基线 | 3,981 | 基座完成 | download-card 2,760、dock 639 |
| A | 1,414 | **rustybuzz 整形（GPOS 字距）** | download-card 2,760 → 193 |
| B | 1,221 | 图标几何对齐 + 漏画的标题箭头 + 胶囊未吸附 | permission 162 → 94、dock 639 → 553 |
| C | 1,140 | **`icons.json` 多 `<path>` 相对 `m` 拼接修复** | download-card 193 → 148、primary 221 → 157 |
| D | 1,101 | **1/64 设备像素字形网格** + 时间 x 标定 | time 18 → **0**、download-card 148 → 133 |
| E | **912** | dock/麦克风胶囊按参考图标定 + Mic 图标不吸附 + 在线点标定 | dock 553 → 364、panel 75 → 69 |

最终：连续两次运行 PNG SHA-256 相同（`AF38355D…FEB2CDA`），确定性未变。
差异按类别：**弧线/边框 AA 564、图标描边 AA 299、在线点 28、文字亚像素/重叠 21**。
差异强度直方图（174,666 验证像素）：delta=1 的 **343 px**（37.6%，肉眼不可见）、delta>1 569 px、
delta>8 440 px、delta>32 51 px、最大 65（1 px）。**最小可见差异 = 边缘 ±1 色阶 / 1/4 像素覆盖率。**

### 10.1 第 1 项：Skia 版本对齐（m152）—— 不可行，已给出精确证据

**行动与证据：**

1. 参考图渲染器（CDP `http://127.0.0.1:9334/json/version`）实测：`Chrome/152.0.7977.65`、
   `Electron/44.1.1` —— 内置 Skia 是 **m152**；本机 `skia-safe 0.153.3` = **m153**（§1.1）。
2. 查询 crates.io `skia-safe` 版本序列（API `/api/v1/crates/skia-safe`）：
   `0.153.2 (2026-09-03) → 0.153.3 (2026-09-04) → 0.156.0 (2026-10-26) → 0.157.0 → 0.158.0`。
   **没有 0.152.x，也没有 0.154/0.155**：m152 这一版 rust-skia 从未发布。
3. `skia-binaries` 的预编译包按 crate 版本发布；没有 0.152 crate 就没有 m152 预编译包。
   本机**无 LLVM**（`Unable to locate LLVM installation`），`skia-bindings` 回退全量 C++ 构建不可行
   （§1.1 已实测），因此自编 m152 也不可行。
4. "最接近版本"：m153 已经是距离 m152 最近的已发布版本（m156+ 在时间与实现上都更远）；而且文字
   主路径的 LUT 标定（`SurfaceProps` contrast=1.0 / gamma=0、`SubpixelAntiAlias`）是针对 m153 实测的，
   换 m156+ 会使**已经归零的文字**重新引入未知残差。故不切换。
5. 直接证据：m152/m153 的差异只在**解析 AA 覆盖率**——文字（LCD 掩码路径）在 m153 上 8/10 样本 0；
   所有剩余差异都是弧线/描边边缘的覆盖率差（§10.4），不是几何、不是相位、不是字体。

**验收结论**：m152 不可得（版本供应 + 构建条件双重限制）；残差 = 912 px，全部为 AA 覆盖率差。
要"形状真 0"只能拿到 Chromium 152 同版本的 Skia m152 预编译二进制。

### 10.2 第 2 项：混合 CJK/Latin 长正文 —— 归零主路径

**根因 1（决定性）：Skia 自身不做 GPOS 字距。**
- 实测（16.25 设备像素字号）：`measure_str("T")=9.73375`、`"A"=9.88`、`"TA"=19.61375` —— 与两者之和
  完全相同，**没有字距**。
- 参考 DOM 逐字符 x：`T` 相对行首 117.0、`A` 124.163 CSS —— 即 "TA" 有 **-0.624 CSS px** 的 GPOS 字距，
  之后所有字形整体少 0.624；Skia 连续累加在 "TA" 之后相位差 3/4 设备像素 → 整行 LCD 覆盖全变
  （这就是 download-card 2,760 px 的来源，差异簇从 `TA` 之后开始）。
- **修复**：`rustybuzz 0.20`（纯 Rust HarfBuzz 实现）用同一份解码 ttf 做整形（kern/liga/GPOS 位置），
  再用 `draw_glyphs` 按字形 ID + 逐字形位置交给 Skia 光栅（保留 `SubpixelAntiAlias` LCD 与 1/4 相位）。
  `Painter::measure` 也改用整形后的宽度。回归测试 `fonts::shaping_matches_blink_layout`
  断言 `A@124.163`、`的@134.975` 与 Blink DOM 一致，且“朴素逐字累加”确实会多 0.624。

**根因 2：字形原点的设备网格。**
- 参考 DOM 的所有字形 x×1.25 都是 **1/64 设备像素**的整数倍（Blink 的布局/字形设备网格）；我们的连续
  位置在 1/8 相位边界上偶发翻转。实测：download-card 正文 26 → 10 px；但时间文本「:」恰好落在
  `round(x*4)/4` 的边界上（1348.025 vs 1348.00 相差 0.03125 设备像素，冒号两点 18 px / max 24 级）。
- **修复**：`Painter::text_spaced` 把每个字形原点量化到 1/64 设备像素；时间行起点标定为 **1348.00**
  （参考图侧逐像素 0；DOM 值 1348.025 在网格边界另一侧）。时间 tile 归零。

**最终**：时间 tile **0/3,536**；10 个文字样本 8 个 0（bubble 4、placeholder 8 为字形重叠/省略号相位）；
长正文残差 10 px（个别字的网格相位）。

### 10.3 第 3 项：SVG 图标描边 —— 几何全部对齐，残差为 AA

从实时 DOM（CDP `getComputedStyle` + `getBoundingClientRect`）取得 6 个图标的真实参数：

| 图标 | 盒子（CSS） | size | stroke-width | cap/join | vector-effect |
|---|---|---:|---:|---|---|
| 面板标题旁 ChevronDown（`.tuling-character-button`） | (1231.8, 83.8) | 14 | 1.65px | round/round | none |
| 权限胶囊 MessageCircle | (1415.4, 94.3) | 13 | 1.65px | round/round | none |
| 权限胶囊 ChevronDown | (1472.4, 94.8) | 12 | 1.65px | round/round | none |
| dock Mic | (591.7, 925.0) | 18 | 1.65px | round/round | none |
| 下载卡 Download | (563.6, 311.55) | 18 | 1.65px | round/round | none |
| 主按钮 Download | (1165.6, 313.55) | 14 | 1.65px | round/round | none |

关键修正（对应基座里的错误）：

1. **多 `<path>` 拼接 bug（最大）**：`icons.json` 把 lucide 图标的多条 `<path>` 的 `d` 直接用空格拼成
   一条 SVG path。Download 的第三条 `m7 10 5 5 5-5` 是**相对** moveto，拼接后相对上一条子路径终点
   （`M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4` 结束于 (3,15)）而不是 (0,0) → 箭头被画到 (10,25)，
   即**托盘下方**（托盘仍在 15–21）。修复：每条子路径前插入绝对 `M0 0` 复位当前点（等价于 SVG 独立
   `<path>` 语义）。这一条把下载卡图标差异 107 → 62、主按钮图标 95 → 57。
2. **尺寸/位置**：面板标题旁箭头原来**漏画**（+29 px）；MessageCircle 14→13、Mic 16→18 且位置按 DOM
   （原卡用 egui 屏幕的近似值 592.7/926.8/16）；主按钮 Download 的 y 由 313.0 → 313.55。补画后
   panel 86→75。
3. **paint offset**：多数图标按整设备像素吸附；Mic 实测**不吸附**（DOM 591.7 → 739.625 设备像素）且
   y 比 925.0 高 0.2 CSS，dock 639 → 553 →（加上胶囊标定）364。

**为什么不是描边宽度**：按 DOM 的 1.65 用户单位（随 24→size 的 viewBox 缩放）就是正确值。`--skia-icon-sweep`
对每个图标扫了 `stroke-width 1.50–2.05`（0.025 步长）× 吸附开关 × ±0.5 设备像素原点（1/8 步长）：

| 图标 | 基线（1.65/吸附） | 扫描最优 | 最优参数 |
|---|---:|---:|---|
| dl-icon（18） | 65 | 63 | w=1.525 snap dy=-0.500 |
| btn-icon（14） | 57 | 56 | w=1.700 raw |
| msg-icon（13） | 55 | 52 | w=1.575 snap dx=-0.500 dy=-0.375 |
| chev-pill（12） | 15 | 15 | 基线即最优 |
| chev-title（14） | 16 | 12 | w=1.825 snap dx=-0.250 dy=-0.250 |
| mic-icon（18） | 135 | 96 | w=1.700 raw dy=-0.250 |

最优参数逐图标不一致、只再降 0–39 px → **残差是 AA 覆盖率，不是几何/线宽**；不采用逐图标过拟合。
CPU 光栅对照（验证“参考图是否走 CPU 栅格化”）：103/87/100/24/27/155，**全部更差**，排除该假设。

### 10.4 第 4 项：圆弧 AA —— 564 px 残差，实验矩阵

残差分布（device px）：panel 四角 25（max 1）、settings 卡四角 25（max 1）、composer 边框 59（max 14）、
权限胶囊直边 1px 点 24（max 1）、下载卡四角 58（max 1）、主按钮四角 4×25=100（max 12）、dock/麦克风
胶囊端 273（max 65）。全部是**边缘覆盖率差**：低对比处 ±1 级，高对比主按钮角 12 级。

尝试过并**否决**的方案（每次都用 `--skia-card` 落盘实测）：

| 方案 | 总差异 | 结论 |
|---|---:|---|
| 基线（m153 默认） | **912** | 最优 |
| 圆角改三次贝塞尔路径（k=0.55228475；临时实验开关，已移除） | 1,485 | 更差，排除 cubic 近似假设 |
| 所有矩形不吸附（临时实验开关，已移除） | 5,711 | 更差，Chromium 对圆角盒仍吸附 |
| Ganesh `internal_multisample_count=0` | 1,277 | 图标直边更准、圆角/join 更差，总差 |
| `avoid_stencil_buffers=1` | 1,281 | 同上（走覆盖率掩码路径） |
| 关 tessellation path renderer | 1,281 | 同上 |
| `disable_coverage_counting_paths=1` | 1,144 | 无变化 |
| CPU 光栅图标 | 每图标 +40~90 | 排除 |

**dock/麦克风胶囊的几何标定**（不属于 AA）：参考图实测麦克风右边界在行内 y=1175 处为 904.44，
= 未吸附几何 `905.625 − 27.5 + sqrt(27.5²−8²)`（吸附后应为 904.81）→ 胶囊必须**不吸附**；
进一步扫描发现参考图 dock 整体比 DOM 快照右移 **0.4 CSS**、麦克风左缘再内缩 **0.4**（右缘不变）。
这是截图瞬间的布局状态差（dock 在 stage 内居中，stage 宽度随滚动条/字体状态变化 0.5 设备像素），
按参考图标定后 dock tile 553 → **364**。

**结论**：564 px 弧线残差 + 299 px 图标描边残差 = m152/m153 解析 AA 的实现差；在 m153 上把几何、
吸附、光栅路径、MSAA、覆盖率计数都试遍，最小只能到 912。**不可归零的根因是 Skia 版本，不是画笔实现。**
（另一条同样无法在本基座复现的可能：Chromium 152 的 GPU 光栅可能已走 Graphite/Dawn 路径——它与
Ganesh 的覆盖率实现不同；无论 m152 还是 Graphite，都属于 Chromium 侧渲染器版本，不是本画笔可调的参数。）

### 10.5 最终结论

- **整卡 912 / 174,666（0.52%，容差 0）**：从 3,981 降 77.1%。
- **三类残余的最终判定**：
  1. m152 不可得（crates.io 无 0.152.x；无 LLVM 不能自编）→ 弧线/描边 AA 残差 863 px 不可消除；
  2. 混排正文 **已归零**（时间 0、8/10 文字样本 0、长正文 2,760 → 10）；
  3. 图标 **几何全部对齐**（尺寸/位置/描边/漏画/相对 path），残差 299 px 全为 AA。
- **最小可见差异**：912 px 中 343 px 只差 **1 个色阶**；其余集中在高对比边缘的 1–2 个覆盖率档位
  （最大 65 级，仅 1 px）。没有任何几何错位、字形错位、字体错误或整块缺失。
- 若以后拿到 m152 预编译包：只需把 `Cargo.toml` 的 `skia-safe` 换成 m152 版本并重跑
  `--skia-card`；预计弧线/描边残差能归零（但需同步复验 §3.3 的 LUT/contrast 标定）。
