# 壁纸库 / 衣橱真实交互接线报告

> 范围：`apps/desktop-egui/` 的 **wallpaper-library** 与 **wardrobe** 两屏（屏绘制 + 必要小改），
> 以及本报告。未改 TS、工作流或其它屏。基线 HEAD：`d809a83`。
>
> 结论：两屏的「应用/停止」「设为桌面/添加视频」已接到真实 `Store` +
> `PlaybackController`（`MediaRuntime` = `NativeClientFactory` + `LivelyBackend`）；
> 空闲态 12 屏 `--skia-screen` 与 `out/interaction-baseline/` **逐字节相同**，
> `--skia-card` 仍为 **912**（SHA 相同）。本机缺 Lively，真实成功链路按设计
> `#[ignore]` 跳过，真实失败链路（上游中文文案 + Store 回滚）已跑通。

## 1. 能力清单

### 1.1 我的壁纸（wallpaper-library）

| 能力 | 真实行为 |
|---|---|
| 卡片「设为桌面」 | 取真实素材库第 i 项（不足 3 项回落到第一项）→ `PlaybackController::play(..., Wallpaper, asset, autoPlay=false)`：先写 `desktop-playback:v1`，再经 `MediaRuntime` 调 Lively 应用；失败按 P2/TS 的 rollback 语义恢复上一份桌面状态 |
| 当前壁纸反映 | 第 4 列（静态基线为空）画「当前桌面」卡：真实名称、静态/动态、`w × h`、「使用中」；当前封面右上角画「使用中」角标；右上「未启用」→「正在使用」；播放条左侧显示真实状态 |
| 「停止」 | 第 4 列卡的「停止」按钮 → `PlaybackController::stop` → `LivelyBackend::stop` + `machine.stop`（清 `activeMode`），屏上恢复「尚未启用桌面」并提示「已恢复系统桌面」 |
| 「导入壁纸」 | 顶栏主按钮 → rfd（PNG/JPG/JPEG/WebP/MP4/WebM/MOV，多选）→ `AssetService::import_files` → 刷新素材库；空库点「设为桌面」显示上游空状态文案 |
| 错误文案 | Lively 缺失：`找不到 Lively 壁纸引擎，请先运行环境安装`；Store 校验错误原样显示（如 `壁纸需要图片或视频`）；空库：`还没有内容。点击右上角“导入壁纸”，添加图片或视频。` |
| 空闲态 | `WallpaperLive::engaged() == false` 时不挂 Skia 动态回调，主窗口继续走 `screens::render_screen` 的静态屏；单测 CPU 光栅逐字节比较为 0 差异 |

### 1.2 衣橱（wardrobe）

| 能力 | 真实行为 |
|---|---|
| 装扮格选择 | 9 个可见内置装扮（`TILE_IDS`，与参考帧名称一一对应）→ `DesktopPlayback::outfit_select` 持久化；覆盖层重绘舞台标题、选中格粉条与名称色 |
| 装扮卡「设为桌面」 | dock 按钮 → 新增 `PlaybackController::apply_outfit`：`DesktopPlayback::outfit_apply` 把本套 `outfitAssignments` 的日常按素材表顺序替换图零零播放列表（`timing=duration`、`autoPlay=true`、第一条为 current），再交 `MediaRuntime` 真实应用；失败回滚整套替换 |
| 「停止」/恢复 | 复用 `PlaybackController::stop`（与壁纸库同一宿主），清 `activeMode` 并恢复系统桌面 |
| 日常轮播 | 主窗口每 1 s 调 `DesktopMedia::tick` → `PlaybackController::tick`；`RuntimeEvent::Advance` 自动 `next`（P4a 的 dailies 轮播） |
| 「添加视频」 | 「本套内容」tab / 右上 peek 打开面板 → 「添加视频」→ rfd（MP4/WebM/MOV）→ `AssetService::import_files` → `DesktopPlayback::outfit_assign` 绑定当前装扮 → 重新解析日常并刷新屏状态；成功提示 `已加入当前装扮（衬衣）` |
| 空日常 | 无日常时按钮保持参考帧的 disabled 外观、点不动（上游 `disabled` 语义）；若状态机直接收到应用请求，提示 `这套装扮暂无日常壁纸，当前播放列表已保留` |
| 应用态判定 | 从 Store 复算：`activeMode==tuling` + 播放列表 == 本套日常（顺序/`duration`）+ current 属于日常；添加新视频后自动变回「未应用」，符合上游 `applied` 条件 |
| 空闲态 | 默认「衬衣 / 无日常 / 未应用 / 面板关闭」时 `WardrobeLive::engaged() == false`，不挂动态回调；单测 CPU 光栅 0 差异 |

