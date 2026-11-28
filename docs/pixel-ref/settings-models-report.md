# 「设置 → 模型」像素级复刻 · 双侧截图对比报告

> 对象屏：TooDesktop `SettingsPage section='models'` + `ModelGuide`（`docs/ui-spec.md` §3.2 ★最高优先）
> 对比双方：
> **A（参考）** `docs/pixel-ref/settings-models-dark.png` —— Electron 原版实拍；
> **B（复刻）** `apps/desktop-egui/out/settings-models.png` —— egui 复刻实拍。
> 对比工具：`pxdiff`（每通道容差 ±2，缺省），热力图 `apps/desktop-egui/out/settings-models-diff.png`。

---

## 1. 采集条件（双侧一致）

| 项 | 值 |
|---|---|
| 窗口/视口 | 1600×1000 CSS（egui 窗口 inner size；Electron 客户区经 Win32 SetWindowPos 调整到同尺寸） |
| DPI | 125%（物理 2000×1250，双侧截图均为设备像素） |
| 主题 | 深色（`docs/theme.json` colors.dark，Studio v6 后最终值，见风险点 R1） |
| 参考图状态 | 首次启动向导已跳过；运行时数据为采集机实测（RTX 4070 Ti SUPER 15.7 GB 显存 / 59.8 GB 内存，本地模型 0 / 7 已就绪），egui 侧按该数据静态复刻 |
| 采集方式 | A：Playwright over CDP（同 `scripts/click-test.mjs` 的驱动方式）导航「设置 → 模型」后 `page.screenshot(scale:'device')`；B：`too-desktop-egui.exe --screenshot --screen settings-models`（PrintWindow 客户区） |

参考图几何/文案实测值保存在 `apps/desktop-egui/out/reference-geometry.json`（由
`apps/desktop-egui/tools/capture-reference.mjs` 一并导出）。

## 2. pxdiff 最终数值

```
尺寸: 2000x1250
每通道容差: ±2
差异像素: 53132 / 2500000（2.1253%）
差异包围盒: (11, 14) - (1803, 1204)  宽 1793 高 1191
最大通道差: 210
热力图: apps/desktop-egui/out/settings-models-diff.png
```

## 3. 差异归因分类（`tools/classify-diff.py` 逐像素归类）

| 类别 | 差异像素 | 占比 | 判定 |
|---|---:|---:|---|
| 文字（字形抗锯齿边缘） | 49 026 | 92.3% | **可接受**：双侧同字体同字重同位置，仅 DirectWrite 与 egui/skrifa 光栅器的覆盖度计算不同，差异呈字形轮廓细边 |
| 图标/标记（描边抗锯齿） | 3 094 | 5.8% | **可接受**：lucide 同路径同 1.65 线宽，圆头描边边缘 AA 实现不同 |
| 结构（色块/边框/圆角弧） | 1 012 | 1.9% | **可接受（纯圆角弧线 AA）**：直边逐像素一致，仅圆角过渡 2–3 px 光栅差（见 §4 证据） |

**结构/几何/色块 0 位移证据**（复核脚本 `tools/calib.py`、`tools/classify-diff.py`）：

1. **22 个关键区域（全部文字块、图标组、logo）平移相关性最优偏移全部为 (0,0)** —— 无任何整块/位移差异；
   最优偏移非 (0,0) 即为位移，全 0 说明几何一致。
2. **1px 边框逐像素一致**：侧栏右边（x=279）、设置导航右边（x=604）、顶栏底边（y=54）、
   settings 卡四边（655/1604/218/589）、下载卡四边（684/1576/342/459）、ModelGuide 头分隔线（326）
   双侧落在**同一物理像素**；卡片边框整条差异 ≤10 px（仅圆角交汇处）。
3. **色块吸附规则与 Blink 一致**：矩形四边按 `round(css×1.25)` 吸附（实测活动导航块、侧栏 active 块、
   primary 按钮填充均与参考图逐像素一致）。
4. 热力图目视：差异红点只呈字形/描边**轮廓细边**，无实心块、无双影/错位文本。

## 4. 迭代对齐记录（结构性问题均已修复）

| 轮次 | 差异占比 | 修复内容 |
|---|---:|---|
| 1 | 2.4422% | 首版全屏复刻 |
| 2 | 2.3042% | egui 暗色字形传递函数（默认 2c-c² 偏粗）改为 `Gamma(0.75)` 校准字重；基线规则改为「行盒顶吸附 + 半行距 + ascent」（Blink 规则，实测标定 8 处基线） |
| 3 | 2.2286% | 焦点环几何（环带 = 边框外 3.2px、恰 2 物理像素）；手动区文本 x 实测对齐；主按钮内容基线 -1 物理像素；侧栏底栏文本 x=44（15px 图标 + 10 gap） |
| 4 | 2.1253% | 页头说明行 1 按实测分段绘制：Chromium 对全角「）」应用 -0.5em 前进宽度压缩（`GB）、` 实测压缩 8px/次），egui/harfrust 不应用该调整，按参考图分段起点绘制后行内逐字同位 |

