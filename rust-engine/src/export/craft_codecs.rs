//! Production-grade pure-Rust video/audio codecs and MP4/WebM container I/O
//! powered by `storytold/craft-libs` (`MIT OR Apache-2.0`, zero FFmpeg, zero C/C++ shared libs).

#![forbid(unsafe_code)]

use crate::model::{AudioClip, DecodedVideo, ImageF32};
#[cfg(feature = "craft-codecs")]
use crate::model::Yuv420Frame;

/// Compression speed/quality trade-off preset for H.264 encoding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EncodePreset {
    Speed,
    #[default]
    Balanced,
    Quality,
}

impl EncodePreset {
    pub fn from_str_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "speed" | "fast" | "ultrafast" => Some(Self::Speed),
            "balanced" | "medium" | "default" => Some(Self::Balanced),
            "quality" | "slow" | "high" => Some(Self::Quality),
            _ => None,
        }
    }
}

/// Rate-control and codec configuration for video exports.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoEncodeConfig {
    /// Constant Rate Factor for H.264 (`0.0..=51.0`, lower is higher quality; default `23.0`).
    pub crf: Option<f32>,
    /// Optional target VBR bitrate in kbps (overrides `crf` when set).
    pub bitrate_kbps: Option<u32>,
    /// Encoder speed/quality preset (default `Balanced`).
    pub preset: EncodePreset,
    /// When true, emit all-IDR intra frames via the lightweight parallel CAVLC encoder.
    pub intra_only: bool,
    /// Maximum GOP length in frames (`None` = ~2 seconds).
    pub keyint: Option<u32>,
    /// Consecutive B-frames (`0..=3`, default `2`).
    pub bframes: u8,
}

impl Default for VideoEncodeConfig {
    fn default() -> Self {
        Self {
            crf: Some(23.0),
            bitrate_kbps: None,
            preset: EncodePreset::Balanced,
            intra_only: false,
            keyint: None,
            bframes: 0,
        }
    }
}

/// Planar 8-bit BT.709 limited-range YUV 4:2:0 frame buffer.
#[derive(Clone, Debug)]
pub struct Yuv420Planes {
    pub width: u32,
    pub height: u32,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

/// Updates only the dirty rectangle `[x0, y0, x1, y1)` of `yuv` from `rgba` (`w x h x 4`),
/// using branchless division-free BT.709 limited-range RGB->YCbCr matrix multiply-add.
pub fn patch_yuv420_rect(yuv: &mut Yuv420Planes, rgba: &[f32], w: usize, h: usize, roi: [usize; 4]) {
    let cw = w.div_ceil(2);
    let ch = h.div_ceil(2);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 || yuv.y.len() < w * h || yuv.u.len() < cw * ch {
        return;
    }
    let rx0 = (roi[0] & !1).min(w);
    let ry0 = (roi[1] & !1).min(h);
    let rx1 = ((roi[2] + 1) & !1).min(w);
    let ry1 = ((roi[3] + 1) & !1).min(h);
    if rx0 >= rx1 || ry0 >= ry1 {
        return;
    }

    // Exact BT.709 limited-range constants:
    // Y  = 16 + 219 * (0.2126 R + 0.7152 G + 0.0722 B)
    // Cb = 128 + (224 / 1.8556) * (-0.2126 R - 0.7152 G + 0.9278 B)
    // Cr = 128 + (224 / 1.5748) * ( 0.7874 R - 0.7152 G - 0.0722 B)
    const YR: f32 = 46.5594;
    const YG: f32 = 156.6288;
    const YB: f32 = 15.8118;
    const UR4: f32 = -6.416_038;
    const UG4: f32 = -21.583_962;
    const UB4: f32 = 28.0;
    const VR4: f32 = 28.0;
    const VG4: f32 = -25.432_563;
    const VB4: f32 = -2.567_437;

    let cy0 = ry0 >> 1;
    let cy1 = ry1.div_ceil(2).min(ch);
    let cx0 = rx0 >> 1;
    let cx1 = rx1.div_ceil(2).min(cw);
    let full_cx1 = (rx1 >> 1).min(w >> 1);
    let has_odd_x = cx1 > full_cx1;
    let row_stride = w * 4;

    for cy in cy0..cy1 {
        let y0 = cy * 2;
        let y1 = y0 + 1;
        let row0 = &rgba[y0 * row_stride..(y0 + 1) * row_stride];
        let u_row = &mut yuv.u[cy * cw..(cy + 1) * cw];
        let v_row = &mut yuv.v[cy * cw..(cy + 1) * cw];

        if y1 < h {
            let row1 = &rgba[y1 * row_stride..(y1 + 1) * row_stride];
            let (y_top, y_bot) = yuv.y[y0 * w..(y1 + 1) * w].split_at_mut(w);
            for cx in cx0..full_cx1 {
                let x0 = cx * 2;
                let p0 = x0 * 4;
                let r00 = row0[p0].clamp(0.0, 1.0);
                let g00 = row0[p0 + 1].clamp(0.0, 1.0);
                let b00 = row0[p0 + 2].clamp(0.0, 1.0);
                let r01 = row0[p0 + 4].clamp(0.0, 1.0);
                let g01 = row0[p0 + 5].clamp(0.0, 1.0);
                let b01 = row0[p0 + 6].clamp(0.0, 1.0);
                let r10 = row1[p0].clamp(0.0, 1.0);
                let g10 = row1[p0 + 1].clamp(0.0, 1.0);
                let b10 = row1[p0 + 2].clamp(0.0, 1.0);
                let r11 = row1[p0 + 4].clamp(0.0, 1.0);
                let g11 = row1[p0 + 5].clamp(0.0, 1.0);
                let b11 = row1[p0 + 6].clamp(0.0, 1.0);

                y_top[x0] = (16.5 + YR * r00 + YG * g00 + YB * b00) as u8;
                y_top[x0 + 1] = (16.5 + YR * r01 + YG * g01 + YB * b01) as u8;
                y_bot[x0] = (16.5 + YR * r10 + YG * g10 + YB * b10) as u8;
                y_bot[x0 + 1] = (16.5 + YR * r11 + YG * g11 + YB * b11) as u8;

                let rs = r00 + r01 + r10 + r11;
                let gs = g00 + g01 + g10 + g11;
                let bs = b00 + b01 + b10 + b11;
                u_row[cx] = (128.5 + UR4 * rs + UG4 * gs + UB4 * bs).clamp(16.0, 240.0) as u8;
                v_row[cx] = (128.5 + VR4 * rs + VG4 * gs + VB4 * bs).clamp(16.0, 240.0) as u8;
            }
            if has_odd_x {
                let cx = full_cx1;
                let x0 = cx * 2;
                let p0 = x0 * 4;
                let r00 = row0[p0].clamp(0.0, 1.0);
                let g00 = row0[p0 + 1].clamp(0.0, 1.0);
                let b00 = row0[p0 + 2].clamp(0.0, 1.0);
                let r10 = row1[p0].clamp(0.0, 1.0);
                let g10 = row1[p0 + 1].clamp(0.0, 1.0);
                let b10 = row1[p0 + 2].clamp(0.0, 1.0);
                y_top[x0] = (16.5 + YR * r00 + YG * g00 + YB * b00) as u8;
                y_bot[x0] = (16.5 + YR * r10 + YG * g10 + YB * b10) as u8;
                let rs = (r00 + r10) * 2.0;
                let gs = (g00 + g10) * 2.0;
                let bs = (b00 + b10) * 2.0;
                u_row[cx] = (128.5 + UR4 * rs + UG4 * gs + UB4 * bs).clamp(16.0, 240.0) as u8;
                v_row[cx] = (128.5 + VR4 * rs + VG4 * gs + VB4 * bs).clamp(16.0, 240.0) as u8;
            }
        } else {
            let y_top = &mut yuv.y[y0 * w..(y0 + 1) * w];
            for cx in cx0..cx1 {
                let x0 = cx * 2;
                let x1 = (x0 + 1).min(w - 1);
                let p0 = x0 * 4;
                let r0 = row0[p0].clamp(0.0, 1.0);
                let g0 = row0[p0 + 1].clamp(0.0, 1.0);
                let b0 = row0[p0 + 2].clamp(0.0, 1.0);
                y_top[x0] = (16.5 + YR * r0 + YG * g0 + YB * b0) as u8;
                let (rs, gs, bs) = if x1 != x0 {
                    let p1 = x1 * 4;
                    let r1 = row0[p1].clamp(0.0, 1.0);
                    let g1 = row0[p1 + 1].clamp(0.0, 1.0);
                    let b1 = row0[p1 + 2].clamp(0.0, 1.0);
                    y_top[x1] = (16.5 + YR * r1 + YG * g1 + YB * b1) as u8;
                    ((r0 + r1) * 2.0, (g0 + g1) * 2.0, (b0 + b1) * 2.0)
                } else {
                    (r0 * 4.0, g0 * 4.0, b0 * 4.0)
                };
                u_row[cx] = (128.5 + UR4 * rs + UG4 * gs + UB4 * bs).clamp(16.0, 240.0) as u8;
                v_row[cx] = (128.5 + VR4 * rs + VG4 * gs + VB4 * bs).clamp(16.0, 240.0) as u8;
            }
        }
    }
}

/// Converts linear/sRGB `[0.0..1.0]` RGBA `f32` pixels directly into BT.709 limited-range 4:2:0 planes.
pub fn f32_rgba_to_yuv420(rgba: &[f32], w: usize, h: usize) -> Yuv420Planes {
    let cw = w.div_ceil(2);
    let ch = h.div_ceil(2);
    let mut planes = Yuv420Planes {
        width: w as u32,
        height: h as u32,
        y: vec![16u8; w * h],
        u: vec![128u8; cw * ch],
        v: vec![128u8; cw * ch],
    };
    if rgba.len() < w * h * 4 || w == 0 || h == 0 {
        return planes;
    }
    patch_yuv420_rect(&mut planes, rgba, w, h, [0, 0, w, h]);
    planes
}

/// Converts RGBA `f32` pixels into BT.709 limited-range 8-bit `u16` 4:2:0 planes (for HEVC/AV1).
pub fn f32_rgba_to_yuv420_u16(rgba: &[f32], w: usize, h: usize) -> (Vec<u16>, Vec<u16>, Vec<u16>) {
    let p = f32_rgba_to_yuv420(rgba, w, h);
    (
        p.y.into_iter().map(u16::from).collect(),
        p.u.into_iter().map(u16::from).collect(),
        p.v.into_iter().map(u16::from).collect(),
    )
}

#[cfg(feature = "craft-codecs")]
mod inner {
    use super::*;
    use std::io::Cursor;

