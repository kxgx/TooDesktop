# P4a：NativeClient + DesktopPlayback + Lively 壁纸后端报告

> 日期：2026-11-28（logic-p4a，DSH 子代理）
> 范围：`apps/desktop-egui/`（新增 `src/logic/native.rs`、`src/logic/playback.rs`、`src/logic/lively.rs`；
> 改 `src/logic/desktop.rs` 的命令接线、`src/logic/mod.rs` 注册）与 `docs/`。
> **未改** `packages/**`、TS/工作流、`native/too-core`、屏幕绘制、`logic/media*`、`logic/assets*`、
> 其它子代理文件（`logic/events.rs`、`overlay.rs`、`*_demo.rs`）；未做 Git 操作。
>
> 结论：原生 stdio 协议、桌面播放状态机（含 30 s 上限 / 34 s 守护）、Lively CLI 后端、看门狗与
> 退出恢复均已落地并有注入式测试；`desktop.play/stop/next/autoplay` 已接到真实状态机。
> 默认 `cargo test` 不 spawn 子进程；真实运行器用例 `#[ignore]` 并已手工跑通（§6）。

---

## 1. 先看结论

| 项 | 结果 |
|---|---|
| 新增/相关默认测试 | **40 个 P4a 用例全绿**：native 12、playback 16、lively 11、desktop 命令接线 1；另有真实运行器 `#[ignore]` 1 个 |
| 真实运行器手工验证 | ✅ `too-desktop-runtime.exe` 启动 → `ready` → `probe` → 正常退出（§6.2） |
| `cargo test`（最终全 crate，独立 `CARGO_TARGET_DIR`） | lib **296 passed / 4 ignored / 0 failed**；bin 2 passed；集成 13 ignored；exit 0 |
| `cargo fmt --check` | ✅ 0 diff（P4b 收口后全 crate） |
| 默认测试是否 spawn | **否**；所有进程/管道均注入假实现；唯一真实运行器用例 `#[ignore]` |
| 屏幕像素 | 未改任何绘制代码；「运行方式」屏没有壁纸相关动态显示，无需接值（§5.2）；`--skia-card` 912 与 10 屏基线见 §7.3 |
| 数据/契约 | 未改 SQLite schema/DDL；未改 `packages/contracts`；命令/错误文案逐字对齐 TS |

---

## 2. `src/logic/native.rs` — NativeClient

### 2.1 运行器定位

顺序与 `apps/desktop/main/index.ts:316` 一致：

| 优先级 | 路径 |
|---|---|
| 1 | 环境变量 `TOO_DESKTOP_RUNTIME`（**直接生效**，不校验存在性；缺失时 `open` 报「找不到桌面交互运行器」） |
| 2 | 打包态 `<exeDir>/native/too-desktop-runtime.exe`；兼容 electron-builder `extraResources` 的 `<exeDir>/resources/native/too-desktop-runtime.exe` |
| 3 | 开发态 `<repo>/native/desktop-runtime/target/<triple>/release/too-desktop-runtime.exe`，`<triple>` = `x86_64-pc-windows-gnullvm` / `aarch64-pc-windows-gnullvm`（按编译目标） |
| 4 | 开发机直接 `cargo build --release` 的 `<repo>/native/desktop-runtime/target/release/too-desktop-runtime.exe`（兜底） |

路径优先级用纯候选表测试；**测试不写 `.exe` 文件**（避免安全软件把测试二进制当投放器，沿用
`logic/core.rs` 的同款约定）。

### 2.2 协议与生命周期

- `Command` + `CREATE_NO_WINDOW` 启动；stdin/stdout/stderr 三路管道；
- stdout 逐行解析（`BufReader::read_until`），单行上限 8 MB；stderr 只保留最后 2000 字节，
  用于退出文案；
- 就绪：运行器先发 `{v:1,event:"ready",pid,iconsAvailable}`；**5 s** 内未收到 →
  `backend_unavailable` + `原生运行器启动超时`；就绪前退出 → `原生运行器提前退出`；
- 请求：`{v:1,type,id:<uuid>,...}`；响应 `{v:1,id,ok,data}` / `{v:1,id,ok:false,error}`；
  超时值逐字沿用 `native.ts:96`：

