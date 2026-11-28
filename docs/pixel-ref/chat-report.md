# 「主窗口聊天页」像素级复刻 · 双侧截图对比报告

> **历史报告（egui 画笔版，已被取代）**：本屏已迁移到 Skia GPU 画笔，当前验收数字与
> 归因见 `docs/pixel-ref/chat-skia-report.md`（容差 0：5,529 / 2,500,000 = 0.2212%）。
> 本文件的 1.3987% 是 egui 画笔 + 容差 ±2 口径，仅作历史对照。

> 对象屏：TooDesktop `page='chat'`（`TulingChatPage`，`docs/ui-spec.md` §3.1 ★最高优先）
> 对比双方：
> **A（参考）** `docs/pixel-ref/chat-dark.png` —— Electron 原版实拍（2000×1250 设备像素）；
> **B（复刻）** `apps/desktop-egui/out/chat.png` —— egui 复刻实拍（2000×1250）。
> 对比工具：`pxdiff`（每通道容差 ±2，缺省），热力图 `apps/desktop-egui/out/chat-diff.png`。

---

## 1. 采集条件（双侧一致）

| 项 | 值 |
|---|---|
| 窗口/视口 | 1600×1000 CSS（egui 窗口 inner size；Electron 客户区同尺寸） |
| DPI | 125%（物理 2000×1250，双侧截图均为设备像素） |
| 主题 | 深色（`docs/theme.json` colors.dark，Studio v6 后最终值，见 R1） |
| 参考图状态 | 聊天页；未配置对话模型（显示缺模型横条）；默认角色图零零；`语音未开启` 空闲态；侧栏「聊天」保留焦点环 |
| 采集方式 | A：Playwright over CDP 导航聊天页后 `page.screenshot(scale:'device')`；B：`too-desktop-egui.exe --screenshot out/chat.png --screen chat`（PrintWindow 客户区） |
| 确定性 | 连续两次采集 `out/chat.png` 与 `out/chat-b.png` pxdiff = **0 像素**（`out/chat-determinism.diff.png`） |

参考图几何/文案实测值：`apps/desktop-egui/out/reference-geometry-chat.json`（1600×1000 CSS，DOM
`getBoundingClientRect` + Range 行盒 + computed style）。

## 2. pxdiff 最终数值

```
尺寸: 2000x1250
每通道容差: ±2
差异像素: 34968 / 2500000（1.3987%）
差异包围盒: (7, 14) - (1979, 1229)  宽 1973 高 1216
最大通道差: 204
热力图: apps/desktop-egui/out/chat-diff.png
```

## 3. 差异归因分类（`tools/classify-chat-diff.py` 逐像素归类）

| 类别 | 差异像素 | 占比 | 判定 |
|---|---:|---:|---|
| 文字（字形抗锯齿边缘） | 29 640 | 84.8% | **可接受**：同字体/字号/字重/基线，仅 DirectWrite ClearType（亚像素彩色边）与 egui/skrifa 灰度 AA 的覆盖度差异；无字形位移（§4.2） |
| 图标/图像（描边与头像剪影 AA） | 3 536 | 10.1% | **可接受**：lucide 同路径同 1.65 线宽；头像为角色图像（矢量镜片近似，见 §4.5） |
| 结构（色块/边框/圆角弧） | 1 792 | 5.1% | **可接受（纯圆角/胶囊弧线 AA）**：42 条直边与 1px 边框逐像素一致（§4.1）；结构连通域全部为圆角端帽（§4.3） |

## 4. 结构/几何/色块 0 位移证据

### 4.1 直边与 1px 边框逐像素一致（`tools/calib-chat.py`）

**42 条**直边/边框（逐物理行/列比较，容差 0）**全部 0 差异**，含：

- 外壳：顶栏底边（物理行 54）、侧栏右边（列 279）；
- 舞台：上/下/左/右边（行 76/1229、列 300/1434）；
- 对话面板：上/下/左/右 1px 边框（行 76/1229、列 1456/1980）；
- 头部下边框（行 176）、缺模型横条下边框（行 237）；
- 焦点环四边（行 122/176、列 8/271）与「聊天」active 底四边（行 126/172、列 12/267）；
- 合成器外框四边（行 1124/1185、列 1472/1964 的直线段）；
- 消息气泡（助手 1/3、用户 1 的直线边）、状态胶囊四边、语音 dock 上下边。

