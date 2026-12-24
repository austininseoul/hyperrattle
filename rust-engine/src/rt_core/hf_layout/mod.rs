// AUTO-GENERATED from crates/hf_layout (.rt) by tools/rattle_to_rust.py
#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_assignments, unreachable_patterns, clippy::all)]


/// Integer pixel layout for HyperFrames: contain/cover fitting, even encoder sizes, centering,
/// safe areas, single-row flex layout, and stage coordinate mapping. Contain rounds down, cover rounds up.
/// Results are exact while each length is at most `MAX_LAYOUT_DIM`. Larger arguments saturate.

/// Largest documented length of a source, a frame or a stage in pixels.
pub const MAX_LAYOUT_DIM: u64 = 65_536;

/// Smallest part of a stage dimension that the action-safe area keeps, in percent.
pub const ACTION_SAFE_PCT: u64 = 90;

/// Smallest part of a stage dimension that the title-safe area keeps, in percent.
pub const TITLE_SAFE_PCT: u64 = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub w: u64,
    pub h: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutBox {
    pub x: u64,
    pub y: u64,
    pub w: u64,
    pub h: u64,
}

/// Position of the free space in a flex row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Justify {
    Start,
    Center,
    End,
    SpaceBetween,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageAspect {
    Wide16x9,
    Tall9x16,
    Square1x1,
}

fn min_len(a: u64, b: u64) -> u64
{
    if a < b { a } else { b }
}

fn max_len(a: u64, b: u64) -> u64
{
    if a < b { b } else { a }
}

/// Length along one axis for `contain`: the scaled length rounded down, at most `box_main`.
/// `src_cross == 0` gives 0.
pub fn contain_len(src_main: u64, src_cross: u64, box_main: u64, box_cross: u64) -> u64
{
    if src_cross == 0 {
        return 0;
    }
    min_len(box_main, src_main.saturating_mul(box_cross) / src_cross)
}

/// Length along one axis for `cover`: the scaled length rounded up, at least `box_main`.
/// `src_cross == 0` gives `box_main`.
pub fn cover_len(src_main: u64, src_cross: u64, box_main: u64, box_cross: u64) -> u64
{
    if src_cross == 0 {
        return box_main;
    }
    let scaled = src_main.saturating_mul(box_cross);
    max_len(box_main, scaled.saturating_add(src_cross - 1) / src_cross)
}

/// True if neither the source nor the frame has a zero axis.
pub fn both_nonempty(src: Size, frame: Size) -> bool {
    src.w > 0 && src.h > 0 && frame.w > 0 && frame.h > 0
}

/// Largest size with the aspect of `src` inside `frame`, at least 1 pixel per axis.
/// A zero axis in an input gives the zero size.
pub fn fit_contain(src: Size, frame: Size) -> Size
{
    if !both_nonempty(src, frame) {
        return Size { w: 0, h: 0 };
    }
    Size {
        w: max_len(1, contain_len(src.w, src.h, frame.w, frame.h)),
        h: max_len(1, contain_len(src.h, src.w, frame.h, frame.w)),
    }
}

/// Smallest size with the aspect of `src` that covers `frame`.
/// A zero axis in an input gives the zero size.
pub fn fit_cover(src: Size, frame: Size) -> Size
{
    if !both_nonempty(src, frame) {
        return Size { w: 0, h: 0 };
    }
    Size {
        w: cover_len(src.w, src.h, frame.w, frame.h),
        h: cover_len(src.h, src.w, frame.h, frame.w),
    }
}

/// Largest even number that is at most `v`.
pub fn even_down(v: u64) -> u64
{
    v / 2 * 2
}

/// Smallest even number that is at least `v`. `u64::MAX` has none and stays `u64::MAX`.
pub fn even_up(v: u64) -> u64
{
    v.saturating_add(v % 2)
}

/// Even length for a fitted length: rounded down, at least 2, and inside `frame`.
/// No positive even length fits into a frame below 2 pixels, so the result is 0 there.
pub fn fit_even_len(len: u64, frame: u64) -> u64
{
    min_len(even_down(frame), max_len(2, even_down(len)))
}

