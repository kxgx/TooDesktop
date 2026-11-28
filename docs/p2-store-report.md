# P2 核心 Store 与桌面状态（读 + 受控写）报告

> 日期：2026-11-28（logic-p2，DSH 子代理）
> 范围：`apps/desktop-egui/`（`src/logic/store.rs` + `src/logic/store/contracts.rs`、`src/logic/desktop.rs`、
> `src/logic/runtime.rs`、`src/runtime_settings.rs` 只读接线、`src/logic/core.rs` 测试环境修正、
> `src/logic/mod.rs` 注册、`Cargo.toml` 依赖、`tools/store-compat-check.mjs`）与 `docs/`。
> **未改** `packages/**`、工作流、`native/too-core`、其他屏幕绘制代码；未做 Git 操作。
> 结论：`too-desktop.sqlite` schema 7 可读可写（设置/播放列表/装扮归属/草稿/发布持久化），
> **无 schema/DDL 变更**；旧 Electron 侧（`node:sqlite` + 真实 zod 契约）可打开 Rust 写出的库并读到同样数据；
> 「设置 → 运行方式」接真实只读设置后与改动前基线**逐像素 0 差异**。

---

## 1. 先看结论

| 项 | 数值 / 结论 |
|---|---|
| `cargo test`（2026-11-28 最终） | **lib 194 通过 / 2 忽略** + bin 2 通过；media 集成 9 忽略（媒体代理）；**0 失败 0 warning** |
| P2 新增/相关用例 | **49 个**（store 27 + desktop 12 + runtime 4 + 运行方式屏 6；其中新增 45 个），全部通过；`write_compat_fixture` 为 `#[ignore]` 证据用例 |
| `cargo fmt --check` | 0 diff（媒体代理格式化其 2 处后复核；见 §9） |
| `--skia-card`（容差 0） | **912**（与基座基线一致；工具按设计以 exit 1 表示基线残差） |
| 「设置 → 运行方式」离屏 vs 参考图 | **3,943 / 2,500,000 = 0.1577%**，PASS（基线 0.52%） |
| 「设置 → 运行方式」vs 改动前离屏基线 | **0 / 2,500,000（0.0000%）**，逐字节相同 |
| 窗口实拍 vs 改动前基线 | **0 差异**（对比 `out/settings-runtime.png` / `-shot.png` / `-offscreen.png` 三个旧基线均为 0） |
| 最终 release 复核（媒体代理 `try_send` 修复后） | `--skia-screen` 仍 3943 / 0.1577% PASS、vs 旧基线 0；`--skia-card` 仍 912；`cargo test` 194+2+9 忽略、0 失败；`cargo fmt --check` 0 diff |
| 10 屏离屏回归 | 全部 ≤ 0.52%：chat 5529、wardrobe 4055、show-editor 12773、creation-canvas 9485、settings-models 4711、settings-runtime 3943、wizard 2603、floating-ball 2095、rps 4508、music-mode 4270（详见 §7） |
| 真实库样本 | 全程**只读复制**；原文件 SHA-256 `ACF4CA54…CD5E00` 与复制件相同（验证后未变） |
| Rust 写出的兼容性夹具 | `out/p2-compat/too-desktop.sqlite`，57,344 字节，SHA-256 `4B4FD83C…1951` |
| schema | `meta.schema = 7`；6 张表 DDL 与 `store.ts:27-33` 逐字相同；无新增字段/表 |

---

## 2. 实现清单

### 2.1 `src/logic/store.rs` — SQLite Store

