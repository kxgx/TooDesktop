# P3 素材层（AssetService + too-asset 字节服务）报告

> 日期：2026-11-28（logic-p3，DSH 子代理）
> 工作目录：`C:\Users\26959\文档\部署测试\TooDesktop-Rust`
> 范围：`apps/desktop-egui/src/logic/assets.rs`（+ `assets/probe.rs`、`assets/range.rs`）、
> `logic/store.rs` 的素材行读写、`logic/desktop.rs` 的命令接线、`logic/media.rs` 一处 re-export、
> `Cargo.toml` 图片解码 feature、`tests/assets_ffmpeg.rs`、`tests/assets_smb.rs` 与 `docs/`。
> **未改** `packages/**`、工作流、`native/too-core`、屏幕绘制代码；未做 Git 操作；**未改 schema/DDL**。
>
> 结论：图片（PNG/JPG/WebP）可导入/探测/缩略/删除；视频复用已就绪的 ffmpeg 媒体层做探测 +
> 首帧缩略图；`too-asset` 的 URL/Content-Type/HTTP Range 语义在纯逻辑层复刻；删除被占用素材的
> 拒绝文案与 `store.ts:95-99` 逐字一致；旧库中的素材行、缩略图与文件仍可读；默认 `cargo test`
> 不启动任何子进程，像素基线未动。

---

## 1. 先看结论