### 4.2 关键区域平移相关性全 0（35 个区域，±3 物理 px 搜索）

- 文案 25 处：字标、面包屑、侧栏项、状态、dock 按钮、角色名、在线态、权限、缺模型横条三段、
  时间分隔 ×2、消息 8 行、placeholder、合成器小字；
- 图标 10 处：logo、appbar 图标组、下拉箭头、权限图标、对话设置、清空、dock mic/stop、
  合成器 mic、发送箭头。

**35/35 个区域最优偏移 = (0,0)**，即所有文字/图标/控件均无整块位移。

### 4.3 结构差异连通域全部为圆角/胶囊弧线

结构差异 1 792 px 分为 **115 个连通域**；最大连通域 192 px（发送圆钮 36.8×36.8 的整圈圆周），
**所有连通域最大包络边长 44.0 CSS**（恰为 44px 高胶囊按钮的端帽弧区），远小于任一被检查直边
（≥200 CSS）——不存在任何整条直边/1px 边框位移。热点全部落在：

- dock 两个胶囊按钮的左右端帽（r=22）；
- 发送圆钮（r=18）与合成器 4 个 r=16 圆角；
- 焦点环 4 个角、对话面板/舞台 4 个 r=16 圆角；
- 6 个气泡的 r=12 圆角、状态/dock/权限胶囊端帽。

### 4.4 色块颜色一致（参考图实测 → `chat.rs` 令牌/合成色）

外壳/页面/舞台/面板/气泡/配置横条/合成器/发送钮/打断钮/dock 的取样点双侧 RGB 完全相等；
配置横条下边框 `#a16379`、头部下边框 `#303034`、合成器边框 `#414149` 与参考图逐像素同列。

### 4.5 头像（角色图像）单独归因

头像为角色图像而非 UI 图形。复刻用「头像圆 ∩ 人物剪影镜片」矢量近似：对参考图做 alpha=0.5
边界拟合得 head 圆半径 22.8、圆心头像中心下方 12.35px，绘制后剪影边界与参考图误差 < 0.6px；
三个头像差异 252/269/253 px（平移相关性 2 个为 ±1 物理像素 AA 平局），归入图标/图像类。

## 5. 迭代对齐记录

| 轮次 | 差异占比 | 修复内容 |
|---|---:|---|
| 1 | 1.4435% | 首版整屏复刻（外壳/舞台/对话面板/消息/合成器） |
| 2 | 1.4100% | 焦点环外扩 3.2px + 环带 2 物理像素（半径 11）精确合形；时间/合成器小字基线 +1 物理像素；mic/stop/trash 图标位置校正；stop 方块图标 12px；头像剪片改圆 |
| 3 | 1.4086% | 文本 gamma 扫描（0.65→1.0，最优 0.80）校准字重 |
| 4 | 1.4065% | 状态点/在线点/异常点子像素圆心校准；权限与 dock 图标微调；头像 alpha 拟合 |
| 5 | 1.4038% | 发送圆钮圆心校准（圆周差异 196→132 px） |
| 6 | 1.4012% | 头像 head 圆心/半径按 alpha=0.5 边界重拟合 |
| 7 | **1.3987%** | stop 文案与 textarea placeholder x 相位校准（全部关键区域偏移归 0） |

## 6. 文案与数据

- 全部文案逐字取自 `docs/ui-spec.md` §3.1/§3.0，`text_is_verbatim_from_spec` 测试锁定：
  角色名 `图零零`、`本地运行`、`只聊天`、`语音未开启`、`开始语音聊天`、`打断`、
  `尚未配置对话模型。`、`下载本地模型`、`自己配置在线服务`、
  `和图零零说点什么…`、`Enter 发送 · Shift+Enter 换行`、`今天 09:20` / `今天 10:05`；
  6 条消息文本（多行消息按参考图实测换行位置切分，拼接后逐字等于规范原文）。