/// `fit_contain` with even axes of at least 2 pixels, as 4:2:0 encoders need them.
/// A zero axis in an input, or a frame axis of 1 pixel, gives the zero size.
pub fn fit_contain_even(src: Size, frame: Size) -> Size
{
    if !both_nonempty(src, frame) || frame.w < 2 || frame.h < 2 {
        return Size { w: 0, h: 0 };
    }
    let fit = fit_contain(src, frame);
    Size {
        w: fit_even_len(fit.w, frame.w),
        h: fit_even_len(fit.h, frame.h),
    }
}

/// `fit_cover` with each axis rounded up to an even length.
pub fn fit_cover_even(src: Size, frame: Size) -> Size
{
    let fit = fit_cover(src, frame);
    Size { w: even_up(fit.w), h: even_up(fit.h) }
}

/// Offset that centers `content` in `container`. Larger content starts at 0.
pub fn center_offset(container: u64, content: u64) -> u64
{
    container.saturating_sub(content) / 2
}

/// Number of content pixels to cut before a centered `container`. Smaller content is not cut.
pub fn crop_offset(content: u64, container: u64) -> u64
{
    content.saturating_sub(container) / 2
}

/// `fit_contain` centered inside the frame.
pub fn place_contain(src: Size, frame: Size) -> LayoutBox
{
    let fit = fit_contain(src, frame);
    LayoutBox {
        x: center_offset(frame.w, fit.w),
        y: center_offset(frame.h, fit.h),
        w: fit.w,
        h: fit.h,
    }
}

/// Action-safe margin on each side: 5% rounded down.
pub fn action_margin(dim: u64) -> u64
{
    dim / 20
}

/// Title-safe margin on each side: 10% rounded down.
pub fn title_margin(dim: u64) -> u64
{
    dim / 10
}

/// Length of the action-safe area, at least `ACTION_SAFE_PCT` percent of `dim`.
pub fn action_safe_len(dim: u64) -> u64
{
    dim - 2 * action_margin(dim)
}

/// Length of the title-safe area, at least `TITLE_SAFE_PCT` percent of `dim`.
pub fn title_safe_len(dim: u64) -> u64
{
    dim - 2 * title_margin(dim)
}

/// The action-safe area. It is strictly inside the stage if both dimensions are at least 20.
/// A smaller dimension has no margin, because a margin of 1 pixel could leave less than 90%.
pub fn action_safe_box(w: u64, h: u64) -> LayoutBox
{
    LayoutBox {
        x: action_margin(w),
        y: action_margin(h),
        w: action_safe_len(w),
        h: action_safe_len(h),
    }
}

/// The title-safe area. It is strictly inside the stage, and strictly inside the action-safe
/// area, if both dimensions are at least 10. A smaller dimension has no margin.
pub fn title_safe_box(w: u64, h: u64) -> LayoutBox
{
    LayoutBox {
        x: title_margin(w),
        y: title_margin(h),
        w: title_safe_len(w),
        h: title_safe_len(h),
    }
}

/// Length of `count` children with the total width `sum` and a `gap` between neighbors.
pub fn flex_used(sum: u64, count: u64, gap: u64) -> u64
{
    sum.saturating_add(count.saturating_sub(1).saturating_mul(gap))
}

/// Free length of the container, 0 if the children do not fit.
pub fn flex_free(container: u64, used: u64) -> u64
{
    container.saturating_sub(used)
}

pub fn flex_lead_center(free: u64) -> u64
{
    free / 2
}

pub fn flex_lead_end(free: u64) -> u64
{
    free
}

/// Free length before the first child.
pub fn flex_lead(justify: Justify, free: u64) -> u64
{
    match justify {
        Justify::Start => 0,
        Justify::Center => flex_lead_center(free),
        Justify::End => flex_lead_end(free),
        Justify::SpaceBetween => 0,
    }
}

