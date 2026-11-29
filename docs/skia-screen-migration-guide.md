# Skia 整屏迁移清单（其余屏幕照此办理）

> 先例 1：「设置 → 模型」已从 egui 画笔迁移到 **Skia GPU（Ganesh/GL）** 画笔，
> 容差 0 差异 **4,843 / 2,500,000（0.1937%，基线 0.52%）**，报告
> `docs/pixel-ref/settings-models-skia-report.md`。
> 先例 2（第二屏）：「主窗口聊天页」已迁移，容差 0 差异 **5,529 / 2,500,000（0.2212%）**，
> 报告 `docs/pixel-ref/chat-skia-report.md`；本清单 §2 的 16–21 条是这一屏新踩的坑。
> 先例 3（第三屏）：「配置向导」首屏已迁移，容差 0 差异 **2,603 / 2,500,000（0.1041%）**，
> 报告 `docs/pixel-ref/wizard-report.md`；本清单 §2 的 22–29 条是这一屏新踩的坑
> （首启触发/字标字体族/hinting/步标椭圆环/相位残差/并发共享字重表）。
> 先例 4（第四屏）：「AI 创作画布」已迁移，容差 0 差异 **9,485 / 2,500,000（0.3794%）**，
> 双通道 PNG SHA 相同，报告 `docs/pixel-ref/creation-canvas-report.md`；§2 的 30–36 条是
> React Flow 画布屏新踩的坑（点阵颜色/合成层边框/按钮吸附/原生 range/前导空格/基线/自动项目）。
> 先例 5（第五屏）：「演出工作室 · 编辑器」已迁移，容差 0 差异
> **12,773 / 2,500,000（0.5109%，基线内）**，报告 `docs/pixel-ref/show-editor-report.md`；
> §2 的 37–43 条是这一屏新踩的坑（预乘 opacity/隐藏 `<details>`/独立色板/分数虚线/裁剪/合成参考）。
> 先例 6（第六屏）：「桌面悬浮球」已迁移，容差 0 差异
> **2,095 / 2,500,000（0.0838%）**，双通道 PNG SHA 相同，报告
> `docs/pixel-ref/floating-ball-report.md`；§2 的 44–50 条是独立透明分层窗口新踩的坑
> （桌面宿主进程/透明窗参考图合成/预乘色再乘 alpha/分数背景盒吸附/灰度 A8 字形/圆角方形人物图/轨迹弧）。
> 先例 7（第七屏）：「石头剪刀布」游戏屏已迁移，容差 0 差异
> **4,508 / 2,500,000（0.1803%）**，双通道 PNG SHA 相同，报告
> `docs/pixel-ref/rps-report.md`；§2 的 51–57 条是「独立小窗口 + 素材不发布」屏新踩的坑
> （同引擎合成参考图/小窗口 media query/裸 app 崩 0xc0000005/700 字重/大幅缩小采样核/
> 半透明底仍是 LCD/圆角裁剪与 paint offset 吸附）。文字 16 个区域逐像素 0。
> 先例 8（第八屏）：「音乐模式」弹窗（角色主页 + `<dialog>` 默认态）已迁移，容差 0 差异
> **4,270 / 2,500,000（0.1708%）**，双通道 PNG SHA 相同，报告
> `docs/pixel-ref/music-mode-report.md`；§2 的 58–63 条是顶层 `<dialog>`/原生表单控件新踩的坑
> （`::backdrop` 8-bit 压暗/弹窗 border-box 吸附/弹窗打开改变底屏/letter-spacing 实际值/
> checkbox 圆盘与 800 字重 `✓`/禁用按钮整层 opacity/多代理并行构建）。
> 先例 9（第九屏）：「任务中心」右侧抽屉（覆盖在聊天页之上，空任务默认态）已迁移，容差 0 差异
> **4,110 / 2,500,000（0.1644%）**，双通道 PNG SHA 相同，报告
> `docs/pixel-ref/task-center-report.md`；§2 的 64–71 条是「非 dialog 的覆盖层抽屉」新踩的坑
> （独立实例写 data-theme 被外观 effect 改回/导览 shade 压暗整屏/焦点环属于状态/
> `.health-backdrop` 也隐藏导览问号/`--scrim` 只压暗 44..976 且 alpha 136/右贴边分数 border-box/
> 覆盖层底图必须与既有参考图同源）。
> 先例 10（第十屏）：「我的壁纸」库页（列表态 + 底部播放条）已迁移，容差 0 差异
> **3,299 / 2,500,000（0.1320%）**，双通道 PNG SHA 相同，报告
> `docs/pixel-ref/wallpaper-library-report.md`；§2 的 72–80 条是「库页 + 缩略图网格」屏新踩的坑
> （内置样本被 `source:'sample'` 过滤/SVG 被 flex 压缩后是等比居中/10px 行基线差 1 设备像素/
> 封面按「无角标文字帧」烘焙/同色边框按钮用单次填充/3×3 状态点吸附成 4×3）。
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

> 以下 8 条来自第三块迁移屏「配置向导」首屏（`docs/pixel-ref/wizard-report.md`）：

22. **首启向导不是普通路由屏，触发条件是 `settings.setupDone === false`**：全新空
    `TOO_DATA_DIR`（无 `tuling/settings.json`）会出现；已有配置时只能走「设置 → 运行方式 →
    重新运行配置向导」（写回 `setupDone:false`）或手改 `tuling/settings.json` + 重启。
    另外旧配置兜底：`setupDone === undefined` 会被写成 `true`（`tuling-chat.ts`），
    所以采集时最好**预置** `{"setupDone":false}` 的最小配置，而不是只依赖「删文件」。
23. **首启目录的主题默认跟随系统（不一定是深色）**；给参考图切深色不要用
    「写 localStorage + `location.reload()`」：reload 后 `useSetupNeeded` 的 state 请求
    只要失败一次就落到 `setNeeded(false)`，向导整屏消失（实测踩到）。直接写
    `document.documentElement.dataset.theme='dark'`（同 `appearance.ts` 的属性，无需 reload）。
