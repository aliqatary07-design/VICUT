//! Mission 18 — transition data model + overlap semantics.
//! Mirrors `apps/web/src/lib/editor/transitions.ts`.
//!
//! Transitions live on a track at absolute time `at` (the cut), never inside
//! clips. Lanes never hold overlaps: the window is derived (cross centered,
//! fade edges), and out-of-range source/motion freezes edge frames.

use crate::project::{Clip, Track, ValidationError};
use crate::time::MediaTime;

/// Transition blend / geometry.
///
/// Registry (Phase 0, PR-A1) — every shipped kind must appear here with
/// its project-file slug, its wgpu shader id (uniform `u[61]` in
/// `crates/gpu/src/wgpu_compositor.rs`), and its export strategy
/// (`crates/media/src/export.rs`). A kind without a gpu-parity test and
/// a media graph test does not ship (Milestone 8 stop-rule).
///
/// | Kind           | Slug           | Shader id | Export strategy today                        |
/// |----------------|----------------|-----------|----------------------------------------------|
/// | CrossDissolve  | `cross-dissolve` | 0       | alpha fade (`fade=t=in/out:alpha=1`)         |
/// | Fade           | `fade`         | 1       | alpha fade (`fade=t=in/out:alpha=1`)         |
/// | Wipe           | `wipe`         | 2       | animated `crop` reveal by progress expr      |
/// | Slide          | `slide`        | 3       | `overlay` offset expressions by direction    |
/// | Zoom           | `zoom`         | 4       | animated scale exprs (in 0.7→1.0 pad, out 1.0→1.3 crop) + offset alpha fades matching engine alpha 0.2 floor |
/// | Blur           | `blur`         | 5       | alpha fade placeholder — `gblur` sigma expr in PR-A3 |
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TransitionType {
    #[default]
    CrossDissolve,
    Fade,
    Wipe,
    Slide,
    Zoom,
    Blur,
}

impl TransitionType {
    /// Every shipped kind, in registry order (parity/catalog tests
    /// iterate this so a new kind cannot be forgotten silently).
    pub const ALL: [Self; 6] = [
        Self::CrossDissolve,
        Self::Fade,
        Self::Wipe,
        Self::Slide,
        Self::Zoom,
        Self::Blur,
    ];
}

/// Wipe/slide reveal direction (absent = Left).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TransitionDirection {
    #[default]
    Left,
    Right,
    Up,
    Down,
}

/// Which side of a cross a layer represents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransitionRole {
    Outgoing,
    Incoming,
}

/// Where a transition sits against its lane clips. Mirrors the TS
/// `TransitionPlacementKind`: `Dangling` renders as a hard cut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransitionPlacementKind {
    Cross,
    FadeIn,
    FadeOut,
    #[default]
    Dangling,
}

/// A track-local transition at a cut.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipTransition {
    pub id: String,
    pub track_id: String,
    pub at: MediaTime,
    pub duration: MediaTime,
    pub kind: TransitionType,
    pub direction: Option<TransitionDirection>,
}

pub const TRANSITION_BLUR_MAX_PX: f32 = 12.0;
pub const TRANSITION_ZOOM_TRAVEL: f32 = 0.3;

#[must_use]
pub fn transition_direction_of(t: &ClipTransition) -> TransitionDirection {
    t.direction.unwrap_or(TransitionDirection::Left)
}

/// Centered window `[at - duration/2, at - duration/2 + duration)`.
#[must_use]
pub fn centered_window(at: MediaTime, duration: MediaTime) -> (MediaTime, MediaTime) {
    let half = duration.as_ticks() / 2;
    let start = MediaTime::from_ticks(at.as_ticks() - half);
    let end = MediaTime::from_ticks(start.as_ticks() + duration.as_ticks());
    (start, end)
}

