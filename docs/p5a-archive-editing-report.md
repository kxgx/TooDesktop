# P5a：作品包（`.too-event` ZIP）与时间线编辑纯逻辑

> 状态（logic-p5a，2026-11-28）：**P5a 完成**。作品包 v1/v2 的打包/解包/清单/版本/
> 路径安全/大小上限/素材引用校验/与 TS 双向互读，以及 `packages/events/*-editing.ts`
> 的时间线、动作、鼠标、区域、窗口编排、坐标变换与视频片段编辑纯逻辑，全部移植到
> `apps/desktop-egui/src/logic/{archive,editing*}.rs`；`event.package.import/export/cancel`
> 接入 `Application`；`cargo fmt --check` 与 `cargo test` 全绿；像素基线与既有报告一致
> （见 §7）。逐函数行为用 **真实 TS 实现生成的 286 条黄金用例** 对齐（§5.3）。
>
> 本文件是 P5a 报告；P5 的 `animation`/`rigid-scene` 物理与 AI 创作分别由 P5b/P5c 记录。

## 1. 交付物

| 文件 | 内容 | 规模 |
|---|---|---|
| `apps/desktop-egui/src/logic/archive.rs` | 作品包 ZIP 读写、清单 v1/v2、版本、路径安全、大小/条目/媒体上限、SHA-256、临时目录、原子事务、ID 重建、探测端口 | 2,113 行 |
| `apps/desktop-egui/src/logic/editing.rs` | 模块入口：`EditError`、JSON/number 助手（JS 语义） | 187 行 |
| `apps/desktop-egui/src/logic/editing/layout.rs` | 桌面布局/显示器/图标快照（`desktopLayoutSchema` 子集） | 234 行 |
| `apps/desktop-egui/src/logic/editing/coordinates.rs` | `regionBounds`/`desktopRegion`/`resolveRegionAction`/`repairBuiltinCoordinates` | 279 行 |
| `apps/desktop-egui/src/logic/editing/region.rs` | `viewRegion`/`initialRegion`/`transformRegion` + 9 个手柄 | 370 行 |
| `apps/desktop-egui/src/logic/editing/mouse.rs` | 6 个鼠标工具模板、动作命名、锚点/插点/调速、`dragStarts`、鼠标时序校验 | 603 行 |
| `apps/desktop-egui/src/logic/editing/action.rs` | 动作默认值/运动预设、稳定排序、图标选中、时间线行、示例编排、`fitNewAction`、`sequenceIssues`、窗口预览、编辑器纯事务（增删改/复制/运动预设） | 1,624 行 |
| `apps/desktop-egui/src/logic/editing/timeline.rs` | 轨道分组/区间分配（`placeAction`/`normalizeTimeline`）、`overlaps`、`snapTime` | 443 行 |
| `apps/desktop-egui/src/logic/editing/validate.rs` | `draftSchema` / `eventSpecSchema` / 动作子结构 / zod 默认值注入 | 863 行 |
| `apps/desktop-egui/src/logic/editing/video.rs` | `video.ts` + `video-editing.ts` 全部编辑操作与 `commitVideoEdit` 原子校验 | 1,153 行 |
| `apps/desktop-egui/src/logic/desktop.rs` | `PackagePort` 端口、`NoDialogPackagePort`、`event.package.*` 命令接线（+2 用例） | +约 300 行 |
| `apps/desktop-egui/tools/p5a-event-package.mjs`（+`p5a-json-loader.mjs`） | Node 侧互操作工具：用真实 TS 导出 fixture / 生成黄金用例 / 校验 Rust 作品包 | 1,169 + 22 行 |
| `apps/desktop-egui/tests/p5a_archive.rs` | 双向互读、往返、恶意路径/超限/损坏包（8 用例，默认不 spawn） | 863 行 |
| `apps/desktop-egui/tests/p5a_golden.rs` | 跨语言黄金测试（56 组 / 286 条输入，默认不 spawn） | 663 行 |
| `apps/desktop-egui/tests/fixtures/p5a/` | `draft-v1.toodesktop.zip`、`published-v2.toodesktop.zip`、`fixtures.json`、`editing-golden.json` | 4 个文件 |
| `apps/desktop-egui/Cargo.toml` | `zip 2.6`（deflate + flate2，不启用未用算法）、`sha2 0.10`、`serde_json` 的 `float_roundtrip` | — |

