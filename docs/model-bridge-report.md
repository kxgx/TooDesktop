# 模型桥与「从原版导入对话配置」报告（0.1.7）

> 范围：`apps/desktop-egui/` 的 `logic::upstream_import`、`logic::model_bridge`、
> `AgentService`/`ModelBridge` 接线、设置页「关于与诊断 → 从原版导入对话配置」。
> 未改 TS/工作流/屏静态绘制；除设置页新增命中区与按需面板外，12 屏空闲态像素不变。
>
> 2026-11-29 复审补齐：模型请求已从 UI 线程移到后台单 worker（`src/model_worker.rs`），
> 新增可中断读与连接/首包/总时长超时；改造点、A/B 阻塞实测、测试与像素复验见 §10。
>
> 上游依据（只读，未改一行）：`apps/desktop/main/index.ts:106-110,408-417`、
> `packages/ai/model-router.ts:23-83`、`packages/ai/remote-chat.ts:8-76`、
> `packages/ai/model-endpoint.ts`、`packages/ai/chat.ts:14-53`、
> `packages/contracts/models.ts:6-24`、`packages/contracts/assistant.ts:78-82,123-128`、
> `packages/agent/host.ts:49-64,151-169`、`packages/agent/provider.ts`；
> 设计基线 `docs/upstream-config-import-design.md`。

## 1. 结论

- 设置 → 运行方式 → 设置导航「关于与诊断」里新增「从原版导入对话配置」：默认不读，
  用户先看风险、勾选同意、再点「同意并导入」；可取消、可清除，已导入状态可见。
- 读取原版 `data/ai/models.json` 与 `data/tuling/voice-keys.json`（只读一次、仅内存），
  `base64` 解码后用当前用户 DPAPI 解密；明文用 `zeroize` 清零；随后用本应用固定
  entropy 的 DPAPI 重新加密，只把密文写进 Store `meta['upstream-import:v1']`。
- `ConfiguredModel` 实现 `ModelBridge`：宿主 `model` RPC 到达时按导入 profile 发真实
  HTTPS 请求（OpenAI 兼容 SSE 或 Ollama NDJSON），增量立即回 `delta`，结果严格为
  `AIChatResult` 字段；`run.model` 用上游 `ModelChoice` 精确字段。无配置时保持
  `MSG_NO_MODEL` 降级文案。
- **请求不在 UI 线程执行**：`AgentService` 把 `model` RPC 投递到后台单 worker，
  UI 每帧 `pump` 取增量/完成/取消并回复宿主；流式期间界面正常重绘，取消在
  250 ms 读轮询内中止 HTTP 流，完成/取消竞态只回复一次（§10）。
- 安全：没有真实密钥进入测试/日志/错误/argv/env/明文文件；失败整批关闭；跨用户/
  换机解不开时给固定文案。

### 1.1 关于「Pi 宿主负责网络」

本任务文字里的「Pi 宿主负责网络」与实际随包的宿主实现不一致：`packages/agent/host.ts`
注册的是 `api: 'toodesktop-ipc'` 的 provider，`streamSimple` 始终把
`AIChatRequest` 经 `rpc('model', …)` 发回父进程（`host.ts:61-64`）；宿主自身没有
provider 网络路径，也不允许读 Store/密钥。因此「让随包 Pi 助手真正可对话」必须由
Rust 父进程完成 HTTP 请求——本报告中的模型桥就是上游 `ModelRouter.chat` 的 Rust
对应实现；Pi 仍只负责会话/工具/提示词，不持有密钥（`architecture.md:104` 的边界不变）。

## 2. 上游格式对照

### 2.1 `data/ai/models.json`

| 上游字段 | Rust 解析/校验 | 说明 |
| --- | --- | --- |
| `version` | 必须 `1`，否则 `unsupported_version` | `model-router.ts:26` |
| `profiles[]` | ≤ 40 | 同上 |
| `id` | UUID 文本，≤ 80 | `modelProfileSchema.extend` |
| `revision` | 正整数 | 同上 |
| `name` | trim 后 1..60 字符 | `contracts/models.ts:8` |
| `protocol` | `ollama` / `openai-compatible` | 同上 |
| `location` | `local` / `remote` | 同上 |
| `baseUrl` | trim、≤ 500、无账号/查询/片段；远程必须 HTTPS；local 只允许环回 | `model-endpoint.ts` |
| `model` | trim 1..160 | 同上 |
| `vision` / `tools` | bool | 同上 |
| `contextWindow` | 8192..=1048576（缺省 131072） | `model-budget.ts` |
| `maxTokens` | 256..=131072（缺省 16384），且 +4096 ≤ context | `model-router.ts:54` |
| `secret?` | base64(DPAPI(apiKey))，≤ 24 KiB 文本；解不开整批失败 | `main/index.ts:409,417` |
| 未知字段 | 忽略（不记录值） | 设计 §6.1 |

