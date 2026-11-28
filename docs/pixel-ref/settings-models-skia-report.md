# 「设置 → 模型」屏幕 · Skia GPU 画笔迁移与像素复验报告

> 本报告**取代** `docs/pixel-ref/settings-models-report.md`（egui 画笔版）：屏幕绘制已全部
> 迁移到 Skia GPU，旧 egui 绘制函数已删除；旧报告里的 2.1253%（容差 ±2）是 egui 画笔口径，
> 保留作历史对照，不再是本屏的验收数字。
>
> 任务：把已像素级达标的「设置 → 模型」屏从 **egui 画笔**迁移到 **Skia GPU（Ganesh/GL）画笔**
> （真 0 路线），按新基线复验，并为其余 9 屏留下迁移清单。
>
> - 工作目录：`apps/desktop-egui/`（新增 `src/skia_painter/live.rs`、`src/skia_painter/screen.rs`、
>   `src/pixels.rs`、`src/egui_pen.rs`；重写 `src/settings_models.rs` 的绘制层；其余目录未动）
> - 参考图：`docs/pixel-ref/settings-models-dark.png`（Chromium 152 实拍，2000×1250）
> - 验收基线：`docs/pixel-baseline.md`（文字 0；圆弧/图标 AA 允许版本级残差；单屏 ≤0.52%、无结构位移）
> - 迁移清单（其余 9 屏）：`docs/skia-screen-migration-guide.md`

---

## 1. 结论（先看这里）

| 项 | 数值 |
|---|---|
| **容差 0 差异** | **4,711 / 2,500,000 = 0.1884%**（基线 0.52%，**PASS**） |
| 迁移前（egui 画笔，同一参考图，容差 0） | 76,132 = 3.0453% |
| 迁移前（egui 画笔，容差 ±2，历史报告口径） | 53,132 = 2.1253% |
| 最大通道差 | 167（仅 232 px > 64；10.3% 的差异像素只差 1 级） |
| 差异包围盒 | (24,14)-(1803,1191)：全部落在文字/图标/圆弧/位图边缘，无整块 |
| 1 物理像素线（顶栏/侧栏/设置导航/头部分隔） | **0 差异**（4 个区域，逐像素） |
| 卡片/按钮 1px 边框 | 6 px（8 段，最大差 **1**） |
| 文字 | 20 个文字区域合计 **1,371 px**；6 个区域（设置导航 12 段、就绪、下载标题、按钮文案、底注）**逐像素 0** |
| 图标 | 2,022 px（21 个）；**每个图标亚像素平移扫描的最优位移都是 (0,0)** → 几何对齐，残差为描边 AA |
| 圆弧 | 758 px（卡片圆角 296【max 1】、按钮圆角 224、焦点环 219 + 活动块圆角 19） |
| 位图（品牌图标） | 386 px（Chromium 的 128→26px 缩放滤镜不可精确复现，见 §5.4） |
| **结构位移** | **无**：`shift-scan` 全部元素最优位移 (0,0)（无位移能改善）；28 个文字区域里 26 个质心 \|dx\|≤0.09 设备像素，两个长混排段 ≤0.26 设备像素（亚物理像素级相位） |
| **双通道一致** | `--screenshot`（窗口 FBO 0）与 `--skia-screen`（离屏 GPU surface）PNG **SHA-256 完全相同**：`E7E40ADF…A7DF63` |
| **确定性** | 连续两次窗口截图 SHA-256 相同；live 帧数 4 帧/次 |
| 测试 / 格式 | `cargo test` **52 通过**（50 lib + 2 bin）；`cargo fmt --check` 0 diff |
| 回归 | `--skia-card` 仍为 912（与基座基线一致）；chat 屏（仍 egui 画笔）截图正常；其余 9 屏占位壳正常 |

渲染/内存：离屏整屏 **897 ms**（含 GL/Skia 上下文创建 + 2000×1250 读回）。
工作集 **180.0 MiB 峰值 / 51.6 MiB 空闲**（含 5 份解码 ttf ≈40 MiB 与 NVIDIA GL 上下文）。
窗口路径不新建上下文（复用 eframe 的 GL），增加的内存只是 Ganesh 资源缓存 + 字形 atlas。

