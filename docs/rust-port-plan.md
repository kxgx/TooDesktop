# TooDesktop Electron → egui/Rust 逻辑层迁移规划

> 状态：只读分析产物（2026-11-28，当前工作树）。本文只描述映射与决策，不改代码、不改数据库、不做 Git 操作。
> 目标形态：**egui 前端 + Rust 逻辑**，空闲内存 < 100 MB、安装体积 < 50 MB、可直接从 SMB 网络盘部署。
> 证据口径：所有判断以仓库现有代码为准，引用格式 `文件:行`；体积数字为本次在本机对工作树文件的实测大小。
> 约定：文中 `contracts/x` 均指 `docs/contracts/x`；`packages/*` 行数按**非空行**统计（PowerShell `Measure-Object -Line`），合计约 1.28 万行。

---

## 0. 结论先行

1. **逻辑层不是整体重写。** `packages/*` 约 1.28 万行 TypeScript（见 §1 各包合计），其中数据契约、纯几何/时间线、模型清单与安装、SQLite 访问都可以在 Rust 侧一对一重写；真正绑定 Electron/Node 运行时的只有助手宿主、文件/工作区/PDF Worker、浏览器视图和桌面演出媒体面。
2. **「设置 → 模型」是唯一同时满足「零 SQLite 写入、已有 Rust 实现、可独立验收」的首个切片。** 它需要的下载/续传/校验/解压/分类导入/硬件检测已经在 `native/too-core` 里（101 项测试，`native/too-core/README.md:172`），TS 侧本身只是桥（`packages/ai/core-bridge.ts:11-16`）。因此 P1 可以先让本屏跑真逻辑，而不碰用户数据库。
3. **必须留在 Node 的核心是 Pi 助手宿主**：`packages/agent/host.ts` 直接依赖 `@earendil-works/pi-coding-agent`（`host.ts:5`），并依赖 Node 的 `process.send` IPC（`host.ts:14`）；Pi 会话正文由 Pi 独占（`docs/architecture.md:118`）。但**现有侧车不是 JSON-lines**：宿主是 `stdio: ['ignore','ignore','pipe','ipc']` 的 Electron IPC（`packages/agent/client.ts:28`），因此「egui ↔ Node 侧车」需要一层协议适配，见 §2.6.3。
4. **最大风险不是 serde，而是两块 Chromium 能力**：演出 overlay 用 `<video>` 播放整段视频（`apps/desktop/main/index.ts:242-280`），素材探测/派生编辑也依赖隐藏 renderer（`index.ts:224-240`、`packages/core/media-edit.ts`）。这两块在仓库内没有 Rust 等价物，决定了 < 100 MB 内存与 < 50 MB 体积能否同时成立（§5 R5/R6）。
5. **体积约束直接排除「把 Node 常驻打进基础包」**：仅 `.runtime/node/node.exe` 就 **88.5 MB**（实测），而 egui 壳 release 可执行文件 **22.6 MB**。Pi 只能做成按需组件，不能进 50 MB 基础包。

---

## 1. 逐包逻辑清单

依赖图例：**N** = 直接使用 Node API（fs/path/crypto/sqlite/http/worker/stream/child_process/net/readline）；**Z** = zod；**3P** = 第三方 npm（matter-js / pdfjs-dist / yauzl / yazl / extract-zip / Pi SDK）；**P** = 依赖外部进程（llama-server、sd-cli、too-voice、Lively、ComfyUI、too-core）。
去向图例：**R** = Rust 重写/直译；**R+** = Rust 为主、需重新设计；**N** = 留 Node 侧车；**X** = 外部进程，不迁；**?** = 需产品决策。

### 1.1 总览

| 包 | 行数（≈） | 公开服务/入口 | 主要依赖 | 总体去向 |
|---|---:|---|---|---|
| `contracts` | 941 | `Command`/`Reply`/`AppEvent`/`Snapshot`、事件动作联合、助手协议 | Z | R（serde + 手写校验） |
| `core` | 4,286 | `Application`、`Store`、`DesktopPlayback`、`TulingChat`、`CharacterLibrary`、`CharacterMemory`、`Companion`、`MusicMode`、`RpsGame`、`DiagnosticLog`、`startApi` | N/Z/3P | 混合：多数 R；`TulingChat`/`Companion` 的回合编排 N |
| `ai` | 1,839 | `LocalAIService`、`LocalAIInstallation`、`LocalModelDownloads`、`ModelRouter`、`LocalImage`、`SmallChatModel`、`TooVoiceEngine`、`VoiceClone`、`downloadExact`、`detectHardware` | N/3P/P/Z | 多数 R；推理进程 X；Pi 模型调用 N |
| `events` | 1,616 | `EventCoordinator`、`EventPackageService`、时间线/坐标/鼠标/力场/视频编辑、`animation.ts`、`rigid-scene.ts` | N/3P/3P(matter) | 编辑类 R；物理与演出 R+；overlay ? |
| `generation` | 1,189 | `GenerationService`、`compileH3Project`、`H3SetupManager`、`H3RuntimeInstaller`、`H3ModelRepository` | N/3P/P/Z | R（后台 ComfyUI X） |
| `agent` | 1,444 | `AgentService`、`AgentClient`、Pi `host.ts`、`AgentStore`、`AssistantFiles`、`WorkspaceService`、`PiResourcesStore` | N/3P(Pi)/Z | **N（必须留在 Node）** |
| `integrations` | 1,447 | `LivelyBackend`、`OutfitPlayer`、`NativeClient`、`LocalModelRuntime`、`ComfyUIGenerationBackend`、`MusicAudio` | N/P | 多数 R；Lively/ComfyUI/Ollama X 或 R |
| `update` | 11 | `windows-pe.ts` | — | R（直译） |

合计约 **12,773 行**（不含 `apps/desktop` 的 Electron 壳与 renderer）。

### 1.2 `packages/contracts`（941 行；除 `model-budget`、`terminal-text` 两个纯类型文件外均使用 Z）

| 文件 | 公开契约 | 行数 | 依赖 | 去向 |
|---|---|---:|---|---|
| `index.ts` | `regionSchema`(9)、`actionSchema`(38)、`draftSchema`(48)、`eventSpecSchema`(49-70)、`settingsSchema`(94-105)、`desktopStateSchema`(116)、`commandSchema`(230-301)、`Reply`(303)、`AppEvent`(304)、`Snapshot`(216)、`DesktopApi`(311-324) | 324 | Z | R：serde 结构 + 显式 `validate()`；命令联合用 `#[serde(tag="type")]`，动作联合用 `tag="kind"` |
| `tuling.ts` | `tulingSettingsSchema`(22-57)、`TulingState`(93-127)、`TulingCommand`(129-185)、下载行/计划/状态类型(207-211)、在线服务常量(190-201) | 212 | Z | R（36 条独立命令） |
| `characters.ts` | `characterSchema`、角色命令联合、导出/导入结果 | 131 | Z | R |
| `assistant.ts` | `aiChatRequestSchema`、`AIChatRequest/Result`、`AssistantUpdate`、`HostMessage` | 77 | Z | 类型 R；宿主协议 N |
| `models.ts` | `modelProfileSchema`(6-13)、`managedModels`(17-20)、model 命令(23-28) | 27 | Z + JSON import | R（`config/models.json` 用 `include_str!`） |
| `companion.ts` | `companionSettings`、`CompanionCommand`（16 条）、`CompanionState` | 30 | Z | R（设置）+ N（Pi 编排） |
| `browser/pi/rps/mouse/workspaces/model-budget/terminal-text` | 子协议与错误文案集合 | 140 | Z | R（少量 N 语义） |

**迁移要点**：这是整个迁移的「类型宪法」。Rust 侧应单独建 `too-contracts` crate，**先只做序列化/反序列化 + 与 zod 等价的校验**，业务 crate 只依赖它，避免每处各写一套结构体。

### 1.3 `packages/core`（4,286 行）

| 文件 | 公开入口/方法 | 契约来源 | 行数 | 依赖 | 去向 |
|---|---|---|---:|---|---|
| `application.ts` | `Application.request()`(142)、`execute()`(152-261)、`snapshot()`(62-65)、`start()/close()`(123/262)；命令分派到 desktop/events/generation/ai/characters/assistant | `contracts:230-301` | 266 | N(fs) | R：`execute` 变成 Rust 的 `Command` match；所有异步端口改成 trait |
| `store.ts` | `Store`：`settings/saveSettings`(43-51)、`desktopState/saveDesktopState`(52-71)、`assets/asset/assetPath`(73-124)、`importFile`(125-148)、`drafts/saveDraft`(149-156)、`publish`(408-419)、`published/revision`(392-398)、generation projects/jobs(420-450)、内置目录迁移(159-391) | `contracts:index`、`archive` 清单 | 451 | N(node:sqlite,fs,crypto)、Z | R：rusqlite + serde；保留 schema 7 与 meta 键（§3） |
| `desktop-playback.ts` | `play/playOnce`(107/110)、`stop`(158)、`settings`(192)、`next`(210)、`command`(217-266)、`tick`(267)、`restore`(97)、`exclusive`(98)、outfit 应用(155-157) | `contracts:94-120`、`contracts/desktop-modes-v1.md` | 285 | N(crypto)、Z | R |
| `tuling-chat.ts` | `TulingChat.command()`(768-895)、`initialize`(536)、`sharedModel`(657)、`characterChanged`(669)、`update`(732)、`clips`(410)、`send`(948)、`synthesize`(1049)、`close`(1082) | `contracts/tuling.ts:93-185` | 1077 | N(fs,crypto)、P(voice/llama)、Pi | **N（回合编排）**；其中 settings/memory/persona 文案可 R（见 §2.2） |
| `characters.ts` | `CharacterLibrary.command`(258-344)、`snapshot`(248)、`draft`(77)、`makeImage`(374)、`tickClips`(417)、`export/import`(477-580)、`prefs/chatIdle` | `contracts/characters.ts` | 572 | N(fs,stream)、Z、yauzl/yazl、P(图像) | R（数据/包）+ N（生成调用）拆分 |
| `character-memory.ts` | `CharacterMemory`(306-519)、`extractionPrompt`/`tidyPrompt`/`memoryPrompt`/`parseOps`/`tidy` | 无独立契约文件，schema 在文件内(306-519) | 502 | N(fs,crypto)、Z | R（纯 JSON + 提示词模板） |
| `companion.ts` | `Companion.command`(138-...)、`initialize`、`snapshot`、`update`、`clearHistory` | `contracts/companion.ts` | 184 | N(fs)、P(voice)、Pi | N（悬浮球回合） |
| `music-mode.ts`(+`music-rhythm/motion/waveform`) | `MusicMode`(15-55)、`MusicRhythm`、`MusicDance`、`MusicWaveform`、`musicAnchors` | `contracts/music-mode-v1.md`、`contracts:125-128` | 203 | N(crypto,fs)、Z、P(native music_audio) | R（节奏/姿态）+ X（原生音乐采集在 `native/desktop-runtime/src/music_audio.rs`） |
| `rps-game.ts`(+`rps-layout/playback`) | `RpsGame`(29-71)、`loadRpsCatalog`、`rpsOutcome/rpsClip`、`rpsControlsBounds` | `contracts/rps.ts`、`contracts/rps-game-v1.md` | 106 | N(crypto,fs)、Z | R+（演出依赖 overlay，游戏状态本身 R） |
| `diagnostics.ts` | `DiagnosticLog`：`record/copyReport/createFailureReport`；2 MiB 轮换(42-49)，路径/令牌脱敏(51-60) | `docs/diagnostics.md` | 144 | N(fs) | R |
| `api.ts` | `startApi(app)`：127.0.0.1 随机端口、Bearer、64 KiB、10 s、5 分钟 requestId 去重 | `docs/local-api.md` | 33 | N(http,crypto) | R（axum/hyper 或 std TcpListener） |
| 纯几何/小模块 | `display-placement`(14)、`interaction-geometry`(27)、`idle-order`(12)、`media-edit`(11)、`game-launcher`(24)、`generation-templates`(53)、`character-catalog`(106)、`character-prompt`(82)、`character-prefs`(35)、`desktop-interaction`(15)、`builtin-content`(59)、`tuling-persona`(18)、`desktop-item`(2)、`desktop-loading`(5) | `contracts:index`、`contracts/characters.ts` | 463 | 多为纯逻辑；`builtin-content` 用 N/Z | R（优先，无副作用） |

