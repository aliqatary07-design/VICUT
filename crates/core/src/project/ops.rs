use super::*;
use crate::motion::AnimProp;
use crate::transitions::{
    TransitionDirection, TransitionPlacementKind, TransitionType, move_transition_at,
    place_transition, shift_transitions_after, validate_transition_fields,
};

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

impl Clip {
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
}
