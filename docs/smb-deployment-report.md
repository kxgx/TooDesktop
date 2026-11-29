# SMB 网络盘直接部署实测报告（x64 便携包）

> 实测日期：2026-11-29 ｜ 代码：HEAD `1f0bc88`（版本 0.1.4）｜ 性质：**不安装、不复制到本地**，直接从网络共享盘运行
> 共享：`网络共享路径`（SMB 共享，映射为 `共享盘:`
> 测试机：Windows 11 x64（Build 26300，Ryzen 7 7840U）｜ 客户端可用空间约 809.6 GB

## 1. 结论

| 项 | 结果 |
|---|---|
| 从 SMB 直接启动 | ✅ 成功，主窗口正常出现（标题 `TooDesktop`），加载了共享盘上的 `docs/theme.json` |
| 无控制台 | ✅ `TooDesktop.exe` PE `Subsystem=2 (WINDOWS_GUI)`；启动后无 `conhost` 子进程（子进程列表为空） |
| 数据目录 | ✅ 在包目录下生成 `<包>\data`；`too-desktop.sqlite`（含 WAL/SHM）与 `instance.pid` 正常写入 SMB |
| 启动耗时 | 网络盘冷启动 **1.32 s**、温启动 **1.42 s**；本地基线（同 exe）**0.54 s**，网络盘慢约 **0.8 s（≈2.5×）** |
| 二次启动（单实例） | ✅ 从网络盘再启动：**334 ms 内退出（exit 0）**，把已有窗口恢复并置前，第一个实例继续运行 |
| 退出 | ✅ 托盘禁用时关窗 **558 ms 退出（exit 0）**；托盘可用时关窗=隐藏到托盘（进程存活，产品设计行为） |
| 判定 | **x64 便携包可在 SMB 共享盘直接部署运行**；ARM64 包未测（无 arm64 包/硬件，见 §7） |

## 2. 打包与输入

```powershell
$env:TOO_FFMPEG_DIR = 'ffmpeg 所在目录'
node scripts/package-egui.mjs --out dist-egui-smb --no-zip   # 本次为直接目录部署，未生成 zip
```

| 项 | 值 |
|---|---|
| 包名 | `TooDesktop-Portable-0.1.4-x64` |
| 打包耗时 | 1.4 s（本机） |
| 文件数 / 总大小 | 44 个文件 / **492,028,184 B（469.0 MiB）** |
| 主程序 | `TooDesktop.exe` 41,682,432 B（39.75 MiB，x64 release，HEAD `1f0bc88`） |
| 随包输入 | `too-core.exe` 4.22 MiB、`too-desktop-runtime.exe` 1.32 MiB、`ffmpeg.exe` 211.95 MiB、`ffprobe.exe` 211.76 MiB、`docs/theme.json`、`licenses/` 34 个许可文本 |
| 打包自检 | `package-manifest.json` 生成；`resources/too-core`、`native`、`resources/ffmpeg`、`docs` 目录齐全 |

布局检查（在共享盘上逐项确认）：`resources/too-core/too-core.exe` ✅、`native/too-desktop-runtime.exe` ✅、`resources/ffmpeg/ffmpeg.exe` ✅、`resources/ffmpeg/ffprobe.exe` ✅、`docs/theme.json` ✅、`licenses/` 34 项 ✅。

## 3. 复制到网络盘

```powershell
robocopy .\dist-egui-smb\TooDesktop-Portable-0.1.4-x64 `
         共享路径下的临时目录\__cap-smb-20261129\TooDesktop-Portable-0.1.4-x64 /E /R:2 /W:2
