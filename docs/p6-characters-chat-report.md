# P6 角色、记忆与聊天域迁移报告

> 日期：2026-11-28（logic-p6，DSH 子代理）
> 工作目录：`C:\Users\26959\文档\部署测试\TooDesktop-Rust`
> 范围：`apps/desktop-egui/src/logic/{characters,characters/package,memory,chat}.rs`、
> `logic/{desktop,mod}.rs` 的最小接线、`tests/p6_{characters,memory,chat}.rs`、
> `tests/fixtures/p6/**`、`tools/p6-fixtures.mjs`（手动 fixture 工具）、`docs/`。
> **未改** `packages/**`、工作流、`native/**`、too-core、屏幕绘制/Skia 代码、SQLite DDL/schema、
> Pi 会话正文；未做 Git 操作。
>
> **边界（按 P6 计划）**：对话回合仍由 Node 侧车（Pi + 语音）执行；Rust 只做数据/状态/持久化，
> 不做 LLM 推理、AI 写人设、本地生图或视频工程提交。`character.draft/appearance/image/generation`
> 命令在 Rust 侧返回明确的 `unavailable`（文案见 §4 第 5 条），其余 `character.*` 已接通。

---

## 1. 结论

| 项 | 结果 |
|---|---|
| 角色库 | `CharacterLibrary`：`characters.v2.json` 的严格 schema/默认值/上限与 `contracts/characters.ts` 一致；CRUD、激活、每角色设置、聊天形象、默认装扮、生成候选、素材占用检查、v1→v2 迁移 + `backup-r027` 一次性备份 + 坏文件改名；序列化顺序与 TS 相同 |
| `.toochar` | `characters/package.rs`：ZIP（`character.json` + `media/*`，v1/v2 清单、严格字段/上限、deflate/stored 与 yazl 同规则、4 GiB/条目、500 条目、2 MB 清单、50 套装扮、400 媒体）；导出清零 `disclaimerAccepted`、丢缺失引用；导入重分配角色/素材 id、同名加「（导入）」、恢复设置与装扮；流式写盘不把大视频读进内存 |
| 头像/立绘 | `avatarAssetId`/`portraitAssetId`/`turnaroundAssetId`/`source.imageAssetId` 全部关联 `assets` 表；保存时按种类校验（图片/视频/WAV 参考录音 3–30 s）；`assets.delete` 接角色占用检查（`角色“X”正在使用这个素材…`，与 `application.ts:204` 同文案） |
| 记忆 | `MemoryStore`：`memory/<character>.json` schema/300 条容量裁剪/`notes` 一周与 20 条保留/`pending` 计数/日记标记/开关/来源过滤/向量缓存（`<character>.vec.json`）与 TS 一致；v1 迁移与坏文件改名；promise 过期转 event |
| 记忆纯逻辑 | 提示词（extraction/diary/tidy/memory/due）、`parseOps/parseDiary/parseTidy`、`fromUser/forUser/kindOf/isSensitive`、`reviewSet/relatedEvents/dueSoon/searchPast/recallMark` 逐字/逐值对齐 TS（黄金 fixture 见 §5） |
| 聊天 | `chat.rs`：每角色 `session.json` / `session-<charId>.json` 指针（TS 紧凑 JSON，`{}` 清空）；只读 Pi 正文 `agent/sessions/<id>/*.jsonl`（时间顺序、剥掉时间戳/表情标记、坏行跳过）；本机显示层消息 `chat/<character>.jsonl`（追加 + 最近 500 条）；合并去重、分页、最近会话、清空/删除 |
| 命令 | `character.*`（snapshot/save/remove/activate/export/import/prefs/outfit.look/voice.save/image.use/ensureDefaults + 4 个明确 `unavailable`）、`chat.session.*`（list/get/messages/append/attach/clear/forget）、`memory.*`（list/overview/add/edit/remove/restore/pin/undo/clear/forget/options/relationship/apply/diary/tidy/counted/search/vectors/vectors.save/used）进入 `Application` 分派；参数 struct 全部 `camelCase` + `deny_unknown_fields` |
| 测试 | 默认 `cargo test` 全绿（见 §6）：P6 新增 **28 个 lib 单测 + 10 个集成用例**（不含既有用例）；不 spawn、不联网 |
| 互读 | TS 真实模块生成的 fixture 与 Rust 互读（§5）：zod 校验 16 例、真实库副本、TS 写出的 `characters.v2.json` 与记忆文件逐字节回写、TS 导出的 `.toochar` 直接导入、Pi 正文/时间戳剥离规则逐条一致 |
| 像素 | 未改绘制/Skia/屏幕代码；`--skia-card` 与 10 屏基线与既有数字逐项相同（§6.3） |

