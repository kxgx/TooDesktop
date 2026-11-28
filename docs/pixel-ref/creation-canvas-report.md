# 「AI 创作画布」Skia 像素复刻报告

- 日期：2026-11-28
- 屏幕：`creation-canvas`（原版 `page='generation'`，`GenerationCanvas` + `generation.css`）
- 参考图：`docs/pixel-ref/creation-canvas-dark.png`（2000×1250，DPR 1.25，深色）
- 实现：`apps/desktop-egui/src/creation_canvas.rs`（Skia GPU 画笔），路由 `screens.rs`
- 采集脚本：`apps/desktop-egui/tools/capture-reference-creation-canvas.mjs`
- 分类脚本：`apps/desktop-egui/tools/classify-creation-screen.py`

## 0. 结论

| 项目 | 结果 |
|---|---|
| `--skia-screen`（离屏 GPU） | **9,485 / 2,500,000 = 0.3794%**（容差 0，基线 0.52%，PASS） |
| `--screenshot`（窗口实拍） | **9,485 / 2,500,000 = 0.3794%**，与离屏 PNG **SHA-256 完全相同** |
| 最大通道差 | 144（集中在图标描边/LCD 边缘，无整块位移） |
| 结构位移 | 所有文字块、节点、工具条、合成器 ±2 设备像素扫描的最优位移均为 **(0,0)** |
| 文字 | 主要 CJK 主路径逐像素 0；残差见 §3.3（wordmark 337 为字体实例版本级残差） |
| 确定性 | 连续两次离屏渲染 PNG SHA 相同（`65c585de…`） |
| 其它迁移屏 | 全部 PASS、无回退（见 §5） |

## 1. 参考图采集（独立实例，真实原版状态）

原版 Electron 在**独立数据目录**启动，避免与其它代理实例抢库/抢端口：

```powershell
$env:TOO_DATA_DIR = "<repo>\apps\desktop-egui\out\creation-canvas-ref-data"  # 从 .data/app 克隆，移除 generation_projects 记录
$env:ELECTRON_RUN_AS_NODE = $null
electron.exe --no-sandbox --force-device-scale-factor=1.25 --remote-debugging-port=9338 "<repo>"
pwsh -File apps/desktop-egui/tools/set-client-size.ps1 -TargetPid <main pid>   # 客户区 2000×1250 物理
node apps/desktop-egui/tools/capture-reference-creation-canvas.mjs
```

**「无项目时」的记录与处理**：克隆数据里 `generation_projects` 为 0。打开「AI 创作」后原版
`GenerationCanvas` 会调用 `createGenerationProject()` 自动生成默认项目
（`新的创作`：`文字输入 → 视频生成 → 生成结果`），并自动落盘为 `已保存`。
因此参考图是**原版真实界面状态**（不是合成图），无需「同样式合成参考」；参考状态如下：

- 项目：`新的创作`，默认 3 节点 2 连线，`视频 01` 生成节点初始选中；
- 本机 H3 运行时未安装模型：生成能力 `首尾帧 · 待安装`、提交按钮 `准备模型`；
- 画布 `100%`、`已保存`、`1 个参考`（prompt 连接）、合成器错误提示
  `请填写生成描述，或连接已填写的文字节点`。

同一脚本导出了全量 DOM 几何：`apps/desktop-egui/out/creation-canvas-dom.json`
（元素矩形/计算样式/文本行盒/SVG/React Flow transform+两条 edge path）。

参考图 SHA-256：`c30460550f7f62bd6ef185507c6df4fc86ab3fefa6b17d901bee7e8a1e853be8`。

## 2. 实现要点

绘制全部在 `creation_canvas::draw`（Skia `Painter`），egui 只挂 `PaintCallback`；屏幕代码
只写 CSS 像素，`Painter` 统一乘 DPR。除常规映射外，本屏有 6 个必须按参考图反解的点：

### 2.1 点阵颜色不是 `--generation-grid`

原版 CSS 同时存在：

```css
.react-flow__background-pattern.dots { fill: var(--xy-background-pattern-dots-color-default); } /* 0,2,0 */
.react-flow__background pattern circle { fill: var(--generation-grid); } /* 0,1,2 */
```

