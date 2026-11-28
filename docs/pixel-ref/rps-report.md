# 「石头剪刀布」游戏屏 · Skia GPU 画笔像素复刻报告

> - 任务：把「石头剪刀布」游戏屏（原版 `RpsControls` + `rps-game.css`，`docs/ui-spec.md`
>   §3.9）整屏迁移到 **Skia GPU（Ganesh/GL）画笔**，与设置/聊天/向导/创作画布同标准。
> - 工作目录：`apps/desktop-egui/`（新增 `src/rps.rs` 整屏绘制；`src/screens.rs` 仅
>   1 处注册 + 1 条守卫测试 + 1 条本屏测试；`src/lib.rs` 1 行 `pub mod rps;`）。
> - 新增工具：`tools/capture-reference-rps.mjs`（参考图合成 + DOM 全量）、
>   `tools/build-rps-assets.py`（手势位图预缩放 + 700 数字字体子集）、
>   `tools/fit-rps-images.py` / `tools/fit-rps-images-search.py`（图像采样模型拟合）、
>   `tools/classify-rps.py`、`tools/text-centroid-rps.py`、`tools/shift-scan-rps.py`。
> - 参考图：`docs/pixel-ref/rps-dark.png`（**合成**，1600×1000 CSS @125% = 2000×1250
>   设备像素，SHA-256 `778F59010B60D5C432E36E11359E7B68B5E0E4A27EB400B4666C46DF9C676ED8`，
>   35,775 字节；连跑两次 SHA 相同）。**它不是原版窗口的实拍**，原因与合成方法见 §2。
> - DOM 实测：`apps/desktop-egui/out/rps-dom.json`（控件窗全部元素矩形/计算样式/
>   逐字符客户区矩形/SVG/图片/主题令牌）。
> - 派生资源：`assets/rps/{rock,scissors,paper}.png`（49×49 设备像素）、
>   `assets/fonts/TooDesktopSans-700-digits.ttf`（5,512 B）。
> - 验收基线：`docs/pixel-baseline.md`；迁移清单：`docs/skia-screen-migration-guide.md`。

---

## 1. 结论（先看这里）

| 项 | 数值 |
|---|---|
| **容差 0 差异（离屏 GPU）** | **4,508 / 2,500,000 = 0.1803%**（基线 0.52%，**PASS**） |
| **容差 0 差异（窗口实拍）** | **4,508**（与离屏完全相同；两通道 PNG SHA-256 都是 `2997C14E…CE9A`，逐像素 0 差） |
| 最大通道差 | **39**（无 >64 的像素；delta=1 占 1,336、≤4 占 3,213） |
| 差异包围盒 | `(25,415)-(339,834)`：恰好是控件窗面板本身，**面板外 0 差异**，无整块位移 |
| 文字（16 个区域） | **0 差异**：逐像素 0，墨迹质心 `dx=dy=0.000`、质量比 1.0000（含 23px/700 比分数字） |
| 1 物理像素边框（面板 4 边 + 按钮 4 边 ×3） | **0 差异**（纯直线段；圆角段归 arc） |
| 玻璃底/视频窗底色 | **0 差异**（合成色 109,100,107 与 #ffedf4） |
| 图标 | 30 px（lucide `X` 15px，max 35；质心 +0.060/+0.023、质量比 0.9675） |
| 圆弧/圆角 | 660 px：面板 18px 四角 264（max 17）、三个按钮 10px 圆角 396（max 9） |
| 图像 | **3,818 px（占全部残差 84.7%）**：Chromium 对 1254²→48.75 设备像素的 mipmap 三线性采样，模型化残差 SAD 1.34–2.18 级（§5.3） |
| **结构位移** | **无**：`shift-scan-rps.py` 的 **25 个区域最优位移全部 (0,0)**；文字/图标/图像质心全部 <0.07 设备像素 |
| 确定性 | 离屏连跑两次 SHA-256 相同；参考图连跑两次合成 SHA-256 相同 |
| 测试 / 格式 | `cargo test --release` **98 + 2 全绿**（本屏 9 项）；`cargo fmt --check` **0 diff** |
| 回归 | `--skia-card` **912 / 174,666**（与 `docs/pixel-baseline.md` 基线一致）；本屏改动后重跑全部 9 个已迁移屏：settings-models 4,711 / chat 5,529 / settings-runtime 3,943 / wardrobe 4,055 / wizard 2,603 / creation-canvas 9,485 / show-editor 12,773 / music-mode 4,270 / floating-ball 2,095，全部 PASS、无退化 |