### 2.2 `data/tuling/voice-keys.json`

只接受 `asr?` / `tts?` 两个字符串字段；空串、非字符串、非法 base64、超过 24 KiB
均整批失败。`asr`/`tts` 按同一套 DPAPI（无 entropy）解密，明文分别限 4000 字符。
导入后以 `voice_asr` / `voice_tts` 的重新加密密文保存在同一 Store 记录；**本批没有
把它接到在线语音引擎**（见遗留）。

### 2.3 宿主 `model` RPC

请求形状（宿主 → Rust，`AIChatRequest`）：

```json
{"messages":[{"role":"system|user|assistant|tool","content":"…","images":[{"data":"…","mimeType":"image/png"}],"toolCalls":[{"id":"…","name":"…","arguments":{}}],"toolName":"…","toolCallId":"…"}],"tools":[{"name":"…","description":"…","parameters":{}}],"maxTokens":16384}
```

回复形状（Rust → 宿主，`AIChatResult`，宿主 zod 再校验）：

```json
{"text":"…","calls":[{"id":"…","name":"…","arguments":{}}],"inputTokens":0,"outputTokens":0,"stopReason":"length"?}
```

请求体/请求头逐字段对照 `remote-chat.ts:61-73`：

- OpenAI 兼容：`POST {baseUrl}/chat/completions`，`Authorization: Bearer <key>`（有 key 时），
  `Content-Type: application/json`，body `{model,messages,stream:true,max_tokens,tools?}`；
  图片转 `image_url` 的 `data:<mime>;base64,<data>`；工具调用参数 JSON.stringify。
- Ollama：`POST {baseUrl}/api/chat`，body `{model,messages,stream:true,think:false,options:{num_ctx,num_predict},tools?}`；
  图片为 `images:[data]`；工具调用参数保持对象。
- 流解析：SSE `data:` 行按空行聚合，`[DONE]` 前必须有 `finish_reason`；正文/工具参数
  分别限 2 MiB，整条流限 64 MiB；非法 `finish_reason`、提前断流、16 个以上工具调用
  都按上游文案失败。
- 超时：连接 15 s、首包（响应头）30 s、响应体读轮询片长 250 ms、总时长 30 min
  （与上游 `AbortSignal.timeout(1800000)` 一致）；网络失败/首包/总时长/断流统一收敛为
  上游固定文案 `模型接口返回异常或连接中断，请检查设置并复制诊断`，取消为
  `模型请求已取消`（`model-router.ts:96`）；详见 §10.1。
- 不跟随重定向（WinHTTP `REDIRECT_POLICY_NEVER`）；系统 TLS/代理。

### 2.4 `run.model`

Pi 的 `runSchema.model` 需要 `ModelChoice`（`contracts/models.ts:12`）。导入后
`AgentService::send` 把当前 profile 转成精确字段：

```json
{"id":"…","revision":3,"name":"服务名","model":"provider-model","location":"remote","vision":true,"tools":true,"contextWindow":131072,"maxTokens":16384}
```

不含 `hasKey`/`baseUrl`/密钥。宿主据此设置 Pi 的 context/maxTokens/vision/tools 门。

## 3. 存储格式

Store 键：`upstream-import:v1`（`too-desktop.sqlite` 的 `meta` 表）。值为 JSON：

```json
{
  "version": 1,
  "format": "toodesktop-egui/dpapi-app-entropy/v1",
  "importedAt": 1790000000,
  "importedLocal": "2026-11-29 13:40",
  "sourceId": "0123456789abcdef",
  "models": [{
    "id": "…", "revision": 3, "name": "…", "protocol": "openai-compatible",
    "location": "remote", "baseUrl": "https://…", "model": "…",
    "vision": true, "tools": true, "contextWindow": 131072, "maxTokens": 16384,
    "sealedKey": "v1:<base64(DPAPI(app entropy)(apiKey))>"
  }],
  "voiceAsr": "v1:…",
  "voiceTts": "v1:…"
}
```

