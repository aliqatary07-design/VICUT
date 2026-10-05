//! Integer timeline clock.
//!
//! Floating seconds accumulate rounding errors and break frame alignment,
//! so all time is stored as integer ticks at [`TICKS_PER_SECOND`] (120_000).
//! 120_000 divides evenly by every standard frame-rate denominator,
//! including drop-frame-ish rationals:
//! - 24 fps      -> 5_000 ticks/frame
//! - 25 fps      -> 4_800 ticks/frame
//! - 30 fps      -> 4_000 ticks/frame
//! - 29.97 fps   -> 4_004 ticks/frame (30000/1001)
//! - 23.976 fps  -> 5_005 ticks/frame (24000/1001)
//! - 60 fps      -> 2_000 ticks/frame

/// Ticks per second for the whole timeline.
pub const TICKS_PER_SECOND: i64 = 120_000;

/// Integer timestamp on the timeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MediaTime(pub i64);

impl MediaTime {
    pub const ZERO: Self = Self(0);

    #[must_use]
    pub const fn from_ticks(ticks: i64) -> Self {
        Self(ticks)
    }

    #[must_use]
    pub fn from_seconds(seconds: f64) -> Self {
        Self((seconds * TICKS_PER_SECOND as f64).round() as i64)
    }

    #[must_use]
    pub fn from_frames(frames: i64, fps: FrameRate) -> Self {
        Self(frames.saturating_mul(fps.ticks_per_frame()))
    }

    #[must_use]
    pub fn as_ticks(self) -> i64 {
        self.0
    }

    #[must_use]
    pub fn as_seconds(self) -> f64 {
        self.0 as f64 / TICKS_PER_SECOND as f64
    }

    #[must_use]
    pub fn saturating_add(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }

    #[must_use]
    pub fn saturating_sub(self, other: Self) -> Self {
        Self(self.0.saturating_sub(other.0).max(0))
    }

    /// End exclusive: `start + duration`.
    #[must_use]
    pub fn end(self, duration: Self) -> Self {
        self.saturating_add(duration)
    }

    /// Snap down to the nearest frame boundary.
    #[must_use]
    pub fn snap_to_frame(self, fps: FrameRate) -> Self {
        let tpf = fps.ticks_per_frame();
        if tpf <= 0 {
            return self;
        }
        Self((self.0 / tpf) * tpf)
    }
}

/// Rational frame rate: `numerator / denominator` frames per second.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FrameRate {
    pub numerator: u32,
    pub denominator: u32,
}

impl FrameRate {
    #[must_use]
    pub const fn new(numerator: u32, denominator: u32) -> Self {
        // Guard against zero denominator at the type level by falling back to 30.
        if denominator == 0 || numerator == 0 {
            return Self {
                numerator: 30,
                denominator: 1,
            };
        }
        Self {
            numerator,
            denominator,
        }
    }

    #[must_use]
    pub const fn fps24() -> Self {
        Self {
            numerator: 24,
            denominator: 1,
        }
    }

    #[must_use]
    pub const fn fps25() -> Self {
        Self {
            numerator: 25,
            denominator: 1,
        }
    }

    #[must_use]
    pub const fn fps30() -> Self {
        Self {
            numerator: 30,
            denominator: 1,
        }
    }

    #[must_use]
    pub const fn fps60() -> Self {
        Self {
            numerator: 60,
            denominator: 1,
        }
    }

    /// 23.976 = 24000/1001.
    #[must_use]
    pub const fn fps23_976() -> Self {
        Self {
            numerator: 24_000,
            denominator: 1_001,
        }
    }

    /// 29.97 = 30000/1001.
    #[must_use]
    pub const fn fps29_97() -> Self {
        Self {
            numerator: 30_000,
            denominator: 1_001,
        }
    }

    /// Integer ticks per single frame.
    #[must_use]
    pub fn ticks_per_frame(self) -> i64 {
        (TICKS_PER_SECOND as i64 * self.denominator as i64) / self.numerator as i64
    }

    /// Frames per second as float (for display only; never for math).
    #[must_use]
    pub fn as_f64(self) -> f64 {
        self.numerator as f64 / self.denominator as f64
    }

    /// `HH:MM:SS:FF` for a timestamp at this rate.
    #[must_use]
    pub fn timecode(self, time: MediaTime) -> String {
        let tpf = self.ticks_per_frame().max(1);
        let total_frames = time.0.div_euclid(tpf);
        let fps_rounded = self.as_f64().round() as i64;
        let fps_rounded = fps_rounded.max(1);
        let frames = total_frames % fps_rounded;
        let total_seconds = total_frames / fps_rounded;
        let seconds = total_seconds % 60;
        let minutes = (total_seconds / 60) % 60;
        let hours = total_seconds / 3600;
        format!("{hours:02}:{minutes:02}:{seconds:02}:{frames:02}")
    }
}

impl Default for FrameRate {
    fn default() -> Self {
        Self::fps30()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_per_frame_matches_changelog_values() {
        assert_eq!(FrameRate::fps30().ticks_per_frame(), 4_000);
        assert_eq!(FrameRate::fps29_97().ticks_per_frame(), 4_004);
        assert_eq!(FrameRate::fps23_976().ticks_per_frame(), 5_005);
        assert_eq!(FrameRate::fps24().ticks_per_frame(), 5_000);
        assert_eq!(FrameRate::fps25().ticks_per_frame(), 4_800);
        assert_eq!(FrameRate::fps60().ticks_per_frame(), 2_000);
    }

    #[test]
    fn seconds_roundtrip() {
        let t = MediaTime::from_seconds(1.5);
        assert_eq!(t.as_ticks(), 180_000);
        assert!((t.as_seconds() - 1.5).abs() < 1e-9);
    }

    #[test]
    fn frames_roundtrip() {
        let fps = FrameRate::fps30();
        let t = MediaTime::from_frames(10, fps);
        assert_eq!(t.as_ticks(), 40_000);
    }

    #[test]
    fn snap_to_frame() {
        let fps = FrameRate::fps30();
        let t = MediaTime::from_ticks(4_001).snap_to_frame(fps);
        assert_eq!(t.as_ticks(), 4_000);
    }

    #[test]
    fn timecode_formatting() {
        let fps = FrameRate::fps30();
        assert_eq!(fps.timecode(MediaTime::ZERO), "00:00:00:00");
        assert_eq!(
            fps.timecode(MediaTime::from_frames(90, fps)),
            "00:00:03:00"
        );
    }

    #[test]
    fn invalid_rate_falls_back_to_30() {
        assert_eq!(FrameRate::new(0, 0), FrameRate::fps30());
        assert_eq!(FrameRate::new(30, 0), FrameRate::fps30());
    }
}
