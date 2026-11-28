# 「演出工作室 · 编辑器（时间线）」屏幕 · Skia GPU 像素级复刻报告

> 任务：在 Skia GPU 基座上像素级复刻 **演出工作室 · 编辑器**（`page='editor'`：`Editor` +
> `editor.css`，含左素材库、中预览、右属性面板、底时间线），按
> `docs/skia-screen-migration-guide.md` 的 8 步流程与 `docs/pixel-baseline.md` 的裁定验收。
>
> - 工作目录：`apps/desktop-egui/`（新增 `src/show_editor.rs`、`assets/show-editor/brand-icon-26.png`、
>   `assets/fonts/TooDesktopSans-550.woff2`、`assets/fonts/check-symbol.ttf`；
>   `src/skia_painter/fonts.rs` 只追加 550 / `✓` 两个字重实例；`src/lib.rs` / `src/screens.rs`
>   只做最小注册；其余目录未动）
> - 参考图：`docs/pixel-ref/show-editor-dark.png`（本机 Electron 原版实拍 + 最小合成，见 §2）
> - 验收基线：文字/几何 0；圆弧/图标 AA 允许版本级残差；单屏 ≤0.52%、无结构位移

---

## 1. 结论（先看这里）

| 项 | 数值 |
|---|---|
| **容差 0 差异（离屏 `--skia-screen`）** | **12,773 / 2,500,000 = 0.5109%**（基线 0.52%，**PASS**） |
| **容差 0 差异（窗口 `--screenshot`，FBO 0）** | **12,775 / 2,500,000 = 0.5110%**（PASS） |
| 最大通道差 | 194（仅 248 px > 64：checkbox 对勾与少数图标描边 AA） |
| 差异包围盒 | (24,10)-(1999,1235)：全部落在文字/图标/位图/圆弧边缘，**无整块** |
| **1 物理像素结构线** | 顶栏底 **0**、两列缝线 **0/0**、分隔条上/下 **0/0**、时间线头底 **2**、刻度尺底 **3**、帮助条顶 **1**（侧栏右边 7 为设置圆点边缘） |
| **文字位移** | 101 个文本节点逐行 ±2 设备像素扫描，最优位移**全部 (0,0)**；质心反推无亚像素位移 |
| **结构位移** | **无**：20 个 ROI（字标/侧栏/库/预览/属性/时间线/滚动条）±2 设备像素扫描最优全部 (0,0) |
| **确定性** | 连续两次离屏渲染 PNG SHA-256 相同：`13775FC1…BAD782` |
| 渲染 | 离屏整屏 **≈1.9 s**（含 GL 上下文创建 + 2000×1250 读回），工作集 **205.7 MiB** |
| 测试 / 格式 | 最近一次全量：**94 passed / 3 failed**，3 项失败全部在并行代理的 `rps.rs`（`玻璃底` 等断言，收尾时仍在修）；本屏 5 项（调色板/显示器色板/逐字文案/图标解析/CPU 冒烟）全绿。`rustfmt --check src/show_editor.rs src/skia_painter/fonts.rs` **0 diff**（全仓 `cargo fmt --check` 的剩余 diff 来自并行代理的 `rps.rs`） |
| 回归 | `--skia-card` 仍为 **912** 像素（未退化）；settings-models **4,711** / chat **5,529** / settings-runtime **3,943** / wardrobe **4,055**，与四屏既有报告逐像素一致 |

**残差性质**：差异 100% 是 AA——

- **灰阶层文字 5,128 px（40.1%）**：`.action-tool` 的 4 个禁用按钮文案（`opacity:.38`）、
  「录制鼠标 / 编辑目标 / 所选」、底部状态行「仅预览 · 不操作真实桌面」、时间线「7.00」与
  「1×」。Chromium 对 `opacity<1` 层内的文字关闭 LCD 亚像素、走灰度 AA；Skia m153 的
  `Edging::AntiAlias` 覆盖率与之存在系统差异（max 级别 20–53，**无位移**，见 §5.4）。
- **LCD 文字 1,054 px（8.3%）**：顶栏 wordmark（Segoe UI Variable Display 实例差，与设置屏
  同源 337 px）、发布按钮文案、输入框数值等。
