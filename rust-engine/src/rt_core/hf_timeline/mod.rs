// AUTO-GENERATED from crates/hf_timeline (.rt) by tools/rattle_to_rust.py
#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_assignments, unreachable_patterns, clippy::all)]


/// HyperFrames timeline arithmetic in whole milliseconds: clip start, duration and end, relative
/// starts ("after clip X plus 500 ms"), splits, playback rates, linear speed ramps, nested
/// compositions, host slots, and lane packing. Rates are in thousandths (`1000` = normal speed).
/// Every function accepts every argument. Within the range of its `requires` clause (times up to
/// `MAX_TIME_MS`, ramps up to `MAX_RAMP_MS`) the result is exact; above it, results saturate.

/// A cut must leave at least this much of the clip on each side.
pub const SPLIT_BOUNDARY_EPSILON_MS: u64 = 30;
/// The rate of normal speed.
pub const RATE_UNIT_MILLI: u64 = 1000;
/// The slowest playback rate (0.1x).
pub const MIN_RATE_MILLI: u64 = 100;
/// The fastest playback rate (5x).
pub const MAX_RATE_MILLI: u64 = 5000;
/// The most references that one start can follow.
pub const MAX_REF_DEPTH: u64 = 64;
/// Times and durations up to this value (about 34 years) give exact results.
pub const MAX_TIME_MS: u64 = 1_099_511_627_776;
/// The longest speed ramp (8 hours). Its integral fits in 64 bits: `10000 * d * d < 2^63`.
pub const MAX_RAMP_MS: u64 = 28_800_000;
/// Engine ticks per millisecond (`crate::rt_core::time::TICKS_PER_SEC / 1000`).
pub const TICKS_PER_MS: u64 = 600;

const MAX_REF_DEPTH_LEN: usize = 64;