    use craft_media::isobmff::{
        Av1Config, AvcConfig, Brand, CodecConfig, ColorInfo, Edit, FourCc, HevcConfig, Mp4Writer, SampleEntry,
        TrackConfig, TrackKind, WriteSample, WriterOptions,
    };

    struct EncPacket {
        data: Vec<u8>,
        key: bool,
        cto: i32,
    }

    fn fps_rational(fps: f64) -> (u32, u32) {
        let f = if fps.is_finite() && fps > 0.01 { fps } else { 30.0 };
        if (f - 23.976).abs() < 0.01 {
            (24000, 1001)
        } else if (f - 29.97).abs() < 0.01 {
            (30000, 1001)
        } else if (f - 59.94).abs() < 0.01 {
            (60000, 1001)
        } else {
            let num = (f * 1000.0).round().max(1.0) as u32;
            if num.is_multiple_of(1000) {
                (num / 1000, 1)
            } else {
                (num, 1000)
            }
        }
    }

    fn tag_bt709_limited(entry: &mut SampleEntry) {
        if let Some(v) = entry.video.as_mut() {
            v.color = Some(ColorInfo::Nclx { primaries: 1, transfer: 1, matrix: 1, full_range: false });
        }
    }

    fn normalize_stereo_audio(audio: &AudioClip) -> (u32, Vec<f32>, Vec<f32>) {
        let sr = match audio.sample_rate {
            8000 | 11025 | 12000 | 16000 | 22050 | 24000 | 32000 | 44100 | 48000 => audio.sample_rate,
            _ => 48_000,
        };
        let ch = audio.channels.max(1) as usize;
        let frames = audio.samples.len() / ch;
        let mut left = Vec::with_capacity(frames);
        let mut right = Vec::with_capacity(frames);
        if ch == 1 {
            for &s in &audio.samples {
                let c = s.clamp(-1.0, 1.0);
                left.push(c);
                right.push(c);
            }
        } else {
            for i in 0..frames {
                left.push(audio.samples[i * ch].clamp(-1.0, 1.0));
                right.push(audio.samples[i * ch + 1].clamp(-1.0, 1.0));
            }
        }
        (sr, left, right)
    }

    fn mux_mp4_with_optional_aac(
        mut entry: SampleEntry,
        fps_num: u32,
        fps_den: u32,
        total_frames: u64,
        media_start: Option<i64>,
        packets: &[EncPacket],
        audio: Option<&AudioClip>,
    ) -> Result<Vec<u8>, String> {
        tag_bt709_limited(&mut entry);
        let has_audio = audio.is_some_and(|a| !a.samples.is_empty() && a.channels > 0 && a.sample_rate > 0);
        let mut opts = WriterOptions::new(Brand::Mp4);
        let movie_ts = if has_audio { 48_000u32 } else { fps_num.max(1000) };
        opts.movie_timescale = movie_ts;

        let cursor = Cursor::new(Vec::<u8>::new());
        let mut mux = Mp4Writer::new(cursor, opts).map_err(|e| format!("MP4 mux init failed: {e}"))?;

        let mut vcfg = TrackConfig::new(entry, fps_num);
        if let Some(start) = media_start {
            let frames_ts = i128::from(total_frames) * i128::from(fps_den);
            let seg = (frames_ts * i128::from(movie_ts) + i128::from(fps_num) / 2) / i128::from(fps_num);
            vcfg.edits = vec![Edit { segment_duration: seg.max(1) as u64, media_time: start, media_rate: 0x10000 }];
        }
        let vt = mux.add_track(vcfg).map_err(|e| format!("MP4 add video track failed: {e}"))?;

        let aac_state = if let Some(clip) = audio.filter(|_| has_audio) {
            let (sr, left, right) = normalize_stereo_audio(clip);
            let n_samples = left.len() as u64;
            if n_samples > 0 {
                let enc_cfg = craft_audio::aac::EncoderConfig::cbr(sr, 2, 256_000);
                let mut enc = craft_audio::aac::Encoder::new(enc_cfg)
                    .map_err(|e| format!("AAC encoder init failed: {e}"))?;
                let asc = enc.audio_specific_config();
                let priming = enc.priming_samples() as i64;
                let aentry = SampleEntry::aac(asc, 2, sr);
                let mut acfg = TrackConfig::new(aentry, sr);
                let seg = ((u128::from(n_samples) * u128::from(movie_ts)) + u128::from(sr) / 2) / u128::from(sr);
                acfg.edits = vec![Edit { segment_duration: seg.max(1) as u64, media_time: priming, media_rate: 0x10000 }];
                let at = mux.add_track(acfg).map_err(|e| format!("MP4 add audio track failed: {e}"))?;
                let mut aus = enc.encode(&[&left, &right]);
                aus.extend(enc.flush());
                Some((at, aus))
            } else {
                None
            }
        } else {
            None
        };

        for p in packets {
            mux.write_sample(
                vt,
                WriteSample {
                    data: &p.data,
                    duration: fps_den,
                    composition_offset: p.cto,
                    is_sync: p.key,
                },
            )
            .map_err(|e| format!("MP4 write video sample failed: {e}"))?;
        }

        if let Some((at, aus)) = aac_state {
            for au in &aus {
                mux.write_sample(
                    at,
                    WriteSample {
                        data: au,
                        duration: 1024,
                        composition_offset: 0,
                        is_sync: true,
                    },
                )
                .map_err(|e| format!("MP4 write audio sample failed: {e}"))?;
            }
        }

        let cursor = mux.finish_faststart().map_err(|e| format!("MP4 finalize failed: {e}"))?;
        Ok(cursor.into_inner())
    }

    /// Streaming High-profile H.264 encoder with P/B-frames, CABAC, CRF/VBR rate control, and AAC muxing.
    pub struct CraftH264Stream {
        enc: craft_video::h264::Encoder,
        w: u32,
        h: u32,
        fps_num: u32,
        fps_den: u32,
        frames: u64,
        packets: Vec<EncPacket>,
    }

    impl CraftH264Stream {
        pub fn new(w: u32, h: u32, fps: f64, cfg: &VideoEncodeConfig) -> Result<Self, String> {
            let w_even = (w & !1).max(2);
            let h_even = (h & !1).max(2);
            let (fps_num, fps_den) = fps_rational(fps);
            let mut hcfg = craft_video::h264::EncoderConfig::new(w_even, h_even, fps_num, fps_den);
            hcfg.profile = craft_video::h264::Profile::High;
            hcfg.format = craft_video::h264::PacketFormat::LengthPrefixed;
            hcfg.aud = false;
            hcfg.threads = 0;
            hcfg.bframes = cfg.bframes.min(3);
            hcfg.keyint = cfg.keyint.unwrap_or_else(|| ((fps_num as f64 / fps_den as f64) * 2.0).round().max(1.0) as u32);
            hcfg.preset = match cfg.preset {
                EncodePreset::Speed => craft_video::h264::Preset::Speed,
                EncodePreset::Balanced => craft_video::h264::Preset::Balanced,
                EncodePreset::Quality => craft_video::h264::Preset::Quality,
            };
            hcfg.rate = if let Some(kbps) = cfg.bitrate_kbps {
                let k = kbps.max(100);
                craft_video::h264::RateControl::Vbr { target_kbps: k, max_kbps: k.saturating_mul(3) / 2 }
            } else {
                let crf = cfg.crf.unwrap_or(23.0).clamp(0.0, 51.0);
                craft_video::h264::RateControl::Crf(crf)
            };
            hcfg.color = craft_video::h264::ColorConfig::default();
            hcfg.writer = "HyperRattle".to_string();

            let enc = craft_video::h264::Encoder::new(hcfg).map_err(|e| format!("H.264 encoder init failed: {e}"))?;
            Ok(Self { enc, w: w_even, h: h_even, fps_num, fps_den, frames: 0, packets: Vec::new() })
        }

        pub fn encode_yuv420(&mut self, planes: &Yuv420Planes, frame_idx: u64) -> Result<(), String> {
            let w = self.w as usize;
            let cw = w.div_ceil(2);
            let yuv = craft_video::h264::YuvFrame {
                y: &planes.y,
                u: &planes.u,
                v: &planes.v,
                y_stride: planes.width as usize,
                uv_stride: (planes.width as usize).div_ceil(2).max(cw),
            };
            let pts = (frame_idx as i64).saturating_mul(i64::from(self.fps_den));
            let ps = self.enc.try_encode(&yuv, pts).map_err(|e| format!("H.264 encode frame {frame_idx} failed: {e}"))?;
            for p in ps {
                self.packets.push(EncPacket {
                    data: p.data,
                    key: p.keyframe,
                    cto: (p.pts - p.dts) as i32,
                });
            }
            self.frames += 1;
            Ok(())
        }

        pub fn finish(mut self, audio: Option<&AudioClip>) -> Result<Vec<u8>, String> {
            for p in self.enc.flush() {
                self.packets.push(EncPacket {
                    data: p.data,
                    key: p.keyframe,
                    cto: (p.pts - p.dts) as i32,
                });
            }
            let avcc = AvcConfig::parse(&self.enc.avcc()).unwrap_or_else(|_| {
                let (sps, pps) = self.enc.sps_pps();
                AvcConfig::new(vec![sps], vec![pps], 4)
            });
            let entry = SampleEntry::avc(avcc, self.w as u16, self.h as u16);
            let media_start = (self.enc.delay() > 0).then_some(i64::from(self.fps_den));
            mux_mp4_with_optional_aac(
                entry,
                self.fps_num,
                self.fps_den,
                self.frames,
                media_start,
                &self.packets,
                audio,
            )
        }
    }

