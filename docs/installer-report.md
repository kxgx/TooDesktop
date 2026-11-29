# Windows 安装器实现报告（0.1.8）

状态：0.1.8 已完成复审 P1 修复——安装改为 staging→commit 事务（失败回滚并保留
`<install>\data`）、卸载改为先删文件后删快捷方式/注册项并跳过 junction/reparse、
`--cleanup` 支持重试、截图改用演示路径且版本文字为 0.1.8。`cargo fmt/check/build`
与库单测（77 passed）通过；受本机会话安全策略限制，快捷方式保存与 HKCU 写入的
真实落盘仍未能在本机完成（见「实测记录」/§9），逻辑路径由注入假实现的单测覆盖。
0.1.8 的 Setup 工件已由 lead 用 0.1.8 payload 重建并校验（体积/版本/嵌入标记/哈希见 §8）。

## 1. 交付物

| 产物 | 说明 |
| --- | --- |
| `apps/installer/`（新 crate） | `too-desktop-installer`（安装器）与 `too-desktop-uninstall`（卸载器）两个 bin，以及可测试的库 |
| `dist-egui/TooDesktop-Setup-<version>-x64.exe` | 内嵌便携包 payload 的单文件安装器 |
| `scripts/package-egui.mjs` | 便携 zip → 卸载器 → 内嵌 payload 的安装器构建、体积/标记校验 |
| `.github/workflows/release-egui.yml` | 版本一致性、缓存、安装器测试/构建/校验/发布资产 |
| `docs/installer-shots/setup-*.png` | 五页离屏截图（950×650，125% DPI） |
| `docs/installer-report.md` | 本报告 |

## 2. 风格一致性（复用主程序）

安装器**不复制**主题/绘制代码，直接依赖 `apps/desktop-egui`：

- 主题令牌：编译期 `include_str!("docs/theme.json")`，用主程序
  `theme::Theme::from_json_str`（design-token 适配）解析；单测逐值核对
  `background/shell #141416`、`panel #242427`、`field #29292d`、`primaryBg #f08aa8`、
  `line #303034`、`text #ededf0`、`focus #7ecef4`、`errorText #f2b09a` 等。
- 绘制：所有页面用 `skia_painter::Painter`（与主程序同一 `Painter`/DPI/文字整形），
  窗口帧通过 `SkiaHost::full_window()` 的 `PaintCallback` 挂到 eframe 的 glow 上下文；
  `--setup-shot` 用 `SkiaGpu` 离屏渲染同一份 `draw_page`，因此截图就是窗口内容。
- 字体：Skia 文本使用主程序 `skia_painter::fonts`（TooDesktopSans 400/500/550/600/650
  + 运行时系统字标）；卸载器的 egui 控件另行内嵌同一份 400/600 woff2。
- 图标：`embed-resource` 复用现有 `apps/desktop-egui/icon.rc`（同一个
  `resources/branding/TooDesktop.ico`）；页面 header 用同一个 `icon-256.png` 解码。
- 布局：760×520，深色背景、16px 圆角卡片、强调色主按钮、细线分隔与左侧步骤栏。

### 页面截图

| 页面 | 截图 |
| --- | --- |
| 欢迎 | ![欢迎](installer-shots/setup-welcome.png) |
| 安装位置 | ![安装位置](installer-shots/setup-path.png) |
| 安装选项 | ![安装选项](installer-shots/setup-options.png) |
| 进度 | ![进度](installer-shots/setup-progress.png) |
| 完成 | ![完成](installer-shots/setup-done.png) |

`--setup-shot` 输出同时打印三个采样点；五页均为：

```text
welcome/path/progress/done  bg=141416 card=242427 accent=f08aa8
options                     bg=141416 card=242427 accent=f088a4
```

（`options` 的主按钮中心采样点落在中文文案的抗锯齿边缘，故通道值略低；
主题令牌断言 `palette_matches_theme_tokens` 仍逐值等于 `#f08aa8`。）

