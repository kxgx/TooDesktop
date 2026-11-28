//! `ffprobe` 探测：时长/宽高/编码/帧率/是否含 alpha/容器。
//!
//! 解析与进程调用分离： [`parse_probe_json`] 是纯函数（默认测试覆盖），
//! [`probe`] 才启动 `ffprobe`（集成测试 `#[ignore]`）。

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::runtime::{locate_ffmpeg, FfmpegTools};
use super::{
    media_command, parse_ratio, pix_fmt_has_alpha, truncate_stderr, MediaError, MediaResult,
};

/// 一个视频流的探测结果。
#[derive(Clone, Debug, PartialEq)]
pub struct MediaProbe {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    /// 平均帧率；无法判断时为 0（播放器回退 30 fps 合成帧时钟）。
    pub fps: f64,
    pub codec: String,
    pub profile: Option<String>,
    pub pix_fmt: String,
    /// 是否含 alpha。VP9/VP8 WebM 由 `alpha_mode` tag 判定；ProRes 4444 由 pix_fmt 判定。
    pub has_alpha: bool,
    pub container: Option<String>,
    pub nb_frames: Option<u64>,
    pub bit_rate: Option<u64>,
}

impl MediaProbe {
    pub fn aspect_ratio(&self) -> f64 {
        if self.height == 0 {
            0.0
        } else {
            self.width as f64 / self.height as f64
        }
    }

    /// 带 alpha 的 VP9/VP8 必须强制 libvpx 解码器（ffmpeg 原生 VP9 解码器丢 alpha）。
    pub(crate) fn alpha_decoder(&self) -> Option<&'static str> {
        if !self.has_alpha {
            return None;
        }
        match self.codec.to_ascii_lowercase().as_str() {
            "vp9" => Some("libvpx-vp9"),
            "vp8" => Some("libvpx"),
            _ => None,
        }
    }

    pub fn summary(&self) -> String {
        format!(
            "{}x{} {:.3}fps {} {}{}",
            self.width,
            self.height,
            self.fps,
            self.codec,
            self.pix_fmt,
            if self.has_alpha { " alpha" } else { "" }
        )
    }
}

/// 用定位到的 ffprobe 探测。
pub fn probe(path: &Path) -> MediaResult<MediaProbe> {
    let tools = locate_ffmpeg()?;
    probe_with_tools(path, &tools)
}

