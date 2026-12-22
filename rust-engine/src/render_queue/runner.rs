//! Render Queue execution runner.
//!
//! Executes queued [`RenderQueueItem`]s via a caller-provided frame-renderer callback
//! `FnMut(u64, f64) -> RenderFrame`, enforcing [`IoPolicy`], Render Source Protection,
//! duplicate destination detection, `Skip Existing Files`, `allow_missing`, cancellation
//! (`Arc<AtomicBool>`), progress reporting, post-render actions, and diagnostic render logs.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::export::{
    ExrChromaticities, ExrCompression, ExrPixelType, ExrWriteOptions, GifOptions, WavSampleFormat, encode_gif,
    encode_still_for_format, encode_video, write_aiff, write_exr_frame, write_wav,
};
use crate::io_policy::IoPolicy;
use crate::lottie::{export_comp_to_dotlottie, export_comp_to_lottie};
use crate::model::{
    AudioClip, ColorSpace, FootageItem, FootageKind, ImageF32, LayerKind, OutputChannels, OutputFormat, OutputModule,
    PostRenderAction, Project, ProjectItem, RenderFrame, RenderStatus,
};
use crate::render_queue::protection::{
    check_queue_conflicts, compute_item_frame_range, format_sequence_frame_path,
};

/// Real-time progress notification emitted during render queue execution.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderProgress {
    pub item_id: u64,
    pub comp_id: u64,
    pub comp_name: String,
    pub frame_index: u64,
    pub total_frames: u64,
    pub fraction: f32,
    pub message: String,
}

/// Configuration for executing the render queue.
#[derive(Clone, Debug)]
pub struct RenderQueueOptions {
    pub io_policy: IoPolicy,
    /// When `false`, items referencing missing on-disk footage (with no cached media) are refused.
    pub allow_missing: bool,
    /// Cooperative cancellation flag checked before every frame and output write.
    pub cancel: Arc<AtomicBool>,
    /// Optional base directory for resolving relative paths during source-protection checks.
    pub base_dir: Option<PathBuf>,
}

impl Default for RenderQueueOptions {
    fn default() -> Self {
        Self {
            io_policy: IoPolicy::unrestricted(),
            allow_missing: true,
            cancel: Arc::new(AtomicBool::new(false)),
            base_dir: None,
        }
    }
}

/// Summary returned after [`run_render_queue`] finishes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenderQueueSummary {
    pub completed_items: Vec<u64>,
    pub failed_items: Vec<(u64, String)>,
    pub stopped_items: Vec<u64>,
    pub written_files: Vec<PathBuf>,
    pub skipped_frames: u64,
    pub warnings: Vec<String>,
}

/// Executes all [`RenderStatus::Queued`] items in `project.render_queue` using `render_frame`.
pub fn run_render_queue<F, P>(
    project: &mut Project,
    options: &RenderQueueOptions,
    render_frame: F,
    on_progress: P,
) -> RenderQueueSummary
where
    F: FnMut(u64, f64) -> RenderFrame,
    P: FnMut(RenderProgress),
{
    run_render_queue_with_audio(project, options, render_frame, |_, _, _| None, on_progress)
}

