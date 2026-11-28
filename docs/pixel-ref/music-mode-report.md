# 「音乐模式」屏 · Skia GPU 像素级复刻报告

> 任务：在 Skia GPU 基座上像素级复刻 **音乐模式**（原版 = 「角色主页」底部播放条
> 「音乐模式」按钮打开的 `<dialog class="studio-modal music-panel">`，默认态/无外部音频），
> 并按 `docs/skia-screen-migration-guide.md` 的 8 步流程与 `docs/pixel-baseline.md` 裁定验收。
>
> - 工作目录：`apps/desktop-egui/`（新增 `src/music_mode.rs`、`assets/fonts/music-check800.ttf`、
>   `tools/{capture-reference-music.mjs,classify-music-screen.py,shift-scan-music.py,text-centroid-music.py}`；
>   `src/wardrobe.rs` 增加 `draw_without_tour`（默认 `draw` 行为不变）、`src/lib.rs`/`src/screens.rs`
>   只做最小注册；其余目录未动）
> - 参考图：`docs/pixel-ref/music-mode-dark.png`（原版 Electron 实拍，2000×1250 设备像素，深色）
> - 验收基线：文字/几何 0；圆弧/图标 AA 允许版本级残差；单屏 ≤0.52%、无结构位移

---

## 1. 结论（先看这里）

| 项 | 数值 |
|---|---|
| **容差 0 差异** | **4,270 / 2,500,000 = 0.1708%**（基线 0.52%，**PASS**，余量 3.0 倍） |
| 弹窗区 / 底图 | 弹窗 **493**（占 260,000 弹窗像素 0.19%；占全屏 0.0197%）；压暗底图 **3,777**（0.1511%，继承已验收「衣橱 / 角色主页」屏的版本级残差） |
| 最大通道差 | **61**（>64 的像素 0 个；delta=1 占 14.52%） |
| 差异包围盒 | (24,14)-(1963,1230)：全部落在文字/图标/圆角 AA 边缘与压暗底图的继承残差，**无整块** |
| **几何 / 1px 线 / 实心色块** | 弹窗外框 1 设备像素、标题栏底边、偏好区上边、按钮粉底：**0 差异**；弹窗 border-box 与 DOM 的吸附值逐项核对 |
| **文字** | 10 个文本区域合计 **47 px**：6 个逐像素 0（eyebrow、h2、17px 标题、12px 副题、`视频与提醒`、`✓`）；`进入音乐模式` 2 px（delta=1）、`播放音乐时提醒我` 1 px、说明行 20 px、偏好说明 16 px、`✓` 边界 8 px（delta=1）——主路径（纯 CJK/短行）0 |
| **图标** | 332 px（Disc3 187 / Settings2 74 / X 39 / Play 32），全部为 lucide 描边 AA 与 SVG circle 的版本级残差，最大差 61 |
| **圆弧** | 114 px（主按钮四角 66 + 复选框粉圆 48），最大差 12（m152/m153 解析 AA） |
| **结构位移** | **无**：28 个 ROI 的 ±2 设备像素平移扫描，最优位移全部 (0,0)；文字质心 \|dx\|≤0.069 / \|dy\|≤0.008，图标 \|dx\|≤0.103 / \|dy\|≤0.093 设备像素（阈值 0.15 / 0.3） |
| **双通道一致** | `--skia-screen`（离屏 GPU surface）与 `--screenshot`（窗口 FBO 0）PNG **SHA-256 相同**：`134e7e4d…a99c`，两通道对参考图差异都是 4,270 |
| **确定性** | 连续两次离屏渲染 PNG SHA-256 相同 |
| 渲染 / 内存 | 离屏整屏 **≈1.2–1.4 s**（含 GL 上下文创建 + 2000×1250 读回），工作集 **216.1 MiB** |
| 测试 / 格式 | `cargo test --release` **全绿**（本轮运行 120 lib + 2 main = 122 通过，含并行屏测试）；本屏 6 个测试全绿；`cargo fmt --check` 全 crate **0 diff**（本屏 4 个文件亦 0） |
| 回归 | 衣橱 **4,055 不变**、`--skia-card` **912 不变**；settings-models 4,711、settings-runtime 3,943、chat 5,529、wizard 2,603、creation-canvas 9,485 均未退化 |