### 1.4 `packages/ai`（1,839 行）

| 文件 | 公开入口/方法 | 契约来源 | 行数 | 依赖 | 去向 |
|---|---|---|---:|---|---|
| `service.ts` | `LocalAIService.chat`(65-91)、`install/cancelInstall`(54-64)、`probe`(40)、`structured`(92-116)、`close`(117) | `contracts:198`、`contracts/local-ai-v1.md`、`config/models.json` | 116 | P(Ollama)、Z | R（服务端仍是 Ollama X） |
| `installation.ts` | `LocalAIInstallation.ready/ensure`：`.verified-sha256` 戳记(19-25)、`installation.json` 回执(53) | `config/runtimes.json`、`config/qwen3.8-manifest.json` | 56 | N/P、extract-zip | R（改调 too-core） |
| `model-download.ts` | `recommendedDownloads`(19-33)、`planDownloads`(47-54)、`downloadTarget`(36)、`LocalModelDownloads.start/pause`(74-128)、`downloadFailure`(56-66) | `config/local-models.json`、`contracts/tuling.ts:207-211` | 128 | N(fs)、too-core | **R（P1 核心）** |
| `model-import.ts` | `classifyModel`(18-60)、`importModels`(61-96)、`selectedChatModel`(97-103) | too-core import 契约（README:43-58） | 96 | N(fs,stream) | R（已由 too-core `import` 取代，TS 仅兼容/回退） |
| `model-pack.ts` | `isModelPack`(44-48)、`importModelPack`(74-128)：zip 目录映射 | `config/local-models.json`、包内布局(9-17) | 123 | yauzl、N | R（zip crate） |
| `core-bridge.ts` | `coreDownload/coreExtract/coreImport/coreHardware`、`setCoreCommand` | `native/too-core/README.md:84-90` | 80 | N(child_process,readline)、P(too-core) | **X→R**：Rust 进程内直接调 too-core lib，CLI 保留给诊断 |
| `download.ts` | `downloadExact`(13-21)、`fileDigest` | 同上 | 21 | N | 并入 too-core |
| `hardware.ts` | `detectHardware`(10-12) | too-core `hardware` | 10 | P(too-core) | R（P1） |
| `model-router.ts` | `ModelRouter.list/resolve/save/remove/test/chat`(19-104)；`models.json`(23)、DPAPI 密文(46,53,59) | `contracts/models.ts`、`contracts/assistant-models-v1.md` | 104 | N、Z、fetch | R（DPAPI + reqwest） |
| `local-image.ts` | `LocalImage.generate`(117+)、`imageArgs`(76-94)、`imageSize`(59) | `contracts:139-145`、`R060` | 181 | P(sd-cli)、N | R（进程监督 + 进度解析） |
| `llama-process.ts` / `small-llm.ts` / `embedding.ts` / `voice-clone.ts` | 启停/就绪探测/参数拼装 | `config/models.json` | 306 | P(llama-server) | X（Rust 只做监督） |
| `voice.ts` / `too-voice.ts` | `LocalVoice`、`TooVoiceEngine`：解压语音引擎、NDJSON 事件 | `contracts/companion-voice-v1.md` | 134 | P(.NET voice-engine)、N(readline) | X（Rust 监督；NDJSON 协议保留） |
| `remote-chat.ts` / `online-voice.ts` / `chat.ts` | `requestEndpointChat`、`transcribeOnline`、`synthesizeOnline`、`consumeChat` | `contracts/assistant.ts` | 197 | fetch、Z | R |
| `shared-structured.ts` / `flash-next-service.ts` / `flash-next-installation.ts` / `qwen-iq4.ts` / `resources.ts` | 结构化输出、Flash-Next/IQ4 服务与安装、资源租约 | `contracts/flash-next-v1.md`、`contracts/qwen-iq4-v1.md` | 222 | N/P/Z | R（模型进程 X） |
| `png-alpha.ts` | `decodeRgba/encodeRgba/tightenPngAlpha` | — | 65 | N(zlib) | R（image/png） |

### 1.5 `packages/events`（1,616 行）

| 文件 | 公开入口/方法 | 契约来源 | 行数 | 依赖 | 去向 |
|---|---|---|---:|---|---|
| `coordinator.ts` | `EventCoordinator.trigger`(34-128)、`cancel`(129-134)、`finish`(135-...)、`waitForRecovery` | `contracts/timeline-v2.md`、`event-mouse-v1.md` | 166 | N(timer/Abort)、overlay | R（原生协议已是 JSON-lines，`integrations/native.ts:67-100`） |
| `archive.ts` | `EventPackageService.export/import/importBuiltin/upgradeBuiltin/cancel`(71-214) | `contracts/event-package-v1.md`、`contracts:77-89` | 214 | yauzl/yazl、N(stream) | R（zip crate；流式限额） |
| `animation.ts` | `createIconScenePlayer`(377)、`iconScene`(383)、`selectedIcons`、`actionSpan`(37) | `contracts/icon-physics-v2.md` | 374 | 纯逻辑（但语义依赖 120 Hz 确定性物理） | R+（物理等价性见 §5 R7） |
| `rigid-scene.ts` | `createRigidScenePlayer`(13)、Matter.js 世界(2-29) | 同上 | 69 | **matter-js** | R+（需 Rust 2D 物理或保留算法移植） |
| `timeline.ts` / `editing.ts` / `video-editing.ts` / `video.ts` / `mouse*.ts` / `region-editing.ts` / `force-fields.ts` / `coordinates.ts` / `builtin-coordinates.ts` / `window-preview.ts` | 纯编辑/时间映射/坐标/预览 | `contracts/timeline-v2.md`、`event-video-v1.md`、`event-coordinates-v1.md`、`icon-force-fields-v1.md` | 726 | 纯逻辑（`builtin-coordinates` 仅 `node:util`） | R（最安全的移植批次） |
| `builtin.ts` | `ensureBuiltinEvents`(42)、`builtinMediaPresent`(35)、`isLegacyBuiltin`(18) | `contracts/builtin-events-v1.md` | 67 | N(fs)、Z | R |

### 1.6 `packages/generation`（1,189 行）

| 文件 | 公开入口/方法 | 契约来源 | 行数 | 依赖 | 去向 |
|---|---|---|---:|---|---|
| `service.ts` | `GenerationService.snapshot`(40)、`probe`(50)、`install/cancelInstall`(65/76)、`save/delete`(83/94)、`submit`(105-130)、`pump`(138-204)、`cancel`(205)、`close` | `contracts:181-215`、`contracts/generation-pack-v1.md` | 209 | N、Z | R（队列/持久化纯逻辑） |
| `project.ts` / `graph.ts` / `comfy-workflow.ts` / `character-project.ts` / `settings.ts` / `activity-watch.ts` / `backend.ts` / `scheduled-backend.ts` | `compileH3Project`(48)、连接规划(46-82)、ComfyUI 工作流编译(46)、角色模板(30)、活动监听 | `contracts:137-196` | 461 | 纯逻辑 + Z | R |
| `preparation.ts` | `H3IntentPreparer`(44-...)、intent 校验/编译(27-43) | `contracts/generation-pack-v1.md` | 80 | 依赖 LLM（经 ModelRouter） | R（LLM 调用经 sidecar/HTTP） |
| `setup.ts` / `runtime-installer.ts` / `model-repository.ts` | H3 安装状态机、运行时下载解压、权重仓库校验 | `contracts/generation-pack-v1.md`、`config/h3-*.json` | 439 | N(stream/child_process)、extract-zip、P(Python) | R（下载/解压复用 too-core；Python X） |

> `ComfyUIGenerationBackend` 在实现上属于 `packages/integrations`（412 行，见 §1.8），不计入本包 1,189 行。

### 1.7 `packages/agent`（1,444 行）——**必须留在 Node**

| 文件 | 公开入口/方法 | 契约来源 | 行数 | 依赖 | 去向 |
|---|---|---|---:|---|---|
| `host.ts` | Pi 宿主：`process.send`(14)、消息循环(85-227)、`ModelRuntime.create`(60)、`createAgentSession`(169)、ready(229) | `contracts/assistant.ts:HostMessage`、`docs/contracts/assistant-pi-v1.md` | 228 | **Pi SDK、Node IPC** | **N** |
| `service.ts` | `AgentService.command`(86-180+)、`overview`(56)、`submit/cancel`、workspaces/files/browser 命令、queue | `contracts/assistant.ts`、`assistant-task-v2.md` | 540 | N、Pi、Z | **N**（协议端点由 Rust 调用） |
| `client.ts` | `AgentClient.start/request/send/close`(12-72)：20 s 握手、版本校验、24 MB 上限、退出拒绝 | 同上 | 71 | N(child_process, IPC) | **N 实现 → Rust 重写客户端协议**（§2.6.3） |
| `store.ts` | `AgentStore`：`assistant.sqlite` schema 3(9-38)、任务/步骤/会话/队列 | `contracts/assistant.ts` | 83 | N(node:sqlite) | **N**（与 Pi 同进程，保持唯一写者） |
| `workspaces.ts` / `files.ts` | `WorkspaceService`（路径校验/读写/版本）、`AssistantFiles`（附件、PDF Worker） | `assistant-workspaces-v1.md` | 253 | N、pdfjs-dist、worker_threads | **N** |
| `pi-runtime.ts` / `provider.ts` / `tools.ts` | 原生工具、模型 provider、工具 schema | Pi SDK | 187 | Pi SDK、Z | **N** |
| `document-worker.ts` / `tool-results.ts` | PDF 文本提取 Worker、工具结果投影 | `assistant-task-v2.md` | 43 | worker_threads、pdfjs-dist、Z | **N** |
| `browser-preview.ts` | `previewFile/servePreview`（loopback 静态服务） | `assistant-browser-v1.md` | 39 | N(http) | N 或删除（主助手已暂停，`index.ts:398-412`） |

> 关键事实：主助手 `AgentService` 在 `index.ts:398-412` 已被注释暂停，但**图零零聊天和悬浮球各自仍持有独立的 AgentService/Pi 宿主**（`index.ts:491`、`index.ts:506`）。所以「Pi 必须留在 Node」不是历史包袱，而是当前功能。

### 1.8 `packages/integrations`（1,447 行）

| 文件 | 公开入口/方法 | 契约来源 | 行数 | 依赖 | 去向 |
|---|---|---|---:|---|---|
| `native.ts` | `NativeClient.open/request/send/close/waitForRecovery`：stdio 或认证命名管道，NDJSON `{v:1,type,...}` | `contracts/event-window-v1.md`、`contracts/desktop-host-v1.md` | 118 | N(net/readline/child_process) | **R**（Rust 侧直接持有该连接；协议不变） |
| `lively.ts` / `lively-process.ts` / `lively-profile.ts` | `LivelyBackend.ensure/apply/stop/settings/close`(22-225)、进程探测、`.NET` 环境、便携 profile 联接 | `contracts/wallpaper-v1.md`、`docs/architecture.md:110,140` | 447 | N、P(Lively) | R（Win32 目录联接/Junction 用 `windows` crate；Lively 仍是 X） |
| `outfit-player.ts` / `outfit-player-page.ts` | 临时 loopback 媒体服务 + 编号视频/SSE、HTML 播放页 | `contracts/desktop-loading-v1.md` | 206 | N(http)、WebView2 | R+（HTTP 可 R；播放仍是 Lively/WebView2） |
| `music-audio.ts` | `MusicAudio` 环回音频设备事件 | `music-mode-v1.md` | 20 | 原生 `music_audio.rs` | X（已原生） |
| `local-model.ts` | `LocalModelRuntime.start/stop/status/unload`、`localJson`、`childEnvironment` | `contracts/local-ai-v1.md` | 115 | N、P(Ollama) | R |
| `comfyui-generation.ts` | `ComfyUIGenerationBackend.status/activate/run/close`：受管 ComfyUI 进程 + HTTP/WS | `generation-pack-v1.md` | 412 | N/P | R+ |
| `flash-next-runtime.ts` / `dotnet-runtime.ts` | llama 运行时参数、.NET 运行时探测 | `contracts/flash-next-v1.md` | 121 | N/P | R |
| `lively-layout.ts` | 关闭装扮布局的纯函数 | — | 8 | — | R |