/// Executes all queued items in `project.render_queue` with both video frame and audio render callbacks.
pub fn run_render_queue_with_audio<F, A, P>(
    project: &mut Project,
    options: &RenderQueueOptions,
    mut render_frame: F,
    mut render_audio: A,
    mut on_progress: P,
) -> RenderQueueSummary
where
    F: FnMut(u64, f64) -> RenderFrame,
    A: FnMut(u64, f64, f64) -> Option<AudioClip>,
    P: FnMut(RenderProgress),
{
    let mut summary = RenderQueueSummary::default();

    // Step 1: Run Render Source Protection & Duplicate Destination Detection across the entire queue
    // BEFORE writing a single byte!
    let preflight_conflicts = check_queue_conflicts(project, options.base_dir.as_deref());
    for item in &mut project.render_queue {
        if let Some(reason) = preflight_conflicts.get(&item.id) {
            item.status = RenderStatus::Failed(reason.clone());
            summary.failed_items.push((item.id, reason.clone()));
        }
    }

    let queue_len = project.render_queue.len();
    for idx in 0..queue_len {
        if project.render_queue[idx].status != RenderStatus::Queued {
            continue;
        }
        let item_snapshot = project.render_queue[idx].clone();
        let item_id = item_snapshot.id;
        let comp_id = item_snapshot.comp_id;

        if options.cancel.load(Ordering::Relaxed) {
            project.render_queue[idx].status = RenderStatus::Stopped;
            summary.stopped_items.push(item_id);
            continue;
        }

        let Some(comp) = project.comp_by_id(comp_id).cloned() else {
            let err = format!("Composition {comp_id} not found for render queue item {item_id}");
            project.render_queue[idx].status = RenderStatus::Failed(err.clone());
            summary.failed_items.push((item_id, err));
            continue;
        };

        // Check missing footage unless `allow_missing` is enabled
        if !options.allow_missing
            && let Err(reason) = check_missing_footage(project, &comp, &options.io_policy)
        {
            project.render_queue[idx].status = RenderStatus::Failed(reason.clone());
            summary.failed_items.push((item_id, reason));
            continue;
        }

        // Validate IoPolicy write permissions for all output modules and log path before rendering
        let (start_frame, end_frame) = compute_item_frame_range(project, &item_snapshot);
        let total_frames = end_frame.saturating_sub(start_frame).max(1);
        if let Err(reason) = check_io_policy_for_item(&item_snapshot, (start_frame, end_frame), &options.io_policy) {
            project.render_queue[idx].status = RenderStatus::Failed(reason.clone());
            summary.failed_items.push((item_id, reason));
            continue;
        }

        project.render_queue[idx].status = RenderStatus::Rendering;
        project.render_queue[idx].progress = 0.0;
        let started_at = Instant::now();
        let mut log_lines: Vec<String> = vec![
            format!("RattleFX Render Log — Item #{item_id} ('{}')", comp.name),
            format!("Resolution: {}x{} (divisor {})", comp.width, comp.height, item_snapshot.render_settings.resolution.divisor()),
        ];

        let fps_rate = item_snapshot.render_settings.frame_rate_override.unwrap_or(comp.frame_rate);
        let fps = fps_rate.as_f64().max(1.0);
        let divisor = item_snapshot.render_settings.resolution.divisor().max(1);
        let skip_existing = item_snapshot.render_settings.skip_existing_files;

        let needs_raster_frames = item_snapshot
            .output_modules
            .iter()
            .any(|m| !m.format.is_audio_only() && !matches!(m.format, OutputFormat::LottieJson | OutputFormat::DotLottie));
        let needs_buffered_frames = item_snapshot.output_modules.iter().any(|m| {
            !m.format.is_sequence()
                && !m.format.is_audio_only()
                && !matches!(m.format, OutputFormat::LottieJson | OutputFormat::DotLottie)
        });
        let needs_audio = item_snapshot
            .output_modules
            .iter()
            .any(|m| m.format.is_audio_only() || m.include_audio);

        let mut buffered_images: Vec<ImageF32> = Vec::new();
        let mut item_written: Vec<PathBuf> = Vec::new();
        let mut item_error: Option<String> = None;
        let mut cancelled = false;

        if needs_raster_frames {
            for f in start_frame..end_frame {
                if options.cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
                let local_idx = f - start_frame;

                // Skip Existing Files optimization when only writing image sequences and all targets already exist
                if skip_existing && !needs_buffered_frames {
                    let all_exist = item_snapshot.output_modules.iter().filter(|m| m.format.is_sequence()).all(|m| {
                        let p = format_sequence_frame_path(&m.output_path, f);
                        p.exists()
                    });
                    if all_exist {
                        summary.skipped_frames += 1;
                        let frac = (local_idx + 1) as f32 / total_frames as f32;
                        project.render_queue[idx].progress = frac;
                        on_progress(RenderProgress {
                            item_id,
                            comp_id,
                            comp_name: comp.name.clone(),
                            frame_index: f,
                            total_frames,
                            fraction: frac,
                            message: format!("Skipped existing frame {f}"),
                        });
                        continue;
                    }
                }

                let time_secs = f as f64 / fps;
                let mut frame = render_frame(comp_id, time_secs);
                if divisor > 1 && frame.width() > 0 && frame.height() > 0 {
                    let nw = (frame.width() / divisor).max(1);
                    let nh = (frame.height() / divisor).max(1);
                    frame.color = frame.color.resize_bilinear(nw, nh);
                }

                // Write any image-sequence output modules immediately per frame
                for om in &item_snapshot.output_modules {
                    if !om.format.is_sequence() {
                        continue;
                    }
                    let target = format_sequence_frame_path(&om.output_path, f);
                    if skip_existing && target.exists() {
                        summary.skipped_frames += 1;
                        continue;
                    }
                    let encoded = if om.format == OutputFormat::ExrSequence {
                        let mut exr_frame = frame.clone();
                        exr_frame.color = prepare_image_for_module(&frame.color, om);
                        let cs = om.color_space.unwrap_or(project.color_space);
                        let opts = ExrWriteOptions {
                            compression: ExrCompression::Zip,
                            pixel_type: if om.bit_depth <= 16 { ExrPixelType::Half } else { ExrPixelType::Float },
                            chromaticities: ExrChromaticities::for_color_space(cs),
                            pixel_aspect_ratio: comp.pixel_aspect as f32,
                            include_alpha: om.channels != OutputChannels::Rgb,
                        };
                        write_exr_frame(&exr_frame, &opts)
                    } else {
                        let prepared = prepare_image_for_module(&frame.color, om);
                        encode_still_for_format(om.format, &prepared, om.quality, om.channels != OutputChannels::Rgb)
                    };
                    match encoded.and_then(|bytes| options.io_policy.write_bytes(&target, &bytes)) {
                        Ok(written) => item_written.push(written),
                        Err(e) => {
                            item_error = Some(e);
                            break;
                        }
                    }
                }
                if item_error.is_some() {
                    break;
                }

                if needs_buffered_frames {
                    buffered_images.push(frame.color);
                }

                let frac = (local_idx + 1) as f32 / total_frames as f32;
                project.render_queue[idx].progress = frac;
                on_progress(RenderProgress {
                    item_id,
                    comp_id,
                    comp_name: comp.name.clone(),
                    frame_index: f,
                    total_frames,
                    fraction: frac,
                    message: format!("Rendered frame {}/{}", local_idx + 1, total_frames),
                });
            }
        }

        if cancelled {
            project.render_queue[idx].status = RenderStatus::Stopped;
            log_lines.push("Status: Stopped (cancelled by user)".to_string());
            write_render_log(&item_snapshot, &log_lines, &options.io_policy, &mut summary.warnings);
            summary.stopped_items.push(item_id);
            continue;
        }

        // Render audio clip once if any output module requests audio
        let audio_clip = if item_error.is_none() && needs_audio {
            let start_s = start_frame as f64 / fps;
            let end_s = end_frame as f64 / fps;
            render_audio(comp_id, start_s, end_s).or_else(|| {
                let first_om = &item_snapshot.output_modules[0];
                Some(AudioClip::silence(
                    first_om.audio_sample_rate.max(8000),
                    first_om.audio_channels.max(1),
                    (end_s - start_s).max(0.0),
                ))
            })
        } else {
            None
        };

        // Write single-file outputs (Video, GIF, Audio, Lottie / dotLottie)
        if item_error.is_none() {
            for om in &item_snapshot.output_modules {
                if options.cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
                if om.format.is_sequence() {
                    continue;
                }
                let encoded: Result<Vec<u8>, String> = match om.format {
                    OutputFormat::H264Mp4
                    | OutputFormat::HevcMp4
                    | OutputFormat::Av1Mp4
                    | OutputFormat::ProResMov
                    | OutputFormat::UncompressedMov
                    | OutputFormat::WebmVp9
                    | OutputFormat::WebmAv1 => {
                        let imgs: Vec<ImageF32> = buffered_images
                            .iter()
                            .map(|img| prepare_image_for_module(img, om))
                            .collect();
                        let a_ref = if om.include_audio { audio_clip.as_ref() } else { None };
                        encode_video(om.format, &imgs, a_ref, fps)
                    }
                    OutputFormat::AnimatedGif => {
                        let imgs: Vec<ImageF32> = buffered_images
                            .iter()
                            .map(|img| prepare_image_for_module(img, om))
                            .collect();
                        encode_gif(&imgs, &GifOptions { fps, repeat_count: None, speed: 10 })
                    }
                    OutputFormat::Wav => {
                        let clip = audio_clip
                            .as_ref()
                            .cloned()
                            .unwrap_or_else(|| AudioClip::silence(om.audio_sample_rate, om.audio_channels, total_frames as f64 / fps));
                        let fmt = if om.bit_depth >= 32 { WavSampleFormat::Float32 } else { WavSampleFormat::Pcm16 };
                        write_wav(&clip, fmt)
                    }
                    OutputFormat::Aiff => {
                        let clip = audio_clip
                            .as_ref()
                            .cloned()
                            .unwrap_or_else(|| AudioClip::silence(om.audio_sample_rate, om.audio_channels, total_frames as f64 / fps));
                        write_aiff(&clip)
                    }
                    OutputFormat::LottieJson => {
                        let report = export_comp_to_lottie(&comp, Some(project));
                        for w in report.warnings {
                            log_lines.push(format!("Lottie warning: {w}"));
                            summary.warnings.push(w);
                        }
                        Ok(report.json.into_bytes())
                    }
                    OutputFormat::DotLottie => match export_comp_to_dotlottie(&comp, Some(project)) {
                        Ok((zip, warns)) => {
                            for w in warns {
                                log_lines.push(format!("dotLottie warning: {w}"));
                                summary.warnings.push(w);
                            }
                            Ok(zip)
                        }
                        Err(e) => Err(e),
                    },
                    _ => continue,
                };

                match encoded.and_then(|bytes| options.io_policy.write_bytes(&om.output_path, &bytes)) {
                    Ok(written) => {
                        log_lines.push(format!("Wrote {} -> {}", om.format.name(), written.display()));
                        item_written.push(written);
                    }
                    Err(e) => {
                        item_error = Some(e);
                        break;
                    }
                }
            }
        }

        if cancelled {
            project.render_queue[idx].status = RenderStatus::Stopped;
            log_lines.push("Status: Stopped (cancelled)".to_string());
            write_render_log(&item_snapshot, &log_lines, &options.io_policy, &mut summary.warnings);
            summary.stopped_items.push(item_id);
            continue;
        }

        if let Some(err) = item_error {
            project.render_queue[idx].status = RenderStatus::Failed(err.clone());
            log_lines.push(format!("Status: Failed — {err}"));
            write_render_log(&item_snapshot, &log_lines, &options.io_policy, &mut summary.warnings);
            summary.failed_items.push((item_id, err));
            continue;
        }

        // Success: update item metadata, execute post-render actions, and write log!
        let elapsed = started_at.elapsed().as_secs_f64();
        let primary_output = item_written.first().cloned().or_else(|| {
            item_snapshot.output_modules.first().map(|m| m.output_path.clone())
        });
        project.render_queue[idx].status = RenderStatus::Done;
        project.render_queue[idx].progress = 1.0;
        project.render_queue[idx].last_output = primary_output.clone();

        for om in &item_snapshot.output_modules {
            let target_path = if om.format.is_sequence() {
                format_sequence_frame_path(&om.output_path, start_frame)
            } else {
                om.output_path.clone()
            };
            apply_post_render_action(project, comp_id, &comp.name, comp.width, comp.height, comp.duration, fps_rate, om, &target_path);
        }

        log_lines.push(format!("Status: Done ({total_frames} frames in {elapsed:.3}s)"));
        write_render_log(&item_snapshot, &log_lines, &options.io_policy, &mut summary.warnings);

        summary.written_files.extend(item_written);
        summary.completed_items.push(item_id);
    }

    summary
}

