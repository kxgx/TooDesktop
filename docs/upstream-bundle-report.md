# 原版组件随包接入报告

> **阅读说明**：§1–§9 为 0.1.6 阶段快照（当时语音引擎为 framework-dependent、未随 .NET 运行时）。0.1.7 已改为 **self-contained 发布**（运行时随 `resources/voice-engine/`），以文末「复审后修复」节与当前代码为准。（Node 助手宿主 + .NET 语音引擎）

> 本批范围：**打包 + 运行时定位 + 可用性验证 + 许可/风险文档**。不实现 DPAPI 读取上游密钥（另行设计：`docs/upstream-config-import-design.md`）。未改任何 TS/屏绘制/Rust 定位逻辑；助手宿主与语音引擎均为原版实现直接随包。
>
> 基线：HEAD `348d4ae`，版本 0.1.6。产物：`dist-egui/TooDesktop-Portable-0.1.6-x64.zip`。

## 0. 结论

| 项目 | 结果 |
| --- | --- |
| 助手宿主随包 | ✅ `resources/node`（Node 24.19.0）+ `resources/agent`（原版 `agent-host.js` + Pi 生产依赖闭包，209 个包 / 10,379 个依赖文件） |
| 语音引擎随包 | ✅ `resources/voice-engine`（`too-voice.exe` + 11 个运行文件，PDB 不随包） |
| 运行时定位 | ✅ 打包布局下 `AgentService::discover` 命中 `resources/{node,agent}`；`VoicePaths` 命中 `resources/voice-engine`（现有候选规则，无需改代码） |
| 实际可用性 | ✅ 打包 Node 起原版 Pi 宿主 → `READY {"node":"24.19.0","pi":"0.85.1"}`；打包语音引擎 → `{"ready":true,...}` |
| 无模型降级 | ✅ 打包宿主端到端：`RUN_REPLY error="还没有放好对话模型…"`（model 请求 1 次，历史 1 条）；语音引擎「已就绪」但模型未下载 |
| 许可 | ✅ 新增 Node MIT、.NET（源码 MIT / Windows 运行时微软许可）、Pi 依赖清单与 9 类许可全文；Lively 独立进程说明 |
| 体积 | 便携包 **666.25 MiB**（698,619,502 B）；zip **266.27 MiB**（279,205,031 B）；加入组件 **+196.4 MiB**（未压缩） |
| 质量门禁 | ✅ `cargo fmt --check` / `cargo check --release --all-targets` / `cargo build --release`；12 屏 SHA 全同；`--skia-card` **912** |
| 遗留 | 在线模型桥/DPAPI 未实现（设计文档已出）；语音模型仍需用户下载（运行时已随包） |

## 1. 体积与依赖

### 1.1 组件清单（`resources/` 下）

| 路径 | 来源（原版产物） | 未压缩体积 | 文件数 | 自包含？ |
| --- | --- | ---: | ---: | --- |
| `resources/node/` | `.runtime/node`（`node.exe` + `LICENSE.txt` + `.verified-sha256`） | 88.68 MiB（92,983,087 B） | 3 | ✅ 独立可执行文件，无需系统 Node |
| `resources/agent/` | `out/main/agent-host.js` + `chunks/` + `.data/build/agent` 的生产依赖树 | 84.84 MiB（88,963,139 B） | 10,382 | ❌ 需同包 `resources/node` + `node_modules` |
| ├ `resources/agent/agent-host.js` | electron-vite 构建的原版宿主（36,919 B，未改一行） | — | 1 | — |
| ├ `resources/agent/chunks/` | 宿主的相对 import（`./chunks/tools-x09ZSSt4.js`） | 28,936 B | 1 | — |
| └ `resources/agent/node_modules/` | `pnpm --prod` 闭包（Pi 0.85.1 / zod / npm 等 209 个包） | 84.78 MiB（88,897,002 B） | 10,379 | — |
| `resources/voice-engine/` | `native/voice-engine/bin/publish/win-x64`（去 PDB） | 22.92 MiB（24,029,113 B） | 11 | ❌ framework-dependent（需 .NET 9） |
| `resources/ffmpeg/` | 既有输入（gyan.dev full build 9.0，GPL） | 423.71 MiB | 2 | ✅ 静态构建 |
| `TooDesktop.exe` | `apps/desktop-egui/target/release/too-desktop-egui.exe` | 40.13 MiB | 1 | — |
| `native/too-desktop-runtime.exe` | 既有 Rust 运行器 | 1.32 MiB | 1 | — |
| `resources/too-core/too-core.exe` | 既有 Rust 核心 | 4.22 MiB | 1 | — |

