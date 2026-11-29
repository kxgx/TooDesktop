# 壁纸 / 衣橱媒体操作异步化报告（复审 P1 + P2）

> 范围：`apps/desktop-egui/` 的交互层（`main.rs`、新 `media_worker.rs`、两个 Live 状态机的远程状态接口）与媒体后端退出收尾；以及本报告。
> 未改屏幕绘制、TS、工作流。基线 HEAD：`7064921`。
>
> 结论：UI 线程不再直接调用 `PlaybackController::play/next/stop/apply_outfit/tick`、
> `AssetService::import_files` 或 `DesktopMedia::open/close`。所有媒体操作进入单一 worker
> 线程串行执行，UI 只 `enqueue` 命令、非阻塞读取事件并显示「正在…」/错误文案。退出时先发
> `Shutdown` 并有界 join 2 s；worker 内停止 Lively，`Host::stop` 失败也会清理 Store 的
> `activeMode`（复审 P2）。空闲态 12 屏与 `--skia-card` 像素逐字节不变。

## 1. 复审问题

### P1：UI 线程同步执行媒体操作

改造前 `main.rs` 的 UI 线程直接执行：

| 入口 | 同步调用 | 最坏耗时来源 |
|---|---|---|
| 壁纸卡片「设为桌面」 | `WallpaperLive::apply` → `PlaybackController::play` → `LivelyBackend::apply` | Lively 就绪 12 s、旧布局清理 30×100 ms、截图确认 12×700 ms |
| 壁纸「停止」 | `WallpaperLive::stop` → `PlaybackController::stop` → `LivelyBackend::stop` | CLI 调用/引擎关闭等待 |
| 衣橱「设为桌面」 | `WardrobeLive::apply` → `PlaybackController::apply_outfit` → Lively | 同上 |
| 衣橱装扮选择 | `WardrobeLive::select` → Store 写入 + 状态回读 | SQLite I/O |
| 导入壁纸/视频 | `WallpaperLive::import_paths` / `WardrobeLive::import_videos` → `AssetService::import_files` | 大文件复制 + ffprobe + 缩略图生成，随文件大小线性增长 |
| 每秒 tick | `DesktopMedia::tick` → `PlaybackController::tick`，`Advance` 时再 `next` → `play` | 可再次进入 12 s Lively 路径 |
| 进入两屏 | `DesktopMedia::open`（第二个 Store + 宿主装配） | SQLite/路径探测 |
| 退出 | `DesktopMedia::close` → Lively 关闭等待 | 最长 8 s 关闭等待 |

`WallpaperLive` / `WardrobeLive` 原本是「同步调用后端 + 状态更新」的状态机，所以
`rfd` 虽已在后台线程选择文件，选择完成后的导入处理仍回到 UI 线程阻塞。

### P2：`Host::stop` 失败时 `activeMode` 残留

旧 `on_exit` → `DesktopMedia::close` → `PlaybackController::close` → `MediaRuntime::close`。
`MediaRuntime::stop` 失败时 `PlaybackController::stop` 不会执行 `machine.stop`，
`desktop-playback:v1` 里的 `activeMode` 可能继续保留。应用退出后再启动会把桌面误判为
「仍在播放」。

## 2. 改造结构

```
UI 线程（main.rs）                         worker 线程（media_worker.rs）
─────────────────────                     ─────────────────────────────
enqueue(MediaCommand) ─── mpsc ──────────> 单线程串行：
try_recv() <────────────── mpsc ──────────   DesktopMedia / PlaybackController
  │                                             ├─ Store（打开/读取/写入）
  ├─ 只更新 WallpaperLive / WardrobeLive       ├─ LivelyBackend（启动/应用/停止/关闭）
  │  的纯数据（busy / notice / snapshot）      ├─ NativeClientFactory
  └─ 绘制仍走 screens::render_screen          ├─ AssetService::import_files
                                               └─ tick（轮播推进）
```

### 2.1 新增 `src/media_worker.rs`

- `MediaCommand`：`ApplyWallpaper`、`StopWallpaper`、`ApplyOutfit`、`SelectOutfit`、
  `Import`、`Tick`、`RefreshWallpaper`、`RefreshWardrobe`、`Shutdown`。
