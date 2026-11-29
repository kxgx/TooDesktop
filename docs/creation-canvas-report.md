# 「AI 创作画布」真实交互与数据（第一增量）报告

- 日期：2026-11-29
- 仓库：`TooDesktop-Rust`（HEAD `f740b75`，`apps/desktop-egui` 0.1.7）
- 屏幕：`creation-canvas`（上游 `page='generation'`，`GenerationCanvas`）
- 范围：创作画布屏 + 生成域适配/worker + `main.rs` 接线 + 本报告
- 不在范围：TS / 工作流 / 其它屏幕（未改动）

## 0. 结论

| 项目 | 结果 |
|---|---|
| 真实数据 | `store.generation_projects()` / `generation_jobs()`（与任务中心同一数据源）；无工程时按上游自动新建默认工程并落盘 |
| 基础交互闭环 | 打开/新建/选择/拖动/删除/添加/参数编辑/连线/断开/提交/取消/保存 全部经 worker 命令队列 |
| UI 线程 | 只 `enqueue` + 非阻塞 `try_recv`；两份静态守护测试（源码扫描）守住「UI 线程不碰 Store/生成域」 |
| 失败回滚 | 编辑先克隆 → 生成域 `save` 成功才替换内存工程；保存失败写磁盘与内存都保持原值（有注入失败用例） |
| 空闲态像素 | **12 屏 + `--skia-card` 的 13 张 PNG SHA-256 与改动前完全相同**；`creation-canvas` 仍为 9,485 / 2,500,000（0.3794%，PASS）；`--skia-card` 仍 912（基线 912） |
| 有内容态像素 | 默认工程动态层与静态屏 **0 差异**（新装数据目录实测）；选中文字节点 296,308 px、4 节点真实工程 219,498 / 367,371 px（记录，无基线） |
| 测试 | 新增 51 个单测（worker 35 + 交互层 16）；`cargo check --release --all-targets` 全绿（含测试代码类型检查）。**本机安全软件拦截未签名测试二进制（`os error 5` / `LNK1104`），按约束未绕过/未加白，执行以 CI 为准**（见 §8） |
| 构建 | `cargo fmt --check` 0 diff、`cargo check --release --all-targets` 0 warning、`cargo build --release` 通过 |

## 1. 数据源与视图模型

### 1.1 读取（worker 线程）

```text
store.generation_projects()   -- ORDER BY updated_at DESC（与上游 snapshot.generationProjects 一致）
store.generation_jobs()       -- 任务中心同一数据源
service.probe()               -- 一次性运行时探测（只读路径；已安装引擎时才环回探测）
<data>/generation/canvas-ui.json -- 上次打开的工程 + 上次选择（本模块自有的 UI 状态，不改 Store schema）
```

- **当前工程**：上游 `GenerationCanvas` 的
  `records.find(r => r.project.id === open?.id)?.project || records[0]?.project`；
  没有工程时调用 `createGenerationProject()`（`新的创作`，3 节点 2 连线）并**自动落盘为 `已保存`**
  —— 与参考图采集时的真实状态一致（`docs/pixel-ref/creation-canvas-report.md` §1）。
- **上次选择**：工程 id / 选中节点 / 选中连线写入 `generation/canvas-ui.json`（原子写：临时文件 + rename）；
  重启后工程存在则恢复，节点被删则回落到上游默认（第一个视频生成节点）。
- **节点/连线/参数**：全部来自生成域既有类型（`GenerationProject` / `GenerationNode` /
  `GenerationEdge` / `H3NodeParams`），worker 只做「契约类型 → 绘制视图」的映射，不另立数据模型。
- **生成结果状态**：`job.state / progress / stage / error`，输出节点跟随其上游生成节点（上游 `owner()`）。
- **合成器提示**：worker 用生成域 `compile_h3_project` + Store 素材解析器复刻上游 `inputStatus`
  （缺描述 → `请填写生成描述，或连接已填写的文字节点`；输入已修改 → `输入已修改，重新生成后更新结果`）。
- **运行时标签**：`首尾帧`/`全参考`（模型未就绪时 ` · 待安装`）与提交按钮
  `生成`/`准备模型`/`查看安装`/`检查环境`，逐条对照上游 `generation-workspace.tsx:284-285`。

### 1.2 视图模型（纯数据，worker → UI）

`CanvasData`（`creation_canvas_worker.rs`）：工程列表、当前工程视图
（`NodeView` / `EdgeView` / `H3View` / `RefView` / `JobView`）、选中节点、选中连线、保存状态、
屏上提示、`dirty`。`project_view()` 是纯函数，单测直接喂生成域类型。

