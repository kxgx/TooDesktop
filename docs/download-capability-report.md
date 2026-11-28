# 「设置 → 模型」真实下载 / 导入能力报告

> 日期：2026-11-29
> 范围：`apps/desktop-egui/`（新增 `src/logic/download.rs`、`settings_models.rs` 接线、
> `Cargo.toml` 的 `rfd` 依赖）与 `docs/`。
> 未改 TS、工作流、`native/too-core`，未做 Git 操作；其他屏的绘制代码未动。
>
> 结论：**「开始下载」不再占位**——由真实 `models::plan_downloads` 生成队列，
> 逐项调用 `too-core download`，解析 NDJSON 进度，支持暂停（杀子进程、断点保留）/
> 继续 / 失败重试；完成后自动重扫模型目录（0/7 → N/7）。「导入模型包…」用 rfd
> 选择文件并调用 `too-core import` 落到 `models/`。**空闲态像素与改动前逐字节相同**，
> `--skia-card` 仍 912，12 个 Skia 屏的 PNG SHA-256 全部不变。

---

## 1. 先看结论

| 项 | 结果 |
|---|---|
| 一键下载 | ✅ 真实队列 + `too-core download`（多镜像/断点续传/SHA-256 校验全部由核心负责） |
| 进度 | ✅ 逐行解析 `downloading` / `verifying` / `moving`，维护逐项 `have` 与汇总字节/速度/阶段 |
| 暂停 / 继续 | ✅ 终止当前子进程并保留 `<目标>.partial`；「继续下载」重新计划后由核心自动续传 |
| 失败重试 | ✅ 失败项不阻断后续项；「重试」重新生成计划，已完成项自动排除 |
| 完成刷新 | ✅ 整轮结束（完成/失败/暂停）回调重新 `ModelScreenData::load()`，头部真实变为 N/7 |
| 压缩包落位 | ✅ 下载完成后调用 `too-core import`，成功后删除 `models/.downloads/<包>` |
| 对话模型 | ✅ 下载成功后写 `models/llm/selected.json`（`{"file":"<名称>"}`） |
| 手动导入 | ✅ rfd 同步 API + 后台线程；`too-core import`；取消安静、失败显示核心中文文案 |
| 默认测试 | ✅ 不 spawn 子进程；515 lib 用例通过（共 541 个非 ignore 用例），0 失败 |
| 真实链路（`#[ignore]`） | ✅ 3 个用例全部通过：真实 HTTPS 下载 + 续传 + 校验失败清理 + 重试、慢速流暂停杀进程、真实 import |
| 像素 | ✅ `--skia-card` **912 / 174,666**（与已接受基线一致）；12 屏差异逐项等于改动前；settings-models PNG SHA-256 `E7E40ADF…A7DF63` 与改动前完全相同 |
| 格式/构建 | ✅ `cargo fmt --check`、`cargo check --all-targets`、`cargo build --release` 全部通过 |
| 环境 | 本机默认 `%TEMP%` 不可写：`logic::lively` 8 个既有用例会 PermissionDenied（与本任务无关）；把 `TEMP/TMP` 指到工作区可写目录后全绿。见 §5.4 |

---

## 2. 变更范围

| 文件 | 变化 |
|---|---|
| `apps/desktop-egui/src/logic/download.rs` | **新增**（约 1,800 行，含测试）：下载执行器、进度解析、状态机、错误文案、import 封装 |
| `apps/desktop-egui/src/logic/mod.rs` | +1 行 `pub mod download;` |
| `apps/desktop-egui/src/settings_models.rs` | 接线：真实计划、进度区、暂停/继续/重试、完成重扫、rfd 导入、导入结果行；新增单测 |
| `apps/desktop-egui/Cargo.toml` | + `rfd = { version = "0.15", default-features = false }`（解析到 0.15.4） |
| `apps/desktop-egui/Cargo.lock` | 构建自动更新（新增 rfd 及其 `log`；同时记录了工作区里并行任务已有的 `tray-icon` 依赖） |
| `docs/download-capability-report.md` | 本报告 |

> 工作区同时存在另一条并行任务的 `src/tray.rs`、`lib.rs/main.rs`、`tray-icon` 改动；
> 本报告与本次验收**只覆盖 download/import 相关文件**，未修改它们。