## 5. 文案与数据

- 全部文案逐字取自 `docs/ui-spec.md` §3.2/§3.0（`text_is_verbatim_from_spec` 测试锁定；
  分段绘制的行 1 拼接后逐字等于原行）。
- 静态数据与参考图一致：`0 / 7 已就绪`、`本机：NVIDIA GeForce RTX 4070 Ti SUPER · 15.7 GB 显存 · 59.8 GB 内存`、
  一键下载行 `对话、听懂你说话、TA 的声音、生图 · 共 20.1 GB · 约 34 分钟 · 存到模型文件夹 · 生图模型仅限个人非商业使用`、
  `开始下载`、`打开模型文件夹`、`重新检测`、summary/底注/H3 标题等。
- `<details>` 折叠态（手动区、H3 区）与参考图一致：条目清单在折叠内容中不显示，仅 summary + 三角标记。

## 6. 工程化保障

- `cargo test`：31 通过（含 palette 与 `docs/theme.json` 暗色令牌一致性（R1）、逐字文案、
  图标表完整性、Blink 基线规则、无头渲染冒烟、galley 字形位调试）。
- `cargo fmt --check`：通过。
- 字体：`tools/build-fonts.py` 把 TooDesktopSans.woff2（wght 100–900 变量）实例化为 400/500/600/650
  四档（egui/ab_glyph 不插值变量字重），wordmark 用 Segoe UI Variable（wght 600、opsz 13）子集实例；
  字重/字形与 Chromium 的 CSS font-weight 插值一致。
- 图标：`tools/extract-icons.mjs` 从 lucide-react 抽出 18 个图标的 SVG 路径（icons.json），
  Rust 侧矢量描边（stroke-width 1.65，圆头圆角，R15）。

## 7. 遗留风险

1. **字形光栅差不可消除**：DirectWrite 与 egui/skrifa 的 AA 覆盖度计算不同（含基线整像素吸附后的亚像素相位），
   文字差异恒为字形轮廓细边；如需进一步压缩只能换用同一光栅器（不现实）或放宽容差。
2. **「）」压缩规则为实测标定**（R10 间距双体系）：Chromium 对全角右括号的 -0.5em 前进压缩在字体 GPOS 中
   对应 `halt` 族调整，但实测只在「）」上生效（「（」「、」「·」不生效），成因未完全定位；
   页头行 1 以实测分段位置复刻，若上游换文案需重测（已由逐字测试 + 分段拼接测试守护）。
3. **圆角弧线 AA**：卡片/按钮/焦点环圆角过渡的 2–3 px 光栅差保留（半径数值一致，无几何差）。
4. **图标描边 AA**：圆头描边的光栅差保留（路径/线宽/位置一致）。
5. **运行时数据绑定**：已由 P1（`logic-p1`，2026-11-28）接入真机逻辑——硬件行/就绪计数/模型清单
   来自 too-core `hardware` 与 `models/**` 扫描；参考机（采集机）上格式化结果与本文静态快照逐字相同，
   像素仍为 4,711 / 0.1884%（与迁移前逐字节相同）。详见
   `docs/pixel-ref/settings-models-logic-report.md`。换机器（GPU/显存/模型就绪数）参考图仍需重采
   （`tools/capture-reference.mjs` 可重跑）。
6. R1（Studio v6 后值）由 `palette_matches_theme_json` 测试锁死；R14 两粉（`--pink`/`--primary-bg`）已分用。

## 8. 文件清单

| 文件 | 说明 |
|---|---|
| `docs/pixel-ref/settings-models-dark.png` | 参考图（Electron 原版，2000×1250） |
| `docs/pixel-ref/settings-models-report.md` | 本报告 |
| `apps/desktop-egui/out/settings-models.png` | egui 复刻截图（2000×1250） |
| `apps/desktop-egui/out/settings-models-diff.png` | pxdiff 热力图 |
| `apps/desktop-egui/out/reference-geometry.json` | 参考图几何/文案/运行时数据实测 |
| `apps/desktop-egui/src/settings_models.rs` | 屏幕像素级复刻实现（布局/令牌/字体/图标/测试） |
| `apps/desktop-egui/src/galley_debug.rs` | 字形位调试测试（无头打印 galley 坐标） |
| `apps/desktop-egui/assets/fonts/*` | 字重实例（400/500/600/650 + wordmark 600） |
| `apps/desktop-egui/assets/icons.json`、`brand-icon-128.png` | lucide 图标路径表、品牌图标 |
| `apps/desktop-egui/tools/*` | 采集（capture-reference.mjs/probe.mjs）、字体与图标构建、对比分析脚本 |
