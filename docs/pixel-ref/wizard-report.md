# 「配置向导」首屏 · Skia GPU 画笔像素复刻报告

> - 任务：把「首次启动配置向导」（`SetupWizard`，`docs/ui-spec.md` §3.7）首屏
>   （第 1 步「运行方式」/ 欢迎页）整屏迁移到 **Skia GPU（Ganesh/GL）画笔**，
>   与「设置 → 模型」「主窗口聊天」同标准。
> - 工作目录：`apps/desktop-egui/`（新增 `src/wizard.rs` 整屏绘制；
>   `src/screens.rs` 仅 1 处注册 + 1 条守卫测试；`src/skia_painter/fonts.rs` 增 1 个字重档位；
>   新增 `tools/capture-reference-wizard.mjs`、`classify-screen-wizard.py`、
>   `text-centroid-wizard.py`、`shift-scan-wizard.py`）
> - 参考图：`docs/pixel-ref/wizard-dark.png`（Electron 原版实拍，1600×1000 CSS @125% =
>   2000×1250 设备像素，SHA-256 `E33C4652…72E9C2`）
> - DOM 实测：`apps/desktop-egui/out/wizard-dom.json`（元素/文本/SVG/主题令牌）+
>   `out/wizard-glyphs.json`（字标与硬件行的逐字符客户区矩形）
> - 验收基线：`docs/pixel-baseline.md`（文字 0；圆弧/图标 AA 允许版本级残差；单屏 ≤0.52%、无结构位移）
> - 迁移清单：`docs/skia-screen-migration-guide.md`

---

## 1. 结论（先看这里）

| 项 | 数值 |
|---|---|
| **容差 0 差异（离屏 GPU）** | **2,603 / 2,500,000 = 0.1041%**（基线 0.52%，**PASS**） |
| **容差 0 差异（窗口实拍）** | **2,603**（与离屏对参考图的差异数完全相同；两通道 PNG 仅差 **4 px / delta 1**，见 §7） |
| 最大通道差 | 125（仅 35 px >64；delta=1 占 13.1%，delta≤4 占 37.1%） |
| 差异包围盒 | (25,12)-(1959,1232)：全部落在文字/图标/圆环/图片/按钮圆角边缘，无整块 |
| 1 物理像素线（头底/脚顶/4 条步间分隔线） | **0 差异**（6 个区域） |
| 1 物理像素卡片边框（两张运行方式卡，直边） | **0 差异**（计入 `fill` 区域，3 个实心区全部 0） |
| 文字 | 20 个文字区域合计 **971 px**；**9 个区域逐像素 0**（5 个步骤名、两张卡标题、卡 1 说明、主按钮「下一步」）；主残差是硬件行 492（Latin+数字）与 5 个步标数字 344 |
| 图标 | 499 px（4 个：Cpu 22px 249、Cloud 66、Cpu 13px 147、ArrowRight 37）；**亚像素平移扫描最优位移全部 (0,0)** → 几何已对齐，残差为描边 AA |
| 圆弧 | 682 px（17 个区域）：步标圆环 5×90=450、主按钮 4 角 100、选中卡 4 角 116（max 2）、未选卡 4 角 16（max 1） |
| 图像 | 451 px：品牌位图 128→30 设备像素（Chromium GPU 图像采样核，版本级） |
| **结构位移** | **无**：`shift-scan-wizard.py` 全部 **23 个区域**最优位移 **(0,0)**；20 个文字区域里 18 个质心 \|dx\|≤0.12、\|dy\|≤0.03 设备像素，只有 skip 0.177 / hw 0.150（墨迹质量差造成的质心偏置，非位移；见 §6.2） |
| 确定性 | 离屏连续两次 SHA-256 相同（`784FA038…2D919A`）；窗口连续两次 SHA-256 相同（`A4A94AEF…039310`），两次对参考图差异数都是 2,603 |
| **双通道** | 窗口 vs 离屏：对参考图差异数**完全相同**（2,603）；两 PNG 只差 4 px（delta 1，选中卡上边框一行，FBO 0 与离屏 TopLeft 的边框覆盖率舍入差） |
| 测试 / 格式 | `cargo test` 本屏 **6 项全绿**（整包 77/78：唯一失败是并发中的 `show_editor` 屏，见 §10）；`cargo fmt --check` 对本屏与本次改动文件 0 diff（仓库内其他并发屏的格式状态见 §10） |
| 回归 | `--skia-card` **912 / 174,666**（与 `docs/pixel-baseline.md` 基线一致，无退化）；`settings-models` **4,711**、`settings-runtime` **3,943**、`chat` **5,529**、`wardrobe` **4,055** 全部与既有报告数字一致 |
渲染开销：离屏整屏 ≈0.9 s（含 GL/Skia 上下文创建 + 2000×1250 读回）；窗口路径复用 eframe 的
GL 上下文（`skia_frames=4`）。本屏绘制代码量 ≈640 行（含几何常量与 6 个测试）。

