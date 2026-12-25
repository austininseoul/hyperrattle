//! Native render pipeline with a per-stage timing breakdown. No browser, no FFmpeg.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use hyperframes_bridge::{ExportFormat, compile_to_rattlefx, parse_html, project_to_html};
use rattlefx_engine::compositor::{RenderOptions, RenderQuality};
use rattlefx_engine::export::{
    ExrWriteOptions, GifOptions, VideoEncodeConfig, WebmVideoCodec, encode_gif, encode_jpeg, encode_mov_prores,
    encode_mp4_h264, encode_png, encode_webm, write_exr_image,
};
use rattlefx_engine::export::craft_codecs::{encode_mp4_av1_with_config, encode_mp4_hevc_with_config};
use rattlefx_engine::model::AudioClip;
use rattlefx_engine::gpu::RenderBackend;
use rattlefx_engine::lottie::{export_comp_to_dotlottie, export_comp_to_lottie};
use rattlefx_engine::model::{ImageF32, Project};
use rattlefx_engine::session::{StudioSession, build_contact_sheet};
use serde::Serialize;

use crate::error::HfError;
use crate::store::bridge_can_patch;
use crate::webm;

/// Used when the system does not report its available memory.
const DEFAULT_FRAME_BUDGET: u64 = 8 << 30;

/// One frame a minute and less is allowed; far below that the MP4 durations overflow.
const MIN_FPS: f64 = 0.01;
const MAX_FPS: f64 = 240.0;

/// Callers that render frames without [`render_html`] must pass this on when the bridge is a stub.
pub const NO_ELEMENTS: &str = "This build's HTML bridge does not read HTML elements; they are missing from the output";

#[derive(Clone, Debug)]
pub struct RenderRequest {
    pub format: ExportFormat,
    /// Still formats only: the time of the frame.
    pub time: Option<f64>,
    /// Video formats only: the range `[start, end)`.
    pub start: Option<f64>,
    pub end: Option<f64>,
    pub fps: Option<f64>,
    /// Lottie only: write plain JSON instead of a dotLottie archive.
    pub lottie_json: bool,
    /// Explicit output dimensions `(width, height)`, overriding `options.resolution_scale`.
    pub resolution: Option<(u32, u32)>,
    /// Set to stop before the next frame with the code `cancelled`.
    pub cancel: Option<Arc<AtomicBool>>,
    pub options: RenderOptions,
    pub encode: VideoEncodeConfig,
}

