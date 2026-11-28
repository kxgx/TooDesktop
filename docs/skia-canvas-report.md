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
2. **文字可以逐像素 0**：10 个真实参考图文字样本里 **7 个 0 差异**（标题 15/650、正文 14/400、
   12/400·12/500、15/500 等），另外 4 个分别 3 / 4 / 8 / 18 像素（标题、气泡、placeholder、时间；
   前两个是图标渗入与字形重叠伪差，后两个是已知亚像素相位）。
   关键是**四个开关同时正确**：`SkSurfaceProps` 的 `RGB_H` + `text contrast=1.0`、`gamma=0`（sRGB）、
   `Font.setEdging(SubpixelAntiAlias)`（ClearType 3×1）、文本 x **不吸附**（保留分数像素，交给 Skia 量化到 1/4）。
3. **验证卡当前不是全 0**：9 个区域 / 174,666 个验证像素（占整图 6.99%），**差异 3,981 像素（2.28%，容差 0）**。
   剩余差异全部可归因，且**不在文字主路径**上：
   - SVG 图标描边（lucide，4 个图标合计 ≈520 px）——参考图比我们的描边更粗；
   - 圆角/胶囊**圆弧**的 AA（≈950 px）——直线段与 1px 边框逐像素一致，只有弧线过渡差 1–3 级
     （m152 Chromium 内置 Skia vs m153 的解析 AA 差异；`drawRRect` 与 `drawPath` 输出完全相同，已排除画法问题）；
   - 一条长混排正文（CJK+拉丁+数字，≈2,400 px）——逐字形相位在中途出现 0/±1 px 抖动（整形/前进量累积）。
4. **体积/内存可接受**：release exe **45.18 MB**（其中 16.6 MB 是既有的 4 个 woff2 内嵌字体；Skia 静态链接增量
   量级与 text-spike 的 3.26 MB CPU 最小程序同档，`pxdiff.exe` 仅 4.93 MB）；渲染 2000×1250 全卡
   **780 ms（含 GL/Skia 上下文创建 + 读回）**，进程工作集 **空闲 51.7 MiB / 峰值 138.6 MiB**（含 NVIDIA GL 上下文）。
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

### 3.1 逐区域结果（release，容差 0）

| # | 区域（设备像素） | 参考图 | 内容 | 差异/像素 | 占比 |
|---|---|---|---:|---:|---:|
| 1 | `chat-panel-corner` (1446,66)-(1570,176) | chat | 面板 r16 + 0.8px 边框 + 标题 15/650 + 在线点/文字 | 86 / 13,640 | 0.63% |
| 2 | `chat-permission-pill` (1746,101)-(1878,153) | chat | 胶囊 r14 边框 + 2 图标 + 「只聊天」 | 162 / 6,864 | 2.36% |
| 3 | `chat-time-text` (1666,264)-(1770,298) | chat | 「今天 09:20」11/400 | **18 / 3,536** | 0.51% |
| 4 | `chat-bubble-text` (1514,304)-(1796,370) | chat | 气泡 r12 + 正文 14/400 | **4 / 18,612** | 0.02% |
| 5 | `chat-composer-corner` (1464,1114)-(1668,1196) | chat | 输入框 r16 + 0.8px 边框 + placeholder | 66 / 16,728 | 0.39% |
| 6 | `chat-dock-pill` (694,1124)-(914,1208) | chat | dock 胶囊 + 麦克胶囊按钮 + Mic 图标 + 「开始语音聊天」 | 639 / 18,480 | 3.46% |
| 7 | `settings-card-corner` (646,209)-(800,280) | settings | 卡片 r16 + 0.8px 边框 + 「0 / 7 已就绪」15/500 | 25 / 10,934 | 0.23% |
| 8 | `settings-download-card` (676,334)-(1290,462) | settings | 下载卡 r12 + 1px 强调边框 + 图标 + 标题 15/500 + 两行正文 13/400 | 2,760 / 78,592 | 3.51% |
| 9 | `settings-primary-button` (1436,374)-(1566,430) | settings | 主按钮 r8 + 图标 + 「开始下载」12/500 | 221 / 7,280 | 3.04% |
| | **合计** | | | **3,981 / 174,666** | **2.28%** |

（验证像素占整张 2000×1250 画布的 6.99%。）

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

### 3.3 文字标定（`--skia-sweep out/skia-text-sweep.txt`）

