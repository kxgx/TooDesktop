# P8 助手执行能力接入（AgentService → Pi 侧车 → 桌面运行器）交付报告

日期：2026-11-29。工作目录：`C:\Users\26959\文档\部署测试\TooDesktop-Rust`（Windows 11，
`apps/desktop-egui`，x86_64-pc-windows-msvc）。范围：**只改 `apps/desktop-egui/` 与
`docs/`**；未改 TS、工作流、其它屏的静态绘制。

## 1. 结论

| 交付物 | 状态 |
|---|---|
| `logic/agent_service.rs`：定位 `out/main/agent-host.js` + `.runtime/node`（打包态 `resources/agent/` + `resources/node/`）、spawn（`CREATE_NO_WINDOW` + Job Object，P7 已有）、libuv 握手、后台线程发 `run`、事件泵/流式正文/history 合并 | ✅ |
| 工具调用分发：上游聊天页工具清单 → `DesktopPort`（`logic::store` + `logic::playback`）、Pi 原生工具经 `native-tool` RPC 回宿主、其余按上游缺失端口中文文案拒绝；结果按 `{content,details}` 回传侧车 | ✅ |
| 「TA 能做多少事」三档：`只聊天` / `每次先问我` / `放手做`；`每次先问我` 对 `game_launch/wallpaper_apply/write/edit/powershell/bash` 弹「可以让我{label}吗？」（好的/不要），拒绝是正常工具结果 | ✅ |
| 聊天屏接线：点击输入框聚焦、Enter 发送、Shift+Enter 换行、IME 文本、发送/打断、流式气泡、工具进度（「正在更换桌面壁纸…」/「已放到桌面」）、确认卡片、权限菜单 | ✅ |
| 降级：组件缺失 →「助手组件未就绪」横条（不阻塞）；无在线模型 → 不 spawn、上游「还没有放好对话模型…」文案；构造/状态查询零 spawn | ✅ |
| 测试：默认不 spawn 的协议/帧/事件/白名单/权限/路径/文件用例 **42** 个；`#[ignore]` 真实 Node 链路（最小 IPC 宿主：握手 + run + text + tool + history）**通过**；真实 Pi 宿主因依赖树缺失按环境跳过 | ✅ |
| `cargo fmt --check` / `cargo check --all-targets`（0 warning） / `--skia-card` 912 / 12 屏基线 | ✅（见 §8） |

**没有把在线模型路由搬进 Rust**：Rust 分支没有 HTTPS 客户端/ApiKey 存储（与 README 的
DPAPI 遗留一致），所以 `ModelBridge` 默认实现返回上游「还不能聊天」文案；聊天页在
**没有模型时不启动 Node**。真实模型桥是可注入的 trait，一旦接入在线模型，现有 `run` /
`text` / `tool` / `confirm` 链路即可直接使用（`#[ignore]` 最短宿主用例证明了这一点）。

## 2. 上游依据与一处命名说明

本仓库实际的上游文件与任务描述有差异，**以实际清单为准**（只读核对，未改一行）：

- 没有 `apps/desktop/main/agent.ts`；聊天页用的 AgentService 组装在
  `apps/desktop/main/index.ts:506`（`new AgentService(join(dataDir,'tuling','agent'), …)`），
  编排在 `packages/agent/service.ts`，宿主在 `packages/agent/host.ts`，工具表在
  `packages/agent/tools.ts`；
- 「TA 能做多少事」的三档定义在 `packages/contracts/tuling.ts:74-79`，权限/确认规则在
  `packages/core/tuling-chat.ts:43-44,157-183`，确认卡片在
  `apps/desktop/renderer/src/tuling-permission.tsx:61-68`；
- 上游聊天页工具清单是 `tuling-chat.ts:159-163`（`play_action` + 14 个桌面/文件工具），
  **没有**通用的「打开任意程序 / 桌面图标 / 窗口操作」工具；本报告按这份真实清单分发。
  「打开程序」在聊天页对应 `game_launch`（游戏名单，Rust 无游戏配置 → 上游文案拒绝），
  「打开/编辑文件」对应 Pi 原生 `read/write/edit` 与聊天成果 `file_write/file_read`。

## 3. 架构