**残差性质**：弹窗 493 里 332 是 4 个 lucide 图标的 m152/m153 描边/圆弧 AA，114 是主按钮圆角与
复选框圆周的解析 AA（最大差 12，肉眼不可见），47 是文字的单画 1/64 相位残差（其中 36 px 是两个
CJK 区域的横/竖画）。**没有一处是几何/基线/缩放错位。** 压暗底图的 3,777 是已验收衣橱屏
4,055 的残差经过 58% 压暗后的自然衰减（本屏没有新引入底图差异）。

---

## 2. 参考图采集（原生 125%，可复现）

本机系统缩放 100%，参考图必须是 **1600×1000 CSS @125% = 2000×1250 设备像素**。
采集方式 = **独立实例 + 强制设备缩放**（不是 DevTools 视口仿真）：

```powershell
$env:TOO_DATA_DIR = "<repo>\apps\desktop-egui\out\music-ref-data"   # 从 out/wardrobe-ref 克隆的独立数据目录
Remove-Item Env:ELECTRON_RUN_AS_NODE                                 # DSH 会话默认 1，必须清掉
electron.exe --no-sandbox --force-device-scale-factor=1.25 --remote-debugging-port=9355 "<repo>"
pwsh -File tools/set-client-size.ps1 -TargetPid <main pid>           # 客户区 2000×1250 物理
node tools/capture-reference-music.mjs
```

采集脚本 `apps/desktop-egui/tools/capture-reference-music.mjs`：

1. 校验 `innerWidth=1600 / innerHeight=1000 / devicePixelRatio=1.25`；
2. `Emulation.setEmulatedMedia{prefers-reduced-motion: reduce}` 冻结三维舞台（应用自带静止
   姿态：`data-breath=0`、`data-state=ready`）与全部 CSS 动效；
3. 切深色主题（同原版设置页 `.appearance-control select → dark`，独立 profile 不继承）；
4. 导航 角色 → 等抽屉打开 → 选中「衬衣」（原版默认装扮）→ 先拍一张**弹窗打开前**的
   `out/music-background.png`；
5. 点底部播放条 `.desktop-music-button`（`desktop-player.tsx` 的唯一入口）→ 等
   `dialog.music-panel[open]` → 1.2 s 后截屏，同时导出 `out/music-dom.json`
   （弹窗 20 个元素 / 11 个文本节点 / 4 个 SVG 的矩形/计算样式/伪元素）与
   第二张 `out/music-mode-second.png`（确定性校验）。

**管线校验**：同实例同管线的 `out/music-background.png` 与既有验收参考图
`docs/pixel-ref/wardrobe-dark.png` 逐像素只差 **2 px**（(30,1181)-(38,1189)，侧栏黄色异常点，
max 1）——证明 125% 采集管线与衣橱参考图同源、底屏状态一致。
**帧确定性**：弹窗参考图与 1 s 后的第二张 PNG **SHA-256 完全相同**：
`ed3405f16ac063b262442d67a53ca71429918494feb00ddf9e51fb4bcd431324`。

### 2.1 采集时的真实数据状态（默认态）

| 项 | 值 | 对屏幕的影响 |
|---|---|---|
| `music.assignments` | `[]`（`resources/music/catalog.json` 只带目录，发行包没有打碟视频） | 副题走「每套装扮都有自己的打碟视频」；主按钮禁用 |
| `music.available` / `outfitId` | `false` / `null`（桌面未启用：`activeMode=null`、`profiles.tuling.current=null`） | 说明行走「先在衣橱里将装扮设为桌面。目前已提供：暂无」 |
| `music.phase` | `idle` | 标题「音乐模式」、按钮「进入音乐模式」 |
| `music.monitor` | `starting`（`MusicMode.listen()` 已调 `audio.start()`，原生 WASAPI 会话尚未回报） | **不显示**「暂时无法读取系统声音，将在音频设备可用后重试。」；`enabled=true` → 复选框为选中态 |
| 外部音频 / 歌曲 | 无（系统没有正在播放的音频，也不虚构歌曲） | **无邀请卡**；`music-track` 行不出现 |