---

## 2. 触发条件与参考采集

### 2.1 首启向导的触发条件（原版 `app.tsx`）

```tsx
const setupNeeded = useSetupNeeded()                 // window.too.tuling({type:'state'})
if (setupNeeded) return <SetupWizard .../>           // 整窗，不套 .app-shell
```

- `useSetupNeeded` 取 `tuling` 状态的 `settings.setupDone`；`false` 才显示向导。
  schema 默认 `setupDone:false`（`packages/contracts/tuling.ts:56`），且加载旧配置时
  **`setupDone === undefined` 会被写成 `true`**（`packages/core/tuling-chat.ts:141`，
  兼容首启向导出现之前的配置）。
- 所以「全新空 `TOO_DATA_DIR`」→ 无 `tuling/settings.json` → 向导出现。
- **配置已存在时无法触发**（会直接进主界面）。两种替代方案：
  1. 设置 → 运行方式 → 顶部「重新运行配置向导」按钮（`save({setupDone:false})`，
     `tuling-settings.tsx:61`），保存后向导立即整窗出现；
  2. 改数据目录：`<TOO_DATA_DIR>/tuling/settings.json` 里把 `"setupDone"` 改为 `false`
     （或删掉该文件）后重启应用。
- 本报告为**可复现**起见，采用「预置最小 settings.json + `setupDone:false`」的空数据目录
  （`out/wizard-ref-data-2`）：显式 false 可避免 `tuling-chat.ts:141` 的旧配置兜底把向导关掉。

### 2.2 参考图采集步骤

```powershell
# 1) 全新空数据目录（或预置 setupDone:false 的 tuling/settings.json）
$env:TOO_DATA_DIR='<repo>\apps\desktop-egui\out\wizard-ref-data-2'
Remove-Item Env:ELECTRON_RUN_AS_NODE
# 2) 原生 125%，独立调试端口（避免与其它屏的实例抢端口）
electron.exe --no-sandbox --force-device-scale-factor=1.25 --remote-debugging-port=9351 "<TooDesktop 原版仓库>"
# 3) 客户区钉到物理 2000×1250（= 1600×1000 CSS @125%）
pwsh -File apps/desktop-egui/tools/set-client-size.ps1 -TargetPid <main pid>
# 4) 采集：深色主题 + 等硬件行异步到达 + DOM 全量几何 + 截图
node apps/desktop-egui/tools/capture-reference-wizard.mjs
```

**主题坑**：全新数据目录没有 localStorage 偏好，`appearance.ts` 按系统主题解析（本机系统为
浅色）；参考图要深色。改写 `localStorage` 后 `location.reload()` 的方案**不可靠**——实测
reload 后 `useSetupNeeded` 的 `state` 请求有一次失败，走了 `setNeeded(false)` 分支，向导
直接消失（落到主界面 + 新手导览）。最终采集脚本改为直接写
`document.documentElement.dataset.theme = 'dark'`（`useAppearance` 写的同一个属性，无需
reload；CSS 令牌立即切换，React 不会把它改回去）。

