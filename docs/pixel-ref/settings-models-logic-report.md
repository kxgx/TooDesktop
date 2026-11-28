# 「设置 → 模型」接入真实逻辑（P1）报告

> 日期：2026-11-28（logic-p1）
> 范围：`apps/desktop-egui/`（新增 `src/logic/{core,models}.rs` + `settings_models.rs` 数据源/三按钮）
> 与 `docs/`；**未改** `packages/**`、工作流、`native/too-core`、其他屏幕绘制代码，未做 Git 操作。
> 结论：屏幕数据已接 too-core 与真实 `models/**`；**像素与原基线逐字节相同**（参考图差异仍为
> 4,711 / 2,500,000 = 0.1884%，文字区域 1,371 px 与迁移前完全一致，无结构位移）。

---

## 1. 先看结论

| 项 | 数值 / 结论 |
|---|---|
| 容差 0 pxdiff（窗口实拍 ↔ `settings-models-dark.png`） | **4,711 / 2,500,000 = 0.1884%**（基线 0.52%，**PASS**） |
| 容差 0 pxdiff（离屏 `--skia-screen` ↔ 参考图） | **4,711 / 0.1884%**（PASS） |
| 新渲染 ↔ 改动前基线渲染（`out/settings-models-skia-offscreen.png`） | **0 / 2,500,000（0.0000%）** |
| 窗口实拍 ↔ 离屏渲染 | **0 差异，PNG SHA-256 完全相同**（`E7E40ADF…A7DF63`） |
| 差异归类 | 文字 1,371 / 图标 2,022 / 圆弧 758 / 位图 386 / 圆点 66 / 三角 48 / 边框 6 / **1px 线 0**，与 P1 前完全一致 |
| 参考机真实数据 | `0 / 7 已就绪`、`本机：NVIDIA GeForce RTX 4070 Ti SUPER · 15.7 GB 显存 · 59.8 GB 内存`（与参考图逐字相同） |
| 真实计数生效证据 | `TOO_DATA_DIR` 指向临时目录并放入一个有效 1 GiB GGUF 后，头部变为 **`1 / 7 已就绪`**（见 §4，差异 4,844，仅多出计数文字差） |
| 测试 / 格式 | `cargo test` **124 通过**（122 lib + 2 bin）；`cargo fmt --check` 0 diff |
| 画笔回归 | `--skia-card` 仍 **912**（与基座基线一致；该工具按设计以 exit 1 表示基线残差） |
| 数据库 | **零 SQLite 写入**；仅必要时 `create_dir_all(models/)` |

> 像素通道：参考图与旧基线都是 `docs/pixel-ref/settings-models-dark.png` / `out/settings-models-skia-offscreen.png`；
> 新产物 `out/settings-models-logic-window.png`（窗口）与 `out/settings-models-logic.png`（离屏）。

---

## 2. 新增模块

### 2.1 `src/logic/core.rs` — too-core 桥

| API | 说明 |
|---|---|
| `core_path()` | 定位 too-core.exe：`TOO_CORE_EXE` → `<exeDir>/resources/too-core/too-core.exe` → `<exeDir>/too-core/too-core.exe` → `<repo>/native/too-core/target/release/too-core.exe` → exe 祖先目录兜底 |
| `hardware() -> Result<Hardware, CoreError>` | 调 `too-core hardware`，serde 解析 `{gpu,vramGb,ramGb,dedicated,source,llamaDevices}`；`ramGb` 缺失/为 0 时用 `GlobalMemoryStatusEx` 兜底 |
| `run()`（crate 内） | 通用 NDJSON 调用：约 300 ms 进度行 + 最终结果行；stdout 读线程 + 超时 + 强杀 + 回收，避免管道写满死锁 |
| `parse_line()`（crate 内） | 单行解析：`Progress` / `Success{op,data}` / `Failure{code,message}`；非 JSON、空行、无 `progress`/`ok` 的行忽略（与 TS 桥一致） |
| `total_ram_gb()` | `GlobalMemoryStatusEx` 兜底（一位小数） |
| `free_bytes()` | `GetDiskFreeSpaceExW`，供 P1b 下载计划 |
| `CoreError` | 保留契约机器码（`file_not_found`、`checksum_mismatch`、`disk_full`、`hardware_failed`…）+ 中文文案；桥自身失败码 `core_missing` / `core_timeout` / `core_no_result`，文案与 `core-bridge.ts` 相同 |