---

## 3. 能力实现

### 3.1 下载队列：`models::plan_downloads` → `DownloadSeed`

```rust
pub fn plan_seed(models_dir: &Path, vram_gb: f64, ready: &[ModelKind]) -> DownloadSeed
```

- 推荐项：`models::recommended_items(vram, ready, catalog())`，与 `model-download.ts`
  `recommendedDownloads` 的显存分档一致（对话模型按显存选档；≥6 GB 选 TTS 否则备用声音；
  ≥8 GB 才加生图三件套）。
- 计划：`models::plan_downloads`（逐文件大小、`.partial` 已有字节、解压余量 1.5×、
  512 MiB 缓冲、卷剩余空间）。
- 参考机（RTX 4070 Ti SUPER 15.7 GB、0/7 就绪）：**8 个文件、合计 21,545,024,048 B（20.1 GB）**，
  有单测钉住。

### 3.2 子进程调用（NDJSON）

`download.rs` 自己起子进程（不在 `core::run` 上加超时，避免大文件被 30 s 误杀）：

```text
too-core download --out <目标> --bytes <N> --sha256 <hex> --url <u1> [--url <u2> ...]
```

- **多镜像**：catalog 里的 `urls` 全部按 `--url` 依次传入；轮转/每源重试由核心负责。
- **断点续传**：核心固定写 `<目标>.partial`，本层不实现 Range/重试/哈希；
  暂停后重新计划时 `models::plan_downloads` 会把 `.partial` 字节计入 `have`。
- **关于 `--resume`**：too-core 的契约中**没有**这个参数（传了会被 clap 判为 `bad_args`），
  续传是写 `<目标>.partial` 后自动生效；本层据此不传 `--resume`，也未传 `--temp`
  （`download` 忽略该参数）。
- 输出按行解析：复用 `logic/core.rs` 的 `parse_line`（`Progress` / `Success` / `Failure`）。
  进度字段 `completedBytes` / `totalBytes` / `bytesPerSecond` / `phase` 映射为
  `DownloadProgress`。非 JSON/噪声行忽略，结果行的 `op` 与请求不一致按 `core_no_result`。
- `stderr` 置空、`CREATE_NO_WINDOW`，与既有桥一致，不弹控制台。

压缩包下载完成后：

```text
too-core import --file <models/.downloads/包> --models <models 根>
```

- 用同一套 NDJSON 流读取（`name` / `stage` / `progress`），阶段文案直接显示；
- `imported` 非空 → 删除包并把该项标 Done；
- `imported` 为空 → 用 `解压没有成功：<skipped[0].reason>` 走「下载好了但没能解压」文案。

对话模型（非 archive）成功后写 `models/llm/selected.json`：

```json
{"file":"Qwen3.5-9B-Q4_K_M.gguf"}
```

### 3.3 状态机（`DownloadState`）

```text
Idle ──开始下载(有推荐项)──▶ Planning ──worker──▶ Running
                                                    │
                     ┌──────────────────────────────┼──────────────────┐
                     ▼                              ▼                  ▼
                   Done                          Failed             Paused
             (全部成功/计划空)              (≥1 项失败，其余跑完)   (用户暂停)
                     ▲                              │                  │
                     └────────── 继续/重试：重新计划（已完成项排除）────┘
```

字段：

| 字段 | 含义 |
|---|---|
| `phase` | `Idle / Planning / Running / Paused / Failed / Done` |
| `rows[]` | 逐文件：`id/kind/file/bytes/have/license/source/phase/message/stage` |
| `current` | 当前项下标（`current_row()` 直接给 UI 用） |
| `total_bytes / completed_bytes / bytes_per_second` | 汇总进度与当前项速度 |
| `planned_files / prepared_files` | 「准备中 x / y」：y=计划文件数，x=计划时已完整就位的文件数 |
| `error` | 第一条失败文案（失败态红色行） |

`apply_progress` 的两个契约细节：

1. `verifying` / `moving` 的 `completedBytes` 是**校验/改名进度**（从 0 重新计），
   不是下载字节；进入这两个阶段说明 `.partial` 已完整，故 `have = bytes`
   （单测钉住「进度不能回落到 0」）。