**截屏坑**：`page.screenshot()` 要求窗口在前台。被其它 Electron 实例遮挡时，Chromium 合成器
不出帧，截屏会 30 s 超时；`page.bringToFront()` 不够，需要先用 Win32
`ShowWindow(SW_RESTORE)` + `SetForegroundWindow` 把主窗口置前（本报告采集时用内联
PowerShell/Add-Type 完成；`set-client-size.ps1` 只负责还原尺寸与钉客户区）。另外
**重采不是字节确定的**：同一页两次截图只有品牌位图（128→30 的 GPU 缩放缓存）不同
（30×30 区域内 497 px、max 17，其余 2,499,503 px 完全一致），静态屏对参考图的差异数会从
2,603 变成 2,629。提交的 `wizard-dark.png`（SHA-256 `E33C4652…72E9C2`）是本报告的验收基准，
**不要随手重采**。

### 2.3 采集时的状态（参考图内容）

| 项 | 值 | 来源 |
|---|---|---|
| 视口 | 1600×1000 CSS @ devicePixelRatio 1.25 | `innerWidth/innerHeight/devicePixelRatio` |
| 主题 | 深色（`data-theme=dark`） | `documentElement.dataset.theme` |
| 当前步 | 第 1 步「运行方式」（`current`），其余 4 步 `todo` | `.setup-steps li[data-state]` |
| 运行方式选中 | **本地**（`aria-pressed=true`），无「推荐」徽章 | 原版 `shown` 计算：`currentWay(s)='local'`；本地对话模型未就绪 → `recommendedWay()` 返回 `undefined`（`vramGb=48 ≥ 8`） |
| 硬件行 | `本机：AMD Radeon 780M Graphics · 48 GB 显存 · 60 GB 内存` | `detectHardware()` 实测（**环境相关**，换机器会不同） |
| 顶栏步骤 | `运行方式` / `模型与服务` / `音频设备` / `你的角色` / `完成` | `steps[].name` |

### 2.4 覆盖范围（首屏 + 共用外壳）

静态复刻覆盖**首屏（欢迎页 / 第 1 步）**，以及 5 个步骤共用的顶栏、步骤条与底栏
（「跳过，稍后设置」/「下一步」）。其余 4 步的卡片内容**不在本轮范围**，原因：

| 步骤 | 页面内容 | 为什么不在静态屏范围 |
|---|---|---|
| 模型与服务 | `准备本地模型` + `ModelGuide`（模型清单/下载行/进度）；在线分支是 `OnlineQuickSetup` 表单 | 行数/进度来自 `model-status` 异步清单与 `models`，随机器与下载状态变化 |
| 音频设备 | `麦克风`/`扬声器` 两个 `Select`（设备枚举）+ 测试按钮 | 设备名来自 Windows 音频设备枚举，异步 |
| 你的角色 | 两个 72px 高选择按钮；创建分支嵌 `CharacterWizard` | 角色库/创建向导是独立复杂弹窗流程 |
| 完成 | `称呼` 输入框 + `setup-summary` 两列摘要（8 行） | 摘要值来自当前设置/角色/模型就绪数的组合 |

这些步骤的**几何基线**（`.setup-body` 40/32/48、`.setup-card` 760、`h1 24/650`、
`lead 14/1.7`、卡片 `round 12`、底栏 60.8 高等）与本屏共用，扩展时只需追加各自的
body 内容；步骤条与底栏已按「当前步 = 下标 0」参数化（`CURRENT_STEP`），换成其它步时
把 `CURRENT_STEP` 与底栏按钮文案（`上一步`/`开始使用`/`可以先跳过…`）替换即可。

---

## 3. 实现落点

### 3.1 路由与文件

```text
screens::SCREENS[wizard] = ScreenDef {
    skia: Some(crate::wizard::draw),            // Skia GPU 整屏绘制
    reference: Some("docs/pixel-ref/wizard-dark.png"),
}
src/lib.rs: pub mod wizard;
src/wizard.rs:
    pub mod c                     // 深色令牌常量（与 docs/theme.json 交叉测试）
    pub const T_WORDMARK/T_H1/T_LEAD/WAYS/T_HW/HW_RUNS/T_SKIP/T_NEXT/STEPS/ICONS_USED
    pub const HEAD_H/FOOT_TOP/CARD_X/CARD_W/MARK_X/NAME_X/WAY_TOP/...   // 几何常量
    pub fn draw(&mut Painter)     // 唯一入口：head + body + foot
```

### 3.2 绘制要点