关键实现约束：

- 子进程 `CREATE_NO_WINDOW`（等价 `windowsHide:true`），不弹控制台；
- 默认 30 s 超时；收到结果行后最多再等 3 s，进程不退出则强杀；
- 结果行的 `op` 与请求不一致按 `core_no_result` 处理；
- 用户文案原样透传，不重新拼接盘符/路径/开发命令。

### 2.2 `src/logic/models.rs` — 模型目录/状态/下载计划

| 能力 | 实现 |
|---|---|
| 路径 | 开发态 `<repo>/.data/app/models`；打包态 `<exeDir>/data/models`；`TOO_DATA_DIR` / `TOO_MODELS_DIR` 优先；`settings.json` 定位为 `<data>/tuling/settings.json` |
| 模型清单 | 7 类 `ModelKind`（llm/asr/vad/wake/tts/voice/image），名称逐字同 `model-guide.tsx:7`；`vramGb ≥ 8` 才含「生图模型」（同 Electron `entries(hardware)`）——参考机总数为 7 |
| 就绪判定 | llm：`models/llm` 非 mmproj `.gguf`，`selected.json` 优先、否则最大文件；GGUF 魔数 + ≥1 GiB。tts：主权重 + mmproj 两个 GGUF（≥512 MiB / ≥100 MiB + 魔数）。image：去噪 `qwen-image-2.1*`（排除 VAE/文本编码器）+ Qwen3-VL + VAE 三件套。asr/vad/wake/voice：目录（递归）内至少一个非空文件；`.partial` 不算就绪 |
| 计数 | `Inventory{models,ready,total,chat_model,models_dir}`；`ready_kinds()` 供推荐下载 |
| `selected.json` | 只读：`models/llm/selected.json` 的 `{file}` 有效时采用，否则回退最大非 mmproj GGUF（同 `small-llm.ts` / `model-import.ts`） |
| 推荐下载 | `recommended_items(vramGb, ready, catalog)`：35B/9B/4B 显存分档、TTS≥6 GB else voice、image≥8 GB 选最高可装档 + vision + VAE（同 `model-download.ts:19-33`） |
| 下载计划 | `plan_downloads`：逐文件 `bytes/have`（整文件或 `.partial`）、`needBytes = remaining + Σceil(archive×1.5) + 512 MiB`、`freeBytes`、`enough`、卷根（同 `model-download.ts:47-54`） |
| 打开目录 | `open_models_folder()`：`create_dir_all` + `ShellExecuteW(..., "open")`；失败返回「模型文件夹打开失败」 |
| 目录来源 | `config/local-models.json` **编译期 `include_str!` 内嵌**（打包后无需仓库 `config/`），不新增运行时依赖 |

### 2.3 `src/settings_models.rs` — 数据源与三个按钮

- 新增 `HardwareView` / `DownloadView` / `ModelScreenData`：
  - `ModelScreenData::load()` = too-core `hardware()` + `scan_models()`；
  - 头部计数行 `ready_line()` = `{n} / {m} 已就绪`；硬件行 `hardware_line()` 与 `model-guide.tsx:131-132` 逐字同模板；
  - 无显卡：`本机：未检测到可用显卡 · {ram} GB 内存`；无模型：0 / 总数 + 每个模型 `missing` 原因。
- 绘制拆成 `draw()`（读全局真实数据）与 `draw_with(&data)`（测试夹具/真实数据共用唯一像素路径）；
  布局/令牌/文字坐标全部不变。
- 三按钮命中区（不可见，不参与绘制；几何与绘制共用常量）：
  - `打开模型文件夹` → `open_models_folder()`；
  - `重新检测` → 重新 `hardware()` + 扫描，更新全局数据并重绘；
  - `开始下载` → 真实推荐/磁盘计划 → `DownloadView::Preparing`（按钮「准备中…」+ 卡内 4 px 进度底轨与起点）；不发起网络请求。
- `main.rs` 在 `CentralPanel` 里、`render_screen` 之后调用 `settings_models::interact(ui, current.id)`；
  截图模式没有点击事件，像素不受影响。`lib.rs` 只加 `pub mod logic;` 一行，未改 `screens.rs`。

