# Skia 整屏迁移清单（其余屏幕照此办理）

> 先例 1：「设置 → 模型」已从 egui 画笔迁移到 **Skia GPU（Ganesh/GL）** 画笔，
> 容差 0 差异 **4,843 / 2,500,000（0.1937%，基线 0.52%）**，报告
> `docs/pixel-ref/settings-models-skia-report.md`。
> 先例 2（第二屏）：「主窗口聊天页」已迁移，容差 0 差异 **5,529 / 2,500,000（0.2212%）**，
> 报告 `docs/pixel-ref/chat-skia-report.md`；本清单 §2 的 16–21 条是这一屏新踩的坑。
> 基座与画笔能力：`docs/skia-canvas-report.md`；像素验收裁定：`docs/pixel-baseline.md`。
> 本文只记「迁移一屏实际要做的事 + 已经踩过的坑」，不含基座原理。

---

## 0. 一次迁移的 8 步（顺序不要换）

| # | 步骤 | 落点 |
|---|---|---|
| 1 | 屏幕模块只留「常量 + `pub fn draw(p: &mut Painter)`」，删掉 egui 绘制函数 | `src/<screen>.rs` |
| 2 | 在 `ScreenDef` 里挂 `skia: Some(<screen>::draw)`、`reference: Some("docs/pixel-ref/<screen>-dark.png")` | `src/screens.rs` |
| 3 | 按 §1 映射表机械替换画笔调用（先全部替换完再跑，不要边跑边改） | `src/<screen>.rs` |
| 4 | **离屏**出图 + 容差 0 逐像素比较，拿到第一个总数 | `--skia-screen out/<screen>.png --screen <id>` |
| 5 | 分类差异（文字/图标/圆弧/图片/线），先归零**文字与几何** | `python tools/classify-screen.py out/<screen>.png` |
| 6 | 文字块用质心法反推原点（亚像素），图形用超采样拟合 | `python tools/text-centroid.py` |
| 7 | 迭代到「文字/几何 0、总差异 ≤0.52%、无结构位移」 | §3 |
| 8 | 回归：`cargo test`、`cargo fmt --check`、`--screenshot` 双通道复验、写报告 | §4 |

**迭代节奏**：`--skia-screen` 一次 ≈1 s（含 GL 上下文创建 + 读写 PNG），不必开窗口。
先拿总数，再按分类打点，不要一上来就抠 AA。

---

## 1. egui 画笔 → Skia 画笔映射（实测可用）

| egui（`src/egui_pen.rs` / 屏幕内联） | Skia（`skia_painter::painter`） | 备注 |
|---|---|---|
| `p.rect_filled(rect_px(..), CornerRadius::same(r), c)` | `p.fill_rrect(rect(..), Corners::all(r), c)` | 实心块/底板 |
| 卡片 = 填充 + 内边框 | `p.border_rrect_over(rect, corners, HAIR, border, fill)` | 不透明卡片：Chromium 先填边框色再填内圆，实测最准 |
| `p.rect_stroke(rect, r, Stroke::new(0.8, c), Inside)` | `p.stroke_rrect(rect, corners, HAIR, c)` | 无填充的描边按钮（even-odd 环带） |
| `hair_h/hair_v`（0.8 CSS = 1 物理像素） | `p.fill_rect(rect(x0, y, x1, y + HAIR), c)` | 四边吸附，逐像素要求 0 |
| `p.line_segment([a,b], stroke)` | `p.line(ax, ay, bx, by, w, c)` | — |
| `p.circle_filled / circle_stroke` | `p.fill_circle / stroke_circle` | 小圆点用参考图质心反推圆心 |
| `Shape::convex_polygon(pts, fill, NONE)` | `p.fill_polygon(&pts, c)` | **不要吸附**（见坑 8） |
| `p.icon(name, x, y, size, c)`（折线+顶点圆） | `p.icon(name, snap(x), snap(y), size, c)` | 真 SVG 路径；paint offset 吸附 |
| `p.text(x, baseline, s, size, w, c)` | `p.text(x, baseline, s, size, fonts::Weight::*, c)` | **x 不吸附**、baseline 用 `pixels::baseline` |
| `text_spaced(ui, …, spacing)` | `p.text_spaced(x, baseline, s, size, w, c, spacing)` | wordmark 的 `letter-spacing:-.4px` |
| `p.image(tex_id, rect, uv, WHITE)` | `p.image_rgba(rect, w, h, &rgba, 1.0)` | 位图预缩放到目标设备像素后 1:1 画 |
| `painter.with_clip_rect(r)` | `p.save(); p.clip_rect(r); …; p.restore()` | 全屏屏通常用不到 |
| `snap()/rect_px()/baseline()` | `crate::pixels::{snap, rect_px, baseline}`（同一份） | 两套画笔共用，勿复制 |
| `ctx.pixels_per_point()` | `Painter::new(canvas, ppp)`（挂载层已处理） | 屏幕代码只写 CSS 像素 |

