//! Mission 25 — advanced clip kinds (Rust core parity).
//!
//! Mirrors `apps/web/src/lib/editor/{compound,adjustment,tracking,multicam}.ts`:
//! - [`CompoundContent`] — nested video-only container (single level).
//! - [`AdjustmentContent`] — downward grade stack with strength.
//! - [`MotionTrack`] — clip-relative point samples + detector-agnostic ops.
//! - [`MulticamContent`] — angle set with one active angle.
//!
//! The core owns shapes + validation + pure resolution helpers (angle
//! source, strength scaling, compound expansion); timeline ops live in TS.

use crate::effects::{Effect, validate_effect};
use crate::project::ValidationError;
use crate::time::MediaTime;

// ---------------------------------------------------------------------------
// Compound clips
// ---------------------------------------------------------------------------

/// One nested leaf. Times are relative to the compound start.
#[derive(Clone, Debug, PartialEq)]
pub struct CompoundChild {
    pub id: String,
    pub name: String,
    pub start: MediaTime,
    pub duration: MediaTime,
    pub source_in: MediaTime,
    pub speed: f32,
    pub volume: f32,
    pub asset_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CompoundContent {
    pub clips: Vec<CompoundChild>,
}

pub const MAX_COMPOUND_CHILDREN: usize = 256;

/// Absolute expansion of one child (render/packing helper).
#[derive(Clone, Debug, PartialEq)]
pub struct ExpandedChild {
    pub id: String,
    pub name: String,
    pub start: MediaTime,
    pub duration: MediaTime,
    pub source_in: MediaTime,
    pub speed: f32,
    pub volume: f32,
    pub asset_id: Option<String>,
}

/// Expand children to absolute timing, render-clipped to the parent window.
/// Children fully outside the window are dropped (post-trim state).
#[must_use]
pub fn expand_compound(
    parent_start: MediaTime,
    parent_duration: MediaTime,
    children: &[CompoundChild],
) -> Vec<ExpandedChild> {
    let parent_end = parent_start.as_ticks() + parent_duration.as_ticks();
    let mut out = Vec::new();
    for child in children {
        let abs_start = parent_start.as_ticks() + child.start.as_ticks();
        let child_end = abs_start + child.duration.as_ticks();
        let clipped_start = abs_start.max(parent_start.as_ticks());
        let clipped_end = child_end.min(parent_end);
        if clipped_end <= clipped_start {
            continue;
        }
        let cut_front = clipped_start - abs_start;
        out.push(ExpandedChild {
            id: child.id.clone(),
            name: child.name.clone(),
            start: MediaTime::from_ticks(clipped_start),
            duration: MediaTime::from_ticks(clipped_end - clipped_start),
            source_in: MediaTime::from_ticks(
                child.source_in.as_ticks() + (cut_front as f64 * child.speed as f64).round() as i64,
            ),
            speed: child.speed,
            volume: child.volume,
            asset_id: child.asset_id.clone(),
        });
    }
    out.sort_by(|a, b| {
        a.start
            .as_ticks()
            .cmp(&b.start.as_ticks())
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

fn err_compound(message: &str) -> ValidationError {
    ValidationError::InvalidCompound {
        reason: message.to_string(),
    }
}

/// Parent exclusivity + child bounds/overlap. `parent_duration` is the
/// container window children must start inside.
pub fn validate_compound(
    _clip_id: &str,
    parent_duration: MediaTime,
    content: &CompoundContent,
    has_render_fields: bool,
    has_other_advanced: bool,
    source_in_ticks: i64,
) -> Result<(), ValidationError> {
    if content.clips.is_empty() {
        return Err(err_compound("compound clips must not be empty"));
    }
    if content.clips.len() > MAX_COMPOUND_CHILDREN {
        return Err(err_compound("compound holds too many clips"));
    }
    if has_other_advanced {
        return Err(err_compound(
            "compound clips are exclusive with multicam/adjustment/tracking",
        ));
    }
    if has_render_fields {
        return Err(err_compound("compound parent must not carry render fields"));
    }
    if source_in_ticks != 0 {
        return Err(err_compound("compound parent source_in must be 0"));
    }
    let mut spans: Vec<(&str, i64, i64)> = Vec::with_capacity(content.clips.len());
    let mut seen: Vec<&str> = Vec::new();
    for child in &content.clips {
        if child.id.trim().is_empty() {
            return Err(err_compound("compound child id must be non-empty"));
        }
        if seen.contains(&child.id.as_str()) {
            return Err(ValidationError::InvalidCompound {
                reason: format!("duplicate compound child id: {}", child.id),
            });
        }
        seen.push(child.id.as_str());
        if child.name.trim().is_empty() {
            return Err(err_compound("compound child name must not be empty"));
        }
        if child.start.as_ticks() < 0 {
            return Err(err_compound("compound child start must be >= 0"));
        }
        if child.duration.as_ticks() <= 0 {
            return Err(err_compound("compound child duration must be > 0"));
        }
        if child.start.as_ticks() >= parent_duration.as_ticks() {
            return Err(err_compound("compound child starts past the parent end"));
        }
        if child.source_in.as_ticks() < 0 {
            return Err(err_compound("compound child source_in must be >= 0"));
        }
        if !child.speed.is_finite() || child.speed <= 0.0 || child.speed > 100.0 {
            return Err(err_compound("compound child speed must be > 0 and <= 100"));
        }
        if !child.volume.is_finite() || child.volume < 0.0 || child.volume > 2.0 {
            return Err(err_compound("compound child volume must be 0..=2"));
        }
        spans.push((
            child.id.as_str(),
            child.start.as_ticks(),
            child.start.as_ticks() + child.duration.as_ticks(),
        ));
    }
    spans.sort_by_key(|(_, s, _)| *s);
    for pair in spans.windows(2) {
        if pair[1].1 < pair[0].2 {
            return Err(ValidationError::InvalidCompound {
                reason: format!("compound children overlap: {} and {}", pair[0].0, pair[1].0),
            });
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Adjustment layers
// ---------------------------------------------------------------------------

/// Downward grade stack. `strength` 0..1 (`None` = 1).
#[derive(Clone, Debug, PartialEq)]
pub struct AdjustmentContent {
    pub effects: Vec<Effect>,
    pub strength: Option<f32>,
}

pub const MAX_ADJUSTMENT_EFFECTS: usize = 8;

fn err_adjustment(message: &str) -> ValidationError {
    ValidationError::InvalidAdjustment {
        reason: message.to_string(),
    }
}

/// Scale one effect amount toward its identity by strength (0 = bypass).
#[must_use]
pub fn scale_effect_by_strength(effect: &Effect, strength: f32) -> Effect {
    if !(strength < 1.0) {
        return effect.clone();
    }
    let clamped = strength.max(0.0).min(1.0);
    let identity = effect.effect_type.default_amount();
    let mut out = effect.clone();
    out.amount = identity + (effect.amount - identity) * clamped;
    out
}

/// Effective stack with strength applied (order preserved).
#[must_use]
pub fn adjustment_effective_effects(content: &AdjustmentContent) -> Vec<Effect> {
    let strength = content.strength.unwrap_or(1.0);
    content
        .effects
        .iter()
        .map(|e| scale_effect_by_strength(e, strength))
        .collect()
}

pub fn validate_adjustment(content: &AdjustmentContent) -> Result<(), ValidationError> {
    if content.effects.is_empty() {
        return Err(err_adjustment("adjustment needs at least one effect"));
    }
    if content.effects.len() > MAX_ADJUSTMENT_EFFECTS {
        return Err(err_adjustment("adjustment holds too many effects"));
    }
    if let Some(strength) = content.strength {
        if !strength.is_finite() || strength < 0.0 || strength > 1.0 {
            return Err(err_adjustment("adjustment strength must be 0..1"));
        }
    }
    let mut seen: Vec<&str> = Vec::new();
    for effect in &content.effects {
        if !validate_effect(effect) {
            return Err(err_adjustment("adjustment holds an invalid effect"));
        }
        if seen.contains(&effect.id.as_str()) {
            return Err(ValidationError::InvalidAdjustment {
                reason: format!("duplicate adjustment effect id: {}", effect.id),
            });
        }
        seen.push(effect.id.as_str());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Motion tracking v1
// ---------------------------------------------------------------------------

/// One tracked point: clip-relative time + canvas pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrackSample {
    pub time: MediaTime,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrackSource {
    #[default]
    Manual,
    Detector,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MotionTrack {
    pub id: String,
    pub name: String,
    pub samples: Vec<TrackSample>,
    pub source: TrackSource,
}

pub const MAX_TRACK_SAMPLES: usize = 1024;
const COORD_LIMIT: f32 = 32768.0;

fn err_tracking(message: &str) -> ValidationError {
    ValidationError::InvalidTracking {
        reason: message.to_string(),
    }
}

/// Full track validation in its clip context (duration bounds + ordering).
pub fn validate_tracking(
    track: &MotionTrack,
    clip_duration: MediaTime,
    has_other_advanced: bool,
) -> Result<(), ValidationError> {
    if track.id.trim().is_empty() {
        return Err(err_tracking("motion track id must be non-empty"));
    }
    if track.name.trim().is_empty() {
        return Err(err_tracking("motion track name must not be empty"));
    }
    if track.samples.len() > MAX_TRACK_SAMPLES {
        return Err(err_tracking("motion track holds too many samples"));
    }
    let mut prev = i64::MIN;
    for sample in &track.samples {
        if sample.time.as_ticks() < 0 {
            return Err(err_tracking("track sample time must be >= 0"));
        }
        if sample.time.as_ticks() > clip_duration.as_ticks() {
            return Err(err_tracking("track sample time exceeds the clip duration"));
        }
        for v in [sample.x, sample.y] {
            if !v.is_finite() || v.abs() > COORD_LIMIT {
                return Err(err_tracking("track sample coordinates must be finite"));
            }
        }
        if !(sample.time.as_ticks() > prev) {
            return Err(err_tracking("track sample times must strictly increase"));
        }
        prev = sample.time.as_ticks();
    }
    if has_other_advanced {
        return Err(err_tracking("motion tracks attach to leaf clips only"));
    }
    Ok(())
}

/// Evaluate the track at a clip-relative time (linear interp, ends hold).
#[must_use]
pub fn evaluate_track_at(track: &MotionTrack, time: MediaTime) -> (f32, f32) {
    let t = time.as_ticks();
    match track.samples.as_slice() {
        [] => (0.0, 0.0),
        [first, ..] if t <= first.time.as_ticks() => (first.x, first.y),
        _ => {
            let last = track.samples[track.samples.len() - 1];
            if t >= last.time.as_ticks() {
                return (last.x, last.y);
            }
            for pair in track.samples.windows(2) {
                let (prev, cur) = (pair[0], pair[1]);
                if t <= cur.time.as_ticks() {
                    let span = cur.time.as_ticks() - prev.time.as_ticks();
                    let f = if span > 0 {
                        (t - prev.time.as_ticks()) as f64 / span as f64
                    } else {
                        0.0
                    };
                    return (
                        (prev.x as f64 + (cur.x as f64 - prev.x as f64) * f) as f32,
                        (prev.y as f64 + (cur.y as f64 - prev.y as f64) * f) as f32,
                    );
                }
            }
            (last.x, last.y)
        }
    }
}

// ---------------------------------------------------------------------------
// Multicam-lite
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct MulticamAngle {
    pub id: String,
    pub name: String,
    pub asset_id: Option<String>,
    pub source_in: MediaTime,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MulticamContent {
    pub angles: Vec<MulticamAngle>,
    pub active_angle_id: String,
}

pub const MIN_MULTICAM_ANGLES: usize = 2;
pub const MAX_MULTICAM_ANGLES: usize = 16;

fn err_multicam(message: &str) -> ValidationError {
    ValidationError::InvalidMulticam {
        reason: message.to_string(),
    }
}

pub fn validate_multicam(content: &MulticamContent) -> Result<(), ValidationError> {
    if content.angles.len() < MIN_MULTICAM_ANGLES {
        return Err(err_multicam("multicam needs at least 2 angles"));
    }
    if content.angles.len() > MAX_MULTICAM_ANGLES {
        return Err(err_multicam("multicam holds too many angles"));
    }
    let mut seen: Vec<&str> = Vec::new();
    for angle in &content.angles {
        if angle.id.trim().is_empty() {
            return Err(err_multicam("multicam angle id must be non-empty"));
        }
        if seen.contains(&angle.id.as_str()) {
            return Err(ValidationError::InvalidMulticam {
                reason: format!("duplicate multicam angle id: {}", angle.id),
            });
        }
        seen.push(angle.id.as_str());
        if angle.name.trim().is_empty() {
            return Err(err_multicam("multicam angle name must not be empty"));
        }
        if let Some(asset) = &angle.asset_id {
            if asset.trim().is_empty() {
                return Err(err_multicam("multicam angle asset id must be non-empty"));
            }
        }
        if angle.source_in.as_ticks() < 0 {
            return Err(err_multicam("multicam angle source_in must be >= 0"));
        }
    }
    if !content
        .angles
        .iter()
        .any(|a| a.id == content.active_angle_id)
    {
        return Err(err_multicam(
            "multicam active angle must reference an existing angle",
        ));
    }
    Ok(())
}

/// Active angle's media (single resolution point for picture + audio).
#[must_use]
pub fn resolve_multicam_source(content: &MulticamContent) -> Option<&MulticamAngle> {
    content
        .angles
        .iter()
        .find(|a| a.id == content.active_angle_id)
        .or_else(|| content.angles.first())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::EffectType;

    fn child(id: &str, start: i64, duration: i64) -> CompoundChild {
        CompoundChild {
            id: id.to_string(),
            name: id.to_string(),
            start: MediaTime::from_ticks(start),
            duration: MediaTime::from_ticks(duration),
            source_in: MediaTime::ZERO,
            speed: 1.0,
            volume: 1.0,
            asset_id: None,
        }
    }

    fn effect(id: &str, amount: f32) -> Effect {
        Effect {
            id: id.to_string(),
            effect_type: EffectType::Blur,
            amount,
            opacity: None,
            mask: None,
            params: None,
        }
    }

    #[test]
    fn compound_validates_bounds_overlap_and_exclusivity() {
        let dur = MediaTime::from_ticks(8000);
        let ok = CompoundContent {
            clips: vec![child("a", 0, 4000), child("b", 4000, 4000)],
        };
        assert!(validate_compound("p", dur, &ok, false, false, 0).is_ok());
        // Overlap.
        let overlapping = CompoundContent {
            clips: vec![child("a", 0, 5000), child("b", 4000, 4000)],
        };
        assert!(validate_compound("p", dur, &overlapping, false, false, 0).is_err());
        // Empty / render fields / other advanced / source_in.
        let empty = CompoundContent { clips: vec![] };
        assert!(validate_compound("p", dur, &empty, false, false, 0).is_err());
        assert!(validate_compound("p", dur, &ok, true, false, 0).is_err());
        assert!(validate_compound("p", dur, &ok, false, true, 0).is_err());
        assert!(validate_compound("p", dur, &ok, false, false, 10).is_err());
        // Past-the-end child.
        let past_end = CompoundContent {
            clips: vec![child("a", 9000, 1000)],
        };
        assert!(validate_compound("p", dur, &past_end, false, false, 0).is_err());
    }

    #[test]
    fn compound_expands_absolute_and_clips_to_window() {
        let children = vec![child("a", 0, 4000), child("b", 4000, 4000)];
        let expanded = expand_compound(
            MediaTime::from_ticks(1000),
            MediaTime::from_ticks(8000),
            &children,
        );
        assert_eq!(expanded.len(), 2);
        assert_eq!(expanded[0].start.as_ticks(), 1000);
        assert_eq!(expanded[1].start.as_ticks(), 5000);
        // Trimmed window drops the leading child and clamps nothing else.
        let trimmed = expand_compound(
            MediaTime::from_ticks(1000),
            MediaTime::from_ticks(3000),
            &children,
        );
        assert_eq!(trimmed.len(), 1);
        assert_eq!(trimmed[0].id, "a");
        assert_eq!(trimmed[0].duration.as_ticks(), 3000);
    }

    #[test]
    fn adjustment_scales_toward_identity() {
        let content = AdjustmentContent {
            effects: vec![effect("e1", 8.0)],
            strength: Some(0.5),
        };
        assert!(validate_adjustment(&content).is_ok());
        let effective = adjustment_effective_effects(&content);
        assert!((effective[0].amount - 4.0).abs() < 1e-6);
        // Empty stack / bad strength fail.
        assert!(
            validate_adjustment(&AdjustmentContent {
                effects: vec![],
                strength: None
            })
            .is_err()
        );
        assert!(
            validate_adjustment(&AdjustmentContent {
                effects: vec![effect("e1", 8.0)],
                strength: Some(2.0)
            })
            .is_err()
        );
        // Full strength returns the entry unchanged.
        let full = adjustment_effective_effects(&AdjustmentContent {
            effects: vec![effect("e1", 8.0)],
            strength: None,
        });
        assert!((full[0].amount - 8.0).abs() < 1e-6);
    }

    #[test]
    fn tracking_validates_and_interpolates() {
        let track = MotionTrack {
            id: "t".to_string(),
            name: "Face".to_string(),
            samples: vec![
                TrackSample {
                    time: MediaTime::from_ticks(0),
                    x: 0.0,
                    y: 0.0,
                },
                TrackSample {
                    time: MediaTime::from_ticks(4000),
                    x: 8.0,
                    y: 4.0,
                },
            ],
            source: TrackSource::Manual,
        };
        assert!(validate_tracking(&track, MediaTime::from_ticks(8000), false).is_ok());
        let (x, y) = evaluate_track_at(&track, MediaTime::from_ticks(2000));
        assert!((x - 4.0).abs() < 1e-6 && (y - 2.0).abs() < 1e-6);
        // Ends hold.
        assert_eq!(
            evaluate_track_at(&track, MediaTime::from_ticks(9000)),
            (8.0, 4.0)
        );
        // Out-of-bounds sample / unordered / exclusivity fail.
        let mut oob = track.clone();
        oob.samples.push(TrackSample {
            time: MediaTime::from_ticks(9000),
            x: 0.0,
            y: 0.0,
        });
        assert!(validate_tracking(&oob, MediaTime::from_ticks(8000), false).is_err());
        assert!(validate_tracking(&track, MediaTime::from_ticks(8000), true).is_err());
    }

    #[test]
    fn multicam_validates_and_resolves() {
        let content = MulticamContent {
            angles: vec![
                MulticamAngle {
                    id: "a".to_string(),
                    name: "Cam A".to_string(),
                    asset_id: Some("asset-a".to_string()),
                    source_in: MediaTime::ZERO,
                },
                MulticamAngle {
                    id: "b".to_string(),
                    name: "Cam B".to_string(),
                    asset_id: Some("asset-b".to_string()),
                    source_in: MediaTime::from_ticks(5000),
                },
            ],
            active_angle_id: "b".to_string(),
        };
        assert!(validate_multicam(&content).is_ok());
        let resolved = resolve_multicam_source(&content).unwrap();
        assert_eq!(resolved.id, "b");
        assert_eq!(resolved.source_in.as_ticks(), 5000);
        // Single angle / dangling active fail.
        let single = MulticamContent {
            angles: vec![content.angles[0].clone()],
            active_angle_id: "a".to_string(),
        };
        assert!(validate_multicam(&single).is_err());
        let dangling = MulticamContent {
            active_angle_id: "ghost".to_string(),
            ..content.clone()
        };
        assert!(validate_multicam(&dangling).is_err());
    }
}
