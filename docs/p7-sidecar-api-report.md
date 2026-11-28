# P7 助手侧车客户端 + 本机 HTTP API + 诊断（交付报告）

日期：2026-11-28。工作目录：`apps/desktop-egui`（Windows 11，x86_64-pc-windows-msvc）。
范围：`docs/rust-port-plan.md` §P7 的**传输层与状态层**：Node 侧车客户端、本机 HTTP API、
结构化诊断、`assistant.*` / `api.*` / `diagnostics.*` 命令接线。**不改屏幕绘制、不改 TS、
不改工作流、不改 too-core**。

## 1. 结论

| 交付物 | 状态 |
|---|---|
| `logic/sidecar.rs`：定位 `.runtime/node/node.exe` + `out/main/agent-host.js`、真实 Node IPC 传输入门、20 s 握手/版本校验、请求 id/超时、事件转发、`Drop` 终止 | ✅ |
| `logic/api.rs`：`std::net::TcpListener` 随机端口、`local-api.json`（token + ACL 收窄）、`POST /v1/commands` 全部契约语义 | ✅ |
| `logic/diagnostics.rs`：逐行 JSON、级别/scope/details、2 MiB 轮转、脱敏、诊断报告 | ✅ |
| 命令接线：`assistant.status/start/request/cancel/close/events`、`api.start/status`、`diagnostics.log/report`；API 命令泵；失败写诊断 | ✅ |
| 测试：默认不 spawn；真实 Pi 宿主 `#[ignore]`（缺环境跳过）；真实 IPC 传输 `#[ignore]`（本机可跑） | ✅ |
| `cargo fmt --check` + 全树 `cargo test` | ✅（见 §6） |
| 像素基线 `--skia-card` 912 与 10 屏 | ✅（见 §7） |

**没有把 AgentService（任务账本/队列/模型桥/工具回执）搬进 Rust**：P7 交付的是传输与状态
契约，Pi 会话与任务编排仍在 Node。`docs/rust-port-plan.md` §P7 的其余项按「遗留」记录。

## 2. 传输：与 TS `AgentClient` 的逐字段对齐

TS 用 `child_process.spawn(node, [host], { stdio: ['ignore','ignore','pipe','ipc'] })`
建立 Node IPC。Rust 不能复用 Node 的 `ChildProcess`，因此实现同一条线协议。
帧格式证据：libuv `src/win/pipe.c` 的 `uv__ipc_frame_header_t` 与 IPC 读分支
（<https://github.com/libuv/libuv/blob/v1.x/src/win/pipe.c>）；JSON 序列化证据：
`lib/internal/child_process/serialization.js` 的 `json.writeChannelMessage`
（<https://github.com/nodejs/node/blob/v24.19.0/lib/internal/child_process/serialization.js>）。