后者的特异性更低，**实际 fill 是 React Flow 默认 `#91919a`**（145,145,154），不是
`docs/theme.json` 的 `#323237`。另外 SVG `<pattern>` 的 1 CSS 圆在 125% DPI 下的覆盖率
与 Skia `fill_circle` 不同（参考中心覆盖 0.58，直接画圆 0.73），不能靠换颜色归零。
本屏按参考图反解了**4 种亚像素相位**的 3×3 设备像素覆盖率（每种相位 8 个像素、整屏一致），
逐设备像素绘制后点阵区域 0 差异。这是本屏最大的「看起来该用主题色、实际不是」的坑。

### 2.2 React Flow 节点层是合成层，边框不吸附

节点/节点工具条/合成器在 React Flow 的 transform 子树里（独立合成层），Chromium **不做**
整设备像素吸附：1px 边框（computed 0.8 CSS = 1 设备像素）落在半设备像素时，会按两行/两列
各 50% 覆盖率绘制。外壳（appbar/sidebar/footer）与 React Flow 的浮层面板（`.canvas-toolbar`、
`.canvas-view-tools`）则吸附。两类矩形不能共用 `rect_px`：

- 合成层内：`raw(RectF::ltrb)` + 逐设备像素边框（节点体/工具条/合成器外框/缩略图）；
- 外壳/面板：`rect()`（`snap` 到 1/1.25 CSS）。

本屏进一步按参考图还原了**分数位置边框的非对称覆盖率**：合成器 div 的 1px 边框是
「左/右外侧 39、内侧 50，上/下整行 65」，节点体、工具条同理（脚本 `draw_*_body`、
`draw_composer_frame`）。这是本屏把 0.97% 降到 0.38% 的关键。

### 2.3 按钮/表单控件的绘制盒会吸附

同一合成器内：div（缩略图、合成器框）是分数位置，`<button>`（虚线「首帧/尾帧」、
提交、关闭）却会吸附：
- 提交按钮：参考绘制盒 1034.5..1146.5 × 725..765 设备像素（CSS 827.6..917.2 × 580..612）；
- 虚线添加按钮：水平 678.5..758.5（半像素），垂直 469..549（整像素）；
- 关闭按钮：20×20 的 8px 圆角背景，绘制盒在半像素上。

按 DOM 的 `getBoundingClientRect` 直接画会多出约 1 设备像素的边，按参考图反推绘制盒。

### 2.4 原生 range 轨道/滑块

- 轨道：吸附到整设备行 789..792（4 行），左右半覆盖起点 688.5/1072.5；
- 滑块：13×17 设备像素（CSS 10×14 在 125% 下），边缘半覆盖；不是 CSS 矩形。

### 2.5 文本细节

- `秒` 的实际 DOM 文本是 `" 秒"`（前导空格），直接画 `秒` 会左移 2.75 设备像素；
- 项目名 input 与「项目」标题是**垂直居中**行盒，基线取块盒顶（不是 range inline 顶），
  否则各差 1 设备像素；
- 全部文本 x 不吸附、逐字形 1/64 设备像素量化；图标 SVG 的 paint offset 在非合成层吸附、
  合成层内不吸附（`icon()` / `icon_raw()`）。

### 2.6 其它

- 新增图标（lucide `Type`、`Video`、`CopyPlus`、`X`、`Ratio`、`Hand`、`Minus`）已并入
  `apps/desktop-egui/assets/icons.json`（未覆盖既有项）；
- 连线是 React Flow `getBezierPath` 的 cubic，1.25 CSS 宽、无 marker；本屏硬编码两条 path
  并加 stage 偏移；
- `cargo test`：`creation_canvas` 5 项测试（令牌/文案/图标/CPU 冒烟/路由注册）全绿。

## 3. 像素验收（容差 0）

### 3.1 数字与双通道

```powershell
.\target\release\too-desktop-egui.exe --skia-screen out\creation-canvas.png --screen creation-canvas
.\target\release\too-desktop-egui.exe --screenshot out\creation-canvas-win.png --screen creation-canvas
.\target\release\pxdiff.exe out\creation-canvas-win.png ..\..\docs\pixel-ref\creation-canvas-dark.png --threshold 0
```

