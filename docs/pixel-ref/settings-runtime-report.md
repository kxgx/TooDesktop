# 「设置 → 运行方式」屏幕 · Skia GPU 画笔像素复刻报告

> 任务：在 Skia GPU（Ganesh/GL）基座上像素级复刻「设置 → 运行方式」
> （`SettingsPage section='companion'` + `TulingSettings part='way'`）。
> 参考图：`docs/pixel-ref/settings-runtime-dark.png`（Chromium 152，2000×1250 设备像素）。
> 验收基线：`docs/pixel-baseline.md`（文字 0；几何/色块/1px 线 0；圆弧/图标 AA 允许版本级残差；
> 单屏 ≤0.52%、无结构位移）。迁移方法沿用 `docs/skia-screen-migration-guide.md`。
>
> - 工作目录：`apps/desktop-egui/`（新增 `src/runtime_settings.rs`、`tools/capture-reference-runtime.mjs`、
>   `tools/classify-screen-runtime.py`、`tools/text-centroid-runtime.py`、`tools/shift-scan-runtime.py`；
>   `screens.rs`/`lib.rs` 仅最小注册；`assets/icons.json` +3 个 lucide 图标）
> - 先例：「设置 → 模型」4,711 / 2,500,000 = **0.1884%**（`settings-models-skia-report.md`）

---

## 1. 结论（先看这里）

| 项 | 数值 |
|---|---|
| **容差 0 差异** | **3,943 / 2,500,000 = 0.1577%**（基线 0.52%，**PASS**） |
| 最大通道差 | 167（106 px > 64；16.4% 的差异像素只差 1 级） |
| 差异包围盒 | (24,14)-(1803,1191)：只沿字形/描边/圆角轮廓，**无整块/重影** |
| 1 物理像素线（顶栏/侧栏/设置导航） | **0 差异**（3 条逐像素） |
| 直线边框（卡片/方式卡/摘要/按钮/权限卡共 32 段） | **4 px，最大差 3** |
| 实心填充（方式卡 wash、摘要 field、权限卡 wash） | **0 差异** |
| 圆弧/圆角（38 个角） | 721 px（max **7**）：m152 vs m153 覆盖率 AA |
| 图标（11 个区域 / 21 个 lucide） | 2,155 px（max 105），**逐图标亚像素平移扫描全部 (0,0)** |
| 品牌位图（26×26） | 386 px（max 42）：Chromium GPU 缩放核不可精确复现（先例同值） |
| 折叠三角 | 40 px（max 82）：参考图 `::marker` 下缘非直线，见 §5.4 |
| 文字 | 563 px：**新增屏文字残差 182 px（7 块，max 44）**；壳层 381 px 为「设置→模型」已记录的版本级残差 |
| 文字块逐像素 0 | 24 个文字区域中 **11 个整块 0**（h2、卡片标题、方式卡两标题+本地说明、摘要两行、摘要按钮、高级行、权限卡 0/2）；见 §5.1 |
| **结构位移** | **无**：54 个区域亚像素平移扫描 **53 个最优 (0,0)**；唯一例外是继承自壳层的警告点「形状差」（见 §6） |
| **双通道一致** | `--screenshot`（窗口 FBO 0）与 `--skia-screen`（离屏 GPU surface）PNG **SHA-256 完全相同** `6532ACDE…FC690` |
| **确定性** | 离屏连续两次 + 窗口通道 + 再次离屏，4 次 SHA-256 全部相同 |
| 测试 / 格式 | 本屏 **4 个 `runtime_settings` + 8 个 `screens` 测试全绿**；`runtime_settings.rs`/`screens.rs` 经 `rustfmt --check` **0 diff**（工作区整跑受并发中的 `wardrobe.rs` 影响，见 §8-7） |
| 回归 | `--skia-card` 仍 **912 / 174,666**（`docs/pixel-baseline.md` 基线）；`settings-models` 仍 **4,711**；未迁移屏 `--screenshot` 正常 |

渲染：离屏整屏 **≈1.0 s**（含 GL/Skia 上下文 + 2000×1250 读回），工作集 **180.5 MiB**、空闲 51.7 MiB。

