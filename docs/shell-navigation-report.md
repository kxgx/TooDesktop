# 应用外壳真实导航报告（egui）

日期：2026-11-28。范围：`apps/desktop-egui` 交互模式的外壳导航（侧栏切屏 + 标题栏窗口三键 + Esc），
以及导航不改变 10 屏像素基线的证据。

## 1. 结论

- **侧栏切屏已可用**：点击侧栏「角色 / 聊天 / AI 创作 / 演出工作室 / 设置」分别切到
  `wardrobe / chat / creation-canvas / show-editor / settings-models`；命中矩形与各屏
  `draw_sidebar` 的绘制几何逐点相同（同一组常数，见 §2）。
- **标题栏三键已可用**：右上 138×44 条带命中最小化 / 最大化(还原) / 关闭，分别发送
  `ViewportCommand::Minimized(true)` / `Maximized(!当前状态)` / `Close`。
- **Esc 关闭窗口**；另外保留开发面板入口 `F1`（可折叠浮动窗口，交互模式默认收起）。
- **像素绘制零改动**：没有修改任何屏幕绘制模块；`--skia-screen` 10 屏 PNG 与改动前
  **SHA-256 逐字节一致**，且 10 屏全部仍在 0.52% 基线内（§4.3）。
- 新增单元测试 11 个（`shell_nav::tests`），默认 `cargo test` 不 spawn 任何子进程。

## 2. 命中表

坐标系：窗口客户区左上角为原点，1 逻辑点 = 1 CSS 像素（与 Skia 屏幕绘制同一套绝对坐标）。
所有矩形**左闭右开**（右/下边界不命中）。

### 2.1 侧栏（x = 9.0 .. 214.2）

| 命中矩形 (x0,y0)-(x1,y1) | 项 | 命中后动作 |
|---|---|---|
| (9, 58)-(214.2, 96) | 角色 | 切到 `wardrobe` |
| (9, 100)-(214.2, 138) | 聊天 | 切到 `chat` |
| (9, 142)-(214.2, 180) | 我的壁纸 | 无对应屏幕：只写回执（原版是桌面壁纸库页面，10 屏基线未包含） |
| (9, 184)-(214.2, 222) | AI 创作 | 切到 `creation-canvas` |
| (9, 226)-(214.2, 264) | 演出工作室 | 切到 `show-editor` |
| (9, 898)-(214.2, 931) | 任务中心 | 无对应屏幕：只写回执（原版是右侧弹层，不是页面） |
| (9, 931)-(214.2, 964) | 设置 | 切到 `settings-models` |

几何来源（绘制代码未改，仅复用同一组数值）：

- 主导航：`y = 58.0 + 42.0 * i as f32`，行高 38（`min-height:38px` + 4px gap），
  各行命中区与激活块 `rect(9.0, y, 214.2, y + 38.0)` 完全一致：
  `chat.rs:292-352`、`wardrobe.rs:1019-1043`、`show_editor.rs:554-594`、
  `creation_canvas.rs:1102-1191`、`settings_models.rs:477-525`、
  `runtime_settings.rs:343-388`。
- 底栏：任务中心 898..931、设置 931..964（33 高；`1000 - 侧栏 padding-bottom 12 -
  底栏 padding-bottom 24 - 2×33`）。设置 active 绘制块 `rect(9.0, 931.0, 214.2, 964.0)`
  与命中矩形逐值相同（`settings_models.rs:509`、`runtime_settings.rs:373`）。
- 单元测试 `labels_match_drawn_screen_constants` 还逐字校验 7 个项名与六块外壳屏的
  `SIDEBAR_NAV` / `SIDEBAR_BOTTOM` 绘制文案一致。

### 2.2 标题栏窗口三键（y = 0 .. 44）