| 命令 | 超时 |
|---|---:|
| `desktop-layout` / `start` | 15 s |
| `drag-interaction` | 130 s |
| 其它 | 4 s |

- 崩溃/退出：reaper 线程轮询 `try_wait`，用退出码 + stderr 生成
  `原生运行器已退出 (<code>) <stderr>`，拒绝所有在途请求并广播 `Closed` 事件；
- 事件：`ready` / `journal` / `restored` / `action` 进入事件队列；未知事件按 TS 忽略；
  无效 JSON / 超长行 → `fault`（`原生运行器返回了无效消息`）；
- `wait_restored`（消费 `restored`）与 `wait_for_recovery`（轮询 journal 文件，默认 35 s，
  `native.ts:111-118`）；
- `Drop` 级联终止：关闭 stdin → 最多等 2.5 s → `kill()` 并 `wait()` 回收；测试无子进程时
  断开为「桌面交互准备已取消」，幂等。

### 2.3 错误映射（`native.ts:80` 逐字）

| 服务端 error | 用户文案 |
|---|---|
| `desktop_input_unavailable` | 桌面操作拦截未能启动，演出没有开始。 |
| `guardian_unavailable*` | 桌面恢复守护进程未能启动，演出没有开始。 |
| `wallpaper_layer_unavailable` | 未找到可用的 Windows 桌面壁纸层，演出没有开始。 |
| `surface_*` | 演出画面无法挂载到桌面，演出没有开始。 |
| `desktop_unavailable` | 当前不在可交互的 Windows 桌面，演出没有开始。 |
| `desktop_icons_unavailable` | 未找到桌面图标，请等待 Windows 资源管理器就绪后重试。 |
| 其它 | 原样返回（机器码 `execution_failed`） |

---

## 3. `src/logic/playback.rs` — DesktopPlayback（P4）

### 3.1 状态机

```text
Idle --apply--> Preparing --成功--> Running --取消/结束--> Restoring --> Idle
                     |                                        |
                     +--失败--> Failed <---恢复未确认/崩溃------+
```

- `MediaRuntime`：媒体宿主，组合 `WallpaperBackend`（Lively）、`NativeFactory`（每次演出一条连接）、
  `VideoSurface`（P4b 占位钩子）、`DisplayProvider` 与可注入 `Clock`；
- `PlaybackController`：P2 持久化状态机 + 媒体宿主，`desktop.play/stop/next/autoplay` 先走
  P2 的校验/落盘，再应用媒体；失败按 TS `rollback` 语义恢复上一份桌面状态
  （两套 `autoPlay=false`、互动项回退 `settings.wallpaperId`），恢复失败返回
  `restore_failed` + 「桌面切换失败；上一桌面恢复失败：…」。

### 3.2 时长上限与守护

- `MAX_EVENT_MS = 30_000`：发布版本 `durationMs > 30 s` → `invalid_duration` +
  「演出时长不能超过 30 秒」，**在动桌面之前**拒绝；
- `GUARDIAN_MAX_MS = 34_000`（`architecture.md:135`：正常事件上限 30 s + 4 s 余量）；
  短演出按 `duration + 4 s` 计算守护（与原生 `guardian_limit_ms` 同义）：
  - 演出进度到 `duration` → 发送 `progress(currentMs=duration)`，进入等待 `restored`；
  - 宿主 34 s 守护：未确认结束 → `cancel` → 等 `restored` 2.5 s → 等 guardian 恢复 35 s；
    成功记 `GuardTimeout`，失败记 `RestoreFailed`；
- 心跳/进度：每个 tick 按 300 ms / 1000 ms 发送 `heartbeat` / `progress`（原生阈值 1.5 s / 1.8 s）；
  窗口层按 1 s 周期调用 `PlaybackController::tick`（等价 `application.ts:56`）。

### 3.3 播放列表与切段

- `BuildPlan` 与 `packages/core/application.ts:70-88` 同义：`single`/`per-display` → Lively `per`，
  `duplicate`/`span` 直传；per-display 按稳定显示器 id 映射屏幕序号，主屏兜底；