24. **字标的字体族看 CSS 继承链，不要沿用同工程其它屏**：`.setup-head .wordmark` 继承
    base `.wordmark` 的 `font-family:"Segoe UI"`（weight 650），Chromium 选中静态
    **SegoeUI-Bold**；设置屏字标用的 `Segoe UI Variable Display 600` 在这里是错的。
    用 CDP `CSS.getPlatformFontsForNode` 一次确认 `postScriptName`，再生成子集 + 新字重档位。
    **静态 Segoe UI Bold 需要 hinting**：项目默认 `FontHinting::None` 下字标区 463 差异
    像素（T 墨量多 17%），局部 `Slight` 后 60；Noto Sans SC 子集无 hinting 指令，开关对它无影响
    （可用 `TextConfig` 局部开关，别改全局默认）。
25. **圆形/椭圆边框（步标、圆钮）先吸附 border-box 再画椭圆环，不要用解析 `stroke_circle`**：
    Chromium 把 22×22 的圆在 125% 下的 (1082.5,13.25)-(1110,40.75) 吸附成 27×28 设备像素，
    再画 border-box 外缘 − 1 设备像素内缘的 even-odd 环带；按 DOM 圆心/半径画解析圆会让整圈
    描边错半个设备像素（每个步标 114 差异像素，环带两侧各半分覆盖率）。吸附椭圆环后
    单步标 90（只剩 m152/m153 的椭圆 AA）。需要 `PathBuilder::add_oval` ×2 + `EvenOdd`。
26. **DOM `Range.getBoundingClientRect()` 的逐字符 x 是页面绝对坐标**：与整形结果对照时
    要减去行盒/文本节点起点（本屏字标 span 起点 52，末字符绝对 129.088 = 相对 77.088；
    直接拿 129.088 断言会得到「字宽只有一半」的假 bug）。
27. **Latin 子串的质心偏 0.15–0.26 设备像素时不要平移**：那是 LCD 相位/hinting 的墨迹质量差，
    不是原点误差。本屏硬件行质心 dx=−0.150、跳过按钮 +0.177，按质心反向平移 0.12–0.14 CSS
    后总差异 2,603 → **5,328**（整段落进另一个 1/4 相位桶）——只按公式/DOM 画，残差记版本级。
28. **`fonts.rs` 是多个迁移屏共享文件**：新增 `Weight` 档位会移动后续档位的下标（本轮并发
    新增 `SemiBold550` 与 `WordmarkBold`，`ALL_WEIGHTS` 从 5 → 7），三个 `OnceLock<[…; N]>`
    必须跟着改；合并后必须以 `ALL_WEIGHTS` 为准**复跑所有已迁移屏**（本屏合并后复跑
    settings-models/runtime/chat/wardrobe，数字不变）。新字体的子集/实例生成脚本要一并入库
    （本屏 `segui-bold-wordmark-700.ttf` 已加进 `tools/build-fonts.py --write`，
    源为 `C:\Windows\Fonts\segoeuib.ttf` 的 ASCII 子集）。
29. **参考图重采不是字节确定的**：同一向导页两次 `page.screenshot()` 只有品牌位图
    （128→30 的 Chromium GPU 缩放缓存）不同——实测 30×30 区域内 497 px、max 17，
    其余 2,499,503 px 完全一致；静态屏对参考图的总差异因此 2,603 → 2,629。
    **固定参考图后不要随手重采**。重采时窗口必须在前台：被其它实例遮挡的 Electron 窗口
    合成器不出帧，`page.screenshot()` 会一直等到 30 s 超时（`page.bringToFront()` 不够，
    需 Win32 `SetForegroundWindow`；`--screenshot` 的 PrintWindow 通道不受影响）。

> 以下 7 条来自第四块迁移屏「AI 创作画布」（`docs/pixel-ref/creation-canvas-report.md`）：

30. **React Flow 点阵的实际颜色不是 `--generation-grid`，尺寸也不是简单的 1 CSS 圆**：
    CSS 里 `.react-flow__background-pattern.dots`（0,2,0）压过
    `.react-flow__background pattern circle`（0,1,2），计算 fill 是 React Flow 默认
    `#91919a`；且 SVG pattern 的 1 CSS 圆在 125% 下覆盖率与 `fill_circle` 不同
    （参考中心 0.58、直接画圆 0.73）。按**四种亚像素相位的 3×3 设备像素覆盖率**反解后，
    点阵区域 0 差异（本屏 2,646 个点，省下约 7,500 px）。
31. **React Flow 的节点/节点工具条/合成器在独立合成层里，边框不做整设备像素吸附**：
    1px 边框（computed 0.8 CSS = 1 设备像素）落在半像素时会按两行/两列各 ~50% 覆盖率画；
    而外壳和 React Flow 的浮层 `Panel`（`.canvas-toolbar`/`.canvas-view-tools`）会吸附。
    两类矩形不要共用 `rect_px`；合成层内用 `RectF::ltrb` 直画，并按参考图还原
    **非对称边框带**（合成器左/右外侧 39 内侧 50、上/下整行 65），节点体/工具条同理。
32. **同一合成器内 `<button>`/表单控件的绘制盒会吸附，`div` 不会**：提交按钮实际绘制盒
    比 DOM 右移 0.4 CSS（1034.5..1146.5 设备像素）、虚线添加按钮垂直吸附而水平半像素、
    关闭按钮 20×20 圆角背景落在半像素。直接按 `getBoundingClientRect` 画会多出 1 像素边；
    用参考图的按钮边（半覆盖列）反推绘制盒。
33. **原生 `input[type=range]` 不是 CSS 矩形**：轨道吸附到整设备行（本屏 4 行），滑块在
    125% 下是 13×17 设备像素、左右边缘半覆盖。按 CSS 的 10×14 直接画会让轨道/滑块整块
    AA 差异（本屏 846 px）。
34. **`<small> 秒</small>` 的前导空格在 DOM range 的 x 里**：`Range` 给出的文本节点起点
    含这个空格；只画 `秒` 会左移约 2.75 设备像素（本屏直接画导致 175 px）。要么带空格画，
    要么按字形反推。