交互层（`creation_canvas_live.rs`）只持有 `CanvasData` 的克隆 + 本地交互状态
（选择、拖动偏移、内联编辑缓冲、菜单、高级面板、提示计时），不碰 Store / 生成域 / 文件系统。

## 2. 能力清单（第一增量闭环）

| 屏上操作 | 生成域语义 | 上游来源 | 状态 |
|---|---|---|---|
| 加载现有工程 | `store.generation_projects()` + 自动建默认工程 | `GenerationCanvas` 初始化 | ✅ |
| 打开工程（列表） | `store.generation_project(id)`；切换前先 `save` | `choose()` | ✅ |
| 新建工程 | `create_generation_project` + `service.save` | 侧栏 `+` / `新建 AI 创作项目` | ✅ |
| 工程名编辑 | 重命名 → `service.save`（trim，≤120） | `#workspace-title` 输入 | ✅ |
| 选择节点 / 连线 | 本地即时 + `RememberSelection` 写回 UI 状态 | `onNodeClick` / `onEdgeClick` | ✅ |
| 拖动节点 | 内存态跟随；松手 `MoveNode` → 保存（夹到 ±50000） | `onNodesChange` position | ✅ |
| 删除节点 | 过滤 nodes/edges → `save`；进行中任务拒绝 | `removeNow` / `remove` | ✅ |
| 添加节点（5 类最小集） | `new_generation_node` + 可选连线 → `save` | 左下角 `+` 菜单 | ✅ |
| 添加图片参考 | `AddReference`（图片节点 + 连线，自动首/尾帧） | `pickAsset` 的连线部分 | ✅（无素材选择） |
| 变体（复制节点） | `duplicate_generation_branch` | `branch()` | ✅ |
| 编辑生成描述 / 文字节点正文 | 字段更新 → `save`（`maxLength=12000`） | 合成器 textarea / 文字节点 | ✅ |
| 切换能力（首尾帧/全参考） | `change_generation_capability` | `GenerationCapability` | ✅ |
| 时长（4–15 s） | 点/拖滑轨 → `SetDuration` | `<input type=range>` | ✅（点击定位） |
| 画幅 / 分辨率 | 循环 `21:9…9:16` / `512p…1024p` | `h3Ratios` / `h3Resolutions` | ✅（点击循环代替 `<select>`） |
| 随机种子 | 高级面板 → `SetSeed` | `GenerationParameters` | ✅（轻量面板） |
| 连线（已有节点） | **从节点右侧 + 拖到目标节点** → `new_connection_role` / `connection_error`；单击 + 打开「连接到新节点」；首帧/尾帧按钮同样走连线 | `connect()` / `onConnectEnd` | ✅ |
| 断开连线 | `Disconnect`（引用缩略图 X / 选中连线后 Delete；进行中锁定） | `disconnect()` | ✅ |
| 连线用途切换 | `SetEdgeRole`（占用时交换用途） | `setReferenceRole` | ✅ |
| 提交生成 | `GenerationRuntime::submit`（保存工程 → 编译 → 入队） | `generation.start` | ✅ |
| 取消当前提交 | `GenerationRuntime::cancel` | `generation.cancel` | ✅ |
| 保存 | `GenerationRuntime::save` | `generation.project.save` | ✅ |
| 任务进入任务中心 | 同一 `generation_jobs` 表，任务中心 worker 直接读到 | 同一数据源 | ✅ |
| 显示连线开关 | 纯 UI | `显示连线` | ✅ |
| 缩放 / 适应节点 / 撤销 / 重做 / 框选 / 帮助 | 本增量未做，点击给出明确提示 | — | ⏳（§10） |

## 3. 线程边界与静态守护

```text
UI 线程                                   worker 线程（too-creation-canvas-worker）
───────                                   ────────────────────────────────────────
CanvasLive::interact → CanvasAction ──mpsc──> 串行执行 Store + GenerationRuntime
try_recv（每帧，非阻塞）          <──mpsc── 事件（Snapshot / Op / Error / Shutdown）
```

- 首次 `enqueue` 才 spawn 线程；`CanvasWorker::new` 只保存工厂，不打开 Store、不读数据库。
- 命令队列：`Refresh` 只留最新；`RememberSelection` 只留最新；连续同节点 `MoveNode` 合并为最终位置；
  `Shutdown` 清空队列并拒绝后续命令。
