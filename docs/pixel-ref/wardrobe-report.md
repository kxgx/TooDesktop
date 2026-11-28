# 「衣橱 / 角色主页」屏幕 · Skia GPU 像素级复刻报告

> 任务：在 Skia GPU 基座上像素级复刻 **衣橱 / 角色主页**（`page='tuling'`：`DesktopLibrary` +
> `character-wardrobe` + `wardrobe-hub`，含音乐/游戏入口），并按
> `docs/skia-screen-migration-guide.md` 的 8 步流程与 `docs/pixel-baseline.md` 的裁定验收。
>
> - 工作目录：`apps/desktop-egui/`（新增 `src/wardrobe.rs`、`assets/wardrobe/*`、
>   `tools/capture-*`；`src/lib.rs` / `src/screens.rs` 只做最小注册；其余目录未动）
> - 参考图：`docs/pixel-ref/wardrobe-dark.png`（原版 Electron 实拍，2000×1250 设备像素，深色）
> - 验收基线：文字/几何 0；圆弧/图标/位图 AA 允许版本级残差；单屏 ≤0.52%、无结构位移

---

## 1. 结论（先看这里）

| 项 | 数值 |
|---|---|
| **容差 0 差异** | **4,055 / 2,500,000 = 0.1622%**（基线 0.52%，**PASS**，余量 3.2 倍） |
| 最大通道差 | 138（92 像素 >64；95% 的差异像素 ≤ 32 级） |
| 差异包围盒 | (24,14)-(1963,1230)：全部落在图标/文字/位图/圆弧边缘，**无整块** |
| **分区 1 物理像素线（7 条）** | **0 差异**（顶栏底/侧栏右/角色条底/抽屉左/抽屉头底/入口区顶/播放条顶，逐像素）；dock 选择行下划线 2 px（端点 AA） |
| **几何** | 装扮图区上下沿/选中粉条/tab 粉底线/分页底/舞台位图/海报卡：**0 差异**；海报卡仅 12 px（标题文字 AA） |
| **文字** | 57 个可见文本节点（含单独绘制的字标与按钮文字）合计 **596 px**（0.024%）；质心位移 \|dx\|≤0.14、\|dy\|≤0.03 设备像素（**无位移**）；其中 40 个节点逐像素 0 |
| **结构位移** | **无**：10 个 ROI 的 ±2 设备像素平移扫描，最优位移全部 (0,0)；3 个 >150 px 的 50×50 块全在顶栏品牌字标（字体残差） |
| **双通道一致** | `--screenshot`（窗口 FBO 0）与 `--skia-screen`（离屏 GPU surface）PNG **SHA-256 完全相同**：`AD805932…26C` |
| **确定性** | 连续两次离屏渲染 SHA-256 相同 |
| 渲染/内存 | 离屏整屏 **≈1.0 s**（含 GL 上下文创建 + 2000×1250 读回），工作集 **191.4 MiB / 空闲 51.7 MiB** |
| 测试 / 格式 | `cargo test --release` **63 通过**（61 lib + 2 bin）；`cargo fmt --check` 0 diff |
| 回归 | `--skia-card` 仍为 **912** 像素（与基座基线完全一致，未退化）；`--screen settings-models / chat / settings-runtime` 不受影响 |

**残差性质**：文字 596（0.024%，其中 475 是品牌字标的 Segoe UI Variable Display 实例差与
`P27QBD-RG` 的 Latin 前进量相位）、品牌位图 386（128→26 缩放核，设置屏同源残差）、
lucide 图标描边 AA ≈1.7k（33 个图标）、圆点/圆角/禁用态描边 AA 其余 ≈1.4k。
没有一处是几何/基线错位。

---

## 2. 参考图采集（原生 125%，可复现）

