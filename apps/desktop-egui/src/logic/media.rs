//! ffmpeg 媒体层：运行时定位、探测、缩略图与真实播放（RGBA，支持 VP9/VP8/ProRes alpha）。
//!
//! 决策（见 `docs/media-ffmpeg-report.md`）：媒体面选方案 B——原生 ffmpeg CLI 子进程，
//! 体积不限。本模块**不链接** libav：所有解码/探测都走随包或本机可定位的
//! `ffmpeg.exe` / `ffprobe.exe`，帧以 rawvideo RGBA 从 stdout 读出，再转 premultiplied
//! `egui::ColorImage` 上传纹理。这样没有 C ABI/构建链负担，也便于替换成自裁剪的最小构建。
//!
//! ## 运行时定位顺序
//!
//! 1. `TOO_FFMPEG_DIR` 环境变量（目录本身或其 `bin/` 下同时有 ffmpeg/ffprobe）；
//! 2. 打包态 `resources/ffmpeg/`（相对 exe、exe 的上级，以及开发态仓库根）；
//! 3. ` .runtime/ffmpeg/`（仓库根/当前目录/exe 祖先目录）；
//! 4. `PATH`。
//!
//! ## 子进程策略
//!
//! - 一律 `CREATE_NO_WINDOW`（Windows）+ `-nostdin`，不会弹黑框/抢输入；
//! - 探测只跑 `ffprobe`（JSON）；缩略图跑一次 `ffmpeg -frames:v 1`；
//! - 播放常驻一个 `ffmpeg` 子进程，输出 RGBA；seek/loop 通过重启子进程实现
//!   （帧精确，代价约 0.15–0.3 s，见报告）；
//! - 帧时钟按 **PTS** 呈递（`showinfo` 的 `pts_time`），`-fps_mode passthrough`
//!   保证不补帧/不丢解码帧；只有 PTS 解析失败时才回退 `帧号 / 源 fps` 合成时钟。
//!
//! ## 测试约定
//!
//! - 纯逻辑（JSON 解析/路径定位/参数构造）走默认 `cargo test`，**不启动任何子进程**；
//! - 真正启动 ffprobe/ffmpeg 的用例在 `tests/media_ffmpeg.rs`，统一 `#[ignore]`，
//!   CI 用 `cargo test -- --include-ignored` 运行。

mod player;
mod probe;
mod runtime;
mod thumbnail;

pub use player::{bench_decode, BenchReport, PlayerOptions, PlayerStatus, VideoFrame, VideoPlayer};
pub use probe::{probe, probe_with_tools, MediaProbe};
pub use runtime::{locate_ffmpeg, FfmpegSource, FfmpegTools};
pub use thumbnail::{
    thumbnail, thumbnail_with_options, thumbnail_with_tools, RgbaFrame, ThumbnailOptions,
};

use std::fmt;
use std::path::Path;
use std::process::{Command, Stdio};

/// 媒体层错误。错误文案统一中文，便于 UI/诊断直接展示。
#[derive(Debug)]
pub enum MediaError {
    /// 找不到 ffmpeg/ffprobe 运行时。
    NotConfigured(String),
    /// 子进程无法启动（路径错误/权限/杀软拦截等）。
    Spawn {
        program: std::path::PathBuf,
        source: std::io::Error,
    },
    /// 本机 I/O 失败（读 stdout、临时文件等）。
    Io {
        context: String,
        source: std::io::Error,
    },
    /// 子进程以非 0 退出，或输出不完整。
    Process {
        program: String,
        status: Option<i32>,
        stderr: String,
    },
    /// JSON/参数/帧尺寸等解析失败。
    Parse(String),
    /// 文件里没有视频流。
    NoVideoStream,
}