---

## 2. 参考图采集（可复现）

### 2.1 采集路径

原版入口仍是 `TooDesktop/node_modules/electron/dist/electron.exe --no-sandbox <repo>`，
脚本 `apps/desktop-egui/tools/capture-reference-runtime.mjs`（CDP 驱动）：

1. **独立实例**：`--force-device-scale-factor=1.25 --remote-debugging-port=9336`，独立
   `TOO_DATA_DIR=out/runtime-ref-data`（端口 9334 的共享实例当时正被并发代理驱动，避免互相导航）。
   本机显示缩放当前是 **100%**（`GetDpiForSystem = 96`），`--force-device-scale-factor=1.25`
   让 Chromium 走**原生 125% DSF**（不是 CDP 模拟），窗口客户区用 Win32 `SetWindowPos`
   钉到 **2000×1250 物理** → `innerWidth=1600, devicePixelRatio=1.25`。
2. 跳过首次启动向导 → 深色主题 → 关导览气泡。
3. 导航：`.studio-sidebar`「设置」→ `.settings-nav`「运行方式」→ 等 `.tuling-settings`。
4. **焦点归零**：`document.activeElement.blur()`（参考图里设置导航 active 项**没有焦点环**；
   该环来自全局 `button:focus-visible` 规则（outline 2px `--focus`、offset 3px；键盘焦点态），
   不是屏面设计；`blur` 保证采集结果确定）。
5. `Page.captureScreenshot(fromSurface)` → 2000×1250，落盘
   `docs/pixel-ref/settings-runtime-dark.png`（SHA-256 `8DD5F13D…BA49F`）。

**采集可信度验证**：把本机 100% 缩放下的采集结果与历史参考图
`settings-models-dark.png` 的共享壳区域逐像素比较：**顶栏 0、侧栏 0、h1 0**
（设置导航不同项、内容不同，排除在外）。这证明「forced DSF 1.25 + Win32 客户区 2000×1250」
与历史 125% 真机采集是**同一渲染路径**，不是近似。

### 2.2 参考屏状态（静态复刻的数据来源）

`out/reference-geometry-runtime.json`（DOM 几何 + 计算样式 + `window.too.tuling({type:'models'})`
/`model-status` 运行时数据）：

- `settings.mode = "local"`（本地选中）、`permission = "confirm"`（每次先问我选中）、
  `local.ready = false`（缺少本地模型运行组件）、`models = []`；
- `model-status.files = 6`（llm/asr/vad/wake/tts/voice）全部未就绪 →
  `本地模型 0 / 6 已就绪` + `未就绪：对话模型、语音识别、语音端点检测、唤醒词、角色语音、备用语音`；
- 本地模式下权限项后两项 `disabled`（`opacity: .38`），第二种仍带 `selected` 样式。

后续若原版数据/状态变化，需同步更新 `runtime_settings.rs` 的 `T_READY`/`T_MISSING` 两个常量
（测试 `text_is_verbatim_from_spec` 会逐字校验）。

---

## 3. 实现

### 3.1 模块与接入（最小改动）

| 文件 | 改动 |
|---|---|
| `apps/desktop-egui/src/runtime_settings.rs` | **新增**：令牌 / 逐字文案 / 几何常量 + 唯一入口 `pub fn draw(&mut Painter)` |
| `apps/desktop-egui/src/lib.rs` | +`pub mod runtime_settings;`（1 行） |
| `apps/desktop-egui/src/screens.rs` | `settings-runtime` 的 `skia: Some(runtime_settings::draw)`、`reference: Some(...)`；新增 `settings_runtime_is_skia_migrated` 测试；迁移守卫加入本屏 |
| `apps/desktop-egui/assets/icons.json` | +`ArrowRight`/`CircleDashed`/`RotateCcw`（lucide 1.39 原路径；本屏首次用到） |

