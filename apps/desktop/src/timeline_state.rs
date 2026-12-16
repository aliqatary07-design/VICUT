//! Desktop timeline state — playhead, zoom, snap, selection.
//!
//! Pure view-model mirroring `apps/web/src/lib/editor/timeline.ts`:
//! - [`TimelineState`] holds the transport position (`playhead_ticks`),
//!   zoom (`px_per_second`), frame snap, and the multi-selection.
//! - [`active_clips`] applies the exact web lane rule (muted lanes never
//!   evaluate; hidden video lanes never evaluate; solo is per kind-group),
//!   so desktop preview and web preview agree on what plays at `at`.
//! - Pixel math (`ticks_to_px`/`px_to_ticks`), ruler steps, and edit-point
//!   navigation match the web helpers 1:1.

use gpui::SharedString;
use vicut_core::{
    Clip, ColorGrade, FrameRate, MediaTime, Project, Track, TrackKind, TransitionType,
};
use vicut_text::{Locale, StrKey, translate};

use crate::editor::TextPresetKind;
use crate::media::MediaKind;

/// Ticks per second — must match `vicut_core::time::TICKS_PER_SECOND`.
pub const TICKS_PER_SECOND: i64 = 120_000;

pub const MIN_PX_PER_SECOND: f64 = 8.0;
pub const MAX_PX_PER_SECOND: f64 = 800.0;
pub const DEFAULT_PX_PER_SECOND: f64 = 80.0;

/// Snap radius on screen (matches the web `SNAP_THRESHOLD_PX`).
pub const SNAP_THRESHOLD_PX: f64 = 8.0;

/// Clamp a zoom level into the supported range (non-finite reads as default).
#[must_use]
pub fn clamp_scale(px_per_second: f64) -> f64 {
    if !px_per_second.is_finite() {
        return DEFAULT_PX_PER_SECOND;
    }
    px_per_second.clamp(MIN_PX_PER_SECOND, MAX_PX_PER_SECOND)
}

#[must_use]
pub fn ticks_to_px(ticks: i64, px_per_second: f64) -> f64 {
    (ticks as f64 / TICKS_PER_SECOND as f64) * px_per_second
}

#[must_use]
pub fn px_to_ticks(px: f64, px_per_second: f64) -> i64 {
    if !px.is_finite() {
        return 0;
    }
    ((px / px_per_second) * TICKS_PER_SECOND as f64)
        .round()
        .max(0.0) as i64
}

/// Payload for a library card dragged onto the timeline.
///
/// The browser builds it; the timeline reads it from `on_drop` and from the
/// lane column's `can_drop` predicate (hover preview). Variants carry only
/// what the drop needs: the stable asset id (the filtered browser list has
/// no stable index), the media kind for lane compatibility, and the label
/// shown on the floating drag preview.
pub(crate) enum AssetDrag {
    /// A bin asset (video, still or audio).
    Asset {
        asset_id: SharedString,
        kind: MediaKind,
        label: SharedString,
    },
    /// A text preset card.
    TextPreset {
        kind: TextPresetKind,
        label: SharedString,
    },
    /// A transition preset card.
    Transition {
        kind: TransitionType,
        label: SharedString,
    },
    /// An effect (color grade) preset card.
    Effect {
        grade: ColorGrade,
        label: SharedString,
    },
}

impl AssetDrag {
    /// Name shown on the floating drag preview.
    pub(crate) fn label(&self) -> &SharedString {
        match self {
            Self::Asset { label, .. }
            | Self::TextPreset { label, .. }
            | Self::Transition { label, .. }
            | Self::Effect { label, .. } => label,
        }
    }
}

/// Where a library drag would land if dropped right now (hover feedback):
/// written by the lane column's `can_drop` predicate during prepaint and
/// painted on the following frame.
#[derive(Clone, Copy)]
pub(crate) struct AssetDropPreview {
    /// Lane index in paint order (main, overlays, audio).
    pub(crate) lane: usize,
    /// Snapped tick the dropped item would start at.
    pub(crate) tick: i64,
    /// Whether the payload kind fits the lane's kind.
    pub(crate) compatible: bool,
}

/// Active timeline pointer tool (toolbar toggle, not journaled).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimelineTool {
    /// Click selects a clip; drag moves/trims.
    #[default]
    Select,
    /// Click a clip splits it at the clicked tick.
    Razor,
    /// Edge drags ripple-trim (downstream clips shift to close gaps).
    Ripple,
    /// Edge drag moves the shared boundary between neighbours.
    Roll,
    /// Body drag slips the source window (timeline position unchanged).
    Slip,
    /// Body drag slides the clip, compensating neighbouring gaps.
    Slide,
}

