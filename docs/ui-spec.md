# TooDesktop 像素级 UI 规范（供 Rust egui 逐像素复刻）

> 提取自 `apps/desktop/renderer/src/` 的 React + CSS 源码（含构建产物 `out/renderer/assets/index-yv6Qq0o2.css` 核对）。
> 所有数值均为源码最终生效值（CSS 变量解析后），无估算。凡由变量/函数推导的值均给出推导。
> 机器可读令牌见 [`docs/theme.json`](theme.json)（数值与本文件完全一致）。

---

## 0. 提取方法与全局约束

### 0.1 源码约束（`scripts/check-ui.mjs`，UI 规则门禁）
- **颜色只允许出现在 `themes.css` 与 `media.css`**；其余 CSS/TSX 只能引用 `var(--…)` 语义令牌（内联样式同样受限）。
- **圆角只允许来自 `--radius-*` 令牌**（`var(--radius-[a-z]+)`、`50%`、`999px`）；唯一例外是 `rps-game.css` 与 `wardrobe-hub.css`（用户批准的 cozy island-game 圆角族）。
- **禁止装饰性 box-shadow**（`box-shadow` 必须为 `none`；唯一投影是 `media.css` 图标精灵的 text-shadow 与鼠标指针的 drop-shadow）。
- 2026-11-12 redesign：圆角只来自 `themes.css` 的 `--radius-*`。

### 0.2 CSS 级联顺序（决定"值不唯一"时谁生效）
`main.tsx` 导入顺序（构建产物中按此拼接）：
`@xyflow/react base.css → themes.css → style.css → editor.css → generation-runtime.css → generation.css → studio.css → experience.css → desktop.css → desktop-interaction.css → media.css → music-mode.css → rps-game.css → redesign.css`，随后是组件按需 CSS（`tuling-chat.css`、`setup-wizard.css`、`character-wardrobe.css` → `wardrobe-hub.css`、`companion.css`、`tuling-permission.css`、`tuling-memory.css`、`model-download.css`、`character-stage.css` 等，均在 redesign.css 之后）。
**同特异性下后加载者胜**。本规范给出的均为级联后的最终值。

### 0.3 主题与缩放
- 主题通过 `:root[data-theme=light]` / `[data-theme=dark]` 切换；默认 `:root` = 深色。预览岛 `.sequence-preview` 强制中性深色（与主题无关）。
- **全局 UI 缩放**（`appearance.ts`）：`zoom = min(1.15, max(1, round((1+(宽-1920)/6400)*100)/100))`。窗口 ≤1920px 时 1×；2560px ≈ 1.1×；上限 1.15×。本规范全部为 zoom=1（CSS 像素）下的值。
- 原生标题栏高 44px（`windowChrome height: Math.round(44*scale)`）。
- `prefers-reduced-motion: reduce` 时全部 transition/animation 置 none（多处媒体查询）。

---

## 1. 设计令牌

### 1.1 颜色 — 语义令牌（`themes.css`，含 Studio v6 覆盖后的最终值）

以下为**最终生效值**。`themes.css` 里存在先定义、后被 "Approved Studio v6" 块覆盖的令牌（见 §6 风险点 R1），此处已合并。
十六进制带 8 位为含 alpha（如 `#e8719155` ≈ `rgba(232,113,145,0.333)`）。

#### 1.1.1 表面与文本

| 令牌 | 深色（默认） | 浅色 | 语义 |
|---|---|---|---|
| `--shell` | `#141416` | `#f5f5f7` | 应用外壳（顶栏/侧栏/底栏） |
| `--canvas` | `#1b1b1e` | `#ffffff` | 页面底色 |
| `--panel` | `#242427` | `#ffffff` | 卡片/面板 |
| `--field` | `#29292d` | `#f3f3f5` | 输入框/次级块 |
| `--hover` | `#2e2e32` | `#eaeaec` | 悬停面 |
| `--text` | `#ededf0` | `#252529` | 主文本 |
| `--text-secondary` | `#c4c4ce` | `#53535f` | 次级文本 |
| `--text-muted` | `#a1a1ad` | `#686874` | 弱化文本 |
| `--text-faint` | `#92929d` | `#72727e` | 极弱文本 |
| `--line` | `#303034` | `#ededf0` | 常规描边 |
| `--line-strong` | `#414149` | `#dadbe1` | 强描边/控件边框 |
| `--selected-outline` | `#f192b0` | `#db4d7c` | 选中描边（编辑器剪辑） |
| `--row-hover` | `#ffffff05` | `#00000003` | 行悬停 |
| `--selection` | `#e8719155` | `#e8719155` | 文本选区 |
| `--region-wash` | `#e8719108` | `#e8719108` | 区域框选填充 |
| `--scrim` | `#0008` | `#0008` | 抽屉遮罩 |

#### 1.1.2 强调（粉=品牌）

| 令牌 | 深色 | 浅色 | 语义 |
|---|---|---|---|
| `--primary-bg` | `#f08aa8` | `#c93c68` | 主按钮底 |
| `--primary-hover` | `#f5a3bc` | `#b3315b` | 主按钮悬停 |
| `--primary-text` | `#2a1520` | `#ffffff` | 主按钮文字 |
| `--accent-text` | `#f5a3bc` | `#ad2c55` | 强调文字/图标 |
| `--accent-ink` | `#26161e` | `#26161e` | 粉底上的文字 |
| `--accent-hover` | `#f192b0` | `#ef95b1` | 强调悬停（旧主按钮悬停） |
| `--accent-line` | `#a16379` | `#d6819c` | 强调描边 |
| `--accent-wash` | `#35252e` | `#fbedf2` | 强调底纹 |
| `--pink` | `#e87191` | `#e87191` | 品牌粉（= `--brand-pink`，两主题同值） |
| `--blue` | `#7ecef4` | `#7ecef4` | 品牌蓝（= `--brand-blue`） |
| `--blue-text` | `#7ecef4` | `#13617f` | 蓝色文字/信息 |
| `--focus` | `= var(--blue-text)` | `= var(--blue-text)` | 焦点环颜色 |
| `--warning` | `#f3d15a` | `#89691a` | 警告 |
| `--error-text` | `#f2b09a` | `#a44324` | 错误文字 |
| `--error-bg` | `#342b26` | `#f9e8df` | 错误底 |
| `--error-line` | `#82614e` | `#c58a6a` | 错误描边 |

#### 1.1.3 图片/媒体覆盖层（两主题同值）

| 令牌 | 值 | 令牌 | 值 |
|---|---|---|---|
| `--image-caption-bg` | `#191919c9` | `--media-control-bg` | `#ffffff38` |
| `--image-hover-bg` | `#191919b8` | `--media-control-hover` | `#ffffff57` |
| `--image-text` | `#ffffff` | `--media-control-line` | `#ffffffa6` |
| `--media-control-idle-bg` | `#ffffff14` | `--media-control-text` | `#ffffff` |
| `--media-control-idle-line` | `#ffffff47` | `--media-control-idle-text` | `#ffffffad` |

#### 1.1.4 Toast、模态、预览

| 令牌 | 深色 | 浅色 | 备注 |
|---|---|---|---|
| `--toast-bg` | `#eeede8` | `#252523` | 浅色主题反而用深色 toast |
| `--toast-text` | `#262622` | `#f5f4ec` | |
| `--toast-hover` | `#d9d8d1` | `#41413b` | |
| `--modal-backdrop` | `rgba(0,0,0,.58)` | `rgba(30,30,36,.3)` | |
| `--preview-bg` | `#111113` | `#111113` | 两主题同值 |
| `--preview-checker-a` | `#252525` | `#252525` | 棋盘格（浅色未重定义，同深色） |
| `--preview-checker-b` | `#2b2b2b` | `#2b2b2b` | 同上 |
| `--grid` | `#ffffff08` | `#00000009` | 时间线竖向栅格线 |

#### 1.1.5 演出编辑器面板

| 令牌 | 深色 | 浅色 |
|---|---|---|
| `--workspace-gutter` | `#141416` | `#e8e8ed` |
| `--editor-panel` | `#202023` | `#ffffff` |
| `--editor-panel-header` | `#29292d` | `#f3f3f5` |
| `--editor-panel-footer` | `#242427` | `#fafafb` |
| `--editor-control` | `#29292d` | `#ffffff` |
| `--editor-control-line` | `#414149` | `#d4d4dd` |
| `--editor-active` | `#35252e` | `#fbedf2` |

#### 1.1.6 时间线轨道剪辑配色

| 令牌 | 深色 | 浅色 | 用途 |
|---|---|---|---|
| `--track-window-bg` | `#30434a` | `#d7e7ed` | 窗口/视频剪辑底 |
| `--track-window-line` | `#698895` | `#7897a3` | 其描边 |
| `--track-window-text` | `#d4e6ec` | `#24434e` | 其文字 |
| `--track-icon-bg` | `#4d4328` | `#eee5c7` | 图标类剪辑底 |
| `--track-icon-line` | `#998956` | `#ad9b66` | 其描边 |
| `--track-icon-text` | `#ecdbab` | `#554824` | 其文字 |
| `--track-motion-bg` | `#563340` | `#f1d4de` | 动效/力场剪辑底 |
| `--track-motion-line` | `#a76d81` | `#c67b94` | 其描边 |
| `--track-motion-text` | `#ffd2df` | `#6b2c43` | 其文字 |
| `--track-motion-grip` | `#eab3c16a` | `#b4547570` | 剪辑右缘拖拽条 |
| `--track-invalid-bg` | `#6a3a28` | `#efcab9` | 非法剪辑底 |
| `--track-invalid-line` | `#eaad91` | `#ae5b35` | 非法剪辑描边 |
| `--track-video-wash` | `#24394dc9` | `#d5e4efdc` | 视频轨洗色 |
| `--track-marker` | `#d4c183` | `#9a7c2a` | 图标事件标记 |

#### 1.1.7 AI 创作画布

| 令牌 | 深色 | 浅色 |
|---|---|---|
| `--generation-canvas` | `#19191c` | `#fafafb` |
| `--generation-grid` | `#323237` | `#e3e3e9` |
| `--generation-node` | `#242427` | `#ffffff` |
| `--generation-node-header` | `#19191c` | `#fafafb` |
| `--generation-node-line` | `#414149` | `#dadbe1` |
| `--generation-handle` | `#f192b0` | `#db4d7c` |
| `--generation-edge` | `#62626e` | `#b0b0bc` |
| `--generation-success` | `#73b88a` | `#277342` |
| `--generation-pending` | `#d4c183` | `#89691a` |

#### 1.1.8 固定品牌/场景色（不随主题变化，除非注明）

| 令牌 | 深色 | 浅色 | 用途 |
|---|---|---|---|
| `--brand-pink` | `#e87191` | 同 | 品牌粉（style.css 注释：pink E87191） |
| `--brand-blue` | `#7ecef4` | 同 | 品牌蓝（RGB 126/206/244） |
| `--desktop-loading-bg` | `#ffedf4` | 同 | 启动/加载品牌粉底 |
| `--desktop-loading-ink` | `#d76b94` | 同 | 加载文字 |
| `--desktop-loading-muted` | `#bd6183` | 同 | 加载弱文字 |
| `--desktop-loading-track` | `#f9ccde` | 同 | 加载进度轨 |
| `--pointer-body` | `#fff` | 同 | 录制鼠标指针体 |
| `--pointer-stroke` | `#202126` | 同 | 指针描边 |
| `--pointer-shadow` | `#0008` | 同 | 指针 drop-shadow |
| `--mouse-selection-fill` | `color-mix(in srgb, #7ecef4 18%, transparent)` ≈ `rgba(126,206,244,0.18)` | `color-mix(in srgb, #13617f 18%, transparent)` ≈ `rgba(19,97,127,0.18)` | 鼠标框选填充（随 `--blue-text` 推导） |

**衣橱（两主题各自固定值）**：

| 令牌 | 深色 | 浅色 |
|---|---|---|
| `--wardrobe-portal-veil` | `#24232be8` | `#fff6e5e8` |
| `--wardrobe-portal-ink` | `#fff6ed` | `#55473b` |
| `--wardrobe-control-line` | `#ffffff25` | `#24212625` |
| `--wardrobe-apply-bg` | `#b93862` | `#b93862` |
| `--wardrobe-apply-hover` | `#a62d55` | `#a62d55` |
| `--wardrobe-apply-ink` | `#ffffff` | `#ffffff` |
| `--wardrobe-front` | `#5c515e` | `#e6dbe1` |
| `--wardrobe-back` | `#4a4d56` | `#e7e8ed` |
| `--wardrobe-edge` | `#737d86` | `#c4cbd1` |

