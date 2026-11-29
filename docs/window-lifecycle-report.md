# 窗口生命周期能力报告（egui 新栈 · Windows）

日期：2026-11-29。范围：`apps/desktop-egui` 的**单实例**、**关闭到托盘**、**窗口状态记忆**，
以及对应的纯逻辑单测。上游行为来源 `apps/desktop/main/index.ts`；托盘模块
（`src/tray.rs`）沿用上一轮已落盘的实现，本次不改菜单/点击语义。

## 0. 当前状态（重要）

| 项 | 状态 | 证据 |
| --- | --- | --- |
| 代码实现 | ✅ 已落盘（含复审修复） | `src/window.rs`、`src/main.rs`、`src/lib.rs`、`src/logic/job.rs`；`src/logic/store.rs` 仅改文档注释 |
| 本任务范围单测 | ✅ **31/31 passed**（复审修复后） | `cargo test --lib window::tests`（默认不 spawn、不建窗口/互斥体） |
| 全仓测试（并行语音模块落盘前） | ✅ **0 failed** | lib 540 passed / 8 ignored；bin + 集成 26 passed / 15 ignored；doc 0；日志 `apps/desktop-egui/out/window-cargo-test.log`（历史记录，见 §7） |
| 复审修复后 lib 全量 | ✅ **576 passed / 0 failed / 10 ignored** | `cargo test --lib`（TEMP/TMP=`target/av-temp`，8.9s） |
| 改动文件 `rustfmt --check` | ✅ **0 diff** | `cargo fmt --check`（复审修复后整 crate） |
| 整仓 `cargo check --release --all-targets` / `cargo build --release` | ✅ **通过** | 复审修复后实测：check 15.8s、build 42.5s（日志见 §12） |
| `--skia-card` / 12 屏像素基线 | ✅ **已执行，无退化** | `--skia-card` 差异 **912**（基线内）；12 屏 SHA-256 与上一轮 `out/tray-verify-*` **逐字节相同**（见 §8） |
| 真实进程冒烟 | ⏸ **待 lead 统一执行** | 验收步骤/预期日志见 §9；本次未启动 GUI 进程 |
| 复审修复（P1-1 / P2-5 / P2-4） | ✅ **已落盘** | 按 PID 身份激活 + 命名事件备选；托盘自检 2 次重试；注释修正。见 §12 |

> 复审修复后的实测结果已回填到 §0/§8；§7 的「被并行语音模块阻塞」是历史记录
> （当前树已可完整编译/构建）。单实例行为已从 `FindWindowW(null,"TooDesktop")`
> 改为 PID 身份 + 命名事件，**不再按窗口标题全局查找**。

## 1. 行为对照表

| 能力 | 上游 `apps/desktop/main/index.ts` | egui 新栈实现 | 状态 |
| --- | --- | --- | --- |
| 单实例 | `:284` `!smoke && !app.requestSingleInstanceLock()` → `app.quit()` | `window::acquire_single_instance()`：命名互斥体；首实例写 `instance.pid`（PID + 创建时间），第二实例退出码 0 | ✅ 单测覆盖命名/豁免/记录解析；实机待统一验证 |
| 二次启动激活已有窗口 | `:289` `second-instance` → `main.show(); main.focus()` | 第二实例读 `instance.pid` → 进程身份核对（`OpenProcess` + `GetExitCodeProcess` + `GetProcessTimes` 防 PID 复用）→ `EnumWindows` + `GetWindowThreadProcessId` **只在该 PID 的窗口里**选主窗口 → `ShowWindow(SW_RESTORE)` + `SetForegroundWindow`；另发命名事件 `Local\TooDesktop.Activate.v1`，首实例 `logic()` 恢复窗口。记录缺失/失效 → 安静退出，**不回退按标题查找** | ✅ 单测覆盖 PID 解析/失效/不按标题匹配；实机待统一验证 |
| 截图/验收模式豁免 | 上游 `smoke` 模式不取单实例锁 | `ONE_SHOT_FLAGS`：`--screenshot` / `--skia-card|screen|probe|sweep|icon-sweep` / `--media-demo|bench` / `--overlay-demo` / `--events-demo` / `--tray-icon-parity` / `--list-screens` / `--help` 全部跳过互斥体 | ✅ 单测覆盖每个 flag |
| 关闭到托盘 | `:587` `main.on('close', event => { if (!quitting && !smoke) { event.preventDefault(); main.hide() } })` | `close_requested` → `ViewportCommand::CancelClose` + `Visible(false)`；`quitting` 后放行 | ✅ 单测覆盖策略；实机待统一验证 |
| Alt+F4 | Windows 关窗消息 → 上游 `close` 事件 | 与窗口 X 同一 `close_requested` 路径 | ✅ 同上 |
| Esc / 顶栏关闭键 | 上游无 Esc；顶栏关闭由 Windows `titleBarOverlay` 提供 | 与窗口 X 共用 `request_close()` 策略（不另起行为） | ✅ |
| 托盘「打开 TooDesktop」 | `:589` `main.show()`；`:590` 双击 `main.show()` | 既有 `TrayAction::OpenMainWindow`：`Minimized(false)` + `Visible(true)` + `Focus` | ✅ 复用上一轮托盘实现 |
| 托盘「退出」 | `app.quit()` → `before-quit`（`:282`）：关服务/运行时 → `tray?.destroy()` → `app.exit()` | `begin_exit()`：保存窗口状态 → 移除托盘 → `ViewportCommand::Close` → `on_exit` 释放 Skia | ✅ 单测覆盖策略；实机待统一验证 |
| 无托盘时关闭 | 上游没有「托盘创建失败继续运行」分支（Electron 里 Tray 创建失败会终止启动） | 托盘 `install` 失败，或通知区域自检 `rect()==None`（Low IL/UIPI）→ `close_action=Exit`：保存状态后真正退出 | ✅（任务要求：与上游无托盘时行为一致） |
| 窗口常规边界记忆 | `:596` 只把 `getNormalBounds()` 写诊断日志，上游**未持久化** | 每帧跟踪最大化前的外框；退出写 Store `meta['window-bounds:v1']`，下次启动恢复 | ✅ 单测覆盖边界/回退/跟踪 |
| 最大化解恢复 | 上游每次 `main.maximize()`（`:594`） | 保存 `maximized`；恢复常规外框后再 `ShowWindow(SW_MAXIMIZE)` | ✅ 单测覆盖 |
| 多屏/负坐标/越界 | Windows/Electron 自身裁剪，无显式校验 | 物理像素工作区校验：负坐标副屏合法；至少 25% 可见面积；屏幕消失/越界/尺寸损坏 → 主屏工作区居中 | ✅ 单测覆盖 |

