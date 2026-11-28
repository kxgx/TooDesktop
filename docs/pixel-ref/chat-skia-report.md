# 「主窗口聊天页」屏幕 · Skia GPU 画笔迁移与像素复验报告

> 本报告**取代** `docs/pixel-ref/chat-report.md`（egui 画笔版）作为本屏验收数字：屏幕绘制
> 已全部迁移到 Skia GPU，旧 egui 绘制函数已从 `src/chat.rs` 删除；旧报告的 1.3987%
> （容差 ±2）是 egui 画笔口径，保留作历史对照。
>
> - 任务：把「主窗口聊天页」（`page='chat'`，`docs/ui-spec.md` §3.1 ★最高优先）从 **egui 画笔**
>   迁移到 **Skia GPU（Ganesh/GL）画笔**，与已完成的「设置 → 模型」同标准。
> - 工作目录：`apps/desktop-egui/`（重写 `src/chat.rs` 绘制层；新增
>   `tools/classify-chat-screen.py`、`text-centroid-chat.py`、`shift-scan-chat.py`；
>   `src/screens.rs` 仅 1 处注册 + 1 条守卫测试）
> - 参考图：`docs/pixel-ref/chat-dark.png`（Electron 原版实拍，1600×1000 CSS @125% = 2000×1250）
> - 验收基线：`docs/pixel-baseline.md`（文字 0；圆弧/图标 AA 允许版本级残差；单屏 ≤0.52%、无结构位移）
> - 迁移清单：`docs/skia-screen-migration-guide.md`

---

## 1. 结论（先看这里）

| 项 | 数值 |
|---|---|
| **容差 0 差异（离屏 GPU）** | **5,529 / 2,500,000 = 0.2212%**（基线 0.52%，**PASS**） |
| **容差 0 差异（窗口实拍）** | **5,529**（与离屏逐像素仅差 **2 px / delta 1**，见 §7） |
| 迁移前（egui 画笔，同一参考图，容差 0） | 108,419 = 4.3368%（`out/chat-check.png`，15:31） |
| 迁移前（egui 画笔，容差 ±2，历史报告口径） | 34,968 = 1.3987% |
| 最大通道差 | 100（仅 78 px >64；15.4% 的差异像素只差 1 级） |
| 差异包围盒 | (7,14)-(1979,1229)：全部落在文字/图标/圆角/图像边缘，无整块 |
| 1 物理像素线（顶栏/侧栏/头部/配置横条） | **0 差异**（4 个区域） |
| 1px 边框（对话面板/合成器 8 段） | **0 差异** |
| 文字 | 30 个文字区域合计 **932 px**；**13 个区域逐像素 0**（面包屑、侧栏导航 4 段、任务中心、状态、mic、h2、presence、permission、配置横条「下载本地模型」、消息 A3 第 1 行） |
| 图标 | 1,613 px（19 个）；**每个图标亚像素平移扫描最优位移都是 (0,0)** → 几何已对齐，残差为描边 AA |
| 圆弧 | 1,521 px：dock 端帽 396、打断按钮端帽 180、permission 胶囊 188、焦点环 138、发送圆钮 137（max **5**）、mic 端帽 107、面板/合成器/舞台圆角 279（max 4/1）、状态胶囊 80（max 1）、活动块 16 |
| 图像 | 1,355 px：品牌位图 386（Chromium 128→26 采样滤镜，已知版本级）+ 3 个头像 969（SVG 背景图缩放采样 AA） |
| 圆点 | 98 px（侧栏警告点 34、在线点 32、状态点 32）：参考图圆点被 Chromium 压成 8×9 设备像素椭圆 |
| **结构位移** | **无**：`shift-scan-chat.py` 全部 **65 个区域**最优位移 **(0,0)**；30 个文字区域里 29 个质心 \|dx\|≤0.1、\|dy\|≤0.03 设备像素，仅 wordmark 0.23（墨迹质量差导致的质心偏置，非位移） |
| 确定性 | 离屏连续两次 SHA-256 相同（`FE02E6C4…0EFC43`）；窗口连续两次 SHA-256 相同（`8E0736CC…BE8662`） |
| **双通道** | 窗口 vs 离屏：对参考图差异数**完全相同**（5,529）；两 PNG 只差 2 px（delta 1，头像裁剪边缘，见 §7.2） |
| 测试 / 格式 | `cargo test --release` **58 通过**（56 lib + 2 bin）；`cargo fmt --check` 0 diff |
| 回归 | `--skia-card` **912**（与基座基线一致，无退化）；其余占位屏正常 |