impl RenderRequest {
    pub fn new(format: ExportFormat) -> Self {
        Self {
            format,
            time: None,
            start: None,
            end: None,
            fps: None,
            lottie_json: false,
            resolution: None,
            cancel: None,
            options: RenderOptions::default(),
            encode: VideoEncodeConfig::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct RenderTimings {
    pub parse_ms: f64,
    pub compile_ms: f64,
    pub render_ms: f64,
    pub encode_ms: f64,
    pub total_ms: f64,
    /// Rendered frames per second of render and encode time; 0 for formats without frames.
    pub fps_achieved: f64,
}

#[derive(Clone, Debug)]
pub struct RenderOutput {
    pub bytes: Vec<u8>,
    pub frames: usize,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub timings: RenderTimings,
    pub warnings: Vec<String>,
}

pub fn is_still(format: ExportFormat) -> bool {
    matches!(format, ExportFormat::Png | ExportFormat::Jpeg | ExportFormat::Exr)
}

pub fn is_video(format: ExportFormat) -> bool {
    matches!(
        format,
        ExportFormat::Mp4H264
            | ExportFormat::Mp4Hevc
            | ExportFormat::Mp4Av1
            | ExportFormat::MovProRes
            | ExportFormat::WebmVp9
            | ExportFormat::Gif
    )
}

/// The usual file extension of a format.
pub fn extension(format: ExportFormat) -> &'static str {
    match format {
        ExportFormat::Png => "png",
        ExportFormat::Jpeg => "jpg",
        ExportFormat::Exr => "exr",
        ExportFormat::Mp4H264 | ExportFormat::Mp4Hevc | ExportFormat::Mp4Av1 => "mp4",
        ExportFormat::MovProRes => "mov",
        ExportFormat::WebmVp9 => "webm",
        ExportFormat::Gif => "gif",
        ExportFormat::Lottie => "lottie",
        ExportFormat::Ecproj => "ecproj",
        ExportFormat::Html => "html",
    }
}

/// Whether files of the format may have this lower-case extension.
pub fn extension_fits(format: ExportFormat, ext: &str) -> bool {
    ext == extension(format)
        || matches!((format, ext), (ExportFormat::Jpeg, "jpeg") | (ExportFormat::Lottie, "json") | (ExportFormat::Html, "htm"))
}

/// The name users give the format, for example with `--format`.
pub fn format_name(format: ExportFormat) -> &'static str {
    match format {
        ExportFormat::Png => "png",
        ExportFormat::Jpeg => "jpeg",
        ExportFormat::Exr => "exr",
        ExportFormat::Mp4H264 => "h264",
        ExportFormat::Mp4Hevc => "hevc",
        ExportFormat::Mp4Av1 => "av1",
        ExportFormat::MovProRes => "prores",
        ExportFormat::WebmVp9 => "webm",
        ExportFormat::Gif => "gif",
        ExportFormat::Lottie => "lottie",
        ExportFormat::Ecproj => "ecproj",
        ExportFormat::Html => "html",
    }
}

pub fn mime(format: ExportFormat) -> &'static str {
    match format {
        ExportFormat::Png => "image/png",
        ExportFormat::Jpeg => "image/jpeg",
        ExportFormat::Exr => "image/x-exr",
        ExportFormat::Mp4H264 | ExportFormat::Mp4Hevc | ExportFormat::Mp4Av1 => "video/mp4",
        ExportFormat::MovProRes => "video/quicktime",
        ExportFormat::WebmVp9 => "video/webm",
        ExportFormat::Gif => "image/gif",
        ExportFormat::Lottie => "application/zip",
        ExportFormat::Ecproj => "application/json",
        ExportFormat::Html => "text/html; charset=utf-8",
    }
}

/// Builds engine options from the user-facing scale, quality and backend values.
pub fn render_options(scale: f64, quality: &str, backend: &str) -> Result<RenderOptions, HfError> {
    if !(scale.is_finite() && scale > 0.0 && scale <= 1.0) {
        return Err(HfError::new("invalid-scale", format!("Scale must be above 0 and at most 1, got {scale}"))
            .with_hint("Use 1.0, 0.5 or 0.25"));
    }
    let quality = RenderQuality::from_str_name(quality).ok_or_else(|| {
        HfError::new("invalid-quality", format!("Unknown quality '{quality}'")).with_hint("Use full or draft")
    })?;
    let backend = RenderBackend::from_str_name(backend).ok_or_else(|| {
        HfError::new("invalid-backend", format!("Unknown backend '{backend}'")).with_hint("Use auto, gpu or cpu")
    })?;
    Ok(RenderOptions { resolution_scale: scale as f32, quality, backend, ..RenderOptions::default() })
}

pub fn render_html(html: &str, base_dir: Option<&Path>, req: &RenderRequest) -> Result<RenderOutput, HfError> {
    let started = Instant::now();
    let unread = !bridge_can_patch();
    if unread && matches!(req.format, ExportFormat::Lottie | ExportFormat::Ecproj) {
        return Err(HfError::new("bridge-unavailable", "This build's HTML bridge does not read HTML elements")
            .with_hint("Use a build with the full hyperframes-bridge, or an .ecproj input"));
    }
    let doc = parse_html(html, base_dir)?;
    let parse_ms = ms_since(started);
    let compile_started = Instant::now();
    let project = compile_to_rattlefx(&doc)?;
    let compile_ms = ms_since(compile_started);

    let mut out = render_project(&project, req)?;
    if req.format == ExportFormat::Html {
        out.bytes = html.as_bytes().to_vec();
    }
    if unread && req.format != ExportFormat::Html {
        out.warnings.push(NO_ELEMENTS.to_string());
    }
    out.timings.parse_ms = parse_ms;
    out.timings.compile_ms = compile_ms;
    out.timings.total_ms = ms_since(started);
    Ok(out)
}

