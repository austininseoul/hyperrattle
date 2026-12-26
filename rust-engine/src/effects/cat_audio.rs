//! Audio effects (13 built-in 32-bit float HDR DSP audio processors: `ec.audio.*`).

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

use crate::effects::types::{
    EffectContext, EffectParamSpec, EffectSpec, param_bool, param_f64, param_i32,
};
use crate::model::{AudioClip, ImageF32, PropValue};

const CAT: &str = "Audio";

fn make_spec(id: &str, name: &str, params: Vec<EffectParamSpec>) -> EffectSpec {
    EffectSpec {
        id: id.to_string(),
        name: name.to_string(),
        category: CAT.to_string(),
        ae_supports_gpu: false,
        gpu_accelerated: crate::effects::types::effect_is_gpu_accelerated(id),
        supports_32bpc: true,
        is_audio: true,
        params,
    }
}

/// Returns all 13 Audio effect specifications.
pub fn specs() -> Vec<EffectSpec> {
    vec![
        make_spec(
            "ec.audio.backwards",
            "Backwards",
            vec![EffectParamSpec::checkbox("swap_channels", "Swap Channels", false)],
        ),
        make_spec(
            "ec.audio.basstreble",
            "Bass & Treble",
            vec![
                EffectParamSpec::slider("bass", "Bass", 0.0, -100.0, 100.0, "%"),
                EffectParamSpec::slider("treble", "Treble", 0.0, -100.0, 100.0, "%"),
            ],
        ),
        make_spec(
            "ec.audio.compressor",
            "Compressor",
            vec![
                EffectParamSpec::slider("threshold", "Threshold", -18.0, -60.0, 0.0, "dB"),
                EffectParamSpec::slider("ratio", "Ratio", 4.0, 1.0, 20.0, ":1"),
                EffectParamSpec::slider("attack", "Attack", 10.0, 0.1, 500.0, "ms"),
                EffectParamSpec::slider("release", "Release", 120.0, 5.0, 2000.0, "ms"),
                EffectParamSpec::slider("knee", "Knee", 6.0, 0.0, 24.0, "dB"),
                EffectParamSpec::slider("makeup_gain", "Makeup Gain", 0.0, -24.0, 36.0, "dB"),
                EffectParamSpec::slider("mix", "Mix", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("auto_makeup", "Auto Makeup", false),
            ],
        ),
        make_spec(
            "ec.audio.delay",
            "Delay",
            vec![
                EffectParamSpec::slider("delay_time", "Delay Time", 250.0, 1.0, 2000.0, "ms"),
                EffectParamSpec::slider("delay_amount", "Delay Amount", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("feedback", "Delay Feedback", 35.0, 0.0, 99.0, "%"),
                EffectParamSpec::slider("dry_out", "Dry Out", 100.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("wet_out", "Wet Out", 50.0, 0.0, 100.0, "%"),
            ],
        ),
        make_spec(
            "ec.audio.distortion",
            "Distortion",
            vec![
                EffectParamSpec::popup("mode", "Mode", 0, &["Soft Clip", "Hard Clip", "Foldback", "Bitcrush"]),
                EffectParamSpec::slider("drive", "Drive", 12.0, 0.0, 48.0, "dB"),
                EffectParamSpec::slider("tone", "Tone", 8000.0, 200.0, 20000.0, "Hz"),
                EffectParamSpec::slider("asymmetry", "Asymmetry", 0.0, -1.0, 1.0, ""),
                EffectParamSpec::slider("bit_depth", "Bit Depth", 16.0, 2.0, 24.0, "bit"),
                EffectParamSpec::slider("output_gain", "Output Gain", 0.0, -24.0, 24.0, "dB"),
                EffectParamSpec::slider("mix", "Mix", 100.0, 0.0, 100.0, "%"),
            ],
        ),
        make_spec(
            "ec.audio.flangechorus",
            "Flange & Chorus",
            vec![
                EffectParamSpec::slider("voice_separation", "Voice Separation Time", 8.0, 0.5, 50.0, "ms"),
                EffectParamSpec::slider("voices", "Voices", 2.0, 1.0, 6.0, ""),
                EffectParamSpec::slider("modulation_rate", "Modulation Rate", 0.5, 0.05, 10.0, "Hz"),
                EffectParamSpec::slider("modulation_depth", "Modulation Depth", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("feedback", "Feedback", 25.0, -95.0, 95.0, "%"),
                EffectParamSpec::slider("voice_phase_change", "Voice Phase Change", 90.0, 0.0, 360.0, "deg"),
                EffectParamSpec::checkbox("invert_phase", "Invert Phase", false),
                EffectParamSpec::slider("dry_out", "Dry Out", 70.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("wet_out", "Wet Out", 50.0, 0.0, 100.0, "%"),
            ],
        ),
        make_spec(
            "ec.audio.gate",
            "Gate",
            vec![
                EffectParamSpec::slider("threshold", "Threshold", -40.0, -90.0, 0.0, "dB"),
                EffectParamSpec::slider("attack", "Attack", 2.0, 0.1, 200.0, "ms"),
                EffectParamSpec::slider("release", "Release", 80.0, 5.0, 2000.0, "ms"),
                EffectParamSpec::slider("floor", "Floor Attenuation", -60.0, -120.0, 0.0, "dB"),
            ],
        ),
        make_spec(
            "ec.audio.highlowpass",
            "High-Low Pass",
            vec![
                EffectParamSpec::popup("filter_options", "Filter Options", 0, &["High Pass", "Low Pass", "Band Pass", "Notch"]),
                EffectParamSpec::slider("cutoff_frequency", "Cutoff Frequency", 1000.0, 20.0, 20000.0, "Hz"),
                EffectParamSpec::slider("dry_out", "Dry Out", 0.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("wet_out", "Wet Out", 100.0, 0.0, 100.0, "%"),
            ],
        ),
        make_spec(
            "ec.audio.modulator",
            "Modulator",
            vec![
                EffectParamSpec::popup("modulation_type", "Modulation Type", 0, &["Sine", "Triangle"]),
                EffectParamSpec::slider("modulation_frequency", "Modulation Frequency", 5.0, 0.1, 2000.0, "Hz"),
                EffectParamSpec::slider("modulation_depth", "Modulation Depth", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("amplitude_modulation", "Amplitude Modulation", 50.0, 0.0, 100.0, "%"),
            ],
        ),
        make_spec(
            "ec.audio.parametriceq",
            "Parametric EQ",
            vec![
                EffectParamSpec::checkbox("band1_enabled", "Band 1 Enabled", true),
                EffectParamSpec::slider("band1_freq", "Band 1 Frequency", 100.0, 20.0, 20000.0, "Hz"),
                EffectParamSpec::slider("band1_bw", "Band 1 Bandwidth", 1.0, 0.1, 4.0, "oct"),
                EffectParamSpec::slider("band1_gain", "Band 1 Boost/Cut", 0.0, -24.0, 24.0, "dB"),
                EffectParamSpec::checkbox("band2_enabled", "Band 2 Enabled", true),
                EffectParamSpec::slider("band2_freq", "Band 2 Frequency", 1000.0, 20.0, 20000.0, "Hz"),
                EffectParamSpec::slider("band2_bw", "Band 2 Bandwidth", 1.0, 0.1, 4.0, "oct"),
                EffectParamSpec::slider("band2_gain", "Band 2 Boost/Cut", 0.0, -24.0, 24.0, "dB"),
                EffectParamSpec::checkbox("band3_enabled", "Band 3 Enabled", true),
                EffectParamSpec::slider("band3_freq", "Band 3 Frequency", 8000.0, 20.0, 20000.0, "Hz"),
                EffectParamSpec::slider("band3_bw", "Band 3 Bandwidth", 1.0, 0.1, 4.0, "oct"),
                EffectParamSpec::slider("band3_gain", "Band 3 Boost/Cut", 0.0, -24.0, 24.0, "dB"),
            ],
        ),
        make_spec(
            "ec.audio.reverb",
            "Reverb",
            vec![
                EffectParamSpec::slider("reverb_time", "Reverb Time", 1200.0, 50.0, 10000.0, "ms"),
                EffectParamSpec::slider("diffusion", "Diffusion", 70.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("decay", "Decay", 50.0, 0.0, 99.0, "%"),
                EffectParamSpec::slider("brightness", "Brightness", 65.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("dry_out", "Dry Out", 80.0, 0.0, 100.0, "%"),
                EffectParamSpec::slider("wet_out", "Wet Out", 35.0, 0.0, 100.0, "%"),
            ],
        ),
        make_spec(
            "ec.audio.stereomixer",
            "Stereo Mixer",
            vec![
                EffectParamSpec::slider("left_level", "Left Level", 100.0, 0.0, 200.0, "%"),
                EffectParamSpec::slider("right_level", "Right Level", 100.0, 0.0, 200.0, "%"),
                EffectParamSpec::slider("left_pan", "Left Pan", -100.0, -100.0, 100.0, "%"),
                EffectParamSpec::slider("right_pan", "Right Pan", 100.0, -100.0, 100.0, "%"),
                EffectParamSpec::checkbox("invert_phase", "Invert Phase", false),
            ],
        ),
        make_spec(
            "ec.audio.tone",
            "Tone",
            vec![
                EffectParamSpec::popup("waveform", "Waveform Options", 0, &["Sine", "Square", "Triangle", "Sawtooth", "Noise"]),
                EffectParamSpec::slider("frequency_1", "Frequency 1", 440.0, 0.0, 20000.0, "Hz"),
                EffectParamSpec::slider("frequency_2", "Frequency 2", 0.0, 0.0, 20000.0, "Hz"),
                EffectParamSpec::slider("frequency_3", "Frequency 3", 0.0, 0.0, 20000.0, "Hz"),
                EffectParamSpec::slider("frequency_4", "Frequency 4", 0.0, 0.0, 20000.0, "Hz"),
                EffectParamSpec::slider("level", "Level", 50.0, 0.0, 100.0, "%"),
                EffectParamSpec::checkbox("blend_with_original", "Blend With Original", false),
            ],
        ),
    ]
}

/// Visual pipeline entry point for audio effects (audio effects do not alter video pixels).
pub fn apply(
    effect_id: &str,
    _params: &HashMap<String, PropValue>,
    input: &ImageF32,
    _ctx: &EffectContext<'_>,
) -> Option<ImageF32> {
    match effect_id {
        "ec.audio.backwards"
        | "ec.audio.basstreble"
        | "ec.audio.compressor"
        | "ec.audio.delay"
        | "ec.audio.distortion"
        | "ec.audio.flangechorus"
        | "ec.audio.gate"
        | "ec.audio.highlowpass"
        | "ec.audio.modulator"
        | "ec.audio.parametriceq"
        | "ec.audio.reverb"
        | "ec.audio.stereomixer"
        | "ec.audio.tone" => Some(input.clone()),
        _ => None,
    }
}

/// Applies one of the 13 Audio DSP effects to a 32-bit float interleaved [`AudioClip`].
pub fn apply_audio(
    effect_id: &str,
    params: &HashMap<String, PropValue>,
    input: &AudioClip,
    time: f64,
) -> Option<AudioClip> {
    if input.channels == 0 || input.sample_rate == 0 || input.samples.is_empty() {
        return match effect_id {
            "ec.audio.backwards"
            | "ec.audio.basstreble"
            | "ec.audio.compressor"
            | "ec.audio.delay"
            | "ec.audio.distortion"
            | "ec.audio.flangechorus"
            | "ec.audio.gate"
            | "ec.audio.highlowpass"
            | "ec.audio.modulator"
            | "ec.audio.parametriceq"
            | "ec.audio.reverb"
            | "ec.audio.stereomixer"
            | "ec.audio.tone" => Some(input.clone()),
            _ => None,
        };
    }

    match effect_id {
        "ec.audio.backwards" => Some(audio_backwards(params, input)),
        "ec.audio.basstreble" => Some(audio_bass_treble(params, input)),
        "ec.audio.compressor" => Some(audio_compressor(params, input)),
        "ec.audio.delay" => Some(audio_delay(params, input)),
        "ec.audio.distortion" => Some(audio_distortion(params, input)),
        "ec.audio.flangechorus" => Some(audio_flange_chorus(params, input, time)),
        "ec.audio.gate" => Some(audio_gate(params, input)),
        "ec.audio.highlowpass" => Some(audio_high_low_pass(params, input)),
        "ec.audio.modulator" => Some(audio_modulator(params, input, time)),
        "ec.audio.parametriceq" => Some(audio_parametric_eq(params, input)),
        "ec.audio.reverb" => Some(audio_reverb(params, input)),
        "ec.audio.stereomixer" => Some(audio_stereo_mixer(params, input)),
        "ec.audio.tone" => Some(audio_tone(params, input, time)),
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn from_coeffs(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        let inv = if a0.abs() > 1e-12 { 1.0 / a0 } else { 1.0 };
        Self {
            b0: b0 * inv,
            b1: b1 * inv,
            b2: b2 * inv,
            a1: a1 * inv,
            a2: a2 * inv,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn safe_freq(sr: f64, freq: f64) -> (f64, f64) {
        let sr = if sr.is_finite() && sr >= 1.0 { sr } else { 48_000.0 };
        let hi = (sr * 0.45).max(0.1);
        let lo = 10.0_f64.min(hi);
        let f = if freq.is_finite() { freq.clamp(lo, hi) } else { lo };
        (sr, f)
    }

    fn low_shelf(sr: f64, freq: f64, gain_db: f64, q: f64) -> Self {
        let (sr, f) = Self::safe_freq(sr, freq);
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = TAU * f / sr;
        let cos_w = w0.cos();
        let sin_w = w0.sin();
        let alpha = sin_w / (2.0 * q.max(0.1));
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let b0 = a * ((a + 1.0) - (a - 1.0) * cos_w + two_sqrt_a_alpha);
        let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w);
        let b2 = a * ((a + 1.0) - (a - 1.0) * cos_w - two_sqrt_a_alpha);
        let a0 = (a + 1.0) + (a - 1.0) * cos_w + two_sqrt_a_alpha;
        let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos_w);
        let a2 = (a + 1.0) + (a - 1.0) * cos_w - two_sqrt_a_alpha;
        Self::from_coeffs(b0, b1, b2, a0, a1, a2)
    }

    fn high_shelf(sr: f64, freq: f64, gain_db: f64, q: f64) -> Self {
        let (sr, f) = Self::safe_freq(sr, freq);
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = TAU * f / sr;
        let cos_w = w0.cos();
        let sin_w = w0.sin();
        let alpha = sin_w / (2.0 * q.max(0.1));
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let b0 = a * ((a + 1.0) + (a - 1.0) * cos_w + two_sqrt_a_alpha);
        let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w);
        let b2 = a * ((a + 1.0) + (a - 1.0) * cos_w - two_sqrt_a_alpha);
        let a0 = (a + 1.0) - (a - 1.0) * cos_w + two_sqrt_a_alpha;
        let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos_w);
        let a2 = (a + 1.0) - (a - 1.0) * cos_w - two_sqrt_a_alpha;
        Self::from_coeffs(b0, b1, b2, a0, a1, a2)
    }

    fn peaking(sr: f64, freq: f64, bw_oct: f64, gain_db: f64) -> Self {
        let (sr, f) = Self::safe_freq(sr, freq);
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = TAU * f / sr;
        let cos_w = w0.cos();
        let sin_w = w0.sin();
        let q = (1.0 / (2.0 * (2.0_f64.ln() / 2.0 * bw_oct.max(0.05) * w0 / sin_w.max(1e-6)).sinh())).max(0.1);
        let alpha = sin_w / (2.0 * q);
        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w;
        let a2 = 1.0 - alpha / a;
        Self::from_coeffs(b0, b1, b2, a0, a1, a2)
    }

    fn low_pass(sr: f64, freq: f64, q: f64) -> Self {
        let (sr, f) = Self::safe_freq(sr, freq);
        let w0 = TAU * f / sr;
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));
        let b0 = (1.0 - cos_w) * 0.5;
        let b1 = 1.0 - cos_w;
        let b2 = (1.0 - cos_w) * 0.5;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * cos_w;
        let a2 = 1.0 - alpha;
        Self::from_coeffs(b0, b1, b2, a0, a1, a2)
    }

    fn high_pass(sr: f64, freq: f64, q: f64) -> Self {
        let (sr, f) = Self::safe_freq(sr, freq);
        let w0 = TAU * f / sr;
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));
        let b0 = (1.0 + cos_w) * 0.5;
        let b1 = -(1.0 + cos_w);
        let b2 = (1.0 + cos_w) * 0.5;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * cos_w;
        let a2 = 1.0 - alpha;
        Self::from_coeffs(b0, b1, b2, a0, a1, a2)
    }

    fn band_pass(sr: f64, freq: f64, q: f64) -> Self {
        let (sr, f) = Self::safe_freq(sr, freq);
        let w0 = TAU * f / sr;
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));
        Self::from_coeffs(alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cos_w, 1.0 - alpha)
    }

    fn notch(sr: f64, freq: f64, q: f64) -> Self {
        let (sr, f) = Self::safe_freq(sr, freq);
        let w0 = TAU * f / sr;
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));
        Self::from_coeffs(1.0, -2.0 * cos_w, 1.0, 1.0 + alpha, -2.0 * cos_w, 1.0 - alpha)
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

#[inline]
fn db_to_lin(db: f64) -> f64 {
    10.0_f64.powf(db / 20.0)
}

#[inline]
fn lin_to_db(lin: f64) -> f64 {
    20.0 * lin.max(1e-12).log10()
}

fn audio_backwards(params: &HashMap<String, PropValue>, input: &AudioClip) -> AudioClip {
    let swap = param_bool(params, "swap_channels", false);
    let ch = input.channels as usize;
    let frames = input.frame_count();
    let mut out = vec![0.0_f32; input.samples.len()];
    for f in 0..frames {
        let src_f = frames - 1 - f;
        for c in 0..ch {
            let dst_c = if swap && ch >= 2 { (ch - 1) - c } else { c };
            out[f * ch + dst_c] = input.samples[src_f * ch + c];
        }
    }
    AudioClip { sample_rate: input.sample_rate, channels: input.channels, samples: out }
}

fn audio_bass_treble(params: &HashMap<String, PropValue>, input: &AudioClip) -> AudioClip {
    let bass_db = (param_f64(params, "bass", 0.0) / 100.0) * 18.0;
    let treble_db = (param_f64(params, "treble", 0.0) / 100.0) * 18.0;
    let sr = input.sample_rate as f64;
    let ch = input.channels as usize;
    let frames = input.frame_count();

    let mut lows = vec![Biquad::low_shelf(sr, 200.0, bass_db, 0.707); ch];
    let mut highs = vec![Biquad::high_shelf(sr, 4000.0, treble_db, 0.707); ch];
    let mut out = vec![0.0_f32; input.samples.len()];

    for f in 0..frames {
        for c in 0..ch {
            let idx = f * ch + c;
            let x = input.samples[idx] as f64;
            let y = highs[c].process(lows[c].process(x));
            out[idx] = y as f32;
        }
    }
    AudioClip { sample_rate: input.sample_rate, channels: input.channels, samples: out }
}

fn audio_compressor(params: &HashMap<String, PropValue>, input: &AudioClip) -> AudioClip {
    let threshold = param_f64(params, "threshold", -18.0);
    let ratio = param_f64(params, "ratio", 4.0).max(1.0);
    let attack_ms = param_f64(params, "attack", 10.0).max(0.05);
    let release_ms = param_f64(params, "release", 120.0).max(1.0);
    let knee = param_f64(params, "knee", 6.0).max(0.0);
    let auto_makeup = param_bool(params, "auto_makeup", false);
    let makeup_db = param_f64(params, "makeup_gain", 0.0)
        + if auto_makeup { -threshold * (1.0 - 1.0 / ratio) * 0.5 } else { 0.0 };
    let mix = (param_f64(params, "mix", 100.0) / 100.0).clamp(0.0, 1.0);

    let sr = input.sample_rate as f64;
    let ch = input.channels as usize;
    let frames = input.frame_count();
    let atk_coeff = (-1.0 / (attack_ms * 0.001 * sr)).exp();
    let rel_coeff = (-1.0 / (release_ms * 0.001 * sr)).exp();
    let makeup_lin = db_to_lin(makeup_db);

    let mut env = 0.0_f64;
    let mut out = vec![0.0_f32; input.samples.len()];

    for f in 0..frames {
        let mut peak = 0.0_f64;
        for c in 0..ch {
            peak = peak.max((input.samples[f * ch + c] as f64).abs());
        }
        let coeff = if peak > env { atk_coeff } else { rel_coeff };
        env = coeff * env + (1.0 - coeff) * peak;

        let env_db = lin_to_db(env);
        let over = env_db - threshold;
        let gr_db = if knee > 0.0 && over > -knee * 0.5 && over < knee * 0.5 {
            let x = over + knee * 0.5;
            (1.0 / ratio - 1.0) * (x * x) / (2.0 * knee)
        } else if over > 0.0 {
            (1.0 / ratio - 1.0) * over
        } else {
            0.0
        };
        let gain = db_to_lin(gr_db) * makeup_lin;

        for c in 0..ch {
            let idx = f * ch + c;
            let dry = input.samples[idx] as f64;
            let wet = dry * gain;
            out[idx] = (dry * (1.0 - mix) + wet * mix) as f32;
        }
    }
    AudioClip { sample_rate: input.sample_rate, channels: input.channels, samples: out }
}

fn audio_delay(params: &HashMap<String, PropValue>, input: &AudioClip) -> AudioClip {
    let delay_ms = param_f64(params, "delay_time", 250.0).clamp(0.5, 5000.0);
    let delay_amt = (param_f64(params, "delay_amount", 50.0) / 100.0).clamp(0.0, 2.0);
    let feedback = (param_f64(params, "feedback", 35.0) / 100.0).clamp(-0.98, 0.98);
    let dry_out = param_f64(params, "dry_out", 100.0) / 100.0;
    let wet_out = param_f64(params, "wet_out", 50.0) / 100.0;

    let sr = input.sample_rate as f64;
    let ch = input.channels as usize;
    let frames = input.frame_count();
    let delay_samples = ((delay_ms * 0.001 * sr).round() as usize).max(1);

    let mut bufs = vec![vec![0.0_f64; delay_samples]; ch];
    let mut write_pos = 0_usize;
    let mut out = vec![0.0_f32; input.samples.len()];

    for f in 0..frames {
        for c in 0..ch {
            let idx = f * ch + c;
            let dry = input.samples[idx] as f64;
            let delayed = bufs[c][write_pos];
            bufs[c][write_pos] = dry + delayed * feedback;
            out[idx] = (dry * dry_out + delayed * delay_amt * wet_out) as f32;
        }
        write_pos = (write_pos + 1) % delay_samples;
    }
    AudioClip { sample_rate: input.sample_rate, channels: input.channels, samples: out }
}

fn audio_distortion(params: &HashMap<String, PropValue>, input: &AudioClip) -> AudioClip {
    let mode = param_i32(params, "mode", 0);
    let drive_lin = db_to_lin(param_f64(params, "drive", 12.0));
    let tone_hz = param_f64(params, "tone", 8000.0);
    let asym = param_f64(params, "asymmetry", 0.0).clamp(-1.0, 1.0);
    let bit_depth = param_f64(params, "bit_depth", 16.0).clamp(2.0, 24.0);
    let out_gain = db_to_lin(param_f64(params, "output_gain", 0.0));
    let mix = (param_f64(params, "mix", 100.0) / 100.0).clamp(0.0, 1.0);

    let sr = input.sample_rate as f64;
    let ch = input.channels as usize;
    let frames = input.frame_count();
    let mut lp = vec![Biquad::low_pass(sr, tone_hz, 0.707); ch];
    let quant_steps = 2.0_f64.powf(bit_depth - 1.0);
    let mut out = vec![0.0_f32; input.samples.len()];

    for f in 0..frames {
        for c in 0..ch {
            let idx = f * ch + c;
            let dry = input.samples[idx] as f64;
            let x = dry * drive_lin + asym * 0.25;
            let shaped = match mode {
                1 => x.clamp(-1.0, 1.0),
                2 => {
                    // Triangle wavefolder
                    let t = (x + 1.0).rem_euclid(4.0);
                    if t <= 2.0 { t - 1.0 } else { 3.0 - t }
                }
                3 => (x.clamp(-1.0, 1.0) * quant_steps).round() / quant_steps,
                _ => x.tanh(),
            };
            let wet = lp[c].process(shaped) * out_gain;
            out[idx] = (dry * (1.0 - mix) + wet * mix) as f32;
        }
    }
    AudioClip { sample_rate: input.sample_rate, channels: input.channels, samples: out }
}

fn audio_flange_chorus(params: &HashMap<String, PropValue>, input: &AudioClip, time: f64) -> AudioClip {
    let sep_ms = param_f64(params, "voice_separation", 8.0).clamp(0.5, 50.0);
    let voices = param_f64(params, "voices", 2.0).round().clamp(1.0, 6.0) as usize;
    let rate = param_f64(params, "modulation_rate", 0.5).clamp(0.01, 20.0);
    let depth = (param_f64(params, "modulation_depth", 50.0) / 100.0).clamp(0.0, 1.0);
    let feedback = (param_f64(params, "feedback", 25.0) / 100.0).clamp(-0.95, 0.95);
    let phase_step = param_f64(params, "voice_phase_change", 90.0).to_radians();
    let invert = param_bool(params, "invert_phase", false);
    let dry_out = param_f64(params, "dry_out", 70.0) / 100.0;
    let wet_out = param_f64(params, "wet_out", 50.0) / 100.0;

    let sr = input.sample_rate as f64;
    let ch = input.channels as usize;
    let frames = input.frame_count();
    let max_delay = ((sep_ms * 2.5 * 0.001 * sr).ceil() as usize).max(16) + 4;
    let mut ring = vec![vec![0.0_f64; max_delay]; ch];
    let mut wpos = 0_usize;
    let mut out = vec![0.0_f32; input.samples.len()];
    let sign = if invert { -1.0 } else { 1.0 };

    for f in 0..frames {
        let t = time + f as f64 / sr;
        for c in 0..ch {
            let idx = f * ch + c;
            let dry = input.samples[idx] as f64;
            let mut wet_sum = 0.0_f64;
            for v in 0..voices {
                let lfo = 0.5 + 0.5 * (TAU * rate * t + phase_step * (v as f64 + c as f64 * 0.5)).sin();
                let d_ms = sep_ms * (0.2 + 0.8 * depth * lfo);
                let d_samp = (d_ms * 0.001 * sr).clamp(1.0, (max_delay - 2) as f64);
                let rpos = (wpos as f64 - d_samp).rem_euclid(max_delay as f64);
                let i0 = rpos.floor() as usize % max_delay;
                let i1 = (i0 + 1) % max_delay;
                let frac = rpos - rpos.floor();
                let s = ring[c][i0] * (1.0 - frac) + ring[c][i1] * frac;
                wet_sum += s;
            }
            let wet = (wet_sum / voices as f64) * sign;
            ring[c][wpos] = dry + wet * feedback;
            out[idx] = (dry * dry_out + wet * wet_out) as f32;
        }
        wpos = (wpos + 1) % max_delay;
    }
    AudioClip { sample_rate: input.sample_rate, channels: input.channels, samples: out }
}

fn audio_gate(params: &HashMap<String, PropValue>, input: &AudioClip) -> AudioClip {
    let threshold = param_f64(params, "threshold", -40.0);
    let attack_ms = param_f64(params, "attack", 2.0).max(0.05);
    let release_ms = param_f64(params, "release", 80.0).max(1.0);
    let floor_lin = db_to_lin(param_f64(params, "floor", -60.0));

    let sr = input.sample_rate as f64;
    let ch = input.channels as usize;
    let frames = input.frame_count();
    let atk = (-1.0 / (attack_ms * 0.001 * sr)).exp();
    let rel = (-1.0 / (release_ms * 0.001 * sr)).exp();

    let mut env = 0.0_f64;
    let mut gain = floor_lin;
    let mut out = vec![0.0_f32; input.samples.len()];

    for f in 0..frames {
        let mut peak = 0.0_f64;
        for c in 0..ch {
            peak = peak.max((input.samples[f * ch + c] as f64).abs());
        }
        env = if peak > env {
            atk * env + (1.0 - atk) * peak
        } else {
            rel * env + (1.0 - rel) * peak
        };
        let target = if lin_to_db(env) >= threshold { 1.0 } else { floor_lin };
        let g_coeff = if target > gain { atk } else { rel };
        gain = g_coeff * gain + (1.0 - g_coeff) * target;

        for c in 0..ch {
            let idx = f * ch + c;
            out[idx] = (input.samples[idx] as f64 * gain) as f32;
        }
    }
    AudioClip { sample_rate: input.sample_rate, channels: input.channels, samples: out }
}

fn audio_high_low_pass(params: &HashMap<String, PropValue>, input: &AudioClip) -> AudioClip {
    let mode = param_i32(params, "filter_options", 0);
    let cutoff = param_f64(params, "cutoff_frequency", 1000.0);
    let dry_out = param_f64(params, "dry_out", 0.0) / 100.0;
    let wet_out = param_f64(params, "wet_out", 100.0) / 100.0;

    let sr = input.sample_rate as f64;
    let ch = input.channels as usize;
    let frames = input.frame_count();
    let mut filters: Vec<Biquad> = (0..ch)
        .map(|_| match mode {
            1 => Biquad::low_pass(sr, cutoff, 0.7071),
            2 => Biquad::band_pass(sr, cutoff, 1.0),
            3 => Biquad::notch(sr, cutoff, 1.0),
            _ => Biquad::high_pass(sr, cutoff, 0.7071),
        })
        .collect();

    let mut out = vec![0.0_f32; input.samples.len()];
    for f in 0..frames {
        for c in 0..ch {
            let idx = f * ch + c;
            let dry = input.samples[idx] as f64;
            let wet = filters[c].process(dry);
            out[idx] = (dry * dry_out + wet * wet_out) as f32;
        }
    }
    AudioClip { sample_rate: input.sample_rate, channels: input.channels, samples: out }
}

fn audio_modulator(params: &HashMap<String, PropValue>, input: &AudioClip, time: f64) -> AudioClip {
    let mod_type = param_i32(params, "modulation_type", 0);
    let freq = param_f64(params, "modulation_frequency", 5.0).max(0.01);
    let fm_depth = (param_f64(params, "modulation_depth", 50.0) / 100.0).clamp(0.0, 1.0);
    let am_depth = (param_f64(params, "amplitude_modulation", 50.0) / 100.0).clamp(0.0, 1.0);

    let sr = input.sample_rate as f64;
    let ch = input.channels as usize;
    let frames = input.frame_count();
    let max_delay = ((0.012 * sr).ceil() as usize).max(16);
    let mut ring = vec![vec![0.0_f64; max_delay]; ch];
    let mut wpos = 0_usize;
    let mut out = vec![0.0_f32; input.samples.len()];

    for f in 0..frames {
        let t = time + f as f64 / sr;
        let phase = (t * freq).fract();
        let lfo = if mod_type == 1 {
            // Triangle in [-1, 1]
            1.0 - 4.0 * (phase - 0.5).abs()
        } else {
            (TAU * phase).sin()
        };
        let am_gain = 1.0 - am_depth * (0.5 - 0.5 * lfo);
        let d_samp = (1.0 + (0.5 + 0.5 * lfo) * fm_depth * (max_delay - 3) as f64)
            .clamp(1.0, (max_delay - 2) as f64);

        for c in 0..ch {
            let idx = f * ch + c;
            let dry = input.samples[idx] as f64;
            ring[c][wpos] = dry;
            let rpos = (wpos as f64 - d_samp).rem_euclid(max_delay as f64);
            let i0 = rpos.floor() as usize % max_delay;
            let i1 = (i0 + 1) % max_delay;
            let frac = rpos - rpos.floor();
            let delayed = ring[c][i0] * (1.0 - frac) + ring[c][i1] * frac;
            let s = if fm_depth > 1e-4 { delayed } else { dry };
            out[idx] = (s * am_gain) as f32;
        }
        wpos = (wpos + 1) % max_delay;
    }
    AudioClip { sample_rate: input.sample_rate, channels: input.channels, samples: out }
}

fn audio_parametric_eq(params: &HashMap<String, PropValue>, input: &AudioClip) -> AudioClip {
    let sr = input.sample_rate as f64;
    let ch = input.channels as usize;
    let frames = input.frame_count();

    let bands = [
        (
            param_bool(params, "band1_enabled", true),
            param_f64(params, "band1_freq", 100.0),
            param_f64(params, "band1_bw", 1.0),
            param_f64(params, "band1_gain", 0.0),
        ),
        (
            param_bool(params, "band2_enabled", true),
            param_f64(params, "band2_freq", 1000.0),
            param_f64(params, "band2_bw", 1.0),
            param_f64(params, "band2_gain", 0.0),
        ),
        (
            param_bool(params, "band3_enabled", true),
            param_f64(params, "band3_freq", 8000.0),
            param_f64(params, "band3_bw", 1.0),
            param_f64(params, "band3_gain", 0.0),
        ),
    ];

    let mut eqs: Vec<Vec<Biquad>> = (0..ch)
        .map(|_| {
            bands
                .iter()
                .filter(|(en, _, _, gain)| *en && gain.abs() > 1e-4)
                .map(|&(_, f, bw, g)| Biquad::peaking(sr, f, bw, g))
                .collect()
        })
        .collect();

    let mut out = vec![0.0_f32; input.samples.len()];
    for f in 0..frames {
        for c in 0..ch {
            let idx = f * ch + c;
            let mut y = input.samples[idx] as f64;
            for flt in &mut eqs[c] {
                y = flt.process(y);
            }
            out[idx] = y as f32;
        }
    }
    AudioClip { sample_rate: input.sample_rate, channels: input.channels, samples: out }
}

fn audio_reverb(params: &HashMap<String, PropValue>, input: &AudioClip) -> AudioClip {
    let reverb_ms = param_f64(params, "reverb_time", 1200.0).clamp(50.0, 10000.0);
    let diffusion = (param_f64(params, "diffusion", 70.0) / 100.0).clamp(0.0, 0.95);
    let decay = (param_f64(params, "decay", 50.0) / 100.0).clamp(0.0, 0.97);
    let brightness = (param_f64(params, "brightness", 65.0) / 100.0).clamp(0.0, 1.0);
    let dry_out = param_f64(params, "dry_out", 80.0) / 100.0;
    let wet_out = param_f64(params, "wet_out", 35.0) / 100.0;

    let sr = input.sample_rate as f64;
    let ch = input.channels as usize;
    let frames = input.frame_count();
    let rt60 = reverb_ms * 0.001;

    // Schroeder 4 parallel comb + 2 series allpass delays (scaled to sample rate)
    let comb_ms = [29.7_f64, 37.1, 41.1, 43.7];
    let ap_ms = [5.0_f64, 1.7];
    let damp = 1.0 - brightness * 0.85;

    let mut comb_bufs: Vec<Vec<Vec<f64>>> = (0..ch)
        .map(|c| {
            comb_ms
                .iter()
                .map(|&ms| {
                    let spread = 1.0 + (c as f64) * 0.023;
                    let len = ((ms * spread * 0.001 * sr).round() as usize).max(8);
                    vec![0.0_f64; len]
                })
                .collect()
        })
        .collect();
    let mut comb_pos = vec![[0_usize; 4]; ch];
    let mut comb_lp = vec![[0.0_f64; 4]; ch];

    let mut ap_bufs: Vec<Vec<Vec<f64>>> = (0..ch)
        .map(|c| {
            ap_ms
                .iter()
                .map(|&ms| {
                    let len = (((ms + c as f64 * 0.37) * 0.001 * sr).round() as usize).max(4);
                    vec![0.0_f64; len]
                })
                .collect()
        })
        .collect();
    let mut ap_pos = vec![[0_usize; 2]; ch];

    let mut comb_gains = [0.0_f64; 4];
    for i in 0..4 {
        let d_sec = comb_ms[i] * 0.001;
        let g_rt = 10.0_f64.powf(-3.0 * d_sec / rt60);
        comb_gains[i] = (g_rt * (0.5 + 0.5 * decay)).clamp(0.0, 0.97);
    }
    let ap_g = 0.5 * diffusion;

    let mut out = vec![0.0_f32; input.samples.len()];
    for f in 0..frames {
        for c in 0..ch {
            let idx = f * ch + c;
            let dry = input.samples[idx] as f64;
            let mut sum = 0.0_f64;
            for k in 0..4 {
                let p = comb_pos[c][k];
                let y = comb_bufs[c][k][p];
                comb_lp[c][k] = y * (1.0 - damp) + comb_lp[c][k] * damp;
                comb_bufs[c][k][p] = dry + comb_lp[c][k] * comb_gains[k];
                comb_pos[c][k] = (p + 1) % comb_bufs[c][k].len();
                sum += y;
            }
            let mut wet = sum * 0.25;
            for k in 0..2 {
                let p = ap_pos[c][k];
                let buf_out = ap_bufs[c][k][p];
                let y = -wet * ap_g + buf_out;
                ap_bufs[c][k][p] = wet + buf_out * ap_g;
                ap_pos[c][k] = (p + 1) % ap_bufs[c][k].len();
                wet = y;
            }
            out[idx] = (dry * dry_out + wet * wet_out) as f32;
        }
    }
    AudioClip { sample_rate: input.sample_rate, channels: input.channels, samples: out }
}

fn audio_stereo_mixer(params: &HashMap<String, PropValue>, input: &AudioClip) -> AudioClip {
    let l_lvl = param_f64(params, "left_level", 100.0) / 100.0;
    let r_lvl = param_f64(params, "right_level", 100.0) / 100.0;
    let l_pan = (param_f64(params, "left_pan", -100.0) / 100.0).clamp(-1.0, 1.0);
    let r_pan = (param_f64(params, "right_pan", 100.0) / 100.0).clamp(-1.0, 1.0);
    let inv = if param_bool(params, "invert_phase", false) { -1.0 } else { 1.0 };

    let ch = input.channels as usize;
    let frames = input.frame_count();
    let mut out = vec![0.0_f32; input.samples.len()];

    // Equal-power pan angles
    let l_ang = (l_pan + 1.0) * 0.25 * PI;
    let r_ang = (r_pan + 1.0) * 0.25 * PI;
    let ll = l_lvl * l_ang.cos() * inv;
    let lr = l_lvl * l_ang.sin() * inv;
    let rl = r_lvl * r_ang.cos() * inv;
    let rr = r_lvl * r_ang.sin() * inv;

    for f in 0..frames {
        if ch == 1 {
            let s = input.samples[f] as f64;
            out[f] = (s * l_lvl * inv) as f32;
        } else {
            let l = input.samples[f * ch] as f64;
            let r = input.samples[f * ch + 1] as f64;
            out[f * ch] = (l * ll + r * rl) as f32;
            out[f * ch + 1] = (l * lr + r * rr) as f32;
            for c in 2..ch {
                out[f * ch + c] = (input.samples[f * ch + c] as f64 * inv) as f32;
            }
        }
    }
    AudioClip { sample_rate: input.sample_rate, channels: input.channels, samples: out }
}

fn audio_tone(params: &HashMap<String, PropValue>, input: &AudioClip, time: f64) -> AudioClip {
    let waveform = param_i32(params, "waveform", 0);
    let freqs = [
        param_f64(params, "frequency_1", 440.0),
        param_f64(params, "frequency_2", 0.0),
        param_f64(params, "frequency_3", 0.0),
        param_f64(params, "frequency_4", 0.0),
    ];
    let level = (param_f64(params, "level", 50.0) / 100.0).clamp(0.0, 2.0);
    let blend = param_bool(params, "blend_with_original", false);

    let sr = input.sample_rate as f64;
    let ch = input.channels as usize;
    let frames = input.frame_count();
    let active_count = freqs.iter().filter(|&&f| f > 0.0).count().max(1) as f64;
    let mut out = vec![0.0_f32; input.samples.len()];
    let mut rng_state: u64 = 0x517C_C1B7_2722_0A95;

    for f in 0..frames {
        let t = time + f as f64 / sr;
        let sample = if waveform == 4 {
            // Deterministic xorshift64* white noise in [-1, 1]
            rng_state ^= rng_state >> 12;
            rng_state ^= rng_state << 25;
            rng_state ^= rng_state >> 27;
            let bits = rng_state.wrapping_mul(0x2545_F491_4F6C_DD1D);
            ((bits >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
        } else {
            let mut sum = 0.0_f64;
            for &freq in &freqs {
                if freq <= 0.0 {
                    continue;
                }
                let phase = (t * freq).fract();
                let osc = match waveform {
                    1 => if phase < 0.5 { 1.0 } else { -1.0 },
                    2 => 1.0 - 4.0 * (phase - 0.5).abs(),
                    3 => 2.0 * phase - 1.0,
                    _ => (TAU * phase).sin(),
                };
                sum += osc;
            }
            sum / active_count
        } * level;

        for c in 0..ch {
            let idx = f * ch + c;
            out[idx] = if blend {
                input.samples[idx] + sample as f32
            } else {
                sample as f32
            };
        }
    }
    AudioClip { sample_rate: input.sample_rate, channels: input.channels, samples: out }
}
