# 任务中心接真实生成任务报告

> 范围：`apps/desktop-egui/` 的任务中心交互层（新 `src/task_center_live.rs`、新
> `src/task_center_worker.rs`、`src/main.rs` 接线、`src/lib.rs` 注册）与本文档。
> **未改**屏幕静态像素绘制（`src/task_center.rs` 一行未动）、TS、工作流、其它屏绘制。
> 基线 HEAD：`9153135`（0.1.7）。
>
> 结论：「任务中心」屏不再是占位/静态——它从生成域持久化数据（`generation_jobs` /
> `generation_projects` / 素材行）读取真实任务，按上游 `TaskCenter` 的筛选/排序/文案
> 画成任务卡，并把取消、重试、查看结果、回到画布、筛选、关闭接成真实命令；所有读取与
> 命令都在**独立 worker 线程**执行，UI 线程只入队/读事件。空闲态（无任务、默认「最近」、
> 无提示）与 12 屏像素基线**逐字节相同**，`--skia-card` 仍是 **912 / 174,666**。

## 1. 数据源（不新造）

| 屏上内容 | 真实来源 | 上游对照 |
|---|---|---|
| 任务列表/顺序 | `store.generation_jobs()`（`SELECT data FROM generation_jobs ORDER BY updated_at DESC`） | `packages/core/store.ts:420-450` 的 `generationJobs()`，即 Electron `snapshot.generationJobs` |
| 卡片标题 | `store.generation_projects()` 里同 `projectId` 的 `project.name`；空/缺失回落「生成任务」 | `task-center.tsx:15` 的 `snapshot.generationProjects.find(...)?.project.name \|\| '生成任务'` |
| 状态 / 进度 / 阶段 / 创建时间 / 失败文案 | `job.state`、`job.progress`、`job.stage`、`job.createdAt`、`job.error` | `generationJobSchema`（`packages/contracts/index.ts:181-197`） |
| 输入摘要（类型信息） | `job.input`：`variant`（首尾帧/全参考）、`durationSeconds`、`aspectRatio`、`references.length` | `task-center.tsx:15` 的 `.job-input-summary` 四个 `span` |
| 结果引用 | `job.outputAssetId` → `store.asset(id)`（行+文件）+ `store.asset_path(id)` | `snapshot.assets.find(item => item.id === job.outputAssetId)` |
| 重启恢复 | 首次打开生成域时 `store.fail_interrupted_generation_jobs()` | `packages/generation/service.ts:26`（`GenerationService` 构造函数里同一调用） |

- 没有新增表、没有新增文件格式、没有旁路数据源：读的就是 TS 版同一个
  `too-desktop.sqlite`（`generation_jobs` / `generation_projects` / `assets`）。
- 映射是纯函数 `task_center_worker::map_job(&GenerationJob, project_name, result)`，单测直接
  喂生成域类型（`job_state_mirror_covers_every_domain_state`、`maps_generation_job_into_task_card_data`）。

### 1.1 状态镜像

`task_center_worker::JobState` 与 `logic::generation::job::GenerationJobState` 1:1 镜像
（`queued / preparing / running / cancelling / succeeded / cancelled / failed`），
`is_active()` / `is_complete()` 与上游 `complete = new Set(['succeeded','failed','cancelled'])`
语义一致；单测逐状态断言 `as_str` / `is_active` / `is_complete` 与域类型相等。

## 2. 状态 → 卡片/按钮对照（上游 `task-center.tsx:10-18`）

| 任务状态 | 卡片主体 | 操作 |
|---|---|---|
| `queued / preparing / running` | 阶段 + 输入摘要 + 进度条（3px，`--pink`）+ `NN%` | 「取消生成」（`X` 12）→ `generation.cancel` |
| `cancelling` | 同上 | 「正在取消」**禁用**（上游 `disabled={job.state==='cancelling'}`，按钮按 38% 透明混色） |
| `failed` | 阶段 + 摘要 + 错误行（`--error-text`） | 「重试」+「回到画布」 |
| `succeeded` + 结果可用 | 阶段 + 摘要 | 「查看结果」（系统默认程序打开）+「回到画布」 |
| `succeeded` + 结果缺失 | 阶段 + 摘要 + 上游 `asset_missing` 文案行 | 「回到画布」（不提供查看入口） |
| `cancelled` | 阶段 + 摘要 | 尾部小字「已取消」（上游 `<small>已取消</small>`），无按钮 |

