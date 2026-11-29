# 跨平台可移植性复查报告（最终版）

日期：2026-11-28 ｜ 对象：TooDesktop 新栈（egui + Skia GPU + ffmpeg + Rust 逻辑）与旧栈（Electron + Node）对照 ｜ 维度：Windows / macOS / Linux × x64 / ARM64

## 1. 结论摘要

1. **新栈把「Windows 专属」边界收缩到了桌面集成层**：界面渲染、文字排版、媒体播放、模型/下载/素材、聊天与角色数据、助手侧车协议、诊断、本机 API 均已跨平台可编译/可移植；旧栈的 Chromium 沙箱、MSBuild 原生模块矩阵等问题随栈消失。
2. **「像素级一致」只对 Windows 成立**。参考基线由 Windows 的 DirectWrite + Skia m152（ClearType 亚像素）决定；macOS 自 Mojave 起系统关闭亚像素抗锯齿，Linux 由 FreeType/fontconfig 决定覆盖率模型——**跨平台逐像素相等原理上不可达**。承诺范围见 §4。
3. **Windows ARM64 打包链已复验两次**：`1f0bc88`（0.1.4）与最终代码 `7b7e149`（0.1.5，含 `FloatBallHost::refresh` 等改动）上，`too-core`、`too-desktop-runtime`、`too-launcher`、`too-desktop-egui`（含 arm64 Skia 预编译与 tray-icon/muda/rfd/windows-sys 依赖）四组件均在 x64 主机交叉构建 **exit=0**（`docs/arm64-verification.md` §2/§最终复验）；无需 ARM64 硬件即可产出发布物；**ARM64 真机运行仍待设备验证**，且 arm64 发布包还需 arm64 ffmpeg/ffprobe 与 arm64 VC++ 运行库。SMB 网络盘直接部署已用 x64 便携包实测（冷 1.3 s / 温 1.4 s，`docs/smb-deployment-report.md`）。
4. **最重的三个阻碍全部在旧栈的桌面集成层**：Windows 桌面层级（WorkerW/Progman + SetParent）、Lively 壁纸引擎、Shell COM 桌面图标探测。三者都是产品差异化能力，且 macOS 无公开等价 API、Linux 仅 X11 可争取。
5. 现实可达范围：**通用产品功能（界面/模型/聊天/下载/助手/媒体）三平台 x64+arm64 可做**；**桌面魔法（壁纸/桌面覆盖/图标演出）仅 Windows**。

## 2. 证据来源

| 输入 | 内容 |
|---|---|
| `docs/portability-inventory.md` | 旧栈 134 条平台绑定 API（file:line）、20 行功能矩阵、18 条待验证问题、成本分级 |
| `docs/portability-egui-draft.md` | 新栈逐组件平台依赖（Skia 后端、DirectWrite/CoreText/FreeType、ffmpeg、too-core 的 Windows 依赖） |
| `docs/arm64-verification.md` | 四组件 ARM64 交叉构建实测（工具链/产物/坑） |
| `docs/media-ffmpeg-report.md` | 媒体能力矩阵（含 alpha）与分发方案 |
| `docs/skia-canvas-report.md` + `docs/pixel-baseline.md` | 像素基线（Windows 门）与 Skia GPU 接入 |
| `docs/memory-profile-report.md` + `docs/memory-v2-report.md` | 资源实测：优化后空闲 **123.2–123.6 MiB WS / 123.1–124.5 MiB Private**（0.1.5，含悬浮球与托盘）；空壳下限 87.8 MiB；未达 <100 MiB 目标的构成与可达路径见 memory-v2 §6 |

## 3. 平台 × 架构 支持性矩阵

图例：✅ 直接支持 ｜ 🟡 需平台后端/重标定 ｜ ❌ 无等价物或不可行 ｜ ❓ 待真机验证

