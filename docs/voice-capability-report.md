# 本地语音引擎接入报告（Rust 新栈）

> 日期：2026-11-29。范围：把 `native/voice-engine`（.NET 9 `too-voice.exe`）接进
> `apps/desktop-egui`。只改 `apps/desktop-egui/`（新增 `logic/voice.rs` + 设置屏最小接线）
> 与本文档；**未改 .NET/TS/工作流/其他屏幕**，也不需要改 `Cargo.toml`（`uuid`/`serde_json`/
> `windows-sys` 已在依赖图里）。

## 1. 结论

| 项 | 结果 |
|---|---|
| 引擎构建 | ✅ `node scripts/voice-build.mjs` 成功；`native/voice-engine/bin/publish/win-x64/too-voice.exe`（12 个文件，22.9 MB，framework-dependent） |
| 真实引擎启动 | ✅ ready `version=0.1.0`、`arch=x64`；`status` 正常应答 |
| 无模型错误路径 | ✅ `synthesize`/`selftest` 均返回「模型没有放好：models/voice：需要中文语音合成模型（.onnx 和 tokens.txt）」 |
| 协议/状态机/路径单测 | ✅ `logic::voice` 21 passed / 1 ignored（真实引擎用例） |
| 设置屏接线 | ✅ 「设置 → 运行方式」导航第二项「语音与设备」展开真实面板（引擎状态/唤醒开关/最近事件/开始-停止/朗读/打断/模型下载入口） |
| 降级 | ✅ 引擎缺失 → `语音引擎未安装`；模型缺失 → `语音模型未下载` + `去「设置 → 模型」下载`；不 spawn、不建目录、不阻塞主流程 |
| 12 屏像素 | ✅ **全部 12 屏 SHA-256 与改动前逐字节相同**（空闲态零像素变化） |
| `--skia-card` | ✅ **912 / 174,666**（与已接受基线 912 一致，容差 0） |
| `cargo fmt --check` | ✅ 0 diff |
| `cargo check --all-targets` | ✅ 通过（无警告） |
| `cargo build --release` | ✅ 通过 |
| 全量测试 | ✅ 566 passed / 0 failed / 10 ignored（`--test-threads=1`，`TEMP`/`TMP` 指到工作区；见 §7.3） |

## 2. 构建（真实结果）

```powershell
cd 本仓库工作目录
node scripts/voice-build.mjs
# dotnet SDK 9.0.313（本机）
# voice engine -> ...\native\voice-engine\bin\publish\win-x64
```

产物（`native/voice-engine/bin/publish/win-x64/`）：

| 文件 | 字节 |
|---|---:|
| `too-voice.exe` | 156,672 |
| `too-voice.dll` | 1,032,192 |
| `too-voice.deps.json` / `runtimeconfig.json` | 10,177 / 504 |
| `onnxruntime.dll` | 17,799,168 |
| `sherpa-onnx-c-api.dll` / `sherpa-onnx.dll` | 4,294,656 / 53,248 |
| `NAudio.*` / `ICSharpCode.SharpZipLib.dll` | 共约 744 KB |
| 合计 | **12 个文件，22.9 MB** |

脚本按 `scripts/windows-target.mjs` 的 `x64` 规则发布为 **framework-dependent**（不是
self-contained）；运行时需要 `resources/dotnet`（打包态）或系统 .NET 9。`--arch=arm64`
时脚本切到 self-contained，属于脚本既有行为，本次未改。

真实冒烟（手工，stdin 喂 NDJSON）：

```text
{"ready":true,"version":"0.1.0","arch":"x64","models":{"root":"数据目录下的 models","asr":"models/asr：需要 Fun-ASR-Nano ...","vad":"models/vad：需要 silero_vad.onnx","wake":"models/wake：需要唤醒词模型 ...","voice":"models/voice：需要中文语音合成模型 ..."}}
{"id":"s1","ok":true,"models":{...},"listening":false,"device":""}
```

无模型合成/自检（同一真实 exe）：

```text
{"id":"a","ok":false,"error":"模型没有放好：models/voice：需要中文语音合成模型（.onnx 和 tokens.txt）"}
{"id":"c","ok":false,"error":"模型没有放好：models/voice：需要中文语音合成模型（.onnx 和 tokens.txt）"}
```

## 3. NDJSON 协议（与上游对齐）

来源：`packages/ai/too-voice.ts` + `native/voice-engine/Program.cs`。一行一个 JSON 对象，
stdout 是 UTF-8（无 BOM），stderr 追加到 `<root>/engine.log`。