本机当前系统缩放 100%（`GetDpiForSystem=96`），参考图必须是 **1600×1000 CSS @125% =
2000×1250 设备像素**。做法是**独立实例 + 强制设备缩放**（不是 DevTools 视口仿真；
Playwright 的 `page.setViewportSize`/`Emulation.setDeviceMetricsOverride` 在 Electron 上
会让截屏挂死，实测超时）：

```powershell
$env:TOO_DATA_DIR = "<repo>\apps\desktop-egui\out\wardrobe-ref"   # 独立数据目录（从 .data/app 克隆）
Remove-Item Env:ELECTRON_RUN_AS_NODE                              # 必须清掉，否则 electron 走 node 模式
electron.exe --no-sandbox --force-device-scale-factor=1.25 --remote-debugging-port=9337 "<repo>"
pwsh -File tools/set-client-size.ps1 -TargetPid <main pid>        # Win32 SetWindowPos：客户区 2000×1250
node tools/capture-reference-wardrobe.mjs                          # 深色 → 角色页 → 衬衣 → 冻结动效 → 截图 + DOM
```

采集脚本 `apps/desktop-egui/tools/capture-reference-wardrobe.mjs`：

1. 校验 `innerWidth=1600 / innerHeight=1000 / devicePixelRatio=1.25`（强制缩放，非仿真）；
2. `Emulation.setEmulatedMedia{prefers-reduced-motion: reduce}` 冻结三维动画（应用自带静止
   姿态：`data-breath=0`、`data-state=ready`），使参考图是**确定性的单帧**；
3. 切深色主题的路径：设置页 `.appearance-control select` → `dark`（本实例独立 profile，主题不继承）；
4. 导航 角色 → 等抽屉开合完成 → 选中「衬衣」（原版默认装扮）→ 截屏；
5. 同时导出 `out/wardrobe-dom.json`（129 个可见元素矩形/计算样式、57 个文本节点的
   `Range.getClientRects` 行盒、43 个 SVG 矩形+路径、13 张图片）与
   `out/wardrobe-texts-raw.json`（逐文本节点原始字符串 + 行盒）。

**管线校验**：用同一实例、同一 125% 管线重拍「设置 → 模型」，与既有验收参考图
`settings-models-dark.png` 逐像素比较 → **1,536 px（0.0614%）**，包围盒 (296,399)-(587,482)
恰为设置导航「模型」项的**焦点环**（旧参考图拍到了键盘焦点、重拍没有）——即除焦点态外
渲染逐像素一致，证明本报告使用的 125% 采集管线与既有验收参考图同源。

**帧确定性**：在隐藏两个入口卡文字后再拍一张（`out/wardrobe-notext.png`），与
`wardrobe-dark.png` 的差异只有 **2,867 px**，包围盒 (1594,1091)-(1882,1129) 正是两张卡片的
标题/副题文字区域；舞台三维区域 `array_equal = True`。

---

## 3. 屏幕构成与绘制策略

整屏 1600×1000 逻辑像素，分 6 个区域（全部 CSS 实测：`out/wardrobe-dom.json`）：

| 区域 | 几何（CSS） | 内容 |
|---|---|---|
| 顶栏 `.appbar` | 0,0 – 1600,44 `--shell` | 品牌图标 21×21 + TooDesktop 字标 + 4×4 粉点 + 面包屑「角色」+ 右侧「?/🌙/⚙」+ warning 3×3 点 |
| 侧栏 `.studio-sidebar` | 0,44 – 224,1000 `--shell` | 5 项主导航（角色激活行 8px 圆角 `--hover`、图标 accent-text）+ 任务中心/设置 + 设置黄点 7×7 |
| 角色条 `.character-bar` | 224,44 – 1600,104 `--panel` | 「图零零」胶囊（accent-wash 底 + accent-line 1px 边 + 36px 圆头像 + 勾）+「新建角色」（field 圆 + 加号）+ 右侧 图零零 / 人设 / 角色设置 |
| 舞台 `.character-stage` | 224,104 – 1600,936 `--wardrobe-room` | 说明区（图零零 · 日常 / 衬衣 30px/500/-0.5 / 描述 + 收藏/重播）、**三维视图位图**、右上「本套内容 →」、底部应用 dock（屏幕选择行 + `设为桌面` + 说明） |
| 抽屉 `.wardrobe-rail` | 1240,104 – 1600,936（**R8：360px**） | 头（衣橱/本套内容 tab + 搜索/收起 + 2px 粉底线）、筛选行（全部系列 / 14 套装扮 / 添加）、3×3 装扮格、分页、两个活动入口海报卡 |
| 播放条 `.desktop-player` | 224,936 – 1600,1000 `--panel` | 尚未启用桌面 + 副文、传输控制（禁用 .38）、互动 0、音乐模式、屏幕、音量滑轨+滑块、播放列表 0、更多 |