- **包总大小**：`666.25 MiB`（`Get-ChildItem -Recurse -File` 求和 698,619,502 B，10,453 个文件）。
- **zip**：`TooDesktop-Portable-0.1.6-x64.zip` = **279,205,031 B（266.27 MiB）**，10,581 个条目（ZIP 只存文件，目录不单独入条目）。
- **对比 0.1.2 旧包**：465.5 MiB / 203,975,015 B（194.53 MiB）。本批加入的 Node+Pi+语音组件约 **+196.4 MiB 未压缩、+71.8 MiB 压缩后**；其余增量来自 0.1.6 的 `TooDesktop.exe`（40.13 vs 36.02 MiB）与许可证文本。

### 1.2 助手宿主是否自包含

`out/main/agent-host.js` 是 electron-vite 打包后的 ESM 入口，但**不是**单文件自包含：

```js
import { z } from "zod";
import { SettingsManager, ..., SessionManager } from "@earendil-works/pi-coding-agent";
import { l as piResourceKind, ..., g as estimateTextTokens } from "./chunks/tools-x09ZSSt4.js";
import { createAssistantMessageEventStream } from "@earendil-works/pi-ai";
// PiResourcesStore 构造时：createRequire(import.meta.url).resolve("npm/package.json")
```

- 需要 `zod`、`@earendil-works/pi-coding-agent`、`@earendil-works/pi-ai`、`npm` 及其传递依赖；`electron.vite.config.ts` 也把 `/^@earendil-works\//` 标为 external。
- 最小依赖集 = `packages/agent/package.json` 的生产闭包（`pnpm --prod` 安装结果）；不是仓库根 `node_modules`，也不是全仓依赖。
- 该闭包用 `pnpm licenses list --prod --json` 统计为 **209 个包**：MIT 133、Apache-2.0 43、BSD-3-Clause 15、ISC 12、BSD-2-Clause 1、BlueOak-1.0.0 2、Artistic-2.0 1（npm）、0BSD 1、Unlicense 1。
- 保留原相对布局：`agent-host.js` 与 `chunks/` 同级，依赖在 `node_modules/`；`resources/agent/package.json` 的 `"type": "module"` 保证 ESM 解析。
- 注意：npm 12.0.2 的发布物自带 `node_modules`（187 个 `package.json`）及其 LICENSE；这不是 Pi 生产依赖图的一部分，但会随 `resources/agent/node_modules/npm` 一起复制，`Pi-dependency-licenses.txt` 已注明。

### 1.3 Node 运行时

- 版本 `v24.19.0`；`node.exe` 92,825,416 B；SHA-256 `3602f2bb1a10f2cbab4c36886218a33c1ab3db87290e73b033c46c77147d0237` 与 `config/agent-runtime.json` 及 `.verified-sha256` 一致。
- 只带 `node.exe`、完整 `LICENSE.txt`、SHA 校验记录；运行时不需要 npm CLI（npm 已在 Pi 闭包内）。

### 1.4 语音引擎是否 self-contained

**结论：不是 self-contained，需要 .NET 9 运行时。**

- `too-voice.exe` 只有 **156,672 B**，是 .NET apphost；同目录 11 个文件中**没有** `coreclr.dll` / `hostfxr.dll` / `System.Private.CoreLib.dll`。
- `too-voice.runtimeconfig.json`：
  ```json
  {"runtimeOptions":{"tfm":"net9.0","framework":{"name":"Microsoft.NETCore.App","version":"9.0.0"}}}
  ```
