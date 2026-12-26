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
    BlendMode, Comp, FootageKind, ImageF32, Layer, LayerKind, LayerStyle, ShapeItem, ShapeTransform, Project, ProjectItem, PropValue,
    Property, RenderFrame, TrackMatteType, Transform,
};
use crate::puppet::deform_image_with_puppet;
use crate::render3d::{
    CameraView, LayerCard3D, Mat4, Mesh3D, Scene3DOptions, build_camera_state,
    build_layer_world_matrix, collect_scene_lights, eval_layer_local_matrix, load_obj_file,
    load_stl_file, render_3d_scene, resolve_material,
};
use crate::text::{render_text_layer, render_text_layer_auto_bounded};

use super::blend38::{blend_pixel_f32, composite_image_blend};
use super::masks::{
    apply_masks_to_image_scaled, apply_masks_to_image_scaled_offset, apply_track_matte,
    crop_image_with_mask_roi, try_single_add_mask_roi, try_single_add_mask_roi_offset,
};
use super::shapes::{Mat2D, render_shape_layer_scaled, render_shape_layer_tight, render_shape_layer_tight_padded};
use super::styles::{apply_layer_styles_scaled, max_style_pad};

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
pub type EffectRunner<'a> = &'a (dyn Fn(&str, &HashMap<String, PropValue>, &ImageF32, &EffectContext<'_>) -> ImageF32 + Sync);

/// Optional callback evaluating a property's JS expression, cleanly decoupling `compositor` from `expr`.
pub type ExprEvalFn<'a> = &'a (dyn Fn(&Project, &Comp, &Layer, &Property, f64) -> Option<PropValue> + Sync);

/// Computes a collision-resistant 128-bit state fingerprint for `time` when all active dynamic
/// top layers are pure cached 2D layers (allowing identical hold frames to skip rendering & YUV conversion).
pub fn frame_state_fingerprint(
    project: &Project,
    comp_id: u64,
    time: f64,
    opts: &RenderOptions,
    plan: &BatchRenderPlan,
) -> Option<(u64, u64)> {
    let comp = project.comp_by_id(comp_id)?;
    if comp.has_solo_layers() || opts.show_wireframes || plan.base_image.is_none() {
        return None;
    }
    let layer_count = plan.dynamic_top_count.min(comp.layers.len());
    let (aux_ids, aux_all) = collect_needed_aux_layers(comp);
    if aux_all || !aux_ids.is_empty() {
        return None;
    }
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut mix = |v: u64| {
        h1 ^= v;
        h1 = h1.wrapping_mul(0x0000_0100_0000_01b3);
        h2 = h2.wrapping_add(v.rotate_left(17)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    };
    let scale = opts.resolution_scale.clamp(0.05, 4.0);
    mix(u64::from(scale.to_bits()));

    for idx in (0..layer_count).rev() {
        let layer = &comp.layers[idx];
        if !layer.enabled || matches!(layer.kind, LayerKind::Camera | LayerKind::Light | LayerKind::Null) {
            continue;
        }
        if time < layer.in_point - 1e-9 || time >= layer.out_point - 1e-9 {
            continue;
        }
        if layer.is_3d
            || layer.adjustment_layer
            || layer.kind == LayerKind::Adjustment
            || layer.track_matte != TrackMatteType::None
            || (opts.motion_blur && comp.motion_blur_enabled && layer.motion_blur)
        {
            return None;
        }
        if layer.transform.opacity.expression.is_some()
            || layer.transform.position.expression.is_some() || layer.transform.position_x.as_ref().is_some_and(|p| p.expression.is_some()) || layer.transform.position_y.as_ref().is_some_and(|p| p.expression.is_some())
            || layer.transform.scale.expression.is_some()
            || layer.transform.z_rotation.expression.is_some()
            || layer.transform.anchor_point.expression.is_some()
        {
            return None;
        }
        // Check parent expressions too.
        let mut cur_parent = layer.parent_id;
        let mut hops = 0usize;
        while let Some(pid) = cur_parent {
            hops += 1;
            if hops > 16 {
                break;
            }
            let Some(pl) = comp.layers.iter().find(|l| l.uid == pid) else { break };
            if pl.transform.position.expression.is_some()
                || pl.transform.position_x.as_ref().is_some_and(|p| p.expression.is_some())
                || pl.transform.position_y.as_ref().is_some_and(|p| p.expression.is_some())
                || pl.transform.position_z.as_ref().is_some_and(|p| p.expression.is_some())
                || pl.transform.scale.expression.is_some()
                || pl.transform.z_rotation.expression.is_some()
                || pl.transform.anchor_point.expression.is_some()
            {
                return None;
            }
            cur_parent = pl.parent_id;
        }
        let opacity = (eval_prop_f64(project, comp, layer, &layer.transform.opacity, time, opts, None, 100.0) * 0.01)
            .clamp(0.0, 1.0) as f32;
        if opacity <= 1e-6 {
            continue;
        }
        if layer.blend_mode == BlendMode::DancingDissolve {
            return None;
        }
        let has_styles = layer.layer_styles.iter().any(|s| s.enabled());
        let is_plain_solid = !has_styles
            && matches!(layer.kind, LayerKind::Solid | LayerKind::Guide)
            && layer.masks.is_empty()
            && !(layer.effects_active && layer.effects.iter().any(|e| e.enabled))
            && layer.puppet.as_ref().is_none_or(|pm| !pm.enabled || pm.pins.is_empty());
        let is_cached_styled = has_styles && plan.get_styled_source(comp_id, layer, time).is_some();
        let is_cached_plain = !has_styles && plan.get_source(comp_id, layer, time).is_some();
        if !is_plain_solid && !is_cached_styled && !is_cached_plain {
            return None;
        }

        mix(layer.uid);
        mix(u64::from(opacity.to_bits()));
        let w2d = layer_world_matrix_2d_with_expr(project, comp, layer.uid, time, opts, None);
        mix(u64::from(w2d.a.to_bits()));
        mix(u64::from(w2d.b.to_bits()));
        mix(u64::from(w2d.c.to_bits()));
        mix(u64::from(w2d.d.to_bits()));
        mix(u64::from(w2d.tx.to_bits()));
        mix(u64::from(w2d.ty.to_bits()));
        if layer.kind == LayerKind::Text && plan.dynamic_text_layers.contains(&(comp_id, layer.uid)) {
            if let Some(ref doc) = layer.text {
                let s = doc.text_at(time);
                for &b in s.as_bytes() {
                    mix(u64::from(b));
                }
                mix(s.len() as u64);
            }
        }
    }
    Some((h1, h2))
}

/// Renders a single frame directly into BT.709 `Yuv420Planes`, reusing `plan.base_yuv` + dirty-rect
/// patching whenever all active dynamic top layers are cached 2D layers covering `< 70%` of the frame.
#[allow(clippy::too_many_arguments)]
pub fn render_comp_frame_to_yuv_with_plan(
    project: &Project,
    comp_id: u64,
    time: f64,
    opts: &RenderOptions,
    effect_runner: EffectRunner<'_>,
    expr_eval: Option<ExprEvalFn<'_>>,
    plan: Option<&BatchRenderPlan>,
    mut reuse_buf: Option<ImageF32>,
) -> (crate::export::craft_codecs::Yuv420Planes, ImageF32) {
    if let Some(p) = plan
        && let Some(ref base_img) = p.base_image
        && let Some(ref base_yuv) = p.base_yuv
        && let Some(comp) = project.comp_by_id(comp_id)
        && !comp.has_solo_layers()
        && !opts.show_wireframes
    {
        let scale = opts.resolution_scale.clamp(0.05, 4.0);
        let out_w = ((comp.width as f32) * scale).round().max(1.0) as u32;
        let out_h = ((comp.height as f32) * scale).round().max(1.0) as u32;
        if base_img.width == out_w && base_img.height == out_h {
            let (aux_ids, aux_all) = collect_needed_aux_layers(comp);
            if !aux_all && aux_ids.is_empty() {
                let layer_count = p.dynamic_top_count.min(comp.layers.len());
                enum DirtyOp<'a> {
                    Solid(u32, f32, f32, [f32; 4], Mat2D, BlendMode, f32, u32),
                    Cached(u32, &'a ImageF32, Mat2D, bool, BlendMode, f32, u32),
                    Owned(u32, ImageF32, Mat2D, bool, BlendMode, f32, u32),
                }
                let mut ops: Vec<DirtyOp<'_>> = Vec::with_capacity(layer_count);
                let mut layer_rects: Vec<[usize; 4]> = Vec::with_capacity(layer_count);
                let mut can_dirty = true;
                let frame_seed = (time * comp.frame_rate.as_f64()).round() as i64;
                let dummy_frame = RenderFrame::new(1, 1);
                let empty_aux: HashMap<u64, ImageF32> = HashMap::new();

                for idx in (0..layer_count).rev() {
                    let layer = &comp.layers[idx];
                    if !layer.enabled || matches!(layer.kind, LayerKind::Camera | LayerKind::Light | LayerKind::Null) {
                        continue;
                    }
                    if time < layer.in_point - 1e-9 || time >= layer.out_point - 1e-9 {
                        continue;
                    }
                    if layer.is_3d
                        || layer.adjustment_layer
                        || layer.kind == LayerKind::Adjustment
                        || layer.track_matte != TrackMatteType::None
                        || (opts.motion_blur && comp.motion_blur_enabled && layer.motion_blur)
                    {
                        can_dirty = false;
                        break;
                    }
                    let opacity = (eval_prop_f64(project, comp, layer, &layer.transform.opacity, time, opts, expr_eval, 100.0)
                        * 0.01)
                        .clamp(0.0, 1.0) as f32;
                    if opacity <= 1e-6 {
                        continue;
                    }
                    let seed = (frame_seed as u32).wrapping_add(layer.uid as u32);
                    let has_styles = layer.layer_styles.iter().any(|s| s.enabled());
                    let is_plain_solid = !has_styles
                        && matches!(layer.kind, LayerKind::Solid | LayerKind::Guide)
                        && layer.masks.is_empty()
                        && !(layer.effects_active && layer.effects.iter().any(|e| e.enabled))
                        && layer.puppet.as_ref().is_none_or(|pm| !pm.enabled || pm.pins.is_empty());

                    let (to_out, sw, sh, op) = if is_plain_solid {
                        let (sw_u, sh_u, col) = resolve_solid_source(project, comp, layer);
                        let w2d = layer_world_matrix_2d_with_expr(project, comp, layer.uid, time, opts, expr_eval);
                        let m = Mat2D::scale(scale, scale).mul(w2d);
                        (
                            m,
                            sw_u as f32,
                            sh_u as f32,
                            DirtyOp::Solid(layer.uid as u32, sw_u as f32, sh_u as f32, col, m, layer.blend_mode, opacity, seed),
                        )
                    } else if has_styles {
                        let Some((simg, sorg, es)) = p.get_styled_source(comp_id, layer, time) else {
                            can_dirty = false;
                            break;
                        };
                        if simg.is_empty() {
                            continue;
                        }
                        let w2d = layer_world_matrix_2d_with_expr(project, comp, layer.uid, time, opts, expr_eval);
                        let m = if (*es - 1.0).abs() <= 1e-4 {
                            Mat2D::scale(scale, scale).mul(w2d).mul(Mat2D::translate(-sorg[0], -sorg[1]))
                        } else {
                            let inv_e = 1.0 / *es;
                            Mat2D::scale(scale, scale)
                                .mul(w2d)
                                .mul(Mat2D::scale(inv_e, inv_e))
                                .mul(Mat2D::translate(-sorg[0], -sorg[1]))
                        };
                        (
                            m,
                            simg.width as f32,
                            simg.height as f32,
                            DirtyOp::Cached(layer.uid as u32, simg, m, layer.quality_best, layer.blend_mode, opacity, seed),
                        )
                    } else if let Some((img, org, es)) = p.get_source(comp_id, layer, time) {
                        if img.is_empty() {
                            continue;
                        }
                        let w2d = layer_world_matrix_2d_with_expr(project, comp, layer.uid, time, opts, expr_eval);
                        let m = if (*es - 1.0).abs() <= 1e-4 {
                            Mat2D::scale(scale, scale).mul(w2d).mul(Mat2D::translate(-org[0], -org[1]))
                        } else {
                            let inv_e = 1.0 / *es;
                            Mat2D::scale(scale, scale)
                                .mul(w2d)
                                .mul(Mat2D::scale(inv_e, inv_e))
                                .mul(Mat2D::translate(-org[0], -org[1]))
                        };
                        (
                            m,
                            img.width as f32,
                            img.height as f32,
                            DirtyOp::Cached(layer.uid as u32, img, m, layer.quality_best, layer.blend_mode, opacity, seed),
                        )
                    } else if layer.kind == LayerKind::Precomp {
                        let mut visited = HashSet::new();
                        visited.insert(comp_id);
                        let (img, org, es) = render_layer_local_source(
                            project,
                            comp,
                            layer,
                            idx,
                            scale,
                            time,
                            opts,
                            effect_runner,
                            expr_eval,
                            0,
                            &mut visited,
                            &dummy_frame,
                            &empty_aux,
                            plan,
                        );
                        if img.is_empty() {
                            continue;
                        }
                        let w2d = layer_world_matrix_2d_with_expr(project, comp, layer.uid, time, opts, expr_eval);
                        let m = if (es - 1.0).abs() <= 1e-4 {
                            Mat2D::scale(scale, scale).mul(w2d).mul(Mat2D::translate(-org[0], -org[1]))
                        } else {
                            let inv_e = 1.0 / es;
                            Mat2D::scale(scale, scale)
                                .mul(w2d)
                                .mul(Mat2D::scale(inv_e, inv_e))
                                .mul(Mat2D::translate(-org[0], -org[1]))
                        };
                        let sw_f = img.width as f32;
                        let sh_f = img.height as f32;
                        (
                            m,
                            sw_f,
                            sh_f,
                            DirtyOp::Owned(layer.uid as u32, img, m, layer.quality_best, layer.blend_mode, opacity, seed),
                        )
                    } else {
                        can_dirty = false;
                        break;
                    };

                    let corners = [
                        to_out.transform_point([0.0, 0.0]),
                        to_out.transform_point([sw, 0.0]),
                        to_out.transform_point([sw, sh]),
                        to_out.transform_point([0.0, sh]),
                    ];
                    let lx0 = ((corners.iter().map(|c| c[0]).fold(f32::INFINITY, f32::min).floor() - 2.0)
                        .clamp(0.0, out_w as f32) as usize)
                        & !1;
                    let ly0 = ((corners.iter().map(|c| c[1]).fold(f32::INFINITY, f32::min).floor() - 2.0)
                        .clamp(0.0, out_h as f32) as usize)
                        & !1;
                    let lx1 = (((corners.iter().map(|c| c[0]).fold(f32::NEG_INFINITY, f32::max).ceil() + 2.0)
                        .clamp(0.0, out_w as f32) as usize
                        + 1)
                        & !1)
                        .min(out_w as usize);
                    let ly1 = (((corners.iter().map(|c| c[1]).fold(f32::NEG_INFINITY, f32::max).ceil() + 2.0)
                        .clamp(0.0, out_h as f32) as usize
                        + 1)
                        & !1)
                        .min(out_h as usize);
                    if lx0 < lx1 && ly0 < ly1 {
                        layer_rects.push([lx0, ly0, lx1, ly1]);
                        ops.push(op);
                    }
                }

                if can_dirty {
                    let mut buf = match reuse_buf.take() {
                        Some(b) if b.width == out_w && b.height == out_h => b,
                        _ => ImageF32::new(out_w, out_h),
                    };
                    if ops.is_empty() || layer_rects.is_empty() {
                        return (base_yuv.clone(), buf);
                    }
                    // Sum per-layer dirty rect areas so disjoint corner elements (e.g. 4K title +
                    // bottom progress bar + stat cards) avoid restoring/converting the empty center.
                    let sum_area: usize = layer_rects.iter().map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum();
                    let full_area = (out_w as usize) * (out_h as usize);
                    if sum_area * 100 < full_area * 75 {
                        let row_stride = out_w as usize * 4;
                        for &[rx0, ry0, rx1, ry1] in &layer_rects {
                            let x_off0 = rx0 * 4;
                            let x_off1 = rx1 * 4;
                            for y in ry0..ry1 {
                                let r = y * row_stride;
                                buf.data[r + x_off0..r + x_off1].copy_from_slice(&base_img.data[r + x_off0..r + x_off1]);
                            }
                        }
                        for op in ops {
                            match op {
                                DirtyOp::Solid(uid, sw, sh, col, m, mode, opacity, seed) => {
                                    composite_solid_direct(&mut buf, None, uid, sw, sh, col, m, mode, opacity, seed, false);
                                }
                                DirtyOp::Cached(uid, img, m, qb, mode, opacity, seed) => {
                                    composite_warped_direct(&mut buf, None, uid, img, m, qb, mode, opacity, seed, false);
                                }
                                DirtyOp::Owned(uid, img, m, qb, mode, opacity, seed) => {
                                    composite_warped_direct(&mut buf, None, uid, &img, m, qb, mode, opacity, seed, false);
                                }
                            }
                        }
                        let mut yuv = base_yuv.clone();
                        for &rect in &layer_rects {
                            crate::export::craft_codecs::patch_yuv420_rect(
                                &mut yuv,
                                &buf.data,
                                out_w as usize,
                                out_h as usize,
                                rect,
                            );
                        }
                        return (yuv, buf);
                    }
                    reuse_buf = Some(buf);
                }
            }
        }
    }

    let frame = render_comp_frame_with_plan(
        project,
        comp_id,
        time,
        opts,
        effect_runner,
        expr_eval,
        plan,
        false,
        reuse_buf,
    );
    let yuv = crate::export::craft_codecs::f32_rgba_to_yuv420(
        &frame.color.data,
        frame.color.width as usize,
        frame.color.height as usize,
    );
    (yuv, frame.color)
}

/// Renders a single frame of composition `comp_id` at `time` seconds into a multi-channel `RenderFrame`.
/// Pre-rasterized local source buffers for time-invariant layers across multi-frame renders,
/// keyed by `(comp_id, layer_uid)`.
pub type StaticSourceCache = HashMap<(u64, u64), (ImageF32, [f32; 2], f32)>;

/// Pre-rasterized tight-ROI mask buffers for static single-Add masks, keyed by `(comp_id, layer_uid)`.
pub type StaticMaskCache = HashMap<(u64, u64), (usize, usize, usize, usize, Vec<f32>, f32)>;

/// Precomputed multi-frame batch rendering plan: static layer & static Precomp cache (tight-cropped),
/// static mask ROI cache, and optional pre-composited static bottom-layer backdrop.
/// Pre-rasterized local source buffers for dynamic `source_text` layers across unique strings,
/// keyed by `(comp_id, layer_uid, text_string)`.
pub type DynamicTextCache = HashMap<(u64, u64, String), (ImageF32, [f32; 2], f32)>;

pub struct BatchRenderPlan {
    pub sources: StaticSourceCache,
    /// Pre-baked local layer images with static `layer_styles` already applied (padded tight ROI).
    pub styled_sources: StaticSourceCache,
    /// Pre-rasterized sources for animated-`source_text` text layers (e.g. counters / kinetic captions).
    pub dynamic_text_sources: DynamicTextCache,
    /// Pre-styled sources for animated-`source_text` text layers with static `layer_styles`.
    pub dynamic_text_styled_sources: DynamicTextCache,
    /// Fast membership check so non-cached text layers avoid evaluating `text_at` on cache lookup.
    pub dynamic_text_layers: HashSet<(u64, u64)>,
    pub masks: StaticMaskCache,
    pub base_image: Option<ImageF32>,
    /// Precomputed BT.709 YUV 4:2:0 planes of `base_image` for dirty-rect YUV patching.
    pub base_yuv: Option<crate::export::craft_codecs::Yuv420Planes>,
    /// Number of top layers (`0..dynamic_top_count`) in the root comp that still need per-frame rendering.
    pub dynamic_top_count: usize,
}

impl BatchRenderPlan {
    #[inline]
    pub fn get_source(&self, comp_id: u64, layer: &Layer, time: f64) -> Option<&(ImageF32, [f32; 2], f32)> {
        if let Some(hit) = self.sources.get(&(comp_id, layer.uid)) {
            return Some(hit);
        }
        if layer.kind == LayerKind::Text && self.dynamic_text_layers.contains(&(comp_id, layer.uid)) {
            if let Some(ref doc) = layer.text {
                return self.dynamic_text_sources.get(&(comp_id, layer.uid, doc.text_at(time)));
            }
        }
        None
    }

    #[inline]
    pub fn get_styled_source(&self, comp_id: u64, layer: &Layer, time: f64) -> Option<&(ImageF32, [f32; 2], f32)> {
        if let Some(hit) = self.styled_sources.get(&(comp_id, layer.uid)) {
            return Some(hit);
        }
        if layer.kind == LayerKind::Text && self.dynamic_text_layers.contains(&(comp_id, layer.uid)) {
            if let Some(ref doc) = layer.text {
                return self.dynamic_text_styled_sources.get(&(comp_id, layer.uid, doc.text_at(time)));
            }
        }
        None
    }
}

/// Returns `(referenced_layer_uids, needs_all_layers)` for effects in `comp` that actually read `ctx.aux_layers`.
fn collect_needed_aux_layers(comp: &Comp) -> (HashSet<u64>, bool) {
    let mut ids = HashSet::new();
    let mut all = false;
    for l in &comp.layers {
        if !l.enabled || !l.effects_active {
            continue;
        }
        for eff in &l.effects {
            if !eff.enabled {
                continue;
            }
            for p in &eff.params {
                if let Some(uid) = p.value.as_layer_ref() {
                    ids.insert(uid);
                }
                for kf in &p.keyframes {
                    if let Some(uid) = kf.value.as_layer_ref() {
                        ids.insert(uid);
                    }
                }
                if p.expression_enabled && matches!(p.value, PropValue::LayerRef(_)) {
                    all = true;
                }
            }
        }
    }
    (ids, all)
}

/// Explicit safe allowlist of effects proven independent of `ctx.time`, `ctx.seed`, `ctx.frame`,
/// and `ctx.prev_frames` when all parameters are static and contain no `LayerRef`.
fn is_effect_time_invariant(effect_id: &str) -> bool {
    effect_id.starts_with("ec.blur.")
        || effect_id.starts_with("ec.color.")
        || effect_id.starts_with("ec.keying.")
        || effect_id.starts_with("ec.matte.")
        || effect_id.starts_with("ec.perspective.")
        || matches!(
            effect_id,
            "ec.stylize.glow"
                | "ec.stylize.dropshadow"
                | "ec.stylize.mosaic"
                | "ec.stylize.posterize"
                | "ec.stylize.findedges"
                | "ec.stylize.emboss"
                | "ec.stylize.ccglass"
                | "ec.stylize.threshold"
                | "ec.stylize.roughenededges"
                | "ec.stylize.motiontile"
                | "ec.stylize.repetile"
                | "ec.stylize.bevelalpha"
                | "ec.stylize.beveledges"
                | "ec.generate.ramp"
                | "ec.generate.gradientramp"
                | "ec.transition.linearwipe"
                | "ec.generate.4colorgradient"
                | "ec.generate.fill"
                | "ec.generate.grid"
                | "ec.generate.checkerboard"
                | "ec.generate.circle"
                | "ec.generate.ellipse"
                | "ec.generate.lensflare"
                | "ec.generate.cclightburst"
                | "ec.generate.cclightrays"
                | "ec.generate.cclightsweep"
                | "ec.generate.eyedropperfill"
                | "ec.channel.invert"
                | "ec.channel.setchannels"
                | "ec.channel.shiftchannels"
                | "ec.channel.solidcomposite"
                | "ec.channel.removecolormatting"
                | "ec.channel.setmatte"
                | "ec.distort.transform"
                | "ec.distort.mirror"
                | "ec.distort.cornerpin"
                | "ec.distort.ccpowerpin"
                | "ec.distort.bulge"
                | "ec.distort.spherize"
                | "ec.distort.twirl"
                | "ec.distort.opticscompensation"
                | "ec.distort.offset"
                | "ec.distort.magnify"
                | "ec.distort.polarcoordinates"
        )
}

fn are_effects_static(layer: &Layer) -> bool {
    if !layer.effects_active || layer.effects.is_empty() {
        return true;
    }
    layer.effects.iter().all(|eff| {
        if !eff.enabled {
            return true;
        }
        if !is_effect_time_invariant(&eff.effect_id) {
            return false;
        }
        eff.params.iter().all(|p| {
            is_prop_static(p)
                && !matches!(p.value, PropValue::LayerRef(Some(_)))
        })
    })
}

fn is_pure_translate_transform(t: &Transform) -> bool {
    if !is_prop_static(&t.scale)
        || !is_prop_static(&t.z_rotation)
        || !is_prop_static(&t.x_rotation)
        || !is_prop_static(&t.y_rotation)
        || !is_prop_static(&t.orientation)
    {
        return false;
    }
    let sc = t.scale.value.as_vec3().unwrap_or([100.0, 100.0, 100.0]);
    let zr = t.z_rotation.value.as_f64().unwrap_or(0.0);
    (sc[0] - 100.0).abs() < 1e-4 && (sc[1] - 100.0).abs() < 1e-4 && zr.abs() < 1e-4
}

fn pad_image_for_styles(img: &ImageF32, origin: [f32; 2], pad: usize) -> (ImageF32, [f32; 2]) {
    if pad == 0 || img.is_empty() {
        return (img.clone(), origin);
    }
    let sw = img.width as usize;
    let sh = img.height as usize;
    let dw = sw + pad * 2;
    let dh = sh + pad * 2;
    let mut out = ImageF32::new(dw as u32, dh as u32);
    for y in 0..sh {
        let src_off = y * sw * 4;
        let dst_off = ((y + pad) * dw + pad) * 4;
        out.data[dst_off..dst_off + sw * 4].copy_from_slice(&img.data[src_off..src_off + sw * 4]);
    }
    (out, [origin[0] + pad as f32, origin[1] + pad as f32])
}

#[inline]
fn is_prop_static(p: &Property) -> bool {
    p.keyframes.is_empty() && !(p.expression_enabled && p.expression.is_some())
}

fn is_transform_static(t: &Transform) -> bool {
    is_prop_static(&t.anchor_point)
        && is_prop_static(&t.position)
        && t.position_x.as_ref().is_none_or(is_prop_static)
        && t.position_y.as_ref().is_none_or(is_prop_static)
        && t.position_z.as_ref().is_none_or(is_prop_static)
        && is_prop_static(&t.scale)
        && is_prop_static(&t.orientation)
        && is_prop_static(&t.x_rotation)
        && is_prop_static(&t.y_rotation)
        && is_prop_static(&t.z_rotation)
        && is_prop_static(&t.opacity)
}

fn are_layer_styles_static(layer: &Layer) -> bool {
    layer.layer_styles.iter().all(|s| {
        if !s.enabled() {
            return true;
        }
        match s {
            LayerStyle::DropShadow { color, opacity, angle, distance, spread, size, noise, .. } => {
                is_prop_static(color)
                    && is_prop_static(opacity)
                    && is_prop_static(angle)
                    && is_prop_static(distance)
                    && is_prop_static(spread)
                    && is_prop_static(size)
                    && is_prop_static(noise)
            }
            LayerStyle::InnerShadow { color, opacity, angle, distance, choke, size, noise, .. } => {
                is_prop_static(color)
                    && is_prop_static(opacity)
                    && is_prop_static(angle)
                    && is_prop_static(distance)
                    && is_prop_static(choke)
                    && is_prop_static(size)
                    && is_prop_static(noise)
            }
            LayerStyle::OuterGlow { opacity, noise, color, spread, size, range, jitter, .. } => {
                is_prop_static(opacity)
                    && is_prop_static(noise)
                    && is_prop_static(color)
                    && is_prop_static(spread)
                    && is_prop_static(size)
                    && is_prop_static(range)
                    && is_prop_static(jitter)
            }
            LayerStyle::InnerGlow { opacity, noise, color, choke, size, range, jitter, .. } => {
                is_prop_static(opacity)
                    && is_prop_static(noise)
                    && is_prop_static(color)
                    && is_prop_static(choke)
                    && is_prop_static(size)
                    && is_prop_static(range)
                    && is_prop_static(jitter)
            }
            LayerStyle::BevelEmboss {
                depth,
                size,
                soften,
                angle,
                altitude,
                highlight_color,
                highlight_opacity,
                shadow_color,
                shadow_opacity,
                ..
            } => {
                is_prop_static(depth)
                    && is_prop_static(size)
                    && is_prop_static(soften)
                    && is_prop_static(angle)
                    && is_prop_static(altitude)
                    && is_prop_static(highlight_color)
                    && is_prop_static(highlight_opacity)
                    && is_prop_static(shadow_color)
                    && is_prop_static(shadow_opacity)
            }
            LayerStyle::Satin { color, opacity, angle, distance, size, .. } => {
                is_prop_static(color)
                    && is_prop_static(opacity)
                    && is_prop_static(angle)
                    && is_prop_static(distance)
                    && is_prop_static(size)
            }
            LayerStyle::ColorOverlay { color, opacity, .. } => is_prop_static(color) && is_prop_static(opacity),
            LayerStyle::GradientOverlay { opacity, angle, scale, offset, .. } => {
                is_prop_static(opacity)
                    && is_prop_static(angle)
                    && is_prop_static(scale)
                    && is_prop_static(offset)
            }
            LayerStyle::Stroke { color, size, opacity, .. } => {
                is_prop_static(color) && is_prop_static(size) && is_prop_static(opacity)
            }
        }
    })
}

fn are_masks_static(layer: &Layer) -> bool {
    layer.masks.iter().all(|m| {
        m.mode == crate::model::MaskMode::None
            || (is_prop_static(&m.path)
                && is_prop_static(&m.feather)
                && is_prop_static(&m.opacity)
                && is_prop_static(&m.expansion))
    })
}

fn is_shape_transform_static(t: &ShapeTransform) -> bool {
    is_prop_static(&t.anchor_point)
        && is_prop_static(&t.position)
        && is_prop_static(&t.scale)
        && is_prop_static(&t.skew)
        && is_prop_static(&t.skew_axis)
        && is_prop_static(&t.rotation)
        && is_prop_static(&t.opacity)
}

fn is_shape_list_static(items: &[ShapeItem]) -> bool {
    for item in items {
        if !item.enabled() {
            continue;
        }
        let ok = match item {
            ShapeItem::Group { items: g, transform, .. } => {
                is_shape_transform_static(transform) && is_shape_list_static(g)
            }
            ShapeItem::Rect { size, position, roundness, .. } => {
                is_prop_static(size) && is_prop_static(position) && is_prop_static(roundness)
            }
            ShapeItem::Ellipse { size, position, .. } => is_prop_static(size) && is_prop_static(position),
            ShapeItem::Polystar {
                points,
                position,
                rotation,
                inner_radius,
                outer_radius,
                inner_roundness,
                outer_roundness,
                ..
            } => {
                is_prop_static(points)
                    && is_prop_static(position)
                    && is_prop_static(rotation)
                    && is_prop_static(inner_radius)
                    && is_prop_static(outer_radius)
                    && is_prop_static(inner_roundness)
                    && is_prop_static(outer_roundness)
            }
            ShapeItem::Path { path, .. } => is_prop_static(path),
            ShapeItem::Fill { color, opacity, .. } => is_prop_static(color) && is_prop_static(opacity),
            ShapeItem::Stroke { color, opacity, width, miter_limit, dashes, dash_offset, .. } => {
                is_prop_static(color)
                    && is_prop_static(opacity)
                    && is_prop_static(width)
                    && is_prop_static(miter_limit)
                    && is_prop_static(dash_offset)
                    && dashes.iter().all(is_prop_static)
            }
            ShapeItem::GradientFill { start_point, end_point, highlight_length, highlight_angle, opacity, .. } => {
                is_prop_static(start_point)
                    && is_prop_static(end_point)
                    && is_prop_static(highlight_length)
                    && is_prop_static(highlight_angle)
                    && is_prop_static(opacity)
            }
            ShapeItem::GradientStroke {
                start_point,
                end_point,
                highlight_length,
                highlight_angle,
                opacity,
                width,
                miter_limit,
                dashes,
                dash_offset,
                ..
            } => {
                is_prop_static(start_point)
                    && is_prop_static(end_point)
                    && is_prop_static(highlight_length)
                    && is_prop_static(highlight_angle)
                    && is_prop_static(opacity)
                    && is_prop_static(width)
                    && is_prop_static(miter_limit)
                    && is_prop_static(dash_offset)
                    && dashes.iter().all(is_prop_static)
            }
            ShapeItem::TrimPaths { start, end, offset, .. } => {
                is_prop_static(start) && is_prop_static(end) && is_prop_static(offset)
            }
            ShapeItem::Repeater { copies, offset, transform, start_opacity, end_opacity, .. } => {
                is_prop_static(copies)
                    && is_prop_static(offset)
                    && is_shape_transform_static(transform)
                    && is_prop_static(start_opacity)
                    && is_prop_static(end_opacity)
            }
            ShapeItem::RoundCorners { radius, .. } => is_prop_static(radius),
            ShapeItem::OffsetPaths { amount, miter_limit, copies, copy_offset, .. } => {
                is_prop_static(amount)
                    && is_prop_static(miter_limit)
                    && is_prop_static(copies)
                    && is_prop_static(copy_offset)
            }
            ShapeItem::ZigZag { size, ridges_per_segment, .. } => {
                is_prop_static(size) && is_prop_static(ridges_per_segment)
            }
            ShapeItem::Twist { angle, center, .. } => is_prop_static(angle) && is_prop_static(center),
            ShapeItem::PuckerBloat { amount, .. } => is_prop_static(amount),
            ShapeItem::MergePaths { .. } => true,
            ShapeItem::WigglePaths { .. } | ShapeItem::WiggleTransform { .. } => false,
        };
        if !ok {
            return false;
        }
    }
    true
}

/// Crops `img` to the tight bounding box of non-empty pixels (alpha or RGB > 1e-6), shifting `origin`.
fn tight_crop_image(img: ImageF32, origin: [f32; 2]) -> (ImageF32, [f32; 2]) {
    if img.is_empty() {
        return (img, origin);
    }
    let w = img.width as usize;
    let h = img.height as usize;
    let mut min_x = w;
    let mut max_x = 0usize;
    let mut min_y = h;
    let mut max_y = 0usize;
    for y in 0..h {
        let row = &img.data[y * w * 4..(y + 1) * w * 4];
        let mut row_hit = false;
        for x in 0..w {
            let i = x * 4;
            if row[i + 3] > 1e-6 || row[i].abs() > 1e-6 || row[i + 1].abs() > 1e-6 || row[i + 2].abs() > 1e-6 {
                if x < min_x {
                    min_x = x;
                }
                if x > max_x {
                    max_x = x;
                }
                row_hit = true;
            }
        }
        if row_hit {
            if y < min_y {
                min_y = y;
            }
            if y > max_y {
                max_y = y;
            }
        }
    }
    if min_x > max_x || min_y > max_y {
        return (ImageF32::new(0, 0), origin);
    }
    let cw = max_x - min_x + 1;
    let ch = max_y - min_y + 1;
    if cw * ch * 100 >= w * h * 85 {
        return (img, origin);
    }
    let mut out = ImageF32::new(cw as u32, ch as u32);
    for ly in 0..ch {
        let src_off = ((min_y + ly) * w + min_x) * 4;
        let dst_off = ly * cw * 4;
        out.data[dst_off..dst_off + cw * 4].copy_from_slice(&img.data[src_off..src_off + cw * 4]);
    }
    (out, [origin[0] - min_x as f32, origin[1] - min_y as f32])
}

fn is_comp_fully_static(project: &Project, comp_id: u64, min_t: f64, max_t: f64, depth: u32) -> bool {
    if depth >= 6 {
        return false;
    }
    let Some(comp) = project.comp_by_id(comp_id) else {
        return false;
    };
    if comp.has_solo_layers() {
        return false;
    }
    for l in &comp.layers {
        if !l.enabled {
            continue;
        }
        if matches!(l.kind, LayerKind::Camera | LayerKind::Light | LayerKind::Null) {
            continue;
        }
        if l.in_point > min_t + 1e-9 || l.out_point < max_t - 1e-9 {
            return false;
        }
        if l.is_3d
            || l.adjustment_layer
            || l.kind == LayerKind::Adjustment
            || l.track_matte != TrackMatteType::None
            || !are_layer_styles_static(l)
            || !is_transform_static(&l.transform)
            || !is_layer_source_static(project, l, min_t, max_t, depth + 1)
        {
            return false;
        }
    }
    true
}


fn is_layer_source_static(project: &Project, layer: &Layer, min_t: f64, max_t: f64, depth: u32) -> bool {
    if !layer.enabled || layer.adjustment_layer || layer.kind == LayerKind::Adjustment {
        return false;
    }
    if layer.puppet.as_ref().is_some_and(|p| p.enabled && !p.pins.is_empty()) {
        return false;
    }
    if !are_masks_static(layer) {
        return false;
    }
    if !are_effects_static(layer) {
        return false;
    }
    match layer.kind {
        LayerKind::Solid | LayerKind::Guide => true,
        LayerKind::Footage => layer
            .source_id
            .and_then(|sid| project.footage_by_id(sid))
            .is_none_or(|f| f.kind != FootageKind::Video && f.cached_video.is_none()),
        LayerKind::Shape => is_shape_list_static(&layer.shapes),
        LayerKind::Text => layer
            .text
            .as_ref()
            .is_some_and(|doc| is_prop_static(&doc.source_text) && doc.animators.is_empty()),
        LayerKind::Precomp => {
            if layer.time_remap.as_ref().is_some_and(|p| !is_prop_static(p)) {
                return false;
            }
            let Some(sub_id) = layer.source_id else {
                return false;
            };
            let active_min = min_t.max(layer.in_point);
            let active_max = max_t.min(layer.out_point);
            if active_min > active_max {
                return true;
            }
            let t0 = layer.source_time_at(active_min);
            let t1 = layer.source_time_at(active_max);
            is_comp_fully_static(project, sub_id, t0.min(t1), t0.max(t1), depth + 1)
        }
        _ => false,
    }
}

fn is_layer_static_over_range(project: &Project, layer: &Layer, min_t: f64, max_t: f64) -> bool {
    layer.enabled
        && layer.parent_id.is_none()
        && layer.in_point <= min_t + 1e-9
        && layer.out_point >= max_t - 1e-9
        && !layer.is_3d
        && !layer.adjustment_layer
        && layer.kind != LayerKind::Adjustment
        && layer.track_matte == TrackMatteType::None
        && layer.layer_styles.is_empty()
        && is_transform_static(&layer.transform)
        && is_layer_source_static(project, layer, min_t, max_t, 0)
}

/// Builds a [`BatchRenderPlan`] for rendering `times` of `comp_id`.
#[allow(clippy::too_many_arguments)]
pub fn build_batch_render_plan(
    project: &Project,
    comp_id: u64,
    times: &[f64],
    opts: &RenderOptions,
    effect_runner: EffectRunner<'_>,
    expr_eval: Option<ExprEvalFn<'_>>,
    compute_object_ids: bool,
) -> BatchRenderPlan {
    let Some(comp) = project.comp_by_id(comp_id) else {
        return BatchRenderPlan {
            sources: HashMap::new(),
            styled_sources: HashMap::new(),
            dynamic_text_sources: HashMap::new(),
            dynamic_text_styled_sources: HashMap::new(),
            dynamic_text_layers: HashSet::new(),
            masks: HashMap::new(),
            base_image: None,
            base_yuv: None,
            dynamic_top_count: 0,
        };
    };
    let min_t = times.iter().copied().fold(f64::INFINITY, f64::min);
    let max_t = times.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let scale = opts.resolution_scale.clamp(0.05, 4.0);
    let out_w = ((comp.width as f32) * scale).round().max(1.0) as u32;
    let out_h = ((comp.height as f32) * scale).round().max(1.0) as u32;

    let mut comp_queue = vec![(comp_id, min_t, max_t)];
    let mut seen_comps = HashSet::new();
    let mut cache_jobs: Vec<(u64, usize, f64)> = Vec::new();
    let mut mask_jobs: Vec<(u64, usize, f64)> = Vec::new();
    let mut has_any_text = false;

    while let Some((cid, c_min, c_max)) = comp_queue.pop() {
        if !seen_comps.insert(cid) {
            continue;
        }
        let Some(c) = project.comp_by_id(cid) else { continue };
        for (idx, l) in c.layers.iter().enumerate() {
            if !l.enabled {
                continue;
            }
            if l.kind == LayerKind::Text {
                has_any_text = true;
            }
            let active_lo = c_min.max(l.in_point);
            let active_hi = c_max.min(l.out_point);
            let sample_t = if active_lo <= active_hi {
                0.5 * (active_lo + active_hi)
            } else {
                l.in_point.max(0.0)
            };
            let is_plain_solid = matches!(l.kind, LayerKind::Solid | LayerKind::Guide)
                && l.masks.is_empty()
                && !(l.effects_active && l.effects.iter().any(|e| e.enabled))
                && l.puppet.as_ref().is_none_or(|pm| !pm.enabled || pm.pins.is_empty())
                && l.layer_styles.is_empty();
            if is_plain_solid {
                // Uniform solids are rendered directly with zero source buffer allocation.
            } else if is_layer_source_static(project, l, c_min, c_max, 0) {
                cache_jobs.push((cid, idx, sample_t));
            } else {
                if !l.masks.is_empty() && are_masks_static(l) {
                    mask_jobs.push((cid, idx, sample_t));
                }
                if l.kind == LayerKind::Precomp
                    && let Some(sub_id) = l.source_id
                {
                    let s0 = l.source_time_at(c_min);
                    let s1 = l.source_time_at(c_max);
                    comp_queue.push((sub_id, s0.min(s1), s0.max(s1)));
                }
            }
        }
    }

    if has_any_text {
        let _ = crate::text::font::global_font_library();
    }

    let dummy_frame = RenderFrame::new(1, 1);
    let empty_aux: HashMap<u64, ImageF32> = HashMap::new();

    // Collect active source time windows for lazy-decoded video footage so they prefetch
    // in parallel alongside static layer rasterization (only decoding frames actually rendered!).
    let mut video_ranges: HashMap<u64, (f64, f64)> = HashMap::new();
    for &cid in &seen_comps {
        let Some(c) = project.comp_by_id(cid) else { continue };
        for l in &c.layers {
            if !l.enabled || l.kind != LayerKind::Footage {
                continue;
            }
            let Some(sid) = l.source_id else { continue };
            let Some(foot) = project.footage_by_id(sid) else { continue };
            if foot.cached_video.is_none() {
                continue;
            }
            let active_lo = min_t.max(l.in_point);
            let active_hi = max_t.min(l.out_point);
            if active_lo > active_hi + 1e-6 {
                continue;
            }
            let s0 = l.source_time_at(active_lo).max(0.0);
            let s1 = l.source_time_at(active_hi).max(0.0);
            let lo = s0.min(s1);
            let hi = s0.max(s1);
            video_ranges
                .entry(sid)
                .and_modify(|(e0, e1)| {
                    *e0 = e0.min(lo);
                    *e1 = e1.max(hi);
                })
                .or_insert((lo, hi));
        }
    }

    let (_, sources): ((), StaticSourceCache) = rayon::join(
        || {
            video_ranges.par_iter().for_each(|(&sid, &(lo, hi))| {
                if let Some(foot) = project.footage_by_id(sid)
                    && let Some(ref vid) = foot.cached_video
                {
                    vid.prefetch_range(lo, hi);
                }
            });
        },
        || cache_jobs
        .par_iter()
        .filter_map(|&(cid, idx, sample_t)| {
            let c = project.comp_by_id(cid)?;
            let layer = &c.layers[idx];
            let mut visited = HashSet::new();
            visited.insert(cid);
            let (img, org, es) = render_layer_local_source(
                project,
                c,
                layer,
                idx,
                scale,
                sample_t,
                opts,
                effect_runner,
                expr_eval,
                0,
                &mut visited,
                &dummy_frame,
                &empty_aux,
                None,
            );
            let (img, org) = if matches!(layer.kind, LayerKind::Precomp | LayerKind::Shape | LayerKind::Text) {
                tight_crop_image(img, org)
            } else {
                (img, org)
            };
            Some(((cid, layer.uid), (img, org, es)))
        })
        .collect(),
    );

    let masks: StaticMaskCache = mask_jobs
        .par_iter()
        .filter_map(|&(cid, idx, sample_t)| {
            let c = project.comp_by_id(cid)?;
            let layer = &c.layers[idx];
            let eval_scale = if scale < 1.0 - 1e-4 { scale } else { 1.0 };
            let (mw, mh) = match layer.kind {
                LayerKind::Precomp => {
                    let sub = layer.source_id.and_then(|id| project.comp_by_id(id))?;
                    let w = ((sub.width as f32) * eval_scale).round().max(1.0) as u32;
                    let h = ((sub.height as f32) * eval_scale).round().max(1.0) as u32;
                    (w, h)
                }
                _ => return None,
            };
            let roi = try_single_add_mask_roi(&layer.masks, mw, mh, sample_t, eval_scale)?;
            Some(((cid, layer.uid), roi))
        })
        .collect();

    // Pre-bake static layer styles for pure-translation 2D layers (e.g. CSS text-shadow / box-shadow cards)
    // so animated translate/opacity frames skip per-frame Gaussian blur and full-canvas allocations.
    let styled_jobs: Vec<(u64, usize, f64, usize)> = if (scale - 1.0).abs() <= 1e-4 {
        let mut jobs = Vec::new();
        for &cid in &seen_comps {
            let Some(c) = project.comp_by_id(cid) else { continue };
            for (idx, l) in c.layers.iter().enumerate() {
                if !l.enabled
                    || l.is_3d
                    || l.parent_id.is_some()
                    || l.layer_styles.is_empty()
                    || !l.layer_styles.iter().any(|s| s.enabled())
                    || !are_layer_styles_static(l)
                    || !is_pure_translate_transform(&l.transform)
                    || !sources.contains_key(&(cid, l.uid))
                {
                    continue;
                }
                let active_lo = min_t.max(l.in_point);
                let active_hi = max_t.min(l.out_point);
                let sample_t = if active_lo <= active_hi {
                    0.5 * (active_lo + active_hi)
                } else {
                    l.in_point.max(0.0)
                };
                if let Some(pad) = max_style_pad(&l.layer_styles, sample_t, scale) {
                    jobs.push((cid, idx, sample_t, pad));
                }
            }
        }
        jobs
    } else {
        Vec::new()
    };

    let styled_sources: StaticSourceCache = styled_jobs
        .par_iter()
        .filter_map(|&(cid, idx, sample_t, pad)| {
            let c = project.comp_by_id(cid)?;
            let layer = &c.layers[idx];
            let (local_img, local_org, es) = sources.get(&(cid, layer.uid))?;
            if (*es - 1.0).abs() > 1e-4 || local_img.is_empty() {
                return None;
            }
            let (padded, pad_org) = pad_image_for_styles(local_img, *local_org, pad);
            let styled = apply_layer_styles_scaled(&padded, &layer.layer_styles, c.global_light, sample_t, scale);
            let (cropped, crop_org) = tight_crop_image(styled, pad_org);
            Some(((cid, layer.uid), (cropped, crop_org, *es)))
        })
        .collect();

    // Pre-rasterize & pre-style unique strings of dynamic `source_text` layers (e.g. counters /
    // captions holding the same string across multiple frames) in parallel across all cores.
    let mut dyn_text_jobs: Vec<(u64, usize, String, f64)> = Vec::new();
    let mut dynamic_text_layers: HashSet<(u64, u64)> = HashSet::new();
    if times.len() > 1 {
        for &cid in &seen_comps {
            if cid != comp_id {
                continue;
            }
            let Some(c) = project.comp_by_id(cid) else { continue };
            for (idx, l) in c.layers.iter().enumerate() {
                if !l.enabled
                    || l.kind != LayerKind::Text
                    || sources.contains_key(&(cid, l.uid))
                    || !are_masks_static(l)
                    || !are_effects_static(l)
                    || l.puppet.as_ref().is_some_and(|pm| pm.enabled && !pm.pins.is_empty())
                {
                    continue;
                }
                let Some(ref doc) = l.text else { continue };
                if !doc.animators.is_empty() || doc.source_text.expression.is_some() {
                    continue;
                }
                let mut seen_str: HashMap<String, f64> = HashMap::new();
                let mut active_frames = 0usize;
                for &t in times {
                    if t < l.in_point - 1e-9 || t >= l.out_point - 1e-9 {
                        continue;
                    }
                    active_frames += 1;
                    let s = doc.text_at(t);
                    seen_str.entry(s).or_insert(t);
                    if seen_str.len() > 256 {
                        break;
                    }
                }
                if !seen_str.is_empty() && seen_str.len() <= 256 && seen_str.len() < active_frames {
                    dynamic_text_layers.insert((cid, l.uid));
                    for (s, sample_t) in seen_str {
                        dyn_text_jobs.push((cid, idx, s, sample_t));
                    }
                }
            }
        }
    }

    let dynamic_text_sources: DynamicTextCache = dyn_text_jobs
        .par_iter()
        .filter_map(|(cid, idx, text_key, sample_t)| {
            let c = project.comp_by_id(*cid)?;
            let layer = &c.layers[*idx];
            let mut visited = HashSet::new();
            visited.insert(*cid);
            let (img, org, es) = render_layer_local_source(
                project,
                c,
                layer,
                *idx,
                scale,
                *sample_t,
                opts,
                effect_runner,
                expr_eval,
                0,
                &mut visited,
                &dummy_frame,
                &empty_aux,
                None,
            );
            Some(((*cid, layer.uid, text_key.clone()), (img, org, es)))
        })
        .collect();

    let dyn_styled_jobs: Vec<(u64, usize, String, f64, usize)> = if (scale - 1.0).abs() <= 1e-4 {
        dyn_text_jobs
            .iter()
            .filter_map(|(cid, idx, text_key, sample_t)| {
                let c = project.comp_by_id(*cid)?;
                let l = &c.layers[*idx];
                if l.is_3d
                    || l.parent_id.is_some()
                    || l.layer_styles.is_empty()
                    || !l.layer_styles.iter().any(|s| s.enabled())
                    || !are_layer_styles_static(l)
                    || !is_pure_translate_transform(&l.transform)
                {
                    return None;
                }
                let pad = max_style_pad(&l.layer_styles, *sample_t, scale)?;
                Some((*cid, *idx, text_key.clone(), *sample_t, pad))
            })
            .collect()
    } else {
        Vec::new()
    };

    let dynamic_text_styled_sources: DynamicTextCache = dyn_styled_jobs
        .par_iter()
        .filter_map(|(cid, idx, text_key, sample_t, pad)| {
            let c = project.comp_by_id(*cid)?;
            let layer = &c.layers[*idx];
            let (local_img, local_org, es) = dynamic_text_sources.get(&(*cid, layer.uid, text_key.clone()))?;
            if (*es - 1.0).abs() > 1e-4 || local_img.is_empty() {
                return None;
            }
            let (padded, pad_org) = pad_image_for_styles(local_img, *local_org, *pad);
            let styled = apply_layer_styles_scaled(&padded, &layer.layer_styles, c.global_light, *sample_t, scale);
            let (cropped, crop_org) = tight_crop_image(styled, pad_org);
            Some(((*cid, layer.uid, text_key.clone()), (cropped, crop_org, *es)))
        })
        .collect();

    let mut plan = BatchRenderPlan {
        sources,
        styled_sources,
        dynamic_text_sources,
        dynamic_text_styled_sources,
        dynamic_text_layers,
        masks,
        base_image: None,
        base_yuv: None,
        dynamic_top_count: comp.layers.len(),
    };

    let (aux_needed_ids, aux_needed_all) = collect_needed_aux_layers(comp);
    let need_aux_layers = aux_needed_all || !aux_needed_ids.is_empty();
    let mut implicit_matte_indices: HashSet<usize> = HashSet::new();
    for (idx, layer) in comp.layers.iter().enumerate() {
        if layer.track_matte != TrackMatteType::None && layer.track_matte_layer_id.is_none() && idx > 0 {
            implicit_matte_indices.insert(idx - 1);
        }
    }

    if !comp.has_solo_layers() && !need_aux_layers && !opts.show_wireframes && !compute_object_ids && times.len() > 1 {
        let bg = [
            comp.bg_color[0] as f32,
            comp.bg_color[1] as f32,
            comp.bg_color[2] as f32,
            comp.bg_color[3] as f32,
        ];
        let mut base = ImageF32::filled(out_w, out_h, bg);
        let mut consumed = 0usize;
        for idx in (0..comp.layers.len()).rev() {
            let layer = &comp.layers[idx];
            if matches!(layer.kind, LayerKind::Camera | LayerKind::Light | LayerKind::Null)
                || implicit_matte_indices.contains(&idx)
                || !layer.enabled
            {
                consumed += 1;
                continue;
            }
            if !is_layer_static_over_range(project, layer, min_t, max_t) {
                break;
            }
            let is_plain_solid = matches!(layer.kind, LayerKind::Solid | LayerKind::Guide)
                && layer.masks.is_empty()
                && !(layer.effects_active && layer.effects.iter().any(|e| e.enabled))
                && layer.puppet.as_ref().is_none_or(|pm| !pm.enabled || pm.pins.is_empty())
                && layer.layer_styles.is_empty();
            if is_plain_solid {
                let opacity = (eval_prop_f64(project, comp, layer, &layer.transform.opacity, min_t, opts, expr_eval, 100.0)
                    * 0.01)
                    .clamp(0.0, 1.0) as f32;
                if opacity > 1e-6 {
                    let (sw, sh, col) = resolve_solid_source(project, comp, layer);
                    let world_2d = layer_world_matrix_2d_with_expr(project, comp, layer.uid, min_t, opts, expr_eval);
                    let to_out = Mat2D::scale(scale, scale).mul(world_2d);
                    composite_solid_direct(
                        &mut base,
                        None,
                        layer.uid as u32,
                        sw as f32,
                        sh as f32,
                        col,
                        to_out,
                        layer.blend_mode,
                        opacity,
                        layer.uid as u32,
                        true,
                    );
                }
                consumed += 1;
                continue;
            }
            let Some((local_img, local_origin, eval_scale)) = plan.sources.get(&(comp_id, layer.uid)) else {
                break;
            };
            let opacity = (eval_prop_f64(project, comp, layer, &layer.transform.opacity, min_t, opts, expr_eval, 100.0)
                * 0.01)
                .clamp(0.0, 1.0) as f32;
            if opacity > 1e-6 && !local_img.is_empty() {
                let world_2d = layer_world_matrix_2d_with_expr(project, comp, layer.uid, min_t, opts, expr_eval);
                let to_out = if (*eval_scale - 1.0).abs() <= 1e-4 {
                    Mat2D::scale(scale, scale)
                        .mul(world_2d)
                        .mul(Mat2D::translate(-local_origin[0], -local_origin[1]))
                } else {
                    let inv_eval = 1.0 / *eval_scale;
                    Mat2D::scale(scale, scale)
                        .mul(world_2d)
                        .mul(Mat2D::scale(inv_eval, inv_eval))
                        .mul(Mat2D::translate(-local_origin[0], -local_origin[1]))
                };
                composite_warped_direct(
                    &mut base,
                    None,
                    layer.uid as u32,
                    local_img,
                    to_out,
                    layer.quality_best,
                    layer.blend_mode,
                    opacity,
                    layer.uid as u32,
                    true,
                );
            }
            consumed += 1;
        }
        for idx in (comp.layers.len() - consumed)..comp.layers.len() {
            plan.sources.remove(&(comp_id, comp.layers[idx].uid));
        }
        let base_yuv = crate::export::craft_codecs::f32_rgba_to_yuv420(
            &base.data,
            base.width as usize,
            base.height as usize,
        );
        plan.base_image = Some(base);
        plan.base_yuv = Some(base_yuv);
        plan.dynamic_top_count = comp.layers.len() - consumed;
    }

    plan
}

/// Renders a single frame of composition `comp_id` at `time` seconds into a multi-channel `RenderFrame`.
pub fn render_comp_frame(
    project: &Project,
    comp_id: u64,
    time: f64,
    opts: &RenderOptions,
    effect_runner: EffectRunner<'_>,
    expr_eval: Option<ExprEvalFn<'_>>,
) -> RenderFrame {
    render_comp_frame_with_plan(project, comp_id, time, opts, effect_runner, expr_eval, None, true, None)
}

/// Renders a single frame using an optional [`BatchRenderPlan`] and optional reusable output `ImageF32`.
#[allow(clippy::too_many_arguments)]
pub fn render_comp_frame_with_plan(
    project: &Project,
    comp_id: u64,
    time: f64,
    opts: &RenderOptions,
    effect_runner: EffectRunner<'_>,
    expr_eval: Option<ExprEvalFn<'_>>,
    plan: Option<&BatchRenderPlan>,
    compute_object_ids: bool,
    reuse_buf: Option<ImageF32>,
) -> RenderFrame {
    let _p = crate::profile::scope(|| {
        format!(
            "FRAME comp {comp_id} @ {time:.3}s scale {} {:?} {:?}",
            opts.resolution_scale, opts.quality, opts.backend
        )
    });
    if plan.is_none() && project.comps().any(|c| c.layers.iter().any(|l| l.kind == LayerKind::Text)) {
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
            render_comp_recursive(
                project,
                comp_id,
                time,
                opts,
                effect_runner,
                expr_eval,
                0,
                &mut visited,
                plan,
                compute_object_ids,
                reuse_buf,
            )
        })
    })
}