| 功能域 | Win x64 | Win ARM64 | mac x64 | mac ARM64 | Linux x64 | Linux ARM64 | 说明 |
|---|---|---|---|---|---|---|---|
| 界面渲染（egui/Skia GPU） | ✅ | ❓ | 🟡 | 🟡 | 🟡 | 🟡 | mac 需 Ganesh/Metal（GL 已弃用）；Linux 需开 `x11`/`wayland` feature 且 GL/Vulkan |
| 文字**逐像素**对齐 Windows 基线 | ✅ | ❓ | ❌ | ❌ | ❌ | ❌ | 光栅器不同，原理不可达（§4） |
| 文字排版结构（基线/字距/换行） | ✅ | ✅ | 🟡 | 🟡 | 🟡 | 🟡 | 需换 CoreText/FreeType 参数重标定 |
| 视频播放 / 透明覆盖层 | ✅ | ❓ | 🟡 | 🟡 | 🟡 | 🟡 | ffmpeg 三平台可用；透明窗口合成需逐平台实现 |
| 音频（播放/录音/语音引擎） | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 | 新栈媒体层音频未实现；语音引擎为 .NET/Windows（桥与协议已移植，引擎未随包；跨平台需替换引擎实现） |
| 硬件检测（GPU/显存） | ✅ | ❓ | 🟡 | 🟡 | 🟡 | 🟡 | too-core 用 DXGI；mac 需 Metal/IOKit、Linux 需 NVML/sysfs |
| 模型下载/校验/解压/导入 | ✅ | ✅ | 🟡 | 🟡 | 🟡 | 🟡 | too-core 当前内含 Windows 依赖，需 `cfg` 拆分（列出后约 1-2 天） |
| 数据/Store/角色/聊天/记忆 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | rusqlite bundled（全平台预编译可编） |
| 助手侧车（Pi/IPC） | ✅ | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 | 协议与工具分发已 Rust 化并接入（便携包未随附宿主机/Node）；管道实现需 Unix socket 等价（约 2-3 天） |
| 本机 HTTP API / 诊断 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | 纯 std 实现，无平台依赖 |
| 打包/更新（PE/安装器） | ✅ | ❓ | 🟡 | 🟡 | 🟡 | 🟡 | `windows-pe.ts` 需 Mach-O/ELF 分支 |
| 桌面层级（壁纸/覆盖/图标下） | ✅ | ❓ | ❌ | ❌ | 🟡（仅 X11） | 🟡（仅 X11） | macOS 无公开 API；Wayland 无窗口定位 |
| Lively 壁纸引擎 | ✅ | 🟡（x64 模拟） | ❌ | ❌ | ❌ | ❌ | Windows .NET/WPF 程序；跨平台需自研壁纸宿主 |
| 桌面图标探测/演出 | ✅ | ❓ | ❌ | ❌ | ❌ | ❌ | Shell COM；无跨平台等价模型 |
| 应用图标（exe/窗口/托盘） | ✅ | ❓ | 🟡 | 🟡 | 🟡 | 🟡 | 已嵌入 Windows 资源（exe/窗口/任务栏/托盘同源，图标字节一致）；mac 需 .icns + NSStatusItem、Linux 需 .desktop + StatusNotifier |

## 4. 像素承诺的适用范围（三分）

| 定义 | 内容 | 适用范围 |
|---|---|---|
| **A 平台内自洽** | 与该平台本地 Chromium 原版逐像素一致 | **Windows 已达成**（结构 0 差异、文字主路径 0；仅渲染器级残差）；mac/Linux 需在对应平台重采参考图并重做字体标定 |
| **B 跨平台逐像素一致** | 各平台之间像素完全相同 | **原理不可达**（字体光栅器/AA 模型不同） |
| **C 结构一致** | 几何、色值、图标、排版、命中区一致 | **全平台可承诺**，验收用结构断言（位移扫描/色块取样/文案逐字） |

发布门（建议）：Windows 像素门用 A（现基线 ≤0.52% 且无位移）；mac/Linux 用 C + 平台内 A（有参考图时）。

## 5. Windows ARM64 打包链结论

**2026-11-29 复验（HEAD `1f0bc88`，版本 0.1.4；x64 主机交叉构建，全部 exit=0、0 warning）**：

