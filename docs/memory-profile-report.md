# egui 桌面壳空闲内存剖析与优化报告

日期：2026-11-28（v1）；**2026-11-29 v2 复测更新**
目标：`apps/desktop-egui` 空闲内存从实测 **243.6–243.8 MiB（WorkingSet）** 压向 **<100 MiB**。

> **2026-11-29 v2 最新结论（以此为准）**：交互空闲（`--screen chat`，窗口置顶，release）
> 实测 **123.21–123.58 MiB WorkingSet / 123.08–124.47 MiB Private**（8 次，中位
> 123.29 / 124.03）。本机 v1 基线为 **145.211 / 158.059**（任务给定 145.9 / 160），
> v2 降幅 **−21.92 WS / −34.03 Private**。**仍未达到 <100 MiB**；差距约
> **23.3 MiB WS / 24.0 MiB Private**。最大单项收益是**悬浮球独立窗口不再持有第二个
> WGL/Ganesh 上下文**（改为共享主窗口 Skia `DirectContext`，−21.72 WS / −36.24 Private，
> `--floatball-shot` 0 差异、运行期帧与离屏帧逐字节相同）；助手懒加载 −0.19 WS；
> `strip`+thin LTO 实测无收益（体积 +0.48 MiB）已回滚；托盘等 <0.5 MiB 未改。
> 详细测量、逐项 A/B、构成表与可达路径见 **`docs/memory-v2-report.md`**。
> 本文件以下 116.2 / 119.2 MiB 的历史数字是**悬浮球独立窗口加入之前**的 v1 测量，
> 保留作为优化过程记录；其字体/图集/映射结论仍成立。

结论（v1，历史值，不含悬浮球独立窗口）：优化后空闲约 **119.2–119.4 MiB / 私有 122–123 MiB**（降低约 **51%**），**未达到 <100 MiB**；
剩余差距约 19–20 MiB 的结构性原因与可达路径见 §7。（Windows 11 默认环境；Win10 回退态见 `docs/pixel-baseline.md` 的窗口 ±2 口径）12 屏的 2000×1250 截图与
`docs/pixel-ref/*-dark.png` 对比为 **2,004–12,773 像素（0.08%–0.51%，容差 0）**，全部在 0.52% 基线内；
`--skia-card` 的 **912** 差异保持不变（见 `docs/pixel-baseline.md` 的验收口径）。

> 数值口径（2026-11-28 复测）：早先一次优化结果曾记为 116.2–116.8 MiB；此后为满足字体许可
> 改为「运行时读取微软系统字体」并补了变量轴实例化，空闲内存上浮约 3 MiB（119.2–119.4 MiB，
> 首跑含字体缓存构建为 166.7 MiB）。以本节的复测值为准。

---

## 1. 测量方法（真实测量，非估算）

- 可执行文件：`apps/desktop-egui/target/release/too-desktop-egui.exe`（release，`strip=false`）。
- 显示：1600×1000 逻辑像素 @125% DPI = 2000×1250 设备像素；NVIDIA RTX 4070 Ti SUPER / 驱动 616.92。
- 外部采样：`Start-Process` 启动 `--screen <id>`，把主窗口置顶（`SetWindowPos(HWND_TOPMOST)`），
  等待 9–10 s 进入空闲后，用 `System.Diagnostics.Process.WorkingSet64 / PrivateMemorySize64`
  连续采样 2–3 次（间隔 1.2 s）。所有最终数字都来自 **topmost=true** 的采样。
  - 未置顶/被遮挡时 Windows/DWM 会回收工作集，实测同一构建可出现约 ±15 MiB 波动；报告不采用遮挡态数字。
- 分层采样：`TOO_MEM_PROFILE=1` 时进程内用 `K32GetProcessMemoryInfo` 在阶段检查点打印
  WorkingSet/Private（`src/mem_profile.rs`、`src/skia_painter/gpu.rs`），与外部采样互相校验。
- 逐项收益用**同一个最终二进制**的环境开关交叉测量（开关只影响对应层，不改渲染结果）：
  - `TOO_FONT_MMAP_DISABLE=1`：字体退回堆常驻（对照映射层）。
  - `TOO_MEM_GLYPH_CACHE_MB=<n>`：覆盖 Ganesh 字形图集上限（对照字形缓存层）。