/// Opacity multiplier for a role at linear `progress` in 0..1.
/// Mirrors the TS twin exactly:
/// - cross-dissolve/zoom/blur: linear crossfade;
/// - fade cross: dip-to-black (first half out, second half in);
/// - fade-in / fade-out edges: single-clip ramp;
/// - wipe/slide: geometric (both opaque; the painter clips/offsets).
#[must_use]
pub fn transition_opacity(
    kind: TransitionType,
    progress: f32,
    role: TransitionRole,
    placement: TransitionPlacementKind,
) -> f32 {
    let p = progress.clamp(0.0, 1.0);
    match placement {
        TransitionPlacementKind::FadeIn => p,
        TransitionPlacementKind::FadeOut => 1.0 - p,
        TransitionPlacementKind::Dangling => match role {
            TransitionRole::Outgoing => 1.0,
            TransitionRole::Incoming => 0.0,
        },
        TransitionPlacementKind::Cross => match kind {
            TransitionType::CrossDissolve | TransitionType::Zoom | TransitionType::Blur => {
                match role {
                    TransitionRole::Outgoing => 1.0 - p,
                    TransitionRole::Incoming => p,
                }
            }
            TransitionType::Fade => {
                if p < 0.5 {
                    match role {
                        TransitionRole::Outgoing => 1.0 - 2.0 * p,
                        TransitionRole::Incoming => 0.0,
                    }
                } else {
                    match role {
                        TransitionRole::Outgoing => 0.0,
                        TransitionRole::Incoming => 2.0 * p - 1.0,
                    }
                }
            }
            TransitionType::Wipe | TransitionType::Slide => 1.0,
        },
    }
}

/// Incoming reveal rect for wipes (fractions of the canvas).
#[must_use]
pub fn transition_wipe_rect(progress: f32, direction: TransitionDirection) -> (f32, f32, f32, f32) {
    let p = progress.clamp(0.0, 1.0);
    match direction {
        TransitionDirection::Left => (0.0, 0.0, p, 1.0),
        TransitionDirection::Right => (1.0 - p, 0.0, p, 1.0),
        TransitionDirection::Up => (0.0, 0.0, 1.0, p),
        TransitionDirection::Down => (0.0, 1.0 - p, 1.0, p),
    }
}

/// Slide offsets as fractions of the canvas.
#[must_use]
pub fn transition_slide_offset(
    progress: f32,
    direction: TransitionDirection,
    role: TransitionRole,
) -> (f32, f32) {
    let p = progress.clamp(0.0, 1.0);
    let out = role == TransitionRole::Outgoing;
    match direction {
        TransitionDirection::Left => (if out { 0.0 - p } else { 1.0 - p }, 0.0),
        TransitionDirection::Right => (if out { p } else { 0.0 - (1.0 - p) }, 0.0),
        TransitionDirection::Up => (0.0, if out { 0.0 - p } else { 1.0 - p }),
        TransitionDirection::Down => (0.0, if out { p } else { 0.0 - (1.0 - p) }),
    }
}

/// Zoom scale multiplier over the layer's own scale.
#[must_use]
pub fn transition_zoom_scale(progress: f32, role: TransitionRole) -> f32 {
    let p = progress.clamp(0.0, 1.0);
    match role {
        TransitionRole::Outgoing => 1.0 + TRANSITION_ZOOM_TRAVEL * p,
        TransitionRole::Incoming => 1.0 + TRANSITION_ZOOM_TRAVEL * (1.0 - p),
    }
}

/// Transition blur radius in px.
#[must_use]
pub fn transition_blur_px(progress: f32, role: TransitionRole) -> f32 {
    let p = progress.clamp(0.0, 1.0);
    match role {
        TransitionRole::Outgoing => TRANSITION_BLUR_MAX_PX * p,
        TransitionRole::Incoming => TRANSITION_BLUR_MAX_PX * (1.0 - p),
    }
}

/// Shape-only checks (no track/clip knowledge). Mirrors the TS twin:
/// direction is only valid for wipe/slide.
pub fn validate_transition_fields(t: &ClipTransition) -> Result<(), ValidationError> {
    if t.id.trim().is_empty() || t.track_id.trim().is_empty() {
        return Err(ValidationError::InvalidTransition);
    }
    if t.at.as_ticks() < 0 || t.duration.as_ticks() <= 0 {
        return Err(ValidationError::InvalidTransition);
    }
    match t.kind {
        TransitionType::Wipe | TransitionType::Slide => Ok(()),
        _ => {
            if t.direction.is_some() {
                return Err(ValidationError::InvalidTransition);
            }
            Ok(())
        }
    }
}

/// Clips meeting exactly at `at`: `(left.end == at, right.start == at)`.
/// Ties resolve by smallest id, deterministically (defensive: valid lanes
/// never hold two clips sharing an edge).
#[must_use]
pub fn find_adjacent_pair(clips: &[Clip], at: MediaTime) -> (Option<Clip>, Option<Clip>) {
    let mut left: Option<Clip> = None;
    let mut right: Option<Clip> = None;
    for clip in clips {
        if clip.start.as_ticks() + clip.duration.as_ticks() == at.as_ticks()
            && left.as_ref().map_or(true, |l: &Clip| clip.id < l.id)
        {
            left = Some(clip.clone());
        }
        if clip.start.as_ticks() == at.as_ticks()
            && right.as_ref().map_or(true, |r: &Clip| clip.id < r.id)
        {
            right = Some(clip.clone());
        }
    }
    (left, right)
}