    /// Encoded packets and codec config for one independent H.264 GOP.
    pub struct EncodedGop {
        pub avcc: Vec<u8>,
        pub sps: Vec<u8>,
        pub pps: Vec<u8>,
        pub packets: Vec<(Vec<u8>, bool, i32)>,
        pub frames: u64,
        pub delay: u32,
    }

    /// Encodes one independent GOP of YUV 4:2:0 frames into H.264 High-profile access units.
    pub fn encode_h264_gop(
        w: u32,
        h: u32,
        fps: f64,
        cfg: &VideoEncodeConfig,
        threads: usize,
        yuv_frames: &[Yuv420Planes],
    ) -> Result<EncodedGop, String> {
        let w_even = (w & !1).max(2);
        let h_even = (h & !1).max(2);
        let (fps_num, fps_den) = fps_rational(fps);
        let mut hcfg = craft_video::h264::EncoderConfig::new(w_even, h_even, fps_num, fps_den);
        hcfg.profile = craft_video::h264::Profile::High;
        hcfg.format = craft_video::h264::PacketFormat::LengthPrefixed;
        hcfg.aud = false;
        hcfg.threads = threads.max(1);
        hcfg.bframes = 0;
        hcfg.keyint = cfg.keyint.unwrap_or(yuv_frames.len().max(1) as u32);
        hcfg.preset = match cfg.preset {
            EncodePreset::Speed => craft_video::h264::Preset::Speed,
            EncodePreset::Balanced => craft_video::h264::Preset::Balanced,
            EncodePreset::Quality => craft_video::h264::Preset::Quality,
        };
        hcfg.rate = if let Some(kbps) = cfg.bitrate_kbps {
            let k = kbps.max(100);
            craft_video::h264::RateControl::Vbr { target_kbps: k, max_kbps: k.saturating_mul(3) / 2 }
        } else {
            let crf = cfg.crf.unwrap_or(23.0).clamp(0.0, 51.0);
            craft_video::h264::RateControl::Crf(crf)
        };
        hcfg.color = craft_video::h264::ColorConfig::default();
        hcfg.writer = "HyperRattle".to_string();

        let mut enc = craft_video::h264::Encoder::new(hcfg).map_err(|e| format!("H.264 GOP encoder init failed: {e}"))?;
        let cw = (w_even as usize).div_ceil(2);
        let mut packets = Vec::with_capacity(yuv_frames.len());
        for (i, planes) in yuv_frames.iter().enumerate() {
            let yuv = craft_video::h264::YuvFrame {
                y: &planes.y,
                u: &planes.u,
                v: &planes.v,
                y_stride: planes.width as usize,
                uv_stride: (planes.width as usize).div_ceil(2).max(cw),
            };
            let pts = (i as i64).saturating_mul(i64::from(fps_den));
            for p in enc.try_encode(&yuv, pts).map_err(|e| format!("H.264 GOP encode failed: {e}"))? {
                packets.push((p.data, p.keyframe, (p.pts - p.dts) as i32));
            }
        }
        for p in enc.flush() {
            packets.push((p.data, p.keyframe, (p.pts - p.dts) as i32));
        }
        let avcc = enc.avcc();
        let (sps, pps) = enc.sps_pps();
        let delay = enc.delay() as u32;
        Ok(EncodedGop { avcc, sps, pps, packets, frames: yuv_frames.len() as u64, delay })
    }

    /// Muxes ordered encoded H.264 GOPs + optional AAC audio into a faststart MP4.
    pub fn mux_h264_gops(
        w: u32,
        h: u32,
        fps: f64,
        gops: &[EncodedGop],
        audio: Option<&AudioClip>,
    ) -> Result<Vec<u8>, String> {
        let first = gops.first().ok_or_else(|| "No GOPs to mux".to_string())?;
        let w_even = (w & !1).max(2);
        let h_even = (h & !1).max(2);
        let (fps_num, fps_den) = fps_rational(fps);
        let avcc = AvcConfig::parse(&first.avcc)
            .unwrap_or_else(|_| AvcConfig::new(vec![first.sps.clone()], vec![first.pps.clone()], 4));
        let entry = SampleEntry::avc(avcc, w_even as u16, h_even as u16);
        let mut all_packets = Vec::with_capacity(gops.iter().map(|g| g.packets.len()).sum());
        let mut total_frames = 0u64;
        for g in gops {
            total_frames += g.frames;
            for (data, key, cto) in &g.packets {
                all_packets.push(EncPacket { data: data.clone(), key: *key, cto: *cto });
            }
        }
        let media_start = (first.delay > 0).then_some(i64::from(fps_den));
        mux_mp4_with_optional_aac(entry, fps_num, fps_den, total_frames, media_start, &all_packets, audio)
    }

    /// Encodes a single `ImageF32` frame to Apple ProRes 422 HQ / 4444 packet bytes (zero per-row heap allocs).
    pub fn encode_prores_frame_craft(
        img: &ImageF32,
        w: u32,
        h: u32,
        with_alpha: bool,
    ) -> Result<Vec<u8>, String> {
        let profile = if with_alpha {
            craft_video::prores::Profile::P4444
        } else {
            craft_video::prores::Profile::Hq
        };
        let chroma = if with_alpha {
            craft_video::prores::ChromaFormat::Yuv444
        } else {
            craft_video::prores::ChromaFormat::Yuv422
        };
        let mut cfg = craft_video::prores::EncoderConfig::new(profile, w, h);
        cfg.encode_alpha = with_alpha;
        cfg.color = craft_video::prores::ColorInfo { primaries: 1, transfer: 1, matrix: 1 };
        let mut enc = craft_video::prores::Encoder::with_config(cfg);
        let mut fr = craft_video::prores::Frame::new(w, h, chroma, 10, with_alpha)
            .map_err(|e| format!("ProRes frame alloc failed: {e}"))?;
        let wu = w as usize;
        let hu = h as usize;
        let sw = img.width as usize;
        let sh = img.height as usize;
        if sw == 0 || sh == 0 || img.data.len() < sw.saturating_mul(sh).saturating_mul(4) {
            return Err("ProRes frame has empty or truncated image data".to_string());
        }
        let cw = if with_alpha { wu } else { wu.div_ceil(2) };
        const INV_CB: f32 = 896.0 / 1.8556;
        const INV_CR: f32 = 896.0 / 1.5748;
        for row in 0..hu {
            let srow = row.min(sh - 1);
            let src = &img.data[srow * sw * 4..(srow + 1) * sw * 4];
            let yr = &mut fr.y[row * wu..(row + 1) * wu];
            let cbr = &mut fr.cb[row * cw..(row + 1) * cw];
            let crr = &mut fr.cr[row * cw..(row + 1) * cw];
            if with_alpha {
                for x in 0..wu {
                    let o = x.min(sw - 1) * 4;
                    let r = src[o].clamp(0.0, 1.0);
                    let g = src[o + 1].clamp(0.0, 1.0);
                    let b = src[o + 2].clamp(0.0, 1.0);
                    let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                    yr[x] = (64.5 + 876.0 * l).clamp(4.0, 1019.0) as u16;
                    cbr[x] = (512.5 + (b - l) * INV_CB).clamp(4.0, 1019.0) as u16;
                    crr[x] = (512.5 + (r - l) * INV_CR).clamp(4.0, 1019.0) as u16;
                }
            } else {
                for cx in 0..cw {
                    let x0 = cx * 2;
                    let x1 = (x0 + 1).min(wu - 1);
                    let o0 = x0.min(sw - 1) * 4;
                    let r0 = src[o0].clamp(0.0, 1.0);
                    let g0 = src[o0 + 1].clamp(0.0, 1.0);
                    let b0 = src[o0 + 2].clamp(0.0, 1.0);
                    let l0 = 0.2126 * r0 + 0.7152 * g0 + 0.0722 * b0;
                    yr[x0] = (64.5 + 876.0 * l0).clamp(4.0, 1019.0) as u16;
                    if x1 != x0 {
                        let o1 = x1.min(sw - 1) * 4;
                        let r1 = src[o1].clamp(0.0, 1.0);
                        let g1 = src[o1 + 1].clamp(0.0, 1.0);
                        let b1 = src[o1 + 2].clamp(0.0, 1.0);
                        let l1 = 0.2126 * r1 + 0.7152 * g1 + 0.0722 * b1;
                        yr[x1] = (64.5 + 876.0 * l1).clamp(4.0, 1019.0) as u16;
                        let u_avg = ((b0 - l0) + (b1 - l1)) * (0.5 * INV_CB);
                        let v_avg = ((r0 - l0) + (r1 - l1)) * (0.5 * INV_CR);
                        cbr[cx] = (512.5 + u_avg).clamp(4.0, 1019.0) as u16;
                        crr[cx] = (512.5 + v_avg).clamp(4.0, 1019.0) as u16;
                    } else {
                        cbr[cx] = (512.5 + (b0 - l0) * INV_CB).clamp(4.0, 1019.0) as u16;
                        crr[cx] = (512.5 + (r0 - l0) * INV_CR).clamp(4.0, 1019.0) as u16;
                    }
                }
            }
            if let Some(ref mut alpha) = fr.alpha {
                let ar = &mut alpha[row * wu..(row + 1) * wu];
                for x in 0..wu {
                    ar[x] = (src[x * 4 + 3].clamp(0.0, 1.0) * 1023.0 + 0.5).clamp(0.0, 1023.0) as u16;
                }
            }
        }
        enc.encode(&fr).map_err(|e| format!("ProRes encode failed: {e}"))
    }