- 静态数据与参考图一致：本地运行态、空闲语音、未配置模型、默认角色、聊天历史 6 条。
- 复刻屏不包含 hover 才出现的复制按钮（参考图中 opacity:0，未绘制）与滚动条（内容未溢出）。

## 7. 工程化保障

- `cargo build --release`：通过；`cargo fmt --check`：通过。
- `cargo test`：**36 通过 0 失败**（含聊天屏的 palette 与 `docs/theme.json` 一致性（R1）、
  逐字文案、图标表完整性、Blink 基线规则、无头渲染冒烟）。
- 与样板屏复用同一套基建：`settings_models.rs` 的字体实例（400/500/600/650 + wordmark）、
  lucide 图标路径矢量描边（stroke-width 1.65）、物理像素吸附、Blink 行盒基线公式；
  本屏只新增 `chat.rs` 并做最小 `pub(crate)` 可见性调整。
- 字体：`tools/build-fonts.py` 实例化字重；图标：`tools/extract-icons.mjs`（本屏用到的
  `MessageCircle`/`Settings2`/`Trash2`/`ChevronDown`/`Mic`/`Square`/`ArrowUp` 均已在表内）。

## 8. 遗留风险

1. **字形光栅差不可消除**：ClearType 亚像素 AA（彩色边）与 egui/skrifa 灰度 AA 的覆盖度算法不同，
   文字差异恒为字形轮廓细边（29 640 px，占差异 84.8%）；换同一光栅器不现实。
2. **图标描边/头像图像 AA**：lucide 圆头描边与头像剪影边缘保留 1–2px 光栅差；头像为矢量近似，
   2 个采样点存在 ±1 物理像素的 AA 平局（无几何位移）。
3. **圆角/胶囊弧线 AA**：r=12/14/15/16/18/22/30 的圆角过渡保留 2–3px 光栅差；直边与 1px 边框已
   逐像素一致（42/42 条 0 差异）。
4. **字重 gamma 为实测标定**（0.80）：依赖当前 `assets/fonts` 实例与 egui 字体光栅器；换字体
   构建或升级 egui 需重跑 gamma 扫描（记录见 `out/chat-gamma-sweep.txt`）。
5. **静态示例数据**：消息/时间/模型状态为参考图采集态；运行时数据变化需重采参考图并更新
   `reference-geometry-chat.json`（几何/文案常量集中在 `chat.rs` 顶部）。
6. **交互态未实现**：本屏是静态像素复刻，hover/focus/滚动/发送等运行时行为不在范围内；
   焦点环与 active 态按参考图静态绘制。

## 9. 文件清单

| 文件 | 说明 |
|---|---|
| `docs/pixel-ref/chat-dark.png` | 参考图（Electron 原版，2000×1250） |
| `docs/pixel-ref/chat-report.md` | 本报告 |
| `apps/desktop-egui/out/chat.png` | egui 复刻截图（2000×1250） |
| `apps/desktop-egui/out/chat-diff.png` | pxdiff 热力图 |
| `apps/desktop-egui/out/chat-b.png`、`chat-determinism.diff.png` | 采集确定性证据（0 差异） |
| `apps/desktop-egui/out/chat-classify.txt`、`chat-calib.txt`、`chat-gamma-sweep.txt` | 归因/几何/字重标定输出 |
| `apps/desktop-egui/out/reference-geometry-chat.json` | 参考图几何/文案实测（已有资产） |
| `apps/desktop-egui/src/chat.rs` | 聊天页像素级复刻实现（布局/令牌/字体/头像/测试） |
| `apps/desktop-egui/src/screens.rs` | `--screen chat` 路由接入（1 处分支） |
| `apps/desktop-egui/src/lib.rs` | `pub mod chat` 注册 |
| `apps/desktop-egui/src/settings_models.rs` | 仅把 8 个绘制 helper 提升为 `pub(crate)`（无行为改动） |
| `apps/desktop-egui/tools/classify-chat-diff.py`、`calib-chat.py` | 差异分类与几何标定复核脚本 |
| `apps/desktop-egui/out/cmp-chat-*.png`、`zoom-*.png` | 目视复核裁剪（参考/复刻对照） |