| 能力 | 实现 |
|---|---|
| 打开 | `Store::open(root)`（写目标由 `TOO_STORE_WRITE` 决定）/ `open_with(root, StoreOptions)`；建 `<root>/assets` |
| 库设置 | `PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;` + `busy_timeout(5s)`；6 表 `CREATE TABLE IF NOT EXISTS`（与 TS 同 DDL/顺序） |
| schema 门 | `meta.schema` 只接受 `1`–`7`；否则 `StoreError{code:"database_version", message:"数据版本比当前应用新，请使用新版应用打开"}`（与 `store.ts:35` 逐字）；`<7` 时 `VACUUM INTO too-desktop.before-schema7.sqlite`（已存在不覆盖），最后写 `7` |
| meta | `meta_keys` / `meta_rows` / `meta_get` / `meta_set`；只读写 `schema`、`settings`、`desktop-playback:v1`，其余键（`retired-content:v1`、`builtin-*`…）原样保留 |
| settings | `settings()`（缺失 → `defaultSettings`，zod 默认值补齐）；`save_settings()`（先校验 + 素材文件存在性预检，再写 `meta.settings`） |
| 桌面状态 | `desktop_state()`（读 `desktop-playback:v1` → 清理遗留 `interactionWidget.idleAssetIds` → zod 同义归一化/校验 → 用 `settings` 覆盖 wallpaper 设置 → 缺行时按 `store.ts:55-63` 生成两套列表）；`save_desktop_state()`（`.trim()` 归一化 → 校验 → 普通壁纸列表不得含互动演出 → `BEGIN IMMEDIATE`：settings + state 一起提交/回滚，返回归一化状态） |
| 素材 | `assets(include_retired)`（`rowid DESC`，过滤 `retired-content:v1`）、`asset(id)`（行 + 文件）、`asset_path`/`thumbnail_path`（`^[a-f0-9-]{36}$`、basename、`.thumb.png`）、`asset_usage(id)`（events/drafts/wallpaper/tuling/playing） |
| 草稿/发布 | `drafts()`、`save_draft()`、`delete_draft()`；`published()`、`revision()`；`publish()`（`validate_event_spec` → 素材视频种类/裁剪范围 → `BEGIN IMMEDIATE` 内 `saveDraft` + `MAX(revision)+1` 写不可变版本） |
| 快照 | `snapshot()`（P2 子集：`desktop/assets/drafts/published/settings`） |
| 事务 | `with_immediate()`：`BEGIN IMMEDIATE` → 成功 `COMMIT` / 失败 `ROLLBACK`（与 TS 显式事务一致） |
| 一致性 | `integrity_check()` 暴露 `PRAGMA integrity_check` |
| 写副本开关 | `WriteTarget::{Primary,Copy}`、`StoreOptions::{primary,copy,with_copy_file,with_refresh_copy}`；副本首次从主库 `VACUUM INTO` 快照，之后独立读写 |

### 2.2 `src/logic/store/contracts.rs` — 契约类型 + zod 同义校验

- **类型**：`Settings`/`SettingsPatch`/`WallpaperLayout`/`WallpaperFit`/`WallpaperAssignment`、
  `DesktopState`/`DesktopMode`/`DesktopProfile`/`DesktopPlaylist`/`DesktopItem`/`ItemKind`/
  `InteractionWidget`/`InteractionPosition`/`CustomOutfit`/`OutfitAssignment`、
  `AssetUsage`/`DraftRecord`/`PublishedEvent`/`Snapshot`。
- **zod 对应**：`deny_unknown_fields` ↔ `.strict()`；`#[serde(default)]` ↔ `.default()`
  （`wallpaperLayout=single`、`wallpaperFit=cover`、`interactionWidget.enabled=true`、
  `catalogVersion=0`、`favoriteOutfitIds=[]`、`selectedOutfitId=shirt-v1`…）；
  `.trim()` 在写入前归一化；`serialize_js_number` 让整分钟写成 `12` 而不是 `12.0`（同 `JSON.stringify`）。
- **UUID**：`is_uuid()` 精确复刻 zod v4 正则（8-4-4-4-12、版本位 `1-8`、变体位 `89ab`，另含全 0/全 f 特例）。
- **时间**：`now_iso()` 固定 `YYYY-MM-DDTHH:MM:SS.sssZ`（同 `new Date().toISOString()`，无额外 time 依赖）。
- **ID/数量**：播放列表 ≤30、条目 ≤200、名称 trim 1–60、interval 5–86400 整数、同 kind+id 去重、
  `selectedPlaylistId` 必须存在；收藏 ≤2000、自定义装扮 ≤200（`^custom-[a-f0-9-]{36}$`）、
  归属 ≤2000 且同一内容只能归属一套、图零零素材 ≤1000、自定义装扮名 trim 1–30。