- 列表快照（`PlaylistState { items, index, interval_ms }`）随壁纸计划交给 Lively，
  素材时长/间隔决定当前项停留时间（`timing=duration` 且素材有时长 → `max(1000, durationMs)`，
  否则 `intervalSeconds*1000`，同 `desktop-playback.ts:282`）；
- `autoPlay` 时 `tick` 返回 `Advance` → 控制器执行 `next`（顺序/随机/上一项与 TS 相同）；
- 演出结束（`Completed` 且无错误）后同样按 `autoPlay` 推进列表；失败结束（`GuardTimeout`/
  `NativeLost`/`BackendLost`/`RestoreFailed`/带错误的 `Completed`）关闭该模式自动播放。

### 3.4 崩溃恢复

- 原生 `Closed`/`Fault`：关闭视频面 → `wait_for_recovery(35 s)` → 关闭连接；
  - 守护恢复成功 → `NativeLost`，阶段 `Failed`（桌面已由 guardian 恢复）；
  - 未确认 → `RestoreFailed` + 「桌面恢复尚未确认，已禁止开始新的演出。请退出应用后检查桌面状态。」；
- Lively 看门狗 `Crashed` → 停壁纸、阶段 `Failed`、`BackendLost`（不 panic）。

### 3.5 视频面占位钩子

`VideoSurface` 暴露 `prepare(spec, media)` / `show` / `hide` / `close`；P4a 默认
`PlaceholderVideoSurface` 只记录调用，真实窗口与逐帧视频在 P4b 的 `overlay.rs` 接入。
演出通过原生 `start` 请求建立会话，动作编译规则与 `coordinator.ts:115` 相同：
窗口/鼠标动作剔除 `trackId` 后原样传递；其余动作只发 `{id,atMs,kind}`，
`force-field` → `icons-fall`、进入合成后 `show-icons` → `hide-icons`。

---

## 4. `src/logic/lively.rs` — LivelyBackend

### 4.1 定位与 CLI

- `TOO_LIVELY_EXE`（直接生效）→ 打包 `<exeDir>/resources/lively/Lively.exe` / `<exeDir>/lively/` →
  开发 `<repo>/.runtime/lively/Lively.exe`；
- 全部通过**参数数组**调用公开 CLI：`closewp --monitor N`、`app --layout per|duplicate|span`、
  `setwp --file P [--monitor N]`、`setprop [--monitor N] --property scaler=0..3`、
  `screenshot --file P [--monitor N]`、`app --showApp/--startup/--volume/--play/--shutdown`；
- `ensure`：同会话进程探测（PowerShell，与 `lively-process.ts:15` 同脚本）→ 别的 Lively 安装
  返回 `backend_conflict` 逐字文案 → 复用或启动 → 等 gRPC 命名管道（12 s）→ 隐藏界面；
- 启动前合并后台偏好 `SysTrayIcon=false / Startup=false / IsFirstRun=false`（保留其它设置，
  首次写入前备份 `Settings.before-too-desktop.json`）；
- 应用前后核对 `WallpaperLayout.json`（旧播放器清空，30×100 ms）并截图确认
  （12 次 × 700 ms，文件 > 100 字节），失败文案逐字：`旧壁纸未能及时关闭，未应用新的显示布局`、
  `引擎未返回壁纸画面，当前选择尚未保存`；
- `settings`：第一次写音量；暂停状态变化才写 `--play`（同 `lively.ts:201-208`）。

### 4.2 playlist 同步、watchdog、退出恢复

- `apply(plan)` 保存 `PlaylistState`（items/index/interval），`playlist()` 可查询；轮播切段仍由
  `PlaybackController::tick` 逐项 `apply` 到 Lively；
- 看门狗：有已应用计划时每 1 s 检查引擎进程；退出 → 清空计划、`health = Crashed("壁纸引擎已退出，桌面已恢复")`，
  宿主 `tick` 报 `BackendLost` 并关闭自动播放；不自动重启（避免退出循环）；
- 退出产品 `close()`：`closewp --monitor -1` → `app --shutdown true` → 等进程退出 8 s；
  失败记录 `壁纸引擎未在退出期限内关闭`，**不 panic**；