---

## 2. 实现

### 2.1 `src/logic/characters.rs` — 角色库与契约

| 能力 | 实现要点 |
|---|---|
| 契约类型 | `Character`/`CharacterCard`/`CharacterSource`/`CharacterClips`/`CharacterExpression`/`CharacterVoice`/`CharacterSourceItem`/`CharacterDraft`/`CharacterChatLook`/`CharacterCandidates`/`ClipJob`；`CharacterFile`（v2）与 `CharacterFileV1`；`CharacterPrefs`（`tulingCharacterPrefsSchema` 的 partial/strict 形态） |
| 严格校验 | 未知字段拒绝；id `tuling|char-<36 位 hex>`；名字 trim 1–20；设定 ≤4000、开场白 ≤300、示例 ≤4（trim 1–200/1–400）；idle ≤12、actions ≤24（标签 trim 1–12）；表情 ≤6 且每种唯一；voice preset `[A-Za-z0-9._-]{1,64}`；出处 ≤20；唤醒词 1–8 个、每个 2–8 汉字；动作 ≤24；候选每种 ≤4；装扮形象 ≤12；`clipJobs` ≤50 |
| 迁移/备份 | 读 v2 → 失败改名 `<file>.unreadable-<ms>`；首次建 v2 前把 v1 + 额外文件 + 状态 JSON 复制进 `backup-r027.partial`，写 README 后 rename；v1 不可读时另留一份副本；`active` 指向不存在角色时回退 `tuling` |
| CRUD | `save`（使用声明/内置拒绝/100 上限/素材种类/WAV 3–30 s/默认装扮标记）、`remove`（装扮、设置、默认装扮、候选、形象；候选未被引用才删素材）、`activate`、`update_prefs`（当前角色拒绝）、`voice_save`（WAV 头解析、5–30.5 s、文件名净化）、`image_use`（三视图/立绘/头像/服装；cover 同步默认装扮图）、`outfit_look`、`add_outfit_idle`、`ensure_default_outfits` |
| 素材 | `LibraryAssets`：`get/path/import_file/import_wav/remove/expect/expect_voice`；音频素材（P3 不导入）用 WAV 头算时长 + 1×1 PNG 缩略图落 `assets` 表，不 spawn |
| 装扮端口 | `OutfitPort`（list/add/remove_all/set_art/selected）；生产实现 `DesktopOutfits` 走 `DesktopPlayback::{read_state,with_state}`，与播放状态机共享同一份缓存（新增两个通用方法）；测试用 `MemoryOutfits` |
| 内置角色 | 图零零摘要（builtin、全 ready、装扮=14 套可见 + 她自己的自定义装扮、视频数由调用方给）；`BUILTIN_OUTFIT_IDS` = `character-catalog.ts:70` 的 14 套可见装扮；聊天形象可设在内置装扮上 |
| 摘要/状态 | `CharactersState`：list（图零零在首）、characters、defaultOutfits、outfitLooks、prefs、candidates；摘要里的 portrait/avatar 用 `too-asset://` URL，ready 四标记与 TS 相同 |

### 2.2 `src/logic/characters/package.rs` — `.toochar`

- 清单 `CharacterPackage`（format/version/exportedAt/character/outfits/prefs/media）严格校验；
  媒体路径 `media/<uuid><ext>`、名字 ≤255。
- 导出：收集角色 + 装扮 + `chatIdle` 引用的素材 → 只打包真实存在的文件 →
  `character.json`（deflate）+ 媒体（mp4/webm/mov/png/jpg/jpeg/webp/mp3/m4a/aac/ogg/flac 用
  stored，其余如 `.wav` 用 deflate，与 yazl `compress` 规则相同）→ `.partial` 后 rename。