- **草稿/演出（P2 结构化子集）**：顶层字段白名单、`id`/`assetId`/片段 UUID、`durationMs ≥ 500`、
  actions ≤64 且动作 ID 不重复/kind 已知/`atMs` 非负、`videoClips` ≤32 且 ID 唯一/时间非负、
  `videoEditing`/`actionLinks`/`tracks` 形状；演出额外校验名称、视频存在性、片段时间线不重叠、
  动作必须在时长内、关联动作-片段时间一致。
  **不校验**：动作子结构（fall/force-field/window/mouse 几何）、`windowTimelineIssues`、
  `mouseSequenceIssues`（P5，见 §8）。

### 2.3 `src/logic/desktop.rs` — `DesktopPlayback` 状态机 + `Application`

- **状态机**：`Idle → Preparing → Running → Restoring → Idle`，失败进 `Failed`（保存失败不改变已落盘状态）。
- **启动恢复**（`desktop-playback.ts:28-40`）：首次命令时加载状态 → 两套 `autoPlay=false` →
  当前互动演出回退到 `settings.wallpaperId` 对应的素材（无则 null）→ 立即持久化。
- **命令子集**（serde 手工严格解析，`tag="type"` + 各参数结构 `deny_unknown_fields`）：

| 命令 | 行为 |
|---|---|
| `snapshot` | 状态机清洗 + P2 快照子集 |
| `desktop.play` / `desktop.stop` / `desktop.next` | 切模式/当前项/自动播放；恢复系统桌面；上一项/下一项（含随机列表） |
| `desktop.settings` | 合并 patch → 校验 → 轮播列表/间隔/自动播放 → 分屏显式补分配（无显示器服务时仅用显式 `wallpaperDisplayId`）→ 提交 |
| `desktop.playlist.save/select/delete` | 保存（新增即选中）/选中（停自动播放）/删除（最后一个拒绝 `playlist_required`） |
| `desktop.autoplay` | 开：播放当前/第一项；关：持久化 `autoPlay=false` |
| `desktop.outfit.favorite/custom.save/custom.remove/select/assign` | 收藏、自定义装扮增改删（删除时归属转 null/收藏移除/选中回 `shirt-v1`）、浏览选择、内容归属 |
| `desktop.outfit.apply` | 用显式 `outfitAssignments` 解析日常 → 替换当前图零零列表（`装扮名 · 日常`、sequence/duration）→ 首项 + 自动播放 + 布局；无日常 → `empty_outfit` 且不破坏列表 |
| `assets.usage` | `asset_usage` JSON |
| `draft.save` / `draft.delete` | 保存并回显 spec / 删除 |
| `event.publish` | 返回 `{revisionId, revision, spec, publishedAt}` |

- **错误契约**：`Reply = {ok,data} | {ok:false,error,code}`；保留 TS AppError 文案
  （`普通壁纸列表不能包含互动演出`、`互动演出只能放在图零零桌面`、`播放列表不存在`、
  `至少保留一个播放列表`、`播放列表为空，请先添加内容`、`这场演出尚未发布或已移除`、
  `发布版本不存在`、`壁纸需要图片或视频`、`装扮需要一张图片`、`这套装扮不存在，请刷新后重试`、
  `这套装扮已删除`、`自己添加的装扮最多 200 套`、`这套装扮正在桌面上播放，先换一套再删除`、
  `这套装扮暂无日常壁纸，当前播放列表已保留`、`触发壁纸需要视频素材`、
  `演出时长或视频裁剪范围不能超过源视频时长`）与机器码。

### 2.4 `src/logic/runtime.rs` + `src/runtime_settings.rs` — 「设置 → 运行方式」只读接线

| 界面 | 真实来源 | TS 对应 |
|---|---|---|
| 本地 / 自定义在线选中 | `<data>/tuling/settings.json` 的 `mode`+`asr.mode`+`tts.mode` | `tuling-setup.tsx:10 currentWay` |
| 权限三选选中 | 同文件 `permission`（chat/confirm/full） | `tuling-settings.tsx:90` |
| `本地模型 n / m 已就绪` | `models::scan_models` 的 llm/asr/vad/wake/tts/voice 六项 | `model-guide.tsx:168-179 ModelSummary` |
| `未就绪：…` / 全就绪句 | 同上逐项 missing + `modelNames` 顺序 | 同上 |