35. **垂直居中的 `input`/标题行盒不能用 `Range` 的 inline 顶**：项目名 input 与「项目」
    标题的 baseline 要取块盒顶（本屏各差 1 设备像素，漂移约 570/222 px）。先按块盒 + line-height
    算，再用质心反推；不要用换行盒顶。
36. **「无项目」时原版会自动建默认项目，参考图是数据态**：独立数据目录
    `generation_projects=0` 时，打开 AI 创作会执行 `createGenerationProject()`
    （`新的创作`：文字输入→视频生成→生成结果），并自动保存；「待安装」「准备模型」
    等文案随 H3 runtime 状态变化。采集时如实记录该状态，不要把「空画布」当默认状态；
    参考状态行要写进报告，避免换机器复验时误判。

> 另一条与验收方法有关（第 7 节）：**含圆裁剪的屏幕不要以两通道 SHA 相同作为唯一判据**。
> 聊天屏窗口/离屏两通道对参考图差异完全一致（5,529），但 PNG 有 2 px 差 1 级（头像
> `clip_rrect` 上沿，FBO 0 翻转 CTM 与离屏 TopLeft 的裁剪覆盖率舍入差）。

> 以下 7 条来自第五块迁移屏「演出工作室 · 编辑器」（`docs/pixel-ref/show-editor-report.md`）：

37. **`opacity<1` 是预乘 8 位两步合成，不是简单 alpha 混合**：`premul=round(fg·a/255)`、
    `out=premul+round(bg·(255−a)/255)`（a=round(opacity·255)）。用
    `round(fg·α+bg·(1−α))` 会在实心块上差 1 级（本屏工具格 36 vs 35、发布按钮
    103,64,78 vs 104,65,77，各 3,000+ px）。**层内文字**还要用灰度 AA（Chromium 对
    `opacity<1` 层关闭 LCD），墨色先按 `over(ink, under, α)` 算成不透明最终色。
38. **DOM 矩形不能判断可见性**：`<details>` 关闭时，其内容（如本屏「快速开始」起始卡）的
    `getBoundingClientRect` 仍然非零、文本节点也有行盒，但截图里不渲染。以截图或
    `checkVisibility()` 为准（多画一张隐藏卡 ≈4,000 px）。
39. **一个屏可能自带独立色板**：`.sequence-preview` 在 `themes.css` 里覆盖了 15 个令牌
    （显示器岛固定深色、不随主题变），必须给该区域单独建色板；混用 Studio v6 令牌会整块
    差 1–2 级。
40. **变量字体的字重要逐屏补齐**：CSS `font-weight:550` 要生成 550 静态实例（600 每段差
    100+ 级）；`✓` 这类符号要 800 实例的**子集**。注意 `woff2-patched` 可能解不开
    fontTools 生成的 woff2 子集（报 `Invalid Woff2 File Stream truncated`），存成 ttf
    （1–11 KB）即可。
41. **`transform: translateX(±Npx)` 的元素会被祖先 `overflow:clip` 裁掉**：本屏播放头三角
    （translateX(-7px)，lanes 左边界在 x=372）只剩右半边，瞬时片段（translateX(-12px)）
    左半也消失。按裁剪后的形状画，并给 lanes `save/clip_rect/restore`；否则标签列会多出
    整块像素。
42. **1px dashed 边框不是整设备像素对齐**：1.25 缩放下 Chromium 的虚线有分数起点与漂移
    （本屏标签列起点 280.0/周期 5.028、轨道区 ~470.1/周期 5.006、实线长 3 物理像素）。
    整像素 3/2 画法每 5 列错 1 列（983 px）；用分数起点的矩形交给 Skia 解析 AA 后残差
    只剩 8 位取整噪声（~590 px）。同理，2px 粉底边在层合成后实测比 `--pink` 低 1–2 级，
    可直接用实测色。
43. **合成参考图要最小且留证**：本屏没有现成演出项目、也没有原生桌面交互运行器
    （`desktop.layout` 失败），参考图=「新建演出」的空白草稿 + **只移除 `position:absolute`
    的错误浮层、替换一句状态行文案**（都不引起回流）。真实错误态截图另存
    `out/show-editor-real-error.png`，报告里如实记录。

> 以下 7 条来自第六块迁移屏「桌面悬浮球」（`docs/pixel-ref/floating-ball-report.md`）：

44. **桌面分层窗口不在主窗口 DOM 里，正常运行时也拿不到 CDP target**：原版悬浮球/面板由
    `InteractionLauncher` 创建；`desktopHost` 存在时它们属于桌面宿主子进程（没有调试端口），
    只有 `--smoke --desktop-check` 且 `TOO_WARDROBE_CHECK_SCOPE=interaction` 时才是主进程里的
    本地窗口。采集用 check 模式 + 主进程 Node inspector：在 `runInteractionCheck` 入口按行号
    打断点（`out/main/index.js`），`Debugger.evaluateOnCallFrame` 暂存 `launcher2`/`core2`，
    把 `launcher.dispose/report`、`core.desktop.stop`、`app.exit/quit` 打桩后 resume；
    检查失败后实例仍活着，再自己 `launcher.action({type:'panel',open:true,tab:'chat'})`
    打开面板、`BrowserWindow.setBounds/showInactive` 把两个窗口调到真实尺寸。
    本机没有 Explorer 桌面子窗口（原生 `SetParent` 返回 5），原版 interaction-check 的
    `SHELLDLL_DefView` 子窗口断言必然失败——没有这段打桩就采不到球/面板。
    桌面装扮 apply 还需要 Lively 壁纸引擎，check 模式会在 `runInteractionCheck` 开头把
    `backend.apply/settings/stop` 打桩，正好绕开（独立数据目录里先导入一张样例图并
    `desktop.library.add` 到 `shirt-v1`，否则 `empty_outfit`）。
45. **透明分层窗口的参考图必须自己定义「桌面」**：球窗口 400×548 CSS 只有右下 56×56 圆域
    有内容，面板窗口 400×480 是另一块窗口；原版没有「一块屏」的背景。参考图 = 两个窗口
    的 CDP 实拍（`page.screenshot({omitBackground:true,scale:'device'})`），按原版
    `interaction-geometry.ts` 的默认位置（1600×1000 工作区、右下 24px、面板右对齐、
    与球间距 12px）合成到 `--shell` 纯色桌面。**不要用 `desktopCapturer` 的壁纸**：
    底图不可复刻。合成脚本 `tools/compose-floating-ball-reference.py`；原始两窗 PNG
    （`out/floating-ball-orb.png`、`out/floating-ball-panel.png`）一起留证。