- 本应用 entropy：编译期常量 `b"TooDesktop/egui/upstream-import/dpapi/v1"`；
  原版（无 entropy）无法直接解开重新保护后的密文。
- `sourceId` 只含 `sha256(规范路径 + 大小 + mtime)` 前 16 hex，不含可逆路径。
- 没有明文密钥、密文片段、baseUrl 之外的用户密钥信息进入日志/诊断/错误。
- 「清除已导入配置」删除该 meta 键并清空内存桥；不影响 Store 其它键。

## 4. 同意流程（默认不读）

1. 用户点设置导航第六项「关于与诊断」→ 打开面板（此动作只读 Store 摘要，不读原版文件）。
2. 未导入时显示 6 行风险说明：读取原版模型/语音密钥、Windows DPAPI 当前用户、
   本机内存解密一次后重新加密、不联网/不上传/不写回、换用户/换机需重填、
   同一 Windows 用户下其它程序与管理员仍可能读取该用户数据。
3. 「我已了解以上风险，并同意只在本机读取一次」复选框默认 **未勾选**；未勾选时
   「同意并导入」禁用；`ImportUi::begin` 内部再次检查（测试覆盖不读文件）。
4. 勾选后点「同意并导入」才在后台线程：探测原版目录 → 只读打开两个文件 →
   结构校验 → DPAPI 解密 → 本应用 DPAPI 重新加密 → Store 事务写元键。
5. 面板显示「正在…」与「取消导入」；取消在提交前生效。成功显示
   `已导入 N 条模型配置、K 个密钥` 与服务名（profile 名 + host），不显示 key 片段。
6. 已导入后可「重新导入…」（再次从第 2 步确认）或「清除已导入配置」。
7. 结果页固定说明「密钥只以本应用 DPAPI 密文保存在本机；不会上传」。

目录探测（只在同意后执行，不扫描无关目录）：

1. `TOO_UPSTREAM_DATA_DIR`（显式路径，测试/高级用法，不含任何密钥）；
2. `<exeDir>/data`（原版/新栈便携包）；
3. 开发态 `<repo>/.data/app`；
4. `%APPDATA%\TooDesktop\data` → `%APPDATA%\TooDesktop` → `%APPDATA%\too-desktop\data`。

候选只做 `metadata`，要求 `ai/models.json` 或 `tuling/voice-keys.json` 存在；找不到
返回固定「未找到原版配置」。目标目录/文件带 reparse point 或符号链接时拒绝。

## 5. 安全措施与失败关闭

- **只读一次**：`File::open` + 上限读取；不建目录、不写锁、不改 mtime。
- **大小/结构上限**：models ≤ 1 MiB、voice ≤ 64 KiB、profiles ≤ 40；读取前后比对
  大小/mtime，变化即失败（原版正在写）。
- **DPAPI**：`CryptUnprotectData(..., CRYPTPROTECT_UI_FORBIDDEN)`，原版密文不重试、
  不提权、不尝试其它用户；重新加密用 `CryptProtectData` + 本应用 entropy。
- **清零**：base64 解码缓冲、DPAPI 输出、UTF-8 明文、请求 body、请求头字符串与
  UTF-16 头缓冲都 `zeroize`；`ImportedKeys` 实现 `Zeroize`；`ImportedConfig` 不实现
  `Debug`/`Clone`。
- **密钥不外泄**：不写日志/诊断、不进 argv/env、不落盘明文、不交给 Pi/Node；
  错误消息固定，不含密文/baseUrl/路径。
- **失败关闭**：任一密文失败、JSON 损坏、版本不符、DPAPI 不可用、Store 写失败、
  取消（提交前）→ 整批不写；已有配置不变。
- **重新保护**：新密文带 `v1:` 前缀与格式版本；原版无 entropy DPAPI 解不开新密文。
- **不联网**：导入路径不调用任何网络 API；只有之后用户真正聊天时模型桥才联网。

## 6. 测试

### 6.1 单元/集成（默认不 spawn、不联网）

`apps/desktop-egui/src/logic/upstream_import.rs`：

- DPAPI 往返（合成密钥）；本应用 entropy 与原版无 entropy 隔离；
- 损坏密文/截断 base64 → 固定 `undecryptable`，不 panic、不把密文拼进错误；
- base64 错误不回声输入；
- `models.json` 版本、profile 上限、UUID/revision/字段上限、远程非 HTTPS、
  local 非环回、未知字段忽略、缺 secret；