- **只读**：不建目录、不写 `settings.json`、不碰 SQLite；文件缺失/损坏按参考机默认值降级。
- 绘制拆成 `draw()`（读真实数据）与 `draw_with(&data)`（真实/测试夹具同一像素路径）；
  本机真实数据 `local` + `confirm` + 0/6 与参考快照逐字相同 → 像素不变。
- 新增用例证明接线生效：`online_and_full_permission_change_pixels`（在线+放手做造成 >10,000 像素差）、
  `real_data_is_consistent_with_reference_conditions`（参考机条件下真实数据渲染 == 参考夹具，非参考机只校验自洽）。

### 2.5 其它改动

- `src/logic/mod.rs`：注册 `pub mod desktop; pub mod runtime; pub mod store;`。
- `Cargo.toml`：`rusqlite = { version = "0.32.1", features = ["bundled"] }`（静态链入 SQLite，无额外 DLL）、
  `uuid = { version = "1", features = ["v4"] }`。
- `src/logic/core.rs`：`core_path_returns_none_when_nothing_exists` 改为纯路径检查
  （本机 DSH 沙箱禁止测试进程写 `%TEMP%`，原用例的 `create_dir_all` 会 `PermissionDenied`；
  行为断言不变：没有可执行文件 → `None`）。同时删掉已无使用的测试 `temp_dir` helper。
- `tools/store-compat-check.mjs`：旧 Electron 侧只读校验器（`node:sqlite` + 仓库真实 zod 契约）。

---

## 3. 数据与写入语义（逐条对照 TS）

| 语义 | TS 证据 | Rust 实现 |
|---|---|---|
| 同库同 schema | `store.ts:26-40` | 同文件名、同 6 表 DDL、`meta.schema` 永远写 `7` |
| 旧版本备份 | `store.ts:36-39` | `VACUUM INTO too-desktop.before-schema7.sqlite`（存在即跳过） |
| `settings` 默认值 | `store.ts:43-46`、`contracts:118` | 缺失返回 `Settings::default()`；字段默认值同 zod |
| 素材预检 | `store.ts:49`、`74-78` | `save_settings` 逐 id 调 `asset()`（行 + 文件），顺序同 TS |
| 桌面状态清洗 | `store.ts:54` | 删 `interactionWidget.idleAssetIds`；wallpaper 设置以 `meta.settings` 为准 |
| 默认桌面状态 | `store.ts:55-63` | 两条随机 UUID 列表（「我的壁纸」`interval`、「衬衣 · 日常」`duration`）、`activeMode` 由壁纸设置推导 |
| playlist 约束 | `store.ts:67` | 错误码 `invalid_playlist` + 文案逐字；事务前拒绝 |
| 事务 | `store.ts:68-71`、`408-419` | `BEGIN IMMEDIATE` + `COMMIT`/`ROLLBACK`；发布版本不可变、`MAX(revision)+1` |
| 发布时长校验 | `store.ts:399-407` | 素材必须 video；`inMs+durationMs > asset.durationMs+100` → `invalid_duration` |
| 退役内容 | `store.ts:72-73,392` | `retired-content:v1` 过滤 assets/drafts/revisions（`include_retired` 可读全量） |
| 素材路径 | `store.ts:116-124` | ID 规则、basename、`.thumb.png`、缺行文案区分 |

**P2 明确不做**：媒体播放/显示器/角色目录/事件编辑器完整 schema（见 §8）。

---

## 4. 写副本 → 切主库（开关）

```text
TOO_STORE_WRITE=copy      → <data>/too-desktop.p2-copy.sqlite
                             首次打开从主库 VACUUM INTO 一致性快照；之后只写副本
TOO_STORE_WRITE=primary   → <data>/too-desktop.sqlite（默认：缺失/其它值都按主库）
```

