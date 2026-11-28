//! Process-lifetime metrics and JSON serialisation helpers.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use serde::Serialize;

pub fn now_ms() -> f64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
        * 1000.0
}

/// Small wrapper around `Instant` so every run reports startup the same way.
#[derive(Clone, Copy, Debug)]
pub struct RunClock {
    start: Instant,
}

impl RunClock {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }

    pub fn elapsed_ms(&self) -> f64 {
        self.start.elapsed().as_secs_f64() * 1000.0
    }
}

impl Default for RunClock {
    fn default() -> Self {
        Self::new()
    }
}

pub fn percentile(values: &mut [f64], p: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(|a, b| a.total_cmp(b));
    let rank = ((values.len() - 1) as f64 * p.clamp(0.0, 1.0)).round() as usize;
    Some(values[rank])
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Timing {
    pub count: usize,
    pub mean_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
}

impl Timing {
    pub fn from_values(values: &[f64]) -> Self {
        if values.is_empty() {
            return Self::default();
        }
        let mut sorted = values.to_vec();
        let mean = sorted.iter().sum::<f64>() / sorted.len() as f64;
        let p50 = percentile(&mut sorted, 0.50).unwrap_or_default();
        let p95 = percentile(&mut sorted, 0.95).unwrap_or_default();
        let max = sorted.last().copied().unwrap_or_default();
        Self {
            count: values.len(),
            mean_ms: round3(mean),
            p50_ms: round3(p50),
            p95_ms: round3(p95),
            max_ms: round3(max),
        }
    }
}

pub fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Stats {
    pub schema: u32,
    pub mode: String,
    pub backend: String,
    pub media: Vec<String>,
    pub alpha: String,
    pub window: Option<String>,
    pub pixels_per_point: Option<f32>,
    pub startup_ms: Option<f64>,
    pub first_frame_ms: Option<f64>,
    pub play_seconds: Option<f64>,
    pub decoded_frames: u64,
    pub presented_frames: u64,
    pub dropped_frames: u64,
    pub decode_fps: Option<f64>,
    pub present_fps: Option<f64>,
    pub decode_ms: Option<Timing>,
    pub switch_gap_ms: Vec<f64>,
    pub info: Vec<serde_json::Value>,
    pub texture_bytes: Option<u64>,
    pub working_set_mb: Option<f64>,
    pub private_mb: Option<f64>,
    pub cpu_seconds: Option<f64>,
    pub notes: Vec<String>,
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Stats {
    pub fn new(mode: &str) -> Self {
        Self {
            schema: 1,
            mode: mode.into(),
            ..Default::default()
        }
    }

    pub fn write(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_are_stable_for_small_samples() {
        let mut values = [3.0, 1.0, 2.0, 4.0, 5.0];
        assert_eq!(percentile(&mut values, 0.5), Some(3.0));
        assert_eq!(percentile(&mut values, 1.0), Some(5.0));
        assert_eq!(percentile(&mut [], 0.5), None);
    }

    #[test]
    fn timing_reports_count_and_bounds() {
        let timing = Timing::from_values(&[1.0, 2.0, 3.0]);
        assert_eq!(timing.count, 3);
        assert!((timing.mean_ms - 2.0).abs() < 1e-9);
        assert!(timing.max_ms >= 3.0);
    }
}
