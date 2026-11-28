# 系统托盘能力报告（egui 新栈 · Windows）

日期：2026-11-28/29。范围：`apps/desktop-egui` 交互模式的 Windows 通知区域托盘（图标 / tooltip /
菜单 / 点击行为 / 退出链路），以及托盘图标与原版同源的数值验证。

## 1. 结论

| 能力 | 上游（`apps/desktop/main/index.ts`） | 新栈实现 | 状态 |
| --- | --- | --- | --- |
| 托盘图标 | `:588` `nativeImage.createFromPath(branding/icon-32.png)` | `tray.rs` 编译期 `include_bytes!("../../../resources/branding/icon-32.png")`，解码为 RGBA 32×32 后 `tray_icon::Icon::from_rgba` | ✅ 同一文件（SHA-256 相同） |
| tooltip | `:589` `tray.setToolTip('TooDesktop')` | `TrayIconBuilder::with_tooltip("TooDesktop")` | ✅ |
| 菜单 | `:589` `打开 TooDesktop` / `结束当前演出` / 分隔符 / `退出` | 同一顺序与文案（`TRAY_MENU`，`muda` 菜单，id `tray.open` / `tray.cancel-show` / `tray.quit`） | ✅（「结束当前演出」行为见 §6） |
| 左键单击 | 原版**未注册**左键动作 | `左键抬起 → 显示/置前`（任务要求），`取消最小化 + Visible(true) + Focus` | ✅ |
| 左键双击 | `:590` `double-click → main.show()` | `DoubleClick → 显示/置前`（与单击同路径） | ✅ |
| 右键 | 原版弹出 context menu | `with_menu_on_left_click(false)`，右键弹菜单 | ✅ |
| 退出 | `:282` 先关服务/运行时，`tray.destroy()`，再 `app.exit()` | `save_required_state()`（移除托盘 + 保存点）→ `ViewportCommand::Close` → `on_exit` 释放 Skia；不走 `process::exit` | ✅（保存点当前无自有状态，见 §6） |
| 图标一致性 | 同一 `icon-32.png` | 同源字节 + 同一 32×32 HICON 输入；ICO 帧 pxdiff 见 §3 | ✅ 数值见下 |

- **图标同源（①）**：`include_bytes!` 与仓库 `resources/branding/icon-32.png` **逐字节相同**，
  1375 字节，SHA-256 均为 `d68e0abd71ab7286374e3960b217cf774ec1f86acbe91b3b76711c68955c2349`。
- **ICO 帧对比（②）**：`LoadImageW` 与 `ExtractIconExW` 从原版 `TooDesktop.ico` 取出的 32×32 帧
  与 `icon-32.png` 为 **269/1024** 差异像素（容差 0）；16×16 帧与 `icon-16.png` 为 **93/256**。
  不透明区域（alpha=255）最大差分别只有 **2/通道** 和 **1/通道**（同一品牌图的重采样舍入），
  无结构性差异（§3）。
- **行为/事件循环**：Windows 上 tray-icon 在创建线程建隐藏消息窗口；eframe 的 winit 消息泵在同一
  线程（`PeekMessageW`/`DispatchMessageW`），处理器把命令投进 `mpsc` 并 `request_repaint()`，
  `ShellApp::logic` 每帧 `drain()` 执行——最小化时也能恢复（§2）。
- **测试**：新增 10 个托盘单测（默认 `cargo test` 不 spawn 子进程、不创建托盘/窗口）；全 crate
  `cargo test` **515 passed / 8 ignored / 0 failed**（lib 523 项）+ bin 2 + 集成 23 项（含 ignored）
  全绿；`cargo fmt --check` 通过；`cargo build --release` 通过（§5）。
- **像素基线**：`--skia-card` **912**（已接受基线 912，容差 0），PNG SHA-256 与改动前相同；
  12 屏 `--skia-screen` 全部 PASS 且 PNG SHA-256 **逐字节等于**改动前
  `out/final-regress-*.png` / `final-wallpaper-library.png`（§5.3）。
