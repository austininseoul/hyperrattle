//! Native frame-stream HTML rendering (`*.hf-frames.json`): pre-decodes shared video and static image
//! assets once, registers `@font-face` / explicit fonts once, renders frames in parallel GOP batches,
//! mixes multi-track 48 kHz stereo audio, and encodes compressed H.264 + LC-AAC MP4 natively in pure Rust.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use rattlefx_engine::compositor::RenderOptions;
use rattlefx_engine::export::craft_codecs::{
    EncodedGopChunk, VideoEncodeConfig, decode_mp4_audio_native, decode_mp4_media_native,
    encode_h264_gop_native, f32_rgba_to_yuv420, mux_h264_gops_native,
};
use rattlefx_engine::export::decode_webm_media_native;
use rattlefx_engine::export::image_io::decode_image_with_ext;
use rattlefx_engine::model::{AudioClip, DecodedVideo, ImageF32};
use rattlefx_engine::session::StudioSession;
use serde::{Deserialize, Serialize};

use crate::api::{BridgeError, CompositionDocument};
use crate::compiler::compile_with_cache;
use crate::css::parser::parse_stylesheet;
use crate::media::assets;
use crate::media::audio::decode_pcm;
use crate::media::resvg_render::{register_font_face_file, register_stylesheet_font_faces};
use crate::parser::parse_document_with_cache;

const AUDIO_SAMPLE_RATE: u32 = 48_000;

/// Explicit font alias entry in a [`FrameStreamSpec`].
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FrameStreamFont {
    pub family: String,
    pub src: String,
    #[serde(default)]
    pub weight: Option<u16>,
    #[serde(default)]
    pub italic: Option<bool>,
}

/// One audio track mixed into the final MP4 at `48_000 Hz` stereo.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FrameStreamAudio {
    pub src: String,
    #[serde(default)]
    pub start: f64,
    #[serde(default)]
    pub trim_start: f64,
    #[serde(default)]
    pub end: Option<f64>,
    #[serde(default)]
    pub db: Option<f64>,
    #[serde(default)]
    pub volume: Option<f64>,
    /// Optional gated RMS loudness normalization target in LUFS/dBFS (e.g. `-15.0`).
    #[serde(default)]
    pub target_lufs: Option<f64>,
    #[serde(default)]
    pub loop_audio: bool,
}

/// JSON specification for frame-stream HTML rendering (`*.hf-frames.json`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameStreamSpec {
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub viewport_width: Option<u32>,
    #[serde(default)]
    pub viewport_height: Option<u32>,
    pub fps: f64,
    #[serde(default)]
    pub base_dir: Option<String>,
    #[serde(default)]
    pub css: String,
    #[serde(default)]
    pub fonts: Vec<FrameStreamFont>,
    #[serde(default)]
    pub audio: Vec<FrameStreamAudio>,
    /// Optional peak limiter ceiling in linear amplitude (default `0.98`, e.g. `0.79` = -2.0 dBFS).
    #[serde(default)]
    pub audio_limiter: Option<f32>,
    pub frames: Vec<String>,
}

/// Timing and output telemetry from rendering a [`FrameStreamSpec`].
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FrameStreamReport {
    pub width: u32,
    pub height: u32,
    pub frames: usize,
    pub fps: f64,
    pub precache_ms: f64,
    pub audio_ms: f64,
    pub render_ms: f64,
    pub encode_ms: f64,
    pub total_ms: f64,
    pub fps_achieved: f64,
    pub cached_videos: usize,
    pub cached_images: usize,
}

/// Immutable warm cache shared read-only across Rayon worker threads while rendering frames.
#[derive(Clone, Default)]
pub struct MediaCache {
    videos: HashMap<PathBuf, Arc<DecodedVideo>>,
    images: HashMap<PathBuf, Arc<ImageF32>>,
}

impl MediaCache {
    pub fn canonical_key(path: &Path) -> PathBuf {
        std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }

    pub fn get_video(&self, path: &Path) -> Option<Arc<DecodedVideo>> {
        self.videos.get(&Self::canonical_key(path)).map(Arc::clone)
    }

    pub fn get_image(&self, path: &Path) -> Option<Arc<ImageF32>> {
        self.images.get(&Self::canonical_key(path)).map(Arc::clone)
    }

    pub fn video_count(&self) -> usize {
        self.videos.len()
    }

    pub fn image_count(&self) -> usize {
        self.images.len()
    }

    pub fn natural_size(&self, src: &str, base_dir: Option<&Path>) -> Option<(f64, f64)> {
        let path = assets::resolve_src(src, base_dir).ok()?;
        let key = Self::canonical_key(&path);
        if let Some(v) = self.videos.get(&key) {
            return Some((f64::from(v.width), f64::from(v.height)));
        }
        if let Some(im) = self.images.get(&key) {
            return Some((f64::from(im.width), f64::from(im.height)));
        }
        None
    }

    pub fn natural_duration(&self, src: &str, base_dir: Option<&Path>) -> Option<f64> {
        let path = assets::resolve_src(src, base_dir).ok()?;
        let key = Self::canonical_key(&path);
        self.videos.get(&key).map(|v| v.duration)
    }
}

/// Resolves the effective base directory for `spec` (using `spec.base_dir` or the spec file's parent).
pub fn resolve_base_dir(spec: &FrameStreamSpec, fallback: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = spec.base_dir.as_deref().filter(|s| !s.trim().is_empty()) {
        let p = Path::new(dir);
        if p.is_absolute() {
            return Some(p.to_path_buf());
        }
        if let Some(fb) = fallback {
            return Some(fb.join(p));
        }
        return Some(p.to_path_buf());
    }
    fallback.map(Path::to_path_buf)
}

fn register_spec_fonts(spec: &FrameStreamSpec, base_dir: Option<&Path>) {
    if !spec.css.trim().is_empty() {
        let sheet = parse_stylesheet(&spec.css, (f64::from(spec.width), f64::from(spec.height)));
        if !sheet.font_faces.is_empty() {
            register_stylesheet_font_faces(&sheet.font_faces, base_dir);
        }
    }
    for font in &spec.fonts {
        let raw = font.src.trim();
        if raw.is_empty() {
            continue;
        }
        let path = Path::new(raw);
        let resolved = if path.is_absolute() {
            path.to_path_buf()
        } else if let Some(base) = base_dir {
            base.join(path)
        } else {
            path.to_path_buf()
        };
        if resolved.is_file() {
            let _ = register_font_face_file(&font.family, &resolved, font.weight, font.italic);
        }
    }
}

/// Fast zero-allocation tag scanner extracting `src` attribute values from `<video ...>` and `<img ...>` tags.
fn scan_media_srcs(frames: &[String]) -> (HashSet<String>, HashMap<String, usize>) {
    let mut videos: HashSet<String> = HashSet::new();
    let mut img_counts: HashMap<String, usize> = HashMap::new();
    for html in frames {
        let bytes = html.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            let Some(rel) = html[i..].find('<') else { break };
            let tag_start = i + rel + 1;
            if tag_start >= bytes.len() {
                break;
            }
            let is_video = bytes.len().saturating_sub(tag_start) >= 6
                && bytes[tag_start..tag_start + 5].eq_ignore_ascii_case(b"video")
                && matches!(bytes[tag_start + 5], b' ' | b'\t' | b'\n' | b'\r' | b'>');
            let is_img = !is_video
                && bytes.len().saturating_sub(tag_start) >= 4
                && bytes[tag_start..tag_start + 3].eq_ignore_ascii_case(b"img")
                && matches!(bytes[tag_start + 3], b' ' | b'\t' | b'\n' | b'\r' | b'>');
            if !is_video && !is_img {
                i = tag_start;
                continue;
            }
            let Some(end_rel) = html[tag_start..].find('>') else { break };
            let tag_body = &html[tag_start..tag_start + end_rel];
            if let Some(src) = extract_attr_value(tag_body, "src")
                && !src.is_empty()
                && !src.starts_with("data:")
            {
                if is_video {
                    videos.insert(src);
                } else {
                    *img_counts.entry(src).or_insert(0) += 1;
                }
            }
            i = tag_start + end_rel + 1;
        }
    }
    (videos, img_counts)
}

