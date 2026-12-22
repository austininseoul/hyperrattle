//! Rational frame rates, SMPTE timecode (drop-frame and non-drop-frame), and timeline markers.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Exact rational frame rate (`num / den` frames per second).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FrameRate {
    pub num: u32,
    pub den: u32,
}

impl FrameRate {
    pub const FPS_23_976: Self = Self { num: 24_000, den: 1001 };
    pub const FPS_24: Self = Self { num: 24, den: 1 };
    pub const FPS_25: Self = Self { num: 25, den: 1 };
    pub const FPS_29_97: Self = Self { num: 30_000, den: 1001 };
    pub const FPS_30: Self = Self { num: 30, den: 1 };
    pub const FPS_50: Self = Self { num: 50, den: 1 };
    pub const FPS_59_94: Self = Self { num: 60_000, den: 1001 };
    pub const FPS_60: Self = Self { num: 60, den: 1 };
    pub const FPS_120: Self = Self { num: 120, den: 1 };

    /// Creates a new rational frame rate (guards against zero denominator by defaulting to `1`).
    pub const fn new(num: u32, den: u32) -> Self {
        Self { num: if num == 0 { 30 } else { num }, den: if den == 0 { 1 } else { den } }
    }

    /// Constructs a rational `FrameRate` from a floating-point FPS, recognizing standard NTSC rates.
    pub fn from_f64(fps: f64) -> Self {
        if !fps.is_finite() || fps <= 0.0 {
            return Self::FPS_30;
        }
        if (fps - 23.976).abs() < 0.01 {
            return Self::FPS_23_976;
        }
        if (fps - 29.97).abs() < 0.01 {
            return Self::FPS_29_97;
        }
        if (fps - 59.94).abs() < 0.01 {
            return Self::FPS_59_94;
        }
        let rounded = fps.round();
        if (fps - rounded).abs() < 1e-4 && rounded >= 1.0 && rounded <= 1000.0 {
            return Self { num: rounded as u32, den: 1 };
        }
        let num = (fps * 1000.0).round().max(1.0) as u32;
        let g = gcd_u32(num, 1000);
        Self { num: num / g, den: 1000 / g }
    }

    /// Returns the frame rate as `f64` frames per second.
    #[inline]
    pub fn as_f64(&self) -> f64 {
        let den = if self.den == 0 { 1 } else { self.den };
        self.num as f64 / den as f64
    }

    /// Duration of one frame in seconds (`den / num`).
    #[inline]
    pub fn frame_duration(&self) -> f64 {
        let num = if self.num == 0 { 30 } else { self.num };
        let den = if self.den == 0 { 1 } else { self.den };
        den as f64 / num as f64
    }

    /// True when this rate supports SMPTE drop-frame timecode (29.97 or 59.94 fps).
    #[inline]
    pub fn is_drop_frame_capable(&self) -> bool {
        self.drop_frame_count() > 0
    }

    /// Number of frame numbers skipped at non-10th minutes in drop-frame timecode (2 for 29.97, 4 for 59.94).
    #[inline]
    pub fn drop_frame_count(&self) -> i64 {
        let fps = self.as_f64();
        if (fps - 30_000.0 / 1001.0).abs() < 0.005 {
            2
        } else if (fps - 60_000.0 / 1001.0).abs() < 0.01 {
            4
        } else {
            0
        }
    }

    /// Nominal integer timebase used for timecode display (e.g. 30 for 29.97, 60 for 59.94).
    #[inline]
    pub fn nominal_timebase(&self) -> i64 {
        self.as_f64().round().max(1.0) as i64
    }

    /// Converts a time in seconds to the nearest integer frame index.
    #[inline]
    pub fn time_to_frame(&self, time_secs: f64) -> i64 {
        (time_secs * self.as_f64()).round() as i64
    }

    /// Converts a frame index to exact time in seconds.
    #[inline]
    pub fn frame_to_time(&self, frame: i64) -> f64 {
        frame as f64 * self.frame_duration()
    }

    /// Snaps a time in seconds to the nearest frame boundary.
    #[inline]
    pub fn snap_to_frame(&self, time_secs: f64) -> f64 {
        self.frame_to_time(self.time_to_frame(time_secs))
    }
}