- 测试 `copy_target_is_isolated_from_primary` 验证：副本读到主库数据 → 写副本 → 主库文件**逐字节不变** →
  副本重开仍读到新值 → `StoreOptions::copy().with_refresh_copy(true)` 重新快照回主库内容。
- 本报告所有真实库验证都用**临时目录里的只读复制件**；真实用户库原文件未被打开为可写（见 §6.3 哈希）。
- 遗留：P4 接入桌面播放后补「独占锁 + 迁移标记」防止 TS/Rust 双写（计划 §3.6 第 4 条）。

---

## 5. 测试清单（新增 45 个，P2 相关共 49 个）

| 模块 | 用例（全部通过） |
|---|---|
| `logic::store` | `schema_gate_accepts_1_to_7_and_writes_7_with_backup`、`schema_gate_rejects_0_8_and_garbage_with_ts_message`、`round_trip_real_database_copy_read_all_tables_write_and_reread`、`settings_round_trip_and_asset_preflight`、`default_desktop_state_matches_store_ts`、`desktop_round_trip_and_wallpaper_playlist_constraint`、`desktop_state_drops_legacy_idle_asset_ids`、`transaction_rolls_back_settings_when_state_write_fails`、`meta_keys_are_all_preserved_across_writes`、`draft_save_delete_and_publish_revision_numbers`、`publish_rejects_non_video_and_missing_asset`、`asset_usage_reports_lists_current_and_playing`、`retired_content_is_filtered_but_kept_in_include_retired`、`copy_target_is_isolated_from_primary`、`write_target_env_switch_parsing`、`snapshot_has_p2_shape`、`write_compat_fixture`（`#[ignore]` 证据用例） |
| `logic::store::contracts` | UUID 语义、ISO 时间戳、settings 默认值/缺默认字段严格性、播放列表去重/长度、`custom-` 正则、默认列表轮播换算、播放列表约束归属、`videoAssetIds` 顺序/旧版单素材、draft/event 结构化校验 |
| `logic::desktop` | 启动不恢复自动播放/互动演出、`prepare→running→restore` 持久化、settings 轮播、列表保存/选中/删除 + 约束、装扮归属/收藏/自定义增删 round-trip、`outfit.apply` 显式日常替换、autoplay 开/关、上一项/下一项、draft/publish 命令、`assets.usage`、命令 JSON 严格性、快照子集 |
| `logic::runtime` | 参考机真实数据逐字、缺文件/坏 JSON 降级、全就绪/部分未就绪文案、参考夹具 |
| `runtime_settings` | 真实数据 ↔ 参考夹具渲染一致（参考机条件）、在线+放手做改变像素、原有 palette/文案/图标/无头渲染守卫 |

运行方式：

```powershell
cd apps/desktop-egui
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
# 本机 DSH/沙箱：MSVC 子进程需要可写 TEMP（否则 bundled SQLite 报 D8050）
$tmp = Join-Path (Get-Location) 'target\test-tmp\cargo-temp'
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
$env:TMP=$tmp; $env:TEMP=$tmp
cargo test        # lib 194 通过 / 2 忽略 + bin 2 通过 + media 集成 9 忽略
cargo fmt --check # 0 diff
```

> 安全约束：测试**不启动子进程、不写 `.exe` 文件**；SQLite/素材夹具只写 `target/test-tmp/`，
> 兼容性夹具只写 `out/p2-compat/`（`out/` 已在 `.gitignore`）。

---

## 6. 兼容性证据（旧 Electron 读 Rust 写出的库）

### 6.1 真实库副本 round-trip（`cargo test` 用例）

`round_trip_real_database_copy_read_all_tables_write_and_reread`：

1. 把真实库 `TooDesktop/.data/app/too-desktop.sqlite`（schema 1、57,344 字节）复制到临时目录；
2. `Store::open`（只读复制件）：读全部 6 张表、`integrity_check == ok`；schema 门写 7 并生成
   `too-desktop.before-schema7.sqlite`（备份内 `schema` 仍为 `1`）；
3. 写：`settings.volume=42`、轮播 1 项/10 分钟/减少动态、壁纸列表名与素材项、收藏 `shirt-v1`、
   自定义装扮（trim 名）、选中/归属、`characterAssetIds`、草稿 + 发布；