fn prepare_image_for_module(img: &ImageF32, om: &OutputModule) -> ImageF32 {
    let mut out = img.clone();
    match om.channels {
        OutputChannels::Rgb => {
            for px in out.data.chunks_exact_mut(4) {
                px[3] = 1.0;
            }
        }
        OutputChannels::Alpha => {
            for px in out.data.chunks_exact_mut(4) {
                let a = px[3];
                px[0] = a;
                px[1] = a;
                px[2] = a;
                px[3] = 1.0;
            }
        }
        OutputChannels::RgbAlpha => {
            if om.premultiplied {
                out.premultiply();
            }
        }
    }
    if om.color_space == Some(ColorSpace::Srgb) {
        // Keep values clean for 8-bit outputs without altering linear EXR
    }
    out
}

fn check_missing_footage(project: &Project, comp: &crate::model::Comp, io: &IoPolicy) -> Result<(), String> {
    for layer in &comp.layers {
        if layer.kind == LayerKind::Footage
            && let Some(fid) = layer.source_id
            && let Some(foot) = project.footage_by_id(fid)
            && foot.cached_image.is_none()
            && foot.cached_audio.is_none()
        {
            let active = foot.active_path();
            if active.as_os_str().is_empty() || !path_exists_with_policy(active, io) {
                return Err(format!(
                    "Missing footage '{}' ({}) referenced by layer '{}'; pass allow_missing=true to render with placeholders",
                    foot.name,
                    active.display(),
                    layer.name
                ));
            }
        }
    }
    Ok(())
}