- 缺 Lively 优雅降级：`ensure/apply/settings` 返回 `backend_unavailable` +
  `找不到 Lively 壁纸引擎，请先运行环境安装`，`health=Missing`，`stop/close` 幂等空操作。

### 4.3 P4a 明确的裁剪

- 未接便携 profile 目录联接、`.NET` 运行时完整性检查、`Lively.exe` 冲突时的自动关停/重配
  （`lively-profile.ts` / `dotnet-runtime.ts` 的完整语义留 P4c/P4d）；
- 看门狗只监控进程退出 + 宿主健康，不比对 Lively 内部布局文件的变化（重建/漂移留给后续）；
- 本机 `.runtime/lively` 为空，真实 Lively 用例未运行（见 §8）。

---

## 5. 命令接线与屏幕

### 5.1 `Application` 命令接线

- `Application::open` / `with_store` 保持不变，内部用 `PlaybackController::state_only()`
  （`StateOnlyHost`）→ **P2 的 194+ 用例与持久化行为逐字节不变**；
- 新增 `Application::open_media(root)`：真实 `NativeClientFactory` + `LivelyBackend` +
  `PlaceholderVideoSurface` + 系统时钟；
- `desktop.play` / `desktop.stop` / `desktop.next` / `desktop.autoplay` 全部改走
  `PlaybackController`（先 P2 校验/落盘 → 媒体宿主 → 失败回滚）；
  `desktop.settings` / `desktop.outfit.*` / 列表命令仍直接走 P2 状态机；
- `Application::phase()` 优先反映媒体宿主阶段（Preparing/Running/Restoring/Failed），
  宿主空闲时回落到 P2 状态机（兼容 `autoplay`/`outfit.apply` 等仍只有状态机的路径）。
- 新增命令接线测试：`desktop_commands_route_through_the_media_host` 用假宿主证明
  play/next/stop 都经过媒体宿主，且 `next` 的目标项由状态机选出。

### 5.2 「设置 → 运行方式」屏

逐行检查 `src/runtime_settings.rs`：本屏动态数据只有
`local/online`、权限三选、本地模型 `n/6` 摘要与未就绪清单；**没有壁纸/Lively/原生运行器字段**
（唯一出现「壁纸」的是静态权限提示「换壁纸、开游戏、整理文件前先问你」）。
因此无可接真值项，未改任何绘制/数据代码，像素不变。§7.3 给出基线与离屏回归。

---

## 6. 测试

### 6.1 默认测试（不 spawn）

命令：

```powershell
cd apps/desktop-egui
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
$tmp = Join-Path (Get-Location) 'target\test-tmp\cargo-temp'
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
$env:TMP=$tmp; $env:TEMP=$tmp
cargo test --lib logic::native
cargo test --lib logic::playback
cargo test --lib logic::lively
cargo test --lib logic::desktop
```

| 模块 | 用例 |
|---|---|
| `logic::native`（12） | 路径优先级/环境覆盖；请求超时值；ready/journal/restored/action 解析；无效/超长行 fault；5 s 就绪超时文案；错误码逐字映射；请求成功/服务端错误；请求超时；断开拒绝在途请求；restored 消费；无子进程 close 幂等；退出文案模板 |
| `logic::playback`（16） | 壁纸 apply→Advance→stop；准备失败；演出完成恢复；3 s 演出 7 s 守护；30 s 上限且不动桌面；无背景演出不依赖 Lively；原生崩溃/恢复未确认；取消演出等待恢复；Lively 崩溃；命令 play/stop/next；媒体失败回滚；恢复失败保留活动模式；tick 推进/失败关自动播放；动作编译；playlist 快照；常量/阶段 |
| `logic::lively`（11） | 路径优先级；缺 Lively 降级不 panic；per 命令序列/截图确认；duplicate/span 映射；空目标；旧布局未清空；音量/暂停缓存；看门狗；关闭引擎；后台配置+备份；错误文案 |
| `logic::desktop`（+1） | 命令接线：play/next/stop 都经过媒体宿主 |

P4a 默认测试总计 **40 通过**（另有 1 个 `#[ignore]`）。

