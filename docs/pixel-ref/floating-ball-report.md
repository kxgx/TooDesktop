# 桌面悬浮球 · Skia GPU 像素级复刻报告

> 屏幕 id：`floating-ball`；实现：`apps/desktop-egui/src/floating_ball.rs`（643 行，Skia GPU 画笔）；
> 参考图：`docs/pixel-ref/floating-ball-dark.png`（2000×1250 设备像素 @125%）；
> 采集：`tools/capture-reference-floating-ball.mjs`（原版 Electron 独立窗口实拍）+
> `tools/compose-floating-ball-reference.py`（按原版默认位置合成到桌面底色）；
> 验收工具：`tools/classify-fb.py`、`tools/shift-scan-floating-ball.py`、`pxdiff`。
>
> **结论：容差 0 差异 2,095 / 2,500,000 = 0.0838%（单屏基线 0.52%）PASS**，
> 双通道（`--skia-screen` 离屏 / `--screenshot` 窗口）差异数相同且 PNG SHA-256 相同；
> 文字主路径（标题/tab/欢迎标题+副文/状态行/底栏）逐像素 0（placeholder 仅 12 px、max 5）；
> 面板边框、tab 底、底部工具条、输入框背景等几何/实心块 0；所有元素亚像素位移扫描最优 (0,0)。

---

## 1. 屏幕与状态（采集到的「默认态」）

原版悬浮球是**独立透明分层窗口**，不在主窗口 DOM 内：

| 窗口 | 尺寸 | 内容 |
|---|---|---|
| 球窗口 | 400×548 CSS（预留「球 + 面板」并集，其余透明） | `.interaction-orb` 56×56，位于窗口内 (344,492) |
| 面板窗口 | 400×480 CSS | `.companion-popover`：tab 栏 + 聊天 + 合成器 + 底部工具 |

`interaction-geometry.ts` 的默认位置（1600×1000 工作区）：球右下 24px → (1520,920)；
面板右对齐到球右缘、上方间距 12px → (1176,428)。即球窗口并集右下角与面板右缘对齐。

**默认态**（参考图状态，逐项可复验）：

- 面板展开、tab = `聊聊`（`aria-pressed=true`），聊天空历史（`清空历史` disabled）；
- 欢迎空态：`今天，想聊些什么？` + `也可以让我帮你打开游戏、换个桌面。`；
- 合成器：状态行 `可以打字，也可以和我说话`、placeholder `和图零零说点什么…`、
  发送钮 disabled（opacity .38）、`语音对话` disabled（opacity .38）、
  `语音需在设置安装`（面板窗口 `panelOnly=true`，`useCompanion(enabled=false)`，
  即使已安装语音该窗口也拿不到 companion state，这是原版行为）；
- 球：`data-mode=idle`，无 hover/active（核心 scale 1），状态环 opacity 0；
  仅显示轨道环 + 蓝色品牌弧；
- 主题深色；`interaction-arrive` 160ms 动画已结束（等 >1s 再截），无焦点环。

**未纳入静态屏的状态**（报告留档，避免换机器误判）：`互动`/`待机` tab（依赖当前装扮与
事件池）、音乐邀请/播放态环旋转（14s linear）、说话态状态环（voice-level 缩放）、
错误浮层、hover/active 核心 scale、拖动中位置、浅色主题。

---

## 2. 采集方式与限制（本屏最重要的环境事实）

1. 正常实例里，`InteractionLauncher` 的球/面板窗口由**桌面宿主子进程**
   （`desktop-host-client.ts`）持有，没有调试端口；且桌面装扮 `apply` 需要 Lively 壁纸
   引擎（本机未安装）。→ 用 `--desktop-check` + `TOO_WARDROBE_CHECK_SCOPE=interaction`
   启动：壁纸后端被打桩、窗口留主进程（CDP 可见）。