## 2. 实现

### 2.1 新增 `apps/desktop-egui/src/window.rs`

模块只放两类内容：

1. **纯逻辑**（跨平台；单测不创建互斥体/窗口/子进程）
   - 命名互斥体名/宽字符参数/一次性模式判定；
   - `InstanceRecord` 解析/序列化、`activation_decision()`（失效记录 → 安静退出）、
     `select_activation_window()`（只接受目标 PID，标题只做 PID 内排序）；
   - `ScreenRect` / `ScreenLayout` / `WindowBounds` / `resolve_restore()` / `BoundsTracker`；
   - `TrayAvailability` / `CloseAction` / `close_action()` / `tray_check()`（自检重试）；
   - Store `window-bounds:v1` 读写。
2. **Windows 系统调用封装**
   - `CreateMutexW` + `GetLastError()==ERROR_ALREADY_EXISTS`；
   - `instance.pid`：`GetProcessTimes` 记录创建时间；退出前比对 PID 后删除；
   - `CreateEventW` / `OpenEventW` / `SetEvent` / `WaitForSingleObject`（命名激活事件）；
   - `EnumWindows` + `GetWindowThreadProcessId` + `GetWindowTextW` + `GetWindowRect`；
   - `ShowWindow(SW_RESTORE)` / `SetForegroundWindow`；
   - `GetWindowRect` / `IsZoomed` / `IsIconic` / `SetWindowPos` / `ShowWindow(SW_MAXIMIZE)`；
   - `EnumDisplayMonitors` + `GetMonitorInfoW`（取 `rcWork` 工作区）。

关键常量：

```text
MUTEX_NAME          = Local\TooDesktop.SingleInstance.v1
ACTIVATE_EVENT_NAME = Local\TooDesktop.Activate.v1（二次启动注册激活备选）
INSTANCE_FILE_NAME  = instance.pid（数据目录，退出即删）
WINDOW_BOUNDS_KEY   = window-bounds:v1
DEFAULT_WINDOW_SIZE = 1600×1000（内容区/内窗口尺寸，实际外框略大）
MIN_WINDOW_WIDTH/HEIGHT = 320 / 240（低于视为损坏状态）
MAX_WINDOW_DIMENSION    = 16384
MIN_VISIBLE_PERCENT     = 25（窗口外框至少 25% 面积在现存工作区内）
TRAY_CHECK_ATTEMPTS / TRAY_RECHECK_INTERVAL = 3 次 / 250ms（自检重试）
```

### 2.2 `src/main.rs` 接线

- **启动最早期**（CLI 解析、`--help`/`--list-screens`/`--tray-icon-parity` 之后，
  覆盖层/媒体/Skia 分支之前）：
  ```rust
  let single_instance = if window::should_enforce_single_instance(&args) {
      match window::acquire_single_instance() {
          Primary(guard) => Some(guard), // guard 随 ShellApp 活到进程退出（Drop 删 pid/关句柄）
          AlreadyRunning { window, pid, event_signaled, note } => return Ok(()), // 按 PID 激活，退出码 0
          Unavailable(error) => { log; None } // 互斥体不可用 → 按多开放行
      }
  } else { None };
  ```
- **进入 eframe 前**（仅交互模式；`--screenshot` 不读写窗口状态）：
  - `window::current_screens()` 枚举工作区；
  - `Store::open(logic::models::data_dir())`（失败只降级窗口记忆，不影响关闭策略）；
  - `window::load_bounds` + `window::resolve_restore` 得到 `RestorePlan`；
  - 日志打印恢复/回退原因。
- **`ShellApp` 新字段**：`store`、`restore_plan`、`restore_applied`、`bounds_tracker`、
  `tray_health`、`tray_check_attempts`、`single_instance`、`quitting`。
  原 `exit_state_saved` 保留为幂等标志。
- **`logic()` 每帧**：`tick_window()`（首帧应用恢复、之后跟踪外框）→ 命名激活事件
  请求（`restore_from_activation`：`Minimized(false)` + `Visible(true)` + `Focus`）→
  托盘安装/自检（失败重试 2 次）→ `drain_tray()` → `close_requested` 策略。
- **`ui()`**：Esc / 顶栏关闭键改调 `request_close()`；F1/侧栏/绘制路径全部不变。
- **`on_exit()`**：`save_required_state()` 兜底（含 `downloads().shutdown(2s)` 子进程收尾）
  → 托盘置空 → `skia.shutdown()`。

### 2.3 `src/tray.rs`

**未改动**。关闭策略只读取既有 `Tray::install()` 的 `Ok/Err` 与 `Tray::rect()` 的
`Some/None`；菜单文案、id、点击映射全部保持上一轮实现。

