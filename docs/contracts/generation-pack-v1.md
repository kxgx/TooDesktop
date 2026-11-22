# 本地生成包协议 v1

TooDesktop 的 AI 创作画布只保存稳定的业务节点：提示词、图片/视频/音频参考、H3 生成和结果。项目数据不保存 ComfyUI 节点编号、Python 路径或模型文件名。ComfyUI 的具体实现通过生成包替换。

## 创作工作区兼容扩展（2026-09-05）

- H3 节点可保存可选的 `prompt`（最多 12000 字符），用于选中节点旁的输入框；旧项目的独立提示词节点继续参与合并。
- 生成结果直接呈现在 H3 节点上，不再要求额外连接一个 output 才能执行。旧 output 节点及其 ID、关系保持有效。
- H3 / output 可作为下游 H3 的视频参考。提交时由主进程解析同项目、对应生成节点最新的成功产物，并将资产 ID 固定进本次请求；无成功产物则报错，不自动运行上游、不伪造视频、不修改历史结果。首尾帧模式仍拒绝视频/音频参考。
- 连接不允许循环、重复、连接到文字/素材节点，output 只允许一个 H3 来源。空画布允许保存；生成仍必须选择有效 H3 节点。
- 视口与节点位置持久化；撤销、选择和浮动面板属于 renderer 状态。自动保存串行执行，切换项目先刷写当前项目。

## 创作体验兼容扩展（0.8.0）

- SQLite schema 4 读取原有 1/2/3 的项目、资产和记录；只升级版本元信息，不改原文件。新版数据不交给旧程序写入。
- 节点可选 `name` 与 `resultJobId`；后者只决定该节点预览哪个成功结果，不参与生成编译。复制变体清除结果选择，新提交跟随新的结果。
- 入边可选 `role`（reference / first-frame / last-frame），优先于旧图片节点的 role。没有新字段的旧项目保持原语义。首尾角色互换是一笔可撤销操作。
- GenerationJob 可选 `input` 保存提交时解析完成的业务参数、提示词与参考资产 ID，可选 `package` 保存生成包 ID / version。这里不保存路径、ComfyUI 内部节点和凭据；报告也不输出输入全文。旧任务没有快照时不允许假装恢复。
- 状态增加 `cancelling`。提交以 projectId + nodeId 去重；活动任务取消等待 backend.run 结束及清理，迟到进度和结果不能重新成功。保存产物前也检查取消信号；重启时 cancelling 和其他中断任务一样标为中断。
- 恢复输入以快照建立独立参考节点，替换目标的入边和草稿参数，不改共享来源节点、不重新执行推理。保留 64 节点 / 128 边上限；超限或合并描述超过单节点上限时给出错误，原草稿和选择不变。
- `assets.derive` 接收严格验证的资产 ID、操作、范围和时间，不接受路径。截帧 / 裁图保存 PNG，0.25–30 秒片段使用随应用 Chromium 重新编码 WebM。结果经真实解码、元数据验证后才入库，并记录来源资产、操作和范围；取消和退出等待清理，不覆盖原资产。

## 直接生成选项（0.9.0）

- 模型与能力分开：底部模型选择为 MiniMax H3（当前唯一接入的模型）；顶部独立选择首尾帧 / 全参考能力，对应 variant=fl2va / ref2va，并路由到 H3 对应权重。底部选择画面比例、512P / 768P / 1024P；4–15 秒使用步长为 1 秒的滑块。不得把同一个 H3 的两种能力列成两个模型，也不使用未接入的模型名称。
- 节点与输入快照增加可选 `resolution`（512p / 768p / 1024p）；新节点默认 768p。缺省值严格保留旧版面积限制及尺寸计算，并显示“自动”，不会重写旧项目。尺寸是实际采样画布的短边，长边按比例计算并对齐 32 像素，UI 显示精确尺寸。
- 分辨率参与保存、编译、任务输入冻结、变体复制与历史恢复；工作流的 WIDTH / HEIGHT 必须使用所选尺寸，不做生成后放大冒充采样分辨率。SQLite schema 5 防止旧版 strict schema 丢失新增字段，只升级元信息，不改写历史记录。