依赖变化：`Cargo.toml` 的 `windows-sys` 增加 `Win32_Storage_FileSystem`（磁盘余量）、
`Win32_System_SystemInformation`（内存）、`Win32_UI_Shell`（ShellExecuteW）三个 feature。

---

## 3. 像素验收（命令与原始数值）

```powershell
cd apps/desktop-egui
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
cargo build --release

# 离屏整屏（同绘制代码；内置与参考图比对）
.\target\release\too-desktop-egui.exe --skia-screen out\settings-models-logic.png --screen settings-models
# → 4,711 / 2,500,000 (0.1884%), max 167, PASS

# 窗口实拍（自动钉 125% + 客户区 2000×1250）
.\target\release\too-desktop-egui.exe --screenshot out\settings-models-logic-window.png --screen settings-models

# 与参考图 / 改动前基线逐像素比较（容差 0）
.\target\release\pxdiff.exe out\settings-models-logic-window.png ..\..\docs\pixel-ref\settings-models-dark.png --threshold 0 --out out\settings-models-logic-window-diff.png
# → 4,711 / 0.1884%
.\target\release\pxdiff.exe out\settings-models-logic-window.png out\settings-models-skia-offscreen.png --threshold 0 --out out\settings-models-logic-window-vs-baseline.png
# → 0 / 2,500,000 (0.0000%)

# 差异归类（脚本输出与迁移前一致）
python tools\classify-screen.py out\settings-models-logic-window.png
# → text 1371 / icon 2022 / arc 758 / image 386 / dot 66 / tri 48 / border 6 / line 0
```

关键证据：

- 新窗口实拍与**改动前**离屏基线 PNG **逐字节相同**：
  `E7E40ADFA2D31CEE22C4CED9DFF4C39D4DE092DC5F63264E148C32180BA7DF63`
  （窗口实拍、离屏、旧基线三者相同）；
- 差异归类数值与 `docs/pixel-ref/settings-models-skia-report.md` §5 完全一致（文字 1,371、1px 线 0、
  1px 边框 6、圆弧 758…），因此是**同一批版本级 AA 残差**，没有新增/位移；
- 1px 线（顶栏/侧栏/设置导航/头部分隔）逐像素 0 差异；参考图侧栏/卡片/按钮几何未变。

---

## 4. 真实数据生效证据

### 4.1 本机默认（= 参考机）

```powershell
# 屏幕内真实数据
0 / 7 已就绪
本机：NVIDIA GeForce RTX 4070 Ti SUPER · 15.7 GB 显存 · 59.8 GB 内存
```

来源：`too-core hardware` 返回
`{"gpu":"NVIDIA GeForce RTX 4070 Ti SUPER","vramGb":15.7,"ramGb":59.8,"dedicated":true,"source":"dxgi"}`
（本报告生成时实跑）；`models/` 为空 → 7 项全部 `missing`，`ready=0`。
`settings_models::tests::real_data_is_consistent_and_matches_reference_machine` 在真实数据上
断言计数自洽，并在采集机条件下断言两行与 `T_READY` / `T_HW` 逐字相同。

### 4.2 改变模型目录 → 计数跟着变（端到端）

用 `TOO_DATA_DIR` 指向临时目录，放入一个「GGUF 魔数 + 1 GiB」的
`models/llm/verify.gguf` 和 `llm/selected.json`，重新离屏渲染：

![真实计数 1 / 7](<../../apps/desktop-egui/out/logic-1of7-count-crop.png>)

- 头部从 `0 / 7` 变为 **`1 / 7 已就绪`**，硬件行仍是真实 too-core 结果；
- 与参考图差异 4,844（仅计数文字多出 133 px），基线内；
- 证明：`TOO_DATA_DIR` 路径解析 → `models/llm` 扫描 → GGUF 校验 → `ready` 计数 → 绘制
  全链路生效。临时目录已在验证后删除，本机默认数据仍为空的 0 / 7。

---

## 5. 测试清单（新增/覆盖）

`cargo test` **124 通过**；新增高信号用例：