- **本机限制（重要）**：从仓库目录 `C:\Users\26959\文档\部署测试\...` 启动 exe 时，托盘图标不会
  出现在通知区域——这是 **DSH/沙盒给工作目录打的 Low integrity 标签** 导致子进程以 Low IL
  运行、被 UIPI 挡住 `Shell_NotifyIcon(NIM_ADD)`，**与托盘实现无关**（同一 exe 复制到
  `%TEMP%` 即正常注册）。证据与本地测试方法见 §7。

## 2. 实现

### 2.1 新增 `apps/desktop-egui/src/tray.rs`（唯一新增模块）

- 依赖：`tray-icon = { version = "0.25", default-features = false }`（自带 `muda 0.20` 菜单；
  关闭 Linux 默认特性，Windows 不引入额外系统库）。`Cargo.lock` 新增 `tray-icon 0.25.1` /
  `muda 0.20.0`，`windows-sys` 统一到 0.61.2（tray-icon/muda 要求 `>=0.60, <=0.61`）。
- 纯数据菜单规格 `TRAY_MENU`（顺序/文案/动作/稳定 id），`build_menu()` 用
  `MenuItem::with_id` + `PredefinedMenuItem::separator()` 构建原生菜单；
  `action_for_menu_id` / `click_action` / `action_for_tray_event` 是无副作用的纯函数，单测直接覆盖。
- `Tray::install(ctx)`：解码 PNG → `Icon::from_rgba` → `TrayIconBuilder`
  （icon + tooltip + menu + `with_menu_on_left_click(false)`）。
- 事件处理器（进程范围注册一次）只做两件事：
  ```rust
  let _ = sender.send(action);
  ctx.request_repaint();
  ```
  Windows 上 handler 在 UI 线程回调（tray-icon 的隐藏窗口由 eframe 主线程创建，winit 的
  `PeekMessageW`/`DispatchMessageW` 泵处理同线程所有窗口消息，见
  `winit-0.30.13/src/platform_impl/windows/event_loop.rs:408,419`）。
- 命令队列 `drain()` 非阻塞；`ShellApp::logic` 每帧取出执行，不依赖 eframe 不转出的
  winit `EventLoopProxy`，也不在回调里碰 App 状态。

### 2.2 `main.rs` 接线（最小）

- 新增字段：`tray: Option<tray::Tray>`、`tray_pending: bool`、`tray_check_at: Option<Instant>`、
  `exit_state_saved: bool`。
- **交互模式首帧**创建托盘（`ShellApp::logic`，第 714 行起）：
  - 截图/验收模式跳过（`tray_pending = screenshot.is_none()`），避免 `--screenshot`
    的 `process::exit` 留下游离托盘图标；
  - 首帧时 eframe 事件循环已启动、消息泵可用（tray-icon 对 winit 的建议是
    `StartCause::Init` 之后创建）；
  - 创建后约 500 ms 用 `Shell_NotifyIconGetRect`（tray-icon `rect()`）自检一次：成功打
    `托盘图标已注册到通知区域`，失败打可诊断告警（低完整性/系统策略场景，见 §7）。
- 命令执行 `apply_tray_action`：
  - `OpenMainWindow`：`Minimized(false)` → `Visible(true)` → `Focus`
    （egui 0.37 的 `Focus` 对最小化/不可见窗口无效，必须按此顺序；见
    `egui-0.37.0/src/viewport.rs:1174`）；
  - `CancelShow`：当前外壳无演出运行时，只回执状态（§6）；
  - `Quit`：`save_required_state()` → `ViewportCommand::Close`。
- `save_required_state()`（幂等）：先 `self.tray = None`（对应上游 `tray?.destroy()`，
  在消息循环仍运行时移除图标），再记录日志；不写文件（外壳当前没有自有持久状态）。