---

## 2. 必踩的坑（本次实测，按踩到的顺序）

1. **`CentralPanel` 有 8 点内边距**：`ui.max_rect()` 是 `(8,8)-(W-8,H-8)`，拿它当
   `PaintCallback.rect` 会让整屏内容整体错位 8 CSS 点（125% 下 10 物理像素）。
   → 截图模式（无开发面板）用 `ui.ctx().content_rect()`（整窗），**不要**给画布加平移
   （屏幕用绝对 CSS 坐标）；交互模式（有开发面板）用 `ui.max_rect()` 让 GL viewport 裁到
   中央区即可（`SkiaHost::full_window()` 与 `SkiaHost::default()` 的区别）。
2. **`DirectContext` 不是 `Send`（skia-safe 0.153）**，而 `egui_glow::CallbackFn` 要求
   `Send + Sync`。→ `SkiaLive` 放**渲染线程 thread-local 会话表**，回调只捕获 `u64` 会话 id
   （见 `skia_painter/live.rs`）。不要用 `Arc<Mutex<SkiaLive>>`（编译不过），也不要
   `unsafe impl Send`。
3. **`make_gl` 的签名与报告 §6.2 的草稿不同**（0.153.3）：
   `gpu::backend_render_targets::make_gl((w,h), sample_count, stencil_bits, gl::FramebufferInfo{fboid:0, format: gl::Format::RGBA8.into(), protected: Protected::No})`。
4. **FBO 0 用 `SurfaceOrigin::BottomLeft`**（GL 默认原点），Skia 画布 y 向下才与 egui 一致；
   离屏 surface（`--skia-screen`/`--skia-card`）仍用 `TopLeft` 便于读回。
5. **每帧前 `ctx.reset(None)`**：egui_glow 会改 viewport/scissor/blend/纹理绑定，Ganesh 不知道。
   画完 `flush_and_submit()` + `reset_gl_texture_bindings()` 把纹理绑定交还 egui。
6. **Drop 顺序**：`DirectContext` 必须先于 GL 上下文析构，否则退出时挂死。
   → `eframe::App::on_exit` 里 `host.shutdown()`；`SkiaHost` **不要**实现 `Drop`
   （它会被每个回调闭包 clone，Drop 会把会话在第一帧后删掉）。
7. **截图 DPI 必须钉死**：参考图是 `1600×1000 CSS @125% = 2000×1250 设备像素`。
   `--screenshot` 模式现在把 `pixels_per_point` 固定 1.25、客户区用 Win32 `SetWindowPos`
   钉到 2000×1250（`capture::set_client_size`），否则换台 100% 缩放的机器，采集图会是
   1600×1000、pxdiff 直接「尺寸不一致」。
8. **文字 x 不吸附**：Chromium 保留分数设备像素，Skia 逐字形量化到 1/64 设备像素
   （基座 `Painter::text_spaced` 已实现）。egui 版为了 ab_glyph 的整像素网格做过的
   `snap(x)` 补偿**必须去掉**，否则文字相位整体错半像素（本屏实测：一处 0.5 设备像素
   相位差 = 2,142 个差异像素）。
9. **基线**：`baseline(top, line_height, size)`（`src/pixels.rs`）是 Blink 行盒公式的
   唯一实现，Skia 侧直接把它当 `baseline` 传入，不要再减 ascent。
10. **图标**：`icon()` 的 paint offset 要吸附到整设备像素（`snap`），SVG 路径用
    `Path::from_svg`（基座已修多 `<path>` 相对 `moveto` 的拼接 bug：每条子路径前插 `M0 0`）。
    判断「几何是否对齐」的方法：对该图标做亚像素平移扫描，最优位移应为 (0,0)。
11. **卡片 vs 按钮**：不透明卡片用 `border_rrect_over`（两遍覆盖）；**无填充**的描边按钮用
    `stroke_rrect`（even-odd 环带）。CSS `outline` 的圆角 = `border-radius + outline-offset`
    （本屏焦点环：12 + 3.2 = **15.2**，不是元素本身的 16）。
