# 窗口生命周期能力报告（egui 新栈 · Windows）

日期：2026-11-29。范围：`apps/desktop-egui` 的**单实例**、**关闭到托盘**、**窗口状态记忆**，
以及对应的纯逻辑单测。上游行为来源 `apps/desktop/main/index.ts`；托盘模块
（`src/tray.rs`）沿用上一轮已落盘的实现，本次不改菜单/点击语义。

## 0. 当前状态（重要）

| 项 | 状态 | 证据 |
| --- | --- | --- |
| 代码实现 | ✅ 已落盘 | `src/window.rs`（新增）、`src/main.rs`、`src/lib.rs`；`src/logic/store.rs` 仅改文档注释 |
| 本任务范围单测 | ✅ **25/25 passed** | `cargo test --lib window::tests`（默认不 spawn、不建窗口/互斥体） |
| 全仓测试（并行语音模块落盘前） | ✅ **0 failed** | lib 540 passed / 8 ignored；bin + 集成 26 passed / 15 ignored；doc 0；日志 `apps/desktop-egui/out/window-cargo-test.log`。该次之后只追加了关闭前 `settle_tray_health()` 小改动，未再跑整仓（见 §7） |
| 改动文件 `rustfmt --check` | ✅ **0 diff** | `rustfmt --check --edition 2021 --config skip_children=true src/window.rs src/main.rs src/lib.rs src/logic/store.rs`（不跟随模块树；否则会检查到并行语音代理正在改的 `runtime_settings.rs`） |
| 整仓 `cargo build --release` | ⏸ **被并行 `logic/voice.rs` 阻塞** | 并行语音能力代理正在写 `src/logic/voice.rs` 并在 `logic/mod.rs` 注册；当前该文件 3 个编译错误（`logic/voice.rs:417` E0505 等），不属于本任务，未修改 |
| `--skia-card` / 12 屏像素基线 | ⏸ **未执行**（按 lead 协调，等树稳定后统一验证） | 验收口径见 §8 |
| 真实进程冒烟 | ⏸ **未执行**（同上） | 验收步骤/预期日志见 §9 |

按 lead 协调：为避免与并行语音能力代理互相踩踏，本次**不跑整仓 build/test**；整仓验证、
像素基线与真实进程冒烟在两代理都收口后由 lead 统一执行。本报告如实记录可执行部分与待验证口径。

## 1. 行为对照表

| 能力 | 上游 `apps/desktop/main/index.ts` | egui 新栈实现 | 状态 |
| --- | --- | --- | --- |
| 单实例 | `:284` `!smoke && !app.requestSingleInstanceLock()` → `app.quit()` | `window::acquire_single_instance()`：命名互斥体；第二实例退出码 0 | ✅ 单测覆盖命名/豁免；实机待统一验证 |
| 二次启动激活已有窗口 | `:289` `second-instance` → `main.show(); main.focus()` | 第二实例 `FindWindowW(None,"TooDesktop")` → `ShowWindow(SW_RESTORE)` → `SetForegroundWindow`，最多等 5s（50ms 轮询） | ✅ 同上 |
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
   - `ScreenRect` / `ScreenLayout` / `WindowBounds` / `resolve_restore()` / `BoundsTracker`；
   - `TrayAvailability` / `CloseAction` / `close_action()`；
   - Store `window-bounds:v1` 读写。
2. **Windows 系统调用封装**
   - `CreateMutexW` + `GetLastError()==ERROR_ALREADY_EXISTS`；
   - `FindWindowW` / `ShowWindow(SW_RESTORE)` / `SetForegroundWindow`；
   - `GetWindowRect` / `IsZoomed` / `IsIconic` / `SetWindowPos` / `ShowWindow(SW_MAXIMIZE)`；
   - `EnumDisplayMonitors` + `GetMonitorInfoW`（取 `rcWork` 工作区）。

关键常量：

```text
MUTEX_NAME          = Local\TooDesktop.SingleInstance.v1
WINDOW_BOUNDS_KEY   = window-bounds:v1
DEFAULT_WINDOW_SIZE = 1600×1000（外框，与 native_options 的 inner 缺省一致）
MIN_WINDOW_WIDTH/HEIGHT = 320 / 240（低于视为损坏状态）
MAX_WINDOW_DIMENSION    = 16384
MIN_VISIBLE_PERCENT     = 25（窗口外框至少 25% 面积在现存工作区内）
```

### 2.2 `src/main.rs` 接线

- **启动最早期**（CLI 解析、`--help`/`--list-screens`/`--tray-icon-parity` 之后，
  覆盖层/媒体/Skia 分支之前）：
  ```rust
  let _single_instance = if window::should_enforce_single_instance(&args) {
      match window::acquire_single_instance() {
          Primary(guard) => Some(guard),          // guard 活到 main 返回，Drop 关闭句柄
          AlreadyRunning { window } => return Ok(()), // 已激活已有窗口，退出码 0
          Unavailable(error) => { log; None }     // 互斥体不可用 → 按多开放行
      }
  } else { None };
  ```