impl TimelineTool {
    /// Every tool in toolbar order (index = Segmented segment).
    pub const ALL: [Self; 6] = [
        Self::Select,
        Self::Razor,
        Self::Ripple,
        Self::Roll,
        Self::Slip,
        Self::Slide,
    ];

    /// Short toolbar label.
    #[must_use]
    pub fn label(self, locale: Locale) -> &'static str {
        match self {
            Self::Select => translate(StrKey::ToolSelect, locale),
            Self::Razor => translate(StrKey::ToolRazor, locale),
            Self::Ripple => translate(StrKey::ToolRipple, locale),
            Self::Roll => translate(StrKey::ToolRoll, locale),
            Self::Slip => translate(StrKey::ToolSlip, locale),
            Self::Slide => translate(StrKey::ToolSlide, locale),
        }
    }

    /// One-line status hint shown when the tool is picked.
    #[must_use]
    pub fn hint(self, locale: Locale) -> Option<&'static str> {
        match self {
            Self::Select => None,
            Self::Razor => Some(translate(StrKey::ToolRazorHint, locale)),
            Self::Ripple => Some(translate(StrKey::ToolRippleHint, locale)),
            Self::Roll => Some(translate(StrKey::ToolRollHint, locale)),
            Self::Slip => Some(translate(StrKey::ToolSlipHint, locale)),
            Self::Slide => Some(translate(StrKey::ToolSlideHint, locale)),
        }
    }

    /// Toolbar index of this tool.
    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|tool| *tool == self)
            .unwrap_or_default()
    }

    /// Tool at a toolbar index (the inverse of [`Self::index`]).
    #[must_use]
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }
}

/// Cursor-centered zoom math: returns `(new_px_per_second,
/// anchor_content_px)` so the tick under the cursor stays under the
/// cursor after the zoom (the panel converts the px back to a scroll
/// offset). Pure and deterministic.
#[must_use]
pub fn zoom_at_cursor(px_per_second: f64, cursor_ticks: i64, factor: f64) -> (f64, f64) {
    let factor = if factor.is_finite() && factor > 0.0 {
        factor
    } else {
        1.0
    };
    let new_px_per_second = clamp_scale(px_per_second * factor);
    (
        new_px_per_second,
        ticks_to_px(cursor_ticks, new_px_per_second),
    )
}

/// Timeline view-model: where the playhead is and how the lane is drawn.
#[derive(Clone, Debug)]
pub struct TimelineState {
    pub playhead_ticks: i64,
    pub px_per_second: f64,
    pub snap: bool,
    /// Selected clip ids (project-wide id space, like the web validator).
    pub selection: Vec<String>,
    /// Pointer tool selected in the timeline toolbar.
    pub tool: TimelineTool,
}

impl Default for TimelineState {
    fn default() -> Self {
        Self {
            playhead_ticks: 0,
            px_per_second: DEFAULT_PX_PER_SECOND,
            snap: true,
            selection: Vec::new(),
            tool: TimelineTool::Select,
        }
    }
}

impl TimelineState {
    /// Seek, clamped to `[0, duration]`.
    pub fn seek(&mut self, ticks: i64, duration_ticks: i64) {
        self.playhead_ticks = ticks.clamp(0, duration_ticks.max(0));
    }

    /// Step by whole frames at `fps` (positive or negative).
    pub fn step_frames(&mut self, frames: i64, fps: FrameRate, duration_ticks: i64) {
        let tpf = fps.ticks_per_frame().max(1);
        self.seek(self.playhead_ticks + frames * tpf, duration_ticks);
    }

    pub fn set_zoom(&mut self, px_per_second: f64) {
        self.px_per_second = clamp_scale(px_per_second);
    }

    pub fn select(&mut self, clip_id: &str) {
        self.selection.clear();
        self.selection.push(clip_id.to_string());
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
    }
}

/// All lanes in deterministic paint order: main, overlays, audio.
pub fn all_tracks(project: &Project) -> Vec<&Track> {
    let mut out = Vec::new();
    out.push(&project.tracks.main);
    for track in &project.tracks.overlay {
        out.push(track);
    }
    for track in &project.tracks.audio {
        out.push(track);
    }
    out
}

/// Project duration in ticks (max clip end across lanes).
#[must_use]
pub fn project_duration_ticks(project: &Project) -> i64 {
    all_tracks(project)
        .iter()
        .flat_map(|t| t.clips.iter())
        .map(|c| c.start.as_ticks() + c.duration.as_ticks())
        .max()
        .unwrap_or(0)
}

