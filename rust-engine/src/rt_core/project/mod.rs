// AUTO-GENERATED from crates/project (.rt) by tools/rattle_to_rust.py
#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_assignments, unreachable_patterns, clippy::all)]


/// Composition and layer header validation, active-interval evaluation, and frame count math
/// for the pure RattleFX project core.

use crate::rt_core::geom::MAX_DIM;
use crate::rt_core::time::TICKS_PER_SEC;

/// Canonical 10 EffectCraft / RattleFX layer kind tags.
pub const LAYER_KIND_SOLID: u8 = 0;
pub const LAYER_KIND_SHAPE: u8 = 1;
pub const LAYER_KIND_TEXT: u8 = 2;
pub const LAYER_KIND_FOOTAGE: u8 = 3;
pub const LAYER_KIND_PRECOMP: u8 = 4;
pub const LAYER_KIND_NULL: u8 = 5;
pub const LAYER_KIND_ADJUSTMENT: u8 = 6;
pub const LAYER_KIND_CAMERA: u8 = 7;
pub const LAYER_KIND_LIGHT: u8 = 8;
pub const LAYER_KIND_GUIDE: u8 = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompHeader {
    pub w: u32,
    pub h: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub duration_ticks: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerHeader {
    pub id: u64,
    pub kind_tag: u8,
    pub in_ticks: i64,
    pub out_ticks: i64,
    pub start_ticks: i64,
    pub is_3d: bool,
    pub enabled: bool,
}

/// Validates composition dimensions (`1..=MAX_DIM`), positive rational frame rate (`<= 1000 fps`),
/// and strictly positive duration.
pub fn validate_comp_header(h: CompHeader) -> bool {
    if h.w == 0 || h.w > MAX_DIM || h.h == 0 || h.h > MAX_DIM {
        return false;
    }
    if h.fps_num == 0 || h.fps_den == 0 {
        return false;
    }
    if (h.fps_num as u64) > (h.fps_den as u64) * 1000u64 {
        return false;
    }
    h.duration_ticks > 0
}

/// Returns `true` iff `layer` is enabled and `ticks` lies inside `[in_ticks, out_ticks)`.
pub fn layer_active_at(layer: LayerHeader, ticks: i64) -> bool {
    layer.enabled && ticks >= layer.in_ticks && ticks < layer.out_ticks
}

/// Computes the exact number of frames required to render `duration_ticks` at `frame_ticks` per frame.
/// Returns `0` for non-positive duration or frame duration; otherwise returns ceiling division.
pub fn render_frame_count(duration_ticks: i64, frame_ticks: i64) -> u64 {
    if duration_ticks <= 0 || frame_ticks <= 0 {
        return 0u64;
    }
    let dur = duration_ticks as u64;
    let ft = frame_ticks as u64;
    let q = dur / ft;
    let rem = dur % ft;
    if rem > 0 { q + 1u64 } else { q }
}

/// Computes the integer ticks per frame for a valid `CompHeader`.
pub fn comp_frame_ticks(h: CompHeader) -> i64 {
    if h.fps_num == 0 || h.fps_den == 0 {
        return 0i64;
    }
    let num = TICKS_PER_SEC * (h.fps_den as u64);
    let ticks = num / (h.fps_num as u64);
    if ticks == 0 { 1i64 } else { ticks as i64 }
}

/// Maps a composition timestamp `comp_ticks` to local layer source ticks.
pub fn layer_source_ticks(layer: LayerHeader, comp_ticks: i64) -> i64 {
    comp_ticks - layer.start_ticks
}

/// Counts how many layers in `layers` are active at `ticks`.
pub fn count_active_layers(layers: &[LayerHeader], ticks: i64) -> u32
{
    let mut count: u32 = 0;
    let mut i: usize = 0;
    while i < layers.len() {
        if layer_active_at(layers[i], ticks) {
            count += 1;
        }
        i += 1;
    }
    count
}