约束遵守：只改 `apps/desktop-egui/` 与 `docs/`；`logic/native.rs`、`playback.rs`、`overlay.rs`
未改；未改屏幕绘制、TS、工作流、too-core；未做 git 操作。

## 2. 作品包（`archive.ts` → `logic/archive.rs`）

### 2.1 格式与版本

| 项 | 实现 | 与 TS |
|---|---|---|
| 清单 | `format=toodesktop-event`、`version`、`appVersion`、`exportedAt`、`source`、`spec`、`media` | 同字段/strict 未知键拒绝 |
| v1 | `version=1`、`media` 为单对象或 `null`，文件 `media.<ext>`、`preview.png`，`media.id` 必须等于 `spec.assetId` | 导出：`spec.videoClips` 缺失 → v1；导入接受旧包 |
| v2 | `version=2`、`media[]` ≤32、`media-<uuid>.<ext>` / `preview-<uuid>.png`、素材引用精确匹配、合计 ≤8 GiB | 同 TS `eventPackageV2Schema` |
| appVersion | `env!("CARGO_PKG_VERSION")`（0.1.0，来源标记；不参与校验） | TS 用 `app.getVersion()` |
| 导出时间 | `now_iso()`（`toISOString()` 等价） | 同 |
| 压缩 | 媒体/预览 `Stored`（不重复压缩）、清单 `Deflated`；>4 GiB 用 ZIP64 | 与 yazl 行为一致 |

### 2.2 结构与安全限制（逐条对齐 `openArchive`）

| 检查 | 行为 |
|---|---|
| 包文件 | 必须是文件、≤ `8 GiB + 33×16 MiB`；否则 `作品包为空、不是文件或超过 8 GB 素材限制` |
| 条目数 | 1–65，否则 `这不是 TooDesktop 作品包，或包含未支持的额外文件` |
| 重名 | 从**中央目录原始字节**检测（`zip` crate 的 `IndexMap` 会折叠重名，不能靠它）；`作品包包含重复、加密或非普通文件` |
| 加密/压缩方式 | flags bit0=0；方法仅 stored(0)/deflate(8) |
| 目录/符号链接 | MS-DOS 目录位 `0x10`、Unix mode 类型位（0 或普通文件 `0o100000`）、名字以 `/` 结尾都拒绝 |
| 路径 | 白名单正则等价：`manifest.json`、`preview(-<36位hex/dash>)?\.png`、`media(-<36位hex/dash>)?\.(png|jpg|jpeg|webp|mp4|webm|mov|wav|mp3|flac|m4a|aac|ogg)`；另拒绝 `..`/`.`/空段、反斜杠、盘符冒号、绝对路径、NUL |
| 解压大小 | 声明值：`media*` ≤8 GiB、其它 ≤16 MiB；实际读取再用计量器二次限流 |
| 素材引用 | 清单 `media` 与 `videoAssetIds(spec)` 一一对应；文件集合必须精确等于 `manifest + 每份 file/preview` |
| 发布包 | `spec` 先按 `eventSpecSchema` 校验，失败一律 `已发布作品的动作编排无效` |
| 哈希/长度 | 逐份校验声明长度、实际字节、SHA-256；不符 → `作品包素材长度与清单不一致` / `作品包素材校验失败，文件可能已损坏` |

### 2.3 导入流程（等价 `importPackage` + `importEventFiles` + `importEvent`）