## 2. 接线结构

```
main.rs (ShellApp)
  ├─ wallpaper_live::interact / wardrobe_live::interact   // 不可见 egui 命中区，不改底图
  ├─ WallpaperLive / WardrobeLive                         // 纯状态机 + Skia 覆盖层 + 快照
  └─ DesktopMedia (lazy)                                  // 生产端口
        ├─ Store (too-desktop.sqlite, WAL)
        └─ PlaybackController
              ├─ DesktopPlayback                            // P2 持久化状态机
              └─ MediaRuntime
                    ├─ NativeClientFactory                  // 原生 JSON-lines 运行器（互动演出用）
                    ├─ LivelyBackend                        // 壁纸引擎（图片/视频壁纸、日常）
                    ├─ PlaceholderVideoSurface
                    └─ SystemClock
```

- **懒加载**：只有进入两屏或首次交互才 `DesktopMedia::open`（第二个 Store 连接 + 装配宿主，
  不 spawn）；截图/离屏模式永不打开。
- **默认不 spawn**：`DesktopMedia::open` 不启动 Lively/原生运行器；真正进程只在应用壁纸时由
  `LivelyBackend::ensure` 触发。`NativeClientFactory` 为 `MediaRuntime` 的固定组成，当前两屏
  的图片/视频素材不经过原生运行器（原生运行器服务于互动演出，后续屏复用同一宿主）。
- **每秒调度**：`DesktopMedia::needs_tick` 仅在 `preparing/running/restoring` 时申请 1 s 唤醒；
  停止/空闲后不再定时重绘。
- **退出**：`on_exit` 调 `DesktopMedia::close`，停止 Lively 并清状态。

### 2.1 新增/修改文件

| 文件 | 作用 |
|---|---|
| `apps/desktop-egui/src/wallpaper_live.rs`（新） | 壁纸库交互状态机、端口、命中、覆盖层、空闲像素单测 |
| `apps/desktop-egui/src/wardrobe_live.rs`（新） | 衣橱交互状态机、端口、命中、覆盖层、空闲像素单测 |
| `apps/desktop-egui/src/desktop_media.rs`（新） | 两屏生产后端（Store + PlaybackController + NativeClientFactory + Lively），端口实现，注入假宿主单测 |
| `apps/desktop-egui/src/logic/playback.rs` | 新增 `PlaybackController::apply_outfit`（持久化替换 + 媒体 + 回滚）及 3 个单测 |
| `apps/desktop-egui/src/logic/assets.rs` | 新增轻量素材视图 `MediaItem` / `MediaKind`（不复制 URL/派生信息） |
| `apps/desktop-egui/src/main.rs` | 两屏命中/快照/覆盖层切换、rfd 后台选择、导入/绑定、每秒 tick、退出清理 |
| `apps/desktop-egui/src/lib.rs` | 注册 3 个新模块 |
| `apps/desktop-egui/src/wardrobe.rs` | 仅新增 `--text-faint` 令牌（交互层次要计数）并纳入 theme.json 单测；绘制路径未改 |
| `apps/desktop-egui/tests/p9_wallpaper_wardrobe.rs`（新） | 2 个 `#[ignore]` 真实链路用例（缺运行器/ffmpeg 时跳过） |

## 3. 上游语义对照

| Rust 动作 | 上游 | 文案/行为 |
|---|---|---|
| 壁纸卡片「设为桌面」 | `desktop-library.tsx:82` `desktop.play` | `desktop-playback.ts:107`：写 current/settings，`applyProfile`；失败 `rollback` |
| 壁纸「停止」 | `desktop.stop` | `desktop-playback.ts:158`：`stopBackend` + 清 `activeMode`，状态「已恢复系统桌面」 |
| 空素材库 | `desktop-library.tsx:84` | 「还没有内容」「点击右上角“导入壁纸”，添加图片或视频。」 |
| 衣橱「设为桌面」 | `desktop.outfit.apply`（`desktop-library.tsx:71`） | `desktop-playback.ts:112-124,155-157`：日常替换列表、`duration`、`autoPlay`；空日常 `empty_outfit` |
| 衣橱「添加视频」 | `character-wardrobe.tsx:68,72` + `app.tsx:128-131,266` | 选视频 → 导入 → `desktop.outfit.assign` → 提示「已加入当前装扮（{name}）」 |
| 应用态文案 | `character-wardrobe.tsx:48-49` | `设为桌面` / `正在设为桌面…` / `已设为桌面`；「当前正在播放这套装扮的日常。」；无日常「这套装扮暂无日常，当前桌面保持不变。」 |
| 失败文案 | `native.ts:80` / `lively.ts` | `找不到桌面交互运行器` / `找不到 Lively 壁纸引擎，请先运行环境安装` / Store 原始中文 |
| 装扮绑定 | `desktop-playback.ts:255` | `desktop.outfit.assign`：先移除同条目旧归属，再写 `{item, outfitId}`，并补 `characterAssetIds` |