渲染/内存：离屏整屏 **≈0.9 s**（907 ms，含 GL/Skia 上下文创建 + 2000×1250 读回；与并发构建重叠时
1.36 s）；工作集 **≈180 MiB 峰值 / 52–70 MiB 空闲**。窗口路径复用 eframe 的 GL 上下文（每帧 4 个 Skia 帧）。

---

## 2. 接入方式

与「设置 → 模型」完全相同（`src/skia_painter/live.rs` + `screen.rs`，本屏未改挂载层）：

```text
screens::SCREENS[chat] = ScreenDef { skia: Some(crate::chat::draw), reference: Some(chat-dark.png) }
  └─ screens::render_screen → SkiaHost::paint(ui, chat::draw)
       ├─ 窗口：PaintCallback（ctx.content_rect() 整窗，FBO 0，SurfaceOrigin::BottomLeft）
       └─ 离屏：--skia-screen（隐藏 WGL + GPU surface，TopLeft，2000×1250）
```

`src/chat.rs` 迁移后只含：设计令牌 / 文案常量 / 几何基线 / **唯一入口 `pub fn draw(&mut Painter)`**；
旧 `render(ui)`、`install_once`、egui 画笔调用全部删除，不再双份维护。

---

## 3. 绘制层迁移要点（本屏新增经验，已回写迁移指南）

| 图元 | 处理 |
|---|---|
| 背景/舞台/面板/气泡/横条 | `fill_rect` / `fill_rrect`（几何基线 `rect_px` 吸附） |
| 不透明面板/按钮（对话面板、合成器、打断） | `border_rrect_over`（先边框色再内圆角，与 Chromium box 顺序一致） |
| 无填充胶囊（权限） | `stroke_rrect`（even-odd 环带） |
| 1 物理像素线/边框 | `fill_rect(..., y+HAIR)`：12 个区域 **0 差异** |
| 文字 | `text`/`text_spaced`（x **不吸附**、基线 `pixels::baseline`、逐字形 1/64 量化）；x 取 DOM 逐字 origin |
| 图标 | `Path::from_svg` + `snap(paint offset)`；尺寸/位置按 `out/dom-chat.json` 的 SVG rect 校正 |
| 语音 dock（含 mic/stop 按钮与图标） | **分数矩形**（见坑 17）：变换前吸附 + 分数平移，不能再用 `rect_px` |
| 发送圆钮 | 按 `opacity` 层的吸附矩形定圆心（见坑 18） |
| 头像 | 内联 SVG 背景图反解真实头部圆 `r=22.8`、圆心下移 `12.7072`，裁剪到头像圆（见坑 20） |
| 品牌位图 | 与设置屏共用 26×26 `FilterType::Triangle` 预缩放位图 |

### 3.1 本屏新坑（详见迁移指南 §2 的 16–21 条）

1. **`Painter` 的半透明色会二次预乘**：`Color32` 内部是预乘 RGBA，`Painter::paint` 又用
   `from_rgba_unmultiplied` 重建——直接传 `rgba(0xc9,0xb8,0xc4,0.55)` 会得到约 2.7% 的
   亮度（实测头像 (57,47,53)，应为 (135,118,129)）。**用不透明合成色**（本屏头像 #877681）。