与 `docs/theme.json` 深色令牌逐字节一致（hex → sRGB）。截图由本地构建的 0.1.8
release 安装器执行 `--setup-shot docs/installer-shots --setup-shot-dir C:\Apps\TooDesktop`
生成（离屏渲染不需要 payload；正式 Setup 重建后同样可用）；
页面上的安装路径固定使用演示路径 `C:\Apps\TooDesktop`（可用
`--setup-shot-dir <path>` 或环境变量 `TOO_INSTALLER_DEMO_DIR` 覆盖，仅影响离屏
截图/演示，不改变真实默认安装目录），版本文字为 **0.1.8**，不包含真实用户名或本机路径。

## 3. Payload 嵌入与清单校验

- `build.rs` 读取 `TOO_INSTALLER_PAYLOAD=<zip>`，复制到 `OUT_DIR/payload.zip`；
  `include_bytes!` 进安装器。未设置时写入 0 字节占位，运行期在欢迎页/静默模式提示
  「安装包不完整」，不会崩溃。
- `TOO_INSTALLER_UNINSTALLER_EXE` 同理嵌入卸载器 exe（由打包脚本先构建）。
- `payload::inspect` 校验（`package-manifest.json`）：
  - 版本必须等于安装器 `CARGO_PKG_VERSION`；
  - 名称必须为 `TooDesktop-Portable-<version>-x64`；
  - 每个具体文件存在且字节数一致；
  - 目录聚合项（`files` 字段）文件数与 zip 实际一致；
  - 总文件数 = 清单文件数 + `package-manifest.json` + `使用说明.txt` + `licenses/` 数量；
  - 必需组件齐全（主程序 / too-core / 运行器 / ffmpeg / Node / 语音 / 主题 / 许可）；
  - 拒绝 `..`、盘符、绝对路径、Windows 非法字符、重复文件。
- 自动剥掉 `TooDesktop-Portable-<ver>-x64/` 顶层目录（也兼容无顶层目录的 zip）。
- 解压时跳过 `data/`，覆盖安装保留 `<install>\data`。

## 4. 安装副作用

- **事务顺序（0.1.8）**：payload 解压到目标旁的 `.tds-staging-<pid>-<n>`，卸载器也写入
  暂存目录；快捷方式与卸载注册项在提交前创建；全部成功后同一卷内 `rename`
  暂存目录为最终目录。覆盖安装先把旧目录整体改名为 `.tds-old-<pid>-<n>`、再把
  `data/` 迁入新目录；任一步失败按逆序回滚并恢复旧目录/`data`（详见 §10）。
- 快捷方式：`IShellLinkW` + `IPersistFile` COM（不使用 PowerShell）。桌面/开始菜单
  都走已知文件夹（`SHGetKnownFolderPath`，失败回退 `%USERPROFILE%\Desktop` /
  `%APPDATA%\...\Programs`），目标 `<install>\TooDesktop.exe`，工作目录与图标同 exe。
  - 0.1.8：单个快捷方式创建失败会清理该次失败残留，并降级为**明确的部分状态**
    （`InstallReport::partial_state`，GUI 完成页/静默输出均展示），不再只记 warning；
    卸载注册项写入失败则回滚整个安装。
- 卸载注册项：`HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\TooDesktop`，
  写入 DisplayName/DisplayVersion/DisplayIcon/InstallLocation/UninstallString/
  QuietUninstallString/Publisher/EstimatedSize/InstallDate/NoModify/NoRepair。
- 卸载器：同 crate 第二 bin `too-desktop-uninstall.exe`，安装时写入 `<install>`；
  GUI 为 560×400 的小型 egui 确认页（保留/删除 data 复选框）。
  - 默认保留 `<install>\data`；`--delete-data` 删除；
  - 运行中实例检查（命名互斥体 + 进程兜底）；
  - **先删文件后删快捷方式/注册项**；文件删除失败时注册项仍在，可修复后重试；
  - 删除自身 exe：复制到 `%TEMP%`，以 `--cleanup` 子进程等待父进程退出后删除剩余文件，
    失败会短延迟重试 3 次；仍失败则保留临时副本，可重新运行其 `--cleanup` 命令，
    并 `MoveFileExW(MOVEFILE_DELAY_UNTIL_REBOOT)` 安排临时副本重启删除。
