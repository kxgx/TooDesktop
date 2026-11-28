# Windows ARM64 打包链验证报告

> 复验日期：2026-11-29 ｜ 代码：`1f0bc88`（版本 0.1.4）｜ 首轮：2026-11-28
> 本机：Windows 11 x64（AMD Ryzen 7 7840U，**无 ARM64 硬件**）。本报告验证「x64 主机交叉构建 ARM64 产物」，真机运行仍待设备（见 §7）。

## 1. 工具链与构建环境

| 项 | 本轮实测值 |
|---|---|
| Rust | `rustc 1.100.0 (0ef1bc386 2026-11-09)` / `cargo 1.100.0` |
| ARM64 target | `aarch64-pc-windows-msvc`（`rustup target list --installed` 已含，无需重装） |
| C 编译器（ring 等） | LLVM 23.1.6，`C:\Users\26959\scoop\apps\llvm\current\bin`（`clang --version` → 23.1.6） |
| MSVC ARM64 库 | VS2022 Community（本机 14.42/14.44 两套均在；x64 主机链接 arm64 成功） |
| 构建目录 | `CARGO_TARGET_DIR=C:\tdarm`（短路径，规避中文长路径） |
| Skia 二进制 | `SKIA_BINARIES_URL=file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz`（复用本地 arm64 预编译包） |

每条构建命令实际使用的环境（PowerShell）：

```powershell
$env:PATH          = 'C:\Users\26959\scoop\apps\llvm\current\bin;' + $env:PATH
$env:LLVM_HOME     = 'C:\Users\26959\scoop\apps\llvm\current'
$env:LIBCLANG_PATH = 'C:\Users\26959\scoop\apps\llvm\current\bin'
$env:CARGO_TARGET_DIR = 'C:\tdarm'
# egui 组件额外：
$env:SKIA_BINARIES_URL = 'file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
```

> ⚠ 本轮环境差异（首轮报告未记录）：`LLVM_HOME` 在用户/系统环境里为**空**；当前进程的 `LIBCLANG_PATH`
> 被其它工具链（esp-clang）指向 `...\esp\xtensa-esp32-elf-clang\esp-clang\bin\libclang.dll`。
> 若不显式覆盖为 LLVM 23.1.6 的 bin，skia-bindings 的 bindgen 会用错 libclang。本轮四条命令全部显式设置上表变量。

## 2. 逐组件结果（本轮全部实测，exit=0）

| # | 组件 | 命令（crate 目录内） | 产物 | 真实大小（字节 / MiB） | 耗时 | PE 机器 / 子系统 |
|---|---|---|---|---|---|---|
| a | `native/too-core` | `cargo build --release --target aarch64-pc-windows-msvc` | `too-core.exe` | **3,856,896 / 3.68 MiB** | **35 s**（日志 `34.86s`） | `0xAA64` ARM64 / 3 (CUI) |
| b | `native/desktop-runtime` | 同上 | `too-desktop-runtime.exe` | **1,170,944 / 1.12 MiB** | **30 s**（`30.07s`） | `0xAA64` ARM64 / 3 (CUI) |
| c | `native/launcher` | 同上 | `too-launcher.exe` | **226,304 / 0.22 MiB** | **11 s**（`10.34s`） | `0xAA64` ARM64 / 2 (GUI) |
| d | `apps/desktop-egui` | 同上 + §3 的 Skia 本地缓存 | `too-desktop-egui.exe` | **38,683,136 / 36.89 MiB** | **1 min 55 s**（`1m 54s`） | `0xAA64` ARM64 / 2 (GUI) |
| d' | `apps/desktop-egui`（附带二进制） | 同上 | `pxdiff.exe` | **6,041,600 / 5.76 MiB** | 同上 | `0xAA64` ARM64 / 3 (CUI) |