4. 重开再读：设置/列表/选中/归属/草稿/发布全部一致；`meta` 键集合不变（`schema` 值升级为 7），
   其它键逐值保留；`PRAGMA integrity_check == ok`。

### 6.2 旧 Electron 侧只读校验（`node:sqlite` + 真实 TS zod 契约）

`Store` 的读取路径就是「SQL 查询 + `JSON.parse` + zod schema」；这里用同一套验证：

```powershell
cd apps/desktop-egui
$exe = 'target/debug/build/too-desktop-egui/8a1123fd98026aca/out/too_desktop_egui-8a1123fd98026aca.exe'
$env:TOO_P2_FIXTURE_DIR='out/p2-compat'
& $exe --ignored --test-threads=1 --nocapture write_compat_fixture
# 从真实库 COPY 一份 source.sqlite，Rust 写入 settings/列表/装扮/草稿/发布到 too-desktop.sqlite

node --experimental-transform-types tools/store-compat-check.mjs `
  out/p2-compat/too-desktop.sqlite `
  --source out/p2-compat/source.sqlite `
  --fixture out/p2-compat/fixture.json `
  --out out/p2-compat/evidence.json
```

实际输出（2026-11-28，Node 22.20，`--experimental-transform-types` 导入 `packages/contracts/index.ts`）：

```text
数据库: out/p2-compat/too-desktop.sqlite
表: assets, drafts, generation_jobs, generation_projects, meta, revisions
  ok   6 张表齐全且与 store.ts 的 DDL 同名
meta 键: desktop-playback:v1, schema, settings
  ok   meta.schema == 7（未升版本，旧版可打开）
  ok   meta.settings 存在
  ok   meta.desktop-playback:v1 存在
  ok   PRAGMA integrity_check == ok
  ok   源库 meta 键全部保留（缺：无）
  ok   源库其它 meta 值未被改写（变化：无）
settings(zod): volume=37 rotationMinutes=12 reduceMotion=true
  ok   settingsSchema 接受 Rust 写出的 settings
desktop(zod): activeMode=null playlists=1 outfits=1
  ok   desktopStateSchema 接受 Rust 写出的 desktop 状态
  ok   draftSchema 接受草稿 cccccccc-dddd-4eee-8fff-aaaaaaaaaaaa
  ok   draftSchema 接受发布版本 18bed3fd-dee9-43d4-a251-01fe0e755772（revision=1）
  ok   settings.volume == 37
  ok   壁纸列表名「我的壁纸（Rust 写入）」可见
  ok   壁纸列表包含 Rust 写入的素材 aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee
  ok   自定义装扮「Rust 自定义装扮」可见
  ok   装扮归属可见
  ok   收藏装扮一致
  ok   Rust 写入的草稿可见
  ok   发布版本号为 1
  ok   两个 Rust 写入的素材行可见
  ok   素材 id 一致

全部通过：旧 Electron 读取 Rust 写出的库一致
```

说明：`source.sqlite` 是真实库的只读复制；Rust 只写 `too-desktop.sqlite`。
`settings` / `desktop-playback:v1` 是本次受控写刻意改写的键，脚本对其它 meta 键做逐值比对。

### 6.3 真实库未被修改

```text
原文件 C:\Users\26959\文档\部署测试\TooDesktop\.data\app\too-desktop.sqlite
  SHA-256 ACF4CA54A3193AAA533AA0950138CD11F6B70C02013D768BD4D3DA22E7CD5E00
复制件 apps/desktop-egui/out/p2-compat/source.sqlite
  SHA-256 ACF4CA54A3193AAA533AA0950138CD11F6B70C02013D768BD4D3DA22E7CD5E00  （相同）
Rust 写出的夹具
  SHA-256 4B4FD83C77FC1B2C3F812DFF886391EBD38867BDF47F801C0D98D0483CBD1951（57,344 字节）
```

### 6.4 兼容性检查点汇总