- 所有 cargo 构建/测试串行执行；测试不启动子进程。

优化前基线（任务给的实测与本次复核一致）：`--screen chat` **243.8 MiB WorkingSet / 248.6 MiB Private**（3 次一致）。
分屏基线只复核了 `chat` 与 `settings-models`，二者都是 243.8 MiB：优化前所有屏幕都被同一组
8 个字重的字体解码 + 副本 + 字形图集支配，屏幕差异在噪声内。

---

## 2. 优化项与实测收益（按收益排序）

在**同一次 chat 运行**内按检查点归因（优化前 / 优化后，单位 MiB，WorkingSet）：

| 检查点 | 优化前 | 优化后 | 变化 |
|---|---:|---:|---:|
| `main` 启动（进程+映射的 exe） | 8.8 | 8.8 | 0 |
| eframe `CreationContext`（winit 窗口 + glow GL 上下文 + egui Context） | 58.0 | 58.0 | 0 |
| 主题字体应用后（`ShellApp` 构造前） | 75.7 | 58.9 | **−16.8** |
| 首帧 `ui` | 78.1 | 61.2 | −16.9 |
| Skia `DirectContext` 建好 | 82.2 | 65.4 | −16.8 |
| 当前屏用到的 Skia 字重全部就绪 | 204.8 | 86.1 | **−118.7** |
| 首帧整屏绘制完成 | 219.5 | 92.0 | −127.5 |
| 第 2 帧（窗口交换链/合成稳定） | 241.0 | 114.1 | −126.9 |
| **空闲（稳定）** | **243.7** | **116.2**（优化期构建；复测 119.2–119.4） | **−127.5** |

逐项交叉测量（最终二进制）：

| # | 优化项 | 实测前 | 实测后 | 收益 | 依据 |
|---|---|---|---:|---:|---|
| 1 | **Skia 字体懒加载 + 去掉重复副本** | 8 个字重全部解码（woff2→ttf 50.0 MiB）+ 每个 `Data::new_copy` 再复制一份（+51 MiB）+ 分配器余量 ≈ 字体层 **+122.6** | 只解码当前屏用到的 4 个 CJK + 1 个 wordmark；`Data::new_bytes` 不复制；堆常驻字体层 **+60.3** | **≈62.3** | 检查点 82.2→204.8 vs 65.4→125.7（`TOO_FONT_MMAP_DISABLE=1`） |
| 2 | **字体文件映射（mmap）** | 堆常驻 5 个字重 **155.5** | 映射常驻 **116.2** | **39.3** | 同构建 `TOO_FONT_MMAP_DISABLE=1` 对照；字体层 +60.3 → +20.7 |
| 3 | **主题字体按需**（F1 开发面板打开才加载） | 启动即解码 16.53 MiB 全量 CJK 变量字体并交给 egui | 启动 0；打开 F1 时再加载 | **16.8** | 检查点 58.0→75.7（前）vs 58.0→58.9（后） |
| 4 | **Ganesh 字形图集上限** | 未设选项（Skia 默认、允许多张）：162.9 | 2 MiB 单张：159.1（−3.8）→ 0（关闭）：**154.8**（再 −4.3） | **8.1** | 同构建 `TOO_MEM_GLYPH_CACHE_MB=2/0`；`--skia-card` 912 与十屏像素不变 |
| 5 | 静态资源/逻辑模块 | 图标表 0.01 MiB；各屏位图/DB 本来就按屏懒加载 | 同左，未额外常驻 | 0 | 见 §3 分屏 |

> 说明：上表是**同一构建上的独立开关测量**，收益不能严格线性相加（分配器/检查点有耦合）；
> 但 §2 第一张表的前后检查点差是同一运行内测得的，总计 **−127.5 MiB** 与最终外部采样
> 243.8→116.2 一致（优化期构建；复测见 §1）。

### 2.1 字体：懒加载 + 去副本（`src/skia_painter/fonts.rs`）

