# Flash-Next 受管本地模型

2026-09-15 用户批准新增 Qwen3.8-Flash-Next，用国内镜像准备全部文件，并重启开发版供选择。保留 Qwen3.8-27B，不改其默认身份、128K / 32K 预算或 H3 准备链路。

## 路由与资源

- 助手菜单新增稳定身份 `managed-flash-next`，版本 1；模型名 `qwen3.8-flash-next:ud-q4-k-xl`。任务、队列、工具循环与 Pi 压缩沿用冻结的模型选择，不自动切回 27B 或远程接口。
- `LocalAIService` 持有 `FlashNextService`。Flash-Next 与 27B、H3、其他本机模型共享 `InferenceResources`；换所有者先等待原有受管引擎退出。原 27B 使用 Ollama，新模型使用支持 qwen4exp 的独立 llama.cpp，引擎不同时持有推理资源。
- `FlashNextRuntime` 只启动已验证本地路径的程序，绑定 127.0.0.1:11436，关闭 Web UI，启用 offline，使用每次进程所有者生成的临时 API 密钥。发现端口被占用就报错，不能接管其他服务。密钥不进入 Pi、renderer、诊断或持久配置。
- 请求复用既有 Chat Completions SSE 解析器，保留图片、工具调用 ID、工具结果与 usage；断流不能算完成，length 的工具调用不能执行。退出及取消等待自己持有的进程树结束。

## 配置与文件

- 所有模型预算和运行参数在 `config/models.json` 的 `flashNext` 中。初始 131072 上下文、32768 单次输出；不要在 provider 加 4096 限制，也不要在内存不足时静默降低预算。
- GGUF 用 Unsloth `UD-Q4_K_XL` 四个分片，约 111.3 GB；另含 F16 视觉投影、共享 Q8 MTP 文件及原模型许可。MTP 文件已纳入下载，但是否启用必须经当前引擎实际验证，不能把下载完成等同于启用加速。
- `config/flash-next-files.json` 锁定 ModelScope 提交、长度和 SHA-256。`config/flash-next-runtime.json` 锁定 llama.cpp b10964 / CUDA 13.3，国内加速镜像优先，摘要来自 GitHub 官方发布资产；所有下载均再次核验。
- 开发权重 `.runtime/models/flash-next`，引擎 `.runtime/llama-flash-next`，安装收据 `.data/app/ai/flash-next`；免安装版对应 `data/ai/models/flash-next`、`data/ai/runtime/llama-flash-next`、`data/ai/flash-next`。大文件不得进入 Git 或基础 ZIP。
- 安装收据绑定锁定清单及完整文件大小 / 修改时间；文件变更必须重新校验。下载保留 `.partial`，检查 Range、大小和哈希。分片直接加载，不额外合并复制 111 GB 权重。
- CPU / GPU 混合是该配置的明确部署方式：查找表置于 CPU 内存，部分专家权重置于 CPU，其余计算由 GPU 加速。GPU 占用百分比不能独自代表模型速度。
- 0.29.0 实测：共享 MTP 加载缺少 token_embd.weight，当前引擎无法启用；speculativeTokens 固定为 0，保留已校验文件。主模型的文字、视觉、工具与 Pi 链路均已通过；不能把 Flash 命名当作这台机器更快的证明。详细耗时见验收记录。

## 呈现、诊断与验收

- 既有“模型与连接”页显示独立状态、进度、暂停 / 继续和诊断入口。安装 / 暂停 / 检查命令携带受限 modelId，旧调用缺省仍操作 27B。
- `Snapshot.localAI` 保持旧含义；`localAIModels` 同时提供两个模型状态。切换设置详情不会改变模型选择、页面尺寸或另一模型安装状态。沿用亮暗主题和固定几何。
- 诊断保存两个模型的状态，并从引擎输出筛选内存分配、卸载层数和加载错误；不得把完整提示词、图片或原始响应追加到报告。
- 定向测试验证模型身份 / 预算 / 取消 / 资源释放；`assistant:check` 使用明确夹具验证真实 IPC 和亮暗三尺寸。`scripts/flash-next-check.mjs` 在开发应用和其他推理退出后验证真实文字、工具结果、图片以及 Pi 路由；不得把夹具输出说成模型实测。

依据：[Qwen 模型卡](https://huggingface.co/Qwen/Qwen3.8-Flash-Next)、[Unsloth 本地部署](https://unsloth.ai/docs/models/qwen3.8-next)、[ModelScope 权重](https://modelscope.cn/models/unsloth/Qwen3.8-Flash-Next-GGUF)、[llama.cpp b10964](https://github.com/ggml-org/llama.cpp/releases/tag/b10964)。模型许可 Qwen Community 1.0 与推理引擎代码许可分开保存。