---

## 2. 接入方式（eframe/glow + PaintCallback）

分工：**egui** 只负责窗口/输入/布局与 `PaintCallback` 的裁剪矩形；**Skia** 负责整屏绘制。

```text
eframe App::ui
  └─ CentralPanel::show
       └─ screens::render_screen(ui, theme, screen, &SkiaHost)
            └─ ScreenDef.skia = Some(settings_models::draw)
                 └─ SkiaHost::paint(ui, draw)                 // skia_painter/live.rs
                      └─ egui::PaintCallback { rect: ctx.content_rect() }
                           └─ egui_glow::CallbackFn（渲染线程）
                                ├─ SkiaLive::new()            // make_win() 复用当前 WGL 上下文
                                └─ SkiaLive::draw_frame()     // FBO 0 → SkSurface → draw(Painter)
                                     ├─ ctx.reset(None)       // 丢弃 egui 改过的 GL 状态
                                     ├─ wrap_backend_render_target(BottomLeft RGBA8, RGB_H props)
                                     ├─ settings_models::draw(&mut Painter)   // 逻辑像素 × 1.25
                                     ├─ flush_and_submit()
                                     └─ reset_gl_texture_bindings()
```

关键实现点（报告 §6.2 的草稿在本机实测有三处需要修正，已按实测落地）：

1. **`SkiaLive` 不放 `Mutex`**：skia-safe 0.153 的 `DirectContext` **不是 `Send`**，而
   `egui_glow::CallbackFn` 要求 `Send + Sync`。改为「渲染线程 thread-local 会话表 + 回调只捕获
   `u64` 会话 id」（结构上保证 Skia 对象只在拥有 GL 上下文的线程被碰）。
2. **回调矩形用 `ctx.content_rect()`**：`CentralPanel` 有 8 点内边距，`ui.max_rect()` 是
   `(8,8)-(1592,992)`；曾用它当回调矩形，导致 2000×1250 截图整体错位 **+10 物理像素**
   （pxdiff 9.12%）。整屏绘制用绝对 CSS 坐标，回调矩形必须是整窗且不做画布平移。
3. **`make_gl` 签名**（0.153.3）：`backend_render_targets::make_gl((w,h), sample_count, stencil_bits,
   gl::FramebufferInfo { fboid: 0, format: gl::Format::RGBA8.into(), protected: Protected::No })`。
4. **退出顺序**：`eframe::App::on_exit` 里 `host.shutdown()`（`DirectContext` 必须先于 GL 上下文
   析构，否则 Ganesh 释放纹理时没有 current context，进程挂死）。
5. **截图 DPI 钉死**：参考图是 1600×1000 CSS @125% = 2000×1250 设备像素。`--screenshot` 模式把
   `pixels_per_point` 固定 1.25、并用 Win32 `SetWindowPos` 把客户区钉到 2000×1250
   （`capture::set_client_size`）。本机当前会话是 **100% 缩放**（`AppliedDPI=96`），没有这一步
   采集图会是 1600×1000、与参考图尺寸不一致——这也是迁移后的一个新保障（验收与采集机缩放无关）。

---

## 3. 绘制层迁移（egui 画笔 → Skia 画笔）

`src/settings_models.rs` 现在只含：设计令牌 / 文案常量 / 几何基线 / **一个 `pub fn draw(&mut Painter)`**。
旧 egui 绘制函数（`draw_appbar` 等 egui 版、`install_once`、SVG 展平、`brand_texture`）全部删除；
仍被 chat 屏使用的 egui 画笔挪到 `src/egui_pen.rs`，几何基线（`PHYS/HAIR/snap/rect_px/baseline`）
抽到 `src/pixels.rs`，两套画笔共用同一份数值（避免双份维护）。

映射表见 `docs/skia-canvas-report.md` §6.3 与迁移清单 §1。本屏实际的取舍：