- 原实现 `ttf()` 在第一次取任一 `Typeface` 时把 **8 个字重全部** 解压（每个 3.9 MiB woff2 → 9.98 MiB ttf），
  并用 `Data::new_copy(bytes)` 交给 Skia —— 同一份 ttf 在进程里常驻 **两份**。
- 改为每个字重一个 `FontSlot`（`ttf`/`typeface`/`rustybuzz Face` 三个 `OnceLock`）：
  chat 实际只加载 `Regular/Medium/SemiBold/Title/Wordmark`（4 个 CJK + 1 个小字体），
  `SemiBold550/Check800/WordmarkBold` 不加载。
- `Data::new_bytes(bytes)` 复用 `'static` ttf 字节（`Data` 只持有指针/引用计数，不复制），
  rustybuzz 的 `Face` 也借用同一份字节。
- 实测单个字重 ttf：400=9.99、500=9.98、600=9.98、650=9.98、wordmark=0.02 MiB。

### 2.2 字体文件映射（`src/skia_painter/fonts.rs`）

- 第一次启动把 woff2 解压后的 ttf 写入缓存目录（见 §6），之后用 Win32
  `CreateFileMappingW` + `MapViewOfFile` 以**只读文件映射**拿到 `'static [u8]`；
  `Data::new_bytes` 与 rustybuzz 都直接读映射页，不再占私有堆。
- 实测常驻：映射 5 个字重后字体层只增加 **20.7 MiB**（堆路径 60.3 MiB），
  idle 155.5→116.2 MiB（优化期构建）；冷/热缓存内存一致。复测空闲 **119.2–119.4 MiB**。
- 缓存目录不可写时自动退回堆常驻（功能不变，内存回到 155.5 MiB 档）。

### 2.3 egui 主题字体按需（`src/main.rs`）

- 十个目标屏全部由 Skia 整屏绘制；egui 侧唯一需要中文的是 F1 开发面板。
- 启动只 `apply_visuals`，不再加载 `docs/theme.json` 的 7.5 MiB 变量字体（解码后 16.53 MiB）。
- 首次打开开发面板时 `ensure_theme_fonts()` 调用 `apply_fonts`；打开后主题字体常驻（+16.5 MiB），
  关闭面板不释放（下一次打开无需重解析）。窗口标题/任务栏图标由 Win32 绘制，不受影响。

### 2.4 Ganesh 字形图集（`src/skia_painter/live.rs`）

- `GrContextOptions::glyph_cache_texture_maximum_bytes` 默认改为 **0**，且
  `allow_multiple_glyph_cache_textures = No`：静态单帧界面不再保留 LCD 字形图集纹理。
- 同一构建实测（堆字体路径）：未设选项（Skia 默认）**162.9** → 2 MiB 单张 **159.1** →
  0（关闭）**154.8** MiB；映射路径 120.6 → 116.2。12 屏 + `--skia-card` 逐像素不变。
- 代价：每次重绘重新光栅化字形（本屏是静态界面，eframe 空闲时 10 s 内只有 3–4 帧，实测无明显交互卡顿；
  若以后加入持续动画，应把该值调回 2–4 MiB）。

---

## 3. 分屏空闲内存（优化后，chat 为基准）

每个 `--screen <id>` 启动、置顶、7 s 后采 2 次（稳定值）：

| 屏幕 | WorkingSet (MiB) | Private (MiB) | 相对 chat | 主要资源/说明 |
|---|---:|---:|---:|---|
| `chat` | 116.3 | 118.7 | 0 | 4 个 CJK 字重 + 图标表；最典型基线 |
| `wardrobe` | **133.4** | 142.3 | **+17.1** | 13 张位图（stage 1270×763 解码 3.70 MiB，总 RGBA ≈4.3 MiB）+ Skia GPU 纹理/`saveLayer` |
| `music-mode` | **129.9** | 138.7 | **+13.6** | 无大位图；文字最密 + `music-check800.ttf` 对勾字形，路径/临时纹理光栅占主导 |
| `show-editor` | 113.9 | 126.8 | −2.4 | 4 个 CJK（含 550 字重）+ wordmark；无大位图 |
| `creation-canvas` | 113.7 | 125.6 | −2.6 | 2 个 CJK + wordmark；无大位图 |
| `settings-models` | 117.4 | 119.2 | +1.1 | 首次绘制时读 Store/模型目录（懒加载），约 +1 MiB |
| `settings-runtime` | 117.4 | 121.4 | +1.1 | 同上（运行方式状态） |
| `wizard` | 115.7 | 118.7 | −0.6 | 字标用 Segoe UI Bold 小字体 |
| `floating-ball` | 115.2 | 123.1 | −1.1 | 球/面板纯矢量 + 品牌图 |
| `rps` | 114.4 | 123.1 | −1.9 | 3 张 49×49 手部位图 + 计分字体子集 |