## 目录

### 受管引擎故障恢复（0.11.2）

`/interrupt` 的 HTTP 成功只表示接收了取消标志，不代表 CUDA 已停止。任务取消、执行失败、提交响应丢失时，适配器必须关闭自己持有的 ComfyUI 进程树并确认进程退出后，才释放任务与共享 GPU 租约；下一次生成重新启动引擎。不向来源不明的同端口服务发送 interrupt / kill。关闭操作串行复用，超时或失败保留进程所有权并报告清理失败，不显示取消成功。输入副本在引擎退出之后清理，冻结输入和原素材不变。

固定 `comfyui-0.34.0-win-cu130` 引擎通过公共 CLI 开关选用 native CUDA allocator，禁用 async offload、pinned memory 与 dynamic VRAM，并使用 disable-smart-memory 在阶段切换时卸载不用的模型，避免 VAE 与后续编码器无谓地同时占显存。仅修改本产品的启动策略，不修改上游 Python、模型文件、用户分辨率或参考帧数。故障处理记录 PID、启动兼容选项、节点类型和有限异常详情；启用 Python faulthandler，日志流绑定各自进程生命周期。

在当前 24 GB 基准机上，包含视频参考且请求时长至少 8 秒的 Ref2VA 使用 `--reserve-vram 10`，为展开后的多模态激活留空间，使引擎按需加载部分权重。此预留是引擎加载预算，不占用一块空白 GPU 内存，也不缩短视频、减少参考或改变精度。普通任务不附加这个预留；预算改变必须确认旧引擎退出并重新启动，不能沿用启动参数不匹配的常驻进程。其他硬件的吞吐量仍需实测。

任务轮询核对引擎队列和完成记录；缺少 WebSocket 时不按轮询次数虚增百分比。阶段变化不受重复进度的 300ms 节流影响。任务从队列消失且连续三次没有完成记录时明确失败并清理引擎。状态读取保留原来的单次请求超时，每轮对自有存活进程的临时网络/超时异常最多尝试三次，不重提生成请求；进程仍在但查询持续失败时只提示用户选择继续等待或取消，后续继续查询，不凭超时自动终止。显式执行错误、线程崩溃或进程退出仍作为真实失败处理。

### 无进展提醒（0.11.2）

GenerationService 拥有唯一 GenerationActivityWatch，前端不设独立停滞计时器。编码器/采样层真实推进记录属于 activity，不修改百分比；HTTP 响应、重复的步骤快照和重复日志都不算计算进展。收到逐层记录后，连续 3 分钟没有新进展提示；只有粗略阶段/步骤时用 10 分钟，阶段切换恢复保守阈值。阈值只触发“可能卡住”的询问，不是强制取消期限。

Snapshot.generationAttention 为瞬态提醒，包含任务、阶段、最近真实活动和提醒时间，以及无进展/状态查询不可用的原因，不写入用户输入。`generation.continue-waiting` 必须携带 jobId 和 detectedAt，只确认匹配的当前提醒；暂缓 10 分钟但不伪造最近活动时间。新进展或连接恢复会清除对应提醒，取消/结束清除计时器与提醒。旧提醒操作不得影响另一条任务。

应用内常驻提示提供继续等待、取消任务和共用诊断复制，不抢夺画布焦点，不改变布局。非前台窗口使用系统通知/任务栏提醒，系统通知不可用时保留应用内提醒。系统通知外观尚未在本轮触发真实验收。取消按钮仍走确认进程树退出的清理流程。

### 全参考视频适配（内置生成包 1.0.2）