impl MediaError {
    pub(crate) fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }

    /// 面向用户的一行错误（不含 stdout/stderr 巨型内容）。
    pub fn message(&self) -> String {
        self.to_string()
    }
}

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConfigured(message) => write!(f, "{message}"),
            Self::Spawn { program, source } => {
                write!(f, "无法启动 {}: {source}", program.display())
            }
            Self::Io { context, source } => write!(f, "{context}: {source}"),
            Self::Process {
                program,
                status,
                stderr,
            } => {
                let code = status
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "unknown".to_string());
                if stderr.is_empty() {
                    write!(f, "{program} 退出码 {code}")
                } else {
                    write!(f, "{program} 退出码 {code}: {stderr}")
                }
            }
            Self::Parse(message) => write!(f, "媒体解析失败: {message}"),
            Self::NoVideoStream => write!(f, "文件里没有可解码的视频流"),
        }
    }
}

impl std::error::Error for MediaError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Spawn { source, .. } | Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<std::io::Error> for MediaError {
    fn from(source: std::io::Error) -> Self {
        Self::Io {
            context: "媒体 I/O 失败".into(),
            source,
        }
    }
}

pub type MediaResult<T> = Result<T, MediaError>;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 构造媒体子进程：Windows 不弹控制台，stdin 关闭（ffmpeg 不会等键盘）。
pub(crate) fn media_command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// `"30000/1001"` / `"30/1"` → f64；`0/0`、非法值返回 `None`。
pub(crate) fn parse_ratio(text: &str) -> Option<f64> {
    let (num, den) = text.split_once('/')?;
    let num: f64 = num.trim().parse().ok()?;
    let den: f64 = den.trim().parse().ok()?;
    if den == 0.0 || !num.is_finite() || !den.is_finite() {
        None
    } else {
        Some(num / den)
    }
}

/// ffprobe 的 `pix_fmt` 是否自带 alpha 通道。
///
/// 注意：VP8/VP9 WebM 的 alpha 在容器 side data 里，`pix_fmt` 仍是 `yuv420p`，
/// 必须再叠加 `alpha_mode` tag 判断（见 [`probe`]）。
pub(crate) fn pix_fmt_has_alpha(pix_fmt: &str) -> bool {
    let lower = pix_fmt.trim().to_ascii_lowercase();
    lower.starts_with("yuva")
        || lower.starts_with("rgba")
        || lower.starts_with("bgra")
        || lower.starts_with("argb")
        || lower.starts_with("abgr")
        || lower.starts_with("ayuv")
        || lower.starts_with("ya8")
        || lower.starts_with("ya16")
        || lower.starts_with("gbrap")
        || lower.starts_with("rgbaf16")
}

/// 按最大宽度等比缩放到偶数尺寸；不放大。
pub(crate) fn scale_dims(width: u32, height: u32, max_width: Option<u32>) -> (u32, u32) {
    let width = width.max(2);
    let height = height.max(2);
    match max_width {
        Some(max) if width > max => {
            let scale = max as f64 / width as f64;
            (
                even((width as f64 * scale).round() as u32),
                even((height as f64 * scale).round() as u32),
            )
        }
        _ => (even(width), even(height)),
    }
}

fn even(value: u32) -> u32 {
    value.max(2) & !1
}

/// 解码侧预读帧数：按帧字节数限制常驻内存（1080p 3 帧 ≈ 25 MB，4K 1 帧 ≈ 33 MB）。
pub(crate) fn lookahead_frames(width: u32, height: u32) -> usize {
    const MIB: u64 = 1024 * 1024;
    let bytes = width as u64 * height as u64 * 4;
    if bytes <= 10 * MIB {
        3
    } else if bytes <= 20 * MIB {
        2
    } else {
        1
    }
}