- **进入 eframe 前**（仅交互模式；`--screenshot` 不读写窗口状态）：
  - `window::current_screens()` 枚举工作区；
  - `Store::open(logic::models::data_dir())`（失败只降级窗口记忆，不影响关闭策略）；
  - `window::load_bounds` + `window::resolve_restore` 得到 `RestorePlan`；
  - 日志打印恢复/回退原因。
- **`ShellApp` 新字段**：`store`、`restore_plan`、`restore_applied`、`bounds_tracker`、
  `tray_health`、`quitting`。原 `exit_state_saved` 保留为幂等标志。
- **`logic()` 每帧**：`tick_window()`（首帧应用恢复、之后跟踪外框）→ 托盘安装/自检 →
  `drain_tray()` → `close_requested` 策略。
- **`ui()`**：Esc / 顶栏关闭键改调 `request_close()`；F1/侧栏/绘制路径全部不变。
- **`on_exit()`**：`save_required_state()` 兜底 → 托盘置空 → `skia.shutdown()`。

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

### 3.2 激活已有窗口

- `FindWindowW(None, L"TooDesktop")` 在 `ACTIVATE_TIMEOUT=5000ms` 内每 `50ms` 重试
  （首个实例可能还在建窗）。
- 找到后：`ShowWindow(hwnd, SW_RESTORE)`（同时覆盖最小化与隐藏到托盘的窗口）→
  `SetForegroundWindow(hwnd)`。
- 日志：
  ```text
  [single-instance] 已有实例窗口已置前 hwnd=0x... 之前可见=... 置前成功=1
  [single-instance] 已有实例在运行，已激活窗口 hwnd=0x...；第二个实例退出（退出码 0）
  ```
- 5s 内找不到窗口：仍以退出码 0 退出（`window: None`），避免两个实例同时运行；
  日志说明未找到可激活窗口。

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
| `Pending` | install 成功，500ms 通知区域自检尚未完成 | 乐观按**可用**；关闭前会立即 `rect()` 定案（`settle_tray_health`） |
| `Ready` | 自检 `rect()==Some`（图标已注册） | **HideToTray** |
| `Unavailable` | 自检 `rect()==None`（Low IL/UIPI/系统策略） | **Exit**（避免藏进看不见的托盘；与上游无托盘一致） |

`close_action(TrayAvailability)` 是纯函数；单测覆盖四种状态与 `is_available()` 的一致性。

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

## 6. 单测清单（25 项，默认不 spawn）

命令：

```powershell
cd apps\desktop-egui
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
cargo test --lib window::tests
```

结果：**25 passed / 0 failed**（`finished in 0.09s`）。