12. **`<details>` 三角不吸附**：参考图左缘落在半设备像素（整列覆盖率恰 50%），
    吸附会让整个标记错半个物理像素（差 139 级）。顶点用参考图覆盖率反解（16×16 超采样拟合）。
13. **品牌位图**：Chromium 对 128px PNG → 26px 的缩放是**双线性族**（`image` 的
    `FilterType::Triangle` 最接近；Lanczos3 会多 30% 差异像素、最大差 33 级）。
    先缩放到目标设备像素再 1:1 画，别让 Skia 在 GPU 上任选采样。
14. **字体光学尺寸**：系统安装的 `Segoe UI Variable Display` 在 Chromium 里**不应用**
    `font-optical-sizing:auto`（只有 `@font-face` 加载的可变字体才 auto），要用 Display 族的
    默认 `opsz=36` 实例，不是字号 13（本屏 wordmark 572 → 337）。
15. **混合 CJK/Latin 长行**：CJK 段可以逐像素 0，Latin 子串可能有 ≤0.26 设备像素的
    前进量差（Chromium HarfBuzz 侧），是本屏文字残差的唯一来源 → 记为版本级残差，
    不要为它拆行硬调（会引入新的相位错位）。

> 以下 6 条来自第二块迁移屏「主窗口聊天页」（`docs/pixel-ref/chat-skia-report.md`）：

16. **`Painter` 不要传半透明 `Color32`**：egui 的 `Color32` 内部是**预乘** RGBA，而
    `Painter::paint` 会再按 `from_rgba_unmultiplied` 重建一次 → 通道被乘两遍，等效 alpha
    从 0.55 变成 0.55²≈0.30。实测 `rgba(0xc9,0xb8,0xc4,0.55)` 画出来是 (57,47,53) 而非
    (135,118,129)。→ 在半透明图元下面已知底色时，**先算好不透明合成色**再画
    （本屏头像 #877681）；若必须保留 alpha，需要在画笔层加专门的 unpremul 入口。
17. **`transform: translateX(-50%)` 容器内的元素**：Chromium 先把**变换前**的布局矩形吸附到
    整设备像素，再施加分数平移，所以实际绘制矩形是分数、且不等于 DOM
    `getBoundingClientRect`。本屏 dock/mic/stop = 561.3..826.9 / 569.3..724.5 / 734.9..818.9 CSS，
    必须用**未吸附的 `RectF::ltrb`**（用 `rect_px` 会在胶囊端帽拉出 135 级差）。
    这类容器里的 SVG 图标同样要用未吸附坐标（`icon_raw`）。
18. **`opacity` 元素按吸附后的“层矩形”绘制**：发送圆钮 `opacity:.38` 的层矩形是
    (1911,1132)-(1956,1177) 设备像素 → 圆心 (1546.8,923.6) CSS，而不是 DOM 的
    (1546.4,923.9)；按 DOM 画会留下 250 px 的圆周环带差。
19. **图标尺寸/位置从 DOM 的 SVG rect 取，不要沿用 egui 版近似值**：egui 画笔把 SVG 拆成
    折线+顶点圆，尺寸常被近似（本屏 mic 18px、打断图标 13px、权限图标 13px、名字下拉 14px、
    清空图标 x=1549.2）。Skia 用真实路径后这些 1–2px 的错位会变成 60–200 级差。
20. **头像/图像类背景按 CSS `background-size`/`position` 反解**：聊天屏头像是内联 SVG 背景图，
    定位区是 **padding-box**（32−2×0.8=30.4）→ 缩放 0.152 → 头部圆 r=22.8、圆心
    `(x+16, y+28.7072)`；身体矩形在头像外。直接画圆的解析 AA 比 egui 版 24 段折线准。
21. **egui 版为补偿光栅器做的「+1 物理像素基线」「snap(x)」全部要还原**：本屏时间分隔和
    合成器小字曾各 +0.8 CSS（质心实测 dy=+1.000），Skia 直接用 `pixels::baseline` 后归零；
    权限文字 1432.9→1432.4、打断文字 772.0→772.3125 同理。**先按 DOM/公式画，再用质心反推，
    不要继承 egui 的补偿值。**