- 筛选：`最近`（除已取消）/`进行中`（`!complete`）/`完成`/`失败`/`已取消`，与
  `task-center.tsx:10` 的表达式逐条对齐（`filter_semantics_match_upstream`）。
- 排序：未完成在前，其余按 `createdAt` 倒序（上游
  `Number(complete.has(a.state)) - Number(complete.has(b.state)) || b.createdAt.localeCompare(...)`，
  `sort_puts_active_first_then_created_at_desc`）。
- 空态：`最近` → 「还没有生成任务」，其它筛选 → 「没有这类任务」；说明文案
  「在 AI 创作里生成视频后，进度会显示在这里。」与「打开创作画布」按钮沿用静态屏的
  逐字常量（`T_EMPTY_TITLE` / `T_EMPTY_NOTE` / `T_EMPTY_ACTION`）。
- 时间：上游 `new Date(job.createdAt).toLocaleString('zh-CN', {month:'numeric',day:'numeric',
  hour:'2-digit',minute:'2-digit'})` 的实测格式 `M/d HH:mm`（本地时区、24 小时制、
  月/日不补零、时/分补零，Node 22/ICU 实测：`2026-11-29T04:02:31Z → 11/29 12:02`、
  `2026-01-05T16:05:00Z → 1/6 00:05`）。单测 `created_at_text_matches_upstream_zh_cn_format`。

## 3. 交互与异步接线

```
UI 线程（main.rs）                                   worker 线程（task_center_worker.rs）
──────────────────                                   ─────────────────────────────────────
交互命中 → TaskAction ─ enqueue(TaskCommand) ─ mpsc ─> Store::open + GenerationRuntime
try_recv(TaskEvent)  <──────────────────────── mpsc ─  refresh / cancel / retry / open-result
  │                                                     └─ fail_interrupted_generation_jobs（首次打开）
  └─ TaskCenterLive（筛选/排序/提示/engaged）→ Skia 绘制
```

| 屏上操作 | TaskCommand | 生成域实现 | 上游对照 |
|---|---|---|---|
| 取消生成 | `TaskCommand::Cancel { job_id }` | `GenerationService::cancel` | `generation.cancel`（`application.ts:241`） |
| 重试 | `TaskCommand::Retry { job_id }` | 载入工程 → `GenerationService::submit`（同工程同节点再提交） | 画布「生成」按钮的 `generation.start` |
| 查看结果 | `TaskCommand::OpenResult { job_id }` | `store.asset` + `store.asset_path` + `ShellExecuteW` | 上游 `onPreview`（素材查看器）的本地替身 |
| 回到画布 | 纯导航（`creation-canvas`） | — | 上游 `onCanvas` |
| 关闭 X | 纯导航（回聊天页） | — | 上游 `onClose`（抽屉关闭） |
| 筛选 | 纯屏上状态 | — | 上游 `setFilter` |

- **UI 线程不阻塞**：`TaskWorker::enqueue` 只做一次 `mpsc::send`（首次调用才 spawn 线程），
  `Store::open` / `fail_interrupted_generation_jobs` / `generation_jobs()` /
  `generation_projects()` / `asset()` / `submit` / `cancel` / `ShellExecuteW` 全在 worker。
  用例 `worker_returns_snapshot_before_slow_backend_finishes` 用 250 ms 假后端 A/B 实测：
  UI 入队 < 100 ms、结果在 worker 耗时后回传。
- **数据变化驱动重绘**：`TaskCenterLive::apply_data/apply_error/apply_op_result` 都返回
  「是否真的变了」（`TaskCenterData` 派生 `PartialEq`），`drain_task_events` 只有变化时才
  `request_repaint()`（`apply_data_reports_change_only_when_tasks_differ`）。
- **轮询**：进入任务中心（侧栏、开发面板、以及任何切屏到 `task-center`）强制刷新一次；
  之后只有**存在进行中任务**时按 1 s 轮询（`refresh_due` / `next_poll`，
  `refresh_due_gates_by_interval_and_active_jobs`）。一次只允许一条刷新在途，刷新命令在
  worker 队列里只保留最新一条（`queue_keeps_only_latest_refresh`）。
- **命令队列合并/去重**：`Cancel/Retry/OpenResult` 完全相同的待执行命令去重（连点不堆积），
  `Refresh` 只留最新，`Shutdown` 清空队列并拒绝后续命令（`queue_*` 四个用例）。
- **退出**：`on_exit` 里 `shutdown_task_worker()` 有界等待 2 s（worker 内关闭 Store/
  `GenerationRuntime` 连接）；worker 从未启动则零开销。