| 模块 | 用例 |
|---|---|
| `logic::core` | NDJSON progress+success；failure 保留契约 code/message；噪声/非 JSON 忽略；无 error 对象的 failure；`TOO_CORE_EXE` 覆盖；打包布局定位；真实 `hardware` 调用容错；内存/磁盘探针 |
| `logic::models` | 空目录 0/7 + 缺失原因；完整 7 件套 7/7；生图仅 ≥8 GB 计入；`selected.json` 优先与回退；VAE 不能顶替去噪；`.partial`/坏 GGUF 不算就绪；开发/打包/环境变量路径；14 条 catalog 固定与 SHA 长度；显存分档推荐（35B/9B/4B、TTS/voice、image 档位）；`needBytes` 公式与 `.partial` have；hostname 解析 |
| `settings_models` | 真实计数/硬件格式化逐字等于参考快照；无显卡/无模型降级态；真实数据自洽；下载占位状态仍可绘制；原有 palette/文案/图标/无头渲染测试全部保留 |

原有像素/文案守卫（`palette_matches_theme_json`、`text_is_verbatim_from_spec`、`icons_present_and_parse`、
`draw_smoke_on_raster_canvas` 等）未改动断言。

`cargo fmt --check`：0 diff。`--skia-card`：912（基线不变）。

---

## 6. 遗留项（P1b）

1. **下载流**：`too-core download` 的进度回调 API、暂停/续传/校验失败清理、完成后导入/写
   `selected.json`；当前「开始下载」只显示占位。
2. **导入流**：拖放/选择文件 → `too-core import` → 结果提示；`selected.json` 原子写在 P1b。
3. **H3**：`H3StatusReader`（`data/generation`、receipts、engines、packages）与 H3 折叠卡展开内容。
4. **模型清单 UI**：参考图折叠态保持不显示；展开/滚动、逐项徽标/文件/大小/许可/链接与导入结果
   UI 在 P1b。数据层已提供 `ModelStatus`。
5. **运行时门控**：就绪判定当前只看模型文件；Electron 还要求 llama-server / sd-cli / 语音引擎
   存在，vad/wake 可能来自 `resources/voice/bundled-models`。本机这些目录为空，参考机结果同为 0/7。
6. **错误反馈**：打开文件夹/重新检测失败目前写 stderr；下载摘要行仍是参考快照，P1b 用真实 plan 文案替换。
7. **TS 差分 oracle**：同一硬件/目录快照对 `model-status` 与 `Inventory` 做 canonical JSON 比对。

---

## 7. 文件清单（本轮）

| 文件 | 说明 |
|---|---|
| `apps/desktop-egui/src/logic/mod.rs` | 新增：逻辑层入口 + 仓库/可执行文件判定 |
| `apps/desktop-egui/src/logic/core.rs` | 新增：too-core 定位、NDJSON 桥、hardware、错误码、内存/磁盘探针 + 测试 |
| `apps/desktop-egui/src/logic/models.rs` | 新增：路径/catalog/7 项状态/selected.json/推荐/下载计划/打开目录 + 测试 |
| `apps/desktop-egui/src/settings_models.rs` | 数据源接真（`ModelScreenData`/`HardwareView`/`DownloadView`）、`draw_with`、三按钮命中与动作、占位进度条 |
| `apps/desktop-egui/src/main.rs` | `CentralPanel` 调用 `settings_models::interact`（3 行） |
| `apps/desktop-egui/src/lib.rs` | 注册 `pub mod logic;`（1 行；其余 diff 为并发屏幕代理的既有改动） |
| `apps/desktop-egui/Cargo.toml` | `windows-sys` 增加 3 个 feature |
| `apps/desktop-egui/out/settings-models-logic.png` / `-window.png` / `-window-diff.png` | 离屏 / 窗口 / 参考图热力图 |
| `apps/desktop-egui/out/settings-models-logic-window-vs-baseline.png` | 新窗口实拍 ↔ 改动前基线（0 差异） |
| `apps/desktop-egui/out/logic-1of7-count-crop.png` | 真实 1/7 计数截图裁剪（§4.2） |
| `docs/rust-port-plan.md` | P1 勾选状态 + 遗留项 |
| `docs/pixel-ref/settings-models-report.md` | 旧报告「静态数据」遗留项更新为本报告链接 |
