//! Real Media Foundation smoke test against a checked-in 320x180 H.264 clip.
//! Deliberately no ffmpeg dependency: `cargo test` must pass on a clean machine.

#![cfg(windows)]

use std::path::PathBuf;
use std::time::Duration;

use media_spike::decode::mf::MfDecoder;
use media_spike::decode::{DecoderOptions, VideoDecoder};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/tiny-320x180.mp4")
}

fn average(pixels: &[egui::Color32], rows: &[usize], width: usize) -> (f32, f32, f32) {
    let mut r = 0.0;
    let mut g = 0.0;
    let mut b = 0.0;
    let mut count = 0.0;
    for &y in rows {
        for x in 0..width {
            let pixel = pixels[y * width + x];
            r += pixel.r() as f32;
            g += pixel.g() as f32;
            b += pixel.b() as f32;
            count += 1.0;
        }
    }
    (r / count, g / count, b / count)
}

#[test]
fn mf_decodes_metadata_and_first_frame_with_correct_orientation() {
    let mut decoder =
        MfDecoder::open(&fixture(), &DecoderOptions::default()).expect("open tiny mp4");
    let info = decoder.info().clone();
    assert_eq!((info.width, info.height), (320, 180));
    assert_eq!(info.codec, "h264");
    assert!(
        (info.duration_ms as i64 - 1000).abs() <= 50,
        "duration {}",
        info.duration_ms
    );
    assert!((info.fps - 10.0).abs() < 0.1, "fps {}", info.fps);

    let frame = decoder.next_frame().expect("decode").expect("a frame");
    assert_eq!((frame.width, frame.height), (320, 180));
    assert_eq!(frame.pixels.len(), 320 * 180);

    // The fixture paints a red bar at the top and a blue bar at the bottom.
    let (top_r, top_g, top_b) = average(&frame.pixels, &[0, 5, 10], 320);
    let (bottom_r, bottom_g, bottom_b) = average(&frame.pixels, &[169, 175, 179], 320);
    assert!(
        top_r > 150.0 && top_g < 80.0 && top_b < 80.0,
        "top rgb = {top_r},{top_g},{top_b}"
    );
    assert!(
        bottom_b > 150.0 && bottom_r < 80.0,
        "bottom rgb = {bottom_r},{bottom_g},{bottom_b}"
    );
}

#[test]
fn mf_seek_and_next_frame_stay_inside_bounds() {
    let mut decoder =
        MfDecoder::open(&fixture(), &DecoderOptions::default()).expect("open tiny mp4");
    decoder.seek(Duration::from_millis(500)).expect("seek");
    let frame = decoder
        .next_frame()
        .expect("decode after seek")
        .expect("a frame after seek");
    assert_eq!(frame.pixels.len(), 320 * 180);
    // Source timestamp is normalised after a seek; it must be small but not
    // negative or absurdly large.
    assert!(frame.pts <= Duration::from_millis(0), "pts {:?}", frame.pts);
}