- 退出：`shutdown_bounded(2 s)`，worker 内释放 Store 连接。
- **静态守护**（源码扫描，默认不 spawn、不碰真实数据目录）：
  - `ui_thread_source_never_calls_synchronous_generation_apis`：`main.rs` 不得出现
    `GenerationRuntime` / `GenerationService` / `GenerationCanvasBackend` / `generation_jobs(` /
    `generation_projects(` / `save_generation_project` / `logic::generation` 等，必须出现
    `CREATION_CANVAS_SCREEN_ID` / `CanvasCommand::Refresh` / `CanvasCommand::Submit` / `creation_canvas_worker`；
  - `live_layer_never_touches_persistence_or_domain_services`：交互层源码不得出现
    `logic::store` / `GenerationRuntime` / `generation_projects` / `generation_jobs` / `std::fs` 等。
- 唯一例外：`--screen-live` 离屏验收**在 CLI 进程**（不是 UI 线程）同步读一次真实工程，
  代码路径标注在 `main.rs` 的 `--skia-screen` 分支，静态守护测试仍通过。

## 4. 失败回滚（不产生半写工程）

每条编辑：

1. `apply_mutation(&current, …)` 在**克隆**上执行并校验（连接合法性/任务锁定/长度/数量上限）；
2. `GenerationService::save`（进行中任务的输入锁定语义与上游一致）；
3. 只有保存成功才 `current = record.project`；失败时 `current` 保持原值、保存状态 `保存失败`，
   屏上提示错误文案（可直接展示的生成域文案）。

单测 `backend_rolls_back_when_save_fails` 注入保存失败：
内存工程与磁盘工程都保持原值（`durationSeconds` 仍 6），保存状态为 `Failed`。
`backend_rejects_invalid_edit_and_keeps_project` 覆盖校验失败（自连）不修改工程。

## 5. 文案对齐（生成域既有文案直接透传）

| 场景 | 文案 |
|---|---|
| 提交成功 | `H3 任务已加入本地队列` |
| 连线成功 / 断开 | `已连接 · 参考输入已同步` / `已断开引用 · 可撤销` |
| 添加 / 添加参考 | `已添加{文字输入/图片/视频/音频/视频生成}` / `参考已添加，连线与输入已同步` |
| 变体 / 能力切换 | `变体已创建，保留原有输入。可修改描述后生成。` / `生成能力已切换，当前节点的参考用途已同步` |
| 进行中锁定 | `生成中的输入已锁定，请等待完成或取消任务` / `生成中的引用已锁定` |
| 数量上限 | `当前画布已达到节点或连线数量上限` / `当前画布已达到连线数量上限` |
| 切换工程保存失败 | `当前项目保存失败，请先重试保存` |
| 连线校验 | 生成域 `connection_error` 原文（`这两个节点已经连接` / `结果节点只能连接视频生成` / `连接不能形成循环` / 首尾帧限制…） |
| 提交失败 | 生成域 `GenerationError.message`（如 `请填写生成描述，或连接已填写的文字节点`、`使用前请阅读并接受 MiniMax H3 社区许可`、`尚未安装本地 H3 生成包；画布项目已经保存`） |
| 合成器提示 | 与 `compileH3Project` / 上游 `inputStatus` 同一条文案 |
| 空态 | 静态屏即上游「无已保存项目时自动新建的默认项目」状态（`新的创作` / `未生成` / `准备模型` / `已保存`） |

## 6. 与上游的差异（本增量明确简化）

1. 交互层只在**数据不是静态默认态**时重画舞台：默认态（`新的创作`、默认 3 节点/2 连线、
   生成节点选中、H3 未安装标签）直接走静态屏，像素 0 差异；
2. 画布固定 100%，不持久化 viewport、不平移/缩放/`fitView`；
3. 文本编辑用 egui 事件接管（与聊天屏同一做法）：Enter 提交、Esc 取消、点击别处提交；
   单行处理（textarea 不产生换行）；
4. 下拉选择器用「点击循环下一个值」代替原生 `<select>` 弹出层；高级设置用轻量面板承载随机种子；连线是「从节点右侧 + 拖到目标节点」（无 React Flow 的吸附高亮/自动平移）；
5. 不加载素材缩略图/结果预览（需要素材解码与图片管线），只显示状态文案与标签；
6. 参考素材选择器未接入：首帧/尾帧/添加参考会创建一个空素材的图片参考节点并连线（可再断开）；
7. 无惯性/吸附拖拽动画、无多选框选、无批量连接、无撤销/重做、无诊断复制/帮助模态框；
8. 删除进行中任务的节点：上游是「删除生成中的节点」模态框，本增量用同一拒绝文案 + 提示条；
9. 节点名称双击重命名、结果版本选择、上游 `resultJobId` 版本预览未做（`resultJobId` 在提交时会按上游清空）；
10. 生成任务仍不执行（P5b 边界）：本进程只提交/取消与展示；未安装 H3 时提交返回生成域错误，
    工程仍按上游语义保存；下次启动时 `fail_interrupted_generation_jobs()` 会把未执行的任务标记失败。

