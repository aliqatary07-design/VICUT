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

mod drag;
mod headers;
mod interactions;
mod lanes;
mod render;
mod toolbar;

use gpui::{Context, Entity, ScrollHandle, Subscription, Window, prelude::*};

use crate::editor::EditorState;

use drag::DragState;

const HEADER_W: f32 = 96.0;
const RULER_H: f32 = 20.0;
const LANE_H: f32 = 48.0;
const TRIM_HANDLE_W: f32 = 8.0;
const TICKS: f64 = 120_000.0;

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
        }
    }
}

impl Render for TimelinePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        render::render_panel(self, window, cx)
    }
}