/// Clip playing at `at` on a lane (`[start, end)`).
pub fn clip_at_time<'a>(track: &'a Track, at: MediaTime) -> Option<&'a Clip> {
    track
        .clips
        .iter()
        .find(|c| at.as_ticks() >= c.start.as_ticks() && at.as_ticks() < c.end().as_ticks())
}

/// Lane-state-aware evaluation shared by preview + export.
///
/// - muted lanes never evaluate;
/// - hidden video lanes never evaluate (audio ignores visibility);
/// - solo is per kind-group: when any video lane is soloed, only soloed
///   video lanes evaluate; same rule independently for audio.
///
/// Identical to the web `getActiveClipsOnTracks`.
pub fn active_clips<'a>(project: &'a Project, at: MediaTime) -> Vec<(&'a Track, &'a Clip)> {
    let tracks = all_tracks(project);
    let video_solo = tracks.iter().any(|t| t.kind != TrackKind::Audio && t.solo);
    let audio_solo = tracks.iter().any(|t| t.kind == TrackKind::Audio && t.solo);
    let mut out = Vec::new();
    for track in tracks {
        if track.muted {
            continue;
        }
        if track.kind == TrackKind::Audio {
            if audio_solo && !track.solo {
                continue;
            }
        } else {
            if !track.visible {
                continue;
            }
            if video_solo && !track.solo {
                continue;
            }
        }
        if let Some(clip) = clip_at_time(track, at) {
            out.push((track, clip));
        }
    }
    out
}

/// Every clip boundary (start/end) across lanes, sorted and unique.
/// Powers "go to edit point" navigation (same as the web `editPoints`).
#[must_use]
pub fn edit_points(project: &Project) -> Vec<i64> {
    let mut points: Vec<i64> = all_tracks(project)
        .iter()
        .flat_map(|t| t.clips.iter())
        .flat_map(|c| [c.start.as_ticks(), c.end().as_ticks()])
        .collect();
    points.sort_unstable();
    points.dedup();
    points
}

#[must_use]
pub fn prev_edit_point(project: &Project, at: i64) -> Option<i64> {
    edit_points(project).into_iter().filter(|t| *t < at).max()
}

#[must_use]
pub fn next_edit_point(project: &Project, at: i64) -> Option<i64> {
    edit_points(project).into_iter().filter(|t| *t > at).min()
}

/// Snap `value` to the closest candidate within `SNAP_THRESHOLD_PX`
/// on screen at `px_per_second`; unchanged when nothing is close enough.
#[must_use]
pub fn snap_ticks(value: i64, candidates: &[i64], px_per_second: f64) -> i64 {
    if !px_per_second.is_finite() || px_per_second <= 0.0 {
        return value;
    }
    let threshold_ticks =
        ((SNAP_THRESHOLD_PX / px_per_second) * TICKS_PER_SECOND as f64).round() as i64;
    let mut best = value;
    let mut best_distance = i64::MAX;
    for &candidate in candidates {
        let distance = (value - candidate).abs();
        if distance <= threshold_ticks && distance < best_distance {
            best = candidate;
            best_distance = distance;
        }
    }
    best
}

/// Clean `MM:SS` ruler label for a tick position (minutes may exceed 59).
#[must_use]
pub fn format_ruler_label(ticks: i64) -> String {
    let total_seconds = ticks.max(0) / TICKS_PER_SECOND;
    format!("{:02}:{:02}", total_seconds / 60, total_seconds % 60)
}

/// Compact clip-duration label: under ten seconds keeps one decimal,
/// longer spans read `MM:SS` like the ruler.
#[must_use]
pub fn format_duration_label(ticks: i64) -> String {
    let seconds = ticks.max(0) as f64 / TICKS_PER_SECOND as f64;
    if seconds < 10.0 {
        format!("{seconds:.1}s")
    } else {
        format_ruler_label(ticks)
    }
}

/// Ruler marks every `step_seconds` up to `duration_ticks`.
#[must_use]
pub fn ruler_marks(duration_ticks: i64, step_seconds: f64) -> Vec<i64> {
    let step = ((step_seconds * TICKS_PER_SECOND as f64).round() as i64).max(1);
    let mut marks = Vec::new();
    let mut t = 0;
    while t <= duration_ticks + step {
        marks.push(t);
        t += step;
    }
    marks
}

