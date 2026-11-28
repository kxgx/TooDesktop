# P5b AI 创作逻辑迁移报告

> 日期：2026-11-28（logic-p5b，DSH 子代理）
> 工作目录：`C:\Users\26959\文档\部署测试\TooDesktop-Rust`
> 范围：`apps/desktop-egui/src/logic/generation.rs` 及子模块、`logic/store/generation.rs`、
> `logic/{mod,store,desktop}.rs` 的最小接线、`tests/p5b_generation.rs`、`docs/`。
> **未改** `packages/**`、工作流、`native/**`、`too-core`、屏幕绘制/Skia 代码、SQLite DDL/schema；
> 未做 Git 操作；未改 `logic/{native,playback,events,overlay}.rs`。
>
> **验证口径（与 lead 约定）**：本报告只声称 **P5b 范围**的绿色证据（`logic::generation` 73 个
> 默认单测 + 3 个命令接线集成用例 + 1 个 `#[ignore]` 真实环回用例按实际记录跳过）。
> 共享工作树当时正被并发代理编辑（P5a 的 `archive.rs`/`desktop.rs` 测试、mem-profile 的
> `mem_profile.rs`），**全树最终 `cargo fmt --check` / `cargo test` / release + 像素基线由 lead
> 在并发代理收口后统一执行**；本报告不声称全树绿，也不重复给出会被并发改动污染的全树数字。

---

## 1. 先看结论

| 项 | 结果 |
|---|---|
| 工程模型 | `GenerationProject` / `GenerationNode`（6 种 kind 判别联合）/ `GenerationEdge` / 端口/参数；serde 内部 tag `kind` 与 contracts 的 `generationNodeSchema` 对齐；逐 kind 严格字段白名单（未知字段/未知 kind/缺字段/非法边拒绝）、`.trim()` 归一化、`superRefine` 等价校验 |
| 图算法 | Kahn 拓扑排序（同层按 `project.nodes` 稳定）、循环检测、直接上游（按节点顺序）、上游闭包、局部/整图两种边校验、连接预检/批量连接、能力切换、复制分支 |
| 执行计划 | `GenerationPlan`：拓扑序步骤（可直接执行的生成节点）+ 直接依赖 + 输出节点映射 + 参考描述（已有素材或上游生成）；`step_request` 在依赖完成后解析上游输出为 `H3GenerationRequest` |
| 编排 | `GenerationService`：工程保存/删除、提交（编译 + 许可/模型/运行环境门禁）、FIFO 队列、状态机（queued→preparing→running→succeeded/failed/cancelled）、进度事件、活动/注意事件（10 分钟/3 分钟、状态不可用）、取消（排队/运行中）、关闭；`OutputImport` 端口默认复用 P3 `AssetService` |
| 后端接口 | `GenerationBackend` trait（status/activate/run/close/setup_status）+ `CancelToken`（`Arc<AtomicBool>`）+ `GenerationProgress`（activity/statusUnavailable）；`ScheduledGenerationBackend` + `InferenceResource`/`SerialInferenceResource` 实现 H3 推理资源串行租约 |
| ComfyUI 后端 | 纯 `std::net::TcpStream` 环回 HTTP/1.1（`/system_stats`、`/prompt`、`/history/<id>`、`/queue`、`/interrupt`），只允许 127.0.0.1/localhost/::1；引擎/生成包清单 + `active.json` 原子写；`status` 的 missing/stopped/error/busy/ready；`run` 复制参考→编译工作流→提交→轮询→复制结果→清理；不支持 WebSocket 采样进度 |
| H3 运行时/权重 | 内嵌 `config/h3-runtime.json` / `config/h3-models.json` + 校验；真实读取 `engines/<id>/runtime-receipt.json`、`receipts/<profile>.json`、许可回执与模型文件大小；`H3SetupStatus` 的 missing/partial/ready 组合；安装只产出 `H3InstallPlan`（含 too-core `download/extract/verify` 参数），执行动作明确后置 |
| Store | `generation_projects` / `generation_jobs` 读写（**schema 7 / DDL 完全不变**）：列表排序、工程校验 + 素材预检、任务校验、以 `job.updatedAt` 写行时间、`failInterruptedGenerationJobs` 等 8 个方法 |
| 命令接线 | `generation.project.save` / `generation.project.delete` / `generation.project.list`、`generation.generate`（同时接受 TS 名 `generation.start`）、`generation.cancel` 进入 `Application` 分派；回复为工程记录/任务 JSON，错误码/文案沿用 `StoreError → Reply` |
| 测试（P5b 范围） | `cargo test --lib logic::generation`：**73 passed / 0 failed**（backend 4、comfyui 10+1 ignored、graph 12、job 8、project 10、runtime 10、service 11、workflow 7）；`cargo test --test p5b_generation`：**3 passed**；`real_comfyui_loopback_protocol`（`#[ignore]`）本机无 ComfyUI，记录跳过 |
| 像素基线 | 未改任何绘制/Skia 代码；`--skia-card 912` 与 10 屏基线由 lead 在共享树收口后统一复核 |
| 明确未做 | 真实 ComfyUI 进程启动/监督、H3 权重下载执行、视频合成（工作流内 `CreateVideo`/`SaveVideo` 仍由 ComfyUI 完成）、WebSocket 采样进度、`Snapshot.generationProjects/jobs/h3Runtime` 扩展与画布 UI 接线 |