| 检查点 | 结果 |
|---|---|
| 同名 6 表 + 同 DDL | ✅ |
| `meta.schema = 7`、旧版可读（无 8） | ✅ |
| meta 键全保留、非受控键值不变 | ✅（用例 + 脚本双重） |
| `settingsSchema` / `desktopStateSchema` / `draftSchema` 接受 Rust JSON | ✅ |
| 发布版本号从 1 起、不可变、最新在前 | ✅ |
| `PRAGMA integrity_check` | ✅ ok |
| 设置/播放列表/装扮归属/草稿/发布可见 | ✅ |
| 事务回滚（注入故障后 settings 与 state 都不落盘） | ✅ |
| schema 门拒绝 `0`/`8`/`99`/`abc`/空串/`7.0`（文案逐字） | ✅ |

---

## 7. 像素与构建验收

```powershell
cd apps/desktop-egui
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
cargo build --release            # 47.02 s 首建；媒体代理修复后重建 18.15 s
                                  # 最终 release exe 36,186,624 字节（SHA-256 3955DF37…F9AD）

.\target\release\too-desktop-egui.exe --skia-screen out\settings-runtime-p2.png --screen settings-runtime
# → 差异 3943 / 2500000（0.1577%），PASS（基线 0.52%）

.\target\release\pxdiff.exe out\settings-runtime-p2.png out\settings-runtime-offscreen.png --threshold 0
# → 0 / 2500000（0.0000%），最大通道差 0

.\target\release\too-desktop-egui.exe --screenshot out\settings-runtime-p2-window.png --screen settings-runtime
# → PrintWindow ok=1 client=2000x1250
# 与旧基线 out\settings-runtime.png / -shot.png / -offscreen.png 三个比较均 0 / 2500000

.\target\release\too-desktop-egui.exe --skia-card out\skia-card-p2.png
# → 差异 912（容差 0）；与基线一致（工具设计：有基线残差时 exit 1）
```

> 收口复核（媒体代理完成 `try_send` 修复重建 release 之后，用最终 exe 复跑）：
> `--skia-screen` → `out/settings-runtime-p2b.png` 仍 **3943 / 0.1577% PASS**，
> 与改动前离屏基线 **0 / 0.0000%**；`--skia-card` 仍 **912**。随后 `cargo test`（lib 194 / 2 忽略 + bin 2 +
> media 集成 9 忽略，0 失败）与 `cargo fmt --check`（exit 0）在最终工作树上复核通过；
> 10 屏数字用最终 exe 复跑与上表逐项相同。

10 屏离屏回归（`--skia-screen` 对比 `docs/pixel-ref/*`，容差 0，基线 0.52%）：

| 屏幕 | 差异像素 | 比例 | 结果 |
|---|---:|---:|---|
| chat | 5,529 | 0.2212% | PASS |
| wardrobe | 4,055 | 0.1622% | PASS |
| show-editor | 12,773 | 0.5109% | PASS |
| creation-canvas | 9,485 | 0.3794% | PASS |
| settings-models | 4,711 | 0.1884% | PASS |
| settings-runtime | 3,943 | 0.1577% | PASS |
| wizard | 2,603 | 0.1041% | PASS |
| floating-ball | 2,095 | 0.0838% | PASS |
| rps | 4,508 | 0.1803% | PASS |
| music-mode | 4,270 | 0.1708% | PASS |

本轮只改 `runtime_settings.rs` 的**数据来源/分支选择**（绘制调用序列在参考机数据下不变），
其余 9 屏绘制代码未动；运行方式屏与改动前基线逐字节相同。

> 参考机数值与 P1 提交说明里的百分比略有差异（如运行方式 0.121% → 0.1577%），
> 原因是仓库当前 `docs/pixel-ref/*` 与 `out/*` 基线的组合；**改动前基线自身**对当前参考图
> 也是 3,943（0.1577%），所以不是本轮引入的退化（见 `out/settings-runtime-old-vs-ref.png`）。

---

## 8. 遗留项（P2b/P4/P5）

1. **完整契约校验（P5）**：`draftSchema`/`eventSpecSchema` 的动作几何
   （`icons-fall`/`force-field`/`window-*`/`mouse-sequence` 子 schema）、`windowTimelineIssues`、
   `mouseSequenceIssues`、窗口/力场越界 refine。P2 的 `event.publish` 只做结构化子集校验，
   不会接受缺字段/未知顶层字段，但不能替代 P5 的完整校验。