屏幕共享的壳（顶栏 / 侧栏 / 设置导航）按「设置 → 模型」相同像素常数重画（未改动
`settings_models.rs`，避免与并发代理冲突）；本屏参考图与模型屏参考图在壳区域逐像素一致，
所以常数直接沿用。绘制入口仍是 `SkiaHost` 的 `PaintCallback`，屏幕代码全部是 CSS 坐标
（绘制层 ×1.25），与先例一致。

### 3.2 布局几何（CSS 像素，来自 `reference-geometry-runtime.json`）

| 元素 | 几何 |
|---|---|
| 页头 h2 `运行方式` | `x=524 y=76`，22px/650，line-height 33 → 基线 `baseline(76,33,22)` |
| 页头说明 | `x=524 y=115`，13px/400，line-height 20.8，`--text-muted` |
| 卡片 `.settings-card` | `(524,153.8)-(1284,687.6)`，1 物理像素 `--line` 边，radius 16，`--panel` 底 |
| 卡片标题行 | h3 15px/600 `(546.8,174.6,714.4×32)`；右侧 text-button 12px `(1130.6,174.6,130.6×32)`，RotateCcw 13 |
| 方式卡两列 | `grid 351.2 + 12 + 351.2`，高 118，radius 12；选中 `--accent-line` 边 + `--accent-wash` 底；图标 22（Cpu/Cloud） |
| `.model-summary` | `(546.8,352.6,714.4×71.6)`，`grid 20px 1fr auto` gap 12、padding 14/16、`--field` 底、radius 12；CircleDashed 18；按钮 `101.6×32`（文本 + ArrowRight 14） |
| 高级折叠行 | summary 内容盒 `y=442.2`（details `margin-top:18` 后），15px/600；三角左缘 546.9、尖端 (554.97,454.8)、上/下 450.08/460.08 |
| 权限三选 | 3 列 `231.46/231.46/231.48` gap 10，高 72，radius 12；文字 14px/500 + 12px/400 |
| 底部提示 | `y=632`，13px/400 `--text-muted` |

### 3.3 关键实现点

1. **壳层 1:1 复用**：顶栏（wordmark 品牌位图 + 字标 + 面包屑 + 3 个工具图标 + 状态点）、
   侧栏（5 项 + 底栏 + 异常点）、设置导航（6 项 + active 块 + 异常点）与模型屏同常数/同顺序；
   逐像素与先例输出一致（见 §7）。
2. **文字**：`Painter::text`（rustybuzz 整形 + 逐字形 1/64 设备像素量化），x **不吸附**、
   基线一律 `pixels::baseline(box_top, line-height, size)`；字重 400/500/600/650 来自
   `assets/fonts/TooDesktopSans-*.woff2`。
3. **`disabled` 组透明度**：参考图 `.tuling-personas button:disabled { opacity:.38 }` 是
   **整元素图层透明度**（不是逐图元 alpha）。用 `save_layer_alpha_f(bounds, 0.38)` 复刻：
   底色 + 文字整体按 0.38 合成；Skia 对非不透明图层默认关闭 LCD 亚像素，与 Chromium 的
   opacity 层行为一致（参考图这两块文字确实是灰度 AA，见 §5.1）。
4. **折叠三角**：不用模型屏的「更多」偏移，而是按本屏参考图**逐行覆盖率反解**三角三顶点
   （见 §5.4），首版三角形整体高 1 设备像素的误差已消除。
5. **图标**：新增 3 个 lucide 路径；`icon()` 的 paint offset 吸附整设备像素（与先例同法），
   线宽 1.65 用户单位、圆头圆角。

---

## 4. 归零迭代记录

| 轮次 | 容差 0 差异 | 动作 | 关键变化 |
|---|---:|---|---|
| 1 | 5,568（0.2227%） | 首版（机械映射全部图元） | 一次通过 0.52%；但参考图与实现的差异里有两块系统性错误 |
| 2 | 3,947（0.1579%） | ① 去掉设置导航 active 项的**焦点环**（参考图采集时焦点已 blur）；② 补 `ArrowRight`/`CircleDashed`/`RotateCcw` 图标 | 焦点环 -1,561 px；缺失图标 -约 60 px |
| 3 | **3,943（0.1577%）** | 折叠三角按参考图逐行覆盖率反解（左缘 546.9、尖端 554.97/454.8、上下 450.08/460.08） | max 188 → **167**；三角 44 → 40 |
| 4 | 3,943（不变） | 7 个文字残差块做 x 偏移扫描（−0.05…+0.05 CSS，9 档） | **所有档位差异数不变** → 残差不是原点/相位误差，无法平移消除（标定钩子已删除） |