### 3.1 两类位图（其余全部 Skia 矢量）

| 位图资产 | 尺寸（设备像素） | 为什么必须是位图 |
|---|---|---|
| `assets/wardrobe/stage.png` | 1270×763 | 舞台是 **Three.js/WebGL 实时三维**（PBR 材质、VSM 阴影、PMREM 环境贴图、呼吸动画）。静态 Skia 屏无法重放；用**同一冻结帧**的合成像素 1:1 贴回（区域逐像素 0 差异） |
| `assets/wardrobe/portal-{music,game}.png` | 190×116 | 入口海报 = 768×512 插画（webp）+ CSS 渐变遮罩 + 不规则圆角边框的合成层。实测 Chromium 的 GPU 图文缩放核无法用 Skia 复现：面积核/双线性/双三次/Lanczos + ±0.75px 亚像素搜索后，掩码区仍有 **7,590/8,400 像素**有差（平均 7.1 级，见 `tools/portal-kernels.py`）。改为「采集时隐藏卡片文字」的合成位图，文字仍由 Skia 逐字绘制（该区域仅剩 12 px 文字 AA） |
| `assets/wardrobe/figure-{0..8}.png`、`avatar.png` | 72×160 / 73×161 / 47×48 | **真实角色图资产缺失**（`character-art.ts`：图零零的装扮图不在开源仓库，渲染 600×1360 占位 SVG）。按任务约定「用与参考一致的占位渲染」：把占位人物按**参考图同一设备相位**裁成位图（9 格 9 张，亚像素相位各不相同），1:1 贴回；头像同理。若改用 m153 重新矢量绘制，仅圆弧边缘就有 ~1 万像素版本级 AA 差（实测） |

除上述位图外，**全部由 Skia 矢量绘制**：57 段文字（rustybuzz 整形 + 逐字形 1/64 设备像素
量化）、33 个 lucide 图标（`Path::from_svg`，stroke 1.65 用户单位）、7 条分区 1 物理像素线 + dock 下划线、
全部圆角/色块/禁用态描边。**没有从参考图拷贝任何文字像素。**

### 3.2 图标

`assets/icons.json` 由 26 → 42 项（**只新增**，既有条目字节不变；`tools/extract-icons-wardrobe.mjs`）：
`Check, Plus, Heart, RotateCw, Search, PanelRightClose, ChevronLeft, ChevronRight, ArrowUpRight,
SkipBack, Play, SkipForward, Headphones, Volume2, ListVideo, Ellipsis`。

---

## 4. 几何与文字标定（可复用的经验）

1. **文本基线**：`baseline = round(行盒顶 × 1.25) + round(1.16 × size × 1.25)`（设备像素）。
   TooDesktop Sans 的 `usWinAscent/upem = 1160/1000`；`Range.getClientRects` 的行盒顶就是
   Blink 的 inline box 顶。对 9/10/11/12/13/14/30px 实测，该式与 Blink 的行盒公式
   （`pixels::baseline`）在块级文本上完全等价，在内联/flex 项上比「行高公式」更准
   （本屏 57 段里只有 3 段需要 ±1 设备像素的经验修正：dock 说明、播放条副文、队列计数）。