| 项 | 数值 / 结论 |
|---|---|
| `cargo test`（2026-11-28 最终） | **lib 229 通过 / 2 忽略** + bin 2 通过；0 失败 0 warning |
| 素材集成测试（均 `#[ignore]`） | `assets_ffmpeg` 2/2、`assets_smb` 1/1、既有 `media_ffmpeg` 10/10 全部通过（`--include-ignored` 手动跑） |
| P3 新增用例 | **27 个**：22 个素材单元/范围 + 2 个命令接线（默认跑）；2 个视频 ffmpeg + 1 个 SMB（`#[ignore]`） |
| `cargo fmt --check` | 0 diff |
| `--skia-card`（容差 0） | **912**（与基线一致；工具按设计以 exit 1 表示基线残差） |
| 10 屏离屏回归 | 全部 PASS ≤ 0.52%，且数字与 P2 **逐项相同**；与 P2 `out/p2-final-*.png` 逐字节 **0 差异** |
| 视频探测/缩略图 | 合成 320×180@10fps/2s → `320×180`、`durationMs=2000`、首帧 PNG 缩略图；全量/Range 字节一致 |
| SMB 大文件 | `X:\` 独立临时目录：36,005,813 字节 PNG，复制+`.partial` 改名+缩略图+删除 **6.68 s**（约 5.1 MB/s）通过 |
| 旧素材可读 | 真实库副本（schema 7、0 素材）注入 TS 形状旧行后可读；另有 P2 兼容夹具 2 张旧素材可读并通过 `too-asset` 取字节 |
| 真实库原始文件 | 只 `std::fs::copy`；原文件 SHA-256 `ACF4CA54…CD5E00`，未打开为可写 |
| schema | 未改 DDL；`meta.schema` 仍为 `7`；只对 `assets` 表做 `INSERT`/`DELETE` |
| 构建产物 | 最终 release exe（shell-nav 在最终源码上重建）37,028,352 字节，SHA-256 `EE64E428…E07C8B` |

---

## 2. 实现清单

### 2.1 `src/logic/assets.rs` — `AssetService`

| 能力 | 实现（对照 TS/Electron） |
|---|---|
| 导入 | `store.ts:125-148`：扩展名白名单 → `stat`（文件、非空、≤8 GiB）→ 随机 v4 UUID → 复制到 `<id><ext>.partial` → 改名为 `<id><ext>` → 探测 → 写 `<id>.thumb.png` → `INSERT INTO assets` |
| 冲突处理 | `<id><ext>` / `.partial` / `<id>.thumb.png` 任一存在就换新 UUID（最多 64 次）；v4 UUID 碰撞理论上不会发生，逻辑仍写死 |
| 失败清理 | RAII `ImportGuard`：任意一步失败删除 `.partial`、成品、缩略图（同 TS `catch`）；不会删掉别人的同名文件 |
| 多文件导入 | `index.ts:341-363`：逐文件错误（找不到 / 格式不支持 / 图片打不开 / 视频打不开），全部失败返回 `import_failed` + 换行文本，部分成功返回成功项 |
| 探测（图片） | `image` crate：先读头部尺寸（≤4000 万像素，同 `image-decode.ts:18`）再解码；宽高/时长与 TS `MediaInfo` 同义；缩略图固定宽 640 PNG（同 `nativeImage.resize({width:640})`） |
| 探测（视频） | 直接复用 `logic::media`：`ffprobe` JSON（宽高/时长/fps/codec/alpha）+ `ffmpeg -frames:v 1` 首帧；缩略图按最长边 640 的目标宽度缩放，PNG 保留 alpha |
| 素材对象 | `contracts/index.ts:90` 全字段：`id/name/kind/bytes/width/height/durationMs/createdAt/url/thumbnail/source`（`derivation` 缺省不写）；字段写入顺序同 `store.ts:140` |
| 文件/缩略图命名 | 仍是 `<uuid><ext>` 与 `<uuid>.thumb.png`（**不改** `assets/.thumbs`），与 Electron 双向可读 |
| 删除 | `store.ts:93-115`：内置 `source=sample` → `内置内容不能删除`；已发布/草稿演出 → `这个视频正用在演出“…”里，请先在演出工作室换掉视频或删除那场演出`；正在播放 → `这个视频正在桌面上播放，先换一个再删除`（均逐字）；然后清两套桌面列表/当前项/旧 `settings`/`characterAssetIds`/`outfitAssignments` → 存桌面状态 → 删行 → `force` 删文件/缩略图 |
| 使用情况 | `assets.usage` 复用 P2 `Store::asset_usage`（events/drafts/wallpaper/tuling/playing） |

### 2.2 `src/logic/assets/range.rs` — `too-asset` 等价字节服务

| 能力 | 实现（对照 `index.ts:293-311`） |
|---|---|
| URL | `too-asset://media/<36 位 id>[/thumb][?query]`；host 必须是 `media`；大小写不敏感；不匹配 → 404 空响应 |
| 定位 | 经 `Store::asset_path` / `thumbnail_path`（basename 校验 + 行存在 + 文件存在），路径穿越（`..`）在 URL 层就被拒绝 |
| 响应头 | `Accept-Ranges: bytes`、`Access-Control-Allow-Origin: *`、`Content-Type` 按 13 种扩展名表、`Cache-Control: private, max-age=3600`、`Content-Length` |
| Range | `bytes=<digits>-<digits?>`：无头/格式不认识 → 200 全量；越界/`start>end`/`start>=size` → 416 + `Content-Range: bytes */<size>`；合法 → 206 + `Content-Range: bytes a-b/size`；`end` 夹到 `size-1` |
| 读取 API | `range(start,end) → bytes`（闭区间、end 自动夹取、越界报错）、`read_all`、`open`（返回 `File`，供播放/解码自己 seek，避免整文件进内存） |
| 边界 | 0 字节文件返回 `Content-Length: 0`（Electron `Math.max(0,size-1)` 会算 1 但流为空；正常导入不会出现 0 字节） |

### 2.3 Store 与命令接线

| 位置 | 改动 |
|---|---|
| `logic/store.rs` | 新增 `insert_asset(id,file,data)` = `INSERT INTO assets VALUES (?,?,?)`；`delete_asset_row(id)` = `DELETE FROM assets WHERE id=?`（只碰 `assets` 表，不建表/不升 schema） |
| `logic/desktop.rs` | `Command` 新增 `assets.import`（`purpose` 可选枚举、`paths` 可选字符串数组，strict serde；执行时校验 1–50 项、3–1024 字符）与 `assets.delete`（uuid 校验）；`assets.usage` 改走 `AssetService`；导入返回素材对象数组 |
| `logic/media.rs` | 仅多 re-export `thumbnail_with_tools`（复用已探测元数据，避免视频导入重复跑 `ffprobe`） |
| `logic/mod.rs` | 注册 `pub mod assets;` |
| `Cargo.toml` | `image` 增加 `jpeg`/`webp` feature（仍无额外 DLL；PNG 原有） |