impl Default for FrameRate {
    fn default() -> Self {
        Self::FPS_30
    }
}

const fn gcd_u32(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    if a == 0 { 1 } else { a }
}

/// SMPTE timecode supporting non-drop-frame (`HH:MM:SS:FF`) and 29.97/59.94 drop-frame (`HH:MM:SS;FF`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Timecode {
    pub hours: u32,
    pub minutes: u32,
    pub seconds: u32,
    pub frames: u32,
    pub drop_frame: bool,
    pub negative: bool,
}

impl Timecode {
    /// Converts a frame number to a `Timecode` using SMPTE 12M drop-frame or non-drop-frame rules.
    pub fn from_frame(frame: i64, fps: FrameRate, drop_frame: bool) -> Self {
        let negative = frame < 0;
        let abs_frame = frame.unsigned_abs() as i64;
        let tb = fps.nominal_timebase();
        let drop = if drop_frame { fps.drop_frame_count() } else { 0 };

        if drop > 0 {
            let frames_per_10_min = tb * 60 * 10 - drop * 9;
            let frames_per_min = tb * 60 - drop;
            let ten_min_blocks = abs_frame / frames_per_10_min;
            let rem = abs_frame % frames_per_10_min;
            let mut display_frame = abs_frame + drop * 9 * ten_min_blocks;
            if rem >= tb * 60 {
                let extra_mins = (rem - drop) / frames_per_min;
                display_frame += drop * extra_mins;
            }
            let frames = (display_frame % tb) as u32;
            let total_secs = display_frame / tb;
            let seconds = (total_secs % 60) as u32;
            let total_mins = total_secs / 60;
            let minutes = (total_mins % 60) as u32;
            let hours = (total_mins / 60) as u32;
            Self { hours, minutes, seconds, frames, drop_frame: true, negative }
        } else {
            let frames = (abs_frame % tb) as u32;
            let total_secs = abs_frame / tb;
            let seconds = (total_secs % 60) as u32;
            let total_mins = total_secs / 60;
            let minutes = (total_mins % 60) as u32;
            let hours = (total_mins / 60) as u32;
            Self { hours, minutes, seconds, frames, drop_frame: false, negative }
        }
    }

    /// Converts this `Timecode` back to a frame number at `fps`.
    pub fn to_frame(&self, fps: FrameRate) -> i64 {
        let tb = fps.nominal_timebase();
        let total_mins = self.hours as i64 * 60 + self.minutes as i64;
        let mut frame = ((total_mins * 60) + self.seconds as i64) * tb + self.frames as i64;
        if self.drop_frame {
            let drop = fps.drop_frame_count();
            if drop > 0 {
                let dropped_mins = total_mins - (total_mins / 10);
                frame -= drop * dropped_mins;
            }
        }
        if self.negative { -frame } else { frame }
    }

    /// Converts seconds in composition time to a `Timecode`.
    pub fn from_seconds(secs: f64, fps: FrameRate, drop_frame: bool) -> Self {
        Self::from_frame(fps.time_to_frame(secs), fps, drop_frame)
    }

    /// Converts this `Timecode` to seconds in composition time.
    pub fn to_seconds(&self, fps: FrameRate) -> f64 {
        fps.frame_to_time(self.to_frame(fps))
    }

    /// Formats as `HH:MM:SS:FF` (non-drop) or `HH:MM:SS;FF` (drop-frame), with optional leading `-`.
    pub fn format(&self) -> String {
        let sign = if self.negative { "-" } else { "" };
        let sep = if self.drop_frame { ';' } else { ':' };
        format!("{sign}{:02}:{:02}:{:02}{sep}{:02}", self.hours, self.minutes, self.seconds, self.frames)
    }

    /// Parses a timecode string (`HH:MM:SS:FF`, `HH:MM:SS;FF`, or with leading `-`).
    pub fn parse(s: &str, fps: FrameRate) -> Result<Self, String> {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Err("Empty timecode string".to_string());
        }
        let (negative, rest) = if let Some(stripped) = trimmed.strip_prefix('-') {
            (true, stripped)
        } else if let Some(stripped) = trimmed.strip_prefix('+') {
            (false, stripped)
        } else {
            (false, trimmed)
        };

