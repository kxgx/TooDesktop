# too-desktop-egui

TooDesktop 的 egui（Rust）桌面应用脚手架 + **逐像素截图对比工具**（像素级复刻的验收基建）。

> 独立 crate（不属于 `native/too-core` 的 workspace），不改动仓库任何既有文件。

## 组成

| 目标 | 路径 | 说明 |
| --- | --- | --- |
| `too-desktop-egui`（bin） | `src/main.rs` | egui 桌面壳：主题引擎 + 屏幕切换开发面板 + `--screenshot` 截图采集 |
| `pxdiff`（bin） | `src/bin/pxdiff.rs` | 逐像素截图对比工具（热力图） |
| 库 | `src/{theme,screens,capture,pxdiff}.rs` | 主题解析/应用、屏幕注册表、Windows 截图、对比核心（单元测试所在） |

## 构建与验证

```powershell
cargo fmt --check
cargo test
cargo build --release
```

## 媒体层（ffmpeg）

`src/logic/media/` 是独立的媒体层：运行时定位、ffprobe 探测、缩略图、真实播放（真实 PTS 时钟 /
seek / 暂停 / 循环 / 丢帧），不链接 libav，只启动 `ffmpeg`/`ffprobe` 子进程。完整能力/性能/分发说明见
[`docs/media-ffmpeg-report.md`](../../docs/media-ffmpeg-report.md)。

```powershell
# 演示：播放/暂停/seek/循环；状态行显示 fps/分辨率/alpha/丢帧
.\target\release\too-desktop-egui.exe --media-demo .\tests\fixtures\alpha-vp9-720p.webm

# 自动取证：首帧后 2 s 截整窗并打印统计 JSON
.\target\release\too-desktop-egui.exe --media-demo .\clip.mp4 --media-exit-secs 2 --media-shot out\demo.png

# 纯解码基准（JSON）
.\target\release\too-desktop-egui.exe --media-bench .\clip-1080p60.mp4 --media-bench-frames 360
```

运行时查找顺序：`TOO_FFMPEG_DIR` → 打包态 `resources/ffmpeg/` → `.runtime/ffmpeg/` → `PATH`；
开发机可设 `$env:TOO_FFMPEG_DIR='ffmpeg 所在目录'`。默认 `cargo test` **不启动子进程**；启动 ffmpeg/ffprobe 的
10 个集成用例全部 `#[ignore]`：

```powershell
cargo test --test media_ffmpeg -- --include-ignored --test-threads=1
```

## 截图采集（验收管线第一步）

```powershell
# 渲染指定屏幕 → 截取客户区 PNG → 退出
.\target\release\too-desktop-egui.exe --screenshot out\chat.png --screen chat

# 列出全部屏幕 id
.\target\release\too-desktop-egui.exe --list-screens
```

- 默认窗口 1600×1000（可调整）；截图模式渲染 5 帧后采集，保证字体/纹理稳定。
- 采集实现：Per-Monitor V2 DPI 感知 → 按进程 pid 定位主窗口 → `PrintWindow(PW_CLIENTONLY | PW_RENDERFULLCONTENT)`，失败回退 `BitBlt(SRCCOPY | CAPTUREBLT)`，只截客户区（思路参考 `scripts/capture-motion-window.ps1`）。
- 退出码：0 成功 / 2 参数错误 / 3 截图失败。

## 逐像素对比（验收管线第二步）

```powershell
.\target\release\pxdiff.exe out\chat.png reference\chat.png --out out\chat.diff.png --threshold 2
```

输出：差异像素数/占比、差异区域包围盒 `[x0,y0]-[x1,y1]`、最大通道差、热力图 PNG（差异像素标红，底图为 A 的灰度压暗图）。
比较规则：每通道差值绝对值 ≤ `--threshold`（缺省 ±2）视为相同；尺寸不同直接报「尺寸差异」不做比较。
退出码：0 完全一致 / 1 存在差异 / 2 尺寸差异或错误。

## 屏幕（空壳路由）

`chat` 主窗口聊天 · `wardrobe` 衣橱 · `show-editor` 演出编辑器 · `creation-canvas` 创作画布 ·
`settings-models` 设置-模型 · `settings-runtime` 设置-运行方式 · `wizard` 向导 ·
`floating-ball` 悬浮球 · `rps` 猜拳 · `music-mode` 音乐模式

