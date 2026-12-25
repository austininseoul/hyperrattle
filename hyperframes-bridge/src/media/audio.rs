//! Offline audio mixdown of a compiled project for muxing into exports.
use std::borrow::Cow;
use std::collections::HashMap;

use rattlefx_engine::model::{AudioClip, Comp, Layer, LayerKind, Project, ProjectItem, PropValue};

/// Interleaved stereo mix.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioMix {
    pub sample_rate: u32,
    /// `[l, r, l, r, ...]` in `-1.0..=1.0`.
    pub samples: Vec<f32>,
}

const MAX_DEPTH: usize = 8;
const BLOCK: f64 = 0.005;
const MAX_FRAMES: usize = 48_000 * 7_200;
const SILENCE_DB: f64 = -96.0;

/// Mixes every audio-enabled footage layer of comp `comp_id` over `[start, end)`, honouring in/out points,
/// start time, time stretch, trim and (keyframed, dB) `audio_levels`. `None` when nothing is audible.
pub fn mix_comp_audio(project: &Project, comp_id: u64, start: f64, end: f64, sample_rate: u32) -> Option<AudioMix> {
    let comp = project.comp_by_id(comp_id)?;
    let length = (end - start) * f64::from(sample_rate);
    if !start.is_finite() || !length.is_finite() || length < 0.5 {
        return None;
    }
    let frames = (length.round() as usize).min(MAX_FRAMES);
    let times: Vec<f64> = (0..frames).map(|i| start + i as f64 / f64::from(sample_rate)).collect();
    let mut mixer = Mixer { project, clips: HashMap::new(), stack: Vec::new(), out: vec![0.0; frames * 2], audible: false };
    mixer.mix_comp(comp, &times, &vec![[1.0; 2]; frames]);
    if !mixer.audible {
        return None;
    }
    let mut samples = mixer.out;
    for s in &mut samples {
        *s = s.clamp(-1.0, 1.0);
    }
    Some(AudioMix { sample_rate, samples })
}

/// Linear gain (HyperFrames `data-volume`) -> engine audio level in dB.
pub fn volume_to_db(v: f64) -> f64 {
    if v <= 1e-5 { SILENCE_DB } else { 20.0 * v.log10() }
}

struct Mixer<'a> {
    project: &'a Project,
    clips: HashMap<u64, Option<Cow<'a, AudioClip>>>,
    stack: Vec<u64>,
    out: Vec<f32>,
    audible: bool,
}

impl<'a> Mixer<'a> {
    /// `times[i]` is this comp's time for output frame `i` (NaN when a parent is inactive).
    fn mix_comp(&mut self, comp: &'a Comp, times: &[f64], gains: &[[f32; 2]]) {
        if self.stack.len() >= MAX_DEPTH || self.stack.contains(&comp.id) {
            return;
        }
        self.stack.push(comp.id);
        let solo = comp.has_solo_layers();
        let nested = self.stack.len() > 1;
        for layer in &comp.layers {
            if !layer.audio_enabled || (solo && !layer.solo) || (nested && layer.guide_layer) {
                continue;
            }
            let Some(source_id) = layer.source_id else { continue };
            match layer.kind {
                LayerKind::Footage => self.mix_footage(layer, source_id, times, gains),
                LayerKind::Precomp => {
                    let Some(sub) = self.project.comp_by_id(source_id) else { continue };
                    let mut levels = Levels::new(layer);
                    let mut any = false;
                    let (sub_times, sub_gains): (Vec<f64>, Vec<[f32; 2]>) = times
                        .iter()
                        .zip(gains)
                        .map(|(&t, gain)| {
                            let source = if is_playing(layer, t) { layer.source_time_at(t) } else { f64::NAN };
                            if !(source >= 0.0 && source < sub.duration) {
                                return (f64::NAN, [0.0; 2]);
                            }
                            any = true;
                            let level = levels.at(t);
                            (source, [gain[0] * level[0], gain[1] * level[1]])
                        })
                        .unzip();
                    if any {
                        self.mix_comp(sub, &sub_times, &sub_gains);
                    }
                }
                _ => {}
            }
        }
        self.stack.pop();
    }

    fn mix_footage(&mut self, layer: &Layer, source_id: u64, times: &[f64], gains: &[[f32; 2]]) {
        let project = self.project;
        let Some(clip) = self.clips.entry(source_id).or_insert_with(|| load_clip(project, source_id)) else {
            return;
        };
        let right = u16::from(clip.channels > 1);
        let duration = clip.duration_secs();
        let mut levels = Levels::new(layer);
        for ((&t, gain), frame) in times.iter().zip(gains).zip(self.out.as_chunks_mut::<2>().0) {
            if !is_playing(layer, t) {
                continue;
            }
            let source = layer.source_time_at(t);
            if source < 0.0 || source >= duration {
                continue;
            }
            let level = levels.at(t);
            for (channel, ((out, g), l)) in [0, right].into_iter().zip(frame.iter_mut().zip(gain).zip(level)) {
                let value = clip.sample_at(source, channel) * g * l;
                if value.is_finite() && value != 0.0 {
                    *out += value;
                    self.audible = true;
                }
            }
        }
    }
}