## 4. 测试

### 4.1 默认（不 spawn）

隔离 `CARGO_TARGET_DIR=target/p9-verify`，`CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=1`，
`TEMP/TMP=target/av-temp`：

```powershell
$env:SKIA_BINARIES_URL="file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz"
$env:CARGO_TARGET_DIR="...\apps\desktop-egui\target\p9-verify"
$env:CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL="1"
$env:TEMP="$env:CARGO_TARGET_DIR\..\av-temp"; $env:TMP=$env:TEMP
cargo test --release --lib
```

结果：**664 passed / 0 failed / 10 ignored**（`--test-threads=1` 全量复跑）。

| 用例组 | 数量 | 覆盖 |
|---|---:|---|
| `wallpaper_live::tests` | 10 | 空闲 0 像素、应用/回退/空库/失败文案、停止、导入、命中边界、覆盖层区域 |
| `wardrobe_live::tests` | 14 | 空闲 0 像素、装扮选择、应用/失败/空日常、添加视频绑定、内容面板、命中边界 |
| `desktop_media::tests` | 7 | 素材过滤（音频/样张）、真实端口注入假宿主、应用/停止/回滚、日常状态、非视频拒绝 |
| `logic::playback::tests::apply_outfit_*` | 3 | 日常替换 + 宿主调用、空日常文案、宿主失败整套回滚 |
| 其余既有用例 | 630 | 像素/Store/主题/窗口/设置等，无回归 |

说明：全量并行/单线程首次运行时，既有的
`logic::api::tests::body_limit_is_exactly_64_kibibytes`（本机 127.0.0.1 监听 + 64 KiB
请求时序）偶发一次失败；该用例单跑连续 4 次通过，随后单线程全量 664 全绿。
与本次改动文件无关（本轮未改 `logic/api/**`）。

另：debug 目标（`target/`）全量 `cargo test --lib` 同样通过（加 `applied` 用例前 663，
之后 release 全量 664）。

`cargo fmt --check`：**exit 0**。

### 4.2 `#[ignore]` 真实链路

```powershell
cargo test --release --test p9_wallpaper_wardrobe -- --ignored --nocapture
```

结果：**2 passed**（本机缺少 Lively，成功链路按设计 skip）：

- `real_wallpaper_and_wardrobe_chain`：打印
  `skip: 找不到 Lively 壁纸引擎（.runtime/lively 为空或未安装）`；
- `real_backend_without_lively_reports_upstream_text_and_rolls_back`：
  用真实 `DesktopMedia::open`（真实 Store + MediaRuntime + Lively 缺失）应用样张，
  断言错误恰为 `找不到 Lively 壁纸引擎，请先运行环境安装`，且 `activeMode == None`
  （Store 回滚）、`current == None`。**通过**。

原生运行器 `too-desktop-runtime.exe` 存在（`native/desktop-runtime/target/x86_64-pc-windows-msvc/release`），
本机仅缺 `.runtime/lively/Lively.exe`；装上 Lively 后可跑完整成功链路（含衣橱视频段用
ffmpeg 现场生成 0.5 s MP4）。

### 4.3 交互启动冒烟

以临时 `TOO_DATA_DIR` 启动 `--screen wallpaper-library`，保持 4 s：

- 进程存活、无 panic；
- stderr 出现 `[desktop-media] 已装配真实宿主（Store + Lively + NativeClientFactory；尚未 spawn）`；
- stderr 没有本功能触发 Lively/原生运行器的记录（任务管理器里残留的
  `too-desktop-runtime` 进程启动于其它工程/前一天，不属于本次冒烟）。

## 5. 像素验收

### 5.1 空闲态 12 屏

最终 release 二进制的 `--skia-screen` 输出与 `apps/desktop-egui/out/interaction-baseline/`
**逐字节相同**（PNG + diff 热力图均 SHA-256 相同），pxdiff 与基线完全一致：

| 屏 | 差异 / 2,500,000 | 比例 |
|---|---:|---:|
| chat | 5,529 | 0.2212% |
| creation-canvas | 9,485 | 0.3794% |
| floating-ball | 2,095 | 0.0838% |
| music-mode | 4,270 | 0.1708% |
| rps | 4,508 | 0.1803% |
| settings-models | 4,711 | 0.1884% |
| settings-runtime | 3,943 | 0.1577% |
| show-editor | 12,773 | 0.5109% |
| task-center | 4,110 | 0.1644% |
| **wallpaper-library** | **3,299** | **0.1320%** |
| **wardrobe** | **4,055** | **0.1622%** |
| wizard | 2,603 | 0.1041% |