fn extract_attr_value(tag: &str, name: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let mut i = 0usize;
    while i + name.len() < bytes.len() {
        let prev_ok = i == 0 || bytes[i - 1].is_ascii_whitespace();
        if prev_ok
            && tag.is_char_boundary(i)
            && tag.is_char_boundary(i + name.len())
            && tag[i..i + name.len()].eq_ignore_ascii_case(name)
        {
            let mut cur = i + name.len();
            while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                cur += 1;
            }
            if bytes.get(cur) == Some(&b'=') {
                cur += 1;
                while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                    cur += 1;
                }
                if let Some(&q) = bytes.get(cur).filter(|&&b| b == b'"' || b == b'\'') {
                    let val_start = cur + 1;
                    if let Some(end_rel) = tag[val_start..].find(q as char) {
                        return Some(tag[val_start..val_start + end_rel].trim().to_string());
                    }
                } else {
                    let val_start = cur;
                    let end_rel = tag[val_start..]
                        .find(|c: char| c.is_ascii_whitespace() || c == '/')
                        .unwrap_or(tag.len() - val_start);
                    return Some(tag[val_start..val_start + end_rel].trim().to_string());
                }
            }
        }
        i += 1;
    }
    None
}

fn decode_video_file(path: &Path) -> Result<Arc<DecodedVideo>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read video {}: {e}", path.display()))?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let is_webm = matches!(ext.as_str(), "webm" | "mkv") || bytes.starts_with(b"\x1a\x45\xdf\xa3");
    let (vid, _) = if is_webm {
        decode_webm_media_native(&bytes)?
    } else {
        decode_mp4_media_native(&bytes)?
    };
    Ok(Arc::new(vid))
}

fn decode_image_file(path: &Path) -> Result<Arc<ImageF32>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read image {}: {e}", path.display()))?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let img = decode_image_with_ext(&bytes, &ext)?;
    Ok(Arc::new(img))
}

