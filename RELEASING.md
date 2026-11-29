# 发版说明

> **范围说明**：本仓库是上游 `tootxxg-crypto/TooDesktop` 的 Rust 重构分支。**上游没有 CI 自动发版**（由维护者手工打包发布）；下面介绍的 CI/发布流水线都是分叉后追加到本仓库的。

TooDesktop 以 Git 标签驱动发版：推送符合格式的版本标签后，GitHub Actions 自动完成检查、编译、打包与发布，产物为 Windows 便携版 zip。本仓库有两条发布线：

- **Rust 新栈**（主线）：`Release (egui)` 工作流，标签格式 `next-vX.Y.Z`，产出 Rust 版便携包。
- **Electron 旧栈**（对照/兼容）：`Release` 工作流，标签格式 `vX.Y.Z`，产出 Electron 版便携包。

两条线**部分共用**门禁：Rust 线跑 `cargo fmt --check` + `cargo test` + 三组件构建 + 包内容检查（含许可文件与版本一致性）；Electron 线才跑 `pnpm typecheck/test/audit`、`verify-release.mjs`、`.sha256` 与 `SHA256SUMS.txt`。

## 版本号规则

- **Rust 新栈**：标签 `next-vX.Y.Z`，需与 `package.json`、`apps/desktop-egui/Cargo.toml` 和 `apps/desktop-egui/Cargo.lock`（`too-desktop-egui` 条目）三处一致。
- **Electron 旧栈**：标签 `vX.Y.Z`（例如 `v0.1.0`），需与 `package.json` 的版本一致。
- **末位 Z 是小版本号**：日常迭代时递增，例如 `v0.1.0` → `v0.1.1`。
- **X.Y 是大版本号**：重大更新时进位，例如 `v0.1.1` → `v0.2.0`；X 为 0 时由 Y 起大版本作用，例如 `v0.9.3` → `v0.10.0` 表示一次大版本更新。
- 首个正式版本为 `v0.1.0`。
- 版本号与 `package.json` 的 `version` 字段保持一致（不含 `v` 前缀），发版前请手动同步。例如标签 `v0.1.0` 对应 `"version": "0.1.0"`。

## 发版流程

1. 将待发布的改动合并到默认分支，确保 CI 通过。
2. 手动同步版本号（见下）。
3. 打标签并推送。

**Rust 新栈**（主发布线）：

```bash
# 同步 package.json、apps/desktop-egui/Cargo.toml 与 Cargo.lock（too-desktop-egui）的 version
git tag next-v0.1.2
git push origin next-v0.1.2
```

**Electron 旧栈**（对照/兼容）：

```bash
# 同步 package.json 的 version
git tag v0.1.0
git push origin v0.1.0
```

4. GitHub Actions 自动完成：格式化检查 → 编译 → 打包 → 发布。

## 流水线说明

**Electron 线**推送标签后，`Release` 流水线按以下阶段依次执行（Rust 线见下一节「Rust 新栈发版」）：

| 阶段 | 内容 |
| --- | --- |
| format | 校验标签必须为 `vX.Y.Z`；格式化、类型/静态检查、依赖审计、版本一致性门禁 |
| build | 准备助手运行时后编译：Rust `cargo build --release`、应用 `pnpm build`；Node 测试、Rust 测试门禁 |
| package | 真实准备全部运行组件后打包 Windows 便携版 zip（内含 `resources/too-core/too-core.exe`）并生成 SHA-256 校验文件；发布预检、产物校验、发行产物校验门禁 |
| release | 创建 GitHub Release：标题为版本号，附 zip 与校验文件，发布说明自动生成；输出全流程总览（仅 Electron 线） |

- 上游阶段失败时，下游阶段依次跳过；release 阶段的发布步骤在上游未全部成功时自动跳过，整条流水线标记失败（release 阶段仍会输出「全流程总览」说明断在哪一步）。
- 标签不符合 `vX.Y.Z`（如 `v1.0`、`v1.0.0.1`）时流水线直接失败，不会产生 Release。
- 发布资产为 Windows 便携版 zip、同名 `.sha256` 校验文件与 `SHA256SUMS.txt`（仅 Electron 线；Rust 线目前只发布 zip）。
- 日常 push 与 PR 会运行 CI（质量门禁 + 编译），发版前请确保其通过。

## Rust 新栈发版（`next-vX.Y.Z`）

`Release (egui)` 工作流：标签校验（`next-vX.Y.Z`，且与 `package.json`、`apps/desktop-egui/Cargo.toml`、`Cargo.lock` 三处一致）→ `cargo fmt --check` → `cargo test` → 构建 `too-core` / `desktop-runtime` / egui 应用 → `scripts/package-egui.mjs` 组装便携包（含 `LICENSE`、`THIRD_PARTY.md`、`licenses/`）→ 包内容校验 → 上传产物并发布。发布正文为工作流内固定文案；本线暂不生成 `.sha256` 与 `SHA256SUMS.txt`。