/// Renders the active composition. `parse_ms` and `compile_ms` stay 0.
pub fn render_project(project: &Project, req: &RenderRequest) -> Result<RenderOutput, HfError> {
    let started = Instant::now();
    let comp = project.active_comp().ok_or_else(|| HfError::new("no-comp", "The project has no active composition"))?;
    let (comp_id, comp_w, comp_h) = (comp.id, comp.width, comp.height);
    let (comp_fps, duration) = (comp.frame_rate.as_f64(), comp.duration);

    let mut out = RenderOutput {
        bytes: Vec::new(),
        frames: 0,
        width: comp_w,
        height: comp_h,
        fps: comp_fps,
        timings: RenderTimings::default(),
        warnings: Vec::new(),
    };

    match req.format {
        ExportFormat::Html => out.bytes = project_to_html(project, None)?.into_bytes(),
        ExportFormat::Ecproj => out.bytes = project.save_ecproj_str().map_err(encode_err)?.into_bytes(),
        ExportFormat::Lottie if req.lottie_json => {
            let report = export_comp_to_lottie(comp, Some(project));
            out.bytes = report.json.into_bytes();
            out.warnings = report.warnings;
        }
        ExportFormat::Lottie => {
            let (bytes, warnings) = export_comp_to_dotlottie(comp, Some(project)).map_err(encode_err)?;
            out.bytes = bytes;
            out.warnings = warnings;
        }
        _ => {
            let times = if is_still(req.format) {
                vec![still_time(req, duration)?]
            } else {
                let mut fps = check_fps(req.fps.unwrap_or(comp_fps))?;
                if req.format == ExportFormat::Gif {
                    let wanted = fps;
                    fps = gif_fps(wanted);
                    if (fps - wanted).abs() > 1e-9 {
                        out.warnings.push(format!(
                            "GIF cannot hold {wanted} fps; the file has {fps:.3} fps, the nearest rate that plays correctly"
                        ));
                    }
                }
                out.fps = fps;
                frame_times(req, duration, fps)?
            };
            let (options, resize_to) = resolve_render_resolution(&req.options, comp_w, comp_h, req.resolution);
            let scale = f64::from(options.resolution_scale);
            let (mem_w, mem_h) = match resize_to {
                Some((tw, th)) => (f64::from(tw).max(f64::from(comp_w) * scale), f64::from(th).max(f64::from(comp_h) * scale)),
                None => (f64::from(comp_w) * scale, f64::from(comp_h) * scale),
            };
            let mix_start = req.start.unwrap_or(0.0).max(0.0);
            let mix_end = req.end.unwrap_or(duration).max(mix_start + 1.0 / out.fps.max(1.0));
            let audio_clip = if is_video(req.format) {
                hyperframes_bridge::media::audio::mix_comp_audio(project, comp_id, mix_start, mix_end, 48_000)
                    .map(|m| AudioClip { sample_rate: m.sample_rate, channels: 2, samples: m.samples })
            } else {
                None
            };
            let stream_fmt = match req.format {
                ExportFormat::Mp4H264 => Some(rattlefx_engine::session::StreamingVideoFormat::H264),
                ExportFormat::Mp4Hevc => Some(rattlefx_engine::session::StreamingVideoFormat::Hevc),
                ExportFormat::Mp4Av1 => Some(rattlefx_engine::session::StreamingVideoFormat::Av1),
                ExportFormat::WebmVp9 => Some(rattlefx_engine::session::StreamingVideoFormat::WebmVp9),
                ExportFormat::MovProRes => Some(rattlefx_engine::session::StreamingVideoFormat::ProRes),
                ExportFormat::Gif => Some(rattlefx_engine::session::StreamingVideoFormat::Gif),
                _ => None,
            };
            if let Some(sfmt) = stream_fmt
                && resize_to.is_none()
            {
                let concurrency = std::thread::available_parallelism().map_or(4, |n| n.get()).min(times.len()).max(1);
                check_memory(concurrency, mem_w, mem_h)?;
                let (bytes, w, h, render_ms, encode_ms) =
                    rattlefx_engine::session::render_video_streaming_project(
                        project,
                        comp_id,
                        &times,
                        out.fps,
                        audio_clip.as_ref(),
                        &options,
                        &req.encode,
                        sfmt,
                        req.cancel.as_deref(),
                    )
                    .map_err(|e| {
                        if e == "cancelled" {
                            HfError::new("cancelled", "The render was cancelled")
                        } else {
                            HfError::new("render-error", e)
                        }
                    })?;
                out.bytes = bytes;
                out.frames = times.len();
                out.width = w;
                out.height = h;
                out.timings.render_ms = render_ms;
                out.timings.encode_ms = encode_ms;
                let busy_ms = out.timings.render_ms + out.timings.encode_ms;
                out.timings.fps_achieved = if busy_ms > 0.0 { out.frames as f64 * 1000.0 / busy_ms } else { 0.0 };
            } else {
                check_memory(times.len(), mem_w, mem_h)?;

                let render_started = Instant::now();
                let mut images = render_times(project, comp_id, &times, &options, req.cancel.as_deref())?;
                if let Some((tw, th)) = resize_to {
                    for image in &mut images {
                        if image.width != tw || image.height != th {
                            *image = image.resize_bilinear(tw, th);
                        }
                    }
                }
                out.timings.render_ms = ms_since(render_started);

                check_cancel(req.cancel.as_deref())?;
                let encode_started = Instant::now();
                out.bytes = encode(req.format, &images, audio_clip.as_ref(), out.fps, &req.encode)?;
                out.timings.encode_ms = ms_since(encode_started);

                out.frames = images.len();
                if let Some(first) = images.first() {
                    (out.width, out.height) = (first.width, first.height);
                }
                let busy_ms = out.timings.render_ms + out.timings.encode_ms;
                out.timings.fps_achieved = if busy_ms > 0.0 { out.frames as f64 * 1000.0 / busy_ms } else { 0.0 };
            }
        }
    }
    out.timings.total_ms = ms_since(started);
    Ok(out)
}

