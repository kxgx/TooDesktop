# 第三方组件与许可说明

本仓库（TooDesktop Rust 重构分支）的代码以 **MIT** 发布（见 [LICENSE](LICENSE)）。下面是随源码或发行包使用的第三方资产与程序，以及它们各自的许可。
**如果你再分发构建产物（便携包），请保持本文件与相关许可声明随附。**

## 随源码使用（编译进程序）

| 组件 | 用途 | 许可 | 说明 |
| --- | --- | --- | --- |
| [Skia](https://skia.org/) | GPU 2D 渲染（文字/图形光栅化，与 Chromium 同源） | BSD-3-Clause | 通过 `skia-safe` 静态链接 |
| [rust-skia / skia-safe](https://github.com/rust-skia/rust-skia) | Skia 的 Rust 绑定 | MIT | 预编译二进制由官方发布 |
| [egui / eframe / epaint](https://github.com/emilk/egui) | 窗口与交互、布局 | MIT / Apache-2.0 | — |
| [rustybuzz](https://github.com/harfbuzz/rustybuzz) | 文字整形（GPOS 字距，对齐上游 Chromium） | MIT | — |
| [rusqlite](https://github.com/rusqlite/rusqlite) + SQLite | 本地数据库 | MIT + Public Domain | SQLite 为公有领域 |
| [lucide](https://lucide.dev/) 图标 | 界面图标路径数据 | ISC | 图标几何数据经提取后随源码使用 |
| [Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC) 子集（仓库内名为 TooDesktopSans） | 中文界面字体 | SIL OFL-1.1 | 上游同一字体资产；OFL 允许随软件分发 |
| 其余 Rust crates | 见 `apps/desktop-egui/Cargo.lock` | 以各 crate 声明为准（多为 MIT/Apache-2.0） | — |

## 运行时读取（不随仓库/发行包分发）

| 组件 | 用途 | 许可 | 说明 |
| --- | --- | --- | --- |
| Segoe UI Variable Display / Segoe UI Bold / Segoe UI Symbol | 界面字标与勾选符号（与上游 Chromium 渲染一致） | 微软专有 | **不嵌入、不入库**：运行时从用户自己的 `%WINDIR%\Fonts` 读取；缺失时回退开源字体（像素略有差异） |

> 上游 Electron 版把这几个字体的子集放进了仓库；本分支改为运行时读取，以避免再分发禁止分发的字体数据。

## 随发行包分发（便携包内 `resources/ffmpeg/`）

| 程序 | 版本/构建 | 许可 | 说明 |
| --- | --- | --- | --- |
| ffmpeg / ffprobe | 官方 Windows 静态构建（发布流程使用 gyan.dev 的 full build） | **GPL v3**（该构建启用了 GPL 组件） | 作为独立可执行程序随包分发、通过子进程调用。GPL 要求分发者提供对应源码：可从 <https://www.gyan.dev/ffmpeg/builds/> 获取构建脚本与源码链接，或从 <https://ffmpeg.org/download.html> 获取对应版本源码。若你不希望承担 GPL 分发义务，可在打包时改用 LGPL 构建（`TOO_FFMPEG_DIR` 指向 LGPL 版目录）。 |

## 上游项目

- [tootxxg-crypto/TooDesktop](https://github.com/tootxxg-crypto/TooDesktop)：MIT。本分支的数据格式、协议文案与界面几何均来自上游实现，界面按上游 Windows 版逐像素复刻。

## 开发期验收资料（不随仓库分发）

逐像素验收使用的参考截图（Electron 原版渲染结果）属于开发期基线，已按「发布前移除测试用文件」的策略从仓库移除；它们不是本软件的一部分。
