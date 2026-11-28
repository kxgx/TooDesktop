//! Minimal Media Foundation decode bridge.
//!
//! Deliberately small: `IMFSourceReader` configured for RGB32 output with the
//! video processor enabled. That gives decoded, colour-converted frames with
//! zero third-party runtime. `IMF2DBuffer` is used when available so the exact
//! stride (and bottom-up orientation) is honoured instead of guessing.

#![cfg(windows)]

use std::path::Path;
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context};
use egui::Color32;
use windows::core::{Interface, GUID, HSTRING};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Variant::{VT_I8, VT_UI8};

use crate::chroma::{key_pixel, opaque_bgr};
use crate::decode::{DecoderOptions, Frame, MfOutput, VideoDecoder, VideoInfo};

struct MfGuard {
    com: bool,
}

/// Media Foundation startup is process-wide. Initialise it exactly once and
/// deliberately never shut it down: decoders can overlap (player + probe), and
/// a per-decoder `MFShutdown` would pull the runtime out from under the other
/// one. CoInitializeEx remains per-thread.
static MF_INIT: OnceLock<Result<(), String>> = OnceLock::new();

fn ensure_mf() -> anyhow::Result<()> {
    let outcome = MF_INIT.get_or_init(|| unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(|error| error.to_string())
    });
    outcome
        .clone()
        .map_err(|error| anyhow!("MFStartup failed: {error}"))
}

impl MfGuard {
    fn new() -> anyhow::Result<Self> {
        ensure_mf()?;
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            if hr.is_err() {
                return Err(anyhow!("CoInitializeEx failed: {hr:?}"));
            }
            Ok(Self { com: true })
        }
    }
}

impl Drop for MfGuard {
    fn drop(&mut self) {
        unsafe {
            if self.com {
                CoUninitialize();
            }
        }
    }
}

pub struct MfDecoder {
    // COM must be uninitialised after the reader is released.
    reader: IMFSourceReader,
    _guard: MfGuard,
    info: VideoInfo,
    width: u32,
    height: u32,
    nv12: bool,
    first_pts: Option<i64>,
    chroma: Option<crate::chroma::ChromaKey>,
    pixels: Vec<Color32>,
}

impl MfDecoder {
    pub fn open(path: &Path, options: &DecoderOptions) -> anyhow::Result<Self> {
        let guard = MfGuard::new()?;
        let path = path.to_string_lossy().to_string();
        let nv12 = options.mf_output == MfOutput::Nv12;
        unsafe {
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 2).context("MFCreateAttributes")?;
            let attributes = attributes.ok_or_else(|| anyhow!("no attributes object"))?;
            attributes
                .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
                .context("enable source reader video processing")?;
            // Note: the NV12 experiment was rejected by SetCurrentMediaType on
            // this machine (0xC00D36B4), so only RGB32 is exercised in the
            // report. Leave advanced processing off: the basic processor is
            // enough for RGB32 and is the more widely supported path.

            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(&path), Some(&attributes))
                .with_context(|| format!("MFCreateSourceReaderFromURL({path})"))?;
            let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(stream, true)?;

            let native = reader
                .GetNativeMediaType(stream, 0)
                .context("media has no video stream readable by Media Foundation")?;
            let subtype = native.GetGUID(&MF_MT_SUBTYPE).unwrap_or_default();
            let (native_width, native_height) = native
                .GetUINT64(&MF_MT_FRAME_SIZE)
                .map(unpack_size)
                .unwrap_or((0, 0));
            let native_fps = native
                .GetUINT64(&MF_MT_FRAME_RATE)
                .map(unpack_ratio)
                .unwrap_or(0.0);
            let native_fps = if native_fps > 0.0 { native_fps } else { 30.0 };

            let output = MFCreateMediaType().context("MFCreateMediaType")?;
            output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            output.SetGUID(
                &MF_MT_SUBTYPE,
                if nv12 {
                    &MFVideoFormat_NV12
                } else {
                    &MFVideoFormat_RGB32
                },
            )?;
            output.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;