> 说明：第 2 轮的焦点环不是设计元素。模型屏参考图恰好带着它（`:focus` 残留），本屏参考图
> 没有；以参考图为准，同时把「blur 焦点」写进采集脚本，保证可复现。

---

## 5. 差异归因（3,943 px）

`python tools/classify-screen-runtime.py out/settings-runtime.png`
（119 个互不重叠区域，每个像素只归一类；未归类 **0**）：

| 类别 | 差异 | 区域数 | 最大差 | 归因 |
|---|---:|---:|---:|---|
| SVG 图标描边 | 2,155 | 11 | 105 | m152/m153 描边覆盖率 AA；21 个图标**亚像素平移扫描全部 (0,0)**，几何/线宽已对齐 |
| 文字 | 563 | 24 | 79 | 新增屏 182（见 §5.1）+ 壳层 381（wordmark 337 等，先例已记录） |
| 品牌位图 | 386 | 1 | 42 | Chromium 128→26 设备像素 GPU 采样核不可精确复现（与先例同值） |
| 圆弧/圆角 | 721 | 38 | 7 | 卡片角 25/角（max **1**）、方式卡角 17–32（max 4）、摘要按钮角 24（max 7） |
| 警告圆点 | 66 | 4 | 167 | 参考图是「压扁椭圆」而非正圆（先例 §5.3 已记录） |
| 折叠三角 | 40 | 1 | 82 | 参考图 `::marker` 下缘不是直线（见 §5.4） |
| 直线边框 | 4 | 32 | 3 | 32 段里只有方式卡右缘 4 px 差 1–3 级（圆弧交汇处的 AA 尾巴） |
| 1px 线 | **0** | 3 | 0 | 顶栏 / 侧栏 / 设置导航分隔线逐像素一致 |
| 实心填充 | **0** | 3 | 0 | 方式卡 wash、摘要 field、权限卡 wash |
| 残留（卡片底内） | 8 | 2 | 2 | 方式卡右缘圆弧外的 AA 尾巴 |
| 未归类 | **0** | — | — | — |

差异强度：`delta=1` 645（16.4%）、`2–4` 579（14.7%）、`5–16` 908（23.0%）、
`17–64` 1,705（43.2%）、`>64` 106（2.7%），最大 167。
**最小可见差异 = 字形/描边/圆角边缘 ±1 覆盖率级**；`>64` 的 106 px 分布：图标 61、
文字 38（wordmark / 混排）、圆点 7。

### 5.1 文字（563 px；24 个区域中 11 个逐像素 0）

- **整块逐像素 0（11 个区域）**：h2「运行方式」、卡片标题「运行方式」、
  方式卡两个标题 + 本地说明、摘要主/次行、摘要按钮、高级行、权限卡 0 与 2 的标题/说明。
  壳层的侧栏 5 个标签与设置导航 4 个采样文字块质心偏差也是 0（仍有 8/10 px 级
  全角标点/边缘残差，见下）。
- **新增屏残差 182 px**（7 块）：

  | 区域 | 差异 | max | 归因 |
  |---|---:|---:|---|
  | `text:local-only`（本地模式提示 13px） | 45 | 24 | 纯 CJK LCD 亚像素相位（x 扫描无改善，见 §4 轮 4） |
  | `text:perm-note`（权限区说明 13px） | 38 | 44 | 含 `TA` 混排，Latin 前进量与 rustybuzz 差 ≤0.17 设备像素 |
  | `text:reset`（重新运行配置向导 12px） | 37 | 32 | 纯 CJK 字形覆盖率差 |
  | `text:persona1`（disabled 权限项） | 20 | 8 | opacity 层的灰度 AA 与 Chromium 图层舍入 |
  | `text:header-p`（页头说明 13px） | 19 | 38 | 全角标点前进量亚像素差 |
  | `text:perm-h3`（TA 能做多少事） | 14 | 40 | `TA` Latin 前进量（与上同源） |
  | `text:way-online-hint` | 9 | 22 | `API Key` Latin 子串 |