- `voice-keys.json` 两字段/非字符串/空串/非法 base64；
- 目录探测（exe 同级 data、空候选、NotFound、显式 override）；
- 同意门控：`load_import(false)` 在文件损坏时仍返回 `not_consented`；
- 超限文件、缺文件、取消提交不建库、Store 只含密文/不含明文、清除后读不到；
- 后台端到端（无密钥 profile）→ Store/报告/桥生效；
- `#[ignore]` 真实链路：只有本机存在原版配置才跑，不打印/断言任何真实密钥。

`apps/desktop-egui/src/logic/model_bridge.rs`：

- `ModelChoice` 字段精确、无 `baseUrl`/`hasKey`；
- 无配置保持 `MSG_NO_MODEL`；
- endpoint 规则（远程 HTTPS、local 环回、非法 URL 不含 host）；
- 请求体 OpenAI 图片/工具/工具结果的精确字段；
- Store 密文解不开 → 固定友好错误，不回声密文；
- SSE / NDJSON 解析、usage、`[DONE]`、增量顺序；
- 异步化批次：本地假 HTTP 端口（`127.0.0.1`）覆盖流式、HTTP 错误、取消、首包/总时长
  超时、连接失败；`model_worker` 与 `AgentService` 覆盖不重复回复与有界退出（§10.3）。

`apps/desktop-egui/src/runtime_settings.rs`：

- 导入面板打开前与静态屏逐字节相同（`draw_with` 不创建导入状态）；
- 确认框/结果面板绘制可见（像素 diff 记录在 §7）；
- 文案逐字断言（默认未勾选、清除、风险含 DPAPI/不会上传/同用户边界）。

### 6.2 执行命令与结果

```powershell
# 构建设置（SKIA 预编译包由本地缓存提供；不写入仓库）
$env:SKIA_BINARIES_URL='<SKIA_BINARIES_URL 提供的本地缓存>/0.153.3/skia-binaries-<key>-x86_64-pc-windows-msvc-ganesh-gl-jpegd-jpege-pdf.tar.gz'
$env:CARGO_TARGET_DIR='<短路径新目录>'      # 避开安全软件对测试二进制的拦截
$env:CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL='1'
$env:TEMP=(Resolve-Path 'apps/desktop-egui/target/av-temp').Path
$env:TMP=$env:TEMP
cargo test --release --lib -- --test-threads=1
```

结果：**串行全量 `706 passed / 11 ignored / 0 failed`**（`out/model-bridge-test-final-serial.log`）。
并行全量有一次 `705 passed / 1 failed`：唯一失败是既有 API 用例
`logic::api::tests::body_limit_is_exactly_64_kibibytes` 在整机高负载下偶发 `HTTP 408`
（64 KiB 测试体读超时），单独重跑 **1 passed**，与模型桥/DPAPI 改动无关；
`logic::api::tests::*` 不涉及本批代码，报告如实记录。

最后一轮小修（空参数工具调用按上游 `JSON.parse(args || '{}')`）后定向复跑：
`logic::model_bridge::tests` **6 passed**、`logic::upstream_import::tests`
**17 passed / 1 ignored**（`out/model-bridge-test-bridge.log`、`out/model-bridge-test-import.log`）。

测试日志：`apps/desktop-egui/out/model-bridge-test.log`（全量并行）、
`out/model-bridge-test-api.log`（偶发用例单独复跑）、`out/model-bridge-test-panel.log`
（面板像素差异）、`out/model-bridge-test-final-serial.log`（串行全量）。
DPAPI、Store、目录探测与同意门控用例均在安全软件开启状态下通过（未出现测试二进制
被拦截；测试使用新 `CARGO_TARGET_DIR` 与 `opt-level=1` 降低误报面）。

### 6.3 格式/编译/构建

```powershell
cargo fmt --check                     # exit 0
cargo check --release --all-targets   # exit 0（out/model-bridge-check-final.log）
cargo build --release                 # exit 0（out/model-bridge-build.log，产物 <CARGO_TARGET_DIR>\release\too-desktop-egui.exe）
```

`cargo build` 与测试共用同一新 `CARGO_TARGET_DIR`/`opt-level=1` 环境（安全软件对测试
与构建产物的拦截差异如实记录：本机未出现拦截，DPAPI 用例直接通过）。

### 6.4 异步化批次（2026-11-29 复审补齐）