| 分组 | 用例 | 覆盖 |
| --- | --- | --- |
| 互斥体命名/参数（3） | `mutex_name_is_session_local_and_contains_product_name` | `Local\` 前缀、产品名、ASCII、无反斜杠滥用 |
| | `wide_string_is_nul_terminated` | `PCWSTR` NUL 结尾、无内嵌 NUL（名称/标题共用） |
| | `mutex_does_not_take_initial_ownership` | `bInitialOwner=0`、激活超时/重试参数 |
| 单实例模式（2） | `interactive_mode_enforces_single_instance` | 交互/普通参数取锁 |
| | `one_shot_modes_are_exempt_from_single_instance` | 16 个一次性 flag 单独/混合参数全豁免 |
| 关闭策略（2） | `close_hides_only_when_tray_is_available` | Ready/Pending→Hide；Missing/Unavailable→Exit |
| | `tray_availability_predicate_matches_close_policy` | 状态机与决策函数一致性 |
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
> 不依赖 `%TEMP%`，避免本机火绒对临时目录的拒绝访问干扰。

## 7. 整仓测试结果（并行语音模块落盘前）

命令（本机火绒会让既有 `logic::lively` 测试向 `%TEMP%` 写目录返回 `拒绝访问 (os error 5)`，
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

- 未设置 TEMP 覆盖时，本机火绒使既有 `logic::lively` 8 个临时目录用例失败
  （`Os { code: 5, PermissionDenied }`），与本任务无关；设置后全绿。
- 曾观察到 1 次既有偶发 `logic::api::tests::body_limit_is_exactly_64_kibibytes` 失败
  （并行时序，与本改动无关）；单跑与随后全量复跑均通过。
- 上述全量结果产生于并行语音模块 `src/logic/voice.rs` 落盘/注册**之前**；该模块注册后整仓
  编译被其 3 个错误阻塞（`logic/voice.rs:417` E0505 等），按 lead 协调不再由本代理执行整仓验证。
- 全量测试之后，`main.rs` 只追加了「关闭前立即用 `Tray::rect()` 定案 Pending 托盘」的
  `settle_tray_health()` 小改动（约 20 行，纯字段匹配 + 赋值），未再跑整仓/`cargo check`；
  改动文件已通过 `rustfmt --check`，最终由统一验证阶段编译确认。

## 8. 像素基线（待统一验证）

当前 release 二进制尚未包含本改动（并行语音模块阻塞）。树稳定后执行：

```powershell
cd apps\desktop-egui
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
cargo build --release
target\release\too-desktop-egui.exe --skia-card out\window-card.png
```

- `--skia-card` 预期输出「skia-card OK（基线内）: 差异 912 ≤ 已接受基线 912（容差 0）」，
  且 `out\window-card.png` SHA-256 与 `out\tray-verify-card.png`（上一轮基线）
  **逐字节相同**。
- 12 屏（`chat` / `wardrobe` / `show-editor` / `creation-canvas` / `settings-models` /
  `settings-runtime` / `wizard` / `floating-ball` / `rps` / `music-mode` /
  `wallpaper-library` / `task-center`）逐屏：
  ```powershell
  foreach ($id in @('chat','wardrobe','show-editor','creation-canvas','settings-models','settings-runtime','wizard','floating-ball','rps','music-mode','wallpaper-library','task-center')) {
    target\release\too-desktop-egui.exe --skia-screen "out\window-$id.png" --screen $id
  }
  ```
  预期全部 PASS（单屏基线 0.52%），且每张 PNG SHA-256 与 `out\tray-verify-<id>.png`
  （上一轮基线，等于改动前）相同。窗口生命周期改动不触碰 `screens`/Skia 绘制路径，
  理论上零像素影响；以统一验证的实测哈希为准。

## 9. 真实进程冒烟（待统一验证）

建议流程（`%TEMP%` 副本 = 无 Low 标签，托盘可注册；仓库目录 = Low IL，托盘不可见）：

1. **单实例/激活**：
   - 把 release exe 复制到 `%TEMP%\too-window-smoke\`，`TOO_DATA_DIR` 指到独立临时数据目录，
     `--screen chat` 启动实例 A，等主窗口出现；
   - `ShowWindow(hwnd, SW_MINIMIZE)`，再启动同一 exe（实例 B）；
   - 预期 B `ExitCode=0`，日志含 `[single-instance] 已有实例窗口已置前 ... 置前成功=1`
     和 `第二个实例退出（退出码 0）`；A 仍在运行且不再最小化。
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

本次由于并行语音模块阻塞整仓 release 构建，上述步骤未由本代理执行；树稳定后由 lead
统一跑并把日志/哈希记录补进本节。

## 10. 遗留与限制

1. **`FindWindowW` 按标题匹配**：若同一会话恰好有一个 `--screenshot` 窗口（标题同为
   `TooDesktop`）在运行，第二实例可能激活它而不是交互窗口。一次性窗口本就短命；如需更严格，
   可改用窗口类名/自定义消息或进程 exe 路径过滤（未做，避免影响 winit 默认类名）。
2. **托盘真实菜单点击未合成**：上一轮托盘报告已说明 muda 菜单点击需内部 command id；
   本报告给出 `WM_COMMAND` 冒烟路径，但未在本次执行。菜单项 → 动作映射由
   `tray::tests::menu_ids_are_unique_and_map_to_expected_actions` 覆盖。
3. **`Pending` 的 500ms 窗口期**：托盘 install 成功但自检尚未完成时，关闭路径会先
   `settle_tray_health()` 立即 `rect()` 定案；仍不能 100% 排除 Explorer 注册延迟造成的误判退出，
   但「误退出」比「藏进看不见的托盘」更安全。
4. **多显示器混合 DPI**：全部用物理像素（`GetWindowRect`/`rcWork`/`SetWindowPos`），理论上
   跨 DPI 屏幕精确；本次未在混合 DPI 实机验证。
5. **恢复有一帧默认位置**：窗口由 `ViewportBuilder` 先以 1600×1000 创建，首帧
   `tick_window()` 才 `SetWindowPos` 到保存位置；可能看到极短闪动。若需要无闪，可在
   `ViewportBuilder` 阶段用保存值（需处理 DPI 点/像素换算），本次未做。
6. **Store 不可用时无窗口记忆**：启动日志明确降级；关闭到托盘/单实例仍工作。
7. **非 Windows**：`window.rs` 提供纯逻辑与 non-Windows stub（无 Win32 单实例/几何），
   本产品当前只发布 Windows；macOS/Linux 未验证。
8. **单实例只覆盖交互模式**：`--screenshot`/`--skia-*` 等按任务要求豁免，多个采集进程可并发。

## 11. 文件清单

| 文件 | 变更 |
| --- | --- |
| `apps/desktop-egui/src/window.rs` | **新增**：窗口生命周期纯逻辑 + Win32 封装 + 25 项单测 |
| `apps/desktop-egui/src/main.rs` | 单实例接线、Store/恢复计划、ShellApp 字段、关闭策略、外框跟踪、on_exit 保存 |
| `apps/desktop-egui/src/lib.rs` | 注册 `pub mod window;` |
| `apps/desktop-egui/src/logic/store.rs` | 仅模块文档注释：说明 `window-bounds:v1` 由 `crate::window` 维护 |
| `apps/desktop-egui/out/window-cargo-test.log` | 全仓测试日志（改动后、并行语音模块落盘前） |
| `docs/window-lifecycle-report.md` | 本报告 |

未改动 `apps/desktop-egui/src/tray.rs`、`screens`/Skia 绘制、任何 TS/工作流文件。