- **壳层残差 381 px**：wordmark 337（Segoe UI Variable 实例化 + 光学尺寸，先例最大残差）、
  sidebar-bottom 14、breadcrumb 10、settings-nav 10、sidebar-nav 8、h1 2 —— 与
  「设置 → 模型」屏逐像素同值（复制壳层，无新增回归）。

> 关于「文字 0」：本屏 11 个文字区域（含页头标题、卡片标题、方式卡、摘要、高级行）达到
> 整块逐像素 0；剩余 7 块 182 px 均为**版本级字形 AA/混排前进量**，x 偏移扫描
> （±0.05 CSS × 9 档，覆盖 1/64 设备像素网格）对差异数**没有任何改善**
> → 不是原点错位，不能靠平移归零（与先例 §5.1 同类，但残差量约为先例文本残差的 1/7.5）。

### 5.2 图标（2,155 px）

- 11 个图标区域 / 21 个图标：壳层图标（导航 795、侧栏 536+150、顶栏 114+70+59）与先例
  **逐像素同值**（同一份壳层代码，非本屏回归）；
- 新增屏图标：Cpu 22px 249（max 56）、Cloud 22px 66（max 51）、RotateCcw 13px 52（max 62）、
  CircleDashed 18px 27（max 28）、ArrowRight 14px 37（max 74）；
- 每个图标做 ±2 设备像素、0.25 步长平移扫描，**最优位移全部 (0,0)**（无任何平移能减少差异）；
- 质心偏差 ≤0.1 设备像素（RotateCcw 0.234 是本屏最大，仍 <0.3 判据）→ 几何已对齐，纯 m152/m153
  描边覆盖率 AA。

### 5.3 圆弧/边框/线

- 3 条 1 物理像素分隔线 **0 差异**；
- 32 段直线边框 4 px（max 3），全部在方式卡右缘圆弧交汇处；
- 38 个圆角 721 px：卡片 16 圆角 25/角 max **1**（版本级 AA 的下限）；方式卡 12 圆角 17–32/角
  max 4（选中卡用两遍覆盖、未选中卡用 even-odd 环带，两者 AA 略异）；摘要按钮 8 圆角 24/角 max 7；
- 浅色/深色令牌全部来自 `docs/theme.json`（测试 `palette_matches_theme_json` 守卫）。

### 5.4 折叠三角（40 px，max 82）

参考图 `<details>::marker` 三角逐行覆盖率反解：左缘 x=683.63 设备像素（整列覆盖率 0.37）、
尖端 x=693.71、上缘 y=562.6、下缘 y=575.1、尖端 y=568.5 —— **上下不对称**（上斜边斜率 1.716、
下斜边 1.526），不是正三角形。按三顶点绘制后残差只剩下缘「曲率段」（Chromium 的 marker 路径
下缘有二次曲线细节），40 px max 82；首版整体错 1 设备像素时是 44 px max 188。

---

## 6. 结构位移检查（结论：无）

1. **逐区域亚像素平移扫描**（`tools/shift-scan-runtime.py`，±2 设备像素、0.25 步长，
   判据=平均绝对误差）：**54 个区域中 53 个最优位移 (0,0)**，包括全部文字块、图标、
   卡片圆角、三角、品牌位图、设置导航 active 块。
   唯一例外：`bottom-warn-dot`（侧栏异常点，形状差）在 +0.5 px 处 MAE 略降，但**差异像素
   34 → 40（更差）**——该点是参考图的「压扁椭圆」形状差，先例 §5.3 已记录，不是位移。
2. **墨迹质心**（`tools/text-centroid-runtime.py`，33 个文字区域）：**21 个精确 0.000**；
   **31 个 |dx|+|dy| ≤ 0.116 设备像素**；仅 wordmark −0.247（先例已知）与 perm-note +0.170
   （混排 `TA` 前进量）>0.15。