| 图元 | 处理 | 依据 |
|---|---|---|
| 背景/底板/活动块/色块 | `fill_rect` / `fill_rrect` | 四边吸附后逐像素 0 |
| 不透明卡片（模型卡/下载卡/H3 卡） | `border_rrect_over`（先边框色再内圆角，两遍覆盖） | 与 Chromium 的 box 绘制顺序一致，圆弧差最小 |
| 无填充描边按钮（打开文件夹/重新检测） | `stroke_rrect`（外 rrect − 内 rrect 环带） | 与 CSS `border` 语义一致 |
| 焦点环 | `stroke_rrect(ring, r=15.2, w=1.6)` | CSS `outline` 圆角 = `border-radius(12) + outline-offset(3.2)`；实测 15.2 最优（16.0 时圆角 268 px，15.2 时 228 px） |
| 1 物理像素线 | `fill_rect(..., y+0.8)` | 4 条线 **0 差异** |
| 文字 | `text` / `text_spaced`（x **不吸附**，基线 `pixels::baseline`，逐字形量化 1/64 设备像素） | 基座标定，§4 记录 |
| 图标 | `icon(name, snap(x), snap(y), size, c)`（`Path::from_svg`，stroke 1.65 用户单位，圆头圆角） | paint offset 吸附更准 |
| `<details>` 三角 | `fill_polygon`，**不吸附**，顶点按参考图覆盖率反解 | 左缘落在半设备像素（整列 50% 覆盖） |
| 品牌位图 | `image` 的 `FilterType::Triangle` 预缩放到 26×26 → `image_rgba` 1:1 设备像素 | 见 §5.4 |
| 字体 | `skia_painter::fonts::Weight`（400/500/600/650 + wordmark），rustybuzz 整形 | 与 egui 版同一批 ttf |

---

## 4. 归零迭代记录（每轮都落盘复验）

| 轮次 | 容差 0 差异 | 动作 | 关键变化 |
|---|---:|---|---|
| 基线（egui 画笔，迁移前） | 76,132（3.0453%） | — | 文字为主（±2 口径下 92.3%） |
| 1 | 7,297（0.2919%） | 首版 Skia 绘制（机械替换全部画笔调用，文字 x 不吸附） | 一次通过 0.52% 基线 |
| 2 | 5,155（0.2062%） | **手风琴 summary 文字 x 559.2 → 559.55**（参考图真实原点是 699.5 设备像素，egui 版吸附到 699.0；半个设备像素相位差 = 2,142 px） | manual 段 2,156 → **14** |
| 3 | 5,114（0.2046%） | **`<details>` 三角去吸附**（左缘 546.8 CSS = 683.5 设备像素，整列 50% 覆盖；顶点超采样拟合） | tri:manual 37→17（max 112→4） |
| 4 | 5,078（0.2031%） | **焦点环圆角 16 → 15.2**（= 12 + 3.2，CSS outline 语义） | 焦点环 268 → 228 |
| 5 | 4,843（0.1937%） | **wordmark 字体实例 opsz 13 → 36**（Chromium 对系统安装的 Segoe UI Variable 不应用 `font-optical-sizing:auto`，用 Display 族默认光学尺寸） | wordmark 572→337（max 162→79） |
| 6 | **4,711（0.1884%）** | **页头第 3 段 x 1252.8 → 1253.1**（+0.3 设备像素，1566.375 恰在 1/64 网格上；egui 版该值被吸附到 1566） | header-p1 232→100（max 93→41） |

> 说明：第 2/6 轮都是「egui 版为补偿 ab_glyph 整像素网格而吸附过的值」在 Skia 下必须还原为
> 参考图的分数像素位置——这正是 `docs/skia-canvas-report.md` §3.3 的结论在真实屏幕上的复现。

---

## 5. 差异归因（4,711 px）

`python tools/classify-screen.py out/settings-models-skia.png`（互不重叠区域，每个像素只归一类）：