- `MediaBackend`：worker 独占的媒体端口（生产实现 `DesktopMediaBackend`，测试注入假后端）。
- `MediaEvent`：状态快照 + 操作结果 + 命令序号（UI 用来忽略被后续操作取代的旧结果）。
- `CommandQueue`：合并/去重/取消语义。
- `TickGate`：1 s 时间边界，到点只放行一次，失败不立即重试。
- `MediaWorker`：懒启动；首次 `enqueue` 才创建线程，线程内才 `DesktopMedia::open`。
  `try_recv` 非阻塞；`shutdown_bounded` 发 `Shutdown` 后轮询 `JoinHandle::is_finished`。

### 2.2 UI 线程改动（`main.rs`）

- `ShellApp.desktop_media: Option<DesktopMedia>` → `media: MediaWorker`。
- `sync_live_state` 只入队 `RefreshWallpaper` / `RefreshWardrobe`，不再在 UI 读 Store。
- `tick_desktop_media` 只经 `TickGate` 入队 `Tick`；`media_needs_tick` 由事件回传。
- `handle_wallpaper_action` / `handle_wardrobe_action` 只解析目标并入队，UI 立即返回；
  `begin_remote` 显示「正在设置壁纸…」「正在停止桌面…」「正在设为桌面…」「正在导入…」。
- `poll_import_pick` 拿到路径后 `enqueue_import`，导入在 worker 执行。
- `drain_media_events` 在 `logic` 中每帧处理（窗口隐藏/最小化也跑），更新 busy/notice/
  状态快照；`request_repaint` 由 worker 通过 `egui::Context` 克隆主动唤醒。
- `on_exit` 第一件事是 `shutdown_media_worker()`（`Shutdown` + 2 s 有界 join）。

### 2.3 状态机改动（`wallpaper_live.rs` / `wardrobe_live.rs`）

仅新增远程状态接口，**绘制代码未改**：

- `begin_remote(message)`：只设 `busy + notice`，不碰后端。
- `apply_remote_state(...)`：替换库/当前项/选中装扮/日常/应用态。
- `finish_remote(notice)`：清 busy 并写最终提示。
- `set_remote_notice(...)`：刷新失败时不覆盖进行中操作的 busy。
- `resolve_apply(index)`：从已同步素材库解析目标（越界回落第一张）。

原同步方法保留给既有单测和注入假端口使用；新增静态守护用例确保 `main.rs` 不调用它们。

## 3. 命令队列语义

| 场景 | 行为 |
|---|---|
| 连续 `ApplyWallpaper` | 队列中只保留最后一个（last wins）；正在执行的同步调用无法中断，执行完成后才轮到最新一条 |
| `ApplyWallpaper` / `StopWallpaper` 交错 | 壁纸意图最后一次胜出；后到的 `Stop` 取消尚未开始的 Apply，后到的 Apply 取消尚未开始的 Stop |
| 连续 `ApplyOutfit` / `SelectOutfit` | 同类只保留最后一个 |
| 连续 `RefreshWallpaper` / `RefreshWardrobe` | 同类合并，避免 tick 每秒刷新堆积 |
| 相同 `Import`（同目标同路径） | 去重；不同路径的导入按顺序串行执行 |
| `Tick` | worker 忙、刚执行完命令或有其它待执行命令时**直接丢弃**，不排队；不会形成 tick 积压 |
| `Shutdown` | 清空待执行队列，worker 内关闭媒体宿主；之后不再接受新命令 |
| 过期结果 | 每条事件带 `seq`；UI 只让「最后入队的操作」结束 busy/显示最终提示，旧结果只应用状态 |

## 4. 改造前后对比

### 4.1 调用位置