### 2.4 存储落点

Store `meta['window-bounds:v1']`（与 `settings`、`desktop-playback:v1` 并列）：

```json
{"x":120,"y":80,"width":1280,"height":900,"maximized":false}
```

- 由 `window::save_bounds()` 经 `Store::meta_set` 写入，**只覆盖本键**；
  `settings` / `desktop-playback:v1` / `retired-content:v1` / `builtin-*` 等原样保留。
- `window::load_bounds()`：键缺失 = `Ok(None)`；JSON 损坏 = `Err`（启动按无状态并记日志，
  绝不静默伪造默认值）。
- `src/logic/store.rs` 只更新模块文档注释（说明本键由 `crate::window` 维护），无读写逻辑改动。

## 3. 单实例

### 3.1 命名与生命周期

- `CreateMutexW(null, 0, L"Local\\TooDesktop.SingleInstance.v1")`；`bInitialOwner=FALSE`
  （只关心对象存在，不需要 `ReleaseMutex`）。`Local\` = 当前登录会话，与 Electron
  单实例锁同范围。
- 首个实例把 `SingleInstance` guard 绑定在 `main` 作用域：eframe 正常返回/退出时 `Drop`
  → `CloseHandle`；进程异常终止由 OS 释放。
- 第二实例：`GetLastError()==ERROR_ALREADY_EXISTS`（紧跟在 `CreateMutexW` 后读取）→
  关闭自己打开的句柄 → 激活已有窗口 → `main` 返回 `Ok(())`，**退出码 0**。
- `CreateMutexW` 返回空句柄（权限等）→ `AcquireOutcome::Unavailable`：打印诊断后不限制多开，
  产品功能不受影响（不会因为拿不到锁而无法启动）。

### 3.2 激活已有窗口（按进程身份，不按标题）

首个实例启动成功后：

1. `CreateEventW(null, false, false, L"Local\\TooDesktop.Activate.v1")` 建命名激活事件；
2. 写 `<数据目录>/instance.pid`：
   ```text
   pid=<GetCurrentProcessId()>
   started=<GetProcessTimes 的创建时间 FILETIME>
   ```
   先写 `instance.pid.tmp` 再 `rename`，第二实例不会读到半截记录；
3. 正常退出：`save_required_state()` 显式调用 `SingleInstance::cleanup()` 删除记录
   （eframe 默认 `run_and_exit` 在 `on_exit` 后 `std::process::exit(0)`，不会运行字段
   `Drop`）；guard `Drop` 仍作为兜底。删除前先确认记录里的 PID 仍是自己，避免误删新实例。

第二实例（`ERROR_ALREADY_EXISTS`）流程：

1. 读 `instance.pid` 并解析（容忍 CRLF/空白/注释/旧式裸 PID）；
2. `activation_decision()`：
   - 文件缺失/内容无效/`pid=0` → `SilentExit`（原因入日志），**绝不按窗口标题查找**；
   - `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` 打不开 / `GetExitCodeProcess != STILL_ACTIVE`
     / `GetProcessTimes` 创建时间与记录不符（PID 被复用）→ `SilentExit`；
   - 身份有效 → `ByPid`；
3. 先向命名事件 `SetEvent`（最多等 500ms 等首实例建好事件），首实例的监听线程用
   `WaitForSingleObject(250ms)` 等待，触发后置位请求并 `request_repaint`，
   `logic()` 里恢复并置前窗口（覆盖隐藏到托盘的状态）；
4. 再 `EnumWindows` + `GetWindowThreadProcessId` 收集顶层窗口，纯函数
   `select_activation_window(candidates, pid)` **只接受该 PID**：
   - 可见 + 标题 `TooDesktop` 的最大窗口；
   - 否则该 PID 内标题 `TooDesktop` 的最大窗口（隐藏到托盘）；
   - 否则该 PID 内任意可见且面积 > 0 的最大窗口；
5. 找到后 `ShowWindow(hwnd, SW_RESTORE)` + `SetForegroundWindow(hwnd)`；5s 内
   （50ms 轮询）找不到也以退出码 0 退出。

日志：

```text
[single-instance] 已向激活事件 Local\TooDesktop.Activate.v1 发信号: true
[single-instance] 已按进程身份激活已有窗口 hwnd=0x... pid=... 之前可见=... 置前成功=1
[single-instance] 收到激活请求：恢复并置前主窗口
[single-instance] instance.pid 对应的进程已不存在或身份不符（PID 可能被复用）；第二实例安静退出（不按窗口标题查找）
```

> 复审结论 P1-1 的根因（`FindWindowW(null,"TooDesktop")` 会命中同会话的 Electron 原版
> 窗口）已消除：**代码里不再有按标题的全局窗口查找**，标题只在目标 PID 内部用于
> 在 `TooDesktop` 主窗口与托盘隐藏窗口之间排序。

### 3.3 一次性/验收模式豁免

`window::should_enforce_single_instance(&args)` 是纯函数；`ONE_SHOT_FLAGS` 共 16 个
（含 `-s` / `-h` 别名），单测对每个 flag 单独与混入其它参数两种形式都断言豁免：

```text
--screenshot / -s
--skia-card / --skia-screen / --skia-probe / --skia-sweep / --skia-icon-sweep
--media-demo / --media-bench
--overlay-demo / --events-demo
--tray-icon-parity / --list-screens / --help / -h
```

交互模式（无上述 flag）→ 取锁。`--screen` / `--theme` 等普通参数不影响判定。

## 4. 关闭到托盘

### 4.1 托盘可用性状态机

| 状态 | 含义 | 关闭时 |
| --- | --- | --- |
| `Missing` | 尚未创建 / `Tray::install` 返回 `Err` | **Exit** |
| `Pending` | install 成功，500ms 通知区域自检尚未完成 | 乐观按**可用**；关闭前 `settle_tray_health` 立即 `rect()`，失败再重试 2 次（250ms）后定案 |
| `Ready` | 自检 `rect()==Some`（图标已注册） | **HideToTray** |
| `Unavailable` | 自检 `rect()==None`（Low IL/UIPI/系统策略） | **Exit**（避免藏进看不见的托盘；与上游无托盘一致） |

`close_action(TrayAvailability)` 是纯函数；单测覆盖四种状态与 `is_available()` 的一致性。

**P2-5 自检重试**：后台自检（install 后约 500ms）和关闭前 `settle_tray_health` 都按
`tray_check(registered, attempt)` 决策：首次失败 → `Retry`（250ms 后再查），累计第 3 次
仍失败才置 `Unavailable`。这样 Explorer 注册慢半拍时不会把「关闭」误判成
「关闭即退出」，同时把误判窗口限制在约 500ms 内。

### 4.2 关闭路径

| 入口 | 代码路径 | 托盘可用 | 托盘不可用 |
| --- | --- | --- | --- |
| 窗口 X / Alt+F4 | eframe `close_requested`（`logic()`） | `CancelClose` + `Visible(false)` | `prepare_exit()` 后放行（eframe 关窗） |
| Esc | `ui()` → `request_close()` | 同上 | `begin_exit()`（保存 + `ViewportCommand::Close`） |
| 顶栏关闭键 | `apply_shell_hit(Close)` → `request_close()` | 同上 | 同上 |
| 托盘「退出」 | `TrayAction::Quit` → `begin_exit()` | 保存 → 移除托盘 → 关窗 | 同（托盘已不可用） |
| `on_exit` 兜底 | eframe 直接返回/系统关机 | `save_required_state()`（幂等）→ 托盘置空 → Skia 释放 | 同 |

- **为什么需要 `CancelClose`**：eframe 0.37 在 `logic()+ui()` 之后检查
  `ViewportOutput.commands.contains(CancelClose)`；只 `Visible(false)` 不会撤销本帧的关窗
  决策，窗口仍会关闭。因此隐藏路径必须同时发 `CancelClose` + `Visible(false)`。
- 顺序严格按任务/上游：**保存窗口状态 → 移除托盘（`Tray` Drop → `NIM_DELETE`）→ 关闭窗口**；
  `quitting` 标志保证后续 `close_requested` 不再拦截。
- 最小化/隐藏时 eframe 只跑 `logic()` 不跑 `ui()`；关闭策略与托盘命令都在 `logic()`
  处理，故隐藏后托盘「打开」仍能恢复。

## 5. 窗口状态记忆

### 5.1 跟踪（上游 `getNormalBounds()` 等价物）

- 每帧 `GetWindowRect`（物理像素外框）+ `IsZoomed` + `IsIconic`；
- 非最大化、非最小化帧 → 更新 `normal` 外框；
- 最大化帧 → 保留上一份 `normal`（当前 `GetWindowRect` 是最大化外框，不能当恢复值）；
- 最小化帧 → 完全忽略（Win32 最小化帧的 `IsZoomed` 不可靠，不能清掉最大化标志）；
- 退出时写 `normal + maximized`；隐藏到托盘期间外框不变，跟踪值仍有效；
- 首帧应用恢复计划时先 `seed(normal)`，即使 `SetWindowPos` 失败也保留上一份保存值。

### 5.2 启动恢复

1. `EnumDisplayMonitors` + `GetMonitorInfoW` 取所有显示器 **`rcWork` 工作区**（物理像素，
   已扣任务栏），主屏由 `MONITORINFOF_PRIMARY` 标记；
2. `resolve_restore(saved, layout, default_size)`：
   - 无保存状态 → `None`，保持现有默认启动尺寸/位置（不强行居中）；
   - 尺寸不在 `320..=16384` → 回退主屏居中，尺寸用默认 1600×1000；
   - 外框在所有工作区内可见面积 < 25% → 回退主屏居中，尺寸尽量沿用原值并收缩到主屏；
   - 负坐标只要落在某块现存屏幕的工作区内即合法（左/上副屏）；
   - 恢复 `maximized=true` 时：先应用 `normal` 外框，再 `ShowWindow(SW_MAXIMIZE)`；
3. 首帧 `tick_window()` 用 Win32 `SetWindowPos`（物理像素）应用恢复计划；
   `SetWindowPos` 前若当前已最大化先 `SW_RESTORE`，保证 `normal` 被正确设置；
4. 恢复日志：
   ```text
   [window] 恢复上次窗口外框: x=... y=... WxH maximized=false
   [window] 保存的窗口不在任何屏幕内，回退主屏居中: x=... y=... WxH maximized=false
   ```

### 5.3 持久化降级

- Store 打开失败（例如被上游 Electron 长时间占用、schema 门拒绝）→ 打印
  `[window] Store 打开失败，窗口状态不持久化: ...`，窗口生命周期其余部分照常；
- 单个键写入失败 → 打印 `[window] 窗口状态保存失败: ...`，不阻塞退出；
- Store 读写失败不会影响关闭到托盘/单实例。

## 6. 单测清单（31 项，默认不 spawn）

命令：

```powershell
cd apps\desktop-egui
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
cargo test --lib window::tests
```

结果（复审修复后）：**31 passed / 0 failed / 0 ignored**（`finished in 0.11s`）。

| 分组 | 用例 | 覆盖 |
| --- | --- | --- |
| 互斥体命名/参数（3） | `mutex_name_is_session_local_and_contains_product_name` | `Local\` 前缀、产品名、ASCII、无反斜杠滥用 |
| | `wide_string_is_nul_terminated` | `PCWSTR` NUL 结尾、无内嵌 NUL（名称/标题共用） |
| | `mutex_does_not_take_initial_ownership` | `bInitialOwner=0`、激活超时/重试参数 |
| 单实例模式（2） | `interactive_mode_enforces_single_instance` | 交互/普通参数取锁 |
| | `one_shot_modes_are_exempt_from_single_instance` | 16 个一次性 flag 单独/混合参数全豁免 |
| PID 身份（P1-1，5） | `instance_record_round_trips_and_rejects_invalid_text` | `pid=`/`started=` 格式稳定、CRLF/空白/注释/旧裸 PID、PID 0/非数字拒绝 |
| | `activation_decision_never_falls_back_to_window_title` | 缺失/损坏/PID 不存在/身份不符 → `SilentExit`；有效 → `ByPid`，无按标题分支 |
| | `activation_window_is_scoped_to_target_pid` | 其它 PID 的同标题窗口不选；目标 PID 隐藏到托盘窗口可恢复；无标题可见窗口兜底 |
| | `activation_event_name_is_session_local_and_versioned` | `Local\` 命名空间、版本化事件名、监听/发信号超时参数 |
| | `instance_pid_file_round_trips_and_is_cleaned_up_safely` | 真实写/读 `instance.pid`（PID + 创建时间）；退出清理只删本进程记录，不误删他人记录 |
| 关闭策略/自检（3） | `close_hides_only_when_tray_is_available` | Ready/Pending→Hide；Missing/Unavailable→Exit |
| | `tray_availability_predicate_matches_close_policy` | 状态机与决策函数一致性 |
| | `tray_self_check_retries_before_declaring_unavailable` | P2-5：首次失败 Retry → 第 3 次才 Unavailable；间隔 ≥250ms |
| 边界校验（11） | `no_saved_state_means_default_startup_size` | 无状态不覆盖默认启动 |
| | `valid_bounds_on_single_screen_are_restored` | 单屏正常恢复 |
| | `negative_coordinates_on_secondary_screen_are_valid` | 左侧副屏负 x 合法 |
| | `top_secondary_screen_negative_y_is_valid` | 上方副屏负 y 合法 |
| | `removed_screen_falls_back_to_primary_center` | 副屏消失 → 主屏居中（尺寸保留） |
| | `fully_offscreen_bounds_fall_back_to_primary_center` | 完全越界回退 |
| | `partially_visible_bounds_follow_the_visibility_threshold` | 18.75% 回退 vs 31.25% 恢复 |
| | `invalid_sizes_fall_back_with_default_size` | 0/过小/过大尺寸 |
| | `fallback_preserves_maximized_flag_and_clamps_to_primary` | 回退保留最大化、尺寸收缩到主屏 |
| | `fallback_centers_on_negative_origin_primary_screen` | 主屏本身负坐标（虚拟桌面原点外） |
| | `spanning_window_uses_visible_area_across_screens` | 跨双屏窗口可见面积 |
| 状态跟踪（3） | `tracker_remembers_normal_bounds_while_maximized` | 最大化期间保留 normal |
| | `tracker_ignores_minimized_frames` | 最小化帧不清最大化标志 |
| | `tracker_seed_uses_saved_normal_bounds` | 恢复计划 seed 语义 |
| Store 持久化（4） | `bounds_round_trip_through_store_meta` | 写/读 Store、重启后读回、其它 meta 键保留 |
| | `corrupt_bounds_json_is_reported_not_silently_defaulted` | 损坏 JSON 报错 |
| | `bounds_json_shape_is_versioned_and_stable` | `window-bounds:v1` JSON 字段/前向兼容 |
| | `screen_layout_default_is_a_sane_single_primary` | 布局默认值/居中 |

> 测试数据目录使用 `apps/desktop-egui/target/window-state-tests/`（进程内唯一名，用后删除），
> 不依赖 `%TEMP%`，避免本机本机安全软件对临时目录的拒绝访问干扰。

## 7. 整仓测试结果（并行语音模块落盘前）

命令（本机本机安全软件会让既有 `logic::lively` 测试向 `%TEMP%` 写目录返回 `拒绝访问 (os error 5)`，
与本次改动无关；按上一轮报告口径把 TEMP/TMP 指到工作区）：

```powershell
cd apps\desktop-egui
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
$env:TEMP = (Resolve-Path .).Path + '\target\av-temp'
$env:TMP = $env:TEMP
cargo test
```

结果（日志 `out/window-cargo-test.log`，exit 0）：

```text
lib          : 540 passed / 0 failed / 8 ignored（共 548 项）
bin + 集成   : 26 passed / 0 failed / 15 ignored
doc-tests    : 0 passed / 0 failed
```

说明：

- 未设置 TEMP 覆盖时，本机本机安全软件使既有 `logic::lively` 8 个临时目录用例失败
  （`Os { code: 5, PermissionDenied }`），与本任务无关；设置后全绿。
- 曾观察到 1 次既有偶发 `logic::api::tests::body_limit_is_exactly_64_kibibytes` 失败
  （并行时序，与本改动无关）；单跑与随后全量复跑均通过。
- 上述全量结果产生于并行语音模块 `src/logic/voice.rs` 落盘/注册**之前**；该模块注册后整仓
  编译被其 3 个错误阻塞（`logic/voice.rs:417` E0505 等），按 lead 协调不再由本代理执行整仓验证。
- 全量测试之后，`main.rs` 只追加了「关闭前立即用 `Tray::rect()` 定案 Pending 托盘」的
  `settle_tray_health()` 小改动（约 20 行，纯字段匹配 + 赋值），未再跑整仓/`cargo check`；
  改动文件已通过 `rustfmt --check`，最终由统一验证阶段编译确认。

## 8. 像素基线（已执行，无退化）

复审修复后的 release 二进制（`cargo build --release`）实测：

```powershell
cd apps\desktop-egui
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
cargo build --release
target\release\too-desktop-egui.exe --skia-card out\review-fix\card.png
```

- `--skia-card` 输出：**差异 912 / 174,666 验证像素（容差 0）**，
  `skia-card OK（基线内）: 差异 912 ≤ 已接受基线 912`；
  `out\review-fix\card.png` SHA-256 = `AF38355DA3DA62F4B3A880DB47D1CA41699D2E9A55428A365AA789E90FEB2CDA`，
  与上一轮基线 `out\tray-verify-card.png` **逐字节相同**。
- 12 屏逐屏（`--skia-screen`，单屏基线 0.52%）全部退出码 0、PASS，且每张 PNG
  SHA-256 与 `out\tray-verify-<id>.png`（上一轮基线）**逐字节相同**：

  | 屏 | 差异 / 2,500,000 | 占比 | SHA-256（前 16 位） | 与基线同 |
  |---|---:|---:|---|---|
  | chat | 5,529 | 0.2212% | FE02E6C4BC162F9D | ✅ |
  | wardrobe | 4,055 | 0.1622% | AD805932297A7766 | ✅ |
  | show-editor | 12,773 | 0.5109% | 13775FC1FC345358 | ✅ |
  | creation-canvas | 9,485 | 0.3794% | 65C585DE855B8AB2 | ✅ |
  | settings-models | 4,711 | 0.1884% | E7E40ADFA2D31CEE | ✅ |
  | settings-runtime | 3,943 | 0.1577% | 6532ACDEFE1C7D15 | ✅ |
  | wizard | 2,603 | 0.1041% | 784FA03893737FD0 | ✅ |
  | floating-ball | 2,095 | 0.0838% | D2967CF7089839B0 | ✅ |
  | rps | 4,508 | 0.1803% | 2997C14EE51B3B13 | ✅ |
  | music-mode | 4,270 | 0.1708% | 134E7E4DC1A3AF93 | ✅ |
  | wallpaper-library | 3,299 | 0.1320% | 24C7AFA10AB76D5E | ✅ |
  | task-center | 4,110 | 0.1644% | 95C812F0086CEEA2 | ✅ |

  产物与日志在 `apps/desktop-egui/out/review-fix/`（`card.png`、`<screen>.png`、
  `<screen>.log`、`screen-hashes.json`）。

> 窗口生命周期/单实例改动不触碰 `screens`/Skia 绘制路径，实测确认零像素影响。

## 9. 真实进程冒烟（待统一验证）

建议流程（`%TEMP%` 副本 = 无 Low 标签，托盘可注册；仓库目录 = Low IL，托盘不可见）：

1. **单实例/激活（按 PID）**：
   - 把 release exe 复制到 `%TEMP%\too-window-smoke\`，`TOO_DATA_DIR` 指到独立临时数据目录，
     `--screen chat` 启动实例 A，等主窗口出现；
   - 检查数据目录出现 `instance.pid`，内容为 `pid=<A 的 PID>` + `started=<FILETIME>`；
   - `ShowWindow(hwnd, SW_MINIMIZE)`，再启动同一 exe（实例 B）；
   - 预期 B `ExitCode=0`，日志含
     `[single-instance] 已向激活事件 Local\TooDesktop.Activate.v1 发信号: true` 与
     `[single-instance] 已按进程身份激活已有窗口 hwnd=0x... pid=<A> ... 置前成功=1`；
     A 仍在运行且不再最小化；
   - **反例**：保留 A 运行的互斥体，但把 `instance.pid` 改成一个不存在/无关的 PID（或临时改名），
     再启动 B；预期 B `ExitCode=0` 且日志含 `instance.pid 缺失或内容无效` /
     `... 进程已不存在或身份不符`，**不会**激活任何同标题窗口（尤其 Electron 原版）；
   - 退出 A 后确认 `instance.pid` 已删除。
2. **关闭到托盘 / 托盘恢复**：
   - 向 A 窗口 `PostMessage(WM_CLOSE)`；预期 A 进程存活、窗口 `IsWindowVisible=false`，
     日志含 `[window] 关闭请求 → 隐藏到托盘`；
   - 向 A 的 `tray_icon_app` 隐藏窗口投递
     `WM_USER_TRAYICON(6002)` + `WM_LBUTTONUP(0x0202)`（上一轮托盘报告已验证该链路）；
     预期窗口恢复可见（`Visible(true)+Minimized(false)+Focus`）。
3. **窗口状态记忆**：
   - 用 `SetWindowPos(hwnd, ..., 120, 80, 1280, 900, SWP_NOZORDER|SWP_NOACTIVATE)`
     摆放 A，等 0.5s；
   - 托盘退出：向托盘隐藏窗口投递 `WM_COMMAND(0x0111)`，wparam 为 muda 原生命令 id
     （本菜单顺序下推算为 `1004`：`Menu::new()` 占 1000、`打开` 1001、`结束当前演出` 1002、
     分隔符 1003、`退出` 1004；若 id 不符需改为从 `#32768` 弹出菜单 `GetMenuItemID` 读取）；
   - 预期 A `ExitCode=0`；SQLite `meta['window-bounds:v1']` =
     `{"x":120,"y":80,"width":1280,"height":900,"maximized":false}`；
   - 用同一数据目录重启实例 C：预期 `GetWindowRect` 恢复为 (120,80,1280,900)，
     日志含 `[window] 恢复上次窗口外框: ...`。
   - 最大化场景：`ShowWindow(hwnd, SW_MAXIMIZE)` 后退出，DB `maximized=true`；
     重启后 `IsZoomed(hwnd)=true`，且 `normal` 外框仍为最大化前值。