- 体积构成：`onnxruntime.dll` 17.8 MB、`sherpa-onnx-c-api.dll` 4.3 MB、`too-voice.dll` 1.0 MB，其余 NAudio/SharpZipLib/sherpa 管理 DLL 共约 0.7 MB。
- 本机（已安装 .NET 9.0.15）直接启动成功；clean 机器没有 .NET 9 时 apphost 会报缺少框架。`scripts/voice-build.mjs` 注释也明确 x64 是 framework-dependent，依赖 `resources/dotnet` 或系统运行时。
- 打包脚本支持可选 `TOO_DOTNET_DIR`/`.runtime/dotnet` 随包（`VoicePaths::dotnet_candidates` 会设置 `DOTNET_ROOT`），但本工作区没有 `.runtime/dotnet`，本包未内置，`package-manifest.json` 的 `components.dotnet` 为 `null`。

## 2. 打包输入与脚本改动

`scripts/package-egui.mjs` 仍是唯一组装入口；新增输入（均可用环境变量覆盖，CI/本地通用）：

| 输入 | 默认值 | 必填 |
| --- | --- | --- |
| `TOO_AGENT_HOST` | `out/main/agent-host.js` | ✅ |
| `TOO_AGENT_DIR` | `.data/build/agent`（`pnpm agent:stage` 产物） | ✅（需 `package.json` + `node_modules`） |
| `TOO_NODE_DIR` | `.runtime/node`（`node.exe` + `LICENSE.txt`） | ✅ |
| `TOO_VOICE_DIR` | `native/voice-engine/bin/publish/win-x64` | ✅（`too-voice.exe`） |
| `TOO_DOTNET_DIR` | `.runtime/dotnet`（存在才随包） | 可选 |
| `TOO_FFMPEG_DIR` / `EGUI_APP_EXE` / `TOO_CORE_EXE` / `TOO_RUNTIME_EXE` | 同以前 | ✅ |

组装动作：

1. `resources/node`：`node.exe`、`LICENSE.txt`、`.verified-sha256`。
2. `resources/agent`：`agent-host.js`、`chunks/`、`package.json`；`node_modules` 从生产闭包复制，**排除** `.pnpm` 元数据、`.bin` 垫片、`*.map`/`*.d.ts`（运行期不加载），不碰仓库根 `node_modules`。
3. `resources/voice-engine`：发布目录全部文件，排除 `*.pdb`。
4. 可选 `resources/dotnet`；`package-manifest.json` 增加 `components`（版本、体积、文件数、`selfContained`、`requiresRuntime`）与聚合目录条目（`resources/agent/node_modules/` 记 10,379 个文件，避免 1 万条逐文件清单不可读）。
5. `使用说明.txt` 说明内置 Node 助手宿主、Pi 依赖、语音引擎，以及“模型/在线服务仍需用户配置、本包不含模型权重、语音引擎需 .NET 9 运行时（未随包）”。
6. zip 改用 `Compress-Archive`（.NET ZIP）；**不能用 Windows bsdtar**：bsdtar 会把 `使用说明.txt` 按 ANSI 代码页写进 zip（实测解压端乱码），`Compress-Archive` 的 UTF-8 文件名已用 `System.IO.Compression` 复核。

`release-egui.yml`：

- 新增输入准备步骤：Node 24 + `corepack pnpm install --frozen-lockfile --ignore-scripts`、.NET SDK 9；构建 `electron-vite build`（生成 `out/main/agent-host.js`）、`agent:prepare`（Node 运行时）、`agent:stage`（Pi 生产闭包）、`voice:build`（发布 `too-voice.exe`）。
- 包内容校验新增：`resources/node/node.exe`、`resources/node/LICENSE.txt`、`resources/agent/agent-host.js`、`resources/agent/package.json`、`resources/agent/node_modules/@earendil-works/pi-coding-agent/package.json`、`resources/voice-engine/too-voice.exe`、`licenses/Node-MIT.txt`、`licenses/dotnet-MIT.txt`、`licenses/Pi-dependency-licenses.txt`。
- 未改发布步骤、构建缓存与发布正文（正文仍有旧文案，见 §7 遗留）。

## 3. 运行时定位验证