- `on_exit`：`self.tray = None` 兜底 + `self.skia.shutdown()`（GL 上下文销毁前释放 Skia）。
- 新增验证入口 `--tray-icon-parity <out.txt>`：输出 §3 的数值报告（不建窗口/托盘，
  只做 PNG/ICO 解码与 GDI 取帧）。

### 2.3 退出链路（对照上游）

| 步骤 | 上游 | 新栈 |
| --- | --- | --- |
| 1 | 关服务 / 运行时 / Store | 无自有持久状态（`save_required_state` 为唯一落盘点） |
| 2 | `tray?.destroy()` | `self.tray = None`（`TrayIcon` Drop → `NIM_DELETE`） |
| 3 | `app.exit()` | `ViewportCommand::Close` → eframe 正常退出 → `App::on_exit` |
| 4 | — | `on_exit`：`skia.shutdown()`（幂等） |

不使用 `std::process::exit`，保证 Skia/Ganesh 的 GL 资源在 WGL 上下文析构前释放
（与 `docs/skia-canvas-report.md` 的退出约束一致）。

### 2.4 托盘图标 HICON 路径与 Electron 的等价性

- Electron 44 的 Windows 托盘：`Tray::SetImage` →
  `native_image->GetHICON(GetSystemMetrics(SM_CXSMICON))`
  （[electron_api_tray.cc](https://github.com/electron/electron/blob/v44.1.1/shell/browser/api/electron_api_tray.cc)）。
- `NativeImage::GetHICON`：PNG 来源的 nativeImage 没有 `hicon_path_`，走
  `IconUtil::CreateHICONFromSkBitmap(image_.AsBitmap())`，**不会**按传入尺寸重采样
  （[electron_api_native_image.cc](https://github.com/electron/electron/blob/v44.1.1/shell/common/api/electron_api_native_image.cc)）。
  因此原版交给 `Shell_NotifyIcon` 的是 **32×32 位图构造的 HICON**。
- 新栈 `tray-icon` 的 Windows 实现把 `Icon::from_rgba` 的 RGBA 按原尺寸 `CreateIcon`
  （BGRA + alpha 派生的 AND mask，`tray-icon-0.25.1/src/platform_impl/windows/icon.rs:26-54`），
  即同样是把**同一张 32×32 PNG** 转成 HICON 后交给 `Shell_NotifyIcon`。
- 通知区域最终显示由 Explorer 缩放（两者输入相同、缩放相同），所以「同源 + 同尺寸 HICON」
  成立；本报告不伪造通知区域截图像素（shell 自绘、无公开截图 API），见 §6 遗留。

## 3. 图标一致性数值

复现：`target/release/too-desktop-egui.exe --tray-icon-parity out/tray-icon-parity.txt`
（产物 `out/tray-icon-parity.txt`；测试 `tray::tests::ico_frames_match_brand_pngs_within_measured_baseline`
同时跑同一套代码）。

### 3.1 源资产（①）

| 项 | 值 |
| --- | --- |
| 编译期嵌入字节 | 1375 |
| `include_bytes!` == `resources/branding/icon-32.png` | **true** |
| SHA-256（嵌入 / 文件） | `d68e0abd71ab7286374e3960b217cf774ec1f86acbe91b3b76711c68955c2349`（两者相同） |
| 尺寸 | 32×32 RGBA8（4096 字节） |

### 3.2 ICO 帧 vs 品牌 PNG（②，容差 0）

| 帧来源 | 对比 PNG | 差异像素 | 占比 | ±2 差异 | max Δ(全通道) | alpha=255 区差异 / max Δ | alpha≥16 区差异 / max Δ | alpha 不同像素 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `LoadImageW` 32×32 | `icon-32.png` | **269 / 1024** | 26.27% | 25 | 255 | 171 / **2** | 264 / 21 | 20 |
| `LoadImageW` 16×16 | `icon-16.png` | **93 / 256** | 36.33% | 30 | 13 | 47 / **1** | 93 / 13 | 7 |
| `ExtractIconExW` large | `icon-32.png` | 269 / 1024 | 26.27% | 25 | 255 | 171 / 2 | 264 / 21 | 20 |
| `ExtractIconExW` small | `icon-16.png` | 93 / 256 | 36.33% | 30 | 13 | 47 / 1 | 93 / 13 | 7 |

- `LoadImageW` 与 `ExtractIconExW` 取出的同一帧**逐像素一致**（测试断言 diff/max Δ/alpha 差全部相等），
  两条 Win32 抽取路径自洽。
- ICO 32×32 帧与 `icon-32.png` 的 269 个差异中：**171 个完全不透明像素最大只差 2/通道**；
  77 个 α∈[128,254] 像素差 ≤5；16 个 α∈[16,127] 像素差 ≤21；仅 5 个 α≤15 的近透明边缘像素
  达到 255（隐藏 RGB，实际不可见）。因此是**同一品牌图的独立 Lanczos3 缩小舍入差**，无结构差异。
  这与 `docs/pixel-ref/icon-parity-report.md` 早先用 Pillow 实测的 269/1024、93/256 一致。
- 16×16 帧同族校验：93/256，完全不透明区最大差 1/通道。
- 原版托盘实际只引用 `icon-32.png`（不是 ICO 帧）；ICO 对比用于证明该 PNG 与 exe/窗口图标的
  同源关系（`TooDesktop.ico` 的 256 帧 == `icon-256.png`，见既有图标报告）。

## 4. 行为对照（含与原版的差异）

| 事件 | 新栈动作 | 与上游 |
| --- | --- | --- |
| 左键单击（抬起） | 显示/置前（取消最小化 + Focus） | 上游无动作；按任务要求新增 |
| 左键双击 | 显示/置前 | 上游 `main.show()`，一致 |
| 右键单击 | 弹出菜单 | 一致（`menu_on_left_click=false`；tray-icon 默认左键弹菜单，必须关掉） |
| 菜单「打开 TooDesktop」 | 显示/置前 | 上游 `main.show()` 语义一致（另取消最小化） |
| 菜单「结束当前演出」 | 状态回执（无运行时） | 上游 `core.events.cancel()`；新栈缺运行时（§6） |
| 菜单「退出」 | 保存点 → 移除托盘 → 关窗 → Skia 释放 | 顺序/语义对齐上游 `before-quit` |
| 窗口 X / Esc | 正常关闭（退出） | 上游 `:587` 是 `main.hide()`（驻留托盘）；**未实现**，见 §6 |
| 托盘自检失败 | 启动告警日志，主窗口继续 | 上游无此概念（诊断增强） |

## 5. 验证

命令均在本机 Windows 11 / rustc 1.100 / eframe 0.37 / winit 0.30.13 上执行。

### 5.1 测试与构建

| 项 | 结果 |
| --- | --- |
| `cargo test`（`TEMP`/`TMP` 指向 `target/av-temp`，见 §5.2） | lib **515 passed / 8 ignored / 0 failed**（共 523）+ bin 2 passed + 集成 8+1+3+3+3+4+2 passed、23 ignored；**0 failed** |
| 其中新增托盘单测 | **10 passed**（跨平台 7 + Windows 3；见下表） |
| `cargo check --all-targets` | exit 0，0 warning（清洁构建） |
| `cargo fmt --check` | exit 0 |
| `cargo build --release --bin too-desktop-egui` | exit 0 |
| `--tray-icon-parity out/tray-icon-parity.txt` | exit 0，§3 数值落盘 |

> 全量并行运行期间曾观察到 1 次 `logic::api::tests::body_limit_is_exactly_64_kibibytes`
> 偶发失败（该用例属 P7 API 模块，与托盘改动无关）；单独运行与随后重跑全量均通过
> （515 passed / 8 ignored / 0 failed）。若 CI 需要排除并行时序干扰可 `--test-threads=1` 复核。

托盘单测（默认不 spawn、不创建托盘/窗口；native menu 用例只 `CreatePopupMenu`，HICON 用例只
`CreateIcon`，ICO 用例只 `LoadImageW/ExtractIconExW/GetDIBits`）：

| 用例 | 覆盖 |
| --- | --- |
| `tooltip_matches_original` | `TooDesktop` |
| `menu_matches_original_tray_template` | 四项顺序/文案/分隔符 |
| `menu_ids_are_unique_and_map_to_expected_actions` | id 唯一性 + 事件→动作 |
| `click_mapping_matches_original_and_task_requirement` | 左键抬起/双击/按下、右键/中键 |
| `embedded_tray_icon_is_byte_identical_to_repo_asset` | ① 字节 + SHA-256 |
| `tray_icon_decodes_to_original_32x32_rgba` | 图片解码与尺寸/长度断言 |
| `tray_icon_hicon_is_constructible_from_decoded_png` | 与生产相同的 `Icon::from_rgba` 路径 |
| `native_menu_builds_upstream_items`（Windows） | 原生菜单实际构造 + 文案 |
| `ico_frames_match_brand_pngs_within_measured_baseline`（Windows） | ② LoadImageW 帧 pxdiff + §3 回归上界 |
| `extract_icon_ex_frames_are_32_and_16`（Windows） | ② ExtractIconExW 帧尺寸 + 与 LoadImageW 交叉一致 |

### 5.2 本机火绒与测试执行

- 本机火绒会让测试进程向 `%TEMP%` 写目录时返回 `拒绝访问 (os error 5)`，导致既有
  `logic::lively` 的 8 个临时目录用例失败（与本改动无关）。把 `TEMP`/`TMP` 指到工作区
  `apps/desktop-egui/target/av-temp` 后全部通过：
  ```powershell
  $env:TEMP = (Resolve-Path .).Path + '\target\av-temp'
  $env:TMP = $env:TEMP
  cargo test
  ```
- 未使用 `CARGO_TARGET_DIR` 新目录也完成（现有 `target` 命中缓存）；若 CI/AV 拦截测试二进制，
  按任务口径以 `cargo check --all-targets` + `cargo build --release` + 上述日志为准。

### 5.3 像素基线（不退化）

`--skia-card`：差异 **912 / 174666（容差 0）**，等于已接受基线 912；PNG SHA-256
`AF38355DA3DA62F4...` 与改动前 `out/final-skia-card.png` **相同**。

12 屏 `--skia-screen`（2000×1250，容差 0，基线 0.52%）：

| 屏幕 | 差异 | 占比 | 结果 | PNG SHA-256 与改动前 |
| --- | ---: | ---: | --- | --- |
| chat | 5529 | 0.2212% | PASS | 相同 `FE02E6C4…` |
| wardrobe | 4055 | 0.1622% | PASS | 相同 `AD805932…` |
| show-editor | 12773 | 0.5109% | PASS | 相同 `13775FC1…` |
| creation-canvas | 9485 | 0.3794% | PASS | 相同 `65C585DE…` |
| settings-models | 4711 | 0.1884% | PASS | 相同 `E7E40ADF…` |
| settings-runtime | 3943 | 0.1577% | PASS | 相同 `6532ACDE…` |
| wizard | 2603 | 0.1041% | PASS | 相同 `784FA038…` |
| floating-ball | 2095 | 0.0838% | PASS | 相同 `D2967CF7…` |
| rps | 4508 | 0.1803% | PASS | 相同 `2997C14E…` |
| music-mode | 4270 | 0.1708% | PASS | 相同 `134E7E4D…` |
| wallpaper-library | 3299 | 0.1320% | PASS | 相同 `24C7AFA1…` |
| task-center | 4110 | 0.1644% | PASS | 相同 `95C812F0…` |

全部 12 屏与改动前 `out/final-regress-*.png` / `out/final-wallpaper-library.png` **SHA-256 逐字节相同**
（明细 `out/tray-verify-screen-hashes.json`），即托盘改动对绘制零影响。

### 5.4 托盘创建/退出冒烟（真实交互进程）

用最终 release exe 以 `--screen chat` 启动、5 秒后 `WM_CLOSE` 主窗口：

| 启动位置 | 日志 | 结果 |
| --- | --- | --- |
| `%TEMP%`（无 Low 标签） | `系统托盘已创建…` → `托盘图标已注册到通知区域` → `退出：保存必需状态…` | exit 0，无 tray-icon 错误（`out/tray-smoke-ok.txt`） |
| 仓库 `apps/desktop-egui`（Low IL，见 §7） | `系统托盘已创建…` → `警告：托盘图标未出现在通知区域…` → `Error removing system tray icon` → `退出…` | exit 0；托盘不出现是环境限制（`out/tray-smoke-lowil.txt`） |

**托盘左键 → 恢复窗口（端到端）**：把同一 exe 复制到 `%TEMP%` 启动，找到它的托盘隐藏窗口
（class `tray_icon_app`）与主窗口，先 `ShowWindow(SW_MINIMIZE)`，再向托盘窗口投递
`WM_USER_TRAYICON`（6002）+ `WM_LBUTTONUP`（0x0202）——等价于 shell 派发的左键抬起：

```
main=435687654 tray=152178374
minimized before click=True
restored after tray click=True
exited=True code=0
```

即 tray-icon 事件回调 → `mpsc` → `request_repaint` → `ShellApp::logic` 取出命令 →
`Minimized(false)+Visible(true)+Focus` 全链路生效（日志 `out/tray-smoke-click.txt`）。
未对菜单项做同样的合成点击（需知道 muda 的内部 command id；已用原生菜单构造 + id→动作单测覆盖
映射部分，菜单弹出/真实点击留待人工验收）。

## 6. 遗留

1. **「结束当前演出」无运行时**：egui 外壳尚未接入 `logic::events` 演出协调器；菜单项按上游
   文案/位置实现，点击只写回执 `当前没有运行中的演出`。接入运行时后改为 `cancel()` 即可。
2. **关闭窗口不驻留托盘**：上游 `index.ts:587` 在非退出时 `main.hide()`；本任务范围未包含
   close-to-tray，窗口 X / Esc 仍直接退出（此时 `save_required_state` 会走一遍并移除托盘）。
   若后续要做：拦截 `close_requested` + `ViewportCommand::CancelClose` + `Visible(false)`，
   托盘左键已有「取消最小化 + Visible(true) + Focus」路径可复用。
3. **通知区域显示像素未截图验证**：托盘由 Explorer 绘制，没有稳定的逐图标截图 API；本报告验证到
   「同一 PNG 字节 + 同一 32×32 HICON 输入」为止，shell 缩放后的像素无法取证。
4. **「保存必需状态」当前为空**：外壳无 Store/服务/演出运行时，`save_required_state()` 只移除托盘
   并记录日志。这是 P2 Store 接入后的唯一落盘点，托盘侧无需再改。
5. **macOS / Linux 未实现/未验证**：`tray-icon` 有对应后端，但本任务只做 Windows；macOS 需主线程
   + 菜单栏语义，Linux 需 AppIndicator/KSNI，未在本次范围。
6. **Low 完整性环境**：见 §7；这是本机沙盒/目录标签问题，不是产品安装后的行为。tray-icon 在
   图标未注册时仍会打印 `Error removing system tray icon`（上游 crate 日志），启动自检的告警
   已给出可诊断原因。
7. **`--tray-icon-parity` 是开发验证入口**：读仓库 `resources/branding/`，发布物不依赖该路径
   （`Tray::install` 只用编译期 `include_bytes!`）。

## 7. 本机环境限制（工作目录 Low Integrity）

### 现象

从仓库目录启动 `target\release\too-desktop-egui.exe` 时：托盘图标不出现、`rect()` 为 `None`，
退出时 tray-icon 打印 `Error removing system tray icon`；主窗口与其余功能正常。

### 根因（已实测）

- 工作目录 `C:\Users\26959\文档\部署测试` 带 Low mandatory label（沙盒 ACL）：
  ```
  Mandatory Label\Low Mandatory Level:(OI)(CI)(NW)
  ```
  其下 exe 文件同样继承 `Low Mandatory Level`。
- 从该目录启动的进程实测 token 完整性级别 **IL=4096（Low）**；同一 exe 复制到
  `%TEMP%`、`C:\Users\26959\文档\部署测试2` 等无标签路径后启动为 **IL=8192（Medium）**。
- Explorer 以 Medium 运行；Low IL 进程的窗口消息/Shell_NotifyIcon 被 UIPI 挡住 →
  `NIM_ADD` 失败（tray-icon 不检查返回值），随后 `NIM_DELETE` 也失败（打印上述错误）。
- 对照实验：**与本项目无关的最小 eframe 探针**（同样 `tray-icon`，无 Skia/主题/自定义图标）
  在仓库目录运行 `rect=None`，复制到 `%TEMP%` 运行 `rect=Some(32×48 @ (2154,0))`。
  因此不是托盘接线或 Skia 集成的问题，而是目录完整性标签。

### 本地手工测试方法

```powershell
# 把 exe 复制到无 Low 标签的路径再运行（验证托盘图标/菜单/退出）
$exe = 'apps\desktop-egui\target\release\too-desktop-egui.exe'
Copy-Item $exe "$env:TEMP\TooDesktop-tray-test.exe" -Force
& "$env:TEMP\TooDesktop-tray-test.exe" --screen chat
# 机器翻译：在通知区域应出现 icon-32.png 托盘图标，tooltip「TooDesktop」，右键四项菜单
```

产品安装到 Program Files / AppData（Medium IL）不受此限制；此限制只影响本机从沙盒工作目录
直接运行未复制 exe 的调试方式。启动自检会在这种情况下打印：
`[tray] 警告：托盘图标未出现在通知区域（进程完整性级别低于 Explorer 或系统策略禁止；主窗口仍可正常使用）`。

## 8. 变更文件

| 文件 | 变更 |
| --- | --- |
| `apps/desktop-egui/src/tray.rs`（新增） | 托盘规格/安装/事件队列/ICO 帧验证/单测 |
| `apps/desktop-egui/src/main.rs` | 首帧创建、`logic` 取命令、动作执行、保存点、`on_exit`、`--tray-icon-parity` |
| `apps/desktop-egui/src/lib.rs` | `pub mod tray;` |
| `apps/desktop-egui/Cargo.toml` | `tray-icon = { version = "0.25", default-features = false }` |
| `apps/desktop-egui/Cargo.lock` | 自动更新（tray-icon/muda/windows-sys 0.61.2 等） |
| `docs/tray-capability-report.md`（新增） | 本报告 |
| `docs/pixel-ref/icon-parity-report.md` | 托盘行从「后续项」更新为已实现并引用本报告 |
| `apps/desktop-egui/out/`（忽略产物） | `tray-icon-parity.txt`、`tray-verify-*.png`、`tray-verify-screens.txt`、`tray-verify-screen-hashes.json`、`tray-smoke-ok.txt`、`tray-smoke-lowil.txt`、`tray-smoke-click.txt` |

> **时效说明（复审修复后更新）**：本报告完成于 `74468e1`（托盘+下载批次）。此后窗口生命周期批次实现了「关闭到托盘」与状态落盘，`save_required_state()` 也不再为空；测试计数以全仓最终实测为准（复审时 592 passed / 25 ignored）。本报告保留为当时快照。