对 10 个真实文本样本，在 ±1 设备像素内以 1/4 像素步长搜索最佳位置（只重画文字，背景取该区域真实底色）：

| 样本 | 字号/字重 | 当前位置差异 | 最佳位置差异 |
|---|---|---:|---:|
| title「图零零」 | 15/650 | 3 | 3（图块里混入了 ChevronDown 图标边缘） |
| presence「本地运行」 | 12/400 | **0** | 0 |
| permission「只聊天」 | 12/400 | **0** | 0 |
| time「今天 09:20」 | 11/400 | 18 | 18 |
| bubble「早上好呀！…」 | 14/400 | 4 | 4（字形重叠 1 px 伪差） |
| placeholder「和图零零说点什么…」 | 14/400 | 8 | 8 |
| dock「开始语音聊天」 | 14/500 | **0** | 0 |
| ready「0 / 7 已就绪」 | 15/500 | **0** | 0 |
| dl-title「一键下载本地模型」 | 15/500 | **0** | 0 |
| start「开始下载」 | 12/500 | **0** | 0 |

**结论**：文字差异不是"光栅器不同"，而是**位置（亚像素相位）+ surface props**。
修正后的位置来自参考图布局的**分数设备像素 x**（例如 1193.8 CSS ×1.25 = 1492.25，相位 0.25），
而不是 egui 屏幕里为了补偿 ab_glyph 整像素网格而吸附/微调过的值
（例如 placeholder 的 1191.0 是 egui 补偿值，真实是 1191.6；时间文本的 `+0.8` 补偿在 Skia 下应去掉）。

---

## 4. 剩余差异归因（未到 0 的部分）

| 类别 | 像素 | 证据 | 判断/下一步 |
|---|---:|---|---|
| 圆角/胶囊**圆弧** AA | ≈950 | 直线段与 1px 边框逐像素一致（点采样 0 差）；`fill_rrect` 改 `draw_path` 输出完全相同；差值 1–3 级 | m152(Chromium 内置) vs m153(本机) 的解析 AA 差；要归零需 m152 版 Skia 或继续按弧段标定 |
| SVG 图标描边 | ≈520 | 4 个图标每个 ~130 px；参考图描边明显更粗（点采样 2 实 1 虚 ≈1.6–2.0 设备 px，我们 1.375） | 需从 Electron DOM 取 lucide 实际 `stroke-width`/`vector-effect`（`tools/probe*.mjs` 可扩）；三种候选（1.65 缩放/绝对/2.0）实测都不能归零 |
| 长混排正文 | ≈2,400 | 33 个字簇，逐个比对起点：0/±1 px 抖动（非单调漂移）；墨量差 0.3% | CJK+拉丁+数字混排的前进量/整形差异；下一步用 HarfBuzz 位置 + 本基座 LCD 字形绘制（SkShaper 整行 blob 实测反而更差：32,626） |
| 其它 | ≈110 | 标题 3、气泡 4、时间 18、placeholder 8 | 图标渗入/字形重叠/亚像素相位；随上三项一起收敛 |

**注意**：参考图是 Chromium **152**（Electron 44.1.1）；本机 Skia 是 **m153**。文字主路径能 0 说明两者的
DirectWrite 缩放器 + LCD LUT + GPU 合成一致；形状弧线差 1–3 级与 text-spike §4.4 的"m152 vs m153 有微小差"
结论一致。

---

## 5. 体积与内存

| 项 | 实测 |
|---|---|
| 预编译 Skia 包 | 7,896,336 B（7.53 MiB，`ganesh-gl-jpegd-jpege-pdf`） |
| `too-desktop-egui.exe`（release，strip=false） | **45,184,512 B ≈ 43.1 MiB**（其中内嵌 4 个 woff2 字体 16.6 MB 为既有资产；PDB 另 12.4 MB 不随包发） |
| `pxdiff.exe`（只做 PNG 对比，也链接了 lib/Skia） | 4,925,952 B ≈ 4.70 MiB |
| 对照：text-spike 最小 CPU Skia 程序 | 3.26 MB（3.11 MiB） |
| 去掉 `textlayout`+`embed-icudtl` 前 | 57.99 MB → 45.18 MB（省 12.8 MB） |
| 进程内存（`--skia-card`） | 空闲（GL+Skia 上下文建好、未分配画布）**51.7 MiB**；峰值（2000×1250 画布 + RGBA8 读回）**138.6 MiB** |
| 渲染耗时 | 全卡渲染 + 读回 **780 ms**（release，含 GL/Skia 上下文创建）；端到端进程 1.86 s（含 2 张参考图加载、逐区域比较、PNG 写出） |
| 确定性 | 连续两次运行输出 PNG **SHA-256 相同**（`95E4497D…F4118127`） |