2. 本机**没有 Explorer 桌面子窗口**：原生 `SetParent` 返回 5，
   `runInteractionCheck` 的 `SHELLDLL_DefView` 断言必然失败并 `launcher.dispose()` +
   `app.exit(1)`，窗口会被销毁。→ 在主进程 Node inspector 给 `out/main/index.js` 的
   `runInteractionCheck` 入口下一行断点，`evaluateOnCallFrame` 暂存 `launcher2/core2`，
   把 `launcher.dispose/report`、`core.desktop.stop`、`app.exit/quit` 打桩后 resume；
   检查失败后实例仍存活，再用暂存的 launcher `action({type:'panel',open:true,tab:'chat'})`
   打开面板，在 inspector 里把两个窗口 `setBounds` 到真实尺寸并 `showInactive`。
3. 独立数据目录先导入一张 `resources/samples` 样例图（ASCII 复制到
   `out/floating-ball-media/sample-0.png`，原文件名是乱码字节），
   `desktop.library.add` 到 `shirt-v1`，否则 `desktop.outfit.apply` 返回 `empty_outfit`；
   预置 `tuling/settings.json` 的 `setupDone:true` 跳过首启向导（`prepare-floating-ball-outfit.mjs`）。
4. **参考图有一块合成底色**：透明窗口没有「屏」的背景。参考图 =
   面板窗口实拍 500×600（设备像素）+ 球窗口内 70×70 球域实拍，按上节默认位置合成到
   `--shell #141416` 纯色桌面（面板 (1470,535)、球 (1900,1150)）。
   桌面壁纸不可复刻，故不采用 `desktopCapturer` 的真实壁纸；这一点在验收时必须知道。
   原始两窗 PNG 留证：`apps/desktop-egui/out/floating-ball-orb.png`（500×685 RGBA）、
   `out/floating-ball-panel.png`（500×600 RGB）。
5. 参考应用需要的原生 helper（`TooDesktop/native/desktop-runtime/target/<triple>/release/
   too-desktop-runtime.exe`）在本机原本缺失；采集前从 `TooDesktop-Rust/native/desktop-runtime`
   的同源构建产物复制了 `too-desktop-runtime.exe` + `libunwind.dll` 到该 target 目录
   （只影响参考实例的原生管道；`SetParent` 仍返回 5，故仍按上面的断点方案采集）。
   参考应用源码/渲染产物未做任何修改。
6. 采集脚本两次运行的颜色/几何一致（同一数据目录、同一字体、无动画）；参考图固定后不重采。

---

## 3. 实现要点

- 画布 2000×1250（1600×1000 CSS @125%）：先 `clear(--shell)`，再画面板（含 1 物理像素
  边框与底部工具条叠加的 2px 边）与球。球在 `--canvas` 圆底上画轨道环、品牌弧、
  44×44 人物图；人物图按 `.orb-core` 的 24px 圆裁切（`icon-256.png` 是圆角方形）。
- 面板：tab 栏 44px（pressed 底 42×28 r=8）、清空历史、欢迎空态（MessageCircle 25 /
  15px 500 / 11px）、合成器（状态行 10px、textarea 334.4×51.6 r=8、发送钮 32×32 r=8、
  mic 14/语音对话 11px/音量 12/提示 9px）、底部工具条 49.6px。
- 所有**背景/边框盒**按 Chromium 语义吸附整设备像素（tab 底、textarea、发送钮；
  textarea 底边 1019.5→1020、发送钮 979.5→980），**文字 x 不吸附**（沿用坑 8）。
- 禁用按钮的 `opacity`：按坑 37 的预乘 8 位两步合成压平成不透明等效色
  （`blend`：`round(fg·a/255)+round(bg·(255−a)/255)`）；层内文字用**灰度 AA**
  （`Font::get_path` + 路径解析填充），没有继承全局 LCD 亚像素（见 §5 残差）。
- 品牌弧：`stroke-dasharray:18 160; dashoffset:54`、r=25.5 → 路径长度 124..142
  → 278.615°..319.062°，`PathBuilder::arc_to` + round cap；颜色按「叠在轨道环上」
  实测 (109,151,179)（`#7ecef4 @ .65` over 轨道色），而不是按画布底色算。