### 1.9 `packages/update`（11 行）

`windows-pe.ts` 解析 PE 版本/架构，纯字节逻辑 → **R 直译**（无 Node API）。

---

## 2. 分层与边界决策

### 2.1 目标进程/层图

```mermaid
flowchart LR
  UI[egui 前端] -->|进程内 Command/事件| APP[Rust 应用服务层]
  APP --> DB[(rusqlite: too-desktop.sqlite)]
  APP --> FILES[data/assets + models + JSON 配置]
  APP -->|库调用| CORE[too-core: 下载/校验/解压/导入/硬件]
  APP -->|JSON-lines NDJSON| PI[Node 侧车: Pi 宿主]
  PI -->|模型请求| APP
  APP -->|stdio/pipe JSON| NATIVE[too-desktop-runtime.exe]
  APP -->|CLI/HTTP| LIVELY[Lively 壁纸引擎]
  APP -->|HTTP/WS| COMFY[ComfyUI 受管进程]
  APP -->|HTTP| OLLAMA[llama-server / Ollama]
  APP -->|NDJSON| VOICE[too-voice.exe]
  APP -->|HTTP| API[本机 local-api]
  MEDIA[媒体面：视频解码/合成] -.未决.-> APP
```

### 2.2 必须留在 Node 的部分（不可在 P0-P3 前改动）

| 能力 | 证据 | 结论 |
|---|---|---|
| Pi 会话宿主、模型 provider、工具循环、会话树/分支/压缩/导出 | `packages/agent/host.ts:5,14,60,169,229`；`config/agent-runtime.json`（Node 24.19.0 / Pi 0.85.1） | 保留独立 `node.exe` 侧车；Rust 只做协议客户端 |
| 助手元数据库 `assistant.sqlite` | `packages/agent/store.ts:9-38` | 与 Pi 同生命周期，由侧车独占写；Rust 不打开 |
| 工作区/附件/PDF 解析 | `packages/agent/workspaces.ts:17-92`、`files.ts:3,12`、`document-worker.ts:1-27`（pdfjs-dist + worker_threads） | 保留 Node；Rust 只接收文件元数据/预览 |
| 网页浏览视图 | `apps/desktop/main/assistant-browser.ts:1,14`（`WebContentsView`） | 主助手已暂停，可暂缓；若要保留，需 Chromium/WebView2 |
| `.toochar`/模型包 ZIP 的 Node 旧实现 | `packages/core/characters.ts`、`packages/ai/model-pack.ts`（yauzl） | 不是「必须」，P2/P5 可改 Rust `zip`；Node 侧仅作对照 |

**必须留在 Node 的准确集合 = `packages/agent` 的运行时侧**（`host/service/store/workspaces/files/pi-runtime/provider/tools/document-worker`，约 1.4k 行）；`client.ts` 的协议由 Rust 重写，`browser-preview.ts` 若保留网页助手再保留。其它包里的 Node API 都只是实现手段，不是不可替代能力。

### 2.3 迁 Rust 原生（进程内）

- **数据/配置/状态**：`Store`（rusqlite）、`Application` 命令分派、`DesktopPlayback`、`CharacterMemory`、角色库数据、`DiagnosticLog`、本机 HTTP API。
- **文件/媒体元数据**：模型清单扫描、`selected.json`、下载计划/断点/校验、解压、导入（复用 `too-core` lib）、图片尺寸/缩略图（`image` crate）、PNG alpha。
- **下载/安装**：`LocalAIInstallation`、`LocalModelDownloads`、H3 运行时/权重仓库、Flash-Next/IQ4 —— 改用 `too-core` 原语，不再 spawn `too-core.exe`（保留 CLI 以便诊断与测试）。
- **纯逻辑**：事件时间线/坐标/鼠标/力场/视频编辑、生成画布编译/图算法、PE 解析、主题与 UI 几何。
- **进程监督**：llama-server / Ollama / sd-cli / too-voice / Lively / ComfyUI 的启动、就绪、超时、Job Object 级联终止、日志脱敏。当前这些散落在 TS（`llama-process.ts`、`local-model.ts`、`lively-process.ts`、`local-image.ts`、`too-voice.ts`），Rust 侧应统一成一个 `ProcessSupervisor`。

### 2.4 外部进程（既不迁 Rust 也不留 Node，只被监督）

| 进程 | 现值 | 说明 |
|---|---|---|
| `too-desktop-runtime.exe` | `native/desktop-runtime`（约 55 KB `main.rs` + 事件/鼠标/窗口模块） | 协议保持 JSON-lines；Rust 服务直接发命令 |
| `too-core.exe` / `too-core` lib | `native/too-core`（101 测试） | P1 起改为 lib 调用；CLI 保留 |
| `llama-server.exe` / Ollama | `.runtime/llama`、`data/ai/runtime/ollama` | 本地对话/语音/embedding；Rust 监督 + HTTP |
| `too-voice.exe`（.NET 9） | `native/voice-engine` | 唤醒词/ASR/TTS；NDJSON 事件 |
| `sd-cli.exe` | `.runtime/sdcpp` | 本地生图；Rust 解析进度 |
| `Lively.exe`（.NET 9 + WebView2） | `.runtime/lively` | 壁纸/桌面视频；Rust 通过公开 CLI 控制 |
| 受管 ComfyUI/Python | `data/generation/engines` | 仅环回；Rust 监督 |

### 2.5 未决边界：Chromium 媒体面

现状证据：

- 演出 overlay 是 Electron `BrowserWindow`，实际画面由 renderer 的 `<video>` 播放（`apps/desktop/main/index.ts:242-280`；`SurfacePayload` 的 `kind:'overlay'` 在 `contracts/index.ts:310`）。
- 素材探测（尺寸/时长/缩略图）也用隐藏 renderer 解码（`index.ts:224-240`）。
- 媒体派生（截帧/裁剪/裁剪视频）由隐藏 renderer 编码 WebM（`packages/core/media-edit.ts`、`docs/architecture.md:68`）。
- 桌面加载页/互动悬浮球/猜拳操作面板同样是 HTML 窗口（`index.ts:581`、`578`、`250`）。

egui 没有内建视频解码器。可选路线：

| 方案 | 优点 | 代价 | 建议 |
|---|---|---|---|
| A. 保留一个「媒体宿主」进程（Electron 或 WebView2），只负责播放/探测/编码 | 行为与素材兼容性最高；复用现有 renderer 页面 | 多一个进程与运行时；内存可能突破 100 MB；WebView2 在 Win10 22H2 需 Evergreen Runtime | **P3 做 A/B 决策 spike**；A 作为保底 |
| B. 原生媒体栈（Media Foundation / libmpv / ffmpeg） | 单进程、内存可控、可去掉 Chromium | MP4/WebM 编解码覆盖、逐帧进度、seek 语义都要重做；`too-desktop-runtime` 的窗口合成要重写 | 若产品接受「WebM 逐步降级为 MP4」可走 B |
| C. 混合：桌面演出用原生，编辑预览用轻量 WebView2 | 折中 | 两套媒体路径，测试矩阵翻倍 | 不推荐首选 |

**在决策前，P3 之后的阶段不要把 overlay 相关代码删掉**：`EventCoordinator` 的 OverlayFactory 在 `packages/events/coordinator.ts:12,34-128`，删除会同时破坏演出、猜拳、音乐模式。

> **2026-11-28 已决/已落地：选 B（ffmpeg CLI 子进程），体积不限。** 实现位于
> `apps/desktop-egui/src/logic/media/`（`probe`/`thumbnail`/`VideoPlayer`）与 `media_demo.rs`；
> 覆盖 H.264/HEVC/VP9/VP8/ProRes 4444、VP9/VP8/ProRes alpha、SMB 直读、PTS 帧时钟/seek/循环/丢帧。
> 能力矩阵、性能（1080p60 呈递 60.1 fps、1440p30 30.1 fps、4K30 16.3 fps）、分发体积（官方静态 404.61 MiB；
> 最小集 187.21 MiB）与遗留（音频/编码导出/硬件解码/4K 实时/HDR 等）见
> [`docs/media-ffmpeg-report.md`](media-ffmpeg-report.md)。

### 2.6 IPC 设计

#### 2.6.1 egui ↔ Rust 服务（进程内）

- **单入口**：Rust 侧定义 `enum Command`（serde `tag="type"`，与 `packages/contracts/index.ts:230-301` 一一对应），`handle(cmd) -> Reply`。UI 不直接调 Store，只发命令/读 `Snapshot`。
- **两条路径**：
  - 同步/短操作（`snapshot`、`settings`、`desktop.layout` 的纯计算）：直接返回；
  - 长任务（下载、导入、安装、生成、演出）：返回 `task_id`，进度通过 `AppEvent` 通道推送。现有 TS 用 `changed()` 全量快照（`apps/desktop/main/index.ts:202-205`），egui 侧必须改成 **脏标记 + 合并**：每帧只读取被标记的子状态，避免把 `assets`/`generationProjects`/base64 任务栏图（`contracts/index.ts:307`：任务栏截图约 4 MB base64/张、图标最多 512 个、单图标图 400 KB）反复序列化到 UI 线程。
- **线程模型**：UI 线程只做渲染与命中测试；后台 tokio runtime 执行 IO；共享状态用 `Arc<RwLock<...>>` 或 actor + `crossbeam_channel`。命令结果通过 `mpsc` 回 UI，并 `ctx.request_repaint()`。
- **错误契约**：保持 `Reply = {ok:true,data} | {ok:false,error,code}`（`contracts/index.ts:303`）与 `AppError.code`（`packages/core/store.ts:14`）；用户可见文案必须保持原文（`docs/local-api.md:15`），Rust 错误类型用 `thiserror` 映射 code/message。

#### 2.6.2 本机 HTTP API

保持 `docs/local-api.md` 的完全兼容：

- `127.0.0.1` 随机端口、`data/local-api.json` 的 `{endpoint,token,protocol:1}` 格式（`packages/core/api.ts:31`）；
- `POST /v1/commands`、`Authorization: Bearer`、拒绝带 `Origin`（`api.ts:13-15`）、64 KiB（18）、10 s（28）、5 分钟 requestId 去重（21）、`assistant./event.package./character./assets.import/app.*` 仅 GUI（20）。
- Rust 实现建议用 `axum` 或 `tiny_http`（体积敏感就 std `TcpListener` + 手写 HTTP），但契约测试直接复用现有 `local-api.md` 示例与 `apps/desktop/main/smoke.ts:39` 的读法。

#### 2.6.3 Rust ↔ Node 侧车（JSON-lines）

现状：`AgentClient` 用 Node IPC（`packages/agent/client.ts:28` 的 `stdio: [...,'ipc']`），宿主用 `process.send`（`packages/agent/host.ts:14`），消息封套为 `{v:1,id,type,sessionId,taskId,data,error}`（`host.ts:47`）。`AgentClient` 的 20 s 启动超时、ready 版本校验、24 MB 上限、退出拒绝（`client.ts:29-54`）是必须保留的语义。

`node.exe` 已经是随包侧车（`electron-builder.yml:97-102`，`config/agent-runtime.json` 锁 24.19.0）。迁移不是“重做 Pi”，而是把父进程从 Electron 换成 Rust：**新增一个只做 stdin/stdout 转发的薄入口，Pi 会话/工具逻辑照旧**；宿主内部把 `process.send`/`process.on('message')` 换成逐行 JSON 即可。

**新协议（仅换传输层）**：

