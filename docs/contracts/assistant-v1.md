# 本地助手 v1

0.16.0 更新：图片与可配置本机 / 远程模型已改用 [模型接入契约](assistant-models-v1.md)。下文“所有推理必须本地”“不支持图片或其他端点”描述历史版本，不再限制助手的新接口；受管Qwen与H3仍本地。

2026-09-08：0.14.0 已增加通用任务基础，见 [任务契约 v2](assistant-task-v2.md)。下文是0.13.0的历史契约，工具数量、命令和schema以v2补充为准。

当前实现：0.13.0，Pi 0.85.1 / Node 24.19.0 / 共用 Qwen3.8-27B。GUI 在 v2 固定外壳上实现用户确认的 v3 工具卡片；实际代码不加载原型状态。提醒、演出授权、第三方扩展和独立桌宠尚未接入。

## 进程与接口

Electron Application → AgentService → 独立 Node Pi host。host 只使用公开 `createAgentSession`、`ModelRuntime.registerProvider`、`DefaultResourceLoader` 和 `SessionManager`；禁止内置 bash / read / write / edit、配置发现和自动加载扩展。模型请求及工具请求通过 Node 专属 IPC 返回父进程；不新增监听端口，不向 renderer 开放模型地址、路径、脚本或任意命令。

消息有 v=1、请求 ID、会话 / 任务 ID。父进程校验活跃任务、工具允许列表、Zod 参数与消息大小；事件带单调序号，文本以80毫秒间隔合并通知，避免每个 token 重建全应用快照。GUI 重载重新读取 overview 和会话投影。外部旧命令 API 暂不开放 assistant.*。

命令：assistant.list / create / open / rename / archive / submit / act / cancel。submit 使用调用方 requestId 去重；一时只运行一个有副作用的 Agent 任务。输入上限12000字符，最多20次模型请求 / 每次最多16个工具调用；达到限制明确失败，不能伪称任务完成。工具选择作用于下一条消息。

`assistant.act` 只接受同一会话内持久化卡片的 sourceStepId 与受控操作：应用该卡片包含的素材，或重新查询桌面。requestId 在持久账本中去重；相同编号对应不同来源 / 参数时拒绝。直接点击是本次操作的用户授权，不受下一轮模型工具选项影响，也不产生模型请求。应用前重新验证素材和屏幕，应用后核对素材、范围、适配和目标仍连接；任务活动时拒绝并发操作。

## 卡片结果 v1

`AssistantResult` 保留旧版 text / assetId / displayId，新增 version=1、capturedAt 和判别联合 payload：desktop / assets / wallpaper / generation。四类由主进程从真实业务对象生成，前端不从自然语言猜字段。step 保存 startedAt / finishedAt、inputSummary、origin 和 sourceStepId，按持久时间与消息时间投影到对话中。旧版无时间步骤归到原轮次后，旧文本折叠可读。

素材元信息、屏幕名称与壁纸参数是当时快照；缩略图仍为本地素材引用，不额外复制媒体。删除素材后保留名称与执行回执，显示失效占位并禁用应用。生成卡片只对查询返回的 jobId 投影当前 snapshot 中的真实状态；找不到对应任务时标明历史快照，不把采样阶段进度冒充整体百分比。取消仍通过原任务中心。

卡片产生的终态用户操作在下一轮请求前，通过 Pi 公开 `appendCustomMessageEntry` 导入唯一会话正文，标记为事实数据、默认不单独显示。stepId 在 Pi 条目中持久去重，重启不重复导入；本次检查最近200条用户操作，单条上下文摘要限制2400字符，完整回执仍留在 SQLite。上下文压缩也经过同一本地 provider，不建立第二份对话历史。

直接卡片操作复用退出清理。已开始的普通壁纸调用需要等待引擎返回，停止不能撤销已发生修改；此类任务最终记录实际成功或失败，不伪报撤销。中断仍标为待核对，不自动重放。

## 本地模型与资源

Pi 自定义 provider 转换文本、工具调用与工具结果，所有对话和压缩进入 LocalAIService.chat。主进程只使用受管、校验摘要且禁用云的 Ollama。每个请求通过 InferenceResources 排队；等待时显示 waiting-resource，可以取消。租约在完整响应 / 取消清理后释放，工具调用不持有该租约。当前不提供第三方模型端点、图片理解或云回退。

NDJSON 解析支持分块 UTF-8；断流、length 截断、无完成标记、非法结构均失败。模型输出不渲染 HTML、外部图片或主动链接。上下文过长时调用 Pi 的公开 compact，摘要也使用同一 provider；中文对话提前触发整理，仍无法容纳时提示新建会话，不默默丢弃原始记录。

## 工具与状态

- desktop_status：显示器、当前壁纸与设置。
- assets_search：按名称查询最近24个匹配图片 / 视频，返回元信息；不声称已理解画面。
- wallpaper_apply：验证素材与显示器，通过 Application 原有壁纸能力原子应用 scope / fit；display 只改目标屏幕的素材，保留其他屏幕分配。fit 仍是当前产品共用设置。
- generation_status：最近10个视频任务的真实状态；不启动或取消生成。

工具通过 Pi 的公开 executionMode 按顺序执行，同批查询能观察前一操作的结果。每个工具先记录 running，再执行，最后保存 completed / failed 回执。相同会话 / toolCallId 重复请求仅在参数完全相同且已有成功回执时返回旧结果；其他情况拒绝自动重试。重启把活动任务改为 interrupted，把无回执的 running 操作改为 unknown。普通壁纸操作沿用用户明确请求的授权，不增加重复确认。

取消进入 cancelling，停止模型请求并通知 Pi；等待已发出的工具操作结束后才变为 cancelled。已经完成的桌面修改保留并在界面说明，不声称取消会撤销所有操作。恢复会话不自动重放历史命令。

## 数据与诊断

开发态 `.data/app/assistant`，便携态 `data/assistant`。`assistant.sqlite` schema1只保存会话元信息、任务状态、工具参数和回执；Pi 的 `sessions/<sessionId>/*.jsonl` 是唯一持久化对话正文。流式文字投影只在内存中，进程突然中断可能丢失最后一段尚未完成的回复。会话显示最近200条索引，旧文件不删除，分页后续完善。

共享诊断包含 Node / Pi 版本、可用性、阶段、任务 ID、工具数量；不收集会话标题、消息、完整工具参数或用户引用。所有错误有复制诊断入口，保留原有全局日志目录入口。资源缺失不会显示假成功。

## 构建与后续

`agent:prepare` 安装 / 校验官方 Node；`build` 输出 host；`agent:stage` 从提交的 pnpm-lock 提取助手 importer，以 frozen-lockfile 生成独立普通目录，不能保留绝对开发联接；`agent:stage:check` 将整个载荷复制到项目外再启动验证。Pi 为开发依赖，不重复塞入 Electron 的生产依赖树；资源目录中的助手包持有自己的生产依赖。

验证命令：typecheck、test、build、assistant:check、editor:check、generation:check、agent:stage:check。`agent:model:check --live-desktop` 只在当前壁纸可安全原样重应用时验证真实 Qwen → Pi → 壁纸引擎，并断言用户设置未变。GUI / 取消 / 压缩夹具测试与真实推理记录必须分别说明。

后续按P2/P3/P4接入提醒、受控Skill / MCP、桌宠；正式演出需要独立作用范围和持久授权设计，不直接把原生动作暴露给模型。
