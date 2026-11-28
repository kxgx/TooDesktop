# 文字/DirectWrite/Skia 像素级归零 · 实验报告

> 实验 crate：`native/text-spike/`（独立 crate，未改动其他目录、未做 git 操作）
> 参考图：`docs/pixel-ref/chat-dark.png`（2000×1250，Electron 原版实拍）
> 对照环境：Windows 11、125% DPI、Rust 1.100、Chromium **152.0.7977.65**（Electron 44.1.1）

## 0. 结论（先看这里）

1. **文字可以做到逐像素 0 差异**，而且已经实测拿到：
   - 标题样本「图零零」15px/650：**0/2304 像素差**（整块裁剪，含背景与所有抗锯齿边）。
   - 与 **Chromium 软件光栅路径**对照，三个样本全部 **0 像素差**（时间 0/2520、按钮 0/4046、标题 0/2304；标题按逐字形合成，见 §4）。
2. **对当前参考图（Chromium GPU 合成路径）的全量文字**，自实现 DirectWrite 管线还差 **66 个像素、每个仅差 1 级**：
   - 时间 14/2520（0.556%，占文字/AA 像素 3.24%）
   - 按钮 52/4046（1.285%，占文字/AA 像素 4.40%）
   - 标题 0/2304
   - 这不是字形/位置/光栅误差，而是 **GPU 着色器在 8bit premultiplied 合成时的舍入差**：同一 coverage 掩膜在软件路径可以精确复现（0），GPU 路径只有最后 ±1 的合成舍入。
3. **形状光栅（圆角/描边）单独看**：同一 DOM 几何下，Chromium GPU 与软件路径已经差 526/46875 像素（max 39）；因此「Skia CPU 渲染形状」也不会自动等于 GPU 参考图。**要文字+形状同时对 GPU 参考图真 0，必须使用与 Chromium 同源、同版本的 Skia GPU（Ganesh/Graphite）后端**，CPU Skia 只能对齐软件参考。
4. 体积/内存不再是限制：
   - `skia-safe 0.153.3`（预编译静态，LTO+strip）最小「文字+形状+PNG」exe **3.26 MB**；全量接入预计增量约 3–8 MB。
   - 带 2000×1250 raster surface + 字体管理器 + 文字/形状绘制的 Skia 进程峰值工作集 **18.46 MB**；接入 egui 预计新增 10–30 MB，远低于 100 MB。
5. **推荐**：
   - 如果「全量文字与形状对 Electron GPU 截图真 0」是硬指标：**Skia GPU 全画布渲染**（替换 egui 的重绘层），而不是继续在 egui/skrifa 或纯 DirectWrite 上抠。
   - 如果只要求「文字接近 0、且不想换渲染器」：本实验的 **DirectWrite + Skia LUT + 565/premultiplied 自定义合成**已经可在近白文字上 0、彩色小字上仅 ±1；工期约 1–2 周。形状仍需另做。

---

## 1. 实验对象与样本

所有坐标均为**设备像素**（CSS×1.25）；基线由 Blink 行盒公式（`top_dev = round(box_top×1.25)` 后加半行距与 ascent）标定，位置与参考图逐像素对齐。

| 样本 | 文案 | CSS 字号/字重 | 前景/背景 | origin_x / baseline(dev) | 裁剪框 |
|---|---|---|---:|---:|---|
| s1-time | `今天 09:20` | 11px / 400 | `#92929d` / `#242427` | 1685.03125 / 287 | (1677,266)-(1761,296) |
| s2-title | `图零零` | 15px / 650 | `#ededf0` / `#242427` | 1476.0 / 121 | (1468,98)-(1540,130) |
| s3-button | `开始语音聊天` | 14px / 500 | `#2a1520` / `#f08aa8` | 772.125 / 1174 | (765,1150)-(884,1184) |

字体：`assets/fonts/TooDesktopSans-{400,500,650}.ttf`，由 Electron 的
`TooDesktopSans.woff2`（Noto Sans SC Variable 子集）用 fontTools 解压/实例化而来；
另备 `TooDesktopSans-VF.ttf` 用于验证 DWrite 变量轴。

## 2. 方法

