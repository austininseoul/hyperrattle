//! Streaming media export: one frame in memory at a time, so 1080p fits wasm32's 4 GiB.

pub mod av1;
pub mod h264;
pub mod lottie;
pub mod mux;

use gif::{DisposalMethod, Encoder as GifEncoder, Frame as GifFrame, Repeat};
use hyperframes_bridge::api::BridgeError;
use rattlefx_engine::export::{ExrWriteOptions, encode_jpeg, encode_png, write_exr_image};
use rattlefx_engine::model::ImageF32;

use av1::Av1Encoder;
use h264::H264Encoder;
use mux::{CodecConfig, Sample, TrackInfo};

const MAX_SIDE: u32 = 16_384;
const H264_QP: u8 = 22;
const JPEG_QUALITY: u8 = 92;
/// Browsers slow GIF frames shorter than 20 ms down to 100 ms.
const MAX_GIF_FPS: f64 = 50.0;

/// Output size and time range. Stills use only the size and `time`; the rest use `[start, end)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExportSpec {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub start: f64,
    pub end: f64,
    pub time: f64,
}

#[derive(Clone, Copy)]
enum Still {
    Png,
    Jpeg,
    Exr,
}

enum Sink {
    H264 { encoder: Box<H264Encoder>, track: TrackInfo, samples: Vec<Sample> },
    Av1 { encoder: Box<Av1Encoder>, track: TrackInfo, webm: bool },
    Gif(Box<GifEncoder<Vec<u8>>>),
    Still { kind: Still, bytes: Vec<u8> },
}

/// Pulls frames from a renderer one at a time and encodes them into a complete file.
pub struct Exporter {
    sink: Sink,
    spec: ExportSpec,
    /// Exact frame rate as a fraction.
    rate: (u32, u32),
    total: u32,
    done: u32,
}

impl Exporter {
    pub fn begin(format: &str, spec: ExportSpec) -> Result<Self, BridgeError> {
        let format = format.trim().to_ascii_lowercase();
        let still = match format.as_str() {
            "png" => Some(Still::Png),
            "jpeg" | "jpg" => Some(Still::Jpeg),
            "exr" => Some(Still::Exr),
            "mp4" | "h264" | "av1" | "mp4-av1" | "webm" | "gif" => None,
            _ => {
                return Err(BridgeError::new(
                    "unsupported-format",
                    format!("Cannot export \"{format}\". Use mp4, av1, webm, gif, png, jpeg or exr."),
                ));
            }
        };
        let (width, height) = (spec.width, spec.height);
        if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
            return Err(invalid(format!("Size {width}x{height} is outside 1..={MAX_SIDE}")));
        }
        if let Some(kind) = still {
            if !spec.time.is_finite() {
                return Err(invalid("Frame time must be a finite number"));
            }
            let sink = Sink::Still { kind, bytes: Vec::new() };
            return Ok(Self { sink, spec, rate: (1, 1), total: 1, done: 0 });
        }

        if !(1.0..=120.0).contains(&spec.fps) {
            return Err(invalid(format!("Frame rate {} is outside 1..=120", spec.fps)));
        }
        if !spec.start.is_finite() || !spec.end.is_finite() || spec.end <= spec.start {
            return Err(invalid(format!("Time range {}..{} is empty or not finite", spec.start, spec.end)));
        }
        let rate = frame_rate(if format == "gif" { spec.fps.min(MAX_GIF_FPS) } else { spec.fps });
        let frames = ((spec.end - spec.start) * f64::from(rate.0) / f64::from(rate.1)).round().max(1.0);
        // Container durations are 32-bit counts of 1/rate.0 seconds.
        if frames * f64::from(rate.1) > f64::from(u32::MAX) {
            return Err(invalid("Time range is too long to export"));
        }