- 运行中检测：优先 `CreateMutexW("Local\TooDesktop.SingleInstance.v1")`
  （与主程序同名），再枚举 `TooDesktop.exe`；无法确认（如互斥体 ACL 拒绝）按运行中处理。
- 静默：`--silent`/`/S`、`--dir <path>`/`/D=<path>`，退出码
  `0 成功 / 2 安装包不完整 / 3 正在运行 / 4 路径不可用 / 5 安装失败`；
  静默默认创建两种快捷方式、不自动启动，`--launch` 可显式启动。快捷方式部分失败时
  仍以 0 退出，但输出「部分完成」；安装失败的最后一行错误包含回滚结果与可重试提示。

## 5. 打包与 CI

`scripts/package-egui.mjs` 默认在便携 zip 后：

1. `cargo build --release --bin too-desktop-uninstall`（apps/installer）；
2. 以便携 zip 为 `TOO_INSTALLER_PAYLOAD`、卸载器 exe 为
   `TOO_INSTALLER_UNINSTALLER_EXE`，`cargo build --release --bin too-desktop-installer`；
3. 复制为 `dist-egui/TooDesktop-Setup-0.1.8-x64.exe`；
4. 校验 Setup 体积 ≥ payload，并搜索嵌入标记
   `TOODESKTOP-INSTALLER-V0.1.8` / `TOODESKTOP-SETUP-PAYLOAD-V0.1.8`。

本轮回滚改造**不改变** `package-egui.mjs` 的 Setup 产物行为（staging/backup 只是运行时
在安装目标旁创建的临时目录；打包脚本无需改动）。0.1.8 Setup 由 lead 用 0.1.8 payload
重新构建，体积/版本/标记数据见 §8。

`release-egui.yml` 新增：安装器版本（Cargo.toml/Cargo.lock）一致性检查、`apps/installer`
缓存、`cargo fmt --check`、`cargo test --lib`、安装器构建、payload 大小/标记/文件版本校验，
并把 `dist-egui/*.exe` 与便携 zip 一起上传/发布。

## 6. 测试

- `cargo test --lib`：**77 passed / 0 failed**（0.1.8 复审修复后实测）。
- 覆盖：参数解析（含顺序无关的截图页参数、`--setup-shot-dir`、静默 `/S`、`/D=`）、
  路径规则（绝对路径、盘根、`..`、Windows 子树、系统目录、长度、可写探测注入）、
  payload 清单（版本/文件数/大小/不安全路径/顶层目录剥离/解压跳过 data）、快捷方式与
  卸载注册表计划（假实现）、静默配置、安装全流程（假实现 + 临时目录）、卸载保留/删除 data、
  运行中拦截、页面布局命中区、主题令牌逐值核对、字体解码。