2. **角色目录（P4/P6）**：`desktopState` 默认状态里的内置演出素材、`outfitForItem` 的默认归属、
   内置装扮 id 存在性校验。P2 的 `outfit.apply` 只认显式 `outfitAssignments`；
   内置装扮（如 `shirt-v1`）没有显式日常时按 `empty_outfit` 拒绝（列表不被破坏）。
3. **显示器服务（P4）**：`wallpaperDisplayId`/分屏自动补主屏/断开校验；
   P2 只保存渲染进程给出的值，不枚举真实屏幕。
4. **媒体宿主（P4）**：`desktop.play/stop` 只提交状态，不调用 Lively/EventCoordinator，
   因此没有真实桌面切换、没有 34 s 恢复守护；`DesktopPlayback` 的 `busy`/并发语义也简化了。
5. **双写保护（P4）**：默认已写主库；迁移期用 `TOO_STORE_WRITE=copy`。P4 需要独占锁 + 迁移标记
   （计划 §3.6 第 4 条），避免 Electron 与 Rust 同时写同一库。
6. **容错差异（R2）**：可空字段缺失时 Rust 按 null 容忍（zod 对部分字段会拒绝）；
   结构校验失败返回 `invalid_request` + 简明中文，而不是 zod 的英文 `ZodError` 串；
   `outfitAssignments` 不做「同一内容只能一条」的写入前拒绝（zod 也没有该 refine，命令层仍保持唯一）；
   SQLite 连接设置 5 s `busy_timeout`（TS 默认 0，锁冲突时立即失败）——只为避免迁移期瞬时锁报错，
   不改变数据格式。
7. **构建环境（本机）**：DSH 沙箱下测试/构建进程不能写 `%TEMP%`，需把 `TMP`/`TEMP` 指到
   `target/test-tmp/cargo-temp`，否则 `libsqlite3-sys` 的 `cl.exe` 报 D8050。
   CI（干净 runner）不需要；`cargo test` 默认不 spawn/不写 `.exe` 的约束已满足。

---

## 9. 文件清单（本轮）

| 文件 | 说明 |
|---|---|
| `apps/desktop-egui/src/logic/store.rs` | 新增：rusqlite Store（schema 门/事务/meta/settings/桌面状态/素材/草稿/发布/快照/写副本）+ 17 个测试 |
| `apps/desktop-egui/src/logic/store/contracts.rs` | 新增：契约类型 + zod 同义校验 + UUID/时间 + 结构化事件校验 + 10 个测试 |
| `apps/desktop-egui/src/logic/desktop.rs` | 新增：`DesktopPlayback` 状态机 + `Application` 命令子集 + `Reply` + 12 个测试 |
| `apps/desktop-egui/src/logic/runtime.rs` | 新增：「设置 → 运行方式」只读真实数据 + 4 个测试 |
| `apps/desktop-egui/src/runtime_settings.rs` | 改：`draw`/`draw_with` 数据接线（选中卡/权限/模型摘要），新增 2 个测试 |
| `apps/desktop-egui/src/logic/mod.rs` | 改：注册 `desktop`/`runtime`/`store` |
| `apps/desktop-egui/src/logic/core.rs` | 改：临时目录用例改纯路径检查（沙箱 `%TEMP%` 不可写）；删无用 helper |
| `apps/desktop-egui/Cargo.toml` | 改：`rusqlite(bundled)` + `uuid(v4)` |
| `apps/desktop-egui/tools/store-compat-check.mjs` | 新增：旧 Electron 侧（`node:sqlite` + 真实 zod 契约）只读校验器 |
| `apps/desktop-egui/out/settings-runtime-p2*.png`、`skia-card-p2*.png`、`p2-compat/*` | 验收产物（`out/` gitignored） |
| `docs/p2-store-report.md` | 本报告 |
| `docs/rust-port-plan.md` | 更新 §P2 完成状态 + 遗留项 |

`cargo fmt --check` 最终状态：0 diff（格式化了本轮所有新/改文件；媒体代理格式化其 `player.rs`/`main.rs` 两处后复核）。