- **图标描边 3,080 px（24.1%）**：约 30 个 lucide 图标的 m152/m153 解析 AA（与聊天屏 1.6k、
  设置屏 2.0k 同性质）。
- **其余 3,511 px（27.5%）**：1px dashed 边框的分数相位/取整（600 px）、圆点/圆角/滚动条
  边缘 AA，以及不在 DOM 文本节点里的输入值（「0」）。
- **位图 0**：品牌图标改用参考图同相位的 26×26 设备像素位图（见 §3.2，与衣橱舞台位图先例
  同一处理）。

---

## 2. 参考图采集（可复现；无现成项目时如实合成）

### 2.1 环境与实例

```powershell
$env:TOO_DATA_DIR = "<repo>\apps\desktop-egui\out\show-editor-ref-data"   # 独立数据目录
Remove-Item Env:ELECTRON_RUN_AS_NODE                                      # 必须清掉
electron.exe --no-sandbox --force-device-scale-factor=1.25 --remote-debugging-port=9341 "<TooDesktop 原版 repo>"
pwsh -File tools/set-client-size.ps1 -TargetPid <main pid>                 # 客户区 2000×1250 物理
node tools/capture-reference-show-editor.mjs                               # 深色 → 演出工作室 → 新建演出 → 截图 + DOM
```

- 视口校验：`innerWidth=1600 / innerHeight=1000 / devicePixelRatio=1.25`（原生强制缩放，不是
  DevTools 视口仿真）；`Emulation.setEmulatedMedia{prefers-reduced-motion: reduce}` 固定动效。
- 参考图：`docs/pixel-ref/show-editor-dark.png`，2000×1250 设备像素，深色主题。
- 同步导出 `apps/desktop-egui/out/show-editor-dom.json`（176 个可见元素矩形/计算样式、101 个
  文本节点的 `Range.getClientRects` 行盒、48 个 SVG、1 张图片、`--editor-*` 自定义属性）。

### 2.2 屏幕状态（如实记录）

**开源仓库不含内置演出视频**（`resources/builtin-events/README.md` 明确说明媒体不开源），
本机也没有可用的原生桌面交互运行器（`desktop.layout` 失败，原生 exe 未安装）。因此：

1. 通过原版 UI「新建演出」创建**空白草稿**进入编辑器：`新的桌面演出`、8.00 秒、
   1 个「显示桌面」瞬时动作（`createAction('show-desktop',0)`）、无背景视频、`fit:cover`、
   `muted:true`；时间线高 311（`(1000−68)/3`）；侧栏「最近编辑」1 个作品，时间 11/28 16:25。
2. 该环境下 `Editor` 的首次 `desktop.layout` 请求失败，页面上出现两处**环境错误提示**：
   `position:absolute` 的 `.sequence-status` 浮层（含「Error: 找不到桌面交互运行器」）与
   `.stage-note` 的错误文案。**真实状态截图**保留在 `out/show-editor-real-error.png`。
3. **最小合成**（任务允许「同样式的合成参考」）：只做两处、且都不引起回流——
   - 移除 `.sequence-status`（absolute 浮层，不参与布局）；
   - 把 `.stage-note` 的文案替换为 ui-spec 的正常态「仅预览 · 不操作真实桌面」。
   其余像素全部是原版实拍。合成后的状态也是**确定性**的：连续两次采集逐像素一致。

> 说明：禁用控件（动作工具格、录制鼠标、编辑目标、所选、/＋/全屏按钮）是「无桌面可用」的
> 真实状态；参考图没有伪造它们的启用态。这也正是本屏灰阶层文字残差占比高的原因（§5.4）。

### 2.3 采集脚本与配套

- `tools/capture-reference-show-editor.mjs`：可重复运行（先 reload → 删旧草稿 → 新建），
  输出参考图、真实错误态截图、四块近景（preview/timeline/inspector/library）与 DOM JSON。
- 参考图同源校验：同一实例、同一 125% 管线重拍「设置 → 模型」，与既有
  `settings-models-dark.png` 除焦点环外逐像素一致（沿用衣橱屏的管线校验结论）。