```
Rust SidecarClient（tokio::process）
  stdin  ← 父进程→宿主：{"v":1,"id":…,"type":"run|history|control|native-tool|steer|fork|cancel|reply|delta",…}
  stdout → 宿主→父进程：{"v":1,"id":…,"type":"ready|reply|text|phase|tool-error|extension-event|user|model|tool|extension-ui|model-cancel",…}
  stderr → 仅启动前保留最后 8 KB 诊断；ready 后丢弃（对齐 client.ts:32-43）
```

封套字段沿用 `{v:1,id,type,sessionId,taskId,data,error}`（`host.ts:47`）；每行独立 JSON，行硬上限 8 MB。

要点：

1. **握手**：宿主先发 `{"type":"ready","data":{"node":"24.19.0","pi":"0.85.1"}}`（`host.ts:229`）；Rust 校验 `config/agent-runtime.json` 的版本，失败即报「助手运行组件版本不匹配」。启动超时 20 s（`client.ts:30`）。
2. **取消/退出**：`{"type":"cancel","taskId":…}` 对应 `host.ts:94-97`；stdin 关闭即宿主 `process.on('disconnect')`（`host.ts:228`）的替代，需新增 `stdin.on('end')` 退出路径。
3. **大消息**：现有上限 24 MB（`client.ts:36`、`host.ts:87`），`native.ts:70` 的同类上限是 8 MB。JSON-lines 单行过大易触发管道背压；建议：
   - 文本/工具结果照常走 JSON，单行硬上限 8 MB；
   - 图片/附件改为「临时文件 + 路径 + sha256」传递（与 `pi-runtime.ts:18` 的路径校验一致），避免 base64 膨胀；
   - 行解析用 `BufReader::read_until(b'\n')` + 上限保护。
4. **环境隔离**：保留 `client.ts:26` 的 `TOO_AGENT_ROOT/PI_CODING_AGENT_DIR/HOME/USERPROFILE/APPDATA/LOCALAPPDATA/npm_config_cache`、清空代理与 `NODE_OPTIONS`；Rust 侧用 `Command::env_clear()` 后逐项设置，禁止继承用户环境（安全边界）。
5. **进程树**：Windows 上必须用 Job Object（`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`）保证宿主退出时连同其子进程（shell 工具）一起结束；仅在超时后 `child.kill()` 不够（现有代码中未见显式的 Job Object 管理，迁移时应补上）。
6. **模型回调**：Pi 通过 `rpc('model', …)` 把模型请求发回父进程（`host.ts:49-64`），Rust 侧就地调用 `ModelRouter`（本地/远程）并流式回 `delta`。这正是侧车不直接持有 API Key 的原因（`docs/architecture.md:104`）；迁移后密钥仍只应保存在 Rust 的 DPAPI 存储中。
7. **事件投影**：`AssistantUpdate`（`contracts/assistant.ts`）里的 `sequence`（`service.ts:80`）必须保留单调序号，egui 侧按序号丢弃过期更新。

#### 2.6.4 其它链路

| 链路 | 协议 | 现状 | 迁移动作 |
|---|---|---|---|
| Rust ↔ too-desktop-runtime | stdin/stdout 或认证命名管道，NDJSON `{v:1,type,id,...}` | `packages/integrations/native.ts:67-100` | Rust 直接实现，保留超时 4 s/15 s/130 s（`native.ts:96`）与 `waitForRecovery`（111-118） |
| Rust ↔ too-core | NDJSON 进度 + 最终结果 | `packages/ai/core-bridge.ts:33-57`、`native/too-core/README.md:7-13` | 同仓 lib 调用；CLI 保留 |
| Rust ↔ too-voice | NDJSON 事件 | `packages/ai/too-voice.ts` | 保持子进程 + NDJSON |
| Rust ↔ 语音/模型/ComfyUI | HTTP 环回 | `local-model.ts`、`comfyui-generation.ts` | reqwest/axum 客户端 |
| Rust ↔ 媒体宿主（若选 A） | 同 JSON-lines 或本机 HTTP | 新设计 | 独立于 Pi 侧车，不共享协议 |

---

## 3. 数据与持久化

### 3.1 数据根与目录

- 数据根：开发 `.data/app`；打包版 `TooDesktop.exe` 同级 `data`；可用 `TOO_DATA_DIR` 覆盖（`apps/desktop/main/index.ts:109`）。`userData` 也指向 `data/electron`（110），临时目录 `data/tmp`（113-115）。
- 关键路径（均由 `index.ts` 装配）：

| 路径 | 内容 | 证据 |
|---|---|---|
| `data/too-desktop.sqlite` | 素材、设置、草稿、发布版本、生成项目/任务 | `packages/core/store.ts:26-33` |
| `data/assets/UUID 标识.<ext>` / `UUID 标识.thumb.png` | 素材副本与缩略图 | `store.ts:116-140` |
| `data/logs/too-desktop.log`、`diagnostic-latest.txt` | 诊断，2 MiB 轮换 | `packages/core/diagnostics.ts:29-49` |
| `data/local-api.json` | 本机 API endpoint/token | `packages/core/api.ts:31` |
| `data/models/<kind>/…` + `llm/selected.json` | 本地模型（`TOO_MODELS_DIR` 可覆盖） | `index.ts:495`、`packages/ai/model-download.ts:36,113` |
| `data/ai/models.json` | 用户模型连接（含 DPAPI 密文） | `packages/ai/model-router.ts:23`、`index.ts:489` |
| `data/ai/installation.json` | 内置 Qwen 安装回执（stamps） | `packages/ai/installation.ts:18-25` |
| `data/ai/runtime/ollama`、`data/ai/models`、`data/ai/profile`、`data/ai/logs` | 受管 Ollama | `index.ts:322` |
| `data/generation/{engines,packages,models,receipts,results}` | H3 运行时/包/权重/许可回执 | `index.ts:319`、`packages/integrations/comfyui-generation.ts:58-61`、`packages/generation/model-repository.ts:51-53` |
| `data/characters/characters.v2.json`（+ v1 保留 + `backup-r027/`） | 用户角色 | `packages/core/characters.ts:45-47,123,150-162` |
| `data/tuling/settings.json`、`session*.json`、`memory/<character>.json`、`voice-keys.json` | 图零零设置/会话/记忆/加密密钥 | `packages/core/tuling-chat.ts:90,139-145,204`、`character-memory.ts:306-333` |
| `data/companion/settings.json`、`display/<session>.json` | 悬浮球设置/展示消息 | `packages/core/companion.ts:27,36,67` |
| `data/voice`、`data/tuling-voice` | 本地语音与语音引擎数据 | `index.ts:416,504` |
| `data/assistant/assistant.sqlite`（旧主助手，已暂停）、`data/tuling/agent/assistant.sqlite`、`data/companion/agent/assistant.sqlite` | 三套 Pi 元数据库 + `sessions/<id>/*.jsonl` | `index.ts:400,491,506`、`agent/store.ts:13`、`agent/host.ts:67-69` |

### 3.2 `too-desktop.sqlite`（schema 7）

```text
meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)
assets(id TEXT PRIMARY KEY, file TEXT NOT NULL, data TEXT NOT NULL)
drafts(id TEXT PRIMARY KEY, data TEXT NOT NULL, updated_at TEXT NOT NULL)
revisions(id TEXT PRIMARY KEY, event_id TEXT NOT NULL, revision INTEGER NOT NULL,
          data TEXT NOT NULL, published_at TEXT NOT NULL, UNIQUE(event_id, revision))
generation_projects(id TEXT PRIMARY KEY, data TEXT NOT NULL, updated_at TEXT NOT NULL)
generation_jobs(id TEXT PRIMARY KEY, data TEXT NOT NULL, updated_at TEXT NOT NULL)
```

来源：`packages/core/store.ts:28-33`。`meta` 里的键（Rust 必须全部识别并原样保留）：

| meta key | 用途 | 证据 |
|---|---|---|
| `schema` | 版本门；只接受 1-7，写入 7；升级前 `VACUUM INTO` 备份 | `store.ts:34-40` |
| `settings` | `Settings` JSON | `store.ts:43-51` |
| `desktop-playback:v1` | `DesktopState` JSON（壁纸/图零零两套 profile） | `store.ts:52-69` |
| `retired-content:v1` | 内置内容退役清单 | `store.ts:72,314` |
| `replace-final-content-request:v1` | 最终目录替换请求 | `store.ts:277-280,318` |
| `builtin-event:<id>` | 内置演出安装标记 | `store.ts:168,184` |
| `builtin-media:<key>` | 内置媒体升级回执 | `store.ts:185,356` |
| `builtin-final-current` | 最终目录信息 | `store.ts:186,227` |
| `builtin-final-recovery:<release>` / `builtin-final-labels:<sha256>` | 迁移恢复/改名回执 | `store.ts:225,237,264,311` |
| `builtin-primary-coordinates:v1` / `builtin-legacy-retired:v1` | 坐标迁移/旧样例清理 | `store.ts:367,380` |
| `builtin-choreography:default-skin-r618-v2` | 默认皮肤编排修复回执 | `store.ts:188` |

写入语义（必须保持）：
- `BEGIN IMMEDIATE` + 成功提交/失败回滚（`store.ts:68-70,160-171,208-213,223-229,262-270,309-320`）。
- 素材复制失败不产生素材（`store.ts:130-147`）；文件名只允许 basename（122）；8 GB 上限（129）。
- 发布版本不可变，版本号 `MAX(revision)+1`（408-419）。
- 上次中断的生成任务在启动时标失败（446-450）。

### 3.3 `assistant.sqlite`（schema 3）

```text
meta(version INTEGER NOT NULL)
sessions(id TEXT PRIMARY KEY, title TEXT NOT NULL, updated_at TEXT NOT NULL,
         archived INTEGER NOT NULL DEFAULT 0, workspace_id TEXT)
tasks(id TEXT PRIMARY KEY, session_id TEXT NOT NULL, request_id TEXT UNIQUE NOT NULL, data TEXT NOT NULL)
steps(id TEXT PRIMARY KEY, session_id TEXT NOT NULL, task_id TEXT NOT NULL, args TEXT NOT NULL, data TEXT NOT NULL)
workspaces(id TEXT PRIMARY KEY, data TEXT NOT NULL)
files(id TEXT NOT NULL, session_id TEXT NOT NULL, data TEXT NOT NULL, PRIMARY KEY(id, session_id))
questions(id TEXT PRIMARY KEY, session_id TEXT NOT NULL, data TEXT NOT NULL)
controls(id TEXT PRIMARY KEY, data TEXT NOT NULL)
queue(id TEXT PRIMARY KEY, session_id TEXT NOT NULL, data TEXT NOT NULL,
      paused INTEGER NOT NULL DEFAULT 0, position INTEGER NOT NULL)
```

来源：`packages/agent/store.ts:14-31`。启动时把未完成的 task 置 `interrupted`、running step 置 `unknown`（33-37），并把队列整体暂停（32）。**Rust 不打开此库**：Pi 侧车是唯一写者（避免双写）。

### 3.4 JSON 配置（Rust serde 映射）

| 文件 | 结构/契约 | 兼容要求 |
|---|---|---|
| `data/tuling/settings.json` | `tulingSettingsSchema`（`contracts/tuling.ts:22-57`），默认值由 zod 填充 | 读时容忍缺失字段并按默认值补齐；写时保留用户键顺序无要求，但字段集合需与 TS 一致 |
| `data/voice-keys.json` | `{asr?: base64(DPAPI), tts?: base64(DPAPI)}`（`tuling-chat.ts:204-215`） | 必须能用 DPAPI 解密（见 §5 R4） |
| `data/ai/models.json` | `{version:1, profiles:[{...modelProfile, id, revision, secret?}]}`（`model-router.ts:24-29`） | 保留 `secret` 密文；`managedModels` 不写入此文件（`models.ts:17-20`） |
| `data/models/llm/selected.json` | `{"file":"<name>"}`（`model-download.ts:113`、`model-import.ts:87`） | 原子写入 `<file>.partial` + rename |
| `data/ai/installation.json` | `{version:1, verifiedAt, digest, stamps:[{path,bytes,mtime}]}`（`installation.ts:53`） | mtime 比较依赖文件系统精度；SMB 上必须容忍 1-2 s 抖动或改用 hash+size |
| `data/characters/characters.v2.json` | `{version:2, active, characters[], prefs, defaultOutfits, defaultOutfitsDone, outfitLooks, candidates, clipJobs, migratedFrom?}`（`characters.ts:27-43`） | 读坏时改名保留并回退 v1（128-143）；v1 永不修改 |
| `data/tuling/memory/<id>.json` | 记忆 schema + `notes/diaryUpTo/relationship`（`character-memory.ts:306-333`） | 读坏时改名 `.unreadable-<ts>`（322） |
| `data/companion/settings.json` | `companionSettings`（`contracts/companion.ts:4-5`） | `revision` 乐观并发；`games` 唯一 |
| `data/generation/receipts/*.json` | 许可接受/校验回执（`runtime-installer.ts`、`architecture.md:182`） | 只读校验；不写许可 |
| `data/local-api.json` | `{endpoint,token,protocol:1}`（`api.ts:31`） | 每次启动新 token/端口；不写日志 |