- 导入：条目 ≤500、`character.json` ≤2 MB、媒体条目 ≤4 GiB；媒体流式写临时目录 →
  P3 素材层导入图片/视频、WAV 头导入音频 → 重映射 id、去重名字、恢复 v2 设置
  （`wakeCustom=false` 时按 TS 丢掉唤醒词）、装扮与聊天形象、默认装扮；失败删除本次导入的素材。
- 对话框端口 `CharacterDialogPort`（默认 `NoCharacterDialog` 返回取消）；窗口层可注入。

### 2.3 `src/logic/memory.rs` — 长期记忆

- 文件 schema/默认值/迁移：`MemoryFile`（version 2 / items ≤600 / pending / greetings /
  enabled / receipts / introduced / notes ≤40 / diaryUpTo / relationship ≤400 / tidiedOn ≤10），
  `MemoryFileV1`（≤400）读取后写 `.json.v1` 备份；坏文件改名；promise 过了日子变 event。
- 容量与清理：`MEMORY_LIMIT=300`，pinned > importance > 最近使用/更新排序裁剪；
  `notes` 7 天 / 20 条；`pending` 在 `apply`（非 manual）时清零；`configure(enabled)` 清零。
- 回顾/整理：`apply`（pinned 不可改删、key 或同文本合并、敏感拒收、`due` 只留今天及以后、
  note 记录 before/after）、`tidy`（删除必须有同种类 `by` 接管）、`add_diary`、`counted`、
  `undo`、`used`、`edit/pin/remove/restore/clear/forget`、`greetings`。
- 提示词：extraction/diary/tidy/memory/due/recallMark 逐字复制；模型输出解析容忍
  `<think>`/代码块/噪声，坏条目只丢自身。
- 召回：UTF-16 双字 gram（去掉 Unicode P/S 与空白）、`common` 词表、relevance×recency×importance
  评分、时间线索窗口、语义余弦阈值 `SIMILAR=0.4` 只带最近一条；`reviewSet`、`searchPast`。
- 向量：`vectors/save_vectors` 按模型文件名匹配，结构与 TS `<character>.vec.json` 相同；
  `memory.search` 提供 kind/via/pinned/文本过滤（embedding 检索由 Node 算分后经
  `relatedEvents`/`memory.vectors` 注入）。
- 页面视图：`memory_view`（「用户」→「你」）、`note_view`（最多 4 行 + more）、`notes_view`。

### 2.4 `src/logic/chat.rs` — 会话与消息

- 指针：`session_path/read_session_id/write_session_id/clear_session/forget_character`；
  TS 紧凑 JSON（`{"id":"…"}` / `{}`），会话 id 校验 `^[a-f0-9-]{36}$`，角色 id 校验防路径穿越。
- Pi 正文：`read_transcript` 读 `agent/sessions/<id>/*.jsonl`（文件名排序），
  只取 `type=message`、`role∈{user,assistant}`、content 为字符串或 text part 数组；
  用户消息剥 `[现在 …]`/`[相关经历：…]`/`[上一段对话：…]`，助手消息剥 `【开心】` 等表情标记；
  时间取 `message.timestamp`，缺失用条目 ISO 时间；坏行跳过；按时间升序。**只读不写**。
- 显示层消息：`chat/<character>.jsonl` 追加（TS 的 `local` 消息在内存里；Rust 需要跨重启显示），
  超过 500 条重写只留最近；合并时 `(role,text,at)` 去重，Pi 优先。
- 分页/最近会话：`ChatPage{messages,total,offset,limit,hasMore}`（limit 1–200）、
  `recent()`、`session_state()`、`recent_sessions()`（扫描指针 → 读正文/显示层 →
  标题 `和{name}聊天`、最后一条文本/时间/条数，倒序）。
- 工具函数：`without_time_stamp/without_expression_tags/without_partial_tag/sentence_expression`。

### 2.5 命令接线（`logic/desktop.rs`）

- `Application` 新增字段 `characters`、`memory`、`chat_root`（`<data>/tuling`）与
  `character_dialog`；所有构造器统一初始化（`Store` 根下 `characters/`、`tuling/memory/`）。
- `character.*`：snapshot / save / remove / activate / export / import / prefs / outfit.look /
  voice.save / image.use / ensureDefaults 全接；remove 同时清理会话指针、显示层消息与记忆文件。
  draft/appearance/image/generation 返回 `unavailable`（Node 侧车/P7）。