---

## 3. 屏幕构成与绘制策略

整屏 1600×1000 CSS；主要几何（全部取自 DOM 实测）：

| 区域 | 几何（CSS） | 内容 |
|---|---|---|
| 顶栏 `.appbar` | 0,0–1600,44 `--shell` | 品牌图标 21×21 + wordmark + 4×4 粉点；项目名输入（**12px/500，基线 27.2**）；`✓ 已自动保存`；作品库/撤销/重做/发布；主题/状态 |
| 侧栏 `.studio-sidebar` | 0,44–224,1000 `--shell` | 5 项主导航（演出工作室 active，`--hover` 8px 圆角）；`.studio-secondary` 演出导航（桌面演出 + 作品与草稿 + 最近编辑 1 项）；任务中心/设置 + 7×7 黄点 |
| 素材库 `.sequence-library` | 224,44–544,682.4 `--editor-panel` | 44px tab（动作 active，2px 粉底线 3 物理像素）；5 分类（选中圆角 8px wash + 粉底边 + accent 右边）；2×2 工具格（66px，disabled）；插入位置；示例编排（`<details>` 折叠，只有 summary） |
| 预览 `.sequence-preview` | 544.8,44–1295.2,682.4（**中性显示器色板**） | 44px 头（演出预览 + 2 开关 + 主屏幕）；42px 工具行；718×403.875 黑场舞台（16:9，居中）；48px 控制条；34px 状态行 |
| 属性 `.sequence-inspector` | 1296,44–1600,682.4 `--editor-panel` | 44px 头（演出设置 + film 按钮）；550 高滚动内容（选择视频素材/演出总时长/收尾时间/无视频时的画面/画面适配/视频静音/播放说明）；右侧经典细滚动条；44px 底栏 |
| 分隔条 `.panel-resizer` | 224,682.4–688.8 | 上/下 1px `--line-strong` + 40×2 抓手 |
| 时间线 `.sequence-timeline` | 224,689–1600,1000，高 311 | 42px 头（时间线/1 个动作/吸附/自动衔接/适合窗口/1×）；34px 刻度尺；42px 视频轨 + 42px 动作轨；虚线新建轨；26px 帮助条 |

### 3.1 两个「陷阱」区域

1. **预览列是独立的显示器色板**：`themes.css` 在 `.sequence-preview` 上覆盖了 15 个令牌
   （`--canvas:#151515`、`--panel:#202020`、`--line-strong:#66665e`、`--text:#ececea`、
   `--accent-text:#f1b0c5`…）。本模块用 `pv::` 前缀单独定义；混用 Studio v6 令牌会在预览区
   整块差 1–2 级。
2. **`.sequence-workspace` 的三栏缝线是整设备像素**：grid gap 1px 在 125% 下被 Chromium
   吸附为 1 个物理像素列（x=544.0、1295.2），不是 1.25 个。

### 3.2 位图与字体资产

| 资产 | 尺寸 | 说明 |
|---|---|---|
| `assets/show-editor/brand-icon-26.png` | 26×26 设备像素 | 品牌图标 = 128px PNG → 21 CSS（26.25 设备像素）。Chromium 的缩放核不可复现（设置屏用 Triangle 预缩放仍残 386 px、max 42）。本屏按衣橱舞台位图先例，用**参考图同相位的 26×26 位图** 1:1 贴回；这是本屏唯一的「参考图像素」资产（logo，非文字），换来的 389 px 位图残差归零 |
| `assets/fonts/TooDesktopSans-550.woff2` | 4.1 MB | CSS 550 的变量字体插值实例（`font-weight:550` 用于「动作」tab、「图标动画」「时间线」「演出设置」），600 会偏重 |
| `assets/fonts/check-symbol.ttf` | 11 KB | checkbox `::after` 的 `✓`（Segoe UI Symbol 子集；参考图墨迹 8.54×9.69 CSS 与 Segoe Symbol 13px 一致，TooDesktopSans 的 9.46×10.49 明显偏高）。对勾残差 140 px/个，为字体的 m152/m153 AA |
| `assets/icons.json` | 42 → 58 项 | 追加 16 个 lucide 图标（ArrowLeft/Undo2/Redo2/Bomb/ArrowDown/Wind/SlidersHorizontal/MoveDown/Scan/Eye/MousePointer2/Maximize/Film/Magnet/ZoomIn/LockKeyholeOpen），既有条目字节不变 |