## 质量门禁

每个阶段的末尾都会输出「门禁汇总」表格（写入 Actions 的 Step Summary），逐项以图标+文字显示结果；发布阶段额外输出「全流程总览」（format / build / package / release 四阶段各一行）。

**门禁显示约定**：✅ 通过 / ❌ 未通过 / ⚠️ 未覆盖（不拦截）/ ⚠️ 未提供（可选功能降级，不拦截）。任一**必需**门禁未通过时，汇总步骤以失败结束，整条流水线失败；⚠️ 项不拦截。真实运行组件（llama、语音引擎、桌面原生运行器、too-core、.NET 运行时、Lively、助手 Node、生图组件、vad/wake 语音小模型等）缺失时预检/校验门禁**如实失败**并列出缺失文件——宁可不发版，也不发缺件包；**可选素材与增强模型**（不开源素材、手工转换的记忆检索模型）缺失只降级提示，不拦截发布。

| 图标 | 门禁 | 说明 | 失败影响 |
| --- | --- | --- | --- |
| ✅ | 代码格式化 | `cargo fmt --check`（Electron 线：`native/too-core`；Rust 线：`apps/desktop-egui`） | 必需门禁，流水线失败 |
| ✅ | 类型/静态检查 | `pnpm typecheck`（仓库未引入格式化工具，以此作为 JS/TS 代码检查） | 必需门禁，流水线失败 |
| ✅ | Node 测试 | `pnpm test`（依赖 `pnpm agent:prepare` 与 `pnpm build` 的产物） | 必需门禁，流水线失败 |
| ✅ | Rust 测试 | `cargo test`（`native/too-core`） | 必需门禁，流水线失败 |
| ✅ | 依赖安全审计 | `pnpm audit --prod --audit-level=critical`：发布物不得含已知 critical 漏洞（已用 `pnpm-workspace.yaml` 的 overrides 固定 `proxy-addr` 修复版本） | 必需门禁，流水线失败 |
| ⚠️ | 高危/中危漏洞跟踪 | high / moderate 多为上游传递依赖引入（如 undici、MCP SDK），逐项列在 `pnpm audit` 输出中持续跟踪 | 不拦截，随上游修复升级 |
| ⚠️ | Rust 依赖审计 | `cargo audit` 需在 CI 额外安装才能运行，暂未覆盖 | 不拦截，待后续补上 |
| ✅ | 版本一致性 | 仅发版：Electron 线标签 `vX.Y.Z` 去掉 `v` 须等于 `package.json` 的 `version`；Rust 线 `next-vX.Y.Z` 须同时等于 `package.json`、`apps/desktop-egui/Cargo.toml` 与 `Cargo.lock` | 必需门禁，流水线失败 |
| ✅ | 发布预检 | 仅发版打包阶段：`release-preflight.mjs` 检查发行资源完整性（含 `resources/too-core/too-core.exe`） | 必需门禁，不产生 Release |
| ✅ | 产物校验 | 仅发版打包阶段：zip 存在且命名含版本号、内含 `resources/too-core/too-core.exe`、`.sha256` 与实际哈希一致 | 必需门禁，不产生 Release |
| ✅ | 发行产物校验 | 仅发版打包阶段：`verify-release.mjs` 解包逐项校验 zip 内容与组件架构（含 `resources/too-core/too-core.exe`） | 必需门禁，不产生 Release |
| ⚠️ | 可选素材与增强模型 | 不开源素材（图零零默认装扮图）与手工转换的记忆检索模型：提供则随包，缺失显示「⚠️ 未提供（可选功能降级）」 | 不拦截，对应功能降级 |


## 复审清单（发布前必查）

每次新栈发版前，由复审代理（DeepSeek-V4.1-Flash）按以下清单检查并在结论中逐项列出：

1. **文案脱敏（用户指定由复审统一检查）**：全仓受版本控制的文案（`README.md`、`RELEASING.md`、`THIRD_PARTY.md`、`docs/**`、发布正文、`使用说明`、UI 文案）**不得出现**：开发机绝对路径（用户目录；形如「盘符冒号加反斜杠」开头的仓库/构建/缓存/工具路径）、网络环境信息（服务器 IP、主机名、共享名、映射盘符）、本机安全软件名称；用户可见文案不得含占位符（`占位文本`）或开发残留。检查方式：对 tracked 文本文件做模式扫描 + 人工抽查发布正文与本版新增文案。
2. 版本与标签一致性（`package.json` + `apps/desktop-egui/Cargo.toml` + `Cargo.lock`）。
3. 测试/构建/像素门（`cargo fmt/check/test`、`--skia-card` 912、12 屏 SHA 不变）。
4. 许可文件随包（`LICENSE`、`THIRD_PARTY.md`、`licenses/`）。
5. 已知限制如实声明（未实现能力、未验证平台、未达成指标不得写成已达成）。

复审结论需包含「文案脱敏：通过/不通过（列出命中文件与行）」一项。