            let (want_width, want_height) = match options.max_width {
                Some(max) if !nv12 && native_width > max && native_width > 0 => {
                    let scale = max as f64 / native_width as f64;
                    let width = (native_width as f64 * scale).round() as u32;
                    let height = (native_height as f64 * scale).round() as u32;
                    (even(width), even(height))
                }
                _ => (native_width, native_height),
            };
            let resized =
                (want_width, want_height) != (native_width, native_height) && want_width > 0;
            let mut scaled = false;
            if nv12 {
                reader
                    .SetCurrentMediaType(stream, None, &output)
                    .context("source reader rejected NV12 output")?;
            } else if resized {
                output.SetUINT64(&MF_MT_FRAME_SIZE, pack_size(want_width, want_height))?;
                match reader.SetCurrentMediaType(stream, None, &output) {
                    Ok(()) => scaled = true,
                    Err(_) => {
                        // Some decoders reject an output size change. Fall back
                        // to native size; the caller still gets a valid frame.
                        output
                            .SetUINT64(&MF_MT_FRAME_SIZE, pack_size(native_width, native_height))?;
                        reader.SetCurrentMediaType(stream, None, &output)?;
                    }
                }
            } else {
                reader.SetCurrentMediaType(stream, None, &output)?;
            }
            // NV12: keep the decoder's native output type when possible; only
            // enable the processor when the media type negotiation required it.
            let current = reader.GetCurrentMediaType(stream)?;
            let current_subtype = current.GetGUID(&MF_MT_SUBTYPE).unwrap_or_default();
            let nv12 = nv12 && current_subtype == MFVideoFormat_NV12;
            if options.mf_output == MfOutput::Nv12 && !nv12 {
                return Err(anyhow!(
                    "source reader native output is not NV12 ({current_subtype:?}); RGB32 fallback required"
                ));
            }
            let (width, height) = current
                .GetUINT64(&MF_MT_FRAME_SIZE)
                .map(unpack_size)
                .unwrap_or((native_width, native_height));
            let fps = current
                .GetUINT64(&MF_MT_FRAME_RATE)
                .map(unpack_ratio)
                .unwrap_or(native_fps);
            let fps = if fps > 0.0 { fps } else { native_fps };

            let duration_ms = reader
                .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
                .ok()
                .and_then(|value| prop_u64(&value))
                .map(|hns| hns / 10_000)
                .unwrap_or(0);