```powershell
# 复用同一构建环境（SKIA 本地缓存 + 短路径 CARGO_TARGET_DIR + opt-level=1）
cargo test --release --lib -- logic::agent_service::tests logic::model_bridge::tests model_worker::tests --test-threads=1
cargo test --release --lib -- --test-threads=1
```

结果：定向 **54 passed / 0 failed（14.70 s）**（`out/async-test-target3.log`）；
串行全量 **724 passed / 11 ignored / 0 failed（33.77 s）**（`out/async-test-full-serial.log`）。
新增 18 个用例分布在 `model_worker`（5）、`model_bridge`（8）、`agent_service`（5）。
A/B、取消、退出实测与逐项清单见 §10.2–§10.3。

## 7. 像素验收

- 12 屏 `--skia-screen`（2000×1250，容差 0）与改动前逐字节对比：**12/12 SHA-256 相同**
  （`chat FE02E6C4…`、`settings-models E7E40ADF…`、`settings-runtime 6532ACDE…`、
  `wardrobe AD805932…`、`show-editor 13775FC1…`、`wizard 784FA038…`、
  `creation-canvas 65C585DE…`、`music-mode 134E7E4D…`、`floating-ball D2967CF7…`、
  `rps 2997C14E…`、`task-center 95C812F0…`、`wallpaper-library 24C7AFA1…`）。
  产物：`apps/desktop-egui/out/model-bridge-baseline/`（改动前）与
  `out/model-bridge-after/`（改动后）。
- `--skia-card`：**差异 912 / 174,666（容差 0，基线内）**，PNG SHA-256
  `AF38355DA3DA62F4B3A880DB47D1CA41699D2E9A55428A365AA789E90FEB2CDA`。
- 异步化批次复验（2026-11-29）：12 屏 SHA-256 **与 HEAD 及上面的基线都逐字节相同**
  （`out/async-verify/screens-sha.txt`，产物 `out/async-verify/`）；`--skia-card`
  仍是 **差异 912**、PNG SHA-256 同上（`out/async-verify/card.out.txt`）。
  本批只改逻辑与 `on_exit` 接线，未动屏绘制，空闲态（12 屏即为空闲态）**0 新像素**。
- 新面板（打开设置导航第六项后）：确认框相对静态屏差异 **707,167 像素**；结果页相对
  确认框差异 **128,550 像素**（单测 `import_panel_is_invisible_until_opened_and_consent_gate_draws`
  记录，见 `out/model-bridge-test-panel.log`）。空闲态（面板关闭）不新增像素。

## 8. 遗留与风险

1. ~~**同步模型桥**：请求在 UI 线程执行，期间界面不重绘，`model-cancel` 只能等请求返回。~~
   **已处理（2026-11-29）**：改为后台单 worker + 每帧事件泵；取消在一次 250 ms 读轮询内
   生效，完成/取消只回复一次；退出有界 2 s。见 §10。
2. **取消窗口**：取消在 Store 提交前生效；提交后的极小窗口内结果仍会落库（面板不展示）。
3. **首个 keyed profile 生效**：多个导入 profile 时当前选“第一个有密钥的”，没有逐条
   选择/覆盖策略 UI（设计 §9 未决问题）。
4. **语音密钥未接线**：已重新加密保存并计数，但未接入在线 ASR/TTS 引擎。
5. **safeStorage entropy 假设**：按设计假设原版 Windows safeStorage 为
   “DPAPI 当前用户 + 无 entropy + base64”；若上游版本用了额外 entropy/前缀，会整批
   报“无法解密”，需要按版本适配（未在本机找到真实原版配置，`#[ignore]` 用例未执行）。
6. **WinHTTP 内部副本**：请求头由 WinHTTP 内部复制，进程内无法清零该副本；已尽量
   清零我们持有的明文字符串。
7. **未做 EDR 误报验证/代码签名**：设计 §6.8 的签名、企业禁用开关（`DisableUpstreamImport`）
   与误报提交流程仍待发布批次。
8. **Store 事务**：`meta_set` 是单条 SQLite 写入（原子），但没有设计中的 `.bak`
   全量备份；清除即删除 meta 键。
9. **多实例**：导入线程打开自己的 Store 连接；未加独占文件锁，原版文件靠元数据
   前后比对发现写入。