| 层 | TS | Rust |
|---|---|---|
| 进程 | `spawn(node, [host], cwd=root, env=childEnvironment()+覆盖, CREATE_NO_WINDOW)` | 同名/同参数；`CREATE_NO_WINDOW`；环境白名单逐键相同（`PATH` 前插 Node 目录、`TOO_AGENT_ROOT`/`PI_CODING_AGENT_DIR`/`HOME`/`USERPROFILE`/`APPDATA`/`LOCALAPPDATA`、`npm_config_cache`、代理清空、`OTEL_SDK_DISABLED=true`、`NODE_OPTIONS=''`、`NO_PROXY=localhost,127.0.0.1,::1`） |
| 通道 | libuv 创建 `ipc=1` 命名管道，父进程侧为 IOCP | Windows 双工命名管道；子端句柄作为 stdout，`NODE_CHANNEL_FD=1`、`NODE_CHANNEL_SERIALIZATION_MODE=json`；客户端句柄必须 `FILE_FLAG_OVERLAPPED`（否则 libuv 断言 `UV_HANDLE_NON_OVERLAPPED_PIPE`） |
| 帧 | libuv 自动处理 | Windows 上 libuv 的 `ipc=1` 管道每帧 16 字节头 `uv__ipc_frame_header_t`：`[flags u32][reserved u32][data_length u32][reserved2 u32]`，`flags=0x01` 表示有数据；正文 = `JSON.stringify(message)+'\n'`（`internal/child_process/serialization.js` 的 `json` 模式）。Rust 完整编码/解码并拒绝句柄传递帧 |
| 读 | libuv IOCP | 服务端句柄保持同步；读线程用 `PeekNamedPipe` 轮询（≤5 ms）+ 小步 `ReadFile`，**不挂起阻塞读**，否则同步命名管道会阻塞同句柄的写线程（本次实测修复点） |
| 请求 | `{v:1,id,type,sessionId,taskId?,data?}`，id 为 uuid v4 | 同字段、同缺省省略；type ∈ `control` / `native-tool` / `run` / `history` / `steer` / `fork` |
| 取消 | `{v:1,id,taskId,sessionId,type:'cancel'}`，只发不等回复 | 同 |
| 回复/事件 | `hostMessageSchema` strict；reply 按 id 解析；其他转发 `onMessage` | 同 strict 校验（v=1、uuid、11 种 type、error ≤ 2000、24 MiB UTF-16 上限）；ready 用于握手、reply 完成请求，其余进入有界事件队列（1024，丢最旧） |
| 握手 | 20 s 内 `ready`；`data.node`/`data.pi` 与 `config/agent-runtime.json` 严格相等 | 同；配置编译期内嵌（`include_str!`，不新增运行期文件依赖） |
| 失败文案 | 「助手运行组件缺失…」「助手进程启动失败…」「助手进程未就绪…」「版本不匹配…」「意外退出…」「中断…」「助手已关闭」 | 逐字相同；业务失败（`message.error`）原样透传 |
| 诊断 | `diagnostic({stage:'spawn'|'initialize'|'process-exit', code, signal, startup})` | 同阶段字段写入 `DiagnosticLog`；ready 前保留 stderr 最后 8000 字符，ready 后清空不再保留 |
| 关停 | `disconnect()` → 最多 3 s → `kill()` | `DisconnectNamedPipe`（宿主 `disconnect` 后自行退出，实测 ~20 ms）→ 最多 3 s → `TerminateJobObject`/`Child::kill`；`Drop` 兜底 |
| 级联 | 无（Electron 进程自行管理） | Job Object + `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`；加入失败记录 warn 并退化为直接结束（不阻止启动） |

补充：Rust 侧新增**单请求超时**（默认 10 分钟，`assistant.request.timeoutMs` 可覆盖）。
TS 只有 20 s 握手超时；Rust 加这条护栏避免 UI 停泵时命令线程永久挂起。

## 3. `logic/sidecar.rs`

- 路径解析：`TOO_AGENT_NODE`/`TOO_AGENT_HOST` → 打包布局 `<exeDir>/resources/{node/node.exe,agent/agent-host.js}`、
  `<exeDir>/{node,agent}` → 开发布局 `<repo>/.runtime/node/node.exe`（arm64 先 `.runtime/node-arm64`）、
  `<repo>/out/main/agent-host.js`。缺失时错误文案与 TS 逐字一致，状态里给出实际路径与缺失清单。
- 请求：uuid v4、pending 表、超时清理、EOF/关闭时按 TS 语义拒绝（关闭 →「助手已关闭」，崩溃 →「中断」）。
- 事件：`assistant.events` 取走；`ready`/`reply` 不进队列；未知/非法消息立即终止宿主（与 TS `child.kill()` 一致）。
- 观察者：`SidecarObserver` 由 `Application` 注入 `DiagnosticLog`，记录准备启动、ready(pid/node/pi)、
  启动失败（含 stderr）、版本不匹配、协议失败、意外退出(code/stage)、正常关闭。