### 2.1 DirectWrite 覆盖度直采

- `DWriteCreateFactory(SHARED)` → `CreateFontFileReference` → `CreateFontFace(TRUETYPE)`。
- 字形：`GetGlyphIndices` + `GetDesignGlyphMetrics`，按 `em/upem` 换算 advance（与 Chromium 的
  CJK/数字 advance 对照一致，误差 <0.02 设备像素）。
- 每个字形单独 `IDWriteFactory2::CreateGlyphRunAnalysis`：
  - `DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC`
  - `DWRITE_GRID_FIT_MODE_DISABLED`
  - `DWRITE_TEXT_ANTIALIAS_MODE_CLEARTYPE`
  - 基线 origin 为绝对设备坐标（含 1/4 子像素相位）
- `GetAlphaTextureBounds` + `CreateAlphaTexture(DWRITE_TEXTURE_CLEARTYPE_3x1)` 取 **RGB 3×1 coverge**。
- 该模式不是猜的：Noto Sans SC 的 `gasp` 表 version 1、range 0–65535、flags 含
  **SymmetricSmoothing**，Skia 的 `SkScalerContext_DW` 因此固定选 `NATURAL_SYMMETRIC`；
  字体无 `fpgm/prep/cvt`，gridfit 关闭；实测 4 种模式×2 gridfit×4 相位中，该组合最优。

### 2.2 Chromium 的 γ/contrast 标定（关键）

Skia 的 `SkTMaskGamma<3,3,3>` 用**文字前景色的 3bit 规范化通道**选 256 项 LUT：

1. `row_index = channel >> 5`，`src_i = sk_t_scale255<3>(row_index)`；
2. 用 sRGB（gamma=0）与 contrast 建表（`src + (1-src)*contrast*src`，
   `adjusted_contrast = contrast * to_linear(1-src)`）；
3. coverage 逐通道查表 → `SkPack888ToRGB16`（R5/G6/B5）；
4. 与实测反推的掩膜全局拟合，得到本机 Electron 44.1.1 的
   **有效 contrast = 1.0、gamma = 0（sRGB）**：
   - 82–123 个不同 coverage 值/通道，全部 0 误差（时间、按钮样本）；
   - 对照：系统 `IDWriteRenderingParams` 为 gamma=1.8 / enhanced_contrast=0.5，
     说明 Chromium 没有采用 DWrite 系统参数，而是其内建 Skia 常量（Electron 44 构建中
     `SK_GAMMA_CONTRAST` 有效值为 1.0）。
   - **风险**：contrast 可能随 Electron/Chromium 版本改变；跨版本必须重标定。

### 2.3 两条合成路径

**CPU（软件 Chromium / `SkRasterPipelineBlitter` 的 LCD16 路径）**

```text
m = upscale_31_to_32(mask5)             // 0..32
out = dst + ((src - dst) * m >> 5)       // Skia blend_lcd16_opaque
```

**GPU（Chromium 152 实际参考路径）**

```text
cov8 = 565 位扩展：R5/B5 -> (v<<3)|(v>>2), G6 -> (v<<2)|(v>>4)
src_premul = (src * cov8 + 127) / 255
dst_premul = (dst * (255 - cov8) + 127) / 255
out = min(255, src_premul + dst_premul)
```

- 565 位扩展方式通过「白字黑底」样本反推，R/G/B 全部 0 差异；
- premultiplied 两步合成为主公式，标题样本整块 0/2304。

### 2.4 用 Electron 44.1.1 复现参考图

`tools/chromium/` 是一个最小 Electron 页面：@font-face 加载同一个 woff2，
用参考图的 CSS 几何放置三个样本，用 `Page.captureScreenshot`（Playwright 用的同一个 CDP 调用）
截取 2000×1250 设备图。

- **GPU 模式**：三个样本与 `docs/pixel-ref/chat-dark.png` **全部 0 像素差**，
  即参考图确实由 GPU 合成路径产生，且采样环境可本地复现。
- **`--software` 模式**：三个样本差异分别为 484/389/895 像素（max 7/3/4），
  这就是「软件 Chromium/Skia CPU」与参考图的固有差距。