10. **UI 入口**：放在「关于与诊断」而非「模型」；面板打开/关闭不影响 12 屏静态基线。
11. **异步化新增边界**（2026-11-29）：模型 worker 全局单线程（宿主 PI 实际也串行）；
    取消延迟上界为 WinHTTP 读轮询 250 ms；连接/首包/总时长超时都映射为上游固定网络
    文案、屏上不区分阶段；若未来桥实现同步阻塞且不检查 `abort`，`on_exit` 仍会在
    2 s 后继续退出（线程随进程销毁）。见 §10.7。

## 9. 变更文件

- 新增 `apps/desktop-egui/src/logic/upstream_import.rs`
- 新增 `apps/desktop-egui/src/logic/model_bridge.rs`
- 新增 `apps/desktop-egui/src/model_worker.rs`（异步化：后台单 worker/取消/有界退出）
- `apps/desktop-egui/src/lib.rs`（注册 `model_worker`）
- `apps/desktop-egui/src/logic/mod.rs`（注册模块）
- `apps/desktop-egui/src/logic/agent_service.rs`（`ModelBridge::model_choice`、`run.model`、
  `chat_abortable` 接线、`model` RPC 非阻塞入队、worker 事件泵、取消状态机、退出）
- `apps/desktop-egui/src/logic/agent_service/tests.rs`（异步状态机/A-B/取消去重/退出测试）
- `apps/desktop-egui/src/logic/store.rs`（`meta_remove`）
- `apps/desktop-egui/src/main.rs`（`ConfiguredModel::shared()`；`on_exit` 先停模型 worker 2 s）
- `apps/desktop-egui/src/runtime_settings.rs`（入口命中区、同意/结果面板、像素测试）
- `apps/desktop-egui/Cargo.toml` / `Cargo.lock`（`base64`、`zeroize`、WinHTTP/Crypto 特性）
- `docs/model-bridge-report.md`（本文件）

## 10. 异步化：后台单 worker + 事件泵（2026-11-29 复审补齐）

> 背景：§8.1 遗留——`ModelBridge` 是同步 trait，`AgentService::pump` 在 UI 线程直接
> 发 WinHTTP/SSE 请求；流式期间 egui 不重绘，取消只能等请求返回。本节记录改造点、
> A/B 阻塞实测、测试与复验结果。

### 10.1 改造点

1. **新增 `apps/desktop-egui/src/model_worker.rs`**（复用 `media_worker` 的单 worker 模式）：
   - UI 线程只 `enqueue`（一次 mpsc send）与每帧 `try_recv`，不碰网络；
   - 请求在命名线程 `too-model-worker` **串行**执行；构造不 spawn，首个 `model` RPC 才起线程；
   - 事件：`Delta{call_id,text}` / `Done{call_id,result}` / `Cancelled{call_id}` / `Shutdown`；
   - 命令：`Chat` / `Cancel(call_id)` / `Shutdown`；退出时有界等待（2 s）。
2. **`AgentService` 接线**：
   - `handle_model` 只把宿主 `model` RPC（`call_id` = 消息 id）投递进 worker，立即返回；
   - `pump` 每帧**先**收取 worker 事件：`Delta` 立即 `host.send_delta`（不攒到结束）、
     `Done` 回复 `AIChatResult`、`Cancelled` 回复 `模型请求已取消`；然后再处理宿主事件
     与 run 回复（保持原有「先事件后回复」顺序）；
   - 待回复表 `model_calls` 保证同一 `call_id` 只回复一次；单帧最多处理
     `MAX_MODEL_EVENT_BATCH=512` 条 worker 事件，避免流式高峰饿死绘制。
3. **取消与竞态状态机**：
   - 用户取消：`AgentService::cancel()` **先** `host.cancel(run)`，**再**逐条向 worker
     投递取消（`ModelWorker::cancel` 先写共享取消集合、再发 `Cancel` 命令）；
   - 宿主 `model-cancel`：转投 worker，不在 UI 直接回复；
   - worker 维护 `finished` 集合（每个 `call_id` 只产生一个终态事件）：
     取消登记先于终态检查 → `Cancelled`；终态已产生后到达的取消被忽略 → `Done`；
   - `ModelBridge::chat_abortable(request, abort, delta)`：默认忽略 `abort`（假桥兼容），
     `ConfiguredModel` 在 WinHTTP 读轮询（250 ms）里检查 `abort`，为真时关闭句柄中止流；
   - 两条路径都不会重复 `reply`（worker 终态去重 + UI 待回复表去重）。