```text
聊天屏 chat_live.rs（输入/流式/确认/权限）
   │ 每帧泵 + 动作
   ▼
AgentService (logic/agent_service.rs)
   ├─ AgentHost trait ── 生产 = SidecarClient（P7：命名管道 + libuv 16 字节帧）
   │                         ├─ start(): ready 握手（20 s，版本校验）
   │                         ├─ request('run'): 后台线程发出，UI 不阻塞
   │                         ├─ reply()/send_delta(): 应答宿主 model/tool/extension-ui
   │                         └─ take_events(): text/tool/user/phase/tool-error/extension-*
   ├─ ModelBridge trait ── 默认 UnconfiguredModel（不 spawn）；可注入真实在线模型
   ├─ 权限门 PermissionDecision（Chat/Confirm/Full）
   ├─ DesktopPort trait ── 生产 = StoreDesktop（Store + PlaybackController）
   │                         ├─ desktop_status（Store 壁纸设置 + 主屏兜底）
   │                         ├─ assets_search（logic::assets::AssetService 名称匹配，排除音频）
   │                         ├─ wallpaper_apply（settings → play → 回读校验）
   │                         └─ generation_status（空列表，不伪造）
   └─ AgentFiles（<agent>/files/<session>/ 成果文件，索引 + 版本）
```

线程/生命周期：

- 构造 `AgentService`/`AgentRuntime` **不启动进程**；`status()` 只做路径解析；
- 真正发送且模型可用时：后台线程 `host.start()` + `host.request('run')`，主界面每帧
  `pump()`；`reply` 只用于应答宿主的反向 RPC，与 `run` 的最终回复互不阻塞；
- 退出 `AgentRuntime::close()` → `DisconnectNamedPipe`（宿主自行退出，最多 3 s）→
  Job Object 级联终止（P7 既有）；
- 崩溃：宿主意外退出时本轮按「中断」失败，**下一次发送**才重新 `start()`，连续最多 3 次
  （一轮成功即清零）；不重放已发出的工具操作
  （`crash_restart_is_limited_and_does_not_replay`）。

## 4. 协议

复用 P7 的线协议与帧格式（libuv `ipc=1` 管道：`[flags u32][reserved u32][len u32][reserved2 u32]`
+ `JSON.stringify(message)+'\n'`）。P8 只新增**下行应答**：

| 方向 | 消息 | 用途 |
|---|---|---|
| 宿主 → Rust | `model`（id + `AIChatRequest`） | 模型请求；Rust 回 `delta`* + `reply` |
| 宿主 → Rust | `tool`（id + `{toolCallId,name,args}`） | 工具请求；Rust 回 `reply`（`{content,details}` 或 error） |
| 宿主 → Rust | `extension-ui` | 当前无扩展 UI，回 error「扩展输入已取消」 |
| 宿主 → Rust | `model-cancel` | 同步模型桥无法中断，回 error 释放宿主等待 |
| Rust → 宿主 | `reply`（`{v:1,id,type:'reply',data?|error?}`） | 新增 `SidecarClient::reply` |
| Rust → 宿主 | `delta`（`{v:1,id,type:'delta',data:'…'}`） | 新增 `SidecarClient::send_delta` |

`reply_line` / `delta_line` 的单测逐字段校验（`v/id/type/data/error`，error 截断 2000 字），
宿主 `hostMessageSchema` 的 strict 校验保持不变。

## 5. 工具分发与「TA 能做多少事」

### 5.1 三档权限（`contracts/tuling.ts:74-79` 逐字）

| 档位 | 名称 | 提示 | 工具 | 会改动电脑的工具 |
|---|---|---|---|---|
| `chat` | 只聊天 | 只陪你聊天，不碰电脑 | 仅 `play_action`（没有动作时为空） | 拒绝：`本次会话未启用此工具` |
| `confirm` | 每次先问我 | 换壁纸、开游戏、整理文件前先问你 | `play_action` + 14 个桌面/文件工具 | 先挂起，聊天屏弹确认卡片 |
| `full` | 放手做 | 按你的话直接去做，不再询问 | 同上 | 直接执行 |

`confirm` 的确认集合与上游 `actingTools` 逐字一致：
`game_launch / wallpaper_apply / write / edit / powershell / bash`。
卡片标题 `可以让我{label}吗？`（`tuling-permission.tsx:65`），按钮 `不要` / `好的`；
拒绝时回给模型的是上游原文：

> 用户没有同意这个操作，已经取消。不要再试，直接告诉用户你没有做。

### 5.2 工具 → 执行层映射