采集时（08:56Z 截屏）弹窗里没有诊断提示，说明 `monitor ≠ unavailable`；同一数据目录的日志到
**09:41Z（远在截屏之后）** 才出现 `系统播放音频暂不可用 / 系统音频监测连接中断`。因此参考态是
`starting`（原生管道已起、`audio-state` 尚未回报），不是 `unavailable`；换机器采集时这个状态
可能变化，报告里如实记录。

`docs/ui-spec.md` §3.10 的邀请卡文案（`这首歌，交给图零零打碟？`/`听着音乐，换个桌面节奏？`、
`{曲名}`/`检测到外部音频`、`进入`/`暂不`）只在检测到持续外部音频时出现，本参考图**不包含**它；
其动效说明见 §7。若换机器时 `monitor` 变为 `unavailable`，弹窗会多一行诊断提示（含「复制诊断」），
不是本屏默认态。

---

## 3. 屏幕构成与绘制策略

原版音乐模式不是独立路由，而是角色主页上的一个原生 `<dialog>`（top layer）。因此整屏：

| 区域 | 几何（CSS） | 绘制 |
|---|---|---|
| 角色主页底图 | 0,0 – 1600,1000 | 复用 `crate::wardrobe::draw_without_tour(p)`（衣橱屏已验收；弹窗态把顶栏导览问号隐藏、工具组分隔线右移 32px，见 §4.6） |
| `::backdrop` | 全屏 | 1 个 `rgba(0,0,0,.58)` 不透明预乘色矩形（8-bit alpha 148） |
| 弹窗 `.music-panel` | border-box DOM (540,340.15)-(1060,659.85)；绘制吸附 (540,340)-(1060,660) | 外框 1 设备像素 `--line-strong` + `--panel` 底 |
| 标题栏 `.modal-heading` | 内容 (540.8,340.95) 518.4×70 | eyebrow `TooDesktop` 11px + h2 `音乐模式` 16px/500 + 关闭 X 17px + 底边 1 设备像素 |
| 控制区 `.music-controls` | (540.8,410.95) 518.4×174.3，padding 20 22 | `Disc3` 24 + 标题 17px/600 + 副题 12px / 按钮行（禁用主按钮 + 文字按钮）/ 说明行 12px |
| 偏好区 `.music-preference` | (540.8,585.25) 518.4×73.8，padding 16 22 | 上边 1 设备像素 + 13px 标题 + 11px 说明 + 14×14 复选框（粉圆 + ✓） |

弹窗总高 319.7 CSS：Chrome 把 border-box 吸附为设备 **650×400**（y 425..825），外框 1 设备像素；
内部两条分隔线由 DOM 分数位置吸附到设备行 **513** 与 **732**（DOM 换算分别是 513.69 / 731.56）。
本屏**没有新增位图**；底图里的舞台/海报位图沿用衣橱屏资产。弹窗内全部是 Skia 矢量 + 文字/图标。

---

## 4. 几何与文字标定（可复用的经验）

### 4.1 文本基线

沿用衣橱/向导屏的公式：`baseline_device = round(Range 行盒顶 × 1.25) + round(1.16 × size × 1.25)`，
`x` 直接用 DOM `Range.getClientRects()` 的分数 x（**不吸附**）。10 个文本区域里 6 个逐像素 0，
证明这套公式对 11/12/13/16/17px 的 CJK、Latin、混排都成立。

### 4.2 `letter-spacing` 的 computed 值不是实际使用值

