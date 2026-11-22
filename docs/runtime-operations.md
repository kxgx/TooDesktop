# 本机运行与故障定位

以下命令都在仓库根目录运行。

已确认目标开发系统为 Windows 10 专业版 22H2（10.0.19045），不是假定的 Windows 11。Windows 原生壁纸行为须在该版本实际验证。

## 工具

`scripts/dev.cmd` 查找系统或此电脑已有的 Codex Node/pnpm/Git；Node 24.19 与 pnpm 11.19 为当前开发基线。PowerShell 的执行策略仅在该子进程设置，不修改用户全局策略。

```powershell
.\scripts\dev.cmd install
.\scripts\dev.cmd electron:install
.\scripts\dev.cmd typecheck
.\scripts\dev.cmd test
.\scripts\dev.cmd build
.\scripts\dev.cmd dev
```

脚本继承系统代理设置（只读 Windows 的代理开关）；本机服务走 NO_PROXY。安装期间需要互联网，已安装的本地模型推理不需要互联网。

## Qwen

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\download-runtime.ps1 ollama
.\scripts\dev.cmd model:pull
.\scripts\dev.cmd model:verify
.\scripts\dev.cmd model:profile
```

下载官方 Ollama ZIP，按 config/runtimes.json 中的 SHA-256 校验后解压。模型按官方标签拉取，实际 digest 写入本地证据。pull / verify 命令各自启动、结束本产品的 Ollama 进程，不能与已经占用 11435 端口的程序同时运行。

本次网络独立性检查使用仅对子进程生效的 HTTPS_PROXY=http://127.0.0.1:1，并通过真实 Node 执行 model.mjs verify 和 profile-model.mjs。普通 dev.cmd 会继承正常 Clash 代理，不能把普通运行自动记作该专项检查。

## MiniMax H3 视频生成

“AI 创作”使用 TooDesktop 自有的语义节点画布。ComfyUI 只作为后台生成引擎，界面和项目文件不暴露它的节点编号；引擎、共享权重和工作流包可以分别替换。基础免安装 ZIP 不携带 ComfyUI 或约 63.44 GB 的两种 H3 INT8 唯一权重，用户在应用中阅读并接受 MiniMax H3 社区许可后按模式安装。

```powershell
.\scripts\dev.cmd h3:runtime:status
.\scripts\dev.cmd h3:runtime:install
.\scripts\dev.cmd h3:model:status
.\scripts\dev.cmd h3:model:install
.\scripts\dev.cmd generation:check
```

运行时优先使用 ComfyUI 官方亚洲镜像，Python 包优先使用阿里云，H3 权重优先使用 ModelScope；下载写入 `.partial`，中断后重试会续传，并在启用前核对文件长度和 SHA-256。生成时只启动回环地址上的受管 ComfyUI，任务完成或取消后关闭。首尾帧使用 FL2VA，全参考使用 Ref2VA；两者在当前 24 GB RTX 5090 D v2 上均已完成真实有声视频验证。

## 数据

| 位置 | 内容 |
| --- | --- |
| .runtime/ollama | 已验证的 Ollama 运行器 |
| .runtime/ollama-home | Ollama 独立用户配置 |
| .runtime/models | 本地模型权重 |
| .runtime/openclaw-home、openclaw-state | 预留的独立 Agent 配置与状态 |
| .cache/downloads | 可续传的运行器归档 |
| .data/logs | 本产品开发日志 |
| .data/model-installed.json | 模型实际 digest、大小与验证时间 |
| .data/model-verification.json | 本机推理与工具调用测试结果 |
| .data/app/generation/engines | 开发版按需安装的 ComfyUI/Python/CUDA 引擎 |
| .data/app/generation/models | 开发版共享 H3 权重与校验收据 |
| .data/app/generation/packages | 当前安装的 H3 工作流包 |
| .data/app/generation/results | 已完成的本地生成结果 |

这些目录均不进入 Git。模型和运行器不能打入源代码提交。

## 常见问题

- 权重尚未就绪：查看 pull 输出，重新执行可使用已有下载；不要静默改用云模型。
- 本地端口已占用：确定是否有正在运行的模型验证进程，等其完成；不要杀死其他应用。
- 下载失败：保留分片，检查已授权的代理连通性；校验失败的归档不能执行。
- GPU 占用过高：先查看实际 /api/ps 和 nvidia-smi 结果，再调整上下文或安排模型卸载。
- H3 安装不可用：确认已在应用中接受当前许可，查看对应模式的逐文件状态；校验失败时保留 `.partial` 并重试，不手工伪造收据。
- H3 生成失败：从“运行与诊断”复制报告。报告包含生成任务阶段和受管 ComfyUI 日志；端口被其他服务占用时不会复用未知进程。
- 壁纸后端缺失：界面必须显示未就绪；不能把预览窗口当成桌面应用成功。
- 壁纸引擎超时或其他界面报错：打开右上角“运行状态”，点击“复制诊断信息”，直接粘贴给开发者。也可点击“打开日志目录”查看 `too-desktop.log` 与最近生成的 `diagnostic-latest.txt`。免安装版位于程序同级 `data/logs`，开发版位于 `.data/app/logs`。报告包含 Lively 最新日志和启动失败阶段，接口令牌与用户目录会被脱敏。

## 启动壁纸开发版

本机依赖和编译产物已准备好。双击项目根目录的 `TooDesktop.lnk` 或 `TooDesktop.cmd` 启动自己的管理界面；运行 `scripts/dev.cmd shortcut` 可重新生成带图标的本地快捷方式。关闭窗口后继续驻留托盘，托盘菜单可以重新打开或退出。退出会结束当前演出；最后成功选择的普通壁纸在下次启动恢复。

Lively 随 TooDesktop 后台启动，不显示主界面或托盘，也不单独开机启动。停止普通壁纸保留后台引擎，退出产品时使用上游公开命令关闭引擎及其播放器。开发脚本可用 `electron.exe <项目路径> --quit` 请求正在运行的产品正常退出；没有产品进程时该参数直接结束，不启动界面。

Lively 2.2.1.0 的 `runtimeconfig.json` 要求 .NET 9 基础框架和 Windows Desktop 框架。开发和免安装包都使用 `.runtime/dotnet` 对应的随包副本，不读取目标电脑的全局 .NET。准备环境时分别运行 `download-runtime.ps1 dotnet` 与 `download-runtime.ps1 dotnet-desktop`；两个微软官方 ZIP 使用 `config/runtimes.json` 中锁定的 SHA-512 校验。日志中的 `runtime.bundled` 与三项版本用于确认实际运行路径。

后台设置写入前必须确认配置归属。开发版继续使用已迁移的 `%LOCALAPPDATA%\Lively Wallpaper`。免安装版先检查其他 Lively 进程；已有独立配置会临时改名为 `.too-desktop-held`，固定入口随后联接到程序旁 `data/lively`，关闭引擎后删除联接并恢复原目录。`too-desktop-profile-lease.json` 记录交换，支持中断后恢复；来源不明的保留目录和其他目标均报冲突。`too-desktop-owner.json` 记录 TooDesktop 配置归属，首次修改前保存 `too-desktop-settings-backup.json`。

壁纸库导入素材后点击“应用到桌面”。勾选素材卡片的“轮播”，再选择间隔；至少需要两个素材。编辑器选择视频，添加桌面动作，拖动标记或修改秒数，保存草稿后发布；从“触发壁纸”页面执行正式演出。

首次启动提供“桌面清场 · 机制样例”，使用明确标注的程序化视频，时长 6 秒。可先进入编辑器预览，或从触发壁纸页正式演出。这个样例证明媒体和动作的编排机制，不是最终人物或 AI 生成内容。

新增“图标落幕 · 动作样例”：0 秒显示桌面，0.2 秒显示图标，1.2 秒从上到下依次翻滚掉落，3.8 秒隐藏图标，4.3 秒显示回来，5 秒恢复窗口，6 秒结束。升级会添加独立样例，不覆盖已有发布内容。使用 `--editor` 启动参数可直接打开动画样例编辑器。

演出视频位于真实桌面壁纸层，普通应用窗口可以遮挡它；样例在第 1 秒执行“显示桌面”，收起当前窗口后露出演出，第 2.4 秒隐藏图标，结束时恢复窗口和图标。演出窗口关闭后显示原来的普通壁纸。无需显示桌面动作的演出会持续在应用窗口后面播放。

编辑器通过只读 Shell 接口获取真实图标布局，预览不执行桌面动作。正式演出重新读取布局，不需要管理员权限。

图标掉落：在“演出编辑器”左侧添加“图标掉落”，选中片段，在右侧选择风格、顺序、单个时长、间隔、方向与幅度，并用“掉出画面 / 落在底部”选择结束状态。“框选区域”后在预览画面拖出矩形；可以在主屏/全部屏幕视图间切换。未选中的图标保持原位；“落在底部”会按每块屏幕的工作区避开任务栏并自然堆叠，“显示桌面图标”让它们回到原位。“显示桌面”收起窗口，“恢复窗口”让这些窗口在演出中返回。最终总是恢复原始状态。

时间线按视频、窗口、图标显隐、图标动画分轨；拖动片段改时间，拖动动画右边缘改时长，缩放菜单调整时间线比例。支持撤销重做、复制、删除、保存和不可变发布。超出时间线的动画不能发布；正式触发也会依据当前图标数量重新检查。动作最多 64 个，图标最多 512 个。

正式演出期间光标自由移动，只拦截桌面的点击、拖拽、滚动与键盘操作。应用窗口和任务栏继续可用，Ctrl+Alt+Esc 取消。正常上限 30 秒，保留故障守护。

```powershell
.\scripts\dev.cmd native:build
.\scripts\dev.cmd native:test
.\scripts\dev.cmd native:verify
.\scripts\dev.cmd smoke
```

`native:restore-verify` 会短暂隐藏再恢复桌面图标；`wallpaper:verify` 会临时应用并关闭样例壁纸，并短暂收起/恢复窗口以验证实际播放。两者保持键鼠可用，用于显式桌面验证。`native:verify` 同时覆盖标准输入与不提权命名管道，不弹 UAC。

`engine:verify` 检查后台启动、实际出图、没有上游界面/托盘和退出清理；先退出 TooDesktop 再执行。`engine:verify`、`wallpaper:verify`、`smoke` 操作同一个实际桌面与引擎，必须顺序运行。原版 UI 文件仍在运行时目录，正常产品流程不会启动它，不能称为已剥离 UI 的发行版。

原生工具链为 Rust 1.98.0、x86_64-pc-windows-gnullvm、rust-mingw、rust-lld。`native:build` 将官方工具链的 libunwind.dll 复制到运行器旁，避免离开编译工具链 PATH 后不能启动。新机器先运行 download-runtime.ps1 rustup 与 setup-native.ps1。普通运行无需 Rust 工具链进入全局 PATH。

`.data/app` 包含开发版 TooDesktop SQLite、复制的素材、缩略图、Electron 用户数据及 local-api.json。免安装版在 `TooDesktop.exe` 同级创建 `data`，包含相同内容以及 `lively`；备份或迁移时复制整个 TooDesktop 目录。Lively 的 `%LOCALAPPDATA%` 固定入口只作为运行期间的目录联接，不保存实际数据。接口说明见 local-api.md。

Windows 免安装包的构建见仓库根目录 README。开源版没有自动更新。

本机主屏在 Lively 中为编号 1。复制、跨屏、分屏独立以及从多屏切回单屏已在两块真实显示器上验证；任意数量和特殊排列仍需在对应设备复验。测试免安装包和便携更新代码已完成结构验证，但尚未连接永久更新源。