渲染开销：离屏整屏 ≈1.4–2.1 s（含 GL/Skia 上下文创建 + 2000×1250 读回）；窗口路径复用
eframe 的 GL 上下文。本屏绘制代码 ≈830 行（含几何常量、派生资源加载与 9 个测试）。

**文字/几何 0 已达成**（文字 0、边框 0、色块 0、无位移）；残差只剩三类 AA/内容项：
手势位图采样 3,818、圆角 AA 660、图标描边 AA 30。

---

## 2. 参考图：为什么是合成的，怎么合成

### 2.1 原版猜拳在本机打不开（实测事实）

原版猜拳是「全屏视频窗 `RpsSurface` + 左侧透明控件窗 `RpsControls`」两个窗口
（`apps/desktop/main/index.ts:213-217`）。控件窗**只在游戏启动后存在**，而启动链路是：

```ts
// apps/desktop/main/index.ts:578-579
const rpsMediaPresent = /* resources/rps-game/catalog.json 的 media[0].file 是否存在 */
if (rpsMediaPresent) try { core.rps = new RpsGame({...}) } catch {...}
// packages/core/application.ts:154-156
if (!this.rps) throw new AppError('rps_unavailable', '没有可用的猜拳视频（图零零的猜拳素材不随开源版发布）')
```

实测仓库的猜拳素材目录**只有目录清单**：

```
resources/rps-game/catalog.json   (103,079 B，140 条 media 记录)
resources/rps-game/README.md
```

`media/*.mp4` 全部缺失 → `rpsMediaPresent === false` → `core.rps` 从未构造 →
`rps.start` 不可达（UI 上按钮为 disabled，直接调命令也返回 `rps_unavailable`）。
因此**本机无法让原版真正打开猜拳控件窗**，「游戏入口」（角色主页 `玩个小游戏` →
`到桌面玩一局`；桌面互动菜单）在本机只能走到禁用态。这一点如实记录在 §9 风险里。

### 2.2 合成方法（仍是 Chromium 152 同源渲染，不是手绘）

`tools/capture-reference-rps.mjs` 用原版仓库的**同一份样式表与素材**、`rps-game.tsx`
的**真实 DOM 结构**，在 Electron 44.1.1 / Chromium **152.0.7977.65**（与原版一致的引擎）
里按 ui-spec 合成参考图：

1. 样式表按 `main.tsx` 的加载顺序原样注入（themes/style/editor/generation*/studio/
   experience/desktop*/media/music-mode/**rps-game**/redesign，共 14 个，@xyflow base 在前）；
   素材用原版 `assets/rps/*-v1.png` 与 `fonts/TooDesktopSans.woff2`。
2. DOM = `rps-game.tsx` 的 `RpsControls` 默认开局态：`phase='choosing'`、`第 1 局`、
   比分 `你 0 : 0 图零零`、回合行 `选一个手势`、页脚 `Esc 退出` / `1 / 2 / 3 出拳`、
   三个出拳按钮（无 selected/disabled，kbd 1/2/3）。
3. 控件窗几何用原版 **`rpsControlsBounds(workArea, scale)` 的真实计算**
   （`packages/core/rps-layout.ts`）：`workArea = 1600×1000` → `margin=20`、
   **252×336 放在 (20,332)**（横屏靠左外侧五分之一、垂直居中）。
4. 视频窗铺满但**没有视频帧**（素材缺失）→ 用视频窗自己的底色
   `--desktop-loading-bg`（#ffedf4，两主题同值）作为底层。
5. 原生 125% 渲染，`page.screenshot(scale:'device')` 取 2000×1250。