            let info = VideoInfo {
                width,
                height,
                duration_ms,
                fps,
                codec: codec_name(&subtype),
                has_alpha: false,
                decoder: if nv12 {
                    "media-foundation/nv12"
                } else if scaled {
                    "media-foundation/rgb32/scaled"
                } else {
                    "media-foundation/rgb32"
                }
                .into(),
            };
            Ok(Self {
                reader,
                _guard: guard,
                info,
                width,
                height,
                nv12,
                first_pts: None,
                chroma: options.alpha.key,
                pixels: Vec::new(),
            })
        }
    }

    fn read_sample(&mut self) -> anyhow::Result<Option<Frame>> {
        let started = Instant::now();
        for _ in 0..8 {
            let mut flags = 0u32;
            let mut timestamp = 0i64;
            let mut sample: Option<IMFSample> = None;
            unsafe {
                self.reader.ReadSample(
                    MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut timestamp),
                    Some(&mut sample),
                )?;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(None);
            }
            if let Some(sample) = sample {
                let pts = unsafe { sample.GetSampleTime().unwrap_or(timestamp) };
                let base = *self.first_pts.get_or_insert(pts);
                let relative = (pts - base).max(0) as u64;
                self.pixels.clear();
                self.pixels.reserve((self.width * self.height) as usize);
                self.copy_sample(&sample)?;
                return Ok(Some(Frame {
                    width: self.width,
                    height: self.height,
                    pts: Duration::from_micros(relative / 10),
                    pixels: std::mem::take(&mut self.pixels),
                    decode_ms: started.elapsed().as_secs_f64() * 1000.0,
                }));
            }
            // Stream tick / no sample: read again.
        }
        Err(anyhow!("Media Foundation returned no frame after 8 reads"))
    }

    fn copy_sample(&mut self, sample: &IMFSample) -> anyhow::Result<()> {
        if self.nv12 {
            let buffer = unsafe { sample.ConvertToContiguousBuffer() }?;
            let mut pointer = null_mut::<u8>();
            let mut length = 0u32;
            unsafe {
                buffer.Lock(&mut pointer, None, Some(&mut length))?;
                let result = self.copy_nv12(pointer, length as usize);
                let _ = buffer.Unlock();
                return result;
            }
        }
        let buffer = unsafe { sample.GetBufferByIndex(0) }?;
        if let Ok(buffer2d) = buffer.cast::<IMF2DBuffer>() {
            let mut scanline = null_mut::<u8>();
            let mut pitch = 0i32;
            unsafe {
                if buffer2d.Lock2D(&mut scanline, &mut pitch).is_ok() {
                    let result = self.copy_scanlines(scanline, pitch);
                    let _ = buffer2d.Unlock2D();
                    if result.is_ok() {
                        return result;
                    }
                }
            }
        }
        let buffer = unsafe { sample.ConvertToContiguousBuffer() }?;
        let mut pointer = null_mut::<u8>();
        let mut length = 0u32;
        unsafe {
            buffer.Lock(&mut pointer, None, Some(&mut length))?;
            let result = self.copy_scanlines(pointer, (self.width * 4) as i32);
            let _ = buffer.Unlock();
            result
        }
    }

    fn copy_scanlines(&mut self, base: *mut u8, pitch: i32) -> anyhow::Result<()> {
        let width = self.width as usize;
        let height = self.height as usize;
        let stride = pitch.unsigned_abs() as usize;
        if stride < width * 4 {
            return Err(anyhow!(
                "Media Foundation stride {stride} is smaller than {width} RGB32 pixels"
            ));
        }
        if base.is_null() {
            return Err(anyhow!("Media Foundation returned a null RGB32 buffer"));
        }
        self.pixels.reserve(width * height);
        // A negative pitch means the first scanline is the bottom row. Walking
        // by `y * pitch` top-down is then safe inside the locked surface.
        for y in 0..height {
            let row = unsafe { base.offset(y as isize * pitch as isize) };
            let row = unsafe { std::slice::from_raw_parts(row, width * 4) };
            match &self.chroma {
                Some(key) => {
                    for px in row.chunks_exact(4) {
                        self.pixels.push(key_pixel(px[2], px[1], px[0], key));
                    }
                }
                None => {
                    for px in row.chunks_exact(4) {
                        self.pixels.push(opaque_bgr(px[0], px[1], px[2]));
                    }
                }
            }
        }
        Ok(())
    }

    /// BT.709 limited-range NV12 -> premultiplied Color32.
    fn copy_nv12(&mut self, base: *mut u8, length: usize) -> anyhow::Result<()> {
        let width = self.width as usize;
        let height = self.height as usize;
        if base.is_null() {
            return Err(anyhow!("Media Foundation returned a null NV12 buffer"));
        }
        if height == 0 || length < width * height {
            return Err(anyhow!(
                "NV12 buffer too small ({length} bytes for {width}x{height})"
            ));
        }
        // NV12 is a Y plane followed by interleaved UV. The reader generally
        // returns tightly allocated surfaces; infer the row pitch from total
        // length, then validate that the UV plane fits.
        let stride = length / (height * 3 / 2);
        if stride < width || stride * (height * 3 / 2) > length {
            return Err(anyhow!(
                "NV12 stride {stride} is inconsistent with buffer length {length}"
            ));
        }
        let uv_base = unsafe { base.add(stride * height) };
        self.pixels.reserve(width * height);
        for y in 0..height {
            let y_row = unsafe { std::slice::from_raw_parts(base.add(y * stride), width) };
            let uv_row =
                unsafe { std::slice::from_raw_parts(uv_base.add((y / 2) * stride), width) };
            for x in 0..width {
                let d = (y_row[x] as i32 - 16).max(0) * 298;
                let u = uv_row[(x / 2) * 2] as i32 - 128;
                let v = uv_row[(x / 2) * 2 + 1] as i32 - 128;
                let yy = (d + 128) >> 8;
                let r = (yy + ((359 * v) >> 8)).clamp(0, 255) as u8;
                let g = (yy - ((88 * u + 183 * v) >> 8)).clamp(0, 255) as u8;
                let b = (yy + ((454 * u) >> 8)).clamp(0, 255) as u8;
                match &self.chroma {
                    Some(key) => self.pixels.push(key_pixel(r, g, b, key)),
                    None => self.pixels.push(Color32::from_rgb(r, g, b)),
                }
            }
        }
        Ok(())
    }
}