12 屏主 PNG 的 SHA-256 均与基线相同；产物目录 `apps/desktop-egui/out/p9-idle-final/`。

### 5.2 Skia 验证卡

`--skia-card`：**差异 912 / 174,666（容差 0）≤ 基线 912**，主 PNG
`skia-card.png` SHA-256 与 `out/interaction-baseline/skia-card.png` 相同。

### 5.3 交互态变化（CPU 光栅，仅记录，不参与空闲基线）

| 状态 | 变化像素（设备 px / 2,500,000） | 说明 |
|---|---:|---|
| 壁纸应用成功（当前壁纸 + 使用中角标 + 播放条） | 127,244 | 第 4 格 + 播放条左段 + 当前封面角标；封面主体（不含角标）0 差异 |
| 衣橱选中「晴日学园」 | 4,939 | 舞台标题 + 选中格粉条 + 两个格名色 |
| 衣橱打开「本套内容」 | 216,165（抽屉区域） | 面板覆盖装格/分页，底部活动入口保留 |
| 衣橱「已设为桌面」 | 12,085 | dock 按钮 + 说明 + 左下提示；舞台上 1000 CSS 内 0 差异 |

数值来自 `wallpaper_live::tests::active_snapshot_changes_player_and_fourth_card_only`、
`wardrobe_live::tests::selecting_outfit_calls_backend_and_switches_title`、
`content_panel_draws_only_when_open`、`applied_state_changes_dock_and_note_only`
（`cargo test --lib ... -- --nocapture` 可复现）。

## 6. 设计取舍与遗留

1. **封面是参考帧烘焙位图，真实库以覆盖层反映**：3 张封面底图仍是像素基线的一部分；
   交互时第 i 张卡应用到真实素材库第 i 项（不足回落到第一项），当前状态在第 4 格与播放条
   显示真实名称/类型/尺寸。未做真实缩略图替换（会破坏静态基线并引入解码/缓存成本）。
2. **本机无 Lively**：真实成功链路无法在本机执行；已用假宿主覆盖应用/回滚/停止/日常替换，
   并用真实 `MediaRuntime` 覆盖失败文案与回滚。安装 `.runtime/lively` 后运行
   `#[ignore]` 用例即可补成功链路证据。
3. **原生运行器**：`MediaRuntime` 已按租约接入 `NativeClientFactory`，但图片/视频壁纸/日常
   走 Lively；原生运行器只在互动演出（event）时 spawn。当前两屏没有 event 项，
   因此「无运行器」分支只在后续演出屏出现；`native::MSG_RUNTIME_MISSING` 未被改写。
4. **内置装扮日常**：Rust 仍未移植 TS 角色目录的内置日常赋值（P2 既有边界），
   新库的「衬衣」在「添加视频」前没有日常，显示空日常说明；添加视频后即可设为桌面。
   这与上游「这套装扮暂无日常，当前桌面保持不变」一致。
5. **多显示器**：两屏与 `DesktopMedia` 使用 `FallbackDisplays` 单主屏（`primary`），
   与 `Application` 的兜底同语义；真实多屏枚举仍属窗口层遗留。
6. **媒体失败回滚范围**：`PlaybackController` 失败时恢复持久化状态并停止 Lively，
   但不重新拉起上一张壁纸（沿用 P4a 的既有 rollback 行为；TS 会重新 `applyProfile`）。
   屏上会回读 Store 显示失败前的 current，实际桌面停在「已停止」状态。
7. **未做 UI 自动化点击**：命中区/状态机/注入后端/像素覆盖层均有单测；真实点击路径在
   启动冒烟中确认无 panic，但未做端到端鼠标事件回放。

## 7. 复验命令

```powershell
cd apps/desktop-egui
$env:SKIA_BINARIES_URL="file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz"

# 默认测试（不 spawn）
cargo test --lib

# 12 屏 + 验证卡
$bin="target/p9-verify/release/too-desktop-egui.exe"
foreach ($s in @('chat','creation-canvas','floating-ball','music-mode','rps','settings-models',
                 'settings-runtime','show-editor','task-center','wallpaper-library','wardrobe','wizard')) {
  & $bin --skia-screen "out/p9-idle-final/$s.png" --screen $s
}
& $bin --skia-card out/p9-idle-final/skia-card.png

# 真实链路（缺 Lively 时成功段 skip；失败段必过）
cargo test --test p9_wallpaper_wardrobe -- --ignored --nocapture
```
