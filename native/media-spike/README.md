# native/media-spike

TooDesktop Electron→egui/Rust 迁移的媒体面可行性 spike。独立 crate，不修改仓库其他目录。
实测结论与完整数据见 [REPORT.md](REPORT.md)；本 README 只说明如何构建与复现。

## 构建

```powershell
cd native/media-spike
cargo build --release
cargo test
cargo fmt --check
```

- Rust 1.100 stable-msvc，Windows 11 x64。
- 预构建 demo：`bin/media-spike.exe`（release，6.0 MB；不依赖本 crate 的 `target/`）。
- Media Foundation 使用系统自带 DLL（`mfplat.dll`/`mfreadwrite.dll` 等），不增加分发体积。
- ffmpeg 后端调用 `ffmpeg.exe` 子进程，默认从 `PATH` 找；**请传真实 exe，不要用 scoop shim**（shim 会再拉起一个进程并让子进程统计翻倍）：
  `--ffmpeg C:\Users\26959\scoop\apps\ffmpeg\9.0\bin\ffmpeg.exe`
  报告实测用的 gpl-shared 构建曾解压在 `.tools/`，已删除以控制仓库体积；可用 BtbN 同名资产重新解压。

## 运行

```powershell
# A. Media Foundation + egui 播放器（1080p30 循环，8 秒后退出并写 stats/screenshot）
.\target\release\media-spike.exe --backend mf `
  --media fixtures\clip-1080p30.mp4 --loop --window 1280x720 `
  --auto-exit-secs 8 --stats evidence\gui-mf.json --screenshot evidence\gui-mf.png

# B. ffmpeg 子进程后端
.\target\release\media-spike.exe --backend ffmpeg --ffmpeg <真实 ffmpeg.exe> `
  --media fixtures\clip-1080p30.mp4 --loop --window 1280x720 `
  --auto-exit-secs 8 --stats evidence\gui-ffmpeg.json

# C. 透明视频：ffmpeg/libvpx 路线（VP9 alpha 保留）
.\target\release\media-spike.exe --backend ffmpeg --ffmpeg <ffmpeg.exe> `
  --media fixtures\alpha-vp9-720p.webm --auto-exit-secs 4 `
  --stats evidence\gui-alpha.json --screenshot evidence\gui-alpha.png

# C'. chroma 键控回退（MF 1080p H.264 绿幕）
.\target\release\media-spike.exe --backend mf --media fixtures\chroma-green-1080p.mp4 `
  --alpha chroma --chroma 00b140 --auto-exit-secs 4 --screenshot evidence\gui-chroma.png

# 探针 + 缩略图（D）
.\target\release\media-spike.exe --probe fixtures\clip-1080p30.mp4 `
  --thumb evidence\thumb.png --report evidence\probe.json
.\target\release\media-spike.exe --probe fixtures\clip-1080p30.mp4 --probe-backend ffprobe
.\target\release\media-spike.exe --probe fixtures\clip-1080p30.mp4 --probe-backend ffmpeg `
  --ffmpeg <ffmpeg.exe> --thumb evidence\thumb-cli.png

# 纯解码基准（无窗口）
.\target\release\media-spike.exe --bench --backend mf --media fixtures\clip-1440p30.mp4 --frames 120
.\target\release\media-spike.exe --bench --backend ffmpeg --ffmpeg <ffmpeg.exe> `
  --media fixtures\clip-4k30.mp4 --frames 60
```

## 生成测试素材

```powershell
powershell -ExecutionPolicy Bypass -File scripts\generate-fixtures.ps1
```

需要 ffmpeg（实测 9.0）。生成 720p/1080p/1080p60/1440p/4K H.264、VP9-alpha WebM、绿幕 H.264、ProRes 4444 alpha、以及 320×180 测试片。
`cargo test` 只需要 `fixtures/tiny-320x180.mp4`（已随仓库保留）。

## 外部内存/CPU 采样

```powershell
powershell -ExecutionPolicy Bypass -File scripts\measure.ps1 `
  -Name mf-1080p `
  -AppArgs "--backend mf --media fixtures/clip-1080p30.mp4 --loop --window 1280x720" `
  -WarmupSec 3 -SampleSec 5 -Reps 2
```

脚本用 `Get-Process` 每 250 ms 采样应用 WorkingSet，ffmpeg 子进程（`ffmpeg.exe`）单独求和，写入
`evidence/samples/<name>-repN/{samples.csv,stats.json}` 和 summary。

## 目录

- `src/decode/mf.rs` — Media Foundation SourceReader（RGB32；seek；探测/首帧）。
- `src/decode/ffmpeg.rs` — ffmpeg CLI 子进程 rawvideo 解码（含 VP9 alpha→libvpx 特例、RGBA 零转换读取）。
- `src/chroma.rs` — chroma key（tolerance/softness/despill）。
- `src/player.rs` — 单请求解码 worker + 播放列表。
- `src/app.rs` — egui 播放器、透明/alpha checkerboard、切换间隙与统计。
- `src/probe.rs` — MF/ffprobe/ffmpeg 探测对比与缩略图。
- `scripts/` — 素材生成、外部采样、探测矩阵、真实视频清单。
- `evidence/` — 实测 JSON、截图、ffmpeg 分发表。

## 已知限制（详见 REPORT）

- 未实现音频解码/播放；未实现视频编辑导出（现有 Electron 用 MediaRecorder 输出 VP9/VP8 WebM）。
- `--mf-nv12` 是失败实验：本机 SourceReader 拒绝 NV12 输出（0xC00D36B4），报告只采用 RGB32。
- 无硬件解码：MF 未接 D3D11 manager；ffmpeg `--hwaccel d3d11va` 实测无提升（rawvideo 回读瓶颈）。
- egui 窗口本身未开 `transparent`，alpha 在窗口内用 checkerboard 验证；原生 DWM 透明窗口合成未端到端验收。
- 4K 软件解码不达 30 fps；HEVC 本机 MF 无解码器。