| 图元 | 处理 |
|---|---|
| 整窗背景 / 顶栏 / 底栏 | `fill_rect(rect_px(..))`：canvas `#1b1b1e`、panel `#242427` |
| 1 物理像素线（头底 43.2 / 脚顶 939.2） | `fill_rect(..., y+HAIR)`：6 个区域 **0 差异** |
| 运行方式卡（选中/未选） | `border_rrect_over`（先填边框色再填内圆角，radius 12，边框 0.8 CSS = 1 设备像素） |
| 步标圆环 | **吸附设备像素后的椭圆 even-odd 环**（见 §3.3），不是解析 `stroke_circle` |
| 主按钮 | `fill_rrect(rect_px(1472,954,1568,986), 8)` + `#f08aa8`；文字 12px/500 `#2a1520` |
| 文字 | x 取 DOM/布局值**不吸附**；基线 `pixels::baseline`；逐字形 1/64 设备像素量化 |
| 字标 | `Weight::WordmarkBold`（Segoe UI Bold 子集）+ `letter-spacing:-0.3px` + **局部 `FontHinting::Slight`** |
| 图标 | `Path::from_svg` + `snap(paint offset)`；Cpu 22 / Cloud 22 / Cpu 13 / ArrowRight 14 |
| 品牌位图 | 128→**30** 设备像素 `FilterType::Triangle` 预缩放，1:1 画在 (20,9.6)-(44,33.6) |

### 3.3 本屏三个关键修正（已回写迁移指南 §2 的 22–25 条）

1. **字标字体族不是 Variable Display**：`.setup-head .wordmark` 继承 base `.wordmark` 的
   `font-family:"Segoe UI"`、weight 650；CDP `CSS.getPlatformFontsForNode` 实测
   `postScriptName=SegoeUI-Bold`（不是设置屏字标的 `Segoe UI Variable Display 600`）。
   → 新增 `assets/fonts/segui-bold-wordmark-700.ttf`（`C:\Windows\Fonts\segoeuib.ttf`
   ASCII 子集）与 `fonts::Weight::WordmarkBold`。
2. **Segoe UI Bold 需要 hinting**：Chromium 的 DirectWrite 对静态 Segoe UI 应用垂直 hinting，
   `FontHinting::None` 时字标区 463 差异像素（T 的墨量多 17%、'e' 的横画错位），
   `Slight/Normal/Full` 都降到 **60**（版本级残差）。项目内 Noto Sans SC 子集没有 hinting
   指令，开关对其它文字无影响（实测总差异正好减少 463−60=403）。
3. **步标圆环必须按吸附后的设备像素椭圆画**：DOM 的 22×22 圆在 125% 下是
   (1082.5,13.25)-(1110,40.75)，Chromium 先吸附成 **27×28 设备像素椭圆**
   (1083,13)-(1110,41)，再画 border-box 外缘 − 1 设备像素内缘的 even-odd 环带。
   按 DOM 圆心/半径直接画解析圆会让整圈描边错半个设备像素（每个步标 114 差异像素，
   环带左右各半分覆盖率）；改成吸附椭圆环后单步标降到 90（余下是 m152/m153 的椭圆 AA）。
   实测两侧极值列（x=1083/1109、y=13/40）逐像素完全一致。

---

## 4. 迭代记录（每轮都是 `--skia-screen` 容差 0 × 参考图）

| 轮次 | 容差 0 差异 | 动作 |
|---|---|---|
| 1 | 18,284（0.7314%） | 首版：全部元素按 DOM 几何绘制。**h1/lead 原点 bug**：把 `BODY_PAD_TOP=40` 当成内容卡顶（实际是 `HEAD_H(44)+40=84`），标题区整体高 44 CSS |
| 2 | **3,126（0.1250%）** | 修正 h1/lead 原点（84/128）；其余几何一次到位（卡片边框、六条 1px 线、实心块本已 0） |
| 3 | **2,723（0.1089%）** | 字标改用 Segoe UI Bold 子集 + 局部 `Slight` hinting：字标区 463 → 60（总差异正好 −403） |
| 4 | **2,603（0.1041%）** | 步标从解析圆改为吸附设备像素椭圆 even-odd 环：圆弧 802 → 682（单步标 114 → 90） |