`.eyebrow` 的 `letter-spacing:.06em`、字号 11px → `getComputedStyle` 报 **0.66px**；但 Blink
实际按 **0.65px** 排版（LayoutUnit/浮点取整）。用 0.66 时 `t`/`o` 两个字形落进相邻的
1/64 设备像素相位桶，`TooDesktop` 一行差 **100 px（max 61）**；改 0.65 后整行**逐像素 0**。
遇到小字号 `letter-spacing` 先对 ±0.01px 做一次扫描。

### 4.3 复选框：吸附后的 9 设备像素圆 + TooDesktopSans 800 的 `✓`

- `input[type=checkbox]` 是 `appearance:none` 的自绘控件：14×14 CSS、`border-radius:8px`
  （CSS 夹到 7px）、选中态 `--pink` 底+边。Chromium 把 **border-box 吸附为设备 18×18**
  （DOM 14 CSS = 17.5 设备，round 到 18），并把圆角半径按 **9 设备像素** 画 → 圆心
  (1288,778) 的圆。按 DOM 的 8.75 设备半径画：整圈差 **83 px**；改成 CSS 圆心 (1030.4,622.4)
  / r=7.2（=设备 9）后只剩 48 px 版本级圆周 AA（max 12）。
- `content:"✓"`：`font-size:13px; font-weight:800; line-height:1`。CDP
  `CSS.getPlatformFontsForNode` 对 `::after` 返回
  `familyName:"Noto Sans SC", postScriptName:"Noto-Sans-SC-Bold", isCustomFont:true` ——
  **不是 Segoe UI Symbol**，而是本项目 `TooDesktop Sans` 变量字体的 800 实例。
  `::after` 宽 9.55px 与 800 实例的 advance `734/1000×13 = 9.54` 一致（Segoe UI Symbol 的
  `1534/2048×13 = 9.74` 对不上）。按 TooDesktopSans 800 画后墨迹 bbox/像素数/质心与参考图
  **完全一致**（bbox 1281..1293 × 773..784，墨量 7545、质心 1287.33/779.13 全等），只余 8 px
  delta=1 的 LCD 相位。
- `::after` 的 grid 项：`left = 1024.0+(12.4−9.55)/2 = 1025.425`，
  `top = 616.35+(12.4−13)/2 = 616.05`；行盒 13px、字体 content 高 `1.448em`
  （usWinAscent 1160 + usWinDescent 288）→ 基线
  `616.05 + (13−18.824)/2 + 15.08 = 628.218`。按这个基线逐像素吻合。
- 字体资产：`assets/fonts/music-check800.ttf`（3,252 B，单字形 U+2713 的 800 实例）。
  它由 `TooDesktopSans-check800.woff2` 离线解码而来：该 woff2 子集在本工程
  `woff2-patched 0.4` + `FontMgr` 路径上建不起 Typeface（`check_font()` 实测返回 None）。
  正交做法也可以是「屏内本地加载 ttf」，避免改动共享 `fonts.rs` 的字重下标表（坑 28/54）。

### 4.4 禁用主按钮：整层 opacity 的 8-bit 等价

`button:disabled{opacity:.38}` 在 Chromium 里是**整层合成**：8-bit alpha = 96，混合结果按
round（`round(240×96/255 + 36×159/255) = 113`，实测按钮底 `(113,74,88)`）。Skia 的
`save_layer_alpha` 是 floor，alpha=96 时整体暗 1 级（4,116 像素差）；**alpha=97** 才逐像素
等于 Chromium（113/74/88）。层的绘制盒要吸附：DOM border-box x=703.5 → 绘制 x=704，
高 40 设备行（DOM 32 CSS）；但**层内文字/图标的 x 仍用 DOM 分数值**（Play 575.6、
文案 595.6），不随背景盒吸附。

### 4.5 弹窗外框/分隔线的吸附

弹窗 DOM 高 319.7、宽 520；Chromium 将 border-box 吸附成设备 [675,425] 650×400：
四边外框各 1 设备像素（`--line-strong`），底色 `--panel` 从 426..823 行。标题栏底边在设备
行 513（DOM 410.95 → 513.69 → 吸附 513），偏好区上边在设备行 732（DOM 585.25 → 731.56 →
吸附 732）。按 DOM 小数画边框会在线两侧各半覆盖，整屏多 2–3 千差异像素。

