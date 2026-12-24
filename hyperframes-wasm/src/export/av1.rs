//! AV1 via rav1e: single-threaded, no frame reordering, 8-bit 4:2:0 BT.709 limited range.

use hyperframes_bridge::api::BridgeError;
use rav1e::color::{ColorDescription, MatrixCoefficients, TransferCharacteristics};
use rav1e::color::{ChromaSampling, ColorPrimaries, PixelRange};
use rav1e::prelude::{FrameType, Plane, Rational};
use rav1e::{Config, Context, EncoderConfig, EncoderStatus};

use super::mux::Sample;

const OBU_SEQUENCE_HEADER: u8 = 1;
const OBU_TEMPORAL_DELIMITER: u8 = 2;
/// rav1e's 0..=255 scale; roughly visually lossless on graphics while staying compact.
const QUANTIZER: usize = 70;

/// `(seq_level_idx, picture size, width, height, luma samples per second)`, AV1 spec annex A.3.
const LEVELS: [(u8, u64, u32, u32, f64); 12] = [
    (0, 147_456, 2048, 1152, 4_423_680.0),
    (1, 278_784, 2816, 1584, 8_363_520.0),
    (4, 665_856, 4352, 2448, 19_975_680.0),
    (5, 1_065_024, 5504, 3096, 31_950_720.0),
    (8, 2_359_296, 6144, 3456, 70_778_880.0),
    (9, 2_359_296, 6144, 3456, 141_557_760.0),
    (12, 8_912_896, 8192, 4352, 267_386_880.0),
    (13, 8_912_896, 8192, 4352, 534_773_760.0),
    (14, 8_912_896, 8192, 4352, 1_069_547_520.0),
    (16, 35_651_584, 16384, 8704, 1_069_547_520.0),
    (17, 35_651_584, 16384, 8704, 2_139_095_040.0),
    (18, 35_651_584, 16384, 8704, 4_278_190_080.0),
];

fn level_for(width: u32, height: u32, fps: f64) -> Option<u8> {
    let area = u64::from(width) * u64::from(height);
    LEVELS
        .iter()
        .find(|l| area <= l.1 && width <= l.2 && height <= l.3 && area as f64 * fps <= l.4)
        .map(|l| l.0)
}

fn failed(what: impl std::fmt::Display) -> BridgeError {
    BridgeError::new("encode-failed", format!("AV1 encoder: {what}"))
}

pub struct Av1Encoder {
    ctx: Context<u8>,
    samples: Vec<Sample>,
    /// Complete sequence header OBU of the first temporal unit.
    sequence_header: Vec<u8>,
}

impl Av1Encoder {
    /// `width` and `height` must be even.
    pub fn new(width: u32, height: u32, rate_num: u32, rate_den: u32) -> Result<Self, BridgeError> {
        let fps = f64::from(rate_num) / f64::from(rate_den);
        let mut enc = EncoderConfig::with_speed_preset(10);
        enc.width = width as usize;
        enc.height = height as usize;
        enc.time_base = Rational::new(u64::from(rate_den), u64::from(rate_num));
        enc.chroma_sampling = ChromaSampling::Cs420;
        enc.pixel_range = PixelRange::Limited;
        enc.color_description = Some(ColorDescription {
            color_primaries: ColorPrimaries::BT709,
            transfer_characteristics: TransferCharacteristics::BT709,
            matrix_coefficients: MatrixCoefficients::BT709,
        });
        enc.level_idx = level_for(width, height, fps);
        enc.low_latency = true;
        enc.quantizer = QUANTIZER;
        enc.max_key_frame_interval = ((fps * 2.0).round() as u64).max(1);
        enc.min_key_frame_interval = enc.min_key_frame_interval.min(enc.max_key_frame_interval);
        // Lookahead only holds more frames in memory; the quantizer is constant.
        enc.speed_settings.rdo_lookahead_frames = 1;
        let ctx = Config::new()
            .with_encoder_config(enc)
            .with_threads(1)
            .new_context()
            .map_err(|e| BridgeError::new("invalid-export-spec", format!("AV1 encoder: {e}")))?;
        Ok(Self { ctx, samples: Vec::new(), sequence_header: Vec::new() })
    }