- 人物图：原图 256 直画到 44×44 CSS（设备矩形 1907.5..1962.5，半像素位置），
  采样 `Linear + MipmapMode::Nearest`（实测最接近 Chromium）。
- 注册：`screens.rs` 的 `ScreenDef` 挂 `skia/reference` + 迁移守卫白名单 + 新测试；
  `lib.rs` 一行 `pub mod floating_ball;`。其余文件未动。

---

## 4. 验收数值（容差 0）

| 通道 | 差异像素 | 占比 | 最大通道差 | 包围盒 |
|---|---:|---:|---:|---|
| `--skia-screen`（离屏） | **2,095 / 2,500,000** | **0.0838%** | 81 | (1486,607)-(1969,1219) |
| `--screenshot`（窗口） | **2,095 / 2,500,000** | **0.0838%** | 81 | 同上 |

- 两通道互比：**0 差异 / 2,500,000，最大通道差 0**；两个 PNG 的 SHA-256 完全相同：
  `d2967cf7089839b064ea10a38cdc53f678006aa2bdf7926b20662040e29376f7`
  （无圆裁剪的合成层舍入问题；球/面板都画在不透明底色上）。
- 单屏基线 0.52% → PASS；**球 + 面板 widget 区域**（500×685 设备像素）内差异
  2,095 / 342,500 = **0.6117%**（如实给出：整个 2000×1250 屏的大部分是纯色桌面，
  0.0838% 是整屏口径；widget 内仍以 AA/图像重采样为主，无整块/位移）。
- 差异强度：delta=1 **701**（33.5%）、2–4 **335**、5–16 **594**、17–64 **462**、
  >64 **3**（max 81，仅为人物图/欢迎图标的描边边缘）。

### 分类（互不重叠区域；`tools/classify-fb.py`）

| 类别 | 差异 | 主要来源 |
|---|---:|---|
| 面板边框 / tab 底 / 底部工具条 / 分隔线 | **0** | 几何+颜色完全对齐 |
| 文字（主路径） | **0** | 标题、聊聊/互动/待机/×、欢迎标题+副文、状态行、隐藏悬浮球 |
| 文字（禁用 opacity 层） | **832** | 清空历史 386 + 语音对话 446（灰度 A8 字形差异，见 §5） |
| 文字（其它） | 75 | `打开 TooDesktop` 55（Latin 前进量相位）+ 语音提示 8 + 欢迎副文 2 |
| 图标（lucide） | 253 | 欢迎 111 / mic 89 / volume 53（m152↔m153 描边 AA） |
| 发送钮（含图标） | 164 | 圆角/图标 AA（按钮底与位置已 0） |
| 输入框 | 52 | 边框 max1：28；内部 12；placeholder 12（max5） |
| 球 | **717** | 人物图 224 + core 圆裁剪 165 + 轨道/品牌弧 244 + 球圆边 84 |
| 未归类 | 24 | 零星 1 级 |
| **合计** | **2,095** | |

### 结构位移

`python tools/shift-scan-floating-ball.py out/floating-ball.png`：19 个元素区域
（tab 栏/tab 底/标题/tab 文字/清空历史/欢迎图标+标题+副文/合成器线/状态行/输入框/
placeholder/发送钮/麦克风+语音/音量+提示/工具条/打开/隐藏/球）**全部最优位移 (0,0)**；
base=best（即位移无法再减少任何区域）。

文字质心 dx/dy（设备像素，`text-centroid` 同法）：标题 0/0、tab 0/0、欢迎 0/0、
副文 −0.01/0、状态行 0/0、placeholder +0.01/0、提示 +0.02/0、打开 +0.03/0、
隐藏 0/0；禁用文字：清空历史 **+0.37/−0.11**、语音对话 **+0.09/−0.00**。
后两者是灰度字形「墨量更肥」导致的质心偏移（不是原点误差；平移到 −0.3 像素只会
把整段推进另一个相位桶，实测位移扫描证明 (0,0) 最优），记为版本级残差。

---

## 5. 残差构成与结论