结论：优化后**最重的是 `wardrobe`（+17.1）和 `music-mode`（+13.6）**；聊天基线不再是峰值。
优化前这些差异被 120 MiB 的共同字体层掩盖（chat / settings-models 都是 243.8）。

逐屏静态数据成本（实测/按文件尺寸）：

| 资源 | 尺寸 | 解码/常驻 | 加载时机 |
|---|---|---|---|
| `TooDesktopSans-{400,500,600,650}.woff2` | 各 3.86–3.96 MiB | 各 9.98 MiB ttf | 当前屏首次用到该字重（lazy） |
| `TooDesktopSans-550.woff2` | 3.94 MiB | 9.98 MiB ttf | 仅 show-editor 类屏幕 |
| `segui-*-wordmark*.ttf`、`check-symbol.ttf`、`music-check800.ttf` | 3–54 KiB | 同量级 | 用到时 |
| 主题变量字体 `TooDesktopSans.woff2`（theme.json fontFace） | 7.50 MiB | 16.53 MiB | **仅 F1 开发面板** |
| `docs/pixel-ref` 参考图 | — | 只在 `--skia-card/--skia-screen` 验收进程读 | 正常 app 不读 |
| `icons.json` | 14 KiB | 66 图标、~0.01 MiB 字符串 | 任意屏首次画图标 |
| wardrobe 位图 | 文件共 ≈145 KiB | RGBA ≈4.5 MiB + GPU 纹理 | 仅 wardrobe |
| Store/模型目录扫描 | — | ~1 MiB | 仅 settings 两屏首次绘制 |

逻辑模块（store/media/native/events/overlay/assets）：正常交互启动不初始化
`events_demo`/`overlay_demo`/`media`；`store/models` 只由 settings 屏的懒加载触发（+1.1 MiB）；
`assets` 的图片解码全部在对应屏幕的 `OnceLock`/静态函数里，首次绘制才发生。没有启动时全量解码的路径。

---

## 4. 逐像素回归（12 屏 + `--skia-card`）

最终二进制（默认配置）验证：

1. **12 屏截图**：`--skia-screen out/<id>.png --screen <id>`（2000×1250 设备像素），
   与 `docs/pixel-ref/<id>-dark.png` 对照（容差 0）：**每屏 2,004–12,773 像素差异**
   （chat 5,529 / wardrobe 4,055 / show-editor 12,773 / creation-canvas 9,485 /
   settings-models 4,711 / settings-runtime 3,943 / wizard 2,603 / floating-ball 2,095 /
   rps 4,508 / music-mode 4,270 / task-center 4,110 / wallpaper-library 3,299），
   即 0.080%–0.511%，**全部在 0.52% 的视觉零基线内**；差异均为渲染器级 AA（无结构位移）。
   （早先报告曾误写「0 差异」；实际为 12 屏 2,004–12,773 像素，以 §4 数据为准，
   与参考图对比并非 0；此处已按实测更正。）
2. **`--skia-card`**：差异 **912**（与优化前完全一致，容差 0；验证像素 174666）。
3. 屏幕绘制代码未改动（只加了诊断日志）；本报告的字体/图集/映射改动均不改变字形轮廓或布局。

`--skia-card` 进程内存（同一验证卡，非空闲值，但可作为字体层证据）：

| 指标 | 优化前 | 优化后 |
|---|---:|---:|
| 空闲（GL+Skia 上下文，未建画布） | 51.72 MiB | 51.77 MiB |
| 渲染后工作集/峰值 | 203.31 MiB | **95.90 MiB** |
| 差异像素 | 912 | **912** |