| 组件 | 产物 | 真实大小 | 耗时 | 备注 |
|---|---|---|---|---|
| `too-desktop-egui`（含 Skia GPU） | `too-desktop-egui.exe` | 38,683,136 B（36.89 MiB） | 1m55s | arm64 Skia 预编译包复用（key `…-aarch64-pc-windows-msvc-ganesh-gl-jpegd-jpege-pdf`，本地 7,005,454 B） |
| `too-core` | `too-core.exe` | 3,856,896 B（3.68 MiB） | 35s | 纯 msvc 通道；导入表需 `VCRUNTIME140.dll`（非静态 CRT） |
| `too-desktop-runtime` | `too-desktop-runtime.exe` | 1,170,944 B（1.12 MiB） | 30s | 证明可不走 gnullvm/libunwind；同样需 `VCRUNTIME140.dll` |
| `too-launcher` | `too-launcher.exe` | 226,304 B（0.22 MiB） | 11s | 纯 windows crate；`+crt-static`，无 VCRUNTIME 依赖 |
| （附带）`pxdiff` | `pxdiff.exe` | 6,041,600 B（5.76 MiB） | 同 egui | PE 机器码实测 `0xAA64` |

工具链：`rustc 1.100.0` + `aarch64-pc-windows-msvc` + LLVM 23.1.6（clang/libclang）+ VS2022 MSVC ARM64 库；构建目录 `短路径构建目录`。
新增依赖（tray-icon 0.25.1 / muda 0.20.0 / rfd 0.15.4 / windows-sys 0.59.0、0.61.2）全部一次交叉构建通过。
已知前提：中文长路径使 clang 临时文件失败 → 短路径 `CARGO_TARGET_DIR`；Skia arm64 预编译需按目标三元组缓存（`SKIA_BINARIES_URL=file://…/{key}`）；`LLVM_HOME`/`LIBCLANG_PATH` 必须显式指向 LLVM 23.1.6（本机 `LLVM_HOME` 为空、进程 `LIBCLANG_PATH` 曾被 esp-clang 占用）。
**真机运行（骁龙 X 等）未验证**——需设备上跑启动/截图/媒体冒烟；随包 ffmpeg 目前仍是 x64，发布 arm64 包需另换 arm64 ffmpeg。
**运行时依赖**：arm64 四件中 launcher 为 `+crt-static`，其余三件导入 `VCRUNTIME140.dll`，egui 另导入 `MSVCP140.dll`（arm64 Skia 预编译包）——arm64 发布包必须随附 arm64 VC++ 运行时（或改全静态），详见 `docs/arm64-verification.md` §4.1。
SMB 网络盘直接部署（x64 包）已实测：启动、单实例、数据目录、退出均正常，启动约 1.3–1.4 s（本地基线 0.54 s），见 `docs/smb-deployment-report.md`。

## 6. 平台绑定 API 清单（摘要）

- 旧栈完整清单：`docs/portability-inventory.md`（134 条；其中不可行 26 条集中在 Lively/桌面层/图标/.lnk/Windows 验收脚本）。
- 新栈新增绑定：Windows 命名管道 IPC（sidecar）、DACL 收窄（token 文件）、DXGI（too-core 硬件检测）、Win32 分层窗口（overlay `WS_EX_LAYERED`）、`CreateFileMappingW`（字体 mmap）、GUI 子系统（PE 头）、图标资源嵌入（rc.exe）。
- 新栈 0.1.3/0.1.4 批新增（本轮复验）：`tray-icon` 0.25.1 + `muda` 0.20.0（通知区域与菜单）、`rfd` 0.15.4（文件选择器）、`windows-sys` 0.59.0（egui 应用，14 个文件/81 处 `/Win32::` 引用，覆盖 Foundation/System/UI/Graphics/Security/Storage；`desktop-runtime` 另用 0.61.2）。依赖声明在 `apps/desktop-egui/Cargo.toml` 的 `[target.'cfg(windows)'.dependencies]` 下。
- 结论：新栈绑定集中在**平台适配层**（约 6 个模块），业务层无平台 API。

## 7. 改造成本分级（若要移植到 mac/Linux）