| 工具（上游 label） | Rust 执行 | 失败/降级文案 |
|---|---|---|
| `desktop_status`（查看桌面状态） | `StoreDesktop::status` | `桌面组件不可用，请使用完整版本` |
| `assets_search`（查找本地素材） | `logic::assets::AssetService` 素材按名称匹配（排除音频，≤24） | 同上 |
| `wallpaper_apply`（更换桌面壁纸） | settings（layout/fit/display/assignments）→ `PlaybackController::play` → 回读校验 | `壁纸设置未取得预期回读，请核对桌面` / Lively 错误原样 |
| `generation_status`（查看生成任务） | 空任务列表（Rust 生成运行时未暴露列表） | `最近的视频任务：没有正在进行的任务。` |
| `read/write/edit/grep/find/ls/powershell/bash` | 经 `native-tool` RPC 回宿主自己的 Pi 原生工具 | 宿主错误原样回传 |
| `file_write/file_read/files_list` | `AgentFiles`（`<agent>/files/<session>/index.json` + 版本） | 文件名/大小/版本错误中文 |
| `task_plan` | 校验后回 `{kind:'plan',steps}` | — |
| `game_launch/games_list` | 未接入游戏配置 | `当前会话未配置游戏启动` |
| `play_action` | 无动作列表 | `没有这个动作` |
| `browser_*` | 未接入内置浏览器 | `网页组件不可用，请使用桌面应用` |
| `workspace_*` | 未接入长期工作区 | `请先选择一个工作区` |
| `ask_user` | 未接入提问账本 | `提问必须通过任务状态管理` |

聊天屏进度文案（`tool_pending_text` / `tool_done_text`）：`正在打开游戏…`、`正在更换桌面壁纸…`、
`正在保存{文件名}…`、`正在运行 PowerShell 命令…`、`正在查看桌面…`；完成后 `已放到桌面`、
`已打开游戏`、`已保存文件`、`命令已结束` 等。

### 5.3 壁纸回读校验

`wallpaper_apply` 与上游 `service.ts:475-485` 同序：查素材/显示器 → 改 settings →
`PlaybackController::play`（落盘 + 媒体层）→ 回读 `wallpaperId/layout/fit/displayId`，
任一不符即失败。`display` 档的 prior assignments 规则见
`desktop.rs::assignments_after`（跨屏既有分配在只看到主屏时保守处理，见 §10）。

## 6. 聊天屏接线

新增 `src/chat_live.rs`；**静态底图仍是 `chat::draw`**，仅在下面这些状态挂
`SkiaHost::paint_with`（每帧克隆 `ChatSnapshot` 进 Skia 渲染线程）：

- 输入框聚焦/有文字：覆盖 placeholder、画输入文字与闪烁光标，发送按钮从未激活态变
  `--primary-bg`（回答中显示 square 打断）；
- 有对话/流式/错误/工具状态：覆盖右侧消息区，按气泡规则（助手 `--field`、用户
  `--primary-bg`，r12，14px/23.1，左右对齐，最新贴底）绘制 `AgentState.messages` 与
  `partial`（末尾光标）；
- 工具状态：`正在更换桌面壁纸…`（accent）/`已放到桌面`（success）在合成器上方一行；
- 权限胶囊：非「只聊天」时覆盖重画；点开是三项菜单（名称+提示，当前项高亮）；
- 确认卡片：`可以让我{label}吗？` + 摘要 + `不要`/`好的`；
- 配置横条：组件缺失时改为「助手组件未就绪 · 请使用完整版本或运行 agent:prepare」。

交互：点击输入框聚焦后接管原始键盘事件（不挂 egui TextEdit，避免在 Skia 屏上叠一层
字体不同的文本）；Enter 发送、Shift+Enter 换行、Backspace/Delete/方向键/Home/End、
Esc 失焦；点击别处失焦；IME 提交文本走 `egui::Event::Text`。

**空闲态零新像素**：`ChatLive::engaged()` 为 false 时主窗口仍走 `screens::render_screen`
静态屏，不挂动态回调；单测 `idle_snapshot_draws_exactly_the_static_screen` 用 CPU 光栅逐字节
比较静态屏与动态快照（100% 相同）。输入态变化实测（2000×1250 设备像素）：

| 状态 | 变化像素 | 包围盒（设备 px） |
|---|---|---|
| 空闲（组件可用、无输入/对话） | **0** | — |
| 组件缺失（配置横条） | 4,793 | (1473,200)-(1950,216) |
| 输入「你好」 | 3,175 | (1476,1126)-(1956,1181) |
| 对话 + 权限「每次先问我」 | 136,379 | (1473,118)-(1978,1115) |