内置 Ref2VA 模板在 API 包装对象中声明 `reference_video_adapter: "TooDesktopReferenceVideo"`，编译器将 GetVideoComponents 的画面、原帧率与音轨连接到该扩展，再连接原生 H3。扩展通过生成包的 `extraModelPaths: "node-paths.yaml"` 注册自己的 custom_nodes 路径；使用 ComfyUI 公共扩展机制，不补丁修改引擎源码。旧模板没有该声明时保持原图，不擅自注入未安装的节点。

按原帧率映射到 24 FPS，在输出时长限制内向下对齐到 17n+5 帧；音轨只保留对应秒数。原文件与冻结输入不变。此版本使用 GetVideoComponents 的平均帧率；已经验证恒定帧率素材，尚未实现可变帧率视频的逐帧时间戳重采样。

画布按既有节点顺序排列入边，图片和视频各自编号，与运行时分类型排列一致。编号属于当前任务输入，并非素材的固定用途；修改参考集合后需要核对描述中的编号。视频音轨还会占用 H3 的 Audio 编号，因此本轮不把独立音频在界面中伪标为同编号的原生 Audio。

免安装版使用应用根目录下的 `data/generation`，开发版使用 `.data/app/generation`：

```text
generation/
  active.json
  engines/<engine-id>/
    engine.json
    runtime-receipt.json
    standalone-env/python.exe
    ComfyUI/main.py
  packages/<package-id>/
    package.json
    workflows/fl2va.json
    workflows/ref2va.json
  models/
    diffusion_models/...
    text_encoders/...
    vae/...
    loras/...
  exchange/input/
  exchange/output/
  results/
  user/
  receipts/
  logs/comfyui.log
  logs/h3-runtime-install.log
```

引擎包固定 ComfyUI、Python、CUDA/PyTorch 和自定义节点版本；生成包固定 H3 工作流、所需权重清单和引擎兼容列表。大权重统一放在共享 `models`，FL2VA 与 Ref2VA 共用文本编码器和两个 VAE，不随生成包复制。模型更新只增加或替换权重文件，节点 ABI 变化时安装新的引擎包。`active.json` 原子切换当前组合，旧项目无需改写。

## 清单

`engine.json`：

```json
{
  "schemaVersion": 1,
  "id": "comfyui-0.34.0-win-cu130",
  "name": "ComfyUI H3 Windows CUDA 13",
  "version": "0.34.0",
  "kind": "comfyui",
  "python": "standalone-env/python.exe",
  "main": "ComfyUI/main.py"
}
```

`package.json`：

```json
{
  "schemaVersion": 1,
  "id": "minimax-h3-native",
  "name": "MiniMax H3 原生工作流",
  "version": "1.0.1",
  "model": "MiniMax-H3",
  "compatibleEngineIds": ["comfyui-0.34.0-win-cu130"],
  "workflows": {
    "fl2va": { "template": "workflows/fl2va.json" },
    "ref2va": { "template": "workflows/ref2va.json" }
  }
}
```

`active.json` 只选择已安装组合和环回端口：

```json
{
  "schemaVersion": 1,
  "engineId": "comfyui-0.34.0-win-cu130",
  "packageId": "minimax-h3-native",
  "port": 8189
}
```

清单路径必须为包内相对路径。TooDesktop 启动引擎时动态生成指向共享 `models` 的绝对路径配置，因此移动整个免安装目录后仍能工作。`config/h3-runtime.json` 锁定官方 Windows NVIDIA 环境、ComfyUI 核心、大小和校验分片；`config/h3-models.json` 锁定模型文件。安装器只在运行时与核心验证、Python 依赖更新、CUDA/H3 节点导入、对应模型逐文件校验全部通过后写入收据并启用组合。

## 工作流绑定

模型包提供 ComfyUI API 格式 JSON。TooDesktop 只替换以下完整字符串占位符，不依赖节点编号：