- `chat.session.*`：list/get/messages/append/attach/clear/forget；`characterId` 缺省 = 当前角色。
- `memory.*`：20 个数据/状态/检索命令；`character` 缺省 = 当前角色。
- `assets.delete`：删除前查 `characters.used_by`（角色字段 + 装扮聊天形象），命中返回
  `asset_in_use`，补齐 P3 报告遗留的「角色占用检查」。
- 回复：成功 `data` 为契约 JSON；错误沿用 `StoreError → Reply{ok:false,code,error}`；
  TS 的 `AppError` 码/文案（`invalid_request`/`limit`/`invalid_media`/`asset_missing`/
  `outfit_missing`/`invalid_package`/`unavailable`）逐条保留。

---

## 3. 数据兼容（不改 schema）

| 数据 | 读 | 写 | 兼容证据 |
|---|---|---|---|
| `characters/characters.v2.json` | 严格 schema + 迁移 + 备份 | 2 空格缩进、字段顺序/可选省略与 TS 相同，原子写 | 真实库副本、TS 写出的 v2 均**逐字节回写**（§5.2） |
| `characters/characters.json`（v1） | 只读迁移，`.v1`/`.unreadable` 副本 | 只删不改（首次建 v2 时复制进 `backup-r027/`） | 迁移用例 §5.1 |
| `memory/<character>.json` | v1/v2 + 坏文件改名 + promise 结算 | 2 空格缩进、`diaryUpTo` 整数写法、原子写 | TS 真实写出的记忆文件逐字节回写（§5.3） |
| `<character>.vec.json` | 模型名匹配 | `{model,items}` 紧凑 JSON | 结构同 TS，命令往返用例 |
| `tuling/session*.json` | 紧凑 `{"id"}` / `{}` | 同 TS | fixture 指针读取（§5.4） |
| `agent/sessions/<id>/*.jsonl`（Pi） | 只读 | **不写** | Pi 正文解析 fixture（§5.4） |
| `chat/<character>.jsonl` | Rust 显示层补充 | 追加/裁剪 | 与 Pi 合并去重用例 |

---

## 4. 与 TS 的已知差异（文档化）

1. **字符串长度**按 Unicode 标量计（中文/ASCII 与 JS 一致；astral 字符会差 1）；`gram`
   双字按 UTF-16 码元切分，与 JS `slice` 一致。
2. **`Date.parse`** 只接受本系统写出的 `YYYY-MM-DDTHH:MM:SS(.sss)Z`；带时区偏移的旧值不识别。
3. **本地日历日**：Windows 用 `GetLocalTime`；`day_of_millis` 用当前时区偏移，跨 DST 的历史
   时间戳可能差一天（只影响「日记是哪天」这类展示判断）。
4. **音频素材**：P3 素材层不导入音频；P6 只支持 WAV（解析 RIFF 头算时长），mp3/flac/m4a 等
   参考录音按 `invalid_media` 拒绝（TS 用隐藏 renderer 探测）。视频素材导入仍走 ffprobe
   （默认测试不覆盖，属 media 层既有边界）。
5. **`character.draft/appearance/image/generation`** 不执行：返回
   `unavailable`「这个功能由 Node 侧车（Pi/本地模型）执行，Rust 侧只保存数据；P7 接线后
   可用的按钮会出现在页面上」。
6. **内置角色视频数**：Rust 没有图零零内置片段目录（`resources/tuling-chat`），
   `BuiltinInfo::visible()` 的视频数为 0；摘要/装扮数可由调用方填。
7. **完整角色目录**：只内嵌 14 套可见装扮 id（聊天形象归属判断够用）；衣橱页/内置演出目录
   仍由 P4/P7 接。
8. **聊天显示层消息**：TS 的 `local` 消息只在内存；Rust 落盘为 `chat/<character>.jsonl`，
   合并时按 `(role,text,at)` 去重、Pi 优先——不是第二份聊天历史。
9. **最近会话标题**用角色名重建（`和{name}聊天`），没有读 Pi 的 `assistant.sqlite`
   （Pi 库只由 Pi 写，`architecture.md:118`）。

---

## 5. 互读证据（TS fixture → Rust）

fixture 由 `tools/p6-fixtures.mjs` **直接 import 真 TS 模块**生成（`--experimental-transform-types`
+ 只读 JSON loader），测试只读文件、不 spawn：