2. 进入校验时把当前项速度清零，UI 显示「正在检查 X 模型」而不是旧速度。

### 3.4 取消与失败重试

- `Downloader::pause()`：`cancel` 原子标记 + 对共享槽里的 `Child` 调 `kill()`。
  读取线程/`BufReader` 随 stdout 关闭自然结束；后台线程收尾为 `Paused`，
  当前行 `have` 用 `<目标>.partial` 的实际大小刷新。
- 收尾窗口也检查取消：`reap_child` 先把手柄移出共享槽再等待（避免 UI 卡在锁上），
  每 10 ms 看一次取消标记；暂停发生在「结果行已到、进程尚未退出」时也能落成 Paused。
- 失败项继续跑后面的项（上游 `LocalModelDownloads.run` 行为）；整轮结束若任一项失败则
  `phase=Failed`，红色行显示第一条失败文案，按钮变「重试」。
- 重试不保留旧队列：重新按**当前**已就绪状态生成计划，已完成的文件/类别被排除；
  下载到一半的文件靠 `.partial` 续传。
- 磁盘不足在启动前拦截，文案逐字同上游：
  `磁盘空间不够：还要 {need}，模型所在磁盘只剩 {free}。清出空间后再点「开始下载」`。

### 3.5 失败文案（`downloadFailure` 逐条对齐）

| 核心错误 | UI 文案 |
|---|---|
| `disk_full` / 含「磁盘空间」 | `磁盘空间不够，清出空间后点「继续下载」` |
| 缺少/缺失/不全/损坏 + 组件 | `应用缺少必需的组件，这一项没能装好，请重新安装应用后再试` |
| 含「解压 / 压缩包 / 认不出」 | `下载好了但没能解压，点「重试」重新下载这一项` |
| 所有 URL 都在 `github.com` | `语音识别/备用声音/这一项暂时下不了（连不上 GitHub），可以先打字聊天；网络好了点「重试」` |
| 其余 | `网络断了或太慢，已下的部分会保留，点「重试」接着下` |

### 3.6 设置屏接线

`settings_models.rs`：

- `draw()` 每帧把 `data.download` 换成 `download::downloads().state()` 的实时快照，
  再走**同一条** `draw_with_import` 像素路径；`draw_with`（测试夹具）仍按空闲态。
- `interact()` 新增/保持 4 个**不可见命中区**（几何与绘制常量共用）：

  | 命中区 | 行为 |
  |---|---|
  | 打开模型文件夹 | 原实现不变 |
  | 重新检测 | 原实现不变（`ModelScreenData::load()`） |
  | 一键下载主按钮 | Idle/Paused/Failed → 生成计划并启动；Running → 暂停；Planning/Done → 忽略 |
  | 手动区 summary 行 | 打开 rfd 文件选择器（导入模型包） |

- 进度区按状态切换（空闲态保持原文案/按钮/无进度条，像素不变）：

  | 阶段 | 标题 | 说明行（13px 两行） | 主按钮 | 进度条 |
  |---|---|---|---|---|
  | Idle | `一键下载本地模型` | `对话、听懂你说话、TA 的声音、生图 · 共 20.1 GB · 约 34 分钟 · 存到模型文件夹 · 生图模型仅限个人非商业使用`（原文案） | `开始下载` | 不画 |
  | Planning | `正在下载` | `准备中 x / y` + `{类别} · 共 {大小}` | `准备中…` | 底轨 + 比例 |
  | Running | `正在下载` | 校验/安装：`正在检查{X}模型` / `正在装好{X}模型`；有速度：`已下载 A / B` + `速度 C · 还要{D}`；无速度：`正在连接…` | `暂停` | 实时比例 |
  | Paused | `已暂停` | `已下载 A / B` + `点「继续下载」接着下` | `继续下载` | 保留 |
  | Failed | `有几项没下好` | 第一条失败文案（红）+ `已下载 A / B` | `重试` | 保留 |
  | Done | `本地模型都装好了` | `N / M 已就绪` | 不画（上游完成态无按钮） | 不画 |

- 整轮结束回调：`ModelScreenData::load()`（too-core hardware + 扫 `models/**`）后
  `*lock_data() = loaded` 并 `request_repaint()`；头部 `0 / 7` 变为真实 `N / 7`。