2. **`transform: translateX(-50%)` 容器的绘制矩形**：Chromium 对**变换前**布局矩形吸附整设备
   像素，再施加分数平移。于是 dock/mic/stop 的实际矩形是 `561.3..826.9` / `569.3..724.5` /
   `734.9..818.9` CSS（不是 DOM 的 560.9/568.9/734.5），且必须按**分数**绘制
   （用 `rect_px` 会把端帽 AA 拉出 135 级差）。
3. **`opacity` 元素按吸附后的层矩形绘制**：发送圆钮（`opacity:.38`）的实际圆心是
   (1546.8, 923.6)（层矩形 (1911,1132)-(1956,1177) 的中心），不是 DOM 的 (1546.4, 923.9)。
4. **图标尺寸/位置必须从 DOM SVG rect 取**，egui 版是近似值：本屏 mic 图标 18@(591.7,925)
   （不是 16@592.7,926.8）、interrupt 13@753.3（不是 12@754.4）、权限图标 13@1415.4、
   名字下拉 14@1231.8、清空图标 x=1549.2（不是 1550.0）。尺寸错 2px 会带来 198 级差。
5. **egui 版的 +0.8 基线补偿要删除**：时间分隔与合成器小字在 egui 版各 +1 物理像素（质心
   实测 dy=+1.000）；Skia 直接用 `pixels::baseline` 后归零。
6. **头像是内联 SVG 背景图，不是矢量镜片**：`background-size:300% auto`、
   `background-position:50% 4%`、背景定位区 = padding-box 30.4 → 0.152 缩放 →
   头部圆 `r=150×0.152=22.8`、圆心 `(x+16, y+28.7072)`；身体矩形上缘在头像外。
   直接画圆 + `clip_rrect`（圆）比 egui 版 24 段折线更准（头像残差 317/325/327，max 57）。

---

## 4. 归零迭代记录（每轮都落盘复验）

| 轮次 | 容差 0 差异 | 动作 | 关键变化 |
|---|---:|---|---|
| 基线（egui 画笔） | 108,419（4.3368%） | — | 文字/图标 AA 为主 |
| 1 | 10,772（0.4309%） | 首版 Skia 绘制（机械替换全部画笔） | 一次通过 0.52% 基线；3 个头像 ~1200 px/个（alpha 二次预乘） |
| 2 | 6,078（0.2431%） | 头像改不透明合成色 + 删 2 处 +0.8 基线补偿 + 打断 x 772.0→772.3125 + 发送圆心回 (1546.8,923.6) | 头像 1200→320/个；时间/小字归零 |
| 3 | 5,554（0.2222%） | **图标几何按 DOM SVG rect 校正**（mic 18/stop 13/权限 13/名字 14/trash 1549.2）+ **dock 三个分数矩形** + 发送圆心按层吸附 | 最大差 198→100；dock 端帽 max 135→14 |
| 4 | **5,529（0.2212%）** | 焦点环半径回 11.2（10.6 实测更差）、dock stop 图标回吸附、wordmark/头像参数回参考值 | 稳定终值 |

失败并回滚的实验（记录以免后人重踩）：
- 全局图标去吸附：5,556→5,859（icon 1,640→1,943）→ 吸附是对的。
- 焦点环半径 10.6（超采样拟合最优）：5,548→5,548 但 arc 1,528→1,528、max 79 → 实际渲染更差，回 11.2。
- 打断文字改灰度 AA：文字 max 28→93（参考图有明确彩色亚像素边，是 LCD）→ 回 LCD。
- wordmark x +0.18：337→610（质心偏差来自墨迹质量，不是原点）→ 回 58.19。

---

## 5. 差异归因（5,529 px）

`python tools/classify-chat-screen.py out/chat-skia.png`（互不重叠区域，每个像素只归一类）：

