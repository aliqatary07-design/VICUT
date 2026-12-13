use super::*;
use crate::text::validate_caption_style;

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

impl Project {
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