---

## 2. 实现

### 2.1 `src/logic/generation/project.rs` — 工程模型与校验

| 能力 | 实现要点 |
|---|---|
| 节点判别联合 | `GenerationNode::{Prompt,ImageReference,VideoReference,AudioReference,H3Generate,Output}`；序列化用 serde 内部 tag（`#[serde(tag = "kind", rename_all = "kebab-case", rename_all_fields = "camelCase")]`），字面量与 contracts 一致（`h3-generate`/`image-reference`/`first-frame`/`fl2va`/`21:9`/`1024p`） |
| 严格反序列化 | 自定义 `Deserialize` 先取 `kind`，再对每种 kind 用独立字段结构 + `deny_unknown_fields`；未知 kind/字段、缺必填字段一律拒绝 |
| nullable 语义 | `assetId` 为「必填但可空」：字段缺失报错、`null` → `None`；`.optional()` 字段缺失允许、显式 `null` 拒绝（`non_null_option`，与 zod `.optional()` 一致） |
| 校验 | `id`/`resultJobId`/连线 id（RFC 9562 UUID）、名称 trim 后 ≤120、坐标 ±50000、视口 zoom 0.2–2、节点/连线上限 64/128、ID 唯一、连线端点存在且非自环、`durationSeconds` 4–15、`seed` 0–2147483647、文本 ≤12000 |
| 归一化 | `normalize()` 对工程名/节点名做 `trim`（zod transform 等价）；`from_json` = 解析 + normalize + validate |
| 构造 | `create_generation_project`（默认文字→H3→输出三节点两连线，fl2va/6s/16:9/768p）、`new_generation_node`（位置夹取，新生成节点默认 ref2va） |
| 任务/快照类型 | `H3GenerationRequest`/`H3Reference`/`GenerationProjectRecord`；`job.rs` 的 `GenerationJob`/`GenerationAttention` 与 `generationJobSchema` 对齐 |

### 2.2 `src/logic/generation/graph.rs` — 图算法与执行计划