| 类别 | 差异 | 区域数 | 最大差 | 归因 |
|---|---:|---:|---:|---|
| SVG 图标描边 | 1,613 | 19 | 100 | m152/m153 描边覆盖率 AA；**19 个图标逐个亚像素平移扫描最优位移全部 (0,0)** → 几何/尺寸/线宽已对齐 |
| 圆弧/胶囊/焦点环 | 1,521 | 49 | 61 | dock 端帽 396（max 14/16）、打断端帽 180（max 16）、permission 188（max 10）、焦点环 138（max 61）、发送 137（max 5）、mic 端帽 107（max 14）、面板/合成器/舞台圆角 279（max 1/4）、状态胶囊 80（max **1**）、活动块 16 |
| 文字 | 932 | 30 | 79 | 见 §5.1：wordmark 337 + 打断 330 + 时间 137 占 86% |
| 图像 | 1,355 | 4 | 57 | 品牌位图 386（预先存在的版本级残差）+ 3 个头像 969（SVG 背景图缩放 AA） |
| 圆点 | 98 | 3 | 83 | 参考图 7px 圆点在 125% 下被压成 8×9 设备像素椭圆（侧栏警告点 max 83） |
| 1px 边框 | **0** | 8 | 0 | 对话面板/合成器四边逐像素一致 |
| 1px 线 | **0** | 4 | 0 | 顶栏/侧栏/头部/配置横条逐像素一致 |
| 未归类 | 10 | 1 | 0 | 按钮圆角旁 2–3 px 覆盖率差 |

差异强度：`delta=1` 852（15.4%）、`2–4` 905（16.4%）、`5–16` 1,688（30.5%）、
`17–64` 2,006（36.3%）、`>64` 78（1.4%），最大 100。
**最小可见差异 = 描边/字形边缘 ±1 覆盖率级**。

### 5.1 文字（932 px；30 个区域中 13 个逐像素 0）

- **逐像素 0（13 段）**：面包屑「聊天」、侧栏「角色/聊天/我的壁纸/AI 创作」、「任务中心」、
  状态「语音未开启」、dock「开始语音聊天」、h2「图零零」、presence「本地运行」、
  permission「只聊天」、配置横条「下载本地模型」、消息 A3 第 1 行（发生什么了…）。
- **≤30 px**：其余 6 条消息（3/4/4/4/6/7/14）、placeholder 8、合成器小字 2、side-bottom2 14、
  setup-text 28、setup-cfg 24。
- **三处主残差**：
  1. **wordmark 337（max 79）**：与设置屏同源——Segoe UI Variable 实例化的墨迹质量比参考图
     多 3.7%（mass ratio 1.0372），位置质心偏 0.23 设备像素（不是位移）。版本级残差。
  2. **打断「打断」330（max 28）**：文字色 `rgba(255,255,255,.68)` 的 LCD 亚像素边缘相位与
     Chromium 的差异；位置质心 0.096 设备像素、平移扫描 (0,0)。改灰度 AA 会更差（max 93），
     按版本级残差记录。
  3. **时间分隔 137（max 50）**：仅出现在数字「0/2」的字形边缘（CJK「今天」逐像素 0），
     是混排数字前进量 <0.1 设备像素导致的 LCD 相位翻转，与设置屏 Latin 子串同类。
- 其余 128 px 分布在 9 段文字的个别标点/字形边缘（每段 ≤14 px），同属 m152/m153 覆盖率差。

### 5.2 图标（1,613 px；19 个；几何全部对齐）

逐个做 ±2 设备像素亚像素平移扫描，**最优位移全部 (0,0)**（没有任何位移能减少差异）。
残差全部为 1.65px 圆头描边在 m152/m153 的解析 AA 差；本屏最大 100（mic 图标）。
与设置屏 2,022 px / 21 图标同量级，属基线允许的版本级 AA 残差。

### 5.3 圆弧（1,521 px；max 61）

- **已按 Chromium 语义修正**：dock/mic/stop/hover 胶囊的分数矩形（坑 17）把 dock 端帽
  135 级差压到 14–16 级；发送圆钮按层吸附后 250→137 px、max 56→**5**。
- 剩余为 m152/m153 对圆角/胶囊端帽的覆盖率差：面板/合成器圆角 183 px 的 max 只有 **1–4**；
  状态胶囊 80 px max **1**。