交互模式下左侧开发面板可逐屏切换；截图模式用 `--screen <id>` 指定，缺省 `chat`。

## 主题引擎与 theme.json 契约

加载顺序：`--theme <path>` → 环境变量 `TOO_THEME_JSON` → cwd 及祖先目录的 `docs/theme.json`
→ 可执行文件目录祖先 → **内置占位主题**（[theme.sample.json](theme.sample.json)，编译期内嵌）。
解析容错：缺省字段回落默认值、未知字段忽略、数值接受 `12` / `"12px"` / `"0.25s"` 等宽松写法。

支持两种结构（自动识别，见 `theme.rs` 的 `is_design_token_doc` / `adapt_design_tokens`）：

1. **扁平结构**（下文示例 / theme.sample.json）：`colors/typography/spacing/radii/shadows/motion`
   一一对应解析模型；颜色解析失败直接报错。
2. **设计令牌结构**（同事产出的 `docs/theme.json`：`$meta` + `colors.dark/light/fixed/aliases`）：
   自动映射到解析模型（dark 分支，与强制暗色视觉一致）——
   `shell→background`、`panel→surface`、`field→surfaceAlt`、`primaryBg→primary`、
   `text→textPrimary`、`line→border`、`scrim→overlay` 等；`spacing.space1..8→xs..xxl`、
   `radii.control/card/panel/pill→sm/md/lg/pill`；`typography.fontFace.src`（ttf/otf/**woff2**，
   相对路径可基于仓库根）注册为正文字体；`motion` 中的 CSS 时长/`cubic-bezier`/`prefers-reduced-motion`
   归并出 fast/normal/slow 与缓动；无法求值的取值（如 `color-mix()`）回落默认并记告警。

结构（完整示例见 [theme.sample.json](theme.sample.json)，键名 camelCase）：

```jsonc
{
  "name": "主题名",
  "colors":    { "background": "#0F1115", "primary": "#4F8CFF", /* …共 15 个语义色，#RRGGBB / #RRGGBBAA */ },
  "typography": {
    "fonts":   { "sans": ["assets/fonts/NotoSansSC-Regular.ttf"], "mono": ["…"] }, // ttf/otf/woff2，相对路径基于 theme.json 所在目录
    "fallbacks": ["C:\\Windows\\Fonts\\simhei.ttf"],                               // 内置回退候选（缺省已含中英文字体路径）
    "sizes":   { "xs": 11, "sm": 12.5, "md": 14.5, "lg": 18, "xl": 24, "display": 32 },
    "lineHeights": { "tight": 1.2, "normal": 1.5, "relaxed": 1.75 },
    "weights": { "regular": 400, "medium": 500, "bold": 700 }
  },
  "spacing": { "xs": 4, "sm": 8, "md": 12, "lg": 16, "xl": 24, "xxl": 32 },
  "radii":   { "none": 0, "sm": 3, "md": 6, "lg": 10, "pill": 999 },
  "shadows": { "sm": { "color": "#00000066", "offset": [0, 1], "blur": 4, "spread": 0 }, /* md / lg */ },
  "motion":  {
    "duration": { "instant": 0, "fast": 120, "normal": 220, "slow": 400 },
    "easing":   { "standard": [0.2, 0, 0, 1], "decelerate": [0, 0, 0, 1], "accelerate": [0.6, 0, 1, 1] },
    "reducedMotion": "respect-system"
  }
}
```

全局应用：colors → egui Visuals（面板/窗口/控件/选区/链接色），radii → 控件圆角，
typography.sizes → egui TextStyle 字号，spacing → 控件间距/内边距；
fonts 路径加载（woff2 自动解压为 ttf）并注册为 egui 字体族，找不到可用字体时按 `fallbacks`
（缺省含 `Deng.ttf` / `simhei.ttf` / `msyh.ttc` 等）回退，仍失败则告警并使用 egui 内置字体。

## 已知限制

- `.ttc` 字体集合依赖 ab_glyph 解析，可能失败并自动跳到下一回退字体。
- 热力图只标红差异像素（不做差异强度渐变），底图为灰度压暗。
- 截图采集仅实现 Windows（GDI）；非 Windows 平台编译通过但采集返回错误。