    /// Muxes encoded ProRes frame packets (+ optional PCM audio) into a faststart QuickTime MOV.
    pub fn mux_prores_packets_craft(
        w: u32,
        h: u32,
        fps: f64,
        with_alpha: bool,
        encoded: &[Vec<u8>],
        audio: Option<&AudioClip>,
    ) -> Result<Vec<u8>, String> {
        let (fps_num, fps_den) = fps_rational(fps);
        let profile = if with_alpha {
            craft_video::prores::Profile::P4444
        } else {
            craft_video::prores::Profile::Hq
        };
        let mut opts = WriterOptions::new(Brand::Mov);
        opts.movie_timescale = fps_num.max(1000);
        let mut mux = Mp4Writer::new(Cursor::new(Vec::<u8>::new()), opts)
            .map_err(|e| format!("MOV mux init failed: {e}"))?;
        let mut entry = SampleEntry::prores(FourCc(profile.fourcc()), w as u16, h as u16);
        if let Some(v) = entry.video.as_mut() {
            v.color = Some(ColorInfo::Nclc { primaries: 1, transfer: 1, matrix: 1 });
        }
        let vt = mux.add_track(TrackConfig::new(entry, fps_num))
            .map_err(|e| format!("MOV add video track failed: {e}"))?;

        let pcm_track = if let Some(clip) = audio.filter(|a| !a.samples.is_empty() && a.channels > 0 && a.sample_rate > 0) {
            let sr = clip.sample_rate;
            let ch = u32::from(clip.channels.max(1));
            let pcm = craft_media::isobmff::PcmConfig {
                bits: 16,
                float: false,
                big_endian: false,
                signed: true,
                channels: ch,
                sample_rate: f64::from(sr),
            };
            let at = mux.add_track(TrackConfig::new(SampleEntry::pcm(pcm), sr))
                .map_err(|e| format!("MOV add PCM track failed: {e}"))?;
            let mut raw = Vec::with_capacity(clip.samples.len() * 2);
            for &sample in &clip.samples {
                let s16 = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                raw.extend_from_slice(&s16.to_le_bytes());
            }
            let n_frames = (clip.samples.len() / ch as usize) as u32;
            Some((at, raw, n_frames))
        } else {
            None
        };

        for data in encoded {
            mux.write_sample(vt, WriteSample { data, duration: fps_den, composition_offset: 0, is_sync: true })
                .map_err(|e| format!("MOV write frame failed: {e}"))?;
        }
        if let Some((at, raw, n_frames)) = pcm_track {
            mux.write_sample(at, WriteSample { data: &raw, duration: n_frames, composition_offset: 0, is_sync: true })
                .map_err(|e| format!("MOV write PCM failed: {e}"))?;
        }
        let cur = mux.finish_faststart().map_err(|e| format!("MOV finalize failed: {e}"))?;
        Ok(cur.into_inner())
    }

    /// Encodes frames (+ optional PCM audio) to Apple ProRes 422 HQ / 4444 MOV via `craft_video::prores`.
    pub fn encode_mov_prores_craft(
        frames: &[ImageF32],
        audio: Option<&AudioClip>,
        fps: f64,
        with_alpha: bool,
    ) -> Result<Vec<u8>, String> {
        use rayon::prelude::*;
        let first = frames.first().ok_or_else(|| "No frames to encode".to_string())?;
        let w = first.width.max(2);
        let h = first.height.max(2);
        let encoded: Result<Vec<Vec<u8>>, String> = frames
            .par_iter()
            .map(|img| encode_prores_frame_craft(img, w, h, with_alpha))
            .collect();
        mux_prores_packets_craft(w, h, fps, with_alpha, &encoded?, audio)
    }

    pub fn encode_mp4_h264_craft(
        frames: &[ImageF32],
        audio: Option<&AudioClip>,
        fps: f64,
        cfg: &VideoEncodeConfig,
    ) -> Result<Vec<u8>, String> {
        use rayon::prelude::*;
        let first = frames.first().ok_or_else(|| "No frames to encode".to_string())?;
        let w = first.width;
        let h = first.height;
        let yuv_frames: Vec<Yuv420Planes> = frames
            .par_iter()
            .map(|f| f32_rgba_to_yuv420(&f.data, w as usize, h as usize))
            .collect();
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        let two_sec = (fps * 2.0).round().clamp(24.0, 60.0) as usize;
        if cfg.bframes == 0 && yuv_frames.len() >= 16 {
            let gop_len = cfg
                .keyint
                .map(|k| (k as usize).max(12))
                .unwrap_or_else(|| yuv_frames.len().div_ceil(cores).clamp(12, two_sec));
            let slices: Vec<&[Yuv420Planes]> = yuv_frames.chunks(gop_len).collect();
            let enc_threads = (cores / slices.len().max(1)).max(1);
            let gops: Result<Vec<EncodedGop>, String> = slices
                .par_iter()
                .map(|s| encode_h264_gop(w, h, fps, cfg, enc_threads, s))
                .collect();
            return mux_h264_gops(w, h, fps, &gops?, audio);
        }
        let mut stream = CraftH264Stream::new(w, h, fps, cfg)?;
        for (idx, planes) in yuv_frames.iter().enumerate() {
            stream.encode_yuv420(planes, idx as u64)?;
        }
        stream.finish(audio)
    }

    /// Encoded packets and `hvcc` config for one independent HEVC GOP.
    pub struct EncodedHevcGop {
        pub hvcc: Vec<u8>,
        pub packets: Vec<(Vec<u8>, bool)>,
        pub frames: u64,
    }

    /// Encodes one independent GOP of YUV 4:2:0 frames into HEVC Main-profile access units.
    pub fn encode_hevc_gop(
        w: u32,
        h: u32,
        fps: f64,
        cfg: &VideoEncodeConfig,
        yuv_frames: &[Yuv420Planes],
    ) -> Result<EncodedHevcGop, String> {
        let w_even = (w & !1).max(2);
        let h_even = (h & !1).max(2);
        let (fps_num, fps_den) = fps_rational(fps);
        let mut hcfg = craft_video::hevc::EncoderConfig::new(w_even, h_even, fps_num, fps_den);
        hcfg.profile = craft_video::hevc::Profile::Main;
        hcfg.colour_primaries = 1;
        hcfg.transfer_characteristics = 1;
        hcfg.matrix_coeffs = 1;
        hcfg.keyint = cfg.keyint.unwrap_or(yuv_frames.len().max(1) as u32);
        hcfg.rate = if let Some(kbps) = cfg.bitrate_kbps {
            craft_video::hevc::RateControl::Bitrate { kbps: kbps.max(100) }
        } else {
            let qp = cfg.crf.unwrap_or(26.0).round().clamp(4.0, 51.0) as u8;
            craft_video::hevc::RateControl::ConstantQp(qp)
        };
        let mut enc = craft_video::hevc::Encoder::new(hcfg).map_err(|e| format!("HEVC encoder init failed: {e}"))?;
        let wu = w_even as usize;
        let hu = h_even as usize;
        let cw = wu.div_ceil(2);
        let ch = hu.div_ceil(2);
        let mut y_u16 = vec![0u16; wu * hu];
        let mut u_u16 = vec![0u16; cw * ch];
        let mut v_u16 = vec![0u16; cw * ch];
        let mut packets = Vec::with_capacity(yuv_frames.len());
        for p in yuv_frames {
            let sw = (p.width as usize).max(1);
            let sh = (p.height as usize).max(1);
            let scw = sw.div_ceil(2);
            let sch = sh.div_ceil(2);
            for row in 0..hu {
                let sr = row.min(sh - 1);
                let src_row = &p.y[sr * sw..((sr + 1) * sw).min(p.y.len())];
                let dst_row = &mut y_u16[row * wu..(row + 1) * wu];
                for x in 0..wu {
                    dst_row[x] = u16::from(src_row.get(x.min(sw - 1)).copied().unwrap_or(16));
                }
            }
            for row in 0..ch {
                let sr = row.min(sch - 1);
                let su = &p.u[sr * scw..((sr + 1) * scw).min(p.u.len())];
                let sv = &p.v[sr * scw..((sr + 1) * scw).min(p.v.len())];
                let du = &mut u_u16[row * cw..(row + 1) * cw];
                let dv = &mut v_u16[row * cw..(row + 1) * cw];
                for x in 0..cw {
                    let sx = x.min(scw - 1);
                    du[x] = u16::from(su.get(sx).copied().unwrap_or(128));
                    dv[x] = u16::from(sv.get(sx).copied().unwrap_or(128));
                }
            }
            let fr = craft_video::hevc::Frame { y: &y_u16, u: &u_u16, v: &v_u16, y_stride: wu, uv_stride: cw };
            let pk = enc.encode(&fr).map_err(|e| format!("HEVC encode failed: {e}"))?;
            packets.push((pk.data, pk.keyframe));
        }
        Ok(EncodedHevcGop { hvcc: enc.hvcc(), packets, frames: yuv_frames.len() as u64 })
    }

    /// Muxes ordered encoded HEVC GOPs + optional AAC audio into a faststart MP4.
    pub fn mux_hevc_gops(
        w: u32,
        h: u32,
        fps: f64,
        gops: &[EncodedHevcGop],
        audio: Option<&AudioClip>,
    ) -> Result<Vec<u8>, String> {
        let first = gops.first().ok_or_else(|| "No HEVC GOPs to mux".to_string())?;
        let w_even = (w & !1).max(2);
        let h_even = (h & !1).max(2);
        let (fps_num, fps_den) = fps_rational(fps);
        let hvcc = HevcConfig::parse(&first.hvcc).unwrap_or_default();
        let entry = SampleEntry::hevc(hvcc, w_even as u16, h_even as u16);
        let mut all_packets = Vec::with_capacity(gops.iter().map(|g| g.packets.len()).sum());
        let mut total_frames = 0u64;
        for g in gops {
            total_frames += g.frames;
            for (data, key) in &g.packets {
                all_packets.push(EncPacket { data: data.clone(), key: *key, cto: 0 });
            }
        }
        mux_mp4_with_optional_aac(entry, fps_num, fps_den, total_frames, None, &all_packets, audio)
    }

