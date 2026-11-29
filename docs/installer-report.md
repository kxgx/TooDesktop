# Windows 安装器实现报告（0.1.7）

状态：已实现并通过编译/单元测试；受本机会话安全策略限制，快捷方式保存与 HKCU 写入的
真实落盘未能在本机完成（见「实测记录」），逻辑路径由注入假实现的单测覆盖。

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
bg=141416 card=242427 accent=f08aa8
```

与 `docs/theme.json` 深色令牌逐字节一致（hex → sRGB）。截图由
`TooDesktop-Setup-0.1.7-x64.exe --setup-shot docs/installer-shots` 生成。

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

- 快捷方式：`IShellLinkW` + `IPersistFile` COM（不使用 PowerShell）。桌面/开始菜单
  都走已知文件夹（`SHGetKnownFolderPath`，失败回退 `%USERPROFILE%\Desktop` /
  `%APPDATA%\...\Programs`），目标 `<install>\TooDesktop.exe`，工作目录与图标同 exe。
- 卸载注册项：`HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\TooDesktop`，
  写入 DisplayName/DisplayVersion/DisplayIcon/InstallLocation/UninstallString/
  QuietUninstallString/Publisher/EstimatedSize/InstallDate/NoModify/NoRepair。
- 卸载器：同 crate 第二 bin `too-desktop-uninstall.exe`，安装时写入 `<install>`；
  GUI 为 560×400 的小型 egui 确认页（保留/删除 data 复选框）。
  - 默认保留 `<install>\data`；`--delete-data` 删除；
  - 运行中实例检查（命名互斥体 + 进程兜底）；
  - 删除自身 exe：复制到 `%TEMP%`，以 `--cleanup` 子进程等待父进程退出后删除剩余文件，
    并 `MoveFileExW(MOVEFILE_DELAY_UNTIL_REBOOT)` 安排临时副本重启删除。
- 运行中检测：优先 `CreateMutexW("Local\\TooDesktop.SingleInstance.v1")`
  （与主程序同名），再枚举 `TooDesktop.exe`；无法确认（如互斥体 ACL 拒绝）按运行中处理。
- 静默：`--silent`/`/S`、`--dir <path>`/`/D=<path>`，退出码
  `0 成功 / 2 安装包不完整 / 3 正在运行 / 4 路径不可用 / 5 安装失败`；
  静默默认创建两种快捷方式、不自动启动，`--launch` 可显式启动。

## 5. 打包与 CI

`scripts/package-egui.mjs` 默认在便携 zip 后：

1. `cargo build --release --bin too-desktop-uninstall`（apps/installer）；
2. 以便携 zip 为 `TOO_INSTALLER_PAYLOAD`、卸载器 exe 为
   `TOO_INSTALLER_UNINSTALLER_EXE`，`cargo build --release --bin too-desktop-installer`；
3. 复制为 `dist-egui/TooDesktop-Setup-<version>-x64.exe`；
4. 校验 Setup 体积 ≥ payload，并搜索嵌入标记
   `TOODESKTOP-INSTALLER-V<version>` / `TOODESKTOP-SETUP-PAYLOAD-V<version>`。

`release-egui.yml` 新增：安装器版本（Cargo.toml/Cargo.lock）一致性检查、`apps/installer`
缓存、`cargo fmt --check`、`cargo test --lib`、安装器构建、payload 大小/标记/文件版本校验，
并把 `dist-egui/*.exe` 与便携 zip 一起上传/发布。

## 6. 测试

- `cargo test --lib`：**57 passed / 0 failed**。
- 覆盖：参数解析（含顺序无关的截图页参数、静默 `/S`、`/D=`）、路径规则（绝对路径、
  盘根、`..`、Windows 子树、系统目录、长度、可写探测注入）、payload 清单（版本/文件数/
  大小/不安全路径/顶层目录剥离/解压跳过 data）、快捷方式与卸载注册表计划（假实现）、
  静默配置、安装全流程（假实现 + 临时目录）、卸载保留/删除 data、运行中拦截、
  页面布局命中区、主题令牌逐值核对、字体解码。
- 测试默认不 spawn 进程、不写真实注册表；文件测试使用 `apps/installer/target/test-tmp`
  （本机安全策略拒绝未签名测试进程写 `%TEMP%`，已按任务要求不绕过）。

## 7. 实测记录

### 7.1 构建与格式

```text
cargo fmt --check                     PASS（apps/installer）
cargo check --release --all-targets   PASS（release，53.27s）
cargo build --release                 PASS（完整 payload；target 与 Setup 同 hash）
cargo test --lib                      57 passed / 0 failed
```

注：`cargo test --lib` 不设置 payload 环境变量（CI 同样）；带 300MB payload 的
`cargo check/build` 通过，但测试二进制不必再嵌入一份 300MB payload。

### 7.2 窗口

- debug 构建启动安装器 GUI，`MainWindowTitle = "TooDesktop 安装程序"`，进程未退出
  （eframe + Skia 整窗绘制初始化成功）；随后关闭。
- release 355 MB Setup 直接运行被本机安全扫描长时间挂起（未出现窗口/进程，属环境限制）；
  但同一 Setup 的 `--setup-shot` 成功执行，证明 release 可执行文件能启动、解析参数、
  初始化 Skia 并写出五页 PNG。
- 五页截图采样见 §2。

### 7.3 静默安装（最终 release Setup / 完整 payload）

在本机把 setup 安装到仓库 `out/Final3-Install`（本机安全策略拒绝未签名子进程写 `%TEMP%`）：

- payload 清单校验（0.1.7 / 10,588 清单文件 / licenses 47 份）通过；
- 完整解压 740+ MB 到目标目录，写出卸载器，进度推进到 100%；
- 桌面/开始菜单快捷方式 `IPersistFile::Save` 返回 `0x80070005 拒绝访问`；
- HKCU 注册表 `RegCreateKeyExW` 返回 `Win32 5 拒绝访问`；
- 因此静默安装以退出码 5 结束。**这不是代码逻辑错误**：PowerShell 直接写 HKCU 成功，
  说明是本机对未签名子进程的写入拦截（任务允许，不绕过/不加白）。
- 装入后目录内文件数与 payload 清单一致（`resources/ffmpeg/ffmpeg.exe` 222,248,960 字节、
  `resources/agent/node_modules/.../pi-coding-agent/package.json`、卸载器均存在）。

### 7.4 卸载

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

### 7.5 运行中检测

PowerShell 创建同名命名互斥体后执行静默安装：

```text
[installer] TooDesktop 正在运行（命名互斥体 Local\TooDesktop.SingleInstance.v1），请先退出后再安装
installer exit=3
dir created=False
```

### 7.6 体积 / 标记 / 版本

见 §8。

## 8. 最终产物

| 产物 | 字节 | 人类可读 |
| --- | ---: | ---: |
| `TooDesktop-Portable-0.1.7-x64.zip`（payload） | 314,892,167 | 300.3 MiB |
| `TooDesktop-Setup-0.1.7-x64.exe` | 372,277,248 | 355.0 MiB |
| `too-desktop-uninstall.exe`（release） | 21,910,016 | 20.9 MiB |

- Setup ≥ payload（+57,385,081 字节），满足 CI 校验。
- `VersionInfo`：`ProductName=TooDesktop`、`ProductVersion=0.1.7`、`FileVersion=0.1.7`、
  `FileDescription=TooDesktop Setup`、`OriginalFilename=TooDesktop-Setup.exe`。
- 嵌入标记逐项存在：
  - `TOODESKTOP-INSTALLER-V0.1.7`
  - `TOODESKTOP-SETUP-PAYLOAD-V0.1.7`
  - `TOODESKTOP-UNINSTALLER-V0.1.7`
- `--version`：
  `payload: 已内嵌 314892167 字节 · 卸载器: 已内嵌 21910016 字节`。
- `node scripts/package-egui.mjs` 完整跑通：便携 zip → release 卸载器 → 内嵌 payload 的
  Setup → 体积/标记校验 → `setup: ... (355.0 MB; payload 300.3 MB, uninstaller 20.9 MB)`。

## 9. 遗留与限制

- 安装器未签名：SmartScreen 可能提示；Authenticode 不在本任务范围。
- 真实快捷方式/注册表落盘受本机安全策略拦截，未能在本机完成端到端验收；代码路径已用
  假实现测试，且 COM/Reg 调用本身已执行到系统 API（错误为拒绝访问）。
- 卸载器自删除依赖 `--cleanup` 子进程；若进程被强杀，可能残留 `<install>\too-desktop-uninstall.exe`。
- 卸载器 GUI 启动与 `--cleanup` 子进程未能在本机端到端实测（安全策略拦截“由未签名安装器
  写出的新 exe”启动）；卸载文件/数据保留由同一 release 卸载器直跑验证。
- 未实现自动更新、ARM64 安装器、卸载时保留自定义数据目录（仅保留 `<install>\data`）。
- 「安装完成后启动」只做了代码路径与 UI 选项；为避免干扰本机，实测未在安装结束后启动
  主程序。完整 payload 内包含真实 `TooDesktop.exe`（42.75 MB），启动逻辑未做端到端实测。