/// Placement of a transition against its lane clips: adjacency + handle
/// checks. Dangling placements carry no window and render as a hard cut
/// (the object is preserved for undo/reactivation).
#[derive(Clone, Debug, PartialEq)]
pub struct TransitionPlacement {
    pub kind: TransitionPlacementKind,
    pub left: Option<Clip>,
    pub right: Option<Clip>,
    /// Derived window (present unless dangling). End is exclusive.
    pub window: Option<(MediaTime, MediaTime)>,
}

#[must_use]
pub fn place_transition(clips: &[Clip], transition: &ClipTransition) -> TransitionPlacement {
    let (left, right) = find_adjacent_pair(clips, transition.at);
    let duration = transition.duration.as_ticks();
    match (&left, &right) {
        (Some(l), Some(r)) => {
            if duration > l.duration.as_ticks().min(r.duration.as_ticks()) {
                return TransitionPlacement {
                    kind: TransitionPlacementKind::Dangling,
                    left,
                    right,
                    window: None,
                };
            }
            TransitionPlacement {
                kind: TransitionPlacementKind::Cross,
                left,
                right,
                window: Some(centered_window(transition.at, transition.duration)),
            }
        }
        (None, Some(r)) if transition.kind == TransitionType::Fade => {
            if duration > r.duration.as_ticks() {
                return TransitionPlacement {
                    kind: TransitionPlacementKind::Dangling,
                    left,
                    right,
                    window: None,
                };
            }
            let end = MediaTime::from_ticks(transition.at.as_ticks() + duration);
            TransitionPlacement {
                kind: TransitionPlacementKind::FadeIn,
                left,
                right,
                window: Some((transition.at, end)),
            }
        }
        (Some(l), None) if transition.kind == TransitionType::Fade => {
            if duration > l.duration.as_ticks() {
                return TransitionPlacement {
                    kind: TransitionPlacementKind::Dangling,
                    left,
                    right,
                    window: None,
                };
            }
            let start = MediaTime::from_ticks(transition.at.as_ticks() - duration);
            TransitionPlacement {
                kind: TransitionPlacementKind::FadeOut,
                left,
                right,
                window: Some((start, transition.at)),
            }
        }
        _ => TransitionPlacement {
            kind: TransitionPlacementKind::Dangling,
            left,
            right,
            window: None,
        },
    }
}

/// True when `at` lies in the placement window (`[start, end)`).
#[must_use]
pub fn is_transition_active_at(clips: &[Clip], transition: &ClipTransition, at: MediaTime) -> bool {
    match place_transition(clips, transition).window {
        Some((start, end)) => at.as_ticks() >= start.as_ticks() && at.as_ticks() < end.as_ticks(),
        None => false,
    }
}

/// The active transition on a lane at `at` (none when dangling/outside).
/// Lane windows never overlap (enforced at creation), so at most one
/// matches; ties resolve by smallest `at` then id, deterministically.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedTransition {
    pub transition: ClipTransition,
    pub kind: TransitionPlacementKind,
    pub left: Option<Clip>,
    pub right: Option<Clip>,
    pub window: (MediaTime, MediaTime),
    /// Linear progress in `[0, 1)` — the single driver for every mix.
    pub progress: f32,
}

#[must_use]
pub fn resolve_transition_at(
    track: &Track,
    transitions: &[ClipTransition],
    at: MediaTime,
) -> Option<ResolvedTransition> {
    let mut mine: Vec<&ClipTransition> = transitions
        .iter()
        .filter(|t| t.track_id == track.id)
        .collect();
    mine.sort_by(|a, b| {
        a.at.as_ticks()
            .cmp(&b.at.as_ticks())
            .then_with(|| a.id.cmp(&b.id))
    });
    for transition in mine {
        let placement = place_transition(&track.clips, transition);
        let (start, end) = match placement.window {
            Some(w) => w,
            None => continue,
        };
        if at.as_ticks() >= start.as_ticks() && at.as_ticks() < end.as_ticks() {
            let duration = transition.duration.as_ticks().max(1) as f32;
            let progress =
                ((at.as_ticks() - start.as_ticks()) as f32 / duration).clamp(0.0, 0.999_999_999);
            let kind = match placement.kind {
                TransitionPlacementKind::Cross => TransitionPlacementKind::Cross,
                TransitionPlacementKind::FadeIn => TransitionPlacementKind::FadeIn,
                _ => TransitionPlacementKind::FadeOut,
            };
            return Some(ResolvedTransition {
                transition: (*transition).clone(),
                kind,
                left: placement.left,
                right: placement.right,
                window: (start, end),
                progress,
            });
        }
    }
    None
}