1. 打开并做 §2.2 校验 → 读 `manifest.json`（≤16 MiB）→ JSON/格式/版本/清单 schema。
2. 素材引用/发布编排/文件集合校验。
3. 在 `<数据根>/event-packages/import-<uuid>/` 解包（拒绝符号链接根目录），逐份做长度+哈希校验。
4. `repairBuiltinCoordinates` → 重建作品 id、轨道 id、动作 id、关联 actionId（`archive.ts:197-205`）。
5. 逐素材：复制到 `<数据根>/assets/<新id><ext>`（先 `.partial` 再改名）→ `PackageProbe` 探测 → 写 `<新id>.thumb.png` → 构造与 `store.importFile` 同字段的素材 JSON。
6. 重建片段 id/素材 id（`store.ts:178-181`），保持重复引用关系。
7. published 追加素材类型（必须 video）与裁剪时长检查（`invalid_media`/`invalid_duration`）。
8. 单个 `BEGIN IMMEDIATE` 事务：拒绝已存在 id（`event_exists`）、插素材行、插草稿（`INSERT OR REPLACE`）、published 再插 `revision=1`；失败 `ROLLBACK`。
9. 失败清理本次复制的素材/缩略图；`finally` 删除临时目录。

进度/取消：`PackageObserver`（阶段 + 0..1 进度 + `cancelled`）；命令层通过
`event.package.cancel` 置位，导入/导出在解包循环与写包循环中检查。

### 2.4 导出流程（等价 `export`）

1. 冻结版本：published 取 `store.revision(id)` 的不可变 `spec`；draft 取 `store.drafts()` 中同 id。
2. 计算 `videoAssetIds`（按片段顺序去重）；`version = spec.videoClips 为数组 ? 2 : 1`。
3. 逐素材指纹（文件 ≤8 GiB、预览 ≤16 MiB），累计媒体总量 >8 GiB 拒绝。
4. 生成清单（JSON 两空格缩进），>16 MiB 拒绝。
5. 写 `.<目标文件名>.<uuid>.partial`（同目录），先媒体/预览后清单，总量限流；成功后 `rename` 到目标；失败/取消删除 partial。
6. 返回 `{cancelled:false, source, name, draftId}`；默认文件名为
   `${清洗后的作品名}.toodesktop.zip`（非法字符→`_`、去尾部 `. `、截 100 字）。

## 3. 编辑纯逻辑（TS → Rust 逐函数）

### 3.1 覆盖表

| TS | Rust | 说明 |
|---|---|---|
| `coordinates.ts` | `editing/coordinates.rs` | `regionBounds`、`desktopRegion`、`resolveRegionAction` |
| `builtin-coordinates.ts` | `editing/coordinates.rs` | 三套已批准 V1 内置作品的精确载荷匹配（`isDeepStrictEqual` 子集）；`include_str!` 内嵌规范动作 |
| `region-editing.ts` | `editing/region.rs` | `viewRegion`、`initialRegion`、`transformRegion`（9 手柄、最小尺寸、越界夹取） |
| `mouse-editing.ts` | `editing/mouse.rs` | `createMouseTool`、`mouseActionName`、`moveMouseAnchor`、`insertMousePoint` |
| `mouse.ts` | `editing/mouse.rs` | `retimeMouse`、`dragStarts`、`mouseSequenceIssues` |
| `animation.ts`（编辑子集） | `editing/action.rs` | `createAction`、`actionSpan`、`sortedActions`、`selectedIcons`、`motionPresets`/`motionPresetName`、名称表 |
| `editing.ts` | `editing/action.rs` | `timelineRows`、`starterActions`、`fitNewAction`、`sequenceIssues`、`actionHelp` |
| `timeline.ts` | `editing/timeline.rs` | `groupFor`、`overlaps`、`placeAction`、`normalizeTimeline`、`snapTime`；`actionCandidates` 依赖 P5b 物理，见遗留 |
| `window-preview.ts` | `editing/action.rs` | `windowPreview`（open/close/move/minimize/maximize/restore + smoothstep） |
| `video.ts` | `editing/video.rs` | `videoClips`、`videoAssetIds`、`videoAt`、`videoFrameAt`、`withVideoClips`、`videoIssues`、`addVideo` |
| `video-editing.ts` | `editing/video.rs` | `videoEditing`、`videoEnd`、`contentEnd`、`fitContent`、`linkAction`、`linkNewAction`、`commitVideoEdit`、`deleteVideoClip`、`reorderVideoClip`、`changeVideoClip`、`insertVideoClip`、`splitVideoClip`、`replaceVideoClip` |
| `contracts/index.ts` + `mouse.ts` | `editing/validate.rs` | `regionSchema`、`iconMotionSchema`、`fallSchema`、`forceFieldSchema`、`windowActionSchema`、`mouseActionSchema`、`actionSchema`、`draftSchema`、`eventSpecSchema`、`windowTimelineIssues` |
| `editor.tsx`（纯逻辑组合） | `editing/action.rs` | 编辑事务：`update`（补丁+修剪关联+源帧时间重算+fitContent）、`actionUpdate`（锁定轨道/鼠标调速/鼠标时序）、`deleteAction`、`duplicateAction`（鼠标空档查找）、`add`（`fitNewAction`+`createMouseTool`+`initialRegion`+`placeAction`+`linkNewAction`）、`applyMotionPreset`、`updateMotion` |