/// Pick a readable ruler step for a zoom level (same thresholds as web).
#[must_use]
pub fn auto_ruler_step(px_per_second: f64) -> f64 {
    if px_per_second >= 320.0 {
        1.0
    } else if px_per_second >= 120.0 {
        2.0
    } else if px_per_second >= 48.0 {
        5.0
    } else {
        10.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vicut_core::MediaTime;

    fn project_with_lanes() -> Project {
        let mut project = Project::new("proj_1", "Demo", 1920, 1080, FrameRate::fps30(), "main")
            .expect("demo project");
        project
            .tracks
            .main
            .add_clip(Clip {
                id: "a".to_string(),
                track_id: "main".to_string(),
                name: "A".to_string(),
                start: MediaTime::from_ticks(0),
                duration: MediaTime::from_ticks(120_000),
                source_in: MediaTime::ZERO,
                speed: 1.0,
                volume: 1.0,
                fade_in: MediaTime::ZERO,
                fade_out: MediaTime::ZERO,
                asset_id: None,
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
            })
            .expect("clip");
        project
    }

    #[test]
    fn pixel_math_round_trips() {
        assert_eq!(px_to_ticks(ticks_to_px(120_000, 80.0), 80.0), 120_000);
        assert_eq!(clamp_scale(f64::NAN), DEFAULT_PX_PER_SECOND);
        assert_eq!(clamp_scale(10_000.0), MAX_PX_PER_SECOND);
    }

    #[test]
    fn seeks_clamp_to_duration() {
        let mut state = TimelineState::default();
        state.seek(999_999, 120_000);
        assert_eq!(state.playhead_ticks, 120_000);
        state.seek(-5, 120_000);
        assert_eq!(state.playhead_ticks, 0);
    }

    #[test]
    fn active_clips_respect_mute_and_solo() {
        let mut project = project_with_lanes();
        let at = MediaTime::from_ticks(10_000);
        assert_eq!(active_clips(&project, at).len(), 1);
        project.tracks.main.muted = true;
        assert!(active_clips(&project, at).is_empty());
    }

    #[test]
    fn edit_points_navigate() {
        let project = project_with_lanes();
        assert_eq!(edit_points(&project), vec![0, 120_000]);
        assert_eq!(prev_edit_point(&project, 120_000), Some(0));
        assert_eq!(next_edit_point(&project, 0), Some(120_000));
        assert_eq!(next_edit_point(&project, 120_000), None);
    }

    #[test]
    fn snap_picks_closest_within_threshold() {
        // At 80px/s the 8px threshold is 12_000 ticks.
        assert_eq!(snap_ticks(106_000, &[100_000], 80.0), 100_000);
        assert_eq!(snap_ticks(130_000, &[100_000], 80.0), 130_000);
        // Equidistant candidates keep the first (stable choice).
        assert_eq!(snap_ticks(105_000, &[100_000, 110_000], 80.0), 100_000);
        assert_eq!(snap_ticks(5, &[], 80.0), 5);
        assert_eq!(snap_ticks(1_000, &[0], f64::NAN), 1_000);
    }

    #[test]
    fn ruler_labels_are_mm_ss() {
        assert_eq!(format_ruler_label(0), "00:00");
        assert_eq!(format_ruler_label(61 * 120_000 + 120_000), "01:02");
        assert_eq!(format_ruler_label(3_661 * 120_000), "61:01");
        assert_eq!(format_ruler_label(-1), "00:00");
    }

    #[test]
    fn duration_labels_stay_compact() {
        assert_eq!(format_duration_label(0), "0.0s");
        assert_eq!(format_duration_label(60_000), "0.5s");
        assert_eq!(format_duration_label(600_000), "5.0s");
        // Ten seconds and up switch to the ruler format.
        assert_eq!(format_duration_label(1_200_000), "00:10");
        assert_eq!(format_duration_label(61 * 120_000), "01:01");
        assert_eq!(format_duration_label(-5), "0.0s");
    }

    #[test]
    fn tools_round_trip_through_toolbar_order() {
        for (index, tool) in TimelineTool::ALL.iter().enumerate() {
            assert_eq!(tool.index(), index);
            assert_eq!(TimelineTool::from_index(index), Some(*tool));
            assert!(!tool.label(Locale::En).is_empty());
        }
        assert_eq!(TimelineTool::from_index(TimelineTool::ALL.len()), None);
        assert_eq!(
            TimelineTool::ALL[TimelineTool::Razor.index()],
            TimelineTool::Razor
        );
    }

    #[test]
    fn timecode_matches_core() {
        let fps = FrameRate::fps30();
        assert_eq!(fps.timecode(MediaTime::ZERO), "00:00:00:00");
        assert_eq!(fps.timecode(MediaTime::from_frames(90, fps)), "00:00:03:00");
    }
}