| 证据 | fixture | Rust 断言 |
|---|---|---|
| zod 校验 oracle | `characters/validation.json`（16 例：接受/拒绝 + 归一化输出） | `characterSchema` 与 `Character::from_value` 的接受/拒绝一致，接受例的序列化**逐字段相同** |
| 真实库只读副本 | `characters/legacy-characters.v2.json`（`.data/app/characters/characters.v2.json` 复制） | `load` → `write` **逐字节**等于原文件 |
| TS 写出的 v2 | `characters/ts-library/characters.v2.json`（`CharacterLibrary.save/prefs/voice.save`） | 读取角色/设置/状态；`write` **逐字节**等于原文件 |
| TS 导出的角色包 | `characters/ts-exported.toochar`（`CharacterLibrary.export`，含 3 图片 + 1 WAV） | 导入后角色名/人设/开场白/状态/出处/设置（5 键）/装扮/语音时长（6000 ms）正确，素材落 `assets` 表 |
| 记忆提示词/解析/召回 | `memory-golden.json`（prompts/parseOps/parseDiary/parseTidy/text/reviewSet/relatedEvents/searchPast/due/recallMark） | 全部逐字/逐值相等（含 UTF-16 gram 评分与语义阈值分支） |
| TS 写出的记忆文件 | `memory/ts-memory-file.json`（`CharacterMemory.merge/addDiary`） | 读取后 `write` **逐字节**等于原文件 |
| Pi 正文/指针/显示层 | `chat/root/**`（`character-prompt.timeStamp/withoutTimeStamp/withoutExpressionTags` 生成）+ `chat/expected.json` | 指针/正文/剥离规则/合并顺序/分页/最近会话与 TS 期望一致 |
| Rust → TS | Rust 导出的 `.toochar`、v2 JSON、记忆文件 | 字段/字段顺序/可选省略与 TS schema 相同（zod 校验例已证明同一序列化形态）；TS 侧再导入留给 P7 侧车联调，本任务未在 Node 端重跑 |

---

## 6. 测试与验收

### 6.1 默认 `cargo test`（不 spawn、不开窗）

- 全树：lib **442 tests = 437 passed / 5 ignored / 0 failed**；bin 2 passed；
  集成 `p5a_archive` 8、`p5a_golden` 1、`p5b_generation` 3、`p6_characters` 3、
  `p6_chat` 3、`p6_memory` 4；媒体/素材 13 ignored；doc-tests 0。无 warning。
- P6 新增 **38 个用例**：
  - lib 单测 28：`logic::memory` 16、`logic::chat` 6、`logic::characters` 6；
  - 集成 10：角色 3（CRUD/素材/声音/删除清理、导出导入 + TS 包、zod/真实库/TS 文件/默认装扮）、
    记忆 4（提示词逐字、解析/召回黄金、TS 记忆文件互读、命令往返）、聊天 3（指针/正文/工具、
    合并/分页/最近会话、命令落盘/清空/forget）。
- `cargo fmt --check`：0 diff。
- 复现命令见 §8；测试期间 `TEMP`/`TMP` 指向 `apps/desktop-egui/target/test-tmp`（本机策略），
  所有 cargo 命令串行执行。

### 6.2 关键用例

- 角色：`save` 使用声明/内置/上限/种类校验；更新保留 id/createdAt；激活与每角色设置；
  装扮 → 聊天形象；头像替换；6 s WAV（1 s 拒绝、未同意拒绝）；删除角色清会话/记忆/装扮；
  `assets.delete` 被角色占用拒绝（文案逐字）；`.toochar` 往返文件数/媒体/设置/装扮；
  TS 包导入 + 同名「（导入）」+ 坏包 `invalid_package`。
- 记忆：提示词逐字、`parseOps` 容忍噪声/16 条上限/坏条目、`kindOf/fromUser` 边界（迷/自/们/好）、
  promise 过期、容量裁剪（pinned/importance/最近）、notes 7 天/20 条、pinned 不可改删、
  key 合并 + undo、日记敏感/关闭、v1 迁移、TS 文件逐字节回写、命令全链路。
- 聊天：指针 TS 格式、坏行/隐藏标记/表情标记、分页边界（offset 越界、limit 夹取）、
  合并去重、最近会话排序/标题/最后一条、append 500 条裁剪、命令 attach/clear/forget 与非法输入。