| 类别 | 差异 | 占比 | 最大差 | 归因 |
|---|---:|---:|---:|---|
| SVG 图标描边 | 2,022 | 42.9% | 96 | m152/m153 描边覆盖率 AA；**21 个图标逐个做亚像素平移扫描，最优位移全部 (0,0)** → 几何/尺寸/线宽已对齐 |
| 文字 | 1,371 | 29.1% | 125 | 见 §5.1：wordmark 337 + 混合 CJK/Latin 的「更多」行 689 占 75% |
| 圆弧/圆角 | 758 | 16.1% | 73 | 卡片圆角 296（max **1**）、按钮圆角 224（max 9/12）、焦点环 219 + 活动块圆角 19 |
| 品牌位图 | 386 | 8.2% | 42 | Chromium 的 128→26 设备像素缩放滤镜（双线性族）不可精确复现，见 §5.4 |
| 警告圆点 | 66 | 1.4% | 167 | 参考图的点是 8×9 设备像素的「压扁圆」（非正圆），见 §5.3 |
| 折叠三角 | 48 | 1.0% | 103 | 参考图三角的右缘覆盖率曲线不规则（非纯三角），见 §5.2 |
| 1px 边框 | 6 | 0.1% | 1 | 直边逐像素一致，仅按钮边框圆角交汇处 |
| 1px 线（顶栏/侧栏/导航/头部分隔） | **0** | 0% | 0 | 逐像素一致 |
| 未归类 | 54 | 1.1% | 6 | 按钮圆角旁 2–3 px 的覆盖率差 |

差异强度：`delta=1` 484（10.3%）、`2–4` 546（11.6%）、`5–16` 1,184（25.1%）、`17–64` 2,265（48.1%）、
`>64` 232（4.9%），最大 167。**最小可见差异 = 描边/字形边缘 ±1 覆盖率级**。`>64` 的 232 px 分布：
文字 151（wordmark / Latin 子串，max 125）、图标 55（max 96）、圆弧 12、警告圆点 7（max 167）、
三角 7（max 103）。

### 5.1 文字（1,371 px；20 个区域中 6 个逐像素 0）

- **逐像素 0**：设置导航 6 个标签 + 6 个提示（12 段）、`0 / 7 已就绪`、`一键下载本地模型`、
  `打开模型文件夹`、`开始下载`、`模型文件夹：软件数据 / models`、h2「模型」。
- **≤25 px**：`h1` 2、header 行 2 7、breadcrumb 10、sidebar-nav 8、sidebar-bottom 14、manual 14、
  btn2 20、dl-line1 2、header 行 1 100（分段绘制，尾段相位残差 41 级）。
- **两处主残差**：
  1. **wordmark 337 px（max 79）**：字体光学尺寸修正后（opsz 36）墨迹质量比参考图仍多 3.7%，
     属 Segoe UI Variable 实例化与 DirectWrite 变体插值的亚像素差；位置质心差 0.25 设备像素。
  2. **「更多：本地视频生成 · MiniMax H3」689 px（max 125）**：CJK 段 **0 差异**，Latin 子串
     （`MiniMax H3`）在行内向右偏 ≤0.26 设备像素（质心），是 Chromium 侧 HarfBuzz+Blink
     对该混排行 Latin 子串前进量与我们 rustybuzz 整形的差（≈0.1%）。没有拆行硬调——拆行会引入
     新的相位错位，且这是版本级差异。
  3. 其余小残差同理（`hw` 82、`dl-line0` 86：都含 Latin 混排）。

### 5.2 折叠三角（48 px）

参考图的 `<details>` 标记不是纯三角：右缘覆盖率在中间两行出现不规则跳变（8.38→8.08→7.46→7.74），
是 Chromium 对 `::marker` 路径的栅格化细节。左缘/上下顶点已按 16×16 超采样拟合到覆盖率误差 1.0
（左缘 683.5 设备像素整列 50%），残差是右缘不规则的形状差，非位移（平移扫描 (0,0) 最优）。

### 5.3 警告圆点（66 px；2 个点）

参考图的点不是正圆：中心行 8 个整像素、上下各 4 行带渐变，覆盖率反解为 **8.1×10 设备像素的椭圆**
（CSS 7px 圆点在 125% DPI 下的吸附形态）。当前用 `fill_circle(200.8, 947.6, 3.5)`（侧栏）与
`(451.6, 482.8, 3.5)`（设置导航），圆心与参考图质心一致；残差 34+32 px、max 167 是形状差。
（若要继续压：给画笔加 `fill_ellipse` 并按反解参数绘制，预计可降到 ~10 px；本屏未做，见 §8。）

### 5.4 品牌位图（386 px；max 42）