/// Part of the free length before child `i` for `SpaceBetween`: `i * free / (count - 1)`.
/// `count < 2` gives 0. The split into quotient and rest keeps it exact for each `free`
/// while `i < count` and `count` is at most 2^32.
pub fn between_shift(free: u64, count: u64, i: u64) -> u64 {
    if count < 2 {
        return 0;
    }
    let spaces = count - 1;
    let whole = i.saturating_mul(free / spaces);
    let part = i.saturating_mul(free % spaces) / spaces;
    whole.saturating_add(part)
}

/// Offset of child `i`; `prefix` is the total width of the children before it.
pub fn flex_offset(lead: u64, prefix: u64, i: u64, gap: u64) -> u64
{
    lead.saturating_add(prefix).saturating_add(i.saturating_mul(gap))
}

/// Offset of child `i` for `SpaceBetween`.
pub fn between_offset(free: u64, count: u64, prefix: u64, i: u64, gap: u64) -> u64
{
    flex_offset(0, prefix, i, gap).saturating_add(between_shift(free, count, i))
}

/// Total width of the children, or `None` if they do not fit with their gaps.
/// Compares with the remaining length, so no sum can overflow.
fn fitting_sum(widths: &[u64], container: u64, gap: u64) -> Option<u64> {
    let mut sum: u64 = 0;
    let mut i: usize = 0;
    while i < widths.len() {
        let w = widths[i];
        if w > container - sum {
            return None;
        }
        sum += w;
        i += 1;
    }
    if widths.len() > 1 {
        let spaces = (widths.len() - 1) as u64;
        if gap > (container - sum) / spaces {
            return None;
        }
    }
    Some(sum)
}

/// Writes the offset of each child of a single flex row.
/// Returns false and writes nothing if the children do not fit or `offsets` is too short.
/// Entries of `offsets` after the last child keep their values.
pub fn flex_layout(
    widths: &[u64],
    container: u64,
    gap: u64,
    justify: Justify,
    offsets: &mut [u64],
) -> bool {
    if offsets.len() < widths.len() {
        return false;
    }
    let sum = match fitting_sum(widths, container, gap) {
        Some(total) => total,
        None => return false,
    };
    let count = widths.len() as u64;
    let free = flex_free(container, flex_used(sum, count, gap));
    let lead = flex_lead(justify, free);
    let mut prefix: u64 = 0;
    let mut i: usize = 0;
    while i < widths.len() && i < offsets.len() {
        offsets[i] = match justify {
            Justify::SpaceBetween => between_offset(free, count, prefix, i as u64, gap),
            _ => flex_offset(lead, prefix, i as u64, gap),
        };
        prefix = prefix.saturating_add(widths[i]);
        i += 1;
    }
    true
}

/// Pixel size of a stage preset.
pub fn stage_size(aspect: StageAspect) -> Size
{
    match aspect {
        StageAspect::Wide16x9 => Size { w: 1920, h: 1080 },
        StageAspect::Tall9x16 => Size { w: 1080, h: 1920 },
        StageAspect::Square1x1 => Size { w: 1080, h: 1080 },
    }
}

/// Maps a coordinate from a length `src` to a length `dst`, rounded down. `src == 0` gives 0.
pub fn map_coord(x: u64, src: u64, dst: u64) -> u64
{
    if src == 0 {
        return 0;
    }
    x.saturating_mul(dst) / src
}

pub fn clamp_len(len: u64, stage: u64) -> u64
{
    min_len(len, stage)
}

/// Largest position up to `pos` that keeps the clamped length inside the stage.
pub fn clamp_pos(pos: u64, len: u64, stage: u64) -> u64
{
    min_len(pos, stage.saturating_sub(clamp_len(len, stage)))
}

/// Moves a box into the stage and shortens it only if it is longer than the stage.
pub fn clamp_box(b: LayoutBox, stage: Size) -> LayoutBox
{
    LayoutBox {
        x: clamp_pos(b.x, b.w, stage.w),
        y: clamp_pos(b.y, b.h, stage.h),
        w: clamp_len(b.w, stage.w),
        h: clamp_len(b.h, stage.h),
    }
}

#[cfg(test)]
mod tests;