46. **`Color32` 内部预乘：半透明色不要先 `from_rgba_unmultiplied(...).r()` 再乘 alpha**：
    品牌弧 `opacity:.65` 若按 `Color32::from_rgba_unmultiplied(0x7e,0xce,0xf4,166)` 取通道、
    再 `Color::from_argb(166,...)`，alpha 会被乘两次（.65→.42，弧实测 (80,104,123)
    vs 参考 (109,151,179)，整条弧 ~200 px 差）。改成传**不透明令牌色 + 单独 alpha**，
    由 `Color::from_argb(a, opaque.r/g/b)` 一次预乘。与坑 37 的「预乘 8 位两步合成」同源。
47. **分数背景/边框盒先吸附整设备像素再画**：1.25× 下 tab pressed bg（1740.25..1792.75 ×
    545.5..580.5）、textarea（底边 1019.5）、发送钮（979.5）都是分数；Chromium 把背景/
    边框盒吸附（textarea 底边画到 1020、发送钮从 980 起），按 DOM 直画会在边缘多出半覆盖
    行/列（三处约 1,000 px）。用 `snap` 四边后再 `fill_rrect/border_rrect_over`。
    **文字仍然不吸附**（坑 8）。
48. **`opacity<1` 层里的文字是灰度 AA，而且 Chromium 的 A8 字形比 Skia 更「肥」**：
    本屏禁用按钮文字（`清空历史` .45、`语音对话` .38）参考墨量多 ~18%、峰值覆盖率
    0.92 vs 我们的 1.0；用 `Font::get_path` + 路径解析 AA 比 glyph mask 略好，但仍有
    832 px 残差（max 30）。**不要**用加粗（500 更差）或 0.1px 描边硬凑（只降 2 px）；
    记为版本级字形光栅化残差，并在报告里把「文字 0」限定为主路径（纯 CJK/短行）。
49. **256px 人物图是圆角方形，必须按 `.orb-core` 的 24px 圆裁剪**：`icon-256.png` 的粉色
    内容是 squircle（对角半径 141 px），直接画 44×44 会露出方角（对角半径 30.4 设备像素，
    max 158）；`clip_path(circle 24px)` 后归位。缩放用原图 + `Linear`/`MipmapMode::Nearest`
    最接近 Chromium（256→55：Linear+Linear 1023、Linear+Nearest 614、Linear+None 1204、
    cubic 1201）；不要预缩放 55 再 1:1（目标框在设备像素上是半像素，会错位）。
50. **SVG 圆环的 dasharray 要换算成路径长度，用一段圆头弧画**：`.orb-brand-arc`
    `stroke-dasharray:18 160; stroke-dashoffset:54`、r=25.5（CSS 用户单位，非设备像素）。
    圆周长 2πr=160.221，可见 dash 在路径长度 124..142 → 角度 278.615°..319.062°；
    用 `PathBuilder::arc_to` + round cap 画一段即可（起点 3 点钟、顺时针）。轨道
    `stroke-opacity:.24` 与品牌弧 `opacity:.65` 叠在同一半径上：先画轨道再画弧，弧的
    颜色要按「叠在轨道色上」实测（参考 (109,151,179)），否则只按画布底色算会差。

> 以下 7 条来自第七块迁移屏「石头剪刀布」（`docs/pixel-ref/rps-report.md`）：

51. **原版「独立小窗口」屏可能根本打不开：先证明原路不可达，再用同引擎合成参考图**：
    猜拳素材不随开源版发布（`resources/rps-game/` 只有 catalog.json + README，没有
    `media/*.mp4`）→ 主进程 `rpsMediaPresent=false` → 从不 `new RpsGame` →
    `rps.start` 永远返回 `rps_unavailable`，控件窗（`kind:'rps-controls'`）不存在。
    合成方式：原版 **14 个样式表**按 `main.tsx` 顺序注入 + 真实素材 + `rps-game.tsx`
    的真实 DOM（默认开局态）+ 原版窗口几何（`rpsControlsBounds()` 真算：252×336 @
    (20,332)）+ 视频层用视频窗自己的 `--desktop-loading-bg` 铺满（无视频帧，素材缺失）。
    报告必须写明「参考图是合成的、不是实拍」以及原路不可达的证据行号；若日后素材随包
    发布，重采重跑。
52. **`@media` 按视口求值：小窗口（252 CSS 宽）的布局在大合成页里会走错分支**：
    `rps-game.css` 的 `@media(min-width:360px)` 会把列式布局切成 `1fr auto` grid
    （标题竖排、三个出拳按钮排成一行、按钮图 31×35 而不是 39×43）。合成时**只**把这一个
    media query 的上界改到 3600px（其余样式原样）；另一种方案是把控件窗放进
    **252×336 iframe**（iframe 视口=真实窗口视口）。两法逐像素 0 差、可互为校验
    （`out/rps-iframe.png`）。不要改 DOM 结构去凑布局。
53. **Electron 44 用「应用目录」形式启动裸 app 会在浏览器进程初始化时 0xc0000005 崩溃**：
    自建采集壳必须传 **main.js 文件路径**（`electron.exe main.js`）；传目录
    （即使 package.json 有 main）本机 3/3 崩在 `electron.exe+0x7cc060b`，`whenReady`
    永不触发。另：`ELECTRON_RUN_AS_NODE` 必须清掉（DSH 会话默认 1，会变 Node 模式报
    `bad option: --no-sandbox`）；`frame:false` 无边框窗口在 Win11 上 `innerWidth/innerHeight`
    会多 2px，截图用 `clip:{x:0,y:0,width:1600,height:1000}` 裁齐。