---

## 5. 最终空闲内存（3 次测量）

`--screen chat`，窗口置顶，release：

| 运行 | WorkingSet | Private |
|---|---:|---:|
| 冷缓存（首次，自动生成字体缓存） | 116.4 | 119.4 |
| 热缓存 #1 | 116.5 | 120.6 |
| 热缓存 #2 | 116.6 | 119.4 |
| 热缓存 #3 | 116.8 | 120.7 |
| **结论值** | **116.4–116.8** | **119.4–120.7** |

> 同构建另有多次复测落在 116.2–116.3 MiB（优化期构建）；复测口径见 §1：空闲 **119.2–119.4 MiB**。
> 优化前：**243.8 / 248.6**。降幅：WorkingSet **−127.0 ~ −127.6 MiB（≈52%）**，Private **−128 ~ −129 MiB（≈51.8%）**。

---

## 6. 运行期缓存与开关

- 字体缓存目录（首个可写者）：
  1. `%LOCALAPPDATA%\TooDesktop\fontcache-v1\`
  2. `%TEMP%\too-desktop-egui-fontcache-v1\`
  3. `<当前目录>\.fontcache-v1\`
  可被 `TOO_FONT_CACHE_DIR` 覆盖（沙箱/便携场景）。
- 缓存内容：chat 屏为 4 个 CJK ttf（各 ≈10.46 MiB）+ wordmark（24 KiB），合计 ≈41.9 MiB；
  其他屏会按需追加 550/check 等字重文件。文件名含内嵌 woff2 的 FNV-1a 指纹，字体变更会自动换文件。
  删除该目录即可回收磁盘；下次启动重新解压（冷启动实测内存与热启动相同，只是多一次解码）。
- 诊断开关（仅诊断，不影响默认行为）：
  - `TOO_MEM_PROFILE=1`：stderr 打印阶段内存检查点。
  - `TOO_FONT_MMAP_DISABLE=1`：退回堆常驻字体（155.5 MiB 档）。
  - `TOO_MEM_GLYPH_CACHE_MB=<n>`：覆盖字形图集上限（默认 0）。
- 本次测量在 DSH 沙箱内进行，系统 `%TEMP%` 对被测进程不可写，因此默认回退到
  `apps/desktop-egui/.fontcache-v1/`；普通桌面运行会使用 `%LOCALAPPDATA%`（内存结果一致）。

---

## 7. 为什么仍超 <100 MiB（结构性归因）

优化期构建下 chat 的 116.2 MiB 拆分（实测；复测空闲 119.2–119.4 MiB）：

| 项 | MiB | 说明 |
|---|---:|---|
| eframe/winit/glow：`CreationContext`（窗口 + GL 上下文 + egui） | 58.0 | 与屏幕内容无关的固定开销 |
| 首帧（`ShellApp` 构造 → 第一帧） | 3.2 | egui 首帧/窗口显现 |
| 第 2 帧交换链/合成稳定（frame1→frame2） | 22.1 | DWM/NV 驱动/交换链，与是否画字无关（空壳同样存在） |
| Skia `DirectContext` | 4.2 | 复用 eframe 的 GL 上下文 |
| Skia 字体（4 CJK 映射页 + typeface） | 20.7 | 40 MiB 文件映射中实际驻留的页 |
| 文本/图标光栅 | 5.9 | 关闭字形图集后每帧重新光栅化 |
| 收尾/分配器 | 2.1 | — |
| **合计** | **116.2** | 与外部采样一致（优化期构建） |

**空壳下限**：不画任何屏幕、不加载主题字体时，eframe 空壳为 **87.8 MiB**（私有 109.3 MiB）；
建好 Skia 上下文并画一个空帧后为 **88.5 MiB**（私有 110.3 MiB）。
也就是说，在创建 eframe 可见窗口 + GL 上下文之后，<100 MiB 只剩 **11.5–12.2 MiB** 给 Skia 上下文、
全部字体、文本和静态资源；而实测仅 Skia 上下文（4.2）+ 字体映射页（20.7）+ 文本/图标（5.9）就 **30.8 MiB**。

**私有内存下限**：空壳私有已 **109.3 MiB**，因此即使把所有字体/文本都释放，Private 也无法 <100 MiB。
WorkingSet 只可能通过额外裁剪（见下）低于 100，但不代表提交内存下降。

主要可选路径（本次未实施，按可行性排序）：

1. **保留 glyph ID 的稀疏字体子集**：只保留 12 屏实际用到的字形轮廓，未用 glyph 的 loca/glyf 置空。
   cmap/hmtx/vmtx/GPOS/GSUB/字重/字形 ID 全部不变，因此像素不变；预计字体映射页 20.7 → **3–5 MiB**，
   WorkingSet 约 **99–101 MiB**（临界），但需要实现 TTF 表重建 + 复合字形依赖遍历，风险/工作量较高。
2. **渲染结果缓存 + 释放字体映射**：首帧把 2000×1250 画面留在窗口/缓存纹理，随后 `UnmapViewOfFile`
   并清空 typeface；重绘时重新映射。空闲 WorkingSet 可到 **~90 MiB**，但重绘有明确延迟/行为代价，
   且 Private 仍 ≈110 MiB。若产品接受“静态屏按帧缓存、事件重绘”的语义，这是最接近 <100 的方案。
3. **替换 eframe/glow 壳**：改用 Win32 + WGL + Skia（或已有的 `overlay` 分层窗口软件路径）绕过
   eframe/egui 的 ~88 MiB 底座；可能一次省 20–40 MiB，但等于重写窗口/输入/导航，且需要重新做十屏像素验证。
4. **构建期字体子集化**：把 assets 里的 4 个 CJK woff2 替换为 12 屏字形子集，可直接把映射页降到几 MiB；
   但需要改 `assets/`/`build.rs`（本次约束只允许改 `src/` 与 `docs/`），未做。
5. **空闲 WorkingSet 裁剪**（`SetProcessWorkingSetSize` / `EmptyWorkingSet`）：可把 WorkingSet 暂时压到
   <100，但 Private 不变、下次重绘会缺页/卡顿。本次**未采用**，因为它只改变统计口径，不是真实内存下降。

---

## 8. 代码改动与验证命令

改动（只涉及 `apps/desktop-egui/src/`）：

- `src/skia_painter/fonts.rs`：按字重懒加载 `FontSlot`；`Data::new_bytes` 去副本；
  ttf 落盘 + Win32 文件映射缓存（含不可写回退）；诊断日志。
- `src/main.rs`：主题字体延迟到 F1 开发面板（`ensure_theme_fonts`）；启动只应用视觉令牌。
- `src/skia_painter/live.rs`：Ganesh `ContextOptions` 关闭字形图集（默认 0，单张）。
- `src/skia_painter/gpu.rs`：新增私有内存采样 `process_private_mib`（诊断）。
- `src/mem_profile.rs`（新）：`TOO_MEM_PROFILE` 阶段日志/开关。
- `src/lib.rs`：注册 `mem_profile`。
- `src/screens.rs`：仅渲染阶段日志（屏幕绘制不变）。
- `src/theme.rs`、`src/skia_painter/painter.rs`：仅诊断日志（字体/图标表尺寸）。

验证：

```powershell
$env:SKIA_BINARIES_URL="file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz"
cargo fmt --check          # 通过
cargo test                 # 517 passed / 0 failed（491 lib + 26 集成）
cargo build --release      # 通过
too-desktop-egui.exe --screen chat                 # 119.2–119.4 MiB（复测）
too-desktop-egui.exe --skia-card out/card.png      # 差异 912
# 12 屏 --skia-screen（Windows 11 默认环境）：2,004–12,773（0.08%–0.51%，容差 0）
```

> 测试环境注意：DSH 沙箱禁止被测进程写系统 `%TEMP%`，`logic::lively` 等 8 个测试会因
> `create_dir_all(%TEMP%)` 权限失败；把 `TEMP`/`TMP` 指向工作区内可写目录
> （如 `apps/desktop-egui/out/test-tmp`）后 **517 passed / 0 failed**。这不是代码回归。


