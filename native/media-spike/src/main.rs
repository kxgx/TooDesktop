use std::time::Instant;

use anyhow::Context;
use media_spike::cli::{Cli, ProbeBackend};
use media_spike::{app, bench, probe};

fn main() {
    if let Err(error) = run() {
        eprintln!("media-spike: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> anyhow::Result<()> {
    let start = Instant::now();
    let cli = Cli::parse()?;
    if cli.help {
        println!("{}", cli.help_text());
        return Ok(());
    }
    if cli.bench {
        if cli.media.is_empty() {
            anyhow::bail!("--bench needs at least one --media FILE");
        }
        bench::run(&cli)?;
        return Ok(());
    }
    if let Some(path) = &cli.probe {
        return run_probe(&cli, path);
    }
    run_gui(cli, start)
}

fn run_probe(cli: &Cli, path: &std::path::Path) -> anyhow::Result<()> {
    let thumbnail = cli.thumb.clone();
    let report = match cli.probe_backend {
        ProbeBackend::Mf => probe::probe_mf(
            path,
            cli.max_width,
            thumbnail.as_deref(),
            cli.dump_frame.as_deref(),
            640,
        )?,
        ProbeBackend::Ffprobe => probe::probe_ffprobe(path, &cli.ffprobe, 640)?,
        ProbeBackend::Ffmpeg => {
            let thumbnail = thumbnail
                .clone()
                .ok_or_else(|| anyhow::anyhow!("--probe-backend ffmpeg needs --thumb out.png"))?;
            probe::probe_ffmpeg_thumb(path, &cli.ffmpeg, &cli.ffprobe, 640, &thumbnail)?
        }
    };
    if let Some(path) = &cli.report {
        probe::write_report(&report, path)?;
    }
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn run_gui(cli: Cli, start: Instant) -> anyhow::Result<()> {
    if cli.media.is_empty() && !cli.no_video {
        anyhow::bail!("no --media FILE (use --no-video for an idle memory baseline)");
    }
    let window = cli.window;
    let title = cli.title.clone();
    let vsync = cli.vsync;
    let mut native_options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([window.0, window.1])
            .with_min_inner_size([480.0, 300.0])
            .with_title(title.clone()),
        persist_window: false,
        ..Default::default()
    };
    native_options.glow_options.vsync = vsync;
    native_options.renderer = eframe::Renderer::Glow;
    eframe::run_native(
        &title,
        native_options,
        Box::new(move |cc| {
            let app = app::SpikeApp::new(cc, cli, start);
            Ok(Box::new(app))
        }),
    )
    .map_err(|error| anyhow::anyhow!("eframe: {error}"))
    .context("run egui player")
}