`<img>` 的实际绘制矩形被 Chromium 吸附为整设备像素 (38,14)-(64,40)（26×26 设备像素）。
离线对比缩放核（128→26，Python 超采样/整像素落地）实测最接近 **双线性族**：`Lanczos3` 有
454 px `>2` 级差（max 33），双线性 288 px（max 17）→ 采用 `FilterType::Triangle` 预缩放。
实际渲染残差 **386 px（max 42，`>2` 级 263 px，均值 3.4）**，差异来自 Chromium GPU 图像采样核
与预乘合成舍入不可精确复现；质心偏差 <0.1 设备像素（非位移）。

---

## 6. 结构位移检查（结论：无）

1. **逐元素亚像素平移扫描**（`tools/shift-scan-screen.py`，±2 设备像素、0.25 步长，判据=平均绝对误差）：
   **全部 66 个区域的最优位移都是 (0,0)**（没有任何位移能减少差异），包括所有文字块、图标、
   卡片圆角、焦点环、三角、圆点、位图。
2. **墨迹质心**（`tools/text-centroid.py`，覆盖率加权、对 LCD 相位不敏感）：28 个文字区域中
   **26 个** `|dx| ≤ 0.09`、`|dy| ≤ 0.03` 设备像素；仅 wordmark、more-Latin 两段 ≤0.26 设备像素
   （亚物理像素级，且无逐字递增漂移）。
3. **直线/边框逐像素**：4 条 1 物理像素线 **0 差异**；卡片/按钮边框 8 段共 6 px、最大差 1。
4. **整块检查**：差异包围盒 (24,14)-(1803,1191) 内无实心块差异；热力图
   `out/settings-models-skia-diff.png` 上差异只沿字形/描边轮廓分布，无重影/错位文本。

---

## 7. 双通道与确定性

| 通道 | 命令 | 差异（容差 0） | SHA-256 |
|---|---|---:|---|
| 窗口（PaintCallback → FBO 0 → PrintWindow） | `--screenshot out/settings-models-skia.png --screen settings-models` | **4,711** | `E7E40ADF…A7DF63` |
| 离屏（隐藏 WGL + GPU surface + readPixels） | `--skia-screen out/settings-models-skia-offscreen.png` | **4,711** | `E7E40ADF…A7DF63` |

两条通道的 PNG **逐字节相同**：说明 FBO 0 + `SurfaceOrigin::BottomLeft` + 复用 eframe GL 上下文的
渲染与离屏 GPU surface 完全一致（没有 DPI/方向/颜色空间差异）。连续两次窗口截图同样逐字节相同
（确定性）。窗口路径每次截图渲染 4 个 Skia 帧（`skia_frames=4`，另含 1 帧用于把客户区钉到 2000×1250）。

---

## 8. 已知残差与后续（不影响本次验收）

1. **m152 vs m153 的解析 AA**（沿用 `docs/pixel-baseline.md` 的裁定）：图标 2,022 + 圆弧 758 中
   绝大部分属此类。拿到 m152 预编译包后重跑本屏即可再降（无需改屏代码）。
2. **混合 CJK/Latin 行的 Latin 子串前进量**（≈0.1%）：`MiniMax H3`、`NVIDIA…GB`、`TA 的声音…` 三处
   合计 ≈860 px。属 Chromium HarfBuzz 侧差异，不建议逐行硬调。
3. **警告点形状**：加 `fill_ellipse` 并按 8.1×10 设备像素绘制，预计 66 → ~10 px（可选）。
4. **`<details>` 三角右缘**：如拿到 Chromium 的 `::marker` 路径参数可直接画路径（当前用三顶点近似）。
5. **品牌位图**：如能确认 Chromium 的图像采样核（bicubic/mipmap），可换用 Skia 的
   `SamplingOptions::Cubic` 直接采样 128px 源图，预计 386 → ~100 px（可选）。

---

## 9. 复现

