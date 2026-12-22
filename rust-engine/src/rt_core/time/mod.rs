// AUTO-GENERATED from crates/time (.rt) by tools/rattle_to_rust.py
#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_assignments, unreachable_patterns, clippy::all)]


/// Exact integer rational time, SMPTE timecode (including 29.97 drop-frame),
/// time remapping, time stretch, reverse time, and work-area clamping for RattleFX (L0).

/// 600,000 ticks per second — exact integer divisor for 24, 25, 30, 48, 50, 60, 120 fps & ms.
pub const TICKS_PER_SEC: u64 = 600_000;
pub const TICKS_PER_SEC_I64: i64 = 600_000;

/// Fixed-point basis-point scale for time stretch percentages (`10000` = 100%).
pub const STRETCH_SCALE: i64 = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rational {
    pub num: u32,
    pub den: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameRate {
    pub num: u32,
    pub den: u32,
    pub drop_frame: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timecode {
    pub hours: u32,
    pub minutes: u32,
    pub seconds: u32,
    pub frames: u32,
    pub drop_frame: bool,
}

pub fn gcd_u32(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    if a == 0 { 1 } else { a }
}

impl Rational {
    pub fn new(num: u32, den: u32) -> Rational {
        Rational {
            num,
            den: if den == 0 { 1 } else { den },
        }
    }

    pub fn is_valid(self) -> bool {
        self.den > 0
    }

    pub fn reduce(self) -> Rational {
        if self.den == 0 {
            return Rational { num: 0, den: 1 };
        }
        let g = gcd_u32(self.num, self.den);
        Rational {
            num: self.num / g,
            den: self.den / g,
        }
    }

    pub fn recip(self) -> Rational {
        if self.num == 0 {
            Rational { num: 0, den: 1 }
        } else {
            Rational {
                num: self.den,
                den: self.num,
            }
        }
    }
}

impl FrameRate {
    pub fn new(num: u32, den: u32, drop_frame: bool) -> FrameRate {
        FrameRate {
            num: if num == 0 { 1 } else { num },
            den: if den == 0 { 1 } else { den },
            drop_frame,
        }
    }

    pub fn from_rational(rate: Rational, drop_frame: bool) -> FrameRate {
        FrameRate::new(rate.num, rate.den, drop_frame)
    }

    pub fn rational(self) -> Rational {
        Rational::new(self.num, self.den)
    }

    pub fn fps_23976() -> FrameRate {
        FrameRate { num: 24_000, den: 1001, drop_frame: false }
    }

    pub fn fps_24() -> FrameRate {
        FrameRate { num: 24, den: 1, drop_frame: false }
    }

    pub fn fps_25() -> FrameRate {
        FrameRate { num: 25, den: 1, drop_frame: false }
    }

    pub fn fps_2997_df() -> FrameRate {
        FrameRate { num: 30_000, den: 1001, drop_frame: true }
    }

    pub fn fps_2997_ndf() -> FrameRate {
        FrameRate { num: 30_000, den: 1001, drop_frame: false }
    }

    pub fn fps_30() -> FrameRate {
        FrameRate { num: 30, den: 1, drop_frame: false }
    }

    pub fn fps_48() -> FrameRate {
        FrameRate { num: 48, den: 1, drop_frame: false }
    }

    pub fn fps_50() -> FrameRate {
        FrameRate { num: 50, den: 1, drop_frame: false }
    }

    pub fn fps_5994_df() -> FrameRate {
        FrameRate { num: 60_000, den: 1001, drop_frame: true }
    }

    pub fn fps_5994_ndf() -> FrameRate {
        FrameRate { num: 60_000, den: 1001, drop_frame: false }
    }

    pub fn fps_60() -> FrameRate {
        FrameRate { num: 60, den: 1, drop_frame: false }
    }

    pub fn fps_120() -> FrameRate {
        FrameRate { num: 120, den: 1, drop_frame: false }
    }

    /// Rounded nominal integer frame rate (e.g., 29.97 -> 30, 59.94 -> 60, 23.976 -> 24).
    pub fn nominal_fps(self) -> u32 {
        if self.den == 0 || self.num == 0 {
            return 1;
        }
        let n = ((self.num as u64) + (self.den as u64) / 2) / (self.den as u64);
        if n == 0 { 1 } else { n as u32 }
    }

    /// Approximate ticks per single frame (exact for integer divisors of `TICKS_PER_SEC`).
    pub fn ticks_per_frame(self) -> u64 {
        if self.num == 0 || self.den == 0 {
            return TICKS_PER_SEC;
        }
        let num = TICKS_PER_SEC * (self.den as u64);
        let den = self.num as u64;
        (num + den / 2) / den
    }
}

impl Timecode {
    pub fn new(hours: u32, minutes: u32, seconds: u32, frames: u32, drop_frame: bool) -> Timecode {
        Timecode { hours, minutes, seconds, frames, drop_frame }
    }

    pub fn zero(drop_frame: bool) -> Timecode {
        Timecode { hours: 0, minutes: 0, seconds: 0, frames: 0, drop_frame }
    }
}

/// Overflow-safe signed `(a * mul) / div` with round-to-nearest-zero-symmetric semantics.
fn mul_div_round_i64(a: i64, mul: i64, div: i64) -> i64 {
    if div == 0 {
        return 0;
    }
    let neg = (a < 0) ^ (mul < 0) ^ (div < 0);
    let ua: u64 = if a < 0 { (0u64).wrapping_sub(a as u64) } else { a as u64 };
    let um: u64 = if mul < 0 { (0u64).wrapping_sub(mul as u64) } else { mul as u64 };
    let ud: u64 = if div < 0 { (0u64).wrapping_sub(div as u64) } else { div as u64 };

    let q_base = ua / ud;
    let r_base = ua % ud;
    // q_base * um + (r_base * um + ud / 2) / ud
    let rem_prod = r_base.saturating_mul(um);
    let total = q_base
        .saturating_mul(um)
        .saturating_add((rem_prod.saturating_add(ud / 2)) / ud);

    if neg {
        (0i64).wrapping_sub(total as i64)
    } else {
        total as i64
    }
}

/// Converts a frame index to exact composition ticks using rational `fps`.
pub fn frame_to_ticks(frame: i64, fps: FrameRate) -> i64
{
    if fps.num == 0 || fps.den == 0 {
        return 0;
    }
    let scaled_den = (TICKS_PER_SEC as i64) * (fps.den as i64);
    mul_div_round_i64(frame, scaled_den, fps.num as i64)
}

/// Converts composition ticks to a frame index (floor toward negative infinity for playback alignment).
pub fn ticks_to_frame(ticks: i64, fps: FrameRate) -> i64
{
    if fps.num == 0 || fps.den == 0 {
        return 0;
    }
    let denom = (TICKS_PER_SEC as i64) * (fps.den as i64);
    let num = fps.num as i64;
    if ticks >= 0 {
        let q = ticks / denom;
        let r = ticks % denom;
        q * num + (r * num) / denom
    } else {
        let abs_t: u64 = (0u64).wrapping_sub(ticks as u64);
        let ud = denom as u64;
        let un = num as u64;
        let q = abs_t / ud;
        let r = abs_t % ud;
        let prod_r = r * un;
        let ceil_rem = (prod_r + ud - 1) / ud;
        let mag = q * un + ceil_rem;
        (0i64).wrapping_sub(mag as i64)
    }
}

/// Converts a 0-based frame count to SMPTE 29.97 drop-frame timecode.
/// Skips frames 0 and 1 at the start of every minute EXCEPT every 10th minute (00, 10, 20, 30, 40, 50).
pub fn frame_to_drop_frame_2997(frame: u64) -> Timecode
{
    // 10 minutes at 29.97 DF = 10 * 1800 - 9 * 2 = 17982 frames.
    // Minute 0 of each 10-minute block has 1800 frames; minutes 1..9 have 1798 frames each.
    let d: u64 = frame / 17_982u64;
    let m: u64 = frame % 17_982u64;
    let adj: u64 = if m < 1_800u64 {
        frame + 18u64 * d
    } else {
        let extra_min = ((m - 1_800u64) / 1_798u64) + 1u64;
        frame + 18u64 * d + 2u64 * extra_min
    };

    let frames = (adj % 30u64) as u32;
    let total_secs = adj / 30u64;
    let seconds = (total_secs % 60u64) as u32;
    let total_mins = total_secs / 60u64;
    let minutes = (total_mins % 60u64) as u32;
    let hours = (total_mins / 60u64) as u32;

    Timecode {
        hours,
        minutes,
        seconds,
        frames,
        drop_frame: true,
    }
}

/// Alias matching design contract naming (`format_drop_frame_2997`).
pub fn format_drop_frame_2997(frame: u64) -> Timecode {
    frame_to_drop_frame_2997(frame)
}

/// Converts an SMPTE 29.97 drop-frame timecode back to a 0-based frame index.
/// Exact inverse of `frame_to_drop_frame_2997` for all valid 29.97 drop-frame timecodes.
pub fn drop_frame_2997_to_frame(tc: Timecode) -> u64 {
    let total_minutes: u64 = (tc.hours as u64) * 60u64 + (tc.minutes as u64);
    let dropped: u64 = 2u64 * (total_minutes - (total_minutes / 10u64));
    let total_secs: u64 = total_minutes * 60u64 + (tc.seconds as u64);
    let raw: u64 = total_secs * 30u64 + (tc.frames as u64);
    if raw >= dropped { raw - dropped } else { 0 }
}

/// Converts a 0-based frame count to SMPTE 59.94 drop-frame timecode (drops 4 frames per non-10th minute).
pub fn frame_to_drop_frame_5994(frame: u64) -> Timecode
{
    let d: u64 = frame / 35_964u64;
    let m: u64 = frame % 35_964u64;
    let adj: u64 = if m < 3_600u64 {
        frame + 36u64 * d
    } else {
        let extra_min = ((m - 3_600u64) / 3_596u64) + 1u64;
        frame + 36u64 * d + 4u64 * extra_min
    };

    let frames = (adj % 60u64) as u32;
    let total_secs = adj / 60u64;
    let seconds = (total_secs % 60u64) as u32;
    let total_mins = total_secs / 60u64;
    let minutes = (total_mins % 60u64) as u32;
    let hours = (total_mins / 60u64) as u32;

    Timecode {
        hours,
        minutes,
        seconds,
        frames,
        drop_frame: true,
    }
}

/// Converts any 0-based frame index into SMPTE `Timecode` according to `fps`.
pub fn frame_to_timecode(frame: u64, fps: FrameRate) -> Timecode {
    let nom = fps.nominal_fps();
    if fps.drop_frame && nom == 30 {
        return frame_to_drop_frame_2997(frame);
    }
    if fps.drop_frame && nom == 60 {
        return frame_to_drop_frame_5994(frame);
    }
    let base = nom as u64;
    let frames = (frame % base) as u32;
    let total_secs = frame / base;
    let seconds = (total_secs % 60u64) as u32;
    let total_mins = total_secs / 60u64;
    let minutes = (total_mins % 60u64) as u32;
    let hours = (total_mins / 60u64) as u32;
    Timecode {
        hours,
        minutes,
        seconds,
        frames,
        drop_frame: false,
    }
}

/// Converts any SMPTE `Timecode` back to a 0-based frame index according to `fps`.
pub fn timecode_to_frame(tc: Timecode, fps: FrameRate) -> u64 {
    let nom = fps.nominal_fps();
    if tc.drop_frame && nom == 30 {
        return drop_frame_2997_to_frame(tc);
    }
    if tc.drop_frame && nom == 60 {
        let total_minutes: u64 = (tc.hours as u64) * 60u64 + (tc.minutes as u64);
        let dropped: u64 = 4u64 * (total_minutes - (total_minutes / 10u64));
        let total_secs: u64 = total_minutes * 60u64 + (tc.seconds as u64);
        let raw: u64 = total_secs * 60u64 + (tc.frames as u64);
        return if raw >= dropped { raw - dropped } else { 0 };
    }
    let total_secs: u64 =
        (tc.hours as u64) * 3600u64 + (tc.minutes as u64) * 60u64 + (tc.seconds as u64);
    total_secs * (nom as u64) + (tc.frames as u64)
}

/// Linearly remaps `comp_ticks` from `[in_point, out_point]` to `[remap_start, remap_end]`.
/// Supports reverse remapping (`remap_end < remap_start`) and holds cleanly if `out_point == in_point`.
pub fn remap_time_ticks(
    comp_ticks: i64,
    in_point: i64,
    out_point: i64,
    remap_start: i64,
    remap_end: i64,
) -> i64 {
    let span = out_point - in_point;
    if span == 0 {
        return remap_start;
    }
    let elapsed = comp_ticks - in_point;
    let dst_span = remap_end - remap_start;
    remap_start + mul_div_round_i64(elapsed, dst_span, span)
}

/// Applies time stretch around `anchor_ticks`.
/// `stretch_fp` is percentage in basis points (`10000` = 100% normal speed, `20000` = 200% half speed,
/// `5000` = 50% double speed, negative = reversed playback).
pub fn stretch_time_ticks(ticks: i64, anchor_ticks: i64, stretch_fp: i64) -> i64 {
    if stretch_fp == 0 {
        return anchor_ticks;
    }
    let delta = ticks - anchor_ticks;
    anchor_ticks + mul_div_round_i64(delta, STRETCH_SCALE, stretch_fp)
}

/// Reverses `ticks` symmetrically across `[in_point, out_point]`.
pub fn reverse_time_ticks(ticks: i64, in_point: i64, out_point: i64) -> i64 {
    out_point - (ticks - in_point)
}

/// Clamps `ticks` into the composition work area `[work_start, work_end]`.
pub fn clamp_work_area(ticks: i64, work_start: i64, work_end: i64) -> i64
{
    if work_start > work_end {
        return work_start;
    }
    if ticks < work_start {
        work_start
    } else if ticks > work_end {
        work_end
    } else {
        ticks
    }
}