/// Renders a batch of frame timestamps in parallel across all CPU cores while sharing a single
/// [`BatchRenderPlan`].
#[allow(clippy::too_many_arguments)]
pub fn render_comp_frames_batch(
    project: &Project,
    comp_id: u64,
    times: &[f64],
    opts: &RenderOptions,
    effect_runner: EffectRunner<'_>,
    expr_eval: Option<ExprEvalFn<'_>>,
    compute_object_ids: bool,
) -> Vec<RenderFrame> {
    if times.is_empty() {
        return Vec::new();
    }
    if times.len() == 1 {
        return vec![render_comp_frame_with_plan(
            project,
            comp_id,
            times[0],
            opts,
            effect_runner,
            expr_eval,
            None,
            compute_object_ids,
            None,
        )];
    }
    let effective_backend = match opts.backend {
        RenderBackend::Auto => crate::gpu::active_backend(),
        explicit => explicit,
    };
    let plan = with_backend(effective_backend, || {
        with_quality(opts.quality, || {
            build_batch_render_plan(project, comp_id, times, opts, effect_runner, expr_eval, compute_object_ids)
        })
    });
    times
        .par_iter()
        .map(|&t| {
            render_comp_frame_with_plan(
                project,
                comp_id,
                t,
                opts,
                effect_runner,
                expr_eval,
                Some(&plan),
                compute_object_ids,
                None,
            )
        })
        .collect()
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
    plan: Option<&BatchRenderPlan>,
    compute_object_ids: bool,
    reuse_buf: Option<ImageF32>,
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

    let (mut frame, layer_count) = if depth == 0 {
        if let Some(p) = plan
            && let Some(ref base) = p.base_image
            && base.width == out_w
            && base.height == out_h
        {
            let img = match reuse_buf {
                Some(mut buf) if buf.width == out_w && buf.height == out_h => {
                    buf.data.copy_from_slice(&base.data);
                    buf
                }
                _ => base.clone(),
            };
            (RenderFrame::from_image(img), p.dynamic_top_count.min(comp.layers.len()))
        } else {
            let bg = [
                comp.bg_color[0] as f32,
                comp.bg_color[1] as f32,
                comp.bg_color[2] as f32,
                comp.bg_color[3] as f32,
            ];
            let bottom_covers_all = !comp.has_solo_layers()
                && comp.layers.iter().rev().find(|l| {
                    l.enabled && !matches!(l.kind, LayerKind::Camera | LayerKind::Light | LayerKind::Null)
                }).is_some_and(|l| {
                    l.kind == LayerKind::Footage
                        && !l.is_3d
                        && l.parent_id.is_none()
                        && l.masks.is_empty()
                        && !(l.effects_active && l.effects.iter().any(|e| e.enabled))
                        && l.layer_styles.is_empty()
                        && l.track_matte == TrackMatteType::None
                        && l.blend_mode == BlendMode::Normal
                        && time >= l.in_point - 1e-9
                        && time < l.out_point - 1e-9
                        && l.source_id
                            .and_then(|sid| project.footage_by_id(sid))
                            .and_then(|f| f.cached_video.as_ref())
                            .is_some_and(|v| {
                                // Never skip comp background clear if video carries an alpha plane (e.g. WebM VP9+alpha)
                                // or RGBA frames that may have transparency.
                                if v.frames.iter().any(|f| f.a.is_some()) {
                                    return false;
                                }
                                let op = eval_prop_f64(project, comp, l, &l.transform.opacity, time, opts, expr_eval, 100.0);
                                if op < 99.99 {
                                    return false;
                                }
                                let w2d = layer_world_matrix_2d_with_expr(project, comp, l.uid, time, opts, expr_eval);
                                let m = Mat2D::scale(scale, scale).mul(w2d);
                                m.b.abs() < 1e-5
                                    && m.c.abs() < 1e-5
                                    && m.a > 0.0
                                    && m.d > 0.0
                                    && m.tx <= 1e-4
                                    && m.ty <= 1e-4
                                    && m.tx + m.a * v.width as f32 >= out_w as f32 - 1e-4
                                    && m.ty + m.d * v.height as f32 >= out_h as f32 - 1e-4
                            })
                });
            let img = match reuse_buf {
                Some(mut buf) if buf.width == out_w && buf.height == out_h => {
                    if !bottom_covers_all {
                        for px in buf.data.chunks_exact_mut(4) {
                            px.copy_from_slice(&bg);
                        }
                    }
                    buf
                }
                _ => {
                    if bottom_covers_all {
                        ImageF32::new(out_w, out_h)
                    } else {
                        ImageF32::filled(out_w, out_h, bg)
                    }
                }
            };
            (RenderFrame::from_image(img), comp.layers.len())
        }
    } else {
        (RenderFrame::new(out_w, out_h), comp.layers.len())
    };
    if compute_object_ids {
        frame.ensure_object_ids();
    }

    let has_solo = comp.has_solo_layers();

    // Identify implicit track matte sources (layers directly above a layer with track_matte != None
    // and track_matte_layer_id == None) so we don't double-render hidden matte sources.
    let mut implicit_matte_indices: HashSet<usize> = HashSet::new();
    for (idx, layer) in comp.layers.iter().enumerate() {
        if layer.track_matte != TrackMatteType::None && layer.track_matte_layer_id.is_none() && idx > 0 {
            implicit_matte_indices.insert(idx - 1);
        }
    }

    let (aux_needed_ids, aux_needed_all) = collect_needed_aux_layers(comp);
    let mut aux_layers: HashMap<u64, ImageF32> = HashMap::new();
    let lights = collect_scene_lights(comp, time);
    let mut pending_3d_cards: Vec<LayerCard3D> = Vec::new();
    let mut rendered_any_3d = false;

    // Composite bottom-to-top (AE layer stack: index 0 is topmost).
    for idx in (0..layer_count).rev() {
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
                plan,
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
        let opacity = (eval_prop_f64(project, comp, layer, &layer.transform.opacity, time, opts, expr_eval, 100.0)
            * 0.01)
            .clamp(0.0, 1.0) as f32;
        let use_mb = opts.motion_blur && comp.motion_blur_enabled && layer.motion_blur;
        let frame_seed = (time * comp.frame_rate.as_f64()).round() as i64;
        let seed = (frame_seed as u32).wrapping_add(layer.uid as u32);

        let layer_needed_as_aux = aux_needed_all || aux_needed_ids.contains(&layer.uid);

        // Zero-allocation direct warp+composite fast path for standard and styled 2D layers:
        // avoids allocating full-canvas 33-132 MB ImageF32 temporaries per layer per frame.
        if !use_mb
            && layer.track_matte == TrackMatteType::None
            && !layer_needed_as_aux
        {
            if opacity <= 1e-6 {
                continue;
            }
            let has_enabled_styles = layer.layer_styles.iter().any(|s| s.enabled());
            if !has_enabled_styles {
                // Plain uniform solid fast path (zero source allocation).
                let is_plain_solid = matches!(layer.kind, LayerKind::Solid | LayerKind::Guide)
                    && layer.masks.is_empty()
                    && !(layer.effects_active && layer.effects.iter().any(|e| e.enabled))
                    && layer.puppet.as_ref().is_none_or(|pm| !pm.enabled || pm.pins.is_empty());
                if is_plain_solid {
                    let (sw, sh, col) = resolve_solid_source(project, comp, layer);
                    let world_2d = layer_world_matrix_2d_with_expr(project, comp, layer.uid, time, opts, expr_eval);
                    let to_out = Mat2D::scale(scale, scale).mul(world_2d);
                    composite_solid_direct(
                        &mut frame.color,
                        frame.object_ids.as_mut(),
                        layer.uid as u32,
                        sw as f32,
                        sh as f32,
                        col,
                        to_out,
                        layer.blend_mode,
                        opacity,
                        seed,
                        plan.is_none(),
                    );
                    continue;
                }

                // Zero-alloc direct YUV420 video compositing (avoids 33 MB f32 temp buffer + double warp).
                if layer.kind == LayerKind::Footage
                    && layer.masks.is_empty()
                    && !(layer.effects_active && layer.effects.iter().any(|e| e.enabled))
                    && layer.puppet.as_ref().is_none_or(|pm| !pm.enabled || pm.pins.is_empty())
                    && layer.blend_mode == BlendMode::Normal
                    && let Some(sid) = layer.source_id
                    && let Some(footage) = project.footage_by_id(sid)
                    && let Some(ref video) = footage.cached_video
                    && let Some(yuv_frame) = video.frame_at(layer.source_time_at(time))
                {
                    let world_2d = layer_world_matrix_2d_with_expr(project, comp, layer.uid, time, opts, expr_eval);
                    let to_out = Mat2D::scale(scale, scale).mul(world_2d);
                    if composite_yuv420_warped_direct(
                        &mut frame.color,
                        frame.object_ids.as_mut(),
                        layer.uid as u32,
                        &yuv_frame,
                        to_out,
                        layer.quality_best,
                        opacity,
                        plan.is_none(),
                    ) {
                        continue;
                    }
                }

                let cached = plan.and_then(|p| p.get_source(comp_id, layer, time));
                let owned_local;
                let (local_img, local_origin, eval_scale) = if let Some((img, org, es)) = cached {
                    (img, *org, *es)
                } else {
                    owned_local = render_layer_local_source(
                        project,
                        comp,
                        layer,
                        idx,
                        scale,
                        time,
                        opts,
                        effect_runner,
                        expr_eval,
                        depth,
                        visited,
                        &frame,
                        &aux_layers,
                        plan,
                    );
                    (&owned_local.0, owned_local.1, owned_local.2)
                };
                if local_img.is_empty() {
                    continue;
                }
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
                composite_warped_direct(
                    &mut frame.color,
                    frame.object_ids.as_mut(),
                    layer.uid as u32,
                    local_img,
                    to_out,
                    layer.quality_best,
                    layer.blend_mode,
                    opacity,
                    seed,
                    plan.is_none(),
                );
                continue;
            } else if let Some((styled_img, styled_origin, eval_scale)) =
                plan.and_then(|p| p.get_styled_source(comp_id, layer, time))
            {
                if !styled_img.is_empty() {
                    let world_2d = layer_world_matrix_2d_with_expr(project, comp, layer.uid, time, opts, expr_eval);
                    let to_out = if (*eval_scale - 1.0).abs() <= 1e-4 {
                        Mat2D::scale(scale, scale)
                            .mul(world_2d)
                            .mul(Mat2D::translate(-styled_origin[0], -styled_origin[1]))
                    } else {
                        let inv_eval = 1.0 / *eval_scale;
                        Mat2D::scale(scale, scale)
                            .mul(world_2d)
                            .mul(Mat2D::scale(inv_eval, inv_eval))
                            .mul(Mat2D::translate(-styled_origin[0], -styled_origin[1]))
                    };
                    composite_warped_direct(
                        &mut frame.color,
                        frame.object_ids.as_mut(),
                        layer.uid as u32,
                        styled_img,
                        to_out,
                        layer.quality_best,
                        layer.blend_mode,
                        opacity,
                        seed,
                        plan.is_none(),
                    );
                }
                continue;
            } else if let Some(pad) = max_style_pad(&layer.layer_styles, time, scale) {
                // Tight comp-space ROI warp + style + direct composite (zero full-canvas 33 MB allocations).
                let cached = plan.and_then(|p| p.get_source(comp_id, layer, time));
                let owned_local;
                let (local_img, local_origin, eval_scale) = if let Some((img, org, es)) = cached {
                    (img, *org, *es)
                } else {
                    owned_local = render_layer_local_source(
                        project,
                        comp,
                        layer,
                        idx,
                        scale,
                        time,
                        opts,
                        effect_runner,
                        expr_eval,
                        depth,
                        visited,
                        &frame,
                        &aux_layers,
                        plan,
                    );
                    (&owned_local.0, owned_local.1, owned_local.2)
                };
                if local_img.is_empty() {
                    continue;
                }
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
                let sw_f = local_img.width as f32;
                let sh_f = local_img.height as f32;
                let corners = [
                    to_out.transform_point([0.0, 0.0]),
                    to_out.transform_point([sw_f, 0.0]),
                    to_out.transform_point([sw_f, sh_f]),
                    to_out.transform_point([0.0, sh_f]),
                ];
                let min_x = corners.iter().map(|c| c[0]).fold(f32::INFINITY, f32::min);
                let max_x = corners.iter().map(|c| c[0]).fold(f32::NEG_INFINITY, f32::max);
                let min_y = corners.iter().map(|c| c[1]).fold(f32::INFINITY, f32::min);
                let max_y = corners.iter().map(|c| c[1]).fold(f32::NEG_INFINITY, f32::max);
                let rx0 = (min_x.floor() as i32 - pad as i32).clamp(0, out_w as i32) as usize;
                let ry0 = (min_y.floor() as i32 - pad as i32).clamp(0, out_h as i32) as usize;
                let rx1 = (max_x.ceil() as i32 + 1 + pad as i32).clamp(0, out_w as i32) as usize;
                let ry1 = (max_y.ceil() as i32 + 1 + pad as i32).clamp(0, out_h as i32) as usize;
                if rx0 < rx1 && ry0 < ry1 {
                    let rw = (rx1 - rx0) as u32;
                    let rh = (ry1 - ry0) as u32;
                    let local_to_roi = Mat2D::translate(-(rx0 as f32), -(ry0 as f32)).mul(to_out);
                    let mut roi_img = ImageF32::new(rw, rh);
                    composite_warped_direct(
                        &mut roi_img,
                        None,
                        0,
                        local_img,
                        local_to_roi,
                        layer.quality_best,
                        BlendMode::Normal,
                        1.0,
                        seed,
                        false,
                    );
                    let styled_roi = apply_layer_styles_scaled(&roi_img, &layer.layer_styles, comp.global_light, time, scale);
                    composite_warped_direct(
                        &mut frame.color,
                        frame.object_ids.as_mut(),
                        layer.uid as u32,
                        &styled_roi,
                        Mat2D::translate(rx0 as f32, ry0 as f32),
                        false,
                        layer.blend_mode,
                        opacity,
                        seed,
                        plan.is_none(),
                    );
                }
                continue;
            }
        }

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
        let _p = crate::profile::scope(|| format!("  blend+ids `{}`", layer.name));
        composite_image_blend(
            &mut frame.color,
            &layer_img,
            layer.blend_mode,
            opacity,
            seed,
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

        if layer_needed_as_aux {
            aux_layers.insert(layer.uid, layer_img);
        }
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
        compute_object_ids: frame.object_ids.is_some(),
        compute_normals: frame.object_ids.is_some(),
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
            None,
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
    plan: Option<&BatchRenderPlan>,
) -> Option<LayerCard3D> {
    // Check if this Footage layer is a 3D OBJ/STL mesh!
    let mesh3d = load_layer_mesh3d(project, layer);

    let req_scale = opts.resolution_scale.clamp(0.05, 4.0);
    let is_plain_solid = matches!(layer.kind, LayerKind::Solid | LayerKind::Guide)
        && layer.masks.is_empty()
        && !(layer.effects_active && layer.effects.iter().any(|e| e.enabled))
        && layer.puppet.as_ref().is_none_or(|pm| !pm.enabled || pm.pins.is_empty())
        && layer.layer_styles.is_empty()
        && mesh3d.is_none();

    let (mut img, scaled_origin, eval_scale, logical_dims) = if is_plain_solid {
        let (sw, sh, col) = resolve_solid_source(project, comp, layer);
        (ImageF32::filled(1, 1, col), [0.0, 0.0], 1.0_f32, Some((sw.max(1) as f32, sh.max(1) as f32)))
    } else if let Some((cached_img, cached_org, es)) = plan.and_then(|p| p.get_source(comp.id, layer, time)) {
        (cached_img.clone(), *cached_org, *es, None)
    } else {
        let (im, org, es) = render_layer_local_source(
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
            plan,
        );
        (im, org, es, None)
    };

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

    let (w, h) = logical_dims.unwrap_or(((img.width.max(1) as f32) * inv_s, (img.height.max(1) as f32) * inv_s));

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
            None,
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
    plan: Option<&BatchRenderPlan>,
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
            let has_effects = layer.effects_active && layer.effects.iter().any(|e| e.enabled);
            if !has_active_puppet && (!has_effects || shape_effects_support_tight_crop(&layer.effects)) {
                let extra_pad = if has_effects {
                    estimate_shape_effects_padding(&layer.effects, time, eval_scale)
                } else {
                    0.0
                };
                if extra_pad > 0.0 {
                    render_shape_layer_tight_padded(&layer.shapes, w, h, time, origin, eval_scale, extra_pad)
                } else {
                    render_shape_layer_tight(&layer.shapes, w, h, time, origin, eval_scale)
                }
            } else {
                let rendered = render_shape_layer_scaled(&layer.shapes, w, h, time, origin, eval_scale);
                (rendered, origin)
            }
        }
        LayerKind::Text => {
            if let Some(ref doc) = layer.text {
                let evaluated_doc;
                let active_doc = if opts.eval_expressions
                    && doc.source_text.expression_enabled
                    && doc.source_text.expression.is_some()
                    && let Some(eval_fn) = expr_eval
                    && let Some(val) = eval_fn(project, comp, layer, &doc.source_text, time)
                {
                    let mut d = doc.clone();
                    let s = match val {
                        PropValue::Text(t) => t,
                        PropValue::Scalar(n) => format!("{n}"),
                        other => other.as_str().unwrap_or("").to_string(),
                    };
                    d.text = s.clone();
                    d.source_text.value = PropValue::Text(s);
                    d.source_text.keyframes.clear();
                    evaluated_doc = d;
                    &evaluated_doc
                } else {
                    doc
                };
                let has_effects = layer.effects_active && layer.effects.iter().any(|e| e.enabled);
                if has_effects || !layer.masks.is_empty() {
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
                    if !is_scaled {
                        (render_text_layer(active_doc, w, h, time, origin), origin)
                    } else {
                        let mut scaled_doc = active_doc.clone();
                        let sf = eval_scale as f64;
                        scaled_doc.font_size = (scaled_doc.font_size * sf).max(1.0);
                        scaled_doc.stroke_width *= sf;
                        scaled_doc.baseline_shift *= sf;
                        if let Some(l) = scaled_doc.leading {
                            scaled_doc.leading = Some((l * sf).max(1.0));
                        }
                        if let Some([bw, bh]) = scaled_doc.box_size {
                            scaled_doc.box_size = Some([(bw * sf).max(1.0), (bh * sf).max(1.0)]);
                        }
                        (render_text_layer(&scaled_doc, w, h, time, origin), origin)
                    }
                } else {
                    let max_dim = comp.width.max(comp.height).saturating_mul(8).clamp(2048, 16_384);
                    render_text_layer_auto_bounded(active_doc, time, eval_scale, max_dim)
                }
            } else {
                (ImageF32::new(1, 1), [0.0, 0.0])
            }
        }
        LayerKind::Footage => {
            let mut src = resolve_footage_image_at(project, layer, time);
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
                    plan,
                    false,
                    None,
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
    let mut origin = origin;
    if !layer.masks.is_empty() {
        let mask_origin = if matches!(layer.kind, LayerKind::Shape | LayerKind::Text) { origin } else { [0.0, 0.0] };
        let has_effects = layer.effects_active && layer.effects.iter().any(|e| e.enabled);
        if !has_effects {
            if let Some((rx0, ry0, rw, rh, cov, op)) = plan.and_then(|p| p.masks.get(&(comp.id, layer.uid))) {
                (img, origin) = crop_image_with_mask_roi(&img, origin, *rx0, *ry0, *rw, *rh, cov, *op);
            } else if let Some((rx0, ry0, rw, rh, cov, op)) =
                try_single_add_mask_roi_offset(&layer.masks, img.width, img.height, time, eval_scale, mask_origin)
            {
                (img, origin) = crop_image_with_mask_roi(&img, origin, rx0, ry0, rw, rh, &cov, op);
            } else {
                apply_masks_to_image_scaled_offset(&mut img, &layer.masks, time, eval_scale, mask_origin);
            }
        } else {
            apply_masks_to_image_scaled_offset(&mut img, &layer.masks, time, eval_scale, mask_origin);
        }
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
        let mut ei = 0usize;
        while ei < layer.effects.len() {
            if ei + 6 <= layer.effects.len()
                && layer.effects[ei..ei + 6].iter().all(|e| e.enabled)
                && layer.effects[ei].effect_id == "ec.channel.setchannels"
                && layer.effects[ei + 1].effect_id == "ec.channel.calculations"
                && layer.effects[ei + 2].effect_id == "ec.channel.setchannels"
                && layer.effects[ei + 3].effect_id == "ec.blur.fastbox"
                && layer.effects[ei + 4].effect_id == "ec.blur.gaussian"
                && layer.effects[ei + 5].effect_id == "ec.channel.removecolormatting"
            {
                let mut p_box = eval_effect_params(project, comp, layer, &layer.effects[ei + 3], time, opts, expr_eval);
                let mut p_gau = eval_effect_params(project, comp, layer, &layer.effects[ei + 4], time, opts, expr_eval);
                if is_scaled {
                    scale_effect_params_for_resolution("ec.blur.fastbox", &mut p_box, eval_scale);
                    scale_effect_params_for_resolution("ec.blur.gaussian", &mut p_gau, eval_scale);
                }
                let box_r = p_box.get("blur_radius").and_then(|v| v.as_f64()).unwrap_or(0.0).max(0.0) as f32;
                let box_iter = p_box.get("iterations").and_then(|v| v.as_f64()).unwrap_or(3.0).round().clamp(1.0, 10.0) as f32;
                let g_blur = p_gau.get("blurriness").and_then(|v| v.as_f64()).unwrap_or(0.0).max(0.0) as f32;
                let repeat = p_gau.get("repeat_edge_pixels").and_then(|v| v.as_bool()).unwrap_or(false);
                let box_var = if box_r >= 0.5 {
                    let r = box_r.round();
                    box_iter * ((2.0 * r + 1.0).powi(2) - 1.0) / 12.0
                } else {
                    0.0
                };
                let g_sigma = if g_blur > 0.1 { (g_blur * 0.5).max(0.35) } else { 0.0 };
                let total_sigma = (box_var + g_sigma * g_sigma).sqrt();
                if total_sigma <= 0.05 {
                    ei += 6;
                    continue;
                }
                let _p = crate::profile::scope(|| {
                    format!("  effect fused-css-blur(s={total_sigma:.1}) on `{}` {}x{}", layer.name, img.width, img.height)
                });
                let is_opaque = img.data.chunks_exact(4).all(|px| px[3] >= 1.0 - 1e-5);
                if !is_opaque {
                    for px in img.data.chunks_exact_mut(4) {
                        let a = px[3].clamp(0.0, 1.0);
                        px[0] *= a;
                        px[1] *= a;
                        px[2] *= a;
                    }
                }
                let edge = if repeat {
                    crate::model::kernels::Edge::Clamp
                } else {
                    crate::model::kernels::Edge::Zero
                };
                img.data = crate::model::kernels::gaussian_blur_4ch(
                    &img.data,
                    img.width as usize,
                    img.height as usize,
                    total_sigma,
                    total_sigma,
                    edge,
                );
                if !is_opaque {
                    img.unpremultiply();
                } else if !repeat {
                    for px in img.data.chunks_exact_mut(4) {
                        let a = px[3];
                        if a > 1e-6 && a < 1.0 - 1e-5 {
                            let inv = 1.0 / a;
                            px[0] *= inv;
                            px[1] *= inv;
                            px[2] *= inv;
                        } else if a <= 1e-6 {
                            px[0] = 0.0;
                            px[1] = 0.0;
                            px[2] = 0.0;
                        }
                    }
                }
                ei += 6;
                continue;
            }
            let eff = &layer.effects[ei];
            ei += 1;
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

fn shape_effects_support_tight_crop(effects: &[crate::model::EffectInstance]) -> bool {
    effects.iter().all(|e| {
        !e.enabled
            || matches!(
                e.effect_id.as_str(),
                "ec.blur.gaussian"
                    | "ec.blur.fastbox"
                    | "ec.blur.channel"
                    | "ec.blur.directional"
                    | "ec.color.tint"
                    | "ec.generate.fill"
                    | "ec.matte.mattechoker"
            )
    })
}

fn estimate_shape_effects_padding(
    effects: &[crate::model::EffectInstance],
    time: f64,
    eval_scale: f32,
) -> f32 {
    let mut pad = 0.0_f32;
    for e in effects {
        if !e.enabled {
            continue;
        }
        match e.effect_id.as_str() {
            "ec.blur.gaussian" | "ec.blur.fastbox" => {
                let blur = e
                    .params
                    .iter()
                    .find(|p| p.match_name == "blurriness" || p.match_name == "blur_radius")
                    .and_then(|p| p.eval_at(time).as_f64())
                    .unwrap_or(10.0)
                    .max(0.0) as f32;
                pad += (blur * 1.5 * eval_scale).ceil().min(300.0) + 12.0;
            }
            "ec.matte.mattechoker" => {
                let g1 = e
                    .params
                    .iter()
                    .find(|p| p.match_name == "geometric_softness_1")
                    .and_then(|p| p.eval_at(time).as_f64())
                    .unwrap_or(0.0) as f32;
                let g2 = e
                    .params
                    .iter()
                    .find(|p| p.match_name == "geometric_softness_2")
                    .and_then(|p| p.eval_at(time).as_f64())
                    .unwrap_or(0.0) as f32;
                pad += ((g1.abs() + g2.abs()) * 2.0 * eval_scale).ceil().min(160.0) + 8.0;
            }
            _ => {}
        }
    }
    pad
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

fn resolve_footage_image_at(project: &Project, layer: &Layer, comp_time: f64) -> ImageF32 {
    let Some(sid) = layer.source_id else {
        return ImageF32::new(0, 0);
    };
    let Some(footage) = project.footage_by_id(sid) else {
        return ImageF32::new(0, 0);
    };
    if let Some(ref video) = footage.cached_video {
        let src_t = layer.source_time_at(comp_time);
        if let Some(img) = video.sample_at(src_t) {
            return img;
        }
    }
    if let Some(ref cached) = footage.cached_image {
        return cached.clone();
    }
    if matches!(footage.kind, FootageKind::Audio | FootageKind::Data | FootageKind::Model3D) {
        return ImageF32::new(0, 0);
    }
    let path = footage.active_path();
    if !path.to_str().is_some_and(|s| s.starts_with("mem://"))
        && path.exists()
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
#[inline]
fn blend_normal_dst(row: &mut [f32], i: usize, sr: f32, sg: f32, sb: f32, sa: f32) {
    if sa <= 1e-7 {
        return;
    }
    let da = row[i + 3];
    if sa >= 1.0 - 1e-6 || da <= 1e-7 {
        row[i] = sr;
        row[i + 1] = sg;
        row[i + 2] = sb;
        row[i + 3] = sa;
    } else if da >= 1.0 - 1e-6 {
        let inv_sa = 1.0 - sa;
        row[i] = sr * sa + row[i] * inv_sa;
        row[i + 1] = sg * sa + row[i + 1] * inv_sa;
        row[i + 2] = sb * sa + row[i + 2] * inv_sa;
        row[i + 3] = 1.0;
    } else {
        let da_c = da.clamp(0.0, 1.0);
        let inv_sa = 1.0 - sa;
        let out_a = sa + da_c * inv_sa;
        let inv_oa = 1.0 / out_a;
        let da_w = da_c * inv_sa;
        row[i] = (sr * sa + row[i] * da_w) * inv_oa;
        row[i + 1] = (sg * sa + row[i + 1] * da_w) * inv_oa;
        row[i + 2] = (sb * sa + row[i + 2] * da_w) * inv_oa;
        row[i + 3] = out_a;
    }
}

/// Composites a planar `Yuv420Frame` directly into `dst` for axis-aligned 2D transforms
/// (identity or scale+translate), eliminating 33 MB intermediate `ImageF32` allocation and conversion.
#[allow(clippy::too_many_arguments)]
fn composite_yuv420_warped_direct(
    dst: &mut ImageF32,
    mut object_ids: Option<&mut Vec<u32>>,
    layer_uid: u32,
    yuv: &crate::model::Yuv420Frame,
    forward: Mat2D,
    quality_best: bool,
    opacity: f32,
    allow_inner_par: bool,
) -> bool {
    if yuv.a.is_some() || forward.b.abs() >= 1e-5 || forward.c.abs() >= 1e-5 || forward.a <= 0.0 || forward.d <= 0.0 {
        return false;
    }
    let sw_u = yuv.width as usize;
    let sh_u = yuv.height as usize;
    let cw = sw_u.div_ceil(2);
    let ch = sh_u.div_ceil(2);
    if sw_u == 0 || sh_u == 0 || yuv.y.len() < sw_u * sh_u || yuv.u.len() < cw * ch || yuv.v.len() < cw * ch {
        return false;
    }
    let out_w = dst.width as usize;
    let out_h = dst.height as usize;
    if out_w == 0 || out_h == 0 || opacity <= 1e-6 {
        return true;
    }
    let lut = crate::model::image::yuv_rgb_lut(yuv.bt601);
    let opaque = opacity >= 1.0 - 1e-6;

    // Fast path 1: pure integer translation with identity scale.
    if (forward.a - 1.0).abs() < 1e-5
        && (forward.d - 1.0).abs() < 1e-5
        && (forward.tx - forward.tx.round()).abs() < 1e-4
        && (forward.ty - forward.ty.round()).abs() < 1e-4
    {
        let tx = forward.tx.round() as i32;
        let ty = forward.ty.round() as i32;
        let x0 = tx.max(0) as usize;
        let y0 = ty.max(0) as usize;
        let x1 = (tx + yuv.width as i32).min(out_w as i32).max(0) as usize;
        let y1 = (ty + yuv.height as i32).min(out_h as i32).max(0) as usize;
        if x0 >= x1 || y0 >= y1 {
            return true;
        }
        let sx0 = (x0 as i32 - tx) as usize;
        let sy0 = (y0 as i32 - ty) as usize;
        let span_w = x1 - x0;
        let span_h = y1 - y0;
        let dst_slice = &mut dst.data[y0 * out_w * 4..y1 * out_w * 4];
        let copy_row = |(ry, dst_row): (usize, &mut [f32])| {
            let sy = sy0 + ry;
            let cy = (sy >> 1).min(ch - 1);
            let y_row = &yuv.y[sy * sw_u..(sy + 1) * sw_u];
            let u_row = &yuv.u[cy * cw..(cy + 1) * cw];
            let v_row = &yuv.v[cy * cw..(cy + 1) * cw];
            if opaque && (sx0 & 1) == 0 {
                let pairs = span_w / 2;
                for p in 0..pairs {
                    let sx = sx0 + p * 2;
                    let cx = sx >> 1;
                    let u = u_row[cx] as usize;
                    let v = v_row[cx] as usize;
                    let dr = lut.cr_r[v];
                    let dg = lut.cb_g[u] + lut.cr_g[v];
                    let db = lut.cb_b[u];
                    let l0 = lut.y[y_row[sx] as usize];
                    let d0 = (x0 + p * 2) * 4;
                    dst_row[d0] = (l0 + dr).clamp(0.0, 1.0);
                    dst_row[d0 + 1] = (l0 + dg).clamp(0.0, 1.0);
                    dst_row[d0 + 2] = (l0 + db).clamp(0.0, 1.0);
                    dst_row[d0 + 3] = 1.0;

                    let l1 = lut.y[y_row[sx + 1] as usize];
                    let d1 = d0 + 4;
                    dst_row[d1] = (l1 + dr).clamp(0.0, 1.0);
                    dst_row[d1 + 1] = (l1 + dg).clamp(0.0, 1.0);
                    dst_row[d1 + 2] = (l1 + db).clamp(0.0, 1.0);
                    dst_row[d1 + 3] = 1.0;
                }
                if (span_w & 1) != 0 {
                    let lx = span_w - 1;
                    let sx = sx0 + lx;
                    let cx = (sx >> 1).min(cw - 1);
                    let u = u_row[cx] as usize;
                    let v = v_row[cx] as usize;
                    let l = lut.y[y_row[sx] as usize];
                    let di = (x0 + lx) * 4;
                    dst_row[di] = (l + lut.cr_r[v]).clamp(0.0, 1.0);
                    dst_row[di + 1] = (l + lut.cb_g[u] + lut.cr_g[v]).clamp(0.0, 1.0);
                    dst_row[di + 2] = (l + lut.cb_b[u]).clamp(0.0, 1.0);
                    dst_row[di + 3] = 1.0;
                }
            } else {
                for lx in 0..span_w {
                    let sx = sx0 + lx;
                    let cx = (sx >> 1).min(cw - 1);
                    let u = u_row[cx] as usize;
                    let v = v_row[cx] as usize;
                    let l = lut.y[y_row[sx] as usize];
                    let r = (l + lut.cr_r[v]).clamp(0.0, 1.0);
                    let g = (l + lut.cb_g[u] + lut.cr_g[v]).clamp(0.0, 1.0);
                    let b = (l + lut.cb_b[u]).clamp(0.0, 1.0);
                    let di = (x0 + lx) * 4;
                    if opaque {
                        dst_row[di] = r;
                        dst_row[di + 1] = g;
                        dst_row[di + 2] = b;
                        dst_row[di + 3] = 1.0;
                    } else {
                        blend_normal_dst(dst_row, di, r, g, b, opacity);
                    }
                }
            }
        };
        if allow_inner_par && span_w * span_h >= 262_144 {
            dst_slice.par_chunks_exact_mut(out_w * 4).enumerate().for_each(copy_row);
        } else {
            dst_slice.chunks_exact_mut(out_w * 4).enumerate().for_each(copy_row);
        }
        if let Some(ids) = object_ids.as_deref_mut()
            && opacity > 0.25
        {
            for ry in 0..span_h {
                ids[(y0 + ry) * out_w + x0..(y0 + ry) * out_w + x1].fill(layer_uid);
            }
        }
        return true;
    }

    // Fast path 2: axis-aligned scale + translate directly on 3 MB YUV420 planes.
    let inv_a = 1.0 / forward.a;
    let inv_d = 1.0 / forward.d;
    let sw = sw_u as f32;
    let sh = sh_u as f32;
    let min_x = forward.tx.floor().max(0.0) as usize;
    let max_x = (forward.tx + forward.a * sw).ceil().min(out_w as f32) as usize;
    let min_y = forward.ty.floor().max(0.0) as usize;
    let max_y = (forward.ty + forward.d * sh).ceil().min(out_h as f32) as usize;
    if min_x >= max_x || min_y >= max_y {
        return true;
    }
    // Check that all covered pixels lie cleanly inside the video frame (no transparent 1px outside border fade).
    let sx_first = (min_x as f32 + 0.5 - forward.tx) * inv_a - 0.5;
    let sx_last = ((max_x - 1) as f32 + 0.5 - forward.tx) * inv_a - 0.5;
    let sy_first = (min_y as f32 + 0.5 - forward.ty) * inv_d - 0.5;
    let sy_last = ((max_y - 1) as f32 + 0.5 - forward.ty) * inv_d - 0.5;
    let covers_interior = sx_first >= 0.0 && sx_last <= sw - 1.0 && sy_first >= 0.0 && sy_last <= sh - 1.0;
    if !covers_interior && !opaque {
        return false;
    }

    let (kr_v, kg_u, kg_v, kb_u) = if yuv.bt601 {
        (1.402_f32 / 224.0, -0.344_136_f32 / 224.0, -0.714_136_f32 / 224.0, 1.772_f32 / 224.0)
    } else {
        (1.5748_f32 / 224.0, -0.187_324_f32 / 224.0, -0.468_124_f32 / 224.0, 1.8556_f32 / 224.0)
    };
    let inv_y = 1.0_f32 / 219.0;

    let span_w = max_x - min_x;
    let span_h = max_y - min_y;
    let sw_max = sw_u - 1;
    let sh_max = sh_u - 1;
    let cw_max = cw - 1;
    let ch_max = ch - 1;

    // Precompute horizontal Y + chroma coordinates and weights once per frame.
    let x_lut: Vec<(usize, usize, f32, f32, usize, usize, f32, f32)> = (min_x..max_x)
        .map(|x| {
            let sx = ((x as f32 + 0.5 - forward.tx) * inv_a - 0.5).clamp(0.0, sw_max as f32);
            let ix0 = sx as usize;
            let ix1 = (ix0 + 1).min(sw_max);
            let fx = if quality_best { sx - ix0 as f32 } else { 0.0 };
            let cx = (sx * 0.5 - 0.25).clamp(0.0, cw_max as f32);
            let cx0 = cx as usize;
            let cx1 = (cx0 + 1).min(cw_max);
            let cfx = if quality_best { cx - cx0 as f32 } else { 0.0 };
            (ix0, ix1, 1.0 - fx, fx, cx0, cx1, 1.0 - cfx, cfx)
        })
        .collect();

    let dst_slice = &mut dst.data[min_y * out_w * 4..max_y * out_w * 4];
    let warp_row = |(ry, dst_row): (usize, &mut [f32])| {
        let y = min_y + ry;
        let sy = ((y as f32 + 0.5 - forward.ty) * inv_d - 0.5).clamp(0.0, sh_max as f32);
        let iy0 = sy as usize;
        let iy1 = (iy0 + 1).min(sh_max);
        let fy = if quality_best { sy - iy0 as f32 } else { 0.0 };
        let wy0 = 1.0 - fy;
        let cy = (sy * 0.5 - 0.25).clamp(0.0, ch_max as f32);
        let cy0 = cy as usize;
        let cy1 = (cy0 + 1).min(ch_max);
        let cfy = if quality_best { cy - cy0 as f32 } else { 0.0 };
        let cwy0 = 1.0 - cfy;

        let yr0 = &yuv.y[iy0 * sw_u..(iy0 + 1) * sw_u];
        let yr1 = &yuv.y[iy1 * sw_u..(iy1 + 1) * sw_u];
        let ur0 = &yuv.u[cy0 * cw..(cy0 + 1) * cw];
        let ur1 = &yuv.u[cy1 * cw..(cy1 + 1) * cw];
        let vr0 = &yuv.v[cy0 * cw..(cy0 + 1) * cw];
        let vr1 = &yuv.v[cy1 * cw..(cy1 + 1) * cw];

        for (lx, &(ix0, ix1, wx0, wx1, cx0, cx1, cwx0, cwx1)) in x_lut.iter().enumerate() {
            let y_val = (f32::from(yr0[ix0]) * wx0 + f32::from(yr0[ix1]) * wx1) * wy0
                + (f32::from(yr1[ix0]) * wx0 + f32::from(yr1[ix1]) * wx1) * fy;
            let u_val = (f32::from(ur0[cx0]) * cwx0 + f32::from(ur0[cx1]) * cwx1) * cwy0
                + (f32::from(ur1[cx0]) * cwx0 + f32::from(ur1[cx1]) * cwx1) * cfy;
            let v_val = (f32::from(vr0[cx0]) * cwx0 + f32::from(vr0[cx1]) * cwx1) * cwy0
                + (f32::from(vr1[cx0]) * cwx0 + f32::from(vr1[cx1]) * cwx1) * cfy;
            let l = (y_val - 16.0) * inv_y;
            let cb = u_val - 128.0;
            let cr = v_val - 128.0;
            let r = (l + kr_v * cr).clamp(0.0, 1.0);
            let g = (l + kg_u * cb + kg_v * cr).clamp(0.0, 1.0);
            let b = (l + kb_u * cb).clamp(0.0, 1.0);
            let di = (min_x + lx) * 4;
            if opaque {
                dst_row[di] = r;
                dst_row[di + 1] = g;
                dst_row[di + 2] = b;
                dst_row[di + 3] = 1.0;
            } else {
                blend_normal_dst(dst_row, di, r, g, b, opacity);
            }
        }
    };
    if allow_inner_par && span_w * span_h >= 262_144 {
        dst_slice.par_chunks_exact_mut(out_w * 4).enumerate().for_each(warp_row);
    } else {
        dst_slice.chunks_exact_mut(out_w * 4).enumerate().for_each(warp_row);
    }
    if let Some(ids) = object_ids.as_deref_mut()
        && opacity > 0.25
    {
        for ry in 0..span_h {
            ids[(min_y + ry) * out_w + min_x..(min_y + ry) * out_w + max_x].fill(layer_uid);
        }
    }
    true
}

/// Composites a uniform solid rectangle `(sw x sh)` of color `col` directly onto `dst` under affine
/// transform `forward` without allocating a source `ImageF32`.
#[allow(clippy::too_many_arguments)]
fn composite_solid_direct(
    dst: &mut ImageF32,
    mut object_ids: Option<&mut Vec<u32>>,
    layer_uid: u32,
    sw: f32,
    sh: f32,
    col: [f32; 4],
    forward: Mat2D,
    mode: BlendMode,
    opacity: f32,
    seed: u32,
    allow_inner_par: bool,
) {
    let out_w = dst.width;
    let out_h = dst.height;
    let sa = (col[3] * opacity).clamp(0.0, 1.0);
    if sw <= 0.0 || sh <= 0.0 || out_w == 0 || out_h == 0 || sa <= 1e-7 {
        return;
    }
    let det = forward.a * forward.d - forward.b * forward.c;
    if det.abs() < 1e-8 {
        return;
    }
    let corners = [
        forward.transform_point([0.0, 0.0]),
        forward.transform_point([sw, 0.0]),
        forward.transform_point([sw, sh]),
        forward.transform_point([0.0, sh]),
    ];
    let min_x = corners.iter().map(|c| c[0]).fold(f32::INFINITY, f32::min);
    let max_x = corners.iter().map(|c| c[0]).fold(f32::NEG_INFINITY, f32::max);
    let min_y = corners.iter().map(|c| c[1]).fold(f32::INFINITY, f32::min);
    let max_y = corners.iter().map(|c| c[1]).fold(f32::NEG_INFINITY, f32::max);
    let x0 = (min_x.floor() as i32).clamp(0, out_w as i32) as usize;
    let y0 = (min_y.floor() as i32).clamp(0, out_h as i32) as usize;
    let x1 = (max_x.ceil() as i32).clamp(0, out_w as i32) as usize;
    let y1 = (max_y.ceil() as i32).clamp(0, out_h as i32) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let ow = out_w as usize;
    let span_w = x1 - x0;
    let span_h = y1 - y0;

    let is_axis_aligned = forward.b.abs() < 1e-5 && forward.c.abs() < 1e-5 && forward.a > 0.0 && forward.d > 0.0;
    let inv_det = 1.0 / det;
    let ia = forward.d * inv_det;
    let ib = -forward.b * inv_det;
    let ic = -forward.c * inv_det;
    let id = forward.a * inv_det;
    let itx = -(ia * forward.tx + ic * forward.ty);
    let ity = -(ib * forward.tx + id * forward.ty);

    let dst_slice = &mut dst.data[y0 * ow * 4..y1 * ow * 4];
    let fill_row = |ry: usize, dst_row: &mut [f32]| {
        let y = y0 + ry;
        if is_axis_aligned {
            if mode == BlendMode::Normal {
                if sa >= 1.0 - 1e-6 {
                    let px = [col[0], col[1], col[2], sa];
                    for chunk in dst_row[x0 * 4..x1 * 4].chunks_exact_mut(4) {
                        chunk.copy_from_slice(&px);
                    }
                } else {
                    for x in x0..x1 {
                        blend_normal_dst(dst_row, x * 4, col[0], col[1], col[2], sa);
                    }
                }
            } else {
                let y_hash = (y as u32).wrapping_mul(0x9E37_79B1) ^ seed;
                for x in x0..x1 {
                    let di = x * 4;
                    let d = [dst_row[di], dst_row[di + 1], dst_row[di + 2], dst_row[di + 3]];
                    let out = blend_pixel_f32(d, col, mode, opacity, y_hash ^ (x as u32).wrapping_mul(0x1656_67B1));
                    dst_row[di..di + 4].copy_from_slice(&out);
                }
            }
            return;
        }
        let oy = y as f32 + 0.5;
        let y_hash = (y as u32).wrapping_mul(0x9E37_79B1) ^ seed;
        for x in x0..x1 {
            let ox = x as f32 + 0.5;
            let sx = ia * ox + ic * oy + itx;
            let sy = ib * ox + id * oy + ity;
            if sx < 0.0 || sy < 0.0 || sx >= sw || sy >= sh {
                continue;
            }
            let di = x * 4;
            if mode == BlendMode::Normal {
                blend_normal_dst(dst_row, di, col[0], col[1], col[2], sa);
            } else {
                let d = [dst_row[di], dst_row[di + 1], dst_row[di + 2], dst_row[di + 3]];
                let out = blend_pixel_f32(d, col, mode, opacity, y_hash ^ (x as u32).wrapping_mul(0x1656_67B1));
                dst_row[di..di + 4].copy_from_slice(&out);
            }
        }
    };
    if allow_inner_par && span_w * span_h >= 262_144 {
        dst_slice.par_chunks_mut(ow * 4).enumerate().for_each(|(ry, r)| fill_row(ry, r));
    } else {
        for (ry, r) in dst_slice.chunks_exact_mut(ow * 4).enumerate() {
            fill_row(ry, r);
        }
    }
    if let Some(ids) = object_ids.as_deref_mut()
        && sa > 0.25
    {
        for ry in 0..span_h {
            let y = y0 + ry;
            let id_off = y * ow;
            if is_axis_aligned {
                ids[id_off + x0..id_off + x1].fill(layer_uid);
            } else {
                let oy = y as f32 + 0.5;
                for x in x0..x1 {
                    let ox = x as f32 + 0.5;
                    let sx = ia * ox + ic * oy + itx;
                    let sy = ib * ox + id * oy + ity;
                    if sx >= 0.0 && sy >= 0.0 && sx < sw && sy < sh {
                        ids[id_off + x] = layer_uid;
                    }
                }
            }
        }
    }
}

/// Composites `src` directly onto `dst` under affine transform `forward` over only the tight
/// destination bounding box, eliminating per-layer full-canvas temporary `ImageF32` allocations.
#[allow(clippy::too_many_arguments)]
fn composite_warped_direct(
    dst: &mut ImageF32,
    mut object_ids: Option<&mut Vec<u32>>,
    layer_uid: u32,
    src: &ImageF32,
    forward: Mat2D,
    quality_best: bool,
    mode: BlendMode,
    opacity: f32,
    seed: u32,
    allow_inner_par: bool,
) {
    let out_w = dst.width;
    let out_h = dst.height;
    if src.is_empty() || out_w == 0 || out_h == 0 || opacity <= 1e-6 {
        return;
    }
    let ow = out_w as usize;
    let sw_u = src.width as usize;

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
        let x0 = tx.max(0) as usize;
        let y0 = ty.max(0) as usize;
        let x1 = (tx + src.width as i32).min(out_w as i32).max(0) as usize;
        let y1 = (ty + src.height as i32).min(out_h as i32).max(0) as usize;
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let sx0 = (x0 as i32 - tx) as usize;
        let sy0 = (y0 as i32 - ty) as usize;
        let span_w = x1 - x0;
        let span_h = y1 - y0;
        let dst_slice = &mut dst.data[y0 * ow * 4..y1 * ow * 4];
        let blend_row = |ry: usize, dst_row: &mut [f32]| {
            let y = y0 + ry;
            let src_off = ((sy0 + ry) * sw_u + sx0) * 4;
            let src_row = &src.data[src_off..src_off + span_w * 4];
            if mode == BlendMode::Normal {
                for lx in 0..span_w {
                    let si = lx * 4;
                    let sa = (src_row[si + 3] * opacity).clamp(0.0, 1.0);
                    if sa <= 1e-7 {
                        continue;
                    }
                    let di = (x0 + lx) * 4;
                    blend_normal_dst(dst_row, di, src_row[si], src_row[si + 1], src_row[si + 2], sa);
                }
            } else {
                let y_hash = (y as u32).wrapping_mul(0x9E37_79B1) ^ seed;
                for lx in 0..span_w {
                    let si = lx * 4;
                    let x = x0 + lx;
                    let di = x * 4;
                    let d = [dst_row[di], dst_row[di + 1], dst_row[di + 2], dst_row[di + 3]];
                    let s = [src_row[si], src_row[si + 1], src_row[si + 2], src_row[si + 3]];
                    let out = blend_pixel_f32(d, s, mode, opacity, y_hash ^ (x as u32).wrapping_mul(0x1656_67B1));
                    dst_row[di] = out[0];
                    dst_row[di + 1] = out[1];
                    dst_row[di + 2] = out[2];
                    dst_row[di + 3] = out[3];
                }
            }
        };
        if allow_inner_par && span_w * span_h >= 262_144 {
            dst_slice.par_chunks_mut(ow * 4).enumerate().for_each(|(ry, r)| blend_row(ry, r));
        } else {
            for (ry, r) in dst_slice.chunks_exact_mut(ow * 4).enumerate() {
                blend_row(ry, r);
            }
        }
        if let Some(ids) = object_ids.as_deref_mut() {
            for ry in 0..span_h {
                let id_off = (y0 + ry) * ow + x0;
                let src_off = ((sy0 + ry) * sw_u + sx0) * 4;
                for lx in 0..span_w {
                    if src.data[src_off + lx * 4 + 3] * opacity > 0.25 {
                        ids[id_off + lx] = layer_uid;
                    }
                }
            }
        }
        return;
    }

    let det = forward.a * forward.d - forward.b * forward.c;
    if det.abs() < 1e-8 {
        return;
    }
    let inv_det = 1.0 / det;
    let ia = forward.d * inv_det;
    let ib = -forward.b * inv_det;
    let ic = -forward.c * inv_det;
    let id = forward.a * inv_det;
    let itx = -(ia * forward.tx + ic * forward.ty);
    let ity = -(ib * forward.tx + id * forward.ty);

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
        return;
    }

    let span_w = max_x - min_x;
    let span_h = max_y - min_y;

    // Fast path: axis-aligned scale + subpixel translate with Normal blend (hoists row pointers & x LUT).
    if forward.b.abs() < 1e-5
        && forward.c.abs() < 1e-5
        && forward.a > 0.0
        && forward.d > 0.0
        && quality_best
        && mode == BlendMode::Normal
        && object_ids.is_none()
        && src.width >= 2
        && src.height >= 2
    {
        let sw_i = src.width as i32;
        let sh_i = src.height as i32;
        let srow_len = sw_u * 4;
        // Partition min_x..max_x into interior x where 0 <= ix0 && ix0 + 1 < sw_i (zero per-pixel bounds checks).
        let mut int_x0 = max_x;
        let mut int_x1 = min_x;
        for x in min_x..max_x {
            let sx = ia * (x as f32 + 0.5) + itx - 0.5;
            let ix0 = sx.floor() as i32;
            if ix0 >= 0 && ix0 + 1 < sw_i {
                if int_x0 == max_x {
                    int_x0 = x;
                }
                int_x1 = x + 1;
            }
        }
        let x_lut: Vec<(usize, f32, f32)> = if int_x0 < int_x1 {
            (int_x0..int_x1)
                .map(|x| {
                    let sx = ia * (x as f32 + 0.5) + itx - 0.5;
                    let ix0 = sx.floor() as usize;
                    let fx = sx - ix0 as f32;
                    (ix0 * 4, 1.0 - fx, fx)
                })
                .collect()
        } else {
            Vec::new()
        };
        let dst_slice = &mut dst.data[min_y * ow * 4..max_y * ow * 4];
        let warp_aa_row = |(row_off, dst_row): (usize, &mut [f32])| {
            let y = min_y + row_off;
            let sy = id * (y as f32 + 0.5) + ity - 0.5;
            if sy < -1.0 || sy > sh {
                return;
            }
            let iy0 = sy.floor() as i32;
            if iy0 >= 0 && iy0 + 1 < sh_i && !x_lut.is_empty() {
                let fy = sy - iy0 as f32;
                let wy0 = 1.0 - fy;
                let r0 = &src.data[iy0 as usize * srow_len..(iy0 as usize + 1) * srow_len];
                let r1 = &src.data[(iy0 as usize + 1) * srow_len..(iy0 as usize + 2) * srow_len];
                // Left edge (0..2 px)
                for x in min_x..int_x0 {
                    let sx = ia * (x as f32 + 0.5) + itx - 0.5;
                    if sx < -1.0 || sx > sw {
                        continue;
                    }
                    let px = src.sample_bilinear(sx, sy);
                    let sa = (px[3] * opacity).clamp(0.0, 1.0);
                    if sa > 1e-7 {
                        blend_normal_dst(dst_row, x * 4, px[0], px[1], px[2], sa);
                    }
                }
                // Interior (branchless hoisted row pointers)
                for (lx, &(i0, wx0, wx1)) in x_lut.iter().enumerate() {
                    let i1 = i0 + 4;
                    let a = (r0[i0 + 3] * wx0 + r0[i1 + 3] * wx1) * wy0 + (r1[i0 + 3] * wx0 + r1[i1 + 3] * wx1) * fy;
                    let sa = (a * opacity).clamp(0.0, 1.0);
                    if sa <= 1e-7 {
                        continue;
                    }
                    let r = (r0[i0] * wx0 + r0[i1] * wx1) * wy0 + (r1[i0] * wx0 + r1[i1] * wx1) * fy;
                    let g = (r0[i0 + 1] * wx0 + r0[i1 + 1] * wx1) * wy0 + (r1[i0 + 1] * wx0 + r1[i1 + 1] * wx1) * fy;
                    let b = (r0[i0 + 2] * wx0 + r0[i1 + 2] * wx1) * wy0 + (r1[i0 + 2] * wx0 + r1[i1 + 2] * wx1) * fy;
                    blend_normal_dst(dst_row, (int_x0 + lx) * 4, r, g, b, sa);
                }
                // Right edge (0..2 px)
                for x in int_x1..max_x {
                    let sx = ia * (x as f32 + 0.5) + itx - 0.5;
                    if sx < -1.0 || sx > sw {
                        continue;
                    }
                    let px = src.sample_bilinear(sx, sy);
                    let sa = (px[3] * opacity).clamp(0.0, 1.0);
                    if sa > 1e-7 {
                        blend_normal_dst(dst_row, x * 4, px[0], px[1], px[2], sa);
                    }
                }
            } else {
                for x in min_x..max_x {
                    let sx = ia * (x as f32 + 0.5) + itx - 0.5;
                    if sx < -1.0 || sx > sw {
                        continue;
                    }
                    let px = src.sample_bilinear(sx, sy);
                    let sa = (px[3] * opacity).clamp(0.0, 1.0);
                    if sa > 1e-7 {
                        blend_normal_dst(dst_row, x * 4, px[0], px[1], px[2], sa);
                    }
                }
            }
        };
        if allow_inner_par && span_w * span_h >= 262_144 {
            dst_slice.par_chunks_exact_mut(ow * 4).enumerate().for_each(warp_aa_row);
        } else {
            dst_slice.chunks_exact_mut(ow * 4).enumerate().for_each(warp_aa_row);
        }
        return;
    }

    let dst_slice = &mut dst.data[min_y * ow * 4..max_y * ow * 4];
    let warp_row = |row_off: usize, dst_row: &mut [f32]| {
        let y = min_y + row_off;
        let dy = y as f32 + 0.5;
        let y_hash = (y as u32).wrapping_mul(0x9E37_79B1) ^ seed;
        let base_sx = ic * dy + itx - 0.5;
        let base_sy = id * dy + ity - 0.5;
        for x in min_x..max_x {
            let dx = x as f32 + 0.5;
            let sx = ia * dx + base_sx;
            let sy = ib * dx + base_sy;
            if sx < -1.0 || sy < -1.0 || sx > sw || sy > sh {
                continue;
            }
            let px = if quality_best {
                src.sample_bilinear(sx, sy)
            } else {
                src.get_pixel(sx.round() as i32, sy.round() as i32)
            };
            if px[3] <= 1e-6 && px[0].abs() <= 1e-6 && px[1].abs() <= 1e-6 && px[2].abs() <= 1e-6 {
                continue;
            }
            let di = x * 4;
            if mode == BlendMode::Normal {
                let sa = (px[3] * opacity).clamp(0.0, 1.0);
                blend_normal_dst(dst_row, di, px[0], px[1], px[2], sa);
            } else {
                let d = [dst_row[di], dst_row[di + 1], dst_row[di + 2], dst_row[di + 3]];
                let out = blend_pixel_f32(d, px, mode, opacity, y_hash ^ (x as u32).wrapping_mul(0x1656_67B1));
                dst_row[di] = out[0];
                dst_row[di + 1] = out[1];
                dst_row[di + 2] = out[2];
                dst_row[di + 3] = out[3];
            }
        }
    };
    if allow_inner_par && span_w * span_h >= 262_144 {
        dst_slice.par_chunks_mut(ow * 4).enumerate().for_each(|(ro, r)| warp_row(ro, r));
    } else {
        for (ro, r) in dst_slice.chunks_exact_mut(ow * 4).enumerate() {
            warp_row(ro, r);
        }
    }
    if let Some(ids) = object_ids.as_deref_mut() {
        for y in min_y..max_y {
            let dy = y as f32 + 0.5;
            let base_sx = ic * dy + itx - 0.5;
            let base_sy = id * dy + ity - 0.5;
            let id_row = &mut ids[y * ow..(y + 1) * ow];
            for x in min_x..max_x {
                let dx = x as f32 + 0.5;
                let sx = ia * dx + base_sx;
                let sy = ib * dx + base_sy;
                if sx < -1.0 || sy < -1.0 || sx > sw || sy > sh {
                    continue;
                }
                let px = if quality_best {
                    src.sample_bilinear(sx, sy)
                } else {
                    src.get_pixel(sx.round() as i32, sy.round() as i32)
                };
                if px[3] * opacity > 0.25 {
                    id_row[x] = layer_uid;
                }
            }
        }
    }
}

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
