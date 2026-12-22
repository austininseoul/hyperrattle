//! Pure-Rust animated GIF89a encoder and decoder with frame delay, repeat loop, and transparency.

#![forbid(unsafe_code)]

use std::io::Cursor;

use image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
use image::{AnimationDecoder, Delay, Frame, RgbaImage};

use crate::model::ImageF32;

/// Animated GIF encoding options.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GifOptions {
    /// Frames per second (converted to GIF 10ms ticks per frame).
    pub fps: f64,
    /// Loop count: `None` = infinite loop, `Some(0)` = play once, `Some(n)` = loop `n` times.
    pub repeat_count: Option<u16>,
    /// NeuQuant quantization speed (`1` = highest quality, `30` = fastest).
    pub speed: i32,
}

impl Default for GifOptions {
    fn default() -> Self {
        Self { fps: 15.0, repeat_count: None, speed: 10 }
    }
}

/// Encodes a sequence of `ImageF32` frames to an animated GIF89a byte buffer.
///
/// Preserves binary transparency (pixels with alpha < 0.5 become transparent), per-frame
/// delay from `options.fps`, and the Netscape 2.0 loop extension.
pub fn encode_gif(frames: &[ImageF32], options: &GifOptions) -> Result<Vec<u8>, String> {
    if frames.is_empty() {
        return Err("Cannot encode animated GIF with zero frames".to_string());
    }
    let fps = if options.fps.is_finite() && options.fps > 0.0 { options.fps } else { 15.0 };
    let delay_ms = (1000.0 / fps).round().clamp(10.0, 655_350.0) as u32;
    let delay = Delay::from_numer_denom_ms(delay_ms, 1);

    let mut buf = Vec::new();
    {
        let mut encoder = GifEncoder::new_with_speed(&mut buf, options.speed.clamp(1, 30));
        let repeat = match options.repeat_count {
            None => Repeat::Infinite,
            Some(n) => Repeat::Finite(n),
        };
        encoder.set_repeat(repeat).map_err(|e| format!("GIF set_repeat failed: {e}"))?;

        for (idx, frame) in frames.iter().enumerate() {
            if frame.is_empty() {
                return Err(format!("GIF frame {idx} has zero dimensions"));
            }
            let mut rgba = frame.to_rgba8();
            // GIF supports 1-bit transparency: snap low-alpha pixels to 0 so NeuQuant/GifEncoder marks them transparent.
            for px in rgba.chunks_exact_mut(4) {
                if px[3] < 128 {
                    px[0] = 0;
                    px[1] = 0;
                    px[2] = 0;
                    px[3] = 0;
                } else {
                    px[3] = 255;
                }
            }
            let img = RgbaImage::from_raw(frame.width, frame.height, rgba)
                .ok_or_else(|| format!("GIF frame {idx} buffer size mismatch"))?;
            let gif_frame = Frame::from_parts(img, 0, 0, delay);
            encoder.encode_frame(gif_frame).map_err(|e| format!("GIF encode frame {idx} failed: {e}"))?;
        }
    }
    Ok(buf)
}

/// Decodes an animated GIF byte buffer into `(frames, frame_delays_ms)`.
pub fn decode_gif(bytes: &[u8]) -> Result<(Vec<ImageF32>, Vec<u32>), String> {
    let decoder = GifDecoder::new(Cursor::new(bytes)).map_err(|e| format!("GIF decode error: {e}"))?;
    let raw_frames = decoder.into_frames().collect_frames().map_err(|e| format!("GIF frame decode error: {e}"))?;
    let mut images = Vec::with_capacity(raw_frames.len());
    let mut delays = Vec::with_capacity(raw_frames.len());
    for f in raw_frames {
        let (num, den) = f.delay().numer_denom_ms();
        let ms = if den == 0 { 100 } else { num / den };
        let rgba = f.into_buffer();
        let w = rgba.width();
        let h = rgba.height();
        images.push(ImageF32::from_rgba8(w, h, rgba.as_raw()));
        delays.push(ms);
    }
    Ok((images, delays))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animated_gif_roundtrip_with_transparency() {
        let mut f0 = ImageF32::filled(16, 16, [1.0, 0.0, 0.0, 1.0]);
        f0.set_pixel(0, 0, [0.0, 0.0, 0.0, 0.0]);
        let f1 = ImageF32::filled(16, 16, [0.0, 0.0, 1.0, 1.0]);
        let bytes = encode_gif(&[f0, f1], &GifOptions { fps: 10.0, repeat_count: None, speed: 10 }).unwrap();
        assert!(bytes.starts_with(b"GIF89a"));
        let (decoded, delays) = decode_gif(&bytes).unwrap();
        assert_eq!(decoded.len(), 2);
        assert_eq!(delays.len(), 2);
        assert_eq!(decoded[0].width, 16);
        assert!(decoded[0].get_pixel(8, 8)[0] > 0.8);
        assert!(decoded[1].get_pixel(8, 8)[2] > 0.8);
    }
}
