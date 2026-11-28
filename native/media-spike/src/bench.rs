//! Decode-only benchmark: no window, no display pacing. Measures the decoder
//! ceiling (1080p/1440p/4K fps) and the CPU time per decoded frame.

use std::path::Path;
use std::time::Instant;

use anyhow::Context;
use serde::Serialize;

use crate::cli::Cli;
use crate::decode::{open, VideoInfo};
use crate::stats::{percentile, round3, Timing};
use crate::sysinfo;

#[derive(Serialize, Clone, Debug)]
pub struct BenchReport {
    pub backend: String,
    pub path: String,
    pub alpha: String,
    pub max_width: Option<u32>,
    pub open_ms: f64,
    pub first_frame_ms: f64,
    pub frames: u64,
    pub wall_seconds: f64,
    pub decode_fps: f64,
    pub decode_ms: Timing,
    pub info: VideoInfo,
    pub cpu_seconds: f64,
    pub cpu_percent_one_core: f64,
    pub cpu_percent_all_cores: f64,
    pub working_set_mb: f64,
    pub private_mb: f64,
    pub texture_bytes_per_frame: u64,
}

pub fn run(cli: &Cli) -> anyhow::Result<Vec<BenchReport>> {
    let options = cli.decoder_options();
    let mut reports = Vec::new();
    for path in &cli.media {
        let report = bench_one(path, cli, &options)?;
        reports.push(report);
    }
    let json = if reports.len() == 1 {
        serde_json::to_value(&reports[0])?
    } else {
        serde_json::to_value(&reports)?
    };
    let text = serde_json::to_string_pretty(&json)?;
    if let Some(report_path) = &cli.report {
        if let Some(parent) = report_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(report_path, &text)?;
    }
    println!("{text}");
    Ok(reports)
}

fn bench_one(
    path: &Path,
    cli: &Cli,
    options: &crate::decode::DecoderOptions,
) -> anyhow::Result<BenchReport> {
    let open_started = Instant::now();
    let mut decoder = open(path, options).with_context(|| format!("open {}", path.display()))?;
    let open_ms = open_started.elapsed().as_secs_f64() * 1000.0;
    let info = decoder.info().clone();
    let usage_before = sysinfo::usage();
    let started = Instant::now();
    let first_started = Instant::now();
    let first = decoder
        .next_frame()
        .with_context(|| format!("decode first frame of {}", path.display()))?;
    let first_frame_ms = first_started.elapsed().as_secs_f64() * 1000.0;
    let mut frames = u64::from(first.is_some());
    let mut decode_ms = Vec::with_capacity(512);
    if let Some(frame) = first {
        decode_ms.push(frame.decode_ms);
    }
    let limit = cli.bench_frames.unwrap_or(u64::MAX);
    while frames < limit {
        match decoder.next_frame()? {
            Some(frame) => {
                frames += 1;
                decode_ms.push(frame.decode_ms);
            }
            None => break,
        }
    }
    let wall = started.elapsed().as_secs_f64();
    let usage_after = sysinfo::usage();
    let cpu = (usage_after.cpu_seconds - usage_before.cpu_seconds).max(0.0);
    let cores = std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1) as f64;
    let mut sorted = decode_ms.clone();
    let p50 = percentile(&mut sorted, 0.5).unwrap_or_default();
    let p95 = percentile(&mut sorted, 0.95).unwrap_or_default();
    let mean = if decode_ms.is_empty() {
        0.0
    } else {
        decode_ms.iter().sum::<f64>() / decode_ms.len() as f64
    };
    let timing = Timing {
        count: decode_ms.len(),
        mean_ms: round3(mean),
        p50_ms: round3(p50),
        p95_ms: round3(p95),
        max_ms: round3(decode_ms.iter().copied().fold(0.0, f64::max)),
    };
    Ok(BenchReport {
        backend: cli.backend.as_str().into(),
        path: path.display().to_string(),
        alpha: cli.alpha.as_str().into(),
        max_width: cli.max_width,
        open_ms: round3(open_ms),
        first_frame_ms: round3(first_frame_ms),
        frames,
        wall_seconds: round3(wall),
        decode_fps: round3(if wall > 0.0 {
            frames as f64 / wall
        } else {
            0.0
        }),
        decode_ms: timing,
        info: info.clone(),
        cpu_seconds: round3(cpu),
        cpu_percent_one_core: round3(if wall > 0.0 { cpu / wall * 100.0 } else { 0.0 }),
        cpu_percent_all_cores: round3(if wall > 0.0 {
            cpu / wall / cores * 100.0
        } else {
            0.0
        }),
        working_set_mb: round3(usage_after.working_set_mb),
        private_mb: round3(usage_after.private_mb),
        texture_bytes_per_frame: texture_bytes(info.width, info.height),
    })
}

/// Shared by GUI stats: frame payload bytes for one RGBA texture.
pub fn texture_bytes(width: u32, height: u32) -> u64 {
    u64::from(width) * u64::from(height) * 4
}