- 0.1.8 新增回滚/加固用例（均默认不 spawn 安装器/卸载器、不写真实 HKCU）：
  - `extract_failure_leaves_no_residue`：注入解压写失败 → 安装目录未创建、无暂存残留；
  - `uninstaller_write_failure_rolls_back_staging`：注入卸载器写入失败 → 回滚暂存目录；
  - `registry_failure_rolls_back_shortcuts_and_preserves_data`：注册表失败 → 删除本次
    快捷方式、原文件与 `data/` 不变；
  - `registry_failure_keeps_preexisting_uninstall_entry`：覆盖安装失败不删除旧卸载键；
  - `rollback_cleanup_failure_is_reported_in_error`：回滚中快捷方式删除失败 → 错误含
    「回滚未完成」与残留项，不掩盖清理失败；
  - `overwrite_commit_failure_restores_original_tree`：覆盖安装提交 rename 失败 →
    旧程序文件与 `data/` 原状恢复，暂存/备份目录不残留；
  - `repeated_install_preserves_data_and_leaves_no_temp_dirs`：连续两次覆盖安装确定性；
  - `backup_cleanup_failure_is_reported_not_masked`：备份目录清理失败如实告警；
  - `fs::tests::remove_tree_skips_nested_junction_without_deleting_outside` /
    `remove_tree_rejects_reparse_root_and_does_not_touch_target`：junction/reparse
    不递归、不越界；`uninstall_refuses_reparse_root_without_touching_target` 同边界；
  - `uninstall_file_removal_failure_keeps_registry_and_shortcuts`：删除文件失败时
    快捷方式与卸载注册项均保留；
  - `cleanup_retry_*`：`--cleanup` 自删除失败重试/耗尽上报；
  - `demo_snapshots_do_not_contain_real_user_paths`：截图参数使用演示路径、版本来自
    crate `0.1.8`，不含真实 `Users\`/`AppData\Local\Programs` 路径。
- 测试默认不 spawn 进程、不写真实注册表；文件测试使用 `apps/installer/target/test-tmp`
  （本机安全策略拒绝未签名测试进程写 `%TEMP%`，已按任务要求不绕过）。
  仅 junction 测试用 `mklink /J`（或未提权符号链接）构造重解析点；不启动安装器/卸载器进程。

## 7. 实测记录

### 7.1 构建与格式（0.1.8 复审修复后）

```text
cargo fmt --check                     PASS（apps/installer）
cargo check --release --all-targets   PASS（冷缓存 50.72s；最终复跑 PASS）
cargo build --release                 PASS（最终复跑 PASS）
cargo test --lib                      77 passed / 0 failed（2.22s）
```

本机仓库路径含非 ASCII 字符，MSVC 直接构建 `libsqlite3-sys` 会报
`D8050`（`cl.exe` 无法写调试记录）。因此上述命令通过
`CARGO_TARGET_DIR=C:\...\td-installer-target`（纯 ASCII）执行；同时把
`SKIA_BINARIES_URL` 指向本机已有的 `skia-binaries-*.tar.gz` 缓存（默认 curl
下载在本机非 ASCII 路径下同样失败）。这只是工具链/依赖缓存路径处理，未绕过安全策略、
未修改代码或工作流。`cargo test --lib` 与 check/build 均不设置 payload 环境变量
（CI 同样）；带完整 payload 的 0.1.8 Setup 已由 lead 重建（见 §8）。

### 7.2 窗口与截图

7.3–7.5 为 0.1.7 历史实测记录；7.2 的窗口观察亦为 0.1.7，0.1.8 截图已用演示路径重新生成（见下）。

- debug 构建启动安装器 GUI，`MainWindowTitle = "TooDesktop 安装程序"`，进程未退出
  （eframe + Skia 整窗绘制初始化成功）；随后关闭。
- release 355 MB Setup 直接运行被本机安全扫描长时间挂起（未出现窗口/进程，属环境限制）；
  但同一 Setup 的 `--setup-shot` 成功执行，证明 release 可执行文件能启动、解析参数、
  初始化 Skia 并写出五页 PNG。
- **0.1.8 截图重生成**：`target/release/too-desktop-installer.exe --setup-shot
  docs/installer-shots --setup-shot-dir C:\Apps\TooDesktop` 输出五页 950×650 PNG；
  页面版本文字为 `0.1.8`，安装路径显示 `C:\Apps\TooDesktop`。渲染参数由
  `demo_snapshots_do_not_contain_real_user_paths` 断言不含真实 `Users\` /
  `AppData\Local\Programs` 路径，并人工复核 `setup-path.png` / `setup-done.png`。
- 五页截图采样见 §2。

### 7.3 静默安装（0.1.7 历史：最终 release Setup / 完整 payload）

在本机把 setup 安装到仓库 `out/Final3-Install`（本机安全策略拒绝未签名子进程写 `%TEMP%`）：

- payload 清单校验（0.1.7 / 10,588 清单文件 / licenses 47 份）通过；
- 完整解压 740+ MB 到目标目录，写出卸载器，进度推进到 100%；
- 桌面/开始菜单快捷方式 `IPersistFile::Save` 返回 `0x80070005 拒绝访问`；
- HKCU 注册表 `RegCreateKeyExW` 返回 `Win32 5 拒绝访问`；
- 因此静默安装以退出码 5 结束。**这不是代码逻辑错误**：PowerShell 直接写 HKCU 成功，
  说明是本机对未签名子进程的写入拦截（任务允许，不绕过/不加白）。
- 装入后目录内文件数与 payload 清单一致（`resources/ffmpeg/ffmpeg.exe` 222,248,960 字节、
  `resources/agent/node_modules/.../pi-coding-agent/package.json`、卸载器均存在）。

### 7.4 卸载（0.1.7 历史）

安装器在注册表失败前已写出 `<install>` 全部文件与卸载器；随后用 release 卸载器
（`apps/installer/target/release/too-desktop-uninstall.exe`）指向该目录执行：

```text
[uninstall] 卸载完成：删除 10640 个文件 / 764 MB · 快捷方式 0 个 · 注册表 已删除 · data 已保留
top data kept=True app_gone=True uninstaller_gone=True resources_gone=True
```

（首次完整实测发现卸载器把依赖包内部的 `.../data/` 也当成用户数据保留，已修复为
“仅安装根目录 `<install>\data` 保留”，并新增
`only_top_level_data_is_preserved` 回归测试；上表为修复后复测结果。）

（本机安全策略拦截“由未签名安装器写出的卸载器”的再次执行，直接运行会挂起；
因此卸载实测使用同一次构建的 release 卸载器，逻辑/二进制完全相同。）
另一次小 payload 测试中 `--delete-data` 分支通过：删除 14 个文件后目录移除。

### 7.5 运行中检测（0.1.7 历史）

PowerShell 创建同名命名互斥体后执行静默安装：

```text
[installer] TooDesktop 正在运行（命名互斥体 Local\TooDesktop.SingleInstance.v1），请先退出后再安装
installer exit=3
dir created=False
```

### 7.6 体积 / 标记 / 版本

见 §8。

## 8. 最终产物（0.1.8 重建并校验）

| 产物 | 字节 | 说明 |
| --- | ---: | --- |
| `TooDesktop-Portable-0.1.8-x64.zip`（payload） | **314,892,950 B（300.3 MiB）**，10,767 条目，解压 743.2 MiB | SHA-256 `5A7FE35CB5B2FC9C3A4B2E3851D5685B62ACA78AE5BDC02AD7BFC8130A5401C4`；manifest 0.1.8 |
| `TooDesktop-Setup-0.1.8-x64.exe` | **372,369,920 B（355.1 MiB）** | SHA-256 `B9C70951826DE590EA7D2A3A1E3FD59D03BF21D7F21D23DF7350888DE40E8E74`；ProductVersion/FileVersion 0.1.8；三处嵌入标记校验通过 |
| `too-desktop-uninstall.exe`（release） | **21,933,056 B（20.9 MiB）** | 0.1.8 安装器构建输入 |

- **0.1.7 历史参考**（仅作对比，不是 0.1.8 数据）：payload 314,892,167 B（300.3 MiB）、
  Setup 372,277,248 B（355.0 MiB）、卸载器 21,910,016 B（20.9 MiB）；Setup
  ≥ payload（+57,385,081 B）。
- 0.1.8 重建后应逐项校验：`VersionInfo` 为 `ProductName=TooDesktop`、
  `ProductVersion=0.1.8`、`FileVersion=0.1.8`、`FileDescription=TooDesktop Setup`、
  `OriginalFilename=TooDesktop-Setup.exe`；嵌入标记
  `TOODESKTOP-INSTALLER-V0.1.8` / `TOODESKTOP-SETUP-PAYLOAD-V0.1.8` /
  `TOODESKTOP-UNINSTALLER-V0.1.8`；`--version` 显示实际 payload/卸载器字节数；
  `package-egui.mjs` 的体积/标记校验通过。
- 本轮只改 `apps/installer/` 与 docs，未改 `package-egui.mjs`，未在本机重建 Setup
  （本机安全策略会拦截未签名 Setup 的完整 payload 构建/运行；由 lead 在正常环境重建）。

## 9. 遗留与限制

- 安装器未签名：SmartScreen 可能提示；Authenticode 不在本任务范围。
- 真实快捷方式/注册表落盘受本机安全策略拦截，未能在本机完成端到端验收；代码路径已用
  假实现测试，且 COM/Reg 调用本身已执行到系统 API（错误为拒绝访问）。
- 进程被强杀（非正常错误返回）时，目标旁可能残留 `.tds-staging-*/` 或 `.tds-old-*/`
  临时目录；最终安装目录与 `<install>\data` 不会因此处于半安装状态，残留可手动删除。
  正常错误路径会清理暂存目录；备份目录清理失败会写入安装报告告警。
- 快捷方式创建失败属于明确的部分状态：安装继续（程序文件与卸载信息可用），失败的
  快捷方式残留会尝试清理，GUI 完成页/静默输出展示 `partial_state`；不会静默只记 warning。
  覆盖安装前已存在的 `.lnk` 若被本次创建覆盖、随后安装失败，回滚只删除本次创建的
  快捷方式，不还原旧 `.lnk` 内容（下次重试安装会重新创建）。
- 覆盖安装失败回滚时，若安装前已有卸载注册项，会保留该键（避免删除旧版本的卸载入口）；
  但本次写入失败前可能已部分更新其值，回滚不还原旧值。全新安装失败则删除本次写入的键。
- 若覆盖安装提交阶段 `data/` 无法迁回备份目录，回滚会保留暂存目录并在错误信息中给出
  路径，绝不删除可能含用户数据的目录；用户需手动移回。
- 卸载器自删除依赖 `--cleanup` 子进程；`run_cleanup` 会重试 3 次，仍失败则保留
  `%TEMP%\TooDesktop-uninstall-<pid>.exe` 以便重新运行其 `--cleanup`；若进程被强杀，
  仍可能残留 `<install>\too-desktop-uninstall.exe`。
- 卸载文件删除失败时注册项/快捷方式保留；若卸载注册项删除失败且卸载器仍在安装目录内，
  会跳过自删除以保留重试入口。若卸载器从安装目录外运行，文件已删除后注册项删除失败
  只能告警（无法保留原卸载器）。
- 卸载器 GUI 启动与 `--cleanup` 子进程未能在本机端到端实测（安全策略拦截“由未签名安装器
  写出的新 exe”启动）；卸载文件/数据保留由同一 release 卸载器直跑验证。
- 未实现自动更新、ARM64 安装器、卸载时保留自定义数据目录（仅保留 `<install>\data`）。
- 「安装完成后启动」只做了代码路径与 UI 选项；为避免干扰本机，实测未在安装结束后启动
  主程序。完整 payload 内包含真实 `TooDesktop.exe`（42.75 MB），启动逻辑未做端到端实测。
- 截图使用离屏渲染参数断言 + 人工复核；本机未安装 OCR 工具，未对 PNG 像素做 OCR。

## 10. 复审 P1 修复（0.1.8）：事务式安装、卸载加固与截图脱敏

### 10.1 安装事务（staging → commit）

正常顺序：

1. 预检：运行中实例、路径结构/可写性、payload 清单、现有卸载键是否存在；
2. 在目标父目录创建 `.tds-staging-<pid>-<n>`，payload 解压到暂存目录（仍跳过 `data/`）；
3. 卸载器写入暂存目录，并确认 `TooDesktop.exe` / 卸载器确实存在；
4. 创建快捷方式（提交前）；失败则清理该次失败残留并记录 `partial_state`，安装继续；
5. 写 HKCU 卸载注册项（提交前）；
6. 提交：覆盖安装时旧目录 → `.tds-old-<pid>-<n>`，顶层 `data/` → 新目录，
   暂存目录 → 最终目录（同一卷 `rename`）；
7. 提交成功后才删除旧版本备份目录；删除失败写入报告告警，不谎报干净。

失败回滚矩阵：

| 失败点 | 回滚动作 | 目标目录/data |
| --- | --- | --- |
| 解压/卸载器写入/提交前校验 | 删除暂存目录 | 未创建/未改动；`data` 原样保留 |
| 快捷方式创建 | 清理失败快捷方式残留；已成功快捷方式保留；`partial_state` 明确记录 | 继续安装 |
| 卸载注册项写入 | 删除本次创建的快捷方式；若安装前无卸载键则删除本次写入键（有旧键则保留）；删除暂存目录 | 未改动；`data` 原样保留 |
| 覆盖安装提交 rename/`data` 迁移 | `data` 迁回旧目录 → 旧目录恢复 → 删除暂存目录；再删本次快捷方式/注册项 | 恢复原状；`data` 保留 |
| 旧版本备份目录清理 | 安装成功，报告 warning（含残留路径） | 新安装目录正常；备份可手动删 |

- `data` 只识别安装根目录的 `<install>\data`；payload 内依赖包自己的 `data/` 不参与保留。
- `data` 通过同卷 `rename` 迁移；若回滚时无法迁回，**保留暂存目录**并在错误中给出路径，
  绝不删除可能仍含用户数据的目录。
- 回滚结果写入错误信息：成功时附「已回滚…（可重试）」；清理失败时附「回滚未完成…
  请手动清理后重试」，不掩盖残留。`InstallError::retryable()` 标记文件/注册表类错误
  可在回滚后重试。
- 快捷方式创建失败不再只是 warning：`InstallReport::partial_state` 在 GUI 完成页与
  静默输出中展示，提示程序文件/卸载信息已就绪、可重跑安装器创建快捷方式。

相关文件：`src/install.rs`（事务/回滚）、`src/fs.rs`（可注入文件层与安全递归删除）、
`src/payload.rs`（`extract_with`）、`src/test_support.rs`（`FakeFs` 故障注入）。

### 10.2 卸载加固

- **顺序改为先删文件，再删快捷方式/注册项**：文件删除失败（占用/权限）时卸载注册项
  仍指向安装目录内的卸载器，用户修复后可重试；错误信息明确「快捷方式与卸载注册信息已保留」。
- `src/fs.rs::remove_tree` 遍历使用 `symlink_metadata` 的 `FILE_ATTRIBUTE_REPARSE_POINT`
  检测 junction/符号链接/reparse point：只删除链接本身，不递归目标；安装目录根自身是
  链接时直接拒绝（`UninstallError::ReparsePoint`，退出码 4），防止删除安装目录外的内容。
- 目录项排序遍历，重复运行/测试确定性；根目录删除失败会记录，错误消息带已删除
  文件数/字节数，文件删除错误不会被后续空目录删除掩盖。
- 注册项删除失败：若卸载器仍在安装目录内（`needs_cleanup`），跳过自删除 cleanup 以保留
  卸载入口，并输出告警；其余情况如实告警 `registry_removed=false`。
- `--cleanup` 自删除：删除失败短暂延迟重试 3 次；仍失败时**不**安排临时副本重启删除，
  保留 `%TEMP%\TooDesktop-uninstall-<pid>.exe` 以便重新运行 `--cleanup`，错误信息给出
  重试提示。

相关文件：`src/uninstall.rs`、`src/fs.rs`、`src/win.rs`（`run_cleanup` 重试与
`uninstall_entry_exists`）。

### 10.3 截图脱敏（0.1.8）

- `--setup-shot` 的渲染快照固定使用演示路径 `C:\Apps\TooDesktop`；可用
  `--setup-shot-dir <path>` 或环境变量 `TOO_INSTALLER_DEMO_DIR` 覆盖。该参数只影响
  离屏截图/演示显示，真实默认安装目录仍是 `%LOCALAPPDATA%\Programs\TooDesktop`，
  不触发任何安装副作用。
- 五张截图已重新生成到 `docs/installer-shots/`，版本文字为 **0.1.8**，不含真实用户名/
  本机路径。自检：
  - `ui::tests::demo_snapshots_do_not_contain_real_user_paths` 对所有页面快照断言
    `install_dir == C:\Apps\TooDesktop`、版本 == crate `0.1.8`，且不含
    `Users\` / `AppData\Local\Programs`；
  - 人工复核 `setup-path.png` / `setup-done.png`：分别显示 `C:\Apps\TooDesktop` 与
    `TooDesktop 0.1.8 已安装到`，无真实用户目录。
- 样张文件（950×650）：

| PNG | 字节 | SHA-256（前 16 位） |
| --- | ---: | --- |
| `setup-welcome.png` | 107,604 | `be60c10f921484fb` |
| `setup-path.png` | 89,953 | `971d1552683d9e56` |
| `setup-options.png` | 109,816 | `0823e1cea2b45376` |
| `setup-progress.png` | 85,955 | `f38c4e6235e92021` |
| `setup-done.png` | 81,326 | `c894524444ac4090` |

### 10.4 本轮文件改动

| 文件 | 改动 |
| --- | --- |
| `apps/installer/src/fs.rs` | 新增：`FileOps` 可注入文件层、`RealFileOps`、安全递归删除 `remove_tree`（junction/reparse 不越界）、确定性排序 |
| `apps/installer/src/install.rs` | staging→commit 事务、`data` 迁移/恢复、回滚报告、`partial_state`、`install_with_fs` |
| `apps/installer/src/uninstall.rs` | 先删文件后删快捷方式/注册项、reparse 根拒绝、`uninstall_with_fs`、`RemovalReport` 映射 |
| `apps/installer/src/payload.rs` | `extract_with(&dyn FileOps)`，原 `extract` 保持兼容 |
| `apps/installer/src/test_support.rs` | `FakeFs`（按路径/重命名注入失败）、`FakeOps` 新增删除失败/卸载键存在注入 |
| `apps/installer/src/win.rs` | `uninstall_entry_exists`、`run_cleanup` 重试、重试单测 |
| `apps/installer/src/ui.rs` / `main.rs` / `args.rs` / `gui/installer_app.rs` | 演示路径 `--setup-shot-dir`/`TOO_INSTALLER_DEMO_DIR`、默认演示快照、完成页 `partial_state` 提示、帮助文案 |
| `docs/installer-report.md` / `docs/installer-design.md` / `apps/installer/README.md` | 0.1.8 版本示例、回滚设计、测试与限制修订 |

未改 `scripts/package-egui.mjs`、`.github/workflows/*`、主程序 crate。

### 10.5 验证与未重建项

- `cargo fmt --check` / `cargo check --release --all-targets` / `cargo build --release`
  通过；`cargo test --lib` **77 passed / 0 failed**（详见 §7.1/§6）。
- 本机没有重建 0.1.8 Setup（需要完整 payload 且本机安全策略会拦截未签名 Setup 运行）；
  `package-egui.mjs` 行为未改，Setup 体积/版本/标记数据见 §8。
- 未做真实 HKCU/快捷方式落盘与真实安装端到端验收（环境限制，见 §9）。

## 0.1.8 工件重建与复核（lead 执行）

- payload：`dist-egui/TooDesktop-Portable-0.1.8-x64.zip` — **300.3 MiB**，`package-manifest.json` 版本 **0.1.8**
- 安装器：`dist-egui/TooDesktop-Setup-0.1.8-x64.exe` — **355.1 MiB**
  - `SHELL32 VersionInfo`：`ProductVersion=0.1.8`、`FileVersion=0.1.8`、`FileDescription=TooDesktop Setup`
  - 嵌入标记（二进制 ASCII 扫描）：`TOODESKTOP-INSTALLER-V0.1.8`、`TOODESKTOP-SETUP-PAYLOAD-V0.1.8`、`TOODESKTOP-UNINSTALLER-V` 均存在
  - Setup 体积 ≥ payload ✓
- 重生成截图：五页均为 0.1.8、演示路径 `C:\Apps\TooDesktop`（无真实用户名）
- 本机构建备注：本机安全策略会拒绝在仓库外新建随机临时目录（`mkdtemp` EPERM），因此本次安装器手工构建（repo 内 target + 显式 `TOO_INSTALLER_PAYLOAD/UNINSTALLER_EXE`）；CI 在干净 runner 上走 `package-egui.mjs` 自动化路径。



> **CI 实跑备注（next-v0.1.8）**：GitHub Actions 发布产物为 `TooDesktop-Portable-0.1.8-x64.zip` **212 MB / 10,767 条目**、`TooDesktop-Setup-0.1.8-x64.exe` **267.3 MB**（ProductVersion 0.1.8、三处嵌入标记校验通过）。体积小于本地（300.3 / 355.1 MB）的原因是 CI 使用 choco 的 ffmpeg 构建、体积更小；版本、清单、许可与组件一致。
