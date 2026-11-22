# 本地模型决策

2026-09-15 / 0.30.0：用户选择增加 Qwen3.8-27B UD-IQ4_XS，主权重 14.25GB，加 F16 视觉模块共 15.18GB，独立 llama.cpp CUDA 运行器。128K 上下文与 Pi 压缩保持；原 27B 和 Flash-Next 仍可选。EXL3 暂不处理。见 contracts/qwen-iq4-v1.md。

2026-09-15：新增可选 Qwen3.8-Flash-Next UD-Q4_K_XL，国内 ModelScope 固定文件、llama.cpp b10964 / CUDA13.3、128K/32K。原 Qwen3.8-27B 保持默认，H3 准备不切换。该量化版采用 CPU/GPU 混合部署；是否更快必须根据本机实测判断。见 contracts/flash-next-v1.md。

2026-09-03，TooDesktop 的助手使用 **Qwen3.8-27B，Q4_K_M**，Ollama 模型标识 `qwen3.8:27b`。视频模型仍为 MiniMax H3。

## MiniMax H3 本地视频基线

2026-09-04 首个 Windows 配置采用 ComfyUI 原生 H3 节点、FL2VA/Ref2VA pruned INT8 ConvRot、Qwen3-VL 32B NVFP4 AWQ 文本编码器、FP16 视频 VAE 与 FP32 音频 VAE。任一模式的四个必要文件合计 42,470,585,471 字节（42.47 GB，约 39.56 GiB）；两个模式全部安装后的唯一权重为 63,440,965,087 字节，因为编码器与两个 VAE 共用。这套选择已在当前 24 GB RTX 5090 D v2 上完成真实有声视频生成。