/// Renders the active composition at each time.
pub fn render_frames(
    project: &Project,
    times: &[f64],
    options: &RenderOptions,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<ImageF32>, HfError> {
    let comp = project.active_comp().ok_or_else(|| HfError::new("no-comp", "The project has no active composition"))?;
    for &t in times {
        check_time(t, comp.duration)?;
    }
    let scale = f64::from(options.resolution_scale);
    check_memory(times.len(), f64::from(comp.width) * scale, f64::from(comp.height) * scale)?;
    render_times(project, comp.id, times, options, cancel)
}

/// Tiles frames into one PNG, each labelled with its time.
pub fn contact_sheet(images: &[ImageF32], times: &[f64], max_side: u32) -> Result<(Vec<u8>, u32, u32), HfError> {
    let label = |digits: usize| times.iter().map(|t| format!("{t:.digits$}s")).collect::<Vec<_>>();
    let mut labels = label(2);
    if labels.windows(2).any(|pair| pair[0] == pair[1]) {
        labels = label(3);
    }
    let (sheet, ..) = build_contact_sheet(images, None, Some(&labels), max_side).map_err(encode_err)?;
    let png = encode_png(&sheet).map_err(encode_err)?;
    Ok((png, sheet.width, sheet.height))
}

/// `count` times spread over the composition, each in the middle of its share.
pub fn spread_times(count: usize, duration: f64) -> Vec<f64> {
    (0..count).map(|i| duration * (i as f64 + 0.5) / count as f64).collect()
}

fn resolve_render_resolution(
    base: &RenderOptions,
    comp_w: u32,
    comp_h: u32,
    resolution: Option<(u32, u32)>,
) -> (RenderOptions, Option<(u32, u32)>) {
    let mut options = base.clone();
    let Some((target_w, target_h)) = resolution else {
        return (options, None);
    };
    if comp_w == 0 || comp_h == 0 {
        return (options, Some((target_w, target_h)));
    }
    let scale_x = f64::from(target_w) / f64::from(comp_w);
    let scale_y = f64::from(target_h) / f64::from(comp_h);
    let uniform = scale_x as f32;
    let exact_native = (0.05..=4.0).contains(&uniform)
        && ((comp_w as f32) * uniform).round().max(1.0) as u32 == target_w
        && ((comp_h as f32) * uniform).round().max(1.0) as u32 == target_h;
    if exact_native {
        options.resolution_scale = uniform;
        (options, None)
    } else {
        options.resolution_scale = scale_x.max(scale_y).clamp(0.05, 4.0) as f32;
        (options, Some((target_w, target_h)))
    }
}

fn render_times(
    project: &Project,
    comp_id: u64,
    times: &[f64],
    options: &RenderOptions,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<ImageF32>, HfError> {
    check_cancel(cancel)?;
    let mut session = StudioSession::new();
    session.project = project.clone();
    session
        .render_frames_batch(comp_id, times, options, cancel)
        .map(|frames| frames.into_iter().map(|f| f.color).collect())
        .map_err(|e| {
            if e == "cancelled" {
                HfError::new("cancelled", "The render was cancelled")
            } else {
                HfError::new("render-error", e)
            }
        })
}

fn check_cancel(cancel: Option<&AtomicBool>) -> Result<(), HfError> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(HfError::new("cancelled", "The render was cancelled"));
    }
    Ok(())
}