- **文字主路径 0**：所有不透明文字（正文 12px、标题 15px/500、10px/11px/9px、tab、
  wordmark `图零零` 600）逐像素 0；placeholder 12 px（max 5）是 UA 默认色 #757575 的 AA。
- **禁用文字 832 px**：Chromium 对 `opacity<1` 层关闭 LCD，A8 字形比 Skia 的 glyph mask /
  路径填充更「肥」（参考墨量 +18%，峰值覆盖率 0.92 vs 1.0）。尝试过：
  glyph mask+灰度（834）、解析路径填充（832，当前）、subpixel 关（834）、
  Medium 字重（849）、0.1px 描边（853）——均无法归零；按验收语义属于
  **透明度层灰度字形光栅化残差**，不是位移/几何错误。
- **球 717 px**：人物图 256→55 的采样（Linear+Nearest 最优，替代方案 1023–1204）；
  球 core 圆裁剪与球圆边（m152/m153 覆盖率差，max 38 / 2）；轨道环+品牌弧的圆头弧
  AA（颜色/角度/端点已对齐到 1–3 级）。无状态环/旋转态（默认 idle）。
- **图标 253 px**：lucide 1.65px 描边的解析覆盖率差（与其它屏同类版本级 AA）。
- **`打开 TooDesktop` 55 px**：Latin 子串前进量的 1/64 相位差（与坑 15 同源）。

均无整块差异、无位移、无缺失元素；热力图 `out/floating-ball-diff.png` 只在上述
文字边缘/图标/球内出现细线。

---

## 6. 测试、格式与回归

- `cargo test --release`：**98 passed / 0 failed**（本屏 5 个测试全绿；
  `screens::` 注册/参考图检查 13 个全绿，含新增 `floating_ball_is_skia_migrated`）。
- `rustfmt --edition 2021 --check src/floating_ball.rs src/screens.rs src/lib.rs`：**0 diff**。
- `--skia-card`：**912 / 174,666**（与 `docs/pixel-baseline.md` 基线一致，未退化；
  该命令要求全 0，故按既有基线会以 exit 1 结束，912 即 m152/m153 版本级基线）。
- 既有屏幕（当前工作区，`--skia-screen`，容差 0，均 PASS）：
  settings-models 4,711、chat 5,529、settings-runtime 3,943、wardrobe 4,055、
  wizard 2,603、creation-canvas 9,485、show-editor 12,773、music-mode 4,270。
  本屏只新增模块与注册行，未改这些屏幕的绘制代码。
- 工具：`tools/classify-fb.py`、`tools/shift-scan-floating-ball.py`、
  `tools/capture-reference-floating-ball.mjs`、`tools/compose-floating-ball-reference.py`、
  `tools/prepare-floating-ball-outfit.mjs`、`tools/probe-floating-ball.mjs`。

---

## 7. 遗留风险

1. **参考图底色是合成的**：原版悬浮球在用户壁纸上，没有「屏幕背景」；本屏验收口径 =
   `--shell` 纯色桌面。换真实壁纸时球圆边/卡片外区域会不同（屏内容本身不依赖底色）。
2. **状态相关文案**：`语音需在设置安装` 来自面板窗口 `panelOnly` 拿不到 companion state
   （原版行为）；若原版以后修复该数据流，这段文案会变。`清空历史` disabled 依赖空历史。
3. **AA 残差**（0.0838% 内）：禁用文字 832、球图像 717、图标 253、Latin 55 属
   m152/m153 与 Chromium A8 字形光栅化差异；换 Skia m152 后可复验是否归零。
4. **采集可重复性**：依赖原版 `out/main/index.js` 的断点行号（8151 0-based）与本机
   native helper（`SetParent` 失败是预期）；原版重建后行号可能变化，脚本需重定位。
   不重采参考图（参考图已固定）。
5. **并发**：`screens.rs`/`lib.rs`/`fonts.rs` 被多个屏幕同时修改；本屏注册已按最小 diff
   合入，若后续合并冲突，保留三处：`ScreenDef` skia/reference、守卫白名单、
   `floating_ball_is_skia_migrated` 测试。