- 后台线程通过 `egui::Context::request_repaint()` 推进重绘（`Context` 跨线程安全）。

### 3.7 手动导入（rfd + too-core import）

- `start_import()` 在 `std::thread::spawn` 里调用**同步** rfd：
  标题 `选择下载好的模型文件`，过滤器 `gguf/onnx/bz2/gz/tgz/zip`，可多选。
- 选择后调用 `download::import_files(&paths, models_dir, progress, 6h)`：
  `too-core import --file … --models …`；进度阶段映射到手动区。
- 取消（关掉对话框/没有选文件）：**安静恢复**，与上游 `paths.length === 0` 一致。
- 结果：`已导入：{去重文件名}` / `未导入 {name}：{reason}`（多条用「；」连接，
  超出单行宽度按字符截断加 `…`）；失败（核心错误）红色显示核心中文文案。
- 导入中 summary 换成真实阶段（`正在选择文件…` / `正在解压：…` / `正在放入：…`），
  下方显示 `{name}（{百分比}%）`；完成后自动重扫模型状态。
- 与下载互斥：下载期间点导入 → 红色提示 `正在下载模型，先暂停下载再导入`；
  导入期间点开始下载 → 下载卡红色提示 `正在放入模型，请等这一批完成`（上游同一句）。

---

## 4. 测试

### 4.1 默认不 spawn（`cargo test`）

所有用例默认**不启动真实子进程**（与 `logic/core.rs` 同一守卫：测试里
`TOO_TEST_SPAWN_CORE` 未设置时直接返回 `core_missing`）。

`logic/download.rs` 新增 12 个默认用例：

| 用例 | 覆盖 |
|---|---|
| `format_helpers_match_upstream_wording` | size/duration/speed/short_name 文案 |
| `progress_parser_reads_contract_fields_and_tolerates_missing` | NDJSON `progress` 解析（缺字段/浮点/未知阶段） |
| `plan_seed_uses_recommended_tiers_and_disk_formula` | 真实 catalog 推荐 8 项 / 21,545,024,048 B；就绪类别排除 |
| `state_machine_applies_fake_progress_events` | 注入假事件流：下载→校验（进度不回退）→完成→下一项失败→Failed |
| `state_counts_partial_files_and_pauses_cleanly` | `.partial` 计入 have；暂停→Paused/Waiting |
| `state_marks_installing_stage_and_done` | archive 下载→Installing→Done |
| `failure_messages_match_upstream` | 磁盘/组件/解压/GitHub/网络 5 类文案 |
| `disk_short_message_uses_one_decimal_gb` | 磁盘不足文案 |
| `import_result_parses_and_summarizes_like_upstream` | import 结果解析 + `已导入/未导入` 摘要 |
| `import_progress_parser_is_tolerant` | import 进度解析 |
| `select_llm_writes_selected_json` | 写 `selected.json` |
| `downloader_without_core_fails_and_pause_is_safe_when_idle` | 无核心时 Failed（组件文案）、空闲暂停安全、`note_error` |

`settings_models.rs` 新增/更新：`download_states_draw_without_panicking`（Planning /
Running / Paused / Failed / Done 五种状态走真实 Skia 绘制路径不 panic）、
`download_lines_follow_upstream_wording`、`start_button_action_follows_phase`。

完整测试结果（把 `TEMP/TMP` 指到可写目录）：

```text
lib:                 515 passed; 0 failed; 8 ignored
too-desktop-egui bin:  2 passed
pxdiff bin:            0
集成测试：             8 + 1 + 3 + 3 + 3 + 4 + 2 = 24 passed
合计：                541 passed; 0 failed; 23 ignored
```

### 4.2 `#[ignore]` 真实链路

真实用例带双重开关，避免 CI 的 `--include-ignored` 依赖外网：

- `TOO_TEST_REAL_DOWNLOAD=1`：两个网络用例；未设置时打印 skip 直接返回。
- `real_import_...`：无网络，仅要求本地有 `too-core.exe`；CI 未构建核心时跳过。

运行命令与结果：

```powershell
$env:TOO_TEST_REAL_DOWNLOAD='1'
cargo test --lib logic::download::tests::real_ -- --include-ignored --nocapture --test-threads=1
```