## 7. 降级（不阻塞主界面）

| 条件 | 行为 |
|---|---|
| `node.exe` / `agent-host.js` 缺失 | `status.detail = 助手组件未就绪`；聊天屏横条显示同一文案；进程仍可正常使用其它屏；发送返回该文案 |
| 没有在线模型/ApiKey | `ModelBridge::available() == false`：**不 spawn**，用户消息进聊天列表，显示上游 `还没有放好对话模型：点“下载模型”，一键下载装好就能聊天；也可以改用自定义在线。`（`tuling-chat.ts:970`） |
| 无动作列表 | `只聊天` 档工具清单为空（上游 `tools()` 同规则），不会出现 `play_action` |
| 桌面端口不可用 | 桌面工具返回 `桌面组件不可用，请使用完整版本`；聊天本身不受影响 |
| 宿主崩溃 | 本轮报 `助手进程中断，请核对已执行操作后继续`；下次发送自动重启，连续最多 3 次（成功后清零） |
| 用户打断 | 只发 `cancel` 并停止等待；阶段「正在停止，等待当前操作清理」→「已取消本次回答」 |

「零副作用」实测：`discover_status_never_spawns` 断言 `discover()`+`status()` 不创建聊天目录；
`no_model_short_circuits_even_when_sidecar_is_available` 断言侧车可用但模型不可用时
`host.start()` 调用次数为 **0**。

## 8. 测试与验收

### 8.1 默认 `cargo test`（不 spawn）

新增：

| 模块/文件 | 数量 | 覆盖 |
|---|---|---|
| `logic::agent_service::tests` | 30 | 权限矩阵/文案/事件解析/reply/delta 帧/路径定位/降级/流式/history/工具分发/确认拒绝与允许/工具失败/模型 RPC/取消/超时/崩溃重启上限/成果文件/原生工具转发 |
| `logic::agent_service::desktop::tests` | 4 | scope/fit 契约、分屏 assignments、复制/延展保留、AssistantAsset 形状 |
| `chat_live::tests` | 7 | 空闲逐字节相同、输入只动合成器、对话/权限不出面板、组件缺失横条、键盘编辑、可见输入裁剪、确认文案 |
| `tests/p8_agent_service.rs`（默认） | 1 | `discover_status_never_spawns` |

运行结果：

```text
cargo test --lib logic::agent_service   → 34 passed / 0 failed
cargo test --lib chat_live              → 7 passed / 0 failed
cargo test --test p8_agent_service      → 1 passed / 2 ignored
cargo fmt --check                       → 0 diff
cargo check --all-targets               → 0 warning / 0 error
```

全仓 `cargo test` 结果（当时如实记录）：**628 passed / 2 failed / 10 ignored**（lib 640 项）。
2 个失败均为**与本任务无关的既有托盘图标用例**
（`tray::tests::extract_icon_ex_frames_are_32_and_16`、
`tray::tests::ico_frames_match_brand_pngs_within_measured_baseline`）：`ExtractIconExW`
在整进程全量跑时返回空句柄，**单独运行 `cargo test --lib tray::tests::` 11 项全部通过**
（本报告 §8.4 记录首次 standalone 输出）。另有既有 API 边界用例
`logic::api::tests::body_limit_is_exactly_64_kibibytes` 在整进程全量跑时偶发 400
（单独运行通过）；`docs/p7-sidecar-api-report.md` §7 已记录这条为偶发环境问题。
P8 新增的 42 个默认用例在整进程全量跑中**全部通过**。

### 8.2 `#[ignore]` 真实链路

1. **最小 Node IPC 宿主（不依赖 Pi 依赖树/模型）** ——
   `cargo test --test p8_agent_service real_node_host -- --ignored --nocapture`：

   ```text
   running 1 test
   test real_node_host_streams_text_and_tool_round_trip ... ok
   test result: ok. 1 passed; ... finished in 0.24s
   ```

   链路：`node.exe` 启动 → `ready`（node 24.19.0 / pi 0.85.1，版本校验通过）→
   `run`（后台线程）→ 两条 `text` 事件（`partial` = 你好）→ `tool` RPC（`desktop_status`）
   → Rust 回 `{content,details}` → 宿主回 history（“你好呀！工具回执：{…primary…}”）
   → 合并消息、清空 partial → `close()` 后 `running=false`。
