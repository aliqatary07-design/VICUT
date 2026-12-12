//! Frame-accurate PTS seek index (A02, Phase 1).
//!
//! A demux-only packet scan (symphonia, no decode) records every video
//! frame's presentation timestamp in timeline ticks. The index answers
//! "which frame is shown at tick T" for both CFR and VFR sources and
//! snaps arbitrary seek targets to frame boundaries, so Media Foundation
//! seeks land on the exact frame instead of the nearest keyframe.
//!
//! Timestamps must be **strictly increasing** — [`SeekIndex::build`]
//! rejects duplicates/out-of-order entries with a typed error rather
//! than silently keeping a corrupt index.
//!
//! Keyframe flags: symphonia 0.5.5 `Packet` exposes no keyframe flag, so
//! indexes built from packet scans mark only entry 0 as keyframe (the
//! stream start). The flag is carried for forward compatibility; MF
//! timestamp seeking does not need it.

use vicut_core::MediaTime;
use vicut_engine_api::{EngineError, EngineResult};

/// Maximum entries accepted from a demux packet scan. A
/// 2-hour 120 fps clip is 864k frames; 4M entries (~9.3 h at 120 fps)
/// is a generous forensic bound that still caps corrupt-file abuse.
pub const MAX_SEEK_INDEX_ENTRIES: u32 = 4_000_000;

/// One indexed video frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeekEntry {
    pub pts: MediaTime,
    pub frame_number: u64,
    pub keyframe: bool,
}

/// Strictly-increasing PTS table for one asset's video stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeekIndex {
    entries: Vec<SeekEntry>,
}

impl SeekIndex {
    /// Build from `(pts, keyframe)` pairs in stream order. Frame numbers
    /// are assigned sequentially. Errors when any timestamp is not
    /// strictly greater than its predecessor.
    pub fn build(frames: Vec<(MediaTime, bool)>) -> EngineResult<Self> {
        let mut entries = Vec::with_capacity(frames.len());
        let mut previous: Option<MediaTime> = None;
        for (index, (pts, keyframe)) in frames.into_iter().enumerate() {
            if let Some(prev) = previous {
                if pts.as_ticks() <= prev.as_ticks() {
                    return Err(EngineError::BackendFailure(format!(
                        "seek index timestamps must strictly increase (frame {index}: {} after {})",
                        pts.as_ticks(),
                        prev.as_ticks()
                    )));
                }
            }
            previous = Some(pts);
            entries.push(SeekEntry {
                pts,
                frame_number: index as u64,
                keyframe,
            });
        }
        Ok(Self { entries })
    }

    /// Last frame shown at or before `tick`; `None` before the first frame.
    pub fn frame_at_or_before(&self, tick: MediaTime) -> Option<&SeekEntry> {
        let idx = self.frame_index_at(tick)?;
        self.entries.get(idx)
    }

    /// Position of the frame shown at `tick`; `None` before the
    /// first frame.
    pub fn frame_index_at(&self, tick: MediaTime) -> Option<usize> {
        // Binary search for the last entry with pts <= tick.
        let ticks = tick.as_ticks();
        let mut lo = 0usize;
        let mut hi = self.entries.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.entries[mid].pts.as_ticks() <= ticks {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo == 0 { None } else { Some(lo - 1) }
    }

    /// Stream end estimate: last frame's PTS plus the final inter-frame
    /// step (a single-frame index ends at its only PTS). This is the
    /// duration authority for the MF decoder (see `mf_video` module
    /// doc on why `MF_PD_DURATION` is unreachable there).
    #[must_use]
    pub fn duration(&self) -> MediaTime {
        match self.entries.len() {
            0 => MediaTime::ZERO,
            1 => self.entries[0].pts,
            n => {
                let last = self.entries[n - 1].pts.as_ticks();
                let prev = self.entries[n - 2].pts.as_ticks();
                MediaTime(last.saturating_add(last.saturating_sub(prev)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(ticks: i64) -> MediaTime {
        MediaTime(ticks)
    }

    #[test]
    fn cfr_index_answers_frame_at_tick() {
        // 30 fps at 120_000 ticks/s = one frame every 4000 ticks.
        let frames: Vec<(MediaTime, bool)> = (0..5).map(|i| (t(i * 4_000), i == 0)).collect();
        let index = SeekIndex::build(frames).unwrap();
        assert_eq!(index.frame_at_or_before(t(0)).unwrap().frame_number, 0);
        assert_eq!(index.frame_at_or_before(t(3_999)).unwrap().frame_number, 0);
        assert_eq!(index.frame_at_or_before(t(4_000)).unwrap().frame_number, 1);
        assert_eq!(index.frame_at_or_before(t(15_999)).unwrap().frame_number, 3);
        assert_eq!(index.frame_at_or_before(t(16_000)).unwrap().frame_number, 4);
        assert_eq!(
            index.frame_at_or_before(t(999_999)).unwrap().frame_number,
            4
        );
        assert!(index.frame_at_or_before(t(-1)).is_none());
        assert_eq!(index.frame_index_at(t(8_500)), Some(2));
        assert_eq!(index.duration(), t(20_000));
    }

    #[test]
    fn vfr_index_handles_irregular_steps() {
        let frames = vec![
            (t(0), true),
            (t(1_000), false),
            (t(50_000), false),
            (t(51_000), false),
        ];
        let index = SeekIndex::build(frames).unwrap();
        assert_eq!(index.frame_at_or_before(t(999)).unwrap().frame_number, 0);
        assert_eq!(index.frame_at_or_before(t(49_999)).unwrap().frame_number, 1);
        assert_eq!(index.frame_at_or_before(t(50_500)).unwrap().frame_number, 2);
        assert_eq!(index.frame_at_or_before(t(51_000)).unwrap().frame_number, 3);
    }

    #[test]
    fn build_rejects_non_increasing_timestamps() {
        let equal = vec![(t(0), true), (t(0), false)];
        assert!(matches!(
            SeekIndex::build(equal),
            Err(EngineError::BackendFailure(_))
        ));
        let decreasing = vec![(t(10), true), (t(5), false)];
        assert!(matches!(
            SeekIndex::build(decreasing),
            Err(EngineError::BackendFailure(_))
        ));
        let empty = SeekIndex::build(Vec::new()).unwrap();
        assert_eq!(empty.duration(), MediaTime::ZERO);
        assert!(empty.frame_at_or_before(t(0)).is_none());
        // Extreme timestamps saturate instead of overflowing duration().
        let extreme = SeekIndex::build(vec![(t(0), true), (t(i64::MAX), false)]).unwrap();
        assert_eq!(extreme.duration(), MediaTime(i64::MAX));
    }
}
