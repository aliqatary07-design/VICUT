//! Project model: `Project` -> `SceneTracks` -> `Track` -> `Clip`.
//!
//! Design notes (Phase 0):
//! - Track kinds are enforced at the type level via [`SceneTracks`]:
//!   `overlay: Vec<Track>`, `main: Track` (singleton), `audio: Vec<Track>`.
//!   It is structurally impossible to mix them up or lose the main track.
//! - All timing uses [`crate::time::MediaTime`] (integer ticks).
//! - IDs are plain strings supplied by the caller (UUID in TS, any unique
//!   string in tests). No uuid dependency keeps the core wasm-friendly.
//! - Validation is explicit and returns [`ValidationError`] — no panics on
//!   bad user input.

use crate::advanced::{
    AdjustmentContent, CompoundContent, MotionTrack, MulticamContent, validate_adjustment,
    validate_compound, validate_multicam, validate_tracking,
};
use crate::captions::CaptionCue;
use crate::effects::Effect;
use crate::motion::{AnimProp, ClipTimeMap, ClipTransform, Easing, Keyframe};
use crate::text::{CaptionStyle, TextStyle, validate_caption_style, validate_text_style};
use crate::time::{FrameRate, MediaTime};
use crate::transitions::{
    ClipTransition, TransitionDirection, TransitionPlacementKind, TransitionType,
    move_transition_at, place_transition, shift_transitions_after, validate_transition_fields,
};

/// Why a mutation was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValidationError {
    EmptyName,
    InvalidCanvasSize,
    EmptyTrackName,
    ClipNotFound { clip_id: String },
    TrackNotFound { track_id: String },
    NonPositiveDuration,
    NegativeStart,
    OverlapsExistingClip { existing_id: String },
    InvalidSpeed,
    InvalidVolume,
    IncompatibleTrack { from: TrackKind, to: TrackKind },
    InvalidProjectId,
    InvalidFps,
    InvalidTrack,
    DuplicateId { id: String },
    InvalidSourceIn,
    InvalidClipName,
    InvalidAssetRef { id: String },
    InvalidKeyframe,
    InvalidEffect,
    InvalidText,
    InvalidCaption,
    InvalidBackground,
    TrackLocked { track_id: String },
    InvalidMarker,
    InvalidFade,
    InvalidTransform,
    InvalidTimeMap,
    InvalidTransition,
    InvalidCompound { reason: String },
    InvalidAdjustment { reason: String },
    InvalidTracking { reason: String },
    InvalidMulticam { reason: String },
    InvalidLinkGroup,
    InvalidColorLabel,
}

impl core::fmt::Display for ValidationError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::EmptyName => write!(f, "project name must not be empty"),
            Self::InvalidCanvasSize => write!(f, "canvas width/height must be > 0"),
            Self::EmptyTrackName => write!(f, "track name must not be empty"),
            Self::ClipNotFound { clip_id } => write!(f, "clip not found: {clip_id}"),
            Self::TrackNotFound { track_id } => write!(f, "track not found: {track_id}"),
            Self::NonPositiveDuration => write!(f, "clip duration must be > 0"),
            Self::NegativeStart => write!(f, "clip start must be >= 0"),
            Self::OverlapsExistingClip { existing_id } => {
                write!(f, "clip overlaps existing clip: {existing_id}")
            }
            Self::InvalidSpeed => write!(f, "speed must be > 0 and finite"),
            Self::InvalidVolume => write!(f, "volume must be 0..=2 and finite"),
            Self::IncompatibleTrack { from, to } => {
                write!(f, "cannot move {from:?} clip to {to:?} track")
            }
            Self::InvalidProjectId => write!(f, "project id must be a non-empty string"),
            Self::InvalidFps => write!(f, "fps must have positive numerator/denominator"),
            Self::InvalidTrack => write!(f, "invalid track (bad kind, flags, or container)"),
            Self::DuplicateId { id } => write!(f, "duplicate id: {id}"),
            Self::InvalidSourceIn => write!(f, "clip sourceIn must be >= 0"),
            Self::InvalidClipName => write!(f, "clip name must not be empty"),
            Self::InvalidAssetRef { id } => write!(f, "clip references unknown asset: {id}"),
            Self::InvalidKeyframe => write!(f, "invalid keyframe (id, time, value, or easing)"),
            Self::InvalidEffect => write!(f, "invalid effect (id, type, or amount)"),
            Self::InvalidText => write!(f, "invalid text style"),
            Self::InvalidCaption => write!(f, "invalid caption cue"),
            Self::InvalidMarker => write!(f, "invalid timeline marker"),
            Self::InvalidFade => write!(f, "clip fade must be >= 0"),
            Self::InvalidTransform => write!(f, "invalid clip transform"),
            Self::InvalidTimeMap => write!(f, "invalid clip time map"),
            Self::InvalidTransition => write!(f, "invalid transition"),
            Self::InvalidCompound { reason } => write!(f, "invalid compound clip: {reason}"),
            Self::InvalidAdjustment { reason } => write!(f, "invalid adjustment layer: {reason}"),
            Self::InvalidTracking { reason } => write!(f, "invalid motion track: {reason}"),
            Self::InvalidMulticam { reason } => write!(f, "invalid multicam clip: {reason}"),
            Self::InvalidLinkGroup => write!(f, "link group id must not be empty"),
            Self::InvalidColorLabel => write!(f, "unknown clip color label"),
            Self::InvalidBackground => write!(f, "invalid canvas background"),
            Self::TrackLocked { track_id } => write!(f, "track is locked: {track_id}"),
        }
    }
}

impl core::error::Error for ValidationError {}

/// Which lane a track belongs to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TrackKind {
    Overlay,
    #[default]
    Main,
    Audio,
}

/// Video lanes (main/overlay) accept each other's clips; audio is isolated.
#[must_use]
pub fn are_kinds_compatible(a: TrackKind, b: TrackKind) -> bool {
    if a == b {
        return true;
    }
    matches!(
        (a, b),
        (TrackKind::Main, TrackKind::Overlay) | (TrackKind::Overlay, TrackKind::Main)
    )
}

/// Shift a source offset by a timeline delta at the clip's speed.
/// Computed in `f64` tick space: `f32` loses integer precision above
/// ~16.7M ticks (~140s at 120kHz), which drifts frames on long clips.
fn shifted_source_in(source_in: MediaTime, delta_ticks: i64, speed: f32) -> i64 {
    (source_in.as_ticks() as f64 + delta_ticks as f64 * speed as f64).round() as i64
}

fn check_unlocked(track: &Track) -> Result<(), ValidationError> {
    if track.locked {
        return Err(ValidationError::TrackLocked {
            track_id: track.id.clone(),
        });
    }
    Ok(())
}

/// Known editor color-label tags for clips (Phase 3 V2). `None` on a
/// clip means untagged; the desktop maps these names to theme colors.
pub const COLOR_LABELS: &[&str] = &[
    "red", "orange", "yellow", "green", "blue", "purple", "pink", "gray",
];

/// A single clip on a track.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub id: String,
    pub track_id: String,
    pub name: String,
    pub start: MediaTime,
    pub duration: MediaTime,
    /// Offset into the source media.
    pub source_in: MediaTime,
    /// Playback speed multiplier (1.0 = normal).
    pub speed: f32,
    /// 0.0 = muted, 1.0 = normal. Allowed up to 2.0 for boost.
    pub volume: f32,
    /// Mission 12 — fade in length in ticks (ZERO = no fade).
    pub fade_in: MediaTime,
    /// Mission 12 — fade out length in ticks (ZERO = no fade).
    pub fade_out: MediaTime,
    /// Source asset in the media bin, if placed from one (TS `assetId`).
    /// `None` = hand-made clip. Registry checks are TS-only; the core only
    /// enforces non-empty shape when present.
    pub asset_id: Option<String>,
    /// Phase 3 — per-property animation (times relative to clip start).
    pub keyframes: Vec<Keyframe>,
    /// Phase 3 — filter stack applied in order.
    pub effects: Vec<Effect>,
    /// Mission 16 — static transform base (all-`None` = identity).
    pub transform: ClipTransform,
    /// Mission 16 — time mapping (all-empty = linear playback at `speed`).
    pub time_map: ClipTimeMap,
    /// Mission 21 — text layer payload (`None` = non-text clip).
    pub text: Option<TextStyle>,
    /// Mission 25 — compound container (`None` = leaf clip).
    pub compound: Option<CompoundContent>,
    /// Mission 25 — adjustment grade stack (`None` = normal clip).
    pub adjustment: Option<AdjustmentContent>,
    /// Mission 25 — motion track (`None` = untracked).
    pub tracking: Option<MotionTrack>,
    /// Mission 25 — multicam angle set (`None` = single source).
    pub multicam: Option<MulticamContent>,
    /// Phase 3 (V2) — J/L link group id: clips sharing a group trim/move
    /// together. `None` = unlinked (independent trim, incl. Alt-drag).
    pub link_group_id: Option<String>,
    /// Phase 3 (V2) — editor color label tag (one of [`COLOR_LABELS`]).
    pub color_label: Option<String>,
}

impl Clip {
    #[must_use]
    pub fn end(&self) -> MediaTime {
        self.start.end(self.duration)
    }

    /// Validate one candidate keyframe against this clip (unique id,
    /// time inside the clip, value inside the prop range, easing sane).
    fn validate_keyframe(&self, key: &Keyframe) -> Result<(), ValidationError> {
        if key.id.trim().is_empty() || self.keyframes.iter().any(|k| k.id == key.id) {
            return Err(ValidationError::DuplicateId { id: key.id.clone() });
        }
        if key.time.as_ticks() < 0 || key.time.as_ticks() > self.duration.as_ticks() {
            return Err(ValidationError::InvalidKeyframe);
        }
        let (min, max) = key.prop.range();
        if !key.value.is_finite() || key.value < min || key.value > max {
            return Err(ValidationError::InvalidKeyframe);
        }
        validate_easing(&key.easing)
    }

    /// Insert a keyframe, keeping the lane sorted by time (stable for
    /// equal times). One call = one undo step at the editor layer.
    pub fn add_keyframe(&mut self, key: Keyframe) -> Result<(), ValidationError> {
        self.validate_keyframe(&key)?;
        let pos = self
            .keyframes
            .partition_point(|k| k.time.as_ticks() <= key.time.as_ticks());
        self.keyframes.insert(pos, key);
        Ok(())
    }

    /// Move/resize one keyframe (drag in the lane). Re-sorts by time.
    pub fn move_keyframe(
        &mut self,
        keyframe_id: &str,
        new_time: MediaTime,
        new_value: f32,
    ) -> Result<(), ValidationError> {
        let idx = self
            .keyframes
            .iter()
            .position(|k| k.id == keyframe_id)
            .ok_or(ValidationError::InvalidKeyframe)?;
        let mut candidate = self.keyframes[idx].clone();
        candidate.time = new_time;
        candidate.value = new_value;
        let (min, max) = candidate.prop.range();
        if new_time.as_ticks() < 0
            || new_time.as_ticks() > self.duration.as_ticks()
            || !new_value.is_finite()
            || new_value < min
            || new_value > max
        {
            return Err(ValidationError::InvalidKeyframe);
        }
        self.keyframes[idx] = candidate;
        self.keyframes.sort_by_key(|k| k.time.as_ticks());
        Ok(())
    }

    /// Delete one keyframe by id.
    pub fn delete_keyframe(&mut self, keyframe_id: &str) -> Result<(), ValidationError> {
        let idx = self
            .keyframes
            .iter()
            .position(|k| k.id == keyframe_id)
            .ok_or(ValidationError::InvalidKeyframe)?;
        self.keyframes.remove(idx);
        Ok(())
    }

    /// Change one keyframe's easing (Linear/EaseIn/EaseOut/EaseInOut or
    /// a cubic Bezier with x control points in `0..=1`).
    pub fn set_keyframe_easing(
        &mut self,
        keyframe_id: &str,
        easing: Easing,
    ) -> Result<(), ValidationError> {
        validate_easing(&easing)?;
        let key = self
            .keyframes
            .iter_mut()
            .find(|k| k.id == keyframe_id)
            .ok_or(ValidationError::InvalidKeyframe)?;
        key.easing = easing;
        Ok(())
    }

    /// Index of the keyframe for `prop` at exactly `time` (diamond
    /// toggle hit-test), if any.
    #[must_use]
    pub fn keyframe_index_at(&self, prop: AnimProp, time: MediaTime) -> Option<usize> {
        self.keyframes
            .iter()
            .position(|k| k.prop == prop && k.time == time)
    }

