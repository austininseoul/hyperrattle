//! Pure-Rust WAV (RIFF/WAVE 16-bit PCM & 32-bit IEEE float) and AIFF (FORM/AIFF 16-bit BE PCM)
//! audio readers and writers.

#![forbid(unsafe_code)]

use crate::model::AudioClip;

/// Sample encoding format for WAV output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WavSampleFormat {
    #[default]
    Pcm16,
    Float32,
}

/// Writes an [`AudioClip`] as a RIFF/WAVE file (16-bit signed PCM or 32-bit IEEE float).
pub fn write_wav(clip: &AudioClip, format: WavSampleFormat) -> Result<Vec<u8>, String> {
    if clip.sample_rate == 0 || clip.channels == 0 {
        return Err("Cannot write WAV with zero sample_rate or zero channels".to_string());
    }
    let (audio_format, bits_per_sample, bytes_per_sample): (u16, u16, usize) = match format {
        WavSampleFormat::Pcm16 => (1, 16, 2),
        WavSampleFormat::Float32 => (3, 32, 4),
    };
    let data_bytes = clip.samples.len().checked_mul(bytes_per_sample).ok_or("WAV data size overflow")?;
    let block_align = clip.channels.checked_mul(bits_per_sample / 8).ok_or("WAV block_align overflow")?;
    let byte_rate = clip.sample_rate.checked_mul(block_align as u32).ok_or("WAV byte_rate overflow")?;
    let riff_size = (36usize + data_bytes) as u32;

    let mut out = Vec::with_capacity(44 + data_bytes);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");

    // fmt chunk (16 bytes)
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&audio_format.to_le_bytes());
    out.extend_from_slice(&clip.channels.to_le_bytes());
    out.extend_from_slice(&clip.sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits_per_sample.to_le_bytes());

    // data chunk
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_bytes as u32).to_le_bytes());
    match format {
        WavSampleFormat::Pcm16 => {
            for &s in &clip.samples {
                let q = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                out.extend_from_slice(&q.to_le_bytes());
            }
        }
        WavSampleFormat::Float32 => {
            for &s in &clip.samples {
                out.extend_from_slice(&s.to_le_bytes());
            }
        }
    }
    Ok(out)
}

/// Reads a RIFF/WAVE byte buffer (8/16/24-bit PCM or 32-bit IEEE float) into an [`AudioClip`].
pub fn read_wav(bytes: &[u8]) -> Result<AudioClip, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("Invalid WAV header (expected RIFF/WAVE)".to_string());
    }
    let mut pos = 12usize;
    let mut audio_format = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits_per_sample = 0u16;
    let mut fmt_found = false;
    let mut samples: Option<Vec<f32>> = None;

    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]) as usize;
        pos += 8;
        if pos + size > bytes.len() {
            return Err("Truncated WAV chunk".to_string());
        }
        let body = &bytes[pos..pos + size];
        pos += size + (size & 1); // RIFF word-alignment pad

        if id == b"fmt " {
            if body.len() < 16 {
                return Err("WAV fmt chunk too short".to_string());
            }
            audio_format = u16::from_le_bytes([body[0], body[1]]);
            channels = u16::from_le_bytes([body[2], body[3]]);
            sample_rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            bits_per_sample = u16::from_le_bytes([body[14], body[15]]);
            if audio_format == 0xfffe && body.len() >= 40 {
                // WAVE_FORMAT_EXTENSIBLE: subformat GUID first 2 bytes
                audio_format = u16::from_le_bytes([body[24], body[25]]);
            }
            fmt_found = true;
        } else if id == b"data" {
            if !fmt_found {
                return Err("WAV data chunk encountered before fmt chunk".to_string());
            }
            let decoded = match (audio_format, bits_per_sample) {
                (1, 8) => body.iter().map(|&b| (b as f32 - 128.0) / 128.0).collect(),
                (1, 16) => body
                    .chunks_exact(2)
                    .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
                    .collect(),
                (1, 24) => body
                    .chunks_exact(3)
                    .map(|c| {
                        let raw = ((c[2] as i8 as i32) << 16) | ((c[1] as i32) << 8) | (c[0] as i32);
                        raw as f32 / 8_388_608.0
                    })
                    .collect(),
                (3, 32) => body
                    .chunks_exact(4)
                    .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                    .collect(),
                (f, b) => return Err(format!("Unsupported WAV format={f}, bits_per_sample={b}")),
            };
            samples = Some(decoded);
        }
    }

    let samples = samples.ok_or("WAV missing data chunk")?;
    Ok(AudioClip { sample_rate, channels, samples })
}

