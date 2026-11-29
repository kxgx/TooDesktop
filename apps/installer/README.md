# apps/installer

TooDesktop 的 Windows 安装器与卸载器（0.1.8）。与主程序 `apps/desktop-egui` 同源：

- 主题令牌：内嵌 `docs/theme.json`，用主程序 `theme::Theme` 解析；
- 页面绘制：主程序 `skia_painter::Painter`（`SkiaHost` + `--setup-shot` 共用 `ui::draw_page`）；
- 字体/字标/图标：主程序 Skia 字体管线、`resources/branding/TooDesktop.ico` / `icon-256.png`。

安装采用 staging→commit 事务：解压与卸载器先写入目标旁的暂存目录，快捷方式/注册项
在提交前创建；失败按逆序回滚并保留 `<install>\data`。详细设计与测试见
[`docs/installer-report.md`](../../docs/installer-report.md) §10。

## 构建

安装器需要两个构建期输入（`build.rs` 用 `include_bytes!` 嵌入）：

```powershell
# 1) 先构建卸载器（安装器会把它嵌入安装目录）
cargo build --release --bin too-desktop-uninstall

# 2) payload 通常是 package-egui.mjs 产出的便携 zip（当前版本 0.1.8）
$env:TOO_INSTALLER_PAYLOAD = 'dist-egui/TooDesktop-Portable-0.1.8-x64.zip'
$env:TOO_INSTALLER_UNINSTALLER_EXE = 'apps/installer/target/release/too-desktop-uninstall.exe'
cargo build --release --bin too-desktop-installer
```

未设置环境变量时构建仍成功，但 exe 内是空占位，运行时会提示「安装包不完整」。
正式打包请直接运行仓库根目录的：

```powershell
node scripts/package-egui.mjs
```

> 仓库路径含非 ASCII 字符时，MSVC 可能报 `D8050`；可把 `CARGO_TARGET_DIR`
> 指向纯 ASCII 路径（例如 `C:\td-target`）后再构建/测试。这只是工具链路径处理，
> 不改变产物逻辑。

## 测试与截图

```powershell
cargo test --lib
cargo fmt --check

# 离屏渲染五页 PNG（不需要 payload；截图默认使用演示路径 C:\Apps\TooDesktop）
target/release/too-desktop-installer.exe --setup-shot docs/installer-shots

# 或显式指定演示路径（仅影响截图/演示显示，不影响真实默认安装目录）
target/release/too-desktop-installer.exe --setup-shot docs/installer-shots --setup-shot-dir C:\Apps\TooDesktop
```

也可用环境变量 `TOO_INSTALLER_DEMO_DIR` 设置演示路径。提交到仓库的截图**不得**包含
真实用户名/本机绝对路径；`ui::tests::demo_snapshots_do_not_contain_real_user_paths`
会对渲染参数做断言。

## 静默模式

```powershell
target/release/too-desktop-installer.exe --silent --dir "$env:LOCALAPPDATA\Programs\TooDesktop"
target/release/too-desktop-uninstall.exe --silent --dir "$env:LOCALAPPDATA\Programs\TooDesktop"
# 卸载时同时删除 data：
target/release/too-desktop-uninstall.exe --silent --delete-data --dir <install>
```

退出码：安装器 `0/2/3/4/5`，卸载器 `0/3/4/6`（见 `--help`）。
快捷方式创建失败时安装成功但返回「部分完成」状态（静默输出/GUI 完成页均展示）。
