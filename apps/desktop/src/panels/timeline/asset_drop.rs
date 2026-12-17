//! Library drag-and-drop onto the timeline lanes.
//!
//! The payload is [`AssetDrag`] (declared in `timeline_state`, built by the
//! browser). GPUI's `on_drop` listener carries no pointer position, so the
//! drop handler reads [`Window::mouse_position`] and maps it through the
//! same scroll math as every other timeline pointer event.
//!
//! Hover feedback is painted from a cell refreshed by the lane column's
//! `can_drop` predicate during prepaint: the predicate runs every frame
//! while a drag is active and is the only public GPUI hook that sees the
//! dragged payload's type before the drop itself. The cell trails the
//! pointer by one frame and is cleared by the panel render as soon as the
//! drag ends.

use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;

use gpui::{App, Context, Entity, Pixels, Point, ScrollHandle, Window};
use vicut_core::{Track, TrackKind};

use crate::editor::EditorState;
use crate::media::MediaKind;
use crate::timeline_state::{self, AssetDrag, AssetDropPreview};

use super::{interactions, track_height};

/// Everything the drop needs to know about the pointer position.
pub(crate) struct DropTarget {
    /// Lane index in paint order (main, overlays, audio).
    pub(crate) lane: usize,
    /// Snapped tick the dropped item would start at.
    pub(crate) tick: i64,
    /// Whether the payload kind fits the lane's kind.
    pub(crate) compatible: bool,
}

/// Snap a raw tick to clip boundaries / the playhead when snapping is on,
/// clamped to the project duration so the indicator matches where `seek`
/// will actually land.
fn snap_tick(state: &EditorState, tick: i64) -> i64 {
    let duration = state.duration_ticks().max(0);
    let tick = tick.clamp(0, duration);
    if !state.timeline.snap {
        return tick;
    }
    let mut candidates = timeline_state::edit_points(&state.project);
    candidates.push(state.timeline.playhead_ticks);
    timeline_state::snap_ticks(tick, &candidates, state.timeline.px_per_second).clamp(0, duration)
}

/// Whether a payload can live on `track`.
fn compatible(drag: &AssetDrag, track: &Track) -> bool {
    match drag {
        AssetDrag::Asset { kind, .. } => match kind {
            MediaKind::Audio => track.kind == TrackKind::Audio,
            MediaKind::Video | MediaKind::Image => track.kind != TrackKind::Audio,
        },
        // Text lives on picture lanes; a transition needs two adjacent picture
        // clips. Effects apply to the selection, so any lane accepts them.
        AssetDrag::TextPreset { .. } | AssetDrag::Transition { .. } => {
            track.kind != TrackKind::Audio
        }
        AssetDrag::Effect { .. } => true,
    }
}

/// Resolve a window-space pointer to the lane/tick under it. `None` when the
/// pointer is outside the scroll viewport.
pub(crate) fn drop_target(
    state: &EditorState,
    scroll: &ScrollHandle,
    drag: &AssetDrag,
    position: Point<Pixels>,
) -> Option<DropTarget> {
    let tracks = timeline_state::all_tracks(&state.project);
    let lane = interactions::lane_at_window_point(
        scroll,
        track_height(&state.settings),
        tracks.len(),
        position,
    )?;
    let track = tracks.get(lane)?;
    let raw =
        interactions::tick_at_window_x(scroll, state.timeline.px_per_second, position.x.into());
    Some(DropTarget {
        lane,
        tick: snap_tick(state, raw),
        compatible: compatible(drag, track),
    })
}

/// `can_drop` predicate for the lane column: accepts every drag (the typed
/// `on_drop` listener filters by payload), but records where a library drag
/// would land so the next frame paints the lane tint and insertion line.
pub(crate) fn preview_predicate(
    scroll: &ScrollHandle,
    editor: &Entity<EditorState>,
    cell: &Rc<Cell<Option<AssetDropPreview>>>,
) -> impl Fn(&dyn Any, &mut Window, &mut App) -> bool + 'static {
    let scroll = scroll.clone();
    let editor = editor.clone();
    let cell = cell.clone();
    move |value, window, cx| {
        let Some(drag) = value.downcast_ref::<AssetDrag>() else {
            return true;
        };
        let preview =
            drop_target(editor.read(cx), &scroll, drag, window.mouse_position()).map(|target| {
                AssetDropPreview {
                    lane: target.lane,
                    tick: target.tick,
                    compatible: target.compatible,
                }
            });
        cell.set(preview);
        true
    }
}

/// `on_drop::<AssetDrag>` listener for the lane column.
pub(crate) fn drop_listener(
    scroll: &ScrollHandle,
    editor: &Entity<EditorState>,
) -> impl Fn(&AssetDrag, &mut Window, &mut App) + 'static {
    let scroll = scroll.clone();
    let editor = editor.clone();
    move |drag, window, cx| {
        let position = window.mouse_position();
        let Some(target) = drop_target(editor.read(cx), &scroll, drag, position) else {
            return;
        };
        editor.update(cx, |editor, cx| {
            apply_drop(editor, drag, &target, cx);
            cx.notify();
        });
    }
}

/// Run the editor action backing a dropped library card.
fn apply_drop(
    editor: &mut EditorState,
    drag: &AssetDrag,
    target: &DropTarget,
    cx: &mut Context<EditorState>,
) {
    if !target.compatible {
        let cannot = editor.t(vicut_text::StrKey::CannotPlaceOnTrack);
        editor.status = format!("{} {}.", drag.label(), cannot);
        return;
    }
    let Some(track_id) = timeline_state::all_tracks(&editor.project)
        .get(target.lane)
        .map(|track| track.id.clone())
    else {
        return;
    };
    match drag {
        AssetDrag::Asset { asset_id, .. } => {
            editor.seek(target.tick);
            editor.after_playhead_move(cx);
            if let Err(message) = editor.add_clip_for_asset_at(asset_id, &track_id, target.tick) {
                editor.status = message;
            }
        }
        AssetDrag::TextPreset { kind, .. } => {
            editor.seek(target.tick);
            editor.after_playhead_move(cx);
            if let Err(message) = editor.insert_text_preset_at(*kind, &track_id, target.tick) {
                editor.status = message;
            }
        }
        AssetDrag::Transition { kind, .. } => {
            editor.seek(target.tick);
            editor.after_playhead_move(cx);
            if let Err(message) = editor.apply_transition_to_nearest_cut(*kind) {
                editor.status = message;
            }
        }
        AssetDrag::Effect { grade, .. } => {
            if let Err(message) = editor.set_selected_grade(*grade) {
                editor.status = message;
            }
        }
    }
}
