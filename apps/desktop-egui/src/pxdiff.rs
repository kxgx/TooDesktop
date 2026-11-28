//! 逐像素对比（pxdiff 核心逻辑）：比较两张同尺寸 PNG，统计差异像素/占比/
//! 差异区域包围盒，并生成热力图（差异像素标红）。
//!
//! 容差规则：每个颜色通道差值绝对值 ≤ threshold（缺省 ±2）即视为相同；
//! 一个像素任一通道超出容差即计为差异像素。

use image::{Rgba, RgbaImage};

/// 比较结果统计。
#[derive(Debug, Clone, PartialEq)]
pub struct DiffStats {
    pub width: u32,
    pub height: u32,
    pub total_pixels: u64,
    /// 差异像素数。
    pub diff_pixels: u64,
    /// 差异占比（0.0 ~ 1.0）。
    pub diff_ratio: f64,
    /// 差异像素包围盒 [x0, y0, x1, y1]（含端点）；无差异时为 None。
    pub bbox: Option<[u32; 4]>,
    /// 所有通道中观察到的最大绝对差值。
    pub max_channel_delta: u8,
    /// 本次比较使用的每通道容差。
    pub threshold: u8,
}

impl DiffStats {
    pub fn is_identical(&self) -> bool {
        self.diff_pixels == 0
    }
}

/// 比较失败原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompareError {
    /// 尺寸不同，直接报尺寸差异不做像素比较。
    SizeMismatch { a: (u32, u32), b: (u32, u32) },
}

impl std::fmt::Display for CompareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CompareError::SizeMismatch { a, b } => {
                write!(f, "尺寸差异：A {}x{} vs B {}x{}", a.0, a.1, b.0, b.1)
            }
        }
    }
}

impl std::error::Error for CompareError {}

/// 逐像素比较。`threshold` 为每通道容差（±N）。
pub fn compare(a: &RgbaImage, b: &RgbaImage, threshold: u8) -> Result<DiffStats, CompareError> {
    if a.dimensions() != b.dimensions() {
        return Err(CompareError::SizeMismatch {
            a: a.dimensions(),
            b: b.dimensions(),
        });
    }
    let (w, h) = a.dimensions();
    let total = w as u64 * h as u64;
    let mut diff_pixels = 0u64;
    let mut max_delta = 0u8;
    let mut bbox: Option<[u32; 4]> = None;

    for y in 0..h {
        for x in 0..w {
            let pa = a.get_pixel(x, y).0;
            let pb = b.get_pixel(x, y).0;
            let mut pixel_diff = false;
            for ch in 0..4 {
                let d = pa[ch].abs_diff(pb[ch]);
                if d > max_delta {
                    max_delta = d;
                }
                if d > threshold {
                    pixel_diff = true;
                }
            }
            if pixel_diff {
                diff_pixels += 1;
                bbox = Some(match bbox {
                    None => [x, y, x, y],
                    Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
                });
            }
        }
    }

    Ok(DiffStats {
        width: w,
        height: h,
        total_pixels: total,
        diff_pixels,
        diff_ratio: if total == 0 {
            0.0
        } else {
            diff_pixels as f64 / total as f64
        },
        bbox,
        max_channel_delta: max_delta,
        threshold,
    })
}

/// 热力图：以 A 的灰度压暗图为底，差异像素标红（255, 0, 0, 255）。
pub fn render_heatmap(
    a: &RgbaImage,
    b: &RgbaImage,
    threshold: u8,
) -> Result<RgbaImage, CompareError> {
    if a.dimensions() != b.dimensions() {
        return Err(CompareError::SizeMismatch {
            a: a.dimensions(),
            b: b.dimensions(),
        });
    }
    let (w, h) = a.dimensions();
    let mut out = RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let pa = a.get_pixel(x, y).0;
            let pb = b.get_pixel(x, y).0;
            let mut pixel_diff = false;
            for ch in 0..4 {
                if pa[ch].abs_diff(pb[ch]) > threshold {
                    pixel_diff = true;
                    break;
                }
            }
            if pixel_diff {
                out.put_pixel(x, y, Rgba([255, 0, 0, 255]));
            } else {
                // 灰度压暗底图：(r+g+b)/3 / 2，略偏冷色便于区分
                let lum = ((pa[0] as u32 + pa[1] as u32 + pa[2] as u32) / 3 / 2) as u8;
                out.put_pixel(x, y, Rgba([lum, lum, lum, 255]));
            }
        }
    }
    Ok(out)
}