## 3. 参数标定结果

| 参数 | 扫描范围 | 最优/结论 |
|---|---|---|
| Rendering mode | Natural / NaturalSymmetric / GdiClassic / GdiNatural | **NaturalSymmetric**（gasp 表决定） |
| Grid fit | on / off | **off**（字体无 hint） |
| Antialias | ClearType 3×1 | **ClearType**（参考图有彩色亚像素边） |
| Subpixel phase | exact / 1/4 / 1/4-floor / 1/8 | **1/4**（标题 0 相位；时间/按钮取整到 1/4） |
| LUT gamma | 0(sRGB) / 1.0 / 1.4 / 1.8 / 2.2 | **0（sRGB）** |
| LUT contrast | 0.3…1.2，步长 0.005 | **1.0**（全 coverage 反推 0 误差） |
| 565 → 8bit | /31、/63、bit replication | **bit replication** |
| GPU 合成 | 单步 float、两步 premul、±127/±128 | **两步 premul +127**（标题 0） |

## 4. 逐样本差异（数据均来自实测）

### 4.1 DirectWrite + GPU 合成 vs 参考图（最终自实现路线）

| 样本 | 裁剪像素 | 差异像素 | 裁剪占比 | 文字/AA 像素 | 文字像素占比 | 最大通道差 |
|---|---:|---:|---:|---:|---:|---:|
| s1-time | 2520 | **14** | 0.556% | 432 | 3.24% | **1** |
| s2-title | 2304 | **0** | 0.000% | 771 | 0.00% | **0** |
| s3-button | 4046 | **52** | 1.285% | 1183 | 4.40% | **1** |

- 全部差异均为 ±1；没有任何字形位移（ink bbox 与参考图完全一致）；
- 14/52 的残差来自 GPU 着色器的 premultiplied 8bit 舍入；若用非标准 offset 拟合可降到
  全局 3 个像素，但这不是可解释的公式，不作为结论。

### 4.2 DirectWrite + CPU（Skia LCD16）合成 vs Chromium 软件路径

| 样本 | 差异像素 | 最大差 | 说明 |
|---|---:|---:|---|
| s1-time | **0 / 2520** | 0 | 完全一致 |
| s2-title | **0 / 2304** | 0 | 逐字形合成；raw max 合并会产生 1 个重叠像素假差异 |
| s3-button | **0 / 4046** | 0 | 完全一致 |

这证明 **DirectWrite coverage + Skia LUT + LCD16 blend 本身可以逐像素 0**；
当前参考图剩余的 ±1 完全来自 GPU 合成层。

### 4.3 Chromium 软件 vs 参考图（GPU）

| 样本 | 差异像素 | 最大差 | 含义 |
|---|---:|---:|---|
| s1-time | 389 | 3 | 用 Skia CPU/Chromium --disable-gpu 只能到软件结果 |
| s2-title | 484 | 7 | 同上 |
| s3-button | 895 | 4 | 同上 |

**结论：如果最终选「Skia CPU（raster surface）」，无法对齐这份 GPU 参考图。**

### 4.4 形状光栅（圆角/描边）可行性

在同一个 Electron 页面加入与参考图同几何的元素：36×36 圆形按钮、36×36 lucide ArrowUp
（1.65 user-unit stroke）、120×30 / r16 1px 边框胶囊；截 GPU 与 software 两张图：

| 对比 | 差异像素 | 占比 | 最大差 |
|---|---:|---:|---:|
| 形状区域 GPU vs software（Chromium 自己的两条路径） | **526 / 46875** | 1.12% | 39 |

用 `skia-safe` CPU surface 按 1.25 缩放重画同几何再对照：

| 对照 | 差异 | 说明 |
|---|---:|---|
| Skia CPU vs Chromium software（圆角） | 21 px | 仅 AA 边；同源但 m153 vs m152 有微小差 |
| Skia CPU vs Chromium software（图标描边） | 74 px | 修正 stroke 缩放后；几何/版本差 |
| Skia CPU vs Chromium software（胶囊边框） | 591 px | 本次快速重画未精确复刻 CSS border-box/圆角内缩，属几何未标定 |
| Skia CPU vs Chromium **GPU** | 约 900 px | GPU 路径与 CPU 路径本来就不同（见上表 526） |