```powershell
cd apps/desktop-egui
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
cargo build --release

# 验收通道 1：窗口实拍（自动钉 125% + 客户区 2000×1250）
.\target\release\too-desktop-egui.exe --screenshot out\settings-models-skia.png --screen settings-models

# 验收通道 2：离屏整屏（同代码、同 props；数字应与通道 1 完全一致）
.\target\release\too-desktop-egui.exe --skia-screen out\settings-models-skia-offscreen.png

# 逐像素对比（容差 0）
.\target\release\pxdiff.exe out\settings-models-skia.png ..\..\docs\pixel-ref\settings-models-dark.png --threshold 0 --out out\settings-models-skia-diff.png

# 分类 / 文字质心 / 逐区域位移扫描
python tools\classify-screen.py  out\settings-models-skia.png   # → 类别表 + 强度直方图
python tools\text-centroid.py    out\settings-models-skia.png   # → 每文字块 dx/dy
python tools\shift-scan-screen.py out\settings-models-skia.png  # → 每元素最优位移（应全 0）

cargo test --release      # 52 通过
cargo fmt --check         # 0 diff
.\target\release\too-desktop-egui.exe --skia-card out\skia-card.png   # 回归：仍 912（基线）
```

---

## 10. 文件清单（本次迁移）

| 文件 | 说明 |
|---|---|
| `apps/desktop-egui/src/settings_models.rs` | **重写绘制层**：令牌/文案/几何 + 唯一入口 `draw(&mut Painter)`；旧 egui 绘制删除；新增 Skia 相关测试 |
| `apps/desktop-egui/src/skia_painter/live.rs` | **新增**：`SkiaHost`（PaintCallback 挂载）+ `SkiaLive`（FBO 0 整屏绘制、GL 状态复位、Drop 顺序） |
| `apps/desktop-egui/src/skia_painter/screen.rs` | **新增**：`--skia-screen` 离屏整屏渲染 + 容差 0 逐像素验收 + 热力图 + 内存采样 |
| `apps/desktop-egui/src/pixels.rs` | **新增**：`PHYS/HAIR/snap/rect_px/baseline/hair_h/hair_v`（egui 与 Skia 共用的几何基线）+ 测试 |
| `apps/desktop-egui/src/egui_pen.rs` | **新增**：仍由 chat 屏使用的 egui 画笔（文本/图标/字体安装/品牌纹理/三角）+ 测试 |
| `apps/desktop-egui/src/screens.rs` | `ScreenDef` 增加 `skia`/`reference` 并路由；新增迁移守卫测试（只有 settings-models 已迁移、参考图存在） |
| `apps/desktop-egui/src/main.rs` | 接入 `SkiaHost`；新增 `--skia-screen`；截图模式钉 125%/2000×1250；`on_exit` 销毁 Skia 会话；失败判定（exit 4） |
| `apps/desktop-egui/src/capture.rs` | 新增 `set_client_size`（截图客户区钉死）+ 采集路径诊断输出 |
| `apps/desktop-egui/src/chat.rs` / `galley_debug.rs` | 仅改 import（egui 画笔/几何基线的新模块位置），行为不变 |
| `apps/desktop-egui/src/skia_painter/card.rs` / `painter.rs` | 几何基线改为引用 `pixels`；画笔 API 无行为变化 |
| `apps/desktop-egui/tools/build-fonts.py` | wordmark 实例 `opsz` 13 → **36**（Chromium 不 auto 光学尺寸）+ 说明 |
| `apps/desktop-egui/assets/fonts/segui-var-wordmark-600.ttf` | 由上述脚本重新生成（opsz=36） |
| `apps/desktop-egui/tools/classify-screen.py` | **新增**：逐区域差异归类（互不重叠）+ 强度直方图 |
| `apps/desktop-egui/tools/text-centroid.py` | **新增**：文字块墨迹质心偏移（亚像素原点反推） |
| `apps/desktop-egui/tools/shift-scan-screen.py` | **新增**：逐区域亚像素位移扫描（结构位移判定） |
| `apps/desktop-egui/out/settings-models-skia.png` | 窗口实拍（2000×1250，验收产物） |
| `apps/desktop-egui/out/settings-models-skia-offscreen.png` | 离屏渲染（与实拍逐字节相同） |
| `apps/desktop-egui/out/settings-models-skia-diff.png` | 差异热力图（容差 0） |
| `apps/desktop-egui/out/settings-models-skia-classify.txt` / `-centroid.txt` / `-shift.txt` | 三类分析原始输出 |
| `docs/skia-screen-migration-guide.md` | **新增**：其余 9 屏迁移清单（映射表 + 15 条坑 + 验收流程 + 工作量） |