2. **真实 Pi 宿主** ——
   `cargo test --test p8_agent_service real_pi_host -- --ignored --nocapture`：
   本机 `node -e "import('@earendil-works/pi-coding-agent')"` 报
   `ERR_MODULE_NOT_FOUND`（与 P7 报告一致，缺 `pi-tui` 依赖树），用例按设计打印跳过并
   返回 ok。回到完整依赖的机器可直接验证 `run → model RPC → MSG_NO_MODEL` 降级链路。

火绒/测试二进制：本次默认 `target/` 未拦截，**未**启用 `CARGO_TARGET_DIR` 新目录与
`CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=1`；若某台机器被拦，按任务给的命令
切新 target 目录重跑即可（代码不依赖 target 路径）。

### 8.3 像素基线（最终 release 构建）

`--skia-card`（容差 0，已接受基线 912）：**差异 912 / 174,666**，渲染 289.6 ms，
工作集 96.09 MiB；`skia-card OK（基线内）`，热力图 `out/p8-verify/skia-card-diff.png`。

主窗口冒烟：

- `--screenshot out\p8-verify\shell-chat.png --screen chat` → exit 0，`2000x1250`，
  `skia_frames=4`（截图模式不构造 AgentRuntime，仍走静态屏）；
- 交互模式 `--screen chat` 启动 5 s 存活（AgentRuntime/StoreDesktop/ChatLive 构造与空闲
  静态绘制无 panic；未发送消息，未 spawn 侧车），随后由测试脚本结束进程。

12 屏 `--skia-screen`（全部 exit 0）：

| 屏 | 差异 / 2,500,000 | 比例 | 相对 P7 |
|---|---|---|---|
| chat | 5,529 | 0.2212% | 与 P7 完全相同 |
| wardrobe | 4,055 | 0.1622% | 相同 |
| show-editor | 12,773 | 0.5109% | 相同 |
| creation-canvas | 9,485 | 0.3794% | 相同 |
| settings-models | 4,711 | 0.1884% | 相同 |
| settings-runtime | 3,943 | 0.1577% | 相同 |
| wizard | 2,603 | 0.1041% | 相同 |
| floating-ball | 2,095 | 0.0838% | 相同 |
| rps | 4,508 | 0.1803% | 相同 |
| music-mode | 4,270 | 0.1708% | 相同 |
| wallpaper-library | 3,299 | 0.1320% | 本屏既有基线 |
| task-center | 4,110 | 0.1644% | 本屏既有基线 |

产物与日志：`apps/desktop-egui/out/p8-verify/`（12 屏 PNG + `*.log`、card PNG/热力图/瓦片）。

### 8.4 复现

```powershell
cd apps\desktop-egui
$env:SKIA_BINARIES_URL = 'file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
$tmp = Join-Path (Get-Location) 'target\av-temp'; New-Item -ItemType Directory -Force $tmp | Out-Null
$env:TMP = $tmp; $env:TEMP = $tmp

cargo fmt --check
cargo check --all-targets
cargo test --lib logic::agent_service
cargo test --lib chat_live
cargo test --test p8_agent_service

# 真实 Node 链路（最小 IPC 宿主，不需要模型）
cargo test --test p8_agent_service real_node_host -- --ignored --nocapture
# 真实 Pi 宿主（缺 Pi 依赖树时自动跳过）
cargo test --test p8_agent_service real_pi_host -- --ignored --nocapture

# 像素
cargo build --release
.\target\release\too-desktop-egui.exe --skia-card out\p8-verify\skia-card.png
foreach ($s in 'chat','wardrobe','show-editor','creation-canvas','settings-models','settings-runtime','wizard','floating-ball','rps','music-mode','wallpaper-library','task-center') {
  .\target\release\too-desktop-egui.exe --skia-screen "out\p8-verify\$s.png" --screen $s
}
```

## 9. 修改文件

- 新增：`apps/desktop-egui/src/logic/agent_service.rs`
- 新增：`apps/desktop-egui/src/logic/agent_service/desktop.rs`
- 新增：`apps/desktop-egui/src/logic/agent_service/tests.rs`
- 新增：`apps/desktop-egui/src/chat_live.rs`
- 新增：`apps/desktop-egui/tests/p8_agent_service.rs`
- 修改：`src/logic/mod.rs`（注册模块）、`src/lib.rs`（注册 `chat_live`）
- 修改：`src/logic/sidecar.rs`（`reply_line`/`delta_line` + `SidecarClient::reply`/`send_delta`，
  模块文档补 RPC 应答说明）