54. **`<b>` 的 UA 样式是 `font-weight:bolder` → 变量字体 700 实例，650 替不了**：
    项目 `font-synthesis:none`，不会合成加粗。700 与 650 的 **advance 只差 0.14 设备
    像素**（`0` @23px：16.97 vs 16.82）、墨量像素数几乎相同（240 vs 238），靠 advance
    或墨量判断会漏；逐像素光栅差异 >100 px。共享 `fonts.rs` 没有 700 时，生成
    「0-9 子集 + wght=700 实例」的 ttf 在屏内本地加载（**别改共享字重表**，避免与并发
    代理争用 `ALL_WEIGHTS` 下标）。`woff2-patched` 解不动 fontTools 子集+实例化产物
    （`Invalid Woff2 File Stream truncated`），存 ttf。
55. **Chromium 对 1254²→48.75 设备像素的大幅缩小是 box-mipmap + 三线性，不是单次双线性**：
    对参考图逐像素拟合：mipmap LOD=4.5（=1/16 与 1/32 各半）最优（SAD 1.34–2.18 级，
    max 29–39），纯双线性 SAD 4.5+。做法与坑 13 同族：离线缩到 **49×49 设备像素**并
    合成到底色，Rust 侧 1:1 绘制（设备矩形整数对齐 → Skia 不再二次采样；实测「渲染 =
    烘焙素材」逐像素相同）。这类图像区会成为整屏最大残差（本屏 3,818 px / 84.7%），
    报告单列「图像采样核残差」，不要为它改几何。
56. **半透明面板底的文字仍然是 LCD 亚像素 AA，不要切灰度**：`--rps-glass` 是
    `rgba(40,35,43,.68)`，但参考图的 `猜拳`/比分/页脚都有 ClearType 彩边
    （如 (244,232,227)、(249,223,203)）。用画笔默认 `SubpixelAntiAlias` 后 16 个文字
    区域**逐像素 0**；看到半透明底就改 `Edging::AntiAlias` 会让整屏文字差几千。
57. **`#root{border-radius:18px;overflow:hidden}` 的圆角裁剪要一起复刻；SVG/位图的
    paint offset 要吸附而文字 x 不吸附**：控件窗 `#root` 与面板同半径，圆角处覆盖率是
    两次相乘（参考角部比单次绘制淡）。屏内 `save + clip_rrect + … + restore` 后，
    面板四角残差 480→264 px、max 37→17（剩 264 是裁剪掩膜 AA 的版本级差）。
    另外 lucide `X` 的 paint offset 从 (293.375,437.875) 吸附到 (293,438)：图标残差
    47→30、max 70→35 —— 与坑 8（文字 x 不吸附）并不矛盾：**替换元素吸附、文本不吸附**。

> 以下 6 条来自第八块迁移屏「音乐模式」弹窗（`docs/pixel-ref/music-mode-report.md`）：

58. **`<dialog>::backdrop` 是整屏 8-bit alpha 合成，弹窗 border-box/内部分隔线都要按设备吸附值画**：
    `rgba(0,0,0,.58)` 的 8-bit alpha = 148，参考图整屏实测
    `round(base × (255−148)/255)`（Skia 的 SrcOver 与此逐像素一致，弹窗外的差异只来自底图本身）。
    弹窗 DOM 高 319.7 CSS，Chromium 把 border-box 吸附为设备 650×400（y 425..825），外框
    1 设备像素；标题栏底边/偏好区上边由 DOM 的 410.95/585.25 吸附到**设备行 513/732**
    （按小数画会在线两侧各半覆盖，整屏多 2–3 千像素）。**先量参考图的整像素边，再写常量**。
59. **弹窗打开会改变底屏 DOM：复用其它已验收屏做背景时要检查全局浮层**：原版任意
    `dialog[open]` 时 `guided-tour.tsx` 的 `currentTour()` 会把目标置空 → 顶栏 `TourButton`
    不渲染，右侧工具组（右对齐 flex）少 28px 按钮+4px gap，`::before` 分隔线从 1347.2 右移到
    1379.2，月亮/设置/状态点不动。直接复用 `wardrobe::draw` 会有 173 px 差；用新增的
    `draw_without_tour`（默认 `draw` 行为不变）后归零。其它屏的背景浮层（toast/邀请卡/
    TourButton）都要在「弹窗态参考图」里重新核对一遍。
60. **`letter-spacing` 的 computed 值 ≠ Blink 实际排版值**：`.eyebrow` 的 `.06em × 11px`
    `getComputedStyle` 报 **0.66px**，但实际按 **0.65px** 使用（LayoutUnit/浮点取整）；
    0.66 会让 `t`/`o` 两个字形落进相邻的 1/64 设备像素相位桶，一行 Latin 差 **100 px（max 61）**，
    0.65 后整行**逐像素 0**。小字号字距先做 ±0.01px 扫描，不要相信 computed 字符串。
61. **`input[type=checkbox]` 是自绘控件：圆盘半径要按吸附后的设备盒算，`✓` 是 800 字重的
    TooDesktopSans（不是 Segoe UI Symbol）**：14×14 + `border-radius:8px`（CSS 夹到 7px），
    但 Chromium 把 border-box 吸附成设备 18×18、圆角按 **9 设备像素**画 → 圆心设备 (1288,778)。
    按 DOM 的 8.75 画整圈差 83 px；按 9 画只剩 48 px 版本级 AA。`content:"✓"` 的 CDP
    `CSS.getPlatformFontsForNode` 返回 `Noto-Sans-SC-Bold, isCustomFont:true`（本项目变量字体
    800 实例），`::after` 宽 9.55px = 734/1000×13 可反推；该字重实例的 woff2 在
    `woff2-patched 0.4` 上建不起 Typeface，**离线解成 ttf 屏内本地加载**（不动共享字重表）。
    基线 = grid 项顶 616.05 + (13−1.448×13)/2 + 1.16×13 = **628.218**（墨迹 bbox/质心逐像素一致）。
62. **`button:disabled{opacity:.38}` 的整层合成：Chromium 用 8-bit alpha 96 + round，
    Skia `save_layer_alpha` 要 97 + floor 才等价**：alpha=96 时整个按钮底暗 1 级（本屏 4,116 px）。
    层的绘制盒要吸附（DOM x=703.5 → 704、高 40 设备行），但**层内文字/图标的 x 仍用 DOM 分数值**
    （Play 575.6、文案 595.6），不要跟着背景盒一起吸附。这是「坑 37 预乘 opacity」的控件版。