/// Writes an [`AudioClip`] as a FORM/AIFF 16-bit big-endian signed PCM file.
pub fn write_aiff(clip: &AudioClip) -> Result<Vec<u8>, String> {
    if clip.sample_rate == 0 || clip.channels == 0 {
        return Err("Cannot write AIFF with zero sample_rate or zero channels".to_string());
    }
    let num_frames = clip.frame_count() as u32;
    let pcm_bytes = clip.samples.len() * 2;
    let ssnd_size = 8 + pcm_bytes; // offset(4) + blockSize(4) + PCM
    let comm_size = 18usize;
    let form_size = 4 + (8 + comm_size) + (8 + ssnd_size);

    let mut out = Vec::with_capacity(8 + form_size);
    out.extend_from_slice(b"FORM");
    out.extend_from_slice(&(form_size as u32).to_be_bytes());
    out.extend_from_slice(b"AIFF");

    // COMM chunk (18 bytes)
    out.extend_from_slice(b"COMM");
    out.extend_from_slice(&(comm_size as u32).to_be_bytes());
    out.extend_from_slice(&clip.channels.to_be_bytes());
    out.extend_from_slice(&num_frames.to_be_bytes());
    out.extend_from_slice(&16u16.to_be_bytes());
    out.extend_from_slice(&f64_to_ieee80(clip.sample_rate as f64));

    // SSND chunk
    out.extend_from_slice(b"SSND");
    out.extend_from_slice(&(ssnd_size as u32).to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes()); // offset
    out.extend_from_slice(&0u32.to_be_bytes()); // blockSize
    for &s in &clip.samples {
        let q = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&q.to_be_bytes());
    }
    Ok(out)
}

/// Reads a FORM/AIFF (uncompressed 8/16/24-bit big-endian PCM) byte buffer into an [`AudioClip`].
pub fn read_aiff(bytes: &[u8]) -> Result<AudioClip, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"FORM" || (&bytes[8..12] != b"AIFF" && &bytes[8..12] != b"AIFC") {
        return Err("Invalid AIFF header (expected FORM/AIFF)".to_string());
    }
    let mut pos = 12usize;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut sample_size = 0u16;
    let mut comm_found = false;
    let mut samples: Option<Vec<f32>> = None;

    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_be_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]) as usize;
        pos += 8;
        if pos + size > bytes.len() {
            return Err("Truncated AIFF chunk".to_string());
        }
        let body = &bytes[pos..pos + size];
        pos += size + (size & 1);

        if id == b"COMM" {
            if body.len() < 18 {
                return Err("AIFF COMM chunk too short".to_string());
            }
            channels = u16::from_be_bytes([body[0], body[1]]);
            sample_size = u16::from_be_bytes([body[6], body[7]]);
            let sr = ieee80_to_f64(&body[8..18]);
            sample_rate = sr.round().max(1.0) as u32;
            comm_found = true;
        } else if id == b"SSND" {
            if !comm_found {
                return Err("AIFF SSND chunk encountered before COMM".to_string());
            }
            if body.len() < 8 {
                return Err("AIFF SSND chunk too short".to_string());
            }
            let offset = u32::from_be_bytes([body[0], body[1], body[2], body[3]]) as usize;
            let pcm = body.get(8 + offset..).ok_or("AIFF SSND offset out of bounds")?;
            let decoded = match sample_size {
                8 => pcm.iter().map(|&b| (b as i8) as f32 / 128.0).collect(),
                16 => pcm
                    .chunks_exact(2)
                    .map(|c| i16::from_be_bytes([c[0], c[1]]) as f32 / 32768.0)
                    .collect(),
                24 => pcm
                    .chunks_exact(3)
                    .map(|c| {
                        let raw = ((c[0] as i8 as i32) << 16) | ((c[1] as i32) << 8) | (c[2] as i32);
                        raw as f32 / 8_388_608.0
                    })
                    .collect(),
                other => return Err(format!("Unsupported AIFF sample bit depth: {other}")),
            };
            samples = Some(decoded);
        }
    }

    let samples = samples.ok_or("AIFF missing SSND chunk")?;
    Ok(AudioClip { sample_rate, channels, samples })
}