定位规则（既有代码，未改）：

- `SidecarPaths::candidate_paths`（`apps/desktop-egui/src/logic/sidecar.rs:440`）：`<exeDir>/resources/node/node.exe`、`<exeDir>/resources/agent/agent-host.js` 优先；开发态回退 `.runtime/node` + `out/main`。
- `VoicePaths::exe_candidates`（`logic/voice.rs:730`）：`<exeDir>/resources/voice-engine/too-voice.exe` 是第一候选；模型目录为 `<data>/models`，无模型时 `health` 报四类缺失。

### 3.1 打包应用内探测（不 spawn）

把 zip 解压到独立目录后运行：

```powershell
$env:TOO_MEM_PROFILE='1'
$env:TOO_DATA_DIR='临时目录（由运行环境决定）'   # 不污染包内 data
$env:TOO_TRAY_DISABLE='1'; $env:TOO_FLOATBALL_DISABLE='1'
.\TooDesktop.exe --screen chat
```

日志（节选）：

```
[mem] agent lazy boot (read-only probe; available=true, permission=Chat)
```

`available=true` 来自 `probe_agent_boot()`（`main.rs:539`）→ `SidecarPaths::discover().available()`，即打包布局下 node + agent-host 均被找到；不再是「助手组件未就绪」。

### 3.2 打包助手实际启动（原版宿主 + 原版 Node）

用打包目录内的 Node 24 以 IPC fork 原版宿主（相当于侧车 ready 握手）：

```
READY {"node":"24.19.0","pi":"0.85.1"}
```

说明 `resources/agent/node_modules`、`resources/agent/chunks/`、`resources/agent/package.json` 的 ESM/依赖解析完整，宿主顶层初始化（含 `npm/package.json` 解析）成功。

继续发一条真实 `run`（`tools: []`，cwd 为临时目录），在宿主发来 `model` RPC 时按 Rust `UnconfiguredModel` 的语义回错误：

```
RUN_REPLY error="还没有放好对话模型：点“下载模型”，一键下载装好就能聊天；也可以改用自定义在线。"
modelRequests=1 history=1
```

即打包宿主无模型时正常走「上游降级文案」，不会卡死、不会误报可聊天。

### 3.3 语音引擎

- `cargo test --lib logic::voice::tests::`：**21 passed / 0 failed / 1 ignored**，含：
  - `exe_candidates_put_packaged_then_dev`：第一候选 = `<exe>/resources/voice-engine/too-voice.exe`；
  - `health_reports_engine_missing_then_models_missing_then_ready`；
  - `readiness_texts_are_the_degradation_wording` → `MSG_ENGINE_READY = "语音引擎已就绪"`、`MSG_MODELS_MISSING = "语音模型未下载"`。
- 打包路径实际启动（本机 .NET 9.0.15）：

```
{"ready":true,"version":"0.1.0","arch":"x64","models":{
 "asr":"...需要 Fun-ASR-Nano...", "vad":"...需要 silero_vad.onnx",
 "wake":"...需要唤醒词模型...", "voice":"...需要中文语音合成模型..."}}
```

即：引擎可用（状态「已就绪」），四类模型均缺失（界面显示需下载）；文字聊天不依赖语音模型。

### 3.4 无模型降级

- 构造 `AgentRuntime` 使用 `UnconfiguredModel`（`ModelBridge::available() == false`）：`AgentService::send` 不 spawn，把 `MSG_NO_MODEL`（上游原文：`还没有放好对话模型：点“下载模型”…`）写入聊天状态。
- 打包应用探测日志显示 `available=true`（组件已就绪）但模型不可用，二者独立；不会因组件随包而误报“可聊天”。
- `cargo test --test p8_agent_service discover_status_never_spawns`：1 passed（路径探测不启动进程）。
- 静态聊天屏截图 SHA 与开发态基线一致（见 §5.1），说明 UI 仍是原版“尚未配置对话模型”的静态状态。

### 3.5 定位结论

不需要改 `agent_service.rs`/`voice.rs` 的定位逻辑；本批仅新增打包输入和校验。

## 4. 许可更新