**P3 未做**：`MediaEditService` / `assets.derive`（帧/裁剪/裁剪视频）、音频导入、无 `paths` 时的文件选择器（属于窗口层）、删除时的角色占用检查（P6）。

---

## 3. 契约/数据对照

| 语义 | TS 证据 | Rust 实现 |
|---|---|---|
| 素材对象字段 | `contracts/index.ts:90` | `Asset` 结构体；导入产出同字段同 URL 格式 |
| 导入步骤/命名 | `store.ts:125-148` | 同样 `.partial` → rename → `<id>.thumb.png` → `assets` 行 |
| 删除文案 | `store.ts:95-99` | 三个拒绝码/文案逐字（`builtin_asset`/`asset_in_use`） |
| 删除顺序 | `store.ts:100-114` | 先清理并保存桌面状态，再删行，最后 `remove_file`（忽略不存在） |
| 素材使用面 | `store.ts:79-87` | P2 `AssetUsage` 原样复用 |
| 命令字段 | `contracts/index.ts:248-253` | `assets.import`（`purpose`/`paths`）、`assets.usage`、`assets.delete` 全部 strict |
| too-asset | `index.ts:293-311` | URL/头/Range/416/404 同语义；`Content-Type` 同表 |
| schema | `store.ts:27-33` | 未改任何 DDL；`meta.schema` 保持 7 |

---

## 4. 测试清单

### 4.1 默认 `cargo test`（不 spawn 子进程，24 个 P3 用例）

| 模块 | 用例 |
|---|---|
| `logic::assets`（22） | `imports_png_with_ts_asset_fields_and_thumbnail`、`imports_jpeg_and_generates_png_thumbnail`、`imports_multiple_files_and_reports_partial_errors_like_electron`、`rejects_unsupported_empty_oversize_and_corrupt_files_without_leftovers`、`name_conflicts_allocate_a_new_id_without_touching_existing_file`、`delete_refuses_builtin_event_and_playing_assets_with_ts_text`、`delete_cleans_desktop_references_row_and_files`、`legacy_database_copy_with_existing_assets_stays_readable`、`p2_compat_fixture_assets_are_readable_when_present`、`video_probe_path_is_isolated_from_default_tests`、`desktop_state_constant_is_unchanged`；`probe` 6 个（尺寸/缩略图缩放/坏图/video 宽度/RGBA→PNG/音频拒绝）；`range` 5 个（URL/头语义/类型表/200-206-416/读取 API） |
| `logic::desktop`（2） | `assets_import_usage_delete_commands_round_trip`、`assets_import_and_delete_argument_validation` |

### 4.2 `#[ignore]`（显式验证，13 个）

| 测试文件 | 用例 |
|---|---|
| `tests/assets_ffmpeg.rs`（2） | `imports_probes_thumbnails_and_deletes_synthetic_video`（ffmpeg `testsrc2` 合成视频 → 导入/探测/缩略图/Range/删除）、`corrupt_video_import_is_rejected_without_leftovers` |
| `tests/assets_smb.rs`（1） | `smb_large_png_import_copies_renames_and_deletes`（`X:\` 下 3000×3000 ≈36 MB PNG，数据根也在 SMB） |
| `tests/media_ffmpeg.rs`（既有 10） | 探测/缩略图/播放/seek/alpha/性能，全通过（证明播放方案未因 P3 改动退化） |

---

## 5. 运行与证据

```powershell
cd apps/desktop-egui
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
$tmp = Join-Path (Get-Location) 'target\test-tmp\cargo-temp'
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
$env:TMP=$tmp; $env:TEMP=$tmp