/// Encodes a positive `f64` into 80-bit IEEE-754 extended precision (used by AIFF `COMM` sample rate).
fn f64_to_ieee80(val: f64) -> [u8; 10] {
    if val <= 0.0 || !val.is_finite() {
        return [0u8; 10];
    }
    let bits = val.to_bits();
    let exp_f64 = ((bits >> 52) & 0x7ff) as i32 - 1023;
    let frac_f64 = bits & ((1u64 << 52) - 1);
    let exp_80 = (exp_f64 + 16383) as u16;
    let mant_80 = (1u64 << 63) | (frac_f64 << 11);
    let mut out = [0u8; 10];
    out[0..2].copy_from_slice(&exp_80.to_be_bytes());
    out[2..10].copy_from_slice(&mant_80.to_be_bytes());
    out
}

/// Decodes 80-bit IEEE-754 extended precision big-endian bytes to `f64`.
fn ieee80_to_f64(b: &[u8]) -> f64 {
    let exp_raw = u16::from_be_bytes([b[0], b[1]]);
    let sign = if (exp_raw & 0x8000) != 0 { -1.0 } else { 1.0 };
    let exp = (exp_raw & 0x7fff) as i32;
    let mant = u64::from_be_bytes([b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9]]);
    if exp == 0 && mant == 0 {
        return 0.0;
    }
    let f = (mant as f64) * 2.0f64.powi(exp - 16383 - 63);
    sign * f
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_tone() -> AudioClip {
        let sr = 48_000u32;
        let mut samples = Vec::with_capacity(480 * 2);
        for i in 0..480 {
            let t = i as f32 / sr as f32;
            let l = (t * 440.0 * std::f32::consts::TAU).sin() * 0.75;
            let r = (t * 880.0 * std::f32::consts::TAU).sin() * 0.5;
            samples.push(l);
            samples.push(r);
        }
        AudioClip { sample_rate: sr, channels: 2, samples }
    }

    #[test]
    fn wav_pcm16_and_float32_roundtrip() {
        let clip = test_tone();
        let wav16 = write_wav(&clip, WavSampleFormat::Pcm16).unwrap();
        let dec16 = read_wav(&wav16).unwrap();
        assert_eq!(dec16.sample_rate, 48_000);
        assert_eq!(dec16.channels, 2);
        assert_eq!(dec16.samples.len(), clip.samples.len());
        for (a, b) in clip.samples.iter().zip(dec16.samples.iter()) {
            assert!((a - b).abs() < 1e-3);
        }

        let wav32 = write_wav(&clip, WavSampleFormat::Float32).unwrap();
        let dec32 = read_wav(&wav32).unwrap();
        assert_eq!(dec32.samples, clip.samples);
    }

    #[test]
    fn aiff_pcm16_roundtrip() {
        let clip = test_tone();
        let aiff = write_aiff(&clip).unwrap();
        assert_eq!(&aiff[0..4], b"FORM");
        assert_eq!(&aiff[8..12], b"AIFF");
        let dec = read_aiff(&aiff).unwrap();
        assert_eq!(dec.sample_rate, 48_000);
        assert_eq!(dec.channels, 2);
        assert_eq!(dec.samples.len(), clip.samples.len());
        for (a, b) in clip.samples.iter().zip(dec.samples.iter()) {
            assert!((a - b).abs() < 1e-3);
        }
    }
}
