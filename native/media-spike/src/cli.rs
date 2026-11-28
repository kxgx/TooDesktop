//! Tiny hand-written argument parser: one less dependency and the spike is a
//! CLI-first tool.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{anyhow, bail};

use crate::chroma::{ChromaKey, Rgb};
use crate::decode::{AlphaOptions, Backend, DecoderOptions, MfOutput};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlphaMode {
    Off,
    Auto,
    Chroma,
}

impl AlphaMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Auto => "auto",
            Self::Chroma => "chroma",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeBackend {
    Mf,
    Ffprobe,
    Ffmpeg,
}

impl ProbeBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mf => "mf",
            Self::Ffprobe => "ffprobe",
            Self::Ffmpeg => "ffmpeg",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Cli {
    pub program: String,
    pub backend: Backend,
    pub media: Vec<PathBuf>,
    pub autoplay: bool,
    pub paused: bool,
    pub r#loop: bool,
    pub advance: bool,
    pub auto_exit: Option<Duration>,
    pub clip_seconds: Option<f64>,
    pub window: (f32, f32),
    pub vsync: bool,
    pub stats: Option<PathBuf>,
    pub screenshot: Option<PathBuf>,
    pub screenshot_at_ms: f64,
    pub alpha: AlphaMode,
    pub key: ChromaKey,
    pub max_width: Option<u32>,
    pub mf_output: MfOutput,
    pub hwaccel: Option<String>,
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub bench: bool,
    pub bench_frames: Option<u64>,
    pub probe: Option<PathBuf>,
    pub probe_backend: ProbeBackend,
    pub thumb: Option<PathBuf>,
    pub dump_frame: Option<PathBuf>,
    pub report: Option<PathBuf>,
    pub no_video: bool,
    pub title: String,
    pub help: bool,
}

impl Default for Cli {
    fn default() -> Self {
        Self {
            program: "media-spike".into(),
            backend: Backend::Mf,
            media: Vec::new(),
            autoplay: true,
            paused: false,
            r#loop: false,
            advance: true,
            auto_exit: None,
            clip_seconds: None,
            window: (1280.0, 720.0),
            vsync: true,
            stats: None,
            screenshot: None,
            screenshot_at_ms: 1500.0,
            alpha: AlphaMode::Auto,
            key: ChromaKey::default(),
            max_width: None,
            mf_output: MfOutput::Rgb32,
            hwaccel: None,
            ffmpeg: PathBuf::from("ffmpeg"),
            ffprobe: PathBuf::from("ffprobe"),
            bench: false,
            bench_frames: None,
            probe: None,
            probe_backend: ProbeBackend::Mf,
            thumb: None,
            dump_frame: None,
            report: None,
            no_video: false,
            title: "TooDesktop media-spike".into(),
            help: false,
        }
    }
}

impl Cli {
    pub fn parse() -> anyhow::Result<Self> {
        Self::parse_from(std::env::args().skip(1))
    }