fn encode(format: ExportFormat, images: &[ImageF32], audio: Option<&AudioClip>, fps: f64, cfg: &VideoEncodeConfig) -> Result<Vec<u8>, HfError> {
    let first = images.first().ok_or_else(|| HfError::new("empty-range", "No frames to encode"))?;
    match format {
        ExportFormat::Png => encode_png(first),
        ExportFormat::Jpeg => encode_jpeg(first, 92),
        ExportFormat::Exr => write_exr_image(first, &ExrWriteOptions::default()),
        ExportFormat::Mp4H264 => encode_mp4_h264(images, audio, fps),
        ExportFormat::Mp4Hevc => encode_mp4_hevc_with_config(images, audio, fps, cfg),
        ExportFormat::Mp4Av1 => encode_mp4_av1_with_config(images, audio, fps, cfg),
        ExportFormat::MovProRes => encode_mov_prores(images, audio, fps, false),
        ExportFormat::WebmVp9 => encode_webm(images, audio, fps, WebmVideoCodec::Vp9)
            .and_then(|file| webm::retime(&file, fps).ok_or_else(|| "The WebM file has an unexpected layout".to_string())),
        ExportFormat::Gif => encode_gif(images, &GifOptions { fps, ..GifOptions::default() }),
        ExportFormat::Lottie | ExportFormat::Ecproj | ExportFormat::Html => {
            Err(format!("{format:?} has no frames to encode"))
        }
    }
    .map_err(encode_err)
}

fn check_time(t: f64, duration: f64) -> Result<(), HfError> {
    if t.is_finite() && (0.0..=duration).contains(&t) {
        Ok(())
    } else {
        Err(HfError::new("invalid-time", format!("Time {t} is outside the composition (0 to {duration} s)")))
    }
}

fn still_time(req: &RenderRequest, duration: f64) -> Result<f64, HfError> {
    if req.start.is_some() || req.end.is_some() {
        return Err(HfError::new("invalid-range", "A still format takes one time, not a start and end")
            .with_hint("Use --time, or `hyperframes snapshot --at 0,1,2` for several frames"));
    }
    let t = req.time.unwrap_or(0.0);
    check_time(t, duration)?;
    Ok(t)
}

