//! Full 2D/3D composition rendering pipeline:
//! - Nested Precomps (Collapse Transformations, Time Remapping, Time Stretch, Time Reverse)
//! - Motion Blur shutter sub-frame accumulation
//! - Adjustment Layers & Track Mattes (Alpha, AlphaInverted, Luma, LumaInverted)
//! - Full 2D & 3D Parenting chains with cycle protection
//! - Intersecting 3D card & OBJ/STL mesh bins with lights, soft ray-traced shadows, and Depth of Field
//! - Puppet Pin deformation, Bezier Masks, Effects stack (`EffectRunner`), 9 Layer Styles, and all 38 Blend Modes
//! - Multi-channel `RenderFrame` output (`color`, `depth`, `object_ids`, `normals`).

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};

use rayon::prelude::*;

use crate::effects::scale_effect_params_for_resolution;
use crate::effects::types::EffectContext;
use crate::gpu::{RenderBackend, with_backend};
use crate::model::kernels::{RenderQuality, with_quality};
use crate::model::{
    BlendMode, Comp, FootageKind, ImageF32, Layer, LayerKind, Project, ProjectItem, PropValue,
    Property, RenderFrame, TrackMatteType,
};
use crate::puppet::deform_image_with_puppet;
use crate::render3d::{
    CameraView, LayerCard3D, Mat4, Mesh3D, Scene3DOptions, build_camera_state,
    build_layer_world_matrix, collect_scene_lights, eval_layer_local_matrix, load_obj_file,
    load_stl_file, render_3d_scene, resolve_material,
};
use crate::text::render_text_layer_auto_scaled;

use super::blend38::composite_image_blend;
use super::masks::{apply_masks_to_image_scaled, apply_track_matte};
use super::shapes::{Mat2D, render_shape_layer_scaled};
use super::styles::apply_layer_styles_scaled;

/// Options controlling composition frame rendering.
#[derive(Clone, Debug)]
pub struct RenderOptions {
    pub resolution_scale: f32,
    pub camera_view: CameraView,
    pub draft_3d: bool,
    pub motion_blur: bool,
    pub show_wireframes: bool,
    pub eval_expressions: bool,
    pub quality: RenderQuality,
    pub backend: RenderBackend,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            resolution_scale: 1.0,
            camera_view: CameraView::ActiveCamera,
            draft_3d: false,
            motion_blur: false,
            show_wireframes: false,
            eval_expressions: true,
            quality: RenderQuality::Full,
            backend: RenderBackend::Auto,
        }
    }
}

/// Callback executing a single visual effect by ID, cleanly decoupling `compositor` from `effects`.
pub type EffectRunner<'a> =
    &'a dyn Fn(&str, &HashMap<String, PropValue>, &ImageF32, &EffectContext<'_>) -> ImageF32;

/// Optional callback evaluating a property's JS expression, cleanly decoupling `compositor` from `expr`.
pub type ExprEvalFn<'a> = &'a dyn Fn(&Project, &Comp, &Layer, &Property, f64) -> Option<PropValue>;

/// Renders a single frame of composition `comp_id` at `time` seconds into a multi-channel `RenderFrame`.
pub fn render_comp_frame(
    project: &Project,
    comp_id: u64,
    time: f64,
    opts: &RenderOptions,
    effect_runner: EffectRunner<'_>,
    expr_eval: Option<ExprEvalFn<'_>>,
) -> RenderFrame {
    let _p = crate::profile::scope(|| {
        format!(
            "FRAME comp {comp_id} @ {time:.3}s scale {} {:?} {:?}",
            opts.resolution_scale, opts.quality, opts.backend
        )
    });
    // Warm the global font library on the pool while lower layers render, so the first text
    // layer doesn't stall the frame on font discovery + parsing.
    if project.comps().any(|c| c.layers.iter().any(|l| l.kind == LayerKind::Text)) {
        rayon::spawn(|| {
            let _ = crate::text::font::global_font_library();
        });
    }
    let effective_backend = match opts.backend {
        RenderBackend::Auto => crate::gpu::active_backend(),
        explicit => explicit,
    };
    with_backend(effective_backend, || {
        with_quality(opts.quality, || {
            let mut visited = HashSet::new();
            render_comp_recursive(project, comp_id, time, opts, effect_runner, expr_eval, 0, &mut visited)
        })
    })
}