    pub fn parse_from<I: IntoIterator<Item = String>>(args: I) -> anyhow::Result<Self> {
        let mut cli = Self::default();
        let mut args = args.into_iter().peekable();
        let mut ffmpeg_explicit = false;
        let mut ffprobe_explicit = false;
        while let Some(arg) = args.next() {
            let mut next = |name: &str| -> anyhow::Result<String> {
                args.next().ok_or_else(|| anyhow!("{name} needs a value"))
            };
            match arg.as_str() {
                "-h" | "--help" => cli.help = true,
                "--backend" => cli.backend = Backend::parse(&next("--backend")?)?,
                "--media" | "-i" => cli.media.push(PathBuf::from(next("--media")?)),
                "--autoplay" => cli.autoplay = true,
                "--paused" | "--no-autoplay" => cli.paused = true,
                "--loop" => cli.r#loop = true,
                "--no-advance" => cli.advance = false,
                "--hold-secs" | "--auto-exit-secs" | "--exit-after" => {
                    cli.auto_exit = Some(Duration::from_secs_f64(parse_f64(
                        "--auto-exit-secs",
                        &next("--auto-exit-secs")?,
                    )?))
                }
                "--clip-seconds" => {
                    cli.clip_seconds = Some(parse_f64("--clip-seconds", &next("--clip-seconds")?)?)
                }
                "--window" => {
                    let value = next("--window")?;
                    let (w, h) = value
                        .split_once(['x', 'X'])
                        .ok_or_else(|| anyhow!("--window wants WxH, got {value:?}"))?;
                    cli.window = (w.parse()?, h.parse()?);
                }
                "--vsync" => {
                    let value = next("--vsync")?;
                    cli.vsync = match value.as_str() {
                        "on" | "true" | "1" => true,
                        "off" | "false" | "0" => false,
                        other => bail!("--vsync wants on/off, got {other:?}"),
                    }
                }
                "--stats" => cli.stats = Some(PathBuf::from(next("--stats")?)),
                "--screenshot" => cli.screenshot = Some(PathBuf::from(next("--screenshot")?)),
                "--screenshot-at-ms" => {
                    cli.screenshot_at_ms =
                        parse_f64("--screenshot-at-ms", &next("--screenshot-at-ms")?)?
                }
                "--alpha" => {
                    cli.alpha = match next("--alpha")?.as_str() {
                        "off" | "none" => AlphaMode::Off,
                        "auto" => AlphaMode::Auto,
                        "chroma" | "key" => AlphaMode::Chroma,
                        other => bail!("--alpha wants off/auto/chroma, got {other:?}"),
                    }
                }
                "--chroma" => {
                    let value = next("--chroma")?;
                    cli.key.color = Rgb::parse(&value)
                        .ok_or_else(|| anyhow!("--chroma wants RRGGBB, got {value:?}"))?;
                    cli.alpha = AlphaMode::Chroma;
                }
                "--tolerance" => {
                    cli.key.tolerance = parse_f64("--tolerance", &next("--tolerance")?)? as f32
                }
                "--softness" => {
                    cli.key.softness = parse_f64("--softness", &next("--softness")?)? as f32
                }
                "--despill" => {
                    cli.key.despill = parse_f64("--despill", &next("--despill")?)? as f32
                }
                "--max-width" | "--scale-width" => {
                    cli.max_width = Some(
                        next("--max-width")?
                            .parse()
                            .map_err(|_| anyhow!("--max-width wants an integer"))?,
                    )
                }
                "--mf-nv12" | "--nv12" => cli.mf_output = MfOutput::Nv12,
                "--mf-rgb32" => cli.mf_output = MfOutput::Rgb32,
                "--hwaccel" => {
                    let value = next("--hwaccel")?;
                    cli.hwaccel = if value == "none" || value == "off" {
                        None
                    } else {
                        Some(value)
                    }
                }
                "--ffmpeg" => {
                    cli.ffmpeg = PathBuf::from(next("--ffmpeg")?);
                    ffmpeg_explicit = true;
                }
                "--ffprobe" => {
                    cli.ffprobe = PathBuf::from(next("--ffprobe")?);
                    ffprobe_explicit = true;
                }
                "--bench" => cli.bench = true,
                "--frames" => {
                    cli.bench_frames = Some(
                        next("--frames")?
                            .parse()
                            .map_err(|_| anyhow!("--frames wants an integer"))?,
                    )
                }
                "--probe" => cli.probe = Some(PathBuf::from(next("--probe")?)),
                "--probe-backend" => {
                    cli.probe_backend = match next("--probe-backend")?.as_str() {
                        "mf" => ProbeBackend::Mf,
                        "ffprobe" => ProbeBackend::Ffprobe,
                        "ffmpeg" | "cli" => ProbeBackend::Ffmpeg,
                        other => bail!("--probe-backend wants mf/ffprobe/ffmpeg, got {other:?}"),
                    }
                }
                "--thumb" => cli.thumb = Some(PathBuf::from(next("--thumb")?)),
                "--dump-frame" | "--frame" => {
                    cli.dump_frame = Some(PathBuf::from(next("--dump-frame")?))
                }
                "--report" | "--json" => cli.report = Some(PathBuf::from(next("--report")?)),
                "--no-video" => cli.no_video = true,
                "--title" => cli.title = next("--title")?,
                other if other.starts_with('-') => bail!("unknown option {other:?} (try --help)"),
                other => cli.media.push(PathBuf::from(other)),
            }
        }
        if ffmpeg_explicit && !ffprobe_explicit {
            cli.ffprobe = crate::probe::sibling_tool(&cli.ffmpeg, "ffprobe");
        }
        if cli.paused {
            cli.autoplay = false;
        }
        Ok(cli)
    }