4. **Low IL 无托盘回退**：
   - 从仓库目录启动 `apps\desktop-egui\target\release\too-desktop-egui.exe`（工作目录带
     Low mandatory label），等 >1s 自检；
   - 预期日志 `[tray] 警告：托盘图标未出现在通知区域...；关闭窗口将直接退出`；
   - 发 `WM_CLOSE`：预期进程退出（不驻留）、日志含
     `[window] 退出：已保存窗口状态 → 移除托盘 → 关闭窗口`；
     若 Store 也因 Low IL 不可写，记录 `[window] Store 打开失败...` 但退出仍成立。
5. **一次性模式并发豁免**：
   - 实例 A 运行时执行 `target\release\too-desktop-egui.exe --skia-card <tmp>\card.png`；
     预期该进程不取互斥体、正常完成（日志 `[single-instance] 一次性/验收模式：跳过单实例锁`），
     不会把 A 当作「已有实例」而提前退出。

本次只执行了离屏 `--skia-card` / 12 屏与纯逻辑单测，未启动真实 GUI 进程；上述冒烟
由 lead 统一执行并把日志/哈希记录补进本节（尤其要覆盖复审结论里的「Electron 原版同标题
窗口不被误激活」反例）。

## 10. 遗留与限制

1. **单实例身份记录的落点**：`instance.pid` 在**数据目录**（`TOO_DATA_DIR` 优先，否则
   `<repo>/.data/app` 或 `<exeDir>/data`）。若用户用两个不同的 `TOO_DATA_DIR` 启动同一
   session 的第二实例，互斥体会判「已有实例」但读不到对方的 PID 记录 → 第二实例安静退出
   （不会误激活，但也不会恢复窗口）。这是安全优先的取舍；如需跨数据目录激活，可改用
   `%LOCALAPPDATA%\TooDesktop\instance.pid` 的全局落点。