> 第 4 轮之后的进一步尝试（把 skip/hw 的 x 按质心各平移 0.12–0.14 CSS）让总差异**变差**
> （2,603 → 5,328，hw 492 → 2,452）：这两个 0.15–0.18 设备像素是墨迹质量差（LCD 相位/
> hinting）造成的**质心偏置**，不是原点误差；平移会把整段推入另一个 1/4 相位桶。已回退。

---

## 5. 分类差异（`python tools/classify-screen-wizard.py`）

```text
整屏差异 2603 / 2500000（0.1041%）  最大通道差 125

类别                  差异   区域数    最大差
arc                682    17     42
fill                 0     3      0
icon               499     4     76
image              451     1     33
line                 0     6      0
text               971    20    125
(未归类)               0     1      0

差异强度：delta=1 342（13.1%），delta=2-4 625（24.0%），delta=5-16 846（32.5%），
delta=17-64 755（29.0%），delta>64 35（1.3%）
```

明细（全部 >0 的区域）：

| 区域 | 差异 | max | 说明 |
|---|---:|---:|---|
| text:hw | 492 | 74 | 硬件行 Latin+数字（`AMD Radeon 780M…`）的 LCD 相位/hinting 残差；「本机：」CJK 段质心 0 |
| text:step-num-0..4 | 72/68/68/68/68 | 67/14×4 | 步标数字 12px；质心 \|dx\|≤0.03（mass +3.4%，墨量级残差） |
| text:wordmark | 60 | 125 | Segoe UI Bold 的 'e'（x 112–123 设备像素）；hinting 已把 463 降到 60 |
| text:h1 | 32 | 37 | 标题行「TooDesktop」Latin 子串 |
| text:lead | 20 | 37 | 说明行里的「→」箭头与引号 |
| text:skip | 14 | 39 | 「跳过，稍后设置」 |
| text:way-hint-1 | 9 | 24 | 「…API Key」Latin 子串 |
| icon:way-cpu / way-cloud / hw-cpu / arrow | 249/66/147/37 | 56/54/59/76 | 4 个 lucide SVG 描边 AA（stroke 宽度 1.65 扫描证明最优） |
| image:brand | 451 | 33 | 128→30 双线性族采样残差（与设置屏 128→26 同性质） |
| arc:step-mark-0..4 | 90×5 | 42/13×4 | 椭圆环斜向 AA（m152 vs m153） |
| arc:way0-* / way1-* | 29×4 / 4×4 | 2 / 1 | 12px 圆角，delta≤2 |
| arc:primary-* | 25×4 | 13 | 8px 圆角 + 实心主按钮 |
| line:head/foot/step-sep | **0** | 0 | 1 物理像素线全部 0 |
| fill:way0/way1/primary | **0** | 0 | 3 个实心区全部 0（含卡片直边边框） |

---

## 6. 结构位移与文字质心

### 6.1 纯位移扫描（`python tools/shift-scan-wizard.py`）

23 个区域（品牌图/字标/5 个步标/步骤名/分隔线/h1/lead/两张运行方式卡与图标/标题/说明/
硬件行图标+文字/跳过/主按钮盒+文字+箭头/头底线+脚顶线）**最优 (dx,dy) 全部 (0.00, 0.00)**，
`best@shift == base`（没有任何差异能被纯平移解释）→ **无结构位移**。

### 6.2 文字墨迹质心（`python tools/text-centroid-wizard.py`）

| 区域 | dx | dy | mass_ratio |
|---|---:|---:|---:|
| 5 个步骤名 | 0.000 | 0.000 | 1.0000 |
| 两张卡标题 / 卡 1 说明 / 下一步 | 0.000 | 0.000 | 1.0000 |
| h1 | −0.002 | −0.002 | 1.0005 |
| lead | +0.120 | −0.003 | 1.0017 |
| way-hint-1 | +0.062 | −0.001 | 1.0009 |
| wordmark | +0.030 | +0.000 | 0.9999 |
| 5 个步标数字 | −0.016…+0.029 | −0.023…−0.012 | 1.034–1.068 |
| **hw** | **−0.150** | +0.011 | 0.9992 |
| **skip** | **+0.177** | −0.010 | 1.0040 |