| 能力 | 实现要点 |
|---|---|
| 拓扑 | `topological_sort` Kahn，O(n²)（n≤64），同层按 `project.nodes` 顺序稳定；有环 → `invalid_request`「连接不能形成循环」 |
| 上游 | `ordered_inputs`（= TS `orderedGenerationInputs`，按源节点数组顺序）；`upstream_closure` 返回拓扑序祖先集合 |
| 连接规则 | `reference_role`/`new_connection_role`/`connection_error`：结果节点只能接生成、一个结果只引用一次、首尾帧模式只收图片并占用首/尾帧、已占用首帧报「生成任务的首帧已有图片…」、环检测 |
| 批量连接 | `plan_generation_connections`：去重、目标校验、按 y→x→id 阅读顺序分配首/尾帧、逐条 `connection_error`、128 条上限、素材同用途去重、ref2va 9/3/3/12 上限；全部通过才 `connect_generation_nodes` 一次性写入（UUID 在提交时分配） |
| 其它图编辑 | `change_generation_capability`（只重标目标节点的边；fl2va 最多两张图片、保留已有首/尾帧）、`duplicate_generation_branch`（新 id/位置 +330/+30、清 `resultJobId`、图片节点清 role、复制入边、64/128 上限） |
| 单节点编译 | `compile_h3_project`：先逐边复核（对目标生成节点启用能力校验，与 TS 相同）→ 拼接非空文字描述 + 节点自身描述 → 解析参考（种类/首尾帧/上游视频）→ 去重与数量门 → `H3GenerationRequest` |
| 整图编译 | `compile_plan`：所有生成节点按拓扑序生成 `GenerationStep`（prompt/参数/`PlanReference::{Asset,Upstream}`/直接依赖/输出节点），输出节点映射为 `PlanOutput`；`GenerationPlan::step_request` 在依赖完成后把 `Upstream` 解析成视频素材 id |
| 解析端口 | `GenerationResolver`（素材种类/名称、上游最新成功输出）；生产实现 `StoreResolver` 在 `service.rs`（查 `generation_jobs` 成功记录 + `store.asset`），测试用 `MapResolver`/`NoAssets` |

### 2.3 `src/logic/generation/workflow.rs` — ComfyUI 工作流编译

逐条对齐 `packages/generation/comfy-workflow.ts` 与 `settings.ts`：

- `h3_frames(duration)`：24 fps、≥5 帧、对齐到 17 的倍数余 5（6s → 158 帧）；
- `h3_canvas_for_ratio`：显式分辨率设置短边、32 对齐、≥32；未设分辨率的旧项目限制面积 768×1344；
- `compile_comfy_h3_workflow`：必需绑定 `$TOO_PROMPT/$TOO_SEED/$TOO_DURATION_FRAMES`（`$TOO_DURATION_SECONDS` 可替代帧数）、`$TOO_WIDTH/$TOO_HEIGHT`（有分辨率时必需）、首尾帧模板只保留实际连接的 `LoadImage`、ref2va 动态追加 `LoadImage`/`LoadVideo`/`GetVideoComponents`/`TooDesktopReferenceVideo`/`LoadAudio` 并写 `ref_images.*`/`ref_videos.*`/`ref_video_audios.*`/`ref_audios.*`；素材数量不一致/模板不是 ComfyUI API JSON/节点结构无效/缺绑定都给出中文错误。

### 2.4 `src/logic/generation/backend.rs` — 后端接口与调度

- `GenerationBackend`：`status` / `activate` / `run`（同步阻塞，轮询间必须检查取消）/ `close` / `setup_status`（默认 `None`）；`Send`。
- `CancelToken`：`Arc<AtomicBool>`，可跨线程克隆；`check()` → `cancelled` 错误；`sleep()` 分片等待（≤100ms/片）。
- `GenerationInput`（契约字段 + 本机素材路径）/ `GenerationProgress`（progress/stage/activity/statusUnavailable）/ `GenerationResult`（path/disposable）。
- `ScheduledGenerationBackend<B,R>`：`run` 前 `resource.acquire`、后 `release`（失败也释放）；`InferenceResource` + 默认 `SerialInferenceResource`（同一时刻一个 H3 任务，busy 返回 `busy`）。

### 2.5 `src/logic/generation/comfyui.rs` — ComfyUI 环回后端