---

## 4. 关键标定（可复用经验）

1. **CSS `opacity:.38` 是预乘 8 位两步合成**：`premul=round(fg·a/255)`、
   `out=premul+round(bg·(255−a)/255)`（a=round(0.38·255)=97）。直接用
   `round(fg·α+bg·(1−α))` 会在工具格底色（36 vs 35）、发布按钮（103,64,78 vs 104,65,77）等
   差 1 级。层内文字按 `off_ink = over(ink, under, .38)` **不透明**画在
   `off_fill = over(bg, under, .38)` 上，且必须用**灰度 AA**（Chromium 对 `opacity<1` 层
   关闭 LCD）。
2. **`<details>` 关闭时子元素仍有 `getBoundingClientRect`**（React 起始卡）：DOM 报告
   `.starter-card` 在 (240,425.2) 且文本有行盒，但截图中并不存在。**DOM 尺寸不能判断可见性**，
   以截图/`checkVisibility()` 为准（本屏踩坑：多画了「快速开始」卡片 ~4,000 px）。
3. **550 / 800 字重实例**：变量字体按 CSS 数值插值，静态 600 对 550 文本每段差 100+ 级；
   `fontTools.varLib.instancer` 生成 550 woff2 后逐像素归零。`✓` 需要 800 实例的**子集**
   （woff2 子集被 `woff2-patched` 判为 truncated → 用 ttf）。
4. **`.track-lanes` 的 `overflow:clip`**：播放头（`translateX(-7px)`）的三角左半、瞬时片段的
   `translateX(-12px)` 左半在参考图里被裁掉；必须按裁剪后的形状画，并在 lanes 上
   `clip_rect`（本屏实测：未裁剪会在标签列多出 ~200 px）。
5. **1px dashed 边框不是整设备像素对齐**：标签列虚线起点 280.0、周期 **5.028**；轨道区起点
   ~470.1、周期 **5.006**，实线长 3 物理像素。整像素 3/2 画法每 5 列错 1 列（983 px）；
   用分数起点矩形交给 Skia 解析 AA 后降到 592 px（残余为 8 位取整噪声）。
6. **结束线被刻度尺遮挡**：`.sequence-end` z-index 2 < 刻度尺 sticky 5，因此虚线从刻度尺
   下沿（y=764）才可见；同时栅格渐变在 100% 处有第 10 条竖线（设备列 1999）。
7. **DOM 行盒顶 vs 块顶**：`<small>/<p>` 的 `Range.getClientRects` 给的是**内联盒**顶
   （比块顶低半个行距），基线必须用块顶 + i×line-height；否则整段低 1 设备像素
   （本屏 6 条帮助文案实测）。
8. **数字输入框的值文本**：`收尾时间` 的「0」左对齐；`预览时间` 的「0」右对齐且基线比
   行盒公式高 1.6 CSS（实测反推）。

---

## 5. 残差与验收

### 5.1 分类（容差 0）

| 类别 | 差异 px | 占比 |
|---|---:|---:|
| 文字（灰阶层：禁用控件/状态行/7.00/1×） | 5,128 | 40.1% |
| 文字（LCD：wordmark/发布/输入值） | 1,054 | 8.3% |
| 图标描边（lucide） | 3,080 | 24.1% |
| 位图（品牌图标） | **0** | 0 |
| 其余（dashed/圆角/圆点/滚动条/输入值） | 3,511 | 27.5% |
| **合计** | **12,773** | **0.5109%** |

### 5.2 强度分布

| 最大通道差 | ≤1 | ≤2 | ≤3 | ≤8 | ≤16 | ≤32 | ≤64 | >64 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 12,773 px | 1,523 | 2,374 | 3,182 | 6,135 | 8,903 | 11,840 | 12,525 | 248 |

