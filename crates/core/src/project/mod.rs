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

mod ops;
#[cfg(test)]
mod tests;
mod validation;

pub use validation::*;

use crate::advanced::{
    AdjustmentContent, CompoundContent, MotionTrack, MulticamContent, validate_adjustment,
    validate_compound, validate_multicam, validate_tracking,
};
use crate::captions::CaptionCue;
use crate::effects::Effect;
use crate::motion::{ClipTimeMap, ClipTransform, Easing, Keyframe};
use crate::text::{CaptionStyle, TextStyle, validate_text_style};
use crate::time::{FrameRate, MediaTime};
use crate::transitions::ClipTransition;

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