/// 比较并生成热力图（一次遍历等价的两次遍历实现，图小开销可忽略）。
pub fn compare_and_heatmap(
    a: &RgbaImage,
    b: &RgbaImage,
    threshold: u8,
) -> Result<(DiffStats, RgbaImage), CompareError> {
    let stats = compare(a, b, threshold)?;
    let heatmap = render_heatmap(a, b, threshold)?;
    Ok((stats, heatmap))
}

/// 默认每通道容差。
pub const DEFAULT_THRESHOLD: u8 = 2;

/// CLI 参数（供 bin 使用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PxdiffArgs {
    pub a: std::path::PathBuf,
    pub b: std::path::PathBuf,
    pub out: Option<std::path::PathBuf>,
    pub threshold: u8,
}

/// 解析 `pxdiff <a.png> <b.png> [--out diff.png] [--threshold N]`。
pub fn parse_args(args: &[String]) -> Result<PxdiffArgs, String> {
    let mut positional: Vec<String> = Vec::new();
    let mut out: Option<std::path::PathBuf> = None;
    let mut threshold: Option<u8> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out" | "-o" => {
                i += 1;
                let v = args.get(i).ok_or("--out 需要输出路径")?;
                out = Some(std::path::PathBuf::from(v));
            }
            "--threshold" | "-t" => {
                i += 1;
                let v = args.get(i).ok_or("--threshold 需要数值")?;
                let n: u32 = v.parse().map_err(|_| format!("--threshold 非法: {v:?}"))?;
                if n > 255 {
                    return Err("--threshold 取值范围 0..=255".into());
                }
                threshold = Some(n as u8);
            }
            "--help" | "-h" => return Err(USAGE.to_string()),
            other if other.starts_with('-') => {
                return Err(format!("未知参数: {other}\n{USAGE}"));
            }
            other => positional.push(other.to_string()),
        }
        i += 1;
    }

    if positional.len() != 2 {
        return Err(format!("需要恰好两个输入图片\n{USAGE}"));
    }
    Ok(PxdiffArgs {
        a: std::path::PathBuf::from(&positional[0]),
        b: std::path::PathBuf::from(&positional[1]),
        out,
        threshold: threshold.unwrap_or(DEFAULT_THRESHOLD),
    })
}

/// 用法说明。
pub const USAGE: &str = "用法: pxdiff <a.png> <b.png> [--out diff.png] [--threshold N]
  --out, -o        热力图输出路径（缺省 diff.png）
  --threshold, -t  每通道容差 ±N（缺省 2）
退出码: 0=完全一致, 1=存在差异, 2=尺寸差异/错误";