**判断**：
- 同一 Skia 光栅器 + 完全相同的几何（border-box、stroke 缩放、圆角半径）→ CPU 对齐
  Chromium **software** 是可行的；但版本（m152 vs m153）和颜色空间必须钉死，AA 仍可能差几十像素。
- 对齐当前 **GPU 参考图**，必须用 **Skia GPU（Ganesh/Graphite）**；CPU Skia 不够。
- 验证方法：在 `tools/chromium/` 页面固定盒模型/DPR，分别截 GPU 与 software；
  用 `skia-safe` 以同几何、同 surface props 渲染，`pxdiff` 三方对照，先把软件对齐到 0，
  再切 GPU 后端对齐 GPU；任何一项不能 0 就不进入集成。

## 5. 体积与内存实测

### 5.1 二进制体积（skia-safe 0.153.3）

- 预编译静态 Skia（`skia-binaries-...tar.gz` 5,165,969 B），Rust `--release` + LTO + strip。
- 最小可运行程序（raster surface + 字体管理器 + 圆角/描边/文字 + PNG 编码）：
  **3,261,440 B ≈ 3.11 MiB**（`skia-size/target/release/skia-size.exe`；LTO/strip 后会有几 KB 波动）。
- 只画形状的版本：3,198,464 B ≈ 3.05 MiB。
- 动态链接：skia-safe 的 binary-cache 只发行静态库，本次没有可复现的 DLL 目标；
  动态 Skia 需自行用 GN 编译 `skia.dll`（预计 15–40 MB 额外文件）。由于用户已明确
  「体积不是限制」，不作为决策项；静态 3–8 MB 增量足够，且部署更简单。

### 5.2 内存

- Skia 进程（2000×1250 raster surface + FontMgr + 文字/形状 cache）：
  **峰值工作集 18.46 MB**（Windows Process.PeakWorkingSet64 采样）。
- 其中 2000×1250 RGBA8 surface 本身 10 MB；接入 egui 再增加纹理/上下文，
  预计新增 **10–30 MB**，全应用远低于 100 MB 目标。
- GPU 后端会多出 GrDirectContext、glyph atlas、GL 纹理；估计 +20–50 MB，仍可控。

## 6. 接入 egui 的方案

### 方案 A（推荐，若「全量文字+形状对 GPU 参考图真 0」是硬指标）：Skia GPU 全画布

1. 依赖：`skia-safe = "=0.153.3"`（m153，最接近 Chromium 152；若能拿到 m152 构建则更好），
   静态链接；启用 `gl`/`gpu`/`textlayout` 特性。
2. 共享 eframe/glow 的 GL context，创建 `GrDirectContext`；用 FBO 0 包一个
   `SkSurface`（2000×1250，`kRGB_H_SkPixelGeometry`，`SkSurfaceProps` 的
   contrast=1.0、gamma=sRGB），或先离屏 surface 再作为 `egui::TextureHandle` 全屏贴回。
3. 用 Skia 绘制全部文本与形状；字体继续用同一 woff2/静态实例（Skia `FontMgr` 从内存加载）。
   文本模式保持 NATURAL_SYMMETRIC、gridfit off、LCD、1/4 相位；LUT 由 Skia 自身完成。
4. 布局：可继续用 egui 算布局，只把绘制换成 Skia；或整页画布交给 Skia，egui 只做输入/命中。
5. 验收门：与 `docs/pixel-ref` 做整图 `pxdiff`；分别测文字区、形状区；必须 0 才继续。
6. 风险：m152/m153 差异、GL/ANGLE 状态与 egui 冲突、MSAA/颜色空间、字体加载路径；
   工期粗估 **3–5 周**（含回退与双路径）。
7. 如果 GPU 后端短期不可行：**Skia CPU 离屏 + egui 纹理**只能对齐 Chromium 软件路径，
   对当前 GPU 参考图仍有 §4.3 的几百像素差，不满足真 0。

### 方案 B（轻量，文字 0/±1；工期 1–2 周）：DirectWrite + 自定义合成