/// The start of a clip: `offset` alone, or relative to the end of the clip `ref_index`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefClip {
    pub ref_index: usize,
    pub has_ref: bool,
    pub offset: i64,
    pub duration: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitResult {
    pub left_start: u64,
    pub left_duration: u64,
    pub right_start: u64,
    pub right_duration: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipInterval {
    pub start: u64,
    pub duration: u64,
}

fn min_u64(a: u64, b: u64) -> u64
{
    if a < b { a } else { b }
}

fn max_u64(a: u64, b: u64) -> u64
{
    if a < b { b } else { a }
}

/// Converts milliseconds to engine ticks.
pub fn ms_to_ticks(ms: u64) -> u64
{
    ms.saturating_mul(TICKS_PER_MS)
}

/// Converts engine ticks to milliseconds and rounds down.
pub fn ticks_to_ms(ticks: u64) -> u64
{
    ticks / TICKS_PER_MS
}

/// The end of a clip. The end is always derived; `start` and `duration` are the authored values.
pub fn derive_end(start: u64, duration: u64) -> u64
{
    start.saturating_add(duration)
}

/// The duration for a legacy authored end. An end before the start gives 0.
pub fn derive_duration(start: u64, end: u64) -> u64
{
    end.saturating_sub(start)
}

/// True if an authored end agrees with the start and the duration.
pub fn end_is_consistent(start: u64, duration: u64, end: u64) -> bool {
    end >= start && end - start == duration
}

/// The start of a clip that begins `offset` after the end of another clip.
pub fn ref_start_after(ref_end: u64, offset: u64) -> u64
{
    ref_end.saturating_add(offset)
}

/// The start of a clip that begins `offset` before the end of another clip, but not before 0.
pub fn ref_start_before(ref_end: u64, offset: u64) -> u64
{
    ref_end.saturating_sub(offset)
}

/// The start of a clip with a signed offset from the end of another clip, but not before 0.
pub fn resolve_ref_start(ref_end: u64, offset: i64) -> u64 {
    if offset < 0 {
        ref_start_before(ref_end, (0u64).wrapping_sub(offset as u64))
    } else {
        ref_start_after(ref_end, offset as u64)
    }
}

/// Counts one more reference. The count stops at `MAX_REF_DEPTH`.
pub fn ref_depth_next(depth: u64) -> u64
{
    min_u64(depth.saturating_add(1), MAX_REF_DEPTH)
}

/// The number of references that a chain can still follow.
pub fn ref_depth_left(depth: u64) -> u64
{
    MAX_REF_DEPTH.saturating_sub(depth)
}

/// The absolute start of `clips[index]`. None if an index is out of range, or if the chain has
/// more than `MAX_REF_DEPTH` references, which includes each cycle.
pub fn resolve_ref_chain(clips: &[RefClip], index: usize) -> Option<u64> {
    if index >= clips.len() {
        return None;
    }
    // Walk to the clip without a reference. `ref_depth_left` decreases in each step.
    let mut chain: [usize; MAX_REF_DEPTH_LEN] = [0; MAX_REF_DEPTH_LEN];
    let mut depth: u64 = 0;
    let mut current = index;
    while clips[current].has_ref {
        if ref_depth_left(depth) == 0 {
            return None;
        }
        chain[depth as usize] = current;
        depth = ref_depth_next(depth);
        current = clips[current].ref_index;
        if current >= clips.len() {
            return None;
        }
    }
    // Walk back and resolve each start from the end of the clip before it.
    let mut start = resolve_ref_start(0, clips[current].offset);
    while depth > 0 {
        depth -= 1;
        let end = derive_end(start, clips[current].duration);
        current = chain[depth as usize];
        start = resolve_ref_start(end, clips[current].offset);
    }
    Some(start)
}

/// True if a cut at `t` leaves at least `SPLIT_BOUNDARY_EPSILON_MS` on each side.
pub fn can_split(start: u64, duration: u64, t: u64) -> bool {
    if t < start {
        return false;
    }
    let left = t - start;
    left >= SPLIT_BOUNDARY_EPSILON_MS
        && left <= duration
        && duration - left >= SPLIT_BOUNDARY_EPSILON_MS
}

/// The duration of the part before the cut.
pub fn split_left_duration(start: u64, t: u64) -> u64
{
    t.saturating_sub(start)
}

/// The duration of the part after the cut.
pub fn split_right_duration(start: u64, duration: u64, t: u64) -> u64
{
    if t < start {
        duration.saturating_add(start - t)
    } else {
        duration.saturating_sub(t - start)
    }
}

/// Cuts a clip in two at `t`. None if `can_split` refuses the cut.
pub fn split_clip(start: u64, duration: u64, t: u64) -> Option<SplitResult> {
    if !can_split(start, duration, t) {
        return None;
    }
    Some(SplitResult {
        left_start: start,
        left_duration: split_left_duration(start, t),
        right_start: t,
        right_duration: split_right_duration(start, duration, t),
    })
}

/// Clamps a playback rate to `[MIN_RATE_MILLI, MAX_RATE_MILLI]`.
pub fn clamp_rate(rate_milli: u64) -> u64
{
    max_u64(MIN_RATE_MILLI, min_u64(rate_milli, MAX_RATE_MILLI))
}

/// The source time that `local` milliseconds of playback use at a constant rate.
pub fn source_delta(local: u64, rate_milli: u64) -> u64
{
    // `local * rate / 1000`, in two parts so that the product cannot overflow.
    let rate = clamp_rate(rate_milli);
    let whole = (local / RATE_UNIT_MILLI).saturating_mul(rate);
    let part = (local % RATE_UNIT_MILLI) * rate / RATE_UNIT_MILLI;
    whole.saturating_add(part)
}

/// The position in the media file, which stops at the end of the media.
pub fn source_time(media_start: u64, local: u64, rate_milli: u64, media_duration: u64) -> u64
{
    min_u64(media_start.saturating_add(source_delta(local, rate_milli)), media_duration)
}

/// The rate at time `t` of a linear ramp from `r0` to `r1`. After the ramp the rate is `r1`.
/// A ramp without a duration is a jump to `r1`. A longer ramp than `MAX_RAMP_MS` is cut to it.
pub fn ramp_rate_at(r0: u64, r1: u64, duration: u64, t: u64) -> u64
{
    let d = min_u64(duration, MAX_RAMP_MS);
    if d == 0 {
        return clamp_rate(r1);
    }
    let x = min_u64(t, d);
    (clamp_rate(r0) * (d - x) + clamp_rate(r1) * x) / d
}

/// The integral of the ramp rate up to `x`, times `2 * d`. It fits in 64 bits:
/// at most `5000 * x * 2 * d ≤ 10000 * MAX_RAMP_MS * MAX_RAMP_MS < 2^63`.
fn ramp_area(rate0: u64, rate1: u64, d: u64, x: u64) -> u64
{
    x * (rate0 * (2 * d - x) + rate1 * x)
}

/// The source time that the first `t` milliseconds of the ramp use: the integral of the rate,
/// `t * (R0 * (2 * d - t) + R1 * t) / (2000 * d)`. It does not grow after the end of the ramp.
/// A longer ramp than `MAX_RAMP_MS` is cut to it.
pub fn ramp_source_delta(r0: u64, r1: u64, duration: u64, t: u64) -> u64
{
    let d = min_u64(duration, MAX_RAMP_MS);
    if d == 0 {
        return 0;
    }
    ramp_area(clamp_rate(r0), clamp_rate(r1), d, min_u64(t, d)) / (2000 * d)
}

/// The position in the media file for a clip that starts with a ramp and then plays on at `r1`.
/// The sum of both parts is rounded down once, so a ramp between equal rates is a constant rate.
pub fn ramp_source_time(
    media_start: u64,
    r0: u64,
    r1: u64,
    duration: u64,
    t: u64,
    media_duration: u64,
) -> u64
{
    let d = min_u64(duration, MAX_RAMP_MS);
    if d == 0 {
        return source_time(media_start, t, r1, media_duration);
    }
    let rate = clamp_rate(r1);
    let after = t.saturating_sub(d);
    let span = 2000 * d;
    let area = ramp_area(clamp_rate(r0), rate, d, min_u64(t, d));
    // The two remainders, both in units of `1 / span`, can add up to one more millisecond.
    let tail_rest = (after % RATE_UNIT_MILLI) * rate % RATE_UNIT_MILLI;
    let carry = (area % span + tail_rest * (2 * d)) / span;
    let ramp_end = media_start.saturating_add(area / span + carry);
    min_u64(ramp_end.saturating_add(source_delta(after, rate)), media_duration)
}

/// The local time of a nested composition at the time `parent_t` of its parent.
pub fn nested_local_time(
    parent_t: u64,
    host_start: u64,
    trim: u64,
    rate_milli: u64,
    sub_duration: u64,
) -> u64
{
    source_time(trim, parent_t.saturating_sub(host_start), rate_milli, sub_duration)
}

/// True while the host clip shows the nested composition. The end does not belong to the clip.
pub fn nested_active(parent_t: u64, host_start: u64, host_duration: u64) -> bool {
    parent_t >= host_start && parent_t - host_start < host_duration
}

/// The start of a span after its host cuts it.
pub fn cut_to_host_start(start: u64, host_start: u64) -> u64
{
    max_u64(start, host_start)
}

/// The end of a span after its host cuts it. A span outside its host becomes empty.
pub fn cut_to_host_end(start: u64, end: u64, host_start: u64, host_end: u64) -> u64
{
    max_u64(cut_to_host_start(start, host_start), min_u64(end, host_end))
}

/// The earliest start in a lane for a clip that wants to begin at `start`.
pub fn lane_place(lane_end: u64, start: u64) -> u64
{
    max_u64(lane_end, start)
}

/// The end of the lane after `lane_place` adds a clip.
pub fn lane_next_end(lane_end: u64, start: u64, duration: u64) -> u64
{
    derive_end(lane_place(lane_end, start), duration)
}

/// True if the lane can take the clip without moving it.
pub fn lane_accepts(lane_end: u64, start: u64) -> bool {
    lane_end <= start
}

/// True if the two spans have a common point in time. An end does not belong to its span.
pub fn intervals_overlap(a_start: u64, a_end: u64, b_start: u64, b_end: u64) -> bool {
    max_u64(a_start, b_start) < min_u64(a_end, b_end)
}

/// The first of the `used` lanes that accepts `start`, or `used` if none does.
fn first_free_lane(lane_ends: &[u64], used: usize, start: u64) -> usize {
    let mut lane = 0;
    while lane < used && lane < lane_ends.len() {
        if lane_accepts(lane_ends[lane], start) {
            return lane;
        }
        lane += 1;
    }
    used
}

/// Puts each clip in the first lane that is free at its start and writes the lane to `lanes`.
/// Gives the number of used lanes; `lane_ends` then has the end of each of them.
/// None if the clips are not sorted by start, if `lanes` is shorter than `clips`, or if
/// `lane_ends` has too few lanes. The two outputs are then incomplete.
/// A clip without a duration still needs a lane that is free at its start, although
/// `intervals_overlap` says that it overlaps nothing.
pub fn pack_lanes(clips: &[ClipInterval], lane_ends: &mut [u64], lanes: &mut [usize]) -> Option<usize> {
    if lanes.len() < clips.len() {
        return None;
    }
    let mut used = 0;
    let mut previous = 0;
    let mut i = 0;
    while i < clips.len() {
        let clip = clips[i];
        if clip.start < previous {
            return None;
        }
        previous = clip.start;
        let lane = first_free_lane(lane_ends, used, clip.start);
        if lane >= lane_ends.len() {
            return None;
        }
        if lane == used {
            lane_ends[lane] = 0;
            used += 1;
        }
        lane_ends[lane] = lane_next_end(lane_ends[lane], clip.start, clip.duration);
        lanes[i] = lane;
        i += 1;
    }
    Some(used)
}

/// True if each clip of `lane` starts at or after the end of the clip before it in the lane.
/// The clips are sorted by start. False if `lanes` is shorter than `clips`.
pub fn lane_is_packed(clips: &[ClipInterval], lanes: &[usize], lane: usize) -> bool {
    if lanes.len() < clips.len() {
        return false;
    }
    let mut lane_end = 0;
    let mut i = 0;
    while i < clips.len() {
        if lanes[i] == lane {
            if !lane_accepts(lane_end, clips[i].start) {
                return false;
            }
            lane_end = lane_next_end(lane_end, clips[i].start, clips[i].duration);
        }
        i += 1;
    }
    true
}

#[cfg(test)]
mod tests;