### 6.2 真实运行器手工验证（`#[ignore]`）

```powershell
$env:TOO_DESKTOP_RUNTIME='...\native\desktop-runtime\target\x86_64-pc-windows-gnullvm\release\too-desktop-runtime.exe'
cargo test --lib logic::native::tests::real_runtime -- --ignored --nocapture --test-threads=1
```

2026-11-28 实际输出：

```text
running 1 test
runtime = C:\Users\26959\文档\部署测试\TooDesktop-Rust\native\desktop-runtime\target\x86_64-pc-windows-gnullvm\release\too-desktop-runtime.exe
events = [Ready { icons_available: true }]
probe = {"desktopActive":true,"desktopLocked":false,"iconsAvailable":true,"iconsVisible":true,"virtualDesktop":[-1920,-749,4480,2189],"wallpaperParent":"Progman"}
closed = Some("原生运行器已退出 (0) ")
test logic::native::tests::real_runtime_starts_probes_and_closes ... ok
```

验证点：5 s 就绪握手成功、`probe` 返回真实桌面/多屏信息、`close()` 后子进程退出且连接记为
`原生运行器已退出 (0)`、无遗留进程。

### 6.3 未做真实 Lively 验证

`.runtime/lively/` 为空（本机未安装随包引擎），真实 `setwp/closewp/screenshot` 无法验收；
P4a 以假 `LivelyRunner` 验证完整命令序列与失败路径。真实 Lively 验收留给 P4c：安装
`.runtime/lively` 后跑「单屏/多屏壁纸、playlist 轮播、停止/退出恢复」并补 `#[ignore]` 证据。

---

## 7. 构建、格式与像素

### 7.1 `cargo test`

最终全 crate（独立 `CARGO_TARGET_DIR=target/p4a-verify`，避免共享 target 的指纹串扰）：

```text
lib:               296 passed / 0 failed / 4 ignored
bin too-desktop:   2 passed
集成 assets_ffmpeg: 2 ignored
集成 assets_smb:   1 ignored
集成 media_ffmpeg: 10 ignored
doc-tests:         0
exit 0
```

P4a 定向：**40 passed / 0 failed**（native 12 + playback 16 + lively 11 + desktop 1；另 1 ignored）。
P4b 的 28 个用例也在同一最终树里通过（lib 总计 296）。

### 7.2 `cargo fmt --check`

最终全 crate `cargo fmt --check` **exit 0**（P4a 四个文件本就已 rustfmt；P4b 收口时补齐其余文件）。

### 7.3 `--skia-card` 与 10 屏离屏回归

最终 release 构建（独立 `CARGO_TARGET_DIR=target/p4a-verify`，含 P4a/P4b 最终源码）：
`cargo build --release` 首建 2m02s（该 target 首次编译依赖；默认 target 增量构建为 25.59 s）。

```text
target\release\too-desktop-egui.exe --skia-card out\skia-card-p4a.png
→ 差异 912（容差 0）；与 P2/P3 基线逐值相同（工具按设计 exit 1）
```

```text
target\release\too-desktop-egui.exe --skia-screen out\p4a-<screen>.png --screen <screen>
```

| 屏幕 | 差异像素 | 比例 | 结果 |
|---|---:|---:|---|
| chat | 5,529 | 0.2212% | PASS（与 P2/P3 相同） |
| wardrobe | 4,055 | 0.1622% | PASS（相同） |
| show-editor | 12,773 | 0.5109% | PASS（相同） |
| creation-canvas | 9,485 | 0.3794% | PASS（相同） |
| settings-models | 4,711 | 0.1884% | PASS（相同） |
| settings-runtime | 3,943 | 0.1577% | PASS（相同） |
| wizard | 2,603 | 0.1041% | PASS（相同） |
| floating-ball | 2,095 | 0.0838% | PASS（相同） |
| rps | 4,508 | 0.1803% | PASS（相同） |
| music-mode | 4,270 | 0.1708% | PASS（相同） |

10 屏数字与 P2/P3 报告逐项相同（容差 0，基线 0.52%），说明 P4a 未引入任何像素退化；
P4a 未改屏幕绘制/主题/字体代码，唯一接触的屏幕相关文件是 `logic/desktop.rs`（数据/命令层）。