### 3.2 数值/排序一致性

- JS 只有一种 number：Rust 输出经 `number()` 归一化（整数值写成 JSON 整数）；`Math.round`
  用 `floor(x+0.5)`；排序稳定（`sort_by` 稳定）。
- 黄金测试发现并修复了一个**真实跨语言差异**：`serde_json` 默认浮点解析可能差 1 ulp
  （`0.4390243902439024` vs `…44`、`0.19999999999999998` vs `0.2`）。已在
  `Cargo.toml` 启用 `serde_json/float_roundtrip`，与 JS 的 IEEE-754 解析逐位一致。
- `selectedIcons` 的 `random(seed,id)` 用 `Math.imul` 等价的 32 位包裹乘法实现；
  `center-out` 用 `hypot`；`random`/`center-out` 等顺序策略与 TS 相同。
- `commitVideoEdit` 的错误顺序与 TS 一致：`videoIssues` → 鼠标 → 窗口 → 同轨重叠 →
  `draftSchema`；锁定轨道检查在重算动作时间之后。

## 4. 合作契约校验

- `validate_draft` 覆盖 zod `draftSchema` 的全部 strict 字段、uuid、时长/数量、动作子结构
  （区域越界 `1.000001` 容差、windowBounds 0.2–1、iconMotion 范围、鼠标点 2–2048、力场参数等）；
  `icons-fall` 的 `settleAtBottom`/`motion` 按 zod `.default()` 注入（`apply_draft_defaults`）。
- `validate_event_spec` 依次执行 zod `superRefine` 的业务检查并返回**第一条**同文案错误：
  `请为事件命名`、`请向时间线添加视频片段`、`视频片段 ID 重复`、`视频时间超出…`、
  `同一视频轨道的片段不能重叠`、`动作 ID 重复`、`动作关联重复`、
  `动作与关联视频的时间不一致，请重新关联或改为整场时间`、`动作必须位于演出时长内`、
  窗口/鼠标时序、`动作时间超出可精确表示的范围`、`力场超出演出范围`、`窗口移动超出演出范围`、
  `图标动画的单图标时长超出演出范围`。
- 结构错误的文案是可读中文（不追求与 zod 的 `unrecognized_keys` 逐字相同）；业务 refine
  文案与 TS 逐字一致。黄金用例覆盖了错误路径（`{ok:false,error}` 对比）。

## 5. 互操作证据

### 5.1 TS 产物 → Rust（`tests/p5a_archive.rs`）

`tools/p5a-event-package.mjs fixtures` 用仓库**真实 TS 实现**（`packages/core/store.ts` +
`packages/events/archive.ts`，node:sqlite + yazl + zod）导出：