    pub fn encode_mp4_hevc_craft(
        frames: &[ImageF32],
        audio: Option<&AudioClip>,
        fps: f64,
        cfg: &VideoEncodeConfig,
    ) -> Result<Vec<u8>, String> {
        use rayon::prelude::*;
        let first = frames.first().ok_or_else(|| "No frames to encode".to_string())?;
        let w = (first.width & !1).max(2);
        let h = (first.height & !1).max(2);
        let yuv_frames: Vec<Yuv420Planes> = frames
            .par_iter()
            .map(|f| f32_rgba_to_yuv420(&f.data, f.width as usize, f.height as usize))
            .collect();
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        let two_sec = (fps * 2.0).round().clamp(24.0, 60.0) as usize;
        let gop_len = cfg
            .keyint
            .map(|k| (k as usize).max(8))
            .unwrap_or_else(|| yuv_frames.len().div_ceil(cores).clamp(8, two_sec));
        let slices: Vec<&[Yuv420Planes]> = yuv_frames.chunks(gop_len).collect();
        let gops: Result<Vec<EncodedHevcGop>, String> = slices
            .par_iter()
            .map(|s| encode_hevc_gop(w, h, fps, cfg, s))
            .collect();
        mux_hevc_gops(w, h, fps, &gops?, audio)
    }

    /// Encoded packets and `av1c` config for one independent AV1 GOP.
    pub struct EncodedAv1Gop {
        pub av1c: Vec<u8>,
        pub packets: Vec<(Vec<u8>, bool)>,
        pub frames: u64,
    }

    /// Encodes one independent GOP of YUV 4:2:0 frames into AV1 OBUs.
    pub fn encode_av1_gop(
        w: u32,
        h: u32,
        fps: f64,
        cfg: &VideoEncodeConfig,
        yuv_frames: &[Yuv420Planes],
    ) -> Result<EncodedAv1Gop, String> {
        let w_even = (w & !1).max(2);
        let h_even = (h & !1).max(2);
        let (fps_num, fps_den) = fps_rational(fps);
        let mut acfg = craft_video::av1::EncoderConfig::new(w_even, h_even, fps_num, fps_den);
        acfg.bit_depth = 8;
        acfg.color_primaries = 1;
        acfg.transfer_characteristics = 1;
        acfg.matrix_coefficients = 1;
        acfg.keyint = cfg.keyint.unwrap_or(yuv_frames.len().max(1) as u32);
        acfg.rate = if let Some(kbps) = cfg.bitrate_kbps {
            craft_video::av1::RateControl::Bitrate { kbps: kbps.max(100) }
        } else {
            let crf = cfg.crf.unwrap_or(23.0).clamp(0.0, 51.0);
            let q = ((crf / 51.0) * 255.0).round().clamp(16.0, 240.0) as u8;
            craft_video::av1::RateControl::ConstantQ(q)
        };
        let mut enc = craft_video::av1::Encoder::new(acfg).map_err(|e| format!("AV1 encoder init failed: {e}"))?;
        let wu = w_even as usize;
        let hu = h_even as usize;
        let cw = wu.div_ceil(2);
        let ch = hu.div_ceil(2);
        let mut y_u16 = vec![0u16; wu * hu];
        let mut u_u16 = vec![0u16; cw * ch];
        let mut v_u16 = vec![0u16; cw * ch];
        let mut packets = Vec::with_capacity(yuv_frames.len());
        for p in yuv_frames {
            let sw = (p.width as usize).max(1);
            let sh = (p.height as usize).max(1);
            let scw = sw.div_ceil(2);
            let sch = sh.div_ceil(2);
            for row in 0..hu {
                let sr = row.min(sh - 1);
                let src_row = &p.y[sr * sw..((sr + 1) * sw).min(p.y.len())];
                let dst_row = &mut y_u16[row * wu..(row + 1) * wu];
                for x in 0..wu {
                    dst_row[x] = u16::from(src_row.get(x.min(sw - 1)).copied().unwrap_or(16));
                }
            }
            for row in 0..ch {
                let sr = row.min(sch - 1);
                let su = &p.u[sr * scw..((sr + 1) * scw).min(p.u.len())];
                let sv = &p.v[sr * scw..((sr + 1) * scw).min(p.v.len())];
                let du = &mut u_u16[row * cw..(row + 1) * cw];
                let dv = &mut v_u16[row * cw..(row + 1) * cw];
                for x in 0..cw {
                    let sx = x.min(scw - 1);
                    du[x] = u16::from(su.get(sx).copied().unwrap_or(128));
                    dv[x] = u16::from(sv.get(sx).copied().unwrap_or(128));
                }
            }
            let fr = craft_video::av1::Frame { y: &y_u16, u: &u_u16, v: &v_u16, y_stride: wu, uv_stride: cw };
            let pk = enc.encode(&fr).map_err(|e| format!("AV1 encode failed: {e}"))?;
            packets.push((pk.data, pk.keyframe));
        }
        Ok(EncodedAv1Gop { av1c: enc.av1c(), packets, frames: yuv_frames.len() as u64 })
    }

    /// Muxes ordered encoded AV1 GOPs + optional AAC audio into a faststart MP4.
    pub fn mux_av1_gops(
        w: u32,
        h: u32,
        fps: f64,
        gops: &[EncodedAv1Gop],
        audio: Option<&AudioClip>,
    ) -> Result<Vec<u8>, String> {
        let first = gops.first().ok_or_else(|| "No AV1 GOPs to mux".to_string())?;
        let w_even = (w & !1).max(2);
        let h_even = (h & !1).max(2);
        let (fps_num, fps_den) = fps_rational(fps);
        let av1c = Av1Config::parse(&first.av1c).unwrap_or_default();
        let entry = SampleEntry::video(FourCc(*b"av01"), CodecConfig::Av1(av1c), w_even as u16, h_even as u16);
        let mut all_packets = Vec::with_capacity(gops.iter().map(|g| g.packets.len()).sum());
        let mut total_frames = 0u64;
        for g in gops {
            total_frames += g.frames;
            for (data, key) in &g.packets {
                all_packets.push(EncPacket { data: data.clone(), key: *key, cto: 0 });
            }
        }
        mux_mp4_with_optional_aac(entry, fps_num, fps_den, total_frames, None, &all_packets, audio)
    }

    pub fn encode_mp4_av1_craft(
        frames: &[ImageF32],
        audio: Option<&AudioClip>,
        fps: f64,
        cfg: &VideoEncodeConfig,
    ) -> Result<Vec<u8>, String> {
        use rayon::prelude::*;
        let first = frames.first().ok_or_else(|| "No frames to encode".to_string())?;
        let w = (first.width & !1).max(2);
        let h = (first.height & !1).max(2);
        let yuv_frames: Vec<Yuv420Planes> = frames
            .par_iter()
            .map(|f| f32_rgba_to_yuv420(&f.data, f.width as usize, f.height as usize))
            .collect();
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        let two_sec = (fps * 2.0).round().clamp(24.0, 60.0) as usize;
        let gop_len = cfg
            .keyint
            .map(|k| (k as usize).max(8))
            .unwrap_or_else(|| yuv_frames.len().div_ceil(cores).clamp(8, two_sec));
        let slices: Vec<&[Yuv420Planes]> = yuv_frames.chunks(gop_len).collect();
        let gops: Result<Vec<EncodedAv1Gop>, String> = slices
            .par_iter()
            .map(|s| encode_av1_gop(w, h, fps, cfg, s))
            .collect();
        mux_av1_gops(w, h, fps, &gops?, audio)
    }

    /// Encodes one independent GOP of YUV 4:2:0 frames into VP9 packets.
    pub fn encode_vp9_gop(
        w: u32,
        h: u32,
        fps: f64,
        cfg: &VideoEncodeConfig,
        yuv_frames: &[Yuv420Planes],
    ) -> Result<Vec<(Vec<u8>, bool)>, String> {
        let w_even = (w & !1).max(2);
        let h_even = (h & !1).max(2);
        let vcfg = craft_video::vp9::EncoderConfig {
            width: w_even,
            height: h_even,
            frame_rate: fps.max(1.0),
            keyframe_interval: cfg.keyint.unwrap_or(yuv_frames.len().max(1) as u32),
            target_kbps: cfg.bitrate_kbps,
            quality: if let Some(crf) = cfg.crf {
                (100.0 - (crf.clamp(0.0, 51.0) / 51.0) * 75.0).round().clamp(20.0, 98.0) as u8
            } else {
                72
            },
            ..Default::default()
        };
        let mut enc = craft_video::vp9::Vp9Encoder::new(vcfg);
        let mut out = Vec::with_capacity(yuv_frames.len());
        let wu = w_even as usize;
        let hu = h_even as usize;
        let cw = wu.div_ceil(2);
        let ch = hu.div_ceil(2);
        let mut y_buf = Vec::new();
        let mut u_buf = Vec::new();
        let mut v_buf = Vec::new();
        for (i, p) in yuv_frames.iter().enumerate() {
            let ef = if (p.width as usize) == wu && (p.height as usize) == hu && p.y.len() >= wu * hu && p.u.len() >= cw * ch && p.v.len() >= cw * ch {
                enc.encode_frame(&p.y, &p.u, &p.v, i == 0)
            } else {
                let sw = (p.width as usize).max(1);
                let sh = (p.height as usize).max(1);
                let scw = sw.div_ceil(2);
                let sch = sh.div_ceil(2);
                y_buf.resize(wu * hu, 16);
                u_buf.resize(cw * ch, 128);
                v_buf.resize(cw * ch, 128);
                for row in 0..hu {
                    let sr = row.min(sh - 1);
                    let srow = &p.y[sr * sw..((sr + 1) * sw).min(p.y.len())];
                    let drow = &mut y_buf[row * wu..(row + 1) * wu];
                    for x in 0..wu {
                        drow[x] = srow.get(x.min(sw - 1)).copied().unwrap_or(16);
                    }
                }
                for row in 0..ch {
                    let sr = row.min(sch - 1);
                    let su = &p.u[sr * scw..((sr + 1) * scw).min(p.u.len())];
                    let sv = &p.v[sr * scw..((sr + 1) * scw).min(p.v.len())];
                    let du = &mut u_buf[row * cw..(row + 1) * cw];
                    let dv = &mut v_buf[row * cw..(row + 1) * cw];
                    for x in 0..cw {
                        let sx = x.min(scw - 1);
                        du[x] = su.get(sx).copied().unwrap_or(128);
                        dv[x] = sv.get(sx).copied().unwrap_or(128);
                    }
                }
                enc.encode_frame(&y_buf, &u_buf, &v_buf, i == 0)
            };
            if ef.is_empty() {
                return Err(format!("VP9 encoder produced empty frame at index {i}"));
            }
            out.push((ef.data, ef.key));
        }
        Ok(out)
    }