    /// Encodes one opaque RGBA8 frame whose rows are `row_pixels` wide; columns and rows beyond
    /// the coded size are cropped.
    pub fn push(&mut self, rgba: &[u8], row_pixels: usize) -> Result<(), BridgeError> {
        let mut frame = self.ctx.new_frame();
        fill_yuv420(&mut frame.planes, rgba, row_pixels);
        self.ctx.send_frame(frame).map_err(failed)?;
        self.drain()
    }

    /// Flushes and returns the `av1C` record with every sample in presentation order.
    pub fn finish(mut self) -> Result<(Vec<u8>, Vec<Sample>), BridgeError> {
        self.ctx.flush();
        self.drain()?;
        let config = av1c(&self.sequence_header).ok_or_else(|| failed("no usable sequence header"))?;
        Ok((config, self.samples))
    }

    fn drain(&mut self) -> Result<(), BridgeError> {
        loop {
            match self.ctx.receive_packet() {
                Ok(packet) => {
                    if packet.input_frameno != self.samples.len() as u64 {
                        return Err(failed("frames came out of order"));
                    }
                    let mut data = Vec::with_capacity(packet.data.len());
                    for (kind, obu) in obus(&packet.data) {
                        if kind == OBU_SEQUENCE_HEADER && self.sequence_header.is_empty() {
                            self.sequence_header = obu.to_vec();
                        }
                        if kind != OBU_TEMPORAL_DELIMITER {
                            data.extend_from_slice(obu);
                        }
                    }
                    self.samples.push(Sample { data, key: packet.frame_type == FrameType::KEY });
                }
                Err(EncoderStatus::Encoded) => {}
                Err(EncoderStatus::NeedMoreData | EncoderStatus::LimitReached) => return Ok(()),
                Err(e) => return Err(failed(e)),
            }
        }
    }
}

/// Splits a temporal unit into `(type, whole OBU)`; stops at malformed data.
fn obus(mut data: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    std::iter::from_fn(move || {
        let (header, payload) = obu_split(data)?;
        let (obu, rest) = data.split_at_checked(header + payload)?;
        data = rest;
        Some((obu[0] >> 3 & 15, obu))
    })
}

/// `(header length including the size field, payload length)`.
fn obu_split(data: &[u8]) -> Option<(usize, usize)> {
    let first = *data.first()?;
    let mut at = if first & 4 != 0 { 2 } else { 1 };
    if first & 2 == 0 {
        return Some((at, data.len().checked_sub(at)?));
    }
    let mut size = 0u64;
    for shift in (0..56).step_by(7) {
        let byte = *data.get(at)?;
        at += 1;
        size |= u64::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Some((at, usize::try_from(size).ok()?));
        }
    }
    None
}

/// `AV1CodecConfigurationRecord` for `sequence_header`: profile, level and tier are read from it;
/// depth and subsampling are this encoder's fixed 8-bit 4:2:0.
fn av1c(sequence_header: &[u8]) -> Option<Vec<u8>> {
    let (header, _) = obu_split(sequence_header)?;
    let bits = sequence_header.get(header..header + 5)?.iter().fold(0u64, |v, b| v << 8 | u64::from(*b));
    let field = |at: u32, len: u32| (bits >> (40 - at - len) & ((1 << len) - 1)) as u8;
    let profile = field(0, 3);
    // reduced_still_picture_header, timing_info, initial_display_delay and extra operating points
    // would move the level; this encoder's configuration produces none of them.
    if field(4, 1) != 0 || field(5, 1) != 0 || field(6, 1) != 0 || field(7, 5) != 0 {
        return None;
    }
    let level = field(24, 5);
    let tier = if level > 7 { field(29, 1) } else { 0 };
    let mut out = Vec::with_capacity(4 + sequence_header.len());
    out.extend_from_slice(&[0x81, profile << 5 | level, tier << 7 | 0b1100, 0]);
    out.extend_from_slice(sequence_header);
    Some(out)
}