| fixture | 字节 | SHA-256 | zod | 条目 |
|---|---|---|---|---|
| `draft-v1.toodesktop.zip` | 5,533 | `fbbaf4a86387ce9ea97b4504c9fafee98c8f8e77a2b37fa439d8cab61fed8012` | v1 ✅ | `manifest.json`、`media.mp4`、`preview.png` |
| `published-v2.toodesktop.zip` | 8,856 | `566425f86f395130246c57066151d9b828a5b38d012e60af086f8242e3b7769d` | v2 ✅ | `manifest.json` + 2×(`media-<uuid>.*` + `preview-<uuid>.png`) |

Rust 用假探测（`FakeProbe`，1280×720/8000 ms）导入并断言：
- v1：单素材、`assetId` 重建、动作/轨道 id 全部重建、媒体字节与 SHA-256 与清单一致、草稿不生成发布版本、临时目录清空；
- v2：2 素材 3 片段、重复引用保持、裁剪时间原样、源帧关联指向重建后的动作/片段且时间自洽、
  生成 `revision=1` 且与草稿一致、锁定轨道保留、临时目录清空。

### 5.2 Rust 产物 → TS（Node 工具 `validate`）

`tests/p5a_archive.rs::exports_packages_for_ts_interop` 导出的包（`target/p5a-compat/`）：

| 包 | 字节 | SHA-256 | Node/zod 结果 |
|---|---|---|---|
| `rust-draft-v1.toodesktop.zip` | 1,910 | `914503e6a5dc63994105ac84fd67b4b7eb9fb126734a24b0166f4a4ec535b888` | v1 清单 schema ✅、12 项断言全过 |
| `rust-published-v2.toodesktop.zip` | 4,001 | `d38a6e069ea7c26c199087168cc058af6dd7bcc9edf2a3bb6d58d62d295bd81f` | v2 清单 schema ✅、21 项断言全过 |

TS `EventPackageService.import` 在全新库中导入并断言：条目名/SHA-256/预览字节、
逐份探测、草稿/发布版本、动作/轨道/片段 id 重建、片段时间保留、
源帧关联指向新 id 且时间自洽、`eventSpecSchema`/`draftSchema` 通过、素材文件可读且字节一致。
证据：`apps/desktop-egui/target/p5a-compat/evidence-ts-reads-rust-{v1,v2}.json`（`failures: []`）。

> 上表哈希是本次运行的产物：测试每次用新 UUID 且 `exportedAt=now`，重新运行
> `cargo test --test p5a_archive exports_packages_for_ts_interop` 会生成不同字节；
> 断言与证据不依赖固定哈希（结构/关系断言 + Node 逐项校验）。

### 5.3 逐函数黄金（`tests/p5a_golden.rs`）

- 共 **56 组函数 / 286 条输入**，期望值由 TS 实现现场计算，写入
  `tests/fixtures/p5a/editing-golden.json`；Rust 读 fixture、逐组调用、归一化（新 UUID → `<new>`、
  对象键无序、数字按数值）后比较。
- 覆盖：坐标/区域/鼠标模板与编辑/排序/选中/跨度/时间线行/示例编排/片尾适配/时序问题/
  窗口预览/轨道分配/吸附/动作默认值/视频纯函数/视频编辑事务（插入、删除、切分、排序、
  调整、替换、`commitVideoEdit`）/编辑器事务（增删改、复制、新增、运动预设）。
- 生成新 id 的函数用 `<new>` 归一化；关系级断言（id 唯一、引用一致）另由 Rust 单测与
  §5.1/§5.2 覆盖。

## 6. 命令接线

`Application` 新增（`logic/desktop.rs`）：

| 命令 | 字段（strict） | 行为 |
|---|---|---|
| `event.package.export` | `source: draft\|published`、`id: uuid` | `export_file_name` 冻结版本 → `PackagePort::save` 对话框 → `archive::export_package`；取消返回 `{cancelled:true}` |
| `event.package.import` | 无字段 | `PackagePort::open` → `archive::import_package` |
| `event.package.cancel` | 无字段 | 置位取消标志；返回 `null` |