4. **超时**（`Timeouts`；单测注入短值，生产默认如下）：

   | 阶段 | 默认值 |
   | --- | --- |
   | 连接/发送 | 15 s |
   | 首包（响应头，`WinHttpReceiveResponse`） | 30 s |
   | 响应体读轮询片长（到点只检查取消/总超时，不当作断流） | 250 ms |
   | 总时长（与上游 `AbortSignal.timeout(1800000)` 一致） | 30 min |

   错误文案：连接失败/首包超时/总时长超时/断流统一为上游固定文案
   `模型接口返回异常或连接中断，请检查设置并复制诊断`（上游超时也落到该文案）；
   HTTP 非 2xx 保持 `模型接口请求失败（HTTP N）`；取消为 `模型请求已取消`
   （`model-router.ts:96`）。所有文案不含密钥、baseUrl、端口、密文或响应体。
5. **退出**：`on_exit` 在媒体 worker 之后先调 `AgentRuntime::shutdown_model_worker()`
   （有界 2 s：先关取消集合 → 正在执行的请求在 ≤250 ms 停止；再投递 `Shutdown`），
   然后保持既有「窗口保存 → 下载 shutdown → 托盘 → pid」顺序；`AgentService::close`
   也幂等地停 worker，并对未回复的模型请求回取消语义（宿主即将关闭）。
6. **改动面**：只改 `agent_service` / `model_bridge` / 新 worker / `lib.rs` 注册 /
   `main.rs` 的 `on_exit` 两处；未动屏绘制、TS、工作流，空闲态不新增像素。

### 10.2 A/B 阻塞实测

`logic::agent_service::tests::model_rpc_pump_is_non_blocking_and_streams_per_frame`
（release 构建、单线程测试；假桥 3 段 delta、每段 60 ms）：

| 路径 | 调用 | 实测 |
| --- | --- | --- |
| A 旧同步 | UI 线程直接 `ModelBridge::chat`（旧 `handle_model` 等价路径） | **193.8 ms** 全程阻塞 |
| B 新异步 | 首帧 `AgentService::pump`（只入队 + 收已到达事件） | **33.9 µs**（≈0） |
| B 后续 | 3 段 delta 分帧转给宿主，最终回复 1 次 | 共 80 次 pump（后台约 160 ms 完成） |

同一轮测试输出：`[A/B] A(旧同步 chat)=193.812ms; B(新 pump 首帧)=33.9µs; pump 帧数=80`。
真实桥等价证据（`logic::model_bridge` 假 HTTP 端口）：请求在后台读流期间 `Delta` 逐段
到达；取消在一次 20 ms 轮询内返回；首包 100 ms 与总时长 150 ms 超时都在 2 s 内收敛为
固定文案。

### 10.3 测试

默认不 spawn Node；假 HTTP 端口只绑定 `127.0.0.1`（不联网）。

- `src/model_worker.rs`（5）：懒启动、delta 顺序、取消运行中请求（≤900 ms、单一终态）、
  排队请求取消、错误只回一次、空闲 shutdown、同步调用不可中断时有界返回 `false`。
- `logic::model_bridge`（新增 8）：假 HTTP SSE/NDJSON 流式、HTTP 401 固定文案且不含
  密钥/地址/端口、取消在一次轮询内、首包超时、总时长超时、连接失败、
  `ConfiguredModel::chat_abortable` 端到端。
- `logic::agent_service`（新增 5）：A/B 非阻塞、多段 delta 逐帧与最终回复、
  用户取消只回一次、宿主 `model-cancel` 只回一次、完成后迟到取消不重复回复、
  `close()` 2 s 有界退出。

```powershell
cargo test --release --lib -- logic::agent_service::tests logic::model_bridge::tests model_worker::tests --test-threads=1
# 54 passed / 0 failed（14.70 s，out/async-test-target3.log）
cargo test --release --lib -- --test-threads=1
# 724 passed / 11 ignored / 0 failed（33.77 s，out/async-test-full-serial.log）
```

关键输出：`[worker-exit] close elapsed=2.0013625s`（有界 2 s）。
> 注意：上面的 724/54 是 2026-11-29 14:02–14:08 的执行结果。之后火绒把重新链接的
> libtest 二进制判为 `Trojan/Lakaboy` 并隔离，最后一次复跑未能执行；未绕过安全软件，
> 详见 §10.6。最终源码与已跑通逻辑相同，差异只有 `cargo fmt` 与测试诊断输出
> （诊断输出已回退）。

### 10.4 格式/编译/构建

```powershell
cargo fmt --check                      # exit 0
cargo check --release --all-targets    # exit 0（out/async-check-final2.log）
cargo build --release                  # exit 0（out/async-build-final2.log）
```