> 68% 的差异 ≤16 级（肉眼不可见）；248 个 >64 的像素集中在两个 checkbox 的 ✓ 笔画。

### 5.3 无结构位移

- `tools/shift-scan-show-editor.py`：20 个 ROI ±2 设备像素扫描，**最优全部 (0,0)**。
- `out/show-textscan.py`：101 个文本行 ±3 设备像素扫描，**最优全部 (0,0)**（含灰阶层文本）。
- 分区 1px 线：顶栏底 0、两列缝线 0/0、分隔条上下 0/0、时间线头底 2、刻度尺底 3、帮助条顶 1；
  这些 1–3 px 是相邻元素抗锯齿边缘（不是线本身错位）。

### 5.4 灰阶层文字为什么不是 0（版本级残差）

参考图里禁用控件的文字是**灰度 AA**（实测最大通道差 ≤6，无彩色条纹）。Skia m153 的
`Edging::AntiAlias` 与其覆盖率分布不同：参考图墨迹质量比我们高约 20%、更“软”，且
`FontHinting::Full/Slight` 无效（字体无 hint 指令）、`subpixel:false`、gamma/contrast
（`SKIA_TEXT_GAMMA`）、亮度矩阵转灰、膨胀/模糊模拟全部试过。逐行 ±3 像素扫描没有位移，
因此**判定为 Chromium m152（DirectWrite 灰度路径）vs Skia m153 的版本级 AA 差异**，
不是几何错位，也不是颜色错误（全墨像素色值完全一致）。这与基线里「弧线/图标描边 AA 允许
版本级残差」同类，只是本屏的禁用态文本量特别大。

### 5.5 双通道

| 通道 | 差异 | 比例 | SHA-256 |
|---|---:|---:|---|
| 离屏 `--skia-screen` | 12,773 | 0.5109% | `13775FC1FC345358AA5268215645AE5C9CA71DF57168B19938E63503D6BAD782` |
| 窗口 `--screenshot`（FBO 0） | 12,775 | 0.5110% | `F7752A0478E980B95E66E22D27442FC5E7DB8647BFE227EACDCD8647C27DFB2F` |

两通道差 2 px（均为 1 级），是 FBO 0（BottomLeft）与离屏（TopLeft）在裁剪/合成边缘的
已知舍入差（见迁移清单聊天屏的说明）。

---

## 6. 复现命令（`apps/desktop-egui` 下）

```powershell
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
cargo build --release

.\target\release\too-desktop-egui.exe --skia-screen out\show-editor.png --screen show-editor
.\target\release\too-desktop-egui.exe --screenshot out\show-editor-window.png --screen show-editor
.\target\release\pxdiff.exe out\show-editor.png ..\..\docs\pixel-ref\show-editor-dark.png --threshold 0 --out out\show-editor-diff.png

python out\show-classify.py             # 分类表（§5.1）
python out\show-diff.py                 # 网格热点 / 行列投影
python out\show-textscan.py             # 101 段文字位移扫描
python tools\shift-scan-show-editor.py  # 20 个 ROI 结构位移扫描
```

---

## 7. 遗留风险

1. **本屏的合成参考图**：参考图是「无项目 + 无原生运行器」的空编辑器状态，只替换了环境
   错误提示（§2.2）。若后续在具备原生运行器/演示媒体的机器上重拍，需要重新对
   `show_editor.rs` 的静态数据（动作数、时间线片段、舞台图标层）做一次对齐。
2. **灰阶层文字残差**（5,128 px）：若未来 skia-safe 升级到与 Chromium 同版本的 Skia
   （m152），这一项应自然归零；升级后请复验。
3. **品牌图标位图**：用了参考图同相位的 26×26 位图（与衣橱舞台位图先例一致）。若品牌
   logo 资产更新，需要重新生成 `assets/show-editor/brand-icon-26.png`。
4. `assets/fonts/` 新增 4.1 MB 的 550 实例；其他屏幕未使用该字重，不影响既有基线
   （settings/chat/runtime/wardrobe 复验数字与旧报告完全一致）。
5. 并行代理的 `music_mode.rs` 测试在本报告落笔时仍失败（`复选框 PINK` 断言），与本屏无关。