    /// Field checks without overlap (shared by mutations + full validation).
    fn validate_fields(&self) -> Result<(), ValidationError> {
        if self.id.trim().is_empty() {
            return Err(ValidationError::InvalidClipName);
        }
        if self.name.trim().is_empty() {
            return Err(ValidationError::InvalidClipName);
        }
        if self.duration.as_ticks() <= 0 {
            return Err(ValidationError::NonPositiveDuration);
        }
        if self.start.as_ticks() < 0 {
            return Err(ValidationError::NegativeStart);
        }
        if self.source_in.as_ticks() < 0 {
            return Err(ValidationError::InvalidSourceIn);
        }
        if !self.speed.is_finite() || self.speed <= 0.0 || self.speed > 100.0 {
            return Err(ValidationError::InvalidSpeed);
        }
        if !self.volume.is_finite() || self.volume < 0.0 || self.volume > 2.0 {
            return Err(ValidationError::InvalidVolume);
        }
        if self.fade_in.as_ticks() < 0 || self.fade_out.as_ticks() < 0 {
            return Err(ValidationError::InvalidFade);
        }
        if let Some(asset) = &self.asset_id {
            if asset.trim().is_empty() {
                return Err(ValidationError::InvalidAssetRef { id: asset.clone() });
            }
        }
        if let Some(group) = &self.link_group_id {
            if group.trim().is_empty() {
                return Err(ValidationError::InvalidLinkGroup);
            }
        }
        if let Some(label) = &self.color_label {
            if !COLOR_LABELS.contains(&label.as_str()) {
                return Err(ValidationError::InvalidColorLabel);
            }
        }
        validate_clip_motion(self)?;
        validate_clip_effects(self)?;
        validate_clip_transform(self)?;
        validate_clip_timemap(self)?;
        if let Some(text) = &self.text {
            if !validate_text_style(text) {
                return Err(ValidationError::InvalidText);
            }
        }
        // Mission 25 — advanced clip kinds (each exclusive; see `advanced`).
        let advanced_count = [
            self.compound.is_some(),
            self.adjustment.is_some(),
            self.tracking.is_some(),
            self.multicam.is_some(),
        ]
        .iter()
        .filter(|present| **present)
        .count();
        if advanced_count > 1 {
            return Err(ValidationError::InvalidCompound {
                reason: "advanced clip kinds are exclusive".to_string(),
            });
        }
        if let Some(compound) = &self.compound {
            let has_render_fields = self.asset_id.is_some()
                || !self.effects.is_empty()
                || !self.keyframes.is_empty()
                || self.text.is_some()
                || self.fade_in.as_ticks() != 0
                || self.fade_out.as_ticks() != 0
                || self.transform != ClipTransform::default()
                || self.time_map != ClipTimeMap::default();
            validate_compound(
                &self.id,
                self.duration,
                compound,
                has_render_fields,
                false,
                self.source_in.as_ticks(),
            )?;
        }
        if let Some(adjustment) = &self.adjustment {
            validate_adjustment(adjustment)?;
            if self.asset_id.is_some() || !self.effects.is_empty() || self.text.is_some() {
                return Err(ValidationError::InvalidAdjustment {
                    reason: "adjustment layers carry only an effect stack".to_string(),
                });
            }
        }
        if let Some(tracking) = &self.tracking {
            validate_tracking(tracking, self.duration, false)?;
        }
        if let Some(multicam) = &self.multicam {
            validate_multicam(multicam)?;
            if self.asset_id.is_some() {
                return Err(ValidationError::InvalidMulticam {
                    reason: "multicam clips carry media on their angles".to_string(),
                });
            }
        }
        Ok(())
    }

    fn validate_new(
        &self,
        siblings: &[Clip],
        ignore_id: Option<&str>,
    ) -> Result<(), ValidationError> {
        self.validate_fields()?;
        let (s, e) = (self.start.as_ticks(), self.end().as_ticks());
        for other in siblings {
            if Some(other.id.as_str()) == ignore_id {
                continue;
            }
            let (os, oe) = (other.start.as_ticks(), other.end().as_ticks());
            if s < oe && os < e {
                return Err(ValidationError::OverlapsExistingClip {
                    existing_id: other.id.clone(),
                });
            }
        }
        Ok(())
    }
}

/// A lane holding clips.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub id: String,
    pub kind: TrackKind,
    pub name: String,
    pub clips: Vec<Clip>,
    pub muted: bool,
    pub locked: bool,
    /// Hidden video lanes are skipped by timeline evaluation (default true).
    pub visible: bool,
    /// Solo is per kind-group (default false; see timeline evaluation).
    pub solo: bool,
}

impl Track {
    #[must_use]
    pub fn new(id: impl Into<String>, kind: TrackKind, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            kind,
            name: name.into(),
            clips: Vec::new(),
            muted: false,
            locked: false,
            visible: true,
            solo: false,
        }
    }

    /// Insert a clip after overlap validation. Keeps clips sorted by start.
    pub fn add_clip(&mut self, clip: Clip) -> Result<(), ValidationError> {
        if clip.track_id != self.id {
            // Re-point instead of failing: caller convenience for Phase 0.
            let mut clip = clip;
            clip.track_id = self.id.clone();
            return self.add_clip(clip);
        }
        clip.validate_new(&self.clips, None)?;
        self.clips.push(clip);
        self.clips.sort_by_key(|c| c.start.as_ticks());
        Ok(())
    }

    pub fn remove_clip(&mut self, clip_id: &str) -> Result<Clip, ValidationError> {
        let idx = self
            .clips
            .iter()
            .position(|c| c.id == clip_id)
            .ok_or_else(|| ValidationError::ClipNotFound {
                clip_id: clip_id.to_string(),
            })?;
        Ok(self.clips.remove(idx))
    }

    /// Replace a clip by id, re-validating against its siblings.
    /// Used by move/trim/inspector edits. Keeps clips sorted by start.
    pub fn update_clip(&mut self, updated: Clip) -> Result<(), ValidationError> {
        let idx = self
            .clips
            .iter()
            .position(|c| c.id == updated.id)
            .ok_or_else(|| ValidationError::ClipNotFound {
                clip_id: updated.id.clone(),
            })?;
        if updated.track_id != self.id {
            return Err(ValidationError::TrackNotFound {
                track_id: updated.track_id.clone(),
            });
        }
        updated.validate_new(&self.clips, Some(&updated.id))?;
        self.clips[idx] = updated;
        self.clips.sort_by_key(|c| c.start.as_ticks());
        Ok(())
    }

    #[must_use]
    pub fn duration(&self) -> MediaTime {
        self.clips
            .iter()
            .map(|c| c.end().as_ticks())
            .max()
            .map(MediaTime::from_ticks)
            .unwrap_or(MediaTime::ZERO)
    }
}

/// The three lanes of a scene. `main` always exists.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneTracks {
    pub overlay: Vec<Track>,
    pub main: Track,
    pub audio: Vec<Track>,
}

impl SceneTracks {
    #[must_use]
    pub fn with_main(main: Track) -> Self {
        Self {
            overlay: Vec::new(),
            main,
            audio: Vec::new(),
        }
    }

    #[must_use]
    pub fn duration(&self) -> MediaTime {
        let mut max = self.main.duration().as_ticks();
        for t in self.overlay.iter().chain(self.audio.iter()) {
            max = max.max(t.duration().as_ticks());
        }
        MediaTime::from_ticks(max)
    }

    #[must_use]
    pub fn find_track(&self, track_id: &str) -> Option<&Track> {
        if self.main.id == track_id {
            return Some(&self.main);
        }
        self.overlay
            .iter()
            .chain(self.audio.iter())
            .find(|t| t.id == track_id)
    }

    pub fn find_track_mut(&mut self, track_id: &str) -> Option<&mut Track> {
        if self.main.id == track_id {
            return Some(&mut self.main);
        }
        self.overlay
            .iter_mut()
            .chain(self.audio.iter_mut())
            .find(|t| t.id == track_id)
    }
}

/// Phase 3 — canvas backdrop. Colors are `#rrggbb`.
#[derive(Clone, Debug, PartialEq)]
pub enum Background {
    Color(String),
    Gradient {
        from: String,
        to: String,
        angle: f32,
    },
}

fn is_hex_color(s: &str) -> bool {
    if s.len() != 7 || !s.starts_with('#') {
        return false;
    }
    s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

fn validate_background(bg: &Background) -> Result<(), ValidationError> {
    match bg {
        Background::Color(c) => {
            if !is_hex_color(c) {
                return Err(ValidationError::InvalidBackground);
            }
            Ok(())
        }
        Background::Gradient { from, to, angle } => {
            if !is_hex_color(from) || !is_hex_color(to) {
                return Err(ValidationError::InvalidBackground);
            }
            if !angle.is_finite() {
                return Err(ValidationError::InvalidBackground);
            }
            Ok(())
        }
    }
}

fn validate_clip_motion(clip: &Clip) -> Result<(), ValidationError> {
    use std::collections::HashSet;
    let mut seen: HashSet<&str> = HashSet::new();
    for key in &clip.keyframes {
        if key.id.trim().is_empty() {
            return Err(ValidationError::InvalidKeyframe);
        }
        if !seen.insert(key.id.as_str()) {
            return Err(ValidationError::DuplicateId { id: key.id.clone() });
        }
        if key.time.as_ticks() < 0 || key.time.as_ticks() > clip.duration.as_ticks() {
            return Err(ValidationError::InvalidKeyframe);
        }
        let (min, max) = key.prop.range();
        if !key.value.is_finite() || key.value < min || key.value > max {
            return Err(ValidationError::InvalidKeyframe);
        }
        validate_easing(&key.easing)?;
    }
    Ok(())
}

/// Easing control points must keep the curve a function of time:
/// Bezier x-coordinates in `0..=1` (y may overshoot), all finite.
fn validate_easing(easing: &Easing) -> Result<(), ValidationError> {
    if let Easing::Bezier { x1, y1, x2, y2 } = easing {
        let ok = x1.is_finite()
            && y1.is_finite()
            && x2.is_finite()
            && y2.is_finite()
            && (0.0..=1.0).contains(x1)
            && (0.0..=1.0).contains(x2);
        if !ok {
            return Err(ValidationError::InvalidKeyframe);
        }
    }
    Ok(())
}

fn validate_clip_transform(clip: &Clip) -> Result<(), ValidationError> {
    let t = &clip.transform;
    let check = |v: &Option<f32>, min: f32, max: f32| -> Result<(), ValidationError> {
        if let Some(x) = v {
            if !x.is_finite() || *x < min || *x > max {
                return Err(ValidationError::InvalidTransform);
            }
        }
        Ok(())
    };
    check(&t.x, -4096.0, 4096.0)?;
    check(&t.y, -4096.0, 4096.0)?;
    check(&t.scale, 0.05, 8.0)?;
    check(&t.scale_x, 0.05, 8.0)?;
    check(&t.scale_y, 0.05, 8.0)?;
    check(&t.rotation, -1080.0, 1080.0)?;
    check(&t.anchor_x, 0.0, 1.0)?;
    check(&t.anchor_y, 0.0, 1.0)?;
    check(&t.opacity, 0.0, 1.0)?;
    check(&t.crop_left, 0.0, 1.0)?;
    check(&t.crop_top, 0.0, 1.0)?;
    check(&t.crop_right, 0.0, 1.0)?;
    check(&t.crop_bottom, 0.0, 1.0)?;
    check(&t.corner_radius_px, 0.0, 2048.0)?;
    check(&t.shadow_dx, -4096.0, 4096.0)?;
    check(&t.shadow_dy, -4096.0, 4096.0)?;
    check(&t.shadow_blur, 0.0, 256.0)?;
    check(&t.shadow_opacity, 0.0, 1.0)?;
    if let Some(color) = &t.shadow_color {
        if !is_hex_color(color) {
            return Err(ValidationError::InvalidTransform);
        }
    }
    Ok(())
}

fn validate_clip_timemap(clip: &Clip) -> Result<(), ValidationError> {
    use std::collections::HashSet;
    let tm = &clip.time_map;
    if let Some(offset) = &tm.freeze_offset {
        if offset.as_ticks() < 0 {
            return Err(ValidationError::InvalidTimeMap);
        }
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut speed_times: HashSet<i64> = HashSet::new();
    for key in &tm.speed_keys {
        if key.id.trim().is_empty() || !seen.insert(key.id.clone()) {
            return Err(ValidationError::InvalidTimeMap);
        }
        if key.time.as_ticks() < 0 || key.time.as_ticks() > clip.duration.as_ticks() {
            return Err(ValidationError::InvalidTimeMap);
        }
        if !key.speed.is_finite() || key.speed < 0.01 || key.speed > 100.0 {
            return Err(ValidationError::InvalidTimeMap);
        }
        if !speed_times.insert(key.time.as_ticks()) {
            return Err(ValidationError::InvalidTimeMap);
        }
    }
    let mut remap_times: HashSet<i64> = HashSet::new();
    for key in &tm.remap_keys {
        if key.id.trim().is_empty() || !seen.insert(key.id.clone()) {
            return Err(ValidationError::InvalidTimeMap);
        }
        if key.time.as_ticks() < 0 || key.time.as_ticks() > clip.duration.as_ticks() {
            return Err(ValidationError::InvalidTimeMap);
        }
        if !remap_times.insert(key.time.as_ticks()) {
            return Err(ValidationError::InvalidTimeMap);
        }
    }
    Ok(())
}

fn validate_clip_effects(clip: &Clip) -> Result<(), ValidationError> {
    use std::collections::HashSet;
    let mut seen: HashSet<&str> = HashSet::new();
    for effect in &clip.effects {
        if effect.id.trim().is_empty() {
            return Err(ValidationError::InvalidEffect);
        }
        if !seen.insert(effect.id.as_str()) {
            return Err(ValidationError::DuplicateId {
                id: effect.id.clone(),
            });
        }
        if !crate::effects::validate_effect(effect) {
            return Err(ValidationError::InvalidEffect);
        }
    }
    Ok(())
}

fn validate_caption(cue: &CaptionCue) -> Result<(), ValidationError> {
    if cue.id.trim().is_empty() {
        return Err(ValidationError::InvalidCaption);
    }
    if cue.start.as_ticks() < 0 || cue.end.as_ticks() <= cue.start.as_ticks() {
        return Err(ValidationError::InvalidCaption);
    }
    let text = cue.text.replace('\r', "").trim().to_string();
    if text.is_empty() || text.len() > 500 {
        return Err(ValidationError::InvalidCaption);
    }
    Ok(())
}

/// Mission 9 — a timeline marker (absolute ticks).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    pub id: String,
    pub time: MediaTime,
    pub name: String,
}

fn validate_marker(marker: &Marker) -> Result<(), ValidationError> {
    if marker.id.trim().is_empty() {
        return Err(ValidationError::InvalidMarker);
    }
    if marker.time.as_ticks() < 0 {
        return Err(ValidationError::InvalidMarker);
    }
    let name = marker.name.trim();
    if name.is_empty() || name.len() > 120 {
        return Err(ValidationError::InvalidMarker);
    }
    Ok(())
}

fn valid_fps(fps: FrameRate) -> bool {
    if fps.numerator == 0 || fps.denominator == 0 {
        return false;
    }
    let tpf = crate::time::TICKS_PER_SECOND * fps.denominator as i64 / fps.numerator as i64;
    tpf > 0
}

/// Top-level editable document.
#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: FrameRate,
    pub tracks: SceneTracks,
    /// Phase 3 — project-level subtitles.
    pub captions: Vec<CaptionCue>,
    /// Mission 21 — caption burn-in style (`None` = default style).
    pub caption_style: Option<CaptionStyle>,
    /// Mission 9 — timeline markers.
    pub markers: Vec<Marker>,
    /// Phase 3 — canvas backdrop (`None` = dark default).
    pub background: Option<Background>,
    /// Mission 18 — track-local transitions (empty = hard cuts).
    pub transitions: Vec<ClipTransition>,
}