```

| 项 | 值 |
|---|---|
| 复制内容 | 492,028,184 B（与本地包逐字节同大小） |
| 耗时 | **20.2 s** → 约 **23.2 MiB/s** 有效吞吐（SMB，含 456 MB 的 ffmpeg/ffprobe） |
| 结果 | robocopy exit=1（有文件成功复制，非错误） |

## 4. 启动实测

计时方法：`Start-Process` 起进程即开始计时；主窗口用 `EnumWindows` + 进程 PID + 标题以 `TooDesktop` 开头 + `IsWindowVisible` 定位（**不能**用 .NET `MainWindowHandle`：悬浮球/消息窗会被误判为“主窗口”，本轮踩到过，见 §6）；数据目录用本地单调时钟轮询 `Test-Path`。

| 场景 | 主窗口出现 | 数据目录生成 | 数据落盘 | 备注 |
|---|---|---|---|---|
| 网络盘｜冷启动（首次，无 `data`） | **1317 ms** | **257 ms** | `instance.pid`、`too-desktop.sqlite`、`-shm`、`-wal`，合计 **123,453 B** | 主窗口 230,278–1844,1316（物理像素），标题 `TooDesktop` |
| 网络盘｜温启动（`TOO_TRAY_DISABLE=1`） | **1416 ms** | 43 ms（首个轮询时已存在） | 复用 | 第二次完整启动，窗口 51,99–1665,1137 |
| 本地盘｜基线（同 exe，独立 `TOO_DATA_DIR`） | **536 ms** | **95 ms** | 独立数据目录 | 排除网络因素的对照 |

- 网络盘启动比本地慢约 **0.78–0.88 s**（数据目录写入本身 <0.3 s；差值未逐项拆分，主要来自 SMB 读取主程序/资源与首次初始化）。
- 冷/温启动差异在测量噪声内（1.32 s vs 1.42 s，各 1 次），没有观察到“首次 SMB 启动特别慢”的额外惩罚。
- `[theme] 加载 共享路径下的临时目录\__cap-smb-20261129\...\docs\theme.json`、`[floatball] 独立窗口已创建 …`、`[tray] 系统托盘已创建` 均出现在 stderr，说明相对路径资源、悬浮球、托盘从网络盘均正常工作。
- **无控制台**：PE 头 `Machine=0x8664`、`Subsystem=2 (WINDOWS_GUI)`；启动后 `Win32_Process` 子进程列表为空（无 `conhost.exe`）。测试时 stderr 被测试脚本重定向到本地文件以取得上述日志，不改变应用的 GUI 子系统属性。
- 全屏截图存证（本机测试产物，未入库）：`短路径构建目录\logs\smb-run1-screen.png`，可见标题 `TooDesktop` 的聊天界面。

## 5. 单实例与退出

### 5.1 二次启动（单实例）

从网络盘再次启动同一份 exe（第一个实例仍在运行）：

| 项 | 结果 |
|---|---|
| 二次进程退出 | ✅ `exit code 0`，耗时 **334 ms** |
| 第一个实例 | 仍存活、窗口仍可见，且被激活到前台（`firstWindowForeground=true`） |
| 激活日志（第二个进程 stderr） | `[single-instance] 已向激活事件 Local\TooDesktop.Activate.v1 发信号: true`<br>`[single-instance] 已按进程身份激活已有窗口 hwnd=0x34b1306 pid=… 之前可见=24 置前成功=1`<br>`[single-instance] … 第二个实例退出（退出码 0）` |

> **部署注意**：单实例互斥体名是 `Local\TooDesktop.SingleInstance.v1`，作用域是**当前登录会话**，不是安装路径。
> 因此「本地盘实例 + 网络盘实例」不能并存：先启动哪个，后启动的（无论来自哪个盘）都会激活前者并退出。
> 若要在同一会话做并行验证，需先退出已有实例或换登录会话。

### 5.2 退出

| 场景 | 行为 | 结果 |
|---|---|---|
| 托盘可用（默认） | 关窗（WM_CLOSE） | 窗口隐藏（`IsWindowVisible=false`），**进程存活**、托盘图标保留——这是产品的「关闭到托盘」设计，不是挂起 |
| `TOO_TRAY_DISABLE=1` | 关窗（WM_CLOSE） | **558 ms 后退出，exit code 0**；stderr：`[window] 已保存窗口状态 … → 移除托盘 → 关闭窗口` |

测试中第二个实例的退出码为 0，托盘禁用场景的退出码为 0（均非强杀；强杀仅用于清理第一个「已隐藏到托盘」的实例）。

## 6. 测量/环境坑（可复用）

1. **主窗口识别**：`Process.MainWindowHandle` 会命中应用创建的悬浮球/工具窗口（标题为空、visible），导致“关窗不退出”的假象。必须用 `EnumWindows` 按 PID + 可见 + 标题前缀 `TooDesktop` 选主窗口；本次修正后退出行为完全符合设计。
2. **SMB 服务器时钟偏差**：本机 `2026-11-29 04:45:23.223` 写入 `共享盘` 的文件，服务端读回 mtime 为 `04:46:15.777`，**快约 52.5 s**。因此不能用共享盘文件的 mtime 计算启动/落盘延迟，本报告全部用本地单调时钟轮询。
3. **安全软件（本机安全软件）**：该机装有本机安全软件（`安全软件守护进程`/`安全软件托盘进程`）。它对本机新构建二进制有拦截行为（历史文档已记录：测试二进制写 `%TEMP%` 被拒、`cargo test` 被隔离）。本次实测中：
   - 打包后的 `TooDesktop.exe` 从 `本机绝对路径` 与 `共享路径下的临时目录\...` 启动均正常（未被阻止执行）；
   - 但测试脚本将「本地基线」数据目录指到 `短路径构建目录` 时被拒（`拒绝访问 (os error 5)`），改用工作区内 `TOO_DATA_DIR` 后正常——属本机 AV 环境限制，不影响网络盘主流程；
   - 执行后的网络盘 `TooDesktop.exe` 在清理时无法删除（**占用句柄无法枚举**：`del/rmdir/rename/attrib` 与强制 `net use 共享盘 /delete /y` 后重连均返回 `Access is denied`，`Get-Process` 找不到占用进程，本机安全软件隔离区 中无该文件副本；与 `docs/skia-screen-migration-guide.md` 坑 71 记录的症状同类），详见 §8。
4. 本机 `%TEMP%` 对测试二进制不可写是既有环境事实（其它报告已记录），本次本地基线因此使用工作区数据目录。

## 7. 限制与未验证

| 项 | 状态 |
|---|---|
| ARM64 便携包从 SMB 启动 | ❌ 未验证（当前便携包为 x64；arm64 包还缺 arm64 ffmpeg） |
| macOS / Linux 从 SMB 启动 | ❌ 未验证（无环境；SMB 客户端语义不同） |
| 网络抖动/断线重连、多客户端并发运行同一份包 | ❌ 未测 |
| 只读共享盘部署 | ❌ 未测（数据目录在 exe 同级，需要可写；可用 `TOO_DATA_DIR` 指向可写路径，但该组合未在 SMB 上实测） |
| 大文件首启 AV 扫描对启动耗时的影响 | ⚠️ 本机本机安全软件未阻止执行，但耗时未与“无 AV 环境”做 A/B |
| 无 VC++ 运行时的干净机器 | ❌ 未测：便携包未随附 `VCRUNTIME140.dll`/`MSVCP140.dll`（x64 版），本机已安装 VC++ 运行时；干净机器需先装 x64 VC++ Redistributable，否则 too-core/runtime/egui 无法启动 |

## 8. 清理

- 测试临时目录：`共享路径下的临时目录\__cap-smb-20261129\`（共享盘上的独立目录，与既有目录无关）。
- 结果：**`TooDesktop-Portable-0.1.4-x64` 下其余 43 个文件/目录已删除；`TooDesktop.exe` 删除被拒（`Access is denied`，`del/rmdir/rename/attrib` 均失败，且 `Get-Process`/模块枚举找不到占用进程；疑似本机安全软件或共享服务端扫描持有句柄，本机安全软件隔离区 中未出现该文件副本）。临时目录残留 1 个文件（41,682,432 B）**。
- 进一步尝试：对 `共享盘` 执行 `net use 共享盘 /delete /y` 强制断开并立即重映射（已恢复 `共享盘 → 网络共享路径`），**重连后删除仍被拒**。由于 `其它映射盘`/`其它映射盘` 仍连着同一服务器（同一 SMB 会话），不能据此排除「本机安全软件经 UNC 持有句柄」；但可确认**无法通过本机枚举/常规手段找到占用者，客户端无法安全解除**。共享盘其余目录/映射（`其它映射盘 直播录像`、`其它映射盘 资料`）未受影响。
- 处置建议：在本机安全软件中把该共享路径加入排除项/退出本机安全软件后执行 `rd /s /q 共享路径下的临时目录\__cap-smb-20261129`；或重启后重试。除该文件外无其它残留，也未改动共享盘既有目录。
- 本机测试日志与证据保存在 `短路径构建目录\logs\`（`smb-run1..3.*.log`、`local-run4.err.log`、`smb-result.json`、`smb-run1-screen.png`），不在仓库内。

## 9. 复现命令摘要

```powershell
# 1) 打包（仓库根）
$env:TOO_FFMPEG_DIR='ffmpeg 所在目录'
node scripts/package-egui.mjs --out dist-egui-smb --no-zip