`skip` / `hw` 略超 0.15 阈值但**不是位移**：两者的墨迹质量差（mass_ratio 0.999/1.004）
会让质心在 LCD 亚像素分布上偏 0.15 设备像素；按该偏移反向平移后差异反而从 2,603
涨到 5,328（见 §4 末），确认原点是正确的 DOM 值。

---

## 7. 双通道与确定性

| 通道 | 命令 | 对参考图（容差 0） |
|---|---|---|
| 离屏 GPU | `--skia-screen out\wizard-skia.png --screen wizard` | 2,603（0.1041%） |
| 窗口实拍 | `--screenshot out\wizard-window.png --screen wizard` | 2,603（0.1041%） |
| 通道互比 | `pxdiff out\wizard-window.png out\wizard-skia.png` | 4 px / delta 1，bbox (532,215)-(979,217)（选中卡 12px 圆角的上边框一行，FBO 0 与离屏 TopLeft 的覆盖率舍入差） |

- 离屏连续两次：`out/wizard-skia.png` / `out/wizard-skia-b.png` SHA-256 相同
  （`784FA03893737FD08471C744FA287D82749F7066F881668D124426B48D2D919A`）。
- 窗口连续两次：`A4A94AEFA0F8B705A09AA32184F4175DA791FE5E17BC6EBCB33DBF097D039310`，
  对参考图差异数相同（2,603）。
- 本屏没有 `clip_rrect`（步标环是路径填充而非裁剪），两通道 PNG 的 4 px 差来自
  FBO 0 的边框覆盖率舍入，**与参考图的差异数两通道完全一致**。

---

## 8. 回归

| 项 | 结果 |
|---|---|
| `--skia-card out\regress-skia-card.png` | **912 / 174,666**（`docs/pixel-baseline.md` 基线，无退化） |
| `--skia-screen --screen settings-models` | **4,711**（既有报告数字） |
| `--skia-screen --screen settings-runtime` | **3,943**（既有报告数字） |
| `--skia-screen --screen chat` | **5,529**（既有报告数字） |
| `--skia-screen --screen wardrobe` | **4,055**（既有报告数字） |
| `cargo test`（本屏 6 项） | 全绿：令牌交叉、文案逐字、图标解析、hw 整形对照 DOM、字标整形对照 DOM、CPU 光栅冒烟（关键纯色/线/圆环内部）。整包 77/78 通过，唯一失败是并发中的 `show_editor` 屏（外部） |
| `cargo fmt --check` | 本屏与 `fonts.rs/lib.rs/screens.rs` 的 rustfmt 0 diff；仓库整包检查只报并发中的 `src/show_editor.rs`（外部未格式化文件，见 §10） |
| 未迁移屏 | `--screenshot --screen music-mode/floating-ball` 等占位屏不受影响（未改挂载层） |

---

## 9. 复现命令

```powershell
cd apps\desktop-egui
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
cargo build --release

# 离屏整屏 + 逐像素验收（PASS/FAIL + 热力图）
.\target\release\too-desktop-egui.exe --skia-screen out\wizard-skia.png --screen wizard

# 窗口实拍（125%，2000×1250）
.\target\release\too-desktop-egui.exe --screenshot out\wizard-window.png --screen wizard

# 分类 / 质心 / 位移
python tools\classify-screen-wizard.py out\wizard-skia.png
python tools\text-centroid-wizard.py out\wizard-skia.png
python tools\shift-scan-wizard.py out\wizard-skia.png
```

参考图重采（需要原版仓库与独立数据目录）：见 §2.2；采集脚本
`tools/capture-reference-wizard.mjs` 同时落盘 `out/wizard-dom.json`。

---

## 10. 遗留风险

1. **硬件行是环境相关文案**：`本机：AMD Radeon 780M Graphics · 48 GB 显存 · 60 GB 内存`
   来自采集机 `detectHardware()`（与设置屏硬件行同性质）。静态屏按参考图固定该文本；
   换机器/换显卡时这段文字会与真实首启不同，属预期差异，不是复刻误差。
2. **Latin/数字的 LCD 相位残差**（hw 492、步标数字 344、wordmark 60、h1/lead/skip 66）：
   与 m152/m153 的椭圆/图标 AA 同类，属**版本级残差**。本屏 CJK 主路径（5 个步骤名、
   两张卡标题/说明、下一步）逐像素 0；不要为 Latin 残差平移整段（实测会 2,603→5,328）。