**两处合成偏差**（如实记录）：

- **窗内视口**：真实控件窗视口 252 CSS 宽，`@media(min-width:360px)` 不命中（列式布局）。
  合成页视口 1600 宽，因此只把该 media query 的上界改成 3600px（**只改这一处**），
  让真实窗口命中的列式级联生效。另一种做法（252×336 iframe）同时产出
  `out/rps-iframe.png`，与本参考图逐像素 **0 差异**（verified）。
- **视频层**：无视频帧，用视频窗底色铺满（见上）；字幕层在该状态下 `visibility:hidden`，
  因此参考图没有 12px 圆角字幕（见 §9）。

### 2.3 复现

```powershell
$env:ELECTRON_RUN_AS_NODE = $null          # 必须清掉（DSH 会话默认是 1）
cd apps/desktop-egui
node tools/capture-reference-rps.mjs       # → docs/pixel-ref/rps-dark.png + out/rps-dom.json
python tools/build-rps-assets.py           # → assets/rps/*.png + assets/fonts/…-700-digits.ttf
```

连跑两次 `capture-reference-rps.mjs`：参考图 SHA-256 相同（`778F5901…6ED8`）。

---

## 3. 画面几何（全部来自 `out/rps-dom.json`，CSS px）

| 元素 | 几何 | 备注 |
|---|---|---|
| 视频窗层 | 0,0 – 1600,1000 | 底色 `--desktop-loading-bg` #ffedf4 |
| 控件窗面板 | (20,332) 252×336，圆角 **18px** | border 1px `--rps-glass-edge`；玻璃 `--rps-glass` |
| 头部 | 内容盒 (35.8,345.8) 220.4×24 | `猜拳` 13px/600；`第 1 局` 10px/400；关闭钮 28×24（lucide X 15px） |
| 记分 | (35.8,369.8) 220.4×34 | `你`/`图零零` 11px/400；数字 **23px/700** accent；`:` 11px |
| 回合行 | (35.8,403.8) 220.4×33 | `选一个手势` 12px/500 |
| 出拳按钮 ×3 | 设备 `[45,546)-[320,621)`、`[45,628)-[320,703)`、`[45,711)-[320,785)`，圆角 **10px** | Chromium 整设备像素吸附后的实测值；padding `0 13px`、gap 12 |
| 手势图 ×3 | 内容盒 39×39（object-fit:contain 居中），设备窗口 49×49 @ `(62,559)/(62,641)/(62,723)` | 1254² → 48.75 设备像素 |
| 页脚 | (35.8,628.2) 220.4×29 | `Esc 退出` / `1 / 2 / 3 出拳` 10px/400 |

文本行盒（x / 行盒顶 / 行高 / 字号 / 字重）全部逐字取自 DOM，写进 `rps.rs::TEXTS`；
基线用 `crate::pixels::baseline()`（Blink 行盒公式，hhea ascent=1em/descent=0.2em 实测成立）。

**R7 圆角例外族**：18 / 10 / 12px 与 `docs/theme.json` `radii.exceptions` 一致
（测试 `palette_matches_theme_json` 断言），没有归一成 8/12/16。

---

## 4. 复刻实现要点

1. **半透明合成色**：玻璃 `rgba(40,35,43,.68)` 叠在 #ffedf4 上的实测结果是
   `(109,100,107)`，面板边框 `rgba(234,210,224,.2)` 叠在玻璃上是 `(135,122,131)`、
   按钮边框是 `(134,122,131)`（两者差 1 级：控件窗是合成层，参考图实测值分别取）。
   按迁移指南坑 16，一律画**不透明合成色**，不传半透明 `Color32`。
2. **`#root` 圆角裁剪**：真实控件窗 `#root{border-radius:18px;overflow:hidden;isolation:isolate}`
   与面板 border-box 同半径。复刻屏用 `save + clip_rrect(PANEL,18) + … + restore`
   把面板内容夹在同一圆角掩膜里（实测使面板四角残差 480→264、max 37→17）。
