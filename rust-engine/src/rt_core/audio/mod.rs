// AUTO-GENERATED from crates/audio (.rt) by tools/rattle_to_rust.py
#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_assignments, unreachable_patterns, clippy::all)]


/// Fixed-point Q16 audio buffer processing, stereo mixing, constant-power panning,
/// dB/gain conversion, peak/RMS metering, lowpass IIR, and circular delay for RattleFX.

use std::vec::Vec;

/// Q16 unity amplitude (`1.0 == 65536`).
pub const AUDIO_UNITY: i32 = 65536;
/// Fixed-point gain/parameter scale (`1.0 == 10000`).
pub const AUDIO_FP_SCALE: i64 = 10000;
/// Floor dBFS returned for silence (`-96.0 dB` in `x10000` fixed-point).
pub const SILENCE_DBFS_FP: i64 = -960000;

#[derive(Clone, Debug)]
pub struct AudioBuffer {
    pub sample_rate: u32,
    pub channels: u8,
    /// Interleaved Q16 fixed-point audio samples (`65536 == +1.0`, `-65536 == -1.0`).
    pub samples: Vec<i32>,
}

/// Allocates a silent audio buffer for `frame_count` frames.
pub fn audio_buffer_new(sample_rate: u32, channels: u8, frame_count: usize) -> AudioBuffer {
    let ch = if channels == 0 { 1u8 } else { channels };
    let total = frame_count * (ch as usize);
    let samples: Vec<i32> = vec![0; total];
    AudioBuffer {
        sample_rate: if sample_rate == 0 { 48000u32 } else { sample_rate },
        channels: ch,
        samples,
    }
}

/// Integer square root of `u64` (exact floor(sqrt(n))).
fn isqrt_u64(n: u64) -> u64 {
    if n < 2u64 {
        return n;
    }
    let mut x = n;
    let mut y = (x + 1u64) >> 1;
    while y < x {
        x = y;
        y = (x + n / x) >> 1;
    }
    x
}

/// Clamps an accumulated Q16 sample `v` to full-scale `[-65536, +65536]`.
pub fn clamp_sample_i32(v: i64) -> i32 {
    if v < -65536i64 {
        -65536i32
    } else if v > 65536i64 {
        65536i32
    } else {
        v as i32
    }
}

/// Mixes `src` into `dst` scaled by `gain_fp` (`10000 == 1.0`), saturating to Q16 full-scale.
pub fn mix_stereo_i32(dst: &mut [i32], src: &[i32], gain_fp: i64) {
    let n = if dst.len() < src.len() { dst.len() } else { src.len() };
    let mut i: usize = 0;
    while i < n {
        let scaled = ((src[i] as i64) * gain_fp) / AUDIO_FP_SCALE;
        let sum = (dst[i] as i64) + scaled;
        dst[i] = clamp_sample_i32(sum);
        i += 1;
    }
}

/// Applies fixed-point gain `gain_fp` (`10000 == 1.0`) in-place to `samples`.
pub fn apply_gain_fp(samples: &mut [i32], gain_fp: i64) {
    let mut i: usize = 0;
    while i < samples.len() {
        let scaled = ((samples[i] as i64) * gain_fp) / AUDIO_FP_SCALE;
        samples[i] = clamp_sample_i32(scaled);
        i += 1;
    }
}

/// Constant-power stereo pan law for `pan_fp` in `-10000..=10000` (`-10000` = L, `0` = C, `+10000` = R).
/// Returns `(left_gain_fp, right_gain_fp)` scaled by `10000`.
pub fn pan_gains_fp(pan_fp: i64) -> (i64, i64)
{
    let p = if pan_fp < -10000i64 {
        -10000i64
    } else if pan_fp > 10000i64 {
        10000i64
    } else {
        pan_fp
    };
    let t = ((p + 10000i64) / 2i64) as u64;
    let inv = 10000u64 - t;
    let left = isqrt_u64(inv * 10000u64) as i64;
    let right = isqrt_u64(t * 10000u64) as i64;
    (left, right)
}

/// Returns the peak absolute Q16 amplitude in `samples`.
pub fn peak_amplitude(samples: &[i32]) -> u32 {
    let mut peak: u32 = 0;
    let mut i: usize = 0;
    while i < samples.len() {
        let s = samples[i] as i64;
        let mag = (if s < 0 { 0i64 - s } else { s }) as u32;
        if mag > peak {
            peak = mag;
        }
        i += 1;
    }
    peak
}

/// Returns the root-mean-square (RMS) Q16 amplitude of `samples`.
pub fn rms_amplitude(samples: &[i32]) -> u32 {
    let n = samples.len();
    if n == 0 {
        return 0;
    }
    // Scale samples right by 4 bits during accumulation to guarantee zero u64 overflow even for huge buffers.
    let mut sum_sq: u64 = 0;
    let mut i: usize = 0;
    while i < n {
        let s = samples[i] as i64;
        let mag = (if s < 0 { 0i64 - s } else { s }) as u64;
        let q = mag >> 4;
        sum_sq += q * q;
        i += 1;
    }
    let mean_sq = sum_sq / (n as u64);
    let root = isqrt_u64(mean_sq) << 4;
    if root > 4294967295u64 { 4294967295u32 } else { root as u32 }
}