#[allow(clippy::too_many_arguments)]
fn render_comp_recursive(
    project: &Project,
    comp_id: u64,
    time: f64,
    opts: &RenderOptions,
    effect_runner: EffectRunner<'_>,
    expr_eval: Option<ExprEvalFn<'_>>,
    depth: u32,
    visited: &mut HashSet<u64>,
) -> RenderFrame {
    let Some(comp) = project.comp_by_id(comp_id) else {
        return RenderFrame::new(1, 1);
    };

    let scale = opts.resolution_scale.clamp(0.05, 4.0);
    let out_w = ((comp.width as f32) * scale).round().max(1.0) as u32;
    let out_h = ((comp.height as f32) * scale).round().max(1.0) as u32;

    if depth >= 8 || !visited.insert(comp_id) {
        return RenderFrame::new(out_w, out_h);
    }

    // Initialize frame with comp background color (at depth 0; nested precomps start transparent!).
    let mut frame = if depth == 0 {
        let bg = [
            comp.bg_color[0] as f32,
            comp.bg_color[1] as f32,
            comp.bg_color[2] as f32,
            comp.bg_color[3] as f32,
        ];
        RenderFrame::from_image(ImageF32::filled(out_w, out_h, bg))
    } else {
        RenderFrame::new(out_w, out_h)
    };
    frame.ensure_object_ids();

    let has_solo = comp.has_solo_layers();

    // Identify implicit track matte sources (layers directly above a layer with track_matte != None
    // and track_matte_layer_id == None) so we don't double-render hidden matte sources.
    let mut implicit_matte_indices: HashSet<usize> = HashSet::new();
    for (idx, layer) in comp.layers.iter().enumerate() {
        if layer.track_matte != TrackMatteType::None && layer.track_matte_layer_id.is_none() && idx > 0 {
            implicit_matte_indices.insert(idx - 1);
        }
    }

    let mut aux_layers: HashMap<u64, ImageF32> = HashMap::new();
    let lights = collect_scene_lights(comp, time);
    let mut pending_3d_cards: Vec<LayerCard3D> = Vec::new();
    let mut rendered_any_3d = false;

    // Composite bottom-to-top (AE layer stack: index 0 is topmost).
    for idx in (0..comp.layers.len()).rev() {
        let layer = &comp.layers[idx];

        if matches!(layer.kind, LayerKind::Camera | LayerKind::Light | LayerKind::Null) {
            continue;
        }
        if depth > 0 && (layer.guide_layer || layer.kind == LayerKind::Guide) {
            continue;
        }
        if implicit_matte_indices.contains(&idx) {
            continue;
        }
        if !layer.enabled || !layer.is_active_at(time) {
            continue;
        }
        if has_solo && !layer.solo {
            continue;
        }

        // Handle Collapse Transformations for 3D Precomps directly into the parent 3D bin!
        if layer.kind == LayerKind::Precomp
            && layer.collapse_transform
            && layer.is_3d
            && let Some(sub_id) = layer.source_id
            && let Some(sub_comp) = project.comp_by_id(sub_id)
            && sub_comp.layers.iter().any(|l| l.is_3d && !matches!(l.kind, LayerKind::Camera | LayerKind::Light))
        {
            let parent_mat = layer_world_matrix_with_expr(project, comp, layer.uid, time, opts, expr_eval);
            let sub_time = layer.source_time_at(time);
            collect_collapsed_3d_precomp(
                project,
                sub_comp,
                parent_mat,
                sub_time,
                opts,
                effect_runner,
                expr_eval,
                depth + 1,
                visited,
                &mut pending_3d_cards,
            );
            continue;
        }

        // If this is a 3D layer (and not an adjustment layer), accumulate into the current 3D bin.
        if layer.is_3d && !layer.adjustment_layer && layer.kind != LayerKind::Adjustment {
            if let Some(card) = build_3d_card_for_layer(
                project,
                comp,
                layer,
                idx,
                time,
                opts,
                effect_runner,
                expr_eval,
                depth,
                visited,
                &frame,
                &aux_layers,
            ) {
                pending_3d_cards.push(card);
            }
            continue;
        }

        // Flush any accumulated 3D bin before rendering a 2D or Adjustment layer!
        if !pending_3d_cards.is_empty() {
            let _p = crate::profile::scope(|| format!("3d bin ({} cards)", pending_3d_cards.len()));
            flush_3d_bin(comp, &pending_3d_cards, &lights, out_w, out_h, scale, time, opts, &mut frame);
            pending_3d_cards.clear();
            rendered_any_3d = true;
        }

        // Adjustment Layer: runs effects on the current composite underneath!
        if layer.adjustment_layer || layer.kind == LayerKind::Adjustment {
            apply_adjustment_layer(
                project,
                comp,
                layer,
                idx,
                out_w,
                out_h,
                scale,
                time,
                opts,
                effect_runner,
                expr_eval,
                depth,
                visited,
                &mut frame,
                &aux_layers,
            );
            continue;
        }

        // Render 2D Layer (with optional Motion Blur shutter accumulation!).
        let _layer_prof = crate::profile::scope(|| format!("layer total `{}` (depth {depth})", layer.name));
        let use_mb = opts.motion_blur && comp.motion_blur_enabled && layer.motion_blur;
        let rendered_comp_space = if use_mb {
            render_2d_layer_motion_blurred(
                project,
                comp,
                layer,
                idx,
                out_w,
                out_h,
                scale,
                time,
                opts,
                effect_runner,
                expr_eval,
                depth,
                visited,
                &frame,
                &aux_layers,
            )
        } else {
            render_2d_layer_at_time(
                project,
                comp,
                layer,
                idx,
                out_w,
                out_h,
                scale,
                time,
                opts,
                effect_runner,
                expr_eval,
                depth,
                visited,
                &frame,
                &aux_layers,
            )
        };

        let mut layer_img = rendered_comp_space;

        // Apply Layer Styles in comp space (so drop shadows & outer glows aren't clipped to layer bounds).
        if !layer.layer_styles.is_empty() {
            let _p = crate::profile::scope(|| format!("  layer styles `{}`", layer.name));
            layer_img = apply_layer_styles_scaled(&layer_img, &layer.layer_styles, comp.global_light, time, scale);
        }

        // Apply Track Matte if configured.
        if layer.track_matte != TrackMatteType::None {
            if let Some(matte_img) = render_track_matte_source(
                project,
                comp,
                idx,
                out_w,
                out_h,
                scale,
                time,
                opts,
                effect_runner,
                expr_eval,
                depth,
                visited,
                &frame,
                &aux_layers,
            ) {
                apply_track_matte(&mut layer_img, &matte_img, layer.track_matte);
            }
        }

        // Composite onto frame with layer's BlendMode & evaluated opacity.
        let opacity = (eval_prop_f64(project, comp, layer, &layer.transform.opacity, time, opts, expr_eval, 100.0)
            * 0.01)
            .clamp(0.0, 1.0) as f32;
        let frame_seed = (time * comp.frame_rate.as_f64()).round() as i64;
        let _p = crate::profile::scope(|| format!("  blend+ids `{}`", layer.name));
        composite_image_blend(
            &mut frame.color,
            &layer_img,
            layer.blend_mode,
            opacity,
            (frame_seed as u32).wrapping_add(layer.uid as u32),
        );

        // Record Cryptomatte / object IDs where layer contributes opaque coverage.
        if let Some(ref mut ids) = frame.object_ids {
            let uid32 = layer.uid as u32;
            ids.par_iter_mut().zip(layer_img.data.par_chunks_exact(4)).for_each(|(id, px)| {
                if px[3] * opacity > 0.25 {
                    *id = uid32;
                }
            });
        }

        // Store in aux_layers for subsequent layers' Displacement / Set Matte / etc. effects
        // (moved, not cloned: the composite above only needed a borrow).
        aux_layers.insert(layer.uid, layer_img);
    }

    // Flush trailing 3D bin (or wireframe-only view if requested).
    if !pending_3d_cards.is_empty()
        || (opts.show_wireframes && !rendered_any_3d && (opts.camera_view != CameraView::ActiveCamera || !lights.is_empty()))
    {
        let _p = crate::profile::scope(|| format!("3d bin trailing ({} cards)", pending_3d_cards.len()));
        flush_3d_bin(comp, &pending_3d_cards, &lights, out_w, out_h, scale, time, opts, &mut frame);
    }

    visited.remove(&comp_id);
    frame
}

#[allow(clippy::too_many_arguments)]
fn flush_3d_bin(
    comp: &Comp,
    cards: &[LayerCard3D],
    lights: &[crate::render3d::ResolvedLight],
    out_w: u32,
    out_h: u32,
    scale: f32,
    time: f64,
    opts: &RenderOptions,
    frame: &mut RenderFrame,
) {
    let camera = build_camera_state(comp, opts.camera_view, out_w, out_h, time);
    // Adjust camera zoom slightly if resolution_scale != 1 so FOV matches full-res comp identically.
    let mut cam = camera;
    if (scale - 1.0).abs() > 1e-4 {
        cam.zoom *= scale;
    }
    let scene_opts = Scene3DOptions {
        width: out_w,
        height: out_h,
        camera_view: opts.camera_view,
        draft_3d: opts.draft_3d,
        show_wireframes: opts.show_wireframes,
        shadow_samples: if opts.draft_3d {
            1
        } else if opts.quality == RenderQuality::Draft {
            3
        } else {
            9
        },
    };
    render_3d_scene(cards, lights, &cam, &scene_opts, frame);
}