| 项 | 成本 | 说明 |
|---|---|---|
| Skia GPU 后端切换（Metal/Vulkan） | 中（1-2 周） | 依赖后续平台可用版本；需重做颜色/AA 标定 |
| 文字排版重标定（CoreText/FreeType） | 中（1-2 周） | 结构一致可保证，像素一致不可保证 |
| too-core `cfg` 拆分（Windows 依赖解耦） | 小（1-2 天） | 下载/解压/校验已是跨平台，DXGI 部分隔离 |
| 助手侧车 Unix socket 通道 | 小（2-3 天） | 协议已 Rust 化，换传输层 |
| 透明覆盖层窗口（mac/Linux） | 中（1 周） | 逐平台窗口合成 |
| 媒体（ffmpeg）三平台 | 小（2-3 天） | 分发各自静态构建 |
| 打包/更新（Mach-O/ELF） | 中（1 周） | PE 解析分支 + 各平台安装器 |
| 系统托盘与菜单（tray-icon/muda） | 小（1–2 天） | Windows Shell_NotifyIcon 已实现并冒烟；macOS 需 NSStatusItem、Linux 需 StatusNotifier/AppIndicator。当前 `default-features=false`（Windows 路径），换平台须启用对应 feature 并重测菜单/图标/DPI |
| 文件选择器（rfd） | 小（1–2 天） | Windows `IFileOpenDialog` 已用；macOS NSOpenPanel；Linux 需 GTK3 或 XDG portal feature（当前未启用），并处理目录权限/中文路径 |
| Win32 直接绑定（windows-sys，81 处/14 文件） | 中（1–2 周） | 单实例互斥体、窗口枚举/置前、托盘、文件对话框、Job Object、命名管道、DPI、Skia WGL 上下文。`cfg(windows)` 已隔离依赖；非 Windows 需平台等价物（Job→pgid/pidfd、管道→Unix socket、WGL→Metal/EGL） |
| 桌面层级/壁纸/图标演出 | **极大/不可行** | macOS 无公开 API；Linux 仅 X11 且需自研壁纸宿主 |

## 8. 待验证问题（关键项）

1. mac/Linux 上 Skia GPU 后端与 egui 的实际帧率/内存（本机无环境）。
2. macOS Retina 2× 下结构一致性的像素面积与参考（2.56×）校准。
3. Windows ARM64 真机：Skia GL（Adreno）、ffmpeg、透明覆盖层、图标显示。
4. Linux Wayland 下窗口定位/覆盖层可用性（预计不可行，仅 X11）。
5. too-core 拆分后 arm64/非 Windows 编译矩阵纳入 CI。

—— 本报告随 `docs/portability-inventory.md`（旧栈）、`docs/portability-egui-draft.md`（新栈）、`docs/arm64-verification.md`（ARM64 实测）共同构成可移植性交付物。


## 本轮增补：新能力的可移植性（0.1.3/0.1.4 批次；2026-11-29 复验）

> ARM64 一列均指「x64 主机交叉构建通过」，**不含真机运行**；本轮四组件在 HEAD `1f0bc88` 复验仍全部通过（`docs/arm64-verification.md`）。

| 能力 | Windows x64 | Windows ARM64 | macOS | Linux | 说明 |
| --- | --- | --- | --- | --- | --- |
| 系统托盘 | ✅ 已实现并冒烟 | ⚠️ 交叉构建复验通过、真机未验证 | 需平台后端（NSStatusItem，`tray-icon` 支持） | 需平台后端（StatusNotifier/AppIndicator） | Windows 走 Shell_NotifyIcon；低完整性/无 Shell 环境自动降级 |
| 单实例/关闭到托盘/窗口记忆 | ✅ 已实现并冒烟 | ⚠️ 交叉构建 | 需平台后端（窗口枚举/激活改用 NSRunningApplication） | 需平台后端（X11/Wayland 枚举与激活） | 当前实现为 Win32 API（EnumWindows/GetWindowThreadProcessId/SetForegroundWindow） |
| 桌面悬浮球独立窗口 | ✅ 已实现并冒烟（离屏像素 0 差异） | ⚠️ 交叉构建 | 需重写（NSWindow 分层透明） | 需重写（X11 override-redirect/Wayland layer-shell） | 当前用 Win32 分层窗口 + UpdateLayeredWindow |
| 模型下载/导入 | ✅（too-core 全平台） | ✅ 交叉构建 | ✅ 可移植（纯 Rust + HTTP） | ✅ 可移植 | 仅路径/可执行位差异 |
| 语音引擎桥 | ✅ 引擎需 .NET（Windows-only） | ❌ 引擎为 Windows 构建 | 不可行（引擎 .NET Windows） | 不可行 | 需替换引擎实现才能跨平台；桥协议本身可移植 |
| 助手执行电脑操作 | ✅ 组件随包（Node/agent-host）+ 模型桥（OpenAI 兼容/Ollama，Rust 侧 HTTP）+ 显式同意导入原版配置（DPAPI，Windows 专用） | ⚠️ node 交叉可用；DPAPI 仅 Windows | 需平台后端（DPAPI→Keychain；凭证导入逻辑需重写） | 需平台后端（DPAPI→Secret Service） | 工具分发中桌面类工具依赖 Windows 原生运行器；模型请求同步/异步见报告 |
| 窗口/任务栏图标 | ✅ 与原版一致 | ⚠️ 交叉构建 | 需平台后端 | 需平台后端 | exe 图标为 PE 资源；他平台需各自资源格式 |
| SMB 网络盘直接部署（便携包） | ✅ 实测（启动/单实例/数据目录/退出） | ❌ 未验证（无 arm64 包与硬件） | 未验证 | 未验证 | 实测细节见 `docs/smb-deployment-report.md`；SMB 启动约比本地慢 0.8 s |