### 3.1 启动

```text
too-voice.exe --root <dataDir>/tuling-voice --models <dataDir>/models [--bundled <resources>/voice/bundled-models]
```

- 环境：`DOTNET_ROOT=<resources>/dotnet` 时同时设 `DOTNET_MULTILEVEL_LOOKUP=0`（与上游
  `too-voice.ts:35` 一致）。
- stdin/stdout/stderr 都是管道；`CREATE_NO_WINDOW`（`windowsHide`）。
- 启动后 20 s 内必须收到 `{"ready":true,…}`（Rust 侧护栏；上游无超时）。
- 模型目录：`models/{asr,voice}` 由引擎使用；Rust 模型清单还有 `tts`，健康检查
  `models/tts` 与 `models/voice` 两者都认。

### 3.2 客户端发送的指令

| op | 字段 | 用途 |
|---|---|---|
| `status` | — | 引擎/模型/监听状态 |
| `listen` | `wake`, `wakeWords`, `microphone`, `remote?`, `noMicrophone?` | 开始识别（唤醒开关即 `wake`） |
| `stop-listening` | — | 停止识别 |
| `synthesize` | `text`（1–1200 字符） | 合成 WAV，返回 `speechId` |
| `pause` | `on` | 应用朗读时暂停/恢复麦克风 |
| `awake` | — | 用户点击/打字时保持对话 |
| `transcribed` | `rid`, `text`/`error` | 回答在线识别事件 |
| `devices` / `selftest` / `extract` / `enroll` | 见 `Program.cs` | 设备、自检、解压、音色（引擎侧既有能力；Rust 桥保留透传 `request`） |

指令统一为 `{"id":"UUID 标识","op":"…",…}`，成功 `{"id","ok":true,…}`，失败
`{"id","ok":false,"error":"中文文案"}`。`VoiceClient::request` 按 id 路由并原样上抛引擎文案。

### 3.3 事件（Rust `VoiceEvent`）

| 线协议 | Rust 变体 | 说明 |
|---|---|---|
| `{"ready":true,…}` | `Ready(ReadyInfo)` | 握手；含 `models` |
| `{"event":"state","state":…}` | `State { state }` | off/sleeping/awake/hearing/thinking |
| `{"event":"wake","keyword":…}` | `Wake { keyword }` | 唤醒词命中 |
| `{"event":"utterance","text":…}` | `AsrFinal { text }` | 整句识别完成 |
| `{"event":"transcribe","rid","path"}` | `Transcribe { rid, path }` | 在线识别请求；调用方回 `transcribed` |
| `{"event":"error","message":…}` | `Fault { message }` | 引擎侧错误 |
| `{"event":"asr-partial",…}` | `AsrPartial { text }` | **宽容分支**；当前 .NET 引擎不推送 |
| `{"event":"tts-audio",…}` / `tts-done` | `TtsAudio` / `TtsDone` | **宽容分支**；当前引擎无流式播放事件 |
| `synthesize` 应答成功 | `TtsAudio` + `TtsDone`（客户端派生） | 写盘 WAV 路径与语音 id |

`TtsAudio`/`TtsDone` 在当前引擎上由 `synthesize` 的 `speechId` 应答派生：先发
`TtsAudio { speech_id, path }`，再发 `TtsDone { speech_id }`。上游协议本身没有播放完成回执，
报告如实记录这一点。

## 4. `VoiceClient`（`apps/desktop-egui/src/logic/voice.rs`）

### 4.1 定位顺序（`VoicePaths::discover`）

1. `TOO_VOICE_EXE`（直接生效，不校验存在性）；
2. 打包态 `<exeDir>/resources/voice-engine/too-voice.exe`（electron-builder
   `extraResources` 的实际布局）；
3. 任务约定的打包态 `<exeDir>/resources/native/voice-engine/too-voice.exe`；
4. `<exeDir>/voice-engine/…`、`<exeDir>/native/voice-engine/…`；
5. 开发态 `<repo>/native/voice-engine/bin/publish/win-x64/too-voice.exe`（arm64 为
   `win-arm64`；exe 在仓库子目录时逐级祖先兜底）。

数据/模型目录：

- `<dataDir>/tuling-voice`（`TOO_VOICE_ROOT` 覆盖；`dataDir` 规则沿用 `models::data_dir()`）；
- `<dataDir>/models`（`TOO_VOICE_MODELS` 覆盖；沿用 `TOO_MODELS_DIR`）；
- bundled：`<exeDir>/resources/voice/bundled-models` / `<repo>/resources/voice/bundled-models`
  （`TOO_VOICE_BUNDLED` 覆盖）；