- 启动失败清理用 `abort()`（不标记主动关闭），这样监视线程仍能记录退出码/stderr，避免把启动崩溃误报为「已关闭」。
- 测试不 spawn：18 个单测用假行流覆盖帧编解码、strict 解析、握手/版本不匹配、缺失组件、请求字段、
  host 错误映射、超时、事件队列上限、EOF/中断、取消、协议失败终止、启动超时、路径候选。

## 4. `logic/api.rs`

- 只监听 `127.0.0.1` 随机端口；`local-api.json` 字段顺序/2 空格缩进/无结尾换行与
  `JSON.stringify({endpoint,token,protocol:1},null,2)` 相同。
- token：64 位小写十六进制（等价 `randomBytes(32).toString('hex')`）；等长常量时间比较。
- **权限收窄**：写文件后设置 DACL = 当前用户单个 ACE + `PROTECTED_DACL`（不继承），
  并提供 `token_file_secured()` 读回校验；失败不阻止启动（TS 写普通文件），状态里报告
  `tokenFileSecured=false`。本机 NTFS 实测为 `true`。
- 请求处理顺序与 TS 一致：`Origin` 或 token 不符 → 401；方法/路径 → 404；读正文；信封 strict
  （`v=1`、uuid requestId、command 对象）；GUI-only 名单（按原始 `command.type` 前缀/精确名，
  含 Rust 扩展 `api.*`/`diagnostics.*`）→ 403；去重（先清 5 分钟外，再重复 409，再 >10000 429）；
  入队等 `Application` 执行 → 200。
- 正文上限 65536 字节（恰好 65536 接受、65537 返回 400 `invalid_request`）；请求头/正文 10 s 读取超时
  （返回 408 JSON 错误体，Node 为 408）；单连接一次请求（`Connection: close`）。
- 响应：`{v, requestId, ok, data?, error?, code?}`；业务失败仍是 HTTP 200（与 `api.ts:25` 一致）。
- **执行模型**：HTTP 线程只入队；`Application::api_pump()` 在 UI 节拍里出队并 `handle()`。
  这样 `Store` 仍单写者，HTTP 线程从不直接碰 `Application`。等待上限 `command_timeout`
  （默认 10 分钟；TS 无），超时返回 503 `busy`；停泵/退出返回 503 `closing`。
- 明确的边界（写入报告与 `api.status`）：不支持 `Transfer-Encoding: chunked`（400）；
  未移植的契约命令（如 `wallpaper.*`）由 `Command::from_json` 返回 400；这两点见 §8。
- 11 个单测：JSON 形状/ACL、401/Origin、404、200/409、403 名单、400 信封、64 KiB 边界、429、
  408、503 命令超时、业务错误 200、关闭后端口不可连。

## 5. `logic/diagnostics.rs`

- 逐行 JSON，键序 `at` → `level` → `scope` → `message` → `details?`；`at` 为
  `Date#toISOString` 等价（含毫秒 Z）。
- 级别 `info/warn/error`；`exception()` 把错误写成 `{name,message}`（Rust 无 `stack`，报告里注明）。
- 轮转：≥2 MiB 改名 `too-desktop.previous.log`，只留一代；`DiagnosticOptions::rotate=false`
  可关闭（桌面宿主只追加语义）。并发写（侧车线程 + UI）按行加锁。
