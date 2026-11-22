# Qwen3.8 27B IQ4 受管模型

2026-09-15 用户批准增加 Unsloth UD-IQ4_XS 版本，保留 128K，并要求保留 Pi 上下文压缩。本项独立于原 Q4_K_M 27B、Flash-Next 和 H3 准备。

## 模型与运行

- 身份 `managed-qwen-iq4` / revision 1，名称 Qwen3.8 27B · IQ4，模型别名 `qwen3.8-27b:ud-iq4-xs`。任务、队列、继续回答和压缩沿用冻结身份，无自动回退。
- 配置 `config/models.json.qwenIq4`：131072 上下文、32768 输出，prefill 256，16 CPU 调度线程。全模型层请求 GPU；Q8 KV、Flash Attention、单并发、medium 思考。不得为凑显存静默缩减上下文或切换量化。
- 新增 `qwen-iq4.ts` 部署描述；已存在的 FlashNextService / Installation / Runtime 通过部署参数复用生命周期、下载、错误与取消逻辑，旧 Flash-Next 默认行为和安装收据仍兼容。不复制另一套进程管理逻辑。
- 同一 InferenceResources 上登记 qwen-iq4，加载前等待上一个 owned 引擎完全退出。只绑定 127.0.0.1:11437，临时 API 密钥只在主进程，关闭 Web UI、禁止联网推理，端口被占用即报错。
- llama.cpp b10964 / CUDA 13.3 复用锁定归档，但引擎目录独立为 llama-iq4，避免解压、升级或 DLL 写入干扰 Flash-Next 运行。

## 安装与诊断

- `config/qwen-iq4-files.json` 锁定 ModelScope 文件修订、大小、SHA-256。主权重 14252845984 字节，F16 视觉模块 927607488 字节，加官方许可总计 15180464815 字节。
- 开发权重 `.runtime/models/qwen-iq4`，引擎 `.runtime/llama-iq4`，收据 `.data/app/ai/qwen-iq4`。免安装对应 data/ai 下同类目录，权重与引擎不进入 Git 或基础 ZIP。
- 支持断点下载、校验、取消。收据绑定清单和文件 stamps；失效后重新校验权重并从已校验归档重新解压引擎。小型非 LFS 许可支持普通 HTTP 200 下载，不能强制要求 Range 206。
- localAIModels 增加第三项；安装/暂停/检查 IPC 必须显式支持 managed-qwen-iq4。UI 继承共用模型菜单、独立详情、亮暗主题、进度和复制诊断入口。
- 运行日志 qwen-iq4.log；诊断仅收录已筛选内存/加载事实，不记录提示词或原始回答。

## Pi 上下文

- 继续使用 Pi SDK 自带压缩，主进程 ModelRouter 处理压缩推理，不另起模型。compactionBudget(131072,32768) 为 enabled=true、reserveTokens=36864、keepRecentTokens=20000。
- 达到阈值自动压缩，显式 /compact 走相同 session.compact。压缩并非无限无损记忆，必须保留用户目标和执行回执；失败或不完整摘要不得替换旧上下文。
- 验收脚本 `scripts/qwen-iq4-check.mjs` 运行真实文本/图片/工具，再用独立 Pi 会话导入合成记录、执行压缩、从压缩后回答核对四个 MARKER。所有摘要请求均固定 IQ4 身份和 128K 容量。

依据：[Unsloth GGUF](https://huggingface.co/unsloth/Qwen3.8-27B-GGUF)、[Qwen 原模型](https://huggingface.co/Qwen/Qwen3.8-27B)。EXL3 是用户提出的后续评估候选，需要独立 ExLlamaV3 引擎；本次未擅自切换或下载 EXL3。