/// 指定工具链探测（测试/复用已定位工具时使用）。
pub fn probe_with_tools(path: &Path, tools: &FfmpegTools) -> MediaResult<MediaProbe> {
    let output = media_command(&tools.ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,avg_frame_rate,r_frame_rate,codec_name,profile,pix_fmt,duration,nb_frames,bit_rate",
            "-show_entries",
            "stream_tags=alpha_mode",
            "-show_entries",
            "format=format_name,duration,bit_rate",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .map_err(|source| MediaError::Spawn {
            program: tools.ffprobe.clone(),
            source,
        })?;
    if !output.status.success() {
        return Err(MediaError::Process {
            program: tools.ffprobe.display().to_string(),
            status: output.status.code(),
            stderr: truncate_stderr(&output.stderr),
        });
    }
    parse_probe_json(path, &output.stdout)
}

/// 纯解析：`ffprobe -of json` 的输出 → [`MediaProbe`]。
pub(crate) fn parse_probe_json(path: &Path, json: &[u8]) -> MediaResult<MediaProbe> {
    let root: Value = serde_json::from_slice(json)
        .map_err(|e| MediaError::Parse(format!("ffprobe JSON: {e}")))?;
    let stream = root
        .get("streams")
        .and_then(Value::as_array)
        .and_then(|streams| streams.first())
        .ok_or(MediaError::NoVideoStream)?;

    let width = number_u64(stream, "width").unwrap_or(0) as u32;
    let height = number_u64(stream, "height").unwrap_or(0) as u32;
    if width == 0 || height == 0 {
        return Err(MediaError::Parse("ffprobe 没有给出有效帧尺寸".into()));
    }

    let fps_text = stream
        .get("avg_frame_rate")
        .and_then(Value::as_str)
        .filter(|value| *value != "0/0")
        .or_else(|| stream.get("r_frame_rate").and_then(Value::as_str));
    let fps = fps_text.and_then(parse_ratio).unwrap_or(0.0);

    let format = root.get("format");
    let duration_s = number_f64(stream, "duration")
        .or_else(|| format.and_then(|format| number_f64(format, "duration")))
        .unwrap_or(0.0)
        .max(0.0);

    let codec = stream
        .get("codec_name")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let profile = stream
        .get("profile")
        .and_then(Value::as_str)
        .map(str::to_string);
    let pix_fmt = stream
        .get("pix_fmt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let alpha_tag = stream
        .get("tags")
        .and_then(|tags| {
            tags.get("alpha_mode")
                .or_else(|| tags.get("ALPHA_MODE"))
                .or_else(|| tags.get("Alpha_Mode"))
        })
        .map(|value| match value {
            Value::String(text) => text == "1",
            Value::Number(number) => number.as_u64() == Some(1),
            _ => false,
        })
        .unwrap_or(false);
    let has_alpha = alpha_tag || pix_fmt_has_alpha(&pix_fmt);

    let container = format
        .and_then(|format| format.get("format_name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let bit_rate = number_u64(stream, "bit_rate")
        .or_else(|| format.and_then(|format| number_u64(format, "bit_rate")));
    let nb_frames = number_u64(stream, "nb_frames");

    Ok(MediaProbe {
        path: path.to_path_buf(),
        width,
        height,
        duration_ms: (duration_s * 1000.0).round() as u64,
        fps,
        codec,
        profile,
        pix_fmt,
        has_alpha,
        container,
        nb_frames,
        bit_rate,
    })
}

fn number_f64(value: &Value, key: &str) -> Option<f64> {
    match value.get(key)? {
        Value::String(text) => text.parse().ok(),
        Value::Number(number) => number.as_f64(),
        _ => None,
    }
}

fn number_u64(value: &Value, key: &str) -> Option<u64> {
    match value.get(key)? {
        Value::String(text) => text.parse().ok(),
        Value::Number(number) => number.as_u64(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> MediaResult<MediaProbe> {
        parse_probe_json(Path::new("C:/media/sample.mp4"), json.as_bytes())
    }

    #[test]
    fn parses_h264_mp4_metadata() {
        let probe = parse(
            r#"{
              "streams": [{
                "codec_name": "h264",
                "profile": "High",
                "width": 1920,
                "height": 1080,
                "pix_fmt": "yuv420p",
                "avg_frame_rate": "30000/1001",
                "r_frame_rate": "60/1",
                "duration": "8.008000",
                "nb_frames": "240",
                "bit_rate": "12000000",
                "tags": {}
              }],
              "format": { "format_name": "mov,mp4,m4a,3gp,3g2,mj2", "duration": "8.008000", "bit_rate": "12010000" }
            }"#,
        )
        .unwrap();
        assert_eq!(probe.width, 1920);
        assert_eq!(probe.height, 1080);
        assert_eq!(probe.codec, "h264");
        assert_eq!(probe.profile.as_deref(), Some("High"));
        assert_eq!(probe.pix_fmt, "yuv420p");
        assert_eq!(probe.duration_ms, 8008);
        assert!((probe.fps - 29.970_029).abs() < 1e-5);
        assert!(!probe.has_alpha);
        assert_eq!(probe.nb_frames, Some(240));
        assert_eq!(probe.bit_rate, Some(12_000_000));
        assert_eq!(probe.alpha_decoder(), None);
        assert!(probe.container.unwrap().contains("mp4"));
    }

    #[test]
    fn detects_vp9_webm_alpha_from_tag() {
        let probe = parse(
            r#"{
              "streams": [{
                "codec_name": "vp9",
                "width": 1280,
                "height": 720,
                "pix_fmt": "yuv420p",
                "avg_frame_rate": "30/1",
                "tags": { "alpha_mode": "1" }
              }],
              "format": { "format_name": "matroska,webm", "duration": "4.000000" }
            }"#,
        )
        .unwrap();
        assert!(probe.has_alpha);
        assert_eq!(probe.alpha_decoder(), Some("libvpx-vp9"));
        assert_eq!(probe.duration_ms, 4000, "duration 回退到 format");
    }

    #[test]
    fn detects_numeric_alpha_tag_and_vp8_decoder() {
        let probe = parse(
            r#"{
              "streams": [{
                "codec_name": "vp8",
                "width": 640,
                "height": 360,
                "pix_fmt": "yuv420p",
                "avg_frame_rate": "0/0",
                "r_frame_rate": "24/1",
                "tags": { "alpha_mode": 1 }
              }]
            }"#,
        )
        .unwrap();
        assert!(probe.has_alpha);
        assert_eq!(probe.alpha_decoder(), Some("libvpx"));
        assert_eq!(probe.fps, 24.0, "avg 无效时回退 r_frame_rate");
        assert_eq!(probe.duration_ms, 0);
        assert_eq!(probe.container, None);
    }

    #[test]
    fn detects_prores4444_alpha_from_pix_fmt() {
        let probe = parse(
            r#"{
              "streams": [{
                "codec_name": "prores",
                "profile": "4444",
                "width": 640,
                "height": 360,
                "pix_fmt": "yuva444p12le",
                "avg_frame_rate": "30/1",
                "duration": "2.0"
              }]
            }"#,
        )
        .unwrap();
        assert!(probe.has_alpha);
        // ProRes 用 ffmpeg 自带解码器，不需要 libvpx。
        assert_eq!(probe.alpha_decoder(), None);
        assert_eq!(probe.duration_ms, 2000);
    }

    #[test]
    fn rejects_missing_video_stream() {
        let err = parse(r#"{"streams": [], "format": {"duration": "1.0"}}"#).unwrap_err();
        assert!(matches!(err, MediaError::NoVideoStream));
        let err = parse(r#"{"format": {"duration": "1.0"}}"#).unwrap_err();
        assert!(matches!(err, MediaError::NoVideoStream));
    }

    #[test]
    fn rejects_invalid_frame_size() {
        let err = parse(
            r#"{"streams": [{"codec_name":"h264","width":0,"height":1080,"pix_fmt":"yuv420p"}]}"#,
        )
        .unwrap_err();
        assert!(matches!(err, MediaError::Parse(_)));
    }

    #[test]
    fn rejects_invalid_json() {
        let err = parse("{not json").unwrap_err();
        assert!(matches!(err, MediaError::Parse(_)));
    }
}
