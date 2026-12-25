//! Frame rendering and export.
use std::path::Path;

use rattlefx_engine::compositor::RenderOptions;
use rattlefx_engine::export::{
    ExrWriteOptions, encode_jpeg, encode_png, write_exr_image,
};
use rattlefx_engine::lottie::export_comp_to_dotlottie;
use rattlefx_engine::model::{AudioClip, ImageF32};
use rattlefx_engine::session::StudioSession;

use crate::api::{BridgeError, ExportFormat, ExportOptions, compile_html_to_project, project_to_html};
use crate::media::audio::mix_comp_audio;

const SAMPLE_RATE: u32 = 48_000;

fn encode_error(e: impl Into<String>) -> BridgeError {
    BridgeError::new("encode-error", e)
}

fn no_comp() -> BridgeError {
    BridgeError::new("no-comp", "No active composition")
}

pub fn render_frame(
    html: &str,
    base_dir: Option<&Path>,
    time_secs: f64,
    opts: &RenderOptions,
) -> Result<ImageF32, BridgeError> {
    let (_, project) = compile_html_to_project(html, base_dir)?;
    let mut session = StudioSession::new();
    session.project = project;
    let comp_id = session.active_comp().map(|c| c.id).ok_or_else(no_comp)?;
    session.render_frame_at(comp_id, time_secs, opts).map(|f| f.color).map_err(|e| BridgeError::new("render-error", e))
}

pub fn render_to_bytes(
    html: &str,
    base_dir: Option<&Path>,
    format: ExportFormat,
    opts: &ExportOptions,
) -> Result<Vec<u8>, BridgeError> {
    match format {
        ExportFormat::Png => {
            return encode_png(&render_frame(html, base_dir, opts.time_secs, &opts.render_options)?).map_err(encode_error);
        }
        ExportFormat::Jpeg => {
            let frame = render_frame(html, base_dir, opts.time_secs, &opts.render_options)?;
            return encode_jpeg(&frame, 92).map_err(encode_error);
        }
        ExportFormat::Exr => {
            let frame = render_frame(html, base_dir, opts.time_secs, &opts.render_options)?;
            return write_exr_image(&frame, &ExrWriteOptions::default()).map_err(encode_error);
        }
        _ => {}
    }
    let (doc, project) = compile_html_to_project(html, base_dir)?;
    match format {
        ExportFormat::Html => return project_to_html(&project, Some(html)).map(String::into_bytes),
        ExportFormat::Ecproj => return serde_json::to_vec_pretty(&project).map_err(|e| encode_error(e.to_string())),
        ExportFormat::Lottie => {
            let comp = project.active_comp().ok_or_else(no_comp)?;
            return export_comp_to_dotlottie(comp, Some(&project))
                .map(|(bytes, _)| bytes)
                .map_err(|e| BridgeError::new("lottie-error", e));
        }
        _ => {}
    }

    let mut session = StudioSession::new();
    session.project = project;
    let comp_id = session.active_comp().map(|c| c.id).ok_or_else(no_comp)?;
    let fps = opts.fps.unwrap_or(doc.fps);
    let fps = if fps.is_finite() { fps.clamp(1.0, 240.0) } else { 30.0 };
    let start = opts.start_secs.max(0.0);
    let end = opts.end_secs.unwrap_or(doc.duration).max(start + 1.0 / fps);
    let count = (((end - start) * fps - 1e-6).ceil() as usize).max(1);
    let times: Vec<f64> = (0..count).map(|i| start + i as f64 / fps).collect();
    let mix = mix_comp_audio(&session.project, comp_id, start, end, SAMPLE_RATE);
    let audio = mix.map(|m| AudioClip { sample_rate: m.sample_rate, channels: 2, samples: m.samples });
    let audio = audio.as_ref();
    let sfmt = match format {
        ExportFormat::Mp4H264 => rattlefx_engine::session::StreamingVideoFormat::H264,
        ExportFormat::Mp4Hevc => rattlefx_engine::session::StreamingVideoFormat::Hevc,
        ExportFormat::Mp4Av1 => rattlefx_engine::session::StreamingVideoFormat::Av1,
        ExportFormat::MovProRes => rattlefx_engine::session::StreamingVideoFormat::ProRes,
        ExportFormat::WebmVp9 => rattlefx_engine::session::StreamingVideoFormat::WebmVp9,
        ExportFormat::Gif => rattlefx_engine::session::StreamingVideoFormat::Gif,
        _ => rattlefx_engine::session::StreamingVideoFormat::H264,
    };
    session
        .render_video_streaming_with_config(comp_id, &times, fps, audio, &opts.render_options, &opts.encode, sfmt, None)
        .map(|(bytes, ..)| bytes)
        .map_err(encode_error)
}