fn is_playing(layer: &Layer, t: f64) -> bool {
    t >= layer.in_point - 1e-9 && t < layer.out_point - 1e-9
}

/// Linear gain from `audio_levels`, sampled every block and interpolated in between.
struct Levels<'a> {
    layer: &'a Layer,
    block: f64,
    from: [f32; 2],
    to: [f32; 2],
}

impl<'a> Levels<'a> {
    fn new(layer: &'a Layer) -> Self {
        Self { layer, block: f64::NAN, from: [0.0; 2], to: [0.0; 2] }
    }

    fn at(&mut self, t: f64) -> [f32; 2] {
        if self.layer.audio_levels.keyframes.is_empty() {
            if self.block.is_nan() {
                self.from = gain_at(self.layer, t);
                self.block = 0.0;
            }
            return self.from;
        }
        let position = t / BLOCK;
        let block = (position + 1e-6).floor();
        if block != self.block {
            self.from = gain_at(self.layer, block * BLOCK);
            self.to = gain_at(self.layer, (block + 1.0) * BLOCK);
            self.block = block;
        }
        let f = (position - block).clamp(0.0, 1.0) as f32;
        [self.from[0] + (self.to[0] - self.from[0]) * f, self.from[1] + (self.to[1] - self.from[1]) * f]
    }
}

fn gain_at(layer: &Layer, t: f64) -> [f32; 2] {
    let db = match layer.audio_levels.eval_at(t) {
        PropValue::Vec2(v) => v,
        PropValue::Scalar(v) => [v, v],
        _ => [0.0, 0.0],
    };
    db.map(|v| if v <= SILENCE_DB || v.is_nan() { 0.0 } else { 10f64.powf(v.min(48.0) / 20.0) as f32 })
}

fn load_clip(project: &Project, footage_id: u64) -> Option<Cow<'_, AudioClip>> {
    let Some(ProjectItem::Footage(footage)) = project.item_by_id(footage_id) else {
        return None;
    };
    if let Some(clip) = &footage.cached_audio {
        return Some(Cow::Borrowed(clip));
    }
    if let Some(ref vid) = footage.cached_video
        && let Some(clip) = vid.decode_audio()
    {
        return Some(Cow::Owned(clip));
    }
    let bytes = std::fs::read(footage.active_path()).ok()?;
    decode_pcm(&bytes).ok().map(Cow::Owned)
}

#[derive(Clone, Copy)]
enum Encoding {
    Unsigned8,
    Int { bytes: usize, big_endian: bool },
    Float32 { big_endian: bool },
}

/// Decodes WAV or AIFF/AIFC (8/16/24/32-bit integer PCM, 32-bit float).
pub(crate) fn decode_pcm(bytes: &[u8]) -> Result<AudioClip, String> {
    let aiff = match (bytes.get(..4), bytes.get(8..12)) {
        (Some(b"RIFF"), Some(b"WAVE")) => false,
        (Some(b"FORM"), Some(b"AIFF" | b"AIFC")) => true,
        _ => return Err("not a WAV or AIFF file".to_string()),
    };
    let mut rest = bytes.get(12..).unwrap_or_default();
    let mut format: Option<(u16, u32, Encoding)> = None;
    let mut data: Option<&[u8]> = None;
    while let Some((head, tail)) = rest.split_first_chunk::<8>() {
        let id = [head[0], head[1], head[2], head[3]];
        let size = [head[4], head[5], head[6], head[7]];
        let size = (if aiff { u32::from_be_bytes(size) } else { u32::from_le_bytes(size) }) as usize;
        // A truncated final chunk keeps what is present.
        let body = tail.get(..size).unwrap_or(tail);
        rest = tail.get(size.saturating_add(size & 1)..).unwrap_or_default();
        match (aiff, &id) {
            (false, b"fmt ") => format = Some(wav_format(body)?),
            (false, b"data") => data = Some(body),
            (true, b"COMM") => format = Some(aiff_format(body)?),
            (true, b"SSND") => {
                let offset = body.first_chunk::<4>().map_or(0, |o| u32::from_be_bytes(*o) as usize);
                data = body.get(offset.saturating_add(8)..);
            }
            _ => {}
        }
    }
    let (channels, sample_rate, encoding) = format.ok_or("audio file has no format chunk")?;
    let data = data.ok_or("audio file has no sample data")?;
    if channels == 0 || sample_rate == 0 {
        return Err("audio file declares zero channels or sample rate".to_string());
    }
    let samples = match encoding {
        Encoding::Unsigned8 => data.iter().map(|&b| (f32::from(b) - 128.0) / 128.0).collect(),
        Encoding::Int { bytes, big_endian } => data
            .chunks_exact(bytes)
            .map(|c| {
                // Left-align into 32 bits so the sign bit lands in place for every width.
                let mut wide = [0u8; 4];
                if big_endian {
                    wide.iter_mut().zip(c).for_each(|(w, &b)| *w = b);
                    i32::from_be_bytes(wide) as f32 / 2_147_483_648.0
                } else {
                    wide.iter_mut().rev().zip(c.iter().rev()).for_each(|(w, &b)| *w = b);
                    i32::from_le_bytes(wide) as f32 / 2_147_483_648.0
                }
            })
            .collect(),
        Encoding::Float32 { big_endian } => data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| if big_endian { f32::from_be_bytes(c) } else { f32::from_le_bytes(c) })
            .collect(),
    };
    Ok(AudioClip { sample_rate, channels, samples })
}

