# Windows ARM64 打包链验证报告（2026-11-28）

本机：Windows 11 x64（RTX 4070 Ti SUPER），**无 ARM64 硬件**——本报告验证的是「从 x64 主机交叉构建 ARM64 产物」，真机运行验证需在 ARM64 设备上补做（见 §4）。

## 1. 工具链配置

| 项 | 配置 |
|---|---|
| Rust target | `rustup target add aarch64-pc-windows-msvc` |
| C 编译器（ring 等） | LLVM 23.1.6（scoop 用户级安装，`C:\Users\26959\scoop\apps\llvm\current\bin`，`LLVM_HOME`/`LIBCLANG_PATH` 已设） |
| MSVC ARM64 库 | VS2022 Community 自带（x64 主机可链接 arm64）✓ |
| Skia（egui 应用） | `skia-safe 0.153.3` 官方预编译 **aarch64-pc-windows-msvc** 包（`skia-binaries-b7f043e0b1e2a850e702-aarch64-pc-windows-msvc-ganesh-gl-jpegd-jpege-pdf.tar.gz`，6.7 MB） |
| 构建目录 | 短路径 `C:\td*`（见 §3 已知坑） |

## 2. 验证结果（全部实测，exit=0）

| 组件 | 命令（crate 目录内） | 产物 | 大小 |
|---|---|---|---|
| `too-core`（Rust 底层核心） | `cargo build --release --target aarch64-pc-windows-msvc` | `too-core.exe` | **3.68 MB** |
| `too-desktop-runtime`（桌面原生运行器） | 同上 | `too-desktop-runtime.exe` | **1.12 MB** |
| `too-launcher`（启动器） | 同上 | `too-launcher.exe` | **0.22 MB** |
| **`too-desktop-egui`（新界面应用，含 Skia GPU）** | 同上（`SKIA_BINARIES_URL` 指向本地 arm64 包） | `too-desktop-egui.exe` + `pxdiff.exe` | **30.64 MB** / 4 MB |

构建耗时：too-core 约 1m08s、desktop-runtime 约 50s、egui 应用约 2m20s（Skia 预编译，无 C++ 全量编译）。

### 结论

- **新栈（egui + Skia GPU）与 Rust 底层全部可从 x64 主机交叉构建出 Windows ARM64 产物**；无需 ARM64 硬件即可产出可发布的 arm64 包。
- upstream `scripts/native.ps1` 对 desktop-runtime 走 `aarch64-pc-windows-gnullvm` + libunwind 的路线，本验证证明**纯 msvc 通道也可行**（无 libunwind 依赖），可作为简化方案候补。
- Electron 旧栈的 ARM64 打包链（`scripts/package-arm64.mjs`，含 Electron arm64 发行包、.NET self-contained arm64 语音引擎、llama.cpp Vulkan arm64、arm64 原生 npm 模块）仍未经真机构建验证；迁移到新栈后该链路整体消失。

## 3. 已知坑

1. **中文长路径会让 clang 无法创建临时文件**（`unable to make temporary file: permission denied`）：仓库位于 `C:\Users\<用户>\文档\部署测试\...` 深层时，arm64 交叉编译的 ring 汇编目标失败。解法：`CARGO_TARGET_DIR` 指到短路径（如 `C:\tdcore`）。CI runner 路径短，不受影响。
2. LLVM 必须能被构建脚本发现（cc-rs 需要 `clang`；skia-bindings 需要 `LLVM_HOME`）。
3. Skia arm64 预编译包与 x64 包**同名不同 key**，需同时缓存到本地目录（`skia-binaries-<key>.tar.gz`，`{key}` 含目标三元组）。

## 4. 待补（无 ARM64 硬件）

| 项 | 验证方法 |
|---|---|
| arm64 产物运行（界面/框架/媒体/图标） | 骁龙 X 系列设备上双击启动 + 全屏截图对照 Windows x64 基线（结构一致类 C，见 `docs/portability-egui-draft.md`） |
| arm64 上 Skia GPU 后端 | 真机观察 Ganesh/GL 是否走 D3D11/GL on ARM |
| arm64 上 .NET 语音引擎 / Lively 壁纸（旧栈遗留） | 仅旧栈需要；新栈媒体层用 ffmpeg，无 .NET 依赖 |