2. **PID 复用防护依赖创建时间**：`GetProcessTimes` 的 100ns FILETIME 与记录不一致即视为
   失效；旧式只有 PID 的记录只校验存活（仍不按标题匹配）。进程身份校验失败一律安静退出。
3. **`SetForegroundWindow` 受前台锁影响**：Windows 可能拒绝把窗口置前（返回 0），但
   `ShowWindow(SW_RESTORE)` 仍会恢复可见；命名事件备选通道也会让首实例自己
   `Focus`，通常能拿到前台。日志记录 `置前成功=0/1` 便于诊断。
4. **托盘真实菜单点击未合成**：上一轮托盘报告已说明 muda 菜单点击需内部 command id；
   本报告给出 `WM_COMMAND` 冒烟路径，但未在本次执行。菜单项 → 动作映射由
   `tray::tests::menu_ids_are_unique_and_map_to_expected_actions` 覆盖。
5. **`Pending` 的 500ms 窗口期**：P2-5 已把自检改成「首次失败 + 2 次 250ms 重试」，
   关闭路径的 `settle_tray_health` 也走同一策略；仍不能 100% 排除 Explorer 注册延迟
   超过约 1s 的极端误判，但「误退出」比「藏进看不见的托盘」更安全。
6. **多显示器混合 DPI**：全部用物理像素（`GetWindowRect`/`rcWork`/`SetWindowPos`），理论上
   跨 DPI 屏幕精确；本次未在混合 DPI 实机验证。