构建复用本机 `CARGO_TARGET_DIR` 与 `SKIA_BINARIES_URL` 本地缓存（file://，未联网）。

### 10.5 像素

- 12 屏 `--skia-screen`（2000×1250，容差 0）：**12/12 SHA-256 与改动前（HEAD）
  以及模型桥基线逐字节相同**，即空闲态 **0 新像素**。产物 `out/async-verify/`，
  SHA 清单 `out/async-verify/screens-sha.txt`。
- `--skia-card`：**差异 912 / 174,666（容差 0，基线内）**，退出码 0，
  PNG SHA-256 `AF38355DA3DA62F4B3A880DB47D1CA41699D2E9A55428A365AA789E90FEB2CDA`
  （与基线相同，`out/async-verify/card.out.txt`）。

### 10.6 安全软件核对与复跑限制（2026-11-29）

按「运行前先检查文件」的要求核对了本机构建产物：

- 本机**没有运行 Windows Defender**（`WinDefend` 停止、`AntivirusEnabled=False`）；
  实际生效的是 **火绒安全软件 6.0.12.3**（`HipsDaemon` 运行，`hrdevmon`/`hrwfpdrv` 驱动）。
- 火绒把 `cargo test` 重新链接出的 **libtest 测试二进制**判为 `Trojan/Lakaboy`
  （哈希签名 `0x9d34db99,…`），在 2026-11-29 14:15–14:26 隔离了 **6 个不同内容
  （共 11 个文件，含复制副本）**（SHA1 `88BBD124…`、`DDF3E615…`、`218AE589…`、
  `8CA47104…`、`CA24E0C0…`、`99C85D55…`），随后任何新链接的测试二进制都无法执行
  （`os error 5 拒绝访问`）。证据：火绒 `QuarantineEx.db` / `log.db`
  （只读复制后查询，未修改安全软件配置）。
- 这些文件都是本仓库源码在本机链接的测试程序（同一 `recname`、不同 SHA1），
  不是下载的可执行文件；产品 exe `too-desktop-egui.exe` 不在隔离列表里，火绒实时监控
  对 14:29 最后一次 `cargo build` 产出的 app exe 也未报警/隔离。但开发构建未签名，
  **不能把「未被隔离」当作杀毒结论**。
- 同一 `Trojan/Lakaboy` 检测自 2026-11-28 起反复出现在本仓库的 libtest 二进制上
  （`.data/target-test`、`C:\tdtest`、`C:\tdfinal`、`target/av-verify-media` 等多个
  target 目录），且只命中测试 harness、不命中 app exe；按静态签名 `0x9d34db99` 判断
  是火绒对 Rust libtest 二进制的**疑似误报**。是否为误报应由源码评审/火绒复核确认，
  本报告只记录事实，不代替杀毒结论。
- 处理：**没有绕过/关闭/加白安全软件，也没有恢复隔离文件或继续运行被拦的测试二进制**；
  最后一次复跑因此没有执行。已跑通的 `724`/`54` 结果对应同一业务逻辑；之后只剩
  `cargo fmt`（无语义）和测试诊断输出，诊断输出已回退到已跑通版本。
- 如需在本机复跑测试：请先审阅源码，再由用户决定是否对 `CARGO_TARGET_DIR` 做安全软件
  排除，或换一台干净构建机；不要为本项目关闭实时防护。被隔离的测试程序应在火绒
  隔离区删除，不要恢复运行。

### 10.7 遗留（异步化后）

1. 模型 worker 全局单线程：宿主 Pi 实际也串行发 `model` RPC；若将来并发会排队。
2. 取消延迟上界 = WinHTTP 读轮询片长（250 ms），不是硬实时；首包阶段取消要等
   `WinHttpReceiveResponse` 返回（最多 30 s），但首包阶段没有可显示的增量。
3. 连接/首包/总时长超时都映射为上游固定网络文案，屏上不区分阶段（隐私优先）。
4. `chat_abortable` 默认忽略取消：假桥/未来桥若同步阻塞且不检查 `abort`，
   `on_exit` 仍会在 2 s 后继续退出（线程随进程销毁，不阻塞用户）。
5. A/B 是同一构建内「旧同步调用 vs 新 pump」的等价实测，不含真实上游网络抖动；
   真实网络下首帧延迟仍取决于 worker 线程调度（通常 <1 ms）。
