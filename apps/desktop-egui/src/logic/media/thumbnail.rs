//! 单帧缩略图：`ffmpeg -frames:v 1` 输出 rawvideo RGBA，保留 alpha。
//!
//! 探测阶段已经知道尺寸/alpha/编码，所以这里可以精确分配缓冲区并要求
//! stdout 字节数 == `width * height * 4`，任何截断都当错误而不是静默出黑图。

use std::path::Path;
use std::process::Command;

use super::probe::{probe_with_tools, MediaProbe};
use super::runtime::{locate_ffmpeg, FfmpegTools};
use super::{media_command, scale_dims, truncate_stderr, MediaError, MediaResult};

/// 一帧 straight RGBA（ffmpeg `-pix_fmt rgba` 的原始字节）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaFrame {
    pub width: u32,
    pub height: u32,
    /// 行优先 RGBA8，长度 = width * height * 4。
    pub pixels: Vec<u8>,
    /// 实际取帧位置（会被 duration 夹取）。
    pub at_ms: u64,
}

impl RgbaFrame {
    pub fn to_color_image(&self) -> egui::ColorImage {
        super::rgba_to_color_image(self.width, self.height, &self.pixels)
    }
}

#[derive(Clone, Debug, Default)]
pub struct ThumbnailOptions {
    /// 最长边缩到这个宽度（等比、偶数、不放大）；`None` = 原始分辨率。
    pub max_width: Option<u32>,
}

impl ThumbnailOptions {
    pub fn with_max_width(max_width: u32) -> Self {
        Self {
            max_width: Some(max_width),
        }
    }
}

/// 取指定时刻一帧（`at_ms = 0` 即首帧），原始分辨率。
pub fn thumbnail(path: &Path, at_ms: u64) -> MediaResult<RgbaFrame> {
    thumbnail_with_options(path, at_ms, &ThumbnailOptions::default())
}

/// 取指定时刻一帧，可限制宽度。
pub fn thumbnail_with_options(
    path: &Path,
    at_ms: u64,
    options: &ThumbnailOptions,
) -> MediaResult<RgbaFrame> {
    let tools = locate_ffmpeg()?;
    let probe = probe_with_tools(path, &tools)?;
    thumbnail_with_tools(path, at_ms, options, &probe, &tools)
}

/// 复用已探测的元数据（批量缩略图时避免重复 ffprobe）。
pub fn thumbnail_with_tools(
    path: &Path,
    at_ms: u64,
    options: &ThumbnailOptions,
    probe: &MediaProbe,
    tools: &FfmpegTools,
) -> MediaResult<RgbaFrame> {
    let at_ms = clamp_seek_ms(at_ms, probe.duration_ms);
    let (width, height) = scale_dims(probe.width, probe.height, options.max_width);
    let mut command = thumbnail_command(&tools.ffmpeg, path, probe, at_ms, (width, height));

    let output = command.output().map_err(|source| MediaError::Spawn {
        program: tools.ffmpeg.clone(),
        source,
    })?;
    if !output.status.success() {
        return Err(MediaError::Process {
            program: "ffmpeg（缩略图）".into(),
            status: output.status.code(),
            stderr: truncate_stderr(&output.stderr),
        });
    }
    let expected = width as usize * height as usize * 4;
    if output.stdout.len() != expected {
        return Err(MediaError::Process {
            program: "ffmpeg（缩略图）".into(),
            status: output.status.code(),
            stderr: format!(
                "期望 {expected} 字节 RGBA，实际 {}；{}",
                output.stdout.len(),
                truncate_stderr(&output.stderr)
            ),
        });
    }
    Ok(RgbaFrame {
        width,
        height,
        pixels: output.stdout,
        at_ms,
    })
}

/// 把定位时刻夹到 `[0, duration-1ms]`，防止在最后一帧之后 seek 到空输出。
pub(crate) fn clamp_seek_ms(at_ms: u64, duration_ms: u64) -> u64 {
    if duration_ms > 0 && at_ms >= duration_ms {
        duration_ms.saturating_sub(1)
    } else {
        at_ms
    }
}

