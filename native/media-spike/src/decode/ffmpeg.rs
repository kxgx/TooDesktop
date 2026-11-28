//! ffmpeg CLI decode path.
//!
//! The spike intentionally uses the *shipped CLI* as a subprocess rather than
//! `ffmpeg-next`: no C headers/build system, easy to replace with a custom
//! minimal build, and the process boundary is a realistic distribution shape.
//! Frames arrive as raw RGBA on stdout, so no libav structs cross an ABI.

use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context};
use egui::Color32;

use crate::chroma::{key_pixel, rgba_bytes_to_pixels};
use crate::decode::{DecoderOptions, Frame, VideoDecoder, VideoInfo};
use crate::stats::round3;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Metadata returned by `ffprobe` (also used by the probe comparison).
#[derive(Clone, Debug, serde::Serialize)]
pub struct ProbeMeta {
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    pub fps: f64,
    pub codec: String,
    pub pix_fmt: String,
    pub has_alpha: bool,
}

pub fn ffprobe_json(path: &Path, ffprobe: &Path) -> anyhow::Result<ProbeMeta> {
    let output = command(ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,avg_frame_rate,r_frame_rate,codec_name,pix_fmt,duration",
            "-show_entries",
            "stream_tags=alpha_mode",
            "-show_entries",
            "format=duration",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .with_context(|| format!("spawn {} (is ffprobe on PATH?)", ffprobe.display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!("ffprobe failed: {}", stderr.trim()));
    }
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).context("parse ffprobe JSON output")?;
    let stream = json
        .get("streams")
        .and_then(|v| v.as_array())
        .and_then(|v| v.first())
        .ok_or_else(|| anyhow!("ffprobe found no video stream"))?;
    let width = stream.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let height = stream.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    if width == 0 || height == 0 {
        return Err(anyhow!("ffprobe reported no frame size"));
    }
    let fps_text = stream
        .get("avg_frame_rate")
        .and_then(|v| v.as_str())
        .filter(|value| *value != "0/0")
        .or_else(|| stream.get("r_frame_rate").and_then(|v| v.as_str()))
        .unwrap_or("30/1");
    let fps = parse_ratio(fps_text).unwrap_or(30.0);
    let codec = stream
        .get("codec_name")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();
    let pix_fmt = stream
        .get("pix_fmt")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let alpha_tag = stream
        .get("tags")
        .and_then(|tags| tags.get("alpha_mode").or_else(|| tags.get("ALPHA_MODE")))
        .and_then(|value| value.as_str())
        .map(|value| value == "1")
        .unwrap_or(false);
    let has_alpha = pix_fmt_has_alpha(&pix_fmt) || alpha_tag;
    let duration_s = stream
        .get("duration")
        .and_then(|v| v.as_str())
        .and_then(|v| v.parse::<f64>().ok())
        .or_else(|| {
            json.get("format")
                .and_then(|v| v.get("duration"))
                .and_then(|v| v.as_str())
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(0.0);
    Ok(ProbeMeta {
        width,
        height,
        duration_ms: (duration_s * 1000.0).round() as u64,
        fps,
        codec,
        has_alpha,
        pix_fmt,
    })
}

fn pix_fmt_has_alpha(pix_fmt: &str) -> bool {
    let lower = pix_fmt.to_ascii_lowercase();
    lower.starts_with("yuva")
        || lower.starts_with("rgba")
        || lower.starts_with("bgra")
        || lower.starts_with("argb")
        || lower.starts_with("abgr")
        || lower == "ya8"
}

fn parse_ratio(text: &str) -> Option<f64> {
    let (num, den) = text.split_once('/')?;
    let num: f64 = num.parse().ok()?;
    let den: f64 = den.parse().ok()?;
    if den == 0.0 {
        None
    } else {
        Some(num / den)
    }
}

pub struct FfmpegDecoder {
    /// `None` only between construction and the first (infallible) restart.
    process: Option<Child>,
    stdout: Option<BufReader<ChildStdout>>,
    stderr: Option<std::thread::JoinHandle<()>>,
    stderr_text: Arc<Mutex<String>>,
    info: VideoInfo,
    native: (u32, u32),
    width: u32,
    height: u32,
    frame_bytes: usize,
    buffer: Vec<u8>,
    opaque: Vec<Color32>,
    opaque_path: bool,
    frame_index: u64,
    seek_offset: Duration,
    chroma: Option<crate::chroma::ChromaKey>,
    frame_interval_ms: f64,
    path: PathBuf,
    ffmpeg: PathBuf,
    max_width: Option<u32>,
    hwaccel: Option<String>,
    libvpx_alpha: bool,
    finished: bool,
}

impl FfmpegDecoder {
    pub fn open(path: &Path, options: &DecoderOptions) -> anyhow::Result<Self> {
        let meta = ffprobe_json(path, &options.ffprobe)?;
        let libvpx_alpha = meta.has_alpha && meta.codec.eq_ignore_ascii_case("vp9");
        let mut decoder = Self {
            process: None,
            stdout: None,
            stderr: None,
            stderr_text: Arc::new(Mutex::new(String::new())),
            info: VideoInfo {
                width: meta.width,
                height: meta.height,
                duration_ms: meta.duration_ms,
                fps: meta.fps,
                codec: meta.codec,
                has_alpha: meta.has_alpha,
                decoder: "ffmpeg-cli/rgba".into(),
            },
            native: (meta.width, meta.height),
            width: meta.width,
            height: meta.height,
            frame_bytes: (meta.width * meta.height * 4) as usize,
            buffer: Vec::new(),
            opaque: Vec::new(),
            opaque_path: !meta.has_alpha && options.alpha.key.is_none(),
            frame_index: 0,
            seek_offset: Duration::ZERO,
            chroma: options.alpha.key,
            frame_interval_ms: if meta.fps > 0.0 {
                1000.0 / meta.fps
            } else {
                33.333
            },
            path: path.to_path_buf(),
            ffmpeg: options.ffmpeg.clone(),
            max_width: options.max_width,
            hwaccel: options.ffmpeg_hwaccel.clone(),
            libvpx_alpha,
            finished: false,
        };
        decoder.restart(Duration::ZERO)?;
        Ok(decoder)
    }

    fn restart(&mut self, seek: Duration) -> anyhow::Result<()> {
        self.stop_child();
        let (width, height) = self.target_size();
        let mut command = command(&self.ffmpeg);
        command
            .arg("-nostdin")
            .arg("-hide_banner")
            .arg("-loglevel")
            .arg("error");
        if seek > Duration::ZERO {
            command.arg("-ss").arg(format!("{:.3}", seek.as_secs_f64()));
        }
        if let Some(hwaccel) = &self.hwaccel {
            command
                .arg("-hwaccel")
                .arg(hwaccel)
                .arg("-hwaccel_output_format")
                .arg("nv12");
        }
        if self.libvpx_alpha {
            // The native VP9 decoder ignores the WebM alpha side data; libvpx
            // is the only decoder in this build that reconstructs it.
            command.arg("-c:v").arg("libvpx-vp9");
        }
        command.arg("-i").arg(&self.path);
        command.arg("-map").arg("0:v:0").arg("-an").arg("-sn");
        command
            .arg("-vf")
            .arg(format!("format=rgba,scale={width}:{height}:flags=bilinear"));
        command.arg("-fps_mode").arg("passthrough");
        command
            .arg("-f")
            .arg("rawvideo")
            .arg("-pix_fmt")
            .arg("rgba")
            .arg("-");
        command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null());
        let mut child = command
            .spawn()
            .with_context(|| format!("spawn {} (is ffmpeg on PATH?)", self.ffmpeg.display()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("ffmpeg stdout unavailable"))?;
        let stderr = child.stderr.take();
        let text = Arc::new(Mutex::new(String::new()));
        let sink = text.clone();
        let handle = stderr.map(|pipe| std::thread::spawn(move || drain_stderr(pipe, sink)));
        self.process = Some(child);
        self.stdout = Some(BufReader::with_capacity(1 << 20, stdout));
        self.stderr = handle;
        self.stderr_text = text;
        self.width = width;
        self.height = height;
        self.frame_bytes = (width * height * 4) as usize;
        self.buffer.clear();
        self.buffer.resize(self.frame_bytes, 0);
        self.opaque.clear();
        if self.opaque_path {
            self.opaque = vec![Color32::TRANSPARENT; (width * height) as usize];
        }
        self.frame_index = 0;
        self.seek_offset = seek;
        self.finished = false;
        self.info.width = width;
        self.info.height = height;
        if (width, height) != self.native {
            self.info.decoder = "ffmpeg-cli/rgba/scaled".into();
        }
        Ok(())
    }

    fn target_size(&self) -> (u32, u32) {
        match self.max_width {
            Some(max) if self.native.0 > max => {
                let scale = max as f64 / self.native.0 as f64;
                (
                    even((self.native.0 as f64 * scale).round() as u32),
                    even((self.native.1 as f64 * scale).round() as u32),
                )
            }
            _ => self.native,
        }
    }

    fn stop_child(&mut self) {
        if let Some(mut child) = self.process.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.stdout = None;
        if let Some(handle) = self.stderr.take() {
            let _ = handle.join();
        }
    }
}

impl VideoDecoder for FfmpegDecoder {
    fn info(&self) -> &VideoInfo {
        &self.info
    }

    fn next_frame(&mut self) -> anyhow::Result<Option<Frame>> {
        if self.finished {
            return Ok(None);
        }
        let started = Instant::now();
        let stdout = self
            .stdout
            .as_mut()
            .ok_or_else(|| anyhow!("ffmpeg process is not running"))?;
        let mut filled = 0usize;
        let opaque = self.opaque_path;
        let destination: &mut [u8] = if opaque {
            // SAFETY: `opaque` has exactly width*height Color32 elements, each
            // four bytes, and every byte is overwritten before the frame is
            // handed out.
            unsafe {
                std::slice::from_raw_parts_mut(
                    self.opaque.as_mut_ptr() as *mut u8,
                    self.frame_bytes,
                )
            }
        } else {
            &mut self.buffer
        };
        while filled < self.frame_bytes {
            match stdout.read(&mut destination[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error).context("read rawvideo from ffmpeg"),
            }
        }
        if filled == 0 {
            self.finished = true;
            return Ok(None);
        }
        if filled < self.frame_bytes {
            self.finished = true;
            let stderr = self
                .stderr_text
                .lock()
                .map(|text| text.clone())
                .unwrap_or_default();
            return Err(anyhow!(
                "ffmpeg ended mid-frame ({filled}/{} bytes): {}",
                self.frame_bytes,
                stderr.trim()
            ));
        }
        let pts = self.seek_offset
            + Duration::from_secs_f64(self.frame_index as f64 * self.frame_interval_ms / 1000.0);
        self.frame_index += 1;
        let pixels = if opaque {
            let count = (self.width * self.height) as usize;
            let pixels = std::mem::take(&mut self.opaque);
            self.opaque = vec![Color32::TRANSPARENT; count];
            pixels
        } else {
            match &self.chroma {
                Some(key) => {
                    let mut pixels = Vec::with_capacity((self.width * self.height) as usize);
                    for px in self.buffer.chunks_exact(4) {
                        pixels.push(key_pixel(px[0], px[1], px[2], key));
                    }
                    pixels
                }
                None => rgba_bytes_to_pixels(&self.buffer),
            }
        };
        Ok(Some(Frame {
            width: self.width,
            height: self.height,
            pts,
            pixels,
            decode_ms: round3(started.elapsed().as_secs_f64() * 1000.0),
        }))
    }

    fn seek(&mut self, position: Duration) -> anyhow::Result<()> {
        // Restart the process with a fast input seek. This is the simplest way
        // to preserve an exact frame index without an ABI decoder.
        self.restart(position)
    }
}

impl Drop for FfmpegDecoder {
    fn drop(&mut self) {
        self.stop_child();
    }
}

fn even(value: u32) -> u32 {
    (value.max(2)) & !1
}

fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn drain_stderr(mut pipe: ChildStderr, sink: Arc<Mutex<String>>) {
    let mut buffer = [0u8; 4096];
    loop {
        match pipe.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                if let Ok(mut text) = sink.lock() {
                    text.push_str(&String::from_utf8_lossy(&buffer[..n]));
                    if text.len() > 16 * 1024 {
                        let keep = text.len() - 16 * 1024;
                        text.drain(..keep);
                    }
                }
            }
            Err(_) => break,
        }
    }
}