7. **恢复有一帧默认位置**：窗口由 `ViewportBuilder` 先以 1600×1000 内容区创建，首帧
   `tick_window()` 才 `SetWindowPos` 到保存位置；可能看到极短闪动。若需要无闪，可在
   `ViewportBuilder` 阶段用保存值（需处理 DPI 点/像素换算），本次未做。
8. **Store 不可用时无窗口记忆**：启动日志明确降级；关闭到托盘/单实例仍工作。
9. **非 Windows**：`window.rs` 提供纯逻辑与 non-Windows stub（无 Win32 单实例/几何），
   本产品当前只发布 Windows；macOS/Linux 未验证。
10. **单实例只覆盖交互模式**：`--screenshot`/`--skia-*` 等按任务要求豁免，多个采集进程可并发。

## 11. 文件清单

| 文件 | 变更 |
| --- | --- |
| `apps/desktop-egui/src/window.rs` | 窗口生命周期纯逻辑 + Win32 封装 + **31 项**单测；复审修复：PID 身份/命名事件/不按标题查找、托盘自检重试、`DEFAULT_WINDOW_SIZE` 注释 |
| `apps/desktop-egui/src/main.rs` | 单实例接线（guard 随 ShellApp）、激活事件监听/恢复、Store/恢复计划、关闭策略、外框跟踪、托盘自检重试、退出时下载器 `shutdown(2s)` |
| `apps/desktop-egui/src/logic/job.rs` | **新增**：公共 Job Object helper（`KILL_ON_JOB_CLOSE`），下载/导入复用 |
| `apps/desktop-egui/src/logic/download.rs` | 复审修复 P1-2/P2-6：子进程入 Job、`shutdown(timeout)`、跳过已完成行；单测 14 passed |
| `apps/desktop-egui/src/lib.rs` | 注册 `pub mod window;` |
| `apps/desktop-egui/src/logic/store.rs` | 仅模块文档注释：说明 `window-bounds:v1` 由 `crate::window` 维护 |
| `apps/desktop-egui/out/window-cargo-test.log` | 全仓测试日志（历史，改动后、并行语音模块落盘前） |
| `apps/desktop-egui/out/review-fix/` | 复审修复后的 `--skia-card` / 12 屏产物、日志与哈希 |
| `docs/window-lifecycle-report.md` | 本报告 |