/// 完整执行：加载图片 → 比较 → 打印报告 → 写热力图。返回退出码。
/// IO 通过 `out`/`err` 注入以便测试。
pub fn run_with_io(
    args: &PxdiffArgs,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> i32 {
    let load = |p: &std::path::Path| -> Result<RgbaImage, String> {
        image::open(p)
            .map_err(|e| format!("读取失败 {}: {e}", p.display()))
            .map(|img| img.to_rgba8())
    };
    let a = match load(&args.a) {
        Ok(v) => v,
        Err(e) => {
            let _ = writeln!(err, "错误: {e}");
            return 2;
        }
    };
    let b = match load(&args.b) {
        Ok(v) => v,
        Err(e) => {
            let _ = writeln!(err, "错误: {e}");
            return 2;
        }
    };

    let stats = match compare(&a, &b, args.threshold) {
        Ok(s) => s,
        Err(e) => {
            let _ = writeln!(err, "{e}");
            return 2;
        }
    };

    let heatmap = render_heatmap(&a, &b, args.threshold).expect("尺寸已校验一致");
    let out_path = args
        .out
        .clone()
        .unwrap_or_else(|| std::path::PathBuf::from("diff.png"));
    if let Err(e) = heatmap.save(&out_path) {
        let _ = writeln!(err, "热力图写入失败 {}: {e}", out_path.display());
        return 2;
    }

    let _ = writeln!(out, "尺寸: {}x{}", stats.width, stats.height);
    let _ = writeln!(out, "每通道容差: ±{}", stats.threshold);
    let _ = writeln!(
        out,
        "差异像素: {} / {}（{:.4}%）",
        stats.diff_pixels,
        stats.total_pixels,
        stats.diff_ratio * 100.0
    );
    match stats.bbox {
        Some([x0, y0, x1, y1]) => {
            let _ = writeln!(
                out,
                "差异包围盒: ({x0}, {y0}) - ({x1}, {y1})  宽 {} 高 {}",
                x1 - x0 + 1,
                y1 - y0 + 1
            );
        }
        None => {
            let _ = writeln!(out, "差异包围盒: 无");
        }
    }
    let _ = writeln!(out, "最大通道差: {}", stats.max_channel_delta);
    let _ = writeln!(out, "热力图: {}", out_path.display());

    if stats.is_identical() {
        0
    } else {
        1
    }
}

/// 便捷入口：直接吃 CLI 字符串切片。
pub fn run_cli(args: &[String], out: &mut dyn std::io::Write, err: &mut dyn std::io::Write) -> i32 {
    match parse_args(args) {
        Ok(parsed) => run_with_io(&parsed, out, err),
        Err(e) => {
            let _ = writeln!(err, "{e}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: u32, h: u32, fill: [u8; 4]) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba(fill))
    }

    #[test]
    fn identical_images_have_zero_diff() {
        let a = img(4, 3, [10, 20, 30, 255]);
        let b = img(4, 3, [10, 20, 30, 255]);
        let s = compare(&a, &b, DEFAULT_THRESHOLD).unwrap();
        assert!(s.is_identical());
        assert_eq!(s.diff_pixels, 0);
        assert_eq!(s.diff_ratio, 0.0);
        assert_eq!(s.bbox, None);
        assert_eq!(s.total_pixels, 12);
    }

    #[test]
    fn tolerance_boundary_inclusive() {
        // 每通道恰好差 2（±2 容差内）→ 不算差异
        let a = img(2, 2, [100, 100, 100, 255]);
        let b = img(2, 2, [102, 98, 102, 253]);
        let s = compare(&a, &b, 2).unwrap();
        assert!(s.is_identical(), "±2 以内应视为相同");
        assert_eq!(s.max_channel_delta, 2);

        // 差 3（超出容差）→ 4 个像素全部算差异
        let c = img(2, 2, [103, 100, 100, 255]);
        let s = compare(&a, &c, 2).unwrap();
        assert_eq!(s.diff_pixels, 4);
        assert_eq!(s.max_channel_delta, 3);
    }

    #[test]
    fn counts_bbox_and_ratio() {
        let mut a = img(5, 5, [0, 0, 0, 255]);
        let mut b = a.clone();
        b.put_pixel(1, 1, Rgba([255, 255, 255, 255]));
        b.put_pixel(3, 2, Rgba([250, 0, 0, 255]));
        a.put_pixel(0, 0, Rgba([1, 1, 1, 255])); // 仅差 1：容差内
        let s = compare(&a, &b, 2).unwrap();
        assert_eq!(s.diff_pixels, 2);
        assert_eq!(s.bbox, Some([1, 1, 3, 2]));
        assert!((s.diff_ratio - 2.0 / 25.0).abs() < 1e-12);
        assert_eq!(s.max_channel_delta, 255);
    }

    #[test]
    fn size_mismatch_is_reported_without_compare() {
        let a = img(2, 2, [0, 0, 0, 255]);
        let b = img(3, 2, [0, 0, 0, 255]);
        assert_eq!(
            compare(&a, &b, 2).unwrap_err(),
            CompareError::SizeMismatch {
                a: (2, 2),
                b: (3, 2)
            }
        );
        assert!(render_heatmap(&a, &b, 2).is_err());
    }

    #[test]
    fn heatmap_marks_diff_pixels_red_and_base_gray_dimmed() {
        let mut a = img(3, 1, [200, 100, 50, 255]);
        let mut b = a.clone();
        b.put_pixel(1, 0, Rgba([220, 100, 50, 255])); // 差 20 → 差异
        a.put_pixel(2, 0, Rgba([201, 100, 50, 255])); // 与 b 差 1 → 容差内
        let hm = render_heatmap(&a, &b, 2).unwrap();
        assert_eq!(hm.dimensions(), (3, 1));
        // 差异像素标红
        assert_eq!(hm.get_pixel(1, 0).0, [255, 0, 0, 255]);
        // 相同像素：灰度压暗 (200+100+50)/3/2 = 58
        assert_eq!(hm.get_pixel(0, 0).0, [58, 58, 58, 255]);
        // 容差内像素不标红
        assert_ne!(hm.get_pixel(2, 0).0, [255, 0, 0, 255]);
    }

    #[test]
    fn compare_and_heatmap_bundle() {
        let a = img(2, 2, [0, 0, 0, 255]);
        let b = img(2, 2, [9, 0, 0, 255]);
        let (s, hm) = compare_and_heatmap(&a, &b, 2).unwrap();
        assert_eq!(s.diff_pixels, 4);
        assert_eq!(hm.get_pixel(0, 0).0, [255, 0, 0, 255]);
    }

    #[test]
    fn arg_parsing_defaults_and_overrides() {
        let args = vec!["a.png".to_string(), "b.png".to_string()];
        let p = parse_args(&args).unwrap();
        assert_eq!(p.threshold, DEFAULT_THRESHOLD);
        assert_eq!(p.out, None);

        let args = vec![
            "x/a.png".into(),
            "x/b.png".into(),
            "--out".into(),
            "d.png".into(),
            "--threshold".into(),
            "0".into(),
        ];
        let p = parse_args(&args).unwrap();
        assert_eq!(p.out, Some(std::path::PathBuf::from("d.png")));
        assert_eq!(p.threshold, 0);

        assert!(parse_args(&["only-one.png".to_string()]).is_err());
        assert!(parse_args(&[
            "a.png".into(),
            "b.png".into(),
            "--threshold".into(),
            "999".into()
        ])
        .is_err());
    }

    #[test]
    fn end_to_end_cli_writes_heatmap_and_report() {
        // 测试产物写到 crate 的 target/ 下（沙箱/CI 对系统临时目录可能无写权限）
        let dir = std::env::current_dir()
            .unwrap_or_else(|_| std::path::PathBuf::from("."))
            .join("target")
            .join("test-artifacts")
            .join(format!("too-pxdiff-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pa = dir.join("a.png");
        let pb = dir.join("b.png");
        let pout = dir.join("diff.png");

        img(4, 4, [10, 20, 30, 255]).save(&pa).unwrap();
        let mut b = img(4, 4, [10, 20, 30, 255]);
        b.put_pixel(2, 2, Rgba([255, 255, 255, 255]));
        b.save(&pb).unwrap();

        let args = vec![
            pa.display().to_string(),
            pb.display().to_string(),
            "--out".into(),
            pout.display().to_string(),
        ];
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let code = run_cli(&args, &mut stdout, &mut stderr);
        let report = String::from_utf8_lossy(&stdout).to_string();
        assert_eq!(code, 1, "stderr: {}", String::from_utf8_lossy(&stderr));
        assert!(report.contains("差异像素: 1 / 16"), "报告: {report}");
        assert!(
            report.contains("差异包围盒: (2, 2) - (2, 2)"),
            "报告: {report}"
        );
        assert!(pout.is_file(), "热力图必须生成");
        let hm = image::open(&pout).unwrap().to_rgba8();
        assert_eq!(hm.get_pixel(2, 2).0, [255, 0, 0, 255]);

        // 尺寸不同 → 退出码 2 且 stderr 提及尺寸差异
        let pc = dir.join("c.png");
        img(2, 2, [0, 0, 0, 255]).save(&pc).unwrap();
        let args = vec![
            pa.display().to_string(),
            pc.display().to_string(),
            "--out".into(),
            dir.join("diff-mismatch.png").display().to_string(),
        ];
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let code = run_cli(&args, &mut stdout, &mut stderr);
        assert_eq!(code, 2);
        assert!(String::from_utf8_lossy(&stderr).contains("尺寸差异"));

        // 完全一致 → 退出码 0
        let pout2 = dir.join("diff-identical.png");
        let args = vec![
            pa.display().to_string(),
            pa.display().to_string(),
            "--out".into(),
            pout2.display().to_string(),
        ];
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let code = run_cli(&args, &mut stdout, &mut stderr);
        assert_eq!(code, 0, "stderr: {}", String::from_utf8_lossy(&stderr));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