1. 新建 `too-text` 模块：封装本 spike 的 DirectWrite coverage、LUT（contrast=1.0）、
   565/bitrep、GPU premul（或 CPU LCD16）合成。
2. egui 接入：
   - 文本背景不透明时，最简单：CPU 预合成整段文字到背景色位图，作为纹理贴到 egui
     （0 差异，但每段文字/每次换背景需重合成，缓存键含文字+颜色+位置+DPR）。
   - 需要透明/重叠/任意背景时：上传 3 通道 coverage 纹理，egui 自定义 glow shader 逐通道
     `premul(src,cov)+premul(dst,1-cov)`；整数舍入按本报告公式。
3. 字形缓存、亚像素相位、DPI 变化、字体回退（中文/emoji）需覆盖；建议保留 egui 的
   layout，仅替换 raster/blend。
4. 风险：剩余 ±1（彩色小字 3–4% AA 像素）、形状仍需另做 Skia 或解析 AA；工期 1–2 周。

### 方案 C（不推荐）：继续 egui/skrifa 灰度 AA + 调 gamma
本报告已证明字形位置/基线/字重可以 0 位移，但灰度 AA 与 LCD 彩色覆盖度是**信息量差异**，
不是参数问题；调 gamma 只能降低像素差，无法到 0。

## 7. 复现

```powershell
# 主 spike（DirectWrite + 两条合成模型）
cd native/text-spike
cargo test                         # 13 项，含参考图 GPU 回归
cargo run --release -- sweep --out out3
cargo run --release -- probe       # 字体度量、系统 DWrite 参数、coverage bbox

# Chromium 152 ground truth（需 Electron 44.1.1）
# tools/chromium/main.cjs 用 --software 切换软件路径
<electron.exe> tools/chromium/main.cjs --out tools/chromium/out/gpu.png --no-sandbox
<electron.exe> tools/chromium/main.cjs --software --out tools/chromium/out/sw.png --no-sandbox

# Skia 体积/形状/内存探针（预编译二进制缓存）
cd native/text-spike/skia-size
$env:SKIA_BINARIES_URL='file://C:/skia-bin/{tag}/skia-binaries-{key}.tar.gz'
cargo build --release
.\target\release\skia-size.exe --big
```

## 8. 关键文件

| 文件 | 说明 |
|---|---|
| `src/lcd.rs` | Skia LUT / 565 / CPU 与 GPU 合成，含逐像素单元测试 |
| `src/dwrite.rs` | DirectWrite 字体、coverage、bitmap target、系统 rendering params |
| `src/samples.rs` | 三个参考样本的文本/字号/颜色/几何/基线 |
| `src/reference.rs` | 参考图加载、裁剪、严格 0 容差 diff |
| `src/main.rs` | probe / sweep / native / dump 命令；GPU 参考图回归测试 |
| `tools/chromium/main.cjs` | Chromium 152 GPU/software 截图 harness |
| `tools/chromium/index.html` | 与参考图同几何的三段文字 + 形状 + 白字黑底探针 |
| `skia-size/` | skia-safe 0.153.3 体积/内存/形状探针 |
| `out3/` | 三样本最佳渲染、coverage raw、diff、CSV |

## 9. 局限与风险

1. **GPU 参考**：当前参考图是 GPU 合成；DirectWrite 自实现只差 66 个 ±1 像素，但尚非数学 0。
   要承诺全量 0，必须选 Skia GPU 或继续逆向 GPU shader 的 half/舍入语义（不建议）。
2. **contrast=1.0 是经验标定**，依赖 Electron/Chromium 版本与机器；换版本/换机后需重新跑
   白字反推和 coverage 拟合。
3. **形状**：本实验只做了快速可行性探针；Skia CPU vs Chromium software 的 21/74/591 像素
   说明版本和盒模型标定是必须的，但同源路径明确可行；GPU 形状需 GPU Skia。
4. **字体**：静态实例与 DWrite 变量轴在本机 coverage 完全一致（0 字节差异）；跨机/跨字体
   版本仍需复验。
5. **参考图范围**：三个样本覆盖小/中/彩色背景文字；emoji、彩色字体、回退字体、RTL 未测。