63. **多个代理并行迁移同一 crate 时，构建/共享文件的约定**：`cargo build` 会因另一个进程正在
    运行 `target/release/too-desktop-egui.exe` 报 `拒绝访问 (os error 5)`——重试即可（不要删
    target）；`cargo test` 也可能被别的屏的 WIP `#[cfg(test)]` 代码编译错挡住——**消息通知对方，
    不要改别人的文件**。共享 `assets/icons.json` 只**新增**本屏图标条目；共享 `fonts.rs`
    字重表不动（坑 28/54），单字形/特殊字体在屏内 `include_bytes!` 本地加载。
    验收时 `cargo fmt --check` 用 `rustfmt --check --config skip_children=true <本屏文件>`，
    因为整 crate 的 fmt 会被并行屏的 WIP 文件影响。

> 以下 8 条来自第九块迁移屏「任务中心」抽屉（`docs/pixel-ref/task-center-report.md`）：

64. **独立实例采集深色主题必须走原版外观控件，不能只手写
    `document.documentElement.dataset.theme`**：原版 appearance effect 会按系统主题（本机浅色）
    把它改回去，且顶栏 Moon/Sun 图标按 JS 的 `appearance.resolved` 选——手写 dataset 后拍出来的
    是「深色底 + Sun 图标」，与 `chat-dark.png` 差 1,779 px。正确做法：
    `page.locator('.appearance-control select').selectOption('dark')`，再断言
    `dataset.theme==='dark' && select.value==='dark'`。同类「参考图与另一屏同源」的采集都要
    走应用自己的状态入口，不要直接改 DOM 属性。
65. **导览层（`.guided-tour-shade`）会压暗整屏：拍参考图前要轮询到「连续 ≥2 s hidden」**。
    导航/数据变化后导览可能延迟 ~1 s 才启动；只检查一次就截图，底图与既有参考图差 **98.42%**
    （整屏被 `--modal-backdrop` 压暗，肉眼只看到“偏暗”）。把「等导览消失」封装成轮询
    （250 ms 间隔、连续 2 s 隐藏才返回），底图与参考图都过这一关。
66. **焦点环属于「状态」不是「装饰」：`Drawer` 挂载会把焦点移到关闭按钮**（
    `panel.querySelector('button').focus()`），侧栏「聊天」激活行的 `:focus-visible` 2px 焦点环
    因此消失。复用其它已验收屏做底图时，必须给「弹层打开态」提供去掉焦点环的变体
    （本屏 `chat::draw_under_overlay`；与坑 59 的「打开弹窗改变底屏 DOM」同族）。
    证据：`out/task-center-background.png` 对 `chat-dark.png` 只差焦点环 1,300 px + 2 px delta=1。
67. **任务中心这类 `Drawer` 不是 `<dialog>`，但同样会隐藏导览问号**：`guided-tour.tsx` 的
    `dialogOpen()` 选择器是 `dialog[open], [role=dialog][aria-modal=true], [role=alertdialog],
    .health-backdrop` —— 抽屉根节点正是 `.health-backdrop`。因此顶栏 `TourButton` 不渲染，
    工具组分隔线从 1347.2 右移到 **1379.2**（右对齐组里月亮/设置/状态点位置不变）。
    只按「dialog[open]」判断会漏掉这类覆盖层。
68. **`.health-backdrop` 不是整屏遮罩，`--scrim` 也不是 58%**：
    `top:44px;bottom:24px` 让 `--titlebar-height` / `--statusbar-height` 两条带保持原亮度；
    `--scrim:#0008` 的 8-bit alpha 是 **136**（不是 `--modal-backdrop` 的 148）。
    实测 `round(base×(255−136)/255)` 与 Skia SrcOver 逐像素一致：chat 屏 5,529 的残差压暗后
    自然衰减到 2,860，且 **2,860 全部落在 chat 屏自身的差异掩膜内（ours ∧ ¬chat = 0）**——
    这是「压暗合成没有新增差异」的强证据（α 差 1 会在纯色区产生几十万像素差）。
69. **右贴边抽屉的 `border-box` 左缘是分数设备像素**：390 宽的 `.health-panel` DOM x=1210 →
    设备 1512.5，Chromium 吸附到设备列 **1513**（CSS 1210.4），底板从 1514 起。用
    `pixels::rect_px` 画「填充 1210..1600 + 左边框 1210..1210.8」正好得到「边框占 1513、
    填充从 1514 起」的实测结果；按 DOM 未吸附矩形画填充会在左缘多一道半覆盖列。
    另：抽屉宽 390（不是 `.health-panel` 基类的 415）、`padding:0 22px 24px`、
    关闭按钮 28×28（不是 `.studio-modal .icon-button` 的 32×32）、标题 12px/500。
70. **覆盖层屏的底图必须与既有参考图同源**：任务中心没有独立路由（底图 = 当前页），采集时要用
    与 `chat-dark.png` 完全相同的 DOM 种子（`capture-reference-chat.mjs` 的 `seedConversation`），
    并在打开抽屉后确认种子节点仍在（React 重渲染可能清掉注入节点：本屏实测 9 行仍在）。
    否则「差异」里会混入底图状态差，无法把残差归因到抽屉本身。参考图里 `generationJobs=[]`
    是独立数据目录的默认值，换机器复验前先确认没有历史任务（有任务卡时本屏基线不适用）。
