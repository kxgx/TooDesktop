# TooDesktop（Rust 重构分支）

[![CI](https://github.com/kxgx/TooDesktop/actions/workflows/ci.yml/badge.svg)](https://github.com/kxgx/TooDesktop/actions/workflows/ci.yml)
[![Release (egui)](https://github.com/kxgx/TooDesktop/actions/workflows/release-egui.yml/badge.svg)](https://github.com/kxgx/TooDesktop/actions/workflows/release-egui.yml)

> **本仓库是 [tootxxg-crypto/TooDesktop](https://github.com/tootxxg-crypto/TooDesktop) 的 Rust 重构分支**（发布线 `next-v*`）。
> 上游是 Electron（TypeScript）实现；本分支用 **Rust 重写了界面与逻辑**（egui + Skia GPU + ffmpeg），两条线并行维护、互不替代。
> 界面按上游 Windows 版逐像素复刻，数据与协议与上游完全兼容（同一个 SQLite、同一套 JSON/作品包/角色包，可双向互读）。

TooDesktop 是一款 Windows 桌面应用：动态壁纸、会动的桌面角色、聊天陪伴，以及在本机运行的 AI 创作。它原本是为数字少女「图零零」做的桌面，上游仓库是它的开源版本。

## 这个分支做了什么

| | 上游（Electron 版） | 本分支（Rust 版） |
| --- | --- | --- |
| 界面 | React + 自定义 CSS | **egui + Skia GPU**，12 屏逐像素复刻 |
| 逻辑 | TypeScript（Node） | **Rust**（Store/素材/媒体/演出/编辑/生成/角色/记忆/聊天/助手/API/诊断） |
| 媒体 | Chromium `<video>` | **ffmpeg**（H.264/HEVC/VP9/VP8/ProRes 4444，含透明通道） |
| 运行 | 多进程 Chromium | 单进程原生；**可直接从网络共享盘运行**，无沙箱限制 |
| 资源 | 多进程、数百 MB | 空闲约 **116 MiB**（1600×1000 窗口，Windows 11） |

## 功能

- **桌面**：图片/视频壁纸、「图零零桌面」装扮轮播、互动演出、音乐模式、石头剪刀布。
- **衣橱**：装扮与视频管理，用图片新建装扮并添加视频。
- **演出编辑器**：多段时间线，配合窗口移动/缩放、桌面图标物理效果、鼠标动作。
- **聊天陪伴**：文字/语音聊天、长期记忆、人设；桌面悬浮球。
- **角色**：内置角色与自定义角色，`.toochar` 角色包导入导出。
- **AI 创作**：节点画布、本地视频生成、本地生图。
- **设置**：运行方式（本地 / 自定义在线）、模型下载与导入、诊断。

## 下载与运行

从 [Releases](https://github.com/kxgx/TooDesktop/releases) 下载 `next-v*` 标签下的 `TooDesktop-Portable-*-x64.zip`：

1. 解压到任意目录（本地磁盘或网络共享盘均可）。
2. 双击 `TooDesktop.exe` 运行；首次启动会在程序目录生成 `data/` 保存设置与模型。
3. 显卡/驱动可用时，桌面互动与本地模型才能正常工作。

## 从源码构建

前置：Windows 10/11、[Rust stable](https://rustup.rs/)、Visual Studio 2022（C++ 桌面开发工具集）。

```powershell
cd apps/desktop-egui
cargo build --release
# 产物：apps/desktop-egui/target/release/too-desktop-egui.exe
```

- 界面字标使用 Windows 自带字体（Segoe UI Variable/Bold、Segoe UI Symbol）在**运行时**读取；系统缺字体时自动回退开源字体（细节见 `THIRD-PARTY-NOTICES.md`）。
- 组装便携包：`node scripts/package-egui.mjs`（需要 ffmpeg/ffprobe，可用环境变量 `TOO_FFMPEG_DIR` 指定目录）。

## 测试

```powershell
cd apps/desktop-egui
cargo test                      # 单元 + 集成（默认集）
cargo test -- --include-ignored # 真实链路（ffmpeg/SMB/原生运行器，缺环境会自动跳过）
```

像素验收：`too-desktop-egui.exe --skia-screen <输出.png> --screen <屏名>` 渲染屏幕后，用 `pxdiff` 与对应基线图比较（基线图属开发期验收资料，不随仓库分发）。

## 发版

推送形如 `next-v0.1.2` 的标签（版本号需与 `package.json` 一致）即可触发 `Release (egui)` 工作流：质量检查 → 构建三组件 → 组装便携包 → 产物校验 → 发布。

## 关于图零零的素材

图零零的形象、视频和声音不开源、不在仓库里；仓库只保留目录文件（装扮名称、视频清单、哈希、编排），因此没有素材时软件照常运行，显示占位内容。若你有授权素材包，按各目录 README 的位置放入即可。

## 许可

- 本仓库代码：**MIT**（见 [LICENSE](LICENSE)，与上游一致）。
- 第三方组件与随包程序：见 [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)。
- 特别说明：
  - 仓库与发行包**不包含微软系统字体**（Segoe UI 系列），渲染时读取用户系统字体；
  - 便携包随附的 ffmpeg 为 GPL 构建，遵循其许可与源码获取要求（见 notices）；
  - 随附的中文字体子集来自 Noto Sans SC（SIL OFL-1.1）。