| 命中矩形 (x0,y0)-(x1,y1) | 键 | 动作 |
|---|---|---|
| (1462, 0)-(1508, 44) | 最小化 | `ViewportCommand::Minimized(true)` |
| (1508, 0)-(1554, 44) | 最大化 / 还原 | `ViewportCommand::Maximized(!当前 maximized)`（egui 0.37 无 `ToggleMaximized`） |
| (1554, 0)-(1600, 44) | 关闭 | `ViewportCommand::Close` |

说明：

- 原版 Electron 使用 `titleBarStyle:'hidden'` + `titleBarOverlay:{height:44}`
  （`apps/desktop/main/index.ts:541,548`）：三键由 Windows 画在页面顶栏右上角，
  页面本身不画它们（所以 `docs/pixel-ref/*.png` 的页面截图里没有三键）。
  egui 版窗口保留原生标题栏（原生三键照常可用）；本实现把命中区放在原版
  overlay 的同一 3×46×44 条带（x=1462..1600），**不新增任何绘制**，复刻原版
  「顶栏三键」的点击语义。
- 条带宽度 3×46=138 来自 Windows 默认 caption 按钮宽度；顶栏高度 44 与
  `.appbar` / `--titlebar-height` 一致。

### 2.3 屏幕门控

只有画了对应外壳的屏幕才注册命中区（避免透明误触）：

| 屏幕 | 侧栏 | 顶栏三键 |
|---|---|---|
| `chat` / `wardrobe` / `show-editor` / `creation-canvas` / `settings-models` / `settings-runtime` | ✅ | ✅ |
| `wizard` | ❌（无侧栏） | ✅（同一 44px 顶栏 + 原版 overlay） |
| `music-mode` | ❌（模态背景拦截页面点击） | ✅（原生 overlay 不受页面模态拦截） |
| `floating-ball` / `rps` | ❌ | ❌（原版是独立窗口，不是主窗口外壳） |

## 3. 实现

### 3.1 新增 `src/shell_nav.rs`（唯一新增模块）

- 几何常数 + `HitRect`（左闭右开）+ `NavItem`（7 项）+ `WindowControl`（3 键）+
  `ShellHit`，以及纯函数 `hit_test(x,y)` / `hit_test_for_screen(id,x,y)`；
- `interact(ui, screen_id)`：把命中矩形注册成**不可见**的 egui 点击控件
  （`Sense::click()` + 手型光标），返回本帧点击到的 `ShellHit`；
- 不做任何绘制，不 spawn 子进程。

### 3.2 `src/main.rs`

- `ShellApp.current` 改名/状态化为 `current_screen: &'static ScreenDef`；
  **交互模式启动默认 `screens::default_screen()` = `chat`**（与改动前相同；
  `screens.rs` 未改）。`--screen` 仍决定启动屏。
- 交互模式：`CentralPanel` 内先照旧 `screens::render_screen`，再注册命中区；
  命中侧栏 → 设置 `current_screen` 并请求重绘（下一帧绘制目标屏，绘制代码原样）；
  命中三键 → 发 viewport 命令。
- 键盘：`Esc` → `ViewportCommand::Close`；`F1` → 开发面板开/关。
- 交互模式的 Skia 宿主改为 `SkiaHost::full_window()`，让屏幕按绝对坐标铺满整窗
  （原左侧开发面板会把 224px 侧栏裁掉，导致真实侧栏导航不可达）。
- 开发面板从固定左侧 `Panel` 改为**浮动 `egui::Window`**（默认收起，F1 打开），
  保留 10 屏切换、状态回执与「截取当前屏幕 PNG」按钮。只影响交互模式。
- 截图模式（`--screenshot` / `--skia-screen`）不注册导航、不显示开发面板；
  `--screen` 语义不变；交互模式与 `--screenshot` 无 `--screen` 时都默认
  `screens::default_screen()` = `chat`，`--skia-screen` 无 `--screen` 时仍默认
  `settings-models`（原行为，未改）。