| 能力 | 实现要点 |
|---|---|
| HTTP | `TcpStream` 手写 HTTP/1.1：连接超时/读写超时、`Connection: close`、Content-Length/分块（chunked）解码、32 MiB 响应上限；**仅环回**（`Endpoint::parse` 拒绝非 http 与非 127.0.0.1/localhost/::1） |
| 清单 | `EngineManifest`/`PackageManifest`/`ActiveConfig` 严格解析 + 校验（identifier、包内相对路径、兼容引擎、工作流模板存在）；`installed_packages()` 忽略无效清单 |
| status | 无 `active.json` → missing（区分「未安装生成包」/「尚未选择」）；配置无效/文件不完整 → error；`/system_stats` 不通 → stopped；在线但 `allow_unmanaged=false` → error「检测到非托管 ComfyUI」；在线且允许 → ready/busy；始终附带真实 `H3SetupStatus` |
| activate | 校验包/引擎 → 原子写 `active.json`（`.partial` + rename）；有运行中任务时 `busy` |
| run | 复制参考到 `exchange/input/too-desktop/<jobId>/NN-name` → 编译模板 → `POST /prompt` → 轮询 `/history`（completed/execution_error/未完成）与 `/queue`（running/pending/连续 3 次缺失报「已从引擎队列消失」）→ 复制视频到 `results/<jobId>.mp4` → 清理输入目录；取消时 `POST /interrupt` 并返回 `cancelled`；连续查询失败上报告「暂时无法确认生成状态」 |
| 输出安全 | `filename` 必须是 basename、`subfolder` 必须是包内相对路径、文件必须位于 `exchange/output`；输出只接受 mp4/webm/mov |

### 2.6 `src/logic/generation/runtime.rs` — H3 运行时/权重仓库

- 内嵌并校验 `config/h3-runtime.json`（id/版本/平台、归档分片连续且总和一致、SHA-256、https、包内相对路径）与 `config/h3-models.json`（文件/配置唯一、配置引用存在、路径安全、https）。
- 真实状态检查（不联网、不 spawn）：
  - 引擎：`runtime-receipt.json` 的 schemaVersion/engineId/version + `python`/`main` 文件存在；未就绪时按 `<downloads>/<file>.partial` 统计已下载字节；
  - 模型：`receipts/<profile>.json` 与清单一致 + 每个文件存在且大小精确匹配；`installedBytes` 按声明大小截断；
  - 许可：`receipts/minimax-h3-license.json` 的 schemaVersion/license/acceptedAt；
  - `setup_status`：engine/模型/许可组合出 missing/partial/ready（stage/progress/totalBytes 与 `setup.ts:26-41` 一致）。
- 安装后置：`install_plan(profile)` 产出下载运行时/核心/每个模型、校验、解压、依赖、验证步骤与 too-core 参数；`install()` 明确返回 `h3_install_deferred`；`accept_license()` 真实写许可回执（供门禁/测试）。
- too-core 桥：`TooCoreBridge` + `CliTooCore`（`TOO_CORE_EXE` → 开发态 `native/too-core/target/release/too-core.exe` → 打包态 `<exeDir>/resources/too-core/too-core.exe`），NDJSON 结果行解析（成功 data / 失败 error.code/message）。

### 2.7 `src/logic/generation/service.rs` — 编排

| 能力 | 实现要点 |
|---|---|
| 队列 | 任务持久化在 `generation_jobs`；`run_next` 取 `queued` 最早（`createdAt`，同刻按 id）同步执行一条；`submit` 只入队并返回任务（与 TS `submit`/`pump` 语义一致，但 P5b 不自动起后台线程） |
| 门禁 | 保存工程 → `compile_h3_project` → 许可接受 → 对应能力模型 ready → 运行环境（missing/error/active 包能力）→ 素材路径存在；错误码 `h3_license_required`/`h3_model_missing`/`h3_runtime_missing`/`h3_runtime_error`/`h3_workflow_missing` |
| 状态机 | `GenerationJob` 的迁移表：queued→preparing→running→succeeded/failed/cancelled、cancelling→cancelled/failed；非法迁移拒绝；`finish_failed` 进度 ≤0.99 且阶段加「· 失败」；`finish_cancelled` 进度归零 |
| 进度事件 | `GenerationEvent::{Job,Progress,StatusUnavailable,Attention,AttentionCleared,Runtime}`；进度节流 300ms（阶段/进度不变时）；`statusUnavailable` 立刻上报 |
| 活动监听 | 移植 `GenerationActivityWatch`：普通 10 分钟、详细进度（`activity`）3 分钟、状态查询不可用时立即注意；`continueWaiting` 只推迟提醒、不重置真实最后活动时间；时钟可注入（测试用 `TestClock`） |
| 取消 | 运行中 → `cancelling` + `CancelToken`；排队中 → `cancelled`；`active_cancel_token()` 支持其它线程取消；未知任务 → `generation_job_missing` |
| 关闭 | 取消全部排队任务（阶段「应用退出，任务已取消」）、请求取消当前任务、`backend.close()` |
| 快照/保存锁 | `snapshot` 返回工程/任务/runtime/attention；`save` 对进行中任务锁定生成节点的参数/入边（删除节点/改参数/改参考 → `busy`），与 `service.ts:83-97` 一致 |