```text
running 3 tests
test logic::download::tests::real_download_pause_kills_child_and_marks_paused ... ok
test logic::download::tests::real_download_resumes_partial_verifies_and_retries_checksum ... ok
test logic::download::tests::real_import_places_vad_and_reports_skips ... ok
test result: ok. 3 passed; 0 failed; 0 ignored
```

三个用例实际做了什么：

1. **真实下载 / 续传 / 校验 / 重试**（固定 https 小资源，
   `https://raw.githubusercontent.com/rust-lang/rust/1.75.0/README.md`，
   10,671 B，SHA-256 `94b2bd7a…a1b5`）：
   - 完整下载 → 目标文件 SHA-256 匹配；`models::scan_models` 断言 asr 从未就绪变就绪
     （即「下载完成 → 状态刷新」的底层事实）；
   - 把前 3/4 字节写成 `<目标>.partial` 再启动 → 计划 `have` 读到断点、完成后哈希仍匹配；
   - 故意给错误 SHA-256 → `Failed`，核心删除 `.partial`、不留目标文件，UI 文案落在可重试分支；
   - 用正确 SHA-256 重试 → `Done`（验证「重试」链路）。
2. **暂停杀子进程**：真实慢速 https 流（httpbin drip，20 s / 1000 B）运行 2 s 后
   `pause()` → 状态收尾为 `Paused`、`active=false`，断点保留。
3. **真实 import**：`silero_vad.onnx` → `models/vad/silero_vad.onnx`，结果含
   `kind=vad`，阶段文案非空；不存在的文件只进 `skipped`（`未导入 …：…`）。

手工对 too-core 契约的独立复核（同一资源）：

```text
{"progress":{"bytesPerSecond":0,"completedBytes":0,"phase":"downloading","totalBytes":10671}}
{"progress":{"bytesPerSecond":21570,"completedBytes":7260,"phase":"downloading","totalBytes":10671}}
{"progress":{"bytesPerSecond":15099,"completedBytes":0,"phase":"verifying","totalBytes":10671}}
{"progress":{"bytesPerSecond":10569,"completedBytes":0,"phase":"moving","totalBytes":10671}}
{"progress":{"bytesPerSecond":3414124,"completedBytes":10671,"phase":"moving","totalBytes":10671}}
{"data":{"bytes":10671,"path":"…"},"ok":true,"op":"download"}
```

本机**没有触发火绒拦截**，未需要 `CARGO_TARGET_DIR` 新目录或
`CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=1`。

### 4.3 构建与格式

```text
cargo fmt --check                       ✅ 0 diff
cargo check --all-targets               ✅ Finished
cargo build --release                   ✅ Finished
cargo test（TEMP 可写）                  ✅ 515 lib passed / 0 failed；合计 541 passed
```

（中间一次全量跑出现 `logic::api` 端口占用型偶发失败，单跑与重跑均通过，与本任务代码无关。）

### 4.4 环境注意

- 本机默认 `%TEMP%` 不可写（安全软件/沙箱，`create_dir_all` 返回
  `PermissionDenied`，与 `logic/core.rs` 注释描述一致）。这不影响本任务代码：
  `logic/lively.rs:1025` 的 8 个既有用例在默认 TEMP 下必失败；
  `$env:TEMP/TMP=<repo>\apps\desktop-egui\target\test-tmp-temp` 后全绿。
- 12 屏验收与 `--skia-card` 都在同一台机器、同一 `SKIA_BINARIES_URL` 下跑。

---

## 5. 像素回归

### 5.1 验证卡

```text
[skia-card] 尺寸 2000x1250；验证像素 174666；差异 912（容差 0）
skia-card OK（基线内）: 差异 912 ≤ 已接受基线 912
```

### 5.2 12 屏（`--skia-screen`，容差 0）

改动前后各跑一遍，**12 个 PNG 的 SHA-256 全部相同**（`samePng=True`）：