    /// Encodes real compressed VP9 frames in parallel GOPs using `craft_video::vp9::Vp9Encoder`.
    pub fn encode_vp9_packets_craft(
        frames: &[ImageF32],
        fps: f64,
        cfg: &VideoEncodeConfig,
    ) -> Result<Vec<(Vec<u8>, bool)>, String> {
        use rayon::prelude::*;
        let first = frames.first().ok_or_else(|| "No frames to encode".to_string())?;
        let w = (first.width & !1).max(2);
        let h = (first.height & !1).max(2);
        let yuv_frames: Vec<Yuv420Planes> = frames
            .par_iter()
            .map(|f| f32_rgba_to_yuv420(&f.data, f.width as usize, f.height as usize))
            .collect();
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        let two_sec = (fps * 2.0).round().clamp(24.0, 60.0) as usize;
        let gop_len = cfg
            .keyint
            .map(|k| (k as usize).max(8))
            .unwrap_or_else(|| yuv_frames.len().div_ceil(cores).clamp(8, two_sec));
        let slices: Vec<&[Yuv420Planes]> = yuv_frames.chunks(gop_len).collect();
        let gops: Result<Vec<Vec<(Vec<u8>, bool)>>, String> = slices
            .par_iter()
            .map(|s| encode_vp9_gop(w, h, fps, cfg, s))
            .collect();
        let mut out = Vec::with_capacity(yuv_frames.len());
        for g in gops? {
            out.extend(g);
        }
        Ok(out)
    }

    fn take_plane_tight(mut src: Vec<u8>, stride: usize, w: usize, h: usize) -> Vec<u8> {
        if stride == w && src.len() >= w * h {
            src.truncate(w * h);
            return src;
        }
        let mut out = vec![0u8; w * h];
        for row in 0..h {
            let s0 = row * stride;
            let s1 = (s0 + w).min(src.len());
            if s0 < s1 {
                let copy_len = s1 - s0;
                out[row * w..row * w + copy_len].copy_from_slice(&src[s0..s1]);
            }
        }
        out
    }

    fn pic_to_yuv_frame(pic: craft_video::h264::decode::Picture, ts: f64) -> Yuv420Frame {
        let w = pic.width as usize;
        let h = pic.height as usize;
        let cw = pic.chroma_width as usize;
        let ch = pic.chroma_height as usize;
        let bt601 = matches!(pic.color.matrix, 5 | 6);
        let pts_secs = (pic.pts as f64 / ts).max(0.0);
        Yuv420Frame {
            width: pic.width,
            height: pic.height,
            y: take_plane_tight(pic.y, pic.y_stride, w, h),
            u: take_plane_tight(pic.u, pic.uv_stride, cw, ch),
            v: take_plane_tight(pic.v, pic.uv_stride, cw, ch),
            a: None,
            pts_secs,
            bt601,
        }
    }

    #[derive(Clone, Copy)]
    struct SampleSlice {
        offset: usize,
        size: usize,
        pts: i64,
    }

    struct MultiGopEntry {
        min_pts: f64,
        max_pts: f64,
        samples: Vec<SampleSlice>,
        frames: std::sync::OnceLock<Vec<std::sync::Arc<Yuv420Frame>>>,
    }

    struct IncrementalGop {
        dec: Option<craft_video::h264::decode::Decoder>,
        next_idx: usize,
        frames: Vec<std::sync::Arc<Yuv420Frame>>,
        max_decoded_pts: f64,
        flushed: bool,
    }

    enum LazyGopStorage {
        Multi(Vec<MultiGopEntry>),
        Single {
            samples: Vec<SampleSlice>,
            state: std::sync::RwLock<IncrementalGop>,
        },
    }

    struct LazyMp4H264Source {
        bytes: std::sync::Arc<Vec<u8>>,
        avcc: Vec<u8>,
        timescale: f64,
        has_audio: bool,
        audio_once: std::sync::OnceLock<Option<AudioClip>>,
        gops: LazyGopStorage,
    }

    fn pick_nearest_arc(frames: &[std::sync::Arc<Yuv420Frame>], t: f64) -> Option<std::sync::Arc<Yuv420Frame>> {
        if frames.is_empty() {
            return None;
        }
        let idx = frames.partition_point(|f| f.pts_secs <= t + 1e-4);
        let chosen = if idx == 0 {
            0
        } else if idx >= frames.len() {
            frames.len() - 1
        } else {
            let prev = idx - 1;
            if (t - frames[prev].pts_secs).abs() <= (frames[idx].pts_secs - t).abs() {
                prev
            } else {
                idx
            }
        };
        Some(std::sync::Arc::clone(&frames[chosen]))
    }

    impl LazyMp4H264Source {
        fn decode_gop_samples(&self, samples: &[SampleSlice], threads: usize) -> Vec<std::sync::Arc<Yuv420Frame>> {
            let mut dec = if threads <= 1 {
                craft_video::h264::decode::Decoder::with_threads(1)
            } else {
                craft_video::h264::decode::Decoder::with_threads(threads)
            };
            if dec.configure_avcc(&self.avcc).is_err() {
                return Vec::new();
            }
            let mut out = Vec::with_capacity(samples.len());
            for s in samples {
                let Some(pkt) = self.bytes.get(s.offset..s.offset + s.size) else { continue };
                if let Ok(pics) = dec.decode(pkt, s.pts) {
                    for p in pics {
                        out.push(std::sync::Arc::new(pic_to_yuv_frame(p, self.timescale)));
                    }
                }
            }
            for p in dec.flush() {
                out.push(std::sync::Arc::new(pic_to_yuv_frame(p, self.timescale)));
            }
            out.sort_by(|a, b| a.pts_secs.total_cmp(&b.pts_secs));
            out
        }

        fn ensure_single_up_to(&self, samples: &[SampleSlice], lock: &std::sync::RwLock<IncrementalGop>, target_t: f64) {
            if let Ok(rd) = lock.read() {
                if rd.flushed || (!rd.frames.is_empty() && rd.max_decoded_pts >= target_t + 0.01) {
                    return;
                }
            }
            let Ok(mut wr) = lock.write() else { return };
            if wr.flushed || (!wr.frames.is_empty() && wr.max_decoded_pts >= target_t + 0.01) {
                return;
            }
            if wr.dec.is_none() {
                let mut dec = craft_video::h264::decode::Decoder::new();
                if dec.configure_avcc(&self.avcc).is_err() {
                    wr.flushed = true;
                    return;
                }
                if wr.next_idx > 0 && !wr.flushed {
                    wr.next_idx = 0;
                    wr.frames.clear();
                    wr.max_decoded_pts = -1.0;
                }
                wr.dec = Some(dec);
            }
            let mut added = false;
            let stop_pts = target_t + 0.04;
            let lookahead_pts = target_t + 0.55;
            while wr.next_idx < samples.len() {
                let s = samples[wr.next_idx];
                wr.next_idx += 1;
                let Some(pkt) = self.bytes.get(s.offset..s.offset + s.size) else { continue };
                let Some(dec) = wr.dec.as_mut() else { break };
                if let Ok(pics) = dec.decode(pkt, s.pts) {
                    for p in pics {
                        let f = std::sync::Arc::new(pic_to_yuv_frame(p, self.timescale));
                        wr.max_decoded_pts = wr.max_decoded_pts.max(f.pts_secs);
                        wr.frames.push(f);
                        added = true;
                    }
                }
                let pkt_pts = (s.pts as f64 / self.timescale).max(0.0);
                if wr.max_decoded_pts >= stop_pts && pkt_pts >= target_t + 0.12 {
                    break;
                }
                if pkt_pts >= lookahead_pts && wr.max_decoded_pts >= target_t - 0.005 {
                    break;
                }
            }
            if wr.next_idx >= samples.len() && !wr.flushed {
                if let Some(mut dec) = wr.dec.take() {
                    for p in dec.flush() {
                        let f = std::sync::Arc::new(pic_to_yuv_frame(p, self.timescale));
                        wr.max_decoded_pts = wr.max_decoded_pts.max(f.pts_secs);
                        wr.frames.push(f);
                        added = true;
                    }
                }
                wr.flushed = true;
            } else if !wr.flushed && wr.max_decoded_pts < target_t - 0.005 {
                // Reached EOF or B-frame reorder buffer held the target frame: flush to release it.
                if let Some(dec) = wr.dec.as_mut() {
                    for p in dec.flush() {
                        let f = std::sync::Arc::new(pic_to_yuv_frame(p, self.timescale));
                        wr.max_decoded_pts = wr.max_decoded_pts.max(f.pts_secs);
                        wr.frames.push(f);
                        added = true;
                    }
                }
                // Re-configure decoder if caller later seeks further past flushed point.
                wr.dec = None;
                if wr.next_idx >= samples.len() {
                    wr.flushed = true;
                }
            }
            if added {
                wr.frames.sort_by(|a, b| a.pts_secs.total_cmp(&b.pts_secs));
            }
        }
    }

