//! Transient clip drag state and its update/commit methods.

use gpui::{Context, MouseMoveEvent};

use crate::timeline_state;
use crate::timeline_state::TimelineTool;

use super::{TICKS, TimelinePanel};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DragKind {
    Move,
    TrimStart,
    TrimEnd,
}

/// Transient drag preview state (panel-local; committed on mouse-up).
pub(crate) struct DragState {
    pub(crate) kind: DragKind,
    pub(crate) clip_id: String,
    pub(crate) track_id: String,
    /// Window x at drag start; deltas are scroll-independent.
    pub(crate) anchor_x: f32,
    pub(crate) orig_start: i64,
    pub(crate) orig_end: i64,
    pub(crate) preview_start: i64,
    pub(crate) preview_end: i64,
    /// Tick the preview snapped to on this move, drawn as the snap
    /// indicator line; `None` when snapping is off or nothing is close.
    pub(crate) snap_line: Option<i64>,
    /// `Alt+Drag` duplicates the clip at the drop spot instead of moving it.
    pub(crate) copy_on_drop: bool,
    /// Cross-lane move target track id (updated while dragging vertically).
    pub(crate) target_track_id: Option<String>,
}

impl DragState {
    pub(crate) fn moved(&self) -> bool {
        self.preview_start != self.orig_start || self.preview_end != self.orig_end
    }
}

impl TimelinePanel {
    /// Update the drag preview from a mouse-move (delta-based, snapped).
    /// While the ruler is held, the same move scrubs the playhead instead.
    pub(crate) fn update_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !event.dragging() {
            return;
        }
        let window_x: f32 = event.position.x.into();
        // Edge Auto-Scroll: pan the timeline smoothly when dragging near the
        // left or right viewport edges so long drags never hit a wall.
        let bounds = self.scroll_handle.bounds();
        let view_w: f32 = bounds.size.width.into();
        if view_w > 80.0 {
            let view_left: f32 = bounds.origin.x.into();
            let view_right = view_left + view_w;
            let edge_zone = 36.0;
            let pan_step = if window_x < view_left + edge_zone {
                18.0
            } else if window_x > view_right - edge_zone {
                -18.0
            } else {
                0.0
            };
            if pan_step != 0.0 {
                let offset = self.scroll_handle.offset();
                let cur_x: f32 = offset.x.into();
                let max_x: f32 = self.scroll_handle.max_offset().width.into();
                let next_x = (cur_x + pan_step).clamp(-max_x.max(0.0), 0.0);
                self.scroll_handle
                    .set_offset(gpui::point(gpui::px(next_x), offset.y));
            }
        }
        if self.scrubbing {
            self.seek_to_window_x(window_x, cx);
            return;
        }
        let Some(drag) = &mut self.drag else {
            return;
        };
        let delta_px = (window_x - drag.anchor_x) as f64;
        let state = self.editor.read(cx);
        let px_per_second = state.timeline.px_per_second;
        let delta_ticks = ((delta_px / px_per_second) * TICKS).round() as i64;

        // Resolve cross-lane drop target when moving with Select tool.
        if drag.kind == DragKind::Move && state.timeline.tool == TimelineTool::Select {
            let tracks = timeline_state::all_tracks(&state.project);
            if let Some(lane) = super::interactions::lane_at_window_point(
                &self.scroll_handle,
                super::track_height(&state.settings),
                tracks.len(),
                event.position,
            ) && let Some(dest) = tracks.get(lane)
                && let Some(src) = state.project.tracks.find_track(&drag.track_id)
            {
                let src_audio = src.kind == vicut_core::TrackKind::Audio;
                let dst_audio = dest.kind == vicut_core::TrackKind::Audio;
                if src_audio == dst_audio {
                    drag.target_track_id = Some(dest.id.clone());
                }
            }
        }

        // Holding Alt or Ctrl temporarily bypasses snapping for pixel-exact placement.
        let snap_active = state.timeline.snap && !event.modifiers.alt && !event.modifiers.control;
        let candidates: Vec<i64> = if snap_active {
            let mut points = vec![state.timeline.playhead_ticks];
            for marker in &state.project.markers {
                points.push(marker.time.as_ticks());
            }
            for track in std::iter::once(&state.project.tracks.main)
                .chain(state.project.tracks.overlay.iter())
                .chain(state.project.tracks.audio.iter())
            {
                for clip in &track.clips {
                    if clip.id != drag.clip_id {
                        points.push(clip.start.as_ticks());
                        points.push(clip.end().as_ticks());
                    }
                }
            }
            points
        } else {
            Vec::new()
        };
        let snap = |value: i64| {
            if candidates.is_empty() {
                value
            } else {
                timeline_state::snap_ticks(value, &candidates, px_per_second)
            }
        };