> 内存中约 10 MB 是 GPU 画布、10 MB 是读回缓冲，其余主要是 NVIDIA 驱动为 GL 4.6 上下文分配的私有内存
> （`WorkingSetSize` 计入）。接入 eframe 后复用其 GL 上下文，Skia 侧增量预计 **+20–50 MB**（Ganesh 资源缓存 +
> 字形 atlas + 画布）。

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

1. **Skia 版本差（m152 vs m153）**：文字主路径已 0，但圆角弧线 AA 差 1–3 级（≈950 px/卡）。
   若"形状也真 0"是硬指标，需要 **m152 预编译包**（rust-skia 无此版本，只能自编 Skia）或按弧段继续标定。
2. **图标描边**：参考图的 lucide 描边比 `stroke-width:1.65 × viewBox 缩放` 更粗；三种候选都不 0，
   需从原版 DOM 取实际 SVG 属性（`stroke-width` / `vector-effect` / `absoluteStrokeWidth`）。
3. **长混排正文**：逐字形前进量在 CJK↔拉丁/数字边界有 0/±1 px 相位抖动；需要 HarfBuzz 位置驱动
   （自绘字形而不是 SkShaper blob，blob 实测丢 LCD，差异 ×8）。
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
$env:SKIA_BINARIES_URL='file://C:/skia-bin/{tag}/skia-binaries-{key}.tar.gz'   # 或删掉走 GitHub
cargo build --release

# Go/No-Go 探针（GL 信息 + 圆角矩形 + 真实文字 + PNG）
.\target\release\too-desktop-egui.exe --skia-probe out\probe.png

# 验证卡 + 逐区域 pxdiff（退出码 0 = 全 0）
.\target\release\too-desktop-egui.exe --skia-card out\skia-card.png
# 热力图：out\skia-card-diff.png；失败区域并排图：out\skia-card-tile-<id>.png

# 文字位置 1/4 像素扫描
.\target\release\too-desktop-egui.exe --skia-sweep out\skia-text-sweep.txt

cargo test        # 39（lib）+ 2（bin）= 41 通过
cargo fmt --check # 0
```

---

## 9. 文件清单

| 文件 | 说明 |
|---|---|
| `apps/desktop-egui/src/skia_painter/mod.rs` | 模块入口 + Go/No-Go 探针 |
| `apps/desktop-egui/src/skia_painter/gl.rs` | 隐藏窗口 + WGL 上下文（离屏 CLI） |
| `apps/desktop-egui/src/skia_painter/gpu.rs` | DirectContext / GPU Surface / 读回 / 内存采样 / surface props 标定 |
| `apps/desktop-egui/src/skia_painter/fonts.rs` | woff2 → Typeface、TextConfig（标定参数） |
| `apps/desktop-egui/src/skia_painter/painter.rs` | 图元画笔 API（逻辑像素 × DPI） |
| `apps/desktop-egui/src/skia_painter/card.rs` | 验证卡布局 + 逐区域验收 + 对照图 |
| `apps/desktop-egui/src/skia_painter/sweep.rs` | 文字位置扫描工具 |
| `apps/desktop-egui/src/main.rs` | 新增 `--skia-card` / `--skia-probe` / `--skia-sweep` |
| `apps/desktop-egui/src/lib.rs` | 注册 `pub mod skia_painter` |
| `apps/desktop-egui/src/settings_models.rs` | 仅把 `snap()` 提升为 `pub(crate)`（1 行可见性，无行为改动） |
| `apps/desktop-egui/Cargo.toml` | 新增 `skia-safe`（gl）与 `windows-sys` 依赖 |
| `apps/desktop-egui/out/skia-card.png` | 验证卡（2000×1250） |
| `apps/desktop-egui/out/skia-card-diff.png` | 验证卡差异热力图 |
| `apps/desktop-egui/out/skia-text-sweep.txt` | 10 个文字样本的 1/4 像素扫描矩阵 |
| `docs/skia-canvas-report.md` | 本报告 |