impl Project {
    /// Create a project with a default `main` track.
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        width: u32,
        height: u32,
        fps: FrameRate,
        main_track_id: impl Into<String>,
    ) -> Result<Self, ValidationError> {
        let id = id.into();
        let name = name.into();
        if id.trim().is_empty() {
            return Err(ValidationError::InvalidProjectId);
        }
        if name.trim().is_empty() {
            return Err(ValidationError::EmptyName);
        }
        if width == 0 || height == 0 || width > 16384 || height > 16384 {
            return Err(ValidationError::InvalidCanvasSize);
        }
        if !valid_fps(fps) {
            return Err(ValidationError::InvalidFps);
        }
        let main_track_id = main_track_id.into();
        if main_track_id.trim().is_empty() {
            return Err(ValidationError::InvalidTrack);
        }
        Ok(Self {
            id: id.into(),
            name,
            width,
            height,
            fps,
            tracks: SceneTracks::with_main(Track::new(main_track_id, TrackKind::Main, "Main")),
            captions: Vec::new(),
            caption_style: None,
            markers: Vec::new(),
            background: None,
            transitions: Vec::new(),
        })
    }

    pub fn add_track(
        &mut self,
        id: impl Into<String>,
        kind: TrackKind,
        name: impl Into<String>,
    ) -> Result<(), ValidationError> {
        let id = id.into();
        let name = name.into();
        if name.trim().is_empty() {
            return Err(ValidationError::EmptyTrackName);
        }
        // Duplicate track ids are rejected (except the main-rename path below,
        // which takes no id).
        if kind != TrackKind::Main {
            if id.trim().is_empty() {
                return Err(ValidationError::InvalidTrack);
            }
            let exists = self.tracks.main.id == id
                || self.tracks.overlay.iter().any(|t| t.id == id)
                || self.tracks.audio.iter().any(|t| t.id == id);
            if exists {
                return Err(ValidationError::DuplicateId { id });
            }
        }
        match kind {
            TrackKind::Main => {
                // Only one main track: rename it instead of duplicating.
                self.tracks.main.name = name;
                Ok(())
            }
            TrackKind::Overlay => {
                self.tracks.overlay.push(Track::new(id, kind, name));
                Ok(())
            }
            TrackKind::Audio => {
                self.tracks.audio.push(Track::new(id, kind, name));
                Ok(())
            }
        }
    }

    pub fn add_clip(&mut self, clip: Clip) -> Result<(), ValidationError> {
        let track = self.tracks.find_track_mut(&clip.track_id).ok_or_else(|| {
            ValidationError::TrackNotFound {
                track_id: clip.track_id.clone(),
            }
        })?;
        check_unlocked(track)?;
        track.add_clip(clip)
    }

    /// Remove a clip (locked lanes refuse).
    pub fn remove_clip(&mut self, track_id: &str, clip_id: &str) -> Result<(), ValidationError> {
        let track =
            self.tracks
                .find_track_mut(track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: track_id.to_string(),
                })?;
        check_unlocked(track)?;
        track.remove_clip(clip_id).map(|_| ())
    }

    /// Remove a lane and its clips (main is structural; locked lanes refuse).
    pub fn remove_track(&mut self, track_id: &str) -> Result<(), ValidationError> {
        let kind = self
            .tracks
            .find_track(track_id)
            .ok_or_else(|| ValidationError::TrackNotFound {
                track_id: track_id.to_string(),
            })?
            .kind;
        if kind == TrackKind::Main {
            return Err(ValidationError::InvalidTrack);
        }
        let locked = self
            .tracks
            .find_track(track_id)
            .map(|t| t.locked)
            .unwrap_or(false);
        if locked {
            return Err(ValidationError::TrackLocked {
                track_id: track_id.to_string(),
            });
        }
        self.tracks.overlay.retain(|t| t.id != track_id);
        self.tracks.audio.retain(|t| t.id != track_id);
        // Mission 18 — transitions are track-local: dropping the lane drops them.
        self.transitions.retain(|t| t.track_id != track_id);
        Ok(())
    }

    /// Rename a lane (non-destructive; allowed on locked tracks).
    pub fn rename_track(
        &mut self,
        track_id: &str,
        name: impl Into<String>,
    ) -> Result<(), ValidationError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(ValidationError::EmptyTrackName);
        }
        let track =
            self.tracks
                .find_track_mut(track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: track_id.to_string(),
                })?;
        track.name = name;
        Ok(())
    }

    /// Reorder a lane within its kind-group (`direction` ±1; main is fixed).
    pub fn move_track(&mut self, track_id: &str, direction: i32) -> Result<(), ValidationError> {
        if direction != -1 && direction != 1 {
            return Err(ValidationError::InvalidTrack);
        }
        let kind = self
            .tracks
            .find_track(track_id)
            .ok_or_else(|| ValidationError::TrackNotFound {
                track_id: track_id.to_string(),
            })?
            .kind;
        if kind == TrackKind::Main {
            return Err(ValidationError::InvalidTrack);
        }
        let list = if kind == TrackKind::Overlay {
            &mut self.tracks.overlay
        } else {
            &mut self.tracks.audio
        };
        let index = list.iter().position(|t| t.id == track_id).ok_or_else(|| {
            ValidationError::TrackNotFound {
                track_id: track_id.to_string(),
            }
        })?;
        let swap_with = index as i32 + direction;
        if swap_with < 0 || swap_with >= list.len() as i32 {
            return Ok(());
        }
        list.swap(index, swap_with as usize);
        Ok(())
    }

    /// Toggle lane flags (non-destructive by design).
    pub fn set_track_flags(
        &mut self,
        track_id: &str,
        muted: Option<bool>,
        locked: Option<bool>,
        visible: Option<bool>,
        solo: Option<bool>,
    ) -> Result<(), ValidationError> {
        let track =
            self.tracks
                .find_track_mut(track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: track_id.to_string(),
                })?;
        if let Some(muted) = muted {
            track.muted = muted;
        }
        if let Some(locked) = locked {
            track.locked = locked;
        }
        if let Some(visible) = visible {
            track.visible = visible;
        }
        if let Some(solo) = solo {
            track.solo = solo;
        }
        Ok(())
    }

    /// Add a timeline marker (default name `Marker N`).
    pub fn add_marker(
        &mut self,
        id: impl Into<String>,
        time: MediaTime,
        name: Option<impl Into<String>>,
    ) -> Result<(), ValidationError> {
        let id = id.into();
        if self.markers.iter().any(|m| m.id == id) {
            return Err(ValidationError::DuplicateId { id });
        }
        let name = match name {
            Some(name) => {
                let name: String = name.into();
                if name.trim().is_empty() {
                    format!("Marker {}", self.markers.len() + 1)
                } else {
                    name.trim().to_string()
                }
            }
            None => format!("Marker {}", self.markers.len() + 1),
        };
        let marker = Marker { id, time, name };
        validate_marker(&marker)?;
        self.markers.push(marker);
        Ok(())
    }

    /// Remove a timeline marker.
    pub fn remove_marker(&mut self, marker_id: &str) -> Result<(), ValidationError> {
        let idx = self
            .markers
            .iter()
            .position(|m| m.id == marker_id)
            .ok_or(ValidationError::InvalidMarker)?;
        self.markers.remove(idx);
        Ok(())
    }

    /// Rename a timeline marker.
    pub fn rename_marker(
        &mut self,
        marker_id: &str,
        name: impl Into<String>,
    ) -> Result<(), ValidationError> {
        let name: String = name.into();
        let name = name.trim().to_string();
        // Validate a candidate clone first so a rejected name never
        // leaves the marker mutated with an invalid name.
        let idx = self
            .markers
            .iter()
            .position(|m| m.id == marker_id)
            .ok_or(ValidationError::InvalidMarker)?;
        let mut candidate = self.markers[idx].clone();
        candidate.name = name;
        validate_marker(&candidate)?;
        self.markers[idx] = candidate;
        Ok(())
    }

    /// First marker strictly after `at` (markers need not be sorted).
    #[must_use]
    pub fn next_marker(&self, at: MediaTime) -> Option<&Marker> {
        self.markers
            .iter()
            .filter(|m| m.time.as_ticks() > at.as_ticks())
            .min_by_key(|m| m.time.as_ticks())
    }

    /// Last marker strictly before `at` (markers need not be sorted).
    #[must_use]
    pub fn prev_marker(&self, at: MediaTime) -> Option<&Marker> {
        self.markers
            .iter()
            .filter(|m| m.time.as_ticks() < at.as_ticks())
            .max_by_key(|m| m.time.as_ticks())
    }

    /// All tracks in canonical order: main, overlay, audio.
    fn all_tracks(&self) -> impl Iterator<Item = &Track> {
        std::iter::once(&self.tracks.main)
            .chain(self.tracks.overlay.iter())
            .chain(self.tracks.audio.iter())
    }

    /// Link a clip into `group` (J/L selection) or unlink it (`None`).
    /// Linked clips trim/move together; Alt-style independent edits
    /// simply call the per-clip ops instead of the linked wrappers.
    pub fn set_clip_link_group(
        &mut self,
        track_id: &str,
        clip_id: &str,
        group: Option<String>,
    ) -> Result<(), ValidationError> {
        if let Some(g) = &group {
            if g.trim().is_empty() {
                return Err(ValidationError::InvalidLinkGroup);
            }
        }
        let (mut clip, _, _) = self.clip_mut(track_id, clip_id)?;
        clip.link_group_id = group;
        self.apply_updated(track_id, clip)
    }

    /// Every `(track_id, clip_id)` sharing the given clip's link group,
    /// in canonical track order (the clip itself included). Empty when
    /// the clip is unlinked.
    #[must_use]
    pub fn linked_clips(&self, track_id: &str, clip_id: &str) -> Vec<(String, String)> {
        let Some(track) = self.tracks.find_track(track_id) else {
            return Vec::new();
        };
        let Some(clip) = track.clips.iter().find(|c| c.id == clip_id) else {
            return Vec::new();
        };
        let Some(group) = &clip.link_group_id else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for track in self.all_tracks() {
            for c in &track.clips {
                if c.link_group_id.as_ref() == Some(group) {
                    out.push((track.id.clone(), c.id.clone()));
                }
            }
        }
        out
    }

    /// Sync offset of a clip inside its link group, in ticks: its start
    /// minus the anchor member's start (anchor = earliest start, then
    /// track/clip id for determinism). `0` for unlinked clips.
    #[must_use]
    pub fn link_sync_offset_ticks(&self, track_id: &str, clip_id: &str) -> i64 {
        let members = self.linked_clips(track_id, clip_id);
        if members.len() < 2 {
            return 0;
        }
        let mut anchor: Option<(i64, String, String)> = None;
        let mut own: Option<i64> = None;
        for (tid, cid) in &members {
            let Some(track) = self.tracks.find_track(tid) else {
                continue;
            };
            let Some(clip) = track.clips.iter().find(|c| &c.id == cid) else {
                continue;
            };
            let key = (clip.start.as_ticks(), tid.clone(), cid.clone());
            if anchor.as_ref().is_none_or(|a| key < *a) {
                anchor = Some(key.clone());
            }
            if tid == track_id && cid == clip_id {
                own = Some(clip.start.as_ticks());
            }
        }
        match (anchor, own) {
            (Some((a, _, _)), Some(o)) => o - a,
            _ => 0,
        }
    }

    /// Set/clear a clip's editor color label (must be in
    /// [`COLOR_LABELS`] when present).
    pub fn set_clip_color_label(
        &mut self,
        track_id: &str,
        clip_id: &str,
        label: Option<String>,
    ) -> Result<(), ValidationError> {
        if let Some(l) = &label {
            if !COLOR_LABELS.contains(&l.as_str()) {
                return Err(ValidationError::InvalidColorLabel);
            }
        }
        let (mut clip, _, _) = self.clip_mut(track_id, clip_id)?;
        clip.color_label = label;
        self.apply_updated(track_id, clip)
    }

    /// Move a clip across tracks, keeping duration/source/speed/volume.
    /// `new_start` defaults to the clip's current start when `None`.
    pub fn move_clip_to_track(
        &mut self,
        from_track_id: &str,
        clip_id: &str,
        to_track_id: &str,
        new_start: Option<MediaTime>,
    ) -> Result<(), ValidationError> {
        let from = self.tracks.find_track(from_track_id).ok_or_else(|| {
            ValidationError::TrackNotFound {
                track_id: from_track_id.to_string(),
            }
        })?;
        let to =
            self.tracks
                .find_track(to_track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: to_track_id.to_string(),
                })?;
        if !are_kinds_compatible(from.kind, to.kind) {
            return Err(ValidationError::IncompatibleTrack {
                from: from.kind,
                to: to.kind,
            });
        }
        check_unlocked(from)?;
        check_unlocked(to)?;
        let mut clip = from
            .clips
            .iter()
            .find(|c| c.id == clip_id)
            .cloned()
            .ok_or_else(|| ValidationError::ClipNotFound {
                clip_id: clip_id.to_string(),
            })?;
        let start = new_start.unwrap_or(clip.start);
        if start.as_ticks() < 0 {
            return Err(ValidationError::NegativeStart);
        }
        if from_track_id == to_track_id {
            return self.move_clip(from_track_id, clip_id, start);
        }
        clip.track_id = to_track_id.to_string();
        clip.start = start;

        // Validate against the destination lane before mutating.
        clip.validate_new(&to.clips, None)?;

        let from_track = self.tracks.find_track_mut(from_track_id).ok_or_else(|| {
            ValidationError::TrackNotFound {
                track_id: from_track_id.to_string(),
            }
        })?;
        from_track.remove_clip(clip_id)?;
        let to_track = self.tracks.find_track_mut(to_track_id).ok_or_else(|| {
            ValidationError::TrackNotFound {
                track_id: to_track_id.to_string(),
            }
        })?;
        to_track.add_clip(clip)
    }

    fn clip_mut(
        &mut self,
        track_id: &str,
        clip_id: &str,
    ) -> Result<(Clip, crate::time::MediaTime, crate::time::MediaTime), ValidationError> {
        let track =
            self.tracks
                .find_track(track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: track_id.to_string(),
                })?;
        let clip = track
            .clips
            .iter()
            .find(|c| c.id == clip_id)
            .cloned()
            .ok_or_else(|| ValidationError::ClipNotFound {
                clip_id: clip_id.to_string(),
            })?;
        let (s, e) = (clip.start, clip.end());
        Ok((clip, s, e))
    }

    fn apply_updated(&mut self, track_id: &str, updated: Clip) -> Result<(), ValidationError> {
        let track =
            self.tracks
                .find_track_mut(track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: track_id.to_string(),
                })?;
        check_unlocked(track)?;
        track.update_clip(updated)
    }

    /// Move a clip to a new start, keeping duration. Rejects overlaps.
    pub fn move_clip(
        &mut self,
        track_id: &str,
        clip_id: &str,
        new_start: MediaTime,
    ) -> Result<(), ValidationError> {
        if new_start.as_ticks() < 0 {
            return Err(ValidationError::NegativeStart);
        }
        let (mut clip, _, _) = self.clip_mut(track_id, clip_id)?;
        clip.start = new_start;
        self.apply_updated(track_id, clip)
    }

    /// Trim the clip's leading edge to `new_start` (must be strictly inside).
    /// Shifts `source_in` so the same source frame stays under the cut.
    pub fn trim_clip_start(
        &mut self,
        track_id: &str,
        clip_id: &str,
        new_start: MediaTime,
    ) -> Result<(), ValidationError> {
        let (mut clip, s, e) = self.clip_mut(track_id, clip_id)?;
        if new_start.as_ticks() <= s.as_ticks() || new_start.as_ticks() >= e.as_ticks() {
            return Err(ValidationError::NonPositiveDuration);
        }
        let delta = new_start.as_ticks() - s.as_ticks();
        // Source advances by delta * speed (not bare delta) — matches
        // ripple_trim_start/roll/slip/slide. Compound parents keep
        // source_in == 0 by validation, so skip the shift for them.
        if clip.compound.is_none() {
            let shifted = shifted_source_in(clip.source_in, delta, clip.speed);
            if shifted < 0 {
                return Err(ValidationError::InvalidSourceIn);
            }
            clip.source_in = MediaTime::from_ticks(shifted);
        }
        clip.start = new_start;
        clip.duration = MediaTime::from_ticks(e.as_ticks() - new_start.as_ticks());
        self.apply_updated(track_id, clip)?;
        // Mission 18 — the edited left edge carries its transition.
        move_transition_at(&mut self.transitions, track_id, s, new_start);
        Ok(())
    }

    /// Trim the clip's trailing edge to `new_end` (must be strictly inside).
    pub fn trim_clip_end(
        &mut self,
        track_id: &str,
        clip_id: &str,
        new_end: MediaTime,
    ) -> Result<(), ValidationError> {
        let (mut clip, s, e) = self.clip_mut(track_id, clip_id)?;
        if new_end.as_ticks() <= s.as_ticks() || new_end.as_ticks() > e.as_ticks() {
            return Err(ValidationError::NonPositiveDuration);
        }
        clip.duration = MediaTime::from_ticks(new_end.as_ticks() - s.as_ticks());
        self.apply_updated(track_id, clip)?;
        // Mission 18 — the edited right edge carries its transition.
        move_transition_at(&mut self.transitions, track_id, e, new_end);
        Ok(())
    }

    /// Split `[s, e)` at `at` into `[s, at)` + `[at, e)`.
    /// The second half gets `second_id` and an adjusted `source_in`.
    pub fn split_clip(
        &mut self,
        track_id: &str,
        clip_id: &str,
        at: MediaTime,
        second_id: impl Into<String>,
    ) -> Result<(), ValidationError> {
        let (mut first, s, e) = self.clip_mut(track_id, clip_id)?;
        if at.as_ticks() <= s.as_ticks() || at.as_ticks() >= e.as_ticks() {
            return Err(ValidationError::NonPositiveDuration);
        }
        let second_id = second_id.into();
        let track =
            self.tracks
                .find_track(track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: track_id.to_string(),
                })?;
        if track.clips.iter().any(|c| c.id == second_id) {
            return Err(ValidationError::DuplicateId { id: second_id });
        }
        let delta = at.as_ticks() - s.as_ticks();
        let original = first.clone();

        // A compound child straddling the cut cannot be represented in
        // either half without inventing a child; refuse before mutating.
        if let Some(compound) = &original.compound {
            for child in &compound.clips {
                let child_start = child.start.as_ticks();
                let child_end = child_start + child.duration.as_ticks();
                if child_start < delta && child_end > delta {
                    return Err(ValidationError::InvalidCompound {
                        reason: "cannot split a compound clip through a child clip".to_string(),
                    });
                }
            }
        }

        let mut second = original.clone();
        first.duration = MediaTime::from_ticks(delta);
        second.id = second_id;
        second.name = format!("{} (2)", original.name);
        second.start = at;
        second.duration = MediaTime::from_ticks(e.as_ticks() - at.as_ticks());
        if original.compound.is_none() {
            let shifted = shifted_source_in(original.source_in, delta, original.speed);
            if shifted < 0 {
                return Err(ValidationError::InvalidSourceIn);
            }
            second.source_in = MediaTime::from_ticks(shifted);
        }

        // Rebase clip-relative keys/samples onto their half (times are
        // 0..=duration per half). A key exactly at the cut lands in both
        // halves (at `delta` in the first, at 0 in the second).
        first.keyframes.retain(|k| k.time.as_ticks() <= delta);
        second.keyframes.retain(|k| k.time.as_ticks() >= delta);
        for k in &mut second.keyframes {
            k.time = MediaTime::from_ticks(k.time.as_ticks() - delta);
        }
        first
            .time_map
            .speed_keys
            .retain(|k| k.time.as_ticks() <= delta);
        second
            .time_map
            .speed_keys
            .retain(|k| k.time.as_ticks() >= delta);
        for k in &mut second.time_map.speed_keys {
            k.time = MediaTime::from_ticks(k.time.as_ticks() - delta);
        }
        first
            .time_map
            .remap_keys
            .retain(|k| k.time.as_ticks() <= delta);
        second
            .time_map
            .remap_keys
            .retain(|k| k.time.as_ticks() >= delta);
        for k in &mut second.time_map.remap_keys {
            k.time = MediaTime::from_ticks(k.time.as_ticks() - delta);
        }
        if let Some(tracking) = &mut first.tracking {
            tracking.samples.retain(|s| s.time.as_ticks() <= delta);
        }
        if let Some(tracking) = &mut second.tracking {
            tracking.samples.retain(|s| s.time.as_ticks() >= delta);
            for s in &mut tracking.samples {
                s.time = MediaTime::from_ticks(s.time.as_ticks() - delta);
            }
        }
        if let Some(compound) = &mut second.compound {
            compound.clips.retain(|c| c.start.as_ticks() >= delta);
            for c in &mut compound.clips {
                c.start = MediaTime::from_ticks(c.start.as_ticks() - delta);
            }
        }
        if let Some(compound) = &mut first.compound {
            compound
                .clips
                .retain(|c| c.start.as_ticks() + c.duration.as_ticks() <= delta);
        }

        // Validate BOTH halves (via a whole-lane rewrite, which assigns
        // only on success) BEFORE mutating the track — a rejected second
        // half can no longer truncate and lose the first clip's tail.
        let track =
            self.tracks
                .find_track(track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: track_id.to_string(),
                })?;
        let mut next: Vec<Clip> = track
            .clips
            .iter()
            .map(|c| {
                if c.id == clip_id {
                    first.clone()
                } else {
                    c.clone()
                }
            })
            .collect();
        next.push(second);
        self.replace_lane_clips(track_id, next)
    }

    /// Whole-lane rewrite with full validation (Mission 10 batch ops).
    /// Locked lanes refuse; overlaps/duplicates/bad fields are rejected.
    fn replace_lane_clips(
        &mut self,
        track_id: &str,
        clips: Vec<Clip>,
    ) -> Result<(), ValidationError> {
        use std::collections::HashSet;
        let track =
            self.tracks
                .find_track_mut(track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: track_id.to_string(),
                })?;
        check_unlocked(track)?;
        let mut ids: HashSet<&str> = HashSet::new();
        for clip in &clips {
            clip.validate_fields()?;
            if clip.track_id != track.id {
                return Err(ValidationError::InvalidTrack);
            }
            if !ids.insert(clip.id.as_str()) {
                return Err(ValidationError::DuplicateId {
                    id: clip.id.clone(),
                });
            }
        }
        let mut sorted = clips;
        sorted.sort_by_key(|c| c.start.as_ticks());
        for pair in sorted.windows(2) {
            let (prev, cur) = (&pair[0], &pair[1]);
            if cur.start.as_ticks() < prev.end().as_ticks() {
                return Err(ValidationError::OverlapsExistingClip {
                    existing_id: prev.id.clone(),
                });
            }
        }
        track.clips = sorted;
        Ok(())
    }

    /// Ripple delete: remove the clip and shift everything at/after its end
    /// earlier by its duration, closing the gap.
    pub fn ripple_delete(&mut self, track_id: &str, clip_id: &str) -> Result<(), ValidationError> {
        {
            let track =
                self.tracks
                    .find_track(track_id)
                    .ok_or_else(|| ValidationError::TrackNotFound {
                        track_id: track_id.to_string(),
                    })?;
            check_unlocked(track)?;
        }
        let (clip, _, end) = self.clip_mut(track_id, clip_id)?;
        let duration = clip.duration.as_ticks();
        let track =
            self.tracks
                .find_track(track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: track_id.to_string(),
                })?;
        let rest: Vec<Clip> = track
            .clips
            .iter()
            .filter(|c| c.id != clip_id)
            .map(|c| {
                let mut c = c.clone();
                if c.start.as_ticks() >= end.as_ticks() {
                    c.start = MediaTime::from_ticks(c.start.as_ticks() - duration);
                }
                c
            })
            .collect();
        self.replace_lane_clips(track_id, rest)?;
        // Mission 18 — downstream transitions close the gap with the clips.
        shift_transitions_after(&mut self.transitions, track_id, end, -duration);
        Ok(())
    }

    /// Ripple trim (trailing edge): resize plus shift of everything downstream.
    pub fn ripple_trim_end(
        &mut self,
        track_id: &str,
        clip_id: &str,
        new_end: MediaTime,
    ) -> Result<(), ValidationError> {
        {
            let track =
                self.tracks
                    .find_track(track_id)
                    .ok_or_else(|| ValidationError::TrackNotFound {
                        track_id: track_id.to_string(),
                    })?;
            check_unlocked(track)?;
        }
        let (_, s, e) = self.clip_mut(track_id, clip_id)?;
        if new_end.as_ticks() <= s.as_ticks() {
            return Err(ValidationError::NonPositiveDuration);
        }
        if new_end == e {
            return Ok(());
        }
        let delta = new_end.as_ticks() - e.as_ticks();
        let track =
            self.tracks
                .find_track(track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: track_id.to_string(),
                })?;
        let next: Vec<Clip> = track
            .clips
            .iter()
            .map(|c| {
                let mut c = c.clone();
                if c.id == clip_id {
                    c.duration = MediaTime::from_ticks(new_end.as_ticks() - s.as_ticks());
                } else if c.start.as_ticks() >= e.as_ticks() {
                    c.start = MediaTime::from_ticks(c.start.as_ticks() + delta);
                }
                c
            })
            .collect();
        self.replace_lane_clips(track_id, next)?;
        // Mission 18 — the edited edge plus everything downstream shifts together.
        shift_transitions_after(&mut self.transitions, track_id, e, delta);
        Ok(())
    }

    /// Ripple trim (leading edge): cut the head up to `new_start` (strictly
    /// inside), shifting sourceIn by delta*speed while the timeline start
    /// stays put, and pull everything downstream earlier by delta.
    pub fn ripple_trim_start(
        &mut self,
        track_id: &str,
        clip_id: &str,
        new_start: MediaTime,
    ) -> Result<(), ValidationError> {
        {
            let track =
                self.tracks
                    .find_track(track_id)
                    .ok_or_else(|| ValidationError::TrackNotFound {
                        track_id: track_id.to_string(),
                    })?;
            check_unlocked(track)?;
        }
        let (clip, s, e) = self.clip_mut(track_id, clip_id)?;
        if new_start == s {
            return Ok(());
        }
        if new_start.as_ticks() <= s.as_ticks() || new_start.as_ticks() >= e.as_ticks() {
            return Err(ValidationError::NonPositiveDuration);
        }
        let delta = new_start.as_ticks() - s.as_ticks();
        let source_in = shifted_source_in(clip.source_in, delta, clip.speed);
        if source_in < 0 {
            return Err(ValidationError::InvalidSourceIn);
        }
        let track =
            self.tracks
                .find_track(track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: track_id.to_string(),
                })?;
        let next: Vec<Clip> = track
            .clips
            .iter()
            .map(|c| {
                let mut c = c.clone();
                if c.id == clip_id {
                    c.duration = MediaTime::from_ticks(c.duration.as_ticks() - delta);
                    c.source_in = MediaTime::from_ticks(source_in);
                } else if c.start.as_ticks() >= e.as_ticks() {
                    c.start = MediaTime::from_ticks(c.start.as_ticks() - delta);
                }
                c
            })
            .collect();
        self.replace_lane_clips(track_id, next)?;
        // Mission 18 — downstream (at/after the old end) pulls left with the clips.
        shift_transitions_after(&mut self.transitions, track_id, e, -delta);
        Ok(())
    }

    /// Roll edit: move the boundary between a clip and its following clip.
    /// Outer bounds are fixed; the right source shifts by shift*speed.
    pub fn roll_edit(
        &mut self,
        track_id: &str,
        left_clip_id: &str,
        new_boundary: MediaTime,
    ) -> Result<(), ValidationError> {
        let track =
            self.tracks
                .find_track(track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: track_id.to_string(),
                })?;
        check_unlocked(track)?;
        let left = track
            .clips
            .iter()
            .find(|c| c.id == left_clip_id)
            .cloned()
            .ok_or_else(|| ValidationError::ClipNotFound {
                clip_id: left_clip_id.to_string(),
            })?;
        let mut right: Option<Clip> = None;
        for c in &track.clips {
            if c.start.as_ticks() >= left.end().as_ticks()
                && right
                    .as_ref()
                    .map_or(true, |r: &Clip| c.start.as_ticks() < r.start.as_ticks())
            {
                right = Some(c.clone());
            }
        }
        let right = right.ok_or_else(|| ValidationError::ClipNotFound {
            clip_id: left_clip_id.to_string(),
        })?;
        let b = right.start;
        let right_end = right.end();
        if new_boundary.as_ticks() <= left.start.as_ticks()
            || new_boundary.as_ticks() >= right_end.as_ticks()
        {
            return Err(ValidationError::NonPositiveDuration);
        }
        let source_in = shifted_source_in(
            right.source_in,
            new_boundary.as_ticks() - b.as_ticks(),
            right.speed,
        );
        if source_in < 0 {
            return Err(ValidationError::InvalidSourceIn);
        }
        let left_end_old = left.end();
        let next: Vec<Clip> = track
            .clips
            .iter()
            .map(|c| {
                let mut c = c.clone();
                if c.id == left.id {
                    c.duration =
                        MediaTime::from_ticks(new_boundary.as_ticks() - c.start.as_ticks());
                } else if c.id == right.id {
                    c.start = new_boundary;
                    c.duration =
                        MediaTime::from_ticks(right_end.as_ticks() - new_boundary.as_ticks());
                    c.source_in = MediaTime::from_ticks(source_in);
                }
                c
            })
            .collect();
        self.replace_lane_clips(track_id, next)?;
        // Mission 18 — the rolled cut carries its transition(s): both the old
        // right-start and (when gapped) the old left-end glue to the boundary.
        move_transition_at(&mut self.transitions, track_id, b, new_boundary);
        if left_end_old != b {
            move_transition_at(&mut self.transitions, track_id, left_end_old, new_boundary);
        }
        Ok(())
    }

    /// Slip: shift the source window by a timeline delta (position untouched).
    pub fn slip_clip(
        &mut self,
        track_id: &str,
        clip_id: &str,
        delta_ticks: i64,
    ) -> Result<(), ValidationError> {
        if delta_ticks == 0 {
            return Ok(());
        }
        {
            let track =
                self.tracks
                    .find_track(track_id)
                    .ok_or_else(|| ValidationError::TrackNotFound {
                        track_id: track_id.to_string(),
                    })?;
            check_unlocked(track)?;
        }
        let (clip, _, _) = self.clip_mut(track_id, clip_id)?;
        let source_in = shifted_source_in(clip.source_in, delta_ticks, clip.speed);
        if source_in < 0 {
            return Err(ValidationError::InvalidSourceIn);
        }
        let mut updated = clip;
        updated.source_in = MediaTime::from_ticks(source_in);
        self.apply_updated(track_id, updated)
    }

    /// Slide: move a clip while adjacent neighbors compensate (span constant).
    /// Requires adjacency on both sides, else the compensation is ambiguous.
    pub fn slide_clip(
        &mut self,
        track_id: &str,
        clip_id: &str,
        delta_ticks: i64,
    ) -> Result<(), ValidationError> {
        if delta_ticks == 0 {
            return Ok(());
        }
        let track =
            self.tracks
                .find_track(track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: track_id.to_string(),
                })?;
        check_unlocked(track)?;
        let clip = track
            .clips
            .iter()
            .find(|c| c.id == clip_id)
            .cloned()
            .ok_or_else(|| ValidationError::ClipNotFound {
                clip_id: clip_id.to_string(),
            })?;
        let end = clip.end();
        let prev = track.clips.iter().find(|c| c.end() == clip.start).cloned();
        let next = track.clips.iter().find(|c| c.start == end).cloned();
        let (prev, next) = match (prev, next) {
            (Some(prev), Some(next)) => (prev, next),
            _ => {
                return Err(ValidationError::ClipNotFound {
                    clip_id: clip_id.to_string(),
                });
            }
        };
        let prev_duration = prev.duration.as_ticks() + delta_ticks;
        let next_duration = next.duration.as_ticks() - delta_ticks;
        if prev_duration <= 0 || next_duration <= 0 {
            return Err(ValidationError::NonPositiveDuration);
        }
        let clip_source_in = shifted_source_in(clip.source_in, delta_ticks, clip.speed);
        let next_source_in = shifted_source_in(next.source_in, delta_ticks, next.speed);
        if clip_source_in < 0 || next_source_in < 0 {
            return Err(ValidationError::InvalidSourceIn);
        }
        let rebuilt: Vec<Clip> = track
            .clips
            .iter()
            .map(|c| {
                let mut c = c.clone();
                if c.id == prev.id {
                    c.duration = MediaTime::from_ticks(prev_duration);
                } else if c.id == clip.id {
                    c.start = MediaTime::from_ticks(c.start.as_ticks() + delta_ticks);
                    c.source_in = MediaTime::from_ticks(clip_source_in);
                } else if c.id == next.id {
                    c.start = MediaTime::from_ticks(c.start.as_ticks() + delta_ticks);
                    c.duration = MediaTime::from_ticks(next_duration);
                    c.source_in = MediaTime::from_ticks(next_source_in);
                }
                c
            })
            .collect();
        self.replace_lane_clips(track_id, rebuilt)?;
        // Mission 18 — both compensated boundaries travel with the slide.
        let old_start = clip.start;
        let old_end = end;
        move_transition_at(
            &mut self.transitions,
            track_id,
            old_start,
            MediaTime::from_ticks(old_start.as_ticks() + delta_ticks),
        );
        move_transition_at(
            &mut self.transitions,
            track_id,
            old_end,
            MediaTime::from_ticks(old_end.as_ticks() + delta_ticks),
        );
        Ok(())
    }

    #[must_use]
    pub fn duration(&self) -> MediaTime {
        self.tracks.duration()
    }

    /// Mission 18 — add a transition at a cut. Strict: the lane must be
    /// video + unlocked, the cut must be adjacent (or a single fade edge)
    /// with fitting handles, and the window must not overlap another active
    /// window on the lane. Dangling entries only arise later via trims /
    /// ripples that shrink handles (preserved, render as hard cuts).
    pub fn add_transition(
        &mut self,
        id: impl Into<String>,
        track_id: &str,
        at: MediaTime,
        duration: MediaTime,
        kind: TransitionType,
        direction: Option<TransitionDirection>,
    ) -> Result<(), ValidationError> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(ValidationError::InvalidTransition);
        }
        if self.transitions.iter().any(|t| t.id == id) {
            return Err(ValidationError::DuplicateId { id });
        }
        let track =
            self.tracks
                .find_track(track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: track_id.to_string(),
                })?;
        check_unlocked(track)?;
        if track.kind == TrackKind::Audio {
            return Err(ValidationError::InvalidTransition);
        }
        let candidate = ClipTransition {
            id,
            track_id: track.id.clone(),
            at,
            duration,
            kind,
            direction,
        };
        validate_transition_fields(&candidate)?;
        let placement = place_transition(&track.clips, &candidate);
        if placement.kind == TransitionPlacementKind::Dangling {
            return Err(ValidationError::InvalidTransition);
        }
        let (a0, a1) = placement.window.ok_or(ValidationError::InvalidTransition)?;
        for other in &self.transitions {
            if other.track_id != track.id {
                continue;
            }
            let op = place_transition(&track.clips, other);
            if op.kind == TransitionPlacementKind::Dangling {
                continue;
            }
            if let Some((b0, b1)) = op.window {
                if a0.as_ticks() < b1.as_ticks() && b0.as_ticks() < a1.as_ticks() {
                    return Err(ValidationError::InvalidTransition);
                }
            }
        }
        self.transitions.push(candidate);
        Ok(())
    }

    /// Mission 18 — remove a transition (locked lanes refuse).
    pub fn remove_transition(&mut self, transition_id: &str) -> Result<(), ValidationError> {
        let idx = self
            .transitions
            .iter()
            .position(|t| t.id == transition_id)
            .ok_or(ValidationError::InvalidTransition)?;
        let track_id = self.transitions[idx].track_id.clone();
        let track =
            self.tracks
                .find_track(&track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: track_id.clone(),
                })?;
        check_unlocked(track)?;
        self.transitions.remove(idx);
        Ok(())
    }

    /// Mission 18 — patch duration / kind / direction / cut of a transition.
    /// `direction` is tri-state: `None` keeps, `Some(None)` clears,
    /// `Some(Some(d))` sets. Re-validates adjacency + window overlaps
    /// (excluding itself); locked lanes refuse.
    pub fn update_transition(
        &mut self,
        transition_id: &str,
        duration: Option<MediaTime>,
        kind: Option<TransitionType>,
        direction: Option<Option<TransitionDirection>>,
        at: Option<MediaTime>,
    ) -> Result<(), ValidationError> {
        let idx = self
            .transitions
            .iter()
            .position(|t| t.id == transition_id)
            .ok_or(ValidationError::InvalidTransition)?;
        let track_id = self.transitions[idx].track_id.clone();
        let track =
            self.tracks
                .find_track(&track_id)
                .ok_or_else(|| ValidationError::TrackNotFound {
                    track_id: track_id.clone(),
                })?;
        check_unlocked(track)?;
        let mut next = self.transitions[idx].clone();
        if let Some(d) = duration {
            next.duration = d;
        }
        if let Some(k) = kind {
            next.kind = k;
        }
        if let Some(a) = at {
            next.at = a;
        }
        if let Some(dir) = direction {
            next.direction = dir;
        }
        validate_transition_fields(&next)?;
        let placement = place_transition(&track.clips, &next);
        if placement.kind == TransitionPlacementKind::Dangling {
            return Err(ValidationError::InvalidTransition);
        }
        let (a0, a1) = placement.window.ok_or(ValidationError::InvalidTransition)?;
        for other in &self.transitions {
            if other.track_id != track.id || other.id == transition_id {
                continue;
            }
            let op = place_transition(&track.clips, other);
            if op.kind == TransitionPlacementKind::Dangling {
                continue;
            }
            if let Some((b0, b1)) = op.window {
                if a0.as_ticks() < b1.as_ticks() && b0.as_ticks() < a1.as_ticks() {
                    return Err(ValidationError::InvalidTransition);
                }
            }
        }
        self.transitions[idx] = next;
        Ok(())
    }

    /// Full-document validation (mirrors TS `validateProject`).
    /// Returns the first problem, or `Ok` when the doc is clean.
    /// Asset-registry checks are TS-only; `asset_id` shape is checked here.
    pub fn validate(&self) -> Result<(), ValidationError> {
        self.validate_all().into_iter().next().map_or(Ok(()), Err)
    }

    /// All problems, in deterministic order (tracks, then clips, captions…).
    pub fn validate_all(&self) -> Vec<ValidationError> {
        use std::collections::HashSet;
        let mut out: Vec<ValidationError> = Vec::new();

        if self.id.trim().is_empty() {
            out.push(ValidationError::InvalidProjectId);
        }
        if self.name.trim().is_empty() {
            out.push(ValidationError::EmptyName);
        }
        if self.width == 0 || self.height == 0 || self.width > 16384 || self.height > 16384 {
            out.push(ValidationError::InvalidCanvasSize);
        }
        if !valid_fps(self.fps) {
            out.push(ValidationError::InvalidFps);
        }

        // Track identity + shape.
        let mut track_ids: HashSet<&str> = HashSet::new();
        let mut all_tracks: Vec<(&Track, TrackKind)> = Vec::new();
        for t in &self.tracks.overlay {
            all_tracks.push((t, TrackKind::Overlay));
        }
        all_tracks.push((&self.tracks.main, TrackKind::Main));
        for t in &self.tracks.audio {
            all_tracks.push((t, TrackKind::Audio));
        }
        for (track, expected) in &all_tracks {
            if track.id.trim().is_empty() {
                out.push(ValidationError::InvalidTrack);
            } else if !track_ids.insert(track.id.as_str()) {
                out.push(ValidationError::DuplicateId {
                    id: track.id.clone(),
                });
            }
            if track.kind != *expected {
                out.push(ValidationError::InvalidTrack);
            }
            if track.name.trim().is_empty() {
                out.push(ValidationError::EmptyTrackName);
            }
        }

        // Clips: fields + host reference + id uniqueness + overlaps.
        let mut clip_ids: HashSet<&str> = HashSet::new();
        for (track, _) in &all_tracks {
            for clip in &track.clips {
                if clip.track_id != track.id {
                    out.push(ValidationError::InvalidTrack);
                }
                if clip.id.trim().is_empty() {
                    out.push(ValidationError::InvalidClipName);
                } else if !clip_ids.insert(clip.id.as_str()) {
                    out.push(ValidationError::DuplicateId {
                        id: clip.id.clone(),
                    });
                }
                if let Err(e) = clip.validate_fields() {
                    // Overlap is reported by the scan below; fields here.
                    if !matches!(e, ValidationError::OverlapsExistingClip { .. }) {
                        out.push(e);
                    }
                }
            }
            let mut sorted: Vec<&Clip> = track.clips.iter().collect();
            sorted.sort_by_key(|c| c.start.as_ticks());
            for pair in sorted.windows(2) {
                let (prev, cur) = (pair[0], pair[1]);
                if cur.start.as_ticks() < prev.end().as_ticks() {
                    out.push(ValidationError::OverlapsExistingClip {
                        existing_id: prev.id.clone(),
                    });
                }
            }
        }

        // Captions.
        {
            let mut cue_ids: HashSet<&str> = HashSet::new();
            for cue in &self.captions {
                if cue.id.trim().is_empty() {
                    out.push(ValidationError::InvalidCaption);
                } else if !cue_ids.insert(cue.id.as_str()) {
                    out.push(ValidationError::DuplicateId { id: cue.id.clone() });
                }
                if validate_caption(cue).is_err() {
                    out.push(ValidationError::InvalidCaption);
                }
            }
        }

        // Mission 21 — caption style (None = default, backward compatible).
        if let Some(style) = &self.caption_style {
            if !validate_caption_style(style) {
                out.push(ValidationError::InvalidCaption);
            }
        }

        // Background.
        if let Some(bg) = &self.background {
            if validate_background(bg).is_err() {
                out.push(ValidationError::InvalidBackground);
            }
        }

        // Markers.
        {
            use std::collections::HashSet;
            let mut marker_ids: HashSet<&str> = HashSet::new();
            for marker in &self.markers {
                if marker.id.trim().is_empty() {
                    out.push(ValidationError::InvalidMarker);
                } else if !marker_ids.insert(marker.id.as_str()) {
                    out.push(ValidationError::DuplicateId {
                        id: marker.id.clone(),
                    });
                }
                if validate_marker(marker).is_err() {
                    out.push(ValidationError::InvalidMarker);
                }
            }
        }

        // Mission 18 — transitions (lenient: shape + track + id uniqueness).
        {
            use std::collections::HashSet;
            let mut transition_ids: HashSet<&str> = HashSet::new();
            let track_ids: HashSet<&str> = {
                let mut s = HashSet::new();
                s.insert(self.tracks.main.id.as_str());
                for t in &self.tracks.overlay {
                    s.insert(t.id.as_str());
                }
                for t in &self.tracks.audio {
                    s.insert(t.id.as_str());
                }
                s
            };
            for t in &self.transitions {
                if t.id.trim().is_empty() {
                    out.push(ValidationError::InvalidTransition);
                } else if !transition_ids.insert(t.id.as_str()) {
                    out.push(ValidationError::DuplicateId { id: t.id.clone() });
                }
                if t.track_id.trim().is_empty() || t.at.as_ticks() < 0 || t.duration.as_ticks() <= 0
                {
                    out.push(ValidationError::InvalidTransition);
                }
                if !track_ids.contains(t.track_id.as_str()) {
                    out.push(ValidationError::InvalidTransition);
                }
            }
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::{AnimProp, Easing};
    use crate::time::FrameRate;

    fn test_project() -> Project {
        Project::new("p1", "Demo", 1920, 1080, FrameRate::fps30(), "main").unwrap()
    }

    fn clip(id: &str, track: &str, start_ticks: i64, dur_ticks: i64) -> Clip {
        Clip {
            id: id.to_string(),
            track_id: track.to_string(),
            name: id.to_string(),
            start: MediaTime::from_ticks(start_ticks),
            duration: MediaTime::from_ticks(dur_ticks),
            source_in: MediaTime::ZERO,
            speed: 1.0,
            volume: 1.0,
            fade_in: MediaTime::ZERO,
            fade_out: MediaTime::ZERO,
            asset_id: None,
            keyframes: Vec::new(),
            effects: Vec::new(),
            transform: ClipTransform::default(),
            time_map: ClipTimeMap::default(),
            text: None,
            compound: None,
            adjustment: None,
            tracking: None,
            multicam: None,
            link_group_id: None,
            color_label: None,
        }
    }

    #[test]
    fn creates_project_with_main_track() {
        let p = test_project();
        assert_eq!(p.tracks.main.kind, TrackKind::Main);
        assert_eq!(p.duration(), MediaTime::ZERO);
    }

    #[test]
    fn rejects_empty_name_and_bad_canvas() {
        assert_eq!(
            Project::new("x", "  ", 1920, 1080, FrameRate::fps30(), "m"),
            Err(ValidationError::EmptyName)
        );
        assert_eq!(
            Project::new("x", "ok", 0, 1080, FrameRate::fps30(), "m"),
            Err(ValidationError::InvalidCanvasSize)
        );
    }

    #[test]
    fn adds_clips_sorted_and_detects_overlap() {
        let mut p = test_project();
        p.add_clip(clip("c2", "main", 4_000, 4_000)).unwrap();
        p.add_clip(clip("c1", "main", 0, 4_000)).unwrap();
        assert_eq!(p.tracks.main.clips[0].id, "c1");

        let err = p.add_clip(clip("c3", "main", 2_000, 4_000)).unwrap_err();
        assert!(matches!(err, ValidationError::OverlapsExistingClip { .. }));
    }

    #[test]
    fn rejects_bad_clip_values() {
        let mut p = test_project();
        assert_eq!(
            p.add_clip(clip("z", "main", 0, 0)).unwrap_err(),
            ValidationError::NonPositiveDuration
        );
        let mut bad = clip("b", "main", 0, 4_000);
        bad.speed = 0.0;
        assert_eq!(p.add_clip(bad).unwrap_err(), ValidationError::InvalidSpeed);
        let mut bad_fade = clip("f", "main", 0, 4_000);
        bad_fade.fade_in = MediaTime::from_ticks(-1);
        assert_eq!(
            p.add_clip(bad_fade).unwrap_err(),
            ValidationError::InvalidFade
        );
    }

    #[test]
    fn accepts_fades_and_validates_project() {
        let mut p = test_project();
        let mut c = clip("a", "main", 0, 4_000);
        c.fade_in = MediaTime::from_ticks(500);
        c.fade_out = MediaTime::from_ticks(1_000);
        p.add_clip(c).unwrap();
        assert_eq!(p.validate(), Ok(()));
    }

    #[test]
    fn duration_is_max_clip_end() {
        let mut p = test_project();
        p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
        p.add_clip(clip("b", "main", 8_000, 4_000)).unwrap();
        assert_eq!(p.duration().as_ticks(), 12_000);
    }

    #[test]
    fn remove_clip() {
        let mut p = test_project();
        p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
        let removed = p.tracks.main.remove_clip("a").unwrap();
        assert_eq!(removed.id, "a");
        assert!(p.tracks.main.clips.is_empty());
    }

    #[test]
    fn move_clip_rejects_overlap() {
        let mut p = test_project();
        p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
        p.add_clip(clip("b", "main", 8_000, 4_000)).unwrap();
        p.move_clip("main", "b", MediaTime::from_ticks(4_000))
            .unwrap();
        assert_eq!(p.tracks.main.clips[1].start, MediaTime::from_ticks(4_000));
        let err = p
            .move_clip("main", "b", MediaTime::from_ticks(2_000))
            .unwrap_err();
        assert!(matches!(err, ValidationError::OverlapsExistingClip { .. }));
    }

    #[test]
    fn trim_edges_adjust_source_in() {
        let mut p = test_project();
        p.add_clip(clip("a", "main", 0, 8_000)).unwrap();
        p.trim_clip_start("main", "a", MediaTime::from_ticks(2_000))
            .unwrap();
        let c = &p.tracks.main.clips[0];
        assert_eq!(c.start.as_ticks(), 2_000);
        assert_eq!(c.duration.as_ticks(), 6_000);
        assert_eq!(c.source_in.as_ticks(), 2_000);

        p.trim_clip_end("main", "a", MediaTime::from_ticks(6_000))
            .unwrap();
        let c = &p.tracks.main.clips[0];
        assert_eq!(c.duration.as_ticks(), 4_000);
    }

    #[test]
    fn split_clip_creates_two_halves() {
        let mut p = test_project();
        p.add_clip(clip("a", "main", 0, 8_000)).unwrap();
        p.split_clip("main", "a", MediaTime::from_ticks(3_000), "b")
            .unwrap();
        assert_eq!(p.tracks.main.clips.len(), 2);
        let (first, second) = (&p.tracks.main.clips[0], &p.tracks.main.clips[1]);
        assert_eq!(
            (first.start.as_ticks(), first.duration.as_ticks()),
            (0, 3_000)
        );
        assert_eq!(
            (second.start.as_ticks(), second.duration.as_ticks()),
            (3_000, 5_000)
        );
        assert_eq!(second.source_in.as_ticks(), 3_000);
    }

    #[test]
    fn trim_and_split_scale_source_in_by_speed() {
        let mut p = test_project();
        let mut c = clip("a", "main", 0, 8_000);
        c.speed = 2.0;
        p.add_clip(c).unwrap();
        p.trim_clip_start("main", "a", MediaTime::from_ticks(2_000))
            .unwrap();
        assert_eq!(p.tracks.main.clips[0].source_in.as_ticks(), 4_000);
        p.split_clip("main", "a", MediaTime::from_ticks(5_000), "b")
            .unwrap();
        // Cut at timeline delta 3_000 from (new) start at speed 2 -> +6_000.
        assert_eq!(p.tracks.main.clips[1].source_in.as_ticks(), 10_000);
    }

    #[test]
    fn split_rebases_keyframes_and_time_map_keys() {
        let mut p = test_project();
        let mut c = clip("a", "main", 0, 8_000);
        c.keyframes = vec![
            Keyframe {
                id: "k1".to_string(),
                prop: AnimProp::Opacity,
                time: MediaTime::from_ticks(1_000),
                value: 0.5,
                easing: Easing::Linear,
            },
            Keyframe {
                id: "k2".to_string(),
                prop: AnimProp::Opacity,
                time: MediaTime::from_ticks(7_000),
                value: 1.0,
                easing: Easing::Linear,
            },
        ];
        c.time_map.speed_keys = vec![crate::motion::SpeedKey {
            id: "s1".to_string(),
            time: MediaTime::from_ticks(7_000),
            speed: 2.0,
        }];
        p.add_clip(c).unwrap();
        // Previously: second half kept key at 7000 with duration 5000 ->
        // invalid, and the first half was already applied (tail lost).
        p.split_clip("main", "a", MediaTime::from_ticks(3_000), "b")
            .unwrap();
        let (first, second) = (&p.tracks.main.clips[0], &p.tracks.main.clips[1]);
        assert_eq!(
            first
                .keyframes
                .iter()
                .map(|k| k.time.as_ticks())
                .collect::<Vec<_>>(),
            vec![1_000]
        );
        assert_eq!(
            second
                .keyframes
                .iter()
                .map(|k| k.time.as_ticks())
                .collect::<Vec<_>>(),
            vec![4_000]
        );
        assert_eq!(second.time_map.speed_keys[0].time.as_ticks(), 4_000);
        assert_eq!(p.validate(), Ok(()));
    }

    #[test]
    fn failed_split_leaves_original_clip_untouched() {
        let mut p = test_project();
        p.add_clip(clip("a", "main", 0, 8_000)).unwrap();
        p.set_track_flags("main", None, Some(true), None, None)
            .unwrap();
        let err = p
            .split_clip("main", "a", MediaTime::from_ticks(3_000), "b")
            .unwrap_err();
        assert!(matches!(err, ValidationError::TrackLocked { .. }));
        assert_eq!(p.tracks.main.clips.len(), 1);
        assert_eq!(p.tracks.main.clips[0].duration.as_ticks(), 8_000);
    }

    #[test]
    fn move_clip_to_track_video_lanes() {
        let mut p = test_project();
        p.add_track("ov1", TrackKind::Overlay, "Overlay").unwrap();
        p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
        p.move_clip_to_track("main", "a", "ov1", None).unwrap();
        assert!(p.tracks.main.clips.is_empty());
        assert_eq!(p.tracks.overlay[0].clips[0].id, "a");
        assert_eq!(p.tracks.overlay[0].clips[0].track_id, "ov1");
    }

    #[test]
    fn move_clip_to_track_rejects_audio_mixing() {
        let mut p = test_project();
        p.add_track("au1", TrackKind::Audio, "Audio").unwrap();
        p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
        let err = p.move_clip_to_track("main", "a", "au1", None).unwrap_err();
        assert!(matches!(err, ValidationError::IncompatibleTrack { .. }));
        // Source lane untouched on failure.
        assert_eq!(p.tracks.main.clips.len(), 1);
    }

    #[test]
    fn full_validation_matrix() {
        // Valid baseline.
        let mut p = test_project();
        p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
        assert_eq!(p.validate(), Ok(()));

        // Bad clip name.
        let mut bad = test_project();
        let mut c = clip("a", "main", 0, 4_000);
        c.name = "  ".to_string();
        bad.tracks.main.clips.push(c);
        assert_eq!(
            bad.validate().unwrap_err(),
            ValidationError::InvalidClipName
        );

        // Bad source_in.
        let mut bad = test_project();
        let mut c = clip("a", "main", 0, 4_000);
        c.source_in = MediaTime::from_ticks(-1);
        bad.tracks.main.clips.push(c);
        assert_eq!(
            bad.validate().unwrap_err(),
            ValidationError::InvalidSourceIn
        );

        // Duplicate clip ids across lanes.
        let mut bad = test_project();
        bad.add_track("ov1", TrackKind::Overlay, "Ov").unwrap();
        bad.add_clip(clip("dup", "main", 0, 4_000)).unwrap();
        bad.add_clip(clip("dup", "ov1", 0, 4_000)).unwrap();
        assert!(matches!(
            bad.validate().unwrap_err(),
            ValidationError::DuplicateId { .. }
        ));

        // Overlap.
        let mut bad = test_project();
        bad.tracks.main.clips.push(clip("a", "main", 0, 4_000));
        bad.tracks.main.clips.push(clip("b", "main", 2_000, 4_000));
        assert!(matches!(
            bad.validate().unwrap_err(),
            ValidationError::OverlapsExistingClip { .. }
        ));

        // Bad keyframe value.
        let mut bad = test_project();
        let mut c = clip("a", "main", 0, 4_000);
        c.keyframes.push(crate::motion::Keyframe {
            id: "k".to_string(),
            prop: crate::motion::AnimProp::Opacity,
            time: MediaTime::from_ticks(0),
            value: 5.0,
            easing: crate::motion::Easing::Linear,
        });
        bad.tracks.main.clips.push(c);
        assert_eq!(
            bad.validate().unwrap_err(),
            ValidationError::InvalidKeyframe
        );

        // Bad effect amount.
        let mut bad = test_project();
        let mut c = clip("a", "main", 0, 4_000);
        c.effects.push(crate::effects::Effect {
            id: "e".to_string(),
            effect_type: crate::effects::EffectType::Blur,
            amount: 999.0,
            opacity: None,
            mask: None,
            params: None,
        });
        bad.tracks.main.clips.push(c);
        assert_eq!(bad.validate().unwrap_err(), ValidationError::InvalidEffect);

        // Bad caption range.
        let mut bad = test_project();
        bad.captions.push(crate::captions::CaptionCue {
            id: "c".to_string(),
            start: MediaTime::from_ticks(10),
            end: MediaTime::from_ticks(5),
            text: "x".to_string(),
        });
        assert_eq!(bad.validate().unwrap_err(), ValidationError::InvalidCaption);

        // Bad background.
        let mut bad = test_project();
        bad.background = Some(Background::Color("red".to_string()));
        assert_eq!(
            bad.validate().unwrap_err(),
            ValidationError::InvalidBackground
        );

        // Bad fps / canvas / project id.
        let mut bad = test_project();
        // NOTE: FrameRate::new(0,0) falls back to 30fps by design, so force
        // a raw zero struct to exercise the validator.
        bad.fps = FrameRate {
            numerator: 0,
            denominator: 1,
        };
        assert_eq!(bad.validate().unwrap_err(), ValidationError::InvalidFps);

        let mut bad = test_project();
        bad.width = 0;
        assert_eq!(
            bad.validate().unwrap_err(),
            ValidationError::InvalidCanvasSize
        );

        let mut bad = test_project();
        bad.id = "  ".to_string();
        assert_eq!(
            bad.validate().unwrap_err(),
            ValidationError::InvalidProjectId
        );

        // Duplicate track ids.
        let mut bad = test_project();
        bad.add_track("ov1", TrackKind::Overlay, "Ov").unwrap();
        bad.tracks
            .audio
            .push(Track::new("ov1", TrackKind::Audio, "Au"));
        assert!(matches!(
            bad.validate().unwrap_err(),
            ValidationError::DuplicateId { .. }
        ));
    }

    #[test]
    fn rejects_duplicate_track_ids_on_add() {
        let mut p = test_project();
        p.add_track("ov1", TrackKind::Overlay, "Ov").unwrap();
        assert!(matches!(
            p.add_track("ov1", TrackKind::Overlay, "Dup").unwrap_err(),
            ValidationError::DuplicateId { .. }
        ));
    }

    #[test]
    fn split_duplicate_second_id_is_duplicate_error() {
        let mut p = test_project();
        p.add_clip(clip("a", "main", 0, 8_000)).unwrap();
        let err = p
            .split_clip("main", "a", MediaTime::from_ticks(3_000), "a")
            .unwrap_err();
        assert!(matches!(err, ValidationError::DuplicateId { .. }));
    }

    #[test]
    fn locked_tracks_reject_clip_mutations() {
        let mut p = test_project();
        p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
        p.set_track_flags("main", None, Some(true), None, None)
            .unwrap();
        assert!(matches!(
            p.add_clip(clip("b", "main", 8_000, 4_000)).unwrap_err(),
            ValidationError::TrackLocked { .. }
        ));
        assert!(matches!(
            p.move_clip("main", "a", MediaTime::from_ticks(8_000))
                .unwrap_err(),
            ValidationError::TrackLocked { .. }
        ));
        assert!(matches!(
            p.trim_clip_end("main", "a", MediaTime::from_ticks(2_000))
                .unwrap_err(),
            ValidationError::TrackLocked { .. }
        ));
        assert!(matches!(
            p.split_clip("main", "a", MediaTime::from_ticks(2_000), "b")
                .unwrap_err(),
            ValidationError::TrackLocked { .. }
        ));
        assert!(matches!(
            p.remove_clip("main", "a").unwrap_err(),
            ValidationError::TrackLocked { .. }
        ));
        // The failed mutations left the lane untouched.
        assert_eq!(p.tracks.main.clips.len(), 1);
        // Unlocking restores editing.
        p.set_track_flags("main", None, Some(false), None, None)
            .unwrap();
        p.move_clip("main", "a", MediaTime::from_ticks(8_000))
            .unwrap();
    }

    #[test]
    fn track_crud_rename_reorder_flags() {
        let mut p = test_project();
        p.add_track("ov1", TrackKind::Overlay, "One").unwrap();
        p.add_track("ov2", TrackKind::Overlay, "Two").unwrap();
        p.rename_track("ov1", "Uno").unwrap();
        assert_eq!(p.tracks.overlay[0].name, "Uno");
        assert_eq!(
            p.rename_track("ov1", "  ").unwrap_err(),
            ValidationError::EmptyTrackName
        );
        p.move_track("ov1", 1).unwrap();
        assert_eq!(p.tracks.overlay[0].id, "ov2");
        assert_eq!(p.tracks.overlay[1].id, "ov1");
        p.set_track_flags("ov1", Some(true), Some(true), Some(false), Some(true))
            .unwrap();
        let ov1 = &p.tracks.overlay[1];
        assert!(ov1.muted && ov1.locked && !ov1.visible && ov1.solo);
        assert_eq!(
            p.remove_track("main").unwrap_err(),
            ValidationError::InvalidTrack
        );
        p.remove_track("ov2").unwrap();
        assert_eq!(p.tracks.overlay.len(), 1);
        // Locked lanes refuse removal (clips would be destroyed).
        assert!(matches!(
            p.remove_track("ov1").unwrap_err(),
            ValidationError::TrackLocked { .. }
        ));
        p.set_track_flags("ov1", None, Some(false), None, None)
            .unwrap();
        p.remove_track("ov1").unwrap();
        assert!(p.tracks.overlay.is_empty());
    }

    #[test]
    fn validate_accepts_track_flag_states() {
        let mut p = test_project();
        p.add_track("au1", TrackKind::Audio, "Audio").unwrap();
        p.set_track_flags("au1", Some(true), None, None, Some(true))
            .unwrap();
        assert_eq!(p.validate(), Ok(()));
    }

    #[test]
    fn marker_crud_and_validation() {
        let mut p = test_project();
        p.add_marker("m1", MediaTime::from_ticks(4_000), Some("Intro"))
            .unwrap();
        p.add_marker("m2", MediaTime::from_ticks(8_000), None::<String>)
            .unwrap();
        assert_eq!(p.markers[1].name, "Marker 2");
        assert_eq!(p.validate(), Ok(()));
        assert!(matches!(
            p.add_marker("m1", MediaTime::ZERO, None::<String>)
                .unwrap_err(),
            ValidationError::DuplicateId { .. }
        ));
        assert_eq!(
            p.add_marker("m3", MediaTime::from_ticks(-1), None::<String>)
                .unwrap_err(),
            ValidationError::InvalidMarker
        );
        p.rename_marker("m1", "Start").unwrap();
        assert_eq!(p.markers[0].name, "Start");
        assert_eq!(
            p.rename_marker("m1", "  ").unwrap_err(),
            ValidationError::InvalidMarker
        );
        // A rejected rename must not leave the marker with the bad name.
        assert_eq!(p.markers[0].name, "Start");
        assert_eq!(
            p.rename_marker("ghost", "x").unwrap_err(),
            ValidationError::InvalidMarker
        );
        p.remove_marker("m1").unwrap();
        assert_eq!(p.markers.len(), 1);
        assert_eq!(
            p.remove_marker("ghost").unwrap_err(),
            ValidationError::InvalidMarker
        );
    }

    fn ripple_lane() -> Project {
        let mut p = test_project();
        p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
        p.add_clip(clip("b", "main", 8_000, 4_000)).unwrap();
        p.add_clip(clip("c", "main", 16_000, 4_000)).unwrap();
        p
    }

    #[test]
    fn ripple_delete_closes_the_gap() {
        let mut p = ripple_lane();
        p.ripple_delete("main", "a").unwrap();
        let starts: Vec<i64> = p
            .tracks
            .main
            .clips
            .iter()
            .map(|c| c.start.as_ticks())
            .collect();
        assert_eq!(starts, vec![4_000, 12_000]);
        // Boundary: deleting the last clip shifts nothing.
        p.ripple_delete("main", "c").unwrap();
        assert_eq!(p.tracks.main.clips.len(), 1);
        assert_eq!(p.validate(), Ok(()));
    }

    #[test]
    fn ripple_trims_shift_downstream() {
        let mut p = ripple_lane();
        // Extend b's end to 14_000: c shifts right by 2_000.
        p.ripple_trim_end("main", "b", MediaTime::from_ticks(14_000))
            .unwrap();
        let starts: Vec<i64> = p
            .tracks
            .main
            .clips
            .iter()
            .map(|c| c.start.as_ticks())
            .collect();
        assert_eq!(starts, vec![0, 8_000, 18_000]);
        assert_eq!(p.tracks.main.clips[1].duration.as_ticks(), 6_000);
        // Shorten a's head to 2_000: timeline start stays, source shifts,
        // downstream pulls left.
        p.ripple_trim_start("main", "a", MediaTime::from_ticks(2_000))
            .unwrap();
        let a = &p.tracks.main.clips[0];
        assert_eq!(
            (
                a.start.as_ticks(),
                a.duration.as_ticks(),
                a.source_in.as_ticks()
            ),
            (0, 2_000, 2_000)
        );
        let starts: Vec<i64> = p
            .tracks
            .main
            .clips
            .iter()
            .map(|c| c.start.as_ticks())
            .collect();
        // Uniform ripple: every downstream clip pulls left by exactly the
        // 2_000 trim delta (b 8_000→6_000, c 18_000→16_000).
        assert_eq!(starts, vec![0, 6_000, 16_000]);
        assert_eq!(p.validate(), Ok(()));
        // Zero-duration trims are rejected.
        assert_eq!(
            p.ripple_trim_end("main", "b", MediaTime::from_ticks(6_000))
                .unwrap_err(),
            ValidationError::NonPositiveDuration
        );
    }

    #[test]
    fn roll_moves_the_shared_boundary() {
        let mut p = ripple_lane();
        // Give b source headroom first: leftward rolls consume right source.
        p.slip_clip("main", "b", 4_000).unwrap();
        // a is [0,4000), b starts at 8000: roll the boundary to 6000.
        p.roll_edit("main", "a", MediaTime::from_ticks(6_000))
            .unwrap();
        let (a, b) = (&p.tracks.main.clips[0], &p.tracks.main.clips[1]);
        assert_eq!((a.start.as_ticks(), a.duration.as_ticks()), (0, 6_000));
        assert_eq!((b.start.as_ticks(), b.duration.as_ticks()), (6_000, 6_000));
        assert_eq!(b.source_in.as_ticks(), 2_000);
        // Outer bounds preserved: c untouched, lane still valid.
        assert_eq!(p.tracks.main.clips[2].start.as_ticks(), 16_000);
        assert_eq!(p.validate(), Ok(()));
        // Collapsing either side is rejected.
        assert_eq!(
            p.roll_edit("main", "a", MediaTime::from_ticks(0))
                .unwrap_err(),
            ValidationError::NonPositiveDuration
        );
        assert_eq!(
            p.roll_edit("main", "a", MediaTime::from_ticks(12_000))
                .unwrap_err(),
            ValidationError::NonPositiveDuration
        );
        // No following clip: clear error, nothing applied.
        assert!(matches!(
            p.roll_edit("main", "c", MediaTime::from_ticks(18_000))
                .unwrap_err(),
            ValidationError::ClipNotFound { .. }
        ));
    }

    #[test]
    fn slip_shifts_source_only() {
        let mut p = ripple_lane();
        p.slip_clip("main", "b", 1_000).unwrap();
        let b = &p.tracks.main.clips[1];
        assert_eq!((b.start.as_ticks(), b.duration.as_ticks()), (8_000, 4_000));
        assert_eq!(b.source_in.as_ticks(), 1_000);
        assert_eq!(p.validate(), Ok(()));
        assert_eq!(
            p.slip_clip("main", "b", -2_000).unwrap_err(),
            ValidationError::InvalidSourceIn
        );
        // Timeline untouched by the failed slip.
        assert_eq!(p.tracks.main.clips[1].source_in.as_ticks(), 1_000);
    }

    #[test]
    fn slide_compensates_neighbors() {
        let mut p = Project::new("p1", "Slide", 1920, 1080, FrameRate::fps30(), "main").unwrap();
        p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
        p.add_clip(clip("b", "main", 4_000, 4_000)).unwrap();
        p.add_clip(clip("c", "main", 8_000, 4_000)).unwrap();
        p.slide_clip("main", "b", 1_000).unwrap();
        let (a, b, c) = (
            &p.tracks.main.clips[0],
            &p.tracks.main.clips[1],
            &p.tracks.main.clips[2],
        );
        assert_eq!((a.start.as_ticks(), a.duration.as_ticks()), (0, 5_000));
        assert_eq!(
            (
                b.start.as_ticks(),
                b.duration.as_ticks(),
                b.source_in.as_ticks()
            ),
            (5_000, 4_000, 1_000)
        );
        assert_eq!(
            (
                c.start.as_ticks(),
                c.duration.as_ticks(),
                c.source_in.as_ticks()
            ),
            (9_000, 3_000, 1_000)
        );
        assert_eq!(p.validate(), Ok(()));
        // Gaps make compensation ambiguous: rejected.
        let mut gapped = ripple_lane();
        assert!(matches!(
            gapped.slide_clip("main", "b", 500).unwrap_err(),
            ValidationError::ClipNotFound { .. }
        ));
        // Collapsing a neighbor is rejected.
        assert_eq!(
            p.slide_clip("main", "b", 3_000).unwrap_err(),
            ValidationError::NonPositiveDuration
        );
    }

    #[test]
    fn advanced_ops_respect_locks() {
        let mut p = ripple_lane();
        p.set_track_flags("main", None, Some(true), None, None)
            .unwrap();
        assert!(matches!(
            p.ripple_delete("main", "a").unwrap_err(),
            ValidationError::TrackLocked { .. }
        ));
        assert!(matches!(
            p.slip_clip("main", "a", 100).unwrap_err(),
            ValidationError::TrackLocked { .. }
        ));
        assert!(matches!(
            p.roll_edit("main", "a", MediaTime::from_ticks(2_000))
                .unwrap_err(),
            ValidationError::TrackLocked { .. }
        ));
    }

    #[test]
    fn mission25_advanced_kinds_validate_in_docs() {
        use crate::advanced::{
            AdjustmentContent, CompoundChild, CompoundContent, MotionTrack, MulticamAngle,
            MulticamContent, TrackSample, TrackSource,
        };
        use crate::effects::{Effect, EffectType};

        let mut p = test_project();
        let main_id = p.tracks.main.id.clone();
        // Compound container with two nested leaves.
        let mut nest = clip("nest", &main_id, 0, 8_000);
        nest.source_in = MediaTime::ZERO;
        nest.compound = Some(CompoundContent {
            clips: vec![
                CompoundChild {
                    id: "n1".to_string(),
                    name: "n1".to_string(),
                    start: MediaTime::ZERO,
                    duration: MediaTime::from_ticks(4_000),
                    source_in: MediaTime::ZERO,
                    speed: 1.0,
                    volume: 1.0,
                    asset_id: None,
                },
                CompoundChild {
                    id: "n2".to_string(),
                    name: "n2".to_string(),
                    start: MediaTime::from_ticks(4_000),
                    duration: MediaTime::from_ticks(4_000),
                    source_in: MediaTime::ZERO,
                    speed: 1.0,
                    volume: 1.0,
                    asset_id: None,
                },
            ],
        });
        p.tracks.main.add_clip(nest).unwrap();
        assert_eq!(p.validate(), Ok(()));
        // Render fields on the container are rejected.
        let mut bad = clip("bad", &main_id, 8_000, 4_000);
        bad.compound = Some(CompoundContent {
            clips: vec![CompoundChild {
                id: "k".to_string(),
                name: "k".to_string(),
                start: MediaTime::ZERO,
                duration: MediaTime::from_ticks(4_000),
                source_in: MediaTime::ZERO,
                speed: 1.0,
                volume: 1.0,
                asset_id: None,
            }],
        });
        bad.asset_id = Some("poster".to_string());
        assert!(matches!(
            p.tracks.main.add_clip(bad).unwrap_err(),
            ValidationError::InvalidCompound { .. }
        ));
        // Adjustment grade stack.
        let mut grade = clip("grade", &main_id, 8_000, 4_000);
        grade.adjustment = Some(AdjustmentContent {
            effects: vec![Effect {
                id: "e1".to_string(),
                effect_type: EffectType::Blur,
                amount: 4.0,
                opacity: None,
                mask: None,
                params: None,
            }],
            strength: Some(0.5),
        });
        p.tracks.main.add_clip(grade).unwrap();
        assert_eq!(p.validate(), Ok(()));
        // Multicam pair with an active angle.
        let mut mc = clip("mc", &main_id, 12_000, 4_000);
        mc.multicam = Some(MulticamContent {
            angles: vec![
                MulticamAngle {
                    id: "cam-a".to_string(),
                    name: "Cam A".to_string(),
                    asset_id: Some("asset-a".to_string()),
                    source_in: MediaTime::ZERO,
                },
                MulticamAngle {
                    id: "cam-b".to_string(),
                    name: "Cam B".to_string(),
                    asset_id: Some("asset-b".to_string()),
                    source_in: MediaTime::from_ticks(1_000),
                },
            ],
            active_angle_id: "cam-b".to_string(),
        });
        p.tracks.main.add_clip(mc).unwrap();
        assert_eq!(p.validate(), Ok(()));
        // Tracked leaf.
        let mut tracked = clip("tracked", &main_id, 16_000, 4_000);
        tracked.tracking = Some(MotionTrack {
            id: "trk".to_string(),
            name: "Face".to_string(),
            samples: vec![TrackSample {
                time: MediaTime::from_ticks(1_000),
                x: 12.0,
                y: -4.0,
            }],
            source: TrackSource::Manual,
        });
        p.tracks.main.add_clip(tracked).unwrap();
        assert_eq!(p.validate(), Ok(()));
        // Exclusivity across kinds is rejected.
        let mut both = clip("both", &main_id, 20_000, 4_000);
        both.compound = Some(CompoundContent { clips: vec![] });
        both.multicam = Some(MulticamContent {
            angles: vec![],
            active_angle_id: String::new(),
        });
        assert!(matches!(
            p.tracks.main.add_clip(both).unwrap_err(),
            ValidationError::InvalidCompound { .. }
        ));
    }

    #[test]
    fn keyframe_commands_add_move_delete_and_easing() {
        let mut c = clip("k", "main", 0, 120_000);
        let key = Keyframe {
            id: "kf1".to_string(),
            prop: AnimProp::Opacity,
            time: MediaTime::from_ticks(60_000),
            value: 0.5,
            easing: Easing::Linear,
        };
        c.add_keyframe(key.clone()).unwrap();
        // Duplicate id + out-of-range value are rejected.
        assert!(c.add_keyframe(key).is_err());
        let mut bad = Keyframe {
            id: "kf2".to_string(),
            prop: AnimProp::Opacity,
            time: MediaTime::from_ticks(10),
            value: 2.0,
            easing: Easing::Linear,
        };
        assert!(matches!(
            c.add_keyframe(bad.clone()),
            Err(ValidationError::InvalidKeyframe)
        ));
        // Bezier x outside 0..=1 rejected; valid Bezier accepted.
        bad.value = 0.5;
        bad.easing = Easing::Bezier {
            x1: 1.5,
            y1: 0.0,
            x2: 0.5,
            y2: 1.0,
        };
        assert!(c.add_keyframe(bad).is_err());
        assert_eq!(
            c.keyframe_index_at(AnimProp::Opacity, MediaTime::from_ticks(60_000)),
            Some(0)
        );
        c.set_keyframe_easing(
            "kf1",
            Easing::Bezier {
                x1: 0.42,
                y1: 0.0,
                x2: 0.58,
                y2: 1.0,
            },
        )
        .unwrap();
        c.move_keyframe("kf1", MediaTime::from_ticks(30_000), 0.25)
            .unwrap();
        assert_eq!(c.keyframes[0].time.as_ticks(), 30_000);
        assert!((c.keyframes[0].value - 0.25).abs() < f32::EPSILON);
        assert!(
            c.move_keyframe("kf1", MediaTime::from_ticks(999_999), 0.5)
                .is_err()
        );
        c.delete_keyframe("kf1").unwrap();
        assert!(c.keyframes.is_empty());
        assert!(c.delete_keyframe("kf1").is_err());
    }

    #[test]
    fn link_groups_and_color_labels() {
        let mut p = test_project();
        let main_id = p.tracks.main.id.clone();
        let audio = Track::new("aud", TrackKind::Audio, "Audio 1");
        let audio_id = audio.id.clone();
        p.tracks.audio.push(audio);
        p.tracks
            .main
            .add_clip(clip("v1", &main_id, 0, 120_000))
            .unwrap();
        p.tracks.audio[0]
            .add_clip(clip("a1", &audio_id, 60_000, 120_000))
            .unwrap();
        // Unlinked by default: no members, zero offset.
        assert!(p.linked_clips(&main_id, "v1").is_empty());
        assert_eq!(p.link_sync_offset_ticks(&main_id, "v1"), 0);
        p.set_clip_link_group(&main_id, "v1", Some("g1".to_string()))
            .unwrap();
        p.set_clip_link_group(&audio_id, "a1", Some("g1".to_string()))
            .unwrap();
        assert_eq!(p.linked_clips(&main_id, "v1").len(), 2);
        assert_eq!(p.link_sync_offset_ticks(&audio_id, "a1"), 60_000);
        assert_eq!(p.link_sync_offset_ticks(&main_id, "v1"), 0);
        assert!(
            p.set_clip_link_group(&main_id, "v1", Some(" ".to_string()))
                .is_err()
        );
        p.set_clip_link_group(&main_id, "v1", None).unwrap();
        assert_eq!(p.linked_clips(&audio_id, "a1").len(), 1);
        // Color labels: known set only.
        p.set_clip_color_label(&main_id, "v1", Some("blue".to_string()))
            .unwrap();
        assert!(matches!(
            p.set_clip_color_label(&main_id, "v1", Some("neon".to_string())),
            Err(ValidationError::InvalidColorLabel)
        ));
        assert_eq!(p.validate(), Ok(()));
    }

    #[test]
    fn marker_next_prev_navigation() {
        let mut p = test_project();
        p.add_marker("m2", MediaTime::from_ticks(200_000), Some("B"))
            .unwrap();
        p.add_marker("m1", MediaTime::from_ticks(100_000), Some("A"))
            .unwrap();
        p.add_marker("m3", MediaTime::from_ticks(300_000), Some("C"))
            .unwrap();
        let at = |t: i64| MediaTime::from_ticks(t);
        assert_eq!(p.next_marker(at(0)).map(|m| m.id.as_str()), Some("m1"));
        assert_eq!(
            p.next_marker(at(100_000)).map(|m| m.id.as_str()),
            Some("m2")
        );
        assert!(p.next_marker(at(300_000)).is_none());
        assert_eq!(
            p.prev_marker(at(300_000)).map(|m| m.id.as_str()),
            Some("m2")
        );
        assert!(p.prev_marker(at(100_000)).is_none());
    }
}