3. **整设备像素吸附**：面板/按钮的边框盒按 `PixelSnappedIntRect` 取整设备像素
   （按钮 DOM 是 `(35.8,436.8)-(256.2,496.6)`，实画 `[45,546)-[320,621)`）；
   文字 x **不吸附**（参考图逐字符 x 是分数）；SVG 与位图的 paint offset **要吸附**
   （lucide `X` 从 `(293.375,437.875)` 吸附到 `(293,438)`：图标残差 47→30、max 70→35）。
4. **文字用 LCD 亚像素 AA**：面板玻璃是半透明底，但 Chromium 152 在参考图里仍输出
   ClearType 彩色边缘（实测像素 (244,232,227)/(249,223,203) 等），所以用画笔默认
   `TextConfig`（`SubpixelAntiAlias`）；不是灰度 AA。
5. **比分数字 23px/700**：`<b>` 的 computed `font-weight:700`，原版变量字体在 wght=700
   的实例。共享 `fonts.rs` 只有 400/500/550/600/650，且 650 与 700 的逐像素光栅差异
   明显（`score_digit_700_ink_differs_from_650` 断言 >100 像素不同；advance 只差 0.14
   设备像素，所以不能靠 advance 判断）。为避免与并发代理争用共享字重表，本屏**自带**
   `TooDesktopSans-700-digits.ttf`（fontTools 子集 0-9 + wght=700 实例化，5.5 KB），
   在 `rps.rs` 里用与 `fonts.rs` 同一条管线（rustybuzz 整形 + 1/64 设备像素量化 +
   `draw_glyphs_at`）绘制。
6. **手势位图**：Chromium 把 1254² 缩到 48.75 设备像素的采样核经拟合是
   **box-mipmap + 三线性**（LOD 4.5 = 1/16 与 1/32 各半），见 `fit-rps-images*.py`；
   `build-rps-assets.py` 离线按该模型缩到 **49×49 设备像素**并合成到玻璃底色，
   Rust 侧 1:1 绘制（`image_rgba`，设备矩形整数对齐 → Skia 不再二次采样；实测
   「渲染 = 烘焙素材」逐像素相同）。同迁移指南坑 13 的「先缩放到目标设备像素再 1:1 画」。
7. **图标**：lucide `X`，`svg{stroke-width:1.65}` 全局规则（attribute 2 被 CSS 覆盖），
   用 `Painter::icon`（1.65 用户单位 + 圆头圆角），位置取吸附后的整设备像素。

---

## 5. 差异构成（容差 0，2000×1250）

```
类别        差异    区域     最大差
image      3818    7203      39   ← 三个手势位图（62..111 × 49 行）
arc         660    4144      17   ← 面板 18px 四角 264 + 按钮 10px 圆角 396
icon         30     441      35   ← lucide X 15px
text          0   13462       0   ← 16 个文字区域全 0
border        0    3072       0   ← 面板/按钮直边（1 设备像素）
未归类        0 2471773       0
```

强度直方图：`delta=1` 1,336、`2` 1,090、`3–4` 787、`5–8` 587、`9–16` 537、
`17–32` 158、`33–64` 13、`>64` **0**。容差 ±2 时剩 **2,082（0.0833%）**。

### 5.1 文字 = 0（本屏最强的结论）

16 个文字区域（含两位 23px/700 比分数字、kbd 序号、页脚混排 `1 / 2 / 3 出拳`）
逐像素 **0 差异**，墨迹质心 `dx=dy=0.000`、质量比 1.0000。原因：字体族/字重/字号/
行高/字距全部取自 DOM，基线用 Blink 行盒公式，x 保留分数设备像素 + rustybuzz 整形。

### 5.2 边框/色块 = 0

面板四边、三个按钮的长直边（1 设备像素）、玻璃底、视频窗底色全部 0 差异 ——
整设备像素吸附 + 不透明合成色 + 同半径 even-odd 环带三者都对上了。

### 5.3 图像 3,818（84.7%）：Chromium 图像采样核的模型化残差