- 脱敏：数据根 → `%DATA%`、Lively 配置 → `%LIVELY_PROFILE%`、`USERPROFILE` → `%USERPROFILE%`、
  额外路径 → `%APP_PATH_n%`（大小写不敏感、`\` 与 `/` 两种形式）；Bearer 值、
  `token`/`authorization` 值、独立 64 位十六进制值 → `[已脱敏…]`。
  **比 TS 多做一步**：先脱敏 message/details 字符串再序列化，避免 Windows 路径被 JSON 转义成
  `C:\\...` 后漏替换（TS 只在整行字符串上替换，这是一个真实漏点）。
- 报告 `diagnostic-latest.txt`：版本、时间、运行环境、当前状态（桌面/壁纸/素材/草稿/发布）、
  最近日志尾部 64000 字符、Lively 最新 `logs/*.txt` 32000 字符、ComfyUI `generation/logs/comfyui.log` 32000 字符。
  TS 报告里的 `health`/`localAI`/`event`/`generation` 字段在 Rust `Snapshot` 中尚不存在，报告不伪造；
  新增字段以 Rust `Snapshot` 为准。
- 9 个单测：ISO 格式、键序、路径/token/64 位值脱敏、2 MiB 轮转一代、`rotate=false`、异常对象、
  报告章节与脱敏、tail 边界、构造时轮转。

## 6. 命令接线

新增命令（GUI 调用；本机 API 中均 403）：

| 命令 | 语义 |
|---|---|
| `assistant.status` | 不 spawn；`available/running/pid/node/pi/pending/events/lastError/lastCode/nodePath/hostPath/root` |
| `assistant.start` | 幂等启动 + 20 s 握手 + 版本校验，返回 `{ready,status}` |
| `assistant.request` | `{type,sessionId,taskId?,data?,timeoutMs?}` → 宿主请求；超时/非法参数为 `invalid_request`/`timeout` |
| `assistant.cancel` | 只发 `cancel`，返回 `{cancelled}` |
| `assistant.close` | 优雅关闭并返回状态 |
| `assistant.events` | 取走最多 1000 条宿主事件，返回 `{events,remaining}` |
| `api.start` | 启动本机 API（幂等），返回 endpoint/port/protocol/status |
| `api.status` | 未启动 `{running:false,protocol:1}`；运行中返回完整 `ApiStatus` |
| `diagnostics.log` | GUI 写一条结构化诊断（scope ≤100 字、message ≤4000 字、details ≤16 KiB） |
| `diagnostics.report` | 生成报告并落盘，返回 `{report,characters}` |

写入点：命令失败（warn，含 code/错误文案）、API 启动/失败、侧车全生命周期/协议失败/退出、
诊断命令本身。`diagnostics.report` 生成后追加一条 `诊断报告已生成`。

## 7. 测试与验收

### 7.1 默认 `cargo test`（不 spawn、不开窗）

全树（debug，串行 cargo）：

- lib **480 tests = 475 passed / 5 ignored / 0 failed**；bin 2 passed；doc-tests 0。
- 集成：p5a_archive 8、p5a_golden 1、p5b_generation 3、p6_characters 3、p6_chat 3、p6_memory 4、
  **p7_sidecar_api 2 passed / 2 ignored**；assets/media 13 ignored。
- **P7 新增 40 个默认用例**：`logic::sidecar` 18、`logic::api` 11、`logic::diagnostics` 9、
  集成 2（Application 接线 + 独立 API listener 状态）。
- `cargo fmt --check`：0 diff；无编译 warning。

### 7.2 `#[ignore]` 真实链路

- `real_ipc_transport_with_minimal_host`：真实 `.runtime/node/node.exe` + 最小 Node IPC 宿主，
  验证命名管道/帧/请求/回复/取消/`disconnect` 优雅关闭。本机实测通过，**关闭 14–20 ms**。
- `real_pi_host_handshake_control_and_close`：真实 Pi 宿主（`out/main/agent-host.js`）。
  缺失 `.runtime/node` / 宿主 JS 或 Pi 依赖树不可导入时打印跳过。本机当前
  `node_modules/@earendil-works` 缺 `pi-tui`（`ERR_MODULE_NOT_FOUND`），按环境跳过；
  回到完整依赖的机器运行：
  `cargo test --test p7_sidecar_api real_pi_host -- --ignored --nocapture`。

### 7.3 像素基线（未改绘制）

仅新增 logic 模块与命令，`screens.rs`/`skia_painter`/`theme.rs` 未改。release 实测：

| 检查 | 结果 |
|---|---|
| `--skia-card` | 差异 **912** / 174,666（容差 0；工具按设计 exit 1）；渲染 285.7 ms；与 P6 基线逐项相同 |
| `--skia-screen chat` | 5,529 / 2,500,000 = 0.2212% PASS |
| `--skia-screen wardrobe` | 4,055 / 2,500,000 = 0.1622% PASS |
| `--skia-screen show-editor` | 12,773 / 2,500,000 = 0.5109% PASS |
| `--skia-screen creation-canvas` | 9,485 / 2,500,000 = 0.3794% PASS |
| `--skia-screen settings-models` | 4,711 / 2,500,000 = 0.1884% PASS |
| `--skia-screen settings-runtime` | 3,943 / 2,500,000 = 0.1577% PASS |
| `--skia-screen wizard` | 2,603 / 2,500,000 = 0.1041% PASS |
| `--skia-screen floating-ball` | 2,095 / 2,500,000 = 0.0838% PASS |
| `--skia-screen rps` | 4,508 / 2,500,000 = 0.1803% PASS |
| `--skia-screen music-mode` | 4,270 / 2,500,000 = 0.1708% PASS |

产物与日志：`apps/desktop-egui/out/p7-verify/`（10 屏 + card 的 PNG/热力图与 `*.log`）。
与 P6 报告 §6.3 的逐项数字完全相同。

## 8. 复现

```powershell
cd apps\desktop-egui
$env:SKIA_BINARIES_URL = 'file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
$tmp = Join-Path (Get-Location) 'target\test-tmp'; New-Item -ItemType Directory -Force $tmp | Out-Null
$env:TMP = $tmp; $env:TEMP = $tmp

cargo fmt --check
cargo test

# 真实 IPC 传输（需要 .runtime/node）
cargo test --test p7_sidecar_api real_ipc_transport -- --ignored --nocapture

# 真实 Pi 宿主（需要 .runtime/node、out/main/agent-host.js、Pi 依赖树）
cargo test --test p7_sidecar_api real_pi_host -- --ignored --nocapture

# 像素
cargo build --release
.\target\release\too-desktop-egui.exe --skia-card out\p7-verify\skia-card.png
foreach ($screen in 'chat','wardrobe','show-editor','creation-canvas','settings-models','settings-runtime','wizard','floating-ball','rps','music-mode') {
  .\target\release\too-desktop-egui.exe --skia-screen "out\p7-verify\$screen.png" --screen $screen
}
```

## 9. 遗留与边界（按优先级）

1. **AgentService 未移植**：`assistant.submit/list/retry/queue/answer/fork/import/files/...`
   需要任务账本（schema2）、模型桥、工具回执、PDF 文件服务与 `assistant.sqlite`；这些仍在 Node。
   当前 Rust 只提供传输层 `assistant.request`（GUI-only），不冒充完整助手 UI 能力。
2. **`character.draft/appearance/image/generation` 仍 `unavailable`**：它们需要 AgentService/生图/
   生成队列；P7 只把侧车通道接通，替换文案留到任务编排层。
3. **本机 API 命令子集**：`Application` 目前支持 `snapshot`、`draft.save/delete`、`event.publish`（及
   P6/P7 命令）；文档中的 `wallpaper.*`、`event.trigger/cancel` 等尚未进 Rust 命令表，API 会返回
   400 `invalid_request`。GUI-only 名单已按 TS 名单先判（`assets.import`/`app.*` → 403）。
4. **分块请求体**：Rust API 不支持 `Transfer-Encoding: chunked`（明确 400），本机客户端按
   `Content-Length` 发送；Node 版本支持分块。
5. **诊断报告字段**：Rust `Snapshot` 还没有 `health`/`localAI`/`event`/`generation` 汇总；报告按现有
   字段生成，不写伪造值。
6. **打包/更新器**：Pi 作为按需下载组件、体积门禁、SHA 校验、回滚不在本任务；本任务只保证
   `.runtime/node` 与打包布局的路径解析。
7. **真实 Pi 宿主验证**：本机缺 `@earendil-works/pi-tui`，测试按环境跳过；需在完整安装的机器上跑
   一次 `#[ignore]` 用例并留证据。