未改动 `apps/desktop-egui/src/tray.rs`、`screens`/Skia 绘制、任何 TS/工作流文件。

## 12. 复审修复（P1-1 / P2-5 / P2-4）

### 12.1 修改点

| 项 | 修改 |
| --- | --- |
| **P1-1 单实例不再按标题查找** | 删除 `FindWindowW(null,"TooDesktop")` 激活路径。首实例写 `<数据目录>/instance.pid`（`pid=` + `started=` 创建时间，临时文件 + rename）；`save_required_state()` 显式 `cleanup()` 删除（eframe `process::exit` 不跑 Drop，Drop 仅兜底），删除前核对 PID。第二实例 `activation_decision()` 校验进程存在/创建时间，再用 `EnumWindows` + `GetWindowThreadProcessId` 只筛该 PID 的窗口（`select_activation_window`），最后 `ShowWindow(SW_RESTORE)` + `SetForegroundWindow`。记录缺失/无效/进程不存在 → **安静退出**，不回退按标题。 |
| **P1-1 命名事件备选** | `Local\TooDesktop.Activate.v1`（自动重置）：首实例 `CreateEventW` + 后台监听线程 `WaitForSingleObject(250ms)` → 置位 + `request_repaint`，`logic()` 里 `Minimized(false)+Visible(true)+Focus`；第二实例 `OpenEventW(EVENT_MODIFY_STATE)` + `SetEvent`（最多等 500ms 等事件创建）。 |
| **P1-2 子进程 Job** | 新增公共 `logic/job.rs`（`CreateJobObjectW` + `KILL_ON_JOB_CLOSE` + `AssignProcessToJobObject` + `TerminateJobObject`，照 `voice.rs` 范式）。`run_core_stream` 在持有 Job 锁时「复查 closed → spawn → assign → 入共享槽」，shutdown 串行取 Job 终止，避免退出竞态新开 Job。 |
| **P1-2 退出清理** | `Downloader::shutdown(timeout)`：`closed=true` → 取消 → 杀当前 `Child`（有界等待）→ `TerminateJobObject` → join worker（`is_finished` 轮询，超时返回 false）；幂等、未启动安全。`main.rs` 的 `save_required_state()` 最前调用 `downloads().shutdown(2s)`；退出期间跳过 `finished` 回调，避免再 spawn `too-core hardware`。 |
| **P2-5 托盘自检重试** | `tray_check(registered, attempt)` 纯函数；后台自检与关闭前 `settle_tray_health` 都是「首次失败 + 2 次 250ms 重试」后才 `Unavailable`。 |
| **P2-4 注释** | `DEFAULT_WINDOW_SIZE` 注释改为「内容区尺寸（内窗口），实际外框含标题栏/边框，略大于此值」。 |