**衣橱配色板**（`--wardrobe-room/-paper/-ink`，按 `data-wardrobe-palette` 选组，默认 `rose`）：

| 组 | room（深/浅） | paper（深/浅） | ink（深/浅） |
|---|---|---|---|
| rose（默认） | `#28242c` / `#f4f0f2` | `#655460` / `#dac6ce` | `#a38998` / `#b98e9e` |
| blue | `#232b32` / `#edf3f6` | `#496273` / `#bad5e3` | `#8eacc1` / `#6fa8c6` |
| sage | `#252e2b` / `#f0f3ef` | `#4c655b` / `#ccdbc9` | `#a0b7a3` / `#8baa8d` |
| violet | `#282532` / `#f0eef6` | `#58486e` / `#c3b9df` | `#b09cd0` / `#9780bb` |
| sand | `#2e2823` / `#f5f1eb` | `#695946` / `#dcc7ae` | `#b9a385` / `#b29170` |
| teal | `#222e30` / `#ecf4f4` | `#49676a` / `#badcda` | `#92babd` / `#78a7a5` |
| wine | `#30232a` / `#f5edef` | `#704755` / `#ddbbc5` | `#c19aa8` / `#b08492` |

**石头剪刀布（cozy island-game 族）**：

| 令牌 | 深色 | 浅色 |
|---|---|---|
| `--rps-paper` | `#353039` | `#fff8ec` |
| `--rps-edge` | `#786475` | `#eed9d9` |
| `--rps-ink` | `#f9eee7` | `#715461` |
| `--rps-muted` | `#c4b1be` | `#9a7d85` |
| `--rps-glass` | `rgba(40,35,43,.68)` | `rgba(255,250,247,.68)` |
| `--rps-glass-edge` | `rgba(234,210,224,.2)` | `rgba(132,99,115,.18)` |
| `--rps-glass-hover` | `rgba(243,178,199,.14)` | `rgba(230,160,185,.16)` |
| `--rps-caption-bg` | `rgba(30,26,33,.76)` | `rgba(30,26,33,.76)`（同深色） |
| `--rps-caption-ink` | `#fff7fa` | `#fff7fa`（同深色） |
| `--rps-pink` | `#59404e` | `#fbe2e8` |
| `--rps-blue` | `#354c5c` | `#e4f2f7` |
| `--rps-cream` | `#524d44` | `#f6eddb` |
| `--rps-accent` | `#f3b2c7` | `#b76280` |
| `--rps-blue-ink` | `#abd9ee` | `#54829a` |

**大模型 LOGO 原色**（两主题同值，仅 `model-logos.tsx` 使用）：`--logo-qwen #082dff`、`--logo-deepseek #4D6BFE`、`--logo-kimi #1783FF`、`--logo-alibaba #FF6003`。

**语义别名**：`--paper`→`var(--text)`、`--muted`→`var(--text-muted)`、`--ink`→`var(--canvas)`、`--quiet`→`var(--panel)`。

**`.sequence-preview` 中性预览岛**（编辑器预览区覆盖，恒深色）：`--accent-wash:#35252e; --accent-line:#a16379; --editor-control:#29292d; --editor-control-line:#5f5f59; --canvas:#151515; --panel:#202020; --field:#292929; --hover:#333333; --workspace-gutter:#0f0f0f; --editor-panel:#171717; --editor-panel-header:#242424; --editor-panel-footer:#202020; --editor-active:#382b31; --text:#ececea; --text-secondary:#c7c7c3; --text-muted:#aaaaa4; --text-faint:#92928c; --line:#373733; --line-strong:#66665e; --accent-text:#f1b0c5; --blue-text:#7ecef4; --selected-outline:#f4eaf0`。

### 1.2 字体

**字族**（`studio.css` 末段，最终生效）：
```
"TooDesktop Sans","Noto Sans SC","Segoe UI Variable Text","Microsoft YaHei UI",sans-serif
```
- `TooDesktop Sans` = `src/fonts/TooDesktopSans.woff2`（`@font-face`：`font-weight:100 900; font-style:normal; font-display:swap`）。实为 **Noto Sans SC Variable 的 OFL 子集**（见 `src/fonts/README.md`；覆盖拉丁、常用标点、CJK 符号/假名、扩展 A 与基本汉字、全角形；全部可变字重保留）。
- `Noto Sans SC` 仅为回退名，仓库内**无**其字体文件（见风险点 R6）。
- 品牌字标 wordmark 用 `"Segoe UI Variable Display","Segoe UI",sans-serif`。
- 图标精灵（桌面图标合成层）用 `"Segoe UI","Microsoft YaHei UI",sans-serif`。

**排版属性**：
| 项 | 值 | 出处 |
|---|---|---|
| 根字号 | `var(--font-body)` = **13px** | studio.css `:root` |
| 根字重 | 400 | 同上 |
| 根行高 | 1.5 | 同上 |
| `font-synthesis` | none | style.css `:root` |
| `font-optical-sizing` | auto | studio.css |
| 抗锯齿 | `-webkit-font-smoothing:antialiased; text-rendering:optimizeLegibility` | studio.css |
| 控件（button/input/select/textarea） | font-size `var(--font-label)`=**12px**，font-weight 400 | studio.css |
| `strong,h1,h2,h3` | font-weight **500** | studio.css |
| 数字输入/时间码 | `font-variant-numeric: tabular-nums` | style.css 等 |

**字号刻度**：`--font-body:13px`、`--font-label:12px`、`--font-meta:11px`（另有大量组件级 10–30px 显式字号，见各屏）。

**字距（letter-spacing）实例**：wordmark `-0.4px`（appbar，13px/600；注意同文件早前规则为 -0.2px，后加载规则胜出，见 R2）；页面 h1 `-0.65px`（20px）；聊天字标 `-0.7px`（20px/650，style.css 旧值，被 studio 覆盖为 13px/-0.4px 的 appbar 版本）；设置 h1/h2 无字距；`.section-kicker` `1.2px`；RPS 字幕 `0.04em`。

### 1.3 间距刻度
`--space-1:4px`、`--space-2:8px`、`--space-3:12px`、`--space-4:16px`、`--space-6:24px`、`--space-8:32px`。
（组件常用内边距直接以 px 写死，见各控件/屏幕节。）

### 1.4 圆角
| 令牌 | 值 |
|---|---|
| `--radius-control` | **8px** |
| `--radius-card` | **12px** |
| `--radius-panel` | **16px** |
| 胶囊 | `999px` |
| 圆 | `50%` |

**允许的例外**（check-ui 豁免的 cozy island-game 族 + 少数硬编码，全部来自源码）：
- `rps-game.css`：`.rps-controls` 与 `#root` **18px**；`.rps-choice` **10px**；`.rps-subtitle` **12px**。
- `wardrobe-hub.css`：`.wardrobe-portal` **12px 15px 11px 13px**（不规则有机圆角）；`.wardrobe-activity-poster` **11px**；`.wardrobe-set-desktop` **7px**。
- 其余（`button,input,select,textarea` 均 `var(--radius-control)`；卡片 `var(--radius-card)`；面板/气泡/合成器 `var(--radius-panel)`）。
- 对话框 `.studio-modal` 圆角 **0**（直角）。

### 1.5 阴影 / 描边
- **无装饰性投影**：所有 `box-shadow` 为 `none`（check-ui 强制）。对话框、下拉菜单 `box-shadow:none`。
- 仅有的投影：
  - `.recorded-cursor` `filter: drop-shadow(0 1px 1px var(--pointer-shadow))`（`#0008`）。
  - 桌面图标精灵文字 `text-shadow: 0 1px 3px #000, 0 0 2px #000`（`media.css`，合成层专用）。
- 焦点环：`outline: 2px solid var(--focus)`，`outline-offset: 2px`（studio.css；style.css 旧值 3px 对 summary 等仍生效，见 R3）。
- 常规描边：1px `var(--line)` / `var(--line-strong)`；选中态用 `--selected-outline`、`--accent-line` 或 2px 内嵌 outline（如视频剪辑 `outline:2px solid var(--blue-text); outline-offset:-2px`）。

### 1.6 动效（时长/缓动）
| 元素 | 属性 | 时长/缓动 |
|---|---|---|
| 按钮 hover | color/background-color/border-color | **0.12s**（无指定曲线 = ease） |
| 输入框聚焦（合成器） | border-color | 0.15s |
| 设置开关（toggle） | background / transform | 0.15s |
| 聊天复制按钮显隐 | opacity | 0.15s |
| 资产缩略图 hover | opacity 1→.8 | 0.15s |
| 视频交叉淡入（聊天舞台） | opacity | **0.35s ease** |
| 衣橱抽屉 | transform/visibility | **0.4s cubic-bezier(.2,.8,.2,1)** |
| 衣橱底部 dock 位移 | left/width | 0.4s cubic-bezier(.2,.8,.2,1) |
| 衣橱人物 hover | transform translateY(-3px) | 0.2s ease |
| 设为桌面按钮 hover | transform(-2px)/background | 0.18s ease |
| 衣橱入口卡 hover | transform(-3px)/border-color | 0.22s ease |
| 入口卡图片 hover | scale(1.045) | 0.45s cubic-bezier(.2,.8,.2,1) |
| 衣橱活动面板进入 | opacity+translateX(9px) | **0.25s ease-out**（keyframes `wardrobe-activity-enter`） |
| 悬浮球互动面板进入 | opacity+scale(.98→1) | **160ms ease-out**（`interaction-arrive`） |
| 悬浮球核心 hover/active | scale(1.035)/(.96) | 180ms ease |
| 悬浮球状态环显隐 | opacity | 180ms ease |
| 悬浮球播放态环旋转 | rotate(360deg) | **14s linear infinite** |
| 音乐模式提醒进入 | opacity+translateY(8px) | **0.24s ease-out**（`music-prompt-enter`） |
| 生成运行条进度 | width | 0.2s linear |
| 状态点脉动（聆听/说话/输入中） | opacity→.35 | **1s ease-in-out infinite**（`tuling-pulse`） |
| 打字光标闪烁 | opacity | **1s steps(2) infinite**（`tuling-blink`，50% 隐） |
| 打字三点泡 | opacity（延迟 .2s/.4s） | 1s ease-in-out infinite |
| RPS 选项 hover/active | background/transform(x2px / .98) | 140ms ease |
| Toast 自动消失 | 普通 **7000ms** / 诊断 **15000ms**（JS 定时器，app.tsx） |
| `prefers-reduced-motion:reduce` | 全部 transition/animation = none |

### 1.7 布局骨架令牌
| 令牌 | 值 |
|---|---|
| `--titlebar-height` | **44px** |
| `--sidebar-width` | **224px**（≤1160px 窗口：200px） |
| `--statusbar-height` | **24px** |
| `--inspector-width` | **286px**（≤1160px：252px） |
| `--control-compact` | **28px** |
| `--control-default` | **32px** |

### 1.8 滚动条
`*{scrollbar-width:thin; scrollbar-color: var(--line-strong) transparent}`；时间线 `.track-scroll` 为 `scrollbar-color: var(--line-strong) var(--field)`。

---

## 2. 控件规格（最终生效值；深色值为准，浅色见令牌表）

### 2.1 按钮
**通用**（style.css + studio.css 覆盖后）：
- `border-radius: var(--radius-control)`=8px；`min-height: var(--control-default)`=32px；`padding: 5px 10px`；`gap: 6px`；`border: 1px solid var(--line-strong)`；`background: transparent`；`color: inherit`；`font-size: 12px`（var(--font-label)）；`font-weight: 400`；`cursor: pointer`。
- hover：`background: var(--hover)`；`border-color: var(--line-strong)`。
- disabled：`opacity: .38`；`cursor: not-allowed`。
- focus-visible：`outline: 2px solid var(--focus)`；`outline-offset: 2px`。
- transition：color/background-color/border-color 0.12s。