#[allow(clippy::too_many_arguments)]
fn collect_collapsed_3d_precomp(
    project: &Project,
    sub_comp: &Comp,
    parent_mat: Mat4,
    sub_time: f64,
    opts: &RenderOptions,
    effect_runner: EffectRunner<'_>,
    expr_eval: Option<ExprEvalFn<'_>>,
    depth: u32,
    visited: &mut HashSet<u64>,
    out_cards: &mut Vec<LayerCard3D>,
) {
    if depth >= 8 || !visited.insert(sub_comp.id) {
        return;
    }
    let dummy_frame = RenderFrame::new(sub_comp.width.max(1), sub_comp.height.max(1));
    let empty_aux = HashMap::new();
    let has_solo = sub_comp.has_solo_layers();
    for (idx, sub_layer) in sub_comp.layers.iter().enumerate().rev() {
        if !sub_layer.enabled
            || !sub_layer.is_active_at(sub_time)
            || (has_solo && !sub_layer.solo)
            || sub_layer.guide_layer
            || matches!(sub_layer.kind, LayerKind::Camera | LayerKind::Light | LayerKind::Null | LayerKind::Guide)
        {
            continue;
        }
        if let Some(mut card) = build_3d_card_for_layer(
            project,
            sub_comp,
            sub_layer,
            idx,
            sub_time,
            opts,
            effect_runner,
            expr_eval,
            depth,
            visited,
            &dummy_frame,
            &empty_aux,
        ) {
            card.world_matrix = parent_mat.mul(&card.world_matrix);
            out_cards.push(card);
        }
    }
    visited.remove(&sub_comp.id);
}

#[allow(clippy::too_many_arguments)]
fn build_3d_card_for_layer(
    project: &Project,
    comp: &Comp,
    layer: &Layer,
    layer_idx: usize,
    time: f64,
    opts: &RenderOptions,
    effect_runner: EffectRunner<'_>,
    expr_eval: Option<ExprEvalFn<'_>>,
    depth: u32,
    visited: &mut HashSet<u64>,
    frame: &RenderFrame,
    aux_layers: &HashMap<u64, ImageF32>,
) -> Option<LayerCard3D> {
    // Check if this Footage layer is a 3D OBJ/STL mesh!
    let mesh3d = load_layer_mesh3d(project, layer);

    let req_scale = opts.resolution_scale.clamp(0.05, 4.0);
    let (mut img, scaled_origin, eval_scale) = render_layer_local_source(
        project,
        comp,
        layer,
        layer_idx,
        req_scale,
        time,
        opts,
        effect_runner,
        expr_eval,
        depth,
        visited,
        frame,
        aux_layers,
    );

    if img.is_empty() && mesh3d.is_none() {
        return None;
    }

    if !layer.layer_styles.is_empty() && !img.is_empty() {
        img = apply_layer_styles_scaled(&img, &layer.layer_styles, comp.global_light, time, eval_scale);
    }

    let inv_s = 1.0 / eval_scale;
    let local_origin = [scaled_origin[0] * inv_s, scaled_origin[1] * inv_s];
    let mut world_matrix = layer_world_matrix_with_expr(project, comp, layer.uid, time, opts, expr_eval);
    if local_origin[0].abs() > 1e-4 || local_origin[1].abs() > 1e-4 {
        world_matrix = world_matrix.mul(&Mat4::translate(-local_origin[0], -local_origin[1], 0.0));
    }

    let anc = eval_prop_vec3(project, comp, layer, &layer.transform.anchor_point, time, opts, expr_eval);
    let opacity = (eval_prop_f64(project, comp, layer, &layer.transform.opacity, time, opts, expr_eval, 100.0) * 0.01)
        .clamp(0.0, 1.0) as f32;
    let material = resolve_material(&layer.material, time);

    let w = (img.width.max(1) as f32) * inv_s;
    let h = (img.height.max(1) as f32) * inv_s;

    Some(LayerCard3D {
        layer_uid: layer.uid,
        image: img,
        world_matrix,
        width: w,
        height: h,
        anchor: [anc[0] as f32, anc[1] as f32, anc[2] as f32],
        opacity,
        blend_mode: layer.blend_mode,
        material,
        mesh3d,
    })
}

