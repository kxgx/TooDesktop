//! Decoder abstraction shared by the Media Foundation and ffmpeg backends.

use std::path::{Path, PathBuf};
use std::time::Duration;

use egui::Color32;

use crate::chroma::ChromaKey;

#[derive(Clone, Debug, serde::Serialize)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    pub fps: f64,
    pub codec: String,
    pub has_alpha: bool,
    pub decoder: String,
}

#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pts: Duration,
    /// Premultiplied RGBA pixels, top-down. Move directly into `ColorImage`.
    pub pixels: Vec<Color32>,
    /// Time spent producing this frame (decode + conversion), for metrics.
    pub decode_ms: f64,
}

pub trait VideoDecoder {
    fn info(&self) -> &VideoInfo;
    fn next_frame(&mut self) -> anyhow::Result<Option<Frame>>;
    fn seek(&mut self, position: Duration) -> anyhow::Result<()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Mf,
    Ffmpeg,
}

impl Backend {
    pub fn parse(value: &str) -> anyhow::Result<Self> {
        match value.to_ascii_lowercase().as_str() {
            "mf" | "mediafoundation" | "media-foundation" => Ok(Self::Mf),
            "ffmpeg" | "cli" => Ok(Self::Ffmpeg),
            other => anyhow::bail!("unknown backend {other:?} (expected mf or ffmpeg)"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mf => "mf",
            Self::Ffmpeg => "ffmpeg",
        }
    }
}

/// Alpha handling for a source that has no usable alpha channel.
#[derive(Clone, Debug)]
pub struct AlphaOptions {
    pub key: Option<ChromaKey>,
}

impl Default for AlphaOptions {
    fn default() -> Self {
        Self { key: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MfOutput {
    /// RGB32 through the source-reader video processor (convenient, but the
    /// processor allocates a large surface pool and is slow at 4K).
    Rgb32,
    /// Native NV12 from the decoder + CPU BT.709 conversion (no video
    /// processor). Much lower working set; measured separately.
    Nv12,
}

impl MfOutput {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rgb32 => "rgb32",
            Self::Nv12 => "nv12",
        }
    }
}

#[derive(Clone, Debug)]
pub struct DecoderOptions {
    pub backend: Backend,
    /// Downscale while decoding when the source is wider than this.
    pub max_width: Option<u32>,
    pub alpha: AlphaOptions,
    /// Media Foundation output format (ignored by ffmpeg).
    pub mf_output: MfOutput,
    /// Optional `-hwaccel` value for the ffmpeg backend (e.g. `d3d11va`).
    pub ffmpeg_hwaccel: Option<String>,
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

impl Default for DecoderOptions {
    fn default() -> Self {
        Self {
            backend: Backend::Mf,
            max_width: None,
            alpha: AlphaOptions::default(),
            mf_output: MfOutput::Rgb32,
            ffmpeg_hwaccel: None,
            ffmpeg: PathBuf::from("ffmpeg"),
            ffprobe: PathBuf::from("ffprobe"),
        }
    }
}

pub fn open(path: &Path, options: &DecoderOptions) -> anyhow::Result<Box<dyn VideoDecoder>> {
    match options.backend {
        #[cfg(windows)]
        Backend::Mf => Ok(Box::new(super::decode::mf::MfDecoder::open(path, options)?)),
        #[cfg(not(windows))]
        Backend::Mf => anyhow::bail!("Media Foundation backend is only available on Windows"),
        Backend::Ffmpeg => Ok(Box::new(super::decode::ffmpeg::FfmpegDecoder::open(
            path, options,
        )?)),
    }
}

/// Frame-rate friendly duration: keep media time in integer milliseconds.
pub fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

pub mod ffmpeg;
#[cfg(windows)]
pub mod mf;

pub use ffmpeg::FfmpegDecoder;
#[cfg(windows)]
pub use mf::MfDecoder;