- .NET：`<exeDir>/resources/dotnet` / `<repo>/.runtime/dotnet`（`TOO_DOTNET_ROOT` 覆盖）；
  找不到时不注入 `DOTNET_ROOT`，交给系统运行时。

路径解析拆成 `exe_candidates` / `for_build` 纯函数，测试不写 `.exe`（避开安全软件的
投放器特征），与 `logic/core.rs` 的做法一致。

### 4.2 进程监督

- `CREATE_NO_WINDOW` + 管道 stdin/stdout/stderr；
- Windows **Job Object**：`CreateJobObjectW` +
  `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` + `AssignProcessToJobObject`；
- reader 线程逐行解析（非法行/未知事件忽略，与上游一致），stderr 追加
  `<root>/engine.log` 并保留最后 8000 字节；
- monitor 线程 50 ms 轮询 `try_wait`；世代号（generation）保证 stop/重启后迟到的旧进程
  退出通知不会污染新进程；
- 正常 `stop()`：关 stdin → 最多等 3 s → `TerminateJobObject`/`kill`；pending 请求以
  「本地语音组件已停止」拒绝；
- 启动超时 20 s；普通请求 30 s；`synthesize` 120 s（Rust 侧护栏，上游无此文案，已单列
  `本地语音组件响应超时，请重试`）。

### 4.3 错误文案

| 场景 | 文案 |
|---|---|
| exe 不存在/起不来 | `缺少本地语音组件`（与 `too-voice.ts:34` 同句；设置屏显示 `语音引擎未安装`） |
| 引擎退出 | `本地语音组件已停止（{code}）`（`too-voice.ts:55` 同模板；无 code 时为 `null`） |
| 引擎 `ok:false` 且无 error | `本地语音处理失败`（`too-voice.ts:44`） |
| 非法语音 id | `无效语音`（`too-voice.ts:30`） |
| 合成文本为空/过长 | `朗读文本为空或过长`（`Program.cs:96`） |
| 启动超时 / 请求超时 | `本地语音组件启动超时` / `本地语音组件响应超时，请重试` |

### 4.4 能力接口

`start` / `request` / `engine_status` / `start_listening(ListenOptions)` /
`stop_listening` / `set_paused` / `keep_awake` / `transcribed` / `synthesize` /
`interrupt` / `stop` / `speech_path` / `take_events` / `snapshot` / `stderr_tail`。
`interrupt()` = `stop-listening` + `pause {on:false}`（引擎侧可做的打断；应用侧的音频播放
仍由上层负责）。

## 5. 模型/引擎缺失的降级

`VoicePaths::health()` 不启动进程、不创建目录，只读文件系统：

| 条件 | 状态文案 | 入口 |
|---|---|---|
| exe 不存在 | `语音引擎未安装` | `请重新安装应用` |
| exe 存在，`models/{asr,vad,wake,tts\|voice}` 缺一 | `语音模型未下载`（详情列出缺的部件） | `去「设置 → 模型」下载` |
| 都齐 | `语音引擎已就绪` | — |

- `models/vad`、`models/wake` 允许用 bundled 目录回退（与引擎 `Models.cs` 一致）；
- TTS 认 `models/tts` 或引擎实际使用的 `models/voice`；
- `VoiceHealth::can_start()` 为 false 时，设置屏不 spawn，只在面板里显示降级文案；
- 面板还明确写「引擎或模型缺失时，文字聊天照常可用」，不把语音准备失败当成主流程失败。

## 6. 设置屏接线与像素复验

### 6.1 接线

- `runtime_settings.rs` 新增 `VoicePanel` 全局只读状态、`interact()`、`draw_voice_panel()`；
- `main.rs` 在既有 `settings_models::interact` 之后调用
  `runtime_settings::interact(ui, current.id)`，并把返回的 `"settings-models"`
  作为屏幕跳转（模型下载入口）；
- 点设置导航第二项「语音与设备」展开面板；空闲态（未展开）**不画任何新像素**；
- 面板内容：
  - 引擎状态行（`语音引擎未安装` / `语音引擎：未启动/启动中…/运行中/出错`）；
  - 模型状态行（`语音模型未下载：…` / `语音模型：已就绪`）；
  - 唤醒词开关（真实 `listen.wake`，重新 `listen` 生效；本次运行内保存）；
  - `开始监听`/`停止监听`、`朗读测试`（真实 `synthesize`）、`打断`；
  - 最近事件（`wake`/`utterance`/`state`/`error` 等经 `display_text()` 中文化）；
  - `关闭` 与 `去「设置 → 模型」下载`（跳转）；
