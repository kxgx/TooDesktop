# 图标一致性验证报告（egui 版 vs Electron 原版）

目标：egui 版与 Electron 原版的**软件图标逐像素一致**（exe 文件图标、窗口/任务栏图标、标题栏品牌图标；托盘图标记为后续项）。

## 1. 结论

| 用途 | 原版来源 | egui 实现 | 验证 | 结果 |
| --- | --- | --- | --- | --- |
| **exe 文件图标** | `electron-builder.yml` 的 `win.icon: resources/branding/TooDesktop.ico` | `apps/desktop-egui/build.rs` 用 `embed-resource` 把**同一文件**嵌入 exe 的 Win32 资源（`icon.rc`，资源 ID 1） | ① 两个 exe 的关联图标（`ExtractAssociatedIcon`）逐像素对比；② 同源构造（同一 .ico 文件字节） | ✅ **0 / 1024 像素差**（最大通道差 0） |
| **窗口 / 任务栏图标** | `apps/desktop/main/index.ts:541` `icon: join(branding,'TooDesktop.ico')`（Windows 从 ICO 按系统尺寸取帧） | ① `with_icon(icon-256.png)` 兜底；② **Windows 原生覆盖层**：`LoadImageW` 从 exe 内嵌的同一 ICO 取 `SM_CXICON`/`SM_CXSMICON` 帧，`WM_SETICON`，每帧 `ensure()` 防被 eframe 的 Lanczos 版本覆盖 | 加载路径等价（同 ICO、同系统尺寸）+ 32×32 实证 | ✅ 同路径同源 |
| **标题栏品牌图标** | renderer 内原版 PNG（构建产物 `assets/icon-128/256`） | 界面内绘制（`assets/brand-icon-128.png`，与 `resources/branding/icon-*` 同源） | 屏幕级 pxdiff（设置→模型、聊天页） | ✅ 已含在屏幕 0 差异证据中 |
| 托盘图标 | `apps/desktop/main/index.ts:588` `nativeImage.createFromPath(join(branding,'icon-32.png'))` | **egui 尚无托盘** | 源资产已锁定（`BRAND_ICON_32_PNG` 测试解码） | ⏳ 后续随托盘功能接入 |

## 2. 资产关系（实测）

`resources/branding/TooDesktop.ico` 含 7 帧：16/24/32/48/64/128/256。

| ICO 帧 | 与 `icon-N.png` 的逐像素差 |
| --- | --- |
| 256×256 | **0 / 65536（完全一致）** |
| 128×128 | 2171 / 16384 |
| 64×64 | 898 / 4096 |
| 48×48 | 571 / 2304 |
| 32×32 | 269 / 1024 |
| 24×24 | 167 / 576 |
| 16×16 | 93 / 256 |

说明：ICO 的 256 帧就是 `icon-256.png` 原件；16–128 帧是 256 帧经 Lanczos3 缩小的结果，与独立 `icon-N.png` 存在重采样差异。因此**窗口/任务栏图标不能只靠 PNG + 自由缩放**（会与 Electron 差异），必须走 Windows 从 ICO 按系统尺寸取帧的路径——这正是 `ExactWindowIcon` 覆盖层存在的原因。

## 3. 验证方法与产物

- exe 关联图标：`System.Drawing.Icon.ExtractAssociatedIcon`（原版 `X:\__accept-012\TooDesktop.exe` vs `apps/desktop-egui/target/release/too-desktop-egui.exe`）→ PNG → `pxdiff`（±2/通道）
  - 产物：`exe-icon-orig.png`、`exe-icon-egui.png`、`exe-icon-diff.png`（全零差异）
- ICO ↔ PNG 逐帧：Pillow 12.2.0 解码比对（见上表）
- 全尺寸帧级 exe 资源提取：PowerShell `Add-Type` 在 WindowsApps 版 PowerShell 7.6 下无法编译 P/Invoke（`System.Private.Windows.*` 引用限制），未完成；该项以「32×32 实证 + 同一 ICO 文件字节嵌入」为依据。如需补全，可在 Rust 侧用 `FindResourceW/LoadImageW` 写一个小工具完成。

## 4. 遗留风险

1. **eframe 图标竞态**：eframe 在窗口激活时会用 PNG 版本重设图标；`ensure()` 每帧以 `WM_GETICON` 比对并回装原生版本，已覆盖该竞态，但 `WM_GETICON` 语义在极端环境下（如某些 shell 替换）可能不返回我们的 HICON——此时图标退化为 PNG 版（仍为同一品牌图，仅重采样差异）。
2. **托盘**：egui 尚无托盘，接入时必须使用 `icon-32.png`（原版同源），且逐像素验证窗口任务栏/托盘两处显示。
3. **非 Windows**：`ExactWindowIcon` 为空实现，图标只走 eframe PNG 路径（跨平台图标一致性另行评估，见可移植性报告）。