- **错误文案**：直接透传生成域/Store 的 `GenerationError` / `StoreError` 文案，与上游
  `AppError` 逐字相同——`生成任务不存在`、`AI 创作项目不存在`、
  `使用前请阅读并接受 MiniMax H3 社区许可`、`尚未安装本地 H3 生成包；画布项目已经保存`、
  `这个节点已有生成任务，请等待完成或先取消`、`素材文件不存在，请重新导入`。
  显示位置是抽屉底部一行（上游是窗口级 toast；见 §7 遗留）。

## 4. 持久化 / 恢复

1. **重启读到历史任务**：任务来自 `generation_jobs` 表，换进程/重启后照常读取
   （`backend_reads_persisted_jobs_after_restart`：写入 succeeded 任务 → 丢弃 Store →
   新后端读取，状态/标题/阶段/结果名全部还原）。
2. **上次运行被中断**：首次打开生成域时调用 `store.fail_interrupted_generation_jobs()`，
   未结束任务标记失败，阶段「上次运行被中断」、错误「TooDesktop 在生成完成前退出，
   请重新生成」，进度上限 0.99（`backend_open_marks_interrupted_jobs_failed_like_upstream`）。
   与上游 `GenerationService` 构造函数同一时点（`service.ts:26`）。
3. **结果过期/缺失**：结果行或文件缺失时卡片显示上游 `asset_missing` 文案
   （`素材文件不存在，请重新导入` / `素材不存在`），不提供「查看结果」；点开时命令同样
   返回该文案（`backend_open_result_reports_upstream_asset_missing_text`）。
4. **真机证据**（`TOO_DATA_DIR=target/tc-smoke-data`）：
   - 先写入 3 条任务（running 0.62 / failed 0.4 / succeeded 1.0）；
   - 以 `--screen task-center` 启动真实进程 8 s（未退出、无 panic），日志：
     `[task-center] worker 已打开生成域（Store + GenerationRuntime）：…\target\tc-smoke-data`；
   - 退出后库内 running 任务变为
     `failed / "上次运行被中断" / "TooDesktop 在生成完成前退出，请重新生成"`（0.62 保留），
     其余两条原样。

## 5. 测试

### 5.1 覆盖清单（默认不 spawn、不碰真实数据目录）

| 测试组 | 覆盖 |
|---|---|
| `task_center_worker::tests::job_state_*` / `maps_generation_job_*` / `created_at_*` | 状态镜像逐状态、任务→卡片映射（标题回落/输入摘要/百分比/错误）、zh-CN 时间格式与整分钟边界稳定性 |
| `task_center_worker::tests::backend_*`（10 个） | 真实临时 Store：重启恢复、开启时中断恢复、缺任务/缺工程/缺结果上游文案、取消排队任务、重试（缺工程 / 无 H3 环境 → 文案 + 不误建任务）、结果可用时把路径交给注入的打开器、无结果防御文案 |
| `task_center_worker::tests::worker_*`（6 个） | 假后端：慢读取不阻塞 UI、命令串行且事件带最新数据、错误文案原样透传、打开失败只报一次且 worker 继续存活、Shutdown 有界 join + 关后端、关闭后拒绝命令 |
| `task_center_worker::tests::queue_*`（4 个） | 刷新只留最新、相同操作去重、操作不被刷新挤出、Shutdown 清队列 |
| `task_center_worker::tests::ui_thread_source_never_calls_synchronous_generation_apis` | **UI 线程静态守护**：`main.rs` 不得出现 `GenerationRuntime` / `GenerationService` / `GenerationTaskBackend` / `generation_jobs(` / `generation_projects(` / `logic::generation` / `fail_interrupted_generation_jobs`，且必须只经 `task_worker` + `TaskCommand::*` 接线 |
| `task_center_live::tests::filter_*` / `sort_*` / `empty_title_*` / `text_is_verbatim_*` / `palette_*` | 上游筛选表达式逐状态、排序（进行中优先 + 创建时间倒序）、空态标题随筛选、逐字文案、主题令牌与 `docs/theme.json` 一致 |
| `task_center_live::tests::layout_cards_*` / `missing_result_card_*` | `.studio-job` 盒模型：卡片首尾相接、进度条 3px、按钮 35 高/左右对齐/不重叠/禁用态、结果缺失时不出现查看按钮 |
| `task_center_live::tests::hit_test_*` / `hit_targets` | 每个画出来的按钮中心都命中对应动作（禁用按钮不命中）、筛选器/关闭/空态按钮、「有任务时空态按钮不再命中」 |
| `task_center_live::tests::refresh_due_*` / `apply_*` | 轮询门控（未加载/在途/无活动不轮询/间隔到点/强制）、只有在数据或提示变化时返回 true |
| `task_center_live::tests::idle_snapshot_draws_exactly_the_static_screen` | 空闲态 CPU 光栅**逐字节**等于 `task_center::draw`（「只有已取消任务 + 最近筛选」也算空闲） |
| `task_center_live::tests::filter_without_tasks_*` / `notice_draws_*` / `cards_draw_*` | 动态态像素差：筛选空态只改筛选器+标题、提示只在抽屉底部、任务卡只在内容盒内且确定性 |
| `task_center_live::tests::empty_title_centering_*` | 空态标题居中公式与参考图 `EMPTY_TITLE.0` 一致（同时校验中文字形宽度与居中对齐） |