### 2.8 `src/logic/store/generation.rs` — Store 持久化

`store.rs` 只加 `mod generation;`（无 DDL 变化）。实现 `Store::{generation_projects, generation_project, save_generation_project, delete_generation_project, generation_jobs, save_generation_job, fail_interrupted_generation_jobs}`，逐项对齐 `store.ts:420-450`：工程列表 `ORDER BY updated_at DESC` + zod 等价解析；工程不存在 `generation_project_missing`「AI 创作项目不存在」；保存前 normalize/validate + `assetId` 素材预检；任务列表同序、逐行校验；`save_generation_job` 用 `job.updatedAt` 作行时间；中断任务 → failed / 进度 ≤0.99 / 阶段「上次运行被中断」/ 错误「TooDesktop 在生成完成前退出，请重新生成」。

### 2.9 `Application` 命令接线（`logic/desktop.rs`）

- `Application` 新增 `generation: GenerationRuntime`（默认 `ScheduledGenerationBackend<ComfyUIBackend, SerialInferenceResource>`，数据根 `<dataDir>/generation`），并新增：
  - `generation()` / `generation_mut()` / `generation_pump(&mut sink)`（同步执行下一条排队任务，供窗口层在自己的节拍调用）；
  - `Command::{GenerationProjectSave, GenerationProjectDelete, GenerationProjectList, GenerationGenerate, GenerationCancel}`；
  - 解析：`generation.project.save/delete/list`、`generation.generate` 与 `generation.start`（同一变体）、`generation.cancel`；
  - 分派：save → 记录 JSON；delete → `null`；list → 工程记录数组；generate → 任务 JSON（入队）；cancel → 任务 JSON。
- `open_with` / `open_media_with` / `with_playback` 都会装配默认生成服务；新增 `with_generation(...)` 供测试注入（P5b 集成测试用默认后端验证门禁顺序）。

---

## 3. 与 TS 契约的对齐与已知差异

| 项 | TS | P5b Rust | 说明 |
|---|---|---|---|
| 节点/边/工程 | `generationProjectSchema.parse` + `superRefine` | serde + `validate` | 字段/字面量/数量/ID/端点/安全数值一致；`.trim()` 用 `normalize` |
| 可选字段 null | `.optional()` 拒绝 `null` | `non_null_option` 拒绝 `null` | 一致 |
| `assetId` | `uuid().nullable()`（必填键） | `required_nullable`（缺键报错、null→None） | 一致 |
| 数字 | JS number（`6.0` 也接受为 6） | `i64`（JSON `6.0` 不接受） | 只影响手改 JSON；TS 自身落盘写 `6` |
| 命令名 | `generation.start`、无 `generation.project.list`（工程在 `snapshot`） | 接受 `generation.start`/`generation.generate`，并新增 `generation.project.list` | 任务书要求；`snapshot` 未扩展 |
| `GenerationService` | 内存队列 + 后台 `pump()` | Store 队列 + 显式同步 `run_next()` | 纯逻辑层；不启动线程（应用层后续接 worker 即可） |
| 状态机 | 宽松赋值 | 显式迁移表（非法迁移拒绝） | 更严格；恢复路径 `fail_interrupted` 直接写终态 |
| 进度 | WebSocket `progress_state`/`executing` | `/history`+`/queue` 轮询 | 采样细粒度进度/WS 属未做项 |
| 进程 | 受管 `spawn` + 15s taskkill + 崩溃监控 | 只探测，不启动/不接管 | 未做项；默认拒绝非托管服务，`allow_unmanaged` 仅供测试/联调 |
| H3 安装 | 下载/解压/uv/pip/校验全执行 | 目录布局 + 真实状态 + 安装计划 | 执行动作后置（任务书允许） |
| 许可 | 安装前接受并写回执 | `accept_license()` 写回执；`submit` 用真实回执门禁 | 无 UI 入口 |
| 快照 | `Snapshot.generationProjects/generationJobs/h3Runtime/generationAttention` | 未改 `Snapshot`（P2 结构） | UI 接线/网络探测开销留待后续 |