- 焦点环 138 px（max 61）：直边 4 段逐像素 0，残差只在 4 个圆角；参考图的 outline 圆角
  不是标准 r=11.2 圆弧（超采样反解在 13.0–13.75 设备像素间无单峰），按形状差记录。

### 5.4 图像（1,355 px）

- **品牌位图 386（max 42）**：Chromium 128→26 设备像素的图像采样核不可精确复现（与设置屏
  完全相同的 386 px，采用同一份 `FilterType::Triangle` 预缩放），质心偏差 <0.1。
- **3 个头像 317/325/327（max 57）**：参考图是内联 SVG 背景图（圆 + 矩形）按 0.152 缩放后
  再裁剪；我们直接画同一个圆（Skia 解析 AA），形状/位置已对齐（平移扫描 (0,0)），差异只剩
  Chromium SVG 图像光栅化与直接路径光栅化的覆盖率差。

### 5.5 圆点（98 px）

参考图 7px 圆点在 125% 下不是正圆：侧栏警告点被压成约 8×9 设备像素（diff max 83），
在线/状态点 max 24/27，位置质心与参考图一致。与设置屏的警告点同类。

---

## 6. 结构位移检查（结论：无）

1. **逐元素亚像素平移扫描**（`tools/shift-scan-chat.py`，±2 设备像素、0.25 步长，
   判据=平均绝对误差）：**全部 65 个区域最优位移 (0,0)**——文字、图标、头像、胶囊端帽、
   焦点环、发送圆钮、圆点、位图都在列，没有任何“位移能解释”的差异。
2. **文字墨迹质心**（`tools/text-centroid-chat.py`，覆盖率加权）：30 个文字区域中
   **29 个** `|dx| ≤ 0.1`、`|dy| ≤ 0.03` 设备像素；仅 wordmark 0.23/0.04（墨迹质量偏置）。
3. **直线/边框逐像素**：4 条 1px 线 + 8 段 1px 边框 = **0 差异**；气泡直边同样逐像素一致。
4. **整块检查**：差异包围盒 (7,14)-(1979,1229) 内无实心块差异；热力图
   `out/chat-skia-diff.png` 上差异只沿字形/描边/圆角轮廓分布，无重影或错位文本。

---

## 7. 双通道与确定性

| 通道 | 命令 | 差异（容差 0） | SHA-256 |
|---|---|---:|---|
| 离屏（隐藏 WGL + GPU surface） | `--skia-screen out/chat-skia.png --screen chat` | **5,529** | `FE02E6C4…0EFC43` |
| 窗口（PaintCallback → FBO 0 → PrintWindow） | `--screenshot out/chat-skia-win.png --screen chat` | **5,529** | `8E0736CC…BE8662` |

### 7.1 确定性

- 离屏连续两次（`chat-skia.png` / `chat-skia-b.png`）**逐字节相同**（SHA 相同，pxdiff 0）。
- 窗口连续两次（`chat-skia-win.png` / `chat-skia-win2.png`）**逐字节相同**（pxdiff 0）。
- 窗口路径每次截图渲染 4 个 Skia 帧（`skia_frames=4`）。

### 7.2 两通道的 2 px 差异（本屏新观察）

两个通道 PNG 直接对比：**2 / 2,500,000 像素差 1 级**，位置 (1490,325)-(1496,325)——
恰好是头像裁剪 `clip_rrect` 的最上沿。其余 2,499,998 像素逐字节相同。
原因：FBO 0 用 `SurfaceOrigin::BottomLeft`（翻转 CTM）、离屏用 `TopLeft`，Skia 在**裁剪边界**
的覆盖率舍入在两种画布方向上可能差 1 级；对参考图的容差 0 差异数两者完全一致（5,529）。
设置屏没有裁剪圆所以此前是逐字节相同——**迁移含圆裁剪的屏幕时不要以 SHA 相同作为唯一判据**。

---

## 8. 已知残差与后续（不影响本次验收）