新增 42 个用例（`task_center_worker` 24 + `task_center_live` 18，其中 1 个 `#[ignore]` 证据 PNG），
既有 `task_center` 6 个像素/几何用例保持通过（`task_center` 过滤下 **48 passed / 1 ignored**）。

### 5.2 命令与结果

```powershell
cd apps/desktop-egui
# 构建前置：运行环境提供 SKIA_BINARIES_URL（本机 file:// 缓存，见 docs/media-async-report.md）
$env:TEMP = "target/av-temp"; $env:TMP = $env:TEMP

cargo test --lib -- --test-threads=1                # 765 passed / 0 failed / 12 ignored（含既有全量）
cargo test --lib task_center -- --test-threads=1    # 48 passed / 1 ignored（任务中心三模块）
cargo test --lib task_center_live -- --ignored --nocapture   # 生成 §6 证据 PNG（1 passed）
cargo fmt --check                             # exit 0
cargo check --release --all-targets           # exit 0（0 warning）
cargo build --release                         # exit 0
```

并行全量（默认 `--test-threads`）曾出现 2 个**既有** `logic::model_bridge` 用例失败
（`configured_model_abortable_uses_fake_port_and_streams`、`fake_http_first_packet_timeout_is_bounded_and_fixed`：
假 HTTP 端口 + 墙钟超时断言）。这两个文件本轮未改动；前者单独重跑通过，后者单独重跑报
`首包超时必须有界（elapsed=2.05s）`，与模型桥报告里记录的「整机高负载下既有 API 用例偶发」
同类（`docs/model-bridge-report.md` §测试），串行全量 `0 failed`。故以串行结果为准，如实记录。

## 6. 像素证据

最终 release 二进制（`cargo build --release` 之后）输出到
`apps/desktop-egui/out/tc-task-center-screens/final/`：

- **12 屏 `--skia-screen` 主 PNG + 12 张 `*-diff.png` 与基线 `out/p9-idle-final/` 的
  SHA-256 全部相同（0 mismatch）**。任务中心屏：
  `task-center.png = 95c812f0086ceea2863776e40f05f98c68ffa1ae33497ca4c602a3d5c974fa45`
  （与 `out/p9-idle-final/task-center.png` 相同）；`task-center` 对参考图仍是
  `差异 4110 / 2500000（0.1644%，基线 0.52%）PASS`。
- `--skia-card`：**差异 912 / 174,666（容差 0）**，PNG SHA
  `af38355da3da62f4b3a880db47d1ca41699d2e9a55428a365aa789e90feb2cda`（与基线相同）。
- **有任务时的差异**（参考图是空任务默认态，卡片像素**没有**像素基线；以下为真实差异记录，
  证据 PNG 由 `task_center_live::tests::write_task_center_dynamic_evidence_png`（`#[ignore]`）
  CPU 光栅写出，落在 `apps/desktop-egui/out/`）：

| 动态态 | 证据 PNG | 相对静态屏差异 | 包围盒（CSS） |
|---|---|---:|---|
| 3 张任务卡（进行中/失败/完成） | `out/task-center-tasks-cpu.png` | 22,495 px | (1232.8, 236.0)–(1578.4, 664.0) |
| 「已取消」筛选（已取消卡） | `out/task-center-cancelled-cpu.png` | 14,146 px | (1232.8, 184.8)–(1578.4, 427.2) |
| 筛选无结果（没有这类任务） | `out/task-center-filter-empty-cpu.png` | 6,250 px | (1236.0, 184.8)–(1458.4, 344.0) |
| 操作失败提示 | `out/task-center-notice-cpu.png` | 888 px | (1232.8, 937.6)–(1316.8, 949.6) |

  差异**全部**落在抽屉内容盒（x 1232.8–1578）内；抽屉左侧的聊天底图 + 遮罩区域为 0 差异
  （`cards_draw_new_pixels_deterministically` 断言 `region_diff(0..1500 设备列) == 0`）。