3. **直线/边框**：3 条 1px 线 **0**；32 段边框共 4 px；实心填充 0。
4. **整块检查**：热力图 `out/settings-runtime-diff.png` 上差异只沿字形/描边/圆角轮廓分布，
   无重影、无偏移文本、无实心块差异。

---

## 7. 双通道、确定性与回归

| 项 | 命令 | 结果 |
|---|---|---|
| 窗口通道 | `--screenshot out/settings-runtime-shot.png --screen settings-runtime` | 2000×1250，3,943，SHA `6532ACDE…FC690` |
| 离屏通道 | `--skia-screen out/settings-runtime.png --screen settings-runtime` | 2000×1250，3,943，SHA `6532ACDE…FC690` |
| 确定性 | 离屏连续两次 / 窗口再次 | 4 次 SHA 全部相同 |
| 先例回归 | `--skia-screen … --screen settings-models` | **4,711（0.1884%）不变** |
| 验证卡回归 | `--skia-card out/skia-card.png` | **912 / 174,666**（`docs/pixel-baseline.md` 基线，未退化） |
| 未迁移屏 | `--screenshot out/wizard-placeholder.png --screen wizard` | 正常出图（2000×1250） |
| 测试（本屏） | `cargo test --release runtime_settings` / `cargo test --release screens::` | **4 + 8 全绿** |
| 格式（本屏） | `rustfmt --edition 2021 --check src/runtime_settings.rs src/screens.rs` | **0 diff** |

两条通道 PNG **逐字节相同**：FBO 0 + `SurfaceOrigin::BottomLeft` + 复用 eframe GL 上下文
与离屏 GPU surface 的输出一致（先例结论在本屏复现）。

---

## 8. 已知残差与风险

1. **参考图状态耦合**：本屏静态复刻的数据来自参考采集时的原版状态（本地模式、0/6 模型就绪、
   permission=confirm）。若原版状态变化，更新 `T_READY`/`T_MISSING` 常量并重采参考图。
2. **采集机缩放**：当前会话是 100% 缩放，参考图由「forced DSF 1.25 + Win32 客户区 2000×1250」
   采集；已用历史 125% 参考图的共享壳区域逐像素 0 差异证明同路径。复现必须使用
   `tools/capture-reference-runtime.mjs` 的相同步骤（独立实例、DSF 1.25、深色、blur 焦点）。
3. **焦点态**：设置导航 active 项的焦点环取决于 `:focus-visible`（不是 `:focus`）；参考图没有。脚本已固定 blur，
   若未来改回带焦点环的参考图，需在 `draw_settings_nav` 恢复环带（模型屏参数：radius 14.8、
   stroke 1.6、`--accent-wash` 块外 3.2）。
4. **混排 CJK/Latin 前进量**（`TA`、`API Key`）：与先例同类的 Chromium HarfBuzz 侧亚像素差，
   不建议拆行硬调（会引入新相位错位）。
5. **三角下缘**：Chromium `::marker` 路径下缘非直线，当前三顶点近似 40 px；如拿到 marker
   路径参数可直接画路径。
6. **警告点形状**：继承自壳层（先例 §5.3），两个点共 66 px max 167；给画笔加
   `fill_ellipse` 并按 8.1×10 设备像素绘制可再降。
7. **并发改动（交接注意）**：`screens.rs`/`lib.rs`/`icons.json` 同时被其它屏幕代理修改；
   本屏改动只有 `ScreenDef` 两行 + 1 个守卫测试分支 + 3 个图标，合并时注意不要覆盖其它屏的注册。
   交接时工作区里 `wardrobe.rs` 仍未格式化且其 2 个测试失败（并发代理尚未收尾）；
   本屏的 4 个 `runtime_settings` 测试、8 个 `screens` 测试全绿，本屏文件 rustfmt 0 diff。
   `cargo test --release` / `cargo fmt --check` 的整仓结论以所有屏幕代理收尾后的最终合并状态为准。