fn thumbnail_command(
    ffmpeg: &Path,
    path: &Path,
    probe: &MediaProbe,
    at_ms: u64,
    (width, height): (u32, u32),
) -> Command {
    let mut command = media_command(ffmpeg);
    command
        .arg("-nostdin")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        // 输入侧 seek：从关键帧快速定位后再精确丢弃，SMB/大文件上比输出侧 seek 快。
        .arg("-noautorotate");
    if at_ms > 0 {
        command
            .arg("-ss")
            .arg(format!("{:.3}", at_ms as f64 / 1000.0));
    }
    if let Some(decoder) = probe.alpha_decoder() {
        // WebM alpha 在 side data 里，ffmpeg 原生 vp9/vp8 解码器会丢；必须 libvpx。
        command.arg("-c:v").arg(decoder);
    }
    command
        .arg("-i")
        .arg(path)
        .arg("-map")
        .arg("0:v:0")
        .arg("-an")
        .arg("-sn")
        .arg("-dn")
        .arg("-frames:v")
        .arg("1");
    if (width, height) != (probe.width, probe.height) {
        command
            .arg("-vf")
            .arg(format!("format=rgba,scale={width}:{height}:flags=lanczos"));
    } else {
        command.arg("-vf").arg("format=rgba");
    }
    command
        .arg("-f")
        .arg("rawvideo")
        .arg("-pix_fmt")
        .arg("rgba")
        .arg("-");
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn probe() -> MediaProbe {
        MediaProbe {
            path: PathBuf::from("C:/media/sample.mov"),
            width: 640,
            height: 360,
            duration_ms: 2000,
            fps: 30.0,
            codec: "prores".into(),
            profile: Some("4444".into()),
            pix_fmt: "yuva444p12le".into(),
            has_alpha: true,
            container: Some("mov".into()),
            nb_frames: None,
            bit_rate: None,
        }
    }

    fn args(command: &Command) -> Vec<String> {
        command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn seek_is_clamped_to_last_frame() {
        assert_eq!(clamp_seek_ms(0, 2000), 0);
        assert_eq!(clamp_seek_ms(1999, 2000), 1999);
        assert_eq!(clamp_seek_ms(2000, 2000), 1999);
        assert_eq!(clamp_seek_ms(9000, 2000), 1999);
        assert_eq!(clamp_seek_ms(9000, 0), 9000, "时长未知时保持原值");
    }

    #[test]
    fn thumbnail_args_include_rotation_guard_and_rgba() {
        let probe = probe();
        let command = thumbnail_command(
            Path::new("ffmpeg.exe"),
            Path::new("C:/media/透明.mov"),
            &probe,
            1500,
            (640, 360),
        );
        let args = args(&command);
        assert!(args.contains(&"-noautorotate".to_string()));
        assert!(args.windows(2).any(|w| w[0] == "-ss" && w[1] == "1.500"));
        assert!(args
            .windows(2)
            .any(|w| w[0] == "-pix_fmt" && w[1] == "rgba"));
        assert!(args.iter().any(|arg| arg == "format=rgba"));
        assert!(!args.iter().any(|arg| arg.contains("scale=")));
        // ProRes alpha 不需要强制 libvpx。
        assert!(!args.contains(&"-c:v".to_string()));
    }

    #[test]
    fn thumbnail_args_force_libvpx_for_vp9_alpha_and_scale() {
        let mut probe = probe();
        probe.codec = "vp9".into();
        probe.pix_fmt = "yuv420p".into();
        probe.has_alpha = true;
        let command = thumbnail_command(
            Path::new("ffmpeg.exe"),
            Path::new("C:/media/alpha.webm"),
            &probe,
            0,
            (320, 180),
        );
        let args = args(&command);
        assert!(!args.iter().any(|arg| arg == "-ss"), "首帧不 seek");
        assert!(args
            .windows(2)
            .any(|w| w[0] == "-c:v" && w[1] == "libvpx-vp9"));
        assert!(args
            .iter()
            .any(|arg| arg == "format=rgba,scale=320:180:flags=lanczos"));
    }
}