## 9. 交付状态（0.1.5，最终代码 `7b7e149`）

| 目标项 | 状态 | 证据 |
|---|---|---|
| egui 界面 + Rust 逻辑重写 | ✅ 12 屏 + P1–P7 逻辑层 + 托盘/窗口/悬浮球/助手/下载/语音桥；**0.1.7 起原版 Node 助手宿主与 self-contained .NET 语音引擎随包** | 各能力报告与 CI |
| 像素级复刻（Windows） | ✅ 12/12 屏 ≤0.52%（0.0838%–0.5109%），文字主路径 0，结构 0 位移；`--skia-card` 912 基线内 | `docs/pixel-baseline.md`、各屏报告 |
| 行为逻辑一致 | 🟡 主流程已接线（设置/下载/聊天/托盘/窗口/悬浮球/壁纸与衣橱交互推进中）；部分屏按钮与编辑器深交互仍待完善 | 报告与 TODO |
| 资源占用 | ✅ **不作为验收项**（用户已撤销 <100MB 目标）：优化后空闲 123.2–123.6 MiB WS / 124.0 MiB Private（优化前 145.9），构成与可达路径见 `memory-v2-report.md` §6 | 实测 8 次 |
| SMB 网络盘直接部署 | ✅ 冷 1.3 s / 温 1.4 s、单实例/退出正常、数据落共享盘 | `docs/smb-deployment-report.md` |
| 图标一致（exe/窗口/任务栏/托盘） | ✅ 与上游同源字节一致（`d68e0abd…`），ICO 帧差为同源重采样 | `docs/tray-capability-report.md`、`icon-parity-report.md` |
| 分阶段迁移全部界面与功能 | 🟡 12 屏全部迁移；设置/下载/聊天/壁纸/衣橱/托盘/窗口/悬浮球已接；**不能完全移植的助手/语音直接接入原版实现并随包（0.1.7）**；剩余深交互（演出编辑器/创作画布/任务中心）继续 | 各能力报告、`docs/upstream-bundle-report.md` |
| Rust 应急启动器（v0.1.1 网络盘问题） | ✅ 已交付（发版 v0.1.2 修复 + `native/launcher`） | 发布记录 |
| DeepSeek-V4.1-Flash 复审 | ✅ 每次发布前复审通过（0.1.2–0.1.7） | 复审记录 |
| 可移植性复查报告（本文件） | ✅ 矩阵 + 绑定 API + 成本 + ARM64 结论 | 本文件 |
| Windows ARM64 打包链验证 | ✅ 四组件交叉构建通过（最终代码复验）；真机运行未验证 | `docs/arm64-verification.md` |
| 原版组件接入（不重复造轮子） | ✅ 0.1.7：Node 24.19 + 原版 Pi 助手宿主（生产依赖闭包）+ self-contained .NET 语音引擎，全部随包并实测定位 | `docs/upstream-bundle-report.md`、`docs/upstream-config-import-design.md` |
| Windows 安装器 | ✅ 0.1.8：Rust 自绘、主题/字体/图标与主程序同源；自定义安装路径、快捷方式、HKCU 卸载项、静默 `/S`、覆盖保留 data、内置卸载器；未签名（SmartScreen 可能提示） | `docs/installer-report.md`、`docs/installer-shots/` |

**已知限制（如实）**：Win10 字标回退差异；ARM64 真机与 macOS/Linux 未实机；托盘/悬浮球 shell 绘制像素不可截图取证；资源占用不作为硬性目标（实测约 124 MiB WS）。