- `on_exit` 调 `runtime_settings::shutdown_voice()` 正常停引擎；Job Object 兜底进程退出。

### 6.2 12 屏像素（改动前后 SHA-256）

验收命令（release，`SKIA_BINARIES_URL` 本地缓存）：

```powershell
# SKIA_BINARIES_URL：运行环境预置为本地 skia-binaries 缓存（file:// URL）
cargo build --release
.\target\release\too-desktop-egui.exe --skia-screen out\voice-final\<id>.png --screen <id>
```

| 屏幕 | SHA-256（改动前后相同） |
|---|---|
| chat | `FE02E6C4BC162F9DD3423A359F75289455733C899438D42AE5F759A99F0EFC43` |
| wardrobe | `AD805932297A7766D8BF67F5A266D6CA4B82958586C8421ACF024D4EDD81326C` |
| show-editor | `13775FC1FC345358AA5268215645AE5C9CA71DF57168B19938E63503D6BAD782` |
| creation-canvas | `65C585DE855B8AB297BBAEF3905EDC3AC43C09334571C64675E399AAF01C0FA2` |
| settings-models | `E7E40ADFA2D31CEE22C4CED9DFF4C39D4DE092DC5F63264E148C32180BA7DF63` |
| settings-runtime | `6532ACDEFE1C7D158861E81DF10A3C0DE678A61FE58F40248595D665307FC690` |
| wizard | `784FA03893737FD08471C744FA287D82749F7066F881668D124426B48D2D919A` |
| floating-ball | `D2967CF7089839B064EA10A38CDC53F678006AA2BDF7926B20662040E29376F7` |
| rps | `2997C14EE51B3B130E42882BFE5576FE80C918094C7F8A7F2C29D7D62947CE9A` |
| music-mode | `134E7E4DC1A3AF93BB03F842629D51E64033EE4EE4D7E7C6B56F7A142583A99C` |
| wallpaper-library | `24C7AFA10AB76D5EFD6F2926A5F39179870491595B1CA9D60D5228AE93135AB0` |
| task-center | `95C812F0086CEEA2863776E40F05F98C68FFA1AE33497CA4C602A3D5C974FA45` |

`--skia-card`：

```text
[skia-card] 尺寸 2000x1250；验证像素 174666；差异 912（容差 0）
skia-card OK（基线内）: 差异 912 ≤ 已接受基线 912
```

GPU：NVIDIA GeForce RTX 4070 Ti SUPER / GL 4.6.0。12 屏离屏输出逐字节相同，说明
语音面板的空闲路径没有进入绘制；设置屏面板展开态另有人工快照
`apps/desktop-egui/out/voice-panel-missing.png`、`voice-panel-ready.png`（见 §7.2）。

## 7. 测试

### 7.1 默认不 spawn

`logic/voice.rs` 的 `start()` 在 `cfg(test)` 下要求 `TOO_TEST_SPAWN_VOICE=1`，否则直接
返回「缺少本地语音组件」。默认 `cargo test` 不会启动 `too-voice.exe`；测试也不创建
`.exe` 文件（避免被杀软当成投放器）。

`logic::voice`（`cargo test --lib logic::voice`）：

```text
running 22 tests
test result: ok. 21 passed; 0 failed; 1 ignored
```

覆盖：ready/models 解析、全部事件、噪声、ok/error 应答、请求行 UTF-8、路径候选/覆盖、
speech UUID、health 三态与 bundled、错误文案、状态机（ready/事件/应答/意外退出/主动停止）、
合成文本校验、超时模板。

`runtime_settings::tests` 新增：文案逐字、空闲态像素等价、面板展开/四种状态光栅渲染、
引擎/模型状态行、截断；`render_voice_panel_snapshot` 为 `#[ignore]` 人工快照。

### 7.2 真实引擎（`#[ignore]`）

```powershell
cargo test --lib logic::voice::tests::real_engine_ready_and_no_model_errors -- `
  --ignored --exact --test-threads=1 --nocapture