- 同一快照重复绘制**逐字节相同**（`cards_draw_new_pixels_deterministically`）。实现期间发现并修复了
  一个真实缺陷：本地时区偏移由 `GetLocalTime` 与 `SystemTime::now` 两次独立读取相减，带 ~1 ms
  抖动；`createdAt` 落在整分钟边界时卡片时间会在「18:00 / 17:59」间跳动（同进程连画 5 帧出现
  222/658 px 随机差）。修复是把偏移量化到整分钟（真实时区偏移均为整分钟），并加回归用例
  `created_at_text_is_stable_across_calls`。

## 7. 改动文件

| 文件 | 改动 |
|---|---|
| `src/task_center_worker.rs`（新，~1.9k 行含测试） | 生成域适配（`GenerationTaskBackend`：Store + GenerationRuntime）、任务映射/时间文案、单 worker 命令队列与事件、假后端测试、UI 线程静态守护 |
| `src/task_center_live.rs`（新，~1.9k 行含测试） | 筛选/排序/状态机、`.studio-job` 盒模型排版、动态层绘制（空态改写/任务卡/提示/筛选选中态）、命中区、像素与证据测试 |
| `src/main.rs` | 字段与构造（`task_live` / `task_worker` / `task_refresh`）、切屏强制刷新（侧栏 + 开发面板）、事件泵、刷新节拍、绘制分流（`paint_with`）、命中注册、动作处理、退出有界关闭 |
| `src/lib.rs` | 注册两个新模块 |
| `docs/task-center-report.md`（新） | 本报告 |
| `src/task_center.rs` | **未改**（静态像素基线保持逐字节一致） |

## 8. 遗留与边界

1. **本进程不执行生成任务**：egui 壳没有 H3/ComfyUI 运行泵（P5b 边界：不启动/监督生成
   进程）。「重试」按上游语义把一条 `queued` 任务写进生成域并在屏上显示为「进行中」，
   真正执行仍由具备 H3 运行环境的生成域负责；下次启动若仍未执行，会被中断恢复标记失败
   （与上游一致）。
2. **`复制诊断` / `做成演出` 未接**：上游失败卡有「复制诊断」，成功卡有「做成演出」
   （素材查看器/演出编辑器）。诊断复制与演出编辑属于其它域，本屏用「重试」+「回到画布」
   （失败）和「查看结果」+「回到画布」（成功）替代；「查看结果」用系统默认程序打开结果
   文件（上游是应用内素材查看器）。
3. **提示位置**：上游把请求失败渲染成窗口底部 toast；本屏放在抽屉底部一行（避免遮挡
   任务卡），文案逐字取自生成域错误。
4. **无滚动**：抽屉内容超出可视高度时裁掉（上游 `.health-panel{overflow-y:auto}` 可滚动）；
   任务数量少时无影响，多任务需要后续加滚轮/滚动条。
5. **卡片仍无像素基线**：参考图 `docs/pixel-ref/task-center-dark.png` 是空任务默认态，
   因此卡片排版按 `studio.css` 的 `.studio-job` 盒模型推导（标题 13/500、时间 11 muted、
   阶段 12 textSecondary、`margin:6px 0`、进度条 3px `--pink`、按钮 35 高/8px 圆角/
   padding 13（`.text-button` 8）），未与真实 Chromium 卡片逐像素比对；`--skia-screen`
   的验收口径仍是空态屏。图标用现有 `assets/icons.json` 里语义最近的：`Maximize2`→`Eye`
   （查看结果）、`Copy`→`RotateCcw`（重试），其余（`X`/`ArrowRight`/`ListChecks`）与上游同款。
6. **`h3Runtime.setup` 安装进度卡未画**：上游在 `setup.state==='installing'` 时插一张
   「本地组件安装」卡；本版本没有组件安装器（P5b 只产出安装计划），运行环境状态也不在本屏
   呈现。
7. **`initialJobId`（助手来源聚焦）未接**：上游 `TaskCenter` 支持从助手任务跳入并只显示
   该任务；本工程助手域与本屏尚未联动。
8. **未做真实鼠标回放**：命中区、命令构造、队列与像素覆盖层由单测覆盖；真机冒烟只验证
   「带真实任务数据启动 8 s 不崩溃 + 日志 + 中断恢复落盘」。