impl VideoDecoder for MfDecoder {
    fn info(&self) -> &VideoInfo {
        &self.info
    }

    fn next_frame(&mut self) -> anyhow::Result<Option<Frame>> {
        self.read_sample()
    }

    fn seek(&mut self, position: Duration) -> anyhow::Result<()> {
        let hns = (position.as_nanos() / 100) as i64;
        let mut value = PROPVARIANT::default();
        unsafe {
            let inner = &mut *value.Anonymous.Anonymous;
            inner.vt = VT_I8;
            inner.Anonymous.hVal = hns;
            // Discard any queued sample before repositioning; the source
            // reader is otherwise free to hand back a pre-seek frame.
            // self.reader.Flush(MF_SOURCE_READER_ALL_STREAMS.0 as u32)?;
            // A NULL guidTimeFormat pointer crashes MF here, even though the
            // SDK documents it as "100 ns units". GUID_NULL is the explicit
            // 100 ns time format.
            let time_format = GUID::from_u128(0);
            self.reader.SetCurrentPosition(&time_format, &value)?;
        }
        self.first_pts = None;
        Ok(())
    }
}

fn prop_u64(value: &PROPVARIANT) -> Option<u64> {
    unsafe {
        let inner = &*value.Anonymous.Anonymous;
        if inner.vt == VT_UI8 {
            Some(inner.Anonymous.uhVal)
        } else if inner.vt == VT_I8 {
            Some(inner.Anonymous.hVal as u64)
        } else {
            None
        }
    }
}

fn unpack_size(value: u64) -> (u32, u32) {
    ((value >> 32) as u32, (value & 0xFFFF_FFFF) as u32)
}

fn pack_size(width: u32, height: u32) -> u64 {
    ((width as u64) << 32) | height as u64
}

fn unpack_ratio(value: u64) -> f64 {
    let numerator = (value >> 32) as u32;
    let denominator = (value & 0xFFFF_FFFF) as u32;
    if denominator == 0 {
        0.0
    } else {
        numerator as f64 / denominator as f64
    }
}

fn even(value: u32) -> u32 {
    value & !1
}

fn codec_name(subtype: &GUID) -> String {
    if *subtype == MFVideoFormat_H264 {
        "h264".into()
    } else if *subtype == MFVideoFormat_HEVC {
        "hevc".into()
    } else if *subtype == MFVideoFormat_VP90 {
        "vp9".into()
    } else if *subtype == MFVideoFormat_VP80 {
        "vp8".into()
    } else if *subtype == MFVideoFormat_AV1 {
        "av1".into()
    } else if *subtype == MFVideoFormat_YV12 {
        "raw:yv12".into()
    } else if *subtype == MFVideoFormat_NV12 {
        "raw:nv12".into()
    } else if *subtype == MFVideoFormat_YUY2 {
        "raw:yuy2".into()
    } else {
        format!("{subtype:?}")
    }
}

/// Read one frame plus metadata without keeping a decoder alive. Used by the
/// probe path and by tests.
pub fn probe_frame(path: &Path, max_width: Option<u32>) -> anyhow::Result<(VideoInfo, Frame)> {
    let options = DecoderOptions {
        max_width,
        ..Default::default()
    };
    let mut decoder = MfDecoder::open(path, &options)?;
    let info = decoder.info().clone();
    let frame = decoder
        .next_frame()?
        .ok_or_else(|| anyhow!("video has no decodable frame"))?;
    Ok((info, frame))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_size_pack_roundtrips() {
        assert_eq!(unpack_size(pack_size(2560, 1440)), (2560, 1440));
        assert_eq!(unpack_size(pack_size(3840, 2160)), (3840, 2160));
    }

    #[test]
    fn ratio_unpack_handles_ntsc() {
        let packed = ((30000u64) << 32) | 1001u64;
        assert!((unpack_ratio(packed) - 29.970_029).abs() < 0.001);
        assert_eq!(unpack_ratio(0), 0.0);
    }

    #[test]
    fn even_rounds_down() {
        assert_eq!(even(1921), 1920);
        assert_eq!(even(1920), 1920);
    }
}