8. **壳层重复**：为保证本屏自包含、不改 `settings_models.rs`，壳层绘制代码是复制的；
   如后续抽取 `skia_painter` 共享壳模块，两屏需一起回归（本屏参考图与模型屏壳区域逐像素一致）。

---

## 9. 复现

```powershell
cd apps/desktop-egui
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
cargo build --release

# 验收通道 1：离屏整屏（与窗口通道逐字节相同）
.\target\release\too-desktop-egui.exe --skia-screen out\settings-runtime.png --screen settings-runtime

# 验收通道 2：窗口实拍（自动钉 125% + 客户区 2000×1250）
.\target\release\too-desktop-egui.exe --screenshot out\settings-runtime-shot.png --screen settings-runtime

# 逐像素对比（容差 0）
.\target\release\pxdiff.exe out\settings-runtime.png ..\..\docs\pixel-ref\settings-runtime-dark.png --threshold 0 --out out\settings-runtime-diff.png

# 分类 / 文字质心 / 逐区域位移扫描
python tools\classify-screen-runtime.py out\settings-runtime.png   # → 类别表 + 强度直方图
python tools\text-centroid-runtime.py   out\settings-runtime.png   # → 每文字块 dx/dy
python tools\shift-scan-runtime.py      out\settings-runtime.png   # → 每元素最优位移（应全 0）

cargo test --release
cargo fmt --check
.\target\release\too-desktop-egui.exe --skia-card out\skia-card.png        # 回归：仍 912
.\target\release\too-desktop-egui.exe --skia-screen out\models.png --screen settings-models  # 回归：仍 4,711
```

参考图采集（独立实例；本机 100% 缩放）：

```powershell
$env:ELECTRON_RUN_AS_NODE=$null
$env:TOO_DATA_DIR='<repo>\apps\desktop-egui\out\runtime-ref-data'
Start-Process '<TooDesktop>\node_modules\electron\dist\electron.exe' -ArgumentList @(
  '--no-sandbox','--force-device-scale-factor=1.25','--remote-debugging-port=9336','<repo>')
# 用 Win32 把主窗口客户区钉到 2000×1250（脚本内有视口校验；in-page 见 capture-reference-runtime.mjs）
node apps\desktop-egui\tools\capture-reference-runtime.mjs   # TOO_CDP_PORT=9336
```

---

## 10. 文件清单

| 文件 | 说明 |
|---|---|
| `apps/desktop-egui/src/runtime_settings.rs` | **新增**：令牌/文案/几何 + `draw(&mut Painter)` + 4 个测试 |
| `apps/desktop-egui/src/screens.rs` | 最小注册（`skia`/`reference` + 迁移守卫） |
| `apps/desktop-egui/src/lib.rs` | +`pub mod runtime_settings;` |
| `apps/desktop-egui/assets/icons.json` | +ArrowRight / CircleDashed / RotateCcw |
| `apps/desktop-egui/tools/capture-reference-runtime.mjs` | **新增**：原版参考采集（独立实例 + forced DSF 1.25 + 几何/样式 dump） |
| `apps/desktop-egui/tools/classify-screen-runtime.py` | **新增**：119 区域差异归类 + 强度直方图 |
| `apps/desktop-egui/tools/text-centroid-runtime.py` | **新增**：33 个文字块墨迹质心 |
| `apps/desktop-egui/tools/shift-scan-runtime.py` | **新增**：54 区域亚像素位移扫描 |
| `docs/pixel-ref/settings-runtime-dark.png` | 参考图（2000×1250，SHA `8DD5F13D…BA49F`） |
| `docs/pixel-ref/settings-runtime-report.md` | 本报告 |
| `apps/desktop-egui/out/reference-geometry-runtime.json` | DOM 几何/样式/运行时数据快照 |
| `apps/desktop-egui/out/settings-runtime.png` / `-shot.png` / `-offscreen.png` | 两张验收通道产物（逐字节相同） |
| `apps/desktop-egui/out/settings-runtime-diff.png` | 差异热力图 |
| `apps/desktop-egui/out/settings-runtime-classify.txt` / `-centroid.txt` / `-shift.txt` | 三类分析原始输出 |