> 另一条与验收方法有关（第 7 节）：**含圆裁剪的屏幕不要以两通道 SHA 相同作为唯一判据**。
> 聊天屏窗口/离屏两通道对参考图差异完全一致（5,529），但 PNG 有 2 px 差 1 级（头像
> `clip_rrect` 上沿，FBO 0 翻转 CTM 与离屏 TopLeft 的裁剪覆盖率舍入差）。

---

## 3. 验收标准与证据（每屏必做）

1. **数值**：`--skia-screen` 与 `--screenshot` 两条通道，容差 0，**总差异 ≤0.52%**；
   两通道对参考图的差异数应一致（含圆裁剪的屏幕 PNG 可能有 1–2 px 差 1 级，见坑 21 后的说明）；
   文字块、1px 线、实心色块 **0 差异**；圆弧/图标描边残差允许（版本级 AA）。
   实测参考：设置屏文字 1,371 px、聊天屏文字 932 px（30 个文字区域中 13 个逐像素 0；
   其余主残差是 wordmark 字体实例与数字相位）——「文字 0」指**主路径**（纯 CJK/短行）为 0，
   不是整类归零。
2. **无结构位移**：`python tools/shift-scan-screen.py` 对每个元素做 ±2 设备像素扫描，
   最优位移应全部 (0,0)；`python tools/text-centroid.py` 的 `dx/dy` 应全部 <0.15 设备像素
   （文字）/<0.3（图标/图片）。**出现整块位移就是迁移 bug，不是 AA。**
3. **分类**：`python tools/classify-screen.py` 的类别表进报告（文字/图标/圆弧/图片/点/三角/
   线/未归类），差异强度直方图一起给（说明「最小可见差异」）。
4. **回归**：`cargo test` 全绿；`cargo fmt --check` 无 diff；`--skia-card` 不得回退；
   未迁移屏（chat 等）的 `--screenshot` 不得报错。

### 常用命令（`apps/desktop-egui` 下）

```powershell
$env:SKIA_BINARIES_URL='file://C:/skia-bin/0.153.3/skia-binaries-{key}.tar.gz'
cargo build --release

# 离屏整屏（快速迭代，输出 out/<screen>.png + 热力图 + 数字 + PASS/FAIL）
.\target\release\too-desktop-egui.exe --skia-screen out\<screen>.png --screen <id>

# 窗口实拍（验收用；自动 125%、2000×1250）
.\target\release\too-desktop-egui.exe --screenshot out\<screen>.png --screen <id>

# 逐像素对比（容差 0 = 验收；容差 2 用于看「肉眼看不出」的比例）
.\target\release\pxdiff.exe out\<screen>.png ..\..\docs\pixel-ref\<screen>-dark.png --threshold 0 --out out\<screen>-diff.png

python tools\classify-screen.py out\<screen>.png
python tools\text-centroid.py out\<screen>.png
python tools\shift-scan-screen.py out\<screen>.png
```

---

## 4. 工作量参考（本屏真实数据）

| 阶段 | 实际 |
|---|---|
| 接入（live.rs + screens/main 路由 + 截图 DPI 钉死） | ≈1/3 个工作日（含 3 次返工：Send、8px 内边距、DPI） |
| 屏幕迁移（~40 文字段 + 21 图标 + 20 图元，全机械替换） | ≈1/3 个工作日 |
| 归零迭代（6 轮：文字原点/三角/焦点环/wordmark opsz/品牌位图） | ≈1/2 个工作日（每轮 1 次渲染 + 3 个分析脚本） |
| 回归与文档（测试、fmt、双通道、报告、本清单） | ≈1/4 个工作日 |
| **合计** | **≈1.5 个工作日/屏**（比 `skia-canvas-report.md` §6.4 的 2–4 周/全 9 屏估时乐观） |

> 第二屏（聊天）实测更短：绘制层机械替换 + 首次出图 ≈1 小时；归零迭代 4 轮
> （头像半透明色、egui 基线补偿、图标 DOM 矩形、变换容器分数矩形）≈1.5 小时；
> 回归与报告 ≈1 小时 → 合计 **≈0.5 个工作日**（有先例后每屏递减）。
> 聊天屏的差异构成：图标 1,613（AA）、圆弧 1,521、文字 932、图像 1,355、圆点 98。

> 迁移后单屏没有「双份维护」：egui 绘制函数已删除；仍被 chat 屏使用的 egui 画笔
> 统一挪到 `src/egui_pen.rs`，几何基线（`snap/rect_px/baseline`）在 `src/pixels.rs`，
> 两套画笔共用同一份数值。