### 7.4 全 crate gate（最终）

P4a 完成时与 P4b 共享了 `target/` 与隔离检查副本，曾出现 cargo 指纹串扰（把隔离副本的
编译产物当成新树，导致旧的 `models` 路径断言失败）。最终验收改为独立
`CARGO_TARGET_DIR=apps/desktop-egui/target/p4a-verify`：

| Gate | 最终结果 |
|---|---|
| `cargo test` | lib **296 passed / 0 failed / 4 ignored**；bin 2 passed；集成 13 ignored；**exit 0** |
| `cargo fmt --check` | **exit 0**（全 crate 0 diff） |
| `cargo build --release` | exit 0（独立 target 首建 2m02s） |
| `--skia-card` | **912**（与 P2/P3 基线逐值相同；工具按设计 exit 1） |
| 10 屏离屏 | 与 P2/P3 **逐项相同**，全部 PASS（§7.3） |
| `#[ignore]` 真实运行器 | 1 passed（`ready`/`probe`/`close`，§6.2） |

P4b 收口后的 `logic::events` 两个用例也已转绿（在同一最终树里运行）。

---

## 8. 遗留项

1. **视频面（P4b）**：`VideoSurface` 是占位钩子；真实窗口挂载、逐帧视频、鼠标提示/框选
   预览由 P4b 的 `overlay.rs`/`logic/events.rs` 接入。P4a 已把 `prepare/show/close`
   生命周期和动作编译接好。
2. **显示器枚举（P4b/窗口层）**：`DisplayProvider` 默认单主屏 `primary`。真实
   `EnumDisplayMonitors`/DPI 物理坐标在窗口层注入；多屏 per-display/span 的端到端验收待接。
3. **Lively 完整生命周期（P4c）**：便携 profile 目录联接/恢复、`.NET` 运行时完整性检查、
   冲突进程自动关停/重配、布局文件级看门狗、真实引擎画面验收。
4. **演出结束与自动播放的跨模块接线**：P4a 提供 `PlaybackController::tick` 和
   `RuntimeEvent::Completed`，窗口层需要按 1 s 周期驱动；`desktop.settings` /
   `desktop.outfit.apply` 的媒体重应用仍在窗口层接线（P4b）。
5. **并行收口记录**：P4b 已收口（`overlay.rs`/`logic/events.rs`/`events_demo.rs`/`overlay_demo.rs`），
   最终全 crate `cargo test` / `cargo fmt --check` 均绿（§7.4）。P4a 未修改这些文件。
6. **真实 Lively 与多屏验收**：本机未安装引擎，见 §6.3。

---

## 9. 文件清单（本轮）

| 文件 | 说明 |
|---|---|
| `apps/desktop-egui/src/logic/native.rs` | 新增：NativeClient（定位/spawn/JSON-lines/ready 5 s/请求超时/事件/错误映射/Drop）+ 13 用例（1 ignored 真机） |
| `apps/desktop-egui/src/logic/playback.rs` | 新增：DesktopPlayback 状态机、WallpaperPlan、原生/壁纸/视频面/时钟端口、34 s 守护、playlist、回滚 + 15 用例 |
| `apps/desktop-egui/src/logic/lively.rs` | 新增：LivelyBackend（CLI/截图确认/看门狗/退出恢复/降级/后台配置）+ 11 用例 |
| `apps/desktop-egui/src/logic/desktop.rs` | 改：`Application::open_media/with_playback`；play/stop/next/autoplay 走 `PlaybackController`；`next_target`/`restore_state`；+1 命令接线用例 |
| `apps/desktop-egui/src/logic/mod.rs` | 改：注册 `lively`/`native`/`playback` |
| `apps/desktop-egui/target/p4a-*`、`.cache/p4a-isolated/**` | 验收日志/隔离检查副本（`target/`、`.cache/` 均被 gitignore） |
| `docs/p4a-native-playback-report.md` | 本报告 |
| `docs/rust-port-plan.md` | 更新 §P4 P4a 状态与遗留 |