### 4.6 弹窗打开会改变底屏

原版任意 `dialog[open]` 时，`guided-tour.tsx` 的 `currentTour()` 会把导览目标置空 →
顶栏 `TourButton`（问号）不再渲染；右侧工具组是右对齐 flex，少一个 28px 按钮 + 4px gap 后
组左缘（`::before` 分隔线）从 1347.2 右移到 **1379.2**，月亮/设置/状态点位置不变。
因此不能直接复用 `wardrobe::draw`：本屏用新增的 `draw_without_tour`（默认 `draw` 行为不变），
少了这一处会有 173 px 差。这是「复用已验收屏做弹窗底图」的通用坑。

### 4.7 图标

lucide 图标 paint offset 吸附整设备像素（`snap`），尺寸/位置直接取 DOM 的 SVG rect：
`Disc3` 24 @(562.8,444.4)、`X` 17 @(1010.7,367.05)、`Settings2` 14 @(707.2,508.85)、
`Play` 14 @(575.6,508.85)。4 个图标合计 332 px AA（Disc3 含两个 SVG circle 的近似路径，
份额最大 187，但 ±2px 平移扫描最优 (0,0)、质心偏移 ≤0.1 设备像素，不是位置问题）。

---

## 5. 差异分类与残差归因

分类脚本 `tools/classify-music-screen.py`（ROI 归属，已按最终类别去重）：

| 类别 | 差异像素 | 占全屏 | 最大差 | 说明 |
|---|---:|---:|---:|---|
| text | 47 | 0.0019% | 39 | 说明行 20（两个 CJK 字的横/竖画 1/64 相位）、偏好说明 16（单个「声」的横画）、`进入音乐模式` 2（delta=1）、偏好标题 1、`✓` 边界 8（delta=1） |
| icon | 332 | 0.0133% | 61 | Disc3 187（两个 circle + 两段圆弧）、Settings2 74（含两个小 circle）、X 39、Play 32 |
| arc | 114 | 0.0046% | 12 | 主按钮四角 66（各 16–17，max 4）+ 复选框圆周 48（max 12） |
| border / button-fill / dialog-other | **0** | 0 | 0 | 弹窗四边、两条分隔线、按钮粉底、弹窗内容其余全部 |
| backdrop | 3,777 | 0.1511% | 58 | 压暗后的角色主页，继承衣橱屏 4,055 的版本级残差 |

差异强度直方图：

| delta | 像素 | 占比 |
|---|---:|---:|
| 1 | 620 | 14.52% |
| 2–4 | 1,151 | 26.96% |
| 5–16 | 1,966 | 46.04% |
| 17–64 | 533 | 12.48% |
| >64 | 0 | 0 |

**最小可见差异**：delta=1 的 620 px 是 8-bit 舍入；>17 的 533 px 全部落在图标描边/圆角 AA
与压暗底图继承的文字边缘，肉眼不可辨。

**压暗公式单独验证**（不是猜的）：把 `out/wardrobe-regress.png`（本屏所用底图，衣橱屏
容差 0 差异 4,055）按 `round(base × 107/255)` 压暗后，与 `--skia-screen` 实际输出的
**弹窗外区域**逐像素比较：除「导览问号/分隔线」这 155 px（本屏特意不画）外**完全一致**；
参考图侧的压暗与 `round(base×107/255)` 也只在同一处差 155 px。因此压暗层没有引入新残差，
3,777 全部来自底图本身的已验收残差经 42% 亮度衰减。

---

## 6. 验收证据

### 6.1 两通道

| 通道 | 对参考图差异 | PNG SHA-256 |
|---|---:|---|
| `--skia-screen out/music-mode.png` | 4,270（0.1708%） | `134e7e4dc1a3af93bb03f842629d51e64033ee4ee4d7e7c6b56f7a142583a99c` |
| `--screenshot out/music-mode-win.png` | 4,270（0.1708%） | 同上（**字节相同**） |