cargo test                       # lib 229 通过 / 2 忽略 + bin 2 通过；0 失败
cargo fmt --check                # exit 0

# 素材集成（手动，会启动子进程）
$env:TOO_FFMPEG_DIR='C:\ffmpeg\bin'
cargo test --test assets_ffmpeg -- --include-ignored --nocapture   # 2/2
cargo test --test assets_smb   -- --include-ignored --nocapture   # 1/1；36,005,813 bytes / 6.68 s
cargo test --test media_ffmpeg -- --include-ignored               # 10/10（既有播放/探测）

# 像素
.\target\release\too-desktop-egui.exe --skia-card out\skia-card-p3.png
# → 差异 912（容差 0），与 out/skia-card-p2.png 逐像素 0 差异
foreach($s in 'chat','wardrobe','show-editor','creation-canvas','settings-models','settings-runtime','wizard','floating-ball','rps','music-mode'){
  .\target\release\too-desktop-egui.exe --skia-screen "out\p3-screen-$s.png" --screen $s
  .\target\release\pxdiff.exe "out\p3-screen-$s.png" "out\p2-final-$s.png" --threshold 0
}
```

### 5.1 10 屏离屏（`--skia-screen` 对 `docs/pixel-ref`，容差 0，基线 0.52%）

| 屏幕 | 差异像素 | 比例 | 结果 | 与 P2 final 对比 |
|---|---:|---:|---|---:|
| chat | 5,529 | 0.2212% | PASS | 0 |
| wardrobe | 4,055 | 0.1622% | PASS | 0 |
| show-editor | 12,773 | 0.5109% | PASS | 0 |
| creation-canvas | 9,485 | 0.3794% | PASS | 0 |
| settings-models | 4,711 | 0.1884% | PASS | 0 |
| settings-runtime | 3,943 | 0.1577% | PASS | 0 |
| wizard | 2,603 | 0.1041% | PASS | 0 |
| floating-ball | 2,095 | 0.0838% | PASS | 0 |
| rps | 4,508 | 0.1803% | PASS | 0 |
| music-mode | 4,270 | 0.1708% | PASS | 0 |

`--skia-card` 与 P2 卡片图也逐字节 0；本轮只加逻辑模块，未改任何绘制代码。

> 收口复核：shell-nav 在最终共享源码上重建 release 后，用最终 exe 复跑
> `--skia-card` 仍 **912**（vs `out/skia-card-p2.png` 0）、10 屏仍为上表同一组数字且
> vs `out/p2-final-*.png` 全部 **0**；`cargo test` 229 lib / 2 bin、`cargo fmt --check` exit 0。

### 5.2 ffmpeg 合成视频（`tests/assets_ffmpeg.rs`）

```text
[r] 合成：testsrc2=320x180@10fps/2s + libx264（35,307 字节）
导入：kind=video, width=320, height=180, durationMs=2000, bytes=35307
缩略图：<uuid>.thumb.png，PNG 320x180（媒体层只缩不放；Electron 会放大到 640x360）
too-asset：200 全量 = 源字节；206 bytes=0-99 = 前 100 字节；Content-Range bytes 0-99/35307
删除：assets 行/文件/缩略图全部消失，assets 目录为空
```

### 5.3 SMB 大文件（`tests/assets_smb.rs`）

```text
X:\too-p3-assets-<pid>-<timestamp>\     ← 只建自己的临时目录，结束删除
源：大图 3000x3000.png，36,005,813 字节（伪随机像素，PNG 压不动）
数据根也放 X:\...\data：复制 → .partial → rename → 缩略图（640 宽）→ DELETE
结果：36,005,813 字节 / 6.68 s（约 5.1 MB/s），首尾 4 KB 抽查一致，无 .partial 残留
```

### 5.4 旧素材可读

1. **真实库副本**（`../TooDesktop/.data/app/too-desktop.sqlite`，57,344 字节，schema 7，assets 表 0 行）：
   只复制到 `target/test-tmp/`；在复制件里按 `store.ts:140` 形状注入 2 行旧素材（含 `source: sample`），
   `AssetService::assets/asset` 全部读回；`too-asset` 取原文件与缩略图字节一致；sample 删除被拒、用户素材可删。
   原文件全程只被 `std::fs::copy` 读取（SHA-256 `ACF4CA54…CD5E00` 不变）。
2. **P2 兼容夹具**（`out/p2-compat/too-desktop.sqlite` + `assets/image.png|video.mp4`）：
   2 张旧素材行 + 文件可读、`asset()` 字段一致、`too-asset` 返回 10 字节文件；`out/` 不存在时该用例自动跳过。

---

## 6. 遗留项

1. **`MediaEditService` / `assets.derive`**（`contracts/index.ts:228`）：帧/裁剪/裁剪视频未实现；ffmpeg 已具备能力，建议 P3b/P5 接。
2. **音频导入**：TS 支持 WAV/MP3/FLAC/M4A/AAC/OGG（波形缩略图）；P3 只导入图片/视频，音频旧素材仍可读/删。GIF/BMP/AVIF/ICO/TIFF/HEIC 的转 PNG 同样留待后续。
3. **`assets.import` 无 `paths`**：逻辑层返回 `invalid_request`；文件选择器属窗口层（P4）。
4. **角色占用检查**：TS `Application` 先查 `characters.usedBy`（角色域 P6）；P3 只查内置/演出/草稿/桌面播放。
5. **视频缩略图像素差异**：媒体层缩略图只缩不放，小于 640 的视频保持原尺寸；Electron canvas 会放大。只影响缩略图像素，不影响素材内容/播放。
6. **大文件字节服务内存**：`serve` 按 Range 读进内存；播放/大视频请用 `TooAssetServer::open`（或既有 `VideoPlayer`）保持流式。

---

## 7. 文件清单（本轮）

| 文件 | 说明 |
|---|---|
| `apps/desktop-egui/src/logic/assets.rs` | 新增：`AssetService`（导入/探测分发/缩略图/删除/使用情况/旧库读取）+ 22 个测试 |
| `apps/desktop-egui/src/logic/assets/probe.rs` | 新增：图片 `image` crate 探测 + 640 宽缩略图；视频复用 `logic::media`；媒体错误映射 + 6 个测试 |
| `apps/desktop-egui/src/logic/assets/range.rs` | 新增：`too-asset` URL/Content-Type/Range/响应/读取 API + 5 个测试 |
| `apps/desktop-egui/src/logic/store.rs` | 改：`insert_asset` / `delete_asset_row`（仅 `assets` 表） |
| `apps/desktop-egui/src/logic/desktop.rs` | 改：`assets.import` / `assets.delete` 命令 + 2 个测试；`assets.usage` 走 AssetService |
| `apps/desktop-egui/src/logic/media.rs` | 改：re-export `thumbnail_with_tools`（复用探测结果） |
| `apps/desktop-egui/src/logic/mod.rs` | 改：注册 `assets` 模块 |
| `apps/desktop-egui/Cargo.toml` / `Cargo.lock` | 改：`image` 增加 `jpeg`/`webp` feature（无新 DLL） |
| `apps/desktop-egui/tests/assets_ffmpeg.rs` | 新增：ffmpeg 合成视频导入/缩略图/Range/删除（`#[ignore]`） |
| `apps/desktop-egui/tests/assets_smb.rs` | 新增：SMB 36 MB 大文件复制/改名（`#[ignore]`） |
| `docs/p3-assets-report.md` | 本报告 |
| `docs/rust-port-plan.md` | 更新 §P3 完成状态 + 遗留项 |

`cargo test` 最终结果：**lib 229 通过 / 2 忽略 + bin 2 通过，0 失败**；`cargo fmt --check` **0 diff**；
`--skia-card` **912**；10 屏 **全部 PASS** 且与 P2 逐字节 0 差异。