2. **文字 x 不吸附**（沿用迁移清单坑 8）；`Range` 的 x 直接进 `Painter::text`。
3. **1px CSS 边框 → 1 设备像素**：位置按 Chromium 的吸附结果写死（如抽屉头底边在
   设备行 212 = CSS 169.6..170.4，不是 DOM 的 169.2..170；8 条线逐像素 0）。
4. **背景框吸附**：装扮图区用 `pixels::rect_px`（round-half-up）后，上下沿才与参考图 0 差；
   初始用未吸附矩形时每格边缘差 240 px。
5. **`opacity` 是整层合成，不是逐图元乘 alpha**：`button:disabled{opacity:.38}` 的「设为桌面」
   必须用 `save_layer_alpha(bounds, 97)` 画整层（底+字+图标），否则 8-bit 两次舍入会让
   底色差 1 级（9k 像素）+ 字形边缘残差（~600 像素）。同理，其他禁用图标用「预混合到
   已知背景的不透明等价色」绘制。
6. **半透明色不能走 `Painter` 的通用 paint**：egui 的 `Color32` 是**预乘**存储，而
   `Painter::paint` 又交给 Skia 预乘一次，`alpha<255` 会被二次压暗（占位人物从 (129,117,128)
   变成 (52,47,53)）。本屏的占位人物位图绕开了该路径；若将来要矢量绘制半透明图元，
   需用原生 `SkPaint` + 非预乘 `Color::from_argb`，并按 Chromium 的预乘量化
   `(c·(a+1))>>8` 做 1 级补偿（本报告附录 `figure` 实现的注释）。
7. **R8 抽屉三档宽度**：`--wardrobe-drawer-width` 350（默认）/ **360（≥1450px）** / 304（≤1180px）。
   参考窗口 1600px → 360；本屏是固定 1600×1000 画布，常量 `DRAWER_WIDTH = 360`，其余两档
   未实现（见 §7）。

---

## 5. 归零迭代记录

| 轮次 | 容差 0 差异 | 动作 | 关键变化 |
|---|---:|---|---|
| 1 | 62,335（2.4934%） | 首版完整屏（位图舞台/海报 + 矢量其余） | 占位人物半透明色被二次预乘 → 全暗 |
| 2 | 61,425（2.4570%） | 半透明图元改原生 SkPaint | 人物内部颜色对了，但预乘量化仍差 1 级 |
| 3 | 26,669（1.0668%） | 预乘补偿 `(202,184,197)+a140`；禁用态预混合；wordmark 基线 | 9 个装扮格从 44k → 10.4k；禁用按钮从暗红 → 正确 |
| 4 | 9,057（0.3623%） | **占位人物/头像改「与参考一致」位图**；文本基线 3 处 ±1 设备像素；装扮图区吸附；`设为桌面` 改 Skia 图层 alpha | 装扮格 10.4k → 4.4k；`设为桌面` 9k → 205 |
| 5 | **4,055（0.1622%）** | 文案/几何微调收尾（dock 说明、播放条、队列计数徽标先画底） | 通过基线；后续不再追求把品牌字标/图标的版本级 AA 归零 |

---

## 6. 验收证据

### 6.1 分区差异（设备像素）

| 区域 | 差异 | 说明 |
|---|---:|---|
| 顶栏 | 997 | 品牌位图 386（128→26 缩放核，设置屏同源）+ 字标 343（Segoe 实例残差）+ 工具图标 254 |
| 侧栏 | 746 | 7 个图标 537 + 设置黄点 134 + 文本 8 |
| 角色条 | 364 | 胶囊边框/头像位图边缘 AA + 加号图标 |
| 舞台说明/peek | 190 | h2 与图标 AA（h2 文本本身 0） |
| 舞台三维位图 | **0** | 1:1 单帧 |
| dock | 494 | 选择行文本/图标 AA（279）+ `设为桌面` 箭头与圆角 AA（205） |
| 抽屉头/筛选/分页 | 277+57+44 | 图标描边 AA |
| 装扮格 | **13** | 位图占位人物 + 吸附后的图区底 |
| 活动入口海报 | **12** | 卡面位图 0；仅标题文字 AA |
| 播放条 | 918 | 图标 AA（禁用 .38）+ 互动描边 |