| 通道 | 差异 | 比例 | 最大差 | PNG SHA-256 |
|---|---:|---:|---:|---|
| 离屏 `--skia-screen` | 9,485 | 0.3794% | 144 | `65c585de…` |
| 窗口 `--screenshot` | 9,485 | 0.3794% | 144 | `65c585de…`（相同） |

- 包围盒 `(7,14)-(1999,1249)`；
- 连续两次离屏渲染 SHA 相同（确定性）。

### 3.2 分类与强度

`python tools/classify-creation-screen.py out/creation-canvas.png`：

| 类别 | 差异 | 最大差 | 说明 |
|---|---:|---:|---|
| text | 943 | 105 | wordmark 337、`动作描述` 221、`768P` 147、`MiniMax H3` 55 等 |
| icon | 4,041 | 142 | lucide 描边 AA + 连接柄 SVG 底/边 + 空态图标 |
| image | 389 | 38 | 品牌图标 128→26 双线性缩放（与既有屏同源残差） |
| border | 1,029 | 105 | 节点体/工具条/面板外框的 1 设备像素 AA |
| line | 668 | 30 | 合成器内分隔线 558、工具条分隔线等 |
| arc | 231 | 61 | 活动导航焦点环、按钮圆角 |
| dot | 601 | 54 | 点阵被节点/工具条遮挡边缘的 1 级 AA |
| 未归类 | 1,583 | 144 | 文字 LCD 边缘、图标描边外缘等未落入盒子的 AA |

差异强度（最小可见差异）：

| 区间 | 像素 | 占比 |
|---|---:|---:|
| delta=1 | 1,128 | 11.9% |
| delta=2–4 | 969 | 10.2% |
| delta=5–16 | 3,393 | 35.8% |
| delta=17–64 | 3,614 | 38.1% |
| delta>64 | 381 | 4.0% |

> delta>64 的 381 px 全部来自图标/文字 LCD 边缘与连接柄，无整块/位移差异。

### 3.3 文字（逐区域质心）

`python tools/text-centroid-creation.py out/creation-canvas.png`（覆盖率加权质心，同
`tools/text-centroid.py`）：

主路径（纯 CJK 短行）逐像素 0：项目名、侧栏 5 项、项目列表、「项目」标题、节点标题/空态、
合成器标题/能力/高级、`准备模型`、时长标签/数值、缩放 100%。剩余：

| 区域 | 差异 | 质心 (dx,dy) 设备像素 | 说明 |
|---|---:|---|---|
| wordmark | 337 | **-0.279, -0.042** | Segoe UI Variable Display 光学实例，版本级残差（同既有屏） |
| `动作描述` | 221 | +0.029, +0.037 | LCD 边缘 + 标签背景边缘 |
| `768P` | 147 | -0.096, +0.062 | 数字/字母混排前进量 |
| `MiniMax H3` | 55 | +0.121, 0.000 | Latin 子串 |
| `15s` | 47 | -0.018, +0.012 | 数字 |
| placeholder | 35 | **-0.205, +0.006** | 混排 + 省略号相位 |
| `4s` | 20 | +0.046, +0.041 | 数字 |
| `1 个参考` | 19 | 0（区域含补角） | 文字本身 0，补角在区域内 |
| 其余 | ≤14 | ≤0.093 | LCD 边缘 |

**结论**：没有整块位移；wordmark 的 -0.28 与 placeholder 的 -0.21 为已知字体/混排相位残差，
其余文字质心全部 <0.13 设备像素。

## 4. 结构位移检查

对文字块、节点、工具条、合成器、按钮做 ±2 设备像素、0.25 步长的平移扫描
（`python tools/shift-scan-creation.py out/creation-canvas.png`，方法同
`tools/shift-scan-screen.py`；图标盒另做同样的扫描）：

- 全部结构元素的最优位移为 **(0,0)**；无一例整块位移；
- 图标类最优点也全部 (0,0)，仅个别图标（空态 Film、header Film）在 0.25–1 设备像素内
  因 AA 搜索出现 ≤5 px 的微小改善，属于单像素 AA 噪声，不是位移；