---

## 4. 测试

### 4.1 P5b 默认测试（不 spawn、不联网）

```text
cargo test --lib logic::generation
→ test result: ok. 73 passed; 0 failed; 0 ignored

cargo test --test p5b_generation
→ test result: ok. 3 passed; 0 failed; 0 ignored
```

按模块（全部为 P5b 新增）：

| 模块 | 用例数 | 覆盖 |
|---|---:|---|
| `project` | 10 | 6 种节点往返、缺字段/未知字段/未知 kind、必填可空 assetId、重复 ID/非法边/自环、上限与数值域、trim、H3 请求校验/往返、字面量对齐 |
| `graph` | 12 | 稳定拓扑/循环、上游顺序/闭包、连接错误文案、首尾帧角色分配与占用、批量连接/能力切换、复制分支、整图计划（依赖/输出/step_request）、计划拒绝环/超限、单节点编译（提示拼接/参考/错误）、上游输出解析 |
| `job` | 8 | queued→running→succeeded、排队/运行中取消、失败进度/阶段、非法迁移、序列化 + 未知字段、字段校验、zod datetime 形状、attention camelCase |
| `workflow` | 7 | 帧数/画布、真实内置 ref2va 模板、fl2va 首尾帧/移除未绑定 loader、缺绑定/数量不一致/分辨率绑定、包装模板 + 错误结构、素材顺序 |
| `backend` | 4 | CancelToken 共享、Scheduled 资源 acquire/release（成功/失败/acquire 失败）、输入快照往返 |
| `runtime` | 10 | 内嵌 catalog 校验、引擎回执/文件、部分下载进度、模型回执/大小不匹配、setup 三态、安装计划/延迟错误、too-core 参数/NDJSON、路径穿越、catalog 非法值 |
| `comfyui` | 11（10 默认 + 1 ignored） | 环回端点限制、HTTP prompt/history/queue/interrupt、chunked 解码、非 JSON/HTTP 500、history 失败/输出路径/缺文件、queue 状态、status missing/stopped/非托管/ready、activate 写 active.json、fake server 端到端 run、运行中取消、真实环回（ignored） |
| `service` | 11 | 入队→成功、重复提交/许可/模型/运行环境门禁、排队/运行中取消、失败落盘、输入锁定、快照/attention、状态不可用 attention、活动监听阈值/继续等待、关闭取消排队、时间格式 |

### 4.2 命令接线集成测试（`tests/p5b_generation.rs`，3 个）

- `project_save_list_delete_round_trip`：list 空 → save 记录 → list → 缺字段拒绝 → delete → list 空；非法 id 拒绝。
- `generate_and_cancel_commands_are_wired`：保存后 `generation.generate` 先过许可门（`h3_license_required`），写许可回执后报 `h3_model_missing`（证明「保存→编译→许可→模型→运行环境」真实链路）；`generation.start` 别名同分派；取消不存在任务 `generation_job_missing`；未知字段/缺字段 `invalid_request`。
- `generate_rejects_missing_prompt_before_runtime_probe`：空白工程在编译阶段报「请填写生成描述…」，不会误报运行环境。

### 4.3 `#[ignore]` 真实 ComfyUI 环回

```text
cargo test --lib real_comfyui_loopback_protocol -- --ignored --nocapture
→ [skip] 未发现真实 ComfyUI：http://127.0.0.1:8189；设置 TOO_H3_ENDPOINT 后重跑
→ test result: ok. 1 passed（记录跳过）
```

有环境时验证 `system_stats`、`/queue` 与 `/history` 的真实协议解析；无环境按任务书要求**记录跳过**，不伪造通过。

### 4.4 格式/构建