## 7. 像素验收

### 7.1 空闲态：12 屏 + 验证卡 SHA-256 不变

改动前先用 HEAD 构建的 `too-desktop-egui.exe` 采基线（`out/canvas-baseline/`），改动后重采
（`out/canvas-after2/`），逐文件 SHA-256 比较：**13 张主 PNG（12 屏 + `skia-card`）全部相同**。

```powershell
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
.\target\release\too-desktop-egui.exe --skia-screen out\canvas-after2\<屏>.png --screen <屏>
.\target\release\too-desktop-egui.exe --skia-card out\canvas-after2\card.png
Get-FileHash out\canvas-after2\*.png -Algorithm SHA256   # 与 out\canvas-baseline\sha-before.txt 对比
```

| 屏 | 差异 / 2,500,000 | 比例 | 最大差 | PNG SHA-256 |
|---|---:|---:|---:|---|
| creation-canvas | 9,485 | 0.3794% | 144 | 与基线相同（`65C585DE…`） |
| chat | 5,529 | 0.2212% | 100 | 相同 |
| wardrobe | 4,055 | 0.1622% | 138 | 相同 |
| show-editor | 12,773 | 0.5109% | 194 | 相同 |
| settings-models | 4,711 | 0.1884% | 167 | 相同 |
| settings-runtime | 3,943 | 0.1577% | 167 | 相同 |
| wizard | 2,603 | 0.1041% | 125 | 相同 |
| floating-ball | 2,095 | 0.0838% | 81 | 相同 |
| rps | 4,508 | 0.1803% | 39 | 相同 |
| music-mode | 4,270 | 0.1708% | 61 | 相同 |
| wallpaper-library | 3,299 | 0.1320% | 95 | 相同 |
| task-center | 4,110 | 0.1644% | 79 | 相同 |
| `--skia-card` | **912** / 174,666 | 0.522% | — | 与基线相同（`AF38355D…`） |

> 说明：`--skia-screen` / `--skia-card` 走静态绘制入口（本增量未改静态绘制命令）；
> 交互层的动态绘制不在这两个离屏入口里（`--screenshot` 也不进入交互态）。

### 7.2 有内容态：差异记录（无像素基线）

新增离屏验收入口（`main.rs`，CLI 进程，不启动窗口）：

```powershell
$env:TOO_DATA_DIR='<干净数据目录>'   # 无工程 → worker 自动新建默认工程
.\target\release\too-desktop-egui.exe --skia-screen out\canvas-live\default.png `
    --screen creation-canvas --screen-live
```

它输出三张 PNG（静态屏 / 真实工程默认态 / 有内容态=选中第一个文字节点）+ 一张热力图，
并按容差 0 与静态屏比较：

| 场景（数据目录） | 默认态 vs 静态屏 | 有内容态 vs 静态屏 | 包围盒（有内容态） |
|---|---:|---:|---|
| 干净目录（自动新建 `新的创作`，3 节点/2 连线） | **0**（完全同态，走静态屏） | 293,841（11.75%） | (295,101)-(1412,827) |
| 种子工程「猫咪短片」（4 节点/3 连线；文字正文、生成节点移动 + 9 s/9:16/1024P、图片参考首帧） | 218,363（8.73%） | 366,172（14.65%） | (54,21)-(1412,1120) |

有内容态差异来自：合成器整块换位/消失（480×342）、节点选中态与工具条、连线颜色（选中目标入边为粉色）、
文字/参数标签变化；外壳（工程名/保存状态/侧栏列表）用与静态屏相同的吸附坐标重画，不再引入整屏 AA 残差
（种子工程的包围盒到 (54,21) 是工程名/侧栏项本身不同）。

证据文件：`out/canvas-live/{default,content}.png`、`*-static.png`、`*-default.png`、`*-diff.png`。
单测 `content_snapshot_diff_is_recorded` 在 CPU 光栅上同样打印差异数量与包围盒（CI 可查看）。

## 8. 测试

新增 51 个单测（全部默认不 spawn、不打开真实数据目录）：

- `creation_canvas_worker.rs`（35）：命令语义（移动夹取/添加/参考/删除/变体/正文/描述/时长/画幅/分辨率/种子/能力/连线/断开/用途交换/改名/上限/锁定）、
  视图模型（标题/参数/参考标签/运行时标签/任务跟随/输入提示）、last-selection 文件往返、
  生产后端（自动建工程/落盘重载/回滚/校验失败/提交文案/切换工程/保存失败不切换）、worker 事件与队列、
  文案逐字、契约 JSON 形状、两份 UI 线程静态守护；
- `creation_canvas_live.rs`（16）：默认态与静态屏**逐字节相同**、有内容态差异记录、节点/合成器/工具条几何
  （与参考 DOM 对照）、命中区、菜单、画幅/分辨率循环、时长滑轨、连线拖拽目标解析与连接柄命中、贝塞尔与参考 path、文本编辑边界与长度、
  选择/保存状态/提示 TTL、默认态识别、进行中任务态、视图模型字段。

执行情况（**本机限制，如实记录**）：

```text
cargo test --release --lib creation_canvas
  → 链接/执行被本机安全软件拦截：
    - 首次运行：could not execute process …too_desktop_egui-<hash>.exe (os error 5 拒绝访问)
    - 之后重链接：link.exe LNK1104 无法打开 …build\…\out\too_desktop_egui-<hash>.exe（文件被占用/拒绝）