fn load_layer_mesh3d(project: &Project, layer: &Layer) -> Option<Mesh3D> {
    if layer.kind != LayerKind::Footage {
        return None;
    }
    let sid = layer.source_id?;
    let footage = project.footage_by_id(sid)?;
    if footage.kind != FootageKind::Model3D {
        return None;
    }
    let path = footage.active_path();
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "obj" => load_obj_file(path).ok(),
        "stl" => load_stl_file(path).ok(),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_adjustment_layer(
    project: &Project,
    comp: &Comp,
    layer: &Layer,
    layer_idx: usize,
    out_w: u32,
    out_h: u32,
    scale: f32,
    time: f64,
    opts: &RenderOptions,
    effect_runner: EffectRunner<'_>,
    expr_eval: Option<ExprEvalFn<'_>>,
    depth: u32,
    visited: &mut HashSet<u64>,
    frame: &mut RenderFrame,
    aux_layers: &HashMap<u64, ImageF32>,
) {
    if !layer.effects_active || layer.effects.is_empty() {
        return;
    }

    let mut adjusted = frame.color.clone();
    for eff in &layer.effects {
        if !eff.enabled {
            continue;
        }
        let mut params = eval_effect_params(project, comp, layer, eff, time, opts, expr_eval);
        if (scale - 1.0).abs() > 1e-4 {
            scale_effect_params_for_resolution(&eff.effect_id, &mut params, scale);
        }
        let ctx = EffectContext {
            time,
            fps: comp.frame_rate.as_f64(),
            comp_width: out_w,
            comp_height: out_h,
            layer_index: layer_idx,
            frame,
            aux_layers,
            prev_frames: &[],
            seed: layer.uid ^ eff.uid,
        };
        adjusted = effect_runner(&eff.effect_id, &params, &adjusted, &ctx);
    }

    // Apply adjustment layer's masks (scaled to output resolution if needed).
    if !layer.masks.is_empty() {
        apply_masks_to_image_scaled(&mut adjusted, &layer.masks, time, scale);
    }

    // Apply track matte if any.
    if layer.track_matte != TrackMatteType::None {
        if let Some(matte_img) = render_track_matte_source(
            project,
            comp,
            layer_idx,
            out_w,
            out_h,
            scale,
            time,
            opts,
            effect_runner,
            expr_eval,
            depth,
            visited,
            frame,
            aux_layers,
        ) {
            apply_track_matte(&mut adjusted, &matte_img, layer.track_matte);
        }
    }

    let opacity = (eval_prop_f64(project, comp, layer, &layer.transform.opacity, time, opts, expr_eval, 100.0) * 0.01)
        .clamp(0.0, 1.0) as f32;

    if layer.blend_mode == BlendMode::Normal && layer.masks.is_empty() && layer.track_matte == TrackMatteType::None {
        // Blend directly between original frame and adjusted result by opacity.
        let w = frame.color.width as usize;
        frame
            .color
            .data
            .par_chunks_mut(w * 4)
            .enumerate()
            .for_each(|(y, dst_row)| {
                let src_row = &adjusted.data[y * w * 4..(y + 1) * w * 4];
                for i in 0..w * 4 {
                    dst_row[i] = dst_row[i] + (src_row[i] - dst_row[i]) * opacity;
                }
            });
    } else {
        composite_image_blend(&mut frame.color, &adjusted, layer.blend_mode, opacity, layer.uid as u32);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_track_matte_source(
    project: &Project,
    comp: &Comp,
    layer_idx: usize,
    out_w: u32,
    out_h: u32,
    scale: f32,
    time: f64,
    opts: &RenderOptions,
    effect_runner: EffectRunner<'_>,
    expr_eval: Option<ExprEvalFn<'_>>,
    depth: u32,
    visited: &mut HashSet<u64>,
    frame: &RenderFrame,
    aux_layers: &HashMap<u64, ImageF32>,
) -> Option<ImageF32> {
    let layer = &comp.layers[layer_idx];
    let matte_idx = if let Some(mid) = layer.track_matte_layer_id {
        comp.layers.iter().position(|l| l.uid == mid)?
    } else if layer_idx > 0 {
        layer_idx - 1
    } else {
        return None;
    };
    let matte_layer = &comp.layers[matte_idx];
    if !matte_layer.is_active_at(time) {
        return Some(ImageF32::new(out_w, out_h));
    }
    let mut img = render_2d_layer_at_time(
        project,
        comp,
        matte_layer,
        matte_idx,
        out_w,
        out_h,
        scale,
        time,
        opts,
        effect_runner,
        expr_eval,
        depth,
        visited,
        frame,
        aux_layers,
    );
    let op = (eval_prop_f64(project, comp, matte_layer, &matte_layer.transform.opacity, time, opts, expr_eval, 100.0)
        * 0.01)
        .clamp(0.0, 1.0) as f32;
    if op < 1.0 {
        for px in img.data.chunks_exact_mut(4) {
            px[3] *= op;
        }
    }
    Some(img)
}

#[allow(clippy::too_many_arguments)]
fn render_2d_layer_motion_blurred(
    project: &Project,
    comp: &Comp,
    layer: &Layer,
    layer_idx: usize,
    out_w: u32,
    out_h: u32,
    scale: f32,
    time: f64,
    opts: &RenderOptions,
    effect_runner: EffectRunner<'_>,
    expr_eval: Option<ExprEvalFn<'_>>,
    depth: u32,
    visited: &mut HashSet<u64>,
    frame: &RenderFrame,
    aux_layers: &HashMap<u64, ImageF32>,
) -> ImageF32 {
    let samples = comp.motion_blur_samples.clamp(2, 16) as usize;
    let frame_dur = comp.frame_rate.frame_duration();
    let shutter_dur = frame_dur * (comp.shutter_angle / 360.0);
    let phase_off = frame_dur * (comp.shutter_phase / 360.0);

    let mut acc = vec![0.0_f32; (out_w as usize) * (out_h as usize) * 4];
    let inv_n = 1.0 / samples as f32;

    for s in 0..samples {
        let frac = s as f64 / (samples - 1) as f64;
        let t_s = time + phase_off + shutter_dur * frac;
        let sub = render_2d_layer_at_time(
            project,
            comp,
            layer,
            layer_idx,
            out_w,
            out_h,
            scale,
            t_s,
            opts,
            effect_runner,
            expr_eval,
            depth,
            visited,
            frame,
            aux_layers,
        );
        // Accumulate premultiplied RGB + alpha so transparent samples don't bleed black halos!
        for (dst, src) in acc.chunks_exact_mut(4).zip(sub.data.chunks_exact(4)) {
            let a = src[3].clamp(0.0, 1.0);
            dst[0] += src[0] * a * inv_n;
            dst[1] += src[1] * a * inv_n;
            dst[2] += src[2] * a * inv_n;
            dst[3] += a * inv_n;
        }
    }

    // Unpremultiply accumulated buffer back to straight alpha.
    for px in acc.chunks_exact_mut(4) {
        if px[3] > 1e-6 {
            let inv_a = 1.0 / px[3];
            px[0] *= inv_a;
            px[1] *= inv_a;
            px[2] *= inv_a;
        } else {
            px[0] = 0.0;
            px[1] = 0.0;
            px[2] = 0.0;
            px[3] = 0.0;
        }
    }
    ImageF32 { width: out_w, height: out_h, data: acc }
}

#[allow(clippy::too_many_arguments)]
fn render_2d_layer_at_time(
    project: &Project,
    comp: &Comp,
    layer: &Layer,
    layer_idx: usize,
    out_w: u32,
    out_h: u32,
    scale: f32,
    time: f64,
    opts: &RenderOptions,
    effect_runner: EffectRunner<'_>,
    expr_eval: Option<ExprEvalFn<'_>>,
    depth: u32,
    visited: &mut HashSet<u64>,
    frame: &RenderFrame,
    aux_layers: &HashMap<u64, ImageF32>,
) -> ImageF32 {
    let (local_img, local_origin, eval_scale) = render_layer_local_source(
        project,
        comp,
        layer,
        layer_idx,
        scale,
        time,
        opts,
        effect_runner,
        expr_eval,
        depth,
        visited,
        frame,
        aux_layers,
    );
    if local_img.is_empty() {
        return ImageF32::new(out_w, out_h);
    }

    // Build full 2D world matrix: scaled local pixels -> full-res layer coords -> comp -> scaled output.
    let world_2d = layer_world_matrix_2d_with_expr(project, comp, layer.uid, time, opts, expr_eval);
    let to_out = if (eval_scale - 1.0).abs() <= 1e-4 {
        Mat2D::scale(scale, scale)
            .mul(world_2d)
            .mul(Mat2D::translate(-local_origin[0], -local_origin[1]))
    } else {
        let inv_eval = 1.0 / eval_scale;
        Mat2D::scale(scale, scale)
            .mul(world_2d)
            .mul(Mat2D::scale(inv_eval, inv_eval))
            .mul(Mat2D::translate(-local_origin[0], -local_origin[1]))
    };

    let _p = crate::profile::scope(|| {
        format!(
            "  warp `{}` {}x{} -> {out_w}x{out_h} [{:.3} {:.3} {:.3} {:.3} | {:.3} {:.3}]",
            layer.name, local_img.width, local_img.height, to_out.a, to_out.b, to_out.c, to_out.d, to_out.tx, to_out.ty
        )
    });
    warp_image_2d(local_img, out_w, out_h, to_out, layer.quality_best)
}

/// Renders a layer's local source pixels + Puppet + Masks + Effects, returning
/// `(image, local_origin, eval_scale)` where `local_origin` is the pixel coordinate inside `image`
/// corresponding to layer local `(0, 0)` and `eval_scale` is the resolution factor at which
/// `image` was evaluated (`1.0` at full res or `< 1.0` for native Half/Third/Quarter preview).
#[allow(clippy::too_many_arguments)]
fn render_layer_local_source(
    project: &Project,
    comp: &Comp,
    layer: &Layer,
    layer_idx: usize,
    scale: f32,
    time: f64,
    opts: &RenderOptions,
    effect_runner: EffectRunner<'_>,
    expr_eval: Option<ExprEvalFn<'_>>,
    depth: u32,
    visited: &mut HashSet<u64>,
    frame: &RenderFrame,
    aux_layers: &HashMap<u64, ImageF32>,
) -> (ImageF32, [f32; 2], f32) {
    let has_active_puppet = layer.puppet.as_ref().is_some_and(|pm| pm.enabled && !pm.pins.is_empty());
    let eval_scale = if scale < 1.0 - 1e-4 && !has_active_puppet { scale } else { 1.0 };
    let is_scaled = (eval_scale - 1.0).abs() > 1e-4;

    let src_prof = crate::profile::scope(|| format!("  source `{}` ({:?} s={eval_scale:.2})", layer.name, layer.kind));
    let (mut img, origin) = match layer.kind {
        LayerKind::Solid | LayerKind::Guide => {
            let (w, h, col) = resolve_solid_source(project, comp, layer);
            let (sw, sh) = if is_scaled {
                (((w as f32) * eval_scale).round().max(1.0) as u32, ((h as f32) * eval_scale).round().max(1.0) as u32)
            } else {
                (w, h)
            };
            (ImageF32::filled(sw, sh, col), [0.0, 0.0])
        }
        LayerKind::Shape => {
            let w = if is_scaled {
                ((comp.width as f32) * eval_scale).round().max(1.0) as u32
            } else {
                comp.width.max(1)
            };
            let h = if is_scaled {
                ((comp.height as f32) * eval_scale).round().max(1.0) as u32
            } else {
                comp.height.max(1)
            };
            let origin = [w as f32 * 0.5, h as f32 * 0.5];
            let rendered = render_shape_layer_scaled(&layer.shapes, w, h, time, origin, eval_scale);
            (rendered, origin)
        }
        LayerKind::Text => {
            if let Some(ref doc) = layer.text {
                render_text_layer_auto_scaled(doc, time, eval_scale)
            } else {
                (ImageF32::new(1, 1), [0.0, 0.0])
            }
        }
        LayerKind::Footage => {
            let mut src = resolve_footage_image(project, layer);
            if is_scaled && !src.is_empty() {
                let sw = ((src.width as f32) * eval_scale).round().max(1.0) as u32;
                let sh = ((src.height as f32) * eval_scale).round().max(1.0) as u32;
                src = src.resize_bilinear(sw, sh);
            }
            (src, [0.0, 0.0])
        }
        LayerKind::Precomp => {
            if let Some(sub_id) = layer.source_id {
                let sub_time = layer.source_time_at(time);
                let mut sub_opts = opts.clone();
                sub_opts.resolution_scale = eval_scale;
                sub_opts.show_wireframes = false;
                let sub_frame = render_comp_recursive(
                    project,
                    sub_id,
                    sub_time,
                    &sub_opts,
                    effect_runner,
                    expr_eval,
                    depth + 1,
                    visited,
                );
                (sub_frame.color, [0.0, 0.0])
            } else {
                (ImageF32::new(1, 1), [0.0, 0.0])
            }
        }
        LayerKind::Null | LayerKind::Adjustment | LayerKind::Camera | LayerKind::Light => {
            (ImageF32::new(0, 0), [0.0, 0.0])
        }
    };

    drop(src_prof);
    if img.is_empty() {
        return (img, origin, eval_scale);
    }

    // Puppet Pin Mesh Deformation
    if let Some(ref pm) = layer.puppet
        && pm.enabled
        && !pm.pins.is_empty()
    {
        img = deform_image_with_puppet(&img, pm, time);
    }

    // Masks in layer-local space (scaled when evaluating at reduced preview resolution).
    if !layer.masks.is_empty() {
        apply_masks_to_image_scaled(&mut img, &layer.masks, time, eval_scale);
    }

    // Effects stack (pixel parameters scaled automatically when `eval_scale < 1.0`).
    if layer.effects_active && !layer.effects.is_empty() {
        let eff_comp_w = if is_scaled {
            ((comp.width as f32) * eval_scale).round().max(1.0) as u32
        } else {
            comp.width
        };
        let eff_comp_h = if is_scaled {
            ((comp.height as f32) * eval_scale).round().max(1.0) as u32
        } else {
            comp.height
        };
        for eff in &layer.effects {
            if !eff.enabled {
                continue;
            }
            let mut params = eval_effect_params(project, comp, layer, eff, time, opts, expr_eval);
            if is_scaled {
                scale_effect_params_for_resolution(&eff.effect_id, &mut params, eval_scale);
            }
            let ctx = EffectContext {
                time,
                fps: comp.frame_rate.as_f64(),
                comp_width: eff_comp_w,
                comp_height: eff_comp_h,
                layer_index: layer_idx,
                frame,
                aux_layers,
                prev_frames: &[],
                seed: layer.uid ^ eff.uid,
            };
            let _p = crate::profile::scope(|| {
                format!("  effect {} on `{}` {}x{}", eff.effect_id, layer.name, img.width, img.height)
            });
            img = effect_runner(&eff.effect_id, &params, &img, &ctx);
        }
    }

    (img, origin, eval_scale)
}

fn resolve_solid_source(project: &Project, comp: &Comp, layer: &Layer) -> (u32, u32, [f32; 4]) {
    if let Some(sid) = layer.source_id
        && let Some(ProjectItem::Solid(s)) = project.item_by_id(sid)
    {
        let col = layer.solid_color.unwrap_or(s.color);
        let [w, h] = layer.solid_size.unwrap_or([s.width, s.height]);
        return (w.max(1), h.max(1), [col[0] as f32, col[1] as f32, col[2] as f32, col[3] as f32]);
    }
    let col = layer.solid_color.unwrap_or([0.5, 0.5, 0.5, 1.0]);
    let [w, h] = layer.solid_size.unwrap_or([comp.width.max(1), comp.height.max(1)]);
    (w.max(1), h.max(1), [col[0] as f32, col[1] as f32, col[2] as f32, col[3] as f32])
}

fn resolve_footage_image(project: &Project, layer: &Layer) -> ImageF32 {
    let Some(sid) = layer.source_id else {
        return ImageF32::new(0, 0);
    };
    let Some(footage) = project.footage_by_id(sid) else {
        return ImageF32::new(0, 0);
    };
    if let Some(ref cached) = footage.cached_image {
        return cached.clone();
    }
    if matches!(footage.kind, FootageKind::Audio | FootageKind::Data | FootageKind::Model3D) {
        return ImageF32::new(0, 0);
    }
    let path = footage.active_path();
    if path.exists()
        && let Ok(dyn_img) = image::open(path)
    {
        let rgba = dyn_img.to_rgba8();
        return ImageF32::from_rgba8(rgba.width(), rgba.height(), rgba.as_raw());
    }
    if footage.width > 0 && footage.height > 0 {
        // Color-bars placeholder only when media file is missing on disk.
        let mut img = ImageF32::new(footage.width, footage.height);
        for y in 0..footage.height {
            for x in 0..footage.width {
                let stripe = (x * 7 / footage.width.max(1)) as usize;
                let cols = [
                    [0.75, 0.75, 0.75, 1.0],
                    [0.75, 0.75, 0.0, 1.0],
                    [0.0, 0.75, 0.75, 1.0],
                    [0.0, 0.75, 0.0, 1.0],
                    [0.75, 0.0, 0.75, 1.0],
                    [0.75, 0.0, 0.0, 1.0],
                    [0.0, 0.0, 0.75, 1.0],
                ];
                img.set_pixel(x, y, cols[stripe % cols.len()]);
            }
        }
        return img;
    }
    ImageF32::new(0, 0)
}

/// Inverse-maps `src` into an `(out_w x out_h)` image through 2D affine matrix `forward` (`src -> out`).
fn warp_image_2d(mut src: ImageF32, out_w: u32, out_h: u32, forward: Mat2D, quality_best: bool) -> ImageF32 {
    if src.is_empty() || out_w == 0 || out_h == 0 {
        return ImageF32::new(out_w, out_h);
    }

    // Fast path: pure integer translation with identity rotation/scale.
    if (forward.a - 1.0).abs() < 1e-5
        && (forward.d - 1.0).abs() < 1e-5
        && forward.b.abs() < 1e-5
        && forward.c.abs() < 1e-5
        && (forward.tx - forward.tx.round()).abs() < 1e-4
        && (forward.ty - forward.ty.round()).abs() < 1e-4
    {
        let tx = forward.tx.round() as i32;
        let ty = forward.ty.round() as i32;
        // Zero-allocation in-place fast path when source matches output size with zero offset.
        if tx == 0 && ty == 0 && src.width == out_w && src.height == out_h {
            let row_len = (out_w as usize * 4).max(4);
            src.data.par_chunks_mut(row_len).for_each(|row| {
                for px in row.chunks_exact_mut(4) {
                    let sa = px[3].clamp(0.0, 1.0);
                    if sa <= 1e-7 {
                        px[0] = 0.0;
                        px[1] = 0.0;
                        px[2] = 0.0;
                        px[3] = 0.0;
                    } else if sa != px[3] {
                        px[3] = sa;
                    }
                }
            });
            return src;
        }
        let mut out = ImageF32::new(out_w, out_h);
        out.blit_over(&src, tx, ty, 1.0);
        return out;
    }

    let det = forward.a * forward.d - forward.b * forward.c;
    if det.abs() < 1e-8 {
        return ImageF32::new(out_w, out_h);
    }
    let inv_det = 1.0 / det;
    let ia = forward.d * inv_det;
    let ib = -forward.b * inv_det;
    let ic = -forward.c * inv_det;
    let id = forward.a * inv_det;
    let itx = -(ia * forward.tx + ic * forward.ty);
    let ity = -(ib * forward.tx + id * forward.ty);

    // Compute transformed bounding box in destination to skip empty rows/columns.
    let sw = src.width as f32;
    let sh = src.height as f32;
    let corners = [
        forward.transform_point([0.0, 0.0]),
        forward.transform_point([sw, 0.0]),
        forward.transform_point([sw, sh]),
        forward.transform_point([0.0, sh]),
    ];
    let min_x = corners.iter().map(|c| c[0]).fold(f32::INFINITY, f32::min).floor().max(0.0) as usize;
    let max_x = corners.iter().map(|c| c[0]).fold(f32::NEG_INFINITY, f32::max).ceil().min(out_w as f32) as usize;
    let min_y = corners.iter().map(|c| c[1]).fold(f32::INFINITY, f32::min).floor().max(0.0) as usize;
    let max_y = corners.iter().map(|c| c[1]).fold(f32::NEG_INFINITY, f32::max).ceil().min(out_h as f32) as usize;

    if min_x >= max_x || min_y >= max_y {
        return ImageF32::new(out_w, out_h);
    }

    if let Some(gpu_out) = crate::gpu::try_warp_2d(
        &src,
        out_w,
        out_h,
        [ia, ib, ic, id, itx, ity],
        [min_x as u32, min_y as u32, max_x as u32, max_y as u32],
        quality_best,
    ) {
        return gpu_out;
    }

    let mut out = ImageF32::new(out_w, out_h);
    let ow = out_w as usize;
    let slice = &mut out.data[min_y * ow * 4..max_y * ow * 4];
    slice.par_chunks_mut(ow * 4).enumerate().for_each(|(row_off, row)| {
        let dy = (min_y + row_off) as f32 + 0.5;
        for x in min_x..max_x {
            let dx = x as f32 + 0.5;
            let sx = ia * dx + ic * dy + itx - 0.5;
            let sy = ib * dx + id * dy + ity - 0.5;
            if sx < -1.0 || sy < -1.0 || sx > sw || sy > sh {
                continue;
            }
            let px = if quality_best {
                src.sample_bilinear(sx, sy)
            } else {
                src.get_pixel(sx.round() as i32, sy.round() as i32)
            };
            if px[3] > 1e-6 || px[0].abs() > 1e-6 || px[1].abs() > 1e-6 || px[2].abs() > 1e-6 {
                let i = x * 4;
                row[i] = px[0];
                row[i + 1] = px[1];
                row[i + 2] = px[2];
                row[i + 3] = px[3];
            }
        }
    });

    out
}

// ---------------------------------------------------------------------------
// Expression-aware property & transform evaluation
// ---------------------------------------------------------------------------

fn eval_prop(
    project: &Project,
    comp: &Comp,
    layer: &Layer,
    prop: &Property,
    time: f64,
    opts: &RenderOptions,
    expr_eval: Option<ExprEvalFn<'_>>,
) -> PropValue {
    if opts.eval_expressions
        && prop.expression_enabled
        && prop.expression.is_some()
        && let Some(eval_fn) = expr_eval
        && let Some(val) = eval_fn(project, comp, layer, prop, time)
    {
        return val;
    }
    prop.eval_at(time)
}

fn eval_prop_f64(
    project: &Project,
    comp: &Comp,
    layer: &Layer,
    prop: &Property,
    time: f64,
    opts: &RenderOptions,
    expr_eval: Option<ExprEvalFn<'_>>,
    default: f64,
) -> f64 {
    eval_prop(project, comp, layer, prop, time, opts, expr_eval).as_f64().unwrap_or(default)
}

fn eval_prop_vec3(
    project: &Project,
    comp: &Comp,
    layer: &Layer,
    prop: &Property,
    time: f64,
    opts: &RenderOptions,
    expr_eval: Option<ExprEvalFn<'_>>,
) -> [f64; 3] {
    eval_prop(project, comp, layer, prop, time, opts, expr_eval).as_vec3().unwrap_or([0.0; 3])
}

fn eval_layer_position_expr(
    project: &Project,
    comp: &Comp,
    layer: &Layer,
    time: f64,
    opts: &RenderOptions,
    expr_eval: Option<ExprEvalFn<'_>>,
) -> [f64; 3] {
    if layer.transform.position.dimensions_separated {
        let x = layer
            .transform
            .position_x
            .as_ref()
            .map(|p| eval_prop_f64(project, comp, layer, p, time, opts, expr_eval, 0.0))
            .unwrap_or(0.0);
        let y = layer
            .transform
            .position_y
            .as_ref()
            .map(|p| eval_prop_f64(project, comp, layer, p, time, opts, expr_eval, 0.0))
            .unwrap_or(0.0);
        let z = layer
            .transform
            .position_z
            .as_ref()
            .map(|p| eval_prop_f64(project, comp, layer, p, time, opts, expr_eval, 0.0))
            .unwrap_or(0.0);
        [x, y, z]
    } else {
        eval_prop_vec3(project, comp, layer, &layer.transform.position, time, opts, expr_eval)
    }
}

fn eval_effect_params(
    project: &Project,
    comp: &Comp,
    layer: &Layer,
    eff: &crate::model::EffectInstance,
    time: f64,
    opts: &RenderOptions,
    expr_eval: Option<ExprEvalFn<'_>>,
) -> HashMap<String, PropValue> {
    let mut map = HashMap::with_capacity(eff.params.len() * 2);
    for p in &eff.params {
        let val = eval_prop(project, comp, layer, p, time, opts, expr_eval);
        if !p.match_name.is_empty() {
            map.insert(p.match_name.clone(), val.clone());
        }
        map.insert(p.name.clone(), val);
    }
    map
}

fn layer_world_matrix_2d_with_expr(
    project: &Project,
    comp: &Comp,
    layer_uid: u64,
    time: f64,
    opts: &RenderOptions,
    expr_eval: Option<ExprEvalFn<'_>>,
) -> Mat2D {
    let mut chain = Vec::new();
    let mut visited = HashSet::new();
    let mut cur = Some(layer_uid);
    while let Some(uid) = cur {
        if !visited.insert(uid) {
            break;
        }
        let Some(l) = comp.layer_by_id(uid) else {
            break;
        };
        chain.push(l);
        cur = l.parent_id;
    }

    let mut acc = Mat2D::identity();
    for l in chain.into_iter().rev() {
        let anc = eval_prop_vec3(project, comp, l, &l.transform.anchor_point, time, opts, expr_eval);
        let pos = eval_layer_position_expr(project, comp, l, time, opts, expr_eval);
        let sc = eval_prop_vec3(project, comp, l, &l.transform.scale, time, opts, expr_eval);
        let rot_z = eval_prop_f64(project, comp, l, &l.transform.z_rotation, time, opts, expr_eval, 0.0) as f32;
        let local = Mat2D::translate(pos[0] as f32, pos[1] as f32)
            .mul(Mat2D::rotate(rot_z.to_radians()))
            .mul(Mat2D::scale(sc[0] as f32 * 0.01, sc[1] as f32 * 0.01))
            .mul(Mat2D::translate(-anc[0] as f32, -anc[1] as f32));
        acc = acc.mul(local);
    }
    acc
}

fn layer_world_matrix_with_expr(
    project: &Project,
    comp: &Comp,
    layer_uid: u64,
    time: f64,
    opts: &RenderOptions,
    expr_eval: Option<ExprEvalFn<'_>>,
) -> Mat4 {
    if !opts.eval_expressions || expr_eval.is_none() {
        return build_layer_world_matrix(comp, layer_uid, time);
    }
    let mut chain = Vec::new();
    let mut visited = HashSet::new();
    let mut cur = Some(layer_uid);
    while let Some(uid) = cur {
        if !visited.insert(uid) {
            break;
        }
        let Some(l) = comp.layer_by_id(uid) else {
            break;
        };
        chain.push(l);
        cur = l.parent_id;
    }
    let mut acc = Mat4::identity();
    for l in chain.into_iter().rev() {
        let pos = eval_layer_position_expr(project, comp, l, time, opts, expr_eval);
        let anc = eval_prop_vec3(project, comp, l, &l.transform.anchor_point, time, opts, expr_eval);
        let sc = eval_prop_vec3(project, comp, l, &l.transform.scale, time, opts, expr_eval);
        let ori = eval_prop_vec3(project, comp, l, &l.transform.orientation, time, opts, expr_eval);
        let rx = eval_prop_f64(project, comp, l, &l.transform.x_rotation, time, opts, expr_eval, 0.0);
        let ry = eval_prop_f64(project, comp, l, &l.transform.y_rotation, time, opts, expr_eval, 0.0);
        let rz = eval_prop_f64(project, comp, l, &l.transform.z_rotation, time, opts, expr_eval, 0.0);
        let local = eval_layer_local_matrix(
            l,
            time,
            Some(pos),
            Some(anc),
            Some(sc),
            Some(ori),
            Some([rx, ry, rz]),
        );
        acc = acc.mul(&local);
    }
    acc
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::blend38::blend_pixel_f32;
    use crate::model::{
        BezierPath, EffectInstance, FrameRate, LightKind, Mask, MaskMode, ShapeItem, TextDocument,
    };

    fn dummy_effect_runner(
        effect_id: &str,
        _params: &HashMap<String, PropValue>,
        input: &ImageF32,
        _ctx: &EffectContext<'_>,
    ) -> ImageF32 {
        if effect_id == "test.invert" {
            let mut out = input.clone();
            for px in out.data.chunks_exact_mut(4) {
                px[0] = 1.0 - px[0];
                px[1] = 1.0 - px[1];
                px[2] = 1.0 - px[2];
            }
            out
        } else {
            input.clone()
        }
    }

    #[test]
    fn comp_renders_parenting_adjustment_track_matte_and_expression() {
        let mut project = Project::new("Test");
        let cid = project.create_comp("Main", 64, 64, FrameRate::FPS_30, 5.0);
        let comp = project.comp_by_id_mut(cid).unwrap();
        comp.bg_color = [0.0, 0.0, 0.0, 1.0];

        // Null parent shifted by +10, +10
        let mut parent = Layer::new_null(10, "Parent", 64, 64, 5.0);
        parent.transform.position.value = PropValue::Vec3([42.0, 42.0, 0.0]);

        // Solid child of size 20x20 centered at local (0,0) -> should land at (42, 42)
        let mut child = Layer::new_solid(11, "ChildSolid", 20, 20, [1.0, 0.0, 0.0, 1.0], 5.0);
        child.parent_id = Some(10);
        child.transform.position.value = PropValue::Vec3([0.0, 0.0, 0.0]);
        child.transform.opacity.expression = Some("50".to_string());
        child.transform.opacity.expression_enabled = true;

        // Adjustment layer inverting everything
        let mut adj = Layer::new_adjustment(12, "InvertAdj", 64, 64, 5.0);
        adj.effects.push(EffectInstance::new(100, "test.invert", "Invert", vec![]));

        // AE stack: index 0 is topmost!
        comp.layers = vec![adj, child, parent];

        let expr_fn = |_p: &Project, _c: &Comp, _l: &Layer, prop: &Property, _t: f64| -> Option<PropValue> {
            if prop.expression.as_deref() == Some("50") {
                Some(PropValue::Scalar(50.0))
            } else {
                None
            }
        };

        let frame = render_comp_frame(
            &project,
            cid,
            0.0,
            &RenderOptions::default(),
            &dummy_effect_runner,
            Some(&expr_fn),
        );

        // At (42, 42), red solid at 50% opacity over black = [0.5, 0, 0], inverted = [0.5, 1.0, 1.0]
        let p = frame.color.get_pixel(42, 42);
        assert!((p[0] - 0.5).abs() < 0.05 && p[1] > 0.95 && p[2] > 0.95, "Unexpected pixel {p:?}");
        // Outside solid at (5, 5), black inverted = white [1, 1, 1]
        let bg = frame.color.get_pixel(5, 5);
        assert!(bg[0] > 0.95 && bg[1] > 0.95 && bg[2] > 0.95, "Unexpected bg {bg:?}");
    }

    #[test]
    fn nested_precomp_motion_blur_and_3d_scene_pipeline() {
        let mut project = Project::new("3DTest");
        let sub_id = project.create_comp("Sub", 64, 64, FrameRate::FPS_30, 5.0);
        {
            let sub = project.comp_by_id_mut(sub_id).unwrap();
            let mut s = Layer::new_solid(1, "SubRed", 32, 32, [1.0, 0.2, 0.1, 1.0], 5.0);
            s.transform.position.add_keyframe(0.0, PropValue::Vec3([16.0, 32.0, 0.0]));
            s.transform.position.add_keyframe(1.0, PropValue::Vec3([48.0, 32.0, 0.0]));
            s.motion_blur = true;
            sub.motion_blur_enabled = true;
            sub.layers.push(s);
        }

        let main_id = project.create_comp("Main", 64, 64, FrameRate::FPS_30, 5.0);
        {
            let main = project.comp_by_id_mut(main_id).unwrap();
            let mut pre = Layer::new_precomp(2, "SubPrecomp", sub_id, 64, 64, 5.0);
            pre.transform.anchor_point.value = PropValue::Vec3([32.0, 32.0, 0.0]);
            pre.is_3d = true;
            pre.material.accepts_lights.value = PropValue::Bool(true);
            pre.material.casts_shadows.value = PropValue::Enum(1);

            let mut floor = Layer::new_solid(3, "Floor", 64, 64, [0.8, 0.8, 0.8, 1.0], 5.0);
            floor.is_3d = true;
            floor.transform.position.value = PropValue::Vec3([32.0, 32.0, 80.0]);
            floor.material.accepts_shadows.value = PropValue::Bool(true);

            let mut light = Layer::new_light(4, "KeyLight", LightKind::Point, 64, 64, 5.0);
            light.transform.position.value = PropValue::Vec3([32.0, 32.0, -200.0]);
            if let Some(ref mut lo) = light.light {
                lo.casts_shadows.value = PropValue::Bool(true);
                lo.shadow_diffusion.value = PropValue::Scalar(15.0);
            }

            let cam = Layer::new_camera(5, "Cam", 64, 64, 5.0);
            main.layers = vec![cam, light, pre, floor];
        }

        let mut opts = RenderOptions::default();
        opts.motion_blur = true;
        let frame = render_comp_frame(&project, main_id, 0.5, &opts, &dummy_effect_runner, None);
        assert_eq!(frame.width(), 64);
        assert_eq!(frame.height(), 64);
        assert!(frame.depth.is_some());
        assert!(frame.normals.is_some());
        // Center pixel should be non-black from lit 3D layers.
        let center = frame.color.get_pixel(32, 32);
        assert!(center[0] + center[1] + center[2] > 0.05, "Expected lit 3D scene, got {center:?}");
    }

    #[test]
    fn blend_pixel_import_smoke() {
        let out = blend_pixel_f32([0.0; 4], [1.0, 0.0, 0.0, 1.0], BlendMode::Normal, 1.0, 0);
        assert!((out[0] - 1.0).abs() < 1e-5);
        let _ = (BezierPath::default(), MaskMode::Add, ShapeItem::MergePaths { uid: 1, name: String::new(), enabled: false, mode: crate::model::MergePathsMode::Merge }, TextDocument::default(), Mask::new(1, "M", BezierPath::default()));
    }
}