    pub fn decoder_options(&self) -> DecoderOptions {
        let alpha = match self.alpha {
            AlphaMode::Chroma => AlphaOptions {
                key: Some(self.key),
            },
            _ => AlphaOptions::default(),
        };
        DecoderOptions {
            backend: self.backend,
            max_width: self.max_width,
            alpha,
            mf_output: self.mf_output,
            ffmpeg_hwaccel: self.hwaccel.clone(),
            ffmpeg: self.ffmpeg.clone(),
            ffprobe: self.ffprobe.clone(),
        }
    }

    pub fn help_text(&self) -> String {
        format!(
            "\
{program} — TooDesktop media-surface A/B spike

GUI player:
  {program} --backend mf|ffmpeg --media FILE [--media FILE ...] [--loop]
           [--alpha off|auto|chroma] [--chroma 00B140] [--max-width 1920]
           [--window 1280x720] [--stats out.json] [--screenshot shot.png]
           [--auto-exit-secs 15] [--clip-seconds 3] [--no-video]

Decode benchmark (no window; JSON on stdout or --report):
  {program} --bench --backend mf|ffmpeg --media FILE [--frames N] [--max-width 1920]

Probe / thumbnail:
  {program} --probe FILE --probe-backend mf|ffprobe|ffmpeg --thumb out.png --report out.json

Environment:
  --ffmpeg PATH / --ffprobe PATH   default: ffmpeg / ffprobe from PATH
",
            program = self.program
        )
    }
}

fn parse_f64(name: &str, value: &str) -> anyhow::Result<f64> {
    value
        .parse()
        .map_err(|_| anyhow!("{name} wants a number, got {value:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(items: &[&str]) -> Cli {
        Cli::parse_from(items.iter().map(|value| value.to_string())).expect("parse")
    }

    #[test]
    fn parses_media_and_backend() {
        let cli = parse(&[
            "--backend",
            "ffmpeg",
            "--media",
            "a.mp4",
            "b.webm",
            "--loop",
        ]);
        assert_eq!(cli.backend, Backend::Ffmpeg);
        assert_eq!(cli.media.len(), 2);
        assert!(cli.r#loop);
    }

    #[test]
    fn chroma_flag_implies_chroma_mode() {
        let cli = parse(&["--chroma", "#00b140", "--tolerance", "0.2"]);
        assert_eq!(cli.alpha, AlphaMode::Chroma);
        assert_eq!(cli.key.color, Rgb::GREEN);
        assert!((cli.key.tolerance - 0.2).abs() < 1e-6);
    }

    #[test]
    fn ffmpeg_path_derives_ffprobe_sibling() {
        let cli = parse(&["--ffmpeg", r"C:\tools\ffmpeg.exe"]);
        assert_eq!(cli.ffprobe, PathBuf::from(r"C:\tools\ffprobe.exe"));
    }

    #[test]
    fn rejects_unknown_option() {
        let error = Cli::parse_from(["--nope".to_string()])
            .unwrap_err()
            .to_string();
        assert!(error.contains("unknown option"));
    }
}