- 命中区注册在 `ui.set_clip_rect(ctx.content_rect())` 之后：`CentralPanel` 默认
  8pt 内边距会把贴边的顶栏/关闭键裁掉；该调用只在交互模式、不参与绘制。
- 未迁移项（我的壁纸 / 任务中心）点击只更新开发面板回执，不切屏。

## 4. 验证

### 4.1 `cargo fmt --check`

见 §4.5（最终结果）。

### 4.2 单元测试（不 spawn 子进程）

`cargo test --lib shell_nav`：**11 passed / 0 failed**。

覆盖：

- 5 个映射项中心点 → 正确 `ShellHit` 且目标屏已注册；
- 我的壁纸 / 任务中心中心点 → 命中但 `screen_id() == None` 且有原因回执；
- 7 个侧栏项中心点全部命中；
- 侧栏左右/上下边界、4px 行间隙、底栏上间隙、y=964 以下不命中；
- 窗口三键中心点 → 正确键；精确矩形 1462/1508/1554/1600；
- 窗口键条带左边、右缘、下缘、y<0、y=44 不命中；
- 侧栏与顶栏不重叠；屏幕门控表与 `screens::SCREENS` 全量一致；
- 7 个项名与六块外壳屏绘制常量逐字一致；
- 侧栏几何自洽（224-9-0.8、44+14、38+4×42、1000-12-24-2×33）。

### 4.3 `--skia-screen` 10 屏逐字节回归

基线：改动前 release 二进制渲染到 `apps/desktop-egui/target/shell-nav-evidence/baseline/`；
改动后同一命令渲染到 `.../after/`，并在最终源码树上重编 release 后再次渲染到 `.../final/`。
逐文件 SHA-256 比较（after 与 final 均与 baseline 相同）：

| 屏幕 | 改动前 SHA-256（前 16 位） | 一致 | 相对参考图差异 |
|---|---|---|---|
| chat | `FE02E6C4BC162F9D…` | ✅ | 0.2212% PASS |
| wardrobe | `AD805932297A7766…` | ✅ | 0.1622% PASS |
| show-editor | `13775FC1FC345358…` | ✅ | 0.5109% PASS |
| creation-canvas | `65C585DE855B8AB2…` | ✅ | 0.3794% PASS |
| settings-models | `E7E40ADFA2D31CEE…` | ✅ | 0.1884% PASS |
| settings-runtime | `6532ACDEFE1C7D15…` | ✅ | 0.1577% PASS |
| wizard | `784FA03893737FD0…` | ✅ | 0.1041% PASS |
| floating-ball | `D2967CF7089839B0…` | ✅ | 0.0838% PASS |
| rps | `2997C14EE51B3B13…` | ✅ | 0.1803% PASS |
| music-mode | `134E7E4DC1A3AF93…` | ✅ | 0.1708% PASS |

- 10/10 PNG **字节数与 SHA-256 均与改动前一致**；全部 PASS 0.52% 基线。
- 额外先做了同版本二跑确定性校验（chat / settings-models / music-mode 三次渲染
  SHA-256 相同），排除渲染非确定性。
- 完整哈希与日志：`target/shell-nav-evidence/baseline/baseline.json`、
  `target/shell-nav-evidence/after/after.json`、
  `target/shell-nav-evidence/final/final.json`（构建产物目录，不随源码提交）。

### 4.4 交互模式实机冒烟（100% DPI，1600×1000 客户区）

用 Win32 `PostMessage` 对 release 窗口发真实鼠标/键盘消息，并在每一步截客户区 PNG
（`target/shell-nav-evidence/live/`）：