### 4.1 `THIRD_PARTY.md`

- 新增「Node.js 助手宿主（Pi，随包接入）」小节：`resources/node`、`resources/agent`、Pi 0.85.1、209 个生产依赖、npm Artistic-2.0、每包 LICENSE 保留。
- 新增 .NET 小节说明：源码/库 MIT（`licenses/dotnet-MIT.txt`），Windows 运行时二进制是 **Microsoft .NET Library 许可**（`licenses/dotnet-runtime-LICENSE.txt`），不是 MIT；未随包时属于系统前置。
- 新增「Lively 保持独立进程（GPL 边界说明）」：只通过子进程调用、不链接/不内嵌/不改二进制；Rust 便携包当前不随包 Lively；若随包须附 GPL 全文与源码获取方式。
- 顶部 npm 段落补充：Rust 包只带 Pi 生产闭包（209 包），不是 747 个全仓包。

### 4.2 `resources/licenses/` 新增/复用（包内 47 个文本）

| 文件 | 内容 |
| --- | --- |
| `Node-MIT.txt` | Node.js 24.19.0 完整 LICENSE（157,606 B，含 Node 自带第三方声明） |
| `dotnet-MIT.txt` | .NET Foundation 源码/库 MIT |
| `dotnet-runtime-LICENSE.txt` | Microsoft .NET Library 许可（9,519 B；适用于随包 `resources/dotnet` 或系统运行时前置） |
| `Pi-dependency-licenses.txt` | `pnpm licenses list --prod --json` 生成的 209 包清单（按 9 类许可分组，含名称/版本/作者） |
| `npm-Artistic-2.0.txt` | npm 12.0.2 完整 LICENSE（含 Artistic 2.0 全文） |
| `MIT.txt` / `Apache-2.0.txt` / `BSD-3-Clause.txt` / `BSD-2-Clause.txt` / `ISC.txt` / `Unlicense.txt` / `BlueOak-1.0.0.txt` / `0BSD.txt` | 9 类许可的通用文本（复用已有 Apache/BSD/ISC 文本或从对应依赖包 LICENSE 复制） |

`resources/licenses/THIRD-PARTY-NOTICES.txt` 同步增补 Pi 依赖闭包、npm、Node、.NET 条目。

### 4.3 许可实现说明

- 每个依赖包的 LICENSE 原文仍保留在 `resources/agent/node_modules/<包>/`，版权声明以包内文件为准；通用文本与清单用于汇总。
- 没有随包模型权重；`too-voice` 的 sherpa/NAudio/SharpZipLib 许可已在旧清单；Node/.NET 是新增条目。
- 未随包 Lively；若后续 `TOO_DOTNET_DIR`/Lively 随包，需同时确保 `licenses/` 包含对应文本（脚本会自动复制整个 `resources/licenses/`）。

## 5. 质量门禁

### 5.1 像素

在最终 release 构建上运行（2000×1250，容差 0；参考图 `docs/pixel-ref/*-dark.png`）：

| 屏 | 差异 / 2,500,000 | 相对基线 |
| --- | ---: | --- |
| chat | 5,529 | SHA 相同 |
| wardrobe | 4,055 | SHA 相同 |
| show-editor | 12,773 | SHA 相同 |
| creation-canvas | 9,485 | SHA 相同 |
| settings-models | 4,711 | SHA 相同 |
| settings-runtime | 3,943 | SHA 相同 |
| wizard | 2,603 | SHA 相同 |
| floating-ball | 2,095 | SHA 相同 |
| rps | 4,508 | SHA 相同 |
| music-mode | 4,270 | SHA 相同 |
| wallpaper-library | 3,299 | SHA 相同 |
| task-center | 4,110 | SHA 相同 |

- 12/12 主 PNG SHA-256 与 `apps/desktop-egui/out/p8-verify` 基线**逐字节相同**。
- `--skia-card`：差异 **912 / 174,666**（基线 912），`skia-card OK（基线内）`，PNG SHA 与基线相同。
- 打包应用 `--screenshot --screen chat`（解压后运行）：2000×1250，SHA `8E0736CC…BE8662`，与开发态 `shell-chat.png` 基线相同。