- 四个组件 **0 error、0 warning**（日志中 `^error`/`^warning` 计数均为 0），无失败项。
- 产物目录统一为 `C:\tdarm\aarch64-pc-windows-msvc\release\`。
- 耗时含依赖编译；四条命令共用同一个 `C:\tdarm`，依赖库（windows crate、serde、regex、egui 栈等）跨组件复用。
- PE 头实测机器码 `0xAA64`，确认不是把 x64 产物改名。

## 3. Skia arm64 预编译包复用证据

- `skia-bindings 0.153.3` 生成的 `key`：
  `b7f043e0b1e2a850e702-aarch64-pc-windows-msvc-ganesh-gl-jpegd-jpege-pdf`
  （`C:\tdarm\aarch64-pc-windows-msvc\release\build\skia-bindings\2b1ff62664fbbca6\out\skia\key.txt`）
- 对应本地缓存包：`C:\skia-bin\0.153.3\skia-binaries-b7f043e0b1e2a850e702-aarch64-pc-windows-msvc-ganesh-gl-jpegd-jpege-pdf.tar.gz`，**7,005,454 B（6.68 MiB）**。
- 解包产物：`skia.lib` **21,661,818 B**、`skia-bindings.lib` 1,225,870 B、`bindings.rs`（bindgen 生成）。
- 结论：走的是**官方 arm64 预编译二进制 + 本地 file:// 缓存**，没有从 Skia 源码全量 C++ 编译（否则耗时不可能约 2 分钟）。
  这也意味着新依赖（tray-icon/muda/rfd/windows-sys）没有改变 Skia feature key，缓存可直接复用。

## 4. 本轮新增依赖的交叉构建影响（0.1.4 新增）

| crate | 版本（Cargo.lock） | Windows 实现 | 本轮 arm64 交叉构建 |
|---|---|---|---|
| `tray-icon` | 0.25.1 | Shell_NotifyIconW（通知区域） | ✅ 通过 |
| `muda` | 0.20.0 | Win32 菜单（由 tray-icon 复用） | ✅ 通过 |
| `rfd` | 0.15.4 | `IFileOpenDialog`（Windows 原生文件选择器，default-features=false） | ✅ 通过 |
| `windows-sys` | 0.59.0（egui）；desktop-runtime 另用 0.61.2 | Win32 直接绑定（14 个源文件、81 处引用：Foundation/System/UI/Graphics/Security/Storage） | ✅ 通过 |

新增依赖使 egui 主程序从首轮报告的 **30.64 MB** 增至本轮 **38,683,136 B（十进制 38.68 MB / 36.89 MiB）**；增长主要来自托盘/菜单、文件对话框与窗口生命周期相关依赖及代码（Skia feature key 未变化）。

### 4.1 运行时依赖（导入表实测，修正首轮「零运行时 DLL」表述）

用 `llvm-readobj --coff-imports` 检查 arm64 产物：

| 产物 | CRT 相关导入 | 说明 |
|---|---|---|
| `too-core.exe` | `VCRUNTIME140.dll` + `api-ms-win-crt-*`（UCRT） | **不是**静态 CRT，目标机需 arm64 VC++ 运行时 |
| `too-desktop-runtime.exe` | `VCRUNTIME140.dll` + `api-ms-win-crt-*` | 同上 |
| `too-launcher.exe` | 无 `VCRUNTIME140.dll` | 该 crate 的 `.cargo/config.toml` 对 aarch64 设了 `+crt-static`，可单文件分发 |
| `too-desktop-egui.exe` | `VCRUNTIME140.dll` + **`MSVCP140.dll`** + `api-ms-win-crt-*` | `MSVCP140.dll` 来自 arm64 Skia 预编译包（C++ 运行时动态链接） |

结论：**arm64 发布包必须随包附带 arm64 版 `VCRUNTIME140.dll`/`MSVCP140.dll`（或安装 arm64 VC++ Redistributable），否则 too-core / runtime / egui 在干净机器上无法启动**；UCRT 的 `api-ms-win-crt-*` 由 Windows 10/11 提供。若要全静态，需重新编译 Skia（改变预编译链）并对各 crate 设 `+crt-static`。

## 5. 阻塞与解法

本轮**没有构建失败**。要复现成功，以下条件必须同时满足（任一条不满足即失败）：

1. **短路径 `CARGO_TARGET_DIR`**：首轮实测，仓库位于中文长路径时 arm64 交叉编译的 ring 汇编阶段会报 clang `unable to make temporary file: permission denied`。用 `C:\tdarm` 后正常。
2. **LLVM 必须是 23.1.6 且环境变量显式覆盖**：`LLVM_HOME` 当前为空、`LIBCLANG_PATH` 可能被 esp-clang 占位（bindgen 失败/生成错误绑定）。每个新 shell 都要重新设置。
3. **VS2022 的 ARM64 库**：链接 `too-desktop-egui.exe` 时需要；缺失会在 link 阶段失败（找不到 arm64 库/机器类型冲突）。
4. **arm64 Skia 预编译包按目标三元组缓存**：x64 包与 arm64 包同名不同 key；若本地无 arm64 包，skia-bindings 会尝试从 GitHub 下载（离线/受限网络下失败）或回退源码编译（耗时数十分钟）。本轮条件：`SKIA_BINARIES_URL` 指向 `C:\skia-bin\0.153.3\`。
5. `rustup target add aarch64-pc-windows-msvc`（本轮已安装，未重复执行）。

## 6. 与首轮（2026-11-28）对比

| 组件 | 首轮大小 | 本轮大小 | 变化 | 说明 |
|---|---|---|---|---|
| `too-core.exe` | 3.68 MB | 3.68 MiB | ≈持平 | 代码未变 |
| `too-desktop-runtime.exe` | 1.12 MB | 1.12 MiB | ≈持平 | 代码未变 |
| `too-launcher.exe` | 0.22 MB | 0.22 MiB | ≈持平 | 代码未变 |
| `too-desktop-egui.exe` | 30.64 MB（首轮报告口径） | 38,683,136 B（38.68 MB / 36.89 MiB） | 体积增长 | 新增托盘/菜单/文件对话框/窗口生命周期等依赖与代码，Skia key 未变 |

## 7. 未验证（无 ARM64 硬件，如实记录）

| 项 | 状态 | 需要的条件 |
|---|---|---|
| arm64 产物**运行**（窗口/Skia GPU/托盘/悬浮球/媒体） | ❌ 未验证 | 骁龙 X 系列等 Windows on ARM 设备 |
| arm64 上 Skia GL 后端（D3D11/GL on ARM） | ❌ 未验证 | 真机 + GPU 驱动 |
| arm64 上 tray-icon 通知区域、rfd 文件对话框 | ❌ 未验证（仅交叉构建通过） | 真机交互冒烟 |
| arm64 上 ffmpeg / 媒体播放 | ❌ 未验证 | 真机 + 随包 ffmpeg 的 arm64 构建（本包当前仍是 x64 ffmpeg） |

> 注：本轮产物是 **arm64 程序**，但便携包内 ffmpeg 仍是 x64；真正发布 arm64 包还需要 arm64 ffmpeg/ffprobe，属于打包资产替换，不在本次交叉构建范围。

## 8. 复现命令

```powershell
# 在仓库根执行；先设置 §1 的 5 个环境变量
cd native/too-core;      cargo build --release --target aarch64-pc-windows-msvc
cd ../desktop-runtime;   cargo build --release --target aarch64-pc-windows-msvc
cd ../launcher;          cargo build --release --target aarch64-pc-windows-msvc
cd ../../apps/desktop-egui; cargo build --release --target aarch64-pc-windows-msvc
# 产物：C:\tdarm\aarch64-pc-windows-msvc\release\{too-core,too-desktop-runtime,too-launcher,too-desktop-egui,pxdiff}.exe
```

（首轮结论仍成立：纯 msvc 通道可行，不依赖 gnullvm/libunwind；Electron 旧栈的 `scripts/package-arm64.mjs` 链路不在新栈交付范围内。）

## 最终代码复验（0.1.5，`7b7e149`）

在最终代码（含 `show_main_window` 的 `FloatBallHost::refresh()` 等 0.1.5 改动）上重跑四组件交叉构建，**全部 exit=0**：

| 组件 | 结果 | 大小 |
| --- | --- | --- |
| too-core | ✅ | 3.68 MB |
| desktop-runtime | ✅ | 1.12 MB |
| launcher | ✅ | 0.22 MB |
| too-desktop-egui | ✅ | 36.89 MB |

条件同前：`CARGO_TARGET_DIR=C:\tdarm`、`LLVM_HOME`/`LIBCLANG_PATH` 指向 LLVM 23.1.6、`SKIA_BINARIES_URL` 指向本地 arm64 包。真机运行仍未验证（无 ARM64 硬件）。
