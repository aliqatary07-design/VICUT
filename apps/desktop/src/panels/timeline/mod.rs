//! Timeline panel: ruler, lanes, clip cards, playhead, zoom/snap controls.
//!
//! Interaction model:
//! - Dragging a clip body moves it; dragging the 8px edge handles trims.
//!   Drags live in a transient [`DragState`] on this panel (never in the
//!   editor undo history): mouse-move only updates the preview geometry,
//!   and mouse-up commits exactly one editor edit (= one undo checkpoint).
//! - The ruler + lanes share one horizontally (and vertically) scrollable
//!   content column keyed to [`ScrollHandle`]; track headers stay fixed.
//!   Drag math uses window-coordinate deltas, so it is scroll-independent;
//!   click-to-seek converts through the scroll handle's bounds + offset.

mod asset_drop;
mod drag;
mod headers;
mod interactions;
mod lanes;
mod render;
mod toolbar;

use std::cell::Cell;
use std::rc::Rc;

use gpui::{Context, Entity, ScrollHandle, Subscription, Window, prelude::*};

use crate::editor::EditorState;
use crate::settings::AppSettings;
use crate::timeline_state::AssetDropPreview;

use drag::DragState;

/// Fixed track-header column width (type icon, tag, name, flag buttons).
const HEADER_W: f32 = 132.0;
/// Ruler strip height: timecode ticks plus the playhead grab handle.
const RULER_H: f32 = 24.0;
/// Clip trim-handle hit width.
const TRIM_HANDLE_W: f32 = 8.0;
const TICKS: f64 = 120_000.0;
/// Supported track-row height range (Settings holds the persisted value).
const TRACK_HEIGHT_MIN: f32 = 32.0;
const TRACK_HEIGHT_MAX: f32 = 96.0;
const TRACK_HEIGHT_DEFAULT: f32 = 48.0;

/// Track row height from Settings, clamped at the use site because the
/// persisted value is an arbitrary `f32` (non-finite reads as the default).
pub(crate) fn track_height(settings: &AppSettings) -> f32 {
    let value = settings.timeline_track_height;
    if value.is_finite() {
        value.clamp(TRACK_HEIGHT_MIN, TRACK_HEIGHT_MAX)
    } else {
        TRACK_HEIGHT_DEFAULT
    }
}

pub(crate) struct TimelinePanel {
    editor: Entity<EditorState>,
    _subscription: Subscription,
    drag: Option<DragState>,
    /// Ruler drag in progress: mouse-moves scrub the playhead.
    scrubbing: bool,
    scroll_handle: ScrollHandle,
    /// Rubber-band selection corners in window coords (Shift+drag).
    rubber_start: Option<(f32, f32)>,
    rubber_end: Option<(f32, f32)>,
    /// Auto-follow paused by a manual scroll during playback; cleared when
    /// the transport stops (Settings → follow_playhead).
    follow_suspended: bool,
    /// Middle-mouse pan anchor: `(start_x, start_y, orig_offset_x, orig_offset_y)`.
    pan_anchor: Option<(f32, f32, f32, f32)>,
    /// Hovered tick for the Razor tool's live cut preview line.
    hover_tick: Option<i64>,
    /// Hover preview for library drags over the lanes, refreshed by the lane
    /// column's `can_drop` predicate during prepaint and painted on the
    /// next frame.
    asset_drop_preview: Rc<Cell<Option<AssetDropPreview>>>,
}

impl TimelinePanel {
    pub(crate) fn new(editor: Entity<EditorState>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&editor, |_, _, cx| cx.notify());
        Self {
            editor,
            _subscription: subscription,
            drag: None,
            scrubbing: false,
            scroll_handle: ScrollHandle::new(),
            rubber_start: None,
            rubber_end: None,
            follow_suspended: false,
            pan_anchor: None,
            hover_tick: None,
            asset_drop_preview: Rc::new(Cell::new(None)),
        }
    }
}

impl Render for TimelinePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        render::render_panel(self, window, cx)
    }
}