/// ffmpeg rawvideo 的 straight RGBA → egui 的 premultiplied `ColorImage`。
///
/// 不透明像素走 `from_rgb` 快路径，避免每像素浮点乘法；1080p60 的解码线程里
/// 这是主要 CPU 成本之一。
pub(crate) fn rgba_to_color_image(width: u32, height: u32, rgba: &[u8]) -> egui::ColorImage {
    debug_assert_eq!(width as usize * height as usize * 4, rgba.len());
    let mut pixels = Vec::with_capacity(width as usize * height as usize);
    for px in rgba.chunks_exact(4) {
        let a = px[3];
        if a == 0 {
            pixels.push(egui::Color32::TRANSPARENT);
        } else if a == 255 {
            pixels.push(egui::Color32::from_rgb(px[0], px[1], px[2]));
        } else {
            pixels.push(egui::Color32::from_rgba_unmultiplied(
                px[0], px[1], px[2], a,
            ));
        }
    }
    egui::ColorImage::new([width as usize, height as usize], pixels)
}

/// stderr 只保留末尾一小段，避免 ffmpeg 日志把内存撑大。
pub(crate) fn truncate_stderr(bytes: &[u8]) -> String {
    const LIMIT: usize = 8 * 1024;
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim();
    if trimmed.len() <= LIMIT {
        return trimmed.to_string();
    }
    let mut start = trimmed.len() - LIMIT;
    while start < trimmed.len() && !trimmed.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &trimmed[start..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_frame_rate_ratios() {
        assert!((parse_ratio("30000/1001").unwrap() - 29.970_029).abs() < 1e-5);
        assert_eq!(parse_ratio("60/1"), Some(60.0));
        assert_eq!(parse_ratio("0/0"), None);
        assert_eq!(parse_ratio("30/0"), None);
        assert_eq!(parse_ratio("n/a"), None);
    }

    #[test]
    fn detects_alpha_pixel_formats() {
        for format in [
            "yuva420p",
            "yuva444p12le",
            "rgba",
            "bgra",
            "argb",
            "abgr",
            "gbrap",
            "ya8",
            "ayuv64le",
        ] {
            assert!(pix_fmt_has_alpha(format), "{format} 应含 alpha");
        }
        for format in ["yuv420p", "yuv444p", "nv12", "gbrp", "rgb24", "gray"] {
            assert!(!pix_fmt_has_alpha(format), "{format} 不应含 alpha");
        }
    }

    #[test]
    fn scales_to_even_dimensions_without_upscaling() {
        assert_eq!(scale_dims(1920, 1080, Some(1280)), (1280, 720));
        assert_eq!(scale_dims(3840, 2160, Some(1280)), (1280, 720));
        // 不放大
        assert_eq!(scale_dims(320, 180, Some(1280)), (320, 180));
        // 奇数宽高向下取偶、至少 2
        assert_eq!(scale_dims(1919, 1079, None), (1918, 1078));
        assert_eq!(scale_dims(1, 1, None), (2, 2));
    }

    #[test]
    fn lookahead_tracks_frame_bytes() {
        assert_eq!(lookahead_frames(1920, 1080), 3);
        assert_eq!(lookahead_frames(2560, 1440), 2);
        assert_eq!(lookahead_frames(3840, 2160), 1);
        assert_eq!(lookahead_frames(320, 180), 3);
    }

    #[test]
    fn converts_straight_rgba_to_premultiplied_color_image() {
        let rgba = [
            10, 20, 30, 255, // 不透明
            100, 50, 25, 0, // 全透明
            100, 50, 25, 128, // 半透明
        ];
        let image = rgba_to_color_image(3, 1, &rgba);
        assert_eq!(image.size, [3, 1]);
        assert_eq!(image.pixels[0], egui::Color32::from_rgb(10, 20, 30));
        assert_eq!(image.pixels[1], egui::Color32::TRANSPARENT);
        let half = image.pixels[2];
        assert_eq!(half.a(), 128);
        assert_eq!(half.r(), 50);
        assert_eq!(half.g(), 25);
        assert_eq!(half.b(), 13);
    }

    #[test]
    fn truncates_long_stderr_on_char_boundary() {
        let text = "错".repeat(6000);
        let got = truncate_stderr(text.as_bytes());
        assert!(got.len() <= 8 * 1024 + 4);
        assert!(got.starts_with('…'));
    }
}