| 操作 | 改造前 | 改造后 |
|---|---|---|
| 打开媒体后端/Store | UI 线程 `ensure_desktop_media` | worker 首次执行命令时 `DesktopMedia::open` |
| 应用/停止壁纸 | UI 线程 `PlaybackController::play/stop` | worker 串行执行 |
| 应用/选择装扮 | UI 线程 `PlaybackController::apply_outfit` / `outfit_select` | worker 串行执行 |
| 导入 | UI 线程 `AssetService::import_files`（rfd 之后） | worker 执行复制/ffprobe/缩略图/绑定 |
| 每秒 tick | UI 线程 `PlaybackController::tick`，可再触发 `play` | worker 执行；UI 只入队，忙时丢弃 |
| 刷新两屏状态 | UI 线程读 Store | worker 读 Store 后回传快照 |
| 退出 | UI 线程 `DesktopMedia::close` | `Shutdown` → worker 内 `DesktopMedia::shutdown`，UI 有界 join 2 s |

### 4.2 阻塞实测

本地没有 Lively 成功链路（见 §6），因此“改造前”按代码常量给出上界，并用注入慢后端做
等价的 A/B：

- 代码常量（`src/logic/lively.rs`）：`STARTUP_TIMEOUT_MS = 12_000`；旧布局清理
  `LAYOUT_ATTEMPTS=30 × LAYOUT_DELAY_MS=100` = 3 s；截图确认
  `VERIFY_ATTEMPTS=12 × VERIFY_DELAY_MS=700` = 8.4 s；单次 CLI 上限 8 s。
  任务描述“最长十余秒”与 12 s 启动路径一致；实际最坏可超过 12 s。
- 注入 300 ms 慢后端的等价 A/B（debug 测试 `media_worker::tests::old_synchronous_ui_path_blocks_while_worker_enqueue_does_not`）：
  - 旧路径：UI 线程直接调用 `WallpaperLive::apply` → **阻塞 300.4995 ms**；
  - 新路径：同一 300 ms 操作在 worker，UI `enqueue` → **142.7 µs**，结果约 302 ms 后回传。
- 同测试组 `worker_enqueue_returns_before_slow_media_call_finishes` 实测：
  UI `enqueue` **78 µs**，结果回传 **302.2068 ms**。
- 导入：不再有固定 UI 阻塞；耗时由文件复制 + ffprobe + 缩略图决定，全部在 worker。

> 说明：上述微秒级数字来自 debug 测试进程（release 测试二进制在本机被安全策略拦截，
> 见 §6.3）；`enqueue` 路径本身只做一次 `mpsc::send`，release 下开销同量级或更小。

## 5. 退出与 P2

- `MediaWorker::shutdown_bounded(2s)`：发 `Shutdown` 后每 5 ms 检查线程是否结束；
  超过 2 s 返回 `false`，`on_exit` 记录日志后继续退出，不无限等待。
- worker 收到 `Shutdown` 后清空待执行队列，调用 `DesktopMedia::shutdown()`：
  - `PlaybackController::shutdown` 先 `host.stop()`，**无论成功与否**都执行
    `machine.stop(store)` 清 `activeMode`，再 `host.close()`；
  - `Host::stop` 错误返回给 worker，worker 记录
    `[desktop-media] 退出关闭媒体宿主失败（activeMode 已清理）: …`。
- 普通「停止」仍保留原 P4a 语义（`failed_restore_keeps_active_mode_and_reports_restore_failed`）：
  非退出场景恢复失败不覆盖最后成功配置；只有退出收尾强制清 `activeMode`。
- 若退出时 worker 正在执行不可中断的 12 s Lively 调用，2 s join 可能超时；日志会记录
  「同步媒体调用仍在进行，进程退出」。这是有界退出与同步 Lively API 的已知边界。

## 6. 测试

### 6.1 新增/覆盖的用例