- 新增/改动的 P5b 文件：`rustfmt --edition 2021 --check` **0 diff**。
- 共享树 `cargo fmt --check` 在收尾时只报 `src/logic/archive.rs`（并发 P5a 文件，不在本任务范围）；全树最终格式/构建由 lead 统一复核。
- `cargo check --lib`（P5b 完成后）通过；P5b 测试二进制编译无 generation 相关警告。

---

## 5. 复现

```powershell
cd apps\desktop-egui
$env:SKIA_BINARIES_URL = 'file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
$env:CARGO_TARGET_DIR = 'target\p5b-verify'   # 与并发代理隔离，避免指纹串扰
$tmp = Join-Path (Get-Location) 'target\test-tmp\cargo-temp'; New-Item -ItemType Directory -Force $tmp | Out-Null
$env:TMP = $tmp; $env:TEMP = $tmp

cargo test --lib logic::generation            # 73 passed（P5b 范围）
cargo test --test p5b_generation              # 3 passed（命令接线）
cargo test --lib real_comfyui_loopback_protocol -- --ignored --nocapture
rustfmt --edition 2021 --check src\logic\generation.rs src\logic\generation\*.rs src\logic\store\generation.rs tests\p5b_generation.rs
```

真实 ComfyUI 联调：先由外部启动 ComfyUI（默认 `http://127.0.0.1:8189`），设置 `TOO_H3_ENDPOINT`；后端默认 `allow_unmanaged=false`，联调/测试需显式 `ComfyUIBackendOptions { allow_unmanaged: true, .. }`——这是与 TS 一致的安全语义。

---

## 6. 明确未做（P5b 边界）

1. **真实 ComfyUI 进程启动/监督**：没有 `spawn`/`taskkill`/崩溃重启/VRAM 预留/日志管道；`status` 只能识别「未启动」「非托管占用」；受管启动、ComfyUI 日志与启动 120s 看守留给后续。
2. **H3 权重下载执行**：`H3InstallPlan` 只生成步骤与 too-core 参数；下载/解压/uv/pip/Python CUDA 校验未执行（`install()` 返回 `h3_install_deferred`）；内置生成包同步也未实现。
3. **视频合成/采样进度**：`CreateVideo`/`SaveVideo` 仍由 ComfyUI 工作流完成；没有 WebSocket `progress_state`/`executing` 解析，进度只有阶段级（0.03/0.08/0.1/0.96/1.0）。
4. **应用异步编排**：`generation.generate` 只入队；`Application::generation_pump` 为同步接口，P5b 不自动起后台线程；跨线程取消通过 `active_cancel_token()` 暴露。
5. **Snapshot/画布 UI 接线**：未在 `Snapshot` 增 `generationProjects/jobs/h3Runtime/attention`（避免每次快照联网探测），画布仍是静态数据；命令已可用。
6. **AI 意图准备（`H3IntentPreparer`）**：需要本地 LLM 结构化输出，属 Node/侧车域，未移植；`GenerationJob.preparation` 字段与校验已就绪。
7. **H3 许可/安装 UI、`generation.runtime.probe`/`setup.*` 命令**：未接线（任务书只要求 save/delete/list/generate/cancel）。
8. **平台**：ComfyUI 路径/清单按 `win32-x64-nvidia` 方向；未做跨平台分支。

---

## 7. 证据索引

| 内容 | 路径 |
|---|---|
| P5b 单测（73 passed） | `apps/desktop-egui/target/p5b-testgen4.log` |
| 命令接线集成（3 passed） | `apps/desktop-egui/target/p5b-integration3.log` |
| 真实 ComfyUI `#[ignore]`（跳过） | `apps/desktop-egui/target/p5b-real-comfyui.log` |
| lib 编译检查 | `apps/desktop-egui/target/p5b-check4.log` |
| 共享树格式检查（仅 archive.rs 差异） | `apps/desktop-egui/target/p5b-fmt1.log` |
| 源码 | `apps/desktop-egui/src/logic/generation.rs`、`src/logic/generation/*.rs`、`src/logic/store/generation.rs`、`tests/p5b_generation.rs` |
| 计划勾选 | `docs/rust-port-plan.md` §P5 |
