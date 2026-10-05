//! Desktop editor state — the functional twin of the web store.
//!
//! [`EditorState`] owns the shared document ([`vicut_core::Project`], exactly
//! like the web store owns its TS mirror) plus the session bin, transport,
//! selection, undo history, and the [`DocExtras`] sidecar.
//!
//! Rules (same as web):
//! - document mutations are single journal entries (one undo per op);
//! - bin/playhead/selection work is never journaled;
//! - every mutation keeps the extras sidecar keyed by clip/track id, so
//!   web-only payloads survive desktop edits;
//! - failures are loud (`Err(String)`), never silent.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use vicut_core::{FrameRate, MediaTime, Project, TrackKind, ValidationError};

use crate::media::{self, DesktopAsset, ImportFailure, MediaKind};
use crate::preview_model::{PreviewFrame, compose_preview};
use crate::project_file::{self, DocExtras, LoadedProject, ProjectFileError};
use crate::render_plan::{RenderPlan, build_render_plan, render_plan_to_edl, render_plan_to_json};
use crate::timeline_state::{TimelineState, project_duration_ticks};

/// Undo depth (matches the web history cap policy of "plenty, not infinite").
const HISTORY_CAP: usize = 100;

/// The whole editable session: document + bin + transport + history.
pub struct EditorState {
    pub project: Project,
    pub extras: DocExtras,
    pub assets: Vec<DesktopAsset>,
    pub timeline: TimelineState,
    pub playing: bool,
    pub file_path: Option<PathBuf>,
    pub dirty: bool,
    pub status: String,
    past: Vec<(Project, DocExtras)>,
    future: Vec<(Project, DocExtras)>,
    id_counter: u64,
}

impl EditorState {
    /// Fresh demo document (same shape as the old shell stub, now editable).
    #[must_use]
    pub fn with_demo() -> Self {
        let project = Project::new(
            "demo-project",
            "Untitled project",
            1920,
            1080,
            FrameRate::fps30(),
            "main-track",
        )
        .expect("demo project constants are valid");
        Self {
            project,
            extras: DocExtras::default(),
            assets: Vec::new(),
            timeline: TimelineState::default(),
            playing: false,
            file_path: None,
            dirty: false,
            status: "Ready — open a .vicut project or import media.".to_string(),
            past: Vec::new(),
            future: Vec::new(),
            id_counter: 1,
        }
    }

    // -- ids ---------------------------------------------------------------

    fn taken_ids(&self) -> HashSet<String> {
        let mut ids = HashSet::new();
        ids.insert(self.project.id.clone());
        ids.insert(self.project.tracks.main.id.clone());
        for track in [&self.project.tracks.main]
            .into_iter()
            .chain(self.project.tracks.overlay.iter())
            .chain(self.project.tracks.audio.iter())
        {
            ids.insert(track.id.clone());
            for clip in &track.clips {
                ids.insert(clip.id.clone());
                if let Some(compound) = &clip.compound {
                    for child in &compound.clips {
                        ids.insert(child.id.clone());
                    }
                }
            }
        }
        for cue in &self.project.captions {
            ids.insert(cue.id.clone());
        }
        for marker in &self.project.markers {
            ids.insert(marker.id.clone());
        }
        for transition in &self.project.transitions {
            ids.insert(transition.id.clone());
        }
        for asset in &self.assets {
            ids.insert(asset.id.clone());
        }
        ids
    }

    fn next_id(&mut self, prefix: &str) -> String {
        let taken = self.taken_ids();
        loop {
            let candidate = format!("{prefix}_{}", self.id_counter);
            self.id_counter += 1;
            if !taken.contains(&candidate) {
                return candidate;
            }
        }
    }

    // -- history ------------------------------------------------------------

