use super::*;

impl EditorState {
    /// Append a new overlay (video) lane. Journaled (undoable).
    pub fn add_overlay_track(&mut self) -> Result<String, String> {
        self.add_track_of_kind(vicut_core::TrackKind::Overlay, "Video")
    }

    /// Append a new audio lane. Journaled (undoable).
    pub fn add_audio_track(&mut self) -> Result<String, String> {
        self.add_track_of_kind(vicut_core::TrackKind::Audio, "Audio")
    }

    fn add_track_of_kind(
        &mut self,
        kind: vicut_core::TrackKind,
        label: &str,
    ) -> Result<String, String> {
        let id = self.next_id("track");
        let count = match kind {
            vicut_core::TrackKind::Overlay => self.project.tracks.overlay.len(),
            vicut_core::TrackKind::Audio => self.project.tracks.audio.len(),
            vicut_core::TrackKind::Main => 0,
        };
        let name = format!("{label} {}", count + 1);
        let saved_future = self.checkpoint();
        match self.project.add_track(id.clone(), kind, name) {
            Ok(()) => {
                self.dirty = true;
                self.status = format!("Added {label} track {id}.");
                Ok(id)
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Remove a lane and its clips. The main track is structural and refuses;
    /// core also refuses locked lanes and drops the lane's transitions.
    /// Selection entries pointing at removed clips are pruned, and the
    /// track's sidecar extras go with it. Journaled (undoable).
    pub fn remove_track(&mut self, track_id: &str) -> Result<(), String> {
        if track_id == self.project.tracks.main.id {
            return Err("the main track cannot be removed".to_string());
        }
        let removed_clip_ids: Vec<String> = self
            .project
            .tracks
            .find_track(track_id)
            .map(|track| track.clips.iter().map(|c| c.id.clone()).collect())
            .unwrap_or_default();
        let saved_future = self.checkpoint();
        match self.project.remove_track(track_id) {
            Ok(()) => {
                self.extras.drop_track(track_id);
                self.timeline
                    .selection
                    .retain(|id| !removed_clip_ids.contains(id));
                self.dirty = true;
                self.status = format!("Removed track {track_id}.");
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    // -- link groups / trim modes / markers / tracks ---------------------------

    pub fn link_selected_clips(&mut self) -> Result<(), String> {
        let refs = self.selected_clip_refs();
        if refs.len() < 2 {
            return Err("select at least two clips to link".to_string());
        }
        let group = self.next_id("link");
        let saved_future = self.checkpoint();
        for (track, clip) in &refs {
            if let Err(err) = self
                .project
                .set_clip_link_group(track, clip, Some(group.clone()))
            {
                self.rollback(saved_future);
                return Err(Self::validation_message(err));
            }
        }
        self.dirty = true;
        self.status = format!("Linked {} clips.", refs.len());
        self.bump_rev();
        Ok(())
    }

    pub fn unlink_selected_clips(&mut self) -> Result<(), String> {
        let linked: Vec<(String, String)> = self
            .selected_clip_refs()
            .into_iter()
            .filter(|(track, clip)| {
                self.clip_ref(track, clip)
                    .is_some_and(|c| c.link_group_id.is_some())
            })
            .collect();
        if linked.is_empty() {
            return Err("selection is not linked".to_string());
        }
        let saved_future = self.checkpoint();
        for (track, clip) in &linked {
            if let Err(err) = self.project.set_clip_link_group(track, clip, None) {
                self.rollback(saved_future);
                return Err(Self::validation_message(err));
            }
        }
        self.dirty = true;
        self.status = format!("Unlinked {} clips.", linked.len());
        self.bump_rev();
        Ok(())
    }

    /// Project-level op with one checkpoint (trim modes, track moves):
    /// apply on a trial clone first so a refusal never journals.
    fn mutate_project_op(
        &mut self,
        status: &str,
        apply: impl FnOnce(&mut Project) -> Result<(), vicut_core::ValidationError>,
    ) -> Result<(), String> {
        let mut trial = self.project.clone();
        apply(&mut trial).map_err(Self::validation_message)?;
        trial.validate().map_err(Self::validation_message)?;
        let _saved_future = self.checkpoint();
        self.project = trial;
        self.dirty = true;
        self.status = status.to_string();
        self.bump_rev();
        Ok(())
    }

    pub fn ripple_trim_clip_start(
        &mut self,
        track: &str,
        clip: &str,
        new_start_ticks: i64,
    ) -> Result<(), String> {
        self.mutate_project_op("Ripple trim updated.", |p| {
            p.ripple_trim_start(track, clip, MediaTime::from_ticks(new_start_ticks))
        })
    }

    pub fn ripple_trim_clip_end(
        &mut self,
        track: &str,
        clip: &str,
        new_end_ticks: i64,
    ) -> Result<(), String> {
        self.mutate_project_op("Ripple trim updated.", |p| {
            p.ripple_trim_end(track, clip, MediaTime::from_ticks(new_end_ticks))
        })
    }

    pub fn roll_edit_at(
        &mut self,
        track: &str,
        left_clip: &str,
        boundary_ticks: i64,
    ) -> Result<(), String> {
        self.mutate_project_op("Roll edit updated.", |p| {
            p.roll_edit(track, left_clip, MediaTime::from_ticks(boundary_ticks))
        })
    }

    pub fn slip_clip_by(
        &mut self,
        track: &str,
        clip: &str,
        delta_ticks: i64,
    ) -> Result<(), String> {
        self.mutate_project_op("Slip updated.", |p| p.slip_clip(track, clip, delta_ticks))
    }

    pub fn slide_clip_by(
        &mut self,
        track: &str,
        clip: &str,
        delta_ticks: i64,
    ) -> Result<(), String> {
        self.mutate_project_op("Slide updated.", |p| p.slide_clip(track, clip, delta_ticks))
    }

    pub fn ripple_delete_clip(&mut self, track: &str, clip: &str) -> Result<(), String> {
        self.mutate_project_op("Ripple deleted clip.", |p| p.ripple_delete(track, clip))
    }

    pub fn move_track_by(&mut self, track: &str, direction: i32) -> Result<(), String> {
        self.mutate_project_op("Track moved.", |p| p.move_track(track, direction))
    }

    pub fn go_to_next_marker(&mut self) {
        match self
            .project
            .next_marker(MediaTime::from_ticks(self.timeline.playhead_ticks))
        {
            Some(marker) => {
                let (ticks, name) = (marker.time.as_ticks(), marker.name.clone());
                self.seek(ticks);
                self.status = format!("Marker: {name}");
            }
            None => self.status = "No later marker.".to_string(),
        }
    }

    pub fn go_to_prev_marker(&mut self) {
        match self
            .project
            .prev_marker(MediaTime::from_ticks(self.timeline.playhead_ticks))
        {
            Some(marker) => {
                let (ticks, name) = (marker.time.as_ticks(), marker.name.clone());
                self.seek(ticks);
                self.status = format!("Marker: {name}");
            }
            None => self.status = "No earlier marker.".to_string(),
        }
    }

    /// Place the asset on the timeline: picture lanes for video/stills,
    /// audio lanes for audio (creating one when needed), at the lane end.
    pub fn add_clip_for_asset(&mut self, asset_id: &str) -> Result<String, String> {
        self.place_asset_clip(asset_id, None, None)
    }

    /// Place the asset on a specific `track_id` at `start_ticks`. Rejects
    /// incompatible track kinds, locked tracks, and overlaps without journaling.
    pub fn add_clip_for_asset_at(
        &mut self,
        asset_id: &str,
        track_id: &str,
        start_ticks: i64,
    ) -> Result<String, String> {
        self.place_asset_clip(asset_id, Some(track_id), Some(start_ticks))
    }

    fn place_asset_clip(
        &mut self,
        asset_id: &str,
        target_track_id: Option<&str>,
        start_ticks: Option<i64>,
    ) -> Result<String, String> {
        let asset = self
            .asset(asset_id)
            .ok_or_else(|| format!("unknown asset: {asset_id}"))?
            .clone();
        let track_id = if let Some(tid) = target_track_id {
            let track = self
                .project
                .tracks
                .find_track(tid)
                .ok_or_else(|| format!("unknown track: {tid}"))?;
            let compatible = match asset.kind {
                MediaKind::Audio => track.kind == TrackKind::Audio,
                MediaKind::Video | MediaKind::Image => track.kind != TrackKind::Audio,
            };
            if !compatible {
                return Err(format!(
                    "{} cannot be placed on {}.",
                    asset.name, track.name
                ));
            }
            tid.to_string()
        } else {
            match asset.kind {
                MediaKind::Video | MediaKind::Image => self.project.tracks.main.id.clone(),
                MediaKind::Audio => self
                    .project
                    .tracks
                    .audio
                    .first()
                    .map(|t| t.id.clone())
                    .unwrap_or_default(),
            }
        };
        let saved_future = self.checkpoint();
        // Both fallible steps run inside one outcome so any failure rolls
        // the checkpoint back (past AND redo stack), never journaling a
        // phantom entry for an edit that did not happen.
        let outcome = (|| -> Result<String, String> {
            let track_id = if track_id.is_empty() {
                let id = self.next_id("track");
                self.project
                    .add_track(id.clone(), TrackKind::Audio, "Audio")
                    .map_err(Self::validation_message)?;
                id
            } else {
                track_id
            };
            let start = match start_ticks {
                Some(t) => t.max(0),
                None => self
                    .project
                    .tracks
                    .find_track(&track_id)
                    .map(|t| t.duration().as_ticks())
                    .unwrap_or(0),
            };
            let clip_id = self.next_id("clip");
            let clip = vicut_core::Clip {
                id: clip_id.clone(),
                track_id,
                name: asset.name.clone(),
                start: MediaTime::from_ticks(start),
                duration: MediaTime::from_ticks(asset.placement_duration()),
                source_in: MediaTime::ZERO,
                speed: 1.0,
                volume: 1.0,
                fade_in: MediaTime::ZERO,
                fade_out: MediaTime::ZERO,
                asset_id: Some(asset.id.clone()),
                keyframes: Vec::new(),
                effects: Vec::new(),
                transform: vicut_core::ClipTransform::default(),
                time_map: vicut_core::ClipTimeMap::default(),
                text: None,
                compound: None,
                adjustment: None,
                tracking: None,
                multicam: None,
                link_group_id: None,
                color_label: None,
            };
            // add_clip validates (overlap can only happen on corrupt lanes or occupied drops).
            self.project
                .add_clip(clip)
                .map_err(Self::validation_message)?;
            Ok(clip_id)
        })();
        match outcome {
            Ok(clip_id) => {
                self.timeline.select(&clip_id);
                self.dirty = true;
                self.status = format!("Placed {} on the timeline.", asset.name);
                Ok(clip_id)
            }
            Err(message) => {
                self.rollback(saved_future);
                Err(message)
            }
        }
    }

    pub fn split_clip_at(
        &mut self,
        track_id: &str,
        clip_id: &str,
        at_ticks: i64,
    ) -> Result<String, String> {
        let second_id = self.next_id("clip");
        let saved_future = self.checkpoint();
        match self.project.split_clip(
            track_id,
            clip_id,
            MediaTime::from_ticks(at_ticks),
            second_id.clone(),
        ) {
            Ok(()) => {
                // Both halves inherit web-only payloads (e.g. audioFx).
                self.extras.fork_clip(clip_id, &second_id);
                self.timeline.select(&second_id);
                self.dirty = true;
                self.status = "Split clip.".to_string();
                Ok(second_id)
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Razor at the playhead. A selected clip that crosses the playhead
    /// wins; otherwise the top clip under it is split (main → overlay →
    /// audio), so `S`/`B` behave like every NLE. One checkpoint either way.
    pub fn split_at_playhead(&mut self) -> Result<(), String> {
        let at = self.timeline.playhead_ticks;
        if !self.timeline.selection.is_empty() {
            let mut target = None;
            for clip_id in self.timeline.selection.clone() {
                if let Some((track_id, start, end)) = self.clip_location(&clip_id)
                    && at > start
                    && at < end
                {
                    target = Some((track_id, clip_id));
                    break;
                }
            }
            let Some((track_id, clip_id)) = target else {
                return Err("selected clip does not cross the playhead".to_string());
            };
            self.split_clip_at(&track_id, &clip_id, at)?;
            return Ok(());
        }
        match self.find_clip_at_playhead() {
            Some((track_id, clip_id)) => {
                self.split_clip_at(&track_id, &clip_id, at)?;
                Ok(())
            }
            None => Err("no clip under the playhead".to_string()),
        }
    }

    /// Host lane plus timeline bounds for a clip id, in deterministic
    /// paint order (main → overlays → audio lanes).
    pub(super) fn clip_location(&self, clip_id: &str) -> Option<(String, i64, i64)> {
        [&self.project.tracks.main]
            .into_iter()
            .chain(self.project.tracks.overlay.iter())
            .chain(self.project.tracks.audio.iter())
            .find_map(|track| {
                track
                    .clips
                    .iter()
                    .find(|clip| clip.id == clip_id)
                    .map(|clip| {
                        (
                            track.id.clone(),
                            clip.start.as_ticks(),
                            clip.end().as_ticks(),
                        )
                    })
            })
    }

    /// Sidecar ids of a compound clip's children, collected before the
    /// core removes the parent so their payloads can be dropped too.
    fn nested_compound_children(&self, track_id: &str, clip_id: &str) -> Vec<String> {
        self.project
            .tracks
            .find_track(track_id)
            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
            .and_then(|clip| clip.compound.as_ref())
            .map(|compound| {
                compound
                    .clips
                    .iter()
                    .map(|child| child.id.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn find_clip_at_playhead(&self) -> Option<(String, String)> {
        let at = MediaTime::from_ticks(self.timeline.playhead_ticks);
        for track in [&self.project.tracks.main]
            .into_iter()
            .chain(self.project.tracks.overlay.iter())
            .chain(self.project.tracks.audio.iter())
        {
            if let Some(clip) = track
                .clips
                .iter()
                .find(|c| at.as_ticks() >= c.start.as_ticks() && at.as_ticks() < c.end().as_ticks())
            {
                return Some((track.id.clone(), clip.id.clone()));
            }
        }
        None
    }

    pub fn move_clip(
        &mut self,
        track_id: &str,
        clip_id: &str,
        new_start_ticks: i64,
    ) -> Result<(), String> {
        let saved_future = self.checkpoint();
        match self
            .project
            .move_clip(track_id, clip_id, MediaTime::from_ticks(new_start_ticks))
        {
            Ok(()) => {
                self.dirty = true;
                self.status = "Moved clip.".to_string();
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Move a clip across compatible tracks at `new_start_ticks` (one undo step).
    pub fn move_clip_to_track(
        &mut self,
        from_track_id: &str,
        clip_id: &str,
        to_track_id: &str,
        new_start_ticks: i64,
    ) -> Result<(), String> {
        if from_track_id == to_track_id {
            return self.move_clip(from_track_id, clip_id, new_start_ticks);
        }
        let saved_future = self.checkpoint();
        match self.project.move_clip_to_track(
            from_track_id,
            clip_id,
            to_track_id,
            Some(MediaTime::from_ticks(new_start_ticks)),
        ) {
            Ok(()) => {
                self.dirty = true;
                self.status = "Moved clip to track.".to_string();
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Duplicate `clip_id` onto `target_track_id` at `start_ticks` (`Alt+Drag`).
    pub fn duplicate_clip_at(
        &mut self,
        source_track_id: &str,
        clip_id: &str,
        target_track_id: &str,
        start_ticks: i64,
    ) -> Result<String, String> {
        let Some(orig) = self.clip_ref(source_track_id, clip_id).cloned() else {
            return Err(format!("unknown clip: {clip_id}"));
        };
        let new_id = self.next_id("clip");
        let mut copy = orig;
        copy.id = new_id.clone();
        copy.track_id = target_track_id.to_string();
        copy.start = MediaTime::from_ticks(start_ticks.max(0));
        let saved_future = self.checkpoint();
        match self.project.add_clip(copy) {
            Ok(()) => {
                self.extras.fork_clip(clip_id, &new_id);
                self.timeline.select(&new_id);
                self.dirty = true;
                self.status = "Duplicated clip.".to_string();
                Ok(new_id)
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    pub fn trim_clip_start(
        &mut self,
        track_id: &str,
        clip_id: &str,
        new_start_ticks: i64,
    ) -> Result<(), String> {
        let saved_future = self.checkpoint();
        match self.project.trim_clip_start(
            track_id,
            clip_id,
            MediaTime::from_ticks(new_start_ticks),
        ) {
            Ok(()) => {
                self.dirty = true;
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    pub fn trim_clip_end(
        &mut self,
        track_id: &str,
        clip_id: &str,
        new_end_ticks: i64,
    ) -> Result<(), String> {
        let saved_future = self.checkpoint();
        match self
            .project
            .trim_clip_end(track_id, clip_id, MediaTime::from_ticks(new_end_ticks))
        {
            Ok(()) => {
                self.dirty = true;
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    pub fn remove_clip(&mut self, track_id: &str, clip_id: &str) -> Result<(), String> {
        let nested = self.nested_compound_children(track_id, clip_id);
        let saved_future = self.checkpoint();
        match self.project.remove_clip(track_id, clip_id) {
            Ok(()) => {
                self.extras.drop_clip(clip_id);
                for child in nested {
                    self.extras.compound_child_extra.remove(&child);
                }
                self.timeline.clear_selection();
                self.dirty = true;
                self.status = "Deleted clip.".to_string();
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Set clip speed (core-valid range `(0, 100]`, UI-clamped to `[0.05, 100]`).
    pub fn set_clip_speed(
        &mut self,
        track_id: &str,
        clip_id: &str,
        speed: f32,
    ) -> Result<(), String> {
        if !speed.is_finite() || speed <= 0.0 {
            return Err("speed must be a positive number".to_string());
        }
        let speed = speed.clamp(0.05, 100.0);
        self.mutate_clip(
            track_id,
            clip_id,
            format!("Speed set to {speed:.2}×."),
            move |clip| {
                let changed = (clip.speed - speed).abs() > f32::EPSILON;
                clip.speed = speed;
                changed
            },
        )
    }

    /// Set clip volume (core-valid range `[0, 2]` = 0%..=200%).
    pub fn set_clip_volume(
        &mut self,
        track_id: &str,
        clip_id: &str,
        volume: f32,
    ) -> Result<(), String> {
        if !volume.is_finite() {
            return Err("volume must be a finite number".to_string());
        }
        let volume = volume.clamp(0.0, 2.0);
        self.mutate_clip(
            track_id,
            clip_id,
            format!("Volume set to {}%.", (volume * 100.0).round() as i64),
            move |clip| {
                let changed = (clip.volume - volume).abs() > f32::EPSILON;
                clip.volume = volume;
                changed
            },
        )
    }

    /// Set clip fade-in/fade-out (each clamped to `[0, clip duration]`).
    pub fn set_clip_fades(
        &mut self,
        track_id: &str,
        clip_id: &str,
        fade_in_ticks: i64,
        fade_out_ticks: i64,
    ) -> Result<(), String> {
        self.mutate_clip(
            track_id,
            clip_id,
            "Fades updated.".to_string(),
            move |clip| {
                let duration = clip.duration.as_ticks();
                let fade_in = MediaTime::from_ticks(fade_in_ticks.clamp(0, duration));
                let fade_out = MediaTime::from_ticks(fade_out_ticks.clamp(0, duration));
                let changed = clip.fade_in != fade_in || clip.fade_out != fade_out;
                clip.fade_in = fade_in;
                clip.fade_out = fade_out;
                changed
            },
        )
    }

    /// The transition active under the playhead (id + duration ticks), for
    /// the Inspector's duration/remove controls.
    pub fn transition_at_playhead(&self) -> Option<(String, i64)> {
        let at = MediaTime::from_ticks(self.timeline.playhead_ticks);
        for track in crate::timeline_state::all_tracks(&self.project) {
            if let Some(resolved) =
                vicut_core::resolve_transition_at(track, &self.project.transitions, at)
            {
                return Some((
                    resolved.transition.id,
                    resolved.transition.duration.as_ticks(),
                ));
            }
        }
        None
    }

    /// Place a transition at the cut nearest the playhead (or, for Fade, a
    /// clip edge). Duration defaults to 0.5s, clamped to the neighbours'
    /// handles so creation succeeds wherever the core allows it. One
    /// undoable step; core rejection rolls back loudly.
    pub fn apply_transition_to_nearest_cut(
        &mut self,
        kind: vicut_core::TransitionType,
    ) -> Result<(), String> {
        let playhead = self.timeline.playhead_ticks;
        // (distance, track_id, cut tick, max duration the cut can hold)
        let mut best: Option<(i64, String, i64, i64)> = None;
        for track in crate::timeline_state::all_tracks(&self.project) {
            if track.kind == TrackKind::Audio || track.locked || track.muted || !track.visible {
                continue;
            }
            let mut sorted: Vec<&vicut_core::Clip> = track.clips.iter().collect();
            sorted.sort_by_key(|clip| clip.start.as_ticks());
            let mut candidates: Vec<(i64, i64)> = Vec::new();
            for pair in sorted.windows(2) {
                if pair[0].end().as_ticks() == pair[1].start.as_ticks() {
                    candidates.push((
                        pair[1].start.as_ticks(),
                        pair[0].duration.as_ticks().min(pair[1].duration.as_ticks()),
                    ));
                }
            }
            if kind == vicut_core::TransitionType::Fade {
                if let Some(first) = sorted.first() {
                    candidates.push((first.start.as_ticks(), first.duration.as_ticks()));
                }
                if let Some(last) = sorted.last() {
                    candidates.push((last.end().as_ticks(), last.duration.as_ticks()));
                }
            }
            for (at, max_duration) in candidates {
                let distance = (at - playhead).abs();
                if best
                    .as_ref()
                    .map_or(true, |(best_distance, _, _, _)| distance < *best_distance)
                {
                    best = Some((distance, track.id.clone(), at, max_duration));
                }
            }
        }
        let Some((_, track_id, at, max_duration)) = best else {
            return Err("no cut near the playhead to transition".to_string());
        };
        let duration = 60_000_i64.min(max_duration).max(1);
        let direction = matches!(
            kind,
            vicut_core::TransitionType::Wipe | vicut_core::TransitionType::Slide
        )
        .then_some(vicut_core::TransitionDirection::Left);
        let id = self.next_id("transition");
        let saved_future = self.checkpoint();
        match self.project.add_transition(
            id,
            &track_id,
            MediaTime::from_ticks(at),
            MediaTime::from_ticks(duration),
            kind,
            direction,
        ) {
            Ok(()) => {
                self.dirty = true;
                self.video_stream = None;
                self.video_stream_key = None;
                self.status = format!("Added {kind:?} transition.");
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Grow/shrink a transition's duration by `delta_ticks` (clamped to
    /// 0.1s..2s). One undoable step.
    pub fn set_transition_duration(
        &mut self,
        transition_id: &str,
        delta_ticks: i64,
    ) -> Result<(), String> {
        let Some(current) = self
            .project
            .transitions
            .iter()
            .find(|transition| transition.id == transition_id)
            .map(|transition| transition.duration.as_ticks())
        else {
            return Err(format!("transition {transition_id} not found"));
        };
        let next = (current + delta_ticks).clamp(12_000, 240_000);
        if next == current {
            return Ok(());
        }
        let saved_future = self.checkpoint();
        match self.project.update_transition(
            transition_id,
            Some(MediaTime::from_ticks(next)),
            None,
            None,
            None,
        ) {
            Ok(()) => {
                self.dirty = true;
                self.video_stream = None;
                self.video_stream_key = None;
                self.status = format!("Transition duration {:.1}s.", next as f64 / 120_000.0);
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Remove a transition by id. One undoable step.
    pub fn remove_transition_by_id(&mut self, transition_id: &str) -> Result<(), String> {
        let saved_future = self.checkpoint();
        match self.project.remove_transition(transition_id) {
            Ok(()) => {
                self.dirty = true;
                self.video_stream = None;
                self.video_stream_key = None;
                self.status = "Removed transition.".to_string();
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Switch the project canvas to an aspect preset (16:9 / 9:16 / 1:1).
    /// Preview sizing derives from the project aspect and export settings
    /// come from the same fields, so both follow immediately. One
    /// undoable step.
    pub fn set_aspect_preset(&mut self, preset: vicut_core::AspectPreset) -> Result<(), String> {
        let (width, height) = preset.dimensions();
        if width == self.project.width && height == self.project.height {
            return Ok(());
        }
        self.checkpoint();
        self.project.width = width;
        self.project.height = height;
        self.dirty = true;
        self.video_stream = None;
        self.video_stream_key = None;
        self.preview_error = None;
        self.status = format!("Canvas {width}×{height} ({})", preset.label());
        Ok(())
    }

    /// Delete every selected clip as ONE undo step. Ids are resolved to
    /// their host lanes up front so the batch never journals half a delete;
    /// stale selections (clip already gone) are skipped.
    pub fn remove_selected(&mut self) -> Result<usize, String> {
        let targets = self.resolve_selection_targets()?;
        let saved_future = self.checkpoint();
        let mut removed = 0;
        for (track_id, clip_id) in &targets {
            let nested = self.nested_compound_children(track_id, clip_id);
            match self.project.remove_clip(track_id, clip_id) {
                Ok(()) => {
                    self.extras.drop_clip(clip_id);
                    for child in nested {
                        self.extras.compound_child_extra.remove(&child);
                    }
                    removed += 1;
                }
                Err(err) => {
                    self.rollback(saved_future);
                    return Err(Self::validation_message(err));
                }
            }
        }
        self.timeline.clear_selection();
        self.dirty = true;
        self.status = if removed == 1 {
            "Deleted clip.".to_string()
        } else {
            format!("Deleted {removed} clips.")
        };
        Ok(removed)
    }

    /// Delete the selection and close the gaps on each clip's own lane
    /// (`Project::ripple_delete` also shifts following transitions). One
    /// checkpoint for the whole batch.
    pub fn remove_selected_ripple(&mut self) -> Result<usize, String> {
        let targets = self.resolve_selection_targets()?;
        let saved_future = self.checkpoint();
        let mut removed = 0;
        for (track_id, clip_id) in &targets {
            let nested = self.nested_compound_children(track_id, clip_id);
            match self.project.ripple_delete(track_id, clip_id) {
                Ok(()) => {
                    self.extras.drop_clip(clip_id);
                    for child in nested {
                        self.extras.compound_child_extra.remove(&child);
                    }
                    removed += 1;
                }
                Err(err) => {
                    self.rollback(saved_future);
                    return Err(Self::validation_message(err));
                }
            }
        }
        self.timeline.clear_selection();
        self.dirty = true;
        self.status = format!("Ripple-deleted {removed} clip(s).");
        Ok(removed)
    }

    /// Duplicate the first selected clip directly after its end on the same
    /// lane (one checkpoint). Overlaps/locked lanes surface the validator
    /// message and roll the checkpoint back.
    pub fn duplicate_selected(&mut self) -> Result<String, String> {
        let Some(original_id) = self.timeline.selection.first().cloned() else {
            return Err("nothing selected".to_string());
        };
        let Some((track_id, _, _)) = self.clip_location(&original_id) else {
            return Err("selected clip is no longer on the timeline".to_string());
        };
        let Some(original) = self
            .project
            .tracks
            .find_track(&track_id)
            .and_then(|track| track.clips.iter().find(|clip| clip.id == original_id))
            .cloned()
        else {
            return Err("selected clip is no longer on the timeline".to_string());
        };
        let new_id = self.next_id("clip");
        let start = original.end();
        let mut copy = original.clone();
        copy.id = new_id.clone();
        copy.name = format!("{} copy", original.name);
        copy.start = start;
        let saved_future = self.checkpoint();
        match self.project.add_clip(copy) {
            Ok(()) => {
                self.extras.fork_clip(&original_id, &new_id);
                self.timeline.select(&new_id);
                self.dirty = true;
                self.status = "Duplicated clip.".to_string();
                Ok(new_id)
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Selected clip ids resolved to host lanes (skipping ids that are no
    /// longer anywhere in the project).
    fn resolve_selection_targets(&self) -> Result<Vec<(String, String)>, String> {
        if self.timeline.selection.is_empty() {
            return Err("nothing selected".to_string());
        }
        let targets: Vec<(String, String)> = self
            .timeline
            .selection
            .iter()
            .filter_map(|clip_id| {
                self.clip_location(clip_id)
                    .map(|(track_id, _, _)| (track_id, clip_id.clone()))
            })
            .collect();
        if targets.is_empty() {
            return Err("nothing selected".to_string());
        }
        Ok(targets)
    }

    pub fn set_track_flags(
        &mut self,
        track_id: &str,
        muted: Option<bool>,
        locked: Option<bool>,
        visible: Option<bool>,
        solo: Option<bool>,
    ) -> Result<(), String> {
        let saved_future = self.checkpoint();
        match self
            .project
            .set_track_flags(track_id, muted, locked, visible, solo)
        {
            Ok(()) => {
                self.dirty = true;
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    pub fn add_marker_at_playhead(&mut self, name: Option<String>) {
        let id = self.next_id("marker");
        let at = MediaTime::from_ticks(self.timeline.playhead_ticks);
        let saved_future = self.checkpoint();
        match self.project.add_marker(id.clone(), at, name) {
            Ok(()) => {
                self.dirty = true;
                self.status = format!("Marker {id} added.");
            }
            Err(err) => {
                self.rollback(saved_future);
                self.status = Self::validation_message(err);
            }
        }
    }

    // -- CapCut-style quick editing shortcuts --------------------------------

    /// Resolve a clip strictly covering the playhead: selected clip first,
    /// otherwise any clip on main/overlay/audio covering `playhead_ticks`.
    fn clip_covering_playhead(&self) -> Option<(String, String, i64, i64)> {
        let t = self.timeline.playhead_ticks;
        for clip_id in &self.timeline.selection {
            if let Some((track_id, start, end)) = self.clip_location(clip_id)
                && t > start
                && t < end
            {
                return Some((track_id, clip_id.clone(), start, end));
            }
        }
        for track in std::iter::once(&self.project.tracks.main)
            .chain(self.project.tracks.overlay.iter())
            .chain(self.project.tracks.audio.iter())
        {
            for clip in &track.clips {
                let start = clip.start.as_ticks();
                let end = clip.end().as_ticks();
                if t > start && t < end {
                    return Some((track.id.clone(), clip.id.clone(), start, end));
                }
            }
        }
        None
    }

    /// CapCut `Q`: trim the start of the clip under the playhead to the playhead.
    pub fn trim_left_to_playhead(&mut self) -> Result<(), String> {
        let Some((track_id, clip_id, _, _)) = self.clip_covering_playhead() else {
            return Err("no clip under playhead to trim left".to_string());
        };
        let t = self.timeline.playhead_ticks;
        self.trim_clip_start(&track_id, &clip_id, t)?;
        self.status = "Trimmed clip start to playhead.".to_string();
        Ok(())
    }

    /// CapCut `W`: trim the end of the clip under the playhead to the playhead.
    pub fn trim_right_to_playhead(&mut self) -> Result<(), String> {
        let Some((track_id, clip_id, _, _)) = self.clip_covering_playhead() else {
            return Err("no clip under playhead to trim right".to_string());
        };
        let t = self.timeline.playhead_ticks;
        self.trim_clip_end(&track_id, &clip_id, t)?;
        self.status = "Trimmed clip end to playhead.".to_string();
        Ok(())
    }

    /// Select every clip across all tracks (`Ctrl+A`).
    pub fn select_all_clips(&mut self) {
        let ids: Vec<String> = std::iter::once(&self.project.tracks.main)
            .chain(self.project.tracks.overlay.iter())
            .chain(self.project.tracks.audio.iter())
            .flat_map(|t| t.clips.iter().map(|c| c.id.clone()))
            .collect();
        let count = ids.len();
        self.timeline.selection = ids;
        self.status = format!("Selected {count} clip(s).");
    }

    /// Clear timeline selection (`Escape`).
    pub fn clear_selection(&mut self) {
        if !self.timeline.selection.is_empty() {
            self.timeline.clear_selection();
            self.status = "Selection cleared.".to_string();
        }
    }

    /// Select the clip under the playhead (`D`).
    pub fn select_clip_at_playhead(&mut self) -> Result<(), String> {
        let t = self.timeline.playhead_ticks;
        for track in self
            .project
            .tracks
            .overlay
            .iter()
            .rev()
            .chain(std::iter::once(&self.project.tracks.main))
            .chain(self.project.tracks.audio.iter())
        {
            for clip in &track.clips {
                let start = clip.start.as_ticks();
                let end = clip.end().as_ticks();
                if t >= start && t <= end {
                    self.timeline.select(&clip.id);
                    self.status = format!("Selected {}.", clip.name);
                    return Ok(());
                }
            }
        }
        Err("no clip at playhead".to_string())
    }

    /// Nudge selected clip(s) horizontally by `delta_ticks` (one undo step).
    pub fn nudge_selected(&mut self, delta_ticks: i64) -> Result<(), String> {
        let targets = self.resolve_selection_targets()?;
        let saved_future = self.checkpoint();
        for (track_id, clip_id) in &targets {
            let Some((_, start, _)) = self.clip_location(clip_id) else {
                continue;
            };
            let target_start = (start + delta_ticks).max(0);
            if let Err(err) =
                self.project
                    .move_clip(track_id, clip_id, MediaTime::from_ticks(target_start))
            {
                self.rollback(saved_future);
                return Err(Self::validation_message(err));
            }
        }
        self.dirty = true;
        self.status = "Nudged selection.".to_string();
        Ok(())
    }

    /// Toggle mute (`volume` 0.0 <-> 1.0) on selected clip(s) (`U`).
    pub fn toggle_selected_mute(&mut self) -> Result<(), String> {
        let targets = self.resolve_selection_targets()?;
        let mut muted_any = false;
        for (track_id, clip_id) in &targets {
            let current_vol = self.clip_ref(track_id, clip_id).map_or(1.0, |c| c.volume);
            let next = if current_vol <= 0.001 { 1.0 } else { 0.0 };
            if next == 0.0 {
                muted_any = true;
            }
            self.set_clip_volume(track_id, clip_id, next)?;
        }
        self.status = if muted_any {
            "Muted selected clip(s).".to_string()
        } else {
            "Unmuted selected clip(s).".to_string()
        };
        Ok(())
    }

    /// Step playback speed on selected clip(s) through `[0.25, 0.5, 1.0, 1.5, 2.0, 4.0]`.
    pub fn step_selected_speed(&mut self, faster: bool) -> Result<(), String> {
        const STEPS: [f32; 6] = [0.25, 0.5, 1.0, 1.5, 2.0, 4.0];
        let targets = self.resolve_selection_targets()?;
        let mut applied_speed = 1.0;
        for (track_id, clip_id) in &targets {
            let current = self.clip_ref(track_id, clip_id).map_or(1.0, |c| c.speed);
            let next = if faster {
                STEPS
                    .iter()
                    .copied()
                    .find(|&s| s > current + 0.01)
                    .unwrap_or(4.0)
            } else {
                STEPS
                    .iter()
                    .rev()
                    .copied()
                    .find(|&s| s < current - 0.01)
                    .unwrap_or(0.25)
            };
            applied_speed = next;
            self.set_clip_speed(track_id, clip_id, next)?;
        }
        self.status = format!("Clip speed: {applied_speed:.2}x.");
        Ok(())
    }

    /// Reset spatial transform on the selected clip to default (`Alt+R`).
    pub fn reset_selected_transform(&mut self) -> Result<(), String> {
        let targets = self.resolve_selection_targets()?;
        for (track_id, clip_id) in &targets {
            self.mutate_clip(
                track_id,
                clip_id,
                "Reset clip transform.".to_string(),
                |clip| {
                    let blend = clip.transform.blend;
                    let mut next = vicut_core::ClipTransform::default();
                    next.blend = blend;
                    let changed = clip.transform != next;
                    clip.transform = next;
                    changed
                },
            )?;
        }
        Ok(())
    }

    /// Toggle a flag (`"lock"`, `"mute"`, `"solo"`, `"visible"`) on the host
    /// track of the first selected clip (or the main track).
    pub fn toggle_active_track_flag(&mut self, flag: &str) -> Result<(), String> {
        let track_id = self
            .timeline
            .selection
            .first()
            .and_then(|id| self.clip_location(id))
            .map(|(t, _, _)| t)
            .unwrap_or_else(|| self.project.tracks.main.id.clone());
        let Some(track) = self.project.tracks.find_track(&track_id) else {
            return Err("track not found".to_string());
        };
        let (muted, locked, visible, solo) = match flag {
            "lock" => (None, Some(!track.locked), None, None),
            "mute" => (Some(!track.muted), None, None, None),
            "solo" => (None, None, None, Some(!track.solo)),
            "visible" => (None, None, Some(!track.visible), None),
            _ => return Ok(()),
        };
        self.set_track_flags(&track_id, muted, locked, visible, solo)?;
        self.status = format!("Toggled track {flag}.");
        Ok(())
    }

    /// Detach audio from the selected video clip onto an audio track as a
    /// linked clip and mute the video clip (`Alt+D`). One undoable step.
    pub fn detach_audio_from_selected(&mut self) -> Result<String, String> {
        let targets = self.resolve_selection_targets()?;
        let (track_id, clip_id) = targets[0].clone();
        let track_kind = self
            .project
            .tracks
            .find_track(&track_id)
            .map(|t| t.kind)
            .ok_or_else(|| "track not found".to_string())?;
        if track_kind == TrackKind::Audio {
            return Err("selected clip is already on an audio track".to_string());
        }
        let clip = self
            .clip_ref(&track_id, &clip_id)
            .ok_or_else(|| "clip not found".to_string())?
            .clone();
        let asset_id = clip
            .asset_id
            .as_deref()
            .ok_or_else(|| "selected clip has no media asset".to_string())?;
        let has_audio = self
            .asset(asset_id)
            .is_some_and(|a| !a.missing && a.has_audio && a.kind != MediaKind::Image);
        if !has_audio {
            return Err("selected clip has no audio stream to detach".to_string());
        }

        let saved_future = self.checkpoint();
        let outcome = (|| -> Result<String, String> {
            let audio_track_id = if let Some(t) = self.project.tracks.audio.first() {
                t.id.clone()
            } else {
                let id = self.next_id("track");
                self.project
                    .add_track(id.clone(), TrackKind::Audio, "Audio 1")
                    .map_err(Self::validation_message)?;
                id
            };
            let group_id = clip
                .link_group_id
                .clone()
                .unwrap_or_else(|| self.next_id("link"));
            if clip.link_group_id.is_none() {
                self.project
                    .set_clip_link_group(&track_id, &clip_id, Some(group_id.clone()))
                    .map_err(Self::validation_message)?;
            }
            let audio_clip_id = self.next_id("clip");
            let audio_clip = vicut_core::Clip {
                id: audio_clip_id.clone(),
                track_id: audio_track_id,
                name: format!("{} (Audio)", clip.name),
                start: clip.start,
                duration: clip.duration,
                source_in: clip.source_in,
                speed: clip.speed,
                volume: if clip.volume > 0.001 {
                    clip.volume
                } else {
                    1.0
                },
                fade_in: clip.fade_in,
                fade_out: clip.fade_out,
                asset_id: clip.asset_id.clone(),
                keyframes: Vec::new(),
                effects: Vec::new(),
                transform: vicut_core::ClipTransform::default(),
                time_map: clip.time_map.clone(),
                text: None,
                compound: None,
                adjustment: None,
                tracking: None,
                multicam: None,
                link_group_id: Some(group_id),
                color_label: clip.color_label,
            };
            self.project
                .add_clip(audio_clip)
                .map_err(Self::validation_message)?;
            if let Some(video_clip) = self
                .project
                .tracks
                .find_track_mut(&track_id)
                .and_then(|t| t.clips.iter_mut().find(|c| c.id == clip_id))
            {
                video_clip.volume = 0.0;
            }
            Ok(audio_clip_id)
        })();

        match outcome {
            Ok(audio_clip_id) => {
                self.timeline.select(&audio_clip_id);
                self.dirty = true;
                self.status = "Detached audio to audio track.".to_string();
                Ok(audio_clip_id)
            }
            Err(message) => {
                self.rollback(saved_future);
                Err(message)
            }
        }
    }
}