**primary**：`background: var(--primary-bg)`(#f08aa8)；`border-color: 同底`；`color: var(--primary-text)`(#2a1520)；`font-weight: 500`；hover → `var(--primary-hover)`(#f5a3bc)。

**icon-button**：`background: transparent`；`border: 0`；`min-width: 28px`；`min-height: 28px`；`padding: 5px`；hover：`color: var(--text); background: var(--hover)`。

**text-button**：`background: transparent`；`border-color: transparent`；`color: var(--text-secondary)`；`padding: 6px 8px`；hover 同 icon-button。

**侧栏 nav-item**（redesign）：`min-height: 38px`；`gap: 10px`；`font-size: 13px`；`border-radius: 8px`；`padding: 6px 10px`；`width: 100%`；text-align:left。hover/active：`background: var(--hover)`；active 文字 `--text`，图标 `--accent-text`。底栏按钮 active：`background: var(--accent-wash); color: var(--accent-text)`。

### 2.2 输入框 / 选择框
- `input,select`：`color: var(--text)`；`background: var(--field)`(#29292d)；`border: 1px solid var(--line-strong)`(#414149)；`min-height: 32px`；`padding: 5px 8px`；`border-radius: 8px`；`font-size: 12px`。
- 数字输入 `tabular-nums`；编辑器 `.number-control>input` 右侧带单位 `<span>秒</span>`（right:23px, top:8px, 12px, --text-muted）。
- textarea（聊天合成器）：`font-size: 14px; line-height: 1.5`，无边框，min-height 36px / max 160px。

**自定义 Select（`ui/select.tsx` + studio.css）**：触发器透明无边框；下拉 `::picker(select)`：`position:fixed`，距触发器 4px，`min-width: min(max(160px, anchor宽), calc(100vw - 24px))`，`max-width: min(max(320px, anchor宽), calc(100vw - 24px))`，`max-height: 300px`，`padding: 4px`，`border: 1px solid var(--line-strong)`，`background: var(--panel)`，`border-radius: 0`，`box-shadow: none`，`font-size: 12px`。option：`padding: 7px 9px`；`min-height: 32px`；`gap: 8px`；`border-radius: 8px`；hover `var(--hover)`；checked `var(--accent-wash)` + 文字/勾选 `var(--accent-text)`（勾在右，order 2）。

### 2.3 复选框与开关
**方形复选框**（全局 input[type=checkbox]）：`appearance:none`；**14×14px**（style.css 13px 被 studio 覆盖为 14px）；`border: 1px solid var(--line-strong)`；勾选后 `background: var(--pink)`(#e87191) + `border-color` 同；勾字符 "✓" 13px/800 `var(--accent-ink)`(#26161e)。

**设置页开关**（`.settings-page input[type=checkbox]`）：**40×22px 胶囊**（radius 999px），底 `var(--line-strong)`；圆钮 **16×16px**（radius 50%）居左 3px/top 3px，底色 `var(--canvas)`；勾选底 `var(--primary-bg)`，钮 `translateX(18px)`；过渡 0.15s。

**滑杆**（全局 input[type=range]）：高度 **12px**；轨道 `height: 2px; background: var(--hover)`；滑块 **8×12px** `var(--pink)`，`margin-top:-5px`，`border-radius: 0`。
编辑器变体：高度 16px，滑块 **10×14px** margin-top:-6px。
生成参数变体（`.generation-duration`）：容器高 28px；轨道 3px `var(--line-strong)`；滑块 10×14px margin-top:-5px。

### 2.4 卡片 / 列表
- **settings-card**：`background: var(--panel)`；`border: 1px solid var(--line)`；`border-radius: 16px`（var(--radius-panel)）；`padding: 20px 22px`。内部 h3：15px/600，`margin: 0 0 12px`。
- **model-guide-item**：`display:grid; grid-template-columns: 24px 1fr; gap: 12px; padding: 14px; border: 1px solid var(--line); border-radius: 12px`；ready 态 `background: var(--field)`；标题 h4 15px（含状态胶囊：12px/500，`padding: 2px 8px`，radius 999px，底 `var(--accent-wash)` 文 `var(--accent-text)`；ready 时底 `var(--canvas)` 文 `var(--blue-text)`）；p 13px `--text-secondary` `margin: 4px 0 8px`；dl 13px 网格 `auto 1fr` gap 4px 12px。
- **聊天消息列表**：gap 4px，`padding: 16px 14px 8px`；气泡 `max-width: 78%; padding: 9px 14px; font-size: 14px; line-height: 1.65; border-radius: 12px`；用户 `background: var(--primary-bg); color: var(--primary-text)`；AI `background: var(--field); color: var(--text)`。行 `align-items:flex-end; gap: 8px`；时间分隔 11px `--text-faint`，`margin: 14px 0 6px`；记忆行 12px 居中。
- **queue-row**（播放列表）：min-height 68px，`padding: 9px 18px`，下边框 1px `--line`；hover `--hover`；播放中 `--accent-wash`。

### 2.5 标签页
- 全局 `.tabs`：`gap: 20px`；按钮 11–12px、400；选中文字 `var(--paper)`；下划线：`height: 1px; bottom: 10px; background: var(--pink)`（studio 覆盖 style 的 2px/13px）。
- 设置页左侧导航即按钮列表（min-height 56px，选中 `background: var(--accent-wash)`，标题与图标 `--accent-text`）。
- 衣橱 rail 顶 tab（`.wardrobe-panel-tabs`）：高 100%（头部 66px），gap 22px，13px；选中 2px 底线 `var(--pink)`（bottom:-1px）。
- 编辑器 `library-tabs`：高 44px，`background: var(--editor-panel-header)`，下边框 `--line-strong`；选中 2px 底线 `var(--pink)`（left/right 4px），文字 550。

### 2.6 对话框 / 抽屉
**Modal（`ui/dialog.tsx` + `.studio-modal`）**：
- `<dialog>` 居中（margin auto），`width: min(820px, calc(100vw - 64px))`，`max-height: calc(100vh - 64px)`，`border: 1px solid var(--line-strong)`，**radius 0**，`background: var(--panel)`，`box-shadow: none`；`::backdrop: var(--modal-backdrop)`。
- 头 `.modal-heading`：高 **70px**，`padding: 0 24px`，左右两端；内含 eyebrow（11px，`--text-muted`，字距 .06em，文案 "TooDesktop"）+ h2（16px/500，字距 .02em）；右侧关闭 icon-button（32px，图标 17）。
- 底 `.modal-actions`：`min-height: 62px; padding: 12px 20px; gap: 8px` 右对齐；modal 内按钮 12px/32px。
- 变体宽度：`parameter-modal` `min(540px, calc(100vw - 64px))`；`media-viewer` `min(1240px, calc(100vw - 64px))`；`new-event-dialog` `min(560px, calc(100vw - 48px))`；`music-panel` `min(520px, calc(100vw - 40px))`；`desktop-detail-dialog` `min(700px, 90vw)`；`outfit-manager-dialog` `min(760px, 90vw)`；`tuling-full-dialog` `min(460px, calc(100vw - 48px))`；`custom-outfit-dialog` `min(620px, calc(100vw - 48px))`；`display-placement-dialog` `min(1040px, calc(100vw - 48px))`。
- 行为：Esc/点外部关闭；焦点困于对话框内（Drawer 实现同样语义）。

**Drawer（右侧抽屉 `.health-panel`）**：宽 **390px**（studio 覆盖 style 的 415px），高 100%，`padding: 0 22px 24px`，`border-left: 1px solid var(--line-strong)`，`background: var(--panel)`；头部 `.health-heading` 高 52px、sticky；遮罩 `.health-backdrop` `background: var(--scrim)`，`top:44px; bottom:24px`（避开原生标题栏与底栏）。

### 2.7 滚动条
thin + `--line-strong` 滑块 / 透明轨（见 §1.8）。

---

## 3. 屏幕布局规格与文案清单

> 文案均逐字引自源码；动态模板（如 `{name}`）保留原插值。图标均为 lucide-react，标注为 [图标名]。

### 3.0 应用外壳（所有主窗口屏共享）

- `.app-shell`：CSS grid，列 `224px minmax(0,1fr)`；行 `44px minmax(0,1fr) auto auto`（redesign 覆盖；底栏仅在 AI 创作或演出失败时显示）。
- **顶栏 `.appbar`**：高 44px，`padding: 0 16px`（左 `max(16px, env(titlebar-area-x))`），`gap: 18px`，`background: var(--shell)`，下边框 1px `--line`，可拖拽（app-region:drag）。
  - wordmark：宽 130px，图标 21×21，字标 13px/600/-0.4px "TooDesktop"，后随 4×4px 粉点（`--pink`，margin-bottom 4px）。
  - 面包屑 `.studio-breadcrumb strong`：14px/600（页面名）。
  - 右侧工具区 `#workspace-actions`（宽 244px）+ `.appbar-tools`（高 28px，左侧 1px 竖线分隔）：主题切换（28×28，[Moon]/[Sun] + 下拉"跟随系统/浅色/深色"）、运行状态（28×28，[Settings2] + 3×3px 状态点，warning 时 `--warning`）。
- **侧栏 `.studio-sidebar`**：宽 224px，`padding: 14px 9px 12px`（redesign：padding-top 14px；底部 padding-bottom 24px），`background: var(--shell)`，右边框 1px `--line`。导航项：`角色`/`聊天`/`我的壁纸`/`AI 创作`/`演出工作室`（图标 16，文字 13px，min-height 38px）；底栏：`任务中心`（带计数 small 11px）、`设置`（异常时带 7×7px `--warning` 圆点 `.settings-dot`）。
- **底栏 `.app-footer`**：高 24px，`padding: 0 16px`，11px，`background: var(--shell)`，无边框（redesign）。文案：`本地工作区`（3×3px 状态点）、`{n} 个显示器`、`TooDesktop · {版本}`；编辑器页显示 `仅预览 · 不操作桌面`。失败时整条变为 `.event-failure-status`（`background: var(--error-bg); color: var(--error-text); border-top: 1px solid var(--error-line)`）：`演出已终止：{错误}` + 按钮 `查看详情`、`复制诊断`/`正在生成…`、关闭 [X]。
- 演出进行中横幅 `.event-banner`：absolute 顶，min-height 42px，`background: var(--accent-wash)`，下边框 `--accent-line`；文案 `{演出名}` + `{准备媒体|演出进行中|恢复桌面} · {s} / {s} 秒`，按钮 `结束演出`。
- 全局 Toast `.toast`：fixed bottom 34px 居中，`max-width: min(700px, calc(100% - 48px))`，`padding: 9px 12px`，`gap: 13px`，`background: var(--toast-bg)`，左缘 4px `var(--pink)`（诊断时 `--warning`）；文字 12px/1.65；按钮 `复制诊断`、跳转按钮、关闭 [X]（28px）。

### 3.1 主窗口聊天页（page='chat'，`TulingChatPage`）★最高优先

**布局**（`tuling-chat.css`）：
- 根 `.tuling-page`：`height:100%`，grid 两列 `minmax(0,1fr) minmax(360px,420px)`，`gap: 16px; padding: 16px; background: var(--canvas)`。（≤1100px 窗口：右列 340px，gap/padding 12px，隐藏 `.tuling-hint`。）
- **左：舞台 `.tuling-stage`**：`border-radius: 16px`，`background: var(--preview-bg)`(#111113)，overflow hidden，相对定位。
  - 视频层 `.tuling-stage-video`：绝对铺满；双 `<video>` 交叉淡入（opacity .35s ease）；无待机视频时显示立绘 `.tuling-stage-portrait`（object-fit:contain，底对齐）。
  - 状态胶囊 `.tuling-status`：top/left **16px**；`padding: 6px 12px`；`border-radius: 999px`；`background: var(--image-caption-bg)`；文字 12px `--image-text`；圆点 **7×7px**（radius 50%）：idle `--text-faint`；awake/hearing `--blue`；thinking/speaking `--pink`；hearing/speaking 有 1s 脉动。
  - 字幕 `.tuling-subtitle`：`left:50%; bottom:96px` 居中；`max-width: min(80%,720px)`；`padding: 10px 18px`；radius 12px；底 `--image-caption-bg`；**18px/1.5** 居中。
  - 语音 dock `.tuling-dock`：`bottom: 20px` 水平居中；`padding: 8px`；`border-radius: 999px`；底 `--image-caption-bg`；gap 10px。
    - 麦克按钮 `.tuling-mic`：min-height **44px**；`padding: 0 22px`；14px/600；radius 999px。primary 态：底 `--primary-bg` 文 `--primary-text`；on 态：底 `--accent-wash` 边 `--accent-line` 文 `--accent-text`。
    - 打断 `.tuling-stop`：min-height 44px；`padding: 0 18px`；radius 999px；14px/600；底 `--media-control-bg` 边 `--media-control-line` 文 `--media-control-text`；hover `--media-control-hover`；disabled（空闲）：`--media-control-idle-*`，字重 500。
    - 提示 `.tuling-hint`：`padding-right: 14px`；13px；`--image-text`；opacity .85。
  - 错误卡 `.tuling-error`：top/right 16px；`max-width: min(60%,520px)`；`padding: 8px 8px 8px 14px`；radius 12px；底 `--error-bg` 边 1px `--error-line` 文 `--error-text`；13px。
- **右：对话面板 `.tuling-chat`**：`background: var(--panel)`；`border: 1px solid var(--line)`；`border-radius: 16px`；flex 列。
  - 头部：`padding: 14px 12px 14px 16px`；下边框 1px `--line`；gap 10px。角色名（h2 15px/650/行高1.2）+ 下拉箭头；在线点 `.tuling-presence`（7px 圆点 `--generation-success`，thinking/speaking `--pink` 脉动；文字 12px `--text-muted`）。人设胶囊 `.tuling-persona`：min-height 28px，`padding: 0 10px`，radius 999px，12px，`--accent-text` 底 `--accent-wash`。权限胶囊 `.tuling-permission-button`：min-height 28px，`padding: 0 10px`，radius 999px，12px；confirm 态 `--accent-text`/`--accent-wash`；full 态 `--error-text`/`--error-bg`/`--error-line`。设置按钮 28px icon-button；清空按钮（28px icon-button）点击后变为 `.tuling-clear-confirm`（min-height 32px，`padding: 0 10px`，12px，`--error-text`/`--error-bg`/`--error-line`，radius 8px）。
  - 头像 `.tuling-avatar`：**32×32px** 圆形（radius 50%），`border: 1px solid var(--line)`；首字母版 14px/600 `--accent-text` 底 `--accent-wash`；同角色连发占位 `.tuling-avatar-space` 32px。
  - 消息区 `.tuling-messages`：`padding: 16px 14px 8px`；gap 4px；smooth 滚动；触底判定 80px。
  - 输入区 `.tuling-composer`：`padding: 10px 12px 12px`；gap 6px。合成器框 `.tuling-composer-box`：`padding: 6px 6px 6px 14px`；`border: 1px solid var(--line-strong)`；`border-radius: 16px`；`background: var(--canvas)`；focus-within 边框 `--accent-line`（0.15s）。textarea 14px/1.5，min 36px max 160px。右侧：语音圆钮 `.tuling-composer-mic` **36×36px** 圆形；发送 `.tuling-send` **36×36px** 圆形 primary；生成中且无文本时变 `.tuling-send.stop`（底 `--text` 文 `--panel`，图标 [Square] 12）。下方小字 11px `--text-faint`，`padding-left: 6px`。
  - 空态 `.tuling-empty`：`padding: 24px 8px`，gap 10px 居中；标题 17px/650；p 13px/1.7 `--text-muted` max-width 300px；话题按钮 `.tuling-suggestions`：min-height 32px，`padding: 0 14px`，radius 999px，13px，底 `--panel` 边 `--line-strong`；hover 边 `--accent-line` 文 `--accent-text` 底 `--accent-wash`。
  - 配置提示卡 `.tuling-setup`：`margin: auto 4px; padding: 18px`，边 1px `--accent-line`，底 `--accent-wash`，radius 12px，13px/1.6；strong 15px（display:block，margin-bottom 4px）；按钮行 gap 8px。
  - 悬浮"回到最新" `.tuling-latest`：`bottom: 104px` 居中，min-height 30px，`padding: 0 12px`，radius 999px，12px，底 `--panel` 边 `--line-strong`。
  - 缺模型横条 `.tuling-setup-bar`：sticky top -16px，`margin: -16px -14px 8px`，`padding: 8px 14px`，底 `--accent-wash`，下边框 `--accent-line`，12px。
  - 记忆提示 `.tuling-memory-intro`：`padding: 6px 6px 6px 12px`，边 1px `--line`，radius 8px，12px/1.5。记忆行 `.tuling-memory-line`：12px `--text-muted` 居中，max-width 90%。
  - 打字泡 `.tuling-bubble.typing`：`padding: 13px 14px`，三点 6×6px 圆（`--text-faint`，1s 脉动，延迟 .2s/.4s）。
  - 光标 `.tuling-caret`：2px × 1em，`--accent-text`，1s steps(2) 闪烁。

**文案（逐字）**：
- 舞台状态（`phaseLabel`）：`语音未开启`、`等待唤醒`、`聆听中`、`正在识别…`、`思考中…`、`回复中`；派生状态：`正在输入…`、`正在说话…`、`在线服务`、`本地运行`。
- Dock：`开始语音聊天`、`结束语音聊天`、`打断`；提示 `说“{唤醒词}”唤醒` / `可直接说话`；打断按钮 title：`打断当前回答` / `回答时可打断`。
- 错误卡按钮：`下载模型` / `打开设置` / 关闭（title `关闭`）。
- 头部：角色切换 title `切换角色`；菜单 `正在读取角色…`、`内置角色`、`{n} 套服装`、`在主页「角色」里新建和管理角色。`、错误 `没能切换到 {name}`；人设胶囊 title `更换角色卡`；设置按钮 `对话设置`；清空 `清空聊天记录` → `确定清空？`。
- 空态：`{greeting || `你好，我是${who.name}`}`、`今天是「{人设}」的我。`、`输入消息、选择话题，或开启语音聊天。`；话题：`讲个冷笑话`、`今天有点累，陪我聊聊`、`你最喜欢什么？`（+ 前两个自定义动作标签）。
- 配置卡：`尚未配置对话模型` / `语音聊天尚未就绪`；`选择一种方式即可开始聊天。` / `文字聊天可正常使用。语音聊天还需要：{项}。`；按钮 `下载本地模型`、`自己配置在线服务`；`本地运行需要下载：{项}`。
- 配置横条：`尚未配置对话模型。` / `语音聊天还缺 {n} 个模型。` + `下载本地模型`、`自己配置在线服务`。
- 缺项名称：`对话模型`、`语音识别模型`、`断句模型`、`唤醒词模型`、`语音合成模型`。
- 合成器：placeholder `和{名字}说点什么…`；aria `输入消息`；底部 `Enter 发送 · Shift+Enter 换行`；发送 aria `发送` / `停止回答`；语音 aria `语音聊天` / `结束语音`。
- 其他：`回到最新`、`复制`/`已复制`（复制这条消息）、时间分隔 `今天 HH:MM` / `昨天 HH:MM` / `{M}月{D}日 HH:MM`；加载页 `正在加载…`。

### 3.2 设置 → 模型（`SettingsPage section='models'` + `ModelGuide`）★最高优先

**布局**：
- `.settings-page`：grid `260px minmax(0,1fr)`，`height:100%`，`background: var(--canvas)`。
- 左导航 `.settings-nav`：`padding: 28px 16px`，右边框 1px `--line`，gap 4px；h1 `设置` 22px/650，`margin: 0 8px 18px`；按钮 min-height 56px，`padding: 10px 12px`，gap 12px，radius 12px；strong 14px/600，small 12px `--text-muted`；active：`background: var(--accent-wash)`，标题与图标 `--accent-text`。
- 右内容 `.settings-content`：`padding: 32px 40px 48px`；section `max-width: 760px`，flex 列 gap 18px。
  - 头部：h2 `模型` 22px/650；p 13px/1.6 `--text-muted`，`margin: 6px 0 0`。
  - 卡片 `.settings-card`：`padding: 20px 22px`，1px `--line`，radius 16px，底 `--panel`。
- **ModelGuide**（`.model-guide`，gap 12px）：
  - 头 `.model-guide-head`：`padding-bottom: 14px`，下边框 1px `--line`，gap 10px；strong 15px（`{n} / {m} 已就绪` / `正在检查…`）；硬件行 `.model-guide-hw` 13px `--text-muted`（[Cpu] 13）；右侧按钮 `打开模型文件夹`（[FolderOpen] 15）、`重新检测`（[RefreshCw] 15）。
  - **一键下载卡 `.model-download`**：`padding: 14px 16px`，`border: 1px solid var(--accent-text)`，radius 12px，`background: var(--accent-wash)`，flex 列 gap 10px。主行 gap 12px：[Download] 18（`--accent-text`）、文案块（strong 15px；small 13px/1.5 `--text-secondary`）、按钮（primary，14px 图标 + 12px 字）。进度条 `width:100%; height:6px`。警告行 `.model-download-warn` 13px `--warning`。完成态 `.model-download.done`：边 `--line` 底 `--field`，图标 `--blue-text`。
  - 手动区 `<details class="model-guide-manual">`：summary 13px `--text-secondary`，`padding: 6px 0`。
  - 拖放区 `.model-guide-drop`：`padding: 22px 16px`，`border: 1.5px dashed var(--line-strong)`，radius 12px，居中，gap 6px，12px `--text-muted`；strong 14px/500 `--text`；拖入高亮 `.over`：边 `--accent-text` 底 `--accent-wash`。
  - 条目 `.model-guide-item`（见 §2.4）。
  - 底注 `.model-guide-dir`：12px `--text-muted`，`margin: 10px 0 0`。
- **H3 折叠卡** `<details class="settings-card settings-more">`：summary `更多：本地视频生成 · MiniMax H3`（15px/600）。内部：
  - 运行条 `.generation-runtime`：`padding: 0 12px`，`background: var(--editor-panel-footer)`，下边框 1px `--line`，min-width 0；7×7px 状态方块（pending `--generation-pending`、ready `--generation-success`、error `--error-text`、busy `--pink`）；strong 12px/550；span 11px `--text-faint`；按钮 11px/min-height 27px；底部 2px 进度线 `--pink`（width 0.2s linear）。
  - 组件面板 `.generation-setup`：上边框 1px `--line-strong`，底 `--editor-panel-footer`；头 `.setup-engine` 区 min-height 54px，`padding: 9px 12px`，网格 `18px 1fr 18px` gap 8px；`.setup-progress` 网格（progress 4px，accent `--pink`）；`.setup-license`（13×13px 复选 + 11px/1.7 许可说明，底 `--editor-control`）；`.setup-profiles` 每行 min-height 60px，`padding: 9px 12px`，网格 `18px 1fr auto`；`.setup-note` 11px/1.75 `--text-muted`。
  - 工作流包 `.generation-package`：`padding: 13px`，上边框 1px `--line-strong`；select 高 30px，底 `--editor-control`，边 `--editor-control-line`，11px。

**文案（逐字）**：
- 导航（label/hint）：`运行方式`/`本地或自定义在线`、`语音与设备`/`麦克风、扬声器、唤醒词`、`悬浮球`/`桌面悬浮球与打开游戏`、`模型`/`下载哪些模型、放在哪里`、`外观`/`浅色、深色或跟随系统`、`关于与诊断`/`版本、运行状态和日志`；标题 `设置`；异常点 aria `有需要处理的问题`。
- 本页头部：`模型`；`本地运行所需的模型。导入模型包可一次完成配置，也可按清单逐项下载。模型包：语音（约 6.5 GB）、对话与语音（约 27 GB）、本地视频生成 H3、全部模型；后两者仅适用于 x64 + NVIDIA。`
- ModelGuide 头：`{n} / {m} 已就绪` / `正在检查…`；`本机：{gpu} · {vram} GB 显存` / `本机：未检测到可用显卡` + ` · {ram} GB 内存`；`打开模型文件夹`、`重新检测`。
- 一键下载：`一键下载本地模型` / `正在下载` / `已暂停` / `有几项没下好`；主按钮 `开始下载` / `继续下载` / `重试` / `暂停`；行 `对话、听懂你说话、TA 的声音、备用声音、生图` → `… · 共 {大小} · {时长} · 存到模型文件夹 · 生图模型仅限个人非商业使用`；运行中 `正在检查{X}模型` / `正在装好{X}模型` / `{done} / {total} · 还要{时长}` / `正在连接…`；完成 `本地模型都装好了`；空间不足 `磁盘空间不够：模型所在磁盘只剩 {x}，还要 {y}`。
- 手动区：summary `自己下载、拖入文件（已经下好了文件时用）`；拖放区 `拖入模型包或已下载的文件`、`无需解压，将自动识别并放到对应位置。模型包也可拖到窗口任意位置。`、按钮 `导入模型包…`；导入中 `{stage}` + `{name}`。
- 导入结果：`已导入：{名}`、`本地视频生成（MiniMax H3）已导入，在“AI 创作”中同意许可后即可使用。`、`未导入 {名}：{原因}`。
- 条目（`modelNames`/用途/文件/大小/许可）：`对话模型`（`本地模式下生成角色的回复。`；Qwen3.6-35B-A3B-UD-Q4_K_M.gguf 约 22 GB / Qwen3.5-9B-Q4_K_M.gguf 约 5.7 GB / Qwen3.5-4B-Q4_K_M.gguf 约 2.7 GB，按显存 ≥20 / ≥8 / 其他 选择）；`语音识别`（`将语音转写为文字（Fun-ASR-Nano）。`，sherpa-onnx-funasr-nano-2025-12-30.tar.bz2 约 1.3 GB）；`语音端点检测`（`判断一句话的开始与结束（Silero VAD）。`，silero_vad.onnx 约 0.6 MB，MIT）；`唤醒词`（`识别“图零零”等唤醒词。`，sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01.tar.bz2 约 31 MB）；`角色语音`（`以角色音色合成语音（Qwen3-TTS 声音克隆，需要显卡）。`，两个 gguf，约 2.3 GB）；`备用语音`（`未放置角色语音或没有显卡时，使用通用女声朗读。`，vits-melo-tts-zh_en.tar.bz2 约 160 MB，MIT）；`生图模型`（`本地画人设图、换装、头像（Qwen-Image-2.1 Turbo）。`，四文件共约 11 GB，Qwen Research License）。
- 条目徽标：`已就绪` / `未就绪`；使用中 `正在使用：{模型}`；字段 `文件`、`大小`、`许可`；链接 `ModelScope 下载`、`Hugging Face`、`官方发布页`；底注 `模型文件夹：软件数据 / models`。
- H3 区：summary `更多：本地视频生成 · MiniMax H3`；`共享本地模型`、`Qwen3.8 · 文字与视觉理解`（或托管模型名）；按钮 `检查`/`继续下载`/`重试下载`/`下载模型`/`暂停下载`/`正在暂停…`；状态 `使用中`/`安装中`/`正在暂停`；`本地生成组件`、`引擎已安装`/`按需下载`、`独立运行时 · 可替换`；许可 `我已阅读并接受 MiniMax H3 社区许可及使用限制，确认仅在许可地区使用`、`查看许可`；配置行 `首尾帧 / 文生视频`、`全参考生成`（`已校验`/`已下载 x`/`尚未下载`；按钮 `启用`/`继续`/`安装`，`可用`）；`MiniMax H3 · 模型、ComfyUI 与工作流分别存放，可单独升级或替换。大文件优先使用国内与亚洲镜像。`；`工作流包`、`选择生成包`、`尚未安装`、`更换工作流不会改变画布项目。`

### 3.3 设置 → 运行方式（`section='companion'` + `TulingSettings part='way'`）

**布局**：同设置页栅格。section 头：h2 `运行方式`；p `选择本地或自定义在线，修改即时生效。` 卡片内 `.tuling-settings`（flex 列 gap 26px）。
- 标题行 `.tuling-way-title`（h3 15px/600）+ 右侧 text-button `重新运行配置向导`（[RotateCcw] 13）。
- **方式选择 `.settings-choices.two`**（2 列 grid，gap 12px）：按钮 flex 列，`min-height: 96px`（settings-choices 默认；.two 两列），radius 12px，边 1px `--line`；图标 22；strong 15px；small 12px `--text-muted`；选中：边 `--accent-line` 底 `--accent-wash` 文 `--accent-text`。选项：`本地`（`在本机运行，不联网，无使用费用；需下载模型`，[Cpu]）/ `自定义在线`（`使用自己的在线服务，需自行申请 API Key`，[Cloud]）；推荐徽标 `.tuling-way-badge`。
- 本地态：`.model-summary`（grid `20px 1fr auto`，`padding: 14px 16px`，1px `--line`，radius 12px，底 `--field`）：strong 14px/600 `本地模型 {n} / {m} 已就绪`；small 12px `未就绪：{名}` / `对话、语音识别与语音合成均在本机运行`；按钮 `下载与导入` / `管理模型` + [ArrowRight]。
- 在线态：`.tuling-quick-online`。服务商单选 `.tuling-provider-choices`（2 列）：`硅基流动（推荐）`（`国内可用 · 一个 Key 覆盖对话与语音`）、`OpenAI`（`需可访问 OpenAI · 一个 Key 覆盖对话与语音`）。Key 表单 `.tuling-quick-key`：label `API Key`（[KeyRound] 14），placeholder `API Key` / `已保存（输入新值以替换）`；链接 `去{服务商}拿 Key`；按钮 `一键配好并测试` / `重新测试` / `正在配置…`。说明 `将配置：对话 {model} · 语音识别 {asr} · 语音合成 {tts}。按服务商标准计费。`；步骤条 `.tuling-quick-steps`（`对话`/`TA 的声音`/`听懂你说话`；`等待`/`测试中…`/`能回答了`/`正在念一句试听`/`识别出：{…}`）。
- 高级 `<details class="settings-more tuling-advanced">`：summary `高级：分别设置对话、语音识别与语音合成`；`对话` 两选项 `本地`（`在本机运行，不联网，无使用费用` / `需先放置本地对话模型`）、`在线`（`使用已添加的在线模型` / `需先在下方添加在线模型`）；`使用的在线模型` 下拉；在线模型列表（`测试`、删除、`添加在线模型`、`已保存 Key`/`未填写 Key`）；表单（`服务`/`名称`/`接口地址`/`模型`/`API Key`，按钮 `保存`/`取消`，placeholder `例如：我的模型`、`https://…/v1`、`模型名称`、`API Key（加密保存在本机）`）；`对话、语音识别与语音合成均使用在线服务。`
- 权限区：h3 `TA 能做多少事`；note `让 TA 帮你操作电脑时，要不要先问你。每个角色各自设置，这里改的是当前角色。`；选项（`tulingPermissions`）：`只聊天`/`只陪你聊天，不碰电脑`、`每次先问我`/`换壁纸、开游戏、整理文件前先问你`、`放手做`/`按你的话直接去做，不再询问`（按钮组 `.tuling-personas`：3 列 grid gap 10px，min-height 72px，`padding: 12px 14px`，radius 12px；strong 14px，small 12px）；本地模式下提示 `本地模式仅支持对话；操作电脑需使用自定义在线。`
- 读取中 `正在读取设置…`；错误提示 `.settings-notice` 13px。

### 3.4 衣橱 / 角色主页（page='tuling'，`DesktopLibrary` + `character-wardrobe` + `wardrobe-hub`）

**布局**：
- 页面 `.character-library`：`height:100%; min-height:510px`。showroom `.character-showroom`：相对定位；**抽屉宽 `--wardrobe-drawer-width: 350px`**（≥1450px 窗口 360px；≤1180px 304px；对应 `--wardrobe-reserved` 预留同值）。
- 舞台 `.character-stage-room`：铺满，`background: var(--wardrobe-room)`（默认 rose 深色 `#28242c`），换色过渡 background-color 0.5s。
  - 说明区 `.character-stage-description`：left/top **28px**（≤1180：22px）；h2 **30px/1.25/500/-0.5px**（≤1180：26px）；上方 span 11px `--text-muted`；p 11px/1.7 `--text-secondary`。
  - 人物视口 `.character-stage-viewport`：`inset: 126px 0 82px`（低高度屏 114/78）；canvas 铺满。
  - 打开衣橱按钮 `.wardrobe-drawer-toggle`：top/right **26px**，高 30px，gap 8px，12px，text-button。
  - 底部 peek `.character-content-peek`：top 51px、right 28px、高 30px（hub 覆盖；抽屉开时 right = 350+28px），按钮 `本套内容` + [ArrowRight] 14。
  - **应用 dock `.wardrobe-desktop-action`**：bottom **28px** 水平居中，`width: calc(100% - 60px)`（≤1180：-44px），`max-width: 470px`，grid `minmax(0,1fr) 140px`（≤1180：126px）gap 18px（≤1180：14px）。屏幕选择行 `.wardrobe-desktop-target` 高 42px，下边框 1px `var(--wardrobe-control-line)`，select 11px。**设为桌面按钮** `.wardrobe-set-desktop`：min-height **42px**，`border-radius: 7px`，`padding-inline: 14px`，13px/600，底 `var(--wardrobe-apply-bg)`(#b93862) 文 `--wardrobe-apply-ink`；hover 底 `--wardrobe-apply-hover)`(#a62d55) + `translateY(-2px)`（0.18s ease）；已应用 `data-applied`：底 `--accent-wash` 文 `--accent-text`。
- **抽屉 `.wardrobe-rail`**：贴右，宽 350px，`background: var(--panel)`，左边框 1px `--line`；开合 `transform: translateX(...)` 0.4s cubic-bezier(.2,.8,.2,1)。
  - 头 `.wardrobe-rail-header`：高 **66px**，`padding: 0 20px`（≥1450：24px；≤1180：18px），gap 5px，下边框 1px `--line`。tab `衣橱`/`本套内容`（13px，选中 2px 粉底线）；搜索按钮 28×30px（带 4×4px 粉点）；`收起侧栏` 按钮。
  - 筛选行 `.wardrobe-filter-slot`：高 **48px**（hub 覆盖 60px）；`全部系列` 下拉（≤135px，11px）、`{n} 套装扮`（11px）、`添加`（text-button 11px `--accent-text`）；搜索 placeholder `搜索装扮或系列`。
  - 装扮网格 `.wardrobe-grid`：**3 列 × 3 行**，`gap: 15px 11px`（hub）；每格 `.wardrobe-art` 底 `var(--wardrobe-room)`，人物 `.wardrobe-figure` 宽 `min(100cqw-14px, (100cqh-20px)*.44)`，aspect .44；hover `translateY(-3px)`（0.2s ease）；选中格底部 2px `--pink` 条 + 名称 `--accent-text`（12px/500）；收藏钮 25×25px（top/right 3px，hover 显示）。
  - 分页 `.wardrobe-pagination`：高 **40px**，`padding-top: 7px`；11px；页码按钮 min-width 22px，当前页 `--accent-text`/`--accent-wash`。
  - 底部活动入口 `.wardrobe-shortcuts`：高 **125px**，`padding: 15px 20px 18px`，2 列 gap 10px，上边框 1px `--line`。入口卡 `.wardrobe-portal`：高 **91px**，`border-radius: 12px 15px 11px 13px`，图 object-position 62% 27%，渐变遮罩 `--wardrobe-portal-veil`；标题 14px/600、副题 9px（`--wardrobe-portal-ink`）；hover `translateY(-3px)` + 边 `--accent-line` + 图 scale(1.045)。
  - 本套内容面板 `.character-content`：分组切换 `.character-content-groups`（`桌面形象`/`聊天形象`，28px 高胶囊组）；标题行高 64px（strong 18px/500）+ `添加视频`/`管理`；tab 行高 44px（`日常壁纸`/`互动演出` + 计数）；条目 `.character-content-item` min-height **70px**，`padding: 8px`，gap 10px，缩略图 **64×42px**；选中 `.character-selection`（min-height 174px）+ `已选择`/`预览`/`加入播放列表`/`已在播放列表`/`编辑演出`。
  - 活动面板（音乐/游戏）`.wardrobe-activity`：进入动画 0.25s ease-out；头 `.wardrobe-activity-heading` 高 **66px**（低高度 56px），`padding: 0 20px`；海报 `.wardrobe-activity-poster` 高 **139px**（低高度 117px），radius 11px，标题 18px/600 bottom 13px left 13px；正文 `.wardrobe-activity-body` `padding: 18px 20px`。

**文案（逐字）**：
- showroom aria：`图零零角色主页 · {装扮名}`；`打开衣橱`；`本套内容`；dock aria `装扮桌面设置`、`装扮展示屏幕`、`将本套日常设为桌面`；按钮 `设为桌面`/`正在设为桌面…`/`已设为桌面`；说明 `当前正在播放这套装扮的日常。`/`将本套 {n} 个日常加入播放列表，替换原来的日常。`/`首次启动，正在准备内置日常（{n}%），几分钟后就能设为桌面。`/`这套装扮暂无日常，当前桌面保持不变。`；屏幕选项 `主屏幕`/`屏幕 {i}`/`全部屏幕 · 同步播放`/`屏幕已断开`。
- 抽屉：`衣橱`、`本套内容`；`搜索装扮或系列`（aria `搜索装扮`）、`搜索本套内容`（aria `搜索桌面内容`）；`全部系列`、`{名称}系列`、`{n} 套装扮`、`添加`（title `用一张图片添加自己的装扮`）；空态 `没有符合条件的装扮`、`试试其他关键词或系列。`、`清除筛选`；分页 aria `衣橱分页`/`上一页装扮`/`下一页装扮`/`第 {n} 页装扮`；`收起侧栏`。
- 本套内容：`桌面形象`/`聊天形象`；`添加视频`（title `从素材库或电脑选择视频，加入本套日常`）、`管理`（title `管理内容`）；tab `日常壁纸`/`互动演出`；条目副文 `使用中`/`{s} 秒 · 互动`/`静态壁纸`/`动态 · 循环播放`；空态 `暂无日常壁纸`/`暂无互动演出`、`添加电脑里的视频，或分配已有素材。`/`为这套装扮分配已有素材或作品。`、`添加视频`、`管理内容`、`没有找到相关内容`、`试试其他关键词。`、`清除搜索`；选择区 `已选择`、`预览`、`加入播放列表`/`已在播放列表`、`编辑演出`；聊天形象 fallback `图零零内置的聊天视频`/`{名}通用的待机视频`/`这套服装的立绘`；`原来的待机视频已被删除。`、`不用了`、`设为聊天形象`。
- 活动入口：`听首歌`（`桌面跟着节奏动`）、`玩个小游戏`（`和图零零猜拳`）；aria `和图零零一起`。
- 音乐活动：`衣橱`（返回）、`听首歌`；`当前桌面`、`{装扮名}`/`尚未启用图零零桌面`；`播放音乐时提醒我`；`播放电脑里的音乐，图零零打碟，桌面图标跟着节奏弹跳。退出后回到原来的日常。`；`音乐模式正在准备，请稍后再试。`；`系统声音暂不可用，正在等待音频设备。`+`复制诊断`。
- 游戏活动：`石头剪刀布`、`装扮专属`；`在桌面和图零零玩一局。视频铺满屏幕，点击悬浮选项出拳，也可以按 1 / 2 / 3。`；步骤 `选择手势 → 一起出拳 → 揭晓结果`；`先选择一套装扮，点击「设为桌面」，就可以开始了。`；`正在等待桌面播放器就绪。`；`当前演出结束后就可以开始。`；`Esc 退出，恢复原来的日常。` / `跟随当前桌面服装，赢、输和平局都有专属演出；桌面是自己角色的服装时，由图零零出演。`
- 壁纸模式页头（desktop-library）：h1 `{我的壁纸|图零零}` + 粉点；`静态画面、动态影像，按你的节奏播放。`；`正在使用`/`未启用`；tab `全部`/`动态壁纸`/`静态壁纸`/`AI 生成`；搜索 placeholder `搜索内容`；卡片角标 `互动演出`/`动态`/`静态`/`使用中`；`加入播放列表`/`已在播放列表`、`设为桌面`/`播放演出`；空态 `还没有内容`/`没有找到相关内容`、`点击右上角“导入壁纸”，添加图片或视频。`。

### 3.5 演出编辑器（时间线，page='editor'，`Editor` + `editor.css`）

**布局**：
- `.editor-workspace` 为 workspace 区 flex 列；`.sequence-editor` 基础字号 13px，按钮 min-height 30px/`padding: 5px 8px`/12px；输入 32px/13px/`padding: 5px 8px`，边 `--editor-control-line` 底 `--editor-control`。
- **三栏 `.sequence-workspace`**：`grid-template-columns: 288px minmax(0,1fr) 280px`，gap **1px**（缝线 `--line-strong`）；≥1500px 窗口 320/304；≤1120px 240/240。
  - 左：素材库 `.sequence-library`（头部 `.library-tabs` 高 44px 底 `--editor-panel-header`；内容 `padding: 16px 12px`）。动作工具格 `.action-tool-grid` 2 列 gap 8px；`.action-tool` 高 **66px**，`padding: 7px 2px`，gap 7px，底 `--field` 边 `--editor-control-line`；hover 底 `--hover` 边 `--blue-text`。分类条 `.action-categories`（`图标/力场/窗口/桌面/鼠标`）。
  - 中：预览 `.sequence-preview`（中性深色岛，见 §1.1 末）：头 `.preview-heading` 高 44px；工具行 `.range-context` 高 42px；舞台 `.sequence-stage` 棋盘格 `repeating-conic-gradient(--preview-checker-a 0 25%, --preview-checker-b 0 50%) 0/18px 18px`；控制条 `.sequence-preview-controls` 高 48px，`margin: 8px -12px 0`，`padding: 0 12px`，底 `--panel`；时间输入 65×28px 右对齐。区域框 `.region-box`：1px dashed `--pink` 底 `--region-wash`；手柄 12×12px 底 `--pink` 边 `--accent-ink`。窗口示意 `.preview-event-window`：头部 22px 底 `--editor-panel-header`。
  - 右：属性面板 `.sequence-inspector`（头 `.panel-title` 高 44px；内容 `padding: 16px`；`--inspector-pad:16px`）。字段 `.editor-field` gap 7px 12px `--text-secondary`；分组 `.inspector-group` `margin: 20px 0 0; padding: 16px 0 0; border-top: 1px solid var(--line-strong)`；三选 `.effect-strength`（`标准`/`柔和`/`强烈`）；底部 `.inspector-footer` 高 44px 底 `--editor-panel-footer`。
- **时间线 `.sequence-timeline`**（底部，高度可拖拽 `.panel-resizer` 7px）：
  - 头 `.sequence-timeline-heading`：高 **42px**，`padding: 0 14px`，底 `--editor-panel-header`，下边框 `--line-strong`；strong 13px/550。
  - 轨道标签列 `.track-labels`：宽 **148px**，sticky 左，底 `--editor-panel-header`，右边框 `--line-strong`；行高 **42px**（首行 34px，11px）；轨道点 `.track-dot` 4×12px（windows `--blue`、animation `--pink`、icons `--track-marker`）。
  - 刻度 `.sequence-ruler`：高 **34px**，底 `--editor-panel-footer`，11px `tabular-nums`。
  - 轨道行 `.sequence-track`/`.sequence-video-track`：高 **42px**；剪辑 `.sequence-clip` 上下各 6px，min-width 14px，`padding: 2px 7px`，`border-left: 2px solid var(--blue)`（动画 `--pink`），底/边/文字用 `--track-*` 三组配色；选中 `outline: 2px solid var(--selected-outline); outline-offset: 1px`；右缘拖拽 `.clip-resize` 10px 宽 `--track-motion-grip`。瞬时事件 `.instant-event`：9×9px 菱形 `.event-diamond`（rotate 45°）。
  - 播放头 `.sequence-playhead`：15px 宽把手，1px `--pink` 竖线，顶部三角（border 5px，top 9px `--pink`）。
  - 帮助条 `.timeline-help`：高 26px，11px `--text-muted`。
  - 栅格线 `.track-lanes`：`repeating-linear-gradient(90deg, transparent, transparent calc(10% - 1px), var(--grid) calc(10% - 1px), var(--grid) 10%)`。

**文案（逐字）**：
- 头部：项目名输入（aria `演出名称`）；`保存草稿 · Ctrl+S`（文案为保存状态）；`作品库`（返回，aria `返回演出库`）；`撤销 Ctrl+Z`、`重做 Ctrl+Shift+Z`、`发布`。
- 发布结果：`v{n} 已发布，可以在桌面播放这版演出。` + `播放演出`、关闭。
- 预览区：`演出预览`（title `仅预览，不操作真实桌面`）；`主屏幕`/`全部屏幕`；`录制鼠标`/`完成录制`；`查看`、`编辑目标`；`时间线暂无视频`、`从素材库选择`；控件 `回到开始`、`播放预览`/`暂停预览`（title `播放全部 / 暂停 · 空格`）、`所选`（title `播放所选动作`）、`刷新图标`（title `刷新桌面图标与任务栏快照`）；窗口示意 `此电脑`、`— □ ×`、`此电脑 · 窗口示意`。
- 时间线头：`时间线`、`{n} 个动作`、`吸附`（title `吸附到动作边界与播放头 · S 开关 · Alt 暂时关闭`）、`自动衔接`（title `视频增删裁剪时，后续片段与关联动作一起移动`）、`适合窗口`、缩放 `1×/2×/4×/8×`。
- 轨道区：`轨道 / 秒`、`背景视频`、`＋ 添加轨道`、`＋ 拖放动作到这里，自动创建轨道`、锁定/解锁 title `锁定轨道 · 仅防止编辑`/`解锁轨道`；帮助 `单击选中 · 双击定位 · 拖动片段移动 · Esc 取消拖动`、`◆ 瞬时动作　 ┄ 物理运动继续`；结束线 title `演出结束；右侧为空白编辑区，不会播放`。
- 动作名（`actionNames`）：`区域力场`、`鼠标操作`、`显示桌面`、`恢复窗口`、`隐藏桌面图标`、`显示桌面图标`、`图标掉落`、`打开此电脑`、`关闭此电脑`、`移动 / 缩放窗口`、`最小化此电脑`、`最大化此电脑`、`还原此电脑`。
- 运动预设（`motionPresets`）：`经典掉落`、`自由落体`、`向外炸开`、`冲击震落`、`横风吹散`、`失重漂浮`、`自定义物理`。
- 库面板：tab `动作`/`素材`/`对象`；分类 `图标`/`力场`/`窗口`/`桌面`/`鼠标`；工具 `向外炸开`/`自由下落`/`轻盈漂浮`/`自定义`；`图标动画`、`区域力场`；素材 `视频素材 · {n}`、`搜索视频名称`、`拖入视频轨道，或双击添加到末尾`、`选择一个视频`、`添加到末尾`、`导入视频`、`没有匹配的视频`；对象 `剧本中的对象`、`先从动作库添加动作，这里会显示它们操作的对象。`
- 属性面板：`动作属性`/`演出设置`；`动作开始时间`、`时间关联`（`整场时间 · 固定位置`、`{i}. {视频} · 跟随画面`）；`复制动作`、`删除动作`；`轨道已锁定，请在时间线解锁后修改。`；`时序与目标范围`、`运动质感`、`出场顺序`、`运动效果`、`标准`/`柔和`/`强烈`、`运动结束后`（`离开画面`/`留在底部`）、`自定义物理参数`、`发射方式`（`定向`/`中心放射`/`左右冲击`）、`换一组散布与旋转`、`时间与视频关联`、`轨道设置`、`所在轨道`、`＋ 新建独立轨道`；`演出总时长`、`收尾时间`、`无视频时的画面`（`保持上一段末帧`/`黑场`）、`画面适配`（`铺满主屏幕`/`完整显示画面`）；`目标位置与尺寸 · 相对主屏工作区（%）`（`左边`/`上边`/`宽度`/`高度`）、`窗口移动时长`、`移动方式`（`平滑起停`/`匀速移动`）。
- 状态条：`复制诊断`、`关闭编辑提示`；发布中 `仅预览 · 不操作桌面`（底栏）。

### 3.6 AI 创作画布（page='generation'，`GenerationCanvas` + `generation.css`）

**布局**：
- 舞台 `.generation-stage`/React Flow：`background: var(--generation-canvas)`；栅格点 `--generation-grid`；边 1.25px `--generation-edge`（选中/相关 2px `--generation-handle`）。
- **节点 `.generation-node`：宽 240px**（studio 覆盖 generation.css 的 224px）；引用/提示节点宽 184px（`-prompt/-image-reference/-video-reference/-audio-reference`）；输出 208px。头 `height: 28px`，12px/500 `--text-secondary`；节点名输入 26px 高 12px/500。节点体 `.canvas-node-body`：`background: var(--generation-node)`，1px `--line`；选中边 `--generation-handle` + 右下 5×5px 补角。媒体区 16/9；文本区 `.canvas-text-content` 高 **96px**（studio），`padding: 13px 14px`，12px/1.85。底栏 footer 高 24px 11px。进度条 3px 底 `--field` 值 `--pink`。句柄：左 7×7px 方（1px `--generation-edge` 底 `--generation-canvas`），右 14×14px 带 [Plus] 图标；hover/valid 边 `--generation-handle` 底 `--accent-wash` 文 `--accent-text`。
- **生成合成器 `.canvas-composer`：宽 480px**（≤1160px 460px；max-width calc(100vw-200px)），`padding: 14px 16px`，gap 12px（带 composer-mode 时 gap 8px），底 `--panel` 边 1px `--line-strong`；focus-within 边 `--accent-line`。textarea 高 **76px**（带 mode 时 84px），13px/1.8。引用缩略 `.canvas-reference` 64×64px；添加钮 `.reference-add-tools button` 64×64px 1px dashed。底行 `.canvas-composer-bottom`：`grid: 1fr auto`，上边框 1px `--line`，`padding-top: 8px`；提交 `.canvas-submit` 90×32px 12px；生成小钮 `.canvas-generate` **28×28px** 圆角（radius 0/控件 8px），底 `--pink` 文 `--accent-ink`（studio：底 `--primary-bg` 文 `--primary-text`）。
- 工具条 `.canvas-toolbar`：`margin: 16px 20px`（studio）；按钮 28×28px；添加钮 `.canvas-add` 底 `--primary-bg` 文 `--primary-text`；分隔 1×15px `--line`。
- 添加菜单 `.canvas-add-menu`：宽 200px，`padding: 5px`，底 `--panel` 边 `--line-strong`；按钮 min-height 34px/`padding: 6px 9px`/12px。
- 连接工具 `.canvas-connection-tools`：top 62px 居中，`padding: 3px 7px`，11px；按钮 `--accent-text`。
- 项目列表 `.generation-project-list`（侧栏 portal）：`.studio-nav-heading` 高 32px 11px `--text-faint`。
- 画布帮助 `.canvas-help dl`：`padding: 8px 24px 24px`；条目 `padding: 12px 0` 下边框 `--line`；dt 13px/500；dd 12px/1.8 `--text-secondary`。

**文案（逐字）**：
- 头部：项目名（aria `项目名称`）；保存状态按钮（title `项目保存在本机`）；侧栏 `项目`、`新建 AI 创作项目`、`未命名作品`。
- 工具条 aria：`添加节点`、`选择与框选`、`平移画布`、`撤销画布操作`、`重做画布操作`、`显示连线`、`画布操作帮助`。
- 添加菜单：`添加到画布`/`连接到新节点`；项 `视频生成`、`文字输入`、`图片参考`、`视频参考`、`音频参考`（labels）。
- 节点：placeholder `描述人物、动作和镜头`（文字节点）/`描述你想生成的画面，已连接的素材会自动作为参考…`（ref2va）/`描述画面、人物动作和镜头运动…`；header `文字输入` + `连接后作为动作描述`；`视频生成` + `高级`；`添加参考`/`首帧`/`尾帧`；`{n} 个参考`；`可添加参考，或直接描述画面`；`生成失败`；`取消`/`取消中`；`生成视频`/`配置本地生成`；`本次输入已锁定`；工具 `变体`、`预览`/`预览与版本`、`做成演出`、`删除所选节点`；`素材预览失败`、`复制诊断`。
- 帮助弹窗 `画布操作`：`添加素材或生成节点 — 点击左下角 +，或双击 / 右键点击空白处。`、`连接参考 — 拖动节点右侧 + 到生成节点。按住 Shift 多选后，可从共同选框一次连接多个素材。`、`移动与缩放 — 按住空格拖动画布；滚轮平移，右下角调整缩放或显示全部节点。`、`编辑与结果 — 选中节点后直接编辑名称、参考和描述；预览与版本中可查看历史结果。查看旧版不会修改下游引用。`、`撤销 — Ctrl + Z 撤销，Ctrl + Shift + Z 重做。`
- 删除确认 `删除生成中的节点`：`删除前需要停止这些节点的生成任务。已完成的素材和其他节点将保留。`、`正在等待引擎清理，完成后删除节点…`、`返回`、`取消任务并删除`。
- 缩放控件 aria：`缩小画布`/`放大画布`/`适应全部节点`；连接工具 `素材引用`/`断开`；状态条 `复制画布诊断`/`关闭画布提示`。

### 3.7 配置向导（`SetupWizard`，全窗）

**布局**（`setup-wizard.css`）：
- 根 `.setup-wizard`：grid 行 `44px minmax(0,1fr) auto`，`height:100%`（不用 100vh，跟随窗口缩放）。
- 顶栏 `.setup-head`：可拖拽；`padding-left: max(20px, env(titlebar-area-x))`；wordmark 16px/-0.3px + 图标 24×24。
- 步骤条 `.setup-steps`：li 13px `--text-muted`；步进符 28×1px `--line-strong`；步标 `.setup-step-mark` **22×22px** 圆形（1px 边，12px 数字）；当前步：文字 `--text`/600，步标边 `--accent-line` 底 `--accent-wash` 文 `--accent-text`；完成步标边 `--accent-line` 文 `--accent-text`。
- 主体 `.setup-body`：`padding: 40px 32px 48px`（≤860px：28px 20px 36px）；卡 `.setup-card` `max-width: 760px` 居中，gap 20px；h1 24px/650；p 14px/1.7 `--text-muted`（margin 8px 0 0）。
- 硬件行 `.setup-hw`：13px `--text-muted`。
- 汇总 `.setup-summary`：grid `max-content 1fr`，gap 12px 28px，`padding: 18px`，1px `--line`，radius 12px，底 `--panel`，14px。
- 底栏 `.setup-foot`：`padding: 14px 32px`，上边框 1px `--line`，底 `--panel`；按钮 `min-width: 96px` 居中。
- 角色选择 `.setup-character-choice`：2 列 grid gap 12px，按钮 min-height 72px 15px。

**文案（逐字）**：
- 步骤名：`运行方式`、`模型与服务`、`音频设备`、`你的角色`、`完成`。
- 运行方式步：`欢迎使用 TooDesktop`；`选择角色的运行方式，之后可在“设置 → 运行方式”中更改。`；`本机：{gpu} · {vram} GB 显存`/`未检测到可用显卡`+` · {ram} GB 内存`。
- 模型与服务步（本地）：`准备本地模型`；`点「开始下载」会自动下载并装好需要的模型，不用自己找文件。没下完也可以先往下走，以后在“设置 → 模型”里继续。`（在线）：`连接在线服务`；`选择服务商并填写 API Key，将同时配置对话、语音识别与语音合成。`
- 音频设备步：`音频设备`；`选择语音聊天与悬浮球使用的麦克风和扬声器。`（设备控件文案见设置→语音与设备：`麦克风`（`语音聊天与悬浮球`）、`扬声器`（`角色语音输出`）、`跟随系统默认`、`（已拔出）`、`测试麦克风`/`停止测试`/`正在监听`、`播放测试音`）。
- 你的角色步：`你的角色`；`TooDesktop 的聊天、桌面和声音都属于一个角色。你可以创建自己的角色，也可以先使用默认角色图零零，以后在主页角色栏点「新建角色」再创建。`；按钮 `创建我的角色`、`先用图零零`；创建向导页 `创建你的角色`。
- 完成步：`配置完成`；`确认以下配置。所有项目均可在“设置”中修改。`；`称呼`（`TA 怎么叫你，可以不填`，placeholder `比如：小明`）；汇总字段 `运行方式`、`当前角色`、`对话`、`语音识别`、`语音合成`、`本地模型`、`麦克风`、`扬声器`；值 `本地模型`/`本地模型（未就绪）`/`在线`、`本地`、`系统默认`、`已就绪 {n} / {m}`。
- 底栏：`跳过，稍后设置`、`上一步`、`下一步`、`开始使用`；`可以先跳过，之后在 设置 → 运行方式 里配置`。

### 3.8 桌面悬浮球（`interaction-surface` + `desktop-interaction.css` + `companion.css`）

**布局**（独立透明窗口）：
- **球 `.interaction-orb`：56×56px**，`clip-path: circle(50%)`，底 `--canvas` 文 `--accent-text`，cursor grab。
  - 核心 `.orb-core`：inset **4px**，圆形裁切；人物图 **44×44px** 居中；hover `scale(1.035)`，active `scale(.96)`（180ms ease）。
  - 圆环（SVG 56×56）：轨道 `.orb-track` `stroke: var(--pink); stroke-opacity: .24; stroke-width: 1`；品牌弧 `.orb-brand-arc` `stroke: var(--blue); stroke-width: 1.3; stroke-linecap: round; stroke-dasharray: 18 160; stroke-dashoffset: 54; opacity: .65`；状态环 `.orb-status-ring` `stroke: var(--pink); stroke-width: 1.3`（invitation：opacity .65 dash 4 156；playing：opacity .8 dash 12 8 + 14s 旋转；speaking：opacity 1，粗细 `calc(1.2px + var(--voice-level)*1.6px)`，缩放 `calc(.96 + var(--voice-level)*.04)`）。
  - 错误浮层 `.interaction-widget-error`：top 60px，左右 14px，1px `--error-line` 底 `--error-bg` 文 `--error-text`，`padding: 12px`，12px。
- **面板（弹出 / 独立窗）**：`.desktop-interaction-popover` 宽 **400px**（bottom 49px 右对齐）；`.companion-popover`：`background: var(--canvas)`，1px `--line`，12px 字。
  - 顶栏 `.companion-tabs`：高 **44px**，`padding: 0 12px`，下边框 1px `--line`；strong `图零零` 600；tab 按钮 min-height 28px/`padding: 4px 9px`/12px；pressed：`--accent-text` 底 `--accent-wash`；关闭 `×`。
  - 互动菜单 `.interaction-menu`：进入 160ms ease-out；头部 min-height **53px**（`padding: 10px 14px`）；物品格 `.interaction-items` **3 列** gap 10px，`padding: 14px`，max-height 290px；封面 `.interaction-cover` aspect **1.4** 底 `--field`；hover 图 `scale(1.035)`（180ms）；标题 12px/500；副文 11px；底 foot 11px/1.5。空态 `.interaction-empty` min-height 150px，图标 25，strong 13px。
  - 聊天 `.companion-messages` `padding: 16px 16px 10px`；欢迎 `今天，想聊些什么？`（15px/500）+ `也可以让我帮你打开游戏、换个桌面。`（11px/1.7）；消息 12px/1.8，用户右对齐（`padding-left: 25px`，气泡底 `--field` `padding: 7px 10px`）；角色名小字 10px。合成器 `.companion-composer` `padding: 9px 12px 8px`；textarea min 48px/max 80px 底 `--field` 12px/1.5；发送钮 **32×32px**。
  - 底部工具 `.interaction-widget-tools`：底栏 `padding: 4px 10px` 底 `--field` 边 1px `--line`；按钮 11px `--text-muted`。
  - 模式入口 `.interaction-mode-entries`：2 列，`padding: 9px 12px`，标题 12px 副题 10px。

**文案（逐字）**：
- 面板 tab：`图零零`、`聊聊`、`互动`、`待机`、关闭 `×`（aria `关闭图零零面板`）。
- 底部工具：`打开 TooDesktop`、`隐藏悬浮球`。
- 互动空态：`这套装扮还没有互动`/`先启用一套图零零桌面`；`有新的互动后，会出现在这里。`/`在衣橱里选择装扮，点击「设为桌面」。`；待机空态：`这套装扮还没有待机动画`/`先启用一套图零零桌面`；`在衣橱的「本套内容」里可以添加视频。`。
- 聊天：`清空历史` → `清空本段聊天记录？`/`清空`/`取消`；欢迎 `今天，想聊些什么？`、`也可以让我帮你打开游戏、换个桌面。`；角色名 `你`/`图零零`；步骤状态 `处理中`/`已完成`/`未完成`/`待核对`；placeholder `和图零零说点什么…`/`输入你的回答…`；发送 aria `发送给图零零`/`发送回答`/`停止对话`。
- 悬浮球设置（设置→悬浮球）：`显示桌面悬浮球`（`拖动可调整位置，点击打开对话与互动。`）、`悬浮球开始新对话`、`悬浮球设置未保存，请重试`、`运行方式选「本地」时才用：语音识别与合成在本机运行，首次使用需下载约 3 GB 模型。`

### 3.9 石头剪刀布（`rps-game.tsx` + `rps-game.css`，独立透明窗 + 视频窗）

**布局**：
- 视频窗 `.rps-desktop-video`：铺满，`background: var(--desktop-loading-bg)`；视频/画布 object-fit cover。
- 控件窗 `#root`：**`border-radius: 18px`**，isolate；面板 `.rps-controls`：`padding: 13px 15px 10px`，`background: var(--rps-glass)`，`border: 1px solid var(--rps-glass-edge)`，**radius 18px**，文字 `--rps-ink`。
  - ≥360px 宽：`padding: 10px 15px 7px`；grid `1fr auto` × 行 `23px 22px 1fr 23px`，列 gap 16px。
  - 头部：高 23–24px；strong `猜拳` 13px/600；局数 `.rps-round-number` 10px；关闭钮 24×24px。
  - 记分 `.rps-score`：高 23–34px，gap 8–12px；分数 b **19px**（网格态）/23px，`--rps-accent`，tabular-nums；标签 11px。
  - 回合行 `.rps-round`：高 22–33px，10px；strong 12px/500（win 600）。
  - 出拳按钮 `.rps-choice`：flex:1（行式，网格态横向排列 gap 8px），`padding: 0 12px`，**radius 10px**，边 1px `--rps-glass-edge`；图 **31×35px**（列式 39×43px）；strong 13px/500；kbd 10px；hover 底 `--rps-glass-hover` + `translateX(2px)`；active `scale(.98)`；disabled 非选中 opacity .45；selected 边 `--rps-accent` 底 `--rps-glass-hover`。
  - 底部：min-height 23–29px，10px；`再来一局` 11px/600。
- 字幕 `.rps-subtitle`：`bottom: 6%` 居中，`max-width: min(70%,800px)`，`padding: 9px 20px`，**radius 12px**，底 `--rps-caption-bg` 文 `--rps-caption-ink`，字号 `clamp(18px,1.6vw,30px)`/500/1.5/字距 .04em。

**文案（逐字）**：`猜拳`、`第 {n} 局`、`你` `:` `图零零`（记分）、`Esc 退出`、`1 / 2 / 3 出拳`、`再来一局`、`退出猜拳`（title `退出 · Esc`）、`复制诊断`、`关闭`；手势按钮（`rps-game.tsx` `names`）：`石头`/`剪刀`/`布`，kbd 依次 `1`/`2`/`3`，aria `出石头`/`出剪刀`/`出布`；退出确认等由视频字幕承担。

### 3.10 音乐模式（`music-mode.tsx` + `music-mode.css`）

**布局**：
- 全局邀请 `.music-global-prompt`：fixed right **24px** bottom **102px**，`width: min(460px, calc(100vw - 48px))`，z-index 45。
- 邀请卡 `.music-prompt`：`padding: 16px`，`background: var(--panel)`，`border: 1px solid var(--line)`，**顶部 2px `--pink`**，进入 0.24s ease-out；图标块 min-width 34px `--pink`；标题 13px/500（margin-bottom 5px）；副 11px `--muted`；按钮列 gap 4px（min-height 28px，min-width 58px，`padding: 0 10px`，12px）。
- 控制卡 `.music-controls`：`padding: 20px 22px`；标题行 gap 13px，图标 24，strong 17px/600 `--pink` 系；副 12px/1.7 `--muted`；曲目行 `.music-track` `margin: 18px 0 0` 12px；按钮行 `margin-top: 18px` gap 14px（min-height 32px，`padding: 0 12px`）。
- 偏好区 `.music-preference`：`padding: 16px 22px`，上边框 1px `--line`；label 13px；small 11px `--muted`。
- 绑定区 `.music-bindings`：`padding: 18px 22px`，上边框 1px `--line`；缩略图 **112px** 宽 16/9。
- 衣橱内嵌变体：标题 strong 15px、文字 11px、主按钮 flex:1 min-height 36px。
- 弹窗 `.music-panel`：宽 `min(520px, calc(100vw - 40px))`。

**文案（逐字）**：
- 邀请：`这首歌，交给图零零打碟？`/`听着音乐，换个桌面节奏？`；`{曲名}`/`检测到外部音频`、` · {歌手}`；`{装扮名} · 图标随节奏弹跳`；按钮 `进入`、`暂不`。
- 控制：`音乐模式已开启`/`音乐模式`；`正在准备打碟桌面`/`等待歌曲继续播放`/`正在跟随音乐节奏`/`{装扮名} · 打碟视频已就绪`/`每套装扮都有自己的打碟视频`；按钮 `退出音乐模式`/`进入音乐模式`、`视频与提醒`；`当前装扮暂未提供打碟视频。`/`先在衣橱里将装扮设为桌面。`+`目前已提供：{名}`。
- 弹窗/偏好：`音乐模式`；`播放音乐时提醒我`（`只读取系统播放的声音，不使用麦克风，不保存音频。`）；`暂时无法读取系统声音，将在音频设备可用后重试。`+`复制诊断`。
- 绑定：`装扮的打碟视频`；`{装扮名} · 打碟`；`{w} × {h} · {s}秒 · 循环播放`；`这套装扮还没有打碟视频。`；`更换视频`/`添加视频`、`移除绑定`；`仅更换这套装扮的音乐视频，不加入日常播放列表。`；选择器 `选择打碟视频`/`用这个视频`。

---

## 4. 文案总清单说明
各屏文案已按屏逐字列于 §3。跨屏共享文案补充：
- 模型名（各处统一，`modelNames`）：`对话模型`、`语音识别`、`语音端点检测`、`唤醒词`、`角色语音`、`备用语音`、`生图模型`。
- 一键下载行名（`downloadNames`）：`对话`、`听懂你说话`、`TA 的声音`、`备用声音`、`生图`。
- 人设模板（`tulingPersonas`）：`图零零`（`好奇活泼、爱撒娇的小家伙（默认）`）、`温柔陪伴`（`耐心温柔，适合聊心事、陪伴放松`）、`元气搭子`（`热情有梗，像一起玩的好朋友`）、`毒舌损友`（`嘴上不饶人，心里很关心你`）、`专注助手`（`回答简洁实用，少闲聊`）、`傲娇小姐`（`嘴硬心软，关心你却不肯承认`）、`知性学姐`（`博学从容，爱讲道理也爱照顾人`）、`中二魔法少女`（`自称封印着力量，说话充满仪式感`）、`故事大王`（`什么都能编成小故事讲给你听`）、`自定义`（`按你写的设定说话`）。
- 在线服务商（`onlineServices`）：`DeepSeek`、`阿里云百炼`、`OpenAI`、`其他（OpenAI 兼容接口）`；一键配置（`providers`）：`硅基流动（推荐）`（`国内可用 · 一个 Key 覆盖对话与语音`）、`OpenAI`（`需可访问 OpenAI · 一个 Key 覆盖对话与语音`）。
- 语音服务（`onlineVoiceServices`）：`硅基流动`（FunAudioLLM/SenseVoiceSmall、FunAudioLLM/CosyVoice2-0.5B、anna）、`OpenAI`（gpt-4o-mini-transcribe、gpt-4o-mini-tts、nova）、`自定义（OpenAI 语音接口）`。

---

## 5. 字体文件
| 文件 | 说明 |
|---|---|
| `apps/desktop/renderer/src/fonts/TooDesktopSans.woff2`（构建产物 `out/renderer/assets/TooDesktopSans-*.woff2`，约 7.5 MB） | CSS 名 "TooDesktop Sans"；Noto Sans SC Variable 的 OFL 子集（font-weight 100–900 可变）；SHA-256 `ed68e44188bc4661f44a3d76f12459f95a8f6f76c3e750ffebf90b5b74ed0c83`（见 `src/fonts/README.md`） |
| "Noto Sans SC" | 仅字族回退名；仓库无字体文件（许可文本 `resources/licenses/Noto-Sans-SC-OFL.txt`） |
| "Segoe UI Variable Text/Display"、"Microsoft YaHei UI" | Windows 系统回退 |

---

## 6. 风险点清单（源码中值不唯一 / 存在变体）

| # | 风险点 | 说明 |
|---|---|---|
| R1 | **themes.css 双重 :root 覆盖** | `--canvas/--panel/--field/--hover/--text*/--line*/--accent-*/--selected-outline/--generation-*/--editor-*` 等先在首个 :root 定义旧值（如 `--canvas:#191919`），后被 "Approved Studio v6" 块覆盖（`#1b1b1e`）。本规范/主题 JSON 取**最终生效值**（已用构建产物核对）。Rust 引擎若"合并两块"会出错，须按级联取后者。 |
| R2 | **wordmark 字距两值** | studio.css 内 `.appbar .wordmark` 先 `-0.2px` 后 `-0.4px`；生效 **-0.4px**。style.css 中 20px/650/-0.7px 的旧字标被覆盖。 |
| R3 | **焦点环偏移两值** | style.css `outline-offset:3px`（含 summary）与 studio.css `2px`（button/input/textarea/select）并存；后者胜。summary 仍为 3px。 |
| R4 | **Toast 反色** | 浅色主题 `--toast-bg:#252523/--toast-text:#f5f4ec`（深色 toast）；勿按"浅色=浅底"实现。 |
| R5 | **预览棋盘格/预览底两主题同值** | `--preview-checker-a/b`、`--preview-bg`、图片覆盖层、媒体控件、RPS 字幕底在浅色主题未重定义，沿用深色值。 |
| R6 | **Noto Sans SC 无字体文件** | 字族栈中的 "Noto Sans SC" 是回退名；TooDesktopSans 实际就是 Noto Sans SC 子集。egui 侧只需一个字体文件。 |
| R7 | **圆角例外族** | rps-game.css（18/10/12px）与 wardrobe-hub.css（12 15 11 13px、11px、7px）是 check-ui 明确豁免的"cozy island-game"族；其余必须 8/12/16px 或 999px/50%。 |
| R8 | **衣橱抽屉宽度三值** | 350px（默认，wardrobe-hub 后载覆盖 character-wardrobe 的 320px）/ 360px（≥1450px）/ 304px（≤1180px）。 |
| R9 | **对话框宽度随内容变体** | `studio-modal` 基准 `min(820px, 100vw-64px)`，另有 1040/1240/760/700/620/560/540/520/460/430px 等显式变体；圆角 0。 |
| R10 | **间距双体系** | `--space-*` 刻度（4/8/12/16/24/32）与组件硬编码 px（如 14px 12px 66px）并存；组件值不总是刻度倍数（如 padding 9px 14px、13px 15px）。 |
| R11 | **媒体查询变体** | 各屏在 ≤1100/1120/1150/1160/1180/860px 与 ≥1450/1500/1600px 有整体缩放（侧栏 224→200、三栏 288/280→240/240、字体 11px 等）。egui 若固定窗口尺寸需选定断点（本规范默认主断点为"桌面 ≥1161px 且 <1450px"）。 |
| R12 | **运动预设参数化数值** | 时间线动作的物理参数（speed/gravity/spin 等）为数据（packages/events/animation.ts），非 CSS；本规范仅收录其显示名。 |
| R13 | **RPS/衣橱文案随状态分支** | 如 dock 按钮 `设为桌面/正在设为桌面…/已设为桌面`；复刻需保留全部分支文案。 |
| R14 | **`--pink` 与 `--primary-bg` 并存** | 新主按钮用 `--primary-bg/#f08aa8`，旧组件（复选框、进度条、底线、RPS 强调等）仍用 `--pink/#e87191`；两粉不同，勿合并。 |
| R15 | **图标为 lucide-react 线性图标** | `svg{stroke-width:1.65}`；egui 需按 1.65 线宽近似或换用等价图标集。 |