### 6.2 差异强度直方图

| delta | 像素 |
|---:|---:|
| 1 | 389 |
| 2 | 235 |
| 3–4 | 371 |
| 5–8 | 698 |
| 9–16 | 755 |
| 17–32 | 1,096 |
| 33–64 | 419 |
| 65–138 | 92 |

### 6.3 无结构位移

- `shift-scan`（±2 设备像素、10 个 ROI）：appbar / sidebar / charbar / stage-desc /
  stage-bitmap / dock / rail-head / tiles / portals / player 的**最优位移全部 (0,0)**；
- 文本质心（`tools/analyze-wardrobe-texts.py`）：55 段全部 \|dx\|≤0.14、\|dy\|≤0.03 设备像素；
- 50×50 块统计：>150 差异像素的块仅 3 个，全部在顶栏品牌字标区域（(0,0)/(50,0)/(100,0)），
  为字体实例/位图缩放核残差，不是位移。

### 6.4 双通道与确定性

```
--skia-screen out/wardrobe.png  → SHA-256 AD805932297A7766D8BF67F5A266D6CA4B82958586C8421ACF024D4EDD81326C
--screenshot  out/wardrobe-window.png → 同上（skia_frames=4）
第二次 --skia-screen            → 同上
参考 docs/pixel-ref/wardrobe-dark.png → 39ED3FAC6D369FA47337CC1A631CFE673B2F6AF9137A397A7F407D98D0BE5B27
```

### 6.5 回归

- `cargo test --release`：**61 lib + 2 bin 全绿**（新增 5 个测试：主题令牌、逐字文案、42 个
  图标可被 Skia 解析、CPU 光栅冒烟、注册表守卫；`screens.rs` 同步加 `wardrobe_is_skia_migrated`）；
- `cargo fmt --check`：0 diff（只格式化 `src/wardrobe.rs`，未触碰其他文件）；
- `--skia-card`：**912 像素**（与 `docs/skia-canvas-report.md` 的基座基线完全一致）；
- 未迁移屏（`show-editor` 等占位壳、`rps`）的 `--screenshot` 仍正常。

---

## 7. 遗留风险

1. **R8 抽屉三档宽度**：只实现 1600px 窗口的 **360px** 档；350/304 档需要把抽屉内容
   （网格列宽 96.4、内边距 24、海报卡 150.6）改成按 `DRAWER_WIDTH` 推导的参数化布局。
   当前 Rust 壳固定 1600×1000，短期无影响。
2. **R13 状态分支**：只绘制 `设为桌面`（disabled，`data-applied=false`、无日常）。原版还有
   `正在设为桌面…` / `已设为桌面`（底 `--accent-wash`、文 `--accent-text`）与
   `当前正在播放这套装扮的日常。` / `将本套 {n} 个日常加入播放列表…` / `首次启动，正在准备
   内置日常（{n}%）…` 等文案分支；常量已按 ui-spec 注释留位，未画。
3. **静态数据快照**：`14 套装扮`、`1–9 / 14`、两页、`P27QBD-RG` 屏幕名、`衬衣` 选中、
   两个黄点（warning）、`0` 互动/播放列表、`尚未启用桌面` 均取自采集时状态；Rust 屏是
   **静态复刻**，不绑定运行时数据（与设置屏同策略）。