```

结果：**1 passed，0.21 s**。实际启动 dev publish 的 `too-voice.exe`，断言：

- `start()` 收到 ready（`arch` 有值）；
- 空模型目录下 `ready.models` 报告全部缺失；
- `status` 应答 `listening=false` 且模型缺失；
- `synthesize("你好")` 报错包含 `模型没有放好`；
- `selftest` 同样报错；
- `stop()` 后状态为 `Stopped`。

无模型时 `selftest` 的真实错误与手工冒烟一致：
`模型没有放好：models/voice：需要中文语音合成模型（.onnx 和 tokens.txt）`。

### 7.3 全量测试

```text
cargo test -- --test-threads=1
# 566 passed; 0 failed; 10 ignored
```

- 首轮直接并行运行时有 8 个**既有** `logic::lively` 用例因 `std::env::temp_dir()` 在
  `%TEMP%` 下 `create_dir_all` 返回 `PermissionDenied` 失败（DSH 沙箱/安全软件环境，
  与本次语音改动无关）。
- 把 `TEMP`/`TMP` 指到工作区（`apps/desktop-egui/out/test-temp`）后并行全量通过一次；
  另一次并行运行出现既有 `logic::api::tests::body_limit_is_exactly_64_kibibytes` 的
  时序抖动（408 vs 200），该用例单独重跑通过，串行全量也通过。最终证据取串行全量
  （`out/voice-final/full-test-serial.log`）。
- 本次没有遇到本机安全软件拦截测试二进制，因此未使用 `CARGO_TARGET_DIR` +
  `CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=1` 的兜底；真实引擎用例在同一环境下
  直接运行成功。
- `cargo fmt --check`：0 diff；`cargo check --all-targets`：通过、无警告；
  `cargo build --release`：通过（43.24 s）。

## 8. 遗留与限制

1. **没有真实模型**：本机 `models/{asr,vad,wake,tts,voice}` 均无模型文件，只验证了
   ready/status/无模型报错路径；唤醒词、ASR、TTS 的正向音频链路需要下载模型后手测。
2. **协议差异**：.NET 引擎没有 `asr-partial`、流式 `tts-audio`/`tts-done`/播放完成回执；
   这些变体是宽容解析/由 `synthesize` 应答派生。未来引擎升级可直接接入，无需改 UI。
3. **开关持久化**：唤醒词开关目前只保存在本次运行内；上游的 `useWake`/`wakeWords` 在
   `data/tuling/settings.json`（逐角色），本次做的是设置族“最小接线”，未写回该文件。
   唤醒词编辑（2–8 个汉字、最多 8 个）也留在后续设置屏。
4. **面板入口**：现有 12 屏里没有独立的「语音与设备」屏，面板挂在「设置 → 运行方式」
   导航第二项上；这是为了满足“空闲态像素零变化”的折中。后续若新增第 13 屏，可把
   `VoicePanel` 迁到独立屏而不改 `logic::voice`。
5. **进程生命周期**：停止监听后引擎进程保留（便于再次开始）；应用退出时 `on_exit` 主动
   stop，Job Object 再做级联兜底。若宿主被强杀，Job 的 `KILL_ON_JOB_CLOSE` 负责清理。
6. **本机安全软件/沙箱**：默认全量测试需要可写的 `TEMP`；CI 若同样限制，请沿用
   `TEMP`/`TMP` 指到工作区，或使用任务说明里的 `CARGO_TARGET_DIR` 新目录兜底。

## 9. 变更文件

| 文件 | 变更 |
|---|---|
| `apps/desktop-egui/src/logic/voice.rs` | **新增**：路径/健康检查/`VoiceClient`/NDJSON 解析/Job Object/事件与状态机/测试 |
| `apps/desktop-egui/src/logic/mod.rs` | 注册 `pub mod voice;` |
| `apps/desktop-egui/src/runtime_settings.rs` | 「语音与设备」设置面板（真实状态/开关/最近事件/按钮/模型入口）+ 像素与状态测试 |
| `apps/desktop-egui/src/main.rs` | 交互模式调用语音面板 `interact`、模型屏跳转、退出停引擎 |
| `docs/voice-capability-report.md` | 本报告 |

未改：`native/voice-engine/**`（.NET 源码）、`packages/**`、`scripts/**`、工作流、其他屏幕绘制。

> **时效说明**：本报告完成于 `cfcea34`；其后 CI 修复（ffmpeg 定位/跳过）与复审 P1 修复（单实例按 PID、下载 Job+退出清理、托盘自检重试、跳过已完成行）已合入，最终全仓测试与像素以最新提交的验证记录为准。






> **版本更新（0.1.7）**：本报告 §1 记录的 framework-dependent 与「需要 resources/dotnet 或系统 .NET 9」为 0.1.6 阶段状态；0.1.7 已改为 **self-contained 发布**（运行时随 `resources/voice-engine/`，无需系统 .NET），以当前代码与 `docs/upstream-bundle-report.md` 文末修复节为准。