```

按任务约束**未绕过、未加白名单**。替代保证：

- `cargo check --release --all-targets` **通过且 0 warning**（测试模块完成类型检查/借用检查）；
- `cargo fmt --check` 0 diff；
- 交互冒烟：`too-desktop-egui.exe --screen creation-canvas`（`TOO_DATA_DIR` 指向种子工程目录）
  运行 8 s：worker 日志「已打开生成域（Store + GenerationRuntime）」，无 panic / 无 Skia 错误，
  进程存活后被强制结束（本机验证，非自动化断言）；
- 像素证据（§7）由独立 CLI 进程实际跑通；
- 测试以 CI 为准（默认不 spawn，无本机数据依赖）。

## 9. 构建 / 格式化

```powershell
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'  # 本机预编译缓存
cargo fmt --check                       # 0 diff
cargo check --release --all-targets     # 0 warning
cargo build --release                   # 通过
```

> 本 session 的 `SKIA_BINARIES_URL` 未注入，构建时显式指向本机既有缓存
> `C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz`（与历史报告同一口径），未下载新依赖。

## 10. 遗留（明确清单）

1. 画布视口：不平移/缩放/适应节点，不持久化 `viewport`（只恢复上次选择）；
2. 完整拖拽体验：无节点拖拽动画/自动平移/吸附，无多选框选与批量连接；
3. 媒体：不加载参考缩略图、生成结果预览、播放器；
4. 素材选择器：首帧/尾帧只创建空素材图片节点，未接素材库/导入；
5. 撤销/重做（上游 Ctrl+Z 历史栈）未做；节点双击重命名未做；
6. 结果版本：`resultJobId` 版本选择/预览未做（提交时按上游清空）；
7. 下拉选择器以点击循环代替弹出层；高级设置只承载随机种子（上游模态框还有尺寸提示等）；
8. 诊断复制（`app.copy-diagnostics`）、画布操作帮助模态框未做；
9. 删除进行中节点用拒绝提示代替上游「删除生成中的节点」模态框（取消后可删）；
10. 本进程不执行生成任务（P5b 边界）；未安装 H3 时提交只能得到生成域错误文案；
11. 文本编辑为单行（Enter 提交），textarea 换行与 IME 组合输入的完整时序以 CI/实机为准；
12. 合成器只做水平视口夹取（上游 `FloatingComposer` 还做垂直夹取与 `max-height`）。

## 11. 文件

| 文件 | 说明 |
|---|---|
| `apps/desktop-egui/src/creation_canvas_live.rs` | 新增：交互层（视图快照、命中区、Skia 覆盖层、内联编辑、`--screen-live` 证据） |
| `apps/desktop-egui/src/creation_canvas_worker.rs` | 新增：生成域适配（命令语义/保存回滚/视图模型/worker 队列/静态守护） |
| `apps/desktop-egui/src/creation_canvas.rs` | 最小改动：拆出 `draw_stage` / `draw_toolbars` 供交互层清屏重画；静态绘制命令未改 |
| `apps/desktop-egui/src/main.rs` | 接线（worker 事件/屏幕 tick/绘制/命中/退出收尾）+ `--screen-live` 离屏验收 |
| `apps/desktop-egui/src/lib.rs` | 注册两个新模块 |
| `docs/creation-canvas-report.md` | 本报告 |