### 5.2 编译与测试

```powershell
cd apps/desktop-egui
$env:SKIA_BINARIES_URL='file://本地 skia-binaries 缓存/0.153.3/skia-binaries-{key}.tar.gz'
cargo fmt --check
cargo check --release --all-targets
cargo build --release
cargo test --lib logic::voice::tests::
cargo test --test p8_agent_service discover_status_never_spawns
```

结果：

| 命令 | 结果 |
| --- | --- |
| `cargo fmt --check` | exit 0 |
| `cargo check --release --all-targets` | exit 0（21.3 s；0 error） |
| `cargo build --release` | exit 0（47.8 s） |
| `cargo test --lib logic::voice::tests::` | 21 passed / 0 failed / 1 ignored |
| `cargo test --test p8_agent_service discover_status_never_spawns` | 1 passed |

> 说明：本会话的工具 shell 未继承 `SKIA_BINARIES_URL`；按现有约定显式指向本地 skia-binaries 缓存（模板含 `{key}`）。该变量只影响构建，不写入仓库或产物。

## 6. 打包产物内容

`TooDesktop-Portable-0.1.6-x64.zip`（279,205,031 B / 266.27 MiB）：

- 根：`TooDesktop.exe`、`使用说明.txt`、`LICENSE`、`THIRD_PARTY.md`、`package-manifest.json`；
- `resources/node/`（node.exe、LICENSE、.verified-sha256）；
- `resources/agent/`（agent-host.js、chunks/、package.json、node_modules/ 10,379 文件）；
- `resources/voice-engine/`（too-voice.exe + 10 个运行文件）；
- `resources/ffmpeg/`、`resources/too-core/`、`native/`、`docs/theme.json`、`licenses/`（47 个文本）；
- 顶层目录名 `TooDesktop-Portable-0.1.6-x64/`，UTF-8 文件名（`使用说明.txt` 已用 .NET ZipFile 复核）。

校验：`release-egui.yml` 的必检清单（§2）在本地产物上用 `System.IO.Compression.ZipFile` 全部命中。

## 7. 遗留与风险

1. **.NET 9 运行时未随包（P1）**：`too-voice.exe` 是 framework-dependent（net9.0）。当前包在装有 .NET 9 的机器可用；clean 机器会“引擎已就绪”但启动失败。后续需二选一：把锁定的 .NET 9 基础运行时放入 `resources/dotnet`（脚本与 `VoicePaths::dotnet_candidates` 已支持，`TOO_DOTNET_DIR` 可指定），或在 `voice:build` 改 self-contained 发布（会显著增大体积）。本批未改 `voice-build.mjs` 与运行时。
2. **CI 未实跑**：`release-egui.yml` 新增了 Node/pnpm 安装、`electron-vite build`、`agent:prepare/agent:stage`、`voice:build` 与校验项；本地验证的是同一组命令的产物，但 GitHub Actions 全链路（缓存、下载、dotnet SDK、13k 文件 zip 时间）尚未执行。
3. **发布正文未更新**：受「workflow 仅动校验清单/输入」约束，`release-egui.yml` 的 `body:` 仍是旧文案（写着“未随附助手侧车与 Node 运行时/需自备 too-voice.exe”），发下个 tag 前必须改。
4. **在线模型桥/DPAPI 仍未实现**：助手虽然组件已就绪，但没有在线模型桥，发送消息仍显示上游“还没有放好对话模型…”；从原版导入密钥仅完成设计文档（`docs/upstream-config-import-design.md`），本批无实现代码。
5. **真实链路未测**：没有真实在线模型/语音模型，未验证真实对话、ASR/TTS、Pi 扩展安装（npm 需网络）；只验证了宿主 ready、宿主 run→model→降级、引擎 ready、模型缺失文案与静态降级。仓库根 `real_pi_host_reports_no_model` 因根 `node_modules` 缺 Pi 传递依赖而自动跳过（打印“Pi 依赖树不可导入”）；打包闭包的同一协议端到端替代验证见 §3.2。
6. **zip 生成较慢**：`Compress-Archive` 打包 10,581 条/666 MiB 约 2–3 分钟；此前尝试的 bsdtar 虽快但中文文件名乱码，已放弃。CI 时间预算 150 分钟仍充足。
7. **清单聚合**：`package-manifest.json` 对 `resources/agent/node_modules` 与 `chunks/` 按目录聚合（文件数+总字节），不逐条列 10,379 个依赖文件；需要逐文件校验时以 zip 内容为准。
8. **可选 dotnet 分支未实测**：工作区无 `.runtime/dotnet`，未验证 `TOO_DOTNET_DIR` 随包后 `DOTNET_ROOT` 启动路径；代码与候选逻辑已有单测，但端到端未跑。
9. **许可文本的准确性**：.NET Windows 运行时不是 MIT（源码 MIT + 运行时微软许可），文档按实际情况写；如果产品决定随包 `resources/dotnet`，需确认微软运行时再分发条款与 `dotnet-runtime-LICENSE.txt` 随包。
10. **EDR/签名**：本批只随包原版组件，不涉及 DPAPI 读取；未来导入功能触发 EDR 的风险与签名要求见设计文档 §6.8。