- 修改：`src/skia_painter/live.rs`（`paint_with` 泛型绘制回调；`draw_frame` 接受 `FnOnce`）
- 修改：`src/chat.rs`（`avatar` 改 `pub(crate)` 供动态气泡复用；绘制未改）
- 修改：`src/main.rs`（`AgentRuntime`/`ChatLive` 字段、每帧 pump/sync、静态/动态绘制分支、
  聊天命中动作、退出关闭）
- 新增：`docs/agent-service-report.md`

## 10. 遗留与边界

1. **没有在线模型桥**：Rust 没有 HTTPS 客户端/ApiKey 存储（README 已记录 DPAPI 遗留）。
   默认 `UnconfiguredModel` 让聊天发送“不 spawn + 上游文案”。接入在线模型时实现
   `ModelBridge`（同步或后台）即可，协议侧已完备；当前 `handle_model` 在 UI 线程同步调用，
   真实网络模型建议改成后台线程 + `delta` 回调，避免卡界面。
2. **真实 Pi 宿主未在本机跑通**：缺 `@earendil-works/pi-tui` 等依赖（`ERR_MODULE_NOT_FOUND`），
   `real_pi_host_reports_no_model` 打印跳过。最小 Node IPC 宿主已覆盖传输/工具回传全链路。
3. **单主屏兜底**：`StoreDesktop` 使用 `playback::FallbackDisplays`（`primary` 一块屏），
   与 TS `fallbackDisplay` 同语义；多屏枚举在窗口层。`wallpaper_apply` 的 `display` 档在
   “从单屏/复制/延展切到分屏”时，只能把旧壁纸继承到目标屏（其它屏没有枚举来源），
   这是对 `desktop-playback.ts:141` 的保守简化，已在 `assignments_after` 注明。
4. **工具执行在 UI 线程**：桌面工具同步执行；Pi 原生工具（powershell 等）在事件泵里同步
   等宿主回复（有 600 s 上限）。上游 Electron 主进程也是单线程，但 Node 是异步；Rust
   若要长命令不卡界面，需要把 `execute_tool` 改成后台任务。当前只在 `confirm/full` 且
   有真实模型时才会发生。
5. **聊天正文不落 Rust 侧**：正式消息来自宿主 history（Pi 会话是唯一正文），`AgentState`
   只在内存；会话指针 `session.json` 由 `logic::chat` 落盘。应用重启后需要重新拉 history
   才能恢复聊天屏（本轮未做 `assistant.open` 等 history 恢复命令，属后续工作）。
6. **动作/语音/扩展**：`play_action` 没有动作列表、`ask_user` 没有提问账本、扩展 UI 未适配，
   均按上游缺失端口文案拒绝；语音聊天不在本任务。
7. **整进程全量测试的托盘用例失败（已定位并修复）**：根因不是环境 flake，而是 `capture::client_size` 调用 `SetProcessDpiAwarenessContext` 污染了进程级 DPI 状态，导致同进程 `ExtractIconExW` 返回空的 small 句柄；该调用已删除（`d55042d`），修复后托盘模块 11/11、lib 630 passed / 0 failed、全仓 657 passed / 0 failed / 27 ignored
   通过。若 CI 要求整进程全绿，需要在测试基础设施层隔离 GDI/图标句柄（不属于 P8 范围）。
8. **`AgentRuntime` 启动时打开第二个 Store 连接**（WAL 允许）：用于桌面工具端口；
   ShellApp 自己的窗口状态 Store 仍在。构造不 spawn 侧车，但会创建 `characters/` 目录
   （`CharacterLibrary::new` 的既有行为）。如果要求“交互启动也零文件副作用”，可把
   `StoreDesktop`/`CharacterLibrary` 改成首次使用才打开。


> **计数更新（复审修复后，`d55042d`）**：§8.1 的「628 passed / 2 failed」是修复前快照；根因已定位为 `capture` 测试污染进程 DPI 状态（`ExtractIconExW` small 句柄变 NULL）并已修复。最终实测：lib **630 passed / 10 ignored**、全仓 **657 passed / 0 failed / 27 ignored**；CI run 46180823284 全绿。
