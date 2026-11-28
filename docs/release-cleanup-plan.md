# 发版前「测试用文件」清理清单（待确认）

用户要求：**全部工作完成后，把测试用的所有文件从远程仓库移除后再发版**。
本清单把候选分成 4 类；标注「建议」的是推荐动作，最终范围以你的确认（或按建议执行）为准。
注：从仓库移除不会抹掉 git 历史——历史提交仍可追溯，归档也可另存分支/Release 附件。

## A. 实验性 spike crate —— 建议：移除

| 路径 | 内容 | 体积 |
|---|---|---|
| `native/media-spike/` | 媒体面可行性实验（MF vs ffmpeg、证据/样本/工具） | 202 文件 / **5.79 MB** |
| `native/text-spike/` | 文字归零实验（DirectWrite+LUT 标定） | 19 文件 / 0.26 MB |

理由：纯实验代码，不参与产品构建与发布；结论已沉淀在 `docs/media-ffmpeg-report.md` / `docs/pixel-baseline.md`。

## B. 验证参考图与证据 —— 建议：移除（可选归档）

| 路径 | 内容 | 体积 |
|---|---|---|
| `docs/pixel-ref/` | 10 屏的 Electron 参考图 + 各屏对比报告 | 27 文件 / **1.46 MB** |
| `docs/media-evidence/` | 媒体/覆盖层实测截图与日志 | 19 文件 / 2.88 MB |

理由：像素验收的一次性基线；代码编译与测试**不依赖**它们（已核查：无运行时引用）。若希望保留证据，可归档到独立分支或 Release 附件。

## C. 采集/分析工具 —— 建议：移除（或移到 `docs/dev-tools/` 归档）

| 路径 | 内容 | 体积 |
|---|---|---|
| `apps/desktop-egui/tools/` | CDP 采集、pxdiff 分析、字体构建等 86 个脚本 | 0.38 MB |

理由：开发期工具，产品构建不用；若后续还要复刻新屏，建议归档而非直接删除。

## D. 自动化测试代码 —— 建议：**保留**（需你决定）

| 路径 | 内容 | 体积 |
|---|---|---|
| `apps/desktop-egui/tests/` | 6 个集成测试（ffmpeg/资产/SMB/覆盖层等，`#[ignore]`） | 0.61 MB |

理由：这是 CI `egui` 作业的「真实链路测试」（`cargo test --include-ignored`），是发版质量门禁的一部分；删掉会削弱 CI。若你坚持「所有测试文件都不进仓库」，需要同步删除 CI 里对应步骤（不建议）。

## E. 开发/验收文档 —— 建议：保留（不算测试文件）

`docs/skia-canvas-report.md`、`docs/skia-screen-migration-guide.md`、`docs/pixel-baseline.md`、`docs/p1~p5 各阶段 report`、`docs/portability-inventory.md`、`docs/portability-egui-draft.md`、`docs/arm64-verification.md`、`docs/rust-port-plan.md`。
理由：这些是交付文档（复刻方法论、兼容性证据、可移植性矩阵），不是测试数据；保留有助于维护。

## F. 必须保留（产品资产）

`apps/desktop-egui/assets/`（字体/图标/衣橱与 RPS 位图/品牌图）、`docs/theme.json`、`docs/ui-spec.md`、`config/*`、`resources/branding/*`、`native/{too-core,launcher,desktop-runtime,voice-engine}`、`apps/desktop-egui/src/`。

## G. 生成产物（已在 .gitignore，无需提交）

`target/`、`target-*/`、`out/`、`.data/`、`.cache/`。

## 执行方式（确认后）

```powershell
git rm -r --cached native/media-spike native/text-spike   # + A 中确认移除的目录
git rm -r --cached docs/pixel-ref docs/media-evidence      # + B
git rm -r --cached apps/desktop-egui/tools                 # + C
# 本地文件保留（--cached），提交后 .gitignore 追加同名规则
```

—— 若确认「按建议执行」，我将执行 A+B+C 并保留 D/E/F；如需全部移除（含测试与文档），请明示。