### 6.2 结构位移（`tools/shift-scan-music.py`）

28 个 ROI（弹窗 7 区：四边/两条分隔线/按钮/复选框；9 个文本区；4 个图标；8 块压暗底图）
在 ±2 设备像素、0.25 步长内扫描，**最优位移全部 (0,0)**，没有可被纯位移解释的差异。
`tools/text-centroid-music.py`：文字质心最大偏移 `(-0.069, -0.008)`（偏好说明），
图标最大偏移 `(-0.103, -0.072)`（Play），均远低于 0.15/0.3 设备像素阈值。

### 6.3 回归

| 屏 | 差异 | 备注 |
|---|---:|---|
| wardrobe | 4,055（0.1622%） | 与已验收数字**相同**（`draw` 行为未变，新增的 `draw_without_tour` 才隐藏问号） |
| `--skia-card` | 912 | 与基座基线相同，未回退 |
| settings-models | 4,711（0.1884%） | 未退化（既有 4,843） |
| settings-runtime | 3,943（0.1577%） | 未退化 |
| chat | 5,529（0.2212%） | 相同 |
| wizard | 2,603（0.1041%） | 相同 |
| creation-canvas | 9,485（0.3794%） | 相同 |
| show-editor | 12,773（0.5109%） | 另一并行屏的在途状态，不属本屏 |

测试：`cargo test --release` **全绿**（本轮运行 120 lib + 2 main = 122 通过；含并行屏测试，
数量会随并行代理增加），其中本屏 6 个测试
（`palette_matches_theme_json` / `text_is_verbatim_from_spec` / `icons_present_and_parse` /
`check_font_is_available` / `draw_smoke_on_raster_canvas` / `screens::music_mode_is_skia_migrated`）。
格式：`cargo fmt --check` 全 crate **0 diff**（本屏 4 个文件亦 0）；并行开发期间若其它屏的
WIP 文件让整 crate fmt 变红，可用 `rustfmt --check --config skip_children=true <本屏文件>` 单独验收。

---

## 7. 动效（C6 音乐邀请 0.24s ease-out）

默认态没有外部音频，所以参考图里没有邀请卡；本屏是静态单帧，绘制的是邀请卡**不存在**的终态。
原版行为（`music-mode.css` / `music-mode.tsx`，ui-spec §1.6 C6）：

- 出现条件：`MusicMode.frame()` 检测到持续外部音频（约 1.8 s 已知歌曲 / 约 5 s 未知音频）→
  `invited && !active && available`；弹窗/向导/角色设置打开或页面为聊天页时不显示；
- 位置/尺寸：`position:fixed; right:24px; bottom:102px; width:min(460px, calc(100vw - 48px)); z-index:45`；
- 卡片：`padding:16px`、`background:var(--panel)`、`border:1px solid var(--line)`、**顶部 2px `--pink`**、
  图标块 min-width 34px、标题 13px/500、副 11px `--muted`、按钮列 gap 4px（28×58，12px）；
- 进入：`animation: music-prompt-enter .24s ease-out`，
  `@keyframes music-prompt-enter{from{opacity:0;transform:translateY(8px)}to{opacity:1;transform:translateY(0)}}`；
  `prefers-reduced-motion:reduce` 时 `animation:none`。

采集时已用 reduced-motion 冻结，所以若将来能采到邀请卡，静态参考图应取动画终帧
（opacity 1 / translateY 0）。本屏未实现/未复刻邀请卡与音乐模式激活态（`preparing/playing/
waiting/stopping/failed`、`music-track`、`音乐模式已开启`、`退出音乐模式`、错误提示等），
见 §9。

---

## 8. 参考命令