fn path_exists_with_policy(path: &Path, io: &IoPolicy) -> bool {
    match io.check_read(path) {
        Ok(resolved) => resolved.exists(),
        Err(_) => false,
    }
}

fn check_io_policy_for_item(
    item: &crate::model::RenderQueueItem,
    range: (u64, u64),
    io: &IoPolicy,
) -> Result<(), String> {
    for om in &item.output_modules {
        if om.format.is_sequence() {
            let first = format_sequence_frame_path(&om.output_path, range.0);
            io.check_write(&first)?;
        } else {
            io.check_write(&om.output_path)?;
        }
    }
    if let Some(ref log_path) = item.log_path
        && !log_path.as_os_str().is_empty()
    {
        io.check_write(log_path)?;
    }
    Ok(())
}

fn apply_post_render_action(
    project: &mut Project,
    comp_id: u64,
    comp_name: &str,
    width: u32,
    height: u32,
    duration: f64,
    fps: crate::model::FrameRate,
    om: &OutputModule,
    output_path: &Path,
) {
    match om.post_render_action {
        PostRenderAction::None => {}
        PostRenderAction::Import | PostRenderAction::ImportAndReplaceUsage => {
            let new_id = project.alloc_uid();
            let kind = if om.format.is_audio_only() {
                FootageKind::Audio
            } else if om.format.is_sequence() {
                FootageKind::Still
            } else {
                FootageKind::Video
            };
            let mut item = FootageItem::new(new_id, format!("{comp_name} (Rendered)"), output_path.to_path_buf(), kind);
            item.width = width;
            item.height = height;
            item.duration = duration;
            item.frame_rate = fps;
            item.is_sequence = om.format.is_sequence();
            item.has_audio = om.include_audio || om.format.is_audio_only();
            project.add_item(ProjectItem::Footage(item));

            if om.post_render_action == PostRenderAction::ImportAndReplaceUsage {
                for pitem in &mut project.items {
                    if let ProjectItem::Comp(c) = pitem
                        && c.id != comp_id
                    {
                        for layer in &mut c.layers {
                            if layer.kind == LayerKind::Precomp && layer.source_id == Some(comp_id) {
                                layer.kind = LayerKind::Footage;
                                layer.source_id = Some(new_id);
                            }
                        }
                    }
                }
            }
        }
        PostRenderAction::SetProxy => {
            // Attach rendered file as proxy on matching footage item if present, or register as imported proxy footage.
            if let Some(f) = project.footage_by_id_mut(comp_id) {
                f.proxy_path = Some(output_path.to_path_buf());
                f.use_proxy = true;
            } else {
                let new_id = project.alloc_uid();
                let mut item = FootageItem::new(new_id, format!("{comp_name} (Proxy)"), output_path.to_path_buf(), FootageKind::Video);
                item.proxy_path = Some(output_path.to_path_buf());
                item.use_proxy = true;
                item.width = width;
                item.height = height;
                item.duration = duration;
                item.frame_rate = fps;
                project.add_item(ProjectItem::Footage(item));
            }
        }
    }
}