/// Shift every transition on `track_id` at/after `threshold` by `delta`.
pub fn shift_transitions_after(
    transitions: &mut Vec<ClipTransition>,
    track_id: &str,
    threshold: MediaTime,
    delta_ticks: i64,
) {
    if delta_ticks == 0 {
        return;
    }
    for t in transitions.iter_mut() {
        if t.track_id == track_id && t.at.as_ticks() >= threshold.as_ticks() {
            t.at = MediaTime::from_ticks(t.at.as_ticks() + delta_ticks);
        }
    }
}

/// Move the transition pinned at `old_at` to `new_at` (follows an edited edge).
pub fn move_transition_at(
    transitions: &mut Vec<ClipTransition>,
    track_id: &str,
    old_at: MediaTime,
    new_at: MediaTime,
) {
    if old_at == new_at {
        return;
    }
    for t in transitions.iter_mut() {
        if t.track_id == track_id && t.at == old_at {
            t.at = new_at;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_windows_total_duration() {
        assert_eq!(
            centered_window(
                MediaTime::from_ticks(100_000),
                MediaTime::from_ticks(20_000)
            ),
            (
                MediaTime::from_ticks(90_000),
                MediaTime::from_ticks(110_000)
            )
        );
        assert_eq!(
            centered_window(
                MediaTime::from_ticks(100_000),
                MediaTime::from_ticks(21_000)
            ),
            (
                MediaTime::from_ticks(89_500),
                MediaTime::from_ticks(110_500)
            )
        );
    }

    #[test]
    fn dissolve_crossfades_linearly() {
        use TransitionPlacementKind as P;
        assert!(
            (transition_opacity(
                TransitionType::CrossDissolve,
                0.0,
                TransitionRole::Outgoing,
                P::Cross
            ) - 1.0)
                .abs()
                < 1e-6
        );
        assert!(
            (transition_opacity(
                TransitionType::CrossDissolve,
                0.5,
                TransitionRole::Incoming,
                P::Cross
            ) - 0.5)
                .abs()
                < 1e-6
        );
    }

    #[test]
    fn fade_dips_through_black() {
        use TransitionPlacementKind as P;
        assert!(
            (transition_opacity(
                TransitionType::Fade,
                0.25,
                TransitionRole::Outgoing,
                P::Cross
            ) - 0.5)
                .abs()
                < 1e-6
        );
        assert_eq!(
            transition_opacity(
                TransitionType::Fade,
                0.25,
                TransitionRole::Incoming,
                P::Cross
            ),
            0.0
        );
        assert!(
            (transition_opacity(
                TransitionType::Fade,
                0.75,
                TransitionRole::Incoming,
                P::Cross
            ) - 0.5)
                .abs()
                < 1e-6
        );
        assert!(
            (transition_opacity(
                TransitionType::Fade,
                0.3,
                TransitionRole::Incoming,
                P::FadeIn
            ) - 0.3)
                .abs()
                < 1e-6
        );
        assert!(
            (transition_opacity(
                TransitionType::Fade,
                0.3,
                TransitionRole::Outgoing,
                P::FadeOut
            ) - 0.7)
                .abs()
                < 1e-6
        );
    }

    #[test]
    fn wipe_slide_stay_opaque() {
        use TransitionPlacementKind as P;
        assert_eq!(
            transition_opacity(
                TransitionType::Wipe,
                0.3,
                TransitionRole::Outgoing,
                P::Cross
            ),
            1.0
        );
        assert_eq!(
            transition_opacity(
                TransitionType::Slide,
                0.7,
                TransitionRole::Incoming,
                P::Cross
            ),
            1.0
        );
    }

    #[test]
    fn wipe_rects_and_slide_offsets() {
        assert_eq!(
            transition_wipe_rect(0.5, TransitionDirection::Left),
            (0.0, 0.0, 0.5, 1.0)
        );
        assert_eq!(
            transition_slide_offset(0.5, TransitionDirection::Left, TransitionRole::Outgoing),
            (-0.5, 0.0)
        );
        assert_eq!(
            transition_slide_offset(0.0, TransitionDirection::Left, TransitionRole::Incoming),
            (1.0, 0.0)
        );
    }

    #[test]
    fn zoom_and_blur_travel() {
        assert!((transition_zoom_scale(0.0, TransitionRole::Outgoing) - 1.0).abs() < 1e-6);
        assert!((transition_zoom_scale(1.0, TransitionRole::Outgoing) - 1.3).abs() < 1e-6);
        assert!((transition_blur_px(1.0, TransitionRole::Outgoing) - 12.0).abs() < 1e-6);
        assert!((transition_blur_px(0.0, TransitionRole::Incoming) - 12.0).abs() < 1e-6);
    }

    fn lane_clip(id: &str, track: &str, start: i64, duration: i64) -> Clip {
        Clip {
            id: id.to_string(),
            track_id: track.to_string(),
            name: id.to_string(),
            start: MediaTime::from_ticks(start),
            duration: MediaTime::from_ticks(duration),
            source_in: MediaTime::ZERO,
            speed: 1.0,
            volume: 1.0,
            fade_in: MediaTime::ZERO,
            fade_out: MediaTime::ZERO,
            asset_id: None,
            keyframes: Vec::new(),
            effects: Vec::new(),
            transform: crate::motion::ClipTransform::default(),
            time_map: crate::motion::ClipTimeMap::default(),
            text: None,
            compound: None,
            adjustment: None,
            tracking: None,
            multicam: None,
            link_group_id: None,
            color_label: None,
        }
    }

    fn cross_at(at: i64, duration: i64) -> ClipTransition {
        ClipTransition {
            id: "tr".to_string(),
            track_id: "main".to_string(),
            at: MediaTime::from_ticks(at),
            duration: MediaTime::from_ticks(duration),
            kind: TransitionType::CrossDissolve,
            direction: None,
        }
    }

    #[test]
    fn placement_needs_adjacency_and_handles() {
        let clips = [
            lane_clip("a", "main", 0, 120_000),
            lane_clip("b", "main", 120_000, 120_000),
        ];
        let placed = place_transition(&clips, &cross_at(120_000, 20_000));
        assert_eq!(placed.kind, TransitionPlacementKind::Cross);
        assert_eq!(
            placed.window,
            Some((
                MediaTime::from_ticks(110_000),
                MediaTime::from_ticks(130_000)
            ))
        );
        // Oversized duration dangles (handles exhausted).
        let big = place_transition(&clips, &cross_at(120_000, 500_000));
        assert_eq!(big.kind, TransitionPlacementKind::Dangling);
        assert_eq!(big.window, None);
        // Gap dangles.
        let gapped = [
            lane_clip("a", "main", 0, 10_000),
            lane_clip("b", "main", 20_000, 10_000),
        ];
        assert_eq!(
            place_transition(&gapped, &cross_at(10_000, 4_000)).kind,
            TransitionPlacementKind::Dangling
        );
    }

    #[test]
    fn edge_fades_use_single_sided_windows() {
        let clips = [lane_clip("only", "main", 10_000, 50_000)];
        let fade_in = ClipTransition {
            kind: TransitionType::Fade,
            ..cross_at(10_000, 10_000)
        };
        assert_eq!(
            place_transition(&clips, &fade_in).kind,
            TransitionPlacementKind::FadeIn
        );
        assert_eq!(
            place_transition(&clips, &fade_in).window,
            Some((MediaTime::from_ticks(10_000), MediaTime::from_ticks(20_000)))
        );
        // Non-fade single edges dangle.
        let wipe = ClipTransition {
            kind: TransitionType::Wipe,
            ..cross_at(10_000, 10_000)
        };
        assert_eq!(
            place_transition(&clips, &wipe).kind,
            TransitionPlacementKind::Dangling
        );
    }

    #[test]
    fn resolution_tracks_progress_across_the_window() {
        use crate::project::Track;
        let track = Track {
            id: "main".to_string(),
            kind: crate::project::TrackKind::Main,
            name: "Main".to_string(),
            clips: vec![
                lane_clip("a", "main", 0, 120_000),
                lane_clip("b", "main", 120_000, 120_000),
            ],
            muted: false,
            locked: false,
            visible: true,
            solo: false,
        };
        let trs = [cross_at(120_000, 40_000)];
        assert!(resolve_transition_at(&track, &trs, MediaTime::from_ticks(99_999)).is_none());
        let mid = resolve_transition_at(&track, &trs, MediaTime::from_ticks(120_000)).unwrap();
        assert!((mid.progress - 0.5).abs() < 1e-6);
        assert!(resolve_transition_at(&track, &trs, MediaTime::from_ticks(140_000)).is_none());
    }
}