- 渲染进程只能传来源/作品 id，**不能传路径**（多余字段 → `invalid_request`，有测试）。
- `PackagePort` 抽象文件对话框与素材探测；默认 `NoDialogPackagePort` 不弹窗（返回取消），
  探测走真实 ffprobe/ffmpeg；测试注入假端口 → 默认测试不 spawn。
- 同一时间只允许一个作品包操作（`busy` → `请等待当前作品包操作完成，或先取消`）；
  每次操作开始清空取消标志。

## 7. 测试、构建与像素基线

### 7.1 默认 `cargo test`（不 spawn、不开窗）

- 全树：lib **409 passed / 5 ignored / 0 failed**，bin **2 passed**；
  集成：`p5a_archive` 8/8、`p5a_golden` 1/1、`p5b_generation` 3/3、其余媒体/素材 **13 ignored**；
  doc-tests 0。无 warning。
- P5a 新增 **45 个用例**：36 个 lib 单测（`archive` 6 + `editing` 28 + `event.package` 命令接线 2）
  + `p5a_archive` 8 + `p5a_golden` 1。
- `cargo fmt --check`：通过（0 diff）。
- 默认测试不 spawn：Archive/编辑测试只用假端口/假探测/内存文件；ffmpeg/SMB 用例仍 `#[ignore]`。

### 7.2 恶意/超限包（`p5a_archive`）

路径穿越（`../ghost.json`）、绝对路径、未知扩展名、重复条目（手工 ZIP 中央目录）、
超过 65 条目、缺清单、版本 99、16 MiB+1 预览、缺素材、媒体内容损坏（SHA 不符）、
额外未引用文件、声明长度与实际不一致、published 非法编排；每例都断言
`invalid_event_package` + 失败后 Store 无草稿/发布/素材、`assets/` 为空、临时目录清空。

### 7.3 像素基线

release（最终树）实测，输出与热力图在 `apps/desktop-egui/target/p5a-verify/`：

| 检查 | 结果 |
|---|---|
| `--skia-card` | 差异 **912** / 174,666（容差 0；与 P3/P4a/P4b 基线逐项相同；工具按设计 exit 1） |
| `--skia-screen chat` | 5,529 / 2,500,000 = **0.2212%** PASS |
| `--skia-screen wardrobe` | 4,055 / 2,500,000 = **0.1622%** PASS |
| `--skia-screen show-editor` | 12,773 / 2,500,000 = **0.5109%** PASS |
| `--skia-screen creation-canvas` | 9,485 / 2,500,000 = **0.3794%** PASS |
| `--skia-screen settings-models` | 4,711 / 2,500,000 = **0.1884%** PASS |
| `--skia-screen settings-runtime` | 3,943 / 2,500,000 = **0.1577%** PASS |
| `--skia-screen wizard` | 2,603 / 2,500,000 = **0.1041%** PASS |
| `--skia-screen floating-ball` | 2,095 / 2,500,000 = **0.0838%** PASS |
| `--skia-screen rps` | 4,508 / 2,500,000 = **0.1803%** PASS |
| `--skia-screen music-mode` | 4,270 / 2,500,000 = **0.1708%** PASS |

- 11 个数字与 `docs/media-ffmpeg-report.md` §5.3、`docs/p4a-native-playback-report.md`、
  `docs/p4b-events-overlay-report.md` **逐项相同**，说明 P5a 没有触碰屏幕绘制/Skia 屏代码。
- release exe：58,262,016 字节，SHA-256 `8e2bfffdd4598a16b0aacc9c5d7d206c31dcf252e4d535a56cff6303560e2bd0`
  （体积包含并发代理同树的 P5b 生成模块；像素与 P5a 无关）。