/// Builds the shared read-only [`MediaCache`] for `frames`:
/// - Every unique `<video>` is decoded ONCE in parallel.
/// - Every `<img>` referenced in `> 1` frame (e.g. stills) is decoded ONCE in parallel.
/// - Single-frame `<img>` files (e.g. per-frame RVM matte `.webp`) stay uncached so peak RAM stays bounded.
fn build_media_cache(frames: &[String], base_dir: Option<&Path>) -> MediaCache {
    let (video_srcs, img_counts) = scan_media_srcs(frames);

    let mut video_paths: Vec<PathBuf> = Vec::new();
    let mut seen_v: HashSet<PathBuf> = HashSet::new();
    for src in video_srcs {
        if let Ok(p) = assets::resolve_src(&src, base_dir) {
            let key = MediaCache::canonical_key(&p);
            if seen_v.insert(key.clone()) {
                video_paths.push(key);
            }
        }
    }

    let mut static_img_paths: Vec<PathBuf> = Vec::new();
    let mut seen_i: HashSet<PathBuf> = HashSet::new();
    for (src, count) in img_counts {
        if count <= 1 {
            continue;
        }
        if let Ok(p) = assets::resolve_src(&src, base_dir) {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
            if ext == "svg" || ext == "gif" {
                continue;
            }
            let key = MediaCache::canonical_key(&p);
            if seen_i.insert(key.clone()) {
                static_img_paths.push(key);
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    let decoded_videos: Vec<(PathBuf, Arc<DecodedVideo>)> = {
        use rayon::prelude::*;
        video_paths
            .into_par_iter()
            .filter_map(|p| decode_video_file(&p).ok().map(|v| (p, v)))
            .collect()
    };
    #[cfg(target_arch = "wasm32")]
    let decoded_videos: Vec<(PathBuf, Arc<DecodedVideo>)> = video_paths
        .into_iter()
        .filter_map(|p| decode_video_file(&p).ok().map(|v| (p, v)))
        .collect();

    #[cfg(not(target_arch = "wasm32"))]
    let decoded_images: Vec<(PathBuf, Arc<ImageF32>)> = {
        use rayon::prelude::*;
        static_img_paths
            .into_par_iter()
            .filter_map(|p| decode_image_file(&p).ok().map(|im| (p, im)))
            .collect()
    };
    #[cfg(target_arch = "wasm32")]
    let decoded_images: Vec<(PathBuf, Arc<ImageF32>)> = static_img_paths
        .into_iter()
        .filter_map(|p| decode_image_file(&p).ok().map(|im| (p, im)))
        .collect();

    MediaCache {
        videos: decoded_videos.into_iter().collect(),
        images: decoded_images.into_iter().collect(),
    }
}

fn wrap_frame_html(spec: &FrameStreamSpec, vw: u32, vh: u32, frame_html: &str) -> String {
    let fps = if spec.fps.is_finite() && spec.fps > 0.0 { spec.fps } else { 24.0 };
    format!(
        "<!doctype html><style>*{{box-sizing:border-box;margin:0;padding:0}}body{{background:#000;width:{vw}px;height:{vh}px;overflow:hidden}}{css}</style><div data-composition-id=\"frame\" data-width=\"{vw}\" data-height=\"{vh}\" data-fps=\"{fps}\" data-duration=\"1\" style=\"position:relative;width:{vw}px;height:{vh}px;overflow:hidden;background:#000\">{frame_html}</div>",
        css = spec.css
    )
}

fn render_single_frame_with_cache(
    spec: &FrameStreamSpec,
    frame_html: &str,
    base_dir: Option<&Path>,
    cache: &MediaCache,
    base_opts: &RenderOptions,
) -> Result<ImageF32, BridgeError> {
    let vw = spec.viewport_width.unwrap_or(spec.width).max(1);
    let vh = spec.viewport_height.unwrap_or(spec.height).max(1);
    let scale_x = spec.width as f64 / vw as f64;
    let html = wrap_frame_html(spec, vw, vh, frame_html);
    let doc: CompositionDocument = parse_document_with_cache(&html, base_dir, Some(cache))?;
    let (project, _) = compile_with_cache(&doc, Some(cache), scale_x.max(1.5))?;
    let mut session = StudioSession::new();
    session.project = project;
    let comp_id = session
        .active_comp()
        .map(|c| c.id)
        .ok_or_else(|| BridgeError::new("no-comp", "frame stream compiled without active comp"))?;
    let mut opts = base_opts.clone();
    opts.resolution_scale = (scale_x as f32).clamp(0.05, 4.0);
    let mut img = session
        .render_frame_at(comp_id, 0.0, &opts)
        .map(|f| f.color)
        .map_err(|e| BridgeError::new("render-error", e))?;
    if img.width != spec.width || img.height != spec.height {
        img = resize_bilinear(&img, spec.width, spec.height);
    }
    Ok(img)
}

fn resize_bilinear(src: &ImageF32, dst_w: u32, dst_h: u32) -> ImageF32 {
    if src.width == dst_w && src.height == dst_h {
        return src.clone();
    }
    let mut dst = ImageF32::new(dst_w, dst_h);
    let sw = src.width as f32;
    let sh = src.height as f32;
    let dw = dst_w.max(1) as f32;
    let dh = dst_h.max(1) as f32;
    for y in 0..dst_h {
        let sy = ((y as f32 + 0.5) * sh / dh - 0.5).clamp(0.0, (sh - 1.0).max(0.0));
        let y0 = sy.floor() as u32;
        let y1 = (y0 + 1).min(src.height.saturating_sub(1));
        let fy = sy - y0 as f32;
        for x in 0..dst_w {
            let sx = ((x as f32 + 0.5) * sw / dw - 0.5).clamp(0.0, (sw - 1.0).max(0.0));
            let x0 = sx.floor() as u32;
            let x1 = (x0 + 1).min(src.width.saturating_sub(1));
            let fx = sx - x0 as f32;
            let p00 = src.get_pixel(x0 as i32, y0 as i32);
            let p10 = src.get_pixel(x1 as i32, y0 as i32);
            let p01 = src.get_pixel(x0 as i32, y1 as i32);
            let p11 = src.get_pixel(x1 as i32, y1 as i32);
            let mut out = [0.0f32; 4];
            for c in 0..4 {
                let top = p00[c] * (1.0 - fx) + p10[c] * fx;
                let bot = p01[c] * (1.0 - fx) + p11[c] * fx;
                out[c] = top * (1.0 - fy) + bot * fy;
            }
            dst.set_pixel(x, y, out);
        }
    }
    dst
}

fn decode_audio_source(path: &Path) -> Result<AudioClip, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read audio {}: {e}", path.display()))?;
    decode_pcm(&bytes).or_else(|pcm_err| {
        decode_mp4_audio_native(&bytes)
            .map_err(|mp4_err| format!("audio decode failed for {}: PCM({pcm_err}); MP4/AAC({mp4_err})", path.display()))
    })
}

/// Estimates gated active RMS loudness (in dBFS/LUFS-approx) over 100 ms blocks above -50 dB.
fn measure_gated_lufs(clip: &AudioClip) -> Option<f64> {
    let ch = usize::from(clip.channels.max(1));
    let total_frames = clip.samples.len() / ch;
    if total_frames == 0 || clip.sample_rate == 0 {
        return None;
    }
    let block_frames = (clip.sample_rate as usize / 10).max(1);
    let mut energies: Vec<f64> = Vec::new();
    let mut idx = 0usize;
    while idx < total_frames {
        let end = (idx + block_frames).min(total_frames);
        let n = (end - idx) as f64;
        let mut sum_sq = 0.0f64;
        for f in idx..end {
            let base = f * ch;
            let l = f64::from(clip.samples[base]);
            let r = f64::from(clip.samples.get(base + 1).copied().unwrap_or(clip.samples[base]));
            sum_sq += 0.5 * (l * l + r * r);
        }
        let mean_sq = sum_sq / n;
        // Absolute gate at -55 dBFS (~3.16e-6 power).
        if mean_sq > 3.16e-6 {
            energies.push(mean_sq);
        }
        idx = end;
    }
    if energies.is_empty() {
        return None;
    }
    let avg_abs = energies.iter().sum::<f64>() / energies.len() as f64;
    // Relative gate at -10 dB below ungated mean (matches ITU-R BS.1770 gating spirit).
    let rel_thresh = avg_abs * 0.1;
    let gated: Vec<f64> = energies.into_iter().filter(|&e| e >= rel_thresh).collect();
    let power = if gated.is_empty() {
        avg_abs
    } else {
        gated.iter().sum::<f64>() / gated.len() as f64
    };
    if power <= 1e-12 {
        return None;
    }
    // Stereo sum calibration offset (~-0.691 dB for EBU R128 / ITU BS.1770).
    Some(10.0 * power.log10() - 0.691)
}

/// Mixes all `spec.audio` tracks into a `48_000 Hz` stereo [`AudioClip`] of length `duration_secs`.
pub fn mix_frame_stream_audio(
    spec: &FrameStreamSpec,
    base_dir: Option<&Path>,
    duration_secs: f64,
    start_offset_secs: f64,
) -> Result<Option<AudioClip>, BridgeError> {
    if spec.audio.is_empty() || duration_secs <= 0.0 {
        return Ok(None);
    }
    let total_frames = ((duration_secs * f64::from(AUDIO_SAMPLE_RATE)).round() as usize).max(1);
    let mut out = vec![0.0f32; total_frames * 2];
    let mut decoded_cache: HashMap<PathBuf, AudioClip> = HashMap::new();
    let mut any_audio = false;

    for track in &spec.audio {
        let resolved = match assets::resolve_src(&track.src, base_dir) {
            Ok(p) => MediaCache::canonical_key(&p),
            Err(_) => continue,
        };
        if !decoded_cache.contains_key(&resolved) {
            if let Ok(clip) = decode_audio_source(&resolved) {
                decoded_cache.insert(resolved.clone(), clip);
            } else {
                continue;
            }
        }
        let Some(clip) = decoded_cache.get(&resolved) else { continue };
        let src_ch = usize::from(clip.channels.max(1));
        let src_frames = clip.samples.len() / src_ch;
        if src_frames == 0 || clip.sample_rate == 0 {
            continue;
        }
        let mut gain = track.volume.unwrap_or(1.0);
        if let Some(db) = track.db {
            gain *= 10.0_f64.powf(db / 20.0);
        }
        if let Some(target) = track.target_lufs
            && let Some(measured) = measure_gated_lufs(clip)
        {
            let delta_db = (target - measured).clamp(-24.0, 24.0);
            gain *= 10.0_f64.powf(delta_db / 20.0);
        }
        if !gain.is_finite() || gain <= 1e-6 {
            continue;
        }
        let gain_f32 = gain as f32;

        let track_start = track.start - start_offset_secs;
        let track_end = track.end.map_or(duration_secs, |e| (e - start_offset_secs).min(duration_secs));
        if track_end <= 0.0 || track_start >= duration_secs || track_end <= track_start {
            continue;
        }
        let dst_start_frame = (track_start.max(0.0) * f64::from(AUDIO_SAMPLE_RATE)).round() as usize;
        let dst_end_frame = ((track_end.min(duration_secs) * f64::from(AUDIO_SAMPLE_RATE)).round() as usize)
            .min(total_frames);
        let rate_ratio = f64::from(clip.sample_rate) / f64::from(AUDIO_SAMPLE_RATE);
        let trim_samples = track.trim_start.max(0.0) * f64::from(clip.sample_rate);
        let clip_start_offset = if track_start < 0.0 {
            (-track_start) * f64::from(clip.sample_rate)
        } else {
            0.0
        };

        for df in dst_start_frame..dst_end_frame {
            let rel_dst = (df - dst_start_frame) as f64;
            let mut sf = trim_samples + clip_start_offset + rel_dst * rate_ratio;
            if track.loop_audio {
                sf = sf.rem_euclid(src_frames as f64);
            } else if sf >= src_frames as f64 {
                break;
            }
            let i0 = (sf.floor() as usize).min(src_frames - 1);
            let i1 = if track.loop_audio { (i0 + 1) % src_frames } else { (i0 + 1).min(src_frames - 1) };
            let frac = (sf - sf.floor()) as f32;
            let b0 = i0 * src_ch;
            let b1 = i1 * src_ch;
            let l0 = clip.samples[b0];
            let l1 = clip.samples[b1];
            let r0 = if src_ch >= 2 { clip.samples[b0 + 1] } else { l0 };
            let r1 = if src_ch >= 2 { clip.samples[b1 + 1] } else { l1 };
            let l = (l0 + (l1 - l0) * frac) * gain_f32;
            let r = (r0 + (r1 - r0) * frac) * gain_f32;
            out[df * 2] += l;
            out[df * 2 + 1] += r;
            any_audio = true;
        }
    }

    if !any_audio {
        return Ok(None);
    }

    // Smooth lookahead-free brickwall peak limiter matching FFmpeg `alimiter=limit=...:level=disabled`.
    let ceiling = spec.audio_limiter.unwrap_or(0.98).clamp(0.1, 1.0);
    let release_coeff = (-1.0_f32 / (0.05 * AUDIO_SAMPLE_RATE as f32)).exp();
    let mut env = 1.0f32;
    for pair in out.as_chunks_mut::<2>().0 {
        let peak = pair[0].abs().max(pair[1].abs());
        let desired = if peak > ceiling { ceiling / peak } else { 1.0 };
        if desired < env {
            env = desired;
        } else {
            env = desired + (env - desired) * release_coeff;
        }
        pair[0] = (pair[0] * env).clamp(-ceiling, ceiling);
        pair[1] = (pair[1] * env).clamp(-ceiling, ceiling);
    }

    Ok(Some(AudioClip {
        sample_rate: AUDIO_SAMPLE_RATE,
        channels: 2,
        samples: out,
    }))
}

/// Renders a single frame (`frame_idx`) from a [`FrameStreamSpec`] into an [`ImageF32`].
pub fn render_frame_stream_frame(
    spec: &FrameStreamSpec,
    frame_idx: usize,
    base_dir: Option<&Path>,
    render_opts: &RenderOptions,
) -> Result<ImageF32, BridgeError> {
    if spec.frames.is_empty() {
        return Err(BridgeError::new("empty-frame-stream", "frame stream contains zero frames"));
    }
    let idx = frame_idx.min(spec.frames.len() - 1);
    let dir = resolve_base_dir(spec, base_dir);
    register_spec_fonts(spec, dir.as_deref());
    let slice = &spec.frames[idx..=idx];
    let cache = build_media_cache(slice, dir.as_deref());
    render_single_frame_with_cache(spec, &spec.frames[idx], dir.as_deref(), &cache, render_opts)
}

/// Renders an entire [`FrameStreamSpec`] (or `[start_frame..end_frame)` sub-range) to native H.264 + LC-AAC MP4.
pub fn render_frame_stream_mp4(
    spec: &FrameStreamSpec,
    base_dir: Option<&Path>,
    render_opts: &RenderOptions,
    encode_cfg: &VideoEncodeConfig,
    start_secs: Option<f64>,
    end_secs: Option<f64>,
) -> Result<(Vec<u8>, FrameStreamReport), BridgeError> {
    if spec.frames.is_empty() {
        return Err(BridgeError::new("empty-frame-stream", "frame stream contains zero frames"));
    }
    let fps = if spec.fps.is_finite() && spec.fps > 0.0 {
        spec.fps.clamp(1.0, 240.0)
    } else {
        24.0
    };
    let start_frame = start_secs
        .map(|s| (s.max(0.0) * fps).round() as usize)
        .unwrap_or(0)
        .min(spec.frames.len() - 1);
    let end_frame = end_secs
        .map(|e| (e.max(0.0) * fps).ceil() as usize)
        .unwrap_or(spec.frames.len())
        .clamp(start_frame + 1, spec.frames.len());
    let frames = &spec.frames[start_frame..end_frame];
    let n_frames = frames.len();
    let duration_secs = n_frames as f64 / fps;

    let wall_start = Instant::now();
    let dir = resolve_base_dir(spec, base_dir);
    register_spec_fonts(spec, dir.as_deref());

    let t_cache = Instant::now();
    let cache = build_media_cache(frames, dir.as_deref());
    let precache_ms = t_cache.elapsed().as_secs_f64() * 1000.0;

    let t_audio = Instant::now();
    let audio = mix_frame_stream_audio(spec, dir.as_deref(), duration_secs, start_frame as f64 / fps)?;
    let audio_ms = t_audio.elapsed().as_secs_f64() * 1000.0;

    let out_w = (spec.width & !1).max(2);
    let out_h = (spec.height & !1).max(2);
    let two_sec = (fps * 2.0).round().clamp(24.0, 60.0) as usize;
    let target_gop = encode_cfg.keyint.map(|k| (k as usize).max(12)).unwrap_or(two_sec);

    let gop_slices: Vec<&[String]> = frames.chunks(target_gop).collect();
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());

    let t_render = Instant::now();
    let mut all_gops: Vec<EncodedGopChunk> = Vec::with_capacity(gop_slices.len());

    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        let wave_size = cores.max(1);
        for wave in gop_slices.chunks(wave_size) {
            let wave_res: Result<Vec<EncodedGopChunk>, BridgeError> = wave
                .par_iter()
                .map(|gop_htmls| {
                    let mut yuvs = Vec::with_capacity(gop_htmls.len());
                    for html in *gop_htmls {
                        let img = render_single_frame_with_cache(
                            spec,
                            html,
                            dir.as_deref(),
                            &cache,
                            render_opts,
                        )?;
                        let yuv = f32_rgba_to_yuv420(&img.data, img.width as usize, img.height as usize);
                        yuvs.push(yuv);
                    }
                    encode_h264_gop_native(out_w, out_h, fps, encode_cfg, 1, &yuvs)
                        .map_err(|e| BridgeError::new("encode-error", e))
                })
                .collect();
            all_gops.extend(wave_res?);
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = cores;
        for gop_htmls in gop_slices {
            let mut yuvs = Vec::with_capacity(gop_htmls.len());
            for html in gop_htmls {
                let img =
                    render_single_frame_with_cache(spec, html, dir.as_deref(), &cache, render_opts)?;
                let yuv = f32_rgba_to_yuv420(&img.data, img.width as usize, img.height as usize);
                yuvs.push(yuv);
            }
            let chunk = encode_h264_gop_native(out_w, out_h, fps, encode_cfg, 1, &yuvs)
                .map_err(|e| BridgeError::new("encode-error", e))?;
            all_gops.push(chunk);
        }
    }
    let render_and_encode_ms = t_render.elapsed().as_secs_f64() * 1000.0;

    let t_mux = Instant::now();
    let bytes = mux_h264_gops_native(out_w, out_h, fps, all_gops, audio.as_ref())
        .map_err(|e| BridgeError::new("encode-error", e))?;
    let mux_ms = t_mux.elapsed().as_secs_f64() * 1000.0;

    let total_ms = wall_start.elapsed().as_secs_f64() * 1000.0;
    let fps_achieved = if total_ms > 0.0 {
        n_frames as f64 / (total_ms / 1000.0)
    } else {
        0.0
    };

    Ok((
        bytes,
        FrameStreamReport {
            width: out_w,
            height: out_h,
            frames: n_frames,
            fps,
            precache_ms,
            audio_ms,
            render_ms: render_and_encode_ms,
            encode_ms: mux_ms,
            total_ms,
            fps_achieved,
            cached_videos: cache.video_count(),
            cached_images: cache.image_count(),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_frame_stream_with_viewport_scaling() {
        let spec = FrameStreamSpec {
            width: 360,
            height: 640,
            viewport_width: Some(180),
            viewport_height: Some(320),
            fps: 24.0,
            base_dir: None,
            css: String::new(),
            fonts: Vec::new(),
            audio: Vec::new(),
            audio_limiter: None,
            frames: vec![
                r#"<div style="position:absolute;left:20px;top:40px;width:140px;height:100px;background:#335cff;outline:4px solid #fff"></div>"#.to_string(),
            ],
        };
        let img = render_frame_stream_frame(&spec, 0, None, &RenderOptions::default()).expect("frame");
        assert_eq!((img.width, img.height), (360, 640));
        // Inside the scaled box at (180, 180) in 360x640 output space => blue (#335cff).
        let center = img.get_pixel(180, 180);
        assert!(center[2] > 0.9 && center[0] < 0.3, "expected blue box, got {center:?}");
        // Outside left edge on the 4px white outline => (20 - 2) * 2 = 36 px.
        let edge = img.get_pixel(36, 180);
        assert!(edge[0] > 0.8 && edge[1] > 0.8 && edge[2] > 0.8, "expected white outline, got {edge:?}");

        let (vids, imgs) = scan_media_srcs(&[
            "<div>“smart quotes”</div><video src=\"a.mp4\"></video><img src=\"b.png\">".to_string(),
        ]);
        assert!(vids.contains("a.mp4"));
        assert_eq!(imgs.get("b.png"), Some(&1));
    }
}