| 测试组 | 覆盖 |
|---|---|
| `media_worker::tests::queue_*` | 连续 Apply 最后一条胜出、Stop 取消待执行 Apply、Apply 取消待执行 Stop、Tick 忙/有积压时丢弃、Import 去重、Shutdown 清队列并拒绝后续命令 |
| `media_worker::tests::worker_*` | worker 串行执行（`max_in_flight == 1`）、慢调用不阻塞 UI enqueue、忙时 Tick 丢弃、tick 失败不自动重试、Shutdown 有界 join 与后端关闭、慢调用期间 50 ms join 超时且随后可完成 |
| `media_worker::tests::tick_gate_*` | 到点只推进一次、失败后不立即重试、reset 后可重新调度 |
| `media_worker::tests::ui_thread_source_never_calls_synchronous_media_apis` | 静态守护：`main.rs` 不出现 `DesktopMedia` / `PlaybackController` / `AssetService` / `import_files(` / `.apply_outfit(` / Live 同步方法 |
| `media_worker::tests::old_synchronous_ui_path_blocks_while_worker_enqueue_does_not` | 旧同步路径 vs 新 worker 路径的 A/B 阻塞测量 |
| `desktop_media::tests::shutdown_clears_active_mode_even_when_host_stop_fails` | P2：假宿主 `stop` 失败仍清 `activeMode`，并保留错误文案 |
| 既有 `wallpaper_live` / `wardrobe_live` / `playback` / 像素单测 | 无回归 |

### 6.2 命令与结果

```powershell
# 运行环境已提供 SKIA_BINARIES_URL（本地缓存）；以下不写死本机路径。
cd apps/desktop-egui
$env:TEMP = "target/av-temp"; $env:TMP = $env:TEMP
cargo test --lib -- --test-threads=1
# 结果：681 passed / 0 failed / 10 ignored

cargo test --release --test p9_wallpaper_wardrobe -- --ignored --nocapture
# 结果：2 passed（本机无 Lively，成功链路按设计 skip）

cargo fmt --check          # exit 0
cargo check --release --all-targets   # exit 0
cargo build --release      # exit 0
```

### 6.3 本机安全软件导致的 release 测试拦截（如实记录）

- 本机运行**安全软件**（含实时防护/行为引擎）。release lib 测试
  二进制被其拦截：
  1. 既有 `target/` 的 release lib 测试二进制：`CreateProcess` 返回
     `os error 5（拒绝访问）`，进程未执行；链接器当时也无法重新写入该 exe
     （`LNK1104: 无法打开文件`），说明文件被安全软件占用/管控；
  2. 新建 `CARGO_TARGET_DIR=target/av-verify-media` +
     `CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=1` + `TEMP/TMP=target/av-temp`：
     编译成功，执行同样被拒绝；
  3. 复制测试 exe 到 `target/debug`、`target/av-temp`、系统临时目录：同样拒绝；
  4. 对测试 exe 做独占打开：`Access to the path … is denied`；
  5. debug profile 测试二进制可执行。
- 结论：release 测试二进制被本机安全软件拦截，非用例失败；debug 全量 681 passed 已覆盖同一
  套 lib 用例，release 侧由 `cargo check --release --all-targets`、`cargo build --release`
  和像素验收兜底。
- 在新增 A/B 测量用例**之前**，release lib 全量也曾跑通：
  `680 passed / 0 failed / 10 ignored`（`--test-threads=1`，`TEMP/TMP=target/av-temp`）。
  release 的 `p9_wallpaper_wardrobe`（2 passed）也可执行，说明拦截与具体二进制大小/内容
  相关，而非所有 release 测试程序。

> 首次全量测试若遇到临时目录写入 `os error 5`，设置 `TEMP/TMP=target/av-temp` 即可；
> 这是本机对系统临时目录的写入限制，与代码无关。

### 6.4 真实链路（`#[ignore]`）

- `real_backend_without_lively_reports_upstream_text_and_rolls_back`：真实 Store +
  `MediaRuntime`，本机缺 Lively 时应用失败文案仍为
  `找不到 Lively 壁纸引擎，请先运行环境安装`，`activeMode` 回滚为 `None`。**通过**。
- `real_wallpaper_and_wardrobe_chain`：本机无 Lively，打印 skip 后返回。**通过**。
- 本机仍没有 Lively 安装，因此真实成功应用耗时未能在本机计时；12 s/3 s/8.4 s 上界来自
  `lively.rs` 常量与任务给出的“十余秒”复现描述。

## 7. 像素验收

最终 release 二进制（`cargo build --release` 后）输出到
`apps/desktop-egui/out/media-async-screens-final/`：