1. **m152 vs m153 的解析 AA**（沿用 `docs/pixel-baseline.md`）：图标 1,613 + 圆弧 1,521 的绝大
   部分属此类；拿到 m152 预编译包后重跑即可再降（无需改屏代码）。
2. **混合/数字文本的相位**（wordmark 337 + 打断 330 + 时间 137 ≈ 804 px）：字体实例化与
   LCD 相位差，属版本级；不建议为它逐段硬调（会引入新的相位错位）。
3. **品牌位图 386 + 头像 969**：图像采样核与 SVG 图像光栅化差；如需继续压，可把头像 SVG
   按 Chromium 的 `background-size` 光栅化成 91.2×206.72 CSS 位图再用双线性采样（预计可降到
   ~300 px），本屏未做。
4. **圆点形状**：给画笔加 `fill_ellipse` 并按 8.1×9 设备像素反解，预计 98→~20 px（可选）。
5. **焦点环圆角**：参考图 outline 圆角不是标准圆弧，若拿到 Chromium 的 outline 路径参数可直接画。

---

## 9. 复现

```powershell
cd apps/desktop-egui
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
cargo build --release

# 通道 1：离屏整屏（秒级迭代）
.\target\release\too-desktop-egui.exe --skia-screen out\chat-skia.png --screen chat

# 通道 2：窗口实拍（自动钉 125% + 客户区 2000×1250）
.\target\release\too-desktop-egui.exe --screenshot out\chat-skia-win.png --screen chat

# 逐像素对比（容差 0）
.\target\release\pxdiff.exe out\chat-skia.png ..\..\docs\pixel-ref\chat-dark.png --threshold 0 --out out\chat-skia-diff.png

# 分类 / 文字质心 / 逐区域位移扫描
python tools\classify-chat-screen.py  out\chat-skia.png  # → out/chat-skia-classify.txt
python tools\text-centroid-chat.py    out\chat-skia.png  # → out/chat-skia-centroid.txt
python tools\shift-scan-chat.py       out\chat-skia.png  # → out/chat-skia-shift.txt

cargo test --release      # 58 通过（56 lib + 2 bin）
cargo fmt --check         # 0 diff
.\target\release\too-desktop-egui.exe --skia-card out\skia-card.png   # 回归：仍 912（基线）
```

---

## 10. 文件清单（本次迁移）

| 文件 | 说明 |
|---|---|
| `apps/desktop-egui/src/chat.rs` | **重写绘制层**：令牌/文案/几何 + 唯一入口 `draw(&mut Painter)`；旧 egui 绘制删除；新增 Skia 相关测试（palette/verbatim/icons-SVG/基线/CPU 光栅冒烟） |
| `apps/desktop-egui/src/screens.rs` | `chat` 挂 `skia: Some(crate::chat::draw)`；删除 `chat::render` 分支；迁移守卫测试改为白名单（与并行迁移的 settings-runtime 合并） |
| `apps/desktop-egui/tools/classify-chat-screen.py` | **新增**：逐区域差异归类（互不重叠）+ 强度直方图 |
| `apps/desktop-egui/tools/text-centroid-chat.py` | **新增**：30 个文字块墨迹质心偏移（亚像素原点反推） |
| `apps/desktop-egui/tools/shift-scan-chat.py` | **新增**：65 个区域亚像素位移扫描（结构位移判定） |
| `apps/desktop-egui/out/chat-skia.png` / `-diff.png` | 离屏验收产物 / 热力图（容差 0） |
| `apps/desktop-egui/out/chat-skia-win.png` / `-win2.png` | 窗口实拍（两次确定性证据） |
| `apps/desktop-egui/out/chat-skia-classify.txt` / `-centroid.txt` / `-shift.txt` | 三类分析原始输出 |
| `docs/skia-screen-migration-guide.md` | 回写本屏 6 条新坑（半透明色预乘、变换容器、opacity 层、图标矩形、egui +0.8 补偿、头像 SVG） |