- 复跑命令见 §8；`--skia-card` 的 diff 热力图是 `skia-card-diff.png`，各屏为 `<screen>-diff.png`。

## 8. 复现

```powershell
cd apps\desktop-egui
$env:SKIA_BINARIES_URL = 'file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
$tmp = Join-Path (Get-Location) 'target\test-tmp\cargo-temp'; New-Item -ItemType Directory -Force $tmp | Out-Null
$env:TMP = $tmp; $env:TEMP = $tmp

# 1) 用真实 TS 生成 fixture + 黄金用例（Node 22；loader 兼容仓库旧的 JSON import）
node --experimental-transform-types --experimental-loader ./tools/p5a-json-loader.mjs `
  tools/p5a-event-package.mjs fixtures --out-dir tests/fixtures/p5a

# 2) 默认测试（不 spawn）
cargo fmt --check
cargo test

# 3) Rust → TS 互操作：先由测试导出 Rust 包，再让 TS 导入校验
cargo test --test p5a_archive exports_packages_for_ts_interop
node --experimental-transform-types --experimental-loader ./tools/p5a-json-loader.mjs `
  tools/p5a-event-package.mjs validate target/p5a-compat/rust-published-v2.toodesktop.zip `
  --out target/p5a-compat/evidence-ts-reads-rust-v2.json
node --experimental-transform-types --experimental-loader ./tools/p5a-json-loader.mjs `
  tools/p5a-event-package.mjs validate target/p5a-compat/rust-draft-v1.toodesktop.zip `
  --out target/p5a-compat/evidence-ts-reads-rust-v1.json

# 4) 像素基线
cargo build --release
.\target\release\too-desktop-egui.exe --skia-card out\p5a-verify\skia-card.png
foreach ($screen in 'chat','wardrobe','show-editor','creation-canvas','settings-models','settings-runtime','wizard','floating-ball','rps','music-mode') {
  .\target\release\too-desktop-egui.exe --skia-screen "out\p5a-verify\$screen.png" --screen $screen
}
```

> 并发代理共用 `target/` 时 cargo 必须串行：本报告的所有 cargo 命令均在确认无其它
> `cargo`/`rustc` 进程后执行。Node 工具只读仓库 TS 与 `target/`，不修改产品数据。

## 9. 遗留与后续（按优先级）

1. **内置作品包导入/升级**：`archive.ts` 的 `importBuiltin`/`upgradeBuiltin`（首启目录、
   `builtin-event:*`/`builtin-media:*` 回执、素材替换）不在 P5a；当前只支持用户包。
   属 P5c/角色与内置目录（P6）范围。
2. **音频素材包**：清单允许 wav/mp3/flac/m4a/aac/ogg，但 `logic::assets::probe` 仍按 P3
   边界拒绝音频导入；含音频的作品包会在探测阶段失败。需要媒体层补音频探测（缩略图/时长）。
3. **进度与取消粒度**：`PackageObserver` 已有阶段/进度与取消钩子，但命令层没有把阶段
   回传渲染进程（`EventPackageState`/快照字段、UI 进度条）——属窗口层接线。
4. **GUI 文件对话框**：`NoDialogPackagePort` 目前不弹窗；需要在 egui 窗口层实现
   `PackagePort`（保存/打开 + 真实探测），再 `Application::set_package_port`。
5. **`actionCandidates`**：依赖 `animation.ts`/`rigid-scene.ts` 的图标物理场景（P5b）；
   P5a 只提供 `selectedIcons` 几何选中，未伪造结果。
6. **appVersion**：Rust 导出写 `CARGO_PKG_VERSION`（0.1.0），Electron 写 `app.getVersion()`
   （当前 0.1.2）；该字段仅来源标记、不参与校验，若需要完全一致可在打包脚本注入。
7. **ZIP 精确兼容边界**：加密/AES 条目、多卷 ZIP 与自定义 extra field 未支持（TS 也只允许
   stored/deflate）；ZIP64 中央目录已支持（媒体可达 8 GiB）。
