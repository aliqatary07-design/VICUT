//! `vicut-audio` — V2 real-time audio crate.
//!
//! Phase 0 ships the two primitives every later phase builds on:
//! - [`MasterClock`]: the authoritative A/V clock. Played hardware sample
//!   frames are the single source of truth; timeline position is *derived*
//!   from the sample count, never from a free-running wall clock, so drift
//!   stays bounded by construction (`< 8 ms` gate from Phase 1 on).
//! - [`linear_gain`]: click-free linear gain ramps for fades/volume moves.
//!
//! The `cpal` output thread, lock-free ring buffers and DSP graph (EQ,
//! compressor, gate, ducking, LUFS) land in Phase 1 / Phase 4 behind these
//! same primitives. No audio callback ever allocates or locks: the clock
//! below is a single `AtomicU64` read/written with relaxed ordering.

use std::sync::atomic::{AtomicU64, Ordering};

use vicut_core::{MediaTime, TICKS_PER_SECOND};
use vicut_engine_api::{EngineError, EngineResult};

/// Convert a played sample-frame count to timeline ticks at `sample_rate`,
/// rounded to the nearest tick. Positions must be derived from absolute
/// sample counts through this function — summing per-block rounded
/// durations drifts. `sample_rate == 0` yields [`MediaTime::ZERO`]
/// (guarded by [`MasterClock::new`], which rejects 0). Absurd counts
/// saturate at `i64::MAX` ticks instead of overflowing.
#[must_use]
pub fn samples_to_ticks(samples: u64, sample_rate: u32) -> MediaTime {
    if sample_rate == 0 {
        return MediaTime::ZERO;
    }
    let ticks = (i128::from(samples) * i128::from(TICKS_PER_SECOND) + i128::from(sample_rate / 2))
        / i128::from(sample_rate);
    MediaTime(i64::try_from(ticks).unwrap_or(i64::MAX))
}

/// Linear gain ramp `from -> to` across `total_frames` frames.
/// `frame` is clamped to the ramp; `total_frames == 0` returns `to`.
/// Non-finite gains fail safe to silence (`0.0`) rather than poisoning
/// downstream samples with NaN — callers validate user input before
/// reaching this primitive. Math runs in `f64` so frame counts past
/// 2^24 keep full precision.
#[must_use]
pub fn linear_gain(from: f32, to: f32, frame: u64, total_frames: u64) -> f32 {
    if !from.is_finite() || !to.is_finite() {
        return 0.0;
    }
    if total_frames == 0 {
        return to;
    }
    let t = frame.min(total_frames) as f64 / total_frames as f64;
    (f64::from(from) + (f64::from(to) - f64::from(from)) * t) as f32
}

/// Authoritative audio master clock: played sample frames at a fixed
/// output sample rate. Safe to share with the audio callback thread.
#[derive(Debug)]
pub struct MasterClock {
    sample_rate: u32,
    played_samples: AtomicU64,
}

impl MasterClock {
    pub fn new(sample_rate: u32) -> EngineResult<Self> {
        if sample_rate == 0 {
            return Err(EngineError::InvalidArgument("sample_rate must be > 0"));
        }
        Ok(Self {
            sample_rate,
            played_samples: AtomicU64::new(0),
        })
    }

    #[must_use]
    pub fn played_samples(&self) -> u64 {
        self.played_samples.load(Ordering::Relaxed)
    }

    /// Advance the clock by `samples` played frames; returns the new
    /// total, saturating at `u64::MAX` instead of wrapping back to zero.
    pub fn advance(&self, samples: u64) -> u64 {
        match self
            .played_samples
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                Some(current.saturating_add(samples))
            }) {
            Ok(previous) => previous.saturating_add(samples),
            Err(current) => current,
        }
    }

    pub fn reset(&self) {
        self.played_samples.store(0, Ordering::Relaxed);
    }

    /// Current timeline position derived from the played sample count.
    #[must_use]
    pub fn position_ticks(&self) -> MediaTime {
        samples_to_ticks(self.played_samples(), self.sample_rate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vicut_engine_api::AudioBuffer;

    #[test]
    fn clock_position_is_derived_from_samples() {
        let clock = MasterClock::new(48_000).unwrap();
        assert_eq!(clock.position_ticks(), MediaTime::ZERO);
        assert_eq!(clock.advance(48_000), 48_000);
        assert_eq!(clock.position_ticks().as_ticks(), TICKS_PER_SECOND);
        assert_eq!(clock.advance(24_000), 72_000);
        assert_eq!(clock.position_ticks().as_ticks(), 180_000);
        clock.reset();
        assert_eq!(clock.played_samples(), 0);
        assert_eq!(clock.position_ticks(), MediaTime::ZERO);
    }

    #[test]
    fn clock_rejects_zero_sample_rate() {
        assert!(matches!(
            MasterClock::new(0),
            Err(EngineError::InvalidArgument(_))
        ));
        assert_eq!(samples_to_ticks(1_000, 0), MediaTime::ZERO);
    }

    #[test]
    fn clock_agrees_with_audio_buffer_durations() {
        // One second of 48 kHz mono audio must land on the same tick under
        // both the buffer math (engine-api) and the master clock.
        let buf = AudioBuffer::new(48_000, 1, MediaTime::ZERO, vec![0.0; 48_000]).unwrap();
        let clock = MasterClock::new(48_000).unwrap();
        clock.advance(buf.frame_count() as u64);
        assert_eq!(clock.position_ticks(), buf.end());
    }

    #[test]
    fn gain_ramp_hits_endpoints_midpoint_and_clamps() {
        assert_eq!(linear_gain(0.0, 1.0, 0, 100), 0.0);
        assert_eq!(linear_gain(0.0, 1.0, 50, 100), 0.5);
        assert_eq!(linear_gain(0.0, 1.0, 100, 100), 1.0);
        assert_eq!(linear_gain(0.0, 1.0, 10_000, 100), 1.0);
        assert_eq!(linear_gain(0.25, 0.75, 0, 0), 0.75);
        // Non-finite gains fail safe to silence, never NaN downstream.
        assert_eq!(linear_gain(f32::NAN, 1.0, 50, 100), 0.0);
        assert_eq!(linear_gain(0.0, f32::INFINITY, 50, 100), 0.0);
    }

    #[test]
    fn ticks_round_to_nearest_and_clock_saturates() {
        assert_eq!(samples_to_ticks(1, 48_000).as_ticks(), 3); // 2.5 -> 3
        assert_eq!(samples_to_ticks(1024, 44_100).as_ticks(), 2_786);
        let clock = MasterClock::new(48_000).unwrap();
        assert_eq!(clock.advance(u64::MAX), u64::MAX);
        assert_eq!(clock.advance(1), u64::MAX, "must saturate, not wrap");
    }
}