### 12.2 新增测试

- `window::tests` 25 → **31**（6 个新用例：PID 记录往返/无效、激活决策不按标题、
  窗口筛选只认目标 PID、事件名约束、`instance.pid` 真实落盘/退出清理、托盘自检重试）。
- `logic::download::tests` **14 passed / 3 ignored**（新增
  `shutdown_is_idempotent_and_stops_worker_with_fake_child`、
  `completed_plan_rows_skip_core_and_mark_done`；注入 `FakeChild`/假核心，默认不 spawn）。
- `logic::job::tests` **2 passed**（空 Job 创建/终止；受限环境记录跳过）。
- 复审修复后 `cargo test --lib` 全量：**576 passed / 0 failed / 10 ignored**（8.9s）。

### 12.3 已知限制

- Job 分配可能因父进程已有不允许嵌套的 Job 而失败；此时日志告警，退出仍会直接
  `Child::kill`（`too-core` 当前不派生子进程，实测无孤儿风险）。
- `shutdown` 的 join 预算 2s；超时只返回 false 记录日志，子进程已先终止。
- 真实 GUI/托盘/双实例冒烟与前台锁行为待 lead 统一执行（§9）。
- 不同 `TOO_DATA_DIR` 的双实例互斥生效但无法互相激活（见 §10.1）。

> **时效说明**：本报告完成于 `cfcea34`；其后 CI 修复（ffmpeg 定位/跳过）与复审 P1 修复（单实例按 PID、下载 Job+退出清理、托盘自检重试、跳过已完成行）已合入，最终全仓测试与像素以最新提交的验证记录为准。

### 复审后的真实进程冒烟回填（`ea77cda`）

- **Low IL（仓库目录）**：托盘自检重试 3 次（250 ms 间隔）后告警 → WM_CLOSE → 保存窗口状态 → 删除 `instance.pid` → 退出，无挂死；日志含 `[download] 退出收尾：下载/导入执行器已停止（无 too-core 孤儿）`。
- **Medium IL（%TEMP% 副本）**：`[tray] 托盘图标已注册到通知区域` → WM_CLOSE → `隐藏到托盘（tray_health=Ready）`，进程存活、窗口不可见。
- **隐藏态二次启动**：A 关闭到托盘（隐藏）后启动 B → A 被恢复并置前（`visible=True, iconic=False`，`foreground=A`），B 退出码 0；激活使用 PID 身份（`已按进程身份激活已有窗口 hwnd=… pid=…`），不再按标题查找。
- **窗口记忆**：DB `meta['window-bounds:v1']={"x":338,"y":386,"width":1616,"height":1039,"maximized":false}`，重启后 `GetWindowRect=(338,386)-(1954,1425)` 完全一致。
- 证据文件：`apps/desktop-egui/out/final2-*.err.txt`（本地，未入库）。