- 节点坐标：文字输入 (284,154)、视频生成 (574,120)、生成结果 (904,144)，
  composer (454,320)，toolbar (650.2,81.4)，与 DOM 逐项一致。

## 5. 回归

```powershell
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
cargo test
cargo fmt --check
```

- **本屏**：`cargo test --lib creation_canvas` → 5 passed；`screens::tests::creation_canvas_is_skia_migrated` → ok。
- 既有迁移屏 `--skia-screen`（容差 0）无回退：

| 屏幕 | 差异 | 比例 | 最大差 |
|---|---:|---:|---:|
| settings-models | 4,711 | 0.1884% | 167 |
| chat | 5,529 | 0.2212% | 100 |
| settings-runtime | 3,943 | 0.1577% | 167 |
| wardrobe | 4,055 | 0.1622% | 138 |
| wizard | 2,603 | 0.1041% | 125 |

- `--skia-card`：912 差异（= `docs/pixel-baseline.md` 的验证卡基线 0.52%），PNG 与既有
  `out/skia-card.png` SHA-256 相同（`af38355d…`），未回退。
- 未迁移屏的 `--screenshot` 路径未改动。

**并发说明**：报告落盘时另一代理正在收尾 `src/show_editor.rs`。全量 `cargo test` 为
**77 passed / 1 failed**：唯一失败是 `show_editor::tests::draw_smoke_on_raster_canvas`
（`舞台黑场` 期望 `[0,0,0]`、实得 `[127,127,123]`），属于该屏尚未完成的绘制；
`cargo fmt --check` 也只剩 `show_editor.rs` 的 diff。两者都不在本屏改动范围（本屏未触碰
`show_editor.rs`）。单独验证：`cargo test --lib creation_canvas` → **5 passed**，
`creation_canvas_is_skia_migrated` → ok；`cargo test --lib -- --skip show_editor` →
**73 passed / 0 failed**；`rustfmt --check src/creation_canvas.rs src/screens.rs`
→ 0 diff。等 `show_editor` 收尾后应重跑全量命令。

## 6. 遗留风险

1. **运行状态是数据依赖**：参考图对应「H3 未安装」状态（`首尾帧 · 待安装`、`准备模型`）。
   若安装/未安装模型或已保存项目不同，原版文案/节点数会变，本静态屏按此状态复刻。
2. **字体实例残差**：wordmark 337 px（`Segoe UI Variable Display` 光学实例）与品牌图
   389 px（128→26 双线性缩放）是既有版本级残差，本屏不复用位图特判。
3. **图标描边 AA**：4,041 px，主要是 lucide 1.65 描边在 m152/m153 的覆盖率差；几何已对齐
   （位移扫描 0），不通过挪位置「凑」像素。
4. **虚线按钮**：两条 button 共 792 px 残差（虚线相位/半像素），允许的版本级 AA；未手工逐段
   反解 Chrome 的虚线相位。
5. **合成器内分隔线**：558 px、max=6，是 0.8 CSS 线在分数位置的两行 AA；几何正确。
6. **并发回归**：见 §5 的 `show_editor.rs` 说明；本屏自身测试与渲染均通过。

## 7. 文件

- `apps/desktop-egui/src/creation_canvas.rs` —— 本屏绘制（新增）
- `apps/desktop-egui/src/{lib,screens}.rs` —— 模块注册 + 路由/守卫测试（最小改动）
- `apps/desktop-egui/assets/icons.json` —— 新增 7 个 lucide 图标（合并，未删改既有）
- `apps/desktop-egui/tools/capture-reference-creation-canvas.mjs` —— 参考图/DOM 采集
- `apps/desktop-egui/tools/classify-creation-screen.py` —— 本屏分类
- `apps/desktop-egui/tools/shift-scan-creation.py` —— 结构位移扫描
- `apps/desktop-egui/tools/text-centroid-creation.py` —— 文字质心
- `docs/pixel-ref/creation-canvas-dark.png` —— 参考图
- `docs/skia-screen-migration-guide.md` —— 新增本屏的坑（§2 第 30–36 条）