    fn checkpoint(&mut self) {
        self.past.push((self.project.clone(), self.extras.clone()));
        if self.past.len() > HISTORY_CAP {
            self.past.remove(0);
        }
        self.future.clear();
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Undo one journal entry. Returns false when there is nothing to undo.
    pub fn undo(&mut self) -> bool {
        let Some((project, extras)) = self.past.pop() else {
            return false;
        };
        self.future
            .push((self.project.clone(), self.extras.clone()));
        self.project = project;
        self.extras = extras;
        self.timeline.clear_selection();
        self.dirty = true;
        self.status = "Undone.".to_string();
        true
    }

    /// Redo one journal entry. Returns false when there is nothing to redo.
    pub fn redo(&mut self) -> bool {
        let Some((project, extras)) = self.future.pop() else {
            return false;
        };
        self.past.push((self.project.clone(), self.extras.clone()));
        self.project = project;
        self.extras = extras;
        self.timeline.clear_selection();
        self.dirty = true;
        self.status = "Redone.".to_string();
        true
    }

    // -- project open/save ---------------------------------------------------

    /// Replace the session with a parsed project file.
    pub fn open_json(&mut self, text: &str, path: Option<PathBuf>) -> Result<(), ProjectFileError> {
        let LoadedProject { project, extras } = project_file::load_json(text)?;
        self.project = project;
        self.extras = extras;
        // Bins never mix across projects (same rule as the web store): the
        // old session assets are gone; clips referencing them report Missing
        // until their files are reimported.
        self.assets.clear();
        self.timeline = TimelineState::default();
        self.playing = false;
        self.past.clear();
        self.future.clear();
        self.file_path = path;
        self.dirty = false;
        self.status = format!("Opened {}.", self.project.name);
        Ok(())
    }

    pub fn load_file(&mut self, path: &Path) -> Result<(), String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        self.open_json(&text, Some(path.to_path_buf()))
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        project_file::save_json(&self.project, &self.extras)
    }

    pub fn save_file(&mut self, path: &Path) -> Result<(), String> {
        let text = self.to_json();
        std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        self.file_path = Some(path.to_path_buf());
        self.dirty = false;
        self.status = format!("Saved {}.", path.display());
        Ok(())
    }

    // -- media bin ------------------------------------------------------------

    /// Import files into the session bin. Returns (imported, refused).
    pub fn import_paths(&mut self, paths: &[PathBuf]) -> (Vec<DesktopAsset>, Vec<ImportFailure>) {
        let taken = self.taken_ids();
        let (assets, failures) = media::import_files(paths, &taken);
        let count = assets.len();
        self.assets.extend(assets.clone());
        if count > 0 {
            self.status = format!("Imported {count} file(s).");
        }
        if !failures.is_empty() {
            self.status = format!("{} file(s) refused — see Browser panel.", failures.len());
        }
        (assets, failures)
    }

    pub fn remove_asset(&mut self, asset_id: &str) -> bool {
        let before = self.assets.len();
        self.assets.retain(|a| a.id != asset_id);
        let removed = self.assets.len() != before;
        if removed {
            self.status = format!("Removed asset {asset_id} (clips keep a Missing link).");
        }
        removed
    }

    #[must_use]
    pub fn asset(&self, asset_id: &str) -> Option<&DesktopAsset> {
        self.assets.iter().find(|a| a.id == asset_id)
    }

    // -- timeline edits (each is one journal entry) ----------------------------

    fn validation_message(err: ValidationError) -> String {
        err.to_string()
    }

    /// Place the asset on the timeline: picture lanes for video/stills,
    /// audio lanes for audio (creating one when needed), at the lane end.
    pub fn add_clip_for_asset(&mut self, asset_id: &str) -> Result<String, String> {
        let asset = self
            .asset(asset_id)
            .ok_or_else(|| format!("unknown asset: {asset_id}"))?
            .clone();
        let track_id = match asset.kind {
            MediaKind::Video | MediaKind::Image => self.project.tracks.main.id.clone(),
            MediaKind::Audio => self
                .project
                .tracks
                .audio
                .first()
                .map(|t| t.id.clone())
                .unwrap_or_default(),
        };
        self.checkpoint();
        let track_id = if track_id.is_empty() {
            let id = self.next_id("track");
            self.project
                .add_track(id.clone(), TrackKind::Audio, "Audio")
                .map_err(Self::validation_message)?;
            id
        } else {
            track_id
        };
        let start = self
            .project
            .tracks
            .find_track(&track_id)
            .map(|t| t.duration().as_ticks())
            .unwrap_or(0);
        let clip_id = self.next_id("clip");
        let clip = vicut_core::Clip {
            id: clip_id.clone(),
            track_id: track_id.clone(),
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
        };
        // add_clip validates (overlap can only happen on corrupt lanes).
        self.project
            .add_clip(clip)
            .map_err(Self::validation_message)?;
        self.timeline.select(&clip_id);
        self.dirty = true;
        self.status = format!("Placed {} on the timeline.", asset.name);
        Ok(clip_id)
    }