    impl crate::model::LazyVideoSource for LazyMp4H264Source {
        fn frame_at(&self, t: f64) -> Option<std::sync::Arc<Yuv420Frame>> {
            let t = if t.is_finite() { t.max(0.0) } else { 0.0 };
            match &self.gops {
                LazyGopStorage::Multi(entries) => {
                    if entries.is_empty() {
                        return None;
                    }
                    let idx = entries
                        .iter()
                        .position(|g| t <= g.max_pts + 1e-3)
                        .unwrap_or(entries.len() - 1);
                    let g = &entries[idx];
                    let frames = g.frames.get_or_init(|| {
                        let threads = if rayon::current_thread_index().is_none() {
                            std::thread::available_parallelism().map_or(4, |n| n.get()).min(8)
                        } else {
                            1
                        };
                        self.decode_gop_samples(&g.samples, threads)
                    });
                    pick_nearest_arc(frames, t)
                }
                LazyGopStorage::Single { samples, state } => {
                    self.ensure_single_up_to(samples, state, t);
                    let rd = state.read().ok()?;
                    pick_nearest_arc(&rd.frames, t)
                }
            }
        }

        fn prefetch_range(&self, min_t: f64, max_t: f64) {
            let min_t = if min_t.is_finite() { min_t.max(0.0) } else { 0.0 };
            let max_t = if max_t.is_finite() { max_t.max(min_t) } else { min_t };
            match &self.gops {
                LazyGopStorage::Multi(entries) => {
                    use rayon::prelude::*;
                    let needed: Vec<usize> = entries
                        .iter()
                        .enumerate()
                        .filter_map(|(i, g)| {
                            if g.max_pts >= min_t - 0.1 && g.min_pts <= max_t + 0.1 {
                                Some(i)
                            } else {
                                None
                            }
                        })
                        .collect();
                    let threads_per_gop = if needed.len() <= 1 {
                        std::thread::available_parallelism().map_or(4, |n| n.get()).min(16)
                    } else {
                        1
                    };
                    needed.par_iter().for_each(|&i| {
                        let g = &entries[i];
                        let _ = g.frames.get_or_init(|| self.decode_gop_samples(&g.samples, threads_per_gop));
                    });
                }
                LazyGopStorage::Single { samples, state } => {
                    self.ensure_single_up_to(samples, state, max_t);
                    // Release H.264 decoder DPB & worker pool before rendering/encoding starts (~800 MB RSS saved).
                    if let Ok(mut wr) = state.write() {
                        wr.dec = None;
                    }
                }
            }
        }

        fn decode_audio(&self) -> Option<AudioClip> {
            if !self.has_audio {
                return None;
            }
            self.audio_once
                .get_or_init(|| {
                    let file = craft_media::isobmff::open(&self.bytes).ok()?;
                    decode_mp4_audio_from_file(&file, &self.bytes).ok().flatten()
                })
                .clone()
        }
    }

    /// Opens an MP4/MOV file lazily in ~0.3 ms (demuxes `moov` metadata & GOP index only; decodes
    /// H.264 frames and AAC audio strictly on demand or in parallel across GOPs when prefetched).
    pub fn open_mp4_media_lazy(bytes: std::sync::Arc<Vec<u8>>) -> Result<(DecodedVideo, bool), String> {
        let file = craft_media::isobmff::open(&bytes).map_err(|e| format!("MP4 demux failed: {e}"))?;
        let vtrack = file
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Video && !t.samples.is_empty() && !t.entries.is_empty() && t.timescale > 0)
            .ok_or_else(|| "MP4 has no readable video track".to_string())?;

        let avc = vtrack
            .entries
            .iter()
            .find_map(|e| match &e.codec {
                CodecConfig::Avc(cfg) => Some(cfg),
                _ => None,
            })
            .ok_or_else(|| "MP4 video track is not H.264/AVC".to_string())?;
        let avcc = avc.to_bytes();

        // Validate avcC once up front so broken/unsupported streams still fall back cleanly at import time.
        let mut probe = craft_video::h264::decode::Decoder::with_threads(1);
        probe
            .configure_avcc(&avcc)
            .map_err(|e| format!("H.264 decoder avcC config failed: {e}"))?;

        let (mut width, mut height) = vtrack
            .entries
            .iter()
            .find_map(|e| e.video.as_ref().map(|v| (u32::from(v.width), u32::from(v.height))))
            .unwrap_or((0, 0));

        let ts = f64::from(vtrack.timescale.max(1));
        let mut samples: Vec<(SampleSlice, bool)> = Vec::with_capacity(vtrack.samples.len());
        for s in &vtrack.samples {
            let offset = usize::try_from(s.offset).map_err(|_| "MP4 sample offset overflow".to_string())?;
            let size = s.size as usize;
            if offset.checked_add(size).is_none_or(|end| end > bytes.len()) {
                continue;
            }
            let pts = s.pts.saturating_add(vtrack.edit_offset);
            samples.push((SampleSlice { offset, size, pts }, s.is_sync));
        }
        if samples.is_empty() {
            return Err("MP4 video track has zero readable samples".to_string());
        }

        // Partition into independent GOPs at sync keyframes.
        let mut gop_ranges: Vec<(usize, usize)> = Vec::new();
        let mut cur_start = 0usize;
        for (i, &(_, is_sync)) in samples.iter().enumerate() {
            if i > cur_start && is_sync {
                gop_ranges.push((cur_start, i));
                cur_start = i;
            }
        }
        gop_ranges.push((cur_start, samples.len()));

        let dur_from_track = vtrack.duration as f64 / ts;
        let n_samples = samples.len();
        let fps = if n_samples > 1 && dur_from_track > 0.01 {
            (n_samples as f64 / dur_from_track).clamp(1.0, 240.0)
        } else {
            24.0
        };
        let duration = dur_from_track.max(n_samples as f64 / fps);

        let has_audio = file.tracks.iter().any(|t| {
            t.kind == TrackKind::Audio
                && !t.samples.is_empty()
                && t.timescale > 0
                && t.entries.iter().any(|e| matches!(e.codec, CodecConfig::Aac(_)))
        });

        let gops = if gop_ranges.len() > 1 {
            let entries = gop_ranges
                .into_iter()
                .map(|(a, b)| {
                    let g_samples: Vec<SampleSlice> = samples[a..b].iter().map(|&(s, _)| s).collect();
                    let mut min_pts = f64::INFINITY;
                    let mut max_pts = 0.0_f64;
                    for s in &g_samples {
                        let p = (s.pts as f64 / ts).max(0.0);
                        min_pts = min_pts.min(p);
                        max_pts = max_pts.max(p);
                    }
                    if !min_pts.is_finite() {
                        min_pts = 0.0;
                    }
                    MultiGopEntry {
                        min_pts,
                        max_pts,
                        samples: g_samples,
                        frames: std::sync::OnceLock::new(),
                    }
                })
                .collect();
            LazyGopStorage::Multi(entries)
        } else {
            let g_samples: Vec<SampleSlice> = samples.into_iter().map(|(s, _)| s).collect();
            LazyGopStorage::Single {
                samples: g_samples,
                state: std::sync::RwLock::new(IncrementalGop {
                    dec: None,
                    next_idx: 0,
                    frames: Vec::new(),
                    max_decoded_pts: -1.0,
                    flushed: false,
                }),
            }
        };

        let source = std::sync::Arc::new(LazyMp4H264Source {
            bytes,
            avcc,
            timescale: ts,
            has_audio,
            audio_once: std::sync::OnceLock::new(),
            gops,
        });

        if width == 0 || height == 0 {
            if let Some(f0) = crate::model::LazyVideoSource::frame_at(source.as_ref(), 0.0) {
                width = f0.width;
                height = f0.height;
            }
        }
        if width == 0 || height == 0 {
            return Err("MP4 video track has zero dimensions".to_string());
        }

        Ok((DecodedVideo::from_lazy(width, height, fps, duration, source), has_audio))
    }

    /// Decodes an MP4/MOV file into compact YUV420 video frames + optional decoded AAC stereo audio.
    pub fn decode_mp4_media(bytes: &[u8]) -> Result<(DecodedVideo, Option<AudioClip>), String> {
        let file = craft_media::isobmff::open(bytes).map_err(|e| format!("MP4 demux failed: {e}"))?;
        let vtrack = file
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Video && !t.samples.is_empty() && !t.entries.is_empty() && t.timescale > 0)
            .ok_or_else(|| "MP4 has no readable video track".to_string())?;

        let avc = vtrack
            .entries
            .iter()
            .find_map(|e| match &e.codec {
                CodecConfig::Avc(cfg) => Some(cfg),
                _ => None,
            })
            .ok_or_else(|| "MP4 video track is not H.264/AVC".to_string())?;
        let avcc = avc.to_bytes();
        let ts = f64::from(vtrack.timescale.max(1));


