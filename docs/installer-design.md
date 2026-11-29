# 安装器版本设计（安装器风格与主程序一致 / 可选安装路径）

状态：0.1.8 已实现（安装器/卸载器；事务与回滚设计见
[`installer-report.md`](installer-report.md) §10）。
优先级：低于「界面与功能迁移」，高于收尾打磨。

## 目标

在便携包之外提供 **Windows 安装器**（`.exe`）：

1. 安装器界面风格与主程序一致：同一套主题令牌（背景/面板/强调色/分隔线）、同一字体与字标、同一图标、同一文案语气（简洁中文）。
2. 支持**自定义安装路径**（默认 `%LOCALAPPDATA%\Programs\TooDesktop`，可浏览选择；路径校验：非系统盘根、无空格限制、可写、不与正在运行的实例冲突）。
3. 基本安装能力：创建开始菜单/桌面快捷方式、注册卸载（HKCU）、写卸载程序、静默安装（`/S`）、可选「安装完成后启动」。
4. 升级/卸载：覆盖安装保留 `data` 目录；卸载默认保留用户数据并可选择删除；卸载前检查运行中实例。
5. 与便携包同内容（Node/agent/voice/ffmpeg/许可/主题），仅改为安装布局。

## 技术路线（候选）

| 路线 | 优点 | 风险 |
| --- | --- | --- |
| **A. Rust 自绘安装器（egui + 现有 Skia 画笔 + 主题令牌）** | 风格天然一致（复用仓库的字体/颜色/绘制代码）；无外部安装器工具链；可像主程序一样逐像素验收 | 需实现解压安装/快捷方式/卸载注册/静默模式；Skia 在安装器进程的初始化需精简 |
| B. Inno Setup + 自定义主题 | 成熟、证书/静默/升级生态好 | 视觉只能近似；需额外工具链与脚本；主题改造受限 |
| C. MSIX/WiX | 系统集成好 | UI 定制困难、签名/证书要求高 |

推荐 **A**：复用 `skia_painter` 主题渲染（与主程序同源），安装器作为独立 crate `apps/installer`，把 `dist-egui` 打包产物作为 payload（或嵌入 zip）。

## 界面规格（与主程序一致）

- 窗口：约 720×480，深色背景（`theme.json` 的 `surface`/`panel`），圆角卡片、`ACCENT_INK` 强调按钮、分隔线用主程序同色。
- 字体：与主程序相同（`TooDesktopSans` 系列 + 运行时系统字标），文字光栅走同一 Skia 管线。
- 图标/字标：`icon-256.png` + 在安装器标题区显示与主程序一致的字标。
- 页面：欢迎（许可摘要 + 继续）→ 安装位置（路径输入 + 浏览 + 空间提示）→ 选项（快捷方式/安装后启动）→ 进度（逐项：复制组件、写快捷方式、注册卸载）→ 完成。
- 像素验收：对每页做 `--setup-shot` 离屏渲染，截图使用演示路径（默认
  `C:\Apps\TooDesktop`，可用 `--setup-shot-dir` 或 `TOO_INSTALLER_DEMO_DIR` 覆盖），
  提交到仓库的 PNG 不得包含本机真实用户名/绝对路径；复用 `--skia-card` 的 0 容差思路。

## 安装逻辑

- payload：优先使用同目录 `payload.zip`（由 `package-egui.mjs` 产出），安装器解压到目标路径；文件校验用 `package-manifest.json` 的 SHA/大小。
- 快捷方式：桌面/开始菜单 `.lnk`（IShellLink 或 COM）；卸载项写 `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\TooDesktop`（显示名/图标/大小/卸载命令）。
- 卸载器：`TooDesktopUninstall.exe`（同 crate 子命令），删除文件、快捷方式与注册表项；默认保留 `<install>\data`，提示可选删除。
- 静默：`/S /D=<path>`（不弹 UI），供 CI 与实际部署验证。
- 运行中检测：安装/卸载前枚举进程/命名互斥体，已在运行时提示先退出。

## 打包与发布

- `package-egui.mjs` 追加输出 `TooDesktop-Setup-0.1.8-x64.exe`（安装器 exe + payload），
  或单独 `--installer` 开关；0.1.8 工件由 lead 用 0.1.8 payload 重建。
- 发布工作流新增「构建安装器」步骤，Release 资产同时上传便携 zip 与安装器 exe；校验安装器内 payload 版本与 manifest 一致。
- 已知限制：安装器不签名（后续可加 Authenticode）；不做自动更新；ARM64 安装器待 arm64 产物齐备。

## 验收清单

1. 自定义路径安装 → 启动 → 快捷方式/卸载项存在 → 卸载干净（可选保留数据）。
2. 静默安装/卸载到临时目录（CI 可跑）。
3. 安装器每页截图与主题令牌核对（颜色/字体/图标/字标一致）。
4. 覆盖升级保留 `data`；运行中实例拦截提示。
5. 许可文件随安装目录齐全（`LICENSE`/`THIRD_PARTY.md`/`licenses/`）。