# 2) 复制到共享
robocopy .\dist-egui-smb\TooDesktop-Portable-0.1.4-x64 `
         共享路径下的临时目录\__cap-smb-20261129\TooDesktop-Portable-0.1.4-x64 /E /R:2 /W:2

# 3) 启动并计时（脚本见 短路径构建目录\smb-test.ps1 的 Wait-Launch：
#    EnumWindows 找标题前缀 TooDesktop 的可见主窗口；数据目录用本地 Stopwatch 轮询）
共享路径下的临时目录\__cap-smb-20261129\TooDesktop-Portable-0.1.4-x64\TooDesktop.exe

# 4) 单实例：再执行同一条命令，应在 <1 s 内 exit 0 并置前已有窗口
# 5) 退出：进程主窗口 PostMessage WM_CLOSE；托盘禁用时加 $env:TOO_TRAY_DISABLE='1'
```

> **复审补充**：本报告实测对象为 **0.1.4 x64 便携包**（代码 `1f0bc88`）；0.1.5 未在 SMB 重跑。残留 1 个 `TooDesktop.exe`（41,682,432 B）因疑似安全软件持句柄未能删除（尝试 `del/rmdir/rename/attrib`、断开重连映射均失败），建议在本机安全软件排除该共享路径或重启后 `rd /s /q` 清理。清理过程误删的 `其它映射盘` 映射已恢复。







## 0.1.8 便携包网络盘复验（2026-11-29）

- 对象：CI 发布产物 `TooDesktop-Portable-0.1.8-x64.zip`（212 MB / 10,767 条目），解压后 robocopy 到网络共享临时目录。
- 结果：复制 10,767 个文件耗时约 **103.6 s**；从共享盘启动，主窗口出现 **1,614 ms**（0.1.4 为 1,317 ms，差异主要来自文件数与网络缓存状态）；日志确认窗口状态落盘、悬浮球初始化开始。
- 说明：本机安全策略下运行进程为低完整性时托盘可能不可见属已知限制（见托盘报告）；本次仅验证启动主流程，未重复做交互冒烟。
- 安装器（Setup）未在网络盘上端到端安装（需写 HKCU/快捷方式，本机策略受限）；安装器的网络盘部署建议使用便携包。