| 占位符 | 值 |
| --- | --- |
| `$TOO_PROMPT` | 合并后的本地提示词 |
| `$TOO_SEED` | 随机种子 |
| `$TOO_DURATION_SECONDS` / `$TOO_DURATION_FRAMES` | 4–15 秒 / 向上对齐且满足 H3 `frames % 17 = 5` 的帧数 |
| `$TOO_WIDTH` / `$TOO_HEIGHT` | 按所选分辨率与比例计算的 32 倍数尺寸；旧项目未选分辨率时保留 `768 × 1344` 面积限制 |
| `$TOO_FIRST_FRAME` / `$TOO_LAST_FRAME` | 首尾帧输入文件 |
| `$TOO_OUTPUT_PREFIX` | 当前任务独立的输出文件前缀 |

全参考素材不是把文件名数组直接塞给 ComfyUI。编译器为每张图片生成 `LoadImage`，为每段视频生成 `LoadVideo → GetVideoComponents`，把帧与同编号音轨分别连接到 H3 的自动增长端口，并为独立音频生成 `LoadAudio`。首尾帧没有素材时，相应加载节点和可选输入会被移除。工作流可以自由更换采样、解码和输出内部结构，只要保留语义占位符和唯一 H3 节点，并输出 MP4、WebM 或 MOV。输入复制到本次任务的隔离目录；成功输出重新导入统一素材库。画布从不接收任意工作流 JSON。

## 运行边界

内置 Ref2VA 生成包 1.0.7 增加 TooDesktop 的编码器与采样显存适配节点：编码器按已加载模型声明的 dtype 处理多模态 embeddings，并分批执行 MLP；采样器保存完整 K/V，分块重新计算 Q、注意力输出和投影，分批执行 MLP。同一层的所有分块共用一次量化权重加载，保留原生 SwiGLU 和 ConvRot 路径。固定 DiTBlock 的已消费归一化临时张量可复用为输出，残差流保持独立；此复用只在已验证的调用路径启用。通过 ModelPatcher 的克隆和对象补丁作用于当前工作流，卸载时恢复原函数；不修改上游安装文件，不删减参考、帧数或注意力连接。量化分块的浮点结果不承诺逐位一致，需通过真实权重数值对照及完整生成验证。当前采样适配只支持固定包的 INT8 模型。

- TooDesktop 使用固定参数在后台启动所选 ComfyUI，不打开其网页和终端窗口。
- 推理进程移除代理变量并设置 Hugging Face、Transformers 离线模式。外部进程占用端口时拒绝复用，不能用一个 `localhost` 地址冒充受管本地推理。
- 任务串行进入本地队列；取消调用 ComfyUI interrupt，并清理本次输入副本。崩溃前未完成的任务在下一次启动标为失败，不伪造完成结果。
- 引擎和模型由应用内安装面板负责，实时显示总大小、来源、进度与校验阶段，支持暂停和 `.partial` 断点续传。2.32 GB Windows CUDA 运行时优先使用 ComfyUI 官方亚洲镜像，Python 依赖优先使用阿里云；H3 大权重优先使用 ModelScope，只有国内源缺失时才回退官方源。
- 模型权重安装还要求本地的 H3 社区许可接受记录。记录固定当前 `license` 标识和接受时间；标识不匹配时视为未接受。界面能打开随包许可全文，未接受时安装与生成命令均拒绝继续。
- Windows 自带 `tar.exe` 不支持该官方 7z 的 LZMA 编码。TooDesktop 原生运行器使用 Apache-2.0 的 `sevenz-rust2` 解压已校验归档，不依赖机器安装 7-Zip，也不启动可见窗口。

0.9.1 起，图片素材节点不再写入 `role`；节点字段仅作为可选旧数据兼容入口。生成任务输入用途保存在引用边的 `role`。新连接按目标能力与空闲位置分配，不能继承素材旧用途；编译已有连接优先读边，其次兼容旧节点用途，缺省视为普通参考。恢复执行快照时，新建的独立素材不含用途，快照用途恢复到边。数据库仍为 schema 5，无需清空或迁移用户素材。