        let sink = if format == "gif" {
            let mut encoder =
                GifEncoder::new(Vec::new(), width as u16, height as u16, &[]).map_err(encode_failed)?;
            encoder.set_repeat(Repeat::Infinite).map_err(encode_failed)?;
            Sink::Gif(Box::new(encoder))
        } else {
            // 4:2:0 chroma needs even sizes; the odd last column or row is cropped.
            let (width, height) = (width & !1, height & !1);
            if width == 0 || height == 0 {
                return Err(invalid("Video needs at least 2x2 pixels"));
            }
            let track =
                TrackInfo { width: width as u16, height: height as u16, rate_num: rate.0, rate_den: rate.1 };
            if matches!(format.as_str(), "mp4" | "h264") {
                let encoder =
                    Box::new(H264Encoder::new(width, height, f64::from(rate.0) / f64::from(rate.1), H264_QP));
                Sink::H264 { encoder, track, samples: Vec::new() }
            } else {
                let encoder = Box::new(Av1Encoder::new(width, height, rate.0, rate.1)?);
                Sink::Av1 { encoder, track, webm: format == "webm" }
            }
        };
        Ok(Self { sink, spec, rate, total: frames as u32, done: 0 })
    }

    /// Frames this export will render.
    pub fn total(&self) -> u32 {
        self.total
    }

    /// Frames rendered and encoded so far.
    pub fn done(&self) -> u32 {
        self.done
    }

    /// Renders the next frame through `render(seconds)`, encodes it and drops it.
    pub fn step(
        &mut self,
        render: &mut dyn FnMut(f64) -> Result<ImageF32, BridgeError>,
    ) -> Result<(), BridgeError> {
        if self.done >= self.total {
            return Err(BridgeError::new("export-complete", "Every frame has already been exported"));
        }
        let time = match self.sink {
            Sink::Still { .. } => self.spec.time,
            _ => self.spec.start + f64::from(self.done) * f64::from(self.rate.1) / f64::from(self.rate.0),
        };
        let mut image = render(time)?;
        let (width, height) = (self.spec.width, self.spec.height);
        if (image.width, image.height) != (width, height) || image.data.len() != image.pixel_count() * 4 {
            return Err(BridgeError::new(
                "frame-size",
                format!("Renderer returned {}x{}, expected {width}x{height}", image.width, image.height),
            ));
        }

        match &mut self.sink {
            Sink::Still { kind, bytes } => {
                *bytes = match kind {
                    Still::Png => encode_png(&image),
                    Still::Jpeg => {
                        // JPEG has no alpha: show what a viewer shows over black.
                        for px in image.data.as_chunks_mut::<4>().0 {
                            let a = px[3].clamp(0.0, 1.0);
                            px[..3].iter_mut().for_each(|c| *c = c.clamp(0.0, 1.0) * a);
                        }
                        encode_jpeg(&image, JPEG_QUALITY)
                    }
                    Still::Exr => write_exr_image(&image, &ExrWriteOptions::default()),
                }
                .map_err(encode_failed)?;
            }
            Sink::Gif(encoder) => {
                let mut rgba = image.to_rgba8();
                drop(image);
                for px in rgba.as_chunks_mut::<4>().0 {
                    // GIF transparency is one bit.
                    if px[3] < 128 {
                        px.fill(0);
                    } else {
                        px[3] = 255;
                    }
                }
                let mut frame = GifFrame::from_rgba_speed(width as u16, height as u16, &mut rgba, 10);
                // Delays are whole centiseconds; differences of rounded times keep the average exact.
                let centis = |n: u32| (f64::from(n) * 100.0 * f64::from(self.rate.1) / f64::from(self.rate.0)).round();
                frame.delay = (centis(self.done + 1) - centis(self.done)) as u16;
                // Otherwise earlier frames show through transparent pixels.
                frame.dispose = DisposalMethod::Background;
                encoder.write_frame(&frame).map_err(encode_failed)?;
            }
            Sink::H264 { encoder, track, samples } => {
                let mut rgba = opaque_rgba(image);
                crop(&mut rgba, width as usize, track.width as usize, track.height as usize);
                let data = encoder.encode(&rgba);
                if data.is_empty() {
                    return Err(encode_failed("the H.264 encoder produced no data"));
                }
                samples.push(Sample { data, key: true });
            }
            Sink::Av1 { encoder, .. } => encoder.push(&opaque_rgba(image), width as usize)?,
        }
        self.done += 1;
        Ok(())
    }

    /// Returns the finished file. Every frame must have been stepped.
    pub fn finish(self) -> Result<Vec<u8>, BridgeError> {
        if self.done != self.total {
            return Err(BridgeError::new(
                "export-incomplete",
                format!("Only {} of {} frames were exported", self.done, self.total),
            ));
        }
        match self.sink {
            Sink::Still { bytes, .. } => Ok(bytes),
            Sink::Gif(encoder) => encoder.into_inner().map_err(encode_failed),
            Sink::H264 { encoder, track, samples } => {
                let config = mux::avcc(encoder.sps(), encoder.pps())
                    .ok_or_else(|| encode_failed("the H.264 encoder produced no parameter sets"))?;
                Ok(mux::mp4(track, &CodecConfig::Avc(config), samples))
            }
            Sink::Av1 { encoder, track, webm } => {
                let (config, samples) = encoder.finish()?;
                if samples.len() != self.total as usize {
                    return Err(encode_failed(format!(
                        "the AV1 encoder returned {} of {} frames",
                        samples.len(),
                        self.total
                    )));
                }
                Ok(if webm {
                    mux::webm(track, &config, samples)
                } else {
                    mux::mp4(track, &CodecConfig::Av1(config), samples)
                })
            }
        }
    }
}