- 12 屏 `--skia-screen` 主 PNG 与 `*-diff.png` 全部与 `out/p9-idle-final/` **SHA-256 相同**
  （chat / creation-canvas / floating-ball / music-mode / rps / settings-models /
  settings-runtime / show-editor / task-center / wallpaper-library / wardrobe / wizard）。
- `--skia-card`：**差异 912 / 174,666（容差 0）**，与
  `out/p9-idle-final/skia-card.png` SHA 相同：
  `af38355da3da62f4b3a880db47d1ca41699d2e9a55428a365aa789e90feb2cda`。
- 复验命令：

```powershell
cd apps/desktop-egui
foreach ($s in @('chat','creation-canvas','floating-ball','music-mode','rps',
                 'settings-models','settings-runtime','show-editor','task-center',
                 'wallpaper-library','wardrobe','wizard')) {
  & target/release/too-desktop-egui.exe --skia-screen "out/media-async-screens-final/$s.png" --screen $s
}
& target/release/too-desktop-egui.exe --skia-card out/media-async-screens-final/skia-card.png
```

## 8. 改动文件

| 文件 | 改动 |
|---|---|
| `src/media_worker.rs`（新） | 单 worker、命令队列、合并/去重、TickGate、事件、假后端测试 |
| `src/main.rs` | UI 只入队/读事件；rfd 后导入入队；每秒 tick 入队；`on_exit` Shutdown + 2 s join |
| `src/wallpaper_live.rs` | 远程状态接口（begin/apply_remote_state/finish/resolve_apply），绘制未改 |
| `src/wardrobe_live.rs` | 远程状态接口，绘制未改 |
| `src/desktop_media.rs` | 新增 `shutdown()`（P2 收尾）与对应测试 |
| `src/logic/playback.rs` | 新增 `PlaybackController::shutdown()`：`Host::stop` 失败仍清 `activeMode`；既有 `stop/close` 语义未改 |
| `src/lib.rs` | 注册 `media_worker` 模块 |
| `docs/media-async-report.md`（新） | 本报告 |
| 其它 12 个既有文件 | `cargo fmt` 仅移除 EOF 多余空行（无代码/像素变化），用于使 `cargo fmt --check` 通过 |

## 9. 遗留与边界

1. **运行中的同步 Lively 调用不可中断**：队列只能合并尚未执行的命令；已经进入
   `LivelyBackend::apply` 的 12 s 启动/8.4 s 校验无法从 UI 侧取消。连续 Apply 的体验是
   “最后一次生效”，但前一次仍在 worker 内跑完。
2. **退出 2 s 有界 join**：若退出瞬间正在执行 Lively 调用，worker 可能来不及在 2 s 内
   处理 `Shutdown`；此时进程退出，Lively 关闭/`activeMode` 清理可能未完成。日志会明确记录。
   这是为“不冻结退出”付出的有界等待边界。
3. **后端打开失败不自动重试**：worker 首次 `DesktopMedia::open` 失败会向 UI 报错并保持
   worker 存活，后续命令继续报同一错误；用户重新进入两屏/重新点击可再次触发（底层仍是
   同一个已失败的 factory，需重启进程才能恢复）。本机无 Store 损坏场景，未做自动重建。
4. **本机无 Lively**：真实成功链路仍留 `#[ignore]` 用例；目前以假后端 + 真实失败链路
   覆盖回滚/文案/P2，真实 12 s 启动耗时未现场复测。
5. **UI 自动化点击**：未做真实鼠标回放；命中区、队列、事件、像素覆盖层由单测与静态守护
   覆盖，启动冒烟未在本轮重复。


> **像素基线口径说明**：本报告与复审沟通中出现的两套数字来自不同路径——`--skia-screen`（容差 0，直接离屏渲染）为 5529/4055/12773/3299 等；`--screenshot`（窗口路径，±2 通道容差）为 4370/3431/10399/2959 等。两者各自与历史一致；**权威零回归证据是 12 屏主 PNG + 热力图 SHA 与基线文件 0 mismatch**，以及 `--skia-card` 912 不变。