71. **杀软假阳性会让 `cargo test`/`cargo build` 卡在构建脚本链接（LNK1104）**：本机本机安全软件把
    `target/release/build/too-desktop-egui/<hash>/out/too_desktop_egui-<hash>.exe`（62 MB）
    隔离后，链接该构建脚本报 `LNK1104: 无法打开文件 …`；`del`/`rename` 同样被拒，且
    `Get-Process`/`tasklist` 找不到任何占用进程——同时
    `C:\ProgramData\Huorong\Sysdiag\Quarantine\` 会多出一个同尺寸（+16 字节头）的新文件。
    这不是代码问题：用 `CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=1`（换构建脚本指纹路径）
    即可继续构建/测试；长期解法是给 `target/` 加杀软白名单。**不要**为此删 `target/` 或改
    `build.rs`，也不要误判成「并行屏 WIP 挡住测试」（那是坑 63 的编译错，这里是链接错）。

> 以下 9 条来自第十块迁移屏「我的壁纸」库页（`docs/pixel-ref/wallpaper-library-report.md`）：

72. **「我的壁纸」的数据种子不能用内置样本的 `source:'sample'`**：壁纸库把内置内容过滤掉
    （`desktop-library.tsx:48`：`assets.filter(a => a.kind!=='audio' && a.source!=='sample')`），
    独立数据目录里 `resources/samples/*.png` 若以 sample 入库，「我的壁纸」一张都不显示（落到空态）。
    用渲染进程的 `window.too.request({type:'assets.import', paths})` 走原版导入（`source:'import'`），
    脚本要可重入（比较 `.desktop-cover` 数量，够了就跳过）。
    另：仓库 `resources/samples/` 的文件名是 **GBK 乱码**（UTF-8 名被按 GBK 解码，含私有区替换
    字符；如 `… 路 ……png` 里的「路」就是 `·` 的乱码），三个文件用 iconv 反解后分别是
    `浮光 · 苔绿.png` / `潮汐 · 雾蓝.png` / `暮色 · 赤陶.png`；采集前按原名复制进数据目录，
    否则参考图里是乱码标题。
73. **参考帧的深色主题要让 React 状态本身是 dark（坑 64 的第二种做法）**：
    `document.documentElement.dataset.theme='dark'` 只在 appearance 的 layout-effect 不再触发时有效；
    实测运行中会被写回 `light`，且顶栏外观图标按 JS 状态选（浅色时是 Sun）。做法：
    `localStorage.setItem('too-desktop.appearance.v1','dark')` → `page.reload()` → 等 `.app-shell`
    → 断言 `dataset.theme==='dark'`；截图前再断言一次。独立数据目录预置
    `tuling/settings.json`（`setupDone:true`）跳过首启向导（坑 22）。
74. **`too-asset://` 虽是 `supportFetchAPI+corsEnabled` 的特权协议，渲染进程 `fetch()` 仍失败**：
    `fetch('too-asset://media/<id>/thumb')` 报 `TypeError: Failed to fetch`。取缩略图改从原版
    自己写盘的文件读：`<TOO_DATA_DIR>/assets/<file>.thumb.png`（与 `<img>` 显示的同一份字节），
    `<id>→<file>` 用 sqlite `assets` 表（Node 22 内置 `node:sqlite` 即可，无需加依赖）。
75. **被 flex 压缩的 SVG 是「等比 + 居中」，不是拉伸**：`.search-field`（`display:flex`）里
    14×14 的 lucide Search 被 input 的固有宽度压成 **12.4125×14** 的盒子，但 SVG 默认
    `preserveAspectRatio="xMidYMid meet"` → 图形按 `min(w,h)` 等比缩放（12.4125）并垂直居中
    （`(14−12.4125)/2 = 0.79375`）。按 14×14 等比画多 107 px、按横向压缩画多 90 px；
    正解是 `size=12.4125、x=snap(1378)、y=182.4`（含居中偏移）。
76. **10px 文本行的基线比 1.16em 公式低 1 设备像素**：本屏 8 个 10px 区域（3 个封面角标
    `静态` / 3 个尺寸行 `1920 × 1080` / 播放条副文 / 计数 `0`）里 7 个质心一致 dy=+1.000
    （第 8 个量太小、扫描不敏感，同一修正后也归零），12/11/13px 行都是 0。
    在屏内 `text_base` 对 size=10 补 1 设备像素（不要改全局 `pixels::baseline`）。
77. **同色边框 + 背景的按钮：单次 `fill_rrect` 最准，不要把坑 11 的卡片写法搬过来**：
    `导入壁纸` 的 border-color 与 background 同为 `--primary-bg`（圆角 8px、边框 1 设备像素）。
    同一参考帧实测：单次 `fill_rrect` 圆角边缘 **100 px（max 13）**；`border_rrect_over`
    （填边框色 + 填内圆）100 px（max 14）；`fill_rrect` + `stroke_rrect`（边框环带）反而
    **116 px（max 68）**——Chromium 对「边框色 == 背景色」的按钮没有把两次覆盖率叠加出来，
    环带写法会在整圈多出半覆盖。结论：**同色边框用单次填充；边框色与底色不同（卡片）才用两遍覆盖。**
78. **3×3 的小方块会被 Chromium 吸附成 4×3 设备像素，7×7 圆点的圆心要按帧取**：
    `i.status-mark`（3×3 CSS）画成设备列 1805..1808、行 15..17；`raw()` 会留半覆盖
    （11 px，max 111），`rect()`（四边吸附）后归零。`.settings-dot`（7×7 圆）圆心本屏实测
    (200.8,947.6)，比衣橱屏的 (200.6,947.4) 右/下各 0.2——同一 DOM 在不同帧的栅格化有差，
    以本屏参考图质心为准（别跨屏复制像素级常量）。
79. **库页的两条布局前提要先读 CSS 再画**：① `.app-footer` 在非 generating 页是
    `display:none`（`redesign.css`），所以工作区高 **892**、播放条 64、**不要画 24px 底栏**；
    ② 窗口恰 1600 CSS 宽时 `@media(min-width:1600px)` 命中，`.desktop-cover-grid` 是 **4 列**
    （列宽 (1312−3×18)/4 = 314.5，第三列左缘 921 → 设备 **1151.25** 分数起点）。
80. **封面缩略图按「无角标文字帧」烘焙，文字画在烘焙底盒上**：缩略图 640×360、CSS 目标框
    314.5×176.9（分数设备起点）且被 12px 圆角裁剪，Chromium 的 GPU 缩放核不可复现（坑 13/55）。
    采集时先拍参考帧，再把 `.desktop-cover-kind` 的文字设为 `color:transparent`（**保留底盒**）
    并隐藏其 SVG，拍第二张；按整设备像素（floor 左/上、ceil 右/下）裁 394×222，Rust 侧
    `draw_image_rect` 到同样的整设备矩形（1:1）→ 封面（含圆角/1px 边框环/角标底盒）**逐像素 0**，
    角标文字与图标仍由 Skia 绘制在底盒上（**不要重绘底盒**，否则 AA 边缘二次合成）。
    同类图标的 `<rect>`/`<circle>` 要先转成 path `d` 再进 `assets/icons.json`（只存 d）：
    圆角矩形用 `M5 3H19A2 2 0 0 1 21 5V19A2 2 0 0 1 19 21H5A2 2 0 0 1 3 19V5A2 2 0 0 1 5 3Z`，
    圆用两段 A 弧。

---

## 3. 验收标准与证据（每屏必做）

1. **数值**：`--skia-screen` 与 `--screenshot` 两条通道，容差 0，**总差异 ≤0.52%**；
   两通道对参考图的差异数应一致（含圆裁剪的屏幕 PNG 可能有 1–2 px 差 1 级，见坑 21 后的说明）；
   文字块、1px 线、实心色块 **0 差异**；圆弧/图标描边残差允许（版本级 AA）。
   实测参考：设置屏文字 1,371 px、聊天屏文字 932 px（30 个文字区域中 13 个逐像素 0；
   其余主残差是 wordmark 字体实例与数字相位）、配置向导首屏文字 971 px（20 个区域中 9 个
   逐像素 0；主残差是硬件行 Latin 数字与 5 个步标数字的 hinting 相位）、创作画布文字
   943 px（wordmark 337 / `动作描述` 221 / `768P` 147；纯 CJK 主路径 0）、我的壁纸文字
   429 px（36 个区域中 **28 个逐像素 0**；343 是字标实例差，其余 7 个区域合计 86）——「文字 0」指
   **主路径**（纯 CJK/短行）为 0，不是整类归零。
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

> 屏幕布局差异较大时，上述三个脚本的 ROI 表要按屏复制一份（命名
> `tools/<verb>-<screen>.py`，如本轮的 `classify-music-screen.py` / `shift-scan-music.py` /
> `text-centroid-music.py`），阈值/判据与 §3 相同。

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
>
> 第三屏（配置向导首屏）实测：首启触发/主题/DOM 采集 ≈40 分钟（首启数据目录 + 主题坑 +
> 硬件行异步）；绘制层 ≈1 小时（约 640 行，4 轮修正）；归零/验收 ≈1 小时；
> 报告与工具 ≈1 小时 → 合计 **≈0.4 个工作日**。差异构成：text 971、arc 682、icon 499、
> image 451（2,603 = 0.1041%），文字主路径 20 个区域中 9 个逐像素 0。
>
> 第四屏（AI 创作画布）实测：采集/几何 ≈40 分钟（独立实例 + 默认项目 + DOM 全量）；
> 绘制层 ≈1.5 小时（点阵颜色/相位、合成层边框、按钮吸附、range 分三轮）；归零/验收 ≈0.5 小时；
> 报告/工具 ≈0.5 小时 → 合计 **≈0.5 个工作日**。差异构成：text 943、icon 4,041、border 1,029、
> line 668、arc 231、dot 601、image 389、未归类 1,583（9,485 = 0.3794%）；双通道 PNG SHA 相同。
>
> 第七屏（石头剪刀布）实测：**原路不可达的确认 + 同引擎合成参考图** ≈1 小时（读主进程
> media 判定、14 个样式表、252×336 iframe 校验、小窗口 media query、Electron 44 裸 app
> 崩溃排障）；绘制层 ≈1 小时（约 820 行，含 700 数字字体与手势位图烘焙）；归零迭代 3 轮
> （图标吸附、`#root` 圆角裁剪、图像采样核拟合）≈1 小时；报告/工具 ≈1 小时 →
> 合计 **≈0.5 个工作日**。差异构成：image 3,818、arc 660、icon 30，**text/border 0**
> （4,508 = 0.1803%）；16 个文字区域逐像素 0；双通道 PNG SHA 与逐像素完全相同。
>
> 第九屏（任务中心抽屉）实测：采集/几何 ≈40 分钟（独立实例 + 深色外观控件 + 导览 shade 坑 +
> 同源 chat 种子 + 焦点环状态）；绘制层 ≈40 分钟（约 350 行，抽屉 6 个图元组 + 遮罩）；
> 归零/验收 ≈0.5 小时（首轮即 **4,110 = 0.1644%**，只因分类确认 0 结构位移而无需返工）；
> 报告/工具 ≈1 小时 → 合计 **≈0.4 个工作日**。差异构成：抽屉 364（icon 206 / arc 124 /
> text 34 / **border 0 / fill 0**）+ 继承聊天屏底图 2,860、顶栏 852、状态栏条带 34；
> 11 个文字区域 9 个逐像素 0；双通道 PNG SHA 相同。
>
> 第十屏（我的壁纸库页）实测：采集/几何 ≈50 分钟（独立实例 + 深色 reload + 内置样本过滤 +
> GBK 文件名还原 + DOM 全量 + 无文字帧）；绘制层 ≈1 小时（约 780 行，封面位图烘焙 + 4 列网格 +
> 播放条原生 range）；归零/验收 3 轮 ≈1 小时（10px 行基线 +1 设备像素、SVG 等比居中、
> 状态点吸附、同色边框单次填充；首轮 6,871 = 0.2748%）；报告/工具 ≈1 小时 →
> 合计 **≈0.6 个工作日**。差异构成：icon 2,320、text 429、image 389、rect 100、dot 61、
> **line 0、未归类 0**（3,299 = 0.1320%）；39 个文字区域 38 个质心为 0；双通道 PNG SHA 相同。

> 迁移后单屏没有「双份维护」：egui 绘制函数已删除；仍被 chat 屏使用的 egui 画笔
> 统一挪到 `src/egui_pen.rs`，几何基线（`snap/rect_px/baseline`）在 `src/pixels.rs`，
> 两套画笔共用同一份数值。