        let drop_frame = rest.contains(';');
        let parts: Vec<&str> = rest.split([':', ';']).collect();
        if parts.len() != 4 {
            return Err(format!("Invalid timecode '{s}': expected HH:MM:SS:FF or HH:MM:SS;FF"));
        }

        let hours: u32 = parts[0].parse().map_err(|_| format!("Invalid hours in timecode '{s}'"))?;
        let minutes: u32 = parts[1].parse().map_err(|_| format!("Invalid minutes in timecode '{s}'"))?;
        let seconds: u32 = parts[2].parse().map_err(|_| format!("Invalid seconds in timecode '{s}'"))?;
        let frames: u32 = parts[3].parse().map_err(|_| format!("Invalid frames in timecode '{s}'"))?;

        if minutes >= 60 || seconds >= 60 {
            return Err(format!("Minutes/seconds out of range in timecode '{s}'"));
        }
        let tb = fps.nominal_timebase() as u32;
        if frames >= tb {
            return Err(format!("Frame {frames} out of range for timebase {tb} in timecode '{s}'"));
        }
        if drop_frame {
            let drop = fps.drop_frame_count() as u32;
            if drop == 0 {
                return Err(format!("Drop-frame timecode '{s}' is not valid for {}/{} fps", fps.num, fps.den));
            }
            if seconds == 0 && (minutes % 10 != 0) && frames < drop {
                return Err(format!("Skipped drop-frame value in timecode '{s}'"));
            }
        }

        Ok(Self { hours, minutes, seconds, frames, drop_frame, negative })
    }
}

impl fmt::Display for Timecode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format())
    }
}

/// Composition or layer timeline marker.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub time: f64,
    pub duration: f64,
    pub comment: String,
    pub chapter: String,
    pub url: String,
    pub label: u8,
}

impl Marker {
    /// Creates a point marker at `time` with a comment.
    pub fn new(time: f64, comment: impl Into<String>) -> Self {
        Self { time, duration: 0.0, comment: comment.into(), chapter: String::new(), url: String::new(), label: 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_drop_timecode_roundtrip() {
        let fps = FrameRate::FPS_24;
        let tc = Timecode::from_frame(24 * 3661 + 13, fps, false);
        assert_eq!(tc.format(), "01:01:01:13");
        let parsed = Timecode::parse("01:01:01:13", fps).unwrap();
        assert_eq!(parsed, tc);
        assert_eq!(parsed.to_frame(fps), 24 * 3661 + 13);
    }

    #[test]
    fn drop_frame_2997_skips_frames_at_non_tenth_minutes() {
        let fps = FrameRate::FPS_29_97;
        // Frame 1799 is 00:00:59;29; frame 1800 skips 00:01:00;00 and ;01 -> 00:01:00;02.
        assert_eq!(Timecode::from_frame(1799, fps, true).format(), "00:00:59;29");
        assert_eq!(Timecode::from_frame(1800, fps, true).format(), "00:01:00;02");
        assert_eq!(Timecode::parse("00:01:00;02", fps).unwrap().to_frame(fps), 1800);
        // Skipped frames must be rejected on parse.
        assert!(Timecode::parse("00:01:00;00", fps).is_err());
        assert!(Timecode::parse("00:01:00;01", fps).is_err());
        // 10th minute does NOT drop frames (10 min = 17982 frames -> 00:10:00;00).
        assert_eq!(Timecode::from_frame(17_982, fps, true).format(), "00:10:00;00");
        assert_eq!(Timecode::parse("00:10:00;00", fps).unwrap().to_frame(fps), 17_982);
        // Full 1-hour roundtrip sweep at key boundaries.
        for f in [0, 1, 1799, 1800, 1801, 17_981, 17_982, 17_983, 107_891, 107_892] {
            let tc = Timecode::from_frame(f, fps, true);
            assert_eq!(tc.to_frame(fps), f, "roundtrip failed for frame {f} ({tc})");
        }
    }
}
