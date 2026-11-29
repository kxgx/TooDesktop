# apps/installer

TooDesktop 的 Windows 安装器与卸载器。与主程序 `apps/desktop-egui` 同源：

- 主题令牌：内嵌 `docs/theme.json`，用主程序 `theme::Theme` 解析；
- 页面绘制：主程序 `skia_painter::Painter`（`SkiaHost` + `--setup-shot` 共用 `ui::draw_page`）；
- 字体/字标/图标：主程序 Skia 字体管线、`resources/branding/TooDesktop.ico` / `icon-256.png`。

## 构建

安装器需要两个构建期输入（`build.rs` 用 `include_bytes!` 嵌入）：

```powershell
# 1) 先构建卸载器（安装器会把它嵌入安装目录）
cargo build --release --bin too-desktop-uninstall

# 2) payload 通常是 package-egui.mjs 产出的便携 zip
$env:TOO_INSTALLER_PAYLOAD = 'dist-egui/TooDesktop-Portable-0.1.7-x64.zip'
$env:TOO_INSTALLER_UNINSTALLER_EXE = 'apps/installer/target/release/too-desktop-uninstall.exe'
cargo build --release --bin too-desktop-installer
```

未设置环境变量时构建仍成功，但 exe 内是空占位，运行时会提示「安装包不完整」。
正式打包请直接运行仓库根目录的：

```powershell
node scripts/package-egui.mjs
```

## 测试与截图

```powershell
cargo test --lib
cargo fmt --check

# 离屏渲染五页 PNG（不需要 payload）
target/debug/too-desktop-installer.exe --setup-shot docs/installer-shots
```

## 静默模式

```powershell
target/release/too-desktop-installer.exe --silent --dir "$env:LOCALAPPDATA\Programs\TooDesktop"
target/release/too-desktop-uninstall.exe --silent --dir "$env:LOCALAPPDATA\Programs\TooDesktop"
# 卸载时同时删除 data：
target/release/too-desktop-uninstall.exe --silent --delete-data --dir <install>
```

退出码：安装器 `0/2/3/4/5`，卸载器 `0/3/4/6`（见 `--help`）。