        match drag.kind {
            DragKind::Move => {
                let dur = drag.orig_end - drag.orig_start;
                let raw_start = (drag.orig_start + delta_ticks).max(0);
                let raw_end = raw_start + dur;
                let snapped_start = snap(raw_start);
                let snapped_end = snap(raw_end);
                let d_start = (snapped_start - raw_start).abs();
                let d_end = (snapped_end - raw_end).abs();
                let (new_start, line) =
                    if snapped_start != raw_start && (snapped_end == raw_end || d_start <= d_end) {
                        (snapped_start, Some(snapped_start))
                    } else if snapped_end != raw_end {
                        ((snapped_end - dur).max(0), Some(snapped_end))
                    } else {
                        (raw_start, None)
                    };
                drag.snap_line = line;
                drag.preview_start = new_start;
                drag.preview_end = new_start + dur;
            }
            DragKind::TrimStart => {
                let raw = (drag.orig_start + delta_ticks).clamp(0, drag.orig_end - 1);
                let target = snap(raw).clamp(0, drag.orig_end - 1);
                drag.snap_line = (target != raw).then_some(target);
                drag.preview_start = target;
            }
            DragKind::TrimEnd => {
                let raw = (drag.orig_end + delta_ticks).max(drag.orig_start + 1);
                let target = snap(raw).max(drag.orig_start + 1);
                drag.snap_line = (target != raw).then_some(target);
                drag.preview_end = target;
            }
        }
        cx.notify();
    }

    /// Commit the drag as exactly one editor edit (one undo checkpoint).
    /// A drag that never moved commits nothing.
    pub(crate) fn commit_drag(&mut self, cx: &mut Context<Self>) {
        self.scrubbing = false;
        let Some(drag) = self.drag.take() else {
            return;
        };
        if !drag.moved()
            && drag
                .target_track_id
                .as_deref()
                .is_none_or(|t| t == drag.track_id)
        {
            return;
        }
        // Roll on TrimStart rolls against the left neighbour at drag start.
        let left_neighbor: Option<String> = {
            let state = self.editor.read(cx);
            state
                .project
                .tracks
                .find_track(&drag.track_id)
                .and_then(|track| {
                    track
                        .clips
                        .iter()
                        .find(|c| c.id != drag.clip_id && c.end().as_ticks() == drag.orig_start)
                        .map(|c| c.id.clone())
                })
        };
        self.editor.update(cx, |editor, cx| {
            let result = match (editor.timeline.tool, drag.kind) {
                (TimelineTool::Slip, DragKind::Move) => editor.slip_clip_by(
                    &drag.track_id,
                    &drag.clip_id,
                    drag.preview_start - drag.orig_start,
                ),
                (TimelineTool::Slide, DragKind::Move) => editor.slide_clip_by(
                    &drag.track_id,
                    &drag.clip_id,
                    drag.preview_start - drag.orig_start,
                ),
                (TimelineTool::Ripple, DragKind::TrimStart) => {
                    editor.ripple_trim_clip_start(&drag.track_id, &drag.clip_id, drag.preview_start)
                }
                (TimelineTool::Ripple, DragKind::TrimEnd) => {
                    editor.ripple_trim_clip_end(&drag.track_id, &drag.clip_id, drag.preview_end)
                }
                (TimelineTool::Roll, DragKind::TrimEnd) => {
                    editor.roll_edit_at(&drag.track_id, &drag.clip_id, drag.preview_end)
                }
                (TimelineTool::Roll, DragKind::TrimStart) => match &left_neighbor {
                    Some(left) => editor.roll_edit_at(&drag.track_id, left, drag.preview_start),
                    None => {
                        editor.trim_clip_start(&drag.track_id, &drag.clip_id, drag.preview_start)
                    }
                },
                _ => match drag.kind {
                    DragKind::Move => {
                        let dest = drag.target_track_id.as_deref().unwrap_or(&drag.track_id);
                        if drag.copy_on_drop {
                            editor
                                .duplicate_clip_at(
                                    &drag.track_id,
                                    &drag.clip_id,
                                    dest,
                                    drag.preview_start,
                                )
                                .map(|_| ())
                        } else {
                            editor.move_clip_to_track(
                                &drag.track_id,
                                &drag.clip_id,
                                dest,
                                drag.preview_start,
                            )
                        }
                    }
                    DragKind::TrimStart => {
                        editor.trim_clip_start(&drag.track_id, &drag.clip_id, drag.preview_start)
                    }
                    DragKind::TrimEnd => {
                        editor.trim_clip_end(&drag.track_id, &drag.clip_id, drag.preview_end)
                    }
                },
            };
            if let Err(message) = result {
                editor.status = message;
            }
            cx.notify();
        });
    }
}