fn wav_format(body: &[u8]) -> Result<(u16, u32, Encoding), String> {
    let u16_at = |i: usize| body.get(i..i + 2).and_then(|s| <[u8; 2]>::try_from(s).ok()).map(u16::from_le_bytes);
    let (Some(mut tag), Some(channels), Some(lo), Some(hi), Some(bits)) =
        (u16_at(0), u16_at(2), u16_at(4), u16_at(6), u16_at(14))
    else {
        return Err("WAV fmt chunk too short".to_string());
    };
    if tag == 0xfffe {
        tag = u16_at(24).ok_or("WAV extensible fmt chunk too short")?;
    }
    let encoding = match (tag, bits) {
        (1, 8) => Encoding::Unsigned8,
        (1, 16 | 24 | 32) => Encoding::Int { bytes: usize::from(bits / 8), big_endian: false },
        (3, 32) => Encoding::Float32 { big_endian: false },
        _ => return Err(format!("unsupported WAV format {tag} with {bits} bits")),
    };
    Ok((channels, u32::from(lo) | (u32::from(hi) << 16), encoding))
}

fn aiff_format(body: &[u8]) -> Result<(u16, u32, Encoding), String> {
    let Some(head) = body.first_chunk::<18>() else {
        return Err("AIFF COMM chunk too short".to_string());
    };
    let channels = u16::from_be_bytes([head[0], head[1]]);
    let bits = u16::from_be_bytes([head[6], head[7]]);
    let exponent = i32::from(u16::from_be_bytes([head[8], head[9]]) & 0x7fff) - 16383;
    let mantissa = u64::from_be_bytes([head[10], head[11], head[12], head[13], head[14], head[15], head[16], head[17]]);
    let rate = (mantissa as f64 * 2f64.powi(exponent - 63)).round() as u32;
    let int = |big_endian| match bits {
        8 | 16 | 24 | 32 => Ok(Encoding::Int { bytes: usize::from(bits / 8), big_endian }),
        _ => Err(format!("unsupported AIFF bit depth {bits}")),
    };
    let encoding = match body.get(18..22) {
        Some(b"sowt") => int(false)?,
        Some(b"fl32" | b"FL32") => Encoding::Float32 { big_endian: true },
        None | Some(b"NONE" | b"twos") => int(true)?,
        Some(other) => return Err(format!("unsupported AIFC compression {}", String::from_utf8_lossy(other))),
    };
    Ok((channels, rate, encoding))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rattlefx_engine::model::{FootageItem, FootageKind, FrameRate};

    const SR: u32 = 8_000;

    fn project(clip: AudioClip) -> (Project, u64, u64) {
        let mut p = Project::new("t");
        let footage = p.alloc_uid();
        let mut item = FootageItem::new(footage, "a", "", FootageKind::Audio);
        item.cached_audio = Some(clip);
        p.add_item(ProjectItem::Footage(item));
        let comp_id = p.alloc_uid();
        let mut comp = Comp::new(comp_id, "c", 16, 16, FrameRate::from_f64(30.0), 4.0);
        let uid = p.alloc_uid();
        comp.layers.push(Layer::new_footage(uid, "a", footage, 16, 16, 4.0));
        p.add_item(ProjectItem::Comp(comp));
        (p, comp_id, footage)
    }

    fn constant(value: f32) -> AudioClip {
        AudioClip { sample_rate: SR, channels: 1, samples: vec![value; SR as usize] }
    }

    fn layer(p: &mut Project, comp: u64) -> &mut Layer {
        &mut p.comp_by_id_mut(comp).expect("comp").layers[0]
    }

    fn left(mix: &AudioMix, t: f64) -> f32 {
        mix.samples[(t * f64::from(mix.sample_rate)).round() as usize * 2]
    }

    #[test]
    fn sine_with_in_point_offset_and_gain_envelope() {
        let samples = (0..SR * 2).map(|i| (std::f32::consts::TAU * 100.0 * i as f32 / SR as f32).sin() * 0.5).collect();
        let (mut p, comp, _) = project(AudioClip { sample_rate: SR, channels: 1, samples });
        let l = layer(&mut p, comp);
        l.start_time = 0.5;
        l.in_point = 1.0;
        l.audio_levels.add_keyframe(1.0, PropValue::Vec2([volume_to_db(0.5); 2]));
        l.audio_levels.add_keyframe(2.0, PropValue::Vec2([0.0; 2]));
        let mix = mix_comp_audio(&p, comp, 0.0, 2.5, SR).expect("audible");
        assert_eq!(mix.samples.len(), 40_000);
        assert_eq!(left(&mix, 0.9), 0.0);
        // Source time 0.5025 s is a positive sine peak; level starts at -6.02 dB.
        assert!((left(&mix, 1.0025) - 0.25).abs() < 0.005);
        assert!((left(&mix, 2.0025) - 0.5).abs() < 0.005);
        assert_eq!(mix.samples[2 * 8_020], mix.samples[2 * 8_020 + 1]);
    }

    #[test]
    fn resamples_to_the_requested_rate() {
        let (p, comp, _) = project(AudioClip { sample_rate: 4, channels: 1, samples: vec![0.0, 0.4, 0.8, 0.0] });
        let mix = mix_comp_audio(&p, comp, 0.0, 1.0, 8).expect("audible");
        assert!((left(&mix, 0.125) - 0.2).abs() < 1e-6);
        assert!((left(&mix, 0.375) - 0.6).abs() < 1e-6);
    }

    #[test]
    fn precomp_audio_is_offset_summed_and_clamped() {
        let (mut p, inner, footage) = project(constant(0.8));
        let outer = p.alloc_uid();
        let mut comp = Comp::new(outer, "o", 16, 16, FrameRate::from_f64(30.0), 4.0);
        let mut pre = Layer::new_precomp(p.alloc_uid(), "p", inner, 16, 16, 4.0);
        pre.start_time = 1.0;
        comp.layers.push(pre);
        let mut direct = Layer::new_footage(p.alloc_uid(), "d", footage, 16, 16, 4.0);
        direct.start_time = 1.5;
        comp.layers.push(direct);
        p.add_item(ProjectItem::Comp(comp));
        let mix = mix_comp_audio(&p, outer, 0.0, 3.0, SR).expect("audible");
        assert_eq!(left(&mix, 0.5), 0.0);
        assert!((left(&mix, 1.25) - 0.8).abs() < 1e-4);
        assert_eq!(left(&mix, 1.75), 1.0);
        assert!((left(&mix, 2.25) - 0.8).abs() < 1e-4);
    }

    #[test]
    fn disabled_or_muted_layers_yield_none() {
        let (mut p, comp, _) = project(constant(0.5));
        layer(&mut p, comp).audio_levels.value = PropValue::Vec2([-96.0; 2]);
        assert_eq!(mix_comp_audio(&p, comp, 0.0, 1.0, SR), None);
        layer(&mut p, comp).audio_levels.value = PropValue::Vec2([0.0; 2]);
        layer(&mut p, comp).audio_enabled = false;
        assert_eq!(mix_comp_audio(&p, comp, 0.0, 1.0, SR), None);
    }

    #[test]
    fn decodes_signed_32_and_24_bit_wav() {
        let wav = |bits: u16, data: &[u8]| {
            let mut b = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\0\0\0\0\0\0".to_vec();
            b.extend_from_slice(&bits.to_le_bytes());
            b.extend_from_slice(b"data");
            b.extend_from_slice(&(data.len() as u32).to_le_bytes());
            b.extend_from_slice(data);
            b
        };
        let clip = decode_pcm(&wav(32, &(-1_073_741_824i32).to_le_bytes())).expect("32-bit");
        assert_eq!((clip.sample_rate, clip.samples), (8_000, vec![-0.5]));
        assert_eq!(decode_pcm(&wav(24, &[0, 0, 0x40])).expect("24-bit").samples, vec![0.5]);
        assert!(decode_pcm(b"RIFF\0\0\0\0WAVE").is_err());
    }
}