/// Converts decibels (`db_fp`, scaled by `10000`, e.g. `-60000` = `-6.0 dB`) to linear gain (`x10000`).
/// Uses exact octave decomposition (`6.0206 dB` per factor of 2) plus cubic minimax approximation on `[0, 6.0206 dB]`.
pub fn db_to_gain_fp(db_fp: i64) -> i64
{
    if db_fp <= SILENCE_DBFS_FP {
        return 0;
    }
    let clamped = if db_fp > 480000i64 { 480000i64 } else { db_fp };
    // 20 * log10(2) = 6.0206 dB -> 60206 in x10000 fixed-point
    let step_db: i64 = 60206;
    let mut octaves: i64 = 0;
    let mut rem = clamped;
    while rem >= step_db {
        rem -= step_db;
        octaves += 1;
    }
    while rem < 0 {
        rem += step_db;
        octaves -= 1;
    }
    // Now rem in [0, 60206): compute 2^(rem / 60206) in x10000
    // f = rem * 10000 / 60206 in [0, 10000)
    // 2^u ≈ 1 + 0.69315*u + 0.24023*u^2 + 0.06662*u^3
    let u = (rem * 10000i64) / step_db;
    let u2 = (u * u) / 10000i64;
    let u3 = (u2 * u) / 10000i64;
    let mut g = 10000i64 + (6932i64 * u) / 10000i64 + (2402i64 * u2) / 10000i64 + (666i64 * u3) / 10000i64;

    if octaves > 0 {
        let mut k: i64 = 0;
        while k < octaves {
            if g > 1000000000i64 {
                break;
            }
            g = g * 2i64;
            k += 1;
        }
    } else if octaves < 0 {
        let neg = 0i64 - octaves;
        let mut k: i64 = 0;
        while k < neg {
            g = g / 2i64;
            k += 1;
        }
    }
    if g < 0 { 0 } else { g }
}

/// Converts linear gain (`gain_fp`, scaled by `10000`, `10000 == 0.0 dB`) to decibels (`x10000`).
pub fn gain_to_db_fp(gain_fp: i64) -> i64 {
    if gain_fp <= 0 {
        return SILENCE_DBFS_FP;
    }
    // Normalize gain_fp into [10000, 20000) by powers of 2
    let mut v = gain_fp;
    let mut octaves: i64 = 0;
    while v >= 20000i64 {
        v = v / 2i64;
        octaves += 1;
    }
    while v < 10000i64 {
        v = v * 2i64;
        octaves -= 1;
    }
    // log2(1 + x) for x = (v - 10000) / 10000 in [0, 1):
    // log2(1 + x) ≈ 1.4427*x - 0.7213*x^2 + 0.2786*x^3 (exact at x=0 and x=1)
    let x = v - 10000i64;
    let x2 = (x * x) / 10000i64;
    let x3 = (x2 * x) / 10000i64;
    let frac_log2 = (14427i64 * x) / 10000i64 - (7213i64 * x2) / 10000i64 + (2786i64 * x3) / 10000i64;
    // Multiply total log2 by 6.0206 dB (= 60206 / 10000)
    let db = octaves * 60206i64 + (frac_log2 * 60206i64) / 10000i64;
    if db < SILENCE_DBFS_FP { SILENCE_DBFS_FP } else { db }
}

/// Computes peak meter reading in dBFS (`x10000`, `0` == full scale Q16 `65536`, `-960000` == silence).
pub fn peak_meter_dbfs_fp(samples: &[i32]) -> i64 {
    let pk = peak_amplitude(samples);
    if pk == 0 {
        return SILENCE_DBFS_FP;
    }
    let gain_fp = ((pk as i64) * AUDIO_FP_SCALE) / (AUDIO_UNITY as i64);
    gain_to_db_fp(gain_fp)
}

/// Single-pole IIR low-pass filter (`alpha_fp` in `0..=10000`, lower = stronger smoothing).
pub fn simple_lowpass_i32(samples: &mut [i32], alpha_fp: i64) {
    if samples.len() == 0 {
        return;
    }
    let a = if alpha_fp < 0 {
        0i64
    } else if alpha_fp > AUDIO_FP_SCALE {
        AUDIO_FP_SCALE
    } else {
        alpha_fp
    };
    let mut prev: i64 = samples[0] as i64;
    let mut i: usize = 1;
    while i < samples.len() {
        let cur = samples[i] as i64;
        let next = prev + (a * (cur - prev)) / AUDIO_FP_SCALE;
        let clamped = clamp_sample_i32(next);
        samples[i] = clamped;
        prev = clamped as i64;
        i += 1;
    }
}

/// Circular-buffer feedback delay effect on Q16 samples.
/// `feedback_fp` is clamped to `0..=9500` for stability; `mix_fp` is wet blend in `0..=10000`.
pub fn simple_delay_i32(samples: &mut [i32], delay_samples: usize, feedback_fp: i64, mix_fp: i64) {
    if samples.len() == 0 || delay_samples == 0 {
        return;
    }
    let fb = if feedback_fp < 0 {
        0i64
    } else if feedback_fp > 9500i64 {
        9500i64
    } else {
        feedback_fp
    };
    let wet = if mix_fp < 0 {
        0i64
    } else if mix_fp > AUDIO_FP_SCALE {
        AUDIO_FP_SCALE
    } else {
        mix_fp
    };
    let dry = AUDIO_FP_SCALE - wet;

    let mut ring: Vec<i32> = vec![0; delay_samples];
    let ring_s = ring.as_mut_slice();
    let mut pos: usize = 0;
    let mut i: usize = 0;
    while i < samples.len() {
        let inp = samples[i] as i64;
        let delayed = ring_s[pos] as i64;
        let to_store = inp + (delayed * fb) / AUDIO_FP_SCALE;
        ring_s[pos] = clamp_sample_i32(to_store);
        let out_val = (inp * dry + delayed * wet) / AUDIO_FP_SCALE;
        samples[i] = clamp_sample_i32(out_val);
        pos += 1;
        if pos >= delay_samples {
            pos = 0;
        }
        i += 1;
    }
}
