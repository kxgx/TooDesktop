# 演出编辑器接入报告（第一增量）

日期：2026-11-29 ｜ 版本：0.1.7 ｜ HEAD：`d161c62` 后（异步 worker 模式）

## 数据源（不新造）

- 草稿：编辑域持久化数据（与 TS 版同一 Store/作品包格式），进入屏幕时 `Refresh` 读取草稿列表并打开最近草稿。
- 作品包：`.too-event` 导入/导出走 `logic::archive`（ZIP v1/v2 与上游一致）。
- 素材：`AssetService` 导入与查询；片段/动作/窗口/物理参数从草稿 spec 映射为视图模型。

## 已接命令（worker 串行，UI 只入队）

| 命令 | 语义 |
| --- | --- |
| `Refresh` / `NewDraft` / `OpenDraft(id)` | 读列表、新建草稿、打开指定草稿 |
| `ImportPackage`（rfd）/ `ExportAs` | 导入/导出 `.too-event` |
| `AddVideo{paths}` | rfd 选择 → 素材导入 → 追加片段 |
| `DeleteClip` / `DeleteAction` | 删除片段/动作 |
| `ReorderClip(direction)` | 片段上移/下移 |
| `Save` / `Seek(ms)` / `PlayPause` / `ZoomFit` / `CycleZoom` / `Scroll` | 保存、时间线定位、播放状态、缩放与滚动 |

## 架构

- `show_editor_worker.rs`（2,219 行）：编辑域适配 + 命令队列 + 视图模型（草稿/轨道/片段/动作/物理/窗口），单线程串行；重活（Store、素材导入、归档）全部在 worker。
- `show_editor_live.rs`（2,564 行）：状态机、命中区、时间线/预览/检查器绘制；播放状态 50 ms 重绘节拍，停止时零重绘；空闲态不新增像素。
- `main.rs`：`ShowEditorAction` → `EditorCommand` 入队；每帧 `try_recv` 消费 `EditorEvent`（数据/操作结果/错误）。
- `show_editor.rs`（静态屏）**一行未改**，空闲像素基线保持不变。

## 测试与像素

- 新增单测：`show_editor_live` 16 项 + `show_editor_worker` 23 项（视图映射、命中、命令、状态机、排序、空态、错误路径）。
- `cargo fmt --check` 0、`cargo check --release --all-targets` 0、`cargo build --release` 0。
- 12 屏主 PNG SHA 与基线一致：show-editor 差异仍 **10,399 / 2,500,000（0.4160%）**；task-center 3,060、chat 4,370 不变。
- `--skia-card`：**912 / 174,666（容差 0）**，与基线相同。
- 交互态（有草稿/播放/选中）差异未建 Chromium 基线，已留证待后续；本报告不宣称其逐像素一致。

## 已知限制（如实）

1. 预览为**时间线/片段状态渲染**，不渲染真实视频帧；真实桌面演出播放仍由演出/播放域负责，本屏未接「在桌面上试演」。
2. 上游「物理/图标效果编辑」的完整参数面板未逐项迁移（视图模型已包含 force/window 数据）。
3. 未做拖拽排序/时间线拖拽动画（提供选择/删除/上移下移/seek/滚动的最小闭环）。
4. 交互态无 Chromium 参考图基线；空闲态与 12 屏基线一致。
5. 本机安全软件会把未签名 Rust 测试二进制误判隔离，故本批未在本机执行测试；以 CI 结果为准（见 `docs/security-audit.md`）。