```powershell
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
cd apps/desktop-egui
cargo build --release
.\target\release\too-desktop-egui.exe --skia-screen out\music-mode.png --screen music-mode
.\target\release\too-desktop-egui.exe --screenshot out\music-mode-win.png --screen music-mode
.\target\release\pxdiff.exe out\music-mode.png ..\..\docs\pixel-ref\music-mode-dark.png --threshold 0 --out out\music-mode-diff.png
python tools\classify-music-screen.py out\music-mode.png
python tools\shift-scan-music.py out\music-mode.png
python tools\text-centroid-music.py out\music-mode.png
cargo test --release
```

采集参考图（独立实例，端口 9355；先启动实例并用 `tools/set-client-size.ps1` 钉客户区）：

```powershell
node tools/capture-reference-music.mjs
```

证据文件：`out/music-mode.png`（离屏）、`out/music-mode-win.png`（窗口）、
`out/music-mode-diff.png`（热力图）、`out/music-mode-{classify,shift,centroid}.txt`、
`out/music-dom.json`、`out/music-background.png`。

---

## 9. 遗留风险

1. **只复刻默认态**：`idle` + 未启用桌面 + 无打碟视频 + `monitor='starting'`。原版的激活态
   （`preparing/playing/waiting/stopping/failed`、`退出音乐模式`、`{装扮名} · 打碟视频已就绪`、
   曲目行、错误提示+复制诊断）、`monitor='unavailable'` 的诊断提示、`manage` 展开后的绑定区
   （`装扮的打碟视频`、缩略图、`更换视频/添加视频`、`移除绑定`、`选择打碟视频`）都未进入本参考图，
   也没有实现。若要覆盖，需要能产生外部音频与已绑定视频的环境。
2. **无音源数据是如实记录**：本机没有系统音频会话、发行包没有音乐视频（`resources/music` 只有
   `catalog.json`+README），所以 `assignments=[]`、`available=false`。没有虚构歌名/歌手，
   邀请卡（C6）也因此不出现。
3. **单主题/单尺寸**：深色、1600×1000 CSS @125%。浅色主题、其他窗口尺寸/DPI（含 R11 媒体查询
   断点）未复刻；底图复用衣橱屏的固定 1600×1000 布局。
4. **底图残差继承**：3,777 px 属衣橱屏已验收的版本级残差（文字/图标/品牌位图），压暗后缩小；
   本屏没有新增底图差异。若未来衣橱屏升级到 m152 基线，本屏会自动受益。
5. **对勾字体资产**：`music-check800.ttf` 是从 800 实例 woff2 离线解码的单字形 TTF；共享的
   `TooDesktopSans-check800.woff2` 若重生成（或换字体版本），需要重新导出一份。它只在本屏
   本地加载，不改变 `fonts::Weight` 与 `ALL_WEIGHTS` 下标（避免与并发代理争用共享表）。
6. **共享文件并发**：本轮只向 `assets/icons.json` 新增 `Disc3` 一条（未改既有图标），
   `lib.rs`/`screens.rs` 只做最小注册；并行代理若重写这两个文件，合并后需复跑本屏。
7. **参考图不要随手重采**：重采会重新触发 Chromium 的位图缩放缓存/导览问号显隐等状态差；
   本参考图两次截图 SHA 相同、冻结了动效，已固定。

---

## 10. 工作量参考（本屏真实数据）

| 阶段 | 实际 |
|---|---|
| 采集/几何/DOM + 状态判定（独立实例、125%、默认态录制、弹窗） | ≈45 分钟 |
| 绘制层（`music_mode.rs` ≈ 320 行 + 底图复用 + 注册） | ≈1 小时 |
| 归零迭代（压暗 8-bit、letter-spacing 0.65、复选框圆盘、✓ 字体、禁用层 alpha、弹窗边框吸附） | ≈1.5 小时（其中 ✓ 字体/复选框圆盘占一半） |
| 回归/工具/报告 | ≈1 小时 |
| **合计** | **≈0.5 个工作日**（有五个先例后的正常速度；本屏新坑主要在抠「表格控件/顶层弹窗」的 Chromium 合成细节） |