fn check_fps(fps: f64) -> Result<f64, HfError> {
    if (MIN_FPS..=MAX_FPS).contains(&fps) {
        Ok(fps)
    } else {
        Err(HfError::new("invalid-fps", format!("Frame rate must be from {MIN_FPS} to {MAX_FPS}, got {fps}")))
    }
}

/// A GIF frame lasts whole centiseconds, and browsers slow down frames of one centisecond.
fn gif_fps(fps: f64) -> f64 {
    let shorter = (100.0 / fps).floor().max(2.0);
    let (faster, slower) = (100.0 / shorter, 100.0 / (shorter + 1.0));
    if (faster - fps).abs() <= (fps - slower).abs() { faster } else { slower }
}

fn frame_times(req: &RenderRequest, duration: f64, fps: f64) -> Result<Vec<f64>, HfError> {
    if req.time.is_some() {
        return Err(HfError::new("invalid-range", "A video format takes a start and end, not one time")
            .with_hint("Use --start and --end, or a still format such as png"));
    }
    let start = req.start.unwrap_or(0.0);
    let end = req.end.unwrap_or(duration);
    if !(start.is_finite() && end.is_finite() && start >= 0.0 && start < end && end <= duration + 1e-6) {
        return Err(HfError::new(
            "invalid-range",
            format!("Range {start} to {end} s must be increasing and inside the composition (0 to {duration} s)"),
        ));
    }
    let frames = (end - start) * fps;
    // The rate of a GIF is not the project's, so the nearest count comes closest to the duration.
    // The epsilon keeps 0.1 s at 30 fps at 3 frames despite 3.0000000000000004.
    let count = if req.format == ExportFormat::Gif { frames.round() } else { (frames - 1e-6).ceil() };
    let count = (count as usize).max(1);
    Ok((0..count).map(|i| start + i as f64 / fps).collect())
}

/// The encoders take every frame at once, so a long render must fit in memory.
fn check_memory(frames: usize, width: f64, height: f64) -> Result<(), HfError> {
    let needed = frames as f64 * width * height * 16.0;
    let budget = available_memory().unwrap_or(DEFAULT_FRAME_BUDGET) as f64 * 0.8;
    if needed <= budget {
        return Ok(());
    }
    let gib = f64::from(1 << 30);
    Err(HfError::new(
        "render-too-large",
        format!("{frames} frames need {:.1} GiB; {:.1} GiB is available", needed / gib, budget / gib),
    )
    .with_hint("Render a shorter range with --start and --end, or use --scale 0.5"))
}

fn available_memory() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = info.lines().find_map(|l| l.strip_prefix("MemAvailable:"))?;
    line.trim().trim_end_matches("kB").trim().parse::<u64>().ok().map(|kb| kb * 1024)
}

fn encode_err(message: String) -> HfError {
    HfError::new("encode-error", message)
}

fn ms_since(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_rates_stay_in_what_the_formats_hold() -> Result<(), HfError> {
        for (wanted, held) in [(30.0, 100.0 / 3.0), (60.0, 50.0), (240.0, 50.0), (23.976, 25.0), (10.0, 10.0), (40.0, 100.0 / 3.0)] {
            assert_eq!(gif_fps(wanted), held, "{wanted}");
        }
        let request = RenderRequest::new(ExportFormat::Gif);
        for wanted in [30.0, 23.976, 60.0, 7.0, 0.5] {
            let fps = gif_fps(wanted);
            let played = frame_times(&request, 10.0, fps)?.len() as f64 / fps;
            assert!((played - 10.0).abs() <= 0.5 / fps + 1e-9, "{wanted}: {played} s");
        }
        assert!(check_fps(1.0 / 60.0).is_ok());
        for bad in [0.0, 1e-9, -1.0, 241.0, f64::NAN] {
            assert_eq!(check_fps(bad).map_err(|e| e.code), Err("invalid-fps".to_string()), "{bad}");
        }
        Ok(())
    }
}