3. **只复刻首屏**：其余 4 步的 body 内容（模型清单/设备枚举/角色向导/完成摘要）依赖
   异步数据，未纳入静态屏；共用外壳（顶栏/步骤条/底栏）已完整复刻。
4. **首启向导的可触发性**：`settings.setupDone=false` 才显示；已有配置时只能通过
   「设置 → 运行方式 → 重新运行配置向导」或手改 `tuling/settings.json` + 重启触发。
   参考图采集必须用独立空数据目录（且主题默认跟随系统，需要显式切深色）。
5. **并发屏共享 `fonts.rs`**：本轮与「创作画布」「演出编辑器」同时改动
   `src/skia_painter/fonts.rs`（新增 `SemiBold550` 与 `WordmarkBold` 两个档位，数组
   长度从 5 → 7）。新增字重会**移动后续档位的下标**，合并时必须以 `ALL_WEIGHTS` 为准
   重新跑全部已迁移屏（本轮已复跑 settings-models/runtime/chat/wardrobe，数字不变）。
6. **仓库级 `cargo fmt --check`**：本报告落盘时 `src/show_editor.rs`（并发代理的
   进行中文件）尚未 rustfmt，整包检查会报该文件的 18 处 diff；本屏与本次改动文件单独
   `rustfmt --check` 为 0 diff。
7. **参考图重采的非确定性**：同一状态下两次采集只有品牌位图（Chromium 128→30 GPU 缩放
   缓存）不同（497 px / max 17），整屏差异数 2,603 ↔ 2,629；重采还需要把窗口置前
   （否则 `page.screenshot()` 超时）。验收基准固定为提交的 `wizard-dark.png`
   （`E33C4652…72E9C2`）；换参考图必须同步更新本报告全部数字，不要单独重采某一通道。
8. **整包 `cargo test` 的 1 项外部失败**：本报告落盘时 `show_editor::tests::draw_smoke_on_raster_canvas`
   断言「素材库 EDITOR_PANEL」（并发中的「演出编辑器」屏）失败，与本屏无关；本屏 6 项全绿，
   `cargo test --lib wizard::` 单独运行通过。合并前应等该并发屏修绿后再跑整包。

---

## 11. 产物清单

| 文件 | 说明 |
|---|---|
| `docs/pixel-ref/wizard-dark.png` | 参考图（2000×1250，深色，首启第 1 步） |
| `docs/pixel-ref/wizard-report.md` | 本报告 |
| `apps/desktop-egui/src/wizard.rs` | 整屏 Skia 绘制（新增） |
| `apps/desktop-egui/src/screens.rs` | `wizard` 路由挂 `skia`/`reference` + 守卫测试（最小改动） |
| `apps/desktop-egui/src/lib.rs` | `pub mod wizard;` |
| `apps/desktop-egui/src/skia_painter/fonts.rs` | 新增 `Weight::WordmarkBold`（Segoe UI Bold）与 `SKIA_TEXT_HINT` 标定开关 |
| `apps/desktop-egui/assets/fonts/segui-bold-wordmark-700.ttf` | Segoe UI Bold ASCII 子集（54 KB；生成入口 `tools/build-fonts.py --write`） |
| `apps/desktop-egui/tools/capture-reference-wizard.mjs` | 参考图 + DOM 采集 |
| `apps/desktop-egui/tools/probe-wizard*.mjs` | 首启状态/字体/逐字符探针（采集期一次性工具） |
| `apps/desktop-egui/tools/classify-screen-wizard.py` / `text-centroid-wizard.py` / `shift-scan-wizard.py` | 本屏验收三件套 |
| `apps/desktop-egui/out/wizard-dom.json` / `wizard-glyphs.json` | DOM 几何 / 逐字符位置证据 |
| `apps/desktop-egui/out/wizard-{classify,centroid,shift}.txt` | 本报告 §5/§6 的原始输出 |
| `apps/desktop-egui/out/wizard-skia.png` / `wizard-window.png` / `*-diff.png` | 渲染图与热力图 |