### 3.5 Rust 侧映射方案

- **数据库**：`rusqlite` 的 `bundled` 特性把 SQLite 静态链入，避免额外 DLL；Rust 目标同时考虑 MSVC 运行库静态链接（`+crt-static`），以适配干净机器/SMB 部署。保持同一文件名、同一 schema、同一 WAL 设置；用 `Connection::pragma_update(None, "journal_mode", "WAL")`。**不升 schema 版本**，`meta.schema` 永远写 7，避免旧 Electron 版打不开。
- **序列化**：`serde` + `serde_json`，`#[serde(rename_all="camelCase")]` 对应 TS 的 camelCase；枚举用 `kebab-case` 对应 `icons-fall`、`first-frame` 等字面量。持久化结构体统一 `#[serde(deny_unknown_fields)]` 对应 zod `.strict()`，但要配「遗留字段清理器」（见 §5 R2）。
- **整数/浮点**：zod `.int()` → `i64`；范围校验保留；JS `Number.isSafeInteger` 的约束（`contracts/index.ts:56,66`）在 Rust 里用 `checked_add` + `i64` 显式检查，不能依赖 `i32`。
- **UUID**：以 `String` 存储并用 `uuid` 校验，输出保持原字符串（大小写/变体不重排），避免与 TS 的 `z.string().uuid()` 产生格式差异。
- **时间**：保持 ISO-8601 UTC 毫秒字符串；用 `time`/`jiff` 生成 `YYYY-MM-DDTHH:MM:SS.sssZ`，与 `new Date().toISOString()` 对齐。
- **原子写**：所有 JSON 一律 `.partial` + rename（现有语义：`store.ts:164,226`、`model-router.ts:53`、`companion.ts:141`、`character-memory.ts:332`）。Rust 使用 `tempfile::NamedTempFile::persist` 或 `too-core` 的 fsutil（`native/too-core/src/fsutil.rs`）。
- **备份/恢复**：沿用 `VACUUM INTO`（`store.ts:38`）、`backup-r027/`（`characters.ts:150-162`）、`assistant-before-v2/v3.sqlite`（`agent/store.ts:21-22`）。Rust 侧在首次打开旧库前再写一份 `*-before-rust.sqlite`，失败可回退旧版。
- **DPAPI**：`models.json.secret` 与 `voice-keys.json` 是 `safeStorage.encryptString(...).toString('base64')`（`model-router.ts:46,53`、`index.ts:417`）。Rust 用 `windows` crate 调 `CryptUnprotectData`/`CryptProtectData`（`CRYPTPROTECT_UI_FORBIDDEN`），输入输出都按 base64。**这是 P2 的硬门槛**：若解密不兼容，必须给「重新填写 API Key」的明确迁移提示（现有文案 `model-router.ts:59`），不能静默清空。
- **SMB 策略**：检测 UNC/映射盘（现有检测在 `index.ts:84-96`，通过 `HKCU\Network\<drive>` 判断映射盘）后：
  - 程序文件可放 SMB，但数据目录建议默认改到本机 `%LOCALAPPDATA%\TooDesktop\data`（保留 `TOO_DATA_DIR` 覆盖）；这样 SQLite/WAL 不跨网络。
  - 若产品坚持数据也在 SMB：启动时对数据目录做「SQLite 锁 + WAL 可用性」探针，失败则回退 `journal_mode=DELETE` 并提示；下载 `.partial` 顺序写（too-core 已如此，`README.md:26`）。
  - 所有路径支持 网络共享路径 与 `\\?\` 长路径；文件名 UTF-8。

### 3.6 「向后兼容现有用户数据」验收线

1. 复制真实用户 `data`（脱敏）为语料；分别用 Electron 版与 Rust 版打开，**不得改写 schema 版本**，不得丢 meta 键；关闭后用 SQLite `PRAGMA integrity_check`。
2. 逐 JSON 做「读→写→再读」等价比对（规范化 key 排序后比较），未知字段策略显式记录。
3. 旧版必须仍能打开 Rust 写过的库（双向兼容），这是回滚能力的前提。
4. 不允许 TS 与 Rust 同时写同一库；切换通过独占锁 + 版本标记，迁移期 Rust 只读或写副本。

---

## 4. 分阶段路线

> 原则：每个阶段都能单独交付、单独验收；先做「设置 → 模型」；每个阶段结束都保留回退路径（旧 Electron 版仍可打开数据）。阶段内不删旧代码，只新增 Rust 路径 + 开关。

### P0 — Rust 骨架与契约基线（1 个迭代）

| 项 | 内容 |
|---|---|
| 服务/入口 | 新 cargo workspace：`too-contracts`（serde 类型 + 校验）、`too-store`（路径/只读 SQLite）、`too-app`（egui 壳，复用 `apps/desktop-egui`）、`too-supervisor`（进程监督） |
| 契约 | `packages/contracts/*` 全量类型；`docs/architecture.md` 数据所有权表（112-124） |
| 数据 | 只读：打开 `too-desktop.sqlite`、扫描 `models/`、读 `config/*.json`；不写 |
| 测试点 | `cargo test`；对真实 `data` 打印 `Snapshot` JSON 与 Electron 版 `snapshot` 对比（`apps/desktop/main/smoke.ts` 可作为调用范本）；单实例/日志/路径（UNC、长路径）测试 |
| 退出条件 | 从 SMB 路径启动；读旧库成功；基础包 < 50 MB；空闲内存实测 < 100 MB（记录基线，含字形/纹理常驻） |

### P1 — 设置 → 模型 跑真逻辑（首个垂直切片）

> **状态（logic-p1，2026-11-28）**：首个切片已接真机逻辑，✅ 为本轮完成项，⬜ 为 P1b 剩余。
> 实现与验收证据：`docs/pixel-ref/settings-models-logic-report.md`。

| 项 | 内容 | 状态 |
|---|---|---|
| 服务 | `HardwareService`（too-core `hardware`）；`ModelInventory`（`models/<kind>` 扫描 + `llm/selected.json`）；`DownloadPlan`（`recommendedDownloads`/`planDownloads`） | ✅（`logic/core.rs`、`logic/models.rs`） |
| 服务 | `ModelDownloader`（too-core download，断点/暂停/续传/校验）；`ModelPackImporter`（zip + too-core import）；`H3StatusReader`（只读 `data/generation`、`receipts`、`engines`、`packages`） | ⬜ P1b |
| 契约 | `config/local-models.json`（编译期 `include_str!` 内嵌，打包后不依赖仓库 `config/`）；`contracts/tuling.ts:204-211`、`docs/ui-spec.md:427-456`、`native/too-core/README.md:5-173` | ✅ 清单/硬件/错误码；其余随下载/导入/H3 在 P1b |
| 数据写入 | 仅 `data/models/**` 与 `llm/selected.json`；**零 SQLite 写入** | ✅ 本屏只读 + 必要时建 `models/` 目录；写 `selected.json` 在 P1b |
| UI | 在已复刻的 `settings_models.rs` 上做交互层：`重新检测`、`打开模型文件夹`、`开始下载` | ✅（三按钮真实命中；`重新检测` 重跑 too-core；`开始下载` 为进度占位） |
| UI | `暂停/重试`、完整进度条、手动折叠区、拖放导入、H3 卡片状态 | ⬜ P1b |
| UI | 模型条目清单的真实数据 | ✅ 数据（逐项 ready/missing）；⬜ 展开/滚动 UI（参考图折叠态，保持像素不变） |
| 测试点 | ① 显存分档推荐（4B/9B/35B、TTS vs voice、image ≥ 8 GB）；② 磁盘余量公式；⑤ `selected.json` 读取优先级；⑥ 文案逐字；⑦ pxdiff 不得回退 | ①②⑤⑥⑦ ✅ |
| 测试点 | ③ `.partial` 续传/校验失败清理（调用侧）；④ 导入分类；⑧ 差分：Rust 与 TS 输出 JSON 相等 | ⬜ P1b |
| 退出条件 | 参考机头部显示真实 `N / 7 已就绪` 与真实 GPU/内存 | ✅（本机 0 / 7、RTX 4070 Ti SUPER 15.7 GB 显存 / 59.8 GB 内存；与参考图逐字一致） |
| 退出条件 | 下载一个 ≥ 100 MB 的项能暂停/继续/校验通过；拖入 `.gguf` 后 `selected.json` 生效；H3 卡片反映真实安装状态；无数据库变更 | 无数据库变更 ✅；其余 ⬜ P1b |

**P1 遗留项（按优先级）**

1. **下载流**：`logic/core.rs` 目前只暴露 `hardware()`；`download`/`verify` 的进度回调接口与 `LocalModelDownloads` 状态机（暂停/续传/失败文案/完成导入）在 P1b 接入，`开始下载` 当前只算真实 `DownloadPlan` 并显示「准备中…」占位。
2. **导入流**：拖入 `.gguf`/压缩包 → `too-core import` → `llm/selected.json` 原子写；`selected_chat_model` 已按 Electron 规则读取（`selected.json` 优先、否则最大 GGUF），但本屏不写。
3. **H3**：`H3StatusReader` 与折叠卡展开内容；当前 H3 卡保持参考图的折叠静态外观。
4. **模型清单 UI**：逐项图标/徽标/文件/大小/许可/链接与折叠展开、滚动；数据层已提供 `ModelStatus{kind,title,ready,missing}`。
5. **运行时门控**：当前就绪只看模型文件（GGUF 魔数/大小、TTS 双文件、生图三件套）；Electron 还会要求 llama-server / sd-cli / 语音引擎存在，且 vad/wake 可能来自应用自带 bundled-models。P1b 把运行时与 bundled 目录纳入。
6. **按钮反馈**：打开失败/重检测失败只写 stderr；下载摘要行（`共 20.1 GB · 约 34 分钟`）仍是参考快照，P1b 用真实 plan 文案替换。
7. **差分 oracle**：同一硬件/目录快照对 TS `model-status` 与 Rust `Inventory` 做 JSON 比对。

### P2 — 核心 Store 与桌面状态（读 + 受控写）

| 项 | 内容 |
|---|---|
| 服务 | `Store`（rusqlite 全表）、`Application` 命令子集（`snapshot`、`desktop.settings`、`desktop.playlist.*`、`desktop.autoplay`、`desktop.outfit.*`、`assets.usage`、`draft.save/delete`、`event.publish`）、`DesktopPlayback` 状态机（不含媒体） |
| 契约 | `contracts/index.ts:94-120,230-301`；`contracts/desktop-modes-v1.md` |
| 数据 | `too-desktop.sqlite` schema 7 读写；先写副本验证，再切主库（开关） |
| 测试点 | 真实库副本 round-trip；事务回滚；`schema` 门（拒绝 <1 或 >7）；meta 键全保留；发布版本号；`saveDesktopState` 的 playlist 约束（`store.ts:67`）；旧版可读 Rust 写出的库 |
| 退出条件 | 设置/播放列表/装扮归属可持久化；旧 Electron 版能打开且看到同样数据；无 schema 变更 |

**P2 完成状态**（2026-11-28，logic-p2；证据与命令见 `docs/p2-store-report.md`）

| 项 | 状态 |
|---|---|
| `logic/store.rs` + `logic/store/contracts.rs` | ✅ rusqlite `bundled`；6 表同 DDL；`schema` 门 1–7（`database_version` 文案逐字）；`VACUUM INTO` 备份；meta 键全保留；settings / `desktop-playback:v1` 受控写；素材文件预检；`assets.usage`；草稿/发布（`MAX(revision)+1`、不可变、`BEGIN IMMEDIATE`） |
| `logic/desktop.rs` | ✅ `DesktopPlayback` 状态机 `Idle→Preparing→Running→Restoring`（失败 `Failed`，无媒体）；`snapshot` / `desktop.play|stop|next|settings|playlist.*|autoplay|outfit.*` / `assets.usage` / `draft.save|delete` / `event.publish` 命令子集；启动不恢复自动播放/互动演出 |
| 数据开关 | ✅ `StoreOptions{Primary,Copy}` + `TOO_STORE_WRITE=copy` 写 `too-desktop.p2-copy.sqlite`（首次从主库快照）；默认 `primary`；真实用户库在测试中只读复制，未修改 |
| 测试点 | ✅ 真实库副本 round-trip（全表读 → 写 → 重读）；✅ 事务回滚（注入故障）；✅ schema 门 0/8/垃圾值；✅ meta 键全保留；✅ 发布版本号；✅ playlist 约束（两种 TS 文案）；✅ 旧 TS 契约（zod）+ `node:sqlite` 读取 Rust 写出的库 |
| 像素 | ✅ 「设置 → 运行方式」接真实设置（`local`+`confirm`+0/6 = 参考机）后与改动前离屏基线逐像素 0；`--skia-card` 912 不退化 |
| 退出条件 | ✅ 设置/播放列表/装扮归属可持久化；✅ 旧 Electron 侧 schema/zod/关键表键一致；✅ `meta.schema` 保持 7，无 DDL 变更 |

**P2 遗留项（按优先级）**

1. **完整 zod 校验**：`draftSchema` / `eventSpecSchema` 的动作几何（fall/force-field/window/mouse）、`windowTimelineIssues`、`mouseSequenceIssues` 属 P5；P2 只做顶层字段白名单、时间线、动作/片段 ID 与素材引用校验，`event.publish` 不接受缺字段/未知顶层字段，但不会校验动作子结构。
2. **角色目录**：`desktopState` 默认状态里的内置演出素材、`outfitForItem` 的默认归属、装扮 id 存在性校验都需要 `character-catalog`（P4/P6）。P2 的 `outfit.apply` 只解析显式 `outfitAssignments`；内置装扮无显式归属时按 `empty_outfit` 拒绝（不破坏当前列表）。
3. **显示器服务**：`desktop.play`/`desktop.settings` 的 `wallpaperDisplayId`、分屏补全与断开校验依赖真实显示器枚举（P4）；P2 只保存渲染进程给出的值。
4. **媒体宿主**：`desktop.play/stop` 只提交状态，不调用 Lively/EventCoordinator；真实桌面切换与 34 s 恢复守护在 P4。
5. **写主库切换**：默认已写主库；迁移期验证用 `TOO_STORE_WRITE=copy`。P4 接入桌面播放后需补「独占锁 + 迁移标记」避免 TS/Rust 双写（计划 §3.6 第 4 条）。
6. **DSH/AV 环境**：本机测试进程不能写 `%TEMP%`，`cargo test` 前需把 `TMP`/`TEMP` 指到工作区（bundled SQLite 的 `cl.exe` 否则报 D8050）；`core.rs` 的原临时目录用例已改为纯路径检查（不再建目录）。

### P3 — 素材层与媒体面决策

| 项 | 内容 |
|---|---|
| 服务 | `AssetService`（导入/探测/缩略图/删除/使用情况）、`too-asset` 等价的本机字节/range 服务、`MediaEditService`（帧/裁剪/裁剪视频）、媒体面 A/B 决策 spike |
| 契约 | `contracts/index.ts:90,228,248-253`、`contracts/event-package-v1.md` |
| 数据 | `assets/` 文件与 `assets` 表；不改 schema |
| 测试点 | 探测结果与现有 `probe` 对比（尺寸/时长/缩略图）；HTTP Range（`index.ts:293-311`）；删除被占用素材的拒绝文案（`store.ts:93-115`）；SMB 大文件复制/改名；媒体面决策记录（内存/体积/兼容） |
| 退出条件 | 图片可导入/缩略/删除；视频探测与播放方案确定并验证；原 Electron 版的已有素材仍可读 |

**P3 完成状态**（2026-11-28，logic-p3；证据与命令见 `docs/p3-assets-report.md`）

| 项 | 状态 |
|---|---|
| `logic/assets.rs` + `logic/assets/probe.rs` | ✅ `AssetService`：复制 → `.partial` 改名 → 探测 → `UUID 标识.thumb.png` → 落 `assets` 表；图片用 `image` crate（PNG/JPG/WebP，640 宽缩略图），视频复用 `logic::media`（ffprobe + 首帧）；失败清理半成品 |
| `logic/assets/range.rs` | ✅ `too-asset` 等价：URL 解析（`too-asset://media/UUID 标识[/thumb]`）、`Content-Type` 表、`Accept-Ranges`/CORS/缓存头、`Range` 200/206/416 语义、`range(start,end) → bytes`、404 空响应 |
| 删除/使用情况 | ✅ 内置素材拒绝（`内置内容不能删除`）、演出/桌面播放占用拒绝（`store.ts:95-99` 文案逐字）、清理两套桌面列表/当前项/旧 settings/角色素材/内容归属 → 删行 → 删文件与缩略图；`assets.usage` 走同一 `AssetUsage` |
| 命令接线 | ✅ `Application` 新增 `assets.import`（`purpose`/`paths` 严格解析 + zod 约束）与 `assets.delete`；`assets.usage` 改由 `AssetService` 提供；导入返回与 TS 同字段的素材对象数组 |
| 测试点 | ✅ 图片导入/缩略/删除/占用拒绝/内置拒绝/半成品清理/命名冲突（默认测试，24 个）；✅ 真实库副本旧素材可读；✅ 视频探测/首帧缩略/`Range`（`#[ignore]`，ffmpeg 合成视频）；✅ SMB 36 MB 复制/改名（`#[ignore]`，`共享路径下的临时目录\` 独立临时目录） |
| 数据/兼容 | ✅ 未改 schema/DDL；`meta.schema` 保持 7；文件名与缩略图命名仍为 Electron 的 `UUID 标识<ext>` / `UUID 标识.thumb.png`；`cargo test` 228 lib + 2 bin 通过、0 失败；`cargo fmt --check` 0 diff |
| 像素 | ✅ `--skia-card` 912（与基线一致）；10 屏离屏回归全部与 P2 数字逐项相同（chat 5529、wardrobe 4055、show-editor 12773、creation-canvas 9485、settings-models 4711、settings-runtime 3943、wizard 2603、floating-ball 2095、rps 4508、music-mode 4270），全部 PASS |
| 退出条件 | ✅ 图片可导入/缩略/删除；✅ 视频探测/缩略 + ffmpeg 播放方案（既有 media 测试 10/10）验证；✅ 旧素材行/缩略图/字节服务可读 |

**P3 遗留项（按优先级）**

1. **`MediaEditService` / `assets.derive`**：帧提取、裁剪、裁剪视频与 `mediaEditSchema`（`contracts/index.ts:228`）未实现；ffmpeg 已具备能力，建议 P3b/P5 接。
2. **音频与更多图片格式导入**：Electron 导入 WAV/MP3/FLAC/M4A/AAC/OGG（波形缩略图）与 GIF/BMP/AVIF/ICO/TIFF/HEIC（转 PNG）；P3 只导入 PNG/JPG/WebP/MP4/WebM/MOV，旧音频素材行仍可读/删。
3. **`assets.import` 无 `paths` 时的文件选择器**：逻辑层明确拒绝（`invalid_request`），窗口层在 P4 接。
4. **删除的角色占用检查**：TS `Application` 先查 `characters.usedBy`（角色域 P6）；P3 只查演出/草稿/桌面播放/内置。
5. **缩略图像素差异**：图片固定 640 宽（同 `nativeImage.resize({width:640})`）；视频沿用媒体层「只缩不放」，小于 640 的视频缩略图保持原尺寸（Electron canvas 会放大）。只影响缩略图像素。
6. **大文件字节服务内存**：`serve`/`read_all` 按请求区间进内存，播放/大视频请用 `TooAssetServer::open` + seek/read（或已有 `VideoPlayer`）。

### P4 — 桌面播放、壁纸与演出链路

| 项 | 内容 |
|---|---|
| 服务 | `DesktopPlayback` 完整、`LivelyBackend`、`EventCoordinator` + `NativeClient`、媒体宿主（若选 A）、`MusicMode`/`RpsGame`（依赖 overlay 的部分） |
| 契约 | `contracts/desktop-modes-v1.md`、`timeline-v2.md`、`event-window-v1.md`、`event-mouse-v1.md`、`music-mode-v1.md`、`rps-game-v1.md` |
| 数据 | `desktop-playback:v1`；事件发布/触发只读 `revisions` |
| 测试点 | 准备→运行→恢复状态机；取消/超时/崩溃恢复；原生 34 s 守护与 30 s 上限（`architecture.md:135`）；多屏/物理坐标；演出期间输入接管；音乐/猜拳互斥（`application.ts:154-169`） |
| 退出条件 | 单屏/多屏壁纸、一次完整演出、取消恢复与 Electron 版行为一致；崩溃后桌面恢复 |

> **状态（logic-p4a，2026-11-28）**：P4a（原生运行器客户端、桌面播放状态机、Lively 壁纸后端、
> `desktop.play/stop/next` 命令接线）✅；P4b（演出覆盖层/`EventCoordinator`/视频面）已由并行
> 子任务收口（下）。详见 `docs/p4a-native-playback-report.md`。

| P4a 交付 | 状态 |
|---|---|
| `logic/native.rs`：`TOO_DESKTOP_RUNTIME` → 打包 → 开发 triple 定位；`CREATE_NO_WINDOW`；stdin/stdout JSON-lines；5 s ready；请求超时 15/130/4 s；`backend_unavailable` 与中文文案逐字；关闭/崩溃事件；`Drop` 2.5 s 级联终止 | ✅（13 用例，含 1 个 `#[ignore]` 真机启动/`probe`/退出，已手工跑通） |
| `logic/playback.rs`：`Idle→Preparing→Running→Restoring`；壁纸/演出计划；playlist 播放/切段；30 s 上限 + 34 s 守护；取消/恢复；原生崩溃 guardian 恢复；Lively 看门狗 | ✅（16 用例；媒体宿主端口可注入假 Native/Lively/时钟/视频面） |
| `logic/lively.rs`：CLI 参数数组（setwp/closewp/app/screenshot/setprop）；旧布局清空 + 截图确认；播放列表快照；看门狗；`--shutdown` 退出恢复；后台偏好+备份；缺 Lively 优雅降级 | ✅（11 用例；真实 Lively 留 P4c，本机 `.runtime/lively` 为空） |
| 命令接线：`desktop.play/stop/next/autoplay` 走 `PlaybackController`（P2 校验/落盘 → 媒体宿主 → 失败回滚）；`Application::open_media` | ✅（+1 命令接线用例；`Application::open` 默认仍 `StateOnlyHost`，P2 行为不变） |
| 「设置 → 运行方式」壁纸相关显示 | ✅ 无需改：该屏动态字段仅运行方式/权限/六项模型，无壁纸/引擎状态；未改绘制，像素不变 |
| 测试/像素 | ✅ 默认测试不 spawn；P4a 40 用例全绿；`--skia-card` 912；10 屏离屏数字与 P2/P3 逐项相同（0.52% 基线内 PASS） |
| 遗留 | ⬜ P4b 视频面/`DisplayProvider` 真实多屏接线/P4c 便携 Lively 与 .NET 检查/`desktop.settings`、`outfit.apply` 媒体重应用（窗口层）；真实 Lively 验收 |

> **状态（logic-p4b，2026-11-28）**：P4b（`EventCoordinator` 时间线/动作执行、透明 alpha 视频覆盖层、
> 音乐/猜拳接线点、`--overlay-demo`/`--events-demo`）✅。详见 `docs/p4b-events-overlay-report.md`。

| P4b 交付 | 状态 |
|---|---|
| `logic/events.rs`：`EventSpec`/`Action` 解析、`timeline-v2` 约束、`TimelineRunner`、`ActionCommand`、`Coordinator::{publish,trigger_revision,trigger_spec,tick,stop}`、`OverlayFactory`/`Overlay`/`DesktopHost`、音乐/猜拳转发、Store `revisions` 只读 | ✅（13 用例） |
| `overlay.rs`：winit 第二窗口（无边框/不激活/不占任务栏/置顶）、`WS_EX_LAYERED` + `UpdateLayeredWindow` 逐像素 alpha、Skia raster 视频帧、点击穿透、多屏物理坐标/窗口矩形/contain-cover、截图/alpha 统计 | ✅（14 默认 + 1 `#[ignore]` 真实透明窗口实测） |
| 演示：`--overlay-demo <视频>`（`--overlay-screen/rect/width/margin/anchor/click-through/fit/exit-secs/shot/baseline-shot`）、`--events-demo`（`--events-demo-data-dir/event-revision/exit-secs/shot/control-desktop`） | ✅（实拍证据见 `media-evidence/`） |
| 测试/像素 | ✅ 默认测试不 spawn；P4b 28 用例（含 1 ignored）；`--skia-card` 912；10 屏离屏与既有基线一致 |
| 遗留 | ⬜ 原生桌面代理（图标动画/窗口编排/鼠标 SendInput）、WorkerW 宿主、DirectComposition/GPU 零拷贝、音频、片段空档/黑场、RPS 操作面板与显示器变化监听 |

### P5 — 演出编辑器、作品包与 AI 创作

| 项 | 内容 |
|---|---|
| 服务 | ZIP 作品包（导入/导出/内置升级）、草稿/发布/编辑纯事务、`animation`/`rigid-scene` 物理、`GenerationService` + H3 安装/包/任务 + ComfyUI 客户端 |
| 契约 | `event-package-v1.md`、`icon-physics-v2.md`、`timeline-v2.md`、`event-video-v1.md`、`generation-pack-v1.md` |
| 数据 | `drafts`/`revisions`/`generation_projects`/`generation_jobs`；许可/安装回执 |
| 测试点 | ZIP 路径穿越/限额（对齐 `archive.ts` 与 too-core 的 `unsafe_path`）；草稿/发布不可变性；Matter.js 场景黄金帧（同一输入逐帧对比）；H3 安装续传/许可门（`architecture.md:182`）；中断任务标记（`store.ts:446-450`） |
| 退出条件 | 编辑器可完成“插入视频→加动作→保存→发布→演出”；AI 创作项目可保存/提交/取消；物理外观与参考一致（像素/位置阈值内） |

> **状态（logic-p5a，2026-11-28）**：P5a（作品包 ZIP 导入/导出、时间线/动作编辑纯逻辑、
> `event.package.*` 命令接线）✅。详见 `docs/p5a-archive-editing-report.md`。
> P5 其余部分（`animation`/`rigid-scene` 物理、AI 创作）由 P5b/P5c 记录。

| P5a 交付 | 状态 |
|---|---|
| `logic/archive.rs`：ZIP v1/v2 打包/解包、清单/版本、中央目录重复检测、路径安全、65 条目/16 MiB/8 GiB 限额、SHA-256、ZIP64、临时目录、ID 重建、原子事务、探测端口 | ✅（6 单测 + 8 集成用例） |
| `logic/editing.rs` + 8 子模块：坐标/区域/鼠标/动作/轨道/窗口预览/视频片段/契约校验 + 编辑器纯事务（增删改、复制、新增、运动预设） | ✅（34 单测；与 TS 逐函数黄金 56 组 286 条） |
| 双向互读：真实 TS `EventPackageService` 导出 v1/v2 fixture → Rust 导入；Rust 导出包 → Node 用 TS `EventPackageService` 导入校验 | ✅（TS 读 Rust：v1 12 项、v2 21 项断言全过） |
| 命令：`event.package.export/import/cancel`（strict，不接受渲染进程路径）+ `PackagePort`（对话框/探测） | ✅（2 个命令接线用例） |
| 测试/格式 | ✅ 默认测试不 spawn；P5a 新增 45 用例；`cargo fmt --check` 0 diff；全树 `cargo test` 全绿 |
| 像素 | ✅ `--skia-card` 912；10 屏离屏与既有基线逐项相同（见报告 §7.3） |
| 遗留 | ⬜ 内置包导入/升级（首启目录）、音频素材探测、进度/取消回传 UI、GUI 文件对话框、`actionCandidates`（依赖 P5b 物理） |

> **状态（logic-p5b，2026-11-28）**：P5b（AI 创作逻辑层：工程模型 + 节点图编译 + 生成后端接口 +
> Store 持久化 + 命令接线）✅（**P5b 范围** 73 个默认单测 + 3 个命令接线集成用例全绿；
> 1 个真实 ComfyUI 环回用例按环境记录跳过；全树最终验证由 lead 在并发代理收口后统一执行）。
> 详见 `docs/p5b-generation-report.md`。

| P5b 交付 | 状态 |
|---|---|
| `logic/generation.rs` + 子模块：项目/节点/边/端口/参数（serde 内部 tag 对齐 contracts）、工程校验 | ✅（10 用例） |
| 图算法：稳定拓扑/循环/上游收集/连接规划/能力切换/复制分支 + `GenerationPlan` 整图编译 | ✅（12 用例） |
| 编排：队列/状态机/进度/注意事件/取消/关闭 + `ScheduledGenerationBackend` 推理资源租约 | ✅（15 用例） |
| ComfyUI 后端：`std::net::TcpStream` 环回 HTTP（system_stats/prompt/history/queue/interrupt）、工作流编译、结果导入 | ✅（11 用例：10 默认 + 1 `#[ignore]` 真实环回） |
| H3 运行时/权重仓库：内嵌 `config/h3-*.json`、真实回执/许可/状态检查、安装计划 + too-core CLI 桥 | ✅（10 用例） |
| Store：`generation_projects` / `generation_jobs` 读写（schema 7 不变）+ 中断任务恢复 | ✅（4 用例） |
| 命令：`generation.project.save/delete/list`、`generation.generate`（别名 `generation.start`）、`generation.cancel` | ✅（3 集成用例） |
| 未做 | 真实 ComfyUI 进程启动/监督、H3 权重下载执行、视频合成、WebSocket 采样进度、`Snapshot` 扩展与画布 UI 接线 |

### P6 — 角色、记忆与聊天域（Pi 仍留 Node）

> **状态（logic-p6，2026-11-28）**：P6 的**数据与状态层**（角色库/记忆/聊天持久化/命令接线）
> ✅；对话回合、AI 写人设/生图/视频工程仍在 Node 侧车（P7）。详见
> `docs/p6-characters-chat-report.md`。

| P6 交付 | 状态 |
|---|---|
| `logic/characters.rs`：`characters.v2.json` 严格 schema/默认值/上限、CRUD、每角色设置、聊天形象、默认装扮、素材/声音校验、v1→v2 迁移 + `backup-r027`、坏文件改名 | ✅（6 单测 + 3 集成用例） |
| `logic/characters/package.rs`：`.toochar` ZIP 导入/导出（v1/v2 清单、deflate/stored 同 yazl、4 GiB/条目、500 条目、50 装扮、400 媒体、流式写盘、id 重映射、同名「（导入）」） | ✅（导出/导入往返 + TS 真实导出包导入） |
| 头像/立绘关联 `assets` 表；`assets.delete` 角色占用拒绝（文案同 `application.ts:204`） | ✅（种类/时长校验 + `asset_in_use`） |
| `logic/memory.rs`：`memory/<character>.json` v1/v2 迁移、300 条裁剪、notes 7 天/20 条、pending、日记标记、开关/来源过滤、向量缓存；提示词/解析/召回与 TS 逐字/逐值一致 | ✅（16 单测 + 4 集成；黄金 fixture 由 TS 生成） |
| `logic/chat.rs`：`session*.json` 指针、Pi 正文只读解析（时间戳/表情标记剥离）、显示层消息追加、合并去重、分页、最近会话、清空/删除 | ✅（6 单测 + 3 集成；Pi 正文不双写） |
| 命令：`character.*`、`chat.session.*`、`memory.*` 进入 `Application`；LLM/生图四个命令返回明确 `unavailable` | ✅（strict 参数 + 全链路命令用例） |
| 互读证据：zod 校验 16 例、真实库只读副本、TS 写出的 `characters.v2.json`/记忆文件逐字节回写、TS `.toochar` 导入、Pi 正文/剥离规则 fixture | ✅（`tools/p6-fixtures.mjs` 直接 import 真 TS 模块；测试不 spawn） |
| 测试/格式 | ✅ 默认测试不 spawn；P6 新增 38 用例；`cargo fmt --check` 0 diff；全树 `cargo test` 全绿 |
| 像素 | ✅ `--skia-card` 912；10 屏离屏与既有基线逐项相同（见报告 §6.3） |
| 未做 | Node 侧车的 `character.draft/appearance/image/generation`、`tuling/settings.json` 迁移与 DPAPI、`character-prompt`/`tuling-persona` 生成侧、完整角色目录/衣橱、TulingChat 回合编排、Pi 元数据会话列表、非 WAV 音频探测、`Snapshot`/UI 接线 |

| 项 | 内容 |
|---|---|
| 服务 | `CharacterLibrary`（含 `.toochar` ZIP）、`CharacterMemory`、`CharacterPrefs/Prompt`、角色目录、图零零 settings；聊天回合由 Node 侧车（Pi + 语音）执行，Rust 做状态/持久化/UI |
| 契约 | `contracts/characters.ts`、`contracts/tuling.ts`、`assistant-pi-v1.md`、`assistant-task-v2.md` |
| 数据 | `characters.v2.json`、`tuling/settings.json`、`memory/*.json`、`voice-keys.json`（DPAPI） |
| 测试点 | 角色导入/导出/删除的素材引用；记忆提示词与 `character-memory.ts` 输出逐字一致；设置迁移（`reminders`/`devKeywords` 清理、`setupDone` 默认）；每个角色独立会话文件（`tuling-chat.ts:90`）；DPAPI 往返 |
| 退出条件 | 角色页/衣橱数据可读写；聊天仍由 Pi 侧车回答；记忆/设置行为不回归 |

### P7 — 助手/悬浮球、本机 API、诊断与打包收口

| 项 | 内容 |
|---|---|
| 服务 | `SidecarClient`（JSON-lines）替换 `AgentClient`；`WorkspaceService/AssistantFiles` 留 Node；本机 HTTP API；诊断/脱敏；更新器（若需要） |
| 契约 | `assistant-*` 全部、`docs/local-api.md`、`docs/diagnostics.md`、`assistant-workspaces-v1.md` |
| 打包 | 基础包 < 50 MB（不含 Node/模型/引擎）；Pi 作为按需下载组件（Node 24.19 + agent 依赖树）；可选组件清单与下载校验 |
| 测试点 | 侧车握手/版本不匹配/崩溃重启/超时（20 s）/24 MB 限制/取消；本机 API token、去重、GUI-only；诊断脱敏（`diagnostics.ts:51-60`）；SMB 部署；体积/内存验收 |
| 退出条件 | 悬浮球与聊天可用；助手任务不因 Rust 重启丢状态；基础包与可选组件都通过 SHA 校验；回滚旧版可用 |

> **状态（logic-p7，2026-11-28）**：P7 的**传输/状态层**（真实 Node IPC 侧车客户端、本机 HTTP API、
> 诊断脱敏/轮转/报告、`assistant.*`/`api.*`/`diagnostics.*` 接线）✅；AgentService 的任务账本/模型桥/
> 工具回执与 WorkspaceService 仍在 Node。详见 `docs/p7-sidecar-api-report.md`。

| P7 交付 | 状态 |
|---|---|
| `logic/sidecar.rs`：`TOO_AGENT_NODE`/`TOO_AGENT_HOST` → 打包 → 开发路径；Windows 双工命名管道 + `NODE_CHANNEL_FD=1` + libuv IPC 16 字节帧；`CREATE_NO_WINDOW` + Job Object 级联；20 s 握手与 node/pi 版本校验；uuid 请求/超时/取消；事件队列；stderr 诊断；`Drop` 终止 | ✅（18 单测 + 2 个 `#[ignore]` 真实链路，真实 IPC 关闭实测 ~20 ms） |
| `logic/api.rs`：`127.0.0.1:0` 随机端口、`{endpoint,token,protocol:1}` + DACL 仅当前用户、Bearer 常量时间、拒 `Origin`、64 KiB、10 s 读超时、5 分钟 requestId 去重/10000 上限、GUI-only、200/400/401/403/404/408/409/429/503 JSON 错误体；命令经 `Application::api_pump` 单写者分派 | ✅（11 单测 + 2 集成） |
| `logic/diagnostics.rs`：逐行 JSON（at/level/scope/message/details）、2 MiB 轮转一代、路径/`USERPROFILE`/Bearer/token/64 hex 脱敏、`diagnostic-latest.txt` 报告（Lively/ComfyUI 尾部） | ✅（9 单测） |
| 命令：`assistant.status/start/request/cancel/close/events`、`api.start/status`、`diagnostics.log/report`；命令失败/API 启动/侧车生命周期写诊断 | ✅（2 集成用例） |
| 测试/格式 | ✅ 默认测试不 spawn；P7 新增 40 个默认用例（38 lib + 2 集成），2 个真实链路 `#[ignore]`；`cargo fmt --check` 0 diff；全树 `cargo test` 全绿 |
| 像素 | ✅ `--skia-card` 912；10 屏离屏与既有基线逐项相同（见报告 §7.3） |
| 遗留 | ⬜ AgentService（任务账本/队列/模型桥/文件服务）、`character.draft/appearance/image/generation` 接线、API 的 `wallpaper.*`/`event.trigger/cancel` 命令子集、分块请求体、报告缺失的快照汇总字段、Pi 按需下载组件与打包体积门禁 |

---

## 5. 风险清单

| # | 风险 | 证据 | 影响 | 缓解/验证 |
|---|---|---|---|---|
| R1 | **zod 语义无法直接映射 serde**：`.strict()`、`.default()`、`.refine()/.superRefine()`、错误文案、数字范围/安全整数 | `contracts/index.ts:9,23,48-70,94-116,163-168`；`store.ts:399-407` | 同一份数据一侧接受一侧拒绝，或静默丢字段 | 两阶段：serde 解析 + 显式 `validate()`；为每个 `refine` 写 1:1 Rust 测试；在迁移期用 TS 做 oracle 做差分（随机 JSON 生成，比对 accept/reject 与规范化输出） |
| R2 | **未知/遗留字段处理不一致**：TS 读时用 `.strict()` 会拒绝未知字段，但代码又按键删除历史字段 | `store.ts:54`（删除 `idleAssetIds`）；`tuling-chat.ts:141`（删除 `reminders/devKeywords`）；`desktopStateSchema` 的默认值 | 旧用户数据打不开或字段丢失 | 建立「遗留字段白名单 + 清理函数」，读取时先清理再严格校验；对真实数据库全量做扫描（只读）；写入前再校验 |
| R3 | **双写/并发写同一 SQLite** | 迁移期 TS 与 Rust 都可打开 `too-desktop.sqlite`；Pi 的 `assistant.sqlite` 是独立库 | 数据损坏/互相覆盖 | 单写者原则：Rust 与 Node 各自独占自己的库；切换用独占锁 + 迁移标记；Pi 库只由 Pi 写（`agent/store.ts:13`） |
| R4 | **DPAPI 密钥不兼容** | Electron `safeStorage` 密文保存在 `models.json.secret` 和 `voice-keys.json`（`model-router.ts:46,53`、`tuling-chat.ts:204-215`、`index.ts:417`） | 在线模型/语音密钥失效 | P2 前做一次真实密文解密 spike（`CryptUnprotectData`，无额外 entropy）；失败则强制“重新填写密钥”迁移流程，绝不静默覆盖 |
| R5 | **安装体积**：Node 运行时 88.5 MB 已超 50 MB | 实测 `.runtime/node/node.exe` 88.5 MB；egui release 22.6 MB | 无法把 Pi 放进基础包 | Pi 作为可选组件按需下载（`config/agent-runtime.json` 已有 URL/SHA）；基础包只含 Rust + 资源；CI 加体积门禁 |
| R6 | **Chromium 媒体面缺失**：overlay 视频、探测、派生编辑、WebView2 页面 | `index.ts:224-280,578-586`；`coordinator.ts:12,38`；`media-edit.ts` | 演出/素材/加载页不可用；若保留 Electron 进程则内存 > 100 MB | P3 决策 spike（§2.5）；优先验证 WebView2 方案的内存与 SMB 可用性；在决策前不删除 overlay 代码 |
| R7 | **Matter.js 物理等价性**：120 Hz 确定性世界、休眠/碰撞/堆叠 | `rigid-scene.ts:2-29`；`architecture.md:37` | 演出视觉回归，用户可感知 | 保留固定步长/种子/发射器算法；用黄金帧（位置/透明度/时间）回归；必要时先用同一算法移植而非换物理引擎 |
| R8 | **跨进程时序**：启动顺序、20 s 宿主握手、4/15/130 s 原生命令超时、5 分钟 requestId 去重、关停顺序 | `client.ts:29-54`；`native.ts:96`；`api.ts:21,28`；`index.ts:282,640` | 启动卡死/任务丢失/重复执行 | Rust `ProcessSupervisor` 统一超时与 Job Object；侧车 ready 握手 + 版本校验；所有耗时有显式状态与错误文案；集成测试覆盖 crash/restart |
| R9 | **Windows 特有行为**：UNC/长路径、映射盘、文件锁、命名管道、注册表代理、SMB oplock | `index.ts:84-96`；`native.ts:39-58`；`store.ts:99`（播放中文件锁定） | SMB 部署失败/卡死/数据损坏 | 路径统一 `\\?\` 前缀；数据目录默认本地或做 WAL 探针；原生管道沿用 nonce+PID 认证（`native.ts:39-58`）；在 Win10 22H2 + 真实 SMB 上做验收矩阵 |
| R10 | **UI 快照风暴/大对象**：全量 Snapshot 每次变更推送；任务栏截图约 4 MB base64/张、图标最多 512 个 | `index.ts:202-205`；`contracts/index.ts:307`；`Snapshot`(216) | egui 掉帧/内存飙升 | 增量事件 + 脏标记；大二进制走纹理/共享内存，不进 JSON；UI 只读需要的子集 |
| R11 | **安全边界退化**：本机 API 令牌、路径校验、侧车环境、工具 shell 权限 | `api.ts:9-25`；`pi-runtime.ts:18`；`client.ts:26`；`architecture.md:51` | 本机任意命令/文件访问 | 保留令牌+Origin 拒绝+GUI-only 名单；路径 canonicalize + reparse point 检查（`files.ts:13-22`）；侧车 env 白名单；工具权限仍由 Rust 策略门控 |
| R12 | **测试基建断层**：现有 smoke/check 均绑 Electron 窗口（`apps/desktop/main/*-check.ts`） | `apps/desktop/main/smoke.ts`、`editor-check.ts` 等 | 迁移后无回归网 | P0 起建设 Rust 集成测试 + TS 差分 harness；保留 pxdiff 像素验收（`apps/desktop-egui/tools`） |

---

## 6. 验收与测试策略（横切）

1. **契约测试**：每个 `Command`/持久化结构体在 Rust 有 serde 往返 + 校验测试；命令文案逐字（中文）以内联快照/常量断言。
2. **差分 oracle**：迁移期保留一个只读的 Node 入口，导入现有 TS 模块（`node --experimental-transform-types` 或 vitest），对同一输入输出 canonical JSON；Rust 侧同输入比对。适用于 `Store`、`desktopState`、`eventSpec`、`model-download` 计划、`generation` 编译。
3. **黄金语料**：脱敏后的真实 `data`（DB 副本、`settings.json`、`characters.v2.json`、`memory/*.json`、`models.json` 密文用测试密钥替代）；每次迁移运行只读扫描，任何拒绝都记录为兼容缺陷。
4. **崩溃/时序测试**：侧车启动超时、kill 宿主、SMB 拔盘、两个实例、SQLite 锁冲突；与现有 34 s 守护/恢复语义对齐（`architecture.md:135,148`）。
5. **UI 验收**：沿用 `pxdiff`（`apps/desktop-egui/README.md`），每屏先静态一致，再加交互命中测试；状态变化用截图回归。
6. **体积/内存门禁**：CI 记录 release exe 与基础包大小；启动后 60 s 空闲 RSS（区分 UI 主进程与外部进程），目标 < 100 MB（不含用户模型/引擎）。
7. **SMB 矩阵**：本地盘 vs 映射盘 vs UNC；数据目录本地 vs SMB；下载/解压/导入/SQLite/SQLite WAL 各跑一遍。

---

## 7. 明确不做 / 待决

**本规划不做**：不改任何现有代码；不改数据库 schema；不做 Git 操作；不在 P1 迁移 SQLite/媒体/桌面演出；不把 Pi 改写为 Rust（Pi SDK 是 Node 库）。

**待产品/架构决策**：

1. 媒体面 A/B/C（§2.5）——决定 P3 之后的内存与体积上限。
2. Pi 助手是「按需下载的完整能力」还是「先不发布」——直接影响 50 MB 目标；当前主助手已暂停（`index.ts:398-412`），但图零零/悬浮球仍需要它。
3. 数据目录在 SMB 时是否允许自动改到本机（兼容性与可部署性的取舍）。
4. 是否保留 Electron 的桌面宿主（`apps/desktop/main/desktop-host.ts`）作为过渡期媒体进程；保留则需把它从「主进程」降级为「媒体宿主」。

---

## 附录 A：关键证据索引

- 装配与路径：`apps/desktop/main/index.ts:106-118`（数据根/资源根/临时目录）、`290`（Store）、`315-337`（运行时与 AI）、`398-412`（助手暂停）、`431-506`（角色/图零零/语音/Pi）、`530-591`（IPC/API）、`640`（启动）。
- 网络盘：`apps/desktop/main/index.ts:84-96`。
- 契约：`packages/contracts/index.ts:216,230-304,311-324`；`packages/contracts/tuling.ts:93-211`；`packages/contracts/models.ts:6-28`。
- Store：`packages/core/store.ts:27-40`（schema）、`93-148`（素材）、`392-450`（发布/生成）。
- 助手：`packages/agent/host.ts:5,14,47,60,85-229`；`packages/agent/client.ts:12-72`；`packages/agent/store.ts:9-38`；`packages/agent/files.ts:3,12`；`packages/agent/document-worker.ts:1-27`。
- 模型安装：`packages/ai/model-download.ts:19-128`；`packages/ai/installation.ts:15-55`；`packages/ai/core-bridge.ts:11-89`；`native/too-core/README.md:5-173`。
- 事件/媒体：`packages/events/coordinator.ts:12,34-135`；`apps/desktop/main/index.ts:224-280`；`packages/events/rigid-scene.ts:2-29`；`packages/events/archive.ts:43,71-214`。
- 本机 API：`packages/core/api.ts:8-31`；`docs/local-api.md:1-37`。
- UI 规格：`docs/ui-spec.md:427-456`；`apps/desktop-egui/src/settings_models.rs:1-15,106-126,656-995,1036-1146`。
- 体积实测：`apps/desktop-egui/target/release/too-desktop-egui.exe` 22.6 MB；`.runtime/node/node.exe` 88.5 MB；`out/` 15.3 MB（构建 JS，不代表发行包）。
- 既有 Rust：`native/too-core`（README:101 项测试）、`native/launcher`、`native/desktop-runtime`、`apps/desktop-egui`。