MiniMax H3 是开放权重模型，但不是 Apache/MIT 意义上的宽松开源软件。官方使用 [MiniMax H3 Community License Agreement](https://huggingface.co/MiniMaxAI/MiniMax-H3/blob/main/LICENSE)：许可地区排除欧盟、英国、韩国和美国；商业产品需在界面明确显示“MiniMax H3”，年收入超过 2,000 万美元还需另行取得书面授权。TooDesktop 随包提供许可全文，在第一次安装 H3 权重前要求用户阅读并接受，接受时间写入便携数据目录；产品条款仍需覆盖官方 Section V 与 Acceptable Use Policy。Qwen3-VL 编码器单独使用 Apache-2.0，不能据此把 H3 主模型描述为 Apache-2.0。

文件清单锁定在 `config/h3-models.json`。主下载源为 ModelScope 的 `Comfy-Org/MiniMax-H3`，Hugging Face 同仓库只作回退；绝不下载约 465 GB 的整个仓库。下载器支持 `.partial` 续传、磁盘余量检查、逐文件 SHA-256 和校验收据：

| 文件 | 大小 | SHA-256 |
| --- | ---: | --- |
| `minimax_h3_fl2va_pruned_int8_convrot.safetensors` | 20,970,379,616 | `e889202c41dafb67b10d67b97f0d8541508036a6090af23425a5c2615d03c47a` |
| `qwen3vl_32b_minimax_h3_nvfp4_awq.safetensors` | 15,687,142,551 | `35a88d51044231fe332301d7a62aa81e3f2cba62febeb446e2c1e3e0ef76f2c6` |
| `minimax_h3_video_vae_fp16.safetensors` | 5,207,808,496 | `7c1f131492e7eddacaac9069a61b81bdd39de5cc96561e677c5eab1cdce5e522` |
| `minimax_h3_audio_vae_fp32.safetensors` | 605,254,808 | `8e505d95dd1561d47abd43d4238fd40d9bb1ae9e147ed0a4cba778d76ae4db48` |

Ref2VA 的独立 INT8 ConvRot 权重为 20,970,379,616 字节，SHA-256 为 `9255f52b6677845ad238f20dfaafa94727053694127ab7f255c048f0f9365779`。它与 FL2VA 共用文本编码器和两个 VAE，所以后续增加全参考模式只新增这一份权重。维护命令为 `pnpm h3:model:status`、`pnpm h3:model:install -- fl2va-int8` 和 `pnpm h3:model:verify -- fl2va-int8`。

### RTX 5090 D v2 实测

| 模式 | 输入 | 输出 | 总耗时 | 资源结果 |
| --- | --- | --- | ---: | --- |
| FL2VA | 中文提示词，无参考素材 | 768×768，107 帧，24 FPS，4.458 秒；32 kHz 双声道 | 157.7 秒 | 20 步采样约 4.6 秒/步；本轮未单独记录峰值显存 |
| Ref2VA | 同一场景静帧 + 4.458 秒有声参考视频 | 768×768，107 帧，24 FPS，4.458 秒；32 kHz 双声道 | 413.3 秒 | 峰值 22,921 / 24,455 MiB，GPU 峰值利用率 100% |

Ref2VA 输出音频时长 4.48 秒、RMS 0.00671，确认不是空音轨；FL2VA 输出音频 RMS 0.00486。两段视频的首、中、尾帧均已人工检查，主体、场景和参考关系连续。H3 要求有效帧数满足特定步长，TooDesktop 对用户目标时长向上取整；4 秒请求实际为 107 帧，即约 4.458 秒。证据和生成文件位于 `.data/evidence/h3-generation/` 与 `.data/app/generation/results/`，均不进入 Git 或发行 ZIP。

本次安装实际大小为 17,741,872,154 字节，摘要为 `22130167c4c20e20c7b71454612966ca8e8171e9b3cc8ab6ce8aa6cbfec79643`。config/models.json 固定此摘要，防止可变模型标签更新后未经验证直接替换。

## 依据

- 实测硬件：NVIDIA GeForce RTX 5090 D v2，24455 MiB 显存；系统内存约 256 GiB。
- 开发系统：Windows 10 专业版，10.0.19045；Ollama 0.33.2 已识别 CUDA 后端。
- [Qwen 官方权重](https://huggingface.co/Qwen/Qwen3.8-27B)采用 Apache-2.0 许可，支持视觉输入与工具调用。
- [Ollama 官方模型页](https://ollama.com/library/qwen3.8:27b)提供约 18GB 的 Q4_K_M 版本，适合先验证单卡部署。模型文件大小不等于运行时显存占用。
- [Qwen3.8-Flash-Next](https://huggingface.co/Qwen/Qwen3.8-Flash-Next)更新，但实验性架构的总权重规模明显更大；虽然可尝试量化与内存卸载，不作为桌面实时助手的默认候选。

| 候选 | 本机适配判断 | 结论 |
| --- | --- | --- |
| Qwen3.8-27B BF16 | 仅语言权重就约 54GB，不能完整装入这张 24GB 显卡 | 不作默认 |
| Qwen3.8-27B Q4_K_M | Ollama 包含量化语言权重与视觉投影器，实际约 17.7GB；预留上下文和显示资源后实测 | 首选 |
| Qwen3.8-Flash-Next | 官方文件约 180B 参数，BF16 权重约 360GB；4-bit 也约 90GB 起，需要大量内存卸载和新架构支持 | 后续实验候选 |

Flash-Next 的 6B 激活参数描述每个 token 的计算量，不代表仅需存储 6B 权重。该模型可以探索 CPU/GPU 混合运行，但尚未进行本机速度比较，不能声称它无法部署或一定比 27B 慢。当前选择优先解决桌面交互响应和可验证的 Windows 集成。

上述全精度/4-bit 数字为参数量乘精度的粗略计算，不含缓存、量化元数据和其他运行开销。27B 官方模型许可为 Apache-2.0；Flash-Next 的许可为 Qwen Community 1.0，不能混用两者许可结论。

## 初始配置

- 0.18.1 助手上下文131072、单次输出32768、预填充批量128，单请求并发；Flash Attention开启，KV cache使用q8_0。H3结构化理解保持32K/4K。配置唯一来源为config/models.json。
- 模型端口 11435，仅绑定 127.0.0.1；独立模型目录和运行时配置。
- `OLLAMA_NO_CLOUD=1`；不配置远程模型、云模型回退或云端辅助推理。
- OpenClaw 使用 Ollama 原生 `/api/chat` 接口，避免经兼容层丢失工具语义。
- 视频生成与助手推理通过共享资源协调器安排；H3 开始前等待当前推理完成并卸载 Qwen，结束后按需重新加载。

本机验证已完成：实测报告。中文、真实工具闭环、简单图像输入通过，加载后持续输出约 52.40 token/s；本轮显存采样最高约 21.03 GiB。以上为9月3日的32K历史基线；0.18.1提高容量后的独立验收见 docs/evidence/assistant-budget-0.18.1-2026-09-09.md。单项检索或吞吐不代表所有复杂长任务都可靠。

参考：[Ollama 配置](https://docs.ollama.com/faq)、[OpenClaw Ollama 接入](https://docs.openclaw.ai/providers/ollama)。