        let (video_res, audio) = rayon::join(
            || -> Result<Vec<Yuv420Frame>, String> {
                let mut gops: Vec<(usize, usize)> = Vec::new();
                let mut cur = 0usize;
                for (i, s) in vtrack.samples.iter().enumerate() {
                    if i > cur && s.is_sync {
                        gops.push((cur, i));
                        cur = i;
                    }
                }
                gops.push((cur, vtrack.samples.len()));

                if gops.len() > 1 {
                    use rayon::prelude::*;
                    let gop_frames: Result<Vec<Vec<Yuv420Frame>>, String> = gops
                        .par_iter()
                        .map(|&(a, b)| {
                            let mut dec = craft_video::h264::decode::Decoder::with_threads(1);
                            dec.configure_avcc(&avcc)
                                .map_err(|e| format!("H.264 decoder avcC config failed: {e}"))?;
                            let mut out = Vec::with_capacity(b - a);
                            for s in &vtrack.samples[a..b] {
                                let start = usize::try_from(s.offset).map_err(|_| "MP4 sample offset overflow".to_string())?;
                                let end = start.saturating_add(s.size as usize);
                                let Some(pkt) = bytes.get(start..end) else { continue };
                                let pts = s.pts.saturating_add(vtrack.edit_offset);
                                for p in dec.decode(pkt, pts).map_err(|e| format!("H.264 decode failed: {e}"))? {
                                    out.push(pic_to_yuv_frame(p, ts));
                                }
                            }
                            for p in dec.flush() {
                                out.push(pic_to_yuv_frame(p, ts));
                            }
                            Ok(out)
                        })
                        .collect();
                    let mut all = Vec::with_capacity(vtrack.samples.len());
                    for g in gop_frames? {
                        all.extend(g);
                    }
                    Ok(all)
                } else {
                    let mut dec = craft_video::h264::decode::Decoder::new();
                    dec.configure_avcc(&avcc)
                        .map_err(|e| format!("H.264 decoder avcC config failed: {e}"))?;
                    let mut frames = Vec::with_capacity(vtrack.samples.len());
                    for s in &vtrack.samples {
                        let start = usize::try_from(s.offset).map_err(|_| "MP4 sample offset overflow".to_string())?;
                        let end = start.saturating_add(s.size as usize);
                        let Some(pkt) = bytes.get(start..end) else { continue };
                        let pts = s.pts.saturating_add(vtrack.edit_offset);
                        for p in dec.decode(pkt, pts).map_err(|e| format!("H.264 decode failed: {e}"))? {
                            frames.push(pic_to_yuv_frame(p, ts));
                        }
                    }
                    for p in dec.flush() {
                        frames.push(pic_to_yuv_frame(p, ts));
                    }
                    Ok(frames)
                }
            },
            || decode_mp4_audio_from_file(&file, bytes).ok().flatten(),
        );
        let mut frames = video_res?;
        if frames.is_empty() {
            return Err("H.264 decoder produced zero frames".to_string());
        }
        frames.sort_by(|a, b| a.pts_secs.total_cmp(&b.pts_secs));

        let width = frames[0].width;
        let height = frames[0].height;
        let dur_from_track = vtrack.duration as f64 / ts;
        let fps = if frames.len() > 1 && dur_from_track > 0.01 {
            (frames.len() as f64 / dur_from_track).clamp(1.0, 240.0)
        } else {
            24.0
        };
        let duration = dur_from_track.max(frames.len() as f64 / fps);

        Ok((DecodedVideo::from_frames(width, height, fps, duration, frames), audio))
    }

    fn decode_mp4_audio_from_file(
        file: &craft_media::isobmff::Mp4File,
        bytes: &[u8],
    ) -> Result<Option<AudioClip>, String> {
        let Some(atrack) = file
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Audio && !t.samples.is_empty() && !t.entries.is_empty() && t.timescale > 0)
        else {
            return Ok(None);
        };
        let Some(aac_cfg) = atrack.entries.iter().find_map(|e| match &e.codec {
            CodecConfig::Aac(cfg) => Some(cfg),
            _ => None,
        }) else {
            return Ok(None);
        };
        let mut adec = craft_audio::aac::Decoder::new(&aac_cfg.asc)
            .map_err(|e| format!("AAC decoder init failed: {e}"))?;
        let sr = adec.sample_rate().max(8000);
        let mut interleaved: Vec<f32> = Vec::new();
        for s in &atrack.samples {
            let start = usize::try_from(s.offset).map_err(|_| "MP4 audio offset overflow".to_string())?;
            let end = start.saturating_add(s.size as usize);
            let Some(au) = bytes.get(start..end) else {
                continue;
            };
            if let Ok(chans) = adec.decode(au) {
                if chans.is_empty() {
                    continue;
                }
                let n = chans[0].len();
                let left = &chans[0];
                let right = chans.get(1).unwrap_or(&chans[0]);
                interleaved.reserve(n * 2);
                for i in 0..n {
                    interleaved.push(left[i]);
                    interleaved.push(right[i]);
                }
            }
        }
        if interleaved.is_empty() {
            return Ok(None);
        }
        // Apply edit-list priming skip when present.
        if atrack.edit_offset < 0 {
            let skip_frames = (-atrack.edit_offset) as usize;
            let skip_samples = skip_frames.saturating_mul(2).min(interleaved.len());
            interleaved.drain(0..skip_samples);
        }
        Ok(Some(AudioClip { sample_rate: sr, channels: 2, samples: interleaved }))
    }

    pub fn decode_mp4_audio_only(bytes: &[u8]) -> Result<AudioClip, String> {
        let file = craft_media::isobmff::open(bytes).map_err(|e| format!("MP4 audio demux failed: {e}"))?;
        decode_mp4_audio_from_file(&file, bytes)?
            .ok_or_else(|| "MP4 contains no decodable AAC audio track".to_string())
    }
}

#[cfg(feature = "craft-codecs")]
pub use inner::{
    CraftH264Stream, EncodedAv1Gop, EncodedGop, EncodedHevcGop, decode_mp4_audio_only, decode_mp4_media,
    encode_av1_gop, encode_h264_gop, encode_hevc_gop, encode_mov_prores_craft, encode_mp4_av1_craft,
    encode_mp4_h264_craft, encode_mp4_hevc_craft, encode_prores_frame_craft, encode_vp9_gop,
    encode_vp9_packets_craft, mux_av1_gops, mux_h264_gops, mux_hevc_gops, mux_prores_packets_craft, open_mp4_media_lazy,
};


/// Opens an MP4/MOV video lazily (metadata + GOP index only) using pure-Rust `craft-libs`.
pub fn open_mp4_media_lazy_native(bytes: std::sync::Arc<Vec<u8>>) -> Result<(DecodedVideo, bool), String> {
    #[cfg(feature = "craft-codecs")]
    {
        open_mp4_media_lazy(bytes)
    }
    #[cfg(not(feature = "craft-codecs"))]
    {
        let _ = bytes;
        Err("video-codec-unavailable: built without craft-codecs feature".to_string())
    }
}

/// Decodes an MP4/MOV video (+ optional AAC audio) using pure-Rust `craft-libs` when compiled with `craft-codecs`.
pub fn decode_mp4_media_native(bytes: &[u8]) -> Result<(DecodedVideo, Option<AudioClip>), String> {
    #[cfg(feature = "craft-codecs")]
    {
        decode_mp4_media(bytes)
    }
    #[cfg(not(feature = "craft-codecs"))]
    {
        let _ = bytes;
        Err("video-codec-unavailable: built without craft-codecs feature".to_string())
    }
}

/// Decodes an MP4/M4A AAC audio track using pure-Rust `craft-libs` when compiled with `craft-codecs`.
pub fn decode_mp4_audio_native(bytes: &[u8]) -> Result<AudioClip, String> {
    #[cfg(feature = "craft-codecs")]
    {
        decode_mp4_audio_only(bytes)
    }
    #[cfg(not(feature = "craft-codecs"))]
    {
        let _ = bytes;
        Err("audio-codec-unavailable: built without craft-codecs feature".to_string())
    }
}

/// Encodes HEVC MP4 with explicit rate control (`craft-codecs` when enabled).
pub fn encode_mp4_hevc_with_config(
    frames: &[ImageF32],
    audio: Option<&AudioClip>,
    fps: f64,
    cfg: &VideoEncodeConfig,
) -> Result<Vec<u8>, String> {
    #[cfg(feature = "craft-codecs")]
    {
        encode_mp4_hevc_craft(frames, audio, fps, cfg)
    }
    #[cfg(not(feature = "craft-codecs"))]
    {
        let _ = cfg;
        crate::export::video::encode_mp4_hevc(frames, audio, fps)
    }
}

/// Encodes AV1 MP4 with explicit rate control (`craft-codecs` when enabled).
pub fn encode_mp4_av1_with_config(
    frames: &[ImageF32],
    audio: Option<&AudioClip>,
    fps: f64,
    cfg: &VideoEncodeConfig,
) -> Result<Vec<u8>, String> {
    #[cfg(feature = "craft-codecs")]
    {
        encode_mp4_av1_craft(frames, audio, fps, cfg)
    }
    #[cfg(not(feature = "craft-codecs"))]
    {
        let _ = cfg;
        crate::export::video::encode_mp4_av1(frames, audio, fps)
    }
}

/// Feature-agnostic encoded H.264 GOP chunk for streaming parallel MP4 muxing.
pub struct EncodedGopChunk {
    #[cfg(feature = "craft-codecs")]
    inner: EncodedGop,
}

/// Encodes one GOP of BT.709 YUV 4:2:0 frames to H.264 using `craft-codecs` when available.
pub fn encode_h264_gop_native(
    w: u32,
    h: u32,
    fps: f64,
    cfg: &VideoEncodeConfig,
    threads: usize,
    yuv_frames: &[Yuv420Planes],
) -> Result<EncodedGopChunk, String> {
    #[cfg(feature = "craft-codecs")]
    {
        let inner = encode_h264_gop(w, h, fps, cfg, threads, yuv_frames)?;
        Ok(EncodedGopChunk { inner })
    }
    #[cfg(not(feature = "craft-codecs"))]
    {
        let _ = (w, h, fps, cfg, threads, yuv_frames);
        Err("video-codec-unavailable: built without craft-codecs feature".to_string())
    }
}

/// Muxes encoded H.264 GOP chunks and optional stereo audio into a compressed MP4 container.
pub fn mux_h264_gops_native(
    w: u32,
    h: u32,
    fps: f64,
    gops: Vec<EncodedGopChunk>,
    audio: Option<&AudioClip>,
) -> Result<Vec<u8>, String> {
    #[cfg(feature = "craft-codecs")]
    {
        let inner_gops: Vec<EncodedGop> = gops.into_iter().map(|g| g.inner).collect();
        mux_h264_gops(w, h, fps, &inner_gops, audio)
    }
    #[cfg(not(feature = "craft-codecs"))]
    {
        let _ = (w, h, fps, gops, audio);
        Err("video-codec-unavailable: built without craft-codecs feature".to_string())
    }
}
