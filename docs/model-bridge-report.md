# 模型桥与「从原版导入对话配置」报告（0.1.7）

> 范围：`apps/desktop-egui/` 的 `logic::upstream_import`、`logic::model_bridge`、
> `AgentService`/`ModelBridge` 接线、设置页「关于与诊断 → 从原版导入对话配置」。
> 未改 TS/工作流/屏静态绘制；除设置页新增命中区与按需面板外，12 屏空闲态像素不变。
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
- 30 分钟总超时；不跟随重定向（WinHTTP `REDIRECT_POLICY_NEVER`）；系统 TLS/代理。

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
- SSE / NDJSON 解析、usage、`[DONE]`、增量顺序。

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
- 新面板（打开设置导航第六项后）：确认框相对静态屏差异 **707,167 像素**；结果页相对
  确认框差异 **128,550 像素**（单测 `import_panel_is_invisible_until_opened_and_consent_gate_draws`
  记录，见 `out/model-bridge-test-panel.log`）。空闲态（面板关闭）不新增像素。

## 8. 遗留与风险

1. **同步模型桥**：`ModelBridge` 是同步 trait，请求在 UI 线程执行，期间界面不重绘；
   `model-cancel` 只能等请求返回后释放宿主等待。后续应改为后台线程 + 事件回传。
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

## 9. 变更文件

- 新增 `apps/desktop-egui/src/logic/upstream_import.rs`
- 新增 `apps/desktop-egui/src/logic/model_bridge.rs`
- `apps/desktop-egui/src/logic/mod.rs`（注册模块）
- `apps/desktop-egui/src/logic/agent_service.rs`（`ModelBridge::model_choice`、`run.model`、增量直传）
- `apps/desktop-egui/src/logic/store.rs`（`meta_remove`）
- `apps/desktop-egui/src/main.rs`（用 `ConfiguredModel::shared()` 替换 `UnconfiguredModel`）
- `apps/desktop-egui/src/runtime_settings.rs`（入口命中区、同意/结果面板、像素测试）
- `apps/desktop-egui/Cargo.toml` / `Cargo.lock`（`base64`、`zeroize`、WinHTTP/Crypto 特性）
- `docs/model-bridge-report.md`（本文件）