## 8. 复现命令

```powershell
cd apps/desktop-egui
$env:SKIA_BINARIES_URL='file://本地 skia-binaries 缓存/0.153.3/skia-binaries-{key}.tar.gz'
cargo fmt --check
cargo check --release --all-targets
cargo build --release

cd ..\..
$env:TOO_FFMPEG_DIR='含 ffmpeg/ffprobe 的目录'
node scripts/package-egui.mjs          # 生成 dist-egui/TooDesktop-Portable-0.1.6-x64{,.zip}

# 运行时探测（解压后）
$env:TOO_MEM_PROFILE='1'; $env:TOO_DATA_DIR='临时目录（由运行环境决定）'
$env:TOO_TRAY_DISABLE='1'; $env:TOO_FLOATBALL_DISABLE='1'
.\TooDesktop.exe --screen chat          # stderr: agent lazy boot ... available=true
```

## 9. 本批改动文件

- `scripts/package-egui.mjs`：新增 node/agent/voice（可选 dotnet）输入、依赖闭包复制、清单、使用说明、ZIP 方法。
- `.github/workflows/release-egui.yml`：新增输入准备步骤与包内容校验（未改发布逻辑/正文）。
- `THIRD_PARTY.md`、`resources/licenses/`（13 个新文件）、`resources/licenses/THIRD-PARTY-NOTICES.txt`。
- `docs/upstream-config-import-design.md`（仅设计）、`docs/upstream-bundle-report.md`（本文）。
- 未改 `apps/desktop-egui/` Rust 源码、TS 源码、屏绘制、`voice-build.mjs`、`agent-stage.mjs`。



## 复审后修复（0.1.7）：语音引擎改为 self-contained

复审指出「.NET 9 运行时未随包（P1）」。按「用原版实现」原则直接改为随包自带运行时：

- `scripts/voice-build.mjs`：全部架构 `--self-contained true`（x64 不再依赖系统 .NET 9；arm64 同步）。
- 重新发布：`resources/voice-engine/` 变为 **196 个文件 / 97.2 MiB**（含 `coreclr.dll`、`hostfxr.dll` 等运行时），`too-voice.exe --root <目录>` 实测输出 `{"ready":true,...}`，无需系统安装 .NET。
- `scripts/package-egui.mjs`：`package-manifest.json` 的 voice 组件改为按 `runtimeconfig` 自动判定 `selfContained`（无 framework 声明即为 true），`requiresRuntime` 为空；使用说明改为「自带 .NET 运行时，无需另装」。
- 重新打包实测：`TooDesktop-Portable-0.1.6-x64.zip` = **299.4 MiB / 10,765 条目**，含 `resources/node/node.exe`、`resources/agent/agent-host.js`、`resources/voice-engine/too-voice.exe` 与 `coreclr.dll`。
- 其余遗留不变：在线模型桥/DPAPI 未实现（设计见 `docs/upstream-config-import-design.md`）；语音模型仍需用户下载。