fn write_render_log(
    item: &crate::model::RenderQueueItem,
    lines: &[String],
    io: &IoPolicy,
    warnings: &mut Vec<String>,
) {
    let Some(ref log_path) = item.log_path else { return };
    if log_path.as_os_str().is_empty() {
        return;
    }
    let content = format!("{}\n", lines.join("\n"));
    if let Err(e) = io.write_string(log_path, &content) {
        // Per file-format-parity.md: media render can succeed even if log update fails.
        warnings.push(format!("Render log write failed for item {}: {e}", item.id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FrameRate, Layer, RenderQueueItem};

    #[test]
    fn render_queue_executes_mp4_exr_lottie_and_enforces_protection_and_skip_and_cancel() {
        let base = std::env::temp_dir().join(format!("rfx_rq_runner_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        let mut proj = Project::new("Delivery");
        let comp_id = proj.create_comp("Shot01", 32, 32, FrameRate::FPS_24, 0.125); // 3 frames
        proj.comp_by_id_mut(comp_id)
            .unwrap()
            .layers
            .push(Layer::new_solid(5, "BG", 32, 32, [0.2, 0.4, 0.8, 1.0], 0.125));

        // Item 1: H.264 MP4 + log + PostRenderAction::Import
        let mp4_path = base.join("shot01.mp4");
        let log_path = base.join("shot01.log");
        let mut item1 = RenderQueueItem::new(1, comp_id, &mp4_path, OutputFormat::H264Mp4);
        item1.output_modules[0].post_render_action = PostRenderAction::Import;
        item1.log_path = Some(log_path.clone());

        // Item 2: OpenEXR sequence with Skip Existing Files
        let exr_pat = base.join("exr/shot_[####].exr");
        let mut item2 = RenderQueueItem::new(2, comp_id, &exr_pat, OutputFormat::ExrSequence);
        item2.render_settings.skip_existing_files = true;
        // Pre-create frame 0 so Skip Existing Files skips it!
        std::fs::create_dir_all(base.join("exr")).unwrap();
        std::fs::write(base.join("exr/shot_0000.exr"), b"existing").unwrap();

        // Item 3: Lottie JSON export
        let lottie_path = base.join("shot01.json");
        let item3 = RenderQueueItem::new(3, comp_id, &lottie_path, OutputFormat::LottieJson);

        proj.render_queue = vec![item1, item2, item3];

        let opts = RenderQueueOptions {
            io_policy: IoPolicy::confined(&base, &base).unwrap(),
            allow_missing: true,
            cancel: Arc::new(AtomicBool::new(false)),
            base_dir: Some(base.clone()),
        };

        let mut progress_events = 0usize;
        let summary = run_render_queue(
            &mut proj,
            &opts,
            |_cid, t| {
                let mut rf = RenderFrame::from_image(ImageF32::filled(32, 32, [t as f32 + 1.5, 0.5, 0.25, 1.0]));
                rf.ensure_depth().fill(4.0);
                rf
            },
            |_prog| {
                progress_events += 1;
            },
        );

        assert_eq!(summary.completed_items, vec![1, 2, 3]);
        assert!(summary.failed_items.is_empty());
        assert!(summary.skipped_frames >= 1);
        assert!(progress_events >= 6);
        assert!(mp4_path.exists());
        assert!(log_path.exists());
        assert!(lottie_path.exists());
        // Frame 0 was preserved untouched by Skip Existing Files, frame 1 was written as EXR!
        assert_eq!(std::fs::read(base.join("exr/shot_0000.exr")).unwrap(), b"existing");
        assert_eq!(&std::fs::read(base.join("exr/shot_0001.exr")).unwrap()[0..4], &[0x76, 0x2f, 0x31, 0x01]);

        // Because Item 1 used PostRenderAction::Import, re-queueing the same mp4_path is now REFUSED by Render Source Protection!
        proj.render_queue[0].status = RenderStatus::Queued;
        let summary2 = run_render_queue(&mut proj, &opts, |_, _| RenderFrame::new(32, 32), |_| {});
        assert_eq!(summary2.failed_items.len(), 1);
        assert!(summary2.failed_items[0].1.contains("Render Source Protection"));

        // Cancellation test
        let cancel_flag = Arc::new(AtomicBool::new(true));
        let mut cancel_item = RenderQueueItem::new(9, comp_id, base.join("cancelled.mp4"), OutputFormat::H264Mp4);
        cancel_item.status = RenderStatus::Queued;
        proj.render_queue.push(cancel_item);
        let cancel_opts = RenderQueueOptions { cancel: cancel_flag, ..opts };
        let summary3 = run_render_queue(&mut proj, &cancel_opts, |_, _| RenderFrame::new(32, 32), |_| {});
        assert_eq!(summary3.stopped_items, vec![9]);

        let _ = std::fs::remove_dir_all(&base);
    }
}