`fit-rps-images.py` 对 8 族候选核（双线性、box-mipmap LOD 3–5、PIL box/bilinear/
bicubic/Lanczos 8× 超采样）与亚像素偏移做逐像素拟合：最优是 **mipmap LOD=4.5**
（rock SAD 1.57、scissors 1.34、paper 2.18，max 29/35/39）。三个位图区合计 7,203 设备
像素，其中 3,818 与参考图差 1–2 级（肉眼不可见，max 39），属 Chromium GPU 采样核
不可完全解析复现的版本级内容残差（与坑 13 的品牌位图同族）。**这不是几何/文字/位移问题**：
三个位图的墨迹质心偏差 ≤0.044 设备像素、质量比 0.998–1.018。

### 5.4 圆弧 660：圆角 AA

- 面板 18px 四角 264 px（max 17）：`#root` 裁剪掩膜与面板圆角叠加的二次 AA，
  参考图的角部覆盖率介于「单次绘制」与「覆盖率平方」之间（把裁剪掩膜加回来后
  480→264）。这是 m152/m153 圆角/裁剪 AA 的版本级差。
- 按钮 10px 圆角 396 px（max 9）：纯 1 设备像素边框在圆角处的 AA 差（同基线验证卡
  的「圆弧/圆角解析 AA」项）。

### 5.5 图标 30：SVG 描边 AA

lucide `X` 的 1.29 设备像素圆头描边：最优位移 (0,0)、墨迹质心 +0.060/+0.023、
质量比 0.9675（墨量少 3%）。几何已对齐，残差是 m152/m153 的描边 AA（同基线 299 px
图标项的缩小版）。

---

## 6. 结构位移结论

`python tools/shift-scan-rps.py out/rps.png`：**25 个区域**（面板边/面板角/三个按钮/
按钮边/三张手势图/图标/16 个文字块）±2 设备像素、0.25 步长扫描，**最优位移全部 (0,0)**，
没有任何区域能靠纯位移减少差异 → **无结构位移**。

`python tools/text-centroid-rps.py out/rps.png`：16 个文字区域 `dx=dy=0.000`、
质量比 1.0000；图标 +0.060/+0.023（限 0.3）；三张手势图 |dx|≤0.004、|dy|≤0.044（限 0.3）。
**超限区域 0 / 20。**

---

## 7. 双通道与确定性

| 通道 | 对参考图差异 | PNG SHA-256 |
|---|---|---|
| 离屏 `--skia-screen out/rps.png` | 4,508（0.1803%） | `2997C14E…CE9A` |
| 窗口 `--screenshot out/rps-win.png` | 4,508（0.1803%） | `2997C14E…CE9A`（**逐像素 0 差**） |

- 两通道 PNG 完全相同（本屏无圆角裁剪/图像缩放等 GPU 路径差；与聊天屏「含圆裁剪时
  PNG 可能差 1–2 px」的注意事项不同）。
- 离屏连跑两次 SHA 相同；参考图合成连跑两次 SHA 相同。

---

## 8. 测试、格式与回归

- `cargo test --release`：**98 + 2 全绿**。本屏 9 项：
  `palette_matches_theme_json`（rps 令牌 + 合成色推导 + R7 圆角三值）、
  `text_is_verbatim_from_spec`（ui-spec 逐字）、`panel_geometry_matches_rps_layout`
  （252×336 @ (20,332)、整设备像素）、`choice_rects_are_pixel_snapped`（三按钮设备矩形
  [45,546)-[320,621) 等 + 手势图窗口 62..111）、`icons_exist`、
  `score_digit_font_matches_blink_dom`（`0` advance = 13.575 CSS）、
  `score_digit_700_ink_differs_from_650`（700 字体不可删的回归保护）、
  `draw_smoke_on_raster_canvas`（CPU 光栅抽样：底色/玻璃/面板边/按钮边/按钮内部）、
  `screens::rps_is_skia_migrated`。
- `cargo fmt --check`：**0 diff**。
- 回归（本屏改动后重跑全部已迁移屏，容差 0）：
  settings-models 4,711、chat 5,529、settings-runtime 3,943、wardrobe 4,055、
  wizard 2,603、creation-canvas 9,485、show-editor 12,773、music-mode 4,270、
  floating-ball 2,095、**rps 4,508** —— 全部 PASS；`--skia-card` 仍 **912 / 174,666**
  （与基线一致）。