/// BT.709 limited range, chroma averaged over each 2x2 block. 16.16 fixed point.
fn fill_yuv420(planes: &mut [Plane<u8>; 3], rgba: &[u8], row_pixels: usize) {
    let [luma, cb, cr] = planes;
    let (width, height) = (luma.cfg.width, luma.cfg.height);
    let stride = luma.cfg.stride;
    let rows = luma.data_origin_mut().chunks_mut(stride).zip(rgba.chunks_exact(row_pixels * 4));
    for (out, row) in rows.take(height) {
        for (y, px) in out[..width].iter_mut().zip(row.as_chunks::<4>().0) {
            let (r, g, b) = (i32::from(px[0]), i32::from(px[1]), i32::from(px[2]));
            *y = ((11_966 * r + 40_254 * g + 4_064 * b + (16 << 16) + 32_768) >> 16) as u8;
        }
    }

    let (cb_stride, cr_stride) = (cb.cfg.stride, cr.cfg.stride);
    let chroma = cb.data_origin_mut().chunks_mut(cb_stride).zip(cr.data_origin_mut().chunks_mut(cr_stride));
    for ((cb_row, cr_row), pair) in chroma.zip(rgba.chunks_exact(row_pixels * 8)).take(height / 2) {
        let (top, bottom) = pair.split_at(row_pixels * 4);
        let out = cb_row[..width / 2].iter_mut().zip(&mut cr_row[..width / 2]);
        for ((cb, cr), (a, b)) in out.zip(top.as_chunks::<8>().0.iter().zip(bottom.as_chunks::<8>().0)) {
            let sum = |c: usize| i32::from(a[c]) + i32::from(a[c + 4]) + i32::from(b[c]) + i32::from(b[c + 4]);
            let (r, g, b) = (sum(0), sum(1), sum(2));
            // Each row of coefficients sums to zero, so greys stay exactly neutral.
            *cb = ((-6_596 * r - 22_189 * g + 28_785 * b + (128 << 18) + (1 << 17)) >> 18) as u8;
            *cr = ((28_785 * r - 26_145 * g - 2_640 * b + (128 << 18) + (1 << 17)) >> 18) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(frames: u32) -> (Vec<u8>, Vec<Sample>) {
        let mut enc = Av1Encoder::new(66, 34, 5000, 1000).unwrap();
        for i in 0..frames {
            let mut rgba = vec![255; 67 * 35 * 4];
            for (p, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                px[0] = (p as u32 + i * 9) as u8;
            }
            enc.push(&rgba, 67).unwrap();
        }
        enc.finish().unwrap()
    }

    #[test]
    fn every_frame_yields_one_clean_sample() {
        let (config, samples) = encode(23);
        assert_eq!(samples.len(), 23);
        // 5 fps: a keyframe at least every 10 frames.
        assert!(samples.chunks(10).all(|gop| gop[0].key));
        assert!(!samples[1].key);
        for sample in &samples {
            let kinds: Vec<u8> = obus(&sample.data).map(|o| o.0).collect();
            assert!(!kinds.contains(&OBU_TEMPORAL_DELIMITER));
            assert_eq!(kinds.contains(&OBU_SEQUENCE_HEADER), sample.key);
            assert_eq!(obus(&sample.data).map(|o| o.1.len()).sum::<usize>(), sample.data.len());
        }
        let header = obus(&samples[0].data).find(|o| o.0 == OBU_SEQUENCE_HEADER).unwrap().1;
        assert_eq!(&config[4..], header);
        // Main profile, level 2.0, 8-bit 4:2:0.
        assert_eq!(config[..4], [0x81, 0, 0b1100, 0]);
        assert_eq!(encode(1).1.len(), 1);
    }

    #[test]
    fn colours_map_to_bt709_limited() {
        let mut enc = Av1Encoder::new(16, 16, 30, 1).unwrap();
        for (rgb, yuv) in [
            ([255, 255, 255], [235, 128, 128]),
            ([0, 0, 0], [16, 128, 128]),
            ([255, 0, 0], [63, 102, 240]),
            ([0, 0, 255], [32, 240, 118]),
        ] {
            let mut frame = enc.ctx.new_frame();
            fill_yuv420(&mut frame.planes, &[rgb[0], rgb[1], rgb[2], 255].repeat(256), 16);
            assert_eq!([0, 1, 2].map(|p: usize| frame.planes[p].p(3, 3)), yuv, "{rgb:?}");
        }
        assert!(Av1Encoder::new(8, 8, 30, 1).is_err());
        enc.ctx.flush();
    }
}