| 屏 | 差异 / 2,500,000 | 占比 | 结果 |
|---|---:|---:|---|
| chat | 5,529 | 0.2212% | PASS |
| wardrobe | 4,055 | 0.1622% | PASS |
| show-editor | 12,773 | 0.5109% | PASS |
| creation-canvas | 9,485 | 0.3794% | PASS |
| **settings-models** | **4,711** | **0.1884%** | **PASS** |
| settings-runtime | 3,943 | 0.1577% | PASS |
| wizard | 2,603 | 0.1041% | PASS |
| floating-ball | 2,095 | 0.0838% | PASS |
| rps | 4,508 | 0.1803% | PASS |
| music-mode | 4,270 | 0.1708% | PASS |
| wallpaper-library | 3,299 | 0.1320% | PASS |
| task-center | 4,110 | 0.1644% | PASS |

`settings-models` 的离屏 PNG 与改动前逐字节相同：
`E7E40ADFA2D31CEE22C4CED9DFF4C39D4DE092DC5F63264E148C32180BA7DF63`；
`--screenshot` 窗口路径产物与离屏 PNG **SHA-256 完全相同**。

> 结论：进度区只在非空闲态改变绘制；Idle 仍走原来的标题/两行说明/主按钮，
> 不画进度条、不加新图标，因此静态基线不受影响。

---

## 6. 遗留与限制

1. **没有做 GUI 点击自动化**：模态 rfd 对话框在 CI/无人环境不可靠；导入链路用
   `TOO_TEST_REAL_DOWNLOAD` 下的真实 `import` 用例 + 状态行渲染用例覆盖，draft 的
   取消分支由代码路径保证（返回空 → 恢复空闲态，无提示）。若要端到端点击验证，
   需额外的 UI 自动化环境。
2. **进度区只有两行文本**：上游失败/导入可能多行显示；本屏把多条 `未导入` 用「；」
   合并、超宽按字符截断加 `…`（信息不丢，只是不完全分行）。
3. **`准备中 x / y` 的 x**：定义为「计划时已经完整就位的文件数」（来自 plan 的
   `have == bytes`），y 为计划文件数；不是「已完成下载的条数」。
4. **暂停压缩包安装**：暂停会终止 import 子进程，包保留在 `models/.downloads/`；
   下次「继续下载」会重新校验（核心幂等）后再 import。UI 上没有单独的「取消导入」按钮。
5. **`--resume` 不存在**：too-core 契约没有该参数，本层没有传；续传由 `.partial`
   自动完成。若未来核心新增显式参数，需要同步本层。
6. **完成态卡片的陈旧性**：完成后全局 `DownloadState` 保持 Done；若用户在外部删除
   模型文件再点「重新检测」，头部会更新但一键下载卡仍显示「本地模型都装好了」，
   直到下一次启动/重新开始下载。与上游 `downloading` 状态的生命周期一致，未额外处理。
7. **默认 TEMP 环境**：见 §4.4；`logic/lively` 的 8 个既有失败与本任务无关。
8. **并行工作区**：`src/tray.rs`、`lib.rs/main.rs`、`tray-icon` 是另一条并行任务的改动，
   不在本次验收范围；它们不影响 12 屏像素与 `--skia-card`（已实测）。

---

## 7. 复现命令

```powershell
cd apps/desktop-egui
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'

cargo fmt --check
cargo check --all-targets
cargo build --release

# 默认（不 spawn；TEMP 不可写时先指到工作区）
$env:TEMP="$PWD\target\test-tmp-temp"; $env:TMP=$env:TEMP
cargo test

# 真实下载/续传/校验/暂停/import（需要 native/too-core/target/release/too-core.exe 与外网）
$env:TOO_TEST_REAL_DOWNLOAD='1'
cargo test --lib logic::download::tests::real_ -- --include-ignored --nocapture --test-threads=1

# 像素
.\target\release\too-desktop-egui.exe --skia-card out\skia-card.png
foreach ($s in 'chat','wardrobe','show-editor','creation-canvas','settings-models',
               'settings-runtime','wizard','floating-ball','rps','music-mode',
               'wallpaper-library','task-center') {
  .\target\release\too-desktop-egui.exe --skia-screen "out\$s.png" --screen $s
}
.\target\release\too-desktop-egui.exe --screenshot out\settings-models.png --screen settings-models
```

验收产物在 `apps/desktop-egui/out/after-download/`（`out/` 已被 Git 忽略）：
`skia-card-last*.png`、`last-<screen>.png`、`cargo-test-final3.log`、
`cargo-real-tests-final.log` 等。