    pub fn split_clip_at(
        &mut self,
        track_id: &str,
        clip_id: &str,
        at_ticks: i64,
    ) -> Result<String, String> {
        let second_id = self.next_id("clip");
        self.checkpoint();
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
                self.past.pop();
                Err(Self::validation_message(err))
            }
        }
    }

    pub fn split_at_playhead(&mut self) -> Result<(), String> {
        let at = self.timeline.playhead_ticks;
        let target = self
            .find_clip_at_playhead()
            .map(|(track_id, clip_id)| (track_id, clip_id));
        match target {
            Some((track_id, clip_id)) => {
                self.split_clip_at(&track_id, &clip_id, at)?;
                Ok(())
            }
            None => Err("no clip under the playhead".to_string()),
        }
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
        self.checkpoint();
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
                self.past.pop();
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
        self.checkpoint();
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
                self.past.pop();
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
        self.checkpoint();
        match self
            .project
            .trim_clip_end(track_id, clip_id, MediaTime::from_ticks(new_end_ticks))
        {
            Ok(()) => {
                self.dirty = true;
                Ok(())
            }
            Err(err) => {
                self.past.pop();
                Err(Self::validation_message(err))
            }
        }
    }

    pub fn remove_clip(&mut self, track_id: &str, clip_id: &str) -> Result<(), String> {
        // Collect nested sidecar ids before the core drops the clip.
        let nested: Vec<String> = self
            .project
            .tracks
            .find_track(track_id)
            .and_then(|t| t.clips.iter().find(|c| c.id == clip_id))
            .and_then(|c| c.compound.as_ref())
            .map(|compound| {
                compound
                    .clips
                    .iter()
                    .map(|child| child.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        self.checkpoint();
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
                self.past.pop();
                Err(Self::validation_message(err))
            }
        }
    }

    pub fn remove_selected(&mut self) -> Result<usize, String> {
        let selected = self.timeline.selection.clone();
        if selected.is_empty() {
            return Err("nothing selected".to_string());
        }
        // Resolve each selected clip to its host lane first (all-or-nothing
        // would need a batch op; sequential removes report the first error).
        let mut removed = 0;
        for clip_id in selected {
            let host = [&self.project.tracks.main]
                .into_iter()
                .chain(self.project.tracks.overlay.iter())
                .chain(self.project.tracks.audio.iter())
                .find(|t| t.clips.iter().any(|c| c.id == clip_id))
                .map(|t| t.id.clone());
            if let Some(track_id) = host {
                self.remove_clip(&track_id, &clip_id)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    pub fn set_track_flags(
        &mut self,
        track_id: &str,
        muted: Option<bool>,
        locked: Option<bool>,
        visible: Option<bool>,
        solo: Option<bool>,
    ) -> Result<(), String> {
        self.checkpoint();
        match self
            .project
            .set_track_flags(track_id, muted, locked, visible, solo)
        {
            Ok(()) => {
                self.dirty = true;
                Ok(())
            }
            Err(err) => {
                self.past.pop();
                Err(Self::validation_message(err))
            }
        }
    }

    pub fn rename_project(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            self.status = "Project name must not be empty.".to_string();
            return;
        }
        self.checkpoint();
        self.project.name = name.to_string();
        self.dirty = true;
    }

    pub fn add_marker_at_playhead(&mut self, name: Option<String>) {
        let id = self.next_id("marker");
        let at = MediaTime::from_ticks(self.timeline.playhead_ticks);
        self.checkpoint();
        match self.project.add_marker(id.clone(), at, name) {
            Ok(()) => {
                self.dirty = true;
                self.status = format!("Marker {id} added.");
            }
            Err(err) => {
                self.past.pop();
                self.status = Self::validation_message(err);
            }
        }
    }

    // -- transport -------------------------------------------------------------

    #[must_use]
    pub fn duration_ticks(&self) -> i64 {
        project_duration_ticks(&self.project)
    }

    pub fn seek(&mut self, ticks: i64) {
        let duration = self.duration_ticks();
        self.timeline.seek(ticks, duration);
    }

    pub fn step_frames(&mut self, frames: i64) {
        let duration = self.duration_ticks();
        self.timeline
            .step_frames(frames, self.project.fps, duration);
    }

    pub fn seek_to_start(&mut self) {
        self.seek(0);
    }

    pub fn seek_to_end(&mut self) {
        self.seek(self.duration_ticks());
    }

    pub fn toggle_play(&mut self) {
        if self.duration_ticks() <= 0 {
            self.status = "Nothing to play — the timeline is empty.".to_string();
            return;
        }
        self.playing = !self.playing;
        if self.playing && self.timeline.playhead_ticks >= self.duration_ticks() {
            self.seek(0);
        }
    }

    pub fn stop(&mut self) {
        self.playing = false;
    }

    /// Advance the playhead by `delta_ticks` (driven by the UI ticker while
    /// playing). Stops at the end, like the web transport.
    pub fn advance(&mut self, delta_ticks: i64) {
        if !self.playing {
            return;
        }
        let duration = self.duration_ticks();
        let next = self.timeline.playhead_ticks + delta_ticks;
        if next >= duration {
            self.timeline.seek(duration, duration);
            self.playing = false;
        } else {
            self.timeline.seek(next, duration);
        }
    }

    pub fn go_to_prev_edit(&mut self) {
        let at = self.timeline.playhead_ticks;
        if let Some(point) = crate::timeline_state::prev_edit_point(&self.project, at) {
            self.seek(point);
        }
    }

    pub fn go_to_next_edit(&mut self) {
        let at = self.timeline.playhead_ticks;
        if let Some(point) = crate::timeline_state::next_edit_point(&self.project, at) {
            self.seek(point);
        }
    }

    // -- preview + export -------------------------------------------------------

    #[must_use]
    pub fn preview_frame(&self) -> PreviewFrame {
        compose_preview(
            &self.project,
            &self.assets,
            MediaTime::from_ticks(self.timeline.playhead_ticks),
        )
    }

    #[must_use]
    pub fn render_plan(&self) -> RenderPlan {
        build_render_plan(&self.project)
    }

    #[must_use]
    pub fn export_edl(&self) -> String {
        render_plan_to_edl(&self.render_plan())
    }

    #[must_use]
    pub fn export_plan_json(&self) -> String {
        render_plan_to_json(&self.render_plan())
    }

    #[must_use]
    pub fn plan_hash(&self) -> String {
        crate::render_plan::hash_render_plan(&self.render_plan())
    }

    /// One-line status for the shell bar: file, dirty dot, timecode,
    /// counts, and the last notice.
    #[must_use]
    pub fn status_line(&self) -> String {
        let file = self
            .file_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("untitled.vicut");
        let dirty = if self.dirty { " ●" } else { "" };
        let timecode = self
            .project
            .fps
            .timecode(MediaTime::from_ticks(self.timeline.playhead_ticks));
        let clips: usize = [&self.project.tracks.main]
            .into_iter()
            .chain(self.project.tracks.overlay.iter())
            .chain(self.project.tracks.audio.iter())
            .map(|t| t.clips.len())
            .sum();
        format!(
            "{file}{dirty}  {timecode}  {} clip(s) · {} asset(s)  —  {}",
            clips,
            self.assets.len(),
            self.status
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor_with_clip() -> EditorState {
        let mut editor = EditorState::with_demo();
        let dir = std::env::temp_dir();
        let path = dir.join("vicut_editor_test.mp4");
        std::fs::write(&path, [0u8; 16]).unwrap();
        let (assets, failures) = editor.import_paths(&[path]);
        assert!(failures.is_empty());
        assert_eq!(assets.len(), 1);
        editor.add_clip_for_asset(&assets[0].id).expect("place");
        editor
    }

    #[test]
    fn place_split_undo_redo() {
        let mut editor = editor_with_clip();
        let clip_id = editor.timeline.selection[0].clone();
        let track_id = editor.project.tracks.main.id.clone();
        editor
            .split_clip_at(&track_id, &clip_id, 300_000)
            .expect("split");
        assert_eq!(editor.project.tracks.main.clips.len(), 2);
        assert!(editor.can_undo());
        assert!(editor.undo());
        assert_eq!(editor.project.tracks.main.clips.len(), 1);
        assert!(editor.can_redo());
        assert!(editor.redo());
        assert_eq!(editor.project.tracks.main.clips.len(), 2);
    }

    #[test]
    fn failed_op_is_not_journaled() {
        let mut editor = editor_with_clip();
        let history_len = editor.past.len();
        let track_id = editor.project.tracks.main.id.clone();
        // Splitting outside the clip must fail AND leave history untouched.
        assert!(editor.split_clip_at(&track_id, "clip_999", 10).is_err());
        assert_eq!(editor.past.len(), history_len);
    }

    #[test]
    fn open_save_round_trip() {
        let editor = editor_with_clip();
        let json = editor.to_json();
        let mut reopened = EditorState::with_demo();
        reopened.open_json(&json, None).expect("reopens");
        assert_eq!(reopened.project, editor.project);
        assert_eq!(reopened.duration_ticks(), editor.duration_ticks());
    }

    #[test]
    fn transport_stops_at_end() {
        let mut editor = editor_with_clip();
        editor.seek_to_start();
        editor.toggle_play();
        assert!(editor.playing);
        editor.advance(editor.duration_ticks() + 1);
        assert!(!editor.playing);
        assert_eq!(editor.timeline.playhead_ticks, editor.duration_ticks());
    }

    #[test]
    fn preview_and_export_agree() {
        let editor = editor_with_clip();
        let frame = editor.preview_frame();
        assert_eq!(frame.layers.len(), 1);
        let plan = editor.render_plan();
        assert_eq!(plan.segments.len(), 1);
        assert_eq!(plan.segments[0].asset_id, frame.layers[0].asset_id);
        assert!(editor.export_edl().starts_with("# VICUT EDL v4"));
    }
}