### 6.3 像素基线（未改绘制）

release（最终树）实测：

| 检查 | 结果 |
|---|---|
| `--skia-card` | 差异 **912** / 174,666（容差 0，与 P3/P4a/P4b/P5a 基线逐项相同；工具按设计 exit 1） |
| `--skia-screen chat` | 5,529 / 2,500,000 = 0.2212% PASS |
| `--skia-screen wardrobe` | 4,055 / 2,500,000 = 0.1622% PASS |
| `--skia-screen show-editor` | 12,773 / 2,500,000 = 0.5109% PASS |
| `--skia-screen creation-canvas` | 9,485 / 2,500,000 = 0.3794% PASS |
| `--skia-screen settings-models` | 4,711 / 2,500,000 = 0.1884% PASS |
| `--skia-screen settings-runtime` | 3,943 / 2,500,000 = 0.1577% PASS |
| `--skia-screen wizard` | 2,603 / 2,500,000 = 0.1041% PASS |
| `--skia-screen floating-ball` | 2,095 / 2,500,000 = 0.0838% PASS |
| `--skia-screen rps` | 4,508 / 2,500,000 = 0.1803% PASS |
| `--skia-screen music-mode` | 4,270 / 2,500,000 = 0.1708% PASS |

---

## 7. 复现

```powershell
cd apps\desktop-egui
$env:SKIA_BINARIES_URL = 'file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
$tmp = Join-Path (Get-Location) 'target\test-tmp'; New-Item -ItemType Directory -Force $tmp | Out-Null
$env:TMP = $tmp; $env:TEMP = $tmp

# 1) 用真实 TS 生成 fixture（手动；测试本身不运行它）
node --experimental-transform-types --experimental-loader ./tools/p6-json-loader.mjs `
  ./tools/p6-fixtures.mjs

# 2) 格式 + 默认测试（不 spawn）
cargo fmt --check
cargo test

# 3) 像素基线
cargo build --release
.\target\release\too-desktop-egui.exe --skia-card out\p6-verify\skia-card.png
foreach ($screen in 'chat','wardrobe','show-editor','creation-canvas','settings-models','settings-runtime','wizard','floating-ball','rps','music-mode') {
  .\target\release\too-desktop-egui.exe --skia-screen "out\p6-verify\$screen.png" --screen $screen
}
```

> `target/test-tmp` 里 `generation::runtime` 的稀疏大文件会占满磁盘（本次清理后恢复）；复跑前
> 如遇 `StorageFull`，清空该目录即可（测试临时目录，不是用户数据）。

---

## 8. 遗留与后续（按优先级）

1. **Node 侧车命令**：`character.draft/appearance/image/generation` 需要 Pi/本地模型/生图/生成队列；
   P7 侧车协议接通后再替换当前 `unavailable`。
2. **TulingSettings / DPAPI**：`tuling/settings.json` 迁移（`reminders`/`devKeywords` 清理、
   `setupDone` 默认）与 `voice-keys.json` DPAPI 往返不在 P6 交付清单；需在设置页/侧车阶段补。
3. **人设/提示词装配**：`character-prompt.ts`（card/user/expression 提示词、时间戳与表情标记
   的生成侧）与 `tuling-persona.ts` 仍在 Node；Rust 只做了聊天正文的**剥离**（读取侧）。
4. **完整角色目录/衣橱**：`character-catalog.ts` 的 44 套装扮、内置演出/日常映射未移植；
   当前只内嵌 14 套可见装扮 id 用于聊天形象归属。
5. **TulingChat 回合编排/悬浮球**：会话创建/重命名/清空历史对 Pi 的调用、语音、悬浮球
   `companion` 人设与展示消息仍留 Node（P6 退出条件允许）。
6. **Pi 元数据会话列表**：最近会话按指针 + 正文重建；若需要 Pi 侧标题/归档状态，应通过侧车
   协议查询 `assistant.sqlite`（Rust 不写该库）。
7. **音频探测**：非 WAV 参考录音/音频素材需要媒体层补探测（与 P5a 报告遗留项相同）。
8. **UI/快照接线**：`CharactersState`/`TulingState` 尚未加入全局 `Snapshot`，角色页/衣橱/
   聊天页的按钮与 `character.ensureDefaults` 启动钩子属屏幕层（本任务约束不改屏幕绘制）。