fn invalid(message: impl Into<String>) -> BridgeError {
    BridgeError::new("invalid-export-spec", message)
}

fn encode_failed(error: impl std::fmt::Display) -> BridgeError {
    BridgeError::new("encode-failed", error.to_string())
}

/// `(numerator, denominator)`: exact for whole and NTSC (n/1.001) rates, else to 1/1000 fps.
fn frame_rate(fps: f64) -> (u32, u32) {
    let whole = fps.round();
    if (fps - whole).abs() > 1e-6 {
        let nominal = fps.ceil();
        if (fps - nominal * 1000.0 / 1001.0).abs() < 0.002 {
            return (nominal as u32 * 1000, 1001);
        }
    }
    ((fps * 1000.0).round() as u32, 1000)
}

/// The 8-bit values `encode_png` writes, composited over black because video has no alpha.
fn opaque_rgba(image: ImageF32) -> Vec<u8> {
    let mut rgba = image.to_rgba8();
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a != 255 {
            px[..3].iter_mut().for_each(|c| *c = ((u32::from(*c) * a + 127) / 255) as u8);
            px[3] = 255;
        }
    }
    rgba
}

/// Drops columns and rows beyond `width`x`height` in place.
fn crop(rgba: &mut Vec<u8>, row_pixels: usize, width: usize, height: usize) {
    if row_pixels != width {
        for y in 1..height {
            let from = y * row_pixels * 4;
            rgba.copy_within(from..from + width * 4, y * width * 4);
        }
    }
    rgba.truncate(width * height * 4);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rattlefx_engine::export::{decode_gif, decode_image_bytes};

    fn spec(width: u32, height: u32, fps: f64, end: f64) -> ExportSpec {
        ExportSpec { width, height, fps, start: 0.0, end, time: 0.5 }
    }

    fn run(format: &str, spec: ExportSpec) -> (Vec<u8>, Vec<f64>) {
        let mut exporter = Exporter::begin(format, spec).unwrap();
        let mut times = Vec::new();
        while exporter.done() < exporter.total() {
            exporter
                .step(&mut |t| {
                    times.push(t);
                    Ok(ImageF32::filled(spec.width, spec.height, [t as f32 % 1.0, 0.2, 0.8, 1.0]))
                })
                .unwrap();
        }
        (exporter.finish().unwrap(), times)
    }

    fn code(format: &str, spec: ExportSpec) -> String {
        Exporter::begin(format, spec).err().map(|e| e.code).unwrap_or_default()
    }

    #[test]
    fn rejects_bad_requests() {
        let good = spec(64, 64, 30.0, 1.0);
        for format in ["vp9", "hevc", "prores", "", "mov"] {
            assert_eq!(code(format, good), "unsupported-format", "{format}");
        }
        for bad in [
            ExportSpec { fps: f64::NAN, ..good },
            ExportSpec { fps: 0.5, ..good },
            ExportSpec { fps: 121.0, ..good },
            ExportSpec { end: 0.0, ..good },
            ExportSpec { end: f64::INFINITY, ..good },
            ExportSpec { end: 1e12, ..good },
            ExportSpec { width: 0, ..good },
            ExportSpec { height: 1, ..good },
            ExportSpec { width: u32::MAX, ..good },
        ] {
            assert_eq!(code("av1", bad), "invalid-export-spec", "{bad:?}");
        }
        assert_eq!(code("png", ExportSpec { time: f64::NAN, ..good }), "invalid-export-spec");
        assert_eq!(code("png", ExportSpec { end: 0.0, ..good }), "");
    }

    #[test]
    fn frame_rates_are_exact() {
        assert_eq!(frame_rate(29.97), (30_000, 1001));
        assert_eq!(frame_rate(24_000.0 / 1001.0), (24_000, 1001));
        assert_eq!(frame_rate(30.0), (30_000, 1000));
        assert_eq!(frame_rate(12.5), (12_500, 1000));
        let total = |fps, end| Exporter::begin("gif", spec(8, 8, fps, end)).unwrap().total();
        assert_eq!(total(10.0, 0.7), 7);
        assert_eq!(total(30.0, 0.001), 1);
        assert_eq!(total(100.0, 1.0), 50);
    }

    #[test]
    fn failed_render_can_be_retried() {
        let mut exporter = Exporter::begin("gif", spec(8, 8, 1.0, 1.0)).unwrap();
        assert!(exporter.step(&mut |_| Err(BridgeError::new("x", "y"))).is_err());
        let wrong = exporter.step(&mut |_| Ok(ImageF32::new(4, 4))).unwrap_err();
        assert_eq!((wrong.code.as_str(), exporter.done()), ("frame-size", 0));
        exporter.step(&mut |_| Ok(ImageF32::new(8, 8))).unwrap();
        assert!(exporter.step(&mut |_| Ok(ImageF32::new(8, 8))).is_err());
        assert!(exporter.finish().is_ok());
        assert_eq!(Exporter::begin("gif", spec(8, 8, 1.0, 1.0)).unwrap().finish().unwrap_err().code, "export-incomplete");
    }

    #[test]
    fn gif_keeps_order_timing_and_transparency() {
        let mut exporter = Exporter::begin("gif", spec(9, 7, 30.0, 1.0)).unwrap();
        while exporter.done() < exporter.total() {
            exporter
                .step(&mut |t| {
                    let mut image = ImageF32::filled(9, 7, [t as f32, 0.0, 0.0, 1.0]);
                    // One hole per frame, moving: the previous frame must not show through it.
                    image.set_pixel((t * 30.0).round() as u32 % 9, 0, [1.0, 1.0, 1.0, 0.2]);
                    Ok(image)
                })
                .unwrap();
        }
        let bytes = exporter.finish().unwrap();
        assert!(bytes.windows(11).any(|w| w == b"NETSCAPE2.0"));
        let (frames, delays) = decode_gif(&bytes).unwrap();
        assert_eq!((frames.len(), delays.iter().sum::<u32>()), (30, 1000));
        for (i, frame) in (0..).zip(&frames) {
            assert!((frame.get_pixel(4, 4)[0] - i as f32 / 30.0).abs() < 0.01);
            assert_eq!(frame.get_pixel(i % 9, 0)[3], 0.0);
        }
    }

    #[test]
    fn stills_render_once_at_the_requested_time() {
        for format in ["png", "jpeg", "exr"] {
            let (bytes, times) = run(format, spec(17, 9, 30.0, 4.0));
            assert_eq!(times, [0.5]);
            let image = decode_image_bytes(&bytes).unwrap();
            assert_eq!((image.width, image.height), (17, 9));
            assert!((image.get_pixel(8, 4)[0] - 0.5).abs() < 0.02, "{format}");
        }
    }

    #[test]
    fn av1_files_hold_every_frame() {
        let odd = ExportSpec { start: 2.0, end: 3.0, ..spec(65, 35, 12.5, 0.0) };
        let (file, times) = run("av1", odd);
        assert_eq!(times.len(), 13);
        assert!((times[3] - 2.24).abs() < 1e-9);
        let stsz = mux::tests::find(&file, &["moov", "trak", "mdia", "minf", "stbl", "stsz"]);
        assert_eq!(stsz[8..12], 13u32.to_be_bytes());
        let entry = mux::tests::find(&file, &["moov", "trak", "mdia", "minf", "stbl", "stsd", "av01"]);
        assert_eq!(entry[24..28], [0, 64, 0, 34]);
        let (webm, _) = run("webm", odd);
        assert!(webm.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]));
    }

    #[test]
    fn video_composites_over_black_and_crops() {
        let mut image = ImageF32::filled(3, 2, [1.0, 0.5, 2.0, 0.5]);
        image.set_pixel(2, 0, [0.0; 4]);
        let mut rgba = opaque_rgba(image);
        assert_eq!(rgba[..4], [128, 64, 128, 255]);
        assert_eq!(rgba[8..12], [0, 0, 0, 255]);
        crop(&mut rgba, 3, 2, 2);
        assert_eq!(rgba, [128, 64, 128, 255].repeat(4));
    }
}