| 操作 | 观察结果 |
|---|---|
| 启动（无参数） | 默认 `chat`，开发面板收起，整窗屏幕可见；与初始截图逐像素一致 |
| 点侧栏「设置」 | 切到 `settings-models`；侧栏设置 active 块颜色 `(53,37,46)` = `--accent-wash` |
| 点侧栏「聊天」 | 切回 `chat`，截图与启动截图**逐像素一致**（重绘目标屏，像素不变） |
| 点侧栏「我的壁纸」 | 不切屏（截图与 `chat` 逐像素一致），仅写回执 |
| 以 `--screen show-editor` 启动，依次点 角色 / AI 创作 / 演出工作室 / 设置 / 聊天 | 5 次均切到对应屏幕；回到演出工作室时截图与初始截屏逐像素一致（证明 `--screen` 仍决定启动屏） |
| 点顶栏关闭区 (1577,22) | 进程退出 |
| 点顶栏最小化区 (1485,22) | `IsIconic=true`；`ShowWindow(SW_RESTORE)` 后恢复 |
| 点顶栏最大化区 (1531,22) | `IsZoomed=true`，客户区 2560×1369；再点同区恢复 1600×1000、`IsZoomed=false` |
| 按 Esc | 进程退出 |
| 按 F1 | 浮动开发面板出现（屏幕切换列表 + 回执 + 截图按钮），再按 F1 收起 |

### 4.5 全量 `cargo test` / `cargo fmt --check`

在最终源码树上串行执行（与同 checkout 的 P3 素材服务改动合并后）：

- `cargo fmt --check`：**exit 0**（本任务只改 `src/main.rs`、`src/lib.rs`、新增
  `src/shell_nav.rs` 与 docs）。
- `cargo test`：**exit 0**：
  - lib：**229 passed / 0 failed / 2 ignored**（其中 `shell_nav::tests` 11/11）；
  - bin：2 passed；
  - 集成测试目标默认全部 `#[ignore]`（`assets_ffmpeg` 2、`assets_smb` 1、
    `media_ffmpeg` 10；需要真实 ffmpeg/网络盘，不属默认套件）；
  - doc-tests：0。
- 默认套件不 spawn 子进程；媒体/素材集成测试的 `#[ignore]` 说明也保持原样。

### 4.6 `--screenshot` 冒烟

改动后 `too-desktop-egui --screenshot out.png --screen chat` 仍产出 2000×1250、
`PrintWindow ok=1 client=2000x1250`；与同屏 `--skia-screen` 离屏 PNG 仅 2 个像素
相差 1 个色阶（窗口采集的合成取整，非结构差异）。截图路径未受导航影响。

## 5. 遗留 / 边界

1. **我的壁纸 / 任务中心没有目标屏**：10 屏基线里没有对应页面（任务中心在原版是弹层）。
   命中仍注册（原版有反馈），但只更新开发面板回执，不切屏。若后续补屏，只需在
   `NavItem::screen_id()` 里填 id。
2. **窗口三键是「不可见命中区」**：像素参考图是 Electron 页面截图（原生三键不在页面里），
   为保持 10 屏逐字节一致，没有把三键画进屏幕；egui 窗口保留原生标题栏，原生三键仍可用。
   命中条带复刻原版 `titleBarOverlay` 几何（右上 138×44）。若以后改成无边框窗口自绘三键，
   命中矩形可直接复用，只需补绘制。
3. **绝对坐标前提**：屏幕绘制是固定 1600×1000 CSS 绝对坐标；窗口缩到小于 1600×1000 时，
   超出客户区的命中区自然不可达（侧栏底栏在窗口高 <964 时也不可达），原生标题栏仍可操作。
   这与当前「像素级固定画布」的产品阶段一致。
4. **Esc 一律关窗**（即使开发面板打开）；未做「先关面板」的两级返回。
5. Tab 焦点导航 / 其它快捷键按任务要求未做；顶栏拖拽区域也未做。
6. 交互模式改为整窗 Skia 绘制 + 浮动开发面板：之前固定左面板会把 224px 侧栏裁掉，
   真实导航无法点到。仅交互模式变化，截图模式与所有像素产物不受影响。