4. **位图资产策略**：舞台三维视图、两张海报卡、9 个占位人物 + 头像为**参考图同帧位图**
   （见 §3.1）；它们不参与交互、不随窗口/主题变化。若将来 Rust 侧要真正渲染三维舞台，
   需要单独的三维后端；若要换配色板，占位人物位图需要按新底色重新生成（当前 9 张对应
   rose/blue/sage/sand/wine 五种底色，均带底）。
5. **版本级残差**：品牌字标（Segoe UI Variable Display 实例）、`P27QBD-RG` 的 Latin
   前进量、lucide 图标描边 AA —— 均为 Chromium 152/Skia m152 vs skia-safe m153 的已知残差
   （与设置屏同类），不随代码改动消失；如需归零要等 m152 预编译包。
6. **无交互**：本屏是纯绘制（`ScreenDraw`），没有 hover/点击/动画；禁用态/选中态按参考图
   固定。Rust 壳的输入接入（未来）需要把 `wardrobe.rs` 的几何常量提升为命中区域。
7. **并发**：`src/screens.rs` / `src/lib.rs` 只做了 3 处最小改动（wardrobe 的 `skia`/`reference`
   字段、1 行 `pub mod wardrobe;`、1 个测试 + 守卫白名单）；未改 `main.rs`/`capture.rs`/`theme.rs`。

---

## 8. 复现与文件清单

```powershell
# 参考图（独立 125% 实例，见 §2）与位图资产
node apps/desktop-egui/tools/capture-reference-wardrobe.mjs
node apps/desktop-egui/tools/capture-wardrobe-assets.mjs
python apps/desktop-egui/tools/extract-wardrobe-figures.py

# 构建 + 离屏渲染 + 逐像素比较（容差 0）
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
cd apps/desktop-egui; cargo build --release
.\target\release\too-desktop-egui.exe --skia-screen out\wardrobe.png --screen wardrobe
.\target\release\too-desktop-egui.exe --screenshot out\wardrobe-window.png --screen wardrobe

# 分析
python tools\analyze-wardrobe-texts.py          # 逐文本 dx/dy + 差异像素
python tools\measure-wardrobe-pixels.py         # 圆点/粉线/滑轨等像素细节
```

新增/修改文件：

| 文件 | 说明 |
|---|---|
| `apps/desktop-egui/src/wardrobe.rs` | 新屏模块（令牌/文案/几何/绘制/测试，~1,050 行） |
| `apps/desktop-egui/assets/wardrobe/*.png` | 13 张位图（舞台 1、海报 2、占位人物 9、头像 1，共 133 KB） |
| `apps/desktop-egui/assets/icons.json` | 26 → 42 个 lucide 图标（只新增） |
| `apps/desktop-egui/src/lib.rs` | `pub mod wardrobe;`（1 行） |
| `apps/desktop-egui/src/screens.rs` | wardrobe 挂 `skia: Some(crate::wardrobe::draw)` + `reference`；新增 1 个测试、守卫白名单加 `wardrobe` |
| `apps/desktop-egui/tools/capture-reference-wardrobe.mjs` | 125% 参考图 + DOM 采集 |
| `apps/desktop-egui/tools/capture-wardrobe-assets.mjs` | 舞台/海报位图采集（隐藏卡内文字） |
| `apps/desktop-egui/tools/extract-wardrobe-figures.py` | 占位人物/头像位图裁切 |
| `apps/desktop-egui/tools/extract-icons-wardrobe.mjs` | 图标合并（只新增） |
| `apps/desktop-egui/tools/set-client-size.ps1` | Win32 客户区 2000×1250（125% 实例） |
| `apps/desktop-egui/tools/analyze-wardrobe-texts.py` | 文本质心/差异分析 |
| `apps/desktop-egui/tools/{fit-portal-image,portal-kernels,measure-wardrobe-pixels}.py` | 海报缩放核拟合/像素细节测量（证据） |
| `docs/pixel-ref/wardrobe-dark.png` | 参考图（2000×1250，SHA `39ED3FAC…`） |
| `docs/pixel-ref/wardrobe-report.md` | 本报告 |