---

## 9. 遗留风险

1. **参考图是合成的，不是原版实拍**（最高风险）：开源版不发布猜拳视频，
   `rps.start` 不可达，本机无法打开真实控件窗。合成用的是同引擎（Chromium 152）、
   同一份样式表/素材/真实 DOM 与真实窗口几何，但「真实窗口的合成层/窗口 shaping」
   与合成页存在差异（面板圆角 AA 264 px 即其体现）。**若日后随包发布猜拳素材，
   应改用真实窗口实拍重采参考图并重跑本报告。**
2. **只覆盖默认开局态**：参考图是 `phase=choosing`、第 1 局、0:0。其余状态
   （`图零零出拳中…`/`准备中…`/`正在退出…`、结算 `你赢啦`/`图零零赢啦`/`平局` +
   `再来一局`、错误行 `复制诊断`/`关闭`、按钮 disabled/selected 态、≥360px 网格布局）
   未在静态参考图里，**未实现**。ui-spec 的逐字文案已登记在 `rps.rs` 常量与测试里，
   后续扩展按同一几何表增加即可。
3. **字幕层（12px 圆角）未绘制**：字幕由视频时间轴驱动（`rpsSubtitleAt`），默认开局态
   `visibility:hidden`（且 idle 素材无字幕）。R7 的 12px 圆角已登记（`SUBTITLE_RADIUS`
   + 主题测试），但没有参考像素可验收。
4. **视频层用视频窗底色代替视频帧**：真实对局是装扮专属待机视频铺满（内容不可复刻）。
   本屏复刻的是「游戏 UI 层 + 视频窗底色」，不包含视频内容。
5. **图像/圆角/图标的版本级残差**：3,818（图像采样核）/ 660（圆角 AA）/ 30（SVG 描边），
   合计 0.1803%，远低于 0.52% 基线；但「图像 0」不可达（Chromium GPU mipmap 采样核
   无法完全解析复现）。
6. **参考图不要随手重采**：`capture-reference-rps.mjs` 会覆盖 `docs/pixel-ref/rps-dark.png`；
   重采后必须复跑本报告全部数字（输出 `--skia-screen` 的差异数会随参考图变）。
7. **共享文件只做了最小注册**：`screens.rs`（1 处 `ScreenDef` + 守卫列表 + 1 条测试）、
   `lib.rs`（1 行）。`fonts.rs` **未改**（700 字重自带子集字体）；`assets/` 只新增
   `rps/` 与 `fonts/TooDesktopSans-700-digits.ttf`。并发的其它迁移屏改动与本文不冲突。

---

## 10. 复现命令与产出清单

```powershell
# 构建（Skia 预编译包走本地镜像）
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
cd apps/desktop-egui
cargo build --release

# 1) 参考图 + DOM（合成；约 40 s）
node tools/capture-reference-rps.mjs
# 2) 派生资源（手势位图 49×49 + 700 数字字体）
python tools/build-rps-assets.py
# 3) 离屏整屏 + 容差 0 验收
.\target\release\too-desktop-egui.exe --skia-screen out\rps.png --screen rps
# 4) 窗口实拍（验收通道，自动 125% / 2000×1250）
.\target\release\too-desktop-egui.exe --screenshot out\rps-win.png --screen rps
# 5) 分析三件套
python tools\classify-rps.py out\rps.png
python tools\text-centroid-rps.py out\rps.png
python tools\shift-scan-rps.py out\rps.png
# 6) 图像采样核拟合（解释 image 残差；可选）
python tools\fit-rps-images.py
```

产出：`docs/pixel-ref/rps-dark.png`、`docs/pixel-ref/rps-report.md`（本文）、
`apps/desktop-egui/src/rps.rs`、`assets/rps/{rock,scissors,paper}.png`、
`assets/fonts/TooDesktopSans-700-digits.ttf`、`tools/*-rps*`、`out/rps-dom.json`。
